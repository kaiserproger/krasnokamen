# TenthCrateCut receipt — 2026-11-29

Base: `3720776e4155c743548955403a1a45db649434c0` (`main`). Branch/worktree: `wt/TenthCrateCut`, `/run/media/kaiserroman/games/solaris-work/wt/TenthCrateCut`.

## Selected unit and boundary

The tenth content slice is the existing dependency-free per-item diagnostics leaf: the `MC_CORE_PHASE_LOG` gate, sharded step accounting, census/merge records, and phase-log formatting. It was selected by readiness rather than size: its 189-line implementation names only `std` and `rayon`, never `TickState` or another core runtime owner, and it already has one process-wide accounting regression.

The new crate is `crates/mc-item-perf`; `mc-core` is its only direct consumer crate. The production callers in `item_motion.rs`, `entities.rs`, and `natural_spawn.rs` now use `mc_item_perf` directly. There is no production old-path re-export and no live `crate::item_perf` or `mc_core::item_perf` path. Gameplay, tick ordering, and authoritative entity state remain in core.

The historical `mc-core::item_perf::tests` namespace remains test-only because ledger regression references name it. `item_perf_tests.rs` and its assertion are unchanged. A `test-helpers` feature exposes `take_for_test` to that core test; the production `take` function remains private. `mc-item-perf` itself registers zero tests, as the original regression intentionally remains in core.

`docs/ARCHITECTURE.md` names the new owner, ADR 0021 points to `crates/mc-item-perf/src/lib.rs`, and the crate joined the split-crate code-health counters. No pre-existing architecture `file:line` pointer named the old source file.

## Scripted span and byte identity

The original module was saved at `/tmp/TenthCrateCut-item_perf.rs`. The complete file span, `crates/mc-core/src/item_perf.rs:1-189`, moved with `git mv`; no production body was hand-copied or rewritten. `move-proof.json` records the scripted comparison.

- Original: **189 lines / 6,602 bytes**, SHA-256 `f07dd6991054deef8062934171406ff11d98456a207df0deda72be1c96c5b02d`.
- Final moved implementation: **192 lines / 6,601 bytes**, SHA-256 `909a4fedf3582b7e4f7178b416b962264d920e9c14ef9cd303ed3bf16511e02a` (unchanged by formatting).
- Removing only the gated `take_for_test` helper, restoring `pub(crate)` on the moved API, and restoring the old inline test declaration reproduces the original byte-for-byte.
- The only production source changes are crate visibility and removal of the inline test declaration. The wrapper preserves that test's registration. No statement, expression, test, or assertion changed.
- Lexical `.unwrap(`/`.expect(`/`panic!(` counts in the moved unit are **0/0/0** before and after; `new_unwrap_expect_panic: 0`.

## Before/after build cost

All measurements used Main's `mem-run.sh -m 12G`, `CARGO_BUILD_JOBS=4`, and `/usr/bin/time -v`. Four Cargo jobs under a 12 GiB cgroup is the 16 GB-safe concurrency used here; the observed peaks were far below that cap. The runner reported `CPUQuota=800%`; no `-x` window was used.

The host's persistent `solaris-cpu-cap.service` was **active** and every CPU policy reported `scaling_max_freq=4200000` (**4.2 GHz**). `environment.txt` records the cap and the starting load average (**16.06, 13.76, 16.29**). These are single runs on a loaded host, not quiet-window or repeated-measurement claims. Wall time is the GNU time elapsed value; RSS is its maximum resident set size in KiB.

| measurement | before | after | delta (after − before) |
|---|---:|---:|---:|
| `mc-core` scoped recheck, forced by touching `mc-core/src/lib.rs` | 49.88 s / 2,053,512 KiB | 39.23 s / 2,020,764 KiB | **−10.65 s / −32,748 KiB** |
| Moved-unit incremental consumer check: touch `item_perf.rs`, then `cargo check -p mc-core --lib`; after the cut touch `mc-item-perf/src/lib.rs` instead | 11.29 s / 1,279,416 KiB | 5.31 s / 1,127,312 KiB | **−5.98 s / −152,104 KiB** |
| `mc-item-perf` scoped check | n/a | 0.31 s / 111,816 KiB | n/a |
| `mc-item-perf` incremental check after touching its `lib.rs` | n/a | 0.36 s / 77,304 KiB | n/a |

