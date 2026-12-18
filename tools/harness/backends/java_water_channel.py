"""Water at a sandy bank and a single-fed trench: stock Java 26.3 vs Solaris."""
from __future__ import annotations

from contextlib import ExitStack, closing
import hashlib
import json
import math
import os
from pathlib import Path
import re
from statistics import median
import struct

from PIL import Image

from .. import wire
from ..java_clients import client_group
from ..profiles import ProfileContext, _server_binary
from ..protocol_chunks import block_state, decode_chunk
from ..protocol_input_verbs import START_DIG
from ..quirk_parity.player import VanillaMatrixServer
from ..quirk_parity.vanilla import resolve_jar, resolve_java
from .gameplay import require_tools
from .java_airborne_fall_rise import _identity
from .java_efficiency import _game_time
from .java_p5 import acquire_window
from .java_player_pair import vanilla_content
from .light_wire import LightWireProxy, Reader
from .native_craft_drag import Pointer
from .probe_steps import ProbeSteps
from .protocol_lifecycle import ProtocolServer, reserve_matrix_port
from .scene_shot_client import capture_java, check_java_render_distance, java_options, resize_window, wait_play
from .village_autonomy_qa import _snbt_fields

SCENARIO = "java-water-channel"
BUCKET_ASSERTION = "java_water_one_bucket_scoop_and_source_refill_match_stock"
FLOW_ASSERTION = "java_water_fed_trench_and_blockage_match_stock_by_tick_and_cell"
WIRE_ASSERTION = "java_water_live_block_updates_and_rejoin_match_authority"
SURFACE_ASSERTION = "java_water_settled_shoreline_surface_matches_stock"
PLAYER = "JMatrix00"
SIZE = (960, 540)
FOV = 70
AIR, WATER, SAND, STONE = ("minecraft:" + x for x in ("air", "water", "sand", "sandstone"))
SOURCE = WATER + "[level=0]"
BUCKET, FILLED, SHOVEL = ("minecraft:" + x for x in ("bucket", "water_bucket", "diamond_shovel"))
SCOOP = (170, 144, 167)
INLET, SEAM_WEST, DAM, END = ((x, 144, 169) for x in (173, 175, 176, 195))
FLOOR_HIT = (176, 143, 169)
SHORE = (170.5, 145, 166.5, 0, 59)
OPEN = (173.5, 145, 168.5, 0, 64)
CLOSE = (176.5, 145, 168.5, 0, 69)
OVERVIEW = (170.5, 148, 165.5, -64, 23)
POOL = tuple((x, 144, z) for x in range(167, 173) for z in range(167, 172))
TRENCH = tuple((x, 144, 169) for x in range(172, END[0] + 1))  # includes the retained feeding source
FLOOR = tuple((x, 143, 169) for x in range(167, END[0] + 1))
SUPPORT = FLOOR + ((170, 143, 167), (170, 144, 166), (196, 144, 169)) + tuple(
    (x, 144, z) for z in (168, 170) for x in range(173, END[0] + 1))
SHORE_TICKS = (1, 4, 5, 6, 10, 20, 40, 64)
FLOW_TICKS = (1, 4, 5, 10, 20, 35, 50, 70, 100)
TOOLS = {"minecraft_connect", "minecraft_disconnect", "minecraft_observe", "minecraft_wait_for_play",
         "minecraft_wait_for_state_change", "minecraft_wait_for_loaded_block", "minecraft_scan_blocks",
         "minecraft_wait_ticks", "minecraft_set_hotbar_slot", "minecraft_screenshot"}


def _at(pos):
    return dict(zip("xyz", pos))


def _coord(pos):
    return " ".join(map(str, pos))


def _chunk(pos):
    return pos[0] // 16, pos[2] // 16


def _require(ok, message):
    if not ok:
        raise RuntimeError(f"{SCENARIO} evidence: {message}")


def _block_name(block, properties):
    return block + ("[" + ",".join(f"{k}={properties[k]}" for k in sorted(properties)) + "]"
                    if properties else "")


def _level(name):
    return int(name[len(WATER) + 7:-1]) if name.startswith(WATER + "[level=") else None


def _client_matches(row, server):
    if row["state"] != server:
        return False
    fluid = row["fluid"]
    level = _level(server)
    if level is None:
        return fluid["empty"] is True
    # Wet cells in this fixture are unwaterlogged water; block level and fluid
    # amount are distinct (Water#Block_states and Water#Fluid_states).
    return (fluid["fluid_id"] in (WATER, "minecraft:flowing_water") and fluid["empty"] is False
            and fluid["source"] is (level == 0) and fluid["amount"] == (8 - level if level < 8 else 8))


