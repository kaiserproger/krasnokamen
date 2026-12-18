use super::*;
use crate::world::ChunkWorld;
use std::sync::{Arc, LazyLock};

const HOPPER: BlockPos = BlockPos { x: 3, y: 201, z: 3 };

fn state() -> TickState {
    state_with_dir(None, true)
}

fn state_with_dir(dir: Option<std::path::PathBuf>, clear: bool) -> TickState {
    static REGISTRY: LazyLock<Arc<CoreRegistry>> =
        LazyLock::new(|| Arc::new(CoreRegistry::load(None).unwrap()));
    let registry = Arc::clone(&REGISTRY);
    let generator = Arc::new(mc_worldgen::TerrainGenerator::new(
        42,
        Arc::clone(&registry.blocks),
    ));
    let air = mc_world::BlockStateId(registry.states.air);
    let world = if let Some(dir) = &dir {
        let config = crate::CoreConfig::new(dir.clone(), 42);
        ChunkWorld::new_native(
            42,
            crate::native_checkpoint::tests::fixture_store(&config).unwrap(),
            crate::native_checkpoint::dimension_id(crate::dimensions::Dimension::Overworld),
            generator,
            &registry,
            air,
            [3, 201, 3],
            mc_world::OVERWORLD_GEOMETRY,
        )
    } else {
        ChunkWorld::new(
            42,
            generator,
            &registry,
            air,
            [3, 201, 3],
            mc_world::OVERWORLD_GEOMETRY,
        )
    };
    let mut state = TickState::new(registry, world, 0, 512);
    if let Some(dir) = dir {
        crate::native_checkpoint::tests::restore_fixture_clock(
            &mut state,
            &crate::CoreConfig::new(dir, 42),
        )
        .unwrap();
    }
    state
        .world
        .ensure_blocking(&[(ChunkPos { x: 0, z: 0 }, 0)].into_iter().collect());
    assert!(
        state.world.load_errors().next().is_none(),
        "{:?}",
        state.world.load_errors().next()
    );
    state
        .tickets
        .insert("containers-test".into(), (ChunkPos { x: 0, z: 0 }, 0));
    state.refresh_active_chunks(state.tick);
    if clear {
        for x in 0..8 {
            for y in 200..205 {
                for z in 0..8 {
                    state.world.set_block(x, y, z, state.registry.states.air);
                }
            }
        }
    }
    state.world.fold_overlay();
    state
}

fn place(state: &mut TickState, pos: BlockPos, name: &str, props: &[(&str, &str)]) {
    let id = Identifier::parse(format!("minecraft:{name}")).unwrap();
    let block = state.registry.blocks.block(&id).unwrap();
    let mut properties = state
        .registry
        .blocks
        .by_id(block.default)
        .unwrap()
        .properties
        .clone();
    for (key, value) in props {
        properties
            .iter_mut()
            .find(|(name, _)| name == key)
            .unwrap()
            .1 = (*value).into();
    }
    let block = state
        .registry
        .blocks
        .by_name_and_props(&id, &properties)
        .unwrap()
        .0;
    state.world.set_block(pos.x, pos.y, pos.z, block);
    state.world.fold_overlay();
    register(state, pos);
}

fn item(state: &TickState, name: &str, count: i32) -> ItemStack {
    ItemStack::new(item_id(state, name).unwrap(), count)
}

fn set_slot(state: &mut TickState, pos: BlockPos, index: usize, stack: ItemStack) {
    state.block_entities.get_mut(&key(pos)).unwrap().slots[index] = stack;
    inventory_changed(&mut state.redstone_containers, pos);
}

fn step(state: &mut TickState) {
    state.tick += 1;
    run(state, &mut Vec::new(), &mut Vec::new());
}

fn total(state: &TickState) -> i32 {
    let inventories: i32 = state
        .block_entities
        .values()
        .flat_map(|record| &record.slots)
        .map(|stack| stack.count.max(0))
        .sum();
    inventories
        + state
            .entities
            .slots()
            .filter(|slot| !state.merge_consumed_items.contains(slot))
            .filter_map(|slot| state.entities.row(slot).item.as_ref())
            .map(|stack| stack.count)
            .sum::<i32>()
}

#[test]
fn comparator_reads_item_frames_through_backing_block_in_all_horizontal_directions() {
    use super::super::{offset, signal::comparator_input};
    use mc_data::entity_data_value::EntityDataValue;

    let mut state = state();
    place(&mut state, HOPPER, "stone", &[]);
    for (direction, face) in [
        ((1, 0, 0), 5),
        ((-1, 0, 0), 4),
        ((0, 0, 1), 3),
        ((0, 0, -1), 2),
    ] {
        let comparator = offset(HOPPER, (-direction.0, 0, -direction.2)).unwrap();
        let position = offset(HOPPER, direction).unwrap();
        for glow in [false, true] {
            let empty =
                crate::item_frame::spawn(&mut state, position, face, glow, ItemStack::EMPTY)
                    .unwrap();
            assert_eq!(comparator_input(&state, comparator, direction), 0);
            state.remove_entity(state.entities.slot_of(empty).unwrap());

            let stack = item(&state, "diamond", 1);
            let frame = crate::item_frame::spawn(&mut state, position, face, glow, stack).unwrap();
            let slot = state.entities.slot_of(frame).unwrap();
            for rotation in 0..8 {
                let appearance = Arc::make_mut(&mut state.entities.row_mut(slot).appearance);
                appearance.extra.retain(|(index, _)| *index != 10);
                appearance
                    .extra
                    .push((10, EntityDataValue::VarInt(rotation)));
                assert_eq!(
                    comparator_input(&state, comparator, direction),
                    rotation as u8 + 1,
                );
            }
            Arc::make_mut(&mut state.entities.row_mut(slot).appearance).spawn_data =
                i32::from(face ^ 1);
            assert_eq!(comparator_input(&state, comparator, direction), 0);
            state.remove_entity(slot);
            assert_eq!(comparator_input(&state, comparator, direction), 0);
        }
    }
}

#[test]
fn hopper_pushes_and_pulls_once_then_waits_eight_ticks() {
    let mut state = state();
    let chest = super::super::offset(HOPPER, (1, 0, 0)).unwrap();
    let above = super::super::offset(HOPPER, (0, 1, 0)).unwrap();
    place(
        &mut state,
        HOPPER,
        "hopper",
        &[("facing", "east"), ("enabled", "true")],
    );
    place(&mut state, chest, "chest", &[]);
    place(&mut state, above, "barrel", &[]);
    let stone = item(&state, "stone", 3);
    set_slot(&mut state, HOPPER, 0, stone.clone());
    set_slot(&mut state, above, 0, stone);
    step(&mut state);
    assert_eq!(state.block_entities[&key(chest)].slots[0].count, 1);
    assert_eq!(state.block_entities[&key(above)].slots[0].count, 2);
    assert_eq!(state.block_entities[&key(HOPPER)].slots[0].count, 3);
    assert_eq!(
        state.redstone_containers.remaining(key(HOPPER), state.tick),
        8
    );
    for _ in 0..7 {
        step(&mut state);
    }
    assert_eq!(state.block_entities[&key(chest)].slots[0].count, 1);
    step(&mut state);
    assert_eq!(state.block_entities[&key(chest)].slots[0].count, 2);
    assert_eq!(total(&state), 6);
}

#[test]
fn hopper_composting_consumes_seeds_even_when_level_does_not_advance() {
    let mut state = state();
    let composter = super::super::offset(HOPPER, (0, -1, 0)).unwrap();
    place(
        &mut state,
        HOPPER,
        "hopper",
        &[("facing", "down"), ("enabled", "true")],
    );
    let mut advanced = 0;
    let mut unchanged = 0;
    for sample in 0..32 {
        place(&mut state, composter, "composter", &[("level", "1")]);
        let seed = item(&state, "wheat_seeds", 1);
        set_slot(&mut state, HOPPER, 0, seed);
        state.tick = sample * 8;
        step(&mut state);
        assert!(state.block_entities[&key(HOPPER)].slots[0].is_empty());
        match crate::composter::output_level(&state, composter) {
            Some(1) => unchanged += 1,
            Some(2) => advanced += 1,
            other => panic!("unexpected composter level: {other:?}"),
        }
    }
    assert!(
        unchanged > 0,
        "failed compost rolls must consume seeds without advancing"
    );
    assert!(
        advanced > 0,
        "successful compost rolls must advance the level"
    );
}

#[test]
fn hopper_composting_skips_ineligible_items_and_keeps_input_when_full() {
    let mut state = state();
    let composter = super::super::offset(HOPPER, (0, -1, 0)).unwrap();
    place(
        &mut state,
        HOPPER,
        "hopper",
        &[("facing", "down"), ("enabled", "true")],
    );
    place(&mut state, composter, "composter", &[("level", "0")]);
    let stone = item(&state, "stone", 1);
    let seed = item(&state, "wheat_seeds", 1);
    set_slot(&mut state, HOPPER, 0, stone);
    set_slot(&mut state, HOPPER, 1, seed.clone());
    step(&mut state);
    assert_eq!(state.block_entities[&key(HOPPER)].slots[0].count, 1);
    assert!(state.block_entities[&key(HOPPER)].slots[1].is_empty());
    assert_eq!(crate::composter::output_level(&state, composter), Some(1));

    place(&mut state, composter, "composter", &[("level", "7")]);
    set_slot(&mut state, HOPPER, 1, seed);
    state.tick = 8;
    step(&mut state);
    assert_eq!(state.block_entities[&key(HOPPER)].slots[1].count, 1);
    assert_eq!(crate::composter::output_level(&state, composter), Some(7));
}

#[test]
fn disabled_hopper_keeps_custody_without_restarting_cooldown() {
    let mut state = state();
    let chest = super::super::offset(HOPPER, (1, 0, 0)).unwrap();
    place(
        &mut state,
        HOPPER,
        "hopper",
        &[("facing", "east"), ("enabled", "false")],
    );
    place(&mut state, chest, "chest", &[]);
    let stone = item(&state, "stone", 2);
    set_slot(&mut state, HOPPER, 0, stone);
    state
        .redstone_containers
        .set_cooldown(key(HOPPER), 3, state.tick);
    for _ in 0..5 {
        step(&mut state);
    }
    assert_eq!(state.block_entities[&key(HOPPER)].slots[0].count, 2);
    assert!(
        state.block_entities[&key(chest)]
            .slots
            .iter()
            .all(ItemStack::is_empty)
    );
    assert_eq!(
        state.redstone_containers.remaining(key(HOPPER), state.tick),
        0
    );
}

#[test]
fn blocked_hopper_sleeps_until_a_neighbour_inventory_changes() {
    let mut state = state();
    let chest = super::super::offset(HOPPER, (1, 0, 0)).unwrap();
    place(&mut state, HOPPER, "hopper", &[("facing", "east")]);
    place(&mut state, chest, "chest", &[]);
    let stone = item(&state, "stone", 64);
    state
        .block_entities
        .get_mut(&key(chest))
        .unwrap()
        .slots
        .fill(stone.clone());
    let hopper_stone = item(&state, "stone", 2);
    set_slot(&mut state, HOPPER, 0, hopper_stone);

    step(&mut state);

    assert!(state.redstone_containers.sleeping.contains(&key(HOPPER)));
    assert_eq!(total(&state), 27 * 64 + 2);

    let chest_stone = item(&state, "stone", 63);
    set_slot(&mut state, chest, 0, chest_stone);
    assert!(!state.redstone_containers.sleeping.contains(&key(HOPPER)));
    step(&mut state);

    assert_eq!(state.block_entities[&key(chest)].slots[0].count, 64);
    assert_eq!(state.block_entities[&key(HOPPER)].slots[0].count, 1);
    assert_eq!(total(&state), 27 * 64 + 1);
    assert_eq!(
        state.redstone_containers.remaining(key(HOPPER), state.tick),
        8
    );
}

#[test]
fn hopper_lane_tracks_loaded_hoppers_without_container_scanning() {
    let mut state = state();
    place(&mut state, HOPPER, "hopper", &[]);
    assert_eq!(
        state.redstone_containers.hoppers,
        std::collections::BTreeSet::from([key(HOPPER)])
    );

    state
        .world
        .set_block(HOPPER.x, HOPPER.y, HOPPER.z, state.registry.states.air);
    state.world.fold_overlay();
    step(&mut state);

    assert!(state.redstone_containers.hoppers.is_empty());
    assert!(state.redstone_containers.cooldowns.is_empty());
}

