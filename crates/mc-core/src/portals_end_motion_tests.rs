use super::*;
use crate::boundary::PlayerChange;
use crate::tick::run_tick;

#[path = "portals_end_admission_tests.rs"]
mod admission;
#[path = "portals_end_order_tests.rs"]
mod order;
#[path = "portals_end_prediction_tests.rs"]
mod prediction;

fn movement(position: [f64; 3]) -> PlayerInput {
    PlayerInput::Move {
        connection: ConnectionId(1),
        position,
        yaw: 0.0,
        pitch: 30.0,
        on_ground: false,
    }
}

fn confirm(state: &TickState, id: EntityId) -> PlayerInput {
    PlayerInput::ConfirmTeleport {
        connection: ConnectionId(1),
        teleport_id: state.players[&id].awaiting_teleport.unwrap(),
    }
}

fn block(state: &mut TickState, [x, y, z]: [i32; 3], name: &str) {
    state.world.set_block(x, y, z, state_id(state, name, &[]));
}

fn entry(start: [f64; 3], warm: bool) -> (TickState, EntityId) {
    prepare_entry(worlds(), start, warm)
}

fn prepare_entry(
    (mut state, id): (TickState, EntityId),
    start: [f64; 3],
    warm: bool,
) -> (TickState, EntityId) {
    let ack = confirm(&state, id);
    run_tick(&mut state, &[ack]);
    let slot = state.entities.slot_of(id).unwrap();
    state.entities.set_pos(slot, start);
    state.entities.set_ground(slot, false);
    // The recording is well past join protection. Exercise real damage admission.
    state.tick = state.entities.row(slot).protected_until + 1;
    block(&mut state, [8, 70, 8], "minecraft:end_portal");
    block(&mut state, [8, 69, 8], "minecraft:lava");
    state.world.fold_overlay();
    if warm {
        let end = state.other_dimensions.get_mut(&Dimension::End).unwrap();
        load(end, [100.0, 50.0, 0.0], 1);
        end.tickets.insert(
            "test:arrival".into(),
            (mc_world::ChunkPos { x: 6, z: 0 }, 1),
        );
    }
    (state, id)
}

fn health_and_fire(state: &TickState, id: EntityId) -> (f32, u32, u8) {
    let slot = state.entities.slot_of(id).unwrap();
    (
        state.players[&id].vitals.health,
        state.entities.body(slot).burn_ticks,
        state.entities.row(slot).appearance.shared_flags & 1,
    )
}

fn arrived(state: &TickState, id: EntityId) -> &TickState {
    assert_eq!(identity_count(state, id), 1);
    let end = &state.other_dimensions[&Dimension::End];
    assert_eq!(
        dimensions_travel::locate(state, id).unwrap().0,
        Dimension::End
    );
    let slot = end.entities.slot_of(id).unwrap();
    assert_eq!(end.entities.pos(slot), [100.5, 49.0, 0.5]);
    assert!(named(
        end,
        BlockPos {
            x: 100,
            y: 48,
            z: 0
        },
        "obsidian"
    ));
    end
}

#[test]
fn active_entry_precedes_lower_lava_and_landing_in_one_or_many_moves() {
    for ys in [
        &[69.6][..],
        &[70.6, 69.3],
        &[70.8, 70.5, 69.1, 67.1],
        &[67.1],
    ] {
        let (mut state, id) = entry([8.5, 74.0, 8.5], true);
        block(&mut state, [8, 67, 8], "minecraft:stone");
        let inputs: Vec<_> = ys.iter().map(|&y| movement([8.5, y, 8.5])).collect();
        let (_, drains, _) = run_tick(&mut state, &inputs);
        let end = arrived(&state, id);
        assert_eq!(health_and_fire(end, id), (20.0, 0, 0), "moves {ys:?}");
        assert_eq!(end.players[&id].fall_distance, 0.0);
        let mut transfers = 0;
        for change in drains.iter().flat_map(|(_, changes)| changes) {
            match change {
                PlayerChange::Health { health, .. } => assert_eq!(*health, 20.0),
                PlayerChange::DimensionChanged {
                    dimension,
                    rotation,
                    ..
                } => {
                    assert_eq!(*dimension, Dimension::End);
                    assert_eq!(
                        *rotation,
                        crate::boundary::TravelRotation::EndPortal { pitch: 30.0 }
                    );
                    let slot = end.entities.slot_of(id).unwrap();
                    assert_eq!(&end.entities.rot(slot)[..2], &[90.0, 30.0]);
                    transfers += 1;
                }
                PlayerChange::Disconnect { reason } => panic!("{reason}"),
                _ => {}
            }
        }
        assert_eq!(transfers, 1);
    }
}

