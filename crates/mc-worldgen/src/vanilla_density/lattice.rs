//! Contiguous [slot][level][z][x] lattice for a demanded chunk. The first
//! field also serves other chunks and sparse off-chunk queries by absolute key.
use super::*;

#[derive(Default)]
pub(super) struct Lattice {
    left: i32,
    back: i32,
    stride: usize,
    count: usize,
    levels: usize,
    values: Vec<f32>,
    leases: Vec<field_pages::Lease>,
}

impl Lattice {
    pub(super) fn row(&self, slot: usize, level: usize, x: i32, z: i32, len: usize) -> &[f32] {
        let column = (z - self.back) as usize * self.stride + (x - self.left) as usize;
        let start = (slot * self.levels + level) * self.count + column;
        &self.values[start..start + len]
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
        self.left = x.div_euclid(width);
        self.back = z.div_euclid(width);
        let right = (x + 15).div_euclid(width) + 1;
        let front = (z + 15).div_euclid(width) + 1;
        self.stride = (right - self.left + 1) as usize;
        let count = self.stride * (front - self.back + 1) as usize;
        self.count = count;
        let mut sampler = DensitySampler::for_lattice(
            runtime,
            [self.left, bottom, self.back],
            [right, top, front],
        );
        sampler
            .batch_values
            .resize(runtime.nodes.len(), batch::BatchMemo::default());
        let key = |i: usize| {
            (
                self.left + (i % self.stride) as i32,
                self.back + (i / self.stride) as i32,
            )
        };
        let mut layers = runtime.height as usize;
        let mut first = 0;
        if signs_only && !program.slots.is_empty() {
            let values = &mut self.values;
            if values.len() < self.levels * count {
                values.resize(self.levels * count, 0.0);
            }
            let mut window = field_pages::Window::new(
                self.left,
                self.back,
                right,
                front,
                std::mem::take(&mut self.leases),
            );
            layers = program.first_field(
                &mut sampler,
                &mut window,
                (0..count).map(key),
                |i, column| {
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
            first = 1;
        }
        // The first field's retained prefix already has the shortened stride.
        // Full density needs every level and never uses the sign cutoff.
        let n = count * self.levels;
        if self.values.len() < program.slots.len() * n {
            self.values.resize(program.slots.len() * n, 0.0);
        }
        let fields = &program.slots[first..];
        if fields.is_empty() {
            return layers;
        }
        let values = &mut self.values[first * n..program.slots.len() * n];
        for start in (0..n).step_by(8) {
            let len = (n - start).min(8);
            let positions = std::array::from_fn(|lane| {
                let p = start + lane.min(len - 1);
                let (x, z) = key(p % count);
                Position {
                    x: x * width,
                    y: (bottom + (p / count) as i32) * height,
                    z: z * width,
                    mode: Mode::Lattice,
                }
            });
            let mut evaluate = sampler.batch_at(&positions, u8::MAX >> (8 - len));
            for (slot, output) in fields.iter().zip(values.chunks_exact_mut(n)) {
                output[start..start + len].copy_from_slice(&evaluate(slot.input)[..len]);
            }
        }
        layers
    }
}
