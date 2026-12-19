//! Native runtime admission, pinned recovery, and converter codec bridge.
use crate::dimensions::Dimension;
use crate::journal::{CheckpointManifest, Replay};
use crate::{CoreConfig, CoreError};
use mc_nbt::Tag;
use mc_world::native::{
    NativeCheckpointImage, NativeCheckpointReader, NativeDomainRecord, NativeReadOnlyStore,
};
use std::collections::BTreeMap;
use std::sync::Arc;

/// Format projected NBT exactly as the native `/data` command does.
pub fn format_census_tag(tag: &Tag) -> String {
    mc_command_nbt_path::snbt(tag)
}

/// Anvil import keeps vanilla tolerance for `variant`: the game ignores a
/// malformed or unknown value and keeps the species default, so the importer
/// drops such a field and never stores it. (The native hydrate also tolerates
/// an unknown entry, for records an older importer stored; it fails closed on
/// a malformed one.)
pub fn drop_ignored_variant(record: &mut mc_data::entity_nbt::VanillaEntity) {
    if crate::core::variant_from_vanilla_entity(record).is_err() {
        record.extra_fields.retain(|(key, _)| key != "variant");
    }
}

/// Hydrate one native entity compound without filesystem access.
pub fn hydrate_entity(
    registry: &crate::registry::CoreRegistry,
    base: &mut crate::journal::Replay,
    payload: &mc_nbt::Tag,
    manifest_tick: u64,
) -> Result<(), CoreError> {
    let mc_nbt::Tag::Compound(fields) = payload else {
        return Err(CoreError::Storage(
            "native entity: expected compound".into(),
        ));
    };
    mc_world::anvil::validate_shared_fields(fields)
        .map_err(|error| CoreError::Storage(format!("native entity: {error}")))?;
    let empty = mc_data::entity_nbt::VanillaEntity {
        id: String::new(),
        uuid: uuid::Uuid::nil(),
        pos: [0.0; 3],
        motion: [0.0; 3],
        yaw: 0.0,
        pitch: 0.0,
        on_ground: false,
        health: 20.0,
        age: 0,
        breed_cooldown: 0,
        pickup_delay: 0,
        item: None,
        experience_orb: None,
        sheep_wool: None,
        active_effects: Vec::new(),
        absorption_amount: 0.0,
        wire_id: 0,
        extra_fields: Vec::new(),
    };
    let record = mc_data::entity_nbt::entity_from_fields(&registry.items, empty, fields).map_err(
        |error| {
            use mc_data::item_nbt::ItemNbtError;
            let field = match &error {
                ItemNbtError::InvalidId(_) | ItemNbtError::UnknownItem(_) => "Item.id",
                ItemNbtError::InvalidEnchantment(_) => "Item.components.minecraft:enchantments",
                ItemNbtError::InvalidComponent(_) => "Item.components",
            };
            CoreError::Storage(format!("native entity {field}: {error}"))
        },
    )?;
    let invalid =
        |reason: String| CoreError::Storage(format!("native entity {}: {reason}", record.uuid));
    let type_id = registry
        .entity_type_id(&record.id)
        .ok_or_else(|| invalid("unknown type".into()))?;
    let wire_id = record.wire_id;
    if wire_id <= 0 || base.entities.contains_key(&wire_id) {
        return Err(invalid(format!("invalid or duplicate WireId {wire_id}")));
    }
    use crate::core::{appearance_from_vanilla_entity, velocity_from_vanilla_motion};
    if record
        .pos
        .iter()
        .chain(record.motion.iter())
        .any(|value| !value.is_finite())
        || !record.yaw.is_finite()
        || !record.pitch.is_finite()
        || !record.health.is_finite()
    {
        return Err(invalid(
            "non-finite position, motion, rotation or health".into(),
        ));
    }
    let projectile = if crate::projectiles::ProjectileKind::from_name(&record.id).is_some() {
        Some(Box::new(
            crate::projectiles::persistence::from_entity(&record, &registry.items)
                .map_err(invalid)?,
        ))
    } else {
        None
    };
    if projectile
        .as_ref()
        .is_some_and(|projectile| projectile.grounded_at_age.is_some())
        && !record
            .extra_fields
            .iter()
            .any(|(name, value)| name == "krasnokamen:LifetimeAge" && matches!(value, Tag::Long(_)))
    {
        return Err(invalid(
            "anchored projectile requires krasnokamen:LifetimeAge long".into(),
        ));
    }
    let ageable = registry.blueprint(type_id).is_some_and(|blueprint| {
        blueprint
            .goals
            .iter()
            .any(|goal| goal.kind == mc_blueprint::GoalKind::Breed)
    });
    let mut appearance = appearance_from_vanilla_entity(&record);
    crate::core::native_variant(&record, &mut appearance).map_err(invalid)?;
    crate::end_fight::native_appearance(&record, &mut appearance).map_err(invalid)?;
    crate::item_frame::native_appearance(&record, &mut appearance)?;
    crate::painting::native_appearance(&record, &mut appearance, registry)?;
    if let Some(fight) = &mut base.end_fight {
        crate::end_fight::hydrate_native_entity(fight, &record).map_err(invalid)?;
    }
    appearance.equipment =
        crate::entity_loot::equipment_from_fields(&registry.items, &record.extra_fields)?.into();
    let native_state = crate::journal::EntityStateImage::from_record(registry, &record)
        .map_err(|err| invalid(err.to_string()))?;
    appearance.baby |= native_state.entity_life.child_ticks != 0;
    appearance.shared_flags |= u8::from(native_state.burn_ticks != 0);
    base.entities.insert(
        wire_id,
        crate::journal::ReplayEntity {
            uuid: record.uuid.to_string(),
            type_id,
            pos: record.pos,
            vel: velocity_from_vanilla_motion(record.motion),
            yaw: record.yaw,
            pitch: record.pitch,
            ground: record.on_ground,
            health: record.health,
            alive: true,
            age: native_state.age,
            breed_cooldown: record
                .breed_cooldown
                .max(if ageable { record.age.max(0) } else { 0 })
                as u32,
            pickup_delay: record.pickup_delay as u32,
            item: record.item.clone(),
            appearance,
            active_effects: crate::journal::active_effects_from_nbt(
                &record.active_effects,
                record.absorption_amount,
            ),
            villager: if matches!(
                record.id.as_str(),
                "minecraft:villager" | "minecraft:zombie_villager" | "minecraft:wandering_trader"
            ) {
                let mut state = crate::villager::persistence::villager_from_fields(
                    &registry.items,
                    &record.extra_fields,
                    manifest_tick,
                )
                .map_err(|err| CoreError::Storage(format!("villager {}: {err}", record.uuid)))?;
                state.wandering = record.id == "minecraft:wandering_trader";
                if record.id.as_str() == "minecraft:zombie_villager"
                    && state.conversion_time.is_none()
                {
                    state.conversion_time = Some(-1);
                }
                Some(Box::new(state))
            } else {
                None
            },
            state: native_state,
            projectile,
            tick: manifest_tick,
        },
    );
    Ok(())
}

pub fn native_identity(config: &CoreConfig) -> [u8; 32] {
    native_identity_at(config, mc_worldgen::WORLDGEN_REVISION)
}

/// Identity of `config` under an explicit generator revision (the offline
/// worldgen upgrade needs the stored one).
pub fn native_identity_at(config: &CoreConfig, revision: u32) -> [u8; 32] {
    // Fixed 16-byte format tag, followed by seed and generator revision (BE).
    let mut identity = [0; 32];
    const TAG: [u8; 16] = *b"KrasnoV2Native\0\0";
    identity[..16].copy_from_slice(&TAG);
    identity[16..24].copy_from_slice(&config.seed.to_be_bytes());
    identity[24..].copy_from_slice(&u64::from(revision).to_be_bytes());
    identity
}

