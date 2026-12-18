use super::*;
use crate::boundary::PlayerInput;
use crate::tick::run_tick;
use mc_domain::ConnectionId;

struct Empty(u32);
impl mc_world::ChunkGenerator for Empty {
    fn generate(&self, pos: mc_world::ChunkPos) -> mc_world::Chunk {
        mc_world::Chunk::empty(
            pos,
            mc_world::BlockStateId(self.0),
            Identifier::parse("minecraft:plains").unwrap(),
        )
    }
}
fn fixture() -> (TickState, EntityId) {
    let registry = Arc::new(crate::registry::CoreRegistry::load(None).unwrap());
    let world = crate::world::ChunkWorld::new(
        42,
        Arc::new(Empty(registry.states.air)),
        &registry,
        mc_world::BlockStateId(registry.states.air),
        [8, 65, 8],
        mc_world::OVERWORLD_GEOMETRY,
    );
    let mut state = TickState::new(registry, world, 2, 512);
    state.gamerules.insert("spawn_mobs".into(), "false".into());
    run_tick(
        &mut state,
        &[PlayerInput::Join {
            connection: ConnectionId(1),
            uuid: uuid::Uuid::new_v4(),
            name: "frame-player".into(),
            permission_level: 0,
        }],
    );
    state.world.ensure_blocking(&state.desired_chunks());
    let actor = state.connections.entity_of(ConnectionId(1)).unwrap();
    let slot = state.entities.slot_of(actor).unwrap();
    state.entities.set_pos(slot, [6.5, 65.0, 8.5]);
    state.world.set_block(8, 65, 8, state.registry.states.stone);
    state.world.fold_overlay();
    (state, actor)
}
fn item(state: &TickState, kind: &str, count: i32) -> ItemStack {
    ItemStack::new(
        state
            .registry
            .items
            .id_of(&Identifier::parse(kind).unwrap())
            .unwrap(),
        count,
    )
}
fn place(state: &mut TickState, actor: EntityId, kind: &str) -> EntityId {
    state.players.get_mut(&actor).unwrap().inventory.slots[0] = item(state, kind, 2);
    let (output, _, _) = run_tick(
        state,
        &[PlayerInput::UseItemOn {
            connection: ConnectionId(1),
            hand: Hand::Main,
            position: BlockPos { x: 8, y: 65, z: 8 },
            face: 4,
            cursor: [0.0, 0.5, 0.5],
            sequence: 1,
        }],
    );
    assert_eq!(output.changes.entities_spawned.len(), 1);
    assert_eq!(state.players[&actor].inventory.slots[0].count, 1);
    output.changes.entities_spawned[0]
}
fn click(state: &mut TickState, target: EntityId) -> crate::boundary::TickOutput {
    run_tick(
        state,
        &[PlayerInput::InteractEntity {
            connection: ConnectionId(1),
            target,
            hand: Hand::Main,
            location: [0.0, 0.0, 0.0],
        }],
    )
    .0
}

#[test]
fn item_frame_native_place_insert_rotate_pop_and_break_preserve_custody() {
    for kind in ["minecraft:item_frame", "minecraft:glow_item_frame"] {
        let (mut state, actor) = fixture();
        let frame = place(&mut state, actor, kind);
        let slot = state.entities.slot_of(frame).unwrap();
        let mut stack = item(&state, "minecraft:diamond_sword", 1);
        stack.custom_name = Some("displayed".into());
        stack.damage = Some(17);
        state.players.get_mut(&actor).unwrap().inventory.slots[0] = stack.clone();
        click(&mut state, frame);
        assert_eq!(displayed(&state.entities, slot), Some(&stack));
        assert!(state.players[&actor].inventory.slots[0].is_empty());
        for expected in 1..=8 {
            click(&mut state, frame);
            assert_eq!(rotation(&state, slot), expected % 8);
            assert_eq!(
                analog_output(&state, cell(&state, slot), 4),
                Some((expected % 8 + 1) as u8)
            );
        }
        let attack = PlayerInput::Attack {
            connection: ConnectionId(1),
            target: frame,
        };
        let (output, _, _) = run_tick(&mut state, std::slice::from_ref(&attack));
        assert!(state.entities.slot_of(frame).is_some());
        assert!(displayed(&state.entities, slot).is_none());
        assert_eq!(output.changes.entities_spawned.len(), 1);
        let dropped = state
            .entities
            .row(
                state
                    .entities
                    .slot_of(output.changes.entities_spawned[0])
                    .unwrap(),
            )
            .item
            .as_ref()
            .unwrap()
            .full_stack();
        assert_eq!(dropped, stack);
        run_tick(&mut state, &[attack]);
        assert!(state.entities.slot_of(frame).is_none());
    }
}

#[test]
fn frame_punch_keeps_rotation_for_next_item() {
    // ITEM-FRAME-ROTATION-MEMORY: punching the display out retains
    // orientation; the next item inherits it (comparator 0 -> 4).
    let (mut state, actor) = fixture();
    let frame = place(&mut state, actor, "minecraft:item_frame");
    let slot = state.entities.slot_of(frame).unwrap();
    state.players.get_mut(&actor).unwrap().inventory.slots[0] =
        item(&state, "minecraft:diamond", 1);
    click(&mut state, frame);
    for _ in 0..3 {
        click(&mut state, frame);
    }
    assert_eq!(rotation(&state, slot), 3);
    let attack = PlayerInput::Attack {
        connection: ConnectionId(1),
        target: frame,
    };
    run_tick(&mut state, &[attack]);
    assert!(state.entities.slot_of(frame).is_some());
    assert!(displayed(&state.entities, slot).is_none());
    assert_eq!(rotation(&state, slot), 3, "rotation retained after pop");
    state.players.get_mut(&actor).unwrap().inventory.slots[0] =
        item(&state, "minecraft:emerald", 1);
    click(&mut state, frame);
    assert_eq!(rotation(&state, slot), 3);
}

