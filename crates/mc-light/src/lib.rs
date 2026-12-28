//! Tick-owned lighting, using the shared vanilla oracle and removal/addition BFS.
//!
//! Workers bake isolated chunks; admission reconciles their boundaries and only
//! propagates changed cells. Block edits use the cached 3x3 removal/addition BFS.
//! Baked arrays live in the authoritative chunks, so snapshots and Anvil writes
//! see the same light. WAL block post-images reproduce derived light on replay.

use std::borrow::Cow;
use std::cell::OnceCell;
use std::collections::VecDeque;
use std::sync::Arc;

use mc_data::block_light::BlockLightTable;
use mc_world::light::{
    ChunkLight, LightCache, LightWorkspace, apply_block_change_to_light, compute_chunk_light_in,
    compute_light_tile_in,
};
use mc_world::{BlockStateId, Chunk, ChunkPos};
use rustc_hash::{FxHashMap, FxHashSet};

pub struct LightEngine {
    table: Arc<BlockLightTable>,
    cache: LightCache,
    workspace: LightWorkspace,
    admission_queue: VecDeque<usize>,
    admission_removal: VecDeque<(usize, u8, u8)>,
    admission_queued: Vec<u8>,
    /// Cached removal targets and their newly opened faces (-X,+X,-Z,+Z).
    /// Diagonals have no direct face but may receive the propagation wave.
    dirty_seams: FxHashMap<ChunkPos, u8>,
    #[cfg(test)]
    admission_seed_cells: usize,
    #[cfg(test)]
    admission_seed_face_checks: usize,
    #[cfg(any(test, feature = "light-counters"))]
    pub full_recomputes: usize,
}

impl LightEngine {
    pub fn new(table: Arc<BlockLightTable>) -> Self {
        Self {
            table,
            cache: LightCache::new(),
            workspace: LightWorkspace::new(),
            admission_queue: VecDeque::new(),
            admission_removal: VecDeque::new(),
            admission_queued: Vec::new(),
            dirty_seams: FxHashMap::default(),
            #[cfg(test)]
            admission_seed_cells: 0,
            #[cfg(test)]
            admission_seed_face_checks: 0,
            #[cfg(any(test, feature = "light-counters"))]
            full_recomputes: 0,
        }
    }
    /// Registry-owned oracle handle behind this engine.
    #[cfg(any(test, feature = "light-counters"))]
    #[must_use]
    pub fn table(&self) -> &Arc<BlockLightTable> {
        &self.table
    }

    pub fn remove(&mut self, pos: ChunkPos) {
        self.cache.remove(pos);
        self.dirty_seams.remove(&pos);
        // Eviction leaves adjacent baked/cache interiors valid, but their
        // seams may still contain the removed chunk's influence. Keep only
        // currently cached residents dirty: this set is bounded by the cache,
        // not by all positions visited during world traversal. Do not discard
        // their light: edit() requires those existing cache entries.
        for dz in -1..=1 {
            for dx in -1..=1 {
                let neighbour = ChunkPos {
                    x: pos.x + dx,
                    z: pos.z + dz,
                };
                if self.cache.contains(neighbour) {
                    *self.dirty_seams.entry(neighbour).or_default() |= match (dx, dz) {
                        (1, 0) => 1,
                        (-1, 0) => 2,
                        (0, 1) => 4,
                        (0, -1) => 8,
                        _ => 0,
                    };
                }
            }
        }
    }

