//! Preliminary terrain heights depend only on the immutable router and the
//! horizontal quart. Adjacent aquifers overlap well beyond their chunk edges.
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

use super::Id;

pub(super) struct Surface {
    field: Id,
    slots: OnceLock<Box<[AtomicU64]>>,
}

impl Surface {
    pub(super) fn new(field: Id) -> Self {
        Self {
            field,
            slots: OnceLock::new(),
        }
    }

    pub(super) fn height(&self, x: i32, z: i32, sample: impl FnOnce(Id, i32, i32) -> f32) -> i32 {
        // Six low bits of each quart select one of 64×64 slots. The other
        // 24 bits of each axis (including the sign) and Y fit in one word.
        // There is no separate payload to synchronize. A racing replacement
        // can cost a recomputation, never a height from another column.
        let index = ((x >> 2) & 63) | (((z >> 2) & 63) << 6);
        let tag = (u64::from(x as u32 >> 8) << 24) | u64::from(z as u32 >> 8);
        let slots = self.slots.get_or_init(|| {
            (0..64 * 64)
                .map(|_| AtomicU64::new(u64::from(i16::MIN as u16)))
                .collect()
        });
        let slot = &slots[index as usize];
        let word = slot.load(Relaxed);
        let height = word as i16;
        if height != i16::MIN && word >> 16 == tag {
            return i32::from(height);
        }

        let value = sample(self.field, x & !3, z & !3).floor() as i32;
        // A custom router can exceed the stored range. Never narrow its result.
        if let Ok(y) = i16::try_from(value)
            && y != i16::MIN
        {
            slot.store((tag << 16) | u64::from(y as u16), Relaxed);
        }
        value
    }
}
