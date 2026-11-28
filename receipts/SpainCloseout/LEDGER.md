# SpainInteg closeout — the five rows the 2026-11-29 triage calls present on main

Lane `wt/SpainCloseout`, based on main `ea53d49ad` (the context SHA `05bd511fd` is its
ancestor). Rows: `SPAININTEG-F1-TERRAIN-REACH`, `SPAININTEG-F4-BUILDER-SHUN`,
`SPAININTEG-F5-RELEASED-CARRY`, `SPAININTEG-F6-PERIMETER-ROUTE`, `SPAININTEG-F7-DIAGNOSTICS`.
`SPAININTEG-F3-CONSTRUCTION-SUPPLY` and `SPAININTEG-REPORT-UNPORTED-WORK` are out of scope.

Evidence read: `receipts/SpainTriage/DISPOSITION-20261129.md`,
`receipts/D142/SPAIN-DISPOSITION.md`, `tools/harness/ledger_base_fixed.py`,
`tools/harness/regressions.py`, `tools/harness/ledger.py`, `docs/bugs/README.md`.

## 1. The mechanism, and why `BASE_FIXED` is not it

`BASE_FIXED` cannot close these rows and must not be extended:

* `tools/harness/ledger_base_fixed.py:1-6`: the set is frozen — "never add a row" — and
  holds only rows already `fixed` at base `ffd52010`, which predate `ledger promote`.
* `tools/harness/regressions.py:867` makes an extension a gate failure:
  `f'{ident}: reopened row is still in BASE_FIXED; remove it from ledger_base_fixed.py'`
  for every `BASE_FIXED` id whose status is `open`. Runtime proof on this tree:
  `python3 -m unittest tools.harness.test_regressions.LedgerToolTests.test_reopened_base_fixed_row_must_leave_the_list`
  → `OK` (1 test, 0.077 s). So adding an `open` row to the list turns `run regressions` red.
* `status = "fixed"` has exactly one writer, `python3 -m tools.harness ledger promote`
  (`docs/bugs/README.md`, "The `fixed` rule (single home)"); `ledger edit` refuses `status`
  and `promotion`, and a `fixed` row without its promotion receipt fails
  `regressions._promotion_errors`.

The only legitimate mechanism is therefore `ledger promote <ID>`. It needs, in order:
a `fix_commit` contained in HEAD (or `patch:<sha256>` with `--fix-patch`), at least one
registered ref, the refs **red** in a control tree with the fix's non-test hunks reversed,
and every ref green on the candidate. A row with `repro` in `manual`/`client` additionally
needs a graphical (`harness:<profile>:<verdict|scenario>`) ref and a passed real-client
`result.json` whose `tree` fingerprint is the candidate's (`README.md` rule 3;
`ledger.py:3033-3037`).

## 2. The scoped run on current main

```
tools/dev/mem-run.sh -m 12G python3 -m tools.harness ledger probe \
  SPAININTEG-F1-TERRAIN-REACH SPAININTEG-F4-BUILDER-SHUN SPAININTEG-F5-RELEASED-CARRY \
  SPAININTEG-F6-PERIMETER-ROUTE SPAININTEG-F7-DIAGNOSTICS \
  --out receipts/SpainCloseout/probe-20261129.json
```

tree `ea53d49ad`. `ledger probe` runs each row's registered refs through the same runner
`promote` uses (`ledger.run_refs`: nextest `-p mc-core -E 'test(=…)'` for `cargo:` refs,
`unittest` for `python:` refs), once per distinct ref, and writes the per-ref state to the
JSON named above.

Verdict (`probe-20261129.json`, `tree_head` `ea53d49ad2eb…`, `tree_stable: true`,
`client_run: false`; artifact `.analysis/validation/20261128T183129-ledger-probe-nczr_6rf`):

| row | refs | states | row verdict |
|---|---|---|---|
| F1 | 14 cargo | all `green` | `green` |
| F4 | 7 cargo | all `green` | `green` |
| F5 | 12 cargo | all `green` | `green` |
| F6 | 1 cargo + 6 python | all `green` | `green` |
| F7 | 2 cargo | all `green` | `green` |

`{'green': 5}`. Every registered ref executes and passes on current main, so none of the
five is a live bug on this tree: the triage's "present on main" is confirmed at runtime.
The row's registered refs are what runs in L2 for open rows already; this run is the
scoped, attributable record (a first attempt was discarded: a receipt written under
`receipts/` during the run changed the candidate fingerprint, and `probe` correctly
reported `tree changed during probe` instead of attributing results).

## 3. Per-row refs and provenance

All refs already registered on the rows; no new refs were invented. Provenance from
`git blame` on the lines the 2026-11-29 triage cites.

### `SPAININTEG-F1-TERRAIN-REACH` (14 cargo refs, `repro = "client"`)

