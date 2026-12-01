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
`proving_refs`; it is not counted as red evidence. The seven refs above are the complete
`proving_refs` set.

Integrated restore evidence on clean head `6172f49298` is
`runtime/solaris/.analysis/validation/20261201T165714-test-v4wpn9nv`: all 27 stall tests passed.
The real ledger restore must remain green on the final frozen selector tree.

## Focused client evidence and non-proving boundary

`harness:civilization-seed-qa:storage_worksite_replay` uses the exact preserved original world via
`KRASNOKAMEN_STORAGE_WORKSITE_REPLAY=/run/media/kaiserroman/games/solaris-work/host-migration-20261201.s7KWM6/evidence/StorageWorksiteDiag/validation/20261201T123911-civilization-seed-qa-bwoyksp_/world`.
The candidate must pass all three assertions: `storage_replay_original_present`,
`storage_replay_original_advanced`, and `storage_replay_no_false_worksite_recovery`. The candidate
receipt `20261201T184713-civilization-seed-qa-jzkenkv0` observed the original Storage
`[96,66,-158]` and the same builder advance from Prepared 0/139 to Building 67/139 in 300 ticks,
with no new worksite recovery.

The replay starts after the historical first release. It is candidate client evidence, not a
control guaranteed to flip during the 300-tick window, so it is excluded from `proving_refs`.
`proving_assertions` still maps it to `storage_replay_no_false_worksite_recovery` for coverage.
If the ledger rejects this non-proving form, the exact refusal is evidence; the row must not be
weakened to force promotion.

Main's full `20261201T173210-civilization-seed-qa-8t5mtdto` result is non-equivalent:
`second_building=true` came from a lumber camp, original `[96,66,-158]` never appeared, and a
different Storage `[28,68,-168]` remained Prepared 0/139. Generic `second_building` is neither the
row's selector nor its proof.
