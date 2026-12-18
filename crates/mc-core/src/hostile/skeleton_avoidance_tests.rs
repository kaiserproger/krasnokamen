use crate::boundary::MobBowPose;
use crate::mounts::tests::{hold, slot, spawn, use_entity};
use crate::tick::{TickState, run_tick};
use mc_domain::{EntityId, Hand};
use mc_target_grid::distance;

fn scene() -> (TickState, EntityId, [f64; 3]) {
    let (mut state, player, start) = crate::hostile_tests::setup(11.0);
    state.day_time = 18_000;
    state.difficulty = mc_survival::Difficulty::Normal;
    state.gamerules.insert("spawn_mobs".into(), "false".into());
    (state, player, start)
}

fn tick(state: &mut TickState, archer: EntityId) -> ([f64; 3], Option<MobBowPose>, bool) {
    let (out, _, _) = run_tick(state, &[]);
    let mob = out.snapshot.entities.get(archer).unwrap();
    let shot = out
        .snapshot
        .entities
        .iter()
        .any(|e| crate::piglin::name(e.type_id) == "minecraft:arrow");
    (mob.position, mob.appearance.mob_bow_pose, shot)
}

#[test]
fn sitting_wolf_forces_flight_past_sensor_range_then_a_fresh_draw_at_the_player() {
    for pet in [false, true] {
        let (mut state, player, start) = scene();
        let [x, y, z] = start;
        let threat = [x - 3.0, y, z + 2.0];
        if pet {
            let wolf = spawn(&mut state, "wolf", [x - 10.0, y, z]);
            hold(&mut state, player, "bone", 1);
            run_tick(&mut state, &[use_entity(wolf)]);
            let dog = slot(&state, wolf);
            let life = &state.entities.row(dog).entity_life;
            assert!(life.tamed && life.sitting);
            state.entities.set_pos(dog, threat);
        }
        let archer = spawn(&mut state, "skeleton", start);
        let mut draw = None;
        let mut fired = None;
        for t in 1..=160 {
            if pet && t == 33 {
                // The original 32-tick encounter carries the archer beyond
                // follow range. The owner catches up, not the sitting dog.
                let owner = slot(&state, player);
                let here = state.entities.pos(slot(&state, archer));
                assert!(distance(here, state.entities.pos(owner)) > 16.0);
                state.entities.set_pos(owner, [x + 2.0, y, z + 2.0]);
            }
            let (pos, pose, shot) = tick(&mut state, archer);
            let gap = distance(pos, threat);
            if [1, 10, 20, 30].contains(&t) || shot {
                println!(
                    "sitting={pet} t={t} pos={pos:.3?} gap={gap:.3} pose={pose:?} shot={shot}"
                );
            }
            if t == 1 {
                assert_eq!(state.hostile.targets[&archer].id, player);
            }
            if pet && t <= 32 {
                assert_eq!(pose, None, "drawing during escape at t{t}: {pos:?}");
                assert!(!shot, "fired during escape at t{t}");
                if t == 21 {
                    assert!(gap > 7.0, "did not follow the route beyond six: {pos:?}");
                }
            }
            if !pet {
                assert_eq!(pos, start, "eleven blocks is outside bow backoff");
            }
            if pose == Some(MobBowPose::Drawing(Hand::Main)) {
                draw.get_or_insert(t);
            }
            if shot {
                assert_eq!(state.hostile.targets[&archer].id, player);
                fired = Some(t);
                break;
            }
        }
        let draw = draw.expect("must draw again after finishing the route");
        assert_eq!(fired, Some(draw + 20));
        if !pet {
            assert_eq!(fired, Some(21));
        }
    }
}

#[test]
fn wolf_at_six_interrupts_the_release_tick_but_one_beyond_six_does_not() {
    let (mut state, player, [centre, y, z]) = scene();
    // The six-block query crosses x=0; the player is on the escape side.
    let x = centre - 6.0;
    let start = [x, y, z];
    let owner = slot(&state, player);
    // Keep the target on the escape side but off the wolf-flight lane.
    state.entities.set_pos(owner, [x + 11.0, y, z + 4.0]);
    let archer = spawn(&mut state, "skeleton", start);
    let wolf = spawn(&mut state, "wolf", [x - 6.01, y, z]);
    let dog = slot(&state, wolf);
    state.entities.row_mut(dog).controls.no_ai = true;
    for _ in 0..20 {
        assert_eq!(
            tick(&mut state, archer),
            (start, Some(MobBowPose::Drawing(Hand::Main)), false)
        );
    }
    let edge = [x - 6.0, y, z];
    state.entities.set_pos(dog, edge);
    let (pos, pose, shot) = tick(&mut state, archer);
    assert!(
        distance(pos, edge) > 6.0 && pose.is_none() && !shot,
        "{pos:?} {pose:?} {shot}"
    );
    let (next, pose, shot) = tick(&mut state, archer);
    assert!(distance(next, edge) > distance(pos, edge) && pose.is_none() && !shot);
    let mut drawing_ticks = 0;
    for _ in 0..140 {
        let (_, pose, shot) = tick(&mut state, archer);
        if shot {
            assert_eq!(drawing_ticks, 20, "resumed the interrupted draw");
            return;
        }
        if pose == Some(MobBowPose::Drawing(Hand::Main)) {
            drawing_ticks += 1;
        }
    }
    panic!("no new shot after the interruption");
}

