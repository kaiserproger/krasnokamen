//! Inhabited time, simulation debt and active-chunk clocks.
//! Moved verbatim from `world.rs`.

use super::*;

/// One native interval whose game clock was held, with the held ticks that
/// precede it. Half-open: `start..end` are held ticks.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ClockSpan {
    start: u64,
    end: u64,
    held_before: u64,
}

impl ChunkWorld {
    /// Read the live counter, including ticks not yet captured for persistence.
    pub(crate) fn inhabited_time(&self, pos: ChunkPos) -> i64 {
        self.inhabited_time.get(&pos).map_or_else(
            || self.chunk(pos).map_or(0, Chunk::inhabited_time).max(0),
            |counter| counter.image.value_at(self.inhabited_tick),
        )
    }

    /// Count a resident chunk once per game tick, regardless of player overlap.
    /// Unchanged active intervals neither allocate nor copy shared chunks.
    pub(crate) fn tick_inhabited_time(&mut self, pos: ChunkPos, tick: u64) {
        let Some(chunk) = self.chunks.get(&pos) else {
            return;
        };
        self.inhabited_tick = tick;
        let counter = self
            .inhabited_time
            .entry(pos)
            .or_insert_with(|| InhabitedCounter {
                image: crate::journal::InhabitedTimeImage {
                    chunk: [pos.x, pos.z],
                    value: chunk.inhabited_time().max(0),
                    tick,
                    active: false,
                },
                last_seen: tick.wrapping_sub(1),
                dirty: false,
            });
        if counter.last_seen == tick {
            return;
        }
        counter.last_seen = tick;
        self.inhabited_current.push(pos);
        if !counter.image.active {
            // Opening/closing an interval changes its stored value. Continuing
            // live time is already covered by the checkpoint's manifest anchor;
            // it must not force a full chunk re-encode every checkpoint.
            counter.dirty = true;
            counter.image.value = counter.image.value.saturating_add(1);
            counter.image.tick = tick;
            counter.image.active = true;
            self.inhabited_changes.push(counter.image);
        }
    }

    /// Tick inhabited time for every resident active chunk whose centre lies
    /// strictly within 128 horizontal blocks of any player position. Matches
    /// the per-player range union while iterating active chunks once instead
    /// of every player's 17x17 chunk square.
    pub(crate) fn accumulate_inhabited_time(
        &mut self,
        players: impl Iterator<Item = [f64; 2]>,
        tick: u64,
    ) {
        self.inhabited_players.clear();
        for position in players {
            if position[0].is_finite() && position[1].is_finite() {
                self.inhabited_players.push(position);
            }
        }
        self.inhabited_players
            .sort_unstable_by(|a, b| a[0].total_cmp(&b[0]));
        {
            let Self {
                active_set,
                sim_debt,
                chunks,
                inhabited_players,
                inhabited_work,
                ..
            } = self;
            inhabited_work.clear();
            for &pos in active_set.iter() {
                if !sim_debt.get(&pos).is_some_and(|debt| debt.active) || !chunks.contains_key(&pos)
                {
                    continue;
                }
                let center_x = f64::from(pos.x) * 16.0 + 8.0;
                let center_z = f64::from(pos.z) * 16.0 + 8.0;
                let first =
                    inhabited_players.partition_point(|player| player[0] <= center_x - 128.0);
                let last = inhabited_players.partition_point(|player| player[0] < center_x + 128.0);
                if inhabited_players[first..last].iter().any(|player| {
                    let dx = center_x - player[0];
                    let dz = center_z - player[1];
                    dx * dx + dz * dz < 128.0 * 128.0
                }) {
                    inhabited_work.push(pos);
                }
            }
        }
        let work = std::mem::take(&mut self.inhabited_work);
        for &pos in &work {
            self.tick_inhabited_time(pos, tick);
        }
        self.inhabited_work = work;
    }

