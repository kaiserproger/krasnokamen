use super::*;
use crate::boundary::{EntityEvent, PlayerInput};
use crate::core::quirk_parity_restart::OracleWorld;
use crate::dimensions::Dimension;
use crate::journal::{JournalEntry, JournalWriter};
use mc_domain::ConnectionId;

fn add_rows(state: &mut TickState, count: i32, height: f64) {
    for i in 0..count {
        let pos = [
            f64::from(i % 13) + 1.5,
            height + 2.0 * f64::from(i / 169),
            f64::from(i / 13 % 13) + 1.5,
        ];
        let id = state.spawn_mob(state.registry.cow_type_id, pos, 10.0);
        let slot = state.entities.slot_of(id).unwrap();
        let controls = &mut state.entities.row_mut(slot).controls;
        controls.no_gravity = true;
        controls.no_ai = true;
    }
}

#[test]
fn a_live_load_limits_two_workers_only_while_outstanding() {
    use std::time::Duration;
    let reg = Arc::new(CoreRegistry::load(None).unwrap());
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(2)
        .build()
        .unwrap();
    pool.install(|| {
        let mut state = TickState::new(
            Arc::clone(&reg),
            crate::horde_bench::flat_world(&reg),
            0,
            512,
        );
        state
            .tickets
            .insert("home".into(), (ChunkPos { x: 0, z: 0 }, 0));
        state.world.ensure_blocking(&state.desired_chunks());
        add_rows(&mut state, 1025, 80.);
        let far = ChunkPos { x: 65, z: 0 };
        state.tickets.insert("away".into(), (far, 0));
        run_tick(&mut state, &[]);
        assert!(state.world.chunk_load_active());
        assert_eq!(state.entity_phase_scratch.ranges.len(), 1);
        state.world.wait_for_ready_for_test(far);
        assert!(state.world.chunk_load_active());
        state.world.ensure_blocking(&state.desired_chunks());
        assert!(!state.world.chunk_load_active());
        let previous = state.world.admission_elapsed();
        for _ in 0..3 {
            let before = state.world.admission_elapsed();
            run_tick(&mut state, &[]);
            assert_eq!(
                state.world.admission_elapsed() - before,
                state.world.last_ensure_elapsed()
            );
            assert!(!state.world.chunk_load_active());
            if state.world.last_ensure_elapsed() < Duration::from_micros(250) {
                assert_eq!(state.entity_phase_scratch.ranges.len(), 2);
            }
        }
        assert!(state.world.admission_elapsed() > previous);
        // Exercise the policy boundary independently of machine speed.
        assert_eq!(
            writeback::width(1025, 2, false, Duration::from_micros(250)),
            1
        );
        assert_eq!(
            writeback::width(1025, 2, false, Duration::from_micros(249)),
            2
        );
    });
}

#[test]
fn chase_keeps_the_exact_appearance_sequence_at_writeback_boundaries() {
    let reg = Arc::new(CoreRegistry::load(None).unwrap());
    for count in [511, 512, 513, 1023, 1024, 1025, 4095, 4096, 4097] {
        let mut state = TickState::new(
            Arc::clone(&reg),
            crate::horde_bench::flat_world(&reg),
            1,
            512,
        );
        state.day_time = 18000;
        let connection = ConnectionId(17);
        input::session::join(
            &mut state,
            (
                &connection,
                &uuid::Uuid::from_u128(17),
                &"target".to_owned(),
                &0,
            ),
            &mut ChangeSet::default(),
        );
        let player = state.connections.entity_of(connection).unwrap();
        let slot = state.entities.slot_of(player).unwrap();
        state.entities.set_pos(slot, [12.5, 64., 8.5]);
        state.world.ensure_blocking(&state.desired_chunks());
        state.refresh_active_chunks(state.tick);
        add_rows(&mut state, count - 2, 80.);
        let id = state.spawn_mob(
            reg.entity_type_id("minecraft:zombie").unwrap(),
            [5.5, 64., 8.5],
            20.,
        );
        state.appearance_changed.clear();
        let _ = run_entity_phase(&mut state, true);
        assert_eq!(state.hostile.targets[&id].id, player);
        let expected = if count >= 4096 {
            vec![id, id]
        } else {
            vec![id]
        };
        assert_eq!(state.appearance_changed, expected, "n={count}");
        state.appearance_changed.clear();
        state.players.get_mut(&player).unwrap().game_mode = crate::commands::GameMode::Creative;
        let _ = run_entity_phase(&mut state, true);
        assert_eq!(state.appearance_changed, [id], "lower arms, n={count}");
    }
}

