use super::*;
use crate::boundary::{BlockPos, ChunkPos, PlayerInput};
use crate::crafter::tests::block;
use crate::hostile::{refresh_targets, retaliate};
use mc_domain::ConnectionId;

pub(super) fn nether() -> (TickState, EntityId) {
    let (mut state, player) = fixture(None);
    state.dimension = crate::dimensions::Dimension::Nether;
    state.difficulty = mc_survival::Difficulty::Normal;
    state.gamerules.insert("spawn_mobs".into(), "false".into());
    let slot = state.entities.slot_of(player).unwrap();
    state.entities.row_mut(slot).protected_until = 0;
    (state, player)
}

fn target(state: &TickState, id: EntityId) -> Option<EntityId> {
    state.hostile.targets.get(&id).map(|chase| chase.id)
}

fn strike(state: &mut TickState, victim: EntityId) {
    let before = row(state, victim).health;
    run_tick(
        state,
        &[PlayerInput::Attack {
            connection: ConnectionId(1),
            target: victim,
        }],
    );
    assert!(
        state
            .entities
            .slot_of(victim)
            .is_none_or(|s| state.entities.row(s).health < before)
    );
}

fn decide(state: &mut TickState, elapsed: u64) {
    state.tick += elapsed;
    state.world.refresh_active_clock(state.tick);
    refresh_targets(state);
}

#[test]
fn gold_armored_player_hit_does_not_send_adult_piglin_fleeing() {
    let (mut state, player) = nether();
    boots(&mut state, player);
    let piglin = spawn(&mut state, "piglin", [8.5, 201.0, 8.5]);
    let piglin_slot = state.entities.slot_of(piglin).unwrap();
    let player_slot = state.entities.slot_of(player).unwrap();
    let health = state.players[&player].vitals.health;
    strike(&mut state, piglin);
    assert_eq!(target(&state, piglin), Some(player));
    let mut max_distance: f64 = 0.0;
    let mut first_hit = None;
    for tick in 1..=100 {
        run_tick(&mut state, &[]);
        let p = state.entities.pos(player_slot);
        let q = state.entities.pos(piglin_slot);
        let distance = ((p[0] - q[0]).powi(2) + (p[2] - q[2]).powi(2)).sqrt();
        max_distance = max_distance.max(distance);
        if state.players[&player].vitals.health < health {
            first_hit = Some(tick);
            break;
        }
    }
    assert!(max_distance < 5.5, "piglin fled: {max_distance:.4}");
    assert!(
        first_hit.is_some_and(|tick| tick <= 48),
        "retaliation: {first_hit:?}"
    );
}

#[test]
fn bare_approach_pursues_then_gold_stops_an_existing_chase_until_removed() {
    let (mut state, player) = nether();
    let piglin = spawn(&mut state, "piglin", [8.5, 201.0, 4.5]);
    let slot = state.entities.slot_of(piglin).unwrap();
    let health = state.players[&player].vitals.health;
    for _ in 0..8 {
        run_tick(&mut state, &[]);
    }
    assert_eq!(target(&state, piglin), Some(player));
    assert!(state.entities.pos(slot)[2] > 4.5, "must actually approach");
    for (index, item) in [
        (36, "golden_boots"),
        (37, "golden_leggings"),
        (38, "golden_chestplate"),
        (39, "golden_helmet"),
    ] {
        let armor = stack(&state, item, 1);
        state.players.get_mut(&player).unwrap().inventory.slots[index] = armor;
        run_tick(&mut state, &[]);
        assert_eq!(target(&state, piglin), None, "{item}");
        state.players.get_mut(&player).unwrap().inventory.slots[index] = ItemStack::EMPTY;
        run_tick(&mut state, &[]);
        assert_eq!(target(&state, piglin), Some(player));
    }
    assert_eq!(state.players[&player].vitals.health, health);
    for _ in 0..120 {
        run_tick(&mut state, &[]);
        if state.players[&player].vitals.health < health {
            break;
        }
    }
    assert!(
        state.players[&player].vitals.health < health,
        "bare survival player must take damage"
    );
}

