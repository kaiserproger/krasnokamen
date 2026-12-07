"""Physical 26.3 sprint swimming with real Horizon and stock Java clients."""
from __future__ import annotations

import hashlib
import json
import math
import os
import platform
import re
import statistics
import struct
import subprocess
import tempfile
import time
from concurrent.futures import ThreadPoolExecutor
from contextlib import ExitStack, contextmanager
from pathlib import Path
from threading import Condition

from .. import runtime
from ..java_clients import client_group
from ..java_matrix_client import JavaMatrixClient
from ..profiles import ProfileContext, _server_binary
from ..protocol_entities import _Cursor, _skip_metadata_value
from .gameplay import require_tools
from .horizon_lod_live import ENV_NAMES, Ctl
from .light_wire import LightWireProxy
from .probe_steps import ProbeSteps
from .protocol_lifecycle import ProtocolServer, reserve_matrix_port

SCENARIO = "java-sprint-swim"
PROVING_ASSERTION = "submerged_sprint_publishes_swimming_posture"
REQUIRED_TOOLS = frozenset({
    "minecraft_observe", "minecraft_wait_for_state_change", "minecraft_wait_ticks",
    "minecraft_wait_for_loaded_block", "minecraft_list_entities", "minecraft_screenshot",
})
PLAYERS = {"horizon": "HzWitness", "java": "JMatrix00"}
MOVES = {"move_player_pos": 25, "move_player_pos_rot": 33}
TRACKING = {"move_entity_pos", "move_entity_pos_rot", "entity_position_sync"}
GL_SOFTWARE = {"LIBGL_ALWAYS_SOFTWARE": "1", "LIBGL_DRI3_DISABLE": "1",
               "GALLIUM_DRIVER": "llvmpipe", "LP_NUM_THREADS": "4"}


class SwimWire:
    """Two passive traces; a movement milestone only schedules observations."""

    def __init__(self, content: Path):
        play = json.loads((content / "reports/packets.json").read_bytes())["play"]
        self.ids = {
            direction: {play[direction][f"minecraft:{name}"]["protocol_id"]: name for name in names}
            for direction, names in (
                ("clientbound", TRACKING | {"set_entity_data"}),
                ("serverbound", set(MOVES) | {"player_command", "player_input"}),
            )
        }
        self.rows = {role: [] for role in PLAYERS}
        self.latest = {}
        self.changed = Condition()

    def capture(self, role, direction):
        def packet(_wire, phase, packet_id, payload):
            kind = self.ids[direction].get(packet_id)
            if phase != "play" or kind is None:
                return
            row = {"ns": time.monotonic_ns(), "packet": kind, "raw": payload.hex()}
            cur = _Cursor(payload)
            if kind in MOVES:
                if len(payload) != MOVES[kind]:
                    raise ValueError(f"{kind}: wrong length {len(payload)}")
                row["position"] = struct.unpack_from(">ddd", payload)
            elif kind == "player_input":
                row["keys"] = cur.u8()
                cur.end()
            elif kind == "player_command":
                row["entity"], row["action"], row["data"] = cur.varint(), cur.varint(), cur.varint()
                cur.end()
            else:
                row["entity"] = cur.varint()
                if kind == "set_entity_data":
                    while (index := cur.u8()) != 255:
                        serializer = cur.varint()
                        if index == 0 and serializer == 0:
                            row["flags"] = cur.u8()
                        elif index == 6 and serializer == 20:
                            row["pose"] = cur.varint()
                        else:
                            _skip_metadata_value(cur, serializer)
                    cur.end()
            with self.changed:
                self.rows[role].append(row)
                if "position" in row:
                    self.latest[role] = row
                    self.changed.notify_all()
        return packet

    def reach(self, role, z, timeout, *, y=None):
        def arrived():
            row = self.latest.get(role)
            return row and row["position"][2] >= z and (y is None or row["position"][1] >= y)
        with self.changed:
            if not self.changed.wait_for(arrived, timeout):
                raise TimeoutError(f"{role} did not reach z={z}, y>={y}: {self.latest.get(role)}")
            return self.latest[role]

    def posture(self, viewer, entity, at):
        result = {"flags": 0, "pose": 0}
        for row in self.rows[viewer]:
            if row["ns"] > at:
                break
            if row["packet"] == "set_entity_data" and row["entity"] == entity:
                result.update((key, row[key]) for key in result if key in row)
        return result

    def travel(self, role, start, end):
        rows = [row for row in self.rows[role] if start <= row["ns"] <= end]
        moves = [row for row in rows if "position" in row]
        if len(moves) < 2:
            raise RuntimeError(f"{role} did not publish travel in {start}..{end}")
        return {
            "first_position": moves[0]["position"], "last_position": moves[-1]["position"],
            "motion_samples": len(moves),
            "median_dz": statistics.median(b["position"][2] - a["position"][2]
                                           for a, b in zip(moves, moves[1:])),
            "key_packets": [row["keys"] for row in rows if "keys" in row],
            "command_actions": [row["action"] for row in rows if "action" in row],
        }