    pub(crate) fn finish_inhabited_tick(&mut self, tick: u64) {
        self.inhabited_tick = tick;
        for pos in self.inhabited_active.drain(..) {
            let counter = self.inhabited_time.get_mut(&pos).expect("active interval");
            if counter.last_seen != tick {
                counter.image.value = counter.image.value_at(tick.saturating_sub(1));
                counter.image.tick = tick;
                counter.image.active = false;
                counter.dirty |= self
                    .chunks
                    .get(&pos)
                    .is_some_and(|chunk| chunk.inhabited_time() != counter.image.value);
                self.inhabited_changes.push(counter.image);
                self.eviction_check.insert(pos);
            }
        }
        std::mem::swap(&mut self.inhabited_active, &mut self.inhabited_current);
    }

    pub(crate) fn journal_inhabited_time(
        &mut self,
        entries: &mut Vec<crate::journal::JournalEntry>,
    ) {
        // Pending transitions can span more than one tick before capture.
        // Keep the latest absolute image and anchor it at this batch's clock.
        self.inhabited_changes
            .sort_unstable_by_key(|image| (image.chunk, std::cmp::Reverse(image.tick)));
        self.inhabited_changes.dedup_by_key(|image| image.chunk);
        entries.extend(self.inhabited_changes.drain(..).map(|image| {
            crate::journal::JournalEntry::InhabitedTime {
                image: crate::journal::InhabitedTimeImage {
                    value: image.value_at(self.inhabited_tick),
                    tick: self.inhabited_tick,
                    ..image
                },
            }
        }));
    }

    pub(crate) fn inhabited_checkpoint(
        &self,
        tick: u64,
    ) -> Vec<crate::journal::InhabitedTimeImage> {
        let mut images: Vec<_> = self
            .inhabited_active
            .iter()
            .map(|pos| {
                let image = self.inhabited_time[pos].image;
                crate::journal::InhabitedTimeImage {
                    value: image.value_at(tick),
                    tick,
                    ..image
                }
            })
            .collect();
        images.sort_unstable_by_key(|image| image.chunk);
        images
    }

    /// Restore durable checkpoint counters without making them dirty again.
    /// `None` denotes WAL-only/injected images without a persisted base.
    pub(crate) fn restore_inhabited_time(
        &mut self,
        replay: &crate::journal::Replay,
        checkpoint: Option<&crate::journal::CheckpointManifest>,
    ) {
        self.inhabited_tick = replay.tick;
        let persisted = checkpoint.map(|base| {
            (
                base.tick,
                base.inhabited_time
                    .iter()
                    .map(|image| (image.chunk, image))
                    .collect::<HashMap<_, _>>(),
            )
        });
        for (&[x, z], &image) in &replay.inhabited_time {
            let dirty = persisted.as_ref().is_none_or(|(tick, images)| {
                images
                    .get(&image.chunk)
                    .is_none_or(|base| image.value_at(replay.tick) != base.value_at(*tick))
            }) || image.active;
            // Recovery keeps an open interval, whose clean manifest value may be
            // newer than the native chunk after clock-only checkpoints. Pin it
            // dirty so closing it (or an absent chunk) persists the value.
            let pos = ChunkPos { x, z };
            let image = crate::journal::InhabitedTimeImage {
                value: image.value_at(replay.tick),
                tick: replay.tick,
                ..image
            };
            if image.active {
                self.inhabited_active.push(pos);
            }
            self.inhabited_time.insert(
                pos,
                InhabitedCounter {
                    image,
                    last_seen: replay.tick,
                    dirty,
                },
            );
        }
    }

