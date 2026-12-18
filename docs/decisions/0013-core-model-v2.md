# ADR 0013 — Native core model v2

**Status:** Accepted; implemented; the governing core model.
v1 is retired ([decision P8](../../DECISIONS.md#product)). Checked against the code on
2026-11-27: serial deterministic merge `crates/mc-core/src/tick/merge.rs:593`,
one stop order `crates/mc-core/src/core.rs:1828`, edge publish budget
`crates/mc-edge/src/server/pump.rs:55`.

Implementation: [runtime](../architecture/runtime.md), [state](../architecture/state-ownership.md),
[mutations](../architecture/mutations.md), [persistence](../architecture/persistence.md),
[residency](../architecture/residency.md), [settlements](../architecture/settlements.md).
Earlier feature notes: `git show b24ee531:docs/decisions/0013-core-model-v2.md`,
`git show 973e6e60e:docs/decisions/0013-core-model-v2.md`.

## Decision

One native tick owns gameplay and cross-domain recovery. Parallelize by data;
use space for locality, not ownership. The edge owns connections and presentation.
Retaining an immutable snapshot never locks or stalls the tick.

Target one machine, not a distributed world: ~1,000 players and hundreds of
thousands of mobs, crowded or spread. This is not proven capacity. Preserve
vanilla-like behavior, not exact sequential order. Within simulation, vary
cadence rather than remove goals by range. Plugin mobs compose shared goals,
sensors and parameters ([implemented vs planned](0016-mob-capabilities.md)).

## Tick and merge

1. Drain decoded inputs, admitted plugin operations and ticket changes.
2. Entity workers read prior snapshot, write private next state and emit intents
   covering all sources, targets and dependent effects.
3. Serial merge checks accumulated state in deterministic actor/sequence order.
   Reject stale or conflicting work whole. Direct input paths also preserve
   custody even when not using entity intents.
4. Settle block, random and scheduled work natively. Preserve vanilla order
   within chains; independent-zone parallelism does not imply a general scheduler.
5. Feed the change set and immutable next snapshot to persistence and presentation.

- Random ticks draw the requested `random_tick_speed` count per eligible active
  section; cost scales with that count, there is no fixed per-tick budget.
- Client game age follows simulated ticks, not journal frames; daylight time is
  independent ([tick and wire clocks](../architecture/state-ownership.md#tick-and-wire-clocks)).
- Transient bindings such as spectator cameras and derived relations such as
  mount passengers are native state with one owner each
  ([cameras](../architecture/state-ownership.md#spectator-cameras),
  [mounts](../architecture/state-ownership.md#mount-custody)).

## Threads and backpressure

Long-lived core workers do parallel gameplay work; edge socket and fanout
workers are separate; guest callbacks run outside the tick; journal and native
writer workers own disk I/O and checkpoint commits; datapack reloads and trace
writes run on a short-lived worker. Binding rules
([runtime](../architecture/runtime.md#reliable-delivery-and-backpressure)):

- Every cross-thread queue is bounded in bytes or items, or has a written
  reason and a counter ([state ownership rule 8](../architecture/state-ownership.md#rules)).
- Journal admission waits under pressure; accepted batches are never dropped or
  reordered. A dead journal stops the core.
- Reliable per-player results are ordered, delivered once and bounded;
  exhaustion disconnects, it never silently discards. Visual-only effects are
  best effort and may drop.
- World fanout may reconcile a viewer to a newer snapshot. The edge pump skips
  outputs that waited past `PUBLISH_QUEUE_BUDGET` (1.6 s) while a newer one is
  queued, never the newest; reliable changes still drain only through the
  published output. A lost knockback impulse closes only its recipient
  (`skipped-explosion-knockback`); a pump that stops for good halts the core.
- A slow plugin cannot stall the tick: plugin admission refuses new commands
  while its event queue is a quarter full, and halts fail closed only when
  unrefusable events overflow it.

### Opt-in operator profiling

Use the dashboard's existing tick and host windows for health. A wall
breakdown needs actual nested section boundaries on the tick owner, not
a reconstruction from overlapping `TickTimes`. A CPU flame graph requires
another source: `perf` may not be available to the service account, and
frame-pointer captures on ordinary release builds have lost most callers.
On Linux x86-64 GNU use `pprof`'s process CPU timer and `backtrace`'s symbol
resolution outside the simulation thread. This avoids adding privileged
helpers, kernel policy changes, custom signal code or a special build.
The sampler requires exclusive use of SIGPROF and ITIMER_PROF; it is never
started by default. Sampling is statistical and cannot account for every
skipped signal. Instrumented wall time includes waits and uncovered work.

This adds an optional local capture to the existing dashboard, not a
replacement wire format or another daemon. Keep the `/profile` snapshot
for existing consumers. The operator owns at most one bounded session,
one stop signal and one last result, with no durable profile archive,
player access or automatic upload.

## Persistence and recovery

[Persistence](../architecture/persistence.md) uses native redb plus tick WAL
only. Anvil is offline interchange, never dual write or fallback.

- One checkpoint/replay boundary across dimensions, players, world, entities
  and plugins. Some non-player motion is checkpoint-only. Append ACK ≠ fsync:
  crashes may roll back unflushed tails together. No per-tick fsync or
  synchronous tick DB writes.
- Durable WAL coverage → checkpoint commit → prune. Fatal WAL write, fsync or
  rename errors never retry.
- Refuse corrupt, incomplete, inconsistent or unsupported required state at
  startup. Never rewrite quarantined chunks. Skip clean ones; for unsaved state
  decline the whole checkpoint and retain WAL.
- Only vanilla protocol and Anvil target compatibility. Reject native schema
  mismatch in either direction. Restore matching backup or use a named stopped
  conversion (`world upgrade-worldgen`, `world upgrade-game-clock`).
- Persist generated baselines before dependent WAL publication. No hot-swap;
  fence generator revision, seed and effective inputs ([G2–G3](../../DECISIONS.md#world-generation)).
- Explicit shutdown and drop join tick and journal owners before lease release.

## Plugin admission

Independent `krasnokamen:plugin@0.9.0` components run one callback at a time
off tick. Give owned values and opaque handles, not pointers, locks, slots,
regions or world authority. At apply, native code checks current identity,
revision, full custody and capability. KV and effects share WAL; complete on
append ACK, not fsync. Invalid packages or unsupported declarations block
startup. See [plugins](../PLUGINS.md) and [settlements](../architecture/settlements.md).

## Residency and tickets

View, simulation, tickets and dirty checkpoint pins drive [residency](../architecture/residency.md).
Activation requires resident, legible chunks; pins alone do not activate.
Persist native clocks, debt and durable tickets, not ephemeral pearl tickets.
No downtime accrual.

## Scale target and the hot set (owner decision, 2026-11-18)

Target ~1M hot objects. Use measured or declared access, never vanilla types
or workload-specific shortcuts. Give plugins the same hot/cold split, pages,
ordering, residency and collective representation. Preserve state through
offload and materialization. Reject type/workload-specific layouts in review.
Full design belongs to the architecture committee after freeze.

## Far-away simulation and journal policy (owner decision D45, 2026-11-19)

Owner answers to the residency and journal design questions. They are design
input, not implemented; implementation follows the committee designs after GO.

- Beyond what is already accepted (game-time settlement accrual in
  [ADR 0023](0023-offscreen-settlement-simulation.md), catch-up of resident
  inactive chunks, nothing accrued during downtime or `/tick freeze`), all
  creatures far from players are simulated, wild mobs included, and births and
  deaths may happen far away. This changes vanilla farms, spawn limits and
  "what you left is what you find".
- The per-namespace custom-mob credit of [ADR 0016](0016-mob-capabilities.md#cost-accounting)
  may be revised after measurements, keeping the shared-tick protection.
- The journal redesign's store format change may reset the world again; no
  offline conversion is required.
- A warm standby's generation lag is accepted per durability class (custody
  from `wal_tick`, checkpoint-only state from the last verified generation's
  `checkpoint_tick`) without a fixed maximum, to be measured later. The host and
  date, service and re-seed times, and warning age remain open.
- Plugins may declare new state durable only at checkpoints: after a crash it
  rolls back to the last successful checkpoint. Existing custody and plugin
  storage guarantees do not weaken.

## Rejected alternatives

[N1–N5](../../DECISIONS.md#rejected): spatial ownership bottlenecks crowds and
splits custody; sequential execution limits parallelism; separate journals or
per-decision fsync break or block recovery; per-entity guest AI or synchronous
callbacks stall ticks; dual serving and Anvil fallback compete for authority.

[Architecture overview](../ARCHITECTURE.md) · [Decisions index](README.md)
