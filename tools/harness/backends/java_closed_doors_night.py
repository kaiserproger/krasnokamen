"""Closed doors at night: emitted light, leaked light, and what the Java client shows.

One sealed stone chamber, one doorway at a time, camera 4.0 m from the door
face. Behind the door sits a sealed one-cell pocket whose only contents are a
sea-lantern control source (vanilla emission 15) and air, so the only path
from the source to the room is the door cell itself. Vanilla 26.3
`reports/block_light.json` gives every door state emission 0 / opacity 0:
a closed door emits nothing and does not stop light in the light engine,
while its textured panels may still be see-through where the model has
window cut-outs. The wire witness (`WireLight.levels`) and the client's own
`minecraft_read_block` light fields are read at both door halves, the cells
in front of them and the pocket behind, in four stages per case:

- source on, door closed before any use (first chunk delivery);
- source off, door still closed (emission detector: any light left at a door
  cell, on the wire or in the client, was emitted by the door state itself);
- source on, door opened by a real client interaction (positive control:
  the lantern must become visible through the doorway);
- source on again, door closed by interaction (the reported symptom is
  "glows until opened and closed again", so this must return to baseline).

A stone plug in place of the door is the occlusion control, iron and copper
doors run closed-only (no hand-open asserted), and the first case is
rejoined (disconnect/connect) to prove repeated chunk delivery reproduces
the same block states, wire light and pixels. Pixel regions are derived for
the fixed geometry: eye 117.62, pitch +8, vertical FOV 70 at 1280x720 puts
the door top (y=118) at row ~222, the half seam (y=117) at row ~368 and the
door bottom (y=116) at row ~504, 4.0 m away; horizontally the 1 m door spans
about x=576..704. Inner boxes keep clear of edges and of the hand/HUD.
"""
from __future__ import annotations

import json
import math
import os
from pathlib import Path

from .. import runtime
from .light_wire import LightWireProxy
from .probe_steps import ProbeSteps
from .scene_shot_client import capture_java, wait_play
from .settlement_quickwins_console import ConsoleFixtures

PROVING_ASSERTION = "closed_door_cells_dark_without_source"
PITCH = 8
REGIONS = {"upper": (595, 245, 685, 345), "lower": (595, 390, 685, 485),
           "wall": (770, 245, 840, 345)}
OPEN_MIN_MEAN = 50.0    # lantern through the open doorway fills the inner boxes
REJOIN_TOLERANCE = 6.0  # region-mean drift allowed across a chunk redelivery
# Doorways in the four walls of the fixture chamber (floor y=115, room
# y=116..119). `face` is the block face a player inside the room clicks.
DOORWAYS = {
    "north": {"door": (152, 116, -270), "facing": "south", "face": "south",
              "source": (152, 117, -271), "behind_lo": (152, 116, -271),
              "front": (152, 0, -269), "wall": (153, 0, -270),
              "camera": (152.5, 116, -265.5), "yaw": 180, "approach": (152.5, 116, -266.5)},
    "south": {"door": (152, 116, -258), "facing": "north", "face": "north",
              "source": (152, 117, -257), "behind_lo": (152, 116, -257),
              "front": (152, 0, -259), "wall": (153, 0, -258),
              "camera": (152.5, 116, -262.5), "yaw": 0, "approach": (152.5, 116, -261.5)},
    "west": {"door": (146, 116, -264), "facing": "east", "face": "east",
             "source": (145, 117, -264), "behind_lo": (145, 116, -264),
             "front": (147, 0, -264), "wall": (146, 0, -263),
             "camera": (151.5, 116, -263.5), "yaw": 90, "approach": (150.5, 116, -263.5)},
    "east": {"door": (158, 116, -264), "facing": "west", "face": "west",
             "source": (159, 117, -264), "behind_lo": (159, 116, -264),
             "front": (157, 0, -264), "wall": (158, 0, -263),
             "camera": (153.5, 116, -263.5), "yaw": -90, "approach": (154.5, 116, -263.5)},
}
# Two rounds rotate species across facings; hinge alternates with the round.
ROUNDS = (
    ("left", {"north": "oak", "south": "spruce", "west": "birch", "east": "jungle"}),
    ("right", {"north": "crimson", "south": "bamboo", "west": "dark_oak", "east": "cherry"}),
)
CLOSED_ONLY = (("iron_north", "north", "iron"), ("copper_north", "north", "copper"))


def _content():
    return Path(os.environ.get("KRASNOKAMEN_SERVER_VANILLA_DATA_DIR", runtime.REPO_ROOT / "data/vanilla"))


