"""Validate the three pickup contest arms before interpreting a divergence."""
from collections.abc import Iterable
import hashlib
import json

from .first_divergence import first_divergence


def _has(record, *keys):
    return isinstance(record, dict) and all(record.get(key) is not None for key in keys)


def _start(arm: str, payload: str) -> tuple[str, dict]:
    digest, _, body = payload.partition(" ")
    if hashlib.sha256(body.encode()).hexdigest() != digest:
        raise ValueError(f"{arm}: pickup start checksum mismatch")
    state = json.loads(body)
    if (not _has(state, "tick", "dimension", "actors", "item")
            or not _has(state["item"], "id", "slot", "uuid", "stack", "position", "velocity", "delay", "age")
            or not _has(state["item"]["stack"], "item_id", "count")
            or len(state["actors"]) != 2
            or any(not _has(actor, "id", "slot", "connection", "uuid", "position", "alive", "locked",
                            "selected", "held", "inventory_sha256", "capacity", "picked_up")
                   or not _has(actor["held"], "item_id", "count") for actor in state["actors"])):
        raise ValueError(f"{arm}: incomplete pickup start")
    return digest, state


def _check_recovery(where, start, tick, batch, value):
    # Partial pickup journals a changed stack, denial has no item delta, and
    # exhaustion journals a tombstone. Player deltas vary between arms.
    players = [e for e in batch if _has(e, "player", "held", "picked_up")]
    item = start["item"]["id"]
    images = [e for e in batch if _has(e, "entity", "stack") and e["entity"] == item]
    removals = [e for e in batch if e.get("remove") == item]
    if (not _has(value, "players") or len(value["players"]) != len(start["actors"])
            or "ground" not in value or not players
            or len(players) + len(images) + len(removals) != len(batch)
            or len(images) != int(tick == 0) or len(removals) != int(tick == 2)):
        raise ValueError(f"{where} incomplete WAL input or recovery")


def _check_row(arm: str, start: dict, trace: list, row: dict) -> None:
    ordinal = len(trace)
    where = f"{arm}: observation {ordinal}"
    missing = {"tick", "dimension", "phase", "ordinal", "key", "field", "value",
               "input", "rng", "fifo", "budget"} - row.keys()
    if missing:
        raise ValueError(f"{where} missing {sorted(missing)}")
    batch, value = row["input"], row["value"]
    if not isinstance(batch, list) or not batch:
        raise ValueError(f"{where} missing input batch")
    tick, step = divmod(ordinal, 3)
    if (tick >= 3 or type(row["ordinal"]) is not int or row["ordinal"] != ordinal
            or row["tick"] != start["tick"] + tick + 1 or row["dimension"] != start["dimension"]
            or row["key"] != f"item:{start['item']['id']}"
            or row["phase"] != ("checkpoint+wal" if step == 2 else "publish")
            or row["field"] != ("pickup" if step == 0 else "custody")):
        raise ValueError(f"{where} out of order: {row}")
    if step == 2:
        _check_recovery(where, start, tick, batch, value)
        return

    # Both publications describe the same Move batch. Check membership without
    # sorting the inputs; the comparison below must still observe their order.
    if step == 0:
        claimants = {actor["connection"]: actor["id"] for actor in start["actors"]}
        if (len(batch) != (2, 1, 2)[tick]
                or any(not _has(entry.get("Move"), "connection", "position", "on_ground", "pitch", "yaw")
                       or len(entry["Move"]["position"]) != 3 for entry in batch)):
            raise ValueError(f"{where} incomplete Move input")
        connections = {entry["Move"]["connection"] for entry in batch}
        if len(connections) != len(batch) or not connections <= claimants.keys():
            raise ValueError(f"{where} invalid Move input identities")
        if (not isinstance(value, list) or any(
                len(event) != 3 or event[0] != start["item"]["id"]
                or event[1] not in claimants.values() or event[2] <= 0 for event in value)):
            raise ValueError(f"{where} invalid pickup")
    elif batch != trace[-1]["input"]:
        raise ValueError(f"{where} inconsistent Move input")
    elif not _has(value, "changed", "held", "hotbar", "picked_up", "removed") or "appearance" not in value:
        raise ValueError(f"{where} incomplete published custody")


def check_pickup_trace(log: Iterable[str]) -> dict:
    """Read one cargo test log; even the control must reach the last recovery."""
    starts = {}
    rows = {arm: [] for arm in ("expected", "actual", "control")}
    for line in log:
        # Libtest can prefix the first record with the running test name.
        record = line.partition("PICKUP_")[2].rstrip()
        if not record:
            continue
        kind, arm, payload = record.split(" ", 2)
        if arm not in rows or kind not in ("START", "TRACE"):
            raise ValueError(f"unknown pickup record: {kind} {arm}")
        if kind == "START":
            if arm in starts:
                raise ValueError(f"{arm}: duplicate pickup start")
            starts[arm] = _start(arm, payload)
        else:
            if arm not in starts:
                raise ValueError(f"{arm}: missing pickup start")
            row = json.loads(payload)
            _check_row(arm, starts[arm][1], rows[arm], row)
            rows[arm].append(row)

    for arm, trace in rows.items():
        if len(trace) != 9:
            raise ValueError(f"{arm}: {len(trace)}/9 pickup observations")
        if starts[arm][0] != starts["expected"][0]:
            diff = first_divergence([starts["expected"][1]], [starts[arm][1]])
            raise ValueError(f"{arm}: different pickup start: {starts[arm][0]} != {starts['expected'][0]} "
                             f"{json.dumps(diff)}")
    mismatch = first_divergence(rows["expected"], rows["actual"])
    if mismatch is not None:
        raise ValueError(f"pickup A/A diverged: {json.dumps(mismatch)}")
    pair = first_divergence(rows["expected"], rows["control"])
    before, after = rows["expected"][0], rows["control"][0]
    if (len(before["value"]) != 1 or len(after["value"]) != 1
            or before["value"][0][1] == after["value"][0][1]):
        raise ValueError("control must change the pickup winner")
    winner = next(a for a in starts["expected"][1]["actors"] if a["id"] == before["value"][0][1])
    moved = [(a["Move"], b["Move"]) for a, b in zip(before["input"], after["input"]) if a != b]
    if (len(moved) != 1 or moved[0][0]["connection"] != winner["connection"]
            or moved[0][0]["position"] == moved[0][1]["position"]
            or dict(moved[0][0], position=moved[0][1]["position"]) != moved[0][1]
            or any(rows["expected"][i]["input"] != rows["control"][i]["input"] for i in (3, 6))):
        raise ValueError("control must change only the first winner's Move position")
    return {"start_sha256": starts["expected"][0], "control": pair}
