//! One finite stock per cell, including fractions invisible on the wire.
//! A normal liquid level is its own exact record; store only the exceptions.
use super::{CoreRegistry, Fluid, ResolvedStates, TickState, fluid_at, schedule_around};
use crate::boundary::BlockPos;
use mc_world::{BlockRegistry, BlockStateId};
use rustc_hash::{FxHashMap, FxHashSet};
use serde::{Deserialize, Serialize};
use std::hash::Hash;

pub(crate) const BUCKET: u16 = 48_000;
pub(crate) const LAYER: u16 = BUCKET / 8;
pub(crate) const BOTTLE: u16 = BUCKET / 3;
pub(crate) const QUENCH: u16 = BUCKET / 4;
const VAPOUR_DELAY: u64 = 1_200;

/// Absolute values, with distinct dirty keys even for removals. The journal
/// drains the keys; checkpoint capture reads the entire live collection.
#[derive(Debug)]
pub(crate) struct Table<K, V> {
    pub(crate) rows: FxHashMap<K, V>,
    pub(crate) dirty: FxHashSet<K>,
}

impl<K, V> Default for Table<K, V> {
    fn default() -> Self {
        Self {
            rows: FxHashMap::default(),
            dirty: FxHashSet::default(),
        }
    }
}

impl<K: Copy + Hash + Eq, V: Copy + Eq> Table<K, V> {
    pub(crate) fn get(&self, key: K) -> Option<V> {
        self.rows.get(&key).copied()
    }

