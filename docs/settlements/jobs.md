# Villages and villager jobs

See [construction](construction.md), [production](production.md), [army](army.md)
and [menus](menus.md).

## Autonomous villages

- Loading the generated meeting piece and bell creates one ownerless settlement
  per dimension/start chunk. Player bells do not count. Living generated
  villagers bind on load. Death, absence, reload or claim never remove or duplicate it.
- Reuse a nearby chest or place one empty chest near the bell at no item cost.
  No free supplies.
- Natural mines and lumber camps need a simulated entrance, routes to storage
  and from a bound eligible adult (jobless unemployed, or untraded miner or
  lumberjack). Mines also need a safe first cut. Later bounded passes prove
  routes before assigning jobs.
- Inside the radius, use `/settlement claim` or **Claim charter** in `/settlement`.
  First claim saves the owner's UUID without replacing residents or resetting town.
- Founding and claiming bind eligible unbound villagers within the **initial**
  radius. Keep original entities. Exclude dead or converting villagers, traders
  wandering through and members of other towns. Later use `/settlement bind <name>`.
- Keep town and routes simulated. Unloaded construction, development,
  recruitment and battles wait without offscreen catch-up.

## Allocating jobs

- Jobless adults can claim reachable free workstations any time on the bounded
  `AcquirePoi`/`AssignProfessionFromJobSite` cadence. Walk during Idle too
  (`GoToPotentialJobSite`: Idle, Work, Play); take the profession on arrival.
  Work runs on day ticks **2000–8999**. Nitwits never work.
- Unbound search: ordinary stations within 48 blocks. Bound: free certified
  production slots, including new and upgraded certificates. With certified
  Storage and no claimed farm slot, prioritize a reachable Farmer slot.
  Otherwise prefer lumber and mining. Unreachable options cannot block others forever.
- Bound farmers, shepherds, miners, lumberjacks, builders, soldiers and traded
  villagers keep their professions. Others may retarget. Release destroyed or
  claimed stations, not merely unloaded ones. Release uncertified remembered
  jobs but keep profession and offers; certify the matching building.

### Workstations

Ordinary workstation mappings are below. Bound residents additionally need the matching certified building and an available slot.

| Workstation | Profession |
| --- | --- |
| Composter | Farmer |
| Lectern | Librarian |
| Barrel | Fisherman |
| Smoker | Butcher |
| Blast furnace | Armorer |
| Brewing stand | Cleric |
| Cartography table | Cartographer |
| Fletching table | Fletcher |
| Cauldron, including filled variants | Leatherworker |
| Stonecutter | Mason |
| Loom | Shepherd |
| Smithing table | Toolsmith |
| Grindstone | Weaponsmith |

Builder workshops, mines and lumber camps can use a crafting table or barrel; mines also accept a smithing table and lumber camps a fletching table. Certified natural zones use their entrance as the work point. See [construction](construction.md) for certification and slots.

## Rest and routes

- Residents sleep in roofed home beds at night. Removing the roof releases the
  claim. Open-air beds remain available to unbound villagers. No roofed home,
  no [stored rations](breeding.md). Other resting or idle residents seek free
  shelter near a reachable bed.
- Using an occupied villager bed wakes the sleeper for 100 ticks; use again to sleep.
- Panic and soldier duty outrank rest; rest outranks hauling and economy travel.
  Workers keep cargo overnight. Visible hostiles (line of sight) or recent
  damage can trigger panic.
- Routes and short walks require simulated chunks and usable paths. Wade only
  with water at feet and a dry row above, never lava or head-deep water.
  Babies cannot walk on a pond bottom. In water ≥2 blocks deep, route over the
  surface (`setCanFloat`), swim to shore and `jumpOutOfFluid`.
- Villagers open 26.3 `#minecraft:mob_interactable_doors`: 13 wooden (including
  poplar) and eight copper (including waxed/oxidized), never iron (Main,
  2026-11-12). `InteractWithDoor` remembers even player-opened doors; close
  after passing unless another villager is approaching or in the doorway.

## Miners

- Certified mines assign miners. During work hours, with `mob_griefing` enabled, miners dig a staircase and 1×2 branches; the saved cursor tracks their lane, level and flight. They reuse the open staircase for higher levels and start deeper flights beside the preceding one, alternating sides. Closed lanes lead to another lane or level; exhausted mines send remaining resources to storage.
- Built and natural mines use the certified horizontal footprint. Their working volume extends below the certified floor through the settlement sphere to resource depths, clamped four blocks above the world floor. A natural zone outside the sphere keeps its certified depth instead.
- Unloaded neighboring blocks pause a cut. Fluid, waterlogged blocks, underwater vegetation, powder snow and unsafe cave faces block a lane; a qualifying dry connected tunnel of the same mine is not treated as a cave. Natural mine alternatives use surface entrances within the certified bounds.
- A hostile near the next cut makes the miner wait; if it remains, or the worker cannot reach the cut, the lane is abandoned after **2,400 ticks** without progress. Changes to mine bounds reset the cursor; a level-only upgrade retains it. A project targeting the miner's building pauses digging while allowing delivery.
- A miner returns to storage when one stack reaches 64 items or the mixed load totals 64, at day end, when the mine is exhausted, or when the next item cannot fit. Full or unreachable storage does not delete the carried resources.

## Lumberjacks

- Certified lumber camps assign lumberjacks. With `mob_griefing` enabled during work hours, they search simulated columns within the settlement radius for mature log trunks with natural, nonpersistent leaves, cut them and replant the matching sapling (a propagule for mangroves) if the soil and space remain suitable.
- The saved search origin and cursor visit square rings outward from the worker, restarting nearby after each harvested trunk instead of zigzagging across the village. Failed approaches keep their search progress. A search attempt examines at most **128 simulated columns** and skips at most **1,024 inactive columns**; inactive chunks are never targets.
- The search origin is part of the lumberjack's saved progress in villager data and checkpoint and journal images. Worlds saved without it load with no origin, so the next search starts at the worker and resets the cursor; an origin that is not two integers fails the load.
- An unreachable tree is released after a completed failed approach, or after **2,400 working ticks** outside cutting reach, and the sweep continues. Arrival, deposit and off-shift time reset that work window.
- Certified structures protect their footprints; only the worker's own natural lumber-camp zone permits cutting within its bounds. The crown and protections are checked again before each cut.
- Lumberjacks return when one stack reaches 64 or the mixed load totals 64, at day end, when another log cannot fit, or when their delivery closes a construction candidate's funding gap. An already-funded candidate does not trigger a trip after each log. Full or unreachable storage retains the carry.

Miners appear to clients as toolsmiths and lumberjacks as fletchers, with the corresponding vanilla trade pools.

## Labels and nameplates

Live Russian text regardless of client locale; generated labels are never saved.

- Within 48 blocks in loaded chunks, entrances show occupancy (`Дом · жильцов n/m`)
  or workshop profession and workers (`Мастерская`, `Ферма`). Bell and chat
  summarize town, owner, residents, employed and unemployed. Owner display
  uses current name, then saved name, then UUID. Autonomous villages show
  their status and `/settlement create <name>` hint.
- Nameplates follow the brain: `Name · profession · activity` (work, rest,
  meeting, stroll, play, panic, sleep). Children show `ребёнок`. Applied
  name tags persist and override the generated plate.
- Idle or resting villagers may sit on a nearby roofed bottom stair with
  headroom. The body stays at a collision-checked position above it; the lower
  visual seat vanishes on departure or activity change.