pub fn dimension_id(dimension: Dimension) -> u32 {
    match dimension {
        Dimension::Overworld => 0,
        Dimension::Nether => 1,
        Dimension::End => 2,
    }
}

/// The manifest format this build writes. `crates/mc-world/src/native/checkpoint.rs`
/// carries the same constant for readers that open a store without mc-core.
pub const MANIFEST_VERSION: u32 = 3;

/// Required manifest image versions. `manifest` versions the manifest schema
/// itself: it is the only gate against a binary opening a manifest it does not
/// understand, so any incompatible manifest change bumps it. There is no
/// converter; a manifest written under another version refuses startup.
pub fn domain_versions() -> BTreeMap<String, u32> {
    let mut versions: BTreeMap<String, u32> = [
        "climate",
        "gamerules",
        "block_ticks",
        "hydro",
        "claims",
        "tickets",
        "raids",
        "end_fight",
        "plugins",
        "plugin_startup",
    ]
    .into_iter()
    .map(|key| (key.into(), 1))
    .collect();
    versions.insert("manifest".into(), MANIFEST_VERSION);
    versions.insert("fluid_ticks".into(), mc_world::native::fluid_queue::VERSION);
    versions
}

pub fn record(tick: u64, payload: Vec<u8>) -> NativeDomainRecord {
    NativeDomainRecord {
        version: 1,
        captured_tick: tick,
        payload,
    }
}

pub fn tag_record(tick: u64, tag: &Tag) -> Result<NativeDomainRecord, CoreError> {
    let mut bytes = Vec::new();
    mc_nbt::write_named(&mut bytes, "", tag).map_err(|e| CoreError::Storage(e.to_string()))?;
    Ok(record(tick, bytes))
}

pub fn decode_tag(record: &NativeDomainRecord, key: &str) -> Result<Tag, CoreError> {
    let mut input = record.payload.as_slice();
    let (_, tag) = mc_nbt::read_named(&mut input)
        .map_err(|e| CoreError::Storage(format!("native {key}: {e}")))?;
    if !input.is_empty() || !matches!(tag, Tag::Compound(_)) {
        return Err(CoreError::Storage(format!(
            "native {key}: expected one complete NBT compound"
        )));
    }
    Ok(tag)
}

/// Resolve vanilla statistic names through the same registries gameplay uses.
pub fn statistics_from_json(
    value: serde_json::Value,
    registry: &crate::registry::CoreRegistry,
) -> Result<mc_data::statistics::PlayerStatistics, CoreError> {
    use mc_data::statistics::StatType;
    mc_data::statistics::PlayerStatistics::from_json(value, |kind, name| {
        let name = mc_data::Identifier::parse(name).ok()?;
        match kind {
            StatType::Mined => registry
                .blocks
                .block(&name)
                .and_then(|block| u32::try_from(block.raw_id).ok()),
            StatType::Killed | StatType::KilledBy => registry.entity_types.id_of(&name),
            StatType::Custom => None,
            _ => registry.items.id_of(&name),
        }
    })
    .map_err(CoreError::Storage)
}

pub fn statistics_to_json(
    statistics: &mc_data::statistics::PlayerStatistics,
    registry: &crate::registry::CoreRegistry,
) -> Result<serde_json::Value, CoreError> {
    use mc_data::statistics::StatType;
    statistics
        .to_json(|kind, id| {
            let name = match kind {
                StatType::Mined => {
                    // Global states are contiguous in block registration order.
                    // Find the block registry id without building another index.
                    let mut low = 0;
                    let mut high = registry.blocks.len();
                    let mut found = None;
                    while low < high {
                        let mid = low + (high - low) / 2;
                        let state = registry.blocks.by_id(mc_world::BlockStateId(mid as u32))?;
                        match i64::from(state.block.raw_id).cmp(&i64::from(id)) {
                            std::cmp::Ordering::Less => low = mid + 1,
                            std::cmp::Ordering::Greater => high = mid,
                            std::cmp::Ordering::Equal => {
                                found = Some(&state.block.id);
                                break;
                            }
                        }
                    }
                    found
                }
                StatType::Killed | StatType::KilledBy => registry.entity_types.name_of(id),
                StatType::Custom => None,
                _ => registry.items.name_of(id),
            }?;
            Some(name.as_str().to_owned())
        })
        .map_err(CoreError::Storage)
}

pub fn generation_records(
    config: &CoreConfig,
) -> Result<BTreeMap<String, NativeDomainRecord>, CoreError> {
    generation_records_at(config, mc_worldgen::WORLDGEN_REVISION)
}

pub fn generation_records_at(
    config: &CoreConfig,
    revision: u32,
) -> Result<BTreeMap<String, NativeDomainRecord>, CoreError> {
    let mut dimensions = serde_json::Map::new();
    for dimension in [Dimension::Overworld, Dimension::Nether, Dimension::End] {
        let geometry = dimension.geometry();
        dimensions.insert(dimension_id(dimension).to_string(), serde_json::json!({
            "name": dimension.name(), "min_y": geometry.min_y(), "height": geometry.height(),
            "generator": match dimension { Dimension::Overworld => "vanilla_like", Dimension::Nether => "nether", Dimension::End => "end" },
            "seed": config.seed, "revision": revision
        }));
    }
    let encode = |value: serde_json::Value| {
        serde_json::to_vec(&value).map_err(|e| CoreError::Storage(e.to_string()))
    };
    Ok(BTreeMap::from([
        (
            "dimensions".into(),
            record(0, encode(serde_json::Value::Object(dimensions.clone()))?),
        ),
        (
            "generation".into(),
            record(
                0,
                encode(
                    serde_json::json!({"identity": native_identity_at(config, revision), "base": {"seed": config.seed, "revision": revision}, "generators": dimensions}),
                )?,
            ),
        ),
    ]))
}

pub fn validate_manifest(manifest: &CheckpointManifest) -> Result<(), CoreError> {
    let mut expected_versions = domain_versions();
    if !manifest.domain_versions.contains_key("plugins")
        && !manifest.domain_versions.contains_key("plugin_startup")
    {
        expected_versions.remove("plugins");
        expected_versions.remove("plugin_startup");
    }
    if manifest.domain_versions != expected_versions {
        return Err(CoreError::Storage(
            "native checkpoint: unsupported required domain versions".into(),
        ));
    }
    if manifest.dimensions.len() != 2
        || !manifest.dimensions.contains_key(&Dimension::Nether)
        || !manifest.dimensions.contains_key(&Dimension::End)
    {
        return Err(CoreError::Storage(
            "native checkpoint: expected Nether and End child domains".into(),
        ));
    }
    for image in std::iter::once(manifest).chain(manifest.dimensions.values().map(|image| &**image))
    {
        if image.tick != manifest.tick
            || image.domain_versions != expected_versions
            || !image.dimensions.is_empty() && !std::ptr::eq(image, manifest)
        {
            return Err(CoreError::Storage(
                "native checkpoint: child tick, required versions or nesting mismatch".into(),
            ));
        }
        if image
            .world_spawn_rotation
            .iter()
            .any(|value| !value.is_finite())
        {
            return Err(CoreError::Storage(
                "native checkpoint: invalid spawn postimage".into(),
            ));
        }
        if image.tickets.iter().any(|(owner, (_, (tick, radius)))| {
            owner.is_empty()
                || *tick > manifest.tick
                || *radius < 0
                || owner.starts_with("krasnokamen:portal:")
        }) {
            return Err(CoreError::Storage(
                "native checkpoint: invalid durable ticket postimage".into(),
            ));
        }
        let mut inhabited = std::collections::BTreeSet::new();
        if image.inhabited_time.iter().any(|counter| {
            !counter.active
                || counter.tick != image.tick
                || counter.value < 0
                || !inhabited.insert(counter.chunk)
        }) {
            return Err(CoreError::Storage(
                "native checkpoint: invalid inhabited interval".into(),
            ));
        }

        let mut debt = std::collections::BTreeSet::new();
        if image
            .debt
            .iter()
            .any(|record| record.tick != image.tick || !debt.insert(record.chunk))
        {
            return Err(CoreError::Storage(
                "native checkpoint: invalid sim debt image".into(),
            ));
        }
        image.block_ticks.validate()?;
        image
            .fluid_ticks
            .validate()
            .map_err(|e| CoreError::Storage(e.to_string()))?;
        image.hydro.validate(image.tick)?;
        image.border.validate()?;
        if let Some(raids) = &image.raids {
            raids.validate()?;
        }
        if let Some(fight) = &image.end_fight {
            fight.validate().map_err(CoreError::Storage)?;
        }
    }
    Ok(())
}

