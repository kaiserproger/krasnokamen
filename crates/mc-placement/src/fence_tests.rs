use super::World;
use crate::{Face, shape_updates, use_block};
use mc_world::BlockPos;

type Cells = Vec<((i32, i32, i32), u32)>;
type ConnectionCase<'a> = (&'a str, &'a [(&'a str, &'a str)], bool);

fn position(x: i32, y: i32, z: i32) -> BlockPos {
    BlockPos { x, y, z }
}

fn property(world: &World, pos: BlockPos, name: &str) -> String {
    let id = world.block_at(pos);
    let state = world
        .registry
        .blocks
        .by_id(mc_world::BlockStateId(id))
        .expect("resolved block state");
    state
        .properties
        .iter()
        .find(|(key, _)| key == name)
        .unwrap_or_else(|| panic!("state has no property {name}"))
        .1
        .clone()
}

fn run_shape_updates(world: &World, writes: &mut Vec<(BlockPos, u32)>) {
    let block_at = |pos| Some(world.block_at(pos));
    assert_eq!(
        shape_updates(&world.registry.blocks, writes, &block_at),
        Some(())
    );
}

fn apply_world(world: &mut World, writes: impl IntoIterator<Item = (BlockPos, u32)>) {
    for (pos, state) in writes {
        world.extra.insert((pos.x, pos.y, pos.z), state);
    }
}

fn apply_placed(world: &mut World, cells: Cells) {
    for (pos, state) in cells {
        world.extra.insert(pos, state);
    }
}

fn check_pair(
    first: &str,
    first_props: &[(&str, &str)],
    second: &str,
    second_props: &[(&str, &str)],
    first_property: &str,
    first_want: &str,
    second_property: Option<(&str, &str)>,
) {
    let mut world = World::new();
    let first_state = world.state(first, first_props);
    let second_state = world.state(second, second_props);
    let first_pos = position(0, 1, 0);
    let second_pos = position(1, 1, 0);
    world.extra.insert((0, 1, 0), first_state);
    world.extra.insert((1, 1, 0), second_state);
    let mut writes = vec![(second_pos, second_state)];
    run_shape_updates(&world, &mut writes);
    apply_world(&mut world, writes);
    assert_eq!(
        property(&world, first_pos, first_property),
        first_want,
        "{first} beside {second}"
    );
    if let Some((name, want)) = second_property {
        assert_eq!(
            property(&world, second_pos, name),
            want,
            "{second} beside {first}"
        );
    }
}

#[test]
fn gate_swing_preserves_fence_connections_in_both_orientations() {
    let gate_pos = position(0, 1, 0);
    for (facing, sides, yaw, swung) in [
        ("north", [Face::West, Face::East], 0.0_f32, "south"),
        ("east", [Face::North, Face::South], 90.0_f32, "west"),
    ] {
        let mut world = World::new();
        let closed = world.state(
            "minecraft:oak_fence_gate",
            &[("facing", facing), ("open", "false"), ("in_wall", "false")],
        );
        let fence = world.state("minecraft:oak_fence", &[]);
        world.extra.insert((0, 1, 0), closed);
        let mut side_positions = Vec::new();
        for side in sides {
            let [dx, dy, dz] = side.offset();
            let pos = position(dx, 1 + dy, dz);
            world.extra.insert((pos.x, pos.y, pos.z), fence);
            side_positions.push((pos, side));
        }
        let mut writes = vec![(gate_pos, closed)];
        run_shape_updates(&world, &mut writes);
        apply_world(&mut world, writes);
        for &(pos, side) in &side_positions {
            assert_eq!(
                property(&world, pos, side.opposite().name()),
                "true",
                "placing a {facing}-facing gate connects the {side:?} fence"
            );
        }

        let opened = use_block(&world.registry.blocks, gate_pos, yaw, &|pos| {
            Some(world.block_at(pos))
        })
        .expect("fence gate opens by hand");
        assert_eq!(opened.len(), 1);
        let mut writes = opened;
        run_shape_updates(&world, &mut writes);
        apply_world(&mut world, writes);
        assert_eq!(property(&world, gate_pos, "open"), "true");
        assert_eq!(property(&world, gate_pos, "facing"), swung);
        for &(pos, side) in &side_positions {
            assert_eq!(
                property(&world, pos, side.opposite().name()),
                "true",
                "opening a {facing}-facing gate keeps the {side:?} fence connected"
            );
        }

        let closed_again = use_block(&world.registry.blocks, gate_pos, yaw, &|pos| {
            Some(world.block_at(pos))
        })
        .expect("fence gate closes by hand");
        assert_eq!(closed_again.len(), 1);
        let mut writes = closed_again;
        run_shape_updates(&world, &mut writes);
        apply_world(&mut world, writes);
        assert_eq!(property(&world, gate_pos, "open"), "false");
        assert_eq!(property(&world, gate_pos, "facing"), swung);
        for &(pos, side) in &side_positions {
            assert_eq!(
                property(&world, pos, side.opposite().name()),
                "true",
                "closing a {facing}-facing gate keeps the {side:?} fence connected"
            );
        }
    }
}

