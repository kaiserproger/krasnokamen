"""A normally equipped skeleton faces a real Java target and a Horizon witness."""
from __future__ import annotations

from contextlib import ExitStack
from dataclasses import dataclass, field
import hashlib
import json
import math
import os
from pathlib import Path
from threading import Condition
import time
import uuid

from .. import runtime
from ..java_clients import client_group
from ..java_matrix_client import JavaMatrixClient
from ..profiles import ProfileContext, _server_binary
from ..protocol_entities import _Cursor, _skip_lp_vec3, _skip_metadata_value
from ..protocol_observations import decode_stack
from . import java_sprint_swim as mixed
from .fauna_float import _client_ticks, _ticks
from .gameplay import require_tools
from .light_wire import LightWireProxy
from .probe_steps import ProbeSteps
from .protocol_lifecycle import ProtocolServer, reserve_matrix_port

SCENARIO = "mob-skeleton-bow"
PROVING_ASSERTION = "armed_skeleton_aims_before_its_arrow"
JAVA, HORIZON = mixed.PLAYERS["java"], mixed.PLAYERS["horizon"]
SKELETON = "minecraft:skeleton"
BOW = "minecraft:bow"
SELECTOR = f"@e[type={SKELETON},limit=1]"


@dataclass
class Witness:
    actor: tuple[int, str] | None = None
    removed: bool = False
    main_hand: str | None = None
    equipped: bool = False
    flags: dict[int, int] = field(default_factory=dict)
    draw_ns: int | None = None
    arrows: list[dict] = field(default_factory=list)
    events: list[dict] = field(default_factory=list)
    marker: bytes = b""

    @property
    def drawing(self) -> bool:
        return (self.main_hand == BOW and self.flags.get(8, 0) & 3 == 1
                and bool(self.flags.get(15, 0) & 4))


class SkeletonWire:
    def __init__(self, content: Path):
        reports = content / "reports"
        packets = json.loads((reports / "packets.json").read_bytes())["play"]["clientbound"]
        self.packets = {packets[f"minecraft:{name}"]["protocol_id"]: name for name in (
            "add_entity", "remove_entities", "set_equipment", "set_entity_data", "system_chat")}
        registries = json.loads((reports / "registries.json").read_bytes())
        entities = registries["minecraft:entity_type"]["entries"]
        self.skeleton = entities[SKELETON]["protocol_id"]
        self.arrow = entities["minecraft:arrow"]["protocol_id"]
        self.items = {item["protocol_id"]: key
                      for key, item in registries["minecraft:item"]["entries"].items()}
        self.roles = {role: Witness() for role in ("java", "horizon")}
        self.changed = Condition()

    def receive(self, role):
        witness = self.roles[role]

        def observe(_wire, phase, packet_id, raw):
            kind = self.packets.get(packet_id)
            if phase != "play" or kind is None:
                return
            with self.changed:
                if self._packet(witness, kind, raw):
                    self.changed.notify_all()

        return observe

    def _packet(self, w, kind, raw):
        if kind == "system_chat":
            if w.marker and w.marker in raw:
                w.marker = b""
                return True
            return False
        cur = _Cursor(raw)
        entity = cur.varint()
        now = time.monotonic_ns()
        event = {"packet": kind, "entity": entity, "ns": now}
        if kind == "add_entity":
            identity = cur.take(16)
            species = cur.varint()
            if species == self.skeleton:
                if w.actor is not None:
                    raise RuntimeError("fixture sent a second skeleton spawn")
                w.actor = (entity, str(uuid.UUID(bytes=identity)))
                event["uuid"] = w.actor[1]
            elif species == self.arrow and w.actor is not None:
                cur.take(24)  # XYZ
                _skip_lp_vec3(cur)
                cur.take(3)  # pitch, entity yaw, head yaw
                owner = cur.varint()  # Arrow spawn_data is its owner's wire entity ID.
                cur.end()
                if owner != w.actor[0]:
                    return False
                event.update(uuid=str(uuid.UUID(bytes=identity)), owner=owner,
                             held=w.main_hand, draw_ns=w.draw_ns)
                w.arrows.append(event)
            else:
                return False
        elif w.actor is None:
            return False
        elif kind == "remove_entities":
            if w.actor[0] not in [cur.varint() for _ in range(entity)]:
                return False
            cur.end()
            w.removed = True
            event["entity"] = w.actor[0]
        elif entity != w.actor[0]:
            return False
        elif kind == "set_equipment":
            while True:
                slot = cur.u8()
                stack, cur.off = decode_stack(raw, cur.off)
                if slot & 127 == 0:
                    w.equipped = True
                    w.main_hand = self.items[stack["item_id"]] if stack else None
                    event["main_hand"] = w.main_hand
                if not slot & 128:
                    break
            cur.end()
        else:  # set_entity_data
            flags = {}
            while (index := cur.u8()) != 255:
                serializer = cur.varint()
                if index in (8, 15) and serializer == 0:
                    flags[index] = cur.u8()
                else:
                    _skip_metadata_value(cur, serializer)
            cur.end()
            w.flags.update(flags)
            event["flags"] = flags
        if w.drawing and w.draw_ns is None:
            w.draw_ns = now
        w.events.append(event)
        return True

    def wait(self, steps, predicate, label):
        with self.changed:
            if not self.changed.wait_for(predicate, timeout=steps.remaining(limit=10)):
                raise RuntimeError(f"{SCENARIO}: no wire fence for {label}")

    def fence(self, steps, command, label):
        marker = f"skeleton-bow-{label}"
        with self.changed:
            for w in self.roles.values():
                w.marker = marker.encode()
        command(f'tellraw @a {{"text":"{marker}"}}')
        self.wait(steps, lambda: all(not w.marker for w in self.roles.values()), label)


