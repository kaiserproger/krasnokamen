"""Observe a generated-village claim with a documented player-deposited founding fixture."""
from __future__ import annotations

import re
import math
import os
import time
import json
from contextlib import contextmanager
from pathlib import Path
from typing import Any, Callable

from . import civ_remaining_fixtures, civ_row_signals, item_merge, native_client, village_autonomy_qa as village
from .civ_local_scan_fixture import local_scan
from .civ_read_fixtures import PLANNER_BLOCKED, PlannerBlockedReadProbe, StorageReplyLog, storage_reply
from .civ_remote_scan_fixture import remote_scan as remote_scan_fixture
from .probe_steps import ProbeSteps
from .unloaded_eye import UnloadedEyeProxy


SPRINT_TICKS = 3000
STORAGE_WORKSITE_REPLAY = "storage_worksite_replay"
STALL_TICKS = 24000  # One complete day/night cycle, not merely a work shift.
def _bound_ticks(default: int = 96000) -> int:
    """Diagnostic runs may extend the bound; only the owner decides whether it counts."""
    raw = os.environ.get("KRASNOKAMEN_SEED_QA_MAX_TICKS")
    if not raw:
        return default
    try:
        value = int(raw)
    except ValueError:
        return default
    return max(default, value)


MAX_TICKS = _bound_ticks()
# A console teleport of the observer is scaffolding for the block scan, never
# evidence: it may cost this long, not the rest of the scenario deadline.
OBSERVER_MOVE_TIMEOUT = 30.0
OBSERVER_STAND_MARGIN = 4.0
BABY_CAPTURE_ATTEMPTS = 12
FOUNDING_STOCK = {"minecraft:oak_log": 32, "minecraft:bread": 16,
                  "minecraft:raw_iron": 8, "minecraft:coal": 8,
                  "minecraft:cobblestone": 32}

STAGES = ("new_house", "births", "second_building", "iron_smelted")
BIRTHS_LIMITATION = "Birth proof requires retained server claim/birth audit events and a current clean checkpoint."
IRON_INGOT = "minecraft:iron_ingot"
NBT_WRITE_TOKENS = ("data merge", "data modify", "recipes_used", "recipesused")


def iron_evidence(furnace: dict[str, Any], *, baseline: bool) -> str | None:
    """Which observation proves the town smelted iron, or `None`.

    `output_slot` is the stronger evidence (a menu capture with a screenshot);
    `furnace_recipes` is the block entity's persistent RecipesUsed counter, which
    survives the resident collecting an ingot between samples. A furnace that
    stood before the fixture (`baseline`) may carry a counter an earlier world
    wrote, so it proves nothing; only a furnace the town built does.
    """
    if baseline:
        return None
    if (furnace.get("container_totals") or {}).get(IRON_INGOT, 0) > 0:
        return "output_slot"
    if village.iron_smelted_by_recipes(furnace.get("recipes_used")):
        return "furnace_recipes"
    return None


def assert_no_evidence_writes(commands: list[str]) -> None:
    """Fail closed when a fixture command writes block-entity NBT.

    `data merge`, `data modify` or `setblock{...}` would forge a furnace's
    RecipesUsed counter (and with it the iron proof), so the gate refuses to run
    with such a command in its own transcript.
    """
    for command in commands:
        text = str(command).lower()
        if any(token in text for token in NBT_WRITE_TOKENS):
            raise RuntimeError(f"fixture writes block-entity NBT, the iron proof would be forged: {command!r}")


def acceptance_verdict(stages: dict[str, bool], *, stalled: bool) -> dict[str, bool]:
    verdict = {name: stages.get(name, False) for name in STAGES}
    verdict["all"] = all(verdict.values()) and not stalled
    return verdict


SPLIT_SEEDS_ENV = "KRASNOKAMEN_SPLIT_SEEDS"


def split_seeds(value: str | None) -> list[tuple[int, str]]:
    """`KRASNOKAMEN_SPLIT_SEEDS`: `seed` or `seed:x,y,z` entries, `;`-separated.

    The stages are milestones of one village observed over time, so the only
    independent axis is the observation world: every part runs the whole gate on
    its own seed. A seed without a verified village center would fail for
    worldgen reasons, so the operator names both.
    """
    entries = [entry.strip() for entry in (value or "").split(";") if entry.strip()]
    if not entries:
        raise ValueError(
            f"a civilization-seed-qa split needs {SPLIT_SEEDS_ENV}: "
            "'seed' or 'seed:x,y,z' entries separated by ';' (verified village centers)")
    seeds: list[tuple[int, str]] = []
    for entry in entries:
        seed_text, _, center = entry.partition(":")
        try:
            seed = int(seed_text)
        except ValueError:
            raise ValueError(f"{SPLIT_SEEDS_ENV} entry {entry!r} is not seed[:x,y,z]") from None
        if center:
            try:
                if len([int(part) for part in center.split(",")]) != 3:
                    raise ValueError
            except ValueError:
                raise ValueError(f"{SPLIT_SEEDS_ENV} center {center!r} is not x,y,z") from None
        seeds.append((seed, center))
    if len({seed for seed, _ in seeds}) != len(seeds):
        raise ValueError(f"{SPLIT_SEEDS_ENV} repeats a seed: {value!r}")
    return seeds


def split_label(seed: int, center: str) -> str:
    """A part label that names its observation world and is a safe path element."""
    return f"seed{seed}" + ("" if not center else "-" + center.replace(",", "_"))


def merge_seed_parts(blocks: list[dict[str, Any]],
                     seeds: list[tuple[int, str]]) -> dict[str, Any]:
    """One gate verdict from per-seed parts: every stage of every part must hold."""
    if len(blocks) != len(seeds):
        raise RuntimeError(f"split returned {len(blocks)} part reports for {len(seeds)} seeds")
    parts = []
    for (seed, center), block in zip(seeds, blocks, strict=True):
        verdicts = dict((block.get("details") or {}).get("verdicts") or {})
        parts.append({"label": block.get("label"), "seed": seed, "center": center or None,
                      "status": block.get("status"), "verdicts": verdicts})
    stages = {name: all(part["verdicts"].get(name) is True for part in parts) for name in STAGES}
    complete = all(part["verdicts"].get(stage) is not None
                   for part in parts for stage in (*STAGES, "all"))
    return {"mode": "civilization-seed-split", "parts": parts,
            "stages_all_parts": stages, "verdicts_complete": complete,
            "all": complete and all(stages.values())
                   and all(part["verdicts"].get("all") is True for part in parts)}


def stall_signature(status: dict[str, Any]) -> tuple[Any, ...]:
    """Observe progress on active projects, or waiting orders when none are active."""
    buildings = village._listed_buildings(status["buildings_now"])
    projects = status.get("projects")
    if projects:
        # The native dialog lists the header and waiting orders separately from
        # these parsed active projects. All visible projects can advance, but a
        # trapped builder can be replaced without advancing the site.
        progress = tuple({k: v for k, v in project.items() if k != "builder"}
                         for project in projects)
        return progress, [], buildings
    return None, status.get("project_ui") or [], buildings


def population(lines: list[str], name: str) -> int:
    match = re.search(rf"(?m)^{re.escape(name)} \|[^\n]*\bmembers=(\d+)\b", "\n".join(lines))
    if match is None:
        raise RuntimeError(f"settlement info for {name!r} has no member count")
    return int(match.group(1))


def newborn(entities: dict[str, Any], births: set[str]) -> dict[str, Any] | None:
    return next((row for row in entities.get("entities", [])
                 if row.get("entity_type") == "minecraft:villager"
                 and row.get("received_baby") is True and row.get("entity_uuid") in births), None)

def baseline_server_tick(server: Any, log_path: Path, timeout: float) -> int:
    """Query the server after the population count; client clocks interpolate."""
    offset = log_path.stat().st_size
    item_merge._console(server, "time query gametime")

    def replied() -> tuple[bool, int]:
        with log_path.open("rb") as stream:
            stream.seek(offset)
            lines = stream.read().decode(errors="replace").splitlines()
        for line in lines:
            match = re.fullmatch(r"The time is (\d+)", line.strip())
            if match:
                value = int(match.group(1))
                if value >= 2_147_483_647:
                    raise RuntimeError("server game time exceeds the unwrapped query range")
                return True, value
        return False, 0

    return village.runtime.wait_for_path_condition(log_path, timeout, replied)


def birth_audit(log: Any) -> tuple[list[tuple[int, int]], list[tuple[str, int, str, int]]]:
    """Read identities and ticks emitted at claim and birth, not the current household."""
    claims, births = [], []
    for line in log.splitlines() if isinstance(log, str) else log:
        claim = re.search(r"\bsettlement_audit:\s+settlement_claim settlement=(\d+) tick=(\d+)\b", line)
        if claim:
            claims.append((int(claim[1]), int(claim[2])))
        birth = re.search(r"\bsettlement_audit:\s+settlement_birth child=(\S+) settlement=(\d+) household=(\S+) tick=(\d+)\b", line)
        if birth:
            births.append((birth[1], int(birth[2]), birth[3], int(birth[4])))
    return claims, births

def birth_diagnostic(detail: dict[str, Any], log_path: Path) -> str:
    """Describe observed growth and audit events without treating them as proof."""
    baseline = detail["baseline_population"]
    maximum = max(baseline, max((row["population"] for row in detail["snapshots"]), default=baseline))
    with log_path.open(encoding="utf-8", errors="replace") as log:
        claims, births = birth_audit(log)
    baseline_tick = detail["baseline_server_tick"]
    if len(claims) == 1 and claims[0][1] <= baseline_tick:
        town = claims[0][0]
        count = str(len({child for child, settlement, _, tick in births
                         if settlement == town and tick > baseline_tick}))
    else:
        count = "unknown (claim audit unavailable or ambiguous)"
    pictured = "yes" if "baby_observation" in detail else "no"
    return (f"births: baseline population={baseline}, maximum population={maximum}, "
            f"observed post-baseline birth events={count}, pictured baby={pictured}; "
            f"requires population >= {baseline + 2} and a pictured baby")


def observe_baby(probe: ProbeSteps, artifact: Path, detail: dict[str, Any], entities: dict[str, Any],
                 advanced: int, server: Any, server_log: Path) -> None:
    if ("baby_observation" in detail
            or detail.get("baby_capture_attempts", 0) >= BABY_CAPTURE_ATTEMPTS
            or not any(row.get("received_baby") is True and row.get("entity_type") == "minecraft:villager"
                       for row in entities.get("entities", []))):
        return
    with server_log.open(encoding="utf-8", errors="replace") as log:
        claims, births = birth_audit(log)
    baseline_tick = detail["baseline_server_tick"]
    if len(claims) != 1 or claims[0][1] > baseline_tick:
        return
    town = claims[0][0]
    baby = newborn(entities, {child for child, settlement, _, tick in births
                             if settlement == town and tick > baseline_tick})
    if baby is None:
        return
    detail["baby_capture_attempts"] = detail.get("baby_capture_attempts", 0) + 1
    observation, miss = capture_baby(
        probe, artifact, baby, advanced, lambda x, y, z: item_merge._console(
            server, f"tp {village.USERNAME} {x:.2f} {y:.2f} {z:.2f}"))
    if observation is not None:
        detail["baby_observation"] = observation
    else:
        detail.setdefault("baby_capture_misses", []).append({"sprint_ticks": advanced, "reason": miss})


