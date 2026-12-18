//! Checkpoint/journal capture of entities and players.

use super::*;

/// Convert region/checkpoint NBT Motion to core units; journal images stay in
/// blocks/second. Vanilla Entity.java saves/loads delta movement unchanged.
pub(crate) fn velocity_from_vanilla_motion(motion: [f64; 3]) -> [f64; 3] {
    motion.map(|component| component * 20.0)
}

/// Why a native checkpoint entity's `variant` field is not a usable value.
pub(crate) enum VariantError {
    /// Not a string, or not a syntactically valid identifier: corrupt data.
    Malformed(String),
    /// A well-formed identifier naming no entry of the species' registry (a
    /// datapack variant this build does not know): vanilla keeps the default.
    Unknown(String),
}

/// Decode the climate/nautilus `variant` field of a native checkpoint entity.
/// An absent field is the vanilla default.
pub(crate) fn variant_from_vanilla_entity(
    record: &mc_data::entity_nbt::VanillaEntity,
) -> Result<Option<(u8, mc_data::entity_data_value::EntityDataValue)>, VariantError> {
    let Some(registry) = mc_blueprint::variant_registry(&record.id) else {
        return Ok(None);
    };
    let Some((_, tag)) = record.extra_fields.iter().find(|(key, _)| key == "variant") else {
        return Ok(None);
    };
    let mc_nbt::Tag::String(name) = tag else {
        return Err(VariantError::Malformed("variant: expected string".into()));
    };
    let id = mc_data::Identifier::parse(name.as_str())
        .map_err(|_| VariantError::Malformed(format!("variant: invalid identifier {name}")))?;
    let value = mc_data::required_registry_entry_id(registry, &id)
        .ok_or_else(|| VariantError::Unknown(name.to_string()))?;
    Ok(mc_blueprint::variant_data(&record.id, value))
}

/// Add the checkpoint entity's variant to its restored appearance. A corrupt
/// field (not a string, or not an identifier) is an error: the checkpoint
/// fails closed. An unknown entry is dropped with a warning and the species
/// default is kept, as vanilla does; records imported before the importer
/// dropped such values still hold them.
pub(crate) fn native_variant(
    record: &mc_data::entity_nbt::VanillaEntity,
    image: &mut crate::journal::EntityAppearanceImage,
) -> Result<(), String> {
    match variant_from_vanilla_entity(record) {
        Ok(Some((index, value))) => image.extra.push((index, (&value).into())),
        Ok(None) => {}
        Err(VariantError::Unknown(variant)) => tracing::warn!(
            entity = %record.uuid,
            species = %record.id,
            %variant,
            "unknown variant ignored; the species default is kept"
        ),
        Err(VariantError::Malformed(error)) => return Err(error),
    }
    Ok(())
}

/// Reject a journal/checkpoint appearance whose variant value does not belong
/// to its species: another species' value kind, the wrong metadata index, a
/// registry id out of range, or a variant value on a species without one.
pub(crate) fn validate_variant_images(
    name: &str,
    extra: &[(u8, crate::journal::EntityDataValueImage)],
) -> Result<(), String> {
    use mc_data::entity_data_value::EntityDataValue as V;
    let species_index = mc_blueprint::variant_data(name, 0).map(|(index, _)| index);
    for (index, image) in extra {
        let value = restore_data_value(image);
        let (V::ChickenVariant(id)
        | V::CowVariant(id)
        | V::PigVariant(id)
        | V::ZombieNautilusVariant(id)) = value
        else {
            if species_index == Some(*index) {
                return Err(format!("variant data index {index}: not a variant value"));
            }
            continue;
        };
        let belongs = mc_blueprint::variant_data(name, id) == Some((*index, value));
        let registry = mc_blueprint::variant_registry(name).filter(|_| belongs);
        let Some(registry) = registry else {
            return Err(format!(
                "variant data index {index}: value does not belong to {name}"
            ));
        };
        if mc_data::required_registry_entry(registry, id).is_none() {
            return Err(format!(
                "variant data index {index}: unknown {registry} id {id}"
            ));
        }
    }
    Ok(())
}

