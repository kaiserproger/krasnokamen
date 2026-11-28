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

## SETTLEMENT-HOUSE-LEVEL3-CERT-BOX-ONE-SHORT — not a defect (blueprint data is the enclosed hull)

- **Reproduced-with (green):**
  `cargo test -p mc-core --lib settlements::buildings::tests::the_house_certificate_boxes_match_the_footprints_they_inspect`
  → 1 passed in 1.71 s (`tests-green-20261129.log`).
- **Cause of the one-block difference:** `crates/mc-core/assets/blueprints/house.json`
  authors level 3 as 11 wide / 8 z rows / 9 layers with `cert = [11, 5, 7]` —
  level 2's certificate box, which covers the first 7 z rows. `crates/mc-core/src/settlements/blueprints.rs:661-666`
  derives the certification bounds from that authored `cert` (x/z span, floor to
  `cert[1]-1`), and `:563-575` validates it against the level. The box is
  therefore the enclosed hull by construction; `docs/settlements/construction.md:27`
  states that certification bounds may be smaller than the placed footprint.
- **Independent arithmetic** (`row2-cert-box-arithmetic.log`): levels 1 and 2
  certificate boxes equal the block unions exactly (x 0..6 / z 0..6 and
  x 0..10 / z 0..6). Level 3's union reaches z 7, but within the certificate's
  own five layers (y 0..4) the eighth z row is the porch: `oak_trapdoor`
  (open) shutters, bottom and top `oak_stairs`, `wall_torch` lights and the
  `oak_log[axis=x]` eave beam — the enclosed wall stands at z 6. The storey
  above the certificate's ceiling (y 5..8) does reach z 7, but it is outside the
  certified box by design.
- **Gate:** `house.L3_upgrade` and `house.L3_blockmatch` PASS on 2026-11-25
  (`20261125T175716`, row record), so the porch is placed and the level certifies.
- **No fix commit:** the row was reclassified NOT a defect by the Opus review of
  `2f9d54521`, and the named test documents the difference as a blueprint-data
  guard. Closing it is a Main/owner decision (the ledger has only `open`/`fixed`,
  and a not-a-defect row has no reversible production hunk to promote).

## SETTLEMENT-AUTONOMY-SCAN-GROWTH-AFTER-PREP-UNEXPLAINED — does not reproduce at HEAD; the mechanism is a cost, not a defect

- **Reproduced-with:** `cargo test -p mc-core --lib
  villager::building_autonomy_tests::adopted_village_with_resident_shears_produces_stock_and_builds`
  → 1 passed in 43.44 s. Closure measured at tick 26,573 with 12,271 funding
  calls and **594,692 recipe candidates** (`tests-green-20261129.log`, line
  `SB-CLOSURE`; that line comes from a temporary print in the closure branch,
  reverted before this commit — the behaviour is unchanged). The row's premise
  is 1,770,358 candidates at tick 48,105, and the test's allowance is 1,900,000;
  HEAD uses 33.6 % of the reported figure and 31.3 % of the allowance, so the
  ~4 % growth no longer reproduces.
- **Mechanism (recorded attribution, not re-measured here):** the row's
  `repro_check` places the growth in `7e07afbb9..04b3ce757`, the PrepPortions
  portion/ledger slice, and `docs/settlements/construction.md:125` records the
  closure table. Read at HEAD, that slice tags every planned cell with a
  `PortionKind` and sorts preparation ahead of build
  (`crates/mc-core/src/settlements/construction_preparation.rs:478`), and the
  project watch treats every preparation stage as protected
  (`construction.rs:2420`). Preparation therefore executes and credits first,
  and its conserved drops (`portions.rs:321`, `:379`) return the loot to store.
  Candidates that the old ordering could not fund yet become fundable earlier,
  so admission passes prove more candidates: the recorded A/B measures the
  trade as earlier closure (53,045 → 48,105 ticks) with more memo and wood
  hits and fewer misses — conserved preparation/placement loot reaching
  storage, i.e. a cost the feature genuinely added, not a leak.
- **At HEAD the cost is gone:** off-cadence steps re-prove only the priority
  House (`construction.rs:1181`) and otherwise read the recorded verdict with
  no proof (`construction_site_refusals.rs:1013-1035` `funded_memo`;
  `:1108-1113` admit-vs-step); admission proves candidate kinds
  (`construction_site_refusals.rs:976-1008` `funded_kinds`) and upgrades
  (`construction_preparation.rs:879-905`), which are the only recipe-scan sites
  (`construction_crafting.rs:1013`, `:1107`). With the stock-only upgrade
  admission and the cadence lane the same village closes at 26,573 ticks.
- **Unattributed observation, far under the allowance:** the recorded table
  (`d0fb357d1`, same 26,573-tick closure) says 542,572 candidates / 12,276
  funding calls; HEAD measures 594,692 / 12,271 — +52,120 candidates (+9.6 %)
  at the same closure with five fewer proofs. `construction_crafting.rs` (the
  only recipe-scan code) is byte-identical over `d0fb357d1..HEAD`, while
  `construction_preparation.rs` (+310/-…) and `construction_site_refusals.rs`
  (+297/-…) changed, so the delta is more recipe candidates per proof from the
  changed bills/preparation, not a new scan path (`row3-attribution.log`).
  Per-commit bisection was not run (one build plus a 43 s run per commit).
- **No fix commit and no code change:** the mechanism is a cost, not a defect.
  The allowance question belongs to Main/owner (the row says so); if the guard
  should bind, a bound near 700,000 would be ~18 % above the measured 594,692.

