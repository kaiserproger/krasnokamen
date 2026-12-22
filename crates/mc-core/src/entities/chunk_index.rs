//! Keep spatial membership and live player counts on the same body transitions.
use super::{ChunkPos, EntityId, EntityKind, EntitySlot, EntityStore};

impl EntityStore {
    pub(super) fn change_player_chunk(&mut self, chunk: ChunkPos, insert: bool) {
        if insert {
            *self.player_chunk_counts.entry(chunk).or_default() += 1;
        } else {
            let count = self
                .player_chunk_counts
                .get_mut(&chunk)
                .expect("removing player from unoccupied chunk");
            debug_assert!(*count > 0);
            *count -= 1;
            if *count == 0 {
                self.player_chunk_counts.remove(&chunk);
            }
        }
    }

    pub(crate) fn has_player_in_chunk(&self, chunk: ChunkPos) -> bool {
        self.player_chunk_counts.contains_key(&chunk)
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
            self.change_player_chunk(chunk, insert);
        }
        let index = if resident {
            &mut self.villager_chunks
        } else {
            &mut self.sensor_chunks
        };
        if insert {
            index.entry(chunk).or_default().insert(id);
        } else if let Some(ids) = index.get_mut(&chunk) {
            ids.remove(&id);
            if ids.is_empty() {
                index.remove(&chunk);
            }
        }
    }
}
