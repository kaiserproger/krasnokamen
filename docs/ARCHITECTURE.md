# Krasnokamen core architecture

`mc-edge`'s `krasnokamen` serves Minecraft Java 26.1.2–26.3 (775–777).
`mc-core` speaks 26.3. The edge translates older sessions one step at a time
using endpoint caches from `content import`
([ADR 0015](decisions/0015-multiversion-protocol-translation.md)).

[ADR 0013](decisions/0013-core-model-v2.md): entity workers read immutable
snapshots and emit intents. The tick owner validates and merges them. World,
player and plugin effects recover together. The edge can reconcile delivery to
a newer snapshot, never accept client prediction as authority.

## EVERYTHING IS A VECTOR

[Decision K9](../DECISIONS.md#core-model) applies to the whole data path,
not just numeric loops. Design new work and changes to existing paths this way:

1. **Gather** bounded batches from the owning tables. Borrow columns, retain
   stable identities and original order, and mask absent, inactive or invalid
   lanes. Reuse scratch space. A lone command runs immediately as one lane;
   never wait for a full batch or allocate a vector just to wrap a value.
2. **Compute** on explicit inputs. Group shared reads by locality. Compact
   surviving lanes with their keys; mask the tail. A kernel returns decisions
   or deltas, not world mutations. Name what would cross a CPU/GPU boundary
   and when it must be available. The contract does not require a GPU.
3. **Apply** in the original semantic order, not completion order. Keep
   authority, RNG consumption, transactions, notifications and WAL with
   their current owner. If an earlier action changes a dependency (including
   an absent item or a newly opened route), resolve the later action against
   the current state under its original rules. Never silently drop an action
   or charge twice. Keep dependent steps serial where ordering requires it.

For example, players can share item-position columns and candidate masks.
Two players may select the same last item. Only the inventory owner can
decide who receives it, what remains and which changes survive restart.

Check empty, partial and contested batches against the same player-visible
outcomes. For speed claims count completed work, including AI decisions,
and measure gather, compute, transfers, scatter, revalidation and backlog
drain together. Report latency through application, not just kernel time.

## Composition

Paths under `crates/`. The edge owns CLI, config, connections, authentication,
decoding and viewer presentation. Core owns gameplay state, session checks,
scheduling, admission, dispatch, execution, custody, tick order, commits,
publication, WAL, native codecs and checkpoints. Extracted rules and values
do not transfer those responsibilities
([split plan](decisions/0021-build-time-and-crate-split.md#d124d128-crate-cuts-hub-value-types-down-then-domain-crates)).

| Leaf | Responsibility |
|---|---|
| `mc-block-ticks` | Scheduled block tick checkpoint/WAL images, not queue validation |
| `mc-blueprint` | Species, movement classes, goals, sensors, parameters, capabilities and vanilla tables |
| `mc-entity-motion` | Bounded locomotion, collision and facing, not move admission |
| `mc-villager` | Serializable kinds, professions, activities, offers and gossip; offer validation and pricing |
| `mc-target-grid` | Non-authoritative nearest-target index over borrowed ordered tables; rebuilt per tick, checked against linear scan |
| `mc-item-perf` | Counters, sharded timing and phase logs for item motion, entity views and natural despawn; old core namespace only for tests |
| `mc-inventory`, `mc-survival` | Player inventory, menus, crafting and stations; health, hunger, air, falls, damage reduction, experience and melee |
| `mc-books` | Bounded book validation and replacement-stack encoding (`mc-data`, `mc-nbt`) |
| `mc-command-args` | Dependency-free coordinates, parsing and shared errors |
| `mc-command-feedback` | Literal/translated components and translation-key classification (`mc-nbt`) |
| `mc-command-snbt` | Bounded shared value and prefix reader (`mc-nbt`) |
| `mc-command-nbt-path` | Path parsing, selection, mutation, result projection and feedback (`mc-nbt`, `mc-command-snbt`) |

- **Offline, above core:** edge routes Anvil import/export, native census and
  probes to `mc-world-conversion`; pregeneration, prune/compact and generation
  upgrades to `mc-world-tools`. Neither is a core dependency, even in tests.
  `native_checkpoint` retains recovery. Offline and live generation share
  `mc-chunk-loader`'s immutable source and worker pool, not tick callbacks.
- **Shared:** `mc-protocol`, `mc-data`, `mc-world`, `mc-physics`, `mc-worldgen`,
  `mc-nbt` provide codecs, content and world logic. `mc-domain` values have no
  transport, persistence or runtime dependency. Server and replay scanner share
  dependency-free vanilla reach geometry in `mc-melee-range`.
- **Extensions:** `mc-plugin-host` and `mc-script` isolate component execution
  and bound admission; `mc-loader` owns the wire contract.
- **Tooling:** `mc-vanilla` controls vanilla processes and registry capture
  for import and tests; `mc-test-harness` owns wire probes, replay validation
  and differentials; `xtask` owns code-health and generated navigation.
- **Build only:** `workspace-features` unifies third-party features for
  `mc-edge` normal and `mc-core` dev dependencies only. No runtime state,
  Krasnokamen dependencies or coupling of standalone leaves
  ([ADR 0021](decisions/0021-build-time-and-crate-split.md)).

## Find the contract

- [Vector execution: experiments, ownership, cost diagnostics and plugin budgets](architecture/vector-execution.md)
- [Runtime and thread boundaries](architecture/runtime.md)
- [State ownership](architecture/state-ownership.md)
- [Mutation routes](architecture/mutations.md)
- [Native store, WAL, recovery and backup](architecture/persistence.md)
- [Settlement authority and code locations](architecture/settlements.md)
- [Battles: tick order, facing, steering and combat](architecture/battles.md)
- [Chunk residency, activation and tickets](architecture/residency.md)
- [Adding a vanilla gameplay feature](development/adding-a-feature.md)
- [Horizon `horizon:lod` far-terrain acceptance](development/horizon-lod-acceptance.md)
- [Plugins](PLUGINS.md), [Loader](KRASNOKAMEN_LOADER.md),
  [operations](OPERATING.md), [decisions](../DECISIONS.md)

Generated indexes navigate code; they are not a second source of semantics.
