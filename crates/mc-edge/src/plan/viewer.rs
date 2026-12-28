//! Per-viewer cached world view and delivered entity baselines.
//!
//! What one connection already holds, so planning emits only deltas.
use super::*;

/// End of a whole entity group, exclusive, in this viewer's planned packets.
/// A partial pairing needs repair; an earlier complete one must keep its identity.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum EntityGroupKind {
    /// A spawn, removal or appearance update whose refusal needs a rebuilt
    /// client entity / full state pairing.
    Respawn,
    /// A motion-only update or a resend over an existing client entity; its
    /// refusal repeats the resend instead of replacing the entity.
    Resend,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct EntityGroup {
    id: EntityId,
    end: u32,
    kind: EntityGroupKind,
}

impl EntityGroup {
    pub(super) fn new(id: EntityId, packets: &[PlannedPacket]) -> Self {
        Self::with_kind(id, packets, EntityGroupKind::Respawn)
    }
    pub(super) fn resend(id: EntityId, packets: &[PlannedPacket]) -> Self {
        Self::with_kind(id, packets, EntityGroupKind::Resend)
    }
    fn with_kind(id: EntityId, packets: &[PlannedPacket], kind: EntityGroupKind) -> Self {
        // Even the recorder has only 65,536 world slots per publication.
        Self {
            id,
            end: u32::try_from(packets.len()).expect("bounded viewer plan"),
            kind,
        }
    }
}

/// One delivered entity baseline; retaining the appearance Arc makes pointer
/// comparison a sound change detector until the next successful delivery.
#[derive(Debug)]
#[cfg_attr(test, derive(Default))]
pub(crate) struct TrackedEntity {
    pub(crate) type_id: u32,
    pub(super) uuid: uuid::Uuid,
    pub(super) baseline: MoveBaseline,
    pub(super) head_yaw: u8,
    pub(super) appearance: Arc<EntityAppearance>,
    pub(super) seen: u64,
    /// Frames of this entity were lost and it cannot be removed (it carries
    /// the viewer): the next plan sends its whole state again, over the
    /// client's copy.
    pub(super) resend: bool,
    /// The viewer's entity round of the last delivery (spawn or update):
    /// how long a pending update has waited, for priority under credit.
    pub(super) updated: u64,
}

impl TrackedEntity {
    pub(super) fn new(entity: &EntityView, seen: u64, round: u64) -> Self {
        Self {
            type_id: entity.type_id,
            uuid: entity.uuid,
            baseline: (entity.position, entity.yaw, entity.pitch, entity.head_yaw),
            head_yaw: pack_degrees(entity.head_yaw),
            appearance: Arc::clone(&entity.appearance),
            seen,
            resend: false,
            updated: round,
        }
    }

    pub(super) fn same_incarnation(&self, entity: &EntityView) -> bool {
        self.uuid == entity.uuid
            && self.type_id == entity.type_id
            && self.appearance.respawn_count == entity.appearance.respawn_count
            && self.appearance.wagon == entity.appearance.wagon
    }

    /// Stand-in for an entity the client may still hold though the viewer
    /// forgot it: its identity matches no entity, so the plan removes it.
    pub(super) fn undelivered() -> Self {
        Self {
            type_id: UNDELIVERED_TYPE,
            uuid: uuid::Uuid::nil(),
            baseline: ([0.0; 3], 0.0, 0.0, 0.0),
            head_yaw: 0,
            appearance: Arc::default(),
            seen: 0,
            resend: false,
            updated: 0,
        }
    }
}

/// Point the passengers of tracked `vehicle` at it, replacing the entries of
/// its `old` passengers. Every change to a tracked appearance goes through
/// here, so the map holds exactly the passengers of the vehicles a viewer
/// tracks ([`ViewerState::vehicles`]).
pub(super) fn relink_passengers(
    vehicles: &mut HashMap<EntityId, EntityId>,
    vehicle: EntityId,
    old: &[EntityId],
    new: &[EntityId],
) {
    for passenger in old {
        if vehicles.get(passenger) == Some(&vehicle) {
            vehicles.remove(passenger);
        }
    }
    for &passenger in new {
        vehicles.insert(passenger, vehicle);
    }
}