/// Restore type-specific vanilla fields into synchronized entity metadata.
pub(crate) fn appearance_from_vanilla_entity(
    record: &mc_data::entity_nbt::VanillaEntity,
) -> crate::journal::EntityAppearanceImage {
    let mut image = crate::journal::EntityAppearanceImage {
        health: record.health,
        experience_orb: record.experience_orb,
        ..Default::default()
    };
    if let Some(wool) = record.sheep_wool {
        image.extra.push((
            mc_blueprint::SHEEP_WOOL_DATA_INDEX,
            crate::journal::EntityDataValueImage::Byte(wool as i8),
        ));
    }
    for (key, tag) in &record.extra_fields {
        match (key.as_str(), tag) {
            ("CustomName", _) => image.custom_name = mc_data::Name::from_nbt(tag),
            ("CustomNameVisible", mc_nbt::Tag::Byte(value)) => {
                image.custom_name_visible = *value != 0;
            }
            ("Variant", mc_nbt::Tag::Int(value)) if record.id == mc_data::entity_types::HORSE => {
                image.extra.push((
                    crate::entity_loot::horse::VARIANT,
                    crate::journal::EntityDataValueImage::VarInt(*value),
                ));
            }
            ("Pumpkin", mc_nbt::Tag::Byte(value)) if record.id == "minecraft:snow_golem" => {
                image.extra.push((
                    crate::entity_life::SNOW_GOLEM_PUMPKIN_INDEX,
                    crate::journal::EntityDataValueImage::Byte(if *value != 0 { 0x10 } else { 0 }),
                ));
            }
            ("IsBaby", mc_nbt::Tag::Byte(value))
                if crate::entity_life::uses_is_baby(&record.id) =>
            {
                image.baby = *value != 0;
            }
            _ => {}
        }
    }
    image
}

/// Collect one checkpoint's full domain data from live tick state: player
/// records (same fold-back as the journal post-images), the complete entity
/// image (records WITH motion), and block-entity storage. Offline conversion,
/// Anvil export and tests read this materialized image; the live checkpoint
/// writes only changed entity rows ([`changed_checkpoint_data_for`]).
pub(crate) fn checkpoint_data_for(
    state: &TickState,
    tick: u64,
) -> (
    Vec<CheckpointPlayerData>,
    std::collections::BTreeMap<(i32, i32), mc_world::anvil::EntityChunk>,
    crate::core::CheckpointBlockEntities,
) {
    checkpoint_data(state, tick, checkpoint_entities(state, tick))
}

/// Live checkpoint data: [`checkpoint_data_for`] with only the entity rows
/// whose stored record may be stale ([`changed_checkpoint_entities`]).
pub(crate) fn changed_checkpoint_data_for(
    state: &TickState,
    tick: u64,
) -> (
    Vec<CheckpointPlayerData>,
    std::collections::BTreeMap<(i32, i32), mc_world::anvil::EntityChunk>,
    crate::core::CheckpointBlockEntities,
) {
    checkpoint_data(state, tick, changed_checkpoint_entities(state, tick))
}

fn checkpoint_data(
    state: &TickState,
    tick: u64,
    entities: std::collections::BTreeMap<(i32, i32), mc_world::anvil::EntityChunk>,
) -> (
    Vec<CheckpointPlayerData>,
    std::collections::BTreeMap<(i32, i32), mc_world::anvil::EntityChunk>,
    crate::core::CheckpointBlockEntities,
) {
    let mut players: Vec<CheckpointPlayerData> = state
        .players
        .keys()
        .filter_map(|id| {
            let slot = state.entities.slot_of_any(*id)?;
            let uuid = state.entities.row(slot).uuid.to_string();
            let record = player_record_for(state, *id, tick)?;
            Some(CheckpointPlayerData { uuid, record })
        })
        .collect();
    // Offline players (disconnected since their last journal post-image):
    // include their pending images so the manifest never advances past
    // their only durable record before pruning.
    for (uuid, record) in &state.offline_players {
        let mut record = record.clone();
        record.tick = tick;
        players.push(CheckpointPlayerData {
            uuid: uuid.to_string(),
            record,
        });
    }
    let block_entities = state
        .block_entities
        .iter()
        .map(|(pos, live)| {
            (
                *pos,
                crate::journal::ReplayBlockEntity {
                    slots: live.slots.clone(),
                    furnace: live.furnace_image(),
                    tick,
                },
            )
        })
        .collect();
    (players, entities, block_entities)
}

