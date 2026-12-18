//! Drive actual entity admission, movement and the published wire view. No
//! dependency on the candidate's look controller, including on the inverse.
use super::*;

fn pasture() -> (TickState, EntitySlot) {
    let (mut state, slot) = resting_mob("minecraft:horse");
    let stone = state.world.block_at(8, 100, 8).unwrap();
    for x in 2..=14 {
        for z in 2..=14 {
            state.world.set_block(x, 100, z, stone);
        }
    }
    state.world.fold_overlay();
    (state, slot)
}

fn sample(state: &mut TickState, horse: EntitySlot) -> ([f64; 3], [f32; 3]) {
    let id = state.entities.body(horse).id;
    let _ = run_entity_phase(state, true);
    state.tick += 1;
    let views = state.entities.views();
    let view = views.get(id).expect("horse in published snapshot");
    (view.position, [view.yaw, view.pitch, view.head_yaw])
}

#[test]
fn idle_pitch_is_level_through_shallow_flow_and_deep_float_cycles() {
    for deep in [false, true] {
        let (mut state, horse) = pasture();
        let water = if deep {
            state.registry.states.water
        } else {
            state.registry.states.water_levels[6]
        };
        let top = if deep { 103 } else { 101 };
        for x in 3..=13 {
            for z in 3..=13 {
                for y in 101..=top {
                    state.world.set_block(x, y, z, water);
                }
            }
        }
        state.world.fold_overlay();
        let mut highest = 101.0_f64;
        let mut descended = false;
        for _ in 0..100 {
            let ([_, y, _], [_, pitch, _]) = sample(&mut state, horse);
            highest = highest.max(y);
            descended |= y < highest - 0.001;
            assert!(pitch.abs() < 0.01, "deep={deep}, y={y}, pitch={pitch}");
        }
        if deep {
            assert!(
                highest > 102.0 && descended,
                "must still bob: peak {highest}"
            );
        } else {
            assert!(highest <= 101.000_001, "shallow flow lifted the horse");
        }
    }
}

#[test]
fn resting_horse_releases_stale_pitch_even_between_far_decisions() {
    let (mut state, horse) = pasture();
    let id = state.entities.body(horse).id;
    state.tick = (1_u64..120)
        .find(|&tick| {
            !tick
                .wrapping_add(id.0 as u64)
                .is_multiple_of(MOB_FAR_PERIOD)
                && mc_entity_motion::wander(state.entities.body(horse).movement, id.0, tick, 1.0)
                    == [0.0; 3]
        })
        .unwrap();
    state.entity_phase_revision = state.world.revision_now();
    state.entities.set_rot(horse, 20.0, -85.0);
    let (pos, [yaw, pitch, _]) = sample(&mut state, horse);
    assert_eq!(pos, [8.5, 101.0, 8.5]);
    assert_eq!(yaw, 20.0);
    assert!(pitch.abs() < 0.01, "rest stranded a skyward look: {pitch}");

    state.entities.set_pos(horse, [8.5, 105.0, 8.5]);
    state.entities.set_ground(horse, false);
    for _ in 0..15 {
        let (_, [_, pitch, _]) = sample(&mut state, horse);
        assert!(pitch.abs() < 0.01, "dry fall changed gaze: {pitch}");
    }
    assert!(state.entities.ground(horse), "horse did not land");
}

fn hold_carrot(state: &mut TickState, player: EntityId, hand: Hand) {
    let carrot = state
        .registry
        .items
        .id_of(&mc_data::Identifier::parse("minecraft:golden_carrot").unwrap())
        .unwrap();
    let index = held_slot_index(&state.players[&player], hand);
    state.players.get_mut(&player).unwrap().inventory.slots[index] =
        mc_data::ItemStack::new(carrot, 1);
}

