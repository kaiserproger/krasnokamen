//! Chunk admission, materialization, load errors and resident rejection.

use super::*;
use std::sync::atomic::Ordering;

mod frontier;
pub(super) use frontier::TickDemand;
use frontier::{AdmissionPass, Frontier, Key};

impl ChunkWorld {
    /// Join finished off-tick loads for wanted chunks and request the
    /// missing ones, lowest priority value first (`want` maps position →
    /// load priority). Worker queues are bounded, so they never hold
    /// positions that went stale long ago. Never
    /// blocks; returns positions that became resident.
    pub fn ensure(&mut self, want: &HashMap<ChunkPos, i32>) -> Vec<ChunkPos> {
        self.ensure_with_clock(want, std::time::Instant::now)
    }

    /// Travel publishes arrivals after the local simulation has finished.
    /// Deliver their gameplay work in the next dimension tick, not in the snapshot.
    pub(crate) fn ensure_for_snapshot(&mut self, want: &HashMap<ChunkPos, i32>) -> Vec<ChunkPos> {
        let loaded = self.ensure(want);
        self.defer_gameplay(&loaded);
        loaded
    }

    /// A replay postimage needs physical blocks, not an active simulation.
    /// Preserve native delays and generated markers until gameplay demand.
    pub(crate) fn ensure_for_replay(&mut self, want: &HashMap<ChunkPos, i32>) {
        let loaded = self.ensure_blocking(want);
        self.defer_gameplay(&loaded);
    }

    fn defer_gameplay(&mut self, loaded: &[ChunkPos]) {
        self.pending_gameplay
            .extend(loaded.iter().map(|pos| (pos.x, pos.z)));
    }

