//! The first interpolated field dominates the cost of a column. Keep it in
//! lattice coordinates, before the sign-only cut: a neighbour may need its
//! full numeric value for pressure, or be higher than the first reader.
use super::*;
use std::collections::VecDeque;
use std::sync::{Mutex, PoisonError};

// Per immutable block program. Bound both payload and address metadata.
const MAX_COLUMNS: usize = 16_384;
const MAX_BYTES: usize = 4 << 20;
type Key = (i32, i32);

#[derive(Default)]
pub(super) struct Columns(Mutex<Ready>);

#[derive(Default)]
struct Ready {
    columns: HashMap<Key, Box<[f32]>>,
    order: VecDeque<Key>,
}

struct Miss {
    key: Key,
    destination: usize,
    values: Box<[f32]>,
}

impl Ready {
    fn publish(&mut self, key: Key, values: Box<[f32]>) {
        let limit = MAX_COLUMNS.min(MAX_BYTES / size_of_val(values.as_ref()));
        if limit == 0 || self.columns.contains_key(&key) {
            return;
        }
        if self.order.len() == limit {
            self.columns.remove(&self.order.pop_front().unwrap());
        }
        self.order.push_back(key);
        self.columns.insert(key, values);
    }
}

impl BlockProgram {
    /// Gather a dense chunk or one sparse cell. Only copy ready columns under
    /// the lock. Two cold readers may compute a shared edge concurrently;
    /// neither waits on the other's generation, and only one copy is retained.
    pub(super) fn first_field(
        &self,
        sampler: &mut DensitySampler<'_>,
        keys: impl Iterator<Item = Key>,
        mut emit: impl FnMut(usize, &[f32]),
    ) -> usize {
        let runtime = sampler.runtime;
        let height = runtime.cell_height;
        let bottom = runtime.min_y.div_euclid(height);
        let top = (runtime.min_y + runtime.height - 1).div_euclid(height) + 1;
        let levels = (top - bottom + 1) as usize;
        let mut misses = Vec::new();
        let cull = self.air_above_first_slot();
        let mut cells = if cull { 0 } else { levels - 1 };
        let mut place = |index, values: &[f32]| {
            emit(index, values);
            // With nonpositive a,b and t in [0,1], b-a <= -a, so even
            // rounded t*(b-a) <= -a. Keep extreme/nonfinite inputs and
            // one upper endpoint, allowing headroom for all three lerps.
            if cull
                && let Some(last) = values
                    .iter()
                    .rposition(|v| !(-f32::MAX / 8.0..=0.0).contains(v))
            {
                cells = cells.max((last + 1).min(levels - 1));
            }
        };
        {
            let ready = self
                .columns
                .0
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            for (destination, key) in keys.enumerate() {
                if let Some(values) = ready.columns.get(&key) {
                    place(destination, values);
                } else {
                    misses.push(Miss {
                        key,
                        destination,
                        values: Box::default(),
                    });
                }
            }
        }
        if !misses.is_empty() {
            for miss in &mut misses {
                miss.values = vec![0.0; levels].into_boxed_slice();
            }
            sampler
                .batch_values
                .resize(runtime.nodes.len(), batch::BatchMemo::default());
            let width = misses.len();
            let count = width * levels;
            for start in (0..count).step_by(8) {
                let len = (count - start).min(8);
                let positions = std::array::from_fn(|lane| {
                    let i = start + lane.min(len - 1);
                    let (x, z) = misses[i % width].key;
                    Position {
                        x,
                        y: (bottom + (i / width) as i32) * height,
                        z,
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
            let mut ready = self
                .columns
                .0
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            for miss in misses {
                place(miss.destination, &miss.values);
                ready.publish(miss.key, miss.values);
            }
        }
        ((bottom + cells as i32) * height - runtime.min_y).clamp(0, runtime.height) as usize
    }

    /// Populate the scalar sampler's existing corner grid, not a second
    /// interpolator. Outside the bounded halo keep the ordinary exact DAG.
    pub(in crate::vanilla_density) fn prepare_cell(
        &self,
        sampler: &mut DensitySampler<'_>,
        cx: i32,
        cz: i32,
    ) -> Option<i32> {
        let first = self.slots.first()?;
        let runtime = sampler.runtime;
        let grid = sampler.chunk.as_mut()?.corners.as_mut()?;
        let bottom = grid.min[1];
        let base = grid.index(first.marker, [cx, bottom, cz])?;
        grid.index(first.marker, [cx + 1, bottom, cz + 1])?;
        let mut grid = sampler.chunk.as_mut()?.corners.take()?;
        let [nx, _, nz] = grid.size;
        let keys = (0..4).map(|i| {
            (
                (cx + i % 2) * runtime.cell_width,
                (cz + i / 2) * runtime.cell_width,
            )
        });
        let layers = self.first_field(sampler, keys, |i, values| {
            let start = base + i % 2 + i / 2 * nx;
            for (level, &value) in values.iter().enumerate() {
                grid.values[start + level * nx * nz] = Some(value);
            }
        });
        sampler.chunk.as_mut().unwrap().corners = Some(grid);
        Some(runtime.min_y + layers as i32)
    }
}
