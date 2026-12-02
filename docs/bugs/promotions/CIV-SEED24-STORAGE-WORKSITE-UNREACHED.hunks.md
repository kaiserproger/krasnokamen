# CIV-SEED24-STORAGE-WORKSITE-UNREACHED — fix-hunk map

The reversal patch `CIV-SEED24-STORAGE-WORKSITE-UNREACHED.patch` is selected from the real
production hunks between base `74ceb06d11` and reviewed fix
`7b4c445b1da881a16139186fd2990e7625dde21a`. It contains only behavior-carrying dispatch/watch
hunks, forward-ported to the integrated candidate. SHA-256:
`2192574824cb4bb5884949f37368bfb52088c9386021cf68b3e407bbc37b42d9`; the row records that digest
as `fix_commit = "patch:2192574824cb4bb5884949f37368bfb52088c9386021cf68b3e407bbc37b42d9"`.
Tests, harness code and docs are absent from the reversal.

## Carried production behavior

| file | original fix hunk carried |
|---|---|
| `settlements/construction.rs` | Compute `navigating` from the incumbent's committed project route; pause rather than erase idle during valid progress; defer threshold recovery to the project's own real admission. |
| `villager/building.rs` | Mark admission immediately before `executor::fetch` / `executor::advance`, reset the stall window after a successful fetch, and retain refusal handling. Recovery-only and other early returns remain unmarked. |

Every minus line is the real pre-fix text from the base-to-tip production diff. There is no stub,
constant-false helper, or synthetic default implementation.

## Original hunks intentionally retained on both trees

The full base-to-tip reversal cannot compile the retained tests. Per `docs/bugs/README.md` reason
(b), these APIs and their required constructors stay present on both trees while all product
callers that implement the observed recovery behavior are reversed by the carried hunks:

- `construction.rs`: `pub(crate) mod builders`, `BuilderWatch.recovery_admission`, its `None`
  construction, and clearing on canonical progress. The kept field is inert without the reversed
  watch/admission dispatch.
- `construction_builders.rs`: `route_progress`, `RecoveryAdmission`, `defer_for_admission`,
  `note_admission` and `note_fetch_progress` remain as kept helpers/types. The retained tests call
  `note_admission` and name `RecoveryAdmission` directly. No reversed product caller invokes them.
- `villager/brain.rs`: work-target ownership tracking remains because the route regression reads
  the committed `work_navigation` state to construct the real route condition.
- `villager/building.rs`: `WorkNavigation`, `selected_target`, `project_route` and
  `ready_for_admission` remain; only the real fetch/placement notification calls are reversed.
- `villager/mod.rs` and `villager/persistence.rs`: the `serde(skip)` field, default and journal
  `None` constructors remain. Removing them would break the retained test target rather than test
  recovery behavior.

This is the accepted kept-helper/API class, not an assertion-side fixture: the control's seven
proving tests fail at their own assertions below.

## Observed compile and red control

Control worktree: `runtime/wt/StorageWorksiteControl`, integrated head `6172f49298` with only the
above patch reverse-applied. The retained `mc-core` lib test target compiled successfully. Receipt:
`runtime/wt/StorageWorksiteControl/.analysis/validation/20261201T190433-test-wy1gc_mg/test.log`.
The complete stall binary ran 27 tests: 20 passed and seven proving refs failed as follows.

| proving ref suffix | observed own-assertion failure |
|---|---|
| `route_progress_defers_builder_stall_recovery_until_movement_stops` | `construction_stall_tests.rs:181`: left `None`, right `Builder` — valid route progress was not deferred. |
| `alternating_panic_and_partial_return_preserves_stall_idle_timing` | `:894`: idle 2980 instead of 2960 — a partial return erased rather than paused prior flee time. |
| `arrived_builder_gets_its_placement_attempt_before_stall_release` | `:290`: builder `None` instead of `Builder` at the arrival admission. |
| `eighth_project_waits_twenty_eight_ticks_for_its_own_admission` | `:547`: idle 0 instead of 3000 — the +20 watchdog released before the +28 admission. |
| `supply_arrival_gets_its_fetch_before_stall_recovery` | `:666`: builder `None` instead of `Builder` before the real fetch. |
| `recovery_only_admission_does_not_consume_pending_work_attempt` | `:394`: `None` instead of `Pending(uuid)` because recovery deferral was absent. |
| `lost_ready_incumbent_invalidates_pending_admission` | `:744`: the old incumbent's `Pending(uuid)` survived unbinding. |