/// Pure recovered images plus one pinned native reader; no owners or writes.
pub struct RecoveredWorld {
    pub registry: Arc<crate::registry::CoreRegistry>,
    pub config: CoreConfig,
    /// Pinned metadata/player images only; entities hydrate directly into `dimensions`.
    pub checkpoint: NativeCheckpointImage,
    pub manifest: CheckpointManifest,
    pub dimensions: BTreeMap<Dimension, Replay>,
    pub reader: NativeCheckpointReader,
}

impl RecoveredWorld {
    /// Validate historical WAL ancestry and build the selected serving generators.
    /// Scratch belongs to the converter's unpublished destination, never the source.
    pub fn selected_generators(
        &self,
        scratch: &std::path::Path,
    ) -> Result<BTreeMap<Dimension, Arc<dyn mc_world::ChunkGenerator>>, CoreError> {
        let (config, opened) = self.open_worldgen(scratch)?;
        Dimension::ALL
            .into_iter()
            .map(|dimension| {
                Ok((
                    dimension,
                    Self::selected_generator(&config, &opened, dimension)?,
                ))
            })
            .collect()
    }

    fn open_worldgen(
        &self,
        scratch: &std::path::Path,
    ) -> Result<(CoreConfig, crate::datapacks::worldgen::Opened), CoreError> {
        // The normal native level-metadata image owns the saved identity.
        // Adoption here is in memory only; offline export never rewrites it.
        let mut globals = self
            .checkpoint
            .globals
            .iter()
            .filter(|(key, _)| !key.starts_with("fluid_ticks/") && !key.starts_with("hydro/"))
            .map(|(key, record)| (key.clone(), record.clone()))
            .collect();
        let opened = crate::datapacks::worldgen::open(
            &self.config.world_dir.join("datapacks"),
            scratch,
            self.config.vanilla_data_dir.as_deref(),
            &self.dimensions,
            &mut globals,
            &self.reader,
            &self.registry,
        )?;
        let mut config = self.config.clone();
        config.vanilla_data_dir = opened.inputs.root().map(std::path::Path::to_path_buf);
        Ok((config, opened))
    }

    fn selected_generator(
        config: &CoreConfig,
        opened: &crate::datapacks::worldgen::Opened,
        dimension: Dimension,
    ) -> Result<Arc<dyn mc_world::ChunkGenerator>, CoreError> {
        let inputs = Some(&opened.inputs);
        let registry = &opened.registry;
        Ok(match dimension {
            Dimension::Overworld => Arc::new(crate::core::overworld_terrain_from(
                config, registry, inputs,
            )?),
            Dimension::Nether => Arc::new(crate::core::nether_terrain(config, registry, inputs)?),
            Dimension::End => Arc::new(crate::core::end_terrain(config, registry)?),
        })
    }
}

