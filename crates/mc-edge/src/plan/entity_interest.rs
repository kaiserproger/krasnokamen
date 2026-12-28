//! Retained interest and delivery debt; ordinary publishes visit changed rows only.
use super::*;
use std::{
    cmp::Reverse,
    collections::{BTreeSet, BinaryHeap},
};

type Order = (i32, i32, i32);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Visible {
    chunk: (i32, i32),
    spawning: bool,
}

impl Visible {
    fn order(self, id: EntityId) -> Order {
        (self.chunk.0, self.chunk.1, id.0)
    }
}

#[cfg(test)]
pub(crate) mod walk_probes {
    use std::cell::Cell;

    /// Per-thread count of repeated per-viewer lookups in the interest walk.
    #[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
    pub(crate) struct Probes {
        pub(crate) held_chunks: usize,
        pub(crate) delta_chunks: usize,
        pub(crate) seed_rows: usize,
        pub(crate) collect_chunks: usize,
        pub(crate) collect_rows: usize,
    }

    const ZERO: Probes = Probes {
        held_chunks: 0,
        delta_chunks: 0,
        seed_rows: 0,
        collect_chunks: 0,
        collect_rows: 0,
    };

    thread_local! {
        static PROBES: Cell<Probes> = const { Cell::new(ZERO) };
    }

    pub(crate) fn reset() {
        PROBES.with(|probes| probes.set(ZERO));
    }

    pub(crate) fn take() -> Probes {
        PROBES.with(|probes| probes.replace(ZERO))
    }

    fn bump(f: impl FnOnce(&mut Probes)) {
        PROBES.with(|cell| {
            let mut probes = cell.get();
            f(&mut probes);
            cell.set(probes);
        });
    }

    pub(crate) fn held_chunk() {
        bump(|probes| probes.held_chunks += 1);
    }

    pub(crate) fn delta_chunk() {
        bump(|probes| probes.delta_chunks += 1);
    }

    pub(crate) fn seed_row() {
        bump(|probes| probes.seed_rows += 1);
    }

    pub(crate) fn collect_chunk() {
        bump(|probes| probes.collect_chunks += 1);
    }

    pub(crate) fn collect_row() {
        bump(|probes| probes.collect_rows += 1);
    }
}

#[derive(Debug, Default)]
pub(super) struct EntityInterest {
    previous: Option<mc_core::boundary::EntityViews>,
    /// Prior immutable inputs to player eligibility, not a second mode authority.
    roster: Option<Arc<[mc_core::dimensions::RosterPlayer]>>,
    /// Reliable profile changes can arrive without a snapshot revision.
    profile_changes: Vec<EntityId>,
    cameras: Option<Arc<rustc_hash::FxHashMap<EntityId, EntityId>>>,
    position: Option<([u64; 2], i32)>,
    held: HashSet<(i32, i32)>,
    /// Distinct tracking ranges of the tracked kinds (a handful): a linear probe replaces the hash of
    /// every `changed` call (1.9 % of the fanout threads' self time, window c); order never matters.
    ranges: Vec<i32>,
    visible: HashMap<EntityId, Visible>,
    // Preserve the old chunk/id INPUT to nearest selection after partial
    // delivery. Its unstable partition need not send ties in that order.
    spawns: BTreeSet<Order>,
    removals: HashSet<EntityId>,
    bosses: HashSet<EntityId>,
    dirty: HashSet<EntityId>,
    ready: HashSet<EntityId>,
    /// Armed movement deadline of a row, and whether movement was already pending when it was armed
    /// (`true`: the deadline is delivery debt and stays `ready` if credit rejects it; `false`: a
    /// speculative visit, which must behave like the per-tick visit it replaces).
    scheduled: HashMap<EntityId, (u64, bool)>,
    due: BinaryHeap<Reverse<(u64, i32)>>,
    order: Vec<Order>,
    seeded: bool,
    seed: Vec<EntityId>,
}

impl EntityInterest {
    /// Forget the delivered base and the seeded view, for a client that built
    /// a new level (dimension travel): its entity interest is reconciled from
    /// scratch, never bridged from a base the new level never delivered.
    pub(super) fn forget(&mut self) {
        *self = Self::default();
    }

