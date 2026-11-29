# F4/F6 discriminating fixture investigation

Both rows remain open. No new graphical run, registered pin, red/green pair, or
fixture is claimed by this investigation. The inspected base is
`1033fa2b2d60` in `wt/F4F6Fixtures`. This document records the remaining
preconditions, not a promotion receipt.

## F4 — `SPAININTEG-F4-BUILDER-SHUN`

The earlier scene at `23643f13385ecbcc9b5c2ea31ab0ffeef4d029b2` passed
on both sides: see `receipts/F4F6Scenes/LEDGER.md` for its two result paths,
server pins, builder names, and its undiscriminating changed-builder check.
Those pins were not registered against this tree. No earlier result is a pair
for this investigation.

The missing fixture is not merely two visible villagers. `assign_builder` in
`crates/mc-core/src/settlements/construction_builders.rs:223-310` considers
resident status, native-builder or retrain eligibility, existing project
bindings, recent storage-route failures, and a `probe_storage` route before
binding. A discriminating live fixture must establish that the just-released
incumbent **and** a distinct alternative both satisfy those checks at the same
assignment decision, and identify their UUIDs and the project's builder after
that decision. Project UI builder names alone do not establish these facts.
The existing native basin scene creates and binds exactly one villager
(`tools/harness/backends/basin_builder.py:37-53`); its physical trap and
single-resident progress check cannot establish the required pair.

A separate clock witness must hold the work shift, seed a stalled episode,
measure simulation time across the hold and release, and assert the release
boundary, not infer it from elapsed wall time. The intended window is 3,000
simulated shift ticks; shun lasts 24,000 simulated ticks
(`construction.rs:2166-2176`). `BuilderWatch` is runtime-derived and not
persisted (`construction.rs:2183-2200`), so copying a checkpoint alone does
not seed a known watch. A live fixture and an observer of eligibility/watch
state at the decision boundary are still missing; neither is supplied by the
existing basin scene or project dialog. The existing internal tests explicitly
probe both candidates and exercise held ticks, but their cargo controls are not
a real-client pair: see `receipts/CorePromote4/SPAININTEG-F4-BUILDER-SHUN/control.md`.

## F6 — `SPAININTEG-F6-PERIMETER-ROUTE`

The F3 retained checkpoint has a completed church, not the required active
project, as recorded in `receipts/F4F6Scenes/LEDGER.md`. Historical screenshots
or intermediate entries in a run's `run.json` are not resumable checkpoint
states. The final `culture_completed` fields of the saved
`diag-99b3bf0154da-seed100-x4-d12`, `diag-2e2213ce7-seed100-x4-d12` and
`fresh-seed100-x4-d12` trial receipts also list `spanish_church`; the interrupted
`integ-r1` receipt reports church completion at tick 83028 before its last
snapshot at 179016 (`receipts/SpainFounding/SPAIN-INTEG-TRIALS.md`). None is
evidence of the needed active church at its retained endpoint.

The existing internal fixture starts an active church and advances it to its
last roof cells, builds a six-high wall, positions the builder beneath it, and
asserts the actual chosen goal is walkable
(`crates/mc-core/src/villager/building_site_reach_tests.rs:131-222`). The
corresponding reversed cargo test failed at the route assertion on the earlier
`42c2bb8fb` tree; see
`receipts/CorePromote4/SPAININTEG-F6-PERIMETER-ROUTE/control.md`. That is not
a client observation. The native basin fixture instead orders a house and
observes a trapped builder's eventual project progress; it neither fixes the
next roof cell nor observes the selected route goal. A reproducible live
active-project state with a verified unreachable nearest roof stand and a
verified reachable alternative, plus an observer of the chosen route or an
independently discriminating visible outcome, is still missing. Merely adding a
wall to the completed church, or treating an actor's position as its navigation
goal, would not satisfy the assertion.

## Pair status

No candidate or reversal pin was registered for this tree and no `result.json`
was produced here. There are consequently no new run IDs or measured values to
report. Existing control patches and their preimage maps are under
`docs/bugs/fix-patches/` and `docs/bugs/promotions/`; future pairs must use the
same frozen fixture tree and identical assertions on the candidate and each
fix-only reversed server, register each pin, and retain the exact result paths.
