//! Absolute native fluid work, including unloaded queues and empty tombstones.
use super::Fluid;
use mc_data::Identifier;
use mc_world::native::fluid_queue::FluidTickImage;
use mc_world::{BlockPos, ChunkPos, ScheduledFluidTick};
use rustc_hash::{FxHashMap, FxHashSet};
use serde::{Deserialize, Serialize};
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, BinaryHeap, HashMap, HashSet};
use std::ops::Bound::{Excluded, Unbounded};
use std::sync::Arc;

type Order = (u64, i32, u64);
type Column = BTreeMap<Order, DueTick>;

type Identity = (BlockPos, Fluid, bool, u64, i32);

// A wave mostly inserts one deadline and retires a few earlier ones. Grow
// the exact membership index in independent parts, never the ordering tree.
#[derive(Debug, Default)]
struct Scheduled([FxHashSet<Identity>; 16]);

impl Scheduled {
    fn bucket(&mut self, deadline: u64) -> &mut FxHashSet<Identity> {
        &mut self.0[deadline as usize % 16]
    }

    fn insert(&mut self, key: Identity) -> bool {
        self.bucket(key.3).insert(key)
    }

    fn remove(&mut self, key: &Identity) {
        self.bucket(key.3).remove(key);
    }

    fn len(&self) -> usize {
        self.0.iter().map(FxHashSet::len).sum()
    }
}

// ServerLevel's absolute per-dimension ceiling. The base catch-up slice is
// also the ordinary wave size. Extra slots cover overdue and current work
// together, never two independent allowances.
const MAX_PER_TICK: usize = 65_536;
pub(super) const BASE_BATCH: usize = 1024;

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FluidTicksImage {
    pub due: Vec<FluidTickImage>,
    pub covered: Vec<[i32; 2]>,
    pub next_sequence: u64,
}
impl FluidTicksImage {
    /// Only rows in a changed WAL delta or a bounded checkpoint page are
    /// translated by the writer. This path folds a quiet tail in one pass.
    pub(crate) fn shift_native(&mut self, held: u64) -> Result<(), crate::config::CoreError> {
        if held != 0 {
            for tick in &mut self.due {
                tick.shift_native(held)
                    .map_err(|e| crate::config::CoreError::Storage(e.to_string()))?;
            }
        }
        Ok(())
    }

    pub fn store(
        &self,
        dimension: crate::dimensions::Dimension,
        tick: u64,
        held: u64,
        globals: &mut BTreeMap<String, mc_world::native::NativeDomainRecord>,
    ) -> Result<mc_world::native::fluid_queue::Header, crate::config::CoreError> {
        self.validate()?;
        mc_world::native::fluid_queue::Header::store(
            dimension.name(),
            tick,
            held,
            self.next_sequence,
            &self.due,
            &self.covered,
            globals,
        )
        .map_err(|e| crate::config::CoreError::Storage(e.to_string()))
    }

    pub fn load(
        header: mc_world::native::fluid_queue::Header,
        dimension: crate::dimensions::Dimension,
        tick: u64,
        globals: &BTreeMap<String, mc_world::native::NativeDomainRecord>,
    ) -> Result<Self, crate::config::CoreError> {
        let mut image = Self {
            next_sequence: header.next_sequence,
            ..Self::default()
        };
        header
            .visit(dimension.name(), tick, globals, |rows, columns| {
                image.due.extend(rows);
                image.covered.extend(columns);
            })
            .map_err(|e| crate::config::CoreError::Storage(e.to_string()))?;
        image.validate()?;
        Ok(image)
    }

