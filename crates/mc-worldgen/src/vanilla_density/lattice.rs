//! Contiguous [slot][level][z][x] lattice for a demanded chunk. The first
//! field also serves other chunks and sparse off-chunk queries by absolute key.
use super::*;

#[derive(Default)]
pub(super) struct Lattice {
    folded: Vec<bool>,
    count: usize,
    levels: usize,
    values: Vec<f32>,
    leases: Vec<field_pages::Lease>,
}

impl Lattice {
    pub(super) fn folded<'a>(&self, program: &'a BlockProgram, level: usize) -> Option<&'a Gate> {
        program.gate.as_ref().filter(|_| self.folded[level])
    }

    pub(super) fn row(&self, slot: usize, level: usize, row: usize, len: usize) -> &[f32] {
        let start = (slot * self.levels + level) * self.count + row * len;
        &self.values[start..start + len]
    }

    /// Enclose both planes with the same three-lerp margin as Gate::accepts.
    /// The unbounded interval leaves extremes on the per-block path.
    pub(super) fn interval(&self, slot: usize, level: usize) -> (f32, f32) {
        let start = (slot * self.levels + level) * self.count;
        let (lo, hi) = Gate::bounds(&self.values[start..start + 2 * self.count]);
        let pad = 64.0 * f32::EPSILON * lo.abs().max(hi.abs()).max(1.0);
        (lo - pad, hi + pad)
    }

    pub(super) fn evaluate(
        &mut self,
        runtime: &DensityRuntime,
        program: &BlockProgram,
        (x, z): (i32, i32),
        signs_only: bool,
    ) -> usize {
        let (width, height) = (runtime.cell_width, runtime.cell_height);
        let bottom = runtime.min_y.div_euclid(height);
        let top = (runtime.min_y + runtime.height - 1).div_euclid(height) + 1;
        self.levels = program.levels;
        let left = x.div_euclid(width);
        let back = z.div_euclid(width);
        let right = (x + 15).div_euclid(width) + 1;
        let front = (z + 15).div_euclid(width) + 1;
        let stride = (right - left + 1) as usize;
        let count = stride * (front - back + 1) as usize;
        self.count = count;
        let mut sampler =
            DensitySampler::for_lattice(runtime, [left, bottom, back], [right, top, front]);
        sampler
            .batch_values
            .resize(runtime.nodes.len(), batch::BatchMemo::default());
        let key = |i: usize| (left + (i % stride) as i32, back + (i / stride) as i32);
        let position = |p: usize| {
            let (x, z) = key(p % count);
            Position {
                x: x * width,
                y: (bottom + (p / count) as i32) * height,
                z: z * width,
                mode: Mode::Lattice,
            }
        };
        let mut layers = runtime.height as usize;
        let mut first = 0;
        if signs_only && !program.slots.is_empty() {
            let values = &mut self.values;
            if values.len() < self.levels * count {
                values.resize(self.levels * count, 0.0);
            }
            let mut window = field_pages::Window::new(
                left,
                back,
                right,
                front,
                std::mem::take(&mut self.leases),
            );
            // At most 16 unit cells plus one endpoint per axis.
            let mut prefix = [0; 17 * 17];
            let mut shortest = self.levels;
            layers = program.first_field(
                &mut sampler,
                &mut window,
                (0..count).map(key),
                |i, column| {
                    prefix[i] = column.len();
                    shortest = shortest.min(column.len());
                    for (level, &value) in column.iter().enumerate() {
                        values[level * count + i] = value;
                    }
                },
            );
            self.leases = window.release();
            if layers == 0 {
                return 0;
            }
            let last = (runtime.min_y + layers as i32 - 1).div_euclid(height);
            self.levels = (last - bottom + 2) as usize;
            // An edge published for a lower neighbour can end inside this
            // chunk's interpolation domain. Pay only the missing corners,
            // never read the recycled workspace above that prefix.
            if shortest < self.levels {
                let mut gaps = (shortest * count..self.levels * count)
                    .filter(|&p| p / count >= prefix[p % count]);
                while let Some(head) = gaps.next() {
                    let mut indices = [head; 8];
                    let mut len = 1;
                    for p in gaps.by_ref().take(7) {
                        indices[len] = p;
                        len += 1;
                    }
                    let row = sampler.eval_new_batch(
                        program.slots[0].input,
                        &indices.map(position),
                        u8::MAX >> (8 - len),
                    );
                    for i in 0..len {
                        values[indices[i]] = row[i];
                    }
                }
            }
            first = 1;
        }
        // The first field's retained prefix already has the shortened stride.
        // Full density needs every level and never uses the sign cutoff.
        let n = count * self.levels;
        let mut fill = |values: &mut [f32], fields: &[Slot], range: std::ops::Range<usize>| {
            if fields.is_empty() {
                return;
            }
            let end = range.end * count;
            for start in (range.start * count..end).step_by(8) {
                let len = (end - start).min(8);
                let positions = std::array::from_fn(|lane| position(start + lane.min(len - 1)));
                let mut evaluate = sampler.batch_at(&positions, u8::MAX >> (8 - len));
                for (slot, output) in fields.iter().zip(values.chunks_exact_mut(n)) {
                    output[start..start + len].copy_from_slice(&evaluate(slot.input)[..len]);
                }
            }
        };
        let early = program
            .gate
            .as_ref()
            .map_or(program.slots.len(), |gate| gate.slot + 1);
        if self.values.len() < early * n {
            self.values.resize(early * n, 0.0);
        }
        fill(
            &mut self.values[first * n..],
            &program.slots[first..early],
            0..self.levels,
        );
        let Some(gate) = &program.gate else {
            return layers;
        };

        gate.classify(
            &self.values[gate.slot * n..early * n],
            count,
            &mut self.folded,
        );
        // Both incident bands can demand a plane. Merge their half-open
        // intervals, including adjacent ones, into one batch stream per run.
        let mut bands = self
            .folded
            .iter()
            .enumerate()
            .filter_map(|(i, &folded)| (!folded).then_some(i))
            .peekable();
        while let Some(start) = bands.next() {
            let mut end = start + 2;
            while let Some(next) = bands.next_if(|&next| next <= end) {
                end = next + 2;
            }
            if self.values.len() < program.slots.len() * n {
                self.values.resize(program.slots.len() * n, 0.0);
            }
            fill(
                &mut self.values[early * n..],
                &program.slots[early..],
                start..end,
            );
        }
        layers
    }
}

