# Native settlement architecture

`mc-core` owns settlements, residents and physical inventory. Plugins submit
bounded queries and requests. See the [player guide](../SETTLEMENTS_GUIDE.md).

## Code map

Paths under `crates/mc-core/src/settlements/` unless noted.

| Owner | Responsibility |
|---|---|
| `registry.rs`, `mod.rs` | Records, identities, binding. Per-dimension records, globally monotonic IDs, never reuse deleted IDs. |
| `allocator.rs` | Resident home, job and meeting POIs; certified work points own job slots. Share native decision/path budget with `crates/mc-core/src/villager/` brains. Denial cannot load arbitrary chunks. |
| `buildings.rs`, `construction.rs`, `autonomy.rs`, `blueprints.rs` | Certification, construction, generated-village adoption |
| `building_discovery.rs` | Bounded room search from standing cell; reuse `buildings.rs` inspection and certificates |
| `construction_access.rs` | Only project/order reads outside `construction*.rs` (D9.3, code-health direct access ceiling zero) |
| `households.rs`, `districts.rs`, `production.rs`, `economy.rs`, `commerce.rs`, `caravan.rs`, `army.rs` | Domain rules and execution |
| `inventory.rs` | Physical container custody |
| `commands.rs`, `ui.rs`, `ui_menus.rs` | Commands and presentation |
| `persistence.rs`, `crates/mc-core/src/plugin_settlements.rs` | Record codecs/validation and plugin admission respectively |

Bind existing villagers via `VillagerState::settlement`, never duplicate rosters
or replacement NPCs. `assess` requires strict footprint, height, roof and
enclosure for engine boxes (owner, operator, construction, discovery). Generated
jigsaw geometry leaves ridge, eaves, doorway and yard non-solid. Instead,
`assess_generated` requires ≥32 solid cells plus paired beds and door (House),
workstation (Workshop) or container (Storage). Generator owns geometry.

**Construction and custody**

1. Check remaining bill against physical banks and exact Builder carry. Staff
   missing extraction roles. Return a borrowed sole suitable worker without
   cancelling the project; do not borrow again until funded. Seek the chosen
   wood family. Return partial loads through ordinary storage when sufficient.
2. Released builders retain bounded durable return duties. Count addressable
   unbound residents' owed stock in wood reservations even with full banks.
   Do not craft duplicates. Prefer admissible bank stock/crafting for the real
   haul, not merely one craftable unit.
3. Otherwise route to a debtor for unbanked material. A source is a bank or a
   specific UUID, never a cell shared by multiple payers. Without a debtor,
   keep the refused bank cell so the debit records the actual stall. Plan
   with caller-held load: the brain detaches the villager, so canonical reload
   here gives `NotFound`. Reload only in tick transaction.
4. Within 2.5 blocks collect at most owed through fenced transaction. Decrease
   duty only after both carry images commit; leave personal items untouched.
   First eligible bound builder may collect its remaining haul from this shared
   pool. Projects still pay full bills.
5. Bounded perimeter search chooses supported terrain outside footprint, trying
   other sides of slopes. Leave arrival tolerance within 12-block placement
   reach. Pay per cell. Ledger repair covers completed cells emptied by foreign
   edits (air or clearable plant in place of blueprint block), never displaces
   foreign solids. Use same material custody and single-cell commit; reconcile
   before certifying.

Street/workstation completion releases temporary Builders. Production dialogs
can see different free residents. Only admission reserves one for unfinished
work; opening or refusal does not.

Breeding-ration provisioning retains its own transient storage destination once
a resident finds a reachable spare bed. Arrival completes that food transfer
even when the bed is outside storage's local POI scan; ordinary worker hauling
does not become a ration trip. This intent is not persisted and grants neither
a bed claim nor a birth: those still require the allocator and birth checks.
Awake residents check nearby door approaches during admitted brain decisions.
Nonpersistent leaves at foot or head height can be cleared with their vanilla
loot credited to physical settlement storage; retained player edits and
persistent leaves are protected. Clearing waits if loot cannot be stored.
Logs are not cleared by this maintenance. Villagers embedded in collision
geometry recover to the nearest supported, clear position within two blocks;
sleeping residents are excluded, no position is chosen in unloaded space, and a
resident whose eye cell is a suffocating block is not moved (vanilla
suffocation applies there).

