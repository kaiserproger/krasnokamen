//! [`Core`]: public handle — `open`, `submit`, tick driver, subscribe.
//!
//! - [`Core::open`] builds registries, recovers the journal, loads the world.
//! - [`Core::submit`] is callable from I/O threads: bounded, push-woken, never
//!   blocks (`false` = queue full, input dropped and counted).
//! - The tick thread runs at 20 TPS and delivers each [`TickOutput`] to a
//!   bounded broadcast channel (slow consumers skip to latest via `Lagged`)
//!   plus per-connection reliable [`PlayerChange`](crate::boundary::PlayerChange)
//!   outboxes (bounded; overflow disconnects). The journal thread owns
//!   appends/fsyncs/checkpoints behind a bounded FIFO work queue fed by the
//!   tick thread, which blocks when the queue is full (backpressure) so
//!   accepted batches are never dropped; recovery converges every domain to
//!   the last complete batch.
//!
//! The tick thread owns [`TickState`] and there is no shared outbox store; the
//! journal thread owns its writer/checkpoint work and they communicate by
//! message passing. Remaining shared locks on the tick path are the plugin
//! precommit authorization/session boundaries (`build_precommit.rs`).

use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use tokio::sync::broadcast;
use tokio::sync::mpsc::{Receiver, Sender, channel as mpsc_channel};

use crate::boundary::{PlayerChange, PlayerInput, TickOutput, TickTimes};
use crate::config::{CoreConfig, CoreError};
use crate::entities::EntityKind;
use crate::journal::{
    CheckpointManifest, JournalEntry, JournalWriter, Replay, block_pos_array, entity_id_int,
    prune_batches_through,
};
use crate::journal_budget::{JOURNAL_QUEUE_BYTES, JournalBudget};
use crate::registry::CoreRegistry;
use crate::tick::{TickState, run_tick};
use crate::world::ChunkWorld;
use mc_domain::{ConnectionId, EntityId};

#[path = "core_stop.rs"]
mod stop;

#[cfg(test)]
#[path = "core_stop_tests.rs"]
mod stop_tests;

#[cfg(unix)]
mod tick_health;

mod outbox;
pub(crate) use outbox::*;

/// Minimum interval between two "input queue full" warnings.
const INPUT_DROP_WARN_INTERVAL_MS: u64 = 10_000;

/// Rate limiter for the input-drop warning: at most one warning per
/// [`INPUT_DROP_WARN_INTERVAL_MS`] across every submitting thread.
///
/// Time is read from one monotonic [`Instant`] origin, never the wall clock,
/// so an NTP step can neither re-arm nor mute the warning, and there is no
/// zero-clock case: the first claim always warns. One atomic load on the drop
/// path and a CAS only when the interval has expired, so the full-queue path
/// never takes a lock and never logs per input.
#[derive(Debug)]
struct DropWarn {
    origin: std::time::Instant,
    /// Milliseconds since `origin` of the last emitted warning;
    /// [`DropWarn::NEVER`] until the first one.
    last_ms: AtomicU64,
}

impl DropWarn {
    /// `last_ms` value meaning "never warned".
    const NEVER: u64 = u64::MAX;

    fn new() -> Self {
        Self {
            origin: std::time::Instant::now(),
            last_ms: AtomicU64::new(Self::NEVER),
        }
    }

    /// True when this drop should warn; claims the interval when so.
    fn claim(&self) -> bool {
        self.claim_at(
            self.origin
                .elapsed()
                .as_millis()
                .min(u128::from(Self::NEVER - 1)) as u64,
        )
    }

    /// [`DropWarn::claim`] at `now_ms` after the origin, so the interval
    /// contract is testable without sleeping.
    fn claim_at(&self, now_ms: u64) -> bool {
        let last = self.last_ms.load(Ordering::Relaxed);
        if last != Self::NEVER && now_ms.saturating_sub(last) < INPUT_DROP_WARN_INTERVAL_MS {
            return false;
        }
        self.last_ms
            .compare_exchange(last, now_ms, Ordering::Relaxed, Ordering::Relaxed)
            .is_ok()
    }
}

/// Publish impulse epochs after travel, resolving stable entity ids in their
/// current world rather than only the world where the explosion happened.
pub(crate) fn observe_explosion_knockback(
    state: &TickState,
    output: &mut TickOutput,
    knockback_ticks: &mut Arc<std::collections::BTreeMap<ConnectionId, (u64, u64)>>,
) {
    let worlds =
        || std::iter::once(state).chain(state.other_dimensions.values().map(|world| &**world));
    let mut affected = BTreeSet::new();
    for world in worlds() {
        let Some(dimension) = output.in_dimension(world.dimension) else {
            continue;
        };
        for explosion in &dimension.changes.explosions {
            for &(entity, push) in &explosion.knockback {
                if push != [0.0; 3]
                    && let Some(connection) =
                        worlds().find_map(|world| world.connections.entity_connection(entity))
                {
                    affected.insert(connection);
                }
            }
        }
    }
    let live = |connection: &ConnectionId| {
        worlds().any(|world| world.connections.entity_of(*connection).is_some())
    };
    if !affected.is_empty() || knockback_ticks.keys().any(|id| !live(id)) {
        // `Arc::make_mut` walks the tree once (O(K) nodes, K = tracked
        // connections) because every published snapshot of the retained
        // broadcast window holds this map. It runs only on a tick that carries
        // an impulse or prunes a dead connection; an unchanged tick keeps the
        // same `Arc` (same pointer, same content). Measured and kept: the
        // alternative (a private map cloned only on change) copies on exactly
        // the same ticks.
        let epochs = Arc::make_mut(knockback_ticks);
        epochs.retain(|id, _| live(id));
        for connection in affected {
            let epoch = epochs.entry(connection).or_default();
            epoch.0 += 1;
            epoch.1 = output.tick;
        }
    }
    // Publish the epoch map into this tick's snapshot. Unconditionally: a
    // fresh `run_tick` snapshot starts with an empty map, so an unchanged tick
    // must still carry the current (non-empty) one.
    let epochs = Arc::clone(knockback_ticks);
    match Arc::get_mut(&mut output.snapshot) {
        // The tick loop's own snapshot is unique here.
        Some(snapshot) => snapshot.player_knockback_ticks = epochs,
        // A second holder exists (a reader that cloned this tick's snapshot
        // before publication, or a caller outside the tick loop). Never panic
        // the tick owner and never mutate a snapshot a reader holds: rebuild
        // this tick's snapshot with the current map and leave the held one as
        // it was.
        None => {
            let mut snapshot = (*output.snapshot).clone();
            snapshot.player_knockback_ticks = epochs;
            output.snapshot = Arc::new(snapshot);
        }
    }
}

#[path = "core_session.rs"]
mod session;
pub use session::PlayerSession;

#[cfg(test)]
#[path = "core_session_tests.rs"]
mod session_tests;

#[cfg(test)]
#[path = "core_input_drop_tests.rs"]
mod input_drop_tests;
use mc_world::ChunkGenerator;

/// Tick period: 20 TPS.
pub const TICK_PERIOD: std::time::Duration = std::time::Duration::from_millis(50);

/// Written before anything else of a new world and removed once its initial
/// checkpoint is durable. A start that finds it repeats the first start on what
/// the stopped one left; no player can have joined that world yet.
const FIRST_START_MARKER: &str = ".krasnokamen-first-start";

/// How long a start waits for another process to release the world. A
/// singleplayer client relaunched at once starts its server while the previous
/// one is still checkpointing on its way out; a world held for longer is
/// refused as before.
const WORLD_LEASE_WAIT: std::time::Duration = std::time::Duration::from_secs(30);

