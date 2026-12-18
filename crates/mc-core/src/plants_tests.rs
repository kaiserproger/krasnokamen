// The rules-only tests live in mc-plants; these drive the tick and loot host.

use super::{Y, at, block, give, held, plant, put, setup, use_on};
use crate::boundary::BlockPos;

fn pos(x: i32, dy: i32, z: i32) -> BlockPos {
    BlockPos { x, y: Y + dy, z }
}

fn apply(state: &mut crate::tick::TickState, plan: mc_plants::rules::Plan) {
    assert!(
        plan.expects
            .iter()
            .all(|(pos, id)| state.world.block_at(pos.x, pos.y, pos.z) == Some(*id))
    );
    for (pos, id) in plan.writes {
        state.world.set_block(pos.x, pos.y, pos.z, id);
    }
    state.world.fold_overlay();
}

#[test]
fn nether_ground_cover_needs_soil_at_placement_and_after_digging() {
    let (mut state, player) = setup();
    let air = state.registry.states.air;
    for (name, bad, good) in [
        ("warped_roots", "warped_wart_block", "warped_nylium"),
        ("crimson_roots", "obsidian", "soul_soil"),
        ("nether_sprouts", "netherrack", "crimson_nylium"),
        ("warped_fungus", "soul_sand", "crimson_nylium"),
        ("crimson_fungus", "glowstone", "warped_nylium"),
    ] {
        plant(&mut state, 2, Y, 1, bad, &[]);
        give(&mut state, player, name, 1);
        use_on(&mut state, 2, Y, 1, 1);
        assert_eq!(at(&state, 2, Y + 1, 1), air, "{name} on {bad}");
        assert_eq!(held(&state, player).count, 1, "rejected {name}");
        plant(&mut state, 2, Y, 1, good, &[]);
        use_on(&mut state, 2, Y, 1, 1);
        assert_eq!(at(&state, 2, Y + 1, 1), block(&state, name, &[]), "{name}");
        assert!(held(&state, player).is_empty());
        super::dig(&mut state, 2, Y, 1);
        assert_eq!(at(&state, 2, Y, 1), air, "broke {good}");
        assert_eq!(at(&state, 2, Y + 1, 1), air, "floating {name}");
        if name == "warped_roots" {
            assert!(super::dropped(&state).contains(&(name.to_owned(), 1)));
        }
    }
}

#[test]
fn nether_twisting_vines_reject_roots() {
    let (mut state, player) = setup();
    plant(&mut state, 2, Y + 1, 1, "warped_roots", &[]);
    // Click a wall: clicking replaceable roots targets their own cell.
    plant(&mut state, 3, Y + 2, 1, "stone", &[]);
    give(&mut state, player, "twisting_vines", 1);
    use_on(&mut state, 3, Y + 2, 1, 4);
    assert_eq!(
        at(&state, 2, Y + 2, 1),
        state.registry.states.air,
        "roots are not a sturdy face"
    );
    assert_eq!(held(&state, player).count, 1);
}

#[test]
fn nether_twisting_vines_grow_on_wart_and_lose_the_column() {
    let (mut state, player) = setup();
    state
        .gamerules
        .insert("random_tick_speed".into(), "0".into());
    let air = state.registry.states.air;
    plant(&mut state, 2, Y + 1, 1, "warped_wart_block", &[]);
    give(&mut state, player, "twisting_vines", 1);
    use_on(&mut state, 2, Y + 1, 1, 1);
    assert!(held(&state, player).is_empty());
    give(&mut state, player, "bone_meal", 2);
    for _ in 0..2 {
        use_on(&mut state, 2, Y + 2, 1, 1);
    }
    let body = block(&state, "twisting_vines_plant", &[]);
    for dy in 2..=3 {
        assert_eq!(at(&state, 2, Y + dy, 1), body);
    }
    let tip = at(&state, 2, Y + 4, 1);
    assert_eq!(
        state
            .registry
            .blocks
            .by_id(mc_world::BlockStateId(tip))
            .unwrap()
            .block
            .id
            .path(),
        "twisting_vines"
    );
    super::dig(&mut state, 2, Y + 1, 1);
    assert_eq!(at(&state, 2, Y + 1, 1), air);
    for dy in 2..=4 {
        assert_ne!(at(&state, 2, Y + dy, 1), air, "early pop at +{dy}");
        super::run(&mut state, 1);
        assert_eq!(at(&state, 2, Y + dy, 1), air, "floating cell at +{dy}");
    }
}

