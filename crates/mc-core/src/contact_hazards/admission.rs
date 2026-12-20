//! Body contact needs simulation, but a cauldron only needs readable feet.
//! Unlike motion admission, include inactive residents and all players/items;
//! pending writes in an unloaded column admit only the feet cells they edit.
//! An empty mask selects the original dense walk.
use super::Memo;
use crate::entities::EntitySlot;
use crate::tick::TickState;

#[derive(Default)]
pub(super) struct Admission {
    live: Vec<u64>,
    previous: Vec<u64>,
}

impl Admission {
    pub(super) fn select(&mut self, state: &TickState, stamps: &mut [Option<Memo>]) -> &[u64] {
        std::mem::swap(&mut self.live, &mut self.previous);
        self.live.clear();
        self.fill(state);
        // A departing mob loses its old proof once. Do not touch its row on
        // subsequent ticks. A swap into a still-admitted slot is ID-fenced.
        for (word, &current) in self.live.iter().enumerate() {
            let old = self.previous.get(word).copied().unwrap_or(u64::MAX);
            let mut departed = old & !current;
            while departed != 0 {
                let index = word * 64 + departed.trailing_zeros() as usize;
                if index >= stamps.len() {
                    break;
                }
                stamps[index] = None;
                departed &= departed - 1;
            }
        }
        &self.live
    }

    fn fill(&mut self, state: &TickState) {
        let (entities, world) = (&state.entities, &state.world);
        let pending = world.pending_block_chunks();
        let buckets = || {
            entities
                .villager_chunks()
                .iter()
                .chain(entities.brain_sensor_chunks())
        };
        let occupied = entities.villager_chunks().len() + entities.brain_sensor_chunks().len();
        let readable = |pos: &mc_world::ChunkPos| world.has_chunk(pos.x, pos.z);
        let rows = entities.len();
        let by_world = occupied > (world.resident_count() + pending.len()) * 2;
        let include = if by_world {
            true
        } else {
            let missing: usize = buckets()
                .filter(|(pos, _)| !readable(pos))
                .map(|(_, ids)| ids.len())
                .sum();
            if missing == 0 {
                return;
            }
            missing > rows / 2
        };
        self.live
            .resize(rows.div_ceil(64), if include { 0 } else { u64::MAX });
        let mut mark = |slot: EntitySlot, admit: bool| {
            let index = slot.0 as usize;
            let word = &mut self.live[index / 64];
            let bit = 1 << (index % 64);
            if admit {
                *word |= bit;
            } else {
                *word &= !bit;
            }
        };
        // Walk the smaller side of a split population. Old kind transitions
        // can leave extra memberships; only the current column decides.
        if by_world {
            for pos in world.chunks().map(|chunk| chunk.pos) {
                entities.for_each_slot_in_chunk(pos, |slot| {
                    if entities.chunk_of(slot) == pos {
                        mark(slot, true);
                    }
                });
            }
        } else {
            for (pos, ids) in buckets().filter(|(pos, _)| readable(pos) == include) {
                for &id in ids {
                    if let Some(slot) = entities.slot_of_any(id)
                        && entities.chunk_of(slot) == *pos
                    {
                        mark(slot, include);
                    }
                }
            }
        }
        // A pending write in an unloaded column can only expose the edited
        // feet cell: inactive bodies take no body scan. Admit just the bodies
        // whose cauldron interior covers an edited cell, not the whole herd.
        for &pos in pending {
            if world.has_chunk(pos.x, pos.z) {
                continue;
            }
            entities.for_each_slot_in_chunk(pos, |slot| {
                if entities.chunk_of(slot) != pos {
                    return;
                }
                let at = entities.pos(slot);
                let admit = super::cauldron_cell(entities.body(slot), at)
                    .is_some_and(|(x, y, z)| world.block_at(x, y, z).is_some());
                mark(slot, admit);
            });
        }
        for slot in entities.player_slots().chain(entities.item_slots()) {
            mark(slot, true);
        }
        if !rows.is_multiple_of(64) {
            self.live[rows / 64] &= (1 << (rows % 64)) - 1;
        }
    }
}
