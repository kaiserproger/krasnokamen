//! Prepared command block-entity images, installed after old-container removal.
use crate::boundary::BlockPos;
use crate::tick::{BlockEntityState, TickState};
use mc_data::block_entity_kinds::BlockEntityKind;
use mc_nbt::Tag;
use std::sync::Arc;

#[derive(Debug, Clone)]
pub(crate) struct Prepared {
    fields: Vec<(String, Tag)>,
    storage: Option<BlockEntityState>,
}

impl Prepared {
    pub(crate) fn tag_at(&self, pos: BlockPos) -> Tag {
        let mut fields = self.fields.clone();
        fields.extend([
            ("x".into(), Tag::Int(pos.x)),
            ("y".into(), Tag::Int(pos.y)),
            ("z".into(), Tag::Int(pos.z)),
        ]);
        Tag::Compound(fields)
    }
}

pub(crate) fn prepare(
    state: &TickState,
    block: u32,
    bytes: Option<&[u8]>,
) -> Result<Option<Prepared>, String> {
    let Some(bytes) = bytes else {
        return Ok(None);
    };
    let Some(kind) = state
        .registry
        .blocks
        .by_id(mc_world::BlockStateId(block))
        .and_then(|block| BlockEntityKind::for_block(block.block.id.path()))
    else {
        return Ok(None);
    };
    let Tag::Compound(fields) =
        mc_nbt::read_network(&mut &*bytes).map_err(|error| error.to_string())?
    else {
        return Err("Block entity data must be a compound".into());
    };
    let image = prepare_fields(state, kind, fields)?;
    let fields = &image.fields;
    // Resident hydration must never quarantine a chunk because a command supplied malformed data.
    let mut normalized = Vec::new();
    mc_nbt::write_network(&mut normalized, &Tag::Compound(fields.clone()))
        .map_err(|error| error.to_string())?;
    match kind {
        BlockEntityKind::SculkSensor
        | BlockEntityKind::CalibratedSculkSensor
        | BlockEntityKind::SculkCatalyst => crate::sculk::validate_record(&normalized)?,
        BlockEntityKind::SculkShrieker => crate::shrieker::validate_record(&normalized)?,
        BlockEntityKind::Beehive => {
            crate::bees::Hive::decode(&normalized).map_err(|error| error.to_string())?;
        }
        BlockEntityKind::Jukebox => {
            crate::jukebox::Jukebox::decode(&normalized, &state.registry.items)
                .map_err(|error| error.to_string())?;
        }
        BlockEntityKind::MobSpawner => {
            crate::monster_spawner::Spawner::decode(&normalized, &state.registry)?;
        }
        BlockEntityKind::TrialSpawner => {
            crate::trial_spawner::Spawner::decode(&normalized, &state.registry.items)?;
        }
        _ => {}
    }
    Ok(Some(image))
}

// A command's NBT can precede a second slot edit in this tick. Even if
// the final inventory equals the last WAL image, it must accompany that
// NBT. An unopened loot source has no live slots to publish.
fn journal_command_image(state: &mut TickState, pos: BlockPos, bytes: Vec<u8>) {
    let cell = (pos.x, pos.y, pos.z);
    state.journaled_block_entities.remove(&cell);
    state.opaque_changes.push((pos, Some(bytes)));
    state.block_entities.mark_dirty(cell);
}

pub(crate) fn install(state: &mut TickState, pos: BlockPos, mut image: Prepared) {
    let cell = (pos.x, pos.y, pos.z);
    let wakes = crate::command_blocks::wakes_on_load(&image.fields);
    image.fields.extend([
        ("x".into(), Tag::Int(pos.x)),
        ("y".into(), Tag::Int(pos.y)),
        ("z".into(), Tag::Int(pos.z)),
    ]);
    let mut bytes = Vec::new();
    mc_nbt::write_network(&mut bytes, &Tag::Compound(image.fields))
        .expect("validated block entity image");
    state.block_entities.remove(&cell);
    state.brewing.remove(&cell);
    state.crafters.remove(&cell);
    state.lecterns.remove(&cell);
    state.jukeboxes.remove(&cell);
    state.hives.remove(&cell);
    state.campfires.remove(&cell);
    state.trial_spawners.remove(&cell);
    state.vaults.remove(&cell);
    state.world.install_command_block_entity(pos, bytes.clone());
    if let Some(storage) = image.storage {
        state.block_entities.insert(cell, storage);
    }
    crate::monster_spawner::forget(&mut state.monster_spawners, pos);
    journal_command_image(state, pos, bytes);
    state.world.mark_block_entity_visible(pos);
    publish(state, pos);
    if wakes {
        crate::command_blocks::loaded(state, pos);
    }
}

