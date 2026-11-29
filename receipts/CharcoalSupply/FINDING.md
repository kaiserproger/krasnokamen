# Seed 24: charcoal for House lamps

Frozen base: `71cab560463f4fad1d4698cb735bc122cc2dface`. Fix: `c207b67d4130f0f4268dd81d5ece6915b593a520` (`wt/CharcoalSupply`).

## Missing step: production demand

The House bill did ask for three torches. The retained seed-24 run ended with 105 oak logs, 237 cobblestone and eight white wool but zero coal, charcoal or torches; all 4,639 priority House checks with ready POIs were unfunded. At tick 118,680 the planner reported `demand=Some(Miner)` and `torch 0/3` (`server.log:4453890-4453897`, [CivPlanner trace](../CivPlanner/FINDING.md#single-candidate-gate--still-red-in-the-product)). That run used ancestor `100bf73bd6`; the following source locations are on the frozen base.

1. **Demand:** `crates/mc-core/src/settlements/construction.rs:3199-3231` asks the grid proof for an extraction profession, not a furnace product. `construction_availability.rs:374-415` maps the missing coal to Miner. The native torch recipe accepts coal or charcoal, but the construction grid never smelts logs (`construction_crafting.rs:9-11,1229-1232`). There is no charcoal demand in `crates/mc-core/src/villager/smelting_cache.rs:170-182`: only Iron and Stone.
2. **Job:** `crates/mc-core/src/registry.rs:35-89` admits only raw iron and cobblestone as autonomous furnace inputs. `crates/mc-core/src/villager/smelting.rs:929-932,1098-1117` schedules only those products, so no charcoal job reaches the furnace.
3. **Fuel:** charcoal was a preferred **fuel**, not a product (`registry.rs:677-678`, `smelting.rs:398-441`). The retained seed furnace `[132,77,-215]` had raw iron, one ingot and 1,215 remaining burn ticks (`server.log:165530`), so the furnace was being fueled. The pre-F3 seed comparison specifically recorded oak logs fueling iron (`05bd511fda09`, `server.log:303455` in the [pre-F3 receipt](../CivPlanner/FINDING.md#same-seed-with-the-pre-f3-server)). No charcoal input ever needed fueling in either trace.
4. **Collection:** `smelting.rs:892-921,511-541` already collects and deposits ordinary output. The retained furnace later showed empty slots and four iron cooks in `RecipesUsed` (`server.log:1179523`); the gate recorded iron smelted. There was no charcoal output for a collector to take.

The missing production arm predates F3. The ancestral worker at `05bd511fda09:crates/mc-core/src/villager/smelting.rs:1,96-112` likewise only handled iron. This explains the lack of a wood-to-charcoal supply route, not why the miner failed to replace depleted coal.

## Fix and F3 interaction

`construction_supply.rs:16-56` derives a bounded target from active torch bills and the next autonomous House, before the House can pass admission. Existing torches and coal reduce that target; banked charcoal and physical furnace/carry commitments cover the remainder. `construction_crafting.rs:339-365` uses the admitted torch recipe's real batch yield. The House still must fund every torch.

`registry.rs:42-115` resolves actual native charcoal recipes for burnable logs. The existing tender withdraws surplus raw wood and fuel, the native furnace cooks it, and the existing collector returns the result. When a log stack provides both input and fuel, its carry receipt distinguishes the two amounts (`smelting.rs:69-116,633-692,768-795`).

F3's reservation still protects the active bill. `construction_supply.rs:89-112` includes the prospective House torch line in that same projection, so Iron/Stone cannot consume the coal or charcoal held for it. Charcoal takes raw wood and fuel only from the resulting surplus, leaving the rest available for masonry. No change to the stone target or native furnace recipe.

## Exact control and scoped checks

All Cargo commands used Main's `mem-run.sh -m 12G`; each `.exit` file records Cargo's own return code. Logs are under the worktree's `.analysis/charcoal-supply/`.

| `cargo test -p mc-core --lib` filter | Tree | Exit | Observed result / log stem |
| --- | --- | ---: | --- |
| `autonomous_house_lamps_use_collected_charcoal_without_starving_stone` | frozen base + regression, no product fix | 101 | Birch case failed at collection: 0 charcoal in town storage, expected 1. `exact-control` |
| `settlements::construction::smelting_tests` | fix source | 0 | 13 passed, one existing retained-world test ignored. `candidate-settlements-construction-smelting_tests` |
| `villager::smelting_tests` | fix source | 0 | 28 passed. `candidate-villager-smelting_tests` |
| `settlement_smelting_tests` | fix source | 0 | 1 passed (datapack reload). `candidate-settlement_smelting_tests` |
| `settlements::construction_crafting::tests` | fix source | 0 | 23 passed. `candidate-settlements-construction_crafting-tests` |

In the green regression, the birch village collected one charcoal; the oak village with an active masonry bill collected one charcoal and one stone through the same furnace. Both Houses passed the existing whole-bill funding proof for their three torches. The fixture drives the real tender, physical furnace tick, collection and funding; it supplies arrival poses and does not claim navigation or House placement. The seed-24 live gate was not rerun, so there is no new live stock snapshot. Ledger unchanged (180 open on the frozen tree).

Scoped rustfmt reported only the pre-existing gatherer-guard layout at `construction.rs:1865`; the pre-existing unused `record` warning at `construction.rs:1709` was also visible in both control and candidate builds. Neither line was changed in this lane.

## Custody review corrections

Follow-up source commit: `813fc0d939b6b368d330459adc8d20777fbb3830`; control base: `1af1cff4f78fab33284eaae8dbb22da96127380b` plus the three tests and no product changes. `cargo test -p mc-core --lib charcoal_review_` exited **101** on the control, with all three assertions below red, and **0** on the fixed source, with all three green. Raw logs and exit files: `.analysis/charcoal-supply/review-control.{log,exit}` and `review-charcoal_review_.{log,exit}`.

| Finding | Control | Corrected outcome |
| --- | --- | --- |
| `charcoal_review_two_logs_leave_a_complete_active_stone_cook` | With a one-stone bill, two logs, a torch-reserved stick and no other fuel, the bank got **0 stone**, expected **1**. | Charcoal's surplus calculation reserves whole fuel items for the active masonry cook after the grid ingredients. The bank gets **1 stone**, retains **1 log** and the lamp stick, and collects **1 charcoal** once two more logs arrive. |
| `charcoal_review_short_fuel_cannot_strand_a_reopened_furnace` | A single spare stick left a log in the restored furnace's input after the burn, checkpoint and reopen (`stranded=true`). Stone could not be produced after torches and stone supplies arrived. | The insertion caps charcoal input at what the actual available burn ticks can finish, including fuel that fits in the same transaction. The reopened input is empty and the bank gets **1 stone**. |
| `charcoal_review_custom_carrier_is_not_a_torch_commitment` | A registered charcoal-based custom item in carry and another in furnace output counted as **2** torch commitments, expected **0**. | Both endpoints exclude modelled charcoal, consistent with the plain bank pool and the torch recipe's ingredient identity. |

The scoped `smelting` filter exited **0** (47 passed, one existing external-world test ignored); `settlements::construction_crafting::tests` exited **0** (23 passed). Logs: `.analysis/charcoal-supply/review-smelting.log` and `review-settlements-construction_crafting-tests.log`. Scoped rustfmt exited **0** after formatting-only corrections. No civilization gate rerun; ledger unchanged.

## Opus review: admission and per-bank identity

Source fix: `d6641d259280c191cc8ee3c5c17e9caf3f85a407`; control base: `1170c6fc4c7a19ea07f587f032362f2ac7340618` plus the two tests only. `cargo test -p mc-core --lib charcoal_admission_` exited **101** on the control (both assertions failed) and **0** with the fix (both passed). Logs with separate exit files: `.analysis/charcoal-supply/admission-control.{log,exit}` and `admission-charcoal_admission_.{log,exit}`. The broader `smelting` filter exited **0** (49 passed, one existing retained-world test ignored); scoped rustfmt exited **0**.

| Regression | Control failure | Fixed outcome |
| --- | --- | --- |
| `charcoal_admission_skips_short_heat_and_services_masonry` | One furnace and one worker, active bill for **one stone**, bank with **two sticks, two oak logs and one cobblestone**. The unreserved stick supplied only 100 of 200 ticks; repeatedly selected charcoal left **0 stone**. | Charcoal declines before taking the work turn unless the prospective debit leaves enough compatible, reachable fuel to finish at least one native cook. The same threshold is applied when selecting fuel. Masonry banks **1 stone** and the torch stick remains. |
| `charcoal_admission_preserves_the_plain_floor_of_each_source` | Chest A had one plain oak log, one registered custom oak-log carrier and a floor of one log; chest B held eight plain logs. The worker left chest A's plain slot **empty** while the custom carrier satisfied the base-ID floor. | Both raw and fuel selection use the same plain-stock floor as the global budget at each endpoint. Chest A keeps both stacks unchanged; B drops from **8 to 6** and the bank receives **1 charcoal**. |

### Named limitation: same-ID furnace input replacement

`recover_batches` still uses a volatile insertion receipt and `min(batch.count, present)` by raw item ID (`crates/mc-core/src/villager/smelting.rs:1145-1205`). A player can take the village's input and replace it with their own stack of the same base ID before another tender observes the slot empty. The native player inventory path calls `input_replaced` for cooking progress, not to invalidate the town receipt (`crates/mc-core/src/tick/input/inventory.rs:403-415,692-703`). If demand then disappears or the furnace stalls, a tender may withdraw up to the stale recorded count from the player's replacement and deposit it in the village bank. This is a source-traced limitation, not a tested reproduction. Checking components alone cannot distinguish a byte-identical replacement; the separate fix needs invalidation at the input mutation authority without invalidating native cooking consumption or the settlement's own insertion. This lane did not change furnace batch recovery, rerun the civilization gate, or promote a ledger row.
