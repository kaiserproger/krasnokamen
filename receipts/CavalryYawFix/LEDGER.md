# BATTLE-CAVALRY-HORSE-YAW-SWAY

Worker branch `wt/CavalryYaw`, base `1f64e8fdfc8562490a9ebff61a0fb32a583b9bde`.
The fix commit is the commit introducing this receipt (`git log -1 --format=%H --
receipts/CavalryYawFix/LEDGER.md`). Exact commit/pin cross-reference and raw
artifacts are under the owner host's `receipts/CavalryYawFix/` and
`receipts/CavalryYaw/`, respectively. The ledger row remains open for Main.

## Cause

- **Terrain detour:** on the prior live diagnostic, horse 2201 was asked for
  roughly 130–139° at motion ticks 3863–3873, but `around_obstacles` selected
  alternating −45°/+45° drives at about .32 blocks/tick. There was no look target,
  knockback or horizontal clipping. In the old `ground.rs:697–712`, the horse
  kept retrying the same blocked escape direction after finding a traversable
  bypass; the bypass selector picked a different side as it crossed the shelf.
  `crates/mc-core/src/battle/ground.rs:697–724` now keeps the replacement bypass
  for an actively riding horse without extending its original deadline. Applying
  this to withdrawing horses too failed `fleeing_riders_climb_out_of_a_gully_end`,
  so wound/rout egress keeps probing its original escape heading.
- **Assigned drive:** the earlier trace caught a targeted horse (87) changing
  drive before either terrain or gap steering. In this lane's live assignment
  trace, horse 2179 stayed on target 1095 at battle ticks 2178–2182 and its
  refusal drive alternated −87.7°, +87.8°, −87.9°, +88.0° at 5.37 blocks/s.
  The old `cavalry.rs:528–541` chose the nearer side of the *current* target on
  every tick, so crossing the target's centre line flipped the side even
  without a retarget. Target swaps also changed the refusal course by ~98°
  (2179, ticks 817→818 and 827→828).
- **Targeted/approach switching:** in the new diagnostic the same mount refused
  against target 636 at battle tick 1866 (distance 5.9096), had no target the
  next tick after moving beyond six blocks, then targeted 635 and ran out in
  the opposite lateral direction at tick 1868. The old `cavalry.rs:420–423`
  let the lost target hand steering back to formation immediately. Both this
  and the live assigned-drive flips are addressed at their owner: a refused
  charge now has a fixed world-space run-out point
  (`crates/mc-core/src/battle/cavalry.rs:359–400,470–488,595–606`). It completes
  near that point or is cancelled by wound/rout or the maneuver's deadline;
  pursuit, formation approach, neighbor clearance, bounds and terrain checks
  still apply in their normal stages. The waypoint survives serialization.

The old `entity_motion.rs:675–691` resolved-velocity and opposite-step facing
rules are unchanged. The prior terrain-only repair was insufficient (29→12
wire windows). The other rejected candidate changed a wall-facing assertion
and used a counterfactual that missed 300,850 observed ticks; this lane uses
neither. See [BattleYawLive](../BattleYawLive/LEDGER.md) and
[RotationBatch](../RotationBatch/LEDGER.md) for those controls.

## Live evidence

Same natural stopped world (seed 935, centre −152, 144), field-1k / battle seed
42, view 8, native client `01a8d66919c4`, 240 seconds and 200 staged horses.
Recording, native scan and the unchanged `BattleYawLive/measure-wire.py`
decoder each exited 0. Both uninstrumented runs had zero recorder or telemetry
gaps; the baseline is retained, not re-run.

| Received native-client packets | Clean baseline `battle-base-935-native` | Fixed production `combined-fix-935` | Fixed trace `fixed-motion-trace-935` |
| --- | ---: | ---: | ---: |
| Battle ticks | 4,783 | 4,781 | 4,723 |
| Fast moving intervals | 116,863 | 83,442 | 80,921 |
| Fast continuing sway windows / horses | 29 / 24 | **6 / 4** | **3 / 3** |
| Windows per 100,000 fast intervals | 24.8 | **7.2** | **3.7** |
| Same-sign ordinary turn windows / horses | 1,200 / 145 | 484 / 88 | 382 / 77 |

The fixed production pin is `1f64e8fdfc85-c785f44b` (SHA-256
`9dc549c76a070907c94cede7543e5e2b3cf3dc1e2d36d68472bba05b47dd541a`).
197/200 mounts still supplied fast intervals. Native scan reached 1,124 fighters
in reach (baseline 1,105), with eight cavalry groups in the final sample on
both takes. This is evidence of continued movement and ordinary turns, not
movement-volume or battle-outcome parity. The scoped pathing tests cover
formation movement, terrain arrival, and gully egress.

Direct server ticks (not three-tick wire deltas): `measure-motion.py` read both
live motion logs. It counts four consecutive no-look steps each traveling at
least .20 blocks, net displacement at least 65% of total travel, with alternating
signed yaw. On the matched first 2,182 ticks, windows with all four steps
80–100° dropped **259 → 0** (217,252 → 170,801 eligible steps). The full fixed
4,723-tick trace also had **zero** in 282,254 eligible steps. The remaining
≥45° single-tick windows were 304 → 5 over the matched span (five windows on
horse 1035, roughly 64–83°, already present in the drive; no clipping or look
target). The fixed trace's three three-tick wire windows join actual server
endpoints within .0004 blocks and include clipped terrace steps. Residual sway
is not zero; the repeated near-90° gallop symptom was absent in the measured
fixed trace. See `motion-prior.json`, `motion-matched.json`, `motion-full.json`
and the two `measure-wire-signed.json` candidate outputs.

## Scoped checks

All commands used Main's `mem-run.sh -m 12G`, `cargo test -p mc-core --lib`
with these filters and individual exit codes, on the branch:

| Filter | Result | Log (`receipts/CavalryYaw/`) |
| --- | --- | --- |
| `horse_keeps_its_` (test-only control, base product) | 0/2, exit 101: run-out flips back into the line; detour +90° then −90° | `scoped-control.log` |
| `battle::cavalry::tests` | 22/22, exit 0 | `scoped-battle__cavalry__tests-final.log` |
| `battle::ground::tests` | 19/19, exit 0 | `scoped-battle__ground__tests-mounted.log` |
| `entity_motion_tests::battle` | 9/9, exit 0 | `scoped-entity_motion_tests__battle-mounted.log` |
| `entity_motion_tests::move_facing` | 9/9, exit 0 | `scoped-entity_motion_tests__move_facing-mounted.log` |
| `entity_phase_tests::battle_rows_hold_facing_on_reversing_steps_and_rest_matches_full_step` | 1/1, exit 0 | `scoped-entity_phase_tests__battle_rows_hold_facing_on_reversing_steps_and_rest_matches_full_step-mounted.log` |

No existing assertion was changed. The original 60-tick escape deadline, the
opposite-step hold and the resolved-velocity wall-facing rule still pass.
