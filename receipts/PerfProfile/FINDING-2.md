# PerfProfile finding 2 — remove the duplicate required-block parse

Quality label: **diagnostic-only `-p` measurement**. No `-x` window was used or claimed. This is the same offline `content verify` workload as `FINDING.md`, not a live-capacity or production startup-latency claim.

## Result

Fixed in commit `e56ea5bf0e399cdadcf93470d8ab320a89ca013e` (`perf: reuse block report for light faces`). `mc_data::block_light::load` now takes the caller's existing `&[BlockReport]` and passes it to `parse_raw`/`shape_faces`. The previous implementation parsed `REQUIRED_BLOCKS` again inside `parse_raw`. All callers were migrated; the parser, embedded JSON, report types, and parsed data are unchanged.

The committed candidate pin is clean and nonincremental:

- Base: `f37903548529bf65319988fbd4786d581f0ab74f`; pin `f37903548529-server-x86_64-unknown-linux-gnu`; binary SHA-256 `d6d79541c43478c9bfb11f68a29a8d24db152faf324717419e291f405ac57d88`.
- Candidate: `e56ea5bf0e399cdadcf93470d8ab320a89ca013e`; pin `e56ea5bf0e39-server-x86_64-unknown-linux-gnu`; binary SHA-256 `79a0ce9fccdad7b4e4fef7d74b5668d90b91b83436b171b9ef0dbdfed7bdafa1`.
- Both pins used `RUSTFLAGS=-C force-frame-pointers=yes`, `CARGO_PROFILE_RELEASE_DEBUG=line-tables-only`, and the same release/target profile. `commit-pin.txt`, `commit-pin-build.txt`, and both pin manifests record provenance.

## Call count and call graph

A temporary `AtomicUsize` at the entry to `krasnokamen_required_blocks_report` counted every wrapper invocation in one real command:

```sh
krasnokamen --config receipts/PerfProfile/content-verify/absent-server.toml \
  content verify --cache wt/PerfProfile/data/vanilla
```

The instrumented base pin (`f37903548529-e27f63c3-server-x86_64-unknown-linux-gnu`, binary SHA-256 `081daff583242e8e29427b60cb9cc3de2b4f16b5a1f18155fa65327a1a9d091c`) exited 0, printed `content cache verified`, and emitted exactly:

```text
PERF_REQUIRED_BLOCKS_CALL=1
PERF_REQUIRED_BLOCKS_CALL=2
```

Evidence: `fix/count.stdout.txt`, `fix/count.stderr.txt`, `fix/count-pin.txt`, and `fix/count-pin.sha256`.

The source call graph identifies both calls. `validate_startup_data` parses once at `crates/mc-edge/src/startup_data.rs:12`, then calls `load_effective_block_light(root, &blocks)`. On the base, `block_light::parse_raw` called `krasnokamen_required_blocks_report()` again for `shape_faces` (`fix/base-call-graph.txt`). The candidate's instrumented content-verify run emitted only `PERF_REQUIRED_BLOCKS_CALL=1` and exited 0 (`fix/reuse-count.stdout.txt` and `fix/reuse-count.stderr.txt`; diagnostic candidate binary SHA-256 `8df8780e1856e5db50b089a81fa9ebe48d644de9a1174395c6dac5a92f7db92f`). The production difference between that diagnostic candidate and the committed candidate is only removal of the counter.

`CoreRegistry::load` had the same hidden second parse after constructing its block registry; it now passes its existing report too. No separate live-server startup count or timing was measured.

## Correctness fence on the real cache

A temporary external diagnostic example (not committed and not a unit test) walked the report produced from the real embedded `required_blocks.json` and emitted every field separately, in order: block identifier, every schema property name and value, every state id/default flag, and every state property name/value. Base and candidate outputs were compared with `cmp`.

- 1,286 blocks; 35,723 states; 2,313 schema properties; 158,409 state properties.
- 439,899 output records.
- Base SHA-256: `33b718f1ff1165e6753f06368b614447d5d0c2328899cad46cf60a864bea0b21`.
- Reuse-candidate SHA-256: `33b718f1ff1165e6753f06368b614447d5d0c2328899cad46cf60a864bea0b21`.
- `cmp` exited 0: outputs were byte-identical.