    /// Validate both queue indexes and coverage before adopting persisted work.
    pub fn validate(&self) -> Result<(), crate::config::CoreError> {
        let failure =
            |detail: String| crate::config::CoreError::Storage(format!("fluid_ticks: {detail}"));
        if self.next_sequence == u64::MAX {
            return Err(failure("next_sequence has no scheduling headroom".into()));
        }
        let mut covered = BTreeSet::new();
        for chunk in &self.covered {
            if !covered.insert(*chunk) {
                return Err(failure(format!("chunk {chunk:?}: duplicate coverage")));
            }
        }
        let mut sequences = HashMap::with_capacity(self.due.len());
        let mut identities = HashSet::with_capacity(self.due.len());
        for tick in &self.due {
            let context = || format!("cell {:?}", tick.pos);
            if ScheduledFluidTick::fluid_kind(&tick.fluid).is_none() {
                return Err(failure(format!(
                    "{}: unsupported fluid identifier {}",
                    context(),
                    tick.fluid
                )));
            }
            if !covered.contains(&[tick.pos[0].div_euclid(16), tick.pos[2].div_euclid(16)]) {
                return Err(failure(format!("{}: missing chunk coverage", context())));
            }
            if tick.sequence >= self.next_sequence {
                return Err(failure(format!(
                    "{}: sequence {} is not below next_sequence {}",
                    context(),
                    tick.sequence,
                    self.next_sequence
                )));
            }
            let order = (tick.deadline, tick.priority);
            if let Some(previous) = sequences.insert(tick.sequence, order) {
                let what = if previous == order {
                    "order"
                } else {
                    "sequence"
                };
                return Err(failure(format!(
                    "{}: duplicate {what} {}",
                    context(),
                    tick.sequence
                )));
            }
            if !identities.insert((tick.pos, &tick.fluid, tick.deadline, tick.priority)) {
                return Err(failure(format!("{}: duplicate tick identity", context())));
            }
        }
        Ok(())
    }
}
/// New sequences are dense until publication. Keep each pending WAL row
/// in its sequence slot, including a hole while that row is drained.
#[derive(Debug, Default)]
struct Changes {
    published: u64,
    added: Vec<Option<DueTick>>,
    removed: BTreeSet<u64>,
    covered: Vec<[i32; 2]>,
    retired: BTreeSet<[i32; 2]>,
}

impl Changes {
    fn pending(&self, next: u64) -> bool {
        self.published != next
            || !self.removed.is_empty()
            || !self.covered.is_empty()
            || !self.retired.is_empty()
    }
}

// The running queue only admits the four scheduled fluid identities. Keep
// the exact source/flowing distinction without owning a string per deadline.
// Only the native checkpoint and journal boundaries need owned identifiers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DueTick {
    pub pos: [i32; 3],
    pub kind: Fluid,
    pub flowing: bool,
    pub deadline: u64,
    pub priority: i32,
    pub sequence: u64,
}

impl DueTick {
    fn fluid(&self) -> &'static Identifier {
        self.kind.tick_id(u8::from(self.flowing))
    }

    fn image(&self) -> FluidTickImage {
        FluidTickImage {
            pos: self.pos,
            fluid: self.fluid().clone(),
            deadline: self.deadline,
            priority: self.priority,
            sequence: self.sequence,
        }
    }
}

#[cfg(test)]
impl PartialEq<FluidTickImage> for DueTick {
    fn eq(&self, other: &FluidTickImage) -> bool {
        self.pos == other.pos
            && self.deadline == other.deadline
            && self.sequence == other.sequence
            && self.priority == other.priority
            && self.fluid() == &other.fluid
    }
}

#[derive(Debug, Default)]
pub struct FluidTicks {
    pub(super) runoff: super::runoff::Runoff,
    queued: Scheduled,
    // Each row has one ordered owner, including cold and unreadable rows.
    by_chunk: FxHashMap<[i32; 2], Column>,
    // Merge one head per block-active column, independent of ticket order.
    heads: BinaryHeap<Reverse<(Order, [i32; 2])>>,
    active_revision: Option<u64>,
    /// Tick count per queued position, so a waiting gate tests its seven-cell
    /// neighbourhood without walking the whole queue.
    positions: FxHashMap<BlockPos, u32>,
    covered: BTreeSet<[i32; 2]>,
    /// Native projection backlog, independent of WAL publication.
    /// Every accepted schedule/hydrate/consume marks its chunk; only a
    /// matching flush acknowledgement clears it. Journal emission never does.
    checkpoint_dirty: BTreeMap<[i32; 2], u64>,
    // A drain is the only operation that can take an existing row away.
    // The dirty entry records the latest drain epoch at which we touched it.
    drain_epoch: u64,
    owner: Arc<()>,
    /// Empty queues whose pages and native clear were acknowledged together.
    flushed_empty: BTreeSet<[i32; 2]>,
    next_sequence: u64,
    changes: Changes,
}
pub(crate) fn tick_identity(id: &Identifier) -> Option<(Fluid, bool)> {
    Fluid::from_id(id).map(|fluid| (fluid, id.path().starts_with("flowing_")))
}

