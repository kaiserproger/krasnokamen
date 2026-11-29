# Seed-24 housing and second birth

Frozen base: `678825602cbeee894065ee813812908f5606f012`. Fix: `100bf73bd6e7174fe4d815230a73df2ab1868f10` on `wt/CivPlanner`. No harness or milestone changes.

## Baseline trace

The separate observer defect is in `tools/harness/backends/village_autonomy_qa.py:580-601` (`_settlement_stock`): after a scan returns `client chunk is not loaded`, it waits for `[28,68,-168]` (chunk `[1,-11]`) without moving the bell observer into range. `civilization_seed_qa.py:1258-1259` correctly stops on the resulting storage error. No check was suppressed or narrowed. Main owns routing this independently.

Ran the unchanged seed-24 windowed-native `civilization-seed-qa` with `MC_CORE_PHASE_LOG=1 RUST_LOG=info,settlements::construction=debug`, a clean base pin and the same native client as CivBirths. See `.analysis/validation/20261129T061034-civilization-seed-qa-tzwz6ocx/{result.json,server.log,civilization-seed-qa/scenario.json}` and `.analysis/civ-planner/base-trace.txt`. Exit 1; `births=false`, `new_house=false`; the gate stopped because the observer could not load the new Storage chest at `[28,68,-168]`, not because this run hit 96,000 sprint ticks. The earlier uninstrumented CivBirths receipt hit the actual bound with no House project seen; this fresh replay reproduced one birth and no certificate, but eventually selected a House before the observation failure.

- Claim at sim tick 1,526; one audited birth at 2,926 (`server.log:56445,109170`). Housing need was correct: the physical priority scan reported `beds=6 residents=6 funded=false` immediately after the birth (`server.log:109697`; `construction.rs:1088,1165,1185` at the base). The ordinary lane also seeks a House at six certificates and six residents (`construction.rs:1048-1058`). The three related rows do not describe this specific refusal: the adopted Houses were certified, iron was smelted and wool delivered, and the existing funded-project-advance verdict was true.
- Wrong priority predicate: base `construction.rs:1729-1732,1867-1872` held optional streets only **after** a worker had claimed a demanded extraction source. At tick 4,480 the House still needed logs, the trace showed `Some(Lumberjack)` and a certified-but-unstaffed camp (`no_source: Some(Lumberjack)`, not `LumberCamp`); a road was active on the next pass (`server.log:167559` and `tick=4500`). At tick 8,920 the same gap preceded another lamp (`server.log:334483` and `tick=8940`). Streets bound the available Builders; the sampled planner was `no_builder` through tick 28,100. When no project was left at tick 28,700, the lamp phase had exhausted coal/torches: the House's `torch 0/3` named `minecraft:coal` as its missing leaf (`server.log:1075802`; scenario snapshots show coal 7 before lamps, 3 with lamps, 0 after). At sprint 36,000 it still had no torch or coal in store despite 97 birch logs, 78 cobblestone and seven white wool. `funded_variant` rejected it before a site sweep (`construction.rs:652-673`; `construction_site_refusals.rs:1067,1108-1121`).
- Lumber Camp was admitted first at tick 52,440 and completed at 77,000. A miner delivered coal later. The funded House then waited on the receiving-capacity lane (5/27 free slots at tick 77,300; `construction.rs:1703`, `construction_storage.rs:137-199`) and its bound warehouse Builder (`construction.rs:1722`, `construction_builders.rs:141-150`), not on a permanently invalid lot. Once Storage completed at 99,376, the priority House sweep found legal lots and selected `[89,63,-298]` by 99,500 (`server.log:3725567,3725725,3730292`); no House completion was audited before the observer failure. The receiving-capacity policy is unchanged.
- Second birth: 83 complete windows after the first birth, 29,856 unpaired decisions, 13,562 food refusals, 705 willing initiations, **0 eligible neighbors seen**, 0 compatible pairs, 0 new courtships, 0 spare-bed requests (`villager/brain/social.rs:36-60,877-912,936-957`). The run did not fail a second bed route: it never got that far. Ration replenishment itself requires a reachable free bed (`villager/brain.rs:1004-1048`), so delayed housing can account for the stalled willingness/pairing; the historical contrasting run on the same CivBirths product logic found a matched pair only after housing completed, twice (one aborted, one gave birth). This comparison is corroboration, not evidence that every failed pair had a housing cause.

