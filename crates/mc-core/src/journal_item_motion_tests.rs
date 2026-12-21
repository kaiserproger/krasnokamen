use super::*;
use mc_data::ItemStack;

fn stone(state: &TickState) -> u32 {
    state
        .registry
        .items
        .id_of(&mc_data::Identifier::parse("minecraft:stone").unwrap())
        .unwrap()
}

fn water_item(count: i32, x: f64) -> (TickState, EntityId) {
    let (mut state, _, centre) = crate::hostile_tests::setup(12.0);
    state.gamerules.insert("spawn_mobs".into(), "false".into());
    let stone_id = state.registry.states.stone;
    let water = state.registry.states.water;
    let center_z = centre[2] as i32;
    for x in 13..=22 {
        for z in center_z - 2..=center_z + 2 {
            let inside = (14..=21).contains(&x) && (center_z - 1..=center_z + 1).contains(&z);
            for y in 200..=203 {
                let id = if inside && (201..=202).contains(&y) {
                    water
                } else {
                    stone_id
                };
                state.world.set_block(x, y, z, id);
            }
        }
    }
    state.world.fold_overlay();
    let stack = ItemStack::new(stone(&state), count);
    let item = crate::tick::spawn_item_entity(&mut state, [x, 201.0, centre[2]], stack);
    let slot = state.entities.slot_of(item).unwrap();
    state.entities.row_mut(slot).age = 123;
    state.entities.body_mut(slot).pickup_delay = 100;
    state.entities.set_vel(slot, [6.0, 0.0, 0.0]);
    (state, item)
}

fn assert_item(replay: &Replay, state: &TickState, item: EntityId, count: i32) {
    let slot = state.entities.slot_of(item).unwrap();
    let row = state.entities.row(slot);
    let saved = &replay.entities[&item.0];
    assert_eq!(saved.uuid, row.uuid.to_string());
    assert_eq!(
        saved.item.as_ref().unwrap(),
        &row.item.as_ref().unwrap().full_stack()
    );
    assert_eq!(saved.item.as_ref().unwrap().count, count);
    assert_eq!(saved.pos, state.entities.pos(slot));
    assert_eq!(saved.vel, state.entities.vel(slot));
    assert_eq!(saved.ground, state.entities.ground(slot));
    assert_eq!(saved.age, row.age);
    assert_eq!(saved.pickup_delay, state.entities.body(slot).pickup_delay);
    let stacks: Vec<_> = replay
        .entities
        .iter()
        .filter(|(_, row)| row.item.is_some())
        .collect();
    assert_eq!(stacks.len(), 1);
    assert_eq!(*stacks[0].0, item.0);
    assert_eq!(stacks[0].1.item.as_ref().unwrap().count, count);
}

fn motion_pose() -> MotionPose {
    MotionPose {
        position: [2.5, 65.0, 8.5],
        velocity: [0.25, 0.0, -0.125],
        rotation: [45.0, 15.0],
        ground: false,
    }
}

#[test]
fn empty_and_single_motion_spans_keep_adjacent_records() {
    let pose = motion_pose();
    let mut rows = [
        JournalEntry::RemoveEntity { id: 9, tick: 37 },
        pose.item_entry(EntityId(4), 37, 7, 9),
        pose.entity_entry(EntityId(2)),
    ];
    let bytes = serde_json::to_vec(&rows).unwrap();
    order_motion_span(&mut rows[1..1], MotionSpan::Existing);
    order_motion_span(&mut rows[1..2], MotionSpan::Existing);
    order_motion_span(&mut rows[2..], MotionSpan::Travel);
    assert_eq!(serde_json::to_vec(&rows).unwrap(), bytes);
}

