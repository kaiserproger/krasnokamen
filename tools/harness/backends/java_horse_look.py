"""Live 26.3 horses: compare authoritative pose, delivered rotations and Java silhouettes.

The camera is a second, stationary spectator. Only the Survival player moves;
no look/AI/physics command is ever applied to a horse after it is summoned.
"""
from __future__ import annotations

from contextlib import ExitStack
import hashlib
from itertools import pairwise
import json
import math
import os
from pathlib import Path
from statistics import median
import struct
import time
from uuid import UUID

from ..java_clients import client_group
from ..profiles import ProfileContext, _server_binary
from ..protocol_entities import _Cursor, _skip_lp_vec3
from ..quirk_parity.player import VanillaMatrixServer
from ..quirk_parity.vanilla import resolve_jar, resolve_java
from .gameplay import require_tools
from .java_airborne_fall_rise import _identity
from .java_efficiency import _game_time
from .java_join_actions import ENTITY_MOVES, _fields, _relative
from .java_player_pair import NAMES, SIZES, vanilla_content
from .java_saddle_use import _one_entity
from .light_wire import LightWireProxy
from .probe_steps import ProbeSteps
from .protocol_lifecycle import ProtocolServer, reserve_matrix_port
from .scene_shot_client import capture_java, java_options

SCENARIO = "java-horse-look"
PROVING_ASSERTION = "horse_idle_and_retargeted_look_match_stock_on_land_shallow_and_deep_water"
ACTOR, CAMERA = NAMES
EYE_PAD = (168.5, 144, 160.5)
PARK = (168.5, 165, 161.5)
SPAWN = (168.5, 144, 169.5)
HORSE, LURE = "minecraft:horse", "minecraft:golden_carrot"
DEPTHS = {"land": 0, "shallow": 1, "deep": 4}
# Same-side height steps isolate pitch from a turn. The high-to-high crossing
# separately requires a new, opposite head bearing. No target on either idle leg.
CUES = {"idle": PARK, "west_low": (164.5, 143, 169.5), "west_high": (163.5, 146, 169.5),
        "east_high": (173.5, 146, 169.5), "east_low": (172.5, 143, 169.5), "withdrawn": PARK}
WINDOW, SETTLED = 100, 30  # measurement budgets in observed server ticks, not AI constants
ROTATIONS = {"move_entity_rot", "move_entity_pos_rot", "entity_position_sync"}
TOOLS = {"minecraft_observe", "minecraft_wait_for_state_change", "minecraft_wait_for_loaded_block",
         "minecraft_wait_for_block_state", "minecraft_scan_blocks", "minecraft_wait_ticks",
         "minecraft_wait_for_visible_entity", "minecraft_wait_for_entity_removed", "minecraft_list_entities",
         "minecraft_screenshot"}


def _xyz(row):
    return tuple(row[a] for a in "xyz")


def _angle(a, b):
    return abs(math.remainder(a - b, 360))


def _packed(byte):
    return (byte if byte < 128 else byte - 256) * 360 / 256


def _motion(kind, raw, pos):
    # Reuse the Java 26.3 path decoder, including stepped positions. Its
    # consumer only needs endpoints; here we also need the rotation suffix.
    if kind == "rotate_head":
        cur = _Cursor(raw)
        cur.varint()
        head = _packed(cur.u8())
        cur.end()
        return {"head_yaw": head}
    if kind == "move_entity_rot":
        cur = _Cursor(raw)
        cur.varint()
        row = dict(on_ground=cur.boolean(), yaw=_packed(cur.u8()), pitch=_packed(cur.u8()))
        cur.end()
        return row
    path = _fields(kind, raw)
    if kind == "entity_position_sync":
        yaw, pitch = struct.unpack_from(">ff", raw, len(raw) - 9)
        return dict(pos=path["absolute"][-1][1], yaw=yaw, pitch=pitch, on_ground=path["ground"])
    for _, step in path["deltas"]:
        pos = _relative(pos, step)
    row = dict(pos=pos, on_ground=path["ground"])
    if kind == "move_entity_pos_rot":
        row.update(yaw=_packed(raw[-2]), pitch=_packed(raw[-1]))
    return row