def _play(steps, server, command, java, horizon, wire, proxies):
    java.wait_for_chunk((8, 144, 8))
    command("fill 2 143 2 17 143 17 minecraft:stone")
    command("fill 2 144 2 17 151 17 minecraft:air")
    # The unarmed skeleton can still land melee hits. Keep its survival target
    # from being knocked off the platform without changing the combat rules.
    command("fill 2 144 16 17 146 16 minecraft:stone")
    blocks = [(x, y, z, block) for x, z in ((8, 5), (8, 13), (10, 9))
              for y, block in ((143, "stone"), (144, "air"))]
    for x, y, z, block in (*blocks, (8, 144, 16, "stone")):
        reply = command(f"execute if block {x} {y} {z} minecraft:{block}")
        if "test passed" not in reply.lower():
            raise RuntimeError(f"{SCENARIO}: arena block {(x, y, z)} is not {block}: {reply!r}")
    command(f"gamemode survival {JAVA}")
    java.teleport_to(8.5, 144, 13.5)
    java.look_at(8.5, 145.2, 5.5)
    command(f"effect give {JAVA} minecraft:resistance 90 4 true")
    command(f"gamemode creative {HORIZON}")
    command(f"teleport {HORIZON} 10.5 144 9.5")
    horizon("wait-for", "loaded", "--timeout", steps.remaining(limit=15))
    view = horizon("state")
    if view["gamemode"] != "creative" or math.dist(view["player"]["position"], (10.5, 144, 9.5)) > 0.25:
        raise RuntimeError(f"{SCENARIO}: Horizon did not load the arena at the witness position")
    steps.report["horizon_arena_position"] = view["player"]["position"]
    command("tick freeze")
    command(f"summon {SKELETON} 8.5 144 5.5")
    roles = wire.roles.values()
    wire.wait(steps, lambda: all(w.actor and w.equipped for w in roles), "naturally equipped spawn")
    actors = {w.actor for w in roles}
    if len(actors) != 1 or any(w.main_hand != BOW or w.removed for w in roles):
        raise RuntimeError(f"{SCENARIO}: observers did not receive the same normally equipped skeleton")
    actor_id, actor_uuid = actors.pop()
    steps.report["actor"] = {"id": actor_id, "uuid": actor_uuid}
    screenshots = steps.report["screenshots"] = {}

    def confirm_java_target():
        state = java.snapshot()
        actor = next((mob for mob in state.get("entities", ()) if mob["id"] == actor_id), None)
        if (state["in_play"] is not True or not state["health"] or actor is None
                or actor["uuid"] != actor_uuid or actor["type"] != SKELETON
                or math.dist(actor["position"], state["position"]) > 12):
            raise RuntimeError(f"{SCENARIO}: live Java target is not in reach of the same skeleton")
        return {"player": state["position"], "skeleton": actor["position"], "health": state["health"]}

    def capture(label):
        # The proxy sees packets before forwarding them. Read the actual client
        # entity and let Horizon process client ticks before capturing the frame.
        row = next((mob for mob in horizon("entities")["entities"] if mob["id"] == actor_id), None)
        if row is None or row["type"] != SKELETON:
            raise RuntimeError(f"{SCENARIO}: Horizon did not track the fixture skeleton at {label}")
        x, y, z = row["pos"]
        horizon("look-at", x, y + 1.2, z)
        horizon("wait", 2)
        tick = _ticks(server)
        start = time.monotonic_ns()
        path = steps.artifact_dir / f"{label}.png"
        horizon("screenshot", path)
        end = time.monotonic_ns()
        if not path.is_file() or not path.stat().st_size or _ticks(server) != tick:
            raise RuntimeError(f"{SCENARIO}: {label} did not produce a frame at a frozen server tick")
        screenshots[label] = {"path": str(path), "begin_ns": start, "end_ns": end, "game_tick": tick}

    def step(count, label):
        before = _ticks(server)
        command(f"tick step {count}")
        _client_ticks(horizon, count + 8)
        after = _ticks(server)
        if after - before != count:
            raise RuntimeError(f"{SCENARIO}: expected {count} ticks at {label}, measured {after - before}")
        wire.fence(steps, command, label)
        steps.report["tick_steps"].append([label, before, after])
        if any(proxy.errors for proxy in proxies.values()) or any(w.removed for w in roles):
            raise RuntimeError(f"{SCENARIO}: lost the actor or a wire observer at {label}")

    wire.fence(steps, command, "spawn")
    horizon("wait", 2)
    steps.report["java_target_before_shot"] = confirm_java_target()
    capture("idle")
    # The AI draws for twenty game ticks. Step in five-tick increments so the
    # draw can be captured while the server is frozen, not in a wall-clock race.
    for index in range(20):
        step(5, f"armed-{index}")
        if "draw" not in screenshots and all(w.drawing and not w.arrows for w in roles):
            capture("draw")
        if all(w.arrows for w in roles):
            break
    if not all(w.arrows for w in roles):
        raise RuntimeError(f"{SCENARIO}: both observers did not receive a real owned arrow")
    first = [w.arrows[0] for w in roles]
    if len({(arrow["entity"], arrow["uuid"]) for arrow in first}) != 1 or any(
            arrow["held"] != BOW for arrow in first):
        raise RuntimeError(f"{SCENARIO}: first arrow was not witnessed from the same armed actor")
    steps.check(PROVING_ASSERTION, all(
        arrow["draw_ns"] is not None and arrow["draw_ns"] < arrow["ns"] for arrow in first))
    draw = screenshots.get("draw")
    steps.check("draw_frame_is_fenced_before_same_arrow", draw is not None and all(
        arrow["draw_ns"] < draw["begin_ns"] < draw["end_ns"] < arrow["ns"] for arrow in first))

    command(f"item replace entity {SELECTOR} weapon.mainhand with minecraft:air")
    # Equipment updates while frozen; the archer goal clears its pose on the
    # next game tick. Observe the empty hands before starting that tick window.
    wire.wait(steps, lambda: all(w.main_hand is None for w in roles), "empty main hand")
    baseline = [len(w.arrows) for w in roles]
    # Longer than one normal-difficulty draw/shot cycle, with the same target
    # still in range and the actor both alive and tracked at the end.
    step(90, "disarmed")
    alive = command(f"data get entity {SELECTOR} Health")
    if "entity data:" not in alive or float(alive.split("entity data:")[-1].strip().removesuffix("f")) <= 0:
        raise RuntimeError(f"{SCENARIO}: disarmed actor was not alive at the end: {alive!r}")
    steps.report["java_target_after_disarm"] = confirm_java_target()
    capture("disarmed")
    steps.check("living_disarmed_skeleton_does_not_shoot", [len(w.arrows) for w in roles] == baseline
                and all(w.main_hand is None and not (w.flags.get(8, 0) & 1)
                        and not (w.flags.get(15, 0) & 4) for w in roles))
    steps.report["passed"] = True