#[test]
fn wild_wolf_preempts_both_weapon_goals_of_the_skeleton_family() {
    for name in ["skeleton", "stray", "bogged", "parched", "wither_skeleton"] {
        let (mut state, player, start) = scene();
        let [x, y, z] = start;
        let owner = slot(&state, player);
        // Keep the target in weapon reach but off the wolf-flight lane.
        state.entities.set_pos(owner, [x - 1.0, y, z + 1.0]);
        let mob = spawn(&mut state, name, start);
        // A farther wolf was added first; flight must use the nearer one.
        spawn(&mut state, "wolf", [x - 5.5, y, z]);
        spawn(&mut state, "wolf", [x + 4.0, y, z]);
        let mut end = start;
        for _ in 0..6 {
            let (pos, pose, shot) = tick(&mut state, mob);
            assert!(pose.is_none() && !shot, "{name} tried its bow");
            assert_eq!(
                state.players[&player].vitals.health, 20.0,
                "{name} hit the player"
            );
            end = pos;
        }
        assert!(
            end[0] < x - 0.5,
            "{name} should flee toward the player, not back off: {end:?}"
        );
    }
}

#[test]
fn hidden_wolf_or_no_walkable_exit_does_not_cancel_a_shot() {
    for wall in [true, false] {
        let (mut state, _, start) = scene();
        let [x, y, z] = start;
        let archer = spawn(&mut state, "skeleton", start);
        let wolf = spawn(&mut state, "wolf", [x + 4.0, y, z]);
        let dog = slot(&state, wolf);
        state.entities.row_mut(dog).controls.no_ai = true;
        let (a, b, c) = (x.floor() as i32, y as i32, z.floor() as i32);
        let stone = state.registry.states.stone;
        let air = state.registry.states.air;
        let barrier = |state: &mut TickState, closed| {
            if wall {
                for dy in 0..3 {
                    state
                        .world
                        .set_block(a + 2, b + dy, c, if closed { stone } else { air });
                }
            } else {
                // Leave both sight lines open on a one-block island above a deep gap.
                for (dx, dz) in [(-1, 0), (1, 0), (0, -1), (0, 1)] {
                    state
                        .world
                        .set_block(a + dx, b - 1, c + dz, if closed { air } else { stone });
                }
            }
            state.world.fold_overlay();
        };
        barrier(&mut state, true);
        for t in 1..=21 {
            let (pos, _, shot) = tick(&mut state, archer);
            assert_eq!(pos, start);
            assert_eq!(shot, t == 21, "wall={wall} tick={t}");
        }
        barrier(&mut state, false);
        let (pos, pose, _) = tick(&mut state, archer);
        assert!(pos[0] < x && pose.is_none(), "opened wall={wall}: {pos:?}");
    }
}

#[test]
fn wolf_wakes_targetless_skeleton_and_route_turns_around_solid_wall() {
    let (mut state, player, start) = scene();
    state.players.get_mut(&player).unwrap().game_mode = crate::commands::GameMode::Creative;
    let [x, y, z] = start;
    let archer = spawn(&mut state, "skeleton", start);
    let wolf = spawn(&mut state, "wolf", [x - 4.0, y, z]);
    let dog = slot(&state, wolf);
    state.entities.row_mut(dog).controls.no_ai = true;
    for dz in -2..=2 {
        for dy in 0..3 {
            state.world.set_block(
                x.floor() as i32 + 1,
                y as i32 + dy,
                z.floor() as i32 + dz,
                state.registry.states.stone,
            );
        }
    }
    state.world.fold_overlay();
    let mut flanked = false;
    for _ in 0..55 {
        let (pos, _, shot) = tick(&mut state, archer);
        assert!(!shot && !state.hostile.targets.contains_key(&archer));
        flanked |= (pos[2] - z).abs() > 2.5;
        if pos[0] > x + 2.0 {
            assert!(flanked, "crossed wall instead of walking around: {pos:?}");
            return;
        }
    }
    panic!(
        "no escape around the wall: {:?}",
        state.entities.pos(slot(&state, archer))
    );
}

#[test]
fn wolf_does_not_drive_an_unhelmeted_skeleton_out_of_daylight_shelter() {
    let (mut state, _, start) = scene();
    state.day_time = 6_000;
    let [x, y, z] = start;
    let archer = spawn(&mut state, "skeleton", start);
    let at = slot(&state, archer);
    std::sync::Arc::make_mut(&mut state.entities.row_mut(at).appearance).equipment[5] = None;
    let wolf = spawn(&mut state, "wolf", [x - 4.0, y, z]);
    let dog = slot(&state, wolf);
    state.entities.row_mut(dog).controls.no_ai = true;
    state.world.set_block(
        x.floor() as i32,
        y as i32 + 3,
        z.floor() as i32,
        state.registry.states.stone,
    );
    state.world.fold_overlay();
    for _ in 0..10 {
        assert_eq!(tick(&mut state, archer).0, start, "left one-column shade");
        assert_eq!(state.entities.body(at).burn_ticks, 0);
    }
    state.day_time = 18_000;
    let (pos, pose, _) = tick(&mut state, archer);
    assert!(
        pos[0] > x && pose.is_none(),
        "night lifted the restriction: {pos:?}"
    );
}
