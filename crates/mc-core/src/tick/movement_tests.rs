use super::{flat_player_fixture, run_tick};
use crate::boundary::{PlayerChange, PlayerInput};
use crate::effects::{ActiveEffect, EffectId};
use mc_data::{Identifier, ItemStack};
use mc_domain::ConnectionId;

fn movement(position: [f64; 3]) -> PlayerInput {
    PlayerInput::Move {
        connection: ConnectionId(1),
        position,
        yaw: 0.0,
        pitch: 0.0,
        on_ground: false,
    }
}

fn kicked(changes: &[(ConnectionId, Vec<PlayerChange>)]) -> bool {
    changes.iter().flat_map(|(_, changes)| changes).any(|change| {
        matches!(change, PlayerChange::Disconnect { reason } if reason == "Flying is not enabled on this server")
    })
}

#[test]
fn scaffolding_entry_climb_and_sneak_descent_are_accepted() {
    let (mut state, player, pos) = flat_player_fixture();
    let scaffold = state
        .registry
        .blocks
        .block(&Identifier::parse("minecraft:scaffolding").unwrap())
        .unwrap()
        .default
        .0;
    let [x, y, z] = pos.map(|v| v.floor() as i32);
    for dy in 0..7 {
        state.world.set_block(x + 1, y + dy, z, scaffold);
    }
    let slot = state.entities.slot_of(player).unwrap();
    for at in [
        [pos[0] + 0.4, pos[1], pos[2]],
        [pos[0] + 1.0, pos[1], pos[2]],
        [pos[0] + 1.0, pos[1] + 0.2, pos[2]],
        [pos[0] + 1.0, pos[1] + 1.0, pos[2]],
        [pos[0] + 1.0, pos[1] + 2.0, pos[2]],
    ] {
        let (_, changes, _) = run_tick(&mut state, &[movement(at)]);
        assert_eq!(state.entities.pos(slot), at, "scaffolding entry/ascent");
        assert!(
            !changes
                .iter()
                .flat_map(|(_, changes)| changes)
                .any(|change| matches!(change, PlayerChange::PositionCorrected { .. }))
        );
    }
    run_tick(
        &mut state,
        &[PlayerInput::Sneak {
            connection: ConnectionId(1),
            sneaking: true,
        }],
    );
    let at = [pos[0] + 1.0, pos[1] + 0.5, pos[2]];
    run_tick(&mut state, &[movement(at)]);
    assert_eq!(
        state.entities.pos(slot),
        at,
        "sneaking descends through platforms"
    );
}

#[test]
fn scaffolding_top_support_stops_falls_but_not_sneaking() {
    let (mut state, player, pos) = flat_player_fixture();
    let scaffold = state
        .registry
        .blocks
        .block(&Identifier::parse("minecraft:scaffolding").unwrap())
        .unwrap()
        .default
        .0;
    let [x, y, z] = pos.map(|v| v.floor() as i32);
    state.world.set_block(x, y, z, scaffold);
    let slot = state.entities.slot_of(player).unwrap();
    state.entities.set_pos(slot, [pos[0], pos[1] + 1.2, pos[2]]);
    run_tick(&mut state, &[movement(pos)]);
    assert_eq!(state.entities.pos(slot), [pos[0], pos[1] + 1.0, pos[2]]);
    assert!(state.entities.ground(slot));
    let teleport_id = state.players[&player]
        .awaiting_teleport
        .expect("clipped fall correction");
    run_tick(
        &mut state,
        &[PlayerInput::ConfirmTeleport {
            connection: ConnectionId(1),
            teleport_id,
        }],
    );
    run_tick(
        &mut state,
        &[PlayerInput::Sneak {
            connection: ConnectionId(1),
            sneaking: true,
        }],
    );
    run_tick(&mut state, &[movement(pos)]);
    assert_eq!(state.entities.pos(slot), pos);
}

#[test]
fn bubble_column_upward_moves_do_not_trip_airtime() {
    let (mut state, player, pos) = flat_player_fixture();
    state.max_airtime_ticks = 3;
    let column = state
        .registry
        .blocks
        .block(&Identifier::parse("minecraft:bubble_column").unwrap())
        .unwrap()
        .default
        .0;
    let [x, y, z] = pos.map(|v| v.floor() as i32);
    for dy in 0..6 {
        state.world.set_block(x, y + dy, z, column);
    }
    let slot = state.entities.slot_of(player).unwrap();
    for dy in [0.2, 0.4, 0.6, 0.8] {
        let target = [pos[0], pos[1] + dy, pos[2]];
        let (_, changes, _) = run_tick(&mut state, &[movement(target)]);
        assert_eq!(state.entities.pos(slot), target);
        assert!(
            !kicked(&changes),
            "bubble column is water, not unsupported flight"
        );
    }
}

