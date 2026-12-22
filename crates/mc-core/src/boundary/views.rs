//! Persistent wire images in dense copy-on-write pages. Identity and spatial
//! membership change only on lifecycle/chunk moves; a publication builds each
//! touched page once, directly from the new after-images, and leaves every
//! previously published page untouched.
use super::{ChunkPos, EntityView};
use mc_domain::EntityId;
use rayon::prelude::*;
use std::sync::Arc;

type Page = Vec<Option<EntityView>>;
type ChunkKey = (i32, i32);
type ChunkRows = Vec<(EntityId, usize)>;
type ChunkEntry = (ChunkKey, Arc<ChunkRows>);

#[derive(Debug, Clone, Default)]
pub struct EntityViews {
    // Ordinary motion never rewrites the identity index. Retained snapshots
    // share it, while page COW bounds wire-image copying to changed pages.
    rows: Arc<rustc_hash::FxHashMap<EntityId, usize>>,
    pages: Arc<Vec<Arc<Page>>>,
    free: Arc<Vec<usize>>,
    // Dense sorted chunk directory: one contiguous row per visible entity.
    chunks: Arc<Vec<ChunkEntry>>,
    revision: u64,
    base_revision: u64,
    changed: Arc<Vec<EntityId>>,
}

impl EntityViews {
    pub fn len(&self) -> usize {
        self.rows.len()
    }
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }
    #[inline]
    fn at_slot(&self, slot: usize) -> &EntityView {
        self.pages[slot / ROWS_PER_PAGE][slot % ROWS_PER_PAGE]
            .as_ref()
            .expect("indexed wire entity")
    }
    pub fn get(&self, id: EntityId) -> Option<&EntityView> {
        let slot = *self.rows.get(&id)?;
        Some(self.at_slot(slot))
    }
    pub fn revision(&self) -> u64 {
        self.revision
    }
    pub fn base_revision(&self) -> u64 {
        self.base_revision
    }
    /// Actual wire after-image changes, including IDs removed in this version.
    pub fn changed(&self) -> &[EntityId] {
        &self.changed
    }

    /// The changed list as its own `Arc`: a reader that keeps the ids (a pump's
    /// publication history) shares this allocation instead of copying it, and
    /// still pins no page of the view.
    pub fn changed_arc(&self) -> &Arc<Vec<EntityId>> {
        &self.changed
    }
    /// Preserve the publication order: signed chunk coordinates, then wire ID.
    pub fn iter(&self) -> EntityViewIter<'_> {
        EntityViewIter {
            chunks: self.chunks.iter(),
            current: None,
            rows: self,
            remaining: self.rows.len(),
        }
    }
    pub fn in_chunk(&self, pos: ChunkPos) -> impl Iterator<Item = &EntityView> {
        let key = (pos.x, pos.z);
        let rows = self
            .chunks
            .binary_search_by_key(&key, |(key, _)| *key)
            .ok()
            .map(|index| self.chunks[index].1.as_slice())
            .unwrap_or(&[]);
        rows.iter().map(move |&(_, slot)| self.at_slot(slot))
    }

    /// Publish one version from candidate identities in strictly ascending ID
    /// order. `resolve` names the candidate's ID and its source (`None` = the
    /// entity is gone); `project` builds the after-image from a source. Both run
    /// on the rayon pool for large batches, so they must be pure reads.
    ///
    /// Wire slots and the identity index change serially in ID order (the same
    /// assignment as one-at-a-time replacement). Every touched page is then
    /// built once: changed cells take the new after-image by move, the others
    /// are cloned from the previous page. Pages of earlier versions are never
    /// mutated, and nothing is visible to `self` readers until the batch is
    /// complete. The version/revision advances only if an image actually changed.
    ///
    /// The ascending, duplicate-free order is enforced in **every** build, not
    /// only with debug assertions: one comparison per row, on the same serial
    /// walk that assigns the slots, before that row mutates anything. A
    /// duplicate ID captures its slot before this batch's mutations and would
    /// free the same slot twice (two cells and the identity index then
    /// disagree); an out-of-order batch silently changes slot assignment
    /// between versions that share a slot. A violation is a contract breach in
    /// the caller, so it panics with this message.
    pub(crate) fn publish<'c, C, S>(
        &mut self,
        candidates: &'c [C],
        resolve: impl Fn(&'c C) -> (EntityId, Option<S>) + Sync,
        project: impl Fn(S) -> EntityView + Sync,
    ) where
        C: Sync,
        S: Copy + Send + Sync,
    {
        self.publish_projected(candidates, resolve, |src, current| {
            let next = project(src);
            (!current.is_some_and(|current| view_eq(current, &next))).then_some(next)
        });
    }

    /// Like [`Self::publish`], but `project` sees the previous image of the
    /// candidate's slot so it can compare borrowed source fields before taking
    /// ownership of the projected appearance. `None` means the candidate
    /// reproduces `current` and is only valid when `current` is `Some`.
    pub(crate) fn publish_projected<'c, C, S>(
        &mut self,
        candidates: &'c [C],
        resolve: impl Fn(&'c C) -> (EntityId, Option<S>) + Sync,
        project: impl Fn(S, Option<&EntityView>) -> Option<EntityView> + Sync,
    ) where
        C: Sync,
        S: Copy + Send + Sync,
    {
        if candidates.is_empty() {
            return;
        }
        let rows = &*self.rows;
        let lookup = |candidate: &'c C| {
            let (id, src) = resolve(candidate);
            Resolved {
                id,
                src,
                slot: rows.get(&id).copied(),
            }
        };
        let mut resolved: Vec<Resolved<S>> = Vec::new();
        if candidates.len() >= PARALLEL_RESOLVE_MIN {
            candidates
                .par_iter()
                .with_min_len(1024)
                .map(&lookup)
                .collect_into_vec(&mut resolved);
        } else {
            resolved.extend(candidates.iter().map(&lookup));
        }
        assert!(u32::try_from(resolved.len()).is_ok());

        // Serial, ID-ordered lifecycle: slot reuse and appends are deterministic.
        let mut next_append = self.pages.last().map_or(0, |last| {
            (self.pages.len() - 1) * ROWS_PER_PAGE + last.len()
        });
        let mut entries = Vec::with_capacity(resolved.len());
        let mut previous_id: Option<EntityId> = None;
        for (index, row) in resolved.iter().enumerate() {
            let index = index as u32;
            // One comparison per row on the walk that is already serial, and
            // before this row mutates anything. Always on: see `publish`.
            if let Some(previous) = previous_id {
                assert!(
                    previous < row.id,
                    "EntityViews::publish: entity view ids must be strictly ascending and unique; \
                     got {} after {}. Slots are assigned in this order, so a duplicate frees one \
                     slot twice and an out-of-order batch reorders slot assignment",
                    row.id.0,
                    previous.0
                );
            }
            previous_id = Some(row.id);
            match (row.slot, row.src.is_some()) {
                (Some(slot), true) => entries.push(Entry {
                    slot,
                    index,
                    clear: false,
                }),
                (Some(slot), false) => {
                    entries.push(Entry {
                        slot,
                        index,
                        clear: true,
                    });
                    Arc::make_mut(&mut self.rows).remove(&row.id);
                    Arc::make_mut(&mut self.free).push(slot);
                }
                (None, true) => {
                    let slot = if self.free.is_empty() {
                        next_append += 1;
                        next_append - 1
                    } else {
                        Arc::make_mut(&mut self.free)
                            .pop()
                            .expect("non-empty free list")
                    };
                    Arc::make_mut(&mut self.rows).insert(row.id, slot);
                    entries.push(Entry {
                        slot,
                        index,
                        clear: false,
                    });
                }
                (None, false) => {}
            }
        }
        // Stable: a slot freed and reused in this batch keeps clear-then-set order.
        entries.sort_by_key(|entry| entry.slot);

        let mut groups: Vec<(usize, &[Entry])> = Vec::new();
        let mut start = 0;
        while start < entries.len() {
            let page = entries[start].slot / ROWS_PER_PAGE;
            let mut end = start + 1;
            while end < entries.len() && entries[end].slot / ROWS_PER_PAGE == page {
                end += 1;
            }
            groups.push((page, &entries[start..end]));
            start = end;
        }
        let pages = &*self.pages;
        let build = |&(page, group): &(usize, &[Entry])| {
            build_page(
                pages.get(page).map(|old| old.as_slice()),
                page,
                group,
                &resolved,
                &project,
            )
        };
        let built: Vec<PageOut> = if entries.len() >= PARALLEL_PAGE_MIN_ENTRIES
            && groups.len() >= PARALLEL_PAGE_MIN_GROUPS
        {
            groups.par_iter().with_min_len(4).map(&build).collect()
        } else {
            groups.iter().map(&build).collect()
        };

        if built.iter().all(|out| out.next.is_none()) {
            return;
        }
        let mut changed = Vec::with_capacity(built.iter().map(|out| out.changed.len()).sum());
        let mut moves = Vec::new();
        let pages = Arc::make_mut(&mut self.pages);
        for out in built {
            let Some(page) = out.next else { continue };
            if out.page == pages.len() {
                pages.push(page);
            } else {
                pages[out.page] = page;
            }
            changed.extend(out.changed);
            moves.extend(out.moves);
        }
        apply_moves(&mut self.chunks, moves);
        self.finish(changed);
    }

    fn finish(&mut self, mut changed: Vec<EntityId>) {
        static REVISION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        if changed.len() >= PARALLEL_SORT_MIN {
            changed.par_sort_unstable();
        } else {
            changed.sort_unstable();
        }
        self.base_revision = self.revision;
        self.revision = REVISION.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.changed = Arc::new(changed);
    }
}

