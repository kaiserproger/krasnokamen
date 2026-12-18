use super::{BlockPos, Face, World};
use crate::{break_state, shape_updates, support, support_changed, supported};
use mc_data::blocks::POINTED_DRIPSTONE;

fn at(y: i32) -> BlockPos {
    BlockPos { x: 0, y, z: 0 }
}

impl World {
    fn pointed(&self, direction: &str, thickness: &str, wet: bool) -> u32 {
        self.state(
            POINTED_DRIPSTONE,
            &[
                ("vertical_direction", direction),
                ("thickness", thickness),
                ("waterlogged", if wet { "true" } else { "false" }),
            ],
        )
    }

    fn extend_column(&mut self, y: i32, face: Face) {
        let writes = self
            .place(POINTED_DRIPSTONE, (0, y, 0), face, 0.5, 0.0)
            .expect("supported placement");
        assert_eq!(writes[0].0, (0, y + face.offset()[1], 0));
        self.extra.extend(writes);
    }

    fn settle(&mut self, mut writes: Vec<(BlockPos, u32)>) {
        assert_eq!(
            shape_updates(&self.registry.blocks, &mut writes, &|pos| {
                Some(self.block_at(pos))
            }),
            Some(())
        );
        for (pos, id) in writes {
            self.extra.insert((pos.x, pos.y, pos.z), id);
        }
    }

    fn break_segment(&mut self, y: i32) {
        let replacement = break_state(
            &self.registry.blocks,
            self.block_at(at(y)),
            self.registry.states.air,
            self.registry.states.water,
        );
        self.settle(vec![(at(y), replacement)]);
    }
}

#[test]
fn ceiling_above_cauldron_places_one_dry_down_tip() {
    let mut world = World::new();
    world.extra.insert((0, 3, 0), world.registry.states.stone);
    world.extra.insert((0, 1, 0), world.state("cauldron", &[]));
    let down = world.pointed("down", "tip", false);
    for pitch in [-70.0, 0.0, 25.0] {
        world.pitch = pitch;
        assert_eq!(
            world.place(POINTED_DRIPSTONE, (0, 3, 0), Face::Down, 0.0, 0.0),
            Some(vec![((0, 2, 0), down)])
        );
    }
    let registry = &world.registry;
    assert_eq!(
        support(&registry.blocks, &registry.tags, at(2), down),
        Some(at(3))
    );
    for y in [1, 3] {
        assert_eq!(
            support_changed(&registry.blocks, &registry.tags, at(2), down, at(y)),
            y == 3
        );
    }
    assert!(supported(
        &registry.blocks,
        &registry.tags,
        at(2),
        down,
        &|p| Some(world.block_at(p))
    ));
    world.extra.remove(&(0, 3, 0));
    assert_eq!(
        world.place(POINTED_DRIPSTONE, (0, 1, 0), Face::Up, 1.0, 0.0),
        None
    );
}

#[test]
fn vertical_look_orders_valid_anchors_and_rejects_partial_faces() {
    let mut world = World::new();
    world.extra.insert((1, 2, 0), world.registry.states.stone);
    let side = |world: &World| world.place(POINTED_DRIPSTONE, (1, 2, 0), Face::West, 0.5, 0.0);
    assert_eq!(side(&world), None);
    world
        .extra
        .insert((0, 3, 0), world.state("oak_slab", &[("type", "top")]));
    world.extra.insert((0, 1, 0), world.state("oak_fence", &[]));
    assert_eq!(side(&world), None);
    world.extra.insert((0, 1, 0), world.registry.states.stone);
    world.pitch = -1.0;
    assert_eq!(
        side(&world),
        Some(vec![((0, 2, 0), world.pointed("up", "tip", false))])
    );
    world.extra.insert((0, 3, 0), world.registry.states.stone);
    for (pitch, direction) in [(-0.1, "down"), (0.0, "up"), (0.1, "up")] {
        world.pitch = pitch;
        assert_eq!(
            side(&world),
            Some(vec![((0, 2, 0), world.pointed(direction, "tip", false))])
        );
    }
    let up = world.pointed("up", "tip", false);
    let down = world.pointed("down", "tip", false);
    for (anchor, valid) in [
        (up, true),
        (down, false),
        (world.registry.states.air, false),
    ] {
        assert_eq!(
            supported(
                &world.registry.blocks,
                &world.registry.tags,
                at(2),
                up,
                &|p| (p == at(1)).then_some(anchor)
            ),
            valid
        );
    }
}

