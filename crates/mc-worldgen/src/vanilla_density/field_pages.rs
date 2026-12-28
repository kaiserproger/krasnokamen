//! Shared addresses, not a work queue. One immutable router owns the directory;
//! readers pin only pages touched by their chunk or sparse halo. Slots publish
//! independently so an unrelated cold column never stalls a reader.
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

#[cfg(test)]
#[path = "field_pages_tests.rs"]
mod tests;

// Charge a full 4x4 page even when only one of its columns has been requested.
// Bound both resident payload and address metadata; active readers, as with
// solid masks, may finish using an evicted page.
const MAX_COLUMNS: usize = 16_384;
const MAX_BYTES: usize = 4 << 20;
const SIDE: i32 = 4;
const SLOTS: usize = (SIDE * SIDE) as usize;
const SHARDS: usize = 16;
type Key = (i32, i32);

type Page = [OnceLock<Column>; SLOTS];

pub(super) struct Column {
    pub(super) values: Box<[f32]>,
    pub(super) cells: usize,
}

pub(super) struct Columns {
    shards: Box<[Mutex<Directory>]>,
    limit: usize,
}

struct Directory {
    pages: HashMap<Key, Arc<Page>>,
    order: VecDeque<Key>,
}

impl Columns {
    pub(super) fn new(levels: usize) -> Self {
        let pages = MAX_COLUMNS.min(MAX_BYTES / size_of::<f32>() / levels) / SLOTS;
        let count = if pages >= SHARDS { SHARDS } else { 1 };
        let limit = pages / count;
        let shards = (0..count)
            .map(|_| {
                Mutex::new(Directory {
                    pages: HashMap::with_capacity(limit),
                    order: VecDeque::with_capacity(limit),
                })
            })
            .collect();
        Self { shards, limit }
    }

    fn page(&self, key: Key) -> Arc<Page> {
        if self.limit == 0 {
            return Arc::default();
        }
        // Permute each aligned 4x4 tile by a translation. The high product
        // bits mix tile coordinates even on power-of-two strides; independent
        // slopes avoid cancellation on diagonals. Each offset advances by at
        // most one at a seam, so any neighbouring 3x3 still has distinct locks.
        let (x, z) = key;
        let local = (x & 3) + 4 * (z & 3);
        let skew = |v: i32, slope| ((v >> 2) as u32).wrapping_mul(slope) >> 28;
        // Fractional steps sqrt(2)-1 and (sqrt(5)-1)/2 in Q28, rounded odd.
        let hash = local as u32 + skew(x, 0x06a0_9e67) + skew(z, 0x09e3_779b);
        let shard = hash as usize & (self.shards.len() - 1);
        let lock = || {
            self.shards[shard]
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
        };
        if let Some(page) = lock().pages.get(&key) {
            return Arc::clone(page);
        }
        // Allocate and reclaim pages outside the directory lock. A racing
        // insertion wins before we have evicted anything.
        let page = Arc::default();
        let mut directory = lock();
        if let Some(winner) = directory.pages.get(&key) {
            return Arc::clone(winner);
        }
        let retired = if directory.order.len() == self.limit {
            let oldest = directory.order.pop_front().unwrap();
            directory.pages.remove(&oldest)
        } else {
            None
        };
        directory.order.push_back(key);
        directory.pages.insert(key, Arc::clone(&page));
        drop(directory);
        drop(retired);
        page
    }
}

#[derive(Default)]
pub(super) struct Lease {
    page: Option<Arc<Page>>,
    // Set only when the entire numeric column was placed in *this* grid.
    // A scalar probe just outside the grid can seed individual corners too.
    copied: u16,
}

pub(in crate::vanilla_density) struct Window {
    left: i32,
    back: i32,
    stride: usize,
    leases: Vec<Lease>,
}

#[derive(Clone, Copy)]
pub(super) struct Address {
    page: usize,
    slot: usize,
}

impl Window {
    pub(super) fn new(x: i32, z: i32, right: i32, front: i32, mut leases: Vec<Lease>) -> Self {
        let left = x.div_euclid(SIDE);
        let back = z.div_euclid(SIDE);
        let stride = (right.div_euclid(SIDE) - left + 1) as usize;
        let rows = (front.div_euclid(SIDE) - back + 1) as usize;
        debug_assert!(leases.is_empty());
        leases.resize_with(stride * rows, Lease::default);
        Self {
            left,
            back,
            stride,
            leases,
        }
    }

    // Return capacity only. Never pin a page, or carry a destination's
    // copied bits, into the next chunk on this worker.
    pub(super) fn release(mut self) -> Vec<Lease> {
        self.leases.clear();
        self.leases
    }

    pub(super) fn resolve(&mut self, columns: &Columns, (x, z): Key) -> (Address, bool) {
        let key = (x.div_euclid(SIDE), z.div_euclid(SIDE));
        let page = (key.1 - self.back) as usize * self.stride + (key.0 - self.left) as usize;
        let lease = &mut self.leases[page];
        lease.page.get_or_insert_with(|| columns.page(key));
        let slot = (z.rem_euclid(SIDE) * SIDE + x.rem_euclid(SIDE)) as usize;
        let bit = 1 << slot;
        let copied = lease.copied & bit != 0;
        lease.copied |= bit;
        (Address { page, slot }, copied)
    }

    pub(super) fn slot(&self, address: Address) -> &OnceLock<Column> {
        &self.leases[address.page].page.as_ref().unwrap()[address.slot]
    }
}
