# Status

Baseline: 2026-11-27, `973e6e60`. Newer checks name their candidates.
Update this page when behavior or proof changes; keep daily progress in commits
and the [bug ledger](bugs/README.md).

[Evidence labels](../DECISIONS.md#evidence):

- **Verified:** real Java client (stock or named mod/Loader), or same-input
  comparison against a real Mojang server.
- **Native-gated:** graphical native-client harness run. Proves the
  client/server pair, not vanilla compatibility. Proposed label pending owner
  decision; read as Tested if declined.
- **Tested:** unit, fixture, in-process or TCP bot only.
- **Not run:** no exercise.

“Last real run” uses the newest passing receipt of the strongest kind found
in the survey across Main and worktrees. `.analysis/validation/` is local,
not in Git; worktree removal removes receipts. Only scenario assertions count.
“Rows” counts fixed promotions with `client_receipt` in promotion JSON (230).

## Release

- Published: **1.0.0-rc.5 "Pauline"** (core tag `v1.0.0-rc.5`, native client
  release with matching server and plugins); no later tag exists. Notes:
  [RC5](releases/v1.0.0-rc.5.md), all tags: [release notes](releases/README.md).
- RC5 checks on the published assets: checksums match; a cold Linux client
  install entered a new world, relaunched and re-entered it. On a 4-core
  Windows VM without a GPU the first two Play attempts timed out
  (`SP-START-TIMEOUT-SLOW-MACHINE`); walking and disconnecting were not checked
  there. No macOS client or package run exists (core lib tests in CI only).
- Next: an RC6-or-better public debut against the frozen
  [announcement criteria](DEFINITION_OF_DONE.md#finite-announcement-acceptance)
  (owner D91). Tags and publication need the owner's explicit authorization.

## Feature areas

Graphical checks now require private headless Weston, Xwayland and an
accelerated GPU, including in CI. Older results retain their original
rendering environment.

### Gameplay checks (2026-12-18, local candidate)

- **Tested:** killing the animal pulling a wagon or its passenger no longer
  leaves a missing animal on reopening the save. A loaded wagon retained
  its cargo and the surviving animal after a frozen tick. Unhitch a draft
  animal before clearing its tame status.
- **Tested:** captured animals keep their health in the inventory update
  and saved bucket. Capture refuses an equipped fish rather than deleting
  its equipment. The inventory packet tests did not run a Java client.
- **Tested:** a single click on a sealed map chest can finish when a busy
  search slot opens. A hopper kept its items when the search worker stopped
  and delivered once through the replacement worker.

### Gameplay checks (2026-12-17, local candidate)

- **Local candidate, Java 26.3:** on returning to the Nether after a restart,
  the first health update showed the saved health, food and saturation.
  The first clock update used the running world age, including when the
  day was paused. Previously the client received full health and a zero
  clock before the correct values. Giving or removing Hunger in the Nether
  no longer tells the client to restart a paused daylight cycle.

- **Local candidate, Java 26.3:** entering the End through a portal keeps
  the player's fall speed and turns their remaining forward motion toward
  the island. On all four tested approaches, the first step landed on the
  obsidian platform. The player can move slightly sideways after arrival.
  Walking through fire before entering the portal still caused damage.
- **Local candidate, packet tests:** if the connection queue fills, a mob
  whose update already went through stays visible while the server resends
  unfinished updates. This does not establish why the dragon's death effect
  restarted in the reported fight.
- **Local candidate:** landing an ender pearl costs health even if the
  landing itself would be safe. Contact with lava or fire is resolved
  before food can heal that tick, so a lethal hit stays lethal.
- **Local candidate:** after a portal crossing, the server sends the selected
  hotbar slot, inventory, experience and health to the new player view.
  Previously the inventory and XP could appear empty even though the server
  still held the items.
- **Local candidate, fresh worlds only:** [finite liquids](OPERATING.md#finite-liquids)
  replace renewable sources. A bucket moves 1,000 litres. Rain fills open
  basins and the village well, soil draws water, and vapour returns to the
  atmosphere. Inactive areas retain paid rain without catching up on flow
  or irrigation. Kelp can grow into a single flowing or falling water cell
  and releases only the water it took. Planting still requires a full cell.
  A deep, level lake no longer delays an independent bucket pour once all
  its banks and water levels have been checked in the same step.
  When ticks finish early the server can now process a larger share of
  pending liquid updates. A slower tick cuts the allowance for the next
  one without resetting the age of waiting work.
  Water can still fall behind during sustained movement through new terrain,
  even while the server reports 20 ticks per second.
  [Scheduled liquids](architecture/persistence.md#finite-liquids) now save
  changed deadlines in the journal and split large queues across checkpoint
  records. Covered chunks no longer store a second copy of those deadlines.
  When a save completes, the server can confirm unchanged columns without
  reading every deadline again. Changed columns still require an exact match.
  Anvil export preserves the delay of pending block and liquid updates before
  their first admission. Earlier development worlds require their original build. The
  [backlog under load](bugs/rows/FLUID-QUEUE-WAL-REPEATS-UNCHANGED-DEADLINES.toml)
  remains open. No conversion, live rollout, new Java channel result or
  server-load claim follows from these checks.
- **Local candidate:** the [offline plugin check](plugins/OPERATIONS.md)
  runs discovery, configure and init without opening a world. It does not
  test subsequent callbacks. A separate [broadcast backlog](bugs/rows/PLUGIN-BROADCAST-FANOUT-HALTS-WORLD.toml)
  can still halt a world and disconnect its players.
- **Local candidate:** an explicit NPC query now refuses the entire request
  if any handle is missing or belongs to another plugin, even before the
  page cursor. Leave the list empty to page through the plugin’s own NPCs.

- **Local candidate:** [village roles](SETTLEMENTS_GUIDE.md#permissions)
  distinguish co-owners, managers and contributing members. You can offer
  work to a [colonist or supply porter](SETTLEMENTS_GUIDE.md#found-a-village-with-a-colonist)
  before buying land. A loaded porter can [deliver a stack to a soldier](settlements/army.md#supply-delivery)
  or return with it. The first queued Farm can gather its own meadow seeds.
- **Tested:** residents can shear sheep, deliver wool, craft a matching bed
  for an ordered house and sleep in it without using wool of another colour.
- **Local candidate:** [Farm upgrades](settlements/construction.md#owner-build-requests)
  no longer spend seeds on the stone path. Projects show where ground is
  missing. A paid site waiting for that ground releases its Builder.
- **Local candidate:** reconnecting restores the selected hotbar slot before
  the first inventory action. Locked sessions wait for authentication.

- **Local candidate:** operators can reduce ordinary Overworld monster
  spawning without removing existing mobs or changing the Nether and End.
  See [server settings](OPERATING.md).

- **Local candidate:** hand harvesting Nether wart yields one item before
  maturity and two to four when ripe. Fortune increases only the ripe yield.
  Boats use the point where the player looks at the water, including flowing
  water. In Creative, block and entity reach change with the game mode.
- **Local candidate:** boats and rafts seat two players. The front passenger
  steers; if they get out, the other takes over. Chest variants seat one.
  Submerged boats refuse new passengers until their eye is above water.
- **Local candidate:** a pour into a full cell needs space nearby. Using
  a bucket on a wet slab normally keeps the bucket full; sneaking targets
  the space above. Partial and full cauldrons reject another full bucket.
  Forced particles reach viewers within 512 blocks, normal particles within 32.
- **Local candidate:** the construction clock separates its title and
  material details. Opening a funded project no longer sends an empty list
  of text components. Missing supplies are recalculated when you reopen it.
  With only some of the required planks, the material card still identifies
  a missing lumber camp or lumberjack. For a first Farm, the wheat seed card
  shows meadow clearing or what prevents it, in English and Russian.
- **Local candidate:** farmers can leave a blocked crop for a reachable one.
  At a crowded bell, a resident can step aside without moving a trading
  partner. Replanting near three villages now checks all three doorways.
  A lumberjack who hauled a full load after cutting the bottom log can
  return to the next log instead of walking toward the empty stump.
- **Local candidate:** Fortune can increase the yield from breaking a fruiting
  sweet berry bush. Melon and pumpkin stems can drop up to three seeds.
  Explosions can destroy individual items from crop drops.
- **Historical Java 26.3 control, before finite water:** three single clicks
  emptied three buckets and made nine full sources in a 3×3 basin. The
  finite simulation instead retains the three buckets worth of water.
- **Local candidate:** Creative players keep the original bucket and receive
  a missing result on collection. Water
  above a cauldron prevents filling it with lava or powder snow. Sculk
  sensors distinguish collection from pouring and ignore evaporation.
- **Verified, Java 26.3:** attacks connected at 2.9 blocks in Survival and 4.9
  in Creative, not at 3.1 and 5.1 respectively. A wall blocked the hit, and
  returning to Survival removed the extra reach.
- **Local candidate:** nearby mobs push each other apart, including stationary
  animals. A resting mob now falls when a block is removed and the remaining
  overlap is too small to support a moving mob. A provoked piglin pursues a
  player wearing gold. Patrols and phantoms reject spawns intersecting water.
  Endermen reject teleport sites with liquid anywhere in their body space.
- **Local candidate:** hardening a full lava block spends 250 litres of
  water. With enough liquid, contact above or beside the lava reacts in
  the write tick; downward lava contact makes stone on the flow tick.
  Land mobs prefer a dry route but can cross a ford when it is the only way.
- **Local candidate:** an ejected map loses its frame pointer when the last
  matching display disappears. A dropped item's age and pickup delay advance
  together from its first movement. The console can target a named player in
  another dimension with `/item`. Spawners honor explicit spawn coordinates.
- **Verified, Java 26.3:** an oak fence and gate stayed connected in both
  orientations through opening, closing, placing stone alongside, unloading
  and restarting. The field report remains open for other materials or layouts.

- **Local candidate:** dashboard and profiler TPS exclude explicit pauses,
  not slow ticks. Waking the empty world for one command keeps the earlier
  active samples in the window.
- **Local candidate:** one click puts one book into a chiseled bookshelf,
  including from the off hand. Creative players keep the original stack.
  A slot that already held a stack in an old save returns all of it.
- **Verified, Java 26.3:** on obsidian, the measured break time fell from
  177–195 server ticks to 38–47 with Efficiency V. Stock bounds were 177–194
  and 39–51 ticks respectively (`java-efficiency`, `bxxjcqge`).

- **Verified, Java 26.3:** adult hoglins and piglins approached through
  a wide lane and crossed a step and a slab in the Nether. A one-block gap
  stopped the adult hoglin (`java-nether-boar-geometry`, `j9e4gphr`).
  **Tested:** successive hoglin hits were 41 ticks apart for adults and 16
  for babies. These intervals exclude the time to notice a target.
  The Java course began in the Overworld; both clients reported the Nether
  throughout the course. The hit intervals, gold armor reactions, neutral
  zombified piglins and group retaliation were tested separately with
  Nether rules on Overworld terrain, not on that Java course.
- **Verified, Java 26.3:** on Easy, natural healing from 15 or 19 HP to 20
  no longer rolls back on the client after crouching. Both health readings
  stayed at 20 after another 47 server ticks on the isolated fix. This
  does not establish the cause of every report of a frozen hunger bar.
- **Tested:** after a chunk woke up, a resting drop kept its age and pickup
  delay through journal recovery. A side hopper cannot add a second empty
  bucket to the fuel slot of a furnace; a dropper below can insert coal.
  A partially collected named stack keeps its name and remaining count.
- **Tested:** a low swimming or gliding pose can put the player's eyes
  underwater even when the block above is dry. Aqua Affinity cancels the
  mining penalty only on the head. Mining Fatigue III now leaves 2.7% of
  the previous speed.
- **Tested:** ordinary armor reduces a direct lightning strike. Fire
  Resistance and Fire Protection do not reduce the strike itself. This
  also applies to lightning from Channeling, not to subsequent burning.
- **Tested:** a snowball striking an unarmored player breaks without dealing
  damage, playing a hurt sound or pushing the player. Ordinary mobs can
  still react, and a blaze takes three damage.

- **Local candidate:** skeletons that can escape a visible wolf within six
  blocks interrupt their attack and run. A parched spawns with a bow and
  16 HP; its arrows inflict Weakness I for 30 seconds on impact.
- **Local candidate:** zombies must close to melee reach. A disarmed skeleton,
  spider or zombie in continuous contact can hit again 20 ticks after a hit.
  A second explosion in the same tick sees a breach made by the first; this
  does not establish what caused the reported settlement damage. Marking a
  renamed banner keeps its text on a friend's copy of the map.
- **Local candidate:** the [operator profiler](OPERATING.md#operator-profiler)
  separates process CPU samples from nested tick-thread time. Start records
  until Stop unless a short timer is selected. Archived snapshots survive
  restart. A failed archive write leaves the latest report in memory only.
  Offline `profiler export` copies a bounded archive with SHA-256 verification;
  `profiler retire --confirm-release` re-verifies against the receipt, resumes
  after partial removal and removes only remaining verified source entries
  after consumers release them, and the next capture archives from sequence 1.
  It is off by default; `/profile` does not start a capture. New CPU reports
  store stack names once per snapshot. The viewer also reads older reports.
- **Local candidate:** solid cover schedules dirt-path conversion on the next
  block tick. Covered grass instead waits for a random tick and checks the
  current cover. A creeper starting its fuse from zero now sends the warning
  hiss separately from the explosion.

- **Verified, Java 26.3 Nether:** a ghast rose from a platform, turned and
  fired at a nearby player. Neither stock nor Core fired at the stationary
  distant player. After the player moved away, a fireball travelled 131 blocks
  on Core with normal player tickets and 242 with the corridor held loaded
  (stock 133 and 249; `java-nether-ghast-range`, `prbalqqq`).
- **Verified, Java 26.3:** the separate carriage pack carried a cow and two
  named loads on an off-rail journey with a restart between stops. The player
  unloaded seven diamonds and five emeralds once (`java-carriage-journey`,
  `siy_1i7v` on Y). This is not part of the default plugin set.
- **Local candidate:** the optional Industry pack adds finite underground
  deposits, a drill and a dynamo. Use `/industry survey` and `/industry recipes`.
  Connect the drill to a dynamo with 1–20 cables, stand on the drill and
  run `/industry start`. Use flowing water or `/industry fuel 1` with coal.
  Collect by hand with `/industry collect`, or use `/industry enrich` with
  power and an adjacent blast furnace. Cables also carry redstone vertically.
  The pack uses all three reserved block carriers; do not install it alongside
  the monitor, Ruby or Sapphire examples.
- **Local candidate:** players stop at other players and living mobs rather
  than walking through them. Spectators and mounted travel are exempt.
  During daytime walks, unemployed residents leave a covered entrance clear;
  helpers can choose separate supplies and sheep behind the same door.
  Farmers taking a break beside a composter can stroll without repeatedly
  turning back at the edge of their working range.
- **Historical Java 26.3, before finite water:** C1 wetted both sides of a
  bend across a chunk boundary, reached the lower outlet, and drained after
  the player closed the intake. Both rejoin snapshots matched the server
  (`java-water-excavation`, `p6_rq_5p`). Sheltering the channel from freezing
  on D7 matched stock bucket refill, shoreline and block updates. The strict
  channel comparison still fails: by tick 100, water travels 20 blocks rather
  than seven. That extra reach is intentional. After closing the intake, both
  drained to the same four wet cells, including the source, through rejoin.
  This checks neither shaders on the reported world nor the current finite
  model: the earlier flow did not debit the source or fill a pond with rain.
- **Tested:** one bamboo plant within the initiating panda's search area is
  sufficient. With none, feeding still consumes the bamboo but no cub is born.
  Egg-laying and live births award experience once at breeding, not at hatch;
  disabling mob drops leaves the breeding credit but removes the orb.
- **Tested:** hoppers collect combs through a hive but not through stone.
  Crafting and the recipe book now assign overlapping ingredients without
  spending the same item twice. Workdays without sales can lower a villager's
  price for the next player. A player-chosen village name no longer blocks
  automatic naming during adoption or outpost handover.

- **Tested:** a player without a village can buy a plot, build a home and
  recruit colonists. The village forms on arrival, not on payment. A rejected
  offer is free. Invited managers have rights only in that village; revocation
  applies even to an open storage window and survives restart.
- **Tested:** spending bone meal on wheat, carrots, potatoes or beetroot adds
  one extra crop at maturity, not extra seeds. Repeated applications do not
  stack. The bonus survives restart, goes to whoever harvests the plant
  (including a farmer or a building crew) and ends with that planting.
- **Tested:** Nether chunks have no skylight, including after reopening an
  older lit column. Torch light still crosses loaded chunk boundaries. The
  Overworld and End keep their skylight rules.
- **Local candidate:** a player walking against another player or animal
  stops at its body. Repeated short steps into the same obstacle no longer
  each force a position reset. Releasing movement settles the remaining offset.
- **Local candidate:** a barrel replacing an unloaded chest keeps its new
  contents after another tick and a restart. Older saves with chest or barrel
  items recorded only in block data open with those items, without rolling
  unopened loot early. After a crash, the menu and Anvil export retain the
  final slots even if two commands changed them in the same tick. Reapplying
  a loot table to a materialized empty chest does not roll new loot on restart.
  An empty hopper no longer erases an unopened chest's loot. A deposit shares
  the original loot roll with the first player to open the chest.
  A hopper waits if both searches for exploration maps are busy. A dropper
  or crafter can finish a single pulse after the search without spending
  its input early. A fully reserved hopper stack does not open the chest.
- **Local candidate:** when a riderless horse finishes a step on dry ground,
  it slows to a stop. A lure on the other side of a narrow pen can draw it
  back across the pen without pulling it through the wall.
- **Local candidate:** a pending torch lights the neighbouring distant tile.
  Replacing a chest in an unloaded chunk clears the old contents without
  emptying the chest next to it. Turning the chest preserves its contents.
- **Local candidate:** adult and young bees can fly over a player on
  the way to a flower without passing through the player's body.
- **Tested:** at the edge of loaded terrain, missing chunks count as air for
  lighting. When a wall continues into a newly loaded chunk, the light that
  previously went around its end clears on the server and in the observer's
  update. When a neighbour leaves the view, both light channels update
  without waiting for another chunk or block edit. This does not establish
  the cause of the Friends door report.
- **Tested:** standing pets follow their owner; sitting pets stay put. On dry
  ground, wolves and cats wait seated when their owner leaves or changes
  dimensions. An explicit sit order survives the owner's return. A wolf pup
  born tamed starts at 40 health and keeps 37 after three damage and checkpoint
  recovery. Naturally generated horses keep their individual speed, jump,
  health, coat and markings across recovery. A ridden horse can land exactly
  on a solid surface without waiting another tick for ground contact.
- **Local candidate:** a village can extend its oak house without changing
  the materials charged to existing orders. Road crews keep recorded player
  edits intact, but standing nearby no longer blocks paving inside the town.
- **Local candidate:** when a damaged chunk cannot be saved, completed
  block and fluid updates stay retired through restart and subsequent repair.
  This cannot reconstruct updates already lost from an older save.
- **Local candidate:** reopening old water edges no longer starts an extra
  flow through a protected bank or over unsupported powder. This does not
  cancel scheduled fluid ticks or change existing claims.
- **Local candidate:** a save alone no longer starts liquid clocks or creates
  villagers. Their first simulation demand picks up saved work, including
  after travel or a freeze. An unloaded [raw native seed](bugs/rows/FLUID-COLD-OVERLAY-COVERS-UNSEEN-SEED.toml)
  edited before first admission remains a separate unresolved case.
- **Local candidate:** a shelf consumed by fire releases its contents once.
  Replacing it after a restart does not bring the old contents back.
- **Local candidate:** lowering the Overworld monster limit to 48 or 1
  still allowed wither skeletons and blazes to spawn in Nether fortresses.
  This held in newly generated rooms and in saved revision 34 rooms after
  reopening. With only nine eligible chunks the Nether has room for two
  natural monsters, including those already outside the fortress.
- **Local candidate:** [world generation revision 39](VILLAGE_GENERATION.md#keeping-a-world-across-a-revision-bump)
  gives fresh End islands irregular shores and a walkable approach from
  the arrival platform. The dragon ritual waits for the full area of a
  pillar before rebuilding it and replacing its crystal. The first fight
  keeps a crystal placed on a pillar while ticks were frozen instead of
  spawning a second one there. On guarded pillars it still adds the cage
  around that crystal, leaving imported towers with their crystals intact.
  New Nether terrain has broader dry approaches, distinct floor-grown and
  hanging glowstone, covered fortress stairs and supported bastion landings.
- **Local candidate:** [world generation revision 38](VILLAGE_GENERATION.md#keeping-a-world-across-a-revision-bump)
  adds Nether galleries, distinct lava basins, branching glowstone above
  and below, multi-level fortresses and four bastion layouts. Fungus caps
  still leave the soil under roots intact. New portals
  also update unsupported plants above the exit. Twisting vines recheck
  their support one segment per tick. New mushroom fields have mycelium
  and mushrooms, wild bees leave new nests sooner and trees keep village
  entrances clear.
  A revision-only upgrade does not regenerate saved terrain, reset existing
  nests or convert a pre-finite-liquid store.
- **Tested:** workshop residents must reach storage and the workstation.
  Blocking the route does not consume inaccessible inputs or deliver goods
  through walls. Reopening the route lets the resident finish the job.
- **Tested:** a mined, stationary pointed dripstone survived a clean restart
  and journal recovery. It could be picked up once and expired at age 6000
  without pickup. The original Friends item cannot be traced from the report.

| Area | Status | Last real run | Result |
|---|---|---|---|
| Join, login, protocol window | Verified on 26.3, and on 26.1.2 with a Loader client; 26.2 Tested | 2026-11-28 `native-cape` and `native-placed-head-listed` through a Velocity modern-forwarding stand-in; 2026-11-24 `settlement-map-qa`, vanilla 26.3 client; 2026-11-15 `java-battle-end-camera`, 26.1.2 Loader client | 7/7 and 8/8 assertions, plus the admitted login's signed `textures` property reaching the roster `PlayerInfoUpdate` (a cape layer and a listed head's published skin; before that the edge dropped it). 26.2 has only the real-cache TCP joins in `translation::join_tests` (ignored by default). Online-mode Mojang login and Velocity forwarding: Tested. 5 rows |
| Clean leave and rejoin | Verified for one authenticated stock Java 26.1.2 Survival player | 2026-12-05 `java-matrix` stock rejoin cell `87jghbvs` on `1c0bba0fcd6d` | 11/11: same player UUID with a new Play entity, ten exact leave/restore fields and seven diamonds received. No crash recovery or other matrix cell claimed. The harness rows remain open pending qualifying controls |
| Keep Inventory after respawn | Verified with Java 26.3 | [`java-respawn-keep-inventory`](bugs/rows/PLAYER-RESPAWN-KEEP-INVENTORY-NOT-RESENT.toml), three restored runs on `a5e68d3f47c3` | The same player sees seven retained diamonds immediately after respawn, without reconnecting or opening inventory. The fix-only reversal leaves the server's seven diamonds missing from the client. |
| Peer appearance after respawn | Verified with a Java 26.3 actor and observer | [`java-peer-respawn`](bugs/rows/PLAYER-PEER-RESPAWN-RETAINS-DEATH-POSE.toml), three restored runs on `a5e68d3f47c3` | The observer receives the replacement entity and renders the living player upright. Reversing the core incarnation update reproduces the stale corpse; inventory and retained bow use have separate checks. |
| Sprint-swim posture | Verified with Java 26.3 | [`java-sprint-swim`](bugs/rows/PLAYER-HORIZON-SWIMS-IN-STANDING-POSE.toml), three restored runs on `a5e68d3f47c3` | Submerged sprint publishes the swimming pose and hull; ordinary wading and water exit remain separate passing branches. The fix-only reversal fails the swimming-posture assertion. Current Horizon self-view was not rerun. |
| Dry respawn sprint state | Verified with a Horizon actor and Java 26.3 observer | [`java-dry-respawn-sprint`](bugs/rows/PLAYER-DRY-RESPAWN-SPRINT-STATE-MISMATCH.toml) on `53a33c9e10c6` | Both viewers receive non-sprinting metadata from the first respawn image through the living dry observation and ten later ticks. Reversing only the two product-state additions restores a transient sprint-only packet before its later correction. Manual, immediate and cross-dimension first images also have reactive Rust checks; separate client snapshots are not a simultaneous measurement. |
| Repeated food use | Verified with Java 26.3 | [`java-food-held-use`](bugs/rows/PLAYER-FOOD-HELD-USE-STOPS-AFTER-ONE.toml), three fresh seed-81 runs on `a5e68d3f47c3` with Loader input fix `6e96ff4b9189` | The unchanged scenario consumes two apples, two kelp and two apples across represses, and none at full hunger. Client and server counts agree. The server fix-only reversal stops after one apple. This is not varied-seed or equal-server-tick-phase coverage. |
| Chat and commands | Native-gated | 2026-11-26 `native-command-feedback`; 2026-11-15 `native-chat-visibility` | Chat visibility 26/26 (full, commands-only, hidden). 33 rows. No vanilla-client run of chat settings or command suggestions |
| Movement, physics, combat | Native-gated | 2026-11-24 `native-elytra`, `issue1-19-hostile-motion` | 7 and 13 passing runs. The vanilla player differential (diagonal sprint, attribute swapping; [quirk gate](QUIRK_PARITY.md)) has no retained receipt |
| Sprinting down stairs and jumping down terraces | Verified against stock Java 26.3 with Java and Horizon players | 2026-12-07 [`java-stair-descent`](bugs/rows/PLAYER-DESCENT-EDGE-FALL-DAMAGE.toml) `fl6ogkgi`; mixed-client differential `candidate.kPJ1XEdm` | Neither client took damage on the ordinary descents; each lost three health on a six-block drop. The fix-only reversal reached the same end of the stairs on Java but lost two health. |
| Dry stone and bed landings | Verified with Java 26.3 and compared with stock 26.3 | [`java-fall-surface-damage`](bugs/rows/PLAYER-BED-FALL-DAMAGE-USES-WRONG-DISTANCE.toml), three fresh runs on `450aee95536d` | In Survival, falls of 4.5 and 6 blocks onto stone cost one and three health; falls of 6 and 8 blocks onto a bed cost zero and one. Reversing the fall fix cost two health on the same supported six-block bed contact. This does not establish rebound timing or the owner's original terrain route. |
| Riptide release in the rain | Verified with Java 26.3, grounded and airborne | [Riptide ledger row](bugs/rows/JAVA-RIPTIDE-LAUNCH-MOTION-DIVERGES.toml), `pair.8Pr5O9k7`; independent horizontal wet/dry comparison | The release no longer replaces the player's predicted motion with a server packet. The independent rain runs retained one trident and spent one durability per release; a clear-weather hold neither launched the player nor spent durability. Full trajectory and damage parity are not established. |
| Riptide while riding a boat | Verified with Java 26.3 and compared with stock 26.3 | [Mounted Riptide ledger row](bugs/rows/JAVA-MOUNTED-RIPTIDE-SPENDS-TRIDENT-DURABILITY.toml), `restore.zecIqfxl` | Releasing a Riptide trident in the rain leaves the player in the same boat and the trident undamaged. After dismounting, a release on foot still launches the player and costs one durability. |
| Mobs and villagers | Native-gated | 2026-11-28 `native-zombie-limb-uv` and `native-giant-limb-uv` (zombie, husk and giant limb UVs, each against its own reversal); 2026-11-26 `native-v2-dolphin-treasure`, `native-entity-bogged` | 16 rows. Attack on a cow by a TCP bot: 2026-11-25 `protocol-mob-attack-cow`. No vanilla differential for spawning or AI beyond the quirk farms |
| Zombie horse saddling | Native-gated; stock 26.3 custody comparison | 2026-12-09 `k28mk85w` on `d672189b96be`; private full reversal `d0y27qy_` and restore `ebdf1g2g` | In Survival, ordinary use transfers one saddle to a summoned tamed horse without mounting. A wild horse neither equips nor admits a rider when used with a saddle. The [ledger row](bugs/rows/MOB-ZOMBIE-HORSE-SADDLE-REFUSED.toml) remains open pending independent restart and second-actor coverage. |
| Zombie horse inventory | Native and Java 26.3 player evidence | `p251oyfk`, `wjna00_t`, `kju5uj29`, zombie horse subcase of `dwqpwyr1` ([open row](bugs/rows/MOB-ZOMBIE-HORSE-SECONDARY-MENU-MISSING.toml)) | Sneak-use leaves the held item alone on open. Native clicks deposit and return a saddle; Java clicks deposit and return body armor. With two Java players, the rider opens the occupied horse's inventory; an observer can open it only after dismount. |
| Camel inventory key | Verified with a Java 26.3 rider; stock comparison | [`java-camel-mounted-inventory`](bugs/rows/MOB-CAMEL-MOUNTED-INVENTORY-MISSING.toml) `etmq2c35` on `c41794c05b1b` | A fresh adult's inventory opens while the same Survival player stays mounted. On the old path the request could dismount the rider without opening a screen. |
| Skeleton horse tameness | Native-gated; stock 26.3 sneak-use and wild refusal | [`native-skeleton-horse-tame-interaction`](bugs/rows/MOB-SKELETON-HORSE-TAME-INTERACTION.toml) `j2kepm48` on `9792aba42c49` | A summoned tamed horse opens its inventory on sneak-use without taking the saddle. Ordinary use then transfers it; wild and owner-only horses decline empty-hand use. Trap spawning and armor were not tested. |
| Spider bites and grounded lunges | Verified against stock Java 26.3 with a Java survival player | 2026-12-08 [`spider-contact-qa`](bugs/rows/MOB-SPIDER-PREMATURE-BITE.toml), 36 passing cases on `8f8426241828` | Both spider species waited until hitbox contact. A genuine reversal bit from outside contact; ordinary stationary contact does not require a leap. Post-hit displacement and gait animations are separate. |
| Creeper and cave spider footsteps | Verified packet IDs against stock 26.3; heard with a real Horizon 26.3 client | 2026-12-08 [`creeper-footsteps`](bugs/rows/MOB-CREEPER-MISSING-BLOCK-FOOTSTEPS.toml) and [`cave-spider-footsteps`](bugs/rows/MOB-CAVE-SPIDER-MISSING-INHERITED-FOOTSTEPS.toml) | A moving creeper emitted/pitched the floor's cue; a moving cave spider emitted `entity.spider.step`. Both were quiet while stationary. The client played the moving cues through a private sink; full support geometry and sound cadence are not claimed. |
| Allay collection and return | Verified with Java and Horizon survival players; current port Native-gated | [`native-allay-sample-pickup`](bugs/rows/MOB-ALLAY-REPORTED-ROTTEN-FLESH-PICKUP.toml), three restored runs | The matching sample led the Allay to the original dropped item at a 6.143-block gap and returned it to the same player. Wrong and absent samples retained the ground item through 600 ticks. The fix-only reversal failed to collect it by tick 80. |
| Animals in deep water | Verified with a Java player and Horizon witness | [`fauna-float`](bugs/rows/MOB-LAND-ANIMALS-SINK-IN-DEEP-WATER.toml) `lhq5ltxg` | Chickens, cows and sheep rose in deep water and at diagonal banks. Shallow flow, dry ground, NoAI and zombie controls passed. The production-impulse reversal failed the deep-water assertion. |
| Items, stations, containers | Verified for crafting-grid drags | 2026-11-07 `java-v2-p5-craft-drag-paced`, vanilla Java client | 74/74: cursor retention and custody for left, right and outside-release drags. 26 rows on the native client (latest 2026-11-26) |
| Blocks, redstone, fluids, farming | Verified for supported torch placement and one quasi-connectivity scenario | `java-matrix` torch cell `hnponr0q` on `16de61265481`, vanilla 26.1.2; 2026-11-23 quirk gate `qc-piston-bud`, Mojang 26.1.2 | 12/12: supported torch, soul torch and redstone torch use consumes one item and places the floor variant; without support no item is spent. The piston case passes; the other 10 quirk scenarios have no retained receipt |
| Mining progress and break effects | Verified for a stock Java 26.3 miner with a Horizon observer; missed-clear expiry checked on Linux native client `d732f80f` | [`native-mining-observer-clear`](bugs/rows/DIG-OBSERVERS-MISS-BREAK-PROGRESS.toml) on `939ca283476c`; [`native-mining-observer`](bugs/rows/NATIVE-REMOTE-CRACK-PERSISTS-AFTER-MISSED-CLEAR.toml) on Core `7ee01746` | Three physical stone runs showed cracks, distant swing, abort clear and one destroy effect on completion. Three native expiry runs removed a stale crack on an intact loaded block; the published-parent client retained it. Scoped QA covered refresh, age 400, frozen clock, breaker ownership and reconnect. No audible-mining or full-frame parity claim. |
| World generation, dimensions | Native-gated; Nether return timing checked against stock Java 26.3 | `native-nether-return-survival-delay` `tdqrbykf`, `native-nether-return-creative-delay` `87uv_eqb`; [portal delay evidence](bugs/rows/NETHER-RETURN-IGNORES-SURVIVAL-PORTAL-DELAY.toml); `native-kelp-ocean-floor` | Both native return checks fail on the fix-only reversal. On three fresh Java worlds, Survival delay 80 stayed in the Nether at 80 lit world ticks and returned at 81; zero-delay Survival and Creative returned after one lit world tick. With delay 3, both stayed at three ticks and returned at four. No retained terrain differential; the terrain target is wiki-level similarity ([P2](../DECISIONS.md#product)) |
| Composters and hoppers | Tested | [Same-tick filling and collection](bugs/rows/COMPOSTER-SAME-TICK-HOPPER-FILL-LOST.toml), in-process | A player and a hopper can both fill the composter in one tick. At maturity a lower hopper can collect bone meal while an upper one starts the next batch. Hopper fills and collections trigger an observer and update a comparator through stone. |
| Survival loop, game rules | Native-gated | 2026-11-26 `native-bed-occupied-state`; 2026-11-24 `native-v2-p4-damage` | 10 and 4 passing runs. 9 rows |
| Saves, WAL, recovery | Native-gated | 2026-12-02 `native-matrix` chest SIGKILL/reopen promotion on `090703eb0680`; 2026-11-26 `native-v2-ledger-gravity-tick`; 2026-11-25 `native-v2-corrupt-chunk-near-camera` | Native durable redb commits preserve allocator state and use two-phase commit: the real-preimage reversal reproduced the repair ERROR, while the restored server recovered the exact published chest transfer with no ERROR and all custody checks green. 16/16: an imported world's saved block tick survives a restart. Anvil round trip through a Mojang server (`tools.harness.vanilla_world_roundtrip`): no retained receipt. Power cut and Windows soak: Not run |
| Datapacks, resource packs | Native-gated | 2026-11-27 `native-datapack-reload` on `973e6e60` | 47/47: the crafting output follows `/datapack enable` and `disable`. 13 rows. Server-offered resource pack download and render: Not run |
| Administration | Native-gated; execute counts checked on stock Java 26.3 | 2026-12-06 `admin-commands` `fns9htjf` | 89/89: command feedback, predicates, score reads, and local input while world time is frozen. The production-only inverse omitted the successful match count. Two stock Java clients confirmed `Count: 11`, stored score 11, and feedback only to the operator. RCON and Query with an external client: Tested |
| Wasm plugins | Tested | none of its own; first-party plugins run inside the settlement and battle gates | Plugin host unit and startup tests |
| Settlements | Verified for the map-dialog starter-chest race | 2026-11-24 `settlement-map-qa` C1, vanilla 26.3 client; 2026-12-08 native Spain terrain, daughter-founding and released-carry scenes | 7/7 on Java; 22/22 native; `autocraft-qa` 78/78 (2026-11-24); `village-qa` 32/32 (2026-11-23). Separate native graphical checks and production-hunk reversals prove [paid terrain access](bugs/rows/SPAININTEG-F1-TERRAIN-REACH.toml), [independent daughter founding](bugs/rows/SPAININTEG-F2-FOUNDING-OUTPOSTS.toml), and [released material custody](bugs/rows/SPAININTEG-F5-RELEASED-CARRY.toml); no Java coverage is claimed for those three paths. |
| Battles | Verified for the end camera | 2026-11-15 `java-battle-end-camera`, 26.1.2 Loader client; 2026-11-25 `battle-crash-handoff`, Horizon clients | 8/8; `battle-rearm-recovery` 20/20 with Horizon clients (2026-11-24); `battle-live-spectator-follows-respawn` 9/9 native (2026-11-25). 2 rows |
| Screen sharing, voice, Loader | Verified on Fabric with Loader and Simple Voice Chat; also pure SVC on 26.3 | 2026-11-26 `screens-voice-qa`; 2026-11-17 `loader-fabric-mixed-interaction`; publisher SVC 2.6.27 on `6488b9bba138` | 11/11 in the Loader gate, including consent, deny, app audio, respawn, proximity and group. Two pure Fabric clients heard each other at four blocks and not at 200; no Loader, native peer or group check in that run |
| Far terrain | Verified for Distant Horizons on 26.1.2; protocol and section delivery only on 26.3 | 2026-10-22 `dh-gate`, Fabric with DH 3.3.3; publisher DH 3.3.4 with Java 26.3 on `6488b9bba138`; 2026-11-19 `horizon-lod-live` | 26.3 completed 1,060 DH sections but timed out before the far landmark arrived; no 26.3 landmark render was verified. Horizon 18/18 at view distance 4, LOD 64. No retained native `[lod]` receipt or 26.2 DH run |
| Native client, singleplayer | Native-gated | 2026-11-28 `native-zombie-limb-uv`, `native-giant-limb-uv`, `native-pane-gui`, `native-entity-camel-husk`, `native-crossbow-pose`; 2026-11-27 `native-model-layers`; 2026-11-25 `native-sp-slow-machine` | `native-model-layers`: 101/101; `native-sp-slow-machine`: 15/15. 41 rows on client presentation. RC5 assets: see [Release](#release) |
| Joins under load | Native-gated | 2026-11-24 `join-lag-gate` | 3/3, 23 passing runs. Measured numbers: [profiles](performance/PROFILES.md) |

A focused real tick-and-journal regression checks that successful held WAL
appends let the blocked tick publish and the next console command take effect,
without overtaking a later generated baseline. The fix-only reversal leaves
the tick parked. The [original native-client case](bugs/rows/SERVER-OUTER-TICK-COMMAND-STARVATION-WAL-BACKLOG.toml)
remains open: the retained native comparison did not reproduce a named
failure with the fix reversed.

Battle mounts with no look target take their yaw from the steering drive on
horizontally clipped steps instead of turning toward the surviving velocity
axis. **Tested** in four seed-935 motion replays at the original packet cadence.
Late retreat replays also keep moving without oscillating between terrain
bypasses (14 original sway windows across three stretches), and a slow horse
dresses its moving slot without crossing the file on every tick. Round-three
wire replays cover a slow climb constrained by nearby horses and a gallop
that brushes a trunk. Both keep the selected detour heading without changing
the path or suppressing the gallop's subsequent pursuit turns. Round-four
replays cover horse 2125 losing its bypass when the battle roster shifts,
and horse 1133 turning with alternating crowd corrections despite a stable
pursuit course. The
[real-client row](bugs/rows/BATTLE-CAVALRY-HORSE-YAW-SWAY.toml) remains open
pending independent QA of the residual fixes.

Battle remount diagnostics now read compact WAL entity-state postimages. Both
seed-935 QA runs had attached a saddle to the former cavalry horse; the
observer had kept reporting the older unsaddled image. See the
[open observer row](bugs/rows/BATTLE-HORSE-SADDLE-INTERACTION-LOST.toml).

Settlement charcoal for House torches is tested through native furnace cooking,
collection into village storage, and funding the unchanged House bill. The
same furnace can still supply active stone construction.
Native menu tests also cover a player replacing the settlement's input with an
identical stack and appending ore after one unit cooks. When demand ends,
recovery returns only the unspent settlement input and leaves the player's ore.
See the [furnace custody row](bugs/rows/SETTLEMENT-FURNACE-STALE-RECEIPT-WITHDRAWS-REPLACEMENT.toml).

Active construction bills now derive their smelted-stone demand and reserve the
bill's fuel (`SPAININTEG-F3-CONSTRUCTION-SUPPLY`, promoted 2026-11-29 with the
real-client scene `native-f3-construction-supply`: eight stone observed smelted
for an active bill, none on the reversed control). Courtship no longer excludes
every lower-indexed resident as a partner, which is what stopped a village's
second birth (`VILLAGER-SECOND-BIRTH-NEIGHBOR-ORDER`, promoted with the
`sixth_resident_can_initiate_the_second_birth` regression). Paid resident
construction again finishes the Spanish blueprints
(`SPAININTEG-F5-BREAKS-PAID-RESIDENT-CONSTRUCTION`: the detached builder's
carry read no longer answers NotFound).

Windowed native construction checks cover the
[simulated builder stall window and shun rotation](bugs/rows/SPAININTEG-F4-BUILDER-SHUN.toml)
and [a paid church roof beside an unreachable neighboring stand](bugs/rows/SPAININTEG-F6-PERIMETER-ROUTE.toml).
Their fix-only controls respectively release the builder early and leave the
watched roof cell unbuilt. The restored runs select the expected builders and
place the roof cell without moving the builder through a fixture command.

Native gameplay tests cover a paid plot, a player-built house and an escorted
local or outside colonist. The village appears on arrival, not at payment.
Separate tests cover multiple managers and a targeted revocation across a
restart, full-lot boundary checks, expansion and light at a paid road crossing.
These are not field observations of an existing settlement.

A native settlement regression covers an available resident claiming the first
farm slot ahead of a competing lumber camp once Storage is certified, harvesting
a mature crop, and putting food into Storage.
On seed 24 the windowed native client sees a clear generated doorway and an
adult sleeping in that house after entering. Reversing the foliage and
home-search fixes blocks the doorway check and the sleep check. Scoped tests
also prevent a resident from choosing a farther bed before the nearer one is
indexed. See the [doorway row](bugs/rows/VILLAGER-HOUSE-EXIT-FOLIAGE.toml).

On fresh seed 24, the windowed native client saw a newly built House and the
settlement grow from five to seven. A clean checkpoint retained the second
newborn's home at the new House's bed; with the farm and courtship fixes
reversed, the same gate saw no new House and stopped at six. See the
[autolayout row](bugs/rows/ISSUE-1-17-AUTOLAYOUT-HOUSING-NOT-SEEN-IN-GAME.toml).

**Tested:** Entity `CustomName` retains styled components when summoned,
imported from Anvil, or transferred from a name tag, spawn egg or vehicle.
Tests cover plain and styled WAL/Anvil reopen, and compare plain, styled and
keybind metadata with packets captured from a local vanilla 26.3 server.
Exact `name=` selectors and command display names include styled components'
siblings and substitute arguments in translatable names using server English.
See the [styled names receipt](../receipts/StyledNames/LEDGER.md).
Implicit and explicit atlas sprite names are tested through item give and
inventory save/load, and retained on summon and import. These checks do not
cover sprite rendering. See the [atlas names row](bugs/rows/CUSTOM-NAME-ATLAS-SPRITE-COMPONENT-REFUSED.toml).

Villagers leaving a one-cell plaza basin under a low leaf crown are tested in
process with an available worksite; the shallower exit-clearance probe is a
deliberate vanilla deviation. Trial-4 Builder escape and construction progress
have not yet been observed with a real client.

The baby-villager pond gate checks actual server eviction and re-admission of
the bank chunk, then checks the returning client's received baby UUID. Its
restart companion probes the stopped save for the submerged baby and both
water cells, then captures that baby on a frozen reopen before testing survival
with the clock running again.

## Coverage by client

`yes` = works, `part` = limited as noted, `no` = absent or refused.
Java columns are stock. Horizon is the [pinned 26.3 client](development/real-client-gates.md).
See [Feature areas](#feature-areas) for evidence limits.

| Feature | Java 26.3 | Java 26.2 | Java 26.1.2 | Fabric/NeoForge with mods | Native client | Horizon client |
|---|---|---|---|---|---|---|
| Join and vanilla play | yes | part: newer content arrives as its nearest 26.2 form | part: nearest 26.1.2 form | yes (Loader jars: 26.1.2; Loader `main` also builds 26.3) | yes | yes (26.3) |
| Plugin client content (Loader bundles) | no: login stops in Configuration naming the supported platforms; use a Loader client | no: same | no: same | yes with the Krasnokamen Loader (Fabric, NeoForge, Forge) | yes (Loader wire 3) | no: disconnected without Loader negotiation |
| Far terrain beyond view distance | no: use the native client, Distant Horizons or Horizon | no: same | no: same | part: Distant Horizons 3.3.3 on 26.1.2; 26.2 and 26.3 need their presentation profile | yes (`[lod]`) | yes (`[horizon_lod]`, stored columns only) |
| Proximity voice | no: install Simple Voice Chat or use the native client | no: same | no: same | yes with Simple Voice Chat (opt-in bridge) | yes | no |
| Screen sharing | no: use the native client or Fabric with Loader | no: same | no: same | part: Fabric with Loader only; NeoForge and Forge are refused | yes | no |
| Krasnokamen singleplayer | no: use the native client | no: same | no: same | no: same | yes | no |

Where the cells come from: the adjacent translation chain
([ADR 0015](decisions/0015-multiversion-protocol-translation.md)),
[Loader required-client behaviour](KRASNOKAMEN_LOADER.md#required-client-behavior),
[far terrain](OPERATING.md#far-terrain-lod), [Horizon far terrain](OPERATING.md#horizon-far-terrain)
and [Distant Horizons](OPERATING.md#distant-horizons),
[voice](decisions/0019-voice-chat.md) and
[screen sharing](decisions/0018-in-game-computer.md#screen-sharing-krasnokamenscreen-protocol-1)
admission.

## Known gaps by area

These gaps supplement the evidence limits above. Individual bugs live in the ledger.

- **Native matrix.** Restart health can be checked through clean exit and
  SIGKILL with a tick-owner witness. Full-wave acceptance remains open
  (`TEST-NATIVE-HEALTH`): the canonical wave still includes Windows and native
  network cases the Linux MCP driver cannot execute.
- **Protocol and login.** Missing endpoint data disables only that version, and
  a missing translation step disables routes across it. Older clients render
  `/swing` kinds other than hand swings as legacy swings without duration.
  Signed chat has no signature or certificate verification and no reportable
  delivery.
- **Commands.** `/execute store` writes only score destinations; block-tag and
  SNBT predicates and rich suggestions are incomplete. `/place` and item
  modifiers are not implemented; `/particle` refuses option-bearing types;
  `/loot` refuses mine and fish contexts; unsupported attribute kinds are
  refused; player `scale` and `step_height` reach clients but not server
  collision. Command blocks lack comparator output, command minecarts and the
  editor (configure them through `/data`).
  Bossbars are not exported to Anvil.
- **Movement and combat.** Mounted portal travel is unsupported. An eye of
  ender rises and hovers smoothly instead of oscillating.
- **Mobs.** Undead walkers keep blocked direct pursuit. Mob-farm and gold-farm
  mobs drift off the collection pad while airborne, and villager-breeder output
  differs through the farmers' harvest cadence (quirk `known_divergence`).
  Slime hops run on an absolute tick phase, not vanilla's countdown that pauses
  in flight. Dolphins swim straight water waypoints to a located structure.
- **Items and containers.** Special recipe serializers are incomplete.
  Exploration-map loot needs the saved-map callback and omits the map when the
  lookup finds no destination. Item frames lack `Fixed`, `ItemDropChance` and
  complete map decorations. A decorated pot with missing named sides drops
  nothing.
- **Blocks, redstone, fluids.** Pistons move instantly: no short-pulse spit,
  transient collision or moving-piston window, so the TNT BUD duper yields one
  TNT instead of two and carpet and rail dupers do not work. Torch burnout,
  exact update order and some analog comparator sources are missing; the fluid
  destroy list around a push differs. Azalea and mangrove trees, part of
  bone-meal coverage and exact tree shapes are missing; ordinary vines grow only
  downward; landing mobs do not trample farmland.
- **World generation.** Lush and dripstone cave features are incomplete.
  Legacy structures use authored fixed layouts without rotations, processors,
  stronghold biome relocation, the jungle piston puzzle or full monument and
  mansion variants; fortress pieces and ruined-portal aging are incomplete. The
  End central island is our own height field and outer-island assemblies are
  authored. Portals lack passenger assemblies and the 300-tick destination
  lease.
- **Survival loop.** Thunderstorms create no skeleton-horse traps and do not
  deoxidise copper. Temperature approximates by biome family and altitude. Bed
  exits use approximate collision shapes. Some advancements, special recipes
  and natural progression are missing.
- **Saves and administration.** Anvil import serves non-empty proto-chunks
  incomplete, may lose opaque data when regenerating an empty one, refuses
  superflat and custom dimensions, and keeps POI opaque. Datapacks apply only
  the experimental jigsaw worldgen inputs (at restart); any other worldgen or
  dimension resource refuses the whole pack (`DATAPACK-WORLDGEN-OVERRIDES`);
  macros, arbitrary resource and tag types and non-block loot are unsupported;
  `filter` patterns use Rust regex syntax. `server.properties` keys without a
  TOML counterpart only warn.
- **Plugins.** Unsupported hooks (including before-damage) refuse startup;
  there is no reload. Bukkit, Spigot and Paper JARs do not run.

Deliberate differences from vanilla ([P7](../DECISIONS.md#product)):

- Native store and WAL only: no live Anvil serving or dual write
  ([W1](../DECISIONS.md#persistence)).
- Mount logout: a processed Leave dismounts and leaves the vehicle in the world,
  where vanilla stores a sole rider's vehicle with the player; reconnecting
  re-seats the rider ([mount custody](architecture/state-ownership.md#mount-custody)).
- Worldgen datapack content the native generators cannot apply is refused, not
  interpreted ([G3](../DECISIONS.md#world-generation)).
- Exact RNG, AI cadence and vanilla bugs are not reproduced, except the quirks
  players rely on, which the [quirk gate](QUIRK_PARITY.md) checks
  ([P2](../DECISIONS.md#product)).

## Tooling checks

[Code-health](AGENT_TOOLING.md#code-health-ratchets) reports PERF001 for a
potentially growing vector repeatedly filtered before append, PERF002 for
a repeated helper that consumes all entity slots to select a minimum, and
PERF014 for filtered pages whose continuation probe can scan the remaining input.
ARCH017 and ARCH023 point to forwarding chains and disconnected method groups.
These syntax warnings appear in the harness and JSON without changing failure
thresholds. `cargo xtask code-health --diff` compares crate size, core module
dependencies and warning sites against a Git tree without checking it out.
The [execution plan](architecture/vector-execution.md) separates this diagnostic
from measured server performance and deferred plugin policy.

The native workspace passes `cargo fmt --all -- --check`.
[`CODE-CLIENT-FMT`](bugs/rows/CODE-CLIENT-FMT.toml) retains a production-hunk reversal
that fails the same command. The `client-gate:fmt-workspace` check is command-only,
not graphical or runtime acceptance.

## Priorities

### Parallel development

Start a **new branch**, not a second writer on a shared branch. Use `main`
for independent fixes. For changes that depend on the combined performance
work, start from `production/o-766` (code snapshot `3b44eb7a0`). It is a
development candidate, not a release. Do not combine its changes with the
frozen before/after inputs. From an existing clone with a clean worktree:

```sh
git fetch origin
git switch -c dev/second-pc origin/production/o-766
```

Use a different branch name per task. Send Main the base, changed paths,
commit and focused result. Claims on one machine are not visible on another:
agree the files before editing a shared owner. Keep development data local;
follow [setup and content import](../CONTRIBUTING.md#prerequisites) on each
machine. Only Main updates shared upstream refs.

### Current tasks

These are the active priorities from the [owner queue](RULES.md#work), not
a second tracker. Check the linked rows before starting. An open row can
have a partial fix; reproduce the gap on the chosen revision first.

1. **Combined performance comparison — Main and performance lead.** Compare
   the whole candidate against its base, not one optimization at a time.
   Use two physical cores, fresh worlds, seed 813, view and simulation 10.
   Measure command to 1, 85 and 169 simultaneously acknowledged target chunks,
   then the full view, late replacements and outstanding work. Record CPU,
   tails and same-build drift. Compare with Soulshale separately on equivalent
   work; the 3–5× target is not a measured result.
2. **Mass simulation — core team.** Run 256 Survival players with 7,800 and
   20,000 moving mobs, including effects and crowding; extend ordinary play
   to 50,000 and 100,000. Check tick tails, accepted actions, water, block
   updates, journal work and restart. A speedup that skips work does not count.
3. **Safe saves — persistence team, in parallel.** On one fresh native4 build
   compare [untouched](bugs/rows/CHECKPOINT-COLD-BLOCK-OVERLAY-ERASES-CHEST.toml),
   [removed and replaced](bugs/rows/CHECKPOINT-COLD-CONTAINER-REMOVAL.toml)
   and [modified](bugs/rows/CHEST-DATA-MERGE-WAL-ITEMS.toml) chests. Check every
   slot and the neighbour after WAL-only recovery, normal save, restart and
   restore into a separate directory. For fluids, [readmit 110,000 entries](bugs/rows/FLUID-QUEUE-DURABLE-COLUMN-UNREADABLE-AFTER-SAVE.toml)
   and [commit 131,097](bugs/rows/FLUID-QUEUE-DENSE-COLUMN-CHECKPOINT-NBT-NODES.toml);
   repeat the reported tick-1200 case and check for missing or repeated work.
4. **Playable hosting — operations and core team.** On the same candidate,
   prove [20 TPS during ordinary play](bugs/rows/SERVER-FRIENDS-ACTIVE-PLAY-TICK-BUDGET.toml)
   without a growing backlog or reduced simulation. Check a real client and
   a restored copy. Neither a benchmark nor this list authorizes a deployment.
5. **Player-visible regressions — independent second-machine tasks.**
   [Two nearby players](bugs/rows/SERVER-NEARBY-PLAYER-MISSING-ON-JOIN.toml)
   must see one another on both join orders and after rejoining, not just in
   Tab. For [Nether bridging](bugs/rows/NETHER-BRIDGE-ACK-BEFORE-SUPPORT.toml),
   verify support before acknowledgement, movement and exact item use.
   Choose one scenario at a time. Keep broader bug cleanup and settlements
   behind the performance goal.

## Work queue

Keep the [ordered owner queue](RULES.md#work) linked to the
[bug ledger](bugs/README.md), which owns bug status. Read counts directly:

```sh
python3 -m tools.harness ledger list
```

Test-only proof controls are **Tested** with distinct old-oracle A and candidate B bindings,
source-aware assertion checks and canonical Git diffs. The [promotion contract](bugs/README.md)
keeps historical rows and receipts readable without rewriting them.

The owner's GitHub issues are intake, not a second queue. Main checks them before commits:

```sh
gh issue list -R kaiserproger/krasnokamen --author kaiserproger --state open
```

## Open transitions

Record a transition here only when an accepted ADR, decision or owner instruction
chooses a replacement and both mechanisms coexist. Add the row when that starts;
remove it with the old path. Proposals and supported surfaces are separate.
See [change rules](development/adding-a-feature.md#open-transitions) and the
count commands below.

| Transition (old → new) | State and evidence | Done when | Owner doc |
|---|---|---|---|
| Harness server launch: direct `subprocess.Popen`/asyncio spawn → `runtime.start_server` | 178 modules in `tools/harness/backends/`; 31 start the server through `runtime.start_server` (35 call sites). 8 call sites in 4 modules still start `krasnokamen` with `Popen` (`client_probes.py` 4, `village_autonomy_qa.py` 2, `seed_review.py` 1, `native_scale.py` 1 through its generic `spawn`), and `catalog_load.py` (also used by `catalog_spain.py`) starts it through `asyncio.create_subprocess_exec`. `runtime.start_server` itself is only `subprocess.Popen`: the sites share `wait_port` and `stop_process`, not a launcher. | One launch function owns start, readiness and teardown of the server, every backend calls it, and no backend runs `Popen` or `create_subprocess_exec` on the server binary. | [AGENT_TOOLING](AGENT_TOOLING.md#receipts-and-failure-diagnosis) |
| Release-binary pinning: the ledger's `.analysis/ledger-builds` registry → the `tools/dev/pin-release` manifest | `regressions._release_server` matches the pin manifest's HEAD and `diff_sha256` to the tested working tree before accepting its binary checksum and ledger registration, even if the control and restore binaries are byte-identical. `ledger probe` and `promote` use that selector; there is no private release build. `pin-release` still writes `.analysis/ledger-builds/<sha256>-<head>-<diff>.json` and the ledger's `_register_server` still binds receipts to `tree_fingerprint` through it. | The registry and `_register_server` are removed after pin manifests carry the ledger fingerprint and promotion checks the manifest directly. | [tools/dev README](../tools/dev/README.md), [bug ledger](bugs/README.md#the-fixed-rule-single-home) |
| Typed block and item identity: `.path() ==` comparisons and inline `"minecraft:` literals → kinds resolved once at load (target stated in the ratchet source, owner-approved 2026-11-07) | No shared `BlockKind` or `ItemKind` exists (only module-local kinds such as `vehicles::VehicleKind`). The enforced ceilings in `crates/xtask/src/code_health/ratchet.rs` are 2669 literals and 113 comparisons (original baselines 2441 and 88 at `c09e1391`); exceeding either fails the gate. Local cutovers (block tags, upper-tip states resolved once at load) are not a shared kind. | A typed kind exists, new code uses it, both counts are at or below their baselines and no new literal enters. No ADR owns this yet: write it before the first kind lands. | the ratchet source; [ADR 0016](decisions/0016-mob-capabilities.md) for mob types |
| Mob behaviour chosen by type id or name → capability flags ([ADR 0016](decisions/0016-mob-capabilities.md)) | Layers 1 and 2 (plugin registration) and sensors step 1 are implemented. `mc-core` production code still has 8 `== *X_TYPE` comparisons and 12 `matches!(<name>, "minecraft:…")` tests (grep count, includes legitimate uses). | No behaviour shared by more than one mob type is selected by comparing its id or name; each is a flag in `vanilla_capabilities`. | [ADR 0016](decisions/0016-mob-capabilities.md) |
| `mc-core` structure: features inside the big module cycle → each new feature its own module or crate with a narrow interface and one host registration point (owner, 2026-11-16); existing code split into independent crates (owner D124, 2026-11-27) | New features follow it since 2026-11-16. The code-health ratchet counts top-level modules in the largest cycle and fails above its [current ceiling](../crates/xtask/src/code_health/ratchet.rs) (it checks neither edges nor submodule cycles); a submodule's references count as its host's, so the count is checked on the integrated tree. The registration point serves review and parallel lanes; it does not break a cycle. D124 starts the real crate split now, along ADR 0021, with measured incremental-rebuild effect. | Existing features are extracted along ADR 0021 and the big cycle no longer exists. | [ADR 0021](decisions/0021-build-time-and-crate-split.md), [adding a feature](development/adding-a-feature.md#new-features-are-modules) |

```sh
grep -l 'runtime.start_server(' tools/harness/backends/*.py | wc -l   # Popen sites: grep -n 'subprocess.Popen(' there
cargo run -p xtask -- code-health                                     # ratchet values and trend
grep -rnE '== \*[A-Z_]+_TYPE|\*[A-Z_]+_TYPE ==' crates/mc-core/src --include=*.rs | grep -v _tests.rs | wc -l
grep -rnE 'matches!\([^)]*name[^)]*, *"minecraft:' crates/mc-core/src --include=*.rs | grep -v _tests.rs | wc -l
```

Proposals and staged work (not additional transition rules):

- Tick system graph ([ADR 0017](decisions/0017-tick-system-graph.md)): a
  one-system prototype (`EntityStep`, `crates/mc-core/src/tick/system_graph.rs`,
  run once from the entity phase). The ADR is not approval to migrate the rest of
  the tick; each later step needs the owner's approval and a measured benefit.
  The existing tick is the current path, not an old side.
- Earth WorldPlan ([decision G4](../DECISIONS.md#world-generation)):
  proposed, not ported. `crates/mc-worldgen/src/earth.rs` and `earth/` (15.8k
  lines with tests) still compile into `mc-worldgen`; only `mosaic.rs` and
  `bin/worldgen_mosaic.rs` use them. Port or delete is the owner's call.
- [ADR 0016](decisions/0016-mob-capabilities.md) Layer 3 (Wasm capability
  code), operator data-directory blueprints and persistent sensor subscriptions.
- Content without Java ([ADR 0022](decisions/0022-content-without-java.md)):
  the native RegistryData encoder `mc_data::registry_network` is proven byte for
  byte against vanilla captures but not wired into `content import`; waits on
  the owner's four questions in the ADR. The Java import and the singleplayer
  content bundle are the current path, not an old side.
- Off-screen settlement simulation ([ADR 0023](decisions/0023-offscreen-settlement-simulation.md)):
  accepted; migration transit and flows, game-time economy clocks and deferred
  production/consumption are integrated (slices 1–3). Construction labour and
  birth credit (slices 4–5) remain planned; their current paths still require
  simulation.

Supported until the owner declares a sunset:

- Client window: **every release from 26.1.2 through 26.3** (775/776/777),
  canonical 26.3. [ADR 0015](decisions/0015-multiversion-protocol-translation.md)
  owns the adjacent chain in `crates/mc-edge/src/translation/`; `content import`
  installs every endpoint cache and the independently owned step snapshots
  (a first start with no cache runs the same import; [operations](OPERATING.md#client-protocol-compatibility)).
  A version bump adds a step and never drops existing clients. Backfill to 1.7
  is a future constraint, not a compatibility claim.
- Loader ([ADR 0010](decisions/0010-krasnokamen-loader-contract.md), accepted,
  staged): the Loader repository's `main` (`d508697`, same as `origin/main`)
  defaults to `minecraftVersion=26.3` (jars `1.0.0-rc.2`) and still builds
  26.1.2 for Fabric/NeoForge with `-PminecraftVersion=26.1.2`, while
  [KRASNOKAMEN_LOADER](KRASNOKAMEN_LOADER.md) documents 26.1.2 only and
  `LOADER-SOUND-MIXIN` stays open. Whether 26.3 replaces 26.1.2 is the owner's
  decision; until then both are supported.

Other ADR states: [ADR 0018](decisions/0018-in-game-computer.md) (in-game
computer, screen sharing) and [ADR 0019](decisions/0019-voice-chat.md) (voice
chat) are accepted designs with draft implementations; screen sharing and voice
passed `screens-voice-qa` on 2026-11-26 ([Feature areas](#feature-areas)), and
the Fabric computer terminal has no harness gate.
[ADR 0020](decisions/0020-entity-checkpoints-at-one-million.md) is cut over
(live checkpoints write only changed entity rows, `changed_checkpoint_data_for`
in `core/capture.rs`; the materialized capture serves offline conversion, Anvil
export and tests by design) but was accepted with its strict latency criterion
unmet: the 1–2-core profile, the exact-UUID offline fold after reopen and SIGKILL
after a committed checkpoint were never run (last revalidated on `73761dc5`,
2026-11-14). The plugin API ships as `krasnokamen:plugin@0.9.0`;
[ADR 0024](decisions/0024-engine-and-gameplay-packages.md) is accepted, not
implemented.

## Known gaps before 1.0

From the independent whole-core review of RC5 (2026-11-07), updated. Each needs
a fix or an owner decision recorded in the release notes.

| Gap | State |
|---|---|
| The bug ledger as a 1.0 gate | Use the [current ledger](#work-queue); 1.0 needs open rows fixed or dispositioned and `regressions-client` run on the release candidate |
| Plugin API `krasnokamen:plugin@0.9.0` has no stability promise | owner decision |
| Scoreboards of ~500+ scores and functions sending 512+ chat lines per tick disconnected recipients (per-tick outbox cap) | fixed after RC5 (`700ae656b`, `OUTBOX-TEXT-FLOOD-KICK`); unreleased |
| Phantoms and pillager patrols never spawned in survival | fixed after RC5 (`886c556f9`); unreleased |
| A world whose first start stopped before the initial checkpoint could never open | fixed after RC5 (`WORLD-FIRST-START-INTERRUPTED`: such a world reopens as a new world); unreleased. An RC4 world in that state (no first-start marker) is not separately proven |
| Conduit, beacon and shrieker block entities panicked the tick on corrupt data | fixed after RC5 (`CONDUIT-RUNTIME-PANIC`, `BEACON-RUNTIME-PANIC`, `SHRIEKER-HYDRATE-PANIC`); unreleased |

Unconfirmed risks, each with the check that would settle it:

- Windows: a WAL batch file briefly locked during rename (antivirus, sync
  tools) stops the world. Check: a ≥1 h Windows soak, singleplayer and hosted,
  Defender on, world in an indexed or OneDrive folder.
- A power cut may leave recent journal batches missing. Each batch file is
  fsynced before rename; on Unix the directory is fsynced every
  `journal_fsync_every_batches` covered ticks (default 10) and before a checkpoint; on
  other platforms directory fsync is a no-op. Whether missing directory entries
  can leave a gap that blocks recovery is unverified; do not assume only a
  trailing suffix is lost. Check: power-cut tests on ext4, XFS and Windows.