`panic_route_progress_does_not_defer_builder_stall_recovery` stayed green on the behavior-only
control: with the route-pause dispatch absent, a panic route releases just as it did before the
fix. It is therefore a non-flipping guard, remains in `regression`, and is removed from
`proving_refs`; it is not counted as red evidence. The seven refs above are the complete cargo
proving set; the timed graphical ref below is the eighth proving ref.

Integrated restore evidence on clean head `6172f49298` is
`runtime/solaris/.analysis/validation/20261201T165714-test-v4wpn9nv`: all 27 stall tests passed.
The real ledger restore must remain green on the final frozen selector tree.

## Graphical proving ref: timed original-route control

`harness:civilization-seed-qa:storage_worksite_replay` uses the exact preserved original world via
`KRASNOKAMEN_STORAGE_WORKSITE_REPLAY=/run/media/kaiserroman/games/solaris-work/host-migration-20261201.s7KWM6/evidence/StorageWorksiteDiag/validation/20261201T123911-civilization-seed-qa-bwoyksp_/world`.
The retained world begins after the historical first release, so the original short replay was only
candidate evidence. The spent generic-gate 84k acceptance diagnostic is removed: only this selector
reads `KRASNOKAMEN_STORAGE_WORKSITE_REPLAY`; other selectors ignore it and retain their prior bounds,
signatures and behavior. The registered selector creates a genuinely timed threshold crossing through
real entity state, without writing any navigation or project field:

1. Start the retained server with `--start-frozen`, before startup reconciliation can replace its
   incumbent. With the world still frozen, read the live project, resolve that builder among the six
   original residents by UUID, live `Pos` and presented name metadata, then set `NoAI:1b`. Identity
   scans advance 25 on-shift ticks, so the hold advances 2935 more: 2960 total. The original project
   remains bound to Ирина (`63c408b1-cd3f-7e58-72ae-41317235751d`) at Prepared 0/139 with no
   recovery.
2. Freeze again, teleport that builder to the historical tick-98014 route start
   `[120.5,72,-289.5]`, restore `NoAI:0b`, and unfreeze. The fixture writes no path, waypoint,
   navigation target, progress counter, project or route state.

The real-promote old-behavior receipt `20261201T235809-civilization-seed-qa-8z_2gm45` is RED at
`storage_replay_no_false_worksite_recovery`. Twenty ticks after the restore, the real builder had
moved from `[120.5,72,-289.5]` to `[120.30000001192093,72,-289.30000001192093]`, had navigation
target `[101,68,-160]`, `navigation_failed=false`, 50 cobblestone and work=0. The log's
`shift_ticks=3000` records the real threshold, yet old behavior reported `worksite_unreached` and
`builder_released`. This is valid movement on the original long route, not a launch failure or a
fabricated verdict.

The real-promote candidate receipt `20261202T000423-civilization-seed-qa-v9326k0h` is GREEN: the
same timed fixture passed `storage_replay_original_present`, `storage_replay_original_advanced`,
`storage_replay_no_false_worksite_recovery`, and `storage_replay_timed_fixture_valid`; no recovery
occurred, and the original project reached Building 7/139 after 320 post-restore ticks. The prior
candidate receipt `20261201T184713-civilization-seed-qa-jzkenkv0` remains the original 0/139→67/139
no-recovery proof. The graphical ref is in `proving_refs` and its proving assertion is
`storage_replay_no_false_worksite_recovery`.

Real promotion `20261201T234435-ledger-promote-c64c84td` at clean head `5cb3ae81cfb1` records all
seven cargo proving refs RED with their own assertion failures on the exact reversed fix and GREEN
on restore, together with the graphical RED/GREEN pair. The panic-route guard is GREEN on both trees
and is not a proving ref. The committed `CIV-SEED24-STORAGE-WORKSITE-UNREACHED.json` is byte-identical
to that run's `promote.json`.

Main's full `20261201T173210-civilization-seed-qa-8t5mtdto` result is non-equivalent:
`second_building=true` came from a lumber camp, original `[96,66,-158]` never appeared, and a
different Storage `[28,68,-168]` remained Prepared 0/139. Generic `second_building` is neither the
row's selector nor its proof.