struct Resolved<S> {
    id: EntityId,
    src: Option<S>,
    slot: Option<usize>,
}

/// One cell write: set from `resolved[index].src`, or clear the cell of the
/// entity `resolved[index].id` that left.
struct Entry {
    slot: usize,
    index: u32,
    clear: bool,
}

struct ChunkMove {
    id: EntityId,
    slot: usize,
    before: Option<ChunkKey>,
    after: Option<ChunkKey>,
}

struct PageOut {
    page: usize,
    /// `None` when every entry reproduced the previous image: the old page stays shared.
    next: Option<Arc<Page>>,
    changed: Vec<EntityId>,
    moves: Vec<ChunkMove>,
}

fn build_page<S: Copy>(
    old: Option<&[Option<EntityView>]>,
    page: usize,
    group: &[Entry],
    resolved: &[Resolved<S>],
    project: &impl Fn(S, Option<&EntityView>) -> Option<EntityView>,
) -> PageOut {
    let base = page * ROWS_PER_PAGE;
    let old_len = old.map_or(0, <[_]>::len);
    let mut changed = Vec::with_capacity(group.len());
    let mut moves = Vec::new();
    // Built on the first effective change; an unchanged page stays shared.
    // `copied` old cells are already in `cells` (cloned or replaced).
    let mut cells: Option<Vec<Option<EntityView>>> = None;
    let mut copied = 0;
    // `group` is stably sorted by slot: entries of one cell are adjacent and
    // keep their clear-then-set order.
    let mut start = 0;
    while start < group.len() {
        let slot = group[start].slot;
        let mut end = start + 1;
        while end < group.len() && group[end].slot == slot {
            end += 1;
        }
        let cell = slot - base;
        let mut staged: Option<Option<EntityView>> = None;
        for entry in &group[start..end] {
            let row = &resolved[entry.index as usize];
            let current = match &staged {
                Some(staged) => staged.as_ref(),
                None => old.and_then(|old| old.get(cell)?.as_ref()),
            };
            if entry.clear {
                debug_assert!(current.is_some());
                let before = current.map(|view| chunk(view.position));
                staged = Some(None);
                changed.push(row.id);
                if before.is_some() {
                    moves.push(ChunkMove {
                        id: row.id,
                        slot,
                        before,
                        after: None,
                    });
                }
            } else {
                let Some(next) = project(row.src.expect("set entry has a source"), current) else {
                    debug_assert!(
                        current.is_some(),
                        "project may only decline an existing image"
                    );
                    continue;
                };
                let before = current.map(|view| chunk(view.position));
                let after = chunk(next.position);
                staged = Some(Some(next));
                changed.push(row.id);
                if before != Some(after) {
                    moves.push(ChunkMove {
                        id: row.id,
                        slot,
                        before,
                        after: Some(after),
                    });
                }
            }
        }
        if let Some(image) = staged {
            let cells = cells.get_or_insert_with(|| {
                // Final length: appends are contiguous, so the last entry's cell bounds it.
                Vec::with_capacity(old_len.max(group[group.len() - 1].slot - base + 1))
            });
            if copied < cell {
                cells.extend_from_slice(
                    &old.expect("unassigned cell has a previous page")[copied..cell],
                );
            }
            cells.push(image);
            copied = cell + 1;
        }
        start = end;
    }
    let next = cells.map(|mut cells| {
        if copied < old_len {
            cells.extend_from_slice(&old.expect("old cells")[copied..]);
        }
        Arc::new(cells)
    });
    PageOut {
        page,
        next,
        changed,
        moves,
    }
}

