# Construction and buildings

- [Order construction](#owner-build-requests) to have Builders spend settlement stock.
- [Certify](#certification-commands) existing blocks, or see [natural work zones](#natural-zones-and-radius).
- Related: [jobs](jobs.md), [menus](menus.md), [breeding](breeding.md), [settlement architecture](../architecture/settlements.md).

Runtime bills use project handles or the joint active bill; returns use a Builder UUID.
Queue-fixture stamping and plain-text failure diagnostics are test-only.

## Blueprint files

Krasnokamen owns the JSON templates in `crates/mc-core/assets/blueprints/`. The embedded catalog has 21 blueprints, one per building kind (`id` is the `/settlement build` argument):

| Category | Blueprints | Levels |
|---|---|---|
| Housing | `house` | 1–3 |
| Storage | `storage` | 1–2 |
| Production | `farm`, `mason` (the Builder hut), `lumber_camp`, `mine` | 1–2 |
| Production, owner-ordered workshops | `armorer`, `butcher`, `cartographer`, `cleric`, `fisherman`, `fletcher`, `leatherworker`, `librarian`, `toolsmith`, `weaponsmith` | 1–2 |
| Production, shepherd | `shepherd` | 1 |
| Military | `barracks` | 1–3 |
| Fortification | `wall`, `watch_tower`, `gate` | 1–3 |

The ten workshops add one claimable vanilla job site per level, in table order:
blast furnace, smoker, cartography table, brewing stand, barrel, fletching table,
cauldron, lectern, smithing table, grindstone. **Stock the block or its ingredients**
(e.g. iron, flint, books, blaze rod); workers do not supply every input.
Gates add one door per level between four pillars. Level 3 builds a 13 × 6 wall,
10-high tower or 6-bed barracks. [Certificates](#certificate-requirements) can
reach level 3 even without a blueprint upgrade.

**JSON contract:**

- `id`, `kind`, `palette` (character → block state, e.g. `loom[facing=north]`),
  `levels`. Each level has `cert` dimensions and `entrance` offset `[x, y, z]`,
  then bottom-up `layers` of Z rows of X characters. `.` means air.
- Supply a complete picture. The loader derives placements, removals, materials
  and rotations. Preserve every earlier inventory block (including furnaces,
  barrels and chests) in the same state: the loader rejects removal or replacement,
  since Builders cannot overwrite stocked containers.
- Maximum placement: 13 × 11 × 11. The long wall runs along the road; lots
  extend at most 11 blocks back. Origin = minimum corner of the rotated maximum
  footprint over all levels; floor replaces the surface at origin Y. Upgrades
  keep origin, foundation and rotation. `cert` rotates in that frame and may
  be smaller than placement. Farm certification includes shed and field.

| Authoring command | Result |
|---|---|
| `tools/blueprints.py check` | Structural check. **Rust blueprint tests** check level certification. |
| `tools/blueprints.py materials [id ...]` | Estimate only. Fractional recipes cannot prove funding for whole craft batches. |
| `tools/blueprints.py preview [id ...]` | PNG previews. |

## Planning and streets

**Keep anchor, storage and worksite chunks loaded.** Only certified storage
and the bootstrap container supply construction, not player inventories.

**Founding chest.** Player founding grants one empty chest if lifetime grants
are below current settlements owned across dimensions, including the new one.
Beside the anchor, require support, headroom, placement permission and no
adjacent or underlying container. Otherwise founding succeeds without spending
the grant: certify storage yourself or use the grant at a later founding.
No console grant; never adopt or empty existing containers. Removal, breakage
and restart do not reduce counts. The global registry persists `settlement_chest/<uuid>`
native rows and absolute `StarterChestGranted` WAL images.

**Admission order.** Every 20 ticks the planner considers one active settlement.

1. Up to **8 active projects** and **8 pending owner orders**. Never preempt
   active work, even before its first cell. Try pending orders in submission
   order; a blocked site or missing stock can let a later funded order through.
   Any pending order blocks unrelated autonomous starts, including housing.
2. A waiting order can fund its own prerequisite furnace for iron or shears
   with raw iron, fuel and furnace materials. No unrelated furnace. If no order
   is funded and the first Farm L1 is at the head, a free Builder can clear
   one meadow at a time for its missing wheat seeds. The Farm keeps its place
   in the queue. An existing expedition can hand over a completed outpost or
   cancel if it loses its eligible household. New expeditions and outpost
   structures wait.
3. With no pending orders, prioritize extra storage under [D54](#receiving-capacity).
   Otherwise try missing kinds: storage → housing if certified capacity is below
   population → farm → lumber camp → mine → Builder hut (`mason`) → barracks
   (6 residents) → tower (8) → `spanish_church` (Spanish owner cohort, Cleric).
   Natural mines and lumber zones do not count as built. Skip unfunded or
   unsuitable sites. Shepherd and the ten workshops require owner orders, as
   do single wall sections and gates (`/settlement build wall|gate`).
   [Automatic perimeter](#perimeter-gates-and-well) starts at 10 residents.
4. A fundable cultural house on a legal lot also qualifies when paired roofed
   beds ≤ population. Use the allocator's completed physical POI index, not
   certificate levels. `house` and `spanish_house` give 1/2/3 beds at levels
   1/2/3. Growth needs a physically suitable spare bed.
5. A missing source or unfunded priority bill does not block funded alternatives.
   Protect its staffed extraction worker from autonomous recruitment. Optional
   streets wait if priority extraction has a certified simulated work point,
   even unclaimed. No such source, no street hold. Explicit owner work keeps
   its active-bill gathering rules.

**Autonomous upgrades.** After bounded lot search, lack of a new lot need not
block an upgrade inside a reserved footprint. Require an idle planner (no active
project), eligible blueprint-built certificate, a Builder without borrowing an
extraction worker, and the **whole chosen bill already stocked**, net of other
promises, including species, bed colour and crafted items. Crafting at haul is
not a funding promise. Workshops requiring iron or flint are not on this list.

When `roofed_beds <= residents` and no House project is active, reserve the
priority level-1 House bill against non-house upgrades only. For **each item
the upgrade needs**, require `upgrade + other active shares + House share <= stock`.
An unrelated missing bed cannot block it. New buildings can spend the reserve;
house upgrades add beds and remain the fallback. A spare roofed bed ends the reserve.

### Receiving capacity

**Owner D54:** after the first storehouse completes, if fewer than ¼ of physical
deposit slots are empty, prioritize another storehouse over other autonomous
work, never over owner orders. Only one active or pending
storehouse at a time; no count cap beyond territory and legal lots. Use the
executor's deduplicated physical source images and container limit. The first
cultural store keeps normal admission and fallback. Additional Spanish storage
uses the wood/cobblestone `storage` warehouse, not another calcite plaza.

- Sort the extra store's bill by resource name, not protocol ID, before species
  selection and joint funding. Sort the selected haul by concrete resource
  name too. Consuming a small owed stack
  may free a recipe output slot. Keep one-pass packing, reservations, capacity
  checks and atomic commits. Hauling still follows terrain clearing.
- During the normal sweep, prove room for early drops: current empty bank slots
  plus minimum empty carry slots among eligible Builders must cover one per
  possible terrain/plant cut and two per retired crop. Include above-roof cuts
  from terrain heights. Never count future loans, fetching, fills, deposits,
  projected funding slots or partial-stack merges. Reject trees on lot or
  possible corridor: a registered crown can extend outside and yield random loot.
  Reuse the walk and tree-column answers; do not prepare each candidate.
- Credit bank first. Overflow soil stays in the bound Builder's native carry,
  journaled with the cut. Fill can spend it; return leftovers under the site's
  durable duty to the first storage with room, including the new warehouse.
  If both destinations are full, leave the block unchanged.
- Reconcile cumulative cut credits, consumed bill and native hauls' canonical
  recipe net inputs/outputs journaled before transfers, including zero-net
  intermediate kinds. Receipts are not custody or permission for unrelated edits.

### Trial and fixture rules

**Spain trials.** Skip cultural blueprints already active or completed in the
observed parent: a duplicate autonomous fortress could block housing. The
population-16 gift is one bounded manifest. Top up observed stacks first,
then use empty slots; later scheduled censuses deliver only the `run.json`
remainder as space opens. Initial and daughter fixtures require full delivery
before observation continues.

For long phase profiles use disk (omit `--scratch`). Capture console stdout and
diagnostic stderr separately before filtering: interleaved partial timing lines
can hide replies. Retain every raw byte. Command readers exclude timing and
item diagnostics. Count only Overworld laps: search logs the current tick,
completed native phase header the next tick.

**Native `civilization-seed-qa`:**

- Pin a client exposing cursor arguments in `mcp-schema`. Loader uses its actual
  Java catalog. Page `minecraft_list_entities` by 16 within 128 blocks, all
  kinds, to fit MCP. Never substitute server counts or a partial baseline.
  First page freezes all received rows and metadata despite motion or packets.
  Require the same total on each page. Tokens are single-use, bound to census,
  context and query; a new census invalidates them.
- Only targeted newborn refresh uses type filtering. Require received baby
  metadata for that UUID, targeted screenshot and final checkpoint audit.
- Non-house captures: keep the interior look target. Choose one deterministic
  supported exterior stand from received perimeter geometry using the approach's
  dry walkability check. No midpoint shortcut, retries, door changes, teleports
  or relaxed ray checks. Missing support fails.
- Houses: approach the received entrance, use a closed door normally, wait for
  both halves open, retain exact-bed raycast and screenshot, then return to
  the original observer.

The deterministic adopted-village closure runs the native root tick, including renewable growth and block publication, rather than advancing only autonomy, settlements and brains. It still requires all four harvested source types, built storage and housing, certified natural worksites and a Builder; construction evidence is published plank placement rather than an undrained pending-write buffer. Closure is deterministic at tick 72,901 on the base tree; with the D123 cadence lane and the stock-only upgrade policy it closes at tick 26,573 (12,276 funding proofs, 542,572 recipe candidates: off-clock steps 47,189 / 17,085 / 1,825,275, cadence without the policy never closes and stops at 1.9M). The test is bounded at 80,000 ticks and never substitutes a shorter successful scenario. Instead of a wall-clock guard it checks a deterministic work budget on every tick: at most 30,000 full funding proofs and 1,900,000 recipe candidates over the run (the adopted village uses 12,276 and 542,572 with the cadence lane; about 20,000 and 870,000 on the base tree). Disabling the recipe index, dependency admission or the funding memo separately exceeds that budget. Timings belong to profiling runs, not to this test. This is fixture evidence, not server-capacity or graphical acceptance. Movement follows admitted navigation targets in this fixture; graphical movement remains the separate real-client gate.

### Streets and lot selection

**Read `/settlement layout`** for the plan, reachable and obstructed roads,
paving, lamps, building access and next street work. From the bell: 9 × 9 open
plaza, three-wide roads every 28 blocks on both axes, one-block verges and
back-to-back lots up to 11 deep. The first ring road runs inside the wall line
on its outer verge, 30 blocks out. All four inner blocks retain frontage.

**Lot selection:**

- Face entrances to roads. Reach frontage from the plaza on loaded ground;
  ordinary adjacent street columns differ by at most one block. Search within
  eight blocks of bell elevation, extending from reached columns by the walking
  step (up one, down three). Use that step from road to verge to floor too
  (owner, 2026-11-17). Funded work may clear natural forest on lot and corridor.
  Water, lava, steep slopes and unrelated obstructions can still cut access.
- Finish the cursor sweep before admitting anything. Minimize actual work
  (cuts + dry fills + liquid cells), then lava count, water count, origin
  distance to anchor, block position and rotation. Only materialize the winner.
  Restart if rechecked cost changes its ranking. A partial sweep holds the slot
  only once it has a legal lot; otherwise upgrades, meadow, fortification and
  streets can proceed. Admission changes no blocks.
- **Server-wide D42 budget:** two slices of 64 candidates per tick (128 lots
  total), shared across settlements, players and lumberjacks. Planner first.
  Autonomous passes resume their cursor. On ticks between four-tick construction
  admissions, step at most one unfinished holding walk server-wide, never
  spending the last slice. No admission, duty or cell on that step. Park a
  finished winner for that settlement's next 20-tick pass. An empty, finished
  or street-invalidated walk gets no stepping; a restart waits for that pass
  (review round 3 C1–C5; ~4800 frontages, ~76 stepping ticks).
- Next, one order turn gives a slice to a funded waiting settlement, round
  robin by ID. Rotate new buildings within each settlement after the last
  searched. An upgrade uses a slice even without a site search. Commands only
  check and queue: `Queued <blueprint>: waiting for a site`,
  `Queued <blueprint> L<n>: ready` or the funding reason. No survey, admission
  or withdrawal in the command. `Started <blueprint> construction.` comes on
  its turn. After restart, queued orders wait for the settlement's planner pass.
- Each village replanting proof uses one remaining slice for street walks and
  bounded lot checks. Share checks for identical footprints. Per housing
  blueprint, recheck the last free lot once with the future crown. If lost,
  check all lots affected at door, verge, footprint or lost frontage. If none
  is free now the crown takes nothing. Only if it takes a free lot, scan the
  crowned walk for another using a fair slice share. Continue on the next
  proof; success sets the next hint, exhaustion refuses. Never plant on a stale
  answer. With no slice or unfinished scan, keep the stump and retry next
  brain run. Scans live 64 ticks past last proof, longer than any villager
  brain period. Turns, hints and scans reset on restart.

### Terrain and liquids

**Terrain access (owner D7, D45 2026-11-19).** Inside territory, depth or
height alone does not reject a lot. Survey and execution share
`construction::preparation::terrain` and `construction_terrain.rs`.

- Search within eight blocks of floor, then eight-block bands (upper first)
  through `terrain::SPAN` (112 more rows, at most 120 each side of bell
  elevation). Stay in the territory sphere (`SurfaceUnavailable` beyond).
  Reserved volumes: ≤64 × 64 footprint, ≤256 high (`MAX_BLUEPRINT_RESERVED_HEIGHT`).
  Outside territory, including founding, keep the eight-block band and
  four-block foundation limit. A deeper fill column extending outside is
  `HeightVariance`; an outside hillside cut is `CutBeyondEnvelope`.
- Fills within the band and cuts within the authored roof keep the perimeter
  rule without additional planning. Deeper fills or higher cuts require
  reachable stands. Walk from outside the door via `allocator::walk_edge`
  (up one, down three). A dry lava-safe stand outside other sites serves cells
  within `REACH` (11.7 blocks after arrival tolerance), excluding body and
  support. Use persistent stands outside the footprint or on ground that stays.
- For other cells find a ramp by bounded DFS (1024 nodes, 48 roots, actual
  route proof to root). Its head cells lead their stage; other cells retain
  normal order. No access, e.g. a narrow sealed shaft, gives `TerrainNoAccess`.
  Walk ≤4096 nodes. Charge `construction_terrain::plan` work proportional to
  terrain cells as `Cost::units` against site budget.
- Fill ramps descend one step at a time. Place real non-falling dirt supports
  from above, leave four passable head cells, then climb back filling **only
  below feet** (`terrain::serves`). Cut ramps ascend through heads cut top-down;
  retreat cutting at or above feet. Gravity blocks above the head refuse.
- Count every cut and fill. Include excavatable soil, stone, sand, gravel and
  clay above the roof; extend reservation and fluid shell to highest cut.
  Fluid in the cut volume through that height gives `LiquidInWork`. Ore, containers
  and uncreditable obstructions refuse excavation (`CutBeyondEnvelope`). Never
  clear unloaded or unsuitable sites, protected paths, farmland or containers.
  See the [detour rule](#path-detours) for village soil. A natural zone reserves
  its columns without building setback; reject intersection with any preparation
  volume, including foundations down to lowest ground.
- Admit against the authored bill. A foundation shortfall waits on the active
  project (`collecting_material`), using normal gathering, crafting and carrying.
  Reserve the building's whole crafting chain first. Spend remaining filler
  top-down in preference order: dirt, coarse dirt, rooted dirt, podzol,
  cobblestone, stone. Never use sand or gravel.

**Liquids (owner D10/D21):**

| Survey condition | Result |
|---|---|
| Water or lava in the one-cell shell around work | `LavaShell` |
| Fluid in door or verge column | `LiquidAccess` |
| Waterlogged block, bubble column or fluid at an authored floor cell | `LiquidInWork` |
| Actual fluid below floor or on an unfloored floor row | One paid fill per cell, never also dry fill. At most eight liquid rows, 1024 cells (`LiquidBeyondBound`). Shipped maximum 121 × 8 = 968; a valid 13 × 11 template can exceed it. |
| Open bowl | `LiquidOpenShell`. Require solid ground under every interior support. From deepest support through highest fluid the one-cell ring must contain no air, replaceable blocks, fluid or trees the plan fells. |
| Both water and lava | `MixedLiquids`: hardening is outside the bill. |
| Flammable ring beside lava | `CombustibleShell` |
| Player-attributed cell outside territory, even fluid | `ProtectedObstruction` |

Source fills lead in `liquid`, top-down per column, before any air cut.
Keep other fill order and charge each cell once. Before debit:

- Flowing or falling lava waits as `lava_draining`, never written. Wake an
  orphaned flow once per waiting neighbourhood; a position index finds an
  outstanding tick without scanning the queue. Air writes beside lava (six
  neighbours) wait as `lava_neighbour`. Name waits from plan-entry state.
  Water writes immediately.
- Keep support, feet and head rows and all four horizontal neighbours lava-free.
  Re-prove the recorded x/z ring and supports every advance. An opened ring,
  missing support, unsafe remaining supply or outside player attribution gives
  `Blocked` without changing stock, paid cells or cursor or storing a stale
  pause. Recovery of explicit owner pauses rechecks paid cells too; refusal
  preserves the pause.

**Cut accounting.** Work top-down so remaining ground stays supported and
the Builder descends at most one block per unit. Manifest order is tested,
not falling-block physics. Credit actual mined drops before editing in the
same transaction as debit (`villager::mining`: stone → cobblestone, grass block
→ dirt, ore → raw item). This mapping does **not** admit ore excavation, even
inside authored levels. Credit swaps inside territory under D27. No fitting
destination means no cut. Fluid reaching a cut anywhere or player edits outside
territory give `Blocked`; cancel or clear the obstruction to resume.

**When no building or upgrade starts:**

1. With no Farmer workshop and fewer than 12 wheat seeds for the first Farm,
   clear the nearest eligible 16 × 16 meadow within 48 blocks of bell, outside
   buildings and containers. Require ≥8 short/tall grass, fern or large fern.
   Free Builder time can do this even during priority extraction, without
   recruiting that worker. Vanilla loot goes to storage (seed chance 1/8);
   several clearings may be needed.
   For the first Farm at the head of the queue, open the wheat seed card
   in **Projects**. It distinguishes a pending search, a missing Builder or
   project slot, and a crew clearing grass. If the last search found no
   suitable meadow, put the missing seeds in settlement storage.
2. If no window qualifies or stock suffices, prioritize [fortification](#perimeter-gates-and-well)
   from 10 residents, then optional streets.
3. Pave reachable stretches serving standing buildings and passable gates:
   clear replaceable plants and turn natural soil to dirt path free. Leave
   stone and sand. Lamps along the street and at crossings each cost two
   fences and a torch. At the east and south gates the post stands on the
   inside corner, clear of the wall; ring-street posts stand on the inner
   verge and the bell crossing keeps a diagonal pair of plaza lamps. Removing
   a paid lamp's cells queues a repair on its original structure, charging only
   the missing saved-species pieces. Finished free paving allows later paving
   and lamps on newly accessible ground. The structure ledger protects
   active work, standing buildings and paid features.

### Property and tree protection

**Village property ([owner D27 p.4, 2026-11-18](OWNER_DECISIONS.md#village-property-inside-the-territory--owner-d27-p4-2026-11-18)).**
Check each modified cell against the **working settlement's** sphere
(`SettlementRecord::contains`, anchor and `radius`). Daughter founding sites
and corridor, crown or fill cells beyond the sphere retain outside protection.

| Inside | Outside |
|---|---|
| Player logs, leaves, saplings, excavatable ground and fluid are village property. Survey, ground discovery, footing, planning, upgrades, field/path re-lay, liquid recovery and stall watch ignore history, attribution, persistence, live-player veto and generator evidence for those cells. Credit actual drops. | Require deterministic natural forest from this world's generator and no retained player edit. Imported Anvil or missing generator provenance is protected. Natural leaf `distance` may evolve. |
| Street ground and headroom ignore player history. A player's log is village forest; an unattributed street tree still needs generator evidence, requested on a cold walk. | Player edits and persistent leaves give `ProtectedObstruction`. Native and vanilla player placement mark leaves `persistent=true`; decay and distance changes cannot clear it. With history off, a live player within 32 horizontal blocks vetoes clearing. |

Both sides retain registered planting protection, block-entity refusals, liquid
rules, setbacks and terrain limits. Off-tick regeneration caches only tree
evidence (64 MiB). World close waits at most for the current generation chunk,
then releases the store.

**Registered trees (D7/D10, N5):**

- Persist lumberjack sapling positions across restart. Keep future crown halos
  outside held sites and access corridors. Overlapping off-lot saplings give
  `PlantingProvenance` until grown; check grown crowns per cell. A paid new
  lot may clear its exact registered sapling or a needed grown tree, including
  connected trunk and attached nonpersistent crown beyond the footprint.
- Scan non-stripped tree logs only. Stripped logs, wood blocks, stems and
  hyphae are foreign. Connectivity includes acacia's upward diagonal steps
  within four horizontal blocks and 64 height. A log neighbour beyond that
  envelope or a second trunk on soil or solid non-log/non-leaf support makes
  the component ambiguous; never truncate it. Foreign logs protect leaves
  within six face-adjacent steps. Missing neighbourhood evidence keeps the tree.
- For registered felling, logs outside the root column (lateral step, treehouse,
  beam) protect the entire component even without history. Use per-cell
  worldgen evidence for sideways-grown vanilla trees. A step across both
  horizontal axes stays foreign: server saplings grow straight
  (`crates/mc-world/src/plant_rules_26_1_2.rs`); worldgen rejects
  `fancy_trunk_placer` (`crates/mc-worldgen/src/vanilla_features_tests.rs`).
  Do not merge separate soil-rooted trunks. Outside territory, a retained
  player log anywhere, even the root, makes the whole component ambiguous.
  Ambiguous grown foliage gives `AmbiguousFoliage`.
- Other unambiguous registered components may share leaf support. Mark a
  tree needed only from certified lot, corridor or upgrade cells within six
  blocks of its logs. Sort needed roots; never expand transitively. Fell whole
  needed trees within their own `root ± 4` crown boxes and connected logs.
  Keep leaves still supported by an unneeded neighbour. Mixed natural and
  registered groves still refuse on the natural tree.
- One immutable selection scan shares each overlapping root proof across
  candidates and materialization through connected log top + 12. No proof
  for disjoint halos, cross-tick cache or executor volume scan.
- Upgrade work-diff trees and saplings use the same fence (owner D18,
  2026-11-17). Fell a touched registered root whole and conserve drops.
  Protected halos refuse everywhere. Outside territory, history, persistence
  and live-player checks precede authored-state exemptions. Unknown/imported
  generator evidence still refuses.
- **Executor identity (N6, outside only):** before debit a log must still
  match regeneration or a registered root's column and height bound. Leaf
  persistence already guards leaves. Missing evidence waits as `Unloaded`.
  Stall watch uses the same predicate (`protected_tree_in_preparation`,
  cancel/requeue). Never retire roots cell by cell.

**Upgrade placement (D7 §2.4, D27).** Before admission inspect placements,
not `removals` or `cuts`: their air targets keep D18/F3 clearance, provenance
and drop rules. Compare **raw block identity**, not state ID, so open doors,
connected fences and lit furnaces still match.

1. Replay committed records for this settlement, blueprint and site in creation
   revision order (structure handle), last write per position wins. Each level
   holds only its diff. Ignore `Cancelled`; committed records are never pruned.
   Read current commits, including recovery or `reopen_emptied` rewrites.
   Last-change revisions can move together on repair or founding transfer.
2. Accept air (including earlier planned clears) or the prior build's block.
   At origin Y allow the same floor-replaceable surface as new construction:
   no block entity, no retained player edit where history applies.
3. **Never clear block entities**, including chests, furnaces and barrels.
   Inside territory clear other divergent blocks first, credit once, no extra
   charge. Outside, even clearable natural divergence refuses as
   `PreviousBuildDiverged` before receipt, debit or write. Name the cell in
   player message and owner status; emit `settlement_construction_order_refused`
   once per distinct reason. Autonomous planning tries the next funded upgrade.

**Accepted risk (owner).** History defaults on in `core` and `mc-edge`,
retaining 200,000 records / 30 days. Outside territory, disabled or expired
`/co` history can leave player ground (including foundation), identical natural
or authored replacements, or a log in or attached to a registered trunk
without a distinct soil root indistinguishable from eligible blocks. Unlogged
operator `persistent=false` leaves may clear too. Conserve drops. This is not
proof of authorship and never exempts a retained player log. The non-tree
build write itself checks block entities, not history; apply the separate
admission and destructive-commit rules below.

**Access corridors (owner D7, 2026-11-17; D44).** Site checks, footing,
preparation, loot and stall watch share permission. Admission changes neither
blocks nor registrations. Inside territory forecast through needed registered
crowns. Trunk or headroom conflicts (up to two above ground) mark the whole
tree for felling and storage credit; higher crowns alone do not. Outside-lot
access beyond territory keeps future-crown protection unless part of the
selected tree. An empty lot still needs access. Unrelated trees inside the
walk's rectangular envelope are not work and do not veto it. Ordinary forest
retirement removes registration in a journaled revision only once the trunk
column is loaded and empty, never mid-cut.

**Provenance lifetime outside territory (PrepLifecycle §2.3, owner D27/D28):**

1. Record the survey's block-log boundary. Before destroying any block by
   digging, plant clearing or replacement, refuse retained player edits.
   Changed cells also need continuous coverage since survey and must pass
   forestry/history vetoes. Covered unprotected natural drift may proceed.
2. On eviction or capture-off restart, re-survey all remaining destructive
   work outside territory, not just this portion. For each coordinate compare
   first unprocessed occurrence to live identity, later ones to prior planned
   results (e.g. cut then fill). Exclude completed cells. A mismatch under
   lapsed coverage or retained player edit gives `Blocked` before cuts or
   credits. Leave admission, world, inventory and cursor untouched; no stale
   pause. Otherwise renew admission, keeping the stored one while capture is off.
3. Stall recovery cancels/requeues unpaid work; paid work waits for attribution
   to expire. With `[block_log] retention_days = 0` this may be **indefinite**.
   After the first stall report tell the owner once per episode:
   `<blueprint> is waiting: a player's block at x y z outside the village is in the way.`
   Count only accepted queue delivery. Retry after login or showing chat,
   even without progress; also notify if the refusal appears later.
4. **Accepted residual (Main, 2026-11-18), identical identity only:** an
   evicted edit matching the surveyed block (sand for sand) cannot be seen
   on re-admission. Capture-off surveys retain the risks above.

### Preparation ledger

`liquid` → `saplings` → `trees` → `cut` → `fill` →
`build` → derived `repair`. Skip empty portions. Persist ordered expected-before
raw identities and registered roots; certificates simulate earlier overlapping
portions. Check every remaining cell just before work, including after restart.
Never rebill completed work or rewrite its original evidence.

- Within territory re-derive changed cells from live blocks. Commit canonical
  loot, payment, block writes and cursor together. No partial custody on full
  storage, non-empty containers or fluid refusal. Air clears credit nothing.
  Unchanged foundation placement keeps its bill, with no ground income or
  air-cut fluid check.
- Under placement, credit non-terrain once even after changes. Never credit
  `excavatable` soil, stone, sand, gravel, clay or managed village soil under
  placement, even after substitution. Air-target cuts retain one credit.
  Waterlogged blocks use ordinary drops; actual water/lava alone are liquid
  fill. Never credit a container being replaced or either half of its paired
  chest. Without another fitting recipient, refuse before payment/publication.
- Demolition uses the acting Builder and lowest suitable ordinary implicit
  extraction-tool tier, no Silk Touch or Fortune. Use canonical tables even
  for snow and layers. Glass may yield nothing. Empty `this` predicates see
  the actor; unsupported non-empty entity predicates stay unavailable.
- Recover completed `liquid`, `fill` and `build` cells for repair. Free soil
  retirement neither repairs free ground nor masks an earlier paid floor.
  Repair, truncate and reopen update stage plans, cell batches and certificates
  together via the ledger's marked per-record write API. Keep settlement
  admission images; generic plugin structures keep exact whole-box fencing.
- `footprint_changed` cancels and requeues unpaid preparation only in
  `saplings`, before any felling, with a remaining registered root no longer
  a sapling and the order's queue slot retained (no newer pending order taking
  it). Fresh selection must certify the grown tree. Natural decay, foreign
  edits, started felling or later stages re-snapshot and resume the same
  structure subject to the checks above. Never displace active work.

**Replanting.** Preview loaded streets and lots excluding the proposed crown.
Skip towns whose territory and outpost claims are horizontally disjoint.
Allow different routes and lots, but preserve access to reachable standing
buildings and one feasible lot per previously feasible housing blueprint,
regardless of stock. Unused streets or unrelated pending forest evidence need
not block a proved lot. Refuse if unknown evidence prevents proof. No changes
to blocks, stock, durable reservations, existing trees or their protections.

**Clearing stands and drops:**

- Work selected tree cells one at a time, including needed parts outside lot
  and corridor. Approach within four blocks of each column's footing. Choose
  a dry open stand supporting the whole body, not a fence or wall post. On
  uneven ground walk to a valid stand; without one use the perimeter. Already-air
  clears keep column footing so decay cannot lose a target.
- Credit logs and tool-free forced leaf loot (chance of saplings, sticks and
  apples) atomically before removal. Full storage leaves the block. Unselected
  leaves decay normally.
- Grass and other non-tree clears use ordinary 12-block perimeter reach; Builders
  may stand on infrastructure such as meadows. Surface plants cleared for
  buildings or streets yield tool-free vanilla loot, including short grass
  seeds (1/8). Store it, spilling excess at the cell. After preparation return
  to normal footprint and perimeter rules.

### Perimeter, gates and well

At **10 residents** Builders use project slots and real stock for plan work,
not blueprint certification. Meadow for first Farm seeds precedes fortification;
fortification precedes streets. Skip unfunded candidates. The planner checks
standing blocks each pass, not a saved wall checklist, stopping at the first
fundable project. Priority extraction and running work can defer starts.

1. **Well:** first corner level within one block and free of buildings and
   containers, NW → NE → SW (SE has a crossing lamp; a well built after the
   streets skips the northwest opposite plaza lamp if it stands). Place a one-high 3 × 3
   rim for eight cobblestone on solid, suitable ground. The centre starts
   without a free water source. Rain or a manual pour fills it; a roof
   intercepts later rain. Emptying the basin or leaving it partly filled
   does not start a second project or charge for another rim. Stand on the
   road beside it. A well on any corner suffices.
2. **Wall:** the flat ring has 240 columns, 30 blocks from the bell. A new
   front starts at a gate. If no complete gate is affordable, builders can
   first pay for one three-column abutment. Subsequent work extends standing
   masonry in whole columns, not isolated cheap stretches. The flat bill is
   748 cobblestone and four wooden doors. On slopes the lower stack rises
   high enough to overlap its higher neighbour by three blocks.
3. **Gaps and repairs:** check the whole stack and a reachable Builder stand
   before charging for it. Blocked columns can be bypassed outward, at the
   nearest depth that clears every bend column and a one-column buffer around
   registered buildings, if both ends join and the interior arm columns are
   clear. This encloses an occupied building instead of ending beside it.
   Keep existing player blocks and never enclose a paved road crossing. Water,
   cliffs, other structures or the territory edge can still prevent closure.
   If a flower, water or another structure appears after planning, builders
   wait rather than replace it. Removing the obstruction lets the same job
   continue without paying twice for finished work. A finished project keeps
   its reservation: repair missing original cells against that same project,
   charging only for missing materials.
4. **Crossings:** a seven-column gate follows the reached road. Pay for
   missing approaches, sill, jambs and lintel before hanging the door. A
   standing door does not prove that both flanks are intact. Later paving
   skips held stretches; lots and clearings respect walls and gates.
   No lots, lamps or outward frontage on `Wall` cells.

Two residual risks of planning the fortification before street work are recorded here, not fixed (review D123 wave 2, minor 7): with a staffed gatherer the wall can take all eight project slots — the 2026-11-24 gate read `Active projects: 8/8`, every slot a fortification project — and spend each new storage delivery before an unpaid priority bill, because `jointly_fundable` counts only active projects; a new house therefore waits behind the bounded wall list. That is a bounded housing delay, not a livelock, and an owner order still fences autonomous admission. An adopted village (`owner None`) has no separate rule and the wall is now reachable in its ordinary state with a staffed gatherer; `layout::column_cells` places the line over a path, and vanilla paths that cross the ring off-axis are untested.

## Builders and supplies

**Work shift:** ticks 2000–8999 with `mob_griefing` enabled. Every four ticks
choose a settlement. Each admission transfers materials **or** advances one
cell. Builders batch real loads, walk to site and wait for missing deliveries.

- Use living members from the population occupancy index, not the civil radius.
  Outpost Builders and carry remain visible outside it. Rebuild from native
  entity columns on recovery; no persisted roster.
- Autonomous starts require every active site staffed and a free native Builder
  or recruitable adult at the resulting project count. Prefer unemployed
  residents. Borrow eligible miners or lumberjacks only with one project,
  restoring their profession afterwards. Never recruit farmers, shepherds,
  soldiers, nitwits or traded villagers. Owner admission does not require
  a free Builder.
- Planning searches no routes. Exclude failed storage routes' residents from
  all projects for 1200 ticks (runtime only). Release an unreachable Builder.
  If binding tries residents and every storage route fails, withdraw the
  autonomous site opened that pass unbuilt (`settlement_site_withdrawn`).
  Never withdraw an owner order this way.
- For blueprint work keep the whole body outside the maximum future footprint,
  with next cell within **12 blocks** of feet. Target stands two cells outside.
  Keep a supported committed perimeter target while in reach; reselect only
  on invalid stand or failed route to avoid hillside reversals. No cancellation
  or refund; keep blocks and carry. Check certification at completion.

**Stalls.** Runtime watches include paused projects. Count work shifts, not
nights, except the unbound-day rule. Only real progress resets an episode.

| Trigger | Report and recovery |
|---|---|
| Three game work hours (3000 shift ticks) without a cell | WARN `settlement_construction_stalled` once: settlement, blueprint, origin, stage, counter, next cell, named `cause`. Release stalled Builder; choose last for 24,000 ticks. Rotation preserves project, pending order and stock. |
| Material stall | Include next item and quantity, carried quantity, canonical pickup, incumbent UUID, position, navigation state and last executor refusal including fetches. `recovery` names actual action (e.g. `builder_released`); `preparation` reports the protected-tree retry. |
| Protected tree during unpaid clearing | Cancel without cutting or changing paid stock. Includes outside player edits and managed trees outside the lot, not clearable needed trees. `PlantingProvenance` can leave an order pending without an alternate site. |
| Same cell and counter 3000 more shift ticks after recovery | `settlement_construction_recovery_failed` once: project, cell, `first_recovery`, current cause and recovery. `no_builder` and `project_paused` are not actions. Release unpaid work (`preparation_cancelled`), including free paving. Leave placed cells. |
| Unbound full game day of active planner time, no assignment observed | Release unconsumed autonomous work, even outside shift. Keep owner orders and paid sites. |
| Funded pending order without a site after ≥1 full frontage scan | WARN `settlement_construction_site_refused`: settlement, blueprint, frontage and examined counts, refusal checks and one position per check (protection, buildings, terrain, prepared bill). Repeat only for changed checks or a new order. No protection or FIFO exceptions. |

Never discard or preempt paid work. On unpaid cancellation requeue the owner
order if no newer pending order exists. Before replacement, record a return
duty for the released Builder's whole project load, including later stages.
Deliver to storage on a later pass. Return leftover loads on completion too.

### Path detours

[Owner decision](OWNER_DECISIONS.md#lots-and-terrain-inside-the-settlement--owner-2026-11-17), D8, P2-5:

1. Rebuild the network from roads, plaza, verges and walkable dirt paths
   connected from the bell by steps ≤1 block. Mount all active manifests:
   count planned detours, exclude paths awaiting retirement. Reserve full
   detour corridors against parallel lots.
2. Keep every remaining connected node and door reachable. Before retiring
   a needed path, build its detour outside lot and one-block clearance.
   No viable detour → `NoPathDetour`. Already disconnected remnants need none.
3. Pave supported natural soil free; never create pavement over dug-out ground.
   Raised fills consume stored dirt. Avoid protected player blocks
   (`ProtectedObstruction`), fluids, walls and certified buildings. Another
   certificate's one-block buffer protects paths, farmland and crops (`BuildingBuffer`).
4. Retire path and farmland to dirt without cost or drops. Clear wheat,
   carrots, potatoes, beetroots and flower crops with vanilla harvest credits
   (ripe produce plus seed, unripe seed return). Store or spill excess locally.

### Supplies and repair

**Supply shortages.** Staff missing extraction. If only the borrowed Builder
qualifies, return that worker to extraction until actual deliveries fund the
remaining bill. Keep the project. Lumberjacks seek its fixed wood family.

A partial lumber load triggers an early delivery only when it closes a funding gap. If the candidate or active remaining bill is already funded, normal harvesting continues instead of sending each newly cut log home while the planner waits for a legal site.

**Materials and recipes:**

- Choose a species (including oak) by stock sufficient for the whole bill.
  Fix species and bed colour in admitted cells. Reserve species-specific work
  before generic recipes in both proof and haul. Generic work can mix remaining
  species. Whole-batch surplus remains usable.
- Beds need three matching wool. Eligible workers shear adult sheep using
  real shears (two iron ingots). Iron demand is the larger of active remaining
  need and largest skipped autonomous candidate. Carry real ore and fuel to
  an owned ordinary furnace and return ingots to storage. Unemployed residents,
  shepherds and miners load it; other employed residents only return output.
- When needed and funded, Builders place a stored furnace or craft one from
  eight cobblestone in the store yard. Keep the highest standable surface
  within two blocks of chest level to exclude inaccessible roofs (seed 24:
  well roof five above plaza).
- **Stone only for active projects.** Count direct cells and whole batches
  for missing masonry, including intermediate stone bricks for stairs and
  walls. Deduct derivatives in stock, Builder carry and furnace pipeline.
  Tenders supply cobblestone and fuel, preferring coal/charcoal across town.
  Reserve direct items and projected grid inputs first. Count movable plain
  stacks only, never modelled twins. Pending/speculative bills neither request
  stone nor reserve fuel. Return uncooked leftovers on cancellation or missing
  fuel. An unreadable active bill delays stone, preserves normal fenced iron
  access and produces a rate-limited warning. Keep joint funding unchanged.
- Ordinary furnaces smelt. Builders use bounded recursive shaped/shapeless
  vanilla grid recipes (logs → planks → doors, wool + planks → beds), not
  smelting or stonecutting. Fetch and craft commit storage and carry together;
  insufficient inputs or space never partially debit.
- Hoe existing soil for free (Farm bills no dirt). Wheat costs seeds. Upper
  door halves and bed heads are free counterparts; double slabs cost two.
  No water creation for fields.

**Funding proofs and persistence:**

- Rebuild an immutable ordered recipe/ingredient index on every recipe or tag
  install. Boolean funding may reject dependencies lacking base stock. Cycles,
  depth boundary and custom-model inputs/outputs defer to ordinary proof.
  Keep quantities, slots, wood, surplus, capacity and work limits there, using
  derived counts and an exact slot undo journal.
- Memoize at most 16 Boolean and wood-reservation proofs combined. Compare
  probe kind, full ordered bill, slot and stack components by value and a
  strongly held recipe-index identity. Native calls run on the tick owner,
  not entity workers. Concurrent misses may duplicate work or vary eviction,
  never results. Restart empty.
- Derive the typed structure ledger from the canonical plugin domain.
  Invalidate on any domain write, mutable borrow, deletion or WAL replay.
  Persist only [per-record keys](../architecture/persistence.md#structure-ledger-keys)
  in journal and checkpoint, not the cache.

**Completion and repair:**

- Apply per-cell property and coverage rules, not a whole-footprint pause.
  Only unpaid grown saplings use `footprint_changed` for cancel/requeue.
  Never resume explicit owner pauses automatically.
- Solid replacements stay and preserve geometric certification. A bounded
  completion pass queues emptied paid cells (air or replaceable plants) into
  one final `repair` stage on the same structure. Reuse that stage for repeat
  breaks. Builders pay again; certify only after a clear pass.
- Upgrades inherit unchanged shell cells inside their own record box only.
  Use the same site's last committed write per cell, including species and
  colour. Current-level placements keep their own accounting. Earlier
  below-floor fill, detours and retired cells stay with earlier records;
  out-of-box repairs invalidate the saved ledger.
- Never repair crops (seed-24 gate 20261124T195404: a reopened 12-wheat_seeds repair stage no stock could fund held the only construction slot for 39 000 ticks and no House was admitted).
  Native farmers harvest/replant in one write. Player-emptied farmland is
  left to farming, which does not currently plant empty cells
  (`SETTLEMENT-HARVEST-REOPENS-FARM-REPAIR`).
- Upgrades need solid ground even in gaps between the building and its
  fields. If the plan leaves that ground untouched, **Projects** shows the
  missing floor's coordinates. The order keeps its place without spending
  materials. If the ground disappears after work begins, a fully paid site
  waits for inspection and frees the Builder. Restore the ground to finish;
  the village will not drain water or charge for the whole upgrade again.
- New Farm upgrades put the fence post on paid cobblestone and leave the
  stone path unplanted. Older Farms keep their paid work: builders no longer
  till soil under the post, but still restore damaged crop beds.
- Roads, meadows, lamps and furnace workstations have no certificate or
  recheck. Removing a settlement cancels its handle, leaving blocks and carry.

## Owner build requests

Chat build commands target the claimed settlement containing the player and require management rights there:

- `/settlement build <blueprint>` requests a new level-one blueprint.
- `/settlement build upgrade <buildingId>` requests an available blueprint upgrade by building ID; it is not the same as rechecking a certificate.
- `/settlement build cancel` cancels the first pending owner order, not active work. `/settlement build cancel <n>` cancels the n-th pending order (1-based); an absent index reports `No pending construction order #<n>.` The Projects status screen lists every pending order and its own waiting reason, so the queue can be inspected and trimmed without draining it.

**Projects** offers `Order: <blueprint>`, upgrades, **Status** and **Cancel
pending order**. [Menus](menus.md) check permission on a selected nearby
claimed settlement or owned fallback; standing inside is not required. Labels
fall back to authored IDs. Projects and Status show progress and unmet needs.

- Refused requests are not queued. Ninth pending order:
  `Construction queue is full: MAX_ORDERS=8.` Clearing the queue releases
  [autonomous planning](#planning-and-streets).
- Below eight active projects, admit at most one per planning pass. Prove
  the authored bill, including crafting, **jointly** with all active promises.
  Foundation dirt joins remaining costs and may wait for delivery. Admission
  spends nothing and places nothing.
- Active projects can advance together, each with its own bill, watch and
  bound Builder. Only that Builder advances it. Replace dead, reassigned or
  absent Builders and return loads to that project's account.
- Upgrade orders lock the confirmed level and bill. Next request follows
  the highest completed, active or queued level. If a prerequisite is cancelled,
  dependents wait and name the missing level. Cancel them and reorder to
  change the chain. Missing building or undefined level: drop the invalid
  order and notify the online owner.
- `wall` and `gate` each order one blueprint structure, not certification or
  automatic [perimeter](#perimeter-gates-and-well) work.

## Certification commands

Certification inspects loaded blocks without placing them or charging materials. Certify and list select the settlement containing the player, choosing the nearest anchor and then lowest ID if radii overlap. Certification requires management rights in a claimed settlement; certificate upgrades address a building globally and require management permission for its settlement.

- `/settlement building certify <kind>` discovers and certifies the room or open work area at your position. The certification dialog's **Check here** shows every requirement before committing.
- Operators (level 2+) additionally have an explicit-bounds administration/fixture command: `/settlement building certify <kind> <x1> <y1> <z1> <x2> <y2> <z2>`. Ordinary owners cannot use coordinates; this branch is not offered in their completion tree.
- `/settlement building upgrade <id>` checks the existing bounds for the next certificate level, up to 3; build the extra blocks first. This does not order Builder work.
- `/settlement building list` shows IDs, kinds, levels and bounds.

**Bounds:** loaded and inside the settlement, ≤64 per axis, ≤32,768 blocks;
≤1,024 buildings per settlement. Same kind and exact bounds return the same
certificate. Enclosing bounds refresh or expand it without changing ID or level.
Reject other overlaps except during generated-village adoption.

**Adoption only:** a generated piece can share exact bounds between one House
and one profession workshop. Owners, operators and Builders cannot create
this overlap. Require ≥32 solid cells plus function: paired beds and door for
a House (at least one roofed pair, as for sleep and migration), a workstation
for a Workshop or a container for Storage. Generated eaves, ridge, doorway
and yard leave gaps, so adoption bypasses the ordinary envelope.
`/settlement building upgrade` and **Check here** still require it: an adopted
House keeps its certificate but fails upgrade and reports missing roof or floor.

Kinds are `house`, `storage`, `barracks`, `wall`, `tower`, `gate`, `mine`, `lumber_camp` and profession workshops: `armorer`, `butcher`, `cartographer`, `cleric`, `farmer`, `fisherman`, `fletcher`, `leatherworker`, `librarian`, `mason`, `builder`, `shepherd`, `toolsmith`, `weaponsmith`.

### Position-based bounds

Player discovery never takes corners. Exclude other certificates and refuse
overlap. Without relevant free blocks, show localized approach instructions.

- **House, Barracks, Tower:** enclose head-height air with solid blocks and
  doors (open counts). Include floor, outer walls and roof. Missing roof fails
  the checklist; open walls, unloaded cells or exceeded limits refuse discovery.
  Never combine adjacent rooms.
- **Storage, Workshops, Mine, LumberCamp:** use an enclosed room if present.
  Otherwise stand within four blocks of free matching containers/workstations.
  Bound player and blocks, add one horizontal border, supporting floor and
  at least four cells of workspace height. No invented walls or roof.
  Inspect real floor and work points. Existing same-kind open bounds containing
  the player stay fixed on reinspection.
- **Open floor:** first collision-bearing block in eight cells strictly below
  feet. An upper slab over air counts. Bottom slab or carpet in the feet cell
  uses the underlying floor; bottom slab over air fails.
- **Wall:** stand within two blocks of base. Follow the nearest continuous
  straight wall on its longer cardinal axis, including support and column tops.
- **Gate:** stand within four blocks of door. Follow connected collision frame
  above floor, within four horizontal blocks of door and eight high. Refuse
  oversize frames rather than truncate. Native geometry checks still apply.

## Certificate requirements

| Requirement | Level 1 | Level 2 | Level 3 |
|---|---:|---:|---:|
| Footprint area, except wall | 9 | 16 | 25 |
| Inclusive height, except wall and tower | 4 | 4 | 4 |
| House beds | 1 | 2 | 3 |
| Barracks beds | 2 | 4 | 6 |
| Storage containers | 1 | 2 | 3 |
| Workshop, mine or camp workstations and job slots | 1 | 2 | 3 |
| Wall length × height | 5 × 3 | 9 × 4 | 13 × 5 |
| Tower height | 6 | 8 | 10 |
| Gate doors | 1 | 2 | 3 |

- Require collision-bearing floor throughout, except Mine (digging zone).
  House, Barracks and Tower need a full top-plane roof and closed collision
  perimeter between floor and roof. House and Barracks also require paired
  beds and a door. [Breeding](breeding.md) checks beds separately.
- Wall: continuous collision-bearing vertical plane along the longer axis
  at the minimum perpendicular coordinate. Gate: doors and four solid corners
  spanning the height.
- Workshops, mines and camps: first 1/2/3 distinct matching points in coordinate
  order supply [job slots](jobs.md). Destruction releases a slot; unload alone
  does not. During job search a missing point can move to an unlisted matching
  vanilla job block or barrel in the same bounds. Re-certify moved crafting tables.
- Storage: up to 64 chests, trapped chests or barrels. Barracks: two [soldier
  slots](army.md) per level.

## Natural zones and radius

`/settlement info` shows radius. It never shrinks below creation or later
growth: allow four blocks per resident (30 → 120), capped at 256. The whole
rotated building and foundation must fit. If no eligible lot remains inside
the radius and scouting finds a suitable lot one street module farther out,
**Settings** offers expansion by 28 blocks, up to 256. Confirming checks the
site again. Unloaded land does not count as exhausted. Autonomous villages
can accept this expansion themselves. Population and generated village size
can still increase the radius independently.

**Generated-village adoption** can certify a level-1 natural zone with one
open entrance and one job slot, no workstation or chest. Require loaded,
nonoverlapping bounds within radius. Resources are finite. Upgrades require
ordinary geometry and workstation.

- **Lumber:** ≥4 logs; avoid generated pieces' horizontal footprints.
- **Mine:** ≥32 stone or ore blocks, ≥5 × 5 area and ≥2 blocks below entrance.
  Founding probes use 15 × 15 with entrance on west edge near a Z edge.
  Depth follows supported entrance height. Minimum geometry does not assure
  supplies.
- **Quarry:** certificate floor 14 below entrance, top at ground. Actual
  `mining::operational_bounds` extends the floor through the settlement sphere
  (clamped four blocks above the world floor) and still reaches the surface.
  Reject overlapping generated
  pieces even below the certificate; pieces wholly above quarry top are out
  of reach (`mining.rs`). Reserve built pieces before adoption too. Roads
  may cross; they never certify. `safe()`/`natural()` limit cuts to natural
  blocks, not by depth. Visible excavation between houses is intentional.

Probe outward over saved radius on loaded terrain, ≤4 candidates per 20-tick
pass. Drop a nonresident entrance chunk immediately. If resident but not
simulated, wait up to 3200 ticks of candidate age. Empty mine probes log the
cause: `no open entrance`, `first cut unsafe`, generated piece in quarry,
inactive entrance chunk, no eligible resident or no stock route. Refused
zones log bounds and missing requirements.
