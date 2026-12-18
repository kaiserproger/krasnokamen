# Mutation routes

Ownership, not test results: [ADR 0013](../decisions/0013-core-model-v2.md),
[state](state-ownership.md), [runtime](runtime.md).

## Player actions and inventory

1. `mc-edge` decodes and sequences packets for an authenticated live session.
2. Core admits owned inputs. `tick/input/` routes sessions, movement,
   interaction, combat, inventory and social actions.
3. Validate live entity/session, reach, held stack, revisions, world state and
   custody. Include consumed resources and dependent effects in one footprint.
4. Merge deterministically against accumulated state. Reject stale/conflicting
   footprints whole, without partial debits or credits.
5. Commit accepted state and post-images together. Edge projects ordered
   outcomes and current world, repairing predictions, never adopting them.

Menu transitions close or refund window-zero cursor and crafting inputs before
opening another menu. Block-container clicks refuse and close a menu when its
loaded storage no longer matches its slot count, including an unavailable
double-chest half. Pickup rechecks collector liveness after damage; a partial
allay pickup journals the ground remainder with the allay credit. Dimension
travel removals become durable tombstones only if the entity is not live in
that dimension at the journal boundary, preserving same-tick round trips.
Dig and block use check native reach and protection before committing custody.

## Component operations and build hooks

Wasmtime processes components outside tick through bounded `mc-script` values.
Core rechecks opaque operation/session/generation IDs and state at apply. KV,
effects and receipts share WAL/checkpoint. Callbacks follow successful append,
not fsync. Unsupported hooks fail startup ([plugins](../PLUGINS.md)).

`before-build`:

1. Edge requests a native read-only plan and off-tick handler chain. FIFO
   orders earlier moves/hotbar changes first. Explicit wake lets an idle owner
   retire metadata fences and answer ready previews without an extra tick.
2. The 100 ms deadline includes queueing, ends at host answer and never renews.
   Timely approval can await merge. Freeze click orientation and ray origin.
3. Consume once after live source/roster, native state, plugin KV, reach,
   occupancy and support checks. Refusal repairs prediction without world edits.

Keep receipts for world lifetime: replay original outcomes, refuse conflicting
reuse. Eviction requires durable refusal of older IDs. Required completions are
bounded and fail closed; observations count and drop newest separately
([persistence](persistence.md)).

## Block entities, leaves and sign decoration

Block/random/scheduled work runs through native core authority. Leaves use
cell-local scheduled distance changes and native random decay, not a whole-world
foliage scan. Sign edits validate the editor's block/session/revision and retain
side-aware dye/glow/wax semantics. Block-entity NBT post-images share the tick
journal and native chunk checkpoint; Anvil export carries their interchange
representation. Native tests are not graphical acceptance receipts.

`tick/hydration.rs` owns pending block-entity hydration after residency or
storage changes. Mutation owners must use the native block-write and hydration
paths rather than creating a competing cache; block-entity post-images and
chunk updates must describe the same committed state.

`/data` edits to existing block entities preflight against their resident owners:
inventory reservations, unopened loot and live clocks must survive an unrelated
metadata edit. Placement installation is for replacing a block entity, not
editing one in place.

Composters have two write phases. Direct player use (`composter::use_on`)
and approved fills (`tick/build.rs` → `tick/merge.rs`) stage the level before
`tick/dimension.rs` copies the merge list. A hopper acts **after** that copy:
use `redstone::set` with the block phase's writes, not the copied prefix of
`merge_block_writes`. Otherwise the two debits survive but the earlier level
can overwrite the later one. Maturation also replaces the earlier level in
that list. Hopper writes occur after redstone's neighbour pass, so notify
neighbours for each actual level change. A slot notification alone misses
observers and comparators reading through a conductor.

Fluid spread cannot wash kelp or seagrass because their liquid containers
refuse it; lava bucket placement may replace those non-solid blocks instead.

## Commit, publication and restart

Journal one tick change set and publish its immutable snapshot. Edge workers
project per viewer within credit. World delivery may reconcile newer snapshots;
player results stay ordered and bounded. Packet failure never undoes commit.

Journal worker writes batches and frozen checkpoints. Recover from native state
plus WAL; unflushed player/world/plugin tails can roll back together. No plugin
journal or Anvil fallback. Offline conversion preserves sources, requires new
destinations and emits receipts.

## Harness lifecycle

`python3 -m tools.harness run PROFILE` validates the registered profile and its
prerequisites, owns server/client/Weston lifecycle where needed, and records
`passed`, `failed`, `prepared` or `interrupted` plus commands/logs/errors under
`.analysis/validation/`. Every actual server launch uses `krasnokamen`; there is
no variant selector. Preparation and timeouts never count as gameplay passes.
See [AGENT_TOOLING.md](../AGENT_TOOLING.md#harness-entrypoint).

## Extending this map

A domain-specific route must name provenance, bounded admission, live fences,
full resource footprint, authoritative writer, commit/unknown-outcome boundary,
publication, recovery source and exact test scope. An old receipt is not
current verification.
