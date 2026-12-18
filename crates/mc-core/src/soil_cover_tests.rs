use super::*;

fn speed(state: &mut TickState, value: &str) {
    state
        .gamerules
        .insert("random_tick_speed".into(), value.into());
}

fn cover(state: &mut TickState, player: EntityId, x: i32, name: &str) {
    near(state, player, x, Y, -2);
    give(state, player, name, 1);
    use_on(state, x, Y, 0, 1);
    let placed = at(state, x, Y + 1, 0);
    assert_eq!(
        state
            .registry
            .blocks
            .by_id(BlockStateId(placed))
            .unwrap()
            .block
            .id
            .path(),
        name,
        "cover must actually be placed"
    );
}

#[test]
fn shovel_path_reverts_one_block_tick_after_placing_solid_cover() {
    let (mut state, player) = setup();
    speed(&mut state, "0");
    let path = block(&state, "dirt_path", &[]);
    let dirt = state.registry.states.dirt;
    for (x, name, expected) in [
        (0, "stone", dirt),
        (1, "glass", dirt),
        (2, "oak_slab", dirt),
        (3, "oak_fence_gate", path),
        (4, "scaffolding", path),
        (5, "cobweb", dirt),
        (6, "glass_pane", dirt),
    ] {
        near(&mut state, player, x, Y, -2);
        give(&mut state, player, "iron_shovel", 1);
        use_on(&mut state, x, Y, 0, 1);
        assert_eq!(at(&state, x, Y, 0), path, "shovel");
        cover(&mut state, player, x, name);
        assert_eq!(at(&state, x, Y, 0), path, "{name}: not immediate");
        run(&mut state, 1);
        assert_eq!(at(&state, x, Y, 0), expected, "{name}: next block tick");
    }
}

#[test]
fn only_an_up_update_schedules_path_and_the_next_tick_publishes_dirt() {
    let (mut state, _) = setup();
    speed(&mut state, "0");
    let path = block(&state, "dirt_path", &[]);
    let glass = block(&state, "glass", &[]);
    put(&mut state, 0, Y, 0, path);
    put(&mut state, 0, Y + 1, 0, glass);
    put(&mut state, 2, Y, 0, path);
    let command = |text: &str| PlayerInput::Command {
        connection: ConnectionId(1),
        command: text.into(),
        permission_level: 4,
    };
    run_tick(
        &mut state,
        &[
            command("setblock 1 200 0 stone"),
            command("setblock 2 201 0 stone_slab[type=top]"),
        ],
    );
    assert_eq!(at(&state, 1, Y, 0), state.registry.states.stone);
    assert_eq!(
        at(&state, 2, Y + 1, 0),
        block(
            &state,
            "stone_slab",
            &[("type", "top"), ("waterlogged", "false")]
        )
    );
    assert_eq!(at(&state, 2, Y, 0), path);
    let (out, _, _) = run_tick(&mut state, &[]);
    assert_eq!(at(&state, 0, Y, 0), path, "side update only");
    let dirt = state.registry.states.dirt;
    assert_eq!(at(&state, 2, Y, 0), dirt);
    assert!(out.changes.blocks.iter().any(|change| {
        change.position == BlockPos { x: 2, y: Y, z: 0 } && change.state == dirt
    }));
}

#[test]
fn removing_cover_does_not_cancel_path_tick_but_replacing_path_does() {
    let (mut state, player) = setup();
    speed(&mut state, "0");
    state.players.get_mut(&player).unwrap().game_mode = crate::commands::GameMode::Creative;
    let path = block(&state, "dirt_path", &[]);
    let stone = state.registry.states.stone;
    let air = state.registry.states.air;
    for x in 0..=1 {
        put(&mut state, x, Y, 0, path);
        cover(&mut state, player, x, "stone");
        state.tick_control.set_frozen(true);
        dig(&mut state, x, Y + 1, 0);
        assert_eq!(at(&state, x, Y + 1, 0), air);
        assert_eq!(at(&state, x, Y, 0), path, "frozen simulation");
        if x == 1 {
            dig(&mut state, x, Y, 0);
            assert_eq!(at(&state, x, Y, 0), air);
            use_on(&mut state, x - 1, Y, 0, 5);
            assert_eq!(at(&state, x, Y, 0), stone);
        }
        state.tick_control.set_frozen(false);
        run(&mut state, 1);
        let expected = if x == 0 {
            state.registry.states.dirt
        } else {
            stone
        };
        assert_eq!(at(&state, x, Y, 0), expected, "after uncovering x={x}");
    }
}

