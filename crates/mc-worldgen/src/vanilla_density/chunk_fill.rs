//! Whole-chunk `final_density` in two phases, bit-identical to sampling every
//! block through [`DensitySampler::sample_terrain`]:
//!
//! 1. the demanded lattice corners of `interpolated` inputs over the chunk, in
//!    full eight-lane batches of the lazy evaluator (its branches, bounds and
//!    flat caches unchanged);
//! 2. the graph outside `interpolated` (vanilla: 17 nodes, no noise) compiled
//!    once into straight-line ops and run over whole 256-column layers. Its
//!    nodes are pure. A closed branch can disappear over a whole vertical
//!    band; mixed bands still evaluate both arms and select per lane.
//!
//! Interpolation keeps `interpolate_corners`' operand order: Y lerps per
//! corner column, then X per corner row, then Z, each `from + t * (to - from)`.
use super::*;
use crate::terrain::ChunkSolids;
use crate::vanilla_density::VanillaDensity;

#[path = "field_columns.rs"]
mod field_columns;
#[path = "field_pages.rs"]
pub(in crate::vanilla_density) mod field_pages;
#[path = "lattice.rs"]
mod lattice;

/// The block-level graph of a field; `None` when it has a node this path
/// does not evaluate (noise, splines, column caches), so callers keep the
/// general sampler.
pub(crate) struct BlockProgram {
    ops: Vec<Op>,
    root: usize,
    slots: Vec<Slot>,
    columns: field_pages::Columns,
    levels: usize,
    gate: Option<lattice::Gate>,
}

struct Slot {
    marker: Id,
    input: Id,
    reg: usize,
}

#[derive(Clone, Copy)]
enum Op {
    Constant(f32),
    Add(usize, usize),
    Mul(usize, usize),
    /// Lazy `min(a, b)` keeps `a` when it is below `b`'s proven lower bound.
    Min(usize, usize, Option<f32>),
    Max(usize, usize, Option<f32>),
    Mapped(Mapped, usize),
    Clamp(usize, f32, f32),
    Gradient(i32, i32, f32, f32),
    Range(usize, f32, f32, usize, usize),
    Slot,
}

impl BlockProgram {
    pub(crate) fn compile(runtime: &DensityRuntime, field: Id) -> Option<Self> {
        let bottom = runtime.min_y.div_euclid(runtime.cell_height);
        let top = (runtime.min_y + runtime.height - 1).div_euclid(runtime.cell_height) + 1;
        let levels = (top - bottom + 1) as usize;
        let mut program = Self {
            ops: Vec::new(),
            root: 0,
            slots: Vec::new(),
            columns: field_pages::Columns::new(levels),
            levels,
            gate: None,
        };
        let mut memo = HashMap::new();
        program.root = program.emit(runtime, field, &mut memo)?;
        program.gate = lattice::Gate::compile(&program, runtime);
        Some(program)
    }

