"""A real Java player releases Riptide while falling, then lands on stone."""
from __future__ import annotations

from contextlib import ExitStack
import hashlib
import json
import math
import os
from pathlib import Path
import re
import struct
import time

from .. import runtime
from ..java_clients import client_group
from ..java_matrix_client import JavaMatrixClient
from ..profiles import ProfileContext, _server_binary
from .gameplay import require_tools
from .java_sprint_swim import _software_gl
from .light_wire import LightWireProxy, Reader
from .probe_steps import ProbeSteps
from .protocol_lifecycle import ProtocolServer, reserve_matrix_port

SCENARIO = "java-airborne-fall-rise"
PROVING_ASSERTION = "airborne_rise_discards_the_previous_descent"
PLAYER = "JMatrix00"
START = (8.5, 150.0, 4.35)
FLOOR = 144
REQUIRED_TOOLS = {"minecraft_observe", "minecraft_wait_for_loaded_block", "minecraft_wait_ticks",
                  "minecraft_press_inputs", "minecraft_read_block", "minecraft_screenshot"}
POSITION_PACKETS = {"move_player_pos", "move_player_pos_rot"}
SERVERBOUND = POSITION_PACKETS | {"move_player_status_only", "move_player_rot", "player_action", "use_item"}
CLIENTBOUND = {"damage_event", "set_health", "set_entity_motion", "player_position"}


class FallWire:
    def __init__(self, packets: Path):
        self.registry = json.loads(packets.read_bytes())["play"]
        self.events = []
        self.connections = set()

    def capture(self, direction, names):
        ids = {row["protocol_id"]: name.removeprefix("minecraft:")
               for name, row in self.registry[direction].items()
               if name.removeprefix("minecraft:") in names}
        if names != set(ids.values()):
            raise RuntimeError(f"26.3 {direction} registry missing {names - set(ids.values())}")

        def receive(connection, phase, packet_id, payload):
            if phase != "play" or (name := ids.get(packet_id)) is None:
                return
            self.connections.add(id(connection))
            event = {"ns": time.monotonic_ns(), "packet": name, "raw": payload.hex()}
            if name.startswith("move_player_"):
                event["ground"] = bool(payload[-1] & 1)
                if name in POSITION_PACKETS:
                    event["pos"] = struct.unpack_from(">ddd", payload)
            elif name == "player_action":
                event["release"] = Reader(payload).varint() == 6  # RELEASE_USE_ITEM
            elif name == "use_item":
                event["hand"] = Reader(payload).varint()
            elif name == "set_health":
                event["hp"] = struct.unpack_from(">f", payload)[0]
            elif name == "damage_event":
                event["entity_id"] = Reader(payload).varint()
            self.events.append(event)

        return receive


def _require(condition, message):
    # Missing or contradictory observations do not fail the product assertion.
    if not condition:
        raise RuntimeError(message)


def _stone_damage(distance):
    # Java 26.3's dry, unmodified stone oracle: the safe three blocks do not
    # count, and only whole excess blocks cost HP (matched fractional-drop receipt).
    return max(0, math.floor(distance - 3))


