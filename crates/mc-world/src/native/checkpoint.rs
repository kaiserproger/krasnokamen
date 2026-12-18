//! Atomic world images. Domain codecs remain with their gameplay owners.
use super::{
    NativeChunkSnapshot, NativeEntitySnapshot, NativeError, NativeReadOnlyStore, NativeStore,
    SnapshotCommit, codec, db, state,
};
use crate::{BlockRegistry, Chunk, ChunkGeometry, ChunkPos, OVERWORLD_GEOMETRY};
use mc_data::items::ItemRegistry;
use mc_data::loot::chest_26_1_2::ChestLootCatalog;
use mc_nbt::Tag;
use redb::{ReadableDatabase, ReadableTable, ReadableTableMetadata, TableDefinition};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

const GLOBAL: TableDefinition<&str, &[u8]> = TableDefinition::new("global");
const PLAYERS: TableDefinition<&[u8], &[u8]> = TableDefinition::new("players");
const DOMAINS: &[&str] = &[
    "checkpoint",
    "dimensions",
    "generation",
    "scoreboard",
    "bossbars",
    "level_metadata",
    "conversion_extras",
];
const PLUGIN_DOMAINS: &[&str] = &["plugins", "plugin_startup"];
/// The manifest format this build reads and writes; mirrors
/// `mc_core::native_checkpoint::MANIFEST_VERSION`.
pub(super) const MANIFEST_VERSION: u32 = 3;
const VERSIONS: &[u8] = b"chunk=1;dictionary=1;entity=1;tick=1;global=1;player=1;hydro=1";
const LIMIT: usize = 16 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NativeDomainRecord {
    pub version: u32,
    pub captured_tick: u64,
    pub payload: Vec<u8>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NativePlayerSnapshot {
    pub uuid: [u8; 16],
    pub record: NativeDomainRecord,
}
pub struct NativeCheckpointImage {
    pub tick: u64,
    pub globals: BTreeMap<String, NativeDomainRecord>,
    pub players: Vec<NativePlayerSnapshot>,
    pub entities: Vec<NativeEntitySnapshot>,
}
pub struct NativeCheckpoint<'a> {
    pub tick: u64,
    pub previous_tick: u64,
    pub chunks: &'a [NativeChunkSnapshot<'a>],
    pub entities: &'a [NativeEntitySnapshot],
    pub players: &'a [NativePlayerSnapshot],
    pub globals: &'a BTreeMap<String, NativeDomainRecord>,
}

/// Committed record writes, independent of filesystem I/O and live data size.
/// Payload bytes cover encoded chunk baseline/metadata/overlay and entity rows,
/// excluding keys, indexes, dictionaries, globals and redb copy-on-write overhead.
#[derive(Debug, Default)]
pub struct NativeCheckpointIo {
    pub rewritten_chunks: usize,
    pub chunk_payload_bytes: u64,
    /// `codec::overlay` evaluations: one per block section examined for the
    /// durable overlay (each scans and, when it differs from base, encodes 4096 cells).
    pub sections_encoded: u64,
    /// Section overlay records inserted or replaced.
    pub section_records_written: u64,
    pub rewritten_entities: usize,
    pub entity_payload_bytes: u64,
    /// Entity upserts and tombstones presented by the owner.
    pub entities_visited: usize,
    /// Wall time inside the transaction: world (chunk) stream, entity stream
    /// including its lazy encode, and the final redb commit.
    pub chunk_micros: u64,
    pub entity_micros: u64,
    pub commit_micros: u64,
}

fn micros(started: std::time::Instant) -> u64 {
    u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX)
}

fn failure(domain: &str, detail: impl std::fmt::Display) -> NativeError {
    NativeError::Source(format!("native {domain}: {detail}"))
}
/// Refuse a manifest whose format this build does not read. Checked before any
/// other row is decoded so an old world names its version, not a decode error.
fn require_manifest_version(value: &Value) -> Result<(), NativeError> {
    if value["domain_versions"]["manifest"].as_u64() != Some(u64::from(MANIFEST_VERSION)) {
        return Err(failure("checkpoint", "unsupported manifest format version"));
    }
    Ok(())
}
/// Refuse a committed store whose manifest this build does not read, before
/// decoding anything else. Offline maintenance opens a store without the
/// reader path, so it needs this check on its own.
pub(super) fn require_current_manifest(database: &redb::Database) -> Result<(), NativeError> {
    let transaction = db(database.begin_read())?;
    let global = db(transaction.open_table(GLOBAL))?;
    let Some(record) = db(global.get("checkpoint"))? else {
        return Ok(());
    };
    let image = decode(record.value())?;
    validate_manifest(&json("checkpoint", &image)?, image.captured_tick)
}
fn json(domain: &str, record: &NativeDomainRecord) -> Result<Value, NativeError> {
    let value: Value = serde_json::from_slice(&record.payload).map_err(|e| failure(domain, e))?;
    if !value.is_object() {
        return Err(failure(domain, "expected JSON object"));
    }
    Ok(value)
}
/// Member identities of one `transit/` row, `value.members[*].uuid` as
/// canonical UUIDs (ADR 0023): the store releases their entity tombstones
/// when a checkpoint drops them from every transit row.
fn transit_members(key: &str, record: &NativeDomainRecord) -> Result<Vec<[u8; 16]>, NativeError> {
    let row = json(key, record)?;
    let members = row["value"]["members"]
        .as_array()
        .filter(|members| !members.is_empty())
        .ok_or_else(|| failure(key, "missing members"))?;
    members
        .iter()
        .map(|member| {
            let text = member["uuid"]
                .as_str()
                .ok_or_else(|| failure(key, "member without UUID"))?;
            match text.parse::<uuid::Uuid>() {
                Ok(uuid) if uuid.to_string() == text => Ok(uuid.into_bytes()),
                _ => Err(failure(key, "non-canonical member UUID")),
            }
        })
        .collect()
}
pub(super) fn validate_envelope(record: &NativeDomainRecord) -> Result<(), NativeError> {
    if record.version != 1 {
        return Err(failure(
            "envelope",
            format!("unsupported version {}", record.version),
        ));
    }
    if record.payload.len() > LIMIT {
        return Err(failure("envelope", "record exceeds budget"));
    }
    Ok(())
}
fn encode(record: &NativeDomainRecord) -> Result<Vec<u8>, NativeError> {
    validate_envelope(record)?;
    let mut bytes = Vec::with_capacity(16 + record.payload.len());
    bytes.extend_from_slice(&record.version.to_be_bytes());
    bytes.extend_from_slice(&record.captured_tick.to_be_bytes());
    bytes.extend_from_slice(&(record.payload.len() as u32).to_be_bytes());
    bytes.extend_from_slice(&record.payload);
    Ok(bytes)
}
fn decode_envelope(bytes: &[u8]) -> Result<(u32, u64, &[u8]), NativeError> {
    if bytes.len() < 16 {
        return Err(failure("envelope", "truncated"));
    }
    let version = u32::from_be_bytes(bytes[..4].try_into().expect("length checked"));
    let captured_tick = u64::from_be_bytes(bytes[4..12].try_into().expect("length checked"));
    let length = u32::from_be_bytes(bytes[12..16].try_into().expect("length checked")) as usize;
    if version != 1 || length > LIMIT || bytes.len() - 16 != length {
        return Err(failure("envelope", "unsupported version or invalid length"));
    }
    Ok((version, captured_tick, &bytes[16..]))
}
fn decode(bytes: &[u8]) -> Result<NativeDomainRecord, NativeError> {
    let (version, captured_tick, payload) = decode_envelope(bytes)?;
    Ok(NativeDomainRecord {
        version,
        captured_tick,
        payload: payload.to_vec(),
    })
}