#[test]
fn temptation_tracks_eyes_not_feet_or_body_and_releases_a_steep_look() {
    let (mut state, horse) = pasture();
    let player = join_zombie_target(&mut state, [10.5, 101.0, 8.5]);
    let slot = state.entities.slot_of(player).unwrap();
    hold_carrot(&mut state, player, Hand::Off);
    state.entities.set_rot(horse, 0.0, 0.0);
    let (pos, [yaw, pitch, head]) = sample(&mut state, horse);
    assert_eq!(pos, [8.5, 101.0, 8.5], "within the temptation stop radius");
    assert_eq!(yaw, 0.0, "a stationary look did not order a body turn");
    assert!((head + 90.0).abs() < 0.1, "head missed player: {head}");
    // Standing eyes are 0.10 above the adult's; crouching eyes are below.
    assert!((-3.1..-2.6).contains(&pitch), "standing pitch={pitch}");
    Arc::make_mut(&mut state.entities.row_mut(slot).appearance).pose = 5;
    let (_, [_, crouch, _]) = sample(&mut state, horse);
    assert!((6.9..7.4).contains(&crouch), "crouch pitch={crouch}");
    state.entities.set_pos(slot, [8.5, 103.0, 8.5]);
    for _ in 0..5 {
        let (_, [_, up, _]) = sample(&mut state, horse);
        assert!((up + 40.0).abs() < 0.1, "accumulated steep pitch={up}");
    }
    state.entities.set_pos(slot, [22.5, 101.0, 8.5]);
    let ([x, y, z], [_, released, _]) = sample(&mut state, horse);
    assert!(released.abs() < 0.01, "held lost target: {released}");
    state.entities.set_pos(slot, [x + 6.0, y, z]);
    let (before, _) = sample(&mut state, horse);
    let (after, [yaw, _, head]) = sample(&mut state, horse);
    assert!(after[0] > before[0], "temptation lost its movement goal");
    // The body can turn only 90 degrees per step. Forward movement on
    // the previous heading has already shifted the line of sight.
    let bearing = mc_physics::mth::atan2(before[0] - (x + 6.0), z - before[2]).to_degrees();
    assert!((yaw + 90.0).abs() < 0.1, "body yaw={yaw}");
    assert!(
        (f64::from(head) - bearing).abs() < 0.1,
        "head={head}, lure={bearing}"
    );
}

// The Java 26.3 comparison pen: a three-block interior, a one-block
// opening at each side and a wider eye slit, not a horse-sized passage.
fn horse_pen(depth: i32) -> (TickState, EntitySlot) {
    let (mut state, horse) = pasture();
    state.gamerules.insert("spawn_mobs".into(), "false".into());
    let stone = state.world.block_at(8, 100, 8).unwrap();
    let barrier = state
        .registry
        .blocks
        .block(&mc_data::Identifier::parse("minecraft:barrier").unwrap())
        .unwrap()
        .default
        .0;
    for x in 6..=10 {
        for z in 6..=10 {
            for y in 101..=110 {
                let block = if z == 6 || z == 10 {
                    barrier
                } else if x == 6 || x == 10 {
                    if y == 106 || (y >= 105 && z == 8) {
                        state.registry.states.air
                    } else {
                        barrier
                    }
                } else if y <= 104 - depth {
                    stone
                } else if y <= 104 {
                    state.registry.states.water
                } else {
                    state.registry.states.air
                };
                state.world.set_block(x, y, z, block);
            }
        }
    }
    for (x, y) in [(4, 103), (3, 106), (12, 103), (13, 106), (8, 119)] {
        state.world.set_block(x, y, 8, stone);
    }
    state.world.fold_overlay();
    state.entities.set_pos(horse, [8.5, 105.0, 8.5]);
    state.entities.set_ground(horse, depth == 0);
    state.entities.set_rot(horse, 0.0, 0.0);
    (state, horse)
}

