use super::*;
use crate::dimensions::Dimension;
use crate::journal::{self, JournalEntry, JournalWriter, Replay};
use crate::projectiles::{flight_tests::setup, launch};
use mc_data::{Identifier, ItemStack};

fn pearl(state: &TickState, owner: Uuid) -> ProjectileState {
    let item = state
        .registry
        .items
        .id_of(&Identifier::parse("minecraft:ender_pearl").unwrap())
        .unwrap();
    ProjectileState::new(
        ProjectileKind::EnderPearl,
        Some(owner),
        ItemStack::new(item, 1),
    )
}

// The owner is online in the Overworld. In the End only the pearl's own
// ticket keeps the flight active, including across the negative X seam.
fn end_world(root: &TickState) -> TickState {
    let registry = &root.registry;
    let generator = mc_worldgen::EndGenerator::new(42, Arc::clone(&registry.blocks));
    let world = crate::world::ChunkWorld::in_dimension(
        42,
        Dimension::End,
        Arc::new(generator),
        registry,
        mc_world::BlockStateId(registry.states.air),
        [8, 80, 8],
    );
    let mut end = TickState::new(Arc::clone(registry), world, 0, 512);
    end.dimension = Dimension::End;
    end.tick = root.tick;
    end.entities
        .set_next_wire_id(root.entities.wire_id_high_water());
    end
}

fn end_flight_tail(root: &mut TickState, end: TickState, id: EntityId, ticks: u64) -> Replay {
    root.other_dimensions.insert(Dimension::End, Box::new(end));
    crate::chunk_tickets::publish_online(root);
    let end = root.other_dimensions.get_mut(&Dimension::End).unwrap();
    crate::chunk_tickets::refresh(end);
    end.world.ensure_blocking(&end.desired_chunks());
    end.refresh_active_chunks(end.tick);
    let start = end.tick;
    let slot = end.entities.slot_of(id).unwrap();
    let entity = crate::core::entity_data_record(end, slot).unwrap();
    let fields = mc_data::entity_nbt::entity_to_fields(&end.registry.items, &entity).unwrap();
    let mut base = Replay {
        tick: start,
        ..Default::default()
    };
    crate::native_checkpoint::hydrate_entity(
        &end.registry,
        &mut base,
        &mc_nbt::Tag::Compound(fields),
        start,
    )
    .unwrap();
    base.sim_debt.extend(
        end.world
            .debt_checkpoint(start)
            .into_iter()
            .map(|image| (image.chunk, image)),
    );
    crate::journal_touched::clear_field_baselines(end);

    let dir = tempfile::tempdir().unwrap();
    let mut writer = JournalWriter::open_test(dir.path(), 8).unwrap();
    let mut last_y = entity.pos[1];
    let mut removed = None;
    for _ in 0..ticks {
        let (output, _, _) = crate::tick::run_tick(root, &[]);
        let entries = crate::core::journal_entries_for_tick(root, &output).unwrap();
        writer.append(output.tick, output.tick, &entries).unwrap();
        let end = &root.other_dimensions[&Dimension::End];
        if let Some(slot) = end.entities.slot_of_any(id) {
            let y = end.entities.pos(slot)[1];
            assert!(
                y < last_y,
                "pearl stalled at tick {}: {last_y} -> {y}",
                output.tick
            );
            last_y = y;
        } else if removed.is_none() {
            assert!(last_y < -64.0, "removed before the End void: {last_y}");
            removed = Some(output.tick);
        }
    }
    writer.flush().unwrap();
    drop(writer);
    let wal =
        journal::read_complete_batches_after_test(&dir.path().join("journal"), start).unwrap();
    let batches = crate::dimensions::journal_for_dimension(&wal, Dimension::End);
    let mut tombstones = Vec::new();
    for (_, tick, entries) in &batches {
        for entry in entries {
            match entry {
                JournalEntry::RemoveEntity { id: key, .. } if *key == id.0 => {
                    tombstones.push(*tick)
                }
                JournalEntry::Entity { id: key, .. }
                | JournalEntry::ProjectileFlight { id: key, .. }
                    if *key == id.0 =>
                {
                    assert!(
                        removed.is_none_or(|gone| *tick < gone),
                        "flight WAL after removal at {tick}"
                    );
                }
                _ => {}
            }
        }
    }
    assert_eq!(tombstones.as_slice(), removed.as_slice());
    let replay = journal::replay_batches(base, &batches);
    journal::validate_replay(&replay).unwrap();
    assert_eq!(replay.tick, root.tick);
    replay
}