`settlements::construction::terrain_tests::a_pit_deeper_than_the_reach_is_ramped_and_filled_by_a_walking_builder`,
`…::a_deep_pocket_and_open_floor_gaps_complete_on_the_farm`,
`…::a_hillside_far_above_the_roof_is_cut_by_a_stair_the_builder_climbs`,
`…::a_sealed_shaft_deeper_than_the_reach_is_a_named_refusal`,
`…::a_lot_within_the_old_limits_costs_the_terrain_plan_nothing`,
`…::late_lava_in_a_dry_fill_cell_is_refused_without_debit`,
`…::a_cut_under_a_late_falling_block_is_refused_without_debit`,
`…::a_cut_under_the_builders_feet_is_refused_without_debit`,
`…::a_fluid_source_that_needs_the_ramp_is_a_named_refusal`,
`…::a_ramp_step_outside_the_territory_is_refused`,
`…::the_terrain_rule_follows_the_cell_not_the_stage`,
`…::an_expensive_refusal_is_debited_from_the_shared_site_budget`,
`…::the_winner_recheck_is_debited_from_the_shared_site_budget`,
`…::a_deep_fill_snapshot_is_taller_than_64_and_survives`.

Behaviour on main is three production commits, not one: `de28aabb1` (terrain plan/ramps;
blame owns `construction_terrain.rs:805-900`), `cc3c9b697` (admission by the executor's
rules, live cuts), `17db23183` (real-work billing).

### `SPAININTEG-F4-BUILDER-SHUN` (7 cargo refs, `repro = "client"`)

`settlements::construction::stall_tests::a_builder_shun_lifts_on_its_game_tick_deadline`,
`…::a_frozen_simulation_does_not_lift_a_builder_shun`,
`…::a_sole_shunned_native_builder_is_still_assigned`,
`…::an_unshunned_retrain_candidate_is_bound_before_a_shunned_native_builder`,
`…::a_frozen_simulation_adds_no_builder_stall_window`,
`…::a_held_day_clock_does_not_stop_the_builder_stall_window`,
`…::a_released_builder_is_not_rebound_before_an_unshunned_builder`.

Provenance `fix_commit = "23444357e"` — the port commit the merge `2d1ecfe91` carries.
Blame gives it the `shun_list`/game-tick lines at `construction_builders.rs:257-295` and the
simulated-tick stall window in `construction.rs`.

### `SPAININTEG-F5-RELEASED-CARRY` (12 cargo refs, `repro = "client"`)

`settlements::construction::carry_release_tests::a_return_duty_reserves_only_its_addressable_physical_stock`,
`…::physical_handoff_is_bounded_by_the_duty_and_preserves_stack_components`,
`…::donor_arrival_and_handoff_share_the_exact_body_distance`,
`…::bank_crafting_is_preferred_to_a_released_resident_pickup`,
`…::a_handoff_leaves_the_unpaid_part_of_the_duty_recorded`,
`…::released_fences_unblock_full_bank_storehouse_next_cell`,
`…::worksite_release_returns_26_planks_and_the_next_builder_collects_all_four_fences`,
`…::a_smaller_duty_caps_the_handoff_before_the_remaining_haul`,
`…::a_bank_and_a_resident_in_one_cell_debit_the_selected_body`,
`…::two_debtors_in_one_cell_debit_only_the_selected_body`,
`core::native_checkpoint_crash_tests::persistence_drills::construction_carry_tests::released_construction_handoff_replays_both_carries_and_the_return_duty`,
`…::unpublished_construction_handoff_recovers_the_original_custody_and_duty`.

