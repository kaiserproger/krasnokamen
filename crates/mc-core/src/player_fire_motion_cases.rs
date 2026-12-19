use super::*;
use crate::effects::{ActiveEffect, EffectId};

fn command(command: &str) -> PlayerInput {
    PlayerInput::Command {
        connection: OWNER,
        command: command.into(),
        permission_level: 4,
    }
}

#[test]
fn protected_resistant_and_disabled_fire_never_arm_the_next_publication() {
    let (mut state, player, pos) = fixture();
    let slot = state.entities.slot_of(player).unwrap();
    place(&mut state, pos, "fire", &[]);
    state.entities.row_mut(slot).protected_until = state.tick + 2;
    assert_eq!(step(&mut state, player, &[], false), None);
    assert_eq!(step(&mut state, player, &[], false), None);
    state.gamerules.insert("fire_damage".into(), "false".into());
    assert_eq!(step(&mut state, player, &[], false), None);
    state.gamerules.insert("fire_damage".into(), "true".into());
    state
        .players
        .get_mut(&player)
        .unwrap()
        .give_effect(ActiveEffect::new(EffectId::FireResistance, 20, 0));
    assert_eq!(step(&mut state, player, &[], false), None);
    place(&mut state, pos, "air", &[]);
    assert_eq!(step(&mut state, player, &[], false), None);
    assert_eq!(state.players[&player].vitals.health, 20.0);
}

#[test]
fn fresh_cactus_and_lava_publish_contact_travel_not_the_next_dry_step() {
    for (name, expected, hp) in [("cactus", STANDING, 19.0), ("lava", -0.02, 16.0)] {
        let (mut state, player, [x, y, z]) = fixture();
        let slot = state.entities.slot_of(player).unwrap();
        let face = [x, y, z + 1.0];
        if name == "cactus" {
            place(&mut state, [x, y - 1.0, z + 1.0], "sand", &[]);
            place(&mut state, face, name, &[]);
        } else {
            place(&mut state, face, name, &[("level", "0")]);
        }
        for t in 0..12 {
            let dz = if t == 11 { 0.0 } else { 0.25 };
            let motion = step(&mut state, player, &[movement([x, y, z + dz], true)], false);
            assert_eq!(state.entities.pos(slot), [x, y, z + dz]);
            assert_eq!(state.entities.vel(slot), [0.0; 3]);
            assert_eq!(
                state.players[&player].vitals.health,
                if t < 10 { hp } else { 2.0 * hp - 20.0 }
            );
            if matches!(t, 1 | 11) {
                expect_y(motion, expected);
            } else {
                assert_eq!(motion, None, "{name} tick {t}");
            }
        }
    }
}

#[test]
fn starvation_reports_passive_motion_but_drowning_has_no_impact() {
    let (mut state, player, _) = fixture();
    state.difficulty = mc_survival::Difficulty::Normal;
    let vitals = &mut state.players.get_mut(&player).unwrap().vitals;
    vitals.food = 0;
    vitals.saturation = 0.0;
    for _ in 0..80 {
        assert_eq!(step(&mut state, player, &[], false), None);
    }
    assert_eq!(state.players[&player].vitals.health, 19.0);
    expect_y(step(&mut state, player, &[], false), STANDING);
    assert_eq!(step(&mut state, player, &[], false), None);
    let (mut state, player, _) = fixture();
    assert_eq!(step(&mut state, player, &[], false), None);
    assert_eq!(
        step(
            &mut state,
            player,
            &[command("damage @s 1 minecraft:drown")],
            false
        ),
        None
    );
    assert_eq!(state.players[&player].vitals.health, 19.0);
    assert_eq!(step(&mut state, player, &[], false), None);
}