/// Captured tick of the committed checkpoint row, if one exists.
pub(super) fn tick_from(tx: &redb::ReadTransaction) -> Result<Option<u64>, NativeError> {
    let global = db(tx.open_table(GLOBAL))?;
    db(global.get("checkpoint"))?
        .map(|record| decode_envelope(record.value()).map(|(_, captured_tick, _)| captured_tick))
        .transpose()
}

/// Store id from the native header and the committed checkpoint tick.
fn marker_fields_from(tx: &redb::ReadTransaction) -> Result<([u8; 16], Option<u64>), NativeError> {
    let header = db(tx.open_table(super::HEADER))?;
    let store_uuid = db(header.get("store_uuid"))?
        .ok_or_else(|| failure("world/store_uuid", "missing"))?
        .value()
        .try_into()
        .map_err(|_| failure("world/store_uuid", "invalid length"))?;
    Ok((store_uuid, tick_from(tx)?))
}
pub(super) fn initialize(tx: &redb::WriteTransaction) -> Result<(), NativeError> {
    db(tx.open_table(GLOBAL))?;
    db(tx.open_table(PLAYERS))?;
    db(db(tx.open_table(super::HEADER))?.insert("domain_versions", VERSIONS))?;
    Ok(())
}
pub(super) fn validate_tables(tx: &redb::ReadTransaction) -> Result<(), NativeError> {
    db(tx.open_table(GLOBAL))?;
    db(tx.open_table(PLAYERS))?;
    if db(db(tx.open_table(super::HEADER))?.get("domain_versions"))?
        .is_none_or(|r| r.value() != VERSIONS)
    {
        return Err(failure("world/domain_versions", "missing or unsupported"));
    }
    Ok(())
}

/// Admitted global checkpoint tick, if any checkpoint has committed. Replay
/// (WAL/batch) rows at-or-below this tick cannot overwrite retained bytes.
pub(super) fn checkpoint_floor(tx: &redb::WriteTransaction) -> Result<Option<u64>, NativeError> {
    let global = db(tx.open_table(GLOBAL))?;
    db(global.get("checkpoint"))?
        .map(|record| decode_envelope(record.value()).map(|(_, captured_tick, _)| captured_tick))
        .transpose()
}