fn chunk_key([x, _, z]: [i32; 3]) -> [i32; 2] {
    [x.div_euclid(16), z.div_euclid(16)]
}

#[cfg(test)]
fn chunk_of_tick(tick: &FluidTickImage) -> [i32; 2] {
    chunk_key(tick.pos)
}

/// Owned by one checkpoint until the writer returns its projection ACK.
/// Even empty columns have a span. No string expansion or global ordering
/// on the tick thread, and no live queue borrow during the write.
#[derive(Debug)]
pub(crate) struct FluidTickCapture {
    owner: Arc<()>,
    drain_epoch: u64,
    rows: Vec<DueTick>,
    columns: Vec<([i32; 2], std::ops::Range<usize>)>,
    next_sequence: u64,
}

impl FluidTickCapture {
    /// Skip only the ACK for an unprojected column, never its durable rows.
    pub(crate) fn retain_projected(&mut self, skipped: &BTreeSet<[i32; 2]>) {
        self.columns.retain(|(key, _)| !skipped.contains(key));
    }

    /// Merge the captured runs into the exact native page order on the writer.
    pub(crate) fn image(&self) -> FluidTicksImage {
        let head = |i: usize, end| {
            let row = &self.rows[i];
            Reverse(((row.deadline, row.priority, row.sequence), i, end))
        };
        let mut heads: BinaryHeap<_> = self
            .columns
            .iter()
            .filter(|(_, span)| !span.is_empty())
            .map(|(_, span)| head(span.start, span.end))
            .collect();
        let mut due = Vec::with_capacity(self.rows.len());
        while let Some(mut cursor) = heads.peek_mut() {
            let Reverse((_, i, end)) = *cursor;
            due.push(self.rows[i].image());
            if i + 1 < end {
                *cursor = head(i + 1, end);
            } else {
                std::collections::binary_heap::PeekMut::pop(cursor);
            }
        }
        FluidTicksImage {
            due,
            covered: self.columns.iter().map(|(key, _)| *key).collect(),
            next_sequence: self.next_sequence,
        }
    }
}

impl FluidTicks {
    /// Scheduled work across this dimension, including cold deadlines.
    pub(crate) fn pending_count(&self) -> usize {
        self.queued.len()
    }

    pub(crate) fn capture(&self) -> FluidTickCapture {
        let mut rows = Vec::with_capacity(self.pending_count());
        let mut columns = Vec::with_capacity(self.covered.len());
        for &key in &self.covered {
            let start = rows.len();
            if let Some(column) = self.by_chunk.get(&key) {
                rows.extend(column.values().cloned());
            }
            columns.push((key, start..rows.len()));
        }
        FluidTickCapture {
            owner: Arc::clone(&self.owner),
            drain_epoch: self.drain_epoch,
            rows,
            columns,
            next_sequence: self.next_sequence,
        }
    }

    pub fn image(&self) -> FluidTicksImage {
        self.capture().image()
    }
    fn index(image: FluidTicksImage) -> Self {
        let mut queue = Self {
            covered: image.covered.iter().copied().collect(),
            next_sequence: image.next_sequence,
            changes: Changes {
                published: image.next_sequence,
                ..Default::default()
            },
            ..Self::default()
        };
        for tick in image.due {
            let pos = BlockPos {
                x: tick.pos[0],
                y: tick.pos[1],
                z: tick.pos[2],
            };
            let key = chunk_key(tick.pos);
            let (fluid, flowing) =
                tick_identity(&tick.fluid).expect("validated fluid tick identifier");
            if queue
                .queued
                .insert((pos, fluid, flowing, tick.deadline, tick.priority))
            {
                queue.insert_tick(
                    pos,
                    DueTick {
                        pos: tick.pos,
                        kind: fluid,
                        flowing,
                        deadline: tick.deadline,
                        priority: tick.priority,
                        sequence: tick.sequence,
                    },
                    key,
                );
            }
        }
        queue
    }
    #[cfg(test)]
    pub(crate) fn from_image(image: FluidTicksImage, checkpoint: Option<&FluidTicksImage>) -> Self {
        let mut queue = Self::index(image);
        queue.checkpoint_dirty = queue.covered.iter().map(|&key| (key, 0)).collect();
        if let Some(durable) = checkpoint {
            queue.acknowledge_flushed(&Self::index(durable.clone()).capture());
        }
        queue
    }