**Game clocks.** Freeze, downtime and residency changes neither accrue nor reset
periods. Persist discriminators and deadlines in settlement WAL/checkpoint.
Missing discriminator means legacy; reject unsupported units and mixed caravan
schemas. Restore pre-upgrade backup to downgrade.

- `commerce` uses one `next_due` across simulation modes. `caravan` uses
  `game_deadline`; `epoch` is immutable receipt identity. After WAL fold and
  global game-clock restoration, convert legacy world ticks once. Keep future
  duration and translate due phase. Expired caravans expire on first simulated tick.
- Keep complete overdue wage periods as `legacy_owed`: past freezes cannot be
  reconstructed. Accrue once on first payroll cursor visit (≤16 contracts per
  town/tick), pay when budget and treasury allow, never during recovery.
  Refuse inconsistent future clocks or overflow; never forgive valid debt.
- Remove `Clock::WorldTicks`, converters and `legacy_owed` only after every
  supported live store has a game-clock checkpoint with no pending amount and
  retained WAL/backups no longer need conversion. Upgrade archives first;
  reject remaining legacy timestamps rather than reinterpret.

**Production.** Use one persisted game-time watermark across transitions, with
settlement-ID phase for new periods.

- Outside `is_active`, even resident stations accrue deferred portions only;
  never touch carry, equipment, blocks or containers. On first active visit
  with all declared storage resident, use ordinary recipe planner and fenced
  storage commit. Apply affordable portions fitting output and drop the rest.
- Fetch/walk/park holds an opportunity until production. Persisted
  `waiting_simulated` caps the held interval at one opportunity on first
  inactive visit, then accrue normally. No backlog from leaving a blocked
  station. Deferred or unavailable-storage retries wait `RETRY_TICKS` (20 game
  ticks) and retain new due periods. This conservative transition can lose
  `ceil(RETRY_TICKS / d)` portions for period `d`, plus `WorkCursor` delay
  (16 jobs/tick). Runtime navigation/delivery retries grant no production and
  cannot reconstruct unload time after restart.
- After WAL recovery translate remaining legacy duration once. Retain one
  overdue opportunity, zero missing deferred fields. Reject deadlines beyond
  one job duration ahead. Remove converter only after supported stores and
  retained restore backups are upgraded.

**Daily consumption** applies to every settlement, jobs or not. Charge one
`DAILY_FOOD_POINTS` point per living member every 24,000 game ticks (bread
four, vegetables one). Anchor determines simulation.

- Initialize missing watermark on first economy tick, journal one revision, no
  idle images. First charge at settlement phase after ≥1 and <2 days. Reject
  deadlines ≥2 days ahead, credit >3 or debit beyond exact native/script limit.
- Same watermark for physical active consumption and abstract inactive debit.
  First active visit with resident storage consumes unreserved food. Drop
  unfunded demand; carry only prepaid excess from last whole item (<item value).
  Debit, credit, watermark and inventory share settlement/chunk WAL and checkpoint.

## Durability and plugin boundary

- Journal touched records/deletions in dimension-wrapped tick WAL. Checkpoint
  `settlement/<id>` rows (including buildings), deletions and shared
  `settlement_sequence` high-water atomically, not an unbounded registry blob.
  Keep membership in entity image at same fence. Validate references; never
  revive old plugin authority.
- `settlement_chest/<uuid>` records global starter grants. Live/offline share
  row encoder; reject zero or decreasing absolute root `StarterChestGranted`
  WAL counts.
