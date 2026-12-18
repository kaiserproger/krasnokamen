use super::*;
use crate::fluids::{Fluid, hydro};
use crate::journal::{CheckpointManifest, JournalEntry, JournalWriter, Replay, replay_batches};
use crate::native_checkpoint::tests::{
    read_fluids, read_manifest, write_capture_with_fluids, write_manifest_with_fluids,
};
fn named(state: &TickState, name: &str, overrides: &[(&str, &str)]) -> u32 {
    let id = mc_data::Identifier::parse(format!("minecraft:{name}")).unwrap();
    let block = state.registry.blocks.block(&id).unwrap();
    let mut props = state
        .registry
        .blocks
        .by_id(block.default)
        .unwrap()
        .properties
        .clone();
    for (key, value) in overrides {
        props.iter_mut().find(|(name, _)| name == key).unwrap().1 = (*value).into();
    }
    state
        .registry
        .blocks
        .by_name_and_props(&id, &props)
        .unwrap()
        .0
}

fn offset(pos: BlockPos, [dx, dy, dz]: [i32; 3]) -> BlockPos {
    BlockPos {
        x: pos.x + dx,
        y: pos.y + dy,
        z: pos.z + dz,
    }
}

fn stone_reach(state: &mut TickState, start: BlockPos, len: i32) {
    let stone = state.registry.states.stone;
    for x in 0..len {
        for (dy, dz) in [(-1, 0), (0, -1), (0, 1)] {
            place(state, offset(start, [x, dy, dz]), stone);
        }
    }
    for x in [-1, len] {
        place(state, offset(start, [x, 0, 0]), stone);
    }
}

fn assert_water<const N: usize>(
    state: &TickState,
    cells: [BlockPos; N],
    expected: [(u16, u32); N],
) {
    for (pos, (q, block)) in cells.into_iter().zip(expected) {
        assert_eq!(hydro::free(state, pos, Fluid::Water), Some(q), "{pos:?}");
        assert_eq!(at(state, pos, 0), block, "{pos:?}");
    }
}

#[test]
fn physics_lava_preserves_waterlogged_block_below() {
    let (mut state, _, pos) = setup();
    let wet = named(&state, "oak_fence", &[("waterlogged", "true")]);
    let lava = state.registry.states.lava_levels[0];
    let above = offset(pos, [0, 1, 0]);
    stone_reach(&mut state, above, 1);
    place(&mut state, pos, wet);
    place(&mut state, above, lava);
    run(&mut state, 30);
    assert_eq!(at(&state, pos, 0), wet);
    assert_eq!(hydro::free(&state, pos, Fluid::Water), None);
    assert_eq!(at(&state, above, 0), lava);
    assert_eq!(hydro::free(&state, above, Fluid::Lava), Some(48_000));
}

#[test]
fn physics_waterlogged_slab_seals_its_bottom_face() {
    let (mut state, _, pos) = setup();
    let wet = named(
        &state,
        "oak_slab",
        &[("type", "bottom"), ("waterlogged", "true")],
    );
    let air = state.registry.states.air;
    let below = offset(pos, [0, -1, 0]);
    place(&mut state, below, air);
    place(&mut state, pos, wet);
    run(&mut state, 5);
    assert_eq!(at(&state, pos, 0), wet);
    assert_eq!(hydro::free(&state, pos, Fluid::Water), None);
    assert_water(
        &state,
        [[0, -1, 0], [1, 0, 0], [-1, 0, 0], [0, 0, 1], [0, 0, -1]].map(|step| offset(pos, step)),
        [(0, air); 5],
    );
}

#[test]
fn physics_water_selects_nearest_descent() {
    let (mut state, _, pos) = setup();
    let s = state.registry.states;
    let cells = [
        [0, 0, 0],
        [1, 0, 0],
        [1, -1, 0],
        [-1, 0, 0],
        [0, 0, 1],
        [0, 0, -1],
    ]
    .map(|step| offset(pos, step));
    let dry = (0, s.air);
    place(&mut state, cells[2], s.air);
    place(&mut state, pos, s.water);
    run(&mut state, 4);
    assert_water(&state, cells, [(48_000, s.water), dry, dry, dry, dry, dry]);
    // Only the nearest lip is fed at tick five; it cannot spend that new
    // inflow on the drop in the same step.
    run(&mut state, 1);
    assert_water(
        &state,
        cells,
        [
            (36_000, s.water_levels[2]),
            (12_000, s.water_levels[6]),
            dry,
            dry,
            dry,
            dry,
        ],
    );
}
fn item(state: &TickState, name: &str) -> u32 {
    state
        .registry
        .items
        .id_of(&mc_data::Identifier::parse(format!("minecraft:{name}")).unwrap())
        .unwrap()
}
fn near(state: &mut TickState, player: EntityId, pos: BlockPos) {
    let slot = state.entities.slot_of(player).unwrap();
    state
        .entities
        .set_pos(slot, [pos.x as f64 + 0.5, pos.y as f64, pos.z as f64 + 2.5]);
}
fn click(pos: BlockPos, sequence: i32) -> PlayerInput {
    PlayerInput::UseItemOn {
        connection: ConnectionId(1),
        position: pos,
        hand: Hand::Main,
        face: 1,
        cursor: [0.5; 3],
        sequence,
    }
}

#[test]
fn fluid_deadlines_scoop_and_trench_wait_for_each_fifth_step() {
    let (mut state, player, centre) = setup();
    let s = state.registry.states;
    let pool = BlockPos { y: Y, ..centre };
    let lane = BlockPos {
        z: pool.z + 4,
        ..pool
    };
    let pool_cells = [-1, 0, 1].map(|dx| offset(pool, [dx, 0, 0]));
    let lane_cells = [0, 1, 2, 3, 4].map(|dx| offset(lane, [dx, 0, 0]));
    stone_reach(&mut state, pool_cells[0], 3);
    stone_reach(&mut state, lane, 5);
    let dry = (0, s.air);
    let full = (48_000, s.water);
    let held_lane = [full, dry, dry, dry, dry];
    state.tick_control.set_frozen(true);
    let frame = state.tick_control.session_tick(state.tick);
    for pos in pool_cells {
        state.write_block(pos, s.water);
    }
    for (pos, (_, block)) in lane_cells.into_iter().zip(held_lane) {
        state.write_block(pos, block);
    }
    run(&mut state, 15);
    assert_eq!(state.tick_control.session_tick(state.tick), frame);
    assert_water(&state, pool_cells, [full; 3]);
    assert_water(&state, lane_cells, held_lane);
    let slot = state.entities.slot_of(player).unwrap();
    state.entities.set_pos(
        slot,
        [
            f64::from(pool.x) + 0.5,
            f64::from(Y + 1),
            f64::from(pool.z) + 0.5,
        ],
    );
    let bucket = mc_data::ItemStack::new(item(&state, "bucket"), 1);
    state.players.get_mut(&player).unwrap().inventory.slots[0] = bucket;
    run_tick(
        &mut state,
        &[PlayerInput::UseItem {
            connection: ConnectionId(1),
            hand: Hand::Main,
            yaw: 0.0,
            pitch: 90.0,
            sequence: 1,
        }],
    );
    let bucket = mc_data::ItemStack::new(item(&state, "water_bucket"), 1);
    let mut pool_stock = [full, dry, full];
    let mut lane_stock = held_lane;
    assert_water(&state, pool_cells, pool_stock);
    assert_eq!(state.players[&player].inventory.slots[0], bucket);
    for step in 1..=10 {
        run(&mut state, 3);
        assert_eq!(
            state.tick_control.session_tick(state.tick),
            frame + step - 1
        );
        assert_water(&state, pool_cells, pool_stock);
        assert_water(&state, lane_cells, lane_stock);
        assert!(state.tick_control.step(1));
        run(&mut state, 1);
        assert_eq!(state.tick_control.session_tick(state.tick), frame + step);
        if step == 5 {
            // The first donor pays for the middle. The new inflow cannot
            // join the other donor's reach until the next water step.
            let half = (24_000, s.water_levels[4]);
            pool_stock = [half, half, full];
            lane_stock = [half, half, dry, dry, dry];
        } else if step == 10 {
            // Two buckets on the ground, the third still in the actor's slot.
            pool_stock = [(32_000, s.water_levels[3]); 3];
            let third = (16_000, s.water_levels[6]);
            lane_stock = [third, third, third, dry, dry];
        }
        assert_water(&state, pool_cells, pool_stock);
        assert_water(&state, lane_cells, lane_stock);
        assert_eq!(state.players[&player].inventory.slots[0], bucket);
    }
}

