//! One compact lattice for the chunks claimed together by a generation worker.
//! Adjacent chunks name the same border columns, even for a partial ring.
use super::*;
use std::sync::{Arc, Weak};

#[derive(Default)]
pub(super) struct Lattice {
    // Dense footprint -> compact column. Each requested row stays contiguous.
    offsets: Vec<usize>,
    left: i32,
    back: i32,
    stride: usize,
    xs: Vec<i32>,
    zs: Vec<i32>,
    // [slot][level][compact column]
    values: Vec<f32>,
    levels: usize,
    frontier: Frontier,
}

/// A ring can span 13 lattice columns per axis. A small direct-mapped
/// window carries the expensive first field across successive cache claims,
/// including a one-chunk frontier. A collision simply evicts an old column.
#[derive(Default)]
struct Frontier {
    owner: Weak<DensityRuntime>,
    keys: Vec<Option<(i32, i32)>>,
    columns: Vec<f32>,
    misses: Vec<usize>,
}

impl Frontier {
    fn slot(x: i32, z: i32) -> usize {
        // The router's horizontal step is always a multiple of four.
        ((z as usize >> 2) & 15) * 16 + ((x as usize >> 2) & 15)
    }

    fn gather(
        &mut self,
        runtime: &Arc<DensityRuntime>,
        xs: &[i32],
        zs: &[i32],
        levels: usize,
        values: &mut [f32],
    ) {
        // Weak ownership prevents allocator address reuse, without keeping
        // a previous world's noise tables alive on the worker.
        if self.owner.as_ptr() != Arc::as_ptr(runtime) {
            self.owner = Arc::downgrade(runtime);
            self.keys.clear();
            self.keys.resize(256, None);
            self.columns.resize(256 * levels, 0.0);
        }
        self.misses.clear();
        for (i, (&x, &z)) in xs.iter().zip(zs).enumerate() {
            let slot = Self::slot(x, z);
            if self.keys[slot] == Some((x, z)) {
                for (level, value) in values[i..].iter_mut().step_by(xs.len()).enumerate() {
                    *value = self.columns[slot * levels + level];
                }
            } else {
                self.misses.push(i);
            }
        }
    }

    fn remember(&mut self, xs: &[i32], zs: &[i32], levels: usize, values: &[f32]) {
        for &i in &self.misses {
            let (x, z) = (xs[i], zs[i]);
            let slot = Self::slot(x, z);
            for (level, value) in values[i..].iter().step_by(xs.len()).enumerate() {
                self.columns[slot * levels + level] = *value;
            }
            self.keys[slot] = Some((x, z));
        }
    }
}

impl Lattice {
    fn index(&self, x: i32, z: i32) -> usize {
        (z - self.back) as usize * self.stride + (x - self.left) as usize
    }

    pub(super) fn row(&self, slot: usize, level: usize, x: i32, z: i32, len: usize) -> &[f32] {
        let column = self.offsets[self.index(x, z)];
        let start = (slot * self.levels + level) * self.xs.len() + column;
        &self.values[start..start + len]
    }

    /// Compact X/Z once. Every slot and Y level reuses this ordering.
    fn columns(&mut self, width: i32, origins: impl Iterator<Item = (i32, i32)> + Clone) {
        let cells = origins.map(|(x, z)| {
            (
                x.div_euclid(width),
                z.div_euclid(width),
                (x + 15).div_euclid(width) + 1,
                (z + 15).div_euclid(width) + 1,
            )
        });
        let (x0, z0, x1, z1) = cells
            .clone()
            .reduce(|(a, b, c, d), (x, z, u, v)| (a.min(x), b.min(z), c.max(u), d.max(v)))
            .expect("a nonempty chunk claim");
        self.left = x0;
        self.back = z0;
        self.stride = (x1 - x0 + 1) as usize;
        self.offsets.clear();
        self.offsets
            .resize(self.stride * (z1 - z0 + 1) as usize, usize::MAX);
        for (x, z, end_x, end_z) in cells {
            for row in z..=end_z {
                let start = self.index(x, row);
                let end = self.index(end_x, row);
                self.offsets[start..=end].fill(0);
            }
        }
        self.xs.clear();
        self.zs.clear();
        for (i, column) in self.offsets.iter_mut().enumerate() {
            if *column != usize::MAX {
                *column = self.xs.len();
                self.xs.push((x0 + (i % self.stride) as i32) * width);
                self.zs.push((z0 + (i / self.stride) as i32) * width);
            }
        }
    }