class WaterWire:
    """Play tap before forwarding; connection-local chunk baseline + block deltas."""

    dimension_type = "overworld"

    def __init__(self, content, positions):
        reports = content / "reports"
        play = json.loads((reports / "packets.json").read_bytes())["play"]
        blocks = json.loads((reports / "blocks.json").read_bytes())
        self.names = {s["id"]: _block_name(name, s.get("properties", {}))
                      for name, data in blocks.items() for s in data["states"]}
        names = {"clientbound": ("login", "level_chunk_with_light", "forget_level_chunk", "block_update",
                                  "section_blocks_update", "block_changed_ack", "set_time"),
                 "serverbound": ("use_item", "use_item_on", "player_action", "client_tick_end")}
        self.ids = {d: {play[d]["minecraft:" + name]["protocol_id"]: name for name in group}
                    for d, group in names.items()}
        self.min_y = json.loads((content / f"data/minecraft/dimension_type/{self.dimension_type}.json").read_bytes())["min_y"]
        self.by_chunk = {}
        self.packed = {}
        for pos in dict.fromkeys(positions):
            self.by_chunk.setdefault(_chunk(pos), []).append(pos)
            self.packed[wire.pack_block_position(pos)] = pos
        self.cells = set(self.packed.values())
        self.events, self.sessions = [], {}

    def observe(self, direction):
        def packet(conn, phase, ident, raw):
            if phase != "play" or (kind := self.ids[direction].get(ident)) is None:
                return
            if kind == "login":
                _require(conn not in self.sessions, "duplicate Play Login")
                self.sessions[conn] = dict(conn=len(self.sessions), ticks=0, time=None, loaded=set(), states={})
            if conn not in self.sessions:
                return
            session = self.sessions[conn]
            if kind == "client_tick_end":
                session["ticks"] += 1
                return
            if kind == "set_time":
                session["time"] = struct.unpack_from(">q", raw)[0]
            fields = self._fields(kind, raw, session)
            if fields is not None:
                self.events.append(dict(index=len(self.events), conn=session["conn"], packet=kind,
                    client_tick=session["ticks"], last_received_set_time=session["time"], **fields))
        return packet

    def _fields(self, kind, raw, session):
        r = Reader(raw)
        if kind == "level_chunk_with_light":
            chunk = (r.int32(), r.int32())
            if chunk not in self.by_chunk:
                return None
            _, sections = decode_chunk(raw)
            states = {_coord(p): self.names[block_state(sections, p, self.min_y)] for p in self.by_chunk[chunk]}
            session["loaded"].add(chunk)
            session["states"].update(states)
            return {"chunk": chunk, "cells": states}
        if kind == "forget_level_chunk":
            chunk = struct.unpack(">ii", raw)[::-1]  # packed ChunkPos, X in the low word
            if chunk not in self.by_chunk:
                return None
            session["loaded"].discard(chunk)
            for p in self.by_chunk[chunk]:
                session["states"].pop(_coord(p), None)
            return {"chunk": chunk}
        if kind in ("section_blocks_update", "block_update"):
            if kind == "section_blocks_update":
                updates = {p: value for p, value in wire.decode_section_blocks(raw).items() if p in self.cells}
            else:
                p = self.packed.get(r.take(8))
                updates = {} if p is None else {p: r.varint()}
            if not updates:
                return None
            cells = {_coord(p): self.names[value] for p, value in updates.items()}
            applied = {_coord(p): cells[_coord(p)] for p in updates if _chunk(p) in session["loaded"]}
            session["states"].update(applied)
            return {"cells": cells, "applied": applied}
        if kind == "use_item":
            hand, sequence = r.varint(), r.varint()
            yaw, pitch = struct.unpack(">ff", r.take(8))
            return dict(hand=hand, sequence=sequence, yaw=yaw, pitch=pitch)
        if kind == "use_item_on":
            hand, pos, face = r.varint(), r.take(8), r.varint()
            r.take(14)  # relative hit x/y/z and inside/world-border flags
            return dict(hand=hand, hit=pos.hex(), face=face, sequence=r.varint())
        if kind == "player_action":
            action, hit, face = r.varint(), r.take(8).hex(), r.take(1)[0]
            return dict(action=action, hit=hit, face=face, sequence=r.varint())
        if kind == "block_changed_ack":
            return dict(sequence=r.varint())
        return {} if kind == "login" else None


def _changes_published(previous, now, events):
    # A fresh full chunk is not a live delta. A prediction, a packet for an
    # adjacent cell, or an update sent before that chunk arrived cannot qualify.
    changed = {p: state for p, state in now["server"].items() if previous["server"][p] != state}
    updates = {}
    for row in events:
        if row["conn"] == now["conn"] and previous["mark"] <= row["index"] < now["mark"]:
            updates.update(row.get("applied", {}))
    return {p: state for p, state in changed.items() if updates.get(p) != state}


