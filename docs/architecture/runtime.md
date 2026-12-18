# Actual runtime map

The current server's threads and boundaries. The model is
[ADR 0013](../decisions/0013-core-model-v2.md); the summary is
[ARCHITECTURE.md](../ARCHITECTURE.md).

## Entry points

```text
crates/mc-edge/src/bin/krasnokamen.rs
  operator_cli: parse --config (default server.toml), dispatch offline command
  server: resolve/validate content cache and immutable startup tables
  mc_core::Core::open: native world, recovery, gameplay and tick ownership
  EdgeServer: connections, authentication, fanout, Loader and dashboard state
  serve_with_console: listener + optional stdin command admission
```

Offline commands (`content import|verify`, `backup`, `restore`, and the `world`
family: `import-anvil`, `export-anvil`, `census`, `crash-census`,
`custody-census`, `probe`, `upgrade-worldgen`, `upgrade-game-clock`,
`pregenerate`, `prune`, `compact`) finish without starting normal serving
([operating](../OPERATING.md)).
`--no-console` disables stdin commands; it is not a TUI/plain-input switch.
Normal serving, console `stop` and SIGINT/SIGTERM share native shutdown and
final checkpoint behavior. Tracing goes to stderr; console feedback to stdout.
The console rejects invalid UTF-8 input lines without terminating the stdin reader.
Play chat and command packets containing §, ASCII control characters, or DEL
are disconnected with the vanilla illegal-characters reason.

## Execution boundaries

| Boundary | Owner | Constraint |
| --- | --- | --- |
| Authoritative state and tick | `mc-core` | decoded input → native validation → entity intents → deterministic merge → block work → one tick change set |
| Parallel entity work | core worker pool | reads immutable state; writes disjoint entity next-state data, not shared regional state |
| Disk/journal/checkpoint I/O | native journal worker | freezes immutable/owned checkpoint images; no synchronous fsync on a gameplay reply path |
| Datapack reload and function-trace writes | short-lived `datapack-worker` thread in `mc-core` (`datapacks.rs`) | one thread per job, result over a bounded channel, outside the tick |
| Socket decode/write and sessions | `mc-edge` connection tasks | no independent inventory, world or entity authority |
| Per-viewer packet planning | edge fanout workers/pump | own workers, bounded connection credit, retained projection revisions |
| Component execution | `mc-plugin-host` worker | serial bounded guest callbacks outside the tick; `mc-script` owns DTO/admission |
| Loader wire | `mc-loader` | manifest/artifact/ACK/sound codecs, no gameplay state |
| Vanilla capture/tooling | `mc-vanilla` | content import and shared harness client/process helpers |
| Run/process/receipt lifecycle | `tools/harness` | server launch; one owned artifact directory and fail-closed receipt |

**World queue.** Plan from immutable snapshots within per-viewer credit:
frame slots are hard, byte limits soft for the last group. Replan deferred
entity updates from newer snapshots by age and distance. Refusal marks held
geometry and planned entities for repair, not disconnect. Recorders
(`[recorder]`, `crates/mc-edge/src/recorder.rs`) track every entity type to
view distance and get `krasnokamen:tick` per tick.

**Slow pump.** Treat `Lagged` and outputs older than `PUBLISH_QUEUE_BUDGET`
(1.6 s from monotonic `TickTimes::published_at`, with newer output queued)
alike: skip to retained output. Reliable FIFO drains once only through the
published tick, including `Joined`. The budget bounds queue wait, not delivery;
permanent stalls stop core via outbox watch. After skips:

- Reconcile held chunks whose revisions changed. Under anti-xray also resend
  when a side neighbour loaded, unloaded or changed revision since the last
  pre-skip publish. Unloaded sides count as open for the border ore mask.
- Entities born and removed inside the gap, one-shot effects and skipped
  recorder markers are lost. Skipped impulses instead close affected clients.

**Explosions.** Visual-only frames spend world credit and may drop. Sum each
recipient's nonzero impulses once per publish into one reliable `ClientboundExplode`,
even beyond 64 blocks. Its particles/sound are deliberate: preserve knockback
without a second motion path or flooding the FIFO during TNT bursts.

- Snapshots carry transient per-player cumulative knockback-tick counts and
  last such tick. Registration seals the latest native count, not the first
  processed output. Older outputs cannot lower it or replay impulses. Detect
  skipped impulses even if retained output also hits; close only affected
  connections (`skipped-explosion-knockback`). These observations confer no
  authority or durability; commit is distinct from delivery and rendering.
- Ordered dimension reset discards only the traveler's stale old-world impulse.
  Fence queued best-effort frames with a new FIFO generation. Writer skips
  stale generations; taken bytes precede reset. Keep destination frames and
  impulses even on that tick. Other viewers are unaffected. Reliable outbox
  drains first; sending the old impulse would require split fanout. This is
  delivery policy, not vanilla parity (26.3 keeps motion with respawn bit 2).
  Skipped publications still fail closed.

