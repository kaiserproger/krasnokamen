//! The slot projection outlives a pass. Only changes of an actual contribution
//! invalidate a cell. Residency, player caps and biome potentials are live reads.
use super::{
    EntityId, EntityKind, EntitySlot, EntityStore, SpawnChunk, TickState, category_index,
    persistent,
};
use crate::registry::CoreRegistry;
use rayon::prelude::*;
use rustc_hash::{FxHashMap, FxHashSet};

type Cell = (i32, i32);

/// One bit per dense address. An arbitrary number of writes between two
/// spawn passes (including spawn_mobs off) still consumes a bounded mask.
#[derive(Debug, Default)]
pub(crate) struct ChangedSlots(Vec<u64>);

impl ChangedSlots {
    #[inline]
    pub(crate) fn mark(&mut self, slot: EntitySlot) {
        let index = slot.0 as usize;
        let word = index / 64;
        if self.0.len() <= word {
            self.0.resize(word + 1, 0);
        }
        self.0[word] |= 1 << (index % 64);
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Member {
    id: EntityId,
    cell: Cell,
    width: f64,
    category: Option<u8>,
}

#[derive(Debug, Default)]
pub(super) struct Population {
    slots: Vec<Option<Member>>,
    // Custom keys are distinct from their protocol aliases.
    classes: FxHashMap<u32, Option<(u8, bool)>>,
    charges: Vec<u64>,
    order: Vec<EntitySlot>,
    pub(super) coverage: Option<u64>,
    residency: Option<u64>,
}

fn classify(registry: &CoreRegistry, charged: &FxHashSet<&str>, key: u32) -> Option<(u8, bool)> {
    let b = registry.blueprint(key)?;
    Some((
        category_index(b.category)? as u8,
        charged.contains(b.name.as_str()),
    ))
}

fn bits(mut word: u64) -> impl Iterator<Item = usize> {
    std::iter::from_fn(move || {
        if word == 0 {
            return None;
        }
        let bit = word.trailing_zeros() as usize;
        word &= word - 1;
        Some(bit)
    })
}

impl SpawnChunk {
    fn reset(&mut self, resident: bool) {
        self.entities.clear();
        self.counts.fill(0);
        self.width = 0.0;
        self.resident = resident;
        self.active = false;
        self.refresh = false;
    }

    fn add_member(&mut self, member: Member) {
        self.active = true;
        self.entities.push(member.id);
        self.width = self.width.max(member.width);
        if self.resident
            && let Some(category) = member.category
        {
            self.counts[category as usize] += 1;
        }
    }
}

/// Collect only cells whose contribution changed. A rider's presence depends
/// on a different live row, so keep vehicles with claims subscribed.
fn project(
    entities: &EntityStore,
    classes: &FxHashMap<u32, Option<(u8, bool)>>,
    first: usize,
    slots: &mut [Option<Member>],
    dirty: &mut [u64],
    charges: &mut [u64],
    rebuild: bool,
) -> Vec<(Cell, Option<EntitySlot>)> {
    let mut cells = Vec::new();
    for (word, (changes, charged)) in dirty.iter_mut().zip(charges).enumerate() {
        if *changes == 0 {
            continue;
        }
        *charged &= !*changes;
        for bit in bits(std::mem::take(changes)) {
            let offset = word * 64 + bit;
            let index = first + offset;
            let slot = EntitySlot(index as u32);
            let body = entities.body(slot);
            let current = body.alive.then(|| {
                let pos = entities.chunk_of(slot);
                let mut category = None;
                if let EntityKind::Mob { type_id } = body.kind
                    && let Some((kind, cost)) = classes[&type_id]
                {
                    let row = entities.row(slot);
                    if !row.entity_life.mount.riders.is_empty() {
                        *changes |= 1 << bit;
                    }
                    if !persistent(entities, row) {
                        category = Some(kind);
                        if cost {
                            *charged |= 1 << bit;
                        }
                    }
                }
                Member {
                    id: body.id,
                    cell: (pos.x, pos.z),
                    width: body.half_width,
                    category,
                }
            });
            let previous = &mut slots[offset];
            if !rebuild && *previous != current {
                if let Some(old) = *previous {
                    cells.push((old.cell, None));
                }
                if let Some(new) = current
                    && previous.is_none_or(|old| old.cell != new.cell)
                {
                    cells.push((new.cell, Some(slot)));
                }
            }
            *previous = current;
        }
    }
    cells
}

pub(super) fn refresh(state: &mut TickState, min_parallel: usize, job_rows: usize) {
    let mut dirty = std::mem::take(&mut state.entities.census_changes);
    let entities = &state.entities;
    let n = entities.len();
    let words = n.div_ceil(64);
    state.spawn_census.dimension_charges.clear();
    let census = &mut state.spawn_census;
    let p = &mut census.population;
    let charged: FxHashSet<_> = state.registry.biome_spawns.charged_entities().collect();
    let rebuild = p.slots.is_empty();
    dirty.0.resize(words, 0);
    p.charges.resize(words, 0);
    // Rebind against the actual registry (including in-place edits), not
    // its address. Only a changed class invalidates existing members.
    for key in entities.mob_types() {
        let current = classify(&state.registry, &charged, key);
        if let Some(old) = p.classes.insert(key, current)
            && old != current
        {
            for slot in entities.mob_slots(key) {
                dirty.mark(slot);
            }
        }
    }
    if rebuild {
        dirty.0.fill(u64::MAX);
    }
    if !n.is_multiple_of(64) {
        let mask = (1u64 << (n % 64)) - 1;
        dirty.0[words - 1] &= mask;
        p.charges[words - 1] &= mask;
    }
    for old in p.slots.drain(n.min(p.slots.len())..).flatten() {
        let chunk = census.chunks.get_mut(&old.cell).unwrap();
        if !chunk.refresh {
            chunk.refresh = true;
            census.dirty_chunks.push(old.cell);
        }
    }
    p.slots.resize(n, None);
    let changed = dirty
        .0
        .iter()
        .map(|m| m.count_ones() as usize)
        .sum::<usize>();
    #[cfg(test)]
    super::audit_s12_tests::visit_rows(0, changed);
    let mut update = |cells: Vec<(Cell, Option<EntitySlot>)>| {
        for (cell, entering) in cells {
            let chunk = census.chunks.entry(cell).or_default();
            if !chunk.refresh {
                chunk.refresh = true;
                census.dirty_chunks.push(cell);
            }
            if let Some(slot) = entering {
                chunk.slots.push(slot);
                chunk.entering += 1;
            }
        }
    };
    if changed >= min_parallel && changed != 0 {
        let size = job_rows.div_ceil(64);
        let jobs: Vec<_> = p
            .slots
            .par_chunks_mut(size * 64)
            .zip(dirty.0.par_chunks_mut(size))
            .zip(p.charges.par_chunks_mut(size))
            .enumerate()
            .map(|(job, ((rows, bits), charges))| {
                project(
                    entities,
                    &p.classes,
                    job * size * 64,
                    rows,
                    bits,
                    charges,
                    rebuild,
                )
            })
            .collect();
        for cells in jobs {
            update(cells);
        }
    } else if changed != 0 {
        update(project(
            entities,
            &p.classes,
            0,
            &mut p.slots,
            &mut dirty.0,
            &mut p.charges,
            rebuild,
        ));
    }
    state.entities.census_changes = dirty;
    refresh_chunks(state, rebuild);
    // A charged body can move within its chunk, or the biome data can
    // change. Re-evaluate in original dense order, never in cell order.
    for i in 0..words {
        for bit in bits(state.spawn_census.population.charges[i]) {
            crate::dimensions::spawning::observe(state, EntitySlot((i * 64 + bit) as u32));
        }
    }
}

fn refresh_chunks(state: &mut TickState, rebuild: bool) {
    let revision = state.world.resident_revision();
    let census = &mut state.spawn_census;
    let p = &mut census.population;
    if rebuild {
        census.local_observers.clear();
        p.coverage = None;
        p.residency = Some(revision);
        census.dirty_chunks.clear();
        census.global.fill(0);
        census.max_half_width = 0.0;
        for chunk in census.chunks.values_mut() {
            chunk.reset(false);
            chunk.slots.clear();
            chunk.entering = 0;
        }
        for (index, &entry) in p.slots.iter().enumerate() {
            let Some(member) = entry else { continue };
            let cell = member.cell;
            let chunk = census.chunks.entry(cell).or_default();
            if !chunk.active {
                chunk.resident = state.world.has_chunk(cell.0, cell.1);
            }
            chunk.slots.push(EntitySlot(index as u32));
            chunk.add_member(member);
        }
        for chunk in census.chunks.values() {
            if !chunk.active {
                continue;
            }
            census.max_half_width = census.max_half_width.max(chunk.width);
            for (dst, src) in census.global.iter_mut().zip(chunk.counts) {
                *dst += src;
            }
        }
        census.prune_chunks = true;
        return;
    }
    let revision_changed = p.residency != Some(revision);
    p.residency = Some(revision);
    let mut changed = std::mem::take(&mut census.dirty_chunks);
    if revision_changed {
        for (&cell, chunk) in &mut census.chunks {
            let resident = state.world.has_chunk(cell.0, cell.1);
            if resident != chunk.resident && !chunk.refresh {
                chunk.refresh = true;
                changed.push(cell);
            }
        }
    }
    let mut deltas = 0;
    let mut prune = false;
    let mut recompute_max = false;
    for cell in changed {
        let Some(chunk) = census.chunks.get_mut(&cell) else {
            continue;
        };
        if !chunk.refresh {
            continue;
        }
        chunk.refresh = false;
        let resident = state.world.has_chunk(cell.0, cell.1);
        let old = chunk.counts;
        let old_width = chunk.width;
        chunk.reset(resident);
        p.merge(chunk, cell);
        // Count from the previous live cell, including immediate births.
        // After a whole window of deltas, rescan each observer instead.
        for (i, &previous) in old.iter().enumerate() {
            census.global[i] = census.global[i] - previous + chunk.counts[i];
        }
        if chunk.width > census.max_half_width {
            census.max_half_width = chunk.width;
        } else if old_width >= census.max_half_width && chunk.width < old_width {
            recompute_max = true;
        }
        if !chunk.active {
            prune = true;
        }
        if old != chunk.counts && !census.local_observers.is_empty() {
            deltas += 1;
            if deltas >= 17 * 17 {
                census.local_observers.clear();
                p.coverage = None;
            } else {
                for (&pos, totals) in census.local_observers.iter().zip(&mut census.local_counts) {
                    if super::local_in_range(pos, cell) {
                        for i in 0..7 {
                            totals[i] = totals[i] - old[i] + chunk.counts[i];
                        }
                    }
                }
            }
        }
    }
    if recompute_max {
        census.max_half_width = census
            .chunks
            .values()
            .map(|chunk| chunk.width)
            .fold(0.0, f64::max);
    }
    if prune {
        census.prune_chunks = true;
    }
}

impl Population {
    /// The previous slots and the entering suffix are individually sorted.
    /// A same-cell replacement keeps its slot. Filter departures using the
    /// final projection, including deaths and swap-remove's truncated tail.
    fn merge(&mut self, chunk: &mut SpawnChunk, cell: Cell) {
        let split = chunk.slots.len() - std::mem::take(&mut chunk.entering);
        self.order.clear();
        self.order.extend_from_slice(&chunk.slots);
        chunk.slots.clear();
        let (mut old, mut new) = self.order.split_at(split);
        while !old.is_empty() || !new.is_empty() {
            let from = if new.is_empty() || (!old.is_empty() && old[0] < new[0]) {
                &mut old
            } else {
                &mut new
            };
            let slot = from[0];
            *from = &from[1..];
            if let Some(Some(member)) = self.slots.get(slot.0 as usize)
                && member.cell == cell
            {
                chunk.slots.push(slot);
                chunk.add_member(*member);
            }
        }
    }
}