## Predicate fix and control

`construction.rs:1863-1874` now reserves the street decision for later while a demanded extraction source has a simulated work point, even before its staffing succeeds. No source means no hold. Owner orders, funded buildings, site bounds, receiving-capacity priority and fortifications are unchanged. No birth-specific product change: the trace does not identify a wrong birth predicate.

`cargo test -p mc-core --lib optional_lamps_wait_for_an_unstaffed_active_source` on the actual preimage plus the test: exit **101** at its admission assertion (the only project is a Lamp); `.analysis/civ-planner/failing-first.log:188-206`. With the fix, `settlements::construction::planner_tests` exit **0** (49 pass) and `settlements::construction::fortification_tests` exit **0** (10 pass). Logs and exit files: `.analysis/civ-planner/{planner_tests,fortification_tests}.{log,exit}`. The regression also asserts that a town with no matching source still admits the funded lamp.

## Single candidate gate — still red in the product

`.analysis/validation/20261129T065533-civilization-seed-qa-0o8hfbgf/result.json` records clean `100bf73bd6`, seed 24, server SHA-256 `b246201f10c3f8170f04a21ca277adc25450b42f4de8afc291daf47ae5f16baf`. Exit **1** (`.analysis/civ-planner/candidate-gate.exit`), `new_house=false`, `births=false`. It stopped on unchanged status/buildings from sprint 54,000 to 78,000, **not** on remote storage or a capture error. No retry for green.

- The product still never selected a House. The town had six beds for six residents; all 4,639 priority-House eligibility checks with ready POIs reached `funded=false`. Early optional lamps still occurred when the demanded Lumberjack did not yet have a certified LumberCamp (`server.log:288374,1080274`); the fix does not promise a source that does not exist. Lumber Camp was admitted by tick 55,340 and completed at 77,572. There was no later site-admission attempt for House.
- The last snapshot (sprint 78,000, game time 118,311) shows no project, **105 oak logs, 237 cobblestone, eight white wool, zero coal/charcoal/torches**. The planner line at tick 118,680 says `demand=Some(Miner)` and `torch 0/3` (`server.log:4453890-4453897`). `WaitingNeed` is direct inventory telemetry, not a recipe balance; for example `oak_planks 3/106` does not discount craftable planks. Torch's actual grid recipe requires a stick and **exactly coal or charcoal** (`data/vanilla/data/minecraft/recipe/torch.json:4-17`). The full bill therefore cannot pass the funding predicate, regardless of builder or site availability.
- Separately, one birth was audited at sim tick 2,690 and witnessed by the client at sprint 600; population ended at six from five. The **95** complete postbirth courtship windows contain 34,150 unpaired observations, 15,208 food refusals and **953 individually willing** observations with **zero neighbors passing distance/activity/order**, zero compatible pairs, zero courtships and zero pairing-bed requests. `social.rs:890-904` checks the eight-block distance before a neighbor's willingness or household; `:936-957` checks the bed only after the pair. This was a pairing-opportunity failure, not a recorded bed-search refusal. No evidence that the torch deficit accounts for that failure. See `.analysis/civ-planner/candidate-trace.txt`.

The position samples explain why this cannot be attributed only to distance or only to food. Across the 18 willing windows, the planner logged all six residents on 1,080 passes. Of those passes, 721 had no awake pair within eight blocks; 359 had at least one awake pair within eight blocks, but the aggregate courtship gate never saw a candidate from a willing lower-slot initiator. The sampled positions are from the earlier settlement phase (`tick/dimension.rs:476-479`), not the exact courtship branch, and do not include per-actor rations. Do not remove the slot-order check or widen range from these aggregates. The separate next proof is per-actor willingness and neighbor-gate rejection during a willing window.

For example, at tick 106,200 the Weaponsmith, Miner and Farmer were awake and within about three blocks of one another at the plaza (`server.log:3985643-3985648`, all in `Meet`). Thus a universal lack of nearby adults is ruled out in those samples; the remaining question is which resident was actually willing at that moment and which predicate rejected their specific candidates.

## Torch, charcoal and F3

