//! The deep cave branch consumes sloped cheese in two ways: a range
//! decision and a decreasing affine clamp. Both can become exact before
//! sampling the blended noise. A third consumer still gets the real cheese.
use super::*;

#[derive(Clone, Copy)]
pub(in crate::vanilla_density::evaluate) struct DeepClamp {
    pub(super) range: Id,
    slope: Id,
    clamp: Id,
    noise: f32,
    bias: f32,
    scale: f32,
    floor: f32,
}

impl DeepClamp {
    // AirPrefix has identified range.input = slope + Blended and proved
    // the absolute bound. Look for a clamp of that very same input. This
    // is once per compiled program, not a walk per sampler or query.
    pub(in crate::vanilla_density::evaluate) fn find(
        runtime: &DensityRuntime,
        range: Id,
        slope: Id,
        noise: f32,
    ) -> Option<Self> {
        let nodes = &runtime.nodes;
        let Node::Range(cheese, _, _, _, outside) = nodes[range] else {
            return None;
        };
        for clamp in (cheese + 1..=outside).rev() {
            if let Node::Clamp(sum, low, high) = nodes[clamp]
                && let Node::Binary(Binary::Add, a, product) = nodes[sum]
                && let Node::Binary(Binary::Mul, b, input) = nodes[product]
                && input == cheese
                && let Node::Constant(bias) = nodes[a]
                && let Node::Constant(scale) = nodes[b]
                && (bias as f32).is_finite()
                && (scale as f32).is_finite()
                && (scale as f32) < 0.0
                && (low as f32).is_finite()
                && low as f32 <= high as f32
            {
                return Some(Self {
                    range,
                    slope,
                    clamp,
                    noise,
                    bias: bias as f32,
                    scale: scale as f32,
                    floor: low as f32,
                });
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
        // The original add evaluates this operand first. Unresolved lanes
        // consume it again via the same batch epoch, including nested flats.
        let lhs = sampler.eval_batch(self.slope, positions, active, epoch);
        let mut needed = active;
        for (lane, value) in lhs.into_iter().enumerate() {
            let lower = value - self.noise;
            // Keep the actual f32 multiply then add. The range excludes
            // its upper endpoint; the clamp preserves signed zero on ties.
            if lower >= high && self.bias + self.scale * lower < self.floor {
                needed &= !(1 << lane);
            }
        }
        let mut proven = active & !needed;
        if proven != 0 {
            // Only the clamp is known. Do not seed the sum, product, noise
            // or range input. Other masks can already own exact lanes here.
            let memo = &mut sampler.batch_values[self.clamp];
            if memo.epoch != epoch {
                *memo = BatchMemo {
                    epoch,
                    ..BatchMemo::default()
                };
            }
            memo.mask |= proven;
            while proven != 0 {
                memo.values[proven.trailing_zeros() as usize] = self.floor;
                proven &= proven - 1;
            }
        }
        needed
    }
}

#[cfg(test)]
#[path = "deep_clamp_tests.rs"]
mod tests;