#[test]
fn a_held_ingot_is_not_armor_and_an_accepted_barter_stops_when_hit() {
    let (mut state, player) = nether();
    let piglin = spawn(&mut state, "piglin", [8.5, 201.0, 8.5]);
    let gold = stack(&state, "gold_ingot", 2);
    state.players.get_mut(&player).unwrap().inventory.slots[0] = gold;
    run_tick(&mut state, &[]);
    assert_eq!(target(&state, piglin), Some(player));
    assert!(interact(&mut state, player, piglin, Hand::Main));
    assert_eq!(target(&state, piglin), None);
    boots(&mut state, player);
    strike(&mut state, piglin);
    assert!(!admiring(row(&state, piglin)));
    assert!(row(&state, piglin).appearance.equipment[1].is_none());
    assert_eq!(target(&state, piglin), Some(player));
    assert!(!interact(&mut state, player, piglin, Hand::Main));
    assert_eq!(state.players[&player].inventory.slots[0].count, 1);
    decide(&mut state, 400);
    assert!(interact(&mut state, player, piglin, Hand::Main));
}

#[test]
fn living_hit_alerts_adults_without_turning_a_baby_into_a_fighter() {
    for attacked in ["piglin", "piglin_brute", "baby"] {
        let (mut state, player) = nether();
        boots(&mut state, player);
        let victim = spawn(
            &mut state,
            if attacked == "baby" {
                "piglin"
            } else {
                attacked
            },
            [8.5, 201.0, 8.5],
        );
        if attacked == "baby" {
            crate::entity_life::make_child(&mut state, victim);
        }
        let other = spawn(&mut state, "piglin", [5.5, 201.0, 8.5]);
        let child = spawn(&mut state, "piglin", [10.5, 201.0, 8.5]);
        crate::entity_life::make_child(&mut state, child);
        strike(&mut state, victim);
        assert_eq!(
            target(&state, victim),
            (attacked != "baby").then_some(player)
        );
        assert_eq!(
            target(&state, other),
            Some(player),
            "{attacked} must alert an adult"
        );
        assert_eq!(target(&state, child), None);
        decide(&mut state, 599);
        assert_eq!(target(&state, other), Some(player));
        decide(&mut state, 1);
        assert_eq!(
            target(&state, other),
            None,
            "safe armor applies after ANGRY_AT expires"
        );
    }
}

#[test]
fn living_alarm_checks_both_the_source_box_and_the_receivers_own_range() {
    let (mut state, player) = nether();
    boots(&mut state, player);
    let victim = spawn(&mut state, "piglin", [8.5, 213.0, 10.5]);
    let ordinary = spawn(&mut state, "piglin", [8.5, 214.0, 10.5]);
    let brute = spawn(&mut state, "piglin_brute", [8.5, 214.0, 10.5]);
    let beyond_source = spawn(&mut state, "piglin", [8.5, 194.0, 10.5]);
    let slot = state.entities.slot_of(victim).unwrap();
    retaliate(&mut state, slot, player);
    assert_eq!(target(&state, ordinary), Some(player));
    assert_eq!(
        target(&state, brute),
        None,
        "13 exceeds the brute's follow range of 12"
    );
    assert_eq!(
        target(&state, beyond_source),
        None,
        "near the attacker, not the alarm"
    );
}

#[test]
fn guarded_open_needs_a_witness_but_break_without_sight_is_also_a_provocation() {
    let pos = BlockPos {
        x: 9,
        y: 201,
        z: 10,
    };
    for (name, watched) in [("chest", true), ("barrel", true), ("hopper", false)] {
        let (mut state, player) = nether();
        boots(&mut state, player);
        let block_id = block(&state, name, &[]);
        state.world.set_block(pos.x, pos.y, pos.z, block_id);
        for y in 201..=204 {
            state.world.set_block(6, y, 10, state.registry.states.stone);
        }
        state.world.fold_overlay();
        let witness = spawn(&mut state, "piglin", [8.5, 201.0, 7.5]);
        let hidden = spawn(&mut state, "piglin", [4.5, 201.0, 10.5]);
        // In the guarded area but too far away to trigger avoidance.
        let neutral = spawn(&mut state, "zombified_piglin", [14.5, 201.0, 14.5]);
        run_tick(
            &mut state,
            &[PlayerInput::UseItemOn {
                connection: ConnectionId(1),
                hand: Hand::Main,
                position: pos,
                face: 1,
                cursor: [0.5, 1.0, 0.5],
                sequence: 1,
            }],
        );
        assert!(
            state.players[&player].open.is_some(),
            "{name} must really open"
        );
        assert_eq!(target(&state, witness), watched.then_some(player), "{name}");
        assert_eq!(
            target(&state, hidden),
            None,
            "opening does not relay through a wall"
        );
        assert_eq!(
            target(&state, neutral),
            None,
            "zombified do not guard containers"
        );
        let mut intents = vec![crate::intent::Intent {
            actor: player,
            seq: 2,
            kind: crate::intent::IntentKind::BreakBlock { pos },
            footprint: crate::intent::Footprint {
                block_expect: vec![(pos, block_id)],
                block_write: vec![(pos, state.registry.states.air)],
                ..Default::default()
            },
        }];
        assert_eq!(state.merge(&mut intents), 1);
        refresh_targets(&mut state);
        assert_eq!(target(&state, hidden), watched.then_some(player), "{name}");
        assert_eq!(
            target(&state, neutral),
            None,
            "zombified do not guard blocks"
        );
        if watched {
            assert!(
                !state.hostile.targets[&hidden].visible(),
                "anger cannot permit melee through cover"
            );
        }
    }
}