def start_proxy(port, artifact):
    content = _content()
    if (os.environ.get("KRASNOKAMEN_JAVA_VERSION") != "26.3" or
            json.loads((content / "version.json").read_bytes())["id"] != "26.3"):
        raise ValueError("java-closed-doors-night requires Java and server content 26.3")
    # decode_light=True: the proxy maintains the WireLight chunk table the
    # server actually sent, independent of what the client renders.
    return LightWireProxy(port, artifact, None, decode_light=True)


def _cells(dw):
    x, y, z = dw["door"]
    fx, _, fz = dw["front"]
    wx, _, wz = dw["wall"]
    return {"door_lo": (x, y, z), "door_hi": (x, y + 1, z),
            "front_lo": (fx, y, fz), "front_hi": (fx, y + 1, fz),
            "behind_lo": dw["behind_lo"], "source": dw["source"],
            "wall_hi": (wx, y + 1, wz)}


def _read_block(probe, pos):
    result = probe.call("minecraft_read_block", {"x": pos[0], "y": pos[1], "z": pos[2]})
    block = result.get("block") if isinstance(result.get("block"), dict) else result
    merged = dict(block)
    for key in ("block_light", "sky_light"):  # some clients flatten these to the top level
        if key in result:
            merged.setdefault(key, result[key])
    return merged


def _props(block):
    props = block.get("properties") or {}
    return dict(props) if isinstance(props, dict) else {}


def _block_id(block):
    return str(block.get("block_id", block.get("id", "")))


def _wait_props(probe, pos, want, label):
    # Read-back polling (the perimeter_qa door pattern): the state the client
    # holds must match before any light or pixel reading is charged to it.
    for _ in range(120):
        block = _read_block(probe, pos)
        if all(str(_props(block).get(k)).lower() == v for k, v in want.items()):
            return block
        probe.call("minecraft_wait_ticks", {"ticks": 5})
    raise RuntimeError(f"{label}: block at {pos} never reached {want}, last {_props(block)}")


def _at_camera(s, dw):
    return (s["dimension"] == "minecraft:overworld" and not s["screen"]["open"]
            and not s["overlay"]["open"]
            and math.dist([s["player"][k] for k in "xyz"], dw["camera"]) < .01)


def _ready(s, dw):
    p = s["player"]
    return (_at_camera(s, dw) and p["health"] > 0 and p["on_ground"] and not p["in_water"]
            and not p["crouching"] and abs(math.remainder(p["yaw"] - dw["yaw"], 360)) < .01
            and abs(p["pitch"] - PITCH) < .01)


def _wire(proxy, cells):
    def read(conn):
        return {name: (list(level) if level is not None else None)
                for name, pos in cells.items() for level in (conn.levels(*pos),)}
    return proxy.query(read)


def _settle(probe, proxy, cells, front_hi):
    """Wait until wire light and the client's front-cell reading stop moving."""
    previous = None
    for _ in range(40):
        probe.call("minecraft_wait_ticks", {"ticks": 10})
        wire = _wire(proxy, cells)
        client_front = _read_block(probe, front_hi).get("block_light")
        if wire == previous and isinstance(client_front, int):
            client = {name: _read_block(probe, pos).get("block_light")
                      for name, pos in cells.items() if name != "source"}
            return {"wire": wire, "client_block_light": client}
        previous = wire
    raise RuntimeError("door light never settled")


def _pictures(probe, artifact, label, dw, stage):
    from PIL import Image, ImageStat

    frames = stage["frames"] = []
    for index, ticks in enumerate((3, 5)):
        probe.call("minecraft_wait_ticks", {"ticks": ticks})
        state = probe.observe()
        probe.check(f"{label}_pose_{index}", _ready(state, dw))
        path = capture_java(probe, artifact, f"door-{label}-{index}")
        frame = {"image": path, "game_time": state["time"]["game_time"], "regions": {}}
        with Image.open(path) as image:
            for name, box in REGIONS.items():
                gray = image.crop(box).convert("L")
                hist = gray.histogram()
                frame["regions"][name] = {
                    "mean": ImageStat.Stat(gray).mean[0],
                    "bright_frac": sum(hist[41:]) / sum(hist)}
        frames.append(frame)
    stage["region_mean"] = {name: sum(f["regions"][name]["mean"] for f in frames) / len(frames)
                            for name in REGIONS}
    return frames