#[test]
fn offhand_bucket_wash_does_not_mine_with_main_hand() {
    let (mut state, player, centre) = setup();
    let pos = BlockPos { y: Y + 2, ..centre };
    let cobweb = named(&state, "cobweb", &[]);
    let sword = mc_data::ItemStack::new(item(&state, "diamond_sword"), 1);
    let water_bucket = item(&state, "water_bucket");
    let empty_bucket = item(&state, "bucket");
    place(&mut state, pos, cobweb);
    assert!(matches!(
        crate::fluids::flow_into(&state, pos, crate::fluids::Fluid::Water),
        Some(crate::fluids::Flow::Wash(_))
    ));
    let block_id = state
        .registry
        .blocks
        .by_id(mc_world::BlockStateId(cobweb))
        .unwrap()
        .block
        .raw_id as u32;
    let inventory = &mut state.players.get_mut(&player).unwrap().inventory;
    inventory.slots[0] = sword.clone();
    inventory.slots[mc_inventory::OFF_HAND] = mc_data::ItemStack::new(water_bucket, 1);
    // Inside a second cobweb the southward POV hits its north face.
    // The target web occupies the adjacent cell, not the hit outline.
    let hit = BlockPos {
        z: pos.z + 1,
        ..pos
    };
    place(&mut state, hit, cobweb);
    let slot = state.entities.slot_of(player).unwrap();
    state.entities.set_pos(
        slot,
        [hit.x as f64 + 0.5, centre.y as f64, hit.z as f64 + 0.5],
    );
    run_tick(
        &mut state,
        &[
            PlayerInput::UseItemOn {
                connection: ConnectionId(1),
                position: hit,
                hand: Hand::Off,
                face: 2,
                cursor: [0.5; 3],
                sequence: 1,
            },
            PlayerInput::UseItem {
                connection: ConnectionId(1),
                hand: Hand::Off,
                yaw: 0.0,
                pitch: 0.0,
                sequence: 2,
            },
        ],
    );
    assert_eq!(at(&state, hit, 0), cobweb);
    assert_eq!(
        state.world.block_at(pos.x, pos.y, pos.z),
        Some(state.registry.states.water)
    );
    let player = &state.players[&player];
    assert_eq!(
        player.inventory.slots[mc_inventory::OFF_HAND].item_id,
        empty_bucket
    );
    assert_eq!(
        player.inventory.slots[0], sword,
        "pouring must not damage the main-hand tool"
    );
    assert_eq!(
        player
            .statistics
            .get(mc_data::statistics::StatType::Mined, block_id),
        0
    );
}

fn bucket_from_near(sequence: i32, pitch: f32) -> PlayerInput {
    PlayerInput::UseItem {
        connection: ConnectionId(1),
        hand: Hand::Main,
        yaw: 180.0,
        pitch,
        sequence,
    }
}