/// Test rendezvous: senders registered for a world dir receive `"waiting"`
/// when `Core::open` starts waiting for that world's lease.
#[cfg(test)]
pub(crate) static WORLD_LEASE_WAITING: std::sync::Mutex<
    Vec<(std::path::PathBuf, std::sync::mpsc::Sender<&'static str>)>,
> = std::sync::Mutex::new(Vec::new());

/// Per-world fault injection at the frozen native checkpoint's pre-commit gate:
/// the next commit for each armed world fails once. No native records or dirty
/// acknowledgements are published on this failure.
#[cfg(test)]
pub static FAIL_CHECKPOINT_AFTER_REGIONS: std::sync::Mutex<Vec<std::path::PathBuf>> =
    std::sync::Mutex::new(Vec::new());

/// Per-world test delay inside the native checkpoint commit (after the WAL gate).
#[cfg(test)]
pub(crate) static DELAY_CHECKPOINT_COMMIT: parking_lot::Mutex<
    Option<(std::path::PathBuf, std::time::Duration)>,
> = parking_lot::const_mutex(None);

/// Per-world test hook: the next native checkpoint commit panics (one shot).
#[cfg(test)]
pub(crate) static PANIC_CHECKPOINT_COMMIT: parking_lot::Mutex<Option<std::path::PathBuf>> =
    parking_lot::const_mutex(None);

/// Per-world crash boundary after the durable native commit and before ACK/pruning.
#[cfg(test)]
static FAIL_CHECKPOINT_AFTER_NATIVE_COMMIT: std::sync::Mutex<Option<std::path::PathBuf>> =
    std::sync::Mutex::new(None);

/// Per-world fault injection: the next checkpoint marker write for each armed
/// world fails once, after a successful native commit. The writer must then
/// send no positive ACK, prune nothing and stop (fail closed).
#[cfg(test)]
pub(crate) static FAIL_CHECKPOINT_MARKER: std::sync::Mutex<Vec<std::path::PathBuf>> =
    std::sync::Mutex::new(Vec::new());

/// Test hook: when armed with a world dir, every [`JournalWriter::append`]
/// for THAT dir fails with a storage error (simulates a torn/failed WAL
/// batch). The journal thread returns (receiver dropped); the tick loop's
/// next Append send fails and it halts (Disconnect all, no more publishes,
/// no checkpoints, no retry worker). Unit tests only (per-dir so parallel
/// tests never poison each other's journals).
#[cfg(test)]
pub static FAIL_JOURNAL_APPEND: std::sync::Mutex<Option<std::path::PathBuf>> =
    std::sync::Mutex::new(None);

/// Test hook: armed with a world dir and a `skip` count, [`JournalWriter::flush`]
/// for THAT dir lets `skip` flushes through and then fails every one with a
/// storage error (simulates a failed journal-directory fsync). A checkpoint
/// gate or a pre-backup flush then halts the world (fail closed, no retry).
/// The skip makes the two branches independently reachable: a backup command
/// flushes once for its forced checkpoint and once before the copy. Unit tests
/// only.
#[cfg(test)]
pub static FAIL_JOURNAL_FLUSH: std::sync::Mutex<Option<(std::path::PathBuf, u32)>> =
    std::sync::Mutex::new(None);

/// Test-only, world-scoped rendezvous after a successful durable append.
/// The observer may block the journal owner until a crash test kills it.
#[cfg(test)]
type JournalAppendObserver = (std::path::PathBuf, Box<dyn Fn(u64, &[JournalEntry]) + Send>);
#[cfg(test)]
pub(crate) static JOURNAL_APPEND_OBSERVER: std::sync::Mutex<Option<JournalAppendObserver>> =
    std::sync::Mutex::new(None);

/// Remote area ticket: keeps an area simulated without players.
#[derive(Debug, Clone)]
pub struct RemoteTicket {
    /// Ticket owner name.
    pub owner: String,
    /// Chunk center of the ticketed area.
    pub chunk: crate::boundary::ChunkPos,
    /// Radius in chunks.
    pub radius: u32,
    /// Reason string (debugging/audit).
    pub reason: String,
    /// Budget: max chunks this ticket may hold.
    pub budget_chunks: usize,
}
/// Only a completed checkpoint may acknowledge the captured queue tombstones.
/// The tick is the durable fence entity custody advances to (ADR 0020).
type CheckpointAck = Option<(
    u64,
    Vec<(crate::boundary::ChunkPos, u64)>,
    crate::block_ticks::BlockTicksImage,
    crate::fluids::FluidTicksImage,
    std::collections::BTreeMap<crate::dimensions::Dimension, crate::dimensions::checkpoint::Ack>,
)>;

type CheckpointWrite = (
    Vec<(crate::boundary::ChunkPos, u64)>,
    crate::dimensions::checkpoint::Written,
    mc_world::native::NativeCheckpointIo,
);

/// Work for the journal thread.
enum JournalWork {
    /// One committed tick's entries.
    Append {
        tick_lo: u64,
        tick_hi: u64,
        entries: Vec<JournalEntry>,
        plugin_ack: Option<std::sync::mpsc::Sender<u64>>,
        /// Bytes reserved from the journal budget for this batch; the journal
        /// thread returns them once the batch is appended.
        reserved: usize,
    },
    /// Checkpoint `tick` from a capture frozen on the tick thread, in
    /// write-ahead order (ADR 0013): the journal thread gates the WAL through
    /// `tick` (fsync), then forwards the job to the native writer thread, which
    /// commits every domain in one transaction, reports on the job's `done`
    /// channel and prunes. The tick thread never waits for the native write —
    /// queue admission is blocking backpressure while full — and the journal
    /// does not wait for the checkpoint commit either, but a later
    /// `RequireGenerated` does: the single native writer runs it after the
    /// commit, so the owner receives later `Append`s without publishing them
    /// until that baseline is durable. The ACK on `done` still only reports
    /// disk durability, never queue admission.
    Checkpoint(Box<CheckpointJob>),
    /// Freeze this tick's generated baselines before its dependent WAL: the
    /// journal owner holds every later item (up to `JOURNAL_HOLD_LIMIT` of
    /// them) and publishes none before the native writer's Immediate commit of
    /// this batch, so on a tick that generated chunks each later `Append`
    /// follows one native commit per batch. `wake` is the tick's own queue
    /// sender, carried only for that wait: the writer answers through it
    /// (`BaselineDurable`) and it dies with the job, so no owner-held sender can
    /// mask producer close.
    RequireGenerated {
        capture: Box<crate::world::ChunkCapture>,
        wake: std::sync::mpsc::SyncSender<JournalWork>,
    },
    /// The native writer's answer to one `RequireGenerated` handoff: it arrives
    /// through this queue after the batch's Immediate commit, so the journal
    /// owner wakes on the batch without polling. `serial` identifies the
    /// handoff, so a wake for a batch whose hold already took the direct
    /// channel answer is ignored. Never sent by the tick thread.
    BaselineDurable { serial: u64 },
    /// Stop the thread.
    Shutdown,
    /// Copy the native database and WAL after the last committed checkpoint into
    /// a caller-owned directory (hot backup).
    Backup(BackupJob),
}

/// One hot backup request; the answer arrives once the native writer has copied.
struct BackupJob {
    out: PathBuf,
    reply: std::sync::mpsc::Sender<Result<crate::hot_backup::HotBackup, CoreError>>,
}
/// Bounded journal work queue: 128 queued batches (6.4 s of ticks) behind the
/// one the journal thread is draining. The depth only absorbs journal-thread
/// stalls (an fsync waiting behind a multi-hundred-MB redb commit, measured
/// 0.1-1.6 s, parked the two-deep queue's tick for up to 267 ms): while the
/// journal keeps up the queue is empty. The tick thread still sends with
/// blocking `send`, so a journal slower than that parks the tick instead of
/// growing memory; accepted batches are never dropped or reordered.
///
/// One window is longer than this queue: while a generated baseline waits
/// behind an in-flight checkpoint commit, the owner holds up to
/// `JOURNAL_HOLD_LIMIT` (1024) further items in arrival order, so the visible
/// but unpublished tail is at most 128 queued + 1024 held items, 1152 in all
/// (about 57.6 s at 20 TPS when every batch is payload-free; the byte budget
/// still bounds payloads). A crash loses at most that tail, and only while the journal is
/// stalled. `SyncSender::send` fails only when the journal thread is gone
/// (receiver disconnected) — the existing fail-closed halt.
const JOURNAL_WORK_QUEUE: usize = 128;
/// Production journal work transport: `sync_channel` with room for
/// [`JOURNAL_WORK_QUEUE`] queued batches; `send` blocks while full and fails
/// only when the journal thread is gone.
fn journal_work_channel() -> (
    std::sync::mpsc::SyncSender<JournalWork>,
    std::sync::mpsc::Receiver<JournalWork>,
) {
    std::sync::mpsc::sync_channel(JOURNAL_WORK_QUEUE)
}

/// Queue one tick's `Append`. Reserves the batch's estimated bytes first
/// ([`JOURNAL_QUEUE_BYTES`] bounds the in-flight payload, the count cap alone
/// does not) and then sends; both block under backpressure. `Err` only when
/// the journal thread is gone.
fn send_append(
    work_tx: &std::sync::mpsc::SyncSender<JournalWork>,
    budget: &JournalBudget,
    tick: u64,
    entries: Vec<JournalEntry>,
    plugin_ack: Option<std::sync::mpsc::Sender<u64>>,
) -> Result<(), ()> {
    // Spare Vec capacity is resident too.
    let reserved = crate::journal_budget::entries_bytes(&entries)
        + (entries.capacity() - entries.len()) * std::mem::size_of::<JournalEntry>();
    budget.reserve(reserved).map_err(|_| ())?;
    work_tx
        .send(JournalWork::Append {
            tick_lo: tick,
            tick_hi: tick,
            entries,
            plugin_ack,
            reserved,
        })
        .map_err(|_| ())
}

/// Debug/test spawn request: spawn `count` mobs of `type_id`, spread over a
/// generated area (`spread`) or crowded in one 2x2-chunk area.
/// The core handle. Cloneable; all methods are thread-safe.
#[derive(Debug, Clone)]
pub struct SpawnRequest {
    /// Protocol entity type id.
    pub type_id: u32,
    /// How many to spawn.
    pub count: usize,
    /// Spread over the area vs crowded in 2x2 chunks.
    pub spread: bool,
    /// Global index of the first entity in this batch (spread grid offset).
    pub start: usize,
    /// Total entities across all batches (spread grid size).
    pub total: usize,
}

mod recovery;
pub(crate) use recovery::*;

mod moderation_selector;
pub(crate) mod session_mirror;
mod tick_loop;
/// A currently joined player selected for an edge moderation command.
pub type ModerationPlayer = (ConnectionId, uuid::Uuid, String);
use tick_loop::*;

mod bench;
pub use bench::*;

mod capture;
pub(crate) use capture::*;

mod journal;
pub(crate) use journal::*;

#[derive(Debug)]
pub struct Core {
    inner: Arc<CoreInner>,
}

/// Test-only: live owner threads. A test waits on it (a terminal event, not a
/// poll) to observe that every owner has ended, e.g. after stopping a control
/// run whose plain drop detached them.
#[cfg(test)]
#[derive(Debug)]
pub(crate) struct OwnerWatch {
    live: std::sync::Mutex<usize>,
    ended: std::sync::Condvar,
}

#[cfg(test)]
impl OwnerWatch {
    fn new() -> Self {
        Self {
            live: std::sync::Mutex::new(0),
            ended: std::sync::Condvar::new(),
        }
    }

    fn enter(&self) {
        *self
            .live
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) += 1;
    }

    fn exit(&self) {
        let mut live = self
            .live
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *live = live.saturating_sub(1);
        if *live == 0 {
            self.ended.notify_all();
        }
    }

    /// Blocks until every owner has ended; false on timeout.
    pub(crate) fn wait_zero(&self, timeout: std::time::Duration) -> bool {
        let deadline = std::time::Instant::now() + timeout;
        let mut live = self
            .live
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        while *live > 0 {
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            if left.is_zero() {
                return false;
            }
            live = self
                .ended
                .wait_timeout(live, left)
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .0;
        }
        true
    }
}

/// One live owner thread for the test-only watch.
#[cfg(test)]
struct OwnerAliveGuard(Arc<OwnerWatch>);

#[cfg(test)]
impl OwnerAliveGuard {
    fn new(watch: Arc<OwnerWatch>) -> Self {
        watch.enter();
        Self(watch)
    }
}

#[cfg(test)]
impl Drop for OwnerAliveGuard {
    fn drop(&mut self) {
        self.0.exit();
    }
}