/// Read-only inputs of one entity's checkpoint record. `TickState` owns channel
/// endpoints and is not `Sync`, so capture workers borrow only these (like the
/// row-preparation `PrepView`).
pub(super) struct EntityCaptureView<'a> {
    pub(super) entities: &'a crate::entities::EntityStore,
    pub(super) registry: &'a crate::registry::CoreRegistry,
    pub(super) tick: u64,
}

/// Fields whose owners need the whole `TickState`. Gathered serially (only
/// raiders, the ominous item spawner and End fight bodies have any) and spliced
/// at the positions the serial capture put them.
#[derive(Default)]
pub(super) struct EntityCaptureExtras {
    /// Raid membership, then the ominous item spawner's pending item.
    pub(super) before_allay: Vec<(String, mc_nbt::Tag)>,
    /// End fight dragon/crystal state.
    pub(super) end_fight: Vec<(String, mc_nbt::Tag)>,
}

/// Complete entity image as vanilla records grouped by chunk. The Krasnokamen wire
/// id rides as `krasnokamen:WireId` so journal tail entries (keyed by wire id) still
/// match after recovery.
pub(super) fn checkpoint_entities(
    state: &TickState,
    tick: u64,
) -> std::collections::BTreeMap<(i32, i32), mc_world::anvil::EntityChunk> {
    let slots: Vec<crate::entities::EntitySlot> = state.entities.slots().collect();
    capture_entities(state, tick, &slots)
}

/// ADR 0020: the rows whose stored record may differ from a capture at `tick`.
/// 1. Any store write since the durable checkpoint.
/// 2. A villager golem deadline pending at the durable checkpoint: its ttl is
///    relative to the capture tick (the only encoder that reads it), so the row
///    is rewritten every checkpoint until one stores it as expired.
/// 3. Types with fields owned outside the store (raid membership, the ominous
///    item spawner's item, End fight bodies), so a field that leaves is rewritten.
pub(super) fn changed_checkpoint_entities(
    state: &TickState,
    tick: u64,
) -> std::collections::BTreeMap<(i32, i32), mc_world::anvil::EntityChunk> {
    let entities = &state.entities;
    let durable = entities.durable_tick();
    let mut slots: Vec<crate::entities::EntitySlot> = entities.checkpoint_changed_slots().collect();
    let mut residents = Vec::new();
    entities.resident_slots_sorted(&mut residents);
    slots.extend(residents.into_iter().filter(|&slot| {
        entities
            .row(slot)
            .villager
            .as_ref()
            .and_then(|villager| villager.golem_detected_until)
            .is_some_and(|until| until != u64::MAX && until >= durable)
    }));
    slots.extend(entities.mob_slots_matching(|type_id| outside_owned(state, type_id)));
    slots.sort_unstable();
    slots.dedup();
    capture_entities(state, tick, &slots)
}

/// Entity types whose checkpoint record has fields owned outside `EntityStore`
/// ([`entity_capture_extras`]).
fn outside_owned(state: &TickState, type_id: u32) -> bool {
    crate::special_mobs::raiders::owns(crate::entities::EntityKind::Mob { type_id })
        || state
            .registry
            .entity_type_name(type_id)
            .is_some_and(|name| {
                matches!(
                    name,
                    "minecraft:ominous_item_spawner"
                        | "minecraft:ender_dragon"
                        | "minecraft:end_crystal"
                )
            })
}

/// Records of `slots` (ascending) grouped by chunk. Records are built in
/// parallel (about 10 us each: 110-137 ms serial at 11.5k entities, on the tick
/// thread) and grouped serially in slot order, so the output is identical to a
/// serial slot-order capture.
fn capture_entities(
    state: &TickState,
    tick: u64,
    slots: &[crate::entities::EntitySlot],
) -> std::collections::BTreeMap<(i32, i32), mc_world::anvil::EntityChunk> {
    use rayon::prelude::*;
    let extras = entity_capture_extras(state, slots);
    let view = EntityCaptureView {
        entities: &state.entities,
        registry: &state.registry,
        tick,
    };
    let mut records = Vec::new();
    // Indexed collection keeps slot order without a sort.
    slots
        .par_iter()
        .enumerate()
        .with_min_len(256)
        .map(|(index, &slot)| {
            entity_capture_record(&view, slot, capture_extras_for(&extras, index))
        })
        .collect_into_vec(&mut records);
    group_entity_records(records)
}

