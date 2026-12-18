# Vector execution: work, ownership and cost

[Core model](../ARCHITECTURE.md#everything-is-a-vector) · [Runtime clocks](runtime.md#tick-cost-accounting) · [State](state-ownership.md) · [Mutations](mutations.md) · [Recovery](persistence.md)

**DER16-D** is the coverage map for the December 2026 proposals. The V, A, H and P keys below identify decisions and experiments, not tickets or claims of completion. Main's ordered work list owns scheduling, receipts and remaining work. The [tick-budget row](../bugs/rows/SERVER-FRIENDS-ACTIVE-PLAY-TICK-BUDGET.toml) owns the reported gameplay problem. Changing tools or accepting a design does not close it.

## Decision of 16 December 2026

Four standing reviewers considered the Vector Plan (Markdown and interactive analysis), the architecture proposal, Code Health and Plugin SDK against source tree `7c5cc3077b6fdbfa4ce3162560b84731e63fdbdd`. Three approved all four questions as written. The fourth approved A and H and proposed both amendments below. Both were adopted. Operations and settlement input informed the criteria, not the count. Main and DER maintain this map; it does not authorize changes to the live server, a release or a change to any review requirement.

| Track and executor | Approve / amend / reject | Authorized start and decision boundary |
|---|---|---|
| DER16-V · Main | 3 / 1 / 0 | **DER16-a:** require equal completed work and reproducible A/A before choosing an algorithm. V00–02 now. No attribution through drift, noise, lost progress or deferred debt. Deliberate background latency needs a separate decision. |
| DER16-A · Main | 4 / 0 / 0 | Map pickup and demonstrate the first divergence on the existing path. Stop on a different winner, phase, balance, effect or recovery. No global rewrite, second event queue or parallel map of owners. |
| DER16-H · DER | 4 / 0 / 0 | H0–1 together. Stop if warnings disappear on success, alter a failure or claim proof from syntax. Further checks depend on real examples, not a mandate for a new compiler. |
| DER16-P · Main | 3 / 1 / 0 | **DER16-b:** S0–1 must establish the current baseline before behavior or ABI changes. No S4–7 implementation, new refusal or ABI work in this first slice. Reproduction, agreed outcome semantics, loss/repeat/recovery controls and independent review precede enforcement. |

The four starts can proceed independently. V and A share the first-divergence contract; H7 depends on P's native accounting units. For V03–25 the default disposition is **conditional on measured remaining cost**, not scheduled implementation. Existing paths are controls; V26–27 depend on winners. H2–8 and S2–7 below are conditional proposals, not approved changes to policy.

### Reading the evidence

The reference texts are `Krasnokamen-Vector-Plan.md` (§§1–19), `Krasnokamen-Code-Health.md` (§§1–12) and `Krasnokamen-Plugin-SDK.md` (§§1–12), written against `31ca7a96bf`. The HTML is a companion to Vector, not an independent experiment. Architecture came in the accompanying text. Source-level findings below refer to the development cut `e91bd60e46e0`, not a deployed version. Named experiments identify the evidence boundary. “Existing” and “integrated” do not imply an end-to-end gain; “not selected” means wait for a measured reason, not a negative benchmark.

## DER16-V: buy time on the critical path

A per-object tick asks each eligible object to discover what to read, what changed and what to do. A large simulation can instead ask **which inputs changed, which answers they invalidate and which actors can share the remaining reads**. This is a comparison of execution strategies, not a claim that Java has no spatial indexes. An object stored in columns can still scan every other object. A vector instruction cannot recover time spent waiting for terrain or committing a journal.

For example, a stationary mob needs an unchanged support and body volume, no required motion or target reaction, and a known next deadline. Cache a *proof for one skipped operation*, not a general asleep bit. Its dependencies include negative answers (no reachable target), current dimension, geometry and effects. Wake on an earlier due clock, block edit, observer or target change, damage, teleport, equipment/range change, movement inside a cell, unload or failed proof. Preserve special processing, RNG and timer progression. If proof or invalidation costs more than the normal step, use the normal step. This is where cost can follow change rather than population.

### What to measure first

Use **completed active tick wall time** (MSPT), excluding pacing sleep. Keep the
same Survival rules, view and simulation distances, actual mob movement, AI,
physics, persistence and recovery at every stage. Pass each stage before advancing.

| Stage | Workload | Target p95 MSPT |
|---|---|---:|
| 1 | Current workload, 5,000–7,000 entities | ≤35 ms |
| 2 | 20,000 active entities | ≤35 ms |
| 3 | 50,000 active entities | ≤50 ms |
| 4 | 100,000 active entities | ≤50 ms |

Report resident, active, admitted and actually moving populations separately.
A count of spawned or resident entities cannot certify an active rung. Require
sustained 20 TPS, p99 and short windows alongside p95: a good median can hide
pauses, growing debt and late inputs. Keep the original workload and reject
optimizations without a reproducible improvement against the same control.

1. **V00 — matched inputs.** Start from the existing performance fixture. S16 is Survival, view 16, simulation 8, normal rules, actual packs, natural spawning and a repeatable action route. Record the reported 5–7k population and separately construct a test of 5–7k *active* entities; do not relabel residents. STILL holds centers and player input steady without pausing clocks. Pin source plus changes, binary, build options, world and generator identity, content, config, seed, entity IDs, classes, assignments, hardware, CPU limits, worker counts and input order. No production data in the fixture. Use identical independent starts; require an A/A control before attributing differences. A different POI at the eighth/ninth available chunk, an empty settlement or a different number of actions invalidates the comparison. Find the first difference, not just the terminal checksum.
2. **V01 — attribute the excess.** For each dimension and cohort record resident → eligible → admitted → REST/FULL → actual thinks, searches, physics, actions and outcomes. Track candidates before filters, cells, rays, path nodes, sections, dirty rows, bytes and wall by phase; record refusal reasons. Distinguish work offered, accepted, completed and outstanding, oldest age and final drain. Instrument the two largest contributors to slow ticks, including waits, last worker, barriers and cleanup. Keep CPU samples, missing/excluded samples and exclusive wall distinct. `wall_us` includes owner work outside `total_us`; do not add nested spans. Also measure tick completions per monotonic window, pacing, input → commit → journal acknowledgement, durable recovery, delivery and actual client response separately.
3. **V02 — reproduce the leader.** Save a bounded diagnostic input and the independent scalar result for the same ticks. Compare decisions before applying, then run actions in separate worlds. Preserve ID/order, masks, continuation RNG, floats at decision boundaries, clocks, events, state after each tick, client deltas and a step after checkpoint + WAL recovery. Prove the detector by changing one relevant result. Compare forced serial and parallel variants of the same algorithm first. Never apply both answers. Strip diagnostic overhead from performance runs.

For tick *i* model `W′ = W − P × (1 − 1/s) + H`, where P is removable time on the critical path, s a hypothetical speedup and H gather, packing, tails, index maintenance, transfer, synchronization, revalidation, commit and drain overhead not already in P. Recompute quantiles **after** transforming each row. Rank by reduction in `sum(max(W − 50 ms, 0))`, p99 and runs over 50/100 ms, not percentage of total CPU. Even a free 20 ms phase leaves 60 ms of an 80 ms tick. Aggregated stack totals, rolling endpoint percentiles and the proposal's HTML calculator cannot reconstruct a matched per-tick trace. Require one process epoch, complete tick IDs, initial and final skip/drop counters, non-overlapping spans and a complete window.

**Vector §19 — first assignment, partial.** V00: X49Scene reproduced 20,618 S16 and 19,994 STILL trace rows with fixed completion order in independent worlds. The wire S16 control diverged in setup; imposed order is not a repeatable real-time schedule. V01: X52Work separated worker time from joining, and X54Relight attributed a local admission cost to light propagation. X56Sky reduced thread CPU by a median 9.68% in six instrumented pairs on three flat admissions, not on the integrated tick. V02: forced serial and parallel decisions agreed in the measured slice. Swapping two permits changed the trace at tick 394, not committed state. Still missing: two clean complete windows on one pin, actual target-query counts alongside active chunks, periods, admitted, resting and output rows, a deliberately wrong leader result caught at its first field, and the complete client and recovery comparison.

The separate local R4 run exposed [repeated scheduled-fluid images](../bugs/rows/FLUID-QUEUE-WAL-REPEATS-UNCHANGED-DEADLINES.toml). Vector §14 distinguishes this from entity touches and generated chunks. The local candidate journals only changes and pages the checkpoint. That reduces what needs writing, not the arrival rate. At the old cut, 432,429 accepted entries in 333 ticks exceeded even 1,024 completions every tick. Do not extrapolate that profile to Friends.

**K9 — what a mask may skip.** Prove a pure subquery empty, not an accepted event unnecessary. Check a local immutable slice against earlier effects, phase, time and generation just before use. Include fractional changes invisible on the wire, spent cells, empty slots, boundaries and replacement at the same address. No global reverse index or cross-wave pool cache: even zero transfer can consume visits and change later service. Of 157 repeated neighbour deadlines in a controlled chamber, 17 moved water, 14 after changes invisible on the wire. Removing those deadlines would change play. For an equal-work comparison preserve logical charges, reserve, first deferred row, event order and effects. Earlier service at a fixed visit cap is a separate result, not a CPU speedup.

Use V13 to locate the first real rejection and the reads it can spare on a single preparation view. V14 needs a class-specific absence proof, including invalidation before the next decision. Only V15 can enable it, with equal actions and measured benefit. A separate wool-demand experiment saved four evaluations at the start of 32 village ticks but copied 864 stacks without reducing funding or recipe work. Keep the existing funding memo.

### Scaling the same work

The two 16 December 2026 follow-up studies (scaling and speculative execution)
extend V00–02 and [ADR 0017](../decisions/0017-tick-system-graph.md#experiment-overlap-random-tick-preparation-with-entitystep).
They studied public `31ca7a96bf44e2dcb5f2a50c1bbc4b76ae4450f0`.
The source checks here use local R4 `66c3ffd38e5043d520897858580667b5b78432d5`,
not a deployment, a new ballot or a benchmark. Keep one authoritative tick.
The question is how much more **completed gameplay per second** additional
cores buy, including inside one crowded settlement.

The [11 December field record](../bugs/rows/SERVER-FRIENDS-ACTIVE-PLAY-TICK-BUDGET.toml)
has 145 ticks in 20.778 s (6.98 TPS), p95 wall 290.15 ms. Mean block
53.59 ms plus input 31.99 ms already cost 85.58 ms against 50 ms. Removing
entity time alone could not recover that window. Input includes natural
spawning, vibrations, plugin NPCs, effects and contact hazards, not just
packets (`tick/dimension.rs`). The nearby 32/32 snapshot (two players,
2,066 entities, 6,857 **resident** chunks) is not S16. A separate 15 s
profile attributed 80.39% of sampled cycles to the owner thread and 16.78%
self to `farming::sample_chunk`. Neither percentage measures serial wall
time. Rerank the current binary before choosing SIMD, more workers or overlap.

Run these as independent sweeps before a wider scheduling change. Start
from a repeatable active S16 control; vary one axis, use V00–02 and the
[stopping rules](#acceptance-and-stopping). These diagnostics do not
replace the active-population targets or the real-player gate.

| Sweep | Hold fixed and compare |
|---|---|
| 1, 2, 4, 8, 16 **physical** cores on the 9950X | Same release pin, SMT policy, world, actions and completed ticks. Record CPU/CCD topology, affinity, quotas, pool capacity and actual workers. Report unavailable rungs, not logical threads or vCPUs as cores. |
| View/simulation 8/8 → 16/8 → 16/16 → 32/32 | Separate residency from simulation. Add 32/16 to disambiguate the last joint increase. Count generated, resident, simulated and changed sections, light work and sends. |
| 1k, 5k, 10k, 25k active entities | Hold type mix and activity per actor fixed; repeat by cohort. Report actual queries, candidate visits, contacts, accepted actions, CPU per action and population drift. |
| DENSE vs SPREAD | Same actors, inputs and useful outcomes per arm. Record overlap, unique active chunks, local occupancy, interactions and visibility fanout. Distinguish an enlarged footprint from contention in one crowd. |

For each topology plot cores against active tick wall and **exclusive**
phase time, with per-run p50/p95/p99 and confidence from independent repeats.
Show the last worker, owner-only tails, join wait, memory traffic and queue
drain separately; overlapping work is not additive. Also report fixed-work
speedup `T1/Tp`, efficiency `(T1/Tp)/p` and useful throughput (a paced 20 TPS
ceiling hides headroom). For serial fraction `s`, ideal speedup is bounded
by `1/(s+(1−s)/p)` under the fixed-work model. At `s=0.6` the limit is 1.67×,
**not** an estimate of this server. If 8→16 flattens, distinguish serial
dependencies, skew, cache/bandwidth pressure and scheduler contention before
moving another barrier.

[Independent region clocks](https://docs.papermc.io/folia/reference/overview/)
are not required for spatial batching. [Soulshale's four-core measurements](https://github.com/hthoene/soulshale/blob/main/docs/architecture/region-threading.md#measurements)
report spread p50 MSPT of 187→106, 621→278 and 1,013→427 for 250, 500 and
1,000 players during generation, but 151→150 for a separate loaded-host
2,000-player crowd. Its tile mode leaves entities serial and changes RNG and
ordering. Borrow the scheduling question, not those semantics or a ranking.

Compare fixed batches with bounded prior-cost estimates: start heavy tiles
first, pack cheap neighbours, subdivide a dense tile by independent row
ranges. Keep deterministic logical indices and gather in **original** order.
Use dense capability lists and hot columns before packing SoA/AoSoA or SIMD.
Prove why a row needs work (deadline, changed input, target, neighbour,
mandatory step); charge invalidation of negative answers and earlier wakes.
Do not drop random draws or timer progress. Treat disjoint component writes,
conflicting claims and global effects separately: only the first can move
off the ordered path with typed proof of independence. Global swaps between
dimensions (`dimensions_tick::run_tick`), transfers, actor sequence numbers,
stable intent adjudication (`merge_ordered`) and the journal seal remain
ordered until their exact dependencies are demonstrated.

### Choose one experiment, then rerank

Paths are relative to `crates/mc-core/src` unless stated. “Existing” describes the reviewed integration source, **not** the installed binary. The proposals started at `31ca7a96bf`; recheck the measured candidate. Priority follows the measured critical path, not the numeric order. Reuse an existing optimization and its controls rather than adding a competing path.

| ID | Owner and decision | Discriminating check | Disposition |
|---|---|---|---|
| V03 | Tune one real crossover, not a global worker setting. `farming::sample`, `tick/entity_phase`, `tick/system_graph` and `contact_hazards` take different inputs. | Compare below/at/above 256 chunks, 4096 periods/admitted/ordered rows, 512 step rows, 8192 contact rows respectively. Compare 1/2/4 workers, warm and paced, then larger pools. A 2048-row preparation chunk is not a worker count. | Stop scheduler change. X54Dispatch found no repeatable long join; the 10 ms gap was not 10 ms of owner CPU. Other thresholds unmeasured. |
| V04 | Existing `farming::sample_chunk` shares tick/chunk/section hash prefixes. Check emitted release code before further changes. | Compare hit order, XYZ, state and next roll against `farming_cache_tests` including negative coordinates, dirty sections and reload. | Existing prefix (X34Farm); emitted release instructions and isolated cost still unverified. |
| V05 | Only after V04: interleave independent samples, not dependent draws. Compare three scalar streams with four lanes and a masked tail. | Speeds 0/1/3/4/7/8/9/40/700, repeated address and section boundaries. Include packing and rejected hits. | Not selected. No residual sample cost established after V04. |
| V06 | Recheck the current irrigation rules first. For overlapping windows consider registry classification then row masks; for grass reuse an already valid read. | Measure hits before caching; test waterlogged states, light, weather, new edits, missing cells and boundaries. Never restore old free irrigation. | Rescope. R4 charges finite stock; a state ID alone cannot pay for irrigation. Grass and overlapping clean reads remain candidates. |
| V07 | Existing `farming::run` → `tick::blocks::finish_writes` compacts publication only. Historical PERF001 control, not a second rewrite. | `[X,X,A] + [A,B,A] → [X,X,B,A]`; earlier unrelated duplicates survive. World changes, loot, schedules and light see intermediate writes. Do not deduplicate order-sensitive fluid/redstone events. | Reuse existing compaction. Two PERF001 witnesses in `tick/build.rs` are not evidence against this path. |
| V08 | Existing hostile pack walk uses a 64×64 overlay mask; aliases send a column to the exact walk. Distinguish the separate `height` caller. | Measure exact walks and false positives. Compare removal/addition at the top, different XZ, unloaded edits, all-air columns, negative coordinates, Nether and next RNG. | Reuse existing mask. X34Height is a separate height path; no claim about S16 fallback frequency. |
| V09 | `natural_spawn::spawn_height` already hoists habitat selection and reuses head as feet. Try vertical masks only for remaining reservoir cost. | Preserve every valid Y in order, each `below(seen)`, first unavailable cell, word carries, water/land bounds and continuation. | Partial: habitat and read reuse exist. No evidence yet for the cost of building vertical masks. |
| V10 | `natural_spawn::age_pass` and entity admission: compare dense range, byte mask and ordered sparse slots. | Match active clocks, never-age/delay sentinels, removals, type changes and re-admission after tail moves. | Not selected. Shared age/despawn does not prove a win from switching representations. |
| V11 | `natural_spawn::census_rows` already appends directly in serial. Measure parallel job output and merge before flattening it. | Preserve slot order per cell, collision widths, nonresident bodies, caps/charges, overlapping players and actual births. | Partial: reuse direct serial insertion. Parallel flattening and its maintenance cost unproved. |
| V12 | `contact_hazards`: reuse section palette negatives for the same predicate and revision only. | Include invalidation and miss costs. Quiet contact can still clear stale burn or change a timer; verify cauldrons, overlapping contacts and tail compaction. | Local comparison only. X34Hazard matched work and intents in 12 pairs, not a server gain. |
| V13 | `tick/entity_phase/rest::early_entity_rest`: count rejection reasons before moving a cheap motion flag test. | Same facing, effects, think windows and movement outcomes, including battle and livestock. | Diagnostic selected. FULL counts do not identify which predicate rejected rest. |
| V14 | Diagnostic only after V13. For one eligible class compare a conservative local absence proof with `targets_empty` and the full decision. | Include non-player and retained targets, range changes, visibility, wake within one chunk and required special work. A Survival observer alone does not prove every mob thinks. | Blocked on V13. Need outside/inside-range controls at constant activity, including movement within a chunk. |
| V15 | Enable only the V14 class with complete dependency coverage and measured benefit. | Verify transitions through sleep, wake, reload and the next action; count unchanged useful work, not reduced AI frequency. | Blocked on V14. Keep post-motion special processing and all active clocks. |
| V16 | `piglin::gold_target`: after eligibility compare `EntityStore::slots()` with existing ordered `item_slots()`. Consider food cohorts separately. | Sweep eligible G, slots E and items I independently. Check delays, life, stack, type changes, slot swaps and equal-distance winner. `armadillo::avoidance_target` is already local; count occupants and rays. | Integrated for gold only (DER16H6). Food classification and avoidance have different eligibility and visibility tests. |
| V17 | `PrepSummary` and `mc-target-grid`: count actual queries, not just potential consumers. Test small direct scans against existing grids. | Compare 0/1/2/4 players and both sides of grid thresholds. No eager work for rows preempted by another decision. | Partial. X38Vector reduced rays in a local scene, not a count of actual S16 requests after preemption. |
| V18 | Only after V17: four independent queries against one target. Compare with existing batched paths. | Preserve `f64` operation order, square root, inclusive limit, original table-index ties and class precedence. Distinguish unsupported from computed absence. | Not selected. Existing eight-lane work is not the proposed four-query comparison against scalar packing. |
| V19 | `mc-physics` and the existing per-job reader: a conservative empty-section proof for one geometry query. | Cover swept volume, broad bodies, support, steps, missing data, fluids and overlay. Any uncertainty requires the original resolver. | Not selected. No measured leader in swept geometry; contact negatives cannot prove empty motion volume. |
| V20 | Dry motion arithmetic only if expensive after V19; share scratch per job. | Bitwise zero/near-zero, impulses and velocity; verify landing, damage, air, turns and effects in original row order. | Not selected. No demonstrated dry arithmetic bottleneck after gather and ordered scatter. |
| V21 | Trace one false `row_mut` or ordered writeback through `journal_touched`. | Stationary is not unchanged. Compare dirty pages, WAL bytes, removal and partial-stack postimages on recovery. | Open. X22Wal covers entity post-images, not the proposed false-touch comparison. The current journal blocker is a different queue. |
| V22 | `tick/residency::desired_chunks`: distinguish cached activation from demand. Reuse only invariant center/radius contributions. | STILL vs moving centers; include copy cost, tickets, priorities, held rings, inhabited time, dimension change and request order. | Not selected. The existing center cache does not establish demand-order equivalence after movement. |
| V23 | Separate POI section reads from `villager/brain/poi_cache::refresh_entities`. Try direct section reads before packed extraction. | Compare YZX order, palette padding, overlay, invalidations, expiry and actual assignments. Do not charge threat/item refresh to POI scanning. | Not selected. X39Poi shows order sensitivity, not a cost measurement of section reads. |
| V24 | Existing `villager/brain::nearest_threat` rejects worse rays using the best **visible** target. Reuse one connectivity computation per valid settlement survey. | Occluded nearest, equal scores across chunks, original sensor index. For routes observe the loaded return trip, not admission, a waypoint or an empty route. | Reuse existing visible-winner pruning. X34Brain and X38Lumber address navigation separately; neither measures this ray filter. |
| V25 | `world` snapshots: reuse sorted order while membership is unchanged. Keep older snapshots immutable. | Measure full copying, page rebuilds, bytes, subscriptions, camera moves, receiver backlog and first usable client view. | Not selected. No evidence that rebuilding sorted membership dominates copying or delayed readers. |
| V26 | Compare surviving kernels on portable release builds and supported ISA/core counts. Inspect executed code, gathers, spills, frequency, tails and memory. | Include 0/1/W−1/W/W+1/2W−1/63/64/65 lanes. GPU only for independent resident data with transfer, cancellation and deadline in the measurement. PGO is a separate experiment. | Pending a full-path winner. No portable vs tuned ISA result. |
| V27 | Freeze one integrated source, pack and binary. Rerun matched scenes, persistence and client outcomes. | Use the existing [comparison and capacity gates](../DEFINITION_OF_DONE.md#finite-announcement-acceptance). Unsupported mechanics are not wins. No new tournament or public performance claim from this plan. | Blocked. No integrated equivalent A/B, long recovery and real-client series. |

### Acceptance and stopping

Use environmental controls VIEW (view only), SIM (simulation only), WALK vs NEW terrain, REST vs SEEK, DENSE vs SPREAD, cold load, FARM/POI and a burst through full drain. These isolate cost, not easier substitutes for S16. Keep [canonical profiles](../performance/PROFILES.md) separate: `native-100` uses Creative observers, 6/6, penned mobs and disabled natural spawning. Free roaming at 100 players and 100,000 mobs is a different test.

For additional local experiments, start with 30 s warm-up after stabilization and ≥120 s measured, equal tick ranges for deterministic work and equal wall windows for throughput. Use [quiet performance windows](../development/performance-windows-and-profiling.md), A/A then interleaved ABBA/BAAB; use at least three matched pairs, five for marginal decisions. Report repeats, not individual correlated ticks, as independent samples. Keep p50/95/99/max, longest overdue run, CPU per completed tick, peak/retained RSS, I/O, ACKs, lost samples, queue age and useful work by cohort. Define the target and tolerated control variation **before** seeing a result.

Reject semantic differences, work loss, unbounded backlog or memory, client regression and kernel-only wins. If the change is within A/A noise, report inconclusive. After two misses recompute the possible contribution on the new base; stop when it cannot matter. For intentional background reaction spreading, decide the deadline and urgent wake conditions separately: 3–5 ticks at 10 TPS is 300–500 ms. This is not an equivalent optimization and does not cover player input, physical contact, combat, inventory or network effects.

**Vector §§15–19.** Record the hypothesis, initial world and input hashes, pin, host and pool, actual flags, rollback rule, and raw per-run results before deciding. Compare the same tick series at half, quarter and zero removable phase cost; report the remaining gap to 50 and 35 ms. Compare algorithm, packed scalar, explicit SIMD, ISA and grain separately. Keep portable builds by default. The proposed screen for high-maintenance changes is p95 improvement above A/A noise and at least max(1 ms, 3%), or ≥5% less CPU/tick at equal latency. Declare tail-specific exceptions before measuring. Investigate p99 or CPU growth over 5%, RSS over 10% and any growing queue. These are study thresholds, not new release rules. Repeat finalists across routes, sessions and save periods. Report capacity only between tested pass/fail endpoints, including non-monotone results. A2, A2b, remote A2c and A3 retain their own conditions.

## DER16-A: find the writer before moving code

Keep a modular monolith. The following are **responsibilities**, not a new directory tree. Start with the [existing crate graph](../generated/crate-graph.md) and [cut policy](../decisions/0021-build-time-and-crate-split.md). A move must remove a dependency, shorten a real investigation or improve measured build cost. Never create a crate per noun.

| Boundary | Allowed direction and responsibility |
|---|---|
| Values and contracts | IDs, geometry, typed commands, results, registry facts. No tick, transport or database dependencies. Keep entity identity distinct from a dense slot, block state from an item and a revision from a clock. |
| Engine | Own storage, membership indexes, spatial reads, lighting, navigation and physics. Use value contracts below gameplay; update indexes and dirty marks in the same mutation path. |
| Gameplay | Group one mechanic's state, query, rules, effects and tests together. For example, barter, anger and transformation share piglin rules, not a global utility module. Borrow a phase-specific view, return bounded decisions. No mutable world replica. |
| Simulation | Orders phases, validates current ownership, applies and journals effects, publishes snapshots. Keep existing intra-tick visibility. `tick/system_graph` describes EntityStep; types and borrows enforce it. [ADR 0017](../decisions/0017-tick-system-graph.md) remains proposed. |
| Infrastructure and application | Storage, protocol, networking, generator and plugin host implement contracts. The application composes them; adapters never award an item or authorize gameplay. Move pure values first when a current dependency points back. |
| Tests and tools | Keep focused tests beside the mechanism and cross-owner checks at the consumer. Derive navigation from source; hand-author only semantic invariants and evidence requirements. |

### Pickup as the first investigation

1. **Query, after motion.** `tick/entity_phase/step.rs::collect_pickup_intents_from` sees borrowed bodies, positions, eligibility and the ordered item set. Existing `pickup_tiles` uses eight lanes, a live mask and conservative bounds for larger inputs. Keep the small direct path, strict box edges, original first-fit order and separate claimant intents. No reservation in the worker.
2. **Conflict and authority.** `tick/merge.rs::can_pickup_item` asks the current inventory. Merge checks the footprint and one staged claimant per item. Two players can see the same last stack. Preserve the actual winner and whole refusal of the losing claim, including the case when capacity subsequently changes. Do not let a later worker award a second remainder.
3. **Apply once.** Recheck the collector after damage. `add_tracking` determines what moved. Zero capacity leaves the item, partial transfer updates the remaining stack and appearance, full transfer queues removal by stable ID. Publish only the actual slot, statistic, plugin, vibration and pickup effects allowed for that outcome. Resolve identities again across slot movement. Preserve ground + inventory totals after recovery. No second inventory writer.
4. **First failing observation.** Start with `tick/entity_phase/vector_edge_tests.rs` (order, strict edges, disappearance and tail), `tick/statistics_tests.rs` (menu slots), `tick_tests.rs::partial_pickup_journals_the_ground_remainder` and `journal_item_motion_tests.rs::partial_pickup_and_motion_replay_preserve_inventory_plus_exact_ground_remainder`. Compare candidates → intents → adjudication → state → publication → replay. A correct inventory with a stale open menu is not a query failure. Localize related code under its owner only if the call points and ordering survive the move.

Distinguish ordinary denial, stale identity or revision, partial success, bad input, bad configuration, I/O failure and a broken invariant. A typed result says which effects happened. Do not retry a transaction with an unknown result as a new transaction. Keep config and I/O errors actionable (operation, target, cause), not gameplay defaults.

Run two independent worlds with the same two claimants and stable slot order. Cover full, partial and zero acceptance and a capacity change before commit. Compare winner ID, stack components, inventory plus ground balance, appearance, events, statistics, removal and checkpoint + WAL recovery. A diagnostic must locate the first altered value, not just a different digest.

### Hopper suction is a control, not a new full-scan fix

At the R4 cut `redstone/containers.rs::suction_items` uses ordered item
slots or nearby chunk memberships bounded by body width. It filters live
unconsumed overlaps, sorts by item section order and slot, then deduplicates.
The dense `slots()` arm is a test oracle. The old estimate of 500 × 7,000
slot visits is not a measurement of this path. Before another PERF002 change,
count hoppers that actually reach suction, candidates per source, duplicates,
sort cost and transfers, including a dense single chunk. Compare with
`hopper_radius_tests` for negative seams, strict tangency, partial named
stacks and the winner after compaction. Keep the same-tick movement wake and
the [player/composter/hopper regression](../bugs/rows/COMPOSTER-SAME-TICK-HOPPER-FILL-LOST.toml)
as controls for any change to phase visibility.

### Navigation and replay

Extend `xtask architecture --check`, the [contract index](../generated/contract-index.md), [scenario index](../generated/scenario-index.md) and [validation plan](../AGENT_TOOLING.md#validation-plan-plan) rather than add a second registry. Derive symbol, owning module, reads/writes supported by types, incoming paths, direct tests and scenario from the same sources. Record unknown edges. `locate`, `impact`, `test-affected`, `trace-system` and `graph` are proposed views, not commands to depend on. Keep the root instructions short and link one local contract instead of copying it.

For a bounded replay record the consistent checkpoint, clock and dimension state, content/pack versions, ordered external inputs, generation and other nondeterministic completions, RNG state and actor identity. Reproduce the same input twice; fail closed on missing records or a different starting hash. Compare by tick, dimension, phase, application ordinal, stable key and field. Report expected, actual and the immediately preceding input with RNG, FIFO order and remaining budget. Hash to narrow the first difference, then compare actual fields; do not sort away observable order. Use the POI rank 8/9 change as a negative control, not proof of the historical cause. A WAL reopen proves recovery, a client replay proves a client path; neither proves deterministic simulation. Keep capture opt-in, bounded in bytes/time and out of clean timing runs.

Measure navigation on ordinary bug reports: elapsed time to the owner, production files opened and edited, warm focused test latency, changed dependency edges, cycle size, rebuild cost and ability to replay the first failure. Try <30 s to owner, 2–5 files to understand, 1–3 to edit and <10 s for the warm check as **study targets**, not quotas. Keep the cycle and hot-file ratchets; reject new unjustified cycles, generic helpers, direct tick I/O, duplicate writers and hidden registration. A narrow view that cannot reach a global scan is stronger than a warning about that scan.

**Evidence boundary.** X47Pickup and X52Path connect one contest to the generated indices, CI and a bounded trace reader with incomplete-input and checksum refusals. They do not replay every system, time navigation by other contributors or establish the proposed rebuild targets.

## DER16-H: diagnose cost without guessing types

Start at [code-health](../AGENT_TOOLING.md#code-health-ratchets), not a new CI service. For each observation name the source and phase, consumer, repetition, binding, assumptions, confidence, alternative and test. Separate work from critical path, visits from results, cumulative bytes from peak bytes, setup from reuse, and immediate cost from obligations lasting many ticks. An iterator is charged on consumption. `find` may stop early; `min_by` consumes the input. A grid walk costs the sum of local occupancies, not a constant just because its radius is bounded.

| Key | Deliverable and exit condition | Disposition |
|---|---|---|
| H0 | One stable diagnostic feeds terminal and JSON. Warnings reach the successful harness. Keep prior failures red and missing analysis distinct from zero matches. Test clean, warning, failure, mixed, incomplete and repeatability. | In tree. One report with completeness, separate exit codes and the first five groups on success. |
| H1 | PERF001 on a directly repeated retain and growth of the same vector. Explain when the bound applies; distinguish a different binding, bounded buffer, alias and nested declaration. No automatic rewrite, baseline or hard error. | In tree for adjacent retain + push only. Not a general remove/insert or alias analysis. |
| H2 | PERF002: model a consumed source and its caller, including helpers and known callback multiplicity. Start with actual eligible gold searches, not the entire population. Show the path to the first full scan. | Partial. Same-file direct loop → helper → consumed iterator. No callback or cross-file inference. |
| H3 | PERF003–004: distinguish typed membership and pair counts. Propagate changed helper summaries back to callers, including cross-crate uses. Bound analysis; unknown edges remain visible. Compare merge-base and candidate with the same analyzer, feature set and policy. | Experiments only. Slice comparisons 28/120/496 at 8/16/32 inputs; DER16Pairs separates tile lanes, pairs and fits. DER16H3Dep traced two unchanged `mc-inventory` call sites to the changed `mc-data` shapeless matcher. On overlapping inputs the winner changed, dispatches fell from two to one and ingredient checks stayed at four. A one-recipe cap lost a credit at rank eight. Eight ambiguous edges stayed unknown. No general resolver or PERF003/004 policy. |
| H4 | If syntax misses a demonstrated case, compare a typed HIR lint with existing tools on that one rule. Resolve receiver adjustments, actual impl, UFCS and macro call site. Prove slice/set/custom `contains` distinctions. Record toolchain, target, lock, cfg, analysis coverage, warm/cold build time, CPU and memory. A separate pinned toolchain, Dylint or daemon requires its own decision. | Isolated control only. Clippy identified slice, set and custom methods in 9 direct, UFCS and macro cases. Dev MIR took 114.59 s including build vs 1.63–1.64 s warm syntax scans, not matched overhead. Keep syn; no MIR text parser, new daemon or mandatory nightly. |
| H5 | Count visits, comparisons, copies, effects, invalidations and queue work at the source. One old algorithm must exceed a constructive bound on the same inputs while the new one produces the same ordered output. Then measure the real server cleanly. Can precede H4. | Partial. DER16H5: 152/156/164 visits → 36 for the same three payments; dense 432 → 408. Missing the full population sweep and clean server comparison. |
| H6 | Replace one broad access with an ordered candidate view under its existing owner. Migrate all callers, prove the old route unavailable, account for index rebuilds and retain a negative control. Only a proved invariant can become a reviewed ratchet. | Partial. `gold_target` now calls `item_slots()`; the broader store is still reachable. No enforced view boundary. |
| H7 | PERF014–016 consume the operation owner's limits and units from DER16-P. Verify a new operation exposes visit, result, fanout, byte and continuing-work bounds where applicable. Check by actual operation, not a second table of numbers. | PERF014 warns on a filtered iterator consumed by a page and a continuation probe. No general bound inference. Fanout and continuing work are separate. No CI proof of coverage of a newly added operation. |
| H8 | PERF005–013 need a real example and a similar legitimate control each. Use bounded MIR dataflow only for an unresolved question such as whether every path passes a dominating limit that later writes cannot invalidate. | Conditional. None of 005–013 is a shipped advisory on this cut; no general MIR pass. |

For PERF001, W successful appends retaining all previous entries of an initial B cause `B×W + W×(W−1)/2` visits. With B=0 and W=64,128,256 that is 2016,8128,32640. Repeated overwrites of one address behave differently. A small `Vec::with_capacity` is not a limit. Stable final compaction is valid only when intermediate **list** contents have no reader; do not defer the underlying world writes. See V07.

| Candidate | Conditional cost to report | First alternative to verify |
|---|---|---|
| PERF002 | G eligible actors × E slots, not E² by default | G × I ordered item candidates; measure maintenance and equal-distance ties |
| PERF003 | `contains`, `position`, `any` on repeated linear sources | Bounded slice, existing membership index or small fixed mask; distinguish range, hash and custom methods |
| PERF004 | Cross-product of actors and items vs actual pairs examined | Reuse the existing pickup tiles; sweep actors and items independently and together, including one dense cell |
| PERF005 | Rebuilding an index inside every consumer | Build once per unchanged input; include frequency and invalidation |
| PERF006 | Full sort for a best entry or top k | First-minimum or bounded selection with the original tie rule |
| PERF007 | Repeated deep copies, encoding and decoding | Borrow, project or share immutable pages; distinguish an `Arc` clone from payload bytes |
| PERF008 | Temporary storage per element | Reuse bounded task scratch; measure allocations and retained peak |
| PERF009 | Repeated block or palette addressing | Local reader keyed by dimension, revision and pending edits |
| PERF010 | Re-parsing names in a hot loop | Resolve IDs with the matching registry generation |
| PERF011 | A mutable borrow marks unchanged data dirty | Read first, then owner mutation only on a real change; verify replay |
| PERF012 | Blocking calls reachable from the tick | Bound handoff and completion; measure backpressure, not just submission |
| PERF013 | Tiny jobs, fanout, barriers and sequential merge | Compare direct execution and one tuned grain on the same input |
| PERF014 | Page capped at L outputs but V visits before and after the limit | Bound the scan and continuation work; never move `take` before `filter` if that changes the answer |
| PERF015 | Commands × subscribers × payload bytes | Measure actual recipients and reserve the required output lifecycle |
| PERF016 | An admitted NPC, timer or zone creates recurring work | Charge ongoing occupancy and maintenance until retirement or transfer |

Keep diagnostics deterministic across file order and machines. For later baselines use rule + crate + qualified symbol + source + repetition context + normalized expression, preserving multiplicity. Moving a helper or adding a hot consumer can change cost without moving a line. Compare coverage before suppressing unchanged debt. An exception must identify one site, profile, reason, proof, owner and expiry against a recorded date. Review policy changes independently. A syntax guess is not a forbidden operation. To block, require resolved reachability and a checked limit, positive and negative examples, no known false blocks and explicit approval. A lost mandatory root or broken analyzer is not a pass.

**Code Health §§2–4, 6–10.** See [code-health](../AGENT_TOOLING.md#code-health-ratchets) for syntax comparisons, explanations and the optional uses graph. Impact, editor and scheduled typed views remain outside that command. A bounded call graph still needs distinct verified, candidate and unknown edges, recursive component limits, reverse invalidation through re-exports and a stable cross-build identity. Keep the shortest known chain separate from the largest proved multiplier. Count work before filtering, report storage and outstanding obligations separately, never turn an unresolved edge into zero.

Before new policy: exercise the expensive, improved and similar legitimate form plus a real consumer. Vary each axis independently: W=64/128/256 with fixed and growing B; G=16/32/64, E=1,500/3,000/6,000 and I=40 vs near E; claimants and items; players, zones and overlaps; nonmatches at a fixed page size; fanout and bytes. Include shadowing, lazy consumers, aliases, macros, feature and test boundaries. Compare 5k/6k/7k active worlds separately. Label the first 30–50 independent findings when available, track missed controls, unknown edges, build time and peak memory. No automatic baseline, exclusions, required new CI status or mechanical fixes. A future baseline must compare the same analyzer on a trusted base and candidate; date, proof and scope must still match each exception.

## DER16-P: keep extensions useful under load

Use the current [Wasm host and SDK](../plugins/SDK.md) and [ADR 0024](../decisions/0024-engine-and-gameplay-packages.md). Prefer declarations, subscriptions and occasional bounded intents over one guest call per cell or entity. Core executes hot rules and remains the single writer. A service needs a working consumer in the same change. Do not expose settlement route caches or a second inventory path.

### One operation, four budgets

The native operation owner supplies units, validated maxima, actual charges, rights, phase, ordering, failure, replay semantics and a test. Project that information into H7 and SDK documentation. Do not hand-maintain the same numbers in Rust, a policy file and guest bindings. Limits are per call, per interval, until a promised outcome is released, and over the object's lifetime. Enforce both a global capacity and each owner's share. A caller cannot price its own request.

| Account | Charge and observe | When released |
|---|---|---|
| Guest | Wasm fuel, Store memory, input/output, logs, invocation and import count | Invocation ends; Store allocations remain charged while retained |
| Native | Decode and validation, rejected requests, scans, visited nodes, writes, worker time and outstanding plans | Work actually stops, including cancellation and cleanup |
| Delivery | Subscribers, copies, bytes, queue slots, required receipts and outstanding acknowledgements | Handoff to a separately charged pool or a terminal outcome under the contract |
| Persistent | Live NPCs, zones, timers, tickets and per-tick maintenance | Confirmed retirement or charged transfer, including unload and restart accounting |

For a proposed reservation, check each resource with checked arithmetic: `used + promised + request_upper_bound ≤ capacity − protected_reserve`. Only the designated completion class may spend the reserve, within physical capacity. Validate bounds before large allocations; account for ABI decoding already paid. Stage a bounded batch, validate generation, rights and capacities together, reserve **before** publishing, then validate the current revision before committing. If membership can change, freeze it at the specified boundary or reserve a safe maximum and reconcile before effects. Atomic batch admission does not make independent commands one atomic transaction.

On refusal before publication, release the temporary reservation. After transfer one stage owns it; exchange promised for used, do not charge twice. Trace the ticket across WAL, acknowledgement, publication, disconnect, cancellation, reload and restart. A stale generation cannot consume another's reservation. Preserve existing failure behavior until a versioned decision specifies refusals and terminal outcomes. Append acknowledgement is not an fsync guarantee, delivery, guest consumption or a license to repeat an uncertain payment. Use existing durable identities and version checks where present. Separate required output from explicitly lossy observations.

### Steps and controls

For S0, always include a plugin-free control and measure independent B's progress during A's load. A baseline without the current rights/admission path, measured actual delivery or the neighbor control cannot justify S2 or an ABI comparison.

1. **S0 — measure the existing 0.9.0 surface.** Trace a real `BroadcastChatMessage` through the host, command admission, `plugin::pump`, execution across dimensions, `queue_change`, `plugin/events::seal_events`, `acknowledge_events`, player output and receipt. Separate host imports, guest time, waiting, seal and ACK. Count copies, subscriber changes, accepted and actually delivered messages. `plugins_us` alone cannot price this. Use 0, 1, limit−1, limit and limit+1 recipients or equivalent admitted work, mixed commands, two dimensions, prior backlog, a slow outlet and changing membership. If admission refuses first, report that boundary. Arithmetic fanout alone is not a reproduced failure. Start from `plugin_backlog_tests.rs` and the existing ACK-gated tests in `plugin_tests.rs`. **Status:** Partial (§12A). Actual fanout and a halt reproduced, not an overhead or fairness baseline.
2. **S1 — make the result useful to authors.** Build a diagnostic entry around `mc-plugin-host::check_deployment`, not another loader. Show discovery, exact version, conflicts, declared surface, limits, real configure/init result, skipped packages and session-dependent commands that cannot be verified offline. Test a working [first plugin](../plugins/QUICKSTART.md), incompatible component and rejected startup before touching a world. A static check is not a delivery test. **Status:** Implemented (§12B). `krasnokamen --config PATH plugin check` uses the existing loader. 29 CLI cases, including 21 expected refusals, plus a real first-plugin response and a neighbor failing only at callback.
3. **S2 — optimize one measured source** without an ABI change. Compare the exact ordered trace and one factor per pair. Keep the [existing migration gate](../decisions/0024-engine-and-gameplay-packages.md#34-ab-rule-for-every-move), including its B (base) and A (candidate) convention, plugin-free overhead checks, loss veto and inconclusive outcome. **Status:** Rejected candidate. Moving a drained vector retained 4 MiB for a subsequent 1 KiB charge (X50Drain). No accepted replacement.
4. **S3 — shadow accounting only.** Measure a plugin-free baseline, empty deployment, loaded unsubscribed component, idle subscriber, real no-op events and increasing legal work. Calibrate from peak measured headroom including other server responsibilities. If no headroom exists, report that. No new refusals, wall-clock-dependent gameplay decisions or guessed quota constants. **Status:** Partial. Shadow fanout counts do not calibrate all four pools.
5. **S4 — required output.** Before enforcement agree the versioned response and recovery contract. Prove one reservation end to end, then cover every mandatory producer. Test a final-command refusal, integer overflow, full queue, delayed ACK, failure, interrupted publication, reload, disconnect, duplicate completion and reopen. No leaked capacity, duplicated debit or lost obligation. **Status:** Design only for a subsequent version. No current enforcement.
6. **S5 — expensive and persistent work.** `StorageScan` filters before `take` and probes the next match. Measure visits through nonmatches and tombstones. An equivalent ordered live index must survive updates and recovery. A new visit-limited page needs a versioned cursor after the last **examined** key, progress on empty pages and no skips or duplicates for a fixed snapshot. Bound route expansion, frontier bytes, revision lifetime and completions. If atomic publication cannot fit, reduce the request or change the contract separately. Charge downstream work from subscriptions, not just initial requests. **Status:** The §12C native comparison and an advisory are in place. No runtime index, new cursor, budget or public WIT change.
7. **S6 — prove neighbor progress.** Under heavy legal work by A, measure B's own completed actions, maximum wait and p99. Include mutually triggering handlers plus independent C and several owners below individual but over aggregate capacity. Predeclare service floors, global bounds and depletion behavior. If progress fails, isolate only the measured blocker. Per-generation queues, one active call per Store, fair dispatch, pools or separate processes require another ordering and resource decision. **Status:** Unproved. One successful B response does not bound B’s worst wait.
8. **S7 — SDK usability.** Build checked constructors for byte limits, distinguish submitted from committed results, and generate compatibility cards from the operation owner. Verify command registration, a declared entity, a transaction with an uncertain reply and a paged observer. Consider `new`, `doctor`, `build`, `check`, `test`, `bench` and `explain` as author workflows, not a promise that these commands exist. A second language must exercise the same real component cases before support is claimed. **Status:** Not delivered as a suite. Only check and existing examples are controls.

The [service cut](../decisions/0024-engine-and-gameplay-packages.md#41-first-move-the-service-cut) is a **separate** coordinated migration of WIT, host, SDK, examples, packages, documentation and pins. Keep payload bytes, calls, order and timing unchanged. Require old-component refusal, rebuilt pack, recovery controls, independent custody review and agreed overhead gates. Then follow the ADR prerequisites for computer, realms, economy, settlements and finally armies/battles. Do not bundle a scheduler, aggregation, behavioral quotas or new capabilities into the envelope change.

### What the SDK experiments proved

**§§1–5, 10 and 12A.** The [broadcast halt](../bugs/rows/PLUGIN-BROADCAST-FANOUT-HALTS-WORLD.toml) is reachable. With 32 broadcasts from one pushed tick, 31 recipients plus the required outcomes occupy 1,024 records. Joining before the pump rather than after it requires 1,056. X52K3 observed 992 player deliveries in the first case and no A delivery before the failed seal in the second. An ingress count cannot authorize the effect. In X50Shadow even a final CAS could change memory before seal failed. A previous debt can exhaust the same pool. Neither splitting this batch nor increasing the limit establishes safety.

**§§3 and 7, §12C.** `mc-script/src/operations.rs` and `mc-core/src/plugin.rs` define a **native** `StorageScan` and `StoragePage`; the 0.9.0 WIT command and event variants do not expose this pair. Measure before the filter, including the extra search for a continuation even if no match remains. Compare rare prefixes, empty pages, a deleted tail, cursors before/inside/after the range, revisions, writes and memory against an ordered live-key reference. Starting at the stronger of prefix and cursor and stopping outside the prefix can skip unrelated keys, not arbitrary tombstones. A live index needs one writer and recovery proof. A new examined-key cursor must not pass a qualifying value that did not fit the byte budget. Neither change is implicit in PERF014.

DER16Storage compared 712 native pages with a separate ordered live-key projection. Keys, values, revisions and cursors agreed. For a rare prefix and limit 1, 129 filter visits produced the item, then another 32 tombstones established there was no continuation. Moving the limit before the filter lost the item. On that fixture the projection needed 161 inserts and 32 removals for 193 writes, an estimated 18,452 additional bytes and 161 visits to rebuild. It measured work, not CPU savings. PERF014 recognizes the adjacent bindings, not arbitrary scans.

By contrast, DER16H7 read 129 owner records for one NPC page; an invalid record beyond lookahead changed even a point query to an error. Do not skip decoding without an equivalent validity guarantee. Explicit absent handles now fail before cursor filtering. DER16H7Life found that accepted work can finish after unregister and after replay; explicit release stopped work. Account for maintenance separately from execution, including dead and released records. Do not cancel durable orders merely to lower cost.

**§§3, 6–10.** Unmeasured alternatives include filtering subscribers before conversion, measuring wait vs hold on the route guard, and updating identity indexes without caching dynamic session rights. A zone index must preserve ordered transitions on movement of either side, overlaps, very large zones, disconnect and reload. A split-mob charge depends on size, not count; compare all dimensions through birth, split, transfer, death and reopen before caching. For construction include expanded edits, dependent work and WAL at atomic publication. Test expensive imports ahead of another package’s precommit, expiration without late application, two mutually triggering handlers plus independent C, delayed ACK, slow output, reload peak and full drain. Use bounded metric labels, separate nested spans, real completions and an explicit progress floor. No isolation guarantee, deficit scheduler, process split, async import or aggregation was approved. Preserve mandatory-provider failure policy.

**§§4, 9 and 11.** Keep declarations, rare intents and parameterized native execution distinct. The ten service boundaries and their versions belong to ADR 0024, not new public calls. Compatibility must distinguish declared, linked, permitted, admitted and observed effects. A checked builder must count serialized UTF-8 bytes, not log payloads or turn an uncertain outcome into a retry. Require a real consumer, including the declaration, purchase and paged-observer examples before claiming that suite. For a service move use the ADR’s B/A order, loss veto and noise rule, with no-plugin controls; the general Vector study thresholds do not replace it.

### Next-version study: an indivisible timer delivery

**T1 — rejected.** Delaying installation of the proposed schedule until the next pump is incompatible with current FIFO. X54Outcome observed the next command cancelling the timer and changing a hook before that pump. Waiting would block the neighbor and the hook; installing later would undo the cancellation.

**T2 — authorized for design only.** This is not a patch to 0.9.0, part of the service cut or release approval. Before invoking the guest, reserve a bounded path for the minimum mandatory response. Before transfer, transient failure leaves the local timers pending. Successful atomic transfer of one instance’s entire pushed tick consumes its firing and installs its staged timers once. A later command may cancel or replace them. At the pump validate the live generation, rights, current recipients and all required capacity **before the first server effect**. Refuse temporary debt separately from a batch that cannot fit even when empty. Execute no prefix on refusal, leave CAS unchanged and resolve all affected requests with one addressed batch outcome, not fabricated per-command replies. No guest replay, timer rollback or new intents from a refusal callback. This admission rule does not make independent successful commands one transaction.

**T3 — enqueue is insufficient.** X56Result filled a real 1,024-place FIFO. After ACK the same two A results and one B result reached the old Stores if consumed before reload, and none did when reloaded before consumption. The durable CAS remained. Bind each reservation to instance, generation and delivery, not only a reusable request ID. Hold it until confirmed consumption by that live host or an observable contractual termination of that generation. Neither append ACK nor release of an ingress nonce proves consumption. Check slots, bytes and completion work including refusal itself; account for the overlap of generations. X57Tickets explored 87 finite graphs (224,985 states, 542,993 transitions) with two packages, two generations and capacities 1–3. Returning a ticket at ACK or enqueue allowed two live claims on one ticket and a second release in both controls.

Reserve capacity, not a placeholder at the head of the FIFO. With two unresolved A proposals, one B proposal and a hook, this design needs three result tickets, four FIFO places and command space for the entire input. Protect the shares promised to B and the hook before A spends them. An input with multiple independent recipients must fund all responses first. Reading frees the FIFO slot, not the outstanding result. A generation ending before append ACK still owes the writer. A timeout alone is not termination. Progress in the model requires new arrivals and crashes to stop and service to resume or the failed generation to end observably. Real bytes, continuous traffic, host isolation and restart are not proved.