#[test]
fn waterlogged_bucket_fill_drain_and_break_preserve_one_source_and_one_drop() {
    let (mut state, player, pos) = setup();
    near(&mut state, player, pos);
    let dry = named(
        &state,
        "oak_slab",
        &[("type", "bottom"), ("waterlogged", "false")],
    );
    let wet = named(
        &state,
        "oak_slab",
        &[("type", "bottom"), ("waterlogged", "true")],
    );
    let water_bucket = item(&state, "water_bucket");
    let bucket = item(&state, "bucket");
    place(&mut state, pos, dry);
    state.players.get_mut(&player).unwrap().inventory.slots[0] =
        mc_data::ItemStack::new(water_bucket, 1);
    let (out, _, _) = run_tick(&mut state, &[click(pos, 1), bucket_from_near(2, 30.0)]);
    assert_eq!(state.world.block_at(pos.x, pos.y, pos.z), Some(wet));
    assert_eq!(state.players[&player].inventory.slots[0].item_id, bucket);
    assert!(
        out.changes.entities_spawned.is_empty(),
        "waterlogging must not drop its block"
    );
    run_tick(&mut state, &[click(pos, 3), bucket_from_near(4, 30.0)]);
    assert_eq!(state.world.block_at(pos.x, pos.y, pos.z), Some(dry));
    assert_eq!(
        state.players[&player].inventory.slots[0].item_id,
        water_bucket
    );
    run_tick(&mut state, &[click(pos, 5), bucket_from_near(6, 30.0)]);
    assert_eq!(at(&state, pos, 0), wet);
    assert_eq!(state.players[&player].inventory.slots[0].item_id, bucket);
    let sides = [[1, 0, 0], [-1, 0, 0], [0, 0, 1], [0, 0, -1]].map(|step| offset(pos, step));
    let s = state.registry.states;
    assert_water(&state, sides, [(0, s.air); 4]);
    crate::tick::mining_tests::ready_to_finish(&mut state, ConnectionId(1), pos);
    let (out, _, _) = run_tick(
        &mut state,
        &[PlayerInput::Dig {
            connection: ConnectionId(1),
            position: pos,
            action: mc_domain::DigAction::Finish,
            face: 0,
            sequence: 7,
        }],
    );
    // A deadline inherited from the wet slab is not the released water's clock.
    assert_water(&state, [pos], [(48_000, s.water)]);
    assert_water(&state, sides, [(0, s.air); 4]);
    assert_eq!(state.players[&player].inventory.slots[0].item_id, bucket);
    let drops: Vec<_> = out
        .changes
        .entities_spawned
        .iter()
        .filter_map(|id| state.entities.slot_of(*id))
        .filter_map(|slot| state.entities.row(slot).item.as_ref())
        .collect();
    assert_eq!(drops.len(), 1);
    assert_eq!(drops[0].item_id, item(&state, "oak_slab"));
    run(&mut state, 4);
    assert_water(&state, [pos], [(48_000, s.water)]);
    assert_water(&state, sides, [(0, s.air); 4]);
    run(&mut state, 1);
    let wet_stock = (9_600, s.water_levels[7]);
    assert_water(&state, [pos], [wet_stock]);
    assert_water(&state, sides, [wet_stock; 4]);
}
#[test]
fn source_ray_respects_torch_outline_and_pays_into_the_open_neighbor_of_a_full_cell() {
    let (mut state, _, pos) = setup();
    let torch = named(&state, "torch", &[]);
    let water = state.registry.states.water;
    let target = BlockPos {
        z: pos.z + 1,
        ..pos
    };
    place(&mut state, pos, torch);
    place(&mut state, target, water);
    let eye = [pos.x as f64 + 0.5, pos.y as f64 + 0.5, pos.z as f64 - 1.5];
    assert_eq!(
        crate::fluids::bucket_target(&state, eye, 0.0, 0.0, None),
        None
    );
    let eye = [pos.x as f64 + 0.2, eye[1], eye[2]];
    assert_eq!(
        crate::fluids::bucket_target(&state, eye, 0.0, 0.0, None),
        Some((target, state.registry.states.air))
    );
    let held = mc_data::ItemStack::new(item(&state, "water_bucket"), 1);
    let player = state.connections.entity_of(ConnectionId(1)).unwrap();
    let stone = named(&state, "stone", &[]);
    let wall = BlockPos {
        z: pos.z + 2,
        ..pos
    };
    place(&mut state, wall, stone);
    let slot = state.entities.slot_of(player).unwrap();
    state.entities.set_pos(slot, [eye[0], pos.y as f64, eye[2]]);
    state.players.get_mut(&player).unwrap().inventory.slots[0] = held.clone();
    let (out, updates, _) = run_tick(
        &mut state,
        &[PlayerInput::UseItem {
            connection: ConnectionId(1),
            hand: Hand::Main,
            yaw: 0.0,
            pitch: 18.0,
            sequence: 1,
        }],
    );
    let spill = BlockPos {
        x: target.x + 1,
        ..target
    };
    assert_eq!(out.changes.blocks.len(), 1);
    assert_eq!(out.changes.blocks[0].position, spill);
    assert_eq!(at(&state, target, 1), water);
    assert_eq!(at(&state, target, 0), water);
    assert_eq!(at(&state, pos, 0), torch);
    assert_eq!(at(&state, wall, 0), stone);
    assert_eq!(
        held_item(&state, player),
        mc_data::ItemStack::new(item(&state, "bucket"), 1)
    );
    assert_eq!(
        state.players[&player]
            .statistics
            .get(mc_data::statistics::StatType::Used, held.item_id),
        1
    );
    assert!(updates.iter().any(|(id, changes)| {
        *id == ConnectionId(1)
            && changes.contains(&PlayerChange::BlockResynced {
                position: spill,
                block: water,
            })
            && changes.contains(&state.players[&player].inventory_contents())
            && changes.contains(&PlayerChange::BlockActionsAcked { sequence: 1 })
    }));
}
#[test]
fn cauldron_partial_water_refuses_pickup_and_full_roundtrip_has_no_block_loot() {
    let (mut state, player, pos) = setup();
    near(&mut state, player, pos);
    let partial = named(&state, "water_cauldron", &[("level", "2")]);
    let bucket = item(&state, "bucket");
    place(&mut state, pos, partial);
    state.players.get_mut(&player).unwrap().inventory.slots[0] = mc_data::ItemStack::new(bucket, 1);
    run_tick(&mut state, &[click(pos, 1)]);
    assert_eq!(state.world.block_at(pos.x, pos.y, pos.z), Some(partial));
    let full = named(&state, "water_cauldron", &[("level", "3")]);
    place(&mut state, pos, full);
    let (out, _, _) = run_tick(&mut state, &[click(pos, 2)]);
    assert!(out.changes.entities_spawned.is_empty());
    assert_eq!(
        state.world.block_at(pos.x, pos.y, pos.z),
        Some(named(&state, "cauldron", &[]))
    );
    assert_eq!(
        state.players[&player].inventory.slots[0].item_id,
        item(&state, "water_bucket")
    );
    run_tick(&mut state, &[click(pos, 3)]);
    assert_eq!(state.world.block_at(pos.x, pos.y, pos.z), Some(full));
}
#[test]
fn fluid_deadlines_and_empty_tombstone_survive_wal_and_manifest_restart() {
    let (mut state, _, pos) = setup();
    let s = state.registry.states;
    let cells = [pos, offset(pos, [1, 0, 0])];
    stone_reach(&mut state, pos, 2);
    place(&mut state, pos, s.water);
    for (dx, id) in [
        (2, "minecraft:flowing_water"),
        (4, "minecraft:flowing_lava"),
    ] {
        assert!(state.fluid_ticks.schedule(
            BlockPos {
                x: pos.x + dx,
                ..pos
            },
            &mc_data::Identifier::parse(id).unwrap(),
            state.tick + 100,
            -1,
        ));
    }
    let image = state.fluid_ticks.image();
    assert!(
        image
            .due
            .iter()
            .any(|tick| tick.pos == [pos.x, pos.y, pos.z])
    );
    for id in ["minecraft:flowing_water", "minecraft:flowing_lava"] {
        assert!(image.due.iter().any(|tick| tick.fluid.as_str() == id));
    }
    let dir = tempfile::tempdir().unwrap();
    let config = crate::CoreConfig::new(dir.path().to_path_buf(), 42);
    drop(crate::native_checkpoint::tests::fixture_store(&config).unwrap());
    let mut writer = JournalWriter::open_test(dir.path(), 1).unwrap();
    let mut entries = Vec::new();
    state
        .fluid_ticks
        .journal(&mut entries, state.tick, 0)
        .unwrap();
    writer.append(state.tick, state.tick, &entries).unwrap();
    writer.flush().unwrap();
    let recovered = replay_batches(
        Replay::default(),
        &crate::journal::read_complete_batches_after_test(&dir.path().join("journal"), 0).unwrap(),
    );
    assert_eq!(recovered.fluid_ticks, image);
    write_manifest_with_fluids(
        &config,
        &CheckpointManifest {
            tick: state.tick,
            ..read_manifest(&config).unwrap()
        },
        &[(
            crate::dimensions::Dimension::Overworld,
            &recovered.fluid_ticks,
        )],
    )
    .unwrap();
    state.fluid_ticks = crate::fluids::FluidTicks::from_image(
        read_fluids(&config, crate::dimensions::Dimension::Overworld),
        None,
    );
    assert_eq!(state.fluid_ticks.image(), image);
    run(&mut state, 4);
    assert_water(&state, cells, [(48_000, s.water), (0, s.air)]);
    assert_eq!(state.fluid_ticks.image(), image);
    let (out, _, _) = run_tick(&mut state, &[]);
    assert_water(&state, cells, [(24_000, s.water_levels[4]); 2]);
    assert_eq!(
        out.changes
            .blocks
            .iter()
            .map(|change| (change.position, change.state))
            .collect::<Vec<_>>(),
        cells.map(|cell| (cell, s.water_levels[4]))
    );
    let after = state.fluid_ticks.image();
    assert_eq!(&after.due[2..], &image.due[1..]);
    assert_eq!(after.next_sequence, image.next_sequence + 2);
    for (i, (row, cell)) in after.due[..2].iter().zip(cells).enumerate() {
        assert_eq!(row.pos, [cell.x, cell.y, cell.z]);
        assert_eq!(row.fluid.as_str(), "minecraft:flowing_water");
        assert_eq!(row.deadline, out.tick + 5);
        assert_eq!(row.priority, 0);
        assert_eq!(row.sequence, image.next_sequence + i as u64);
    }
    let cleared = crate::fluids::FluidTicksImage {
        due: Vec::new(),
        covered: after.covered.clone(),
        next_sequence: after.next_sequence,
    };
    let removed = after.due.iter().map(|row| row.sequence).collect();
    let recovered = replay_batches(
        Replay {
            fluid_ticks: after,
            ..Default::default()
        },
        &[(
            state.tick,
            state.tick,
            vec![JournalEntry::FluidTicks {
                delta: crate::journal::fluid_ticks::Delta {
                    tick: state.tick,
                    next_sequence: cleared.next_sequence,
                    removed,
                    ..Default::default()
                },
            }],
        )],
    );
    assert_eq!(recovered.fluid_ticks, cleared);
}
#[test]
fn placed_sign_editor_enforces_owner_range_and_journals_chunk_nbt() {
    let (mut state, player, pos) = setup();
    near(&mut state, player, pos);
    let sign = item(&state, "oak_sign");
    state.players.get_mut(&player).unwrap().inventory.slots[0] = mc_data::ItemStack::new(sign, 1);
    let floor = BlockPos {
        y: pos.y - 1,
        ..pos
    };
    let (_, outbox, _) = run_tick(&mut state, &[click(floor, 1)]);
    assert!(outbox.iter().flat_map(|(_, out)| out).any(
        |change| matches!(change,PlayerChange::SignEditorOpened{position,..} if *position==pos)
    ));
    let lines = vec!["one".into(), "two".into(), "three".into(), "four".into()];
    run_tick(
        &mut state,
        &[PlayerInput::SignUpdate {
            connection: ConnectionId(2),
            position: pos,
            front: true,
            lines: lines.clone(),
        }],
    );
    assert!(state.sign_editors.contains_key(&ConnectionId(1)));
    let (out, _, _) = run_tick(
        &mut state,
        &[PlayerInput::SignUpdate {
            connection: ConnectionId(1),
            position: pos,
            front: true,
            lines,
        }],
    );
    assert!(state.sign_editors.is_empty());
    let entries = crate::core::journal_entries_for_tick(&mut state, &out).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let mut writer = JournalWriter::open_test(dir.path(), 1).unwrap();
    writer.append(1, out.tick, &entries).unwrap();
    writer.flush().unwrap();
    let replay = replay_batches(
        Replay::default(),
        &crate::journal::read_complete_batches_after_test(&dir.path().join("journal"), 0).unwrap(),
    );
    let bytes = replay.opaque_block_entities[&(pos.x, pos.y, pos.z)]
        .as_ref()
        .unwrap();
    assert_eq!(
        state
            .world
            .chunk(crate::boundary::ChunkPos {
                x: pos.x.div_euclid(16),
                z: pos.z.div_euclid(16)
            })
            .unwrap()
            .block_entities
            .get(&pos),
        Some(bytes)
    );
    let parsed = mc_nbt::read_network(&mut bytes.as_slice()).unwrap();
    assert!(
        matches!(&parsed,mc_nbt::Tag::Compound(fields) if fields.iter().any(|(key,_)|key=="front_text"))
    );
    state.sign_editors.insert(
        ConnectionId(1),
        crate::signs::Editor {
            position: pos,
            block: state.world.block_at(pos.x, pos.y, pos.z).unwrap(),
            opened_tick: state.tick,
            front: true,
        },
    );
    let slot = state.entities.slot_of(player).unwrap();
    state
        .entities
        .set_pos(slot, [pos.x as f64 + 100.0, pos.y as f64, pos.z as f64]);
    crate::signs::update(
        &mut state,
        ConnectionId(1),
        pos,
        true,
        &vec!["bad".into(); 4],
    );
    assert!(state.sign_editors.is_empty());
    assert!(
        state.opaque_changes.is_empty(),
        "out-of-range write must not persist"
    );
}
#[test]
fn later_same_state_replacement_revokes_placed_sign_authority() {
    let (mut state, _, pos) = setup();
    let sign = named(&state, "oak_sign", &[]);
    state.sign_editors.insert(
        ConnectionId(1),
        crate::signs::Editor {
            position: pos,
            block: sign,
            opened_tick: state.tick,
            front: true,
        },
    );
    state.tick += 1;
    crate::signs::invalidate(&mut state, &[(pos, sign)]);
    assert!(state.sign_editors.is_empty());
}

