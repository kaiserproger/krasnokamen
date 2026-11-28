# L2 verdict for the 2026-11-29 batch (owner D163)

Two full `run correctness` runs on the pre-slice tree `bbfbc1584`:

- `20261128T170527-correctness-7rdyx1mk`: timed out at Main's own 3000 s cap during the workspace
  test stage under host load ~47; the same spawn-audit test passed in that run (test.log:2537).
- `20261128T175544-correctness-c5wj_mii`: completed in 4137 s with **one red of 9615** —
  `mc-core natural_spawn::audit_s12_tests::whole_pass_matches_old_spawn_output_and_cadence`
  (2501/9615, 20.791 s, `assert_eq!(a.eligible, b.eligible)` differing by the chunk `(-5, 1)`).

Verdict on that red: **pre-existing flake, not caused by either slice.** The exact failing
pre-slice commit is `bbfbc15840a` (`20261128T175544-correctness-c5wj_mii/result.json`).
The cause is not yet known; parallel load was present but has not been shown to cause it.
- The same test also failed in an older BattleTickPerf full run; exact tree not recorded.
  Its log is `wt/BattleTickPerf/.analysis/codex-logs/battle-tick-perf/fix4-full-tests.log`
  (dated 2026-11-11).
- Three standalone reruns on `61519953e` (the tree *with* both slices) passed: 6.49 / 6.07 / 6.01 s.
- Tracked open as `SPAWN-AUDIT-S12-CHUNK-SET-FLAKE-UNDER-LOAD`; not hidden, not re-pinned green.

The two slices merged into local HEAD (`c69b8a7fa` mc-blueprint, `6a2e1a7e3` parse-once) are not
covered by those pre-slice full runs. The five D163 filters finished before the F3 merge
on `61519953e`: `blueprint` 60 passed, `species_tests` 5, `mc-blueprint --lib` 0 registered,
`mc-data --lib block_light` 15 passed (1 ignored) and `mc-world --lib light` 38 passed (2 ignored).
Each exited zero: **118 tests passed on the D163 tree**. The separate `mc-edge --lib startup_data`
filter passed 18 tests, but spanned the F3 merge `565fd1368` and is not attributed to `61519953e`.
