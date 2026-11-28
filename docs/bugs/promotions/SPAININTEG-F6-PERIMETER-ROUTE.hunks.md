# SPAININTEG-F6-PERIMETER-ROUTE — forward-ported patch map

Original fix: `ebba113ff932faf13c7557813e7bfb85c7dbf43e` ("port the perimeter route
goal and the retained growth gate"). The row's symptom is the perimeter goal: a
stand the router cannot walk to is no goal, so the church beside a house finishes.
Patch: `docs/bugs/fix-patches/SPAININTEG-F6-PERIMETER-ROUTE.patch`, sha256
`441d57533452434e600e098d71abb56c29c7deaf92b8f7cd580ff9ec7c23d1c3`, reverses on
HEAD `42c2bb8fb` with `git apply -R --check`. This is the kept-helper shape: the
created harness modules stay, only the `villager/building.rs` dispatch reverses.

## Carried hunks (HEAD equivalent)

| original hunk | file | HEAD equivalent |
|---|---|---|
| `@@ -14,6 +14,13 @@ MARGIN` | `crates/mc-core/src/villager/building.rs` | carried: `STAND_ROUTES`/`ROUTE_NODES`/`WALK_NODES` removed; later drift made `REACH` `pub(crate)`, kept as HEAD has it |
| `@@ -233,6 +240,35 @@ preparation_stand` | same | carried: the `walks` helper removed |
| `@@ -275,7 +311,7 @@ site_target` | same | carried: `best` restored in place of `candidates` |
| `@@ -317,15 +353,42 @@` | same | carried: committed-goal and router-walk selection restored to the nearest stand |

## Omitted hunks

- `tools/harness/gathering_audit.py` `@@ -0,0 +1,334 @@` — **(b) kept-helper.** The
  fix created it; the row's python refs
  (`test_gathering_audit:GatheringAuditTests::*`) import it, and every caller of
  it is the carried `building.rs` dispatch. Reversing it would make two refs
  unrunnable.
- `tools/harness/gathering_natural.py` `@@ -0,0 +1,165 @@` — **(b) kept-helper**
  (imported by `gathering_audit`/`retained_storehouse`; three python refs).
- `tools/harness/growth_accounting.py` `@@ -0,0 +1,141 @@` — **(b) kept-helper**.
- `tools/harness/growth_io.py` `@@ -0,0 +1,41 @@` — **(b) kept-helper**.
- `tools/harness/journal_witness.py` `@@ -0,0 +1,81 @@` — **(b) kept-helper**.
- `tools/harness/retained_storehouse.py` `@@ -0,0 +1,386 @@` — **(b) kept-helper**
  (`RetainedWindowTests`/`RetainedCadenceTests`/`RetainedAcceptanceTests` import it).
- `tools/harness/test_gathering_audit.py`, `test_growth_accounting.py`,
  `test_retained_storehouse.py` — test files; patch mode never reverses HEAD tests.
- `crates/mc-core/src/villager/building_site_reach_tests.rs` — the row's cargo test
  file; kept.
- `docs/AGENT_TOOLING.md`, `docs/bugs/rows/SPAININTEG-F6-PERIMETER-ROUTE.toml` — docs.

## a/-side adaptation

`pub(crate) const REACH: f64 = 12.0;` — the pre-image line is `const REACH`; a
later commit made it `pub(crate)`, and other HEAD modules use it, so the
visibility is keeled to HEAD's. No behaviour changes; it only lets the reversed
tree compile.

## Control (measured 2026-11-29, tree `42c2bb8fb`, reversed tree)

Proving ref: `cargo:mc-core:villager::building::site_reach_tests::a_builder_does_not_wait_beneath_a_neighbours_roof_stand`.
On the reversed tree the builder's goal is the neighbour's roof top again and the
test reds at its own assertion; on HEAD it is green
(`receipts/SpainCloseout/probe-20261129.json`). The six python refs are green on
both sides: they test the kept modules, not the dispatch, so they are excluded
from `proving_refs` as non-proving.

## Graphical ref this row still needs

`repro = "client"` and no graphical ref is registered. CivReceipts must register
and run one real-client ref on the promoting tree; the closeout's candidate is
`buildings-qa:perimeter.wall_built` (usable only if reversing this patch reds it
and restoring greens it). Until a passed `result.json` exists, `ledger promote`
refuses at rule 3 before any control work.