fn geometry(record: &NativeDomainRecord, id: u32) -> Result<ChunkGeometry, NativeError> {
    let value = json("global/dimensions", record)?;
    if value.as_object().is_none_or(|m| m.len() != 3) {
        return Err(failure("global/dimensions", "requires IDs 0,1,2"));
    }
    for (id, name) in [
        (0, "minecraft:overworld"),
        (1, "minecraft:the_nether"),
        (2, "minecraft:the_end"),
    ] {
        let d = &value[id.to_string()];
        if d["name"].as_str() != Some(name)
            || d["generator"].as_str().is_none_or(str::is_empty)
            || d["seed"].as_i64().is_none()
            || d["revision"].as_u64().is_none()
        {
            return Err(failure("global/dimensions", "invalid dimension descriptor"));
        }
        let min = d["min_y"].as_i64().and_then(|v| i32::try_from(v).ok());
        let height = d["height"].as_i64().and_then(|v| i32::try_from(v).ok());
        if min
            .zip(height)
            .and_then(|(m, h)| ChunkGeometry::new(m, h))
            .is_none()
        {
            return Err(failure("global/dimensions", "invalid geometry"));
        }
    }
    if id > 2 {
        return Err(failure("global/dimensions", "unknown dimension"));
    }
    let d = &value[id.to_string()];
    Ok(ChunkGeometry::new(
        d["min_y"].as_i64().expect("validated") as i32,
        d["height"].as_i64().expect("validated") as i32,
    )
    .expect("validated"))
}
pub(super) fn read_geometry(
    tx: &redb::ReadTransaction,
    dimension: u32,
) -> Result<ChunkGeometry, NativeError> {
    let table = db(tx.open_table(GLOBAL))?;
    match db(table.get("dimensions"))? {
        Some(record) => geometry(&decode(record.value())?, dimension),
        // Legacy native callers operate on a newly created, non-world DB.
        None if dimension == 0 => Ok(OVERWORLD_GEOMETRY),
        None => Err(failure("global/dimensions", "missing dimension")),
    }
}
pub(super) fn check_read_geometry(
    tx: &redb::ReadTransaction,
    dimension: u32,
    chunk: &Chunk,
) -> Result<(), NativeError> {
    super::check_geometry(chunk)?;
    if chunk.geometry() != read_geometry(tx, dimension)? {
        return Err(failure("chunk", "persisted geometry mismatch"));
    }
    Ok(())
}
pub(super) fn check_write_geometry(
    tx: &redb::WriteTransaction,
    dimension: u32,
    chunk: &Chunk,
) -> Result<(), NativeError> {
    super::check_geometry(chunk)?;
    let table = db(tx.open_table(GLOBAL))?;
    let expected = match db(table.get("dimensions"))? {
        Some(record) => geometry(&decode(record.value())?, dimension)?,
        None if dimension == 0 => OVERWORLD_GEOMETRY,
        None => return Err(failure("global/dimensions", "missing dimension")),
    };
    if expected != chunk.geometry() {
        return Err(failure("chunk", "persisted geometry mismatch"));
    }
    Ok(())
}
fn validate_globals(
    globals: &BTreeMap<String, NativeDomainRecord>,
    tick: u64,
    identity: &[u8],
) -> Result<Value, NativeError> {
    let checkpoint_record = globals
        .get("checkpoint")
        .ok_or_else(|| failure("checkpoint", "missing"))?;
    let checkpoint = json("checkpoint", checkpoint_record)?;
    require_manifest_version(&checkpoint)?;
    let versions = checkpoint["domain_versions"]
        .as_object()
        .ok_or_else(|| failure("checkpoint", "missing domain versions"))?;
    let plugins_versioned = PLUGIN_DOMAINS.iter().any(|key| versions.contains_key(*key));
    let plugin_domains = if plugins_versioned {
        PLUGIN_DOMAINS
    } else {
        &[]
    };
    for (key, record) in globals.iter() {
        let suffix = match key.strip_prefix("settlement/") {
            Some(suffix) => suffix,
            None => continue,
        };
        if suffix.is_empty()
            || suffix.len() > 20
            || (suffix.len() > 1 && suffix.starts_with('0'))
            || !suffix.bytes().all(|byte: u8| byte.is_ascii_digit())
            || suffix.parse::<u64>().unwrap_or(0) == 0
        {
            return Err(failure("global", "non-canonical settlement row key"));
        }
        validate_envelope(record)?;
        if record.captured_tick != tick {
            return Err(failure(key.as_str(), "capture tick mismatch"));
        }
        json(key.as_str(), record)?;
    }
    let settlement_rows = globals
        .keys()
        .filter(|key| key.starts_with("settlement/"))
        .count();
    // Outpost survey side rows: `founding/<canonical settlement id>`, one per
    // surveyed settlement, never part of the civil record.
    let mut founding_rows = 0;
    for (key, record) in globals {
        let Some(suffix) = key.strip_prefix("founding/") else {
            continue;
        };
        if suffix.is_empty()
            || suffix.len() > 20
            || (suffix.len() > 1 && suffix.starts_with('0'))
            || !suffix.bytes().all(|byte: u8| byte.is_ascii_digit())
            || suffix.parse::<u64>().unwrap_or(0) == 0
        {
            return Err(failure("global", "non-canonical founding survey row key"));
        }
        validate_envelope(record)?;
        if record.captured_tick != tick {
            return Err(failure(key.as_str(), "capture tick mismatch"));
        }
        json(key.as_str(), record)?;
        founding_rows += 1;
    }
    if let Some(record) = globals.get("settlement_sequence") {
        validate_envelope(record)?;
        if record.captured_tick != tick {
            return Err(failure("settlement_sequence", "capture tick mismatch"));
        }
        let value: serde_json::Value = serde_json::from_slice(&record.payload)
            .map_err(|e| failure("settlement_sequence", e))?;
        if value.as_u64().is_none() {
            return Err(failure("settlement_sequence", "expected JSON u64"));
        }
    } else if settlement_rows != 0 {
        return Err(failure("settlement_sequence", "missing sequence row"));
    }
    let mut starter_chest_rows = 0;
    for (key, record) in globals {
        let Some(id) = key.strip_prefix("settlement_chest/") else {
            continue;
        };
        let player = id
            .parse::<uuid::Uuid>()
            .map_err(|error| failure(key, error))?;
        if player.to_string() != id {
            return Err(failure(key, "non-canonical starter chest player"));
        }
        validate_envelope(record)?;
        if record.captured_tick != tick {
            return Err(failure(key, "capture tick mismatch"));
        }
        let (payload, count): (uuid::Uuid, u64) =
            serde_json::from_slice(&record.payload).map_err(|error| failure(key, error))?;
        if payload != player || count == 0 {
            return Err(failure(key, "invalid starter chest player or grant count"));
        }
        starter_chest_rows += 1;
    }
    // A paid charter predates a settlement id. The civil owner decodes the
    // house and journey; this store admits exactly one row per canonical UUID.
    let mut charter_rows = 0;
    for (key, record) in globals {
        let Some(id) = key.strip_prefix("settlement_charter/") else {
            continue;
        };
        let owner = id
            .parse::<uuid::Uuid>()
            .map_err(|error| failure(key, error))?;
        if owner
            .hyphenated()
            .encode_lower(&mut uuid::Uuid::encode_buffer())
            != id
        {
            return Err(failure(key, "non-canonical charter owner"));
        }
        validate_envelope(record)?;
        if record.captured_tick != tick {
            return Err(failure(key, "capture tick mismatch"));
        }
        if json(key, record)?["owner"].as_str() != Some(id) {
            return Err(failure(key, "charter owner mismatch"));
        }
        charter_rows += 1;
    }
    let mut map_rows = 0;
    let mut next_map_id = 0_i64;
    for (key, record) in globals {
        let Some(suffix) = key.strip_prefix("map/") else {
            continue;
        };
        let id = suffix
            .parse::<i32>()
            .map_err(|_| failure("global", "non-canonical map row key"))?;
        if id < 0
            || !suffix.bytes().all(|byte| byte.is_ascii_digit())
            || (suffix.len() > 1 && suffix.starts_with('0'))
        {
            return Err(failure("global", "non-canonical map row key"));
        }
        validate_envelope(record)?;
        if record.captured_tick != tick {
            return Err(failure(key, "capture tick mismatch"));
        }
        json(key, record)?;
        map_rows += 1;
        next_map_id = next_map_id.max(i64::from(id) + 1);
    }
    if let Some(record) = globals.get("map_sequence") {
        validate_envelope(record)?;
        if record.captured_tick != tick {
            return Err(failure("map_sequence", "capture tick mismatch"));
        }
        let next: i64 = serde_json::from_slice(&record.payload)
            .map_err(|error| failure("map_sequence", error))?;
        if !(next_map_id..=i64::from(i32::MAX) + 1).contains(&next) {
            return Err(failure("map_sequence", "invalid next map id"));
        }
    } else if map_rows != 0 {
        return Err(failure("map_sequence", "missing sequence row"));
    }
    let mut battle_rows = 0;
    for (key, record) in globals {
        let Some(dimension) = key.strip_prefix("battle/") else {
            continue;
        };
        if !matches!(dimension, "0" | "1" | "2") {
            return Err(failure("global", "non-canonical battle row key"));
        }
        validate_envelope(record)?;
        if record.captured_tick != tick {
            return Err(failure(key, "capture tick mismatch"));
        }
        json(key, record)?;
        battle_rows += 1;
    }
    // Migration transit custody rows (ADR 0023): `transit/<canonical UUID>`.
    let mut transit_rows = 0;
    for (key, record) in globals {
        let Some(id) = key.strip_prefix("transit/") else {
            continue;
        };
        if id
            .parse::<uuid::Uuid>()
            .map(|uuid| uuid.to_string())
            .ok()
            .as_deref()
            != Some(id)
        {
            return Err(failure("global", "non-canonical transit row key"));
        }
        validate_envelope(record)?;
        if record.captured_tick != tick {
            return Err(failure(key, "capture tick mismatch"));
        }
        transit_members(key, record)?;
        transit_rows += 1;
    }
    validate_manifest(&checkpoint, tick)?;
    let page_rows = checkpoint_pages(&checkpoint, globals, tick)?;
    let sequence_rows = usize::from(globals.contains_key("settlement_sequence"));
    let map_sequence_rows = usize::from(globals.contains_key("map_sequence"));
    let command_storage_rows = usize::from(globals.contains_key("command_storage"));
    if globals.len()
        != DOMAINS.len()
            + plugin_domains.len()
            + page_rows
            + settlement_rows
            + starter_chest_rows
            + charter_rows
            + sequence_rows
            + map_rows
            + map_sequence_rows
            + command_storage_rows
            + battle_rows
            + transit_rows
            + founding_rows
    {
        return Err(NativeError::GlobalDomains);
    }
    if let Some(record) = globals.get("command_storage") {
        validate_envelope(record)?;
        if record.captured_tick != tick
            || !matches!(codec::decode(&record.payload)?, Tag::Compound(_))
        {
            return Err(failure("command_storage", "invalid command storage"));
        }
    }
    for key in DOMAINS.iter().chain(plugin_domains) {
        let record = globals.get(*key).ok_or_else(|| failure(key, "missing"))?;
        validate_envelope(record)?;
        if record.captured_tick != tick {
            return Err(failure(key, "capture tick mismatch"));
        }
        if matches!(
            *key,
            "scoreboard" | "bossbars" | "level_metadata" | "conversion_extras"
        ) {
            if !matches!(codec::decode(&record.payload)?, Tag::Compound(_)) {
                return Err(failure(key, "expected NBT compound"));
            }
        } else if *key != "checkpoint" {
            json(key, record)?;
        }
    }
    geometry(&globals["dimensions"], 0)?;
    let generation = json("generation", &globals["generation"])?;
    let expected: Vec<Value> = identity.iter().map(|b| Value::from(*b)).collect();
    if generation["identity"] != Value::Array(expected)
        || generation["base"].is_null()
        || generation["generators"].is_null()
    {
        return Err(failure(
            "generation",
            "identity or generation contract mismatch",
        ));
    }
    if checkpoint["dimensions"]
        .as_object()
        .is_none_or(|children| children.len() != 2)
    {
        return Err(failure(
            "checkpoint/dimensions",
            "requires Nether and End images",
        ));
    }
    let names = [
        "hydro",
        "climate",
        "gamerules",
        "block_ticks",
        "claims",
        "tickets",
        "raids",
        "end_fight",
    ];
    if versions.len() != 2 + names.len() + plugin_domains.len()
        || names
            .iter()
            .chain(plugin_domains)
            .any(|key| versions.get(*key).and_then(Value::as_u64) != Some(1))
    {
        return Err(failure("checkpoint", "unsupported subdomain versions"));
    }
    Ok(checkpoint)
}
fn fluid_header(image: &Value) -> Result<super::fluid_queue::Header, NativeError> {
    use serde::Deserialize;
    super::fluid_queue::Header::deserialize(&image["fluid_ticks"])
        .map_err(|e| failure("checkpoint/fluid_ticks", e))
}