class Trace:
    """One passive trace per Play connection, selected by Login, not accept order."""

    def __init__(self, content):
        play = json.loads((content / "reports/packets.json").read_bytes())["play"]
        names = ENTITY_MOVES | ROTATIONS | {"login", "respawn", "add_entity", "remove_entities",
                                          "rotate_head", "teleport_entity", "set_entity_data", "set_time"}
        self.ids = {play["clientbound"]["minecraft:" + name]["protocol_id"]: name for name in names}
        self.end_tick = play["serverbound"]["minecraft:client_tick_end"]["protocol_id"]

    def send(self, wire, phase, ident, raw):
        if phase == "login" and ident == 0 and not hasattr(wire, "protocol"):
            wire.protocol = _Cursor(raw).varint()
        elif phase == "play" and ident == self.end_tick:
            wire.tick += 1

    def receive(self, wire, phase, ident, raw):
        if phase != "play" or (kind := self.ids.get(ident)) is None:
            return
        cur = _Cursor(raw)
        if kind == "login":
            wire.player, wire.tick, wire.age, wire.subjects = cur.i32(), 0, None, {}
            wire.expect_spawn = False
            wire.events.append(dict(kind=kind, player=wire.player, protocol=wire.protocol))
            return
        if kind == "respawn":
            raise ValueError("unexpected Java world replacement during horse trial")
        if kind == "set_time":
            wire.age = struct.unpack_from(">q", raw)[0]
            return
        if kind == "remove_entities":
            for entity in _fields(kind, raw)["removed"]:
                if (pose := wire.subjects.pop(entity, None)) is not None:
                    wire.events.append(dict(kind=kind, tick=wire.tick, entity=entity, uuid=pose["uuid"]))
            return
        entity = cur.varint()
        index = len(wire.events)
        if kind == "add_entity":
            uid = str(UUID(bytes=cur.take(16)))
            cur.varint()  # registry identity is checked on the real Java entity
            pos = cur.f64(), cur.f64(), cur.f64()
            if entity in wire.subjects:
                raise ValueError(f"entity id reused before removal: {entity}")
            if not wire.expect_spawn or math.dist(pos, SPAWN) > .01:
                return
            _skip_lp_vec3(cur)
            pose = wire.subjects[entity] = dict(uuid=uid, born=index, spawn=pos, pos=pos,
                pitch=_packed(cur.u8()), yaw=_packed(cur.u8()), head_yaw=_packed(cur.u8()),
                rotation=None, rotation_kind=kind, rotation_tick=wire.tick, head=None, head_tick=wire.tick,
                on_ground=None)
        else:
            pose = wire.subjects.get(entity)
            if pose is None:
                return
            if kind == "teleport_entity":
                raise ValueError(f"uncontrolled teleport of pen entity {entity}")
            if kind != "set_entity_data":
                pose.update(_motion(kind, raw, pose["pos"]))
                if kind in ROTATIONS:
                    pose.update(rotation=index, rotation_kind=kind, rotation_tick=wire.tick)
                if kind == "rotate_head":
                    pose.update(head=index, head_tick=wire.tick)
        wire.events.append(dict(kind=kind, index=index, ns=time.monotonic_ns(), tick=wire.tick,
                                age=wire.age, entity=entity, raw=raw.hex(), **pose))


def _vector(value):
    return tuple(float(part.strip().rstrip("dDfF")) for part in value[1:-1].split(","))


def _authority(reply, uid):
    actual, row = _one_entity(reply)
    if actual != uid or row["OnGround"] not in ("0b", "1b"):
        raise ValueError(f"wrong or incomplete server horse: {reply!r}")
    if (int(row.get("Age", "0")) < 0 or any(row.get(k, "0b") != "0b" for k in ("Tame", "NoAI", "NoGravity"))
            or any(k in row for k in ("Owner", "leash")) or row.get("Passengers", "[]") != "[]"):
        raise ValueError(f"uncontrolled horse: {reply!r}")
    yaw, pitch = _vector(row["Rotation"])
    return dict(pos=_vector(row["Pos"]), motion=_vector(row["Motion"]), yaw=yaw, pitch=pitch,
                on_ground=row["OnGround"] == "1b", health=float(row["Health"].rstrip("fF")),
                flags={k: row[k] for k in ("Age", "Air", "NoAI", "NoGravity", "Tame", "EatingHaystack",
                       "FallDistance", "fall_distance", "Passengers", "leash") if k in row})


