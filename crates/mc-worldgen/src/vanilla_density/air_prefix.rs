//! Certify air before evaluating the first field. The proof only chooses a
//! prefix length: every value published in it comes from the original DAG.
use super::*;

impl BlockProgram {
    /// Can a nonpositive first slot ever produce a solid? Follow just
    /// sign-preserving ops to the root; an unproven graph needs every layer.
    pub(super) fn air_above_first_slot(&self) -> bool {
        let mut reg = self.root;
        loop {
            reg = match self.ops[reg] {
                Op::Min(a, ..) | Op::Mapped(Mapped::Squeeze, a) => a,
                Op::Mul(a, b) if matches!(self.ops[a], Op::Constant(v) if v.is_finite() && v >= 0.0) => {
                    b
                }
                Op::Slot => return reg == self.slots[0].reg,
                _ => return false,
            };
        }
    }
}

pub(super) struct AirPrefix {
    pub(super) deep: Option<batch::DeepClamp>,
    slope: Id,
    noise: f32,
    lower: f32,
    first: usize,
    roof: usize,
}

// Match c + t * (-c + input). Where the bottom slide has reached t=1,
// and the top slide's c <= 0, a nonpositive input stays nonpositive:
// rounded operations are monotone and at input=0 the upper bound is 0.
// At t=0 even an unknown input is skipped by the evaluator.
fn slide(runtime: &DensityRuntime, id: Id, rising: bool) -> Option<(i32, Id)> {
    let nodes = &runtime.nodes;
    let Node::Binary(Binary::Add, c, product) = nodes[id] else {
        return None;
    };
    let Node::Binary(Binary::Mul, gradient, sum) = nodes[product] else {
        return None;
    };
    let Node::Binary(Binary::Add, neg, input) = nodes[sum] else {
        return None;
    };
    let (Node::Constant(c), Node::Constant(neg)) = (&nodes[c], &nodes[neg]) else {
        return None;
    };
    let Node::Gradient(start, end, from, to) = nodes[gradient] else {
        return None;
    };
    let endpoints = if rising { (0.0, 1.0) } else { (1.0, 0.0) };
    // Both integer endpoints and their difference must be exact in f32.
    (start < end
        && start >= -(1 << 23)
        && end <= 1 << 23
        && (from, to) == endpoints
        && c.abs() <= 1.0
        && (rising || *c <= 0.0)
        && *neg == -*c)
        .then_some((end, input))
}

// At fixed lattice X,Z and nonnegative Y, allow just one varying operand
// per arithmetic step. A multiplication by a column constant can reverse
// the direction. We need only that the two finite endpoints enclose it.
fn monotone(runtime: &DensityRuntime, root: Id) -> bool {
    #[derive(Clone, Copy)]
    enum Axis {
        Flat,
        Ramp,
        Unknown,
    }
    use Axis::*;
    let mut axes = Vec::with_capacity(root + 1);
    for node in &runtime.nodes[..=root] {
        let axis = |id: usize| axes.get(id).copied().unwrap_or(Unknown);
        let value = match *node {
            Node::Marker(Marker::FlatCache, _) | Node::Constant(_) | Node::Noise(_, _, 0.0) => Flat,
            Node::Gradient(a, b, from, to)
                if b.checked_sub(a).is_some_and(|span| span != 0)
                    && (to as f32 - from as f32).is_finite() =>
            {
                Ramp
            }
            Node::Mapped(Mapped::QuarterNegative | Mapped::HalfNegative, input) => axis(input),
            Node::Binary(Binary::Add | Binary::Mul, a, b) => match (axis(a), axis(b)) {
                (Flat, side) | (side, Flat) => side,
                _ => Unknown,
            },
            _ => Unknown,
        };
        axes.push(value);
    }
    matches!(axes[root], Ramp)
}