    /// Reconcile each affected resident chunk once, regardless of batch order.
    /// An empty batch closes pending removals without admitting any columns.
    pub fn admit(
        &mut self,
        chunks: &FxHashMap<ChunkPos, Arc<Chunk>>,
        loaded: &[ChunkPos],
    ) -> Vec<(ChunkPos, ChunkLight)> {
        let eviction = loaded.is_empty();
        let mut targets = if eviction {
            // remove() already collected exactly the surviving cached 3x3
            // neighbours. Expanding *those* again would publish the halo.
            std::mem::take(&mut self.dirty_seams)
        } else {
            admission_targets(chunks, loaded)
        };
        let Some(first) = targets.keys().next() else {
            return Vec::new();
        };
        let geometry = chunks[first].geometry();
        let sky = if chunks[first].has_skylight { 15_u8 } else { 0 };
        let layout = AdmissionLayout::new(geometry.height() as usize);

        // The 2026-10-15 profile attributed 9.46% of sampled cycles to full
        // admission recomputes: each target decoded and flooded another 3x3.
        // Seed changed seams and any interior faces with superseded light
        // rules in saved layers. As in mc-world's incremental edit
        // solver, invalidate dependent light using its previous level, then
        // refill from surviving sources with strict improvements. Counting a
        // decrease down level by level repeatedly walks the same interior.
        //
        // Correctness fence: lateral/indirect propagation always costs >=1;
        // sky=15 therefore identifies an intrinsic vertical-column source.
        // Complete producer/native arrays describe their final block image;
        // workers bake omitted layers. The one-chunk halo holds the full oracle
        // neighbourhood; anything beyond it is >=17 steps from a target and
        // cannot affect a channel capped at 15. Missing chunks must transmit
        // block light through air, including paths around a diagonal corner.
        let mut context = FxHashSet::default();
        for centre in targets.keys() {
            for dz in -1..=1 {
                for dx in -1..=1 {
                    context.insert(ChunkPos {
                        x: centre.x + dx,
                        z: centre.z + dz,
                    });
                }
            }
        }
        let mut positions: Vec<_> = context.into_iter().collect();
        positions.sort_unstable_by_key(|pos| (pos.x, pos.z));
        let indices: FxHashMap<_, _> = positions
            .iter()
            .enumerate()
            .map(|(index, pos)| (*pos, index))
            .collect();
        let mut slots = Vec::with_capacity(positions.len());
        // Missing columns have identical intrinsic sky and no emission.
        // Materialize a private layer pair only on actual block ingress.
        let air = OnceCell::new();
        for pos in &positions {
            let chunk = chunks.get(pos).map(Arc::as_ref);
            let seed = loaded.contains(pos)
                || (chunk.is_some()
                    && (!self.cache.contains(*pos) || self.dirty_seams.contains_key(pos)));
            let light = if let Some(chunk) = chunk {
                assert_eq!(
                    chunk.geometry(),
                    geometry,
                    "lighting neighbourhood chunks must share geometry",
                );
                assert_eq!(
                    chunk.has_skylight,
                    sky != 0,
                    "lighting neighbourhood chunks must share skylight policy"
                );
                if let Some(light) = self.cache.get(*pos) {
                    Cow::Borrowed(light)
                } else if has_complete_light(chunk)
                    && let Some(light) = ChunkLight::from_chunk(chunk)
                {
                    Cow::Owned(light)
                } else {
                    // Raw test/checkpoint insertions may bypass workers.
                    // Never rebake a complete prepared chunk on the tick.
                    #[cfg(any(test, feature = "light-counters"))]
                    {
                        self.full_recomputes += 1;
                    }
                    Cow::Owned(compute_chunk_light_in(
                        &mut self.workspace,
                        [[None; 3], [None, Some(chunk), None], [None; 3]],
                        &self.table,
                    ))
                }
            } else {
                Cow::Borrowed(air.get_or_init(|| ChunkLight::filled_for_geometry(sky, 0, geometry)))
            };
            slots.push(AdmissionSlot {
                outside_sky: sky,
                chunk,
                seed,
                exposed: if eviction {
                    targets.get(pos).copied().unwrap_or_default()
                } else {
                    0
                },
                light,
                adjacent: [(-1, 0), (1, 0), (0, -1), (0, 1)].map(|(dx, dz)| {
                    indices
                        .get(&ChunkPos {
                            x: pos.x + dx,
                            z: pos.z + dz,
                        })
                        .copied()
                }),
            });
        }

        seed_admission(
            &slots,
            layout,
            &self.table,
            &mut self.admission_queue,
            &mut self.admission_queued,
        );
        #[cfg(test)]
        {
            self.admission_seed_cells = self.admission_queue.len();
            self.admission_seed_face_checks = 0;
        }
        self.admission_removal.clear();
        // Classify the original seam residuals before draining either wave.
        // Examine both directions during the same six reads. A seed that
        // cannot improve any peer need not visit them all again for refill:
        // every subsequent decrease schedules surviving neighbours, and
        // every improvement schedules the receiver. Appended peers go
        // behind the original seeds and are not classified a second time.
        for _ in 0..self.admission_queue.len() {
            let cell = self.admission_queue.pop_front().unwrap();
            let old = admission_light(&slots, cell, layout);
            // No incoming face can exceed a full emitter. Keep it as a
            // source for the refill; do not infer emission from saved light.
            if sky == 0
                && old.1 == 15
                && admission_block(&slots, cell, layout).and_then(|id| self.table.emission(id.0))
                    == Some(15)
            {
                self.admission_queue.push_back(cell);
                continue;
            }
            let peers = admission_neighbours(&slots, cell, layout);
            let mut spreads = false;
            // A level of one never survives the receiving cost. Intrinsic
            // sky already wins regardless of the incoming faces.
            let mut strongest = (if old.0 == 15 { 15_u8 } else { 1 }, 1_u8);
            for (direction, peer) in peers.iter().enumerate() {
                if let Some(peer) = peer {
                    let light = admission_light(&slots, *peer, layout);
                    if !spreads && (old.0 > light.0 + 1 || old.1 > light.1 + 1) {
                        let cost =
                            admission_cost(admission_block(&slots, *peer, layout), &self.table);
                        spreads = old.0.saturating_sub(cost) > light.0
                            || old.1.saturating_sub(cost) > light.1;
                    }
                    // A dominated peer cannot change either maximum, whatever
                    // its material. Avoid its block and face-occlusion reads.
                    if light.0 <= strongest.0 && light.1 <= strongest.1 {
                        continue;
                    }
                    #[cfg(test)]
                    {
                        self.admission_seed_face_checks += 1;
                    }
                    if admission_face_blocked(
                        admission_block(&slots, cell, layout),
                        admission_block(&slots, *peer, layout),
                        direction,
                        &self.table,
                    ) {
                        continue;
                    }
                    strongest.0 = strongest.0.max(light.0);
                    strongest.1 = strongest.1.max(light.1);
                } else if direction < 4 && sky != 0 {
                    strongest.0 = sky;
                }
            }
            if spreads {
                self.admission_queue.push_back(cell);
            } else {
                self.admission_queued[cell / 8] &= !(1 << (cell % 8));
            }
            if old.1 == 0 && strongest.1 <= 1 && (old.0 == 15 || (old.0 == 0 && strongest.0 <= 1)) {
                continue;
            }
            let (cost, emission) = admission_material(&slots, cell, layout, &self.table);
            let desired = (
                if old.0 == 15 {
                    15
                } else {
                    strongest.0.saturating_sub(cost)
                },
                emission.max(strongest.1.saturating_sub(cost)),
            );
            if desired == old {
                continue;
            }
            let sky_source = if old.0 == 15 {
                15
            } else if peers[..4].contains(&None) {
                sky.saturating_sub(cost)
            } else {
                0
            };
            // An increasing residual can also mask a lost old source: dirty
            // halo light is scratch-only, so adjacent cached arrays need not
            // share the same old gradient. Invalidate either residual before
            // removal; a genuinely stronger surviving peer refills it later.
            let next = (
                if desired.0 != old.0 {
                    sky_source
                } else {
                    old.0
                },
                if desired.1 != old.1 { emission } else { old.1 },
            );
            set_admission_light(&mut slots, cell, layout, old, next);
            if !spreads && (next.0 > old.0 || next.1 > old.1) {
                enqueue_admission(&mut self.admission_queue, &mut self.admission_queued, cell);
            }
            let removed = (
                if next.0 < old.0 { old.0 } else { 0 },
                if next.1 < old.1 { old.1 } else { 0 },
            );
            if removed != (0, 0) {
                self.admission_removal
                    .push_back((cell, removed.0, removed.1));
            } else {
                // Removal queues surviving suppliers itself. Only a pure
                // increase needs its peers scheduled here.
                for peer in peers.into_iter().flatten() {
                    enqueue_admission(&mut self.admission_queue, &mut self.admission_queued, peer);
                }
            }
        }

        while let Some((cell, sky_previous, block_previous)) = self.admission_removal.pop_front() {
            for peer in admission_neighbours(&slots, cell, layout)
                .into_iter()
                .flatten()
            {
                let old = admission_light(&slots, peer, layout);
                // Values at least as strong cannot depend on this source:
                // propagation always pays a positive receiving cost.
                let sky_candidate = old.0 > 0 && old.0 < sky_previous;
                let block_candidate = old.1 > 0 && old.1 < block_previous;
                let mut next = old;
                if sky_candidate || block_candidate {
                    let (cost, emission) = admission_material(&slots, peer, layout, &self.table);
                    if sky_candidate && old.0 == sky_previous.saturating_sub(cost) {
                        // An omitted outer horizontal neighbour is still open
                        // sky. Preserve that boundary source during removal;
                        // virtual air inside the context has intrinsic sky=15.
                        next.0 = if admission_neighbours(&slots, peer, layout)[..4].contains(&None)
                        {
                            sky.saturating_sub(cost)
                        } else {
                            0
                        };
                    }
                    if block_candidate && old.1 == block_previous.saturating_sub(cost) {
                        next.1 = emission;
                    }
                    set_admission_light(&mut slots, peer, layout, old, next);
                    let removed = (
                        if next.0 < old.0 { old.0 } else { 0 },
                        if next.1 < old.1 { old.1 } else { 0 },
                    );
                    if removed != (0, 0) {
                        self.admission_removal
                            .push_back((peer, removed.0, removed.1));
                    }
                }
                // Only surviving sources can refill a cleared cell. A later
                // improvement will queue its receiver when it actually arrives.
                if next.0 > 1 || next.1 > 1 {
                    enqueue_admission(&mut self.admission_queue, &mut self.admission_queued, peer);
                }
            }
        }

        // Addition only transports surviving light. Check the actual
        // post-removal layers, including halo and virtual air, not just the
        // loaded column: any nonzero block channel needs the two-channel FIFO.
        if sky != 0
            && !self.admission_queue.is_empty()
            && slots.iter().all(|slot| {
                (0..geometry.section_count()).all(|i| {
                    slot.light
                        .block
                        .section(i)
                        .is_some_and(|layer| layer.is_zero())
                })
            })
        {
            Self::refill_sky(
                &mut self.admission_queue,
                &mut self.admission_queued,
                &mut slots,
                layout,
                &self.table,
            );
        } else {
            while let Some(cell) = self.admission_queue.pop_front() {
                self.admission_queued[cell / 8] &= !(1 << (cell % 8));
                let current = admission_light(&slots, cell, layout);
                if current.0 > 1 || current.1 > 1 {
                    spread_admission(&mut slots, cell, layout, current, &self.table, |peer, _| {
                        enqueue_admission(
                            &mut self.admission_queue,
                            &mut self.admission_queued,
                            peer,
                        );
                    });
                }
            }
        }
        // Halo corrections are scratch only. Preserve admission's original
        // resident-target boundary, including authoritative arrays/revisions.
        let mut updates = Vec::with_capacity(if eviction { 0 } else { targets.len() });
        for (pos, slot) in positions.into_iter().zip(slots) {
            if !targets.contains_key(&pos) {
                continue;
            }
            if eviction && self.cache.get(pos) == Some(slot.light.as_ref()) {
                continue;
            }
            updates.push((pos, slot.light.into_owned()));
        }
        // All halo borrows have ended. Commit in the original sorted order.
        for (pos, light) in &updates {
            if !eviction {
                self.dirty_seams.remove(pos);
            }
            self.cache.insert(*pos, light.clone());
        }
        if eviction {
            targets.clear();
            self.dirty_seams = targets;
        }
        updates
    }

