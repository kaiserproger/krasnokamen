# SPAININTEG-F4-BUILDER-SHUN — control run (measured 2026-11-29)

Tree: `wt/CorePromote4` at `42c2bb8fb` with
`docs/bugs/fix-patches/SPAININTEG-F4-BUILDER-SHUN.patch` applied in reverse
(`git apply -R`). No promotion was run: `repro = "client"` with no graphical ref
refuses at rule 3 (CivReceipts owns that receipt).

Command (under `mem-run.sh -m 12G`):

```
cargo test -p mc-core --lib settlements::construction::stall_tests
```

Result: `14 passed; 5 failed`, the five reds at the row's own assertions:

```
test settlements::construction::stall_tests::a_frozen_simulation_adds_no_builder_stall_window ... FAILED
thread ... panicked at crates/mc-core/src/settlements/construction_stall_tests.rs:941:5
test settlements::construction::stall_tests::a_released_builder_is_not_rebound_before_an_unshunned_builder ... FAILED
thread ... panicked at crates/mc-core/src/settlements/construction_stall_tests.rs:1050:5
test settlements::construction::stall_tests::an_unshunned_retrain_candidate_is_bound_before_a_shunned_native_builder ... FAILED
thread ... panicked at crates/mc-core/src/settlements/construction_stall_tests.rs:1127:5
test settlements::construction::stall_tests::a_frozen_simulation_does_not_lift_a_builder_shun ... FAILED
thread ... panicked at crates/mc-core/src/settlements/construction_stall_tests.rs:1162:5
test settlements::construction::stall_tests::a_builder_shun_lifts_on_its_game_tick_deadline ... FAILED
thread ... panicked at crates/mc-core/src/settlements/construction_stall_tests.rs:1184:5
```

Green on the reversed tree (therefore excluded from `proving_refs` as
structurally non-proving; both green on HEAD): `a_sole_shunned_native_builder_is_still_assigned`,
`a_held_day_clock_does_not_stop_the_builder_stall_window`.

Restore: the same patch applied forward; worktree clean, patch `-R --check`
passes on HEAD.

Graphical ref still owed by CivReceipts (candidates, unproven):
`civilization-seed-qa:funded_project_advances_within_a_day`,
`civilization-seed-qa:street_completion_releases_the_builder`,
`civilization-seed-qa:no_worker_stranded_past_the_simulated_boundary`.
