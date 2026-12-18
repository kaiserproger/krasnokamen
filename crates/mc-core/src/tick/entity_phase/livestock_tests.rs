//! Actual simulation and published poses in the Java cow-shore geometry.
use super::*;

#[path = "mob_push_tests.rs"]
mod mob_push_tests;

fn field(wet: bool) -> (TickState, EntitySlot, EntityId) {
    let (mut state, cow) = resting_cow();
    state.gamerules.insert("spawn_mobs".into(), "false".into());
    let stone = state.registry.states.stone;
    for x in 1..=17 {
        for z in 1..=15 {
            for y in 139..=143 {
                let block = if wet && y >= 140 && (2..=11).contains(&x) && (3..=13).contains(&z) {
                    state.registry.states.water
                } else {
                    stone
                };
                state.world.set_block(x, y, z, block);
            }
        }
    }
    state.world.fold_overlay();
    state
        .entities
        .set_pos(cow, [8.5, if wet { 143.0 } else { 144.0 }, 8.5]);
    state.entities.set_ground(cow, !wet);
    let actor = join_zombie_target(&mut state, [15.5, 144.0, 8.5]);
    (state, cow, actor)
}

pub(super) fn hold(state: &mut TickState, actor: EntityId, item: &str) {
    let id = state
        .registry
        .items
        .id_of(&mc_data::Identifier::parse(item).unwrap())
        .unwrap();
    let slot = held_slot_index(&state.players[&actor], Hand::Main);
    state.players.get_mut(&actor).unwrap().inventory.slots[slot] = mc_data::ItemStack::new(id, 1);
}

pub(super) fn sample(state: &mut TickState, slot: EntitySlot) -> ([f64; 3], [f32; 3]) {
    let id = state.entities.body(slot).id;
    let (out, _, _) = run_tick(state, &[]);
    let view = out.snapshot.entities.get(id).unwrap();
    (view.position, [view.yaw, view.pitch, view.head_yaw])
}

#[test]
fn wrong_food_cow_bobs_level_then_faces_wheat_and_climbs_the_bank() {
    let (mut state, cow, actor) = field(true);
    hold(&mut state, actor, "minecraft:carrot");
    let mut peak = 143.0_f64;
    let mut descending = false;
    for _ in 0..100 {
        let ([x, y, z], [_, pitch, _]) = sample(&mut state, cow);
        peak = peak.max(y);
        descending |= y < peak - 0.001;
        assert!(
            x < 12.0 && pitch.abs() < 15.0,
            "wrong food: {x} {y} {z}, {pitch}"
        );
        if mc_physics::mth::length_squared2(15.5 - x, 8.5 - z) > 36.0 {
            assert!(pitch.abs() < 0.01, "no target in sight: {pitch}");
        }
    }
    assert!(peak > 143.3 && descending, "water motion lost: {peak}");
    hold(&mut state, actor, "minecraft:wheat");
    for _ in 0..100 {
        let ([x, y, z], [_, pitch, head]) = sample(&mut state, cow);
        if x > 12.45 && y >= 144.0 && state.entities.ground(cow) {
            let bearing = mc_physics::mth::atan2(x - 15.5, 8.5 - z).to_degrees() as f32;
            assert!(
                ((head - bearing + 180.0).rem_euclid(360.0) - 180.0).abs() < 2.0 && pitch < -2.0,
                "{head}, {pitch}"
            );
            return;
        }
    }
    panic!("still wet: {:?}", state.entities.pos(cow));
}

#[test]
fn no_ai_cow_holds_authored_pose_but_still_breathes_after_external_motion() {
    let (mut state, cow, actor) = field(true);
    hold(&mut state, actor, "minecraft:wheat");
    state.entities.row_mut(cow).controls.no_ai = true;
    state.entities.set_rot(cow, 32.0, -63.0);
    for _ in 0..64 {
        let (pos, rotation) = sample(&mut state, cow);
        assert_eq!(rotation, [32.0, -63.0, 32.0]);
        assert_eq!(pos, [8.5, 143.0, 8.5]);
        assert!(!state.entities.ground(cow));
    }
    // NoAI suppresses travel, not a relocation or LivingEntity.baseTick.
    state.entities.set_pos(cow, [9.5, 141.0, 8.5]);
    state.entities.body_mut(cow).air_supply = -19;
    let (pos, _) = sample(&mut state, cow);
    assert_eq!(pos, [9.5, 141.0, 8.5]);
    assert_eq!(state.entities.body(cow).air_supply, 0);
    assert_eq!(state.entities.row(cow).health, 8.0);
    state.entities.set_pos(cow, [9.5, 143.0, 8.5]);
    sample(&mut state, cow);
    assert_eq!(state.entities.body(cow).air_supply, 4);
    // Let the drowning panic expire before testing food on reactivation.
    for _ in 0..100 {
        let (pos, rotation) = sample(&mut state, cow);
        assert_eq!(pos, [9.5, 143.0, 8.5]);
        assert_eq!(rotation, [32.0, -63.0, 32.0]);
    }
    assert_eq!(state.entities.body(cow).air_supply, mc_survival::MAX_AIR);
    state.entities.row_mut(cow).controls.no_ai = false;
    let ([x, _, _], [_, pitch, head]) = sample(&mut state, cow);
    assert!(
        x > 9.5 && pitch < -5.0 && head < 0.0,
        "{x}, {pitch}, {head}"
    );
}

