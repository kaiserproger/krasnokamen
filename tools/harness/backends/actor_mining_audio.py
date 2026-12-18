"""Observe repeated hit audio from the sole actor physically mining one stone block."""
from __future__ import annotations

from array import array
from contextlib import ExitStack
from hashlib import file_digest
import json
import math
import os
from pathlib import Path
from time import monotonic_ns

from .. import runtime
from ..audio import SoundCapture, private_audio_preflight
from ..profiles import ProfileContext
from .horizon_lod_live import ENV_NAMES
from .light_wire import LightWireProxy, Reader
from .mob_footsteps import SoundWire, _launch, _sink_inputs
from .protocol_lifecycle import ProtocolServer, reserve_matrix_port

SCENARIO = "horizon-mining-actor"
ASSERTION = "actor_hears_repeated_hits_before_destroying_stone"
ACTOR = "StoneEar"
TARGET = [8, 145, 11]
STONE = "minecraft:stone"
HIT = "minecraft:block.stone.hit"
BREAK = "minecraft:block.stone.break"
START_DESTROY, ABORT_DESTROY, FINISH_DESTROY = 0, 2, 3


def validate_args(ctx: ProfileContext) -> dict[str, Path]:
    if ctx.scenario_id != SCENARIO or ctx.extra_args or ctx.platform or ctx.plugins_dir:
        raise ValueError(f"run scenario {SCENARIO} with the sealed Horizon kit")
    kit = {}
    for key, variable in ENV_NAMES.items():
        value = os.environ.get(variable)
        path = Path(value).resolve() if value else None
        if path is None or not (path.is_dir() if key == "resources" else path.is_file() and os.access(path, os.X_OK)):
            raise ValueError(f"{SCENARIO} requires {variable} for the Horizon kit")
        kit[key] = path
    return kit


class MiningWire:
    def __init__(self, data: Path, capture: SoundCapture):
        play = json.loads((data / "reports/packets.json").read_bytes())["play"]
        self.action = play["serverbound"]["minecraft:player_action"]["protocol_id"]
        self.level_event = play["clientbound"]["minecraft:level_event"]["protocol_id"]
        self.events = []
        self.sounds = SoundWire(data)
        self.capture = capture

    def serverbound(self, _conn, stage, ident, payload):
        if stage == "play" and ident == self.action:
            reader = Reader(payload)
            self._event("action", reader.varint(), reader)

    def clientbound(self, conn, stage, ident, payload):
        self.sounds.observe(conn, stage, ident, payload)
        if stage == "play" and ident == self.level_event:
            reader = Reader(payload)
            event = reader.int32()
            if event in (2001, 2019, 2020):
                self._event("level", event, reader)

    def _event(self, kind, code, reader):
        packed = int.from_bytes(reader.take(8), "big")
        x, y, z = packed >> 38, packed & 0xfff, (packed >> 12) & 0x3ffffff
        pos = [x - (1 << 26) if x >= (1 << 25) else x,
               y - (1 << 12) if y >= (1 << 11) else y,
               z - (1 << 26) if z >= (1 << 25) else z]
        self.events.append({"kind": kind, "code": code, "pos": pos, "ns": monotonic_ns(),
                            "pcm_offset": self.capture.position()})


def _snapshot(ctl, capture):
    state = ctl("state")
    heard = ctl("status").get("heard")
    if not isinstance(heard, dict):
        raise RuntimeError("the sealed Horizon kit must expose per-sound playback counters")
    return {"state": state, "heard": {sound: heard.get(sound, 0) for sound in (HIT, BREAK)},
            "ns": monotonic_ns(), "pcm_offset": capture.position()}