fn apply_moves(chunks: &mut Arc<Vec<ChunkEntry>>, moves: Vec<ChunkMove>) {
    if moves.is_empty() {
        return;
    }
    let mut edits: rustc_hash::FxHashMap<ChunkKey, Vec<(EntityId, Option<usize>)>> =
        rustc_hash::FxHashMap::default();
    for step in moves {
        if let Some(before) = step.before {
            edits.entry(before).or_default().push((step.id, None));
        }
        if let Some(after) = step.after {
            edits
                .entry(after)
                .or_default()
                .push((step.id, Some(step.slot)));
        }
    }
    let chunks = Arc::make_mut(chunks);
    for (key, changes) in edits {
        let found = chunks.binary_search_by_key(&key, |(key, _)| *key);
        let insert_at = found.unwrap_or_else(|index| index);
        let mut rows = match found {
            Ok(index) => chunks[index].1.as_ref().clone(),
            Err(_) => Vec::new(),
        };
        for (id, slot) in changes {
            let found = rows.binary_search_by_key(&id, |(id, _)| *id);
            match slot {
                Some(slot) => match found {
                    Ok(index) => rows[index].1 = slot,
                    Err(index) => rows.insert(index, (id, slot)),
                },
                None => {
                    let index = found.expect("indexed wire chunk");
                    rows.remove(index);
                }
            }
        }
        if rows.is_empty() {
            if found.is_ok() {
                chunks.remove(insert_at);
            }
        } else if found.is_ok() {
            chunks[insert_at].1 = Arc::new(rows);
        } else {
            chunks.insert(insert_at, (key, Arc::new(rows)));
        }
    }
}