def _measure(case, events, rainy):
    """Fence an uninterrupted reported flight bracketed by server/client state."""
    def trajectory(condition, reason):
        _require(condition, f"{case}: trajectory not witnessed: {reason}")

    positions = [(i, event) for i, event in enumerate(events) if "pos" in event]
    trajectory(positions and math.dist(positions[0][1]["pos"], START) < .25,
               "no movement from the ledge")
    landing = next((i for i, event in positions if event["ground"] and event["pos"][1] == FLOOR), None)
    trajectory(landing is not None, "no grounded position at stone-floor height")
    path = [(i, event["pos"]) for i, event in positions if i <= landing]
    trajectory(all(5.3 < x < 11.7 and FLOOR <= y < 160 and 0.3 < z < 47.7 for _, (x, y, z) in path),
               "flight did not stay inside the arena")
    y_prev = START[1]
    changes = []
    for i, (_, y, _) in path:
        if y != y_prev:
            changes.append((i, y, y - y_prev))
        y_prev = y
    trajectory(changes and changes[0][2] < 0, "the first vertical movement was not descent")
    trajectory(not any(event.get("ground") for event in events[changes[0][0]:landing]),
               "ground contact interrupted the flight")
    up = [j for j, (_, _, dy) in enumerate(changes) if dy > 0]
    uses = [(i, event["hand"]) for i, event in enumerate(events) if "hand" in event]
    releases = [i for i, event in enumerate(events) if event.get("release")]
    result = {"landing_event": landing, "landing_pos": events[landing]["pos"],
              "position_reports_to_contact": len(path), "first_descent_event": changes[0][0]}
    if not rainy:
        trajectory(not up and not uses and not releases and START[1] - y_prev == 6,
                   "dry control was not an uninterrupted six-block drop")
        return result | {"post_rise_drop": START[1] - y_prev, "reset_damage": 3}

    trajectory(len(uses) == len(releases) == 1 and uses[0][1] == 0,
               "expected one main-hand use and one physical release")
    release = releases[0]
    trajectory(up and uses[0][0] < changes[0][0] < release < changes[up[0]][0] < landing,
               "use, descent, airborne release, rise and contact were not in order")
    trajectory(up == list(range(up[0], up[-1] + 1)) and up[-1] < len(changes) - 1,
               "expected one rise followed by a separate descent")
    low = changes[up[0] - 1][1]
    before_release = next(y for i, y, _ in reversed(changes) if i < release)
    apex = changes[up[-1]][1]
    pre_drop = START[1] - low
    post_drop = apex - y_prev
    reset = _stone_damage(post_drop)
    carry = _stone_damage(pre_drop + post_drop)
    trajectory(START[1] - before_release >= .25 and apex - low >= .25,
               "release did not separate a distinct descent from a positive rise")
    trajectory(0 < reset < carry < 20,
               f"drop does not distinguish whole HP: pre={pre_drop}, post={post_drop}, reset={reset}, carry={carry}")
    return result | {"use_event": uses[0][0], "release_event": release,
                     "last_y_before_release": before_release, "rise_start_y": low, "apex_y": apex,
                     "pre_rise_drop": pre_drop, "rise": apex - low, "post_rise_drop": post_drop,
                     "reset_damage": reset, "carry_damage": carry}


def _block(command, cell, block):
    _require("test passed" in command(f"execute if block {' '.join(map(str, cell))} minecraft:{block}").lower(),
             f"fixture block {cell} is not {block}")


def _arena(command):
    for text in ("difficulty peaceful", "gamerule minecraft:natural_health_regeneration false",
                 "gamerule minecraft:spawn_mobs false", "time set noon",
                 "fill 5 144 0 11 161 47 minecraft:air", "fill 5 143 0 11 143 47 minecraft:stone",
                 "fill 7 144 1 9 149 4 minecraft:stone", f"gamemode survival {PLAYER}"):
        command(text)
    for cell, block in (((8, 149, 4), "stone"), ((8, 149, 5), "air"), ((8, 149, 12), "air"),
                        ((8, 144, 12), "air"), ((8, 143, 12), "stone"), ((8, 143, 40), "stone")):
        _block(command, cell, block)


def _server_state(command):
    def data(name):
        reply = command(f"data get entity {PLAYER} {name}")
        match = re.search(rf"{PLAYER} has the following entity data: ([^\r\n]+)", reply)
        if match is None:
            raise RuntimeError(f"authoritative {name} unavailable: {reply!r}")
        return match[1]

    return {"pos": [float(part.strip().rstrip("dD")) for part in data("Pos").strip("[]").split(",")],
            "hp": float(data("Health").rstrip("fFdD"))}


def _client_state(steps):
    state = steps.call("minecraft_observe")
    player = state["player"]
    _require(state["in_play"] is True and state["dimension"] == "minecraft:overworld" and
             player["game_mode"] == "survival", "Java actor is not in Overworld Survival")
    slot = player["selected_hotbar_slot"]
    held = next((item["item_id"] for item in state["inventory"] if item["slot"] == slot), None)
    return {"pos": [player[axis] for axis in ("x", "y", "z")], "hp": player["health"],
            "ground": player["on_ground"], "in_water": player["in_water"],
            "entity_id": player["entity_id"], "uuid": player["entity_uuid"], "held_item": held}


def _dry_contact(steps, command, *positions):
    feet = {(math.floor(x), FLOOR, math.floor(z)) for x, _, z in positions}
    for x, y, z in sorted(feet):
        for cell, block in (((x, y - 1, z), "stone"), ((x, y, z), "air")):
            _block(command, cell, block)
            observed = steps.call("minecraft_read_block", dict(zip(("x", "y", "z"), cell)))
            _require(observed["block_id"] == f"minecraft:{block}" and observed["fluid"]["empty"] is True,
                     f"client did not see dry stone contact at {cell}: {observed}")
    return sorted(feet)