    /// A storage pin alone must not start a saved clock or spawn residents.
    /// Usually the physical arrivals are exactly the gameplay arrivals.
    pub(crate) fn gameplay_admissions<'a>(
        &mut self,
        want: &HashMap<ChunkPos, i32>,
        loaded: &'a [ChunkPos],
    ) -> (std::borrow::Cow<'a, [ChunkPos]>, usize) {
        let demanded = |pos: &ChunkPos| {
            want.get(pos).is_some_and(|&priority| priority != i32::MAX)
                || self.active_set.contains(pos)
                || self.block_only.contains(pos)
        };
        let mut admitted = std::borrow::Cow::Borrowed(loaded);
        if loaded.iter().any(|pos| !demanded(pos)) {
            admitted.to_mut().retain(|pos| {
                if demanded(pos) {
                    true
                } else {
                    self.pending_gameplay.insert((pos.x, pos.z));
                    false
                }
            });
        }
        // Budget the callbacks, not the clock. Past the admitted prefix,
        // only columns with a local delay need work in this frame.
        let until = admitted.len() + mc_chunk_loader::READY_LOADS_MAX;
        self.pending_gameplay.retain(|&(x, z)| {
            let pos = ChunkPos { x, z };
            if !demanded(&pos) {
                return true;
            }
            let defer = admitted.len() >= until;
            if !defer || !self.chunks[&pos].scheduled_fluid_ticks().is_empty() {
                admitted.to_mut().push(pos);
            }
            defer
        });
        let ready = admitted.len().min(until);
        (admitted, ready)
    }

    pub(crate) fn gameplay_positions(&self) -> Vec<ChunkPos> {
        self.chunks
            .keys()
            .copied()
            .filter(|p| !self.pending_gameplay.contains(&(p.x, p.z)))
            .collect()
    }

    /// Input or weather can write before gameplay admission. A normal load
    /// still has its hydration bit; a late materialization can outlive it.
    pub(crate) fn pending_fluid_chunk(&self, cell: mc_world::BlockPos) -> Option<&Chunk> {
        if self.pending_gameplay.is_empty() && self.hydration_pending.is_empty() {
            return None;
        }
        let pos = ChunkPos {
            x: cell.x.div_euclid(16),
            z: cell.z.div_euclid(16),
        };
        if self.pending_gameplay.contains(&(pos.x, pos.z)) || self.hydration_pending.contains(&pos)
        {
            self.chunk(pos)
                .filter(|chunk| !chunk.scheduled_fluid_ticks().is_empty())
        } else {
            None
        }
    }

    /// Read local native delays from a cold column before the fluid queue
    /// first claims it. Metadata only: never generates, materializes or
    /// admits the column and never starts runoff.
    pub(crate) fn cold_scheduled_fluid_ticks(
        &mut self,
        pos: ChunkPos,
    ) -> Vec<mc_world::ScheduledFluidTick> {
        match self.source.load_scheduled_fluid_ticks(pos) {
            Ok(ticks) => ticks.unwrap_or_default(),
            Err(error) => {
                self.record_load_error(error);
                Vec::new()
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn wait_for_ready_for_test(&mut self, pos: ChunkPos) {
        while !self.ready.iter().any(|entry| entry.0 == pos) {
            assert!(self.loader.pending() > 0, "chunk {pos:?} was not submitted");
            self.ready.push(self.loader.recv());
        }
    }

    pub(super) fn ensure_with_clock(
        &mut self,
        want: &HashMap<ChunkPos, i32>,
        mut now: impl FnMut() -> std::time::Instant,
    ) -> Vec<ChunkPos> {
        let admission_start = now();
        let phase_start = std::env::var_os("MC_CORE_PHASE_LOG")
            .is_some()
            .then(std::time::Instant::now);
        #[cfg(target_os = "linux")]
        let cpu_start = phase_start.map(|_| admission_thread_cpu_us());
        self.drain_loads(want);
        let mut frontier = self
            .demand
            .as_mut()
            .filter(|demand| demand.owns(want))
            .and_then(|demand| demand.frontier.take())
            .unwrap_or_else(|| Frontier::new(self, want));
        let mut ready = [Key::EMPTY; mc_chunk_loader::READY_LOADS_MAX];
        let mut pass = frontier.live(self, want, &mut ready);
        self.recall_changed_route(want, &pass);
        let mut loaded = Vec::new();
        let mut limit = self.admission_limit();
        let mut batch_start = admission_start;
        let admission_end = loop {
            let previous = loaded.len();
            self.admit_ready_into(want, &mut pass, limit, false, &mut loaded);
            self.relight_admitted(&loaded[previous..], false);
            let batch_end = now();
            let admitted = loaded.len() - previous;
            self.record_admission_cost(
                batch_end.saturating_duration_since(batch_start).as_micros(),
                admitted,
            );
            // The elapsed clock already accounts for this batch. Keep only
            // other worlds' still-unspent floors reserved before any extras.
            if self.admission_progress_reserve_us != 0
                && let Some(reservations) = &self.admission_progress_reservations
            {
                reservations.fetch_sub(
                    std::mem::take(&mut self.admission_progress_reserve_us),
                    Ordering::Relaxed,
                );
            }
            // Keep the original progress batch, then spend real shared tick
            // slack one whole light fence at a time. An underestimated chunk
            // may overrun, but it cannot authorize another extra chunk.
            if admitted == 0
                || loaded.len() >= mc_chunk_loader::READY_LOADS_MAX
                || !self.admission_deadline.is_some_and(|deadline| {
                    deadline
                        .saturating_duration_since(batch_end)
                        .as_micros()
                        .saturating_sub(
                            self.admission_progress_reservations
                                .as_ref()
                                .map_or(0, |reservations| {
                                    u128::from(reservations.load(Ordering::Relaxed))
                                }),
                        )
                        >= self.admission_us_per_chunk
                })
            {
                break batch_end;
            }
            limit = 1;
            batch_start = batch_end;
        };
        self.admission_tick_elapsed += admission_end.saturating_duration_since(admission_start);
        self.last_ensure_elapsed = admission_end.saturating_duration_since(admission_start);
        if let Some(demand) = &mut self.demand
            && demand.owns(want)
        {
            demand.frontier = Some(frontier);
        }
        if let Some(start) = phase_start
            && !loaded.is_empty()
        {
            eprintln!(
                "chunk admission ms: loaded={} ready={} pending={} total={:.2}",
                loaded.len(),
                self.ready.len(),
                self.loader.pending(),
                start.elapsed().as_secs_f64() * 1000.0,
            );
            #[cfg(target_os = "linux")]
            eprintln!(
                "chunk admission cpu: loaded={} total_us={}",
                loaded.len(),
                admission_thread_cpu_us() - cpu_start.unwrap(),
            );
        }
        loaded
    }

    /// Called once by the global tick owner, with the same deadline in all worlds.
    pub(crate) fn begin_admission_tick(
        &mut self,
        deadline: std::time::Instant,
        reservations: &Arc<AtomicU64>,
    ) {
        self.admission_deadline = Some(deadline);
        self.admission_tick_elapsed = std::time::Duration::ZERO;
        self.admission_progress_reserve_us = (self.admission_us_per_chunk
            * self.admission_limit() as u128)
            .min(u128::from(u64::MAX)) as u64;
        match &mut self.admission_progress_reservations {
            Some(shared) => shared.clone_from(reservations),
            None => self.admission_progress_reservations = Some(Arc::clone(reservations)),
        }
        // Only the tick owner mutates these counters. Atomics preserve Send
        // without putting a lock around each world's admission path.
        reservations.fetch_add(self.admission_progress_reserve_us, Ordering::Relaxed);
    }

    pub(crate) fn admission_elapsed(&self) -> std::time::Duration {
        self.admission_tick_elapsed
    }

    pub(crate) fn last_ensure_elapsed(&self) -> std::time::Duration {
        self.last_ensure_elapsed
    }

    pub(crate) fn chunk_load_active(&self) -> bool {
        self.loader.pending() > 0 || !self.ready.is_empty()
    }

    pub(super) fn admission_limit(&self) -> usize {
        (ADMISSION_BUDGET_US / self.admission_us_per_chunk)
            .clamp(1, mc_chunk_loader::READY_LOADS_MAX as u128) as usize
    }

    pub(super) fn record_admission_cost(&mut self, elapsed_us: u128, loaded: usize) {
        if loaded == 0 {
            return;
        }
        let sample = elapsed_us.div_ceil(loaded as u128).max(1);
        self.admission_us_per_chunk = (self.admission_us_per_chunk * 3 + sample).div_ceil(4);
    }

    /// Admit loaded chunks strictly in `(priority, position)` order: stop at
    /// the first wanted chunk whose load has not finished, so the admission
    /// (and revision stamp) order never depends on worker completion order.
    pub(super) fn admit_ready(&mut self, want: &HashMap<ChunkPos, i32>) -> Vec<ChunkPos> {
        self.drain_loads(want);
        let mut missing: Vec<_> = Frontier::missing(self, want).collect();
        missing.sort_unstable();
        let mut pass = AdmissionPass::blocking(&missing);
        self.recall_changed_route(want, &pass);
        let mut loaded = Vec::new();
        self.admit_ready_into(want, &mut pass, usize::MAX, true, &mut loaded);
        loaded
    }

    fn drain_loads(&mut self, want: &HashMap<ChunkPos, i32>) {
        if let Some((pos, ticket)) = self.loader.join_survey(false) {
            self.fortresses.finish(pos, ticket, true);
        }
        self.ready.extend(self.loader.drain());
        // Discard stale results without consuming the admission budget. Do not
        // clear a newer ticket when an older completion finally arrives.
        let mut index = 0;
        while index < self.ready.len() {
            let (pos, ticket, _) = &self.ready[index];
            if self.in_flight.get(pos) != Some(ticket)
                || !want.contains_key(pos)
                || self.chunks.contains_key(pos)
            {
                let (pos, ticket, result) = self.ready.swap_remove(index);
                self.accept(pos, ticket, result, want);
            } else {
                index += 1;
            }
        }
    }

    fn recall_changed_route(&mut self, want: &HashMap<ChunkPos, i32>, pass: &AdmissionPass<'_>) {
        // A teleport or a newly urgent head must not sit behind the old
        // route's speculative tail. Re-offer unstarted work in the new
        // order below. Running jobs retain their normal completion fence.
        if self.loader.pending() == 0 {
            return;
        }
        let previous = self.in_flight.len();
        self.in_flight.retain(|pos, &mut ticket| {
            let keep = want.contains_key(pos);
            if !keep {
                self.fortresses.finish(*pos, ticket, false);
            }
            keep
        });
        if previous != self.in_flight.len()
            || pass.head().is_some_and(|pos| {
                !self.in_flight.contains_key(&pos) && !self.recent.chunks.contains_key(&pos)
            })
        {
            self.loader.recall_queued(|pos, ticket| {
                if self.in_flight.get(&pos) == Some(&ticket) {
                    self.in_flight.remove(&pos);
                }
                self.fortresses.finish(pos, ticket, false);
            });
        }
    }

    fn admit_ready_into(
        &mut self,
        want: &HashMap<ChunkPos, i32>,
        pass: &mut AdmissionPass<'_>,
        limit: usize,
        ordered: bool,
        loaded: &mut Vec<ChunkPos>,
    ) {
        let previous = loaded.len();
        while loaded.len() - previous < limit
            && let Some(pos) = pass.next_admission()
        {
            if self.chunks.contains_key(&pos) || self.failed.contains_key(&pos) {
                continue;
            }
            if let Some(index) = self.ready.iter().position(|entry| entry.0 == pos) {
                let (pos, ticket, result) = self.ready.swap_remove(index);
                if self.accept(pos, ticket, result, want) {
                    loaded.push(pos);
                }
            } else if let Some(mut chunk) = self.recent.take(pos) {
                if !self.apply_inhabited_image(pos, &mut chunk) {
                    continue;
                }
                self.admit_resident(pos, chunk);
                loaded.push(pos);
            } else if ordered {
                // Only ensure_blocking requires a contiguous priority prefix.
                // After a change of demand every slot can hold a still-wanted
                // *later* result. No worker can run the new head until we
                // consume it directly. Keep the queue bounded and keep all
                // later results in their original tickets.
                if self.ready.len() < mc_chunk_loader::READY_LOADS_MAX {
                    break;
                }
                if self.load_immediately(pos) {
                    loaded.push(pos);
                }
            }
        }
        // A synchronous materialization owns the block image, not the
        // surrounding start metadata. Only a requested column needs repair.
        if !self.loader.surveying()
            && let Some(pos) = self.fortresses.next_gap(want)
        {
            let ticket = self.next_ticket + 1;
            let starts = self.fortresses.request(pos, ticket);
            if self
                .loader
                .try_survey(pos, ticket, self.ready.len(), starts)
            {
                #[cfg(test)]
                self.fortresses.measure_dispatch(pos, ticket);
                self.fortresses.surveying(pos, ticket);
                self.next_ticket = ticket;
            } else {
                self.fortresses.finish(pos, ticket, false);
            }
        }
        // Ready, running and queued jobs share one bound. Recent hits wait in
        // their existing bounded cache and never dispatch another load.
        // On backpressure, leave the first unsent job at the front: another
        // light batch in this same tick can make room for it.
        while let Some((&key, tail)) = pass.dispatch.split_first() {
            let pos = key.pos();
            if self.chunks.contains_key(&pos)
                || self.in_flight.contains_key(&pos)
                || self.failed.contains_key(&pos)
                || self.recent.chunks.contains_key(&pos)
            {
                pass.dispatch = tail;
                continue;
            }
            let ticket = self.next_ticket + 1;
            if self.loader.pending() + self.ready.len() >= mc_chunk_loader::READY_LOADS_MAX {
                break;
            }
            let starts = if self.native_nether() {
                self.fortresses.request(pos, ticket)
            } else {
                Vec::new()
            };
            if !self
                .loader
                .try_submit_with_starts(pos, ticket, self.ready.len(), starts)
            {
                self.fortresses.finish(pos, ticket, false);
                break;
            }
            #[cfg(test)]
            self.fortresses.measure_dispatch(pos, ticket);
            self.next_ticket = ticket;
            self.in_flight.insert(pos, ticket);
            pass.dispatch = tail;
        }
    }

    /// [`Self::ensure`], then block until wanted chunks are resident or have
    /// failed closed (initial load and tests; never on the tick). Workers stay
    /// pipelined: finished loads are collected without waiting and each round
    /// admits the finished prefix of the wanted set in `(priority, position)`
    /// order, so stamps never depend on worker completion order. It waits for
    /// one load only when the next chunk in that order is still running.
    pub fn ensure_blocking(&mut self, want: &HashMap<ChunkPos, i32>) -> Vec<ChunkPos> {
        let mut loaded = Vec::new();
        loop {
            let round = self.admit_ready(want);
            let admitted = !round.is_empty();
            loaded.extend(round);
            if !want
                .keys()
                .any(|pos| !self.chunks.contains_key(pos) && !self.failed.contains_key(pos))
                && self.fortresses.next_gap(want).is_none()
            {
                break;
            }
            if !admitted {
                if let Some((pos, ticket)) = self.loader.join_survey(true) {
                    self.fortresses.finish(pos, ticket, true);
                    continue;
                }
                assert!(
                    self.loader.pending() > 0,
                    "wanted chunks neither loading nor resident"
                );
                let finished = self.loader.recv();
                self.ready.push(finished);
            }
        }
        self.relight_admitted(&loaded, true);
        loaded
    }

    /// Make one loader result resident if its ticket is still the accepted
    /// one, the position is still wanted and not resident by another path.
    pub(super) fn accept(
        &mut self,
        pos: ChunkPos,
        ticket: u64,
        result: Result<mc_chunk_loader::Produced, ChunkLoadError>,
        want: &HashMap<ChunkPos, i32>,
    ) -> bool {
        let current = self.in_flight.get(&pos) == Some(&ticket);
        if current {
            self.in_flight.remove(&pos);
        }
        let admitted = current
            && want.contains_key(&pos)
            && !self.chunks.contains_key(&pos)
            && match result {
                Ok((chunk, generated)) => self.insert_produced(pos, chunk, generated),
                Err(error) => {
                    self.record_load_error(error);
                    false
                }
            };
        self.fortresses.finish(pos, ticket, admitted);
        admitted
    }

    fn native_nether(&self) -> bool {
        self.source.native.is_some()
            && self.source.dimension
                == crate::native_checkpoint::dimension_id(crate::dimensions::Dimension::Nether)
    }

    pub(super) fn cancel_load(&mut self, pos: ChunkPos) {
        if let Some(ticket) = self.in_flight.remove(&pos) {
            self.fortresses.finish(pos, ticket, false);
        }
    }

    pub(super) fn record_load_error(&mut self, error: ChunkLoadError) {
        let nether = self.native_nether();
        if let std::collections::hash_map::Entry::Vacant(entry) = self.failed.entry(error.pos) {
            if nether {
                self.fortresses.reject(error.pos);
            }
            tracing::error!(%error, "stored chunk unavailable; repair required");
            entry.insert(error);
        }
    }
    /// Quarantine invalid resident metadata: the chunk is unloaded and never rewritten.
    /// Clears a live `active` flag at this mutation boundary with the same
    /// frozen-boundary authority as [`Self::refresh_active_clock`]
    /// deactivation, so the single debt flag in [`Self::is_active`] never
    /// observes stale activity. Absent or already-inactive authority keeps
    /// the `None` absolute-reanchor fallback without erasing a boundary.
    pub(crate) fn reject_resident(&mut self, pos: ChunkPos, reason: String) {
        let was_resident = self.chunks.remove(&pos).is_some();
        self.recent.take(pos);
        self.cancel_load(pos);
        self.revisions.remove(&pos);
        self.wire_revisions.remove(&pos);
        self.villager_route_revisions.remove(&pos);
        self.published = None;
        self.generated.retain(|captured| captured.pos != pos);
        // Unsaved container edits stay in `block_entity_dirty` and edited
        // sections in `dirty_sections`: they decline the next checkpoint
        // (capture's quarantine step counts them); a chunk refused as freshly
        // loaded has none and is skipped.
        self.dirty.remove(&pos);
        self.dirty_absent.remove(&pos);
        self.pending_gameplay.remove(&(pos.x, pos.z));
        if was_resident {
            self.active_revision += 1;
            self.resident_revision += 1;
            self.poi_revisions.insert(pos);
            self.light.remove(pos);
            self.relight_evicted();
            let tick = self.sim_tick;
            let boundary = match self.sim_debt.get_mut(&pos) {
                Some(debt) if debt.active => {
                    let boundary = (debt.last_sim, debt.held_anchor, debt.remaining);
                    debt.active = false;
                    debt.dirty = true;
                    Some(boundary)
                }
                _ => None,
            };
            if let Some((last_sim, held_anchor, remaining)) = boundary {
                self.next_revision += 1;
                self.revisions.insert(pos, self.next_revision);
                self.eviction_check.insert(pos);
                self.dirty.insert(pos);
                let image = crate::journal::SimDebtImage {
                    chunk: [pos.x, pos.z],
                    last_sim,
                    held_anchor,
                    remaining,
                    active: false,
                    tick,
                };
                self.activity_changes.insert(pos, Some(image));
                self.debt_changes.insert(pos, image);
            } else {
                self.activity_changes.entry(pos).or_insert(None);
            }
        }
        self.record_load_error(ChunkLoadError {
            dimension: self.source.dimension,
            pos,
            reason,
        });
    }

    /// Stored-load failures, including dimension and exact decoder reason.
    pub fn load_errors(&self) -> impl Iterator<Item = &ChunkLoadError> {
        self.failed.values()
    }

    pub fn load_error(&self, pos: ChunkPos) -> Option<&ChunkLoadError> {
        self.failed.get(&pos)
    }

    /// Admit generated chunks only while their immutable base can enter custody.
    pub(super) fn insert_produced(&mut self, pos: ChunkPos, chunk: Chunk, generated: bool) -> bool {
        if generated
            && self.source.native.is_some()
            && self.generated.len() >= GENERATED_PENDING_MAX
        {
            self.record_load_error(ChunkLoadError {
                dimension: self.source.dimension,
                pos,
                reason: "required generated baseline capacity exhausted".into(),
            });
            return false;
        }
        // Worker-side light repair precedes install_light, so the seam solve
        // alone cannot tell us whether the stored image needs a checkpoint.
        let repaired = !generated && !chunk.has_skylight && chunk.dirty;
        let mut chunk = Arc::new(chunk);
        let generated_base =
            (generated && self.source.native.is_some()).then(|| Arc::clone(&chunk));
        if !self.apply_inhabited_image(pos, &mut chunk) {
            return false;
        }
        if let Some(base) = generated_base {
            self.generated.push(CapturedChunk {
                pos,
                revision: 0,
                chunk: base,
                dirty_sections: None,
            });
        }
        self.admit_resident(pos, chunk);
        if repaired {
            self.dirty.insert(pos);
        }
        true
    }

    /// Seed an in-process fixture with complete chunk images without running
    /// worldgen or the admission light solve in a block-phase measurement.
    #[cfg(test)]
    pub(crate) fn admit_prebuilt_test_chunk(&mut self, chunk: Chunk) {
        self.admit_resident(chunk.pos, Arc::new(chunk));
    }
    fn admit_resident(&mut self, pos: ChunkPos, mut chunk: Arc<Chunk>) {
        self.cold_owners.remove(&pos);
        if let Some(removed) = self.dirty_absent.remove(&pos) {
            for cell in removed {
                Self::discard_storage(&mut chunk, cell);
            }
            self.dirty.insert(pos);
        }
        self.discard_overlaid_storage(&mut chunk);
        if self.source.dimension
            == crate::native_checkpoint::dimension_id(crate::dimensions::Dimension::Nether)
        {
            self.fortresses.observe(&chunk);
        }
        self.chunks.insert(pos, chunk);
        crate::weather::rain::register(&mut self.hydro, pos);
        self.active_revision += 1;
        self.resident_revision += 1;
        self.bump_revision(pos);
        tracing::debug!(
            target: "chunk_residency",
            dimension = self.source.dimension,
            chunk_x = pos.x,
            chunk_z = pos.z,
            tick = self.sim_tick,
            "chunk admitted"
        );
    }

    /// A load may have read native storage before an absent counter capture
    /// committed. Its live interval remains authoritative across admission.
    pub(super) fn apply_inhabited_image(&mut self, pos: ChunkPos, chunk: &mut Arc<Chunk>) -> bool {
        if let Err(reason) = super::crop_yield::adopt(chunk, &self.source.blocks, &self.overlay) {
            self.record_load_error(ChunkLoadError {
                dimension: self.source.dimension,
                pos,
                reason,
            });
            return false;
        }
        if let Err(error) = crate::debt::adopt_native_extras(
            pos,
            chunk,
            &mut self.sim_debt,
            self.sim_tick,
            self.sim_held_ticks,
        ) {
            self.record_load_error(ChunkLoadError {
                dimension: self.source.dimension,
                pos,
                reason: error.to_string(),
            });
            return false;
        }
        if let Some(counter) = self.inhabited_time.get(&pos)
            && chunk.inhabited_time() != counter.image.value_at(self.inhabited_tick)
        {
            counter
                .image
                .apply(Arc::make_mut(chunk), self.inhabited_tick);
        }
        true
    }

    /// Generated immutable bases queued since the last take. Native
    /// fill-generated checks coverage atomically, so a delayed batch never
    /// overwrites imported data or checkpointed gameplay.
    pub fn take_generated(&mut self) -> Option<ChunkCapture> {
        if self.generated.is_empty() {
            return None;
        }
        Some(ChunkCapture {
            source: Arc::clone(&self.source),
            chunks: std::mem::take(&mut self.generated),
            deferred: HashMap::default(),
            load_error: None,
            refused: Vec::new(),
            generated_bases: true,
            #[cfg(all(test, debug_assertions))]
            container_work: ContainerCaptureWork::default(),
        })
    }

    // Synchronous callers only. Lighting and gameplay admission belong to
    // the enclosing checkpoint or blocking load, not to individual reads.
    fn load_immediately(&mut self, pos: ChunkPos) -> bool {
        match self.source.load_or_generate(pos) {
            Ok((chunk, generated)) => {
                if !self.insert_produced(pos, chunk, generated) {
                    return false;
                }
                if self.native_nether() {
                    self.fortresses.needs_survey(pos);
                }
                true
            }
            Err(error) => {
                self.record_load_error(error);
                false
            }
        }
    }

    /// Make `pos` resident now (checkpoint paths). Any off-tick load of the
    /// same chunk loses its ticket: its data was read before this
    /// checkpoint's native commit and must never land.
    pub(super) fn materialize(&mut self, pos: ChunkPos) -> bool {
        if self.chunks.contains_key(&pos) {
            return true;
        }
        if self.failed.contains_key(&pos) {
            return false;
        }
        self.cancel_load(pos);
        match self.recent.take(pos) {
            Some(mut chunk) => {
                if !self.apply_inhabited_image(pos, &mut chunk) {
                    return false;
                }
                self.admit_resident(pos, chunk);
            }
            None => {
                if !self.load_immediately(pos) {
                    return false;
                }
            }
        }
        self.relight_admitted(&[pos], false);
        self.pending_gameplay.insert((pos.x, pos.z));
        true
    }
}

/// Opt-in phase diagnostics exclude descheduling on a busy shared host.
#[cfg(target_os = "linux")]
fn admission_thread_cpu_us() -> u128 {
    let time = rustix::time::clock_gettime(rustix::time::ClockId::ThreadCPUTime);
    time.tv_sec as u128 * 1_000_000 + time.tv_nsec as u128 / 1_000
}