fn pen_course(depth: i32, after_stroll: bool) {
    let (mut state, horse) = horse_pen(depth);
    if after_stroll {
        // Stock 26.3 walked before the first cue in the second dry run.
        // Replay that actual approach, not a turn forced from the centre.
        state
            .entities
            .set_pos(horse, [8.12079105228173, 105.0, 8.13841255690542]);
        state.entities.set_rot(horse, 138.77017, 0.0);
    }
    let id = state.entities.body(horse).id;
    let park = [8.5, 120.0, 8.5];
    let player = join_zombie_target(&mut state, park);
    let actor = state.entities.slot_of(player).unwrap();
    let turn = |a: f32, b: f32| ((a - b + 180.0).rem_euclid(360.0) - 180.0).abs();
    let mut stopped = None;
    for at in [
        park,
        [4.5, 104.0, 8.5],
        [3.5, 107.0, 8.5],
        [13.5, 107.0, 8.5],
        [12.5, 104.0, 8.5],
        park,
    ] {
        state.entities.set_pos(actor, at);
        if at == park {
            let main = held_slot_index(&state.players[&player], Hand::Main);
            state.players.get_mut(&player).unwrap().inventory.slots[main] =
                mc_data::ItemStack::EMPTY;
        } else {
            hold_carrot(&mut state, player, Hand::Main);
        }
        for _ in 0..20 {
            run_tick(&mut state, &[]);
        }
        let (mut low, mut high) = (f32::INFINITY, f32::NEG_INFINITY);
        let (mut trough, mut peak) = (f64::INFINITY, f64::NEG_INFINITY);
        for _ in 0..80 {
            let (out, _, _) = run_tick(&mut state, &[]);
            let view = out.snapshot.entities.get(id).unwrap();
            let [hx, hy, hz] = view.position;
            trough = trough.min(hy);
            peak = peak.max(hy);
            low = low.min(view.pitch);
            high = high.max(view.pitch);
            if at == park {
                assert!(view.pitch.abs() < 0.01, "idle pitch {}", view.pitch);
            } else {
                let bearing = mc_physics::mth::atan2(hx - at[0], at[2] - hz).to_degrees() as f32;
                assert!(turn(view.head_yaw, bearing) < 2.0, "missed lure at {at:?}");
            }
        }
        let [hx, _, hz] = state.entities.pos(horse);
        let [yaw, _, head] = state.entities.rot(horse);
        eprintln!(
            "depth={depth} cue={at:?} xz=({hx},{hz}) yaw={yaw} head={head} \
             y={trough}..{peak} pitch={low}..{high}"
        );
        if at == park {
            continue;
        }
        if depth != 0 {
            assert!(
                104.0 < trough && trough < peak && peak < 105.0 && high - low < 7.0,
                "depth={depth} cue={at:?} y={trough}..{peak} pitch={low}..{high}"
            );
        }
        if at[1] < 105.0 {
            assert!(low > 0.0, "did not look down");
        } else {
            assert!(high < -15.0, "did not look up");
        }
        if let Some((px, pz, body, last_x)) = stopped {
            if after_stroll && last_x < 8.5 && at[0] > 8.5 {
                // A dry horse coasts across the node boundary. With the lure
                // now on the other side there is a reachable step back.
                assert!(
                    hx > px && (hx - 8.10538).abs() < 0.01 && (hz - 8.37235).abs() < 0.01,
                    "failed to approach the opposite opening"
                );
                assert!(
                    turn(yaw, body) > 45.0 && turn(yaw, head) < 80.0,
                    "stale course after reversal"
                );
            } else {
                assert_eq!((hx, hz), (px, pz), "walked into the wall again");
                assert!(turn(yaw, body) < 0.1, "body followed the head");
            }
        } else {
            if depth == 0 {
                let (x, z) = if after_stroll {
                    (7.99612, 8.24768)
                } else {
                    (8.01375, 8.98625)
                };
                assert!(
                    (hx - x).abs() < 0.01 && (hz - z).abs() < 0.01,
                    "west step at ({hx}, {hz})"
                );
            }
            assert!(hx < 8.5, "never approached the reachable part of the path");
            assert!(turn(yaw, head) > 30.0, "turned into the wall");
        }
        stopped = Some((hx, hz, yaw, at[0]));
    }

    // Change the route, not the target. The same horse must walk out or
    // climb the bank as soon as the opening admits its entire body.
    state.entities.set_pos(actor, [13.5, 107.0, 8.5]);
    hold_carrot(&mut state, player, Hand::Main);
    for _ in 0..20 {
        run_tick(&mut state, &[]);
    }
    assert!(state.entities.pos(horse)[0] < 10.0);
    let stone = state.world.block_at(8, 100, 8).unwrap();
    for z in 7..=9 {
        for y in 105..=110 {
            state.world.set_block(10, y, z, state.registry.states.air);
        }
        for x in 10..=12 {
            state.world.set_block(x, 104, z, stone);
        }
    }
    state.world.fold_overlay();
    for _ in 0..80 {
        run_tick(&mut state, &[]);
    }
    let pos = state.entities.pos(horse);
    assert!(
        pos[0] > 11.0 && pos[1] >= 105.0,
        "depth={depth}, failed to exit: {pos:?}"
    );
}