def _course(command):
    commands = [
        "fill 2 143 4 21 143 36 sea_lantern", "fill 2 144 4 21 152 36 air",
        "fill 6 144 7 6 146 29 glass", "fill 10 144 7 10 146 29 glass",
        "fill 7 144 7 9 146 7 glass", "fill 7 144 29 9 146 35 stone",
        "fill 7 144 8 9 146 28 water[level=0]", "fill 7 144 24 9 144 28 stone",
        "fill 7 145 26 9 145 28 stone",
    ]
    for y, z in ((144, 23), (145, 25), (146, 27)):
        commands.append(f"fill 7 {y} {z} 9 {y} {z} stone_stairs[facing=south,half=bottom,shape=straight,waterlogged=true]")
    commands += [
        "fill 14 144 7 18 145 25 stone", "fill 14 146 7 14 146 25 glass",
        "fill 18 146 7 18 146 25 glass", "fill 15 146 7 17 146 7 glass",
        "fill 15 146 25 17 146 25 glass", "fill 15 146 8 17 146 24 water[level=0]",
        "fill 11 144 29 11 146 32 stone", "fill 12 144 7 13 145 25 stone",
        "fill 11 141 8 11 142 28 stone", "fill 11 143 8 11 146 28 air",
    ]
    for text in commands:
        command(text)
    cells = [(8, 143, 11, "sea_lantern"), (8, 144, 11, "water[level=0]"),
             (8, 146, 16, "water[level=0]"), (8, 147, 16, "air"),
             (8, 146, 27, "stone_stairs[waterlogged=true]"), (8, 146, 31, "stone"),
             (8, 147, 31, "air"), (16, 145, 11, "stone"), (16, 146, 11, "water[level=0]"),
             (16, 147, 11, "air")]
    for x, y, z, block in cells:
        text = f"execute if block {x} {y} {z} minecraft:{block}"
        reply = command(text)
        if "test passed" not in reply.lower():
            raise RuntimeError(f"lane did not satisfy {text!r}: {reply!r}")
    return cells


def _horizon_inputs():
    paths = {key: Path(value).expanduser().resolve() for key, env in ENV_NAMES.items()
             if (value := os.environ.get(env))}
    for key, env in ENV_NAMES.items():
        path = paths.get(key)
        if path is None or not (path.is_dir() if key == "resources" else os.access(path, os.X_OK)):
            raise ValueError(f"{SCENARIO} requires {env} to name the Horizon {key}")
    return paths


@contextmanager
def _software_gl():
    before = {key: os.environ.get(key) for key in GL_SOFTWARE}
    os.environ.update(GL_SOFTWARE)
    try:
        yield
    finally:
        for key, old in before.items():
            if old is None:
                os.environ.pop(key, None)
            else:
                os.environ[key] = old


