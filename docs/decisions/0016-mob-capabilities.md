# ADR 0016 - Mob capabilities and data-defined blueprints

**Date:** 2026-10-23

**Status:** Accepted. Layers 1 and 2 (plugin registration) and Sensors step 1
implemented. Operator data-directory loading, Layer 3 (Wasm capability code)
and persistent sensor subscriptions remain proposals.

## Context

ADR 0013 requires "no per-type code path a plugin type cannot use". Static
tables and type checks (`is_enderman()`, name/ID comparisons) prevented plugins
from composing shared behavior independently of vanilla identity.

## Decision

### Capability model

`MobBlueprint` (`crates/mc-blueprint/src/lib.rs`) owns `name: String` and:

- Movement: `Walker | Swimmer | Flyer | Amphibious | Stationary`. `Flyer` means
  3D steering without gravity, not a second flag.
- Prioritized `GoalKind`s (`goals: Vec<Goal>`); sensors `sight_range`, `attack_reach`.
- Parameters `max_health`, `speed`, `attack_damage`, `armor`, `knockback_resistance`.
- `capabilities: Capabilities`: one generic executor per shared behavior.

Use parameters or capabilities for family behavior. Unique boss/special rules,
presentation, NBT and wire layouts may depend on type. Non-mob kind dispatch
is separate.

| Capability | Executor | Vanilla users (built-in table) |
| --- | --- | --- |
| `burns_in_daylight` | `natural_spawn` sun ignition | zombie, zombie_villager, skeleton, stray, bogged, parched, phantom |
| `dark_aggro_only` | `tick::read_row` local-light acquisition gate; recent player retaliation bypasses it | spider, cave_spider |
| `melee_contact` | Resolve contact against the two body boxes and the held item’s reach instead of a fixed attack radius. `spider_attack` also supplies this rule. | zombie, zombie_villager, husk, drowned |
| `resists_magic` | native damage merge: 85% reduction for magic, poison and thorns | witch |
| `hurt_by_water` | `contact_hazards::hurt_by_water` (1 drowning damage per tick in water or rain) | enderman (vanilla also blaze, snow_golem, strider; see below) |
| `fall_damage_immune` | `mob_fall::after_move` | 18 types of `#minecraft:fall_damage_immune` |
| `climbs_walls` | `entity_motion::step` (0.2 blocks per tick) | spider, cave_spider |
| `avoids_armadillos` | native motion decision, `armadillo::flee_target` | spider, cave_spider; only unrolled armadillos deter them |
| `inverted_healing` | potion payloads (instant health/damage swap) | undead, including parched |
| `aquatic` (`Fish`/`Squid`/`Dolphin`/`Other`) | `entity_motion::step` | cod, salmon, tropical_fish, pufferfish, tadpole; squid, glow_squid; dolphin |
| `explodes {power, fuse_ticks, griefing}` | `hostile::swell` (the `Swell` goal) | creeper (3.0, 30, true) |
| params `armor` / `knockback_resistance` | `entity_loot::restore` | zombie family 2.0; iron_golem 1.0, hoglin/zoglin 0.6, ravager 0.75 |
| `temptable` | `tick::passive_follow` reads the existing resolved `breed_food` and both player hands | built-in breeding animals |
| `follows_adults` | `tick::passive_follow` queries existing chunk membership for nearby same-blueprint adults | built-in breeding animals |
| `crossbreed {partner, offspring}` | `entity_life::breeding` resolves reciprocal parent pairs; merge revalidates readiness, distance and child type | horse + donkey -> mule |
| `leashable`, `taming`, `food`, `breeding` | leash/taming/entity life | original leadable, pet and equine families |
| `riding`, `equine_body_armor` | mounts | pig/strider steering; equine/camel/llama saddling and riding; happy-ghast harness admission |
| `ageable`, `milkable` | entity life, golden dandelion, capture/replay | original ageable list; cow and goat |
| `equipment`, `equipment_pickup`, `prefers_gold_equipment`, `prefers_trident` | equipment initialization and pickup | original loadout families, with RNG draw order retained |
| `poison_melee`, `poison_arrows`, `hurt_by_snowballs`, `ignores_wind_charges` | melee/ranged/projectile payloads | cave spider, bogged, blaze, breeze |
| `parched_bow`, `immune_to_weakness` | Longer bow recovery and Weakness I arrows; admission of incoming Weakness is independent of the bow. | parched |
| `size_profile`, `splits_on_death` | entity loot | slime and magma cube; size metadata requires their presentation layout |
| `slime_spawn_rules`, `ignores_nether_spawn_light` | natural spawning | slime; magma cube and ghast |
| `hunts_villagers`, `hunts_monsters`, `hunts_living`, `ignored_by_monster_hunters`, `ignored_by_living_hunters`, `guard_hostile` | target tables and villager defense | villager hunters: zombie, zombie villager and husk; golem, zoglin and original guards' hostile list |

