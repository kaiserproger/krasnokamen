"""One Java camera, one rainstorm, and the same room with and without a roof.

The glass and the rain *above* it are intentionally visible at the top of each
frame. Only the opaque back wall and solid floor below the horizon are scored.
The wire witness is independent of the pictures: a block edit is not a fresh
chunk heightmap, and a wrong heightmap alone is not a visible particle.
"""
from __future__ import annotations

import json
import math
import os
from pathlib import Path
import struct

from .. import runtime
from .light_wire import LEVEL_CHUNK_WITH_LIGHT, MIN_Y, LightWireProxy, Reader
from .probe_steps import ProbeSteps
from .scene_shot_client import capture_java, wait_play
from .settlement_quickwins_console import ConsoleFixtures

PROVING_ASSERTION = "rain_excluded_below_glass"
CAMERA = (152.5, 116, -268.5)
XS, ZS = range(147, 158), range(-269, -258)
COLUMNS = tuple((x, z) for z in ZS for x in XS)
ROOF = 120
# At pitch +10, vertical FOV 70 and 1280x720 the horizon is y=269 and
# the wall/floor seam 10.5 blocks ahead is y=349. Exclude hand, HUD and reticle.
REGIONS = {"wall": (425, 292, 855, 333), "floor": (268, 412, 800, 576)}


