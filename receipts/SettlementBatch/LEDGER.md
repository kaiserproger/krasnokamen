# SettlementBatch — three settlement gameplay rows (2026-11-29)

Base `d3b459f55210056d70dc17625555fed742f042f7`; branch `wt/SettlementBatch`.
None of the three rows reproduces its reported symptom on this tree, so no
production code changed and no `fix_commit`, `regression` or assertion was
edited. Each section gives the reproducer, the cause with `file:line`, and the
observed result.

## SETTLEMENT-UPGRADE-HAUL-STALLS-WITH-LOGS-IN-STORE — does not reproduce (fixture gap, fixed by `b0d2b446c`)

- **Reproduced-with (green):**
  `cargo test -p mc-core --lib settlements::construction::tests::a_lumber_camp_upgrade_spends_crafted_planks_at_an_existing_floor_cell`
  → 1 passed in 4.60 s (`tests-green-20261129.log`).
- **Root cause of the recorded `2/104`:** `crates/mc-core/src/plugin_structures/portions.rs:394-405`
  (`conserved_drops`) refuses a cut cell with `Failure::Blocked` when the
  registry holds no block-loot rule for that block;
  `crates/mc-core/src/plugin_structures/settlement_builds.rs:1074` folds that
  refusal into the haul stage plan, so the level-2 project stands at
  `Blocks: 2/104` on its existing double-slab floor cell.
- **Why the reproducer lacked the rule:** a fixture built with
  `CoreRegistry::load(None)` gets the embedded registry
  (`crates/mc-core/src/registry.rs:339-344`), whose `None` data branch loads
  only the built-in survival loot (`registry.rs:397-412` →
  `mc-data/src/loot.rs:947-956` `load_builtin`: `survival_loot.json` plus
  embedded components). That set has no double-slab rule. The runtime loader
  requires a vanilla data directory and loads the full tables
  (`registry.rs:354-357`, `:397-400` → `load_full_data`), so a real server can
  clear the cell. This is the isolation the row's own `repro_check` records; the
  production planner, stock-only admission and executor were not changed.
- **Fix commit:** `b0d2b446c` (2026-11-28) installs the shipped `data/vanilla`
  loot in the focused fixture. It is a test-only fix: its only non-test hunk is
  a comment rewording in `construction_preparation.rs`, so `ledger promote` has
  no reversible production hunk to control it. No `fix_commit` is recorded.
- **Control (fixture contrast):** removing only the shipped-loot assignment from
  the fixture returns the row's exact symptom — `lumber_camp · level 2 · 1%`,
  `Blocks: 2/104 · Running`, `minecraft:oak_planks: 36` still owed — failing the
  assertion at `construction_tests.rs:977` (`left: Some(15182)`,
  `right: Some(15)`; `row1-fixture-contrast-red.log`). Restoring the assignment
  is green (`tests-green-20261129.log`). This is the fixture contrast the row
  records, not a product-hunk negative control.
