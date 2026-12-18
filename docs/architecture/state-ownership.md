# State ownership index

Who writes each kind of state, who reads it and where it persists. Authority is
defined by [ADR 0013](../decisions/0013-core-model-v2.md). See
[runtime.md](runtime.md) for execution boundaries and [mutations.md](mutations.md)
for routes.

| State | Authority / writer | Readers and projections | Persistence boundary |
| --- | --- | --- | --- |
| Player inventory, cursor, held item, survival and experience | `mc-core` native input/merge and gameplay modules | immutable player results; edge menu and wire caches | same tick WAL and native checkpoint as related effects |
| Player pose, combat and entity lifecycle | native core entity state and intent merge | edge tracking and per-viewer movement; never an alternate entity store | entity/player native post-images in tick WAL/checkpoint |
| Mob/player mount relation | vehicle row owns rider UUID; `mounts` rebuilds rider reverse link and passenger projection | rider/vehicle motion and edge passenger packet | `krasnokamen:Riders` in checkpoint and native WAL image; duplicate riders, self-riding and nested vehicles refuse recovery |
| Blocks, block entities and physical containers | native core block/input/merge phases | immutable chunk views, client block/menu projections, admitted plugin observations | native chunk/block-entity post-images and checkpoint fences |
| Scheduled block/fluid work | native core scheduled queues | gameplay reads and offline interchange | absolute native deadlines in WAL/checkpoint; Anvil export translates interchange delays |
| World clock, weather, rules and dimensions | native tick owner | edge time/weather packets, console/admin reads | native domain images in the same tick stream |
| Plugin KV, operation receipts and native plugin effects | native core plugin admission/merge | component callbacks and immutable observations | same native tick recovery boundary; no independent plugin state files |
| Native NPC work, custody and settlement operations | native core admitted operation paths, including [settlements](settlements.md) | guest policy receives opaque handles and outcomes | native records/effects journaled with their owning tick |
| Starter storage chest grants | global tick-owned `settlements/starter_chest.rs` granted counts; moved with global custody between dimension phases, never reset by town removal | founding admission compares lifetime grants with current owned towns; the per-dimension ownership view is derived and never persisted | `settlement_chest/<uuid>` native row and absolute root `StarterChestGranted` WAL image, in the same batch as the chest's dimension-wrapped block/container effects |
| Settlement migrant in transit (household or lone resident between two settlements) | `settlements/transit.rs` ledger, one record per unit ([ADR 0023](../decisions/0023-offscreen-settlement-simulation.md)); no world entity exists for a member while its record does | `settlement info` and policy read `inbound`/`summary`; the migration policy receives the `Arrival`s `transit::tick` returns in the same tick; offline census and crash-copy custody census | `transit/<uuid>` checkpoint row and `Transit` tick-WAL image; recovery refuses a UUID held both as an entity and in a record |
| Other plugin product policy | deployed component in its own repository | UI and guest callbacks | persisted only through admitted native plugin storage operations |
| Connection/session and Loader negotiation | `mc-edge` | routing, auth state, held wire baselines and queue credit | connection-scoped, not gameplay persistence |
| Immutable content tables and definitions | validated startup data / native registry | gameplay, worldgen, wire encoders, component declarations | external licensed content cache; world identity rejects unsupported state |
| Selected datapack container loot | datapack worker compiles; native tick installs a registry snapshot | first-open container owner, loot commands, chunk readers | selected pack files plus native unresolved table/seed or rolled inventory; never roll-time JSON/filesystem access |
| Validation run and owned processes | canonical `tools/harness` | agents/CI inspect receipts | one `.analysis/validation/<stamp>-<profile>-<id>/result.json` plus command logs |

Reloadable container loot belongs to `CoreRegistry`, not shared startup tables.
Worker layers namespaced chest/generic tables and recompiles after filters and
overrides. Reject unsupported conditions/functions, missing references or mixed
`functions`/`function` and `modifier`/`type` spellings before publish.

If a saved table disappears, use vanilla `LootTable.EMPTY`: warn once with ID,
consume reference and seed, generate nothing. Applies to blocks, vehicle open,
hopper transfer and death; allow destruction. Keep first-open rolls in native
block-entity/WAL custody. No general modpack compatibility claim.

## Tick and wire clocks

| Clock | Meaning |
|---|---|
| `WorldSnapshot::tick` | Native frame/WAL order, including held frames |
| `WorldSnapshot::game_time` | `TickControl::game_ticks` for edge `SET_TIME`. Advances once per simulated step, never when held. |
| `day_time` | Independent daylight clock and client rate |