// A constant arm of a range whose other inputs own the remaining slots.
// Only the range result may escape the folded interval of instructions.
pub(super) struct Gate {
    pub(super) slot: usize,
    pub(super) range: usize,
    pub(super) value: f32,
    low: f32,
    high: f32,
}

impl Gate {
    pub(super) fn compile(program: &BlockProgram, runtime: &DensityRuntime) -> Option<Self> {
        // Never elide invalid clamps or overflowing gradient spans.
        if runtime.nodes.iter().any(|node| match *node {
            Node::Clamp(_, lo, hi) => lo > hi || lo.is_nan() || hi.is_nan(),
            Node::Gradient(a, b, ..) => b.checked_sub(a).is_none(),
            _ => false,
        }) {
            return None;
        }
        let last = program.slots.last()?.reg;
        program.ops.iter().enumerate().find_map(|(range, &op)| {
            let Op::Range(input, low, high, inside, _) = op else {
                return None;
            };
            let Op::Constant(value) = program.ops[inside] else {
                return None;
            };
            if input >= last || last >= range {
                return None;
            }
            let slot = program.slots.iter().position(|s| s.reg == input)?;
            let skipped = |r| (input..range).contains(&r);
            let escapes = program.ops[range + 1..].iter().any(|op| match *op {
                Op::Add(a, b) | Op::Mul(a, b) | Op::Min(a, b, _) | Op::Max(a, b, _) => {
                    skipped(a) || skipped(b)
                }
                Op::Mapped(_, a) | Op::Clamp(a, ..) => skipped(a),
                Op::Range(a, _, _, b, c) => skipped(a) || skipped(b) || skipped(c),
                Op::Constant(_) | Op::Gradient(..) | Op::Slot => false,
            });
            (!escapes).then_some(Self {
                slot,
                range,
                value,
                low,
                high,
            })
        })
    }

    fn classify(&self, values: &[f32], count: usize, folded: &mut Vec<bool>) {
        let mut planes = values.chunks_exact(count).map(Self::bounds);
        let mut previous = planes.next().unwrap();
        folded.clear();
        folded.extend(planes.map(|current| {
            let inside = self.accepts(previous, current);
            previous = current;
            inside
        }));
    }

    fn bounds(row: &[f32]) -> (f32, f32) {
        const LIMIT: f32 = f32::MAX / 8.0;
        let mut low = f32::INFINITY;
        let mut high = f32::NEG_INFINITY;
        for &v in row {
            if !(-LIMIT..=LIMIT).contains(&v) {
                return (f32::NEG_INFINITY, f32::INFINITY);
            }
            low = low.min(v);
            high = high.max(v);
        }
        (low, high)
    }

    fn accepts(&self, a: (f32, f32), b: (f32, f32)) -> bool {
        // All three lerps use t in [0,1]. With endpoint magnitude <= M,
        // each rounded subtract, multiply and add costs <= 4 eps M.
        // Include headroom for growth and subnormals. Reject nonfinite
        // endpoints and leave any boundary uncertainty on the exact path.
        let low = a.0.min(b.0);
        let high = a.1.max(b.1);
        let pad = 64.0 * f32::EPSILON * low.abs().max(high.abs()).max(1.0);
        if !pad.is_finite() {
            return false;
        }
        low - pad >= self.low && high + pad < self.high
    }
}