    pub(super) fn previous(&self) -> Option<&mc_core::boundary::EntityViews> {
        self.previous.as_ref()
    }

    pub(super) fn profile_changed(&mut self, id: EntityId) {
        if self.previous.is_some() {
            self.profile_changes.push(id);
        }
    }

    pub(super) fn prepare(
        &mut self,
        snapshot: &WorldSnapshot,
        viewer: &mut ViewerState,
        distance: i32,
        index: &TickPlanIndex,
        scratch: &mut PlanScratch,
        credit: usize,
    ) {
        let spectators = &index.spectators;
        let position = (
            [viewer.position[0].to_bits(), viewer.position[2].to_bits()],
            distance.max(0),
        );
        let revision = self
            .previous
            .as_ref()
            .map(mc_core::boundary::EntityViews::revision);
        let same = revision == Some(snapshot.entities.revision());
        let contiguous =
            same || revision.is_some_and(|revision| index.entity_base == Some(revision));
        let roster_changed = self
            .roster
            .as_ref()
            .is_none_or(|old| !Arc::ptr_eq(old, &snapshot.player_roster));
        let cameras_changed = self
            .cameras
            .as_ref()
            .is_none_or(|old| !Arc::ptr_eq(old, &snapshot.cameras));
        let held_same = self.held.len() == viewer.loaded_chunks.len()
            && self.held.iter().all(|pos| {
                #[cfg(test)]
                walk_probes::held_chunk();
                viewer.loaded_chunks.contains_key(pos)
            });
        let window_same = self.position.is_some_and(|(old, radius)| {
            radius == position.1
                && entity_chunk([f64::from_bits(old[0]), 0.0, f64::from_bits(old[1])])
                    == entity_chunk(viewer.position)
        });
        if !contiguous || !window_same || !held_same {
            // Name why a continuous publication was not available: history a
            // `Lagged` dropped, or history the pump's chain no longer held.
            if !contiguous
                && window_same
                && held_same
                && let Some(revision) = revision
            {
                if index
                    .chain_info()
                    .lost_through
                    .is_some_and(|lost| revision <= lost)
                {
                    viewer.rescans_gap += 1;
                } else {
                    viewer.rescans_no_history += 1;
                }
            }
            entity_candidates::collect(snapshot, viewer, distance, scratch, credit, spectators);
            self.profile_changes.clear();
            viewer.rescans += 1;
            viewer.entities_scanned += scratch.visible.len() as u64;
            self.ranges.clear();
            self.ranges.extend(scratch.tracking_ranges.iter().copied());
            self.visible.clear();
            self.spawns.clear();
            self.removals.clear();
            self.bosses.clear();
            self.dirty.clear();
            self.ready.clear();
            self.due.clear();
            self.scheduled.clear();
            // A gap/window repair already visits all rows below. Retain the
            // canonical ids cheaply, and build the incremental lookup only
            // if the next publication actually has a usable base. Rebuilt
            // snapshots must not pay for an index they cannot reuse.
            self.seeded = false;
            self.seed.clone_from(&scratch.visible);
            self.bosses.extend(scratch.bosses.iter().copied());
            for (&id, tracked) in &viewer.tracked_entities {
                if id != viewer.entity_id && tracked.seen != viewer.plan_stamp {
                    self.removals.insert(id);
                }
            }
            self.held.clear();
            self.held.extend(viewer.loaded_chunks.keys().copied());
        } else {
            if !self.seeded {
                self.seed_interest(viewer);
            }
            scratch.visible.clear();
            scratch.visible.append(&mut self.profile_changes);
            if roster_changed || cameras_changed {
                // Modes and camera ownership can change without an entity-row
                // revision. Revisit players only, including hidden/unpaired rows.
                for player in snapshot.player_roster.iter() {
                    self.changed(snapshot, viewer, distance, player.entity, spectators);
                }
                if roster_changed && let Some(old) = self.roster.as_ref().map(Arc::clone) {
                    for player in old.iter() {
                        if !snapshot
                            .player_roster
                            .iter()
                            .any(|now| now.entity == player.entity)
                        {
                            self.changed(snapshot, viewer, distance, player.entity, spectators);
                        }
                    }
                }
            }
            if !same {
                index.entity_changes_for(&viewer.loaded_chunks, |delta| {
                    self.delta(snapshot, viewer, distance, delta, spectators);
                });
                // The player's own image need not belong to a held chunk. This checks only the
                // last step of the chain (`changed()`), not the union the bridge covers; that is
                // wire-safe because the viewer's own SetEntityData is sent on every plan through
                // the appearance-stale path (`entities.rs`), and the own id is skipped in the
                // delta loop above. It is therefore not "exactly a rescan of the base".
                if !viewer
                    .loaded_chunks
                    .contains_key(&entity_chunk(viewer.position))
                    && snapshot
                        .entities
                        .changed()
                        .binary_search(&viewer.entity_id)
                        .is_ok()
                {
                    self.changed(snapshot, viewer, distance, viewer.entity_id, spectators);
                }
            }
            if self.position != Some(position) {
                let (old, _) = self.position.expect("retained interest window");
                self.enter_leave(snapshot, viewer, distance, old, scratch, spectators);
            }
            scratch.visible.sort_unstable_by_key(|id| id.0);
            scratch.visible.dedup();
            for &id in &scratch.visible {
                self.changed(snapshot, viewer, distance, id, spectators);
            }
            self.order.clear();
            while let Some(&Reverse((tick, id))) = self.due.peek() {
                if tick > snapshot.tick {
                    break;
                }
                self.due.pop();
                let id = EntityId(id);
                let Some(&(at, pending)) = self.scheduled.get(&id) else {
                    continue;
                };
                if at != tick {
                    continue;
                }
                self.scheduled.remove(&id);
                if self.visible.contains_key(&id) && viewer.tracked_entities.contains_key(&id) {
                    if pending {
                        self.ready.insert(id);
                    }
                    self.dirty.insert(id);
                }
            }
            self.order.extend(
                self.dirty
                    .iter()
                    .filter_map(|&id| self.visible.get(&id).map(|row| row.order(id))),
            );
            self.order.sort_unstable();
            scratch.visible.clear();
            scratch
                .visible
                .extend(self.order.iter().map(|key| EntityId(key.2)));
            scratch.spawns.clear();
            scratch.pending_spawns = self.spawns.len();
            if credit > 0 {
                // Retain only order, never a viewer's old squared distances
                // or a previous publication's wire images.
                for &(_, _, id) in &self.spawns {
                    let entity = snapshot.entities.get(EntityId(id)).expect("pending spawn");
                    scratch.push_spawn(entity, viewer.position);
                }
            }
            scratch.bosses.clear();
            scratch.bosses.extend(self.bosses.iter().copied());
            scratch
                .bosses
                .sort_unstable_by_key(|&id| self.visible[&id].order(id));
        }
        scratch.removed.clear();
        scratch.removed.extend(self.removals.iter().map(|id| id.0));
        scratch.removed.sort_unstable();
        self.position = Some(position);
        self.previous = Some(snapshot.entities.clone());
        if roster_changed {
            self.roster = Some(Arc::clone(&snapshot.player_roster));
        }
        if cameras_changed {
            self.cameras = Some(Arc::clone(&snapshot.cameras));
        }
    }