#[test]
fn mixed_moves_publish_step_sounds_in_slot_order_across_a_wake_and_a_crossing() {
    let registry = Arc::new(CoreRegistry::load(None).unwrap());
    let world = crate::horde_bench::flat_world(&registry);
    let mut state = TickState::new(registry, world, 1, 512);
    state.gamerules.insert("spawn_mobs".into(), "false".into());
    let connection = ConnectionId(13);
    run_tick(
        &mut state,
        &[PlayerInput::Join {
            connection,
            uuid: uuid::Uuid::from_u128(13),
            name: "listener".into(),
            permission_level: 0,
        }],
    );
    let listener = state.connections.entity_of(connection).unwrap();
    let slot = state.entities.slot_of(listener).unwrap();
    state.entities.set_pos(slot, [12.5, 64., 13.5]);
    let cow = state.registry.cow_type_id;
    let add = |state: &mut TickState, x, z| {
        let id = state.spawn_mob(cow, [x, 64., z], 10.);
        let slot = state.entities.slot_of(id).unwrap();
        state.entities.row_mut(slot).speed = 0.;
        state.entities.set_ground(slot, true);
        slot
    };
    let before = add(&mut state, 4.5, 4.5);
    let sleeper = add(&mut state, 6.75, 4.5);
    state.entities.body_mut(sleeper).attack_cooldown = 9;
    let crossing = add(&mut state, 15.5, 6.5);
    let silent = add(&mut state, 4.5, 8.5);
    mc_nbt::write_named(
        &mut state.entities.row_mut(silent).opaque_entity_fields,
        "",
        &mc_nbt::Tag::Compound(vec![("Silent".into(), mc_nbt::Tag::Byte(1))]),
    )
    .unwrap();
    state.entities.set_horizontal_impulse(silent, [40., 0.]);
    add_rows(&mut state, 1025, 80.);
    let after = add(&mut state, 4.5, 10.5);
    let actors = [before, crossing, after];
    for slot in actors {
        state.entities.set_horizontal_impulse(slot, [40., 0.]);
    }
    let id = state.entities.body(sleeper).id;
    state.tick = (1..=160)
        .find(|&t| !livestock::awake(id, t, state.entities.rot(sleeper)))
        .unwrap();
    state.world.ensure_blocking(&state.desired_chunks());
    state.refresh_active_chunks(state.tick);
    state.entity_phase_revision = state.world.revision_now();
    state.entities.prepare_motion_hints(&state.registry);
    let view = PrepView::of(&state);
    let mut fluid = crate::world::SectionMatchCache::default();
    fluid.reset(view.world);
    assert!(early_entity_rest(
        &view,
        sleeper,
        1,
        state.entity_phase_revision,
        true,
        false,
        &mut fluid
    ));
    let (out, _, _) = run_tick(&mut state, &[]);
    let heard: Vec<_> = out
        .changes
        .entity_events
        .iter()
        .filter_map(|event| match event {
            EntityEvent::Sound {
                entity,
                sound: "minecraft:entity.cow.step",
                position,
                ..
            } => Some((*entity, *position)),
            _ => None,
        })
        .collect();
    let expected = actors.map(|slot| {
        let id = state.entities.body(slot).id;
        (id, out.snapshot.entities.get(id).unwrap().position)
    });
    assert_eq!(state.entities.pos(silent)[0], 6.5);
    assert_eq!(heard, expected);
    assert_eq!(expected.map(|(_, p)| p[0]), [6.5, 17.5, 6.5]);
    assert!((out.snapshot.entities.get(id).unwrap().position[0] - 6.775).abs() < 1e-6);
    assert_eq!(state.entities.body(sleeper).attack_cooldown, 8);
}

