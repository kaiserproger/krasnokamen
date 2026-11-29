# Certified farm staffing: job priority, not certification

On `e2db5579872ef6b293f7e88036a17c248352c6ff`, a free resident chose a certified lumber camp over a reachable certified farm. The farm and its composter were present. Nothing harvested the mature crop because the resident never became a Farmer.

## Where the job was lost

- The seed-24 run already listed a Farmer workshop among its pre-stock certificates; the retained checkpoint still had the composter and 27 mature crops, but no Farmer and no edible stock in certified Storage (`receipts/CivBirthProof/FINDING.md`). The run's `scenario.json` shows the two observed working adults as Builders at client tick 3231; at 31150, the observed employed adults were a Weaponsmith, a Mason and a Miner. These are role observations, not a record of which workstation routes the allocator accepted or rejected. The controlled reproduction below isolates a source mechanism; it does not reconstruct each seed-24 decision.
- The preimage's `crates/mc-core/src/settlements/allocator.rs:1320–1357` enumerates certified work points, including the composter's Farmer slot, and checks the real workstation, radius and claim. The farm loses at **`allocator.rs:1362–1374`**: Lumberjack ranked 2, Miner 1, and Farmer 0 like any other workshop. `:1389–1393` tries the sorted list from the highest end. The adult claims the reachable lumber camp first; `crates/mc-core/src/villager/brain.rs:1090–1107` then adopts the claimed job's profession when in reach. `crates/mc-core/src/villager/harvest.rs:286–318` will not harvest that farm without a working Farmer bound to its certified job.
- The regression does not run construction recruitment or require any builder to be released. The street row's existing reversal removes the release already present in main's `crates/mc-core/src/settlements/construction.rs:2992–2999`; it was checked and is not duplicated. Ordinary building recruitment retaining the Builder career (`construction.rs:3081–3088`) is unchanged.
- The final fix gives the first unclaimed farm priority once Storage is certified (`allocator.rs:1368–1376`). Both facts come from the existing certified-work-point walk: Storage at `:1322–1326`, an already-claimed valid Farmer slot at `:1350–1363`. Before certified Storage, extraction retains its bootstrap priority. After a farm is claimed, additional farm slots have their ordinary rank. Route admission, search budget, claim and profession rules are unchanged. No crop scan, new assignment path or profession replacement was added.

## Control

The fixture certifies a real camp, farm, and empty Storage chest, puts a mature carrot in the farm, and binds one unemployed adult in a loaded, walkable chunk. It steps the normal allocator and villager brain. No profession, job claim, harvest output or storage input is injected. It asserts the chosen farm POI and Farmer profession, an age-zero crop update emitted by harvest, and actual carrots in certified Storage.

Exact libtest selector:

```text
settlements::allocator::tests::certified_farm_gets_a_farmer_and_stocks_harvest_before_extraction
```

The preimage run added only the test and failed its first behavior assertion at `crates/mc-core/src/settlements/allocator_tests.rs:1209`: `the available adult must claim the certified farm, not the nearer lumber camp`. Actual `[3,201,1]` (camp), expected `[3,201,4]` (farm). Nextest ran exactly one test; child exit `100`, harness exit `1`. The assertions were not changed after red. The ledger's production-only reversal patch uses the real preimage, not a replacement fixture.

The first candidate passed the stocking test but exposed an existing bootstrap contract: `settlements::allocator::tests::settlement_without_storage_fills_a_reachable_resource_job_before_a_nearby_workshop` expected `[13,201,10]` (lumber camp) and got `[2,201,8]` (composter). The final policy preserves extraction priority until Storage is certified. Neither regression's assertions changed; rustfmt only wrapped the stocking test's last assertion after the first red/green pair.

## Checks

All commands ran in `wt/FarmStaffing` through Main's `tools/dev/mem-run.sh -m 12G`. For each test case, the table lists the arguments after `python3 -m tools.harness run`. Log and result paths are relative to that worktree.

| Check | Tree | Result | Receipt directory under `.analysis/validation/` |
| --- | --- | --- | --- |
| `test -p mc-core --lib settlements::allocator::tests::certified_farm_gets_a_farmer_and_stocks_harvest_before_extraction -- --exact` | Base + test only | Red: 0 passed, 1 failed; exit 1 | `20261129T124858-test-u0qo8d6m` |
| `test -p mc-core --lib settlements::allocator::tests::certified_farm_gets_a_farmer_and_stocks_harvest_before_extraction -- --exact` | First candidate | Green: 1 passed; exit 0 | `20261129T125239-test-ragfzlco` |
| `test -p mc-core --lib settlements::` | First candidate | 1142 passed, 1 failed (bootstrap); exit 1 | `20261129T125541-test-gj4uwgon` |
| `test -p mc-core --lib settlements::allocator::tests::certified_farm_gets_a_farmer_and_stocks_harvest_before_extraction -- --exact` | Final candidate | Green: 1 passed; exit 0 | `20261129T130534-test-7ltp83hq` |
| `test -p mc-core --lib villager::` | Final candidate | 430 passed; exit 0 | `20261129T130634-test-4__oasp3` |
| `test -p mc-core --lib settlements::` | Final candidate | 1143 passed, including the original bootstrap check; exit 0 | `20261129T130913-test-mr5th_pr` |
| `fmt` | Final candidate | Pass; exit 0 | `20261129T130523-fmt-foqgzvgb` |
| `code-health` | Final candidate | Pass; exit 0 | `20261129T131630-code-health-hg7oo4eb` |

The new row `CIV-SEED24-CERTIFIED-FARM-UNSTAFFED` remains open. This does not
change first-farm seed funding, first lumber-camp staffing with no farm, or
street Builder release. No civilization gate was run and no row was promoted.
