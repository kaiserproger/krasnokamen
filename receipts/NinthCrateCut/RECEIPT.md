# NinthCrateCut receipt — 2026-11-29

Base: `1da7268e5bfc474e444c069cdd20c12b7f8a0455` (`main`). Branch/worktree: `wt/NinthCrateCut`, `/run/media/kaiserroman/games/solaris-work/wt/NinthCrateCut`.

## Selected unit and boundary

The ninth content slice is the vanilla command NBT-path engine: argument and node parsing, compound/list selection and mutation, result projection, and SNBT feedback. It is ready because the complete 519-line unit names only `mc_nbt`, `mc_command_snbt`, and the standard library—no `TickState` or other core runtime owner. Its behavior is already exercised by command data/storage/tag, execute-store, selector, world-command, and persistence tests.

The new crate is `crates/mc-command-nbt-path`; `mc-core` is its only direct consumer crate. Ten production/test caller files now use `mc_command_nbt_path` directly. There is no compatibility re-export and no live `crate::command_nbt_path`, `mc_core::command_nbt_path`, or `mod command_nbt_path` path. Command sessions and authoritative mutation remain in core.

The unit had no inline tests, so no test module or assertion moved and `mc-command-nbt-path` registers zero tests. Existing core tests keep their registration and names. `docs/ARCHITECTURE.md` names the new owner, ADR 0021 points to `crates/mc-command-nbt-path/src/lib.rs:1-519`, and the crate joined the split-crate code-health counters. No pre-existing architecture `file:line` pointer named the old source file.

## Scripted span and byte identity

The original module was saved at `/tmp/NinthCrateCut-command_nbt_path.rs`. A script checked its exact first/last markers, 519-line/18,509-byte whole-file span, destination identity, and balanced code braces (119/119, excluding quoted string and character literals), then the whole module moved with `git mv`; no body was hand-copied or rewritten. `before-command-nbt-path-span.json` and `move-proof.json` record the measurements and normalized comparison.

- `crates/mc-core/src/command_nbt_path.rs` **1–519** -> `crates/mc-command-nbt-path/src/lib.rs` **1–519**.
- Original SHA-256 `17449ffdc789f07c35a809395b4d17fe4f8e34b2fbd3d004b81b015f1a15ab6c`; final moved file **18,460 bytes**, SHA-256 `c8910b6b3874acbead882c43842cae072d8e0ec08903691308d4bee666524086`.
- Reverting only the seven required `pub(crate) fn` -> `pub fn` visibility changes (`argument`, `get`, `matches`, `modify`, `number`, `result`, `snbt`) reproduces the original byte-for-byte, including after formatting. `Node`, `nodes`, `indexed`, `quoted`, and all other helpers stay private.
- No statement, expression, test, or assertion changed. Lexical `.unwrap(`/`.expect(`/`panic!(` counts are **9/1/0** before and after; `new_unwrap_expect_panic: 0`.

## Before/after registration and scoped tests

Both lists used `cargo test -p mc-core --lib -- --list | sort`, with Cargo and sort statuses recorded separately.

| list | lines | registered tests | SHA-256 |
|---|---:|---:|---|
| `before-tests.txt` | 5,593 | 5,591 | `aab7acf03d84af4b5e108582582200e9f3a266bf263eb3bdc9d98f8b690b7c05` |
| `after-tests.txt` | 5,593 | 5,591 | `aab7acf03d84af4b5e108582582200e9f3a266bf263eb3bdc9d98f8b690b7c05` |

`cmp before-tests.txt after-tests.txt` returned zero (`test-list-cmp.status`). The same direct-consumer filters passed before and after:

| filter | passed before | passed after | failed | ignored |
|---|---:|---:|---:|---:|
| `command_data::tests::` | 49 | 49 | 0 | 0 |
| `command_execution::tests::selector` | 8 | 8 | 0 | 0 |
| `command_world::tests::` | 21 | 21 | 0 | 0 |
| `core_tests::command_storage_survives_native_checkpoint_and_reopen` | 1 | 1 | 0 | 0 |
| **Total (distinct green tests)** | **79** | **79** | **0** | **0** |

A broader baseline `command_execution::tests::` run passed 81 and failed the already-present `summon_rejects_malformed_unsupported_and_duplicate_identity_before_spawn` assertion at `command_execution_tests.rs:2462` (`before-command-execution.log`). That unmodified-base failure is not counted as a passing gate and was not rerun after the move; the selector scope directly covering the moved `matches` caller is green before and after.

## Gates actually run

All Cargo/harness gates used Main's `mem-run.sh -m 12G`; adjacent `.status` files contain each command's own exit status. No whole-crate suite or integrated L2 correctness run was attempted (Main owns those under D162).

- `cargo check -p mc-command-nbt-path --lib`: PASS; `check-mc-command-nbt-path.log`.
- `cargo check -p mc-core --lib --tests`: PASS; `check-consumers.log`.
- `cargo test -p mc-command-nbt-path --lib`: PASS, **0 tests**; `test-mc-command-nbt-path.log`.
- Direct consumer filters: PASS, **79 passed / 0 failed**, with identical before/after counts; logs named in the table above.
- `cargo fmt --all`: PASS; `cargo-fmt.log`.
- `python3 -m tools.harness run fmt`: PASS; `.analysis/validation/20261129T115415-fmt-ci8vcsv2/result.json`; outer log `fmt.log`.
- `python3 -m tools.harness run code-health`: PASS, **0 fail / KEEP**; `.analysis/validation/20261129T115437-code-health-pthmayjo/result.json`; outer log `code-health.log`.
- `cargo clippy -p mc-command-nbt-path --lib -- -D warnings`: PASS; `clippy-mc-command-nbt-path.log`.
- `python3 tools/doclinks.py`: PASS, **0 broken**, 432 unreachable path references, 539 files on the final tree; `doclinks-final.log` (initial run: `doclinks.log`).
- `git diff --check`: PASS on the final tree; `diff-check-final.status`.

The rust-analyzer reference request for `argument` failed during server initialization (exit code 0). The explicit repo-wide old-path scan then found no live old-path caller, and the consumer test check compiled all core test callers. Independent review was not spawned because this worker brief disallows subagents; the bounded diff is ready for Main's integration review. No ledger row was changed.
