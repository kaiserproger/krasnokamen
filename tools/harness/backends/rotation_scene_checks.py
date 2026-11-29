"""Windowed native rotation witnesses from the client's received pose snapshots."""
import json
import math

from .mob_motion_oracle import shortest_arc


def _one(artifact, sample, predicate):
    snapshot = json.loads((artifact / f"{sample}.json").read_text())["snapshot"]
    if snapshot.get("truncated") is not False:
        raise ValueError(f"{sample}: rotation witness needs an untruncated entity snapshot")
    matches = [row for row in snapshot["entities"] if predicate(row)]
    if len(matches) != 1:
        raise ValueError(f"{sample}: expected one rotation witness, found {len(matches)}")
    row, = matches
    if not all(math.isfinite(row[key]) for key in ("x", "y", "z", "yaw")):
        raise ValueError(f"{sample}: non-finite received rotation witness")
    return row


def _xz(row):
    return row["x"], row["z"]


def _steps(rows):
    return [(b["x"] - a["x"], b["z"] - a["z"]) for a, b in zip(rows, rows[1:])]


def check_mob_yaw_knockback(probe, artifact):
    samples = [_one(artifact, name, lambda row: row["entity_type"] == "minecraft:cow")
               for name in ("cow-before", "cow-after-3", "cow-after-9")]
    first = samples[0]
    if len({row["entity_uuid"] for row in samples}) != 1:
        raise ValueError("mob yaw fixture replaced the cow")
    if math.dist(_xz(first), (8.5, .5)) >= .02 or abs(shortest_arc(first["yaw"])) >= 2:
        raise ValueError(f"mob yaw fixture needs a south-facing cow at the prepared spot: {first}")
    steps = _steps(samples)
    if not all(dx > .1 and abs(dz) < .02 for dx, dz in steps):
        raise ValueError(f"mob yaw fixture did not produce eastward knockback: {steps}")
    yaw_deltas = [shortest_arc(row["yaw"] - first["yaw"]) for row in samples[1:]]
    probe.report["knockback_yaw"] = {"uuid": first["entity_uuid"], "steps_xz": steps, "yaw_deltas": yaw_deltas}
    probe.check("yaw_ignores_knockback", all(abs(delta) < 2 for delta in yaw_deltas))


def check_held_slot_reversal(probe, artifact):
    staged = _one(artifact, "held-staged", lambda row: row["entity_type"] == "minecraft:husk"
                  and math.dist(_xz(row), (9, 8.5)) < .05 and abs(row["y"] - 71) < .05)
    identity = staged["entity_uuid"]
    samples = [_one(artifact, name, lambda row: row["entity_uuid"] == identity)
               for name in ("held-0", "held-3", "held-6", "held-9", "held-12", "held-open-24")]
    if math.dist(_xz(samples[0]), (8, 7.5)) >= .02:
        raise ValueError(f"held slot fixture did not move the staged archer: {samples[0]}")
    steps = _steps(samples)
    blocked, opened = steps[:-1], steps[-1]
    if not (opened[0] > .1 and opened[1] > .1):
        raise ValueError(f"held slot fixture did not reach an open heading: {opened}")
    reversals = sum(a[0] * b[0] + a[1] * b[1] < -.5 * math.hypot(*a) * math.hypot(*b)
                    for a, b in zip(blocked, blocked[1:]))
    rests = all(math.hypot(*step) < .002 for step in blocked)
    if not rests and not (reversals >= 2 and all(math.hypot(*step) > .03 for step in blocked)):
        raise ValueError(f"held slot fixture saw neither rest nor repeated reversal: {blocked}")
    probe.report["held_slot_motion"] = {"uuid": identity, "steps_xz": steps, "blocked_reversals": reversals}
    probe.check("held_archer_does_not_undo_step", rests)
