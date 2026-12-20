//! A closed face at a cold boundary must wake when both columns are active.
//! Seed from actual stock, never from the fact that a saved tick once existed.
use super::inlets::{Inlets, Seam};
use super::{
    BlockPos, ChunkPos, DOWN, Fluid, MAX_HEAD, SIDES, TickState, UP, WINDOW, descent, fluid_at,
    hydro, offset, vessel_active,
};
use crate::command_border::Border;
use mc_world::SECTION_VOLUME;
use rustc_hash::FxHashMap;
use std::collections::{BTreeMap, btree_map::Entry};

const SECTION_BUDGET: usize = 96;
const CELL_BUDGET: usize = 4096;
const SEED_BUDGET: usize = 16;
const WAKE_BUDGET: usize = 32;
// Retain work, not chunks, across short visits. A cache miss simply scans
// the whole column from its first section on the next admission.
const EVICTED_CURSORS: usize = 2048;
const DISCOVER_BUDGET: usize = 32;

struct Budget {
    sections: usize,
    cells: usize,
    seeds: usize,
    rediscover: usize,
}

impl Budget {
    fn spent(&self) -> bool {
        self.sections == 0 || self.cells == 0 || self.seeds == 0 || self.rediscover == 0
    }
}

#[derive(Default, Debug)]
struct Cursor {
    turn: u64,
    next: usize,
    remaining: usize,
    discover: bool,
    border: bool,
}

impl Cursor {
    fn advance(&mut self, count: usize, volume: usize) {
        self.remaining -= count;
        self.next += count;
        if self.next == volume {
            self.next = 0;
        }
    }
}

#[derive(Debug)]
struct Wait {
    turn: u64,
    // A parked remote inlet must not restart a whole column scan on
    // unrelated activity changes after the actual boundary already woke.
    scan: bool,
}

#[derive(Default, Debug)]
pub(super) struct Admissions {
    scans: FxHashMap<ChunkPos, Cursor>,
    // A repeated request preserves both the cell and the place in line.
    ready: BTreeMap<u64, ChunkPos>,
    evicted: BTreeMap<u64, ChunkPos>,
    turn: u64,
    // One dependency per (owner, cold) pair. Index both ways so eviction
    // cancels only this owner's waits without leaving stale queue entries.
    waiting: BTreeMap<Seam, Wait>,
    // Border-closed faces are cell-level waits: the owner column scans
    // exposed sources when the border admits their target, including after
    // cold readmission. Entries survive eviction until that scan.
    border: Option<Border>,
    border_waiting: BTreeMap<[i32; 4], ()>,
    asleep: BTreeMap<u64, Seam>,
    revision: u64,
    wake_through: u64,
    inlet_through: u64,
}

impl Admissions {
    #[cfg(test)]
    pub(super) fn has_pending(&self) -> bool {
        !self.ready.is_empty() || !self.scans.is_empty()
    }

    pub(super) fn request(&mut self, pos: ChunkPos, discover: bool) {
        let cursor = self.scans.entry(pos).or_insert_with(|| {
            self.turn += 1;
            Cursor {
                turn: self.turn,
                ..Cursor::default()
            }
        });
        // Start a full lap at the next unvisited cell. Contents behind the
        // cursor may have changed, but cannot preempt the unvisited suffix.
        cursor.remaining = 0;
        cursor.discover |= discover;
        self.evicted.remove(&cursor.turn);
        self.ready.insert(cursor.turn, pos);
        if discover {
            self.arm_border(pos);
        }
    }

    fn request_border(&mut self, pos: ChunkPos) {
        self.request(pos, true);
        if let Some(cursor) = self.scans.get_mut(&pos) {
            cursor.border = true;
        }
    }