Behaviour on main is a chain: `3ebf01d11` (carry module), `0e10fea7e` (debit the selected
custody source), `c31777b9b` (reland after `7893475b7`; blame owns
`settlement_builds_carry.rs:18-40`), `102ed9d6a` (route plan from the caller's load).

### `SPAININTEG-F6-PERIMETER-ROUTE` (1 cargo + 6 python refs, `repro = "client"`)

`villager::building::site_reach_tests::a_builder_does_not_wait_beneath_a_neighbours_roof_stand`;
`python:tools.harness.test_retained_storehouse:RetainedWindowTests.test_window_reaches_the_next_work_shift_from_the_checkpoint_phase`,
`…:RetainedCadenceTests.test_off_shift_runs_large_batches_without_a_full_census`,
`…:RetainedCadenceTests.test_only_the_boundary_and_work_shift_pay_a_full_census`,
`python:tools.harness.test_gathering_audit:GatheringAuditTests.test_finalizer_without_block_frames_never_requests_an_empty_native_probe`,
`…:GatheringAuditTests.test_finalizer_without_census_keeps_real_block_preimages_and_no_warehouse_proof`,
`python:tools.harness.test_retained_storehouse:RetainedAcceptanceTests.test_transient_construction_ground_rejects_gate`.

Provenance `fix_commit = "ebba113ff"` (route goal in `villager/building.rs`, blame
`building.rs:378-406`, plus the retained-gate harness modules the six python refs import).

### `SPAININTEG-F7-DIAGNOSTICS` (2 cargo refs, `repro` corrected to `"source"`)

`settlements::construction::diagnostics_tests::planner_and_courtship_records_reach_the_phase_log`,
`settlements::decision_log::tests::courtship_summary_emits_once_per_eligible_window_per_town`.

Provenance `fix_commit = "48f36bfec"` (blame: `decision_log.rs:146-160` and its callers).

`repro` was changed `"client"` → `"source"` in this lane. The row's own text says these are
observability commits that "must not change behaviour", so there is no client surface whose
assertion could carry a graphical receipt — the same reason commit `2c9ad0213` gave when it
moved three harness-only rows from `client` to `source`. The check (a cargo test through the
real tick path) is the one `docs/bugs/README.md` allows for a source finding.

## 4. `ledger promote` on this tree — measured refusals

`python3 -m tools.harness ledger promote <ID> --dry-run`, tree `ea53d49ad`:

| row | refusals |
|---|---|
| F4 | `client-surface row has no real-client harness ref` (`artifact=.analysis/validation/20261128T182717-ledger-promote-gxx_qx53`) |
| F6 | `client-surface row has no real-client harness ref` |
| F1 | `no fix_commit recorded` (then, by the same rule, F4's refusal) |
| F5 | `no fix_commit recorded` |
| F7 | not run to completion: with `repro = "source"` it proceeds to patch mode, which §4.2 already measures as refused |

### 4.1 Client-surface gate (rule 3)

All of F1, F4, F5, F6 keep `repro = "client"` and register no graphical ref, so `promote`
refuses before any control work. That is not a paperwork gap: the ledger's own rule is that
a client repro is closed only by a real-client assertion.

### 4.2 The fix hunks no longer reverse (D131) — patch mode owed on all five

Measured with the harness's own splitter and the exact command `promote` runs
(`ledger.non_test_patch` then `git apply -R --check`, `ledger.py:3127`):

| commit | non-test/test files | reverse on HEAD |
|---|---|---|
| F1 `de28aabb1` | split refused: a `world_structure_operations.rs` hunk straddles its `#[cfg(test)]` module | — |
| F1 `cc3c9b697` | split refused: a `construction_terrain.rs` hunk straddles its `#[cfg(test)]` module | — |
| F1 `17db23183` | 4 / 0 | FAIL at `construction_site_refusals.rs:390` |
| F4 `23444357e` | 2 / 1 | FAIL at `construction.rs:2089` |
| F5 `3ebf01d11` | 3 / 0 | FAIL at `villager/building.rs:355` |
| F5 `0e10fea7e` | 4 / 0 | FAIL at `villager/building.rs:59` |
| F5 `c31777b9b` | 11 / 7 | FAIL at `villager/building.rs:66` |
| F5 `102ed9d6a` | 3 / 1 | OK — one piece of F5 only, not the row |
| F6 `ebba113ff` | 7 / 4 | FAIL at `villager/building.rs:14` |
| F7 `48f36bfec` | 9 / 1 | FAIL at `registry.rs:136` |

So even after a client receipt, `promote` refuses each row with
`fix no longer reverses on the candidate; use patch: mode`. The patch that closes a row is
then "the fix's non-test hunks forward-ported to the candidate: the HEAD equivalent of each
original hunk, nothing else", committed at `docs/bugs/fix-patches/<ID>.patch`, with a
`docs/bugs/promotions/<ID>.hunks.md` mapping every original hunk and every omission to (a),
(b) or (c). `SPAININTEG-F2-FOUNDING-OUTPOSTS` (fix_commit `patch:6aa595b8e…`) is the worked
example of that record already in the tree.

Two structural traps the patch must respect:

* F6: `ebba113ff` created `gathering_audit.py`, `retained_storehouse.py`,
  `growth_accounting.py`, `gathering_natural.py`, `growth_io.py` and `journal_witness.py`
  (`git log --diff-filter=A`). A straight reversal deletes them and the row's six python
  refs become unrunnable, so the carried hunks must be the dispatch in
  `villager/building.rs` and the modules stay as the kept-helper class (README, accepted
  kept-helper), with `proving_refs` naming the cargo ref that reds.
* F7: the same shape in `decision_log.rs` — its inline test module calls the module the
  reversal would delete, so the patch keeps `decision_log.rs` and reverses only its callers.

## 5. What each row needs next

1. A real-client assertion per row (F1, F4, F5, F6), registered as a graphical ref and run
   on a pinned release server of the promoting tree: candidates the profiles already expose
   are `buildings-qa:<blueprint>.L1_built` for F1's terrain admission,
   `civilization-seed-qa:funded_project_advances_within_a_day`,
   `…:street_completion_releases_the_builder` and
   `…:no_worker_stranded_past_the_simulated_boundary` for F4/F5's builder paths, and
   `buildings-qa:perimeter.wall_built` for F6. **Unproven**: none was run, and a candidate
   is only usable if reversing the row's guard turns it red and restoring turns it green.
2. The forward-ported `fix-patches/<ID>.patch` plus `promotions/<ID>.hunks.md` for all five.
3. `ledger promote <ID> --dry-run`, then the same without `--dry-run`.

Nothing here is a status flip by hand; no `status` or `promotion` field was touched.