#[test]
fn cold_destination_keeps_contact_through_later_inputs_until_admission() {
    let (mut state, id) = entry([8.5, 71.0, 8.5], false);
    run_tick(&mut state, &[movement([8.5, 70.6, 8.5])]);
    assert_eq!(health_and_fire(&state, id), (20.0, 0, 0));
    let mut inputs = Vec::new();
    if state.players[&id].awaiting_teleport.is_some() {
        inputs.push(confirm(&state, id));
    }
    inputs.extend([movement([8.5, 69.7, 8.5]), movement([8.5, 67.0, 8.5])]);
    run_tick(&mut state, &inputs);
    assert_eq!(health_and_fire(&state, id), (20.0, 0, 0));
    let end = state.other_dimensions.get_mut(&Dimension::End).unwrap();
    let want = end.desired_chunks();
    assert!(want.contains_key(&mc_world::ChunkPos { x: 6, z: 0 }));
    end.world.ensure_blocking(&want);
    run_tick(&mut state, &[]);
    assert_eq!(health_and_fire(arrived(&state, id), id), (20.0, 0, 0));
}

#[test]
fn entry_preserves_existing_injury_and_burn_clock() {
    let (mut state, id) = entry([8.5, 71.0, 8.5], true);
    state.players.get_mut(&id).unwrap().vitals.health = 14.0;
    crate::contact_hazards::ignite(&mut state, id, 78);
    run_tick(&mut state, &[movement([8.5, 69.4, 8.5])]);
    assert_eq!(health_and_fire(arrived(&state, id), id), (14.0, 77, 1));
}

#[test]
fn entry_preserves_server_inventory_through_teleport_ack() {
    let (mut state, id) = entry([8.5, 71.0, 8.5], true);
    held(&mut state, id, "minecraft:diamond", 13);
    let inventory = state.players[&id].inventory.slots.clone();
    run_tick(&mut state, &[movement([8.5, 69.4, 8.5])]);
    let end = arrived(&state, id);
    assert_eq!(end.players[&id].inventory.slots, inventory);
    let ack = confirm(end, id);
    run_tick(&mut state, &[ack]);
    let end = &state.other_dimensions[&Dimension::End];
    assert_eq!(end.players[&id].inventory.slots, inventory);
}

#[test]
fn earlier_lava_in_same_move_or_prior_packet_still_hurts_once() {
    for ys in [&[69.4][..], &[72.5, 71.0, 69.4], &[72.5, 70.5]] {
        let (mut state, id) = entry([8.5, 74.0, 8.5], true);
        block(&mut state, [8, 73, 8], "minecraft:lava");
        let inputs: Vec<_> = ys.iter().map(|&y| movement([8.5, y, 8.5])).collect();
        run_tick(&mut state, &inputs);
        assert_eq!(health_and_fire(arrived(&state, id), id), (16.0, 300, 1));
    }
}

#[test]
fn lethal_lava_before_entry_prevents_transfer() {
    let (mut state, id) = entry([8.5, 74.0, 8.5], true);
    state.players.get_mut(&id).unwrap().vitals.health = 3.0;
    block(&mut state, [8, 73, 8], "minecraft:lava");
    run_tick(
        &mut state,
        &[movement([8.5, 72.5, 8.5]), movement([8.5, 70.5, 8.5])],
    );
    assert!(state.players.get(&id).is_some_and(|p| p.vitals.is_dead()));
    assert!(
        !state.other_dimensions[&Dimension::End]
            .players
            .contains_key(&id)
    );
}