/// Only rotate after actual contention. A late resident is not a socket
/// stall, and the turn never carries bytes, frames or a stale chunk image.
#[derive(Debug, Default)]
pub(super) enum CreditTurn {
    #[default]
    Normal,
    Chunk((i32, i32)),
    Entities,
}

/// Per-viewer cached world view. Tracks what this connection already has so
/// planning emits only deltas. Teleport ids are allocated by the core.
#[derive(Debug)]
pub struct ViewerState {
    pub connection: ConnectionId,
    pub entity_id: EntityId,
    /// Camera last planned on the ordered world FIFO; None means delivery debt.
    pub(super) camera: Option<EntityId>,
    pub position: [f64; 3],
    pub dimension: mc_core::dimensions::Dimension,
    /// Negotiated connection radius; None uses the caller's server limit.
    pub(crate) view_distance: Option<i32>,
    pub(crate) chunk_batches: Arc<parking_lot::Mutex<chunk_batch::ChunkBatchState>>,
    /// Registry indices resolved by the edge from its exact vanilla data.
    pub dimension_type_ids: [i32; 3],
    pub advancements: Arc<crate::advancements::AdvancementPackets>,
    pub recipe_catalog: Option<Arc<crate::recipes::RecipeCatalog>>,
    /// Chunks the client holds, with the content revision it holds.
    pub loaded_chunks: HashMap<(i32, i32), u64>,
    /// Full repair debt for chunks still held by the client. Kept separately
    /// from initial admission so live edits cannot starve an unseen window.
    pub(super) chunk_repairs: HashSet<(i32, i32)>,
    /// First chunk in plan coordinates; on the wire this is the start marker.
    pub(super) batch_start: Option<usize>,
    /// Optimistic repairs in this batch, distinct from its new admissions.
    pub(super) batch_repairs: Vec<(i32, i32)>,
    pub(super) credit_turn: CreditTurn,
    pub(crate) support_order: support_order::SupportOrder,
    pub(super) container_lids: container_lids::LidBaseline,
    /// Cache-miss plans pause before entity interest. Resume with the batch's
    /// start offset, pre-batch credit and bytes reserved for non-chunk work.
    pub(crate) cold_batch: Option<(usize, WorldCredit, usize)>,
    /// Chunks with public block-entity changes since the last snapshot plan;
    /// they explain content revisions just like block deltas.
    pub(super) block_entity_updates: HashSet<(i32, i32)>,
    /// Last delivered baked section layers; shared nibble allocations are COW.
    pub(super) light_baseline: crate::light::LightBaseline,
    pub(super) weather_baseline: crate::light::WeatherBaseline,
    pub(super) boss_baseline: crate::boss_bars::BossBaseline,
    pub(super) border_baseline: Option<mc_core::command_border::Border>,
    /// Includes the self appearance baseline, but self is never spawned/removed.
    pub(crate) tracked_entities: HashMap<EntityId, TrackedEntity>,
    /// Passenger -> vehicle for the passengers of the vehicles in
    /// `tracked_entities`, as last sent; a passenger keeps its entry while it
    /// is out of view, so its pairing can mount it when it comes back.
    pub(super) vehicles: HashMap<EntityId, EntityId>,
    /// Exact entity -> UUID map from this connection's reliable PlayerInfo,
    /// not the set of players present in the world.
    pub(crate) player_profiles: HashMap<EntityId, uuid::Uuid>,
    /// Admitted login profile properties by UUID (the pump's view of
    /// [`crate::profile_store::ProfileProperties`]); `None` in tests keeps the
    /// pre-forwarding shape, an empty property list per entry.
    pub(crate) profile_properties: Option<Arc<crate::profile_store::ProfileProperties>>,
    /// Per entity-plan stamp, not snapshot tick: repeated snapshots are normal.
    pub(super) plan_stamp: u64,
    /// Last evaluated snapshot tick, for reconciling a due phase skipped by the pump.
    pub(super) entity_tick: Option<u64>,
    pub(super) entity_interest: entity_interest::EntityInterest,
    /// Positions whose block update is still owed (no credit when the
    /// change happened): batched by section later with the newest state.
    pub(super) pending_blocks: HashSet<mc_world::chunk::BlockPos>,
    /// Public block entity projections owed after the corresponding block state.
    pub(super) pending_block_entities: HashSet<mc_world::chunk::BlockPos>,
    pub center_sent: Option<(i32, i32)>,
    pub(super) radius_sent: Option<i32>,
    /// The pump skipped outputs since the last plan: their block changes
    /// never reached this viewer, so every chunk whose revision moved on is
    /// sent again ([`Self::skip_publication`]).
    pub skipped: bool,
    /// Resident chunks of this viewer's dimension at the last publish before
    /// the first skip since the last plan; `None` when unknown. Under
    /// anti-xray a held chunk whose side neighbour loaded, unloaded or changed
    /// revision since is sent again: that change of the ore mask across the
    /// chunk border lived only in the skipped publications.
    pub(super) skip_base: Option<Arc<Vec<SnapshotChunk>>>,
    /// Free outbound world-queue frame slots, refreshed by the pump before
    /// each publish: the plan emits at most this many best-effort frames.
    /// Full-candidate rescans this viewer has paid (`entity_interest::prepare`), and the
    /// visible entities those scans walked. A rescan is O(the viewer's whole chunk square);
    /// the plan debug line reports the per-publish deltas so a fanout step can be read.
    pub rescans: u64,
    /// Summed `visible` length over those rescans.
    pub entities_scanned: u64,
    /// The rescans a missing publication chain forced, split by reason: history
    /// a broadcast `Lagged` dropped (`rescans_gap`) and history the pump's
    /// chain no longer reached back to (`rescans_no_history`). A viewer that
    /// joins has no history to miss and is counted in neither.
    pub rescans_gap: u64,
    pub rescans_no_history: u64,
    pub world_credit: usize,
    /// Free outbound world-queue bytes, refreshed with `world_credit`
    /// ([`WorldCredit`] explains the soft byte bound).
    pub world_bytes: usize,
    /// A recorder connection ([`crate::recorder`]): every entity type is
    /// tracked to the full view distance and each publish is marked.
    pub recorder: bool,
    /// Entity removals, spawns and updates the last plan left without world
    /// credit ([`crate::recorder::RecorderTick`]); reset before every publish.
    pub deferred_updates: usize,
    /// Entity plans so far: the clock of [`TrackedEntity::updated`].
    pub(super) entity_round: u64,
    /// Entities whose frames the last plan queued; the pump reports a frame
    /// of that plan that the world queue refused ([`Self::world_frame_unsent`]).
    pub(super) world_entities: Vec<EntityGroup>,
    /// Entities whose removal the last plan queued.
    pub(super) world_removed: Vec<EntityGroup>,
    /// Authoritative wagon -> connection-local negative display id. A planned
    /// removal keeps its id until the pump accepts it (see `begin_entity_plan`).
    pub(super) wagon_displays: HashMap<EntityId, i32>,
    /// A same-dimension respawn is pending its forget pass: the vanilla
    /// client keeps its level across it (`ClientPacketListener.handleRespawn`
    /// builds a new `ClientLevel` only on a dimension change), so, like the
    /// vanilla server, everything held is removed/forgotten on the world
    pub(super) forget_all: bool,
    /// Connection-local settlement label image (virtual negative ids).
    pub(crate) labels: crate::settlement_labels::LabelBaseline,
    /// Presentation-only stair seats keyed by their tracked villager.
    pub(super) seats: HashMap<EntityId, (i32, mc_core::boundary::BlockPos)>,
    /// Snapshot dimension the label image was built from; a mismatch means
    /// the client's fresh level holds none of these virtual entities.
    pub(crate) label_dimension: Option<mc_core::dimensions::Dimension>,
    /// Battle-faction teams this client holds ([`crate::faction_teams`]);
    /// respawns keep them.
    pub(crate) teams: crate::faction_teams::TeamBaseline,
    /// Last sent `(tick, day_time, rate)`; None forces an authoritative sync.
    pub(super) clock_baseline: Option<(u64, i64, f32)>,
    pub(super) scratch: PlanScratch,
    pub(super) window: ViewWindow,
    /// What the chunk state was last proven against; `None` forces a full walk.
    pub(super) chunk_sync: Option<ChunkSync>,
    #[cfg(test)]
    pub(crate) chunk_stats: chunk_delta::ChunkPlanStats,
}