#[test]
fn unsupported_attachment_and_occupied_second_cell_refuse_without_debit() {
    let (mut state, player, pos) = setup();
    near(&mut state, player, pos);
    let torch = item(&state, "torch");
    state.players.get_mut(&player).unwrap().inventory.slots[0] = mc_data::ItemStack::new(torch, 2);
    let unsupported = BlockPos {
        y: pos.y + 3,
        ..pos
    };
    run_tick(&mut state, &[click(unsupported, 1)]);
    assert_eq!(
        state
            .world
            .block_at(unsupported.x, unsupported.y, unsupported.z),
        Some(state.registry.states.air)
    );
    assert_eq!(state.players[&player].inventory.slots[0].count, 2);
    let door = item(&state, "oak_door");
    state.players.get_mut(&player).unwrap().inventory.slots[0] = mc_data::ItemStack::new(door, 2);
    let upper = BlockPos {
        y: pos.y + 1,
        ..pos
    };
    let stone = state.registry.states.stone;
    place(&mut state, upper, stone);
    run_tick(
        &mut state,
        &[click(
            BlockPos {
                y: pos.y - 1,
                ..pos
            },
            2,
        )],
    );
    assert_eq!(
        state.world.block_at(pos.x, pos.y, pos.z),
        Some(state.registry.states.air)
    );
    assert_eq!(state.players[&player].inventory.slots[0].count, 2);
    assert_eq!(state.world.block_at(upper.x, upper.y, upper.z), Some(stone));
}

#[test]
fn double_plant_replaces_clicked_vegetation_and_upper_break_drops_one_lower_loot() {
    let (mut state, player, pos) = setup();
    near(&mut state, player, pos);
    let dirt = state.registry.states.dirt;
    place(
        &mut state,
        BlockPos {
            y: pos.y - 1,
            ..pos
        },
        dirt,
    );
    let grass = named(&state, "short_grass", &[]);
    place(&mut state, pos, grass);
    let flower = item(&state, "sunflower");
    state.players.get_mut(&player).unwrap().inventory.slots[0] = mc_data::ItemStack::new(flower, 2);
    run_tick(&mut state, &[click(pos, 1)]);
    let lower = named(&state, "sunflower", &[("half", "lower")]);
    let upper = named(&state, "sunflower", &[("half", "upper")]);
    assert_eq!(state.world.block_at(pos.x, pos.y, pos.z), Some(lower));
    assert_eq!(state.world.block_at(pos.x, pos.y + 1, pos.z), Some(upper));
    assert_eq!(state.players[&player].inventory.slots[0].count, 1);
    crate::tick::mining_tests::ready_to_finish(
        &mut state,
        ConnectionId(1),
        BlockPos {
            y: pos.y + 1,
            ..pos
        },
    );
    let (out, _, _) = run_tick(
        &mut state,
        &[PlayerInput::Dig {
            connection: ConnectionId(1),
            position: BlockPos {
                y: pos.y + 1,
                ..pos
            },
            action: mc_domain::DigAction::Finish,
            face: 0,
            sequence: 2,
        }],
    );
    assert_eq!(
        state.world.block_at(pos.x, pos.y, pos.z),
        Some(state.registry.states.air)
    );
    assert_eq!(
        state.world.block_at(pos.x, pos.y + 1, pos.z),
        Some(state.registry.states.air)
    );
    let drops: Vec<_> = out
        .changes
        .entities_spawned
        .iter()
        .filter_map(|id| state.entities.slot_of(*id))
        .filter_map(|slot| state.entities.row(slot).item.as_ref())
        .collect();
    assert_eq!(drops.len(), 1);
    assert_eq!(drops[0].item_id, flower);
    assert_eq!(drops[0].count, 1);
}

#[test]
fn supported_sign_popping_tombstones_old_text_in_same_block_tick() {
    let (mut state, _, pos) = setup();
    let sign = named(&state, "oak_sign", &[]);
    place(&mut state, pos, sign);
    let mut bytes = Vec::new();
    mc_nbt::write_network(
        &mut bytes,
        &crate::signs::text_nbt(&vec!["retained".into(); 4]),
    )
    .unwrap();
    state.world.set_opaque_block_entity(pos, Some(bytes));
    let air = state.registry.states.air;
    state.world.set_block(pos.x, pos.y - 1, pos.z, air);
    let mut writes = vec![(
        BlockPos {
            y: pos.y - 1,
            ..pos
        },
        air,
    )];
    crate::tick::blocks::run(&mut state, &mut writes, &mut Vec::new(), &mut Vec::new());
    assert_eq!(state.world.block_at(pos.x, pos.y, pos.z), Some(air));
    assert!(state.world.take_block_entity_removals().contains(&pos));
}

#[test]
fn native_fluid_checkpoint_retains_identity_priority_and_absolute_deadline() {
    let (mut state, _, pos) = setup();
    let water = state.registry.states.water;
    place(&mut state, pos, water);
    state.fluid_ticks = crate::fluids::FluidTicks::default();
    let ids = [
        "minecraft:water",
        "minecraft:flowing_water",
        "minecraft:lava",
        "minecraft:flowing_lava",
    ];
    for id in ids {
        let id = mc_data::Identifier::parse(id).unwrap();
        assert!(state.fluid_ticks.schedule(pos, &id, 100, -2));
        assert!(!state.fluid_ticks.schedule(pos, &id, 100, -2));
    }
    let before = state.fluid_ticks.image();
    before.validate().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let config = crate::CoreConfig::new(dir.path().to_owned(), 42);
    let dimension = crate::dimensions::Dimension::Overworld;
    let mut native = crate::core::recover_dimension_state(&config, dimension).unwrap();
    let column = crate::boundary::ChunkPos {
        x: pos.x.div_euclid(16),
        z: pos.z.div_euclid(16),
    };
    native
        .world
        .ensure_blocking(&[(column, 0)].into_iter().collect());
    let mut capture = native.world.capture_dirty(&Default::default());
    native
        .world
        .capture_scheduled_fluid_ticks(&mut capture, &state.fluid_ticks);
    let mut manifest = read_manifest(&config).unwrap();
    manifest.tick = 40;
    write_capture_with_fluids(&config, &manifest, &[(dimension, &before)], Some(&capture)).unwrap();
    drop(capture);
    drop(native);
    let saved = read_fluids(&config, dimension);
    assert_eq!(saved, before);
    for (tick, id) in saved.due.iter().zip(ids) {
        assert_eq!(tick.fluid.as_str(), id);
        assert_eq!(tick.priority, -2);
        assert_eq!(tick.deadline, 100);
    }
    let mut reopened = crate::core::recover_dimension_state(&config, dimension).unwrap();
    let admitted = reopened
        .world
        .ensure_blocking(&[(column, 0)].into_iter().collect());
    assert!(
        reopened
            .world
            .chunk(column)
            .unwrap()
            .scheduled_fluid_ticks()
            .is_empty()
    );
    crate::fluids::hydrate(&mut reopened, &admitted, &[]);
    assert_eq!(reopened.fluid_ticks.image(), before);
}

