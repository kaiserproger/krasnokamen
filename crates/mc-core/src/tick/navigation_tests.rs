use super::*;
use crate::settlements::allocator::tests::{block, test_state};

fn cell(x: i32, z: i32) -> BlockPos {
    BlockPos { x, y: 201, z }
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
