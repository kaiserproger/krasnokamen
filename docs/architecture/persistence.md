# Native persistence and recovery

The serving authority is `<world>/native/state.redb` and the tick WAL in
`<world>/journal/`. One checkpoint covers all dimensions, players, entities,
world and plugin domains. Anvil is offline import/export, never serving
fallback or dual-write. See [ADR 0013](../decisions/0013-core-model-v2.md) and
[operations](../OPERATING.md).

## WAL

`crates/mc-core/src/journal.rs` writes whole ticks in `batch-<lo>-<hi>.bin`.
Little-endian v5 frame. JSON lines carry post-images, removals and ordered changes:

```text
[magic u32][version u32][store id 16][branch 8][block palette 8]
[tick_lo u64][tick_hi u64][length u32][crc32 u32][payload]
```

**Identity** (Books R4-P3, R5-G5, `DIVERGED-BACKUP-COPIES-SHARE-STORE-IDENTITY`):
require exact match on all three header fields, including zero. CRC protects
payload only. Name and refuse mismatches; never replay with a warning.

- Store: required random native header `store_uuid`.
- Branch: [marker](#checkpoint-marker) root for creation/import, fresh random ID
  per restore. Never exchange tails between source, restores or sibling copies.
- Palette: first eight SHA-256 bytes over registry `(state id, block, properties)`.

Refuse formats 1–4. Use the matching build for an older world. A clean stop
does not convert its liquid stock or schema. Batches wholly covered by the
checkpoint never replay; do not move or delete journal files.

**Publication.** Write `batch-<lo>-<hi>.bin.tmp`, fsync file, rename, then
fsync directory every `CoreConfig.journal_fsync_every_batches` covered ticks
(default 10, `[data] journal_fsync_every_batches`) or sooner at checkpoint or
shutdown. Until directory sync power loss can lose names; see separate
[process-crash window](#write-errors-and-publication-order). Clean shutdown may
combine consecutive queued idle ticks without crossing checkpoints or changing
sync cadence. Readers ignore `.tmp`. Only `JournalWriter::open` under exclusive
lease removes leftovers (`open_removes_unpublished_batch_leftovers`); warn with
path and reason on failure. Pruning must not race a live temporary append.

**Entity coverage.** Journal changes, not every row. Preserve players and
meaningful mutations. Ordinary non-projectile mob motion and idle despawn
counter `EntityStateImage::no_action_time` alone are checkpoint-only, not
exact tick recovery. See [battle deltas](#battle-decision-history).

| Record | When / contents |
|---|---|
| Full `Entity` | First image per body per tail after capture or recovery; spawn, death, chunk crossing except eligible marked flights, dropped item, identity/pickup delay/villager custody change, projectile gained/lost |
| `JournalEntry::EntityAppearance` | Changed appearance fields (e.g. shield byte) plus full-image health and effects scalars |
| `JournalEntry::ProjectileFlight` | Authoritative pose, age and landing. A marked flight can cross chunks with a same-tail projectile base at the state anchor, no villager or independent clock to rebase, and unchanged idle and fall counters. Payload, ledger or custody changes carry full retained `ProjectileState`; simultaneous native state changes still use `EntityState` (`journal_touched.rs` `compact_entry`) |
| `ItemMotion` | Changed dropped-item pose even with infinite lifetime/pickup clock. No resting image. |

Require `Replay::tail_images` proof per ID and dimension for appearance/flight
deltas. Removal clears it. Checkpoint cannot supply transient appearance (living
flags, variant metadata) or replayed projectile baseline. Missing proof refuses
recovery (`journal::validate_replay`, `entity_fault`). Apply delta before clock
projection (reads `baby`); advance state, villager clocks and lifetime age to
record tick, then move anchor. Identical replay means projected fields only;
compact records do not refresh checkpoint-only positions or counters.

Block-log records in `JournalEntry::BlockLog` and the native `block_log` table
carry the committing server tick. Records from before tick capture have an
unknown tick, not a reconstructed value; tick-based checks must reject them.
After replay, block-log WAL deltas remain queued for native-table upsert before
the next checkpoint can prune their batches, including rollback marks.
Each dimension also checkpoints one coverage row (row kind 2): the lowest
sequence from which the log is complete. Eviction raises it past the evicted
record, and a restart with capture off reserves a sequence and moves it there.
The first tick after such a restart journals that floor in its block-log delta
(`coverage`), so the gap is durable before any unlogged edit; recovery takes the
highest floor of the row and the WAL tail. Restore never assigns a sequence below it.
Each settlement structure record
carries a required `admission` (capture off, or the log sequence at its survey),
and construction provenance outside village territory is judged against it.

Journal admission uses a 128-item FIFO and a 256 MiB estimated in-flight
append budget; an oversized batch can enter alone. A full queue blocks the
tick, not discard or reorder accepted work. A failed writer halts the core.
Append acknowledgement is not a promise that the directory has been fsynced;
a crash can consistently roll back an unflushed tail, even after a reply.

The tick→edge reliable handoff (presentation `PlayerChange`s) is bounded too,
because the tick must never wait for the network layer: `[data]
outbox_queue_bytes` (256 MiB by default) caps the queued bytes, the tick charges
each batch before pushing and the edge releases it as it drains, and one
oversized batch is admitted alone into an empty queue. Two documented exceptions
exceed the cap: that oversized batch, and the halt's own terminal `Disconnect`
batch. A push that does not fit, or a non-empty queue whose drain has consumed
nothing for 10 s, halts the core exactly like a failed journal append: one error
naming the cause, an explicit `Disconnect` batch for every live connection, no
publish and no checkpoint. The process exits after the journal owner's final
flush even when the edge pump itself is wedged: `serve` watches the tick owner's
own closing signal, waits up to 5 s for connections to close (a healthy pump's
chance to route the batch), then kicks every remaining connection with the reason
the tick owner recorded (`Core::halt_reason`) and exits (`shutdown_background`, so
a worker parked in a synchronous section cannot keep it alive). The reason is
best effort: a full connection queue or a kick timed out behind a registry lock
the wedged pump holds leaves none, and the socket closes with the process. Those
bounds are runtime timers; the edge's `edge-halt-watchdog` OS thread
(`crates/mc-edge/src/server/halt_watchdog.rs`) ends the process with status 1
when `serve` has not returned 60 s after a halt (every runtime worker blocked),
after joining the core's owners. The
tick's `Append` for that tick was already accepted
by the journal queue — the handoff is asynchronous and the tick does not wait for
the write — so recovery uses the published contiguous tail: everything before the
last complete batch, with nothing accepted reordered. The warning mark is 8 MiB:
one warning per crossing (re-armed below 4 MiB) and the queue peak, never a halt.
This halt is the fail-stop above, not a new commit boundary.

All generated native chunks, including vanilla-only chunks, may outlive their
selected inputs, so every generated admission image must become a durable
native baseline before dependent WAL can publish. Before enqueueing a tick's
WAL append, the tick owner drains immutable pre-edit admission images from
every dimension into required-baseline jobs; there is no separate deferred
generated-chunk save. The journal owner hands the sole native writer its
Immediate fill-generated commit (behind any checkpoint commit already queued
there) and then keeps draining the tick's queue into a hold of at most
`JOURNAL_HOLD_LIMIT` jobs instead of parking it: held work keeps its arrival
order, nothing held is published before the baseline is durable, and appends
keep the budget reservations they were admitted with. The wait is the writer's
own answer through the same work queue (`JournalWork::BaselineDurable`, tagged
with the handoff's serial), so no timer or polling interval exists; past the
hold limit the owner falls back to the job's own answer channel. A tick that
generated chunks therefore still puts one native commit per batch in front of
its append. Failure or a lost acknowledgement withholds that append and the held
work and closes journal admission. The tick itself performs no DB write or
durability await. Exhausting the bounded admission buffer (1024 baselines per
dimension) refuses the chunk and records a load error; checkpointing cannot
silently lose its baseline or prune its unmaterialized edits. Known limit: the
refusal is sticky until restart, and a startup replay that must regenerate more
than 1024 WAL-edited chunks without a stored baseline refuses on every start
(the queue lives in memory).

After the baseline becomes durable, each successful held append can admit one
queued item into the slot it just freed, at the end of the hold. This lets
tick and command processing resume while older held work is still being
written. It does not increase either queue's bound or move work past a
durability fence. A stopped writer, or sustained production beyond its
throughput, still applies backpressure.

Baseline fill inserts only absent, uncovered slots, never overwriting imported
or checkpointed chunks. The first dependent native snapshot also installs its
original baseline atomically. Native metadata/overlays/watermarks without a
physical baseline refuse reads, procedural fallback, fill and checkpoint; the
current generator cannot prove historical ancestry. A WAL-only missing base may
be reproduced only when the validated saved input digest matches current inputs
(or the legacy world uses the fixed builtin generator without external inputs).
Otherwise recovery refuses before materialization or writes, naming the
dimension, position and input sources; restore the original inputs or baseline.

Offline Anvil export applies the same selected-input identity and replay-baseline
fence before procedural fallback. Its generators use the validated effective
pack image and the serving dimension constructors, including selected Nether
structure sets. A genuine WAL-only chunk remains exportable with matching saved
ancestry; unknown or changed inputs refuse instead of supplying today's terrain.
Disposable input staging lives under the unpublished export destination, never
in the read-only native source. Export does not persist an adopted identity.

Baseline jobs commit no gameplay post-images and advance no checkpoint tick.
This is not a stronger publication guarantee: replies still permit rollback of
a queued/unflushed tail, with no per-tick fsync or tick-thread durability await.
A crash between baseline commit and WAL can leave an unused baseline. Retained
WAL folds over the original base even after adding, changing or removing a pack.
SIGKILL regressions use real flushed WAL, repeated recovery, checkpoint/prune and
another recovery.

### Write errors and publication order

File fsync → rename → directory fsync within window → WAL gate → native
`Durability::Immediate` commit → prune. `JournalWriter::open` uses
`atomic_file::create_dir_all_durable` to persist created directory entries,
including interrupted first-start leftovers. Rust `File` drop cannot report
`close(2)` errors. Directory fsync persists names, not a second file writeback check.

| Failure | Result |
|---|---|
| WAL `write`, `sync_all`, `rename`, directory `sync_all` | No ACK. Journal closes queue; tick halts. Never retry a sequence hole. |
| Checkpoint/pre-backup directory sync or tail verification (`GateError::Io`) | Halt world. Later backup copy errors affect only that job. |
| Coverage hole (`GateError::Hole`) | Only nonfatal gate refusal. Skip checkpoint, negative ACK, keep durable batches and serve. |
| Prune | Warn and count, retain redundant WAL. Ignore covered batches on replay. Unwritable directory still stops next append. |

**Acknowledgement window.** Clients can see queued ticks before publication.

1. Any crash, including SIGKILL, can lose unpublished work: 128 queued batches
   plus 1,024 held behind a generated baseline waiting on checkpoint commit
   (1,152 items, ~57.6 s at 20 TPS for empty payloads; post-images bounded by
   256 MiB), **plus** the in-progress pre-rename batch even with empty queue.
2. Power loss can also lose names for up to `journal_fsync_every_batches`
   published ticks. Missing earlier names leave holes. Cadence 1 closes only
   this second window.

**Observe** `/stats` → `journal` and `/metrics` → `krasnokamen_journal_*`:

- `prune_failures_total`, `prune_retained_bytes`. Warn per failed attempt with
  directory, count, retained bytes and first error (`prune_reports_and_counts_a_refused_removal`).
- `append_bytes_total`, `batch_bytes_last` count file writes, not durable
  publication. `file_fsyncs_total`, `dir_fsyncs_total`, `fsync_nanos_total`
  and `fsync_nanos_max` count successful `sync_all`/`fsync_dir` only. Relaxed
  atomic counters change neither order nor errors. Report sample deltas but
  label max process-wide since startup, not window worst.

### Structure ledger keys

Native plugin domain `@native-structures` stores `structure/<id>`, `survey/<token>`,
`worksite/<id>` and meta `ledger={schema:2,revision}`. Writes dirty/journal only
changed keys plus meta, sealed in one tick delta (cost independent of ledger size);
checkpoint stores all keys. Recovery is a tick boundary.

Before checkpoint/WAL/prune, refuse old single-image `structures` metadata from
checkpoint **or** tail, schema ≠2, records without meta, unknown prefixes/fields,
record revision above meta or watermark above its revision. An advance gives a
new global revision and increments watermark; neither decreases.
Older binaries also refuse new metadata (missing their required fields).
[Operator reset boundary](../OPERATING.md#changing-the-binary).

Work receipts are returned, not stored: next sequence = stored watermark+1.
Only `watermark <= snapshot.revision` is checked; there is no per-receipt
sequence, identity, revision, stage, work, material or length validation.
Wrong watermarks inside the bound are undetected; repair/replanning means watermark
is not current-stage work sum.

Required `portions`: native settlements have per-stage certificates with
parallel expected-before raw block IDs and sorted registered roots (sapling
recertification); generic plugin structures explicitly use `[]` and whole-box
fencing. Missing/invalid certificates, stage/cell/ID counts, raw IDs, roots or
non-disposition stage order refuse; no old fallback/global plugin-version bump.
This is the LedgerSplit/D8 schema-2 reset: pre-split survey/worksite-only ledgers
also refuse; worlds without old records/settlement rows are unaffected.
D7/D45: X/Z ≤64, reserved height ≤256. `reserved_footprint` spans deepest
fill to authored roof; working `settlement_preparation` also reaches highest
cut above roof. Older binaries reject >64 rows and missing legacy ledger
fields. No downgrade ([structure format](../OPERATING.md#changing-the-binary)).

Each advance checks its next unprocessed cell, not already-worked cells. Mismatch
re-derives live state; outside owner's per-cell 3D territory it retains forestry/
history vetoes. Veto returns Blocked without stale pause. Loot/payment form one
custody transaction before block writes, then cursor/root retirement/watermark/
structure/meta publish together; failures have no partial effects.
Keep original expected-before evidence behind cursor, never rehash it.
Repair certificates replace/truncate with live cell/stage arrays; checkpoint
retains them and WAL never reconstructs from a later world.

### Recovery evidence and clocks

Do not equate network ACK, native tick, game time and durable coverage. Freeze
can hold age while WAL advances; unloaded/unadmitted entities need not age.
Map checkpoint, envelope and replay clocks before comparing multi-tick census.
Async dashboard/pump tick is not an upper bound. See [clock images](../../crates/mc-core/src/journal.rs)
and [replay](../../crates/mc-core/src/journal/replay.rs).

- Live refresh uses root `H(T), H(T-1)` even after travel, never parked
  Nether/End `TickControl`. Subtract held time with checked arithmetic. Refuse
  inconsistency before commit; published WAL remains authoritative.
- Restore tick and held prefix before chunk admission. Reject later extras-only
  debt anchors. Share climate debt epoch across checkpoint and WAL; continuing
  test writers must persist that image, not synthesize legacy bases.
- Anvil exports `level.dat/Data/KrasnokamenSimHeldTicks`. Chunk prefixes belong
  to their own `KrasnokamenSimLastTick`, so never reset the store prefix under
  anchored chunks. Import installs running prefix, not session freeze. Checkpoint
  derives this unowned field from live clock like `Data.Time` (drop when not
  frozen); re-export carries installed prefix.
- Missing witness (vanilla, re-save or old export) means zero. Validate all
  extras before publishing `import-anvil`. Reject incompatible anchors with
  `repair required`, naming missing `Data.KrasnokamenSimHeldTicks`, rather than
  deferring to play-time quarantine. Refuse negative witness, one above
  `Data.Time`, or one without corresponding climate/weather image.

A process SIGKILL exercises process recovery, not arbitrary power-loss or storage
hardware durability. The [drills below](#hazards-and-defense-layers) state their
fault model; [crash-census evidence](../QA_AGENT_PROTOCOL.md#crash-census-evidence)
keeps lifecycle uncertainty separate from proved loss or conservation.

### Explicit conversion of legacy frozen clocks

Ordinary recovery refuses legacy freeze without debt anchors. Keep original
immutable. **Disposable stopped copy only:**
`krasnokamen --config <matching-config> world upgrade-game-clock --copy <copy>`.
Refuse canonical path equal to configured original, including symlink aliases.

1. Exclusively lease copy. Fold checkpoint + published WAL with running-time
   clock. For Held checkpoint at `K` missing `held_since`, start at `K`;
   derive tail Held boundaries from previous running counter. Held tail ticks
   never age items or countdowns. Refuse ambiguity before publication.
2. Commit one checkpoint at recovered native tick `c`. Durably write marker
   at `c` with copy's store ID and branch. On failure stop with WAL in place.
3. Only then archive unchanged files from `journal/` to
   `journal-before-game-clock-<K>/`. Keep empty journal directory (required on
   restores). Recovery ignores covered batches left by interrupted archive.
   Marker remains sole witness of `c`; reject rollback behind it.

Every winning debt, including cold native-only records, gains an explicit held
prefix. Active records re-anchor to `(c, H(c))`; inactive records at `L` use
`max(0, H(c) - (c-L))`. Remaining debt loses `min(remaining, H(c))`, deliberately
discarding uncertain running debt rather than falsely ageing anything.
The durable epoch is `sim_debt_anchored_since=c`; anchorless WAL images at or
after it refuse, including a held world subsequently written by an old binary.

A Held image gets `held_since=c`. When `G>0`, only live-law-eligible Work and
sleep memories in `[G.saturating_sub(1), c-1]` normalize to the law's targets
at `r=c-1` (Work saturating subtraction, sleep checked subtraction). An
eligible value above `c-1` refuses. `G=0` skips normalization, including a one-tick
world and sleep `None`. Panic deadlines and conversion countdowns stay raw.
No anchor becomes stale because of this normalization; it is a conservative
choice, not reconstruction of exact history. An H reset before c9c13b37 can
overstate G and hide an otherwise fresh value below the chosen range.

The auxiliary conversion record
`data/krasnokamen-game-clock-upgrade.json` stores checkpoint tick, recovered
tick, held tail tick count, H, chosen boundary, active/inactive and
normalized/raw counts and per-chunk dropped debt. The operator command logs
those totals. Chunk/container post-images, entity tombstones,
plugin state, migration transit rows and block-log WAL deltas are checkpointed
before archiving. Existing immutable baselines remain authoritative.

| Owner | Conversion |
|---|---|
| Commerce `next_due`, caravan `game_deadline`, production job `next_due` | Owners distinguish WorldTicks/GameTicks and convert legacy deadlines once |
| Consumption `next_due`, migration walks | Already game ticks |
| Production `accepted_tick` | Provenance, not elapsed time |
| Army `next_attack`, courtship/despawn/restock, scheduled blocks/fluids | Keep native deadlines |
| Construction cursors, allocator queues, site-turn budgets | No persisted elapsed anchor |
| Item ages/countdowns | Exclude held time |

Pre-rename Anvil chunks carrying `SolarisSimLastTick` or `SolarisSimDebt`
refuse import: the export has no historical held-time H witness. Use a fresh
world, or convert on a release that still retained held time. Pre-rename
chunks without debt and vanilla Anvil retain their ordinary import path.


## Finite liquids

Native schema 4, manifest 3, scheduled fluids (`fluid_ticks`) 3 and WAL 5
are one boundary. A fresh world has
its own store identity. There is no automatic conversion from the former
source-based simulation. Do not open a previous store as a new world or
remove its journal to bypass a version refusal.

A full cell holds 48,000 units (1,000 litres). The block level carries whole
eighths; sparse cell rows retain exact fractions, including a water film
below one eighth. A kelp segment hides the water level, so its row also
retains whole eighths below a full cell. The segment owns this water until
it is released. A checkpoint stores the complete balance for each
dimension: cells, soil, registered catchments and claims on rainfall,
runoff, held deliveries, vapour and the atmosphere clock. The journal
records absolute changes and removals in the same tick as the blocks,
items and scheduled work. A new whole-eighth kelp reserve requires the
last block write at that position in the same dimension and tick to be
kelp. A block record has no tick of its own: recovery refuses a new
reserve if a gap before the next liquid image or the end of the frame
makes ownership ambiguous. Replaying a delivery does not earn more rain.
Reopening a frozen or stopped world does not advance weather.

**Scheduled work.** Each dimension journals new deadlines and removals by
sequence, not another copy of the queue. A postponed row keeps its deadline,
priority and sequence. Even work created and consumed in one tick advances
the sequence fence. An empty covered column suppresses stale chunk work;
retiring that coverage is a separate change.

A frame can span multiple ticks. Each change has a distinct increasing
native tick in the frame for that dimension. Recovery counts only time held
*after* each addition, or after the checkpoint for an existing row. It checks
identity on a common clock before accepting the next change. A later removal
cannot hide an invalid row or an overflowing deadline.

The manifest records the next sequence, exact row, column and page counts,
and a checksum. The same transaction replaces the complete set of
`fluid_ticks/<dimension>/<ordinal>` pages, including a shrink to zero.
Each page holds up to 16,384 deadlines and 16,384 covered columns under the
unchanged 16 MiB record limit. Metadata reads verify contents, dimension,
ordinal, capture tick, lengths and checksum. Only a matching, successfully
projected capture releases the chunk's dirty mark, never WAL publication.

For a covered column the pages and journal own all liquid deadlines. The
same checkpoint writes an empty local liquid list, even on unrelated terrain
updates from older cached chunks. This keeps a dense queue out of chunk NBT
and prevents old work from reappearing. Retirement needs a successfully
projected empty checkpoint and no remaining live or cached copy. A skipped
projection or a journal removal alone cannot authorize retirement.

Until the first admission, an uncovered native seed keeps its local delays.
Admission schedules them once. Anvil import instead transfers the absolute
deadlines directly into pages before publishing terrain. Export reconstructs
covered liquid lists from the recovered queue, including overdue work.
Block and liquid queues can cover different columns. For each queue independently,
updates outside its coverage keep their remaining delay even at a nonzero export tick.

## Checkpoints

1. Tick freezes owned images every `CoreConfig.checkpoint_every_ticks` (default
   1,200). One periodic checkpoint in flight. Queue explicit saves behind it;
   request final checkpoint at shutdown. See [entity design](../decisions/0020-entity-checkpoints-at-one-million.md).
2. Before writing, gate and fsync WAL through captured tick. Commit all
   dimensions/domains in one immediate redb transaction. Exception: prior
   immediate block-log transaction upserts queued rows and deletes below
   retention floor. If ahead after crash, durable WAL replays idempotently.
3. Only after durable commit publish tick, ACK revisions and prune wholly
   covered batches. Before commit failure publishes/prunes nothing. Lost ACK
   or prune failure afterwards leaves recoverable state and possibly redundant
   WAL. Pin dirty revisions until matching ACK.
4. Offline `world prune` refuses published tails above manifest (`the last shutdown did not checkpoint the published journal tail`).
   Retain WAL; start and stop with successful final checkpoint before pruning.

**Manifest:** require exact `manifest` version in root and both children beside
per-domain entries. Bump for any added, removed or reinterpreted persisted
`CheckpointManifest` field, even `serde(default)`. Refuse mismatch, no converter
or previous reader. Mirror `MANIFEST_VERSION` from `crates/mc-core/src/native_checkpoint.rs`
in `crates/mc-world/src/native/checkpoint.rs` for non-core readers.

### Checkpoint marker

`<world>/checkpoint.marker` independently records immutable random `store_uuid`,
copy branch and last WAL-acknowledged checkpoint tick. Creation and Anvil import
write required ID once via `NativeStore::create`. Never invent a missing ID.
Redb repair can silently roll back to an older commit on checksum failure,
losing proof of newer tick or branch (Books R4-P1,
`WAL-REDB-REPAIR-ROLLS-BACK-BEHIND-PRUNED-CHECKPOINT`). Log every repair at
`error!`: callback cannot distinguish unclean shutdown from corrupt commit/header.

| Branch | Exact encoding |
|---|---|
| Created/imported root | 64 bytes, format 1 `[KCMARK 1][store id][tick][SHA-256]`, unchanged |
| `world restore` copy | 72 bytes, format 2, insert branch after store ID. Random 8 bytes, never root or backup branch. Two restores can collide (2^-64). |

Refuse format 2 with root branch. Never convert markers. Checkpoint writes on
writer's branch; crash-window rewrite keeps the branch read at open
(`DIVERGED-BACKUP-COPIES-SHARE-STORE-IDENTITY`).

**Checkpoint order, including first creation:** redb `Durability::Immediate`
→ temporary marker → `sync_all` → replace by rename → world-directory fsync
(`atomic_file::replace_file_durable`) → ACK → prune. Marker failure halts
world without ACK or pruning. Previous marker and retained WAL allow recovery.
On Windows `sync_parent_dir` is a no-op: rename survives process crash but
power loss may lose the directory entry, as with store and journal.

**Before replay:**

| Condition | Action |
|---|---|
| Checkpoint with missing/corrupt marker, header UUID mismatch, pre-ID/marker store | Refuse; no converter or invented identity |
| Store tick behind marker | Refuse: acknowledged checkpoint rolled back, WAL may be pruned |
| Store tick ahead | Commit-to-marker crash window: open and advance marker to stored tick |

**Backup and branching.** Hot backup copies marker, rejecting one ahead of
commit. Offline manifest hashes it as a world file. `world restore` is Unix
only (Linux/macOS). Windows cannot rename over a directory and holds its lease
inside the target; unlocking to replace it would allow another writer.

1. Lease empty target from before staging through cleanup. Verify every hash.
   Build only beside target in `<target>.restore-staging`. Check copied store
   ID and tick against verified in-memory backup marker; do not copy marker.
   On mismatch remove owned staging and report no world.
2. Keep store ID but mint a non-root branch distinct from backup's. Above
   checkpoint, `journal::rebind_tail` verifies each frame's store, branch,
   tick range, length and CRC, then rewrites and syncs **only** eight branch
   bytes. Keep covered batches unchanged. Write new marker last.
3. Sync files on write, fsync all staged directories, rename once over leased
   target, fsync parent. Interrupted restore leaves original (absent/empty)
   target or complete copy, never partial publication. `Core::open` initializes
   an absent/empty target as a **new** world. Only finished publication restores.
4. Refuse existing staging until operator removes it; never reuse or remove
   automatically. Clean up only owned staging and a still-empty target created
   by this restore. Preserve all other target contents.

**Reserved paths:** refuse `*.restore-staging` and `.krasnokamen-conversion-*`
by name or alias, even with valid marker, including as restore targets. Applies
at `Core::open`, offline recovery, `NativeStore::open_checked`, `check_marker_file`,
`store_marker::verify`/`check` and backup. Writable opens refuse before touching
store; read-only checks may follow read-only open. A staged checkpoint without
marker independently fails.

**Missing tail:** restore always publishes `journal/`, even empty. Offline
backup preserves empty directories. Only root may treat missing journal as
empty. Refuse recovery/backup of a restored copy without it, and restore of
such a backup, even without a cache for trial replay.

**Limits:** separate restores reject each other's journals; backing up a copy
retains its branch until next restore. Only the marker stores branch. Swapping
both marker and journal together can defeat detection. A sibling `state.redb`
at the same or later checkpoint can pass with the same store ID and receive a
foreign tail. A mid-batch checkpoint might fail range checks; never rely on it.
**Move and copy whole world directories only.** Require read-only trial recovery
through claimed tick for hot backup (`HOT-BACKUP-STATE-DATABASE-COPY-UNVERIFIED`).
Check store, branch and palette even for CRC-clean tails.

**Offline tools:** before first write or reported read use `NativeStore::open_checked`
(or `check_marker_file` for legitimate worldgen revision changes). Applies to
`world prune`, `world compact`, pregeneration, upgrade, `world census`,
`world probe`, crash and custody censuses. Never report/rewrite a rolled-back
store. Disk-full drills share the lease-holding `Arc<File>` between injected
writer and `NativeStore`, never reopen the DB.

**Container snapshot order.** Lazy WAL replay can restore slots without loading
chunks. Checkpointing only dirty chunks then pruning at the global fence can
lose omitted custody. Marking dirty alone is insufficient:

1. In every dimension **before freezing slots**, materialize dirty chunks,
   fold pending block writes and hydrate complete persisted inventories.
   An edit in an unloaded column may be the only reference to that column.
   Even a no-op can cause a lighting repair to save its unrelated inventories
   ([cold chest](../bugs/rows/CHECKPOINT-COLD-BLOCK-OVERLAY-ERASES-CHEST.toml)).
   A removed inventory may be the last live one in its column. Load the
   column even then, and discard only the retired cells before hydration.
   The final block ID alone cannot distinguish an untouched chest from
   one removed and replaced before the next save. Apply the same removals
   before replaying new slots ([cold removal](../bugs/rows/CHECKPOINT-COLD-CONTAINER-REMOVAL.toml)).
   Leave clean evicted chunks cold. A live inventory can outlast its chunk.
   Changing only the facing must keep even the latest unsaved slot edit;
   replacing the chest with a barrel must not transfer that inventory.
   This holds even if the column loads between the two writes. For older
   journals without explicit removal, compare each change of block family.
   Only retire slot and opaque images older than the change. If no saved
   column exists, resolve the original block with the world's selected
   generation inputs, never with an unrelated default generator.
   Apply this distinction before freezing slots, on WAL-only restart and
   in offline export. Fill vacant live entries only; newer WAL slots win
   even when emptied.
2. Project chest/furnace typed maps and hydrated hopper/brewing opaque owners.
   Late hydration can erase untouched neighbours. Refused load/hydration holds
   whole checkpoint and WAL; never publish partial inventories.
3. Require residency for opaque pot, chiseled bookshelf and lectern WAL images.
   Unreadable block/opaque replay refuses startup, including opaque-only campfire
   items, vault rewards and pending trial-spawner items. A rejected runtime
   write creates no unsaved custody. Only the six-slot owner hydrates chiseled
   bookshelves; exercise populated sixth slot, not three-slot wooden shelf.

Transfer tests include restart after pruning:
`container_transfer_replay_holds_unloadable_chunk_and_wal`,
`container_transfer_replay_materializes_full_healthy_chunk`.

## Startup and recovery

1. Acquire exclusive world-directory lease. Normal startup waits ≤30 s, then
   refuses. Offline maintenance/backup also need exclusive custody. Never use
   a live DB copy as offline backup.
2. Validate generation identity, dimensions, checkpoint and required records.
   Missing, malformed, inconsistent or unsupported state refuses. Missing DB
   beside existing history is not an empty world; explicitly import Anvil.
3. Fold contiguous published post-images/tombstones across all domains from
   checkpoint + 1, ignoring wholly covered batches. Reject gaps, foreign
   identity, truncation, checksum failures, trailing bytes and invalid JSON
   even in final batch. Never shorten or repair the log. Canonicalize retained
   player/entity NBT as below (`native_checkpoint.rs`, `core/recovery.rs`,
   `journal/replay.rs`). `CoreError::Storage` names invalid image; correct it
   or restore clean checkpoint/WAL.
4. Restore global Overworld pack selection from folded metadata before any
   generator. Discover directory/ZIP packs, preserve binary NBT, apply ordered
   vanilla/pack layers and filters, merge biome tags and stage bounded private
   image. Never modify shared caches. Invalid selected resources refuse. Warn
   and deselect missing packs. Warn by name and skip new packs failing load,
   preparation, validation or baseline checks in steps 5–6.
5. Before adoption validate checkpoint-only `level.dat/Data/KrasnokamenWorldgenInputs`
   (schema 1). Reject unknown/missing/duplicate fields or source/owner keys,
   unsupported schema, malformed lowercase SHA-256, invalid source/structure
   ownership or oversized records before identity/epoch changes. Use bounded
   direct file IDs (no backslashes or NUL). Historical owners may name removed
   packs. For valid changed inputs log old/new SHA and changed sources, mint
   terrain epoch, preserve baselines and use new generator only for new chunks.
6. Validate registries/templates and compile immutable generator values before
   spawn search or replay materialization. Discard image on compilation or
   refusal. Apply absolute edits to native baselines and restore remaining
   domains before serving. No Anvil or old JSON manifest fallback.

**Identity timing:** fresh worlds (including offline pregeneration) persist on
first checkpoint. Existing worlds lacking identity adopt in memory until next
normal positive-tick checkpoint; crash repeats adoption. No extra startup
transaction or synthetic tick. Crash after input change but before checkpoint
with WAL edits lacking stored baseline blocks next start even with unchanged
new inputs. Restore previous inputs or baseline. The baseline-before-WAL fence
is independent.

**Reload:** atomically reject hot enable/disable changing worldgen or changes
to selected worldgen. Skip newly discovered generator packs until restart.
Allow gameplay-only and effectively identical reloads.

Gamerule images retain canonical names and exact accepted values across checkpoint
and WAL replay. In particular, `random_tick_speed` keeps the vanilla nonnegative
`i32` range; recovery does not impose a lower operational cap or rewrite the value.

**Scoreboard `Tags`:** require one NBT string list when present. Reject
repeated keys (checkpoint already rejects duplicate compound names), malformed
lists or trailing opaque bytes before hydration, export or checkpoint. Normalize
repeated members in first-occurrence order. `duplicate_tags_checkpoint_and_wal_recovery_is_idempotent`
reopens twice; player WAL tests cover offline/live normalization and conflicting
keys. `export_refuses_ambiguous_player_tags_from_real_wal_without_publication`
requires unchanged source and no destination.

**Mob pose:** ordinary targets are runtime-only. WAL retains zombie aggressive
arms until admitted hostile evaluation reconciles and journals changes.
Checkpoint-only recovery starts at default and derives pose from live target.

**Items:** `PickupDelay: 32767` forbids pickup and merging. `Age: -32768`
(`INFINITE_LIFETIME`) never advances or despawns. Checkpoint and Anvil keep
vanilla short, import restores unsigned `u32::MAX`. Native checkpoint also
writes `krasnokamen:LifetimeAge=4294967295`; WAL entity/`ItemMotion` age is
`u32::MAX`. Never age on replay.

**Cow, pig, chicken and zombie-nautilus variants** (`/summon ... {variant:...}`):

- Checkpoint requires string identifier `variant` when present. Malformed
  native values refuse. Valid unknown datapack ID: `unknown variant ignored`
  with entity/species/ID, retain default including older imports. Anvil import
  drops malformed or unknown variants before hydration.
- `validate_entity` rejects WAL typed appearance with wrong species kind,
  metadata index or unregistered ID. Only Krasnokamen writes WAL.
- Absence/natural spawns use default, not biome selection. Hatched chickens
  inherit egg variant. Bred cows, pigs and chickens choose either parent fairly
  (`getBreedOffspring`, `javap`, `receipts/Q04CoreFix/javap`).

**First start:** `Core::open` writes and fsyncs `<world>/.krasnokamen-first-start`,
creates `native/state.redb.new`, renames committed store into place and removes
first-start marker after durable initial checkpoint. A remaining marker allows
interrupted-start retry. Refuse store lacking both checkpoint and marker. The
separate [checkpoint marker](#checkpoint-marker) stays for world lifetime.
Required player records must decode and match keys. Preserve offline custody.

### Datapack worldgen staging and identity fields

Pack worldgen resources are binary, not UTF-8 by default. Each selected pack
applies its filters to lower layers, then adds its own resources; builtin
vanilla occupies its actual selected position, and authored biome convention
defaults are its lowest layer. Biome tags merge in order, honor `replace` and
resolve required/optional references across namespaces. Worldgen JSON/NBT and
cache reports are staged as a private bounded copy; neither shared vanilla files
nor hard links are modified, and generators compile owned immutable values from
it. The staging directory is removed after construction, including refusal. The
reserved world-owned `.krasnokamen-worldgen` directory is disposable after a
crash only with its fsynced sibling `.krasnokamen-worldgen.owner` marker (or when
empty); the marker is never deleted with the tree, so a crash during cleanup
cannot erase ownership proof. Unowned nonempty paths, unexpected top-level
entries and symlinks refuse startup (`crates/mc-core/src/datapacks_worldgen.rs`).

`level.dat/Data` also carries Krasnokamen identity and clock fields that vanilla
does not own: `KrasnokamenTerrainEpoch` and `KrasnokamenEntitySalt` (world
identity) and `KrasnokamenSimHeldTicks` ([recovery clocks](#recovery-evidence-and-clocks)).
The normal checkpoint level-metadata path owns them and
`KrasnokamenWorldgenInputs`; there is no WAL image of them and no separate
startup transaction. Unsupported worldgen domains or types, including Moog
piece-count rules, refuse the whole pack through the one shared
`mc-data`/`mc-worldgen` supported-type authority; a removed pack's saved
structure starts stay untouched and inactive
([operator view](../OPERATING.md#datapacks-and-command-blocks)).

### Player custody admission

- Before projection reject missing, non-byte, out-of-range or repeated inventory
  and ender slots, and repeated/unsupported equipment slots. Check legacy
  `Inventory` before `PlayerEquipmentFix` can collapse armor/offhand duplicates.
  Name player and slot; preserve source, publish nothing. Stricter than vanilla
  `ItemStackWithSlot.CODEC`, `Inventory.load`, `PlayerEnderChestContainer.fromSlots`
  (default 0, skip invalid, last duplicate wins). Vanilla 26.1.2–26.3 writers
  always include `Slot`, even 0. `mc-world-conversion::player_slot_import_tests`.
- Require exactly 41 inventory slots before applying WAL player image. Reject
  whole world, not join-time defaults. Import/checkpoint require string `id` in
  nonempty item compounds including equipment, cursor and crafting. Empty
  compound = empty slot. `mc-core::native_checkpoint::tests::player_custody`.
- Reject duplicate projected names before first-match decode, opaque removal,
  WAL replay or serialization. WAL opaque NBT forbids even one empty root
  `player_owned_field` (`crates/mc-core/src/journal/player_nbt.rs`): typed
  image owns these and serialization removes them. Also forbid `recipeBook.recipes`
  (typed unlocked set); retain other book fields. Refuse before batch apply
  with UUID and field. `mc-world-conversion::wal_owned_player_fields_tests`.

### Shutdown and the world lease

`Core::shutdown` and `Drop for CoreInner` share `CoreInner::stop_owners`
(`crates/mc-core/src/core.rs`): signal tick → join tick (final checkpoint and
journal `Shutdown`) → join journal (final flush) → release lease. Both take the
same `Option` handles. With unpoisoned owner mutexes drop is idempotent and
cannot detach a writer. Regression:
`core_drop_join_tests::plain_drop_holds_the_world_lease_until_the_publication_commits`.

### Settlement furnace tasks

Villager `KrasnokamenSmelting` checkpoint NBT and WAL encode position, phase,
product and per-slot carry receipts. Only absent tag means no task; JSON `null`
is invalid. Write product explicitly. Missing legacy product means iron, not
null. Reject unknown/null products and collection tasks in load phase.

Receipts hold no items. Source slots, furnace contents/clocks and carry use
ordinary fenced post-images and checkpoint. Rebuild per-product promises.
Manifest fields/version unchanged. Older decoders reject product during
checkpoint hydration or WAL replay even for completed tasks still in tail.
Restore matching pre-upgrade backup to downgrade. Clearing this incompatibility
in place needs checkpoint without field plus covered WAL prune.

### Corpses

A killed living mob keeps its body for 20 ticks (vanilla `deathTime`) so
clients play the death tilt, but its death is the durable removal. A corpse is
a row on the dying clock (`EntityStore::is_dying`), not every `alive = false`
row. WAL images of the corpse carry `alive = false`, which replay folds as a
removal; a checkpoint writes no record for it and tombstones its UUID. A retired
deployed stand is removed at the commit tail and its UUID is likewise
tombstoned in the next checkpoint. Vanilla saves `DeathTime`; after a restart Krasnokamen shows no
remaining corpse, and the loot journaled at death exists once. Regressions:
`corpse_is_a_durable_removal_across_checkpoint_crash_and_reopen`,
`retracted_stand_checkpoint_keeps_the_returned_item_single_across_restart`;
[ADR 0020](../decisions/0020-entity-checkpoints-at-one-million.md).

### Battle allegiance

`Body.faction: u16` is native entity state; zero means unaffiliated.
`EntityStore::set_faction` marks WAL and incremental-checkpoint custody,
including a reset to zero. `EntityStateImage.faction` carries full/compact WAL
post-images; `krasnokamen:Faction` (`TAG_Int`, checked as 0–65535) is the
checkpoint projection. Both omit zero, leaving unaffiliated entity bytes unchanged.
Missing allegiance is zero; a wrong NBT type, out-of-range value or malformed WAL
value refuses decoding. Recovery and `/summon` use the same setter.
The key is visible to `/data` and NBT selectors while allegiance is nonzero;
no wire metadata or protocol change is needed. Allegiance travels with the body on transfer and
dense compaction.
The native checkpoint/WAL/restart regression is
`battle_faction_survives_native_checkpoint_wal_and_restart`. Persistence
changes require Main's independent review.

Shield presentation is entity appearance, not a runtime action clock: the
living-flags byte in `appearance.extra` is present in WAL entity post-images but
not in checkpoint entity records (`core/capture.rs`
`appearance_from_vanilla_entity` restores no living flags). Recovery keeps a WAL
pose until the next admitted AI decision; a checkpoint-only restart starts with
the shield lowered, like the zombie-arms pose above. Persisted staged-battle
action history rebuilds the visible guard pose on the first resumed battle tick.
Staging raises shields before the initial spawn, so starting a staged battle
does not republish every shield bearer's appearance.

### Battle decision history

**Authority:** global `battle/<dimension-id>` rows (v1) and dimension-wrapped
`Battle` WAL images share entity WAL fence and native transaction. Persist
phase/clock, regiment specs, leaders, orders, sections, stable IDs and ranks/files,
morale/rout/charge clocks, targets, escapes, actions, ammunition, weapon swaps,
retaliation, live holds/kits and named spectators. Reset emits an empty image,
not silence. Recovery sets a baseline even for immediate first-tick reset.

**Encoding:**

1. Write full checkpoint and full first `Battle` per dimension after each
   checkpoint capture or recovery. Never base a patch on checkpoint alone.
2. Within that tail `BattlePatch` records changed non-list image plus absolute
   changed elements and lengths for six aligned lists: roster members,
   regiments, fighters, fighter IDs, execution columns and removed IDs.
   Unchanged ticks write nothing.
3. `battle::persistence::fold_patch` rejects missing full base, missing list,
   excess length or invalid index. Unset extended entries remain `null` and
   fail decode. Harness `battle_recovery.py` `fold_battle` applies same rules.

**Upgrade:** no mixed-format WAL. Stamp `fighting` telemetry clock only on
fight-loop entry/exit. This changed schema without changing row version 1.
Older rows or tails after first battle tick refuse open. Before upgrading use
old binary `battle reset` then `save-all flush` (or authorized world reset).
A fugitive's guard hold is stamped once per flight, like the fight clock, and
resolved on the first pass that reads it, so a rout does not rewrite every
fleeing fighter each tick; recovery stays exact because the stamp and
`elapsed_ticks` share the image. An older binary opened mid-rout keeps such a
fighter in Guard until he is hit; run `battle reset` before a downgrade.
Regressions:
`battle_wal_journals_changed_parts_not_the_whole_image_each_tick`,
`battle_wal_patches_changed_parts_and_replays_the_live_image`,
`battle_wal_patch_refuses_without_a_full_image_or_with_bad_elements` and
`battle_wal_does_not_rejournal_a_routing_fighter_every_tick`.

Native entity custody remains sole authority for life, pose, equipment in hand
and mounts. Live battle bodies additionally journal changed intra-chunk poses through
`EntityMotion`, so replay cannot pair a new order/action with an older pose.
The compact pose does not move the native age/chunk-clock anchor; the existing
full crossing image still owns that anchor. Transient slots, position/faction
caches, grids, projections, work counters and connection IDs rebuild.

A native death image immediately tombstones the body. Its remaining 20-tick
presentation corpse can move, but no longer emits compact persisted poses;
replay still rejects every pose referencing an absent authoritative body.

- Reconcile pending/refused staging against proven tombstones in WAL and
  checkpoint. Dead bodies stop waiting for ground. Absence alone is not death;
  reject missing staged bodies.
- Pause retains retaliation until next running pass. Store only blows by living
  native attackers or held players (last identity survives disconnect, rebind
  on return). Exclude ordinary players, dead attackers and removed bodies,
  including departed horse extras and exploding creepers. Keep strict replay.
- On encoding error propagate typed failure. Halt before enqueue/publication,
  reliably disconnect and never checkpoint unjournaled state.
- Removed roster/execution IDs are historical, not spawn rights. Online and
  offline recovery reject missing live members, wrong side/liveness, unknown
  targets/actions, invalid roster indices or motion identities, malformed
  payloads and unsupported versions. Dead members may lack bodies.
- Reserve roster/execution tombstones and named roles' last wire IDs against
  reuse. Reconnect retargets references to new ID. Wait through auth lock and
  private hydration before camera binding or re-arm. Restore kit **only** from
  durable player pieces, never a fresh hold copy.
- Resume running battles, keep paused battles paused. No downtime accrual or
  tag reconstruction. `battle setup` reports existing battle; native backups
  retain it, Anvil does not. Cold actors retain valid in-reach opponents without
  searching or acting until simulated; admission alone cannot discard them.
Native replay initializes sensor ranges from vanilla blueprints; battle
recovery reconstructs the staged archer's authored range from its durable
bow/sword kit, whether staged or already claimed by the fighter.
Production-tick regressions:
`battle_resume_wal_published_tick_excludes_inflight_decisions_and_motion`,
`battle_resume_abrupt_checkpoint_commit_recovers_whole_history`,
`battle_resume_encoding_failure_halts_before_wal_or_publication` and
`battle_resume_sigkill_during_dying_body_keeps_tombstone_authority`.
Capture-boundary SIGKILL regressions cover an ordinary unheld player's actual
blow and staged-body death before settlement, after real terrain refusal, and
after waiting settlement. Each compares recovered history/native poses and a
subsequent checkpoint/restart; running battles also land further native damage.

### Migration transit custody

`transit/<uuid>` native global rows (version 1, canonical lowercase hyphenated
UUID, the record's lowest member) and dimension-enveloped `Transit` tick-WAL
post-images (a `None` image deletes) own households and lone residents between
settlements ([ADR 0023](../decisions/0023-offscreen-settlement-simulation.md)).
A member is never both a world entity and a transit member: the departure tick
removes the bodies (WAL `RemoveEntity`, checkpoint entity tombstones) and
inserts the record; the arrival tick restores the same UUIDs and deletes the
record. The checkpoint drops `transit/` rows the WAL deleted in the same native
transaction. Recovery fails closed when a UUID is both an entity and a member,
a member of two records, or a record household is also a settlement's; the
offline census reports `transit_records` / `transit_members` and refuses the
same duplicates. Binaries without this domain refuse such a store.
A departed member's entity row is tombstoned at the checkpoint after departure;
the store accepts that identity's live row again only in the checkpoint that
drops it from every transit row. Every other tombstone stays final
([ADR 0020](../decisions/0020-entity-checkpoints-at-one-million.md)).

Crash evidence reads the durable boundary itself: `krasnokamen world
custody-census --copy <disposable copy> --receipt <new file>` repairs the
copy, folds the checkpoint and the contiguous published WAL through offline
recovery's replay records (before any entity is restored), lists every villager
UUID and every transit record with its members, and fails when a member is
also an entity, is held by two records or its household is still a
settlement's. The `transit-crash` harness profile SIGKILLs a pinned release
server at the departure, in-transit and arrival cuts and checks that census,
the frozen recovery at the durable tick and the clean-stop `world census`.

## Quarantined chunks

Undecodable stored chunks or owner-refused block-entity/runtime records are
quarantined: never loaded, generated over or rewritten; stored bytes stay intact.

| Custody at refusal | Checkpoint/recovery |
|---|---|
| No unsaved state (load refused, never edited) | Skip chunk, checkpoint others; log dimension/position/reason/counts every capture. Skip scheduled block writes, local liquid clears (`scheduled projections skipped`) and debt/inhabited metadata, but retain the scheduled blocks and the manifest’s scheduled-fluid pages; restart restores the queues and retries skipped projections. |
| Unsaved state | Decline **whole** checkpoint every time (`checkpoint declined`), retain WAL and dirty marks. Early hydration reports `container_records`; capture reports unsaved entries/skipped scheduler projections. |
| WAL block/opaque image (e.g. campfire, hive, brushable block) needs an unreadable chunk | Refuse startup with load error; no checkpoint or dropped write. Stored chunk must become valid before replay can proceed. |

Unsaved = pending block writes, live container records, edited sections or
`block_entity_dirty` edit/removal mark (even with no remaining record).
Skipping those while advancing the whole-world fence can duplicate custody:
covered WAL is ignored even if retained. Runtime-refused live containers therefore
hold every checkpoint until restart even without edits; load-refused chunks
after restart skip only if replay adds no unsaved state.
There is no repair/remove-quarantined-chunk command: offline restore of a backup
loses subsequent play but preserves refused bytes for inspection.
Anvil/native loading validates crafter/shelf/shulker/conduit by **owning block**,
not record ID.

Behavioral regressions:
- `scheduled_ticks_of_a_refused_chunk_survive_checkpoint_and_restart`;
- `opaque_replay_into_a_chunk_refused_at_load_fails_recovery_and_keeps_the_wal`;
- `container_transfer_replay_*`: actual transfer, untouched neighboring chest,
  healthy materialization or refusal, repair, checkpoints and repeated
  restarts with full player/container custody. Matrix: chest/trapped/barrel/
  copper chest, furnace/smoker/blast furnace, hopper/brewing, dispenser/dropper,
  crafter/shulker/shelf/jukebox, decorated pot/chiseled bookshelf/lectern.
  Typed-only tails hold checkpoints; opaque-owner tails require residency and
  refuse unreadable startup ([capture ordering](#checkpoints)).

**RC5 bookshelf failure:** slots 1–3 passed both the three-slot shelf decoder
and six-slot owner. Wrong owner hydrated first; interaction replaced its wrong-size
inventory with empty six slots. Slots 4–6 instead refused load. Format did not
change: fix removes overlapping decoder.
`chiseled_bookshelf_old_save_interaction_preserves_all_books` uses the old stored
record, no live/WAL substitute, through interaction/restart. Earlier slot-6
refusal/custody tests did **not** prove absence of this slot-1–3 loss.

## Hazards and defense layers

Focused sources: `native_persistence_drill_tests.rs` and its
`native_checkpoint_pipeline_drill_tests.rs` sibling (`mc-core`), plus
`native/checkpoint_drill_tests.rs` (`mc-world`). Harness `test` filters are
`persistence_drills` and `native::checkpoint::drill_tests`, respectively.
The table describes assertions in the drills, **not their run status**; use
candidate-matched receipts for acceptance.

| Hazard | Defense layers | Drill assertions and scope |
|---|---|---|
| Take, insert or break splits item custody | Whole-tick post-images; one checkpoint transaction | The randomized model validates the selected operation, freezes complete named-token before/after owner-and-slot maps, then requires the appropriate map after recovery. Counts independently reject loss, changed identity and duplicate custody. |
| Refused request mutates items | Authoritative window validation | A wrong-window click must leave every named token's owner and slot unchanged, not merely its global count. Attempted operations, real mutations, actual append faults, faulted mutations and ordinary durable restarts have separate counters. |
| ENOSPC during a transfer-frame append | Failed append cannot supply WAL coverage; unpublished temporary files are ignored | Every byte boundary of a **real transfer frame** fails before publication. The production recovery fold over a pinned native checkpoint must retain the exact old placement. A complete published frame must yield the exact new placement. This is not a fresh Core process per byte. |
| Failed WAL writer keeps admitting work | Journal owner closes its queue without acknowledging the failed tick | A queued real transfer fails during append; neither its append ACK nor the queued checkpoint ACK/save reply may succeed. Native custody remains old and recovery must select the exact old placement. |
| Process stops at a WAL boundary | File fsync before rename; directory fsync for durable publication | Transfer subprocesses stop after create, write, file fsync, rename and directory fsync. Recovery requires the whole old or new owner/slot map. The unflushed rename is modeled both retained and lost. |
| ENOSPC in a native checkpoint backend write | Immediate redb transaction | The `mc-world` backend fails successive **write calls** until the first successful commit; complete old/new globals, player, entity, chunk and index records are checked. Its synthetic Score/Health fixture is not an item transfer or a core ACK/prune test. |
| Checkpoint gate or commit refusal loses a durable transfer | Journal queue owns WAL gate; native worker sends a negative ACK/save reply and does not prune on failure | A real take followed by an unpublished inverse transfer exercises a genuine coverage hole. A separate pre-commit failure follows a durably appended take. Tests inspect checkpoint-only player/chest slots, retained item-bearing WAL and recovered owners; both failure paths must refuse positive ACKs. The pre-commit hook is a generic injected error, not a physical ENOSPC in the core process. |
| Successful checkpoint prunes a newer transfer | Frozen capture; ACK and pruning after commit; pruning only through the committed tick | A take is captured, then a newer inverse transfer is append-ACKed before the native commit proceeds. An event-driven pre-commit probe requires no checkpoint ACK/save reply and no premature pruning. The committed checkpoint must contain the captured placement, send its matching positive ACK, remove covered WAL and retain/replay the newer inverse-transfer frame. |
| Process stops in the core checkpoint pipeline | WAL gate before native commit; ACK and pruning after commit | Item-transfer subprocesses stop at WAL-gated, pre-commit, native-committed, pre-ACK, ACK-sent and post-prune boundaries. Persisted stage receipts count only reached boundaries. Checkpoint-only custody must be entirely old or new; checkpoint plus retained WAL must recover the complete durable transfer. |
| Process stops inside a native transaction | One transaction across all participating records | Separate `mc-world` children exit after globals, chunks, entities, players and durable commit. These check storage atomicity, not the core queue or item-transfer semantics. |

The core drills run real `PlayerInput`s through `run_tick`; checkpoint jobs
then traverse the actual `journal_loop` queue, WAL gate and native writer
thread. They do not claim a live `Core::open` tick-thread/client gate.
Core recovery cases explicitly write a **new checkpoint**, prune its covered
WAL, drop the process state and recover again. Repeating `NativeStore::open`
in the transaction-only tests checks repeated database open, not that stronger
checkpoint/prune/recovery sequence.
The successful core case also applies the older capture's ACK to a live newer
inverse transfer and checkpoints that live state before restarting. Recovery
cannot hide a stale-ACK dirty-mark error by seeding fresh marks first.

These are bounded software-fault drills, not proof that storage hardware
honours fsync or survives arbitrary torn sectors. The WAL hook writes a prefix
and returns ENOSPC before publication. The native backend injects failures in
`write` only: `set_len` and `sync_data` delegate normally and their ENOSPC paths
are **not covered**. Native storage positives do not substitute for the core
pipeline receipts. Subprocess stops exit without database destructors; ordinary
model restarts drop the live state without a final checkpoint.

The randomized drill prepares a survival chest break with actual Start and idle
ticks appended through the same WAL writer before faulting the Finish tick.
The mining test helper's direct clock jump is unsuitable here: it leaves a
journal coverage gap, so append refuses before reaching the injected ENOSPC.

## Backup and restore

- **Offline:** stop and exclusively lease the world. Verify restore inventory
  and hashes. Assign fresh branch in unpublished staging and publish by rename.
- **Console hot backup:** native writer copies checkpoint + WAL between committed
  jobs. Decode and CRC-check every batch (Books R5 G3); match store, branch
  and palette. A filesystem copy of a live writer is not a backup.
- **Both:** require ordinary replay to claimed tick before success. Withdraw
  unreplayable copies ([marker](#checkpoint-marker)). Verify read-only or repair
  a scratch DB beside destination, never backup bytes. Budget archive + one DB
  on same volume outside inventory. Close before removal, report cleanup errors;
  crashes may leave `.verify-<pid>-<n>` for manual cleanup.
- **Lease:** redb and copy reader share exact lease handle and independent
  positioned reads. Never reopen path, duplicate Windows handle or unlock to copy.
  Offline operations also use lease handle. Callers send destination and reply
  channel only; join both writers and destroy DB before releasing world lease.
- **Windows:** use platform directory-sync helper. Conversion syncs only staged
  output files opened writable without creation/truncation
  ([FlushFileBuffers requires GENERIC_WRITE](https://learn.microsoft.com/en-us/windows/win32/api/fileapi/nf-fileapi-flushfilebuffers)).

Anvil omits native plugin/settlement authority and block history. Follow
[operations](../OPERATING.md) and [migration](../MIGRATION.md); inspect results.

## CoreUnload byte oracle

A refactor that must not change persisted bytes (the D65 CoreUnload slices) is
proved with the byte oracle below.

`tools/dev/bytecheck.sh BASE_TREE SLICE_TREE --out ABSOLUTE_RECEIPT_DIR`
compares the D65 deterministic fixture at matching ticks:

| Artifact | Comparison |
|---|---|
| Checkpoint | tick-1 native rows: version, capture tick, SHA-256, base64 payload |
| WAL | complete raw single-tick frames at ticks 2–3 |
| Recovery | live and offline `recover_offline → encode_checkpoint` at tick 3; fresh **base-world** copies, no tick thread |
| Export/censuses | every complete output file byte-for-byte (compression, headers, padding included), custody and crash censuses |

Requires local `data/vanilla`. Both captures use byte-verified copies of one
closed prepared store, preserving the WAL-v2 UUID without ignoring bytes.
`seed.json`/producer `input.json` record every seed file's size/SHA; absent or
changed immutable seed refuses cache reuse. Build receipts pin each producer
before discarding its private Cargo target, so only one scratch target is needed.

First run base/base in separate processes. Scratch controls reuse
`--base-run RECEIPT/base`; recorded base HEAD/source fingerprint must still match.
`--control X1|X2|X3` means respectively: swap `SettlementRecord.owner_name/anchor`,
swap `VillagerState.mining_progress/lumber_progress`, or swap only their NBT pushes.
X2 also changes `Transit.Record.members`' embedded villager in checkpoint/live
transit rows and Entity/Transit WAL. Classifier requires a complete 64-byte WAL-v5
header (length at offset 56) and valid payload CRC, but compares the **whole frame**.
Red requires all producers to finish and the exact expected row/WAL/export
difference; compile/recovery/missing-artifact errors are not red controls.
Ordinary comparison refuses any byte difference; verdict records each artifact.

Real-image gate:
`python3 tools/dev/bytecheck_real.py BASE_TREE SLICE_TREE RETAINED_RUN --out ABSOLUTE_RECEIPT_DIR`.
Stopped input contains `world/`, `plugins/`, `server.toml`; `--world PATH` selects
a certified alternative world subdirectory, copying only that world/plugins/config.
Hash every source file, verify snapshot, repair redb using base pin's normal
`NativeStore::open/drop` **on the copy only**, record post-repair hashes and refuse
changes outside `native/state.redb`. Freeze repaired input read-only; operations
get fresh writable copies. Never open original as DB; recheck its hashes afterward.

Each tree's fingerprinted public-API probe compares all encoded global/player/
entity rows, complete exports, custody/crash censuses and ordinary census after
frozen startup/shutdown. Ordinary-census projection drops source paths/backing-file
CRCs only, retaining checkpoint tick/counts and the complete receipt.
Require settlements and a tail advancing checkpoint; `tail-records.json` states
actual domains, including replayed climate/game-clock state. A frozen image
does not imply active settlement/transit WAL; synthetic fixture provides that coverage.
Build manifests separately hash ignored vanilla path/content; an old pin's
current data hash is an observation, never retroactive build provenance.
`--base-run PREVIOUS_RECEIPT` verifies/reuses frozen input, base fingerprint,
pin/artifacts. `--census-refusal EXACT_ERROR` proves matching canonical refusal,
not successful ordinary census.
