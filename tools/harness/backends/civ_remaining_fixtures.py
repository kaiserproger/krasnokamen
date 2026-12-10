"""Focused real-client reproductions for the remaining civilization gate rows."""
from __future__ import annotations

import math
import re
import time
from pathlib import Path
from typing import Any, Callable
from unittest.mock import patch

from . import item_merge, native_client
from .probe_steps import ObservationDeadlineExpired, ProbeSteps


OBSERVER_WAIT = "observer_move_bounded_landing"
HOUSE_DOOR = "remote_house_door_load_fenced"
IRON_EVIDENCE = "iron_recipe_outlives_collected_output"
BIRTH_CAPTURE = "birth_capture_beside_baby"
FOCUSED = frozenset({OBSERVER_WAIT, HOUSE_DOOR, IRON_EVIDENCE, BIRTH_CAPTURE})
ReadContainer = Callable[[tuple[int, int, int]], dict[str, int]]


def _teleport(server: Any, pos: tuple[float, float, float]) -> None:
    from . import civilization_seed_qa as civ

    item_merge._console(server, f"tp {civ.village.USERNAME} {pos[0]:.2f} {pos[1]:.2f} {pos[2]:.2f}")


def _move(probe: ProbeSteps, server: Any, pos: tuple[float, float, float]) -> dict[str, Any]:
    from . import civilization_seed_qa as civ

    _teleport(server, pos)
    destination = dict(zip(("x", "y", "z"), pos, strict=True))
    if not civ.move_observer(probe, destination):
        raise RuntimeError(f"focused observer did not arrive at {destination}")
    return probe.observe()["player"]


def _building_lines(probe: ProbeSteps) -> list[str]:
    from . import civilization_seed_qa as civ

    lines = civ.village._recent_chat(civ.village._send(probe, "settlement building list"), 25)
    # One chat line can contain several comma-separated certificates.
    return [clause for line in lines for clause in re.split(r", (?=#\d+ )", line)
            if civ.village._listed_buildings([clause])]


def _line_for(probe: ProbeSteps, building_id: int) -> str:
    from . import civilization_seed_qa as civ

    return next(line for line in _building_lines(probe)
                if any(b.get("id") == building_id for b in civ.village._listed_buildings([line])))


def _scan(probe: ProbeSteps, line: str, server: Any) -> tuple[dict[str, Any], dict[str, Any]]:
    from . import civilization_seed_qa as civ

    building, = civ.village._listed_buildings([line])
    scans = civ.building_blocks(probe, [line], server)
    if len(scans) != 1:
        raise RuntimeError(f"focused building did not produce exactly one scan: {building}")
    return building, scans[0]


def _furnished_house(probe: ProbeSteps, server: Any) -> tuple[dict[str, Any], dict[str, Any],
                                                              dict[str, Any], dict[str, Any]]:
    from . import civilization_seed_qa as civ

    for line in _building_lines(probe):
        building, = civ.village._listed_buildings([line])
        if building["kind"] != "house" or building.get("natural"):
            continue
        _, scan = _scan(probe, line, server)
        door = next((block for block in scan["blocks"]
                     if str(block.get("block_id", "")).endswith("_door")
                     and block.get("properties", {}).get("half") == "lower"), None)
        bed = next((block for block in scan["blocks"]
                    if str(block.get("block_id", "")).endswith("_bed")), None)
        if door is not None and bed is not None:
            return building, scan, door, bed
    raise RuntimeError("the generated settlement has no received house with both a door and a bed")


