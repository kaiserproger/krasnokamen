//! Keep spatial membership and live player counts on the same body transitions.
use super::{ChunkPos, EntityId, EntityKind, EntitySlot, EntityStore};

impl EntityStore {
    pub(super) fn change_player_chunk(&mut self, chunk: ChunkPos, id: EntityId, insert: bool) {
        if insert {
            let players = self.player_chunks.entry(chunk).or_default();
            players.count += 1;
            players.id_xor ^= id.0;
        } else {
            let players = self
                .player_chunks
                .get_mut(&chunk)
                .expect("removing player from unoccupied chunk");
            players.count -= 1;
            if players.count == 0 {
                self.player_chunks.remove(&chunk);
            } else {
                players.id_xor ^= id.0;
            }
        }
    }

    /// An empty chunk needs no other proof. A sole player must still resolve
    /// at its live position, including moves within the chunk this tick.
    pub(crate) fn player_chunk_is_clear(
        &self,
        chunk: ChunkPos,
        outside: impl FnOnce([f64; 3], f64) -> bool,
    ) -> bool {
        let Some(players) = self.player_chunks.get(&chunk) else {
            return true;
        };
        if players.count != 1 || !self.has_exact_chunk_membership() {
            return false;
        }
        let Some(slot) = self.slot_of(EntityId(players.id_xor)) else {
            return false;
        };
        let body = self.body(slot);
        matches!(body.kind, EntityKind::Player { .. })
            && self.chunk_of(slot) == chunk
            && outside(self.pos(slot), body.half_width)
    }

    pub(super) fn index_brain_body(
        &mut self,
        id: EntityId,
        kind: EntityKind,
        pos: [f64; 3],
        insert: bool,
        slot: EntitySlot,
    ) {
        self.census_changes.mark(slot);
        let resident = Self::resident_kind(kind);
        self.entity_changed(id, resident, slot);
        let chunk = Self::brain_chunk(pos);
        // During transfer the old dense slot may already hold another body.
        if matches!(kind, EntityKind::Player { .. }) {
            self.change_player_chunk(chunk, id, insert);
        }
        let index = if resident {
            &mut self.villager_chunks
        } else {
            &mut self.sensor_chunks
        };
        // A kind change can leave an ID in the other index. A missed
        // removal leaves an extra entry; reinserting over one consumes it.
        if insert {
            if !index.entry(chunk).or_default().insert(id) {
                self.chunk_membership_excess -= 1;
            }
        } else {
            let mut removed = false;
            if let Some(ids) = index.get_mut(&chunk) {
                removed = ids.remove(&id);
                if ids.is_empty() {
                    index.remove(&chunk);
                }
            }
            if !removed {
                self.chunk_membership_excess += 1;
            }
        }
    }
}