#[test]
fn runtime_fluid_scheduling_uses_exact_source_flowing_and_waterlogged_ids() {
    let (mut state, _, pos) = setup();
    let states = state.registry.states;
    let wet = named(
        &state,
        "oak_slab",
        &[("type", "bottom"), ("waterlogged", "true")],
    );
    for (block, id, delay) in [
        (states.water_levels[0], "minecraft:water", 5),
        (states.water_levels[1], "minecraft:flowing_water", 5),
        (states.water_levels[8], "minecraft:flowing_water", 5),
        (states.lava_levels[0], "minecraft:lava", 30),
        (states.lava_levels[1], "minecraft:flowing_lava", 30),
        (states.lava_levels[8], "minecraft:flowing_lava", 30),
        (wet, "minecraft:water", 5),
    ] {
        state.fluid_ticks = crate::fluids::FluidTicks::default();
        place(&mut state, pos, block);
        let image = state.fluid_ticks.image();
        image.validate().unwrap();
        assert_eq!(image.due.len(), 1, "{id}");
        assert_eq!(image.due[0].fluid.as_str(), id);
        assert_eq!(image.due[0].deadline, state.tick + delay);
        assert_eq!(image.due[0].pos, [pos.x, pos.y, pos.z]);
        assert!(!state.fluid_ticks.schedule(
            pos,
            &mc_data::Identifier::parse("minecraft:milk").unwrap(),
            state.tick,
            0,
        ));
        assert_eq!(state.fluid_ticks.image(), image);
    }
}

#[test]
fn runtime_fluid_ticks_only_consume_matching_source_or_flowing_state() {
    for (kind, level, open, carrier, before, moved) in [
        (Fluid::Water, 0, true, false, Some(48_000), 48_000),
        (Fluid::Water, 1, true, false, Some(42_000), 42_000),
        (Fluid::Lava, 0, true, false, Some(48_000), 12_000),
        (Fluid::Lava, 1, true, false, Some(42_000), 12_000),
        (Fluid::Water, 0, false, false, Some(48_000), 0),
        (Fluid::Lava, 0, false, false, Some(48_000), 0),
        (Fluid::Water, 0, true, true, None, 0),
        (Fluid::Water, 0, false, true, None, 0),
    ] {
        let (mut state, _, pos) = setup();
        let s = state.registry.states;
        let below = offset(pos, [0, -1, 0]);
        let block = if carrier {
            named(
                &state,
                "oak_slab",
                &[("type", "bottom"), ("waterlogged", "true")],
            )
        } else {
            match kind {
                Fluid::Water => s.water_levels[level],
                Fluid::Lava => s.lava_levels[level],
            }
        };
        stone_reach(&mut state, pos, 1);
        if open {
            place(&mut state, below, s.air);
        }
        place(&mut state, pos, block);
        state.fluid_ticks = crate::fluids::FluidTicks::default();
        let [source, flowing] = match kind {
            Fluid::Water => ["minecraft:water", "minecraft:flowing_water"],
            Fluid::Lava => ["minecraft:lava", "minecraft:flowing_lava"],
        }
        .map(|id| mc_data::Identifier::parse(id).unwrap());
        let (exact, mismatched) = if level == 0 {
            (&source, &flowing)
        } else {
            (&flowing, &source)
        };
        let mut writes = Vec::new();
        let mut spawned = Vec::new();

        assert!(state.fluid_ticks.schedule(pos, mismatched, state.tick, 0));
        crate::fluids::run(&mut state, &mut writes, &mut spawned);
        assert!(writes.is_empty(), "{mismatched} must not run on {exact}");
        assert!(spawned.is_empty());
        assert_eq!(at(&state, pos, 0), block);
        assert_eq!(hydro::free(&state, pos, kind), before);
        assert_eq!(hydro::free(&state, below, kind), open.then_some(0));
        assert!(state.fluid_ticks.image().due.is_empty());

        assert!(state.fluid_ticks.schedule(pos, exact, state.tick, 0));
        crate::fluids::run(&mut state, &mut writes, &mut spawned);
        assert!(spawned.is_empty());
        assert_eq!(hydro::free(&state, pos, kind), before.map(|q| q - moved));
        assert_eq!(hydro::free(&state, below, kind), open.then_some(moved));
        if moved == 0 {
            assert!(writes.is_empty(), "{exact}: open={open} carrier={carrier}");
            assert_eq!(at(&state, pos, 0), block);
            assert_eq!(at(&state, below, 0), if open { s.air } else { s.stone });
        } else {
            let (from, to) = match (kind, level) {
                (Fluid::Water, 0) => (s.air, s.water),
                (Fluid::Water, 1) => (s.air, s.water_levels[1]),
                (Fluid::Lava, 0) => (s.lava_levels[2], s.lava_levels[6]),
                (Fluid::Lava, 1) => (s.lava_levels[3], s.lava_levels[6]),
                _ => unreachable!(),
            };
            assert_eq!(writes, [(pos, from), (below, to)]);
            assert_eq!(at(&state, pos, 0), from);
            assert_eq!(at(&state, below, 0), to);
        }
        assert!(state.fluid_ticks.image().due.is_empty());
    }
}

#[test]
fn stable_lava_with_or_without_fuel_never_polls_the_fluid_queue_for_fire() {
    for fuel in [true, false] {
        let (mut state, _, pos) = setup();
        state
            .gamerules
            .insert("random_tick_speed".into(), "0".into());
        let s = state.registry.states;
        let cells = [pos, offset(pos, [1, 0, 0])];
        let above = cells.map(|cell| offset(cell, [0, 1, 0]));
        let log = named(&state, "oak_log", &[]);
        stone_reach(&mut state, pos, if fuel { 2 } else { 1 });
        if fuel {
            place(&mut state, above[1], log);
        }
        place(&mut state, pos, s.lava_levels[0]);
        run(&mut state, 29);
        assert_eq!(hydro::free(&state, pos, Fluid::Lava), Some(48_000));
        assert_eq!(at(&state, cells[1], 0), if fuel { s.air } else { s.stone });
        run(&mut state, 1);
        let expected = if fuel {
            [(Some(24_000), s.lava_levels[4]); 2]
        } else {
            [(Some(48_000), s.lava_levels[0]), (None, s.stone)]
        };
        let check = |state: &TickState| {
            for (cell, (q, block)) in cells.into_iter().zip(expected) {
                assert_eq!(hydro::free(state, cell, Fluid::Lava), q);
                assert_eq!(at(state, cell, 0), block);
            }
            assert_eq!(at(state, above[0], 0), s.air, "fluid ticks do not ignite");
            assert_eq!(at(state, above[1], 0), if fuel { log } else { s.air });
        };
        check(&state);
        run(&mut state, 30);
        let settled = state.fluid_ticks.image();
        assert!(settled.due.is_empty());
        check(&state);
        run(&mut state, 30);
        assert_eq!(state.fluid_ticks.image(), settled);
        check(&state);
    }
}