def observer_wait(probe: ProbeSteps, detail: dict[str, Any], artifact: Path, server: Any) -> None:
    """A real teleport lands below its requested Y; the old exact XYZ wait cannot finish."""
    from . import civilization_seed_qa as civ

    item_merge._console(server, f"gamemode creative {civ.village.USERNAME}")
    selected_line = None
    selected_building = None
    requested = None
    landing = None
    # Use a real certified footprint whose ordinary console teleport has the same
    # vertical clamp as the original farm. The measurement is shared by both arms.
    for line in _building_lines(probe):
        building, = civ.village._listed_buildings([line])
        lo, hi = building["min"], building["max"]
        if building.get("natural") or math.prod(hi[i] - lo[i] + 1 for i in range(3)) > 4096:
            continue
        point = ((lo[0] + hi[0]) / 2, hi[1] + 3, (lo[2] + hi[2]) / 2)
        try:
            player = _move(probe, server, point)
            if abs(float(player["y"]) - point[1]) < 1.0:
                # Creative observers still fall when not flying. Wait for the
                # actual client position, never a synthesised landing image.
                state = probe.wait(
                    lambda s: abs(float((s.get("player") or {}).get("y", point[1])) - point[1]) >= 1.0,
                    "observer_real_vertical_landing", timeout_seconds=15.0)
                player = state["player"]
        except (RuntimeError, ObservationDeadlineExpired):
            continue
        if abs(float(player["y"]) - point[1]) >= 1.0:
            selected_line, selected_building = line, building
            requested, landing = point, {axis: player[axis] for axis in ("x", "y", "z")}
            break
    probe.check("observer_real_vertical_clamp", selected_building is not None)
    lo, hi = selected_building["min"], selected_building["max"]
    away = (float(hi[0] + 160), float(hi[1] + 20), float((lo[2] + hi[2]) / 2))
    _move(probe, server, away)
    witness = detail[OBSERVER_WAIT] = {
        "building": selected_building, "requested_old_destination": requested,
        "real_clamped_landing": landing, "away": away,
        "fixture_wait_bound": civ.OBSERVER_MOVE_TIMEOUT + 5.0,
    }
    # The historical branch has no operation timeout. Give this focused scenario
    # its own bounded probe deadline, then restore the outer scenario deadline.
    # Both arms execute the same production building_blocks entry point.
    outer_deadline = probe.deadline
    scans = None
    error = None
    try:
        probe.deadline = min(outer_deadline, time.monotonic() + civ.OBSERVER_MOVE_TIMEOUT + 5.0)
        try:
            scans = civ.building_blocks(probe, [selected_line], server)
        except (RuntimeError, TimeoutError) as exc:
            error = str(exc)
    finally:
        probe.deadline = outer_deadline
    witness.update(error=error, scans=scans)
    passed = (error is None and scans is not None and len(scans) == 1
              and scans[0].get("observer_teleported") is True
              and scans[0].get("observer_moved") is True)
    detail["verdicts"][OBSERVER_WAIT] = passed
    if scans:
        native_client.capture(probe.client, artifact, OBSERVER_WAIT)
    probe.check(OBSERVER_WAIT, passed)


def house_door(probe: ProbeSteps, detail: dict[str, Any], artifact: Path, server: Any) -> None:
    """Capture a real house after its received door's chunk has left the client."""
    from . import civilization_seed_qa as civ

    building, scan, door, bed = _furnished_house(probe, server)
    item_merge._console(server, f"gamemode creative {civ.village.USERNAME}")
    position = civ._door_position(door)
    away = (float(door["x"] + 256), float(door["y"] + 40), float(door["z"]))
    _move(probe, server, away)
    # Chunk eviction is driven by actual server/client ticks after the real move.
    probe.call("minecraft_wait_ticks", {"ticks": 100})
    cold = probe.client.call_tool_once("minecraft_read_block", position)
    cold_refusal = (cold.get("isError") is True
                    and "client chunk is not loaded" in str(cold.get("structuredContent")))
    probe.check("remote_house_door_chunk_evicted", cold_refusal)
    before = len(probe.transcript)
    shot = None
    error = None
    try:
        shot = civ.capture_house(
            probe, artifact, HOUSE_DOOR,
            tuple(float(bed[axis]) + 0.5 for axis in ("x", "y", "z")), scan["solid"],
            teleport=lambda x, y, z: _teleport(server, (x, y, z)),
        )
    except RuntimeError as exc:
        error = str(exc)
    calls = probe.transcript[before:]
    door_calls = [entry for entry in calls
                  if entry["tool"] in ("minecraft_wait_for_loaded_block", "minecraft_navigate_to_block")
                  and all(entry.get("arguments", {}).get(axis) == position[axis]
                          for axis in ("x", "y", "z"))]
    direct_refusals = [entry.get("error", "") for entry in door_calls
                       if entry["tool"] == "minecraft_navigate_to_block"
                       and "chunk is not client-loaded" in entry.get("error", "")]
    first_door_action = door_calls[0]["tool"] if door_calls else None
    # The old branch's first direct walk receives the real cold-chunk refusal.
    # The fixed branch fences it first and retains the same later hop/teleport
    # recovery on both trees; only the row's own order assertion distinguishes them.
    passed = (shot is not None and error is None
              and first_door_action == "minecraft_wait_for_loaded_block" and bool(direct_refusals))
    detail[HOUSE_DOOR] = {"building": building, "door": door, "cold_read": cold,
                          "first_door_action": first_door_action, "direct_refusals": direct_refusals,
                          "capture_error": error, "shot": shot}
    detail["verdicts"][HOUSE_DOOR] = passed
    probe.check(HOUSE_DOOR, passed)


