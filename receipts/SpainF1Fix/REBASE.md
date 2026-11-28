# SPAININTEG-F1 — rebase of wt/SpainF1Fix onto main

Branch `wt/SpainF1Fix`. Pre-rebase head `70a484235` (F1's work, cut from
`89fdcc7f5`). Merged main `744a27640` in `ad2cc2b7b`, then main's diagnostics
flake fix `f34e0a6e3` in `056b323ac`. Both merges are on the branch only.

## Conflict regions

### `crates/mc-core/src/settlements/construction_preparation.rs`

Both sides had re-signatured `cell_plan`; main for outpost admission, F1 for
work billing.

* **From main `744a27640`:** `founding_cells` (admission of a proposed outpost
  whose civil record does not exist yet), the `expedition: Option<&FoundingExpedition>`
  parameter, its `expedition.or_else(|| founding::owns_project(...))` resolution
  and `clearance.founding = expedition.cloned()`, plus F7's
  `upgrade_project_observed` body (`log.eligible += 1`, the
  `diagnostic.as_deref_mut()` counter blocks, the bounded `funded` loop). The
  `upgrade_project_observed` body is main's unchanged and is what
  `settlements::construction::diagnostics_tests` asserts.
* **From F1 `70a484235`:** `planned_cells_billed`, the `work: &mut u32`
  parameter threaded through `cell_plan`, `tops: Vec<([i32; 2], i32)>` lot-column
  ground tracking, the hillside-above-the-roof cuts it feeds, the `terrain::plan`
  ordering and the `*work` debit.
* **Merged:** one `cell_plan(fence, expedition, work)`. Callers:
  `planned_cells(..., None, &mut 0)`,
  `planned_cells_billed(..., None, work)`,
  `founding_cells(..., Some(expedition), &mut 0)`,
  `refusal(..., None, &mut 0)`. No second `cell_plan` survives.

### `crates/mc-core/src/villager/building.rs`

`REACH` kept F1's `pub(crate)` (the terrain module derives its stand reach from
it: `construction_terrain.rs` `REACH = crate::villager::building::REACH -
brain::WAYPOINT_REACH`, and `construction_body_safety_tests` reads it), with
F6's `STAND_ROUTES`/`ROUTE_NODES`/`WALK_NODES` present. Re-verified after the
second merge: all four constants are there.

## Diagnostics test — fixed by main, no local workaround

The module-wide run initially failed only
`settlements::construction::diagnostics_tests::planner_and_courtship_records_reach_the_phase_log`
(it passed alone and under `--test-threads=1`). Instrumentation showed
`Plan::emit` was reached (`verdict=sweep_waiting`), `level_enabled!(INFO)` was
true, and a fresh callsite logged, while `settlement_planner_verdict` was
dropped: `ForcedEnabled` was a process-global flag, so other tests' planner
passes reached the callsite on subscriber-less threads during the capture and
`tracing` cached `Interest::never` for it process-wide.

Main's `wt/DiagFlake` (`ecec2480c1`, merge `f34e0a6e3`) makes the override
thread-local; that merge is `056b323ac` here. Production code untouched. The
temporary probe edits and the `tracing-core` dev-dependency tried before that
fix are not in the tree; `Cargo.toml`/`Cargo.lock` are unmodified.

## Validation (head `056b323ac`, after both merges)

| command | result |
|---|---|
| `cargo test -p mc-core --lib settlements::construction` (through `tools/dev/mem-run.sh -m 12G`) | **504 passed, 0 failed, 1 ignored**, 5058 filtered |
| `python3 -m tools.harness run fmt` | PASS, `.analysis/validation/20261128T141949-fmt-7i8w4i2p` |
| `python3 -m tools.harness run code-health` | PASS (`summary: 0 fail`, verdict KEEP), `.analysis/validation/20261128T142001-code-health-jalcx9dt` |

The module count includes main's `construction::carry_release_tests` (+10) that
arrived with `f34e0a6e3`.
