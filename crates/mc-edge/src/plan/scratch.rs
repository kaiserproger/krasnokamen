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
    /// Light updates still owed, plus changed held chunks during reconciliation.
    pub delta_chunks: Vec<(i32, i32)>,
    /// In-window repair candidates, in reverse send order.
    pub repairs: Vec<(i32, i32)>,
    /// Pending entity updates of one publish, in send priority order.
    pub updates: Vec<EntityUpdate>,
}

impl PlanScratch {
    pub(super) fn push_spawn(&mut self, entity: &EntityView, [vx, vy, vz]: [f64; 3]) {
        let distance = (entity.position[0] - vx).powi(2)
            + (entity.position[1] - vy).powi(2)
            + (entity.position[2] - vz).powi(2);
        self.spawns.push((entity.id, distance));
    }

    pub(super) fn order_repairs(&mut self, viewer: &ViewerState) {
        self.repairs.clear();
        self.repairs.extend(
            viewer
                .chunk_repairs
                .iter()
                .copied()
                .filter(|pos| viewer.window.want.contains(pos)),
        );
        self.repairs
            .sort_unstable_by_key(|&pos| std::cmp::Reverse(viewer.window.priority(pos)));
    }
}

#[derive(Debug, Default)]
pub(super) struct ViewWindow {
    key: Option<((i32, i32), i32)>,
    pub order: Vec<(i32, i32)>,
    pub want: HashSet<(i32, i32)>,
    /// One bit per spiral slot not yet ruled out for admission. Cleared
    /// holes wake on a load delta. No revisions, frames or credit live here.
    unseen: Vec<u64>,
    first_word: usize,
}

fn ring(center: (i32, i32), pos: (i32, i32)) -> u32 {
    center.0.abs_diff(pos.0).max(center.1.abs_diff(pos.1))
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
        let mut covered = 0;
        if let Some((old, radius)) = self.key
            && radius == distance
        {
            // Translating a square preserves its exact ring/x/z order.
            // Rings strictly inside the nearest unresolved slot were all
            // checked. After a shift by d, only the inner r-d rings retain
            // that proof. A gap invalidates it below via restart_admissions.
            let open = self
                .next_unseen()
                .map_or(distance as u32 + 1, |pos| ring(old, pos));
            covered = open.saturating_sub(ring(old, center));
            for (x, z) in &mut self.order {
                *x = (*x - old.0) + center.0;
                *z = (*z - old.1) + center.1;
            }
        } else {
            self.order = spiral_square(center, distance);
        }
        self.key = Some((center, distance));
        self.want.clear();
        self.want.extend(self.order.iter().copied());
        let start = self
            .order
            .partition_point(|&pos| ring(center, pos) < covered);
        self.reset_from(start);
        true
    }

    pub(super) fn restart_admissions(&mut self) {
        self.reset_from(0);
    }

    fn reset_from(&mut self, start: usize) {
        self.unseen.resize(self.order.len().div_ceil(64), 0);
        self.first_word = start / 64;
        let (done, pending) = self.unseen.split_at_mut(self.first_word);
        done.fill(0);
        pending.fill(u64::MAX);
        if let Some(word) = pending.first_mut() {
            *word <<= start % 64;
        }
    }

    pub(super) fn next_unseen(&mut self) -> Option<(i32, i32)> {
        while let Some(&word) = self.unseen.get(self.first_word) {
            if word != 0 {
                // Padding bits in the final word never name an order entry.
                let slot = self.first_word * 64 + word.trailing_zeros() as usize;
                return self.order.get(slot).copied();
            }
            self.first_word += 1;
        }
        None
    }

    pub(super) fn advance_unseen(&mut self) {
        let word = &mut self.unseen[self.first_word];
        *word &= *word - 1;
    }

    /// `spiral_square` stably sorts the x/z scan by Chebyshev ring.
    pub(super) fn priority(&self, pos: (i32, i32)) -> (u32, (i32, i32)) {
        let (center, _) = self.key.expect("established chunk window");
        (ring(center, pos), pos)
    }

    /// Reopen even a slot behind the scan head, ahead of farther debt.
    pub(super) fn reopen(&mut self, pos: (i32, i32)) {
        let slot = self
            .order
            .binary_search_by_key(&self.priority(pos), |&p| self.priority(p))
            .expect("in-window admission");
        let word = slot / 64;
        self.unseen[word] |= 1 << (slot % 64);
        self.first_word = self.first_word.min(word);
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
