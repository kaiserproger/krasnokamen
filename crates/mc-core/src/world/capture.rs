//! Dirty-chunk capture for checkpoints and block-entity injection.

use super::*;

type ContainerRecord<'a> = (&'a (i32, i32, i32), &'a crate::journal::ReplayBlockEntity);

impl ChunkWorld {
    /// Retire only the old image. A replacement installed later in this tick
    /// must survive folding, and a cold base must be cleared before hydration.
    pub(super) fn discard_storage(chunk: &mut Arc<Chunk>, cell: mc_world::BlockPos) -> bool {
        if !(chunk.block_entities.contains_key(&cell)
            || chunk.hoppers.contains_key(&cell)
            || chunk.chests.contains_key(&cell)
            || chunk.furnaces.contains_key(&cell)
            || chunk.brewing_stands.contains_key(&cell))
        {
            return false;
        }
        let chunk = Arc::make_mut(chunk);
        chunk.block_entities.remove(&cell);
        chunk.hoppers.remove(&cell);
        chunk.chests.remove(&cell);
        chunk.furnaces.remove(&cell);
        chunk.brewing_stands.remove(&cell);
        true
    }

    pub(crate) fn same_storage_family(blocks: &BlockRegistry, from: u32, to: u32) -> bool {
        blocks
            .by_id(BlockStateId(from))
            .zip(blocks.by_id(BlockStateId(to)))
            .is_some_and(|(old, new)| {
                old.block.id == new.block.id
                    || crate::copper::same_family(&old.block.id, &new.block.id)
            })
    }

    // Hydrated inventories outlive residency. Retain just the block ID for
    // each such cell, never a second copy of its slots or of the whole chunk.
    pub(super) fn remember_cold_owners(
        &mut self,
        chunk: &Chunk,
        owners: &crate::redstone::custody::BlockEntities,
    ) {
        if owners.is_empty() {
            return;
        }
        let pos = chunk.pos;
        for (x, y, z) in owners.cells_in_chunk(pos) {
            if let Some(id) = chunk.get_block(x.rem_euclid(16) as u8, y, z.rem_euclid(16) as u8) {
                self.cold_owners
                    .entry(pos)
                    .or_default()
                    .insert(mc_world::BlockPos { x, y, z }, id.0);
            }
        }
    }

    // Startup only. A WAL inventory can be present without a block edit or
    // a resident column. Resolve its type once per column before the first
    // serial write. A damaged column stays quarantined with its WAL intact.
    pub(crate) fn restore_cold_owners(&mut self, owners: &crate::redstone::custody::BlockEntities) {
        if owners.is_empty() {
            return;
        }
        let columns: Vec<_> = self
            .dirty_absent
            .keys()
            .copied()
            .filter(|&pos| owners.cells_in_chunk(pos).next().is_some())
            .collect();
        for pos in columns {
            match self.source.load_unlit(pos) {
                Ok((chunk, _)) => self.remember_cold_owners(&chunk, owners),
                Err(error) => self.record_load_error(error),
            }
        }
    }

    // Admission may run between a serial write and the block phase. Never
    // hydrate storage from the old family into the new block in that window.
    pub(super) fn discard_overlaid_storage(&mut self, chunk: &mut Arc<Chunk>) {
        if self.overlay.is_empty() {
            return;
        }
        let mut retired = Vec::new();
        for &cell in chunk
            .chests
            .keys()
            .chain(chunk.furnaces.keys())
            .chain(chunk.hoppers.keys())
            .chain(chunk.brewing_stands.keys())
            .chain(chunk.block_entities.keys())
        {
            if let Some(&to) = self.overlay.get(&(cell.x, cell.y, cell.z))
                && let Some(from) = chunk.get_block(
                    cell.x.rem_euclid(16) as u8,
                    cell.y,
                    cell.z.rem_euclid(16) as u8,
                )
                && !Self::same_storage_family(&self.source.blocks, from.0, to)
            {
                retired.push(cell);
            }
        }
        for cell in retired {
            if Self::discard_storage(chunk, cell) {
                // Admission retires only the physical base. It can run after
                // the WAL cut, when a newer live inventory is already durable.
                self.dirty.insert(chunk.pos);
            }
        }
    }