/// The registry a recovery runs on: content plus the plugin startup
/// contribution the configured deployment pins.
///
/// One function so offline recovery and backup verification cannot disagree
/// about which native types a world has — a copy verified under a bare registry
/// would refuse a world that serves perfectly.
pub fn recovery_registry(config: &CoreConfig) -> Result<crate::registry::CoreRegistry, CoreError> {
    let mut registry = crate::registry::CoreRegistry::load(config.vanilla_data_dir.as_deref())?;
    // Offline recovery resolves the same pinned native types as live startup.
    // No tick events are started and no guest command is applied.
    let runtime = crate::plugin::PluginRuntime::open(config)?;
    match &runtime {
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
    drop(runtime);
    Ok(registry)
}

pub fn recover_offline(config: &CoreConfig) -> Result<RecoveredWorld, CoreError> {
    let registry = Arc::new(recovery_registry(config)?);
    let path = config.world_dir.join("native/state.redb");
    if !path.is_file() {
        return Err(import_required(config));
    }
    let store =
        NativeReadOnlyStore::open_with_cache(&path, native_identity(config), 16 * 1024 * 1024)
            .map_err(|e| open_refusal(config, &path, e))?;
    // Books R4-P1: every offline reader (export, censuses, tools) refuses a store
    // that disagrees with its checkpoint marker before reading checkpoint or WAL;
    // nothing is rewritten here.
    store
        .verify_marker(&config.world_dir)
        .map_err(|e| CoreError::Storage(e.to_string()))?;
    let reader = store
        .checkpoint_reader()
        .map_err(|e| CoreError::Storage(e.to_string()))?;
    recover_with_reader(config, registry, reader)
}

pub fn import_required(config: &CoreConfig) -> CoreError {
    CoreError::Storage(format!(
        "{} has persisted history but no native checkpoint; use krasnokamen world import-anvil --source ANVIL --destination NATIVE --receipt JSON",
        config.world_dir.display()
    ))
}

/// Revision stored in `identity` when it is `config`'s identity at some other
/// generator revision, i.e. nothing but the worldgen revision differs.
pub fn revision_only_difference(config: &CoreConfig, identity: [u8; 32]) -> Option<u32> {
    let revision = u32::try_from(u64::from_be_bytes(identity[24..].try_into().ok()?)).ok()?;
    (native_identity_at(config, revision) == identity).then_some(revision)
}

/// Format tag of native stores written before the Krasnokamen rename (1.0.0-rc.5
/// and older). Their persisted ids changed with the rename and are not read.
const PRE_RENAME_TAG: [u8; 16] = *b"SolarisV2Native\0";

/// Refusal for a store that failed identity admission. A world that differs only
/// in an older worldgen revision gets the explicit operator path, a world from
/// before the rename gets its conversion path; everything else keeps the plain
/// storage refusal.
pub fn open_refusal(
    config: &CoreConfig,
    path: &std::path::Path,
    error: mc_world::native::NativeError,
) -> CoreError {
    let current = mc_worldgen::WORLDGEN_REVISION;
    if matches!(
        error,
        mc_world::native::NativeError::Invalid("identity mismatch")
    ) && let Ok(identity) = mc_world::native::NativeStore::read_identity(path)
        && let Some(stored) = revision_only_difference(config, identity)
        && stored < current
    {
        // Only offer the revision upgrade when it would lead to a world that opens.
        if let Err(unreadable) = stored_state_readable(config, path, stored) {
            return read_refusal(config, unreadable);
        }
        return CoreError::Storage(format!(
            "{error}: world was generated with worldgen revision {stored}, this build is \
             revision {current}; to keep it, stop the server and run `krasnokamen world \
             upgrade-worldgen --config <server.toml>` (existing chunks stay as generated, only \
             not-yet-generated chunks use revision {current}), or use a fresh world_dir"
        ));
    }
    if matches!(
        error,
        mc_world::native::NativeError::Invalid("identity mismatch")
    ) && mc_world::native::NativeStore::read_identity(path)
        .is_ok_and(|identity| identity[..16] == PRE_RENAME_TAG)
    {
        return CoreError::Storage(format!(
            "{error}: this world was written by a Solaris build from before the Krasnokamen \
             rename (1.0.0-rc.5 or older), whose storage ids this build does not read; keep \
             serving it with that build, or stop it, export it with that build's `world \
             export-anvil` (binary `solaris` in the release archive, `solaris-v2` from \
             source) and import the export with `krasnokamen world import-anvil` into a \
             directory that does not exist yet; blocks, containers, entities and players \
             carry over and the import renames the export's solaris:* fields to the names \
             this build reads, but plugin state, settlements and the block log are lost"
        ));
    }
    CoreError::Storage(error.to_string())
}

/// Whether the stored checkpoint of the world at `path`, recorded at worldgen
/// `revision`, is otherwise readable by this build. The offline worldgen upgrade and its
/// startup hint only make sense for such worlds; a revision rewrite cannot fix the rest.
pub fn stored_state_readable(
    config: &CoreConfig,
    path: &std::path::Path,
    revision: u32,
) -> Result<(), mc_world::native::NativeError> {
    NativeReadOnlyStore::open_with_cache(
        path,
        native_identity_at(config, revision),
        16 * 1024 * 1024,
    )?
    .checkpoint_reader()?
    .read_checkpoint_metadata()
    .map(drop)
}

/// Operator guidance for a world whose stored globals this build does not read: written
/// by an older Krasnokamen storage format, so the supported route is an Anvil round trip.
pub fn older_format_refusal(config: &CoreConfig) -> CoreError {
    let world = config.world_dir.display();
    CoreError::Storage(format!(
        "world {world} was written by an older Krasnokamen storage format that this build cannot \
         read (its native checkpoint lacks a domain this build requires); to keep it, with the \
         Krasnokamen binary that created it run `krasnokamen world export-anvil --config <server.toml> \
         --source {world} --destination <ANVIL_DIR> --receipt export.json`, then with this \
         binary run `krasnokamen world import-anvil --config <server.toml> --source <ANVIL_DIR> \
         --destination <NEW_WORLD_DIR> --receipt import.json`"
    ))
}

/// Storage error for a failed checkpoint read, with operator guidance where known.
pub(crate) fn read_refusal(config: &CoreConfig, error: mc_world::native::NativeError) -> CoreError {
    match error {
        mc_world::native::NativeError::GlobalDomains => older_format_refusal(config),
        error => CoreError::Storage(error.to_string()),
    }
}

/// Marker of [`require_checkpointed_tail`]'s refusal: the published WAL tail is
/// not covered by the store's checkpoint. Named so tests, docs and the operator
/// message cannot drift apart.
pub const UNCHECKPOINTED_TAIL: &str =
    "the last shutdown did not checkpoint the published journal tail";

/// The manifest a store publishes, without materialising chunks or entities.
pub fn published_manifest(
    config: &CoreConfig,
    reader: &NativeCheckpointReader,
) -> Result<CheckpointManifest, CoreError> {
    let checkpoint = reader
        .read_checkpoint_metadata()
        .map_err(|e| read_refusal(config, e))?;
    manifest_of(&checkpoint.globals)
}

/// Decode the checkpoint manifest from the store's `checkpoint` global record.
fn manifest_of(
    globals: &std::collections::BTreeMap<String, mc_world::native::NativeDomainRecord>,
) -> Result<CheckpointManifest, CoreError> {
    let record = globals
        .get("checkpoint")
        .ok_or_else(|| CoreError::Storage("native checkpoint: missing checkpoint record".into()))?;
    serde_json::from_slice(&record.payload)
        .map_err(|e| CoreError::Storage(format!("native checkpoint: {e}")))
}

/// Refuse a store whose published journal batches end above its checkpoint
/// manifest: the shutdown that should have folded them in did not publish.
///
/// The scan reads batch names only, which is enough right after a successful
/// [`Core::open`](crate::core::Core::open): recovery already refused gaps, torn
/// frames and batches it could not replay (`crate::journal`), so a surviving
/// batch is a real published part of this world. A batch ending at or below the
/// manifest is covered or waiting for a best-effort unlink and is ignored, the
/// same predicate [`crate::journal::prune_batches_through`] deletes by; what
/// remains is the tail, `hi > manifest_tick`. Foreign or gapped names above the
/// manifest are refused conservatively.
///
/// The guard writes nothing; the caller must not classify or delete chunks when
/// it refuses.
pub fn require_checkpointed_tail(config: &CoreConfig, manifest_tick: u64) -> Result<(), CoreError> {
    let journal = config.world_dir.join("journal");
    let entries = match std::fs::read_dir(&journal) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => {
            return Err(CoreError::Storage(format!(
                "journal {}: {error}",
                journal.display()
            )));
        }
    };
    let mut tail: Option<(u64, u64)> = None;
    for entry in entries {
        let entry = entry.map_err(|error| {
            CoreError::Storage(format!("journal {}: {error}", journal.display()))
        })?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        // Unpublished `.bin.tmp` files and foreign names are not batches.
        let Some((lo, hi)) = crate::journal::parse_batch_name(name) else {
            continue;
        };
        if hi <= manifest_tick {
            continue;
        }
        tail = Some(match tail {
            Some((low, high)) => (low.min(lo), high.max(hi)),
            None => (lo, hi),
        });
    }
    let Some((lo, hi)) = tail else {
        return Ok(());
    };
    Err(CoreError::Storage(format!(
        "{UNCHECKPOINTED_TAIL}: journal ticks {lo}..={hi} are above the store checkpoint at tick \
         {manifest_tick} (the shutdown during this prune did not checkpoint them; see the \
         checkpoint error logged above). Nothing was pruned; the journal is kept and replays on the \
         next start. Fix the logged cause, start the server and stop it until the stop logs \
         \"checkpoint committed\", then rerun prune."
    )))
}

/// Validate and hydrate one stored native entity exactly as recovery does,
/// with the identifying context (dimension, store path, chunk, wire-id, UUID,
/// type) on every refusal. Shared by recovery and the read-only census.
pub fn hydrate_visited_entity(
    registry: &crate::registry::CoreRegistry,
    config: &CoreConfig,
    replay: &mut Replay,
    dimension: Dimension,
    entity: &mc_world::native::NativeEntitySnapshot,
    payload: &Tag,
    manifest_tick: u64,
) -> Result<(), mc_world::native::NativeError> {
    (|| {
        if let Tag::Compound(fields) = payload
            && let Some(Tag::IntArray(words)) = mc_data::item_nbt::field(fields, "UUID")
            && words.len() == 4
        {
            let mut bytes = [0; 16];
            for (bytes, word) in bytes.as_chunks_mut::<4>().0.iter_mut().zip(words) {
                bytes.copy_from_slice(&word.to_be_bytes());
            }
            if bytes != entity.identity {
                return Err(CoreError::Storage(format!(
                    "payload UUID {} differs from native entity record key {}",
                    uuid::Uuid::from_bytes(bytes),
                    uuid::Uuid::from_bytes(entity.identity),
                )));
            }
        }
        crate::native_checkpoint::hydrate_entity(registry, replay, payload, manifest_tick)
    })()
    .map_err(|error| {
        let fields = match payload {
            Tag::Compound(fields) => fields.as_slice(),
            _ => &[],
        };
        let field = |key| mc_data::item_nbt::field(fields, key);
        let name = match field("id") {
            Some(Tag::String(name)) => name.as_str(),
            _ => "<invalid>",
        };
        let type_id = mc_data::Identifier::parse(name)
            .ok()
            .and_then(|name| registry.entity_types.id_of(&name))
            .map(i64::from)
            .unwrap_or(-1);
        let wire_id = match field("krasnokamen:WireId") {
            Some(Tag::Int(id)) => id.to_string(),
            value => format!("{value:?}"),
        };
        let uuid = match field("UUID") {
            Some(Tag::IntArray(words)) if words.len() == 4 => {
                let mut bytes = [0; 16];
                for (bytes, word) in bytes.as_chunks_mut::<4>().0.iter_mut().zip(words) {
                    bytes.copy_from_slice(&word.to_be_bytes());
                }
                uuid::Uuid::from_bytes(bytes).to_string()
            }
            Some(tag) => format!("{tag:?}"),
            None => "<missing>".into(),
        };
        mc_world::native::NativeError::Source(format!(
            "{}: {}: chunk ({}, {}), entity wire-id {wire_id} UUID {uuid} \
             type-id {type_id} ({name}): {error}",
            dimension.name(),
            config.world_dir.join("native/state.redb").display(),
            entity.position.x,
            entity.position.z,
        ))
    })
}