/// Count every required page; the global key set admits no extras.
fn checkpoint_pages(
    checkpoint: &Value,
    globals: &BTreeMap<String, NativeDomainRecord>,
    tick: u64,
) -> Result<usize, NativeError> {
    let mut count = 0;
    let mut fluid_pages = 0;
    for name in [
        "minecraft:overworld",
        "minecraft:the_nether",
        "minecraft:the_end",
    ] {
        let image = if name == "minecraft:overworld" {
            checkpoint
        } else {
            &checkpoint["dimensions"][name]
        };
        fluid_pages += fluid_header(image)?.visit(name, tick, globals, |_, _| {})?;
        let pages = image["hydro"]["pages"]
            .as_u64()
            .ok_or_else(|| failure(name, "missing hydro page count"))?;
        for index in 0..pages {
            let key = format!("hydro/{name}/{index}");
            let record = globals.get(&key).ok_or_else(|| failure(&key, "missing"))?;
            validate_envelope(record)?;
            if record.captured_tick != tick || record.payload.is_empty() {
                return Err(failure(&key, "invalid hydro page or capture tick"));
            }
            count += 1;
        }
    }
    if globals
        .keys()
        .filter(|key| key.starts_with("fluid_ticks/"))
        .count()
        != fluid_pages
    {
        return Err(failure("checkpoint", "unexpected fluid_ticks page"));
    }
    Ok(count + fluid_pages)
}

fn validate_manifest(value: &Value, tick: u64) -> Result<(), NativeError> {
    require_manifest_version(value)?;
    if value["domain_versions"]["fluid_ticks"].as_u64()
        != Some(u64::from(super::fluid_queue::VERSION))
    {
        return Err(failure(
            "checkpoint/fluid_ticks",
            "missing or unsupported version",
        ));
    }
    fluid_header(value)?.validate()?;
    if value["domain_versions"]["hydro"].as_u64() != Some(1) {
        return Err(failure(
            "checkpoint/hydro",
            "missing or unsupported version",
        ));
    }
    let hydro = &value["hydro"];
    let atmosphere = &hydro["atmosphere"];
    let fields = [
        "step",
        "cloud_q",
        "owed_q",
        "rain_prefix",
        "cursor",
        "rate",
        "fraction",
        "clear_steps",
    ];
    if hydro["pages"].as_u64().is_none()
        || hydro["crc32"]
            .as_u64()
            .is_none_or(|n| n > u64::from(u32::MAX))
        || fields.iter().any(|key| atmosphere[*key].as_u64().is_none())
    {
        return Err(failure("checkpoint/hydro", "missing or malformed header"));
    }
    for key in [
        "tick",
        "dimensions",
        "end_fight",
        "raids",
        "tickets",
        "players",
        "world_spawn",
        "world_spawn_rotation",
        "generated_entity_claims",
        "climate",
        "border",
        "difficulty",
        "block_ticks",
        "fluid_ticks",
        "gamerules",
    ] {
        if value.get(key).is_none() {
            return Err(failure("checkpoint", format!("missing {key}")));
        }
    }
    if value["tick"].as_u64() != Some(tick) {
        return Err(failure("checkpoint", "manifest tick mismatch"));
    }
    if value["players"].as_object().is_none() {
        return Err(failure("checkpoint/players", "expected map"));
    }
    for key in ["tickets", "border", "gamerules"] {
        if !value[key].is_object() {
            return Err(failure("checkpoint", format!("{key}: expected object")));
        }
    }
    if value["generated_entity_claims"]
        .as_array()
        .is_none_or(|claims| {
            let mut seen = BTreeSet::new();
            claims
                .iter()
                .any(|claim| claim.as_str().is_none_or(|claim| !seen.insert(claim)))
        })
    {
        return Err(failure("checkpoint/claims", "invalid or duplicate claims"));
    }
    if value["world_spawn_rotation"]
        .as_array()
        .is_none_or(|values| {
            values.len() != 2
                || values.iter().any(|v| {
                    v.as_f64()
                        .is_none_or(|v| !v.is_finite() || !(v as f32).is_finite())
                })
        })
    {
        return Err(failure("checkpoint/spawn", "invalid rotation"));
    }
    let dimensions = value["dimensions"]
        .as_object()
        .ok_or_else(|| failure("checkpoint/dimensions", "expected map"))?;
    for (name, child) in dimensions {
        if !matches!(name.as_str(), "minecraft:the_nether" | "minecraft:the_end") {
            return Err(failure("checkpoint/dimensions", "unknown child"));
        }
        if child["dimensions"]
            .as_object()
            .is_none_or(|map| !map.is_empty())
        {
            return Err(failure("checkpoint/dimensions", "nested dimensions"));
        }
        validate_manifest(child, tick)?;
        if child["domain_versions"] != value["domain_versions"] {
            return Err(failure("checkpoint/dimensions", "child versions mismatch"));
        }
    }
    Ok(())
}
fn validate_player(record: &NativeDomainRecord, tick: u64) -> Result<(), NativeError> {
    validate_envelope(record)?;
    if record.captured_tick > tick {
        return Err(failure("players", "future tick"));
    }
    if !matches!(codec::decode(&record.payload)?, Tag::Compound(_)) {
        return Err(failure("players", "expected compound"));
    }
    Ok(())
}
fn entities_equal_ignoring_lsn(
    stored: &NativeEntitySnapshot,
    incoming: &NativeEntitySnapshot,
) -> bool {
    // LSN is the checkpoint stamp, not entity data. Slot, dimension, position
    // and payload are the semantic content; real updates always differ here.
    stored.identity == incoming.identity
        && stored.dimension == incoming.dimension
        && stored.position == incoming.position
        && stored.generated_slot == incoming.generated_slot
        && stored.payload == incoming.payload
}

