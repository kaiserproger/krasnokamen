# A9 retained-world growth diagnosis

## Scope

Two bounded continuations of copies of the stopped seed-100 A9 world, not fresh
36-day trials. Both use the later worktree source `0cc762d3ab91` plus temporary
instrumentation, native client `9252cc625802`, normal 1.0 multipliers, the
scene-slot and mem-run. Source checkpoint markers were unchanged. The first
ran three 4000-tick sprints; the second ran one 4000-tick sprint with the
explicit `settlements::construction=debug` target. Results and logs:
`.analysis/a9-retained-observer/{result.json,server.log}` and
`.analysis/a9-retained-site-diagnostic/{result.json,server.log}`. Pin SHA-256
`96a81d274325605ffeb8aadfe630deb36ae3ccdb4d50b9fe0620260323b8f5c1`.
A third 4000-tick copied-world continuation at pin
`0cc762d3ab91-4848a1d5-server-x86_64-unknown-linux-gnu-incr` logs individual
lot predicates in `.analysis/a9-retained-lot-diagnostic/server.log`.
The client used the prior trial's isolated XDG data directory rather than a
new private data directory; this is a replay limitation. No result claims a
fresh-world or original-pin regression.

## Birth gate

The roofed physical POI count became known after startup: 18 beds for 18
residents. During ticks 899052–900252 courtship counted 426 compatible pairs,
211 ration-cadence waits and 215 bed searches; all 215 returned `no_candidate`,
zero `found`, zero route failures or budget deferrals, zero starts and zero
births. At tick 901200 each of 18 adults had a home; nine had 12 available food
points and nine had zero. Thus town storage is not a proxy for individual
rations, but food alone does not explain the observed failed bed searches.
This is evidence about this copied continuation, not every earlier trial tick.

## Planner and geometry

The priority House bill is funded, and planner verdicts are
`no_admissible_project`, not `no_builder`. There are 15 eligible upgrades and
zero funded upgrades in sampled passes. The House sweep is not stuck: its
cursor advances to 64 then 128, then the final 22 frontages complete the
150-frontage sweep with no held candidate and zero recorded restarts. The
priority and ordinary scans may walk the same House sweep during a pass; a
sampled priority `sweep_incomplete` followed by ordinary `sweep_empty` is not
proof of a scheduling stall.

For one repeating complete 150-frontage cycle, rejection counts are
`LotGeometry=110`, `BuildingBuffer=24`, `ProtectedFloor=10`,
`SurfaceUnavailable=4`, `LiquidInWork=1`, `LiquidAccess=1`. A rejection is
one attempted frontage, not proof that terrain elsewhere in the settlement is
unusable. `LotGeometry` includes footprint, door/verge sampling and walking
step refusals. The separate lot trace samples repeated attempts and multiple
blueprints, so its raw line counts cannot be treated as 150 unique lots.

The House's L1 occupied layers are 7×7, but `Blueprint::footprint` reserves
the maximum extent over all levels: L2 is 11×7 and L3 is 11×8. The planned
unrotated footprint is therefore 11×8, or 8×11 after rotation. Its door must
face a reached street across a verge, the full footprint must lie in `Lot`
columns, and the door/verge must be walkable. The anchor is `[116,71,5]` and
the road-grid period is 28 blocks.

* Rejected frontage `[135,70,4]`, normal `[0,-1]`, plans x=132..142 and
  z=−5..2. Column x=142 is the reserved verge (offset 26 modulo 28 is −2),
  so the footprint violates the current all-Lot rule.
  A hypothetical 7×7 L1 footprint with the same door would fit the grid
  at x=132..138,z=−4..2, but it overlaps the existing plaza
  x=135..141,z=−8..−2. It is therefore not evidence of safe infill even if
  future-level reservation were dropped.
* Rejected frontage `[117,74,24]`, normal `[1,0]`, plans x=119..126 and
  z=21..31. Column z=31 is a verge for the same reason.
* A completed Spanish house in the original run, building 4294967333 at tick
  274668, has certified bounds x=92..98,z=51..57. Its unrotated full footprint
  x=92..102,z=51..58 lies on Lot columns, unlike the two rejected examples.
* One `BuildingBuffer` example at origin `[134,70,-8]` overlaps the existing
  Spanish plaza's certified x=135..141,z=−8..−2. The authored-building rule
  requires at least one clear horizontal column and ignores vertical separation;
  this example is a real overlapping footprint, not merely a tight gap.

These examples show no mismeasurement under the existing rules. They do not
prove that all other rejections are appropriate, that no other terrain could
be made reachable, that loosening a rule is safe, or that a different fixture
would found a daughter. No product rule, threshold, or `daughter_founded`
assertion was changed. No fix, regression, or daughter founding is claimed.