#[test]
fn physics_landing_blocks_reduce_damage_without_trusting_ground_claims() {
    for (name, expected) in [("hay_block", 4.0), ("slime_block", 0.0), ("stone", 20.0)] {
        let (mut state, player, pos) = flat_player_fixture();
        let block = state
            .registry
            .blocks
            .block(&Identifier::parse(format!("minecraft:{name}")).unwrap())
            .unwrap()
            .default
            .0;
        state.world.set_block(
            pos[0].floor() as i32,
            pos[1].floor() as i32 - 1,
            pos[2].floor() as i32,
            block,
        );
        let slot = state.entities.slot_of(player).unwrap();
        state.entities.set_pos(slot, [pos[0], pos[1] + 0.5, pos[2]]);
        state.players.get_mut(&player).unwrap().fall_distance = 23.0;
        state.entities.row_mut(slot).protected_until = 0;
        run_tick(&mut state, &[movement([pos[0], pos[1] - 0.1, pos[2]])]);
        assert_eq!(
            state.players[&player].vitals.health,
            20.0 - expected,
            "{name}"
        );
        assert!(
            state.entities.ground(slot),
            "support, not the false client flag"
        );
    }
}

#[test]
fn pointed_dripstone_tip_landing_emits_stalagmite_damage_not_fall() {
    use crate::boundary::EntityEvent;
    use mc_survival::DamageKind;
    for (direction, thickness, waterlogged, kind) in [
        ("up", "tip", "false", Some(DamageKind::Stalagmite)),
        ("up", "tip", "true", None),
        ("down", "tip", "false", Some(DamageKind::Fall)),
        ("down", "tip", "true", Some(DamageKind::Fall)),
        ("up", "frustum", "false", Some(DamageKind::Fall)),
    ] {
        let (mut state, player, pos) = flat_player_fixture();
        let dripstone = crate::farming_tests::block(
            &state,
            "pointed_dripstone",
            &[
                ("thickness", thickness),
                ("vertical_direction", direction),
                ("waterlogged", waterlogged),
            ],
        );
        state.world.set_block(
            pos[0].floor() as i32,
            pos[1].floor() as i32,
            pos[2].floor() as i32,
            dripstone,
        );
        state.world.fold_overlay();
        assert_eq!(
            crate::mob_fall::stalagmite_at(&state, [pos[0], pos[1] + 1.0, pos[2]]),
            direction == "up" && thickness == "tip",
            "{direction} {thickness} {waterlogged}"
        );
        let slot = state.entities.slot_of(player).unwrap();
        state.entities.set_pos(slot, [pos[0], pos[1] + 4.0, pos[2]]);
        state.entities.set_ground(slot, false);
        state.entities.row_mut(slot).protected_until = 0;
        state.players.get_mut(&player).unwrap().fall_distance = 2.0;
        let (output, _, _) = run_tick(&mut state, &[movement([pos[0], pos[1] - 0.1, pos[2]])]);
        if let Some(kind) = kind {
            assert!(
                state.players[&player].vitals.health < 20.0,
                "{direction} {thickness} {waterlogged}"
            );
            assert!(
                output.changes.entity_events.iter().any(|event| matches!(
                    event, EntityEvent::Damage { entity, source_type_id, .. }
                        if *entity == player && *source_type_id == kind.type_id(false)
                )),
                "{direction} {thickness} {waterlogged}"
            );
        } else {
            assert_eq!(
                state.players[&player].vitals.health, 20.0,
                "{direction} {thickness} {waterlogged}"
            );
            assert!(!output.changes.entity_events.iter().any(|event| matches!(
                event, EntityEvent::Damage { entity, .. } if *entity == player
            )));
        }
    }
}

#[test]
fn physics_water_eye_sample_uses_pose_and_flow_height() {
    let (mut state, _, pos) = flat_player_fixture();
    let x = pos[0].floor() as i32;
    let y = pos[1].floor() as i32;
    let z = pos[2].floor() as i32;
    state
        .world
        .set_block(x, y + 1, z, state.registry.states.water);
    let feet = [pos[0], y as f64 + 0.5, pos[2]];
    let eye = |pose| {
        [
            feet[0],
            feet[1] + crate::tick::player_eye_height(pose),
            feet[2],
        ]
    };
    assert!(crate::fluids::water_at_point(&state, eye(5)));
    assert!(!crate::fluids::water_at_point(&state, eye(0)));
    state
        .world
        .set_block(x, y + 1, z, state.registry.states.water_levels[7]);
    assert!(!crate::fluids::water_at_point(&state, eye(5)));
}

#[test]
fn physics_flowing_water_cancels_landing_damage() {
    let (mut state, player, pos) = flat_player_fixture();
    let slot = state.entities.slot_of(player).unwrap();
    state.entities.set_pos(slot, [pos[0], pos[1] + 0.5, pos[2]]);
    state.players.get_mut(&player).unwrap().fall_distance = 23.0;
    state.world.set_block(
        pos[0].floor() as i32,
        pos[1].floor() as i32,
        pos[2].floor() as i32,
        state.registry.states.water_levels[3],
    );
    state.world.fold_overlay();
    state.entities.row_mut(slot).protected_until = 0;
    run_tick(&mut state, &[movement(pos)]);
    assert_eq!(state.players[&player].vitals.health, 20.0);
    assert_eq!(state.players[&player].fall_distance, 0.0);
}