#[test]
fn visible_zombified_repels_ordinary_piglin_but_not_brute_inside_six_blocks() {
    let (mut state, player) = nether();
    let ordinary = spawn(&mut state, "piglin", [8.5, 201.0, 5.5]);
    let brute = spawn(&mut state, "piglin_brute", [9.5, 201.0, 5.5]);
    let zombie = spawn(&mut state, "zombified_piglin", [14.5, 201.0, 5.5]);
    run_tick(&mut state, &[]);
    assert_eq!(
        target(&state, ordinary),
        Some(player),
        "exactly six is not near"
    );
    let z = state.entities.slot_of(zombie).unwrap();
    state.entities.set_pos(z, [13.5, 201.0, 5.5]);
    run_tick(&mut state, &[]);
    assert_eq!(target(&state, ordinary), None);
    assert_eq!(target(&state, brute), Some(player));
    assert_eq!(target(&state, zombie), None);
}

#[test]
fn fresh_zombified_group_never_acquires_an_unarmed_survival_player() {
    let (mut state, player) = nether();
    let a = spawn(&mut state, "zombified_piglin", [8.5, 201.0, 9.5]);
    let b = spawn(&mut state, "zombified_piglin", [10.5, 201.0, 10.5]);
    let health = state.players[&player].vitals.health;
    for _ in 0..40 {
        run_tick(&mut state, &[]);
        assert_eq!(target(&state, a), None);
        assert_eq!(target(&state, b), None);
        assert_eq!(state.players[&player].vitals.health, health);
    }
}

#[test]
fn striking_one_zombified_alerts_the_other_only_if_the_victim_survives() {
    for lethal in [false, true] {
        let (mut state, player) = nether();
        boots(&mut state, player);
        let a = spawn(&mut state, "zombified_piglin", [8.5, 201.0, 8.5]);
        let b = spawn(&mut state, "zombified_piglin", [9.5, 201.0, 10.5]);
        let slot = state.entities.slot_of(a).unwrap();
        if lethal {
            state.entities.row_mut(slot).health = 0.01;
        }
        let health = state.players[&player].vitals.health;
        strike(&mut state, a);
        assert_eq!(state.entities.slot_of(a).is_none(), lethal);
        run_tick(&mut state, &[]);
        assert_eq!(target(&state, b), (!lethal).then_some(player));
        assert_eq!(state.players[&player].vitals.health < health, !lethal);
    }
}

#[test]
fn zombie_alert_box_is_asymmetric_and_tests_the_other_body_not_its_centre() {
    let (mut state, player) = nether();
    let chunk = ChunkPos { x: 2, z: 0 };
    state.tickets.insert("anger-boundary".into(), (chunk, 0));
    state
        .world
        .ensure_blocking(&[(chunk, 0)].into_iter().collect());
    state.refresh_active_chunks(state.tick);
    let origin = spawn(&mut state, "zombified_piglin", [0.5, 201.0, 10.5]);
    let edge = spawn(&mut state, "zombified_piglin", [36.7, 201.0, 10.5]);
    let outside = spawn(&mut state, "zombified_piglin", [36.9, 201.0, 10.5]);
    let above = spawn(&mut state, "zombified_piglin", [8.5, 212.0, 10.5]);
    let below = spawn(&mut state, "zombified_piglin", [8.5, 190.0, 10.5]);
    let slot = state.entities.slot_of(origin).unwrap();
    retaliate(&mut state, slot, player);
    decide(&mut state, 1);
    assert_eq!(target(&state, edge), Some(player));
    assert_eq!(target(&state, outside), None);
    assert_eq!(
        target(&state, above),
        None,
        "touching y+11 does not intersect"
    );
    assert_eq!(
        target(&state, below),
        Some(player),
        "head inside the lower edge"
    );
}

