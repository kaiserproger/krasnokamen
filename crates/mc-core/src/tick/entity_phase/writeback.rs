//! Publish motion after push corrections. Each range owns its slots until
//! join; only cuts between independent runs need the ordered owner again.
use super::*;
use crate::entities::motion::{Cut, MotionMarks, MotionRangeMut};
use std::time::Duration;

#[cfg(test)]
#[path = "range_tests.rs"]
mod tests;

const MIN_ROWS: usize = 512;

type Output = Option<(MoveWrite, Vec<RawIntent>)>;
type Arms = Option<(EntityId, i8)>;

struct Deferred {
    index: usize,
    arms: Arms,
    marks: Cut,
    audio: usize,
}

#[derive(Default)]
pub(super) struct RangeEffects {
    marks: MotionMarks,
    audio: Vec<(EntitySlot, sounds::Due)>,
    deferred: Vec<Deferred>,
}

/// The tick blocks on these jobs. Leave the second core available to an
/// active chunk loader, or after a costly admission on this dimension.
pub(super) fn width(total: usize, pool: usize, loading: bool, elapsed: Duration) -> usize {
    if pool <= 2 && (loading || elapsed >= Duration::from_micros(250)) {
        1
    } else {
        pool.min(total / MIN_ROWS).clamp(1, 4)
    }
}

/// Each input is strictly sorted and disjoint. Keep the original write index
/// when taking subranges: woken rows follow *all* regular outputs in memory.
#[derive(Clone, Copy)]
struct Rows<'a> {
    regular: &'a [ReadRow],
    woken: &'a [ReadRow],
    first: usize,
    extra: usize,
}

impl<'a> Rows<'a> {
    fn ordered(self) -> impl Iterator<Item = (usize, &'a ReadRow)> {
        mob_push::slot_order(self.regular, self.woken.iter().map(|r| r.slot)).map(move |(i, _)| {
            if let Some(row) = self.regular.get(i) {
                (self.first + i, row)
            } else {
                let j = i - self.regular.len();
                (self.extra + j, &self.woken[j])
            }
        })
    }

    /// Binary co-rank of the right half's first slot. Round down to a
    /// 64-slot boundary: at least MIN_ROWS distinct keys separate cuts.
    fn split(self, rank: usize) -> (usize, Self, Self) {
        let mut low = rank.saturating_sub(self.woken.len());
        let mut high = rank.min(self.regular.len());
        while low < high {
            let mid = low.midpoint(high);
            if self.regular[mid].slot < self.woken[rank - mid - 1].slot {
                low = mid + 1;
            } else {
                high = mid;
            }
        }
        let slot = self
            .regular
            .get(low)
            .into_iter()
            .chain(self.woken.get(rank - low))
            .map(|row| row.slot.0 as usize)
            .min()
            .unwrap();
        let cut = slot & !63;
        let before = |row: &ReadRow| (row.slot.0 as usize) < cut;
        let (regular, rest) = self.regular.split_at(self.regular.partition_point(before));
        let (woken, tail) = self.woken.split_at(self.woken.partition_point(before));
        (
            cut,
            Self {
                regular,
                woken,
                ..self
            },
            Self {
                regular: rest,
                woken: tail,
                first: self.first + regular.len(),
                extra: self.extra + woken.len(),
            },
        )
    }
}

struct Batch<'a> {
    writes: &'a [Output],
    registry: &'a CoreRegistry,
    tick: u64,
    audio: bool,
    physical: bool,
}