    pub(crate) fn remove_container_storage(&mut self, cell: mc_world::BlockPos) -> bool {
        let pos = ChunkPos {
            x: cell.x.div_euclid(16),
            z: cell.z.div_euclid(16),
        };
        if !self.chunks.contains_key(&pos) {
            self.checkpoint_comparator_sources.insert(cell);
        }
        let opaque = if let Some(chunk) = self.chunks.get_mut(&pos) {
            let opaque = chunk.block_entities.contains_key(&cell);
            Self::discard_storage(chunk, cell);
            opaque
        } else {
            self.dirty_absent.entry(pos).or_default().insert(cell);
            false
        };
        self.mark_block_entity_dirty(cell);
        opaque
    }

    pub(crate) fn mark_checkpoint_comparator_source(&mut self, cell: mc_world::BlockPos) {
        self.checkpoint_comparator_sources.insert(cell);
    }

    /// Drain cells whose cold writes or storage changes can alter an adjacent
    /// comparator, so checkpoint preparation can settle them before freezing.
    pub(crate) fn take_checkpoint_comparator_sources(&mut self) -> Vec<mc_world::BlockPos> {
        let mut cells: Vec<_> = self.checkpoint_comparator_sources.drain().collect();
        cells.sort_unstable_by_key(|pos| (pos.x, pos.y, pos.z));
        cells
    }

    fn checkpoint_comparator_chunks(&self) -> Vec<ChunkPos> {
        let mut chunks = Vec::new();
        for cell in &self.checkpoint_comparator_sources {
            // A double-chest partner through a solid conductor puts the
            // comparator up to three cells from the changed storage cell.
            let min_x = cell.x.saturating_sub(3).div_euclid(16);
            let max_x = cell.x.saturating_add(3).div_euclid(16);
            let min_z = cell.z.saturating_sub(3).div_euclid(16);
            let max_z = cell.z.saturating_add(3).div_euclid(16);
            for x in min_x..=max_x {
                for z in min_z..=max_z {
                    chunks.push(ChunkPos { x, z });
                }
            }
        }
        chunks.sort_unstable_by_key(|pos| (pos.x, pos.z));
        chunks.dedup();
        chunks
    }

    /// Materialize every chunk that can hold a comparator affected by a cold
    /// source before hydration and settlement read those cells.
    pub(crate) fn materialize_checkpoint_comparator_chunks(&mut self) -> bool {
        let chunks = self.checkpoint_comparator_chunks();
        let mut ready = true;
        for pos in chunks {
            ready &= self.materialize(pos);
        }
        ready
    }

    /// Every comparator-relevant chunk must survive hydration before sources
    /// may be drained and settled.
    pub(crate) fn checkpoint_comparator_chunks_ready(&self) -> bool {
        self.checkpoint_comparator_chunks()
            .into_iter()
            .all(|pos| self.chunks.contains_key(&pos) && !self.failed.contains_key(&pos))
    }

    /// A cold chunk loaded for a pending block write can have unrelated stored
    /// inventories. Fold the write before hydration so a replaced container
    /// disappears, but surviving ones reach the same freeze as the edit.
    pub(crate) fn fold_checkpoint_blocks(&mut self) {
        // A removal may have retired the last live owner. Walk dirty chunk
        // keys, not just the surviving inventories. Admission drains each key.
        let cold: Vec<_> = self.dirty_absent.keys().copied().collect();
        for pos in cold {
            self.materialize(pos);
        }
        if self.source.native.is_none() || self.overlay.is_empty() {
            return;
        }
        // Block writes whose chunk is not resident (journal replay before the
        // chunk loaded, or a chunk still loading off-tick) live only in the
        // overlay. This checkpoint supersedes their journal records, so make
        // those chunks resident and fold the writes before encoding.
        let homeless: HashSet<ChunkPos> = self
            .overlay
            .keys()
            .map(|(x, _, z)| ChunkPos {
                x: x.div_euclid(16),
                z: z.div_euclid(16),
            })
            .filter(|pos| !self.chunks.contains_key(pos))
            .collect();
        for pos in homeless {
            self.materialize(pos);
        }
        self.fold_overlay();
    }

