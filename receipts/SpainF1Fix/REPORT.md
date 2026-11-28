# SPAININTEG-F1-TERRAIN-REACH — review findings fixed

Base `187775ced` (wt/SpainD7Re, not rewritten); branch `wt/SpainF1Fix`.
Review under fix: `receipts/SpainF1Review/REPORT.md` (verdict: changes).

## (c) [P1] one admission/execution rule — fixed

**Change.** Execution classifies each cell, not the stage
(`crates/mc-core/src/villager/building.rs:421-461`):

* the floor row `y == floor` keeps the perimeter rule admission gave it: on
  ground at `floor - 1` a stand there has its feet at `floor`, and the strict
  fill-from-above rule never serves a cell at the stand's own feet plane;
* a deep fill (`y <= floor - SITE_BAND`) or a hillside cut is terrain by its own
  content;
* a fill inside the perimeter band is worked from above only in a stage the
  terrain plan ordered, read from the live stage every ask
  (`plugin_structures/settlement_builds.rs:1375-1397`).

The stage memo keyed by index and length is deleted
(`settlements/registry.rs`, field/type/method removed), so recovery cannot keep
a rule a same-size substituted set never had.

**Test.** `settlements::construction::terrain_tests::a_deep_pocket_and_open_floor_gaps_complete_on_the_farm`
(`crates/mc-core/src/settlements/construction_terrain_tests.rs:823-918`): the
shipped `farm` blueprint, a 12-deep pocket, and ground one row below the lot's
floor over the whole stand ring (door column included), so every stand in the
ring has its feet at `floor` and every unauthored floor cell is a real fill at
`floor`. Admission (`check`) accepts the lot; the Fill stage runs to completion,
the pocket and all open floor cells hold dirt, and one dirt is paid per fill.

**Red without the fix.** Worktree `wt/SpainF1CtrlA` at this head with
`villager/building.rs`, `plugin_structures/settlement_builds.rs` and
`settlements/registry.rs` taken from `187775ced` (old stage-wide rule and memo;
`terrain_lot` made `pub(crate)` for the kept test):
`stalled: pos=[12.83, 200.0, 14.80] next=Some([15, 200, 11])` — the first open
floor cell at the builder's own feet plane, exactly the review's counterexample.

**Green with the fix.** The same test on the final head passes.

## (e) memo keyed to stage contents — fixed by removal

**Change.** No cache. `executor::stage_has_terrain` reads the current record's
cells on every ask; the old `Registry::terrain_stage` memo and its
`(index, length)` key are gone (`settlements/registry.rs`).

**Test.** `the_terrain_rule_follows_the_cell_not_the_stage`
(`construction_terrain_tests.rs:2373-2420`): with the record pointed at its fill
stage, a deep cell is terrain and a floor-row cell of the same stage is not.

**Red without the fix.** Control A: the old stage-wide answer classifies the
floor-row cell as terrain (`terrain_lot(...).is_some()`), failing the test's
`is_none` assertion.

**Green with the fix.** Final head passes.

## (d) real-work debit and its control — fixed

**Change.** `crates/mc-core/src/settlements/construction_terrain.rs`:

* `PLAN_WORK = 4_000_000` cell visits bounds one lot's plan
  (`construction_terrain.rs:58,477-505,608-618`);
* every `covered_by` pass charges `cells.len()` and stops the plan when the
  bound is spent; `arrange` charges its cell-per-stand reads and `unserved`
  charges its cell reads and stand comparisons, so `units` is real work
  (`:482-499,613-618,755-776`);
* the sweep debits that work per candidate
  (`construction_site_refusals.rs:546`), for the winner re-check
  (`:625`), and for the materialisation's own check and plan
  (`:383-435`, `construction_preparation.rs:35-46,212-236`).

**Tests.** `an_expensive_refusal_is_debited_from_the_shared_site_budget`
(`:2255-2300`) and `the_winner_recheck_is_debited_from_the_shared_site_budget`
(`:2303-2371`).

**Red with the debits disabled.** Worktree `wt/SpainF1CtrlD`: candidate debit
and winner re-check debit removed. The refusal test fails:
`the refusal's work is debited beside the 148 examined candidates: spent 148`;
the winner test fails: `the winner re-pass plans the lot and pays for it: spent 0`.

**Green with the fix.** Final head passes both.

## (d) B2 control — replaced with a Git pre-image

