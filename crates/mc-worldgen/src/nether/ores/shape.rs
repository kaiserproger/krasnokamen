//! Local crystal shapes. No terrain reads or retries: both chunks that cut
//! a deposit must see the same shape even when some blocks cannot grow.

use super::*;

pub(super) enum Shape {
    Vein,
    Scatter,
}

impl Shape {
    pub(super) fn reach(&self, size: i32) -> i32 {
        match self {
            Self::Vein => 2,
            Self::Scatter => size - 1,
        }
    }
}

impl OrePass {
    pub(super) fn grow(&self, rng: &mut LegacyRandom, mut emit: impl FnMut(i32, i32, i32)) {
        match self.shape {
            Shape::Vein => vein(rng, self.size, emit),
            Shape::Scatter => {
                // Size limits the number of fragments, not guaranteed yield.
                // A later fragment can break farther away on more axes. Grain
                // overlap is intentional: a duplicate does not get a new roll.
                let fragments = rng.next_int_bounded(self.size + 1);
                if fragments > 0 {
                    emit(0, 0, 0);
                }
                for shell in 1..fragments {
                    let mut offset = || {
                        let roll = rng.next_int_bounded(8);
                        let distance = (shell - roll / 2).max(0);
                        if roll & 1 == 0 { distance } else { -distance }
                    };
                    emit(offset(), offset(), offset());
                }
            }
        }
    }
}

// Compact, dipping ribbons. Each half of a 2x2 nucleus follows a different
// bedding height; pressure beyond a full 2x2x2 core can split its outer
// face into two independently tapering tips. A shear offsets the two ends
// in opposite directions. These are our dimensions, not a voxel quota.
fn vein(rng: &mut LegacyRandom, size: i32, mut emit: impl FnMut(i32, i32, i32)) {
    let swap = rng.next_boolean();
    let shear = if rng.next_boolean() {
        0
    } else if rng.next_boolean() {
        1
    } else {
        -1
    };
    let pressure = size - 8;
    let mut heights = [-rng.next_int_bounded(3), -rng.next_int_bounded(3)];
    let wings: [[bool; 2]; 2] =
        std::array::from_fn(|_| std::array::from_fn(|_| rng.next_int_bounded(8) < pressure));
    // A short seam cannot sustain the steepest dip without splitting in two.
    if (heights[0] - heights[1]).abs() == 2 && wings.contains(&[false, false]) {
        heights[0] = -1;
    }
    let mut put = |u, y, v| {
        if swap {
            emit(v, y, u);
        } else {
            emit(u, y, v);
        }
    };
    for (side, top) in heights.into_iter().enumerate() {
        let step = top - heights[1 - side];
        let u = side as i32 - 1;
        let sign = 2 * u + 1;
        let inner = top - i32::from(step > 0);
        let outer = top - i32::from(step <= 0);
        let tips = wings[side];
        // Grow a shoulder behind the leading edge of a sheared pair.
        let shift = if tips == [true, true] {
            shear * sign
        } else {
            0
        };
        if shift != 0 {
            let shoulder = if shift > 0 { 1 } else { -2 };
            put(u, inner, shoulder);
            if rng.next_int_bounded(8) < pressure {
                put(u, outer, shoulder);
            }
        }
        for (index, tip) in tips.into_iter().enumerate() {
            let v = index as i32 - 1;
            put(u, inner, v);
            if tip || rng.next_boolean() {
                put(u, outer, v);
            }
            if step == 2 || (step == 1 && tip && rng.next_boolean()) {
                put(u, top - 2, v);
            }
            if tip {
                let across = v + shift;
                put(u + sign, inner, across);
                if rng.next_int_bounded(8) < pressure {
                    put(u + sign, outer, across);
                }
            }
        }
    }
}
