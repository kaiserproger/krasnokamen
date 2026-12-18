"""Two real Java 26.3 clients: remote arm motion and the crack overlay are distinct oracles."""
from __future__ import annotations

from contextlib import closing
import json
import math
import os
import struct
import subprocess
from threading import Condition
import time

from .. import wire
from ..battle_crash import simulation_tick
from ..profiles import ProfileContext
from ..protocol_input_verbs import ABORT_DIG, START_DIG, STOP_DIG
from . import java_player_pair as pair
from .light_wire import Reader
from .native_craft_drag import Pointer
from .probe_steps import ProbeSteps
from .scene_shot_client import capture_java

SCENARIO = "java-peer-actions"
SWING = "observer_renders_single_peer_arm_swing"
START = "observer_renders_mining_start"
PROGRESS = "observer_renders_distinct_mining_progress"
ABORT = "observer_clears_cracks_on_intact_block_after_abort"
FINISH = "observer_sees_held_mine_finish_and_clear"
TOOLS = {"minecraft_observe", "minecraft_wait_for_state_change", "minecraft_wait_for_loaded_block",
         "minecraft_read_block", "minecraft_list_entities", "minecraft_look", "minecraft_wait_ticks",
         "minecraft_set_hotbar_slot", "minecraft_screenshot"}