def _room_biomes(sections):
    # Java LevelChunkSection.read: two short counts, then block and biome
    # containers. protocol_chunks.decode_chunk discards the biome container.
    # All eight BiomeManager quart neighbours of every interior sample at
    # eye and impact heights are in the same section, y=112..127.
    r = Reader(sections)
    for bottom in range(MIN_Y, CAMERA[1] + 1, 16):
        r.take(4)
        for volume, indirect in ((4096, 8), (64, 3)):
            wanted = bottom + 16 > CAMERA[1] and volume == 64
            bits = r.take(1)[0]
            if not bits:
                value = r.varint()
                if wanted:
                    return {value}
                continue
            count = r.varint() if bits <= indirect else 0
            per_word = 64 // bits
            length = ((volume + per_word - 1) // per_word) * 8
            if not wanted:
                for _ in range(count):
                    r.varint()
                r.take(length)
                continue
            palette = [r.varint() for _ in range(count)]
            words = r.take(length)
            values = {(struct.unpack_from(">Q", words, 8 * (i // per_word))[0]
                       >> (bits * (i % per_word))) & ((1 << bits) - 1) for i in range(64)}
            return {palette[v] for v in values} if palette else values


def _chunk(r):
    # 26.3 Heightmap.Types.MOTION_BLOCKING = 4. SimpleBitStorage has seven
    # non-straddling 9-bit entries per long (384+1 heights), x fastest.
    maps = {r.varint(): r.longs() for _ in range(r.varint())}
    words = maps.get(4)
    row = {"heightmap_ids": sorted(maps), "motion_blocking": None,
           "biome_ids": sorted(_room_biomes(r.byte_array()))}
    if words is not None and len(words) == 37:
        indices = (16 * (z % 16) + x % 16 for x, z in COLUMNS)
        row["motion_blocking"] = [MIN_Y + ((words[i // 7] >> (9 * (i % 7))) & 511) for i in indices]
    return row


def _content():
    return Path(os.environ.get("KRASNOKAMEN_SERVER_VANILLA_DATA_DIR", runtime.REPO_ROOT / "data/vanilla"))


def start_proxy(port, artifact):
    content = _content()
    if (os.environ.get("KRASNOKAMEN_JAVA_VERSION") != "26.3" or
            json.loads((content / "version.json").read_bytes())["id"] != "26.3"):
        raise ValueError("java-rain-roof requires Java and server content 26.3")
    packets = json.loads((content / "reports/packets.json").read_bytes())
    registry = packets["configuration"]["clientbound"]["minecraft:registry_data"]["protocol_id"]
    game_event = packets["play"]["clientbound"]["minecraft:game_event"]["protocol_id"]

    def observe(conn, phase, packet, payload):
        if phase == "configuration" and packet == registry:
            r = Reader(payload)
            if r.byte_array() == b"minecraft:worldgen/biome":
                names = []
                for _ in range(r.varint()):
                    names.append(r.byte_array().decode())
                    if r.take(1)[0]:
                        r.skip_nbt()
                conn.events.append({"biome_registry": names})
        elif phase == "play" and packet == LEVEL_CHUNK_WITH_LIGHT:
            r = Reader(memoryview(payload))
            if (r.int32(), r.int32()) == (XS.start // 16, ZS.start // 16):
                conn.events.append(_chunk(r))
        elif phase == "play" and packet == game_event and payload[0] in (1, 2, 7):
            event, value = struct.unpack(">Bf", payload)
            conn.events.append({"weather_event": event, "value": value})

    return LightWireProxy(port, artifact, observe, decode_light=False)


def _climate(conn):
    names = next(e["biome_registry"] for e in conn.events if "biome_registry" in e)
    chunk = next(e for e in reversed(conn.events) if "biome_ids" in e)
    return sorted(names[i] for i in chunk["biome_ids"])


def _rain(conn):
    event = next((e for e in reversed(conn.events) if "weather_event" in e), None)
    return event["value"] if event and event["weather_event"] == 7 else None


def _at_camera(s):
    return (s["dimension"] == "minecraft:overworld" and not s["screen"]["open"] and not s["overlay"]["open"]
            and math.dist([s["player"][k] for k in "xyz"], CAMERA) < .01)


def _ready(s):
    p = s["player"]
    return (_at_camera(s) and p["health"] > 0 and p["on_ground"] and not p["in_water"] and not p["crouching"]
            and abs(math.remainder(p["yaw"], 360)) < .01 and abs(p["pitch"] - 10) < .01)


def _material(x, y, z, roof):
    if y == 115:
        return "gray_concrete"
    if z in (-270, -258) and y == 119:
        return "sea_lantern"
    if z == -258 and y == 118:
        return "red_concrete"
    if x not in XS or z not in ZS:
        return "gray_concrete"
    return roof if y == ROOF else "air"


def _blocks(probe, label, roof, full):
    probe.call("minecraft_wait_for_block_state", {
        "x": 157, "y": ROOF, "z": -259, "block_id": "minecraft:" + roof,
        "timeout_seconds": probe.remaining(limit=15)})
    bottom = 115 if full else ROOF
    cells = probe.call("minecraft_scan_blocks", {
        "min_x": 146, "max_x": 158, "min_y": bottom, "max_y": ROOF, "min_z": -270, "max_z": -258,
    })["blocks"]
    by_pos = {(b["x"], b["y"], b["z"]): b for b in cells}
    for y in range(bottom, ROOF + 1):
        for z in range(-270, -257):
            for x in range(146, 159):
                b = by_pos[x, y, z]
                expected = _material(x, y, z, roof)
                if (b["block_id"] != "minecraft:" + expected or not b["fluid"]["empty"]
                        or b["collision_empty"] != (expected == "air")):
                    raise RuntimeError(f"{label}: expected dry {expected} at {(x, y, z)}, Java sees {b}")
    return len(cells)


def _pictures(probe, artifact, label, row):
    from PIL import Image, ImageChops

    previous = {}
    frames = row["frames"] = []
    # Vanilla WaterDropParticle lifetime <= 8 / .2 ticks. A new roof must
    # not be charged with splashes already spawned during the open control.
    for index, ticks in enumerate((42, 3, 5, 7)):
        probe.call("minecraft_wait_ticks", {"ticks": ticks})
        state = probe.observe()
        probe.check(f"{label}_pose_{index}", _ready(state))
        path = capture_java(probe, artifact, f"rain-{label}-{index}")
        frame = {"image": path, "game_time": state["time"]["game_time"]}
        frames.append(frame)
        with Image.open(path) as image:
            # The lit red stripe must be in view, not a loading screen, sky or black frame.
            r, g, b = image.crop((480, 208, 800, 235)).convert("RGB").split()
            frame["red_marker"] = sum(ImageChops.subtract(r, ImageChops.lighter(g, b)).histogram()[24:])
            probe.check(f"{label}_backdrop_{index}", frame["red_marker"] >= 3000)
            for name, box in REGIONS.items():
                r, g, b = image.crop(box).convert("RGB").split()
                # 26.3 textures/environment/rain and particle/splash_* are blue;
                # mere brightness changes from replacing an opaque roof don't count.
                mask = ImageChops.subtract(b, ImageChops.lighter(r, g)).point(lambda v: 255 if v >= 18 else 0)
                frame[name] = {"blue": mask.histogram()[255]}
                if name in previous:
                    frame[name]["changed"] = ImageChops.difference(mask, previous[name]).histogram()[255]
                previous[name] = mask
    row["dry"] = all(f[name]["blue"] == 0 for f in frames for name in REGIONS)
    row["wet"] = all(sum(f[name]["changed"] >= 50 for f in frames[1:]) >= 2 for name in REGIONS)
    return [frame["image"] for frame in frames]


def execute(probe: ProbeSteps, artifact: Path, steps: list[dict], client: str) -> list[str]:
    proxy = probe.client.scene_proxy
    actor = probe.observe()["player"]
    console = ConsoleFixtures(artifact, actor["name"])
    shots = []
    cases = probe.report["rain_roof"] = {}
    probe.report.update(java_version="26.3", camera=CAMERA, regions=REGIONS, console=[],
                        columns_xz=COLUMNS, actor_uuid=actor["entity_uuid"])

    def command(text):
        probe.report["fixture_commands"].append(text)
        reply = console.run(text, timeout=probe.remaining(limit=15))
        probe.report["console"].append({"command": text, "reply": reply})

    for step in steps:
        if "cmd" in step:
            command(step["cmd"])
        elif step == {"wait_play": True}:
            probe.wait(_at_camera, "rain_room_arrival", timeout_seconds=20)
            probe.call("minecraft_wait_for_loaded_block", {
                "x": 152, "y": 115, "z": -269, "timeout_seconds": probe.remaining(limit=20)})
        else:
            raise ValueError(f"unexpected rain fixture step {step}")

    climate = probe.report["biomes"] = {}
    for biome in proxy.query(_climate):
        if not biome.startswith("minecraft:") or "/" in biome:
            raise ValueError(f"unexpected biome in the vanilla room: {biome!r}")
        data = _content() / "data/minecraft/worldgen/biome" / (biome.removeprefix("minecraft:") + ".json")
        spec = json.loads(data.read_bytes())
        climate[biome] = {key: spec[key] for key in ("has_precipitation", "temperature")}
    # Well above the 0.15 snow line even after height adjustment at Y=121.
    probe.check("warm_wet_room", bool(climate) and all(b["has_precipitation"] and b["temperature"] >= .4
                                                       for b in climate.values()))

    def sample(label, roof, *, rejoin=False):
        row = cases[label] = {"roof": roof, "rejoin": rejoin}
        if rejoin:
            old = proxy.query(lambda conn: conn)
            probe.call("minecraft_disconnect")
            probe.wait(lambda s: not s["in_play"], label + "_left_play", outside_play=True, timeout_seconds=15)
            probe.call("minecraft_connect", {"server_addr": probe.client.scene_address})
            wait_play(probe)
            probe.check(label + "_new_connection", proxy.query(lambda conn: conn is not old))
            probe.wait(_at_camera, label + "_arrived", timeout_seconds=20)
        if rejoin or label == "clear":
            probe.call("minecraft_look", {"yaw_deg": 0, "pitch_deg": 10})
        state = probe.wait(_ready, label + "_grounded", timeout_seconds=25)
        probe.check(label + "_same_actor", state["player"]["entity_uuid"] == actor["entity_uuid"])
        if label != "clear":
            probe.wait(lambda _: proxy.query(_rain) == 1.0, label + "_full_rain", timeout_seconds=20)
        row["verified_blocks"] = _blocks(probe, label, roof, rejoin or label == "clear")
        if rejoin:
            probe.check(label + "_same_biomes", proxy.query(_climate) == sorted(climate))
            chunk = proxy.query(lambda conn: next(e for e in reversed(conn.events) if "motion_blocking" in e))
            expected = 116 if roof == "air" else ROOF + 1
            heights = chunk["motion_blocking"]
            row.update(chunk=chunk, expected_height=expected,
                       heights_match=heights is not None and all(y == expected for y in heights))
        shots.extend(_pictures(probe, artifact, label, row))
        row["rain_level"] = proxy.query(_rain)
        if label != "clear":
            probe.check(label + "_still_raining", row["rain_level"] == 1.0)

    sample("clear", "air")
    command("weather rain 12000t")
    sample("open", "air")
    for roof in ("glass", "stone"):
        command(f"fill 147 120 -269 157 120 -259 minecraft:{roof}")
        sample(roof, roof)
        sample(roof + "_rejoin", roof, rejoin=True)
        # Positive control on every connection, without restarting the storm.
        command("fill 147 120 -269 157 120 -259 minecraft:air")
        sample("open_after_" + roof, "air")
    sample("open_rejoin", "air", rejoin=True)
    if proxy.errors:
        raise RuntimeError(f"rain wire failed: {proxy.errors}")
    probe.check("clear_room_dry", cases["clear"]["dry"])
    probe.check("open_rain_visible", all(row["wet"] for name, row in cases.items() if name.startswith("open")))
    probe.check(PROVING_ASSERTION, cases["glass"]["dry"] and cases["glass_rejoin"]["dry"])
    probe.check("rain_excluded_below_stone", cases["stone"]["dry"] and cases["stone_rejoin"]["dry"])
    probe.check("rejoined_motion_blocking_matches_roofs", all(r["heights_match"] for r in cases.values() if r["rejoin"]))
    return shots