def _start_horizon(ctx, stack, root, inputs, steps):
    root.mkdir()
    xvfb, display, display_log = runtime.start_xvfb(root)
    stack.callback(display_log.close)
    stack.callback(runtime.stop_process, xvfb)
    env = {**os.environ, **GL_SOFTWARE}
    env.pop("WAYLAND_DISPLAY", None)
    icd_dir = Path("/usr/share/vulkan/icd.d")
    icds = (icd_dir / "lvp_icd.json", icd_dir / f"lvp_icd.{platform.machine()}.json")
    icd = next((path for path in icds if path.is_file()), None)
    if icd is None:
        raise RuntimeError(f"{SCENARIO} needs the llvmpipe Vulkan ICD: {icds}")
    for key in ("HOME", "HORIZON_HOME", "HORIZON_LAUNCHER_HOME", "XDG_DATA_HOME", "XDG_CONFIG_HOME",
                "XDG_CACHE_HOME", "XDG_RUNTIME_DIR"):
        path = root / key.lower()
        path.mkdir(mode=0o700)
        env[key] = str(path)
    env.update(DISPLAY=display, SDL_VIDEODRIVER="x11", VK_DRIVER_FILES=str(icd), HORIZON_NO_AUDIO="1",
               HORIZON_LAUNCHER_NO_SELF_UPDATE="1", ALSOFT_DRIVERS="null",
               PULSE_SERVER="unix:/nonexistent", PIPEWIRE_REMOTE="/nonexistent")
    game = root / "game"
    game.mkdir()
    socket = Path(stack.enter_context(tempfile.TemporaryDirectory(prefix="swim-ctl-", dir="/tmp"))) / "ctl.sock"
    log_path = root / "client.log"
    log = stack.enter_context(log_path.open("wb"))
    command = [str(inputs["client"]), "--control-socket", str(socket), "--offscreen",
               "--resources", str(inputs["resources"]), "--game-dir", str(game), "--render-distance", "4"]
    ctx.logs.extend((str(log_path), str(root / "xvfb.log")))
    process = subprocess.Popen(command, cwd=root, env=env, stdout=log, stderr=subprocess.STDOUT,
                               start_new_session=True)
    stack.callback(runtime.stop_process, process)
    runtime._wait_for_file(socket, steps.remaining(limit=55), process)
    return Ctl(inputs["ctl"], socket, root, env, steps.remaining(limit=20), steps.report["horizon_controls"])


def _java_keys(display):
    if not re.fullmatch(r":\d+", display):
        raise RuntimeError(f"not a private Java Xvfb display: {display!r}")
    env = {**os.environ, "DISPLAY": display}
    tree = subprocess.check_output(["xwininfo", "-root", "-tree"], env=env, text=True, timeout=5)
    windows = [ident for ident, width, height in re.findall(
        r"^\s+(0x[0-9a-f]+).*?\s(\d+)x(\d+)[+-]\d+[+-]\d+", tree, re.M)
        if int(width) >= 640 and int(height) >= 360]
    if len(windows) != 1:
        raise RuntimeError(f"no unique Java window on harness display: {tree}")
    subprocess.run(["xdotool", "windowfocus", str(int(windows[0], 16))], env=env, check=True, timeout=5)

    def key(name, action):
        value = "Control_L" if name == "ctrl" else name
        subprocess.run(["xdotool", {"down": "keydown", "up": "keyup"}[action], value],
                       env=env, check=True, timeout=5)
    return key


@contextmanager
def _held(key, *keys):
    with ExitStack() as release:
        for name in keys:
            key(name, "down")
            release.callback(key, name, "up")
        yield


def _position(command, name, field):
    reply = command(f"data get entity {name} {field}")
    value = re.search(r"has the following entity data: ([^\r\n]+)", reply)
    if value is None:
        raise RuntimeError(f"missing authoritative {name}.{field}: {reply!r}")
    if field == "Air":
        return int(value[1].rstrip("s"))
    return [float(part.rstrip("dD")) for part in value[1][1:-1].split(", ")]


