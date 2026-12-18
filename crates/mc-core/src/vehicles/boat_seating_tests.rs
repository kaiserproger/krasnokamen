use super::*;
use crate::boundary::TickOutput;
use crate::journal::{JournalWriter, Replay, replay_batches};
use crate::mounts::vehicle;
use uuid::Uuid;

const ORIGIN: [f64; 3] = [0.5, 65.8, 0.5];

fn pool() -> TickState {
    let mut state = fixture();
    covered_pool(&mut state, 3, 3);
    state
}

fn join(number: u64) -> PlayerInput {
    PlayerInput::Join {
        connection: ConnectionId(number),
        uuid: Uuid::from_u128(u128::from(number)),
        name: format!("rider{number}"),
        permission_level: 0,
    }
}

fn crew(kind: &str) -> (TickState, EntityId, [EntityId; 3]) {
    let mut state = pool();
    run_tick(&mut state, &[join(1), join(2), join(3)]);
    let players = [(1, -1.0, 0.5), (2, 2.0, 0.5), (3, 0.5, -1.5)].map(|(n, x, z)| {
        let id = state.connections.entity_of(ConnectionId(n)).unwrap();
        let slot = state.entities.slot_of(id).unwrap();
        state.entities.set_pos(slot, [x, ORIGIN[1], z]);
        id
    });
    let boat = mob(&mut state, kind, ORIGIN);
    (state, boat, players)
}

fn board(number: u64, target: EntityId) -> PlayerInput {
    PlayerInput::InteractEntity {
        connection: ConnectionId(number),
        target,
        hand: Hand::Main,
        location: [0.0; 3],
    }
}

fn leave(number: u64) -> PlayerInput {
    PlayerInput::Sneak {
        connection: ConnectionId(number),
        sneaking: true,
    }
}

fn keys(number: u64, flags: u8) -> PlayerInput {
    PlayerInput::VehicleInput {
        connection: ConnectionId(number),
        flags,
    }
}

fn steer(number: u64, position: [f64; 3]) -> PlayerInput {
    PlayerInput::MoveVehicle {
        connection: ConnectionId(number),
        position,
        yaw: 90.0,
        pitch: 0.0,
        on_ground: false,
    }
}

fn assert_seat(out: &TickOutput, rider: EntityId, expected: [f64; 3]) {
    let at = out.snapshot.entities.get(rider).unwrap().position;
    assert!(
        at.iter().zip(expected).all(|(a, b)| (a - b).abs() < 1e-6),
        "{rider:?} at {at:?}, expected {expected:?}"
    );
}