type KnockbackPublication =
    Arc<parking_lot::RwLock<Arc<std::collections::BTreeMap<ConnectionId, (u64, u64)>>>>;

#[cfg(test)]
impl Core {
    /// Test-only: the live-owner watch, for waiting on a terminal owner-end
    /// event instead of polling a counter.
    pub(crate) fn owners_probe(&self) -> Arc<OwnerWatch> {
        Arc::clone(&self.inner.owners)
    }

    /// Test-only: a clone of the shutdown sender so a control run whose plain
    /// drop detached the owners can still stop them afterwards (the tick's
    /// shutdown branch treats a disconnected channel as "not a signal").
    pub(crate) fn shutdown_sender_probe(&self) -> Option<std::sync::mpsc::Sender<()>> {
        self.inner
            .shutdown_tx
            .lock()
            .ok()
            .and_then(|guard| guard.as_ref().cloned())
    }
}

#[derive(Debug)]
struct CoreInner {
    #[cfg(test)]
    recovered_tick: u64,
    input_tx: Sender<PlayerInput>,
    spawn_tx: Sender<SpawnRequest>,
    ticket_tx: Sender<RemoteTicket>,
    moderation_selector_tx: Sender<moderation_selector::Request>,
    checkpoint_tx: std::sync::mpsc::Sender<std::sync::mpsc::Sender<bool>>,
    backup_tx: std::sync::mpsc::Sender<BackupJob>,
    #[cfg(test)]
    backup_admission_pause: std::sync::Mutex<
        Option<(
            std::sync::mpsc::SyncSender<()>,
            std::sync::mpsc::Receiver<()>,
        )>,
    >,
    input_dropped: AtomicU64,
    /// Rate limiter for the "input queue full" warning beside the counter.
    input_drop_warn: DropWarn,
    /// Weak: only the tick thread owns the `Sender`, so its exit (halt or
    /// shutdown) closes every subscriber instead of leaving them waiting.
    tick_tx: broadcast::WeakSender<TickOutput>,
    /// Broadcast capacity the tick channel was built with. An edge reader that
    /// keeps per-output history bounds it by exactly this window.
    broadcast_cap: usize,
    /// Alias of the canonical epoch map in the latest native publication.
    knockback_publication: KnockbackPublication,
    /// Read-only timings published after all active tick work, never blocking.
    timing_tx: broadcast::WeakSender<(u64, TickTimes)>,
    /// Test-only acknowledgement from the tick owner's pause branch.
    #[cfg(test)]
    pause_state: tokio::sync::watch::Receiver<Option<u64>>,
    outbox: ReliableOutbox,
    /// The halt's reason, set by the tick owner before its broadcast closes.
    halt_reason: Arc<std::sync::OnceLock<String>>,
    shutdown_tx: std::sync::Mutex<Option<std::sync::mpsc::Sender<()>>>,
    tick_handle: std::sync::Mutex<Option<std::thread::JoinHandle<()>>>,
    journal_handle: std::sync::Mutex<Option<std::thread::JoinHandle<()>>>,
    world_lease: std::sync::Mutex<Option<std::fs::File>>,
    /// Test-only watch of live owner threads.
    #[cfg(test)]
    owners: Arc<OwnerWatch>,
    worker_count: usize,
    /// World spawn fixed at open (manifest or spawn finder).
    world_spawn: [i32; 3],
    /// Immutable game data the tick runs on (recipes, items, blocks), as the
    /// world opened with it.
    registry: Arc<CoreRegistry>,
    /// The config this world opened with; a hot backup's trial restore recovers
    /// the copy under exactly these inputs.
    config: CoreConfig,
    /// The WAL binding this world writes and would accept back: its store id
    /// and the palette of the registry recovery runs on.
    wal_identity: crate::journal::WalIdentity,
    /// The registry the tick runs on now: a datapack reload replaces it.
    live_registry: Arc<std::sync::RwLock<Arc<CoreRegistry>>>,
    /// `send_command_feedback`, published by the tick for the edge's own replies.
    command_feedback: Arc<std::sync::atomic::AtomicBool>,
    plugin_commands: Arc<[(String, u8)]>,
    plugin_packages: Vec<mc_script::PluginPackage>,
    plugin_stats: Arc<crate::plugin::PluginStats>,
    build_gate: crate::build_precommit::Gateway,
    /// Fail-closed edge projection: only tick-observed unlocked sessions pass.
    require_plugin_login: bool,
    unlocked_sessions: Arc<session_mirror::SessionMirror>,
    /// Overworld far-terrain LOD tiles, read beside the chunk workers.
    lod: crate::lod::LodSource,
    /// Bounded immutable real-chunk terrain sources per dimension.
    terrain: [Arc<crate::terrain::TerrainSource>; 3],
    /// Stable opaque world identity for DH LevelInit (random hex, persisted
    /// through the native owner path, never seed-derived).
    terrain_epoch: String,
}

/// Baseline generator for data fixtures without selected packs.
/// Production/offline callers retain [`Core::overworld_generator`] instead.
#[cfg(test)]
pub(crate) fn overworld_terrain(
    config: &CoreConfig,
    registry: &CoreRegistry,
) -> Result<mc_worldgen::TerrainGenerator, CoreError> {
    overworld_terrain_from(config, registry, None)
}

pub(crate) fn overworld_terrain_from(
    config: &CoreConfig,
    registry: &CoreRegistry,
    inputs: Option<&crate::datapacks::worldgen::Inputs>,
) -> Result<mc_worldgen::TerrainGenerator, CoreError> {
    let mut terrain = mc_worldgen::TerrainGenerator::new(config.seed, Arc::clone(&registry.blocks));
    if let Some(vanilla_data_dir) = config.vanilla_data_dir.as_deref() {
        terrain
            .load_vanilla_worldgen(vanilla_data_dir)
            .map_err(CoreError::Worldgen)?;
        // Listing sites and placing their blocks/inhabitants share this
        // one validated plan source, built once before the tick thread.
        let tags = registry
            .worldgen_tags
            .as_ref()
            .expect("full vanilla registry has shared worldgen tags");
        let biome_tags: Arc<dyn mc_worldgen::vanilla_features::BiomeTagIndex + Send + Sync> =
            match inputs {
                Some(inputs) => inputs.biome_tags.clone(),
                None => tags.clone(),
            };
        let villages =
            mc_data::Identifier::parse("minecraft:villages").expect("static village structure set");
        let closure = Arc::new(
            mc_worldgen::village::load_village_closure(
                vanilla_data_dir,
                &villages,
                &registry.blocks,
            )
            .map_err(|error| CoreError::Worldgen(error.to_string()))?,
        );
        if let Some(inputs) = inputs {
            for structure in &closure.structures {
                if inputs
                    .biome_tags
                    .structure_dimension(&structure.spec)
                    .map_err(CoreError::Worldgen)?
                    != crate::dimensions::Dimension::Overworld
                {
                    return Err(CoreError::Worldgen(
                        "overworld village set contains Nether biomes".into(),
                    ));
                }
            }
        }
        let decor = Arc::new(
            mc_worldgen::village::VillageDecor::compile(
                vanilla_data_dir,
                &closure,
                &mc_worldgen::vanilla_features::BlockSemantics::new(
                    &registry.blocks,
                    tags.as_ref(),
                ),
            )
            .map_err(|error| CoreError::Worldgen(error.to_string()))?,
        );
        let plans = mc_worldgen::village::plan_source::VillagePlanSource::new(
            closure,
            decor,
            config.seed,
            Arc::clone(&registry.blocks),
            tags.clone(),
            Arc::clone(&biome_tags),
        )
        .map_err(|error| CoreError::Worldgen(error.to_string()))?;
        terrain = terrain.with_village_plans(Arc::new(plans));
        let mut sets: Vec<_> = ["ancient_cities", "trail_ruins", "trial_chambers"]
            .into_iter()
            .map(|set| mc_data::Identifier::parse(format!("minecraft:{set}")).expect("static set"))
            .collect();
        if let Some(inputs) = inputs {
            for set in inputs
                .structure_sets
                .get(&crate::dimensions::Dimension::Overworld)
                .into_iter()
                .flatten()
            {
                if *set != villages && !sets.contains(set) {
                    sets.push(set.clone());
                }
            }
        }
        for set in sets {
            let closure = Arc::new(
                mc_worldgen::village::load_village_closure(
                    vanilla_data_dir,
                    &set,
                    &registry.blocks,
                )
                .map_err(|error| CoreError::Worldgen(error.to_string()))?,
            );
            if let Some(inputs) = inputs {
                for structure in &closure.structures {
                    if inputs
                        .biome_tags
                        .structure_dimension(&structure.spec)
                        .map_err(CoreError::Worldgen)?
                        != crate::dimensions::Dimension::Overworld
                    {
                        return Err(CoreError::Worldgen(
                            "overworld structure set contains Nether biomes".into(),
                        ));
                    }
                }
            }
            let decor = Arc::new(
                mc_worldgen::village::VillageDecor::compile(
                    vanilla_data_dir,
                    &closure,
                    &mc_worldgen::vanilla_features::BlockSemantics::new(
                        &registry.blocks,
                        tags.as_ref(),
                    ),
                )
                .map_err(|error| CoreError::Worldgen(error.to_string()))?,
            );
            let source = mc_worldgen::village::plan_source::VillagePlanSource::new(
                closure,
                decor,
                config.seed,
                Arc::clone(&registry.blocks),
                tags.clone(),
                Arc::clone(&biome_tags),
            )
            .map_err(|error| CoreError::Worldgen(error.to_string()))?;
            terrain = terrain.with_jigsaw_source(Arc::new(source));
        }
    }
    let mut terrain = crate::plugin_startup::apply_worldgen(registry, terrain)?;
    if config.worldgen_gpu {
        match terrain.enable_gpu() {
            Ok(adapter) => tracing::info!(%adapter, "Overworld chunk density runs on the GPU"),
            Err(error) => {
                tracing::warn!(%error, "GPU worldgen unavailable; chunk density runs on the CPU");
            }
        }
    }
    Ok(terrain)
}

