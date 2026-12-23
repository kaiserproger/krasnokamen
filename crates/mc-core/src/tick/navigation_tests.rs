use super::*;
use crate::settlements::allocator::tests::{block, test_state};

fn cell(x: i32, z: i32) -> BlockPos {
    BlockPos { x, y: 201, z }
}

fn street() -> (
    TickState,
    crate::entities::EntitySlot,
    crate::entities::EntitySlot,
) {
    let mut state = test_state();
    let player = crate::settlements::allocator::tests::join_route_player(&mut state);
    let mover = crate::settlements::allocator::tests::villager(&mut state, centre(cell(6, 8)));
    (state, mover, player)
}

#[test]
fn route_window_keeps_both_half_widths_on_each_side_and_does_not_cull_height() {
    use crate::tick::solid_contact::prepare_route_players;

    let (mut state, mover, player) = street();
    state.entities.set_half_width(player, 0.625);
    let start = [-12.125, 202.25, -8.75];
    let width = 0.25;
    state.entities.set_pos(mover, start);
    state.entities.set_half_width(mover, width);
    for axis in [0, 2] {
        for sign in [-1.0, 1.0] {
            for (offset, kept) in [(0.0, false), (-0.0001, true), (0.0001, false)] {
                let mut pos = start;
                pos[1] = 128.0;
                pos[axis] = start[axis].floor() + sign * (48.0 + 1.0 + width + 0.625 + offset);
                state.entities.set_pos(player, pos);
                assert!(prepare_route_players(&mut state, mover, start, width, 48));
                assert_eq!(
                    !state.route_scratch.avoid_bodies.is_empty(),
                    kept,
                    "{pos:?}"
                );
            }
        }
    }
}

#[test]
fn a_jump_uses_grounded_route_height_and_no_search_inherits_an_obstacle() {
    use crate::tick::solid_contact::prepare_route_players;
    let (mut state, mover, player) = street();
    let start = [6.125, 202.2, 8.5];
    let end = cell(10, 8);
    state.entities.set_pos(mover, start);
    state.entities.set_ground(mover, false);
    let mut scratch = RouteScratch::default();
    let mut path = Vec::new();
    for (y, tight, found) in [
        (200.0, false, false),
        (204.0, false, true),
        (201.0, true, false),
    ] {
        // The centre lies beyond the last cell; neither half-width alone reaches it.
        state.entities.set_pos(player, [11.0625, y, 8.5]);
        state.tick_budget = Default::default();
        assert!(prepare_route_players(&mut state, mover, start, 0.3, 4));
        std::mem::swap(&mut state.route_scratch, &mut scratch);
        let mut ctx = RouteCtx::tick(&mut state, Consumer::Brain);
        if tight {
            let available = ctx
                .budget
                .allowance(ctx.dimension, ctx.consumer, Kind::PathNode);
            assert!(ctx.budget.try_charge(
                ctx.dimension,
                ctx.consumer,
                Kind::PathNode,
                available - 2
            ));
        }
        assert_eq!(
            grounded_start(&ctx, &mut scratch, start, 0.3, 1.95, true),
            cell(6, 8)
        );
        assert_eq!(
            find_path_limited_ctx(
                &mut ctx,
                &mut scratch,
                start,
                end,
                0.3,
                1.95,
                &mut path,
                Goal::Exact,
                4,
                4,
                true,
                usize::MAX
            ),
            found
        );
        if tight {
            assert_eq!(
                ctx.budget
                    .allowance(ctx.dimension, ctx.consumer, Kind::PathNode),
                0
            );
            assert_eq!(path, [cell(7, 8)]);
        }
        assert!(scratch.avoid_bodies.is_empty());
        state.tick_budget = Default::default();
        assert!(find_path_exact(
            &mut state,
            &mut scratch,
            start,
            end,
            0.3,
            1.95,
            &mut path
        ));
        assert_eq!(path, [cell(10, 8), cell(9, 8), cell(8, 8), cell(7, 8)]);
        std::mem::swap(&mut state.route_scratch, &mut scratch);
    }
}