    fn seed_interest(&mut self, viewer: &ViewerState) {
        let previous = self.previous.as_ref().expect("interest baseline");
        // The full walk already visited chunks and their rows in order.
        // Bulk-build from that stream instead of a tree descent per insert.
        self.spawns = self
            .seed
            .drain(..)
            .filter_map(|id| {
                #[cfg(test)]
                walk_probes::seed_row();
                let entity = previous.get(id).expect("retained visible entity");
                let tracked = viewer
                    .tracked_entities
                    .get(&id)
                    .filter(|tracked| tracked.same_incarnation(entity));
                let row = Visible {
                    chunk: entity_chunk(entity.position),
                    spawning: tracked.is_none() && id != viewer.entity_id,
                };
                self.visible.insert(id, row);
                if let Some(tracked) = tracked
                    && (tracked.resend
                        || !Arc::ptr_eq(&tracked.appearance, &entity.appearance)
                        || entity_movement(entity, tracked.baseline).is_some()
                        || tracked.head_yaw != pack_degrees(entity.head_yaw))
                {
                    self.dirty.insert(id);
                }
                row.spawning.then_some(row.order(id))
            })
            .collect();
        self.seeded = true;
    }

    fn delta(
        &mut self,
        snapshot: &WorldSnapshot,
        viewer: &ViewerState,
        distance: i32,
        delta: tick_index::EntityDelta,
        spectators: &std::collections::HashSet<EntityId>,
    ) {
        let id = delta.id;
        if id == viewer.entity_id {
            self.changed(snapshot, viewer, distance, id, spectators);
            return;
        }
        let paired = self.visible.get(&id).is_some_and(|row| !row.spawning);
        let range = f64::from(effective_range(delta.range, distance, viewer.recorder)) * 16.0;
        let interior = delta.membership_same
            && paired
            && delta.chunk.is_some_and(|(x, z)| {
                let min = [f64::from(x) * 16.0, f64::from(z) * 16.0];
                min[0] >= viewer.position[0] - range
                    && min[0] + 16.0 <= viewer.position[0] + range
                    && min[1] >= viewer.position[2] - range
                    && min[1] + 16.0 <= viewer.position[2] + range
            });
        if !interior {
            self.changed(snapshot, viewer, distance, id, spectators);
        } else if delta.appearance_changed {
            self.dirty.insert(id);
        } else if delta.motion_changed {
            // Keep changed movement in canonical credit order even before
            // its due tick. Only completed rows may arm a deadline: arming
            // rows behind a blocked cursor would invent delivery debt.
            // A row that already holds a deadline is visited at that tick
            // whatever it does meanwhile, and a visit before it only
            // re-arms the same deadline: skipping it is output-identical
            // and spares every moving row a hash insert and a visit per
            // tick (bottleneck: `delta`/`completed`/`entity_movement` and the
            // dirty set were 20 % of the fanout threads' self time, window c).
            // The skipped visit would have found movement pending, so the deadline
            // becomes delivery debt (`ready` when it fires) exactly then; a delta
            // on the deadline tick itself must not, as its per-tick visit never did.
            match self.scheduled.get_mut(&id) {
                None => {
                    self.dirty.insert(id);
                }
                Some((at, pending)) => {
                    if snapshot.tick < *at {
                        *pending = true;
                    }
                }
            }
        }
    }