#[test]
fn physics_swimming_charges_water_distance_not_land_sprint() {
    for sprinting in [false, true] {
        let (mut state, player, pos) = flat_player_fixture();
        let slot = state.entities.slot_of(player).unwrap();
        state.entities.set_ground(slot, false);
        state.players.get_mut(&player).unwrap().sprinting = sprinting;
        let target = [pos[0] + 0.2, pos[1] + 0.2, pos[2]];
        state.world.set_block(
            target[0].floor() as i32,
            target[1].floor() as i32,
            target[2].floor() as i32,
            state.registry.states.water,
        );
        let before = state.players[&player].vitals.exhaustion;
        run_tick(&mut state, &[movement(target)]);
        let added = state.players[&player].vitals.exhaustion - before;
        assert!((added - 0.002).abs() < 1e-5, "{sprinting}: {added}");
    }
}

#[test]
fn accepted_movement_exhaustion_matches_java() {
    // Each case goes through the same packet input and collision path as play.
    for (name, start_y, dx, dy, grounded, sprint, water_depth, mode, expected) in [
        ("walk", 0.0, 0.6, 0.0, true, false, 0, "", 0.0),
        ("sprint", 0.0, 0.6, 0.0, true, true, 0, "", 0.06),
        ("round_cm", 0.0, 0.604, 0.0, true, true, 0, "", 0.06),
        ("sub_half_cm", 0.0, 0.004, 0.0, true, true, 0, "", 0.0),
        ("air_sprint", 2.0, 0.6, 0.0, false, true, 0, "", 0.0),
        ("takeoff", 0.0, 0.2, 0.3, true, true, 0, "", 0.2),
        ("walk_takeoff", 0.0, 0.2, 0.3, true, false, 0, "", 0.05),
        ("landing", 0.3, 0.6, -0.3, false, true, 0, "", 0.06),
        ("shallow", 0.0, 0.6, 0.25, false, true, 1, "", 0.006),
        ("shallow_vertical", 0.0, 0.0, 0.25, false, false, 1, "", 0.0),
        ("deep", 0.0, 0.6, 0.25, false, false, 3, "", 0.0065),
        ("deep_sprint", 0.0, 0.6, 0.25, false, true, 3, "", 0.0065),
        ("bottom_jump", 0.0, 0.6, 0.25, true, true, 1, "", 0.206),
        (
            "bottom_walk_jump",
            0.0,
            0.6,
            0.25,
            true,
            false,
            1,
            "",
            0.056,
        ),
        ("rejected", 0.0, 11.0, 0.0, true, true, 0, "", 0.0),
        ("creative", 0.0, 0.6, 0.0, true, true, 0, "creative", 0.0),
        ("spectator", 0.0, 0.6, 0.0, true, true, 0, "spectator", 0.0),
    ] {
        let (mut state, player, pos) = flat_player_fixture();
        if !mode.is_empty() {
            movement_command(&mut state, &format!("gamemode {mode}"));
        }
        let slot = state.entities.slot_of(player).unwrap();
        let start = [pos[0], pos[1] + start_y, pos[2]];
        state.entities.set_pos(slot, start);
        state.entities.set_ground(slot, grounded);
        state.players.get_mut(&player).unwrap().sprinting = sprint;
        for x in 0..2 {
            for y in 0..water_depth {
                state.world.set_block(
                    pos[0].floor() as i32 + x,
                    pos[1].floor() as i32 + y,
                    pos[2].floor() as i32,
                    state.registry.states.water,
                );
            }
        }
        let target = [start[0] + dx, start[1] + dy, start[2]];
        let before = state.players[&player].vitals.exhaustion;
        let mut input = movement(target);
        if let PlayerInput::Move { on_ground, .. } = &mut input {
            *on_ground = grounded && dy == 0.0 || name == "landing";
        }
        run_tick(&mut state, &[input]);
        let actual = state.players[&player].vitals.exhaustion - before;
        let actual_pos = state.entities.pos(slot);
        let expected_pos = if name == "rejected" { start } else { target };
        assert!(
            actual_pos
                .iter()
                .zip(expected_pos)
                .all(|(a, b)| (a - b).abs() < 1e-8),
            "{name}: expected position {expected_pos:?}, got {actual_pos:?}"
        );
        assert!(
            (actual - expected).abs() < 0.00001,
            "{name}: expected {expected}, got {actual}"
        );
    }
}