- `settlements/transit.rs` holds a household or lone resident between towns in
  one dimension ([departure, entry and refusals](../decisions/0023-offscreen-settlement-simulation.md)).
  Atomically exchange bodies for one global `transit/<uuid>` row keyed by lowest
  member UUID. Store full member WAL images without affiliations and one
  detached household. Fold `Transit` updates/deletions alongside tombstones.
  Recovery and census reject duplicate member/body or household custody.
  Older binaries refuse transit rows; no downgrade.
- `crates/mc-script/wit/plugin.wit` exposes `query-settlement` and
  `request-settlement-action`. `plugin_settlements.rs` routes handles and results,
  not slots or records. Recheck identity/custody natively. See [persistence](persistence.md).

## Migration policy and physical return

`settlements/migration.rs` evaluates each simulated settlement once per game
day, at a stable settlement-id phase of `game_time % 24000`. There is no
catch-up; changing daylight time does not trigger evaluation. Its runtime
observation contains physical beds in certified houses, body-backed members,
inbound transit members, storage food, vacant certified jobs, resident deaths
over seven game days and completed buildings. Attractiveness is
`100 × (0.30 housing + 0.30 food + 0.15 jobs + 0.15 safety + 0.10 development)`;
components clamp to `[0,1]`. Housing subtracts members and inbound migrants,
food divides by twelve food points per resident, jobs and deaths by population,
and development by twelve buildings (zero population uses one).

**Selection:** require gain >10 after five points per 100 horizontal blocks.
Outside scores 35. Unsimulated destinations need an observation from this run.
Move whole households or lone unaffiliated residents only. Refuse founding
families, military, conversion, economy and construction reservations first.

- Require beds for the unit plus inbound transit and pending walks. Count
  unclaimed certified-house beds (any resident's claim counts, except the
  moving unit's own). Subtract one per member without a home or loaded body.
  Sleeping in a generated piece lacking paired bed or door uses no such bed.
  Subtract later arrivals from unsimulated observations.
- At most one departure per source per day and one active outbound walk.
  Proven loaded routes relocate membership immediately. Otherwise reach a
  route-proven simulated edge independent of civil radius before transit.
  Outside emigration requires empty carry/equipment at exit, no transit record.
- Spawn outside immigrants only as ordinary adults at route-proven simulated
  entry. Only this internal bind skips civil presence. Membership begins at
  spawn, no household. Expected daily arrivals, capped by free beds:
  `(1 + min(0.5, (gain - 10) / 100)) × migration_rate`.
- Two household-less parents form a household with their child. With one
  attached parent, households below three take both newcomers; otherwise
  detach that parent into a new `split` household with co-parent and child.
  Refuse split before food, spawn or membership change if household leads a
  founding expedition or either parent walks to migration exit. Different
  households never breed.
- Owner chat and INFO report arrivals, departures and cancellations.
  `settlement info` shows observations, components, reasons and transit flows.

Brain observation keeps the order allocator → settlement policy → brain:
policy uses the fresh POI census, while departures and arrivals retain their
same-tick custody. Before brain admission, reconcile the cached entity
projection if the entity-store notification epoch changed; unlike the
resident-membership revision, that epoch also covers nonresident swap-removes
and row-only policy writes. Reuse the allocator's entity refresh (resident
identities, claims, profiles and nearby item/threat sensors), preserving
surviving identities' cadence and clearing obsolete slot scratch; do not repeat
POI scanning, job/bed assignment or economy. The unchanged-epoch path returns
without allocation; the changed path retains the existing roster/update sorts.

`villager/return_home.rs` is a weak-goal fallback, not a work order. It uses
the allocator's completed empty Home search and shared bed eligibility,
choosing the nearest certified house's free native bed. Only outside the
civil sphere may it fall back to an anchor approach when no bed is known.
Homes, panic and useful native worker, army, economy, food and partner targets
win; explicit outbound migration travel also wins. Arrival within 32 blocks
wakes one actual allocator search and holds position until that result.
Useful-target preemption delays a fresh return search for at least 40 game
ticks without shortening an existing failure retry.