/// Apply one checkpoint's entity changes: upserts (a payload) and explicit
/// tombstones (no payload). Rows the owner did not present stay as stored; the
/// owner presents every row whose image may have changed (ADR 0020). A
/// tombstone is final except for `released` identities, which this checkpoint
/// takes out of transit custody (ADR 0023).
fn write_entities<E: std::borrow::Borrow<NativeEntitySnapshot>>(
    tx: &redb::WriteTransaction,
    snapshots: impl IntoIterator<Item = Result<E, NativeError>>,
    tick: u64,
    released: &BTreeSet<[u8; 16]>,
    io: &mut NativeCheckpointIo,
) -> Result<(), NativeError> {
    let mut entities = db(tx.open_table(state::ENTITIES))?;
    let mut slots = db(tx.open_table(state::INITIALIZED))?;
    let mut applied = db(tx.open_table(state::ENTITY_LSN))?;
    let mut seen = BTreeSet::new();
    let mut wires = BTreeSet::new();
    for entity in snapshots {
        let entity = entity?;
        io.entities_visited += 1;
        let entity = entity.borrow();
        if !seen.insert(entity.identity) || entity.dimension > 2 || entity.journal_lsn > tick {
            return Err(failure(
                "entities",
                "duplicate identity, unknown dimension or future tick",
            ));
        }
        if entity.payload.is_none() {
            write_tombstone(&mut entities, &mut applied, entity.identity, tick, io)?;
            continue;
        }
        if let Some(Tag::Compound(fields)) = &entity.payload
            && let Some((_, Tag::Int(wire))) =
                fields.iter().find(|(k, _)| k == "krasnokamen:WireId")
            && (*wire <= 0 || !wires.insert(*wire))
        {
            return Err(failure("entities", "duplicate or invalid WireId"));
        }
        if let Some(previous) = db(entities.get(entity.identity.as_slice()))? {
            let previous = state::decode(entity.identity, previous.value())?;
            if previous.journal_lsn > tick
                || previous.generated_slot != entity.generated_slot
                || (previous.payload.is_none()
                    && entity.payload.is_some()
                    && !released.contains(&entity.identity))
            {
                return Err(failure(
                    "entities",
                    "stale checkpoint, slot mutation or tombstone resurrection",
                ));
            }
            // Unchanged capture at a later global tick: retain stored bytes
            // and the prior LSN. Real updates differ in payload/slot/
            // dimension/position and always fall through to stamp the tick.
            if previous.journal_lsn <= tick && entities_equal_ignoring_lsn(&previous, entity) {
                // Slot row already claims this identity from the earlier write;
                // only verify it, never rewrite the same bytes.
                if let Some(slot) = entity.generated_slot
                    && db(slots.get(slot.as_slice()))?.is_none_or(|v| v.value() != entity.identity)
                {
                    return Err(failure("generated_slots", "slot identity conflict"));
                }
                continue;
            }
        }
        if let Some(slot) = entity.generated_slot {
            if db(slots.get(slot.as_slice()))?.is_some_and(|v| v.value() != entity.identity) {
                return Err(failure("generated_slots", "slot identity conflict"));
            }
            db(slots.insert(slot.as_slice(), entity.identity.as_slice()))?;
        }
        let bytes = state::encode_at_lsn(entity, tick)?;
        db(entities.insert(entity.identity.as_slice(), bytes.as_slice()))?;
        db(applied.insert(entity.identity.as_slice(), tick))?;
        io.rewritten_entities += 1;
        io.entity_payload_bytes += bytes.len() as u64;
    }
    Ok(())
}
/// Delete a stored live row: keep its dimension, chunk and generated slot (slots
/// never reset) and stamp the tick. With no stored live row there is nothing to
/// delete, so an entity born and removed between checkpoints never reaches disk.
fn write_tombstone(
    entities: &mut redb::Table<'_, &'static [u8], &'static [u8]>,
    applied: &mut redb::Table<'_, &'static [u8], u64>,
    identity: [u8; 16],
    tick: u64,
    io: &mut NativeCheckpointIo,
) -> Result<(), NativeError> {
    let Some(stored) = db(entities.get(identity.as_slice()))? else {
        return Ok(());
    };
    let mut previous = state::decode(identity, stored.value())?;
    drop(stored);
    if previous.journal_lsn > tick {
        return Err(failure("entities", "future stored entity"));
    }
    if previous.payload.is_none() {
        return Ok(());
    }
    previous.payload = None;
    previous.journal_lsn = tick;
    let bytes = state::encode(&previous)?;
    db(entities.insert(identity.as_slice(), bytes.as_slice()))?;
    db(applied.insert(identity.as_slice(), tick))?;
    io.rewritten_entities += 1;
    io.entity_payload_bytes += bytes.len() as u64;
    Ok(())
}
/// Header identity and the two immutable generation payloads of a native world.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NativeGenerationContract {
    pub identity: [u8; 32],
    pub generation: Vec<u8>,
    pub dimensions: Vec<u8>,
}
fn identity_from_transaction(tx: &redb::ReadTransaction) -> Result<[u8; 32], NativeError> {
    let header = db(tx.open_table(super::HEADER))?;
    let stored = db(header.get("identity"))?.ok_or_else(|| failure("world/identity", "missing"))?;
    stored
        .value()
        .try_into()
        .map_err(|_| failure("world/identity", "invalid length"))
}

impl NativeStore {
    /// Offline operator path: the stored header identity of a stopped world,
    /// without validating it against any configuration.
    pub fn read_identity(path: &std::path::Path) -> Result<[u8; 32], NativeError> {
        let database = super::read_only_database(path, super::DB_CACHE_BYTES)?;
        identity_from_transaction(&db(database.begin_read())?)
    }

    /// Read the identity for an offline update under the world directory lease.
    /// A clean database is read-only; only a database requiring redb recovery is
    /// opened writable. Recovery can change bytes even if the update is refused.
    pub fn read_identity_for_update(path: &std::path::Path) -> Result<[u8; 32], NativeError> {
        match super::database_builder(super::DB_CACHE_BYTES).open_read_only(path) {
            Ok(database) => identity_from_transaction(&db(database.begin_read())?),
            Err(redb::DatabaseError::RepairAborted) => {
                Self::open_learning_identity(path, super::DB_CACHE_BYTES).map(|(_, id)| id)
            }
            Err(error) => Err(NativeError::Database(error.into())),
        }
    }

    /// Offline operator path: replace the header identity and the immutable
    /// generation/dimensions payloads in one durable transaction, only when the
    /// stored contract is byte-for-byte `from`. Record versions and capture ticks
    /// are kept; chunks, entities and gameplay state are untouched. `from == to`
    /// verifies and writes nothing. Requires exclusive access to the database file.
    pub fn replace_generation_contract(
        path: &std::path::Path,
        from: &NativeGenerationContract,
        to: &NativeGenerationContract,
    ) -> Result<(), NativeError> {
        let (store, _) = Self::open_learning_identity(path, super::DB_CACHE_BYTES)?;
        let tx = super::begin_write(&store.database, redb::Durability::Immediate)?;
        {
            let mut header = db(tx.open_table(super::HEADER))?;
            if db(header.get("identity"))?.is_none_or(|v| v.value() != from.identity) {
                return Err(failure(
                    "world/identity",
                    "does not match the expected contract",
                ));
            }
            let mut global = db(tx.open_table(GLOBAL))?;
            let mut replacements = Vec::new();
            for (key, old, new) in [
                ("generation", &from.generation, &to.generation),
                ("dimensions", &from.dimensions, &to.dimensions),
            ] {
                let stored = db(global.get(key))?
                    .map(|record| decode(record.value()))
                    .transpose()?
                    .ok_or_else(|| failure(key, "missing"))?;
                if stored.payload != *old {
                    return Err(failure(key, "does not match the expected contract"));
                }
                replacements.push((
                    key,
                    encode(&NativeDomainRecord {
                        payload: new.clone(),
                        ..stored
                    })?,
                ));
            }
            if from == to {
                return Ok(());
            }
            for (key, bytes) in replacements {
                db(global.insert(key, bytes.as_slice()))?;
            }
            db(header.insert("identity", to.identity.as_slice()))?;
        }
        db(tx.commit())
    }
}

impl NativeStore {
    /// Install geometry in an unpublished converter staging DB before bulk imports,
    /// or in a new world before its initial checkpoint. This does not constitute a
    /// recoverable world checkpoint. Installing the identical descriptor again is
    /// allowed until a checkpoint commits: a first start that stopped before its
    /// initial checkpoint repeats this step.
    pub fn initialize_dimensions(&self, record: &NativeDomainRecord) -> Result<(), NativeError> {
        geometry(record, 0)?;
        if record.captured_tick != 0 {
            return Err(failure(
                "dimensions",
                "initial descriptor must have tick zero",
            ));
        }
        let bytes = encode(record)?;
        let tx = super::begin_write(&self.database, redb::Durability::Immediate)?;
        {
            let mut global = db(tx.open_table(GLOBAL))?;
            if db(global.get("checkpoint"))?.is_some() {
                return Err(failure("dimensions", "descriptor already initialized"));
            }
            let installed = db(global.get("dimensions"))?.map(|record| record.value().to_vec());
            if installed
                .as_ref()
                .is_some_and(|installed| *installed != bytes)
            {
                return Err(failure("dimensions", "descriptor already initialized"));
            }
            for definition in [super::IMPORTED, super::METADATA, super::OVERLAYS] {
                if db(db(tx.open_table(definition))?.len())? != 0 {
                    return Err(failure(
                        "dimensions",
                        "cannot install geometry over stored chunks",
                    ));
                }
            }
            if db(db(tx.open_table(super::APPLIED))?.len())? != 0 {
                return Err(failure(
                    "dimensions",
                    "cannot install geometry over gameplay",
                ));
            }
            if installed.is_none() {
                db(global.insert("dimensions", bytes.as_slice()))?;
            }
        }
        db(tx.commit())
    }