#[test]
fn hopper_chain_to_chest_never_duplicates_or_moves_received_item_same_tick() {
    let mut state = state();
    let next = super::super::offset(HOPPER, (1, 0, 0)).unwrap();
    let chest = super::super::offset(next, (1, 0, 0)).unwrap();
    place(&mut state, HOPPER, "hopper", &[("facing", "east")]);
    place(&mut state, next, "hopper", &[("facing", "east")]);
    place(&mut state, chest, "chest", &[]);
    let stone = item(&state, "stone", 16);
    set_slot(&mut state, HOPPER, 0, stone);
    step(&mut state);
    assert_eq!(state.block_entities[&key(next)].slots[0].count, 1);
    assert!(state.block_entities[&key(chest)].slots[0].is_empty());
    for _ in 0..160 {
        step(&mut state);
        assert_eq!(total(&state), 16);
    }
    assert_eq!(state.block_entities[&key(chest)].slots[0].count, 16);
    assert!(
        state.block_entities[&key(HOPPER)]
            .slots
            .iter()
            .all(ItemStack::is_empty)
    );
    assert!(
        state.block_entities[&key(next)]
            .slots
            .iter()
            .all(ItemStack::is_empty)
    );
}

#[test]
fn blocked_push_and_partial_suction_preserve_components_and_counts() {
    let mut state = state();
    let chest = super::super::offset(HOPPER, (1, 0, 0)).unwrap();
    place(&mut state, HOPPER, "hopper", &[("facing", "east")]);
    place(&mut state, chest, "chest", &[]);
    let stone = item(&state, "stone", 64).with_custom_name("identity");
    state
        .block_entities
        .get_mut(&key(chest))
        .unwrap()
        .slots
        .fill(stone.clone());
    state
        .block_entities
        .get_mut(&key(HOPPER))
        .unwrap()
        .slots
        .fill(stone.clone());
    state.block_entities.get_mut(&key(HOPPER)).unwrap().slots[4].count = 63;
    let mut dropped = stone.clone();
    dropped.count = 10;
    let id = spawn_item_entity(&mut state, [3.5, 202.0, 3.5], dropped);
    let slot = state.entities.slot_of(id).unwrap();
    let before = total(&state);
    step(&mut state);
    assert_eq!(total(&state), before);
    assert_eq!(state.block_entities[&key(HOPPER)].slots[4].count, 64);
    let rest = state.entities.row(slot).item.as_ref().unwrap();
    assert_eq!(rest.count, 9);
    assert_eq!(rest.full_stack().custom_name, stone.custom_name);
    assert_eq!(
        state
            .entities
            .row(slot)
            .appearance
            .item
            .as_ref()
            .unwrap()
            .count,
        9
    );
    assert!(state.appearance_changed.contains(&id));
    assert!(!state.merge_consumed_items.contains(&slot));
}

#[test]
fn full_suction_is_staged_for_commit_and_cannot_be_collected_twice() {
    let mut state = state();
    place(&mut state, HOPPER, "hopper", &[]);
    let stone = item(&state, "stone", 7).with_custom_name("keep");
    let id = spawn_item_entity(&mut state, [3.5, 202.0, 3.5], stone.clone());
    let slot = state.entities.slot_of(id).unwrap();
    step(&mut state);
    assert!(state.merge_consumed_items.contains(&slot));
    assert_eq!(total(&state), 7);
    state
        .redstone_containers
        .set_cooldown(key(HOPPER), 0, state.tick);
    step(&mut state);
    assert_eq!(total(&state), 7);
    assert_eq!(state.block_entities[&key(HOPPER)].slots[0], stone);
    let (output, _, _) = crate::tick::run_tick(&mut state, &[]);
    assert!(output.changes.entities_removed.contains(&id));
    assert!(state.entities.slot_of(id).is_none());
}

#[test]
fn full_hopper_leaves_bowl_item_until_inventory_has_room() {
    let mut state = state();
    place(&mut state, HOPPER, "hopper", &[]);
    let dirt = item(&state, "dirt", 64);
    state
        .block_entities
        .get_mut(&key(HOPPER))
        .unwrap()
        .slots
        .fill(dirt.clone());
    let id = spawn_item_entity(&mut state, [3.5, 201.6875, 3.5], dirt.clone());
    let slot = state.entities.slot_of(id).unwrap();
    step(&mut state);
    assert!(!state.merge_consumed_items.contains(&slot));
    assert_eq!(state.entities.row(slot).item.as_ref().unwrap().count, 64);
    assert_eq!(total(&state), 384);
    let nearly_full = item(&state, "dirt", 63);
    set_slot(&mut state, HOPPER, 4, nearly_full);
    step(&mut state);
    assert_eq!(state.block_entities[&key(HOPPER)].slots[4].count, 64);
    assert_eq!(state.entities.row(slot).item.as_ref().unwrap().count, 63);
    assert_eq!(total(&state), 383);
    assert!(state.appearance_changed.contains(&id));
}

#[test]
fn hopper_solid_lid_prevents_entity_suction() {
    let mut state = state();
    place(&mut state, HOPPER, "hopper", &[]);
    let above = super::super::offset(HOPPER, (0, 1, 0)).unwrap();
    state
        .world
        .set_block(above.x, above.y, above.z, state.registry.states.stone);
    state.world.fold_overlay();
    let stone = item(&state, "stone", 2);
    spawn_item_entity(&mut state, [3.5, 202.0, 3.5], stone);
    step(&mut state);
    assert!(
        state.block_entities[&key(HOPPER)]
            .slots
            .iter()
            .all(ItemStack::is_empty)
    );
    assert!(state.merge_consumed_items.is_empty());
}

/// Vanilla 26.3 `HopperBlockEntity.suckInItems`: a full-collision block above
/// a grid-aligned hopper blocks entity suction unless it is tagged
/// `does_not_block_hoppers`, whose 26.3 contents are exactly `#beehives`
/// (`beehive` + `bee_nest`). Stone (existing test above) still blocks.
#[test]
fn hopper_beehives_do_not_block_entity_suction() {
    for hive in ["beehive", "bee_nest"] {
        let mut state = state();
        place(&mut state, HOPPER, "hopper", &[]);
        let above = super::super::offset(HOPPER, (0, 1, 0)).unwrap();
        place(&mut state, above, hive, &[("honey_level", "5")]);
        // One room left in the bowl: slots 0..4 are full of non-stacking dirt
        // and slot 4 holds 63 honeycomb, so of a 2-stack dropped at the hive
        // centre exactly one honeycomb enters and one remains on the entity.
        let dirt = item(&state, "dirt", 64);
        for index in 0..4 {
            set_slot(&mut state, HOPPER, index, dirt.clone());
        }
        let bowl = item(&state, "honeycomb", 63);
        set_slot(&mut state, HOPPER, 4, bowl);
        let dropped = item(&state, "honeycomb", 2);
        let id = spawn_item_entity(&mut state, [3.5, f64::from(above.y) + 0.5, 3.5], dropped);
        let slot = state.entities.slot_of(id).unwrap();
        assert_eq!(total(&state), 321);
        step(&mut state);
        assert_eq!(
            state.block_entities[&key(HOPPER)].slots[4],
            item(&state, "honeycomb", 64),
            "{hive} must not block suction"
        );
        assert_eq!(state.entities.row(slot).item.as_ref().unwrap().count, 1);
        assert!(!state.merge_consumed_items.contains(&slot));
        assert!(state.appearance_changed.contains(&id));
        assert_eq!(total(&state), 321);
    }
}

/// A dispenser above the hopper is a source container in vanilla: the hopper
/// pulls one stack from its slots and never falls back to entity suction in
/// the dispenser cell, even when the dispenser is empty.
#[test]
fn hopper_dispenser_above_pulls_container_without_entity_suction() {
    // Empty dispenser first (its binding must not shadow the `state()`
    // helper for the second scenario): container mode still wins, so no
    // suction fallback into the dispenser cell.
    let mut empty = state();
    place(&mut empty, HOPPER, "hopper", &[]);
    let above = super::super::offset(HOPPER, (0, 1, 0)).unwrap();
    place(&mut empty, above, "dispenser", &[("facing", "down")]);
    let dropped = item(&empty, "dirt", 2);
    let id = spawn_item_entity(&mut empty, [3.5, f64::from(above.y) + 0.5, 3.5], dropped);
    let slot = empty.entities.slot_of(id).unwrap();
    step(&mut empty);
    assert!(
        empty.block_entities[&key(HOPPER)]
            .slots
            .iter()
            .all(ItemStack::is_empty)
    );
    assert_eq!(empty.entities.row(slot).item.as_ref().unwrap().count, 2);
    assert!(!empty.merge_consumed_items.contains(&slot));

    // Loaded dispenser: exactly one item moves, both remainders stay put.
    let mut loaded = state();
    place(&mut loaded, HOPPER, "hopper", &[]);
    let above = super::super::offset(HOPPER, (0, 1, 0)).unwrap();
    place(&mut loaded, above, "dispenser", &[("facing", "down")]);
    let stones = item(&loaded, "stone", 3);
    set_slot(&mut loaded, above, 0, stones);
    let dropped = item(&loaded, "dirt", 2);
    let id = spawn_item_entity(&mut loaded, [3.5, f64::from(above.y) + 0.5, 3.5], dropped);
    let slot = loaded.entities.slot_of(id).unwrap();
    step(&mut loaded);
    assert_eq!(
        loaded.block_entities[&key(above)].slots[0],
        item(&loaded, "stone", 2)
    );
    assert_eq!(
        loaded.block_entities[&key(HOPPER)].slots[0],
        item(&loaded, "stone", 1)
    );
    assert_eq!(loaded.entities.row(slot).item.as_ref().unwrap().count, 2);
    assert!(!loaded.merge_consumed_items.contains(&slot));
}

/// Actual honeycomb collection: shears dispensed into a full beehive sitting
/// on a hopper spawn honeycomb entities inside the hive cell; the hopper
/// below must gather all three through the hive (8-tick cooldowns between).
#[test]
fn hive_harvest_honeycomb_is_collected_by_hopper_below_beehive() {
    let mut state = state();
    let hive = super::super::offset(HOPPER, (0, 1, 0)).unwrap();
    let dispenser_pos = super::super::offset(hive, (1, 0, 0)).unwrap();
    place(&mut state, HOPPER, "hopper", &[]);
    place(&mut state, hive, "beehive", &[("honey_level", "5")]);
    place(
        &mut state,
        dispenser_pos,
        "dispenser",
        &[("facing", "west")],
    );
    let shears = item(&state, "shears", 1);
    set_slot(&mut state, dispenser_pos, 0, shears);
    let mut spawned = Vec::new();
    trigger(&mut state, dispenser_pos, &mut Vec::new(), &mut spawned);
    assert_eq!(spawned.len(), 3);
    let block = super::super::at(&state, hive).unwrap();
    assert_eq!(super::super::prop(block, "honey_level"), Some("0"));
    assert_eq!(
        state.block_entities[&key(dispenser_pos)].slots[0].damage,
        Some(1)
    );
    assert_eq!(total(&state), 4);
    for _ in 0..40 {
        step(&mut state);
    }
    let collected: i32 = state.block_entities[&key(HOPPER)]
        .slots
        .iter()
        .map(|stack| stack.count)
        .sum();
    assert_eq!(
        collected, 3,
        "all harvested honeycomb must reach the hopper"
    );
    for entity in spawned {
        let slot = state.entities.slot_of(entity).unwrap();
        assert!(state.merge_consumed_items.contains(&slot));
        assert_eq!(state.entities.row(slot).item.as_ref().unwrap().count, 0);
    }
    assert_eq!(total(&state), 4);
}

#[test]
fn dropper_inserts_or_ejects_but_never_ejects_blocked_container_transfer() {
    let mut state = state();
    let chest = super::super::offset(HOPPER, (1, 0, 0)).unwrap();
    place(&mut state, HOPPER, "dropper", &[("facing", "east")]);
    place(&mut state, chest, "chest", &[]);
    let stone = item(&state, "stone", 3).with_custom_name("source");
    set_slot(&mut state, HOPPER, 0, stone.clone());
    let mut spawned = Vec::new();
    trigger(&mut state, HOPPER, &mut Vec::new(), &mut spawned);
    assert!(spawned.is_empty());
    assert_eq!(state.block_entities[&key(chest)].slots[0].count, 1);
    assert_eq!(state.block_entities[&key(HOPPER)].slots[0].count, 2);
    let full = item(&state, "stone", 64);
    state
        .block_entities
        .get_mut(&key(chest))
        .unwrap()
        .slots
        .fill(full);
    trigger(&mut state, HOPPER, &mut Vec::new(), &mut spawned);
    assert!(spawned.is_empty());
    assert_eq!(state.block_entities[&key(HOPPER)].slots[0].count, 2);
    state
        .world
        .set_block(chest.x, chest.y, chest.z, state.registry.states.air);
    trigger(&mut state, HOPPER, &mut Vec::new(), &mut spawned);
    assert_eq!(spawned.len(), 1);
    assert_eq!(state.block_entities[&key(HOPPER)].slots[0].count, 1);
    let entity = state.entities.slot_of(spawned[0]).unwrap();
    // Core velocities are blocks/second, while vanilla ejection is 0.2
    // blocks/tick. A missing x20 conversion strands items inside the ejector.
    assert_eq!(state.entities.vel(entity), [4.0, 4.0, 0.0]);
    let ejected = state
        .entities
        .row(entity)
        .item
        .as_ref()
        .unwrap()
        .full_stack();
    assert_eq!(ejected.count, 1);
    assert_eq!(ejected.custom_name, stone.custom_name);
}