#[test]
fn spectator_and_empty_world_do_not_disable_miss_replay() {
    use crate::tick::solid_contact::prepare_route_players;
    let (mut state, mover, player) = street();
    let start = state.entities.pos(mover);
    state.entities.set_pos(player, centre(cell(8, 8)));
    assert!(prepare_route_players(&mut state, mover, start, 0.3, 48));
    assert!(!state.route_scratch.avoid_bodies.is_empty());
    crate::tick::run_tick(
        &mut state,
        &[crate::boundary::PlayerInput::Command {
            connection: mc_domain::ConnectionId(1),
            command: "gamemode spectator".into(),
            permission_level: 4,
        }],
    );
    assert!(!prepare_route_players(&mut state, mover, start, 0.3, 48));
    assert!(state.route_scratch.avoid_bodies.is_empty());
    let (mut empty, _, resident) = crate::settlements::construction::tests::fixture();
    assert!(empty.players.is_empty());
    assert!(!prepare_route_players(&mut empty, resident, start, 0.3, 48));
}

#[test]
fn far_eligibility_rejects_replay_without_masking_later_local_players() {
    use crate::boundary::PlayerInput;
    use crate::tick::solid_contact::prepare_route_players;
    use mc_domain::ConnectionId;

    let (mut state, mover, first) = street();
    crate::tick::run_tick(
        &mut state,
        &[PlayerInput::Join {
            connection: ConnectionId(2),
            uuid: uuid::Uuid::from_u128(2),
            name: "SecondRoadUser".into(),
            permission_level: 4,
        }],
    );
    let second = {
        let mut players = state.entities.player_slots();
        assert_eq!(players.next(), Some(first));
        players.next().unwrap()
    };
    let start = centre(cell(6, 8));
    let near = centre(cell(8, 8));
    let far = centre(cell(200, 8));
    let prepare = |state: &mut TickState| prepare_route_players(state, mover, start, 0.3, 4);
    let spectate = |state: &mut TickState, connection| {
        crate::tick::run_tick(
            state,
            &[PlayerInput::Command {
                connection,
                command: "gamemode spectator".into(),
                permission_level: 4,
            }],
        );
    };
    state.entities.set_pos(first, far);
    state.entities.set_pos(second, near);
    assert!(prepare(&mut state));
    let obstacles = &state.route_scratch.avoid_bodies;
    assert_eq!(obstacles.len(), 1);
    assert_eq!(obstacles[0].0, near);

    spectate(&mut state, ConnectionId(2));
    state.entities.set_pos(first, far);
    state.entities.set_pos(second, near);
    assert!(prepare(&mut state));
    assert!(state.route_scratch.avoid_bodies.is_empty());

    spectate(&mut state, ConnectionId(1));
    assert!(!prepare(&mut state));
    assert!(state.route_scratch.avoid_bodies.is_empty());
}

#[test]
fn route_clearance_keeps_unknown_cells_distinct_from_resident_air() {
    let mut state = test_state();
    let negative = crate::boundary::ChunkPos { x: -1, z: -1 };
    state
        .world
        .ensure_blocking(&rustc_hash::FxHashMap::from_iter([(negative, 0)]));
    let slab = block(&state, "minecraft:stone_slab", &[("type", "bottom")]);
    let lava = block(&state, "minecraft:lava", &[]);
    let air = state.registry.states.air;
    let pos = cell(-2, -2);
    let point = [-1.5, 200.5, -1.5];
    state.world.set_block(-2, 200, -2, slab);
    for y in 201..=203 {
        state.world.set_block(-2, y, -2, air);
    }
    for (id, expected) in [(air, Some(point)), (lava, None), (air, Some(point))] {
        state.world.set_block(-2, 201, -2, id);
        for folded in [false, true] {
            if folded {
                state.world.fold_overlay();
            }
            let reader = state.world.physics_reader();
            for (x, y, z) in [
                (-2, 200, -2),
                (-2, 201, -2),
                (-2, 202, -2),
                (-2, 320, -2),
                (-33, 201, -2),
            ] {
                assert_eq!(
                    reader.resident_block_at(x, y, z),
                    state.world.block_at(x, y, z)
                );
            }
            assert_eq!(
                standing(&state.world, &state.registry, pos, 0.3, 1.95),
                expected
            );
        }
    }
    for p in [[-1.5, 319.0, -1.5], [-32.5, 201.0, -1.5]] {
        assert!(!clear_body_for_route(
            &state.world,
            &state.registry,
            p,
            0.3,
            1.95,
            true
        ));
    }
}