def _load_furnace(probe: ProbeSteps, pos: tuple[int, int, int]) -> None:
    probe.fixture("debug give minecraft:raw_iron 1 0")
    probe.fixture("debug give minecraft:coal 1 1")
    probe.call("minecraft_set_hotbar_slot", {"slot": 8})
    probe.call("minecraft_use_item_on", {
        "x": pos[0], "y": pos[1], "z": pos[2], "face": "up", "hand": "main_hand"})
    probe.wait(
        lambda s: (s.get("container") or {}).get("menu_class") == "net.minecraft.world.inventory.FurnaceMenu",
        "iron_fixture_furnace_opened", timeout_seconds=15.0)
    for item in ("minecraft:raw_iron", "minecraft:coal"):
        state = probe.observe()
        source = next(row for row in state["container"]["slots"] if row.get("item_id") == item)
        probe.call("minecraft_quick_move_container_slot", {"slot": int(source["slot"])})
    probe.call("minecraft_close_screen", {})


def _entity_position(reply: str) -> tuple[float, float, float]:
    needle = "Villager has the following entity data: "
    payload = reply.partition(needle)[2].strip()
    values = re.findall(r"[-+]?(?:\d+(?:\.\d*)?|\.\d+)(?:[eE][-+]?\d+)?[dDfF]?", payload)
    if reply.count(needle) != 1 or len(values) != 3 or payload != "[" + ", ".join(values) + "]":
        raise ValueError(f"unsupported entity Pos NBT: {payload}")
    return tuple(float(value.rstrip("dDfF")) for value in values)


def _resident_custody(probe: ProbeSteps, server: Any, server_log: Path,
                      pos: tuple[int, int, int]) -> dict[str, dict[str, Any]]:
    from ..growth_accounting import live_carries
    from . import civilization_seed_qa as civ

    rows = {}
    centre = (pos[0] + 0.5, pos[1], pos[2] + 0.5)
    for entity in civ.entity_census(probe, "minecraft:villager").get("entities", []):
        uuid = entity.get("entity_uuid")
        # Received positions can lag the frozen server by more than one block.
        # Broad membership avoids losing the collector; exact server Pos below
        # still has to satisfy the same 2.5-block interaction reach.
        if not uuid or math.dist(tuple(float(entity[axis]) for axis in ("x", "y", "z")), centre) > 8.0:
            continue
        needle = "Villager has the following entity data: "
        occurrences = server_log.read_text(errors="replace").count(needle) + 1
        item_merge._console(server, f"data get entity {uuid} Inventory")
        reply = item_merge._wait_log(server_log, needle, occurrences, probe.remaining())
        occurrences = server_log.read_text(errors="replace").count(needle) + 1
        item_merge._console(server, f"data get entity {uuid} Pos")
        position_reply = item_merge._wait_log(server_log, needle, occurrences, probe.remaining())
        position = _entity_position(position_reply)
        rows[uuid] = {
            "entity": {key: entity.get(key) for key in (
                "entity_id", "entity_uuid", "entity_type", "profession")} | dict(zip(("x", "y", "z"), position)),
            "inventory": live_carries({uuid: reply}).get(uuid, {}),
        }
    return rows


def _direct_resident_collection(pos: tuple[int, int, int], before_totals: dict[str, int],
                                after_totals: dict[str, int], before: dict[str, dict[str, Any]],
                                after: dict[str, dict[str, Any]]) -> dict[str, Any] | None:
    removed = before_totals.get("minecraft:iron_ingot", 0) - after_totals.get("minecraft:iron_ingot", 0)
    if removed <= 0:
        return None
    centre = (pos[0] + 0.5, pos[1], pos[2] + 0.5)
    matches = []
    for uuid, before_row in before.items():
        after_row = after.get(uuid)
        if after_row is None:
            continue
        gained = (after_row["inventory"].get("minecraft:iron_ingot", 0)
                  - before_row["inventory"].get("minecraft:iron_ingot", 0))
        if gained != removed:
            continue
        # smelting::take checks reach before its atomic container/inventory
        # mutation; the resident may walk away later in that same tick. The
        # pre-tick server position is therefore the interaction-position proof.
        before_point = tuple(float(before_row["entity"][axis]) for axis in ("x", "y", "z"))
        if math.dist(before_point, centre) > 2.5:
            continue
        matches.append({"entity_uuid": uuid, "before": before_row, "after": after_row,
                        "iron_removed": removed})
    # Two matching inventory deltas cannot both prove custody of one output.
    return matches[0] if len(matches) == 1 else None


