//! Native persistent after-images over an immutable compact-profile baseline.
//! Owns durable bytes, never a second resident authority. Runtime checkpoint work
//! executes off-thread through the native checkpoint transaction.

mod block_log;
mod checkpoint;
mod checkpoint_validation;
mod codec;
mod dictionary;
pub mod fluid_queue;
mod maintenance;
mod opening;
mod pack;
mod state;
mod structure_starts;
mod ticks;
pub use checkpoint::{
    NativeCheckpoint, NativeCheckpointImage, NativeCheckpointIo, NativeCheckpointReader,
    NativeDomainRecord, NativeGenerationContract, NativePlayerSnapshot,
};
pub use maintenance::{NativePruneReport, NativePruneRequest};
#[cfg(test)]
mod backup_tests;
#[cfg(test)]
mod checkpoint_tests;
#[cfg(test)]
mod pack_tests;
#[cfg(test)]
mod section_dirty_tests;
use mc_data::items::ItemRegistry;
use mc_data::loot::chest_26_1_2::ChestLootCatalog;
pub use state::NativeEntitySnapshot;
#[cfg(test)]
mod state_tests;
#[cfg(test)]
mod tests;

use std::fs::OpenOptions;
use std::path::Path;

use redb::{
    Database, Durability, ReadableDatabase, ReadableTable, ReadableTableMetadata, TableDefinition,
};
use thiserror::Error;

use crate::anvil::chunk_nbt::chunk_from_nbt_with_items_at_position_at_tick;
use crate::{BlockRegistry, Chunk, ChunkPos, ScheduledFluidTick};

const HEADER: TableDefinition<&str, &[u8]> = TableDefinition::new("world");
const IMPORTED: TableDefinition<&[u8], &[u8]> = TableDefinition::new("imported_chunks");
const OVERLAYS: TableDefinition<&[u8], &[u8]> = TableDefinition::new("section_overlays");
const METADATA: TableDefinition<&[u8], &[u8]> = TableDefinition::new("chunk_metadata");
const APPLIED: TableDefinition<&[u8], u64> = TableDefinition::new("applied_lsn");
/// Baselines the Krasnokamen generator produced (pregeneration, LOD fill, lazy
/// checkpoint bases). Anvil imports are not listed. Rows from builds before this
/// table existed are unlisted too, so offline pruning never treats them as
/// regenerable. Created on first use in an existing world; absent means empty.
const GENERATED: TableDefinition<&[u8], ()> = TableDefinition::new("generated_baselines");
/// Independent of the unchanged vanilla-like WORLDGEN_REVISION.
pub const NATIVE_PROTOTYPE_SCHEMA: u32 = 4;
/// Store path relative to the world directory every native world uses.
pub const NATIVE_DATABASE: &str = "native/state.redb";
const DB_CACHE_BYTES: usize = 16 * 1024 * 1024;