#[test]
fn accepted_movement_exhaustion_uses_collision_clipped_distance() {
    let (mut state, player, pos) = flat_player_fixture();
    let slot = state.entities.slot_of(player).unwrap();
    state.entities.set_ground(slot, true);
    state.players.get_mut(&player).unwrap().sprinting = true;
    let stone = state
        .registry
        .blocks
        .block(&Identifier::parse("minecraft:stone").unwrap())
        .unwrap()
        .default
        .0;
    state.world.set_block(
        pos[0].floor() as i32 + 1,
        pos[1].floor() as i32,
        pos[2].floor() as i32,
        stone,
    );
    let before = state.players[&player].vitals.exhaustion;
    run_tick(
        &mut state,
        &[grounded_movement([pos[0] + 1.0, pos[1], pos[2]])],
    );
    let actual_pos = state.entities.pos(slot);
    let actual = state.players[&player].vitals.exhaustion - before;
    println!("clipped: exhaustion delta {actual}, position {actual_pos:?}");
    assert!((actual_pos[0] - (pos[0] + 0.2)).abs() < 1e-6);
    assert!((actual - 0.02).abs() < 1e-6);
}

#[test]
fn sprint_swim_publishes_pose_and_hull_until_water_exit() {
    let (mut state, player, [x, y, z]) = flat_player_fixture();
    let slot = state.entities.slot_of(player).unwrap();
    let (bx, by, bz) = (x.floor() as i32, y as i32, z.floor() as i32);
    let water = state.registry.states.water;
    for dx in 0..3 {
        state.world.set_block(bx + dx, by, bz, water);
    }
    state.world.set_block(bx + 1, by + 1, bz, water);
    let sprint = |sprinting| PlayerInput::Sprint {
        connection: ConnectionId(1),
        sprinting,
    };
    let (wade, _, _) = run_tick(&mut state, &[sprint(true)]);
    let view = wade.snapshot.entities.get(player).unwrap();
    assert_eq!(view.appearance.pose, 0, "sprint alone is not swimming");
    assert_eq!(view.appearance.shared_flags & 0x10, 0);

    let (swim, _, _) = run_tick(&mut state, &[movement([x + 1.0, y, z])]);
    let view = swim.snapshot.entities.get(player).unwrap();
    assert_eq!(
        view.appearance.pose, 3,
        "sprint with eyes and feet in water"
    );
    assert_eq!(view.appearance.shared_flags & 0x18, 0x18);
    assert_eq!(state.entities.body(slot).height, 0.6_f32 as f64);
    assert!(swim.changes.entities_appearance_changed.contains(&player));

    let (surface, _, _) = run_tick(&mut state, &[movement([x + 2.0, y, z])]);
    let view = surface.snapshot.entities.get(player).unwrap();
    assert_eq!(view.appearance.pose, 3, "active swim through shallow water");
    assert_ne!(view.appearance.shared_flags & 0x10, 0);

    let (dry, _, _) = run_tick(&mut state, &[movement([x + 3.0, y, z])]);
    let view = dry.snapshot.entities.get(player).unwrap();
    assert_eq!(view.appearance.pose, 0, "water exit restores standing");
    assert_eq!(view.appearance.shared_flags & 0x18, 0x08);
    assert_eq!(
        state.entities.body(slot).height,
        mc_blueprint::PLAYER_BODY.height
    );

    let (no_sprint, _, _) = run_tick(&mut state, &[sprint(false), movement([x + 1.0, y, z])]);
    let view = no_sprint.snapshot.entities.get(player).unwrap();
    assert_eq!(view.appearance.pose, 0, "deep water alone is not swimming");
    assert_eq!(view.appearance.shared_flags & 0x18, 0);
}

fn begin_deep_sprint_swim(
    state: &mut super::TickState,
    player: mc_domain::EntityId,
    [x, y, z]: [f64; 3],
) {
    let (bx, by, bz) = (x.floor() as i32, y as i32, z.floor() as i32);
    for dy in 0..2 {
        state
            .world
            .set_block(bx, by + dy, bz, state.registry.states.water);
    }
    let (result, _, _) = run_tick(
        state,
        &[PlayerInput::Sprint {
            connection: ConnectionId(1),
            sprinting: true,
        }],
    );
    let pose = result
        .snapshot
        .entities
        .get(player)
        .unwrap()
        .appearance
        .pose;
    assert_eq!(pose, 3, "fixture: survival starts swimming in deep water");
}

fn movement_command(state: &mut super::TickState, command: &str) {
    run_tick(
        state,
        &[PlayerInput::Command {
            connection: ConnectionId(1),
            command: command.into(),
            permission_level: 2,
        }],
    );
}

