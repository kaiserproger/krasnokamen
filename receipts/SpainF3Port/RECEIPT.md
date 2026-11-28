# SpainInteg family 3 construction supply — port, review amendments, controls

Row `SPAININTEG-F3-CONSTRUCTION-SUPPLY` (`docs/bugs/rows/…`). Worktree
`wt/SpainF3Port`, base main `05bd511fd`. Source series on `wt/SpainInteg`
`99b3bf0154da`: `2e2213ce7`, `1fd4bc9f6`, `ed0697168`, `6fb805771`. Port
source and its controls: `wt/SpainD7Re@d3a9336bf`,
`receipts/SpainD7Re/REPORT-F3.md`.

No behaviour was re-invented: the ported content is the `wt/SpainD7Re`
content (`smelting.rs`, `smelting_cache.rs`, `construction_crafting.rs`,
`registry.rs`, `persistence.rs`, `datapacks.rs`, `smelting_disk_tests.rs`,
`construction_smelting_tests.rs`, `smelting_tests.rs`,
`mc-inventory/src/furnace.rs`), modulo the review amendments below, and the
ported test files differ from the parked originals only in import paths
(`mc_inventory::furnace` instead of `crate::inventory::furnace`,
`mc_domain::EntityId`, `JournalWriter::open_recovered_test`) and one executor
adaptation (`executor::fetch(..., executor::Pickup::bank(at), item)`).

## Contract the parked tests express

| behaviour | test | pins |
|---|---|---|
| active-bill stone smelting | `smelting_bricks_unblocks_strict_joint_house_funding` | a stone batch (8 cobble + 1 fuel) unblocks the joint house bill without abandoning the project; builder keeps 5 bricks, the grid surplus returns to stock |
| demand, shared gap | `smelting_needs_active_demand_and_shares_the_exact_gap_across_tenders` | no task without an active stone bill; same-tick tenders share one uncovered unit; stock+in-flight equals the bill exactly |
| stocked derivatives first | `smelting_uses_stocked_stairs_walls_and_bricks_before_expanding_batches` | stairs/walls request stone for their common brick input only after stocked derivatives are counted |
| fuel preference and bill protection | `smelting_prefers_charcoal_in_another_bank_and_refuses_bill_fuel` | reachable charcoal beats a nearer spare fuel; no cobble fetch when the bill is blocked by a missing fence input; no bill input is spent as fuel |
| quantity-based reservation | `smelting_spends_surplus_coal_while_unplaced_torches_stay_funded` | 8 stone smelt from surplus coal while the five unplaced torches keep their two coal |
| shortfall | `smelting_larger_masonry_bill_stalls_at_the_unplaced_torch_reservation` | a 24-stone bill with one surplus coal cooks 8, stops at the torch reservation; supplying two coal completes it |
| unreadable bill (stone) | `smelting_returns_stone_supplies_and_waits_when_the_active_bill_is_unreadable` | with the bill unreadable, the stone load returns its fetched supplies and the tender waits; restoring the bill resumes |
| rounded batches | `smelting_rounds_explicit_bricks_and_derived_bricks_together` | direct and derived brick needs round together into two grid batches, not two separately-rounded ones |
| unreadable bill (iron) | `smelting_keeps_iron_running_when_an_active_bill_is_unreadable` | iron keeps the ordinary fenced supply and loads paid fuel when the bill cannot be read |
| mixed-product custody | `smelting_iron_and_stone_race_for_one_furnace_without_losing_custody` | both products claim their independent units in one tick; the loser returns supplies; the furnace keeps exactly one batch |
| WAL custody | `stone_smelting_wal_fetch_and_checkpoint_mid_cook_conserve_custody` | a mid-cook stone task survives fetch/checkpoint/WAL replay as `(Stone, Load)` with its receipts |
| task product decode | `saved_smelting_task_converts_only_absent_product_and_preserves_receipts` | absent product converts to iron; an explicit `null` refuses; receipts are preserved |
| recipe install facts | `recipe_install_refreshes_settlement_smelting_facts` | iron and stone facts are resolved independently and an installed replacement re-resolves |
| registry fact | `iron_smelting_fact_tracks_first_matching_recipe_and_tags` | first native furnace match, tag matching, one-to-one result only |
| amended: plain identity | `smelting_reserves_bill_fuel_by_plain_identity_not_modelled_stacks` | a modelled twin is not surplus; surplus coal still smelts while bill coal and plain sticks stay reserved |
| amended: batch remainder | `cancelling_the_bill_returns_the_batch_remainder` | a cancelled bill's uncooked remainder returns to the bank, leaving the furnace usable |
| amended: shortfall cleanup | `smelting_larger_masonry_bill_stalls_at_the_unplaced_torch_reservation` | the stalled 16-cobble remainder returns to storage instead of locking the furnace |