Return routes reuse the native router, shared Brain budget and committed
movement: supported simulated legs of at most 64 horizontal blocks, a resident
one-block halo, and a 1024-node ceiling. Truncation and stalled/no-waypoint
segments count as failures; admission denial does not. Three failures outside
enter runtime-only Hold, with one INFO reason; inside residents return to
normal work with backoff. Membership/anchor/radius changes reset an episode;
eight-block displacement never bypasses its deadline. **Main decision,
2026-11-17:** every failed attempt uses the same `1200 + entity-id % 40`
retry cadence. The reviewed design's 200-tick initial retries were dropped:
because Hold is not persisted, restored homeless bodies cannot be distinguished
from new returners. Successful legs still continue immediately. No return
intent or retry bookkeeping enters native entity rows or WAL images.
Outbound walk timeouts and return retry/watchdog deadlines use simulated game
time: `/tick freeze` neither expires a walk nor rejects a returner's bed.
Removing a settlement clears its runtime observations and return episodes,
and cancels outbound walks both from it and toward it, including their
per-resident targets. These derived maps have no checkpoint image.


## Spanish teaser culture and chronicle

The teaser's faction is the existing settlement owner UUID (Main decision,
2026-11-15), not a new diplomatic faction type. A completed native
`spanish_house`, `spanish_church`, `spanish_plaza`, `spanish_fortress` or
`spanish_wall` establishes the owner's style through committed structure-ledger
provenance. Every settlement with that owner subsequently selects the Spanish
variant for the corresponding building kinds. Unowned settlements do not share
style with one another. Pending orders, names, painted blocks and generated
village provenance never establish style. Other kinds retain their native
blueprints. Upgrades resolve the actually committed blueprint, not the first
catalog entry of the same kind.

The houses use white calcite masonry and terracotta/red-sandstone tiled roofs;
the chapel includes a real hanging bell in its contiguous tower and a cleric's
workstation; the plaza has a covered dry well and storage barrels; the fortress
and wall use masonry. These are authored vanilla-block interpretations, not a
claim of historical reconstruction. Calcite, roof material, bell and cleric
supplies must be physically delivered: the native miners do not manufacture
them. Builders pay and place each cell with the existing construction executor.
The plaza is a storage building, not a new civic simulation or free water source.

`python3 tools/settlement_chronicle.py --run RUN.json --telemetry TELEMETRY.jsonl
--server-log SERVER.log --out OUTPUT` extracts JSON and plain caption lines.
The run envelope records seed/server identity and an ordered `snapshots` list.
Each snapshot contains native `tick`, simulated `game_time` and `settlements`;
each settlement has native `id`, `name`, `owner`, observed `population`, and
`buildings` (`id`, `level`, and a proven native `blueprint` when available).
This is an offline observation format, not another persisted world field.
The first census is baseline. New records, native certificates and population
milestones receive observation-interval dates; building audit events replace
those intervals with exact simulation ages. Days are simulated age / 24,000,
not wall time or a `/time add` reconstruction. Missing tick telemetry is reported,
never interpolated into a TPS claim.

Lineage requires a native `settlement_daughter_founded` audit event with parent,
daughter, tick and simulation age, plus same-owner native records. A second
same-owner town alone is never a daughter event. Audit logs must be retained
alongside the world and telemetry; the chronicle does not invent lost history.

### Native daughter founding

