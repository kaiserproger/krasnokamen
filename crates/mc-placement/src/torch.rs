use mc_data::block_facts::{SturdyFace, has_center_sturdy_face, has_full_sturdy_face};
use mc_world::BlockState;

use super::{
    Block, BlockPos, BlockRegistry, BlockStateId, Click, Face, Reads, mth, set, step, wall_variant,
};

pub(super) fn is_standing(path: &str) -> bool {
    matches!(
        path,
        "torch" | "soul_torch" | "redstone_torch" | "copper_torch"
    )
}

pub(super) fn floor_supported(block: &BlockState) -> bool {
    let id = &block.block.id;
    has_center_sturdy_face(block.id.0, id, &block.properties, SturdyFace::Up)
        || id.path().ends_with("_fence")
        || id.path().ends_with("_wall")
}

pub(super) fn placement(
    blocks: &BlockRegistry,
    item: &Block,
    click: &Click,
    target: BlockPos,
    reads: &Reads<'_>,
) -> Option<u32> {
    let mut directions = ordered_directions(click);
    if target != click.clicked {
        let toward_clicked = click.face.opposite();
        let index = directions.iter().position(|&face| face == toward_clicked)?;
        directions[..=index].rotate_right(1);
    }
    let support = |face| blocks.by_id(BlockStateId((reads.block_at)(step(target, face))?));
    let floor = || floor_supported(support(Face::Down)?).then_some(item.default.0);
    let wall = || {
        let block = wall_variant(blocks, &item.id)?;
        let facing = directions.into_iter().find_map(|toward| {
            let (facing, face) = match toward {
                Face::North => (Face::South, SturdyFace::South),
                Face::South => (Face::North, SturdyFace::North),
                Face::West => (Face::East, SturdyFace::East),
                Face::East => (Face::West, SturdyFace::West),
                _ => return None,
            };
            let at = support(toward)?;
            has_full_sturdy_face(at.id.0, &at.block.id, &at.properties, face).then_some(facing)
        })?;
        let mut props = blocks.by_id(block.default)?.properties.clone();
        set(&mut props, "facing", facing.name());
        Some(blocks.by_name_and_props(&block.id, &props)?.0)
    };
    // StandingAndWallBlockItem compares DOWN with the first horizontal direction.
    // The wall state itself can use any of the horizontal supports.
    if directions.into_iter().find(|&face| face != Face::Up) == Some(Face::Down) {
        floor().or_else(wall)
    } else {
        wall().or_else(floor)
    }
}

fn ordered_directions(click: &Click) -> [Face; 6] {
    // Direction.orderedByNearest uses strict comparisons in this order for ties.
    let yaw = f64::from((-click.yaw).to_radians());
    let pitch = f64::from(click.pitch.to_radians());
    let (x, y, z) = (mth::sin(yaw), mth::sin(pitch), mth::cos(yaw));
    let (east_west, up_down, south_north) = (
        if x > 0.0 { Face::East } else { Face::West },
        if y < 0.0 { Face::Up } else { Face::Down },
        if z > 0.0 { Face::South } else { Face::North },
    );
    let cos_pitch = mth::cos(pitch);
    let (x, y, z) = (x.abs(), y.abs(), z.abs());
    let (projected_x, projected_z) = (x * cos_pitch, z * cos_pitch);
    let (a, b, c) = if x > z {
        if y > projected_x {
            (up_down, east_west, south_north)
        } else if projected_z > y {
            (east_west, south_north, up_down)
        } else {
            (east_west, up_down, south_north)
        }
    } else if y > projected_z {
        (up_down, south_north, east_west)
    } else if projected_x > y {
        (south_north, east_west, up_down)
    } else {
        (south_north, up_down, east_west)
    };
    [a, b, c, c.opposite(), b.opposite(), a.opposite()]
}