impl ViewerState {
    #[must_use]
    pub fn new(connection: ConnectionId, entity_id: EntityId, position: [f64; 3]) -> Self {
        Self {
            connection,
            entity_id,
            camera: Some(entity_id),
            position,
            dimension: mc_core::dimensions::Dimension::Overworld,
            view_distance: None,
            chunk_batches: Arc::default(),
            dimension_type_ids: [0; 3],
            advancements: Arc::default(),
            recipe_catalog: None,
            loaded_chunks: HashMap::default(),
            chunk_repairs: HashSet::default(),
            batch_start: None,
            batch_repairs: Vec::new(),
            credit_turn: CreditTurn::Normal,
            support_order: support_order::SupportOrder::default(),
            container_lids: Default::default(),
            cold_batch: None,
            block_entity_updates: HashSet::default(),
            light_baseline: crate::light::LightBaseline::default(),
            weather_baseline: crate::light::WeatherBaseline::default(),
            boss_baseline: crate::boss_bars::BossBaseline::default(),
            border_baseline: None,
            tracked_entities: HashMap::default(),
            vehicles: HashMap::default(),
            player_profiles: HashMap::default(),
            profile_properties: None,
            plan_stamp: 0,
            entity_tick: None,
            entity_interest: entity_interest::EntityInterest::default(),
            pending_blocks: HashSet::default(),
            pending_block_entities: HashSet::default(),
            center_sent: None,
            radius_sent: None,
            skipped: false,
            skip_base: None,
            rescans: 0,
            entities_scanned: 0,
            rescans_gap: 0,
            rescans_no_history: 0,
            world_credit: usize::MAX,
            world_bytes: usize::MAX,
            recorder: false,
            deferred_updates: 0,
            entity_round: 0,
            world_entities: Vec::new(),
            world_removed: Vec::new(),
            wagon_displays: HashMap::default(),
            forget_all: false,
            labels: crate::settlement_labels::LabelBaseline::default(),
            seats: HashMap::default(),
            label_dimension: None,
            teams: crate::faction_teams::TeamBaseline::default(),
            clock_baseline: None,
            scratch: PlanScratch::default(),
            window: ViewWindow::default(),
            chunk_sync: None,
            #[cfg(test)]
            chunk_stats: chunk_delta::ChunkPlanStats::default(),
        }
    }