    /// List every quarantined chunk not yet in `known` and count its unsaved
    /// entries (pending block writes, block-entity records of this checkpoint,
    /// edited sections of a chunk that was resident). A chunk with none is
    /// skipped: its stored record stays untouched and the checkpoint proceeds.
    /// A chunk with some declines the checkpoint (the caller sets `load_error`),
    /// because committing the rest of the world while its edits stay unwritten
    /// could duplicate custody (an item taken from a chest of that chunk would
    /// exist in the player's inventory and, after restart, in the old chest).
    fn quarantine(
        &mut self,
        block_entities: &crate::core::CheckpointBlockEntities,
        known: &mut Vec<RefusedChunk>,
    ) {
        let mut fresh: Vec<ChunkPos> = self
            .failed
            .keys()
            .copied()
            .filter(|pos| !known.iter().any(|entry| entry.error.pos == *pos))
            .collect();
        fresh.sort_by_key(|pos| (pos.x, pos.z));
        for pos in fresh {
            let in_chunk = |x: i32, z: i32| {
                ChunkPos {
                    x: x.div_euclid(16),
                    z: z.div_euclid(16),
                } == pos
            };
            let writes = self
                .overlay
                .keys()
                .filter(|(x, _, z)| in_chunk(*x, *z))
                .count();
            let records = block_entities
                .keys()
                .filter(|(x, _, z)| in_chunk(*x, *z))
                .count();
            // Container edits and removals (their records are stale or gone, so
            // only the mark remembers them) and edited sections are custody.
            // Plain `dirty` also carries debt/light/inhabited bookkeeping and
            // is not counted.
            let edited = self.block_entity_dirty.contains(&pos)
                || self.dirty_sections.get(&pos).is_some_and(|mask| *mask != 0);
            known.push(RefusedChunk {
                error: self.failed[&pos].clone(),
                unsaved: writes + records + usize::from(edited),
                scheduled: 0,
            });
        }
    }

