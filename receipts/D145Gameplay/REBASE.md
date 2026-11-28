# wt/D145Gameplay rebase onto main

Branch `wt/D145Gameplay`, head before the rebase `ac4b6a6a1`. Merged main
forward, resolving three conflicts. No behaviour of the branch changed: the
only code differences against the branch head are main's, and the branch's
battle-rest, unstaffed-project and ledger work is untouched.

## Merge commits

| commit | merges | why |
| --- | --- | --- |
| `06d71a4ad` | `744a27640` (Merge wt/SpainF2Fix) | the brief's target; contains the F7 planner diagnostics, the F5 revert, the CMinorA / D145Gameplay2 / SpainF2Fix merges and the autonomy row |
| `508461050` | `69920b122` | Main asked for current main before the settlements run: it carries the diagnostics-flake fix (`ecec2480c`, merge `f34e0a6e3`), the F5 reland and the legacy-row filing |

`744a27640` and `69920b122` are both ancestors of the head.

## Conflicts and what was kept

### `crates/mc-core/src/settlements/construction_preparation.rs`

Main rewrote `upgrade_project` into `upgrade_project` + `upgrade_project_observed`
with the sampled candidate loop (`log.eligible += 1`, `log.funded[funded]`,
`log.count = funded + 1`, `fence_admits` per candidate, `UPGRADE_CANDIDATES`
break); the branch was cut before that rewrite and still had the old
`filter_map` body. Took **main's loop verbatim** — the diagnostics counters are
what `settlements::construction::diagnostics_tests` assert, and the tail of the
hunk (the `log.funded` writes after the fence) only compiles against it.

The branch's only edit in this file was the stock-only admission comment
("Autonomous admission nevertheless waits for literal stock. Owner orders may
still use the canonical craftable funding proof." instead of the older
`lumber_camp` narrative). **Kept the branch's comment** inside main's loop; the
`selected_bill` / `joint + reserve` comment below it is main's, unchanged.

`cell_plan`, `planned_cells`, `founding_cells` and the rest of main's side of
this file are main's.

### `docs/bugs/rows/LOADER-SOUND-MIXIN.toml`

The branch converted `repro_check` from a string to the list shape; main had
rewritten the string (severity `blocker` → `major`, the 2026-11-28 tree
re-check, the loader-owner options). Took the **list shape** and kept **both
sides' facts** as four items:

1. branch: external dependency, Loader-owner routing, `receipts/D145Gameplay/LOADER-SOUND-MIXIN/history.log`, no Loader checkout edited — plus main's 2026-11-25 audit (Java 25.0.4, `gradlew`, `loader:<sha>` / `control_files` supported, no Fabric launch needed);
2. branch: fix is `432d29d` on the unmerged `monitor-fabric` — plus main's hunk list (M/M/D), `ScreenAudioSoundTest` calling `getAudioStream`, the `MixinConfigTest` / `dfad752` gap and README:519-521;
3. main: the 2026-11-28 re-check (`receipts/LoaderSoundMixinAudit/REPORT.md`), why severity is `major` not `blocker`, and why no `loader:432d29d` reversal exists on main;
4. branch + main: the Loader-owner options (back-port `MixinConfigTest`, or merge `monitor-fabric` into loader main), with main's `control_files = [loader-fabric/src/main/resources/solaris-loader.mixins.json]`.

`severity = "major"` is main's and auto-merged.

### `docs/bugs/rows/TIME-LEGACY-FROZEN-CLOCK-CONVERSION.toml`

Same shape conflict. Took the **list shape** and kept both sides' facts as four
items: the withdrawn `patch:f55fc4af` stub forensics and the 2026-11-28
PatchRefresh; the four-hunk reversal with the branch's command-test red plus
main's `D123KeptApiP` drill-ref unwrap measurement
(`combined-all-four.log`); the `anchored_since`-only green run, the `pre_rename`
`unwrap_err` red and the CLI-variant class (b) note, with KAP-1; and the
branch's "six refs are guards / explicit command test proves the refusal
control" conclusion with main's "row stays open unless Main accepts the class"
wording. The branch's `proving_refs` / `proving_assertions` auto-merged.

## Other changes in the first merge

`crates/mc-core/src/battle/ground.rs` was unformatted at the branch head
(`python3 -m tools.harness run fmt` failed on it before the merge); ran
`cargo fmt -p mc-core`. Formatting only.

## Diagnostics flake (not a conflict)

`settlements::construction::diagnostics_tests::planner_and_courtship_records_reach_the_phase_log`
failed in every full-suite run of the first merge. Instrumentation showed the
sampled branch and `Plan::emit` did run (`LevelFilter` INFO), yet the captured
text had no `settlement_planner_verdict` line, and other tests reached
`Plan::emit` too. Cause is main's old process-global `ForcedEnabled`: every
test running beside the guard also sampled, and a callsite first reached from a
thread without a subscriber caches `Interest::never`, so the capturing test's
later event is dropped. Main fixed it (`ecec2480c`) by making the override
thread-local; that fix arrives through `508461050`, and no local duplicate was
kept.

## Gates on the final head

| command | result |
| --- | --- |
| `cargo test -p mc-core --lib settlements` (via `tools/dev/mem-run.sh -m 12G`) | **1111 passed; 0 failed; 6 ignored; 4428 filtered out** in 253.84s |
| `python3 -m tools.harness run fmt` | PASS (`.analysis/validation/20261128T142136-fmt-gr3zap4u`) |
| `python3 -m tools.harness run code-health` | PASS (`.analysis/validation/20261128T142147-code-health-uas9_eq_`) |
| `python3 -c "import tomllib; tomllib.load(open(...))"` on both rows | parsed; `repro_check` has 4 items each, `severity = "major"` |
| `python3 -m tools.harness ledger list --status open` | exit 0, 203 rows, no validation error |

The settlement suite includes construction, autonomy, preparation and the
diagnostics tests; no other test filter was used.
