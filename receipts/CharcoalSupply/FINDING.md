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