    /// Chunks whose live clock changed admission during this batch. Residency
    /// alone and debt consumption do not invalidate unrelated entity anchors.
    pub(crate) fn simulation_clock_changes(&self) -> impl Iterator<Item = ChunkPos> + '_ {
        self.activity_changes.keys().copied()
    }

    /// Drain pending debt post-images into the tick WAL batch (called at the
    /// END of `journal_entries_for_tick`). Latest image per chunk wins.
    pub(crate) fn journal_debt(&mut self, entries: &mut Vec<crate::journal::JournalEntry>) {
        let start = entries.len();
        entries.extend(self.debt_changes.drain().map(|(_, image)| {
            crate::journal::JournalEntry::SimDebt {
                image: image.at(self.sim_tick, self.sim_held_ticks),
            }
        }));
        entries[start..].sort_unstable_by_key(|entry| match entry {
            crate::journal::JournalEntry::SimDebt { image } => image.chunk,
            _ => unreachable!("only debt images appended"),
        });
        self.activity_changes.clear();
    }

    /// Authority debt images for the checkpoint manifest at `tick`: dirty or
    /// nonzero-debt chunks. Mirrors `inhabited_checkpoint` (owned Vec, the
    /// manifest stores it; the journal thread never reads live records).
    pub(crate) fn debt_checkpoint(&self, tick: u64) -> Vec<crate::journal::SimDebtImage> {
        let mut images: Vec<_> = self
            .sim_debt
            .iter()
            .filter(|(_, debt)| debt.dirty || debt.remaining > 0 || debt.active)
            .map(|(pos, debt)| {
                crate::journal::SimDebtImage {
                    chunk: [pos.x, pos.z],
                    last_sim: debt.last_sim,
                    held_anchor: debt.held_anchor,
                    remaining: debt.remaining,
                    active: debt.active,
                    tick,
                }
                .at(tick, self.sim_held_ticks)
            })
            .collect();
        images.sort_unstable_by_key(|image| image.chunk);
        images
    }

    /// Restore debt authority, distinguishing durable checkpoint images from
    /// newer WAL images. A consumed zero still pins its chunk until committed;
    /// an already durable inactive image does not need another chunk rewrite.
    /// `None` denotes WAL-only/injected images without a persisted base.
    pub(crate) fn restore_sim_debt(
        &mut self,
        replay: &crate::journal::Replay,
        checkpoint: Option<&crate::journal::CheckpointManifest>,
    ) -> Result<(), CoreError> {
        // Refuse unrepresentable WAL/manifest authority before activation can
        // consume it or any partial restore can mutate the live map.
        let held_ticks = replay.recovered_held_ticks;
        for (&[x, z], &image) in &replay.sim_debt {
            crate::debt::native_values(
                ChunkPos { x, z },
                image.last_sim_at(replay.tick),
                image.remaining,
            )?;
            crate::debt::validate_anchor(
                ChunkPos { x, z },
                image.last_sim,
                image.held_anchor,
                replay.tick,
                held_ticks,
            )?;
        }
        self.active_clock_revision = None;
        self.sim_tick = replay.tick;
        self.sim_held_ticks = held_ticks;
        self.sim_held_before_tick = held_ticks;
        let persisted = checkpoint.map(|base| {
            (
                base.tick,
                base.debt
                    .iter()
                    .map(|image| (image.chunk, image))
                    .collect::<HashMap<_, _>>(),
            )
        });
        for (&[x, z], &image) in &replay.sim_debt {
            let pos = ChunkPos { x, z };
            let last_sim = image.last_sim_at(replay.tick);
            let held_anchor = image.at(replay.tick, held_ticks).held_anchor;
            let dirty = persisted.as_ref().is_none_or(|(tick, images)| {
                images.get(&image.chunk).is_none_or(|base| {
                    last_sim != base.last_sim_at(*tick)
                        || image.remaining != base.remaining
                        || held_anchor != Some(base.held_anchor.unwrap_or(0))
                })
            }) || image.active;
            // Recovery closes open debt intervals. A clean manifest anchor may
            // be newer than the native chunk after clock-only checkpoints, so
            // persist that closure before an inactive zero leaves the manifest.
            self.sim_debt.insert(
                pos,
                crate::debt::SimDebtRecord {
                    last_sim,
                    held_anchor,
                    remaining: image.remaining,
                    dirty,
                    active: false,
                },
            );
            if dirty || image.active {
                self.debt_changes.insert(
                    pos,
                    crate::journal::SimDebtImage {
                        chunk: [x, z],
                        last_sim,
                        held_anchor,
                        remaining: image.remaining,
                        active: false,
                        tick: replay.tick,
                    },
                );
            }
            if dirty {
                self.dirty.insert(pos);
                self.bump_storage_revision(pos);
            }
        }
        Ok(())
    }

    /// Live clock bounds `(start, end]` since a lazy mirror's membership fence.
    /// Refresh mirrors in `simulation_clock_changes` before `journal_debt`
    /// drains the boundary images, so `from` never spans an older transition.
    /// Debt consumption is not an activation. Only countdowns use `end - start`.
    #[must_use]
    pub fn simulation_interval(&self, pos: ChunkPos, from: u64, to: u64) -> Option<(u64, u64)> {
        if to <= from {
            return None;
        }
        let (start, end) = if let Some(Some(image)) = self.activity_changes.get(&pos) {
            if image.active {
                // Activation simulates the boundary tick itself.
                (from.max(image.tick.saturating_sub(1)), to)
            } else {
                // Deactivation freezes before this tick's simulation.
                (from, image.last_sim.min(to))
            }
        } else if self.is_active(pos.x, pos.z) {
            (from, to)
        } else {
            return None;
        };
        (start < end).then_some((start, end))
    }

    /// Record this tick's held span once. `set_simulation_clock` published
    /// `(held at tick, held at tick-1)`; a held tick advances the count by one.
    /// The pair carries the count at `tick - 1` too, which is where the exact
    /// history starts, so `clock_since` is `tick - 1`: a baseline seeded by
    /// recovery at that tick projects exactly.
    fn record_clock_tick(&mut self, tick: u64) {
        if self.clock_recorded.is_some_and(|last| tick <= last) {
            return;
        }
        if self.clock_since.is_none() {
            self.clock_since = Some(tick.saturating_sub(1));
            self.clock_held_base = self.sim_held_before_tick;
        }
        if self.sim_held_ticks > self.sim_held_before_tick {
            // Cumulative held ticks before a new span keep the lookup a binary
            // search plus one partial span, not a walk over the session.
            let held_before = self
                .clock_spans
                .last()
                .map_or(0, |span| span.held_before + (span.end - span.start));
            match self.clock_spans.last_mut() {
                Some(span) if span.end == tick => span.end = tick.saturating_add(1),
                _ => self.clock_spans.push(ClockSpan {
                    start: tick,
                    end: tick.saturating_add(1),
                    held_before,
                }),
            }
        }
        self.clock_recorded = Some(tick);
    }

    /// Game ticks simulated in `(from, to]` from the recorded held spans, or
    /// `None` when `from` predates the recorded history (a re-anchored
    /// baseline; the caller then leaves the image unadvanced, which can only
    /// cost one extra image, never a wrong one).
    #[must_use]
    pub(crate) fn simulated_game_ticks(&self, from: u64, to: u64) -> Option<u64> {
        if self.clock_since.is_some_and(|since| from < since) {
            return None;
        }
        Some(
            self.game_ticks_at(to)
                .saturating_sub(self.game_ticks_at(from)),
        )
    }

    /// Game ticks the clock has run through `tick` (offset by the held ticks
    /// counted at [`Self::clock_since`], inclusive); differences across held
    /// spans are exact.
    fn game_ticks_at(&self, tick: u64) -> u64 {
        let index = self.clock_spans.partition_point(|span| span.start <= tick);
        let Some(span) = index.checked_sub(1).map(|index| &self.clock_spans[index]) else {
            return tick.saturating_sub(self.clock_held_base);
        };
        // `held_ticks(tick)` counts a held tick at `tick` itself, so the
        // partial span is `[span.start, min(span.end, tick + 1))`.
        let within = span
            .end
            .min(tick.saturating_add(1))
            .saturating_sub(span.start);
        tick.saturating_sub(self.clock_held_base + span.held_before + within)
    }

    /// Visit `(first, last]` spans of running ticks inside `(from, to]`;
    /// `first` is the boundary before the span and may be a held tick. Mirrors
    /// `ReplayGameClock::running_intervals` for the live journal mirror.
    pub(crate) fn for_each_running_interval(
        &self,
        from: u64,
        to: u64,
        mut visit: impl FnMut(u64, u64),
    ) {
        if to <= from {
            return;
        }
        let mut start = from;
        let first = self.clock_spans.partition_point(|span| span.end <= from);
        for span in &self.clock_spans[first..] {
            if span.start > to {
                break;
            }
            if span.start > start {
                let last = span.start - 1;
                if start < last {
                    visit(start, last);
                }
            }
            start = start.max(span.end.saturating_sub(1));
        }
        if start < to {
            visit(start, to);
        }
    }

    /// Last running tick at or before `tick` (`tick` itself when it is not
    /// held). Mirrors `ReplayGameClock::last_running_at`.
    ///
    /// A world recovered in the middle of a hold starts its spans at the first
    /// tick it records (`R + 1`), so the hold that began before recovery is not
    /// visible: for a `tick` in that pre-recovery part this returns `R`, while
    /// replay (which reads `held_since`) returns `since - 1`. The difference
    /// shifts only `advance_running_clocks`'s `from` anchor for one release
    /// comparison, so a working/sleeping/panicking villager can emit one extra
    /// image at the release; it is a conservative lag, never a wrong value.
    #[must_use]
    pub(crate) fn last_running_at(&self, tick: u64) -> u64 {
        let index = self.clock_spans.partition_point(|span| span.start <= tick);
        if let Some(span) = index.checked_sub(1).map(|index| &self.clock_spans[index])
            && tick < span.end
        {
            return span.start.saturating_sub(1);
        }
        tick
    }

    pub(crate) fn set_simulation_clock(&mut self, held_ticks: u64, held_before_tick: u64) {
        if (self.sim_held_ticks, self.sim_held_before_tick) != (held_ticks, held_before_tick) {
            self.active_clock_revision = None;
        }
        self.sim_held_ticks = held_ticks;
        self.sim_held_before_tick = held_before_tick;
    }

    /// Game tick at the current output frame, excluding frozen ticks.
    pub(crate) fn game_tick(&self) -> u64 {
        self.sim_tick.saturating_sub(self.sim_held_ticks)
    }

    /// Parent-computed active set with hysteresis, called pre-gameplay, after
    /// inputs and after ensure at the same output tick (tick+1) idempotently.
    /// Residency gates activation: an admission changes `active_revision`
    /// and must be reconciled even if the output tick has not changed.
    /// Only live-time accrual is tick-guarded (`tick > last_sim`).
    /// Activation records inactive elapsed time as debt, excluding this live
    /// tick. The merge owner consumes bounded whole-chunk steps separately.
    /// Continuing active advances only the live anchor, never remaining debt.
    pub fn set_active_chunks(&mut self, active: HashSet<ChunkPos>, tick: u64) {
        if self.active_set != active {
            self.active_revision += 1;
        }
        self.active_set = active;
        self.refresh_active_clock(tick);
    }

    pub(crate) fn set_block_only_chunks(&mut self, chunks: HashSet<ChunkPos>) {
        if self.block_only != chunks {
            self.active_revision += 1;
            self.block_only = chunks;
        }
    }

    /// Whether `pos` is in the stored entity-active set (the previous refresh).
    pub(crate) fn was_entity_active(&self, pos: ChunkPos) -> bool {
        self.active_set.contains(&pos)
    }

    /// All ticking demand (resident or not), without duplicates.
    pub fn active_positions(&self) -> impl Iterator<Item = ChunkPos> + '_ {
        self.active_set.iter().chain(&self.block_only).copied()
    }

    /// Parent resident-union input: chunks pinning eviction (dirty, absent,
    /// debt or inhabited images). Duplicates possible; the caller dedups.
    pub fn dirty_pins(&self) -> impl Iterator<Item = ChunkPos> + '_ {
        self.dirty
            .iter()
            .copied()
            .chain(self.dirty_absent.keys().copied())
            .chain(
                self.sim_debt
                    .iter()
                    .filter_map(|(pos, debt)| debt.dirty.then_some(*pos)),
            )
            .chain(
                self.inhabited_time
                    .iter()
                    .filter_map(|(pos, counter)| counter.dirty.then_some(*pos)),
            )
    }

    /// Reconcile resident/active transitions and advance `last_sim` at `tick`
    /// without taking a membership set. Parent's cached-basis fast path:
    /// stationary ticks skip the set rebuild and call this after ensure so
    /// newly admitted chunks with active demand activate in the same tick.
    /// [`Self::set_active_chunks`] stores then calls this same method.
    pub fn refresh_active_clock(&mut self, tick: u64) {
        // Input and chunk admission both refresh the clock after the initial
        // ticket pass. Only an unchanged demand AND residency make it a no-op.
        if self.sim_tick == tick && self.active_clock_revision == Some(self.active_revision) {
            return;
        }
        self.sim_tick = tick;
        self.record_clock_tick(tick);
        let held_ticks = self.sim_held_ticks;
        let held_before_tick = self.sim_held_before_tick;
        // Hot path: no per-tick allocation or sorting. Disjoint field borrows
        // cover activation, accrual and their storage revisions inline.
        // `debt_changes` order is normalized at WAL drain (`journal_debt`).
        let Self {
            chunks,
            sim_debt,
            active_set,
            dirty,
            debt_changes,
            activity_changes,
            revisions,
            next_revision,
            eviction_check,
            active_revision,
            ..
        } = self;
        // Deactivations first: freeze records leaving membership.
        for (pos, debt) in sim_debt.iter_mut() {
            if debt.active && (!active_set.contains(pos) || !chunks.contains_key(pos)) {
                debt.active = false;
                *active_revision += 1;
                debt.dirty = true;
                *next_revision += 1;
                revisions.insert(*pos, *next_revision);
                eviction_check.insert(*pos);
                dirty.insert(*pos);
                let image = crate::journal::SimDebtImage {
                    chunk: [pos.x, pos.z],
                    last_sim: debt.last_sim,
                    held_anchor: debt.held_anchor,
                    remaining: debt.remaining,
                    active: false,
                    tick,
                };
                activity_changes.insert(*pos, Some(image));
                debt_changes.insert(*pos, image);
            }
        }
        // Activations + live accrual over stored membership. Residency gates
        // activation: demand admitted later the same tick still consumes on
        // this call; demand that loses residency deactivates and freezes.
        for pos in active_set.iter() {
            let resident = chunks.contains_key(pos);
            if !resident {
                if let Some(record) = sim_debt.get_mut(pos) {
                    record.active = false;
                }
                continue;
            }
            let record = sim_debt.entry(*pos).or_insert(crate::debt::SimDebtRecord {
                last_sim: tick,
                held_anchor: Some(held_ticks),
                remaining: 0,
                dirty: false,
                active: false,
            });
            if record.active {
                if tick > record.last_sim {
                    record.last_sim = tick;
                    record.held_anchor = Some(held_ticks);
                }
                continue;
            }
            // Exclude both the activation tick and held ticks from the gap.
            let through = tick.saturating_sub(1);
            if through > record.last_sim {
                let native_gap = through - record.last_sim;
                let held_gap = held_before_tick
                    .checked_sub(record.held_anchor.unwrap_or(0))
                    .expect("simulation held prefix precedes dormant chunk anchor");
                let running_gap = native_gap
                    .checked_sub(held_gap)
                    .expect("simulation held gap exceeds dormant native gap");
                record.remaining = record.remaining.saturating_add(running_gap);
            }
            record.active = true;
            *active_revision += 1;
            record.last_sim = tick;
            record.held_anchor = Some(held_ticks);
            record.dirty = true;
            // Storage-only fence inline (never wire/published/hydration: this
            // is metadata authority, not client-visible content).
            *next_revision += 1;
            revisions.insert(*pos, *next_revision);
            eviction_check.insert(*pos);
            dirty.insert(*pos);
            let image = crate::journal::SimDebtImage {
                chunk: [pos.x, pos.z],
                last_sim: tick,
                held_anchor: record.held_anchor,
                remaining: record.remaining,
                active: true,
                tick,
            };
            activity_changes.insert(*pos, Some(image));
            debt_changes.insert(*pos, image);
        }
        // Level 32 runs block time live, not entity time. Do not later replay
        // those same ticks as whole-chunk catch-up when this chunk reaches 31.
        // These anchors are rebuilt from persisted ticket demand on recovery.
        for pos in &self.block_only {
            if !chunks.contains_key(pos) {
                continue;
            }
            let record = sim_debt.entry(*pos).or_insert(crate::debt::SimDebtRecord {
                last_sim: tick,
                held_anchor: Some(held_ticks),
                remaining: 0,
                dirty: false,
                active: false,
            });
            record.last_sim = tick;
            record.held_anchor = Some(held_ticks);
            record.remaining = 0;
        }
        self.active_clock_revision = Some(self.active_revision);
    }

    pub(crate) fn simulation_debt(&self, pos: ChunkPos) -> u64 {
        self.sim_debt.get(&pos).map_or(0, |debt| debt.remaining)
    }

    /// Resident-only worklist: dormant work never requests chunk admission.
    pub(crate) fn catch_up_chunks(&self) -> Vec<ChunkPos> {
        let mut chunks: Vec<_> = self
            .sim_debt
            .iter()
            .filter_map(|(&pos, debt)| {
                (debt.active && debt.remaining > 0 && self.chunks.contains_key(&pos)).then_some(pos)
            })
            .collect();
        chunks.sort_unstable_by_key(|pos| (pos.x, pos.z));
        chunks
    }

    /// Debt and effects are captured by the same tick WAL/checkpoint fence.
    pub(crate) fn consume_simulation_debt(&mut self, pos: ChunkPos, elapsed: u64) {
        let Some(debt) = self.sim_debt.get_mut(&pos) else {
            return;
        };
        debt.remaining = debt.remaining.saturating_sub(elapsed);
        debt.dirty = true;
        self.debt_changes.insert(
            pos,
            crate::journal::SimDebtImage {
                chunk: [pos.x, pos.z],
                last_sim: debt.last_sim,
                held_anchor: debt.held_anchor,
                remaining: debt.remaining,
                active: debt.active,
                tick: self.sim_tick,
            },
        );
        self.dirty.insert(pos);
        // Metadata must not request rehydration or invalidate client light.
        self.next_revision += 1;
        self.revisions.insert(pos, self.next_revision);
        self.eviction_check.insert(pos);
    }

    /// 001-f: an accepted external write invalidates old time, including an
    /// inactive interval not yet materialized as remaining debt.
    pub(crate) fn cancel_simulation_debt(&mut self, pos: ChunkPos) {
        let Some(debt) = self.sim_debt.get_mut(&pos) else {
            return;
        };
        if debt.remaining == 0 && (debt.active || debt.last_sim >= self.sim_tick) {
            return;
        }
        debt.last_sim = self.sim_tick;
        debt.held_anchor = Some(self.sim_held_ticks);
        self.consume_simulation_debt(pos, u64::MAX);
    }

    /// Retire acknowledged empty queue coverage only when no old native image
    /// can still become resident. Worker tickets and bounded recent-cache
    /// copies may predate the checkpoint commit even after content is clean.
    pub(crate) fn unloaded_clean(&self, x: i32, z: i32) -> bool {
        let pos = ChunkPos { x, z };
        !self.chunks.contains_key(&pos)
            && !self.failed.contains_key(&pos)
            && !self.in_flight.contains_key(&pos)
            && !self.recent.chunks.contains_key(&pos)
            && !self.dirty.contains(&pos)
            && !self.dirty_absent.contains_key(&pos)
            && !self
                .overlay
                .keys()
                .any(|(bx, _, bz)| bx.div_euclid(16) == x && bz.div_euclid(16) == z)
    }
}
