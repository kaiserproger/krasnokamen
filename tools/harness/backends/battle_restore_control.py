"""Replay a verified retained cut with a clean pin and a restore-only loss pin."""
from __future__ import annotations

import json
import os
from pathlib import Path
from uuid import UUID

from . import battle_recovery as recovery

SCENARIO = "battle-restore-only-custody-control"
CONTROL_ENTITY = "KRASNOKAMEN_BATTLE_RESTORE_CONTROL_ENTITY"
CONTROL_LOG = "battle restore-only control rewrote item"


def _required_path(name: str) -> Path:
    value = os.environ.get(name)
    if not value:
        raise ValueError(f"{SCENARIO} requires {name}")
    return Path(value).resolve(strict=True)


def _pin(binary: Path) -> dict:
    manifest = json.loads((binary.parent / "manifest.json").read_text())
    digest = recovery._sha256(binary)
    if (not binary.is_file() or not os.access(binary, os.X_OK) or manifest.get("kind") != "server"
            or manifest.get("incremental") is not False or manifest.get("binary_sha256") != digest):
        raise recovery.Incomplete(f"not an unchanged nonincremental server pin: {binary}")
    return {"binary": str(binary), "sha256": digest, "head": manifest["head"],
            "diff_sha256": manifest["diff_sha256"]}


def custody_witness(census: dict, kit: dict, roster: set, history: dict) -> dict:
    """Bind the retained independent item record to one non-reused WAL wire ID."""
    items = [stack for stack in recovery._custody(census["stacks"], kit, roster)
             if stack["kind"] == "item_entity" and stack["place"] == "/Item"]
    if len(items) != 1:
        raise recovery.Incomplete(f"retained crash must have one dropped kit stack, found {len(items)}")
    stack = items[0]
    dimension, raw_uuid = stack["holder"].removeprefix("entity:").split("/", 1)
    ident = str(UUID(raw_uuid))
    if dimension != "minecraft:overworld" or dimension != stack["dimension"] or ident in roster:
        raise recovery.Incomplete(f"not an overworld non-soldier item holder: {stack['holder']}")
    rows = [row for row in history["spawns"] if row["dimension"] == dimension and row["uuid"] == ident
            and row["tick"] <= census["replay_tick"]]
    ids = {row["id"] for row in rows}
    if len(ids) != 1 or not all(row["alive"] and row["has_item"] for row in rows):
        raise recovery.Incomplete(f"no unique live item identity in WAL for {stack['holder']}")
    wire = ids.pop()
    born = min(row["tick"] for row in rows)
    reused = any(row["uuid"] != ident and row["tick"] >= born and row["tick"] <= census["replay_tick"]
                 and row["id"] == wire and row["dimension"] == dimension for row in history["spawns"])
    removed = any(row["id"] == wire and born <= row["tick"] <= census["replay_tick"]
                  and row["dimension"] == dimension for row in history["removals"])
    if reused or removed:
        raise recovery.Incomplete(f"retained holder {stack['holder']} reused or removed wire ID {wire}")
    return {**stack, "uuid": ident, "wire_id": wire, "first_image_tick": born}


def _same_slot(stack: dict, witness: dict) -> bool:
    return all(stack[key] == witness[key] for key in ("holder", "kind", "dimension", "place"))


def adjudicate(early: dict, candidate: dict, mutated: dict, kit: dict, roster: set,
               history: dict, witness: dict) -> dict:
    """Canonical G3 plus G1 under real asymmetric loss and a derived agreement mask."""
    clean = recovery.reconcile([early, candidate], kit, roster, [history])
    control = recovery.reconcile([early, {**candidate, "reopen": mutated}], kit, roster, [history])
    # Negative control for the common-mode case only: give both sides the real
    # mutated export. Keep the original cut tick and history: no ordered removal
    # of the original kit happened in that pre-cut epoch.
    masked = recovery.reconcile([early, {**candidate, "stacks": mutated["stacks"], "reopen": mutated}],
                                kit, roster, [history])
    expected = [row for row in candidate["stacks"] if _same_slot(row, witness)]
    actual = [row for row in mutated["stacks"] if _same_slot(row, witness)]
    g3 = control["phases"][-1]["reopen"]
    missing = [json.loads(row) for row in g3.get("only_offline", [])]
    missing_exact = [witness[key] for key in ("holder", "kind", "dimension", "place", "id", "count", "components")]
    correct_substitution = (len(expected) == len(actual) == 1 and expected[0]["key"] == witness["key"]
                            and actual[0]["id"] == "minecraft:stone" and actual[0]["count"] == witness["count"])
    tracked_loss = any(issue.get("key") == witness["key"] and "0 ordered removal(s)" in issue["reason"]
                       for issue in masked["incomplete"])
    return {
        "candidate": recovery.summarize(clean), "control": recovery.summarize(control),
        "masked_control": recovery.summarize(masked), "expected_slot": expected, "actual_slot": actual,
        "candidate_pass": clean["verdict"] == "pass",
        "g3_mismatch": not g3["agree"] and missing_exact in missing and correct_substitution,
        "g1_not_passed": (control["verdict"] == "incomplete" and masked["verdict"] == "incomplete"
                          and masked["phases"][-1]["reopen"]["agree"] and tracked_loss),
    }