type OwnerCells = Vec<((i32, i32, i32), crate::journal::OwnerTransition)>;

/// Resolve the remaining native-to-WAL transitions once per column. The
/// reducer has already checked every transition between known WAL states.
fn resolve_prior_owners(
    registry: &crate::registry::CoreRegistry,
    reader: &NativeCheckpointReader,
    dimension: Dimension,
    replay: &mut Replay,
) -> Result<Vec<(mc_world::ChunkPos, OwnerCells)>, CoreError> {
    let mut needs_base = BTreeMap::<_, Vec<_>>::new();
    for (cell @ (x, _, z), transition) in std::mem::take(&mut replay.prior_owner_blocks) {
        needs_base
            .entry((x.div_euclid(16), z.div_euclid(16)))
            .or_default()
            .push((cell, transition));
    }
    let mut missing = Vec::new();
    for ((x, z), cells) in needs_base {
        let pos = mc_world::ChunkPos { x, z };
        match reader
            .read_chunk(
                dimension_id(dimension),
                pos,
                &registry.blocks,
                &registry.items,
                &registry.chest_loot,
            )
            .map_err(|e| {
                CoreError::Storage(format!(
                    "recover {dimension:?} container column ({x},{z}): {e}"
                ))
            })? {
            Some(chunk) => resolve_owner_column(registry, dimension, replay, &chunk, cells)?,
            None => missing.push((pos, cells)),
        }
    }
    Ok(missing)
}

fn resolve_owner_column(
    registry: &crate::registry::CoreRegistry,
    dimension: Dimension,
    replay: &mut Replay,
    chunk: &mc_world::Chunk,
    cells: OwnerCells,
) -> Result<(), CoreError> {
    for (cell @ (x, y, z), transition) in cells {
        let old = chunk
            .get_block(x.rem_euclid(16) as u8, y, z.rem_euclid(16) as u8)
            .ok_or_else(|| {
                CoreError::Storage(format!(
                    "recover {dimension:?} container {cell:?}: outside column"
                ))
            })?;
        replay.retire_replaced(&registry.blocks, cell, old.0, transition);
        // A first Block write that repeats the checkpoint state is the
        // same-state /setblock replacement, not a rotation. Its Opaque image
        // can carry the old loot tags but the command materialized the slots,
        // so the checkpoint seal is broken even without a typed slot image.
        if replay.first_blocks.get(&cell) == Some(&old.0)
            && !replay.removed_containers.contains(&cell)
        {
            replay.prior_loot.insert(cell, None);
        }
    }
    Ok(())
}

pub(crate) fn resolve_live_owners(
    registry: &crate::registry::CoreRegistry,
    store: &mc_world::native::NativeStore,
    dimension: Dimension,
    replay: &mut Replay,
    generator: &dyn mc_world::ChunkGenerator,
) -> Result<(), CoreError> {
    if replay.prior_owner_blocks.is_empty() {
        return Ok(());
    }
    let reader = store
        .checkpoint_reader()
        .map_err(|e| CoreError::Storage(format!("recover {dimension:?} container bases: {e}")))?;
    for (pos, cells) in resolve_prior_owners(registry, &reader, dimension, replay)? {
        resolve_owner_column(registry, dimension, replay, &generator.generate(pos), cells)?;
    }
    Ok(())
}

pub fn recover_with_reader(
    config: &CoreConfig,
    registry: Arc<crate::registry::CoreRegistry>,
    reader: NativeCheckpointReader,
) -> Result<RecoveredWorld, CoreError> {
    recover_with_clock(config, registry, reader, false)
}

/// Live recovery resolves prior owners in `load_dimension_state`, using the
/// same selected generator as the subsequent overlay fold.
pub(crate) fn read_for_startup(
    config: &CoreConfig,
    registry: Arc<crate::registry::CoreRegistry>,
    reader: NativeCheckpointReader,
) -> Result<RecoveredWorld, CoreError> {
    read_with_clock(config, registry, reader, false)
}

/// Only the explicit offline converter admits legacy missing clock anchors.
/// Admission, export and ordinary recovery require the persisted current law.
fn recover_with_clock(
    config: &CoreConfig,
    registry: Arc<crate::registry::CoreRegistry>,
    reader: NativeCheckpointReader,
    legacy: bool,
) -> Result<RecoveredWorld, CoreError> {
    let mut world = read_with_clock(config, registry, reader, legacy)?;
    let mut selected = None;
    for dimension in Dimension::ALL {
        let missing = resolve_prior_owners(
            &world.registry,
            &world.reader,
            dimension,
            world
                .dimensions
                .get_mut(&dimension)
                .expect("initialized dimension"),
        )?;
        if missing.is_empty() {
            continue;
        }
        // A read-only replay may not stage pack files in the source. Open only
        // on a genuine miss, after the entire WAL selection has been folded.
        if selected.is_none() {
            let scratch = tempfile::tempdir().map_err(|e| {
                CoreError::Storage(format!("recover {dimension:?} worldgen scratch: {e}"))
            })?;
            selected = Some((world.open_worldgen(scratch.path())?, scratch));
        }
        let ((config, opened), _) = selected.as_ref().expect("selected inputs");
        let generator = RecoveredWorld::selected_generator(config, opened, dimension)?;
        let replay = world
            .dimensions
            .get_mut(&dimension)
            .expect("initialized dimension");
        for (pos, cells) in missing {
            resolve_owner_column(
                &opened.registry,
                dimension,
                replay,
                &generator.generate(pos),
                cells,
            )?;
        }
    }
    Ok(world)
}