The original layer-1 capabilities reused working code. No capability was invented
without one: there is no `fire_immune`, because `mc-core` never consumed the data
flag `EntityTypeFlags::FIRE_IMMUNE`. Built-in vanilla behaviour is unchanged.
The type lists moved, unedited, into one function, `blueprint::vanilla_capabilities`.
Vanilla blaze, snow golem and strider are also water-sensitive, but they did not
take water damage before this change. Turning on `hurt_by_water` for them is a
separate parity change.

Wall-climbing contact is an ephemeral movement result, not a persistent entity
flag: `entity_motion::step` reports a real loaded horizontal obstacle and
`mob_fall::after_move` resets the accumulated fall distance, so separate
downward segments while climbing never add up to a damaging fall. It grants no
fall immunity: a detached free fall still damages a spider on landing.

Slime and magma-cube locomotion is the `hops` capability family (`hops`,
`hop_delay_scale`, `hop_lift_per_size`). Its cadence is a deterministic phase on
the absolute tick clock rather than vanilla's delay counted only while grounded,
so a hop tick that lands mid-flight is not a launch; there is no jump in water
or lava.

Food temptation (`temptable`) and juvenile following (`follows_adults`) run on
the existing AI decision cadence, below panic, leash and active courtship, over
immutable player inventories and entity positions, with the existing
collision-aware direct steering (not full obstacle navigation). `temptable`
needs resolved `breed_food`; a custom mob does not inherit food from its
presentation type.

Crossbreeding is a reciprocal data relation, not a horse type check in the tick.
Both parents must name each other's blueprint key and the same registered child;
same-blueprint pairs retain their ordinary `offspring`. Merge checks the pair
again and refuses self-pairing, an incorrect child, lost eligibility or separation
of three blocks or more before cooldowns or spawn custody change. Horse/donkey
rules are assembled once with registry-resolved ids; mule sterility is unchanged.

Logic unique to one boss or special mob stays type-keyed on purpose. This covers
enderman stare anger and teleport dodging, the dragon fight, the wither, warden,
raids, piglin bartering, bees, allays, copper golems, creaking, villagers and
dolphin toys. The appendix gives the reason for each. Their dedicated attack goals
(`BlazeBurst`, `SiegeShot`, ... `VexLife`) keep per-type retained state, so data
blueprints cannot use them.

### Identity and client presentation

The protocol cannot add entity types. A data-defined blueprint therefore names a
vanilla living type in `presents_as`. Its key is
`CUSTOM_TYPE_FLAG | ordinal << 16 | wire_type_id`. All tick behaviour reads the
blueprint through that key (`CoreRegistry::blueprint`, O(1) dense index). Name
checks for vanilla-specific behaviours never match a custom key, so a custom mob
does not inherit, for example, bogged poison arrows. `blueprint::wire_type_id(key)`
maps the key back to the presentation type. `EntityStore::wire_view` sends that
type to clients, and `contact_hazards` uses it to decide whether the mob is living.

Limits that follow from presenting as a vanilla type:

- Clients render, animate and play the sounds of the presentation type. A flying
  "creeper" shows the creeper model and walk animation in mid-air.
- The body dimensions come from the presentation type, so server and client
  hitboxes agree.
- Entity data is sent only when it fits the presentation type's wire layout. For
  example, the swell fuse metadata (`CREEPER_SWELL_DIR_INDEX`) is written only when
  the mob presents as a creeper; any other presentation keeps the fuse on the
  server. Writing a creeper field into another type's layout would break client
  decoding.
  Crossbow charging follows the same rule: only a carrier whose layout owns the
  charging accessor (Pillager, Piglin) receives it, and skeleton or zombie
  carriers publish charged equipment without inventing one.
- Vanilla kill/riding statistics stay vanilla-typed: a custom key does not
  impersonate its presentation type. Plugin entity events report the custom
  namespaced id.

### Validation: bounded, fail closed