def _java_actor(java, entity):
    rows = java.call("minecraft_list_entities", {"radius": 32, "limit": 32})["entities"]
    return next((row for row in rows if row["entity_id"] == entity), None)


def _play(steps, java, hz, xkey, command, wire, ids):
    shots = steps.artifact_dir / "screenshots"
    shots.mkdir()

    def shot(viewer, label, entity):
        path = shots / f"{label}-{viewer}.png"
        begin = time.monotonic_ns()
        if viewer == "horizon":
            hz("screenshot", path)
        else:
            java.call("minecraft_screenshot", {"path": str(path)})
        end = time.monotonic_ns()
        state = hz("state")["player"] if viewer == "horizon" else _java_actor(java, entity)
        if not path.is_file() or path.stat().st_size == 0 or state is None:
            raise RuntimeError(f"{viewer} did not capture {label} or track actor {entity}")
        return {"frame": str(path), "ns": [begin, end], "state_ns": time.monotonic_ns(), "entity": state,
                "wire": wire.posture(viewer, entity, end)}

    def java_hud():
        with _held(xkey, "F1"):
            java.wait_ticks(2)

    def setup(role, peer, *, wade):
        (x, y), (px, py, yaw, pitch) = ((16.5, 146), (13.5, 146, -90, 3)) if wade else (
            (8.5, 144.15), (11.65, 143.3, 90, 7))
        command(f"teleport {PLAYERS[peer]} {px} {py} 13.0 {yaw} {pitch}")
        command(f"teleport {PLAYERS[role]} {x} {y} 10.0 0 0")
        java.wait_ticks(6)
        hz("wait", 6)
        pos = _position(command, PLAYERS[role], "Pos")
        if abs(pos[0] - x) > .15 or abs(pos[2] - 10.0) > .15:
            raise RuntimeError(f"{role} did not reach starting cell {(x, y, 10.0)}: {pos}")
        return pos

    with ThreadPoolExecutor(max_workers=2) as pool:
        def both(label, entity):
            frames = {viewer: pool.submit(shot, viewer, label, entity) for viewer in PLAYERS}
            return {viewer: future.result() for viewer, future in frames.items()}

        java_hud()
        for role, peer in (("horizon", "java"), ("java", "horizon")):
            if role == "java":
                java_hud()
                hz("key", "f1", "tap")
            name, entity = PLAYERS[role], ids[role]
            key = (lambda button, action: hz("key", button, action)) if role == "horizon" else xkey
            case = steps.report["actors"][role] = {}
            wade = case["wade"] = {"start": setup(role, peer, wade=True)}
            started = time.monotonic_ns()
            with _held(key, "w"):
                wire.reach(role, 12, steps.remaining(limit=6))
                wade["frames"] = both(f"{role}-wade", entity)
                wade["end"] = _position(command, name, "Pos")
                wade["travel"] = wire.travel(role, started, time.monotonic_ns())

            swim = case["swim"] = {"start": setup(role, peer, wade=False)}
            started = time.monotonic_ns()
            with _held(key, "ctrl", "w"):
                wire.reach(role, 11.25, steps.remaining(limit=6))
                swim["first_person"] = both(f"{role}-swim-first", entity)
                if role == "horizon":
                    hz("key", "f5", "tap")
                wire.reach(role, 12.75, steps.remaining(limit=6))
                swim["frames"] = both("horizon-swim-third" if role == "horizon" else "java-swim-side", entity)
                swim["end"] = _position(command, name, "Pos")
                swim["air"] = _position(command, name, "Air")
                swim["travel"] = wire.travel(role, started, time.monotonic_ns())

            command(f"teleport {PLAYERS[peer]} 11.5 147.0 30.5 90 0")
            with _held(key, "ctrl", "w", "space"):
                case["exit_milestone"] = wire.reach(role, 29.5, steps.remaining(limit=12), y=147)
            java.wait_ticks(12)
            hz("wait", 12)
            case["exit"] = {"end": _position(command, name, "Pos"), "air": _position(command, name, "Air"),
                            "frames": both(f"{role}-water-exit", entity)}
            if role == "horizon":
                hz("key", "f5", "tap")
                hz("key", "f5", "tap")


