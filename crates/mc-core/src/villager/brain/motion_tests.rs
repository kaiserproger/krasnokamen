use super::*;

thread_local! {
    pub(super) static IMMERSIONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[test]
fn a_stationary_skipped_swimmer_uses_one_probe_and_still_jumps() {
    use crate::settlements::allocator::tests::{block, test_state, villager};
    let mut state = test_state();
    let slot = villager(&mut state, [8.5, 201.0, 8.5]);
    let id = state.entities.body(slot).id;
    state.tick = (1..100)
        .find(|&t| mc_entity_motion::unit(id.0, t) < SWIM_CHANCE)
        .unwrap();
    state.entities.set_ground(slot, true);
    state.entities.set_vel(slot, [0.0; 3]);
    let water = block(&state, "minecraft:water", &[]);
    state.world.set_block(8, 201, 8, water);
    state.world.set_block(8, 202, 8, water);
    IMMERSIONS.set(0);
    move_skipped(&mut state, slot, false, false, Activity::Idle);
    assert!(state.entities.pos(slot)[1] > 201.0);
    assert!(state.entities.vel(slot)[1] > 0.0);
    assert_eq!(IMMERSIONS.get(), 1);
}

#[test]
fn swept_fluid_matches_live_after_flood_drain_resize_and_domain_exit() {
    use crate::settlements::allocator::tests::{block, test_state, villager};
    let mut state = test_state();
    let start = [8.5, 201.0, 8.5];
    let slot = villager(&mut state, start);
    let mut v = state.entities.row_mut(slot).villager.take().unwrap();
    let target = BlockPos {
        x: 11,
        y: 201,
        z: 8,
    };
    v.navigation_target = Some(target);
    v.navigation_path.push(target);
    let mut cache = MotionGeometryCache::default();
    let mut live = MotionGeometryCache {
        disable: true,
        ..Default::default()
    };
    let water = block(&state, "minecraft:water", &[]);
    let flow = block(&state, "minecraft:water", &[("level", "7")]);
    let air = state.registry.states.air;
    let check = |state: &TickState,
                 v: &VillagerState,
                 cache: &mut MotionGeometryCache,
                 live: &mut MotionGeometryCache,
                 expected| {
        let body = state.entities.body(slot);
        let valid = cache.begin(state, v, body.half_width, body.height);
        let next = Some(centre(target));
        let before = immersion(state, slot, cache, valid);
        assert_eq!(before, expected);
        assert_eq!(before, immersion(state, slot, live, false));
        let actual = resolve_body_motion(state, slot, next, 5.0, v, cache, valid);
        assert_eq!(
            actual,
            resolve_body_motion(state, slot, next, 5.0, v, live, false)
        );
        assert_eq!(immersion(state, slot, cache, valid), before);
    };
    for (id, expected) in [
        (air, (false, false)),
        (flow, (true, false)),
        (water, (true, true)),
        (air, (false, false)),
    ] {
        state.world.set_block(8, 201, 8, id);
        check(&state, &v, &mut cache, &mut live, expected);
        state.world.fold_overlay();
        v.motion_geometry = cache;
        capture_route(&state, &mut v, start, true);
        cache = std::mem::take(&mut v.motion_geometry);
        check(&state, &v, &mut cache, &mut live, expected);
        assert!(!cache.blocks.is_empty());
        check(&state, &v, &mut cache, &mut live, expected);
    }
    state.world.set_block(7, 201, 8, water);
    state.world.fold_overlay();
    capture_route(&state, &mut v, start, true);
    cache.clear();
    check(&state, &v, &mut cache, &mut live, (false, false));
    IMMERSIONS.set(0);
    assert_eq!(immersion(&state, slot, &cache, true), (false, false));
    assert_eq!(
        IMMERSIONS.get(),
        0,
        "dry sweep already proved absence of fluid"
    );
    // The route is still current, but a push reaches a wet column
    // outside the old, dry sweep. Missing cells must be sampled live.
    state.entities.set_pos(slot, [8.1, 201.0, 8.5]);
    check(&state, &v, &mut cache, &mut live, (true, true));
    state.entities.set_pos(slot, start);
    state.entities.set_half_width(slot, 0.625);
    check(&state, &v, &mut cache, &mut live, (true, true));

    state.entities.set_pos(slot, [8.5, 321.0, 8.5]);
    check(&state, &v, &mut cache, &mut live, (false, false));
    assert_eq!(cache.block_at(8, 321, 8), Some(air));
    state.entities.set_pos(slot, [32.5, 201.0, 8.5]);
    check(&state, &v, &mut cache, &mut live, (false, false));
}

#[test]
fn recovery_checks_tall_support_below_the_feet() {
    use crate::settlements::allocator::tests::{block, test_state, villager};
    let mut state = test_state();
    let slot = villager(&mut state, [8.5, 201.2, 8.5]);
    assert_eq!(recovery_position(&state, slot), None);
    // A full cube *in* the feet row is different from the support below:
    // its lower face is below the feet, but its top is still inside the body.
    state
        .world
        .set_block(8, 201, 8, state.registry.states.stone);
    assert!(recovery_position(&state, slot).is_some());
    state.world.set_block(8, 201, 8, state.registry.states.air);
    let fence = block(&state, "minecraft:oak_fence", &[]);
    state.world.set_block(8, 200, 8, fence);
    let point = recovery_position(&state, slot).expect("feet intersect the top half of the fence");
    state.world.fold_overlay();
    assert_eq!(recovery_position(&state, slot), Some(point));
    state.entities.set_pos(slot, [8.5, 201.5, 8.5]);
    assert_eq!(recovery_position(&state, slot), None);
}

fn walled_street() -> (TickState, EntitySlot, BlockPos) {
    let (mut state, _, slot) = crate::settlements::construction::tests::fixture();
    state.entities.set_pos(slot, [4.5, 201.0, 14.5]);
    state.entities.set_ground(slot, true);
    for z in 0..16 {
        for y in 201..205 {
            state.world.set_block(8, y, z, state.registry.states.stone);
        }
    }
    state.world.fold_overlay();
    let target = BlockPos {
        x: 12,
        y: 201,
        z: 14,
    };
    (state, slot, target)
}

#[test]
fn repeated_miss_pays_every_node_but_a_tight_budget_commits_the_prefix() {
    let (mut state, slot, target) = walled_street();
    let mut cache = PoiCache::default();
    let mut v = state.entities.row_mut(slot).villager.take().unwrap();
    let available = state.tick_budget.remaining(Kind::PathNode);
    move_to(&mut state, &mut cache, slot, &mut v, Some(target), true);
    let nodes = available - state.tick_budget.remaining(Kind::PathNode);
    assert!(nodes > 1 && v.navigation_search_failed && v.navigation_path.is_empty());

    for extra in [1, 0] {
        state.tick = v.navigation_repath_at;
        state.tick_budget.reset(state.tick);
        let budget = &mut state.tick_budget;
        let allowance = budget.allowance(state.dimension, Consumer::Brain, Kind::PathNode);
        assert!(budget.try_charge(
            state.dimension,
            Consumer::Brain,
            Kind::PathNode,
            allowance - nodes - extra,
        ));
        move_to(&mut state, &mut cache, slot, &mut v, Some(target), true);
        assert_eq!(
            state
                .tick_budget
                .allowance(state.dimension, Consumer::Brain, Kind::PathNode),
            extra
        );
        assert_eq!(v.navigation_repath_at, state.tick + 40);
        assert_eq!(v.navigation_search_failed, extra != 0);
        assert_eq!(v.navigation_path.is_empty(), extra != 0);
        if extra != 0 {
            // The replayed miss must leave the shared router usable by an
            // ordinary allocator search, which has its own node allowance.
            let mut scratch = std::mem::take(&mut state.route_scratch);
            let mut path = Vec::new();
            let end = at([6.5, 201.0, 14.5]);
            assert!(navigation::find_path_exact(
                &mut state,
                &mut scratch,
                [4.5, 201.0, 14.5],
                end,
                0.3,
                1.95,
                &mut path
            ));
            assert_eq!(path.first(), Some(&end));
            state.route_scratch = scratch;
        }
    }
    assert!(state.entities.pos(slot)[0] > 4.5);
}

#[test]
fn a_failed_exact_route_allows_interaction_and_rechecks_a_pushed_body() {
    for interaction in [true, false] {
        let (mut state, slot, mut target) = walled_street();
        if interaction {
            target.x = 8; // The wall itself: impossible to occupy, reachable from its face.
        }
        let mut cache = PoiCache::default();
        let mut v = state.entities.row_mut(slot).villager.take().unwrap();
        move_to(&mut state, &mut cache, slot, &mut v, Some(target), true);
        assert!(v.navigation_search_failed);
        state.tick = v.navigation_repath_at;
        state.tick_budget.reset(state.tick);
        if !interaction {
            state.entities.set_pos(slot, [9.5, 201.0, 14.5]);
        }
        move_to(
            &mut state,
            &mut cache,
            slot,
            &mut v,
            Some(target),
            !interaction,
        );
        assert!(!v.navigation_search_failed);
        let end = v.navigation_path.first().unwrap();
        assert_eq!(end.x, if interaction { 7 } else { target.x });
    }
}

#[test]
fn blocked_route_sees_a_detour_open_outside_its_endpoint_chunks() {
    for (activate, fold) in [(true, true), (false, true), (false, false)] {
        let (mut state, slot, target) = walled_street();
        let detour = ChunkPos { x: 0, z: 1 };
        state
            .world
            .ensure_blocking(&rustc_hash::FxHashMap::from_iter([(detour, 0)]));
        for x in 0..16 {
            for z in 16..32 {
                state
                    .world
                    .set_block(x, 200, z, state.registry.states.stone);
                for y in 201..205 {
                    let block = if !activate && x == 8 {
                        state.registry.states.stone
                    } else {
                        state.registry.states.air
                    };
                    state.world.set_block(x, y, z, block);
                }
            }
        }
        state.world.fold_overlay();
        if !activate {
            state.tickets.insert("detour".into(), (detour, 0));
            state.refresh_active_chunks(state.tick);
        }
        let mut v = state.entities.row_mut(slot).villager.take().unwrap();
        let mut cache = PoiCache::default();
        move_to(&mut state, &mut cache, slot, &mut v, Some(target), true);
        assert!(v.navigation_search_failed && v.navigation_path.is_empty());
        state.tick = v.navigation_repath_at;
        state.tick_budget.reset(state.tick);
        if activate {
            state.tickets.insert("detour".into(), (detour, 0));
            state.refresh_active_chunks(state.tick);
        } else {
            for y in 201..205 {
                state.world.set_block(8, y, 16, state.registry.states.air);
            }
            if fold {
                state.world.fold_overlay();
            }
        }
        assert!(!route_changed(&state, &v));
        move_to(&mut state, &mut cache, slot, &mut v, Some(target), true);
        assert!(!v.navigation_search_failed);
        assert_eq!(v.navigation_path.first(), Some(&target));
        assert!(v.navigation_path.iter().any(|cell| cell.z >= 16));
    }
}

#[test]
fn a_lower_committed_waypoint_does_not_reverse_horizontal_motion_while_falling() {
    for activity in [Activity::Work, Activity::Idle] {
        for side in [-1.0, 1.0] {
            let (mut state, _, slot) = crate::settlements::construction::tests::fixture();
            let goal = BlockPos { x: 8, y: 201, z: 8 };
            let initial = [8.5 + side * 0.03, 202.1, 8.5 + side * 0.04];
            state.entities.set_pos(slot, initial);
            state.entities.set_vel(slot, [0.0; 3]);
            state.entities.set_ground(slot, false);
            let mut v = state.entities.row_mut(slot).villager.take().unwrap();
            v.activity = activity;
            v.navigation_target = Some(goal);
            v.navigation_path = vec![goal];
            let mut yaw = None;
            for _ in 0..12 {
                move_committed(&mut state, slot, &mut v, Activity::Work);
                let position = state.entities.pos(slot);
                let current_yaw = state.entities.rot(slot)[0];
                assert_eq!(*yaw.get_or_insert(current_yaw), current_yaw, "no yaw flip");
                for axis in [0, 2] {
                    assert!(
                        (position[axis] - 8.5) * side >= -1e-10,
                        "{activity:?} crossed its unchanged lower waypoint: {position:?}"
                    );
                    assert!(
                        (position[axis] - 8.5).abs() <= (initial[axis] - 8.5).abs() + 1e-10,
                        "the approach must not move away from the waypoint"
                    );
                }
                assert_eq!(v.navigation_target, Some(goal));
                state.tick += 1;
            }
            assert_eq!(state.entities.pos(slot)[1], 201.0, "gravity still lands");
            assert!(
                v.navigation_path.is_empty(),
                "vertical arrival releases the waypoint"
            );
            assert_eq!(state.entities.vel(slot), [0.0; 3]);
        }
    }
}

#[test]
fn an_idle_resident_descends_a_ledge_at_every_start_phase_without_livelock() {
    let (mut state, _, slot) = crate::settlements::construction::tests::fixture();
    for x in 9..16 {
        for z in 0..16 {
            state
                .world
                .set_block(x, 201, z, state.registry.states.stone);
        }
    }
    state.world.fold_overlay();
    let goal = BlockPos { x: 8, y: 201, z: 8 };
    let mut v = state.entities.row_mut(slot).villager.take().unwrap();
    v.activity = Activity::Idle;
    for phase in (0..25).map(|i| f64::from(i) * 0.01).chain([0.2439]) {
        state.entities.set_pos(slot, [9.0 + phase, 202.0, 8.5]);
        state.entities.set_vel(slot, [0.0; 3]);
        state.entities.set_ground(slot, true);
        v.navigation_target = Some(goal);
        v.navigation_path = vec![goal];
        for _ in 0..24 {
            let before = state.entities.pos(slot);
            move_committed(&mut state, slot, &mut v, Activity::Idle);
            let after = state.entities.pos(slot);
            assert!(
                (after[0] - before[0]).abs() <= (8.5 - before[0]).abs() + 1e-10,
                "step exceeded the remaining approach at phase {phase}: {before:?} -> {after:?}"
            );
            assert!(after[0] <= before[0] + 1e-10, "reversal at phase {phase}");
            state.tick += 1;
        }
        assert_eq!(
            state.entities.pos(slot)[1],
            201.0,
            "descent at phase {phase}"
        );
        assert!(v.navigation_path.is_empty(), "arrival at phase {phase}");
    }
}

#[test]
fn a_far_committed_waypoint_keeps_full_work_and_idle_walking_speed() {
    for (activity, speed) in [(Activity::Work, 3.0), (Activity::Idle, 5.0)] {
        let (mut state, _, slot) = crate::settlements::construction::tests::fixture();
        state.entities.set_pos(slot, [8.5, 201.0, 8.5]);
        state.entities.set_vel(slot, [0.0; 3]);
        state.entities.set_ground(slot, true);
        let mut v = state.entities.row_mut(slot).villager.take().unwrap();
        v.activity = activity;
        let goal = BlockPos {
            x: 14,
            y: 201,
            z: 8,
        };
        v.navigation_target = Some(goal);
        v.navigation_path = vec![goal];
        for _ in 0..20 {
            let before = state.entities.pos(slot);
            move_committed(&mut state, slot, &mut v, Activity::Work);
            assert!(
                (state.entities.pos(slot)[0] - before[0] - speed * mc_physics::TICK_SECONDS).abs()
                    < 1e-10
            );
            state.tick += 1;
        }
        assert!((state.entities.pos(slot)[0] - 8.5 - speed).abs() < 1e-10);
    }
}

#[test]
fn waypoint_approach_keeps_far_speed_and_does_not_clamp_external_impulse() {
    let (mut state, _, slot) = crate::settlements::construction::tests::fixture();
    state.entities.set_pos(slot, [8.5, 201.0, 8.5]);
    state.entities.set_vel(slot, [0.0; 3]);
    state.entities.set_ground(slot, true);
    let v = state.entities.row(slot).villager.as_ref().unwrap();
    let far = resolve_body_motion(
        &state,
        slot,
        Some([10.5, 201.0, 8.5]),
        3.0,
        v,
        &mut MotionGeometryCache::default(),
        false,
    )
    .unwrap();
    assert!((far.position[0] - 8.65).abs() < 1e-10);
    assert_eq!(far.velocity[0], 3.0);

    state.entities.set_brain_impulse(slot, [2.0, 0.0]);
    let v = state.entities.row(slot).villager.as_ref().unwrap();
    let near = resolve_body_motion(
        &state,
        slot,
        Some([8.53, 201.0, 8.5]),
        3.0,
        v,
        &mut MotionGeometryCache::default(),
        false,
    )
    .unwrap();
    assert!((near.position[0] - (8.53 + 2.0 * mc_physics::TICK_SECONDS)).abs() < 1e-10);
    assert!(
        near.impulse[0] > 0.0,
        "physical impulse still decays normally"
    );
}