    pub(crate) fn from_replay(
        image: FluidTicksImage,
        tail: &crate::journal::fluid_ticks::Tail,
        skipped: &BTreeSet<[i32; 2]>,
    ) -> Self {
        let mut queue = Self::index(image);
        for key in &queue.covered {
            let orders = queue.by_chunk.get(key);
            let count = orders.map_or(0, Column::len);
            if skipped.contains(key)
                || !tail.projected(
                    key,
                    count,
                    orders
                        .into_iter()
                        .flat_map(|column| column.keys())
                        .map(|order| order.2),
                )
            {
                queue.checkpoint_dirty.insert(*key, queue.drain_epoch);
            } else if count == 0 {
                queue.flushed_empty.insert(*key);
            }
        }
        queue
    }
    /// Any queued tick at `pos` or one of its six neighbours. A waiting gate
    /// uses this to schedule an orphan flow exactly once: while a tick is still
    /// outstanding for that neighbourhood there is nothing to wake.
    pub(crate) fn queued_around(&self, pos: BlockPos) -> bool {
        const STEPS: [[i32; 3]; 7] = [
            [0, 0, 0],
            [0, 1, 0],
            [0, -1, 0],
            [1, 0, 0],
            [-1, 0, 0],
            [0, 0, 1],
            [0, 0, -1],
        ];
        STEPS.iter().any(|step| {
            self.positions.contains_key(&BlockPos {
                x: pos.x + step[0],
                y: pos.y + step[1],
                z: pos.z + step[2],
            })
        })
    }

    fn insert_tick(&mut self, pos: BlockPos, tick: DueTick, key: [i32; 2]) {
        let order = (tick.deadline, tick.priority, tick.sequence);
        let column = self.by_chunk.entry(key).or_default();
        if column
            .first_key_value()
            .is_none_or(|(&first, _)| order < first)
        {
            self.active_revision = None;
        }
        column.insert(order, tick);
        *self.positions.entry(pos).or_insert(0) += 1;
    }

    pub(crate) fn schedule(
        &mut self,
        pos: BlockPos,
        fluid: &Identifier,
        deadline: u64,
        priority: i32,
    ) -> bool {
        let Some(identity) = tick_identity(fluid) else {
            return false;
        };
        self.schedule_resolved(pos, identity, deadline, priority)
    }

    pub(super) fn schedule_resolved(
        &mut self,
        pos: BlockPos,
        (family, flowing): (Fluid, bool),
        deadline: u64,
        priority: i32,
    ) -> bool {
        if !self
            .queued
            .insert((pos, family, flowing, deadline, priority))
        {
            return false;
        }
        let sequence = self.next_sequence;
        let key = [pos.x.div_euclid(16), pos.z.div_euclid(16)];
        if !self.flushed_empty.is_empty() {
            self.flushed_empty.remove(&key);
        }
        self.next_sequence = self
            .next_sequence
            .checked_add(1)
            .expect("fluid tick sequence exhausted");
        let tick = DueTick {
            pos: [pos.x, pos.y, pos.z],
            kind: family,
            flowing,
            deadline,
            priority,
            sequence,
        };
        self.changes.added.push(Some(tick.clone()));
        self.insert_tick(pos, tick, key);
        self.cover(key);
        self.checkpoint_dirty.insert(key, self.drain_epoch);
        true
    }
    pub(super) fn queued_at(&self, pos: BlockPos) -> bool {
        self.positions.contains_key(&pos)
    }
    pub(crate) fn hydrate(&mut self, chunk: &mc_world::Chunk, now: u64) {
        // Re-examine dormant liquid boundaries in covered chunks after recovery.
        // The scan never replaces a deadline already owned by this queue.
        self.runoff.admit(chunk.pos);
        self.hydrate_scheduled(chunk, now);
    }

    #[cfg(test)]
    pub(crate) fn has_pending_runoff_admissions(&self) -> bool {
        self.runoff.has_pending_admissions()
    }

    pub(crate) fn hydrate_scheduled_ticks(
        &mut self,
        key: [i32; 2],
        ticks: &[mc_world::ScheduledFluidTick],
        now: u64,
    ) {
        if !self.cover(key) {
            return;
        }
        self.checkpoint_dirty.insert(key, self.drain_epoch);
        for tick in ticks {
            self.schedule(
                tick.pos,
                &tick.fluid,
                now.saturating_add(tick.trigger_tick),
                tick.priority,
            );
        }
    }

