//! CPU requests own a single mask. Already completed neighbours are free to
//! use, but missing or in-flight ones are served by sparse lattice samples.
//! The GPU service still batches and reads complete rings.
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, Weak};

use mc_world::ChunkPos;

use super::solids::{ChunkSolids, SolidGrid};
use crate::vanilla_density::DensityRuntime;

#[cfg(test)]
#[path = "solid_cache_tests.rs"]
mod tests;

pub(crate) type Key = (i32, i32);

// A 21x21 front fits twice, including returns. Keep the CPU mask payload
// below 12 MiB even with a nonstandard router height.
const CPU_MASKS: usize = 1024;
const CPU_BYTES: usize = 12 << 20;

pub(crate) fn ring(pos: ChunkPos) -> [Key; 9] {
    std::array::from_fn(|i| (pos.x + i as i32 % 3 - 1, pos.z + i as i32 / 3 - 1))
}

#[derive(Default)]
pub(crate) struct HeldSolids {
    held: HashMap<Key, Held>,
    order: VecDeque<(Key, u64)>,
    filled: u64,
}

struct Held {
    solids: Arc<ChunkSolids>,
    #[cfg(feature = "gpu")]
    readers: u8,
    sequence: u64,
}

impl HeldSolids {
    pub(crate) fn contains(&self, key: &Key) -> bool {
        self.held.contains_key(key)
    }

    #[cfg(feature = "gpu")]
    pub(crate) fn insert(&mut self, key: Key, solids: ChunkSolids) {
        self.store(key, Arc::new(solids), 4096);
    }

    fn store(&mut self, key: Key, solids: Arc<ChunkSolids>, limit: usize) -> Option<Held> {
        let sequence = self.filled;
        self.filled += 1;
        self.held.insert(
            key,
            Held {
                solids,
                #[cfg(feature = "gpu")]
                readers: 0,
                sequence,
            },
        );
        self.order.push_back((key, sequence));
        let Self { held, order, .. } = self;
        let current = |held: &HashMap<Key, Held>, (key, sequence): &(Key, u64)| {
            held.get(key).is_some_and(|h| h.sequence == *sequence)
        };
        // One new key can evict at most one live entry: a router has a
        // fixed height and hence a fixed limit. Release its payload later.
        let mut retired = None;
        while held.len() > limit {
            let oldest = order.pop_front().unwrap();
            if current(held, &oldest) {
                retired = held.remove(&oldest.0);
            }
        }
        if order.len() > 2 * limit {
            order.retain(|entry| current(held, entry));
        }
        retired
    }

    fn snapshot(&self, keys: &[Key; 9]) -> [Option<Arc<ChunkSolids>>; 9] {
        keys.map(|key| self.held.get(&key).map(|held| Arc::clone(&held.solids)))
    }

    #[cfg(feature = "gpu")]
    pub(crate) fn read(&mut self, keys: &[Key; 9]) -> SolidGrid {
        let grid = SolidGrid::from_ring(keys[0], self.snapshot(keys));
        for key in keys {
            let held = self.held.get_mut(key).expect("every ring chunk is held");
            held.readers += 1;
            if held.readers >= keys.len() as u8 {
                self.held.remove(key);
            }
        }
        grid
    }
}

#[derive(Default)]
pub(crate) struct SolidCache {
    state: Mutex<CacheState>,
    filled: Condvar,
}

#[derive(Default)]
struct CacheState {
    owner: Weak<DensityRuntime>,
    solids: HeldSolids,
    filling: HashSet<Key>,
}

impl SolidCache {
    pub(super) fn around(
        &self,
        pos: ChunkPos,
        runtime: &Arc<DensityRuntime>,
        fill: impl FnOnce() -> ChunkSolids,
    ) -> SolidGrid {
        let keys = ring(pos);
        let key = (pos.x, pos.z);
        let mut state = self.lock();
        // Loading a new router requires exclusive access to the generator.
        let previous = (state.owner.as_ptr() != Arc::as_ptr(runtime)).then(|| {
            state.owner = Arc::downgrade(runtime);
            std::mem::take(&mut state.solids)
        });
        loop {
            if state.solids.contains(&key) {
                let snapshot = state.solids.snapshot(&keys);
                drop(state);
                return SolidGrid::from_ring(keys[0], snapshot);
            }
            if state.filling.insert(key) {
                break;
            }
            state = self
                .filled
                .wait(state)
                .unwrap_or_else(PoisonError::into_inner);
        }
        drop(state);
        let mut claim = Claim {
            cache: self,
            key: Some(key),
        };
        drop(previous);
        let mask = Arc::new(fill());
        let bytes = 256 * ChunkSolids::words_per_column(mask.height()) * size_of::<u32>();
        let limit = (CPU_BYTES / bytes).min(CPU_MASKS);
        let mut state = self.lock();
        let (snapshot, retired) = if limit == 0 {
            let mut snapshot = state.solids.snapshot(&keys);
            snapshot[4] = Some(mask);
            (snapshot, None)
        } else {
            let retired = state.solids.store(key, mask, limit);
            (state.solids.snapshot(&keys), retired)
        };
        state.filling.remove(&key);
        claim.key = None;
        drop(state);
        self.filled.notify_all();
        drop(retired);
        SolidGrid::from_ring(keys[0], snapshot)
    }

    fn lock(&self) -> MutexGuard<'_, CacheState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Release even on unwind. Only readers of the same requested centre wait.
struct Claim<'a> {
    cache: &'a SolidCache,
    key: Option<Key>,
}

impl Drop for Claim<'_> {
    fn drop(&mut self) {
        if let Some(key) = self.key {
            self.cache.lock().filling.remove(&key);
            self.cache.filled.notify_all();
        }
    }
}