    pub(super) fn evaluate(
        &mut self,
        runtime: &Arc<DensityRuntime>,
        program: &BlockProgram,
        origins: impl Iterator<Item = (i32, i32)> + Clone,
        signs_only: bool,
    ) -> usize {
        let height = runtime.cell_height;
        let bottom = runtime.min_y.div_euclid(height);
        let top = (runtime.min_y + runtime.height - 1).div_euclid(height) + 1;
        self.levels = (top - bottom + 1) as usize;
        self.columns(runtime.cell_width, origins);
        let count = self.xs.len();
        let mut sampler = DensitySampler::for_lattice(
            runtime,
            [self.left, bottom, self.back],
            [
                self.left + self.stride as i32 - 1,
                top,
                self.back + (self.offsets.len() / self.stride) as i32 - 1,
            ],
        );
        sampler
            .batch_values
            .resize(runtime.nodes.len(), batch::BatchMemo::default());
        let mut layers = runtime.height as usize;
        // Only the first solid field has a sparse frontier and can reduce
        // the level count. All other inputs see one identical lattice.
        let mut slot = 0;
        while slot < program.slots.len() {
            let reuse = slot == 0 && signs_only;
            let end = if reuse { 1 } else { program.slots.len() };
            let n = count * self.levels;
            if self.values.len() < end * n {
                self.values.resize(end * n, 0.0);
            }
            let values = &mut self.values[slot * n..end * n];
            let fields = &program.slots[slot..end];
            if reuse {
                self.frontier
                    .gather(runtime, &self.xs, &self.zs, self.levels, values);
            }
            let misses = &self.frontier.misses;
            let width = if reuse { misses.len() } else { count };
            let total = width * self.levels;
            for start in (0..total).step_by(8) {
                let len = (total - start).min(8);
                let mut offsets = [0; 8];
                let positions = std::array::from_fn(|lane| {
                    let p = start + lane.min(len - 1);
                    let level = p / width;
                    let column = if reuse { misses[p % width] } else { p % width };
                    offsets[lane] = level * count + column;
                    Position {
                        x: self.xs[column],
                        y: (bottom + level as i32) * height,
                        z: self.zs[column],
                        mode: Mode::Lattice,
                    }
                });
                let active = u8::MAX >> (8 - len);
                let mut evaluate = sampler.batch_at(&positions, active);
                if reuse {
                    let batch = evaluate(fields[0].0);
                    for i in 0..len {
                        values[offsets[i]] = batch[i];
                    }
                } else {
                    for (&(input, _), output) in fields.iter().zip(values.chunks_exact_mut(n)) {
                        output[start..start + len].copy_from_slice(&evaluate(input)[..len]);
                    }
                }
            }
            if reuse {
                self.frontier
                    .remember(&self.xs, &self.zs, self.levels, values);
            }
            if reuse && program.air_above_first_slot() {
                // For nonpositive a,b and 0<=t<=1, b-a <= -a, hence even
                // rounded t*(b-a) <= -a. Keep extreme or nonfinite inputs
                // (allow room for all three lerps), and one upper endpoint.
                let last = values
                    .rchunks_exact(count)
                    .position(|level| level.iter().any(|v| !(-f32::MAX / 8.0..=0.0).contains(v)));
                if let Some(empty) = last {
                    self.levels -= empty.saturating_sub(1);
                    let end = (bottom + self.levels as i32 - 1) * height;
                    layers = layers.min((end - runtime.min_y) as usize);
                } else {
                    layers = 0;
                    break;
                }
            }
            slot = end;
        }
        layers
    }
}