#[test]
fn melee_precedes_landing_damage_in_the_attackers_existing_sequence() {
    let reg = Arc::new(CoreRegistry::load(None).unwrap());
    let mut state = TickState::new(
        Arc::clone(&reg),
        crate::horde_bench::flat_world(&reg),
        1,
        512,
    );
    let connection = ConnectionId(17);
    input::session::join(
        &mut state,
        (
            &connection,
            &uuid::Uuid::from_u128(17),
            &"target".to_owned(),
            &0,
        ),
        &mut ChangeSet::default(),
    );
    let target = state.connections.entity_of(connection).unwrap();
    state
        .entities
        .set_pos(state.entities.slot_of(target).unwrap(), [7.5, 64., 8.5]);
    state.world.ensure_blocking(&state.desired_chunks());
    state.refresh_active_chunks(state.tick);
    state.day_time = 18000;
    add_rows(&mut state, 1025, 80.);
    let id = state.spawn_mob(
        reg.entity_type_id("minecraft:zombie").unwrap(),
        [8.5, 64.01, 8.5],
        20.,
    );
    let slot = state.entities.slot_of(id).unwrap();
    state.entities.row_mut(slot).controls.fall_distance = 10.;
    state.entities.set_vel(slot, [0., -1., 0.]);
    state.seq_counter.insert(id, 7);
    let intents = run_entity_phase(&mut state, true);
    let damage: Vec<_> = intents
        .iter()
        .filter_map(|intent| match intent.kind {
            IntentKind::DamageEntity { target, kind, .. } if intent.actor == id => {
                Some((intent.seq, target, kind))
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        damage,
        [
            (7, target, mc_survival::DamageKind::Melee),
            (8, id, mc_survival::DamageKind::Fall)
        ]
    );
    assert_eq!(state.seq_counter[&id], 9);
    assert!(state.entities.ground(slot));
    assert_eq!(state.entities.row(slot).controls.fall_distance, 0.);
    assert!(state.entities.body(slot).attack_cooldown > 0);
}

#[test]
fn a_passenger_resets_fall_without_a_step_while_its_mount_travels() {
    let reg = Arc::new(CoreRegistry::load(None).unwrap());
    let mut state = TickState::new(
        Arc::clone(&reg),
        crate::horde_bench::flat_world(&reg),
        1,
        512,
    );
    let connection = ConnectionId(17);
    input::session::join(
        &mut state,
        (
            &connection,
            &uuid::Uuid::from_u128(17),
            &"watcher".to_owned(),
            &0,
        ),
        &mut ChangeSet::default(),
    );
    let viewer = state.connections.entity_of(connection).unwrap();
    state
        .entities
        .set_pos(state.entities.slot_of(viewer).unwrap(), [11., 64., 12.]);
    state.world.ensure_blocking(&state.desired_chunks());
    state.refresh_active_chunks(state.tick);
    let [horse, passenger] = ["horse", "cow"].map(|name| {
        let id = state.spawn_mob(
            reg.entity_type_id(&format!("minecraft:{name}")).unwrap(),
            [3., 64., 4.],
            10.,
        );
        let slot = state.entities.slot_of(id).unwrap();
        state.entities.row_mut(slot).speed = 0.;
        state.entities.set_ground(slot, true);
        state.entities.set_horizontal_impulse(slot, [40., 0.]);
        slot
    });
    let horse_id = state.entities.body(horse).id;
    let rider = state.entities.row(passenger).uuid;
    state.entities.set_riders(horse, vec![rider]);
    state.entities.row_mut(passenger).entity_life.mount.vehicle = Some(horse_id);
    state.entities.row_mut(passenger).controls.fall_distance = 6.;
    add_rows(&mut state, 1025, 80.);
    let _ = run_entity_phase(&mut state, false);
    assert_eq!(state.entities.pos(horse)[0], 3.);
    assert_eq!(state.entities.row(passenger).controls.fall_distance, 6.);
    assert_eq!(state.entities.ambient_sound_time(passenger), 0);
    let _ = run_entity_phase(&mut state, true);
    assert_eq!(state.entities.pos(horse)[0], 5.);
    assert_eq!(state.entities.pos(passenger)[0], 5.);
    assert_eq!(state.entities.row(passenger).controls.fall_distance, 0.);
    let heard: Vec<_> = state
        .hostile
        .events
        .iter()
        .filter_map(|event| match event {
            EntityEvent::Sound { entity, .. } => Some(*entity),
            _ => None,
        })
        .collect();
    assert_eq!(heard, [horse_id]);
}

// A live snapshot sees both moves. Only the crossing changes the durable
// chunk anchor, while the next checkpoint owes both positions.
#[test]
fn published_moves_and_crossing_survive_their_respective_fences() {
    let dir = tempfile::tempdir().unwrap();
    let mut config = crate::CoreConfig::new(dir.path().to_owned(), 42);
    config.view_distance = 0;
    config.simulation_distance = 0;
    let (mut disk, mut state) = OracleWorld::create(config.clone()).unwrap();
    let load = |state: &mut TickState| {
        state.gamerules.insert("spawn_mobs".into(), "false".into());
        for x in 0..2 {
            state
                .tickets
                .insert(format!("floor-{x}"), (ChunkPos { x, z: 0 }, 0));
        }
        state.world.ensure_blocking(&state.desired_chunks());
        state.refresh_active_chunks(state.tick);
    };
    load(&mut state);
    for x in 0..32 {
        for z in 6..=10 {
            state
                .world
                .set_block(x, 299, z, state.registry.states.stone);
        }
    }
    state.world.fold_overlay();
    run_tick(&mut state, &[]);
    let actors = [4.5, 14.5].map(|x| {
        let id = state.spawn_mob(state.registry.cow_type_id, [x, 300.0, 8.5], 10.0);
        let slot = state.entities.slot_of(id).unwrap();
        state.entities.set_ground(slot, true);
        state.entities.row(slot).uuid
    });
    let cod = state.spawn_mob(
        state.registry.entity_type_id("minecraft:cod").unwrap(),
        [10., 300., 6.5],
        20.,
    );
    let cod = state.entities.slot_of(cod).unwrap();
    state.entities.body_mut(cod).air_supply = 50;
    let fish = state.entities.row(cod).uuid;
    let mut state = disk.restart(state, |_| {}).unwrap();
    load(&mut state);
    let fence = state.tick;
    let cod = state.entities.slot_of_uuid(fish).unwrap();
    assert_eq!(state.entities.body(cod).air_supply, 50);
    let [local, crossing] = actors.map(|uuid| state.entities.slot_of_uuid(uuid).unwrap());
    for slot in [local, crossing] {
        state.entities.set_ground(slot, true);
        // A far, non-thinking walker recovers its drive by subtracting
        // the carried impulse from the published horizontal velocity.
        state.entities.set_vel(slot, [48.0, 0.0, 0.0]);
        state.entities.set_brain_impulse(slot, [48.0, 0.0]);
    }
    // Keep the active writers on several pages, far below the moving pair.
    add_rows(&mut state, 1025, 278.);
    let (out, _, _) = run_tick(&mut state, &[]);
    let [inside, across] = [local, crossing].map(|slot| {
        let id = state.entities.body(slot).id;
        let live = state.entities.pos(slot);
        assert_eq!(out.snapshot.entities.get(id).unwrap().position, live);
        assert!(state.entities.checkpoint_changed_slots().any(|s| s == slot));
        live
    });
    assert!(inside[0] > 5.5 && inside[0] < 16.0, "{inside:?}");
    assert!(across[0] > 16.0, "{across:?}");
    let mut indexed = Vec::new();
    state
        .entities
        .for_each_slot_in_chunk(ChunkPos { x: 1, z: 0 }, |slot| indexed.push(slot));
    assert!(indexed.contains(&crossing) && !indexed.contains(&local));
    assert_eq!(state.entities.body(cod).air_supply, 49);
    assert!(
        state
            .entities
            .touched_ids()
            .contains(&state.entities.body(cod).id)
    );
    let (_, captured, _) = crate::core::changed_checkpoint_data_for(&state, out.tick);
    for (uuid, pos) in actors.into_iter().zip([inside, across]) {
        assert!(
            captured
                .values()
                .flat_map(|chunk| &chunk.entities)
                .any(|entity| entity.uuid == uuid && entity.pos == pos)
        );
    }
    let entries = crate::core::journal_entries_for_tick(&mut state, &out).unwrap();
    let full = |slot| {
        entries.iter().any(|entry| {
            matches!(entry,
        JournalEntry::Entity { id, .. } if *id == state.entities.body(slot).id.0)
        })
    };
    assert!(!full(local) && full(crossing));
    let mut writer = JournalWriter::open_recovered_test(dir.path(), 1, fence, fence).unwrap();
    writer.append(out.tick, out.tick, &entries).unwrap();
    writer.flush().unwrap();
    drop(writer);
    drop(state);
    let restored = crate::core::recover_dimension_state(&config, Dimension::Overworld).unwrap();
    assert_eq!(restored.tick, out.tick);
    let cod = restored.entities.slot_of_uuid(fish).unwrap();
    assert_eq!(restored.entities.body(cod).air_supply, 49);
    let [old, replayed] = actors.map(|uuid| {
        restored
            .entities
            .pos(restored.entities.slot_of_uuid(uuid).unwrap())
    });
    assert_eq!(old, [4.5, 300.0, 8.5]);
    assert_eq!(replayed, across);
}