/// Viewers already hold the chunk, so the installed image reaches them as the same
/// client record a later chunk send would carry (the block update alone leaves e.g. a
/// sign's text empty until the chunk is re-sent).
fn publish(state: &mut TickState, pos: BlockPos) {
    let Some(block) = state.world.block_at(pos.x, pos.y, pos.z) else {
        return;
    };
    let Some(kind) = state
        .registry
        .blocks
        .by_id(mc_world::BlockStateId(block))
        .and_then(|block| BlockEntityKind::for_block(block.block.id.path()))
    else {
        return;
    };
    let Some(chunk) = state.world.chunk(crate::boundary::ChunkPos {
        x: pos.x.div_euclid(16),
        z: pos.z.div_euclid(16),
    }) else {
        return;
    };
    let Some(record) = mc_world::wire::client_block_entities(chunk, &state.registry.blocks)
        .into_iter()
        .find(|record| record.pos == pos)
    else {
        return;
    };
    let viewers: Vec<_> = state
        .players
        .values()
        .map(|player| player.connection)
        .collect();
    for viewer in viewers {
        // Reliable player changes precede ordinary world-update fanout.
        // Create the client block entity before sending its data.
        state.push_player(
            viewer,
            crate::boundary::PlayerChange::BlockResynced {
                position: pos,
                block,
            },
        );
        state.push_player(
            viewer,
            crate::boundary::PlayerChange::BlockEntityData {
                position: pos,
                block_entity_type: kind.protocol_id(),
                nbt: record.nbt.clone(),
            },
        );
    }
}

fn prepare_fields(
    state: &TickState,
    kind: BlockEntityKind,
    mut fields: Vec<(String, Tag)>,
) -> Result<Prepared, String> {
    fields.retain(|(name, _)| !matches!(name.as_str(), "id" | "x" | "y" | "z"));
    fields.push(("id".into(), Tag::String(kind.vanilla_id().into())));
    mc_data::storage_blocks::validate(&fields, &state.registry.items)?;
    if matches!(
        kind,
        BlockEntityKind::Chest | BlockEntityKind::TrappedChest | BlockEntityKind::Barrel
    ) && fields
        .iter()
        .any(|(key, _)| matches!(key.as_str(), "LootTable" | "LootTableSeed"))
    {
        // Use the same table identifier and seed types as the stored image.
        mc_world::anvil::chunk_nbt::decode_chest(&fields, &state.registry.items)
            .map_err(|error| error.to_string())?;
    }
    mc_data::trial_nbt::validate(&fields, Some(&state.registry.items))?;
    if kind == BlockEntityKind::Conduit {
        mc_data::conduit_nbt::target(&fields)?;
    }
    let storage = if matches!(
        kind,
        BlockEntityKind::Furnace | BlockEntityKind::Smoker | BlockEntityKind::BlastFurnace
    ) {
        let furnace = mc_world::anvil::chunk_nbt::decode_furnace(&fields, &state.registry.items)
            .map_err(|error| error.to_string())?;
        Some(BlockEntityState {
            slots: furnace
                .slots
                .iter()
                .map(crate::tick::furnace_slot_to_stack)
                .collect(),
            furnace: Some(mc_inventory::furnace::FurnaceState {
                lit_remaining: i32::from(furnace.burn_remaining),
                lit_total: i32::from(furnace.burn_total),
                cook_progress: i32::from(furnace.cook_progress),
                cook_total: i32::from(furnace.cook_total),
                recipes_used: Arc::new(furnace.recipes_used),
            }),
        })
    } else if kind == BlockEntityKind::DecoratedPot {
        Some(BlockEntityState {
            slots: crate::special_storage::decode(&fields, &state.registry.items)?,
            furnace: None,
        })
    } else if kind == BlockEntityKind::ChiseledBookshelf {
        Some(BlockEntityState {
            slots: mc_data::storage_blocks::decode_slots(&fields, &state.registry.items, 6)?,
            furnace: None,
        })
    } else if let Some(size) = kind.inventory_size() {
        Some(BlockEntityState {
            slots: mc_data::storage_blocks::decode_slots(&fields, &state.registry.items, size)?,
            furnace: None,
        })
    } else {
        None
    };
    Ok(Prepared { fields, storage })
}

#[path = "command_block_entity_data.rs"]
pub(crate) mod data;
