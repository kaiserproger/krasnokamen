"""Hear the inherited footstep sent by a real mob through an isolated Horizon client."""
from __future__ import annotations

from contextlib import ExitStack
from hashlib import file_digest
import json
import math
import os
from pathlib import Path
import re
import struct
import subprocess
from tempfile import TemporaryDirectory
from threading import Event

from .. import runtime
from ..audio import SoundCapture, private_audio_preflight
from ..profiles import ProfileContext
from .horizon_lod_live import Ctl, ENV_NAMES
from .light_wire import LightWireProxy, Reader
from .protocol_lifecycle import ProtocolServer, reserve_matrix_port

CASES = {
    "creeper-footsteps": ("creeper", "minecraft:block.stone.step"),
    "cave-spider-footsteps": ("cave_spider", "minecraft:entity.spider.step"),
}
ASSERTION = "moving_mob_sends_audible_inherited_step"
LISTENER = "SoundEar"


def validate_args(ctx: ProfileContext) -> dict[str, Path]:
    if ctx.scenario_id not in CASES or ctx.extra_args or ctx.platform or ctx.plugins_dir:
        raise ValueError("run scenario creeper-footsteps or cave-spider-footsteps with the sealed Horizon kit")
    kit = {}
    for key, variable in ENV_NAMES.items():
        value = os.environ.get(variable)
        path = Path(value).resolve() if value else None
        if path is None or not (path.is_dir() if key == "resources" else path.is_file() and os.access(path, os.X_OK)):
            raise ValueError(f"mob-footsteps requires {variable} for the Horizon kit")
        kit[key] = path
    return kit


class SoundWire:
    """Observe only the connection that carries audio to the isolated listener."""

    def __init__(self, data: Path):
        registry = json.loads((data / "reports/registries.json").read_bytes())
        entries = registry["minecraft:sound_event"]["entries"]
        self.ids = {entry["protocol_id"]: name for name, entry in entries.items()}
        play = json.loads((data / "reports/packets.json").read_bytes())["play"]["clientbound"]
        self.packet_ids = {play[f"minecraft:{name}"]["protocol_id"]: name
                           for name in ("system_chat", "sound", "sound_entity")}
        self.marker = b""
        self.delivered = Event()
        self.events = []

    def observe(self, _wire, stage, ident, payload):
        kind = self.packet_ids.get(ident) if stage == "play" else None
        if kind == "system_chat":
            if self.marker and self.marker in payload:
                self.delivered.set()
        elif kind is not None:
            reader = Reader(payload)
            holder = reader.varint()
            if holder:
                name = self.ids[holder - 1]
            else:
                name = reader.take(reader.varint()).decode()
                if reader.take(1) == b"\x01":
                    reader.take(4)
            event = {"kind": kind, "id": name, "source": reader.varint()}
            if kind == "sound":
                event["position"] = [value / 8 for value in struct.unpack(">iii", reader.take(12))]
            else:
                event["entity"] = reader.varint()
            event["volume"], event["pitch"], event["seed"] = struct.unpack(">ffq", reader.take(16))
            if reader.offset != len(payload):
                raise ValueError(f"trailing {kind} packet bytes")
            self.events.append(event)

    def fence(self, server: ProtocolServer, label: str):
        self.delivered.clear()
        self.marker = label.encode()
        server.command(f'tellraw {LISTENER} {{"text":"{label}"}}')
        if not self.delivered.wait(10):
            raise RuntimeError(f"Horizon did not receive {label}")


def _launch(stack: ExitStack, artifact: Path, kit: dict[str, Path], sink: str, timeout: float, commands: list) -> Ctl:
    root = artifact / "horizon"
    root.mkdir()
    weston, display, weston_log = runtime.start_weston(root)
    stack.callback(weston_log.close)
    stack.callback(runtime.stop_process, weston)
    sock = Path(stack.enter_context(TemporaryDirectory(prefix="footstep-ctl-", dir="/tmp"))) / "ctl.sock"
    env = os.environ.copy()
    # Keep XDG_RUNTIME_DIR on the verified PipeWire graph; isolate persisted client files.
    for key in ("HOME", "HORIZON_HOME", "HORIZON_LAUNCHER_HOME", "XDG_DATA_HOME", "XDG_CONFIG_HOME", "XDG_CACHE_HOME"):
        folder = root / key.lower()
        folder.mkdir(mode=0o700)
        env[key] = str(folder)
    for key in ("WAYLAND_DISPLAY", "HORIZON_NO_AUDIO", "PIPEWIRE_NODE"):
        env.pop(key, None)
    alsa = root / "audio.conf"
    alsa.write_text(Path(env["ALSA_CONFIG_PATH"]).read_text().replace('device "agents-null"', f'device "{sink}"'))
    runtime.use_weston(env, display)
    env.update(ALSA_CONFIG_PATH=str(alsa), PULSE_SINK=sink, HORIZON_LAUNCHER_NO_SELF_UPDATE="1")
    game = root / "game"
    game.mkdir()
    client_log = stack.enter_context((root / "client.log").open("wb"))
    proc = subprocess.Popen([str(kit["client"]), "--control-socket", str(sock), "--offscreen",
                             "--resources", str(kit["resources"]), "--game-dir", str(game), "--render-distance", "4"],
                            cwd=root, env=env, stdout=client_log, stderr=subprocess.STDOUT, start_new_session=True)
    stack.callback(runtime.stop_process, proc)
    runtime._wait_for_file(sock, timeout, proc)
    return Ctl(kit["ctl"], sock, root, env, timeout, commands)