`construction.rs:3199-3225` looks for an extraction profession from the whole-bill recipe probe, not a furnace product. `construction_availability.rs:374-415` maps coal to `Miner`; `villager/mining.rs:456` takes coal from coal ore on the quarry route. The trace shows extraction demand, not a charter to make charcoal. Stocked coal or charcoal can fund a torch, but the town's grid proof cannot smelt a log (`construction_crafting.rs:1229-1232`). Vanilla does have the log-to-charcoal furnace recipe, and `registry_inventory_tests.rs:13-68` exercises that native furnace behavior via player-inserted items.

The autonomous product scheduler has only `Iron` and `Stone` (`registry.rs:30-75`; `villager/smelting_cache.rs:170-182`); `charcoal` only appears in the preferred **fuel** table (`registry.rs:677-678`, `villager/smelting.rs:397-440`). No production demand means no village charcoal job, with or without fuel protection. Candidate furnace `[132,77,-215]` did receive usable fuel: at game tick around 4,400 it showed raw iron, iron output and `lit_time_remaining: 1215` (`server.log:165530`). Its retained `RecipesUsed` entries are only iron, up to four ingots; no charcoal observed (`server.log:1179523`). After the lamp phase the miner made multiple heavy-load trips, but later hit `closed_obstruction` at tick 104,409 without restoring usable torch stock (`:1222229,2129520,2866537,3918495`). F3's fuel protection (`construction_supply.rs:39-55`, `villager/smelting.rs:384-395`) governs fuel for existing tended production; it did not remove autonomous charcoal. F3 preimage `05bd511fda09` already had an iron-only tender (`villager/smelting.rs:1,96-111` at that revision), with no charcoal demand or load task. Older seed-24 evidence on `503e95bd03` (without the F3 port) already shows an unfunded House with torch `0/3`, along with other shortages (`receipts/D145Gameplay2/CIV-GATE/evidence.md:28-40`).

### Same seed with the pre-F3 server

One diagnostic comparison, not another attempt to pass the candidate:
`.analysis/validation/20261129T074506-civilization-seed-qa-22l4xsvi/result.json`.
The result's `tree` names the unchanged harness checkout (`100bf73bd6`); the
actual product under test and snapshot reader were the clean, pinned
`05bd511fda091bf3d59467dc49f9be58977597b2` executables (server SHA-256
`31961cab3a4690d9da9e31147124bd7af5cb7e6bc112eac4494ced98e1327b25`).
Same seed, client, stock fixture and trace settings. This is an ancestral
comparison, not a one-hunk reversal, and does not isolate other product changes
between those commits.

- Exit **1**, `new_house=false`, `births=false`, unchanged status/buildings
  between sprint 69,000 and 93,000. One birth at tick 2,772 and no House
  project. There were 1,387 unfunded priority house checks; the earliest
  stock shortage included wood and `torch 0/3`, not lack of a legal site.
- Every sampled bank held zero charcoal. The town furnace cooked iron with oak
  logs used as fuel (`server.log:303455`), not logs as an input for charcoal.
  Coal did **not** run out entirely in this control: there were at least two
  coal while the first House checks were blocked after the lamp phase, and the
  final stock still held one coal and one torch (plus 160 birch logs, 256
  cobblestone and seven wool). The final planner held a Storage project at
  43/139. Thus absence of autonomous charcoal predates F3; identical coal
  exhaustion is **not** reproduced in the pre-F3 run. The F3 fuel preference
  changed the iron tender's fuel choices, but this contrast does not prove F3
  caused the candidate's zero-coal state.
- Independent courtship observation: 117 complete postbirth windows, 1,586
  willing initiations and 788 eligible nearby body checks, but none passed
  the neighbor's willingness/partner predicate (`social.rs:898-902`).
  No compatible pair, no pairing-bed request. This is distinct from the
  candidate's zero neighbors passing its earlier filter and is not resolved
  by the street predicate fix.

The remaining housing failure is an unsupplied actual torch ingredient, not
a false-negative site sweep. Changing the autonomous supply policy (where the
town should obtain coal/charcoal, or whether optional consumers should preserve
it) requires a focused supply change and its own red/green proof; no recipe,
workforce, building or birth requirement was softened in this lane. The
storage observer issue is independently routed by Main. Ledger unchanged
(185 open on this branch); no row promoted.