    pub(crate) fn hydrate_scheduled(&mut self, chunk: &mc_world::Chunk, now: u64) {
        self.hydrate_scheduled_ticks(
            [chunk.pos.x, chunk.pos.z],
            chunk.scheduled_fluid_ticks(),
            now,
        );
    }

    fn refresh_heads(&mut self, world: &crate::world::ChunkWorld) {
        if self.active_revision == Some(world.active_revision()) {
            return;
        }
        self.heads.clear();
        self.heads
            .extend(world.active_positions().filter_map(|pos| {
                let key = [pos.x, pos.z];
                let (&first, _) = self.by_chunk.get(&key)?.first_key_value()?;
                world
                    .is_block_active(pos.x, pos.z)
                    .then_some(Reverse((first, key)))
            }));
        self.active_revision = Some(world.active_revision());
    }

    pub(super) fn active_due(&self, now: u64) -> bool {
        self.heads
            .peek()
            .is_some_and(|Reverse((order, _))| order.0 <= now)
    }

    pub(crate) fn drain(
        &mut self,
        now: u64,
        world: &crate::world::ChunkWorld,
        base_limit: usize,
        extra: usize,
    ) -> Vec<DueTick> {
        if self.by_chunk.is_empty() {
            return Vec::new();
        }
        self.drain_epoch = self.drain_epoch.saturating_add(1);
        self.refresh_heads(world);
        let mut ticks = Vec::new();
        let limit = MAX_PER_TICK.min(base_limit + extra);
        let overdue = BASE_BATCH + extra;
        while ticks.len() < limit && self.active_due(now) {
            let Reverse((mut order, key)) = self.heads.pop().expect("active fluid head");
            // Only this column can win until the next competitor's complete
            // (deadline, priority, sequence) key. Rejoin the heap at that cut.
            let competitor = self.heads.peek().map(|Reverse((other, _))| *other);
            let column = self.by_chunk.get_mut(&key).expect("indexed fluid column");
            let start = ticks.len();
            let mut capped = false;
            loop {
                let std::collections::btree_map::Entry::Occupied(entry) = column.entry(order)
                else {
                    unreachable!("indexed fluid order missing from column");
                };
                let [x, y, z] = entry.get().pos;
                if world.block_at(x, y, z).is_none() {
                    // Overlay edits can restore this row without an activation change.
                    self.active_revision = None;
                } else if order.0 < now && ticks.len() == overdue {
                    self.heads.push(Reverse((order, key)));
                    capped = true;
                    break;
                } else {
                    ticks.push(entry.remove());
                }
                let next = column.first_key_value().and_then(|(&first, _)| {
                    if first > order {
                        Some(first)
                    } else {
                        column
                            .range((Excluded(order), Unbounded))
                            .next()
                            .map(|(&k, _)| k)
                    }
                });
                let Some(next) = next else { break };
                if ticks.len() == limit
                    || next.0 > now
                    || competitor.is_some_and(|other| next > other)
                {
                    self.heads.push(Reverse((next, key)));
                    break;
                }
                order = next;
            }
            if column.is_empty() {
                self.by_chunk.remove(&key);
            }
            if ticks.len() > start {
                self.checkpoint_dirty.insert(key, self.drain_epoch);
            }
            if capped {
                break;
            }
        }
        for tick in &ticks {
            let [x, y, z] = tick.pos;
            let pos = BlockPos { x, y, z };
            self.queued
                .remove(&(pos, tick.kind, tick.flowing, tick.deadline, tick.priority));
            if let std::collections::hash_map::Entry::Occupied(mut entry) =
                self.positions.entry(pos)
            {
                *entry.get_mut() -= 1;
                if *entry.get() == 0 {
                    entry.remove();
                }
            }
            if tick.sequence < self.changes.published {
                self.changes.removed.insert(tick.sequence);
            } else {
                self.changes.added[(tick.sequence - self.changes.published) as usize] = None;
            }
        }
        ticks
    }
    /// Return the unstarted suffix without changing deadlines, priority or
    /// insertion order. Only newly scheduled work can follow these rows.
    pub(super) fn defer(&mut self, tick: DueTick) {
        let [x, y, z] = tick.pos;
        let pos = BlockPos { x, y, z };
        assert!(
            self.queued
                .insert((pos, tick.kind, tick.flowing, tick.deadline, tick.priority))
        );
        if tick.sequence < self.changes.published {
            self.changes.removed.remove(&tick.sequence);
        } else {
            self.changes.added[(tick.sequence - self.changes.published) as usize] =
                Some(tick.clone());
        }
        self.insert_tick(pos, tick, [x.div_euclid(16), z.div_euclid(16)]);
    }
    fn cover(&mut self, key: [i32; 2]) -> bool {
        if !self.covered.insert(key) {
            return false;
        }
        if !self.changes.retired.remove(&key) {
            self.changes.covered.push(key);
        }
        true
    }