fn read_with_clock(
    config: &CoreConfig,
    registry: Arc<crate::registry::CoreRegistry>,
    reader: NativeCheckpointReader,
    legacy: bool,
) -> Result<RecoveredWorld, CoreError> {
    let checkpoint = reader
        .read_checkpoint_metadata()
        .map_err(|e| read_refusal(config, e))?;
    let manifest = manifest_of(&checkpoint.globals)?;
    validate_manifest(&manifest)?;
    let expected = generation_records(config)?;
    for key in ["generation", "dimensions"] {
        if checkpoint.globals[key].payload != expected[key].payload {
            return Err(CoreError::Worldgen(format!(
                "native {key}: configured generation identity mismatch"
            )));
        }
    }
    crate::level_metadata::from_tag(&decode_tag(
        &checkpoint.globals["level_metadata"],
        "level_metadata",
    )?)?;
    decode_tag(
        &checkpoint.globals["conversion_extras"],
        "conversion_extras",
    )?;
    let scoreboard = crate::scoreboard::Scoreboard::from_nbt(&decode_tag(
        &checkpoint.globals["scoreboard"],
        "scoreboard",
    )?)
    .map_err(CoreError::Storage)?;
    let bossbars = crate::bossbar::BossBars::from_nbt(&decode_tag(
        &checkpoint.globals["bossbars"],
        "bossbars",
    )?)
    .map_err(CoreError::Storage)?;
    let mut dimensions = BTreeMap::new();
    let mut players = BTreeMap::new();
    for player in &checkpoint.players {
        let decoded = crate::journal::player_from_tag(
            &decode_tag(&player.record, "player")?,
            &registry.items,
        )
        .map_err(|error| {
            CoreError::Storage(format!(
                "native player {}: {error}",
                uuid::Uuid::from_bytes(player.uuid)
            ))
        })?;
        players.insert(uuid::Uuid::from_bytes(player.uuid).to_string(), decoded);
    }
    for dimension in [Dimension::Overworld, Dimension::Nether, Dimension::End] {
        let image = if dimension == Dimension::Overworld {
            &manifest
        } else {
            manifest.dimensions.get(&dimension).ok_or_else(|| {
                CoreError::Storage(format!("native checkpoint: missing {}", dimension.name()))
            })?
        };
        let mut replay = Replay {
            checkpoint_tick: manifest.tick,
            tick: manifest.tick,
            players: players.clone(),
            scoreboard: Some(scoreboard.clone()),
            command_storage: checkpoint
                .globals
                .get("command_storage")
                .map(|record| record.payload.clone()),
            saved_maps: if dimension == Dimension::Overworld {
                crate::maps::recover(&checkpoint.globals)?
            } else {
                BTreeMap::new()
            },
            bossbars: Some(bossbars.to_bytes()),
            raids: image.raids.clone(),
            end_fight: image.end_fight.clone(),
            wandering_trader: image.wandering_trader,
            scheduled_functions: image.scheduled_functions.clone(),
            datapack_selection: image.datapack_selection.clone(),
            generated_entity_claims: image.generated_entity_claims.clone(),
            tickets: image.tickets.clone(),
            battle: crate::battle::persistence::checkpoint_image(
                &checkpoint.globals,
                dimension,
                manifest.tick,
            )?,
            block_ticks: image.block_ticks.clone(),
            fluid_tail: crate::journal::fluid_ticks::Tail::from_checkpoint(
                &image.unprojected_tick_chunks,
            ),
            fluid_ticks: crate::fluids::FluidTicksImage::load(
                image.fluid_ticks,
                dimension,
                image.tick,
                &checkpoint.globals,
            )?,
            hydro: Some(
                image
                    .hydro
                    .load(dimension, image.tick, &checkpoint.globals)?,
            ),
            inhabited_time: image
                .inhabited_time
                .iter()
                .map(|image| (image.chunk, *image))
                .collect(),
            sim_debt: image
                .debt
                .iter()
                .map(|image| (image.chunk, *image))
                .collect(),
            climate: manifest.climate,
            border: image.border,
            difficulty: manifest.difficulty,
            default_game_mode: manifest.default_game_mode,
            gamerules: manifest.gamerules.clone(),
            ..Default::default()
        };
        if dimension == Dimension::Overworld && manifest.domain_versions.contains_key("plugins") {
            let record = checkpoint.globals.get("plugins").ok_or_else(|| {
                CoreError::Storage("native plugins: missing required checkpoint domain".into())
            })?;
            if record.version != 1 || record.captured_tick != manifest.tick {
                return Err(CoreError::Storage(
                    "native plugins: invalid checkpoint record header".into(),
                ));
            }
            replay.plugins = serde_json::from_slice(&record.payload)
                .map_err(|e| CoreError::Storage(format!("native plugins: {e}")))?;
            replay.plugins.validate()?;
        }
        dimensions.insert(dimension, replay);
    }
    // Checkpointed block-log rows precede the WAL-tail deltas folded below.
    for (dimension, rows) in crate::block_log::load(&reader, &registry.blocks, &registry.items)? {
        if let Some(replay) = dimensions.get_mut(&dimension) {
            replay.block_log.push(rows);
        }
    }
    reader
        .visit_entities(|mut entity| {
            let dimension = match entity.dimension {
                0 => Dimension::Overworld,
                1 => Dimension::Nether,
                2 => Dimension::End,
                _ => unreachable!("native reader validates dimension"),
            };
            let replay = dimensions
                .get_mut(&dimension)
                .expect("initialized dimensions");
            if let Some(payload) = entity.payload.take() {
                hydrate_visited_entity(
                    &registry,
                    config,
                    replay,
                    dimension,
                    &entity,
                    &payload,
                    manifest.tick,
                )?;
            }
            Ok(())
        })
        .map_err(|e| CoreError::Storage(e.to_string()))?;
    let initial_clock = manifest.climate.map(|image| match image.game_clock {
        crate::weather::GameClockImage::Held {
            game_ticks,
            held_since: None,
        } if legacy => crate::weather::GameClockImage::Held {
            game_ticks,
            held_since: Some(manifest.tick),
        },
        clock => clock,
    });
    let mut game_clock = crate::journal::ReplayGameClock::new(manifest.tick, initial_clock)?;
    if !legacy {
        game_clock.observe_debt_stamp(manifest.climate, manifest.tick)?;
    }
    let recovered_tick = crate::journal::visit_complete_batches_after(
        &config.world_dir.join("journal"),
        manifest.tick,
        crate::journal::WalIdentity::of_world(
            &config.world_dir,
            reader.store_uuid(),
            &registry.blocks,
        )?,
        |batch| {
            let batches = [batch];
            game_clock.observe_batches(&batches, legacy)?;
            for (&dimension, replay) in &mut dimensions {
                let mut routed = crate::dimensions::journal_for_dimension(&batches, dimension);
                if dimension != Dimension::Overworld {
                    for (_, _, entries) in &mut routed {
                        entries.retain(|entry| {
                            !matches!(
                                entry,
                                crate::journal::JournalEntry::Player { .. }
                                    | crate::journal::JournalEntry::Statistics { .. }
                            )
                        });
                    }
                }
                for (lo, hi, entries) in &routed {
                    let mut hydro_batch = crate::journal::hydro::Batch::new(*lo, *hi);
                    hydro_batch.bind_layers(entries, &registry.blocks);
                    for entry in entries {
                        if let crate::journal::JournalEntry::Hydro { delta } = entry {
                            delta.validate(
                                dimension,
                                replay.hydro.as_ref().expect("checkpoint hydro"),
                                &mut hydro_batch,
                            )?;
                        }
                        if let crate::journal::JournalEntry::Player {
                            uuid,
                            opaque_player_fields,
                            ..
                        } = entry
                        {
                            crate::journal::validate_player_opaque_custody(opaque_player_fields)
                                .map_err(|error| CoreError::Storage(format!(
                                    "native WAL recovery batch {lo}..{hi}: player {uuid}: {error}"
                                )))?;
                        }
                        if let crate::journal::JournalEntry::Player {
                            uuid, inventory, ..
                        } = entry
                            && inventory.len() != mc_inventory::PLAYER_SLOTS
                        {
                            return Err(CoreError::Storage(format!(
                                "native WAL recovery batch {lo}..{hi}: player {uuid} inventory slots: expected {}, found {}",
                                mc_inventory::PLAYER_SLOTS,
                                inventory.len()
                            )));
                        }
                        if let crate::journal::JournalEntry::InhabitedTime { image } = entry
                            && (image.value < 0 || image.tick < *lo || image.tick > *hi)
                        {
                            return Err(CoreError::Storage(format!(
                                "native inhabited interval recovery dimension {dimension:?}: invalid boundary"
                            )));
                        }
                        if let crate::journal::JournalEntry::SimDebt { image } = entry
                            && (image.tick < *lo || image.tick > *hi)
                        {
                            return Err(CoreError::Storage(format!(
                                "native sim debt recovery dimension {dimension:?}: invalid boundary"
                            )));
                        }
                    }
                }
                *replay = crate::journal::apply_batch_images_with_clock(
                    std::mem::take(replay),
                    &routed,
                    &game_clock,
                    &registry.blocks,
                    dimension,
                );
                if let Some(reason) = &replay.fluid_tail.fault {
                    return Err(CoreError::Storage(format!(
                        "native scheduler recovery dimension {dimension:?}, batch {}..{}: fluid_ticks: {reason}",
                        batches[0].0, batches[0].1
                    )));
                }
            }
            Ok(())
        },
    )?;
    let clock_tick = dimensions[&Dimension::Overworld].tick;
    let held_ticks = clock_tick - game_clock.game_ticks(clock_tick);
    let anchored_since = if legacy {
        0
    } else {
        game_clock.finish_debt_upgrade(clock_tick)?
    };
    for (&dimension, replay) in &mut dimensions {
        crate::journal::advance_replay_clocks_with_clock(replay, &game_clock, held_ticks, legacy);
        replay.plugins.validate()?;
        let hydro = replay.hydro.as_ref().expect("checkpoint hydro");
        hydro.validate(dimension, replay.tick)?;
        hydro.validate_tail(&registry, &replay.blocks)?;
        replay.block_ticks.validate().map_err(|error| {
            CoreError::Storage(format!(
                "native scheduler recovery dimension {dimension:?}: {error}"
            ))
        })?;
        replay.fluid_ticks.validate().map_err(|error| {
            CoreError::Storage(format!(
                "native scheduler recovery dimension {dimension:?}: {error}"
            ))
        })?;
        crate::mounts::persistence::validate_replay(replay)?;
        crate::vehicles::validate_wagons(&registry, replay)?;
        // Offline recovery is a shared entry point (export, conversion, census):
        // a compact entity record without its tail image must refuse here too,
        // not only in the live startup path.
        crate::journal::validate_replay(replay)?;
        crate::battle::persistence::validate_replay(replay, &registry)?;
    }
    let root = &dimensions[&Dimension::Overworld];
    let mut players = root.players.clone();
    for player in players.values_mut() {
        player.opaque_player_fields =
            crate::command_tag::normalize_opaque(std::mem::take(&mut player.opaque_player_fields))
                .map_err(CoreError::Storage)?;
        player.statistics.freeze_at_tick(recovered_tick);
        player.warden_warning.freeze_at_tick(recovered_tick);
    }
    let scoreboard = root.scoreboard.clone();
    let bossbars = root.bossbars.clone();
    let climate = root.climate.map(|mut image| {
        if !legacy {
            image.sim_debt_anchored_since = Some(anchored_since);
        }
        image
    });
    let difficulty = root.difficulty;
    let default_game_mode = root.default_game_mode;
    let gamerules = root.gamerules.clone();
    let mut ids = std::collections::BTreeSet::new();
    let mut uuids = std::collections::BTreeSet::new();
    for replay in dimensions.values_mut() {
        replay.players = players.clone();
        replay.scoreboard = scoreboard.clone();
        replay.bossbars = bossbars.clone();
        replay.climate = climate;
        replay.difficulty = difficulty;
        replay.default_game_mode = default_game_mode;
        replay.gamerules = gamerules.clone();
        for (&id, entity) in &mut replay.entities {
            // Canonicalize native/WAL tag lists before offline conversion or
            // live hydration can rewrite an ambiguous retained image.
            entity.state.opaque_entity_fields = crate::command_tag::normalize_opaque(
                std::mem::take(&mut entity.state.opaque_entity_fields),
            )
            .map_err(CoreError::Storage)?;
            if !ids.insert(id) || !uuids.insert(entity.uuid.clone()) {
                return Err(CoreError::Storage(format!(
                    "native recovery: duplicate entity identity WireId {id} UUID {}",
                    entity.uuid
                )));
            }
        }
    }
    #[cfg(test)]
    {
        dimensions
            .get_mut(&Dimension::Overworld)
            .expect("overworld replay")
            .game_clock = Some(game_clock);
    }
    Ok(RecoveredWorld {
        config: config.clone(),
        registry,
        checkpoint,
        manifest,
        dimensions,
        reader,
    })
}

