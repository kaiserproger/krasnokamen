//! Pack column runs directly into the final (y,z,x) words. In dense sections
//! write the bottom plane and the changes with Y, not every cell in each run.

use super::{PackedBitArray, SECTION_DIM, SECTION_VOLUME, entries_per_word};

const LAYER: usize = SECTION_DIM * SECTION_DIM;

pub(super) fn pack(
    runs: Vec<(u16, u16)>,
    bits: u8,
    non_air: usize,
    edits: usize,
) -> PackedBitArray {
    let background = match runs.last() {
        Some(&(end, slot)) if usize::from(end) == SECTION_VOLUME => slot,
        _ => 0,
    };
    let epw = entries_per_word(bits);
    let used = u64::MAX >> (64 - epw * usize::from(bits));
    let stride = used / ((1_u64 << bits) - 1);
    let words = SECTION_VOLUME.div_ceil(epw);
    // A final edit changes occupancy by at most one. Before edits, at least
    // `different - edits` cells differed from the scalar background.
    let different = if background == 0 {
        non_air
    } else {
        SECTION_VOLUME - non_air
    };
    // At most one transition and one bottom span per run. Each costs a
    // read and write, plus at most one extra fragment per full bottom word.
    // Full bottom words need no expansion. Each expanded word costs two reads and
    // one write. Use changes only when this beats two accesses per scatter.
    let dense = different > edits + 2 * runs.len() + 3 * words / 2;
    let fill = if dense {
        0
    } else {
        stride * u64::from(background)
    };
    let mut packed = PackedBitArray::from_words(bits, SECTION_VOLUME, vec![fill; words]);
    if dense {
        write_changes(&mut packed, &runs, stride);
        expand(&mut packed.data, epw, usize::from(bits), used);
    } else {
        let mut start = 0;
        for (end, slot) in runs {
            if slot != background {
                for cell in start..usize::from(end) {
                    packed.set(packed_cell(cell), u32::from(slot));
                }
            }
            start = usize::from(end);
        }
    }
    let tail = SECTION_VOLUME % epw;
    if tail != 0 {
        *packed.data.last_mut().unwrap() &= (1_u64 << (tail * usize::from(bits))) - 1;
    }
    packed
}

fn packed_cell(cell: usize) -> usize {
    (cell % SECTION_DIM) * LAYER + cell / SECTION_DIM
}

fn write_changes(packed: &mut PackedBitArray, runs: &[(u16, u16)], stride: u64) {
    let mut start = 0_usize;
    let mut prev = 0;
    // An omitted suffix is air, including when the final run ends mid-column.
    for (end, slot) in runs.iter().copied().chain([(SECTION_VOLUME as u16, 0)]) {
        if !start.is_multiple_of(SECTION_DIM) {
            packed.set(packed_cell(start), u32::from(prev ^ slot));
        }
        let first = start.div_ceil(SECTION_DIM);
        let last = usize::from(end).div_ceil(SECTION_DIM);
        if slot != 0 && first < last {
            // Columns whose y=0 cell belongs to this run form one span.
            let (lo, l) = packed.word_slot(first);
            let (hi, h) = packed.word_slot(last - 1);
            let value = stride * u64::from(slot);
            let left = value & (u64::MAX << l);
            let right = value & (u64::MAX >> (64 - h - u32::from(packed.bits_per_entry)));
            if lo == hi {
                packed.data[lo] |= left & right;
            } else {
                packed.data[lo] |= left;
                packed.data[lo + 1..hi].fill(value);
                packed.data[hi] |= right;
            }
        }
        prev = slot;
        start = usize::from(end);
    }
}

fn expand(words: &mut [u64], epw: usize, bits: usize, used: u64) {
    // Slot i holds state[i] XOR state[i - LAYER]; the preceding layer is
    // already expanded. Shift by entries, not physical bits across padding.
    let gap = LAYER / epw;
    let shift = (LAYER % epw) * bits;
    if shift == 0 {
        for i in gap..words.len() {
            words[i] ^= words[i - gap];
        }
    } else {
        let carry = epw * bits - shift;
        let mut high = 0;
        for i in gap..words.len() {
            let prior = words[i - gap];
            words[i] ^= high | ((prior << shift) & used);
            high = prior >> carry;
        }
    }
}