def _rejoin_missing(previous, now, events, chunk_cells):
    if previous["conn"] == now["conn"]:
        return list(now["server"])
    first = {}
    for row in events:
        if row["conn"] == now["conn"] and row["index"] < now["mark"] and row["packet"] == "level_chunk_with_light":
            first.setdefault(row["chunk"], row["cells"])
    return [key for chunk, keys in chunk_cells.items() for key in keys if key in now["server"]
            and first.get(chunk, {}).get(key) != now["server"][key]]


def _one_action(events, start, stop, conn, action, target=None, solid_hit=None):
    rows = [r for r in events if start <= r["index"] < stop and r["conn"] == conn]
    use = [r for r in rows if r["packet"] in ("use_item", "use_item_on")]
    if action == "scoop":
        # Vanilla may first try the solid floor, then fall through to the
        # main-hand fluid ray. Neither a block hit nor ACK proves a pickup.
        kinds = [r["packet"] for r in use]
        if kinds not in (["use_item"], ["use_item_on", "use_item"]) or any(r["hand"] != 0 for r in use):
            return False
        if len(use) == 2 and (use[0]["hit"] != solid_hit or use[0]["face"] != 1):
            return False
        yaw, pitch = use[-1]["yaw"], use[-1]["pitch"]
        if abs(math.remainder(yaw - SHORE[3], 360)) > .1 or abs(pitch - SHORE[4]) > .1:
            return False
        decisive = use[-1]
    elif action == "close":
        if len(use) != 1 or use[0]["packet"] != "use_item_on" or use[0]["hand"] != 0:
            return False
        decisive = use[0]
        if decisive["hit"] != wire.pack_block_position(target).hex() or decisive["face"] != 1:
            return False
    else:  # physical instant mining of the sand at the intake
        dig = [r for r in rows if r["packet"] == "player_action" and r["action"] == START_DIG]
        if use or len(dig) != 1:
            return False
        decisive = dig[0]
        if decisive["hit"] != wire.pack_block_position(target).hex() or decisive["face"] != 1:
            return False
    return any(r["packet"] == "block_changed_ack" and r["index"] > decisive["index"]
               and r["sequence"] >= decisive["sequence"] for r in rows)


def _pose(state, pose, *, spectator=False):
    p = state.get("player") or {}
    return (state.get("dimension") == "minecraft:overworld" and p.get("game_mode") == (
                "spectator" if spectator else "survival")
            and math.dist(pose[:3], [p[k] for k in "xyz"]) < .025
            and abs(math.remainder(p["yaw"] - pose[3], 360)) < .1 and abs(p["pitch"] - pose[4]) < .1
            and (spectator or (p["on_ground"] and not p["in_water"] and not p["under_water"] and not p["crouching"]))
            and not state["screen"]["open"] and not state["overlay"]["open"])


def _shore_profile(path):
    """Fixed-world wet, control, and seam bands; no full-frame/hash comparison."""
    with Image.open(path) as image:
        frame = image.convert("RGB")
    width, height = frame.size
    focal = height / (2 * math.tan(math.radians(FOV / 2)))
    sin, cos = math.sin(math.radians(SHORE[4])), math.cos(math.radians(SHORE[4]))
    # Standing eye and exposed source height (Minecraft Wiki Water#Height).
    dy = SCOOP[1] + 8/9 - (SHORE[1] + 1.62)

    def band(xs):
        samples = []
        for x in xs:
            for z in (167.28, 167.34, 167.40):
                dz = z - SHORE[2]
                depth = dz * cos - dy * sin
                u = round(width / 2 - (x - SHORE[0]) * focal / depth)
                v = round(height / 2 - (dy * cos + dz * sin) * focal / depth)
                # No crosshair, hotbar or held item. Bands are placed in the
                # same 3D cells before, with the hole, and after source repair.
                _require(0 < u < width-1 and 0 < v < height-1 and
                         (abs(u - width/2) > 16 or abs(v - height/2) > 16), "shoreline ROI outside clear view")
                for i in range(u-1, u+2):
                    for j in range(v-1, v+2):
                        red, _, blue = frame.getpixel((i, j))
                        samples.append(blue - red)
        return median(samples)

    control = band((169.68, 169.77, 171.23, 171.32))
    return {"hole": band((170.22, 170.38, 170.62, 170.78)) - control,
            "west_edge": band((170.045, 170.08)) - band((169.92, 169.955)),
            "east_edge": band((170.92, 170.955)) - band((171.045, 171.08))}


def _surface(stock, candidate):
    dry = stock["bucket-before"]["hole"] - stock["bucket-after"]["hole"]
    tolerance = max(8, dry * .4)  # sRGB measurement budget, not a protocol constant
    stable = ("bucket-settled", "bucket-rejoin")
    deviations = {arm: {phase: {band: frames[phase][band] - frames["bucket-before"][band]
                                 for band in frames[phase]} for phase in stable}
                  for arm, frames in (("stock", stock), ("solaris", candidate))}
    observable = dry >= 16 and all(abs(v) <= tolerance for phase in stable for v in deviations["stock"][phase].values())
    excess = {phase: {band: abs(value - deviations["stock"][phase][band])
                      for band, value in deviations["solaris"][phase].items()} for phase in stable}
    return {"dry_signal": dry, "tolerance": tolerance, "deviations": deviations, "excess": excess,
            "observable": observable,
            "matches": all(v <= tolerance for phase in stable for v in excess[phase].values())}