Climate stores what stays constant: held-tick count while running, game age and
first uninterrupted hold output `held_since` while held. Last running boundary
is `held_since - 1`. No per-frame WAL. Restore even before first tick, not
session-only freeze/step requests. Refuse legacy Held without boundary. Older
clockless images use frame as age.

Before folding entities, derive global running prefix `R(t) = t - H(t)` from
unrouted Overworld climate. Keep through streamed folds and final projections.
Use on every dimension's active chunk intervals and compact paths. Villager age
and conversion use running elapsed. Bridge fresh Work/sleep anchors to last
running boundary; never revive stale anchors or expired panic deadlines. Reject
ambiguous same-mode counters and conflicting boundaries. Do not retime daylight
or native absolute deadlines.

Catch-up debt stores a native anchor `L` and the held prefix `A = H(L)`.
Activation at output `T` owes `max(0, (T - 1 - L) - (H(T - 1) - A))`, excluding
both held frames and activation itself. Live, block-only and cancellation
writes advance both anchors together. Active recovery/checkpoint images use
one global recovered prefix for every dimension; inactive anchors and
outstanding `remaining` debt do not project. Only running ticks spend debt.
Accepted external edits and item births still cancel old debt while frozen.
Native extras retain the optional `KrasnokamenSimHeldTicks` Long, including
zero, and newer manifest/WAL authority supersedes older native extras.

Climate also retains a constant `sim_debt_anchored_since` tick. An unflagged
legacy running world with `H = 0` upgrades after its entire old tail is folded;
the first new output tick starts the epoch. Missing older anchors mean zero
exactly. Unflagged held/nonzero-prefix worlds refuse ordinary recovery, as do
anchorless WAL images at or after the epoch or a writer removing the epoch.
No ordinary open scans cold chunks or guesses a held prefix. Historical
pre-c9c13b37 restarts that reset `H` can already have overstated running time;
the exact upgrade does not repair that history or already-accrued legacy debt.
For unchanged running clock/debt state, capture/load/capture preserves the
stored bytes. Owned metadata updates preserve field positions; online-player
to offline-player session-clock normalization is a distinct state change.

### Mob death and corpses

`tick/damage.rs` commits death once (`alive = false`, event 3, loot, equipment
and XP). `EntityStore::begin_dying` starts corpse time. Only `tick/dying.rs`
moves corpses (gravity and lethal knockback), then broadcasts event 60 and
removes after 20 simulated ticks. Publish health 0. Exclude from damage,
interaction, targets, pushing, pickup, caps, AI and fighting; count as dead.
Players use respawn. Remove vehicles, frames, paintings and armor stands immediately.

Differences from vanilla:

- Slime splits and oozing, weaving and wind-charged effects run at durable
  death, not `LivingEntity.remove`.
- `mounts::death` ejects riders; `mounts::tick` unlinks dead riders. Vanilla
  waits for removal (`Entity.baseTick`, `setRemoved`).
- Advance regardless of chunk activity; vanilla advances `deathTime` only
  when the entity ticks.
- `bees.rs` removes stung bees after 1200 ticks without corpse, event or loot.
  Vanilla uses ordinary `hurtServer(generic, getHealth())` death.

