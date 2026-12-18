//! Chiseled bookshelf storage (vanilla 6-slot, books only).
use mc_data::ItemStack;
use mc_data::block_entity_kinds::BlockEntityKind;
use mc_nbt::Tag;

use crate::boundary::{BlockPos, ChangeSet, PlayerChange};
use crate::tick::TickState;
use mc_domain::{EntityId, Hand};

pub(crate) fn is_chiseled(path: &str) -> bool {
    BlockEntityKind::for_block(path) == Some(BlockEntityKind::ChiseledBookshelf)
}

fn key(pos: BlockPos) -> (i32, i32, i32) {
    (pos.x, pos.y, pos.z)
}

fn at(state: &TickState, pos: BlockPos) -> Option<&mc_world::BlockState> {
    state.registry.blocks.by_id(mc_world::BlockStateId(
        state.world.block_at(pos.x, pos.y, pos.z)?,
    ))
}

fn prop<'a>(block: &'a mc_world::BlockState, name: &str) -> Option<&'a str> {
    block
        .properties
        .iter()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.as_str())
}

/// Vanilla BOOKSHELF_BOOKS tag (bookshelf_books.json, 26.1.2 data).
fn accepts(state: &TickState, stack: &ItemStack) -> bool {
    !stack.is_empty()
        && state.registry.tags.contains_raw_id(
            mc_data::tags::ITEM_REGISTRY,
            "minecraft:bookshelf_books",
            stack.item_id as i32,
        )
}

/// Comparator output (ChiseledBookShelfBlock.getAnalogOutputSignal,
/// 26.1.2): getLastInteractedSlot() + 1 (block entity field, -1 when never
/// touched). This is the last slot the player added to or removed from —
/// not the filled count.
/// Persisted bookshelf contents for the hydration owner; live custody wins.
pub(crate) fn decode_chunk(
    inventories: &crate::redstone::custody::BlockEntities,
    registry: &crate::registry::CoreRegistry,
    chunk: &mc_world::Chunk,
) -> Result<crate::tick::CellRecords<Vec<ItemStack>>, String> {
    let mut decoded = Vec::new();
    for (pos, bytes) in &chunk.block_entities {
        if inventories.contains_key(&key(*pos))
            || chunk
                .get_block(
                    pos.x.rem_euclid(16) as u8,
                    pos.y,
                    pos.z.rem_euclid(16) as u8,
                )
                .and_then(|id| registry.blocks.by_id(id))
                .is_none_or(|block| !is_chiseled(block.block.id.path()))
        {
            continue;
        }
        let fail = |error: &dyn std::fmt::Display| format!("chiseled_bookshelf {pos:?}: {error}");
        let Tag::Compound(fields) =
            mc_nbt::read_network(&mut bytes.as_slice()).map_err(|e| fail(&e))?
        else {
            return Err(fail(&"expected compound"));
        };
        let slots = mc_data::storage_blocks::decode_slots(&fields, &registry.items, 6)
            .map_err(|e| fail(&e))?;
        decoded.push((key(*pos), slots));
    }
    Ok(decoded)
}
pub(crate) fn comparator(state: &TickState, pos: BlockPos) -> u8 {
    let chunk = state.world.chunk(crate::boundary::ChunkPos {
        x: pos.x.div_euclid(16),
        z: pos.z.div_euclid(16),
    });
    let slot = chunk
        .and_then(|chunk| chunk.block_entities.get(&pos))
        .and_then(|bytes| mc_nbt::read_network(&mut bytes.as_slice()).ok())
        .and_then(|tag| {
            if let Tag::Compound(fields) = tag {
                Some(fields)
            } else {
                None
            }
        })
        .and_then(|fields| {
            fields.iter().find_map(|(name, tag)| {
                if name == "last_interacted_slot" {
                    if let Tag::Int(v) = tag {
                        Some(*v)
                    } else {
                        None
                    }
                } else {
                    None
                }
            })
        })
        .unwrap_or(-1);
    (slot + 1).clamp(0, 6) as u8
}

fn sync_occupied(state: &mut TickState, pos: BlockPos) {
    let Some(current) = state.world.block_at(pos.x, pos.y, pos.z) else {
        return;
    };
    let Some(block) = state.registry.blocks.by_id(mc_world::BlockStateId(current)) else {
        return;
    };
    let occupied: Vec<bool> = state
        .block_entities
        .get(&key(pos))
        .map(|record| record.slots.iter().map(|s| !s.is_empty()).collect())
        .unwrap_or_default();
    if occupied.len() < 6 {
        return;
    }
    let mut properties = block.properties.clone();
    for (i, full) in occupied.iter().enumerate() {
        let name = format!("slot_{i}_occupied");
        if let Some((_, value)) = properties.iter_mut().find(|(k, _)| *k == name) {
            *value = if *full { "true".into() } else { "false".into() };
        }
    }
    let Some(next) = state
        .registry
        .blocks
        .by_name_and_props(&block.block.id, &properties)
    else {
        return;
    };
    state.write_block(pos, next.0);
}

