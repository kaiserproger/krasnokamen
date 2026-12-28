//! A demand image belongs to one world. It can lose missing positions through
//! admission, checkpoint materialization or quarantine. Only eviction could
//! add one again, and eviction against another image drops the whole plan.

use super::*;
use std::cmp::Reverse;
use std::collections::BinaryHeap;

#[cfg(test)]
#[path = "frontier_tests.rs"]
mod tests;

pub(in crate::world) struct TickDemand {
    sources: Vec<(ChunkPos, i32)>,
    eggs: Vec<ChunkPos>,
    outside_pins: Vec<ChunkPos>,
    want: Arc<HashMap<ChunkPos, i32>>,
    evicted: bool,
    pub(super) frontier: Option<Frontier>,
}

impl TickDemand {
    pub(super) fn owns(&self, want: &HashMap<ChunkPos, i32>) -> bool {
        // Both owners hold the same immutable allocation, not a fingerprint
        // or an address saved after dropping the previous map.
        std::ptr::eq(self.want.as_ref(), want)
    }
}

impl ChunkWorld {
    pub(crate) fn matching_demand(
        &self,
        sources: &[(ChunkPos, i32)],
        eggs: &[ChunkPos],
    ) -> Option<Arc<HashMap<ChunkPos, i32>>> {
        let demand = self.demand.as_ref()?;
        if demand.sources != sources || demand.eggs != eggs {
            return None;
        }
        // Covered pins cannot change priority. Compare every uncovered pin,
        // including duplicates, so an addition or a final ACK cannot hide
        // behind an unchanged count. A different order just rebuilds.
        self.active_positions()
            .chain(self.dirty_pins())
            .filter(|p| demand.want.get(p).is_none_or(|&rank| rank == i32::MAX))
            .eq(demand.outside_pins.iter().copied())
            .then(|| Arc::clone(&demand.want))
    }

    pub(crate) fn remember_demand(
        &mut self,
        sources: Vec<(ChunkPos, i32)>,
        eggs: Vec<ChunkPos>,
        outside_pins: Vec<ChunkPos>,
        want: HashMap<ChunkPos, i32>,
    ) -> Arc<HashMap<ChunkPos, i32>> {
        let want = Arc::new(want);
        self.demand = Some(Box::new(TickDemand {
            sources,
            eggs,
            outside_pins,
            want: Arc::clone(&want),
            evicted: false,
            frontier: None,
        }));
        want
    }

    pub(in crate::world) fn update_eviction_demand(
        &mut self,
        want: &HashMap<ChunkPos, i32>,
        check: &mut HashSet<ChunkPos>,
    ) {
        let repeated = if let Some(demand) = &mut self.demand
            && demand.owns(want)
        {
            std::mem::replace(&mut demand.evicted, true)
        } else {
            self.demand = None;
            false
        };
        if repeated && self.previous_want.capacity() >= want.len().saturating_mul(2) {
            // Even a full duplicate extension cannot grow this table.
            return;
        }
        if !repeated {
            self.previous_want.retain(|pos| {
                if want.contains_key(pos) {
                    true
                } else {
                    check.insert(*pos);
                    false
                }
            });
        }
        // Keep the set's original reserve/growth and traversal order: the
        // order of simultaneous removals affects the bounded recent cache.
        self.previous_want.extend(want.keys().copied());
    }
}

// The full order breaks ties across players. Rank only the dispatch window:
// on a crossing most of the tail will be reprioritized before it is used.
#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) struct Key(i32, i32, i32);

impl Key {
    pub(super) const EMPTY: Self = Self(0, 0, 0);

    fn new(priority: i32, pos: ChunkPos) -> Self {
        Self(priority, pos.x, pos.z)
    }

    pub(super) fn pos(self) -> ChunkPos {
        ChunkPos {
            x: self.1,
            z: self.2,
        }
    }
}

impl PartialOrd for Key {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Key {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        #[cfg(test)]
        tests::record_comparison();
        (self.0, self.1, self.2).cmp(&(other.0, other.1, other.2))
    }
}

pub(super) struct Frontier {
    pending: BinaryHeap<Reverse<Key>>,
    window: Vec<Key>,
    recent: Vec<Key>,
}