    fn enter_leave(
        &self,
        snapshot: &WorldSnapshot,
        viewer: &ViewerState,
        distance: i32,
        old: [u64; 2],
        scratch: &mut PlanScratch,
        spectators: &std::collections::HashSet<EntityId>,
    ) {
        let old = [f64::from_bits(old[0]), f64::from_bits(old[1])];
        let new = [viewer.position[0], viewer.position[2]];
        scratch.touched.clear();
        for &range in &self.ranges {
            let r = f64::from(range) * 16.0;
            if old[0] != new[0] {
                for edge in [-r, r] {
                    strip_chunks(
                        [old[0].min(new[0]) + edge, old[1].min(new[1]) - r],
                        [old[0].max(new[0]) + edge, old[1].max(new[1]) + r],
                        &mut scratch.touched,
                    );
                }
            }
            if old[1] != new[1] {
                for edge in [-r, r] {
                    strip_chunks(
                        [old[0].min(new[0]) - r, old[1].min(new[1]) + edge],
                        [old[0].max(new[0]) + r, old[1].max(new[1]) + edge],
                        &mut scratch.touched,
                    );
                }
            }
        }
        for &(x, z) in &scratch.touched {
            if !viewer.loaded_chunks.contains_key(&(x, z)) {
                continue;
            }
            for entity in snapshot
                .entities
                .in_chunk(mc_core::boundary::ChunkPos { x, z })
            {
                if (entity_trackable(entity, viewer, distance)
                    && broadcast_to(snapshot, entity, viewer.entity_id, spectators))
                    != self.visible.contains_key(&entity.id)
                {
                    scratch.visible.push(entity.id);
                }
            }
        }
    }

