# FourthCrateCut receipt — 2026-11-29

Base: `de6c5c2aabb928c71ccb2a90faa40c40b5279168` (`main`). Branch/worktree: `wt/FourthCrateCut`, `/run/media/kaiserroman/games/solaris-work/wt/FourthCrateCut`.

## Selected unit and boundary

The fourth content slice is the non-authoritative nearest-target spatial index: `Target`, `TargetGrid`, `Nearest`, `distance`, `MIN_CONSUMERS`, the linear/indexed constructors, batched broad phases, and nearest/existence queries. It is ready because its complete implementation has only two incoming dependencies (`mc-domain::EntityId` and `rustc-hash`), names no `TickState` or other core runtime owner, and has eight existing equivalence/counter tests plus the entity-phase sensor-counter regression.

The new crate is `crates/mc-target-grid`; `mc-core` is its only direct consumer. All old `crate::target_grid` paths are gone and there is no compatibility re-export. The eight tests remain registered as `mc-core::target_grid_tests` so their existing names and the whole core test list stay unchanged. `mc-target-grid` therefore registers zero tests of its own. A `test-helpers` feature, enabled only by core's dev-dependency, preserves the old inline module's `cfg(test)` batch/query counters without adding them to production core builds.

## Scripted span and byte identity

The whole coherent module was backed up under `/tmp`, measured as one exact span with one occurrence and balanced braces (55/55), then moved with `git mv`; no body was hand-copied or rewritten. `move-proof.json` records the hashes and normalized comparison.

- `crates/mc-core/src/target_grid.rs` **1–314** -> `crates/mc-target-grid/src/lib.rs` **1–314**.
- Original span **11,633 bytes**, SHA-256 `58d6b9a2069f328b124c46e2c5b1981caa71a5d54c114f1f2f61d2a76abc56a0`; final moved file SHA-256 `22cd51975812bcb08fe9e23600e917c531ca6dc5df6c455237245f03580beedd`.
- Reverting only the 16 required `pub(crate)` -> `pub` visibility changes and translating the six test cfgs to the dev-feature form reproduces the original file byte-for-byte. Fields and private helpers stay private; no `pub(super)` was needed.
- No statement, expression, test or assertion changed. The moved code adds zero `unwrap`, `expect` or `panic!` constructs (`new_unwrap_expect_panic: 0`).
- `docs/ARCHITECTURE.md` names the new owner and `docs/architecture/state-ownership.md` now points to `crates/mc-target-grid/src/lib.rs`. No old architecture pointer remains. The crate joined the existing split-crate code-health counters.

## Before/after registration and assertions

Both lists used `cargo test -p mc-core --lib -- --list | sort`, with `pipefail` and Cargo's own exit status recorded.

| list | lines | registered tests | SHA-256 |
|---|---:|---:|---|
| `before-tests.txt` | 5,585 | 5,583 | `513fd8b4b3182672cccbf643c7187af59226c91e9ed1e6b4d632a66f8a20f673` |
| `after-tests.txt` | 5,585 | 5,583 | `513fd8b4b3182672cccbf643c7187af59226c91e9ed1e6b4d632a66f8a20f673` |

`cmp before-tests.txt after-tests.txt` returned zero (`test-list-cmp.status`). Static scans in `before-counts.json` and `after-counts.json` are equal: all `mc-core/src` **5,594 -> 5,594** test/ignore attributes and **27,823 -> 27,823** assertion macros; the target-grid family **8 -> 8** tests and **18 -> 18** assertion macros.

The baseline `cargo test -p mc-core --lib target_grid_tests::` passed **8**, failed **0**, ignored **0**. The same post-cut filter passed **8**, failed **0**, ignored **0**.

## Gates actually run

All Cargo/harness gates used Main's `mem-run.sh -m 12G`; adjacent `.status` files contain each command's own exit status. No whole-crate suite or integrated L2 correctness run was attempted (Main owns those under D162).

- `cargo check -p mc-target-grid --lib`: PASS; `check-mc-target-grid.log`.
- `cargo check -p mc-core --lib --tests`: PASS; `check-consumers.log`.
- `cargo test -p mc-target-grid --lib`: PASS, **0 tests**; `test-mc-target-grid.log`.
- `cargo test -p mc-core --lib target_grid_tests::`: PASS, **8 passed / 0 failed / 0 ignored**; `after-target-grid-tests.log`.
- `cargo test -p mc-core --lib sensors_count_dense_acquisition_retention_and_quiet_queries`: PASS, **1 passed / 0 failed / 0 ignored**; `test-core-sensor-counters.log`.
- `cargo fmt --all`: PASS; `cargo-fmt-final.log`.
- `python3 -m tools.harness run fmt`: PASS; `.analysis/validation/20261129T091210-fmt-1tvqgwy9/result.json`; outer log `fmt-final.log`.
- `python3 -m tools.harness run code-health`: PASS; `.analysis/validation/20261129T091224-code-health-_xp2y816/result.json`; outer log `code-health.log`.
- `cargo clippy -p mc-target-grid --lib -- -D warnings`: PASS, no warnings; `clippy-mc-target-grid.log`.
- `python3 tools/doclinks.py`: PASS, **0 broken** (410 unreachable path references reported); `doclinks.log`.
- `git diff --check`: PASS on the final code tree.

An intermediate format gate (`fmt.log`) failed after two unrelated, already-unformatted-at-HEAD settlement files were restored too early. The final format gate passed before those two formatter-only hunks were restored to HEAD and excluded from this slice; their pre-existing formatting was not changed. Independent review was not spawned because this worker brief disallows subagents; the bounded diff is ready for Main's integration review.
