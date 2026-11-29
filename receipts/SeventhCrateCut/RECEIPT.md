# SeventhCrateCut receipt — 2026-11-29

Base: `3d5986a370b8b6d4fd2aae6f95ce4fc8da6b4ec2` (`main`). Branch/worktree: `wt/SeventhCrateCut`, `/run/media/kaiserroman/games/solaris-work/wt/SeventhCrateCut`.

## Selected unit and boundary

The seventh content slice is the shared command coordinate and error vocabulary: `Coord`, `CommandError`, `Coord::resolve`, `CommandError::message`, `coord`, and its private `value_ok` bound. It is ready because the whole 65-line contract is dependency-free, names no `TickState` or other core runtime owner, and is already exercised by command parser, coordinate-frame, permission and error-reply tests.

The new crate is `crates/mc-command-args`; `mc-core` is its only direct consumer. Thirty-one core production/test caller files now use `mc_command_args` directly. There is no compatibility re-export and no live `crate::command_args`, `mc_core::command_args`, or `pub mod command_args` path. Command-specific grammar, local coordinate-frame resolution, session/permission checks and authoritative execution stay in core.

The unit had no inline tests, so no test module or assertion moved and `mc-command-args` registers zero tests. Existing core command tests keep their registration and names. `docs/ARCHITECTURE.md` names the new owner, ADR 0021 points to `crates/mc-command-args/src/lib.rs:1-65`, and the crate joined the split-crate code-health counters. No pre-existing architecture `file:line` pointer named the old source file.

## Scripted span and byte identity

The original module was backed up at `/tmp/SeventhCrateCut-command_args.rs`. A script checked its exact start/end markers, 65-line/1,679-byte span and balanced braces (16/16), then the whole module moved with `git mv`; no body was hand-copied or rewritten. `before-command-args-span.json` and `move-proof.json` record the measurements and normalized comparison.

- `crates/mc-core/src/command_args.rs` **1–65** -> `crates/mc-command-args/src/lib.rs` **1–65**.
- Original SHA-256 `d44b793fb55e8780052e46ca8b5bb850a2ede98c0dcdb9e6397dd11cac0b21b9`; final moved file **1,672 bytes**, SHA-256 `f2f139a65cb0f4bc7bd5aab16eda8c6c301ab5e68069374d136afbd6815b3660`.
- Reverting only the required `pub(crate) fn coord` -> `pub fn coord` visibility change reproduces the original byte-for-byte. `Coord` and `CommandError` were already public; private `value_ok` stays private and no field visibility changed.
- No statement, expression, test or assertion changed. The moved code contains zero `unwrap`, `expect` or `panic!` constructs before and after (`new_unwrap_expect_panic: 0`).

## Before/after registration and assertions

Both lists used `cargo test -p mc-core --lib -- --list | sort`, with `pipefail` and both pipeline statuses recorded (`cargo=0 sort=0`).

| list | lines | registered tests | SHA-256 |
|---|---:|---:|---|
| `before-tests.txt` | 5,593 | 5,591 | `aab7acf03d84af4b5e108582582200e9f3a266bf263eb3bdc9d98f8b690b7c05` |
| `after-tests.txt` | 5,593 | 5,591 | `aab7acf03d84af4b5e108582582200e9f3a266bf263eb3bdc9d98f8b690b7c05` |

`cmp before-tests.txt after-tests.txt` returned zero (`test-list-cmp.status`). Static scans in `before-counts.json` and `after-counts.json` preserve all **5,602** test/ignore attributes and **27,854** assertion macros across `mc-core/src`; core Rust files fall from 911 to 910 because the source file moved. The command-args family has zero test attributes/assertions and zero panic constructs before and after (`static-counts-cmp.status`).

The baseline scoped filters passed: `commands::tests::` **43**, the relative world-border parser test **1**, and `command_bossbar::tests::` **9**, all with zero failures/ignores. The identical post-cut filters passed the same **43 + 1 + 9** tests.

## Gates actually run

All Cargo/harness gates used Main's `mem-run.sh -m 12G`; adjacent `.status` files contain each command's own exit status. No whole-crate suite or integrated L2 correctness run was attempted (Main owns those under D162).

- `cargo check -p mc-command-args --lib`: PASS; `check-mc-command-args.log`.
- `cargo check -p mc-core --lib --tests`: PASS; `check-consumers.log`. The existing unrelated `settlements/construction.rs:1709` unused-variable warning remains.
- `cargo test -p mc-command-args --lib`: PASS, **0 tests**; `test-mc-command-args.log`.
- Direct consumer filters: PASS, **43 + 1 + 9 passed / 0 failed / 0 ignored**; `after-commands-tests.log`, `after-command-border.log`, and `after-command-bossbar.log`.
- `cargo fmt --all`: PASS; `cargo-fmt.log`. Pre/post-format status names the same scoped files; no unrelated formatter hunk appeared.
- `python3 -m tools.harness run fmt`: PASS; `.analysis/validation/20261129T110018-fmt-gmmou7xb/result.json`; outer log `fmt.log`.
- `python3 -m tools.harness run code-health`: PASS, **0 fail / KEEP**, largest cycle **174** at ceiling 174; `.analysis/validation/20261129T110037-code-health-ga_cw_1a/result.json`; outer log `code-health.log`.
- `cargo clippy -p mc-command-args --lib -- -D warnings`: PASS; `clippy-mc-command-args.log`.
- `python3 tools/doclinks.py`: PASS, **0 broken**, 426 unreachable path references, 533 files; `doclinks.log`.
- `git diff --check`: PASS on the scoped code tree (`diff-check.status`).

Rust-analyzer reference requests were attempted for all three exported symbols but the server exited during initialization; the explicit repo-wide old-path scan and consumer check above verify the migration. Independent review was not spawned because this worker brief disallows subagents; the bounded diff is ready for Main's integration review.