class Arena:
    wire_type = WaterWire
    required_tools = TOOLS
    play_sessions = 3
    needs_pointer = True
    hide_chat = True
    dimension_context = ""
    known_blocks = (AIR, SOURCE, STONE, SAND, *(f"{WATER}[level={n}]" for n in range(1, 16)))

    def __init__(self, probe, server, pointer, proxy, trace, report):
        self.p, self.server, self.pointer, self.proxy, self.trace = probe, server, pointer, proxy, trace
        self.report = report
        report.update(samples={}, actions={}, shore_pixels={}, console=[], screenshots=[])
        self.samples = report["samples"]

    def command(self, text, *, fixture=False):
        self.p.remaining()
        if fixture:
            self.p.report["fixture_commands"].append(text)
        reply = self.server.command(text)
        self.report["console"].append([text, reply])
        _require(not any(error in reply for error in ("Position is not loaded", "That position is not loaded",
            "Incorrect argument", "Unknown or incomplete command", "Outside of the world")), f"{text}: {reply}")
        return reply

    def clock(self, expected=None):
        query = "time query gametime"
        if self.dimension_context:
            query = f"execute {self.dimension_context}run {query}"
        value = _game_time(self.command(query))
        _require(value is not None and (expected is None or value == expected),
                 f"authoritative game clock expected {expected}, got {value}")
        return value

    def step(self, before, count):
        self.command(f"tick step {count}")
        # Allow the requested simulation steps and the asynchronous Java
        # receive/render queue, then independently prove the exact game time.
        self.p.call("minecraft_wait_ticks", {"ticks": count + 6})
        return self.clock(before + count)

    load_probes = (SCOOP, DAM, END)

    def loaded(self):
        for pos in self.load_probes:
            self.p.call("minecraft_wait_for_loaded_block", _at(pos) | {"timeout_seconds": self.p.remaining(limit=15)})

    def ready(self, label, pose, *, spectator=False, hand=None, hit=None):
        def matches(state):
            if not _pose(state, pose, spectator=spectator):
                return False
            if hand is not None:
                slot, item, count = hand
                if (state["player"]["selected_hotbar_slot"] != slot or
                        _stack(state["selected_item"]) != (item, count)):
                    return False
            return hit is None or _hit(state["target"], hit)
        return self.p.wait(matches, label, timeout_seconds=12, record=False)

    def move(self, label, pose, **kwargs):
        self.command(f"tp {PLAYER} {_coord(pose)}", fixture=True)
        return self.ready(label, pose, **kwargs)

    def setup(self, scenario, pose=SHORE, slot=0):
        self.command(f"gamemode spectator {PLAYER}", fixture=True)
        self.move("fixture_resident", pose, spectator=True)
        self.loaded()
        for row in scenario["steps"]:
            self.command(row["cmd"], fixture=True)
        self.report["water_source_conversion"] = self.command("gamerule minecraft:water_source_conversion")
        self.command("tick freeze")
        self.step(self.clock(), 12)
        self.command(f"gamemode survival {PLAYER}", fixture=True)
        self.p.call("minecraft_set_hotbar_slot", {"slot": slot})
        self.ready("survival_at_fixture", pose)

    def scan(self, positions):
        bounds = {f"{edge}_{axis}": choose(p[i] for p in positions)
                  for edge, choose in (("min", min), ("max", max)) for i, axis in enumerate("xyz")}
        blocks = self.p.call("minecraft_scan_blocks", bounds)["blocks"]
        wanted = set(positions)
        result = {_coord(pos): {"state": _block_name(b["block_id"], b["properties"]), "fluid": b["fluid"]}
                  for b in blocks if (pos := (b["x"], b["y"], b["z"])) in wanted}
        _require(len(result) == len(wanted), f"Java scan did not return every loaded cell: {bounds}")
        return result

    def authority(self, proposals, clock):
        """Read each exact state with ordinary (read-only) /execute predicates.

        Wire/Java are *hints* to batch the common case, never ground truth.
        Split a disagreeing group and probe legal fixture states at bad cells,
        so a missing publication cannot be reported as a simulation defect.
        """
        found = {}

        def confirm(rows):
            predicates = " ".join(f"if block {cell} {state}" for cell, state in rows)
            reply = self.command(f"execute {self.dimension_context}{predicates} run time query gametime")
            observed = _game_time(reply)
            _require(observed in (None, clock), f"clock changed during block probe: {observed}, want {clock}")
            return observed is not None

        def locate(rows):
            if confirm(rows):
                found.update(rows)
            elif len(rows) > 1:
                split = len(rows) // 2
                locate(rows[:split])
                locate(rows[split:])
                _require(any(found[cell] != guess for cell, guess in rows), "grouped block predicates unsupported")
            else:
                (cell, guess), = rows
                for state in self.known_blocks:
                    if state != guess and confirm(((cell, state),)):
                        found[cell] = state
                        return
                raise RuntimeError(f"{SCENARIO} cannot identify server cell {cell} at tick {clock}")

        for rows in proposals:
            if rows:
                locate(rows)
        return found

    def snapshot(self, label, positions, clock, *, age=None, picture=None, shore=False):
        self.clock(clock)
        java = self.scan(positions)
        with self.proxy.lock:
            session = next(reversed(self.trace.sessions.values()))
            conn, mark = session["conn"], len(self.trace.events)
            observed = {k: session["states"].get(k) for k in java}
        groups = {}
        for pos in positions:
            key = _coord(pos)
            groups.setdefault(_chunk(pos), []).append((key, observed[key] or java[key]["state"]))
        server = self.authority(groups.values(), clock)
        sample = self.samples[label] = dict(conn=conn, mark=mark, tick=clock, age=age, server=server,
                                            wire=observed, java=java)
        if picture is not None:
            state = self.p.observe()
            _require(_pose(state, picture), f"{label}: changed/obscured screenshot camera")
            frame = capture_java(self.p, self.p.artifact_dir, label)
            sample["frame"] = frame
            self.report["screenshots"].append(frame)
            if shore:
                self.report["shore_pixels"][label] = _shore_profile(frame)
        self.clock(clock)
        return sample

    def item(self, slot):
        java = self.p.observe()
        raw_slot = self.command(f"data get entity {PLAYER} SelectedItemSlot")
        raw_stack = self.command(f"data get entity {PLAYER} Inventory[{{Slot:{slot}b}}]")
        selected = re.search(r"entity data:\s*(\d+)\s*$", raw_slot, re.M)
        match = re.search(r"entity data:\s*(\{[^\r\n]+\})", raw_stack)
        _require(selected is not None, f"cannot read authoritative hotbar slot: {raw_slot!r}")
        stack = _snbt_fields(match[1]) if match else {}
        return {"slot": [int(selected[1]), java["player"]["selected_hotbar_slot"]],
                "server": [json.loads(stack["id"]), int(stack["count"])] if match else None,
                "java": list(_stack(java["selected_item"]))}

    def click(self, action, slot, button):
        with self.proxy.lock:
            conn = len(self.trace.sessions) - 1
            start = len(self.trace.events)
        row = self.report["actions"][action] = dict(conn=conn, from_index=start, before=self.item(slot))
        self.pointer.button(True, button)
        self.pointer.button(False, button)
        self.p.call("minecraft_wait_ticks", {"ticks": 6})
        row["after"] = self.item(slot)
        return row

    def end_action(self, row):
        with self.proxy.lock:
            row["to_index"] = len(self.trace.events)

    def timeline(self, prefix, origin, ticks, positions):
        last = origin
        for age in ticks:
            last = self.step(last, origin + age - last)
            self.snapshot(f"{prefix}-{age}", positions, last, age=age)
        return last

    def rejoin(self, label, pose, positions, clock, *, shore=False):
        before = self.p.observe()["player"]["entity_uuid"]
        self.p.call("minecraft_disconnect")
        self.p.wait(lambda s: not s["in_play"], label + "_disconnected", outside_play=True,
                    timeout_seconds=12, record=False)
        self.p.call("minecraft_connect", {"server_addr": self.proxy.address})
        wait_play(self.p)
        self.loaded()
        after = self.ready(label + "_same_view", pose)["player"]["entity_uuid"]
        _require(before == after, f"{label}: Java joined with a different identity")
        return self.snapshot(label, positions, clock, picture=pose, shore=shore)

    def run(self, scenario):
        self.setup(scenario)
        self.ready("shore_action_ready", SHORE, hand=(0, BUCKET, 1), hit=(170, 143, 168))
        clock = self.clock()
        ground = self.snapshot("fixture-support", SUPPORT, clock)["server"]
        _require(ground == {_coord(p): SAND if p in FLOOR or p in ((170, 143, 167), (170, 144, 166)) else STONE
                            for p in SUPPORT}, "fixture is not the flat solid trench, bank and terminal wall")
        self.snapshot("bucket-before", POOL, clock, picture=SHORE, shore=True)
        start = self.click("scoop", 0, 3)
        self.snapshot("bucket-after", POOL, clock, age=0, picture=SHORE, shore=True)
        clock = self.timeline("bucket", clock, SHORE_TICKS, POOL)
        self.snapshot("bucket-settled", POOL, clock, picture=SHORE, shore=True)
        self.report["bucket_items"] = {"settled": self.item(0)}
        self.end_action(start)
        self.rejoin("bucket-rejoin", SHORE, POOL, clock, shore=True)
        self.report["bucket_items"]["rejoin"] = self.item(0)
        self.move("closed_trench_view", OVERVIEW)
        self.snapshot("feed-before", TRENCH, clock, picture=OVERVIEW)
        self.p.call("minecraft_set_hotbar_slot", {"slot": 1})
        self.move("intake_sand_target", OPEN, hand=(1, SHOVEL, 1), hit=INLET)
        start = self.click("open", 1, 1)
        self.snapshot("feed-0", TRENCH, clock, age=0)
        clock = self.timeline("feed", clock, FLOW_TICKS, TRENCH)
        self.end_action(start)
        self.move("fed_trench_view", OVERVIEW)
        self.snapshot("feed-settled", TRENCH, clock, picture=OVERVIEW)
        self.p.call("minecraft_set_hotbar_slot", {"slot": 2})
        self.move("occlusion_floor_target", CLOSE, hand=(2, STONE, 2), hit=FLOOR_HIT)
        start = self.click("close", 2, 3)
        self.snapshot("blocked-0", TRENCH, clock, age=0)
        clock = self.timeline("blocked", clock, FLOW_TICKS, TRENCH)
        self.end_action(start)
        self.move("blocked_trench_view", OVERVIEW)
        self.snapshot("blocked-settled", TRENCH, clock, picture=OVERVIEW)
        self.rejoin("blocked-rejoin", OVERVIEW, TRENCH, clock)


