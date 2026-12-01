"""Windowed civilization building scan after a local observer's chunk-stream stall."""
from __future__ import annotations

import re
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from typing import Any

from ..mcp import McpClient
from . import item_merge, native_client
from .probe_steps import ProbeSteps
from .unloaded_eye import UnloadedEyeProxy


LOCAL_SCAN = "local_building_scan_waits_for_chunks"
# Seed 24's adopted Mason, and the exact missing cell from the original scan.
MASON_MIN = [138, 79, -228]
MASON_MAX = [146, 85, -221]
CELL = {"x": 144, "y": 79, "z": -224}
RETURN = (132.5, 82.0, -215.5)
AWAY = (1156.5, 130.0, -215.5)
HOLD_CLIENT_TICKS = 80


def local_scan(probe: ProbeSteps, detail: dict[str, Any], artifact: Path,
               server: Any, proxy: UnloadedEyeProxy) -> None:
    from . import civilization_seed_qa as civ

    def arrive(pos: tuple[float, float, float]) -> None:
        item_merge._console(server, f"tp {civ.village.USERNAME} {pos[0]} {pos[1]} {pos[2]}")
        if not civ.move_observer(probe, dict(zip(("x", "y", "z"), pos, strict=True))):
            raise RuntimeError(f"local scan observer did not arrive at {pos}")

    lines = civ.village._recent_chat(civ.village._send(probe, "settlement building list"), 25)
    # The server puts several certificates in one chat line, separated by ", #".
    clauses = [clause for line in lines for clause in re.split(r", (?=#\d+ )", line)]
    target_lines = [clause for clause in clauses if any(
        b["kind"] == "mason" and b["min"] == MASON_MIN and b["max"] == MASON_MAX
        for b in civ.village._listed_buildings([clause]))][:1]
    probe.check("original_mason_listed", bool(target_lines))
    building, = civ.village._listed_buildings(target_lines)
    probe.check("mason_cell_loaded_before_departure", bool(probe.call("minecraft_wait_for_loaded_block", {
        **CELL, "timeout_seconds": probe.remaining(limit=30.0),
    })))
    witness = detail[LOCAL_SCAN] = {"building": building, "cell": CELL, "hold_client_ticks": HOLD_CLIENT_TICKS}
    witness["initial_frame"] = native_client.capture(probe.client, artifact, "local-scan-before-departure")
    clock = McpClient(probe.client.endpoint, probe.client.token, 35.0)
    clock.initialize()

    def release_after_client_ticks() -> None:
        try:
            clock.call_tool("minecraft_wait_ticks", {"ticks": HOLD_CLIENT_TICKS})
        finally:
            proxy.release.set()

    try:
        # Clear the old client cache before returning. The proxy relays the real
        # return position but holds its subsequent packets, in their wire order.
        item_merge._console(server, f"gamemode spectator {civ.village.USERNAME}")
        arrive(AWAY)
        chunk = CELL["x"] // 16, CELL["z"] // 16
        probe.wait(lambda _: proxy.query(lambda wire: chunk not in wire.chunks),
                   "old_mason_chunk_forgotten", timeout_seconds=30.0)
        item_merge._console(server, f"tp {civ.village.USERNAME} {RETURN[0]} {RETURN[1]} {RETURN[2]}")
        if not proxy.held.wait(timeout=probe.remaining(limit=30.0)):
            raise RuntimeError("the wire did not hold the returning observer's stream")
        if not civ.move_observer(probe, dict(zip(("x", "y", "z"), RETURN, strict=True))):
            raise RuntimeError("the client did not see the return before its terrain")
        player = probe.observe()["player"]
        witness["returned_at"] = {axis: player[axis] for axis in ("x", "y", "z")}
        probe.check("original_mason_is_local", all(abs(bound[index] - player[axis]) <= 48
            for bound in (MASON_MIN, MASON_MAX) for index, axis in ((0, "x"), (2, "z"))))
        unloaded = probe.client.call_tool_once("minecraft_read_block", CELL)
        witness["pre_scan_cell"] = unloaded
        probe.check("mason_cell_client_unloaded_on_return", unloaded.get("isError") is True
                    and "client chunk is not loaded" in str(unloaded.get("structuredContent")))
        # Independent render-client ticks release the identical packet stream in
        # both arms, regardless of which read the scan path attempts first.
        with ThreadPoolExecutor(max_workers=1) as worker:
            clock_fence = worker.submit(release_after_client_ticks)
            scans = None
            try:
                scans = civ.building_blocks(probe, target_lines, server)
            except RuntimeError as error:
                if not str(error).startswith('minecraft_scan_blocks failed: {"code": "client chunk is not loaded at '):
                    raise
                witness["error"] = str(error)
            clock_fence.result()
        if proxy.errors:
            raise RuntimeError(f"local scan wire proxy failed: {proxy.errors}")
    finally:
        proxy.release.set()
        clock.close()
    if scans is not None:
        probe.check("mason_scan_is_local_and_observed", len(scans) == 1
                    and scans[0]["observer_teleported"] is False and bool(scans[0]["solid"]))
        witness["scan"] = scans[0]
        witness["after_frame"] = native_client.capture(probe.client, artifact, "local-scan-after-streamed-chunks")
    detail["verdicts"][LOCAL_SCAN] = scans is not None
    probe.check(LOCAL_SCAN, scans is not None)