def _silhouette(empty, path, eye, position, focal):
    """Measure the top of the new silhouette against the vacant lime wall.

    Project the Java feet, not the summon point. Ignore the animated water,
    HUD and both player pads. Heights are apparent blocks at the horse's
    depth, not fitted model angles. Positive horizontal offset is screen right.
    """
    from PIL import Image

    x, y, z = position
    scale = focal / (z - eye["z"])
    u = empty.width / 2 - (x - eye["x"]) * scale
    feet = empty.height / 2 + (eye["eye_y"] - y) * scale
    bottom = empty.height / 2 + (eye["eye_y"] - max(y + .8, 144.2)) * scale
    box = tuple(round(n) for n in (u - 2.25 * scale, feet - 3.25 * scale, u + 2.25 * scale, bottom))
    if box[3] <= box[1]:  # Even the top of the search region is below water.
        return dict(box=box, changed=0, scale=scale, visible=False)
    with Image.open(path) as image:
        new = image.crop(box).convert("RGB")
    old = empty.crop(box)
    a, b = old.load(), new.load()
    top, count, width_sum, top_count = None, 0, 0, 0
    for j in range(new.height):
        n = total = 0
        for i in range(new.width):
            r, g, blue = a[i, j]
            if g <= max(40, 1.3 * r, 1.6 * blue):
                continue
            r1, g1, b1 = b[i, j]
            if g1 <= max(40, 1.3 * r1, 1.6 * b1) and max(abs(r-r1), abs(g-g1), abs(blue-b1)) >= 25:
                n += 1
                total += i
        if n >= .05 * scale:
            count += n
            if top is None:
                top = j
            if j <= top + .24 * scale:
                width_sum += total
                top_count += n
    result = dict(box=box, changed=count, scale=scale, visible=count >= .08 * scale**2)
    if top_count:
        result.update(top_x=(box[0] + width_sum / top_count - u) / scale, height=(feet - box[1] - top) / scale)
    return result


def _ready(state, name, at, active=False):
    p = state["player"]
    if (p["name"] != name or math.dist(_xyz(p), at) > .04 or p["health"] <= 0 or state["screen"]["open"]
            or state["overlay"]["open"] or state["dimension"] != "minecraft:overworld"):
        return False
    if name == CAMERA:
        return p["game_mode"] == "spectator" and _angle(p["yaw"], 0) < .01 and abs(p["pitch"]) < .01
    item = state["selected_item"]
    return (p["game_mode"] == "survival" and p["on_ground"] and not p["in_water"] and not p["crouching"]
            and (item["count"] == 1 and item["item_id"] == LURE if active else item["count"] == 0))