#[test]
fn absent_chunk_checkpoint_composes_block_and_fluid_native_queues_without_admission() {
    let dir = tempfile::tempdir().unwrap();
    let registry = Arc::new(CoreRegistry::load(None).unwrap());
    let config = crate::CoreConfig::new(dir.path().to_path_buf(), 42);
    let make_world = || {
        let terrain = mc_worldgen::TerrainGenerator::new(42, Arc::clone(&registry.blocks));
        ChunkWorld::new_native(
            42,
            crate::native_checkpoint::tests::fixture_store(&config).unwrap(),
            0,
            Arc::new(terrain),
            &registry,
            mc_world::BlockStateId(registry.states.air),
            [0, 200, 0],
            mc_world::OVERWORLD_GEOMETRY,
        )
    };
    let cpos = crate::boundary::ChunkPos { x: 0, z: 0 };
    let want = [(cpos, 0)].into_iter().collect();
    let mut world = make_world();
    world.ensure_blocking(&want);
    let mut fluids = crate::fluids::FluidTicks::default();
    fluids.schedule(
        BlockPos { x: 1, y: 200, z: 1 },
        &mc_data::Identifier::parse("minecraft:water").unwrap(),
        120,
        -1,
    );
    for (x, id) in [
        (3, "minecraft:flowing_water"),
        (4, "minecraft:flowing_lava"),
    ] {
        assert!(fluids.schedule(
            BlockPos { x, y: 200, z: 1 },
            &mc_data::Identifier::parse(id).unwrap(),
            120,
            -1,
        ));
    }
    let mut blocks = crate::block_ticks::BlockTicks::default();
    blocks.schedule(mc_world::ScheduledBlockTick::new(
        BlockPos { x: 2, y: 200, z: 1 },
        mc_data::Identifier::parse("minecraft:stone").unwrap(),
        130,
        2,
    ));
    world.evict_outside(&Default::default());
    assert!(!world.has_chunk(0, 0));
    let absent_blocks = blocks.checkpoint(&mut world, 100);
    let mut capture = world.capture_dirty(&Default::default());
    world.capture_scheduled_block_ticks(&mut capture, absent_blocks);
    world.capture_scheduled_fluid_ticks(&mut capture, &fluids);
    assert!(
        !world.has_chunk(0, 0),
        "checkpoint must not activate overdue work"
    );
    write_capture_with_fluids(
        &config,
        &CheckpointManifest {
            tick: 100,
            block_ticks: blocks.image(),
            ..read_manifest(&config).unwrap()
        },
        &[(crate::dimensions::Dimension::Overworld, &fluids.image())],
        Some(&capture),
    )
    .unwrap();
    drop(capture);
    drop(world);
    let persisted = read_fluids(&config, crate::dimensions::Dimension::Overworld);
    let mut restarted = make_world();
    restarted.ensure_blocking(&want);
    let loaded = restarted.chunk(cpos).unwrap();
    assert!(loaded.scheduled_fluid_ticks().is_empty());
    assert_eq!(persisted.due.len(), 3);
    for (tick, id) in persisted.due.iter().zip([
        "minecraft:water",
        "minecraft:flowing_water",
        "minecraft:flowing_lava",
    ]) {
        assert_eq!(tick.fluid.as_str(), id);
        assert_eq!(tick.deadline, 120);
        assert_eq!(tick.priority, -1);
    }
    assert_eq!(loaded.scheduled_block_ticks().len(), 1);
    assert_eq!(loaded.scheduled_block_ticks()[0].trigger_tick, 30);
    let mut restored = crate::fluids::FluidTicks::from_image(persisted, None);
    restored.hydrate(loaded, 100);
    assert_eq!(restored.image(), fluids.image());
    assert_eq!(
        restored.image().due[0].deadline,
        120,
        "no rebasing the manifest twice"
    );
}

#[test]
fn ceiling_and_wall_hanging_signs_open_editor_publish_type_eight_and_keep_text_when_waterlogged() {
    for wall in [false, true] {
        let (mut state, player, pos) = setup();
        near(&mut state, player, pos);
        let support = if wall {
            BlockPos {
                x: pos.x - 1,
                ..pos
            }
        } else {
            BlockPos {
                y: pos.y + 1,
                ..pos
            }
        };
        let stone = state.registry.states.stone;
        place(&mut state, support, stone);
        let hanging = item(&state, "oak_hanging_sign");
        state.players.get_mut(&player).unwrap().inventory.slots[0] =
            mc_data::ItemStack::new(hanging, 2);
        let (_, outbox, _) = run_tick(
            &mut state,
            &[PlayerInput::UseItemOn {
                connection: ConnectionId(1),
                position: support,
                hand: Hand::Main,
                face: if wall { 5 } else { 0 },
                cursor: [0.5; 3],
                sequence: 1,
            }],
        );
        assert!(outbox.iter().flat_map(|(_, changes)| changes).any(|change| matches!(change, PlayerChange::SignEditorOpened { position, .. } if *position == pos)));
        let current = state.world.block_at(pos.x, pos.y, pos.z).unwrap();
        let block = state
            .registry
            .blocks
            .by_id(mc_world::BlockStateId(current))
            .unwrap();
        assert_eq!(
            block.block.id.path(),
            if wall {
                "oak_wall_hanging_sign"
            } else {
                "oak_hanging_sign"
            }
        );
        assert_eq!(state.players[&player].inventory.slots[0].count, 1);
        let (out, outbox, _) = run_tick(
            &mut state,
            &[PlayerInput::SignUpdate {
                connection: ConnectionId(1),
                position: pos,
                front: true,
                lines: vec!["hanging text".into(); 4],
            }],
        );
        assert!(outbox.iter().flat_map(|(_, changes)| changes).any(|change| matches!(change, PlayerChange::BlockEntityData { block_entity_type: 8, position, .. } if *position == pos)));
        let entries = crate::core::journal_entries_for_tick(&mut state, &out).unwrap();
        let bytes = entries
            .iter()
            .find_map(|entry| match entry {
                JournalEntry::OpaqueBlockEntity {
                    pos: at,
                    nbt: Some(bytes),
                } if *at == [pos.x, pos.y, pos.z] => Some(bytes.clone()),
                _ => None,
            })
            .unwrap();
        let parsed = mc_nbt::read_network(&mut bytes.as_slice()).unwrap();
        assert!(
            matches!(parsed, mc_nbt::Tag::Compound(fields) if fields.iter().any(|(key, value)| key == "id" && *value == mc_nbt::Tag::String("minecraft:hanging_sign".into())))
        );
        state.players.get_mut(&player).unwrap().inventory.slots[0] =
            mc_data::ItemStack::new(item(&state, "water_bucket"), 1);
        run_tick(&mut state, &[bucket_from_near(2, 29.0)]);
        let wet = state.world.block_at(pos.x, pos.y, pos.z).unwrap();
        assert_ne!(wet, current);
        let block = state
            .registry
            .blocks
            .by_id(mc_world::BlockStateId(wet))
            .unwrap();
        assert!(
            block
                .properties
                .iter()
                .any(|(key, value)| key == "waterlogged" && value == "true")
        );
        let chunk = state
            .world
            .chunk(crate::boundary::ChunkPos {
                x: pos.x.div_euclid(16),
                z: pos.z.div_euclid(16),
            })
            .unwrap();
        assert_eq!(chunk.block_entities.get(&pos), Some(&bytes));
        run_tick(&mut state, &[bucket_from_near(3, 29.0)]);
        assert_eq!(at(&state, pos, 0), current);
        let chunk = state
            .world
            .chunk(crate::boundary::ChunkPos {
                x: pos.x.div_euclid(16),
                z: pos.z.div_euclid(16),
            })
            .unwrap();
        assert_eq!(
            chunk.block_entities.get(&pos),
            Some(&bytes),
            "draining also preserves sign NBT"
        );
    }
}

#[test]
fn accepted_same_state_sign_replacement_clears_old_opaque_text() {
    for (name, item_name, face) in [
        ("oak_sign", "oak_sign", 1),
        ("oak_hanging_sign", "oak_hanging_sign", 0),
        ("oak_wall_hanging_sign", "oak_hanging_sign", 5),
    ] {
        let (mut state, player, pos) = setup();
        near(&mut state, player, pos);
        let support = match face {
            0 => BlockPos {
                y: pos.y + 1,
                ..pos
            },
            5 => BlockPos {
                x: pos.x - 1,
                ..pos
            },
            _ => BlockPos {
                y: pos.y - 1,
                ..pos
            },
        };
        let stone = state.registry.states.stone;
        place(&mut state, support, stone);
        let sign = named(
            &state,
            name,
            if face == 5 {
                &[("facing", "north")]
            } else {
                &[("rotation", "8")]
            },
        );
        place(&mut state, pos, sign);
        let mut bytes = Vec::new();
        mc_nbt::write_network(
            &mut bytes,
            &crate::signs::text_nbt(&vec!["old text".into(); 4]),
        )
        .unwrap();
        state
            .world
            .set_opaque_block_entity(pos, Some(bytes.clone()));
        // A pending break exposes air to placement, while the resident base
        // still owns the old sign and NBT. Break/re-place ends at the SAME id.
        state
            .world
            .set_block(pos.x, pos.y, pos.z, state.registry.states.air);
        let held = item(&state, item_name);
        state.players.get_mut(&player).unwrap().inventory.slots[0] =
            mc_data::ItemStack::new(held, 1);
        let (out, outbox, _) = run_tick(
            &mut state,
            &[PlayerInput::UseItemOn {
                connection: ConnectionId(1),
                position: support,
                hand: Hand::Main,
                face,
                cursor: [0.5; 3],
                sequence: 1,
            }],
        );
        assert_eq!(state.world.block_at(pos.x, pos.y, pos.z), Some(sign));
        assert!(outbox.iter().flat_map(|(_, changes)| changes).any(|change| matches!(change, PlayerChange::SignEditorOpened { position, .. } if *position == pos)));
        let chunk = state
            .world
            .chunk(crate::boundary::ChunkPos {
                x: pos.x.div_euclid(16),
                z: pos.z.div_euclid(16),
            })
            .unwrap();
        let replacement = chunk.block_entities[&pos].clone();
        let fields = mc_nbt::read_network(&mut replacement.as_slice()).unwrap();
        let kind = mc_data::block_entity_kinds::BlockEntityKind::for_block(name).unwrap();
        assert_eq!(
            fields,
            mc_nbt::Tag::Compound(vec![
                ("id".into(), mc_nbt::Tag::String(kind.vanilla_id().into())),
                ("x".into(), mc_nbt::Tag::Int(pos.x)),
                ("y".into(), mc_nbt::Tag::Int(pos.y)),
                ("z".into(), mc_nbt::Tag::Int(pos.z)),
            ]),
            "fresh default owner contains no old sign text"
        );
        let entries = crate::core::journal_entries_for_tick(&mut state, &out).unwrap();
        let tombstone = entries
            .iter()
            .position(|entry| {
                matches!(entry,
                    JournalEntry::RemoveBlockEntity { pos: at, .. } if *at == [pos.x, pos.y, pos.z]
                )
            })
            .unwrap();
        let post_image = entries
            .iter()
            .position(|entry| {
                matches!(entry,
                    JournalEntry::OpaqueBlockEntity { pos: at, nbt: Some(nbt) }
                        if *at == [pos.x, pos.y, pos.z] && nbt == &replacement
                )
            })
            .unwrap();
        assert!(
            tombstone < post_image,
            "old owner removal precedes new custody"
        );
        let mut old = Replay::default();
        old.opaque_block_entities
            .insert((pos.x, pos.y, pos.z), Some(bytes));
        let replayed = replay_batches(old, &[(state.tick, state.tick, entries)]);
        assert_eq!(
            replayed.opaque_block_entities[&(pos.x, pos.y, pos.z)],
            Some(replacement)
        );
    }
}