`run2_actual_house_admission_after_stone_smelting` is `#[ignore]` in the
source series: it needs a disposable run-2 copy (`SPAIN_COPY_WORLD`,
`SPAIN_RUN_PLUGINS`) at checkpoint 309939 and belongs to a scene lane.

## Where it landed on main

- `crates/mc-core/src/registry.rs` — `Product` (`Iron`, `Stone`, `Collection`,
  `TENDED`), `SmeltingRecipe`, per-product `smelting` table,
  `preferred_furnace_fuel` (`coal`, `charcoal`), `resolve_smelting` through
  `mc_inventory::furnace::{cooking_recipe, cook_time}` (first match, one-to-one
  result only). Types live beside the table so D65 keeps its inbound-path
  ceiling; `villager::smelting` re-exports them.
- `crates/mc-core/src/villager/smelting.rs` — `Task.product` plus the
  `SavedTask` decoder (absence = iron, explicit null refuses, collection cannot
  load), per-product budget/tender, `FuelBudget` (`Surplus`/`Unrestricted`),
  `fuel_budget`, `may_fuel`, coal/charcoal-preferring `fuel_source`, quantity
  bounds in `load`/`insert`, and `recover_batches`.
- `crates/mc-core/src/villager/smelting_cache.rs` — per-product `Budget`,
  recipe-index identity in the slice validity guard, rate-limited
  `warn_unreadable_fuel_bill`, and the derived `batches` ownership map.
- `crates/mc-core/src/settlements/construction_supply.rs` — `stone_demand`,
  `free_build_stock` (plain identity), `furnace_fuel_surplus`; re-exported from
  `construction.rs` as `construction::stone_demand` / `furnace_fuel_surplus`
  (construction.rs kept under its code-health item ceiling: 1161/1169).
- `crates/mc-core/src/settlements/construction_crafting.rs` — `StoneRecipe`
  chain, stock-aware `Index::stone_demand`, `reserve_fuel_inputs` /
  `reserve_recipe_inputs`.
- `crates/mc-core/src/settlements/inventory.rs` — `unreserved_plain_stock`.
- `crates/mc-core/src/villager/persistence.rs` — `KrasnokamenSmelting`: absent
  tag means no task, absent product means iron, explicit null refuses.
- `crates/mc-inventory/src/furnace.rs` — `cooking_recipe`/`cook_time` public
  for the cross-crate caller.
- Docs: `docs/settlements/construction.md`, `docs/architecture/persistence.md`.

## Review amendments (committee-sol, changes requested)

1. **Bill fuel must use the smelter's identity.** The reservation pool merged
   plain and modelled stacks by base id while `fuel_source` only moves plain
   stacks. `free_build_stock` now builds its pool from
   `unreserved_plain_stock` (plain slots only, same reservation floor), so a
   modelled twin can no longer sell a plain item as surplus. Test:
   `smelting_reserves_bill_fuel_by_plain_identity_not_modelled_stacks`.
2. **A dead batch must not lock a furnace.** `insert` records what the town
   placed (`smelting_cache::Cache::batches`, derived, never persisted; the
   record stores the settlement and clamps to what the furnace still holds).
   `recover_batches` returns exactly that remainder through `take` (the normal
   fenced inventory transaction) into the tender's carry and deposits it when
   the bill is gone/over-committed or the furnace is unlit, unfuelled and
   unfundable. Player items are never touched: only the town's own insertion
   count is recoverable, and a restart cannot return what it cannot prove.
   Tests: the shortfall test's furnace-cleanup assertions and
   `cancelling_the_bill_returns_the_batch_remainder`.