    /// The client never received this chunk's packet: plan it again, and let
    /// the next plan walk the whole window.
    pub(crate) fn chunk_unsent(&mut self, pos: (i32, i32)) {
        self.withdraw_admission(pos);
        self.chunk_sync = None;
    }

    fn withdraw_admission(&mut self, pos: (i32, i32)) {
        self.loaded_chunks.remove(&pos);
        self.light_baseline.forget(pos);
    }

    /// Encoding or actual byte credit excluded this packet. A held repair
    /// remains owed; an initial admission must not unlock entity tracking.
    pub(crate) fn defer_chunk(&mut self, pos: (i32, i32)) {
        if let Some(i) = self.scratch.admissions.iter().position(|&new| new == pos) {
            self.scratch.admissions.swap_remove(i);
            self.withdraw_admission(pos);
            // The encoder rejected only this provisional slot. The rest of
            // the plan still describes the same authoritative publication.
            if let Some(sync) = &mut self.chunk_sync {
                sync.held = self.loaded_chunks.len();
                self.window.reopen(pos);
                #[cfg(test)]
                {
                    self.chunk_stats.probes += 1;
                }
            }
        } else {
            self.chunk_repairs.insert(pos);
        }
    }

    /// Before the chunk batch, plan offsets and addressed offsets differ
    /// only by earlier viewers and an optional recorder marker.
    pub(crate) fn address_world_prefix(&mut self, first: usize) {
        self.scratch.plan_start = first;
    }

    /// A later refusal must not roll back an already accepted chunk group.
    pub(crate) fn chunk_batch_queued(&mut self) {
        // Fanout inserted batch start and finish around the planned chunks.
        // A later refusal is indexed after both; a refused batch pays neither.
        self.scratch.plan_start += 2;
        self.scratch.admissions.clear();
        self.batch_repairs.clear();
    }

    /// Leave room for the atomic start/chunk/finish when a slow writer
    /// returns just one slot at a time. A recorder also needs its marker.
    pub(crate) fn sample_world_credit(&mut self, world: &crate::server::WorldSender) {
        self.world_credit = world.capacity();
        self.world_bytes = world.free_bytes();
        let needed = 3 + usize::from(self.recorder);
        if matches!(self.credit_turn, CreditTurn::Chunk(_))
            && self.world_credit < needed
            && world.max_capacity() >= needed
        {
            self.world_credit = 0;
        }
    }

