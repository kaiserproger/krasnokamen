"""Buildings-qa sequential construction and upgrade flow.

The client/report seams live on ``buildings_qa`` (the tests patch them there), so this
module reaches them as ``_qa.<name>`` and never binds them.
"""

from __future__ import annotations

import math
import os
from pathlib import Path
from typing import Any

from ..profiles import ProfileContext
from .probe_steps import ProbeSteps
from . import buildings_qa as _qa
from .buildings_qa_build import _bound_count, _find_nearby_chest
from .buildings_qa_consts import FOUNDING_RADIUS, LEVELS
from .buildings_qa_probe import _verdict
from .buildings_qa_project import (
    _admitted_or_caught, _missing_level_order, _order_refusal, _order_via_dialog,
    _upgrade_via_dialog,
)


def _scenario_sequential(probe: ProbeSteps, detail: dict[str, Any], ctx: ProfileContext,
                         artifact: Path, targets: tuple[str, ...]) -> None:
    """Sequential per-blueprint: one founded settlement AT the player (r=64)."""
    def fixture(command: str) -> None:
        probe.fixture(command)
    sub_all = detail.setdefault("blueprints", {})
    fixture("gamemode creative @s")
    fixture("gamerule advance_time false")
    fixture("gamerule spawn_mobs false")
    fixture("gamerule random_tick_speed 0")
    fixture("time set 3000")
    for bp in targets:
        tag = f"buildings_{bp}"
        sub = sub_all.setdefault(bp, {})
        sname = f"bqa_{bp}"
        state = _qa._send(probe, "settlement list")
        if sname in " ".join(_qa._chat_lines(state)):
            sub["resumed_settlement"] = True
        else:
            me = probe.observe().get("player") or {}
            try:
                px = int(math.floor(float(me["x"]))); py = int(math.floor(float(me["y"]))); pz = int(math.floor(float(me["z"])))
            except (KeyError, TypeError, ValueError):
                probe.check(f"{tag}_site", False)
                continue
            # Flatten the FULL r=64 build disc: the planner cursor drifts ~20
            # sites/s and request_build tries 64 spiral positions from wherever
            # the cursor is — a small pad is outside the window by order time.
            # Chunked fills stay under the 32768-block vanilla fill limit.
            for _fx0 in range(px - 64, px + 64, 32):
                for _fz0 in range(pz - 64, pz + 64, 32):
                    _fx1 = min(_fx0 + 31, px + 64); _fz1 = min(_fz0 + 31, pz + 64)
                    fixture(f"fill {_fx0} {py - 2} {_fz0} {_fx1} {py - 2} {_fz1} minecraft:dirt")
                    fixture(f"fill {_fx0} {py - 1} {_fz0} {_fx1} {py - 1} {_fz1} minecraft:grass_block")
                    fixture(f"fill {_fx0} {py} {_fz0} {_fx1} {py + 24} {_fz1} minecraft:air")
            # Drain the fill-confirmation queue first so the create echo is
            # not buried under streaming 'Changed N' confirmations.
            probe.call("minecraft_wait_ticks", {"ticks": 200})
            fixture(f"settlement create {sname} {FOUNDING_RADIUS}")
            probe.call("minecraft_wait_ticks", {"ticks": 40})
            echo = _qa._echo(probe, f"{tag}_founded")
            ok = any(f"Founded {sname}" in line for line in echo.get("recent_chat", []))
            probe.check(f"{tag}_founded", ok)
            _verdict(sub, "settlement_founded", "PASS" if ok else "FAIL", f"{sname} r={FOUNDING_RADIUS}")
            if not ok:
                continue
            sub["site"] = [px, py, pz]
            # Resync AFTER create so the anchor stays at the pad center: the
            # settle-tp must never precede create (anchor = player feet).
            probe.fixture(f"tp @s {px + 20.5} {py + 3.0} {pz + 20.5}")
            probe.call("minecraft_wait_ticks", {"ticks": 60})
        # Resume: read the settlement's REAL anchor from info (never default).
        info = " ".join(_qa._chat_lines(_qa._send(probe, f"settlement info {sname}"), 10))
        import re as _re2
        m = _re2.search(r"anchor=\[(-?\d+),\s*(-?\d+),\s*(-?\d+)\]", info)
        if m:
            sub["site"] = [int(m.group(1)), int(m.group(2)), int(m.group(3))]
            sub["anchor_source"] = "settlement info"
        elif "site" not in sub:
            probe.check(f"{tag}_anchor", False)
            _verdict(sub, "anchor", "FAIL", "no anchor in settlement info and no prior site")
            continue
        site = tuple(sub["site"])
        probe.fixture(f"tp @s {site[0] + 0.5} {site[1] + 1.0} {site[2] + 0.5}")
        shell = _qa._hand_storage_at(probe, sub, tag, sname, site)
        if shell is None:
            found = _find_nearby_chest(probe, sub)
            if found is None:
                probe.check(f"{tag}_shell", False)
                continue
            shell = found
            sub["shell_reused"] = list(shell)
        sub["storage_chest"] = list(shell)
        # Capture a per-run baseline after the hand-built storage exists. A
        # pre-existing certificate, including that storage, is never our build.
        _qa._at_settlement_anchor(probe, sub)
        if not _qa._load_blueprints().get(bp, {}).get("levels"):
            _missing_level_order(probe, sub, tag, bp, 1, None)
        sub["baseline_building_ids"] = sorted(_qa._building_records(probe, bp))
        _qa._queue_planner_fence(probe, sub, tag, bp, 1)
        have = _bound_count(probe, sname) if sub.get("resumed_settlement") else 0
        sub["bound_members"] = have
        if have >= 2:
            pass  # Chain resume: keep existing residents; no population pollution.
        elif not _qa._summon_bind(probe, sub, tag, sname, shell, 6):
            continue
        use_dialog = bp == "house" and ctx.windowed
        for level in range(1, LEVELS[bp] + 1):
            if level > 1:
                previous = _qa._current_certificate(probe, sub, tag, bp, level - 1)
                probe.check(f"{tag}_L{level}_found", previous is not None)
                bid = previous[0]
            else:
                bid = None
            if len(_qa._load_blueprints().get(bp, {}).get("levels", [])) < level:
                _missing_level_order(probe, sub, tag, bp, level, bid)
            # FUNDED-FIRST: stock the chest, assert the delta, THEN order.
            _qa._fund_level(probe, sub, bp, level, tuple(shell))
            if sub.get("behaviour", {}).get(f"L{level}_funded") != "PASS":
                probe.check(f"{tag}_L{level}_built", False)
                _verdict(sub, f"L{level}_upgrade", "FAIL",
                         "funding delta absent; order refused by rule")
                continue
            # All project commands and menus select the nearest settlement.
            _qa._at_settlement_anchor(probe, sub)
            if level == 1 and use_dialog and ctx.windowed:
                probe.fixture(f"tp @s {site[0] + 0.5} {site[1] + 1.0} {site[2] + 0.5}")
            command = f"settlement build {bp}" if level == 1 else f"settlement build upgrade {bid}"
            dialog = (lambda: _order_via_dialog(probe, sub, tag, bp, level, sname)) if level == 1 else \
                (lambda: _upgrade_via_dialog(probe, sub, tag, bp, bid, level, sname))
            admitted = _qa._order_echo_retry(
                probe, sub, tag, bp, level, command, use_dialog, ctx, dialog_fn=dialog,
                upgrade_bid=bid,
                refund=lambda: _qa._fund_level(probe, sub, bp, level, tuple(shell)))
            if level == 1:
                refusal = _order_refusal(sub, 1)
                if refusal is not None:
                    # A terminal server refusal (blueprint not registered: "Unknown
                    # blueprint.") never admits on retry: an ordinary failed check,
                    # never an unexpected exception. Record the verdict first — the
                    # check raises before anything after it runs.
                    _verdict(sub, "L1_built", "FAIL", f"server refused the order: {refusal}")
                    probe.check(f"{tag}_L1_built", False)
                    continue
            # Re-establish the deliberately unfundable pending order immediately
            # after admission, before even the shortest upgrade can complete.
            _qa._queue_planner_fence(probe, sub, tag, bp, level)
            caught = _admitted_or_caught(probe, sub, tag, bp, level, admitted)
            if caught is not None:
                sub[f"L{level}_admission"] = "same-run certificate"
            if level == 1 and use_dialog:
                probe.check(f"{tag}_L1_order_menu", "L1_dialog_order" in sub)
            if os.environ.get("BUILDINGS_QA_STOP_AFTER_ORDER"):
                probe.check(f"{tag}_L{level}_built", True)
                _verdict(sub, f"L{level}_upgrade", "PASS",
                         "order-by-UI admitted (phase-1 receipt); build monitored in phase 2")
                sub[f"L{level}_order_phase1"] = True
                continue
            if level == 2 and caught is None and _qa._adversarial_break(probe, sub, tag, bp, level, bid):
                sub[f"L{level}_adversarial"] = "mid-build block break issued; build waited on site"
                _qa._fund_level(probe, sub, bp, level, tuple(shell))
                _qa._at_settlement_anchor(probe, sub)
            corner = _qa._break_corner(probe, sub, tag, bp) if level == 1 and bp == "house" else None
            origin = _qa._wait_certified_origin_here(probe, sub, tag, bp, level, ctx, artifact)
            if origin is None:
                if bp == "house" and level == 1:
                    # A house whose injected break is never re-placed never certifies: the repair
                    # outcome is a product verdict on this path too, and `probe.check` below raises
                    # immediately, so it must be recorded first (a negative control reads it).
                    _verdict(sub, "broken_cell_replaced", "FAIL",
                             "the injected break was not re-placed; the L1 certificate never appeared")
                    probe.check(f"{tag}_L1_broken_cell_repaired", False)
                probe.check(f"{tag}_L{level}_built", False)
                _verdict(sub, f"L{level}_upgrade", "FAIL",
                         f"L{level} cert never appeared while on site")
                continue
            if level == 1:
                sub["L1_origin"] = list(origin)
                if corner is not None:
                    _qa._broken_replaced(probe, sub, tag, corner)
            if ctx.windowed:
                _qa._capture_level(probe, sub, artifact, tag, bp, level, origin)
            _qa._verify_level(probe, sub, ctx, artifact, bp, level, origin, tag, sname, tuple(shell))
            probe.check(f"{tag}_L{level}_built", True)
            verdict = "L1_built" if level == 1 else f"L{level}_upgrade"
            _verdict(sub, verdict, "PASS",
                     f"same-run #{sub['building_id']} L{level} at {list(origin)}; "
                     "exact-level blocks, entrance and light checked")
            _qa._at_settlement_anchor(probe, sub)
        if use_dialog:
            probe.check(f"{tag}_upgrade_menu",
                        any(f"L{level}_dialog_upgrade" in sub for level in range(2, LEVELS[bp] + 1)))