#[test]
fn two_boat_seats_stay_still_turn_together_and_transfer_control() {
    let (mut state, boat, [driver, rear, third]) = crew("oak_boat");
    let slot = state.entities.slot_of(boat).unwrap();
    let first = run_tick(&mut state, &[board(1, boat)]).0;
    assert_seat(&first, driver, [0.5, 65.3875, 0.5]);
    // Two concurrent requests for the last seat must not overbook it.
    let both = run_tick(&mut state, &[board(2, boat), board(3, boat)]).0;
    assert_eq!(
        both.snapshot
            .entities
            .get(boat)
            .unwrap()
            .appearance
            .passengers,
        [driver, rear]
    );
    assert!(both.changes.entities_appearance_changed.contains(&boat));
    assert_eq!(vehicle(&state, driver), Some(slot));
    assert_eq!(vehicle(&state, rear), Some(slot));
    assert_eq!(vehicle(&state, third), None);
    assert_seat(&both, driver, [0.5, 65.3875, 0.7]);
    assert_seat(&both, rear, [0.5, 65.3875, -0.1]);

    let target = [0.25, 65.8, 0.5];
    let idle = run_tick(&mut state, &[keys(2, 9), steer(2, target), board(3, boat)]).0;
    let hull = idle.snapshot.entities.get(boat).unwrap();
    assert_eq!(hull.appearance.passengers, [driver, rear]);
    assert_eq!(hull.position, ORIGIN);
    assert_eq!(hull.yaw, 0.0);
    assert_eq!(hull.velocity, [0.0; 3], "no push from either rider");
    assert_seat(&idle, rear, [0.5, 65.3875, -0.1]);
    let turned = run_tick(&mut state, &[steer(1, target), steer(2, ORIGIN)]).0;
    let hull = turned.snapshot.entities.get(boat).unwrap();
    assert_eq!(hull.position, target);
    assert_eq!(hull.yaw, 90.0);
    assert_eq!(hull.appearance.passengers, [driver, rear]);
    assert_seat(&turned, driver, [0.05, 65.3875, 0.5]);
    assert_seat(&turned, rear, [0.85, 65.3875, 0.5]);

    let single = run_tick(&mut state, &[keys(2, 0), leave(1)]).0;
    let hull = single.snapshot.entities.get(boat).unwrap();
    assert_eq!(hull.appearance.passengers, [rear]);
    assert_eq!(vehicle(&state, driver), None);
    assert_eq!(vehicle(&state, rear), Some(slot));
    assert_seat(&single, rear, [0.25, 65.3875, 0.5]);
    let moved = run_tick(&mut state, &[steer(2, ORIGIN), steer(1, target)]).0;
    assert_eq!(moved.snapshot.entities.get(boat).unwrap().position, ORIGIN);
    let empty = run_tick(&mut state, &[leave(2)]).0;
    assert!(
        empty
            .snapshot
            .entities
            .get(boat)
            .unwrap()
            .appearance
            .passengers
            .is_empty()
    );
    assert_eq!(vehicle(&state, rear), None);
}

#[test]
fn moving_raft_keeps_momentum_and_driver_when_rear_boards_and_leaves() {
    let (mut state, raft, [driver, rear, _]) = crew("bamboo_raft");
    run_tick(&mut state, &[board(1, raft)]);
    run_tick(&mut state, &[keys(1, 1)]);
    let boarded = run_tick(&mut state, &[keys(1, 0), board(2, raft)]).0;
    let hull = boarded.snapshot.entities.get(raft).unwrap();
    assert_eq!(hull.appearance.passengers, [driver, rear]);
    let z = hull.position[2];
    assert!(z > ORIGIN[2]);
    assert_seat(&boarded, driver, [0.5, 65.7, z + 0.2]);
    assert_seat(&boarded, rear, [0.5, 65.7, z - 0.6]);
    let coast = run_tick(&mut state, &[]).0;
    let next = coast.snapshot.entities.get(raft).unwrap().position[2];
    assert!(next > z, "boarding must not brake a coasting raft");
    assert_seat(&coast, driver, [0.5, 65.7, next + 0.2]);
    assert_seat(&coast, rear, [0.5, 65.7, next - 0.6]);
    let left = run_tick(&mut state, &[leave(2)]).0;
    let hull = left.snapshot.entities.get(raft).unwrap();
    assert_eq!(hull.appearance.passengers, [driver]);
    assert_seat(&left, driver, [0.5, 65.7, hull.position[2]]);
    assert_eq!(vehicle(&state, rear), None);
    let moved = run_tick(&mut state, &[steer(1, ORIGIN)]).0;
    assert_eq!(moved.snapshot.entities.get(raft).unwrap().position, ORIGIN);
}

#[test]
fn occupied_chest_boat_and_chest_raft_open_cargo_instead_of_a_second_seat() {
    for kind in ["oak_chest_boat", "bamboo_chest_raft"] {
        let (mut state, boat, [driver, other, _]) = crew(kind);
        run_tick(&mut state, &[board(1, boat)]);
        let opened = run_tick(&mut state, &[board(2, boat)]).0;
        let hull = opened.snapshot.entities.get(boat).unwrap();
        assert_eq!(hull.appearance.passengers, [driver], "{kind}");
        assert_eq!(vehicle(&state, other), None);
        assert!(is_open(&state, other), "{kind} cargo");
        assert_eq!(vehicle(&state, driver), state.entities.slot_of(boat));
    }
}

