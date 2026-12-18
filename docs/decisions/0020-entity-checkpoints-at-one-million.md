# ADR 0020 - Entity checkpoints and reopen at one million entities

**Date:** 2026-11-04  
**Status:** Accepted by the owner on 2026-11-05 with its strict latency
criterion unmet; implemented 2026-11-04 (replay boxing, then option C as one
cutover). The [proof](#proof) has not been run (see
[measurement boundary](#measurement-boundary)).
**Parent contract:** [0013](0013-core-model-v2.md) (atomic native checkpoints, recovery).

## Problem

Before the cut, every 1,200 ticks `checkpoint_entities` built owned
`VanillaEntity` NBT for all slots on the tick owner (~10 µs/slot, Rayon).
`write_entities` encoded every record, decoded/compared every stored row and
scanned `ENTITIES` for omissions: O(population).

- **Capture transient.** At 262,144 entities: +1,176,381,720 B materialized
  (≈4.5 KB/entity) vs +22,765,216 B streamed. [INFERENCE] At 1M that is
  ≈+4.2 GiB on ≈4.3 GiB steady anon, so over 8 GiB.
- **Checkpoint-tick p99/max.** 50.8 ms at 10k and 279.2 ms at 100k.
  [INFERENCE] About 2–3 s at 1M.
- **Streaming.** Two 256-slot batches over `SyncSender` kept the transient at
  +49 MB at 1M, but the owner blocked on the writer: 1,151.8 ms (22.66×) at 10k,
  6,061.9 ms (21.72×) at 100k, single ticks up to 17.9 s. Not integrated.
- **Reopen.** With streaming, steady 1M anon is 4.09–4.43 GiB, and reopen is the
  peak: 6.45–6.69 GiB at startup and 7.04 GiB during the census.
- **Earlier fixes.** Image compaction (888 → 472 B) saved about 3% steady.
  Replay boxing cut 262k reopen anon by 28% (2,162 → 1,549 MiB), but median
  readiness rose 43.0 → 67.9 s.

## Constraints (0013, unchanged)

1. **No disk wait on the tick.** Handoff is bounded, with one periodic
   checkpoint in flight. Exception: shutdown queues a final checkpoint FIFO
   behind an in-flight one (`core/tick_loop.rs`).
2. **Exact recovery.** Recovery is checkpoint `c` plus the complete WAL after
   `c`. Mob motion and idle counters are checkpoint-durable only.
3. **WAL first.** The WAL is fsynced through `c` before writes. One Immediate
   redb transaction covers every domain and dimension. WAL up to `c` is pruned
   only after commit.
4. **One store.** No dual-write, second store or disk-format change; fail closed.

## Options

| Option | Tick work at `c` | Extra memory at 1M | Writer | Complexity / risk |
|---|---|---|---|---|
| A. Encode from the published immutable image | O(pages) freeze plus ~60 MB hot-column copy | Pages written during the multi-second write; up to the whole cold store | O(N) off-tick (~10 CPU-s) | High: paged COW on every mutable row path |
| B. Streaming with a byte-budgeted backlog | Waits whenever writer lag exceeds the budget | No-wait guarantee needs budget ≥ image, which is D | O(N) + scan | Medium; prototype measured 22× |
| C. Incremental (dirty-set) checkpoints | O(dirty) records + one `u64` scan per slot | ≈4.5 KB × dirty | O(dirty + tombstones) | Medium; needs the custody list below |
| D. Status quo | O(N), ≈2–3 s | ≈+4.2 GiB | O(N) + scan | Fails 1M in 8 GiB |

Defer A: published `EntityViews` lack cold data. Publishing it adds
0.5–0.9 GB steady [INFERENCE] or requires COW on every mutable path. Reject B:
98% less capture allocation, but 22.66×/21.72× slower; avoiding waits requires
D's whole-image memory.

Choose C: `ENTITIES` already holds the base. Upsert possibly changed rows and
explicit tombstones atomically to retain the complete image at `c`. No change
to recovery, WAL order or format. All-dirty costs as much as D.

## Decision: C, plus a replay-layout fix

At `c` use `entity_capture_record` for every projection that may differ:

1. **Store writes:** `changed_tick > durable_tick` (last ACKed checkpoint).
   Store methods set the slot tick, not a dirty bit. Move it with swap-remove
   and transfers. Log `(uuid, tick)` before dropping rows.
2. **Relative time:** pending villager `golem_detected_recently` stores TTL
   relative to capture and restores against manifest tick (`villager/persistence.rs`).
   Rewrite every checkpoint while pending or reopen extends the deadline.
   Audit all encoders reading capture tick.
3. **External state:** always capture types with raid membership, ominous
   spawner item or End-fight bodies (`entity_capture_extras`), even on field removal.

**Tombstones:** consider logged UUIDs newer than `durable_tick` and not live
in any dimension at `c`. Corpses are not live; transfer and rebirth upsert.
Write tombstones with upserts, skipping UUIDs without stored live rows
(short-lived items). Retain per-row validation, not a full omission scan.

**ACK:** only success advances `durable_tick` to `c` and drops log entries
through `c`. Capture, handoff/commit failure and lost ACK clear nothing. Newer
marks survive. Queued shutdown captures a superset since `durable_tick`,
complete whether the in-flight checkpoint commits or fails.

**Custody list (cutover contract, `f96a4d93`).** These paths write persisted
state without WAL marks. Each must set `changed_tick`:

- **`EntityStore` methods:** `advance_age` and `advance_admitted_ages`;
  `advance_villager_clocks` (only when a projected clock moved) and
  `set_harvest_ticks`; `set_motion_state` and `apply_motion_result`;
  `set_pos`, `set_vel`, `set_rot` and `set_ground`.
- **Projection writers:** lifecycle counters and embedded-projectile timers
  (`entity_life.rs`), `FallDistance` (`mob_fall.rs`) and a changed villager
  `brain_clock` flag use `row_mut_projected`: no WAL or wire mark, checkpoint
  mark only. `row_mut_unmarked` keeps its cache-only meaning (allocator and door
  take/put-back) and marks nothing, or every resident villager would be
  rewritten after each reopen.
- **`spawn` then `set_uuid`** (`plugin_npcs.rs`): `set_uuid` logs the previous
  UUID as a removal.
- **`remove` and `transfer_to`:** log the UUID, move the mark with the swapped
  slot, and mark the destination.
- **`begin_dying`:** logs the UUID of a killed living mob at death.

Chunk eviction (`world.rs`) removes chunks, not entities, so it never
creates an entity tombstone. Checkpoint marks are independent of WAL and wire
marks.

Retiring a deployed stand defers row removal until the commit tail, after
staged slots have been consumed. The ordinary removal path logs its UUID for
the next checkpoint tombstone and publishes `RemoveEntity` in the retirement
tick's WAL, so checkpoint restart and crash replay agree. Breaking deployed
wear drops nothing: deployed stands have zero equipment drop chances.

**Reopen seeding.** In `journal/replay.rs`, record `(uuid, tick)` before
`RemoveEntity`, dead `Entity`/`EntityVitals` or a UUID-replacing `Entity`
post-image retires the old identity. List tail post-images and nonzero clock
projections separately: `advance_replay_clocks` restamps every row.

Seed marks and removal log from those lists, `durable_tick` from manifest.
Restore other rows clean, not spawned. First capture resolves dimensions and
covers the tail it prunes.

## Reopen memory (the 1M peak)

`JournalScan::fields` holds compact `JournalEntry::EntityAppearance` /
`ProjectileFlight` bases only for full images in the current tail. Each
`HashMap<EntityId, FieldBaseline>` entry includes ID, `Arc<EntityAppearance>`,
UUID, type, two presence bytes and `Option<Box<ProjectileState>>` (48 B payload
plus hashbrown control). Power-of-two capacity at 7/8 load: 100k → 131,072
slots (~6.4 MiB); 1M → 2,097,152 (~98 MiB). `clear` retains peak capacity.
Shared appearance defers copying equipment, strings and metadata until
`Arc::make_mut`; published views usually also share it. Allow one extra copy
per baselined appearance write and hundreds of bytes per boxed projectile.

Before `restore` drains the population, `Replay.entities` holds a
`BTreeMap<i32, ReplayEntity>`. Inline `Option<VillagerState>` (2,072 B), rare
special-mob/bee/allay state and `Option<ProjectileState>` inflated it. Box
these like live `ColdRow`, reserve columns for checkpoint population and keep
serde unchanged.

At 262k, boxing saved 613 MiB (≈2.4 KB/entity; [INFERENCE] ≈2.3 GiB at 1M).
Readiness median, however, rose by 58%, and 4/5 pairs were slower on a shared
host. Remeasure in an exclusive `-x` A/B. Accept only if readiness median is
within +10%. If it fails, any recovery redesign needs its own amendment; no
fallback is pre-accepted.

## Implementation (2026-11-04, steps 1–2)

- Replay records box villager, projectile, special-mob, bee and allay state;
  recovery reserves the store columns to the replay population.
- The live checkpoint captures `changed_tick > durable_tick` plus rules 2–3
  (`core/capture.rs`); `checkpoint_data_for` remains the materialized capture
  for offline conversion, Anvil export and tests. The writer tombstones only
  explicit `payload: None` rows and skips identities without a live stored row.
- The ACK carries its tick; `checkpoint_acknowledged` advances `durable_tick`
  and prunes the removal log. Recovery seeds marks and removals from the fold.
- Oracle: `core::checkpoint_custody_tests` (`checkpoint_presents_exactly_the_stale_rows`,
  `custody_paths_reach_the_next_checkpoint`,
  `capture_failures_and_stale_acks_keep_full_custody`,
  `crash_after_commit_before_ack_reopens_at_the_fence`,
  `tail_removal_and_transfer_survive_reopen_checkpoint_and_prune`,
  `tail_rename_tombstones_the_stored_identity`,
  `tail_rename_then_removal_cannot_resurrect_the_original`,
  `pending_golem_deadline_is_rewritten_until_stored_expired`,
  `raider_leaving_its_raid_is_rewritten`,
  `randomized_custody_matches_full_capture_at_every_fence`) and
  `core::entity_state_persistence_tests::replay_entity_keeps_rare_state_out_of_line`.
  Identity does not depend on capture: at every fence and reopen, the stored
  and restored UUID sets must equal the `EntityStore` identity column. The
  first stored set must also equal the UUIDs recorded at spawn. Dropping
  `minecraft:zombie` from capture makes the oracle fail.
  On ff783cce the idle-population and boxing assertions fail (all 8 rows
  recaptured; inline `Option<VillagerState>` is 2,160 B). Without the rename
  fold fix both rename tests fail: the original UUID stays stored.

## Measurement boundary

The owner accepted the decision with the strict latency criterion unmet.
Revalidated on main `73761dc5` (2026-11-14): the only post-cutover evidence is
the custody-oracle unit tests above. No 1–2-core latency profile, no 1M
memory/SIGKILL arm and no exact-UUID offline fold after reopen has been run.
Closing the criterion needs the proof below on a pinned release binary in an
exclusive `-x` window. Revisit option A only if dirty sets from real play exceed
the checkpoint budget.

## Proof

- **Oracle (small world, failing-first).**
  - At each durable fence (committed `c`), every decoded DB row must equal a
    full capture of the same state.
  - After crash/reopen, state must equal the last durable WAL fence. Only
    motion and idle counters may sit at their checkpoint values, per 0013.
  - Randomized ticks, plus deterministic visits to each window:
    - mutation after capture, before ACK;
    - capture or handoff failure;
    - commit failure with the shutdown checkpoint queued;
    - crash after commit, before ACK/prune;
    - stale ACK;
    - swap-remove and transfer of a marked slot;
    - NPC `set_uuid`;
    - checkpoint → tail removal/transfer → crash/reopen → checkpoint/prune →
      reopen;
    - inactive villager with a pending golem ttl across two checkpoints →
      reopen → exact deadline;
    - a raider leaving a raid.
  - Existing checkpoint, crash and three-dimension suites stay green.
- **Latency.** `measure_checkpoints.py`, release build, `-x` window.
  - **Held equal across arms:** allocator, CPU quota and affinity, worker count
    and fixture.
  - **Runs:** 5 AB/BA pairs × 10 checkpoints × ≥200 normal ticks, at 10k and
    100k.
  - **Profiles:** CPUs 0–3, plus an ordinary 1–2-core server.
  - **Fixtures:** frozen-distant, and all-active in ticketed chunks (ageing
    alone dirties every row).
  - **Metric:** median of per-run sampled maxima (with 10 samples, p99 = max),
    paired deltas, and the worst observed stall.
  - **Pass:** none of the three is worse than baseline, for checkpoint ticks
    and normal ticks. No population p99 is claimed from 50 samples.
- **Memory (1M, mostly inactive).**
  - **Recorded:** resident/active/dirty counts per checkpoint, allocator,
    cgroup composition, swap policy and the maximum sampling gap; keep kernel
    `memory.peak`, `memory.events` and phase samples.
  - **Run, 8 GiB scope:** admission, ≥3 checkpoints, then SIGKILL during and
    after a checkpoint. Record membership and the durable fence before each
    kill. Check the first reopen with an offline native fold before any live
    tick or clean checkpoint, then live.
  - **Pass:** membership equals the fence, sampled anon ≤ 6 GiB in every phase,
    and `max` and `oom` are 0.
  - **Limit:** C does not promise all-active 1M in 8 GiB. With dirty ≈ N its
    transient returns to D's ≈4.2 GiB.