`MobBlueprintDef::admit` turns a JSON definition into a blueprint. Any field
outside its bound is a load error that names the field. Nothing is clamped, and a
rejected definition adds nothing to the registry.

| Field | Bound | What it bounds |
| --- | --- | --- |
| data-defined blueprints per registry | ≤ 64 | registry size and dense index |
| `goals` | 1..=8, priority 0..=15, no duplicates, only `flee_fire, melee_chase, melee_attack, wander, swim, idle, ranged_attack, swell` | per-mob goal evaluation |
| `max_health` | 1..=1024 | vanilla attribute ceiling |
| `speed` | 0..=16 blocks/s (0.8/tick) | swept-collision length per tick |
| `attack_damage` | 0..=100 | gameplay sanity (warden 30) |
| `sight_range` | 0..=64 blocks | target search: at most 9×9 target-grid cells per query |
| `attack_reach` | 0..=24 and ≤ `sight_range` | ranged/fuse start distance |
| `armor` / `knockback_resistance` | 0..=30 / 0..=1 | vanilla attribute ranges |
| `explodes.power` | 0.5..=6.0 (charged creeper) | 1352 rays × at most about 35 steps; entity radius 2 × power |
| `explodes.fuse_ticks` | 10..=600 | at most one blast per exploder per 10 ticks; the exploder dies |
| `swell` ⇔ `explodes`; `swell` excludes `ranged_attack` | — | each goal has the data its executor needs |
| `presents_as` | vanilla `Living` contract, not `player`, not `ender_dragon` | client decoding; the client dragon creates eight part entities at wire ids parent+1..=8, and only `end_fight` reserves them |
| `presents_as` body | half width ≤ 2.0, height ≤ 6.0 (the giant, height 12, fails) | the contact-hazard scan envelope (`contact_cells` clamps there), swept-collision cells and spawn-clearance checks per mob |
| `movement` | not `item`, `player` or `projectile` | — |
| `category` | vanilla `MobCategory` name | despawn rules |
| `loot_table` | must exist in the vanilla entity loot catalog | — |
| `id` | not in the `minecraft` namespace, ≤ 128 bytes, unique | — |

Data-defined blueprints get `spawn_weight = 0`: no natural spawning.

### Data sources

- Built-ins: `vanilla_blueprints` and `vanilla_capabilities` Rust tables.
- External: JSON, as for `assets/blueprints/*.json`, work recipes and block
  tools. Only `MobBlueprintDef::from_json` → `CoreRegistry::register_blueprint`.
- Layer 2: `krasnokamen:plugin@0.9.0` `startup-contribution` field
  `mob-blueprints: option<list<string>>`, ≤64 strings/package, ≤16 KiB each.
  Require plugin ID namespace. Sort full deployment by ID and admit before
  opening world. `world_identity` pins effective definitions and keys; reject
  changes/removals. Omit empty field to preserve vanilla identity bytes.
- Native capture/replay keeps custom ID. Anvil writes `presents_as` and custom
  `krasnokamen:MobBlueprint` for interchange, not native restart behavior.
- Proposed operator directory would reuse validation and startup order.

### Cost accounting

Guest fuel bounds callbacks, **not** native tick work. Equivalent mobs use the
same executor and cost. Per-mob/blast bounds matter: `explosion::hurt_entities`
scans all world entities per blast, also for vanilla creepers.

- No natural spawns. `SpawnEntity` retains command bounds and
  `MAX_SPAWN_ENTITY_TYPES` allow-list (32).
- Cap live custom mobs at 1,024 per **defining** plugin namespace across all
  dimensions, regardless of requester. Death releases credit. Reserve size²
  for splitters (16 initially at size 4): at most four half-sized children
  cannot exceed the reservation.
- This protects the shared tick, not a budget guarantee. D45 (2026-11-19)
  permits revision after measurement; retain the cap until then.

### Layer 3 sketch (not implemented)

- Batch events (hurt, acquisition, fuse, capped interval) once per plugin per
  tick, never per mob. Return intents via existing plugin → command → intent
  admission, never direct mutation.
- `PluginLimits` bounds guest fuel, epoch and memory (`fuel_per_call`,
  `epoch_ticks_per_call`). Separately bound host events, bytes and intents
  (`events_per_batch`, `hostcall_bytes`, `commands_per_call`).
- Skip intervals for over-budget owners rather than stalling native work.

### Sensors: batched broad-phase, goal-based retention

