"""Side view of a live flower/nest flight and physical Java picks in an adjacent lane."""
from __future__ import annotations

from contextlib import closing
import math
import os
import re
import uuid

from . import scene_shot
from .java_sprint_swim import _held, _java_keys, _position
from .native_craft_drag import Pointer
from .probe_steps import ObservationDeadlineExpired
from .settlement_quickwins_console import ConsoleFixtures

PROVING_ASSERTION = "bee_flight_full_bounds_clear"
BEE = "minecraft:bee"
CAMERA = (8.5, 144, 4.5)
# 26.3 EntityTypes registration (mc-data/entity_contract_26_1_2.rs),
# LivingEntity.getDefaultDimensions/getAgeScale. Pos is the bottom, not the centre.
SIZES = {"adult": (.55, .5), "baby": (.275, .25)}
# One relative-move quantum plus float roundoff at a touching face.
EPS = .00025


def _box(pos, age):
    width, height = SIZES[age]
    x, y, z = pos
    return {"min_x": x - width / 2, "max_x": x + width / 2, "min_y": y, "max_y": y + height,
            "min_z": z - width / 2, "max_z": z + width / 2}


def _pos(row):
    return [row[a] for a in "xyz"]


def _aligned(row, age):
    expected = _box(_pos(row), age)
    return all(abs(row["bounding_box"][key] - value) < 1e-5 for key, value in expected.items())


def _overlap(box, solids):
    # Check every occupied voxel, including partial overlaps on two or three axes.
    return [pos for pos in solids if all(box["min_" + a] < n + 1 - EPS and box["max_" + a] > n + EPS
                                         for a, n in zip("xyz", pos))]


def _face_probes(box):
    # A zero-delta selector is a *unit* box. Put its near face just inside/outside
    # each Java face, with its other two axes straddling the centre of the bee.
    centre = [(box["min_" + a] + box["max_" + a] - 1) / 2 for a in "xyz"]
    for index, axis in enumerate("xyz"):
        for side in ("min_", "max_"):
            face = side + axis
            for inset in (.01, -.01):
                start = centre.copy()
                start[index] = box[face] + (inset - 1 if side == "min_" else -inset)
                yield face, inset > 0, start


def _material(pos, gate, roof):
    x, y, z = pos
    if y == 143 or (z == 9 and x in (3, 12) and y < 148):
        return "stone"
    if y == 148:
        return "sea_lantern" if z == 9 else "air"
    if z == 8:
        return "glass"
    if z == 10:
        return "cyan_concrete"
    if x == 8:
        return gate
    if pos == (7, 146, 9):
        return roof
    return {(4, 145, 9): "bee_nest", (10, 145, 9): "dirt", (10, 146, 9): "poppy"}.get(pos, "air")


def _edge_aim(player, box):
    # Cross just inside the +X edge of the near (-Z) face, not the centre.
    dx, dz = player["x"] - box["max_x"], box["min_z"] - player["z"]
    # Java accepts whole degrees. Rounding down can leave the ray less
    # than .01 inside a receding bee even when the client selects it.
    yaw = round(math.degrees(math.atan2(dx + .025, dz)))
    if dz * math.tan(math.radians(yaw)) - dx <= .01:
        yaw += 1
    dy = player["eye_y"] - (box["min_y"] + box["max_y"]) / 2
    return {"yaw_deg": yaw,
            "pitch_deg": round(math.degrees(math.atan2(dy, math.hypot(dx, dz))))}


def _edge_inset(player, box):
    return box["max_x"] - (player["x"] - math.tan(math.radians(player["yaw"]))
                          * (box["min_z"] - player["z"]))


def _project(box, player):
    # Zero yaw/pitch, +Z forward. Project near AND far corners off the optical axis.
    f = 360 / math.tan(math.radians(35))
    depths = [box[s + "z"] - player["z"] for s in ("min_", "max_")]
    us = [640 - (box[s + "x"] - player["x"]) * f / d for d in depths for s in ("min_", "max_")]
    vs = [360 - (box[s + "y"] - player["eye_y"]) * f / d for d in depths for s in ("min_", "max_")]
    return math.floor(min(us)), math.floor(min(vs)), math.ceil(max(us)), math.ceil(max(vs))