/// Serving and offline conversion share the same immutable Nether generator.
pub(crate) fn nether_terrain(
    config: &CoreConfig,
    registry: &CoreRegistry,
    inputs: Option<&crate::datapacks::worldgen::Inputs>,
) -> Result<mc_worldgen::NetherGenerator, CoreError> {
    let mut terrain =
        mc_worldgen::NetherGenerator::try_new(config.seed, Arc::clone(&registry.blocks))
            .map_err(|error| CoreError::Worldgen(error.to_string()))?;
    if let Some(root) = config.vanilla_data_dir.as_deref() {
        terrain
            .load_vanilla_worldgen(
                root,
                Arc::clone(
                    registry
                        .worldgen_tags
                        .as_ref()
                        .expect("full vanilla registry has worldgen tags"),
                ),
            )
            .map_err(CoreError::Worldgen)?;
    }
    if let Some(inputs) = inputs
        && let Some(root) = inputs.root()
        && let Some(sets) = inputs
            .structure_sets
            .get(&crate::dimensions::Dimension::Nether)
    {
        let tags = registry
            .worldgen_tags
            .as_ref()
            .expect("full vanilla registry has worldgen tags");
        for set in sets {
            let mut closure =
                mc_worldgen::village::load_village_closure(root, set, &registry.blocks)
                    .map_err(|e| CoreError::Worldgen(e.to_string()))?;
            closure.dimension_bounds = (
                mc_worldgen::nether::NETHER_MIN_Y,
                mc_worldgen::nether::NETHER_CEILING_Y + 1,
            );
            let closure = Arc::new(closure);
            let decor = Arc::new(
                mc_worldgen::village::VillageDecor::compile(
                    root,
                    &closure,
                    &mc_worldgen::vanilla_features::BlockSemantics::new(
                        &registry.blocks,
                        tags.as_ref(),
                    ),
                )
                .map_err(|e| CoreError::Worldgen(e.to_string()))?,
            );
            let source = mc_worldgen::village::plan_source::VillagePlanSource::new(
                closure,
                decor,
                config.seed,
                Arc::clone(&registry.blocks),
                tags.clone(),
                inputs.biome_tags.clone(),
            )
            .map_err(|e| CoreError::Worldgen(e.to_string()))?;
            terrain = terrain.with_jigsaw_source(Arc::new(source));
        }
    }
    Ok(terrain)
}

pub(crate) fn end_terrain(
    config: &CoreConfig,
    registry: &CoreRegistry,
) -> Result<mc_worldgen::end::EndGenerator, CoreError> {
    let generator =
        mc_worldgen::end::EndGenerator::try_new(config.seed, Arc::clone(&registry.blocks))
            .map_err(|err| CoreError::Worldgen(err.to_string()))?;
    let Some(root) = config.vanilla_data_dir.as_deref() else {
        return Ok(generator);
    };
    generator
        .with_vanilla_data(root, &registry.blocks)
        .map_err(|err| CoreError::Worldgen(err.to_string()))
}

/// Lease the world directory. A world leased elsewhere is waited for up to
/// [`WORLD_LEASE_WAIT`], then refused.
fn lock_world_lease(world_dir: &std::path::Path) -> Result<std::fs::File, CoreError> {
    let refuse = |e: &dyn std::fmt::Display| {
        CoreError::Storage(format!(
            "world {} is already leased: {e}",
            world_dir.display()
        ))
    };
    let lease = mc_world::storage::open_for_lease(world_dir)
        .map_err(|e| CoreError::Storage(e.to_string()))?;
    match lease.try_lock() {
        Ok(()) => return Ok(lease),
        Err(std::fs::TryLockError::WouldBlock) => {}
        Err(std::fs::TryLockError::Error(e)) => return Err(refuse(&e)),
    }
    tracing::info!(target: "mc_core::lease", world = %world_dir.display(), "world is in use; waiting for its holder to exit");
    #[cfg(test)]
    for (dir, waiting) in WORLD_LEASE_WAITING.lock().expect("lease hook").iter() {
        if dir == world_dir {
            let _ = waiting.send("waiting");
        }
    }
    // The blocking lock runs on its own thread so the wait is bounded; after a
    // timeout that thread's late lock is released when its send fails.
    let (locked_tx, locked) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("world-lease".into())
        .spawn(move || {
            let _ = locked_tx.send(lease.lock().map(|()| lease));
        })
        .map_err(|e| CoreError::Storage(e.to_string()))?;
    match locked.recv_timeout(WORLD_LEASE_WAIT) {
        Ok(Ok(lease)) => Ok(lease),
        Ok(Err(e)) => Err(refuse(&e)),
        Err(_) => Err(refuse(&format_args!(
            "still held after {} s",
            WORLD_LEASE_WAIT.as_secs()
        ))),
    }
}

fn report_native_repair_failure(
    repairs: u64,
    commit_rollbacks: u64,
    operation: &'static str,
    error: &CoreError,
) {
    if repairs > 0 {
        tracing::error!(
            repairs,
            commit_rollbacks,
            operation,
            error = %error,
            "redb native-store repair could not be verified; a committed transaction may have been rolled back"
        );
    }
}

impl Core {
    /// The WAL binding this world writes and would accept back: the store id
    /// and the palette of the registry recovery runs on. Tooling and tests that
    /// read this world's journal beside a running core need exactly this value.
    #[must_use]
    pub fn wal_identity(&self) -> crate::journal::WalIdentity {
        self.inner.wal_identity
    }