ACTOR, VIEWER = (167.5, 144, 168.5), (168.5, 144, 164.5)
TARGET = (169, 144, 169)
POS = dict(zip("xyz", TARGET))
CHUNK = (TARGET[0] // 16, TARGET[2] // 16)
ROCK, AIR, PICK = "minecraft:stone", "minecraft:air", "minecraft:wooden_pickaxe"
# Fixed 1024x540 observer, FOV 70, yaw 0, pitch 7. The boxes are respectively
# beside the standing peer (which faces west for the air punch), within its
# body, and inside the target's north face; no box includes the HUD/nameplate.
ARM, BODY, FACE = (659, 234, 727, 312), (586, 237, 626, 288), (393, 282, 462, 349)
# The abort leg uses a bare hand and Mining Fatigue I for a wide capture window.
# Limit the hold by actual actor client ticks, not wall time, so an inverse
# with zero observer packets still releases before vanilla's predicted break.
ABORT_CLIENT_TICKS = 420


class ActionTrace:
    """Read-only packet taps on the two real connections, before forwarding."""

    def __init__(self, packets):
        play = json.loads(packets.read_bytes())["play"]
        kinds = {
            "clientbound": ("login", "swing_animation", "block_destruction", "block_update",
                            "section_blocks_update", "level_chunk_with_light", "forget_level_chunk",
                            "block_changed_ack", "set_time"),
            "serverbound": ("punch", "player_action", "client_tick_end"),
        }
        self.ids = {direction: {play[direction]["minecraft:" + name]["protocol_id"]: name for name in names}
                    for direction, names in kinds.items()}
        self.condition = Condition()
        self.owners = {}
        self.ticks = {}
        self.rows = []
        self.target = wire.pack_block_position(TARGET)

    def receive(self, conn, phase, packet_id, raw):
        self._record(conn, phase, self.ids["clientbound"].get(packet_id), raw, "receive")

    def send(self, conn, phase, packet_id, raw):
        self._record(conn, phase, self.ids["serverbound"].get(packet_id), raw, "send")

    def _record(self, conn, phase, kind, raw, direction):
        if phase != "play" or kind is None:
            return
        cur = Reader(raw)
        with self.condition:
            if kind == "login":
                self.owners[conn] = cur.int32()
            if conn not in self.owners:
                return
            owner = self.owners[conn]
            if kind == "client_tick_end":
                self.ticks[owner] = self.ticks.get(owner, 0) + 1
                self.condition.notify_all()
                return
            fields = self._fields(kind, cur, raw)
            if fields is not None:
                event = dict(index=len(self.rows), kind=kind, owner=owner, direction=direction,
                             ns=time.monotonic_ns(), client_tick=self.ticks.get(owner, 0), **fields)
                self.rows.append(event)
                # LightWireProxy already records all chunk loads and forgets.
                if kind not in ("level_chunk_with_light", "forget_level_chunk"):
                    conn.events.append(event)
                self.condition.notify_all()

    def _fields(self, kind, cur, raw):
        if kind == "swing_animation":
            # 26.3 layout: docs/development/protocol-changes.md, Timed battle swings.
            return dict(entity=cur.varint(), hand=cur.varint(), animation=cur.varint(), duration=cur.varint())
        if kind == "block_destruction":
            entity = cur.varint()
            if cur.take(8) == self.target:
                return dict(entity=entity, pos=TARGET, stage=struct.unpack("b", cur.take(1))[0])
        elif kind == "block_update":
            if cur.take(8) == self.target:
                return dict(pos=TARGET, state=cur.varint())
        elif kind == "section_blocks_update":
            if (state := wire.decode_section_blocks(raw).get(TARGET)) is not None:
                return dict(pos=TARGET, state=state)
        elif kind == "player_action":
            action = cur.varint()
            if cur.take(8) == self.target and action in (START_DIG, ABORT_DIG, STOP_DIG):
                return dict(pos=TARGET, action=action, face=cur.take(1)[0], sequence=cur.varint())
        elif kind == "block_changed_ack":
            return dict(sequence=cur.varint())
        elif kind == "set_time":
            return dict(game_time=struct.unpack_from(">q", raw)[0])
        elif kind == "forget_level_chunk":
            if struct.unpack(">ii", raw)[::-1] == CHUNK:
                return dict(chunk=CHUNK)
        elif kind == "level_chunk_with_light":
            if struct.unpack_from(">ii", raw) == CHUNK:
                return dict(chunk=CHUNK)
        else:
            return {}  # login or a real 26.3 serverbound punch
        return None

    def stamp(self, owner):
        with self.condition:
            return dict(ns=time.monotonic_ns(), end=len(self.rows), client_tick=self.ticks.get(owner, 0))

    def since(self, mark, end=None):
        with self.condition:
            return self.rows[mark:end]

    def wait(self, mark, predicate, timeout, *, stop=None):
        found = None
        cursor = mark

        def ready():
            nonlocal cursor, found
            if stop is not None and stop(self.ticks):
                return True
            while cursor < len(self.rows):
                row = self.rows[cursor]
                cursor += 1
                if predicate(row):
                    found = row
                    return True
            return False

        with self.condition:
            self.condition.wait_for(ready, timeout)
        return found


def _matches(row, owner, kind, **fields):
    return row["owner"] == owner and row["kind"] == kind and all(row.get(k) == v for k, v in fields.items())


def _crack(row, viewer, peer):
    return _matches(row, viewer, "block_destruction", entity=peer, pos=TARGET)


def _updates(row, viewer):
    return row["owner"] == viewer and row["kind"] in ("block_update", "section_blocks_update") and row.get("pos") == TARGET


def _resident(rows, viewer):
    return not any(row["owner"] == viewer and row["kind"] in ("forget_level_chunk", "level_chunk_with_light")
                   for row in rows)


def _elapsed_during_hold(rows, viewer, start, end):
    # Lower bound from samples *inside* the gesture. Post-release command
    # fences must not lend their ticks to a low-TPS hold.
    ages = [e["game_time"] for e in rows if _matches(e, viewer, "set_time") and start < e["index"] < end]
    return ages[-1] - ages[0] if len(ages) > 1 else 0


def _abort_cleared(rows, viewer, peer, abort_index):
    cracks = [row for row in rows if _crack(row, viewer, peer)]
    return (_resident(rows, viewer) and not any(_updates(row, viewer) for row in rows)
            and any(row["index"] < abort_index and 0 <= row["stage"] < 10 for row in cracks)
            and bool(cracks) and cracks[-1]["index"] > abort_index and cracks[-1]["stage"] == -1)


def _patch(path, box):
    from PIL import Image

    with Image.open(path) as frame:
        return tuple(frame.crop(box).convert("RGB").getdata())


def _lime(rgb):
    r, g, b = rgb
    return g > 40 and g > 1.3 * r and g > 1.6 * b


def _arm_pixels(quiet, moving, settled):
    # Count new silhouette outside both idle poses. Colour variation on the
    # already occupied torso or shading changes on green are not arm motion.
    return sum(_lime(a) and not _lime(b) and _lime(c) for a, b, c in zip(quiet, moving, settled, strict=True))


def _changed(a, b):
    return sum(max(abs(x - y) for x, y in zip(before, after)) >= 12
               for before, after in zip(a, b, strict=True))


def _darkened(clean, current):
    # Crack texture darkens the intact front face. Restrict to its interior;
    # a newly revealed lime background is not an overlay on that face.
    return sum(not _lime(b) and sum(a) - sum(b) >= 27 for a, b in zip(clean, current, strict=True))


def _ready(state, pos, name):
    player = state["player"]
    return (state["dimension"] == "minecraft:overworld" and player["name"] == name
            and player["game_mode"] == "survival" and player["health"] > 0 and player["on_ground"]
            and not player["in_water"] and not state["screen"]["open"] and not state["overlay"]["open"]
            and math.dist([player[k] for k in "xyz"], pos) < .05)


def _mine_target(state):
    hit = state["target"]
    return hit["type"] == "block" and hit["block_id"] == ROCK and tuple(hit[a] for a in "xyz") == TARGET


class Scene:
    def __init__(self, gate, server, players, trace, proxy):
        self.gate, self.server, self.trace, self.proxy = gate, server, trace, proxy
        self.actor, self.viewer = players
        self.frames = gate.report["frames"] = {}
        self.cases = gate.report["cases"] = {}
        self.inconclusive = gate.report["inconclusive"] = []

    def fixture(self, text):
        self.gate.remaining()
        self.gate.report["fixture_commands"].append(text)
        self.gate.report["console"].append(self.server.command(text))

    def peer_row(self, expected):
        census = self.viewer.call("minecraft_list_entities", {"radius": 12, "limit": 32})
        if census["truncated"]:
            raise RuntimeError("observer entity census truncated")
        rows = [row for row in census["entities"] if row["entity_type"] == "minecraft:player"
                and not row["local_player"]]
        return rows[0] if pair._same_body(rows, expected) else None

    def block(self, player):
        return player.call("minecraft_read_block", POS)["block_id"]

    def setup(self, scenario):
        for player in (self.actor, self.viewer):
            player.call("minecraft_wait_for_loaded_block", POS | {"timeout_seconds": player.remaining(limit=30)})
        for step in scenario["steps"]:
            self.fixture(step["cmd"])
        players = [probe.wait(lambda s: _ready(s, pos, name), name + "_ready", timeout_seconds=20)["player"]
                   for probe, pos, name in zip((self.actor, self.viewer), (ACTOR, VIEWER), pair.NAMES, strict=True)]
        actor, observer = players
        self.viewer.wait(lambda _: self.peer_row(actor) is not None, "observer_received_live_actor", timeout_seconds=20)
        peer = self.peer_row(actor)
        self.actor_id, self.viewer_id, self.peer_id = actor["entity_id"], observer["entity_id"], peer["entity_id"]
        self.actor_player = actor
        self.gate.report["players"] = {"actor": actor, "viewer": observer, "peer_in_viewer": peer}
        if actor["entity_uuid"] == observer["entity_uuid"] or self.actor_id == self.viewer_id:
            raise RuntimeError("Java actor and observer are not distinct")
        for probe, pos in zip((self.actor, self.viewer), (ACTOR, VIEWER), strict=True):
            support = dict(zip("xyz", (math.floor(pos[0]), 143, math.floor(pos[2]))))
            if probe.call("minecraft_read_block", support)["block_id"] != "minecraft:lime_concrete":
                raise RuntimeError(f"Java player has no fixture support at {support}")
        if any(self.block(probe) != ROCK for probe in (self.actor, self.viewer)):
            raise RuntimeError("both Java clients must receive the intact target before input")
        self.air_state = next(row["id"] for row in json.loads(
            (self.server.vanilla_data / "reports/blocks.json").read_bytes())[AIR]["states"] if row.get("default"))

    def begin(self, label):
        self.gate.remaining()
        before = simulation_tick(self.server)
        row = self.cases[label] = dict(start_ns=time.monotonic_ns(), server_game_time_before=before,
                                      mark=self.trace.stamp(self.viewer_id)["end"])
        return row

    def end(self, case):
        self.gate.remaining()
        case["server_game_time_after"] = simulation_tick(self.server)
        case["end_ns"] = time.monotonic_ns()
        case["observer_after"] = self.viewer.observe()
        case["target_after"] = self.block(self.viewer)
        case["peer_after"] = self.peer_row(self.actor_player)
        case["events"] = self.trace.since(case["mark"])
        self.healthy_wire()
        state = case["observer_after"]
        p = state["player"]
        if (not _ready(state, VIEWER, pair.NAMES[1]) or abs(p["yaw"]) > .05 or abs(p["pitch"] - 7) > .05
                or case["peer_after"] is None or not _resident(case["events"], self.viewer_id)):
            raise RuntimeError("observer was not in the same view/range with the target chunk resident")
        return case["events"]

    def healthy_wire(self):
        if self.proxy.errors:
            raise RuntimeError(f"{SCENARIO} wire failure: {self.proxy.errors}")

    def wait(self, mark, predicate, limit, *, stop=None):
        result = self.trace.wait(mark, predicate, self.gate.remaining(limit=limit), stop=stop)
        self.gate.remaining()
        self.healthy_wire()
        return result

    def frame(self, name, *, tick=False):
        if tick:
            self.viewer.call("minecraft_wait_ticks", {"ticks": 1})
        before = self.trace.stamp(self.viewer_id)
        path = capture_java(self.viewer, self.viewer.artifact_dir, name)
        self.frames[name] = {"path": path, "before": before, "after": self.trace.stamp(self.viewer_id)}
        return path

    def swing(self, pointer):
        self.actor.call("minecraft_look", {"yaw_deg": 90, "pitch_deg": -5})
        ready = self.actor.wait(lambda s: _ready(s, ACTOR, pair.NAMES[0]) and s["target"]["type"] in ("none", "miss")
                                and abs(s["player"]["yaw"] - 90) < .05 and abs(s["player"]["pitch"] + 5) < .05,
                                "actor_aimed_at_air", timeout_seconds=10)
        if ready["selected_item"]["count"] != 0:
            raise RuntimeError("air punch must use an empty main hand")
        # Focus can leave Java's mouse ungrabbed. A right-click into empty air
        # captures it without submitting a second scored left click or a dig.
        pointer.button(True, 3)
        pointer.button(False, 3)
        self.viewer.call("minecraft_wait_ticks", {"ticks": 8})  # settle remote rotation before the idle image
        case = self.begin("air_punch")
        quiet = self.frame("air-idle")
        pointer.button(True)
        pointer.button(False)
        punch = self.wait(case["mark"], lambda e: _matches(e, self.actor_id, "punch"), 10)
        if punch is None:
            self.frame("air-input-not-observed")
            raise RuntimeError("the actor's physical air click did not produce a Java 26.3 punch")
        swing = self.wait(punch["index"] + 1, lambda e: _matches(e, self.viewer_id, "swing_animation",
                                                                entity=self.peer_id), 15)
        case.update(punch=punch, swing=swing)
        if swing is None:
            candidates = [self.frame("air-no-peer-swing")]
        else:
            # Start sampling on the observer-side packet event, not after the
            # actor tool returns. One immediate frame plus one client-tick
            # boundary gives both the early and the applied render a witness.
            candidates = [self.frame("air-swing-arrival"), self.frame("air-swing-client-tick", tick=True)]
        self.viewer.call("minecraft_wait_ticks", {"ticks": 8})
        rest = self.frame("air-settled")
        rows = self.end(case)
        punches = [e for e in rows if _matches(e, self.actor_id, "punch")]
        animations = [e for e in rows if _matches(e, self.viewer_id, "swing_animation", entity=self.peer_id)]
        if (len(punches) != 1 or any(_matches(e, self.actor_id, "player_action") for e in rows)
                or any(_updates(e, self.viewer_id) or _crack(e, self.viewer_id, self.peer_id) for e in rows)):
            raise RuntimeError("air click was not one isolated non-mining punch")
        base, settled = _patch(quiet, ARM), _patch(rest, ARM)
        body = _patch(quiet, BODY)
        if (sum(map(_lime, body)) > .75 * len(body) or sum(map(_lime, base)) < .74 * len(base)
                or _arm_pixels(base, settled, base) > 36):
            raise RuntimeError("air punch lacks a stable idle body/backdrop discriminator")
        excursions = case["new_arm_pixels"] = [_arm_pixels(base, _patch(path, ARM), settled) for path in candidates]
        visible = max(excursions) >= 36
        packet_ok = (len(animations) == 1 and swing is not None and swing["hand"] == 0
                     and swing["animation"] == 1 and swing["duration"] == 6)
        if not visible and packet_ok:
            samples = [self.frames[label] for label in ("air-swing-arrival", "air-swing-client-tick")]
            if not any(sample["after"]["client_tick"] - swing["client_tick"] < swing["duration"]
                       for sample in samples):
                self.inconclusive.append("air swing: neither observer capture completed inside the animation window")
                return None
        if swing is None and not any(_matches(e, self.viewer_id, "set_time") and e["index"] > punch["index"]
                                     for e in rows):
            self.inconclusive.append("air swing: no observer clock update after the punch to fence missing delivery")
            return None
        return packet_ok and visible

    def aim_mine(self, item=None):
        if item:
            self.actor.call("minecraft_set_hotbar_slot", {"slot": 0})
        self.actor.call("minecraft_look", {"yaw_deg": -63, "pitch_deg": 27})
        self.actor.wait(lambda s: _ready(s, ACTOR, pair.NAMES[0]) and _mine_target(s)
                        and (s["selected_item"]["item_id"] == item if item else s["selected_item"]["count"] == 0),
                        "actor_aimed_at_target", timeout_seconds=15)

    def begin_dig(self, case):
        start = self.wait(case["mark"], lambda e: _matches(e, self.actor_id, "player_action", action=START_DIG), 15)
        if start is None:
            raise RuntimeError("physical held attack did not start a Java dig on the scene target")
        case["start"] = start
        return start

    def crack_wait(self, start, minimum, stop):
        return self.wait(start["index"] + 1, lambda e: _crack(e, self.viewer_id, self.peer_id)
                         and minimum <= e["stage"] < 10, 48, stop=stop)

    def abort(self, pointer):
        self.aim_mine()
        case = self.begin("abort")
        clean = _patch(self.frame("mine-clean"), FACE)
        if sum(map(_lime, clean)) > .05 * len(clean) or self.block(self.viewer) != ROCK:
            raise RuntimeError("clean stone face not visible in the observer's crack region")
        early = later = None
        pointer.button(True)
        try:
            start = self.begin_dig(case)

            def hold_exhausted(ticks):
                return ticks.get(self.actor_id, 0) >= start["client_tick"] + ABORT_CLIENT_TICKS

            first = self.crack_wait(start, 0, hold_exhausted)
            if first is not None:
                early = _patch(self.frame("mine-start", tick=True), FACE)
                first_frame = self.frames["mine-start"]
                after = self.trace.since(first["index"], first_frame["after"]["end"])
                stage_hi = max(e["stage"] for e in after if _crack(e, self.viewer_id, self.peer_id))
                progressed = self.crack_wait(start, stage_hi + 1, hold_exhausted)
                if progressed is not None:
                    later = _patch(self.frame("mine-progress", tick=True), FACE)
                    case["progress"] = progressed
                case.update(first=first, first_frame_stage_upper_bound=stage_hi)
        finally:
            pointer.button(False)
        abort = self.wait(start["index"] + 1, lambda e: _matches(e, self.actor_id, "player_action", action=ABORT_DIG), 10)
        if abort is None:
            self.frame("mine-abort-not-sent")
            raise RuntimeError("release did not produce a Java abort on the intact target")
        case["abort"] = abort
        if first is None:
            self.frame("mine-start-missing")
        ack = self.wait(abort["index"] + 1, lambda e: _matches(e, self.actor_id, "block_changed_ack")
                        and e["sequence"] >= abort["sequence"], 15)
        if ack is None:
            raise RuntimeError("server did not acknowledge the Java abort sequence")
        case["abort_ack"] = ack
        self.wait(abort["index"] + 1, lambda e: _crack(e, self.viewer_id, self.peer_id) and e["stage"] == -1, 15)
        cleared = _patch(self.frame("mine-abort", tick=True), FACE)
        rows = self.end(case)
        if (case["target_after"] != ROCK or self.block(self.actor) != ROCK
                or any(_matches(e, self.actor_id, "player_action", action=STOP_DIG) for e in rows)):
            raise RuntimeError("abort leg did not keep the original stone intact on both clients")
        metrics = case["pixels"] = dict(start=0 if early is None else _darkened(clean, early),
            progress=0 if later is None else _darkened(clean, later),
            stage_difference=0 if early is None or later is None else _changed(early, later),
            cleared=_changed(clean, cleared))
        started = early is not None and first["stage"] <= 2 and metrics["start"] >= 8
        advanced = later is not None and metrics["progress"] >= 16 and metrics["stage_difference"] >= 16
        elapsed = case["server_game_ticks_seen_during_hold"] = _elapsed_during_hold(
            rows, self.viewer_id, start["index"], abort["index"])
        if started and later is None and elapsed < 55:
            self.inconclusive.append("mining progress: too few observed server game ticks inside the held gesture")
            advanced = None
        # An uncracked baseline remaining uncracked does not prove a visual clear.
        removed = None if not started else (
            _abort_cleared(rows, self.viewer_id, self.peer_id, abort["index"]) and metrics["cleared"] <= 8)
        return started, advanced, removed

    def finish(self, pointer):
        self.fixture(f"effect clear {pair.NAMES[0]} minecraft:mining_fatigue")
        self.fixture(f"item replace entity {pair.NAMES[0]} hotbar.0 with {PICK}")
        self.aim_mine(PICK)
        case = self.begin("finish")
        clean = _patch(self.frame("mine-restart-clean"), FACE)
        pointer.button(True)
        try:
            start = self.begin_dig(case)
            # Release immediately on the actor's natural STOP or observer air.
            # Do not keep mining into the back of the scene to await a missing clear.
            terminal = self.wait(start["index"] + 1, lambda e: (
                _matches(e, self.actor_id, "player_action", action=STOP_DIG)
                or (_updates(e, self.viewer_id) and e["state"] == self.air_state)), 36)
        finally:
            pointer.button(False)
        case["held_until"] = terminal
        if terminal is None:
            self.frame("mine-finish-input-not-observed")
            raise RuntimeError("neither a natural Java STOP nor the observer's air arrived during held attack")
        update = self.wait(start["index"] + 1, lambda e: _updates(e, self.viewer_id)
                           and e["state"] == self.air_state, 30)
        clear = self.wait(start["index"] + 1, lambda e: _crack(e, self.viewer_id, self.peer_id)
                          and e["stage"] == -1, 15)
        case.update(clear=clear, air_update=update)
        # Retain the immediate publication separately. The stone debris can
        # still cover the entire face: 26.3 Particle lifetime is at most
        # floor(4 / (0.9 * random + 0.1)) = 40 client ticks.
        self.frame("mine-finish-debris", tick=True)
        self.viewer.call("minecraft_wait_ticks", {"ticks": 41})
        broken = _patch(self.frame("mine-finish"), FACE)
        rows = self.end(case)
        seen = [e for e in rows if _crack(e, self.viewer_id, self.peer_id)]
        held = not any(_matches(e, self.actor_id, "player_action", action=ABORT_DIG)
                       and (update is None or e["index"] < update["index"]) for e in rows)
        case["pixels"] = dict(clean_lime=sum(map(_lime, clean)), revealed_lime=sum(map(_lime, broken)),
                              face_pixels=len(broken))
        return (held and clear is not None and update is not None and case["target_after"] == AIR
                and any(0 <= e["stage"] < 10 and start["index"] < e["index"] < clear["index"] for e in seen)
                and seen[-1]["stage"] == -1 and case["pixels"]["clean_lime"] < .05 * len(clean)
                and case["pixels"]["revealed_lime"] > .85 * len(broken))


def run(ctx: ProfileContext, scenario: dict) -> dict:
    root = (ctx.artifact_dir / SCENARIO).resolve()
    gate = ProbeSteps(None, root, ctx.timeout_seconds or 300, SCENARIO)
    outcomes = gate.report["outcomes"] = {}
    gate.report["scope"] = ("Private two-player Survival; actor XTest input, observer Java render-target PNGs, "
                            "signed crack stages and same-peer animation on the observer's unmodified stream. "
                            "Wire taps run before forwarding; PNG request/completion bracket client ticks, not the exact render tick.")
    try:
        with gate:
            trace = ActionTrace(pair.vanilla_content() / "reports/packets.json")
            with pair.launch(ctx, scenario, gate, receive=trace.receive, send=trace.send,
                             required_tools=TOOLS) as (server, players, group, proxy):
                scene = Scene(gate, server, players, trace, proxy)
                scene.setup(scenario)
                window, _ = pair._windows(group)
                display = group["display"]
                subprocess.run(["xdotool", "windowraise", str(window), "windowfocus", str(window)],
                               env={**os.environ, "DISPLAY": display}, timeout=5, check=True)
                with closing(Pointer(dict(display=display, window_id=window))) as pointer:
                    pointer.move(pair.SIZES[0][0] // 2, pair.SIZES[0][1] // 2)
                    outcomes[SWING] = scene.swing(pointer)
                    outcomes.update(zip((START, PROGRESS, ABORT), scene.abort(pointer), strict=True))
                    outcomes[FINISH] = scene.finish(pointer)
            gate.report["assertions"].update({name: value for name, value in outcomes.items() if value is not None})
            for name, observed in outcomes.items():
                if observed is not None:
                    gate.check(name, observed)
            if scene.inconclusive:
                raise RuntimeError("; ".join(scene.inconclusive))
    except Exception as error:
        ctx.failure_scenario = {"scenario": gate.report, "error": str(error)}
        raise
    return {"scenario": gate.report, "screenshots": gate.report["screenshots"],
            "seed": scenario["seed"], "client_evidence": ctx.client_evidence}