class Scene:
    def __init__(self, gate, root, server, clients, proxy, scenario, result):
        self.gate, self.root, self.server, self.proxy = gate, root, server, proxy
        self.actor, self.camera = clients
        self.result, self.scenario = result, scenario
        self.focal = SIZES[1][1] / (2 * math.tan(math.radians(scenario["client_settings"]["fov"] / 2)))

    def command(self, text):
        self.gate.remaining()
        reply = self.server.command(text)
        self.result["console"].append([text, reply])
        return reply

    def fixture(self, text):
        self.gate.report["fixture_commands"].append(text)
        self.command(text)

    def clock(self):
        value = _game_time(self.command("time query gametime"))
        if value is None:
            raise RuntimeError("missing authoritative game-time fence")
        return value

    def prepare(self):
        self.fixture("gamemode spectator @a")
        self.fixture("tp @a 168.5 166 169.5 0 0")
        for client in (self.camera, self.actor):
            client.wait(lambda s: s["player"]["game_mode"] == "spectator" and s["player"]["y"] == 166,
                        "arrived_in_arena_chunk", timeout_seconds=15)
            client.call("minecraft_wait_for_loaded_block", {"x": 168, "y": 143, "z": 169,
                                                           "timeout_seconds": client.remaining(limit=15)})
        for step in self.scenario["steps"]:
            self.fixture(step["cmd"])
        self.viewer = self.camera.wait(lambda s: _ready(s, CAMERA, EYE_PAD), "stationary_spectator",
                                       timeout_seconds=15)["player"]
        self.player = self.actor.wait(lambda s: _ready(s, ACTOR, PARK), "survival_out_of_range",
                                      timeout_seconds=15)["player"]
        self.result.update(viewer=self.viewer, actor=self.player)
        with self.proxy.lock:
            streams = [w for w in self.proxy.connections if w.played]
            if (len(streams) != 2 or any(w.protocol != 777 for w in streams)
                    or {w.player for w in streams} != {p["entity_id"] for p in (self.viewer, self.player)}):
                raise ValueError("expected two live Java 26.3 Login identities")
            self.wire, = [w for w in streams if w.player == self.viewer["entity_id"]]

    def terrain(self, depth):
        # All nine columns, source-to-floor, plus the eye apertures and rim.
        floor = 143 - depth
        self.camera.call("minecraft_wait_for_block_state", {"x": 168, "y": 144-depth if depth else 143, "z": 169,
            "block_id": "minecraft:water" if depth else "minecraft:stone",
            "timeout_seconds": self.camera.remaining(limit=12)})
        scan = self.camera.call("minecraft_scan_blocks", {"min_x": 166, "max_x": 170, "min_y": 139,
            "max_y": 148, "min_z": 167, "max_z": 171})
        cells = {_xyz(b): b for b in scan["blocks"]}
        for x in range(166, 171):
            for z in range(167, 172):
                for y in range(139, 149):
                    if y == 139:
                        block = "stone"
                    elif z in (167, 171):
                        block = "barrier"
                    elif x in (166, 170):
                        block = "air" if (y == 145 or y >= 144 and z == 169) else "barrier"
                    else:
                        block = "stone" if y <= floor else "water" if y < 144 else "air"
                    cell = cells[x, y, z]
                    if cell["block_id"] != "minecraft:" + block or cell["fluid"]["empty"] != (block != "water"):
                        raise RuntimeError(f"wrong {depth}-deep horse pen at {(x, y, z)}: {cell}")
        for y, block in ((floor, "stone"), (143, "water" if depth else "stone"), (144, "air")):
            if _game_time(self.command(f"execute if block 168 {y} 169 minecraft:{block} run time query gametime")) is None:
                raise RuntimeError(f"server did not confirm {block} at 168 {y} 169")

    def stamp(self):
        with self.proxy.lock:
            if self.proxy.errors:
                raise RuntimeError(f"Java horse trace failed: {self.proxy.errors}")
            pose = self.wire.subjects.get(self.entity["entity_id"])
            if not pose or pose["uuid"] != self.entity["entity_uuid"] or pose["born"] != self.born:
                raise RuntimeError("missing or replaced camera-side horse epoch")
            return dict(ns=time.monotonic_ns(), tick=self.wire.tick, index=len(self.wire.events),
                        age=self.wire.age, **pose)

    def body(self, at):
        view = self.camera.call("minecraft_list_entities", {"radius": 32, "limit": 128})
        rows = view["entities"]
        horses = [r for r in rows if r["entity_type"] == HORSE]
        if view["truncated"] or len(horses) != 1 or any(horses[0][k] != v for k, v in self.entity.items()):
            raise RuntimeError("incomplete or different horse in the Java frame")
        subject = horses[0]
        if subject["health"] <= 0 or subject["bounding_box"]["max_y"] - subject["bounding_box"]["min_y"] < 1:
            raise RuntimeError("not a live adult horse")
        local, = [r for r in rows if r["local_player"]]
        if (local["entity_uuid"] != self.viewer["entity_uuid"] or math.dist(_xyz(local), EYE_PAD) > .04
                or _angle(local["yaw"], 0) > .01 or abs(local["pitch"]) > .01):
            raise RuntimeError("camera moved during acquisition")
        peer, = [r for r in rows if r["entity_uuid"] == self.player["entity_uuid"]]
        if math.dist(_xyz(peer), at) > .12 or peer["health"] <= 0:
            raise RuntimeError(f"cue player not actually at {at}: {peer}")
        if any("health" in r and not r["local_player"] and r not in (subject, peer)
               and math.dist(_xyz(r), SPAWN) < 10 for r in rows):
            raise RuntimeError("unexpected living target in horse pen")
        return dict(pos=_xyz(subject), **{k: subject[k] for k in (
            "yaw", "pitch", "on_ground", "in_water", "swimming", "pose", "health")})

    def frame(self, name, empty, at):
        lo = self.clock()
        authority = _authority(self.command("data get entity " + self.entity["entity_uuid"]), self.entity["entity_uuid"])
        before = self.body(at)
        wire = self.stamp()
        path = capture_java(self.camera, self.root, name)
        end = self.stamp()
        after = self.body(at)
        hi = self.clock()
        mid = tuple((a + b) / 2 for a, b in zip(before["pos"], after["pos"], strict=True))
        pixels = _silhouette(empty, path, self.viewer, mid, self.focal)
        return dict(ticks=[lo, hi], server=authority, java=before, java_after=after, wire=wire, wire_after=end,
                    png=path, pixels=pixels)

    def phase(self, case, name, cue, at, empty):
        label = name + "-" + cue
        phase = case["phases"][cue] = dict(at=at, before=self.stamp(), frames=[])
        if cue == "west_low":
            self.fixture(f"item replace entity {ACTOR} hotbar.0 with {LURE}")
        elif cue == "withdrawn":
            self.fixture("clear " + ACTOR)
        if cue != "idle":
            self.fixture(f"tp {ACTOR} {at[0]} {at[1]} {at[2]} 0 0")
        phase["target"] = self.actor.wait(lambda s: _ready(s, ACTOR, at, at != PARK), label + "_position_and_hand",
                                         timeout_seconds=12)["player"]
        self.camera.wait(lambda _: any(r["entity_uuid"] == self.player["entity_uuid"] and math.dist(_xyz(r), at) < .12
                         for r in self.camera.call("minecraft_list_entities", {"radius": 32, "limit": 128})["entities"]),
                         label + "_cue_received", timeout_seconds=12)
        phase["start"] = self.clock()
        # Fixed exposure, never stop on a lucky glance. Capture every sample;
        # independent continuous wire history retains even sub-frame nods.
        for i in range(40):
            row = self.frame(f"{label}-{i:02d}", empty, at)
            phase["frames"].append(row)
            if row["ticks"][0] - phase["start"] >= WINDOW:
                break
            self.camera.call("minecraft_wait_ticks", {"ticks": 2})
        end = phase["frames"][-1]["wire_after"]
        with self.proxy.lock:
            events = self.wire.events[phase["before"]["index"]:end["index"]]
        phase["metrics"] = _metrics(phase, [e for e in events if e.get("born") == self.born])
        self.actor.check(label + "_held", _ready(self.actor.observe(), ACTOR, at, at != PARK))
        self.camera.check(label + "_camera", _ready(self.camera.observe(), CAMERA, EYE_PAD))

    def course(self, name, depth):
        from PIL import Image

        case = self.result["cases"][name] = dict(depth=depth, phases={})
        if not depth:
            self.fixture("fill 167 140 168 169 143 170 minecraft:stone")
        else:
            self.fixture(f"fill 167 {144-depth} 168 169 143 170 minecraft:water")
        self.terrain(depth)
        self.camera.call("minecraft_wait_ticks", {"ticks": 8})
        case["vacant"] = capture_java(self.camera, self.root, name + "-vacant")
        with self.proxy.lock:
            mark = len(self.wire.events)
            self.wire.expect_spawn = True
        self.fixture("summon minecraft:horse 168.5 144 169.5 {PersistenceRequired:1b,Rotation:[0f,0f]}")
        horse = self.camera.call("minecraft_wait_for_visible_entity", {"entity_type": HORSE, "radius": 16,
                                                                    "timeout_seconds": self.camera.remaining(limit=12)})
        self.entity = case["identity"] = {key: horse[key] for key in ("entity_type", "entity_uuid", "entity_id")}
        with self.proxy.lock:
            self.wire.expect_spawn = False
            self.born = self.wire.subjects[horse["entity_id"]]["born"]
        spawn = case["spawn"] = self.stamp()
        self.camera.check(name + "_fresh_spawn", spawn["born"] >= mark and math.dist(spawn["spawn"], SPAWN) < .01
                          and horse["entity_type"] == HORSE and all(other is case or
                          other["identity"]["entity_uuid"] != horse["entity_uuid"] for other in self.result["cases"].values()))
        with Image.open(case["vacant"]) as image:
            empty = image.convert("RGB")
        for cue, at in CUES.items():
            self.phase(case, name, cue, at, empty)
        self.terrain(depth)
        self.fixture("kill " + horse["entity_uuid"])
        gone = self.camera.call("minecraft_wait_for_entity_removed", {
            **self.entity, "timeout_seconds": self.camera.remaining(limit=12)})
        self.camera.check(name + "_removed", gone["removed"] and gone["entity_uuid"] == horse["entity_uuid"])