def _resident_iron_evidence(probe: ProbeSteps, detail: dict[str, Any], artifact: Path,
                            server: Any, server_log: Path, read_container: ReadContainer) -> dict[str, Any]:
    """Catch the exact resident carry delta on the tick a real furnace loses its output."""
    from . import civilization_seed_qa as civ
    from .native_v2 import _echo

    chest = tuple(int(v) for v in detail["founding_chest"])
    civ.fund(probe, detail, server, chest)
    # Builders are potential collectors: funding reassigns them from the initial
    # construction shortage while this furnace burns. Soldiers and nitwits never collect.
    collectors = []
    for _ in range(10):
        collectors = []
        for entity in civ.entity_census(probe, "minecraft:villager").get("entities", []):
            profession = ((entity.get("received_metadata") or {}).get("19") or {}).get("value")
            if entity.get("received_baby") is not True and isinstance(profession, list) \
                    and len(profession) >= 2 and profession[1] not in (1, 11):
                collectors.append(entity)
        if collectors:
            break
        probe.call("minecraft_wait_ticks", {"ticks": 20})
    if not collectors:
        raise RuntimeError("the funded settlement has no adult resident eligible to collect furnace output")
    best = None
    for line in _building_lines(probe):
        building, = civ.village._listed_buildings([line])
        if building["kind"] != "house" or building.get("natural"):
            continue
        with civ._observe_building(probe, building["min"], building["max"], server):
            full = probe.call("minecraft_scan_blocks", {
                "min_x": building["min"][0], "min_y": building["min"][1], "min_z": building["min"][2],
                "max_x": building["max"][0], "max_y": building["max"][1], "max_z": building["max"][2],
                "max_blocks": 4096,
            })
        door = next((block for block in full.get("blocks", [])
                     if str(block.get("block_id", "")).endswith("_door")
                     and block.get("properties", {}).get("half") == "lower"), None)
        bed = next((block for block in full.get("blocks", [])
                    if str(block.get("block_id", "")).endswith("_bed")), None)
        if door is None or bed is None:
            continue
        columns: dict[tuple[int, int], list[dict[str, Any]]] = {}
        for block in full.get("blocks", []):
            if building["min"][0] < block["x"] < building["max"][0] \
                    and building["min"][2] < block["z"] < building["max"][2]:
                columns.setdefault((block["x"], block["z"]), []).append(block)
        stands = []
        for (x, z), column in columns.items():
            y = civ.standable_height(column, float(bed["y"] + 1))
            if y is not None:
                stands.append((x, float(y), z))
        if len(stands) < 2:
            continue
        for stand in stands:
            point = (stand[0] + 0.5, stand[1], stand[2] + 0.5)
            collector = min(collectors, key=lambda entity: math.dist(
                point, tuple(float(entity[axis]) for axis in ("x", "y", "z"))))
            distance = math.dist(point, tuple(float(collector[axis]) for axis in ("x", "y", "z")))
            if best is None or distance < best[0]:
                best = (distance, building, stands, stand, collector)
    if best is None:
        raise RuntimeError("no certified house has an eligible collector and two standable cells")
    _, building, stands, furnace, collector = best
    observer = min((p for p in stands if p != furnace),
                   key=lambda p: math.dist((p[0], p[2]), (furnace[0], furnace[2])))
    pos = (furnace[0], int(furnace[1]), furnace[2])
    # A real furnace inside this already-certified house is town-owned through
    # the native certificate ledger; no autonomous project needs to become idle.
    probe.fixture(f"setblock {pos[0]} {pos[1]} {pos[2]} minecraft:furnace")
    _move(probe, server, observer)
    baseline_totals = read_container(pos)
    baseline_recipes = civ.village.read_recipes(server, server_log, pos, min(15.0, probe.remaining()))
    if baseline_totals or baseline_recipes:
        raise RuntimeError(f"the new owned furnace is not cold: {baseline_totals} {baseline_recipes}")
    witness = {"furnace": pos, "building": building, "observer": observer, "collector": collector,
               "baseline_totals": baseline_totals, "baseline_recipes_used": baseline_recipes, "attempts": []}
    probe.fixture("time set 2000")
    probe.fixture("tick freeze")
    try:
        _echo(probe, "iron_resident_freeze_ordered")
        _load_furnace(probe, pos)
        for tick in range(0, 1201):
            before_totals = read_container(pos)
            if not before_totals.get("minecraft:iron_ingot", 0):
                probe.fixture("tick step 1")
                _echo(probe, f"iron_resident_cook_{tick}")
                continue
            recipes = civ.village.read_recipes(server, server_log, pos, min(15.0, probe.remaining()))
            before = _resident_custody(probe, server, server_log, pos)
            if not witness.get("output_capture"):
                witness["output_capture"] = native_client.capture(
                    probe.client, artifact, "iron-resident-output-before")
            probe.fixture("tick step 1")
            _echo(probe, f"iron_resident_collection_{tick}")
            after_totals = read_container(pos)
            after = _resident_custody(probe, server, server_log, pos)
            direct = _direct_resident_collection(pos, before_totals, after_totals, before, after)
            attempt = {"tick": tick, "before_totals": before_totals, "after_totals": after_totals,
                       "recipes_used": recipes, "direct": direct}
            if before_totals != after_totals or direct is not None or not witness["attempts"]:
                witness["attempts"].append(attempt)
            if direct is not None:
                after_recipes = civ.village.read_recipes(
                    server, server_log, pos, min(15.0, probe.remaining()))
                witness.update(direct=direct, recipes_used=after_recipes,
                               capture=native_client.capture(probe.client, artifact, "iron-resident-output-after"),
                               passed=(after_totals.get("minecraft:iron_ingot", 0)
                                       == before_totals.get("minecraft:iron_ingot", 0) - direct["iron_removed"]
                                       and after_recipes.get(civ.village.IRON_SMELT_RECIPE, 0) >= 1))
                return witness
            if after_totals.get("minecraft:iron_ingot", 0) < before_totals.get("minecraft:iron_ingot", 0):
                witness["passed"] = False
                return witness
        witness["passed"] = False
        return witness
    finally:
        probe.fixture("tick unfreeze")