def _hit(row, pos):
    return (row.get("type") == "block" and row.get("face") == "up"
            and all(row.get(k) == v for k, v in _at(pos).items()))


def _stack(row):
    return row["item_id"], row["count"]


def _held(row, slot, item, count):
    return row["slot"] == [slot, slot] and row["server"] == row["java"] == [item, count]


def _action_ok(actions, events, action, slot, before, after, **target):
    row = actions[action]
    return (_held(row["before"], slot, *before) and _held(row["after"], slot, *after)
            and _one_action(events, row["from_index"], row["to_index"], row["conn"], action, **target))


def _series_diff(stock, candidate, labels):
    result = {}
    for label in labels:
        a, b = stock["samples"][label], candidate["samples"][label]
        vanilla, solaris = a["server"], b["server"]
        _require(a["age"] == b["age"] and vanilla.keys() == solaris.keys(), f"incomparable sample {label}")
        diff = {pos: [state, solaris[pos]] for pos, state in vanilla.items() if state != solaris[pos]}
        if diff:
            result[label] = diff
    return result


def _transport(arm, positions, live, rejoin):
    samples, events = arm["samples"], arm["events"]
    chunks = {}
    for pos in positions:
        chunks.setdefault(_chunk(pos), set()).add(_coord(pos))
    errors = {}
    for label, row in samples.items():
        mismatch = [pos for pos, state in row["server"].items()
                    if row["wire"][pos] != state or not _client_matches(row["java"][pos], state)]
        if mismatch:
            errors[label] = mismatch
    for labels in live:
        for before, after in zip(labels, labels[1:]):
            if missing := _changes_published(samples[before], samples[after], events):
                errors[after + "_missing_delta"] = missing
    for before, after in rejoin:
        if missing := _rejoin_missing(samples[before], samples[after], events, chunks):
            errors[after + "_stale_chunk"] = missing
    return errors