#[test]
fn wall_hanging_sign_survives_either_bar_end_then_pops_after_both_end_updates() {
    let (mut state, _, pos) = setup();
    let sign = named(&state, "oak_wall_hanging_sign", &[("facing", "north")]);
    let west = BlockPos {
        x: pos.x - 1,
        ..pos
    };
    let east = BlockPos {
        x: pos.x + 1,
        ..pos
    };
    let stone = state.registry.states.stone;
    place(&mut state, west, stone);
    place(&mut state, east, stone);
    place(&mut state, pos, sign);
    let air = state.registry.states.air;
    state.world.set_block(west.x, west.y, west.z, air);
    let mut writes = vec![(west, air)];
    crate::tick::blocks::run(&mut state, &mut writes, &mut Vec::new(), &mut Vec::new());
    assert_eq!(state.world.block_at(pos.x, pos.y, pos.z), Some(sign));
    state.world.fold_overlay();
    state.world.set_block(east.x, east.y, east.z, air);
    let mut writes = vec![(east, air)];
    let mut spawned = Vec::new();
    crate::tick::blocks::run(&mut state, &mut writes, &mut spawned, &mut Vec::new());
    assert_eq!(state.world.block_at(pos.x, pos.y, pos.z), Some(air));
    let drops: Vec<_> = spawned
        .iter()
        .filter_map(|id| state.entities.slot_of(*id))
        .filter_map(|slot| state.entities.row(slot).item.as_ref())
        .collect();
    assert_eq!(drops.len(), 1);
    assert_eq!(drops[0].item_id, item(&state, "oak_hanging_sign"));
}

#[test]
fn bucket_previous_cell_waterlogs_before_source_fallback_and_lava_cannot_waterlog() {
    let (mut state, _, pos) = setup();
    let dry = named(&state, "oak_hanging_sign", &[("waterlogged", "false")]);
    let wet = named(&state, "oak_hanging_sign", &[("waterlogged", "true")]);
    place(&mut state, pos, dry);
    assert_eq!(
        crate::fluids::bucket_previous(&state, pos, crate::fluids::Fluid::Water)
            .map(|change| (change.pos, change.new)),
        Some((pos, wet))
    );
    assert_eq!(
        crate::fluids::bucket_previous(&state, pos, crate::fluids::Fluid::Lava),
        None
    );
    let air = state.registry.states.air;
    place(&mut state, pos, air);
    assert_eq!(
        crate::fluids::bucket_previous(&state, pos, crate::fluids::Fluid::Water)
            .map(|change| (change.pos, change.new)),
        Some((pos, state.registry.states.water))
    );
    let source = state.registry.states.water;
    place(&mut state, pos, source);
    assert_eq!(
        crate::fluids::bucket_previous(&state, pos, crate::fluids::Fluid::Water)
            .map(|change| (change.pos, change.new)),
        Some((
            BlockPos {
                x: pos.x + 1,
                ..pos
            },
            source
        )),
        "the existing source survives, but only real capacity can take the pour"
    );
    let flowing = state.registry.states.water_levels[1];
    place(&mut state, pos, flowing);
    assert_eq!(
        crate::fluids::bucket_previous(&state, pos, crate::fluids::Fluid::Water)
            .map(|change| (change.pos, change.new)),
        Some((pos, source))
    );
}

#[test]
fn fluid_coverage_waits_for_captured_empty_flush_ack_and_retains_new_pending_work() {
    let (state, _, pos) = setup();
    let chunk = [pos.x.div_euclid(16), pos.z.div_euclid(16)];
    let mut queue = crate::fluids::FluidTicks::default();
    let water = mc_data::Identifier::parse("minecraft:water").unwrap();
    queue.schedule(pos, &water, 10, 0);
    let nonempty = queue.capture();
    queue.drain(10, &state.world, 65_536, 0);
    let empty = queue.capture();
    queue.evict_flushed(|_, _| true);
    assert!(queue.image().covered.contains(&chunk));
    let mut entries = Vec::new();
    queue.journal(&mut entries, 10, 0).unwrap();
    queue.evict_flushed(|_, _| true);
    assert!(
        queue.image().covered.contains(&chunk),
        "WAL clear cannot evict a tombstone"
    );
    queue.acknowledge_flushed(&nonempty);
    queue.evict_flushed(|_, _| true);
    assert!(
        queue.image().covered.contains(&chunk),
        "old nonempty checkpoint remains insufficient"
    );
    queue.acknowledge_flushed(&empty);
    queue.evict_flushed(|_, _| false);
    assert!(
        queue.image().covered.contains(&chunk),
        "loaded/dirty columns remain authoritative"
    );
    queue.evict_flushed(|_, _| true);
    assert!(!queue.image().covered.contains(&chunk));
    queue.journal(&mut entries, 11, 0).unwrap();
    assert!(
        matches!(entries.last(), Some(JournalEntry::FluidTicks { delta }) if delta.retired == [chunk])
    );
    // Only the second frame follows the acknowledged empty checkpoint.
    let invalid = replay_batches(Replay::default(), &[(10, 11, entries.clone())]);
    assert!(
        crate::journal::validate_replay(&invalid)
            .unwrap_err()
            .to_string()
            .contains("invalid retirement")
    );
    let replay = replay_batches(
        Replay {
            tick: 10,
            checkpoint_tick: 10,
            fluid_ticks: empty.image(),
            ..Default::default()
        },
        &[(11, 11, entries.split_off(1))],
    );
    crate::journal::validate_replay(&replay).unwrap();
    assert_eq!(replay.fluid_ticks, queue.image());
    queue.schedule(pos, &water, 20, 0);
    queue.acknowledge_flushed(&empty);
    queue.journal(&mut entries, 12, 0).unwrap();
    queue.evict_flushed(|_, _| true);
    assert_eq!(queue.image().due.len(), 1);
    assert!(queue.image().covered.contains(&chunk));
}

fn drainable(state: &TickState, pos: BlockPos) -> bool {
    state
        .world
        .is_active(pos.x.div_euclid(16), pos.z.div_euclid(16))
        && state.world.block_at(pos.x, pos.y, pos.z).is_some()
}

fn fluid_ids(names: &[&str]) -> Vec<mc_data::Identifier> {
    names
        .iter()
        .map(|name| mc_data::Identifier::parse(*name).unwrap())
        .collect()
}

fn shuffled(image: &crate::fluids::FluidTicksImage) -> crate::fluids::FluidTicksImage {
    let mut due = image.due.clone();
    // `validate` accepts any unique order, so a durable image may legitimately
    // arrive with rows and coverage reversed.
    due.reverse();
    let mut covered = image.covered.clone();
    covered.reverse();
    crate::fluids::FluidTicksImage {
        due,
        covered,
        next_sequence: image.next_sequence,
    }
}