#[test]
fn adjacent_fence_connections_match_vanilla_support_and_exceptions() {
    let fence_pos = position(0, 1, 0);
    let east = position(1, 1, 0);
    let cases: [ConnectionCase<'_>; 17] = [
        ("minecraft:stone", &[], true),
        ("minecraft:oak_planks", &[], true),
        ("minecraft:soul_sand", &[], true),
        ("minecraft:mud", &[], true),
        ("minecraft:spruce_fence", &[], true),
        ("minecraft:oak_fence_gate", &[("facing", "north")], true),
        ("minecraft:oak_leaves", &[], false),
        ("minecraft:barrier", &[], false),
        ("minecraft:carved_pumpkin", &[], false),
        ("minecraft:jack_o_lantern", &[], false),
        ("minecraft:melon", &[], false),
        ("minecraft:pumpkin", &[], false),
        ("minecraft:white_shulker_box", &[], false),
        ("minecraft:iron_bars", &[], false),
        ("minecraft:glass_pane", &[], false),
        ("minecraft:cobblestone_wall", &[], false),
        ("minecraft:oak_fence_gate", &[("facing", "east")], false),
    ];
    for (name, props, connected) in cases {
        let mut world = World::new();
        let fence = world.state("minecraft:oak_fence", &[]);
        world.extra.insert((0, 1, 0), fence);
        let neighbor = world.state(name, props);
        world.extra.insert((1, 1, 0), neighbor);
        let mut writes = vec![(east, neighbor)];
        run_shape_updates(&world, &mut writes);
        apply_world(&mut world, writes);
        assert_eq!(
            property(&world, fence_pos, "east"),
            if connected { "true" } else { "false" },
            "{name} {props:?} beside an oak fence"
        );
    }
}

#[test]
fn wall_bar_and_pane_connections_match_vanilla_exceptions() {
    check_pair(
        "minecraft:cobblestone_wall",
        &[],
        "minecraft:glass_pane",
        &[],
        "east",
        "low",
        Some(("west", "true")),
    );
    check_pair(
        "minecraft:cobblestone_wall",
        &[],
        "minecraft:iron_bars",
        &[],
        "east",
        "low",
        Some(("west", "true")),
    );
    check_pair(
        "minecraft:glass_pane",
        &[],
        "minecraft:cobblestone_wall",
        &[],
        "east",
        "true",
        Some(("west", "low")),
    );
    check_pair(
        "minecraft:cobblestone_wall",
        &[],
        "minecraft:soul_sand",
        &[],
        "east",
        "low",
        None,
    );
    check_pair(
        "minecraft:cobblestone_wall",
        &[],
        "minecraft:oak_leaves",
        &[],
        "east",
        "none",
        None,
    );
    check_pair(
        "minecraft:glass_pane",
        &[],
        "minecraft:soul_sand",
        &[],
        "east",
        "true",
        None,
    );
    check_pair(
        "minecraft:glass_pane",
        &[],
        "minecraft:oak_leaves",
        &[],
        "east",
        "false",
        None,
    );
    check_pair(
        "minecraft:glass_pane",
        &[],
        "minecraft:oak_fence_gate",
        &[("facing", "north")],
        "east",
        "false",
        Some(("in_wall", "false")),
    );
}

