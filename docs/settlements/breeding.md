# Breeding and food

See [jobs](jobs.md), [construction](construction.md) and [production](production.md).

## Food and beds

Both parents must be awake, compatible adults, not panicking, with **12 available
food points each**. Bread gives 4; carrots, potatoes and beetroot 1; wheat 0.
Villagers pick up dropped food and share nearby, respecting production
reservations. Either adult may initiate regardless of entity order; only the
initiator must be due for a bed search.

**Spare bed:** unclaimed, reachable, complete, not a parent's and within housing
scope. No extra headroom required (`VillagerMakeLove.takeVacantBed`).
`native-village-breeding` shows a newborn reaching the client with a roof one
block above beds ([gate procedure](../development/real-client-gates.md)).

1. Try up to the five nearest home POIs within 48 blocks, certified or not.
   Never route a sixth nearby bed.
2. If none qualify, residents try their own certified houses beyond 48 blocks,
   nearest first, at most two long routes per search. Retry a failed far bed
   only after trying all others. The newborn claims the chosen bed.
3. Residents need roofs over home and spare beds (solid collision anywhere
   above the head). Only residents with home beds get stored rations.
   Open-air beds alone mean no rations or births; unbound villagers can use them.

Ration and spare-bed searches each run on a 40-tick cadence, even after path
budget exhaustion. Residents court only with a reachable spare bed and keep
food if another couple claims it first. Outside settlements, vanilla courtship
spends food even on failure.

**Diagnostics:** `MC_CORE_PHASE_LOG=1` emits two info events, each at most
once per 1,200 simulation ticks per settlement with `tick` and `game_time`:

- `settlement_courtship_summary` counts decisions over `[from_tick, tick)`,
  not individuals. Pairing and birth have separate requests. No candidate
  means none reached route checks, not no beds. Route failure and budget
  deferral count separately.
- `settlement_planner_verdict` samples one pass. `verdict` names its deciding
  branch (`sweep_waiting`, `priority_house_site`, `no_builder`, storehouse
  gates, etc.); site and upgrade fields reflect only that pass.

## Farming

- Bound farmers need a certified Farmer workshop job, not just a profession.
  Require working hours, awake farmer, farming mob-griefing permission and
  room for the entire yield. Harvest and replant mature wheat, carrots,
  potatoes and beetroot within 2 blocks.
- Sweep up to 128 certified farm cells per decision and approach the nearest
  eligible crop found. Restart on crop/certificate change, harvest or empty
  sweep. Unbound farmers scan within 4 blocks horizontally.
- Bake 3 wheat into 1 bread at harvest. Bound farmers keep up to three loaves
  and 3 wheat per missing loaf, delivering surplus to storage.
  [Production reservations](production.md) protect ingredients and may defer work.

## Wool

Eligible adult residents shear adult sheep with real shears and carry the colored wool to storage. Unemployed residents and shepherds can do this as work; other eligible professions can also help when construction needs wool. They can obtain shears from storage or craft them from two iron ingots. Shearing requires mob griefing and a working resident; sheep searches use active chunks inside the settlement.