    /// On-demand diagnosis only: the root dashboard count is neither this
    /// dimension's resident window nor evidence of client delivery.
    pub(crate) fn trace_terrain(&self, output: &TickOutput) {
        let Some(world) = output.in_dimension(self.dimension) else {
            tracing::debug!(target: "mc_edge::server::terrain", connection = self.connection.0,
                tick = output.tick, dimension = ?self.dimension, "missing terrain projection");
            return;
        };
        let mut resident = 0;
        let mut admitted = 0;
        for &pos in &self.window.order {
            if find_chunk(&world.snapshot.chunks, pos).is_some() {
                resident += 1;
                admitted += usize::from(self.loaded_chunks.contains_key(&pos));
            }
        }
        let (debt, limit, quota, queued) = {
            let batches = self.chunk_batches.lock();
            let (debt, limit, quota) = batches.pacing();
            (debt, limit, quota, batches.awaiting_writer())
        };
        tracing::debug!(target: "mc_edge::server::terrain", connection = self.connection.0,
            tick = output.tick, dimension = ?self.dimension, wanted = self.window.order.len(),
            resident, admitted, repairs = self.chunk_repairs.len(), debt, limit, quota, queued,
            offered_frames = self.world_credit, offered_bytes = self.world_bytes,
            next = ?self.credit_turn,
            "terrain window after routing");
    }

    /// The pump skipped an output: the next plan repairs against the
    /// resident chunks of the last publish of this viewer's dimension.
    pub(crate) fn skip_publication(&mut self, chunk_cache: &ChunkPacketCache) {
        if !self.skipped {
            self.skip_base = chunk_cache.deltas.previous(self.dimension).cloned();
        }
        self.skipped = true;
    }

    /// Reconcile the complete held geometry after a planned world frame was not queued.
    pub(crate) fn geometry_unsent(&mut self) {
        self.chunk_repairs
            .extend(self.loaded_chunks.keys().copied());
        self.chunk_sync = None;
    }

    /// Only accepted removals remain. Their display ids can retire unless
    /// the same plan re-paired them after a respawn forget.
    pub(super) fn begin_entity_plan(&mut self) {
        if !self.wagon_displays.is_empty() {
            for EntityGroup { id, .. } in &self.world_removed {
                if self
                    .tracked_entities
                    .get(id)
                    .is_none_or(|tracked| !tracked.appearance.wagon)
                {
                    self.wagon_displays.remove(id);
                }
            }
        }
        self.world_entities.clear();
        self.world_removed.clear();
    }

    /// One removal frame for both parts, but only authoritative ids may
    /// enter the interest/repair sets. Keep the scratch vector reusable.
    pub(super) fn push_removals(
        &mut self,
        ids: &mut Vec<i32>,
        out: &mut Vec<PlannedPacket>,
        credit: &mut WorldCredit,
    ) -> bool {
        if ids.is_empty() {
            return true;
        }
        if credit.spent() {
            return false;
        }
        let real = ids.len();
        if !self.wagon_displays.is_empty() {
            for i in 0..real {
                if let Some(&display) = self.wagon_displays.get(&EntityId(ids[i])) {
                    ids.push(display);
                }
            }
        }
        let packet = RemoveEntities {
            entity_ids: std::mem::take(ids),
        };
        let sent = try_push(out, credit, |out| {
            push_best_effort(out, self.connection, &packet);
        });
        *ids = packet.entity_ids;
        ids.truncate(real);
        if sent {
            self.world_removed
                .extend(ids.iter().map(|&id| EntityGroup::new(EntityId(id), out)));
        }
        sent
    }