The paired core measurements improved in these runs, and the extracted crate's standalone check is cheap. The 189-line cut and one loaded-host sample do **not** establish a durable general build-time or memory benefit. Logs: `before-core-check.time`, `before-item-perf-incremental.time`, `after-core-check.time`, `after-item-perf-core-incremental.time`, `after-item-perf-check-final.time`, and `after-item-perf-incremental.time`.

The first new-crate check attempt failed because the test-only `cfg` hid `take` from its production printer (`after-item-perf-check.time`). Keeping `take` private and adding the separately gated test helper fixed that error; only the final successful timing above is used.

## Before/after registration and scoped tests

Both lists used `cargo test -p mc-core --lib -- --list | sort`, with Cargo and sort statuses recorded separately.

| list | lines | registered tests | SHA-256 |
|---|---:|---:|---|
| `before-tests.txt` | 5,594 | 5,592 | `70a8998c4562adb25d0bbca2996093a5ceb7b4117bfc7eb619c232b177cb371d` |
| `after-tests.txt` | 5,594 | 5,592 | `70a8998c4562adb25d0bbca2996093a5ceb7b4117bfc7eb619c232b177cb371d` |

`cmp before-tests.txt after-tests.txt` returned zero (`test-list-cmp.status`). The same direct-consumer filters passed before and after:

| filter | passed before | passed after | failed | ignored |
|---|---:|---:|---:|---:|
| `item_perf::tests::` | 1 | 1 | 0 | 0 |
| `item_motion::` | 1 | 1 | 0 | 0 |
| `entities::` | 33 | 33 | 0 | 4 |
| `natural_spawn` | 68 | 68 | 0 | 1 |
| **Total (distinct green tests)** | **103** | **103** | **0** | **5 across the filters** |

## Gates actually run

All Cargo/harness gates used Main's `mem-run.sh -m 12G` and four Cargo jobs; adjacent `.status` files contain each command's own exit status. No whole-crate suite or integrated L2 correctness run was attempted (Main owns those under D162).

- `cargo check -p mc-item-perf --lib`: PASS; `after-item-perf-check-final.time`.
- `cargo check -p mc-core --lib`: PASS in both measured post-cut invocations; `after-core-check.time` and `after-item-perf-core-incremental.time`.
- `cargo check -p mc-core --lib --tests`: PASS; `check-consumers.log`.
- `cargo test -p mc-item-perf --lib`: PASS, **0 tests**; `test-mc-item-perf.log`.
- Direct consumer filters: PASS, **103 passed / 0 failed**, with identical before/after counts; logs named in the table above.
- `cargo fmt --all`: PASS; `cargo-fmt.log`.
- `python3 -m tools.harness run fmt`: PASS; `.analysis/validation/20261129T141033-fmt-ushzpk7t/result.json`; outer log `fmt.log`.
- `python3 -m tools.harness run code-health`: PASS / KEEP, largest cycle **174** (unchanged); `.analysis/validation/20261129T141059-code-health-1aglx3e7/result.json`; outer log `code-health.log`.
- `cargo clippy -p mc-item-perf --lib --all-features -- -D warnings`: PASS; `clippy-mc-item-perf.log`.
- `python3 tools/doclinks.py`: PASS, **0 broken**, 442 unreachable path references, 550 files on the final tree; `doclinks-final.log` (initial run: `doclinks.log`).
- `git diff --check`: PASS; `diff-check.status`.

Rust-analyzer reference requests for all ten newly exported diagnostics symbols failed during server initialization (exit code 0). The explicit crate-only old-path scan found no retired production path, and the consumer test check compiled all core test callers. Independent review was not spawned because this worker brief disallows subagents; the bounded diff is ready for Main's integration review. No ledger row was changed.

The final `ledger list` reported **172 open** rows; its first five are ANVIL-IMPORT-STYLED-CUSTOM-NAME-SILENTLY-DROPPED (gameplay), APPEND-HALT-TEST-ORDERS-WITH-SLEEP (harness), AUTOCRAFT-QA-RESIDENT-PLANNER-RACES (harness), BATTLE-CAVALRY-HORSE-YAW-SWAY (gameplay), and BATTLE-DISMOUNTED-RIDER-SKATES-TO-SWEEP-POINT (gameplay). They are outside this extraction's write set; `ledger-final.log` is the queue record.