impl AirPrefix {
    pub(super) fn compile(program: &BlockProgram, runtime: &DensityRuntime) -> Option<Self> {
        // Gate compilation also excludes invalid clamps and gradient spans.
        program.gate.as_ref()?;
        if !program.air_above_first_slot() {
            return None;
        }
        let nodes = &runtime.nodes;
        let Node::Marker(Marker::Pass, slides) = nodes[program.slots.first()?.input] else {
            return None;
        };
        let (bottom_end, top) = slide(runtime, slides, true)?;
        let (top_end, caves) = slide(runtime, top, false)?;
        let Node::Range(cheese, low, high, inside, _) = nodes[caves] else {
            return None;
        };
        let Node::Binary(Binary::Min, terrain, other) = nodes[inside] else {
            return None;
        };
        let Node::Binary(Binary::Add, slope, blended) = nodes[cheese] else {
            return None;
        };
        let Node::Blended(index) = nodes[blended] else {
            return None;
        };
        // min may only decrease the proven cheese value. Reserve magnitude
        // headroom through the slides and all three interpolation axes.
        let limit = -f32::MAX / 16.0;
        let [floor, _] = bounds(runtime, other, &mut HashMap::new(), &mut Vec::new())?;
        if terrain != cheese
            || !(floor >= limit && low < 0.0 && high as f32 > 0.0)
            || !monotone(runtime, slope)
        {
            return None;
        }
        let height = runtime.cell_height;
        let bottom = runtime.min_y.div_euclid(height);
        let plane = |y: i32| {
            let cell = y.div_euclid(height) + i32::from(y.rem_euclid(height) != 0);
            usize::try_from(i64::from(cell.max(bottom)) - i64::from(bottom)).ok()
        };
        let first = plane(bottom_end.max(0))?;
        let roof = plane(top_end)?;
        if first >= roof || roof >= program.levels {
            return None;
        }
        let noise = runtime.blended[index].lattice_bound()?;
        Some(Self {
            deep: batch::DeepClamp::find(runtime, caves, slope, noise),
            slope,
            noise,
            lower: (low as f32).max(limit),
            first,
            roof,
        })
    }

    /// One common prefix for this batch of cold columns. Probe only the
    /// monotone addend, not the blended octaves or either cave branch.
    pub(super) fn levels(
        &self,
        sampler: &mut DensitySampler<'_>,
        bottom: i32,
        width: usize,
        key: impl Fn(usize) -> (i32, i32),
    ) -> usize {
        let runtime = sampler.runtime;
        let mut cut = self.first;
        for start in (0..width).step_by(8) {
            let len = (width - start).min(8);
            let mut row: [Position; 8] = std::array::from_fn(|i| {
                let (x, z) = key(start + i.min(len - 1));
                Position {
                    x: x * runtime.cell_width,
                    y: 0,
                    z: z * runtime.cell_width,
                    mode: Mode::Lattice,
                }
            });
            let mut air = |level: usize| {
                let y = (bottom + level as i32) * runtime.cell_height;
                for p in &mut row {
                    p.y = y;
                }
                #[cfg(test)]
                tests::PROBES.set(tests::PROBES.get() + len);
                let lhs = sampler.eval_new_batch(self.slope, &row, u8::MAX >> (8 - len));
                lhs[..len]
                    .iter()
                    .all(|v| *v - self.noise >= self.lower && *v + self.noise <= 0.0)
            };
            // The preimage of the safe interval is an interval for either
            // slope direction. Prove its upper end before searching down.
            let mut hi = self.roof - 1;
            if !air(hi) {
                return self.roof + 1;
            }
            if cut == hi || (cut > self.first && air(cut)) {
                continue;
            }
            while cut < hi {
                let mid = cut + (hi - cut) / 2;
                if air(mid) {
                    hi = mid;
                } else {
                    cut = mid + 1;
                }
            }
        }
        // Interpolation below the first guaranteed air plane needs its
        // actual value, not just its sign.
        cut + 1
    }
}

#[cfg(test)]
#[path = "air_prefix_tests.rs"]
mod tests;
