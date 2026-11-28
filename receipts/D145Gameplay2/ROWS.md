# D145Gameplay2 — rows owned in this window

Worktrees: `wt/D145Gameplay2` (ledger + row 07 pair) and `wt/D145Scene`
(ISSUE-1-09 scene extension). Rule (D149): row-scoped. Never edit `status`/`promotion`;
Main runs `ledger promote`.

| # | Row | Evidence | State |
|---|-----|----------|-------|
| 1 | `ISSUE-1-17-AUTOLAYOUT-HOUSING-NOT-SEEN-IN-GAME` | control `patch:d796f10a` red/green on `503e95bd03` (`ISSUE-1-17-…/`), `proving_refs`/`proving_assertions` set | cargo half done; `harness:civilization-seed-qa:births` blocked by the seed-24 plank stall |
| 2 | `ISSUE-1-07` | candidate village-qa passed `20261128T103954` + control red at `miner_deposit`/`lumberjack` `20261128T104817`, both on `af014f2d77` (`ISSUE-1-07/`, `ISSUE-1-07-control-frozen/`) | ledger pair complete; cannot be promoted until the qa-breaker verdict accepts it (`ISSUE-1-07-BREAKER-GAPS`) |
| 3 | `ISSUE-1-09` | extended scene passed `20261128T123516` + control red at `wall_upgraded_to_level_2` `20261128T123237`, both on `2e6dd09c8b` (`ISSUE-1-09-EXTENDED/`, `ISSUE-1-09-EXTENDED-CONTROL/`); scene adds mason workshop, clean server restart leg, explicit list-verified `/settlement building upgrade` | breaker gaps named by Main now covered in the gate; row stays open on the breaker verdict |
| 4 | `SETTLEMENT-ADOPTED-VILLAGE-NO-CERTIFIED-HOUSES` | 14 cargo refs green (`ROWS-4-5-CARGO/green.log`); civ run `adopted_houses_certified: true` | no passed civ receipt: the run stalls one game day on 0 birch planks |
| 5 | `CIV-SEED24-HOUSE-BED-IRON-NEVER-SMELTED` | 3 cargo refs green; civ run `iron_smelted: true` | same stall blocks `new_house` and a passed receipt |

Cross-row blocker on `503e95bd03`/`af014f2d77` (evidence `CIV-GATE/`): the seed-24
adopted village stalls at tick 74 760 with every project short of `birch_planks`
(0 in storage, `crafting_table 0/1`) while a Lumberjack works a distant tree; the
stall oracle aborts the run, so the profile never reports `passed` for rows 1/4/5.
Main's ruling: product bug, not a fixture problem.

Fallback pool: `ISSUE-1-22`, `SETTLEMENT-HOUSE-BILL-STALLS-BELOW-COBBLESTONE-DEMAND`,
`SETTLEMENT-HARVEST-REOPENS-FARM-REPAIR`, `CIVILIZATION-NATURAL-FOREST-SITE-PREPARATION`,
`VILLAGER-HOUSE-EXIT-FOLIAGE` — none is cargo-only closable: each is `repro="client"`
without a registered graphical ref, or (ISSUE-1-22) breaker-blocked.