#[test]
fn boat_eye_at_source_surface_refuses_driver_until_the_next_dry_sample() {
    for kind in ["oak_boat", "bamboo_raft"] {
        let (mut state, boat, [driver, ..]) = crew(kind);
        let slot = state.entities.slot_of(boat).unwrap();
        // EntityTypes sets both height and eyeHeight to 0.5625. The source
        // surface is a Java float, and equality still counts as immersed.
        let waterline = 65.0 + f64::from(8.0_f32 / 9.0) - 0.5625;
        state.entities.set_pos(slot, [0.5, waterline, 0.5]);
        run_tick(&mut state, &[]);
        assert!(state.entities.pos(slot)[1] > waterline, "{kind} rose");

        // baseTick sampled the eye *before* that rise. A rejected use must
        // neither seat the player nor brake the boat as first boarding does.
        let refused = run_tick(&mut state, &[board(1, boat)]).0;
        let hull = refused.snapshot.entities.get(boat).unwrap();
        assert!(hull.appearance.passengers.is_empty(), "{kind}");
        assert_eq!(vehicle(&state, driver), None);
        assert!(!is_open(&state, driver));
        assert!(hull.velocity[1] > 0.0, "{kind} still rising");

        let dry = run_tick(&mut state, &[board(1, boat)]).0;
        let hull = dry.snapshot.entities.get(boat).unwrap();
        assert_eq!(hull.appearance.passengers, [driver], "{kind}");
        assert_eq!(vehicle(&state, driver), Some(slot));
    }
}

#[test]
fn submerged_boat_and_raft_keep_driver_and_refuse_rear_until_surfaced() {
    for kind in ["oak_boat", "bamboo_raft"] {
        let (mut state, boat, [driver, rear, _]) = crew(kind);
        let slot = state.entities.slot_of(boat).unwrap();
        run_tick(&mut state, &[board(1, boat)]);
        run_tick(&mut state, &[steer(1, [0.5, 65.2, 0.5])]);
        for target in [[0.25, 65.2, 0.5], ORIGIN] {
            let refused = run_tick(
                &mut state,
                &[
                    steer(1, target),
                    board(2, boat),
                    keys(2, 9),
                    steer(2, [1.0, 65.8, 0.5]),
                ],
            )
            .0;
            let hull = refused.snapshot.entities.get(boat).unwrap();
            assert_eq!(hull.appearance.passengers, [driver], "{kind} at {target:?}");
            assert_eq!(vehicle(&state, driver), Some(slot));
            assert_eq!(vehicle(&state, rear), None);
            assert_eq!(hull.position, target);
            assert_eq!(hull.yaw, 90.0);
            assert!(!refused.changes.entities_appearance_changed.contains(&boat));
        }
        let dry = run_tick(&mut state, &[board(2, boat)]).0;
        let hull = dry.snapshot.entities.get(boat).unwrap();
        assert_eq!(hull.appearance.passengers, [driver, rear], "{kind}");
        assert_eq!(vehicle(&state, rear), Some(slot));
        assert_eq!(hull.position, ORIGIN);
        assert_eq!(
            crate::mounts::rider(&state, slot),
            state.entities.slot_of(driver)
        );
    }
}

