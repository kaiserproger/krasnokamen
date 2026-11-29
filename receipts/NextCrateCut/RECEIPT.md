# NextCrateCut receipt — 2026-11-29

Base: `8624269541eb6cc23620e04d879899968ef718fc` (`main`). Branch/worktree: `wt/NextCrateCut`, `/run/media/kaiserroman/games/solaris-work/wt/NextCrateCut`.

## Selected unit and boundary

The third content slice is the serializable scheduled-block-tick value contract: `BlockTickImage`, `BlockTickChunkImage`, and the image's conversions to and from `mc_world::ScheduledBlockTick`. These types have a small explicit persistence contract, depend only on `mc-data`, `mc-world` and `serde`, and already have direct scheduler, WAL, checkpoint and converter test coverage. They name no `TickState`, core configuration, registry or runtime owner.

The new crate is `crates/mc-block-ticks`. `BlockTicksImage`, its validation and apply logic, the `BlockTicks` queue and all scheduling/execution remain in `mc-core`: they use `CoreError` and tick-owned state and are not part of this value cut. `mc-core` and `mc-world-conversion` depend on the new crate directly; there is no compatibility re-export or remaining old path to either moved type.

## Scripted spans and byte identity

The source span was located by exact markers, checked for one occurrence and balanced braces, removed with that exact string, and inserted without hand-copied bodies. `move-proof.json` records the assertions and hashes.

- `crates/mc-core/src/block_ticks.rs` **15–59** -> `crates/mc-block-ticks/src/lib.rs` **9–53**: both value types and the complete `BlockTickImage` impl. Original span **1,335 bytes**, SHA-256 `6afa00ff488759751e5ed8d40460e27640a80b65ebc5f0c518614aabc795077b`; braces **7/7**.
- The old span occurs once at base and zero times in the remaining core module. After normalizing only the two required visibility edits, it occurs once in the new crate.
- `from_tick` and `into_tick` changed from private `fn` to `pub fn` solely for their existing cross-crate caller. No fields changed visibility, no `pub(super)` was needed, and no statement, expression, test or assertion changed.
- The moved span contains zero `unwrap`, `expect` or `panic!` constructs; none was added.

`docs/ARCHITECTURE.md` now names the new owner and the boundary left in core. No architecture `file:line` pointer into the moved span existed. The new crate is included in the existing split-crate code-health counters.

## Before/after registration and assertions

Exact commands used `cargo test -p mc-core --lib -- --list | sort`, with `pipefail` and Cargo's own exit status recorded.

| list | lines | registered tests | SHA-256 |
|---|---:|---:|---|
| `before-tests.txt` | 5,582 | 5,580 | `ddf8c4a5746656750bd2f0815e0cef668272b28d778de19f40603d2f9485461c` |
| `after-tests.txt` | 5,582 | 5,580 | `ddf8c4a5746656750bd2f0815e0cef668272b28d778de19f40603d2f9485461c` |

`cmp before-tests.txt after-tests.txt` returned success after the final formatting pass. `mc-block-ticks` registers zero tests, so no test moved out of the core list. Static scans in `before-counts.json` and `after-counts.json` are equal: all `mc-core/src` **5,590 -> 5,590** test/ignore attributes and **27,765 -> 27,765** assertion macros; the block-tick family including the new crate **18 -> 18** attributes and **153 -> 153** assertions.

The baseline `cargo test -p mc-core --lib 'block_ticks::tests::'` passed **18**, failed **0**, ignored **0**. The same post-cut filter passed **18**, failed **0**, ignored **0**.

## Gates actually run

All Cargo/harness gates used Main's `mem-run.sh -m 12G`; no whole-crate test suite or integrated L2 correctness run was attempted (Main owns those under D162).

- `cargo check -p mc-block-ticks --lib`: PASS; `check-mc-block-ticks.log`.
- `cargo check -p mc-core -p mc-world-conversion --lib --tests`: PASS; `check-consumers.log`.
- `cargo test -p mc-block-ticks --lib`: PASS, **0 tests**; `test-mc-block-ticks.log`.
- `cargo test -p mc-core --lib 'block_ticks::tests::'`: PASS, **18 passed / 0 failed / 0 ignored**; `after-block-ticks-tests.log`.
- `cargo test -p mc-world-conversion --lib block_tick`: PASS, **1 passed / 0 failed / 0 ignored**; `test-world-conversion-block-tick.log`.
- `cargo fmt --all`: PASS; `cargo-fmt.log`.
- `python3 -m tools.harness run fmt`: PASS; `.analysis/validation/20261129T073152-fmt-3dbaf84a/result.json`; outer log `fmt.log`.
- `python3 -m tools.harness run code-health`: PASS; `.analysis/validation/20261129T073211-code-health-i7_wo0ne/result.json`; outer log `code-health.log`.
- `cargo clippy -p mc-block-ticks --lib -- -D warnings`: PASS, no warnings; `clippy-mc-block-ticks.log`.
- `python3 tools/doclinks.py`: PASS, **0 broken** (406 unreachable path references reported); `doclinks.log`.
- `git diff --check`: PASS on the final code tree.

Every adjacent `*.status` file records exit status zero. Independent review was not spawned because this worker brief disallows subagents; the bounded diff is ready for Main's integration review.