def _body_pixels(empty, path, rect):
    # Same camera and backdrop. Reject a bare crosshair, white debug lines,
    # and a bee visible elsewhere in the frame. Never score an annotated copy.
    from PIL import Image
    with Image.open(empty) as before, Image.open(path) as after:
        old, new = (im.crop(rect).convert("RGB") for im in (before, after))
        a, b = old.load(), new.load()
        count = 0
        for y in range(old.height):
            for x in range(old.width):
                r, g, blue = b[x, y]
                if r > 65 and g > 40 and r > g * 1.04 and g > blue * 1.45:
                    r0, g0, b0 = a[x, y]
                    count += max(abs(r - r0), abs(g - g0), abs(blue - b0)) >= 25
        return count, old.width * old.height


def _ready(state, at):
    p = state["player"]
    return (not state["screen"]["open"] and not state["overlay"]["open"] and p["game_mode"] == "survival"
            and p["on_ground"] and not p["in_water"] and not p["crouching"] and p["health"] > 0
            and math.dist(_pos(p), at) < .001 and abs(math.remainder(p["yaw"], 360)) < .01
            and abs(p["pitch"]) < .01 and state["selected_item"]["count"] == 0)


class _Scene:
    def __init__(self, probe, artifact):
        self.probe, self.artifact = probe, artifact
        self.console = ConsoleFixtures(artifact, probe.observe()["player"]["name"])
        probe.report.update(console=[], flight=[], picks={}, frames={})

    def command(self, text):
        lines = self.console.run(text, timeout=self.probe.remaining(limit=10))
        self.probe.report["console"].append({"command": text, "reply": lines})
        return "\n".join(lines)

    def block(self, pos, material):
        name = "minecraft:" + material
        self.probe.call("minecraft_wait_for_block_state", dict(zip("xyz", pos)) | {
            "block_id": name, "timeout_seconds": self.probe.remaining(limit=10)})
        if "Test passed" not in self.command(f"execute if block {' '.join(map(str, pos))} {name}"):
            raise RuntimeError(f"unconfirmed fixture: {pos} {name}")

    def bee(self):
        view = self.probe.call("minecraft_list_entities", {"radius": 16, "limit": 64})
        bees = [row for row in view["entities"] if row["entity_type"] == BEE]
        self.probe.check("isolated_bee", not view["truncated"] and len(bees) <= 1)
        if bees:
            self.probe.check("same_bee", bees[0]["entity_uuid"] == self.identity)
            return bees[0]

    def summon(self, pos, age, moving, *, flower=None):
        self.identity = str(uuid.uuid4())
        controls = "" if moving else ",NoAI:1b,NoGravity:1b,Rotation:[180f,0f]"
        if flower is not None:
            controls += ",flower_pos:[I;" + ",".join(map(str, flower)) + "]"
        self.command(f"summon {BEE} {' '.join(map(str, pos))} "
                     f'{{UUID:"{self.identity}",Age:{-24000 if age == "baby" else 0},PersistenceRequired:1b{controls}}}')
        self.probe.wait(lambda _: self.bee() is not None, "bee_spawned", timeout_seconds=10)
        return self.bee()

    def health(self):
        reply = self.command(f"data get entity {self.identity} Health")
        match = re.search(r"has the following entity data: ([\d.]+)[fF]?\s*$", reply, re.M)
        if not match:
            raise RuntimeError(f"missing bee health: {reply}")
        return float(match[1])

    def position(self):
        return _position(self.command, self.identity, "Pos")

    def picture(self, label, at, empty):
        state = self.probe.observe()
        row = self.bee()
        self.probe.check(label + "_camera", _ready(state, at))
        path = scene_shot.capture_java(self.probe, self.artifact, label)
        rect = _project(row["bounding_box"], state["player"])
        count, area = _body_pixels(empty, path, rect)
        self.probe.report["frames"][label] = {"image": path, "empty": empty, "player": state["player"],
                                             "bee": row, "projected_box": rect, "new_gold_pixels": count}
        self.probe.check(label + "_body_rendered", count >= max(12, area * .015))
        return row

    def course(self, gate, roof):
        self.block((8, 145, 9), gate)
        self.block((7, 146, 9), roof)
        cells = self.probe.call("minecraft_scan_blocks", {
            "min_x": 3, "max_x": 12, "min_y": 143, "max_y": 148, "min_z": 8, "max_z": 10})["blocks"]
        actual = {tuple(_pos(b)): b for b in cells}
        self.solids = {}
        for x in range(3, 13):
            for y in range(143, 149):
                for z in range(8, 11):
                    p = (x, y, z)
                    material = _material(p, gate, roof)
                    block = actual.get(p)
                    self.probe.check("flight_course_blocks", block is not None and block["fluid"]["empty"]
                                     and block["block_id"] == "minecraft:" + material)
                    # Only air and poppy are non-colliding. Nest entry requires
                    # disappearance plus occupancy, not an exemption from this check.
                    if material not in ("air", "poppy"):
                        self.solids[p] = material

    def sample(self, label, gate):
        row = self.bee()
        sample = {"stage": label, "gate": gate, "java": row}
        self.probe.report["flight"].append(sample)
        if row is not None:
            server = sample["server_pos"] = self.position()
            boxes = [row["bounding_box"], _box(server, "adult")]
            sample["intersections"] = [_overlap(box, self.solids) for box in boxes]
            safe = (_aligned(row, "adult") and row["health"] == self.initial_hp and not any(sample["intersections"])
                    and all(4 < p[0] < 12 and 144 <= p[1] < 148 and 9 < p[2] < 10 for p in (_pos(row), server))
                    and (gate != "glass" or max(row["x"], server[0]) < 8)
                    and (gate != "bookshelf" or min(row["x"], server[0]) > 9))
        if row is None or not safe:
            self.probe.report["assertions"][PROVING_ASSERTION] = False
            sample["failure_image"] = scene_shot.capture_java(self.probe, self.artifact, label + "-violation")
            self.probe.check(PROVING_ASSERTION, False)
        return row, server

    def pressure(self, label, gate, close_to_face, empty):
        def approach(_):
            row, server = self.sample(label + "_approach", gate)
            return close_to_face(_pos(row)) and close_to_face(server)

        self.probe.wait(approach, label + "_approached", timeout_seconds=50)
        self.picture(label + "-contact", CAMERA, empty)
        for _ in range(4):
            self.probe.call("minecraft_wait_ticks", {"ticks": 6})
            self.sample(label + "_pressure", gate)
            hp = self.health()
            self.probe.report["flight"][-1]["server_health"] = hp
            if hp != self.initial_hp:
                self.probe.check(PROVING_ASSERTION, False)

    def flight(self):
        self.course("glass", "glass")
        empty = scene_shot.capture_java(self.probe, self.artifact, "empty-glass")
        nest = self.command("data get block 4 145 9")
        self.probe.check("bee_nest_initially_empty", "has the following block data:" in nest
                         and '"minecraft:bee"' not in nest)
        row = self.summon((6.5, 145.25, 9.5), "adult", True)
        self.initial_hp = self.health()
        self.probe.check("healthy_start", row["health"] == row["max_health"] == self.initial_hp > 0)
        self.pressure("glass_ceiling", "glass", lambda pos: pos[0] > 7.05 and pos[1] >= 145.43, empty)
        self.command("setblock 7 146 9 minecraft:air")
        self.course("glass", "air")
        self.pressure("glass_wall", "glass", lambda pos: pos[0] >= 7.6, empty)
        self.command("fill 8 144 9 8 147 9 minecraft:air")
        self.course("air", "air")

        def flower(_):
            row, server = self.sample("open_to_flower", "air")
            return all(p[0] > 9.55 and math.dist(p, (10.5, 146.5, 9.5)) < 1.2 for p in (_pos(row), server))

        self.probe.wait(flower, "bee_reached_flower", timeout_seconds=15)
        self.command("fill 8 144 9 8 147 9 minecraft:bookshelf")
        self.course("bookshelf", "air")
        # The same bee is still at the flower; the blocked return face is vacant.
        flower_view = scene_shot.capture_java(self.probe, self.artifact, "flower-bookshelf")
        self.pressure("bookshelf_wall", "bookshelf", lambda pos: pos[0] <= 9.4, flower_view)
        self.command("fill 8 144 9 8 147 9 minecraft:air")
        self.course("air", "air")

        def returning(_):
            row, server = self.sample("open_to_nest", "air")
            return max(row["x"], server[0]) < 7.7

        self.probe.wait(returning, "bee_returned_through_opening", timeout_seconds=15)
        removed = self.probe.call("minecraft_wait_for_entity_removed", {
            **{k: row[k] for k in ("entity_id", "entity_uuid", "entity_type")},
            "timeout_seconds": self.probe.remaining(limit=15)})
        occupant = self.command("data get block 4 145 9 bees[0].entity_data.id")
        health = self.command("data get block 4 145 9 bees[0].entity_data.Health")
        kept_hp = re.search(r"has the following block data: ([\d.]+)[fF]?\s*$", health, re.M)
        self.probe.check("bee_entered_nest_alive", removed["removed"] and removed["entity_uuid"] == self.identity
                         and 'has the following block data: "minecraft:bee"' in occupant
                         and kept_hp is not None and float(kept_hp[1]) == self.initial_hp)
        scene_shot.capture_java(self.probe, self.artifact, "nest-after-entry")
        self.probe.check(PROVING_ASSERTION, True)

    def server_faces(self, box):
        result = []
        for face, inside, (x, y, z) in _face_probes(box):
            text = self.command(f"execute unless entity @e[type={BEE},x={x:.6f},y={y:.6f},z={z:.6f},dx=0]")
            verdict, = [line for line in text.splitlines() if line in ("Test passed", "Test failed. Count: 1")]
            result.append({"face": face, "inside": inside, "found": verdict != "Test passed"})
        return result

    def pick(self, pointer, age, moving):
        label = f"bee_{age}" + ("_moving" if moving else "")
        case = self.probe.report["picks"][label] = {}
        at = (13.5 + SIZES[age][0] / 2 + .025, 144, 8.65)
        glass = (13, 145, 11)
        stop = (13, 145, 13) if moving else glass
        material = "cyan_concrete" if moving else "glass"
        self.command(f"setblock {' '.join(map(str, glass))} minecraft:{'air' if moving else 'glass'}")
        self.block(glass, "air" if moving else "glass")
        self.block(stop, material)
        self.command(f"tp @s {at[0]} 144 {at[2]} 0 0")
        self.probe.wait(lambda s: _ready(s, at), label + "_ready", timeout_seconds=10)
        empty = scene_shot.capture_java(self.probe, self.artifact, label + "-empty")
        start = (13.5, 145.5, 9.8)
        if moving:
            self.command("tick rate 2")  # Keep a real, unfrozen approach in reach across both picks.
        proof = label + "_edge_hit"
        # Aim down the clear corridor from spawn. Wandering until the next
        # flower search can cross the 0.025-block miss ray before the click.
        row = case["spawn"] = self.summon(start, age, moving, flower=(13, 145, 14) if moving else None)
        if not _aligned(row, age):
            self.probe.check(proof, False)
        if not moving:
            case["faces"] = self.server_faces(row["bounding_box"])
        hp = case["health_before"] = self.health()
        outside = case["outside"] = self.picture(label + "-outside", at, empty)
        origin = case["server_outside"] = self.position()
        target = case["miss_target"] = self.probe.observe()["target"]
        case["edge_miss"] = (target["type"] == "block" and target["block_id"] == "minecraft:" + material
                             and tuple(_pos(target)) == stop and .02 < at[0] - outside["bounding_box"]["max_x"] < .03)
        if not case["edge_miss"]:
            self.probe.check(proof, False)
        pointer.button(True)
        try:
            if not moving:
                self.block(glass, "air")  # This miss actually mined the block behind the bee.
        finally:
            pointer.button(False)
        self.probe.call("minecraft_wait_ticks", {"ticks": 2})
        if moving:
            self.probe.wait(lambda _: self.bee()["z"] > max(origin[2], outside["z"]) + .12,
                            label + "_advanced", timeout_seconds=10)
        case["health_after_miss"] = self.health()
        before = case["before_hit"] = self.bee()
        if not 0 < case["health_after_miss"] == hp == before["health"]:
            self.probe.check(proof, False)
        p = self.probe.observe()["player"]
        self.probe.call("minecraft_look", _edge_aim(p, before["bounding_box"]))
        self.probe.call("minecraft_wait_ticks", {"ticks": 1})
        state = self.probe.observe()
        case["hit_target"] = state["target"]
        row = case["inside"] = self.bee()
        case["server_at_hit"] = self.position()
        edge = case["edge_inset"] = _edge_inset(state["player"], row["bounding_box"])
        case["edge_selected"] = (state["target"]["type"] == "entity" and state["target"]["entity_uuid"] == self.identity
                                 and .01 < edge < .065 and _aligned(row, age))
        if not moving or not case["edge_selected"]:
            case["inside_image"] = scene_shot.capture_java(self.probe, self.artifact, label + "-inside")
        if not case["edge_selected"]:
            self.probe.check(proof, False)
        pointer.button(True)
        pointer.button(False)
        if moving:
            case["inside_image"] = scene_shot.capture_java(self.probe, self.artifact, label + "-inside-click")
            self.command("tick rate 20")
        try:
            self.probe.wait(lambda _: (b := self.bee()) is not None and b["health"] < hp,
                            label + "_damage_received", timeout_seconds=8, record=False)
        except ObservationDeadlineExpired:
            case["damage_timeout"] = self.bee()
            self.probe.check(proof, False)
        case["after"] = self.bee()
        case["health_after_hit"] = self.health()
        if moving:
            self.probe.check(label + "_travel", row["z"] > outside["z"] and case["server_at_hit"][2] > origin[2])
            neighbor = [(x, y, z) for z in range(9, 13) for x, y in
                        ((14, 144), (14, 145), (14, 146), (13, 146))]
            case["block_intersections"] = [_overlap(box, neighbor) for box in
                                           (row["bounding_box"], _box(case["server_at_hit"], age))]
            if any(case["block_intersections"]):
                self.probe.check(proof, False)
        else:
            self.probe.check(label + "_rest", all(math.dist(pos, start) < .001 for pos in
                             (origin, _pos(outside), _pos(row), case["server_at_hit"])))
        self.probe.check(proof, 0 < case["after"]["health"] == case["health_after_hit"] < hp
                         and (moving or all(r["inside"] == r["found"] for r in case["faces"])))
        self.command("kill " + self.identity)
        self.probe.call("minecraft_wait_for_entity_removed", {
            **{k: row[k] for k in ("entity_id", "entity_uuid", "entity_type")},
            "timeout_seconds": self.probe.remaining(limit=10)})