/// Explicit entity tombstones of one capture over every dimension: identities
/// removed since the durable checkpoint that are live in no dimension now, so a
/// transfer or rebirth stays an upsert (ADR 0020). A corpse (a row on the dying
/// clock) is not live: its death already logged the removal.
pub(crate) fn checkpoint_tombstones(state: &TickState) -> Vec<uuid::Uuid> {
    let worlds =
        || std::iter::once(state).chain(state.other_dimensions.values().map(|world| &**world));
    let live = |world: &TickState, uuid| {
        world
            .entities
            .slot_of_uuid_any(uuid)
            .is_some_and(|slot| !world.entities.is_dying(world.entities.body(slot).id))
    };
    let mut tombstones: Vec<uuid::Uuid> = worlds()
        .flat_map(|world| world.entities.checkpoint_removals())
        .filter(|&uuid| worlds().all(|world| !live(world, uuid)))
        .collect();
    tombstones.sort_unstable();
    tombstones.dedup();
    tombstones
}

/// Serial gather of the state-dependent fields, keyed by slot index.
pub(super) fn entity_capture_extras(
    state: &TickState,
    slots: &[crate::entities::EntitySlot],
) -> Vec<(usize, EntityCaptureExtras)> {
    use crate::entities::EntityKind;
    let mut gathered = Vec::new();
    for (index, &slot) in slots.iter().enumerate() {
        let type_id = match state.entities.body(slot).kind {
            EntityKind::Mob { type_id }
            | EntityKind::Item { type_id }
            | EntityKind::ExperienceOrb { type_id } => type_id,
            EntityKind::Player { .. } => continue,
        };
        let mut before_allay = crate::raids::entity_fields(state, slot);
        if mc_data::entity_types::entity_type_contract_26_1_2_by_protocol_id(type_id)
            .is_some_and(|contract| contract.name == "minecraft:ominous_item_spawner")
        {
            before_allay.extend(crate::trial_spawner::entity_fields(
                state,
                state.entities.row(slot).uuid,
            ));
        }
        let end_fight = crate::end_fight::entity_fields(state, slot);
        if !before_allay.is_empty() || !end_fight.is_empty() {
            gathered.push((
                index,
                EntityCaptureExtras {
                    before_allay,
                    end_fight,
                },
            ));
        }
    }
    gathered
}

pub(super) fn capture_extras_for(
    extras: &[(usize, EntityCaptureExtras)],
    index: usize,
) -> Option<&EntityCaptureExtras> {
    extras
        .binary_search_by_key(&index, |(slot_index, _)| *slot_index)
        .ok()
        .map(|position| &extras[position].1)
}

/// Group records by chunk in the order given.
pub(super) fn group_entity_records(
    records: impl IntoIterator<Item = Option<((i32, i32), mc_data::entity_nbt::VanillaEntity)>>,
) -> std::collections::BTreeMap<(i32, i32), mc_world::anvil::EntityChunk> {
    let mut entities: std::collections::BTreeMap<(i32, i32), mc_world::anvil::EntityChunk> =
        std::collections::BTreeMap::new();
    for ((cx, cz), record) in records.into_iter().flatten() {
        entities
            .entry((cx, cz))
            .or_insert_with(|| mc_world::anvil::EntityChunk {
                x: cx,
                z: cz,
                entities: Vec::new(),
            })
            .entities
            .push(record);
    }
    entities
}

/// Read one live entity through the same authoritative projection as checkpoints.
pub(crate) fn entity_data_record(
    state: &TickState,
    slot: crate::entities::EntitySlot,
) -> Option<mc_data::entity_nbt::VanillaEntity> {
    let extras = entity_capture_extras(state, &[slot]);
    let view = EntityCaptureView {
        entities: &state.entities,
        registry: &state.registry,
        tick: crate::command_context::execution_tick(state),
    };
    entity_capture_record(&view, slot, capture_extras_for(&extras, 0)).map(|(_, record)| record)
}