Evidence: `fix/base-report.txt`, `fix/reuse-report.txt`, `fix/reuse-report-cmp.txt`, and their build logs. Every measured `content verify` invocation also had to exit 0 and print `content cache verified`; the A/B driver failed closed otherwise.

## Frozen interleaved A/B measurement

`fix/ab_content_verify.py` ran eight pairs. Each pair was A/B/A/B, with the base/candidate labels reversed on odd pairs, giving 16 successful runs per binary in one session. Each child used the same real 461 MiB `data/vanilla` cache, absent config path, arguments, runner CPU placement, and 12 GiB memory scope. Wall time came from `perf_counter`; user/system CPU came from per-child `getrusage` deltas. Raw records and all stdout/stderr are under `fix/ab-final/`; summaries are in `fix/ab-final/results.json` and `fix/ab-final.log`.

| Metric | Base median | Candidate median | Median change | Base mean | Candidate mean |
|---|---:|---:|---:|---:|---:|
| Wall | 370.824 ms | 316.968 ms | **−14.52%** | 374.116 ms | 317.564 ms |
| Total CPU (user + system) | 367.633 ms | 316.255 ms | **−13.98%** | 371.013 ms | 315.990 ms |
| User CPU | 204.245 ms | 164.400 ms | **−19.51%** | 204.634 ms | 165.552 ms |
| System CPU | 162.595 ms | 151.723 ms | **−6.69%** | 166.379 ms | 150.438 ms |

Noise and separation:

- Sample standard deviation for wall was 14.138 ms base / 7.654 ms candidate; for total CPU it was 14.179 ms / 7.087 ms.
- Wall ranges were 356.545–413.431 ms base and 307.037–330.180 ms candidate. Total-CPU ranges were 355.661–412.769 ms base and 306.423–326.561 ms candidate. Thus the candidate maxima were below the base minima in this session.
- All eight within-pair total-CPU deltas favored the candidate: −46.152, −56.307, −46.915, −54.159, −56.567, −73.578, −43.337, and −63.170 ms. Median paired delta: −55.233 ms.
- The host was heavily shared: one-minute load average was 55.16 immediately before and 55.82 immediately after (`fix/ab-final-setup.txt`). These numbers are therefore diagnostic for this same-session workload, not an expected startup-time promise.

## Why not a parse-once clone cache

The two calls made a cache eligible, so a separate `LazyLock<Vec<BlockReport>>` candidate returning `REPORT.clone()` was built and measured before choosing report reuse. It preserved the field dump and reduced wrapper execution to one parse, but cloning still allocated every map/string and did not improve the target workload:

- Base/candidate median wall: 353.870 → 367.212 ms (**+3.77%**).
- Base/candidate median total CPU: 349.683 → 366.033 ms (**+4.68%**).
- User CPU moved −5.19%, but system CPU moved +15.53%; all eight within-pair system-CPU deltas were positive.

That candidate was rejected and not committed. Evidence: `fix/ab-diagnostic/results.json`, `fix/ab-diagnostic.log`, and `fix/ab-setup.txt`. The landed fix removes the duplicate parse instead of adding a cache or cloning the report.

## Focused validation

- `python3 -m tools.harness run fmt` — pass (`fix/fmt-final.log`).
- `python3 -m tools.harness run code-health` — pass (`fix/code-health.log`).
- `mc-data --lib block_light` — 15 passed, 0 failed (`fix/test-mc-data-block-light-final.log`).
- `mc-edge --lib startup_data` — 18 passed, 0 failed (`fix/test-mc-edge-startup-data.log`).
- `cargo test --locked -p mc-world --lib light` — 38 passed, 0 failed, 2 ignored (`fix/test-mc-world-light-final.log`). An earlier `light_tests` filter selected zero tests and is not counted as a pass.
- `cargo check --locked -p mc-worldgen --bin chunk_storage_probe` — pass (`fix/check-mc-worldgen-chunk-storage-probe.log`).

Per owner D162, no whole-crate/workspace test run or concurrent full `run correctness` was performed; Main owns the single full correctness pass before push.