def _pcm_bursts(capture, start, end, threshold):
    """10-ms stereo RMS onsets separated by at least 50 ms below threshold."""
    with capture.path.open("rb") as audio:
        audio.seek(start)
        samples = array("f", audio.read(end - start))
    step = SoundCapture.RATE // 100 * SoundCapture.BYTES_PER_FRAME // samples.itemsize
    onsets, last_active = [], -6
    for index in range(len(samples) // step):
        window = samples[index * step:(index + 1) * step]
        if math.sqrt(sum(value * value for value in window) / step) > threshold:
            if index - last_active > 5:
                onsets.append(10 * index)
            last_active = index
    return onsets


def _trial(server, ctl, capture, wire, ticks, finish=False, sample_held=False):
    before = _snapshot(ctl, capture)
    target = before["state"]["looking_at"].get("block") or {}
    if target.get("pos") != TARGET or target.get("block") != STONE:
        raise RuntimeError(f"the actor is not aiming at fixture stone {TARGET}: {target}")
    event_start, sound_start = len(wire.events), len(wire.sounds.events)
    ctl("mouse", "left", "down")
    try:
        ctl("wait", ticks)
        held = _snapshot(ctl, capture) if sample_held else None
    finally:
        ctl("release")
    # Drain pending playback and delivery before observing the stable release boundary.
    ctl("wait", 8)
    after = _snapshot(ctl, capture)
    position = " ".join(map(str, TARGET))
    expected = "minecraft:air" if finish else STONE
    server_block = server.query(f"execute if block {position} {expected}")
    client_block = ctl("block", *TARGET)["state"]
    events = wire.events[event_start:]
    actions = [event for event in events if event["kind"] == "action"]
    expected_actions = [START_DESTROY, FINISH_DESTROY if finish else ABORT_DESTROY]
    if ([(event["code"], event["pos"]) for event in actions] != [(code, TARGET) for code in expected_actions]
            or "test passed" not in server_block.lower() or client_block != expected):
        raise RuntimeError(f"invalid physical {'finish' if finish else 'abort'}: {actions}, {server_block}, {client_block}")
    breaks = after["heard"][BREAK] - before["heard"][BREAK]
    slot_before, slot_after = (sample["state"]["held"] for sample in (before, after))
    damage = slot_after.get("damage", 0) - slot_before.get("damage", 0)
    if breaks != int(finish) or damage != int(finish) or slot_before["item"] != slot_after["item"]:
        raise RuntimeError(f"incorrect break cue or durability change: {breaks=}, {slot_before=}, {slot_after=}")
    result = {"before": before, "held": held, "after": after, "events": events,
              "sound_packets": wire.sounds.events[sound_start:], "client_block": client_block,
              "server_block": server_block, "pcm": capture.segment(before["pcm_offset"], after["pcm_offset"], ())}
    if finish:
        result["finish_pcm"] = capture.segment(actions[-1]["pcm_offset"], after["pcm_offset"], ())
    return result


def run(ctx: ProfileContext) -> dict:
    kit = validate_args(ctx)
    artifact = ctx.artifact_dir
    private_audio_preflight(artifact, require_alsa=True)
    data = Path(os.environ.get("KRASNOKAMEN_VANILLA_DATA_ROOT", runtime.REPO_ROOT / "data")) / "vanilla"
    binary = Path(os.environ["KRASNOKAMEN_SERVER_BINARY"])
    timeout = ctx.timeout_seconds or 60
    report = {"id": SCENARIO, "target": TARGET, "assertions": {}, "controls": [], "cases": {}}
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
        for command in ("setworldspawn 8 144 8", "weather clear", "gamerule minecraft:advance_weather false",
                        "gamerule minecraft:spawn_mobs false"):
            server.command(command)
        capture = SoundCapture(artifact, sink="actor-mining-audio", description="KrasnokamenActorMining")
        stack.callback(capture.close)
        wire = MiningWire(data, capture)
        proxy = LightWireProxy(server.port, artifact, wire.clientbound, wire.serverbound, decode_light=False)
        stack.callback(proxy.close)
        ctl = _launch(stack, artifact, kit, capture.sink, timeout, report["controls"])
        report["hello"] = ctl("hello")
        ctl("connect", proxy.address, ACTOR)
        ctl("wait-for", "loaded", "--timeout", timeout)
        runtime.horizon_renderer(artifact / "client.log")
        for command in ("fill 2 143 2 18 143 18 minecraft:stone", "fill 2 144 2 18 151 18 minecraft:air",
                        "setblock 8 145 11 minecraft:stone", f"teleport {ACTOR} 8.5 144 8.5 0 0",
                        f"gamemode survival {ACTOR}",
                        f"item replace entity {ACTOR} hotbar.0 with minecraft:copper_shovel",
                        f"item replace entity {ACTOR} hotbar.1 with minecraft:copper_pickaxe"):
            server.command(command)
        ctl("select", 1)
        ctl("wait", 12)
        report["sink_inputs"] = _sink_inputs(capture.sink)
        if not report["sink_inputs"]:
            raise RuntimeError("Horizon did not open the isolated audio sink")
        report["quiet"] = capture.sample(.4, ())
        if report["quiet"]["rms"] >= .003:
            raise RuntimeError("fixture audio is not quiet before mining")
        shots = artifact / "screenshots"
        shots.mkdir()
        ctl("screenshot", shots / "stone-before.png")
        cases = report["cases"]
        cases["long_abort"] = long = _trial(server, ctl, capture, wire, 22, sample_held=True)
        start, held, after = (long[name] for name in ("before", "held", "after"))
        mining = held["state"].get("mining") or {}
        hits = held["heard"][HIT] - start["heard"][HIT]
        if (start["state"]["held"]["item"] != "minecraft:copper_shovel" or mining.get("pos") != TARGET
                or mining.get("ticks", 0) < 15 or not 0 < mining.get("progress", 0) < 1
                or hits < 1 or held["heard"][BREAK] != start["heard"][BREAK]):
            raise RuntimeError(f"long abort did not reach the unfinished, audible mining baseline: {mining=}, {hits=}")
        # A quiet, unchanged release window must pass even when the inverse only plays the start cue.
        cutoff = len(wire.events)
        report["after_abort_quiet"] = capture.sample(.4, ())
        if (_snapshot(ctl, capture)["heard"] != after["heard"] or report["after_abort_quiet"]["rms"] >= .003
                or any(e["kind"] == "level" for e in wire.events[cutoff:])):
            raise RuntimeError("mining cues did not stop after the physical abort")
        ctl("select", 2)
        ctl("wait", 4)
        cases["short_abort"] = short = _trial(server, ctl, capture, wire, 2)
        if short["before"]["state"]["held"]["item"] != "minecraft:copper_pickaxe":
            raise RuntimeError("the short abort and finish must use the copper pickaxe")
        cases["finish"] = finish = _trial(server, ctl, capture, wire, 18, finish=True)
        ctl("screenshot", shots / "stone-after.png")
        if proxy.errors:
            raise RuntimeError(f"incomplete mining wire: {proxy.errors}")
        if finish["finish_pcm"]["rms"] <= .003:
            raise RuntimeError("no isolated audio after the finish input")
        if long["sound_packets"] or any(e["kind"] == "level" and (e["pos"] != TARGET or e["code"] == 2001)
                                         for e in long["events"]):
            raise RuntimeError("unrelated sound or destruction in the long abort window")
        repeats = [e for e in long["events"] if e["kind"] == "level" and e["code"] == 2020 and e["ns"] < held["ns"]]
        bursts = _pcm_bursts(capture, start["pcm_offset"], held["pcm_offset"], .003)
        report["held_audio"] = {"repeat_packets": repeats, "named_hit_delta": hits, "pcm_onsets_ms": bursts}
        if not bursts:
            raise RuntimeError("the isolated sink did not capture even the initial stone hit")
        repeat_witnessed = len(repeats) >= 3 and hits >= 4 and len(bursts) >= 4
        ctl("quit")
        report["server_exit"] = server.stop()
    report["assertions"][ASSERTION] = repeat_witnessed
    if not report["assertions"][ASSERTION]:
        raise AssertionError(f"{SCENARIO} assertion failed: {ASSERTION}")
    return {"scenario": report, "server_binary_sha256": report["server"]["sha256"]}