#[test]
fn dispenser_consumes_projectile_once_and_unknown_item_ejects_once() {
    let mut state = state();
    place(&mut state, HOPPER, "dispenser", &[("facing", "east")]);
    let arrow = item(&state, "arrow", 2);
    set_slot(&mut state, HOPPER, 0, arrow);
    let mut spawned = Vec::new();
    trigger(&mut state, HOPPER, &mut Vec::new(), &mut spawned);
    assert!(spawned.is_empty());
    assert_eq!(state.block_entities[&key(HOPPER)].slots[0].count, 1);
    assert_eq!(
        state
            .entities
            .slots()
            .filter(|slot| state.entities.row(*slot).projectile.is_some())
            .count(),
        1
    );
    let stone = item(&state, "stone", 2);
    set_slot(&mut state, HOPPER, 0, stone);
    trigger(&mut state, HOPPER, &mut Vec::new(), &mut spawned);
    assert_eq!(spawned.len(), 1);
    assert_eq!(state.block_entities[&key(HOPPER)].slots[0].count, 1);
}

#[test]
fn dispenser_launches_wind_charge_but_ejects_ender_pearl() {
    let mut state = state();
    place(&mut state, HOPPER, "dispenser", &[("facing", "east")]);
    let charge = item(&state, "wind_charge", 1);
    set_slot(&mut state, HOPPER, 0, charge);
    let mut spawned = Vec::new();
    trigger(&mut state, HOPPER, &mut Vec::new(), &mut spawned);
    assert!(spawned.is_empty());
    let projectile = *state.projectiles.spawned.last().unwrap();
    let slot = state.entities.slot_of(projectile).unwrap();
    assert_eq!(
        state.entities.row(slot).projectile.as_ref().unwrap().kind,
        crate::projectiles::ProjectileKind::WindCharge
    );
    assert!(state.block_entities[&key(HOPPER)].slots[0].is_empty());

    let pearl = item(&state, "ender_pearl", 1);
    set_slot(&mut state, HOPPER, 0, pearl.clone());
    let projectile_count = state.projectiles.spawned.len();
    trigger(&mut state, HOPPER, &mut Vec::new(), &mut spawned);
    assert_eq!(state.projectiles.spawned.len(), projectile_count);
    assert_eq!(spawned.len(), 1);
    let slot = state.entities.slot_of(spawned[0]).unwrap();
    assert_eq!(
        state.entities.row(slot).item.as_ref().unwrap().full_stack(),
        pearl
    );
    assert!(state.block_entities[&key(HOPPER)].slots[0].is_empty());
}

#[test]
fn dispenser_bucket_actions_commit_block_and_remainder_together() {
    let mut state = state();
    place(&mut state, HOPPER, "dispenser", &[("facing", "east")]);
    let target = super::super::offset(HOPPER, (1, 0, 0)).unwrap();
    let bucket = item(&state, "water_bucket", 1);
    set_slot(&mut state, HOPPER, 0, bucket);
    let mut writes = Vec::new();
    let mut spawned = Vec::new();
    trigger(&mut state, HOPPER, &mut writes, &mut spawned);
    assert_eq!(
        state.world.block_at(target.x, target.y, target.z),
        Some(state.registry.states.water_levels[0])
    );
    assert_eq!(
        writes,
        vec![(target, state.registry.states.water_levels[0])]
    );
    assert_eq!(
        state.block_entities[&key(HOPPER)].slots[0],
        item(&state, "bucket", 1)
    );
    trigger(&mut state, HOPPER, &mut writes, &mut spawned);
    assert_eq!(
        state.world.block_at(target.x, target.y, target.z),
        Some(state.registry.states.air)
    );
    assert_eq!(
        state.block_entities[&key(HOPPER)].slots[0],
        item(&state, "water_bucket", 1)
    );
    assert!(spawned.is_empty());
}

#[test]
fn automation_regression_hopper_composter() {
    let mut state = state();
    let composter = super::super::offset(HOPPER, (0, 1, 0)).unwrap();
    let upper = super::super::offset(composter, (0, 1, 0)).unwrap();
    place(
        &mut state,
        HOPPER,
        "hopper",
        &[("facing", "down"), ("enabled", "true")],
    );
    place(
        &mut state,
        upper,
        "hopper",
        &[("facing", "down"), ("enabled", "true")],
    );
    place(&mut state, composter, "composter", &[("level", "0")]);
    let pie = item(&state, "pumpkin_pie", 7);
    set_slot(&mut state, upper, 0, pie);
    for _ in 0..56 {
        step(&mut state);
    }
    assert_eq!(crate::composter::output_level(&state, composter), Some(7));
    assert!(state.block_entities[&key(upper)].slots[0].is_empty());
    assert!(crate::composter::mature(
        &mut state,
        composter,
        &mut Vec::new()
    ));
    step(&mut state);
    assert_eq!(crate::composter::output_level(&state, composter), Some(0));
    assert_eq!(
        state.block_entities[&key(HOPPER)].slots[0],
        item(&state, "bone_meal", 1)
    );
    let side = super::super::offset(composter, (-1, 0, 0)).unwrap();
    place(
        &mut state,
        side,
        "hopper",
        &[("facing", "east"), ("enabled", "true")],
    );
    let pie = item(&state, "pumpkin_pie", 1);
    set_slot(&mut state, side, 0, pie.clone());
    step(&mut state);
    assert_eq!(crate::composter::output_level(&state, composter), Some(0));
    assert_eq!(state.block_entities[&key(side)].slots[0], pie);
    place(
        &mut state,
        upper,
        "hopper",
        &[("facing", "down"), ("enabled", "false")],
    );
    let pie = item(&state, "pumpkin_pie", 1);
    set_slot(&mut state, upper, 0, pie.clone());
    for _ in 0..9 {
        step(&mut state);
    }
    assert_eq!(crate::composter::output_level(&state, composter), Some(0));
    assert_eq!(state.block_entities[&key(upper)].slots[0], pie);
}

#[test]
fn automation_regression_special_buckets() {
    let mut state = state();
    let target = super::super::offset(HOPPER, (1, 0, 0)).unwrap();
    place(&mut state, HOPPER, "dispenser", &[("facing", "east")]);
    let bucket = item(&state, "powder_snow_bucket", 1);
    set_slot(&mut state, HOPPER, 0, bucket);
    let mut spawned = Vec::new();
    trigger(&mut state, HOPPER, &mut Vec::new(), &mut spawned);
    assert_eq!(kind(&state, target), Some("powder_snow"));
    assert_eq!(
        state.block_entities[&key(HOPPER)].slots[0],
        item(&state, "bucket", 1)
    );
    trigger(&mut state, HOPPER, &mut Vec::new(), &mut spawned);
    assert_eq!(kind(&state, target), Some("air"));
    assert_eq!(
        state.block_entities[&key(HOPPER)].slots[0],
        item(&state, "powder_snow_bucket", 1)
    );
    let bucket = item(&state, "cod_bucket", 1);
    set_slot(&mut state, HOPPER, 0, bucket);
    trigger(&mut state, HOPPER, &mut Vec::new(), &mut spawned);
    assert_eq!(kind(&state, target), Some("water"));
    assert_eq!(
        state.block_entities[&key(HOPPER)].slots[0],
        item(&state, "bucket", 1)
    );
    assert_eq!(spawned.len(), 1);
    let slot = state.entities.slot_of(spawned[0]).unwrap();
    assert!(state.entities.row(slot).item.is_none());
    let bucket = item(&state, "axolotl_bucket", 1).with_custom_name("Axel");
    set_slot(&mut state, HOPPER, 0, bucket);
    trigger(&mut state, HOPPER, &mut Vec::new(), &mut spawned);
    let slot = state.entities.slot_of(spawned[1]).unwrap();
    assert_eq!(state.entities.row(slot).health, 14.0);
    assert_eq!(
        state.entities.row(slot).appearance.custom_name.as_deref(),
        Some("Axel")
    );
    let mut nether = state_with_dir(None, true);
    nether.dimension = crate::dimensions::Dimension::Nether;
    place(&mut nether, HOPPER, "dispenser", &[("facing", "east")]);
    let bucket = item(&nether, "cod_bucket", 1);
    set_slot(&mut nether, HOPPER, 0, bucket);
    let mut fish = Vec::new();
    trigger(&mut nether, HOPPER, &mut Vec::new(), &mut fish);
    assert_eq!(kind(&nether, target), Some("air"));
    assert_eq!(
        nether.block_entities[&key(HOPPER)].slots[0],
        item(&nether, "bucket", 1)
    );
    assert_eq!(fish.len(), 1);
    assert_eq!(
        nether
            .world
            .hydro
            .vapour
            .get(nether.world.hydro.atmosphere.step + 1_200),
        Some(48_000)
    );
}

#[test]
fn automation_regression_anchor_charge() {
    let mut state = state();
    let target = super::super::offset(HOPPER, (1, 0, 0)).unwrap();
    place(&mut state, HOPPER, "dispenser", &[("facing", "east")]);
    place(&mut state, target, "respawn_anchor", &[("charges", "2")]);
    let glowstone = item(&state, "glowstone", 1);
    set_slot(&mut state, HOPPER, 0, glowstone);
    trigger(&mut state, HOPPER, &mut Vec::new(), &mut Vec::new());
    let block = state.world.block_at(target.x, target.y, target.z).unwrap();
    assert_eq!(
        crate::dimensions::rules::anchor_charge(&state, block),
        Some(3)
    );
    assert!(state.block_entities[&key(HOPPER)].slots[0].is_empty());
}

#[test]
fn automation_regression_hive_harvest() {
    for (tool, product) in [("glass_bottle", "honey_bottle"), ("shears", "honeycomb")] {
        let mut state = state();
        let target = super::super::offset(HOPPER, (1, 0, 0)).unwrap();
        place(&mut state, HOPPER, "dispenser", &[("facing", "east")]);
        place(&mut state, target, "beehive", &[("honey_level", "5")]);
        let bee_type = state
            .registry
            .entity_types
            .id_of(&Identifier::parse("minecraft:bee").unwrap())
            .unwrap();
        let bee = state.spawn_mob(bee_type, [5.5, 201.0, 3.5], 10.0);
        let bee_slot = state.entities.slot_of(bee).unwrap();
        let held = item(&state, tool, 1);
        set_slot(&mut state, HOPPER, 0, held);
        let mut spawned = Vec::new();
        trigger(&mut state, HOPPER, &mut Vec::new(), &mut spawned);
        let block = super::super::at(&state, target).unwrap();
        assert_eq!(super::super::prop(block, "honey_level"), Some("0"));
        assert!(
            state
                .entities
                .row(bee_slot)
                .bee
                .as_ref()
                .unwrap()
                .angry_at
                .is_none()
        );
        if tool == "glass_bottle" {
            assert_eq!(
                state.block_entities[&key(HOPPER)].slots[0],
                item(&state, product, 1)
            );
        } else {
            assert_eq!(state.block_entities[&key(HOPPER)].slots[0].damage, Some(1));
            assert_eq!(spawned.len(), 3);
            for entity in spawned {
                let slot = state.entities.slot_of(entity).unwrap();
                assert_eq!(
                    state.entities.row(slot).item.as_ref().unwrap().full_stack(),
                    item(&state, product, 1)
                );
            }
        }
    }
}

#[test]
fn automation_regression_hive_releases_occupants() {
    use mc_nbt::{ListTag, Tag};
    let mut state = state();
    let target = super::super::offset(HOPPER, (1, 0, 0)).unwrap();
    place(&mut state, HOPPER, "dispenser", &[("facing", "east")]);
    place(
        &mut state,
        target,
        "beehive",
        &[("honey_level", "5"), ("facing", "north")],
    );
    let occupant = Tag::Compound(vec![
        (
            "entity_data".into(),
            Tag::Compound(vec![("id".into(), Tag::String("minecraft:bee".into()))]),
        ),
        ("ticks_in_hive".into(), Tag::Int(0)),
        ("min_ticks_in_hive".into(), Tag::Int(2400)),
    ]);
    let image = Tag::Compound(vec![(
        "bees".into(),
        Tag::List(ListTag {
            element_type: 10,
            elements: vec![occupant],
        }),
    )]);
    let mut bytes = Vec::new();
    mc_nbt::write_network(&mut bytes, &image).unwrap();
    state
        .hives
        .insert(key(target), crate::bees::Hive::decode(&bytes).unwrap());
    let shears = item(&state, "shears", 1);
    set_slot(&mut state, HOPPER, 0, shears);
    let mut spawned = Vec::new();
    trigger(&mut state, HOPPER, &mut Vec::new(), &mut spawned);
    assert_eq!(
        crate::bees::inhabited_bees(&state, target).unwrap(),
        Some(0)
    );
    assert!(spawned.iter().any(|id| {
        let slot = state.entities.slot_of(*id).unwrap();
        state.entities.row(slot).bee.is_some()
    }));
}