def run(ctx: ProfileContext) -> dict:
    if ctx.client != "java" or ctx.platform is not None or ctx.plugins_dir is not None or ctx.extra_args:
        raise ValueError(f"{SCENARIO} requires entities --client java without Loader or plugins")
    if not os.environ.get("KRASNOKAMEN_SERVER_BINARY") or os.environ.get("KRASNOKAMEN_JAVA_VERSION") != "26.3":
        raise ValueError(f"{SCENARIO} requires a pinned server and Java 26.3")
    timeout = 180.0 if ctx.timeout_seconds is None else ctx.timeout_seconds
    if not math.isfinite(timeout) or timeout <= 0:
        raise ValueError(f"{SCENARIO} timeout must be finite and positive")
    inputs = mixed._horizon_inputs()
    binary = _server_binary(ctx)
    content = Path(os.environ.get("KRASNOKAMEN_SERVER_VANILLA_DATA_DIR", runtime.REPO_ROOT / "data/vanilla")).resolve()
    if json.loads((content / "version.json").read_bytes())["id"] != "26.3":
        raise ValueError(f"{SCENARIO} requires 26.3 server content")
    root = ctx.artifact_dir / SCENARIO
    root.mkdir()
    for label, path in (("server_binary", binary), ("horizon_client", inputs["client"])):
        with path.open("rb") as stream:
            ctx.client_evidence.update({f"{label}_path": str(path),
                                        f"{label}_sha256": hashlib.file_digest(stream, "sha256").hexdigest()})
    ctx.client_evidence.update(probe_scope=SCENARIO, headless=False)
    wire = SkeletonWire(content)
    steps = ProbeSteps(None, root, timeout, SCENARIO)
    steps.report.update(horizon_controls=[], console=[], tick_steps=[])
    try:
        with steps, ExitStack() as stack:
            port = reserve_matrix_port()
            plugins = root / "plugins"
            plugins.mkdir()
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

            for text in ("setworldspawn 8 144 8", "difficulty normal", "time set midnight",
                         "gamerule minecraft:advance_time false", "gamerule minecraft:spawn_mobs false",
                         "gamerule minecraft:natural_health_regeneration false"):
                command(text)
            proxies = {}
            for role in wire.roles:
                directory = root / f"{role}-wire"
                directory.mkdir()
                proxy = LightWireProxy(port, directory, wire.receive(role), decode_light=False)
                stack.callback(proxy.close)
                proxies[role] = proxy
            java_root = root / "java"
            address = proxies["java"].address
            with mixed._software_gl():
                client, = stack.enter_context(client_group(java_root, 1, address,
                    client_profile="vanilla", timeout_seconds=steps.remaining(limit=55)))
            ctx.logs.extend((str(java_root / "client-00/client.log"), str(java_root / "xvfb.log")))
            require_tools(client.list_tools(), {"minecraft_observe", "minecraft_list_entities",
                          "minecraft_wait_for_loaded_block", "minecraft_look"}, SCENARIO)
            java = JavaMatrixClient(JAVA, client, address, root, fixture_command=command)
            horizon = mixed._start_horizon(ctx, stack, root / "horizon", inputs, steps)
            horizon("connect", proxies["horizon"].address, HORIZON)
            horizon("wait-for", "loaded", "--timeout", steps.remaining(limit=45))
            _play(steps, server, command, java, horizon, wire, proxies)
    except Exception as error:
        ctx.failure_scenario = {"scenario": steps.report, "error": str(error)}
        raise
    finally:
        (root / "skeleton-wire.json").write_text(json.dumps(
            {role: w.events for role, w in wire.roles.items()}, indent=2) + "\n")
    return {"scenario": steps.report, "client_evidence": ctx.client_evidence}