#[test]
fn gate_in_wall_tracks_perpendicular_walls() {
    let gate_pos = position(0, 1, 0);
    let east = position(1, 1, 0);
    let north = position(0, 1, -1);
    let mut world = World::new();
    let gate = world.state(
        "minecraft:oak_fence_gate",
        &[("facing", "south"), ("open", "false"), ("in_wall", "false")],
    );
    world.extra.insert((0, 1, 0), gate);
    let wall = world.state("minecraft:cobblestone_wall", &[]);
    let mut writes = vec![(east, wall)];
    run_shape_updates(&world, &mut writes);
    apply_world(&mut world, writes);
    assert_eq!(property(&world, gate_pos, "in_wall"), "true");
    assert_eq!(property(&world, east, "west"), "low");

    let mut writes = vec![(east, world.registry.states.air)];
    run_shape_updates(&world, &mut writes);
    apply_world(&mut world, writes);
    assert_eq!(property(&world, gate_pos, "in_wall"), "false");

    let mut writes = vec![(north, wall)];
    run_shape_updates(&world, &mut writes);
    apply_world(&mut world, writes);
    assert_eq!(
        property(&world, gate_pos, "in_wall"),
        "false",
        "a wall along the gate's facing axis does not lower the gate"
    );
}

#[test]
fn placed_gate_and_wall_update_both_sides_in_both_orientations() {
    for (yaw, wall_positions) in [
        (0.0_f32, [((-1, 1, 0), "east"), ((1, 1, 0), "west")]),
        (90.0_f32, [((0, 1, -1), "south"), ((0, 1, 1), "north")]),
    ] {
        let mut world = World::new();
        let wall = world.state("minecraft:cobblestone_wall", &[]);
        for &((x, y, z), _) in &wall_positions {
            world.extra.insert((x, y, z), wall);
        }
        let cells = world
            .place("minecraft:oak_fence_gate", (0, 0, 0), Face::Up, 1.0, yaw)
            .expect("gate places between walls");
        apply_placed(&mut world, cells);
        let gate_pos = position(0, 1, 0);
        assert_eq!(property(&world, gate_pos, "in_wall"), "true");
        assert_eq!(property(&world, gate_pos, "open"), "false");
        for &((x, y, z), side) in &wall_positions {
            assert_eq!(property(&world, position(x, y, z), side), "low");
        }
    }

    let mut world = World::new();
    let gate = world.state(
        "minecraft:oak_fence_gate",
        &[("facing", "south"), ("open", "false"), ("in_wall", "false")],
    );
    world.extra.insert((0, 1, 0), gate);
    let cells = world
        .place("minecraft:cobblestone_wall", (1, 0, 0), Face::Up, 1.0, 0.0)
        .expect("wall places beside gate");
    apply_placed(&mut world, cells);
    assert_eq!(property(&world, position(0, 1, 0), "in_wall"), "true");
    assert_eq!(property(&world, position(1, 1, 0), "west"), "low");
}

#[test]
fn placed_pane_and_wall_connect_and_placing_leaves_does_not_join_fence() {
    let mut world = World::new();
    let wall = world.state("minecraft:cobblestone_wall", &[]);
    world.extra.insert((0, 1, 0), wall);
    let cells = world
        .place("minecraft:glass_pane", (1, 0, 0), Face::Up, 1.0, 0.0)
        .expect("pane places beside wall");
    apply_placed(&mut world, cells);
    assert_eq!(property(&world, position(0, 1, 0), "east"), "low");
    assert_eq!(property(&world, position(1, 1, 0), "west"), "true");

    let mut world = World::new();
    let pane = world.state("minecraft:glass_pane", &[]);
    world.extra.insert((0, 1, 0), pane);
    let cells = world
        .place("minecraft:cobblestone_wall", (1, 0, 0), Face::Up, 1.0, 0.0)
        .expect("wall places beside pane");
    apply_placed(&mut world, cells);
    assert_eq!(property(&world, position(0, 1, 0), "east"), "true");
    assert_eq!(property(&world, position(1, 1, 0), "west"), "low");

    let mut world = World::new();
    let fence = world.state("minecraft:oak_fence", &[]);
    world.extra.insert((0, 1, 0), fence);
    let cells = world
        .place("minecraft:oak_leaves", (1, 0, 0), Face::Up, 1.0, 0.0)
        .expect("leaves place beside fence");
    apply_placed(&mut world, cells);
    assert_eq!(property(&world, position(0, 1, 0), "east"), "false");
}