/// One non-player entity's vanilla checkpoint record and its chunk, or `None`
/// for players, corpses (a row on the dying clock is a durable removal, see
/// `EntityStore::begin_dying`) and entity types without a vanilla contract.
/// Other dead non-player rows must be removed before checkpoint capture.
pub(super) fn entity_capture_record(
    view: &EntityCaptureView<'_>,
    slot: crate::entities::EntitySlot,
    extras: Option<&EntityCaptureExtras>,
) -> Option<((i32, i32), mc_data::entity_nbt::VanillaEntity)> {
    use crate::entities::EntityKind;
    let body = view.entities.body(slot);
    let row = view.entities.row(slot);
    let type_id = match body.kind {
        EntityKind::Mob { type_id }
        | EntityKind::Item { type_id }
        | EntityKind::ExperienceOrb { type_id } => type_id,
        EntityKind::Player { .. } => return None,
    };
    if view.entities.is_dying(body.id) {
        return None;
    }
    debug_assert!(body.alive, "dead non-corpse row reached checkpoint capture");
    let name = view.registry.entity_type_name(type_id)?.to_owned();
    let tick = view.tick;
    let rot = view.entities.rot(slot);
    let pos = view.entities.pos(slot);
    let vel = view.entities.vel(slot);
    let sheep_wool = (name == "minecraft:sheep").then(|| crate::tick::wool_of(&row.appearance));
    let ageable = view.registry.blueprint(type_id).is_some_and(|blueprint| {
        blueprint.capabilities.ageable
            || blueprint
                .goals
                .iter()
                .any(|goal| goal.kind == mc_blueprint::GoalKind::Breed)
    });
    let mut extra_fields = row
        .villager
        .as_ref()
        .map(|villager| {
            crate::villager::persistence::villager_to_fields(&view.registry.items, villager, tick)
                .expect("live villager state satisfies persistence invariants")
        })
        .unwrap_or_default();
    if name == mc_data::entity_types::HORSE
        && let Some((_, mc_data::entity_data_value::EntityDataValue::VarInt(variant))) = row
            .appearance
            .extra
            .iter()
            .find(|(index, _)| *index == crate::entity_loot::horse::VARIANT)
    {
        extra_fields.push(("Variant".into(), mc_nbt::Tag::Int(*variant)));
    }
    if name == "minecraft:snow_golem" {
        extra_fields.push((
            "Pumpkin".into(),
            mc_nbt::Tag::Byte(i8::from(
                crate::entity_life::snow_golem_pumpkin_flags(&row.appearance) & 0x10 != 0,
            )),
        ));
    }
    if crate::entity_life::uses_is_baby(&name) && row.villager.is_none() {
        extra_fields.push((
            "IsBaby".into(),
            mc_nbt::Tag::Byte(i8::from(row.appearance.baby)),
        ));
    }
    if let Some(registry) = mc_blueprint::variant_registry(&name)
        && let Some(variant) = row.appearance.extra.iter().find_map(|(index, value)| {
            let id = match (name.as_str(), *index, value) {
                (
                    mc_blueprint::VARIANT_CHICKEN,
                    mc_blueprint::CHICKEN_VARIANT_DATA_INDEX,
                    mc_data::entity_data_value::EntityDataValue::ChickenVariant(id),
                )
                | (
                    mc_blueprint::VARIANT_COW,
                    mc_blueprint::COW_VARIANT_DATA_INDEX,
                    mc_data::entity_data_value::EntityDataValue::CowVariant(id),
                )
                | (
                    mc_blueprint::VARIANT_PIG,
                    mc_blueprint::PIG_VARIANT_DATA_INDEX,
                    mc_data::entity_data_value::EntityDataValue::PigVariant(id),
                )
                | (
                    mc_blueprint::VARIANT_ZOMBIE_NAUTILUS,
                    mc_blueprint::ZOMBIE_NAUTILUS_VARIANT_DATA_INDEX,
                    mc_data::entity_data_value::EntityDataValue::ZombieNautilusVariant(id),
                ) => *id,
                _ => return None,
            };
            mc_data::required_registry_entry(registry, id)
        })
    {
        extra_fields.push((
            "variant".into(),
            mc_nbt::Tag::String(variant.as_str().into()),
        ));
    }
    extra_fields.extend(
        crate::journal::EntityStateImage::from_row(body, row).to_fields(&view.registry.blocks),
    );
    if type_id & mc_blueprint::CUSTOM_TYPE_FLAG != 0 {
        let presentation = view
            .registry
            .entity_type_name(mc_blueprint::wire_type_id(type_id))?;
        extra_fields.push((
            "krasnokamen:Presentation".into(),
            mc_nbt::Tag::String(presentation.into()),
        ));
    }
    if let Some(extras) = extras {
        extra_fields.extend(extras.before_allay.iter().cloned());
    }
    if let Some(allay) = &row.allay {
        extra_fields.extend(crate::allay::to_fields(allay, &view.registry.items));
    }
    if let Some(vehicle) = &row.entity_life.vehicle {
        extra_fields.extend(crate::vehicles::to_fields(vehicle, &view.registry.items));
    }
    extra_fields.extend(crate::mounts::persistence::cargo_to_fields(
        &row.entity_life.mount,
        &view.registry.items,
        &name,
    ));
    extra_fields.extend(
        crate::entity_loot::equipment_to_fields(
            &view.registry.items,
            &row.appearance.equipment,
            &row.loot,
        )
        .expect("live entity equipment satisfies persistence invariants"),
    );
    if let Some(name) = &row.appearance.custom_name {
        extra_fields.push(("CustomName".into(), name.to_nbt()));
    }
    extra_fields.push((
        "CustomNameVisible".into(),
        mc_nbt::Tag::Byte(i8::from(row.appearance.custom_name_visible)),
    ));
    if let Some(extras) = extras {
        extra_fields.extend(extras.end_fight.iter().cloned());
    }
    if !row.opaque_entity_fields.is_empty() {
        let (_, opaque) = mc_nbt::read_named(&mut row.opaque_entity_fields.as_slice())
            .expect("validated retained entity fields");
        if let mc_nbt::Tag::Compound(fields) = opaque {
            for (key, value) in fields {
                if !(row.projectile.as_ref().is_some_and(|projectile| {
                    crate::projectiles::persistence::owns_field(projectile.kind, &key)
                }) || row.villager.is_some() && crate::villager::persistence::owns_field(&key)
                    || extra_fields.iter().any(|(known, _)| known == &key))
                {
                    extra_fields.push((key, value));
                }
            }
        }
    }
    let tadpole = name == "minecraft:tadpole";
    let mut record = mc_data::entity_nbt::VanillaEntity {
        id: name,
        uuid: row.uuid,
        pos,
        // Core velocities are blocks/second; vanilla NBT Motion is blocks/tick.
        motion: vel.map(|component| component / 20.0),
        yaw: rot[0],
        pitch: rot[1],
        on_ground: view.entities.ground(slot),
        health: row.health,
        age: if tadpole {
            row.entity_life.age_lock.tadpole_age.min(i32::MAX as u32) as i32
        } else if ageable {
            if row.entity_life.child_ticks != 0 {
                -(row.entity_life.child_ticks.min(i32::MAX as u32) as i32)
            } else {
                row.breed_cooldown.min(i32::MAX as u32) as i32
            }
        } else if row.age == crate::entities::ITEM_AGE_NEVER {
            i32::from(i16::MIN)
        } else {
            row.age.min(i32::MAX as u32) as i32
        },
        breed_cooldown: row.breed_cooldown as i32,
        pickup_delay: body.pickup_delay as i32,
        item: row
            .item
            .as_deref()
            .map(crate::entities::StackRow::full_stack),
        experience_orb: row.appearance.experience_orb,
        sheep_wool,
        active_effects: crate::journal::active_effects_to_nbt(&row.active_effects),
        absorption_amount: row.active_effects.absorption,
        wire_id: entity_id_int(body.id),
        extra_fields,
    };
    crate::item_frame::capture(&mut record, &row.appearance);
    crate::painting::capture(&mut record, &row.appearance, view.registry);
    if let Some(projectile) = &row.projectile {
        record
            .extra_fields
            .retain(|(key, _)| !crate::projectiles::persistence::owns_field(projectile.kind, key));
        record.age = projectile.ground_age(row.age).min(i32::MAX as u32) as i32;
        for (key, value) in
            crate::projectiles::persistence::to_fields(projectile, &view.registry.items, row.age)
        {
            if key == "Item" {
                record.item = Some(projectile.stack.clone());
            } else {
                record.extra_fields.push((key, value));
            }
        }
    }
    // Floor division: truncation files negative-coordinate entities
    // under the wrong chunk/region (vanilla keys by floor).
    let (cx, cz) = (
        (pos[0].floor() as i32).div_euclid(16),
        (pos[2].floor() as i32).div_euclid(16),
    );
    Some(((cx, cz), record))
}