    /// Inject checkpoint block-entity storage into a chunk's typed maps
    /// (cleared first for this chunk's columns so removals persist).
    pub(super) fn inject_block_entities(
        chunk: &mut mc_world::Chunk,
        pos: ChunkPos,
        records: &[ContainerRecord<'_>],
        block_entities: &crate::core::CheckpointBlockEntities,
        registry: &BlockRegistry,
        #[cfg(all(test, debug_assertions))] work: &mut ContainerCaptureWork,
    ) {
        chunk.chests.retain(|block, chest| {
            !Self::in_chunk(*block, pos)
                || (chest.loot_table.is_some()
                    && !block_entities.contains_key(&(block.x, block.y, block.z)))
        });
        chunk
            .furnaces
            .retain(|block, _| !Self::in_chunk(*block, pos));
        chunk
            .hoppers
            .retain(|block, _| !Self::in_chunk(*block, pos));
        chunk
            .brewing_stands
            .retain(|block, _| !Self::in_chunk(*block, pos));
        for &((x, y, z), record) in records {
            #[cfg(all(test, debug_assertions))]
            {
                work.projected += 1;
            }
            let block = mc_world::BlockPos {
                x: *x,
                y: *y,
                z: *z,
            };
            // Native opaque owners (including three-slot shelves and nine-slot
            // crafters) must never be retyped according to inventory size.
            use mc_data::block_entity_kinds::BlockEntityKind;
            let kind = chunk
                .get_block(x.rem_euclid(16) as u8, *y, z.rem_euclid(16) as u8)
                .and_then(|id| registry.by_id(id))
                .and_then(|state| BlockEntityKind::for_block(state.block.id.path()));
            if matches!(
                kind,
                Some(
                    BlockEntityKind::Furnace
                        | BlockEntityKind::Smoker
                        | BlockEntityKind::BlastFurnace
                )
            ) {
                chunk.furnaces.insert(
                    block,
                    mc_world::FurnaceBlockEntity {
                        slots: Self::furnace_slots(&record.slots),
                        burn_remaining: record
                            .furnace
                            .as_ref()
                            .map(|furnace| furnace.lit_remaining as i16)
                            .unwrap_or(0),
                        burn_total: record
                            .furnace
                            .as_ref()
                            .map(|furnace| furnace.lit_total as i16)
                            .unwrap_or(0),
                        cook_progress: record
                            .furnace
                            .as_ref()
                            .map(|furnace| furnace.cook_progress as i16)
                            .unwrap_or(0),
                        cook_total: record
                            .furnace
                            .as_ref()
                            .map(|furnace| furnace.cook_total as i16)
                            .unwrap_or(200),
                        recipes_used: record
                            .furnace
                            .as_ref()
                            .map(|furnace| (*furnace.recipes_used).clone())
                            .unwrap_or_default(),
                    },
                );
            } else if matches!(
                kind,
                Some(
                    BlockEntityKind::Chest
                        | BlockEntityKind::TrappedChest
                        | BlockEntityKind::Barrel
                )
            ) {
                let mut slots: [mc_world::FurnaceSlot; 27] =
                    std::array::from_fn(|_| mc_world::FurnaceSlot::default());
                for (index, stack) in record.slots.iter().take(27).enumerate() {
                    slots[index] = mc_world::FurnaceSlot {
                        count: stack.count,
                        item_id: stack.item_id,
                        damage: stack.damage,
                        enchantments: stack.enchantments.clone(),
                        custom_name: stack.custom_name.as_deref().map(str::to_owned),
                        item_model: stack.item_model.clone(),
                        stew_effects: stack.stew_effects.clone(),
                        components: stack.components.clone(),
                    };
                }
                chunk.chests.insert(
                    block,
                    mc_world::ChestBlockEntity {
                        slots,
                        loot_table: None,
                        loot_seed: 0,
                    },
                );
            }
        }
    }

    pub(super) fn in_chunk(block: mc_world::BlockPos, chunk: ChunkPos) -> bool {
        block.x.div_euclid(16) == chunk.x && block.z.div_euclid(16) == chunk.z
    }

    pub(super) fn furnace_slots(slots: &[mc_data::ItemStack]) -> [mc_world::FurnaceSlot; 3] {
        let mut out: [mc_world::FurnaceSlot; 3] =
            std::array::from_fn(|_| mc_world::FurnaceSlot::default());
        for (index, stack) in slots.iter().take(3).enumerate() {
            out[index] = mc_world::FurnaceSlot {
                count: stack.count,
                item_id: stack.item_id,
                damage: stack.damage,
                enchantments: stack.enchantments.clone(),
                custom_name: stack.custom_name.as_deref().map(str::to_owned),
                item_model: stack.item_model.clone(),
                stew_effects: stack.stew_effects.clone(),
                components: stack.components.clone(),
            };
        }
        out
    }

    /// Capture the chunks a checkpoint must write, on the tick thread.
    /// Block-entity storage is injected into the chunks' typed maps first,
    /// so native chunks retain their full `block_entities`; pending absent
    /// chunks load-native-or-generate first so a container change is never
    /// lost to eviction. The capture shares the chunks by `Arc` (later
    /// edits copy on write) and leaves them dirty until [`Self::mark_flushed`].
    /// Absent inhabited/scheduler images are frozen metadata only; the journal
    /// reads their effective chunk and prepares derived light after the WAL gate.
    pub fn capture_dirty(
        &mut self,
        block_entities: &crate::core::CheckpointBlockEntities,
    ) -> ChunkCapture {
        let capture_start = std::time::Instant::now();
        // Quarantined chunks are never loaded or rewritten. One without unsaved
        // entries is skipped; one with some declines the checkpoint.
        let mut refused = Vec::new();
        self.quarantine(block_entities, &mut refused);
        let declined = refused
            .iter()
            .find(|chunk| chunk.unsaved > 0)
            .map(|chunk| chunk.error.clone());
        let mut capture = ChunkCapture {
            source: Arc::clone(&self.source),
            chunks: Vec::new(),
            deferred: HashMap::default(),
            load_error: declined,
            refused,
            generated_bases: false,
            #[cfg(all(test, debug_assertions))]
            container_work: ContainerCaptureWork::default(),
        };
        // Fold resident intervals only at checkpoint; absent images are frozen
        // below without loading or admitting their chunks. WAL stores boundaries.
        let inhabited: Vec<_> = self
            .inhabited_time
            .iter()
            .filter_map(|(pos, counter)| {
                (counter.dirty && !self.failed.contains_key(pos)).then_some(*pos)
            })
            .collect();
        for pos in inhabited {
            if let Some(chunk) = self.chunks.get_mut(&pos) {
                self.inhabited_time[&pos]
                    .image
                    .apply(Arc::make_mut(chunk), self.inhabited_tick);
            }
            let counter = self.inhabited_time.get_mut(&pos).unwrap();
            counter.dirty = false;
            self.dirty.insert(pos);
            self.bump_storage_revision(pos);
        }
        let inhabited_time = capture_start.elapsed();
        if capture.source.native.is_none() {
            return capture;
        }
        // Direct world flushes (without a live tick owner) also fold writes.
        self.fold_checkpoint_blocks();
        // Chunks that failed to load just now are quarantined too.
        self.quarantine(block_entities, &mut capture.refused);
        capture.load_error = capture.load_error.take().or_else(|| {
            capture
                .refused
                .iter()
                .find(|chunk| chunk.unsaved > 0)
                .map(|chunk| chunk.error.clone())
        });
        let materialize_time = capture_start.elapsed();
        // Changed debt rides the chunk checkpoint. Clean live anchors and
        // unchanged nonzero debt already ride the manifest; advancing live
        // time must not rewrite every active chunk on every save.
        // Projection is durable-only and never changes the wire revision.
        let debt: Vec<ChunkPos> = self
            .sim_debt
            .iter()
            .filter_map(|(pos, debt)| debt.dirty.then_some(*pos))
            .collect();
        for pos in debt {
            if self.failed.contains_key(&pos) {
                continue;
            }
            if !self.chunks.contains_key(&pos) {
                // Non-resident debt rides the deferred path (frozen image,
                // journal-thread application, revision-fenced ACK) — never
                // dropped pre-ACK.
                let (last_sim, held_anchor, remaining) = self
                    .sim_debt
                    .get(&pos)
                    .map(|debt| (debt.last_sim, debt.held_anchor, debt.remaining))
                    .expect("selected debt authority");
                self.dirty.insert(pos);
                self.bump_storage_revision(pos);
                if let Some(deferred) = self.defer_checkpoint_chunk(pos, &mut capture) {
                    deferred.debt = Some(crate::journal::SimDebtImage {
                        chunk: [pos.x, pos.z],
                        last_sim,
                        held_anchor,
                        remaining,
                        active: false,
                        tick: self.inhabited_tick,
                    });
                }
                continue;
            }
            if let Some(chunk) = self.chunks.get_mut(&pos) {
                let (last_sim, held_anchor, remaining) = self
                    .sim_debt
                    .get(&pos)
                    .map(|debt| (debt.last_sim, debt.held_anchor, debt.remaining))
                    .expect("selected debt authority");
                if let Err(error) =
                    crate::debt::project(Arc::make_mut(chunk), last_sim, remaining, held_anchor)
                {
                    capture.load_error = Some(ChunkLoadError {
                        dimension: self.source.dimension,
                        pos,
                        reason: error.to_string(),
                    });
                    self.dirty.insert(pos);
                    continue;
                }
                // Projection changes the stored image: keep the fence until ACK.
                self.dirty.insert(pos);
                self.bump_storage_revision(pos);
            }
            if let Some(debt) = self.sim_debt.get_mut(&pos) {
                debt.dirty = false;
            }
        }
        // Freeze one dimension-local index after materialization. Include every
        // live owner: a clean neighbour shares the dirty chunk's native image.
        // Buckets preserve the checkpoint BTreeMap's order without cloning slots.
        let mut by_chunk: HashMap<ChunkPos, Vec<ContainerRecord<'_>>> = HashMap::default();
        for (block, record) in block_entities {
            #[cfg(all(test, debug_assertions))]
            {
                capture.container_work.key_visits += 1;
            }
            by_chunk
                .entry(ChunkPos {
                    x: block.0.div_euclid(16),
                    z: block.2.div_euclid(16),
                })
                .or_default()
                .push((block, record));
        }
        let dirty: Vec<ChunkPos> = self.dirty.iter().copied().collect();
        for pos in dirty {
            if !self.chunks.contains_key(&pos) {
                if self.failed.contains_key(&pos) {
                    // Metadata of a quarantined chunk is not written.
                    self.dirty.remove(&pos);
                    continue;
                }
                if let Some(counter) = self.inhabited_time.get(&pos) {
                    let image = crate::journal::InhabitedTimeImage {
                        value: counter.image.value_at(self.inhabited_tick),
                        tick: self.inhabited_tick,
                        active: false,
                        ..counter.image
                    };
                    if let Some(deferred) = self.defer_checkpoint_chunk(pos, &mut capture) {
                        deferred.inhabited = Some(image);
                    }
                }
                continue;
            }
            let chunk = self.chunks.get_mut(&pos).unwrap();
            if let Some(counter) = self.inhabited_time.get(&pos)
                && chunk.inhabited_time() != counter.image.value_at(self.inhabited_tick)
            {
                counter
                    .image
                    .apply(Arc::make_mut(chunk), self.inhabited_tick);
            }
            // Typed inventory/progress projection is durable-only. It must
            // not invalidate a client's already delivered chunk image.
            let records = by_chunk.get(&pos).map_or(&[][..], Vec::as_slice);
            #[cfg(all(test, debug_assertions))]
            {
                capture.container_work.chunk_lookups += 1;
            }
            let has_block_entities =
                !chunk.chests.is_empty() || !chunk.furnaces.is_empty() || !records.is_empty();
            if has_block_entities {
                Self::inject_block_entities(
                    Arc::make_mut(chunk),
                    pos,
                    records,
                    block_entities,
                    &self.source.blocks,
                    #[cfg(all(test, debug_assertions))]
                    &mut capture.container_work,
                );
                self.bump_storage_revision(pos);
            }
            capture.chunks.push(self.captured_chunk(pos));
        }
        if std::env::var("MC_CORE_PHASE_LOG").is_ok() {
            eprintln!(
                "checkpoint chunks ms: inhabited={:.2} materialize={:.2} project={:.2} chunks={}",
                inhabited_time.as_secs_f64() * 1000.0,
                (materialize_time - inhabited_time).as_secs_f64() * 1000.0,
                (capture_start.elapsed() - materialize_time).as_secs_f64() * 1000.0,
                capture.chunks.len() + capture.deferred.len(),
            );
        }
        capture
    }

    /// A checkpoint wrote these `(position, revision)`s: chunks still at
    /// that revision are clean; newer edits stay dirty for the next one.
    pub fn mark_flushed(&mut self, written: &[(ChunkPos, u64)]) {
        for (pos, revision) in written {
            if self.revisions.get(pos) == Some(revision) {
                self.dirty.remove(pos);
                self.dirty_sections.remove(pos);
                self.block_entity_dirty.remove(pos);
                if let Some(debt) = self.sim_debt.get_mut(pos) {
                    debt.dirty = false;
                }
                self.eviction_check.insert(*pos);
            }
        }
    }

    /// Frozen image of a resident chunk for the next checkpoint. Edits after
    /// this call copy on write and bump the revision, so the ACK fence keeps
    /// them (and this mask's bits) for the next capture.
    pub(super) fn captured_chunk(&self, pos: ChunkPos) -> CapturedChunk {
        CapturedChunk {
            pos,
            revision: self.revisions.get(&pos).copied().unwrap_or(0),
            chunk: Arc::clone(&self.chunks[&pos]),
            dirty_sections: Some(self.dirty_sections.get(&pos).copied().unwrap_or(0)),
        }
    }

    /// Capture, write and acknowledge in one call (tests).
    #[cfg(test)]
    pub fn flush_dirty(
        &mut self,
        block_entities: &crate::core::CheckpointBlockEntities,
    ) -> Result<usize, CoreError> {
        let capture = self.capture_dirty(block_entities);
        let written = capture.write()?;
        self.mark_flushed(&written);
        Ok(written.len())
    }
}