def _stock_control(stock):
    sample = {k: row["server"] for k, row in stock["samples"].items()}
    p, inlet, west, dam, end = map(_coord, (SCOOP, INLET, SEAM_WEST, DAM, END))
    feed, blocked = sample["feed-settled"], sample["blocked-settled"]
    first = sample["feed-before"]
    _require(all(state == SOURCE for state in sample["bucket-before"].values()) and sample["bucket-after"][p] == AIR
             and sample["bucket-before"] == sample["bucket-40"] == sample["bucket-settled"] == sample["bucket-rejoin"],
             "stock did not witness a source hole followed by ordinary regeneration and retained refill")
    _require(first[_coord(TRENCH[0])] == SOURCE and first[inlet] == SAND and
             all(first[_coord(pos)] == AIR for pos in TRENCH[2:]), "stock was not a sealed, dry, single-fed trench")
    _require(sample["feed-0"][inlet] == AIR and all(_level(feed[cell]) is not None for cell in (west, dam)) and
             feed == sample["feed-70"] and blocked == sample["blocked-70"] == sample["blocked-rejoin"] and
             sample["blocked-0"][dam] == STONE and _level(blocked[west]) is not None and
             any(_level(feed[_coord(pos)]) is not None and blocked[_coord(pos)] == AIR for pos in TRENCH if pos[0] > DAM[0]),
             "stock did not reach both sides of the seam, stabilize, and drain downstream after obstruction")
    return {"wet_cells": {key: [pos for pos, state in sample[key].items() if _level(state) is not None]
                          for key in ("feed-settled", "blocked-settled")}, "terminal": {"open": feed[end], "closed": blocked[end]}}