    fn changed(
        &mut self,
        snapshot: &WorldSnapshot,
        viewer: &ViewerState,
        distance: i32,
        id: EntityId,
        spectators: &std::collections::HashSet<EntityId>,
    ) {
        let entity = snapshot.entities.get(id).filter(|entity| {
            let chunk = entity_chunk(entity.position);
            if viewer.loaded_chunks.contains_key(&chunk)
                && let Some(range) = tracking_range(entity.type_id, distance, viewer.recorder)
                && !self.ranges.contains(&range)
            {
                self.ranges.push(range);
            }
            let center = entity_chunk(viewer.position);
            (chunk.0 - center.0).abs() <= distance.max(0)
                && (chunk.1 - center.1).abs() <= distance.max(0)
                && (id == viewer.entity_id || viewer.loaded_chunks.contains_key(&chunk))
                && entity_trackable(entity, viewer, distance)
                && broadcast_to(snapshot, entity, viewer.entity_id, spectators)
        });
        if let Some(entity) = entity {
            if entity_type_flags::is_boss(entity.type_id) {
                self.bosses.insert(id);
            } else {
                self.bosses.remove(&id);
            }
            let tracked = viewer.tracked_entities.get(&id);
            let same = tracked.is_some_and(|sent| sent.same_incarnation(entity));
            let row = Visible {
                chunk: entity_chunk(entity.position),
                spawning: !same && id != viewer.entity_id,
            };
            let old = self.visible.insert(id, row);
            self.update_spawn_order(id, old, Some(row));
            if same {
                self.removals.remove(&id);
                self.dirty.insert(id);
            } else if row.spawning {
                if tracked.is_some() {
                    self.removals.insert(id);
                }
                self.dirty.remove(&id);
            }
        } else {
            let old = self.visible.remove(&id);
            self.update_spawn_order(id, old, None);
            self.bosses.remove(&id);
            self.clean(id);
            if id != viewer.entity_id && viewer.tracked_entities.contains_key(&id) {
                self.removals.insert(id);
            }
        }
    }

    /// Only membership and chunk crossings change the ordered projection.
    /// The id lookup stays constant-time even on a dense motion delta.
    fn update_spawn_order(&mut self, id: EntityId, old: Option<Visible>, new: Option<Visible>) {
        if old == new {
            return;
        }
        if let Some(old) = old.filter(|row| row.spawning) {
            self.spawns.remove(&old.order(id));
        }
        if let Some(new) = new.filter(|row| row.spawning) {
            self.spawns.insert(new.order(id));
        }
    }

    fn set_spawning(&mut self, id: EntityId, spawning: bool) {
        if let Some(row) = self.visible.get_mut(&id) {
            let old = *row;
            row.spawning = spawning;
            let new = *row;
            self.update_spawn_order(id, Some(old), Some(new));
        }
    }

    fn clean(&mut self, id: EntityId) {
        self.dirty.remove(&id);
        self.ready.remove(&id);
        self.scheduled.remove(&id);
    }

    pub(super) fn removed(&mut self, id: EntityId) {
        self.removals.remove(&id);
        self.clean(id);
    }

    /// A delivered entity's frames were lost and its recorded identity no
    /// longer matches: the client may hold a stale copy, or none. Remove it,
    /// and spawn it again while it is in view, as for a type change, though
    /// the unchanged snapshot schedules neither.
    pub(super) fn respawn_tracked(&mut self, id: EntityId) {
        self.removals.insert(id);
        self.set_spawning(id, true);
        self.clean(id);
    }

    /// Visit `id` in the next plan though its snapshot row did not change.
    pub(super) fn revisit(&mut self, id: EntityId) {
        if self.visible.contains_key(&id) {
            self.dirty.insert(id);
        }
    }

    pub(super) fn spawned(&mut self, id: EntityId) {
        self.set_spawning(id, false);
        self.clean(id);
    }

    pub(super) fn spawning(&self, id: EntityId) -> bool {
        self.visible.get(&id).is_some_and(|row| row.spawning)
    }

