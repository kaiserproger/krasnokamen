# SPAININTEG-F4-BUILDER-SHUN — forward-ported patch map

Original fix: `23444357e9715cbdafccca0e573ee377cea6921d` ("port the builder shun
rotation and simulated-tick stall window"). Patch:
`docs/bugs/fix-patches/SPAININTEG-F4-BUILDER-SHUN.patch`, sha256
`9f86e05ce0fd1f0de025f966a0abaea2ed19f1f0b224a3e88059bf16b1231d70`, reverses on HEAD
`42c2bb8fb` with `git apply -R --check`.

## Carried hunks (HEAD equivalent of each original hunk)

| original hunk | file | HEAD equivalent |
|---|---|---|
| `@@ -2072,12 +2072,15 @@ release_incumbent` | `crates/mc-core/src/settlements/construction.rs` | carried at `@@ -2154`: `BUILDER_STALL_SHIFT_TICKS`/`BUILDER_SHUN_TICKS` doc comments restored to "shift ticks" (a later commit had reworded them) |
| `@@ -2086,14 +2089,17 @@ BUILDER_WATCH_STEP` | same | carried as two hunks at `@@ -2174`/`@@ -2185`: `BuilderWatch.seen`/`idle`/`shunned` comments restored (the `unbound` field from SPAININTEG-UNBOUND is context, untouched) |
| `@@ -2160,6 +2166,29 @@ live_builder` | same | **(b) kept** — the `shun` helper, omitted (see below) |
| `@@ -2202,7 +2231,14 @@ watch_project` | same | carried at `@@ -2318`: `let game = game_ticks(...)` restored to `let tick = state.tick` |
| `@@ -2210,7 +2246,7 @@` | same | carried at `@@ -2333`: `seen: game` restored to `seen: tick` |
| `@@ -2219,8 +2255,8 @@` | same | carried at `@@ -2343`: elapsed/seen back on `tick` |
| `@@ -2342,17 +2378,8 @@` | same | carried at `@@ -2488`: release block restored to the inline shun push on `tick` |
| `@@ -250,20 +250,34 @@ assign_builder` | `crates/mc-core/src/settlements/construction_builders.rs` | carried: shun list read once, ranked candidates |
| `@@ -272,23 +286,23 @@` | same | carried: retrain/native grouping reversed |
| `@@ -298,8 +312,6 @@` | same | carried: `BUILDER_CANDIDATES` bound reversed |
| `@@ -308,6 +320,12 @@` | same | carried: native-builder bind restored |

## Omitted hunk

- `crates/mc-core/src/settlements/construction.rs` `@@ -2160,6 +2166,29 @@ live_builder`
  — **(b) kept** `pub(crate) fn shun`. The row's kept tests call it directly
  (`construction_stall_tests.rs:1037`, `1125`, `1139`, `1153`, `1174`, `1193`);
  reversing it makes the control tree fail to compile. The reversed
  `watch_project` restores the pre-fix inline shun push on `state.tick`, so the
  helper is used only by the kept tests and adds no behaviour to the control
  tree; it does not weaken the reversal.

The commit's test file (`construction_stall_tests.rs`) is a test file: patch mode
keeps HEAD's tests and never reverses them.

## a/-side adaptation

None: `shun` is HEAD's own text kept in place, not an invented stub, and no
carried hunk needed text outside the original pre-image.

## Control (measured 2026-11-29, tree `42c2bb8fb`, reversed tree)

`cargo test -p mc-core --lib settlements::construction::stall_tests`: **5 of the
row's 7 refs red at their own assertion**, 14 other tests green.

- `a_frozen_simulation_adds_no_builder_stall_window` — red at `construction_stall_tests.rs:941`
- `a_released_builder_is_not_rebound_before_an_unshunned_builder` — red at `:1050`
- `an_unshunned_retrain_candidate_is_bound_before_a_shunned_native_builder` — red at `:1127`
- `a_frozen_simulation_does_not_lift_a_builder_shun` — red at `:1162`
- `a_builder_shun_lifts_on_its_game_tick_deadline` — red at `:1184`
- `a_sole_shunned_native_builder_is_still_assigned` and
  `a_held_day_clock_does_not_stop_the_builder_stall_window` — **green** on the
  reversed tree, so they are structurally non-proving for this reversal and are
  excluded from `proving_refs`; both are green on HEAD (probe `probe-20261129.json`).

## Graphical ref this row still needs

`repro = "client"` and no graphical ref is registered. CivReceipts must register
and run one real-client ref on the promoting tree; candidates the closeout names
are `civilization-seed-qa:funded_project_advances_within_a_day`,
`civilization-seed-qa:street_completion_releases_the_builder` and
`civilization-seed-qa:no_worker_stranded_past_the_simulated_boundary` (a candidate
only becomes usable if reversing this patch makes it red and restoring makes it
green). Until such a passed receipt exists, `ledger promote` refuses at rule 3
before any control work.