    pub(crate) fn put(&mut self, key: K, value: Option<V>) {
        if self.get(key) == value {
            return;
        }
        match value {
            Some(row) => {
                self.rows.insert(key, row);
            }
            None => {
                self.rows.remove(&key);
            }
        }
        self.dirty.insert(key);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Remainder {
    pub(crate) kind: Fluid,
    pub(crate) q: u16,
}

/// The ordinal of a catchment never changes when another chunk is admitted.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Catchment {
    pub(crate) first: u64,
    pub(crate) anchor: u64,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Column {
    pub(crate) anchor: u64,
    pub(crate) runoff_q: u64,
    pub(crate) y: i32,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Atmosphere {
    pub(crate) step: u64,
    pub(crate) cloud_q: u64,
    pub(crate) owed_q: u64,
    pub(crate) rain_prefix: u64,
    pub(crate) cursor: u64,
    pub(crate) rate: u16,
    pub(crate) fraction: u16,
    pub(crate) clear_steps: u64,
}

#[derive(Debug, Default)]
pub(crate) struct Hydrology {
    pub(crate) atmosphere: Atmosphere,
    pub(crate) cells: Table<BlockPos, Remainder>,
    pub(crate) soil: Table<BlockPos, u16>,
    pub(crate) catchments: Table<[i32; 2], Catchment>,
    pub(crate) columns: Table<[i32; 2], Column>,
    pub(crate) held: Table<BlockPos, u64>,
    pub(crate) vapour: Table<u64, u64>,
    pub(crate) stats: FlowStats,
    pub(crate) totals: FlowStats,
    // Only live pressure observations. Neither stock nor durable deadlines.
    pub(crate) inlets: super::runoff::inlets::Inlets,
}

impl Hydrology {
    pub(crate) fn evaporate(&mut self, q: u64) {
        if q == 0 {
            return;
        }
        let due = self
            .atmosphere
            .step
            .checked_add(VAPOUR_DELAY)
            .expect("vapour maturity overflow");
        let existing = self.vapour.get(due).unwrap_or(0);
        self.vapour.put(
            due,
            Some(existing.checked_add(q).expect("vapour volume overflow")),
        );
    }

    /// Called once on the real transition, not on replay or republication.
    /// A kelp head hides the entire level, including exact eighths. Growing
    /// a body in its place transfers nothing; releasing it restores the
    /// ordinary sparse representation of the projected liquid.
    pub(crate) fn replaced(
        &mut self,
        blocks: &BlockRegistry,
        pos: BlockPos,
        old: Option<u32>,
        new: u32,
    ) {
        let previous = self.cells.get(pos);
        if kelp(blocks, new) {
            if old.is_some_and(|id| kelp(blocks, id)) {
                return;
            }
            if let Some(level) = old.and_then(|id| water_level(blocks, id)) {
                if previous.is_some_and(|cell| cell.fraction_at(level)) {
                    return;
                }
                let q = nominal(level);
                if q < BUCKET {
                    self.cells.put(
                        pos,
                        Some(Remainder {
                            kind: Fluid::Water,
                            q,
                        }),
                    );
                    return;
                }
            }
        } else if let Some(cell) = previous
            && old.is_some_and(|id| kelp(blocks, id))
            && water_level(blocks, new).is_some_and(|level| cell.fraction_at(level))
        {
            return;
        }
        if previous.is_some() {
            self.cells.put(pos, None);
        }
    }
}

pub(crate) fn kelp(blocks: &BlockRegistry, id: u32) -> bool {
    blocks
        .by_id(BlockStateId(id))
        .is_some_and(|b| matches!(b.block.id.path(), "kelp" | "kelp_plant"))
}

fn water_level(blocks: &BlockRegistry, id: u32) -> Option<u8> {
    let block = blocks.by_id(BlockStateId(id))?;
    if !matches!(block.block.id.path(), "water") {
        return None;
    }
    block
        .properties
        .iter()
        .find(|(key, _)| key == "level")?
        .1
        .parse()
        .ok()
}

/// The checkpoint can be read before its chunks. Validate each sparse
/// override against the resident owner before admitting any transaction.
impl Remainder {
    fn kelp_stock(self) -> bool {
        self.kind == Fluid::Water && (LAYER..BUCKET).contains(&self.q)
    }

    /// A fractional release has the normal flowing wire level, never a
    /// falling trace. An unchanged fraction needs no extra WAL postimage.
    fn fraction_at(self, level: u8) -> bool {
        (1..=7).contains(&level)
            && self.kelp_stock()
            && !self.q.is_multiple_of(LAYER)
            && self.q / LAYER == nominal(level) / LAYER
    }

    fn open(self, states: &ResolvedStates, block: u32) -> bool {
        !self.q.is_multiple_of(LAYER) && projected(states, self.kind, self.q) == block
    }

    pub(crate) fn belongs_to(self, registry: &CoreRegistry, block: u32) -> bool {
        self.open(&registry.states, block) || (self.kelp_stock() && kelp(&registry.blocks, block))
    }
}

/// Only for a known wet carrier. Source-sized segments have no override.
pub(crate) fn carried_water(state: &TickState, pos: BlockPos, block: u32) -> Option<u16> {
    match state.world.hydro.cells.get(pos) {
        None => Some(BUCKET),
        Some(cell) if cell.kelp_stock() && kelp(&state.registry.blocks, block) => Some(cell.q),
        Some(_) => None,
    }
}

/// An unregistered falling trace has one layer, not a bucket per metre.
pub(crate) fn nominal(level: u8) -> u16 {
    match level {
        0 => BUCKET,
        1..=7 => u16::from(8 - level) * LAYER,
        _ => LAYER,
    }
}

/// Free stock when the caller already read the block state at `pos`.
pub(crate) fn free_with_block(
    state: &TickState,
    pos: BlockPos,
    kind: Fluid,
    block: u32,
) -> Option<u16> {
    if let Some(cell) = state.world.hydro.cells.get(pos) {
        return (cell.kind == kind && cell.open(&state.registry.states, block)).then_some(cell.q);
    }
    if block == state.registry.states.air {
        return Some(0);
    }
    let (other, level) = fluid_at(&state.registry.states, block)?;
    (other == kind).then(|| nominal(level))
}

/// Free stock only: a waterlogged slab, bottle, plant or cauldron is a
/// separate carrier and cannot simultaneously supply an open-water face.
pub(crate) fn free(state: &TickState, pos: BlockPos, kind: Fluid) -> Option<u16> {
    let block = state.world.block_at(pos.x, pos.y, pos.z)?;
    free_with_block(state, pos, kind, block)
}

pub(crate) fn active(state: &TickState, pos: BlockPos) -> bool {
    state
        .world
        .is_block_active(pos.x.div_euclid(16), pos.z.div_euclid(16))
        && state
            .border
            .is_within_bounds(f64::from(pos.x) + 0.5, f64::from(pos.z) + 0.5)
        && active_in_column(state, pos)
}

pub(crate) fn active_with_block(state: &TickState, pos: BlockPos, block: u32) -> bool {
    state
        .world
        .is_block_active(pos.x.div_euclid(16), pos.z.div_euclid(16))
        && state
            .border
            .is_within_bounds(f64::from(pos.x) + 0.5, f64::from(pos.z) + 0.5)
        && active_in_column_with_block(state, pos, block)
}

pub(super) fn active_in_column_with_block(state: &TickState, pos: BlockPos, block: u32) -> bool {
    !crate::plugin_player::protects_cell(state, pos)
        && state
            .world
            .hydro
            .cells
            .get(pos)
            .is_none_or(|cell| cell.belongs_to(&state.registry, block))
}

/// A vertical probe inherits chunk activity, border and write admission
/// from the same (x, z). Protection and the block owner still depend on y.
pub(super) fn active_in_column(state: &TickState, pos: BlockPos) -> bool {
    !crate::plugin_player::protects_cell(state, pos)
        && state
            .world
            .block_at(pos.x, pos.y, pos.z)
            .is_some_and(|block| {
                state
                    .world
                    .hydro
                    .cells
                    .get(pos)
                    .is_none_or(|cell| cell.belongs_to(&state.registry, block))
            })
}

pub(crate) fn projection(state: &TickState, kind: Fluid, q: u16) -> u32 {
    projected(&state.registry.states, kind, q)
}

fn projected(states: &ResolvedStates, kind: Fluid, q: u16) -> u32 {
    assert!(q <= BUCKET, "liquid volume exceeds cell capacity");
    match q {
        0 => states.air,
        BUCKET => kind.source(states),
        _ if q < LAYER && kind == Fluid::Water => states.air,
        _ => kind.flowing(states, (q / LAYER) as u8),
    }
}

/// Apply a previously admitted absolute postimage. Changing the fraction
/// alone wakes adjacent pools but produces no gratuitous client block update.
pub(crate) fn write(
    state: &mut TickState,
    pos: BlockPos,
    kind: Fluid,
    q: u16,
    writes: &mut Vec<(BlockPos, u32)>,
) {
    let id = projection(state, kind, q);
    let old = state
        .world
        .block_at(pos.x, pos.y, pos.z)
        .expect("admitted liquid endpoint");
    let changed = old != id;
    let exact = (!q.is_multiple_of(LAYER)).then_some(Remainder { kind, q });
    if changed {
        super::set(state, writes, pos, id);
    } else {
        let previous = state.world.hydro.cells.get(pos);
        if previous == exact {
            return;
        }
        // The first/last film changes the exposed receiver without a wire
        // block change, so it bypasses the normal set_block invalidation.
        if kind == Fluid::Water && id == state.registry.states.air && (q == 0 || previous.is_none())
        {
            if state.world.hydro.atmosphere.owed_q != 0 || !state.world.hydro.held.rows.is_empty() {
                crate::weather::rain::before_write(&mut state.world, pos, id);
            }
            if state.world.hydro.atmosphere.rate != 0 {
                state.world.rain_edits.insert([pos.x, pos.z]);
            }
        }
    }
    state.world.hydro.cells.put(pos, exact);
    if !changed {
        state.world.hydro.inlets.cancel(pos);
        schedule_around(state, pos);
    }
}

/// Evaporation updates an exposed stock without waking lateral pools here.
/// Weather sweeps publish the wire change and wake only cells whose
/// neighbouring stock changed by a different amount in the same sweep.
pub(crate) fn weather_loss(
    state: &mut TickState,
    pos: BlockPos,
    kind: Fluid,
    q: u16,
    writes: &mut Vec<(BlockPos, u32)>,
) -> bool {
    let id = projection(state, kind, q);
    let old = state
        .world
        .block_at(pos.x, pos.y, pos.z)
        .expect("admitted liquid endpoint");
    let changed = old != id;
    let exact = (!q.is_multiple_of(LAYER)).then_some(Remainder { kind, q });
    if changed {
        super::set(state, writes, pos, id);
    } else {
        let previous = state.world.hydro.cells.get(pos);
        if previous == exact {
            return false;
        }
        if kind == Fluid::Water && id == state.registry.states.air && (q == 0 || previous.is_none())
        {
            if state.world.hydro.atmosphere.owed_q != 0 || !state.world.hydro.held.rows.is_empty() {
                crate::weather::rain::before_write(&mut state.world, pos, id);
            }
            if state.world.hydro.atmosphere.rate != 0 {
                state.world.rain_edits.insert([pos.x, pos.z]);
            }
        }
    }
    state.world.hydro.cells.put(pos, exact);
    state.world.hydro.inlets.cancel(pos);
    changed
}

#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct FlowStats {
    pub(crate) flow_tick: u64,
    pub(crate) flow_admitted: u64,
    pub(crate) flow_completed: u64,
    pub(crate) flow_deferred: u64,
    pub(crate) water_moved_q: u64,
    pub(crate) lava_moved_q: u64,
    pub(crate) quenched_q: u64,
}

impl Hydrology {
    /// Reports follow committed work, not wall time or a read of /hydro.
    /// Administrative placements can also pay contacts during a paused frame.
    pub(super) fn record(&mut self, tick: u64, delta: FlowStats) {
        if self.stats.flow_tick != tick {
            self.stats = FlowStats {
                flow_tick: tick,
                ..FlowStats::default()
            };
        }
        for s in [&mut self.stats, &mut self.totals] {
            s.flow_admitted += delta.flow_admitted;
            s.flow_completed += delta.flow_completed;
            s.flow_deferred += delta.flow_deferred;
            s.water_moved_q += delta.water_moved_q;
            s.lava_moved_q += delta.lava_moved_q;
            s.quenched_q += delta.quenched_q;
        }
    }
}