pub(crate) fn uses_front(
    state: &TickState,
    actor: EntityId,
    block: &mc_world::BlockState,
    face: u8,
) -> bool {
    is_chiseled(block.block.id.path())
        && matches!(
            (prop(block, "facing"), face),
            (Some("north"), 2) | (Some("south"), 3) | (Some("west"), 4) | (Some("east"), 5)
        )
        && !crate::tick::secondary_use(state, actor)
}

/// Insert one book or take the existing stack (top row = slots 0-2, bottom = 3-5).
pub(crate) fn use_on(
    state: &mut TickState,
    actor: EntityId,
    hand: Hand,
    pos: BlockPos,
    face: u8,
    cursor: [f32; 3],
    changes: &mut ChangeSet,
) -> bool {
    let Some(block) = at(state, pos) else {
        return false;
    };
    if !uses_front(state, actor, block, face) {
        return false;
    }
    let u = match face {
        2 => 1.0 - cursor[0],
        3 => cursor[0],
        4 => cursor[2],
        _ => 1.0 - cursor[2],
    };
    // SelectableSlotContainer default (26.1.2): section(f, n) =
    // clamp(floor(f * 16 / (16 / n)), 0, n - 1); index = col + row * 3
    // with row from (1 - y) over 2 rows, col from u over 3 columns.
    let section =
        |f: f32, n: i32| ((f * 16.0 / (16.0 / n as f32)).floor() as i32).clamp(0, n - 1) as usize;
    let col = section(u, 3);
    let row = section(1.0 - cursor[1], 2);
    let index = col + row * 3;
    let Some(player) = state.players.get(&actor) else {
        return true;
    };
    if player.spectator() || player.vitals.is_dead() {
        return true;
    }
    let connection = player.connection;
    let record = state.block_entities.get(&key(pos));
    if record.is_some_and(|record| record.slots.len() != 6) {
        return true;
    }
    let effects = if let Some(record) = record.filter(|record| !record.slots[index].is_empty()) {
        if hand != Hand::Main {
            return false;
        }
        if crate::plugin_inventories::has_reservations_for_block(state, pos) {
            let mut remaining = record.slots.clone();
            remaining[index] = ItemStack::EMPTY;
            if crate::plugin_inventories::below_block_floors(state, pos, &remaining) {
                return true;
            }
        }
        let slot = &mut state.block_entities.get_mut(&key(pos)).unwrap().slots[index];
        let book = std::mem::replace(slot, ItemStack::EMPTY);
        state
            .players
            .get_mut(&actor)
            .unwrap()
            .receive_stack(&state.registry.item_rules(), book)
    } else {
        let held = &player.inventory.slots[crate::tick::held_slot_index(player, hand)];
        if !accepts(state, held) {
            return hand == Hand::Main;
        }
        if crate::tick::held_debit_below_floor(state, actor, hand, 1) {
            return true;
        }
        let mut book = held.clone();
        book.count = 1;
        state
            .block_entities
            .get_or_insert_with(key(pos), || crate::tick::BlockEntityState {
                slots: vec![ItemStack::EMPTY; 6],
                furnace: None,
            })
            .slots[index] = book;
        state.players.get_mut(&actor).unwrap().consume_held(hand, 1)
    };
    crate::tick::apply_player_effects(state, connection, actor, effects, changes);
    state.world.mark_block_entity_dirty(pos);
    sync_occupied(state, pos);
    for delta in [(0, 0, 0), (1, 0, 0), (-1, 0, 0), (0, 0, 1), (0, 0, -1)] {
        crate::redstone::schedule_cell(
            state,
            BlockPos {
                x: pos.x + delta.0,
                y: pos.y + delta.1,
                z: pos.z + delta.2,
            },
            1,
            0,
        );
    }
    persist(state, pos, index as i32);
    true
}

fn persist(state: &mut TickState, pos: BlockPos, last_slot: i32) {
    let Some(record) = state.block_entities.get(&key(pos)) else {
        return;
    };
    let mut fields = vec![
        (
            "id".into(),
            Tag::String(BlockEntityKind::ChiseledBookshelf.vanilla_id().into()),
        ),
        ("x".into(), Tag::Int(pos.x)),
        ("y".into(), Tag::Int(pos.y)),
        ("z".into(), Tag::Int(pos.z)),
    ];
    mc_data::storage_blocks::encode_items(&mut fields, &record.slots, &state.registry.items);
    fields.push(("last_interacted_slot".into(), Tag::Int(last_slot)));
    let mut nbt = Tag::Compound(fields);
    let mut bytes = Vec::new();
    mc_nbt::write_network(&mut bytes, &nbt).expect("chiseled shelf NBT encodes");
    state
        .world
        .set_opaque_block_entity(pos, Some(bytes.clone()));
    state.opaque_changes.push((pos, Some(bytes)));
    // Persist full custody; observers only need the public comparator state.
    if let Tag::Compound(fields) = &mut nbt {
        fields.retain(|(key, _)| key != "Items");
    }
    state.world.mark_block_entity_visible(pos);
    let viewers: Vec<_> = state.players.values().map(|p| p.connection).collect();
    for connection in viewers {
        state.push_player(
            connection,
            PlayerChange::BlockEntityData {
                position: pos,
                block_entity_type: BlockEntityKind::ChiseledBookshelf.protocol_id(),
                nbt: nbt.clone(),
            },
        );
    }
}