#[test]
fn item_frame_generation_support_and_wal_recovery() {
    use crate::journal::{JournalWriter, Replay, replay_batches};
    let (mut state, _) = fixture();
    let position = BlockPos { x: 7, y: 65, z: 8 };
    let elytra = item(&state, "minecraft:elytra", 1);
    assert!(spawn(&mut state, position, 9, false, elytra.clone()).is_none());
    let frame = spawn(&mut state, position, 4, false, elytra.clone()).unwrap();
    assert!(spawn(&mut state, position, 4, false, elytra.clone()).is_none());
    let (mut output, _, _) = run_tick(&mut state, &[]);
    output.changes = Arc::new(ChangeSet {
        entities_spawned: vec![frame],
        ..Default::default()
    });
    let entries = crate::core::journal_entries_for_tick(&mut state, &output).unwrap();
    let root = std::env::temp_dir().join(format!("krasnokamen-frame-{}", uuid::Uuid::new_v4()));
    let mut writer = JournalWriter::open_test(&root, 1).unwrap();
    writer.append(1, output.tick, &entries).unwrap();
    writer.flush().unwrap();
    drop(writer);
    let batches =
        crate::journal::read_complete_batches_after_test(&root.join("journal"), 0).unwrap();
    let replay = replay_batches(Replay::default(), &batches);
    let mut corrupt = replay.entities[&frame.0].clone();
    corrupt.appearance.spawn_data = 6;
    assert!(validate_image(&corrupt).is_err());
    corrupt.appearance.spawn_data = 4;
    corrupt
        .appearance
        .extra
        .push((ROTATION, crate::journal::EntityDataValueImage::VarInt(8)));
    assert!(validate_image(&corrupt).is_err());
    let (mut restarted, _) = fixture();
    crate::core::restore_entity(&mut restarted, frame.0, &replay.entities[&frame.0]).unwrap();
    let slot = restarted.entities.slot_of(frame).unwrap();
    assert_eq!(displayed(&restarted.entities, slot), Some(&elytra));
    assert_eq!(
        restarted.entities.body(slot).movement,
        mc_blueprint::MovementClass::Stationary
    );
    let (_, chunks, _) = crate::core::checkpoint_data_for(&restarted, restarted.tick);
    let native = crate::native_checkpoint::encode_entities(
        crate::dimensions::Dimension::Overworld,
        &chunks,
        &restarted.registry.items,
        restarted.tick,
    )
    .unwrap();
    let config = crate::CoreConfig::new(root.join("checkpoint"), 42);
    crate::native_checkpoint::tests::write_manifest(&config, &Default::default()).unwrap();
    let store = crate::native_checkpoint::tests::fixture_store(&config).unwrap();
    let base = store.read_checkpoint().unwrap();
    store
        .commit_checkpoint(
            mc_world::native::NativeCheckpoint {
                tick: restarted.tick,
                previous_tick: base.tick,
                chunks: &[],
                entities: &native,
                players: &[],
                globals: &base.globals,
            },
            &restarted.registry.blocks,
            &restarted.registry.items,
        )
        .unwrap();
    drop(store);
    let recovered = crate::native_checkpoint::recover_offline(&config).unwrap();
    let native_replay = &recovered.dimensions[&crate::dimensions::Dimension::Overworld];
    let (mut restarted, _) = fixture();
    crate::core::restore_entity(&mut restarted, frame.0, &native_replay.entities[&frame.0])
        .unwrap();
    let slot = restarted.entities.slot_of(frame).unwrap();
    assert_eq!(displayed(&restarted.entities, slot), Some(&elytra));
    assert_eq!(restarted.entities.row(slot).appearance.spawn_data, 4);
    restarted
        .world
        .set_block(8, 65, 8, restarted.registry.states.air);
    let mut drops = Vec::new();
    blocks_changed(
        &mut restarted,
        &[(BlockPos { x: 8, y: 65, z: 8 }, state.registry.states.air)],
        &mut drops,
    );
    assert!(restarted.entities.slot_of(frame).is_none());
    assert_eq!(drops.len(), 2);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn adventure_player_pops_then_breaks_frame() {
    let (mut state, actor) = fixture();
    let frame = place(&mut state, actor, "minecraft:item_frame");
    let slot = state.entities.slot_of(frame).unwrap();
    state.players.get_mut(&actor).unwrap().inventory.slots[0] =
        item(&state, "minecraft:diamond", 1);
    click(&mut state, frame);
    state.players.get_mut(&actor).unwrap().game_mode = crate::commands::GameMode::Adventure;
    let attack = PlayerInput::Attack {
        connection: ConnectionId(1),
        target: frame,
    };
    run_tick(&mut state, std::slice::from_ref(&attack));
    assert!(state.entities.slot_of(frame).is_some());
    assert!(displayed(&state.entities, slot).is_none());
    run_tick(&mut state, &[attack]);
    assert!(state.entities.slot_of(frame).is_none());
}

#[test]
fn arrow_ejects_display_without_destroying_frame() {
    let (mut state, actor) = fixture();
    let frame = place(&mut state, actor, "minecraft:item_frame");
    let stack = item(&state, "minecraft:diamond", 1).with_custom_name("Frame treasure");
    state.players.get_mut(&actor).unwrap().inventory.slots[0] = stack.clone();
    click(&mut state, frame);
    let owner = state
        .entities
        .row(state.entities.slot_of(actor).unwrap())
        .uuid;
    let arrow = crate::projectiles::ProjectileState::new(
        crate::projectiles::ProjectileKind::Arrow,
        Some(owner),
        item(&state, "minecraft:arrow", 1),
    );
    let arrow_id =
        crate::projectiles::launch(&mut state, arrow, [6.6, 65.8, 8.5], [2.0, 0.0, 0.0]).unwrap();
    let (output, _, _) = run_tick(&mut state, &[]);
    let slot = state.entities.slot_of(frame).expect("frame survives");
    assert!(displayed(&state.entities, slot).is_none());
    let drops: Vec<_> = output
        .changes
        .entities_spawned
        .iter()
        .copied()
        .filter(|id| *id != arrow_id)
        .collect();
    assert_eq!(drops.len(), 1, "only the displayed item is dropped");
    let dropped = state
        .entities
        .row(state.entities.slot_of(drops[0]).unwrap())
        .item
        .as_ref()
        .expect("spawned entity is the dropped item")
        .full_stack();
    assert_eq!(dropped, stack);
}

#[test]
fn invulnerable_frame_keeps_display_on_melee_and_arrow_but_creative_bypasses() {
    let (mut state, actor) = fixture();
    let frame = place(&mut state, actor, "minecraft:item_frame");
    let slot = state.entities.slot_of(frame).unwrap();
    let stack = item(&state, "minecraft:diamond", 1).with_custom_name("custody");
    state.players.get_mut(&actor).unwrap().inventory.slots[0] = stack.clone();
    click(&mut state, frame);
    state.entities.row_mut(slot).controls.invulnerable = true;
    let attack = PlayerInput::Attack {
        connection: ConnectionId(1),
        target: frame,
    };
    let (output, _, _) = run_tick(&mut state, std::slice::from_ref(&attack));
    assert!(state.entities.slot_of(frame).is_some());
    assert_eq!(displayed(&state.entities, slot), Some(&stack));
    assert!(output.changes.entities_spawned.is_empty());
    let owner = state
        .entities
        .row(state.entities.slot_of(actor).unwrap())
        .uuid;
    let arrow = crate::projectiles::ProjectileState::new(
        crate::projectiles::ProjectileKind::Arrow,
        Some(owner),
        item(&state, "minecraft:arrow", 1),
    );
    crate::projectiles::launch(&mut state, arrow, [6.6, 65.8, 8.5], [2.0, 0.0, 0.0]).unwrap();
    let (output, _, _) = run_tick(&mut state, &[]);
    assert!(state.entities.slot_of(frame).is_some());
    assert_eq!(displayed(&state.entities, slot), Some(&stack));
    assert!(!output.changes.entities_spawned.iter().any(|id| {
        state
            .entities
            .slot_of(*id)
            .and_then(|slot| state.entities.row(slot).item.as_ref())
            .is_some_and(|drop| drop.full_stack() == stack)
    }));
    state.players.get_mut(&actor).unwrap().game_mode = crate::commands::GameMode::Creative;
    run_tick(&mut state, &[attack]);
    assert!(state.entities.slot_of(frame).is_none() || displayed(&state.entities, slot).is_none());
}

#[test]
fn partial_block_supports_hold_normal_and_glow_frames() {
    for support in [
        "minecraft:chest",
        "minecraft:stone_slab",
        "minecraft:oak_fence",
    ] {
        for frame_type in ["minecraft:item_frame", "minecraft:glow_item_frame"] {
            let (mut state, actor) = fixture();
            let id = Identifier::parse(support).unwrap();
            let block = state.registry.blocks.block(&id).unwrap().default.0;
            state.world.set_block(8, 65, 8, block);
            state.world.fold_overlay();
            let frame = place(&mut state, actor, frame_type);
            run_tick(&mut state, &[]);
            blocks_changed(
                &mut state,
                &[(BlockPos { x: 8, y: 65, z: 8 }, block)],
                &mut Vec::new(),
            );
            assert!(
                state.entities.slot_of(frame).is_some(),
                "{frame_type} on {support}"
            );
        }
    }
}

#[test]
fn frame_and_redstone_dust_can_share_cell_in_either_order() {
    for dust_first in [true, false] {
        let (mut state, actor) = fixture();
        state.world.set_block(7, 64, 8, state.registry.states.stone);
        state.world.fold_overlay();
        let dust = state
            .registry
            .blocks
            .block(&Identifier::parse("minecraft:redstone_wire").unwrap())
            .unwrap()
            .default
            .0;
        if dust_first {
            state.world.set_block(7, 65, 8, dust);
            state.world.fold_overlay();
        }
        let frame = place(&mut state, actor, "minecraft:item_frame");
        if !dust_first {
            state.players.get_mut(&actor).unwrap().inventory.slots[0] =
                item(&state, "minecraft:redstone", 1);
            run_tick(
                &mut state,
                &[PlayerInput::UseItemOn {
                    connection: ConnectionId(1),
                    hand: Hand::Main,
                    position: BlockPos { x: 7, y: 64, z: 8 },
                    face: 1,
                    cursor: [0.5, 1.0, 0.5],
                    sequence: 2,
                }],
            );
        }
        assert_eq!(
            state.world.block_at(7, 65, 8),
            Some(dust),
            "dust_first={dust_first}"
        );
        assert!(
            state.entities.slot_of(frame).is_some(),
            "dust_first={dust_first}"
        );
    }
}

fn new_overworld_map(state: &mut TickState) -> (i32, ItemStack) {
    let id = state
        .maps
        .allocate(
            crate::maps::SavedMap::new([0, 0], 0, crate::dimensions::Dimension::Overworld).unwrap(),
        )
        .unwrap();
    let stack = crate::maps::filled_map(state, id).unwrap();
    (id, stack)
}

fn observe_frames(state: &mut TickState) {
    state.tick = (state.tick / 5 + 1) * 5;
    crate::maps::tick(state);
}

#[test]
fn framed_map_marker_evicts_on_eject_projectile_death_creative_and_remove() {
    for kind in ["minecraft:item_frame", "minecraft:glow_item_frame"] {
        let (mut state, actor) = fixture();
        let (map_id, map_stack) = new_overworld_map(&mut state);
        let frame = place(&mut state, actor, kind);

        // 1. Punch eject leaves an empty frame and immediately drops the retained marker.
        state.players.get_mut(&actor).unwrap().inventory.slots[0] = map_stack.clone();
        click(&mut state, frame);
        observe_frames(&mut state);
        assert_eq!(state.maps.records[&map_id].frame_markers, vec![(7, 8, 90)]);
        state.maps.dirty.clear();

        let attack = PlayerInput::Attack {
            connection: ConnectionId(1),
            target: frame,
        };
        run_tick(&mut state, std::slice::from_ref(&attack));
        let slot = state.entities.slot_of(frame).expect("frame survives punch");
        assert!(displayed(&state.entities, slot).is_none());
        assert!(
            state.maps.records[&map_id].frame_markers.is_empty(),
            "{kind}: punch eject left stale marker"
        );
        assert!(state.maps.dirty.contains(&map_id));

        // 2. Projectile eject leaves an empty frame and evicts the retained marker.
        state.players.get_mut(&actor).unwrap().inventory.slots[0] = map_stack.clone();
        click(&mut state, frame);
        observe_frames(&mut state);
        assert_eq!(state.maps.records[&map_id].frame_markers, vec![(7, 8, 90)]);
        state.maps.dirty.clear();

        let owner = state
            .entities
            .row(state.entities.slot_of(actor).unwrap())
            .uuid;
        let arrow = crate::projectiles::ProjectileState::new(
            crate::projectiles::ProjectileKind::Arrow,
            Some(owner),
            item(&state, "minecraft:arrow", 1),
        );
        crate::projectiles::launch(&mut state, arrow, [6.6, 65.8, 8.5], [2.0, 0.0, 0.0]).unwrap();
        run_tick(&mut state, &[]);
        let slot = state.entities.slot_of(frame).expect("frame survives arrow");
        assert!(displayed(&state.entities, slot).is_none());
        assert!(
            state.maps.records[&map_id].frame_markers.is_empty(),
            "{kind}: arrow eject left stale marker"
        );
        assert!(state.maps.dirty.contains(&map_id));

        // 3. Creative punch (drop = false) still evicts the retained marker.
        state.players.get_mut(&actor).unwrap().inventory.slots[0] = map_stack.clone();
        click(&mut state, frame);
        observe_frames(&mut state);
        assert_eq!(state.maps.records[&map_id].frame_markers, vec![(7, 8, 90)]);
        state.maps.dirty.clear();

        state.players.get_mut(&actor).unwrap().game_mode = crate::commands::GameMode::Creative;
        run_tick(&mut state, std::slice::from_ref(&attack));
        assert!(
            state.maps.records[&map_id].frame_markers.is_empty(),
            "{kind}: creative punch left stale marker"
        );
        assert!(state.maps.dirty.contains(&map_id));
        state.players.get_mut(&actor).unwrap().game_mode = crate::commands::GameMode::Survival;

        // 4. Lethal damage / explosion death evicts the retained marker immediately.
        state.players.get_mut(&actor).unwrap().inventory.slots[0] = map_stack.clone();
        click(&mut state, frame);
        observe_frames(&mut state);
        assert_eq!(state.maps.records[&map_id].frame_markers, vec![(7, 8, 90)]);
        state.maps.dirty.clear();

        let slot = state.entities.slot_of(frame).unwrap();
        state.merge_damage.push((
            slot,
            crate::tick::DamagePiece {
                physical: None,
                custom_armor: false,
                amount: 100.0,
                kind: mc_survival::DamageKind::Explosion,
                source: None,
            },
        ));
        run_tick(&mut state, &[]);
        assert!(
            state.maps.records[&map_id].frame_markers.is_empty(),
            "{kind}: frame death left stale marker"
        );
        assert!(state.maps.dirty.contains(&map_id));

        // 5. Direct remove_entity (bypassing drop_display/death) evicts the retained marker.
        let glow = kind == "minecraft:glow_item_frame";
        let direct = spawn(
            &mut state,
            BlockPos { x: 7, y: 65, z: 8 },
            4,
            glow,
            map_stack,
        )
        .expect("respawned frame");
        observe_frames(&mut state);
        assert_eq!(state.maps.records[&map_id].frame_markers, vec![(7, 8, 90)]);
        state.maps.dirty.clear();

        let slot = state.entities.slot_of(direct).unwrap();
        state.remove_entity(slot);
        assert!(
            state.maps.records[&map_id].frame_markers.is_empty(),
            "{kind}: remove_entity left stale marker"
        );
        assert!(state.maps.dirty.contains(&map_id));
    }
}

#[test]
fn sibling_display_same_projection_preserves_marker_until_last_leaves() {
    let (mut state, _actor) = fixture();
    // Support column for stacked west-facing frames at (7, 65..=67, 8), plus
    // a north-facing frame (angle 180) and floor/south-wall pair (both angle 0).
    state.world.set_block(8, 66, 8, state.registry.states.stone);
    state.world.set_block(7, 65, 9, state.registry.states.stone);
    state.world.set_block(7, 64, 8, state.registry.states.stone);
    state.world.set_block(7, 65, 7, state.registry.states.stone);
    state.world.fold_overlay();

    let (map_a, stack_a) = new_overworld_map(&mut state);
    let (map_b, stack_b) = new_overworld_map(&mut state);

    // Two frames projecting to the exact same (7, 8, 90) for map_a: normal at y=65, glow at y=66.
    let lower = spawn(
        &mut state,
        BlockPos { x: 7, y: 65, z: 8 },
        4,
        false,
        stack_a.clone(),
    )
    .expect("lower frame");
    let upper = spawn(
        &mut state,
        BlockPos { x: 7, y: 66, z: 8 },
        4,
        true,
        stack_a.clone(),
    )
    .expect("upper glow sibling");
    // Same (x, z) but different angle (face 2 -> 180) for map_a.
    let north = spawn(
        &mut state,
        BlockPos { x: 7, y: 65, z: 8 },
        2,
        false,
        stack_a.clone(),
    )
    .expect("north-facing frame");
    // Same (x, z, 90) projection for a different map (map_b) stacked at y=67.
    state.world.set_block(8, 67, 8, state.registry.states.stone);
    state.world.fold_overlay();
    let other_map = spawn(
        &mut state,
        BlockPos { x: 7, y: 67, z: 8 },
        4,
        false,
        stack_b,
    )
    .expect("map_b frame");

    observe_frames(&mut state);
    assert!(
        state.maps.records[&map_a]
            .frame_markers
            .contains(&(7, 8, 90))
    );
    assert!(
        state.maps.records[&map_a]
            .frame_markers
            .contains(&(7, 8, 180))
    );
    assert_eq!(state.maps.records[&map_b].frame_markers, vec![(7, 8, 90)]);
    state.maps.dirty.clear();

    // Punching out the lower frame must keep (7, 8, 90) on map_a because upper still displays it,
    // and must not touch (7, 8, 180) or map_b.
    let attack_lower = PlayerInput::Attack {
        connection: ConnectionId(1),
        target: lower,
    };
    run_tick(&mut state, std::slice::from_ref(&attack_lower));
    assert!(
        state.maps.records[&map_a]
            .frame_markers
            .contains(&(7, 8, 90))
    );
    assert!(
        state.maps.records[&map_a]
            .frame_markers
            .contains(&(7, 8, 180))
    );
    assert_eq!(state.maps.records[&map_b].frame_markers, vec![(7, 8, 90)]);
    assert!(!state.maps.dirty.contains(&map_a));
    assert!(!state.maps.dirty.contains(&map_b));

    // Breaking the now-empty lower frame must also preserve upper's (7, 8, 90),
    // north's (7, 8, 180), and map_b.
    run_tick(&mut state, &[attack_lower]);
    assert!(state.entities.slot_of(lower).is_none());
    assert!(
        state.maps.records[&map_a]
            .frame_markers
            .contains(&(7, 8, 90))
    );
    assert!(
        state.maps.records[&map_a]
            .frame_markers
            .contains(&(7, 8, 180))
    );
    assert_eq!(state.maps.records[&map_b].frame_markers, vec![(7, 8, 90)]);

    // Breaking upper's support block removes the last (7, 8, 90) display of map_a:
    // (7, 8, 90) drops from map_a, while map_a keeps (7, 8, 180) and map_b keeps (7, 8, 90).
    let air = state.registry.states.air;
    state.world.set_block(8, 66, 8, air);
    state.world.fold_overlay();
    blocks_changed(
        &mut state,
        &[(BlockPos { x: 8, y: 66, z: 8 }, air)],
        &mut Vec::new(),
    );
    assert!(state.entities.slot_of(upper).is_none());
    assert!(state.entities.slot_of(north).is_some());
    assert!(state.entities.slot_of(other_map).is_some());
    assert_eq!(state.maps.records[&map_a].frame_markers, vec![(7, 8, 180)]);
    assert_eq!(state.maps.records[&map_b].frame_markers, vec![(7, 8, 90)]);
    assert!(state.maps.dirty.contains(&map_a));
    assert!(!state.maps.dirty.contains(&map_b));

    // Floor (face 1) and south wall (face 3) in the same cell both project to angle 0.
    let floor = spawn(
        &mut state,
        BlockPos { x: 7, y: 65, z: 8 },
        1,
        false,
        stack_a.clone(),
    )
    .expect("floor frame");
    let south = spawn(
        &mut state,
        BlockPos { x: 7, y: 65, z: 8 },
        3,
        false,
        stack_a,
    )
    .expect("south wall frame");
    observe_frames(&mut state);
    assert!(
        state.maps.records[&map_a]
            .frame_markers
            .contains(&(7, 8, 0))
    );

    let floor_slot = state.entities.slot_of(floor).unwrap();
    state.remove_entity(floor_slot);
    assert!(
        state.maps.records[&map_a]
            .frame_markers
            .contains(&(7, 8, 0)),
        "south sibling with identical angle 0 must keep the marker"
    );

    let south_slot = state.entities.slot_of(south).unwrap();
    state.remove_entity(south_slot);
    assert!(
        !state.maps.records[&map_a]
            .frame_markers
            .contains(&(7, 8, 0)),
        "removing the last angle-0 display must evict the marker"
    );
}

#[test]
fn held_copy_updates_after_last_frame_ejected_and_checkpoint_rejoin() {
    use crate::boundary::PlayerChange;

    let (mut state, actor) = fixture();
    state.world.set_block(8, 66, 8, state.registry.states.stone);
    state.world.fold_overlay();
    let (id, stack) = new_overworld_map(&mut state);
    state.players.get_mut(&actor).unwrap().inventory.slots[10] = stack.clone();
    let lower = spawn(
        &mut state,
        BlockPos { x: 7, y: 65, z: 8 },
        4,
        false,
        stack.clone(),
    )
    .unwrap();
    let upper = spawn(
        &mut state,
        BlockPos { x: 7, y: 66, z: 8 },
        4,
        true,
        stack.clone(),
    )
    .unwrap();
    let frame_pins = |state: &TickState, connection| {
        state.outbox[&connection]
            .iter()
            .rev()
            .find_map(|change| match change {
                PlayerChange::Map { update } if update.id == id => Some(
                    update
                        .markers
                        .iter()
                        .filter(|marker| marker.kind == 1)
                        .count(),
                ),
                _ => None,
            })
            .expect("held copy receives map update")
    };

    state.outbox.clear();
    observe_frames(&mut state);
    assert_eq!(frame_pins(&state, ConnectionId(1)), 1);

    run_tick(
        &mut state,
        &[PlayerInput::Attack {
            connection: ConnectionId(1),
            target: lower,
        }],
    );
    state.outbox.clear();
    observe_frames(&mut state);
    assert_eq!(frame_pins(&state, ConnectionId(1)), 1);

    let owner = state
        .entities
        .row(state.entities.slot_of(actor).unwrap())
        .uuid;
    let arrow = crate::projectiles::ProjectileState::new(
        crate::projectiles::ProjectileKind::Arrow,
        Some(owner),
        item(&state, "minecraft:arrow", 1),
    );
    crate::projectiles::launch(&mut state, arrow, [6.6, 66.8, 8.5], [2.0, 0.0, 0.0]).unwrap();
    let (output, _, _) = run_tick(&mut state, &[]);
    assert!(displayed(&state.entities, state.entities.slot_of(upper).unwrap()).is_none());
    let entries = crate::core::journal_entries_for_tick(&mut state, &output).unwrap();
    assert!(entries.iter().any(|entry| matches!(
        entry,
        crate::journal::JournalEntry::SavedMap { id: saved, value }
            if *saved == id && value.frame_markers.is_empty()
    )));
    state.outbox.clear();
    observe_frames(&mut state);
    assert_eq!(frame_pins(&state, ConnectionId(1)), 0);

    let mut globals = std::collections::BTreeMap::new();
    crate::maps::checkpoint(&state.maps.records, state.tick, &mut globals).unwrap();
    let recovered = crate::maps::recover(&globals).unwrap();
    state.maps = crate::maps::Maps::restore(recovered, 0).unwrap();
    run_tick(
        &mut state,
        &[PlayerInput::Leave {
            connection: ConnectionId(1),
        }],
    );
    run_tick(
        &mut state,
        &[PlayerInput::Join {
            connection: ConnectionId(2),
            uuid: uuid::Uuid::new_v4(),
            name: "map-holder".into(),
            permission_level: 0,
        }],
    );
    let holder = state.connections.entity_of(ConnectionId(2)).unwrap();
    state.players.get_mut(&holder).unwrap().inventory.slots[10] = stack;
    state.outbox.clear();
    observe_frames(&mut state);
    assert_eq!(frame_pins(&state, ConnectionId(2)), 0);
}

#[test]
fn changing_framed_map_replaces_marker_cleanly_between_maps() {
    let (mut state, actor) = fixture();
    let (map_a, stack_a) = new_overworld_map(&mut state);
    let (map_b, stack_b) = new_overworld_map(&mut state);
    let frame = place(&mut state, actor, "minecraft:item_frame");

    // Hang map_a and observe it.
    state.players.get_mut(&actor).unwrap().inventory.slots[0] = stack_a;
    click(&mut state, frame);
    observe_frames(&mut state);
    assert_eq!(state.maps.records[&map_a].frame_markers, vec![(7, 8, 90)]);
    assert!(state.maps.records[&map_b].frame_markers.is_empty());

    // Pop map_a out, hang map_b in the same frame, and observe again.
    let attack = PlayerInput::Attack {
        connection: ConnectionId(1),
        target: frame,
    };
    run_tick(&mut state, std::slice::from_ref(&attack));
    assert!(state.maps.records[&map_a].frame_markers.is_empty());

    state.players.get_mut(&actor).unwrap().inventory.slots[0] = stack_b;
    click(&mut state, frame);
    observe_frames(&mut state);
    assert!(
        state.maps.records[&map_a].frame_markers.is_empty(),
        "old map must not retain a marker after replacement"
    );
    assert_eq!(state.maps.records[&map_b].frame_markers, vec![(7, 8, 90)]);

    // Pop map_b out and hang a non-map item; neither map retains any marker.
    run_tick(&mut state, &[attack]);
    state.players.get_mut(&actor).unwrap().inventory.slots[0] =
        item(&state, "minecraft:diamond", 1);
    click(&mut state, frame);
    observe_frames(&mut state);
    assert!(state.maps.records[&map_a].frame_markers.is_empty());
    assert!(state.maps.records[&map_b].frame_markers.is_empty());
}

#[test]
fn last_frame_removal_updates_held_map_across_wal_and_native_checkpoint_rejoin() {
    use crate::boundary::{PlayerChange, TickOutput};
    use crate::hot_backup::{NATIVE_DATABASE, copy_world, published_tick_through};
    use crate::{Core, CoreConfig};
    use mc_inventory::cartography::map_id;

    type Outbox = [(ConnectionId, Vec<PlayerChange>)];

    fn observe<T>(
        core: &Core,
        updates: &mut tokio::sync::broadcast::Receiver<TickOutput>,
        phase: &str,
        mut select: impl FnMut(&TickOutput, &Outbox) -> Option<T>,
    ) -> T {
        for _ in 0..120 {
            let output = updates
                .blocking_recv()
                .unwrap_or_else(|err| panic!("{phase}: {err}; halt={:?}", core.halt_reason()));
            let outbox = core.try_drain_outbox_through(output.tick);
            for (connection, changes) in &outbox {
                for change in changes {
                    if let PlayerChange::PositionCorrected { teleport_id, .. } = change {
                        assert!(core.submit(PlayerInput::ConfirmTeleport {
                            connection: *connection,
                            teleport_id: *teleport_id,
                        }));
                    }
                }
            }
            if let Some(evidence) = select(&output, &outbox) {
                return evidence;
            }
        }
        panic!("{phase}: no matching output");
    }

    fn console(core: &Core, text: impl Into<String>) {
        let (command, done) = crate::command_console::ConsoleCommand::new(text.into());
        assert!(core.submit(PlayerInput::ConsoleCommand(command)));
        done.blocking_recv().expect("console command applied");
    }

    fn changes_for(outbox: &Outbox, viewer: ConnectionId) -> impl Iterator<Item = &PlayerChange> {
        outbox
            .iter()
            .filter(move |(connection, _)| *connection == viewer)
            .flat_map(|(_, changes)| changes)
    }

    fn frame_markers(
        outbox: &Outbox,
        viewer: ConnectionId,
        id: i32,
    ) -> Option<Vec<crate::maps::Marker>> {
        changes_for(outbox, viewer).find_map(|change| match change {
            PlayerChange::Map { update } if update.id == id => Some(
                update
                    .markers
                    .iter()
                    .filter(|marker| marker.kind == 1)
                    .cloned()
                    .collect(),
            ),
            _ => None,
        })
    }

    fn join(core: &Core, connection: ConnectionId, uuid: uuid::Uuid, name: &str) {
        assert!(core.submit(PlayerInput::Join {
            connection,
            uuid,
            name: name.into(),
            permission_level: 0,
        }));
    }

    let root = tempfile::tempdir().unwrap();
    let mut config = CoreConfig::new(root.path().join("live"), 42);
    config.view_distance = 1;
    config.simulation_distance = 0;
    config.spawn_protection = 0;
    config.checkpoint_every_ticks = u64::MAX;
    config.journal_fsync_every_batches = 1;
    let core = Core::open(config.clone()).unwrap();
    let mut updates = core.subscribe();
    let builder = ConnectionId(1);
    let observer = ConnectionId(2);
    let builder_uuid = uuid::Uuid::from_u128(1);
    let observer_uuid = uuid::Uuid::from_u128(2);
    let [sx, _, sz] = core.world_spawn();
    // Frame and support are across a chunk boundary, within the builder's
    // reach and view, but outside both players' simulation chunks. Otherwise
    // the recovered active clock could pin and load the frame's chunk.
    let x = sx.div_euclid(16) * 16 + 143;
    let z = sz.div_euclid(16) * 16 + 8;
    let far_x = x + 96;
    let y = 240;
    let chunk_at = |px: i32| mc_world::ChunkPos {
        x: px.div_euclid(16),
        z: z.div_euclid(16),
    };
    let (frame_chunk, far_chunk) = (chunk_at(x + 1), chunk_at(far_x));
    let teleport = |name: &str, px| {
        console(
            &core,
            format!(
                "tp {name} {} {y} {}",
                f64::from(px) + 0.5,
                f64::from(z) + 0.5
            ),
        );
    };
    let support = BlockPos { x: x + 2, y, z };
    join(&core, builder, builder_uuid, "FrameBuilder");
    join(&core, observer, observer_uuid, "MapObserver");
    observe(&core, &mut updates, "initial players join", |output, _| {
        let present = |uuid| {
            output
                .snapshot
                .entities
                .iter()
                .any(|entity| entity.uuid == uuid)
        };
        (present(builder_uuid) && present(observer_uuid)).then_some(())
    });
    console(&core, "gamerule spawn_mobs false");
    for (name, px) in [("FrameBuilder", x), ("MapObserver", far_x)] {
        console(&core, format!("gamemode creative {name}"));
        teleport(name, px);
    }
    observe(&core, &mut updates, "load both play areas", |output, _| {
        let loaded = |pos| output.snapshot.chunks.iter().any(|chunk| chunk.pos == pos);
        (loaded(frame_chunk) && loaded(far_chunk)).then_some(())
    });
    for (name, px) in [("FrameBuilder", x), ("MapObserver", far_x)] {
        console(&core, format!("setblock {px} {} {z} stone", y - 1));
        teleport(name, px);
    }
    console(&core, format!("setblock {} {y} {z} stone", support.x));

    let stack = |name| {
        ItemStack::new(
            core.registry()
                .items
                .id_of(&Identifier::parse(name).unwrap())
                .unwrap(),
            1,
        )
    };
    let set_slot = |connection, slot, stack| {
        assert!(core.submit(PlayerInput::CreativeSlot {
            connection,
            slot,
            stack,
        }));
    };
    set_slot(builder, 36, stack("minecraft:map"));
    assert!(core.submit(PlayerInput::UseItem {
        connection: builder,
        hand: Hand::Main,
        yaw: 0.0,
        pitch: 0.0,
        sequence: 1,
    }));
    let (id, filled) = observe(&core, &mut updates, "open a new map", |_, outbox| {
        changes_for(outbox, builder)
            .flat_map(|change| match change {
                PlayerChange::MenuContents {
                    window: 0, slots, ..
                } => slots.as_slice(),
                PlayerChange::MenuSlot {
                    window: 0, item, ..
                }
                | PlayerChange::PlayerInventorySlot { item, .. } => std::slice::from_ref(item),
                _ => &[],
            })
            .flatten()
            .find_map(|item| Some((map_id(item)?, item.clone())))
    });

    set_slot(builder, 36, stack("minecraft:item_frame"));
    assert!(core.submit(PlayerInput::UseItemOn {
        connection: builder,
        hand: Hand::Main,
        position: support,
        face: 4,
        cursor: [0.0, 0.5, 0.5],
        sequence: 2,
    }));
    let frame_type = core
        .registry()
        .entity_types
        .id_of(&Identifier::parse("minecraft:item_frame").unwrap())
        .unwrap();
    let frame = observe(&core, &mut updates, "place frame on wall", |output, _| {
        output.snapshot.entities.iter().find_map(|entity| {
            (entity.type_id == frame_type && output.changes.entities_spawned.contains(&entity.id))
                .then_some(entity.id)
        })
    });
    set_slot(builder, 36, filled.clone());
    assert!(core.submit(PlayerInput::InteractEntity {
        connection: builder,
        target: frame,
        hand: Hand::Main,
        location: [0.0; 3],
    }));
    // The second player holds the clone in their offhand, outside frame view.
    set_slot(observer, 45, filled);
    let before = observe(
        &core,
        &mut updates,
        "observer sees the framed waypoint",
        |_, outbox| frame_markers(outbox, observer, id).filter(|markers| !markers.is_empty()),
    );
    assert_eq!(before.len(), 1);
    assert_eq!(before[0].rotation, 4, "west-facing frame");

    let backup = tempfile::tempdir_in(root.path()).unwrap();
    let checkpoint = core.backup(backup.path()).unwrap().checkpoint_tick;
    let identity = core.wal_identity();
    let baseline = tempfile::tempdir_in(root.path()).unwrap();
    let checkpoint_file = || std::fs::File::open(backup.path().join(NATIVE_DATABASE)).unwrap();
    copy_world(
        backup.path(),
        baseline.path(),
        &mut checkpoint_file(),
        checkpoint,
        checkpoint,
        identity,
    )
    .unwrap();
    for _ in 0..2 {
        assert!(core.submit(PlayerInput::Attack {
            connection: builder,
            target: frame,
        }));
    }
    let mut removed = None;
    let after = observe(
        &core,
        &mut updates,
        "same observer receives removal",
        |output, outbox| {
            if output.changes.entities_removed.contains(&frame) {
                removed = Some(output.tick);
            }
            removed.and_then(|_| frame_markers(outbox, observer, id))
        },
    );
    assert!(
        after.is_empty(),
        "live observer kept old frame marker: {after:?}"
    );
    let removed = removed.unwrap();
    assert!(removed > checkpoint);
    observe(&core, &mut updates, "WAL publishes the removal", |_, _| {
        (published_tick_through(&config.world_dir, checkpoint).unwrap() >= removed).then_some(())
    });

    // Copy the original checkpoint, plus the immutable live WAL through the
    // removal. Forced/periodic checkpoints cannot absorb the removal on this
    // branch: we have not asked for another one and periodic captures are off.
    let wal = tempfile::tempdir_in(root.path()).unwrap();
    let copied = copy_world(
        &config.world_dir,
        wal.path(),
        &mut checkpoint_file(),
        checkpoint,
        removed,
        identity,
    )
    .unwrap();
    assert_eq!(copied.checkpoint_tick, checkpoint);
    assert_eq!(copied.wal_tick, removed);

    assert!(core.checkpoint(), "checkpoint after frame removal");
    core.shutdown();
    let final_tick = crate::native_checkpoint::tests::read_manifest(&config)
        .unwrap()
        .tick;
    assert!(final_tick >= removed);
    assert_eq!(
        published_tick_through(&config.world_dir, final_tick).unwrap(),
        final_tick,
    );

    for (phase, path, expected) in [
        ("pre-removal checkpoint", baseline.path(), before.as_slice()),
        ("checkpoint plus removal WAL", wal.path(), &[]),
        ("post-removal checkpoint", config.world_dir.as_path(), &[]),
    ] {
        let mut reopened_config = config.clone();
        reopened_config.world_dir = path.to_path_buf();
        let reopened = Core::open(reopened_config).unwrap();
        let mut updates = reopened.subscribe();
        let rejoined = ConnectionId(3);
        join(&reopened, rejoined, observer_uuid, "MapObserver");
        // Do not move the player or restore their inventory in the test. The
        // distant rejoin must see the saved map before local frame reconciliation
        // can erase a stale marker by inspecting the removed frame's chunk.
        let markers = observe(&reopened, &mut updates, phase, |output, outbox| {
            let markers = frame_markers(outbox, rejoined, id)?;
            let player = output
                .snapshot
                .entities
                .iter()
                .find(|entity| entity.uuid == observer_uuid)
                .expect("map recipient has rejoined");
            assert_eq!(
                player.appearance.equipment[1].as_ref().and_then(map_id),
                Some(id),
                "{phase}: saved copy belongs in the observer's offhand",
            );
            assert!(
                !output
                    .snapshot
                    .chunks
                    .iter()
                    .any(|chunk| chunk.pos == frame_chunk),
                "{phase}: frame chunk {frame_chunk:?} loaded with observer at {:?}; \
                 local reconciliation could mask a stale waypoint",
                player.position,
            );
            Some(markers)
        });
        assert_eq!(markers, expected, "{phase}: wrong waypoint list on rejoin");
        reopened.shutdown();
    }
}