    fn refill_sky(
        queue: &mut VecDeque<usize>,
        queued: &mut [u8],
        slots: &mut [AdmissionSlot<'_>],
        layout: AdmissionLayout,
        table: &BlockLightTable,
    ) {
        // Every receiving cost is positive. Process levels 15..2 in order:
        // improvements can only enter strictly lower, still-pending levels.
        // Release this scratch at the fence rather than pinning a bulk peak.
        let mut buckets: [Vec<usize>; 14] = std::array::from_fn(|_| Vec::new());
        while let Some(cell) = queue.pop_front() {
            queued[cell / 8] &= !(1 << (cell % 8));
            let level = admission_channels(slots, cell, layout, (true, false)).0;
            if level > 1 {
                buckets[usize::from(level - 2)].push(cell);
            }
        }
        for level in (2..=15_u8).rev() {
            while let Some(cell) = buckets[usize::from(level - 2)].pop() {
                if admission_channels(slots, cell, layout, (true, false)).0 != level {
                    continue; // Already processed at a stronger level.
                }
                spread_admission(slots, cell, layout, (level, 0), table, |peer, next| {
                    // Do not deduplicate against a pending weaker entry.
                    if next > 1 {
                        buckets[usize::from(next - 2)].push(peer);
                    }
                });
            }
        }
    }

    /// Solve a joined startup batch directly; never called by tick admission.
    pub fn admit_blocking(
        &mut self,
        chunks: &FxHashMap<ChunkPos, Arc<Chunk>>,
        loaded: &[ChunkPos],
    ) -> Vec<(ChunkPos, ChunkLight)> {
        // Join the pure solves, never the publications. Preserve the original
        // targets' iteration order for installation, cache and revisions.
        let targets = admission_targets(chunks, loaded);
        let mut updates = Vec::with_capacity(targets.len());
        let mut pending = FxHashMap::default();
        // Anchor to this batch rather than a global even origin: a pair
        // spanning -1..0 must share a tile just like one spanning 0..1.
        let (x0, z0) = targets
            .keys()
            .fold((i32::MAX, i32::MAX), |(x, z), p| (x.min(p.x), z.min(p.z)));
        for &pos in targets.keys() {
            let light = pending.remove(&pos).unwrap_or_else(|| {
                let x = pos.x - (pos.x.abs_diff(x0) % 2) as i32;
                let z = pos.z - (pos.z.abs_diff(z0) % 2) as i32;
                let positions: [_; 4] = std::array::from_fn(|i| ChunkPos {
                    x: x + (i % 2) as i32,
                    z: z + (i / 2) as i32,
                });
                let mask = positions.map(|p| targets.contains_key(&p));
                if mask.iter().filter(|&&active| active).count() == 1 {
                    return compute_chunk_light_in(
                        &mut self.workspace,
                        neighbours(chunks, pos),
                        &self.table,
                    );
                }
                let tile = std::array::from_fn(|dz| {
                    std::array::from_fn(|dx| {
                        chunks
                            .get(&ChunkPos {
                                x: x.checked_add(dx as i32 - 1)?,
                                z: z.checked_add(dz as i32 - 1)?,
                            })
                            .map(Arc::as_ref)
                    })
                });
                let mut solved =
                    compute_light_tile_in(&mut self.workspace, tile, mask, &self.table);
                let index = ((pos.z - z) * 2 + (pos.x - x)) as usize;
                let current = solved[index].take().unwrap();
                for (peer, light) in positions.into_iter().zip(solved) {
                    if let Some(light) = light {
                        pending.insert(peer, light);
                    }
                }
                current
            });
            #[cfg(any(test, feature = "light-counters"))]
            {
                self.full_recomputes += 1;
            }
            self.cache.insert(pos, light.clone());
            self.dirty_seams.remove(&pos);
            updates.push((pos, light));
        }
        updates
    }

    pub fn edit(
        &mut self,
        chunks: &FxHashMap<ChunkPos, Arc<Chunk>>,
        pos: (i32, i32, i32),
        previous: BlockStateId,
        next: BlockStateId,
    ) -> Vec<(ChunkPos, ChunkLight)> {
        let centre = ChunkPos {
            x: pos.0.div_euclid(16),
            z: pos.2.div_euclid(16),
        };
        let repair = !self.dirty_seams.is_empty()
            && (-1..=1).any(|dz| {
                (-1..=1).any(|dx| {
                    self.dirty_seams.contains_key(&ChunkPos {
                        x: centre.x + dx,
                        z: centre.z + dz,
                    })
                })
            });
        if self.table.emission(previous.0) == self.table.emission(next.0)
            && self.table.opacity(previous.0) == self.table.opacity(next.0)
            && self.table.propagates_sky(previous.0) == self.table.propagates_sky(next.0)
            && self.table.faces(previous.0) == self.table.faces(next.0)
        {
            return if repair {
                self.admit(chunks, &[centre])
            } else {
                Vec::new()
            };
        }
        let refs = neighbours(chunks, centre);
        let touched = apply_block_change_to_light(
            &mut self.cache,
            &refs,
            &self.table,
            centre,
            pos.0.rem_euclid(16) as u8,
            pos.1,
            pos.2.rem_euclid(16) as u8,
            previous,
            next,
        );
        if repair {
            // No arrival is required between eviction and an edit. Reconcile
            // the post-edit arrays before publishing that same 3×3 window.
            return self.admit(chunks, &[centre]);
        }
        touched
            .into_iter()
            .filter_map(|pos| self.cache.get(pos).cloned().map(|light| (pos, light)))
            .collect()
    }
}

fn admission_targets(
    chunks: &FxHashMap<ChunkPos, Arc<Chunk>>,
    loaded: &[ChunkPos],
) -> FxHashMap<ChunkPos, u8> {
    let mut targets = FxHashMap::default();
    for centre in loaded {
        for dz in -1..=1 {
            for dx in -1..=1 {
                let pos = ChunkPos {
                    x: centre.x + dx,
                    z: centre.z + dz,
                };
                if chunks.contains_key(&pos) {
                    targets.insert(pos, 0);
                }
            }
        }
    }
    targets
}

struct AdmissionSlot<'a> {
    chunk: Option<&'a Chunk>,
    light: Cow<'a, ChunkLight>,
    seed: bool,
    exposed: u8,
    outside_sky: u8,
    adjacent: [Option<usize>; 4],
}