#[test]
fn flowing_water_checks_the_center_eye_not_the_hull_or_post_input_motion() {
    let (mut state, boat, [driver, rear, _]) = crew("oak_boat");
    run_tick(&mut state, &[board(1, boat)]);
    let flow = block(&state, "water", &[("level", "2")]);
    state.world.set_block(0, 65, 0, flow);
    // Adjacent full columns still overlap the hull.
    let y = 65.0 + f64::from(6.0_f32 / 9.0) - 0.5625;
    let wet = [0.5, y, 0.5];
    run_tick(&mut state, &[steer(1, wet)]);
    let dry = [0.5, y.next_up(), 0.5];
    let refused = run_tick(&mut state, &[steer(1, dry), board(2, boat)]).0;
    let hull = refused.snapshot.entities.get(boat).unwrap();
    assert_eq!(hull.position, dry);
    assert_eq!(hull.appearance.passengers, [driver]);
    assert_eq!(vehicle(&state, rear), None);
    // A new wet sample during vehicle motion cannot retroactively cancel
    // the dry interaction. Seat capacity is still rechecked at merge.
    let boarded = run_tick(&mut state, &[steer(1, wet), board(2, boat)]).0;
    let hull = boarded.snapshot.entities.get(boat).unwrap();
    assert_eq!(hull.position, wet);
    assert_eq!(hull.appearance.passengers, [driver, rear]);
}

#[test]
fn boat_eye_uses_the_capped_source_and_deflated_fluid_box_at_a_cell_edge() {
    let (mut state, boat, [driver, rear, _]) = crew("oak_boat");
    run_tick(&mut state, &[board(1, boat)]);
    let capped = [0.5, 66.0 - 0.5625, 0.5];
    run_tick(&mut state, &[steer(1, capped)]);
    state.world.set_block(0, 66, 0, state.registry.states.stone);
    run_tick(&mut state, &[steer(1, capped)]);

    // At the ceiling the source below fills the cell up to the sturdy face.
    // Just above it, the 0.001-deflated box still misses the new upper water.
    state.world.set_block(0, 66, 0, state.registry.states.water);
    let lip = [0.5, capped[1] + 0.0005, 0.5];
    let refused = run_tick(&mut state, &[steer(1, lip), board(2, boat)]).0;
    let hull = refused.snapshot.entities.get(boat).unwrap();
    assert_eq!(hull.position, lip);
    assert_eq!(hull.appearance.passengers, [driver]);
    let boarded = run_tick(&mut state, &[board(2, boat)]).0;
    let hull = boarded.snapshot.entities.get(boat).unwrap();
    assert_eq!(hull.appearance.passengers, [driver, rear]);
}

#[test]
fn submerged_boat_and_raft_leave_the_first_seat_empty_without_opening_a_menu() {
    for kind in ["oak_boat", "bamboo_raft"] {
        let (mut state, boat, [driver, ..]) = crew(kind);
        state.world.set_block(0, 66, 0, state.registry.states.water);
        run_tick(&mut state, &[]);
        let refused = run_tick(&mut state, &[board(1, boat)]).0;
        let hull = refused.snapshot.entities.get(boat).unwrap();
        assert!(hull.appearance.passengers.is_empty(), "{kind}");
        assert_eq!(vehicle(&state, driver), None);
        assert!(!is_open(&state, driver));

        state.world.set_block(0, 66, 0, state.registry.states.air);
        run_tick(&mut state, &[]);
        let dry = run_tick(&mut state, &[board(1, boat)]).0;
        let hull = dry.snapshot.entities.get(boat).unwrap();
        assert_eq!(hull.appearance.passengers, [driver], "{kind}");
    }
}

#[test]
fn submerged_empty_chest_boat_and_raft_open_cargo_then_allow_boarding() {
    for kind in ["oak_chest_boat", "bamboo_chest_raft"] {
        let (mut state, boat, [driver, ..]) = crew(kind);
        state.world.set_block(0, 66, 0, state.registry.states.water);
        run_tick(&mut state, &[]);
        let opened = run_tick(&mut state, &[board(1, boat)]).0;
        let hull = opened.snapshot.entities.get(boat).unwrap();
        assert!(hull.appearance.passengers.is_empty(), "{kind}");
        assert_eq!(vehicle(&state, driver), None);
        assert!(is_open(&state, driver), "{kind} cargo");

        let window = state.players[&driver].open.as_ref().unwrap().window;
        state.world.set_block(0, 66, 0, state.registry.states.air);
        run_tick(
            &mut state,
            &[PlayerInput::ContainerClose {
                connection: ConnectionId(1),
                window,
            }],
        );
        let dry = run_tick(&mut state, &[board(1, boat)]).0;
        let hull = dry.snapshot.entities.get(boat).unwrap();
        assert_eq!(hull.appearance.passengers, [driver], "{kind}");
        assert!(!is_open(&state, driver));
    }
}