#[test]
fn inactive_frame_missing_world_and_cooldown_do_not_shield_from_lava() {
    for scenario in 0..4 {
        let (mut state, id) = entry([8.5, 71.0, 8.5], true);
        match scenario {
            0 => {
                block(&mut state, [8, 70, 8], "minecraft:air");
                block(&mut state, [8, 70, 9], "minecraft:end_portal_frame");
            }
            1 => state.other_dimensions.clear(),
            2 => {
                state.other_dimensions.remove(&Dimension::End);
            }
            _ => {
                let slot = state.entities.slot_of(id).unwrap();
                state.entities.row_mut(slot).entity_life.portal.cooldown = 3;
            }
        }
        run_tick(&mut state, &[movement([8.5, 69.4, 8.5])]);
        assert_eq!(
            health_and_fire(&state, id),
            (16.0, 300, 1),
            "case {scenario}"
        );
    }
}

#[test]
fn crossing_requires_overlap_not_a_tangent_or_rejected_move() {
    let (mut state, id) = entry([8.5, 71.0, 8.5], true);
    run_tick(&mut state, &[movement([8.5, 70.75, 8.5])]);
    let slot = state.entities.slot_of(id).unwrap();
    assert_eq!(state.entities.pos(slot)[1], 70.75);
    block(&mut state, [8, 71, 8], "minecraft:stone");
    state.entities.set_pos(slot, [8.5, 72.5, 8.5]);
    run_tick(&mut state, &[movement([8.5, 69.0, 8.5])]);
    assert_eq!(state.entities.pos(slot)[1], 72.0);
    assert_eq!(health_and_fire(&state, id), (20.0, 0, 0));

    let (mut state, id) = entry([9.31, 71.0, 8.5], true);
    block(&mut state, [9, 69, 8], "minecraft:lava");
    run_tick(&mut state, &[movement([9.31, 69.8, 8.5])]);
    assert_eq!(health_and_fire(&state, id), (16.0, 300, 1));
}

#[test]
fn partial_body_and_upward_crossings_do_not_tunnel() {
    let (mut state, id) = entry([9.29, 71.0, 8.5], true);
    run_tick(&mut state, &[movement([9.29, 67.5, 8.5])]);
    assert_eq!(health_and_fire(arrived(&state, id), id), (20.0, 0, 0));

    let (mut state, id) = entry([8.5, 68.0, 8.5], true);
    block(&mut state, [8, 69, 8], "minecraft:air");
    block(&mut state, [8, 72, 8], "minecraft:lava");
    run_tick(&mut state, &[movement([8.5, 71.5, 8.5])]);
    assert_eq!(health_and_fire(arrived(&state, id), id), (20.0, 0, 0));
}

#[test]
fn already_inside_reacquires_contact_without_a_motion_history() {
    let (mut state, id) = entry([8.5, 70.5, 8.5], true);
    run_tick(&mut state, &[movement([8.5, 67.0, 8.5])]);
    assert_eq!(health_and_fire(arrived(&state, id), id), (20.0, 0, 0));
}

#[test]
fn sideways_crossing_clips_before_later_lava_without_corner_false_positives() {
    let (mut state, id) = entry([6.5, 70.5, 8.5], true);
    block(&mut state, [10, 70, 8], "minecraft:lava");
    run_tick(&mut state, &[movement([10.5, 70.5, 8.5])]);
    assert_eq!(health_and_fire(arrived(&state, id), id), (20.0, 0, 0));

    // Straight interpolation would cross the portal; the accepted X-then-Z
    // legs run north and east of it.
    let (mut state, id) = entry([6.0, 70.5, 6.0], true);
    let to = [11.0, 70.5, 11.0];
    run_tick(&mut state, &[movement(to)]);
    let slot = state.entities.slot_of(id).unwrap();
    assert_eq!(state.entities.pos(slot), to);
}

#[test]
fn real_axis_order_includes_a_portal_the_diagonal_would_miss() {
    let (mut state, id) = entry([6.0, 70.5, 8.5], true);
    run_tick(&mut state, &[movement([11.0, 70.5, 13.5])]);
    assert_eq!(health_and_fire(arrived(&state, id), id), (20.0, 0, 0));
}

