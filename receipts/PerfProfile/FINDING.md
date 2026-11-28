# PerfProfile finding — content-cache startup validation

Quality label: **draft; diagnostic-only profile**. This is one offline content-cache validation run, not the canonical non-smoke catalogue-load window and not a publishable startup-time or capacity number. Main explicitly directed the `-p` lane because no owner-dated `-x` grant exists.

## Workload and source identity

- Base/head: `f37903548529bf65319988fbd4786d581f0ab74f` (`wt/PerfProfile`), clean before and after profiling.
- Frozen server pin: `/run/media/kaiserroman/games/solaris-work/pins/f37903548529-server-x86_64-unknown-linux-gnu/krasnokamen`.
- Binary SHA-256: `d6d79541c43478c9bfb11f68a29a8d24db152faf324717419e291f405ac57d88`.
- The pin manifest records a clean, nonincremental release build and the source identity above. The build invocation supplied `CARGO_PROFILE_RELEASE_DEBUG=line-tables-only` and `RUSTFLAGS=-C force-frame-pointers=yes`; the capture contains Rust caller frames.
- Input: the worktree's real 461 MiB `data/vanilla` cache. The command completed successfully and printed `content cache verified`.
- Concrete command (under Main's runner):

```sh
/run/media/kaiserroman/games/solaris-work/solaris/tools/dev/mem-run.sh -p -m 12G \
  /usr/bin/time -v -o /run/media/kaiserroman/games/solaris-work/receipts/PerfProfile/content-verify/time.txt \
  perf record -e cpu-clock -F 999 --call-graph fp \
  -o /run/media/kaiserroman/games/solaris-work/receipts/PerfProfile/content-verify/perf.data -- \
  /run/media/kaiserroman/games/solaris-work/pins/f37903548529-server-x86_64-unknown-linux-gnu/krasnokamen \
  --config /run/media/kaiserroman/games/solaris-work/receipts/PerfProfile/content-verify/absent-server.toml \
  content verify --cache /run/media/kaiserroman/games/solaris-work/wt/PerfProfile/data/vanilla
```

`content verify` exercises `discover_content_cache` → `validate_content_cache` → `validate_startup_data`, the same cache-validation boundary called by normal startup (`crates/mc-edge/src/content_cache.rs:283-305`, `crates/mc-edge/src/startup_data.rs:9-23`). It does not open a world or run ticks.

## Measurement setup and noise

- Host: AMD Ryzen 7 7700, 8 physical cores / 16 SMT threads, Linux `7.0.0-43-generic`; 90 GiB RAM class. `perf_event_paranoid=1` permitted this own-process capture.
- Runner: diagnostic `-p` lane (last four logical CPUs), 12 GiB memory scope. No `-x` quiet-window claim.
- Profiler smoke before measurement: exit 0, 18 samples, zero lost samples; `profiler-smoke/`.
- Measured command exit: 0. `/usr/bin/time` wrapped `perf record` and reported 1.03 s elapsed; this includes profiler overhead and is not a clean startup-time benchmark.
- Capture: 370 `cpu-clock` samples, approximately 370.37 ms sampled CPU, zero lost samples. One sample is 0.270 percentage points, so small leaf rows are noise.
- Host load immediately before/after: 37.96 / 36.84 (1-minute load average). The host was heavily shared; percentages identify this run's sampled call stacks, not expected production latency.
- Raw profile and reports: `content-verify/perf.data`, `setup.txt`, `finish.txt`, `time.txt`, `stdout.txt`, `stderr.txt`, `self-symbols.txt`, `inclusive-symbols.txt`, and `hotspot-callers.txt`.

## Hotspot

**`crates/mc-data/src/blocks.rs:80`** — `serde_json::from_str(REQUIRED_BLOCKS)` inside `mc_data::blocks::krasnokamen_required_blocks_report` — accounts for **21.89% inclusive sampled CPU time (81/370 samples)**. Its immediate serde deserialization callee accounts for **21.35% (79/370)**, and the filtered call graph (`hotspot-callers.txt`) confirms that the time is deserializing `RawBlock`/`RawState` maps and sequences, rather than unrelated work attributed to the wrapper.

The wrapper itself has 0.00% self time; the 21.89% is an inclusive boundary share. Inclusive rows overlap and must not be summed. The largest single self-time leaf was libc `statx` at only 3.78%, while the embedded block-report parse was the largest coherent project-level inclusive operation in this capture.

## Fix decision

**No fix implemented.** This single offline validation profile establishes where time went, but not a small, provable optimization. A cache or ownership/API change for the parsed block registry would first need real call-count/lifetime evidence and a behaviour fence across normal startup; adding one here would be speculative. There are therefore no candidate measurements, before/after claims, code changes, tests, or fix commits. Any follow-up should first repeat the concrete workload and then use frozen base/candidate pins in interleaved A/B/A/B order under an authorized measurement window.
