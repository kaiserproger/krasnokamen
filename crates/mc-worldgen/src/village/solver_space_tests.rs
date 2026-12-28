use super::*;

fn block(x: i32, y: i32, z: i32) -> BlockPos {
    BlockPos { x, y, z }
}

fn root(limit: Aabb, first: Aabb) -> VoxelShape {
    VoxelShape::create(limit).join(&VoxelShape::create(first), BooleanOp::OnlyFirst)
}

#[test]
fn separated_root_preserves_the_grid_not_the_nominal_limit() {
    let grid = root(Aabb::of(0, 5, 0, 2, 7, 2), Aabb::of(1, 0, 1, 1, 0, 1));
    let mut free = FreeSpace::new(grid);
    let high = block(1, 5, 1);
    let low = block(1, 0, 1);
    assert!(!free.reserve(high, high));
    assert!(free.reserve(low, low));
    assert!(!free.reserve(low, low));
}

#[test]
fn reservations_match_incremental_grid_across_cuts_and_touching_faces() {
    let limit = Aabb::of(-3, -3, -3, 3, 3, 3);
    for mut grid in [
        VoxelShape::create(limit),
        VoxelShape::create(Aabb::of(0, 0, 0, 0, 0, 0)),
        root(limit, Aabb::of(-1, -1, -1, 1, 1, 1)),
        root(limit, Aabb::of(-4, -1, -4, 4, 1, 4)),
        root(limit, Aabb::of(-3, -3, -3, 3, 3, 3)),
        root(limit, Aabb::of(-5, -1, -1, -4, 1, 1)),
    ] {
        let mut free = FreeSpace::new(grid.clone());
        let mut check = |min: BlockPos, max: BlockPos| {
            let bb = Aabb::of(min.x, min.y, min.z, max.x, max.y, max.z);
            let fits = !VoxelShape::join_is_not_empty(
                &grid,
                &VoxelShape::create(bb.deflate(0.25)),
                BooleanOp::OnlySecond,
            );
            assert_eq!(free.reserve(min, max), fits, "{bb:?}");
            if fits {
                grid = grid.join_unoptimized(&VoxelShape::create(bb), BooleanOp::OnlyFirst);
            }
        };
        check(block(-3, -3, -3), block(-2, -2, 3));
        check(block(-2, -2, -2), block(3, -2, 2));
        check(block(-1, -3, -3), block(3, -2, 3));
        check(block(-1, 2, -2), block(1, 4, 1));
        check(block(-2, -1, -2), block(2, 1, 2));
        for x in -4..=4 {
            for y in -4..=4 {
                for z in -4..=4 {
                    let pos = block(x, y, z);
                    check(pos, pos);
                }
            }
        }
    }
}