def _compare(stock, candidate):
    bucket_labels = ("bucket-before", "bucket-after", *(f"bucket-{t}" for t in SHORE_TICKS),
                     "bucket-settled", "bucket-rejoin")
    flow_labels = ("feed-before", *(f"feed-{t}" for t in (0, *FLOW_TICKS)), "feed-settled",
                   *(f"blocked-{t}" for t in (0, *FLOW_TICKS)), "blocked-settled", "blocked-rejoin")
    actions = {name: {"scoop": _action_ok(arm["actions"], arm["events"], "scoop", 0, (BUCKET, 1), (FILLED, 1),
                                          solid_hit=wire.pack_block_position((170, 143, 168)).hex()),
                      "bucket_retained": all(_held(item, 0, FILLED, 1) for item in arm["bucket_items"].values()),
                      "open": _action_ok(arm["actions"], arm["events"], "open", 1, (SHOVEL, 1), (SHOVEL, 1), target=INLET),
                      "close": _action_ok(arm["actions"], arm["events"], "close", 2, (STONE, 2), (STONE, 1), target=FLOOR_HIT)}
               for name, arm in (("stock", stock), ("solaris", candidate))}
    stock_control = _stock_control(stock)
    transport_args = (POOL + TRENCH, (bucket_labels[:-1], flow_labels[:-1]),
                      (("bucket-settled", "bucket-rejoin"), ("blocked-settled", "blocked-rejoin")))
    stock_wire = _transport(stock, *transport_args)
    _require(all(actions["stock"].values()) and not stock_wire,
             f"stock input/publication control failed: {actions['stock']}; {stock_wire}")
    shore, flow = _series_diff(stock, candidate, bucket_labels), _series_diff(stock, candidate, flow_labels)
    transport = _transport(candidate, *transport_args)
    visual = _surface(stock["shore_pixels"], candidate["shore_pixels"])
    checks = {BUCKET_ASSERTION: actions["solaris"]["scoop"] and actions["solaris"]["bucket_retained"] and not shore,
              FLOW_ASSERTION: actions["solaris"]["open"] and actions["solaris"]["close"] and not flow,
              WIRE_ASSERTION: not transport,
              SURFACE_ASSERTION: visual["matches"] if visual["observable"] else None}
    return {"stock_control": stock_control, "physical_actions": actions, "server_shore_diffs": shore,
            "server_trench_diffs": flow, "wire_or_client_diffs": transport, "shoreline_pixels": visual,
            "first_divergent_layer": ("authoritative state or item action" if not checks[BUCKET_ASSERTION] or not checks[FLOW_ASSERTION]
                else "publication or Java block/fluid view" if transport else "unresolved stock image control"
                if not visual["observable"] else "rendered shoreline" if not visual["matches"] else None),
            "checks": checks}


def _arm(ctx, gate, root, scenario, content, server, stock, arena, positions):
    name = "stock" if stock else "solaris"
    report = gate.report["arms"][name] = {}
    trace = arena.wire_type(content, positions)
    java = root / "java"
    game = java / "client-00/game"
    game.mkdir(parents=True)
    options = game / "options.txt"
    view = scenario["server_view_distance"]
    options.write_text(java_options(view, FOV, gui_scale=2, screen_size=SIZE, hide_chat=arena.hide_chat) +
                       "bobView:false\nfovEffectScale:0.0\n")
    ctx.logs.extend(map(str, (server.log_path, java / "weston.log", java / "client-00/client.log")))
    try:
        with ExitStack() as stack:
            stack.enter_context(server)
            if not stock:
                server.start(timeout=gate.remaining(limit=75))
                stack.callback(server.stop)
            proxy = LightWireProxy(server.port, root, trace.observe("clientbound"), trace.observe("serverbound"),
                                   decode_light=False)
            stack.callback(proxy.close)
            client, = stack.enter_context(client_group(java, 1, proxy.address, client_profile="vanilla",
                                                       timeout_seconds=gate.remaining(limit=85)))
            scene = gate.report["id"]
            require_tools(client.list_tools(), arena.required_tools, scene)
            client.scene_window_size = SIZE
            probe = stack.enter_context(ProbeSteps(client, root / "probe", gate.remaining(limit=None), scene + "-" + name))
            report["probe"] = probe.report
            pointer = None
            if arena.needs_pointer:
                display = json.loads((java / "group.json").read_text())["display"]
                owned = acquire_window(display, gate.remaining(limit=10))
                resize_window(owned, SIZE)
                pointer = stack.enter_context(closing(Pointer(owned)))
            arena(probe, server, pointer, proxy, trace, report).run(scenario)
        _require(not proxy.errors and len(trace.sessions) == arena.play_sessions,
                 f"{scene}/{name}: expected {arena.play_sessions} clean Play streams, "
                 f"got {len(trace.sessions)}: {proxy.errors}")
        check_java_render_distance(options, view)
    finally:
        report["events"] = trace.events
        gate.report["screenshots"].extend(report.get("screenshots", ()))
    return report