def _judge(steps):
    def posture(phase, pose, swim):
        return all(frame["wire"]["pose"] == pose and (frame["wire"]["flags"] & 0x10 != 0) == swim
                   for frame in phase["frames"].values())

    cases = steps.report["actors"]
    for role, case in cases.items():
        wade, swim, exit_ = (case[phase] for phase in ("wade", "swim", "exit"))
        keys = wade["travel"]["key_packets"]
        steps.check(f"{role}_wades_upright_without_sprint", 1 in keys and not any(key & 0x40 for key in keys)
                    and wade["end"][1] == 146 and wade["end"][2] >= 12 and posture(wade, 0, False))
        travel = swim["travel"]
        steps.check(f"{role}_physically_sprints_faster_underwater", 65 in travel["key_packets"]
                    and 1 in travel["command_actions"] and swim["end"][1] < 145 and swim["end"][2] >= 12.75
                    and swim["air"] < 300 and travel["median_dz"] > 1.35 * wade["travel"]["median_dz"])
        steps.check(f"{role}_stands_after_dry_exit", exit_["end"][1] == 147 and exit_["end"][2] >= 29.5
                    and exit_["air"] == 300 and posture(exit_, 0, False))
    steps.check(PROVING_ASSERTION, all(posture(case["swim"], 3, True)
                and all(frame["wire"]["flags"] & 0x08 for frame in case["swim"]["frames"].values())
                for case in cases.values()))
    steps.check("stock_java_observes_swimming_body", all(
        (actor := case["swim"]["frames"]["java"]["entity"])["pose"].lower() == "swimming"
        and actor["swimming"] is True
        and abs(actor["bounding_box"]["max_y"] - actor["bounding_box"]["min_y"] - .6) < .02
        for case in cases.values()))
    hz = cases["horizon"]["swim"]
    steps.check("horizon_first_and_third_person_use_swimming_eye_height", all(
        abs((actor := frame["horizon"]["entity"])["eye"][1] - actor["position"][1] - .4) < .02
        for frame in (hz["first_person"], hz["frames"])))