/// Full player record for journal/checkpoint from live state: fold the open
/// menu back (as if closed) so carried/grid rejoin the inventory.
/// Full player record for journal/checkpoint from live state: real
/// custody, never folded. Inventory 41 + cursor + open crafting grid ride as
/// separate stacks; nothing is merged or dropped during serialization.
pub(crate) fn player_record_for(
    state: &TickState,
    id: EntityId,
    tick: u64,
) -> Option<crate::journal::ReplayPlayer> {
    player_record(state, id, tick, true)
}

pub(crate) fn player_data_tag(state: &TickState, id: EntityId) -> Result<mc_nbt::Tag, CoreError> {
    let record = player_record(
        state,
        id,
        crate::command_context::execution_tick(state),
        false,
    )
    .ok_or_else(|| CoreError::Storage("Player is unavailable".into()))?;
    crate::journal::player_query_tag(&record, &state.registry.items)
}

pub(super) fn player_record(
    state: &TickState,
    id: EntityId,
    tick: u64,
    include_statistics: bool,
) -> Option<crate::journal::ReplayPlayer> {
    if state.entity_session_locked(id) {
        return None;
    }
    let slot = state.entities.slot_of_any(id)?;
    let player = state.players.get(&id)?;
    let rot = state.entities.rot(slot);
    // Window 0 lives in `inventory_menu`; container windows in `open`.
    let menu = player.open.as_ref().unwrap_or(&player.inventory_menu);
    let (carried, grid) = (menu.carried.clone(), menu.grid.clone());
    Some(crate::journal::ReplayPlayer {
        opaque_player_fields: crate::entity_loot::player_attributes_to_opaque(
            &player.opaque_player_fields,
            &state.entities.row(slot).loot.attributes,
        )
        .ok()?,
        statistics: if include_statistics {
            player.statistics.at_tick(tick)
        } else {
            Default::default()
        },
        advancement_progress: player.advancement_progress.clone(),
        unlocked_recipes: player.unlocked_recipes.clone(),
        dimension: state.dimension,
        pos: state.entities.pos(slot),
        yaw: rot[0],
        pitch: rot[1],
        health: player.vitals.health,
        food: player.vitals.food,
        saturation: player.vitals.saturation,
        exhaustion: player.vitals.exhaustion,
        air: player.vitals.air,
        experience_level: player.vitals.experience.level,
        experience_progress: player.vitals.experience.progress,
        experience_total: player.vitals.experience.total,
        game_mode: player.game_mode as u8,
        selected: player.inventory.selected,
        inventory: player.inventory.slots.clone(),
        carried,
        grid,
        respawn: player.respawn_point,
        respawn_dimension: player.respawn_dimension,
        respawn_forced: player.respawn_forced,
        respawn_yaw: player.respawn_yaw,
        respawn_pitch: player.respawn_pitch,
        active_effects: player.active_effects.clone(),
        current_impulse_impact_pos: player.current_impulse_impact_pos,
        fall_flying: player.fall_flying,
        enchantment_seed: player.enchantment_seed,
        enchantment_offer_seed: player.enchantment_offer_seed,
        warden_warning: player.warden_warning,
        burn_ticks: state.entities.body(slot).burn_ticks,
        fire_contact_ticks: player.fire_contact_ticks,
        portal: state.entities.row(slot).entity_life.portal,
        tick,
    })
}

#[cfg(test)]
#[path = "capture_tests.rs"]
mod tests;