#[derive(Debug, Error)]
pub enum NativeError {
    #[error("native database: {0}")]
    Database(redb::Error),
    #[error("native IO: {0}")]
    Io(#[from] std::io::Error),
    #[error("native NBT: {0}")]
    Nbt(#[from] mc_nbt::NbtError),
    #[error("native chunk codec: {0}")]
    Chunk(#[from] crate::anvil::ChunkNbtError),
    #[error("invalid native record: {0}")]
    Invalid(&'static str),
    #[error("native source: {0}")]
    Source(String),
    /// The stored global domains are not the set this build reads (a world written by
    /// another Krasnokamen storage format); callers turn this into operator guidance.
    #[error("native global: unknown or missing required domain")]
    GlobalDomains,
    /// The checkpoint marker disagrees with the store (Books R4-P1). Operator
    /// text: names the path, both ids or both ticks.
    #[error("{0}")]
    Marker(String),
    #[error("unsupported native schema {0}; explicit offline conversion required")]
    UnsupportedSchema(u32),
}

fn db<T, E: Into<redb::Error>>(result: Result<T, E>) -> Result<T, NativeError> {
    result.map_err(|error| NativeError::Database(error.into()))
}

fn missing_store_id() -> NativeError {
    NativeError::Invalid(
        "native store id missing; if this world is from RC5 or older, start its old binary, \
         run world export-anvil, then import the export into a fresh world with this build \
         (docs/MIGRATION.md#5-convert-the-stopped-world); otherwise restore a matching backup",
    )
}

fn chunk_covered(
    key: &[u8],
    applied: &impl ReadableTable<&'static [u8], u64>,
    metadata: &impl ReadableTable<&'static [u8], &'static [u8]>,
    overlays: &impl ReadableTable<&'static [u8], &'static [u8]>,
) -> Result<bool, NativeError> {
    if db(applied.get(key))?.is_some() || db(metadata.get(key))?.is_some() {
        return Ok(true);
    }
    Ok(db(overlays.range(key..))?
        .next()
        .transpose()
        .map_err(|error| NativeError::Database(error.into()))?
        .is_some_and(|(stored, _)| stored.value().starts_with(key)))
}

fn read_chunk_covered(tx: &redb::ReadTransaction, key: &[u8]) -> Result<bool, NativeError> {
    chunk_covered(
        key,
        &db(tx.open_table(APPLIED))?,
        &db(tx.open_table(METADATA))?,
        &db(tx.open_table(OVERLAYS))?,
    )
}

fn missing_baseline(dimension: u32, position: ChunkPos) -> NativeError {
    NativeError::Source(format!(
        "missing immutable baseline for covered chunk dimension {dimension} at {},{}; restore its native baseline",
        position.x, position.z
    ))
}

/// The first dependent snapshot takes custody of its original immutable base
/// in the same transaction. Coverage without that base is not proof of origin.
fn ensure_baseline(
    tx: &redb::WriteTransaction,
    dimension: u32,
    base: &Chunk,
    blocks: &BlockRegistry,
    items: &ItemRegistry,
    covered: impl FnOnce() -> Result<bool, NativeError>,
) -> Result<Option<usize>, NativeError> {
    let key = chunk_key(dimension, base.pos);
    let mut imported = db(tx.open_table(IMPORTED))?;
    if db(imported.get(key.as_slice()))?.is_some() {
        return Ok(None);
    }
    if covered()? {
        return Err(missing_baseline(dimension, base.pos));
    }
    let bytes = codec::baseline(base, blocks, items)?;
    db(imported.insert(key.as_slice(), bytes.as_slice()))?;
    db(db(tx.open_table(GENERATED))?.insert(key.as_slice(), ()))?;
    Ok(Some(bytes.len()))
}

fn read_only_database(
    path: &Path,
    cache_bytes: usize,
) -> Result<redb::ReadOnlyDatabase, NativeError> {
    database_builder(cache_bytes)
        .open_read_only(path)
        .map_err(|error| match error {
            redb::DatabaseError::RepairAborted => NativeError::Source(
                "world was not shut down cleanly; start and stop the server once to repair it, then retry"
                    .into(),
            ),
            error => NativeError::Database(error.into()),
        })
}

static REDB_REPAIRS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// redb repairs this process performed (`Database` open/create), one per
/// repaired open. A repair can include a rollback to an earlier commit that
/// this crate cannot tell apart (a damaged header slot is switched before the
/// callback runs), so the serving caller logs every repair as a possible
/// rollback (Books R4-P1). This crate has no logging dependency.
#[must_use]
pub fn redb_repairs() -> u64 {
    REDB_REPAIRS.load(std::sync::atomic::Ordering::Relaxed)
}

/// redb builder for every serving and offline path.
///
/// redb calls the repair callback several times per repair with the scan
/// progress (0.0 first, then 0.3 when the newest commit fails its checksum,
/// 0.6, 0.9); only the first call of a repair is counted (see
/// [`redb_repairs`]). It never aborts, because aborting would turn every
/// unclean stop into a refusal to serve.
pub(crate) fn database_builder(cache_bytes: usize) -> redb::Builder {
    let mut builder = redb::Builder::new();
    builder.set_cache_size(cache_bytes);
    builder.set_repair_callback(|session| {
        if session.progress() < 0.1 {
            REDB_REPAIRS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
    });
    builder
}

/// Begin a native write with its recovery policy owned here. Every durable
/// commit persists redb's allocator state through a two-phase quick-repair
/// commit, so a routine SIGKILL reopen does not rebuild or select another root.
/// Unpublished conversion batches keep their explicit non-durable policy.
pub(crate) fn begin_write(
    database: &Database,
    durability: Durability,
) -> Result<redb::WriteTransaction, NativeError> {
    let quick_repair = !matches!(durability, Durability::None);
    let mut transaction = db(database.begin_write())?;
    db(transaction.set_durability(durability))?;
    if quick_repair {
        transaction.set_quick_repair(true);
    }
    Ok(transaction)
}

/// A bounded off-thread snapshot, borrowed from the existing world owner.
/// `base` must come from this world's source resolver, not from the live view.
pub struct NativeChunkSnapshot<'a> {
    pub dimension: u32,
    pub base: &'a Chunk,
    pub effective: &'a Chunk,
    /// World checkpoints only: block sections (bit = index from the geometry's
    /// `min_y`) whose states may differ from the stored overlay. Other sections
    /// are neither examined nor rewritten, so the owner must include every
    /// section edited since the stored image. `None` examines every section;
    /// replay always does.
    pub dirty_sections: Option<u32>,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct NativeRecordCounts {
    pub imported_chunks: u64,
    pub overlay_sections: u64,
    pub metadata_chunks: u64,
    pub applied_chunks: u64,
    pub persistent_entities: u64,
    pub initialized_slots: u64,
    pub stable_states: u64,
}

pub struct NativeStore {
    database: Database,
    identity: [u8; 32],
    store_uuid: [u8; 16],
    file: std::sync::Arc<std::fs::File>,
}

pub struct NativeReadOnlyStore {
    database: redb::ReadOnlyDatabase,
}

#[derive(Debug, PartialEq, Eq)]
pub struct NativeBlockOrigin {
    pub origin: &'static str,
    pub native_state_id: Option<u32>,
    pub applied_lsn: u64,
}

fn block_origin(
    transaction: &redb::ReadTransaction,
    dimension: u32,
    position: crate::BlockPos,
) -> Result<NativeBlockOrigin, NativeError> {
    let chunk = ChunkPos {
        x: position.x.div_euclid(16),
        z: position.z.div_euclid(16),
    };
    let overlays = db(transaction.open_table(OVERLAYS))?;
    let applied = db(transaction.open_table(APPLIED))?;
    let key = section_key(dimension, chunk, position.y.div_euclid(16));
    let index = (position.y.rem_euclid(16) * 256
        + position.z.rem_euclid(16) * 16
        + position.x.rem_euclid(16)) as usize;
    let state = db(overlays.get(key.as_slice()))?
        .map(|record| codec::inspect_state(record.value(), index))
        .transpose()?
        .flatten();
    let (origin, native_state_id) = match state {
        None => ("base", None),
        Some((1, id)) => ("sparse_override", Some(id)),
        Some((2, id)) => ("dense_replacement", Some(id)),
        Some(_) => return Err(NativeError::Invalid("unknown section representation")),
    };
    let applied_lsn =
        db(applied.get(chunk_key(dimension, chunk).as_slice()))?.map_or(0, |lsn| lsn.value());
    Ok(NativeBlockOrigin {
        origin,
        native_state_id,
        applied_lsn,
    })
}

impl NativeReadOnlyStore {
    pub fn open_with_cache(
        path: &Path,
        identity: [u8; 32],
        cache_bytes: usize,
    ) -> Result<Self, NativeError> {
        if cache_bytes == 0 {
            return Err(NativeError::Invalid("database cache must be positive"));
        }
        let database = read_only_database(path, cache_bytes)?;
        validate_header(&db(database.begin_read())?, identity)?;
        Ok(Self { database })
    }

    /// Open read-only and return the identity the store's own header carries:
    /// the copy, not the caller, says which world it is. See
    /// [`NativeStore::open_learning_identity`] — this variant never writes, so it
    /// refuses a store redb would repair instead of repairing it.
    pub fn open_learning_identity(
        path: &Path,
        cache_bytes: usize,
    ) -> Result<(Self, [u8; 32]), NativeError> {
        let database = read_only_database(path, cache_bytes)?;
        let transaction = db(database.begin_read())?;
        let (identity, _) = validate_header_shape(&transaction)?;
        drop(transaction);
        Ok((Self { database }, identity))
    }

    /// The store's immutable id and committed checkpoint tick.
    pub fn marker_fields(&self) -> Result<([u8; 16], Option<u64>), NativeError> {
        let tx = db(self.database.begin_read())?;
        let header = db(tx.open_table(HEADER))?;
        let store_uuid = db(header.get("store_uuid"))?
            .ok_or_else(missing_store_id)?
            .value()
            .try_into()
            .map_err(|_| NativeError::Invalid("invalid native store id"))?;
        Ok((store_uuid, checkpoint::tick_from(&tx)?))
    }

    /// Refuse a store that disagrees with the world's checkpoint marker before
    /// a read-only tool reports it as truth (Books R4-P1). Same refusal rules as
    /// [`NativeStore::check_marker`], but it never writes: a store ahead of the
    /// marker (the commit-to-marker crash window) is accepted and the source
    /// world stays byte-identical.
    pub fn verify_marker(&self, world_dir: &Path) -> Result<(), NativeError> {
        let (store_uuid, tick) = self.marker_fields()?;
        crate::store_marker::verify(world_dir, store_uuid, tick)
            .map_err(|error| NativeError::Marker(error.to_string()))
    }

    pub fn block_origin(
        &self,
        dimension: u32,
        position: crate::BlockPos,
    ) -> Result<NativeBlockOrigin, NativeError> {
        block_origin(&db(self.database.begin_read())?, dimension, position)
    }

    pub fn compose(
        &self,
        dimension: u32,
        base: &Chunk,
        blocks: &BlockRegistry,
        items: &ItemRegistry,
        chest_loot: &ChestLootCatalog,
    ) -> Result<Chunk, NativeError> {
        compose(
            &db(self.database.begin_read())?,
            dimension,
            base,
            blocks,
            items,
            chest_loot,
        )
    }

    pub fn resolve_base(
        &self,
        dimension: u32,
        position: ChunkPos,
        blocks: &BlockRegistry,
        items: &ItemRegistry,
        chest_loot: &ChestLootCatalog,
        procedural: impl FnOnce() -> Result<Option<Chunk>, NativeError>,
    ) -> Result<Option<Chunk>, NativeError> {
        resolve_base(
            db(self.database.begin_read())?,
            dimension,
            position,
            blocks,
            items,
            chest_loot,
            procedural,
        )
    }

    pub fn record_counts(&self) -> Result<NativeRecordCounts, NativeError> {
        count_records(&db(self.database.begin_read())?)
    }
}

fn resolve_base(
    transaction: redb::ReadTransaction,
    dimension: u32,
    position: ChunkPos,
    blocks: &BlockRegistry,
    items: &ItemRegistry,
    chest_loot: &ChestLootCatalog,
    procedural: impl FnOnce() -> Result<Option<Chunk>, NativeError>,
) -> Result<Option<Chunk>, NativeError> {
    let geometry = checkpoint::read_geometry(&transaction, dimension)?;
    let imported = db(transaction.open_table(IMPORTED))?;
    let key = chunk_key(dimension, position);
    if let Some(record) = db(imported.get(key.as_slice()))? {
        let root = codec::decode(record.value())?;
        let mut chunk = chunk_from_nbt_with_items_at_position_at_tick(
            &root,
            position,
            blocks,
            Some(items),
            chest_loot,
            geometry,
            0,
        )?;
        ticks::restore(&root, &mut chunk, blocks)?;
        check_geometry(&chunk)?;
        return Ok(Some(chunk));
    }
    if read_chunk_covered(&transaction, &key)? {
        return Err(missing_baseline(dimension, position));
    }
    drop(imported);
    drop(transaction);
    let chunk = procedural()?;
    if let Some(chunk) = &chunk {
        check_geometry(chunk)?;
        if chunk.geometry() != geometry {
            return Err(NativeError::Invalid("procedural base geometry mismatch"));
        }
        if chunk.pos != position {
            return Err(NativeError::Invalid("procedural base position mismatch"));
        }
    }
    Ok(chunk)
}
/// The redb backend and backup reader share the same file handle: Windows
/// denies reads through a second handle while the database lease is held.
#[derive(Debug)]
struct NativeFile(std::sync::Arc<std::fs::File>);

impl NativeFile {
    fn acquire(file: std::fs::File) -> Result<Self, NativeError> {
        file.try_lock().map_err(|error| match error {
            std::fs::TryLockError::WouldBlock => {
                NativeError::Database(redb::DatabaseError::DatabaseAlreadyOpen.into())
            }
            std::fs::TryLockError::Error(error) => NativeError::Io(error),
        })?;
        Ok(Self(std::sync::Arc::new(file)))
    }
}

/// The lease ends with the store. A process forked while the store was open
/// shares this descriptor's lock until it execs (or forever, if it never
/// does); closing our descriptor alone would leave the lock held by that copy,
/// so a reopen right after the store closes would refuse. Unlocking releases
/// the lock of the shared open file description for every copy at once.
impl Drop for NativeFile {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

fn read_at(file: &std::fs::File, out: &mut [u8], offset: u64) -> std::io::Result<usize> {
    #[cfg(unix)]
    {
        std::os::unix::fs::FileExt::read_at(file, out, offset)
    }
    #[cfg(windows)]
    {
        std::os::windows::fs::FileExt::seek_read(file, out, offset)
    }
}

impl redb::StorageBackend for NativeFile {
    fn len(&self) -> std::io::Result<u64> {
        Ok(self.0.metadata()?.len())
    }

    fn read(&self, mut offset: u64, mut out: &mut [u8]) -> std::io::Result<()> {
        while !out.is_empty() {
            match read_at(&self.0, out, offset) {
                Ok(0) => return Err(std::io::ErrorKind::UnexpectedEof.into()),
                Ok(count) => {
                    offset += count as u64;
                    out = &mut out[count..];
                }
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }

    fn write(&self, mut offset: u64, mut bytes: &[u8]) -> std::io::Result<()> {
        while !bytes.is_empty() {
            #[cfg(unix)]
            let result = std::os::unix::fs::FileExt::write_at(&*self.0, bytes, offset);
            #[cfg(windows)]
            let result = std::os::windows::fs::FileExt::seek_write(&*self.0, bytes, offset);
            match result {
                Ok(0) => return Err(std::io::ErrorKind::WriteZero.into()),
                Ok(count) => {
                    offset += count as u64;
                    bytes = &bytes[count..];
                }
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }

    fn set_len(&self, len: u64) -> std::io::Result<()> {
        self.0.set_len(len)
    }

    fn sync_data(&self) -> std::io::Result<()> {
        self.0.sync_data()
    }
}

struct NativeSnapshotReader<'a> {
    file: &'a std::fs::File,
    offset: u64,
}

impl std::io::Read for NativeSnapshotReader<'_> {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        let count = read_at(self.file, out, self.offset)?;
        self.offset += count as u64;
        Ok(count)
    }
}

impl NativeStore {
    #[must_use]
    pub fn identity(&self) -> [u8; 32] {
        self.identity
    }

    /// Immutable random id of this store instance, written once at creation.
    /// The checkpoint marker repeats it so a marker and a store from different
    /// worlds cannot be paired (Books R4-P3).
    #[must_use]
    pub fn store_uuid(&self) -> [u8; 16] {
        self.store_uuid
    }

    /// The checkpoint-marker refusal for callers that open a store outside
    /// `Core::open` (Books R4-P1). A missing or corrupt marker next to a store
    /// with a checkpoint, a foreign store id, and a store behind the marker are
    /// refused; a store ahead of the marker is the commit-to-marker crash window
    /// and is **accepted without rewriting the marker**: only server start
    /// publishes a newer marker.
    pub fn verify_marker(&self, world_dir: &Path) -> Result<(), NativeError> {
        let tick = self.checkpoint_tick()?;
        crate::store_marker::verify(world_dir, self.store_uuid, tick)
            .map_err(|error| NativeError::Marker(error.to_string()))
    }

    /// Open a world's store for writing outside `Core::open` (world tools,
    /// maintenance, offline censuses) and run [`verify_marker`] before the
    /// caller's first write or reported read. One entry so no tool path can
    /// skip the pair check; none of them rewrites the marker. A restore or
    /// conversion staging directory is refused before its store is opened.
    pub fn open_checked(world_dir: &Path, identity: [u8; 32]) -> Result<Self, NativeError> {
        crate::store_marker::refuse_unpublished(world_dir)
            .map_err(|error| NativeError::Marker(error.to_string()))?;
        let store = Self::open(&world_dir.join(NATIVE_DATABASE), identity)?;
        store.verify_marker(world_dir)?;
        Ok(store)
    }

    /// Marker check for a store whose identity cannot be compared yet (the
    /// worldgen-revision upgrade rewrites it). Repairs the store first if redb
    /// requires it, exactly as the first serve would, then refuses a store that
    /// disagrees with its marker, without touching the marker file. A staging
    /// directory is refused before the store is opened or repaired.
    pub fn check_marker_file(world_dir: &Path, path: &Path) -> Result<(), NativeError> {
        crate::store_marker::refuse_unpublished(world_dir)
            .map_err(|error| NativeError::Marker(error.to_string()))?;
        let (store_uuid, tick) = Self::read_marker_fields(path)?;
        crate::store_marker::verify(world_dir, store_uuid, tick)
            .map_err(|error| NativeError::Marker(error.to_string()))
    }

    /// Read durable database bytes through its lease-holding handle.
    /// The caller must serialize the entire read with all database writes and
    /// use it only after an Immediate commit, with no write transaction open.
    /// Read transactions may continue; each snapshot reader has its own cursor.
    pub fn snapshot_reader(&self) -> impl std::io::Read + '_ {
        NativeSnapshotReader {
            file: &self.file,
            offset: 0,
        }
    }

    /// Creates only a new database; the owning prepare operation publishes the
    /// checked identity and state-store manifest after durable creation.
    pub fn create(path: &Path, identity: [u8; 32]) -> Result<Self, NativeError> {
        Self::create_with_cache(path, identity, DB_CACHE_BYTES)
    }

    pub fn create_with_cache(
        path: &Path,
        identity: [u8; 32],
        cache_bytes: usize,
    ) -> Result<Self, NativeError> {
        if cache_bytes == 0 {
            return Err(NativeError::Invalid("database cache must be positive"));
        }
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(path)?;
        let backend = NativeFile::acquire(file)?;
        let file = std::sync::Arc::clone(&backend.0);
        // A new file has no allocator state yet, so redb initializes it through
        // its repair path; that is not a repair of a world.
        let mut builder = database_builder(cache_bytes);
        builder.set_repair_callback(|_| {});
        let database = db(builder.create_with_backend(backend))?;
        // Immutable instance identity: random, written once, never derived from
        // the world seed or the build (Books R4-P3).
        let store_uuid = *uuid::Uuid::new_v4().as_bytes();
        let transaction = begin_write(&database, Durability::Immediate)?;
        {
            let mut header = db(transaction.open_table(HEADER))?;
            db(header.insert("identity", identity.as_slice()))?;
            db(header.insert("store_uuid", store_uuid.as_slice()))?;
            db(header.insert("schema", NATIVE_PROTOTYPE_SCHEMA.to_be_bytes().as_slice()))?;
            drop(header);
            db(transaction.open_table(IMPORTED))?;
            db(transaction.open_table(OVERLAYS))?;
            db(transaction.open_table(METADATA))?;
            db(transaction.open_table(APPLIED))?;
            db(transaction.open_table(GENERATED))?;
            dictionary::initialize(&transaction)?;
            state::initialize(&transaction)?;
            checkpoint::initialize(&transaction)?;
        }
        db(transaction.commit())?;
        crate::atomic_file::sync_parent_dir(path)?;
        Ok(Self {
            database,
            identity,
            store_uuid,
            file,
        })
    }

    /// Does not create a missing database or accept a different base identity.
    pub fn open(path: &Path, identity: [u8; 32]) -> Result<Self, NativeError> {
        Self::open_with_cache(path, identity, DB_CACHE_BYTES)
    }

    pub fn open_with_cache(
        path: &Path,
        identity: [u8; 32],
        cache_bytes: usize,
    ) -> Result<Self, NativeError> {
        if cache_bytes == 0 {
            return Err(NativeError::Invalid("database cache must be positive"));
        }
        opening::open(path, cache_bytes, Some(identity))
    }

    /// Open a store whose identity the caller does not yet know and return what
    /// its own header says: the offline verification path (a backup copy) takes
    /// the copy as the authority on which world it is, then compares that
    /// identity where the expectation is known. Opens writable, so redb repairs
    /// an uncleanly stopped store — call this on a scratch copy, never on an
    /// archive that must stay byte-identical.
    pub fn open_learning_identity(
        path: &Path,
        cache_bytes: usize,
    ) -> Result<(Self, [u8; 32]), NativeError> {
        if cache_bytes == 0 {
            return Err(NativeError::Invalid("database cache must be positive"));
        }
        let store = opening::open(path, cache_bytes, None)?;
        let identity = store.identity;
        Ok((store, identity))
    }

    /// Offline inspection never opens the database for writing or repairs it.
    pub fn inspect_read_only(
        path: &Path,
        identity: [u8; 32],
        cache_bytes: usize,
    ) -> Result<NativeRecordCounts, NativeError> {
        if cache_bytes == 0 {
            return Err(NativeError::Invalid("database cache must be positive"));
        }
        let database = read_only_database(path, cache_bytes)?;
        let transaction = db(database.begin_read())?;
        validate_header(&transaction, identity)?;
        count_records(&transaction)
    }

    /// Imported full chunks, including all-air chunks, are canonical durable
    /// baseline records, not overlay/cache entries. Never overwrites coverage.
    /// W0 accepts normalized Krasnokamen compact chunks, not arbitrary Java saves.
    pub fn import_chunk(
        &self,
        dimension: u32,
        chunk: &Chunk,
        blocks: &BlockRegistry,
        items: &ItemRegistry,
    ) -> Result<(), NativeError> {
        self.import_chunk_with_durability(dimension, chunk, blocks, items, Durability::Immediate)
    }

    /// Write a baseline only into an unpublished offline-conversion staging world.
    /// These transactions deliberately do not fsync individually. The converter
    /// must complete its Immediate `commit_checkpoint` before publishing the world;
    /// an interrupted staging world must never be admitted as a live world.
    pub fn import_staged_chunk(
        &self,
        dimension: u32,
        chunk: &Chunk,
        blocks: &BlockRegistry,
        items: &ItemRegistry,
    ) -> Result<(), NativeError> {
        self.import_chunk_with_durability(dimension, chunk, blocks, items, Durability::None)
    }

    fn import_chunk_with_durability(
        &self,
        dimension: u32,
        chunk: &Chunk,
        blocks: &BlockRegistry,
        items: &ItemRegistry,
        durability: Durability,
    ) -> Result<(), NativeError> {
        check_geometry(chunk)?;
        if chunk.world_journal_lsn() != 0 {
            return Err(NativeError::Invalid(
                "imported baseline carries a native journal LSN",
            ));
        }
        let bytes = codec::baseline(chunk, blocks, items)?;
        let key = chunk_key(dimension, chunk.pos);
        let transaction = begin_write(&self.database, durability)?;
        checkpoint::check_write_geometry(&transaction, dimension, chunk)?;
        {
            let mut imported = db(transaction.open_table(IMPORTED))?;
            if db(imported.get(key.as_slice()))?.is_some() {
                return Err(NativeError::Invalid("imported chunk already exists"));
            }
            // A source cannot be switched after gameplay state has been saved.
            let applied = db(transaction.open_table(APPLIED))?;
            if db(applied.get(key.as_slice()))?.is_some() {
                return Err(NativeError::Invalid("cannot import over gameplay state"));
            }
            db(imported.insert(key.as_slice(), bytes.as_slice()))?;
        }
        db(transaction.commit())
    }

    /// Imported presence wins for the entire compact chunk. The explicit
    /// procedural closure is not evaluated for imported coverage, even air.
    /// The caller supplies the immutable missing-chunk policy; None means deny.
    pub fn resolve_base(
        &self,
        dimension: u32,
        position: ChunkPos,
        blocks: &BlockRegistry,
        items: &ItemRegistry,
        chest_loot: &ChestLootCatalog,
        procedural: impl FnOnce() -> Result<Option<Chunk>, NativeError>,
    ) -> Result<Option<Chunk>, NativeError> {
        resolve_base(
            db(self.database.begin_read())?,
            dimension,
            position,
            blocks,
            items,
            chest_loot,
            procedural,
        )
    }

    /// Read local scheduled fluid delays from a cold column's effective
    /// metadata image without decoding block sections.
    pub fn read_scheduled_fluid_ticks(
        &self,
        dimension: u32,
        position: ChunkPos,
        blocks: &BlockRegistry,
    ) -> Result<Option<Vec<ScheduledFluidTick>>, NativeError> {
        let transaction = db(self.database.begin_read())?;
        let geometry = checkpoint::read_geometry(&transaction, dimension)?;
        let key = chunk_key(dimension, position);
        let imported = db(transaction.open_table(IMPORTED))?;
        let has_imported = db(imported.get(key.as_slice()))?.is_some();
        if !has_imported {
            if read_chunk_covered(&transaction, &key)? {
                return Err(missing_baseline(dimension, position));
            }
            return Ok(None);
        }
        let metadata = db(transaction.open_table(METADATA))?;
        let root = if let Some(record) = db(metadata.get(key.as_slice()))? {
            codec::decode(record.value())?
        } else {
            let record = db(imported.get(key.as_slice()))?
                .ok_or_else(|| missing_baseline(dimension, position))?;
            codec::decode(record.value())?
        };
        ticks::decode_fluid(&root, position, geometry, blocks).map(Some)
    }

    /// Atomically applies already-journal-durable after-images. Does not clear
    /// resident dirty state or truncate any journal. Replayed older/equal LSNs
    /// cannot overwrite newer snapshots. A clean read writes no record.
    pub fn apply_snapshots(
        &self,
        snapshots: &[NativeChunkSnapshot<'_>],
        blocks: &BlockRegistry,
        items: &ItemRegistry,
    ) -> Result<usize, NativeError> {
        self.apply_batch(snapshots, &[], blocks, items)
    }

    /// All participants (including entity migrations and consumed slots) commit
    /// in one immediate transaction. Call only after the owner journal barrier.
    pub fn apply_batch(
        &self,
        snapshots: &[NativeChunkSnapshot<'_>],
        entities: &[NativeEntitySnapshot],
        blocks: &BlockRegistry,
        items: &ItemRegistry,
    ) -> Result<usize, NativeError> {
        self.commit_batch(snapshots, entities, blocks, items, SnapshotCommit::Replay)
    }

    fn commit_batch(
        &self,
        snapshots: &[NativeChunkSnapshot<'_>],
        entities: &[NativeEntitySnapshot],
        blocks: &BlockRegistry,
        items: &ItemRegistry,
        mode: SnapshotCommit,
    ) -> Result<usize, NativeError> {
        let transaction = begin_write(&self.database, Durability::Immediate)?;
        let floor = checkpoint::checkpoint_floor(&transaction)?;
        let written = write_snapshots(&transaction, snapshots, blocks, items, mode, floor, None)?;
        let entities_written = state::write(&transaction, entities, floor)?;
        if written != 0 || entities_written != 0 {
            db(transaction.commit())?;
        }
        Ok(written + entities_written)
    }

    /// Offline lease owner mutation. No runtime journal is active: the immediate
    /// DB transaction is the commit authority, and its LSN increments atomically.
    pub fn apply_offline_snapshot(
        &self,
        dimension: u32,
        base: &Chunk,
        effective: &mut Chunk,
        blocks: &BlockRegistry,
        items: &ItemRegistry,
    ) -> Result<u64, NativeError> {
        let transaction = begin_write(&self.database, Durability::Immediate)?;
        let floor = checkpoint::checkpoint_floor(&transaction)?;
        let key = chunk_key(dimension, base.pos);
        let previous = {
            let applied = db(transaction.open_table(APPLIED))?;
            db(applied.get(key.as_slice()))?.map_or(0, |lsn| lsn.value())
        };
        let next = previous
            .max(floor.unwrap_or(0))
            .checked_add(1)
            .ok_or(NativeError::Invalid("native LSN exhausted"))?;
        effective.set_world_journal_lsn(next);
        write_snapshots(
            &transaction,
            &[NativeChunkSnapshot {
                dimension,
                base,
                effective,
                dirty_sections: None,
            }],
            blocks,
            items,
            SnapshotCommit::Replay,
            floor,
            None,
        )?;
        db(transaction.commit())?;
        Ok(next)
    }

    /// Read-only composition never activates generated content.
    pub fn compose(
        &self,
        dimension: u32,
        base: &Chunk,
        blocks: &BlockRegistry,
        items: &ItemRegistry,
        chest_loot: &ChestLootCatalog,
    ) -> Result<Chunk, NativeError> {
        compose(
            &db(self.database.begin_read())?,
            dimension,
            base,
            blocks,
            items,
            chest_loot,
        )
    }

    pub fn block_origin(
        &self,
        dimension: u32,
        position: crate::BlockPos,
    ) -> Result<NativeBlockOrigin, NativeError> {
        block_origin(&db(self.database.begin_read())?, dimension, position)
    }
    /// Logical stored key/value bytes across all normal tables (no page overhead).
    /// Read-only diagnostic for checkpoint write-stability work; never a quota.
    pub fn logical_data_bytes(&self) -> Result<u64, NativeError> {
        use redb::ReadableTableMetadata;
        let transaction = db(self.database.begin_read())?;
        let mut total = 0u64;
        for handle in db(transaction.list_tables())? {
            let table = db(transaction.open_untyped_table(handle))?;
            total = total.saturating_add(db(table.stats())?.stored_bytes());
        }
        Ok(total)
    }

    pub fn record_counts(&self) -> Result<NativeRecordCounts, NativeError> {
        count_records(&db(self.database.begin_read())?)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SnapshotCommit {
    Replay,
    WorldCheckpoint(u64),
}

fn write_snapshots(
    transaction: &redb::WriteTransaction,
    snapshots: &[NativeChunkSnapshot<'_>],
    blocks: &BlockRegistry,
    items: &ItemRegistry,
    mode: SnapshotCommit,
    floor: Option<u64>,
    mut io: Option<&mut NativeCheckpointIo>,
) -> Result<usize, NativeError> {
    let mut written = 0;
    let mut overlays = db(transaction.open_table(OVERLAYS))?;
    let mut metadata = db(transaction.open_table(METADATA))?;
    let mut applied = db(transaction.open_table(APPLIED))?;
    let mut dictionary = dictionary::Writer::open(transaction)?;
    let mut seen = std::collections::BTreeSet::new();
    for snapshot in snapshots {
        checkpoint::check_write_geometry(transaction, snapshot.dimension, snapshot.base)?;
        check_geometry(snapshot.effective)?;
        if snapshot.base.geometry() != snapshot.effective.geometry() {
            return Err(NativeError::Invalid("snapshot baseline geometry mismatch"));
        }
        if snapshot.base.pos != snapshot.effective.pos {
            return Err(NativeError::Invalid("snapshot baseline position mismatch"));
        }
        let position = snapshot.base.pos;
        let key = chunk_key(snapshot.dimension, position);
        if !seen.insert(key) {
            return Err(NativeError::Invalid("duplicate snapshot participant"));
        }
        if let Some(bytes) = ensure_baseline(
            transaction,
            snapshot.dimension,
            snapshot.base,
            blocks,
            items,
            || chunk_covered(&key, &applied, &metadata, &overlays),
        )? && let Some(io) = io.as_deref_mut()
        {
            io.chunk_payload_bytes += bytes as u64;
        }
        // The mask narrows only world checkpoints: replay probes every stored
        // section record to decide `changed`, so it keeps examining all of them.
        let dirty = match mode {
            SnapshotCommit::WorldCheckpoint(_) => checked_dirty_sections(snapshot)?,
            SnapshotCommit::Replay => None,
        };
        let selected = |index: usize| dirty.is_none_or(|mask| (mask >> index) & 1 == 1);
        // Overlay evaluations of the unchanged-capture probe, reused below.
        let mut staged: Vec<(usize, Option<Vec<u8>>)> = Vec::new();
        let lsn = match mode {
            SnapshotCommit::WorldCheckpoint(tick) => tick,
            _ => snapshot.effective.world_journal_lsn(),
        };
        if let Some(previous) = db(applied.get(key.as_slice()))? {
            if lsn == 0 && mode == SnapshotCommit::Replay {
                return Err(NativeError::Invalid(
                    "unstamped snapshot over durable state",
                ));
            }
            if previous.value() >= lsn && mode == SnapshotCommit::Replay {
                continue;
            }
            if previous.value() > lsn {
                return Err(NativeError::Invalid(
                    "resident snapshot precedes durable state",
                ));
            }
        }
        // The admitted checkpoint covers all older journal decisions, even
        // when unchanged rows retained an earlier per-record stamp.
        if mode == SnapshotCommit::Replay && lsn != 0 && floor.is_some_and(|tick| lsn <= tick) {
            continue;
        }
        // World checkpoints retain stored bytes (and the prior APPLIED LSN)
        // when the capture is unchanged at a later global tick. Comparison is
        // semantic on chunk content, ignoring only the capture stamp;
        // a real block or side-state delta always falls through and stamps
        // the new tick below. Replay keeps its existing LSN fences untouched.
        if let SnapshotCommit::WorldCheckpoint(tick) = mode
            && let Some(prior) = db(applied.get(key.as_slice()))?.map(|record| record.value())
            && prior <= tick
        {
            // Compare recomputed bytes at the prior stamp: the journal stamp is
            // capture metadata, not chunk data. metadata_at_lsn keeps the same
            // field order as the write path, so equal content means equal bytes.
            let expected = codec::metadata_at_lsn(snapshot.effective, blocks, items, prior)?;
            let stored = db(metadata.get(key.as_slice()))?;
            let meta_equal = match &stored {
                // Matches the write path: equal base/effective means no row.
                None => expected == codec::metadata(snapshot.base, blocks, items)?,
                Some(record) => record.value() == expected.as_slice(),
            };
            drop(stored);
            if meta_equal {
                let mut unchanged = true;
                for (index, (base_section, effective_section)) in snapshot
                    .base
                    .sections
                    .iter()
                    .zip(&snapshot.effective.sections)
                    .enumerate()
                    .filter(|(index, _)| selected(*index))
                {
                    let section_y = snapshot.base.geometry().min_y() / 16 + index as i32;
                    let section_key = section_key(snapshot.dimension, position, section_y);
                    let previous = db(overlays.get(section_key.as_slice()))?;
                    let bytes = codec::overlay(
                        base_section,
                        effective_section,
                        blocks,
                        &mut dictionary,
                        previous.as_ref().map(|record| record.value()),
                    )?;
                    if let Some(io) = io.as_deref_mut() {
                        io.sections_encoded += 1;
                    }
                    let same = bytes.as_deref() == previous.as_ref().map(|record| record.value());
                    drop(previous);
                    staged.push((index, bytes));
                    if !same {
                        unchanged = false;
                        break;
                    }
                }
                if unchanged {
                    continue;
                }
            }
        }
        let base_metadata = codec::metadata(snapshot.base, blocks, items)?;
        let effective_metadata = match mode {
            SnapshotCommit::WorldCheckpoint(tick) => {
                codec::metadata_at_lsn(snapshot.effective, blocks, items, tick)?
            }
            _ => codec::metadata(snapshot.effective, blocks, items)?,
        };
        let mut changed = base_metadata != effective_metadata
            || matches!(mode, SnapshotCommit::WorldCheckpoint(_));
        changed |= db(metadata.get(key.as_slice()))?.is_some();
        let mut staged = staged.into_iter().peekable();
        for (index, (base, effective)) in snapshot
            .base
            .sections
            .iter()
            .zip(&snapshot.effective.sections)
            .enumerate()
            .filter(|(index, _)| selected(*index))
        {
            let section_y = snapshot.base.geometry().min_y() / 16 + index as i32;
            let section_key = section_key(snapshot.dimension, position, section_y);
            let previous = db(overlays.get(section_key.as_slice()))?;
            let bytes = match staged.next_if(|(staged_index, _)| *staged_index == index) {
                Some((_, bytes)) => bytes,
                None => {
                    let bytes = codec::overlay(
                        base,
                        effective,
                        blocks,
                        &mut dictionary,
                        previous.as_ref().map(|record| record.value()),
                    )?;
                    if let Some(io) = io.as_deref_mut() {
                        io.sections_encoded += 1;
                    }
                    bytes
                }
            };
            changed |= previous.is_some();
            drop(previous);
            match bytes {
                Some(bytes) => {
                    changed = true;
                    db(overlays.insert(section_key.as_slice(), bytes.as_slice()))?;
                    if let Some(io) = io.as_deref_mut() {
                        io.section_records_written += 1;
                    }
                    if let Some(io) = io.as_deref_mut() {
                        io.chunk_payload_bytes += bytes.len() as u64;
                    }
                }
                None => {
                    db(overlays.remove(section_key.as_slice()))?;
                }
            }
        }
        if !changed {
            continue;
        }
        if lsn == 0 && mode == SnapshotCommit::Replay {
            return Err(NativeError::Invalid(
                "changed snapshot must have a journal decision",
            ));
        }
        // Structure starts are saved truth, not a disposable generator prediction.
        // Keep their metadata even when blocks/metadata equal the procedural base.
        if base_metadata == effective_metadata
            && !snapshot
                .effective
                .extras
                .iter()
                .any(|(key, _)| key == "structures")
        {
            db(metadata.remove(key.as_slice()))?;
        } else {
            db(metadata.insert(key.as_slice(), effective_metadata.as_slice()))?;
            if let Some(io) = io.as_deref_mut() {
                io.chunk_payload_bytes += effective_metadata.len() as u64;
            }
        }
        db(applied.insert(key.as_slice(), lsn))?;
        written += 1;
        if let Some(io) = io.as_deref_mut() {
            io.rewritten_chunks += 1;
        }
    }
    Ok(written)
}

fn checked_dirty_sections(snapshot: &NativeChunkSnapshot<'_>) -> Result<Option<u32>, NativeError> {
    match snapshot.dirty_sections {
        Some(mask) if u64::from(mask) >> snapshot.effective.sections.len() != 0 => {
            Err(NativeError::Invalid("dirty section outside chunk geometry"))
        }
        mask => Ok(mask),
    }
}

fn compose(
    transaction: &redb::ReadTransaction,
    dimension: u32,
    base: &Chunk,
    blocks: &BlockRegistry,
    items: &ItemRegistry,
    chest_loot: &ChestLootCatalog,
) -> Result<Chunk, NativeError> {
    checkpoint::check_read_geometry(transaction, dimension, base)?;
    let dictionary = dictionary::Reader::open(transaction)?;
    let overlays = db(transaction.open_table(OVERLAYS))?;
    let metadata = db(transaction.open_table(METADATA))?;
    let applied = db(transaction.open_table(APPLIED))?;
    let key = chunk_key(dimension, base.pos);
    let state = db(metadata.get(key.as_slice()))?;
    let mut root = match &state {
        Some(record) => codec::decode(record.value())?,
        None => codec::metadata_root(base, blocks, items)?,
    };
    let sections = codec::sections_mut(&mut root)?;
    let min_section_y = base.geometry().min_y() / 16;
    let mut seen = vec![false; base.geometry().section_count()];
    for fields in sections {
        let section_y = codec::section_y(fields)?;
        let Some(index) = section_y
            .checked_sub(min_section_y)
            .and_then(|index| usize::try_from(index).ok())
            .filter(|index| *index < base.sections.len())
        else {
            if section_y == min_section_y - 1
                || section_y == min_section_y + base.sections.len() as i32
            {
                continue;
            }
            return Err(NativeError::Invalid("metadata geometry mismatch"));
        };
        if seen[index] {
            return Err(NativeError::Invalid("duplicate metadata section"));
        }
        seen[index] = true;
        let section = &base.sections[index];
        let section_key = section_key(dimension, base.pos, section_y);
        let encoded = match db(overlays.get(section_key.as_slice()))? {
            Some(record) => codec::compose_section(section, record.value(), blocks, &dictionary)?,
            None => crate::anvil::chunk_nbt::encode_block_section(section, blocks)?,
        };
        codec::compound_mut(fields)?.push(("block_states".into(), encoded));
    }
    if seen.iter().any(|present| !present) {
        return Err(NativeError::Invalid("missing metadata section"));
    }
    let mut chunk = chunk_from_nbt_with_items_at_position_at_tick(
        &root,
        base.pos,
        blocks,
        Some(items),
        chest_loot,
        base.geometry(),
        0,
    )?;
    ticks::restore(&root, &mut chunk, blocks)?;
    check_geometry(&chunk)?;
    if let Some(lsn) = db(applied.get(key.as_slice()))?
        && chunk.world_journal_lsn() != lsn.value()
    {
        return Err(NativeError::Invalid("metadata/applied LSN mismatch"));
    }
    chunk.dirty = false;
    Ok(chunk)
}

fn validate_header(
    transaction: &redb::ReadTransaction,
    identity: [u8; 32],
) -> Result<[u8; 16], NativeError> {
    let (stored, store_uuid) = validate_header_shape(transaction)?;
    if stored != identity {
        return Err(NativeError::Invalid("identity mismatch"));
    }
    Ok(store_uuid)
}

/// Everything [`validate_header`] checks except the caller's expected identity:
/// the offline verification path learns the identity from the store itself
/// (a copy is the authority on which world it is), and compares it where the
/// caller does know what it expects.
fn validate_header_shape(
    transaction: &redb::ReadTransaction,
) -> Result<([u8; 32], [u8; 16]), NativeError> {
    let header = db(transaction.open_table(HEADER))?;
    let schema = db(header.get("schema"))?.ok_or(NativeError::Invalid("native schema missing"))?;
    let schema = u32::from_be_bytes(
        schema
            .value()
            .try_into()
            .map_err(|_| NativeError::Invalid("invalid native schema"))?,
    );
    if schema != NATIVE_PROTOTYPE_SCHEMA {
        return Err(NativeError::UnsupportedSchema(schema));
    }
    let stored_identity: [u8; 32] = db(header.get("identity"))?
        .ok_or(NativeError::Invalid("identity missing"))?
        .value()
        .try_into()
        .map_err(|_| NativeError::Invalid("invalid identity"))?;
    // Refuse a missing id rather than letting an old or damaged store adopt one
    // (Books R4-P3).
    let store_uuid: [u8; 16] = db(header.get("store_uuid"))?
        .ok_or_else(missing_store_id)?
        .value()
        .try_into()
        .map_err(|_| NativeError::Invalid("invalid native store id"))?;
    db(transaction.open_table(IMPORTED))?;
    db(transaction.open_table(OVERLAYS))?;
    db(transaction.open_table(METADATA))?;
    db(transaction.open_table(APPLIED))?;
    dictionary::Reader::open(transaction)?;
    db(transaction.open_table(state::ENTITIES))?;
    db(transaction.open_table(state::INITIALIZED))?;
    db(transaction.open_table(state::ENTITY_LSN))?;
    checkpoint::validate_tables(transaction)?;
    Ok((stored_identity, store_uuid))
}

fn count_records(transaction: &redb::ReadTransaction) -> Result<NativeRecordCounts, NativeError> {
    Ok(NativeRecordCounts {
        imported_chunks: db(db(transaction.open_table(IMPORTED))?.len())?,
        overlay_sections: db(db(transaction.open_table(OVERLAYS))?.len())?,
        metadata_chunks: db(db(transaction.open_table(METADATA))?.len())?,
        applied_chunks: db(db(transaction.open_table(APPLIED))?.len())?,
        persistent_entities: db(db(transaction.open_table(state::ENTITIES))?.len())?,
        initialized_slots: db(db(transaction.open_table(state::INITIALIZED))?.len())?,
        stable_states: db(db(transaction.open_table(dictionary::STATES))?.len())?,
    })
}

fn check_geometry(chunk: &Chunk) -> Result<(), NativeError> {
    if chunk.sections.len() != chunk.geometry().section_count() {
        return Err(NativeError::Invalid(
            "native chunk section geometry mismatch",
        ));
    }
    Ok(())
}

// Big-endian coordinates with the sign bit flipped: lexicographic order is
// signed coordinate order. Dimension is an explicit unsigned namespace.
fn chunk_key(dimension: u32, position: ChunkPos) -> [u8; 12] {
    let mut key = [0; 12];
    key[..4].copy_from_slice(&dimension.to_be_bytes());
    key[4..8].copy_from_slice(&((position.x as u32) ^ 0x8000_0000).to_be_bytes());
    key[8..].copy_from_slice(&((position.z as u32) ^ 0x8000_0000).to_be_bytes());
    key
}

fn section_key(dimension: u32, position: ChunkPos, section_y: i32) -> [u8; 16] {
    let mut key = [0; 16];
    key[..12].copy_from_slice(&chunk_key(dimension, position));
    key[12..].copy_from_slice(&((section_y as u32) ^ 0x8000_0000).to_be_bytes());
    key
}