#[test]
fn hazard_contacts_and_dry_starvation_defer_owner_motion_once() {
    for name in ["magma", "berries", "campfire", "mixed_fire"] {
        let (mut state, player, [x, y, z]) = fixture();
        let slot = state.entities.slot_of(player).unwrap();
        let at = match name {
            "magma" => {
                place(&mut state, [x, y - 1.0, z], "magma_block", &[]);
                [x, y, z]
            }
            "berries" => {
                place(&mut state, [x, y, z], "sweet_berry_bush", &[("age", "3")]);
                [x + 0.01, y, z]
            }
            "campfire" => {
                state.entities.set_pos(slot, [x, y + 0.4375, z]);
                place(&mut state, [x, y, z], "campfire", &[("lit", "true")]);
                [x, y + 0.4375, z]
            }
            _ => {
                state.entities.set_pos(slot, [x, y + 0.4375, z + 0.5]);
                place(&mut state, [x, y, z], "fire", &[]);
                place(&mut state, [x, y, z + 1.0], "campfire", &[("lit", "true")]);
                [x, y + 0.4375, z + 0.5]
            }
        };
        for t in 0..12 {
            let moved = if name == "berries" {
                [at[0] + 0.001 * f64::from(t), at[1], at[2]]
            } else {
                at
            };
            let motion = step(&mut state, player, &[movement(moved, true)], false);
            assert_eq!(state.entities.vel(slot), [0.0; 3], "{name} tick {t}");
            assert_eq!(
                state.players[&player].vitals.health,
                if t < 10 { 19.0 } else { 18.0 },
                "{name} tick {t}"
            );
            if matches!(t, 1 | 11) {
                expect_y(motion, STANDING);
            } else {
                assert_eq!(motion, None, "{name} tick {t}");
            }
        }
    }

    // Leaving the cactus on the publication tick keeps the hit's motion.
    let (mut state, player, [x, y, z]) = fixture();
    place(&mut state, [x, y - 1.0, z + 1.0], "sand", &[]);
    place(&mut state, [x, y, z + 1.0], "cactus", &[]);
    assert_eq!(
        step(
            &mut state,
            player,
            &[movement([x, y, z + 0.25], true)],
            false
        ),
        None
    );
    assert_eq!(state.players[&player].vitals.health, 19.0);
    let withdrawal = step(&mut state, player, &[movement([x, y, z], true)], false);
    expect_y(withdrawal, STANDING);
    assert_eq!(state.players[&player].vitals.health, 19.0);
    assert_eq!(step(&mut state, player, &[], false), None);

    // Dry starvation publishes health on the hit tick and motion on the next.
    let (mut state, player, _) = fixture();
    state.difficulty = mc_survival::Difficulty::Normal;
    let vitals = &mut state.players.get_mut(&player).unwrap().vitals;
    vitals.food = 0;
    vitals.saturation = 0.0;
    for _ in 0..80 {
        assert_eq!(step(&mut state, player, &[], false), None);
    }
    assert_eq!(state.players[&player].vitals.health, 19.0);
    expect_y(step(&mut state, player, &[], false), STANDING);
    assert_eq!(step(&mut state, player, &[], false), None);
}

#[test]
fn stronger_hit_in_window_changes_hp_without_another_motion() {
    let (mut state, player, pos) = fixture();
    place(&mut state, pos, "fire", &[]);
    assert_eq!(step(&mut state, player, &[], true), None);
    place(&mut state, pos, "air", &[]);
    let velocity = step(&mut state, player, &[command("damage @s 3 in_fire")], false);
    assert_eq!(state.players[&player].vitals.health, 17.0);
    expect_y(velocity, STANDING);
    assert_eq!(step(&mut state, player, &[], false), None);
}

#[test]
fn accepted_jump_uses_ground_launch_and_not_the_rise_or_next_landing() {
    let (mut state, player, [x, y, z]) = fixture();
    place(&mut state, [x, y, z], "fire", &[]);
    let jump = movement([x, y + 0.41999998688697815, z], false);
    assert_eq!(step(&mut state, player, &[jump], true), None);
    let motion = step(&mut state, player, &[movement([x, y, z], true)], false);
    expect_y(motion, (0.41999998688697815 - 0.08) * f64::from(0.98f32));
    assert_eq!(state.players[&player].fall_distance, 0.0);
}

#[test]
fn air_effects_continue_from_the_last_server_velocity() {
    for effect in [EffectId::SlowFalling, EffectId::Levitation] {
        let (mut state, player, [x, y, z]) = fixture();
        assert_eq!(step(&mut state, player, &[], false), None);
        state
            .players
            .get_mut(&player)
            .unwrap()
            .give_effect(ActiveEffect::new(effect, 20, 0));
        place(&mut state, [x, y - 1.0, z], "fire", &[]);
        let falling = movement([x, y + STANDING, z], false);
        assert_eq!(step(&mut state, player, &[falling], true), None);
        let expected = if effect == EffectId::SlowFalling {
            STANDING - 0.01
        } else {
            STANDING + (0.05 - STANDING) * 0.2
        };
        expect_y(
            step(&mut state, player, &[], false),
            expected * f64::from(0.98f32),
        );
    }
}