#[test]
fn mixed_motion_order_preserves_neighbours_and_per_id_bytes() {
    let pose = motion_pose();
    let rows = [
        pose.entity_entry(EntityId(91)),
        pose.item_entry(EntityId(2), 37, 11, 3),
        pose.entity_entry(EntityId(10)),
        pose.item_entry(EntityId(23), 37, 7, 9),
        pose.entity_entry(EntityId(1)),
    ];
    let bytes = rows.each_ref().map(|row| serde_json::to_vec(row).unwrap());
    for layout in [[0usize, 3, 2, 1, 4], [0, 2, 1, 3, 4], [0, 1, 3, 2, 4]] {
        let mut emitted = layout.map(|i| rows[i].clone());
        order_motion_span(&mut emitted[1..4], MotionSpan::Existing);
        for (entry, expected) in emitted.iter().zip(&bytes) {
            assert_eq!(&serde_json::to_vec(entry).unwrap(), expected);
        }
    }
}

#[test]
fn existing_motion_precedes_new_stack_and_its_first_pose_across_insertion_orders() {
    for layout in [[3usize, 0, 2, 1], [1, 2, 0, 3]] {
        let mut state = fixture();
        let stone = stone(&state);
        let spawn = |s: &mut TickState, x| {
            crate::tick::spawn_item_entity(s, [x, 65.0, 8.5], ItemStack::new(stone, 1))
        };
        let ids = [
            spawn(&mut state, 2.5),
            spawn_idle_cow(&mut state, 5.5),
            spawn(&mut state, 8.5),
            spawn(&mut state, 11.5),
        ];
        let slot = state.entities.slot_of(ids[1]).unwrap();
        state.entities.set_faction(slot, 1);
        let _ = step(&mut state);
        let mut previous = std::mem::take(&mut state.journal_scan.motion);
        for i in layout {
            let id = ids[i];
            let slot = state.entities.slot_of(id).unwrap();
            let [x, y, z] = state.entities.pos(slot);
            state.entities.set_pos(slot, [x + 0.25, y, z]);
            state
                .journal_scan
                .motion
                .insert(id, previous.remove(&id).unwrap());
        }
        assert!(previous.is_empty());
        let born = spawn(&mut state, 14.5);
        let entries = step(&mut state);
        let records: Vec<_> = entries
            .iter()
            .filter_map(|row| match row {
                JournalEntry::ItemMotion { id, .. } => Some(("item", *id)),
                JournalEntry::EntityMotion { id, .. } => Some(("body", *id)),
                JournalEntry::Entity { id, .. } if *id == born.0 => Some(("stack", *id)),
                _ => None,
            })
            .collect();
        assert_eq!(
            records,
            [
                ("item", ids[0].0),
                ("body", ids[1].0),
                ("item", ids[2].0),
                ("item", ids[3].0),
                ("stack", born.0),
                ("item", born.0)
            ]
        );
    }
}

#[test]
fn travel_orders_only_retained_poses_after_companion_snaps() {
    let mut state = fixture();
    let ids: Vec<_> = (0..6)
        .map(|i| spawn_idle_cow(&mut state, 2.5 + 2.0 * f64::from(i)))
        .collect();
    let _ = step(&mut state);
    let (output, _, _) = crate::tick::run_tick(&mut state, &[]);
    for i in [3usize, 1, 2, 0] {
        state.journal_scan.track_carriage_animal(ids[i]);
    }
    state.companion_travel.snapped.extend([ids[5], ids[4]]);
    let entries = journal_entries_for_tick(&mut state, &output).unwrap();
    let poses: Vec<_> = entries
        .iter()
        .filter_map(|row| match row {
            JournalEntry::EntityMotion { id, .. } => Some(*id),
            _ => None,
        })
        .collect();
    assert_eq!(poses, [5usize, 4, 0, 1, 2, 3].map(|i| ids[i].0));
}

#[cfg(debug_assertions)]
#[test]
#[should_panic(expected = "duplicate wire id")]
fn motion_rejects_duplicate_id_even_across_variants() {
    let pose = motion_pose();
    let mut rows = [
        pose.entity_entry(EntityId(8)),
        pose.item_entry(EntityId(8), 37, 7, 9),
    ];
    order_motion_span(&mut rows, MotionSpan::Existing);
}

#[cfg(debug_assertions)]
#[test]
#[should_panic(expected = "duplicate wire id")]
fn travel_rejects_duplicate_motion_keys() {
    let pose = motion_pose();
    let mut rows = [
        pose.entity_entry(EntityId(8)),
        pose.entity_entry(EntityId(8)),
    ];
    order_motion_span(&mut rows, MotionSpan::Travel);
}

