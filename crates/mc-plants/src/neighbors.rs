//! Ordered horizontal and face-adjacent cells for growth and support.

use mc_world::BlockPos;

#[inline]
pub fn horizontal(at: BlockPos) -> [BlockPos; 4] {
    [
        BlockPos { x: at.x - 1, ..at },
        BlockPos { x: at.x + 1, ..at },
        BlockPos { z: at.z - 1, ..at },
        BlockPos { z: at.z + 1, ..at },
    ]
}

#[inline]
pub fn neighbours(at: BlockPos) -> [BlockPos; 6] {
    let [a, b, c, d] = horizontal(at);
    [
        a,
        b,
        c,
        d,
        BlockPos { y: at.y - 1, ..at },
        BlockPos { y: at.y + 1, ..at },
    ]
}
