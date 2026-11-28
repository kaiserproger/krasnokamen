# SPAININTEG-F7-DIAGNOSTICS — forward-ported patch map

Original fix: `48f36bfec627542a874bd2baac5ee2321c9a0be6` ("observe planner and
courtship decisions under the phase log"). It closes the row's symptom: a
`MC_CORE_PHASE_LOG` planner verdict sample and a courtship gate aggregate (plus
the storehouse/upgrade/refusal lane facts) are emitted; removing either emission
drops exactly that line. Patch: `docs/bugs/fix-patches/SPAININTEG-F7-DIAGNOSTICS.patch`
(sha256 `46d22e7f1c4a45496c1f18d8a31e1f96d7719e92324f4adc32c719bfd38a2f5a`),
reverses on HEAD `42c2bb8fb` with `git apply -R --check`.

## Carried hunks (the HEAD equivalent of each original hunk)

Every carried hunk is the HEAD form of the same edit (the later commits that
touched these files changed surrounding code, not the instrumented expressions);
the patch was produced by a three-way reverse of the original hunks and the
conflicts resolved to the pre-fix side, then diffed against HEAD.

| original hunk | file | HEAD equivalent / note |
|---|---|---|
| `@@ -1727,6 +1727,47 @@ free_bed` | `crates/mc-core/src/settlements/allocator.rs` | carried: `BedSearch`/`search_free_bed` refactor reversed; `free_bed` body restored |
| `@@ -1755,7 +1796,7 @@` | same | carried: budget-deferred branch |
| `@@ -1767,7 +1808,7 @@` | same | carried: `Found` return |
| `@@ -1775,8 +1816,9 @@` | same | carried: budget-exhausted branch |
| `@@ -1787,7 +1829,7 @@` | same | carried: `return miss` |
| `@@ -1817,10 +1859,12 @@` | same | carried: candidate loop |
| `@@ -1834,7 +1878,7 @@` | same | carried: loop tail |
| `@@ -1843,10 +1887,11 @@` | same | carried: final fallback |
| `@@ -4,6 +4,7 @@ use serde` | `crates/mc-core/src/settlements/construction.rs` | carried: `use super::decision_log;` removed |
| `@@ -1629,6 +1630,46 @@ plan` | same | carried: `plan_pass_observed` wrapper reversed |
| `@@ -1645,38 +1686,41 @@ plan_pass` | same | carried: sampled verdict / `Plan::emit` reversed |
| `@@ -1688,7 +1732,16 @@` | same | carried: branch labels reversed |
| `@@ -1704,7 +1757,10 @@` | same | carried: `finish!` reversal |
| `@@ -1712,7 +1768,10 @@` | same | carried: site verdict plumbing reversed |
| `@@ -1726,7 +1785,7 @@` | same | carried |
| `@@ -1742,11 +1801,23 @@` | same | carried: storehouse lane facts reversed |
| `@@ -1766,10 +1837,13 @@` | same | carried |
| `@@ -1779,15 +1853,21 @@` | same | carried |
| `@@ -700,20 +700,40 @@ upgrade_project` | `crates/mc-core/src/settlements/construction_preparation.rs` | carried: `upgrade_project_observed` reversed to the pre-fix `filter_map` body |
| `@@ -730,8 +750,10 @@` | same | carried: eligibility counter reversed |
| `@@ -760,28 +782,41 @@` | same | carried: funded-candidate record reversed |
| `@@ -645,6 +645,40 @@ SitePass` | `crates/mc-core/src/settlements/construction_site_refusals.rs` | carried: summary/outcome fields reversed |
| `@@ -714,6 +748,8 @@ scan_site_kinds` | same | carried |
| `@@ -728,8 +764,10 @@` | same | carried |
| `@@ -754,10 +792,16 @@` | same | carried |
| `@@ -797,9 +841,15 @@` | same | carried |
| `@@ -826,6 +876,14 @@` | same | carried |
| `@@ -836,6 +894,8 @@` | same | carried |
| `@@ -849,6 +909,8 @@` | same | carried |
| `@@ -938,6 +1000,7 @@ scan_sites` | same | carried: `ScanRequest` parameter reversed to `step: Option<u32>` |
| `@@ -960,6 +1023,11 @@` | same | carried: destructuring removed |
| `@@ -968,6 +1036,8 @@` | same | carried |
| `@@ -984,6 +1054,16 @@` | same | carried: house-funded/funded-verdict records removed |
| `@@ -1031,6 +1111,12 @@` | same | carried: ordinary site/house sweep records removed |
| `@@ -1082,7 +1168,16 @@ step_sites` | same | carried: stepped `ScanRequest` call reversed |
| `@@ -103,19 +103,33 @@ is_storehouse` | `crates/mc-core/src/settlements/construction_storage.rs` | carried: capacity/report plumbing reversed |
| `@@ -125,20 +139,35 @@ plan` | same | carried |
| `@@ -154,6 +183,10 @@` | same | carried |
| `@@ -187,13 +220,8 @@ Capacity` | same | carried |
| `@@ -136,6 +136,11 @@ Registry` | `crates/mc-core/src/settlements/registry.rs` | carried: `plan_log`/`courtship_log` fields removed (three-way; later `founding_cursor` fields kept) |
| `@@ -676,6 +681,8 @@` | same | carried: `remove` clears the two logs (later `founding_cursor` clears kept) |
| `@@ -729,6 +736,8 @@` | same | carried: restore clears the two logs (later `founding_cursor` clears kept) |
| `@@ -2,6 +2,7 @@` | `crates/mc-core/src/villager/brain/social.rs` | carried |
| `@@ -16,16 +17,58 @@ total_food` | same | carried: willingness refusal naming reversed |
| `@@ -623,17 +666,44 @@ abort_courtship` | same | carried: courtship counters reversed |
| `@@ -650,14 +720,15 @@ courtship` | same | carried: loop counters reversed |

## Omitted hunks

- `crates/mc-core/src/settlements/decision_log.rs` `@@ -0,0 +1,277 @@` — **(b) kept
  module.** The row's second ref (`decision_log::tests::courtship_summary_emits_once_per_eligible_window_per_town`)
  lives in its inline `#[cfg(test)]` module and instantiates `Courtship`; the first
  ref imports `Courtship`/`ForcedEnabled`. Every caller of the module is among the
  carried hunks, so the control proves the dispatch is what the row lacked. The
  module stays and its test stays green.
- `crates/mc-core/src/settlements/mod.rs` `@@ -18,6 +18,7 @@` — **(b)** the
  `pub(crate) mod decision_log;` declaration for the kept module.
- `crates/mc-core/src/settlements/construction.rs` `@@ -3551,6 +3631,9 @@ mod durability_tests`
  — **(b)** the `#[cfg(test)] #[path = "construction_diagnostics_tests.rs"] mod diagnostics_tests;`
  declaration. The kept test file is the row's first ref; without the declaration the
  ref would be unrunnable (`0 tests`) rather than red.
- `crates/mc-core/src/settlements/construction_diagnostics_tests.rs` `@@ -0,0 +1,88 @@` —
  a test file: patch mode keeps HEAD's tests, so it is never reversed.
- `docs/bugs/rows/SPAININTEG-F7-DIAGNOSTICS.toml`, `docs/settlements/breeding.md` —
  docs.

## a/-side adaptation

None of the carried hunks needed invented text. The only additions to the b/-side
are the kept declarations above, which are HEAD's own lines left in place, not new
a/-side text.

## Control (measured 2026-11-29, tree `42c2bb8fb`)

- Reversed: `settlements::construction::diagnostics_tests::planner_and_courtship_records_reach_the_phase_log`
  **red** at `crates/mc-core/src/settlements/construction_diagnostics_tests.rs:55`
  (`assertion left == right failed: left: 0, right: 1` — the planner verdict line is
  no longer emitted).
- Reversed: `settlements::decision_log::tests::courtship_summary_emits_once_per_eligible_window_per_town`
  **green** (the kept module and its inline test are untouched).
- Restore: HEAD's refs green (`receipts/SpainCloseout/probe-20261129.json`).
- Proving ref: `cargo:mc-core:settlements::construction::diagnostics_tests::planner_and_courtship_records_reach_the_phase_log`
  at `crates/mc-core/src/settlements/construction_diagnostics_tests.rs:55`; the
  decision_log ref is a kept-module guard, green on both sides.
