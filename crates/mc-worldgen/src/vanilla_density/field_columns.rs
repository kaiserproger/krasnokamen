//! Publish exact lattice prefixes, including the first known air plane.
//! A taller neighbour can extend one locally. Numeric probes above a prefix
//! leave the missing corners to the sampler's ordinary point evaluation.
use super::*;
use field_pages::{Address, Column, Window};
use std::sync::Arc;

struct Miss {
    key: (i32, i32),
    address: Address,
    destination: usize,
    values: Option<Arc<[f32]>>,
}

impl Column {
    fn new(values: Arc<[f32]>, cull: bool) -> Self {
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
        let cells = self.resolve_columns(sampler, window, keys.enumerate(), |i, column| {
            emit(i, &column.values);
        });
        Self::layers(sampler.runtime, cells)
    }

    pub(super) fn layers(runtime: &DensityRuntime, cells: usize) -> usize {
        let height = runtime.cell_height;
        let bottom = runtime.min_y.div_euclid(height);
        ((bottom + cells as i32) * height - runtime.min_y).clamp(0, runtime.height) as usize
    }

    pub(super) fn resolve_columns(
        &self,
        sampler: &mut DensitySampler<'_>,
        window: &mut Window,
        keys: impl Iterator<Item = (usize, (i32, i32))>,
        mut emit: impl FnMut(usize, &Column),
    ) -> usize {
        let mut misses = Vec::new();
        let mut cells = 0;
        for (destination, key) in keys {
            let (address, copied) = window.resolve(&self.columns, key);
            if let Some(column) = window.slot(address).get() {
                cells = cells.max(column.cells);
                if !copied {
                    emit(destination, column);
                }
            } else {
                misses.push(Miss {
                    key,
                    address,
                    destination,
                    values: None,
                });
            }
        }
        if !misses.is_empty() {
            let runtime = sampler.runtime;
            self.evaluate_missing(
                sampler,
                &mut misses,
                runtime.min_y.div_euclid(runtime.cell_height),
            );
            let cull = self.air_above_first_slot();
            for miss in misses {
                // A concurrent cold reader may have finished the same edge.
                // Only the winner stores it. No lock spans evaluation or emit.
                let completed = Column::new(miss.values.unwrap(), cull);
                let column = window.slot(miss.address).get_or_init(|| completed);
                cells = cells.max(column.cells);
                emit(miss.destination, column);
            }
        }
        cells
    }

    fn evaluate_missing(&self, sampler: &mut DensitySampler<'_>, misses: &mut [Miss], bottom: i32) {
        let runtime = sampler.runtime;
        sampler
            .batch_values
            .resize(runtime.nodes.len(), batch::BatchMemo::default());
        let width = misses.len();
        let levels = self.air.as_ref().map_or(self.levels, |air| {
            air.levels(sampler, bottom, width, |i| misses[i].key)
        });
        // Write into the final allocation. Check uniqueness once per column,
        // not once per lane, and finish every write before publishing.
        let mut rows: Vec<_> = misses
            .iter_mut()
            .map(|miss| {
                let values = miss
                    .values
                    .insert(std::iter::repeat_n(0.0, levels).collect());
                (miss.key, Arc::get_mut(values).unwrap())
            })
            .collect();
        let count = width * levels;
        sampler.entrance = batch::Entrance::find(sampler);
        sampler.deep_clamp = self.air.as_ref().and_then(|air| air.deep);
        sampler.cave_slab = self.slab;
        for start in (0..count).step_by(8) {
            let len = (count - start).min(8);
            let positions = std::array::from_fn(|lane| {
                let i = start + lane.min(len - 1);
                let (x, z) = rows[i % width].0;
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
                rows[i % width].1[i / width] = value;
            }
        }
        sampler.cave_slab = None;
        sampler.deep_clamp = None;
        sampler.entrance = None;
    }
}