#[test]
fn placing_path_item_below_existing_roof_resolves_immediately() {
    let (mut state, player) = setup();
    speed(&mut state, "0");
    let stone = state.registry.states.stone;
    put(&mut state, 0, Y + 2, 0, stone);
    near(&mut state, player, 0, Y, -2);
    let path = block(&state, "dirt_path", &[]);
    let carpet = block(&state, "white_carpet", &[]);
    put(&mut state, 2, Y + 2, 0, carpet);
    give(&mut state, player, "dirt_path", 3);
    use_on(&mut state, 0, Y, 0, 1);
    assert_eq!(held(&state, player).count, 2);
    assert_eq!(at(&state, 0, Y + 1, 0), state.registry.states.dirt);
    use_on(&mut state, 1, Y, 0, 1);
    assert_eq!(at(&state, 1, Y + 1, 0), path);
    use_on(&mut state, 2, Y, 0, 1);
    assert_eq!(at(&state, 2, Y + 1, 0), path, "thin carpet");
    assert_eq!(at(&state, 2, Y + 2, 0), carpet, "retains its support");
}

#[test]
fn carpet_stays_on_path_until_the_path_is_broken() {
    let (mut state, player) = setup();
    speed(&mut state, "0");
    let path = block(&state, "dirt_path", &[]);
    let carpet = block(&state, "white_carpet", &[]);
    put(&mut state, 0, Y, 0, path);
    cover(&mut state, player, 0, "white_carpet");
    run(&mut state, 2);
    assert_eq!(at(&state, 0, Y, 0), path);
    assert_eq!(at(&state, 0, Y + 1, 0), carpet);
    state.players.get_mut(&player).unwrap().game_mode = crate::commands::GameMode::Creative;
    dig(&mut state, 0, Y, 0);
    assert_eq!(at(&state, 0, Y, 0), state.registry.states.air);
    assert_eq!(at(&state, 0, Y + 1, 0), state.registry.states.air);
}

#[test]
fn grass_waits_for_random_tick_and_checks_the_current_cover() {
    let (mut state, player) = setup();
    speed(&mut state, "0");
    let grass = state.registry.states.grass_block;
    for (x, name) in [(0, "stone"), (1, "glass"), (2, "stone")] {
        put(&mut state, x, Y, 0, grass);
        cover(&mut state, player, x, name);
    }
    run(&mut state, 3);
    for x in 0..=2 {
        assert_eq!(at(&state, x, Y, 0), grass, "no random ticks");
    }
    state.players.get_mut(&player).unwrap().game_mode = crate::commands::GameMode::Creative;
    dig(&mut state, 2, Y + 1, 0);
    assert_eq!(at(&state, 2, Y + 1, 0), state.registry.states.air);
    speed(&mut state, FAST);
    run(&mut state, 10);
    assert_eq!(at(&state, 0, Y, 0), state.registry.states.dirt, "stone");
    assert_eq!(at(&state, 1, Y, 0), grass, "glass");
    assert_eq!(at(&state, 2, Y, 0), grass, "cover removed before sample");
}

#[test]
fn default_speed_kills_only_the_sampled_covered_grass() {
    let (mut state, player) = setup();
    let grass = state.registry.states.grass_block;
    let dirt = state.registry.states.dirt;
    // Seed 42, three draws/section. The first cell is drawn on tick 13,
    // the second on tick 16, in the very same section.
    for (x, z) in [(3, 7), (6, 9)] {
        put(&mut state, x, Y, z, grass);
        near(&mut state, player, x, Y, z - 2);
        give(&mut state, player, "stone", 1);
        use_on(&mut state, x, Y, z, 1);
        assert_eq!(at(&state, x, Y + 1, z), state.registry.states.stone);
    }
    run(&mut state, 10);
    assert_eq!(at(&state, 3, Y, 7), grass);
    assert_eq!(at(&state, 6, Y, 9), grass);
    run(&mut state, 1);
    assert_eq!(at(&state, 3, Y, 7), dirt);
    assert_eq!(at(&state, 6, Y, 9), grass);
    run(&mut state, 3);
    assert_eq!(at(&state, 6, Y, 9), dirt);
}

