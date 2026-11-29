# EighthCrateCut receipt — 2026-11-29

Base: `0742b13a6e08367e53b5314c003f966722c6890a` (`main`). Branch/worktree: `wt/EighthCrateCut`, `/run/media/kaiserroman/games/solaris-work/wt/EighthCrateCut`.

## Selected unit and boundary

The eighth content slice is the bounded SNBT reader: `parse`, `parse_prefix`, the private `Parser`, and its bounded compound/list/array/scalar grammar. It is ready because the whole 234-line contract names only `mc_nbt::{ListTag, Tag}`, no `TickState` or other core runtime owner. It is already exercised through command parsing, NBT-path, item, summon, text, block, projectile and persistence tests.

The new crate is `crates/mc-command-snbt`; `mc-core` is its only direct consumer. Seven production and six test caller files now use `mc_command_snbt` directly. There is no compatibility re-export and no live `crate::command_snbt`, `mc_core::command_snbt`, or `mod command_snbt` path. Command-specific grammar, session checks and authoritative execution stay in core.

The unit had no inline tests, so no test module or assertion moved and `mc-command-snbt` registers zero tests. Existing core tests keep their registration and names. `docs/ARCHITECTURE.md` names the new owner, ADR 0021 points to `crates/mc-command-snbt/src/lib.rs:1-234`, and the crate joined the split-crate code-health counters. No pre-existing architecture `file:line` pointer named the old source file.

## Scripted span and byte identity

The original module was backed up at `/tmp/EighthCrateCut-command_snbt.rs`. A script checked its exact start/end markers, 234-line/8,773-byte whole-file span and balanced code braces (60/60, excluding comments and literals), then the whole module moved with `git mv`; no body was hand-copied or rewritten. `before-command-snbt-span.json` and `move-proof.json` record the measurements and normalized comparison.

- `crates/mc-core/src/command_snbt.rs` **1–234** -> `crates/mc-command-snbt/src/lib.rs` **1–234**.
- Original SHA-256 `2babce3f7b4c6fa0375e60d017f4cb88573f8701993f759d79878ee1a9dbf31d`; final moved file **8,759 bytes**, SHA-256 `dbde29a048521016916dc301a80ee7245414f9cf4ef0cfd6dd4e7ed77b2c7b1a`.
- Reverting only the required `pub(crate) fn parse` -> `pub fn parse` and `pub(crate) fn parse_prefix` -> `pub fn parse_prefix` visibility changes reproduces the original byte-for-byte. The private `Parser` and all helper methods stay private.
- No statement, expression, test or assertion changed. Lexical `.unwrap(`/`.expect(`/`panic!(` counts are **5/3/0** before and after (the three `expect` matches are the parser's own fallible punctuation method); `new_unwrap_expect_panic: 0`. The final post-format source SHA is unchanged.

## Before/after registration and scoped tests

Both lists used `cargo test -p mc-core --lib -- --list | sort`, with the Cargo and sort statuses recorded separately.

| list | lines | registered tests | SHA-256 |
|---|---:|---:|---|
| `before-tests.txt` | 5,593 | 5,591 | `aab7acf03d84af4b5e108582582200e9f3a266bf263eb3bdc9d98f8b690b7c05` |
| `after-tests.txt` | 5,593 | 5,591 | `aab7acf03d84af4b5e108582582200e9f3a266bf263eb3bdc9d98f8b690b7c05` |

`cmp before-tests.txt after-tests.txt` returned zero (`test-list-cmp.status`). The identical direct-consumer filters passed before and after:

| filter | passed | failed | ignored |
|---|---:|---:|---:|
| `command_data::tests::` | 49 | 0 | 0 |
| `command_summon::tests::` | 67 | 0 | 0 |
| `command_text::tests::` | 9 | 0 | 0 |
| `command_world::tests::` | 21 | 0 | 0 |
| `command_items::tests::` | 16 | 0 | 0 |
| `commands::tests::` | 43 | 0 | 0 |
| `core::entity_state_persistence_tests::` | 38 | 0 | 0 |
| `projectiles::` | 193 | 0 | 2 |
| **Total** | **436** | **0** | **2** |

An additional broad baseline `command_` run passed 476, ignored one and failed the existing `command_execution::tests::summon_rejects_malformed_unsupported_and_duplicate_identity_before_spawn` assertion at `command_execution_tests.rs:2462` (`before-command-family.log`). That run was on the unmodified base; it was not counted as a passing gate or rerun after the move. The eight direct-consumer filters above are all green.

## Gates actually run

All Cargo/harness gates used Main's `mem-run.sh -m 12G`; adjacent `.status` files contain each command's own exit status. No whole-crate suite or integrated L2 correctness run was attempted (Main owns those under D162).

- `cargo check -p mc-command-snbt --lib`: PASS; `check-mc-command-snbt.log`.
- `cargo check -p mc-core --lib --tests`: PASS; `check-consumers.log`.
- `cargo test -p mc-command-snbt --lib`: PASS, **0 tests**; `test-mc-command-snbt.log`.
- Direct consumer filters: PASS, **436 passed / 0 failed / 2 ignored**, with identical before/after counts; `before-*.log` and `after-*.log` named by the filters above.
- `cargo fmt --all`: PASS; `cargo-fmt.log`.
- `python3 -m tools.harness run fmt`: PASS; `.analysis/validation/20261129T112921-fmt-rlhgjh4g/result.json`; outer log `fmt.log`.
- `python3 -m tools.harness run code-health`: PASS, **0 fail / KEEP**; `.analysis/validation/20261129T112945-code-health-45ouj5od/result.json`; outer log `code-health.log`.
- `cargo clippy -p mc-command-snbt --lib -- -D warnings`: PASS; `clippy-mc-command-snbt.log`.
- `python3 tools/doclinks.py`: PASS, **0 broken**, 427 unreachable path references, 534 files; `doclinks.log`.
- `git diff --check`: PASS; `diff-check.status`.

Rust-analyzer reference requests for both exported symbols failed during server initialization (exit code 0). The explicit repo-wide old-path scan then found no live old-path caller, and the consumer test check compiled all core test callers. Independent review was not spawned because this worker brief disallows subagents; the bounded diff is ready for Main's integration review. No ledger row was changed.