def _sink_inputs(sink: str) -> list:
    sinks = json.loads(subprocess.check_output(["pactl", "-f", "json", "list", "sinks"], timeout=10))
    index = next(s["index"] for s in sinks if s["name"] == sink)
    inputs = json.loads(subprocess.check_output(["pactl", "-f", "json", "list", "sink-inputs"], timeout=10))
    return [stream for stream in inputs if stream["sink"] == index]


def _ticks(server: ProtocolServer) -> int:
    reply = server.query("time query gametime")
    match = re.search(r"The time is (\d+)", reply)
    if not match:
        raise RuntimeError(f"cannot read server gametime: {reply!r}")
    return int(match[1])


def _feet(server: ProtocolServer, selector: str) -> list[float]:
    reply = server.query(f"data get entity {selector} Pos")
    match = re.search(r"\[\s*([-+\d.eE]+)d?,\s*([-+\d.eE]+)d?,\s*([-+\d.eE]+)d?\s*\]", reply)
    if not match:
        raise RuntimeError(f"cannot read {selector} feet: {reply!r}")
    return [float(value) for value in match.groups()]


def _trial(server, wire, ctl, capture, species, stationary):
    selector = f"@e[type=minecraft:{species},limit=1]"
    phase = "stationary" if stationary else "approach"
    nbt = "{NoAI:1b}" if stationary else "{}"
    server.command(f"summon minecraft:{species} 8.5 144 22.5 {nbt}")
    wire.fence(server, f"footstep-{phase}-start")
    mobs = [mob for mob in ctl("entities")["entities"] if mob["type"] == f"minecraft:{species}"]
    if len(mobs) != 1:
        raise RuntimeError(f"expected one {species} in Horizon before {phase}: {mobs}")
    initial = _feet(server, selector)
    pcm_start, wire_start = capture.position(), len(wire.events)
    tick_start = _ticks(server)
    server.console("tick sprint 40", "tick sprint finished")
    tick_end = _ticks(server)
    final = _feet(server, selector)
    wire.fence(server, f"footstep-{phase}-end")
    events = wire.events[wire_start:]
    capture.sample(0.45, ())
    pcm = capture.segment(pcm_start, capture.position(), ())
    movement = math.dist(initial[::2], final[::2])
    if tick_end - tick_start not in (40, 41) or not (movement < .01 if stationary else movement > 1.7):
        raise RuntimeError(f"invalid {phase} movement: {movement} in {tick_end - tick_start} ticks")
    # Destroy it outside the listener's range so there is no unrelated death cue.
    cutoff = len(wire.events)
    server.command(f"teleport {selector} 40.5 144 40.5")
    server.command(f"kill {selector}")
    server.console("tick sprint 24", "tick sprint finished")
    wire.fence(server, f"footstep-{phase}-cleanup")
    if any(event["id"].endswith(".death") for event in wire.events[cutoff:]):
        raise RuntimeError(f"{species} cleanup was audible")
    return {"client_entity": mobs[0], "ticks": [tick_start, tick_end], "from": initial, "to": final,
            "distance": movement, "packets": events, "pcm": pcm}


def _placement_positive(server, ctl, capture):
    # Run last: the known placement cue cannot contaminate either scored window.
    server.command(f"item replace entity {LISTENER} hotbar.0 with minecraft:stone 3")
    ctl("select", 1)
    ctl("wait", 6)
    start = capture.position()
    ctl("place", 8, 144, 9)
    capture.sample(0.45, ())
    return capture.segment(start, capture.position(), ())


