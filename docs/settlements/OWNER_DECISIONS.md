# Settlement war, mount and equipment decisions

**Owner decisions, not proof of implementation.** Settlement war declarations,
state, windows, grace timers, mounts and charge are design targets. The
[army](army.md) fights on foot with native melee; orders are `follow`, `guard`,
`patrol` and `return`. [Saddle and hay block recipes](production.md#startup-work-recipes)
are implemented.

## War

- Declared by the settlement's charter holder with a committed declaration and a delivered reason.
- Grace before damage: 72,000 simulation ticks.
- Windows: at most 8, each at most 72,000 ticks long, at least 12,000 ticks apart, absolute `[start, end)`.
- Targets: at most 8 lawful targets. A record is at most 4,096 UTF-8 bytes.
- Private, neutral and unknown targets are refused. After peace or revoke, no new damage commits.
- Victory only by a committed peace or surrender with a recorded outcome. Holding points never wins; a window that expires without an outcome stops its effects and has no winner.
- Contribution is voluntary only, by a real inventory transfer; nothing is taken automatically.
- Victory grants no separate right to breach or salvage.
- Logging out gives no immunity in a lawful conflict already admitted in the current window; no new offline targets are added.

## Mounts

- The horse is the combat mount. Donkey and mule are pack animals only and never charge.
- Each mount has its own native speed; none is declared a vanilla gait profile.
- No forced dismount at 2 blocks: collision limits movement, and a dismount only goes to a safe position.
- Lawful transit through a settlement is allowed; passage is not a right to damage.
- Open: the native profile for mounted feed, health, stamina, collider, seat and impulse.

## Charge

- Spear or pike profile only, after 40 ticks of sustained speed of at least 0.45 blocks per simulation tick.
- Bonus rises linearly from 0 to +3 HP between 0.45 and 0.60 blocks per tick and is capped at +3.
- One hit per target per charge; the mount re-accelerates after contact.

## Equipment

- The spear is two-handed.
- Fractional wear accumulates.
- One arrow is returned at most once.
- Swapping, reconnecting or redeploying never restores stamina.
- A native arrow range limit is defined.

## Forest site preparation — 2026-11-08

> Да, расчищать лес под стройку

- Funded construction may physically clear natural forest from its lot and access path; admission itself changes no blocks.
- Logs, saplings and other vanilla drops go to settlement storage without loss or duplication.
- Outside the settlement's territory a block must have no retained player
  placement record. It must also match this world's deterministic generator,
  and imported/unknown generator identities and persisted lumberjack sapling
  roots remain protected after restart, except for lumberjack trees on needed
  lots ([lots and terrain](#lots-and-terrain-inside-the-settlement--owner-2026-11-17)).
  Inside the territory see [village property](#village-property-inside-the-territory--owner-d27-p4-2026-11-18).
- Water, lava, steep terrain and other existing terrain refusals remain refusals
  outside the settlement. Inside the settlement this is superseded by
  [lots and terrain](#lots-and-terrain-inside-the-settlement--owner-2026-11-17).
- An identical player replacement at a former natural coordinate after history expiry may be felled with its drops conserved; see [the construction policy](construction.md#planning-and-streets).

## Daughter founding — owner approved 2026-11-15

Status: the owner approved `SettlementRecord.founding` with all five committee
amendments. Main requires an independent persistence review before integration.
This is not an approved war/faction model and must not be described as one.

- The existing owner UUID groups teaser settlements. Only completed native
  Spanish blueprint provenance establishes that owner's style.
- The durable addition is a serde-defaulted optional `founding` on a
  settlement, containing only `destination: [i32; 3]` and an existing `household`
  key. Stage, payment, materials, construction and culture are derived from
  existing native state; there is no persisted lineage or culture flag.
- At 24 residents, a founding group of two or three members can commission an
  outside-radius outpost: three paid Spanish houses and a plaza. There must be
  at least two adults; the three-bed plan cannot receive a larger group. Missing
  or relocated members cancel the expedition.
- Owner D68 (2026-11-20): a group of two or three residents (at least two
  adults) splits off a large household and founds the outpost as a new
  household; the three-bed plan stays. A whole eligible household goes first.
  Otherwise the largest eligible household (ties: lowest household key) that
  keeps at least one adult gives its two lowest-ID eligible adults. Children
  stay with the parent household. Exclude residents already reserved for
  another job or migration, including outbound walkers. Check food **after**
  selecting the pair: if either adult lacks food, defer rather than substitute
  a better-fed adult. A family committed to founding cannot also migrate.
  The split happens in the same native WAL tick as founding admission, under a
  new household key that `founding.household` names. The parent household keeps
  its key, home and bed claims, remaining members and all stock; the leavers
  keep only what they carry.
- Site rights, overlap admission and recovery validation are explicit. Civil
  certificates are withheld until physical completion. Generic plugin structure
  preparation cannot reserve an expedition's site.
- One native WAL tick must publish all civil records, same-body membership,
  correctly reissued building IDs, unchanged inventories and transferred
  committed ledger provenance, or none of them. Admission creates no blocks,
  residents, inventory or duplicate receipts.
- Existing checkpoint/WAL rows decode absent `founding` as `None`. Downgrade
  after writing the new schema requires restoring the matching pre-upgrade
  backup, not opening the new world with a binary that rejects the field.

Implementation and gate evidence belong to the SpainCulture report. Public
claims require the actual pinned-server run, not this design decision.

## Two-way migration — owner direction 2026-11-16

- Physical housing, food, jobs, seven-day resident deaths and completed buildings
  determine attractiveness with weights 30/30/15/15/10. The outside world scores
  35; moves need a gain greater than ten after five points per hundred blocks.
- Whole households or household-less individuals move. Founding expeditions and
  reserved members are excluded. Pending walks and transit count against beds.
- Proven loaded routes use existing relocate/leave/join membership operations;
  other moves walk to the simulated edge before durable transit. Civil radius
  is not the simulation boundary. Outside outflow cannot remove carried stock.
- Outside entrants are ordinary adults, members from their spawn tick with
  `household = None`; manual bind retains its presence check.
- Homeless return is below useful work and native urgent targets. It shares the
  allocator's Home result and bed predicate, native paths, collision and doors.
- Main resolved the runtime-only Hold restart conflict on 2026-11-17: use one
  `1200 + entity-id % 40` cadence between **all failed attempts**, not 200 ticks
  for initial failures. Successful route legs remain immediate; no saved intent.
  Searches cap at 1024 nodes; no more than three initial failures before Hold.
- See [migration authority and physical return](../architecture/settlements.md#migration-policy-and-physical-return)
  for formulas, cadence, notifications and the native custody boundary.

## Food in loaded settlements — owner, 2026-11-17

> Оставить

- Loaded settlements keep eating bread from storage, like unloaded ones: one
  food point per resident per day, bread worth four points.

## Lumber replanting near access — owner approved 2026-11-17

> Согласен

- Planted lumberjack trees stay protected (2026-11-08 above), except on a lot that
  construction needs ([lots and terrain](#lots-and-terrain-inside-the-settlement--owner-2026-11-17))
  and, inside the territory, on the street corridor that lot needs (D7 applied to
  the walk, Main 2026-11-19 for D44): the construction forecast walks through the
  tree and the preparation fells it whole.
- A lumberjack prefers not to plant where the root or future canopy would block
  access to streets, plots or reserved sites. This is a planting-time preference,
  not a restriction on planted trees that construction then needs.
- Only settlements the canopy can reach are checked; an unrelated settlement
  never vetoes a planting.

## Construction queue order — owner, 2026-11-17

> а никто и не должен уступать домам мэйби? в каком порядке в очередь встали заказы, в том и остаются

- Construction projects keep the order in which they entered the queue; nothing
  jumps ahead because of housing.
- When the active slot frees, the earliest-queued project takes it. A house the
  planner chooses later enters the queue behind what is already queued.

## Lots and terrain inside the settlement — owner, 2026-11-17

> 1. б, забивать хуй на них, если нужно место под участок расчистить. в пределах
> поселения вообще игнорировать трудности ландшафта, строитель их может
> разравнять, вскопать, закопать или срубить

- Lumberjack planting rules stay as they are; there is no new restriction on
  planting along planned streets.
- A tree on a lot that construction needs is felled, including a planted
  lumberjack tree. Its drops go to settlement storage as for natural forest.
- Inside the settlement terrain is not a reason to refuse a lot: the builder
  levels, digs, fills or fells. This replaces the terrain refusals and the
  bell-elevation, frontage-step and footprint-height limits there.
- Unchanged: item conservation (excavated material goes to storage, fill uses
  real material) and every rule outside the settlement. Protection of
  player-placed blocks stays outside the territory only; inside it see
  [village property](#village-property-inside-the-territory--owner-d27-p4-2026-11-18).

> а че мешает лаву расчистить или ведра? создаём заказ на ведра, его исполняет
> (нету - крафтит сам, нет припасов - ну пиздец тогда, закапываем блоками),
> очищаем, всё. главное не утонуть в лаве случайно нахуй

> епта ну засыпать блоками тогда

- Water and lava on a needed lot are filled with real blocks (excavated soil or
  storage) from a safe stand; there are no bucket orders or bucket crafting.
- A builder never stands in, walks through or falls into lava, and never digs a
  cell next to lava beside its stand. After a lava source is filled, the builder
  waits for the remaining flow to drain before working there.
- Among candidate lots the one with the least preparation (cut, fill and
  liquids) is chosen, which reduces the risk of the queue head stalling on
  filling a lake.

> 1. Да, но пометить явно missing. 2. Да, но перепроверяйте целостность дорог.
> Если пересекает участок - восстановить в другом месте, чтобы была целостной
> 3. а.

- Filling water and lava on lots is **implemented** (owner D21, 2026-11-17:
  pulled before the freeze, so the "missing" status above is superseded): water
  and lava below a needed lot's authored floor are filled with real blocks from a
  safe stand and sources first. The builder-side drain wait, the pre-`clear`
  liquid stage, the lava-neighbour veto and the safe-stand rule are part of the
  executor work, and a lava flow is waited out before the cell is worked. The
  rules, named refusals and the bounded cost are in
  [construction](construction.md). A fluid door or verge column
  still refuses the lot, now by name `LiquidAccess`; preparing it is backlog.
- Village paths and farmland on a needed lot may be removed, but the road
  network must stay connected: a road crossing the lot is re-laid around it.
  Implemented in
  [`construction.md`](construction.md#builders-and-supplies): the detour stands
  before the old path cells are retired, and a lot whose cut cannot be bridged
  is refused with `NoPathDetour`.
- A grown planted lumberjack tree on a needed lot is felled as a whole tree,
  found by trunk connectivity from its registered root. Accepted risk: a player
  log touching that trunk, whose history has expired, is felled too, with its
  drops conserved. Inside the territory the player log is the village's
  property anyway ([D27 p.4](#village-property-inside-the-territory--owner-d27-p4-2026-11-18)).

## Parallel construction — owner, 2026-11-17

> 1. по числу строителей  2. если есть заявка на которую есть ресурсы - поднимаем
> её вверх. иначе оставляем порядок очереди как есть  3. да

Status: design decided; implementation is pulled before the freeze by D21
(2026-11-17 ~22:30, superseding the first "after the freeze" answer). The
narrow interface lands first: code outside the construction module reads the
record's projects and pending orders only through
`crates/mc-core/src/settlements/construction_access.rs`, and the code-health
ratchet ceiling for direct field accesses is 0 (owner D9.3, 2026-11-17). Until
the parallel behaviour lands,
[construction queue order](#construction-queue-order--owner-2026-11-17) holds.

- A settlement builds as many projects at once as it has available builders.
- An order whose materials are already in storage moves ahead of unfunded orders;
  otherwise the queue keeps its entry order.
- A daughter outpost is built in parallel with its parent's projects.
- The settlement record changes shape with no adapter: an older world with a
  settlement refuses to open. Whether a specific world (such as the test server)
  is kept, and how, is an owner decision before deploy.
- It is built behind a narrow settlement-construction interface: code outside
  the construction module does not read or write the record's project or pending
  order directly (owner, 2026-11-17, with the code-health ratchet that counts
  such accesses).

## Upgrade clears its own new cells — owner D18, 2026-11-17

> Б до заморозки

- An upgrade clears natural forest on its own new cells before the freeze,
  merged together with D7 Slice A.
- This is the 2026-11-08 [forest site preparation](#forest-site-preparation--2026-11-08)
  decision applied to upgrades, with the same fence:
  - the block matches this world's generator;
  - no retained player placement record;
  - persisted lumberjack roots protected, except the D10 needed-lot rule;
  - a whole planted tree is felled by trunk connectivity (the existing proof);
  - drops go to settlement storage with no loss or duplication.
- The upgrade rule refuses only what that fence protects: player-touched cells,
  persistent leaves, unknown or imported generator evidence, a protected root
  halo, and the nearby-live-player veto when block history is disabled. Since
  D27 p.4 these player and provenance vetoes apply outside the territory only.
- The order path stays FIFO; a refusal leaves the owner order pending.

## Village property inside the territory — owner D27 p.4, 2026-11-18

**2026-12-14 amendment:** a valid lease protects the agreed plot, foundations,
yard, access and working watercourse for its term. Neither player attribution
nor a previously approved construction order overrides this right. See
[Living settlements](#living-settlements--owner-2026-12-14) for acceptance.
This is an approved change to the rule, not a claim that leases work today.

> Эээээ похуй, все построенное на территории деревни считается имуществом
> деревни мухахахахаха

> Ты всё верно понял.

- Everything built on a village's territory is the village's property. Inside
  the territory the settlement's planner and builders may clear or use any
  block they work on regardless of who built it, fields (farmland and crops)
  included. Block history and player attribution are not consulted there.
- The territory is the settlement record's sphere (`SettlementRecord::contains`,
  within `radius` of the anchor), decided per modified cell, and only the
  working settlement's own territory counts.
- A daughter's founding site lies outside its parent's territory, and so do
  corridor, crown or fill cells beyond the sphere. There, as everywhere outside
  the territory, every existing player protection stays.
- A cleared block's vanilla drop goes to settlement storage exactly once. A
  container cell is refused rather than emptied.
- The settlement's own registered lumberjack plantings keep their protection
  (2026-11-08, D4, D10).
- Inside the territory this supersedes the retained-placement, generator-match
  and persistent-leaf conditions of [forest site preparation](#forest-site-preparation--2026-11-08)
  and [D18](#upgrade-clears-its-own-new-cells--owner-d18-2026-11-17) and the
  protection of player-placed blocks in [lots and terrain](#lots-and-terrain-inside-the-settlement--owner-2026-11-17),
  including player-attributed water or lava fill cells at admission and on a
  liquid plan's resume. Fields and village paths on a needed lot are the D10
  re-lay's own work, which reads no history inside the territory either. It
  replaces the planned provenance lifetime (PrepLifecycle §2.3): nothing
  tracks history coverage inside the territory.
- Lumberjack wood harvest, residents clearing leaves at doors and farmers are
  not the planner and keep their own rules.

## Living settlements — owner, 2026-12-14

Approved direction, not shipped behaviour. First make a living trading,
hauling, building and running a business **without owning the village**.
Next, let players recognise families and see their homes and lives change
over several evenings. The first view should look hand-built. A ruler sets
direction and budgets, not ownership of every resident and possession.
Community land and treasury, household goods and savings, and leased rights
are distinct. Residents can extend yards, farms and streets on their own.
Major demolition, dams and river diversions need the ruler's consent; other
work continues while a decision is pending. Players can reserve or protect
a site, but need not mark out the whole village.

### Two acceptance routes

1. On an ordinary Java 26.3 Survival client, without a required mod or admin
   commands, visit a riverside village with surplus grain. Complete paid work
   without taking a charter. Lease a bank, build and commission a mill, hire
   a resident, deliver grain and get paid for real milling. Check the agreed
   village share and a visible change in a particular household. Stop supplying
   the mill: households can mill by hand, buy from neighbours or choose another
   player. A lease protects a business, not its demand. Account for every
   good, payment and worker through existing trade, payroll, caravan,
   production and household records. A contract gives the named guest only
   the agreed transactions, not management authority or inventory access.
2. Exercise a neighbouring build, including one already started before the
   lease and resumed after restart. Check conflicts before granting the lease,
   when planning and when doing the work. Preserve the plot, foundation, yard,
   approach and working watercourse. If the community needs the land, offer
   a compensated buyout or relocation instead of unilateral clearance.

### Order within this direction

1. **Terrain and streets** (work items 77–79 and
   [slope gaps](../bugs/rows/FRIENDS-SETTLEMENT-SLOPE-GAPS.toml)). Use the same
   siting rules for the initial view and growth. Weigh elevation, slope, water,
   resources, existing structures, access and cut/fill cost together. Follow
   contours rather than a 28-block grid. Use pedestrian stairs, driveable
   freight access, local terraces and retaining works, contour fields,
   demand-led crossings and walls fitted to existing buildings. Residents
   must pay for earthworks with actual materials. Walk the finished routes
   between doors, gates and stores; check support and clearance. Do not
   rebuild old terrain blindly.
2. **Household yards.** Grow a home, garden, enclosure, shelter, workshop and
   shop together. Keep the original core, containers, skills, primary and
   secondary work, relationships, savings and succession. Only Astra 6.3
   designs original yards, offline with an individual brief. For example:
   design a baker's cottage with a garden, add a kitchen and canopy, a street
   counter, then a grain store and living floor. Supply layers, costs,
   connections and access to beds and work for flat, lengthwise and cross-slope
   sites. Site selection, orientation, material choice and growth are
   algorithmic. Check at eye level in the client that occupation and means
   are legible without signs.
3. **Guest, contractor, tenant and employer** are independent of the founding
   and delegated management paths (items 65–76). Use the first route above.
4. **Demand and alternatives** determine investment. Share a shelter before
   a dedicated workshop pays; specialise and trade between villages. Follow
   [ADR 0023](../decisions/0023-offscreen-settlement-simulation.md) for
   unloaded work. Use bounded event and period updates, not per-tick global
   planning or model calls. Respect the [active-play tick budget](../bugs/rows/SERVER-FRIENDS-ACTIVE-PLAY-TICK-BUDGET.toml).
5. **Design the interface from the start.** At the bell or a workplace show
   what happened, why, the price and available actions. Guests can take a
   job, supply goods or lease. Rulers see a map of consequences, goals, food
   reserve, no-build areas, and options to build here or recognise an existing
   building. Use plain language, optional detail and return to the same card.
6. **Named standing guard and temporary militia.** Develop individuals and
   commanders. Before calling up working adults, show a safe roster, who would
   leave work, which tasks would stop and remaining food. A person cannot both
   serve and work. Allow group orders and individual selection. Return survivors
   to homes and jobs; losses affect households. Mercenaries are a later option.

References: [Fryar Phillip](https://youtu.be/d2DBN3XcyM0) (04:10 inn,
07:06 terrace, 08:30 carpenter, 10:29 shared forge, 13:10 dam, 18:09 market,
19:06 panorama), [GDMC §§III–V](https://arxiv.org/html/2309.10871),
[Eco contracts](https://wiki.play.eco/en/Contracts), Millénaire and Manor
Lords. Rates, balance and technical details remain undecided.

## Growth, beds, terrain and planner ticks — owner D45, 2026-11-19

> 1. Оставить … 5а. Оставить 5б. Делать сейчас, и не пиздите что там день
> работы 5в. Удлинить проверки, заодно искать что тормозит рост 6. Да

- A birth between a household-less resident and a member of a household of
  three or more founds a new household of both parents and the child; the
  owner kept this rule. Founding takes a whole household of two or three with
  at least two adults, or a group of two split off a larger household (D68,
  [daughter founding](#daughter-founding--owner-approved-2026-11-15)).
  Implementation: [migration policy and physical return](../architecture/settlements.md#migration-policy-and-physical-return).
- A birth's bed search keeps vanilla's near search (48 blocks) first; only when
  that finds no bed does a settlement resident take a free bed in a certified
  house of its own settlement at any distance. Rules: [breeding](breeding.md).
- The owner directed D7 to be completed in full now: inside the territory the
  builder must also cut and fill beyond the 8-block band around the lot floor
  and cut slopes above the building's roof, with excavated blocks going to
  storage. Until that change lands,
  [construction](construction.md) describes the current limits. Liquid
  refusals and lava safety are unchanged.
- If growth to 24 residents does not fit the A9 trial, the trial is lengthened
  to the measured need and the work continues on what slows growth. The
  founding threshold stays 24.
- House priority still applies only while physical roofed bed capacity is at
  or below population. Measure the wait before proposing a policy change.
- Site search is to be spread over ticks, targeting no settlement tick over
  100 ms while preserving the chosen site. This tightens the earlier 1 s target
  for settlement work.

## Full storehouse — owner D54, 2026-11-19

> Вопрос 2. Деревня строит ещё один склад

- When a settlement's storage runs low on free slots, the village itself
  builds another storehouse, queued ahead of other autonomous construction;
  no item is dropped or destroyed. The owner chose this over dropping the
  excess on the ground (item loss) and over refusing sites that need
  excavation (construction stalls the same).
- The owner did not set the free-slot threshold, the placement or a cap on
  the number of storehouses; the implementation states its choices in
  [construction](construction.md). Until that change lands, the planner builds
  storage only when the settlement has none, and full storage makes cuts wait
  without losing material.

## Management screens and the settlement map — owner D63, 2026-11-19

> бля, ну вроде круто, я побегал. но пока разберешься в том как банально
> постройку добавить, бля умереть можно. мэйби есть варик как-то над удобством
> экранов управления хотя бы поработать? как нанять я вроде понял, но провалился
> в карту там провалился ещё куда-то (карту поселения кстати доработайте на
> большую детализацию) бля ребята я вахуи.... я нихуя не понял толком. ни про
> сертификацию построек, ни про то как закинуть её. Посмотрите на Millenaire и
> его ГУИшки, имхо это эталон удобства был.

- After his first field session (test server, 26.3 client, one claimed
  settlement) the owner could hire but could not find how to add a building,
  what certification is or how to do it, and got lost in the map and the
  screens behind it.
- The management screens are to be reworked for usability, with Millénaire's
  GUIs as the reference.
- The settlement map is to show much more detail (a direct order).
- Answers after the redesign proposal (`receipts/SettlementUX/REPORT.md`,
  2026-11-19 ~21:10):
  - Putting a new building project into the build queue was not findable
    either; ordering counts as a pain point next to certification.
  - Certification: the player stands inside and presses «Проверить здесь»; the
    server finds the walls itself and shows a Russian ✔/✘ checklist. No
    two-corner marking.
  - Map: first a dialog map with terrain and about three times the cells,
    still clickable; then a live `filled_map` of 128×128 in an item frame at
    the bell (not clickable).
  - First come the quick wins of the proposal's section 5 (Russian requirement
    names, "what next" after an order, Back to where the player came from, the
    corner taken from the floor, no dead buttons, a new `/settlement guide`).
  - `/settlement create` gives the new settlement a starter storage chest, as
    generated villages have. The owner did not say what is in it. Main's
    reading, open to his correction: an empty chest like the generated
    villages' bootstrap container (`settlements/autonomy.rs` places 27 empty
    slots); only the chest block itself is free, nothing in it. Main's
    reading of the limit (2026-11-20, open to his correction): every founding
    gets its own chest while the number of starter chests the player has ever
    received stays below the number of settlements they own right after that
    founding. A second settlement held at the same time gets its own chest;
    dissolving one and founding again grants none, so create/remove cannot
    farm free chests (no-dupe invariant).
  - Not stated by the owner: the order after the quick wins; hand-picked build
    sites stay as they are.
- First content of the new settlement map (answer of 2026-11-19 ~21:2x): where
  building is impossible (the owner named water and steep slopes),
  construction sites with their percent done, and storage. Residents, beds and
  doors are not chosen. Inside the territory water and slopes do not forbid a
  lot ([lots and terrain](#lots-and-terrain-inside-the-settlement--owner-2026-11-17):
  the builder fills and levels), so the map marks "impossible" only where the
  actual lot check refuses, and shows water and steep ground separately as
  needing preparation.

## Realms, vassals, tribute and sieges — owner D62, 2026-11-19

Product rules from the owner's answers to the Minecraft Warfare study
(`receipts/WarfareChannel/REPORT.md`, section 6). The owner has given no go to
implement any of them; they fix what the features are when they are built.
They build on the [war](#war) rules above, which the core does not implement
yet.

- Realms, vassals, tribute and treaties live in a separate realms plugin over
  the native settlements, towns and economy, not in the core.
- Capitulation makes the loser a vassal only if the treaty's terms say so.
- A liege may call his vassals' troops to a muster but does not command them
  («может созвать, но ими не командует, ближе к духу Crusader Kings»); they
  stay under their own command.
- Tribute is set by treaty and paid by the player himself. Non-payment gives a
  lawful reason for war; nothing is seized automatically.
- Siege engines damage only gates and walls, only inside an admitted war
  window; breaches are repaired by construction. Victory still grants no
  separate right to breach or salvage.
- Scale: «от 10-20 до 100-200» players.
- A settlement owner may appoint a steward: another player with limited
  rights.
- A political map of realms (no client mod) and a chronicle for spectators are
  wanted.
- Ransom of prisoners and duels: yes.
- Role-play events: a set of operator commands run by hand, not built-in
  mechanics.