#[test]
fn end_void_pearl_continues_through_checkpoint_wal_and_leaves_one_tombstone() {
    let (mut root, owner, _) = setup();
    root.tick = 9511;
    let mut end = end_world(&root);
    let mut record = pearl(
        &end,
        root.entities
            .row(root.entities.slot_of(owner).unwrap())
            .uuid,
    );
    record.age = 79;
    let from = [-173.28000354489293, 1.4727815826232844, 0.8383724181782147];
    let velocity = [
        -13.557158188405527,
        -33.114000688738415,
        0.23788346201285693,
    ];
    let id = launch(&mut end, record, from, velocity.map(|v| v / 20.0)).unwrap();
    end.entities.row_mut(end.entities.slot_of(id).unwrap()).age = 78;
    let replay = end_flight_tail(&mut root, end, id, 2);
    let saved = &replay.entities[&id.0];
    assert!(
        saved.pos[1] < -0.18291845181363642,
        "flight must continue below Y=0"
    );
    let mut restarted = end_world(&root);
    restarted.world.restore_sim_debt(&replay, None).unwrap();
    crate::core::restore_entity(&mut restarted, id.0, saved).unwrap();
    let replay = end_flight_tail(&mut root, restarted, id, 55);
    assert!(
        !replay.entities.contains_key(&id.0),
        "void pearl resurrected on replay"
    );
    assert!(
        root.other_dimensions[&Dimension::End]
            .entities
            .slot_of_any(id)
            .is_none()
    );
}

#[test]
fn edge_blocks_land_pearls_before_exit_with_and_without_pending_writes() {
    let (mut state, owner, _) = setup();
    let player = state.entities.slot_of(owner).unwrap();
    let uuid = state.entities.row(player).uuid;
    let bounds = state.world.geometry();
    for (y, direction) in [(bounds.min_y(), -1.0), (bounds.max_y() - 1, 1.0)] {
        for pending in [true, false] {
            let x = if pending { 4 } else { 6 };
            state.world.set_block(x, y, 4, state.registry.states.stone);
            if !pending {
                state.world.fold_overlay();
            }
            assert_eq!(state.world.overlay_is_empty(), !pending);
            let face = f64::from(y) + if direction < 0.0 { 1.0 } else { 0.0 };
            let from = [f64::from(x) + 0.5, face - direction * 0.5, 4.5];
            let record = pearl(&state, uuid);
            let id = launch(&mut state, record, from, [0.0, direction * 2.0, 0.0]).unwrap();
            let mut intents = Vec::new();
            run(&mut state, &mut intents, std::iter::once(id));
            assert_eq!(state.entities.pos(player), from, "pending={pending}");
            assert!(state.entities.slot_of_any(id).is_none());
            assert!(
                matches!(intents.as_slice(), [Intent { kind: IntentKind::DamageEntity { target, kind: DamageKind::EnderPearl, .. }, .. }] if *target == owner)
            );
        }
    }
}

#[test]
fn old_pearl_flies_above_ceiling_and_returns_without_teleporting_its_owner() {
    let (mut state, owner, centre) = setup();
    let player = state.entities.slot_of(owner).unwrap();
    let top = f64::from(state.world.geometry().max_y());
    for pending in [false, true] {
        if pending {
            state
                .world
                .set_block(9, 180, 9, state.registry.states.stone);
        }
        let mut record = pearl(&state, state.entities.row(player).uuid);
        record.age = 11_066;
        let from = [4.5, top - 0.1, 4.5];
        let id = launch(&mut state, record, from, [0.0, 0.3, 0.0]).unwrap();
        let mut intents = Vec::new();
        let mut high = from[1];
        for _ in 0..24 {
            run(&mut state, &mut intents, std::iter::once(id));
            high = high.max(state.entities.pos(state.entities.slot_of(id).unwrap())[1]);
        }
        assert!(high > top + 1.0, "apex={high}, pending={pending}");
        assert!(state.entities.pos(state.entities.slot_of(id).unwrap())[1] < from[1]);
        assert_eq!(state.entities.pos(player), centre);
        assert!(intents.is_empty());
    }
}

#[test]
fn cold_column_stops_even_an_entirely_out_of_height_flight_until_resident() {
    let (mut state, owner, centre) = setup();
    let player = state.entities.slot_of(owner).unwrap();
    let edge = state
        .world
        .resident_positions()
        .into_iter()
        .max_by_key(|pos| pos.x)
        .unwrap();
    let next = crate::boundary::ChunkPos {
        x: edge.x + 1,
        z: edge.z,
    };
    let from = [
        f64::from(next.x * 16) - 0.5,
        -70.0,
        f64::from(edge.z * 16) + 0.5,
    ];
    assert!(state.world.is_active(edge.x, edge.z));
    assert!(!state.world.has_chunk(next.x, next.z));
    let record = pearl(&state, state.entities.row(player).uuid);
    let id = launch(&mut state, record, from, [1.0, -1.0, 0.0]).unwrap();
    let slot = state.entities.slot_of(id).unwrap();
    let mut intents = Vec::new();
    for pending in [false, true] {
        if pending {
            state
                .world
                .set_block(9, 180, 9, state.registry.states.stone);
        }
        run(&mut state, &mut intents, std::iter::once(id));
        assert_eq!(state.entities.pos(slot), from);
        assert_eq!(state.entities.vel(slot), [20.0, -20.0, 0.0]);
    }
    state
        .world
        .ensure_blocking(&[(next, 0)].into_iter().collect());
    run(&mut state, &mut intents, std::iter::once(id));
    let [x, y, z] = state.entities.pos(slot);
    assert!((x - from[0] - 0.9900000095367432).abs() < 1e-8);
    assert!((y + 71.01970000982285).abs() < 1e-8);
    assert_eq!(z, from[2]);
    assert_eq!(state.entities.pos(player), centre);
    assert!(intents.is_empty());
}
