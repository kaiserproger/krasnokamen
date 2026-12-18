use super::{ConnectionId, EntityId, PlayerInput, TickState, flat_player_fixture, place, run_tick};
use crate::boundary::{EntityEvent, PlayerChange};

#[path = "player_fire_motion_cases.rs"]
mod cases;
#[path = "player_fire_exit_tests.rs"]
mod exit;
#[path = "player_step_outcomes_tests.rs"]
mod outcomes;

const OWNER: ConnectionId = ConnectionId(1);
// Java 26.3 player Motion.Y (blocks/tick), before LPVec3 quantization.
const STANDING: f64 = -0.0784000015258789;
const OVER_EDGE: f64 = -0.1552320045166016;

fn movement(position: [f64; 3], on_ground: bool) -> PlayerInput {
    PlayerInput::Move {
        connection: OWNER,
        position,
        on_ground,
        yaw: 0.0,
        pitch: 0.0,
    }
}

fn fixture() -> (TickState, EntityId, [f64; 3]) {
    let (mut state, player, pos) = flat_player_fixture();
    let slot = state.entities.slot_of(player).unwrap();
    state.entities.row_mut(slot).protected_until = 0;
    state.players.get_mut(&player).unwrap().vitals.food = 10;
    (state, player, pos)
}

fn step(
    state: &mut TickState,
    player: EntityId,
    inputs: &[PlayerInput],
    hit: bool,
) -> Option<[f64; 3]> {
    let (out, drains, _) = run_tick(state, inputs);
    let source = mc_survival::damage_type_id("minecraft:in_fire");
    let hits = out.changes.entity_events.iter().filter(|event| matches!(event,
        EntityEvent::Damage { entity, source_type_id, .. } if *entity == player && *source_type_id == source)).count();
    assert_eq!(hits, usize::from(hit), "in_fire on tick {}", out.tick);
    let mut velocity = None;
    for (connection, changes) in drains {
        for change in changes {
            if let PlayerChange::Motion {
                entity,
                velocity: v,
            } = change
            {
                assert_eq!((connection, entity), (OWNER, player));
                assert!(
                    velocity.replace(v).is_none(),
                    "repeated owner motion on tick {}",
                    out.tick
                );
            }
        }
    }
    velocity
}

fn expect_y(motion: Option<[f64; 3]>, y: f64) {
    let [x, vy, z] = motion.expect("missing self Motion one publication after accepted in_fire");
    assert_eq!([x, z], [0.0, 0.0], "walking is not an impulse");
    assert!(
        (vy / 20.0 - y).abs() < 1e-12,
        "got {} instead of {y} blocks/tick",
        vy / 20.0
    );
}

#[test]
fn grounded_fire_sends_previous_travel_once_after_each_fresh_hit() {
    let (mut state, player, [x, y, z]) = fixture();
    place(&mut state, [x, y, z], "fire", &[]);
    for contact in 1..=13 {
        let pos = [x, y, z + 0.02 * f64::from(contact)];
        let velocity = step(
            &mut state,
            player,
            &[movement(pos, true)],
            matches!(contact, 1 | 11),
        );
        assert_eq!(
            state.players[&player].vitals.health,
            if contact < 11 { 19.0 } else { 18.0 }
        );
        if matches!(contact, 2 | 12) {
            expect_y(velocity, STANDING);
        } else {
            assert_eq!(velocity, None, "contact {contact}");
        }
    }
}

#[test]
fn edge_fire_uses_one_air_step_for_two_moves_and_survives_landing_before_send() {
    lower_fire(Ignition::BeforeExit);
}

#[test]
fn fire_placed_after_leaving_support_sends_the_second_air_step_after_landing() {
    lower_fire(Ignition::AfterExit);
}

#[test]
fn same_two_packets_split_by_a_server_tick_send_the_third_air_step() {
    lower_fire(Ignition::BetweenPackets);
}

enum Ignition {
    BeforeExit,
    AfterExit,
    BetweenPackets,
}

