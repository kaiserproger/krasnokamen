# PerfTickProfile: anti-Xray section compaction

## Result

A 120 s `explore-20` profile named `ChunkSection::with_cells_replaced` as the
hottest self symbol in the captured server work. Its final call to
`ChunkSection::from_indirect` repeated a full 4096-cell scan after the caller had
already compacted the palette and rebuilt the indices. Commit `0a1d2f5b7e243b257df1377a1ad907d463db7e27`
constructs the known-valid section directly. In the interleaved native A/B/A/B
runs, CPU on the comparable `edge-fanout-*` threads fell 13.62%; the removed
callee went from 0.8333 to 0.0000 sampled CPU ms/tick. Wall-time and TPS
improvements are **not** claimed: all runs held the 20 TPS pacing target and the
loaded-host wall results were noisy.

All performance numbers below are diagnostic `mem-run.sh -p` measurements. No
quiet `-x` window or window override was used.

## Workload and setup

- Source base: `8d786bd38f2bb982ac50da436ae03346a5a66de8` (current main when the
  worktree was created), clean. Candidate: the commit above, clean.
- Base server pin:
  `/run/media/kaiserroman/games/solaris-work/pins/8d786bd38f2b-server-x86_64-unknown-linux-gnu/krasnokamen`,
  SHA-256 `d96e51fd814f7c68ba200f64061e60ce5820a87e8fd964c4996c578d0971345d`.
- Candidate server pin:
  `/run/media/kaiserroman/games/solaris-work/pins/0a1d2f5b7e24-server-x86_64-unknown-linux-gnu/krasnokamen`,
  SHA-256 `ba0d9500c9ddf0d7fce6abed13d47236a8f4b12a22459bd837dd6dec47f9355e`.
- Base bots SHA-256:
  `0987899a9bf73fcfcaa61a9d28811a974b855bd64fc671b1f5fe844a43ab36e5`;
  candidate bots SHA-256:
  `8e30edcaa033c890da80e511a3ffdc0362f371627984fab2a6130b2da1a4d547`.
  Each candidate server/bots pair names the same candidate source tree.
- Both kinds were pinned with `pin-release --no-incremental`,
  `RUSTFLAGS="-C force-frame-pointers=yes"` and
  `CARGO_PROFILE_RELEASE_DEBUG=line-tables-only`.
- Host: AMD Ryzen 7 7700, 8 physical cores / 16 logical CPUs, 90 GiB RAM,
  `powersave` CPU governor. The runner reported `CPUQuota=800%`, a 12 GiB memory
  scope, perf-lane CPUs 12–15 and nice 0. The server was further restricted to
  CPUs 12–13 and bots to 14–15.
- `tools.coreperf.profiles explore-20`: seed 42, ordinary generated Overworld,
  20 creative protocol bots on 256-block-spaced anchors, view/simulation
  distance 8, straight-line sprint/jump movement, no edits or recurring
  commands. Native storage and tick WAL remained enabled. The same prepared
  fixture cache was used for every compared run.
- Initial profile: 30 s warmup and 120 s measurement. A/B runs: 30 s warmup and
  60 s measurement each. `perf record` sampled `cpu-clock` at 199 Hz with frame
  pointers; `server_load_profile.py` selected the exact measurement tick window
  and emitted no-inline self/inclusive tables.
- Load average at the initial capture was 20.07 / 18.05 / 17.44. At A1/B1/A2/B2
  it was respectively 21.74 / 21.71 / 20.36, 13.96 / 17.07 / 18.36,
  7.44 / 11.62 / 15.78, and 13.46 / 13.35 / 15.53. This contention is why no
  capacity claim is made.

Raw captures and exact commands are under
`/run/media/kaiserroman/games/solaris-work/receipts/PerfTickProfile/`.
The stock capture helper's process-group forwarding produced two SIGTERMs at
shutdown. The retained `perf_server_capture.py` puts the server in its own
process group and forwards one signal; the compared runs all exited and saved
cleanly. System-wide cgroup profiling was refused by `perf_event_paranoid=1`;
no security setting was changed.

The initial `-p <server-pid>` captures contained the edge fanout/Tokio threads,
not the later-created core tick owner. Therefore shares below are explicitly
of **captured server CPU**, not of total `mc-core-tick` CPU. One candidate run
happened to attach after more threads existed; A/B uses only the
`edge-fanout-*` population present in every run, so the extra threads do not
enter the comparison.

