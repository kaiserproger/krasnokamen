//! Between classification and refill, a channel can change only if its old
//! level is positive. A zero therefore stays zero throughout this FIFO, even
//! when an exposed boundary or an emitter raises another, nonzero level.

use mc_world::SECTION_VOLUME;

use super::{
    AdmissionLayout, AdmissionSlot, BlockLightTable, VecDeque, admission_channels,
    admission_material, admission_neighbours, refill, set_admission_light,
};

pub(super) struct Entry {
    cell: usize,
    previous: (u8, u8),
    dark: bool,
    back: Option<u8>,
}

impl Entry {
    pub(super) fn decrease(cell: usize, old: (u8, u8), next: (u8, u8)) -> Option<Self> {
        let previous = (
            if next.0 < old.0 { old.0 } else { 0 },
            if next.1 < old.1 { old.1 } else { 0 },
        );
        (previous != (0, 0)).then_some(Self {
            cell,
            previous,
            dark: next == (0, 0),
            back: None,
        })
    }
}

// Include the centre and every section touched by a six-neighbour read.
// A surviving block source needs scheduling even on a sky-only decrease.
fn block_reachable(slots: &[AdmissionSlot<'_>], cell: usize, layout: AdmissionLayout) -> bool {
    let slot = &slots[layout.slot(cell)];
    let section = layout.local(cell) / SECTION_VOLUME;
    let lit = |slot: &AdmissionSlot<'_>, index| {
        slot.light
            .block
            .section(index)
            .is_some_and(|layer| !layer.is_zero())
    };
    lit(slot, section)
        || (section > 0 && lit(slot, section - 1))
        || (section + 1 < layout.height / 16 && lit(slot, section + 1))
        || slot
            .adjacent
            .iter()
            .flatten()
            .any(|&index| lit(&slots[index], section))
}

pub(super) fn run(
    wave: &mut VecDeque<Entry>,
    queue: &mut VecDeque<refill::Entry>,
    queued: &mut [u8],
    slots: &mut [AdmissionSlot<'_>],
    layout: AdmissionLayout,
    table: &BlockLightTable,
    sky: u8,
) {
    if wave.is_empty() {
        return;
    }
    // One byte per padded section. Only inspect neighbourhoods the wave
    // actually reaches; never reuse a negative across the addition fence.
    let mut reach = vec![None; layout.base(slots.len()) / SECTION_VOLUME];
    while let Some(entry) = wave.pop_front() {
        let blocks = *reach[entry.cell / SECTION_VOLUME]
            .get_or_insert_with(|| block_reachable(slots, entry.cell, layout));
        if !blocks && sky == 0 {
            continue;
        }
        let (sky_previous, block_previous) = entry.previous;
        for (direction, peer) in admission_neighbours(slots, entry.cell, layout)
            .into_iter()
            .enumerate()
        {
            let Some(peer) = peer else { continue };
            if entry.back == Some(direction as u8) {
                continue;
            }
            let old = admission_channels(slots, peer, layout, (true, blocks));
            let sky_candidate = old.0 > 0 && old.0 < sky_previous;
            let block_candidate = old.1 > 0 && old.1 < block_previous;
            let mut next = old;
            if sky_candidate || block_candidate {
                let (cost, emission) = admission_material(slots, peer, layout, table);
                if sky_candidate && old.0 == sky_previous.saturating_sub(cost) {
                    // Only missing horizontal neighbours beyond the halo
                    // supply exterior sky. Virtual air inside is intrinsic.
                    next.0 = if admission_neighbours(slots, peer, layout)[..4].contains(&None) {
                        sky.saturating_sub(cost)
                    } else {
                        0
                    };
                }
                if block_candidate && old.1 == block_previous.saturating_sub(cost) {
                    next.1 = emission;
                }
                set_admission_light(slots, peer, layout, old, next);
                if let Some(mut child) = Entry::decrease(peer, old, next) {
                    if entry.dark {
                        child.back = Some((direction ^ 1) as u8);
                    }
                    wave.push_back(child);
                }
            }
            if next.0 > 1 || next.1 > 1 {
                refill::enqueue_seed(queue, queued, peer);
            }
        }
    }
}
