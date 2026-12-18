//! A closed face at a cold boundary must wake when both columns are active.
//! Seed from actual stock, never from the fact that a saved tick once existed.
use super::{
    BlockPos, ChunkPos, SIDES, TickState, descent, fluid_at, hydro, offset, vessel_active,
};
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

struct Budget {
    sections: usize,
    cells: usize,
    seeds: usize,
}

impl Budget {
    fn spent(&self) -> bool {
        self.sections == 0 || self.cells == 0 || self.seeds == 0
    }
}

#[derive(Default, Debug)]
struct Cursor {
    turn: u64,
    next: usize,
    remaining: usize,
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

#[derive(Default, Debug)]
pub(super) struct Admissions {
    scans: FxHashMap<ChunkPos, Cursor>,
    // A repeated request preserves both the cell and the place in line.
    ready: BTreeMap<u64, ChunkPos>,
    evicted: BTreeMap<u64, ChunkPos>,
    turn: u64,
    // One dependency per (owner, cold) pair. Index both ways so eviction
    // cancels only this owner's waits without leaving stale queue entries.
    waiting: BTreeMap<[i32; 4], u64>,
    asleep: BTreeMap<u64, [i32; 4]>,
    revision: u64,
    wake_through: u64,
}

impl Admissions {
    pub(super) fn request(&mut self, pos: ChunkPos) {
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
        self.evicted.remove(&cursor.turn);
        self.ready.insert(cursor.turn, pos);
    }

    pub(super) fn evict(&mut self, chunks: &[ChunkPos]) {
        for &pos in chunks {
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
            while let Some((&pair, &turn)) = self.waiting.range(first..=last).next() {
                self.waiting.remove(&pair);
                self.asleep.remove(&turn);
            }
        }
    }

    pub(super) fn wait(&mut self, cold: ChunkPos, owner: ChunkPos) {
        let pair = [owner.x, owner.z, cold.x, cold.z];
        if let Entry::Vacant(entry) = self.waiting.entry(pair) {
            self.turn += 1;
            entry.insert(self.turn);
            self.asleep.insert(self.turn, pair);
        }
    }

    fn wake(&mut self, state: &TickState) {
        let world = &state.world;
        if self.revision != world.active_revision() {
            self.revision = world.active_revision();
            self.wake_through = self.turn;
        }
        for _ in 0..WAKE_BUDGET {
            let Some(entry) = self.asleep.first_entry() else {
                break;
            };
            if *entry.key() > self.wake_through {
                break;
            }
            let pair @ [x, z, cx, cz] = entry.remove();
            self.waiting.remove(&pair);
            let owner = ChunkPos { x, z };
            if !world.has_chunk(x, z) {
                // A rejected resident can disappear outside normal eviction.
                self.evict(&[owner]);
            } else if world.is_block_active(cx, cz) {
                self.request(owner);
            } else {
                self.wait(ChunkPos { x: cx, z: cz }, owner);
            }
        }
    }

    pub(super) fn scan(&mut self, state: &mut TickState) {
        self.wake(state);
        if self.ready.is_empty() {
            return;
        }
        let now = crate::fluids::now(state);
        let mut budget = Budget {
            sections: SECTION_BUDGET,
            cells: CELL_BUDGET,
            seeds: SEED_BUDGET,
        };
        while !budget.spent()
            && let Some((_, pos)) = self.ready.pop_first()
        {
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
                self.wait(pos, pos);
            }
            self.scans.insert(pos, cursor);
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
                    continue;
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
                for side in SIDES {
                    let target = offset(at, side);
                    let other = super::chunk(target);
                    if other != pos && !state.world.is_block_active(other.x, other.z) {
                        self.wait(other, pos);
                    } else if (level != 0 || other != pos)
                        && vessel_active(state, target)
                        && let Some(q) = hydro::free(state, target, kind)
                        && ((q >= hydro::LAYER && stock.abs_diff(q) > 1)
                            || (q < hydro::LAYER
                                && u32::from(stock) + u32::from(q) >= 2 * u32::from(hydro::LAYER)))
                    {
                        wake = true;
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
        }
    }
}