    pub(super) fn ready(&self, id: EntityId) -> bool {
        self.ready.contains(&id)
    }

    /// `entity` was visited: it leaves the visit set, and its next movement deadline is armed.
    ///
    /// A row visited off its due tick (`!due`) is armed for its next due tick whether or not movement
    /// is pending yet: the visit at that tick sends what has accumulated against the client baseline,
    /// exactly what the per-tick visits of a moving row would have found, and `delta` skips an armed
    /// row. A row visited on its due tick that sent movement (`moved`) is armed for the following
    /// one, since it is evidently still moving. A row that did neither is not armed: it is visited
    /// again when it next changes. Only a deadline armed with movement already pending is delivery
    /// debt (`ready` when it fires); the others are visits that a changing row would have made
    /// anyway, so credit rejection at that tick leaves them exactly as the per-tick visit did.
    /// Rows blocked by credit never complete, so they arm nothing. Fence: `entity_interest_tests`,
    /// `armed_rows_*` there.
    pub(super) fn completed(
        &mut self,
        entity: &EntityView,
        tracked: &TrackedEntity,
        tick: u64,
        due: bool,
        moved: bool,
    ) {
        if !self.seeded {
            return;
        }
        self.dirty.remove(&entity.id);
        self.ready.remove(&entity.id);
        // Keep every part of a moving wagon on the same publication cadence.
        if !due || (moved && !entities::wagon_motion(entity)) {
            let pending = !due
                && (entity_movement(entity, tracked.baseline).is_some()
                    || tracked.head_yaw != pack_degrees(entity.head_yaw));
            let interval =
                mc_data::entity_types::entity_type_contract_26_1_2_by_protocol_id(entity.type_id)
                    .map_or(1, |contract| u64::from(contract.update_interval).max(1));
            let phase =
                (tick % interval + entity.id.0.rem_euclid(interval as i32) as u64) % interval;
            let next = tick.saturating_add(interval - phase);
            let before = self.scheduled.insert(entity.id, (next, pending));
            if before.map(|(at, _)| at) != Some(next) {
                self.due.push(Reverse((next, entity.id.0)));
            }
        } else {
            self.scheduled.remove(&entity.id);
        }
    }
}

/// Vanilla ServerPlayer.broadcastToPlayer: bound subjects are absent even for
/// spectator recipients; ordinary recipients never track spectator subjects.
/// Self metadata and non-player tracking retain their existing contracts.
pub(super) fn broadcast_to(
    snapshot: &WorldSnapshot,
    entity: &EntityView,
    recipient: EntityId,
    spectators: &std::collections::HashSet<EntityId>,
) -> bool {
    if entity.id == recipient || entity.type_id != player_entity_type_id() {
        return true;
    }
    if spectators.contains(&recipient) {
        snapshot
            .cameras
            .get(&entity.id)
            .is_none_or(|target| *target == entity.id)
    } else {
        !spectators.contains(&entity.id)
    }
}

/// Tracking radius in chunks of an entity type for one viewer, `None` for a
/// type without a tracking contract.
pub(super) fn tracking_range(type_id: u32, distance: i32, recorder: bool) -> Option<i32> {
    mc_data::entity_types::entity_type_contract_26_1_2_by_protocol_id(type_id)
        .map(|contract| effective_range(i32::from(contract.tracking_range), distance, recorder))
}

/// The vanilla type range capped by the view distance; a recorder tracks
/// every type vanilla sends (range above zero) to its whole view distance
/// ([`crate::recorder`]).
pub(super) fn effective_range(type_range: i32, distance: i32, recorder: bool) -> i32 {
    if recorder && type_range > 0 {
        distance.max(0)
    } else {
        type_range.min(distance.max(0))
    }
}

fn strip_chunks(min: [f64; 2], max: [f64; 2], chunks: &mut HashSet<(i32, i32)>) {
    let min = entity_chunk([min[0], 0.0, min[1]]);
    let max = entity_chunk([max[0], 0.0, max[1]]);
    for x in min.0..=max.0 {
        for z in min.1..=max.1 {
            chunks.insert((x, z));
        }
    }
}
