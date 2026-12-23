use super::{TickState, flat_player_fixture, join, run_tick};
use crate::boundary::{PlayerChange, PlayerInput};
use crate::entities::EntitySlot;
use crate::mounts::tests::{spawn, use_entity};
use mc_domain::ConnectionId;

fn walk(who: u64, position: [f64; 3]) -> PlayerInput {
    PlayerInput::Move {
        connection: ConnectionId(who),
        position,
        yaw: 90.0,
        pitch: -12.0,
        on_ground: true,
    }
}

fn ack(who: u64, teleport_id: i32) -> PlayerInput {
    PlayerInput::ConfirmTeleport {
        connection: ConnectionId(who),
        teleport_id,
    }
}

fn command(who: u64, command: impl Into<String>) -> PlayerInput {
    PlayerInput::Command {
        connection: ConnectionId(who),
        command: command.into(),
        permission_level: 4,
    }
}

fn step(state: &mut TickState, inputs: &[PlayerInput]) -> Vec<(u64, i32)> {
    let (output, drains, _) = run_tick(state, inputs);
    let mut syncs = Vec::new();
    for (connection, changes) in drains {
        for change in changes {
            match change {
                PlayerChange::Motion { .. } => panic!("solid contact manufactured knockback"),
                PlayerChange::PositionCorrected {
                    position,
                    teleport_id,
                    ..
                } => {
                    let id = state.connections.entity_of(connection).unwrap();
                    assert_eq!(output.snapshot.entities.get(id).unwrap().position, position);
                    syncs.push((connection.0, teleport_id));
                }
                _ => {}
            }
        }
    }
    syncs.sort_unstable();
    syncs
}

fn pair() -> (TickState, EntitySlot, EntitySlot, [f64; 3]) {
    let (mut state, a, [x, y, z]) = flat_player_fixture();
    let b = join(&mut state, 2, "other");
    let a = state.entities.slot_of(a).unwrap();
    let b = state.entities.slot_of(b).unwrap();
    state.entities.set_pos(b, [x + 2.0, y, z]);
    state.entities.set_ground(b, true);
    (state, a, b, [x, y, z])
}

#[test]
fn converging_players_fence_old_packets_then_release_on_current_input() {
    let (mut state, a, b, [x, y, z]) = pair();
    let gap = state.entities.body(a).half_width + state.entities.body(b).half_width;
    let target = [x + 0.6, y, z];
    let corrections = step(
        &mut state,
        &[
            walk(1, [x + 0.8, y, z]),
            walk(2, target),
            walk(2, [x - 1.0, y, z]),
        ],
    );
    assert_eq!(corrections, [(2, 2)]);
    let hit = state.entities.pos(b);
    assert_eq!(state.entities.pos(a), [x + 0.8, y, z]);
    assert!((hit[0] - (x + 0.8) - gap).abs() < 1e-8);
    assert!(step(&mut state, &[ack(2, 1), walk(2, [x + 3.0, y, z])]).is_empty());
    assert_eq!(state.entities.pos(b), hit);
    assert!(step(&mut state, &[ack(2, 2), walk(2, hit), walk(2, target)]).is_empty());
    assert_eq!(
        state.entities.pos(b),
        hit,
        "an identical retry cannot undo the clip"
    );
    assert_eq!(state.entities.horizontal_impulse(a), [0.0; 2]);
    assert_eq!(state.entities.horizontal_impulse(b), [0.0; 2]);
    // Intake order is authoritative: A vacates the lane before B's same
    // prediction arrives. A cache of the rejected packet must not veto it.
    assert!(
        step(
            &mut state,
            &[walk(1, [x + 0.8, y, z + 1.0]), walk(2, target)]
        )
        .is_empty()
    );
    assert_eq!(state.entities.pos(b), target);
}