#[test]
fn nether_twisting_vine_rechecks_restored_support_before_breaking() {
    let (mut state, _) = setup();
    state
        .gamerules
        .insert("random_tick_speed".into(), "0".into());
    plant(&mut state, 2, Y, 1, "warped_nylium", &[]);
    let vine = block(&state, "twisting_vines", &[("age", "12")]);
    put(&mut state, 2, Y + 1, 1, vine);
    super::dig(&mut state, 2, Y, 1);
    assert_eq!(at(&state, 2, Y, 1), state.registry.states.air);
    plant(&mut state, 2, Y, 1, "obsidian", &[]);
    super::run(&mut state, 1);
    assert_eq!(at(&state, 2, Y + 1, 1), vine);
}

#[test]
fn nether_old_unsupported_roots_wait_for_a_neighbor_update() {
    let (mut state, _) = setup();
    plant(&mut state, 2, Y, 1, "warped_wart_block", &[]);
    let roots = block(&state, "warped_roots", &[]);
    put(&mut state, 2, Y + 1, 1, roots);
    put(&mut state, 3, Y + 1, 2, roots);
    plant(&mut state, 2, Y + 1, 2, "stone", &[]);
    super::run(&mut state, 2);
    assert_eq!(at(&state, 2, Y + 1, 1), roots);
    super::dig(&mut state, 2, Y + 1, 2);
    assert_eq!(at(&state, 2, Y + 1, 1), state.registry.states.air);
    assert_eq!(at(&state, 3, Y + 1, 2), roots, "still supported by dirt");
    assert_eq!(super::dropped(&state), [("warped_roots".to_owned(), 1)]);
}

#[test]
fn nether_twisting_vine_respects_a_claim_created_before_the_due_tick() {
    let (mut state, _) = setup();
    let vine = block(&state, "twisting_vines", &[("age", "25")]);
    put(&mut state, 2, Y + 1, 1, vine);
    super::dig(&mut state, 2, Y, 1);
    assert_eq!(at(&state, 2, Y, 1), state.registry.states.air);
    assert_eq!(at(&state, 2, Y + 1, 1), vine);
    state.plugins.set_domain(
        "towns",
        "player-zones",
        serde_json::json!({
            "claim": {
                "dimension": "minecraft:overworld",
                "minimum": [2, Y + 1, 1],
                "maximum": [2, Y + 1, 1],
                "allowed_actors": [uuid::Uuid::nil().to_string()],
                "public_use": true
            }
        }),
    );
    crate::plugin_player::restore(&mut state).unwrap();
    super::run(&mut state, 1);
    assert_eq!(at(&state, 2, Y + 1, 1), vine);
}

#[test]
fn s9_sniffer_crops_pop_when_farmland_is_removed() {
    for (name, props) in [
        ("torchflower_crop", vec![("age", "0")]),
        ("pitcher_crop", vec![("age", "0"), ("half", "lower")]),
    ] {
        let (mut state, _) = setup();
        plant(&mut state, 2, Y, 2, "farmland", &[("moisture", "7")]);
        plant(&mut state, 2, Y + 1, 2, name, &props);
        let air = state.registry.states.air;
        put(&mut state, 2, Y, 2, air);
        crate::tick::blocks::neighbor_updates(
            &mut state,
            pos(2, 0, 2),
            &mut Vec::new(),
            &mut Vec::new(),
        );
        assert_eq!(at(&state, 2, Y + 1, 2), air, "{name}");
    }
}