def run(ctx: ProfileContext) -> dict:
    """Own server, two clients and observations; the named profile writes result.json."""
    if ctx.client != "java" or ctx.platform is not None or ctx.plugins_dir is not None:
        raise ValueError(f"{SCENARIO} needs --client java without Loader or plugins")
    if ctx.extra_args or not os.environ.get("KRASNOKAMEN_SERVER_BINARY"):
        raise ValueError(f"{SCENARIO} needs a pinned KRASNOKAMEN_SERVER_BINARY and no extra arguments")
    timeout = 180.0 if ctx.timeout_seconds is None else ctx.timeout_seconds
    if not math.isfinite(timeout) or timeout <= 0:
        raise ValueError(f"{SCENARIO} timeout must be finite and positive")
    inputs = _horizon_inputs()
    binary = _server_binary(ctx)
    content = Path(os.environ.get("KRASNOKAMEN_SERVER_VANILLA_DATA_DIR", runtime.REPO_ROOT / "data/vanilla")).resolve()
    if json.loads((content / "version.json").read_bytes()).get("id") != "26.3":
        raise ValueError(f"{SCENARIO} needs 26.3 server content: {content}")
    root = (ctx.artifact_dir / SCENARIO).resolve()
    root.mkdir(parents=True)
    wire = SwimWire(content)
    with binary.open("rb") as stream:
        server_sha = hashlib.file_digest(stream, "sha256").hexdigest()
    with inputs["client"].open("rb") as stream:
        horizon_sha = hashlib.file_digest(stream, "sha256").hexdigest()
    ctx.client_evidence.update(server_binary_path=str(binary), server_binary_sha256=server_sha,
                               world_dir=str(root / "server/world"), seed=81,
                               horizon_client_path=str(inputs["client"]), horizon_client_sha256=horizon_sha,
                               probe_scope=SCENARIO, headless=False)
    steps = ProbeSteps(None, root, timeout, SCENARIO)
    steps.report.update(horizon_controls=[], actors={}, console=[])
    try:
        with steps, ExitStack() as stack:
            plugins = root / "plugins"
            plugins.mkdir()
            port = reserve_matrix_port()
            server = stack.enter_context(ProtocolServer(
                binary=binary, run_dir=root / "server", port=port, dashboard_port=reserve_matrix_port(exclude=port),
                vanilla_data=content, seed=81, view_distance=4, plugins_dir=plugins, command_timeout_seconds=25))
            server.config_overrides = {"server": {"spawn_protection": 0}}
            ctx.logs.append(str(server.log_path))
            server.start(timeout=steps.remaining(limit=75))
            stack.callback(server.stop)

            def command(text):
                reply = server.command(text)
                steps.report["console"].append([text, reply])
                return reply

            for text in ("setworldspawn 12 144 5", "difficulty peaceful", "time set noon",
                         "gamerule minecraft:spawn_mobs false", "gamerule minecraft:advance_time false"):
                command(text)
            proxies = {}
            for role in PLAYERS:
                folder = root / f"{role}-wire"
                folder.mkdir()
                proxy = LightWireProxy(server.port, folder, wire.capture(role, "clientbound"),
                                       wire.capture(role, "serverbound"), decode_light=False)
                proxies[role] = proxy
                stack.callback(proxy.close)
            jroot = root / "java"
            jaddr = proxies["java"].address
            with _software_gl():
                java_client, = stack.enter_context(client_group(jroot, 1, jaddr, client_profile="vanilla",
                                                               timeout_seconds=steps.remaining(limit=65)))
            steps.client = java_client
            ctx.logs.extend((str(jroot / "client-00/client.log"), str(jroot / "xvfb.log")))
            require_tools(java_client.list_tools(), REQUIRED_TOOLS, SCENARIO)
            java = JavaMatrixClient(PLAYERS["java"], java_client, jaddr, root)
            java.wait_for_chunk((12, 144, 5))
            xkey = _java_keys(json.loads((jroot / "group.json").read_bytes())["display"])
            steps.report["geometry"] = _course(command)
            hroot = root / "horizon"
            hz = _start_horizon(ctx, stack, hroot, inputs, steps)
            hz("connect", proxies["horizon"].address, PLAYERS["horizon"])
            hz("wait-for", "loaded", "--timeout", steps.remaining(limit=45))
            if "Horizon renderer: llvmpipe" not in (hroot / "client.log").read_text(errors="replace"):
                raise RuntimeError(f"{SCENARIO} requires the private software Horizon renderer")
            for name in PLAYERS.values():
                command(f"gamemode survival {name}")
            java_id = java.call("minecraft_observe")["player"]["entity_id"]
            peer = java.wait_until(lambda: next((row for row in java.call("minecraft_list_entities", {
                "radius": 32, "limit": 32})["entities"] if row["name"] == PLAYERS["horizon"]
                and row["entity_type"] == "minecraft:player"), None), description="real Horizon peer",
                timeout_seconds=steps.remaining(limit=12))
            ids = steps.report["ids"] = {"java": java_id, "horizon": peer["entity_id"]}
            ctx.client_evidence["headless"] = False
            _play(steps, java, hz, xkey, command, wire, ids)
            for role, proxy in proxies.items():
                if proxy.errors:
                    raise RuntimeError(f"{role} wire failed: {proxy.errors}")
            _judge(steps)
    except Exception as error:
        ctx.failure_scenario = {"scenario": steps.report, "error": str(error)}
        raise
    finally:
        (root / "wire.json").write_text(json.dumps(wire.rows, separators=(",", ":")) + "\n")
    return {"scenario": steps.report, "client_evidence": ctx.client_evidence}