3. **Controls redone.** Each control is a targeted reversal of one real
   pre-image hunk with the test's premises intact; see the control table. The
   race test's furnace-custody assertions are pre-existing `load`/`insert`
   guards (green in both trees) — the F3-specific half is the independent
   stone claim and the shared-tick budget, which the demand control pins. The
   `spends_surplus_coal` test discriminates the demand/rounding chain, not the
   reservation quantity; the reservation quantity is controlled by the
   shortfall test. Both statements are recorded rather than claiming a red the
   code cannot produce.
4. **Coverage restored and report corrected.** `datapacks` re-checks that
   replacing an already-installed iron recipe re-resolves (`37 → 53`) and that
   the stone count-2 recipe refuses. `receipts/SpainD7Re/REPORT-F3.md:78` said
   the scenarios drive `tick::run_tick`; they use `tend` (work admission) and
   `tick_furnaces` (the real furnace transition), as
   `construction_smelting_tests.rs:76-104` shows. No `tick::run_tick` is used.

## Validation on the branch

All heavy commands ran through `tools/dev/mem-run.sh -m 12G` (target slot
`targets/slot-f`, `KRASNOKAMEN_DISK_GC_BELOW_GB=0` for the control series).

| check | command | result |
|---|---|---|
| format | `python3 -m tools.harness run fmt` | PASS (artifact `20261128T185839-fmt-pk5htg6u`) |
| code-health | `python3 -m tools.harness run code-health` | exit 0; `settlements/construction.rs` 1161 items (ceiling 1169) |
| doc links | `python3 tools/doclinks.py` | exit 0 |
| scoped suite | `cargo nextest run -p mc-core --lib settlements::construction::smelting_tests villager::smelting datapacks::settlement_smelting_tests registry::tests::iron_smelting_fact` | 42/42 passed on `b1457157c` |

## Controls (red on the head)

Each file is a one-hunk reversal of the real pre-image, kept in
`receipts/SpainF3Port/controls/`; `git apply <file>`, run the listed tests,
`git checkout -- crates/mc-core/src`. The same tests are green on the head
(table above and the per-fix runs recorded in the commits).

| control | reverses | red at |
|---|---|---|
| `control-wal-encoder` | the task's product is not written (`#[serde(skip_serializing)]`), the parked pre-image shape | WAL replay expects `(Stone, Load)` and decodes `Iron` (`smelting_disk_tests.rs:376`); the decode test's identity assertion fails (`:446`) |
| `control-fix1-merged-identity` | `free_build_stock` merges modelled and plain stacks again | the identity test sees a task start with no real surplus (`construction_smelting_tests.rs:653`) |
| `control-fix2-no-recovery` | the tender no longer calls `recover_batches` | shortfall cleanup (`:487`) and the cancelled-bill return (`:586`) red |
| `control-reservation-noop` | `furnace_fuel_surplus` stops reserving bill inputs | the 24-stone bill cooks 24 with 3 coal instead of stopping at 8 (`:484`, left 24 right 8) |
| `control-charcoal-first-compatible` | `fuel_source` returns the first compatible fuel in bank order | "reachable charcoal wins over nearer spare fuel and every bill input is retained" (`:393`): the spare blaze rod is burned instead of the charcoal |
| `control-iron-fallback-none` | `fuel_budget` drops the unreadable-bill iron fallback | iron never starts, `.smelting.unwrap()` (`:816`) |
| `control-stone-demand-direct-only` | `Index::stone_demand` counts direct stone cells only | "surplus coal must smelt eight stone…" (`:434`), stocked-stairs demand (`:303`), and the rounding test red |

Exit codes: 100 means nextest saw failing tests (expected); the runner
records them in `receipts/SpainF3Port/controls/RESULTS.txt` with the logs.

## Not produced here

The row's `repro` is `client`. The behaviour is server-side settlement
smelting and every regression above drives it through the native work
admission (`tend`) and the real furnace transition (`tick_furnaces`); no
windowed-client run was made and none is claimed. The retained run-2
scenario (`run2_actual_house_admission_after_stone_smelting`, `#[ignore]`,
checkpoint 309939) needs a disposable world copy and stays for Main's scene
lanes, as does any client receipt promotion requires.

## Corrections to the SpainD7Re report

`receipts/SpainD7Re/REPORT-F3.md:78` named `tick::run_tick` as the driver.
The scenarios call `tend` + `tick_furnaces`
(`construction_smelting_tests.rs:76-104`); `tick::run_tick` is not used.
The report's per-behaviour control table is superseded by the targeted
controls above.