def verify_birth_snapshot(snapshot: dict[str, Any], name: str, baseline: int, final: int,
                          baby_uuid: str, baseline_tick: int, log: Any,
                          *, observed_tick: int | None = None) -> dict[str, Any]:
    """Prove net growth and the pictured baby from the checkpoint and the audit log.

    A matching event carries the same child uuid, the settlement that emitted
    it, a tick inside the observation window, and a persistent birth record whose
    `birth_tick` and `birth_sequence` encode that same tick with a nonzero
    ordinal and two distinct named parents. The event's household is the one the
    child was born into; membership is mutable (`households::split_member` moves
    a grown member into a new household, D44), so the villager's *current*
    household is not compared. Household identities are allocated monotonically
    per settlement and never reused, so the event's id must parse as
    `{settlement}-{sequence}` with `1 <= sequence <= household_sequence`.

    `observed_tick` is the final client observation's game time. The stopped
    checkpoint can include births after that sample but before server stop;
    each extra census row must be a proven birth event strictly after the
    observation tick. Without it, the census must equal `final`.
    """

    def fail(reason: str) -> dict[str, Any]:
        return {"verified": False, "status": "unverified", "reason": reason}

    if snapshot.get("read_only") is not True or not isinstance(snapshot.get("checkpoint_tick"), int):
        return fail("clean read-only checkpoint is unavailable")
    towns = [row.get("payload", {}).get("value", {}) for key, row in snapshot.get("globals", {}).items()
             if key.startswith("settlement/") and row.get("payload", {}).get("value", {}).get("name") == name]
    if len(towns) != 1 or not isinstance(towns[0].get("id"), int):
        return fail("settlement identity is missing or ambiguous")
    settlement = towns[0]["id"]
    claims, births = birth_audit(log)
    if len(claims) != 1 or claims[0][0] != settlement or claims[0][1] > snapshot["checkpoint_tick"]:
        return fail("claim audit event is missing or ambiguous")
    claim_tick = claims[0][1]
    if (not isinstance(baseline_tick, int) or isinstance(baseline_tick, bool)
            or not claim_tick <= baseline_tick <= snapshot["checkpoint_tick"]):
        return fail("post-baseline tick is missing or outside the checkpoint")
    if observed_tick is None:
        observed_tick = snapshot["checkpoint_tick"]
    if (not isinstance(observed_tick, int) or isinstance(observed_tick, bool)
            or not baseline_tick <= observed_tick <= snapshot["checkpoint_tick"]):
        return fail("final observation tick is missing or outside the checkpoint")
    rows = [row for row in snapshot.get("entities", []) if row.get("active") and
            (row.get("payload") or {}).get("id") == "minecraft:villager" and
            (row["payload"].get("krasnokamen:VillagerRuntime") or {}).get("settlement") == settlement and
            (row["payload"].get("Health") or 0) > 0]
    ids = [row.get("uuid") for row in rows]
    if any(not isinstance(uuid, str) or not uuid for uuid in ids) or len(set(ids)) != len(ids):
        return fail("snapshot member census does not match the observed count")
    if final < baseline + 2:
        return fail("population growth is below two")
    by_id = {row["uuid"]: row["payload"]["krasnokamen:VillagerRuntime"] for row in rows}
    allocated = towns[0].get("household_sequence")

    def allocated_at_birth(household: Any) -> bool:
        if not isinstance(household, str):
            return False
        founder, separator, sequence = household.partition("-")
        if not separator or founder != str(settlement) or not sequence.isdigit():
            return False
        if str(int(sequence)) != sequence or int(sequence) < 1:
            return False
        return not isinstance(allocated, int) or int(sequence) <= allocated

    proven: set[str] = set()
    for child, born_in, household, tick in births:
        info = by_id.get(child)
        if born_in != settlement or not baseline_tick < tick <= snapshot["checkpoint_tick"] or info is None:
            continue
        sequence = info.get("birth_sequence")
        parents = info.get("birth_parents")
        if (allocated_at_birth(household) and info.get("birth_tick") == tick
                and isinstance(sequence, int) and sequence // 65536 == tick
                and sequence % 65536 != 0 and isinstance(parents, list) and len(parents) == 2
                and all(isinstance(parent, str) and parent for parent in parents) and len(set(parents)) == 2):
            proven.add(child)
    late_births = sorted({child for child, _, _, tick in births
                          if tick > observed_tick and child in proven})
    if len(rows) != final + len(late_births):
        return fail("snapshot member census does not match the observed count")
    if len(proven) < final - baseline or baby_uuid not in proven:
        return fail("net growth or pictured baby lacks a matching settlement birth event")
    return {"verified": True, "status": "verified", "settlement_id": settlement,
            "claim_tick": claim_tick, "baseline_tick": baseline_tick, "observed_tick": observed_tick,
            "snapshot_members": len(rows), "post_observation_births": late_births,
            "births": sorted(proven)}


def completed_project(building: dict[str, Any], baseline_buildings: set[int],
                      projects: list[dict[str, Any]],
                      blueprints: dict[str, dict[str, Any]]) -> dict[str, Any] | None:
    if building["id"] in baseline_buildings or building["natural"]:
        return None
    return next((p for p in reversed(projects)
                 if blueprints[p["blueprint"]]["kind"] == building["kind"]
                 and p["level"] == building["level"]
                 and village._blueprint_placements(building, blueprints[p["blueprint"]], p["origin"])), None)


class _CensusUnstable(RuntimeError):
    """A paginated read whose entity membership moved while the pages were fetched."""


def _census_pages(probe: ProbeSteps, entity_type: str | None) -> dict[str, Any]:
    arguments: dict[str, Any] = {"radius": 128, "limit": 16, "cursor": ""}
    if entity_type is not None:
        arguments["entity_type"] = entity_type
    rows: list[dict[str, Any]] = []
    seen: set[int] = set()
    total: int | None = None
    while True:
        page = probe.call("minecraft_list_entities", dict(arguments))
        if total is None:
            total = page["visible_count"]
        elif page["visible_count"] != total:
            raise _CensusUnstable("entity census membership changed during pagination")
        for entity in page["entities"]:
            identity = entity["entity_id"]
            if identity in seen or (entity_type is not None and entity["entity_type"] != entity_type):
                raise RuntimeError("entity census returned a duplicate identity or wrong type")
            seen.add(identity)
            rows.append(entity)
        cursor = page.get("next_cursor")
        if cursor is None:
            if page["truncated"] or len(rows) != page["visible_count"]:
                raise _CensusUnstable("entity census is incomplete or changed during pagination")
            return {**page, "entities": rows, "census_pages_complete": True}
        if (not page["truncated"] or not page["entities"] or
                (arguments["cursor"] and int(cursor) <= int(arguments["cursor"]))):
            raise RuntimeError("entity census cursor did not advance")
        arguments["cursor"] = cursor


GATED_ENTITY_TYPES = ("minecraft:villager", "minecraft:sheep")


def gated_census(probe: ProbeSteps) -> dict[str, Any]:
    """Census of the only entity types the gate asserts on, each paged whole.

    The census used to page every received entity in 128 blocks. A village that
    harvests leaves items on the ground, and items spawn and despawn between pages,
    so `visible_count` almost never matched twice and five retried passes still
    refused (seed 24, 2026-11-24: ~1100 entities, census never stable). Items,
    monsters, text displays and companion animals are not what this gate asserts
    on: the residents (`baseline_villagers`, births, ecology) and the flock
    (`initial_sheep_count`, ecology) are, and each type's own census is complete
    without an aggregate limit.
    """
    merged: list[dict[str, Any]] = []
    truncated = False
    for entity_type in GATED_ENTITY_TYPES:
        page = entity_census(probe, entity_type)
        merged.extend(page.get("entities") or [])
        truncated = truncated or bool(page.get("truncated"))
    return {"entities": merged, "truncated": truncated, "visible_count": len(merged),
            "census_types": list(GATED_ENTITY_TYPES), "census_pages_complete": True}


def entity_census(probe: ProbeSteps, entity_type: str | None = None) -> dict[str, Any]:
    """Read every page, without shrinking the 128-block received-entity census.

    A live village changes while the 16-row pages are fetched — a mob walks into the
    128-block box, an animal breeds, a resident dies — so a pass whose membership moved
    is retried instead of failing the gate; five unstable passes still refuse."""
    for attempt in range(5):
        try:
            return _census_pages(probe, entity_type)
        except _CensusUnstable as error:
            if attempt == 4:
                raise RuntimeError(f"entity census membership changed during pagination ({error})") from error
            probe.call("minecraft_wait_ticks", {"ticks": 20})
    raise AssertionError("unreachable")


# The house and plaza can be farther apart than the client's view distance.
# Both walks need local, supported waypoints as new terrain streams in.
DOOR_HOP_BLOCKS = 40
DOOR_HOP_LIMIT = 8
DOOR_LOADED_TIMEOUT = 120.0
# A remote door cannot stream in until the observer moves closer. Give the
# direct route one client-event opportunity, then let the loaded-cell hops work.
DOOR_INITIAL_LOAD_TIMEOUT = 1.0
DOOR_SIDESTEP_BLOCKS = 8


class _DoorOutOfReach(RuntimeError):
    """The observer could not walk to a received house door."""


def _door_position(door: dict[str, Any]) -> dict[str, int]:
    return {axis: door[axis] for axis in ("x", "y", "z")}


def _is_walk_refusal(error: Exception) -> bool:
    return "chunk is not client-loaded" in str(error) or "unreachable" in str(error)


def _waypoint_height(probe: ProbeSteps, x: int, z: int, expected: float) -> int | None:
    base = math.floor(expected)
    scan = probe.call("minecraft_scan_blocks", {
        "min_x": x, "max_x": x, "min_y": base - 12, "max_y": base + 14,
        "min_z": z, "max_z": z,
    })
    return standable_height(scan["blocks"], expected)


def _walk_house_route(probe: ProbeSteps, position: dict[str, int]) -> None:
    """Let native navigation own each leg. A loaded air block is not a foothold."""
    try:
        probe.call("minecraft_wait_for_loaded_block", {
            **position, "timeout_seconds": min(DOOR_INITIAL_LOAD_TIMEOUT, probe.remaining())})
    except RuntimeError as error:
        if "client block did not reach expected state" not in str(error) and not _is_walk_refusal(error):
            raise
    for hop in range(DOOR_HOP_LIMIT + 1):
        try:
            probe.call("minecraft_navigate_to_block", {**position, "timeout_seconds": _approach_timeout(probe)})
            return
        except RuntimeError as error:
            if not _is_walk_refusal(error):
                raise
            refused = str(error)
        player = probe.observe()["player"]
        dx, dz = position["x"] - player["x"], position["z"] - player["z"]
        distance = math.hypot(dx, dz)
        if hop == DOOR_HOP_LIMIT or distance <= DOOR_SIDESTEP_BLOCKS:
            raise _DoorOutOfReach(f"house route to {position} refused after {hop} hops: {refused}")
        step = min(DOOR_HOP_BLOCKS, distance / 2)
        ahead = (player["x"] + dx / distance * step, player["z"] + dz / distance * step)
        sideways = (dx / distance * DOOR_SIDESTEP_BLOCKS, dz / distance * DOOR_SIDESTEP_BLOCKS)
        candidates = (ahead,
                      (ahead[0] - sideways[1], ahead[1] + sideways[0]),
                      (ahead[0] + sideways[1], ahead[1] - sideways[0]))
        expected = player["y"] + (position["y"] - player["y"]) * step / distance
        refusals = []
        for cx, cz in candidates:
            x, z = math.floor(cx), math.floor(cz)
            try:
                _wait_scan_loaded(probe, [x, math.floor(expected), z], [x, math.floor(expected), z])
                y = _waypoint_height(probe, x, z, expected)
                if y is None:
                    refusals.append(f"{x}, {z}: no supported waypoint")
                    continue
                probe.call("minecraft_navigate_to_block", {
                    "x": x, "y": y, "z": z, "timeout_seconds": _approach_timeout(probe)})
            except RuntimeError as error:
                if not _is_walk_refusal(error):
                    raise
                refusals.append(f"{x}, {z}: {error}")
                continue
            now = probe.observe()["player"]
            if math.hypot(position["x"] - now["x"], position["z"] - now["z"]) <= distance - 1.0:
                break
            refusals.append(f"{x}, {z}: no progress towards destination")
        else:
            raise _DoorOutOfReach(
                f"house route to {position}: hop {hop + 1} was refused on every candidate "
                f"({'; '.join(refusals)[:400]}); direct walk: {refused[:160]}")