## Hotspot

Initial receipt: `base-explore20/profile.json` and
`base-explore20/perf-3229798.script`.

- 2399 exact ticks in 120 s, 19.9917 TPS; active wall mean 18.316 ms, p95
  31.723 ms. Captured server CPU was 6.3783 ms/tick.
- `crates/mc-world/src/section.rs:232`
  (`ChunkSection::with_cells_replaced`): **0.8442 self ms/tick, 13.23%** of
  captured server CPU; **1.9376 inclusive ms/tick, 30.38%**. It was the top
  self symbol.
- Its callee `ChunkSection::from_indirect` at
  `crates/mc-world/src/section.rs:144` accounted for **0.7667 self ms/tick,
  12.02%**. In the exact-window stacks, **99.73%** of that callee's self time
  had `with_cells_replaced` as a caller.
- The caller had already computed the live palette, remapped every index and
  retained `non_air_count`. The callee repeated the cell scan and palette live
  scan. That is the small, isolated boundary removed by the fix.

## Fix and frozen A/B/A/B

The fix preserves the early all-states-live return, collapses a one-state result
to `Single`, and otherwise directly constructs `IndirectStorage` with the
already-computed palette, indices, air ID and `non_air_count`. Removal path:
revert commit `0a1d2f5b7e243b257df1377a1ad907d463db7e27`.

Every row used the frozen pins above, 1200 exact ticks and the same bots
workload. CPU columns are restricted to the common `edge-fanout-*` threads.
`with... inclusive` is the whole replacement function; `from... self` is the
removed redundant callee. Wall columns are included to expose, rather than
hide, the noise.

| Order | Side | fanout CPU ms/tick | with... inclusive ms/tick | from... self ms/tick | wall mean / p50 / p95 ms |
|---|---|---:|---:|---:|---:|
| A1 | base | 4.5687 | 1.7462 | 0.7705 | 15.394 / 13.474 / 29.464 |
| B1 | candidate | 3.9196 | 1.2018 | 0.0000 | 14.581 / 12.261 / 30.404 |
| A2 | base | 4.8702 | 2.1147 | 0.8961 | 14.247 / 12.173 / 27.984 |
| B2 | candidate | 4.2337 | 1.2312 | 0.0000 | 16.171 / 14.058 / 29.617 |
| mean A | base | 4.7194 | 1.9305 | 0.8333 | 14.820 / 12.824 / 28.724 |
| mean B | candidate | 4.0766 | 1.2165 | 0.0000 | 15.376 / 13.160 / 30.011 |
| B vs A | change | **−13.62%** | **−36.98%** | **−100%** | +3.75% / +2.62% / +4.48% |

Noise: A/A fanout CPU spread was 0.3015 ms/tick (6.39% of the A mean), B/B
0.3141 ms/tick (7.70% of the B mean). A/A wall-mean spread was 1.1466 ms
(7.74% of its mean), B/B 1.5901 ms (10.34%). The fanout mean reduction is
larger than either same-side spread, and the target callee disappeared in both
candidate captures. The wall differences are undetermined under this loaded
host and do not support a wall-time or capacity claim.

## Correctness fence and validation

- `section::tests::replaced_cells_leave_no_unused_palette_state` passed on the
  base before the edit. It checks the removed ore is absent from the palette,
  surviving cells and `non_air_count`, the untouched source, and single-state
  collapse.
- Candidate `cargo test -p mc-world --lib section::`: **18 passed**.
- Candidate `cargo test -p mc-world --lib native::codec`: **9 passed**.
- Candidate `cargo test -p mc-edge --lib anti_xray`: **11 passed**, including
  enclosed-ore replacement, border reveals, cache reuse and real-ore reveals.
- Candidate `cargo check -p mc-world --lib`: passed.
- Candidate `cargo clippy -p mc-world --lib -- -D warnings`: passed.
- `python3 -m tools.harness run code-health`: passed.
- All four native A/B workload receipts report `status=measured`, 20.0 TPS,
  zero input drops, zero reliable drops, no close causes and clean final
  shutdown/save. Every run was a hit on the same fixture-cache key, and each
  receipt's cgroup CPU sample reported `nr_throttled=0`.
- `python3 -m tools.harness run fmt` failed only on the untouched
  `crates/mc-edge/src/server_duplicate_login_tests.rs` formatting diff. No
  unrelated file was changed. Main owns the integrated full correctness run.