#[test]
fn s9_propagules_pop_when_support_is_removed() {
    for hanging in [false, true] {
        let (mut state, _) = setup();
        let props = [
            ("age", "4"),
            ("hanging", if hanging { "true" } else { "false" }),
            ("stage", "0"),
            ("waterlogged", "false"),
        ];
        plant(&mut state, 2, Y + 1, 2, "mangrove_propagule", &props);
        let support_y = if hanging { Y + 2 } else { Y };
        let air = state.registry.states.air;
        put(&mut state, 2, support_y, 2, air);
        crate::tick::blocks::neighbor_updates(
            &mut state,
            BlockPos {
                x: 2,
                y: support_y,
                z: 2,
            },
            &mut Vec::new(),
            &mut Vec::new(),
        );
        assert_eq!(at(&state, 2, Y + 1, 2), air);
    }
}

#[test]
fn s9_floor_bell_pops_when_support_is_removed() {
    let (mut state, _) = setup();
    let stone = state.registry.states.stone;
    put(&mut state, 2, Y, 2, stone);
    plant(
        &mut state,
        2,
        Y + 1,
        2,
        "bell",
        &[
            ("attachment", "floor"),
            ("facing", "north"),
            ("powered", "false"),
        ],
    );
    let air = state.registry.states.air;
    put(&mut state, 2, Y, 2, air);
    crate::tick::blocks::neighbor_updates(
        &mut state,
        pos(2, 0, 2),
        &mut Vec::new(),
        &mut Vec::new(),
    );
    assert_eq!(at(&state, 2, Y + 1, 2), air);
}

#[test]
fn s9_double_wall_bell_becomes_single_before_last_support_is_removed() {
    let (mut state, _) = setup();
    let stone = state.registry.states.stone;
    put(&mut state, 2, Y + 1, 1, stone);
    put(&mut state, 2, Y + 1, 3, stone);
    plant(
        &mut state,
        2,
        Y + 1,
        2,
        "bell",
        &[
            ("attachment", "double_wall"),
            ("facing", "north"),
            ("powered", "false"),
        ],
    );
    let air = state.registry.states.air;
    put(&mut state, 2, Y + 1, 1, air);
    crate::tick::blocks::neighbor_updates(
        &mut state,
        pos(2, 1, 1),
        &mut Vec::new(),
        &mut Vec::new(),
    );
    assert_eq!(
        at(&state, 2, Y + 1, 2),
        block(
            &state,
            "bell",
            &[
                ("attachment", "single_wall"),
                ("facing", "south"),
                ("powered", "false")
            ]
        )
    );
    put(&mut state, 2, Y + 1, 3, air);
    crate::tick::blocks::neighbor_updates(
        &mut state,
        pos(2, 1, 3),
        &mut Vec::new(),
        &mut Vec::new(),
    );
    assert_eq!(at(&state, 2, Y + 1, 2), air);
}

#[test]
fn columns_obey_height_and_support_and_cascade_once() {
    let (mut state, _) = setup();
    let sand = block(&state, "sand", &[]);
    put(&mut state, 2, Y, 2, sand);
    plant(&mut state, 2, Y + 1, 2, "cactus", &[("age", "0")]);
    for dy in 1..3 {
        let id = block(&state, "cactus", &[("age", "15")]);
        let plan = state
            .registry
            .plant_rules()
            .random_growth(&state, pos(2, dy, 2), id, 0)
            .expect("cactus growth");
        apply(&mut state, plan);
    }
    let top = at(&state, 2, Y + 3, 2);
    assert!(
        state
            .registry
            .plant_rules()
            .random_growth(&state, pos(2, 3, 2), top, 0)
            .is_none()
    );
    let stone = state.registry.states.stone;
    put(&mut state, 3, Y + 1, 2, stone);
    assert!(
        !state
            .registry
            .plant_rules()
            .can_stand(&state, at(&state, 2, Y + 1, 2), pos(2, 1, 2))
    );
    let mut writes = Vec::new();
    let mut spawned = Vec::new();
    crate::tick::blocks::neighbor_updates(&mut state, pos(3, 1, 2), &mut writes, &mut spawned);
    for dy in 1..=3 {
        assert_eq!(at(&state, 2, Y + dy, 2), state.registry.states.air);
    }
    let first = spawned.len();
    crate::tick::blocks::neighbor_updates(&mut state, pos(3, 1, 2), &mut writes, &mut spawned);
    assert_eq!(spawned.len(), first, "no second loot credit");
}

