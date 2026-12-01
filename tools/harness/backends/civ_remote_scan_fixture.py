"""Focused real-client control for remote civilization scan admission."""
from __future__ import annotations

import re
from pathlib import Path
from typing import Any

from . import item_merge
from .civ_local_scan_fixture import CELL, MASON_MAX, MASON_MIN
from .probe_steps import ProbeSteps


REMOTE_SCAN = "remote_scan_requires_arrival"
REMOTE_BUILDING_SCAN = "remote_building_scan_requires_arrival"
REMOTE_ARRIVAL = "remote_scan_arrival_unchanged"
REMOTE_OBSERVER = (196.5, 90.0, -224.0)


def remote_scan(probe: ProbeSteps, detail: dict[str, Any], artifact: Path, server: Any) -> None:
    from . import civilization_seed_qa as civ

    lines = civ.village._recent_chat(civ.village._send(probe, "settlement building list"), 25)
    clauses = [clause for line in lines for clause in re.split(r", (?=#\d+ )", line)]
    target = [clause for clause in clauses if any(
        building["kind"] == "mason" and building["min"] == MASON_MIN and building["max"] == MASON_MAX
        for building in civ.village._listed_buildings([clause]))][:1]
    probe.check("remote_scan_mason_identified", bool(target))
    building, = civ.village._listed_buildings(target)
    item_merge._console(server, f"gamemode spectator {civ.village.USERNAME}")
    away = dict(zip(("x", "y", "z"), REMOTE_OBSERVER, strict=True))
    item_merge._console(server, f"tp {civ.village.USERNAME} {away['x']} {away['y']} {away['z']}")
    probe.check("remote_scan_observer_arrived", civ.move_observer(probe, away))
    # Retain real cached chunks so an unarrived observer can return a plausible
    # scan unless admission checks arrival. This is the breaker precondition.
    probe.check("remote_scan_mason_chunk_cached", bool(probe.call("minecraft_wait_for_loaded_block", {
        **CELL, "timeout_seconds": probe.remaining(limit=30.0),
    })))

    detail["verdicts"][REMOTE_SCAN] = False
    witness = detail[REMOTE_SCAN] = {"building": building, "observer": away}
    original = item_merge._console
    intercepted: list[str] = []

    def refuse_first(s, command):
        if command.startswith(f"tp {civ.village.USERNAME} ") and not intercepted:
            intercepted.append(command)
            return None
        return original(s, command)

    def teleport(x, y, z):
        item_merge._console(server, f"tp {civ.village.USERNAME} {x:.2f} {y:.2f} {z:.2f}")

    def scan_count() -> int:
        return sum(entry["tool"] == "minecraft_scan_blocks" for entry in probe.transcript)

    item_merge._console = refuse_first
    try:
        # Exercise the original row's capture_target perimeter-face path first.
        # On the pre-fix tree the cached faces are scanned despite the refused
        # move; on the fixed tree admission fails before the first face read.
        before = scan_count()
        capture_error = None
        try:
            civ.capture_target(probe, artifact, "remote-scan-refused",
                               civ.building_aim_point(building, []), building=building,
                               solid=[], teleport=teleport)
        except RuntimeError as error:
            capture_error = str(error)
        capture_reads = scan_count() - before
        witness.update(capture_error=capture_error, capture_reads=capture_reads,
                       capture_intercepted=list(intercepted))
        probe.check(REMOTE_SCAN, bool(intercepted) and capture_reads == 0
                    and capture_error is not None and "observer did not arrive" in capture_error)

        # The newly found building_blocks entry point needs the same admission.
        intercepted.clear()
        before = scan_count()
        building_error = None
        scans = None
        try:
            scans = civ.building_blocks(probe, target, server)
        except RuntimeError as error:
            building_error = str(error)
        building_reads = scan_count() - before
        witness.update(building_error=building_error, building_reads=building_reads,
                       building_intercepted=list(intercepted), refused_scan=scans)
        probe.check(REMOTE_BUILDING_SCAN, bool(intercepted) and building_reads == 0 and scans is None
                    and building_error is not None and "observer did not arrive" in building_error)

        item_merge._console = original
        scans = civ.building_blocks(probe, target, server)
        witness["arrival_scan"] = scans
        probe.check(REMOTE_ARRIVAL, bool(scans) and scans[0]["observer_teleported"]
                    and scans[0]["observer_moved"] and bool(scans[0]["solid"]))
        detail["verdicts"][REMOTE_SCAN] = True
    finally:
        item_merge._console = original