def _reversals(values):
    """Count rapid opposite pitch steps, including ones absent from Java stills."""
    steps = [(t, b - a) for (_, a), (t, b) in pairwise(values) if abs(b - a) >= 7]
    return sum(t2 - t1 <= 10 and a * b < 0 for (t1, a), (t2, b) in pairwise(steps))


def _stable(frame):
    a, b = frame["java"], frame["java_after"]
    return (frame["pixels"]["visible"] and math.dist(a["pos"], b["pos"]) < .35
            and abs(a["pitch"] - b["pitch"]) < 8 and _angle(a["yaw"], b["yaw"]) < 15
            and frame["wire_after"]["tick"] - frame["wire"]["tick"] <= 6)


def _metrics(phase, events):
    frames, at = phase["frames"], phase["at"]
    late = [f for f in frames if f["ticks"][0] - phase["start"] >= SETTLED]
    end = frames[-1]["ticks"][0] - phase["start"]
    stamps = [f["ticks"][0] for f in frames]
    clocks = [f["wire"]["tick"] for f in frames]
    result = dict(elapsed=end, frames=len(frames), settled=len(late), client_ticks=clocks[-1] - clocks[0],
                  complete=WINDOW <= end <= WINDOW + 30 and len(frames) >= 10 and len(late) >= 6
                  and all(0 < b - a <= 24 for a, b in pairwise(stamps)) and clocks[-1] - clocks[0] >= 60
                  and all(b > a for a, b in pairwise(clocks)) and all(0 <= b - a <= 18 for a, b in
                  (f["ticks"] for f in frames)))
    if not result["complete"]:
        return result
    stable = [f["pixels"] for f in late if _stable(f)]
    result.update(stable=len(stable), visible=sum(f["pixels"]["visible"] for f in late),
                  in_pen=all(167 < x < 170 and 168 < z < 171 and 139.99 <= y <= 145
                             for f in frames for x, y, z in (f[k]["pos"] for k in ("server", "wire", "java", "java_after"))),
                  publications={kind: sum(e["kind"] == kind for e in events) for kind in sorted(ROTATIONS | {"rotate_head"})})
    if stable:
        result.update(top_x=median(p["top_x"] for p in stable), height=median(p["height"] for p in stable))
    for source in ("server", "wire", "java"):
        pitches = [f[source]["pitch"] for f in late]
        timeline = [(f["wire"]["tick"], f[source]["pitch"]) for f in frames]
        if source == "wire":
            timeline = [(phase["before"]["tick"], phase["before"]["pitch"])] + [
                (e["tick"], e["pitch"]) for e in events if e["kind"] in ROTATIONS]
        result[source] = dict(pitch=median(pitches), range=[min(pitches), max(pitches)],
                              up=sum(v < -15 for v in pitches) / len(late), reversals=_reversals(timeline))
    for source in ("server", "java"):
        result[source].update(ground=sum(f[source]["on_ground"] for f in late) / len(late),
                              y=median(f[source]["pos"][1] for f in late))
        result[source]["desync"] = {
            "pitch": median(abs(f[source]["pitch"] - f["wire"]["pitch"]) for f in late),
            "yaw": median(_angle(f[source]["yaw"], f["wire"]["yaw"]) for f in late),
            "pos": median(math.dist(f[source]["pos"], f["wire"]["pos"]) for f in late)}
    result["water"] = sum(f["java"]["in_water"] for f in late) / len(late)
    result["head_body"] = median(_angle(f["wire"]["yaw"], f["wire"]["head_yaw"]) for f in late)
    if at != PARK:
        def bearing(pose):
            x, _, z = pose["pos"]
            return math.degrees(math.atan2(x - at[0], at[2] - z))

        for source in ("server", "wire", "java"):
            result[source]["yaw_error"] = median(_angle(f[source]["yaw"], bearing(f[source])) for f in late)
        errors = [_angle(f["wire"]["head_yaw"], bearing(f["java"])) for f in late]
        result.update(head_error=median(errors), aimed=sum(v <= 30 for v in errors) / len(errors))
    return result