# The side a player stands on to open a door: `capture_house` clicks the face
# opposite the door's `facing`, so the open approach is on that same side.
_DOOR_SIDES = {"north": (0.0, -1.0), "south": (0.0, 1.0), "west": (-1.0, 0.0), "east": (1.0, 0.0)}


def _door_approach_spot(door: dict[str, Any], player: dict[str, Any]) -> tuple[float, float, float]:
    """Where the observer stands to use the door: its approach side, one step out."""
    facing = str((door.get("properties") or {}).get("facing") or "")
    side = {"north": "south", "south": "north", "west": "east", "east": "west"}.get(facing)
    if side is not None:
        dx, dz = _DOOR_SIDES[side]
    else:
        px, pz = player["x"] - (door["x"] + 0.5), player["z"] - (door["z"] + 0.5)
        distance = math.hypot(px, pz) or 1.0
        dx, dz = px / distance, pz / distance
    return (door["x"] + 0.5 + dx * 1.5, float(door["y"]), door["z"] + 0.5 + dz * 1.5)


def _walk_outside_house(probe: ProbeSteps, building: dict[str, Any], entrance: dict[str, int],
                        facing: str, bed: tuple[float, float, float]) -> dict[str, float]:
    # Facing selects the door's axis, not the exterior side (which may be opposite).
    axis, index = ("x", 0) if facing in ("east", "west") else ("z", 2)
    lower, upper = building["min"][index], building["max"][index]
    door_cell = entrance[axis]
    low_distance, high_distance = door_cell - lower, upper - door_cell
    outward = -1 if (low_distance < high_distance
                     or (low_distance == high_distance and bed[index] >= door_cell + 0.5)) else 1
    boundary = lower if outward < 0 else upper + 1
    destination = entrance.copy()
    # Navigation can report arrival short of its target. Aim three cells out
    # rather than at the threshold or the first cell beyond the certificate.
    destination[axis] = (lower if outward < 0 else upper) + 3 * outward
    x, y, z = (destination[key] for key in ("x", "y", "z"))
    _wait_scan_loaded(probe, [x, y - 4, z], [x, y + 4, z])
    scan = probe.call("minecraft_scan_blocks", {
        "min_x": x, "max_x": x, "min_y": y - 4, "max_y": y + 4, "min_z": z, "max_z": z,
    })
    height = standable_height(scan["blocks"], y)
    if height is None:
        raise RuntimeError(f"house exit has no received supported standing cell at ({x}, {z})")
    destination["y"] = height
    probe.call("minecraft_navigate_to_block", {**destination, "timeout_seconds": _approach_timeout(probe)})
    player = probe.observe()["player"]
    if outward * (player[axis] - boundary) < 0.3:  # clear the plane with the full player width
        raise RuntimeError(f"house observer did not cross exterior boundary {axis}={boundary}: {player[axis]}")
    return {key: player[key] for key in ("x", "y", "z")}


def capture_house(probe: ProbeSteps, artifact: Path, label: str,
                  target: tuple[float, float, float],
                  blocks: list[dict[str, Any]], *, building: dict[str, Any],
                  teleport: Teleport | None = None) -> dict[str, Any]:
    """Open the received entrance, prove the exact bed, then return outside."""
    door = next((block for block in blocks
                 if str(block.get("block_id", "")).endswith("_door")
                 and block.get("properties", {}).get("half") == "lower"), None)
    if door is None:
        raise RuntimeError("house capture has no received entrance door")
    probe.call("minecraft_close_screen", {})
    initial = probe.observe()["player"]
    position = _door_position(door)
    teleported = False
    try:
        _walk_house_route(probe, position)
    except _DoorOutOfReach:
        if teleport is None:
            raise
        # The cold-chunk fixture measures the load fence, not a walking route.
        stand = _door_approach_spot(door, initial)
        teleport(stand[0], stand[1], stand[2])
        probe.call("minecraft_wait_ticks", {"ticks": 20})
        teleported = True
    probe.call("minecraft_wait_for_loaded_block", {
        **position, "timeout_seconds": min(DOOR_LOADED_TIMEOUT, probe.remaining()),
    })
    current = probe.call("minecraft_read_block", position)
    if current.get("block_id") != door["block_id"]:
        raise RuntimeError("house entrance changed before ordinary use")
    facing = current["properties"]["facing"]
    if current["properties"].get("open") != "true":
        face = {"north": "south", "south": "north", "east": "west", "west": "east"}[facing]
        probe.call("minecraft_look_at_block", {**position, "face": face})
        probe.call("minecraft_use_item_on", {**position, "face": face, "hand": "main_hand"})
    for offset, half in ((0, "lower"), (1, "upper")):
        probe.call("minecraft_wait_for_block_state", {
            **position, "y": position["y"] + offset, "block_id": door["block_id"],
            "properties": {"half": half, "open": "true"}, "timeout_seconds": 10.0,
        })
    shot = capture_target(probe, artifact, label, target, return_to_start=False)
    shot["observer_exterior"] = _walk_outside_house(probe, building, position, facing, target)
    shot["observer_teleported"] = teleported
    if teleported and teleport is not None:
        teleport(initial["x"], initial["y"], initial["z"])
        probe.wait(lambda state: _observer_state_horizontal(state, initial),
                   "house_capture_teleport_restored", timeout_seconds=probe.remaining(limit=OBSERVER_MOVE_TIMEOUT))
    else:
        destination = {axis: math.floor(initial[axis]) for axis in ("x", "y", "z")}
        _walk_house_route(probe, destination)
        player = probe.observe()["player"]
        if (math.hypot(player["x"] - destination["x"] - 0.5, player["z"] - destination["z"] - 0.5) > 1.5
                or abs(player["y"] - initial["y"]) > 1.25):
            raise RuntimeError(f"house observer did not return to {destination}: {player}")
    return shot


BABY_AIM_ATTEMPTS = 10
BABY_TELEPORT_SIDES = ((1.5, 0.0), (-1.5, 0.0), (0.0, 1.5), (0.0, -1.5))


class _BabyLeftView(RuntimeError):
    """The newborn left the client-visible set between listing and capture.

    Run 20261124T232341 aborted the whole gate after 947 s on this: the baby was
    listed, walked out of view, and the capture refused. The caller re-lists on a
    later snapshot, bounded by BABY_CAPTURE_ATTEMPTS and the sprint deadline.
    """


def _aim(probe: ProbeSteps, target: tuple[float, float, float]) -> dict[str, Any]:
    player = probe.observe()["player"]
    dx, dy, dz = target[0] - player["x"], target[1] - (player["y"] + 1.62), target[2] - player["z"]
    probe.call("minecraft_look", {
        "yaw_deg": int(round(math.degrees(math.atan2(-dx, dz)))),
        "pitch_deg": int(round(-math.degrees(math.atan2(dy, math.hypot(dx, dz))))),
    })
    return probe.observe().get("target") or {}


def _approach_timeout(probe: ProbeSteps) -> float:
    """One approach may not eat the rest of the scenario deadline."""
    try:
        remaining = float(probe.remaining())
    except (AttributeError, TypeError, ValueError):
        return 120.0
    return min(120.0, remaining)


Teleport = Callable[[float, float, float], None]


def _aim_at_baby(probe: ProbeSteps, entity: dict[str, Any],
                 teleport: Teleport | None) -> tuple[dict[str, Any], bool]:
    """Aim the crosshair at the baby; True when the observer had to be teleported to it.

    A baby walks on, and a wall can stand between it and the observer, so each
    attempt approaches it again and re-reads where it is now. The newborn
    stays in its parents' house, which the walking observer may not be able to
    reach (seed 24: the house stands across a cliff from the village): an
    approach that stops out of reach moves the creative observer to the baby
    through the server console, as the fixture does for other unreachable
    observation points."""
    observed: dict[str, Any] = {}
    teleported = False
    teleports = 0
    for _ in range(BABY_AIM_ATTEMPTS):
        try:
            reply = probe.call("minecraft_approach_entity",
                               {"entity_id": entity["entity_id"],
                                "timeout_seconds": _approach_timeout(probe)})
        except RuntimeError as error:
            # A walking baby can leave the client's received set mid-approach
            # (20261124T035536: "entity identity left client-visible state while
            # approaching"). Re-read the census and approach again; an identity
            # that is genuinely gone trips the visibility check below.
            # Run 20261125T040502 refused with the same class of error in another
            # wording ("entity is not client-visible"), so both wordings retry.
            text = str(error)
            if "left client-visible state" not in text and "not client-visible" not in text:
                raise
            probe.call("minecraft_wait_ticks", {"ticks": 10})
            seen = entity_census(probe, "minecraft:villager")
            current = next((e for e in seen.get("entities", [])
                           if e.get("entity_uuid") == entity["entity_uuid"]), None)
            if current is None or current.get("received_baby") is not True:
                raise _BabyLeftView("baby left the client-visible set while approaching") from error
            entity = current
            continue
        seen = entity_census(probe, "minecraft:villager")
        current = next((e for e in seen.get("entities", [])
                        if e.get("entity_uuid") == entity["entity_uuid"]), None)
        if current is None or current.get("received_baby") is not True:
            raise _BabyLeftView("baby left the client-visible set before its capture")
        if reply.get("in_reach") is False and teleport is not None:
            # The newborn stays inside its parents' house: put the observer
            # beside it, never on its own cell. Aiming from the baby's feet
            # inside a wall lands on the floor and aborts the whole gate
            # (20261124T205323 hit minecraft:cobblestone at 120,71,-274). One
            # side per attempt, so a wall on one side is retried on the next.
            dx, dz = BABY_TELEPORT_SIDES[teleports % len(BABY_TELEPORT_SIDES)]
            teleport(current["x"] + dx, current["y"], current["z"] + dz)
            probe.call("minecraft_wait_ticks", {"ticks": 20})
            teleported = True
            teleports += 1
            continue
        observed = _aim(probe, (current["x"], current["y"] + 0.5, current["z"]))
        if observed.get("type") == "entity" and observed.get("entity_uuid") == entity["entity_uuid"]:
            return observed, teleported
        if teleport is not None:
            # An approach can be in interaction range while a wall still blocks
            # the raycast. Advance to the next side instead of repeating the same
            # occluded view; the next attempt must prove the same baby's UUID.
            dx, dz = BABY_TELEPORT_SIDES[teleports % len(BABY_TELEPORT_SIDES)]
            teleport(current["x"] + dx, current["y"], current["z"] + dz)
            probe.call("minecraft_wait_ticks", {"ticks": 20})
            teleported = True
            teleports += 1
    # Not fatal: the baby is behind a wall, under a roof or walked away; the caller
    # re-lists it on the next snapshot (bounded by BABY_CAPTURE_ATTEMPTS).
    raise _BabyLeftView(
        f"baby occluded or out of reach: {entity['entity_uuid']}: {observed}")


