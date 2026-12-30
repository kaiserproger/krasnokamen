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

/// One publication only. A set bit selects a native source, indexed by its
/// persistent wire slot. The two slot spaces may have entirely different orders.
pub(crate) struct StableRoute {
    masks: Vec<u64>,
    sources: Vec<u32>,
    previous: Option<EntityId>,
}

impl StableRoute {
    pub(crate) fn push(&mut self, views: &EntityViews, id: EntityId, source: u32) {
        check_order(&mut self.previous, id);
        let slot = views.rows[&id];
        let mask = &mut self.masks[slot / ROWS_PER_PAGE];
        let bit = 1u64 << (slot % ROWS_PER_PAGE);
        assert_eq!(*mask & bit, 0, "two identities share a wire slot");
        self.sources[slot] = source;
        *mask |= bit;
    }
}

fn check_order(previous_id: &mut Option<EntityId>, id: EntityId) {
    if let Some(previous) = *previous_id {
        assert!(
            previous < id,
            "EntityViews::publish: entity view ids must be strictly ascending and unique; \
             got {} after {}. Slots are assigned in this order, so a duplicate frees one \
             slot twice and an out-of-order batch reorders slot assignment",
            id.0,
            previous.0
        );
    }
    *previous_id = Some(id);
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

    fn high_water(&self) -> usize {
        self.pages.last().map_or(0, |last| {
            (self.pages.len() - 1) * ROWS_PER_PAGE + last.len()
        })
    }

    /// No departures and the same population rule out arrivals too. Count
    /// holes against the scratch budget, even at the end of the last page.
    pub(crate) fn stable_route(
        &self,
        pending: usize,
        population: usize,
        removed: bool,
    ) -> Option<StableRoute> {
        if removed || pending < PARALLEL_RESOLVE_MIN || population != self.len() {
            return None;
        }
        let end = self.high_water();
        if end > pending.saturating_mul(4) || u32::try_from(end).is_err() {
            return None;
        }
        Some(StableRoute {
            masks: vec![0; self.pages.len()],
            sources: vec![0; end],
            previous: None,
        })
    }

    pub(crate) fn publish_stable(
        &mut self,
        route: StableRoute,
        project: impl Fn(u32, &EntityView) -> Option<EntityView> + Sync,
    ) {
        // At least 4096 distinct updates imply at least 64 populated groups.
        let built = route
            .masks
            .par_iter()
            .enumerate()
            .with_min_len(4)
            .filter_map(|(page, &mask)| {
                if mask == 0 {
                    return None;
                }
                let old = self.pages[page].as_slice();
                let base = page * ROWS_PER_PAGE;
                let mut bits = mask;
                let edits = std::iter::from_fn(|| {
                    if bits == 0 {
                        return None;
                    }
                    let cell = bits.trailing_zeros() as usize;
                    bits &= bits - 1;
                    let slot = base + cell;
                    Some(Edit {
                        slot,
                        id: old[cell].as_ref().expect("occupied wire slot").id,
                        src: Some(route.sources[slot]),
                    })
                });
                let out = project_page(
                    Some(old),
                    page,
                    mask.count_ones() as usize,
                    old.len(),
                    edits,
                    &|source, current| project(source, current.expect("stable wire image")),
                );
                out.next.is_some().then_some(out)
            })
            .collect();
        // Wire-slot order need not be identity order.
        self.apply_pages(built, false);
    }

    /// Publish one version from candidate identities in strictly ascending ID
    /// order. `resolve` names the candidate's ID and its source (`None` = the
    /// entity is gone); `project` builds the after-image from a source. Both run
    /// on the rayon pool for large batches, so they must be pure reads.
    ///
    /// Check strict ID order before changing any slots, in every build.
    /// A duplicate could otherwise free a slot twice. Lifecycle edits always
    /// follow ID order; publication and chunk moves follow wire-slot order.
    pub(crate) fn publish<'c, C, S>(
        &mut self,
        candidates: &'c [C],
        resolve: impl Fn(&'c C) -> (EntityId, Option<S>) + Sync,
        project: impl Fn(S) -> EntityView + Sync,
    ) where
        C: Sync,
        S: Copy + Send + Sync,
    {
        self.route(candidates, resolve, |src, current| {
            let next = project(src);
            (!current.is_some_and(|current| view_eq(current, &next))).then_some(next)
        });
    }

    /// `project` may decline an unchanged existing image, keeping its Arc.
    /// The pending slice itself can drive the page builder if each live
    /// source is already at the corresponding wire address, in both orders.
    pub(crate) fn publish_projected<S: Copy + Eq + Send + Sync>(
        &mut self,
        candidates: &[(EntityId, S)],
        hint_slot: Option<impl Fn(S) -> usize + Sync>,
        resolve: impl Fn(&(EntityId, S)) -> (EntityId, Option<S>) + Sync,
        project: impl Fn(S, Option<&EntityView>) -> Option<EntityView> + Sync,
    ) {
        if candidates.len() >= PARALLEL_RESOLVE_MIN
            && let Some(slot) = hint_slot
            && self.aligned(candidates, &slot, &resolve)
        {
            self.publish_pages(
                candidates,
                |&(id, src)| Edit {
                    slot: slot(src),
                    id,
                    src: Some(src),
                },
                project,
                true,
            );
        } else {
            self.route(candidates, resolve, project);
        }
    }

    fn aligned<S: Copy + Eq + Sync>(
        &self,
        candidates: &[(EntityId, S)],
        slot: &(impl Fn(S) -> usize + Sync),
        resolve: &(impl Fn(&(EntityId, S)) -> (EntityId, Option<S>) + Sync),
    ) -> bool {
        assert!(u32::try_from(candidates.len()).is_ok());
        // Native and wire slots are independent. The rows index is a
        // bijection onto occupied cells: route assigns a free or new cell
        // only for a birth, and clears the old occupant before reuse. Thus
        // a matching old cell proves the wire address without a hash probe.
        let pages = &*self.pages;
        let matches = |i: usize| {
            let (id, hint) = candidates[i];
            let address = slot(hint);
            if i != 0 {
                let (prev, source) = candidates[i - 1];
                if prev >= id || slot(source) >= address {
                    return false;
                }
            }
            pages
                .get(address / ROWS_PER_PAGE)
                .and_then(|page| page.get(address % ROWS_PER_PAGE))
                .and_then(Option::as_ref)
                .is_some_and(|old| old.id == id)
                && resolve(&candidates[i]) == (id, Some(hint))
        };
        // Swap-removal can move the tail to a hole and a high new ID
        // can inherit an early wire slot. Check both ends before dispatch.
        let last = candidates.len() - 1;
        matches(last) && matches(0) && (1..last).into_par_iter().with_min_len(1024).all(matches)
    }

    fn route<'c, C: Sync, S: Copy + Send + Sync>(
        &mut self,
        candidates: &'c [C],
        resolve: impl Fn(&'c C) -> (EntityId, Option<S>) + Sync,
        project: impl Fn(S, Option<&EntityView>) -> Option<EntityView> + Sync,
    ) {
        if candidates.is_empty() {
            return;
        }
        assert!(u32::try_from(candidates.len()).is_ok());
        let rows = &*self.rows;
        let lookup = |candidate: &'c C| {
            let (id, src) = resolve(candidate);
            Edit {
                id,
                src,
                slot: rows.get(&id).copied().unwrap_or(UNASSIGNED),
            }
        };
        let mut edits: Vec<_> = if candidates.len() >= PARALLEL_RESOLVE_MIN {
            candidates
                .par_iter()
                .with_min_len(1024)
                .map(lookup)
                .collect()
        } else {
            candidates.iter().map(lookup).collect()
        };
        let mut previous_id = None;
        for edit in &edits {
            check_order(&mut previous_id, edit.id);
        }

        let mut next_append = self.high_water();
        let mut ordered = true;
        let mut previous = 0;
        edits.retain_mut(|edit| {
            match (edit.slot, edit.src.is_some()) {
                (UNASSIGNED, false) => return false,
                (UNASSIGNED, true) => {
                    edit.slot = if self.free.is_empty() {
                        next_append += 1;
                        next_append - 1
                    } else {
                        Arc::make_mut(&mut self.free)
                            .pop()
                            .expect("non-empty free list")
                    };
                    Arc::make_mut(&mut self.rows).insert(edit.id, edit.slot);
                }
                (slot, false) => {
                    Arc::make_mut(&mut self.rows).remove(&edit.id);
                    Arc::make_mut(&mut self.free).push(slot);
                }
                (_, true) => {}
            }
            ordered &= previous <= edit.slot;
            previous = edit.slot;
            true
        });
        if !ordered {
            // Stable: a clear precedes the birth which takes its slot.
            edits.sort_by_key(|edit| edit.slot);
        }
        self.publish_pages(&edits, |edit| *edit, project, ordered);
    }

    fn publish_pages<T: Sync, S: Copy>(
        &mut self,
        entries: &[T],
        edit: impl Fn(&T) -> Edit<S> + Sync,
        project: impl Fn(S, Option<&EntityView>) -> Option<EntityView> + Sync,
        ordered: bool,
    ) {
        let page_of = |row: &T| edit(row).slot / ROWS_PER_PAGE;
        let same_page = |a: &T, b: &T| page_of(a) == page_of(b);
        let pages = &*self.pages;
        let build = |group: &[T]| {
            let page = page_of(&group[0]);
            let out = build_page(
                pages.get(page).map(|old| old.as_slice()),
                page,
                group,
                &edit,
                &project,
            );
            out.next.is_some().then_some(out)
        };
        // A cell has at most two edits (clear + set). Only small batches
        // can require a bounded prefix check for the parallel threshold.
        let built: Vec<_> = if entries.len() >= PARALLEL_PAGE_MIN_ENTRIES
            && (entries.len() >= 2 * ROWS_PER_PAGE * PARALLEL_PAGE_MIN_GROUPS
                || entries
                    .chunk_by(same_page)
                    .nth(PARALLEL_PAGE_MIN_GROUPS - 1)
                    .is_some())
        {
            entries.par_chunk_by(same_page).filter_map(build).collect()
        } else {
            entries.chunk_by(same_page).filter_map(build).collect()
        };
        self.apply_pages(built, ordered);
    }

    fn apply_pages(&mut self, built: Vec<PageOut>, ordered: bool) {
        if built.is_empty() {
            return;
        }
        let mut changed = Vec::with_capacity(built.iter().map(|out| out.changed.len()).sum());
        let mut moves = Vec::new();
        let pages = Arc::make_mut(&mut self.pages);
        for out in built {
            let page = out.next.expect("changed page");
            if out.page == pages.len() {
                pages.push(page);
            } else {
                pages[out.page] = page;
            }
            changed.extend(out.changed);
            moves.extend(out.moves);
        }
        apply_moves(&mut self.chunks, moves);
        if !ordered {
            if changed.len() >= PARALLEL_SORT_MIN {
                changed.par_sort_unstable();
            } else {
                changed.sort_unstable();
            }
        }
        static REVISION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        self.base_revision = self.revision;
        self.revision = REVISION.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.changed = Arc::new(changed);
    }
}