def _phase_errors(cue, m, depth, ref):
    # Quality floors apply to stock too. Tolerances are measurement allowances,
    # not a second implementation of the horse look controller.
    if not m.get("complete"):
        return ["insufficient distinct game-time samples"]
    failures = []
    if not m["in_pen"]:
        failures.append("horse left the measured pen")
    if m["stable"] < 4 or m["visible"] < .75 * m["settled"]:
        failures.append("missing stable Java silhouettes")
    if depth == 0:
        if m["water"] or m["server"]["ground"] < .8 or abs(m["server"]["y"] - 144) > .1:
            failures.append("not standing on dry land")
    elif m["water"] < .55 or not 142.6 <= m["server"]["y"] <= 144.1 or (depth == 4 and m["server"]["ground"] > .2):
        failures.append("not in the water column or sunk to the bottom")
    for s in ("server", "wire", "java"):
        pose, baseline = m[s], ref[s] if ref is not None else None
        if CUES[cue] == PARK and (abs(pose["pitch"]) > 10 or pose["up"] > .25):
            failures.append(s + " sustained idle pitch")
        if pose["reversals"] > (4 if baseline is None else min(4, baseline["reversals"] + 2)):
            failures.append(s + " rapid nodding")
        if baseline and abs(pose["pitch"] - baseline["pitch"]) > 11:
            failures.append(s + " pitch outside stock range")
        if baseline and CUES[cue] != PARK and pose["yaw_error"] > baseline["yaw_error"] + 35:
            failures.append(s + " facing diverged from stock")
        if s != "wire":
            for axis, limit in (("pitch", 7), ("yaw", 18), ("pos", .4)):
                if pose["desync"][axis] > limit:
                    failures.append(f"{s}/wire {axis} desync")
    if CUES[cue] != PARK:
        if m["aimed"] < .55 or m["head_error"] > 25:
            failures.append("head yaw did not follow target")
        if cue == "east_high" and not m["publications"]["rotate_head"]:
            failures.append("no fresh opposite head turn")
        if cue in ("west_high", "east_low") and not any(m["publications"][k] for k in ROTATIONS):
            failures.append("no fresh pitch publication after height change")
        if m.get("top_x", 0) * (1 if cue.startswith("west") else -1) < .18:
            failures.append("upper silhouette not facing cue")
        if ref and (abs(m["head_body"] - ref["head_body"]) > 45 or m["aimed"] < ref["aimed"] - .3):
            failures.append("head/body separation or aim duty differs from stock")
    return failures


