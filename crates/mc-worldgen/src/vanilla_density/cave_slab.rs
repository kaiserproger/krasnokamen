//! Outside the vertical reach of a cave, its distance term alone can
//! saturate the clamp. No field value below the clamp is approximated.
use super::*;

#[derive(Clone, Copy)]
pub(in crate::vanilla_density::evaluate) struct CaveSlab {
    pub(in crate::vanilla_density::evaluate) clamp: Id,
    distance: Id,
    floor: f32,
}

impl CaveSlab {
    // Inspect only bounded arithmetic and single-octave noise leaves before
    // asking for intervals. Don't walk arbitrary packs or lazy choices.
    fn simple(runtime: &DensityRuntime, id: Id, depth: usize) -> bool {
        if depth == 0 {
            return false;
        }
        let check = |child| Self::simple(runtime, child, depth - 1);
        let unit = |i: usize| {
            runtime.noises.get(i).is_some_and(|n| {
                n.first.amplitudes == [1.0] && (0.0..=1.0).contains(&n.first.input)
            })
        };
        match runtime.nodes[id] {
            Node::Noise(i, xz, y) => unit(i) && xz.abs() <= 2.0 && y.abs() <= 2.0,
            Node::Weird(i, input, _) => unit(i) && check(input),
            Node::Constant(v) => (v as f32).is_finite(),
            Node::Gradient(a, b, ..) => b.checked_sub(a).is_some_and(|dy| dy > 0),
            Node::Binary(Binary::Add | Binary::Mul, a, b) => check(a) && check(b),
            Node::Mapped(Mapped::Abs | Mapped::Cube, input)
            | Node::Marker(Marker::CacheOnce, input) => check(input),
            _ => false,
        }
    }

    pub(in crate::vanilla_density::evaluate) fn find(
        runtime: &DensityRuntime,
        root: Id,
    ) -> Option<Self> {
        let nodes = &runtime.nodes;
        for clamp in (0..=root).rev() {
            if let Node::Clamp(input, low, high) = nodes[clamp]
                && (high as f32).is_finite()
                && low as f32 <= high as f32
                && let Node::Binary(Binary::Max, left, right) = nodes[input]
                && let Node::Mapped(Mapped::Cube, sum) = nodes[right]
                && let Node::Binary(Binary::Add, distance, thickness) = nodes[sum]
                && matches!(nodes[distance], Node::Mapped(Mapped::Abs, _))
                && Self::simple(runtime, left, 8)
                && Self::simple(runtime, right, 8)
            {
                // The original Max skips right iff left > right.upper.
                // Prove distance was mandatory before evaluating it first.
                let mut memo = HashMap::new();
                let mut stack = Vec::new();
                let mut bound = |id| bounds(runtime, id, &mut memo, &mut stack);
                let [_, a] = bound(left)?;
                let [_, b] = bound(right)?;
                let [floor, _] = bound(thickness)?;
                // Reject overflow even inside a term subsequently mapped
                // through abs: a finite lower endpoint alone can't rule out NaN.
                let finite = |pair: &Option<[f32; 2]>| {
                    pair.is_some_and(|[lo, hi]| lo.is_finite() && hi.is_finite())
                };
                if a <= b && memo.values().all(finite) {
                    return Some(Self {
                        clamp,
                        distance,
                        floor,
                    });
                }
            }
        }
        None
    }

    pub(super) fn unresolved(
        self,
        sampler: &mut DensitySampler<'_>,
        positions: &[Position; 8],
        active: u8,
        epoch: u64,
        high: f32,
    ) -> u8 {
        let distance = sampler.eval_batch(self.distance, positions, active, epoch);
        let mut needed = active;
        for (lane, d) in distance.into_iter().enumerate() {
            // f32 addition and the two multiplications in Cube are monotone
            // in this operand. At a tie the sign of zero still matters.
            let v = d + self.floor;
            if v * v * v > high {
                needed &= !(1 << lane);
            }
        }
        needed
    }
}

#[cfg(test)]
#[path = "cave_slab_tests.rs"]
mod tests;
