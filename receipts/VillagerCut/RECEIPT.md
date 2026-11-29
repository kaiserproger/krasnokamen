# VillagerCut receipt — 2026-11-29

Base: `8d786bd38f2bb982ac50da436ae03346a5a66de8` (`main`). Branch/worktree: `wt/VillagerCut`, `/run/media/kaiserroman/games/solaris-work/wt/VillagerCut`.

## Selected unit and boundary

The selected unit is the villager value/trade-offer contract: `VillagerKind`, `VillagerProfession`, `VillagerData`, `VillagerTradeOffer`, `Gossip`, `Activity`, and the offer's validation, pricing and payment-order implementation. It is the most ready slice because its contract is already explicit and it names no `TickState`, entity slot, settlement registry, POI cache or other core runtime owner. Its only dependencies are the existing lower crates `mc-data` and `mc-inventory`, plus `serde` and `uuid`.

`VillagerState` deliberately stays in `mc-core`: its fields reach settlement IDs, native script birth records, navigation, mining/smelting and other tick-owned state. The nameplate, conversion, brain and building modules likewise remain coupled to `TickState`/`ColdRow` and are not candidates for a no-hook crate cut.

The new crate is `crates/mc-villager`. `mc-core` and `mc-edge` depend on it; `mc-world-conversion` has it as a dev-dependency for its existing recovery tests. All callers use the new crate directly. There is no compatibility re-export and no remaining `crate::villager`, `mc_core::villager` or `super` path to a moved type/helper.

## Scripted spans and byte identity

Both source spans were located by exact markers, checked for one occurrence and balanced braces, and backed up under `/tmp` before removal. No whole-file rewrite, rename, test deletion or assertion edit occurred.

- `crates/mc-core/src/villager/mod.rs` **173–358** -> `crates/mc-villager/src/lib.rs` **10–195**: six value types and the `VillagerKind`/`VillagerProfession`/`VillagerData` impls. **4,826 bytes**, SHA-256 `7f6fb02d6453794cbb941dcad8c667eda41c64fbc1ee447a1cde57bf32668d16`. The final new crate contains this complete span byte-for-byte once; the old module contains it zero times.
- `crates/mc-core/src/villager/trades.rs` **15–108** -> `crates/mc-villager/src/lib.rs` **196–283**: `hero_discount`, `has_predicate`, and the complete inherent `VillagerTradeOffer` impl (`valid`, `wire_supported`, `price`, `customer_price`, `payment_order`). Original span **3,189 bytes**, SHA-256 `53804e73cbd1841126787c7ae64c95f8bb2471e6c09275cefea8c3ac6776fca1`. A scripted comparison proves that the only body differences are required cross-crate visibility changes and rustfmt's collapse of the now-shorter `customer_price` signature; the source span's extra EOF separator is absent. No statement or expression changed.

All six types were already `pub`. Existing private/`pub(crate)` helpers and methods used from `mc-core` become `pub` solely because inherent impls and cross-crate callers require it; no `pub(super)` was needed and no field visibility changed. `docs/ARCHITECTURE.md` now names the new owner and boundary, and `mc-villager` is included in the existing split-crate code-health checks. No architecture `file:line` pointer into either moved span existed.

## Before/after registration and assertions

Exact commands used `cargo test -p mc-core --lib -- --list | sort`, with `pipefail` and the Cargo exit status checked.

| list | lines | registered tests | SHA-256 |
|---|---:|---:|---|
| `before-tests.txt` | 5,582 | 5,580 | `ddf8c4a5746656750bd2f0815e0cef668272b28d778de19f40603d2f9485461c` |
| `after-tests.txt` | 5,582 | 5,580 | `ddf8c4a5746656750bd2f0815e0cef668272b28d778de19f40603d2f9485461c` |

`cmp before-tests.txt after-tests.txt` returned success after the final formatting pass. The moved production spans contain zero tests and zero assertions. Static scans in `before-counts.json`/`after-counts.json` are equal: all `mc-core/src` **5,500 -> 5,500** test/ignore attributes and **27,812 -> 27,812** assertion macros; the villager family **414 -> 414** attributes and **2,089 -> 2,089** assertions. `mc-villager` registers zero tests, so no test moved out of the `mc-core` list.

The scoped baseline `cargo test -p mc-core --lib 'villager::'` passed **427**, ignored **9**, failed **0**. The same post-cut filter passed **427**, ignored **9**, failed **0**. Logs are `before-villager-tests.log` and `after-villager-tests.log`.

## Gates actually run

All Cargo/harness gates used Main's `mem-run.sh -m 12G`; no full-crate test suite or integrated L2 correctness run was attempted (Main owns those under D162).

- `cargo check -p mc-villager --lib`: PASS; `check-mc-villager.log`.
- `cargo check -p mc-core -p mc-edge -p mc-world-conversion --lib --tests`: PASS; `check-consumers.log`. Intermediate checks exposed the offer's inherent impl and two remaining callers; the complete impl and those callers were moved/migrated before this final pass.
- `cargo test -p mc-villager --lib`: PASS, **0 tests**; `test-mc-villager.log`.
- `cargo test -p mc-core --lib 'villager::'`: PASS, **427 passed / 9 ignored / 0 failed**; `after-villager-tests.log`.
- `cargo test -p mc-core --lib 'tick::merchant'`: PASS, **19 passed / 0 failed**; `test-core-merchant.log`.
- `cargo test -p mc-edge --lib merchant`: PASS, **4 passed / 0 failed**; `test-edge-merchant.log`.
- `cargo test -p mc-world-conversion --lib roundtrip`: PASS, **28 passed / 2 ignored / 0 failed**; `test-world-conversion-roundtrip.log`.
- `python3 -m tools.harness run fmt`: PASS after `cargo fmt --all`; `.analysis/validation/20261129T062522-fmt-d8cuyqpr/result.json`; outer log `fmt.log`. The formatter also touched the unrelated, already-unformatted-at-HEAD `mc-edge/src/server_duplicate_login_tests.rs`; that file alone was restored byte-for-byte to HEAD and is excluded from this slice.
- `python3 -m tools.harness run code-health`: PASS; `.analysis/validation/20261129T062544-code-health-r2ni8z0l/result.json`; outer log `code-health.log`.
- `cargo clippy -p mc-villager --lib -- -D warnings`: PASS; `clippy-mc-villager.log`.
- `python3 tools/doclinks.py`: PASS, **0 broken** (402 unreachable path references reported); `doclinks.log`.
- `git diff --check`: PASS on the final code tree.
