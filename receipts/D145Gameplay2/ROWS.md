# D145Gameplay2 — rows owned in this window

Worktree: `/run/media/kaiserroman/games/solaris-work/wt/D145Gameplay2`
Base: `5410e9e9ff93` (origin/main at window start); current head `503e95bd03`.
Rule (D149): row-scoped, not area-scoped. Never edit `status`/`promotion`; Main runs `ledger promote`.

| # | Row | Ledger evidence | State |
|---|-----|-----------------|-------|
| 1 | `ISSUE-1-17-AUTOLAYOUT-HOUSING-NOT-SEEN-IN-GAME` | control `patch:d796f10a` red/green pair on `503e95bd03` (`receipts/D145Gameplay2/ISSUE-1-17-…/`), `proving_refs` + `proving_assertions` set | cargo half complete; `harness:civilization-seed-qa:births` blocked by the seed-24 plank stall (`CIV-GATE/`) |
| 2 | `ISSUE-1-07` | candidate village-qa **passed** `20261128T092012` on `503e95bd03`, both refs PASS (`receipts/D145Gameplay2/ISSUE-1-07/`) | ledger-complete pending the reversed-tree control; demotion blocker is the qa-breaker verdict |
| 3 | `ISSUE-1-09` | candidate scene-shot **passed** `20261128T092236` on `503e95bd03` (`receipts/D145Gameplay2/ISSUE-1-09/`) | ledger-complete pending the reversed-tree control; demotion blocker is the qa-breaker verdict |
| 4 | `SETTLEMENT-ADOPTED-VILLAGE-NO-CERTIFIED-HOUSES` | 14 cargo refs green (`ROWS-4-5-CARGO/green.log`); fresh civ run `adopted_houses_certified: true` | no passed receipt: the run stalls one game day on 0 birch planks |
| 5 | `CIV-SEED24-HOUSE-BED-IRON-NEVER-SMELTED` | 3 cargo refs green; fresh civ run `iron_smelted: true` | no passed receipt: same plank stall; `new_house` unreached |

Fallback pool (taken only when an owned row is returned): `ISSUE-1-22`,
`SETTLEMENT-HOUSE-BILL-STALLS-BELOW-COBBLESTONE-DEMAND`,
`SETTLEMENT-HARVEST-REOPENS-FARM-REPAIR`,
`CIVILIZATION-NATURAL-FOREST-SITE-PREPARATION`, `VILLAGER-HOUSE-EXIT-FOLIAGE`.

Cross-row blocker found on `503e95bd03` (evidence `CIV-GATE/evidence.md`): the
seed-24 adopted village stalls at tick 74 760 with every project short of
`birch_planks` (0 in storage, `crafting_table 0/1`) while a Lumberjack works a
distant tree; the stall oracle aborts the run, so the profile can never report
`passed` for rows 1/4/5.