def _evaluate(cases, stock=None):
    errors = []
    ids = set()
    for name, depth in DEPTHS.items():
        case = cases.get(name, {})
        uid = case.get("identity", {}).get("entity_uuid")
        if not uid or uid in ids or case.get("depth") != depth or set(case.get("phases", {})) != set(CUES):
            errors.append(name + ": missing or reused subject, surface or exposure")
            continue
        ids.add(uid)
        metrics = {k: v["metrics"] for k, v in case["phases"].items()}
        refs = None if stock is None else stock[name]["phases"]
        for cue, m in metrics.items():
            ref = None if refs is None else refs[cue]["metrics"]
            errors.extend(f"{name}/{cue}: {error}" for error in _phase_errors(cue, m, depth, ref))
        if not all(m["complete"] and m["stable"] >= 4 for m in metrics.values()):
            continue
        for side in ("west", "east"):
            low, high = (metrics[side + suffix] for suffix in ("_low", "_high"))
            for source in ("server", "wire", "java"):
                if low[source]["pitch"] - high[source]["pitch"] < 8 or high[source]["pitch"] > -8:
                    errors.append(f"{name}/{side}: {source} lacks directed height response")
            # The uppermost pixel can belong to ears or body, not the moving
            # muzzle. Keep the recorded heights for visual review; they cannot
            # establish a directed head-pitch response on their own.
    return errors


def _arm(ctx, gate, scenario, content, name, server):
    root = gate.artifact_dir / name
    java = root / "java"
    result = gate.report["arms"][name] = dict(cases={}, console=[], group=str(java / "group.json"),
                                             wire=str(root / "light-wire-trace.json"))
    ctx.logs.extend([str(server.log_path), str(java / "weston.log")])
    for i, size in enumerate(SIZES):
        game = java / f"client-{i:02d}/game"
        game.mkdir(parents=True)
        (game / "options.txt").write_text(java_options(**scenario["client_settings"], screen_size=size,
                                                        hide_chat=scenario["java_hide_chat"]))
        ctx.logs.append(str(game.parent / "client.log"))
    trace = Trace(content)
    with ExitStack() as stack:
        stack.enter_context(server)
        if name == "solaris":
            server.start(timeout=gate.remaining(limit=75))
            stack.callback(server.stop)
        for text in ("difficulty peaceful", "gamerule minecraft:spawn_mobs false", "time set noon",
                     "gamerule minecraft:advance_time false", "weather clear", "gamerule minecraft:fall_damage false",
                     "setworldspawn 168 144 165"):
            gate.report["fixture_commands"].append(text)
            result["console"].append([text, server.command(text)])
        proxy = LightWireProxy(server.port, root, trace.receive, trace.send, decode_light=False)
        stack.callback(proxy.close)
        clients = stack.enter_context(client_group(java, 2, proxy.address, client_profile="vanilla",
                                                   timeout_seconds=gate.remaining(limit=90)))
        probes = []
        for i, client in enumerate(clients):
            require_tools(client.list_tools(), TOOLS, SCENARIO)
            client.scene_window_size = SIZES[i]
            probes.append(stack.enter_context(ProbeSteps(client, root / NAMES[i], gate.remaining(limit=None), SCENARIO)))
        scene = Scene(gate, root, server, probes, proxy, scenario, result)
        try:
            scene.prepare()
            for surface, depth in DEPTHS.items():
                scene.course(surface, depth)
        finally:
            gate.report["screenshots"].extend(scene.camera.report.get("screenshots", ()))
    if proxy.errors or sum(w.played for w in proxy.connections) != 2:
        raise RuntimeError(f"{name}: expected two uninterrupted Java streams: {proxy.errors}")
    return result["cases"]