#[test]
fn automation_construct_summons_from_dispenser() {
    let dispenser = BlockPos { x: 3, y: 203, z: 3 };
    let head = BlockPos { x: 4, y: 203, z: 3 };
    for (item_name, entity, body) in [
        ("carved_pumpkin", "snow_golem", "snow_block"),
        ("carved_pumpkin", "iron_golem", "iron_block"),
        ("wither_skeleton_skull", "wither", "soul_sand"),
    ] {
        let mut state = state();
        place(&mut state, dispenser, "dispenser", &[("facing", "east")]);
        for dy in [1, 2] {
            place(
                &mut state,
                BlockPos {
                    y: head.y - dy,
                    ..head
                },
                body,
                &[],
            );
        }
        if entity != "snow_golem" {
            for dz in [-1, 1] {
                place(
                    &mut state,
                    BlockPos {
                        y: head.y - 1,
                        z: head.z + dz,
                        ..head
                    },
                    body,
                    &[],
                );
                if entity == "wither" {
                    place(
                        &mut state,
                        BlockPos {
                            z: head.z + dz,
                            ..head
                        },
                        item_name,
                        &[],
                    );
                }
            }
        }
        let stack = item(&state, item_name, 1);
        set_slot(&mut state, dispenser, 0, stack);
        trigger(&mut state, dispenser, &mut Vec::new(), &mut Vec::new());
        assert!(
            state.block_entities[&key(dispenser)].slots[0].is_empty(),
            "{entity}"
        );
        assert_eq!(
            state.world.block_at(head.x, head.y, head.z),
            Some(state.registry.states.air),
            "{entity}"
        );
        assert!(
            state.hostile.spawned.iter().any(|id| {
                let slot = state.entities.slot_of(*id).unwrap();
                match state.entities.body(slot).kind {
                    crate::entities::EntityKind::Mob { type_id } => {
                        state.registry.entity_type_name(type_id)
                            == Some(format!("minecraft:{entity}").as_str())
                    }
                    _ => false,
                }
            }),
            "{entity}"
        );
    }
}

#[test]
fn dispenser_construct_heads_do_not_erase_solid_target() {
    for head in ["carved_pumpkin", "wither_skeleton_skull"] {
        let mut state = state();
        let target = super::super::offset(HOPPER, (1, 0, 0)).unwrap();
        place(&mut state, HOPPER, "dispenser", &[("facing", "east")]);
        place(&mut state, target, "stone", &[]);
        let stone = state.world.block_at(target.x, target.y, target.z);
        let stack = item(&state, head, 1);
        set_slot(&mut state, HOPPER, 0, stack.clone());
        let mut writes = Vec::new();
        let mut spawned = Vec::new();
        trigger(&mut state, HOPPER, &mut writes, &mut spawned);
        assert_eq!(
            state.world.block_at(target.x, target.y, target.z),
            stone,
            "{head}"
        );
        assert!(writes.iter().all(|(pos, _)| *pos != target));
        assert_eq!(spawned.len(), 1);
        let slot = state.entities.slot_of(spawned[0]).unwrap();
        assert_eq!(
            state.entities.row(slot).item.as_ref().unwrap().full_stack(),
            stack
        );
        assert!(state.block_entities[&key(HOPPER)].slots[0].is_empty());
    }
}

#[test]
fn automation_regression_vehicle_placement() {
    for (vehicle, ground, below) in [
        ("oak_boat", "water", false),
        ("oak_boat", "water", true),
        ("minecart", "rail", false),
        ("minecart", "rail", true),
        ("command_block_minecart", "rail", false),
        ("command_block_minecart", "rail", true),
    ] {
        let mut state = state();
        let target = super::super::offset(HOPPER, (1, 0, 0)).unwrap();
        place(&mut state, HOPPER, "dispenser", &[("facing", "east")]);
        let surface = if below {
            super::super::offset(target, (0, -1, 0)).unwrap()
        } else {
            target
        };
        place(&mut state, surface, ground, &[]);
        let stack = item(&state, vehicle, 1);
        set_slot(&mut state, HOPPER, 0, stack);
        let mut spawned = Vec::new();
        trigger(&mut state, HOPPER, &mut Vec::new(), &mut spawned);
        assert_eq!(spawned.len(), 1, "{vehicle}");
        let slot = state.entities.slot_of(spawned[0]).unwrap();
        assert_eq!(
            crate::vehicles::name(&state, slot),
            Some(format!("minecraft:{vehicle}").as_str())
        );
        assert!(
            state.entities.row(slot).entity_life.vehicle.is_some(),
            "{vehicle}"
        );
        assert!(state.block_entities[&key(HOPPER)].slots[0].is_empty());
    }
}

#[test]
fn hopper_nbt_roundtrip_keeps_remaining_cooldown_and_item_components() {
    let mut state = state();
    place(&mut state, HOPPER, "hopper", &[]);
    let stone = item(&state, "stone", 11).with_custom_name("durable");
    set_slot(&mut state, HOPPER, 3, stone.clone());
    state
        .redstone_containers
        .set_cooldown(key(HOPPER), 5, state.tick);
    checkpoint(&mut state);
    let chunk = state.world.chunk(ChunkPos { x: 0, z: 0 }).unwrap();
    let bytes = chunk.block_entities.get(&HOPPER).unwrap();
    let (decoded, cooldown) = decode(bytes, &state.registry.items, 5, state.tick).unwrap();
    assert_eq!(decoded[3], stone);
    assert_eq!(cooldown, 5);
    let mut inventories = crate::redstone::custody::BlockEntities::default();
    let mut containers = ContainerState::default();
    let decoded = decode_chunk(
        &inventories,
        &containers,
        &state.registry,
        chunk,
        state.tick,
    )
    .unwrap();
    hydrate_chunk(
        &mut inventories,
        &mut containers,
        &state.registry,
        chunk,
        state.tick,
        decoded,
    );
    assert_eq!(containers.remaining(key(HOPPER), state.tick), 5);
    assert_eq!(inventories[&key(HOPPER)].slots[3], stone);
    assert!(state.opaque_changes.iter().any(|(pos, _)| *pos == HOPPER));
    state.redstone_containers = containers;
    state.block_entities = inventories;
    for _ in 0..4 {
        step(&mut state);
    }
    assert_eq!(
        state.redstone_containers.remaining(key(HOPPER), state.tick),
        1
    );
    assert_eq!(total(&state), 11);
}

#[test]
fn chest_comparator_analog_uses_slot_fullness_and_component_stack_limit() {
    let mut state = state();
    place(&mut state, HOPPER, "chest", &[]);
    assert_eq!(signal(&state, HOPPER), 0);
    let stone = item(&state, "stone", 1);
    set_slot(&mut state, HOPPER, 0, stone);
    assert_eq!(signal(&state, HOPPER), 1);
    let stone = item(&state, "stone", 64);
    state
        .block_entities
        .get_mut(&key(HOPPER))
        .unwrap()
        .slots
        .fill(stone);
    assert_eq!(signal(&state, HOPPER), 15);
    let stone = item(&state, "stone", 32);
    state
        .block_entities
        .get_mut(&key(HOPPER))
        .unwrap()
        .slots
        .fill(stone);
    assert_eq!(signal(&state, HOPPER), 8);
}

#[test]
fn dispenser_kelp_meal_closes_one_falling_layer_without_spending_on_air() {
    use crate::fluids::{Fluid, hydro};
    let mut state = state();
    place(&mut state, HOPPER, "dispenser", &[("facing", "east")]);
    let at = BlockPos {
        x: HOPPER.x + 1,
        ..HOPPER
    };
    let head = BlockPos { y: at.y + 1, ..at };
    let floor = BlockPos { y: at.y - 1, ..at };
    place(&mut state, floor, "stone", &[]);
    place(&mut state, at, "kelp", &[("age", "0")]);
    place(&mut state, head, "water", &[("level", "8")]);
    let bone = item(&state, "bone_meal", 2);
    set_slot(&mut state, HOPPER, 0, bone);
    for _ in 0..2 {
        trigger(&mut state, HOPPER, &mut Vec::new(), &mut Vec::new());
        assert_eq!(state.block_entities[&key(HOPPER)].slots[0].count, 1);
        assert_eq!(kind(&state, head), Some("kelp"));
        assert_eq!(hydro::free(&state, head, Fluid::Water), None);
        assert_eq!(state.world.hydro.cells.get(head).unwrap().q, 6_000);
    }
}

#[test]
fn dispenser_bone_meal_grows_crop_and_failed_optional_action_keeps_item() {
    let mut state = state();
    place(&mut state, HOPPER, "dispenser", &[("facing", "east")]);
    let target = super::super::offset(HOPPER, (1, 0, 0)).unwrap();
    let below = super::super::offset(target, (0, -1, 0)).unwrap();
    place(&mut state, below, "farmland", &[("moisture", "7")]);
    place(&mut state, target, "wheat", &[("age", "0")]);
    let bone = item(&state, "bone_meal", 2);
    set_slot(&mut state, HOPPER, 0, bone);
    let mut writes = Vec::new();
    let mut spawned = Vec::new();
    trigger(&mut state, HOPPER, &mut writes, &mut spawned);
    assert_eq!(state.block_entities[&key(HOPPER)].slots[0].count, 2);
    assert!(writes.is_empty() && spawned.is_empty());
    assert!(state.world.hydro.vapour.rows.is_empty());
    state.world.hydro.soil.put(below, Some(576));
    trigger(&mut state, HOPPER, &mut writes, &mut spawned);
    assert_eq!(state.block_entities[&key(HOPPER)].slots[0].count, 1);
    assert!(!writes.is_empty());
    assert!(spawned.is_empty());
    let grown = state.world.block_at(target.x, target.y, target.z).unwrap();
    let (age, _) = crate::farming::age_of(&state.registry.blocks, grown).unwrap();
    assert!(age > 0);
    assert_eq!(
        state.world.hydro.soil.get(below),
        Some(576 - age as u16 * 40)
    );
    place(&mut state, target, "wheat", &[("age", "7")]);
    trigger(&mut state, HOPPER, &mut writes, &mut spawned);
    assert_eq!(state.block_entities[&key(HOPPER)].slots[0].count, 1);
    assert!(spawned.is_empty());
}