BUILDING_AIM_CANDIDATES = 8
BUILDING_AIM_RETRIES = 5


def _solid_targets_by_distance(solid: list[dict[str, Any]],
                               player: dict[str, Any]) -> list[tuple[float, float, float]]:
    """Centres of the received solid blocks, nearest the observer's eye first."""
    eye = (player["x"], player["y"] + 1.62, player["z"])
    centres = [tuple(block[axis] + 0.5 for axis in ("x", "y", "z")) for block in solid]
    return sorted(centres, key=lambda c: sum((c[i] - eye[i]) ** 2 for i in range(3)))


def capture_baby(probe: ProbeSteps, artifact: Path, baby: dict[str, Any], advanced: int,
                 teleport: Teleport) -> tuple[dict[str, Any] | None, str | None]:
    """Capture the newborn, or name why it was not captured this snapshot.

    A baby that walked out of the client's view is not a gate failure (run
    20261124T232341 aborted on it after 947 s): the caller re-lists on the next
    snapshot and stops after `BABY_CAPTURE_ATTEMPTS`.
    """
    target = (baby["x"], baby["y"] + 0.5, baby["z"])
    try:
        return {"sprint_ticks": advanced, "entity": baby,
                "screenshot": capture_target(
                    probe, artifact, f"civilization-births-{advanced:06d}", target,
                    entity=baby, teleport=teleport)}, None
    except _BabyLeftView as error:
        return None, str(error)


def capture_target(probe: ProbeSteps, artifact: Path, label: str,
                   target: tuple[float, float, float], *,
                   entity: dict[str, Any] | None = None,
                   building: dict[str, Any] | None = None,
                   solid: list[dict[str, Any]] | None = None,
                   teleport: Teleport | None = None,
                   return_to_start: bool = True) -> dict[str, Any]:
    probe.call("minecraft_close_screen", {})
    initial = probe.observe()["player"]
    teleported = False
    if entity:
        try:
            observed, teleported = _aim_at_baby(probe, entity, teleport)
        except _BabyLeftView:
            if teleport is not None:
                # Both a refused walk and a missed teleport-side aim can leave
                # the observer away from the chunks the next evidence reads use.
                teleport(initial["x"], initial["y"], initial["z"])
                probe.wait(
                    lambda state: (player := state.get("player")) is not None
                    and all(abs(player[axis] - initial[axis]) < 1.0 for axis in ("x", "z")),
                    "baby_capture_observer_returned", timeout_seconds=OBSERVER_MOVE_TIMEOUT,
                )
            raise
    else:
        destination = [math.floor(value) for value in target]
        if building:
            low, high = building["min"], building["max"]
            remote = max(abs(coord - initial[axis]) for coord, axis in (
                (low[0], "x"), (high[0], "x"), (low[2], "z"), (high[2], "z"))) > 48
            if remote and teleport is not None:
                # A block scan reads only the chunks the client has loaded: from
                # the bell a certified farm 110 blocks out is not loaded, and the
                # scan aborts the whole gate ("client chunk is not loaded at
                # 77, 66, -320", run 20261124T192024). Move the creative
                # observer beside the building first, bounded like the scan's
                # own move in building_blocks.
                beside = {"x": low[0] - OBSERVER_STAND_MARGIN
                          if initial["x"] <= (low[0] + high[0]) / 2 else high[0] + OBSERVER_STAND_MARGIN,
                          "y": high[1] + 3, "z": (low[2] + high[2]) / 2}
                teleport(beside["x"], beside["y"], beside["z"])
                teleported = True
                if not move_observer(probe, beside):
                    raise RuntimeError(
                        f"remote building observer did not arrive at {beside}; refusing to scan unloaded faces")
            faces = ((low[0] - 1, low[0] - 1, low[2], high[2]),
                     (high[0] + 1, high[0] + 1, low[2], high[2]),
                     (low[0], high[0], low[2] - 1, low[2] - 1),
                     (low[0], high[0], high[2] + 1, high[2] + 1))
            blocks = []
            for min_x, max_x, min_z, max_z in faces:
                bounds = {"min_x": min_x, "max_x": max_x,
                          "min_y": low[1] - 2, "max_y": high[1] + 2,
                          "min_z": min_z, "max_z": max_z, "max_blocks": 4096}
                face_lo = [min_x, bounds["min_y"], min_z]
                face_hi = [max_x, bounds["max_y"], max_z]
                _wait_scan_loaded(probe, face_lo, face_hi)
                offset = 0
                while True:
                    try:
                        scan = probe.call("minecraft_scan_blocks", {**bounds, "offset": offset})
                    except RuntimeError as error:
                        if "client chunk is not loaded" not in str(error):
                            raise
                        # A face can straddle chunks or lose coverage after the
                        # first wait. Re-fence this exact face, including the west
                        # x=low-1 / north z=low-1 cells, before one bounded retry.
                        _wait_scan_loaded(probe, face_lo, face_hi)
                        scan = probe.call("minecraft_scan_blocks", {**bounds, "offset": offset})
                    blocks.extend(scan.get("blocks", []))
                    if not scan.get("truncated"):
                        break
                    following = scan.get("next_offset")
                    if not isinstance(following, int) or following <= offset:
                        raise RuntimeError("observer perimeter scan pagination did not advance")
                    offset = following
            destination = building_observer_stand(blocks, building, target[1], initial)
        try:
            probe.call("minecraft_navigate_to_block", {
                "x": destination[0], "y": destination[1], "z": destination[2],
                "timeout_seconds": 120.0,
            })
        except RuntimeError as error:
            # A building the walking observer cannot reach (seed 24, run
            # m8v6480s: "target is unreachable from the current loaded client
            # position") is observed from where the creative observer is
            # moved through the server console, and moved back afterwards.
            if teleport is None or "unreachable" not in str(error):
                raise
            teleport(destination[0] + 0.5, destination[1], destination[2] + 0.5)
            probe.call("minecraft_wait_ticks", {"ticks": 20})
            teleported = True
        observed = _aim(probe, target)
        if building:
            def inside(seen: dict[str, Any]) -> bool:
                return seen.get("type") == "block" and all(
                    building["min"][i] <= seen.get(axis, building["min"][i] - 1) <= building["max"][i]
                    for i, axis in enumerate(("x", "y", "z")))
            visible = inside(observed)
            for _ in range(BUILDING_AIM_RETRIES):
                if visible or not solid:
                    break
                # A sparse building (a Lumber camp) can leave its solid block
                # beyond the observer's reach or behind a fence: try the
                # received solid blocks nearest the observer's eye in turn.
                eye = probe.observe()["player"]
                for candidate in _solid_targets_by_distance(solid, eye)[:BUILDING_AIM_CANDIDATES]:
                    observed = _aim(probe, candidate)
                    if inside(observed):
                        visible = True
                        break
                if visible or observed.get("type") != "entity":
                    break
                # A resident walking through the line of sight (seed 24, run
                # chswt0i9: a villager at the Lumber camp) is not a wall: let
                # it pass and aim again.
                probe.call("minecraft_wait_ticks", {"ticks": 40})
        else:
            visible = observed.get("type") == "block" and all(
                observed.get(axis) == math.floor(target[i]) for i, axis in enumerate(("x", "y", "z")))
        if not visible:
            raise RuntimeError(f"milestone target is occluded or out of reach: {label}: {observed}")
    shot = native_client.capture(probe.client, artifact, label)
    shot["observed_target"] = observed
    shot["observer_teleported"] = teleported
    if not return_to_start:
        return shot
    if teleported and teleport is not None:
        teleport(initial["x"], initial["y"], initial["z"])
        probe.call("minecraft_wait_ticks", {"ticks": 20})
        return shot
    try:
        probe.call("minecraft_navigate_to_block", {
            "x": math.floor(initial["x"]), "y": math.floor(initial["y"]), "z": math.floor(initial["z"]),
            "timeout_seconds": 120.0,
        })
    except RuntimeError as error:
        # Run 20261125T011226 aborted on the walk back ("target is unreachable
        # from the current loaded client position"). The observer's position only
        # loads what the next capture reads, so a refused walk back is moved by
        # the console when a teleport exists, and otherwise left for the next
        # capture to navigate from.
        if "unreachable" not in str(error):
            raise
        if teleport is not None:
            teleport(initial["x"], initial["y"], initial["z"])
            probe.call("minecraft_wait_ticks", {"ticks": 20})
    return shot


def inventory_totals(state: dict[str, Any]) -> dict[str, int]:
    result: dict[str, int] = {}
    for row in state.get("inventory", []):
        item = row.get("item_id")
        if item in FOUNDING_STOCK:
            result[item] = result.get(item, 0) + int(row.get("count") or 0)
    return result


def storage_bounds(chest: tuple[int, int, int], blocks: list[dict[str, Any]],
                   buildings: list[dict[str, Any]]) -> tuple[list[int], list[int]] | None:
    x, y, z = chest
    cells = {(block["x"], block["y"], block["z"]): block for block in blocks}
    for floor in range(y - 1, y - 5, -1):
        for x0 in range(x - 2, x + 1):
            for z0 in range(z - 2, z + 1):
                low, high = [x0, floor, z0], [x0 + 2, max(floor + 3, y), z0 + 2]
                if any(all(low[i] <= b["max"][i] and b["min"][i] <= high[i]
                           for i in range(3)) for b in buildings):
                    continue
                if all((cell := cells.get((bx, floor, bz))) is not None
                       and not cell.get("collision_empty", True)
                       for bx in range(x0, x0 + 3) for bz in range(z0, z0 + 3)):
                    return low, high
    return None


