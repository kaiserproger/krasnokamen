# Breeding and food

Villagers need food and a suitable spare bed to raise a child, while farmers help supply that food.

See [jobs](jobs.md), [construction](construction.md), and [production](production.md) for work assignments, buildings, and storage production.

## Food and beds

Each parent must be an adult, awake, not panicking, and willing: at least 12 available food points. Bread is worth 4 points; carrots, potatoes and beetroot are worth 1 each; wheat itself is worth none. Food reserved for production is not available for breeding. Players can also drop food for villagers to pick up.

Either nearby willing adult can start courtship, regardless of entity order.
Only the initiator needs to be due for its spare-bed search; the other adult
must still be willing and compatible.

A birth needs an unclaimed, reachable, complete bed (both halves; no headroom is required, as in vanilla `VillagerMakeLove.takeVacantBed`), within the settlement's housing scope. The search first takes vanilla's home POIs within 48 blocks, in certified houses or not, routing at most the five nearest per search. Only when none of those five is free and reachable does a settlement resident also take a free bed of its settlement's certified houses beyond 48 blocks, read from the house records, nearest first, at most two long routes per search; the newborn claims that bed as its home. A sixth or farther bed within 48 blocks is never routed: when the five nearest are unreachable, a far bed is taken even if a sixth near one is free and reachable. A far bed whose route failed waits until every other far bed has been tried, so unreachable near houses never hide a reachable farther one. Houses built far from the plaza where the residents eat and court thus still take children. The real-client scene `native-village-breeding` ([real-client gates](../development/real-client-gates.md)) shows a newborn reaching the client from a house whose roof sits one block over the beds. A parent's own bed cannot be the spare bed. For settlement residents both the home bed and the spare bed must be roofed (solid collision anywhere above the bed head): residents shelter instead of sleeping in the open, so they never claim an open-air bed. Stored-food rations go only to residents with a home bed, so a settlement whose beds all stand in the open draws no rations and has no births. Unbound villagers keep vanilla open-air beds. Villagers can share food with nearby villagers who are short; sharing also respects production reservations.

Ration and spare-bed searches have their own 40-tick cadence. A search that exhausts the shared path budget cannot immediately repeat on every tick and starve the resident's work or delivery route.

Vanilla spends a courtship's food even when no bed takes the baby. A settlement resident does not: it courts only while a spare bed is reachable (the same search and 40-tick cadence as the ration search), so the founding bread is kept for the birth a new house allows instead of burning on courtships that find no bed. When another couple takes the spare bed before the courtship ends, the courtship ends without a birth and both residents keep their food. Villagers outside a settlement keep the vanilla behavior.

For diagnostics, `MC_CORE_PHASE_LOG=1` enables the `settlement_courtship_summary` and `settlement_planner_verdict` info events. Each emits at most once per 1,200 simulation ticks per settlement, with simulation `tick` and `game_time`. Courtship totals cover `[from_tick, tick)` and count decisions, not unique villagers. Pairing and birth track separate spare-bed requests. No candidate means none reached the route check in that bounded search, not proof that the town has no spare beds; route failure and shared-budget deferral are counted separately. The planner event samples one pass, not every refusal in the interval: its `verdict` names the planner branch that decided (`sweep_waiting`, `priority_house_site`, `no_builder`, the storehouse gates and so on), and the site and upgrade fields carry what that pass already computed.

## Farming

A settlement-bound farmer needs a job in a certified Farmer workshop to harvest; a saved Farmer profession alone is not enough. While working, awake farmers harvest mature wheat, carrots, potatoes and beetroot and replant them. The complete yield must fit in the farmer's inventory. Farming also requires the villager-farming mob-griefing rule.

A bound farmer sweeps the certified farm volume, checking at most 128 cells per decision, and navigates to the nearest eligible mature crop found in the sweep. Harvesting and replanting take place within 2 blocks of the crop. The scan restarts when the selected crop changes, after harvest or an empty sweep, or when the certificate changes. An unbound farmer instead scans locally within 4 blocks horizontally.

Farmers bake 3 wheat into 1 bread when harvesting. Bound farmers bake up to their three-bread ration, keep up to 3 wheat for each missing loaf, and deliver surplus produce to settlement storage. Production reservations can protect carried ingredients or defer a harvest or bake; see [production](production.md).

## Wool

Eligible adult residents shear adult sheep with real shears and carry the colored wool to storage. Unemployed residents and shepherds can do this as work; other eligible professions can also help when construction needs wool. They can obtain shears from storage or craft them from two iron ingots. Shearing requires mob griefing and a working resident; sheep searches use active chunks inside the settlement.