pub(crate) fn encode_players<'a>(
    players: impl Iterator<Item = &'a crate::core::CheckpointPlayerData>,
    items: &mc_data::items::ItemRegistry,
    tick: u64,
) -> Result<Vec<mc_world::native::NativePlayerSnapshot>, CoreError> {
    players
        .map(|player| {
            let uuid = player
                .uuid
                .parse::<uuid::Uuid>()
                .map_err(|e| CoreError::Storage(e.to_string()))?;
            Ok(mc_world::native::NativePlayerSnapshot {
                uuid: *uuid.as_bytes(),
                record: tag_record(tick, &crate::journal::player_to_tag(&player.record, items)?)?,
            })
        })
        .collect()
}

pub fn encode_entities(
    dimension: Dimension,
    chunks: &BTreeMap<(i32, i32), mc_world::anvil::EntityChunk>,
    items: &mc_data::items::ItemRegistry,
    tick: u64,
) -> Result<Vec<mc_world::native::NativeEntitySnapshot>, CoreError> {
    entity_snapshots(dimension, chunks, items, tick).collect()
}

/// Encode one frozen owner record at a time, without retaining a second world of NBT.
pub(crate) fn entity_snapshots<'a>(
    dimension: Dimension,
    chunks: &'a BTreeMap<(i32, i32), mc_world::anvil::EntityChunk>,
    items: &'a mc_data::items::ItemRegistry,
    tick: u64,
) -> impl Iterator<Item = Result<mc_world::native::NativeEntitySnapshot, CoreError>> + 'a {
    chunks
        .iter()
        .flat_map(|(&(x, z), chunk)| chunk.entities.iter().map(move |entity| (x, z, entity)))
        .map(move |(x, z, entity)| {
            Ok(mc_world::native::NativeEntitySnapshot {
                identity: *entity.uuid.as_bytes(),
                dimension: dimension_id(dimension),
                position: mc_world::ChunkPos { x, z },
                generated_slot: None,
                journal_lsn: tick,
                payload: Some(Tag::Compound(
                    mc_data::entity_nbt::entity_to_fields(items, entity)
                        .map_err(|e| CoreError::Storage(e.to_string()))?,
                )),
            })
        })
}

/// Explicit tombstone of a stored entity row; the writer keeps the stored
/// dimension and chunk and skips identities with no stored live row.
pub(crate) fn entity_tombstone(
    uuid: uuid::Uuid,
    tick: u64,
) -> mc_world::native::NativeEntitySnapshot {
    mc_world::native::NativeEntitySnapshot {
        identity: *uuid.as_bytes(),
        dimension: 0,
        position: mc_world::ChunkPos { x: 0, z: 0 },
        generated_slot: None,
        journal_lsn: tick,
        payload: None,
    }
}

