//! The running free space is the initial grid minus successful reservations.
//! Keep the actual grid, not an inferred bounding box: even the root join can
//! map separated operands to different coordinates than plain box subtraction.

use mc_world::BlockPos;

use super::{Aabb, BooleanOp, VoxelShape};

pub(super) struct FreeSpace {
    initial: VoxelShape,
    occupied: Vec<Aabb>,
}

impl FreeSpace {
    pub(super) fn new(initial: VoxelShape) -> Self {
        Self {
            initial,
            occupied: Vec::new(),
        }
    }

    /// Root and parent grids have integer planes. A quarter-deflated child
    /// therefore fits iff its whole block box fits: no distinct planes are
    /// within EPSILON. Every *accepted* subtraction stays inside the grid,
    /// so can only split its cells, never invoke a separated-axis merger.
    /// Testing each removed box directly avoids rebuilding the Cartesian
    /// product of all their split planes after every successful attachment.
    pub(super) fn reserve(&mut self, min: BlockPos, max: BlockPos) -> bool {
        let target = Aabb::of(min.x, min.y, min.z, max.x, max.y, max.z);
        let probe = target.deflate(0.25);
        if self.occupied.iter().rev().any(|b| {
            b.min_x < probe.max_x
                && b.max_x > probe.min_x
                && b.min_z < probe.max_z
                && b.max_z > probe.min_z
                && b.min_y < probe.max_y
                && b.max_y > probe.min_y
        }) || VoxelShape::join_is_not_empty(
            &self.initial,
            &VoxelShape::create(probe),
            BooleanOp::OnlySecond,
        ) {
            return false;
        }
        self.occupied.push(target);
        true
    }
}