def run(ctx, report):
    source = _required_path("KRASNOKAMEN_BATTLE_RETAINED_CRASH")
    candidate = _required_path("KRASNOKAMEN_SERVER_BINARY")
    control = _required_path("KRASNOKAMEN_BATTLE_RESTORE_CONTROL_BINARY")
    pins = {"candidate": _pin(candidate), "restore_control": _pin(control)}
    if pins["candidate"]["sha256"] == pins["restore_control"]["sha256"]:
        raise recovery.Incomplete("candidate and restore-control binaries are identical")
    ctx.client_evidence["battle_restore_control_pins"] = pins
    ctx.client_evidence["server_binary_path"] = str(candidate)

    evidence_path, verdict_path = source / "crash-evidence.json", source / "crash-verdict.json"
    protected = {p: recovery._sha256(p) for p in (evidence_path, verdict_path)}
    evidence, verdict = (json.loads(p.read_text()) for p in protected)
    if (verdict.get("recorded_before_reopen") is not True or verdict.get("verdict") != "pass"
            or verdict.get("evidence_sha256") != protected[evidence_path] or not evidence["copy_equals_world"]):
        raise recovery.Incomplete("retained pre-reopen verdict does not bind a passing crash image")
    stopped = source / "crash-copy" / "world"
    hashes = evidence["files"]
    if recovery.file_hashes(stopped) != hashes:
        raise recovery.Incomplete("retained crash world does not match its pre-reopen hashes")
    root = ctx.artifact_dir / "restore-control"
    root.mkdir()
    report["restore_input"] = {"source": str(stopped), "pre_reopen_verdict_sha256": protected[verdict_path],
                               "crash_evidence_sha256": protected[evidence_path], "files": hashes, "pins": pins}
    retained_census = source / "census"
    early = json.loads((retained_census / "precut-repeated-rearm" / "census.json").read_text())
    issued = json.loads((retained_census / "issued" / "census.json").read_text())
    kit = recovery.issued_kit(issued, recovery.offline_uuid(recovery.HOLDER))
    original_cut = next(row for row in verdict["units"] if row["phase"] == "crash")
    if not kit or original_cut["units"] != kit:
        raise recovery.Incomplete("retained crash did not have exactly the issued kit")
    roster = recovery._roster(source / "roster.txt")
    config = source / "server.toml"
    batches = recovery.read_batches([source / "crash-copy" / "wal-archive"])
    history = recovery.wal_history(batches)
    try:
        clean = recovery.take_census(ctx, candidate, config, root / "candidate", phase="crash", epoch=0,
                                    stopped=stopped, hashes=hashes, reopen_frozen=True)
        if clean["replay_tick"] != original_cut["replay_tick"]:
            raise recovery.Incomplete("candidate independent census did not replay to the original cut tick")
        witness = custody_witness(clean, kit, roster, history)
        report["restore_holder"] = witness
        control_value = f"{witness['uuid']}/{witness['wire_id']}"
        mutated = recovery.reopen_image(ctx, control, config, root / "mutated", stopped, hashes,
                                        server_env={**os.environ, CONTROL_ENTITY: control_value},
                                        export_binary=candidate, start_frozen=True)
        marker = f"{CONTROL_LOG}: {control_value}"
        candidate_log = Path(clean["reopen"]["server_log"]).read_text()
        mutated_log = Path(mutated["server_log"]).read_text()
        if CONTROL_LOG in candidate_log or mutated_log.count(marker) != 1:
            raise recovery.Incomplete("restore-only mutation did not execute exactly once on the control only")
        result = adjudicate(early, clean, mutated, kit, roster, history, witness)
        (root / "restore-adjudication.json").write_text(json.dumps(result, indent=2) + "\n")
        recovery.check(report, "candidate_custody_reconciled_on_same_crash_image", result["candidate_pass"],
                       result["candidate"])
        recovery.check(report, "g3_restore_only_custody_mismatch", result["g3_mismatch"],
                       {"expected": result["expected_slot"], "actual": result["actual_slot"]})
        recovery.check(report, "g1_restore_only_reconciliation_not_passed", result["g1_not_passed"],
                       {"control": result["control"]["verdict"], "masked": result["masked_control"]["verdict"]})
    finally:
        if (recovery.file_hashes(stopped) != hashes
                or any(recovery._sha256(path) != digest for path, digest in protected.items())):
            raise recovery.Incomplete("original crash world, evidence or pre-reopen verdict changed during control")
        report["retained_inputs_unchanged"] = True