#[test]
fn held_contact_limits_prediction_then_syncs_once_on_release() {
    let (mut state, a, b, [x, y, z]) = pair();
    let keys = |flags| PlayerInput::VehicleInput {
        connection: ConnectionId(1),
        flags,
    };
    assert_eq!(
        step(&mut state, &[keys(1), walk(1, [x + 1.5, y, z])]),
        [(1, 2)]
    );
    let hit = state.entities.pos(a);
    let stride = |dx| walk(1, [hit[0] + dx, y, z]);
    assert!(step(&mut state, &[ack(1, 2), walk(1, hit), stride(0.098)]).is_empty());
    for dx in [0.0196, 0.018945, 0.131] {
        assert!(step(&mut state, &[stride(dx)]).is_empty());
        assert_eq!(state.entities.pos(a), hit);
    }
    // A held key cannot hide a prediction beyond the player's own radius.
    assert_eq!(step(&mut state, &[stride(0.4)]), [(1, 3)]);
    assert!(step(&mut state, &[ack(1, 3), stride(0.098)]).is_empty());
    assert_eq!(step(&mut state, &[keys(0)]), [(1, 4)]);
    assert!(step(&mut state, &[stride(0.2), ack(1, 4), walk(1, hit), keys(0)]).is_empty());
    assert_eq!(state.entities.pos(a), hit);
    assert_eq!(state.entities.pos(b), [x + 2.0, y, z]);
    assert!(step(&mut state, &[keys(2), walk(1, [x, y, z])]).is_empty());
    assert_eq!(state.entities.pos(a), [x, y, z]);
}

#[test]
fn crossed_chunk_sweep_hits_only_the_near_mob_then_slides_without_entering_a_wall() {
    let (mut state, actor, [x, y, z]) = flat_player_fixture();
    let slot = state.entities.slot_of(actor).unwrap();
    let edge = (x / 16.0).round() * 16.0;
    let x = edge - 1.5;
    let stone = state.registry.states.stone;
    for bx in edge as i32 - 3..=edge as i32 + 6 {
        for bz in z.floor() as i32 - 1..=z.floor() as i32 + 4 {
            for by in y as i32 - 1..=y as i32 + 2 {
                let block =
                    if by < y as i32 || (bx == edge as i32 - 1 && bz == z.floor() as i32 + 2) {
                        stone
                    } else {
                        state.registry.states.air
                    };
                state.world.set_block(bx, by, bz, block);
            }
        }
    }
    state.world.fold_overlay();
    state.entities.set_pos(slot, [x, y, z]);
    let cow = spawn(&mut state, "cow", [edge + 0.125, y, z]);
    let cow = state.entities.slot_of(cow).unwrap();
    state.entities.row_mut(cow).controls.no_ai = true;
    let distant = spawn(&mut state, "cow", [edge + 30.0, y, z]);
    let distant = state.entities.slot_of(distant).unwrap();
    state.entities.row_mut(distant).controls.no_ai = true;
    let half = state.entities.body(slot).half_width;
    let stop = edge + 0.125 - half - state.entities.body(cow).half_width;
    // Both ends clear, and the crossing spans a chunk boundary. The tangent
    // at contact leads into a wall that the original diagonal would miss.
    assert_eq!(
        step(&mut state, &[walk(1, [x + 5.0, y, z + 2.5])]),
        [(1, 2)]
    );
    let p = state.entities.pos(slot);
    assert!(
        (p[0] - stop).abs() < 1e-7 && (p[2] + half - z.floor() - 2.0).abs() < 1e-7,
        "{p:?}"
    );
    assert_eq!(state.entities.pos(cow), [edge + 0.125, y, z]);
    assert_eq!(state.entities.pos(distant), [edge + 30.0, y, z]);
    assert_eq!(state.entities.vel(distant), [0.0; 3]);
    assert_eq!(state.entities.horizontal_impulse(cow), [0.0; 2]);
    let free = [x, y, z];
    assert!(step(&mut state, &[ack(1, 2), walk(1, free)]).is_empty());
    assert_eq!(state.entities.pos(slot), free);
}