    /// Open the world: build registries, recover the journal, spawn the tick
    /// and journal threads.
    pub fn open(mut config: CoreConfig) -> Result<Self, CoreError> {
        stop::install_panic_hook();
        config
            .test_acceleration
            .startup()
            .map_err(CoreError::Config)?;
        // A restore or conversion staging directory may already hold a store
        // and a valid marker; it is refused by name before anything is created
        // or leased there.
        mc_world::store_marker::refuse_unpublished(&config.world_dir)
            .map_err(|error| CoreError::Storage(format!("{error}; the runtime refuses it")))?;
        // R4-P2: creating the world directory must persist its own entry, or a
        // power loss after the first durable store/ journal publication can
        // remove the whole world (Books R4-P2).
        mc_world::atomic_file::create_dir_all_durable(&config.world_dir)
            .map_err(|e| CoreError::Storage(e.to_string()))?;
        let world_lease = lock_world_lease(&config.world_dir)?;
        let path = config.world_dir.join("native/state.redb");
        let first_start = config.world_dir.join(FIRST_START_MARKER);
        let resumed = first_start.exists();
        let fresh = resumed || !path.exists();
        if fresh && !resumed {
            match std::fs::read_dir(&config.world_dir) {
                Ok(entries) => {
                    for entry in entries {
                        let entry = entry.map_err(|e| CoreError::Storage(e.to_string()))?;
                        let name = entry.file_name();
                        if name != "datapacks" && name != mc_world::storage::WORLD_LEASE_FILE_NAME {
                            return Err(crate::native_checkpoint::import_required(&config));
                        }
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(CoreError::Storage(e.to_string())),
            }
        }
        let registry = Arc::new(CoreRegistry::load(config.vanilla_data_dir.as_deref())?);
        let mut plugin_runtime = crate::plugin::PluginRuntime::open(&config)?;
        if let Some(runtime) = &plugin_runtime
            && !runtime.required_auth_plugins.is_empty()
            && !config.require_plugin_login
        {
            tracing::info!(
                plugins = ?runtime.required_auth_plugins,
                "auth plugin deployed: new sessions stay locked until it unlocks them"
            );
            config.require_plugin_login = true;
        }
        let mut registry = Arc::try_unwrap(registry).expect("registry has no readers at startup");
        // Native settlement startup installs on the same pipeline whether or
        // not a plugin deployment exists: the default contribution carries no
        // packages, so `apply` admits only the native catalog. One call either
        // way; the runtime path additionally fills catalogs below.
        match &plugin_runtime {
            Some(runtime) => crate::plugin_startup::apply(
                &mut registry,
                runtime.contribution(),
                runtime.ore_profile(),
                runtime.client_bundles(),
            )?,
            None => crate::plugin_startup::apply(
                &mut registry,
                &mc_plugin_host::DeploymentContribution::default(),
                None,
                &[],
            )?,
        }
        if let Some(runtime) = &mut plugin_runtime {
            runtime.load_catalogs(&registry)?;
        }
        let registry = Arc::new(registry);
        let plugin_commands = plugin_runtime
            .as_ref()
            .map(crate::plugin::PluginRuntime::commands)
            .unwrap_or_default();
        let plugin_packages = plugin_runtime
            .as_ref()
            .map(|runtime| runtime.boundary.deployed_packages().to_vec())
            .unwrap_or_default();
        let plugin_stats = plugin_runtime
            .as_ref()
            .map(|runtime| Arc::clone(&runtime.stats))
            .unwrap_or_default();
        let (mut build_gate, build_queries) = crate::build_precommit::Gateway::new(
            plugin_runtime
                .as_ref()
                .map(|runtime| runtime.boundary.clone()),
        );
        if fresh && !resumed {
            std::fs::File::create(&first_start)
                .and_then(|marker| marker.sync_all())
                .and_then(|()| mc_world::atomic_file::sync_parent_dir(&first_start))
                .map_err(|e| CoreError::Storage(e.to_string()))?;
        }
        let identity = crate::native_checkpoint::native_identity(&config);
        let repairs_before = mc_world::native::redb_repairs();
        let rollbacks_before = mc_world::native::redb_commit_rollbacks();
        if fresh && !path.exists() {
            // Created under a temporary name and renamed once redb has committed
            // it, so `state.redb` is never a partly written file. A temporary
            // file found here was left by a stopped first start and never
            // became the world's store.
            let creating = path.with_extension("redb.new");
            let refuse = |e: std::io::Error| CoreError::Storage(e.to_string());
            std::fs::create_dir_all(path.parent().expect("native DB parent")).map_err(refuse)?;
            match std::fs::remove_file(&creating) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(refuse(e)),
                _ => {}
            }
            drop(
                mc_world::native::NativeStore::create(&creating, identity)
                    .map_err(|e| crate::native_checkpoint::open_refusal(&config, &creating, e))?,
            );
            std::fs::rename(&creating, &path).map_err(refuse)?;
            mc_world::atomic_file::sync_parent_dir(&path).map_err(refuse)?;
        }
        let store = Arc::new(
            mc_world::native::NativeStore::open(&path, identity).map_err(|e| {
                let error = crate::native_checkpoint::open_refusal(&config, &path, e);
                report_native_repair_failure(
                    mc_world::native::redb_repairs().saturating_sub(repairs_before),
                    mc_world::native::redb_commit_rollbacks().saturating_sub(rollbacks_before),
                    "native_open",
                    &error,
                );
                error
            })?,
        );
        let repairs = mc_world::native::redb_repairs().saturating_sub(repairs_before);
        let commit_rollbacks =
            mc_world::native::redb_commit_rollbacks().saturating_sub(rollbacks_before);
        // Stopped between the initial checkpoint and removing the marker.
        let fresh = fresh
            && !store.has_checkpoint().map_err(|e| {
                let error = CoreError::Storage(e.to_string());
                report_native_repair_failure(repairs, commit_rollbacks, "checkpoint_probe", &error);
                error
            })?;
        // The callback cannot exclude a damaged-header switch. Do not call a
        // repair benign until the checkpoint marker and complete WAL replay
        // have verified the recovered state below.
        #[cfg(test)]
        crate::native_checkpoint::tests::register_store(&config, &store)?;
        // Books R4-P1: before any replay, refuse a store that the checkpoint
        // marker proves lost a committed checkpoint. A store ahead of the
        // marker is the crash window between the commit and the marker write;
        // it is accepted and the marker is rewritten.
        let store_tick = store.checkpoint_tick().map_err(|e| {
            let error = CoreError::Storage(e.to_string());
            report_native_repair_failure(repairs, commit_rollbacks, "checkpoint_read", &error);
            error
        })?;
        // A first start interrupted between its tick-0 commit and the first
        // marker write never served a player. The first-start file is the
        // bootstrap proof: exactly that state (first-start present, no marker,
        // checkpoint 0) publishes the pair once from the store it just created.
        // Every other missing or corrupt marker is refused by the check below.
        if resumed
            && store_tick == Some(0)
            && mc_world::store_marker::read(&config.world_dir)
                .map_err(|e| CoreError::Storage(e.to_string()))?
                .is_none()
        {
            mc_world::store_marker::write(
                &config.world_dir,
                store.store_uuid(),
                mc_world::store_marker::ROOT_BRANCH,
                0,
            )
            .map_err(|error| {
                let error = CoreError::Storage(format!(
                    "world {}: interrupted first start could not publish its checkpoint \
                         marker: {error}",
                    config.world_dir.display()
                ));
                report_native_repair_failure(
                    repairs,
                    commit_rollbacks,
                    "checkpoint_marker_write",
                    &error,
                );
                error
            })?;
        }
        mc_world::store_marker::check(&config.world_dir, store.store_uuid(), store_tick).map_err(
            |error| {
                let error = CoreError::Storage(format!(
                    "world {}: {error}; refusing to open",
                    config.world_dir.display()
                ));
                report_native_repair_failure(
                    repairs,
                    commit_rollbacks,
                    "checkpoint_marker_check",
                    &error,
                );
                error
            },
        )?;
        let base_registry = Arc::clone(&registry);
        let (mut tick_state, mut root_manifest, salt_minted) = recover_tick_state(
            &config,
            &base_registry,
            &store,
            fresh,
            plugin_runtime,
            build_queries,
        )
        .map_err(|error| {
            report_native_repair_failure(repairs, commit_rollbacks, "wal_replay", &error);
            error
        })?;
        let recovered_tick = tick_state.tick;
        if repairs > 0 {
            if commit_rollbacks > 0 {
                tracing::error!(
                    repairs,
                    commit_rollbacks,
                    checkpoint_tick = root_manifest.tick,
                    recovered_tick,
                    recovery_verified = true,
                    "redb rolled back a native store commit; checkpoint marker and WAL replay completed"
                );
            } else {
                tracing::warn!(
                    repairs,
                    commit_rollbacks,
                    checkpoint_tick = root_manifest.tick,
                    recovered_tick,
                    recovery_verified = true,
                    "redb repaired the native store; checkpoint marker and WAL replay verified recovery; no commit-checksum rollback was reported"
                );
            }
        }
        if config.start_frozen {
            tick_state.tick_control.set_frozen(true);
            tracing::info!(
                tick = tick_state.tick,
                "recovery simulation frozen before first tick"
            );
        }
        // Selection, registry content and immutable generators were installed
        // together by recovery, before spawn discovery or replay chunk reads.
        let registry = Arc::clone(&tick_state.registry);
        let live_registry = Arc::new(std::sync::RwLock::new(Arc::clone(&registry)));
        tick_state.published_registry = Some(Arc::clone(&live_registry));
        let command_feedback = Arc::new(std::sync::atomic::AtomicBool::new(true));
        tick_state.published_command_feedback = Some(Arc::clone(&command_feedback));
        crate::command_rules::publish_command_feedback(&tick_state);
        let world_spawn = tick_state.world.world_spawn();
        let terrain_epoch = crate::terrain::epoch_for_open(&tick_state)?;
        // Fresh epoch (minted when the stored record had none): stage it in
        // the in-memory globals image now, on the opening thread before any
        // tick/journal owner exists. The initial checkpoint below carries it
        // through the normal atomic transaction; reopened worlds already have
        // it in their record.
        crate::terrain::stage_epoch(&mut tick_state.native_globals, &terrain_epoch)?;
        let lod = crate::lod::LodSource::new(
            tick_state.world.chunk_source(),
            &tick_state.registry.materials,
        );
        let terrain_sources = |state: &crate::tick::TickState| {
            Arc::new(crate::terrain::TerrainSource::new(
                state.world.chunk_source(),
                terrain_epoch.clone(),
            ))
        };
        let terrain = [
            terrain_sources(&tick_state),
            terrain_sources(
                tick_state
                    .other_dimensions
                    .get(&crate::dimensions::Dimension::Nether)
                    .expect("nether dimension state"),
            ),
            terrain_sources(
                tick_state
                    .other_dimensions
                    .get(&crate::dimensions::Dimension::End)
                    .expect("end dimension state"),
            ),
        ];
        let world_dir = config.world_dir.clone();
        // The WAL is bound to this store, to the branch its checkpoint marker
        // records and to the block palette recovery replayed it under (Books
        // R4-P3, R5-G5): derived once, from the same marker and base registry
        // `recover_with_reader` used, so the tail this process writes is exactly
        // the tail it would accept back.
        let wal_identity = crate::journal::WalIdentity::of_world(
            &config.world_dir,
            store.store_uuid(),
            &base_registry.blocks,
        )?;
        // Fresh worlds pin worldgen inputs in their first checkpoint. Existing
        // worlds adopt diagnostic metadata on the next positive-tick checkpoint.
        if fresh || (salt_minted && tick_state.tick > 0) {
            let (work_tx, work_rx) = journal_work_channel();
            let (done, _) = std::sync::mpsc::channel();
            let tick = if fresh { 0 } else { tick_state.tick };
            if !start_checkpoint(&mut tick_state, &work_tx, &done, tick) {
                return Err(CoreError::Storage(
                    "initial native checkpoint capture failed".into(),
                ));
            }
            let JournalWork::Checkpoint(job) = work_rx.recv().expect("initial capture") else {
                unreachable!()
            };
            let mut writer = if fresh {
                JournalWriter::open(&world_dir, config.journal_fsync_every_batches, wal_identity)?
            } else {
                JournalWriter::open_recovered(
                    &world_dir,
                    config.journal_fsync_every_batches,
                    root_manifest.tick,
                    tick_state.tick,
                    wal_identity,
                )?
            };
            write_checkpoint(
                &world_dir,
                &job,
                &tick_state.plugins,
                &mut writer,
                &mut root_manifest,
            )?;
        }
        if resumed || fresh {
            std::fs::remove_file(&first_start)
                .and_then(|()| mc_world::atomic_file::sync_parent_dir(&first_start))
                .map_err(|e| CoreError::Storage(e.to_string()))?;
        }
        crate::plugin::start_events(&mut tick_state)?;
        if !plugin_packages.is_empty() {
            tracing::info!(target: "plugin.runtime_ready", loaded_packages = plugin_packages.len(), packages = ?plugin_packages, "native production component host loaded");
        }

        // Channels.
        let (input_tx, input_rx) = mpsc_channel::<PlayerInput>(config.input_queue_cap.max(4));
        let (spawn_tx, spawn_rx) = mpsc_channel::<SpawnRequest>(16);
        let (ticket_tx, ticket_rx) = mpsc_channel::<RemoteTicket>(16);
        let (moderation_selector_tx, moderation_selector_rx) = mpsc_channel(32);
        let (tick_tx, _) = broadcast::channel::<TickOutput>(config.broadcast_cap.max(1));
        let (timing_tx, _) = broadcast::channel::<(u64, TickTimes)>(16384);
        // Bound the one presented-to-edge queue in bytes; the tick charges each
        // batch and the edge releases it (see `core/outbox.rs`).
        let outbox_budget = Arc::new(OutboxBudget::new(config.outbox_queue_bytes));
        let (outbox_tx, outbox_rx) = std::sync::mpsc::channel();
        let (work_tx, work_rx) = journal_work_channel();
        let (shutdown_tx, shutdown_rx) = std::sync::mpsc::channel::<()>();
        let (checkpoint_tx, checkpoint_rx) = std::sync::mpsc::channel();
        let (backup_tx, backup_rx) = std::sync::mpsc::channel();

        // Journal thread owns appends, fsyncs, checkpoints.
        let journal_world_dir = world_dir.clone();
        let journal_writer = JournalWriter::open_recovered(
            &world_dir,
            config.journal_fsync_every_batches,
            root_manifest.tick,
            tick_state.tick,
            wal_identity,
        )?;
        let checkpoint_every = config.checkpoint_every_ticks.max(1);
        let journal_budget = Arc::new(JournalBudget::new(JOURNAL_QUEUE_BYTES));
        let journal_loop_budget = Arc::clone(&journal_budget);
        // Test-only owner watch: each owner thread holds one guard for its life.
        #[cfg(test)]
        let owner_watch = Arc::new(OwnerWatch::new());
        #[cfg(test)]
        let journal_alive = Arc::clone(&owner_watch);
        // Seed the serialization mirror before the tick thread starts. Thereafter
        // only successfully appended post-images mutate it, in the work FIFO.
        let journal_plugins = tick_state.plugins.clone();
        let journal_store = Arc::clone(&store);
        let journal_handle = std::thread::Builder::new()
            .name("mc-core-journal".to_owned())
            .spawn(move || {
                #[cfg(test)]
                let _alive = OwnerAliveGuard::new(journal_alive);
                journal_loop(
                    &journal_world_dir,
                    journal_store,
                    work_rx,
                    journal_writer,
                    &journal_loop_budget,
                    root_manifest,
                    journal_plugins,
                );
            })
            .map_err(|err| CoreError::Storage(err.to_string()))?;

        // Owners are alive from here on. This guard is declared after
        // `world_lease` above, so on any later startup error it drops first and
        // stops and joins them while the lease is still held: the world never
        // becomes leasable while a journal/tick owner is still writing it.
        let mut owners = stop::StartupOwners::new(shutdown_tx, work_tx, journal_handle);

        // Only known unlocked sessions pass the edge fence; a connection not
        // processed by the tick yet must never inherit administrative access.
        let unlocked_sessions = Arc::new(session_mirror::SessionMirror::new());
        let halt_reason = Arc::new(std::sync::OnceLock::new());
        let input_log = if config.input_log {
            // Plugin commands and async plugin results enter `run_tick` from
            // wasm threads and are not logged: say so in the header.
            let uncovered = tick_state
                .plugin_runtime
                .iter()
                .map(|_| "plugin_runtime".to_owned())
                .collect();
            Some(crate::input_log::InputLog::open(
                &world_dir,
                tick_state.tick,
                uncovered,
            )?)
        } else {
            None
        };
        let knockback_publication = Arc::new(parking_lot::RwLock::new(Arc::default()));
        #[cfg(test)]
        let (pause_state_tx, pause_state_rx) = tokio::sync::watch::channel(None);
        #[cfg(unix)]
        let tick_health = tick_health::TickHealth::open()
            .map_err(|error| CoreError::Storage(error.to_string()))?;
        let channels = TickChannels {
            checkpoint_every: checkpoint_every.max(1),
            pause_when_empty_seconds: config.pause_when_empty_seconds,
            input_rx,
            spawn_rx,
            ticket_rx,
            moderation_selector_rx,
            tick_broadcast: tick_tx.clone(),
            knockback_publication: Arc::clone(&knockback_publication),
            timing_broadcast: timing_tx.clone(),
            #[cfg(test)]
            pause_state: pause_state_tx,
            outbox: OutboxSender::new(outbox_tx, Arc::clone(&outbox_budget)),
            outbox_stall: StallWatch::new(std::time::Duration::from_millis(
                config.outbox_stall_ms.max(1),
            )),
            work_tx: owners.take_work(),
            journal_budget,
            unlocked_sessions: Arc::clone(&unlocked_sessions),
            halt_reason: Arc::clone(&halt_reason),
            shutdown_rx,
            checkpoint_rx,
            backup_rx,
            input_log,
            #[cfg(unix)]
            tick_health,
            terrain: [
                Arc::clone(&terrain[0]),
                Arc::clone(&terrain[1]),
                Arc::clone(&terrain[2]),
            ],
        };
        #[cfg(test)]
        let tick_alive = Arc::clone(&owner_watch);
        let tick_handle = std::thread::Builder::new()
            .name("mc-core-tick".to_owned())
            .spawn(move || {
                #[cfg(test)]
                let _alive = OwnerAliveGuard::new(tick_alive);
                tick_loop(tick_state, channels);
            })
            .map_err(|err| CoreError::Storage(err.to_string()))?;
        owners.set_tick(tick_handle);
        build_gate.set_tick_owner(owners.tick_thread(), input_tx.clone());

        // Snapshot the worker count once.
        let worker_count = crate::tick::worker_threads();
        let stop::StartedOwners {
            shutdown,
            tick,
            journal,
        } = owners.started();
        Ok(Self {
            inner: Arc::new(CoreInner {
                #[cfg(test)]
                recovered_tick,
                input_tx,
                spawn_tx,
                ticket_tx,
                moderation_selector_tx,
                checkpoint_tx,
                backup_tx,
                #[cfg(test)]
                backup_admission_pause: std::sync::Mutex::new(None),
                input_dropped: AtomicU64::new(0),
                input_drop_warn: DropWarn::new(),
                tick_tx: tick_tx.downgrade(),
                broadcast_cap: config.broadcast_cap.max(1),
                knockback_publication,
                timing_tx: timing_tx.downgrade(),
                #[cfg(test)]
                pause_state: pause_state_rx,
                outbox: ReliableOutbox::new(outbox_rx, outbox_budget),
                shutdown_tx: std::sync::Mutex::new(Some(shutdown)),
                tick_handle: std::sync::Mutex::new(Some(tick)),
                journal_handle: std::sync::Mutex::new(Some(journal)),
                world_lease: std::sync::Mutex::new(Some(world_lease)),
                #[cfg(test)]
                owners: owner_watch,
                worker_count,
                world_spawn,
                registry,
                live_registry,
                command_feedback,
                plugin_commands,
                plugin_packages,
                plugin_stats,
                build_gate,
                require_plugin_login: config.require_plugin_login,
                config,
                wal_identity,
                unlocked_sessions,
                halt_reason,
                lod,
                terrain,
                terrain_epoch,
            }),
        })
    }

    /// Immutable game data the core runs on: the edge announces recipe-book
    /// entries by index into `registry().recipes`, the ids `PlaceRecipe`
    /// carries back.
    #[must_use]
    pub fn registry(&self) -> &Arc<CoreRegistry> {
        &self.inner.registry
    }

    /// The exact immutable Overworld generator admitted by startup/recovery.
    /// Offline tools retain only this generator, not native-store custody.
    pub fn overworld_generator(&self) -> Result<Arc<dyn ChunkGenerator>, CoreError> {
        self.inner.terrain[0].generator()
    }

    /// The registry the tick runs on now. Unlike [`Self::registry`], which is
    /// the registry the world opened with, this follows datapack reloads, so a
    /// player joining after one gets the recipes the world actually has.
    #[must_use]
    pub fn current_registry(&self) -> Arc<CoreRegistry> {
        Arc::clone(
            &self
                .inner
                .live_registry
                .read()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        )
    }

    /// Whether player command success replies are shown (`send_command_feedback`).
    #[must_use]
    pub fn command_feedback_enabled(&self) -> bool {
        self.inner
            .command_feedback
            .load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Manifest-owned command roots and required permission (0 player, 2 operator).
    #[must_use]
    pub fn plugin_commands(&self) -> &[(String, u8)] {
        &self.inner.plugin_commands
    }

    #[must_use]
    pub fn plugin_packages(&self) -> &[mc_script::PluginPackage] {
        &self.inner.plugin_packages
    }

    #[must_use]
    pub fn plugin_client_bundles(&self) -> &[mc_script::ClientBundle] {
        &self.inner.registry.plugin_client_bundles
    }

    #[must_use]
    pub fn plugin_host_operations(&self) -> u64 {
        self.inner.plugin_stats.operations.load(Ordering::Relaxed)
    }

    #[must_use]
    pub fn plugin_command_results(&self) -> u64 {
        self.inner
            .plugin_stats
            .command_results
            .load(Ordering::Relaxed)
    }

    /// Ask the production before-build chain off-tick, under one bounded
    /// deadline. Hook-free deployments return the original input directly.
    pub async fn admit_build(
        &self,
        input: PlayerInput,
    ) -> Result<PlayerInput, crate::build_precommit::BuildRefusal> {
        self.inner.build_gate.admit(input).await
    }

    /// Queue only a reliable client correction, never the refused mutation.
    pub fn resync_build(&self, refusal: crate::build_precommit::BuildRefusal) -> bool {
        self.submit(PlayerInput::BuildResync {
            request: refusal.correction,
        })
    }

    /// Admit the initial view, locale, chat setting and Join together, reserving one FIFO Leave slot
    /// for every exit, including task cancellation before Play registration.
    pub fn join_session(
        &self,
        connection: ConnectionId,
        uuid: uuid::Uuid,
        name: String,
        permission_level: u8,
        settings: crate::boundary::ClientSettings,
    ) -> Result<PlayerSession, CoreError> {
        PlayerSession::admit(
            &self.inner.input_tx,
            connection,
            uuid,
            name,
            permission_level,
            settings,
        )
    }

    /// Submit one decoded player input. Bounded and push-woken: returns
    /// `false` (and counts and rate-limitedly warns about the drop) when the
    /// queue is full. Never blocks. Safe to call from Tokio I/O threads.
    pub fn submit(&self, input: PlayerInput) -> bool {
        match self.inner.input_tx.try_send(input) {
            Ok(()) => true,
            Err(_) => {
                let dropped = self.inner.input_dropped.fetch_add(1, Ordering::Relaxed) + 1;
                if self.inner.input_drop_warn.claim() {
                    tracing::warn!(
                        dropped,
                        capacity = self.inner.input_tx.max_capacity(),
                        "input queue full: the refused input is lost and the server corrects the client"
                    );
                }
                false
            }
        }
    }
    /// Reserve a batch before changing edge-owned operator state.
    /// Waiting is push-woken and cancellation leaves the state unchanged.
    pub async fn reserve_inputs(
        &self,
        count: usize,
    ) -> Result<
        tokio::sync::mpsc::PermitIterator<'_, PlayerInput>,
        tokio::sync::mpsc::error::SendError<()>,
    > {
        self.inner.input_tx.reserve_many(count).await
    }

    /// Outputs a subscriber can hold before it sees `Lagged`: the tick
    /// broadcast's capacity, and the largest history an edge reader may keep
    /// to bridge a coalesced publish.
    pub fn broadcast_capacity(&self) -> usize {
        self.inner.broadcast_cap
    }

    /// Subscribe to tick outputs. Bounded broadcast; laggards see `Lagged`
    /// and skip to the latest snapshot (world state is skippable). After the
    /// tick thread exits the receiver is already `Closed`.
    pub fn subscribe(&self) -> broadcast::Receiver<TickOutput> {
        match self.inner.tick_tx.upgrade() {
            Some(tx) => tx.subscribe(),
            None => broadcast::channel(1).1,
        }
    }

    #[cfg(test)]
    pub(crate) fn subscribe_pause(&self) -> tokio::sync::watch::Receiver<Option<u64>> {
        self.inner.pause_state.clone()
    }

    /// Full active tick timings, published after checkpoint capture and
    /// before pacing, independently of world fanout. Bounded, nonblocking;
    /// `Lagged` means lost samples and invalidates affected measurement windows.
    /// Each timing remains paired with its original tick and wall start.
    pub fn subscribe_tick_times(&self) -> broadcast::Receiver<(u64, TickTimes)> {
        match self.inner.timing_tx.upgrade() {
            Some(tx) => tx.subscribe(),
            None => broadcast::channel(1).1,
        }
    }

    /// Number of dropped submit inputs since open.
    #[must_use]
    pub fn dropped_inputs(&self) -> u64 {
        self.inner.input_dropped.load(Ordering::Relaxed)
    }

    /// Fixed worker pool size derived once from the machine.
    #[must_use]
    pub fn worker_count(&self) -> usize {
        self.inner.worker_count
    }

    /// World spawn block position (feet), fixed at open.
    #[must_use]
    pub fn world_spawn(&self) -> [i32; 3] {
        self.inner.world_spawn
    }

    /// One overworld far-terrain LOD tile (see [`crate::lod`]). Blocking store
    /// reads and router sampling on the caller's thread, never the tick.
    pub fn lod_tile(
        &self,
        tile_x: i32,
        tile_z: i32,
        level: u8,
        stored_only: bool,
    ) -> Result<Vec<crate::lod::LodSample>, CoreError> {
        self.inner.lod.tile(tile_x, tile_z, level, stored_only)
    }

    /// Return a stored overworld tile only when every sampled chunk exists.
    /// Stop at the first missing chunk without generating it.
    pub fn lod_stored_tile(
        &self,
        tile_x: i32,
        tile_z: i32,
        level: u8,
    ) -> Result<Option<Vec<crate::lod::LodSample>>, CoreError> {
        self.inner.lod.stored_tile(tile_x, tile_z, level)
    }

    /// Stable opaque world identity for DH LevelInit: random per world,
    /// persisted through the native owner path, preserved across restarts,
    /// rotated on world reset. Never seed-derived. Cheap clone; samples no
    /// chunks.
    #[must_use]
    pub fn terrain_identity(&self) -> &str {
        &self.inner.terrain_epoch
    }

    /// Cheap per-dimension publication fence for edge cache invalidation
    /// (atomic load, no locks). Advanced by the tick owner only when a
    /// publication carries terrain changes (block writes, admissions,
    /// evictions); idle ticks leave it untouched. `u64::MAX` means busy
    /// (a terrain-changing publication is swapping its coherent bundle
    /// right now) or unknown dimension — never a real fence. The sampler
    /// rejects a busy or changed fence before/after sampling and retries.
    pub fn terrain_revision(&self, dimension: u32) -> u64 {
        self.inner
            .terrain
            .get(dimension as usize)
            .map_or(u64::MAX, |source| source.revision())
    }

    /// One immutable 6x6 real-chunk terrain section centered on the requested
    /// DH detail-6 leaf (see [`crate::terrain`]). Live committed resident
    /// chunks outrank the native store; missing chunks resolve through the
    /// normal load-or-generate path with light baked on the caller thread;
    /// corrupt stored coverage fails closed. Exactly 36 chunks, bounded and
    /// fixed. Blocking off-tick only: never call on the tick thread or a
    /// network thread — the presentation layer runs this on its shared
    /// bounded LOD worker lane.
    pub fn terrain_section(
        &self,
        dimension: u32,
        section_x: i32,
        section_z: i32,
    ) -> Result<crate::terrain::TerrainSection, CoreError> {
        self.inner.terrain.get(dimension as usize).map_or_else(
            || {
                Err(CoreError::Storage(format!(
                    "terrain section: unknown dimension {dimension}"
                )))
            },
            |source| source.section(dimension, section_x, section_z),
        )
    }

    /// Cumulative explosion-knockback count in the latest native publication.
    /// Queue registration reads this under its registry lock to fence out
    /// impulses published before that connection could receive world packets.
    pub fn published_knockback_count(&self, connection: ConnectionId) -> u64 {
        self.inner
            .knockback_publication
            .read()
            .get(&connection)
            .map_or(0, |&(count, _)| count)
    }

    /// The terrain publication's resident snapshot, for regression probes.
    #[cfg(test)]
    pub(crate) fn latest_snapshot(
        &self,
        dimension: crate::dimensions::Dimension,
    ) -> Option<Arc<crate::boundary::WorldSnapshot>> {
        self.inner.terrain[dimension as usize].snapshot()
    }

    /// The overworld generator's far-terrain program, zlib-compressed, built
    /// once on first use (see [`crate::lod::LodSource::program`]). It reveals
    /// the seed's terrain noise: callers send it only on operator opt-in.
    pub fn lod_program(&self) -> Option<std::sync::Arc<Vec<u8>>> {
        self.inner.lod.program()
    }

    /// Edge-side effects fail closed until the native tick has observed this
    /// exact session unlocked. Unknown and not-yet-joined connections are locked
    /// when authentication is required; configuration-off is unchanged.
    #[must_use]
    pub fn session_locked(&self, connection: ConnectionId) -> bool {
        self.inner.require_plugin_login && !self.inner.unlocked_sessions.contains(connection)
    }

    /// Add a remote ticket. Over-budget requests are refused explicitly.
    /// Budget: the ticket's chunk count must fit `budget_chunks`.
    pub fn add_ticket(&self, ticket: RemoteTicket) -> Result<(), CoreError> {
        let want = crate::world::chunks_in_radius(ticket.chunk, ticket.radius as i32);
        if want.len() > ticket.budget_chunks {
            return Err(CoreError::TicketOverBudget(format!(
                "{} wants {} chunks over budget {}",
                ticket.owner,
                want.len(),
                ticket.budget_chunks
            )));
        }
        self.inner
            .ticket_tx
            .try_send(ticket)
            .map_err(|_| CoreError::TickStopped)
    }

    /// Debug/test spawn: queue a mob spawn request drained by the tick thread.
    /// Returns `false` when the spawn queue is full. In-crate use only
    /// (`core-bench`, `*_tests.rs`).
    #[doc(hidden)]
    pub fn debug_spawn(&self, request: SpawnRequest) -> bool {
        self.inner.spawn_tx.try_send(request).is_ok()
    }

    /// Tokenize a moderation command with the native balanced selector lexer.
    pub fn moderation_command_words(command: &str) -> Result<Vec<&str>, String> {
        crate::commands::command_words(command).map_err(|error| error.message())
    }

    /// Resolve a player selector on the tick owner, using the command source's
    /// position and dimension. A closed or full queue fails closed.
    pub async fn resolve_moderation_selector(
        &self,
        source: ConnectionId,
        selector: String,
    ) -> Result<Vec<ModerationPlayer>, String> {
        let (reply, receiver) = tokio::sync::oneshot::channel();
        self.inner
            .moderation_selector_tx
            .try_send(moderation_selector::Request {
                source,
                selector,
                reply,
            })
            .map_err(|_| "Selector resolution unavailable".to_owned())?;
        receiver
            .await
            .map_err(|_| "Selector resolution unavailable".to_owned())?
    }

    /// The reason the tick owner halted with, once it has halted fail-closed;
    /// `None` while it runs, after a requested shutdown, or if it panicked.
    /// Set before the tick broadcast closes, so a subscriber that saw `Closed`
    /// reads it without taking any lock.
    #[must_use]
    pub fn halt_reason(&self) -> Option<String> {
        self.inner.halt_reason.get().cloned()
    }

    /// Try-drain reliably queued per-connection changes (never skipped).
    /// The tick hands off owned batches before broadcasting; per-connection
    /// order is preserved even when the edge misses world publications.
    pub fn try_drain_outbox(&self) -> Vec<(ConnectionId, Vec<PlayerChange>)> {
        self.inner.outbox.drain(u64::MAX)
    }

    /// Drain only batches represented in the published snapshot, preserving newer batches.
    pub fn try_drain_outbox_through(&self, tick: u64) -> Vec<(ConnectionId, Vec<PlayerChange>)> {
        self.inner.outbox.drain(tick)
    }

    /// Estimated bytes queued in the tick→edge reliable handoff right now.
    ///
    /// The configured hard cap (`outbox_queue_bytes`) bounds normal pushes. Two
    /// exceptions can exceed it briefly: a single batch larger than the whole
    /// cap is admitted alone into an empty queue, and a halt's terminal
    /// `Disconnect` batch is admitted past the cap so every live connection
    /// still learns why. A non-empty queue that consumes no batch for
    /// `outbox_stall_ms` halts the tick fail-closed instead of growing further.
    #[must_use]
    pub fn outbox_queued_bytes(&self) -> usize {
        self.inner.outbox.budget().queued_bytes()
    }

    /// Peak queued reliable bytes since this core opened.
    #[must_use]
    pub fn outbox_peak_bytes(&self) -> usize {
        self.inner.outbox.budget().peak_bytes()
    }

    /// Force a durable checkpoint through the tick capture and journal writer.
    /// Blocking; network callers must use a blocking task.
    pub fn checkpoint(&self) -> bool {
        let (tx, rx) = std::sync::mpsc::channel();
        self.inner.checkpoint_tx.send(tx).is_ok() && rx.recv().unwrap_or(false)
    }

    /// Hot backup of the running world into the existing empty directory `out`:
    /// a forced checkpoint, then a copy of that native database and the WAL
    /// appended since (see [`crate::hot_backup`]). Blocking; network callers
    /// must use a blocking task. The tick is not paused. The caller owns
    /// `out`'s manifest and cleanup after an error.
    pub fn backup(&self, out: &std::path::Path) -> Result<crate::hot_backup::HotBackup, CoreError> {
        if !self.checkpoint() {
            return Err(CoreError::Storage(
                "hot backup: checkpoint failed or the core stopped".into(),
            ));
        }
        let (reply, result) = std::sync::mpsc::channel();
        let job = BackupJob {
            out: out.to_path_buf(),
            reply,
        };
        #[cfg(test)]
        if let Some((entered, resume)) = self
            .inner
            .backup_admission_pause
            .lock()
            .expect("backup admission pause")
            .as_ref()
        {
            entered.send(()).expect("backup admission observer");
            resume.recv().expect("resume backup admission");
        }
        if self.inner.backup_tx.send(job).is_err() {
            return Err(CoreError::Storage("hot backup: the core stopped".into()));
        }
        let backup = result
            .recv()
            .unwrap_or_else(|_| Err(CoreError::Storage("hot backup: the core stopped".into())))?;
        // Books R5-G3: a copy is reported successful only after it restores.
        // Verify the copy on this caller's thread; the world keeps ticking.
        crate::hot_backup::verify_restorable(
            out,
            &self.inner.config,
            Arc::clone(&self.inner.registry),
            backup.wal_tick,
        )?;
        Ok(backup)
    }

    /// Whether graceful shutdown has been requested through this core handle.
    pub fn shutdown_requested(&self) -> bool {
        self.inner
            .shutdown_tx
            .lock()
            .expect("core shutdown state")
            .is_none()
    }

    /// Graceful shutdown: signals the tick thread, then joins tick and
    /// journal in order. Returns only after the final journal flush (and any
    /// final checkpoint) is durable. Idempotent; a plain drop runs the same
    /// order (see `CoreInner::stop_owners`).
    pub fn shutdown(&self) {
        self.inner.stop_owners();
    }
}

impl CoreInner {
    /// The one safe stop order, shared by [`Core::shutdown`] and [`Drop`]:
    /// signal the owners, join the tick (its final checkpoint and the journal
    /// `Shutdown`), then join the journal (final WAL flush), and only then
    /// release the world lease. Releasing the lease before the join would let a
    /// second core open a world an owner thread may still write. Idempotent:
    /// both callers take the same `Option` handles.
    fn stop_owners(&self) {
        if let Ok(mut guard) = self.shutdown_tx.lock()
            && let Some(tx) = guard.take()
            && tx.send(()).is_err()
        {
            tracing::error!(
                cause = "tick shutdown channel closed",
                "core already stopped"
            );
        }
        // Join tick first (it sends the journal Shutdown after its final
        // checkpoint flush), then the journal (final flush on exit).
        if let Ok(mut guard) = self.tick_handle.lock()
            && let Some(handle) = guard.take()
        {
            handle.thread().unpark();
            stop::join(handle);
        }
        if let Ok(mut guard) = self.journal_handle.lock()
            && let Some(handle) = guard.take()
        {
            stop::join(handle);
        }
        if let Ok(mut lease) = self.world_lease.lock() {
            lease.take();
        }
    }
}

impl Drop for CoreInner {
    /// A plain `drop(core)` must not detach a running tick/journal owner or
    /// release the world lease while it may still write the world
    /// (CORE-DROP-RELEASES-LEASE-BEFORE-OWNERS-JOIN).
    fn drop(&mut self) {
        self.stop_owners();
    }
}

/// Insert one remote chunk ticket on the tick thread.
pub(crate) fn apply_ticket(state: &mut TickState, owner: String, x: i32, z: i32, radius: u32) {
    state
        .tickets
        .insert(owner, (crate::boundary::ChunkPos { x, z }, radius as i32));
}

/// Connections of `inputs` that any dimension's auth gate holds locked.
fn locked_connections(state: &TickState, inputs: &[PlayerInput]) -> Vec<ConnectionId> {
    let mut locked = Vec::new();
    for input in inputs {
        let connection = input.connection();
        if !locked.contains(&connection)
            && std::iter::once(state)
                .chain(state.other_dimensions.values().map(|world| &**world))
                .any(|world| world.session_locked(connection))
        {
            locked.push(connection);
        }
    }
    locked
}

/// Apply one debug spawn request on the tick thread.
pub(crate) fn apply_spawn_request(state: &mut TickState, request: &SpawnRequest) {
    let air = state.registry.states.air;
    // Centred on the world spawn, which the spawn finder put on dry land:
    // a fixed origin can sit in ocean under vanilla worldgen.
    let [spawn_x, _, spawn_z] = state.world.world_spawn();
    let (origin_x, origin_z) = (f64::from(spawn_x), f64::from(spawn_z));
    let side = (request.total.max(request.count) as f64).sqrt().ceil() as i64;
    for i in 0..request.count {
        let (dx, dz) = if request.spread {
            // One grid over the FULL count: batches carry their global
            // offset so 50 batches tile ~632x632 blocks, not one patch.
            let global = request.start as i64 + i as i64;
            let ix = global % side - side / 2;
            let iz = global / side - side / 2;
            (ix as f64 * 2.0, iz as f64 * 2.0)
        } else {
            let ix = i as f64 % 32.0;
            let iz = (i as f64 / 32.0) % 32.0;
            (ix - 16.0, iz - 16.0)
        };
        let (x, z) = (origin_x + 0.5 + dx, origin_z + 0.5 + dz);
        let y = surface_height(&state.world, air, x, z);
        state.spawn_mob(request.type_id, [x, y, z], 20.0);
    }
}

/// Highest free surface at `(x, z)` for debug spawns. Anchored scan:
/// probe down from a plausible surface estimate instead of the sky.
fn surface_height(world: &ChunkWorld, air: u32, x: f64, z: f64) -> f64 {
    let bx = x.floor() as i32;
    let bz = z.floor() as i32;
    // Find any solid anchor near the typical surface band first.
    let mut y = 100;
    while y > -64 {
        match world.block_at(bx, y, bz) {
            Some(s) if s == air => y -= 1,
            Some(_) => break,
            None => return 80.0,
        }
        if y < 40 {
            break;
        }
    }
    (y + 1).max(-63) as f64
}

#[cfg(test)]
#[path = "native_checkpoint_crash_tests.rs"]
mod native_checkpoint_crash_tests;

#[cfg(test)]
#[path = "core_checkpoint_custody_tests.rs"]
mod checkpoint_custody_tests;

#[cfg(test)]
#[path = "store_marker_tests.rs"]
mod store_marker_tests;

#[cfg(test)]
#[path = "native_component_26_3_tests.rs"]
mod native_component_26_3_tests;

#[cfg(all(test, target_os = "linux"))]
#[path = "persistence_crash_tests.rs"]
mod persistence_crash_tests;

#[cfg(all(test, target_os = "linux"))]
#[path = "native_population_tests.rs"]
mod native_population_tests;

#[cfg(all(test, target_os = "linux"))]
#[path = "native_checkpoint_noop_tests.rs"]
mod native_checkpoint_noop_tests;

/// Runtime storage paths: native database and tick WAL only.
pub fn checkpoint_paths(world_dir: &std::path::Path) -> HashMap<String, PathBuf> {
    let mut paths = HashMap::new();
    paths.insert("native_db".to_owned(), world_dir.join("native/state.redb"));
    paths.insert("journal_dir".to_owned(), world_dir.join("journal"));
    paths
}

/// Checkpoint block-entity base: block pos -> contents image.
pub(crate) type CheckpointBlockEntities =
    std::collections::BTreeMap<(i32, i32, i32), crate::journal::ReplayBlockEntity>;

/// One player's checkpoint record: the full [`ReplayPlayer`] state (same
/// fields as the journal post-image: inventory, vitals, xp, mode).
pub struct CheckpointPlayerData {
    pub uuid: String,
    pub record: crate::journal::ReplayPlayer,
}

/// Read-side handle for tests: open state without spawning threads.
pub struct CorePaths {
    /// World directory.
    pub world_dir: PathBuf,
}

impl CorePaths {
    /// Journal directory.
    #[must_use]
    pub fn journal_dir(&self) -> PathBuf {
        self.world_dir.join("journal")
    }
}

#[cfg(test)]
#[path = "core/motion_tests.rs"]
mod motion_tests;

#[cfg(test)]
#[path = "entity_state_persistence_tests.rs"]
mod entity_state_persistence_tests;

#[cfg(test)]
#[path = "mounts_persistence_tests.rs"]
mod mounts_persistence_tests;

#[cfg(test)]
#[path = "core/quirk_parity_restart.rs"]
pub(crate) mod quirk_parity_restart;

#[cfg(test)]
#[path = "raids_recovery_tests.rs"]
mod raids_recovery_tests;

#[cfg(test)]
#[path = "mob_lanes_recovery_tests.rs"]
mod mob_lanes_recovery_tests;

#[cfg(test)]
#[path = "sculk_checkpoint_tests.rs"]
mod sculk_checkpoint_tests;

#[cfg(test)]
#[path = "core/ticket_checkpoint_tests.rs"]
mod ticket_checkpoint_tests;

#[cfg(test)]
#[path = "core/default_game_mode_persistence_tests.rs"]
mod default_game_mode_persistence_tests;
#[cfg(test)]
#[path = "core/difficulty_persistence_tests.rs"]
mod difficulty_persistence_tests;
#[cfg(test)]
#[path = "core/settlement_removal_persistence_tests.rs"]
mod settlement_removal_persistence_tests;

#[cfg(test)]
#[path = "core/persistence_capture_tests.rs"]
mod persistence_capture_tests;

#[cfg(test)]
#[path = "core_outbox_tests.rs"]
mod core_outbox_tests;

#[cfg(test)]
#[path = "core_session_lock_tests.rs"]
mod core_session_lock_tests;

#[cfg(test)]
#[path = "core/core_drop_join_tests.rs"]
mod core_drop_join_tests;

#[cfg(test)]
#[path = "core_journal_backpressure_tests.rs"]
mod journal_backpressure_tests;

#[cfg(test)]
#[path = "core/village_generation_tests.rs"]
mod village_generation_tests;

#[cfg(test)]
#[path = "core/startup_freeze_tests.rs"]
mod startup_freeze_tests;

#[cfg(test)]
#[path = "core/session_mirror_tests.rs"]
mod session_mirror_tests;