#[test]
fn cane_needs_water_and_stops_at_three() {
    let (mut state, _) = setup();
    plant(&mut state, 2, Y + 1, 2, "sugar_cane", &[("age", "0")]);
    let id = at(&state, 2, Y + 1, 2);
    assert!(
        !state
            .registry
            .plant_rules()
            .can_stand(&state, id, pos(2, 1, 2))
    );
    let water = state.registry.states.water_levels[0];
    put(&mut state, 3, Y, 2, water);
    assert!(
        state
            .registry
            .plant_rules()
            .can_stand(&state, id, pos(2, 1, 2))
    );
    for dy in 1..3 {
        let id = block(&state, "sugar_cane", &[("age", "15")]);
        let plan = state
            .registry
            .plant_rules()
            .random_growth(&state, pos(2, dy, 2), id, 0)
            .unwrap();
        apply(&mut state, plan);
    }
    let id = at(&state, 2, Y + 3, 2);
    assert!(
        state
            .registry
            .plant_rules()
            .random_growth(&state, pos(2, 3, 2), id, 0)
            .is_none()
    );
    let air = state.registry.states.air;
    put(&mut state, 3, Y, 2, air);
    crate::tick::blocks::neighbor_updates(
        &mut state,
        pos(3, 0, 2),
        &mut Vec::new(),
        &mut Vec::new(),
    );
    assert_eq!(at(&state, 2, Y + 3, 2), air);
}

#[test]
fn stems_fruit_and_return_to_mature_after_fruit_breaks() {
    let (mut state, _) = setup();
    plant(&mut state, 2, Y, 2, "farmland", &[("moisture", "7")]);
    plant(&mut state, 2, Y + 1, 2, "melon_stem", &[("age", "7")]);
    let id = at(&state, 2, Y + 1, 2);
    let plan = state
        .registry
        .plant_rules()
        .random_growth(&state, pos(2, 1, 2), id, 0)
        .unwrap();
    apply(&mut state, plan);
    assert_eq!(at(&state, 2, Y + 1, 1), block(&state, "melon", &[]));
    assert_eq!(
        at(&state, 2, Y + 1, 2),
        block(&state, "attached_melon_stem", &[("facing", "north")])
    );
    let air = state.registry.states.air;
    put(&mut state, 2, Y + 1, 1, air);
    crate::tick::blocks::neighbor_updates(
        &mut state,
        pos(2, 1, 1),
        &mut Vec::new(),
        &mut Vec::new(),
    );
    assert_eq!(at(&state, 2, Y + 1, 2), id);
}

#[test]
fn blocked_tree_refuses_without_spending_bonemeal() {
    let (mut state, player) = setup();
    plant(&mut state, 1, Y + 1, 0, "spruce_sapling", &[("stage", "1")]);
    super::saturated(&mut state, 1, 0);
    let stone = state.registry.states.stone;
    put(&mut state, 1, Y + 2, 0, stone);
    give(&mut state, player, "bone_meal", 2);
    use_on(&mut state, 1, Y + 1, 0, 1);
    assert_eq!(held(&state, player).count, 2);
    assert_eq!(at(&state, 1, Y + 2, 0), stone);
}

#[test]
fn bonemeal_tree_and_stem_use_whole_plan_and_one_item() {
    let (mut state, player) = setup();
    state
        .gamerules
        .insert("random_tick_speed".into(), "0".into());
    plant(&mut state, 1, Y + 1, 0, "birch_sapling", &[("stage", "1")]);
    super::saturated(&mut state, 1, 0);
    give(&mut state, player, "bone_meal", 3);
    use_on(&mut state, 1, Y + 1, 0, 1);
    assert_eq!(
        at(&state, 1, Y + 1, 0),
        block(&state, "birch_log", &[("axis", "y")])
    );
    assert_eq!(held(&state, player).count, 2);
    let (mut state, player) = setup();
    state
        .gamerules
        .insert("random_tick_speed".into(), "0".into());
    plant(&mut state, 1, Y, 0, "farmland", &[("moisture", "7")]);
    plant(&mut state, 1, Y + 1, 0, "pumpkin_stem", &[("age", "6")]);
    super::saturated(&mut state, 1, 0);
    give(&mut state, player, "bone_meal", 3);
    use_on(&mut state, 1, Y + 1, 0, 1);
    assert_eq!(held(&state, player).count, 2);
    assert_eq!(at(&state, 1, Y + 1, -1), block(&state, "pumpkin", &[]));
    assert_eq!(
        at(&state, 1, Y + 1, 0),
        block(&state, "attached_pumpkin_stem", &[("facing", "north")])
    );
}

