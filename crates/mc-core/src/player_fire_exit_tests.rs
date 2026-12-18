use super::*;

// Java 26.3 forward for ten ticks, one block of fire on the lip of a drop.
// Replay actual accepted poses, not a synthetic contact timer or a kick.
const WALK: [f64; 12] = [
    40.59800000336766,
    40.749508014789164,
    40.9302314020015,
    41.126906386248464,
    41.22490638961612,
    41.37641440103763,
    41.55713778824997,
    41.75381277249693,
    41.959197329736426,
    42.16933731438221,
    42.28407375932575,
    42.34671986554143,
];

fn exit(grouped: bool) {
    let (mut state, player, [x, y, z]) = fixture();
    let slot = state.entities.slot_of(player).unwrap();
    let at = |height, walk| [x, y + height, z + (walk - 40.5)];
    place(&mut state, [x, y - 1.0, z + 1.0], "netherrack", &[]);
    place(&mut state, [x, y, z + 1.0], "fire", &[]);
    for depth in 1..=3 {
        place(&mut state, [x, y - f64::from(depth), z + 2.0], "air", &[]);
    }
    let walk = WALK.map(|w| movement(at(0.0, w), true));
    assert_eq!(step(&mut state, player, &walk[..1], false), None);
    assert!(state.entities.ground(slot));
    // Recorded batching: two moves then a tick without a new packet. The
    // last two supported contacts each arrived by themselves.
    for contact in 1..=10 {
        let n = if grouped && contact <= 8 {
            if contact % 2 == 1 { 2 } else { 0 }
        } else {
            1
        };
        let start = if n == 0 { contact + 1 } else { contact };
        let motion = step(&mut state, player, &walk[start..start + n], contact == 1);
        if contact == 2 {
            expect_y(motion, STANDING)
        } else {
            assert_eq!(motion, None)
        }
        assert_eq!(
            usize::from(state.players[&player].fire_contact_ticks),
            contact
        );
        assert!(state.entities.ground(slot));
    }
    let off = at(0.0, WALK[11]);
    let descent = at(STANDING, 42.380924643508166);
    let packet = [movement(off, true), movement(descent, false)];
    let last = if grouped { &packet[..] } else { &packet[..1] };
    assert_eq!(step(&mut state, player, last, true), None);
    assert_eq!(
        state.entities.pos(slot),
        if grouped { descent } else { off }
    );
    assert_eq!(state.players[&player].fire_contact_ticks, 11);
    assert_eq!(state.players[&player].vitals.health, 18.0);
    let next = if grouped {
        at(STANDING + OVER_EDGE, 42.399600454447246)
    } else {
        descent
    };
    let motion = step(&mut state, player, &[movement(next, false)], false);
    assert_eq!(state.players[&player].fire_contact_ticks, 0);
    expect_y(motion, OVER_EDGE);
    assert_eq!(step(&mut state, player, &[], false), None);
}

#[test]
fn one_move_exit_retains_last_contact_and_second_falling_motion() {
    exit(false);
}

#[test]
fn grouped_exit_retains_last_contact_and_second_falling_motion() {
    exit(true);
}

#[test]
fn partial_entry_rest_exit_and_no_new_packet_count_only_intersected_ticks() {
    let (mut state, player, [x, y, z]) = fixture();
    place(&mut state, [x, y, z + 1.0], "fire", &[]);
    let partial = movement([x, y, z + (WALK[1] - 40.5)], true);
    assert_eq!(step(&mut state, player, &[partial], true), None);
    assert_eq!(state.players[&player].fire_contact_ticks, 1);
    expect_y(step(&mut state, player, &[], false), STANDING);
    assert_eq!(state.players[&player].fire_contact_ticks, 2);
    assert_eq!(
        step(&mut state, player, &[movement([x, y, z], true)], false),
        None
    );
    assert_eq!(state.players[&player].fire_contact_ticks, 3);
    assert_eq!(step(&mut state, player, &[], false), None);
    assert_eq!(state.players[&player].fire_contact_ticks, 0);
    assert_eq!(state.players[&player].vitals.health, 19.0);
}

#[test]
fn short_crossing_and_return_to_a_cached_dry_pose_count_once() {
    for back in [false, true] {
        let (mut state, player, [x, y, z]) = fixture();
        place(&mut state, [x, y, z + 1.0], "fire", &[]);
        assert_eq!(step(&mut state, player, &[], false), None);
        let moves = [movement([x, y, z + 2.0], true), movement([x, y, z], true)];
        let packet = if back { &moves[..] } else { &moves[..1] };
        assert_eq!(step(&mut state, player, packet, true), None);
        assert_eq!(state.players[&player].fire_contact_ticks, 1);
        assert_eq!(state.players[&player].vitals.health, 19.0);
        expect_y(step(&mut state, player, &[], false), STANDING);
        assert_eq!(state.players[&player].fire_contact_ticks, 0);
    }
}

