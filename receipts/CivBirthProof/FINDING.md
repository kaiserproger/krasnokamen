# Seed 24: a seventh bed arrived, but the town lacked a second ration

The run produced **one real birth, not two**. The decisive unmet prerequisite in the retained terminal state is **food for a second willing adult**: the six residents shared only four bread (16 points total), their internal food levels were all zero, and the sole certified Storage chest had no edible stock. Two parents need 12 points each, before production reservations. A seventh complete, roofed and unclaimed bed did appear late. This run does not show a fully eligible pair being rejected by the neighbor-order fix.

## What the gate actually rejected

Source: `wt/MainCivGate/.analysis/validation/20261129T114342-civilization-seed-qa-l24cffoh/`, clean run tree `328023e2e7e2b510ee89e603e5b39f5f7a20d02b`, seed 24. `result.json` records 3106.298 s, `births=false`, and this entire `birth_verdict`:

```json
{"reason":"Birth proof requires retained server claim/birth audit events and a current clean checkpoint.","status":"unverified"}
```

- `server.log:18`: `settlement_claim settlement=1 tick=2038`. The post-claim baseline query was tick **2176**, with **5** members. `server.log:100`: `settlement_birth child=56670894-e5c4-4fe0-9809-fb24c9fd1777 settlement=1 household=1-1 tick=8263 origin=adoption`. These were the only claim and birth audit records. The client received the matching baby UUID and captured `screenshots/civilization-births-001500.png` at sprint **1500**; the chat overlay partly covers the image, so the UUID and age come from the retained client observation and the audit, not a visual ID guess.
- `civilization-seed-qa/scenario.json` has 42 population samples: 5 through sprint 1200, then 6 at every sample through the 96,000 bound. Peak/final **6**, required **7**. `tools/harness/backends/civilization_seed_qa.py:1371–1382` requires a +2 observation before accepting the combined growth-and-baby client milestone; `:1424–1428` raises at the bound. The generic text is initialized at `:1224`; this failure never reaches the checkpoint proof in `tools/harness/backends/village_autonomy_qa.py:926–949`. These line numbers are from the run tree. Neither acceptance rule nor diagnostics were changed in this assignment.
- The final checkpoint **was** usable. `server.log:1656–1662` shows a clean SIGINT stop and a checkpoint at the exact final server tick **144709**, newer than the final client observation **144126**. The root marker tick also decodes to 144709; the retained journal has no files. The pinned offline reader returned `success=true`, `read_only=true`, six live settlement members, and the child's persisted `birth_tick=8263`, `birth_sequence=541523969` (= 8263 × 65536 + 1) and two distinct parents. The original and inspected copy's `state.redb` hashes both were `c7af8ceb82d31f763a780c9b61056dbb6a14aad1e38811bcd68b98e6e47e077a`.

## What was missing for a second birth

**Housing arrived late, not never.** Through sprint 87,000 the finished certified houses showed six bed heads for six residents. The House project appeared at sprint 72,000, was at 12/261 through sprint 84,000 and at 142/261 in the 87,000 snapshot; the audit certifies House `4294967313` at tick **126984** (`server.log:1487`). The snapshots collect their project, building and clock reads at different times; sprint 90,000 is the first capture of the completed house and seventh bed. The bed head is `[98,64,-292]`, the foot `[98,64,-293]`, and solid birch planks roof the head at `[98,67,-292]`. The saved home memories claim the six older heads, not this one. The bed is 83.13 blocks from the settlement anchor, within radius 136. The pinned `world probe` confirmed both halves and the roof in the checkpoint. It is a physical candidate, not a proved route: `allocator.rs:1233–1253` checks roof, scope, claim and both halves; `:1835–1853,1881–1894` considers and routes distant certified beds. The run lacks per-attempt route results; do not infer reachability from a house certificate or from the observer's teleport.

**The late town could not feed two parents.** At sprint 87,000 the bank still had four bread; at sprints 90,000, 93,000 and 96,000 it had none and no carrots, potatoes or beetroot. The stopped-world probe independently confirmed the single certified Storage chest `[132,78,-217]` had no breeding food. The six live members all had `Age=0` and `FoodLevel=0`:

| Resident UUID prefix | Role at shutdown | Bread | Personal food points | Saved job site |
|---|---|---:|---:|---|
| `56670894` (first child, adult) | Builder | 3 | 12 | none |
| `ae78032a` | Lumberjack | 1 | 4 | `[227,76,-206]` |
| `12939df5` (first-birth parent) | Builder | 0 | 0 | `[83,69,-319]` |
| `63c408b1` (first-birth parent) | Lumberjack | 0 | 0 | `[97,67,-155]` |
| `24360612` | Nitwit | 0 | 0 | none |
| `49efa776` | Nitwit | 0 | 0 | none |

`crates/mc-core/src/villager/brain.rs:221–226` values bread at four points; `villager/brain/social.rs:12–18,36–60` requires at least 12 on **each** adult, and `:893–910` checks the neighbor's willingness before the courtship bed search at `:940`. Even ignoring all other predicates, 16 points cannot make two willing parents. Storage is not part of a resident's willingness balance; `villager/brain.rs:1005–1049,1295–1302` admits a new ration trip only after finding a reachable spare bed, and `social.rs:118–167,245–257` transfers only unreserved physical stock. The saved state does not attribute the four loaves that left Storage between samples.

**Staffing, not a dead clock or absent crops.** The certified Farmer workshop `4294967304` had a real composter at `[142,75,-191]` and 27 of 27 mature wheat/carrot crop blocks in each of the three late samples. None of the six persisted residents was a Farmer or held that job-site memory; no Farmer appears in the sampled client villager roles either (the client census has limited range). `crates/mc-core/src/villager/harvest.rs:286–318` requires an awake working Farmer with its certified job; standing mature crops do not become rations without one. Meanwhile the town completed the house, smelted iron, and showed actual work and sleep. At sprint 90,000 (client clock 132397) the grown child was awake and meeting, only **4.33** blocks from awake Elena (`12939df5`) and **7.22** from awake Maria (`ae78032a`), also meeting. This rules out a universal lack of opportunities to be nearby or awake, not missing food or a transient rejection on a specific courtship tick. There is no profession, job-site or `Meet` requirement in the courtship willingness predicate itself.

The observed sequence is late housing followed by **no sustained supply for a second fed adult** despite a mature farm. The run contains no `settlement_courtship_summary` or `settlement_planner_verdict` logs, no earlier saved inventories and no retained WAL frames. It cannot tell whether a brief earlier interval had two fed adults, whether a ration/bed route failed, or why the farm did not get staffed. The terminal food shortfall is independently sufficient; the exact refusal on every intervening cadence is not recoverable. The pinned source includes `eb3df7541` (asymmetric initiation). No evidence here contradicts that fix's supplied-ration/spare-bed regression.

## Checks and evidence locations

All commands were run in `wt/CivBirthProof` from base `71f3a9a1bdec0793e1a04c8abe02ffbe4e3387b7` through Main's `mem-run.sh -m 12G` for the checks below. Logs and the seed-24/revision-33 snapshot spec are in the workspace-level `receipts/CivBirthProof/`; raw offline reports remain under `wt/CivBirthProof/.analysis/civ-birth-proof/`.

| Check | Result | Receipt |
|---|---|---|
| Pinned `47ecf9a2feff` `player-scale-bots --native-snapshot` on a byte-matched copy | exit 0, read-only tick 144709 | `offline-snapshot.log`, `native.json` |
| Pinned `328023e2e7e2` `krasnokamen world probe` on the same copy (both bed halves, roof, chest, composter) | exit 0, `PASS`, `read_only=true`, `source_unchanged=true`, tick 144709 | `offline-world-probe.log`, `world-probe.json` |
| `python3 -m unittest tools.harness.test_civilization_seed_qa tools.harness.test_village_autonomy_qa tools.harness.test_split_civilization` | exit 0, 84 tests passed | `backend-tests.log` |
| `python3 -m tools.harness run fmt` | exit 0 | `.analysis/validation/20261129T124225-fmt-5_x62i5o/result.json` |
| `python3 tools/doclinks.py` on the receipt tree | exit 0, 0 broken links | `doclinks.log` |

No gate rerun, product or harness change, new red/green control, or ledger change under the corrected diagnostic scope. The ledger reports 172 open rows; `CIV-GATE-BIRTHS-MILESTONE-NEEDS-NET-GROWTH` remains open with Main.
