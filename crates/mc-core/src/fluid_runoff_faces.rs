//! Searches from different inlets can revisit the same beds and banks.
//! Remember exact cell observations, never a traversal result.
use super::{
    BUCKET, BlockPos, Cell, DOWN, Fluid, Outlet, TickState, WINDOW, descent, hydro, offset,
    vessel_active_with_block,
};
use std::hash::BuildHasher;

// Four windows of heads. Collisions just replace an observation; neither
// the address nor the order of a subsequent search depends on this table.
const HEADS: usize = 4 * WINDOW;

#[derive(Debug, Default)]
pub(super) struct Faces {
    rows: Vec<Option<Row>>,
    cells: Vec<Option<Observation>>,
    epoch: u32,
}

#[derive(Debug, Clone, Copy)]
struct Observation {
    epoch: u32,
    kind: Fluid,
    cell: Cell,
    supported: bool,
}

#[derive(Debug)]
struct Row {
    epoch: u32,
    from: Cell,
    kind: Fluid,
    sides: [Option<Probe>; 4],
}

#[derive(Debug, Clone, Copy)]
enum Probe {
    Closed,
    Open(Outlet, bool),
}

impl super::Runoff {
    // A positive hit proves active, unspent water. The wave, any transfer,
    // a new reservation or a rejected wash ends that proof before reuse.
    pub(super) fn pipe_cell(
        &mut self,
        s: &TickState,
        from: BlockPos,
        at: BlockPos,
    ) -> Option<Cell> {
        if let Some(hit) = self.faces.observation(at, Fluid::Water) {
            return Some(hit.cell);
        }
        // Never cache a refusal: a cold face must register each owner.
        if !self.available(s, from, at) {
            return None;
        }
        let cell = Cell::at(s, at, Fluid::Water)?;
        // Only an upward probe stands on the current pipe head: an
        // admitted full cell with no room for descent. Other directions
        // prove stock, not what is underneath it.
        self.faces.remember(Fluid::Water, cell, at.y > from.y);
        Some(cell)
    }

    pub(super) fn bank(
        &mut self,
        s: &TickState,
        from: Cell,
        kind: Fluid,
        side: usize,
        at: BlockPos,
        waiting_drop: &mut bool,
    ) -> Option<(Outlet, bool)> {
        if let Some(hit) = self.faces.observation(at, kind)
            && hit.supported
        {
            // Bare neighbours have the current approach's capacity.
            return Some((
                Outlet {
                    cell: hit.cell,
                    wash: None,
                    capacity: from.q,
                },
                false,
            ));
        }
        if !self.unspent(s, from.pos, at, false) {
            // A just-drained lip will wake this pool on its next deadline.
            if self.used.contains(&at)
                && hydro::free(s, at, kind) == Some(0)
                && descent(s, at, kind).is_some()
            {
                *waiting_drop = true;
            }
            return None;
        }
        self.faces.probe(s, from, kind, side, at)
    }
}

impl Faces {
    // A 16-wide plane keeps a compact lateral window in distinct slots.
    // Skew successive pipe layers by 55: in 256 slots the closest alias
    // is nine steps away. The slot is only a hint; check the entire key.
    fn cell_index(at: BlockPos) -> usize {
        at.x.wrapping_add(at.z << 4)
            .wrapping_add(at.y.wrapping_mul(55)) as usize
            % HEADS
    }

    fn observation(&self, at: BlockPos, kind: Fluid) -> Option<Observation> {
        let hit = (*self.cells.get(Self::cell_index(at))?)?;
        (hit.epoch == self.epoch && hit.kind == kind && hit.cell.pos == at).then_some(hit)
    }

    fn remember(&mut self, kind: Fluid, cell: Cell, supported: bool) {
        if self.cells.is_empty() {
            self.cells.resize(HEADS, None);
        }
        self.cells[Self::cell_index(cell.pos)] = Some(Observation {
            epoch: self.epoch,
            kind,
            cell,
            supported,
        });
    }

    pub(super) fn invalidate(&mut self) {
        self.epoch = self.epoch.wrapping_add(1);
        if self.epoch == 0 {
            self.rows.clear();
            self.cells.clear();
        }
    }

    fn probe(
        &mut self,
        s: &TickState,
        from: Cell,
        kind: Fluid,
        side: usize,
        at: BlockPos,
    ) -> Option<(Outlet, bool)> {
        if self.rows.is_empty() {
            self.rows.resize_with(HEADS, || None);
        }
        let index = rustc_hash::FxBuildHasher.hash_one(from.pos) as usize % HEADS;
        let slot = &mut self.rows[index];
        let row = match slot {
            Some(row) if row.epoch == self.epoch && row.from == from && row.kind == kind => row,
            _ => slot.insert(Row {
                epoch: self.epoch,
                from,
                kind,
                sides: [None; 4],
            }),
        };
        let probe = row.sides[side].get_or_insert_with(|| {
            let Some(block) = s.world.block_at(at.x, at.y, at.z) else {
                return Probe::Closed;
            };
            if !vessel_active_with_block(s, at, block) {
                return Probe::Closed;
            }
            let Some(out) = Outlet::at_with_block(s, from, at, kind, block) else {
                return Probe::Closed;
            };
            let below = offset(at, DOWN);
            let Some(below_block) = s.world.block_at(below.x, below.y, below.z) else {
                return Probe::Closed;
            };
            if !hydro::active_in_column_with_block(s, below, below_block) {
                return Probe::Closed;
            }
            // An untouched lip can receive stock after the fall pass but
            // cannot send that inflow down until the next wave.
            Probe::Open(
                out,
                Outlet::at_with_block(s, Cell { pos: at, q: BUCKET }, below, kind, below_block)
                    .is_some(),
            )
        });
        match *probe {
            Probe::Closed => None,
            Probe::Open(out, drops) => {
                if !drops
                    && ((kind == Fluid::Water && out.cell.q != 0)
                        || (kind == Fluid::Lava && out.cell.q >= hydro::LAYER))
                {
                    self.remember(kind, out.cell, true);
                }
                Some((out, drops))
            }
        }
    }
}