#[test]
fn vertical_leg_hits_before_horizontal_exit_but_empty_corner_does_not() {
    let (mut state, player, [x, y, z]) = fixture();
    let slot = state.entities.slot_of(player).unwrap();
    place(&mut state, [x, y, z + 1.0], "fire", &[]);
    state.entities.set_pos(slot, [x - 1.0, y, z]);
    assert_eq!(
        step(
            &mut state,
            player,
            &[movement([x + 1.0, y, z + 2.0], true)],
            false
        ),
        None
    );
    assert_eq!(state.players[&player].fire_contact_ticks, 0);
    state.entities.set_pos(slot, [x, y + 1.4, z + 1.0]);
    state.entities.set_ground(slot, false);
    assert_eq!(
        step(&mut state, player, &[movement([x, y, z + 3.0], true)], true),
        None
    );
    assert_eq!(state.players[&player].vitals.health, 19.0);
    assert_eq!(state.players[&player].fire_contact_ticks, 1);
}

#[test]
fn exiting_into_water_douses_heat_but_not_the_earlier_injury() {
    let (mut state, player, [x, y, z]) = fixture();
    place(&mut state, [x, y, z + 1.0], "fire", &[]);
    place(&mut state, [x, y, z + 2.0], "water", &[("level", "0")]);
    let to_water = movement([x, y, z + 2.0], true);
    assert_eq!(step(&mut state, player, &[to_water], true), None);
    assert_eq!(state.players[&player].vitals.health, 19.0);
    assert_eq!(state.players[&player].fire_contact_ticks, 0);
    assert_eq!(
        state
            .entities
            .body(state.entities.slot_of(player).unwrap())
            .burn_ticks,
        0
    );
}

#[test]
fn leaving_in_the_crossing_batch_saves_the_only_exposure() {
    let (mut state, _, [x, y, z]) = fixture();
    let uuid = state.connections.uuid_of(OWNER).unwrap();
    place(&mut state, [x, y, z + 1.0], "fire", &[]);
    run_tick(
        &mut state,
        &[
            movement([x, y, z + 2.0], true),
            PlayerInput::Leave { connection: OWNER },
        ],
    );
    let saved = &state.offline_players[&uuid];
    assert_eq!(
        (saved.health, saved.fire_contact_ticks, saved.burn_ticks),
        (19.0, 1, 0)
    );
}

#[test]
fn dry_server_leg_does_not_extend_into_lower_fire_while_swimming() {
    let (mut state, player, [x, y, z]) = fixture();
    place(&mut state, [x + 1.0, y - 1.0, z], "fire", &[]);
    place(&mut state, [x + 1.0, y, z], "water", &[("level", "0")]);
    let slot = state.entities.slot_of(player).unwrap();
    assert_eq!(
        step(
            &mut state,
            player,
            &[movement([x + 1.0, y, z], false)],
            false
        ),
        None
    );
    assert_eq!(state.entities.pos(slot), [x + 1.0, y, z]);
    assert!(crate::fluids::water_at_point(&state, [x + 1.0, y + 0.1, z]));
    assert_eq!(step(&mut state, player, &[], false), None);
    assert_eq!(state.players[&player].vitals.health, 20.0);
}

#[test]
fn rising_head_must_reach_fire_before_a_ceiling() {
    for ceiling in [true, false] {
        let (mut state, player, [x, y, z]) = fixture();
        place(&mut state, [x + 1.0, y + 3.0, z], "fire", &[]);
        if ceiling {
            place(&mut state, [x, y + 3.0, z], "stone", &[]);
        }
        let rise = |dy| movement([x + 0.25, y + dy, z], false);
        for dy in [0.41999998688697815, 0.7531999805212024] {
            assert_eq!(step(&mut state, player, &[rise(dy)], false), None);
        }
        assert_eq!(step(&mut state, player, &[rise(1.0)], !ceiling), None);
        let slot = state.entities.slot_of(player).unwrap();
        assert_eq!(state.entities.pos(slot), [x + 0.25, y + 1.0, z]);
        assert_eq!(
            state.players[&player].vitals.health,
            if ceiling { 20.0 } else { 19.0 }
        );
    }
}

#[test]
fn both_fire_faces_use_the_java_inside_box_for_motion_and_rest() {
    for (side, into) in [(1.0, 1.0), (2.0, -1.0)] {
        let (mut state, player, [x, y, z]) = fixture();
        let slot = state.entities.slot_of(player).unwrap();
        place(&mut state, [x, y, z + 1.0], "fire", &[]);
        let pos = |overlap| [x, y, z + side - 0.5 - into * (0.3 - overlap)];
        state.entities.set_pos(slot, pos(-0.1));
        for overlap in [0.0, 0.000005] {
            let edge = movement(pos(overlap), true);
            assert_eq!(step(&mut state, player, &[edge], false), None);
            assert_eq!(step(&mut state, player, &[], false), None);
            assert_eq!(state.players[&player].fire_contact_ticks, 0);
        }
        assert_eq!(
            step(&mut state, player, &[movement(pos(0.00002), true)], true),
            None
        );
        expect_y(step(&mut state, player, &[], false), STANDING);
        assert_eq!(state.players[&player].fire_contact_ticks, 2);
    }
}