#[test]
fn spectator_leaves_swimming_pose_beneath_a_low_roof() {
    let (mut state, player, [x, y, z]) = flat_player_fixture();
    begin_deep_sprint_swim(&mut state, player, [x, y, z]);
    let shelter = [x + 1.0, y, z];
    let [bx, by, bz] = shelter.map(|v| v.floor() as i32);
    let stone = state
        .registry
        .blocks
        .block(&Identifier::parse("minecraft:stone").unwrap())
        .unwrap()
        .default
        .0;
    state
        .world
        .set_block(bx, by, bz, state.registry.states.water);
    state.world.set_block(bx, by + 1, bz, stone);
    let (swim, _, _) = run_tick(&mut state, &[movement(shelter)]);
    let view = swim.snapshot.entities.get(player).unwrap();
    assert_eq!(view.position, shelter);
    assert_eq!(
        view.appearance.pose, 3,
        "fixture: swimmer is beneath the roof"
    );

    movement_command(&mut state, "gamemode spectator");
    let (transition, _, _) = run_tick(&mut state, &[]);
    let view = transition.snapshot.entities.get(player).unwrap();
    assert!(
        state.players[&player].spectator(),
        "gamemode command must succeed"
    );
    assert_eq!(view.position, shelter, "still beneath the same roof");
    assert_eq!(
        view.appearance.pose, 0,
        "spectator stands without a collision fit"
    );
    assert_eq!(view.appearance.shared_flags & 0x10, 0);
    assert_eq!(
        state
            .entities
            .body(state.entities.slot_of(player).unwrap())
            .height,
        mc_blueprint::PLAYER_BODY.height
    );
}

#[test]
fn creative_flight_blocks_swimming_only_while_admitted_and_active() {
    let (mut state, player, pos) = flat_player_fixture();
    begin_deep_sprint_swim(&mut state, player, pos);
    let flight = |flying| PlayerInput::SetCreativeFlight {
        connection: ConnectionId(1),
        flying,
    };
    let (survival, _, _) = run_tick(&mut state, &[flight(true)]);
    assert_eq!(
        survival
            .snapshot
            .entities
            .get(player)
            .unwrap()
            .appearance
            .pose,
        3,
        "a survival flight request must not change the swim pose"
    );
    movement_command(&mut state, "gamemode creative");
    let (walking, _, _) = run_tick(&mut state, &[]);
    assert!(state.players[&player].creative());
    assert_eq!(
        walking
            .snapshot
            .entities
            .get(player)
            .unwrap()
            .appearance
            .pose,
        3,
        "creative without active flight still swims"
    );
    let (flying, _, _) = run_tick(&mut state, &[flight(true)]);
    let view = flying.snapshot.entities.get(player).unwrap();
    assert_eq!(
        view.appearance.pose, 0,
        "active creative flight is not swimming"
    );
    assert_eq!(view.appearance.shared_flags & 0x18, 0x08);

    let (walking_again, _, _) = run_tick(&mut state, &[flight(false)]);
    let view = walking_again.snapshot.entities.get(player).unwrap();
    assert_eq!(
        view.appearance.pose, 3,
        "toggling flight off restores submerged sprint swimming"
    );
    assert_eq!(view.appearance.shared_flags & 0x18, 0x18);

    run_tick(&mut state, &[flight(true)]);
    movement_command(&mut state, "gamemode survival");
    movement_command(&mut state, "gamemode creative");
    let (reentered_creative, _, _) = run_tick(&mut state, &[]);
    assert_eq!(
        reentered_creative
            .snapshot
            .entities
            .get(player)
            .unwrap()
            .appearance
            .pose,
        3,
        "a mode change revokes the previous creative flight"
    );
}

#[test]
fn dry_respawn_publishes_standing_without_the_previous_lifes_sprint() {
    for immediate in [false, true] {
        let (mut state, player, pos) = flat_player_fixture();
        begin_deep_sprint_swim(&mut state, player, pos);
        state
            .gamerules
            .insert("immediate_respawn".into(), immediate.to_string());
        let killed = run_tick(
            &mut state,
            &[PlayerInput::Command {
                connection: ConnectionId(1),
                command: "kill @s".into(),
                permission_level: 2,
            }],
        );
        let (respawned, drains, _) = if immediate {
            killed
        } else {
            assert!(state.players[&player].vitals.is_dead());
            run_tick(
                &mut state,
                &[PlayerInput::Respawn {
                    connection: ConnectionId(1),
                }],
            )
        };
        assert!(
            drains
                .iter()
                .flat_map(|(_, changes)| changes)
                .any(|change| { matches!(change, PlayerChange::Respawned { .. }) })
        );
        let view = respawned.snapshot.entities.get(player).unwrap();
        assert_eq!(view.appearance.health, 20.0);
        assert_eq!(
            view.appearance.shared_flags & 0x18,
            0,
            "first respawn image must not inherit sprint/swim, immediate={immediate}"
        );
        assert_eq!(view.appearance.pose, 0);
        assert_eq!(
            state
                .entities
                .body(state.entities.slot_of(player).unwrap())
                .height,
            mc_blueprint::PLAYER_BODY.height
        );

        let (running, _, _) = run_tick(
            &mut state,
            &[PlayerInput::Sprint {
                connection: ConnectionId(1),
                sprinting: true,
            }],
        );
        assert_eq!(
            running
                .snapshot
                .entities
                .get(player)
                .unwrap()
                .appearance
                .shared_flags
                & 0x08,
            0x08,
            "the new life can start sprinting again"
        );
    }
}