def execute(probe, artifact, steps, client):
    if client != "java" or os.environ.get("KRASNOKAMEN_JAVA_VERSION") != "26.3":
        raise ValueError("java-bee-bounds requires plain Java 26.3")
    scene = _Scene(probe, artifact)
    for step in steps:
        if step == {"wait_play": True}:
            probe.wait(lambda s: math.dist(_pos(s["player"]), CAMERA) < .01, "bee_arrival", timeout_seconds=15)
            probe.call("minecraft_wait_for_loaded_block", {"x": 8, "y": 143, "z": 9,
                                                         "timeout_seconds": probe.remaining(limit=15)})
        else:
            probe.report["fixture_commands"].append(step["cmd"])
            scene.command(step["cmd"])
    probe.wait(lambda s: _ready(s, CAMERA), "bee_camera_ready", timeout_seconds=15)
    owned = probe.client.p4_window
    key = _java_keys(owned["display"])
    # Java 26.3 en_us debug.show_hitboxes.help: F3+B renders the live box, not
    # a test-drawn rectangle. The PNG is supplemental to both bounds witnesses.
    with _held(key, "F3", "b"):
        probe.call("minecraft_wait_ticks", {"ticks": 1})
    probe.report["visual_review_required"] = [
        "Glass ceiling and wall and bookshelf wall: see the bee and the F3+B box on the clear side.",
        "Each age: compare the outside vs inside frames against the matching target and HP receipts.",
    ]
    scene.flight()
    scene.command("setblock 10 146 9 minecraft:air")
    scene.block((10, 146, 9), "air")
    with closing(Pointer(owned)) as pointer:
        for age in SIZES:
            scene.pick(pointer, age, False)
        scene.command("setblock 13 144 14 minecraft:dirt")
        scene.command("setblock 13 145 14 minecraft:poppy")
        scene.block((13, 145, 14), "poppy")
        for age in SIZES:
            scene.pick(pointer, age, True)
    return probe.report["screenshots"]