    /// A planned world frame was not queued: the world queue filled after
    /// the plan read its credit, because another producer (an LOD tile) took
    /// a slot. Repair held geometry and only the unfinished entity groups.
    pub(crate) fn world_frame_unsent(&mut self, at: usize) {
        self.container_lids.world_unsent();
        self.camera = None;
        while let Some(pos) = self.scratch.admissions.pop() {
            self.chunk_unsent(pos);
        }
        // The first refused frame stops the entire world suffix. A marker
        // refusal precedes the plan; a refused batch follows this prefix.
        let refused = at.saturating_sub(self.scratch.plan_start);
        if self
            .scratch
            .border_at
            .is_some_and(|border| border >= refused)
        {
            self.border_baseline = None;
        }
        let accepted = refused.saturating_sub(self.scratch.forget_start);
        if accepted < self.scratch.forgets.len() {
            // Never restore a successfully forgotten chunk: if the window
            // moves back it needs a real admission before its entities.
            self.loaded_chunks
                .extend(self.scratch.forgets.drain(accepted..));
            self.forget_all |= self.scratch.respawn;
        }
        if self.batch_start.is_some_and(|start| refused >= start) {
            // All deltas and forgets made it. A late ACK can invalidate
            // just the atomic batch; never turn that into a whole-window
            // resend. A later suffix refusal owes no accepted repairs.
            self.chunk_repairs.extend(self.batch_repairs.drain(..));
            self.chunk_sync = None;
        } else {
            self.geometry_unsent();
        }
        let accepted_groups =
            |groups: &[EntityGroup]| groups.partition_point(|group| group.end as usize <= refused);
        let removed = accepted_groups(&self.world_removed);
        for EntityGroup { id, .. } in self.world_removed.drain(removed..) {
            // The client may still hold it: track it again to have it removed.
            self.tracked_entities
                .entry(id)
                .or_insert_with(TrackedEntity::undelivered);
            self.entity_interest.respawn_tracked(id);
        }
        let accepted_entities = accepted_groups(&self.world_entities);
        for i in accepted_entities..self.world_entities.len() {
            let group = self.world_entities[i];
            match group.kind {
                EntityGroupKind::Respawn => self.entity_unsent(group.id),
                EntityGroupKind::Resend => self.entity_resend_unsent(group.id),
            }
        }
        self.world_entities.clear();
    }

    /// The client may miss any frame planned for `id`. The own entity forgets
    /// its baseline and resends its data. The viewer's own vehicle keeps its
    /// place (removing it dismounts the player) and resends its state.
    /// Another tracked entity no longer matches its recorded identity, so the
    /// next plan removes and respawns it, with its passengers and leash; one
    /// that left view meanwhile is removed as usual.
    pub(super) fn entity_unsent(&mut self, id: EntityId) {
        if id == self.entity_id {
            self.untrack(id);
        } else if self.vehicles.get(&self.entity_id) == Some(&id) {
            if let Some(tracked) = self.tracked_entities.get_mut(&id) {
                tracked.resend = true;
            }
            self.entity_interest.revisit(id);
        } else if let Some(tracked) = self.tracked_entities.get_mut(&id) {
            tracked.type_id = UNDELIVERED_TYPE;
            self.entity_interest.respawn_tracked(id);
        }
    }

    /// A refused motion-only update or resend leaves the client's entity
    /// object intact. Replacing it resets client-only animation state such as
    /// `EnderDragon.dragonDeathTime`, so resend the full state and absolute
    /// movement over that existing copy instead of removing and adding it.
    pub(super) fn entity_resend_unsent(&mut self, id: EntityId) {
        if id == self.entity_id {
            self.untrack(id);
        } else if let Some(tracked) = self.tracked_entities.get_mut(&id) {
            tracked.resend = true;
            self.entity_interest.revisit(id);
        }
    }

    /// All geometry already planned for this viewer precedes a world-queue fence.
    pub(crate) fn geometry_drained(&self, server_distance: i32, chunks: &[SnapshotChunk]) -> bool {
        let radius = self
            .view_distance
            .unwrap_or(server_distance)
            .min(server_distance);
        let center = (
            floor_i32(self.position[0]).div_euclid(16),
            floor_i32(self.position[2]).div_euclid(16),
        );
        !self.skipped
            && !self.forget_all
            && self.center_sent == Some(center)
            && self.radius_sent == Some(radius)
            && self.pending_blocks.is_empty()
            && self.pending_block_entities.is_empty()
            && self.chunk_repairs.is_empty()
            && (center.0 - radius..=center.0 + radius).all(|x| {
                (center.1 - radius..=center.1 + radius).all(|z| {
                    self.loaded_chunks.get(&(x, z)).is_some_and(|held| {
                        find_chunk(chunks, (x, z)).is_some_and(|chunk| chunk.revision == *held)
                    })
                })
            })
    }