#[test]
fn boat_pushes_overlapping_bystander_but_neither_seated_player() {
    let (mut state, boat, [driver, rear, other]) = crew("oak_boat");
    run_tick(&mut state, &[board(1, boat)]);
    run_tick(&mut state, &[board(2, boat)]);
    let bystander = state.entities.slot_of(other).unwrap();
    state.entities.set_pos(bystander, [1.25, 65.8, 0.5]);
    let contact = run_tick(&mut state, &[]).0;
    let hull = contact.snapshot.entities.get(boat).unwrap();
    assert_eq!(hull.appearance.passengers, [driver, rear]);
    assert!(hull.velocity[0] < 0.0);
    assert_eq!(hull.velocity[2], 0.0);
    assert_eq!(
        state.entities.horizontal_impulse(bystander),
        [-hull.velocity[0], 0.0]
    );
    // Opposite seat pushes could cancel on the hull, and sync_rider clears
    // velocity, so also check the impulse carried into each player's next tick.
    for passenger in [driver, rear] {
        let slot = state.entities.slot_of(passenger).unwrap();
        assert_eq!(
            state.entities.horizontal_impulse(slot),
            [0.0; 2],
            "{passenger:?}"
        );
    }
}

#[test]
fn boat_recovery_restores_passengers_in_boarding_not_login_order() {
    let (mut state, boat, _) = crew("oak_boat");
    let first = run_tick(&mut state, &[board(1, boat)]).0;
    let initial = crate::core::journal_entries_for_tick(&mut state, &first).unwrap();
    let base = replay_batches(Replay::default(), &[(1, first.tick, initial)]);
    let both = run_tick(&mut state, &[board(2, boat)]).0;
    let tail = crate::core::journal_entries_for_tick(&mut state, &both).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let mut writer = JournalWriter::open_test(dir.path(), 1).unwrap();
    writer.append(both.tick, both.tick, &tail).unwrap();
    writer.flush().unwrap();
    drop(writer);
    let batches =
        crate::journal::read_complete_batches_after_test(&dir.path().join("journal"), first.tick)
            .unwrap();
    let replay = replay_batches(base, &batches);
    crate::mounts::persistence::validate_replay(&replay).unwrap();
    let saved = &replay.entities[&boat.0];
    let expected = [Uuid::from_u128(1), Uuid::from_u128(2)];
    assert_eq!(saved.state.entity_life.mount.riders, expected);
    let checkpoint = checkpoint_image(&state, &native(&state, boat));
    assert_eq!(checkpoint.state.entity_life.mount.riders, expected);

    let mut restored = pool();
    crate::core::restore_entity(&mut restored, boat.0, saved).unwrap();
    let alone = run_tick(&mut restored, &[join(2)]).0;
    let rear = restored.connections.entity_of(ConnectionId(2)).unwrap();
    assert_eq!(
        alone
            .snapshot
            .entities
            .get(boat)
            .unwrap()
            .appearance
            .passengers,
        [rear]
    );
    assert_seat(&alone, rear, [0.5, 65.3875, 0.5]);
    let pair = run_tick(&mut restored, &[join(1)]).0;
    let driver = restored.connections.entity_of(ConnectionId(1)).unwrap();
    assert_eq!(
        pair.snapshot
            .entities
            .get(boat)
            .unwrap()
            .appearance
            .passengers,
        [driver, rear]
    );
    assert_seat(&pair, driver, [0.5, 65.3875, 0.7]);
    assert_seat(&pair, rear, [0.5, 65.3875, -0.1]);
}