Step 1 uses the existing per-tick index, not a new sensor runtime. The radius
bounds above apply. `TargetGrid::batch` builds immutable candidate slices before
the worker join, at the largest requested radius in each consumer cell. Empty
classes allocate nothing. Small target tables are filtered once per cell rather
than first building a target index. There are no persistent wake subscriptions.

- **Step 1.** Batched broad-phase over the existing per-tick
  `target_grid::TargetGrid`. For each occupied 16-block cell, build one candidate
  list per target class per tick from the cells within the largest admitted radius
  (`sight_range` ≤ 64 means at most 9×9 cells). Each mob in that cell then makes
  exactly the same acquisition selection as before (`TargetGrid::nearest_within`):
  exact 3D distance ≤ range, caller acceptance, class chain order, table order on
  ties. Existing LOS checks stay at their original goal-specific stage; visibility
  is never cached per cell. Seeded batched/unbatched equivalence tests include
  negative cells, boundary radii, mixed ranges, per-mob visibility predicates and
  class ties. The fence applies to acquisition, not to intentional retention of
  a previously chosen target when another candidate becomes nearer.
- **Target retention by event.** A chosen target stays chosen until an event drops
  it: target died or despawned, target left `sight_range`, or the mob was hurt by
  another attacker (revenge). The retention test is an exact per-tick
  distance/liveness check on one target, not a search.
  This is transient `HostileState` memory for generic MeleeChase/RangedAttack/Swell
  goals; native special brains and enderman anger keep their existing owners.
  Committed damage pushes revenge, excluding creepers and slimes, which lack
  HurtByTargetGoal. Ranged/fuse executors use the same retained target rather
  than independently switching to a nearer player. Player eligibility/session
  changes, no-AI, peaceful and the existing night-only gate also invalidate
  memory. Player-created golems never retain a player. Missing targets are
  searched on ordinary decision cadence; same-cell movement needs no wake event.
- **Persistent wake subscriptions: later option only.** Here mobs with no
  candidate sleep until something wakes them. This is allowed only after a
  dense-combat measurement and a complete list of invalidation sources:
  - a target enters the radius *inside the same chunk or cell*
  - a target leaves the radius
  - LOS opens or closes after a block is broken or placed (explosions, pistons,
    falling blocks, doors)
  - a target spawns, despawns, dies or respawns
  - teleport (commands, pearls, chorus fruit)
  - dimension change
  - game mode or session lock changes
  - the subscriber's own movement
  - local block/sky light and weather/daylight changes for `dark_aggro_only`
  - difficulty set to peaceful

  Subscriptions that fire only when a target crosses a chunk boundary would miss
  most of these. The main risk is a missed wake: a mob that ignores a player
  standing next to it. The guard is a seeded differential test that runs the same
  scenario (random walks, teleports, LOS block edits, spawns and despawns, game
  mode and dimension changes) with per-tick search and with subscriptions, and
  requires the same target per mob per tick.
- **Cost model.**
  - Quiet world, no player near: target tables are empty, so `has_live_targets`
    already skips specials and every chaser query hits an empty table. The
    broad-phase saves nothing. Remaining think cost is the AI cadence, which the
    rest/sleep work addresses, not sensors.
  - Dense combat, 20 players against 1000 mobs in about 4×4 chunks: the
    20-player table is below `MIN_INDEXED` (32), so the old path made **no cell
    walks**: it scanned the table per mob. Batched acquisition performs about
    16 broad phases, then still up to 20k exact checks. On subsequent ticks,
    retention replaces those searches with 1000 one-target validations. Quiet
    empty-table scenes have no broad phases to save. The ignored
    `sensor_bench_tests::sensors_release_entity_phase_dense_and_quiet` fixture
    measures the whole entity phase on both revisions.

Removal boundary: omit `TargetGrid::batch` to restore unbatched acquisition
without changing choices. Retention is a separate intentional gameplay change,
not a claim of equivalence with unconditional nearest-target switching.

## Consequences

- One behaviour has one executor and one data switch. A new vanilla mob that
  shares a behaviour sets a flag in `vanilla_capabilities` instead of adding a
  type check.
- `CoreRegistry::blueprint` is O(1) through a dense index instead of a linear
  scan. Registry mutation goes through `register_blueprint` (and the test-only
  `retain_blueprints`), which rebuilds the index.
- Native capture and journal recovery resolve custom names through the blueprint
  registry; startup identity pins those keys. Offline recovery loads the same
  deployment definitions before decoding entities. Anvil export maps custom
  records to their vanilla presentation id instead of dropping them.