def fund(probe: ProbeSteps, detail: dict[str, Any], server: Any,
         chest: tuple[int, int, int]) -> None:
    x, y, z = chest
    lines = village._recent_chat(village._send(probe, "settlement building list"), 20)
    buildings = village._listed_buildings(lines)
    if not any(b["kind"] == "storage" and all(b["min"][i] <= chest[i] <= b["max"][i]
                                                for i in range(3)) for b in buildings):
        scan = probe.call("minecraft_scan_blocks", {
            "min_x": x - 2, "max_x": x + 2, "min_y": y - 4, "max_y": y - 1,
            "min_z": z - 2, "max_z": z + 2,
        })
        bounds = storage_bounds(chest, scan.get("blocks", []), buildings)
        if bounds is None:
            raise RuntimeError("no non-overlapping solid 3x3 storage floor under the founding chest")
        low, high = bounds
        detail["storage_certification_bounds"] = [low, high]
        command = "settlement building certify storage " + " ".join(str(v) for v in (*low, *high))
        detail["certify_chat"] = village._recent_chat(village._send(probe, command), 20)
        lines = village._recent_chat(village._send(probe, "settlement building list"), 20)
        buildings = village._listed_buildings(lines)
    probe.check("founding_chest_certified", any(
        b["kind"] == "storage" and all(b["min"][i] <= chest[i] <= b["max"][i]
                                       for i in range(3)) for b in buildings))
    detail["certified_buildings_before_stock"] = buildings
    # Publish the adoption verdict before its assertion: a refusal here ends
    # the scene before any of the later construction milestones can run.
    adopted_houses = [b for b in buildings if b["kind"] == "house"]
    detail["adopted_houses_certified"] = {
        "count": len(adopted_houses),
        "houses": [{"id": b["id"], "min": b["min"], "max": b["max"]} for b in adopted_houses],
        "observed": "certified_buildings_before_stock at claim, before any founding stock",
    }
    certified = bool(adopted_houses)
    detail.setdefault("verdicts", {})["adopted_houses_certified"] = certified
    probe.check("adopted_houses_at_claim", certified)
    detail["founding_grants"] = dict(FOUNDING_STOCK)
    for item, count in FOUNDING_STOCK.items():
        command = f"give {village.USERNAME} {item} {count}"
        probe.report["fixture_commands"].append("console: " + command)
        item_merge._console(server, command)
    before = probe.wait(lambda state: all(inventory_totals(state).get(item, 0) >= count
                                          for item, count in FOUNDING_STOCK.items()),
                        "founding_grants_received")
    detail["player_inventory_before_transfer"] = inventory_totals(before)
    village._open_chest(probe, chest)
    opened = probe.observe()
    container = opened["container"]
    storage_slots = int(container["slot_count"]) - 36
    detail["chest_before_transfer"] = village._chest_totals({
        int(row["slot"]): row for row in container["slots"]
        if int(row["slot"]) < storage_slots
    })
    detail["transfer_attempts"] = []
    for row in list(container["slots"]):
        if int(row["slot"]) >= storage_slots and row.get("item_id") in FOUNDING_STOCK:
            probe.call("minecraft_quick_move_container_slot", {"slot": int(row["slot"])})
            detail["transfer_attempts"].append({"slot": row["slot"], "item_id": row["item_id"], "count": row["count"]})
            probe.wait(lambda state: all(int(s.get("slot", -1)) != int(row["slot"])
                                         or s.get("item_id") != row["item_id"]
                                         for s in (state.get("container") or {}).get("slots", [])),
                       f"founding_transfer_slot_{row['slot']}")
    after = probe.observe()
    detail["player_inventory_after_transfer"] = inventory_totals(after)
    detail["chest_after_transfer"] = village._chest_totals({
        int(row["slot"]): row for row in after["container"]["slots"]
        if int(row["slot"]) < storage_slots
    })
    probe.call("minecraft_close_screen", {})

def _observer_horizontal(probe: ProbeSteps, destination: dict[str, float]) -> bool:
    try:
        player = probe.observe().get("player") or {}
        return all(abs(float(player[axis]) - float(destination[axis])) < 1.0 for axis in ("x", "z"))
    except Exception:
        return False


def _observer_state_horizontal(state: dict[str, Any], destination: dict[str, float]) -> bool:
    player = state.get("player") or {}
    try:
        return all(abs(float(player[axis]) - float(destination[axis])) < 1.0 for axis in ("x", "z"))
    except (KeyError, TypeError, ValueError):
        return False


def move_observer(probe: ProbeSteps, destination: dict[str, float]) -> bool:
    """Wait, bounded, for a console `tp` to land the observer at `destination`.

    Only the horizontal position is compared: a teleport to a point above a site
    lands the player on whatever ground the server picks, so an exact `y` is not
    a property of a successful move (`hi[1] + 3` over a farm leaves the observer
    on the field). A move that does not land - a refused teleport, or a client
    still holding a screen - costs at most `OBSERVER_MOVE_TIMEOUT`, never the
    rest of the scenario: the observer position only loads the chunks the scan
    reads, so a failed move must not hide a milestone. Run 20261124T170423 spent
    its last 1 h 45 min in the unbounded wait while the observed house completed
    at server tick 99 816. `probe.wait` passes the remaining bounded budget to
    each MCP state-change call; `minecraft_wait_ticks` has no timeout argument.
    """
    try:
        timeout = probe.remaining(limit=OBSERVER_MOVE_TIMEOUT)
        probe.wait(lambda state: _observer_state_horizontal(state, destination),
                   "observer_move_arrived", outside_play=True,
                   timeout_seconds=timeout, record=False)
        return True
    except Exception:
        return _observer_horizontal(probe, destination)