#[test]
fn disabled_chicken_retains_motion_without_travel_and_journals_submerged_air() {
    use crate::journal::{Replay, replay_batches};

    let (mut state, _, _) = field(true);
    // Non-source water reaches the chicken's eyes. The supplied delta,
    // like a current impulse, changes velocity, not position without travel.
    state
        .world
        .set_block(7, 141, 8, state.registry.states.water_levels[1]);
    state.world.set_block(7, 142, 8, state.registry.states.air);
    state.world.fold_overlay();
    let (command, _) = crate::command_console::ConsoleCommand::new(
        "summon minecraft:chicken 7.5 141 8.5 {NoAI:1b,PersistenceRequired:1b,\
         Rotation:[-22f,17f],Motion:[0.125d,-0.1d,0d]}"
            .into(),
    );
    let (out, _, _) = run_tick(&mut state, &[PlayerInput::ConsoleCommand(command)]);
    let &[id] = out.changes.entities_spawned.as_slice() else {
        panic!("expected one chicken");
    };
    let slot = state.entities.slot_of(id).unwrap();
    let first = state.entities.vel(slot);
    let air = state.entities.body(slot).air_supply;
    let entries = crate::core::journal_entries_for_tick(&mut state, &out).unwrap();
    let mut batches = vec![(out.tick, out.tick, entries)];
    let (out, _, _) = run_tick(&mut state, &[]);
    let [dx, dy, _] = state.entities.vel(slot);
    assert_eq!(dx, 2.5, "external horizontal velocity discarded");
    assert!(first[1] < 0.0 && (dy - first[1] * 0.6).abs() < 1e-6);
    assert_eq!(state.entities.body(slot).air_supply, air - 1);
    let view = out.snapshot.entities.get(id).unwrap();
    assert_eq!(view.position, [7.5, 141.0, 8.5]);
    assert_eq!(view.pitch, 17.0);
    let entries = crate::core::journal_entries_for_tick(&mut state, &out).unwrap();
    batches.push((out.tick, out.tick, entries));
    let replay = replay_batches(Replay::default(), &batches);
    let saved = &replay.entities[&id.0];
    assert!(saved.state.controls.no_ai);
    assert_eq!(saved.state.air_supply, air - 1);
    assert_eq!(saved.pos, view.position);
    assert_eq!(saved.pitch, view.pitch);
}

#[test]
fn dry_cow_tracks_player_eyes_even_at_rest_then_releases_to_level_walk() {
    let (mut state, cow, actor) = field(false);
    let player = state.entities.slot_of(actor).unwrap();
    state.entities.set_rot(cow, 0.0, 0.0);
    state.entities.set_pos(player, [10.5, 144.0, 8.5]);
    hold(&mut state, actor, "minecraft:wheat");
    let (pos, [yaw, pitch, head]) = sample(&mut state, cow);
    assert_eq!(pos, [8.5, 144.0, 8.5]);
    assert_eq!(yaw, 0.0);
    assert!(
        (head + 90.0).abs() < 0.1 && (-9.3..-8.9).contains(&pitch),
        "{head}, {pitch}"
    );
    state.entities.set_pos(player, [9.5, 146.0, 8.5]);
    for _ in 0..4 {
        let (at, [_, pitch, _]) = sample(&mut state, cow);
        assert_eq!(at, pos);
        assert!(
            (pitch + 40.0).abs() < 0.1,
            "unbounded or absent upward look: {pitch}"
        );
    }
    state.entities.set_pos(player, [21.5, 144.0, 8.5]);
    let mut walked = false;
    let mut stood = false;
    for _ in 0..130 {
        let before = state.entities.pos(cow);
        let (at, [_, pitch, _]) = sample(&mut state, cow);
        assert!(pitch.abs() < 0.01, "retained lost player: {pitch}");
        walked |= before != at;
        stood |= before == at;
    }
    assert!(walked && stood, "missing stroll or rest");
}

#[test]
fn empty_hand_glances_need_sight_and_expire_on_the_same_cow() {
    let (mut state, cow, actor) = field(false);
    let player = state.entities.slot_of(actor).unwrap();
    state.entities.set_pos(player, [12.5, 146.0, 8.5]);
    let stone = state.registry.states.stone;
    for y in 144..146 {
        state.world.set_block(12, y, 8, stone);
    }
    for screened in [true, false] {
        for y in 144..=148 {
            for z in 3..=13 {
                let block = if screened {
                    stone
                } else {
                    state.registry.states.air
                };
                state.world.set_block(10, y, z, block);
            }
        }
        state.world.fold_overlay();
        let mut looking = 0;
        let mut level = 0;
        for _ in 0..170 {
            let (_, [_, pitch, _]) = sample(&mut state, cow);
            looking += usize::from(pitch < -12.0);
            level += usize::from(pitch.abs() < 0.01);
        }
        if screened {
            assert_eq!(level, 170, "looked through opaque stone");
        } else {
            assert!(looking > 10 && level > 10, "watch={looking}, level={level}");
        }
    }
}