#[test]
fn penned_horse_takes_a_grounded_step_only_when_the_lure_changes_sides() {
    pen_course(0, false);
    pen_course(0, true);
}

#[test]
fn penned_horse_tracks_a_lure_without_breaching_shallow_water() {
    pen_course(1, false);
}

#[test]
fn penned_horse_tracks_a_lure_without_breaching_deep_water() {
    pen_course(4, false);
}

#[test]
fn nearby_empty_hand_gets_a_visible_glance_but_not_through_a_wall() {
    for blocked in [true, false] {
        let (mut state, horse) = pasture();
        let _ = join_zombie_target(&mut state, [11.5, 103.0, 8.5]);
        let stone = state.world.block_at(8, 100, 8).unwrap();
        state.world.set_block(11, 101, 8, stone);
        state.world.set_block(11, 102, 8, stone);
        if blocked {
            for z in 2..=14 {
                for y in 101..=105 {
                    state.world.set_block(10, y, z, stone);
                }
            }
        }
        state.world.fold_overlay();
        let mut watching = 0;
        let mut level = 0;
        for _ in 0..200 {
            let (_, [_, pitch, _]) = sample(&mut state, horse);
            watching += usize::from(pitch < -8.0);
            level += usize::from(pitch.abs() < 0.01);
        }
        if blocked {
            assert_eq!(watching, 0, "looked through opaque stone");
        } else {
            assert!(
                watching >= 10 && level >= 10,
                "watch={watching}, idle={level}"
            );
        }
    }
}

#[test]
fn following_a_parent_moves_the_foal_without_aiming_at_the_higher_ledge() {
    let (mut state, foal) = pasture();
    let id = state.entities.body(foal).id;
    crate::entity_life::make_child(&mut state, id);
    let stone = state.world.block_at(8, 100, 8).unwrap();
    state.world.set_block(13, 101, 8, stone);
    state.world.fold_overlay();
    let _ = audio_test_mob(&mut state, "horse", [13.5, 102.0, 8.5]);
    state.tick = (1_u64..=MOB_FAR_PERIOD)
        .find(|&tick| {
            tick.wrapping_add(id.0 as u64)
                .is_multiple_of(MOB_FAR_PERIOD)
        })
        .unwrap();
    let (pos, [_, pitch, _]) = sample(&mut state, foal);
    assert!(pos[0] > 8.5, "foal stopped following its parent");
    assert!(pitch.abs() < 0.01, "navigation leaked into gaze: {pitch}");
}

#[test]
fn no_ai_horse_keeps_authored_look_and_falls_only_after_reactivation() {
    let (mut state, horse) = pasture();
    let _ = join_zombie_target(&mut state, [10.5, 101.0, 8.5]);
    state.entities.row_mut(horse).controls.no_ai = true;
    state.entities.set_pos(horse, [8.5, 105.0, 8.5]);
    state.entities.set_ground(horse, false);
    state.entities.set_rot(horse, 45.0, -15.0);
    let (pos, rotation) = sample(&mut state, horse);
    assert_eq!(pos, [8.5, 105.0, 8.5]);
    assert_eq!(rotation, [45.0, -15.0, 45.0]);
    state.entities.row_mut(horse).controls.no_ai = false;
    let (pos, _) = sample(&mut state, horse);
    assert!(pos[1] < 105.0, "gravity must resume with travel");
}
