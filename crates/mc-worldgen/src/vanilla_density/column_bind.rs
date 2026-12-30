//! A sparse height/pressure reader shares the first marker's immutable
//! columns. Other markers still use the scalar grid, as do uncompiled fields.
use super::*;
use field_pages::{Column, Window};

#[cfg(test)]
#[path = "column_bind_tests.rs"]
mod tests;

#[derive(Default)]
struct Binding {
    column: Option<Column>,
    tail_end: usize,
}

struct First {
    marker: Id,
    rows: Vec<Binding>,
    tails: Vec<Option<f32>>,
}

pub struct CornerGrid {
    regular: GridMemo,
    first: Option<First>,
}

impl CornerGrid {
    pub fn new(
        runtime: &DensityRuntime,
        min: [i32; 3],
        max: [i32; 3],
        program: Option<&BlockProgram>,
    ) -> Self {
        let bound = program
            .and_then(|program| program.slots.first())
            .map(|slot| slot.marker);
        let regular = GridMemo::new(runtime, min, max, GridKind::Corners { bound });
        let first = bound.map(|marker| {
            let mut rows = Vec::new();
            rows.resize_with(regular.size[0] * regular.size[2], Binding::default);
            First {
                marker,
                rows,
                tails: Vec::new(),
            }
        });
        Self { regular, first }
    }

    #[inline]
    pub fn get(&self, id: Id, point: [i32; 3]) -> Option<f32> {
        let Some(first) = self.first.as_ref().filter(|f| f.marker == id) else {
            return self.regular.get(id, point);
        };
        let [x, y, z] = self.regular.offset(point)?;
        let [nx, ny, _] = self.regular.size;
        let row = &first.rows[z * nx + x];
        if let Some(column) = &row.column
            && let Some(&value) = column.values.get(y)
        {
            return Some(value);
        }
        if row.tail_end == 0 {
            return None;
        }
        first.tails[row.tail_end - (ny - y)]
    }

    #[inline]
    pub fn put(&mut self, id: Id, point: [i32; 3], value: f32) {
        let Some(first) = self.first.as_mut().filter(|f| f.marker == id) else {
            return self.regular.put(id, point, value);
        };
        let Some([x, y, z]) = self.regular.offset(point) else {
            return;
        };
        let [nx, ny, _] = self.regular.size;
        let row = &mut first.rows[z * nx + x];
        // A query straddling the halo can seed individual corners before
        // a column binds. Index from the top so publishing a prefix neither
        // shifts nor loses a previously computed numeric corner above it.
        if row.tail_end == 0 {
            let prefix = row.column.as_ref().map_or(0, |column| column.values.len());
            row.tail_end = first.tails.len() + (ny - prefix);
            first.tails.resize(row.tail_end, None);
        }
        first.tails[row.tail_end - (ny - y)] = Some(value);
    }
}

impl BlockProgram {
    pub(in crate::vanilla_density) fn prepare_cell(
        &self,
        sampler: &mut DensitySampler<'_>,
        window: &mut Option<Window>,
        cx: i32,
        cz: i32,
    ) -> Option<i32> {
        let runtime = sampler.runtime;
        let chunk = sampler.chunk.as_mut()?;
        let grid = chunk.corners.as_ref()?;
        let first = grid.first.as_ref()?;
        let [left, bottom, back] = grid.regular.min;
        let [nx, _, nz] = grid.regular.size;
        let [x, _, z] = grid.regular.offset([cx, bottom, cz])?;
        grid.regular.offset([cx + 1, bottom, cz + 1])?;
        let base = z * nx + x;
        let destinations = [base, base + 1, base + nx, base + nx + 1];
        let mut cells = 0;
        let mut missing = 0u8;
        for (d, &index) in destinations.iter().enumerate() {
            if let Some(column) = &first.rows[index].column {
                cells = cells.max(column.cells);
            } else {
                missing |= 1 << d;
            }
        }
        if missing != 0 {
            let window = window.get_or_insert_with(|| {
                Window::new(
                    left,
                    back,
                    left + (nx - 1) as i32,
                    back + (nz - 1) as i32,
                    Vec::new(),
                )
            });
            let mut grid = chunk.corners.take().unwrap();
            let rows = &mut grid.first.as_mut().unwrap().rows;
            // Keep the original destination and encounter order even when
            // held and fresh corners are interleaved in the same cell.
            let keys = destinations
                .into_iter()
                .enumerate()
                .filter_map(|(d, index)| {
                    (missing & (1 << d) != 0)
                        .then_some((index, (cx + d as i32 % 2, cz + d as i32 / 2)))
                });
            let fresh = self.resolve_columns(sampler, window, keys, |index, winner| {
                rows[index].column = Some(winner.clone());
            });
            sampler.chunk.as_mut().unwrap().corners = Some(grid);
            cells = cells.max(fresh);
        }
        Some(runtime.min_y + Self::layers(runtime, cells) as i32)
    }
}