impl Batch<'_> {
    fn run(&self, rows: Rows<'_>, mut range: MotionRangeMut<'_>, parts: &mut [RangeEffects]) {
        if parts.len() > 1 {
            let mid = parts.len() / 2;
            let rank = (rows.regular.len() + rows.woken.len()) * mid / parts.len();
            let (cut, left, right) = rows.split(rank);
            let (a, b) = range.split(cut);
            let (first, last) = parts.split_at_mut(mid);
            rayon::join(|| self.run(left, a, first), || self.run(right, b, last));
            return;
        }
        let part = &mut parts[0];
        part.audio.clear();
        part.marks.clear();
        part.deferred.clear();
        #[cfg(debug_assertions)]
        let mut visited = 0;
        for (index, row) in rows.ordered() {
            #[cfg(debug_assertions)]
            {
                visited += 1;
            }
            let Some((write, raw)) = &self.writes[index] else {
                continue;
            };
            let slot = write.slot;
            let (body, cold, flags) = range.read(slot);
            debug_assert_eq!((slot, body.id), (row.slot, row.id));
            // read_row sampled the retained target table after refresh. Neither
            // pushes nor a different slot's writeback can change this id's entry.
            let arms = crate::hostile::zombie_arms_update_row(
                body,
                cold,
                self.registry,
                write.chase_target.is_some() || row.has_retained_target,
            );
            // Detour::plan reads only this mover and players. Players and all
            // index mutations remain at their old points in the serial stream.
            let route = match write.land_step {
                None => false,
                Some(land_route::Step::Pursue(axis)) => {
                    write.pos[axis as usize] == row.pos[axis as usize]
                }
                _ => true,
            };
            // mob_fall::after_move checks climbing and riding before the
            // level-motion exit. Carrying riders is not riding a vehicle.
            let level = (row.ground || !write.ground) && write.pos[1] - row.pos[1] >= 0.0;
            let armored =
                self.physical && flags & (MOTION_PLAYER | crate::entities::MOTION_ARMORED) != 0;
            let dependent = !raw.is_empty()
                || write.chase_target.is_some()
                || arms.is_some()
                || write.spider_leap.is_some()
                || write.snapped
                || route
                || write.wall_climbing
                || !level
                || armored
                || cold.entity_life.mount.vehicle.is_some();
            if dependent || !range.try_apply(slot, &write.motion(None), &mut part.marks) {
                part.deferred.push(Deferred {
                    index,
                    arms,
                    marks: part.marks.cut(),
                    audio: part.audio.len(),
                });
                continue;
            }
            if self.audio
                && let Some(due) = sounds::advance(
                    self.registry,
                    range.sound_clock(slot),
                    self.tick,
                    write.ground.then_some((row.pos, write.pos)),
                    true,
                )
            {
                part.audio.push((slot, due));
            }
        }
        #[cfg(debug_assertions)]
        debug_assert_eq!(visited, rows.regular.len() + rows.woken.len());
    }
}

pub(super) fn apply(
    state: &mut TickState,
    regular: &[ReadRow],
    woken: &[ReadRow],
    writes: &mut [Output],
    ranges: &mut Vec<RangeEffects>,
    sim: bool,
    mut commit: impl FnMut(&mut TickState, &ReadRow, MoveWrite, Vec<RawIntent>, Arms),
) {
    let rows = Rows {
        regular,
        woken,
        first: 0,
        extra: regular.len(),
    };
    debug_assert_eq!(writes.len(), regular.len() + woken.len());
    debug_assert!(
        rows.ordered()
            .map(|(_, r)| r.slot)
            .is_sorted_by(|a, b| a < b)
    );
    if !sim || writes.len() < MIN_ROWS {
        for (index, row) in rows.ordered() {
            if let Some((write, raw)) = writes[index].take() {
                let arms = crate::hostile::zombie_arms_update(
                    &state.entities,
                    &state.registry,
                    write.slot,
                    write.chase_target.is_some() || row.has_retained_target,
                );
                commit(state, row, write, raw, arms);
            }
        }
        return;
    }
    let count = width(
        writes.len(),
        rayon::current_num_threads(),
        state.world.chunk_load_active(),
        state.world.last_ensure_elapsed(),
    );
    if ranges.len() < count {
        ranges.resize_with(count, RangeEffects::default);
    }
    let parts = &mut ranges[..count];
    let batch = Batch {
        writes,
        registry: &state.registry,
        tick: state.tick,
        audio: !state.players.is_empty(),
        physical: state.registry.item_facts.has_physical_profiles(),
    };
    batch.run(rows, state.entities.motion_range(), parts);
    for part in parts.iter_mut() {
        let end_marks = part.marks.cut();
        let mut audio = 0;
        let mut publish = |state: &mut TickState, cut: Cut, end: usize| {
            part.marks.publish(&mut state.entities, cut);
            for &(slot, due) in &part.audio[audio..end] {
                sounds::emit(state, slot, state.entities.pos(slot), due);
            }
            audio = end;
        };
        for entry in &part.deferred {
            publish(state, entry.marks, entry.audio);
            let i = entry.index;
            let row = regular.get(i).unwrap_or_else(|| &woken[i - regular.len()]);
            let (write, raw) = writes[i].take().unwrap();
            commit(state, row, write, raw, entry.arms);
        }
        publish(state, end_marks, part.audio.len());
    }
}