/// Check the backlog without touching resident queue state: flush fixture
/// edits, evict the chunks, then count the pending native clears.
fn projected(queue: &crate::fluids::FluidTicks, state: &mut TickState) -> usize {
    // `setup` leaves block, debt and inhabited pins behind, and pinned chunks
    // survive eviction. Fold the inhabited pins and fence the storage
    // revisions first (this fixture world is memory-only, so the capture
    // itself writes nothing), then evict and count the pure absent payload.
    // Activity membership is left alone: residency never gates it here, and
    // the next drain still needs the active set `readmit` restores.
    let _ = state.world.capture_dirty(&Default::default());
    let flushed: Vec<(crate::boundary::ChunkPos, u64)> = state
        .world
        .resident_positions()
        .into_iter()
        .map(|pos| (pos, state.world.storage_revision(pos)))
        .collect();
    state.world.mark_flushed(&flushed);
    state.world.evict_outside(&Default::default());
    queue
        .pending_clears()
        .filter(|pos| !state.world.has_chunk(pos.x, pos.z))
        .count()
}
/// Re-admit the evicted fixture chunks for the next drain/schedule step.
fn readmit(state: &mut TickState) {
    let tick = state.tick;
    let want = state.desired_chunks();
    state.world.ensure_blocking(&want);
    state.refresh_active_chunks(tick);
}

/// Durable (even unordered) empty and nonempty coverage starts
/// checkpoint-clean and projects nothing; unknown durability stays pending.
#[test]
fn fluid_checkpoint_delta_orders_and_base_images() {
    let (mut state, _, pos) = setup();
    let chunk = [pos.x.div_euclid(16), pos.z.div_euclid(16)];
    let water = mc_data::Identifier::parse("minecraft:water").unwrap();
    let mut source = crate::fluids::FluidTicks::default();
    assert!(source.schedule(pos, &water, 10, 0));
    assert!(source.schedule(
        BlockPos {
            y: pos.y + 1,
            ..pos
        },
        &water,
        10,
        1
    ));
    assert!(drainable(&state, pos));
    let frozen = source.capture();
    let nonempty = frozen.image();
    nonempty.validate().unwrap();
    // Same durable content in canonical or reversed order starts clean.
    let reversed = shuffled(&nonempty);
    reversed.validate().unwrap();
    for base in [&nonempty, &reversed] {
        let queue = crate::fluids::FluidTicks::from_image(nonempty.clone(), Some(base));
        assert_eq!(queue.image(), nonempty);
        assert_eq!(
            projected(&queue, &mut state),
            0,
            "durable nonempty coverage must not project"
        );
        // Re-admit the evicted chunk for the next iteration.
        readmit(&mut state);
    }
    // Coverage itself need not be sorted in a valid durable image.
    let empty_pair = crate::fluids::FluidTicksImage {
        due: Vec::new(),
        covered: vec![[0, 0], [2, 3]],
        next_sequence: 0,
    };
    let reversed_empty = shuffled(&empty_pair);
    reversed_empty.validate().unwrap();
    let clean = crate::fluids::FluidTicks::from_image(empty_pair, Some(&reversed_empty));
    assert_eq!(projected(&clean, &mut state), 0);
    readmit(&mut state);
    // Unknown durability stays pending and projects its chunk once.
    let mut pending = crate::fluids::FluidTicks::from_image(nonempty.clone(), None);
    assert_eq!(projected(&pending, &mut state), 1);
    // A failed capture keeps the chunk pending; the matching ACK clears it.
    readmit(&mut state);
    assert_eq!(
        projected(&pending, &mut state),
        1,
        "checkpoint must stay retry-safe until ACK"
    );
    pending.acknowledge_flushed(&frozen);
    assert_eq!(projected(&pending, &mut state), 0);
    // Consuming the queue marks its chunk even though the live queue is empty.
    readmit(&mut state);
    let mut consumed = crate::fluids::FluidTicks::from_image(nonempty.clone(), None);
    consumed.drain(10, &state.world, 65_536, 0);
    assert!(consumed.image().due.is_empty());
    consumed.acknowledge_flushed(&frozen);
    assert_eq!(
        projected(&consumed, &mut state),
        1,
        "consumed empty clears keep their projection pending across stale captures"
    );
    // The matching empty capture clears the backlog.
    let frozen_empty = consumed.capture();
    let empty = frozen_empty.image();
    empty.validate().unwrap();
    consumed.acknowledge_flushed(&frozen_empty);
    assert_eq!(projected(&consumed, &mut state), 0);
    // Genuinely durable empty coverage starts clean and may compact away.
    let mut clean = crate::fluids::FluidTicks::from_image(empty.clone(), Some(&empty));
    assert_eq!(projected(&clean, &mut state), 0);
    clean.acknowledge_flushed(&frozen_empty);
    clean.evict_flushed(|_, _| true);
    assert!(
        !clean.image().covered.contains(&chunk),
        "genuinely durable empty coverage may compact away"
    );
}

/// Changed/new queues project once, retries stay pending, stale captures
/// never clear newer state, and journal emission is never an ACK.
#[test]
fn fluid_checkpoint_delta_changed_new_retry_and_stale_ack() {
    let (mut state, _, pos) = setup();
    let chunk = [pos.x.div_euclid(16), pos.z.div_euclid(16)];
    let other = BlockPos {
        x: (chunk[0] + 1) * 16,
        y: pos.y,
        z: pos.z,
    };
    let ids = fluid_ids(&["minecraft:water", "minecraft:flowing_water"]);
    let mut base = crate::fluids::FluidTicks::default();
    assert!(base.schedule(pos, &ids[0], 10, 0));
    let durable = base.image();
    durable.validate().unwrap();
    let mut queue = crate::fluids::FluidTicks::from_image(durable.clone(), Some(&durable));
    assert_eq!(projected(&queue, &mut state), 0);
    // Re-admit, then change one row and add a brand-new chunk.
    readmit(&mut state);
    assert!(drainable(&state, pos));
    queue.drain(10, &state.world, 65_536, 0);
    assert!(queue.schedule(pos, &ids[1], 11, 0));
    assert!(queue.schedule(other, &ids[0], 12, 0));
    let frozen = queue.capture();
    let changed = frozen.image();
    changed.validate().unwrap();
    assert_eq!(changed.due.len(), 2);
    // Journal emission carries WAL authority but must not clear the backlog.
    let mut entries = Vec::new();
    queue.journal(&mut entries, 10, 0).unwrap();
    assert!(matches!(
        entries.last(),
        Some(JournalEntry::FluidTicks { .. })
    ));
    assert_eq!(
        projected(&queue, &mut state),
        2,
        "changed and new queues project once"
    );
    // A failed capture keeps both chunks pending; the matching ACK clears them.
    readmit(&mut state);
    assert_eq!(
        projected(&queue, &mut state),
        2,
        "checkpoint must stay retry-safe until ACK"
    );
    queue.acknowledge_flushed(&frozen);
    assert_eq!(projected(&queue, &mut state), 0);
    // A stale capture after newer schedule/consume clears nothing newer: the
    // rescheduled chunk stays pending while the already-consumed empty chunk
    // legitimately acknowledges.
    readmit(&mut state);
    assert!(queue.schedule(pos, &ids[0], 13, 0));
    queue.drain(13, &state.world, 65_536, 0);
    let stale = queue.capture();
    assert!(queue.schedule(other, &ids[1], 14, 0));
    queue.acknowledge_flushed(&frozen);
    queue.acknowledge_flushed(&stale);
    assert_eq!(
        projected(&queue, &mut state),
        1,
        "stale ACK after newer schedule/consume must not clear the newer chunk"
    );
    // A bare sequence step is manifest authority, not a content change.
    let before_step = queue.image();
    let mut stepped = before_step.clone();
    stepped.next_sequence += 1;
    stepped.validate().unwrap();
    let mut resequenced = crate::fluids::FluidTicks::from_image(stepped, Some(&before_step));
    assert_eq!(
        projected(&resequenced, &mut state),
        0,
        "next_sequence alone must not mark chunks"
    );
    readmit(&mut state);
    assert!(resequenced.schedule(pos, &ids[0], 15, 0));
    assert_eq!(
        projected(&resequenced, &mut state),
        1,
        "new schedule after a clean base still projects"
    );
}