def execute(probe: ProbeSteps, artifact: Path, steps: list[dict], client: str) -> list[str]:
    proxy = probe.client.scene_proxy
    actor = probe.observe()["player"]
    console = ConsoleFixtures(artifact, actor["name"])
    shots = []
    cases = probe.report["closed_doors_night"] = {}
    probe.report.update(java_version="26.3", regions=REGIONS,
                        doorways={name: {"camera": dw["camera"], "door": dw["door"],
                                         "facing": dw["facing"]} for name, dw in DOORWAYS.items()},
                        actor_uuid=actor["entity_uuid"], console=[])

    def command(text):
        probe.report["fixture_commands"].append(text)
        reply = console.run(text, timeout=probe.remaining(limit=15))
        probe.report["console"].append({"command": text, "reply": reply})

    initial = DOORWAYS["north"]
    for step in steps:
        if "cmd" in step:
            command(step["cmd"])
        elif step == {"wait_play": True}:
            probe.wait(lambda s: _at_camera(s, initial), "door_room_arrival", timeout_seconds=20)
        else:
            raise ValueError(f"unexpected door fixture step {step}")

    def goto(dw, label):
        x, y, z = dw["camera"]
        command(f"tp @s {x} {y} {z} {dw['yaw']} {PITCH}")
        probe.wait(lambda s: _ready(s, dw), label + "_camera", timeout_seconds=20)
        probe.call("minecraft_look", {"yaw_deg": dw["yaw"], "pitch_deg": PITCH})

    def source(dw, on, label):
        x, y, z = dw["source"]
        target = "minecraft:sea_lantern" if on else "minecraft:air"
        command(f"setblock {x} {y} {z} {target}")
        for _ in range(120):
            if _block_id(_read_block(probe, (x, y, z))) == target:
                return
            probe.call("minecraft_wait_ticks", {"ticks": 5})
        raise RuntimeError(f"{label}: control source never became {target}")

    def place_door(dw, species, hinge, label):
        x, y, z = dw["door"]
        for half, dy in (("lower", 0), ("upper", 1)):
            command(f"setblock {x} {y + dy} {z} minecraft:{species}_door"
                    f"[facing={dw['facing']},half={half},hinge={hinge},open=false,powered=false]")
        lower = _wait_props(probe, (x, y, z),
                            {"facing": dw["facing"], "half": "lower", "hinge": hinge, "open": "false"}, label)
        upper = _wait_props(probe, (x, y + 1, z),
                            {"facing": dw["facing"], "half": "upper", "hinge": hinge, "open": "false"}, label)
        if _block_id(lower) != f"minecraft:{species}_door" or _block_id(upper) != _block_id(lower):
            raise RuntimeError(f"{label}: unexpected door blocks {lower} / {upper}")
        return {"lower": _props(lower), "upper": _props(upper)}

    def toggle(dw, want_open, label):
        x, y, z = dw["door"]
        ax, ay, az = dw["approach"]
        command(f"tp @s {ax} {ay} {az} {dw['yaw']} {PITCH}")
        probe.call("minecraft_wait_ticks", {"ticks": 20})
        probe.call("minecraft_look_at_block", {"x": x, "y": y, "z": z, "face": dw["face"]})
        probe.call("minecraft_use_item_on", {"x": x, "y": y, "z": z, "face": dw["face"], "hand": "main_hand"})
        want = "true" if want_open else "false"
        lower = _wait_props(probe, (x, y, z), {"open": want}, label)
        upper = _wait_props(probe, (x, y + 1, z), {"open": want}, label)
        return {"lower": _props(lower), "upper": _props(upper)}

    def stage(label, dw, row, kind):
        cells = _cells(dw)
        goto(dw, label)
        readings = _settle(probe, proxy, cells, cells["front_hi"])
        stage_row = row["stages"][kind] = readings
        shots.extend(f["image"] for f in _pictures(probe, artifact, label, dw, stage_row))
        return stage_row

    def rejoin(label):
        old = proxy.query(lambda conn: conn)
        probe.call("minecraft_disconnect")
        probe.wait(lambda s: not s["in_play"], label + "_left_play", outside_play=True, timeout_seconds=15)
        probe.call("minecraft_connect", {"server_addr": probe.client.scene_address})
        wait_play(probe)
        probe.check(label + "_new_connection", proxy.query(lambda conn: conn is not old))

    # Occlusion control: the north doorway is still the fixture's stone plug.
    dw = DOORWAYS["north"]
    row = cases["stone_control"] = {"doorway": "north", "door": "minecraft:stone", "stages": {}}
    source(dw, True, "stone_control")
    row["verified_blocks"] = {"lower": _props(_read_block(probe, dw["door"])),
                              "upper": _props(_read_block(probe, (dw["door"][0], dw["door"][1] + 1, dw["door"][2])))}
    stage("stone_control", dw, row, "on_closed")

    def door_case(label, dw_name, species, hinge, *, interact=True, first=False):
        dw = DOORWAYS[dw_name]
        row = cases[label] = {"doorway": dw_name, "species": species, "hinge": hinge,
                              "facing": dw["facing"], "interact": interact, "stages": {}}
        row["verified_blocks"] = place_door(dw, species, hinge, label)
        source(dw, True, label)
        on = stage(label + "_on", dw, row, "on_closed")
        if first:
            rejoin(label)
            goto(dw, label + "_rejoin")
            x, y, z = dw["door"]
            row["rejoin_props"] = {
                "lower": _props(_wait_props(probe, (x, y, z), {"open": "false"}, label)),
                "upper": _props(_wait_props(probe, (x, y + 1, z), {"open": "false"}, label))}
            again = stage(label + "_rejoin", dw, row, "on_rejoin")
            row["rejoin_wire_matches"] = again["wire"] == on["wire"]
        source(dw, False, label)
        stage(label + "_off", dw, row, "off_closed")
        if interact:
            source(dw, True, label)
            row["opened_props"] = toggle(dw, True, label + "_open")
            stage(label + "_open", dw, row, "open")
            row["closed_again_props"] = toggle(dw, False, label + "_close")
            stage(label + "_closed_again", dw, row, "closed_again")
            source(dw, False, label)
        return row

    first = True
    for hinge, by_doorway in ROUNDS:
        for dw_name, species in by_doorway.items():
            door_case(f"{species}_{dw_name}", dw_name, species, hinge, first=first)
            first = False
    for label, dw_name, species in CLOSED_ONLY:
        door_case(label, dw_name, species, "left", interact=False)

    if proxy.errors:
        raise RuntimeError(f"door wire failed: {proxy.errors}")

    def wire_block(row, kind, cell):
        level = row["stages"][kind]["wire"].get(cell)
        return None if level is None else level[1]

    def wire_sky(row, kind, cell):
        level = row["stages"][kind]["wire"].get(cell)
        return None if level is None else level[0]

    def dark(row, kind):
        # Even at zero light, birch and iron are brighter than dark oak.
        # Reject bright patches in either frame, not an average over materials.
        return all(frame["regions"][name]["bright_frac"] == 0
                   for frame in row["stages"][kind]["frames"] for name in ("upper", "lower"))

    door_rows = [r for r in cases.values() if r.get("door") != "minecraft:stone"]
    probe.check(PROVING_ASSERTION, all(
        wire_block(r, "off_closed", "door_lo") == 0 and wire_block(r, "off_closed", "door_hi") == 0
        and r["stages"]["off_closed"]["client_block_light"].get("door_lo") == 0
        and r["stages"]["off_closed"]["client_block_light"].get("door_hi") == 0
        for r in door_rows))
    probe.check("closed_door_faces_dark_without_source",
                all(dark(r, "off_closed") for r in door_rows))
    probe.check("door_cells_sky_dark_at_night", all(
        wire_sky(r, "off_closed", cell) == 0
        for r in door_rows for cell in ("door_lo", "door_hi", "front_lo", "front_hi")))
    probe.check("stone_wall_blocks_control_source",
                wire_block(cases["stone_control"], "on_closed", "front_lo") == 0
                and wire_block(cases["stone_control"], "on_closed", "front_hi") == 0
                and dark(cases["stone_control"], "on_closed"))
    probe.check("control_source_emits_15",
                wire_block(cases["stone_control"], "on_closed", "source") == 15)
    probe.check("open_doorway_shows_control_source", all(
        (r["stages"]["open"]["region_mean"]["upper"] + r["stages"]["open"]["region_mean"]["lower"]) / 2 >= OPEN_MIN_MEAN
        for r in door_rows if r["interact"]))
    probe.check("door_recloses_to_first_closed_baseline", all(
        all(abs(r["stages"]["closed_again"]["region_mean"][name]
                - r["stages"]["on_closed"]["region_mean"][name]) <= REJOIN_TOLERANCE
            for name in ("upper", "lower"))
        for r in door_rows if r["interact"]))
    # The source sits beside the upper half. A closed door has zero
    # opacity in 26.3. Check both delivery paths, not just server light.
    levels = {"door_hi": 14, "door_lo": 13, "front_hi": 13, "front_lo": 12}
    probe.check("closed_door_light_attenuates_from_source", all(
        wire_block(r, kind, cell) == expected == stage["client_block_light"].get(cell)
        for r in door_rows for kind, stage in r["stages"].items()
        for cell, light in levels.items()
        for expected in (0 if kind == "off_closed" else light,)))
    first_row = cases["oak_north"]
    probe.check("rejoined_chunk_matches_first_delivery",
                first_row["rejoin_wire_matches"]
                and abs(first_row["stages"]["on_rejoin"]["region_mean"]["upper"]
                        - first_row["stages"]["on_closed"]["region_mean"]["upper"]) <= REJOIN_TOLERANCE
                and abs(first_row["stages"]["on_rejoin"]["region_mean"]["lower"]
                        - first_row["stages"]["on_closed"]["region_mean"]["lower"]) <= REJOIN_TOLERANCE)
    return shots