    /// Whether any checkpoint has committed to this store.
    pub fn has_checkpoint(&self) -> Result<bool, NativeError> {
        let tx = db(self.database.begin_read())?;
        let global = db(tx.open_table(GLOBAL))?;
        Ok(db(global.get("checkpoint"))?.is_some())
    }

    /// Tick of the committed checkpoint row, if any, without decoding the
    /// manifest. This is the tick the checkpoint marker witnesses.
    pub fn checkpoint_tick(&self) -> Result<Option<u64>, NativeError> {
        tick_from(&db(self.database.begin_read())?)
    }

    /// Offline operator path: the store id and committed checkpoint tick of a
    /// stopped world, without validating the store against a configuration.
    /// Used to check a restored or copied world against its checkpoint marker.
    /// A clean database is read-only; a copy that redb would repair on first
    /// serve (a hot backup of a live store, an unclean stop) is opened
    /// writable, exactly as recovery will, because only then is its committed
    /// tick readable. Nothing but redb's own repair bytes changes.
    pub fn read_marker_fields(
        path: &std::path::Path,
    ) -> Result<([u8; 16], Option<u64>), NativeError> {
        let read = |database: &redb::ReadOnlyDatabase| -> Result<_, NativeError> {
            marker_fields_from(&db(database.begin_read())?)
        };
        match super::read_only_database(path, super::DB_CACHE_BYTES) {
            Ok(database) => read(&database),
            Err(NativeError::Source(_)) => {
                let (store, _) = Self::open_learning_identity(path, super::DB_CACHE_BYTES)?;
                marker_fields_from(&db(store.database.begin_read())?)
            }
            Err(error) => Err(error),
        }
    }

    pub fn commit_checkpoint(
        &self,
        image: NativeCheckpoint<'_>,
        blocks: &BlockRegistry,
        items: &ItemRegistry,
    ) -> Result<(), NativeError> {
        let entities = image.entities.iter().map(Ok);
        self.commit_checkpoint_iter(
            NativeCheckpoint {
                entities: &[],
                ..image
            },
            entities,
            blocks,
            items,
        )
    }

    /// Commit lazily encoded entity after-images in the same atomic transaction.
    /// `image.entities` must be empty; `entities` holds the owner's upserts and
    /// explicit tombstones (no payload); unlisted stored rows are unchanged.
    /// An encoding or validation error aborts every domain, just as for a slice.
    pub fn commit_checkpoint_iter<E: std::borrow::Borrow<NativeEntitySnapshot>>(
        &self,
        image: NativeCheckpoint<'_>,
        entities: impl IntoIterator<Item = Result<E, NativeError>>,
        blocks: &BlockRegistry,
        items: &ItemRegistry,
    ) -> Result<(), NativeError> {
        let chunks = image.chunks;
        self.commit_checkpoint_stream(
            NativeCheckpoint {
                chunks: &[],
                ..image
            },
            |write| {
                for snapshot in chunks {
                    write(NativeChunkSnapshot {
                        dimension: snapshot.dimension,
                        base: snapshot.base,
                        effective: snapshot.effective,
                        dirty_sections: snapshot.dirty_sections,
                    })?;
                }
                Ok(())
            },
            entities,
            blocks,
            items,
        )
        .map(|_| ())
    }

