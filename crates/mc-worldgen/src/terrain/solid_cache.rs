//! CPU requests own a single mask. Already completed neighbours are free to
//! use, but missing or in-flight ones are served by sparse lattice samples.
//! The GPU service still batches and reads complete rings.
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, Weak};

use mc_world::ChunkPos;

use super::solids::{ChunkSolids, SolidGrid};
use crate::vanilla_density::DensityRuntime;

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
        self.store(key, solids, 4096);
    }

    fn store(&mut self, key: Key, solids: ChunkSolids, limit: usize) {
        let sequence = self.filled;
        self.filled += 1;
        self.held.insert(
            key,
            Held {
                solids: Arc::new(solids),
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
        while held.len() > limit {
            let oldest = order.pop_front().unwrap();
            if current(held, &oldest) {
                held.remove(&oldest.0);
            }
        }
        if order.len() > 2 * limit {
            order.retain(|entry| current(held, entry));
        }
    }

    fn ready(&self, keys: &[Key; 9]) -> SolidGrid {
        let mut grid = SolidGrid::default();
        for key in keys {
            if let Some(held) = self.held.get(key) {
                grid.insert(ChunkPos { x: key.0, z: key.1 }, Arc::clone(&held.solids));
            }
        }
        grid
    }

    #[cfg(feature = "gpu")]
    pub(crate) fn read(&mut self, keys: &[Key; 9]) -> SolidGrid {
        let grid = self.ready(keys);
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
        if state.owner.as_ptr() != Arc::as_ptr(runtime) {
            state.owner = Arc::downgrade(runtime);
            state.solids = HeldSolids::default();
        }
        loop {
            if state.solids.contains(&key) {
                return state.solids.ready(&keys);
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
        let _claim = Claim { cache: self, key };
        let mask = fill();
        let bytes = 256 * ChunkSolids::words_per_column(mask.height()) * size_of::<u32>();
        let limit = (CPU_BYTES / bytes).min(CPU_MASKS);
        let mut state = self.lock();
        if limit == 0 {
            let mut grid = state.solids.ready(&keys);
            grid.insert(pos, Arc::new(mask));
            return grid;
        }
        state.solids.store(key, mask, limit);
        state.solids.ready(&keys)
    }

    fn lock(&self) -> MutexGuard<'_, CacheState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Release even on unwind. Only readers of the same requested centre wait.
struct Claim<'a> {
    cache: &'a SolidCache,
    key: Key,
}

impl Drop for Claim<'_> {
    fn drop(&mut self) {
        self.cache.lock().filling.remove(&self.key);
        self.cache.filled.notify_all();
    }
}