#[cfg(debug_assertions)]
#[test]
#[should_panic(expected = "unexpected record")]
fn motion_rejects_a_non_pose_record() {
    let mut rows = [JournalEntry::RemoveEntity { id: 4, tick: 37 }];
    order_motion_span(&mut rows, MotionSpan::Existing);
}

#[cfg(debug_assertions)]
#[test]
#[should_panic(expected = "unexpected record")]
fn travel_rejects_item_motion() {
    let mut rows = [motion_pose().item_entry(EntityId(4), 37, 7, 9)];
    order_motion_span(&mut rows, MotionSpan::Travel);
}

#[cfg(not(debug_assertions))]
#[test]
fn invalid_motion_spans_preserve_bytes_without_panicking() {
    let pose = motion_pose();
    let item = pose.item_entry(EntityId(8), 37, 7, 9);
    let body = pose.entity_entry(EntityId(8));
    let mut rows = [body.clone(), item.clone(), pose.entity_entry(EntityId(1))];
    let bytes = serde_json::to_vec(&rows).unwrap();
    order_motion_span(&mut rows, MotionSpan::Travel);
    assert_eq!(serde_json::to_vec(&rows).unwrap(), bytes);
    order_motion_span(&mut rows, MotionSpan::Existing);
    let expected = [pose.entity_entry(EntityId(1)), item, body];
    assert_eq!(
        serde_json::to_vec(&rows).unwrap(),
        serde_json::to_vec(&expected).unwrap()
    );
}

#[test]
fn finite_water_stack_crosses_chunks_and_late_motion_cannot_resurrect_a_removed_stack() {
    let root = tempfile::tempdir().unwrap();
    let (mut state, item) = water_item(17, 15.4);
    let slot = state.entities.slot_of(item).unwrap();
    let mut writer = JournalWriter::open_test(root.path(), 1).unwrap();
    let birth = step(&mut state);
    writer.append(1, state.tick, &birth).unwrap();
    let initial = state.entities.pos(slot);
    assert_eq!((initial[0].floor() as i32).div_euclid(16), 0);
    let mut crossed = false;
    let mut old_motion = None;
    for _ in 0..8 {
        let previous_chunk = (state.entities.pos(slot)[0].floor() as i32).div_euclid(16);
        let entries = step(&mut state);
        let motion = entries
            .iter()
            .find(|entry| {
                matches!(entry,
                    JournalEntry::ItemMotion { id, .. } if *id == item.0
                )
            })
            .expect("native water motion must produce a compact pose");
        if old_motion.is_none() {
            old_motion = Some(motion.clone());
        }
        if (state.entities.pos(slot)[0].floor() as i32).div_euclid(16) != previous_chunk {
            crossed = true;
            assert!(
                entries.iter().any(|entry| matches!(entry,
                    JournalEntry::Entity { id, item: Some(stack), .. }
                        if *id == item.0 && stack.count == 17
                )),
                "the chunk crossing also carries the full stack image"
            );
        }
        writer.append(state.tick, state.tick, &entries).unwrap();
    }
    assert!(crossed);
    assert!(state.entities.pos(slot)[0] > initial[0]);
    assert!(
        state.entities.vel(slot)[1] > 0.0,
        "water buoyancy, not a manually assigned pose"
    );
    let [x, y, z] = state.entities.pos(slot).map(|value| value.floor() as i32);
    assert_eq!(
        state.world.block_at(x, y, z),
        Some(state.registry.states.water)
    );
    writer.flush().unwrap();
    let batches =
        crate::journal::read_complete_batches_after_test(&root.path().join("journal"), 0).unwrap();
    let replay = replay_batches(Replay::default(), &batches);
    crate::journal::validate_replay(&replay).unwrap();
    assert_item(&replay, &state, item, 17);
    let replay = replay_batches(replay, &batches);
    crate::journal::validate_replay(&replay).unwrap();
    assert_item(&replay, &state, item, 17);

    state.entities.row_mut(slot).age = 5_999;
    let removal = step(&mut state);
    assert!(
        state.entities.slot_of_any(item).is_none(),
        "native item expiry removes the row"
    );
    assert!(removal.iter().any(|entry| matches!(entry,
        JournalEntry::RemoveEntity { id, .. } if *id == item.0
    )));
    writer.append(state.tick, state.tick, &removal).unwrap();
    let late_tick = state.tick + 1;
    let mut late = old_motion.unwrap();
    if let JournalEntry::ItemMotion { tick, .. } = &mut late {
        *tick = late_tick;
    }
    writer.append(late_tick, late_tick, &[late]).unwrap();
    writer.flush().unwrap();
    drop(writer);
    let batches =
        crate::journal::read_complete_batches_after_test(&root.path().join("journal"), 0).unwrap();
    // An already applied prefix must not hide a fresh removal in the suffix.
    let extended = replay_batches(replay, &batches);
    crate::journal::validate_replay(&extended).unwrap();
    assert_eq!(extended.tick, late_tick);
    assert!(!extended.entities.contains_key(&item.0));
    let replay = replay_batches(Replay::default(), &batches);
    crate::journal::validate_replay(&replay).unwrap();
    assert!(!replay.entities.contains_key(&item.0));
    let replay = replay_batches(replay, &batches);
    crate::journal::validate_replay(&replay).unwrap();
    assert!(!replay.entities.contains_key(&item.0));
    assert_eq!(
        replay
            .entities
            .values()
            .filter_map(|row| row.item.as_ref())
            .map(|stack| stack.count)
            .sum::<i32>(),
        0
    );
}