def run(ctx: ProfileContext, scenario: dict) -> dict:
    return run_pair(ctx, scenario, SCENARIO, Arena, POOL + TRENCH + SUPPORT, _compare, {
        "mechanism": "One Survival empty-bucket scoop; one mined intake; one placed solid obstruction. No water writes after fixture construction.",
        "climate": "A glass roof 95 blocks above both courses excludes surface freezing even in clear weather. The stock world is flat plains; Core uses the seed's biomes.",
        "surface": "Matched vanilla Java frames and local chroma/seam bands with stock dry-hole control; no shader or whole-frame parity claim.",
    })


def run_pair(ctx, scenario, scene, arena, positions, compare, scope):
    if (ctx.client != "java" or not ctx.windowed or ctx.platform is not None or ctx.plugins_dir is not None
            or ctx.extra_args or not os.environ.get("KRASNOKAMEN_SERVER_BINARY")
            or os.environ.get("KRASNOKAMEN_JAVA_VERSION") != "26.3"):
        raise ValueError(f"{scene} requires pinned Core, Java 26.3, --client java --windowed, no Loader or plugins")
    binary, content = _server_binary(ctx), vanilla_content()
    if json.loads((content / "version.json").read_bytes())["id"] != "26.3":
        raise ValueError(f"{scene} requires 26.3 reports and assets")
    jar = resolve_jar("26.3", os.environ.get("KRASNOKAMEN_ORACLE_JAR")).resolve()
    java = str(Path(resolve_java()).resolve())
    inputs = _identity(binary, content)
    for label, path in (("stock_server", jar), ("block_states", content / "reports/blocks.json")):
        with path.open("rb") as stream:
            inputs[label] = {"path": str(path), "sha256": hashlib.file_digest(stream, "sha256").hexdigest()}
    root = ctx.artifact_dir / scene
    seed, view = scenario["seed"], scenario["server_view_distance"]
    ctx.client_evidence.update(probe_scope=scene, headless=False, java_version="26.3", seed=seed,
                               java_client_profile="vanilla", inputs=inputs, server_binary_path=str(binary),
                               server_binary_sha256=inputs["server"]["sha256"],
                               world_dir=str(root / "solaris/server/world"))
    gate = ProbeSteps(None, root, ctx.timeout_seconds if ctx.timeout_seconds is not None else 420, scene)
    gate.report.update(arms={}, screenshots=[], inputs=inputs, scope={
        "authority": "Frozen server game time and read-only exact block predicates; step uses ordinary fluid ticks.",
        "wire": "Ordered exact-cell deltas and fresh chunk palettes; client_tick and last SetTime are annotations, not authority.",
        "facts": ["https://minecraft.wiki/w/Water#Spreading", "https://minecraft.wiki/w/Water#Height",
                  "https://minecraft.wiki/w/Water#Source_blocks", "https://minecraft.wiki/w/Commands/tick"],
        **scope,
    })
    try:
        with gate:
            stock_root = root / "stock"
            stock = VanillaMatrixServer(stock_root / "server", seed=seed, jar=jar, java=java, use_mem_run=False,
                timeout=20, properties={"white-list": "false", "view-distance": str(view), "simulation-distance": str(view),
                    "generator-settings": json.dumps({"biome": "minecraft:plains",
                        "layers": [{"height": 208, "block": "minecraft:stone"}], "features": False,
                        "lakes": False, "structure_overrides": []})})
            oracle = _arm(ctx, gate, stock_root, scenario, content, stock, True, arena, positions)
            core_root = root / "solaris"
            plugins = core_root / "plugins"
            plugins.mkdir(parents=True)
            port = reserve_matrix_port()
            core = ProtocolServer(binary=binary, run_dir=core_root / "server", port=port,
                dashboard_port=reserve_matrix_port(exclude=port), vanilla_data=content, seed=seed,
                view_distance=view, plugins_dir=plugins, command_timeout_seconds=20)
            core.config_overrides = {"server": {"spawn_protection": 0}}
            candidate = _arm(ctx, gate, core_root, scenario, content, core, False, arena, positions)
            comparison = gate.report["comparison"] = compare(oracle, candidate)
            for name, passed in comparison["checks"].items():
                _require(passed is not None, f"{name}: unresolved stock control for this observation")
                gate.check(name, passed)
    except Exception as error:
        ctx.failure_scenario = {"scenario": gate.report, "error": str(error)}
        raise
    return {"scenario": gate.report, "seed": seed, "client_evidence": ctx.client_evidence}