#[test]
fn accepted_step_rises_before_crossing_and_a_body_can_block_entry() {
    let (mut state, id) = entry([6.5, 70.25, 8.5], true);
    block(&mut state, [7, 70, 8], "minecraft:stone_slab");
    let mut step = movement([9.5, 70.25, 8.5]);
    if let PlayerInput::Move { on_ground, .. } = &mut step {
        *on_ground = true;
    }
    run_tick(&mut state, &[step]);
    let slot = state.entities.slot_of(id).unwrap();
    assert_eq!(state.entities.pos(slot), [9.5, 70.25, 8.5]);

    let (mut state, id) = entry([6.0, 70.5, 8.5], true);
    let cow = crate::mounts::tests::spawn(&mut state, "cow", [7.5, 70.5, 8.5]);
    let cow_slot = state.entities.slot_of(cow).unwrap();
    state.entities.row_mut(cow_slot).controls.no_ai = true;
    run_tick(&mut state, &[movement([10.5, 70.5, 8.5])]);
    let slot = state.entities.slot_of(id).unwrap();
    let x = state.entities.pos(slot)[0];
    assert!(x > 6.0 && x < 7.5, "body must clip before portal, got {x}");
}

#[test]
fn locked_session_and_spectator_never_arm_the_gate() {
    for spectator in [true, false] {
        let (mut state, id) = entry([8.5, 71.0, 8.5], true);
        if spectator {
            state.players.get_mut(&id).unwrap().game_mode = crate::commands::GameMode::Spectator;
        } else {
            state.require_plugin_login = true;
            state.locked_sessions.insert(ConnectionId(1));
        }
        run_tick(&mut state, &[movement([8.5, 69.5, 8.5])]);
        let slot = state.entities.slot_of(id).unwrap();
        assert_eq!(
            state.entities.pos(slot)[1],
            if spectator { 69.5 } else { 71.0 }
        );
        assert_eq!(state.entities.row(slot).entity_life.portal.elapsed, 0);
        assert_eq!(health_and_fire(&state, id), (20.0, 0, 0));
    }
}

#[test]
fn prior_landing_on_vertical_leg_or_prior_packet_still_hurts() {
    for separate in [false, true] {
        let (mut state, id) = entry([6.5, 74.0, 8.5], true);
        block(&mut state, [6, 69, 8], "minecraft:stone");
        let mut inputs = Vec::new();
        if separate {
            inputs.push(PlayerInput::Move {
                connection: ConnectionId(1),
                position: [6.5, 70.0, 8.5],
                yaw: 0.0,
                pitch: 0.0,
                on_ground: true,
            });
        }
        inputs.push(movement([10.5, if separate { 70.0 } else { 69.5 }, 8.5]));
        run_tick(&mut state, &inputs);
        assert_eq!(health_and_fire(arrived(&state, id), id), (19.0, 0, 0));
    }
}

#[test]
fn upward_exit_uses_the_same_contact_and_existing_return_target() {
    let (mut state, id) = worlds();
    state
        .tickets
        .insert("test:spawn".into(), (mc_world::ChunkPos { x: 0, z: 0 }, 1));
    dimensions_travel::change_dimension(
        &mut state,
        id,
        Dimension::End,
        [8.5, 68.0, 8.5],
        crate::boundary::TravelRotation::Absolute([0.0, 0.0]),
        &mut BTreeMap::new(),
    )
    .unwrap();
    let end = state.other_dimensions.get_mut(&Dimension::End).unwrap();
    load(end, [8.5, 70.0, 8.5], 1);
    block(end, [8, 70, 8], "minecraft:end_portal");
    block(end, [8, 72, 8], "minecraft:lava");
    let player = end.players.get_mut(&id).unwrap();
    player.respawn_point = Some([12, 70, 12]);
    player.respawn_dimension = Dimension::Overworld;
    player.respawn_forced = true;
    let ack = confirm(end, id);
    let (_, drains, _) = run_tick(&mut state, &[ack, movement([8.5, 71.5, 8.5])]);
    assert!(
        drains
            .iter()
            .flat_map(|(_, changes)| changes)
            .any(|change| matches!(
                change,
                PlayerChange::DimensionChanged {
                    dimension: Dimension::Overworld,
                    rotation: crate::boundary::TravelRotation::Absolute(_),
                    ..
                }
            ))
    );
    assert_eq!(
        dimensions_travel::locate(&state, id).unwrap().0,
        Dimension::Overworld
    );
    assert_eq!(
        state.entities.pos(state.entities.slot_of(id).unwrap()),
        [12.5, 70.1, 12.5]
    );
    assert_eq!(health_and_fire(&state, id), (20.0, 0, 0));
}