#[test]
fn partial_pickup_and_motion_replay_preserve_inventory_plus_exact_ground_remainder() {
    let root = tempfile::tempdir().unwrap();
    let (mut state, player, centre) = crate::hostile_tests::setup(0.0);
    state.gamerules.insert("spawn_mobs".into(), "false".into());
    let stone = stone(&state);
    let inventory = &mut state.players.get_mut(&player).unwrap().inventory;
    for slot in &mut inventory.slots {
        *slot = ItemStack::new(stone, 64);
    }
    inventory.slots[0].count = 60;
    let before = inventory.slots.iter().map(|stack| stack.count).sum::<i32>();
    let item = crate::tick::spawn_item_entity(&mut state, centre, ItemStack::new(stone, 10));
    let slot = state.entities.slot_of(item).unwrap();
    state.entities.body_mut(slot).pickup_delay = 100;
    state.entities.set_vel(slot, [2.0, 0.0, 0.0]);
    let mut writer = JournalWriter::open_test(root.path(), 1).unwrap();
    let birth = step(&mut state);
    writer.append(1, state.tick, &birth).unwrap();
    let before_position = state.entities.pos(slot);
    state.entities.body_mut(slot).pickup_delay = 0;
    let entries = step(&mut state);
    assert!(entries.iter().any(|entry| matches!(entry,
        JournalEntry::ItemMotion { id, .. } if *id == item.0
    )));
    assert!(
        entries.iter().any(|entry| matches!(entry,
            JournalEntry::Entity { id, item: Some(stack), .. } if *id == item.0 && stack.count == 6
        )),
        "the same tick must carry the changed stack as well as its motion"
    );
    assert_ne!(state.entities.pos(slot), before_position);
    assert_eq!(state.entities.row(slot).item.as_ref().unwrap().count, 6);
    let inventory_count = state.players[&player]
        .inventory
        .slots
        .iter()
        .map(|stack| stack.count)
        .sum::<i32>();
    assert_eq!(inventory_count, before + 4);
    assert_eq!(inventory_count + 6, before + 10);
    writer.append(state.tick, state.tick, &entries).unwrap();
    let motion = step(&mut state);
    assert!(motion.iter().any(|entry| matches!(entry,
        JournalEntry::ItemMotion { id, .. } if *id == item.0
    )));
    writer.append(state.tick, state.tick, &motion).unwrap();
    writer.flush().unwrap();
    drop(writer);
    let batches =
        crate::journal::read_complete_batches_after_test(&root.path().join("journal"), 0).unwrap();
    let uuid = state
        .entities
        .row(state.entities.slot_of(player).unwrap())
        .uuid
        .to_string();
    let mut replay = replay_batches(Replay::default(), &batches);
    for _ in 0..2 {
        assert_item(&replay, &state, item, 6);
        let inventory_count = replay.players[&uuid]
            .inventory
            .iter()
            .map(|stack| stack.count)
            .sum::<i32>();
        assert_eq!(inventory_count, before + 4);
        assert_eq!(
            inventory_count + replay.entities[&item.0].item.as_ref().unwrap().count,
            before + 10
        );
        replay = replay_batches(replay, &batches);
    }
}