fn crossing(
    state: &mut TickState,
    cache: &mut RouteScratch,
    width: f64,
    limit: usize,
) -> (bool, usize, Vec<BlockPos>) {
    state.tick_budget = Default::default();
    let mut ctx = RouteCtx::tick(state, Consumer::Brain);
    let mut path = Vec::new();
    let before = ctx.budget.remaining(Kind::PathNode);
    let found = find_path_limited_ctx(
        &mut ctx,
        cache,
        centre(cell(6, 8)),
        cell(10, 8),
        width,
        1.95,
        &mut path,
        Goal::Exact,
        8,
        4,
        true,
        limit,
    );
    (found, before - ctx.budget.remaining(Kind::PathNode), path)
}

#[test]
fn wet_foot_breaks_the_direct_route_tie_but_a_wet_flank_does_not() {
    let mut state = test_state();
    let mut cache = RouteScratch::default();
    let water = block(&state, "minecraft:water", &[]);
    state.world.set_block(8, 201, 8, water);
    state.world.fold_overlay();
    // Equal dry alternatives: +z is inserted first. At three expansions the
    // closest popped cell is still the one immediately before the water.
    assert_eq!(
        crossing(&mut state, &mut cache, 0.3, 3),
        (false, 3, vec![cell(7, 8)])
    );
    let detour = vec![
        cell(10, 8),
        cell(10, 9),
        cell(9, 9),
        cell(8, 9),
        cell(7, 9),
        cell(7, 8),
    ];
    assert_eq!(crossing(&mut state, &mut cache, 0.3, 7), (true, 7, detour));

    // A pending edit moves the water out from under the centre, but still
    // inside the wider body's footprint. Reuse the same dimension scratch.
    state.world.set_block(8, 201, 8, state.registry.states.air);
    state.world.set_block(8, 201, 9, water);
    let direct = vec![cell(10, 8), cell(9, 8), cell(8, 8), cell(7, 8)];
    assert_eq!(crossing(&mut state, &mut cache, 0.7, 5), (true, 5, direct));
}

#[test]
fn interaction_clear_sees_pending_edits_and_rejects_unknown_neighbour_cells() {
    let mut state = test_state();
    let target = cell(10, 8);
    let from = [8.5, 201.0, 8.5];
    assert!(interaction_clear(
        &state.world,
        &state.registry,
        from,
        target
    ));
    // A pending full block across the eye-to-target ray must block before fold.
    state
        .world
        .set_block(9, 202, 8, state.registry.states.stone);
    assert!(!interaction_clear(
        &state.world,
        &state.registry,
        from,
        target
    ));
    state.world.fold_overlay();
    assert!(!interaction_clear(
        &state.world,
        &state.registry,
        from,
        target
    ));
    // A pending air edit clears the ray again before the next fold.
    state.world.set_block(9, 202, 8, state.registry.states.air);
    assert!(interaction_clear(
        &state.world,
        &state.registry,
        from,
        target
    ));
    state.world.fold_overlay();
    assert!(interaction_clear(
        &state.world,
        &state.registry,
        from,
        target
    ));
    // The target's own shape is excluded, but an unloaded neighbouring column
    // on the same ray is unknown and must refuse the interaction.
    state
        .world
        .set_block(10, 201, 8, state.registry.states.stone);
    state.world.fold_overlay();
    assert!(interaction_clear(
        &state.world,
        &state.registry,
        from,
        target
    ));
    assert!(!interaction_clear(
        &state.world,
        &state.registry,
        [14.5, 201.0, 8.5],
        cell(16, 8)
    ));
}

#[test]
fn clear_door_centres_do_not_prove_a_clear_hinge_crossing() {
    let mut state = test_state();
    let mut cache = RouteScratch::default();
    for facing in ["north", "east"] {
        for (y, half) in [(201, "lower"), (202, "upper")] {
            let door = block(
                &state,
                "minecraft:oak_door",
                &[("half", half), ("facing", facing), ("open", "false")],
            );
            state.world.set_block(8, y, 8, door);
        }
        // The opened panel misses the centre but blocks a midpoint only in
        // the north-facing case. Five expansions admit only a straight path.
        let (found, used, path) = crossing(&mut state, &mut cache, 0.3, 5);
        assert_eq!((found, used), (facing == "east", 5));
        if found {
            assert_eq!(path, [cell(10, 8), cell(9, 8), cell(8, 8), cell(7, 8)]);
        }
        state.world.fold_overlay();
    }
}