#[test]
fn extending_and_breaking_moves_the_frustum_in_both_directions() {
    let profiles: &[&[&str]] = &[
        &["tip"],
        &["frustum", "tip"],
        &["base", "frustum", "tip"],
        &["base", "middle", "frustum", "tip"],
        &["base", "middle", "middle", "frustum", "tip"],
    ];
    for (root, face, direction) in [(0, Face::Up, "up"), (7, Face::Down, "down")] {
        let mut world = World::new();
        world
            .extra
            .insert((0, root, 0), world.registry.states.stone);
        let y = |i: usize| root + face.offset()[1] * (i as i32 + 1);
        let check = |world: &World, profile: &[&str]| {
            for (index, thickness) in profile.iter().enumerate() {
                assert_eq!(
                    world.block_at(at(y(index))),
                    world.pointed(direction, thickness, false),
                    "{direction} {profile:?} segment {index}"
                );
            }
        };
        for (i, profile) in profiles.iter().enumerate() {
            world.extend_column(y(i) - face.offset()[1], face);
            check(&world, profile);
        }
        for i in (1..profiles.len()).rev() {
            world.break_segment(y(i));
            check(&world, profiles[i - 1]);
        }
    }
}

#[test]
fn opposing_tips_merge_unless_sneaking_and_split_on_break() {
    for sneaking in [false, true] {
        let mut world = World::new();
        world.extra.insert((0, 4, 0), world.registry.states.stone);
        world.extra.insert((0, 1, 0), world.registry.states.water);
        world.extend_column(0, Face::Up);
        world.extend_column(4, Face::Down);
        world.pitch = -5.0;
        world.sneaking = sneaking;
        world.extend_column(3, Face::Down);
        let tip = if sneaking { "tip" } else { "tip_merge" };
        let pair = [
            world.pointed("up", tip, true),
            world.pointed("down", tip, false),
        ];
        assert_eq!(
            world.block_at(at(3)),
            world.pointed("down", "frustum", false)
        );
        assert_eq!([world.block_at(at(1)), world.block_at(at(2))], pair);
        world.settle(vec![(at(2), pair[1])]);
        assert_eq!([world.block_at(at(1)), world.block_at(at(2))], pair);
        world.break_segment(1);
        assert_eq!(world.block_at(at(1)), world.registry.states.water);
        assert_eq!(world.block_at(at(2)), world.pointed("down", "tip", false));
        world.break_segment(2);
        assert_eq!(world.block_at(at(3)), world.pointed("down", "tip", false));

        world.pitch = 5.0;
        world.extend_column(0, Face::Up);
        world.extend_column(1, Face::Up);
        assert_eq!(world.block_at(at(1)), world.pointed("up", "frustum", true));
        assert_eq!(world.block_at(at(2)), world.pointed("up", tip, false));
        assert_eq!(world.block_at(at(3)), world.pointed("down", tip, false));
        world.break_segment(3);
        assert_eq!(world.block_at(at(2)), world.pointed("up", "tip", false));
    }
}

#[test]
fn batch_removal_reads_the_after_image_and_keeps_water_in_the_column() {
    let mut world = World::new();
    world.extra.insert((0, 5, 0), world.registry.states.stone);
    world.extra.insert((0, 4, 0), world.registry.states.water);
    for y in (2..=5).rev() {
        world.extend_column(y, Face::Down);
    }
    assert_eq!(world.block_at(at(4)), world.pointed("down", "base", true));
    let mut removals = vec![
        (at(1), world.registry.states.air),
        (at(2), world.registry.states.air),
    ];
    removals.extend((1..=8).map(|x| (BlockPos { x, ..at(1) }, world.registry.states.stone)));
    world.settle(removals);
    assert_eq!(world.block_at(at(3)), world.pointed("down", "tip", false));
    assert_eq!(
        world.block_at(at(4)),
        world.pointed("down", "frustum", true)
    );
    world.break_segment(3);
    assert_eq!(world.block_at(at(4)), world.pointed("down", "tip", true));
    world.break_segment(4);
    assert_eq!(world.block_at(at(4)), world.registry.states.water);
}