[Queue policy and limits](../decisions/0013-core-model-v2.md#threads-and-backpressure).

### Reliable delivery and backpressure

- [Journal](persistence.md#wal): bounded FIFO waits under pressure; never drop
  or reorder. A dead worker stops core.
- Reliable per-player exhaustion disconnects (`reliable-queue-full`). Scoreboard
  join and each publication enqueue one ordered batch per connection. Sender
  spam and command-sequence budgets bound chat/system lines; at capacity
  compact the trailing run into one `TextBurst` instead of disconnecting.
- Knockback counters share the canonical map `Arc`. Publisher holds a write
  guard through synchronous broadcast and scalar getter a read guard; new
  queues register wholly before or after. Stable entity IDs let the observer
  resolve recipients across current worlds after travel.

Durable plugin events have their own bounded queue; its admission refusals and
fail-closed halt are described in
[callback limits and backlog](../plugins/OPERATIONS.md#callback-limits-and-backlog).

- **Setup:** reliable chat can overtake geometry. Operator-only
  `krasnokamen:setup_world_fence` retains one transient nonce per connection.
  Append its response to world FIFO only for the current dimension with a
  complete geometry window and no block/chunk repair debt. Client dispatches
  preceding frames first. Disconnect drops the fence; no authority/durability.
- **Operators:** serialize admission and changes under one async mutex.
  Reserve the whole native batch before editing edge state; wait for capacity,
  apply nothing on core stop. Recheck live initiator rights/lock, then send
  snapshot and permission updates to every target UUID session without await.
  After selector resolution moderation reacquires this fence, rechecks initiator
  and holds through kick, ban or pardon.
- **Pickup:** publish changed active-menu slots. Use the dedicated inventory
  packet for hidden slots, not window 0 contents that overwrite cursor/crafting.

### Connection liveness

Play writer (`crates/mc-edge/src/server/connection.rs`, `write_play`) sends
keepalive before reliable/world frames every 15 s unless one is outstanding.
Never replace a challenge. Require exact echo within 30 s regardless of other
traffic. Disconnect on `keepalive-timeout` or `keepalive-invalid-reply`.
Reader forwards directly even during `await_play_operation`. Login and
Configuration have separate read deadlines; Loader sends Configuration
keepalives every 10 s (`crates/mc-edge/src/plugin_loader.rs`).

### Tick cost accounting

`/load-metrics` preserves the original completed `TickTimes` for each tick.
`total_us` is the pre-publication core cost: gameplay plus WAL image building,
bounded writer enqueue and generated-chunk capture. Its disjoint `phase_us`
fields cover inputs, chunk admission/hydration, entity/merge/block work,
commit, snapshot/views/publication construction, plugin admission/observations,
dimension coordination, journal building/queueing and generated saves.
`coordination_us` is the measured dimension envelope less its local phases;
it includes routing, travel, global projection, return-time scratch destruction
and sub-microsecond phase boundaries, not an inferred disk/network cost.

`owner_pre_us` and `owner_post_us` are **outside** `total_us`: acknowledgement
and input drains before gameplay, then reliable/world handoff and checkpoint
capture after it. Include them only when comparing the phase sum to `wall_us`
(the complete active iteration, excluding pacing). Microsecond rounding leaves
small gaps. The journal worker owns fsync, generation/lighting workers own
off-tick work, and edge fanout has its separate dashboard `publish` distribution;
writer backpressure paid by the tick is visible in `journal_queue_us`.

Admission seam lighting remains synchronous on the tick: moving it off-tick
requires revision/reconciliation design. A cross-crate `LightLayer::get`
inline hint addresses sampled accessor cost; full recompute and seam oracle
tests fence correctness. Remove the hint if a future profile no longer
justifies it. Historical interleaved diagnostic windows reported tick p50/p99
of 7.576/22.008 ms before and 6.145/19.864 ms after, with variable load; these
are not an isolated speedup or a production guarantee.

## Persistent and external boundaries

The serving world is native `native/state.redb` plus tick WAL. Player, world,
entity and plugin effects recover at the same tick boundary; an unflushed tail
can roll back consistently. Anvil import/export is an explicit stopped-world
conversion with a new destination and receipt, not a second serving backend.

Production core loads independent compiled component packages. Neither
`../solaris-loader` nor `../solaris-default-plugins` is required to build it;
gates requiring actual sibling behavior declare that prerequisite explicitly.
There is no v1 server variant or old regional/storage actor fallback.

Use [state-ownership.md](state-ownership.md) for authority and
[mutations.md](mutations.md) for end-to-end commit/publication routes. Consult
current symbols before changing a boundary; generated indexes only navigate.