    /// Resolve chunk pairs lazily inside the same atomic checkpoint transaction.
    /// Neither slice may be supplied alongside its stream. Chunk references are
    /// consumed before the producer prepares the next owned baseline/image.
    pub fn commit_checkpoint_stream<E: std::borrow::Borrow<NativeEntitySnapshot>>(
        &self,
        image: NativeCheckpoint<'_>,
        write_chunks: impl FnOnce(
            &mut dyn FnMut(NativeChunkSnapshot<'_>) -> Result<(), NativeError>,
        ) -> Result<(), NativeError>,
        entities: impl IntoIterator<Item = Result<E, NativeError>>,
        blocks: &BlockRegistry,
        items: &ItemRegistry,
    ) -> Result<NativeCheckpointIo, NativeError> {
        if !image.chunks.is_empty() {
            return Err(failure(
                "chunks",
                "streaming checkpoint also supplied a slice",
            ));
        }
        if !image.entities.is_empty() {
            return Err(failure(
                "entities",
                "streaming checkpoint also supplied a slice",
            ));
        }
        let mut manifest = validate_globals(image.globals, image.tick, &self.identity)?;
        let tx = super::begin_write(&self.database, redb::Durability::Immediate)?;
        let mut released = BTreeSet::new();
        {
            let mut global = db(tx.open_table(GLOBAL))?;
            let previous = db(global.get("checkpoint"))?
                .map(|r| decode(r.value()))
                .transpose()?;
            if image.previous_tick > image.tick
                || previous.as_ref().is_some_and(|r| {
                    r.captured_tick != image.previous_tick || image.tick < r.captured_tick
                })
                || (previous.is_none() && image.previous_tick != 0)
                || (previous.is_some() && image.tick == 0)
            {
                return Err(failure(
                    "checkpoint",
                    "stale previous tick or non-creation zero",
                ));
            }
            if let Some(previous) = &previous {
                let previous = json("checkpoint", previous)?;
                validate_manifest(&previous, image.previous_tick)?;
                let old = previous["players"]
                    .as_object()
                    .ok_or_else(|| failure("checkpoint/players", "invalid previous map"))?;
                let current = manifest["players"].as_object_mut().expect("validated map");
                for (uuid, tick) in old {
                    current.entry(uuid.clone()).or_insert_with(|| tick.clone());
                }
            }
            for player in image.players {
                let uuid = uuid::Uuid::from_bytes(player.uuid).to_string();
                manifest["players"]
                    .as_object_mut()
                    .expect("validated map")
                    .insert(uuid, Value::from(player.record.captured_tick));
            }
            for immutable in ["generation", "dimensions"] {
                if let Some(old) = db(global.get(immutable))?
                    && decode(old.value())?.payload != image.globals[immutable].payload
                {
                    return Err(failure(immutable, "immutable descriptor changed"));
                }
            }
            // Settlement and transit rows are one row per record and complete per
            // image: a stored row the image omits was deleted by its owner.
            // Leaving it would keep an older capture tick that the next read
            // refuses. Members of a stored transit row that no incoming row
            // holds leave transit custody.
            let mut omitted = Vec::new();
            for row in db(global.iter())? {
                let (key, bytes) = db(row)?;
                let key = key.value();
                if key.starts_with("transit/") {
                    released.extend(transit_members(key, &decode(bytes.value())?)?);
                }
                if (key.starts_with("settlement/")
                    || key.starts_with("transit/")
                    || key.starts_with("hydro/")
                    || key.starts_with("fluid_ticks/"))
                    && !image.globals.contains_key(key)
                {
                    omitted.push(key.to_owned());
                }
            }
            for (key, record) in image
                .globals
                .range("transit/".to_owned().."transit0".to_owned())
            {
                for member in transit_members(key, record)? {
                    released.remove(&member);
                }
            }
            for key in &omitted {
                db(global.remove(key.as_str()))?;
            }
            for (key, record) in image.globals {
                let bytes = if key == "checkpoint" {
                    let payload =
                        serde_json::to_vec(&manifest).map_err(|e| failure("checkpoint", e))?;
                    encode(&NativeDomainRecord {
                        version: record.version,
                        captured_tick: record.captured_tick,
                        payload,
                    })?
                } else {
                    encode(record)?
                };
                if db(global.get(key.as_str()))?.is_none_or(|old| old.value() != bytes.as_slice()) {
                    db(global.insert(key.as_str(), bytes.as_slice()))?;
                }
            }
        }
        #[cfg(test)]
        drill_tests::checkpoint_stage("globals");
        let mut io = NativeCheckpointIo::default();
        let mut keys = BTreeSet::new();
        let chunks_started = std::time::Instant::now();
        write_chunks(&mut |snapshot| {
            let key = super::chunk_key(snapshot.dimension, snapshot.base.pos);
            if !keys.insert(key) || snapshot.effective.world_journal_lsn() > image.tick {
                return Err(failure("chunks", "duplicate participant or future LSN"));
            }
            check_write_geometry(&tx, snapshot.dimension, snapshot.base)?;
            let base_written = super::ensure_baseline(
                &tx,
                snapshot.dimension,
                snapshot.base,
                blocks,
                items,
                || {
                    super::chunk_covered(
                        &key,
                        &db(tx.open_table(super::APPLIED))?,
                        &db(tx.open_table(super::METADATA))?,
                        &db(tx.open_table(super::OVERLAYS))?,
                    )
                },
            )?;
            if let Some(bytes) = base_written {
                io.chunk_payload_bytes += bytes as u64;
            }
            let written = super::write_snapshots(
                &tx,
                std::slice::from_ref(&snapshot),
                blocks,
                items,
                SnapshotCommit::WorldCheckpoint(image.tick),
                None,
                Some(&mut io),
            )?;
            if base_written.is_some() && written == 0 {
                io.rewritten_chunks += 1;
            }
            Ok(())
        })?;
        io.chunk_micros = micros(chunks_started);
        #[cfg(test)]
        drill_tests::checkpoint_stage("chunks");
        let entities_started = std::time::Instant::now();
        write_entities(&tx, entities, image.tick, &released, &mut io)?;
        io.entity_micros = micros(entities_started);
        #[cfg(test)]
        drill_tests::checkpoint_stage("entities");
        {
            let mut table = db(tx.open_table(PLAYERS))?;
            let mut seen = BTreeSet::new();
            for player in image.players {
                if !seen.insert(player.uuid) || player.record.captured_tick != image.tick {
                    return Err(failure("players", "duplicate UUID or capture mismatch"));
                }
                validate_player(&player.record, image.tick)?;
                let bytes = encode(&player.record)?;
                if db(table.get(player.uuid.as_slice()))?
                    .is_none_or(|old| old.value() != bytes.as_slice())
                {
                    db(table.insert(player.uuid.as_slice(), bytes.as_slice()))?;
                }
            }
            validate_player_map(&manifest, &table, image.tick)?;
        }
        #[cfg(test)]
        drill_tests::checkpoint_stage("players");
        let commit_started = std::time::Instant::now();
        db(tx.commit())?;
        #[cfg(test)]
        drill_tests::checkpoint_stage("committed");
        io.commit_micros = micros(commit_started);
        Ok(io)
    }
    pub fn read_checkpoint(&self) -> Result<NativeCheckpointImage, NativeError> {
        self.checkpoint_reader()?.read_checkpoint()
    }
    pub fn checkpoint_reader(&self) -> Result<NativeCheckpointReader, NativeError> {
        Ok(NativeCheckpointReader {
            tx: db(self.database.begin_read())?,
            store_uuid: self.store_uuid,
        })
    }
    pub fn read_chunk(
        &self,
        dimension: u32,
        position: ChunkPos,
        blocks: &BlockRegistry,
        items: &ItemRegistry,
        chest_loot: &ChestLootCatalog,
    ) -> Result<Option<Chunk>, NativeError> {
        self.checkpoint_reader()?
            .read_chunk(dimension, position, blocks, items, chest_loot)
    }
    pub fn visit_chunk_positions(
        &self,
        visit: impl FnMut(u32, ChunkPos) -> Result<(), NativeError>,
    ) -> Result<(), NativeError> {
        self.checkpoint_reader()?.visit_chunk_positions(visit)
    }
    pub fn fill_generated(
        &self,
        dimension: u32,
        chunks: &[Chunk],
        blocks: &BlockRegistry,
        items: &ItemRegistry,
    ) -> Result<(), NativeError> {
        let tx = super::begin_write(&self.database, redb::Durability::Immediate)?;
        let mut seen = BTreeSet::new();
        for chunk in chunks {
            check_write_geometry(&tx, dimension, chunk)?;
            if chunk.world_journal_lsn() != 0 {
                return Err(failure("generated", "baseline has gameplay LSN"));
            }
            let key = super::chunk_key(dimension, chunk.pos);
            if !seen.insert(key) {
                return Err(failure("generated", "duplicate participant"));
            }
            super::ensure_baseline(&tx, dimension, chunk, blocks, items, || {
                super::chunk_covered(
                    &key,
                    &db(tx.open_table(super::APPLIED))?,
                    &db(tx.open_table(super::METADATA))?,
                    &db(tx.open_table(super::OVERLAYS))?,
                )
            })?;
        }
        db(tx.commit())
    }
}
fn validate_player_map(
    manifest: &Value,
    table: &impl ReadableTable<&'static [u8], &'static [u8]>,
    tick: u64,
) -> Result<(), NativeError> {
    let map = manifest["players"]
        .as_object()
        .ok_or_else(|| failure("checkpoint/players", "invalid map"))?;
    let mut expected = BTreeMap::new();
    for (key, value) in map {
        let uuid = uuid::Uuid::parse_str(key).map_err(|e| failure("checkpoint/players", e))?;
        let record_tick = value
            .as_u64()
            .filter(|v| *v <= tick)
            .ok_or_else(|| failure("checkpoint/players", "invalid record tick"))?;
        if expected.insert(*uuid.as_bytes(), record_tick).is_some() {
            return Err(failure("checkpoint/players", "duplicate UUID"));
        }
    }
    for row in db(table.iter())? {
        let (uuid, bytes) = db(row)?;
        let uuid: [u8; 16] = uuid
            .value()
            .try_into()
            .map_err(|_| failure("players", "invalid UUID key"))?;
        let record = decode(bytes.value())?;
        validate_player(&record, tick)?;
        if expected.remove(&uuid) != Some(record.captured_tick) {
            return Err(failure(
                "checkpoint/players",
                "record map mismatch (offline records must be retained)",
            ));
        }
    }
    if !expected.is_empty() {
        return Err(failure("checkpoint/players", "missing record"));
    }
    Ok(())
}

/// One pinned read image for offline conversion; all reads share this transaction.
pub struct NativeCheckpointReader {
    pub(super) tx: redb::ReadTransaction,
    /// The store's immutable id, so a reader can bind the WAL it replays to the
    /// store it read (Books R4-P3).
    store_uuid: [u8; 16],
}

impl NativeCheckpointReader {
    /// The immutable id of the store this reader was opened on.
    #[must_use]
    pub fn store_uuid(&self) -> [u8; 16] {
        self.store_uuid
    }
}

impl NativeReadOnlyStore {
    pub fn checkpoint_reader(&self) -> Result<NativeCheckpointReader, NativeError> {
        let (store_uuid, _) = self.marker_fields()?;
        Ok(NativeCheckpointReader {
            tx: db(self.database.begin_read())?,
            store_uuid,
        })
    }
    pub fn read_checkpoint(&self) -> Result<NativeCheckpointImage, NativeError> {
        self.checkpoint_reader()?.read_checkpoint()
    }
    pub fn read_chunk(
        &self,
        dimension: u32,
        position: ChunkPos,
        blocks: &BlockRegistry,
        items: &ItemRegistry,
        chest_loot: &ChestLootCatalog,
    ) -> Result<Option<Chunk>, NativeError> {
        self.checkpoint_reader()?
            .read_chunk(dimension, position, blocks, items, chest_loot)
    }
    pub fn visit_chunk_positions(
        &self,
        visit: impl FnMut(u32, ChunkPos) -> Result<(), NativeError>,
    ) -> Result<(), NativeError> {
        self.checkpoint_reader()?.visit_chunk_positions(visit)
    }
}
impl NativeCheckpointReader {
    pub fn read_checkpoint(&self) -> Result<NativeCheckpointImage, NativeError> {
        let mut image = self.read_checkpoint_metadata()?;
        self.visit_entities(|entity| {
            image.entities.push(entity);
            Ok(())
        })?;
        Ok(image)
    }