// Java 26.3 ServerPlayer.doTick moves vertically before block effects, then
// the connection restores the accepted position. Only the time of placement
// differs. Two position packets before the next doTick are not two air steps.
fn lower_fire(ignition: Ignition) {
    let already_lit = matches!(ignition, Ignition::BeforeExit);
    let (mut state, player, [x, y, z]) = fixture();
    let slot = state.entities.slot_of(player).unwrap();
    let x = x + 1.0;
    place(&mut state, [x, y - 2.0, z], "netherrack", &[]);
    let lower = [x, y - 1.0, z];
    place(
        &mut state,
        lower,
        if already_lit { "fire" } else { "air" },
        &[],
    );
    assert_eq!(
        step(
            &mut state,
            player,
            &[movement([x, y, z], true)],
            already_lit
        ),
        None
    );
    assert_eq!(state.entities.pos(slot), [x, y, z]);
    assert!(!state.entities.ground(slot));
    assert_eq!(
        state.players[&player].vitals.health,
        if already_lit { 19.0 } else { 20.0 }
    );
    assert_eq!(
        state.players[&player].fire_contact_ticks,
        u8::from(already_lit)
    );
    let air = [
        movement([x, y - 0.04, z], false),
        movement([x, y + STANDING, z + 0.1], false),
    ];
    let split = matches!(ignition, Ignition::BetweenPackets);
    if split {
        assert_eq!(step(&mut state, player, &air[..1], false), None);
        assert_eq!(state.entities.pos(slot), [x, y - 0.04, z]);
        assert_eq!(state.players[&player].vitals.health, 20.0);
    }
    if !already_lit {
        place(&mut state, lower, "fire", &[]);
    }
    let first = step(&mut state, player, &air[usize::from(split)..], !already_lit);
    assert!(!state.entities.ground(slot));
    assert_eq!(state.entities.pos(slot), [x, y + STANDING, z + 0.1]);
    assert_eq!(state.players[&player].vitals.health, 19.0);
    assert_eq!(
        state.players[&player].fire_contact_ticks,
        1 + u8::from(already_lit)
    );
    let second = step(
        &mut state,
        player,
        &[movement([x, y - 1.0, z + 0.2], true)],
        false,
    );
    assert!(state.entities.ground(slot));
    let [landed_x, feet, landed_z] = state.entities.pos(slot);
    assert_eq!([landed_x, landed_z], [x, z + 0.2]);
    // The accepted 0.6 step rises then clips down onto netherrack. At
    // this height adding the two legs rounds to the next f64 above it.
    let support = y - 1.0;
    assert!(feet == support || feet == support.next_up());
    let floor = state
        .world
        .block_at(
            x.floor() as i32,
            (support - 1.0) as i32,
            landed_z.floor() as i32,
        )
        .unwrap();
    assert_eq!(
        state
            .registry
            .blocks
            .by_id(mc_world::BlockStateId(floor))
            .unwrap()
            .block
            .id
            .path(),
        "netherrack"
    );
    if already_lit {
        expect_y(first, OVER_EDGE);
        assert_eq!(second, None);
    } else {
        assert_eq!(first, None);
        expect_y(
            second,
            if split {
                -0.30431682745754424
            } else {
                -0.230527368912964
            },
        );
    }
    assert_eq!(step(&mut state, player, &[], false), None);
}

#[test]
fn solid_support_blocks_the_server_leg_before_lower_fire() {
    let (mut state, player, [x, y, z]) = fixture();
    let slot = state.entities.slot_of(player).unwrap();
    // One side of the footprint overhangs fire; the rest still has
    // support. A reported airborne bit must not penetrate that support.
    place(&mut state, [x + 1.0, y - 1.0, z], "fire", &[]);
    let edge = [x + 0.25, y, z];
    assert_eq!(
        step(&mut state, player, &[movement(edge, true)], false),
        None
    );
    assert!(state.entities.ground(slot));
    assert_eq!(
        step(&mut state, player, &[movement(edge, false)], false),
        None
    );
    assert_eq!(step(&mut state, player, &[], false), None);
    assert_eq!(state.entities.pos(slot), edge);
    assert_eq!(state.players[&player].vitals.health, 20.0);
    assert_eq!(state.players[&player].fire_contact_ticks, 0);
}
