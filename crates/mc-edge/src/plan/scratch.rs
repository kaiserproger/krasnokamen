//! Buffers retain their high-water capacity across publishes.
use super::*;

#[derive(Debug, Default)]
pub(super) struct PlanScratch {
    pub visible: Vec<EntityId>,
    pub spawns: Vec<(EntityId, f64)>,
    /// Visible entities the client does not hold yet, counted even when no
    /// spawn credit is left and `spawns` stays empty.
    pub pending_spawns: usize,
    pub bosses: Vec<EntityId>,
    pub removed: Vec<i32>,
    pub tracking_ranges: HashSet<i32>,
    /// New admissions are provisional until the pump queues the whole batch.
    pub admissions: Vec<(i32, i32)>,
    /// Prefix before the chunk batch: one contiguous run of forgets, for
    /// either a respawn or a window move, and at most one border update.
    pub forgets: Vec<((i32, i32), u64)>,
    pub forget_start: usize,
    pub respawn: bool,
    pub border_at: Option<usize>,
    pub plan_start: usize,
    pub touched: HashSet<(i32, i32)>,
    pub blocks: Vec<mc_world::chunk::BlockPos>,
    pub section_blocks: Vec<SectionBlockChange>,
    pub events: Vec<usize>,
    /// Held, in-window chunks named by this publish's delta.
    pub delta_chunks: Vec<(i32, i32)>,
    /// Pending entity updates of one publish, in send priority order.
    pub updates: Vec<EntityUpdate>,
}

#[derive(Debug, Default)]
pub(super) struct ViewWindow {
    key: Option<((i32, i32), i32)>,
    pub order: Vec<(i32, i32)>,
    pub want: HashSet<(i32, i32)>,
}

impl ViewWindow {
    pub(super) fn distance(&self) -> i32 {
        let (_, distance) = self
            .key
            .expect("chunk window established before entity planning");
        distance
    }

    /// Returns true when the window moved (or was never computed).
    pub fn update(&mut self, center: (i32, i32), distance: i32) -> bool {
        let distance = distance.max(0);
        if self.key == Some((center, distance)) {
            return false;
        }
        self.key = Some((center, distance));
        self.order = spiral_square(center, distance);
        self.want.clear();
        self.want.extend(self.order.iter().copied());
        true
    }
}

#[cfg(test)]
/// Query only the viewer's square through the persistent chunk index.
pub(super) fn visible_entity_ids(
    snapshot: &WorldSnapshot,
    center: (i32, i32),
    distance: i32,
    viewer: Option<&ViewerState>,
    visible: &mut Vec<EntityId>,
) {
    visible.clear();
    let distance = distance.max(0);
    for x in center.0 - distance..=center.0 + distance {
        for z in center.1 - distance..=center.1 + distance {
            if viewer.is_some_and(|viewer| !viewer.loaded_chunks.contains_key(&(x, z))) {
                continue;
            }
            visible.extend(
                snapshot
                    .entities
                    .in_chunk(mc_core::boundary::ChunkPos { x, z })
                    .map(|entity| entity.id),
            );
        }
    }
    // Self metadata is allowed before its chunk admission, without scanning
    // the unadmitted population to find the player's row.
    if let Some(viewer) = viewer
        && let Some(own) = snapshot.entities.get(viewer.entity_id)
    {
        let chunk = entity_chunk(own.position);
        if !viewer.loaded_chunks.contains_key(&chunk)
            && (chunk.0 - center.0).abs() <= distance
            && (chunk.1 - center.1).abs() <= distance
        {
            visible.push(own.id);
        }
    }
}