#[test]
fn fire_before_portal_is_not_lost_or_upgraded_to_lava() {
    let (mut state, id) = entry([8.5, 74.0, 8.5], true);
    block(&mut state, [8, 73, 8], "minecraft:fire");
    let (output, _, _) = run_tick(&mut state, &[movement([8.5, 69.5, 8.5])]);
    assert_eq!(health_and_fire(arrived(&state, id), id), (19.0, 0, 0));
    let end = output.in_dimension(Dimension::End).unwrap();
    let view = end.snapshot.entities.get(id).unwrap();
    assert_eq!(
        (view.appearance.health, view.appearance.shared_flags & 1),
        (19.0, 0)
    );
}

#[test]
fn one_fire_crossing_before_transfer_never_replays_in_the_destination() {
    let (mut state, id) = entry([6.5, 74.0, 8.5], true);
    block(&mut state, [6, 73, 8], "minecraft:stone");
    block(&mut state, [7, 73, 8], "minecraft:netherrack");
    block(&mut state, [7, 74, 8], "minecraft:fire");
    let slot = state.entities.slot_of(id).unwrap();
    state.entities.set_ground(slot, true);
    state.players.get_mut(&id).unwrap().vitals.food = 10;
    run_tick(
        &mut state,
        &[movement([8.5, 74.0, 8.5]), movement([8.5, 69.4, 8.5])],
    );
    let end = arrived(&state, id);
    assert_eq!(health_and_fire(end, id), (19.0, 0, 0));
    assert_eq!(end.players[&id].fire_contact_ticks, 1);
    let ack = confirm(end, id);
    let (_, drains, _) = run_tick(&mut state, &[ack]);
    let end = &state.other_dimensions[&Dimension::End];
    assert_eq!(health_and_fire(end, id), (19.0, 0, 0));
    assert_eq!(end.players[&id].fire_contact_ticks, 0);
    assert!(
        !drains
            .iter()
            .flat_map(|(_, changes)| changes)
            .any(|change| matches!(change, PlayerChange::Motion {entity, ..} if *entity == id))
    );
}

#[test]
fn twentieth_fire_contact_before_portal_ignites_on_first_destination_image() {
    let (mut state, id) = entry([8.5, 74.0, 8.5], true);
    state.players.get_mut(&id).unwrap().vitals.food = 10;
    block(&mut state, [8, 74, 8], "minecraft:fire");
    for _ in 0..19 {
        run_tick(&mut state, &[]);
    }
    assert_eq!(health_and_fire(&state, id), (18.0, 0, 0));
    block(&mut state, [8, 74, 8], "minecraft:air");
    block(&mut state, [8, 73, 8], "minecraft:fire");
    let (output, _, _) = run_tick(&mut state, &[movement([8.5, 69.5, 8.5])]);
    assert_eq!(health_and_fire(arrived(&state, id), id), (18.0, 160, 1));
    let end = output.in_dimension(Dimension::End).unwrap();
    assert_eq!(
        end.snapshot
            .entities
            .get(id)
            .unwrap()
            .appearance
            .shared_flags
            & 1,
        1
    );
}

#[test]
fn prior_lava_has_the_same_single_damage_in_serial_and_parallel_contact() {
    for serial in [false, true] {
        let (mut state, id) = entry([8.5, 74.0, 8.5], false);
        block(&mut state, [8, 73, 8], "minecraft:lava");
        let slot = state.entities.slot_of(id).unwrap();
        crate::end_portals::motion::begin_tick(&mut state);
        let contact = crate::end_portals::motion::Contact::along(
            &state,
            slot,
            Some([8.5, 69.5, 8.5]),
            [8.5, 69.5, 8.5],
        );
        state
            .entities
            .set_pos(slot, contact.entry.unwrap().position);
        state.contact_hazards_scratch.end_motion.accept(id, contact);
        let mut intents = Vec::new();
        if serial {
            crate::contact_hazards::run_all_serial(&mut state, &mut intents);
        } else {
            crate::contact_hazards::run_with(&mut state, &mut intents, 0);
        }
        let hits: Vec<_> = intents
            .iter()
            .filter_map(|intent| match intent.kind {
                crate::intent::IntentKind::DamageEntity {
                    target,
                    kind,
                    amount,
                    ..
                } if target == id => Some((kind, amount)),
                _ => None,
            })
            .collect();
        assert_eq!(hits, [(mc_survival::DamageKind::Lava, 4.0)]);
        assert_eq!(health_and_fire(&state, id), (20.0, 300, 1));
    }
}