    /// The roster is a full image. A leave and return in the same tick can
    /// retire an entity id without removing its UUID from the tab list.
    pub(super) fn replace_player_profiles(
        &mut self,
        players: &[mc_core::dimensions::RosterPlayer],
    ) {
        let profiles: HashMap<_, _> = players.iter().map(|p| (p.entity, p.uuid)).collect();
        for (&id, uuid) in &profiles {
            if id != self.entity_id && self.player_profiles.get(&id) != Some(uuid) {
                self.entity_interest.profile_changed(id);
                // A replacement releases the camera, removes and re-pairs on
                // the world FIFO; never fan removals out on the reliable queue.
                if self.tracked_entities.contains_key(&id) {
                    self.entity_unsent(id);
                }
            }
        }
        for &id in self.player_profiles.keys() {
            if !profiles.contains_key(&id) {
                self.entity_interest.profile_changed(id);
            }
        }
        self.player_profiles = profiles;
    }

    /// Record `entity` as delivered with its current appearance.
    pub(super) fn track(&mut self, entity: &EntityView) {
        let old = self.tracked_entities.insert(
            entity.id,
            TrackedEntity::new(entity, self.plan_stamp, self.entity_round),
        );
        relink_passengers(
            &mut self.vehicles,
            entity.id,
            old.as_ref()
                .map_or(&[][..], |old| old.appearance.passengers.as_slice()),
            &entity.appearance.passengers,
        );
    }

    /// Forget a delivered entity and the passenger entries it owned; false
    /// when it was not tracked.
    pub(super) fn untrack(&mut self, id: EntityId) -> bool {
        let Some(old) = self.tracked_entities.remove(&id) else {
            return false;
        };
        relink_passengers(&mut self.vehicles, id, &old.appearance.passengers, &[]);
        true
    }

    /// The client holds no entity of this view any more.
    pub(super) fn untrack_all(&mut self) {
        self.tracked_entities.clear();
        self.vehicles.clear();
    }
}

/// Remove every held entity and forget every held chunk, within credit.
/// Returns true once the client holds nothing; the cached view is then
/// empty and the next plan sends the whole view (own entity data included).
pub(super) fn forget_everything(
    viewer: &mut ViewerState,
    out: &mut Vec<PlannedPacket>,
    credit: &mut WorldCredit,
    scratch: &mut PlanScratch,
) -> bool {
    if !camera::send(viewer, viewer.entity_id, out, credit) {
        return false;
    }
    if !clear_seats(viewer, out, credit) {
        return false;
    }
    let conn = viewer.connection;
    scratch.removed.clear();
    scratch.removed.extend(
        viewer
            .tracked_entities
            .keys()
            .filter(|id| **id != viewer.entity_id)
            .map(|id| id.0),
    );
    scratch.removed.sort_unstable();
    if !viewer.push_removals(&mut scratch.removed, out, credit) {
        return false;
    }
    viewer.untrack_all();
    viewer.entity_tick = None;
    viewer.entity_interest = entity_interest::EntityInterest::default();
    scratch.forget_start = out.len();
    scratch
        .forgets
        .extend(viewer.loaded_chunks.iter().map(|(&pos, &rev)| (pos, rev)));
    for i in 0..scratch.forgets.len() {
        let (chunk, _) = scratch.forgets[i];
        if !try_push(out, credit, |out| {
            push_best_effort(
                out,
                conn,
                &ForgetLevelChunk {
                    chunk_x: chunk.0,
                    chunk_z: chunk.1,
                },
            );
        }) {
            scratch.forgets.truncate(i);
            return false;
        }
        viewer.loaded_chunks.remove(&chunk);
        viewer.chunk_repairs.remove(&chunk);
        viewer.light_baseline.forget(chunk);
    }
    viewer.pending_blocks.clear();
    viewer.pending_block_entities.clear();
    viewer.block_entity_updates.clear();
    // The retained level's previous anchor still orders any untaken batch.
    viewer.forget_all = false;
    crate::settlement_labels::forget_labels(viewer, out);
    true
}

impl ViewerState {
    pub(crate) fn previous_entities(&self) -> Option<&mc_core::boundary::EntityViews> {
        self.entity_interest.previous()
    }
}
