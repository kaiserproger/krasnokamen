# SpainInteg disposition — 2026-11-29 (read-only source triage, agent SpainTriage)

Scope: every commit on `wt/SpainInteg` not on main, grouped by behaviour and checked against
current main source. Prior inventory: `receipts/D142/SPAIN-DISPOSITION.md`. Presence below is a
source-level classification with `file:line`, not a gate claim.

| Behaviour | Parked commits | Current-main evidence | Disposition |
|---|---|---|---|
| F1 territory reach, ramps, executor-consistent admission | d5123e2e1, ccc408d56, 83e97e4e8 | `crates/mc-core/src/settlements/construction_terrain.rs:805-900`; admission at `construction_site_refusals.rs:1646-1668`; tests at `construction_terrain_tests.rs:777,1018,2450,2483` | present on main |
| F2 independent founding outposts, apron, household split, survey cursor | 7e9ad6c24, 2195981eb, 98eab23e3, a0ae2b282 | `construction_founding.rs:218,330-413,555`; `construction_founding_access.rs:1-52`; `registry.rs:144-149` | present on main |
| F4 shun rotation + simulation-tick stall window | 0cd64cdbe, e1d84f9c5 | `construction_builders.rs:257-293`; `construction.rs:2255-2276,2310-2350` | present on main |
| F5 released-carry availability + custody fence | 18ea1a5c3, 33554901a | `plugin_structures/settlement_builds_carry.rs:18-69,79-151`; callers `settlement_builds.rs:1751,1885,2301-2307` | present on main |
| F6 reachable perimeter goals | 702bb6e41 | `villager/building.rs:378-406`; `building_site_reach_tests.rs:136` | present on main |
| F6 retained-growth observer, shift budget, failure finalization | d8f9990f6, 696379ab6, d46fe2af6, 94adae5eb | `tools/harness/retained_storehouse.py:80-115,348-381` | present on main |
| F7 planner/courtship diagnostics + refusal counter | a2ec37ac2, 720176338 | `construction.rs:1635-1644`; `decision_log.rs:146-185`; `construction_site_refusals.rs:46-75` | present on main |
| merge: capacity + terrain admission | b8333768b | both checks at `construction_site_refusals.rs:1635-1668` (opposite order from the branch, so the first refusal can differ when both fail) | present; precedence differs |
| merge: receiving capacity includes builder carry | 03bc5b514 | `construction_storage.rs:220-229,279-300`; `construction_builders.rs:152-168` | present |
| formatting / no-delta merges | ece50bfc5, 99b3bf015 | — | no behaviour |

**Genuinely missing: F3 construction supply** (2e2213ce7, 1fd4bc9f6, ed0697168, 6fb805771):
active-bill stone smelting, derived masonry supply, furnace-fuel protection and quantity-based fuel
reservation, including the shortfall and unreadable-bill cases. Current `villager/smelting.rs:1-2,105-112`
models iron smelting only; no `fuel_budget`/fuel-protection/stone-smelting identifiers exist on main.

F3 is missing from `main`, not from the port worktree. `wt/SpainD7Re` at
`d3a9336bf` has all four source changes ported (`2ae829c13`, `3aaa431fd`,
`bb0d35c7b`, `fa677430d`). Its `receipts/SpainD7Re/REPORT-F3.md` records scoped
controls and candidate results. Next: independent persistence/custody review
and verification on integration, not a second port.

Consequence for the ledger: `SPAININTEG-F1-TERRAIN-REACH`, `-F4-BUILDER-SHUN`,
`-F5-RELEASED-CARRY`, `-F6-PERIMETER-ROUTE` and `-F7-DIAGNOSTICS` have source-level
matches on `main`. Each still needs its own control, restore and required live
proof before `ledger promote`. The SpainInteg branch stays a source series; the
tracker remains open until the family work is verified.