#[test]
fn creative_flight_resets_when_respawn_reissues_abilities() {
    let (mut state, player, _) = flat_player_fixture();
    movement_command(&mut state, "gamemode creative");
    run_tick(
        &mut state,
        &[PlayerInput::SetCreativeFlight {
            connection: ConnectionId(1),
            flying: true,
        }],
    );
    assert!(state.players[&player].creative_flying);
    movement_command(&mut state, "kill @s");
    assert!(state.players[&player].vitals.is_dead());
    let (_, drains, _) = run_tick(
        &mut state,
        &[PlayerInput::Respawn {
            connection: ConnectionId(1),
        }],
    );
    assert!(
        drains
            .iter()
            .flat_map(|(_, changes)| changes)
            .any(|change| { matches!(change, PlayerChange::Respawned { game_mode: 1, .. }) })
    );
    assert!(!state.players[&player].creative_flying);
}

#[test]
fn unsupported_non_descending_airtime_corrects_then_kicks() {
    let (mut state, player, pos) = flat_player_fixture();
    state.max_airtime_ticks = 3;
    let mut changes = Vec::new();
    for y in [pos[1] + 0.25, pos[1] + 0.5, pos[1] + 0.75] {
        let (_, drained, _) = run_tick(&mut state, &[movement([pos[0], y, pos[2]])]);
        changes.extend(drained);
    }
    let slot = state.entities.slot_of(player).unwrap();
    assert_eq!(
        state.entities.pos(slot),
        pos,
        "set back to the supported position"
    );
    assert!(kicked(&changes), "sustained hover is kicked");
    assert!(changes.iter().flat_map(|(_, changes)| changes).any(
        |change| matches!(change, PlayerChange::PositionCorrected { position, .. } if *position == pos)
    ));
}

#[test]
fn ordinary_jump_and_fall_do_not_accumulate_to_a_kick() {
    let (mut state, _, pos) = flat_player_fixture();
    let mut changes = Vec::new();
    for y in [
        pos[1] + 0.25,
        pos[1] + 0.5,
        pos[1] + 0.75,
        pos[1] + 0.5,
        pos[1] + 0.25,
        pos[1],
    ] {
        let (_, drained, _) = run_tick(&mut state, &[movement([pos[0], y, pos[2]])]);
        changes.extend(drained);
    }
    assert!(!kicked(&changes));
}

fn grounded_movement(position: [f64; 3]) -> PlayerInput {
    PlayerInput::Move {
        connection: ConnectionId(1),
        position,
        yaw: 0.0,
        pitch: 0.0,
        on_ground: true,
    }
}

/// Client-integrated jump (vanilla gravity/drag): up 1.25 blocks, then down
/// until the client's own collision stops it exactly on the floor.
fn jump_positions(ground: f64) -> Vec<([f64; 3], bool)> {
    let mut y = ground;
    let mut velocity: f64 = 0.42;
    let mut moves = Vec::new();
    loop {
        y += velocity;
        velocity = (velocity - 0.08) * 0.98;
        let landed = y <= ground;
        if landed {
            y = ground;
        }
        moves.push((y, landed));
        if landed {
            return moves.into_iter().map(|(y, g)| ([0.0, y, 0.0], g)).collect();
        }
    }
}

#[test]
fn consecutive_jumps_on_flat_ground_deal_no_fall_damage() {
    let (mut state, player, pos) = flat_player_fixture();
    state.max_airtime_ticks = 1000;
    let slot = state.entities.slot_of(player).unwrap();
    state.entities.row_mut(slot).protected_until = 0;
    for jump in 0..5 {
        for (offset, landed) in jump_positions(pos[1]) {
            let at = [pos[0], offset[1], pos[2]];
            let input = if landed {
                grounded_movement(at)
            } else {
                movement(at)
            };
            let (_, changes, _) = run_tick(&mut state, &[input]);
            assert!(!kicked(&changes), "jump {jump}");
        }
        assert_eq!(state.players[&player].vitals.health, 20.0, "jump {jump}");
        assert_eq!(state.players[&player].fall_distance, 0.0, "jump {jump}");
        assert!(state.entities.ground(slot), "jump {jump} lands grounded");
    }
}

#[test]
fn four_block_fall_landing_exactly_on_the_floor_still_damages() {
    let (mut state, player, pos) = flat_player_fixture();
    state.max_airtime_ticks = 1000;
    let slot = state.entities.slot_of(player).unwrap();
    state.entities.row_mut(slot).protected_until = 0;
    state.entities.set_pos(slot, [pos[0], pos[1] + 4.0, pos[2]]);
    state.entities.set_ground(slot, false);
    let (out, _, _) = run_tick(&mut state, &[grounded_movement(pos)]);
    assert_eq!(state.players[&player].vitals.health, 19.0);
    assert_eq!(state.players[&player].fall_distance, 0.0);
    assert!(
        out.changes
            .entity_events
            .contains(&crate::boundary::EntityEvent::Damage {
                entity: player,
                source_type_id: mc_survival::damage_type_id("minecraft:fall"),
                cause: None,
                direct: None,
                source_position: None,
            })
    );
}