#[test]
fn fire_after_leaving_water_uses_new_support_and_not_a_submerged_fall() {
    let (mut state, player, [x, y, z]) = fixture();
    place(&mut state, [x, y, z], "water", &[("level", "0")]);
    assert_eq!(step(&mut state, player, &[], false), None);
    place(&mut state, [x + 1.0, y, z], "fire", &[]);
    assert_eq!(
        step(&mut state, player, &[movement([x + 1.0, y, z], true)], true),
        None
    );
    assert_eq!(state.players[&player].vitals.health, 19.0);
    expect_y(step(&mut state, player, &[], false), STANDING);
}

#[test]
fn rejected_displacement_and_explicit_teleport_fence_pending_motion_through_ack() {
    for teleported in [false, true] {
        let (mut state, player, [x, y, z]) = fixture();
        let slot = state.entities.slot_of(player).unwrap();
        place(&mut state, [x, y, z], "fire", &[]);
        assert_eq!(step(&mut state, player, &[], true), None);
        let input = if teleported {
            command("tp @s ~2 ~ ~")
        } else {
            movement([x + 50.0, y, z], true)
        };
        assert_eq!(step(&mut state, player, &[input], false), None);
        assert_eq!(
            state.entities.pos(slot),
            [if teleported { x + 2.0 } else { x }, y, z]
        );
        let teleport_id = state.players[&player]
            .awaiting_teleport
            .expect("authoritative sync");
        let ack = PlayerInput::ConfirmTeleport {
            connection: OWNER,
            teleport_id,
        };
        assert_eq!(step(&mut state, player, &[ack], false), None);
        assert_eq!(state.players[&player].awaiting_teleport, None);
        assert_eq!(step(&mut state, player, &[], false), None);
    }
}

#[test]
fn lethal_fire_does_not_deliver_velocity_to_the_new_life() {
    let (mut state, player, pos) = fixture();
    state.players.get_mut(&player).unwrap().vitals.health = 1.0;
    place(&mut state, pos, "fire", &[]);
    assert_eq!(step(&mut state, player, &[], true), None);
    assert!(state.players[&player].vitals.is_dead());
    assert!(crate::tick::respawn_player(
        &mut state,
        OWNER,
        &mut Default::default()
    ));
    let teleport_id = state.players[&player].awaiting_teleport.unwrap();
    let ack = PlayerInput::ConfirmTeleport {
        connection: OWNER,
        teleport_id,
    };
    assert_eq!(step(&mut state, player, &[ack], false), None);
    assert_eq!(state.players[&player].vitals.health, 20.0);
}

#[test]
fn midair_sync_does_not_invent_a_standing_speed() {
    let (mut state, player, [x, y, z]) = fixture();
    let slot = state.entities.slot_of(player).unwrap();
    let position = [x, y + 2.0, z];
    assert_eq!(
        step(&mut state, player, &[command("tp @s ~ ~2 ~")], false),
        None
    );
    assert_eq!(state.entities.pos(slot), position);
    let teleport_id = state.players[&player].awaiting_teleport.unwrap();
    let ack = PlayerInput::ConfirmTeleport {
        connection: OWNER,
        teleport_id,
    };
    place(&mut state, position, "fire", &[]);
    assert_eq!(
        step(
            &mut state,
            player,
            &[ack, movement([x, y + 1.8, z], false)],
            true
        ),
        None
    );
    assert!(!state.entities.ground(slot));
    assert_eq!(state.players[&player].vitals.health, 19.0);
    assert_eq!(step(&mut state, player, &[], false), None);
}

#[test]
fn combat_push_supersedes_pending_fire_instead_of_being_zeroed_by_it() {
    let (mut state, player, [x, y, z]) = fixture();
    let slot = state.entities.slot_of(player).unwrap();
    place(&mut state, [x, y, z], "fire", &[]);
    assert_eq!(step(&mut state, player, &[], true), None);
    let position = [x + 2.0, y, z];
    let attacker = state.spawn_mob(
        state.registry.entity_type_id("minecraft:pig").unwrap(),
        position,
        10.0,
    );
    state.commit_hit_knockback(
        slot,
        crate::intent::DamageSource::Melee {
            attacker,
            position,
            yaw: 0.0,
            bonus_knockback: 0.0,
            sweep: false,
            fire_ticks: 0,
            bane_ticks: 0,
        },
        mc_survival::combat::HIT_KNOCKBACK,
    );
    assert_eq!(step(&mut state, player, &[], false), Some([-8.0, 8.0, 0.0]));
    assert_eq!(step(&mut state, player, &[], false), None);
}