/// Field-wise equality with an identity fast path for the shared appearance.
fn view_eq(a: &EntityView, b: &EntityView) -> bool {
    let EntityView {
        id,
        uuid,
        type_id,
        position,
        velocity,
        yaw,
        pitch,
        head_yaw,
        on_ground,
        faction,
        appearance,
    } = a;
    *id == b.id
        && *uuid == b.uuid
        && *type_id == b.type_id
        && *position == b.position
        && *velocity == b.velocity
        && *yaw == b.yaw
        && *pitch == b.pitch
        && *head_yaw == b.head_yaw
        && *on_ground == b.on_ground
        && *faction == b.faction
        && (Arc::ptr_eq(appearance, &b.appearance) || **appearance == *b.appearance)
}

fn chunk(position: [f64; 3]) -> ChunkKey {
    (
        mc_physics::mth::floor_i32(position[0]).div_euclid(16),
        mc_physics::mth::floor_i32(position[2]).div_euclid(16),
    )
}
impl From<Vec<EntityView>> for EntityViews {
    fn from(mut rows: Vec<EntityView>) -> Self {
        // The last duplicate identity wins.
        rows.reverse();
        rows.sort_by_key(|row| row.id);
        rows.dedup_by_key(|row| row.id);
        let mut views = Self::default();
        views.publish(&rows, |row| (row.id, Some(row)), EntityView::clone);
        views
    }
}

pub struct EntityViewIter<'a> {
    chunks: std::slice::Iter<'a, ChunkEntry>,
    current: Option<(&'a [(EntityId, usize)], usize)>,
    rows: &'a EntityViews,
    remaining: usize,
}
impl<'a> Iterator for EntityViewIter<'a> {
    type Item = &'a EntityView;
    fn next(&mut self) -> Option<Self::Item> {
        loop {
            if let Some((rows, index)) = self.current.as_mut()
                && let Some(&(_, slot)) = rows.get(*index)
            {
                *index += 1;
                self.remaining -= 1;
                return Some(self.rows.at_slot(slot));
            }
            let (_, rows) = self.chunks.next()?;
            self.current = Some((rows.as_slice(), 0));
        }
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.remaining, Some(self.remaining))
    }
}
impl ExactSizeIterator for EntityViewIter<'_> {}
impl<'a> IntoIterator for &'a EntityViews {
    type Item = &'a EntityView;
    type IntoIter = EntityViewIter<'a>;
    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

const ROWS_PER_PAGE: usize = 64;
/// Below these sizes a rayon hand-off costs more than the serial loop.
const PARALLEL_RESOLVE_MIN: usize = 4096;
const PARALLEL_PAGE_MIN_ENTRIES: usize = 1024;
const PARALLEL_PAGE_MIN_GROUPS: usize = 16;
const PARALLEL_SORT_MIN: usize = 8192;

#[cfg(test)]
#[path = "entity_views_tests.rs"]
mod tests;