#[test]
fn airborne_rise_discards_the_previous_descent_but_level_travel_does_not() {
    let (mut state, player, [x, y, z]) = flat_player_fixture();
    let slot = state.entities.slot_of(player).unwrap();
    state.entities.row_mut(slot).protected_until = 0;
    state.entities.set_pos(slot, [x, y + 6.0, z]);
    state.entities.set_ground(slot, false);
    for at in [
        [x, y + 4.0, z],
        [x, y + 5.0, z],
        [x, y + 2.0, z],
        [x + 0.25, y + 2.0, z],
    ] {
        run_tick(&mut state, &[movement(at)]);
        assert_eq!(state.entities.pos(slot), at, "airborne move was accepted");
        assert!(!state.entities.ground(slot));
    }
    run_tick(&mut state, &[grounded_movement([x + 0.25, y, z])]);
    assert_eq!(
        state.players[&player].vitals.health, 18.0,
        "only the five blocks after the rise count toward the landing"
    );
}

#[test]
fn fractional_drop_charges_only_whole_points_above_safe_distance() {
    for (height, health) in [(3.5, 20.0), (4.5, 19.0), (6.0, 17.0)] {
        let (mut state, player, [x, y, z]) = flat_player_fixture();
        let slot = state.entities.slot_of(player).unwrap();
        state.entities.row_mut(slot).protected_until = 0;
        state.entities.set_pos(slot, [x, y + height, z]);
        state.entities.set_ground(slot, false);
        run_tick(&mut state, &[grounded_movement([x, y, z])]);
        assert!(state.entities.ground(slot));
        assert_eq!(
            state.players[&player].vitals.health, health,
            "{height}-block fall"
        );
    }
}

#[test]
fn bed_landing_halves_distance_before_the_safe_fall_threshold() {
    for (height, health) in [(6.0, 20.0), (8.0, 19.0)] {
        let (mut state, player, [x, y, z]) = flat_player_fixture();
        for (offset, part) in [(0, "foot"), (1, "head")] {
            let bed = crate::farming_tests::block(
                &state,
                "red_bed",
                &[("facing", "south"), ("occupied", "false"), ("part", part)],
            );
            state
                .world
                .set_block(x.floor() as i32, y as i32, z.floor() as i32 + offset, bed);
        }
        let slot = state.entities.slot_of(player).unwrap();
        let top = y + 9.0 / 16.0;
        state.entities.row_mut(slot).protected_until = 0;
        state.entities.set_pos(slot, [x, top + height, z]);
        state.entities.set_ground(slot, false);
        run_tick(&mut state, &[grounded_movement([x, top, z])]);
        assert!(state.entities.ground(slot), "landed on the bed");
        assert_eq!(state.entities.pos(slot), [x, top, z]);
        assert_eq!(
            state.players[&player].vitals.health, health,
            "{height}-block fall onto the bed"
        );
    }
}

#[test]
fn edge_landing_splits_a_descent_only_when_the_sweep_touches_the_ledge() {
    for (height_above_ledge, expected_health) in [(0.0, 20.0), (0.125, 19.0)] {
        let (mut state, player, [x, y, z]) = flat_player_fixture();
        let slot = state.entities.slot_of(player).unwrap();
        state.entities.row_mut(slot).protected_until = 0;
        let [bx, by, bz] = [x, y, z].map(|coord| coord.floor() as i32);
        let stone = state.world.block_at(bx, by - 1, bz).unwrap();
        state.world.set_block(bx, by + 1, bz, stone);
        state.world.fold_overlay();
        state.entities.set_pos(slot, [x, y + 4.0, z + 0.35]);
        state.entities.set_ground(slot, false);

        run_tick(&mut state, &[movement([x, y + 2.35, z + 0.60])]);
        let edge = [x, y + 2.0 + height_above_ledge, z + 0.85];
        run_tick(&mut state, &[grounded_movement(edge)]);
        assert_eq!(state.entities.pos(slot), edge, "edge crossing is accepted");
        run_tick(&mut state, &[grounded_movement([x, y, z + 1.10])]);
        assert_eq!(
            state.players[&player].vitals.health, expected_health,
            "touching an edge splits the fall, but a ground claim above it does not"
        );
    }
}