    fn arm_border(&mut self, pos: ChunkPos) {
        let Some(border) = self.border else {
            return;
        };
        let first = [pos.x, pos.z, i32::MIN, i32::MIN];
        let last = [pos.x, pos.z, i32::MAX, i32::MAX];
        let mut admitted = Vec::new();
        for (&wait, _) in self.border_waiting.range(first..=last) {
            let [_x, _z, tx, tz] = wait;
            if border.is_within_bounds(f64::from(tx) + 0.5, f64::from(tz) + 0.5) {
                admitted.push(wait);
            }
        }
        if admitted.is_empty() {
            return;
        }
        for wait in admitted {
            self.border_waiting.remove(&wait);
        }
        if let Some(cursor) = self.scans.get_mut(&pos) {
            cursor.border = true;
        }
    }

    pub(super) fn evict(&mut self, chunks: &[ChunkPos], inlets: &mut Inlets) {
        for &pos in chunks {
            inlets.evict(pos);
            if let Some(cursor) = self.scans.get(&pos) {
                self.ready.remove(&cursor.turn);
                self.evicted.insert(cursor.turn, pos);
                if self.evicted.len() > EVICTED_CURSORS {
                    let (_, old) = self.evicted.pop_first().expect("over capacity");
                    self.scans.remove(&old);
                }
            }
            let first = [pos.x, pos.z, i32::MIN, i32::MIN];
            let last = [pos.x, pos.z, i32::MAX, i32::MAX];
            while let Some((&pair, wait)) = self.waiting.range(first..=last).next() {
                self.asleep.remove(&wait.turn);
                self.waiting.remove(&pair);
                while let Some((id, at)) = inlets.first(pair) {
                    inlets.release(pair, id, at);
                }
            }
        }
    }

    pub(super) fn wait(&mut self, cold: ChunkPos, owner: ChunkPos) -> Seam {
        let pair = [owner.x, owner.z, cold.x, cold.z];
        self.sleep(pair, true);
        pair
    }

    pub(super) fn border_wait(&mut self, target: BlockPos, owner: ChunkPos) {
        self.border_waiting
            .insert([owner.x, owner.z, target.x, target.z], ());
    }

    fn poll_border(&mut self, state: &TickState) {
        let border = state.border;
        if self.border == Some(border) {
            return;
        }
        self.border = Some(border);
        let mut woken = Vec::new();
        self.border_waiting.retain(|&[x, z, tx, tz], _| {
            if !border.is_within_bounds(f64::from(tx) + 0.5, f64::from(tz) + 0.5) {
                return true;
            }
            if state.world.has_chunk(x, z) && state.world.is_block_active(x, z) {
                woken.push(ChunkPos { x, z });
                false
            } else {
                true
            }
        });
        for owner in woken {
            self.request_border(owner);
        }
    }

    fn sleep(&mut self, pair: Seam, scan: bool) {
        match self.waiting.entry(pair) {
            Entry::Occupied(mut entry) => entry.get_mut().scan |= scan,
            Entry::Vacant(entry) => {
                self.turn += 1;
                entry.insert(Wait {
                    turn: self.turn,
                    scan,
                });
                self.asleep.insert(self.turn, pair);
            }
        }
    }

    fn resume_inlet(state: &mut TickState, pair: Seam, id: u64, at: BlockPos, budget: &mut Budget) {
        let source = super::chunk(at);
        if state.world.has_chunk(source.x, source.z)
            && !state.world.is_block_active(source.x, source.z)
        {
            state.world.hydro.inlets.postpone(pair, id, at);
            return;
        }
        state.world.hydro.inlets.release(pair, id, at);
        let below = offset(at, super::DOWN);
        if state.fluid_ticks.queued_at(at)
            || !vessel_active(state, at)
            || !hydro::active_in_column(state, below)
            || !super::Runoff::has_head(state, at, below)
        {
            return;
        }
        let Some(q) = hydro::free(state, at, Fluid::Water).filter(|&q| q >= hydro::LAYER) else {
            return;
        };
        let deadline = crate::fluids::now(state) + Fluid::Water.delay(state.dimension);
        state
            .fluid_ticks
            .schedule_resolved(at, (Fluid::Water, q != hydro::BUCKET), deadline, 0);
        budget.seeds -= 1;
    }

