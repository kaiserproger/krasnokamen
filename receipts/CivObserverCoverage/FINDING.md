# Civilization workstation observer coverage

## Failure and fix

[The seed-24 run](../CivGateCandidate/FINDING.md#why-the-workstation-scan-failed) stopped at sprint 3,000: `_aim_at_baby` teleported the observer to `(122, 71.69, -291.5)`, then ran out of attempts with a block in the crosshair. `capture_baby` recorded the miss, but the exception had skipped the return path in `capture_target`. `building_blocks` returned to the pose it inherited, not to the founding bank. The first workstation scan column, `(134, 70, -217)`, was five Z chunks from that pose and the client refused the read.

- `tools/harness/backends/civilization_seed_qa.py:637–655,678–685,694–710`: before propagating `_BabyLeftView`, `capture_target` sends one return teleport to the saved position and waits for the client's observed horizontal arrival via `ProbeSteps.wait` (`tools/harness/backends/probe_steps.py:96–135`). This restores the observer for all downstream readers; the miss remains a miss, with no new aim attempts.
- `tools/harness/backends/civilization_seed_qa.py:964–977,1041–1057`: the shared workstation scan waits for the chunks covering its bounded columns before reading. Position arrival alone is not a chunk-streaming signal. This uses the existing loaded-block event wait, not a sleep or scan retry.

## Red / green

`tools/harness/test_civilization_seed_qa.py:222–287` drives the real `observe_baby` → `capture_baby` → `_aim_at_baby` chain, then calls `workstation_blocks`. A stateful MCP double unloads both bank chunks on the outbound teleport, shows the return only on the state-change event, and delivers bank chunks separately on loaded-block events. The test checks that the baby miss survives and that the scan sees the furnace.

All commands ran through Main's `tools/dev/mem-run.sh -m 12G` in `wt/CivObserverCoverage`. Console logs and runner exits are retained in the worktree's external `receipts/CivObserverCoverage/` directory (`WT_RECEIPTS`).

| Check | Observed result |
| --- | --- |
| `python3 -B -m unittest -v tools.harness.test_civilization_seed_qa.CivilizationEvidenceTests.test_occluded_baby_capture_leaves_the_founding_workstation_columns_readable` | **Red** on `4bdda182f4f2` plus only the new test, exit 1. The downstream call raised `RuntimeError: client chunk is not loaded at 134, 70, -217` at the old `workstation_blocks:1035`; see `control-red.log`. |
| `python3 -B -m unittest -v tools.harness.test_civilization_seed_qa tools.harness.test_split_civilization` | **Green** with the exact same test and the fix: 60 tests passed, exit 0; see `backend-green.log`. |
| `python3 -B -m tools.harness run fmt` | Exit 1 on inherited Rust formatting only: `crates/mc-core/src/settlements/construction.rs:1865` and `construction_planner_tests.rs:265,275`. These files are outside the harness patch. Evidence: `.analysis/validation/20261129T103926-fmt-z0g45cj3/{result.json,fmt.log}`. |
| `python3 -B -m tools.harness run code-health` | Passed, exit 0; evidence: `.analysis/validation/20261129T104003-code-health-thjo3owr/result.json`. |

No live gate was run for this change. Crossing sprint 3,000 live remains for Main's single post-merge run; no ledger rows were changed.
