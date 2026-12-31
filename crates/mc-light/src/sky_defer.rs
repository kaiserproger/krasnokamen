//! Removal invalidates whole gradients, often restored by the next wave.
//! Keep logical zeros out of the packed COW layers until refill has settled.

use std::borrow::Cow;

use mc_world::SECTION_VOLUME;
use mc_world::light::ChunkLight;

const WORDS: usize = SECTION_VOLUME / 64;

// Allocate a directory on the first clear in a column and one bit per cell
// only in affected sections. The packed level under a set bit is nonzero.
#[derive(Default)]
pub(super) struct Clears(Box<[Option<Box<[u64; WORDS]>>]>);

impl Clears {
    #[inline]
    pub(super) fn contains(&self, local: usize) -> bool {
        self.0
            .get(local / SECTION_VOLUME)
            .and_then(Option::as_deref)
            .is_some_and(|page| page[local / 64 % WORDS] & (1 << (local % 64)) != 0)
    }

    pub(super) fn insert(&mut self, local: usize, height: usize) {
        if self.0.is_empty() {
            self.0 = std::iter::repeat_with(|| None).take(height / 16).collect();
        }
        let page = self.0[local / SECTION_VOLUME].get_or_insert_with(|| Box::new([0; WORDS]));
        page[local / 64 % WORDS] |= 1 << (local % 64);
    }

    #[inline]
    pub(super) fn take(&mut self, local: usize) -> bool {
        let Some(Some(page)) = self.0.get_mut(local / SECTION_VOLUME) else {
            return false;
        };
        let word = &mut page[local / 64 % WORDS];
        let bit = 1 << (local % 64);
        if *word & bit == 0 {
            return false;
        }
        *word &= !bit;
        true
    }

    pub(super) fn commit(self, light: &mut Cow<'_, ChunkLight>) {
        for (section, page) in self.0.into_iter().enumerate() {
            let Some(page) = page else { continue };
            for (index, mut word) in page.iter().copied().enumerate() {
                while word != 0 {
                    let local =
                        section * SECTION_VOLUME + index * 64 + word.trailing_zeros() as usize;
                    light
                        .to_mut()
                        .sky
                        .set(local % 16, local / 256, local / 16 % 16, 0);
                    word &= word - 1;
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "sky_defer_tests.rs"]
mod tests;