def iron_evidence_window(probe: ProbeSteps, detail: dict[str, Any], artifact: Path, server: Any,
                         server_log: Path, read_container: ReadContainer) -> None:
    """Smelt in a new real furnace, collect its output, then read persistent proof."""
    from . import civilization_seed_qa as civ

    item_merge._console(server, f"gamemode creative {civ.village.USERNAME}")
    player = probe.observe()["player"]
    pos = (math.floor(player["x"]) + 3, math.floor(player["y"]), math.floor(player["z"]))
    hopper_pos = (pos[0], pos[1] - 1, pos[2])
    # A player taking furnace output receives experience and clears RecipesUsed;
    # the reported resident collection does not. A real hopper reproduces that
    # empty-output/persistent-counter window without writing the counter.
    probe.fixture(f"setblock {hopper_pos[0]} {hopper_pos[1]} {hopper_pos[2]} minecraft:hopper")
    probe.fixture(f"setblock {pos[0]} {pos[1]} {pos[2]} minecraft:furnace")
    _load_furnace(probe, pos)
    probe.call("minecraft_wait_ticks", {"ticks": 250})
    totals = read_container(pos)
    hopper_totals = read_container(hopper_pos)
    recipes = civ.village.read_recipes(server, server_log, pos, min(15.0, probe.remaining()))
    furnace = {"container_totals": totals, "recipes_used": recipes}
    probe.check("iron_real_output_slot_empty", totals.get("minecraft:iron_ingot", 0) == 0)
    probe.check("iron_real_output_collected_by_hopper", hopper_totals.get("minecraft:iron_ingot", 0) >= 1)
    probe.check("iron_real_recipe_counter", recipes.get(civ.village.IRON_SMELT_RECIPE, 0) >= 1)
    source = civ.iron_evidence(furnace, baseline=False)
    resident = _resident_iron_evidence(
        probe, detail, artifact, server, server_log, read_container) if source == "furnace_recipes" else None
    detail[IRON_EVIDENCE] = {"furnace": pos, "hopper": hopper_pos,
                             "container_totals": totals, "hopper_totals": hopper_totals,
                             "recipes_used": recipes, "source": source,
                             "resident_collection": resident}
    passed = source == "furnace_recipes" and resident is not None and resident.get("passed") is True
    if source == "furnace_recipes":
        probe.check("iron_real_resident_output_custody", resident.get("passed") is True)
    detail["verdicts"][IRON_EVIDENCE] = passed
    detail["milestones"] = {"iron_smelted": {"furnace": pos, "source": source,
                                               "recipes_used": recipes,
                                               "resident_collection": resident}} if passed else {}
    native_client.capture(probe.client, artifact, IRON_EVIDENCE)
    probe.check(IRON_EVIDENCE, passed)