#[test]
fn blocked_step_cannot_lift_the_mover_onto_an_unreached_slab() {
    let (mut state, a, b, [x, y, z]) = pair();
    let slab = state
        .registry
        .blocks
        .block(&mc_data::Identifier::parse("minecraft:stone_slab").unwrap())
        .unwrap()
        .default
        .0;
    state
        .world
        .set_block(x.floor() as i32 + 1, y as i32, z.floor() as i32, slab);
    state.world.fold_overlay();
    state.entities.set_pos(b, [x + 0.7, y + 0.5, z]);
    let gap = state.entities.body(a).half_width + state.entities.body(b).half_width;
    let target = [x + 1.0, y, z];
    assert_eq!(step(&mut state, &[walk(1, target)]), [(1, 2)]);
    let pos = state.entities.pos(a);
    assert!((pos[0] + gap - x - 0.7).abs() < 1e-7);
    assert_eq!(pos[1], y);
    assert!(state.entities.ground(a));
    let released = [
        ack(1, 2),
        walk(2, [x + 0.7, y + 0.5, z + 1.5]),
        walk(1, target),
    ];
    assert_eq!(step(&mut state, &released), [(1, 3)]);
    assert_eq!(state.entities.pos(a), [x + 1.0, y + 0.5, z]);
    assert!(state.entities.ground(a));
}

#[test]
fn mob_contact_tracks_player_arrival_and_departure_across_a_chunk_in_one_tick() {
    let (mut state, actor, [x, y, z]) = flat_player_fixture();
    let joins: Vec<_> = (2..=8)
        .map(|id| PlayerInput::Join {
            connection: ConnectionId(id),
            uuid: uuid::Uuid::from_u128(id.into()),
            name: format!("guest{id}"),
            permission_level: 0,
        })
        .collect();
    run_tick(&mut state, &joins);
    assert_eq!(state.players.len(), 8);
    let edge = (x / 16.0).round() * 16.0;
    let far = [edge + 48.5, y, z];
    for s in state.entities.player_slots().collect::<Vec<_>>() {
        state.entities.set_pos(s, far);
    }
    let player = state.entities.slot_of(actor).unwrap();
    let start = [edge - 0.5, y + 8.0, z];
    let mob = spawn(&mut state, "villager", start);
    let mob = state.entities.slot_of(mob).unwrap();
    let target = [edge + 0.25, start[1], z];
    let approach = |state: &TickState| {
        let mut pos = target;
        let mut velocity = [15.0, 0.0, 0.0];
        let mut impulse = [2.0, 0.0];
        crate::tick::solid_contact::limit_mob(
            state,
            mob,
            None,
            false,
            &mut pos,
            &mut velocity,
            &mut impulse,
        );
        (pos, velocity[0], impulse[0])
    };
    assert_eq!(approach(&state), (target, 15.0, 2.0));
    let near = [edge + 0.5, start[1], z];
    let aside = [edge + 8.5, start[1], z];
    state.entities.set_pos(player, aside);
    assert_eq!(approach(&state), (target, 15.0, 2.0));
    let chunk = state.entities.chunk_of(player);
    assert!(state.entities.player_chunk_is_clear(chunk, |at, width| {
        at[0] - width >= target[0] + state.entities.body(mob).half_width
    }));
    state.entities.set_pos(player, near);
    let (pos, vx, kick) = approach(&state);
    let gap = state.entities.body(player).half_width + state.entities.body(mob).half_width;
    assert!((near[0] - pos[0] - gap).abs() < 1e-7);
    assert_eq!((vx, kick), (0.0, 0.0));
    let other = state
        .entities
        .player_slots()
        .find(|&s| s != player)
        .unwrap();
    state.entities.set_pos(other, aside);
    assert_eq!(approach(&state), (pos, 0.0, 0.0));
    state.entities.set_pos(player, far);
    assert_eq!(approach(&state), (target, 15.0, 2.0));
    state.entities.set_pos(other, near);
    assert_eq!(approach(&state), (pos, 0.0, 0.0));
    state.entities.set_pos(other, far);
    assert_eq!(approach(&state), (target, 15.0, 2.0));
}