def _wait_scan_loaded(probe: ProbeSteps, lo: list[int], hi: list[int]) -> None:
    """Wait, event-driven, until the client holds every chunk the scan will read.

    `minecraft_wait_for_loaded_block` blocks on the client's own chunk event; it
    is the same wait the remote branch always used, now applied to local scans
    too, because locality is about the observer's distance, not about whether the
    client has streamed the chunk yet.
    """
    for x in range(lo[0] // 16, hi[0] // 16 + 1):
        for z in range(lo[2] // 16, hi[2] // 16 + 1):
            probe.call("minecraft_wait_for_loaded_block", {
                "x": max(lo[0], x * 16), "y": lo[1], "z": max(lo[2], z * 16),
                "timeout_seconds": min(120.0, probe.remaining()),
            })


@contextmanager
def _observe_building(probe: ProbeSteps, lo: list[int], hi: list[int], server: Any,
                      diagnostic: dict[str, Any] | None = None):
    """Keep the observer near a footprint until its client and server reads finish."""
    initial = probe.observe()["player"]
    remote = max(abs(coord - initial[axis]) for coord, axis in (
        (lo[0], "x"), (hi[0], "x"), (lo[2], "z"), (hi[2], "z"))) > 48
    moved = None
    coverage = {"observer_teleported": remote, "observer_moved": moved}
    try:
        if remote:
            # A menu holds the observer where it stands; land outside the footprint
            # so a read does not change the world under observation (e.g. crops).
            probe.call("minecraft_close_screen", {})
            destination = {"x": lo[0] - OBSERVER_STAND_MARGIN if initial["x"] <= (lo[0] + hi[0]) / 2
                           else hi[0] + OBSERVER_STAND_MARGIN,
                           "y": hi[1] + 3, "z": (lo[2] + hi[2]) / 2}
            command = f"tp {village.USERNAME} {destination['x']} {destination['y']} {destination['z']}"
            trace = None
            if diagnostic is not None and diagnostic["armed"]:
                diagnostic["armed"] = False
                trace = {"command": command, "initial_player": {key: initial.get(key) for key in ("x", "y", "z", "corrections")}, "destination": destination,
                         "footprint": {"min": lo, "max": hi}, "submission": "not submitted",
                         "loaded_block_fence": "skipped: observer has not arrived"}
                diagnostic["detail"]["first_post_sprint_remote_observer"] = trace
                try:
                    trace["server_log_offset"] = diagnostic["server_log"].stat().st_size
                except OSError as error:
                    trace["server_log_error"] = str(error)
            item_merge._console(server, command)
            if trace is not None:
                trace["submission"] = "written and flushed"
            moved = move_observer(probe, destination)
            if trace is not None:
                trace["arrival"] = "observed" if moved else "not observed before move wait ended"
                try:
                    player = probe.observe().get("player") or {}
                    trace["player_after_wait"] = {key: player.get(key) for key in ("x", "y", "z", "corrections")}
                except Exception as error:
                    trace["player_after_wait_error"] = str(error)
                if "server_log_offset" in trace:
                    try:
                        with diagnostic["server_log"].open("rb") as log:
                            log.seek(trace["server_log_offset"])
                            trace["console_responses"] = [
                                line for raw in log
                                if (f"Teleported {village.USERNAME} " in (line := raw.decode(errors="replace").rstrip("\r\n"))
                                    or "Command failed:" in line)]
                        if not trace["console_responses"]:
                            trace["console_response_status"] = "none observed by end of move wait"
                    except OSError as error:
                        trace["server_log_error"] = str(error)
            if not moved:
                raise RuntimeError(
                    f"remote building observer did not arrive at {destination}; refusing to scan unloaded building")
        # Even a local scan can reach chunks the client is still streaming.
        if remote and trace is not None:
            trace["loaded_block_fence"] = "attempted"
        _wait_scan_loaded(probe, lo, hi)
        if remote and trace is not None:
            trace["loaded_block_fence"] = "passed"
        yield coverage
    finally:
        if remote:
            item_merge._console(server, f"tp {village.USERNAME} {initial['x']} {initial['y']} {initial['z']}")
            returned = move_observer(probe, initial)
            coverage["observer_moved"] = returned if moved is None else moved and returned
            probe.call("minecraft_wait_for_loaded_block", {
                **{axis: math.floor(initial[axis]) for axis in ("x", "y", "z")},
                "timeout_seconds": min(120.0, probe.remaining()),
            })
            probe.call("minecraft_close_screen", {})


def building_blocks(probe: ProbeSteps, lines: list[str], server: Any,
                    diagnostic: dict[str, Any] | None = None) -> list[dict[str, Any]]:
    evidence = []
    for building in village._listed_buildings(lines)[:30]:
        if building["natural"]:
            continue
        lo, hi = building["min"], building["max"]
        volume = (hi[0] - lo[0] + 1) * (hi[1] - lo[1] + 1) * (hi[2] - lo[2] + 1)
        if volume > 4096:
            evidence.append({"building": building, "skipped": "scan volume exceeds 4096"})
            continue
        with _observe_building(probe, lo, hi, server, diagnostic) as coverage:
            scan = probe.call("minecraft_scan_blocks", {
                "min_x": lo[0], "min_y": lo[1], "min_z": lo[2],
                "max_x": hi[0], "max_y": hi[1], "max_z": hi[2],
            })
        relevant = [block for block in scan.get("blocks", [])
                    if str(block.get("block_id", "")).endswith(("_bed", "_door", ":furnace", ":blast_furnace"))
                    or (building["kind"] == "farmer" and block.get("block_id") == "minecraft:wheat")]
        evidence.append({"building": building, "blocks": relevant, "truncated": scan.get("truncated", False),
                         "solid": [block for block in scan.get("blocks", [])
                                   if block.get("is_air") is False and block.get("collision_empty") is False],
                         **coverage})
    return evidence


def _first_farm_evidence(
    blocks: list[dict[str, Any]], baseline: set[int],
    projects: list[dict[str, Any]], blueprints: dict[str, dict[str, Any]],
) -> dict[str, Any] | None:
    for evidence in blocks:
        building = evidence["building"]
        if building["kind"] != "farmer" or building["level"] != 1:
            continue
        project = completed_project(building, baseline, projects, blueprints)
        if project is None or project["blueprint"] != "farm":
            continue
        # Count only wheat in one legal placement of this exact authored Farm.
        # These are the seed-consuming cells, not pre-existing crops nearby.
        received = {(b["x"], b["y"], b["z"]) for b in evidence.get("blocks", [])
                    if b["block_id"] == "minecraft:wheat"}
        matches = (
            [at for at, block, _, _ in placement["cells"] if block == "minecraft:wheat" and at in received]
            for placement in village._blueprint_placements(building, blueprints["farm"], project["origin"])
        )
        return {"building": building, "project": project, "wheat": max(matches, key=len)}
    return None


def workstation_blocks(probe: ProbeSteps, chest: tuple[int, int, int]) -> list[dict[str, Any]]:
    """Observe the bounded outdoor placement columns, without inferring ownership."""
    found = []
    x, y, z = chest
    radius = 5
    # Arrival does not imply the columns have streamed back in, particularly
    # when the bank straddles a chunk edge.
    _wait_scan_loaded(probe, [x - radius, y - 8, z - radius], [x + radius, y + 12, z + radius])
    for distance in range(2, radius + 1):
        for dx, dz in ((distance, 0), (-distance, 0), (0, distance), (0, -distance)):
            scan = probe.call("minecraft_scan_blocks", {
                "min_x": x + dx, "max_x": x + dx, "min_z": z + dz, "max_z": z + dz,
                "min_y": y - 8, "max_y": y + 12,
            })
            found.extend(block for block in scan.get("blocks", [])
                         if block.get("block_id") == "minecraft:furnace")
    return found


def capture_iron_menu(probe: ProbeSteps, server: Any,
                      read_container: Callable[[tuple[int, int, int]], dict[str, int]],
                      artifact: Path, pos: tuple[int, int, int], advanced: int) -> dict[str, Any] | None:
    """Open the actual furnace as the player and capture its observed output slot.

    Residents collect furnace output, so the simulation is held from a fresh
    output read until the menu is captured. An ingot collected before the hold
    returns None and leaves the milestone to a later observation.
    """
    x, y, z = pos
    item_merge._console(server, "tick freeze")
    try:
        # One ordered console: this read follows the freeze.
        if read_container(pos).get("minecraft:iron_ingot", 0) <= 0:
            return None
        probe.call("minecraft_close_screen", {})
        probe.call("minecraft_set_hotbar_slot", {"slot": 8})
        probe.call("minecraft_use_item_on", {"x": x, "y": y, "z": z, "face": "up", "hand": "main_hand"})
        state = probe.wait(
            lambda s: (s.get("container") or {}).get("container_id", 0) != 0
            and (s.get("container") or {}).get("menu_class") == "net.minecraft.world.inventory.FurnaceMenu"
            and any(slot.get("slot") == 2 and slot.get("item_id") == "minecraft:iron_ingot"
                    and slot.get("count", 0) > 0 for slot in (s.get("container") or {}).get("slots", [])),
            "furnace_iron_output_visible", timeout_seconds=15.0,
        )
        shot = native_client.capture(probe.client, artifact, f"civilization-iron-{advanced:06d}")
        probe.call("minecraft_close_screen", {})
        return {"screenshot": shot, "container": state["container"]}
    finally:
        item_merge._console(server, "tick unfreeze")


def standable_height(blocks: list[dict[str, Any]], player_y: float) -> int | None:
    cells = {int(block["y"]): block for block in blocks}
    base = math.floor(player_y)
    heights = [y for y in range(base - 11, base + 13)
               if y - 1 in cells and y in cells and y + 1 in cells
               and not cells[y - 1].get("collision_empty", True)
               and cells[y].get("collision_empty", False)
               and cells[y + 1].get("collision_empty", False)
               and (cells[y].get("fluid") or {}).get("empty", False)]
    return min(heights, key=lambda h: abs(h - player_y)) if heights else None


def building_aim_point(building: dict[str, Any], solid: list[dict[str, Any]]) -> tuple[float, float, float]:
    """The centre of the received solid block nearest the building's centre: a sparse
    building (a Lumber camp is mostly fence, logs and a barrel) has air at its volume's
    centre, where no crosshair raycast can land."""
    centre = tuple((building["min"][i] + building["max"][i] + 1) / 2 for i in range(3))
    if not solid:
        return centre
    nearest = min(solid, key=lambda b: sum((b[axis] + 0.5 - centre[i]) ** 2
                                          for i, axis in enumerate(("x", "y", "z"))))
    return tuple(nearest[axis] + 0.5 for axis in ("x", "y", "z"))


def building_observer_stand(blocks: list[dict[str, Any]], building: dict[str, Any],
                            target_y: float, player: dict[str, Any]) -> tuple[int, int, int]:
    """Choose one received exterior standpoint, not a route through a sealed room."""
    low, high = building["min"], building["max"]
    columns: dict[tuple[int, int], list[dict[str, Any]]] = {}
    for block in blocks:
        columns.setdefault((block["x"], block["z"]), []).append(block)
    best = None
    for (x, z), column in columns.items():
        on_face = ((x in (low[0] - 1, high[0] + 1) and low[2] <= z <= high[2])
                   or (z in (low[2] - 1, high[2] + 1) and low[0] <= x <= high[0]))
        if not on_face:
            continue
        height = standable_height(column, target_y)
        if height is None or not low[1] <= height + 1.62 <= high[1] + 1:
            continue
        distance = ((x + 0.5 - player["x"]) ** 2 + (height - player["y"]) ** 2
                    + (z + 0.5 - player["z"]) ** 2)
        rank = (distance, x, height, z)
        if best is None or rank < best:
            best = rank
    if best is None:
        raise RuntimeError("building capture has no received supported standing cell")
    return best[1:]


def walk_to_village(probe: ProbeSteps, detail: dict[str, Any]) -> dict[str, Any]:
    """Walk bounded, terrain-sampled local waypoints; retain every refused route."""
    target = village.VILLAGE_CENTER
    deadline = time.monotonic() + 600
    detail["approach_legs"] = []
    while time.monotonic() < deadline:
        state = probe.observe()
        player = state["player"]
        px, py, pz = float(player["x"]), float(player["y"]), float(player["z"])
        dx, dz = target[0] - px, target[2] - pz
        distance = math.hypot(dx, dz)
        if distance < 6:
            return state
        length = min(12.0, distance)
        wx, wz = px + dx / distance * length, pz + dz / distance * length
        candidates = [(wx, wz), (wx - dz / distance * 6, wz + dx / distance * 6),
                      (wx + dz / distance * 6, wz - dx / distance * 6)]
        advanced = False
        for cx, cz in candidates:
            x, z = math.floor(cx), math.floor(cz)
            y = _waypoint_height(probe, x, z, py)
            if y is None:
                detail["approach_legs"].append({"column": [x, z], "error": "no loaded dry standable cell"})
                continue
            leg = {"target": [x, y, z]}
            detail["approach_legs"].append(leg)
            try:
                leg["result"] = probe.call("minecraft_navigate_to_block",
                                           {"x": x, "y": y, "z": z, "timeout_seconds": 90.0})
                advanced = True
                break
            except RuntimeError as exc:
                leg["error"] = str(exc)
        if not advanced:
            raise RuntimeError(f"on-foot approach blocked near {[px, py, pz]}; all three sampled routes refused")
    raise TimeoutError("on-foot approach exceeded 600 seconds")


def storage_replay_scenario(probe: ProbeSteps, detail: dict[str, Any], artifact: Path,
                            server: Any, server_log: Path) -> None:
    """Drive the retained original Storage project, without creating a replacement fixture."""
    target = [96, 66, -158]
    evidence: dict[str, Any] = {
        "source": "retained seed-24 world at the first historical Storage recovery",
        "target_origin": target,
        "bound_ticks": 3560,
        "timed_control": "NoAI for 2960 real on-shift ticks, then the historical long-route start",
        "observations": [],
    }
    detail["storage_replay"] = evidence
    output = artifact / "storage-worksite-replay.json"

    def save() -> None:
        output.write_text(json.dumps(evidence, indent=2) + "\n")

    # Freeze before setup so admission cannot outrun the timed fixture. NoAI and
    # teleport mutate only the real retained builder; no route is synthesized.
    probe.fixture("tick freeze")
    probe.fixture("tp @s 101.5 76 -193.0")
    before = next((p for p in village._project_progress(village._project_status(probe))
                   if p.get("blueprint") == "storage"
                   and list(p.get("origin") or []) == target), None)
    evidence["initial_project"] = before
    evidence["before_hold"] = before
    if before is None or before.get("builder") in (None, "", "unbound"):
        probe.check("storage_replay_original_present", False)
        save()
        raise RuntimeError("retained replay has no bound original Storage builder before the timed hold")
    evidence["builder_name"] = before["builder"]
    # Assignment timing and replay-time profession changes can select a
    # different resident. Query the six original-world residents by stable UUID,
    # visit each live position, and match the presented custom-name metadata to
    # the project UI. Custom Builder is projected as Mason in NBT, so profession
    # cannot identify the binding.
    resident_uuids = (
        "12939df5-e2f9-8f90-58e3-633b775db4b9",
        "24360612-6a38-1451-9818-4126af44d4bc",
        "49efa776-392a-f0e3-40e4-3783ef93cbc2",
        "4fc179ac-64e2-4f77-aa43-64e2b7119e74",
        "63c408b1-cd3f-7e58-72ae-41317235751d",
        "ae78032a-1a51-dc4d-341f-3c2f947afe8c",
    )
    evidence["resident_scans"] = []
    builder_uuid = None
    setup_ticks = 0
    for index, resident_uuid in enumerate(resident_uuids):
        lines = village._recent_chat(
            village._send(probe, f"data get entity {resident_uuid} Pos"), 20)
        scan: dict[str, Any] = {"uuid": resident_uuid, "pos_response": lines}
        evidence["resident_scans"].append(scan)
        pos_line = next((line for line in lines if "entity data: [" in line), None)
        if pos_line is None:
            continue
        match = re.search(r"entity data: \[([^]]+)\]", pos_line)
        if match is None:
            continue
        x, y, z = (float(token.strip().removesuffix("d"))
                   for token in match.group(1).split(","))
        probe.fixture(f"tp @s {x} {y + 3} {z}")
        probe.fixture("tick unfreeze")
        probe.call("minecraft_wait_ticks", {"ticks": 5})
        probe.fixture("tick freeze")
        setup_ticks += 5
        native_client.capture(probe.client, artifact, f"storage-builder-scan-{index}")
        census = entity_census(probe, "minecraft:villager")
        entity = next((entry for entry in census.get("entities") or []
                       if entry.get("entity_uuid") == resident_uuid), None)
        label = (((entity or {}).get("received_metadata") or {}).get("2") or {}).get("value")
        scan["label"] = label
        if isinstance(label, str) and label.startswith(before["builder"] + " ·"):
            builder_uuid = resident_uuid
            evidence["builder_start"] = [x, y, z]
            break
    if builder_uuid is None:
        save()
        probe.check("storage_replay_original_present", False)
        raise RuntimeError("no live original resident matched the project builder's presented name")
    evidence["builder_uuid"] = builder_uuid
    evidence["setup_ticks"] = setup_ticks
    probe.fixture(f"data merge entity {builder_uuid} {{NoAI:1b}}")
    evidence["no_ai_on"] = village._recent_chat(
        village._send(probe, f"data get entity {builder_uuid} NoAI"), 20)
    if not any("entity data: 1b" in line for line in evidence["no_ai_on"]):
        save()
        probe.check("storage_replay_timed_fixture_valid", False)
        raise RuntimeError(f"NoAI did not hold the original builder: {evidence['no_ai_on']!r}")
    evidence["daytime_before_hold"] = village._recent_chat(
        village._send(probe, "time query daytime"), 20)
    save()

    probe.fixture("tick unfreeze")
    hold_ticks = 2960 - setup_ticks
    if hold_ticks < 0:
        raise RuntimeError(f"identity setup exceeded the timed hold: {setup_ticks}")
    evidence["hold_ticks"] = hold_ticks
    item_merge._sprint(server, server_log, hold_ticks, probe.remaining(limit=None))
    probe.fixture("tick freeze")
    held_log = server_log.read_text(errors="replace")
    held_recoveries = [line for line in held_log.splitlines()
                       if "settlement_construction_stalled" in line
                       and "origin=[96, 66, -158]" in line]
    held = next((p for p in village._project_progress(village._project_status(probe))
                 if p.get("blueprint") == "storage"
                 and list(p.get("origin") or []) == target), None)
    evidence["after_hold"] = held
    evidence["held_recoveries"] = held_recoveries
    evidence["daytime_after_hold"] = village._recent_chat(
        village._send(probe, "time query daytime"), 20)
    if held is None or held.get("done") != 0 or held.get("builder") != before["builder"] or held_recoveries:
        probe.check("storage_replay_timed_fixture_valid", False)
        save()
        raise RuntimeError(f"invalid 2960-tick NoAI hold: project={held!r}, recoveries={held_recoveries!r}")
    probe.check("storage_replay_timed_fixture_valid", True)

    # Tick 98014's recorded route began here. At the 3000-tick watch threshold
    # the real brain must commit a fresh route from this position; no path,
    # waypoint, target, or progress field is written by the fixture.
    probe.fixture(f"tp {builder_uuid} 120.5 72 -289.5")
    probe.fixture(f"data merge entity {builder_uuid} {{NoAI:0b}}")
    evidence["no_ai_off"] = village._recent_chat(
        village._send(probe, f"data get entity {builder_uuid} NoAI"), 20)
    evidence["restored_position"] = village._recent_chat(
        village._send(probe, f"data get entity {builder_uuid} Pos"), 20)
    restored = any("entity data:" in line and "120.5d" in line
                   and "72.0d" in line and "-289.5d" in line
                   for line in evidence["restored_position"])
    if not restored or not any("entity data: 0b" in line for line in evidence["no_ai_off"]):
        save()
        probe.check("storage_replay_timed_fixture_valid", False)
        raise RuntimeError("failed to restore the original builder's AI and historical route position")
    save()
    probe.fixture("tick unfreeze")
    initial: dict[str, Any] | None = None
    for advanced in range(0, 601, 20):
        log_text = server_log.read_text(errors="replace")
        recoveries = [line for line in log_text.splitlines()
                      if "settlement_construction_stalled" in line
                      and "blueprint=storage" in line
                      and "origin=[96, 66, -158]" in line
                      and 'cause="worksite_unreached"' in line]
        projects = village._project_progress(village._project_status(probe))
        original = next((p for p in projects
                         if p.get("blueprint") == "storage"
                         and list(p.get("origin") or []) == target), None)
        observation: dict[str, Any] = {
            "replay_ticks": advanced,
            "project": original,
            "visible_projects": projects,
            "worksite_recoveries": recoveries,
        }
        if advanced % 600 == 0:
            census = entity_census(probe, "minecraft:villager")
            observation["villagers"] = census.get("entities") or []
        evidence["observations"].append(observation)
        save()
        if initial is None:
            initial = original
            evidence["initial"] = original
            native_client.capture(probe.client, artifact, "storage-replay-initial")
            if original is None:
                probe.check("storage_replay_original_present", False)
                raise RuntimeError(
                    "retained replay has no visible original Storage [96,66,-158] project")
            probe.check("storage_replay_original_present", True)
        if recoveries:
            evidence["stop"] = {"reason": "original Storage worksite recovery", "at": advanced}
            save()
            probe.check("storage_replay_no_false_worksite_recovery", False)
            raise RuntimeError(
                "integrated replay released the original Storage builder at worksite_unreached")
        if original is None:
            evidence["stop"] = {"reason": "original Storage disappeared without observed work", "at": advanced}
            save()
            probe.check("storage_replay_original_retained_until_work", False)
            raise RuntimeError(
                "original Storage disappeared before the replay observed real work")
        if original.get("done", 0) > 0:
            evidence["stop"] = {"reason": "original Storage advanced beyond zero work", "at": advanced}
            evidence["final"] = original
            save()
            native_client.capture(probe.client, artifact, "storage-replay-progress")
            probe.check("storage_replay_no_false_worksite_recovery", True)
            probe.check("storage_replay_original_advanced", True)
            return
        if advanced < 600:
            item_merge._sprint(server, server_log, 20, probe.remaining(limit=None))
    evidence["stop"] = {"reason": "original Storage remained at zero work", "at": 600}
    save()
    probe.check("storage_replay_original_advanced", False)
    raise RuntimeError("original Storage remained at zero work through the 600-tick post-restore bound")


def scenario(probe: ProbeSteps, detail: dict[str, Any], artifact: Path, server: Any,
             server_log: Path, read_container: Callable[[tuple[int, int, int]], dict[str, int]],
             *, reply_log: StorageReplyLog | None = None, local_proxy: UnloadedEyeProxy | None = None,
             remote: bool = False, focused: str | None = None) -> None:
    spawn = probe.wait(lambda s: isinstance((s.get("player") or {}).get("x"), float), "player_present")
    detail["player_spawn"] = {key: spawn["player"].get(key) for key in ("x", "y", "z")}
    detail["spawn_entities"] = gated_census(probe)
    detail["census_coverage"] = "Every received client-visible villager and sheep within 128 blocks, each type paged whole in groups of 16 without an aggregate limit; membership counts also come from settlement info."
    arrived = walk_to_village(probe, detail)
    detail["player_after_walk"] = {key: arrived["player"].get(key) for key in ("x", "y", "z")}
    detail["spawn_to_target_horizontal_blocks"] = math.dist(
        (float(spawn["player"]["x"]), float(spawn["player"]["z"])),
        (float(village.VILLAGE_CENTER[0]), float(village.VILLAGE_CENTER[2])))
    probe.check("walked_to_village_target", not detail.get("walk_timeout", False))
    native_client.capture(probe.client, artifact, "civilization-approach")
    line = None
    deadline = time.monotonic() + 180
    while not line and time.monotonic() < deadline:
        names = village._recent_chat(village._send(probe, "settlement list"), 20)
        line = next((line for line in names if line.startswith("Settlements:") and "No settlements" not in line), None)
        if not line:
            probe.call("minecraft_wait_ticks", {"ticks": 100})
    probe.check("generated_settlement_listed", bool(line))
    name = line.split(":", 1)[1].split(",")[0].strip().rstrip(".")
    info = village._recent_chat(village._send(probe, f"settlement info {name}"), 20)
    probe.check("generated_settlement_ownerless", any("owner=autonomous" in line for line in info))
    match = next((m for line in info if (m := re.search(r"anchor=\[(-?\d+),\s*(-?\d+),\s*(-?\d+)\]", line))), None)
    probe.check("settlement_anchor", match is not None)
    anchor = tuple(int(match.group(i)) for i in range(1, 4))
    detail.update(settlement_name=name, settlement_anchor=list(anchor), settlement_info=info)
    probe.call("minecraft_navigate_to_block", {"x": anchor[0], "y": anchor[1], "z": anchor[2]})
    probe.call("minecraft_wait_ticks", {"ticks": 100})
    chest = village._founding_storage(probe, anchor)
    detail["founding_chest"] = list(chest)
    if reply_log is not None:
        # Residents can deliver during the genuine 15 s withheld reply. Hold the
        # simulation before the fresh menu sample so every console read compares
        # with the same stock, without shortening the timeout or weakening equality.
        item_merge._console(server, "tick freeze")
        try:
            detail["founding_stock_observed"] = village._chest_totals(village._open_chest(probe, chest))
            storage_reply(probe, detail, artifact, chest, reply_log, read_container)
            return
        finally:
            item_merge._console(server, "tick unfreeze")
    detail["founding_stock_observed"] = village._chest_totals(village._open_chest(probe, chest))
    detail["stock_provenance"] = "Generated village container as first observed; no item grants or container writes. Workers may have delivered before observation."
    probe.call("minecraft_close_screen", {})
    claim = village._recent_chat(village._send(probe, "settlement claim"), 20)
    detail["claim_chat"] = claim
    probe.check("ordinary_player_claimed", any(line.startswith("Claimed ") for line in claim))
    if focused == PLANNER_BLOCKED:
        assert isinstance(probe, PlannerBlockedReadProbe)
        probe.blocked_planner(detail, chest, read_container)
        return
    if focused in civ_remaining_fixtures.FOCUSED:
        civ_remaining_fixtures.run(focused, probe, detail, artifact, server, server_log, read_container)
        return
    if local_proxy is not None:
        local_scan(probe, detail, artifact, server, local_proxy)
        return
    if remote:
        remote_scan_fixture(probe, detail, artifact, server)
        return
    detail["baseline_info"] = village._recent_chat(village._send(probe, f"settlement info {name}"), 20)
    detail["baseline_population"] = population(detail["baseline_info"], name)
    detail["baseline_server_tick"] = baseline_server_tick(server, server_log, min(30.0, probe.remaining()))
    with server_log.open(encoding="utf-8", errors="replace") as log:
        claims, _ = birth_audit(log)
        settlement_log_offset = log.seek(0, 2)
    claimed_towns = {settlement for settlement, _ in claims}
    observed_settlement = next(iter(claimed_towns)) if len(claimed_towns) == 1 else None
    detail["birth_verdict"] = {"status": "unverified", "reason": BIRTHS_LIMITATION}
    detail["baseline_furnaces"] = workstation_blocks(probe, chest)
    baseline_furnaces = {tuple(int(block[axis]) for axis in ("x", "y", "z"))
                         for block in detail["baseline_furnaces"]}
    detail["claim_screenshot"] = native_client.capture(probe.client, artifact, "civilization-claim")
    fund(probe, detail, server, chest)
    # Claim and the conserved stock transfer above use ordinary survival play.
    # The remaining gate observes residents, not player hunger/combat survival.
    # Creative preserves container interaction and normal world/mob simulation.
    command = f"gamemode creative {village.USERNAME}"
    probe.report["fixture_commands"].append("console: " + command)
    item_merge._console(server, command)
    detail["observer_mode"] = "creative after claim and founding transfer; player survival is not tested"
    entities = gated_census(probe)
    detail["initial_entities"] = entities
    detail["initial_sheep_count"] = sum(
        1 for entity in entities.get("entities", [])
        if isinstance(entity, dict) and entity.get("entity_type") == "minecraft:sheep"
    )
    baseline_buildings = {b["id"] for b in detail["certified_buildings_before_stock"]}
    no_farm_at_claim = not any(b["kind"] == "farmer" for b in detail["certified_buildings_before_stock"])
    blueprints = {b["id"]: b for b in village._authored_blueprints()}
    projects: list[dict[str, Any]] = []
    detail["milestones"] = {}
    verdicts = detail.setdefault("verdicts", {})
    detail["interpretation"] = "Initial buildings, beds and villagers are generated baseline, not later construction or births."
    detail["observation_bound_ticks"] = MAX_TICKS
    detail["diagnostic_bound"] = (
        "extended by KRASNOKAMEN_SEED_QA_MAX_TICKS; a pass at this bound needs the owner's acceptance"
        if MAX_TICKS > 96000 else ""
    )
    started = time.monotonic()
    detail["snapshots"] = []
    previous = None
    unchanged_since = 0
    seen_furnaces: set[tuple[int, int, int]] = set()
    unread_iron_recipes: set[tuple[int, int, int]] = set()
    advanced = 0
    observer_diagnostic = {"armed": False, "detail": detail, "server_log": server_log}

    def cover_storage(lo: list[int], hi: list[int]):
        return _observe_building(probe, lo, hi, server, observer_diagnostic)

    while True:
        assert_no_evidence_writes(probe.report.get("fixture_commands") or [])
        project_shot: dict[str, Any] = {}
        def capture_project() -> None:
            project_shot.update(native_client.capture(probe.client, artifact, f"civilization-project-{advanced:06d}"))

        status = village._planner_status(
            probe, detail, chest, read_container, capture_project, cover_storage=cover_storage,
            observe_first_farm=no_farm_at_claim)
        if "projects_error" in status or "storage_error" in status:
            raise RuntimeError(f"cannot establish planner or storage state: {status}")
        if not project_shot:
            raise RuntimeError("project status dialog was not observed and captured")
        # Every project the dialog shows, not only the slot holder: a completion may be
        # any of them, and the same read used to take `status["project"]` - a key
        # `_planner_status` never writes - so `projects` stayed empty and no new
        # building could ever match (new_house and second_building unreachable).
        for project in status.get("projects") or []:
            if project["blueprint"] in blueprints and project not in projects:
                projects.append(project)
        detail["projects_observed"] = list(projects)
        census_server_tick = baseline_server_tick(server, server_log, min(30.0, probe.remaining()))
        entities = gated_census(probe)
        # This client census is location-bounded even when its pages are complete.
        # An unseen starting adult cannot veto real post-baseline birth UUIDs.
        # Capture while the baby is still in the received set, before remote scans.
        observe_baby(probe, artifact, detail, entities, advanced, server, server_log)
        ecology = village._probe_ecology(probe, status["buildings_now"], entities=entities)
        blocks = building_blocks(probe, status["buildings_now"], server, observer_diagnostic)
        workstations = workstation_blocks(probe, chest)
        workstation_shots = []
        for furnace in workstations:
            pos = tuple(int(furnace[axis]) for axis in ("x", "y", "z"))
            try:
                furnace["container_totals"] = read_container(pos)
                furnace["container_observation"] = "read-only data get block; totals across slots"
            except Exception as exc:
                furnace["container_error"] = str(exc)
            try:
                furnace["recipes_used"] = village.read_recipes(
                    server, server_log, pos, min(15.0, probe.remaining()))
            except Exception as exc:
                furnace["recipes_error"] = str(exc)
                if pos not in baseline_furnaces:
                    unread_iron_recipes.add(pos)
            else:
                unread_iron_recipes.discard(pos)
            if pos not in seen_furnaces:
                probe.call("minecraft_close_screen", {})
                player = probe.observe()["player"]
                dx, dz = pos[0] + 0.5 - player["x"], pos[2] + 0.5 - player["z"]
                dy = pos[1] + 0.5 - (player["y"] + 1.62)
                yaw = int(round(math.degrees(math.atan2(-dx, dz))))
                pitch = int(round(-math.degrees(math.atan2(dy, math.hypot(dx, dz)))))
                probe.call("minecraft_look", {"yaw_deg": yaw, "pitch_deg": pitch})
                workstation_shots.append(native_client.capture(
                    probe.client, artifact, f"civilization-workstation-{advanced:06d}"))
                seen_furnaces.add(pos)
            if verdicts.get("iron_output_captured") is True:
                continue
            # A recipe proves smelting, but only a retained menu proves capture.
            evidence = iron_evidence(furnace, baseline=pos in baseline_furnaces)
            if evidence == "output_slot":
                iron_menu = capture_iron_menu(probe, server, read_container, artifact, pos, advanced)
                if iron_menu is None:
                    furnace["iron_menu_skipped"] = "output collected before the simulation hold"
                    # This same sample can still prove a smelt, even on the last sprint.
                    if village.iron_smelted_by_recipes(furnace.get("recipes_used")):
                        evidence = "furnace_recipes"
                else:
                    furnace["iron_menu"] = iron_menu
                    detail["milestones"]["iron_smelted"] = {
                        "sprint_ticks": advanced, "screenshot": iron_menu["screenshot"],
                        "furnace": pos, "menu": iron_menu["container"],
                        "source": "output_slot",
                    }
                    verdicts["iron_output_captured"] = True
            if evidence == "furnace_recipes" and "iron_smelted" not in detail["milestones"]:
                detail["milestones"]["iron_smelted"] = {
                    "sprint_ticks": advanced, "furnace": pos,
                    "recipes_used": furnace["recipes_used"],
                    "source": "furnace_recipes",
                    "note": "persistent RecipesUsed counter; the ingot was collected between samples",
                }
        shot = native_client.capture(probe.client, artifact, f"civilization-{advanced:06d}")
        row = {"sprint_ticks": advanced, "elapsed_seconds": time.monotonic() - started,
               "client_game_time": village._gametime(probe),
               "planner": status, "entities": entities, "ecology": ecology, "building_blocks": blocks,
               "workstation_blocks": workstations, "workstation_screenshots": workstation_shots,
               "screenshot": shot, "project_screenshot": project_shot}
        detail["snapshots"].append(row)
        probe.call("minecraft_close_screen", {})
        info_now = village._recent_chat(village._send(probe, f"settlement info {name}"), 20)
        current_population = population(info_now, name)
        row["population"] = current_population
        row["population_info"] = info_now
        # One recorded sprint for the per-row signals (`civ_row_signals`): the same client
        # observations the milestones read. A signal that is not observed yet stays None,
        # which the ledger never reads as red.
        revision = re.search(r"revision=(\d+)", " ".join(info_now))
        buildings = village._listed_buildings(status["buildings_now"])
        street_completions, mixed_log_hauls = [], []
        with server_log.open(encoding="utf-8", errors="replace") as log:
            log.seek(settlement_log_offset)
            while True:
                line_start = log.tell()
                line = log.readline()
                if not line or not line.endswith("\n"):
                    log.seek(line_start)
                    break
                event = civ_row_signals.street_completion_audit(line)
                if event is not None and event["settlement"] == observed_settlement:
                    street_completions.append(event)
                event = civ_row_signals.mixed_log_haul_audit(line)
                if event is not None and event["settlement"] == observed_settlement:
                    mixed_log_hauls.append(event)
            settlement_log_offset = log.tell()
        detail.setdefault("row_signals", []).append({
            "index": advanced, "ticks": row["client_game_time"],
            "revision": int(revision[1]) if revision else None,
            "projects": status.get("projects") or [], "dialog": status.get("project_ui") or [],
            "no_farm_at_claim": no_farm_at_claim,
            "farm_certified": any(b["kind"] == "farmer" for b in buildings) if buildings else None,
            "farm_seed_card": status.get("farm_seed_card"),
            "authored_farm": _first_farm_evidence(blocks, baseline_buildings, projects, blueprints)
            if no_farm_at_claim else None,
            # None means no physical read; an observed empty bank is zero.
            "storage": status.get("storage_now"), "anchor": detail["settlement_anchor"],
            "entities": entities.get("entities") or [],
            "census_server_tick": census_server_tick,
            "street_completions": street_completions,
            "mixed_log_hauls": mixed_log_hauls,
            "population": current_population,
        })
        for signal, value in civ_row_signals.evaluate({"sprints": detail["row_signals"]}).items():
            if value is not None:
                verdicts[signal] = value
                if signal in ("first_farm_gets_seeds_from_cleared_ground",
                              "street_completion_releases_the_builder") and value is False:
                    probe.check(signal, value)
        if current_population >= detail["baseline_population"] + 2 and "growth_observation" not in detail:
            detail["growth_observation"] = {
                "sprint_ticks": advanced, "population": current_population, "info": info_now,
                "screenshot": native_client.capture(probe.client, artifact, f"civilization-census-{advanced:06d}"),
            }
        if ("growth_observation" in detail and "baby_observation" in detail
                and "births" not in detail["milestones"]):
            detail["milestones"]["births"] = {
                "sprint_ticks": advanced, "growth": detail["growth_observation"],
                "baby": detail["baby_observation"], "limitation": BIRTHS_LIMITATION,
                "screenshot": detail["baby_observation"]["screenshot"],
            }
        for evidence in blocks:
            building = evidence["building"]
            project = completed_project(building, baseline_buildings, projects, blueprints)
            if project is None:
                continue
            if building["kind"] == "house":
                bed = next((b for b in evidence.get("blocks", [])
                            if str(b.get("block_id", "")).endswith("_bed")), None)
                if bed and "new_house" not in detail["milestones"]:
                    target = tuple(bed[axis] + 0.5 for axis in ("x", "y", "z"))
                    detail["milestones"]["new_house"] = {
                        "sprint_ticks": advanced, "building": building, "project": project, "bed": bed,
                        "screenshot": capture_house(
                            probe, artifact, f"civilization-house-{advanced:06d}",
                            target, evidence.get("blocks", []), building=building),
                    }
            elif "second_building" not in detail["milestones"]:
                target = building_aim_point(building, evidence.get("solid", []))
                detail["milestones"]["second_building"] = {
                    "sprint_ticks": advanced, "building": building, "project": project,
                    "screenshot": capture_target(probe, artifact, f"civilization-building-{advanced:06d}", target, building=building,
                                              solid=evidence.get("solid", []),
                                              teleport=lambda x, y, z: item_merge._console(
                                                  server, f"tp {village.USERNAME} {x:.2f} {y:.2f} {z:.2f}")),
                }
        candidate = acceptance_verdict({name: name in detail["milestones"] for name in STAGES}, stalled=False)
        # An incomplete scan or lost client does not observe a missing milestone.
        # Publish only observed successes until this run reaches a terminal bound.
        verdicts.update((name, True) for name in STAGES if name != "births" and candidate[name])
        signature = stall_signature(status)
        if signature != previous:
            previous = signature
            unchanged_since = advanced
        stalled = advanced - unchanged_since >= STALL_TICKS
        if stalled or advanced >= MAX_TICKS:
            missing = [name for name in STAGES if not candidate[name]]
            # Empty Items cannot rule out iron that a resident already collected.
            if unread_iron_recipes and "iron_smelted" in missing:
                missing.remove("iron_smelted")
                detail["unobserved_iron_recipe_positions"] = sorted(unread_iron_recipes)
            verdicts.update(dict.fromkeys(missing, False))
            verdicts["all"] = False
            if stalled:
                detail["stop"] = {"reason": "unchanged project status and buildings over a full day", "since_sprint_tick": unchanged_since, "at_sprint_tick": advanced}
                raise RuntimeError("sustained unchanged project status and buildings for one full game day")
            detail["stop"] = {"reason": "bounded observation limit", "at_sprint_tick": advanced, "missing": missing}
            diagnostic = f"; {birth_diagnostic(detail, server_log)}" if "births" in missing else ""
            if "unobserved_iron_recipe_positions" in detail:
                diagnostic += "; iron_smelted unobserved: furnace recipe reads refused"
            raise RuntimeError(f"bounded observation limit reached; missing milestones: {', '.join(missing) or 'none (reached too late)'}{diagnostic}")
        if candidate["all"]:
            detail["stop"] = {"reason": "client milestones reached; checkpoint verification pending", "at_sprint_tick": advanced}
            return
        row["sprint_completions"] = []
        interval = 300 if advanced < 3000 else SPRINT_TICKS
        for _ in range(interval // 300):
            # Simulation throughput is not an MCP request latency. Await this
            # sprint's exact completion, bounded by the whole scenario deadline.
            row["sprint_completions"].append(item_merge._sprint(
                server, server_log, 300, probe.remaining(limit=None)))
            advanced += 300
            if "first_post_sprint_remote_observer" not in detail:
                observer_diagnostic["armed"] = True