def birth_capture(probe: ProbeSteps, detail: dict[str, Any], artifact: Path, server: Any) -> None:
    """A real stationary baby inside a real closed house is captured from beside it."""
    from . import civilization_seed_qa as civ

    building, _, door, bed = _furnished_house(probe, server)
    full = probe.call("minecraft_scan_blocks", {
        "min_x": building["min"][0], "min_y": building["min"][1], "min_z": building["min"][2],
        "max_x": building["max"][0], "max_y": building["max"][1], "max_z": building["max"][2],
        "max_blocks": 4096,
    })
    columns: dict[tuple[int, int], list[dict[str, Any]]] = {}
    for block in full.get("blocks", []):
        if building["min"][0] < block["x"] < building["max"][0] \
                and building["min"][2] < block["z"] < building["max"][2]:
            columns.setdefault((block["x"], block["z"]), []).append(block)
    stands = []
    for (x, z), column in columns.items():
        y = civ.standable_height(column, float(bed["y"] + 1))
        if y is not None:
            stands.append((abs(x - bed["x"]) + abs(z - bed["z"]), x, y, z))
    if not stands:
        raise RuntimeError("the real house has no standable newborn cell")
    facing = door.get("properties", {}).get("facing", "north")
    inward_x, inward_z = civ._DOOR_SIDES.get(facing, (0.0, -1.0))
    dx, dz = -inward_x, -inward_z
    aligned = [entry for entry in stands
               if (int(dz) == 0 and entry[3] == door["z"] and (door["x"] - entry[1]) * dx > 0)
               or (int(dx) == 0 and entry[1] == door["x"] and (door["z"] - entry[3]) * dz > 0)]
    if not aligned:
        raise RuntimeError("the real house has no standable newborn cell aligned behind its closed door")
    _distance, x, y, z = min(aligned, key=lambda entry: abs(entry[1] - door["x"]) + abs(entry[3] - door["z"]))
    item_merge._console(server, f"gamemode creative {civ.village.USERNAME}")
    probe.fixture(f"summon minecraft:villager {x + 0.5} {y} {z + 0.5} {{Age:-24000,NoAI:1b}}")
    probe.call("minecraft_wait_ticks", {"ticks": 20})
    entities = civ.entity_census(probe, "minecraft:villager")
    baby = next((row for row in entities.get("entities", [])
                 if row.get("received_baby") is True
                 and abs(row.get("x", 1e9) - (x + 0.5)) < 1.0
                 and abs(row.get("z", 1e9) - (z + 0.5)) < 1.0), None)
    probe.check("birth_fixture_real_baby_received", baby is not None)
    # Stay within interaction range but outside the closed door: the old code
    # repeatedly aims through that door; the fix moves beside the same baby.
    stand = (door["x"] + 0.5 + dx * 2.0, float(y), door["z"] + 0.5 + dz * 2.0)
    _move(probe, server, stand)
    # Four sides are sufficient on the fixed tree and bound the old same-cell
    # loop without changing which UUID or raycast the assertion accepts.
    with patch.object(civ, "BABY_AIM_ATTEMPTS", 4):
        observation, miss = civ.capture_baby(
            probe, artifact, baby, 0, lambda px, py, pz: _teleport(server, (px, py, pz)))
    passed = (observation is not None
              and observation.get("entity", {}).get("entity_uuid") == baby["entity_uuid"]
              and bool(observation.get("screenshot")))
    detail[BIRTH_CAPTURE] = {"building": building, "door": door, "baby": baby, "observer_stand": stand,
                             "observation": observation, "miss": miss}
    detail["verdicts"][BIRTH_CAPTURE] = passed
    probe.check(BIRTH_CAPTURE, passed)


def run(name: str, probe: ProbeSteps, detail: dict[str, Any], artifact: Path, server: Any,
        server_log: Path, read_container: ReadContainer) -> None:
    if name == OBSERVER_WAIT:
        observer_wait(probe, detail, artifact, server)
    elif name == HOUSE_DOOR:
        house_door(probe, detail, artifact, server)
    elif name == IRON_EVIDENCE:
        iron_evidence_window(probe, detail, artifact, server, server_log, read_container)
    elif name == BIRTH_CAPTURE:
        birth_capture(probe, detail, artifact, server)
    else:
        raise ValueError(f"unknown focused civilization fixture: {name}")