/// Build the immutable configured generator without reading or publishing world metadata.
pub fn generator(
    config: &CoreConfig,
    registry: &crate::registry::CoreRegistry,
    dimension: Dimension,
) -> Result<Arc<dyn mc_world::ChunkGenerator>, CoreError> {
    Ok(match dimension {
        Dimension::Overworld => {
            let mut terrain =
                mc_worldgen::TerrainGenerator::new(config.seed, Arc::clone(&registry.blocks));
            if let Some(path) = config.vanilla_data_dir.as_deref() {
                terrain
                    .load_vanilla_worldgen(path)
                    .map_err(CoreError::Worldgen)?;
            }
            Arc::new(terrain)
        }
        Dimension::Nether => Arc::new(crate::core::nether_terrain(config, registry, None)?),
        Dimension::End => Arc::new(crate::core::end_terrain(config, registry)?),
    })
}

/// Encode the recovered WAL-tail image for offline conversion, without writes or ticks.
pub fn encode_checkpoint(world: &RecoveredWorld) -> Result<NativeCheckpointImage, CoreError> {
    let mut manifest = world.manifest.clone();
    let mut globals: BTreeMap<_, _> = world
        .checkpoint
        .globals
        .iter()
        .filter(|(key, _)| !key.starts_with("hydro/") && !key.starts_with("fluid_ticks/"))
        .map(|(key, record)| (key.clone(), record.clone()))
        .collect();
    let tick = world.dimensions[&Dimension::Overworld].tick;
    let held_ticks = world.dimensions[&Dimension::Overworld].recovered_held_ticks;
    let mut entities = Vec::new();
    let mut players = Vec::new();
    for (&dimension, replay) in &world.dimensions {
        let image = if dimension == Dimension::Overworld {
            &mut manifest
        } else {
            manifest
                .dimensions
                .get_mut(&dimension)
                .expect("validated dimensions")
        };
        image.tick = tick;
        image.border = replay.border;
        image.block_ticks = replay.block_ticks.clone();
        image.fluid_ticks = replay.fluid_ticks.store(dimension, tick, 0, &mut globals)?;
        image.hydro = replay
            .hydro
            .as_ref()
            .ok_or_else(|| {
                CoreError::Storage(format!("missing recovered hydro for {dimension:?}"))
            })?
            .store(dimension, tick, &mut globals)?;
        image.inhabited_time = replay
            .inhabited_time
            .values()
            .filter(|image| image.active)
            .map(|image| crate::journal::InhabitedTimeImage {
                value: image.value_at(tick),
                tick,
                ..*image
            })
            .collect();

        image.debt = replay
            .sim_debt
            .values()
            .map(|image| image.at(tick, held_ticks))
            .collect();
        image.generated_entity_claims = replay.generated_entity_claims.clone();
        image.tickets = replay.tickets.clone();
        image.raids = replay.raids.clone();
        image.wandering_trader = replay.wandering_trader;
        image
            .scheduled_functions
            .clone_from(&replay.scheduled_functions);
        image
            .datapack_selection
            .clone_from(&replay.datapack_selection);
        image.end_fight = replay.end_fight.clone();
        let memory = crate::world::ChunkWorld::in_dimension(
            world.config.seed,
            dimension,
            generator(&world.config, &world.registry, dimension)?,
            &world.registry,
            mc_world::BlockStateId(world.registry.states.air),
            image.world_spawn.unwrap_or([0, 80, 0]),
        );
        let mut state = crate::tick::TickState::new(Arc::clone(&world.registry), memory, 0, 1);
        state.dimension = dimension;
        state.tick = tick;
        state.raids = replay.raids.clone().unwrap_or_default();
        state.trader_spawner = replay.wandering_trader.unwrap_or_default();
        state
            .datapacks
            .restore(replay.scheduled_functions.clone())?;
        state.end_fight = replay.end_fight.clone().unwrap_or_default();
        for (&id, entity) in &replay.entities {
            crate::core::restore_entity(&mut state, id, entity)?;
        }
        let (_, captured, _) = crate::core::checkpoint_data_for(&state, tick);
        entities.extend(encode_entities(
            dimension,
            &captured,
            &world.registry.items,
            tick,
        )?);
    }
    let root = &world.dimensions[&Dimension::Overworld];
    manifest.climate = root.climate;
    manifest.difficulty = root.difficulty;
    manifest.default_game_mode = root.default_game_mode;
    manifest.gamerules = root.gamerules.clone();
    for (uuid, player) in &root.players {
        let mut player = player.clone();
        player.tick = tick;
        manifest.players.insert(uuid.clone(), tick);
        players.push(mc_world::native::NativePlayerSnapshot {
            uuid: *uuid
                .parse::<uuid::Uuid>()
                .map_err(|e| CoreError::Storage(e.to_string()))?
                .as_bytes(),
            record: tag_record(
                tick,
                &crate::journal::player_to_tag(&player, &world.registry.items)?,
            )?,
        });
    }
    validate_manifest(&manifest)?;
    crate::maps::checkpoint(&root.saved_maps, tick, &mut globals)?;
    // Battle and settlement owners project their existing images into globals.
    for (&dimension, replay) in &world.dimensions {
        if let Some(image) = crate::battle::persistence::image(replay) {
            globals.insert(
                crate::battle::persistence::row_key(dimension),
                record(tick, image.as_bytes().to_vec()),
            );
        }
    }
    crate::settlements::persistence::fold_checkpoint(
        &mut globals,
        &world.dimensions,
        world.manifest.tick,
        tick,
    )?;
    globals.insert(
        "checkpoint".into(),
        record(
            tick,
            serde_json::to_vec(&manifest).map_err(|e| CoreError::Storage(e.to_string()))?,
        ),
    );
    globals.insert(
        "scoreboard".into(),
        tag_record(
            tick,
            &root
                .scoreboard
                .as_ref()
                .expect("required scoreboard")
                .to_nbt(),
        )?,
    );
    if let Some(storage) = &root.command_storage {
        let tag = crate::command_storage::to_tag(
            &crate::command_storage::decode(storage).map_err(CoreError::Storage)?,
        );
        globals.insert("command_storage".into(), tag_record(tick, &tag)?);
    }
    globals.insert(
        "bossbars".into(),
        tag_record(
            tick,
            &crate::bossbar::BossBars::from_bytes(
                root.bossbars.as_ref().expect("required bossbars"),
            )
            .map_err(CoreError::Storage)?
            .to_nbt(),
        )?,
    );
    refresh_metadata(&mut globals, &manifest)?;
    for global in globals.values_mut() {
        global.captured_tick = tick;
    }
    Ok(NativeCheckpointImage {
        tick,
        globals,
        players,
        entities,
    })
}

pub fn refresh_metadata(
    globals: &mut BTreeMap<String, NativeDomainRecord>,
    manifest: &CheckpointManifest,
) -> Result<(), CoreError> {
    let generation_record = globals
        .get("generation")
        .ok_or_else(|| CoreError::Storage("missing native generation record".into()))?;
    let generation: serde_json::Value = serde_json::from_slice(&generation_record.payload)
        .map_err(|e| CoreError::Storage(e.to_string()))?;
    let seed = generation["base"]["seed"]
        .as_i64()
        .ok_or_else(|| CoreError::Storage("native generation missing seed".into()))?;
    let mut templates = crate::level_metadata::from_tag(&decode_tag(
        globals
            .get("level_metadata")
            .ok_or_else(|| CoreError::Storage("missing native level metadata record".into()))?,
        "level_metadata",
    )?)?;
    crate::level_metadata::checkpoint_tags(&mut templates, seed, manifest)?;
    globals.insert(
        "level_metadata".into(),
        tag_record(manifest.tick, &crate::level_metadata::to_tag(&templates))?,
    );
    Ok(())
}

pub mod game_clock_upgrade;

#[cfg(test)]
#[path = "native_checkpoint_tests.rs"]
pub(crate) mod tests;