def run(ctx: ProfileContext) -> dict:
    kit = validate_args(ctx)
    artifact = ctx.artifact_dir
    private_audio_preflight(artifact, require_alsa=True)
    data = Path(os.environ.get("KRASNOKAMEN_VANILLA_DATA_ROOT", runtime.REPO_ROOT / "data")) / "vanilla"
    binary = Path(os.environ["KRASNOKAMEN_SERVER_BINARY"])
    timeout = ctx.timeout_seconds or 60
    species, expected = CASES[ctx.scenario_id]
    report = {"id": ctx.scenario_id, "species": species, "sound": expected, "assertions": {}, "controls": []}
    ctx.failure_scenario = report
    for key, path in (("server", binary), ("horizon", kit["client"])):
        with path.open("rb") as file:
            report[key] = {"path": str(path), "sha256": file_digest(file, "sha256").hexdigest()}
    plugins = artifact / "plugins"
    plugins.mkdir()
    with ExitStack() as stack:
        server = stack.enter_context(ProtocolServer(binary=binary, run_dir=artifact / "server", port=reserve_matrix_port(),
            vanilla_data=data, seed=81, view_distance=4, plugins_dir=plugins, startup_timeout_seconds=timeout))
        server.config_overrides = {"server": {"spawn_protection": 0}}
        server.start()
        for command in ("setworldspawn 8 144 8", "difficulty normal", "time set midnight",
                        "gamerule minecraft:advance_time false", "gamerule minecraft:spawn_mobs false",
                        "gamerule minecraft:natural_health_regeneration false"):
            server.command(command)
        wire = SoundWire(data)
        proxy = LightWireProxy(server.port, artifact, wire.observe, decode_light=False)
        stack.callback(proxy.close)
        capture = SoundCapture(artifact, sink="mob-footsteps", description="KrasnokamenMobFootsteps")
        stack.callback(capture.close)
        ctl = _launch(stack, artifact, kit, capture.sink, timeout, report["controls"])
        report["hello"] = ctl("hello")
        ctl("connect", proxy.address, LISTENER)
        ctl("wait-for", "loaded", "--timeout", timeout)
        runtime.horizon_renderer(artifact / "client.log")
        for command in ("fill 2 143 2 18 143 30 minecraft:stone", "fill 2 144 2 18 151 30 minecraft:air",
                        f"teleport {LISTENER} 8.5 144 8.5 180 0", f"gamemode survival {LISTENER}"):
            server.command(command)
        ctl("wait", 12)
        report["listener"] = ctl("state")["player"]
        report["sink_inputs"] = _sink_inputs(capture.sink)
        if not report["sink_inputs"]:
            raise RuntimeError("Horizon did not open the isolated audio sink")
        report["quiet"] = capture.sample(0.5, ())
        report["threshold"] = threshold = max(.0002, report["quiet"]["rms"] * 3)
        server.command("tick freeze")
        report["stationary"] = still = _trial(server, wire, ctl, capture, species, True)
        report["approach"] = approach = _trial(server, wire, ctl, capture, species, False)
        server.command("tick unfreeze")
        report["placement_positive"] = _placement_positive(server, ctl, capture)
        ctl("quit")
        report["server_exit"] = server.stop()
        if proxy.errors:
            raise RuntimeError(f"Horizon wire observation failed: {proxy.errors}")
    report["assertions"]["working_sink_and_quiet_stationary_mob"] = (
        report["placement_positive"]["rms"] > threshold and not still["packets"] and still["pcm"]["rms"] <= threshold)
    if not report["assertions"]["working_sink_and_quiet_stationary_mob"]:
        raise RuntimeError("placement or stationary private audio control failed; see the scenario receipt")
    steps = [event for event in approach["packets"] if event["id"].endswith(".step")]
    if len(steps) != len(approach["packets"]):
        raise RuntimeError("unrelated sound in the approach window; see the scenario receipt")
    report["assertions"][ASSERTION] = bool(steps) and approach["pcm"]["rms"] > threshold and all(
        event["id"] == expected and event["source"] == 5 and math.isclose(event["volume"], .15, abs_tol=1e-6)
        and event["pitch"] == 1 and event["kind"] == "sound" and all(
            min(a, b) - .5 <= coordinate <= max(a, b) + .5
            for a, b, coordinate in zip(approach["from"], approach["to"], event["position"])) for event in steps)
    if not report["assertions"][ASSERTION]:
        raise AssertionError(f"{ctx.scenario_id} assertion failed: {ASSERTION}")
    return {"scenario": report}