#[test]
fn relay_is_delayed_and_requires_sight_unlike_the_first_zombie_alarm() {
    for wall in [false, true] {
        let (mut state, player) = nether();
        let first = spawn(&mut state, "zombified_piglin", [8.5, 201.0, 9.5]);
        let relay = spawn(&mut state, "zombified_piglin", [8.5, 211.0, 10.5]);
        let last = spawn(&mut state, "zombified_piglin", [8.5, 221.0, 10.5]);
        if wall {
            state
                .world
                .set_block(8, 205, 10, state.registry.states.stone);
            state.world.fold_overlay();
        }
        let slot = state.entities.slot_of(first).unwrap();
        retaliate(&mut state, slot, player);
        decide(&mut state, 1);
        assert_eq!(target(&state, relay), Some(player));
        assert_eq!(target(&state, last), None);
        for _ in 0..80 {
            decide(&mut state, 1);
            assert_eq!(target(&state, last), None);
        }
        for _ in 0..41 {
            decide(&mut state, 1);
        }
        assert_eq!(target(&state, last), (!wall).then_some(player));
    }
}

#[test]
fn universal_anger_chooses_the_nearest_visible_player_not_the_distant_attacker() {
    let (mut state, attacker) = nether();
    state
        .gamerules
        .insert("universal_anger".into(), "true".into());
    run_tick(
        &mut state,
        &[PlayerInput::Join {
            connection: ConnectionId(2),
            uuid: Uuid::from_u128(2),
            name: "near".into(),
            permission_level: 0,
        }],
    );
    let near = state.connections.entity_of(ConnectionId(2)).unwrap();
    let other = state.entities.slot_of(near).unwrap();
    state.entities.set_pos(other, [8.5, 201.0, 6.5]);
    let a = spawn(&mut state, "zombified_piglin", [8.5, 201.0, 5.5]);
    let b = spawn(&mut state, "zombified_piglin", [9.5, 201.0, 5.5]);
    let slot = state.entities.slot_of(a).unwrap();
    retaliate(&mut state, slot, attacker);
    decide(&mut state, 1);
    assert_eq!(target(&state, a), Some(near));
    assert_eq!(target(&state, b), Some(near));
}

#[test]
fn death_forgiveness_is_distinct_from_clearing_a_dead_chase_target() {
    for forgive in [false, true] {
        let (mut state, player) = nether();
        state
            .gamerules
            .insert("forgive_dead_players".into(), forgive.to_string());
        let pig = spawn(&mut state, "zombified_piglin", [8.5, 201.0, 9.5]);
        let mob = state.entities.slot_of(pig).unwrap();
        let player_slot = state.entities.slot_of(player).unwrap();
        retaliate(&mut state, mob, player);
        decide(&mut state, 1);
        state.entities.body_mut(player_slot).alive = false;
        anger::player_died(&mut state, player_slot);
        decide(&mut state, 1);
        assert_eq!(target(&state, pig), None);
        state.entities.body_mut(player_slot).alive = true;
        decide(&mut state, 1);
        assert_eq!(target(&state, pig), (!forgive).then_some(player));
    }
}

#[test]
fn zombie_remembers_only_its_attacker_after_loss_then_returns_to_neutral() {
    let (mut state, player) = nether();
    run_tick(
        &mut state,
        &[PlayerInput::Join {
            connection: ConnectionId(2),
            uuid: Uuid::from_u128(2),
            name: "observer".into(),
            permission_level: 0,
        }],
    );
    let observer = state.connections.entity_of(ConnectionId(2)).unwrap();
    let other = state.entities.slot_of(observer).unwrap();
    state.entities.set_pos(other, [8.5, 201.0, 9.5]);
    let mob = spawn(&mut state, "zombified_piglin", [8.5, 201.0, 8.5]);
    let slot = state.entities.slot_of(mob).unwrap();
    let actor = state.entities.slot_of(player).unwrap();
    let near = state.entities.pos(actor);
    retaliate(&mut state, slot, player);
    decide(&mut state, 1);
    assert_eq!(target(&state, mob), Some(player));
    for (absence, expected) in [(399, Some(player)), (781, None)] {
        state.entities.set_pos(actor, [50.5, 201.0, 10.5]);
        decide(&mut state, 1);
        assert_eq!(target(&state, mob), None);
        assert!(anger::angry_at(&state, slot, player));
        assert!(!anger::angry_at(&state, slot, observer));
        state.entities.set_pos(actor, near);
        decide(&mut state, absence);
        assert_eq!(target(&state, mob), expected);
    }
}
