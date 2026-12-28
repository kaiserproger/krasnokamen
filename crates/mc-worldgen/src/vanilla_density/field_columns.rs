//! The first interpolated field dominates the cost of a column. Keep it in
//! lattice coordinates, before the sign-only cut: a neighbour may need its
//! full numeric value for pressure, or be higher than the first reader.
use super::*;
use field_pages::{Address, Column, Window};

struct Miss {
    key: (i32, i32),
    address: Address,
    destination: usize,
    values: Box<[f32]>,
}

impl Column {
    fn new(values: Box<[f32]>, cull: bool) -> Self {
        // With nonpositive a,b and t in [0,1], b-a <= -a, so even
        // rounded t*(b-a) <= -a. Keep extreme/nonfinite inputs and
        // one upper endpoint, allowing headroom for all three lerps.
        let mut cells = values.len() - 1;
        if cull {
            cells = values
                .iter()
                .rposition(|v| !(-f32::MAX / 8.0..=0.0).contains(v))
                .map_or(0, |last| cells.min(last + 1));
        }
        Self { values, cells }
    }
}

impl BlockProgram {
    /// Resolve only demanded corners. A window is tied to one destination
    /// grid: on a local hit consume the cached bound without scattering again.
    pub(super) fn first_field(
        &self,
        sampler: &mut DensitySampler<'_>,
        window: &mut Window,
        keys: impl Iterator<Item = (i32, i32)>,
        mut emit: impl FnMut(usize, &[f32]),
    ) -> usize {
        let runtime = sampler.runtime;
        let height = runtime.cell_height;
        let bottom = runtime.min_y.div_euclid(height);
        let mut misses = Vec::new();
        let mut cells = 0;
        for (destination, key) in keys.enumerate() {
            let (address, copied) = window.resolve(&self.columns, key);
            if let Some(column) = window.slot(address).get() {
                cells = cells.max(column.cells);
                if !copied {
                    emit(destination, &column.values);
                }
            } else {
                misses.push(Miss {
                    key,
                    address,
                    destination,
                    values: vec![0.0; self.levels].into_boxed_slice(),
                });
            }
        }
        if !misses.is_empty() {
            self.evaluate_missing(sampler, &mut misses, bottom);
            let cull = self.air_above_first_slot();
            for miss in misses {
                // A concurrent cold reader may have finished the same edge.
                // Only the winner stores it. No lock spans evaluation or emit.
                let completed = Column::new(miss.values, cull);
                let column = window.slot(miss.address).get_or_init(|| completed);
                cells = cells.max(column.cells);
                emit(miss.destination, &column.values);
            }
        }
        ((bottom + cells as i32) * height - runtime.min_y).clamp(0, runtime.height) as usize
    }

    fn evaluate_missing(&self, sampler: &mut DensitySampler<'_>, misses: &mut [Miss], bottom: i32) {
        let runtime = sampler.runtime;
        sampler
            .batch_values
            .resize(runtime.nodes.len(), batch::BatchMemo::default());
        let width = misses.len();
        let count = width * self.levels;
        for start in (0..count).step_by(8) {
            let len = (count - start).min(8);
            let positions = std::array::from_fn(|lane| {
                let i = start + lane.min(len - 1);
                let (x, z) = misses[i % width].key;
                Position {
                    x: x * runtime.cell_width,
                    y: (bottom + (i / width) as i32) * runtime.cell_height,
                    z: z * runtime.cell_width,
                    mode: Mode::Lattice,
                }
            });
            let values =
                sampler.eval_new_batch(self.slots[0].input, &positions, u8::MAX >> (8 - len));
            for (lane, &value) in values[..len].iter().enumerate() {
                let i = start + lane;
                misses[i % width].values[i / width] = value;
            }
        }
    }

    /// Populate the scalar sampler's existing corner grid, not a second
    /// interpolator. Outside the bounded halo keep the ordinary exact DAG.
    pub(in crate::vanilla_density) fn prepare_cell(
        &self,
        sampler: &mut DensitySampler<'_>,
        window: &mut Option<Window>,
        cx: i32,
        cz: i32,
    ) -> Option<i32> {
        let first = self.slots.first()?;
        let runtime = sampler.runtime;
        let grid = sampler.chunk.as_mut()?.corners.as_mut()?;
        let bottom = grid.min[1];
        let base = grid.index(first.marker, [cx, bottom, cz])?;
        grid.index(first.marker, [cx + 1, bottom, cz + 1])?;
        let [nx, _, nz] = grid.size;
        let window = window.get_or_insert_with(|| {
            let [x, _, z] = grid.min;
            Window::new(x, z, x + (nx - 1) as i32, z + (nz - 1) as i32, Vec::new())
        });
        let mut grid = sampler.chunk.as_mut()?.corners.take()?;
        let keys = (0..4).map(|i| (cx + i % 2, cz + i / 2));
        let layers = self.first_field(sampler, window, keys, |i, values| {
            let start = base + i % 2 + i / 2 * nx;
            for (level, &value) in values.iter().enumerate() {
                grid.values[start + level * nx * nz] = Some(value);
            }
        });
        sampler.chunk.as_mut().unwrap().corners = Some(grid);
        Some(runtime.min_y + layers as i32)
    }
}