#[test]
fn native_random_sampler_reaches_extra_plants_and_support_cascade() {
    let (mut state, _) = setup();
    state
        .gamerules
        .insert("random_tick_speed".into(), super::FAST.into());
    plant(&mut state, 1, Y, 0, "soul_sand", &[]);
    plant(&mut state, 1, Y + 1, 0, "nether_wart", &[("age", "0")]);
    // Vanilla advances one age per received random tick gated 1/10 (pinned
    // 26.1.2 NetherWartBlock bytecode: nextInt(10) == 0); at accelerated
    // speed the wart must mature within a generous bound, not on an exact
    // tick — the old exact-age-3-at-20 oracle over-fit deterministic RNG.
    let mature = block(&state, "nether_wart", &[("age", "3")]);
    let mut grown = false;
    for _ in 0..200 {
        super::run(&mut state, 1);
        if at(&state, 1, Y + 1, 0) == mature {
            grown = true;
            break;
        }
    }
    assert!(grown, "accelerated wart matures");
    super::dig(&mut state, 1, Y, 0);
    assert_eq!(at(&state, 1, Y + 1, 0), state.registry.states.air);
}

#[test]
fn chorus_extends_branches_stops_and_loses_support() {
    let (mut state, _) = setup();
    plant(&mut state, 4, Y, 4, "end_stone", &[]);
    plant(&mut state, 4, Y + 1, 4, "chorus_flower", &[("age", "0")]);
    for dy in 1..=4 {
        let at = pos(4, dy, 4);
        let id = state.world.block_at(at.x, at.y, at.z).unwrap();
        let plan = state
            .registry
            .plant_rules()
            .random_growth(&state, at, id, 0)
            .expect("chorus extends");
        apply(&mut state, plan);
    }
    let at = pos(4, 5, 4);
    let id = state.world.block_at(at.x, at.y, at.z).unwrap();
    let plan = state
        .registry
        .plant_rules()
        .random_growth(&state, at, id, 0)
        .expect("chorus branches");
    apply(&mut state, plan);
    assert_eq!(
        mc_plants::properties::prop(
            &state.registry.blocks,
            super::at(&state, 3, Y + 5, 4),
            "age"
        ),
        Some("1")
    );
    plant(&mut state, 8, Y, 8, "end_stone", &[]);
    plant(&mut state, 8, Y + 1, 8, "chorus_flower", &[("age", "5")]);
    let dead = super::at(&state, 8, Y + 1, 8);
    assert!(
        state
            .registry
            .plant_rules()
            .random_growth(&state, pos(8, 1, 8), dead, 0)
            .is_none()
    );
    assert!(
        state
            .registry
            .plant_rules()
            .bonemeal(&state, pos(8, 1, 8), 0)
            .is_none()
    );
    let air = state.registry.states.air;
    put(&mut state, 4, Y, 4, air);
    crate::tick::blocks::neighbor_updates(
        &mut state,
        pos(4, 0, 4),
        &mut Vec::new(),
        &mut Vec::new(),
    );
    for dy in 1..=5 {
        assert_eq!(super::at(&state, 4, Y + dy, 4), air);
    }
    assert_eq!(super::at(&state, 3, Y + 5, 4), air);
}

#[test]
fn native_random_sampler_grows_chorus_flowers() {
    let (mut state, _) = setup();
    state
        .gamerules
        .insert("random_tick_speed".into(), super::FAST.into());
    plant(&mut state, 4, Y, 4, "end_stone", &[]);
    plant(&mut state, 4, Y + 1, 4, "chorus_flower", &[("age", "0")]);
    super::run(&mut state, 20);
    let id = state
        .registry
        .blocks
        .by_id(mc_world::BlockStateId(at(&state, 4, Y + 1, 4)))
        .unwrap();
    assert_eq!(id.block.id.path(), "chorus_plant");
}