    /// Can a nonpositive first slot ever produce a solid? Follow just
    /// sign-preserving ops to the root; an unproven graph needs every layer.
    fn air_above_first_slot(&self) -> bool {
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

    fn emit(
        &mut self,
        runtime: &DensityRuntime,
        id: Id,
        memo: &mut HashMap<Id, usize>,
    ) -> Option<usize> {
        if let Some(&reg) = memo.get(&id) {
            return Some(reg);
        }
        let bound = |side: usize, b: Id| {
            bounds(runtime, b, &mut HashMap::new(), &mut Vec::new()).map(|bound| bound[side])
        };
        let op = match &runtime.nodes[id] {
            Node::Constant(value) => Op::Constant(*value as f32),
            Node::Binary(kind, a, b) => {
                let (ra, rb) = (self.emit(runtime, *a, memo)?, self.emit(runtime, *b, memo)?);
                match kind {
                    Binary::Add => Op::Add(ra, rb),
                    Binary::Mul => Op::Mul(ra, rb),
                    Binary::Min => Op::Min(ra, rb, bound(0, *b)),
                    Binary::Max => Op::Max(ra, rb, bound(1, *b)),
                }
            }
            Node::Mapped(kind, input) => Op::Mapped(*kind, self.emit(runtime, *input, memo)?),
            Node::Clamp(input, min, max) => {
                Op::Clamp(self.emit(runtime, *input, memo)?, *min as f32, *max as f32)
            }
            Node::Gradient(from_y, to_y, from, to) => {
                Op::Gradient(*from_y, *to_y, *from as f32, *to as f32)
            }
            Node::Range(input, min, max, inside, outside) => Op::Range(
                self.emit(runtime, *input, memo)?,
                *min as f32,
                *max as f32,
                self.emit(runtime, *inside, memo)?,
                self.emit(runtime, *outside, memo)?,
            ),
            Node::Marker(Marker::Interpolated, input) => {
                if let Some(slot) = self.slots.iter().find(|slot| slot.input == *input) {
                    memo.insert(id, slot.reg);
                    return Some(slot.reg);
                }
                self.slots.push(Slot {
                    marker: id,
                    input: *input,
                    reg: self.ops.len(),
                });
                Op::Slot
            }
            // Terrain-mode evaluation treats these as transparent.
            Node::Marker(Marker::CacheOnce | Marker::CacheAllInCell | Marker::Pass, input) => {
                let reg = self.emit(runtime, *input, memo)?;
                memo.insert(id, reg);
                return Some(reg);
            }
            _ => return None,
        };
        self.ops.push(op);
        let reg = self.ops.len() - 1;
        memo.insert(id, reg);
        Some(reg)
    }
}

const LANES: usize = 256;

#[derive(Default)]
struct Workspace {
    lattice: lattice::Lattice,
    regs: Vec<[f32; LANES]>,
}

thread_local! {
    // Scratch only. Reusable field values belong to the immutable program.
    static WORK: std::cell::RefCell<Workspace> = std::cell::RefCell::default();
}

/// Full densities (including the exact negative values above the surface).
pub(crate) fn fill(
    runtime: &std::sync::Arc<DensityRuntime>,
    program: &BlockProgram,
    min_x: i32,
    min_z: i32,
    output: &mut [f32],
) {
    WORK.with_borrow_mut(|work| {
        let origin = (min_x, min_z);
        let layers = work.lattice.evaluate(runtime, program, origin, false);
        let output = output.as_chunks_mut::<LANES>().0;
        work.layers(runtime, program, origin, layers, |i, layer| {
            output[i] = *layer
        });
    });
}

impl VanillaDensity {
    /// Evaluate only demanded masks, even for a disjoint front. Adjacent
    /// masks share corner columns rather than requiring a rectangular batch.
    pub(crate) fn solid_batch(
        &self,
        origins: impl ExactSizeIterator<Item = (i32, i32)>,
    ) -> impl ExactSizeIterator<Item = ChunkSolids> {
        let height = self.height() as usize;
        let mut values = Vec::new();
        origins.map(move |origin| {
            let Some(program) = &self.block_program else {
                values.resize(height * LANES, 0.0);
                self.fill_density_chunk(origin.0, origin.1, &mut values);
                return ChunkSolids::from_densities(&values, height);
            };
            WORK.with_borrow_mut(|work| {
                let layers = work.lattice.evaluate(&self.runtime, program, origin, true);
                let stride = ChunkSolids::words_per_column(height);
                // Pack one contiguous SIMD layer at a time, transposing to
                // column-major only when a whole word is ready.
                let mut words = vec![0; LANES * stride].into_boxed_slice();
                let mut bits = [0u32; LANES];
                work.layers(&self.runtime, program, origin, layers, |i, layer| {
                    for (word, &density) in bits.iter_mut().zip(layer) {
                        *word |= u32::from(density > 0.0) << (i % 32);
                    }
                    if i % 32 == 31 || i + 1 == layers {
                        for (col, &word) in bits.iter().enumerate() {
                            words[col * stride + i / 32] = word;
                        }
                        bits.fill(0);
                    }
                });
                ChunkSolids::from_words(words, height)
            })
        })
    }
}

impl Workspace {
    fn layers(
        &mut self,
        runtime: &DensityRuntime,
        program: &BlockProgram,
        (min_x, min_z): (i32, i32),
        layers: usize,
        mut emit: impl FnMut(usize, &[f32; LANES]),
    ) {
        let (width, height) = (runtime.cell_width, runtime.cell_height);
        let corner_x = min_x.div_euclid(width);
        let corner_z = min_z.div_euclid(width);
        let level_0 = runtime.min_y.div_euclid(height);
        let nx = ((min_x + 15).div_euclid(width) - corner_x + 2) as usize;
        let nz = ((min_z + 15).div_euclid(width) - corner_z + 2) as usize;
        self.regs.resize(program.ops.len(), [0.0; LANES]);
        // At most one corner per block plus the upper endpoint. A Z
        // interpolation only needs the last two complete X rows.
        let mut y_lerped = [0.0; 17];
        let mut x_lerped = [[0.0; 16]; 2];
        let fraction = |v: i32, size: i32| (v - v.div_euclid(size) * size) as f32 / size as f32;
        let columns = |min: i32, corner: i32| -> [(usize, f32); 16] {
            std::array::from_fn(|i| {
                let value = min + i as i32;
                (
                    (value.div_euclid(width) - corner) as usize,
                    fraction(value, width),
                )
            })
        };
        let column_x = columns(min_x, corner_x);
        let column_z = columns(min_z, corner_z);
        for offset in 0..layers {
            let y = runtime.min_y + offset as i32;
            let level = (y.div_euclid(height) - level_0) as usize;
            let ty = fraction(y, height);
            let folded = self.lattice.folded(program, level);
            let slots = folded.map_or(&program.slots[..], |gate| &program.slots[..gate.slot]);
            for (slot, field) in slots.iter().enumerate() {
                let out = &mut self.regs[field.reg];
                let mut z = 0;
                for row in 0..nz {
                    let below = self.lattice.row(slot, level, row, nx);
                    let above = self.lattice.row(slot, level + 1, row, nx);
                    for ((lerped, from), to) in y_lerped.iter_mut().zip(below).zip(above) {
                        *lerped = lerp(ty, *from, *to);
                    }
                    for (x, &(cell, tx)) in column_x.iter().enumerate() {
                        x_lerped[row % 2][x] = lerp(tx, y_lerped[cell], y_lerped[cell + 1]);
                    }
                    while z < 16 && column_z[z].0 + 1 == row {
                        let from = &x_lerped[(row + 1) % 2];
                        let to = &x_lerped[row % 2];
                        for x in 0..16 {
                            out[z * 16 + x] = lerp(column_z[z].1, from[x], to[x]);
                        }
                        z += 1;
                    }
                }
            }
            if let Some(gate) = folded {
                run(
                    &program.ops[..program.slots[gate.slot].reg],
                    &mut self.regs,
                    y,
                    0,
                );
                self.regs[gate.range].fill(gate.value);
                run(&program.ops, &mut self.regs, y, gate.range + 1);
            } else {
                run(&program.ops, &mut self.regs, y, 0);
            }
            emit(offset, &self.regs[program.root]);
        }
    }
}

fn run(ops: &[Op], regs: &mut [[f32; LANES]], y: i32, start: usize) {
    for (index, op) in ops.iter().enumerate().skip(start) {
        let (done, rest) = regs.split_at_mut(index);
        let out = &mut rest[0];
        match *op {
            Op::Constant(value) => out.fill(value),
            Op::Add(a, b) => lanes2(out, &done[a], &done[b], |a, b| a + b),
            Op::Mul(a, b) => lanes2(
                out,
                &done[a],
                &done[b],
                |a, b| {
                    if a == 0.0 { 0.0 } else { a * b }
                },
            ),
            Op::Min(a, b, low) => match low {
                Some(low) => lanes2(
                    out,
                    &done[a],
                    &done[b],
                    |a, b| if a < low { a } else { a.min(b) },
                ),
                None => lanes2(out, &done[a], &done[b], f32::min),
            },
            Op::Max(a, b, high) => match high {
                Some(high) => lanes2(
                    out,
                    &done[a],
                    &done[b],
                    |a, b| if a > high { a } else { a.max(b) },
                ),
                None => lanes2(out, &done[a], &done[b], f32::max),
            },
            Op::Mapped(kind, a) => {
                let a = &done[a];
                match kind {
                    Mapped::Abs => lanes1(out, a, f32::abs),
                    Mapped::Square => lanes1(out, a, |v| v * v),
                    Mapped::Cube => lanes1(out, a, |v| v * v * v),
                    Mapped::HalfNegative => lanes1(out, a, |v| if v > 0.0 { v } else { v * 0.5 }),
                    Mapped::QuarterNegative => {
                        lanes1(out, a, |v| if v > 0.0 { v } else { v * 0.25 })
                    }
                    Mapped::Invert => lanes1(out, a, |v| 1.0 / v),
                    Mapped::Squeeze => lanes1(out, a, |v| {
                        let v = v.clamp(-1.0, 1.0);
                        v / 2.0 - v * v * v / 24.0
                    }),
                }
            }
            Op::Clamp(a, min, max) => lanes1(out, &done[a], |v| v.clamp(min, max)),
            Op::Gradient(from_y, to_y, from, to) => out.fill(lerp(
                ((y as f32 - from_y as f32) / (to_y - from_y) as f32).clamp(0.0, 1.0),
                from,
                to,
            )),
            Op::Range(input, min, max, inside, outside) => {
                let (input, inside, outside) = (&done[input], &done[inside], &done[outside]);
                for lane in 0..LANES {
                    out[lane] = if input[lane] >= min && input[lane] < max {
                        inside[lane]
                    } else {
                        outside[lane]
                    };
                }
            }
            Op::Slot => {}
        }
    }
}

#[inline(always)]
fn lanes1(out: &mut [f32; LANES], a: &[f32; LANES], f: impl Fn(f32) -> f32) {
    for (out, a) in out.iter_mut().zip(a) {
        *out = f(*a);
    }
}

#[inline(always)]
fn lanes2(out: &mut [f32; LANES], a: &[f32; LANES], b: &[f32; LANES], f: impl Fn(f32, f32) -> f32) {
    for ((out, a), b) in out.iter_mut().zip(a).zip(b) {
        *out = f(*a, *b);
    }
}