    fn wake(&mut self, state: &mut TickState, budget: &mut Budget) {
        // Finish the current prefix before admitting postponed sources
        // again. Otherwise repeated ticket churn can trap every wake slot
        // behind the same inactive inlets.
        if self.revision != state.world.active_revision()
            && (self.inlet_through == state.world.hydro.inlets.through()
                || self
                    .asleep
                    .first_key_value()
                    .is_none_or(|(&turn, _)| turn > self.wake_through))
        {
            self.revision = state.world.active_revision();
            self.wake_through = self.turn;
            self.inlet_through = state.world.hydro.inlets.through();
        }
        for _ in 0..WAKE_BUDGET {
            let Some(entry) = self.asleep.first_entry() else {
                break;
            };
            if *entry.key() > self.wake_through {
                break;
            }
            let pair @ [x, z, cx, cz] = *entry.get();
            let owner = ChunkPos { x, z };
            if !state.world.has_chunk(x, z) {
                // A rejected resident can disappear outside normal eviction.
                self.evict(&[owner], &mut state.world.hydro.inlets);
                continue;
            }
            let active = state.world.is_block_active(cx, cz);
            let mut pending = false;
            if active && let Some((id, at)) = state.world.hydro.inlets.first(pair) {
                pending = true;
                if id <= self.inlet_through && state.world.is_block_active(x, z) {
                    if budget.spent() {
                        break;
                    }
                    // One inlet per wake slot. Keep the original turn until
                    // its entire prefix is consumed, including across ticks.
                    budget.cells -= 1;
                    Self::resume_inlet(state, pair, id, at, budget);
                    let next = state.world.hydro.inlets.first(pair);
                    if next.is_some_and(|(n, _)| n <= self.inlet_through) {
                        continue;
                    }
                    pending = next.is_some();
                }
            }
            entry.remove();
            let wait = self.waiting.remove(&pair).expect("indexed seam");
            if active && wait.scan {
                self.request(owner, false);
            }
            if !active || pending {
                self.sleep(pair, !active && wait.scan);
            }
        }
    }

    pub(super) fn scan(&mut self, state: &mut TickState) {
        self.poll_border(state);
        let mut budget = Budget {
            sections: SECTION_BUDGET,
            cells: CELL_BUDGET,
            seeds: SEED_BUDGET,
            rediscover: DISCOVER_BUDGET,
        };
        self.wake(state, &mut budget);
        if self.ready.is_empty() {
            return;
        }
        let now = crate::fluids::now(state);
        while !budget.spent() {
            // A just-loaded column re-examines its boundary before queued
            // partial laps can spend the cell budget.
            let Some(turn) = self
                .ready
                .iter()
                .find_map(|(turn, pos)| {
                    self.scans
                        .get(pos)
                        .is_some_and(|cursor| cursor.discover)
                        .then_some(*turn)
                })
                .or_else(|| self.ready.keys().next().copied())
            else {
                break;
            };
            let pos = self.ready.remove(&turn).expect("queued scan");
            let mut cursor = self.scans.remove(&pos).expect("queued scan");
            self.scan_column(state, pos, &mut cursor, &mut budget, now);
            if cursor.remaining == 0 {
                continue;
            }
            if state.world.is_block_active(pos.x, pos.z) {
                // Yield a partial column to everyone already in line.
                self.turn += 1;
                cursor.turn = self.turn;
                self.ready.insert(cursor.turn, pos);
            } else {
                cursor.discover = false;
                self.wait(pos, pos);
            }
            self.scans.insert(pos, cursor);
        }
    }