def run(ctx: ProfileContext, scenario: dict) -> dict:
    if (ctx.client != "java" or not ctx.windowed or ctx.platform is not None or ctx.plugins_dir is not None
            or ctx.extra_args or os.environ.get("SCENE_SHOT_SCENARIO") or not os.environ.get("KRASNOKAMEN_SERVER_BINARY")
            or os.environ.get("KRASNOKAMEN_JAVA_VERSION") != "26.3"):
        raise ValueError(f"{SCENARIO} requires pinned Core and --client java --windowed (26.3), no Loader or plugins")
    content, binary = vanilla_content(), _server_binary(ctx)
    if json.loads((content / "version.json").read_bytes())["id"] != "26.3":
        raise ValueError(f"{SCENARIO} requires 26.3 server content")
    jar = resolve_jar("26.3", os.environ.get("KRASNOKAMEN_ORACLE_JAR")).resolve()
    java = str(Path(resolve_java()).resolve())
    inputs = _identity(binary, content)
    with jar.open("rb") as stream:
        inputs["stock_server"] = {"path": str(jar), "sha256": hashlib.file_digest(stream, "sha256").hexdigest()}
    root = (ctx.artifact_dir / SCENARIO).resolve()
    seed, view = scenario["seed"], scenario["server_view_distance"]
    ctx.client_evidence.update(probe_scope=SCENARIO, headless=False, java_version="26.3", seed=seed,
        java_client_profile="vanilla", inputs=inputs, server_binary_path=str(binary),
        server_binary_sha256=inputs["server"]["sha256"], world_dir=str(root / "solaris/server/world"),
        java_group_receipt=str(root / "solaris/java/group.json"))
    gate = ProbeSteps(None, root, ctx.timeout_seconds or 600, SCENARIO)
    gate.report.update(arms={}, screenshots=[], inputs=inputs, scope={
        "timing": "Game-time brackets, server NBT, Java poses and camera connection before/after each PNG. Not atomic.",
        "angles": "RotateHead is yaw only. Rotation/Java yaw are entity facing, not the interpolated renderer torso. "
                  "Pitch comes from Rotation, movement rotations and Java; the upper silhouette is an independent image measure.",
        "review": "Inspect the vacant and ordered PNGs per horse. Compare motion, rearing and head relative to the moving body. "
                  "The experiment uses one Survival player holding a golden carrot, not feeding or riding."})
    try:
        with gate:
            stock_server = VanillaMatrixServer(root / "stock/server", seed=seed, jar=jar, java=java, use_mem_run=False,
                timeout=20, properties={"max-players": "2", "view-distance": str(view), "simulation-distance": str(view),
                    "white-list": "false", "generator-settings": json.dumps({"biome": "minecraft:plains",
                    "layers": [{"height": 208, "block": "minecraft:stone"}], "features": False,
                    "lakes": False, "structure_overrides": []})})
            stock = _arm(ctx, gate, scenario, content, "stock", stock_server)
            stock_errors = gate.report["stock_errors"] = _evaluate(stock)
            gate.report["assertions"]["stock_three_complete_live_responsive_horses"] = not stock_errors
            plugins = root / "solaris/plugins"
            plugins.mkdir(parents=True)
            server = ProtocolServer(binary=binary, run_dir=root / "solaris/server", port=reserve_matrix_port(),
                vanilla_data=content, seed=seed, view_distance=view, plugins_dir=plugins, command_timeout_seconds=20)
            server.config_overrides = {"server": {"spawn_protection": 0}}
            candidate = _arm(ctx, gate, scenario, content, "solaris", server)
            # Retain both series for diagnosis even if the stock AI did not
            # engage. Never use an unresolved stock exposure as a baseline.
            if stock_errors:
                raise RuntimeError("inconclusive stock 26.3 horse control: " + "; ".join(stock_errors))
            errors = gate.report["differences"] = _evaluate(candidate, stock)
            gate.check(PROVING_ASSERTION, not errors)
    except Exception as error:
        ctx.failure_scenario = {"scenario": gate.report, "error": str(error)}
        raise
    return {"scenario": gate.report, "screenshots": gate.report["screenshots"],
            "seed": seed, "client_evidence": ctx.client_evidence}