Instead of the synthetic `return None`-for-all branches, worktree
`wt/SpainF1B2` at `ecdcb2269` takes the behaviour files
(`settlements/forestry.rs`, `settlements/construction_liquid.rs`,
`settlements/construction_preparation.rs`,
`settlements/construction_site_refusals.rs`, `villager/building.rs`) from
`ecdcb2269^` (Git pre-image), keeps `settlements/layout.rs`'s `door_outside`
helper and the commit's tests, and adds only inert test-support symbols (the
`reach` module declaration and a `TerrainBeyondReach` reason the pre-fix code
never returns). The module run reports 17 passed, 5 failed
(`receipts/SpainF1Fix/control-b2.log`):

* `a_fill_twelve_blocks_deep_is_paid_from_storage_and_completed` and
  `a_fill_thirty_blocks_deep_is_paid_from_storage_and_completed` — the order
  still waits for its site after 64 planning passes: the pre-fix admission
  refuses the lot (no site), the review's own symptom.
* `a_hillside_far_above_the_roof_is_cut_into_storage_and_the_building_completes`
  and `the_builder_walks_to_a_stand_that_reaches_a_deep_fill_cell` — same.
* `the_fill_below_the_floor_and_the_roof_block_are_levelled_within_reach` —
  `assertion left == right failed: a fill column 12 blocks deep is levelled
  inside the territory: left: Err(SurfaceUnavailable), right: Ok(12)`.

The pre-fix tree refuses a 12-block fill inside the territory at surface
discovery, which is the behaviour the commit changed; no hand-inserted branch is
involved.

## (b) late-lava test funded — fixed

**Change.** `late_lava_in_a_dry_fill_cell_is_refused_without_debit`
(`construction_terrain_tests.rs:2505-2541`) stocks 63 dirt before the advance,
so the material is real and the refusal is about the lava, not the bill.

**Green with the fix.** Funded, returns `Blocked`, storage and carry unchanged.

**Red without the fix.** Worktree `wt/SpainF1CtrlL` with the contained-lava fill
veto removed (`plugin_structures/settlement_builds.rs`): the test fails with
`Err(InsufficientItems)` instead of `Err(Blocked)` — removing the veto changes
the outcome, while the funded fix tree stops the paid placement.

## (e) persistence docs and the deep-fill snapshot — fixed

**Change.** `docs/architecture/persistence.md:266-274` now separates the snapshot
`reserved_footprint` (deepest fill to authored roof; a deep fill makes it taller
than the authored lot) from the working `settlement_preparation` box (also the
highest cut above the roof). The `MAX_BLUEPRINT_RESERVED_HEIGHT` comment
(`mc-script/src/world_structure_operations.rs:158-163`) says the same.

**Test.** `a_deep_fill_snapshot_is_taller_than_64_and_survives`
(`construction_terrain_tests.rs:2056-2112`): a 70-deep pocket yields
`reserved_footprint[1] > 64` and `<= 256`, its bottom is the deepest fill, its
top the authored roof, the working box matches, and the record validates. This is
a claim/format check, not a behaviour fix: it is green on the final head and has
no red pre-image (the defect was the document's claim; the existing
`a_seventy_high_reservation_survives_a_restart` covers the cut side).

## Row

`docs/bugs/rows/SPAININTEG-F1-TERRAIN-REACH.toml` `regression` now lists the
cargo references proven here. `status` is untouched. The real-client reference
is still missing and stays with Main.

## Validation (head `c4185bd477`)

* `python3 -m tools.harness run fmt` — PASS
  (`.analysis/validation/20261128T122532-fmt-b7tz0k_4`).
* `python3 -m tools.harness run code-health` — PASS
  (`.analysis/validation/20261128T122551-code-health-0_vakmp2`).
* `cargo test -p mc-core --lib settlements::construction::terrain_tests`
  (`--test-threads=1`) — 39 passed, 0 failed; the harness profile on the same
  tree also PASSes
  (`.analysis/validation/20261128T123214-test-923yiwvh`).
* Controls: `wt/SpainF1CtrlA` (per-cell rule + memo reverted) — farm stalls at
  `next=Some([15,200,11])`, memo test red; `wt/SpainF1CtrlD` (candidate and
  winner-recheck debits removed) — both budget tests red; `wt/SpainF1CtrlL`
  (late-lava veto removed) — `Err(InsufficientItems)` instead of `Err(Blocked)`;
  `wt/SpainF1B2` (ecdcb2269 pre-image) — 17 passed, 5 failed, log
  `receipts/SpainF1Fix/control-b2.log`.

## Gaps

* A real-client reference for the row is still missing; Main owns it
  (`repro = "client"` admits no promotion without it).
* The committee's "cannot complete" counterexample was reproduced end to end
  only with the stand ring's ground lowered (the fixture's raised blocks would
  otherwise let the builder stand above the floor row); the fixture shape is
  documented in the test.