Follow [owner schema and five amendments](../settlements/OWNER_DECISIONS.md#daughter-founding--owner-approved-2026-11-15).
Main requires independent persistence review before integration.

1. **Select:** styled owned town, ≥24 residents. Prefer complete fed household
   of 2–3 with ≥2 adults together in this world. Count living members/adults
   globally before dimension coordinator removes sibling worlds.
2. **D68 alternative:** split two lowest-ID eligible adults from largest family
   retaining an adult (including abroad). Break ties by lexicographically lowest
   key (`"1-10"` before `"1-9"`). Children stay. Same food requirement. Exclude
   military, conversion or economic reservations, wanderers, Builders, outbound
   walkers and absent transit bodies. No spawning; still three outpost beds.
3. **After full survey only:** `detach`/`form` allocate `Split` key, change both
   memberships and assign `founding.household` in one tick. Parent retains key,
   home, bed memories, remaining members and stock; leavers retain carry. Write
   household sequence, records, founding and villager keys in one WAL batch
   without new split fields. Before publication recover old image. Cancellation
   after publication keeps split family, eligible as whole next time.
4. **Reserve:** parent `founding` stores ground `destination` and `household`
   key. Protect loaded buildable site outside radius against towns, expeditions
   and structures. Pay for three Spanish houses and plaza. Existing ledger owns
   stages, work and advance watermark. Outpost is not civil; parent cannot use beds.

Admission surveys one loaded outpost candidate per planning pass. It starts at
the four compass points `radius + 40` blocks from the parent, then alternates
eight-block lateral offsets along each face of that ring. Each face walks its
half-open side, so one sweep visits every ring column, and the four corners
exactly once. Candidate faces use a dedicated survey position per settlement,
independent of autonomous site search, journaled and checkpointed as its own
`founding/<id>` side row: a restart continues the sweep instead of repeating
it, and a refusal moves no civil record. A steep
compass point does not permanently exclude neighbouring legal ground; the same
territory, forest provenance, overlap, support and paid-preparation checks apply.
Neither a completed church nor a fortress is a founding prerequisite.

An outpost's preparation walks its own bounded claim from the future plaza's
western storage apron to each authored entrance, not the parent's street lattice.
The corridor is bounded by the reserved volume in all three axes: its floor and
its cleared head must stay between the claim's floor and ceiling, so a walk that
descends below the claim is not access.
All seven supported west-side columns seed the graph; blocking one after
admission leaves the other approach columns available. If the entire apron or every
route is obstructed, unstarted sites wait for access rather than clear a
protected obstruction or cancel the household's expedition.
This loaded-ground graph is transient and grants no civil territory: it uses
the parent's actual record for forest provenance, retained edits and planted
tree protection. The ordinary preparation manifest contains its corridor and
lot clearing, and the existing executor credits felled logs to physical parent
storage. Every outpost lot needs a proven route, even when tree-free; no chunk
load, radius change, free clearing or alternate loot path is part of the proof.

After all four physical structures are committed and validate, one native
tick prepares and publishes the parent, daughter, reissued daughter building
IDs, transferred structure-ledger ownership, unchanged resident bodies and
inventories, household membership, and cleared expedition. The daughter shares
the original owner and therefore inherits committed culture. Its anchor is the
actual outpost plaza bell. No teleport, inventory copy or free block paste is
part of handover. The native daughter audit supplies chronicle lineage and
names the household; `settlement_founding_admitted` records the admitted
household's id, origin, members, adults and destination. `settlement_birth`
names the origin of the household the child joined, and the offline census
lists each settlement's households with origin, stored members and adults.

Recovery rejects invalid or overlapping persisted claims. Losing the selected
household or moving it elsewhere cancels its active expedition; an interrupted
handover must recover either the entire old image or the entire new image.
Old checkpoint and WAL rows decode missing `founding` as `None`. Once a world
contains this new field, downgrade to a binary whose row schema denies it is
unsupported; restore the matching pre-upgrade world backup instead.

**Resident travel**

- Short `LandRandomPos` strolls reject water at standing feet. Work/POI routes
  allow wading and floating with `WATER` malus 8.0 (80 vs cardinal 10). Prefer
  dry well rims but allow necessary crossings. Swimming, fords, collision and
  escape stay unchanged; this does not rescue trapped residents.
- MEET follows `SetWalkTargetFromBlockMemory`: stop within Manhattan six of
  bell on supported dry ground. Immersed residents use shore route. Enforce at
  admission and during committed motion even between decisions. Other goals
  retain their tolerances.
- Bound horizontal steps by remaining waypoint distance. Keep a lower target
  until vertical arrival, stopping horizontally at center to prevent reversing
  in midair or returning to ledge. Keep route, arrival, gravity, jump and impulses.