def _play(steps, command, wire, proxy, *, rainy):
    name = "rain-riptide" if rainy else "dry-six-block"
    row = steps.report["cases"][name] = {}
    weather = "rain" if rainy else "clear"
    reply = command(f"weather {weather}" + (" 6000t" if rainy else ""))
    _require(f"Set the weather to {weather}" in reply, f"weather fixture failed: {reply!r}")
    command(f"clear {PLAYER}")
    if rainy:
        reply = command(f'give {PLAYER} minecraft:trident[minecraft:enchantments={{"minecraft:riptide":1}}]')
        _require(f"Gave 1 Trident to {PLAYER}" in reply, f"Riptide I fixture failed: {reply!r}")
    command(f"effect give {PLAYER} minecraft:instant_health 1 4 true")
    command(f"teleport {PLAYER} {' '.join(map(str, START))} 0 -60")
    # Match the established arena's GameTime preparation window: received
    # teleport, ledge settling, and the rain transition precede the timed draw.
    steps.call("minecraft_wait_ticks", {"ticks": 30})
    before = row["server_before"] = _server_state(command)
    client_before = row["java_before"] = _client_state(steps)
    _require(all(math.dist(state["pos"], START) < .05 and state["hp"] == 20
                 for state in (before, client_before)) and not client_before["in_water"] and
             (client_before["held_item"] == "minecraft:trident") == rainy,
             f"{name}: incorrect ledge, held item or health at start: {row}")

    with proxy.lock:
        start = len(wire.events)
    steps.call("minecraft_press_inputs", {"keys": ["forward", "use"] if rainy else ["forward"],
                                          "ticks": 30 if rainy else 38})
    # Sample through the first landing and its authoritative health publication;
    # the arc below, not the elapsed ticks, is evidence that contact happened.
    steps.call("minecraft_wait_ticks", {"ticks": 65})
    after = row["server_after"] = _server_state(command)
    client_after = row["java_after"] = _client_state(steps)
    with proxy.lock:
        events = wire.events[start:]
    row["wire_range"] = [start, start + len(events)]
    _require(not proxy.errors and len(wire.connections) == 1 and
             not any(event["packet"] == "player_position" for event in events),
             f"{name}: wire not continuous, or server corrected the movement: {proxy.errors}")
    arc = row["arc"] = _measure(name, events, rainy)
    last = next(event["pos"] for event in reversed(events) if "pos" in event)
    _require(client_after["entity_id"] == client_before["entity_id"] and
             client_after["uuid"] == client_before["uuid"] and client_after["ground"] and
             not client_after["in_water"] and all(state["pos"][1] == FLOOR and
             math.dist(last, state["pos"]) < .05 for state in (after, client_after)),
             f"{name}: server and client do not confirm the reported landing: {row}")
    row["dry_contact_cells"] = _dry_contact(steps, command, arc["landing_pos"], after["pos"])

    health = row["wire_health"] = [(i, event["hp"]) for i, event in enumerate(events) if "hp" in event]
    damage = row["wire_damage"] = [i for i, event in enumerate(events)
                                   if event.get("entity_id") == client_after["entity_id"]]
    row["observed_damage"] = before["hp"] - after["hp"]
    _require(not any(i < arc["landing_event"] and hp != before["hp"] for i, hp in health) and
             not any(i < arc["landing_event"] for i in damage), f"{name}: damage preceded stone contact")
    _require(after["hp"] == client_after["hp"] == (health[-1][1] if health else before["hp"]),
             f"{name}: server, wire and rendered client HP disagree: {row}")
    return row


def _identity(binary, content):
    home = Path(os.environ.get("GRADLE_USER_HOME", Path.home() / ".gradle"))
    metadata = Path(os.environ.get("KRASNOKAMEN_JAVA_VERSION_METADATA",
                                   home / "caches/fabric-loom/26.3/mojang_minecraft_info.json"))
    paths = {"server": binary, "content_version": content / "version.json",
             "packets": content / "reports/packets.json", "java_agent": runtime._agent_jar_path(),
             "java_version_metadata": metadata,
             "java_client": Path(os.environ.get("KRASNOKAMEN_CLIENT_JAR", metadata.parent / "minecraft-client.jar"))}
    result = {}
    for name, path in paths.items():
        path = path.resolve()
        with path.open("rb") as stream:
            result[name] = {"path": str(path), "sha256": hashlib.file_digest(stream, "sha256").hexdigest()}
    return result


