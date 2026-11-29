# SixthCrateCut receipt — 2026-11-29

Base: `47ecf9a2feffdd3dc735a7ec4ae99f4b97c7380f` (`main`). Branch/worktree: `wt/SixthCrateCut`, `/run/media/kaiserroman/games/solaris-work/wt/SixthCrateCut`.

## Selected unit and boundary

The sixth content slice is neutral command-feedback component construction: `text`, `translated`, and `is_translation_key`. The unit is ready because it is one coherent contract, names no `TickState` or other core runtime owner, and depends only on `mc-nbt`. Four existing tests cover literal text, translation shape and argument order, and translation-key classification.

The new crate is `crates/mc-command-feedback`; `mc-core` is its only direct consumer. Fifteen core production/test caller files now use `mc_command_feedback` directly. There is no compatibility re-export and no live `crate::command_feedback` path. Command parsing, session/permission checks, player delivery, and authoritative command behavior stay in core.

The four tests remain registered under `mc-core::command_feedback::tests`, preserving the names used by `COMMAND-FAILURE-RAW-LANG-KEY` ledger regression references. `crates/mc-core/src/command_feedback.rs` is now test-only; `mc-command-feedback` therefore registers zero tests of its own. `docs/ARCHITECTURE.md` names the new owner, ADR 0021 points to `crates/mc-command-feedback/src/lib.rs:1-33`, and the crate joined the split-crate code-health counters. No pre-existing architecture pointer named the old source file.

## Scripted span and byte identity

The original module was backed up at `/tmp/SixthCrateCut-command_feedback.rs`. A script identified the production span by the exact trailing test-module marker, asserted one occurrence, balanced braces (7/7), and measured the span before `git mv`; no production body was hand-copied or rewritten. `before-command-feedback-span.json` and `move-proof.json` record the measurements and normalized comparison.

- `crates/mc-core/src/command_feedback.rs` **1–33** -> `crates/mc-command-feedback/src/lib.rs` **1–33**.
- Original production span **1,229 bytes**, SHA-256 `8c90366cb2e15eb3ee1f5b69c18765a5c40d78786677b418e3b6e83ddaa22940`; final moved file **1,208 bytes**, SHA-256 `27a0d79b6fa37eb4feac98fd132ee54f3c0c22808c41d223331bfa49e6c99d18`.
- Reverting only the three required `pub fn` -> `pub(crate) fn` visibility changes reproduces the production span byte-for-byte. The test-module declaration stays in core to preserve registration. No field or private helper needed wider visibility.
- No statement, expression, test, or assertion changed. The moved production code contains zero `unwrap`, `expect`, or `panic!` constructs before and after (`new_unwrap_expect_panic: 0`).

## Before/after registration and assertions

Both lists used `cargo test -p mc-core --lib -- --list | sort`, with `pipefail` and both pipeline exit statuses recorded.

| list | lines | registered tests | SHA-256 |
|---|---:|---:|---|
| `before-tests.txt` | 5,593 | 5,591 | `aab7acf03d84af4b5e108582582200e9f3a266bf263eb3bdc9d98f8b690b7c05` |
| `after-tests.txt` | 5,593 | 5,591 | `aab7acf03d84af4b5e108582582200e9f3a266bf263eb3bdc9d98f8b690b7c05` |

`cmp before-tests.txt after-tests.txt` returned zero (`test-list-cmp.status`). Static scans in `before-counts.json` and `after-counts.json` are identical: all `mc-core/src` **911** Rust files, **5,602** test/ignore attributes and **27,854** assertion macros; the command-feedback family preserves **4** tests and **7** assertion macros (`static-counts-cmp.status`).

The baseline `cargo test -p mc-core --lib 'command_feedback::tests::'` passed **4**, failed **0**, ignored **0**. The same post-cut filter passed **4**, failed **0**, ignored **0**.

## Gates actually run

All Cargo/harness gates used Main's `mem-run.sh -m 12G`; adjacent `.status` files contain each command's own exit status. No whole-crate suite or integrated L2 correctness run was attempted (Main owns those under D162).

- `cargo check -p mc-command-feedback --lib`: PASS; `check-mc-command-feedback.log`.
- `cargo check -p mc-core --lib --tests`: PASS; `check-consumers.log`. The existing unrelated `settlements/construction.rs:1709` unused-variable warning remains.
- `cargo test -p mc-command-feedback --lib`: PASS, **0 tests**; `test-mc-command-feedback.log`.
- `cargo test -p mc-core --lib 'command_feedback::tests::'`: PASS, **4 passed / 0 failed / 0 ignored**; `after-command-feedback-tests.log`.
- Direct consumer filters: PASS, **9 passed / 0 failed** total: the global-failure and default-gamemode command-context regressions, selector-predicate feedback, frozen-frame time query, and all five `command_enchant::execution_tests` (`test-consumer-*.log`).
- `cargo fmt --all`: PASS; `cargo-fmt.log`.
- `python3 -m tools.harness run fmt`: PASS; `.analysis/validation/20261129T102159-fmt-agsv4z_a/result.json`; outer log `fmt.log`.
- `python3 -m tools.harness run code-health`: PASS on the final scoped tree; `.analysis/validation/20261129T102355-code-health-qlax1yz6/result.json`; outer log `code-health-final.log`.
- `cargo clippy -p mc-command-feedback --lib -- -D warnings`: PASS, no warnings; `clippy-mc-command-feedback.log`.
- `python3 tools/doclinks.py`: PASS on the final receipt tree, **0 broken**, 421 unreachable path references, 527 files; `doclinks-final.log`.
- `git diff --check`: PASS on the final scoped tree (`diff-check-final.status`).

The workspace formatter also rewrote two pre-existing settlement files. Those unrelated formatter-only hunks were restored to HEAD and excluded from this slice; the format gate ran before that restoration, matching the prior crate-cut procedure. Independent review was not spawned because this worker brief disallows subagents; the bounded diff is ready for Main's integration review.
