# D145Gameplay2 — rows owned in this window

Worktree: `/run/media/kaiserroman/games/solaris-work/wt/D145Gameplay2`
Base: `5410e9e9ff93` (origin/main at window start)
Rule (D149): row-scoped, not area-scoped. Never edit `status`/`promotion`; Main runs `ledger promote`.

Owned rows, in assignment order:

| # | Row | State at start | Ladder |
|---|-----|----------------|--------|
| 1 | `ISSUE-1-17-AUTOLAYOUT-HOUSING-NOT-SEEN-IN-GAME` | open; fix on HEAD; control patch `promotions/…patch` does **not** reverse on `5410e9e9ff93` (stale hunk `construction.rs:1868`); client ref `harness:civilization-seed-qa:births` never green | in progress |
| 2 | `ISSUE-1-07` | open; fix on HEAD; patch reverses; green+red village-qa pair recorded on `5f89dc39d3`; demoted for missing qa-breaker coverage (`ISSUE-1-07-BREAKER-GAPS`) | in progress |
| 3 | `ISSUE-1-09` | open; fix on HEAD; patch reverses; green receipt on `caf5ce7c48`; control scene-shot was `unrunnable` (no reverted-tree pin); demoted for qa-breaker coverage (`ISSUE-1-09-BREAKER-GAPS`) | in progress |
| 4 | `SETTLEMENT-ADOPTED-VILLAGE-NO-CERTIFIED-HOUSES` | open; fix on HEAD; patch reverses; gate50 (`5ef42b415`) has `adopted_houses_certified: true` but the run is `failed` (stall) so no passed receipt; `new_house` unplannable while the fixture certifies 5 Houses for 5 residents | in progress |
| 5 | `CIV-SEED24-HOUSE-BED-IRON-NEVER-SMELTED` | open; fix on HEAD; patch reverses; needs a passed `harness:civilization-seed-qa:new_house` receipt (same fixture conflict) | in progress |

Fallback pool (taken only when an owned row is returned): `ISSUE-1-22`,
`SETTLEMENT-HOUSE-BILL-STALLS-BELOW-COBBLESTONE-DEMAND`,
`SETTLEMENT-HARVEST-REOPENS-FARM-REPAIR`,
`CIVILIZATION-NATURAL-FOREST-SITE-PREPARATION`, `VILLAGER-HOUSE-EXIT-FOLIAGE`.

Evidence convention: `receipts/D145Gameplay2/<ROW-ID>/` holds the green run and the
red control run for that row, plus a `NOTES.md` naming the tree, pin and command.