// Not a possible Vec index; only present until lifecycle assignment.
const UNASSIGNED: usize = usize::MAX;

#[derive(Clone, Copy)]
struct Edit<S> {
    slot: usize,
    id: EntityId,
    src: Option<S>,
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

fn build_page<T, S: Copy>(
    old: Option<&[Option<EntityView>]>,
    page: usize,
    group: &[T],
    edit: &impl Fn(&T) -> Edit<S>,
    project: &impl Fn(S, Option<&EntityView>) -> Option<EntityView>,
) -> PageOut {
    let base = page * ROWS_PER_PAGE;
    let end = group.last().map_or(0, |row| edit(row).slot - base + 1);
    project_page(old, page, group.len(), end, group.iter().map(edit), project)
}

fn project_page<S>(
    old: Option<&[Option<EntityView>]>,
    page: usize,
    count: usize,
    end: usize,
    updates: impl Iterator<Item = Edit<S>>,
    project: &impl Fn(S, Option<&EntityView>) -> Option<EntityView>,
) -> PageOut {
    let base = page * ROWS_PER_PAGE;
    let old_len = old.map_or(0, <[_]>::len);
    let mut changed = Vec::new();
    let mut moves = Vec::new();
    // Lazily stream into the final allocation. Gaps are cloned only on a
    // changed page; a reused cell immediately follows its own clear.
    let mut cells: Option<Page> = None;
    let mut copied = 0;
    for Edit { slot, id, src } in updates {
        let cell = slot - base;
        let current = if cell < copied {
            None
        } else {
            old.and_then(|old| old.get(cell)?.as_ref())
        };
        let next = match src {
            Some(src) => {
                let Some(image) = project(src, current) else {
                    debug_assert!(
                        current.is_some(),
                        "project may only decline an existing image"
                    );
                    continue;
                };
                Some(image)
            }
            None => {
                debug_assert!(current.is_some());
                None
            }
        };
        let before = current.map(|view| chunk(view.position));
        let after = next.as_ref().map(|view| chunk(view.position));
        if before != after {
            moves.push(ChunkMove {
                id,
                slot,
                before,
                after,
            });
        }
        let cells = cells.get_or_insert_with(|| {
            changed.reserve_exact(count);
            Vec::with_capacity(old_len.max(end))
        });
        changed.push(id);
        if cell < copied {
            debug_assert!(cell + 1 == copied && cells[cell].is_none());
            cells[cell] = next;
        } else {
            if copied < cell {
                cells.extend_from_slice(
                    &old.expect("unassigned cell has a previous page")[copied..cell],
                );
            }
            cells.push(next);
            copied = cell + 1;
        }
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