Persistence: [corpses](persistence.md#corpses).

Staged battle action state and battle factions on the wire are described in
[battles](battles.md#combat-state-and-actions).

## Spectator cameras

- **Binding:** `/spectate` and battle named-follow share transient native
  camera state in immutable snapshots. Follow target for residency, ignore
  viewer movement and sync only on binding change. Death/disconnect releases.
- **Intent:** only battle persists names, never entity-ID bindings. Retry a
  returning target or respawned viewer on the same connection. Restored names
  wait offline; stop, sneak, viewer Leave (before removal) or mode exit cancels.
  Mark re-arm only after equipment replacement. Retry refused attempts on same
  connection; successful respawn equipment prevents extra reconnect re-arm.
- **Travel:** resolve names/UUIDs globally. Transfer viewer before binding.
  Follow target through dimension change then release. Explicit successful
  teleport also releases; refusal does not. Project invisibility without
  particles and retain potion state.
- **Delivery:** world FIFO release → remove → pair → bind. Keep delivery debt
  under pressure. Use shared global roster modes and camera ownership. Ordinary
  viewers never track spectator bodies; spectators track only self-camera player
  bodies. Revisit paired and hidden players on either input change, not mobs.

## Mount custody

**Authority:** vehicle's ordered bounded UUID list. Derive reverse links and
passenger entity IDs. First live rider steers. `mounts::live_riders` alone
determines control, AI, leash follow, breeding, despawn, portals and battle
occupancy. No cached mounted flag. Only camel (3, `Camel.canAddPassenger`) and
happy ghast (4) have multiple seats.

- Native images and offline animal `krasnokamen:Riders` retain list. Reject
  duplicates, excess seats, legacy scalar `krasnokamen:Rider` and WAL `rider`.
  Replay rejects UUIDs shared across vehicles.
- Missing bodies (including mobs; kind not stored) keep indexed pending claims
  across idle ticks, not occupied seats. Live Ride removes actor from other
  vehicles in dimension, clears target's absent and duplicate actor claims,
  then adds. Leave/dismount, death or known invalid passenger clears its own
  link without disturbing other seats.
- Join and plugin-login unlock call `mounts::join`. Active vehicle ticks also
  rebuild links and passenger projections. Same-dimension reseating ignores
  distance/activity and brings player to vehicle by policy, not vanilla parity.
- Dimension travel clears live and pending seats but keeps chest/cargo. Later
  claimant joins at saved position. Death ejects and drops custody.

WAL: `happy_ghast_admission_leave_and_reconnect_survive_wal_recovery`
(`crates/mc-core/src/mounts_persistence_tests.rs`). Native tests also cover
reclaimed seats, first-live steering, plugin unlock, competing claims and
seated `Core::shutdown`.

## Container openers

Per dimension, `redstone::custody::OpenContainers` owns transient menu and
native openers. Derive cell counts for weathering and trapped power including
both double-chest halves. Only menu viewers receive projection. Removal or
travel ends membership. Persist items in container slots/equipment only.

Block log, `/loot` and plugin writes refresh viewers only for matching storage
shape with every cell resident. Share checks across clicks, recipes, refusals
and refresh. Either cold half closes the menu then resyncs window 0 to undo
predicted stack/cursor edits. A cold anchor skips refresh and closes on first
click. Never send partial inventory.

Copper golems use native transfers and keep containers open 60 simulated ticks;
freeze holds deadline. Expire before random ticks. After closures/removals one
commit-tail emitter publishes final regular/trapped/copper chest and shulker
lids using existing dirty/recipient scratch and block-event encoder.

## Container checkpoint capture

Preflight materializes and hydrates custody before freezing slots. Per dimension
index **all** frozen owners once, including clean neighbours in dirty chunks.
Borrow inventories, retain input order and use Euclidean division on both axes.
This index grants no authority.

Healthy residents: one pass over live keys, lookup per dirty chunk and project
matches only (`O(B + D + M)`). Empty buckets clear stale typed chests/furnaces;
retain unopened loot without live owners. Preserve opaque bytes, never infer
type by slot count. Keep quarantine refusal.

Use COW chunks and revision ACKs. Only WAL-gated writer commit advances manifest
and permits pruning. Stale ACKs cannot clear newer inventory. Player/container
images share that fence in all three dimensions.

Measured effect (one BASE/AFTER pair, release-test pins `53e3a2cae5f7-d3518158`
and `53e3a2cae5f7-3ecc759c`, medians of three samples, chunk capture only, not
the writer, fsync or end-to-end checkpoint latency): 2,000 dirty chunks with
10,000 disjoint live owners took 21.759 ms before and 0.130 ms grouped; with no
live owners the grouped path was 0.008 ms slower, within noise.

## Rules

1. Only native gameplay writes authoritative world/player/entity state. The edge
   submits authenticated inputs and projects outcomes; it cannot repair a refusal
   by committing its own speculative candidate.
2. Intents validate their complete footprint against accumulated merge state.
   Credits, debits, lifecycle changes and dependent effects succeed together or
   are rejected together.
3. Immutable snapshots are observations, not locks or writable state. Reader
   retention never blocks tick progress.
   Entity wire views consume the store's mutation-owned candidate IDs and compare
   complete after-images before changing persistent rows. Images occupy dense
   64-row copy-on-write pages; identity-to-slot lookup is Fx-hashed and shared
   unchanged through ordinary motion. Spawn/removal copy that index at most once
   per retained publication; removed slots are reused. The separate ordered
   chunk/ID index preserves publication order and changes only on spawn, removal
   or chunk crossing. Equal candidates copy no pages and do not advance the wire
   revision. This replaces per-row persistent-tree updates, not gameplay or WAL
   ownership; revert the collection together if snapshot/order parity fails.
4. Publication is not the commit point. A lost packet does not undo an effect;
   reconnect/reconciliation uses current authority, not client speculation.
   `ViewerState::player_profiles` owns the connection's delivered profile baseline.
   Replacing a tracked player's profile retains removal and spawn debt while
   visible, even when the core snapshot revision is unchanged. Camera release,
   body removal, pairing and camera rebind share the world FIFO in that order;
   reliable roster delivery must not overtake camera release with a removal.
   Queue credit may defer that replacement, but must not discard it.
5. Append completion is not fsync durability. A crash may lose an unflushed tail,
   but does not recover different tick boundaries for player and plugin/world data.
   Entity UUID tombstones are terminal. Hive entry transfers bee state into the
   block entity and retires the active body; release assigns a fresh UUID, as
   vanilla does when stripping occupant UUIDs. Retained native hive images may
   preserve gameplay state, but cannot restore a retired body's identity.
6. Plugin code owns policy, not native pointers, entity slots, region keys or
   custody authority. Revalidate live session/generation/revision at native apply.
7. Names alone are not evidence: inspect the owning symbol before changing a
   specific mutation or claiming a test covers it. Old receipts do not prove
   current behaviour.
8. Every cross-thread queue is bounded in bytes or items, or it has a written
   reason and a counter. The tick→edge reliable handoff charges
   `outbox_queue_bytes` (256 MiB; two documented
   exceptions — an oversized batch alone in an empty queue, and the halt's
   terminal `Disconnect` batch), warns once per 8 MiB crossing (re-armed below
   4 MiB), and a non-empty queue that consumes no batch for 10 s halts the tick
   fail-closed. A refused push never blocks and never drops a reliable message
   (`crates/mc-core/src/core/outbox.rs`,
   [persistence](persistence.md#hazards-and-defense-layers)).
   The same rule's other channels are bounded elsewhere or by construction: the
   journal work queue by `JOURNAL_QUEUE_BYTES` and 128 slots, the per-connection
   reliable queue by 512 frames, and the handle's request channels
   (`checkpoint_tx`, `backup_tx`) carry one request per caller that is blocked on
   its reply, so their depth is the number of concurrent waiting callers.

## Entity wire publication optimization

Effect of the dense pages of rule 3: historical isolated 100k-row
microbenchmarks reported 8.65–8.92 ms versus 57.48–58.53 ms for moving-row
publication; this excludes gameplay, edge and other server work and is not a
TPS claim. The fence is snapshot and ordering parity (rule 3).

`crates/mc-target-grid/src/lib.rs` addresses repeated linear scans by building a non-authoritative
per-class nearest-target index only above its consumer and table thresholds.
Its first-minimum equivalence fence, test and linear fallback are documented in
the source. Historical release horde measurements with 10k zombies, 5k
villagers and 100 players reported entity-phase p50 74.1 to 13.5 ms; host load
varied, and this is not a whole-server throughput guarantee.

Ordinary melee hostile target memory belongs to `hostile.targets`, not the
battle roster. The zombie/shared melee blueprint does not schedule fire panic:
vanilla `Zombie.registerGoals`/`addBehaviourGoals` has no `PanicGoal`. Daylight
burning must leave normal survival-player acquisition and pursuit eligible;
animal panic and explicitly authored fire-fleeing goals remain independent.

`MC_CORE_PHASE_LOG` diagnostics use the tick's `Laps` collector for both
per-callee laps and already measured phase/journal/contact spans. Recording a
known span does not advance a lap boundary. Disabled collectors allocate
nothing; the `phase ms:`, `tick outer ms:` and `journal build ms:` summary
prefixes and field units remain compatible with the coreperf log reader.
These opt-in log records do not replace authoritative `TickTimes` telemetry.

## Recurring allocator and farming projections

Villager threat and pickup projection visits entity bodies only in neighboring
chunks of resident villagers, preserving the original sensor-order tie break.
The 15-block threat and 1.425-block pickup bounds fit this neighborhood.
Golem detection gathers its 16-block neighborhood at the existing 100/200-tick
cadence after brain motion, so moving residents still see current nearby golems.
The static golem identifier is parsed once, not on idle ticks.

POI eligibility bootstraps once, then consumes the world's pushed revision and
unload events. The existing bounded FIFO scan and live claim validation remain
authoritative; direct owner fixtures must deliver revision events too.
Farming caches the active resident chunk order behind `active_revision`, prunes
evicted eligibility on that fence, and visits only set section-eligibility bits.
Block edits still invalidate section masks through each chunk's wire revision;
uncommitted overlays do not enable previously inert sections.