fn write_item_checkpoint(config: &crate::CoreConfig, state: &TickState) {
    let checkpoint_tick = state.tick;
    let (players, chunks, _) = crate::core::checkpoint_data_for(state, checkpoint_tick);
    let players = crate::native_checkpoint::encode_players(
        players.iter(),
        &state.registry.items,
        checkpoint_tick,
    )
    .unwrap();
    let native = crate::native_checkpoint::encode_entities(
        crate::dimensions::Dimension::Overworld,
        &chunks,
        &state.registry.items,
        checkpoint_tick,
    )
    .unwrap();
    crate::native_checkpoint::tests::write_manifest(
        config,
        &crate::journal::CheckpointManifest {
            tick: checkpoint_tick,
            climate: Some(crate::weather::ClimateImage::capture(state)),
            // Resting items can skip a pose image. Recovery advances their
            // clocks from the chunk's real active interval in the checkpoint.
            debt: state.world.debt_checkpoint(checkpoint_tick),
            ..Default::default()
        },
    )
    .unwrap();
    let store = crate::native_checkpoint::tests::fixture_store(config).unwrap();
    let base = store.read_checkpoint().unwrap();
    store
        .commit_checkpoint(
            mc_world::native::NativeCheckpoint {
                tick: checkpoint_tick,
                previous_tick: base.tick,
                chunks: &[],
                entities: &native,
                players: &players,
                globals: &base.globals,
            },
            &state.registry.blocks,
            &state.registry.items,
        )
        .unwrap();
}

#[test]
fn post_checkpoint_compact_water_motion_reuses_the_native_stack_baseline_exactly() {
    let root = tempfile::tempdir().unwrap();
    let (mut state, item) = water_item(23, 18.0);
    let mut writer = JournalWriter::open_test(root.path(), 1).unwrap();
    let birth = step(&mut state);
    writer.append(1, state.tick, &birth).unwrap();
    let checkpoint_tick = state.tick;
    let config = crate::CoreConfig::new(root.path().join("checkpoint"), 42);
    write_item_checkpoint(&config, &state);
    let mut checkpoint = crate::native_checkpoint::recover_offline(&config).unwrap();
    let baseline = checkpoint
        .dimensions
        .remove(&crate::dimensions::Dimension::Overworld)
        .unwrap();
    assert_item(&baseline, &state, item, 23);
    let initial = baseline.entities[&item.0].pos;
    for _ in 0..4 {
        let entries = step(&mut state);
        assert!(entries.iter().any(|entry| matches!(entry,
            JournalEntry::ItemMotion { id, .. } if *id == item.0
        )));
        assert!(
            !entries.iter().any(|entry| matches!(entry,
                JournalEntry::Entity { id, .. } if *id == item.0
            )),
            "the WAL tail must depend on the checkpoint's stack, not rewrite it"
        );
        writer.append(state.tick, state.tick, &entries).unwrap();
    }
    writer.flush().unwrap();
    drop(writer);
    let batches = crate::journal::read_complete_batches_after_test(
        &root.path().join("journal"),
        checkpoint_tick,
    )
    .unwrap();
    assert_eq!(batches.len(), 4);
    let replay = replay_batches(baseline, &batches);
    crate::journal::validate_replay(&replay).unwrap();
    assert_ne!(replay.entities[&item.0].pos, initial);
    assert_item(&replay, &state, item, 23);
    let replay = replay_batches(replay, &batches);
    assert_item(&replay, &state, item, 23);
}

#[path = "journal_pickup_tests.rs"]
mod pickup_tests;