#[test]
fn portal_probe_reads_only_on_a_candidate_move() {
    use crate::end_portals::motion::take_reads;
    let (mut state, id) = entry([4.5, 74.0, 8.5], true);
    let moves: Vec<_> = (1..=32)
        .map(|i| movement([4.5 + f64::from(i) / 8.0, 74.0, 8.5]))
        .collect();
    take_reads();
    run_tick(&mut state, &moves);
    let slot = state.entities.slot_of(id).unwrap();
    assert_eq!(state.entities.pos(slot), [8.5, 74.0, 8.5]);
    let ordinary = take_reads();
    run_tick(&mut state, &[movement([8.5, 69.6, 8.5])]);
    assert_eq!(health_and_fire(arrived(&state, id), id), (20.0, 0, 0));
    let crossing = take_reads();
    eprintln!("extra block reads: 32 ordinary moves={ordinary}, 1 active crossing={crossing}");
    assert_eq!(ordinary, 0);
    assert!(crossing > 0 && crossing <= 8);
}

#[test]
fn pending_position_survives_wal_checkpoint_and_rejoin() {
    let (mut state, id) = entry([8.5, 71.0, 8.5], false);
    let (output, drains, _) = run_tick(&mut state, &[movement([8.5, 67.5, 8.5])]);
    let pos = state.entities.pos(state.entities.slot_of(id).unwrap());
    assert!(pos[1] < 70.75 && pos[1] > 70.0, "{pos:?}");
    assert!(drains.iter().flat_map(|(_, changes)| changes).any(|change|
        matches!(change, PlayerChange::PositionCorrected {position, ..} if *position == pos)));
    let entries = crate::core::journal_entries_for_tick(&mut state, &output).unwrap();
    let replay =
        crate::journal::replay_batches(Default::default(), &[(output.tick, output.tick, entries)]);
    let uuid = uuid::Uuid::from_u128(1);
    let record = &replay.players[&uuid.to_string()];
    assert_eq!(record.pos, pos);
    assert_eq!(record.dimension, Dimension::Overworld);
    assert_eq!(record.burn_ticks, 0);
    let directory = tempfile::tempdir().unwrap();
    let loaded = crate::native_checkpoint::tests::roundtrip_player(
        &crate::CoreConfig::new(directory.path().to_owned(), 42),
        &uuid.to_string(),
        record,
        &state.registry.items,
    )
    .unwrap();
    let mut restored = local(Dimension::Overworld, Arc::clone(&state.registry));
    block(&mut restored, [8, 70, 8], "minecraft:end_portal");
    block(&mut restored, [8, 69, 8], "minecraft:lava");
    restored.other_dimensions.insert(
        Dimension::End,
        Box::new(local(Dimension::End, Arc::clone(&state.registry))),
    );
    restored.offline_players.insert(uuid, loaded);
    run_tick(
        &mut restored,
        &[PlayerInput::Join {
            connection: ConnectionId(1),
            uuid,
            name: "Portal".into(),
            permission_level: 0,
        }],
    );
    let id = restored.connections.entity_of(ConnectionId(1)).unwrap();
    let end = restored.other_dimensions.get_mut(&Dimension::End).unwrap();
    let want = end.desired_chunks();
    assert!(want.contains_key(&mc_world::ChunkPos { x: 6, z: 0 }));
    end.world.ensure_blocking(&want);
    run_tick(&mut restored, &[]);
    assert_eq!(health_and_fire(arrived(&restored, id), id), (20.0, 0, 0));
}

#[test]
fn removal_during_admission_releases_movement_and_drops_ticket() {
    let (mut state, id) = entry([8.5, 71.0, 8.5], false);
    run_tick(&mut state, &[movement([8.5, 70.5, 8.5])]);
    block(&mut state, [8, 70, 8], "minecraft:air");
    let mut moves = Vec::new();
    if state.players[&id].awaiting_teleport.is_some() {
        moves.push(confirm(&state, id));
    }
    moves.push(movement([8.5, 69.4, 8.5]));
    run_tick(&mut state, &moves);
    assert_eq!(health_and_fire(&state, id), (16.0, 300, 1));
    assert!(
        !state.other_dimensions[&Dimension::End]
            .tickets
            .contains_key(&format!("krasnokamen:portal:{}", id.0))
    );
}