#[test]
fn hopper_custody_and_cooldown_survive_real_native_checkpoint() {
    let dir = std::env::temp_dir().join(format!("hopper-checkpoint-{}", uuid::Uuid::new_v4()));
    let mut original = state_with_dir(Some(dir.clone()), true);
    place(&mut original, HOPPER, "hopper", &[]);
    let stone = item(&original, "stone", 7).with_custom_name("checkpoint");
    let id = spawn_item_entity(&mut original, [3.5, 201.6875, 3.5], stone.clone());
    step(&mut original);
    let (output, _, _) = crate::tick::run_tick(&mut original, &[]);
    assert!(output.changes.entities_removed.contains(&id));
    let remaining = original.redstone_containers.cooldowns[&key(HOPPER)];
    let checkpoint_tick = original.tick;
    checkpoint(&mut original);
    let capture = original.world.capture_dirty(&BTreeMap::new());
    let written = capture.write().unwrap();
    assert!(!written.is_empty());
    original.world.mark_flushed(&written);
    // The standalone dirty-capture writer does not own the native game clock.
    // Publish the actual boundary, as the production checkpoint owner does.
    crate::native_checkpoint::tests::write_manifest(
        &crate::CoreConfig::new(dir.clone(), 42),
        &crate::journal::CheckpointManifest {
            tick: checkpoint_tick,
            climate: Some(crate::weather::ClimateImage::capture(&original)),
            ..Default::default()
        },
    )
    .unwrap();
    assert!(
        original
            .world
            .evict_outside(&Default::default())
            .contains(&ChunkPos { x: 0, z: 0 }),
        "durable native checkpoint ACK permits clean-revision eviction"
    );
    drop(original);
    let mut restored = state_with_dir(Some(dir.clone()), false);
    restored.tick = checkpoint_tick;
    let chunk = restored.world.chunk(ChunkPos { x: 0, z: 0 }).unwrap();
    let decoded = decode_chunk(
        &restored.block_entities,
        &restored.redstone_containers,
        &restored.registry,
        chunk,
        restored.tick,
    )
    .unwrap();
    hydrate_chunk(
        &mut restored.block_entities,
        &mut restored.redstone_containers,
        &restored.registry,
        chunk,
        restored.tick,
        decoded,
    );
    assert_eq!(restored.block_entities[&key(HOPPER)].slots[0], stone);
    assert_eq!(
        restored.redstone_containers.cooldowns[&key(HOPPER)],
        remaining
    );
    assert!(restored.entities.is_empty());
    assert_eq!(total(&restored), 7);
    drop(restored);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn full_suction_wal_batch_replays_inventory_cooldown_and_entity_tombstone() {
    use crate::journal::{
        EntityAppearanceImage, JournalEntry, JournalWriter, Replay, replay_batches,
    };
    let dir = std::env::temp_dir().join(format!("hopper-wal-{}", uuid::Uuid::new_v4()));
    let mut state = state();
    place(&mut state, HOPPER, "hopper", &[]);
    let stone = item(&state, "stone", 7).with_custom_name("wal");
    let id = spawn_item_entity(&mut state, [3.5, 201.6875, 3.5], stone.clone());
    let slot = state.entities.slot_of(id).unwrap();
    let body = state.entities.body(slot);
    let row = state.entities.row(slot);
    let birth = JournalEntry::Entity {
        id: id.0,
        uuid: row.uuid.to_string(),
        type_id: state.registry.item_type_id,
        health: row.health,
        alive: body.alive,
        age: row.age,
        breed_cooldown: 0,
        pickup_delay: body.pickup_delay,
        item: Some(stone.clone()),
        appearance: EntityAppearanceImage::from(row.appearance.as_ref()),
        active_effects: Default::default(),
        villager: None,
        state: Default::default(),
        projectile: None,
        tick: 1,
        pos: state.entities.pos(slot),
        vel: [0.0; 3],
        yaw: 0.0,
        pitch: 0.0,
    };
    let mut writer = JournalWriter::open_test(&dir, 1).unwrap();
    writer.append(1, 1, &[birth]).unwrap();
    step(&mut state);
    let (output, _, _) = crate::tick::run_tick(&mut state, &[]);
    assert!(output.changes.entities_removed.contains(&id));
    let remaining = state.redstone_containers.cooldowns[&key(HOPPER)];
    let mut entries: Vec<_> = state
        .opaque_changes
        .iter()
        .map(|(pos, nbt)| JournalEntry::OpaqueBlockEntity {
            pos: [pos.x, pos.y, pos.z],
            nbt: nbt.clone(),
        })
        .collect();
    entries.push(JournalEntry::BlockEntity {
        pos: [HOPPER.x, HOPPER.y, HOPPER.z],
        slots: state.block_entities[&key(HOPPER)].slots.clone(),
        furnace: None,
        tick: 2,
    });
    entries.extend(
        output
            .changes
            .entities_removed
            .iter()
            .map(|id| JournalEntry::RemoveEntity { id: id.0, tick: 2 }),
    );
    writer.append(2, 2, &entries).unwrap();
    writer.flush().unwrap();
    drop(writer);
    let batches =
        crate::journal::read_complete_batches_after_test(&dir.join("journal"), 0).unwrap();
    let replay = replay_batches(Replay::default(), &batches);
    assert!(!replay.entities.contains_key(&id.0));
    assert_eq!(replay.block_entities[&key(HOPPER)].slots[0], stone);
    let bytes = replay.opaque_block_entities[&key(HOPPER)].as_ref().unwrap();
    let (slots, cooldown) = decode(bytes, &state.registry.items, 5, state.tick).unwrap();
    assert_eq!(slots[0], stone);
    assert_eq!(cooldown, remaining);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn powered_hopper_never_transfers_even_before_enabled_property_settles() {
    let mut state = state();
    let chest = super::super::offset(HOPPER, (1, 0, 0)).unwrap();
    let power = super::super::offset(HOPPER, (0, -1, 0)).unwrap();
    place(
        &mut state,
        HOPPER,
        "hopper",
        &[("facing", "east"), ("enabled", "true")],
    );
    place(&mut state, chest, "chest", &[]);
    place(&mut state, power, "redstone_block", &[]);
    let stone = item(&state, "stone", 2);
    set_slot(&mut state, HOPPER, 0, stone);
    step(&mut state);
    assert_eq!(state.block_entities[&key(HOPPER)].slots[0].count, 2);
    assert!(state.block_entities[&key(chest)].slots[0].is_empty());
}

#[test]
fn hopper_furnace_insertion_uses_top_input_and_side_fuel_slots() {
    let mut state = state();
    let furnace = super::super::offset(HOPPER, (1, 0, 0)).unwrap();
    place(&mut state, HOPPER, "hopper", &[("facing", "east")]);
    place(&mut state, furnace, "furnace", &[]);
    let coal = item(&state, "coal", 2);
    set_slot(&mut state, HOPPER, 0, coal);
    step(&mut state);
    assert_eq!(state.block_entities[&key(furnace)].slots[1].count, 1);
    assert!(state.block_entities[&key(furnace)].slots[0].is_empty());
    let top = super::super::offset(furnace, (0, 1, 0)).unwrap();
    place(&mut state, top, "hopper", &[("facing", "down")]);
    let stone = item(&state, "stone", 2);
    set_slot(&mut state, top, 0, stone);
    step(&mut state);
    assert_eq!(state.block_entities[&key(furnace)].slots[0].count, 1);
    assert!(state.block_entities[&key(furnace)].slots[2].is_empty());
    assert_eq!(total(&state), 4);
}

/// Vanilla 26.3 `AbstractFurnaceBlockEntity.canPlaceItem(1, bucket)` holds
/// only while fuel slot 1 does not already contain a bucket: a side hopper
/// moves exactly one bucket into an empty fuel slot, then refuses and the
/// next bucket stays in the sender. Through the top face a bucket goes to
/// input slot 0, never to fuel.
#[test]
fn hopper_furnace_side_bucket_refused_when_fuel_slot_already_bucket() {
    let mut state = state();
    let furnace = super::super::offset(HOPPER, (1, 0, 0)).unwrap();
    place(&mut state, HOPPER, "hopper", &[("facing", "east")]);
    place(&mut state, furnace, "furnace", &[]);
    let buckets = item(&state, "bucket", 2);
    set_slot(&mut state, HOPPER, 0, buckets);
    step(&mut state);
    assert_eq!(state.block_entities[&key(furnace)].slots[1].count, 1);
    assert_eq!(state.block_entities[&key(HOPPER)].slots[0].count, 1);

    let mut state = state_with_dir(None, true);
    place(&mut state, HOPPER, "hopper", &[("facing", "east")]);
    place(&mut state, furnace, "furnace", &[]);
    let held = item(&state, "bucket", 1);
    set_slot(&mut state, furnace, 1, held);
    let buckets = item(&state, "bucket", 2);
    set_slot(&mut state, HOPPER, 0, buckets);
    step(&mut state);
    assert_eq!(state.block_entities[&key(furnace)].slots[1].count, 1);
    assert_eq!(state.block_entities[&key(HOPPER)].slots[0].count, 2);
    assert_eq!(total(&state), 3);

    let mut state = state_with_dir(None, true);
    let top = super::super::offset(furnace, (0, 1, 0)).unwrap();
    place(&mut state, furnace, "furnace", &[]);
    place(&mut state, top, "hopper", &[("facing", "down")]);
    let buckets = item(&state, "bucket", 2);
    set_slot(&mut state, top, 0, buckets);
    step(&mut state);
    assert_eq!(state.block_entities[&key(furnace)].slots[0].count, 1);
    assert!(state.block_entities[&key(furnace)].slots[1].is_empty());
    assert_eq!(state.block_entities[&key(top)].slots[0].count, 1);
}

/// Vanilla 26.3 furnace `SLOTS_FOR_DOWN` is `[2, 1]` and placement through a
/// face defers to `canPlaceItem`, so a dropper below pointing up inserts fuel
/// (and a bucket, subject to the fuel-slot bucket rule) into slot 1, while
/// slot 2 and non-fuel items never enter through the bottom face.
#[test]
fn dropper_below_furnace_inserts_fuel_through_bottom_face_only() {
    let furnace = super::super::offset(HOPPER, (1, 0, 0)).unwrap();
    let below = super::super::offset(furnace, (0, -1, 0)).unwrap();

    let mut state = state();
    place(&mut state, furnace, "furnace", &[]);
    place(&mut state, below, "dropper", &[("facing", "up")]);
    let coal = item(&state, "coal", 2);
    set_slot(&mut state, below, 0, coal);
    trigger(&mut state, below, &mut Vec::new(), &mut Vec::new());
    assert_eq!(state.block_entities[&key(furnace)].slots[1].count, 1);
    assert!(state.block_entities[&key(furnace)].slots[0].is_empty());
    assert!(state.block_entities[&key(furnace)].slots[2].is_empty());
    assert_eq!(state.block_entities[&key(below)].slots[0].count, 1);

    let mut state = state_with_dir(None, true);
    place(&mut state, furnace, "furnace", &[]);
    place(&mut state, below, "dropper", &[("facing", "up")]);
    let held = item(&state, "bucket", 1);
    set_slot(&mut state, furnace, 1, held);
    let buckets = item(&state, "bucket", 2);
    set_slot(&mut state, below, 0, buckets);
    trigger(&mut state, below, &mut Vec::new(), &mut Vec::new());
    assert_eq!(state.block_entities[&key(furnace)].slots[1].count, 1);
    assert_eq!(state.block_entities[&key(below)].slots[0].count, 2);

    let mut state = state_with_dir(None, true);
    place(&mut state, furnace, "furnace", &[]);
    place(&mut state, below, "dropper", &[("facing", "up")]);
    let stone = item(&state, "stone", 2);
    set_slot(&mut state, below, 0, stone);
    trigger(&mut state, below, &mut Vec::new(), &mut Vec::new());
    assert!(
        state.block_entities[&key(furnace)]
            .slots
            .iter()
            .all(ItemStack::is_empty)
    );
    assert_eq!(state.block_entities[&key(below)].slots[0].count, 2);
}

#[test]
fn double_chest_signal_counts_empty_unopened_partner() {
    let mut state = state();
    let partner = super::super::offset(HOPPER, (1, 0, 0)).unwrap();
    place(
        &mut state,
        HOPPER,
        "chest",
        &[("facing", "north"), ("type", "left")],
    );
    place(
        &mut state,
        partner,
        "chest",
        &[("facing", "north"), ("type", "right")],
    );
    let full = item(&state, "stone", 64);
    state
        .block_entities
        .get_mut(&key(HOPPER))
        .unwrap()
        .slots
        .fill(full);
    state.block_entities.remove(&key(partner));
    assert_eq!(signal(&state, HOPPER), 8);
    assert_eq!(signal(&state, partner), 8);
}

#[test]
fn hopper_cooldown_pauses_across_chunk_eviction_instead_of_resetting() {
    let dir = std::env::temp_dir().join(format!("hopper-evict-{}", uuid::Uuid::new_v4()));
    let mut state = state_with_dir(Some(dir.clone()), true);
    place(&mut state, HOPPER, "hopper", &[]);
    state
        .redstone_containers
        .set_cooldown(key(HOPPER), 5, state.tick);
    checkpoint(&mut state);
    let capture = state.world.capture_dirty(&BTreeMap::new());
    let flushed = capture.write().unwrap();
    assert!(
        !flushed.is_empty(),
        "native checkpoint must write the hopper"
    );
    state.world.mark_flushed(&flushed);
    let evicted = state.world.evict_outside(&Default::default());
    assert!(evicted.contains(&ChunkPos { x: 0, z: 0 }));
    for _ in 0..3 {
        step(&mut state);
    }
    assert_eq!(
        state.redstone_containers.remaining(key(HOPPER), state.tick),
        5
    );
    state
        .world
        .ensure_blocking(&[(ChunkPos { x: 0, z: 0 }, 0)].into_iter().collect());
    let chunk = state.world.chunk(ChunkPos { x: 0, z: 0 }).unwrap();
    let decoded = decode_chunk(
        &state.block_entities,
        &state.redstone_containers,
        &state.registry,
        chunk,
        state.tick,
    )
    .unwrap();
    hydrate_chunk(
        &mut state.block_entities,
        &mut state.redstone_containers,
        &state.registry,
        chunk,
        state.tick,
        decoded,
    );
    step(&mut state);
    assert_eq!(
        state.redstone_containers.remaining(key(HOPPER), state.tick),
        4
    );
    drop(state);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn dropper_receipt_keeps_full_eight_tick_hopper_cooldown() {
    let mut state = state();
    let hopper = super::super::offset(HOPPER, (1, 0, 0)).unwrap();
    let chest = super::super::offset(hopper, (1, 0, 0)).unwrap();
    place(&mut state, HOPPER, "dropper", &[("facing", "east")]);
    place(&mut state, hopper, "hopper", &[("facing", "east")]);
    place(&mut state, chest, "chest", &[]);
    let stone = item(&state, "stone", 1);
    set_slot(&mut state, HOPPER, 0, stone);
    trigger(&mut state, HOPPER, &mut Vec::new(), &mut Vec::new());
    run(&mut state, &mut Vec::new(), &mut Vec::new());
    assert_eq!(
        state.redstone_containers.remaining(key(hopper), state.tick),
        8
    );
    for _ in 0..7 {
        step(&mut state);
    }
    assert!(state.block_entities[&key(chest)].slots[0].is_empty());
    step(&mut state);
    assert_eq!(state.block_entities[&key(chest)].slots[0].count, 1);
    assert_eq!(total(&state), 1);
}

#[test]
fn dispenser_flint_wears_only_successful_ignition_and_publishes_target() {
    let mut state = state();
    let target = super::super::offset(HOPPER, (1, 0, 0)).unwrap();
    place(&mut state, HOPPER, "dispenser", &[("facing", "east")]);
    let below = super::super::offset(target, (0, -1, 0)).unwrap();
    place(&mut state, below, "stone", &[]);
    let flint = item(&state, "flint_and_steel", 1);
    set_slot(&mut state, HOPPER, 0, flint);
    let mut writes = Vec::new();
    trigger(&mut state, HOPPER, &mut writes, &mut Vec::new());
    assert_eq!(kind(&state, target), Some("fire"));
    assert_eq!(state.block_entities[&key(HOPPER)].slots[0].damage, Some(1));
    assert!(writes.iter().any(|(pos, _)| *pos == target));
    place(&mut state, target, "stone", &[]);
    let before = state.block_entities[&key(HOPPER)].slots[0].clone();
    let mut spawned = Vec::new();
    trigger(&mut state, HOPPER, &mut writes, &mut spawned);
    assert_eq!(state.block_entities[&key(HOPPER)].slots[0], before);
    assert!(spawned.is_empty());
}

#[test]
fn dispenser_tnt_priming_consumes_once_and_owns_spawn_publication() {
    let mut state = state();
    place(&mut state, HOPPER, "dispenser", &[("facing", "east")]);
    let tnt = item(&state, "tnt", 2);
    set_slot(&mut state, HOPPER, 0, tnt);
    let mut spawned = Vec::new();
    trigger(&mut state, HOPPER, &mut Vec::new(), &mut spawned);
    assert_eq!(state.block_entities[&key(HOPPER)].slots[0].count, 1);
    assert!(
        spawned.is_empty(),
        "TNT helper owns publication, not the caller"
    );
    let (output, _, _) = crate::tick::run_tick(&mut state, &[]);
    assert_eq!(output.changes.entities_spawned.len(), 1);
    assert_eq!(state.block_entities[&key(HOPPER)].slots[0].count, 1);
}

#[test]
fn automation_hydration_does_not_preempt_native_furnace_progress() {
    let mut state = state();
    place(&mut state, HOPPER, "furnace", &[]);
    let bytes = encode(
        &state,
        HOPPER,
        "furnace",
        &state.block_entities[&key(HOPPER)].slots,
    );
    state.world.set_opaque_block_entity(HOPPER, Some(bytes));
    let chunk = state.world.chunk(ChunkPos { x: 0, z: 0 }).unwrap();
    let mut inventories = crate::redstone::custody::BlockEntities::default();
    let mut containers = ContainerState::default();
    let decoded = decode_chunk(
        &inventories,
        &containers,
        &state.registry,
        chunk,
        state.tick,
    )
    .unwrap();
    hydrate_chunk(
        &mut inventories,
        &mut containers,
        &state.registry,
        chunk,
        state.tick,
        decoded,
    );
    assert!(
        !inventories.contains_key(&key(HOPPER)),
        "furnace slots and timers must be hydrated together by the native furnace owner"
    );
}

#[test]
fn hopper_brewing_sides_keep_ingredient_fuel_and_bottle_custody_separate() {
    let mut state = state();
    let stand = super::super::offset(HOPPER, (1, 0, 0)).unwrap();
    let top = super::super::offset(stand, (0, 1, 0)).unwrap();
    let bottom = super::super::offset(stand, (0, -1, 0)).unwrap();
    place(&mut state, HOPPER, "hopper", &[("facing", "east")]);
    place(&mut state, stand, "brewing_stand", &[]);
    place(&mut state, top, "hopper", &[("facing", "down")]);
    place(&mut state, bottom, "hopper", &[("enabled", "true")]);
    let powder = item(&state, "blaze_powder", 2);
    let wart = item(&state, "nether_wart", 2);
    set_slot(&mut state, HOPPER, 0, powder);
    set_slot(&mut state, top, 0, wart);
    step(&mut state);
    assert_eq!(state.block_entities[&key(stand)].slots[3].count, 1);
    assert_eq!(state.block_entities[&key(stand)].slots[4].count, 1);
    assert!(
        state.block_entities[&key(bottom)]
            .slots
            .iter()
            .all(ItemStack::is_empty)
    );
    let bottle = item(&state, "potion", 1).with_custom_name("brewed");
    set_slot(&mut state, stand, 0, bottle.clone());
    step(&mut state);
    assert_eq!(state.block_entities[&key(bottom)].slots[0], bottle);
    assert!(state.block_entities[&key(stand)].slots[0].is_empty());
    assert_eq!(state.block_entities[&key(stand)].slots[3].count, 1);
    assert_eq!(state.block_entities[&key(stand)].slots[4].count, 1);
    assert_eq!(total(&state), 5);
}

/// Vanilla 26.3 `BrewingStandBlockEntity` sided slots: up `[3]`, down
/// `[0, 1, 2, 3]`, sides `[0, 1, 2, 4]`, each still gated by `canPlaceItem`.
/// Hence a glass bottle enters only through side/bottom bottle slots (top
/// refuses and the bottle stays in the sender), blaze powder is fuel only
/// from the side but an ingredient (slot 3) from top/bottom, and a brewing
/// ingredient enters slot 3 from top/bottom but never from the side. The
/// bottom face is exercised with an upward dropper, the only sender that
/// can insert upward; each accepted case moves exactly one item.
#[test]
fn brewing_faces_bottle_powder_ingredient_follow_vanilla_sided_slots() {
    #[derive(Clone, Copy)]
    enum Sender {
        Top,
        Side,
        Bottom,
    }
    let cases: [(&str, Sender, Option<usize>); 9] = [
        ("glass_bottle", Sender::Top, None),
        ("glass_bottle", Sender::Side, Some(0)),
        ("glass_bottle", Sender::Bottom, Some(0)),
        ("nether_wart", Sender::Side, None),
        ("nether_wart", Sender::Top, Some(3)),
        ("nether_wart", Sender::Bottom, Some(3)),
        ("blaze_powder", Sender::Side, Some(4)),
        ("blaze_powder", Sender::Top, Some(3)),
        ("blaze_powder", Sender::Bottom, Some(3)),
    ];
    for (name, sender, expected) in cases {
        let mut state = state_with_dir(None, true);
        let stand = super::super::offset(HOPPER, (1, 0, 0)).unwrap();
        let top = super::super::offset(stand, (0, 1, 0)).unwrap();
        let below = super::super::offset(stand, (0, -1, 0)).unwrap();
        place(&mut state, stand, "brewing_stand", &[]);
        let stack = item(&state, name, 2);
        let sender_pos = match sender {
            Sender::Top => {
                place(&mut state, top, "hopper", &[("facing", "down")]);
                set_slot(&mut state, top, 0, stack);
                top
            }
            Sender::Side => {
                place(&mut state, HOPPER, "hopper", &[("facing", "east")]);
                set_slot(&mut state, HOPPER, 0, stack);
                HOPPER
            }
            Sender::Bottom => {
                place(&mut state, below, "dropper", &[("facing", "up")]);
                set_slot(&mut state, below, 0, stack);
                below
            }
        };
        match sender {
            Sender::Bottom => trigger(&mut state, below, &mut Vec::new(), &mut Vec::new()),
            _ => step(&mut state),
        }
        let wanted_id = item_id(&state, name).unwrap();
        for (index, slot) in state.block_entities[&key(stand)].slots.iter().enumerate() {
            if Some(index) == expected {
                assert_eq!(slot.item_id, wanted_id, "{name} slot {index}");
                assert_eq!(slot.count, 1, "{name} slot {index}");
            } else {
                assert!(
                    slot.is_empty(),
                    "{name} through {expected:?}-slot face: stand slot {index} must stay empty, got {slot:?}"
                );
            }
        }
        assert_eq!(
            state.block_entities[&key(sender_pos)].slots[0].count,
            if expected.is_some() { 1 } else { 2 },
            "{name} expected stand slot {expected:?}"
        );
        assert_eq!(total(&state), 2, "{name} expected stand slot {expected:?}");
    }
}

#[test]
fn dispenser_flint_primes_tnt_without_duplicate_spawn_or_direct_air_publication() {
    let mut state = state();
    let target = super::super::offset(HOPPER, (1, 0, 0)).unwrap();
    place(&mut state, HOPPER, "dispenser", &[("facing", "east")]);
    place(&mut state, target, "tnt", &[]);
    let flint = item(&state, "flint_and_steel", 1);
    set_slot(&mut state, HOPPER, 0, flint);
    let mut writes = Vec::new();
    let mut spawned = Vec::new();
    trigger(&mut state, HOPPER, &mut writes, &mut spawned);
    assert_eq!(state.block_entities[&key(HOPPER)].slots[0].damage, Some(1));
    assert!(writes.is_empty());
    assert!(spawned.is_empty());
    let (output, _, _) = crate::tick::run_tick(&mut state, &[]);
    assert_eq!(output.changes.entities_spawned.len(), 1);
    assert!(
        output
            .changes
            .blocks
            .iter()
            .any(|change| change.position == target && change.state == state.registry.states.air)
    );
}

#[test]
fn s9_dispenser_bone_meal_grows_torchflower() {
    let mut state = state();
    let target = super::super::offset(HOPPER, (1, 0, 0)).unwrap();
    let below = super::super::offset(target, (0, -1, 0)).unwrap();
    place(&mut state, HOPPER, "dispenser", &[("facing", "east")]);
    place(&mut state, below, "farmland", &[("moisture", "7")]);
    place(&mut state, target, "torchflower_crop", &[("age", "0")]);
    state.world.hydro.soil.put(below, Some(576));
    let bone = item(&state, "bone_meal", 2);
    set_slot(&mut state, HOPPER, 0, bone);
    trigger(&mut state, HOPPER, &mut Vec::new(), &mut Vec::new());
    let id = state.world.block_at(target.x, target.y, target.z).unwrap();
    assert_eq!(
        mc_plants::properties::prop(&state.registry.blocks, id, "age"),
        Some("1")
    );
    assert_eq!(state.block_entities[&key(HOPPER)].slots[0].count, 1);
}

#[test]
fn dispenser_bone_meal_applies_complete_multicell_tree_plan_once() {
    let mut state = state();
    let target = super::super::offset(HOPPER, (1, 0, 0)).unwrap();
    let below = super::super::offset(target, (0, -1, 0)).unwrap();
    place(&mut state, HOPPER, "dispenser", &[("facing", "east")]);
    place(&mut state, below, "dirt", &[]);
    place(&mut state, target, "oak_sapling", &[("stage", "1")]);
    state.world.hydro.soil.put(below, Some(576));
    let expected = (0..128)
        .find_map(|tick| {
            state.tick = tick;
            state
                .registry
                .plant_rules()
                .bonemeal(&state, target, selection_seed(tick, target))
                .filter(|plan| plan.writes.len() > 1)
        })
        .expect("a supported sapling has a complete tree-growth plan");
    let bone = item(&state, "bone_meal", 2);
    set_slot(&mut state, HOPPER, 0, bone);
    let mut writes = Vec::new();
    trigger(&mut state, HOPPER, &mut writes, &mut Vec::new());
    for (pos, new) in expected.writes {
        assert_eq!(state.world.block_at(pos.x, pos.y, pos.z), Some(new));
    }
    assert!(writes.len() > 1);
    assert_eq!(state.block_entities[&key(HOPPER)].slots[0].count, 1);
}

#[test]
fn hopper_pushes_into_and_pulls_from_all_seventeen_shulker_variants() {
    for path in mc_data::block_entity_kinds::BlockEntityKind::ShulkerBox.block_paths() {
        let mut state = state();
        let destination = super::super::offset(HOPPER, (1, 0, 0)).unwrap();
        let above = super::super::offset(HOPPER, (0, 1, 0)).unwrap();
        place(
            &mut state,
            HOPPER,
            "hopper",
            &[("facing", "east"), ("enabled", "true")],
        );
        place(&mut state, destination, path, &[]);
        place(&mut state, above, path, &[]);
        let mut diamond = item(&state, "diamond", 4).with_custom_name("automation");
        let mut emerald = item(&state, "emerald", 3);
        set_slot(&mut state, HOPPER, 0, diamond.clone());
        set_slot(&mut state, above, 26, emerald.clone());
        step(&mut state);
        diamond.count = 1;
        emerald.count = 2;
        assert_eq!(
            state.block_entities[&key(destination)].slots[0],
            diamond,
            "{path}"
        );
        assert_eq!(
            state.block_entities[&key(above)].slots[26],
            emerald,
            "{path}"
        );
        assert_eq!(state.block_entities[&key(HOPPER)].slots[0].count, 3);
        assert_eq!(state.block_entities[&key(HOPPER)].slots[1].count, 1);
        assert_eq!(total(&state), 7);
        crate::shulker::run(&mut state);
        let hydrated: BTreeMap<_, _> = crate::shulker::decode_chunk(
            &crate::redstone::custody::BlockEntities::default(),
            &state.registry,
            state.world.chunk(ChunkPos { x: 0, z: 0 }).unwrap(),
        )
        .unwrap()
        .into_iter()
        .collect();
        assert_eq!(
            hydrated[&key(destination)],
            state.block_entities[&key(destination)].slots
        );
        assert_eq!(
            hydrated[&key(above)],
            state.block_entities[&key(above)].slots
        );
    }
}

#[test]
fn hopper_refuses_every_nested_shulker_without_moving_or_losing_it() {
    for path in mc_data::block_entity_kinds::BlockEntityKind::ShulkerBox.block_paths() {
        let mut state = state();
        let destination = super::super::offset(HOPPER, (1, 0, 0)).unwrap();
        place(
            &mut state,
            HOPPER,
            "hopper",
            &[("facing", "east"), ("enabled", "true")],
        );
        place(&mut state, destination, "black_shulker_box", &[]);
        let box_item = item(&state, path, 1);
        set_slot(&mut state, HOPPER, 0, box_item.clone());
        step(&mut state);
        assert_eq!(
            state.block_entities[&key(HOPPER)].slots[0],
            box_item,
            "{path}"
        );
        assert!(
            state.block_entities[&key(destination)]
                .slots
                .iter()
                .all(ItemStack::is_empty)
        );
        assert_eq!(total(&state), 1);
    }
}

#[test]
fn dropper_inserts_into_shulker_and_refuses_nested_box_without_ejection() {
    let mut state = state();
    let destination = super::super::offset(HOPPER, (1, 0, 0)).unwrap();
    place(&mut state, HOPPER, "dropper", &[("facing", "east")]);
    place(&mut state, destination, "shulker_box", &[]);
    let diamond = item(&state, "diamond", 2);
    set_slot(&mut state, HOPPER, 0, diamond);
    let mut spawned = Vec::new();
    trigger(&mut state, HOPPER, &mut Vec::new(), &mut spawned);
    assert_eq!(state.block_entities[&key(destination)].slots[0].count, 1);
    assert_eq!(state.block_entities[&key(HOPPER)].slots[0].count, 1);
    assert!(spawned.is_empty());
    let nested = item(&state, "blue_shulker_box", 1);
    set_slot(&mut state, HOPPER, 0, nested.clone());
    trigger(&mut state, HOPPER, &mut Vec::new(), &mut spawned);
    assert_eq!(state.block_entities[&key(HOPPER)].slots[0], nested);
    assert_eq!(state.block_entities[&key(destination)].slots[0].count, 1);
    assert!(
        spawned.is_empty(),
        "blocked transfer must not eject a nested box"
    );
}

#[test]
fn built_base_cooling_hopper_wal_has_no_per_tick_timer_images() {
    use crate::journal::{JournalEntry, JournalWriter};
    let mut state = state();
    state.gamerules.insert("spawn_mobs".into(), "false".into());
    // Isolate private timer revisions from unrelated terrain growth/decay.
    state
        .gamerules
        .insert("random_tick_speed".into(), "0".into());
    let chunks: rustc_hash::FxHashMap<_, _> = (-4..0)
        .flat_map(|x| (-4..0).map(move |z| (ChunkPos { x, z }, 0)))
        .collect();
    state.world.ensure_blocking(&chunks);
    for n in 0..64 {
        let x = -64 + (n % 8) * 8;
        let z = -64 + (n / 8) * 8;
        let a = BlockPos {
            x: x + 2,
            y: 201,
            z,
        };
        let b = BlockPos {
            x: x + 3,
            y: 201,
            z,
        };
        let chunk = ChunkPos {
            x: a.x.div_euclid(16),
            z: a.z.div_euclid(16),
        };
        state.tickets.insert(format!("stock-{n}"), (chunk, 0));
        place(&mut state, a, "hopper", &[("facing", "east")]);
        place(&mut state, b, "hopper", &[("facing", "west")]);
        let dirt = item(&state, "dirt", 64);
        set_slot(&mut state, a, 0, dirt.clone());
        set_slot(&mut state, a, 1, dirt);
    }
    let (out, _, _) = crate::tick::run_tick(&mut state, &[]);
    let _ = crate::core::journal_entries_for_tick(&mut state, &out).unwrap();
    let revisions: Vec<_> = state
        .world
        .snapshot()
        .iter()
        .map(|c| (c.pos, c.revision))
        .collect();
    let dir = std::env::temp_dir().join(format!("hopper-timer-wal-{}", uuid::Uuid::new_v4()));
    let mut writer = JournalWriter::open_test(&dir, 1).unwrap();
    let mut opaque_per_tick = Vec::new();
    let mut bytes_per_tick = Vec::new();
    for _ in 0..7 {
        let (out, _, _) = crate::tick::run_tick(&mut state, &[]);
        let entries = crate::core::journal_entries_for_tick(&mut state, &out).unwrap();
        opaque_per_tick.push(
            entries
                .iter()
                .filter(|e| matches!(e, JournalEntry::OpaqueBlockEntity { .. }))
                .count(),
        );
        writer.append(state.tick, state.tick, &entries).unwrap();
        writer.flush().unwrap();
        let path = dir
            .join("journal")
            .join(format!("batch-{:020}-{:020}.bin", state.tick, state.tick));
        bytes_per_tick.push(std::fs::metadata(path).unwrap().len());
    }
    eprintln!(
        "128 stocked cooling hoppers: opaque WAL entries/tick={opaque_per_tick:?}, complete WAL bytes/tick={bytes_per_tick:?}"
    );
    assert_eq!(total(&state), 8192);
    drop(writer);
    std::fs::remove_dir_all(dir).unwrap();
    assert_eq!(
        opaque_per_tick,
        vec![0; 7],
        "cooldown elapsed time is derived, not journaled every tick"
    );
    for (pos, revision) in revisions {
        assert_eq!(
            state.world.chunk_revision(pos.x, pos.z),
            revision,
            "private hopper timers must not change wire revision"
        );
    }
}

#[test]
fn native_transfers_use_free_stock_then_stop_at_reserved_floor() {
    let mut state = state();
    let target = super::super::offset(HOPPER, (1, 0, 0)).unwrap();
    place(&mut state, HOPPER, "barrel", &[]);
    place(&mut state, target, "hopper", &[]);
    let source = item(&state, "stone", 2);
    set_slot(&mut state, HOPPER, 0, source);
    crate::crafter::tests::hold_block(&mut state, HOPPER, "stone", 1);
    assert!(transfer_one(&mut state, HOPPER, target, (1, 0, 0), true));
    assert!(!transfer_one(&mut state, HOPPER, target, (1, 0, 0), true));
    let mut vehicle = vec![ItemStack::EMPTY; 5];
    assert!(!take_for_vehicle(&mut state, HOPPER, &mut vehicle));
    assert!(vehicle.iter().all(ItemStack::is_empty));
    assert_eq!(state.block_entities[&key(HOPPER)].slots[0].count, 1);
    assert_eq!(state.block_entities[&key(target)].slots[0].count, 1);
}

#[test]
fn double_chest_partner_extraction_preserves_joined_reservation_floor() {
    let mut state = state();
    let partner = super::super::offset(HOPPER, (1, 0, 0)).unwrap();
    let target = super::super::offset(HOPPER, (0, -1, 0)).unwrap();
    place(
        &mut state,
        HOPPER,
        "chest",
        &[("facing", "north"), ("type", "left")],
    );
    place(
        &mut state,
        partner,
        "chest",
        &[("facing", "north"), ("type", "right")],
    );
    place(&mut state, target, "hopper", &[]);
    let source = item(&state, "stone", 2);
    set_slot(&mut state, partner, 0, source);
    crate::crafter::tests::hold_block(&mut state, HOPPER, "stone", 1);
    assert!(transfer_one(&mut state, partner, target, (0, -1, 0), true));
    assert!(!transfer_one(&mut state, partner, target, (0, -1, 0), true));
    assert_eq!(state.block_entities[&key(partner)].slots[0].count, 1);
}

#[test]
fn reserved_dispenser_bucket_has_no_fluid_or_spawn_effect() {
    let mut state = state();
    let target = super::super::offset(HOPPER, (1, 0, 0)).unwrap();
    place(&mut state, HOPPER, "dispenser", &[("facing", "east")]);
    let source = item(&state, "water_bucket", 1);
    set_slot(&mut state, HOPPER, 0, source.clone());
    crate::crafter::tests::hold_block(&mut state, HOPPER, "water_bucket", 1);
    let mut writes = Vec::new();
    let mut spawned = Vec::new();
    trigger(&mut state, HOPPER, &mut writes, &mut spawned);
    assert!(writes.is_empty());
    assert!(spawned.is_empty());
    assert_eq!(
        state.world.block_at(target.x, target.y, target.z),
        Some(state.registry.states.air)
    );
    assert_eq!(state.block_entities[&key(HOPPER)].slots[0], source);
}

#[test]
fn reserved_dropper_flint_cannot_eject_but_dispenser_can_wear_without_breaking() {
    let mut state = state();
    let target = super::super::offset(HOPPER, (1, 0, 0)).unwrap();
    let below = super::super::offset(target, (0, -1, 0)).unwrap();
    place(&mut state, HOPPER, "dropper", &[("facing", "east")]);
    place(&mut state, below, "stone", &[]);
    let source = item(&state, "flint_and_steel", 1);
    set_slot(&mut state, HOPPER, 0, source.clone());
    crate::crafter::tests::hold_block(&mut state, HOPPER, "flint_and_steel", 1);
    let mut spawned = Vec::new();
    trigger(&mut state, HOPPER, &mut Vec::new(), &mut spawned);
    assert!(spawned.is_empty());
    assert_eq!(state.block_entities[&key(HOPPER)].slots[0], source);
    place(&mut state, HOPPER, "dispenser", &[("facing", "east")]);
    trigger(&mut state, HOPPER, &mut Vec::new(), &mut spawned);
    assert_eq!(state.block_entities[&key(HOPPER)].slots[0].damage, Some(1));
    let max = mc_data::item_semantics_26_1_2::max_damage_for_stack(
        &state.registry.item_facts,
        &state.registry.items,
        &source,
    )
    .unwrap();
    state.block_entities.get_mut(&key(HOPPER)).unwrap().slots[0].damage = Some(max - 1);
    state
        .world
        .set_block(target.x, target.y, target.z, state.registry.states.air);
    let mut writes = Vec::new();
    trigger(&mut state, HOPPER, &mut writes, &mut spawned);
    assert!(writes.is_empty());
    assert!(spawned.is_empty());
    assert_eq!(
        state.block_entities[&key(HOPPER)].slots[0].damage,
        Some(max - 1)
    );
}

#[test]
fn dispenser_places_filled_shulker_and_keeps_blocked_box() {
    let mut state = state();
    let target = super::super::offset(HOPPER, (1, 0, 0)).unwrap();
    place(&mut state, HOPPER, "dispenser", &[("facing", "east")]);
    let contents = item(&state, "diamond", 17).with_custom_name("cargo");
    let box_item = item(&state, "blue_shulker_box", 1);
    let mut fields = stack_to_fields(&state.registry.items, &box_item).unwrap();
    fields.push((
        "components".into(),
        Tag::Compound(vec![(
            "minecraft:container".into(),
            Tag::List(ListTag {
                element_type: tag_type::COMPOUND,
                elements: vec![Tag::Compound(vec![
                    ("slot".into(), Tag::Int(26)),
                    (
                        "item".into(),
                        Tag::Compound(stack_to_fields(&state.registry.items, &contents).unwrap()),
                    ),
                ])],
            }),
        )]),
    ));
    let filled = stack_from_fields(&state.registry.items, &fields)
        .unwrap()
        .unwrap();
    set_slot(&mut state, HOPPER, 0, filled.clone());
    let mut writes = Vec::new();
    let mut spawned = Vec::new();
    trigger(&mut state, HOPPER, &mut writes, &mut spawned);
    assert_eq!(kind(&state, target), Some("blue_shulker_box"));
    assert_eq!(state.block_entities[&key(target)].slots[26], contents);
    assert!(state.block_entities[&key(HOPPER)].slots[0].is_empty());
    assert!(spawned.is_empty());
    let block = super::super::at(&state, target).unwrap();
    assert_eq!(super::super::prop(block, "facing"), Some("east"));
    assert!(
        state
            .world
            .chunk(ChunkPos { x: 0, z: 0 })
            .unwrap()
            .block_entities
            .contains_key(&target)
    );
    set_slot(&mut state, HOPPER, 0, filled.clone());
    trigger(&mut state, HOPPER, &mut writes, &mut spawned);
    assert_eq!(state.block_entities[&key(HOPPER)].slots[0], filled);
    assert!(spawned.is_empty());
}

#[test]
fn dispenser_equips_empty_mob_armor_slot_once_and_preserves_components() {
    let mut state = state();
    place(&mut state, HOPPER, "dispenser", &[("facing", "east")]);
    let mob = crate::bees::tests::mob(&mut state, "minecraft:zombie", [4.5, 201.0, 3.5]);
    let slot = state.entities.slot_of(mob).unwrap();
    Arc::make_mut(&mut state.entities.row_mut(slot).appearance).equipment = Default::default();
    state.entities.row_mut(slot).loot.can_pick_up_loot = true;
    let helmet = item(&state, "diamond_helmet", 1).with_custom_name("dispensed");
    set_slot(&mut state, HOPPER, 0, helmet.clone());
    let mut spawned = Vec::new();
    trigger(&mut state, HOPPER, &mut Vec::new(), &mut spawned);
    assert_eq!(
        state.entities.row(slot).appearance.equipment[5],
        Some(helmet.clone())
    );
    assert_eq!(state.entities.row(slot).loot.drop_chances[5], 2.0);
    assert!(state.entities.row(slot).persistent);
    assert!(state.appearance_changed.contains(&mob));
    assert!(state.block_entities[&key(HOPPER)].slots[0].is_empty());
    assert!(spawned.is_empty());
    set_slot(&mut state, HOPPER, 0, helmet.clone());
    trigger(&mut state, HOPPER, &mut Vec::new(), &mut spawned);
    assert_eq!(
        state.entities.row(slot).appearance.equipment[5],
        Some(helmet)
    );
    assert_eq!(
        spawned.len(),
        1,
        "occupied armor slot ejects instead of replacing"
    );
}

#[test]
fn dispenser_waterlogs_and_drains_without_destroying_container_block() {
    let mut state = state();
    let target = super::super::offset(HOPPER, (1, 0, 0)).unwrap();
    place(&mut state, HOPPER, "dispenser", &[("facing", "east")]);
    place(&mut state, target, "oak_slab", &[("waterlogged", "false")]);
    let dry = state.world.block_at(target.x, target.y, target.z).unwrap();
    let bucket = item(&state, "water_bucket", 1);
    set_slot(&mut state, HOPPER, 0, bucket);
    let mut spawned = Vec::new();
    trigger(&mut state, HOPPER, &mut Vec::new(), &mut spawned);
    assert_eq!(kind(&state, target), Some("oak_slab"));
    assert_eq!(
        super::super::prop(super::super::at(&state, target).unwrap(), "waterlogged"),
        Some("true")
    );
    assert_eq!(
        state.block_entities[&key(HOPPER)].slots[0],
        item(&state, "bucket", 1)
    );
    trigger(&mut state, HOPPER, &mut Vec::new(), &mut spawned);
    assert_eq!(
        state.world.block_at(target.x, target.y, target.z),
        Some(dry)
    );
    assert_eq!(
        state.block_entities[&key(HOPPER)].slots[0],
        item(&state, "water_bucket", 1)
    );
    assert!(spawned.is_empty());
}

#[test]
fn dispenser_water_evaporates_in_nether_but_lava_roundtrips() {
    let mut state = state();
    state.dimension = crate::dimensions::Dimension::Nether;
    let target = super::super::offset(HOPPER, (1, 0, 0)).unwrap();
    place(&mut state, HOPPER, "dispenser", &[("facing", "east")]);
    let bucket = item(&state, "water_bucket", 1);
    set_slot(&mut state, HOPPER, 0, bucket);
    let mut spawned = Vec::new();
    trigger(&mut state, HOPPER, &mut Vec::new(), &mut spawned);
    assert_eq!(
        state.world.block_at(target.x, target.y, target.z),
        Some(state.registry.states.air)
    );
    assert_eq!(
        state.block_entities[&key(HOPPER)].slots[0],
        item(&state, "bucket", 1)
    );
    let bucket = item(&state, "lava_bucket", 1);
    set_slot(&mut state, HOPPER, 0, bucket);
    trigger(&mut state, HOPPER, &mut Vec::new(), &mut spawned);
    assert_eq!(
        state.world.block_at(target.x, target.y, target.z),
        Some(state.registry.states.lava_levels[0])
    );
    trigger(&mut state, HOPPER, &mut Vec::new(), &mut spawned);
    assert_eq!(
        state.world.block_at(target.x, target.y, target.z),
        Some(state.registry.states.air)
    );
    assert_eq!(
        state.block_entities[&key(HOPPER)].slots[0],
        item(&state, "lava_bucket", 1)
    );
    assert!(spawned.is_empty());
}

#[test]
fn dispenser_bucket_can_empty_into_an_existing_source_only_with_real_capacity() {
    for fluid in ["water", "lava"] {
        let mut state = state();
        let target = super::super::offset(HOPPER, (1, 0, 0)).unwrap();
        place(&mut state, HOPPER, "dispenser", &[("facing", "east")]);
        place(&mut state, target, fluid, &[("level", "0")]);
        let full = item(&state, &format!("{fluid}_bucket"), 1);
        set_slot(&mut state, HOPPER, 0, full);
        let mut spawned = Vec::new();
        trigger(&mut state, HOPPER, &mut Vec::new(), &mut spawned);
        assert_eq!(kind(&state, target), Some(fluid));
        assert_eq!(
            kind(
                &state,
                BlockPos {
                    x: target.x + 1,
                    ..target
                }
            ),
            Some(fluid)
        );
        assert_eq!(
            state.block_entities[&key(HOPPER)].slots[0],
            item(&state, "bucket", 1)
        );
        assert!(spawned.is_empty());
    }
}

#[test]
fn dispenser_bucket_refuses_if_capacity_is_one_short_and_admits_the_last_quantum() {
    use crate::fluids::{Fluid, hydro};
    let mut state = state();
    place(&mut state, HOPPER, "dispenser", &[("facing", "east")]);
    let first = BlockPos {
        x: HOPPER.x + 1,
        ..HOPPER
    };
    let second = BlockPos {
        x: first.x + 1,
        ..first
    };
    for at in [first, second] {
        for step in [(0, 1, 0), (0, -1, 0), (0, 0, 1), (0, 0, -1)] {
            place(
                &mut state,
                super::super::offset(at, step).unwrap(),
                "stone",
                &[],
            );
        }
    }
    place(
        &mut state,
        BlockPos {
            x: second.x + 1,
            ..second
        },
        "stone",
        &[],
    );
    let full = item(&state, "cod_bucket", 1);
    set_slot(&mut state, HOPPER, 0, full.clone());
    let mut writes = Vec::new();
    let mut spawned = Vec::new();
    hydro::write(&mut state, first, Fluid::Water, 24_000, &mut Vec::new());
    hydro::write(&mut state, second, Fluid::Water, 24_001, &mut Vec::new());
    trigger(&mut state, HOPPER, &mut writes, &mut spawned);
    assert!(writes.is_empty() && spawned.is_empty());
    assert_eq!(state.block_entities[&key(HOPPER)].slots[0], full);
    assert_eq!(hydro::free(&state, first, Fluid::Water), Some(24_000));
    assert_eq!(hydro::free(&state, second, Fluid::Water), Some(24_001));
    hydro::write(&mut state, second, Fluid::Water, 24_000, &mut Vec::new());
    trigger(&mut state, HOPPER, &mut writes, &mut spawned);
    assert_eq!(spawned.len(), 1);
    assert_eq!(writes.len(), 2);
    assert_eq!(
        state.block_entities[&key(HOPPER)].slots[0],
        item(&state, "bucket", 1)
    );
    for at in [first, second] {
        assert_eq!(hydro::free(&state, at, Fluid::Water), Some(48_000));
    }
}

#[test]
fn dispenser_bucket_never_draws_or_ejects_across_an_inactive_seam() {
    let mut state = state();
    let source = BlockPos { x: 15, ..HOPPER };
    let target = BlockPos { x: 16, ..HOPPER };
    place(&mut state, source, "dispenser", &[("facing", "east")]);
    let before = state.world.has_chunk(1, 0);
    assert!(!state.world.is_block_active(1, 0));
    for name in [
        "water_bucket",
        "bucket",
        "glass_bottle",
        "tadpole_bucket",
        "lava_bucket",
    ] {
        let held = item(&state, name, 1);
        set_slot(&mut state, source, 0, held.clone());
        let mut writes = Vec::new();
        let mut spawned = Vec::new();
        trigger(&mut state, source, &mut writes, &mut spawned);
        assert_eq!(state.world.has_chunk(target.x.div_euclid(16), 0), before);
        assert_eq!(state.block_entities[&key(source)].slots[0], held);
        assert!(writes.is_empty() && spawned.is_empty());
    }
}

#[test]
fn dispenser_bucket_bottle_pays_two_cells_and_returns_a_real_water_potion() {
    use crate::fluids::{Fluid, hydro};
    let mut state = state();
    place(&mut state, HOPPER, "dispenser", &[("facing", "east")]);
    let first = BlockPos {
        x: HOPPER.x + 1,
        ..HOPPER
    };
    let second = BlockPos {
        x: first.x + 1,
        ..first
    };
    for pos in [first, second] {
        hydro::write(&mut state, pos, Fluid::Water, 10_000, &mut Vec::new());
    }
    let bottles = item(&state, "glass_bottle", 2);
    set_slot(&mut state, HOPPER, 0, bottles);
    let mut writes = Vec::new();
    let mut spawned = Vec::new();
    trigger(&mut state, HOPPER, &mut writes, &mut spawned);
    assert_eq!(hydro::free(&state, first, Fluid::Water), Some(0));
    assert_eq!(hydro::free(&state, second, Fluid::Water), Some(4_000));
    let slots = &state.block_entities[&key(HOPPER)].slots;
    assert_eq!(slots[0], item(&state, "glass_bottle", 1));
    assert!(crate::bottles::water(&state, &slots[1]));
    assert_eq!(slots[1].count, 1);
    assert!(spawned.is_empty());
    assert_eq!(writes.len(), 2);
}

#[test]
fn dispenser_bucket_overflow_ejects_one_paid_potion_and_cauldron_refuses_top_up() {
    let mut state = state();
    place(&mut state, HOPPER, "dispenser", &[("facing", "east")]);
    let target = BlockPos {
        x: HOPPER.x + 1,
        ..HOPPER
    };
    place(&mut state, target, "water_cauldron", &[("level", "2")]);
    let full = item(&state, "water_bucket", 1);
    set_slot(&mut state, HOPPER, 0, full.clone());
    let mut writes = Vec::new();
    let mut spawned = Vec::new();
    trigger(&mut state, HOPPER, &mut writes, &mut spawned);
    assert!(writes.is_empty() && spawned.is_empty());
    assert_eq!(state.block_entities[&key(HOPPER)].slots[0], full);
    let glass = item(&state, "glass_bottle", 2);
    state
        .block_entities
        .get_mut(&key(HOPPER))
        .unwrap()
        .slots
        .fill(glass);
    trigger(&mut state, HOPPER, &mut writes, &mut spawned);
    assert_eq!(writes.len(), 1);
    assert_eq!(
        super::super::prop(super::super::at(&state, target).unwrap(), "level"),
        Some("1")
    );
    assert_eq!(
        state.block_entities[&key(HOPPER)]
            .slots
            .iter()
            .map(|s| s.count)
            .sum::<i32>(),
        17
    );
    assert_eq!(spawned.len(), 1);
    let slot = state.entities.slot_of(spawned[0]).unwrap();
    let drop = state.entities.row(slot).item.as_ref().unwrap().full_stack();
    assert!(crate::bottles::water(&state, &drop));
    assert_eq!(drop.count, 1);
}

#[test]
fn dispenser_shulker_refuses_occupied_cell_without_debit_or_ejection() {
    let mut state = state();
    place(&mut state, HOPPER, "dispenser", &[("facing", "east")]);
    crate::bees::tests::mob(&mut state, "minecraft:zombie", [4.5, 201.0, 3.5]);
    let shulker = item(&state, "shulker_box", 1);
    set_slot(&mut state, HOPPER, 0, shulker.clone());
    let mut writes = Vec::new();
    let mut spawned = Vec::new();
    trigger(&mut state, HOPPER, &mut writes, &mut spawned);
    assert_eq!(state.block_entities[&key(HOPPER)].slots[0], shulker);
    assert!(writes.is_empty());
    assert!(spawned.is_empty());
}