    /// Only startup can commit a checkpoint before publication of the first
    /// tick. No intervening edits are possible at this synchronous fence.
    pub(crate) fn start_from_checkpoint(&mut self) {
        self.changes = Changes {
            published: self.next_sequence,
            ..Default::default()
        };
    }

    pub(crate) fn journal(
        &mut self,
        entries: &mut Vec<crate::journal::JournalEntry>,
        tick: u64,
        held: u64,
    ) -> Result<(), crate::config::CoreError> {
        let changes = &mut self.changes;
        if !changes.pending(self.next_sequence) {
            return Ok(());
        }
        let mut added = Vec::with_capacity(changes.added.len().min(self.queued.len()));
        for row in changes.added.iter().flatten() {
            let mut row = row.image();
            row.shift_native(held)
                .map_err(|e| crate::config::CoreError::Storage(e.to_string()))?;
            added.push(row);
        }
        let delta = crate::journal::fluid_ticks::Delta {
            tick,
            next_sequence: self.next_sequence,
            added,
            removed: changes.removed.iter().copied().collect(),
            covered: std::mem::take(&mut changes.covered),
            retired: changes.retired.iter().copied().collect(),
        };
        entries.push(crate::journal::JournalEntry::FluidTicks { delta });
        changes.published = self.next_sequence;
        if changes.added.capacity() > MAX_PER_TICK {
            changes.added = Vec::new();
        } else {
            changes.added.clear();
        }
        changes.removed.clear();
        changes.retired.clear();
        Ok(())
    }
    /// Pending empty native projections, including covered columns with no due rows.
    pub(crate) fn pending_clears(&self) -> impl Iterator<Item = ChunkPos> + '_ {
        self.checkpoint_dirty
            .keys()
            .map(|&[x, z]| ChunkPos { x, z })
    }

    pub(crate) fn covers(&self, key: &[i32; 2]) -> bool {
        self.covered.contains(key)
    }

    pub(crate) fn acknowledge_flushed(&mut self, capture: &FluidTickCapture) {
        if self.checkpoint_dirty.is_empty() {
            return;
        }
        let same_queue =
            capture.drain_epoch != u64::MAX && Arc::ptr_eq(&self.owner, &capture.owner);
        for (key, span) in &capture.columns {
            let Some(&touched) = self.checkpoint_dirty.get(key) else {
                continue;
            };
            let matches = match self.by_chunk.get(key) {
                Some(column) => {
                    // Without a later removal only insertions (including defer)
                    // are possible. Equal lengths then prove the rows identical.
                    column.len() == span.len()
                        && ((same_queue && touched <= capture.drain_epoch)
                            || column.values().eq(&capture.rows[span.clone()]))
                }
                None => span.is_empty(),
            };
            if !matches {
                continue;
            }
            self.checkpoint_dirty.remove(key);
            if span.is_empty() && self.covered.contains(key) {
                self.flushed_empty.insert(*key);
            }
        }
    }

    pub(crate) fn evict_flushed(&mut self, mut unloaded_clean: impl FnMut(i32, i32) -> bool) {
        if self.changes.pending(self.next_sequence) {
            return;
        }
        let covered = &mut self.covered;
        let pending = &self.checkpoint_dirty;
        self.flushed_empty.retain(|&[x, z]| {
            if pending.contains_key(&[x, z]) || !unloaded_clean(x, z) {
                return true;
            }
            if covered.remove(&[x, z]) {
                self.changes.retired.insert([x, z]);
            }
            false
        });
    }
}

#[cfg(test)]
#[path = "fluid_ticks/tests.rs"]
mod tests;