impl Frontier {
    pub(super) fn missing<'a>(
        world: &'a ChunkWorld,
        want: &'a HashMap<ChunkPos, i32>,
    ) -> impl Iterator<Item = Key> + 'a {
        want.iter()
            .filter(|(p, _)| !world.chunks.contains_key(p) && !world.failed.contains_key(p))
            .map(|(&p, &priority)| Key::new(priority, p))
    }

    pub(super) fn new(world: &ChunkWorld, want: &HashMap<ChunkPos, i32>) -> Self {
        let mut recent = Vec::new();
        let mut window = Vec::new();
        for key in Self::missing(world, want) {
            if world.recent.chunks.contains_key(&key.pos()) {
                recent.push(key);
            } else {
                window.push(key);
            }
        }
        recent.sort_unstable();
        // A single strip often fits in its entirety: it has no deferred tail.
        let pending = if window.len() <= mc_chunk_loader::READY_LOADS_MAX {
            window.sort_unstable();
            BinaryHeap::new()
        } else {
            std::mem::take(&mut window)
                .into_iter()
                .map(Reverse)
                .collect()
        };
        Self {
            pending,
            window,
            recent,
        }
    }

    pub(super) fn live<'a>(
        &'a mut self,
        world: &ChunkWorld,
        want: &HashMap<ChunkPos, i32>,
        ready: &'a mut [Key; mc_chunk_loader::READY_LOADS_MAX],
    ) -> AdmissionPass<'a> {
        let missing = |key: &Key| {
            let pos = key.pos();
            !world.chunks.contains_key(&pos) && !world.failed.contains_key(&pos)
        };
        self.window.retain(missing);
        // A checkpoint or cache pressure can consume a recent hit without
        // making it resident. Merge it back ahead of any less urgent offers.
        self.recent.retain(|key| {
            if !missing(key) {
                return false;
            }
            if world.recent.chunks.contains_key(&key.pos()) {
                return true;
            }
            self.pending.extend(self.window.drain(..).map(Reverse));
            self.pending.push(Reverse(*key));
            false
        });
        // All skipped or submitted cold keys count against MAX, except that
        // this drain's ready keys can free slots in subsequent light batches.
        let bound = mc_chunk_loader::READY_LOADS_MAX + world.ready.len();
        while self.window.len() < bound
            && let Some(Reverse(key)) = self.pending.pop()
        {
            if missing(&key) {
                self.window.push(key);
            }
        }
        // With no tail all completions are already in window order. Use the
        // original live skip over pending positions instead of sorting twice.
        // Otherwise a worker may have finished beyond the dispatch prefix.
        let ready = if world.ready.is_empty() {
            &[][..]
        } else if self.pending.is_empty() {
            &self.window[..]
        } else {
            let keys = &mut ready[..world.ready.len()];
            for (key, (pos, _, _)) in keys.iter_mut().zip(&world.ready) {
                *key = Key::new(want[pos], *pos);
            }
            keys.sort_unstable();
            &keys[..]
        };
        AdmissionPass {
            admit: &self.recent,
            ready,
            dispatch: &self.window,
        }
    }
}

// Only the ranking survives a drain. The two consumers restart independently:
// a pending head can become ready and a cancelled ticket can need re-offering.
pub(super) struct AdmissionPass<'a> {
    admit: &'a [Key],
    ready: &'a [Key],
    pub(super) dispatch: &'a [Key],
}

impl<'a> AdmissionPass<'a> {
    pub(super) fn blocking(missing: &'a [Key]) -> Self {
        Self {
            admit: missing,
            ready: &[],
            dispatch: missing,
        }
    }

    pub(super) fn head(&self) -> Option<ChunkPos> {
        // A nearer recent hit suppresses recall just like a nearer ticket.
        self.dispatch
            .first()
            .into_iter()
            .chain(self.admit.first())
            .min()
            .map(|key| key.pos())
    }

    pub(super) fn next_admission(&mut self) -> Option<ChunkPos> {
        let lane = if self
            .ready
            .first()
            .is_some_and(|r| self.admit.first().is_none_or(|a| r < a))
        {
            &mut self.ready
        } else {
            &mut self.admit
        };
        let (&key, tail) = lane.split_first()?;
        *lane = tail;
        Some(key.pos())
    }
}