#[test]
fn snow_updates_the_surface_without_waiting_for_grass_decay() {
    let (mut state, player) = setup();
    speed(&mut state, "0");
    let grass = state.registry.states.grass_block;
    let snowy = block(&state, "grass_block", &[("snowy", "true")]);
    put(&mut state, 0, Y, 0, grass);
    cover(&mut state, player, 0, "snow");
    assert_eq!(at(&state, 0, Y, 0), snowy);
    speed(&mut state, FAST);
    run(&mut state, 10);
    assert_eq!(at(&state, 0, Y, 0), snowy, "one layer survives");
    speed(&mut state, "0");
    state.players.get_mut(&player).unwrap().game_mode = crate::commands::GameMode::Creative;
    dig(&mut state, 0, Y + 1, 0);
    assert_eq!(at(&state, 0, Y, 0), grass);
    cover(&mut state, player, 0, "snow_block");
    assert_eq!(at(&state, 0, Y, 0), snowy);
    speed(&mut state, FAST);
    run(&mut state, 10);
    assert_eq!(at(&state, 0, Y, 0), state.registry.states.dirt);
}

#[test]
fn new_grass_cannot_spread_into_shallow_water() {
    let (mut state, _) = setup();
    let grass = state.registry.states.grass_block;
    let flow = state.registry.states.water_levels[1];
    // Draw 388 attempts both targets before the first scheduled fluid tick.
    put(&mut state, 4, Y, 4, grass);
    // Fund the entire spread footprint so another draw cannot lower the flow.
    for x in 3..=5 {
        for z in 3..=5 {
            saturated(&mut state, x, z);
        }
    }
    put(&mut state, 3, Y + 1, 4, flow);
    speed(&mut state, FAST);
    run(&mut state, 1);
    assert_eq!(at(&state, 4, Y, 5), grass, "open target");
    assert_eq!(at(&state, 3, Y + 1, 4), flow);
    assert_eq!(
        state.world.hydro.soil.get(BlockPos { x: 4, y: Y, z: 5 }),
        Some(552)
    );
    assert_eq!(
        state.world.hydro.soil.get(BlockPos { x: 3, y: Y, z: 4 }),
        Some(576)
    );
    assert_eq!(at(&state, 3, Y, 4), state.registry.states.dirt);
}

#[test]
fn grass_checks_the_bottom_face_not_just_opacity() {
    let (mut state, player) = setup();
    speed(&mut state, "0");
    let grass = state.registry.states.grass_block;
    let dirt = state.registry.states.dirt;
    for x in 0..=3 {
        put(&mut state, x, Y, 0, grass);
    }
    cover(&mut state, player, 0, "oak_slab");
    cover(&mut state, player, 1, "oak_stairs");
    // The underside of a roof puts a top slab/stair into the empty cell.
    for (x, name) in [(2, "oak_slab"), (3, "oak_stairs")] {
        let stone = state.registry.states.stone;
        put(&mut state, x, Y + 2, 0, stone);
        near(&mut state, player, x, Y, -2);
        give(&mut state, player, name, 1);
        use_on(&mut state, x, Y + 2, 0, 0);
    }
    for x in 0..=3 {
        let key = if x % 2 == 0 { "type" } else { "half" };
        let half = if x < 2 { "bottom" } else { "top" };
        assert_eq!(
            mc_plants::properties::prop(&state.registry.blocks, at(&state, x, Y + 1, 0), key),
            Some(half)
        );
        assert_eq!(at(&state, x, Y, 0), grass);
    }
    speed(&mut state, FAST);
    run(&mut state, 10);
    for x in 0..=3 {
        assert_eq!(
            at(&state, x, Y, 0),
            if x < 2 { dirt } else { grass },
            "x={x}"
        );
    }
}

#[test]
fn grass_distinguishes_full_fluid_from_shallow_flow_and_thin_snow() {
    let (mut state, _) = setup();
    let grass = state.registry.states.grass_block;
    let dirt = state.registry.states.dirt;
    let states = &state.registry.states;
    let cases = [
        (states.water_levels[1], grass),
        (states.water_levels[0], dirt),
        (states.water_levels[8], dirt),
        (states.lava_levels[0], dirt),
        (
            block(
                &state,
                "oak_slab",
                &[("type", "top"), ("waterlogged", "true")],
            ),
            dirt,
        ),
        (block(&state, "snow", &[("layers", "1")]), grass),
        (block(&state, "snow", &[("layers", "2")]), dirt),
        (block(&state, "dirt_path", &[]), dirt),
        (block(&state, "farmland", &[("moisture", "7")]), dirt),
    ];
    for (x, (above, _)) in cases.iter().copied().enumerate() {
        state.world.set_block(x as i32, Y, 0, grass);
        state.world.set_block(x as i32, Y + 1, 0, above);
    }
    state.world.fold_overlay();
    // Sample every test cell in this fixed world before the first fluid update.
    speed(&mut state, "65536");
    run(&mut state, 1);
    for (x, (above, expected)) in cases.into_iter().enumerate() {
        assert_eq!(
            at(&state, x as i32, Y, 0),
            expected,
            "cover {above} at x={x}"
        );
    }
}