#[test]
fn permitted_airborne_states_do_not_trip_airtime() {
    for kind in [
        "water",
        "ladder",
        "elytra",
        "levitation",
        "slow_falling",
        "knockback",
        "slime",
        "solid_floor",
        "edge_support",
        "boat",
    ] {
        let (mut state, player, pos) = flat_player_fixture();
        state.max_airtime_ticks = 1;
        let slot = state.entities.slot_of(player).unwrap();
        match kind {
            "water" => state.world.set_block(
                pos[0].floor() as i32,
                pos[1].floor() as i32,
                pos[2].floor() as i32,
                state.registry.states.water,
            ),
            "ladder" => {
                let ladder = state
                    .registry
                    .blocks
                    .block(&Identifier::parse("minecraft:ladder").unwrap())
                    .unwrap()
                    .default
                    .0;
                state.world.set_block(
                    pos[0].floor() as i32,
                    pos[1].floor() as i32,
                    pos[2].floor() as i32,
                    ladder,
                );
            }
            "elytra" => {
                let elytra = state
                    .registry
                    .items
                    .id_of(&Identifier::parse("minecraft:elytra").unwrap())
                    .unwrap();
                state.players.get_mut(&player).unwrap().inventory.slots[38] =
                    ItemStack::new(elytra, 1);
                state.players.get_mut(&player).unwrap().fall_flying = true;
                state.entities.set_ground(slot, false);
            }
            "levitation" => {
                state
                    .players
                    .get_mut(&player)
                    .unwrap()
                    .give_effect(ActiveEffect::new(EffectId::Levitation, 20, 0));
            }
            "slow_falling" => {
                state
                    .players
                    .get_mut(&player)
                    .unwrap()
                    .give_effect(ActiveEffect::new(EffectId::SlowFalling, 20, 0));
            }
            "knockback" => state.entities.set_vel(slot, [0.0, 0.5, 0.0]),
            "slime" => {
                let slime = state
                    .registry
                    .blocks
                    .block(&Identifier::parse("minecraft:slime_block").unwrap())
                    .unwrap()
                    .default
                    .0;
                state.world.set_block(
                    pos[0].floor() as i32,
                    pos[1].floor() as i32 - 1,
                    pos[2].floor() as i32,
                    slime,
                );
            }
            "solid_floor" => {}
            "edge_support" => {
                let x = pos[0].floor() as i32;
                let y = pos[1].floor() as i32 - 1;
                let z = pos[2].floor() as i32;
                let obsidian = state
                    .registry
                    .blocks
                    .block(&Identifier::parse("minecraft:obsidian").unwrap())
                    .unwrap()
                    .default
                    .0;
                state.world.set_block(x, y, z, state.registry.states.air);
                state.world.set_block(x - 1, y, z, obsidian);
            }
            "boat" => {
                let uuid = state.entities.row(slot).uuid;
                let row = state.entities.row_mut(slot);
                row.entity_life.mount.vehicle = Some(player);
                row.entity_life.mount.riders = vec![uuid];
            }
            _ => unreachable!(),
        }
        state.world.fold_overlay();
        state.entities.set_ground(slot, false);
        let y = if matches!(kind, "slime" | "solid_floor" | "edge_support") {
            pos[1]
        } else {
            pos[1] + 0.25
        };
        let x = if kind == "edge_support" {
            pos[0].floor() + 0.1
        } else {
            pos[0]
        };
        let (_, changes, _) = run_tick(&mut state, &[movement([x, y, pos[2]])]);
        assert!(!kicked(&changes), "{kind}");
    }
}

#[test]
fn gliding_firework_use_boosts_flight_speed() {
    // ELYTRA-FIREWORK-BOOST through the item-use path: using a firework
    // while gliding must increase flight speed (vanilla boost).
    let (mut state, player, _pos) = flat_player_fixture();
    let slot = state.entities.slot_of(player).unwrap();
    let elytra = state
        .registry
        .items
        .id_of(&Identifier::parse("minecraft:elytra").unwrap())
        .unwrap();
    state.players.get_mut(&player).unwrap().inventory.slots[38] = ItemStack::new(elytra, 1);
    state.players.get_mut(&player).unwrap().fall_flying = true;
    state.entities.set_ground(slot, false);
    let rocket = state
        .registry
        .items
        .id_of(&Identifier::parse("minecraft:firework_rocket").unwrap())
        .unwrap();
    state.players.get_mut(&player).unwrap().inventory.slots[0] = ItemStack::new(rocket, 1);
    state.players.get_mut(&player).unwrap().inventory.selected = 0;
    run_tick(
        &mut state,
        &[PlayerInput::UseItem {
            connection: ConnectionId(1),
            hand: mc_domain::Hand::Main,
            yaw: 0.0,
            pitch: 0.0,
            sequence: 1,
        }],
    );
    for _ in 0..10 {
        run_tick(&mut state, &[]);
    }
    let vel = state.entities.vel(slot);
    let speed = (vel[0] * vel[0] + vel[2] * vel[2]).sqrt();
    assert!(
        speed > 0.5,
        "firework boost while gliding must raise flight speed, got {speed}"
    );
}