    /// Read world metadata and players without materializing the entity table.
    /// Recovery must also visit every entity before admitting the world.
    pub fn read_checkpoint_metadata(&self) -> Result<NativeCheckpointImage, NativeError> {
        let table = db(self.tx.open_table(GLOBAL))?;
        let mut globals = BTreeMap::new();
        for row in db(table.iter())? {
            let (key, bytes) = db(row)?;
            globals.insert(key.value().to_owned(), decode(bytes.value())?);
        }
        let tick = globals
            .get("checkpoint")
            .ok_or_else(|| failure("global/checkpoint", "missing"))?
            .captured_tick;
        let header = db(self.tx.open_table(super::HEADER))?;
        let identity =
            db(header.get("identity"))?.ok_or_else(|| failure("world/identity", "missing"))?;
        let manifest = validate_globals(&globals, tick, identity.value())?;
        let table = db(self.tx.open_table(PLAYERS))?;
        validate_player_map(&manifest, &table, tick)?;
        let mut players = Vec::new();
        for row in db(table.iter())? {
            let (uuid, bytes) = db(row)?;
            players.push(NativePlayerSnapshot {
                uuid: uuid
                    .value()
                    .try_into()
                    .map_err(|_| failure("players", "invalid UUID"))?,
                record: decode(bytes.value())?,
            });
        }
        Ok(NativeCheckpointImage {
            tick,
            globals,
            players,
            entities: Vec::new(),
        })
    }

    /// Validate and deliver each entity once from this pinned transaction.
    /// Participant/slot and reverse-slot checks are identical to read_checkpoint.
    pub fn visit_entities(
        &self,
        mut visit: impl FnMut(NativeEntitySnapshot) -> Result<(), NativeError>,
    ) -> Result<(), NativeError> {
        let global = db(self.tx.open_table(GLOBAL))?;
        let checkpoint =
            db(global.get("checkpoint"))?.ok_or_else(|| failure("global/checkpoint", "missing"))?;
        let tick = decode(checkpoint.value())?.captured_tick;
        let table = db(self.tx.open_table(state::ENTITIES))?;
        let applied = db(self.tx.open_table(state::ENTITY_LSN))?;
        let slots = db(self.tx.open_table(state::INITIALIZED))?;
        for row in db(table.iter())? {
            let (uuid, bytes) = db(row)?;
            let uuid: [u8; 16] = uuid
                .value()
                .try_into()
                .map_err(|_| failure("entities", "invalid UUID"))?;
            let entity = state::decode(uuid, bytes.value())?;
            if entity.journal_lsn > tick
                || entity.dimension > 2
                || db(applied.get(uuid.as_slice()))?.is_none_or(|v| v.value() != entity.journal_lsn)
            {
                return Err(failure("entities", "LSN/index mismatch"));
            }
            if let Some(slot) = entity.generated_slot
                && db(slots.get(slot.as_slice()))?.is_none_or(|v| v.value() != uuid)
            {
                return Err(failure("entities", "slot mismatch"));
            }
            visit(entity)?;
        }
        for row in db(slots.iter())? {
            let (slot, id) = db(row)?;
            let record = db(table.get(id.value()))?
                .ok_or_else(|| failure("generated_slots", "orphan index"))?;
            let id = id
                .value()
                .try_into()
                .map_err(|_| failure("generated_slots", "invalid UUID"))?;
            if state::decode(id, record.value())?
                .generated_slot
                .as_ref()
                .map(|v| v.as_slice())
                != Some(slot.value())
            {
                return Err(failure("generated_slots", "reverse index mismatch"));
            }
        }
        Ok(())
    }
    pub fn read_chunk(
        &self,
        dimension: u32,
        position: ChunkPos,
        blocks: &BlockRegistry,
        items: &ItemRegistry,
        chest_loot: &ChestLootCatalog,
    ) -> Result<Option<Chunk>, NativeError> {
        let geometry = read_geometry(&self.tx, dimension)?;
        let key = super::chunk_key(dimension, position);
        let imported = db(self.tx.open_table(super::IMPORTED))?;
        let base = if let Some(bytes) = db(imported.get(key.as_slice()))? {
            let root = codec::decode(bytes.value())?;
            let mut chunk = crate::anvil::chunk_nbt::chunk_from_nbt_with_items_at_position_at_tick(
                &root,
                position,
                blocks,
                Some(items),
                chest_loot,
                geometry,
                0,
            )?;
            super::ticks::restore(&root, &mut chunk, blocks)?;
            chunk
        } else {
            if super::read_chunk_covered(&self.tx, &key)? {
                return Err(super::missing_baseline(dimension, position));
            }
            return Ok(None);
        };
        if base.pos != position {
            return Err(failure("chunk", "baseline position mismatch"));
        }
        super::compose(&self.tx, dimension, &base, blocks, items, chest_loot).map(Some)
    }
    pub fn visit_chunk_positions(
        &self,
        mut visit: impl FnMut(u32, ChunkPos) -> Result<(), NativeError>,
    ) -> Result<(), NativeError> {
        let mut keys = BTreeSet::new();
        for definition in [super::IMPORTED, super::METADATA, super::OVERLAYS] {
            let table = db(self.tx.open_table(definition))?;
            for row in db(table.iter())? {
                let (key, _) = db(row)?;
                let key = key.value();
                if key.len() != 12 && key.len() != 16 {
                    return Err(failure("chunk", "invalid key"));
                }
                keys.insert(<[u8; 12]>::try_from(&key[..12]).expect("checked"));
            }
        }
        for row in db(db(self.tx.open_table(super::APPLIED))?.iter())? {
            let (key, _) = db(row)?;
            keys.insert(
                key.value()
                    .try_into()
                    .map_err(|_| failure("applied_lsn", "invalid key"))?,
            );
        }
        for key in keys {
            let dimension = u32::from_be_bytes(key[..4].try_into().expect("fixed key"));
            read_geometry(&self.tx, dimension)?;
            let x =
                (u32::from_be_bytes(key[4..8].try_into().expect("fixed key")) ^ 0x8000_0000) as i32;
            let z =
                (u32::from_be_bytes(key[8..].try_into().expect("fixed key")) ^ 0x8000_0000) as i32;
            visit(dimension, ChunkPos { x, z })?;
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "checkpoint_drill_tests.rs"]
mod drill_tests;
