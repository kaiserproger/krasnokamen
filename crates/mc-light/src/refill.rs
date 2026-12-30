//! Addition after the complete removal wave. Only light changes during this pass.

use super::{
    AdmissionLayout, AdmissionSlot, BlockLightTable, BlockStateId, VecDeque, admission_block,
    admission_channels, admission_cost, admission_face_blocked, admission_light,
    admission_neighbours, set_admission_light,
};

#[derive(Clone, Copy)]
pub(super) struct Entry {
    pub(super) cell: usize,
    origin: Origin,
}

#[derive(Clone, Copy)]
enum Origin {
    Seed,
    // The receiving state already paid for by the incoming transfer is
    // also the source state for every outgoing face. Virtual air is id 0.
    Transfer {
        state: BlockStateId,
        back: u8,
        donor: (u8, u8),
    },
}

impl Entry {
    fn seed(cell: usize) -> Self {
        Self {
            cell,
            origin: Origin::Seed,
        }
    }

    fn enqueue(self, queue: &mut VecDeque<Self>, queued: &mut [u8]) {
        let mark = &mut queued[self.cell / 8];
        let bit = 1 << (self.cell % 8);
        if *mark & bit == 0 {
            *mark |= bit;
            queue.push_back(self);
        }
    }
}

pub(super) fn enqueue_seed(queue: &mut VecDeque<Entry>, queued: &mut [u8], cell: usize) {
    Entry::seed(cell).enqueue(queue, queued);
}

pub(super) fn run(
    queue: &mut VecDeque<Entry>,
    queued: &mut [u8],
    slots: &mut [AdmissionSlot<'_>],
    layout: AdmissionLayout,
    table: &BlockLightTable,
    sky_only: bool,
) {
    if sky_only {
        sky(queue, queued, slots, layout, table);
        return;
    }
    while let Some(entry) = queue.pop_front() {
        let cell = entry.cell;
        queued[cell / 8] &= !(1 << (cell % 8));
        let current = admission_light(slots, cell, layout);
        if current.0 > 1 || current.1 > 1 {
            spread(slots, entry, layout, current, table, |child, _| {
                child.enqueue(queue, queued);
            });
        }
    }
}

fn sky(
    queue: &mut VecDeque<Entry>,
    queued: &mut [u8],
    slots: &mut [AdmissionSlot<'_>],
    layout: AdmissionLayout,
    table: &BlockLightTable,
) {
    // Every receiving cost is positive. Process levels 15..2 in order:
    // improvements can only enter strictly lower, still-pending levels.
    // Release this scratch at the fence rather than pinning a bulk peak.
    let mut buckets: [Vec<Entry>; 14] = std::array::from_fn(|_| Vec::new());
    while let Some(entry) = queue.pop_front() {
        let cell = entry.cell;
        queued[cell / 8] &= !(1 << (cell % 8));
        let level = admission_channels(slots, cell, layout, (true, false)).0;
        if level > 1 {
            buckets[usize::from(level - 2)].push(entry);
        }
    }
    for level in (2..=15_u8).rev() {
        while let Some(entry) = buckets[usize::from(level - 2)].pop() {
            if admission_channels(slots, entry.cell, layout, (true, false)).0 != level {
                continue; // Already processed at a stronger level.
            }
            spread(slots, entry, layout, (level, 0), table, |peer, next| {
                // Do not deduplicate against a pending weaker entry.
                if next > 1 {
                    buckets[usize::from(next - 2)].push(peer);
                }
            });
        }
    }
}

#[inline]
fn spread(
    slots: &mut [AdmissionSlot<'_>],
    entry: Entry,
    layout: AdmissionLayout,
    current: (u8, u8),
    table: &BlockLightTable,
    mut schedule: impl FnMut(Entry, u8),
) {
    let best = (current.0.saturating_sub(1), current.1.saturating_sub(1));
    let cell = entry.cell;
    // A donor only brightens in this phase. A pending receiver may have
    // gained either channel before its turn. Exclude the return edge only
    // when BOTH live upper bounds are covered by the original donor.
    let (mut source, covered) = match entry.origin {
        Origin::Seed => (None, None),
        Origin::Transfer { state, back, donor } => (
            Some(state),
            (best.0 <= donor.0 && best.1 <= donor.1).then_some(usize::from(back)),
        ),
    };
    for (direction, peer) in admission_neighbours(slots, cell, layout)
        .into_iter()
        .enumerate()
        .filter_map(|(direction, peer)| peer.map(|peer| (direction, peer)))
    {
        if covered == Some(direction) {
            continue;
        }
        // A channel with a zero upper bound cannot improve any neighbour.
        // Its masked old and next values stay equal, so the setter never
        // touches the actual nibble even if the other channel changes.
        let old = admission_channels(slots, peer, layout, (best.0 != 0, best.1 != 0));
        if best.0 <= old.0 && best.1 <= old.1 {
            continue;
        }
        // Missing chunks have constant sky and no block sources. A
        // useful block path cannot cross opposite faces (15 steps
        // already extinguish it). Between points on the same or
        // adjacent faces a shortest air path stays on the perimeter,
        // via the shared corner if needed. Keep that full perimeter
        // at every height, including between two missing chunks.
        if slots[layout.slot(peer)].chunk.is_none()
            && !matches!(peer % 16, 0 | 15)
            && !matches!(peer / 16 % 16, 0 | 15)
        {
            continue;
        }
        let receiver = admission_block(slots, peer, layout);
        let cost = admission_cost(receiver, table);
        let next = (
            old.0.max(current.0.saturating_sub(cost)),
            old.1.max(current.1.saturating_sub(cost)),
        );
        if next == old
            || admission_face_blocked(
                Some(*source.get_or_insert_with(|| {
                    admission_block(slots, cell, layout).unwrap_or(BlockStateId(0))
                })),
                receiver,
                direction,
                table,
            )
        {
            continue;
        }
        set_admission_light(slots, peer, layout, old, next);
        schedule(
            Entry {
                cell: peer,
                origin: Origin::Transfer {
                    state: receiver.unwrap_or(BlockStateId(0)),
                    back: (direction ^ 1) as u8,
                    donor: current,
                },
            },
            next.0,
        );
    }
}