    // A dormant full pipe has no due row after a chunk is loaded or its seam
    // returns. Walk its bounded full-water graph from the active boundary to
    // a free donor and receiver. Schedule only the donor; normal pressure
    // still decides whether any transfer occurs.
    fn rediscover(state: &mut TickState, at: BlockPos, budget: &mut Budget, now: u64) {
        budget.rediscover -= 1;
        let mut queue = [(at, 0u8, at.y); WINDOW];
        let mut seen = [at; WINDOW];
        let mut donors = [(at, 0u16, 0i32); WINDOW];
        let mut receivers = [(at, 0u16, 0i32); WINDOW];
        let (mut head, mut tail) = (0usize, 1usize);
        let (mut seen_len, mut donor_len, mut receiver_len) = (1usize, 0usize, 0usize);
        while head < tail {
            let (pos, depth, peak) = queue[head];
            head += 1;
            let above = offset(pos, UP);
            if let Some(q) = hydro::free(state, above, Fluid::Water)
                && vessel_active(state, above)
                && super::Runoff::surface(state, above)
            {
                if q >= hydro::LAYER
                    && peak < above.y
                    && vessel_active(state, pos)
                    && hydro::active_in_column(state, pos)
                    && !state.fluid_ticks.queued_at(above)
                {
                    donors[donor_len] = (above, q, peak);
                    donor_len += 1;
                }
                if q < hydro::BUCKET {
                    receivers[receiver_len] = (above, q, peak);
                    receiver_len += 1;
                }
            }
            if depth + 1 >= MAX_HEAD as u8 {
                continue;
            }
            for step in [DOWN, SIDES[0], SIDES[1], SIDES[2], SIDES[3], UP] {
                if tail == WINDOW {
                    break;
                }
                let next = offset(pos, step);
                if seen[..seen_len].contains(&next)
                    || !vessel_active(state, next)
                    || hydro::free(state, next, Fluid::Water) != Some(hydro::BUCKET)
                {
                    continue;
                }
                seen[seen_len] = next;
                seen_len += 1;
                queue[tail] = (next, depth + 1, peak.max(next.y));
                tail += 1;
            }
        }
        let mut found = None;
        'pairs: for &(donor, stock, _) in &donors[..donor_len] {
            for &(receiver, target, peak) in &receivers[..receiver_len] {
                if donor == receiver || receiver.y > donor.y || peak >= donor.y {
                    continue;
                }
                let difference = i64::from(donor.y - receiver.y) * i64::from(hydro::BUCKET)
                    + i64::from(stock)
                    - i64::from(target);
                if difference <= 0 {
                    continue;
                }
                let q = (difference / 2).min(i64::from(hydro::LAYER)) as u16;
                let q = q.min(hydro::BUCKET - target);
                if q > 0 && target + q >= hydro::LAYER {
                    found = Some((donor, stock));
                    break 'pairs;
                }
            }
        }
        let Some((donor, stock)) = found else {
            return;
        };
        let deadline = now + Fluid::Water.delay(state.dimension);
        if state.fluid_ticks.schedule_resolved(
            donor,
            (Fluid::Water, stock != hydro::BUCKET),
            deadline,
            0,
        ) {
            budget.seeds -= 1;
        }
    }

    fn scan_column(
        &mut self,
        state: &mut TickState,
        pos: ChunkPos,
        cursor: &mut Cursor,
        budget: &mut Budget,
        now: u64,
    ) {
        let Some(chunk) = state.world.chunk(pos) else {
            budget.sections -= 1;
            cursor.remaining = 0;
            return;
        };
        let volume = chunk.sections.len() * SECTION_VOLUME;
        if cursor.remaining == 0 {
            cursor.remaining = volume;
        }
        let mut pending = [(BlockPos { x: 0, y: 0, z: 0 }, 0, 0); DISCOVER_BUDGET];
        let mut pending_len = 0usize;
        let states = &state.registry.states;
        while cursor.remaining != 0 && !budget.spent() {
            budget.sections -= 1;
            let layer = cursor.next / SECTION_VOLUME;
            let section = &chunk.sections[layer];
            let start = cursor.next % SECTION_VOLUME;
            let count = (SECTION_VOLUME - start).min(cursor.remaining);
            if !crate::world::section_matches(section, &mut |id| fluid_at(states, id.0).is_some()) {
                cursor.advance(count, volume);
                continue;
            }
            if !state.world.is_block_active(pos.x, pos.z) {
                cursor.discover = false;
                break;
            }
            let base_y = chunk.geometry().min_y() + layer as i32 * 16;
            let end = start + count.min(budget.cells);
            let mut index = start;
            while index < end && budget.seeds != 0 {
                let dx = (index & 15) as u8;
                let dz = ((index >> 4) & 15) as u8;
                let dy = (index >> 8) as u8;
                index += 1;
                let id = section.get(dx, dy, dz).0;
                let Some((kind, level)) = fluid_at(states, id) else {
                    continue;
                };
                // Interior sources have no inactive face and no unowned
                // imported flow to resume. Edits wake them via schedule().
                if level == 0 && dx != 0 && dx != 15 && dz != 0 && dz != 15 {
                    if !cursor.border {
                        continue;
                    }
                    // A border-admitted scan revisits exposed interior sources;
                    // skip homogeneous full-source interiors.
                    if [(1, 0), (-1, 0), (0, 1), (0, -1)].iter().all(|&(ox, oz)| {
                        section
                            .get((i32::from(dx) + ox) as u8, dy, (i32::from(dz) + oz) as u8)
                            .0
                            == id
                    }) {
                        continue;
                    }
                }
                let at = BlockPos {
                    x: pos.x * 16 + i32::from(dx),
                    y: base_y + i32::from(dy),
                    z: pos.z * 16 + i32::from(dz),
                };
                if state.fluid_ticks.queued_at(at)
                    || state.world.block_at(at.x, at.y, at.z) != Some(id)
                    || !vessel_active(state, at)
                {
                    continue;
                }
                let mut wake = level != 0 && descent(state, at, kind).is_some();
                let stock = hydro::free(state, at, kind).expect("bare fluid");
                let mut across = false;
                for side in SIDES {
                    let target = offset(at, side);
                    let other = super::chunk(target);
                    if other != pos && !state.world.is_block_active(other.x, other.z) {
                        self.wait(other, pos);
                    } else if !state
                        .border
                        .is_within_bounds(f64::from(target.x) + 0.5, f64::from(target.z) + 0.5)
                    {
                        let open = state
                            .world
                            .block_at(target.x, target.y, target.z)
                            .is_some_and(|block| {
                                block == states.air || fluid_at(states, block).is_some()
                            });
                        if open {
                            self.border_wait(target, pos);
                        }
                    } else if (level != 0 || other != pos || cursor.border)
                        && vessel_active(state, target)
                        && let Some(q) = hydro::free(state, target, kind)
                    {
                        across |= other != pos && q == hydro::BUCKET;
                        wake |= (q >= hydro::LAYER && stock.abs_diff(q) > 1)
                            || (q < hydro::LAYER
                                && u32::from(stock) + u32::from(q) >= 2 * u32::from(hydro::LAYER));
                    }
                }
                if !wake
                    && cursor.discover
                    && kind == Fluid::Water
                    && level == 0
                    && stock == hydro::BUCKET
                    && (dx == 0 || dx == 15 || dz == 0 || dz == 15)
                    && across
                    && super::Runoff::surface(state, at)
                {
                    // Save the cursor BEFORE this cell, including the rest of
                    // the lap even when the section ends at the volume wrap.
                    let before = index - start - 1;
                    pending[pending_len] = (at, cursor.next + before, cursor.remaining - before);
                    pending_len += 1;
                    if pending_len == budget.rediscover {
                        break;
                    }
                }
                if wake {
                    budget.seeds -= 1;
                    state.fluid_ticks.schedule_resolved(
                        at,
                        (kind, level != 0),
                        now + kind.delay(state.dimension),
                        0,
                    );
                }
            }
            budget.cells -= index - start;
            cursor.advance(index - start, volume);
            if pending_len == budget.rediscover {
                break;
            }
        }
        for &(at, next, remaining) in &pending[..pending_len] {
            if budget.seeds == 0 {
                // Ordinary wakes keep priority. Recheck this bounded suffix
                // against fresh cells and queued_at, charging every reread.
                cursor.next = next;
                cursor.remaining = remaining;
                break;
            }
            Self::rediscover(state, at, budget, now);
        }
    }
}