// Both waves repeatedly decode each neighbour. Pack the slot above the
// local y/z/x bits instead of dividing by a variable (often 384*256).
// Only queue marks use the padded stride; light arrays and bounds stay exact.
#[derive(Clone, Copy)]
struct AdmissionLayout {
    height: usize,
    shift: u32,
}

impl AdmissionLayout {
    fn new(height: usize) -> Self {
        Self {
            height,
            shift: (height * 256).next_power_of_two().trailing_zeros(),
        }
    }

    fn slot(self, cell: usize) -> usize {
        cell >> self.shift
    }

    fn local(self, cell: usize) -> usize {
        cell & ((1 << self.shift) - 1)
    }

    fn base(self, slot: usize) -> usize {
        slot << self.shift
    }
}

fn admission_light(slots: &[AdmissionSlot<'_>], cell: usize, layout: AdmissionLayout) -> (u8, u8) {
    admission_channels(slots, cell, layout, (true, true))
}

#[inline]
fn admission_channels(
    slots: &[AdmissionSlot<'_>],
    cell: usize,
    layout: AdmissionLayout,
    (sky, block): (bool, bool),
) -> (u8, u8) {
    let slot = &slots[layout.slot(cell)];
    let local = layout.local(cell);
    let (x, y, z) = (local % 16, local / 256, local / 16 % 16);
    (
        if sky && slot.outside_sky != 0 {
            slot.light.sky.get(x, y, z)
        } else {
            0
        },
        if block {
            slot.light.block.get(x, y, z)
        } else {
            0
        },
    )
}

fn set_admission_light(
    slots: &mut [AdmissionSlot<'_>],
    cell: usize,
    layout: AdmissionLayout,
    old: (u8, u8),
    next: (u8, u8),
) {
    if old == next {
        return;
    }
    let light = slots[layout.slot(cell)].light.to_mut();
    let local = layout.local(cell);
    let (x, y, z) = (local % 16, local / 256, local / 16 % 16);
    if next.0 != old.0 {
        light.sky.set(x, y, z, next.0);
    }
    if next.1 != old.1 {
        light.block.set(x, y, z, next.1);
    }
}

fn admission_block(
    slots: &[AdmissionSlot<'_>],
    cell: usize,
    layout: AdmissionLayout,
) -> Option<BlockStateId> {
    let chunk = slots[layout.slot(cell)].chunk?;
    let local = layout.local(cell);
    Some(chunk.sections[local / mc_world::SECTION_VOLUME].get(
        (local % 16) as u8,
        (local / 256 % 16) as u8,
        (local / 16 % 16) as u8,
    ))
}

fn admission_material(
    slots: &[AdmissionSlot<'_>],
    cell: usize,
    layout: AdmissionLayout,
    table: &BlockLightTable,
) -> (u8, u8) {
    let state = admission_block(slots, cell, layout);
    let emission = state.and_then(|s| table.emission(s.0)).unwrap_or(0);
    (admission_cost(state, table), emission)
}

fn admission_cost(state: Option<BlockStateId>, table: &BlockLightTable) -> u8 {
    state.and_then(|s| table.opacity(s.0)).unwrap_or(0).max(1)
}

fn admission_face_blocked(
    from: Option<BlockStateId>,
    to: Option<BlockStateId>,
    direction: usize,
    table: &BlockLightTable,
) -> bool {
    let axis = [0, 0, 2, 2, 1, 1][direction];
    table.face_occludes(
        from.unwrap_or(BlockStateId(0)).0,
        to.unwrap_or(BlockStateId(0)).0,
        axis,
        direction % 2 == 1,
    )
}

// Old saves can have a missing horizontal path into or out of a door. The
// normal admission classifier checks incoming light, and its addition wave
// also propagates from unchanged seeds. No second solver or whole-chunk bake.
fn seed_saved_faces(
    chunk: &Chunk,
    light: &ChunkLight,
    table: &BlockLightTable,
    mut seed: impl FnMut(usize),
) {
    let affected = |state: BlockStateId| table.recheck_on_admission(state.0);
    for (index, section) in chunk.sections.iter().enumerate() {
        let packed = section.palette().zip(section.indices());
        let candidate = match packed {
            Some((palette, _)) => palette.iter().copied().any(affected),
            None => affected(section.get(0, 0, 0)),
        };
        // A uniform dark or open section has no horizontal gradient inside
        // it, and the boundary pass already checks its external neighbours.
        if !candidate || admission_uniform_zero_block_section(light, index).is_some() {
            continue;
        }
        for cell in 0..mc_world::SECTION_VOLUME {
            if packed.is_none_or(|(palette, indices)| affected(palette[indices.get(cell) as usize]))
            {
                seed(index * mc_world::SECTION_VOLUME + cell);
            }
        }
    }
}

fn seed_admission(
    slots: &[AdmissionSlot<'_>],
    layout: AdmissionLayout,
    table: &BlockLightTable,
    queue: &mut VecDeque<usize>,
    queued: &mut Vec<u8>,
) {
    queue.clear();
    // One bit per address, cleared on pop. Grow only for a real seed.
    let bytes = layout.base(slots.len()) / 8;
    let mut seed = |cell| {
        if queued.len() < bytes {
            queued.resize(bytes, 0);
        }
        enqueue_admission(queue, queued, cell);
    };
    // Bulk recent returns sit inside the measured 107.17ms travel refresh:
    // .analysis/codex-logs/tick-perf/checkpoint-fixed-localization.json.
    // Certify whole section faces before expanding them into queued cells.
    // Matching zero-block sections with uniform sky=0 or intrinsic sky=15
    // have no initial seam residual. Sky=15 beside dark requires the dark
    // section to be entirely opaque/nonemitting, so neither side can change.
    // This skips INITIAL seeds only: the solver still propagates every actual
    // correction through all six neighbours, including these section faces.
    for (index, slot) in slots.iter().enumerate() {
        if slot.seed
            && let Some(chunk) = slot.chunk
        {
            seed_saved_faces(chunk, &slot.light, table, |local| {
                seed(layout.base(index) + local)
            });
        }
        for (face, peer) in slot.adjacent.iter().copied().enumerate() {
            // Virtual air is rebuilt with block=0, not retained from the
            // resident cache. Existing emitters must seed its incoming faces
            // too, or a cached diagonal emitter could disappear behind an
            // otherwise certified Open/Open newly loaded seam.
            let virtual_ingress =
                slot.chunk.is_some() && peer.is_some_and(|peer| slots[peer].chunk.is_none());
            if !slot.seed && !virtual_ingress {
                continue;
            }
            // Eviction only replaces real neighbours with virtual air. Their
            // exposed faces need both channels, but retained real/real pairs
            // and saved interiors have already been reconciled. Block ingress
            // from the wider halo still supplies paths through missing corners.
            let check_pair = slot.seed || slot.exposed & (1 << face) != 0;
            // Seed both sides once when a batch admits adjacent chunks.
            if peer.is_some_and(|peer| slots[peer].seed && peer < index) {
                continue;
            }
            for section in 0..layout.height / 16 {
                if !check_pair
                    && slot
                        .light
                        .block
                        .section(section)
                        .is_none_or(|light| light.is_zero())
                {
                    continue;
                }
                if check_pair
                    && admission_seam_equilibrated(
                        slot,
                        peer.map(|peer| &slots[peer]),
                        section,
                        table,
                    )
                {
                    continue;
                }
                for ly in section * 16..(section + 1) * 16 {
                    for edge in 0..16 {
                        let (x, z, peer_x, peer_z) = match face {
                            0 => (0, edge, 15, edge),
                            1 => (15, edge, 0, edge),
                            2 => (edge, 0, edge, 15),
                            _ => (edge, 15, edge, 0),
                        };
                        let level = slot.light.block.get(x, ly, z);
                        if level == 0 {
                            if !check_pair {
                                continue;
                            }
                            if admission_cell_equilibrated(
                                slot,
                                peer.map(|p| &slots[p]),
                                [x, ly, z],
                                [peer_x, peer_z],
                                table,
                            ) {
                                continue;
                            }
                        }
                        // A new chunk can close a path around a corner through
                        // virtual air. Recheck the resident receiver even at
                        // level one, which cannot illuminate its missing peer.
                        seed(layout.base(index) + ly * 256 + z * 16 + x);
                        if (check_pair || level > 1)
                            && let Some(peer) = peer
                        {
                            // A non-corner air peer has just one real neighbour.
                            // At level <= 1 it cannot receive block light yet.
                            // If its sky is needed the real residual or removal
                            // queues it; later block improvements also queue it.
                            // Corners can have a second, independent ingress.
                            if slots[peer].chunk.is_none()
                                && (slot.outside_sky == 0
                                    || (level <= 1 && edge != 0 && edge != 15))
                            {
                                continue;
                            }
                            seed(layout.base(peer) + ly * 256 + peer_z * 16 + peer_x);
                        }
                    }
                }
            }
        }
    }
}

// The section proof can fail for a single cave or an unused palette entry.
// Apply it to individual zero-block-light pairs before seeding both sides.
// A dark cell facing direct sky is fixed only if it cannot receive light;
// a shaded tunnel entrance must still relight when its neighbour changes.
fn admission_cell_equilibrated(
    left: &AdmissionSlot<'_>,
    right: Option<&AdmissionSlot<'_>>,
    [x, y, z]: [usize; 3],
    [px, pz]: [usize; 2],
    table: &BlockLightTable,
) -> bool {
    let sky = left.light.sky.get(x, y, z);
    let state = |slot: &AdmissionSlot<'_>, x: usize, z: usize| {
        slot.chunk
            .map(|chunk| chunk.sections[y / 16].get(x as u8, (y % 16) as u8, z as u8))
    };
    // A clear gallery mouth already at 14 has the strongest possible
    // indirect sky. Its missing neighbour supplies 15 permanently and has
    // no initial block light. Do not assume this of an arriving real wall,
    // a directional face, or an attenuator. Refill still crosses this pair.
    if sky == 14 && left.outside_sky != 0 && right.is_none_or(|p| p.chunk.is_none()) {
        return state(left, x, z).is_some_and(|s| {
            table.faces(s.0) == 0
                && table.opacity(s.0).unwrap_or(0) <= 1
                && table.emission(s.0).unwrap_or(0) == 0
        });
    }
    if !matches!(sky, 0 | 15) || right.is_some_and(|p| p.light.block.get(px, y, pz) != 0) {
        return false;
    }
    let across = right.map_or(left.outside_sky, |p| p.light.sky.get(px, y, pz));
    match (sky, across) {
        (0, 15) => state(left, x, z).is_some_and(|s| admission_opaque(s, table)),
        (15, 0) => right
            .and_then(|p| state(p, px, pz))
            .is_some_and(|s| admission_opaque(s, table)),
        _ => sky == across,
    }
}

fn admission_seam_equilibrated(
    left: &AdmissionSlot<'_>,
    right: Option<&AdmissionSlot<'_>>,
    section: usize,
    table: &BlockLightTable,
) -> bool {
    let Some(left_sky) = admission_uniform_zero_block_section(&left.light, section) else {
        return false;
    };
    let Some(right_sky) = right.map_or(Some(left.outside_sky), |slot| {
        admission_uniform_zero_block_section(&slot.light, section)
    }) else {
        return false;
    };
    if left_sky == right_sky {
        return true;
    }
    // The classifier returns only 0/15. A dark cached section need not be
    // opaque (e.g. previously enclosed water): zero light alone cannot prove
    // it stays dark when a missing-air neighbour starts supplying sky=15.
    if left_sky == 0 {
        admission_section_is_opaque(left, section, table)
    } else {
        right.is_some_and(|slot| admission_section_is_opaque(slot, section, table))
    }
}

fn admission_uniform_zero_block_section(light: &ChunkLight, section: usize) -> Option<u8> {
    if !light.block.section(section)?.is_zero() {
        return None;
    }
    let sky = light.sky.section(section)?;
    if sky.is_zero() {
        Some(0)
    } else if sky.shared_allocation().is_none() && sky.byte(0) == 0xff {
        Some(15)
    } else {
        None
    }
}

fn admission_opaque(state: BlockStateId, table: &BlockLightTable) -> bool {
    table.opacity(state.0) == Some(15) && table.emission(state.0).unwrap_or(0) == 0
}

fn admission_section_is_opaque(
    slot: &AdmissionSlot<'_>,
    section: usize,
    table: &BlockLightTable,
) -> bool {
    let Some(section) = slot.chunk.and_then(|chunk| chunk.sections.get(section)) else {
        return false;
    };
    if let Some(palette) = section.palette() {
        palette.iter().all(|&state| admission_opaque(state, table))
    } else {
        admission_opaque(section.get(0, 0, 0), table)
    }
}

#[inline]
fn spread_admission(
    slots: &mut [AdmissionSlot<'_>],
    cell: usize,
    layout: AdmissionLayout,
    current: (u8, u8),
    table: &BlockLightTable,
    mut schedule: impl FnMut(usize, u8),
) {
    let best = (current.0.saturating_sub(1), current.1.saturating_sub(1));
    for (direction, peer) in admission_neighbours(slots, cell, layout)
        .into_iter()
        .enumerate()
        .filter_map(|(direction, peer)| peer.map(|peer| (direction, peer)))
    {
        // A channel with a zero upper bound cannot improve any neighbour.
        // Its masked old and next values stay equal, so the setter never
        // touches the actual nibble even if the other channel changes.
        let old = admission_channels(slots, peer, layout, (best.0 != 0, best.1 != 0));
        if best.0 <= old.0 && best.1 <= old.1 {
            continue;
        }
        // Missing chunks have constant sky and no block sources. A
        // useful block path cannot cross opposite faces (15 steps
        // already extinguish it). Between points on the same or
        // adjacent faces a shortest air path stays on the perimeter,
        // via the shared corner if needed. Keep that full perimeter
        // at every height, including between two missing chunks.
        if slots[layout.slot(peer)].chunk.is_none()
            && !matches!(peer % 16, 0 | 15)
            && !matches!(peer / 16 % 16, 0 | 15)
        {
            continue;
        }
        let receiver = admission_block(slots, peer, layout);
        let cost = admission_cost(receiver, table);
        let next = (
            old.0.max(current.0.saturating_sub(cost)),
            old.1.max(current.1.saturating_sub(cost)),
        );
        if next == old
            || admission_face_blocked(
                admission_block(slots, cell, layout),
                receiver,
                direction,
                table,
            )
        {
            continue;
        }
        set_admission_light(slots, peer, layout, old, next);
        schedule(peer, next.0);
    }
}

fn enqueue_admission(queue: &mut VecDeque<usize>, queued: &mut [u8], cell: usize) {
    let mark = &mut queued[cell / 8];
    let bit = 1 << (cell % 8);
    if *mark & bit == 0 {
        *mark |= bit;
        queue.push_back(cell);
    }
}

fn admission_neighbours(
    slots: &[AdmissionSlot<'_>],
    cell: usize,
    layout: AdmissionLayout,
) -> [Option<usize>; 6] {
    let slot = &slots[layout.slot(cell)];
    let local = layout.local(cell);
    let (x, ly, z) = (local % 16, local / 256, local / 16 % 16);
    [
        if x > 0 {
            Some(cell - 1)
        } else {
            slot.adjacent[0].map(|index| layout.base(index) + local + 15)
        },
        if x < 15 {
            Some(cell + 1)
        } else {
            slot.adjacent[1].map(|index| layout.base(index) + local - 15)
        },
        if z > 0 {
            Some(cell - 16)
        } else {
            slot.adjacent[2].map(|index| layout.base(index) + local + 240)
        },
        if z < 15 {
            Some(cell + 16)
        } else {
            slot.adjacent[3].map(|index| layout.base(index) + local - 240)
        },
        (ly > 0).then(|| cell - 256),
        (ly + 1 < layout.height).then(|| cell + 256),
    ]
}

fn neighbours(
    chunks: &FxHashMap<ChunkPos, Arc<Chunk>>,
    centre: ChunkPos,
) -> [[Option<&Chunk>; 3]; 3] {
    std::array::from_fn(|dz| {
        std::array::from_fn(|dx| {
            chunks
                .get(&ChunkPos {
                    x: centre.x + dx as i32 - 1,
                    z: centre.z + dz as i32 - 1,
                })
                .map(Arc::as_ref)
        })
    })
}

fn has_complete_light(chunk: &Chunk) -> bool {
    chunk.section_lights.len() == chunk.geometry().section_count()
        && chunk
            .section_lights
            .iter()
            .all(|section| section.sky.is_some() && section.block.is_some())
}

/// Prepare omitted light off tick; complete arrays belong to the producer's
/// final block image and need no rebake (including prelit template/native loads).
/// Scratch is retained per producer thread, never allocated per chunk request.
pub fn bake_missing(chunk: &mut Chunk, table: &BlockLightTable) {
    if has_complete_light(chunk) {
        return;
    }
    thread_local! {
        static WORKSPACE: std::cell::RefCell<LightWorkspace> =
            std::cell::RefCell::new(LightWorkspace::new());
    }
    let light = WORKSPACE.with(|workspace| {
        compute_chunk_light_in(
            &mut workspace.borrow_mut(),
            [
                [None, None, None],
                [None, Some(&*chunk), None],
                [None, None, None],
            ],
            table,
        )
    });
    chunk.set_baked_light(&light);
}

/// Time/weather darkening affects gameplay, never the stored sky-light channel.
/// The 26.1.2 day timeline is the old periodic-spawn oracle's piecewise curve,
/// not the legacy celestial-angle cosine. Midnight sky brightness is four.
pub fn sky_darken(day_time: i64, rain_level: f32, thunder_level: f32) -> u8 {
    let tick = day_time.rem_euclid(24_000) as f32;
    let factor = if (133.0..=11_867.0).contains(&tick) {
        1.0
    } else if (11_867.0..13_670.0).contains(&tick) {
        daylight_lerp(tick, 11_867.0, 13_670.0, 1.0, 0.266_666_68)
    } else if (13_670.0..=22_330.0).contains(&tick) {
        0.266_666_68
    } else {
        let wrapped = if tick < 133.0 { tick + 24_000.0 } else { tick };
        daylight_lerp(wrapped, 22_330.0, 24_133.0, 0.266_666_68, 1.0)
    };
    let clear_darken = 15.0 - 15.0 * factor;
    let weather = (1.0 - rain_level * 5.0 / 16.0) * (1.0 - thunder_level * rain_level * 5.0 / 16.0);
    (11.0 - (11.0 - clear_darken) * weather) as u8
}

fn daylight_lerp(tick: f32, start: f32, end: f32, from: f32, to: f32) -> f32 {
    from + (to - from) * ((tick - start) / (end - start))
}

#[cfg(test)]
#[path = "light_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "light_top100_h10_tests.rs"]
mod top100_h10_tests;