def run(ctx: ProfileContext) -> dict:
    if ctx.client != "java" or ctx.platform is not None or ctx.plugins_dir is not None or ctx.extra_args:
        raise ValueError(f"{SCENARIO} requires entities --client java without Loader, plugins or extra arguments")
    if not os.environ.get("KRASNOKAMEN_SERVER_BINARY") or os.environ.get("KRASNOKAMEN_JAVA_VERSION") != "26.3":
        raise ValueError(f"{SCENARIO} requires a pinned Core and Java 26.3")
    timeout = 180.0 if ctx.timeout_seconds is None else ctx.timeout_seconds
    if not math.isfinite(timeout) or timeout <= 0:
        raise ValueError(f"{SCENARIO} requires a finite positive timeout")
    binary = _server_binary(ctx)
    content = Path(os.environ.get("KRASNOKAMEN_SERVER_VANILLA_DATA_DIR", runtime.REPO_ROOT / "data/vanilla")).resolve()
    if json.loads((content / "version.json").read_bytes()).get("id") != "26.3":
        raise ValueError(f"{SCENARIO} requires 26.3 server content: {content}")
    root = (ctx.artifact_dir / SCENARIO).resolve()
    root.mkdir()
    identity = _identity(binary, content)
    group_receipt = root / "java/group.json"
    wire_path = root / "fall-wire.json"
    ctx.client_evidence.update(server_binary_path=str(binary), server_binary_sha256=identity["server"]["sha256"],
                               vanilla_data_dir=str(content), world_dir=str(root / "server/world"), seed=81,
                               probe_scope=SCENARIO, headless=False, java_client_profile="vanilla",
                               java_version="26.3", java_group_receipt=str(group_receipt), inputs=identity)
    steps = ProbeSteps(None, root, timeout, SCENARIO)
    steps.report.update(console=[], cases={}, wire=str(wire_path), inputs=identity,
                        trajectory_scope="reports through first contact, fenced by no corrections and matching final state")
    wire = FallWire(content / "reports/packets.json")
    try:
        with steps:
            with ExitStack() as stack:
                plugins = root / "plugins"
                plugins.mkdir()
                port = reserve_matrix_port()
                server = stack.enter_context(ProtocolServer(
                    binary=binary, run_dir=root / "server", port=port,
                    dashboard_port=reserve_matrix_port(exclude=port), vanilla_data=content,
                    seed=81, view_distance=4, plugins_dir=plugins, command_timeout_seconds=25))
                server.config_overrides = {"server": {"spawn_protection": 0}}
                ctx.logs.append(str(server.log_path))
                server.start(timeout=steps.remaining(limit=75))
                stack.callback(server.stop)

                def command(text):
                    steps.remaining()
                    reply = server.command(text)
                    steps.report["console"].append([text, reply])
                    return reply

                command("setworldspawn 8 144 6")
                wire_dir = root / "wire"
                wire_dir.mkdir()
                proxy = LightWireProxy(port, wire_dir, wire.capture("clientbound", CLIENTBOUND),
                                       wire.capture("serverbound", SERVERBOUND), decode_light=False)
                stack.callback(proxy.close)
                java_root = root / "java"
                ctx.logs.extend((str(java_root / "client-00/client.log"), str(java_root / "xvfb.log")))
                with _software_gl():
                    client, = stack.enter_context(client_group(java_root, 1, proxy.address,
                        client_profile="vanilla", timeout_seconds=steps.remaining(limit=65)))
                steps.client = client
                require_tools(client.list_tools(), REQUIRED_TOOLS, SCENARIO)
                java = JavaMatrixClient(PLAYER, client, proxy.address, root)
                java.wait_for_chunk((8, 144, 6))
                _arena(command)
                dry = _play(steps, command, wire, proxy, rainy=False)
                rainy = _play(steps, command, wire, proxy, rainy=True)
                shots = root / "screenshots"
                shots.mkdir()
                frame = shots / "landed.png"
                steps.call("minecraft_screenshot", {"path": str(frame)})
                _require(frame.is_file() and frame.stat().st_size > 0, "Java did not write the landed frame")
                rainy["landed_frame"] = str(frame)
            # Only score the damage after evidence collection and clean teardown.
            _require(not proxy.errors, f"fall wire failed: {proxy.errors}")
            steps.check("dry_six_block_drop_costs_three_hp", dry["observed_damage"] == 3)
            steps.check(PROVING_ASSERTION, rainy["observed_damage"] == rainy["arc"]["reset_damage"])
    except Exception as error:
        ctx.failure_scenario = {"scenario": steps.report, "error": str(error)}
        raise
    finally:
        wire_path.write_text(json.dumps(wire.events, indent=2) + "\n")
    return {"scenario": steps.report, "client_evidence": ctx.client_evidence}