#[test]
fn incoming_mob_stops_at_player_without_repeated_impulse_and_resumes() {
    let (mut state, actor, [x, y, z]) = flat_player_fixture();
    let slot = state.entities.slot_of(actor).unwrap();
    state.day_time = 14_000;
    state.difficulty = mc_survival::Difficulty::Normal;
    let mob = spawn(&mut state, "husk", [x + 1.5, y, z]);
    let mob = state.entities.slot_of(mob).unwrap();
    state.entities.body_mut(mob).attack_cooldown = 100;
    // The melee goal itself stops within reach. A carried knockback keeps
    // travelling through that radius while the player also closes the gap.
    state.entities.set_horizontal_impulse(mob, [-8.0, 0.0]);
    let gap = state.entities.body(slot).half_width + state.entities.body(mob).half_width;
    let at = [x + 0.6, y, z];
    assert!(step(&mut state, &[walk(1, at)]).is_empty());
    let blocked = state.entities.pos(mob);
    assert!(
        (blocked[0] - at[0] - gap).abs() < 1e-7,
        "{blocked:?} vs {at:?} + {gap}"
    );
    for _ in 0..16 {
        assert!(step(&mut state, &[]).is_empty());
        assert_eq!(state.entities.pos(mob), blocked);
        assert_eq!(state.entities.pos(slot), at);
    }
    assert_eq!(state.entities.vel(mob)[0], 0.0);
    assert_eq!(state.entities.horizontal_impulse(mob), [0.0; 2]);
    assert!(step(&mut state, &[walk(1, [x - 1.0, y, z])]).is_empty());
    assert!(state.entities.pos(mob)[0] < blocked[0]);
}

#[test]
fn teleport_supersedes_a_contact_and_overlap_allows_exit_but_not_crossing() {
    let (mut state, a, b, [x, y, z]) = pair();
    let target = [x + 3.0, y, z];
    assert_eq!(step(&mut state, &[walk(1, target)]), [(1, 2)]);
    let overlap = [x + 1.8, y, z];
    let tp = command(1, format!("tp @s {} {y} {z}", overlap[0]));
    assert_eq!(
        step(&mut state, &[tp, ack(1, 2), walk(1, target)]),
        [(1, 3)]
    );
    assert_eq!(state.entities.pos(a), overlap);
    assert_eq!(step(&mut state, &[ack(1, 3), walk(1, target)]), [(1, 4)]);
    assert_eq!(state.entities.pos(a), overlap);
    assert!(step(&mut state, &[ack(1, 4), walk(1, [x, y, z])]).is_empty());
    assert_eq!(state.entities.pos(a), [x, y, z]);
    assert_eq!(state.entities.pos(b), [x + 2.0, y, z]);
}

#[test]
fn spectator_and_live_vehicle_keep_their_own_movement_authority() {
    let (mut state, a, b, [x, y, z]) = pair();
    let through = [x + 3.0, y, z];
    assert!(
        step(
            &mut state,
            &[command(2, "gamemode spectator"), walk(1, through)]
        )
        .is_empty()
    );
    assert_eq!(state.entities.pos(a), through);
    assert!(step(&mut state, &[walk(2, [x + 4.0, y, z])]).is_empty());
    assert_eq!(state.entities.pos(b), [x + 4.0, y, z]);
    let mount = spawn(&mut state, "camel", [x + 1.5, y, z]);
    let rider = state.entities.body(a).id;
    run_tick(
        &mut state,
        &[command(2, "gamemode survival"), use_entity(mount)],
    );
    let mount = state.entities.slot_of(mount).unwrap();
    assert_eq!(crate::mounts::vehicle(&state, rider), Some(mount));
    let destination = [x, y, z];
    assert!(step(&mut state, &[walk(1, through), walk(2, destination)]).is_empty());
    assert_eq!(state.entities.pos(b), destination);
    assert_ne!(state.entities.pos(a), through);
    assert_eq!(crate::mounts::vehicle(&state, rider), Some(mount));
}

#[test]
fn vertical_clearance_battle_and_team_rule_do_not_create_phantom_blockers() {
    let (mut state, a, b, [x, y, z]) = pair();
    let husk = spawn(&mut state, "husk", [x + 1.0, y, z]);
    let husk = state.entities.slot_of(husk).unwrap();
    state.entities.set_faction(husk, 1);
    let above = spawn(&mut state, "cow", [x + 1.5, y + 2.0, z]);
    let above = state.entities.slot_of(above).unwrap();
    state.entities.row_mut(above).controls.no_ai = true;
    let end = [x + 3.0, y, z];
    let inputs = [
        command(1, "team add ghost"),
        command(1, "team join ghost other"),
        command(1, "team modify ghost collisionRule never"),
        walk(1, end),
    ];
    assert!(step(&mut state, &inputs).is_empty());
    assert_eq!(state.entities.pos(a), end);
    assert_eq!(state.entities.pos(b), [x + 2.0, y, z]);
}
