//! Per-tick nearest-target index for mob target search.
//!
//! Bottleneck: every thinking chaser scanned every player, villager and golem
//! target linearly, O(chasers x targets) per tick. Boundary: a grid is built
//! sequentially at most once per tick over an already ordered target table (one
//! grid per target class) and only for a class with enough consumers this tick
//! (otherwise the grid is the plain linear scan, no build cost); it borrows the
//! table, is never persisted and has no authority. Correctness fence:
//! [`TargetGrid::nearest`] returns exactly what the linear first-minimum scan
//! over the table returns (lowest table index among equal scores), provided
//! `score` is `None` for every target farther than `reach` blocks horizontally;
//! the equivalence tests pin this on random layouts. Removal path: replace
//! [`TargetGrid::nearest`] by its linear loop (identical result) and delete this
//! module.

use rustc_hash::FxHashMap as HashMap;

use mc_domain::EntityId;

/// One target: entity id and feet position.
pub type Target = (EntityId, [f64; 3]);

/// Smaller tables are always scanned linearly; indexing them costs more than
/// it saves.
const MIN_INDEXED: usize = 32;

/// A class needs at least this many consumers in a tick before its index is
/// built: below that, the O(n) build costs about what the scans it saves cost.
pub const MIN_CONSUMERS: usize = 8;

/// Bound a dense chunk grid's allocation; sparse layouts keep the hash map.
const DENSE_MAX_CELLS: usize = 1 << 16;

type CellKey = u64;

#[inline]
fn cell_key(cx: i32, cz: i32) -> CellKey {
    (u64::from(cx as u32) << 32) | u64::from(cz as u32)
}

#[inline]
fn cell_pos_key(pos: [f64; 3]) -> CellKey {
    let (cx, cz) = cell(pos);
    cell_key(cx, cz)
}

#[inline]
fn key_x(key: CellKey) -> i32 {
    (key >> 32) as u32 as i32
}

#[inline]
fn key_z(key: CellKey) -> i32 {
    key as u32 as i32
}

struct DenseCells {
    min_x: i32,
    min_z: i32,
    width: usize,
    height: usize,
    slots: Vec<(u32, u32)>,
}

impl DenseCells {
    #[inline]
    fn get(&self, cx: i32, cz: i32) -> Option<(u32, u32)> {
        let dx = i64::from(cx) - i64::from(self.min_x);
        let dz = i64::from(cz) - i64::from(self.min_z);
        if dx < 0 || dz < 0 || dx >= self.width as i64 || dz >= self.height as i64 {
            return None;
        }
        let slot = self.slots[(dx as usize) * self.height + dz as usize];
        (slot.1 != 0).then_some(slot)
    }
}

#[inline]
fn lookup_cell(
    cells: &HashMap<CellKey, (u32, u32)>,
    dense: &Option<DenseCells>,
    cx: i32,
    cz: i32,
) -> Option<(u32, u32)> {
    if let Some(dense) = dense {
        dense.get(cx, cz)
    } else {
        cells.get(&cell_key(cx, cz)).copied()
    }
}

pub struct TargetGrid<'a> {
    table: &'a [Target],
    /// Chunk -> (start, len) into `members`; empty when the table is scanned
    /// linearly or uses the dense grid.
    cells: HashMap<CellKey, (u32, u32)>,
    dense: Option<DenseCells>,
    /// Table indices grouped by chunk, ascending inside a chunk.
    members: Vec<u32>,
    /// Per-tick consumer-cell broad phases; workers only read these slices.
    batches: HashMap<CellKey, Batch>,
    candidates: Vec<u32>,
    #[cfg(any(test, all(feature = "test-helpers", debug_assertions)))]
    queries: std::sync::atomic::AtomicUsize,
}

#[derive(Default)]
struct Batch {
    radius: i32,
    start: usize,
    len: usize,
}

fn cell(pos: [f64; 3]) -> (i32, i32) {
    (
        (pos[0].floor() as i32).div_euclid(16),
        (pos[2].floor() as i32).div_euclid(16),
    )
}

pub fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    let dx = b[0] - a[0];
    let dy = b[1] - a[1];
    let dz = b[2] - a[2];
    length(dx, dy, dz)
}

#[inline(always)]
fn length(dx: f64, dy: f64, dz: f64) -> f64 {
    (dx * dx + dy * dy + dz * dz).sqrt()
}

impl<'a> TargetGrid<'a> {
    /// Plain linear scan of `table`; nothing is built.
    pub fn linear(table: &'a [Target]) -> Self {
        Self {
            table,
            cells: HashMap::default(),
            dense: None,
            members: Vec::new(),
            batches: HashMap::default(),
            candidates: Vec::new(),
            #[cfg(any(test, all(feature = "test-helpers", debug_assertions)))]
            queries: std::sync::atomic::AtomicUsize::new(0),
        }
    }

    /// Index for a class with `consumers` searches this tick.
    pub fn for_consumers(table: &'a [Target], consumers: usize) -> Self {
        if consumers >= MIN_CONSUMERS {
            Self::indexed(table)
        } else {
            Self::linear(table)
        }
    }

    /// Chunk buckets by counting sort: O(n), ascending table index per chunk.
    pub fn indexed(table: &'a [Target]) -> Self {
        if table.len() < MIN_INDEXED {
            return Self::linear(table);
        }
        let mut keys = Vec::with_capacity(table.len());
        let mut min_x = i32::MAX;
        let mut max_x = i32::MIN;
        let mut min_z = i32::MAX;
        let mut max_z = i32::MIN;
        for (_, pos) in table {
            let (x, z) = cell(*pos);
            min_x = min_x.min(x);
            max_x = max_x.max(x);
            min_z = min_z.min(z);
            max_z = max_z.max(z);
            keys.push((x, z));
        }
        let width = i64::from(max_x) - i64::from(min_x) + 1;
        let height = i64::from(max_z) - i64::from(min_z) + 1;
        let area = width.checked_mul(height).unwrap_or(i64::MAX);
        let dense_limit = table.len().saturating_mul(32).clamp(2048, DENSE_MAX_CELLS) as i64;
        if area <= dense_limit {
            let width = width as usize;
            let height = height as usize;
            let mut slots = vec![(0u32, 0u32); width * height];
            for &(x, z) in &keys {
                let sx = (i64::from(x) - i64::from(min_x)) as usize;
                let sz = (i64::from(z) - i64::from(min_z)) as usize;
                slots[sx * height + sz].1 += 1;
            }
            let mut offset = 0u32;
            for slot in &mut slots {
                slot.0 = offset;
                offset += slot.1;
                // Reused as the fill cursor below, ending equal to the count.
                slot.1 = 0;
            }
            let mut members = vec![0u32; table.len()];
            for (index, &(x, z)) in keys.iter().enumerate() {
                let sx = (i64::from(x) - i64::from(min_x)) as usize;
                let sz = (i64::from(z) - i64::from(min_z)) as usize;
                let slot = &mut slots[sx * height + sz];
                members[(slot.0 + slot.1) as usize] = index as u32;
                slot.1 += 1;
            }
            return Self {
                table,
                cells: HashMap::default(),
                dense: Some(DenseCells {
                    min_x,
                    min_z,
                    width,
                    height,
                    slots,
                }),
                members,
                batches: HashMap::default(),
                candidates: Vec::new(),
                #[cfg(any(test, all(feature = "test-helpers", debug_assertions)))]
                queries: std::sync::atomic::AtomicUsize::new(0),
            };
        }
        let mut cells: HashMap<CellKey, (u32, u32)> = HashMap::default();
        for &(x, z) in &keys {
            cells.entry(cell_key(x, z)).or_insert((0, 0)).1 += 1;
        }
        let mut offset = 0;
        for (start, len) in cells.values_mut() {
            *start = offset;
            offset += *len;
            // Reused as the fill cursor below, ending equal to the count.
            *len = 0;
        }
        let mut members = vec![0u32; table.len()];
        for (index, &(x, z)) in keys.iter().enumerate() {
            let (start, filled) = cells
                .get_mut(&cell_key(x, z))
                .expect("every key was counted");
            members[(*start + *filled) as usize] = index as u32;
            *filled += 1;
        }
        Self {
            table,
            cells,
            dense: None,
            members,
            batches: HashMap::default(),
            candidates: Vec::new(),
            #[cfg(any(test, all(feature = "test-helpers", debug_assertions)))]
            queries: std::sync::atomic::AtomicUsize::new(0),
        }
    }

    pub fn table(&self) -> &'a [Target] {
        self.table
    }

    /// Build one conservative candidate list per occupied consumer cell.
    /// Different ranges share the largest cell radius; exact distance and the
    /// caller's acceptance predicate still run independently for every mob.
    /// Empty classes do not allocate or walk consumer cells.
    pub fn batch(&mut self, queries: impl Iterator<Item = ([f64; 3], f64)>) {
        if self.table.is_empty() {
            return;
        }
        for (pos, reach) in queries {
            let radius = ((reach / 16.0).ceil() as i32).max(0);
            let batch = self.batches.entry(cell_pos_key(pos)).or_default();
            batch.radius = batch.radius.max(radius);
        }
        let has_cells = self.dense.is_some() || !self.cells.is_empty();
        for (&key, batch) in &mut self.batches {
            batch.start = self.candidates.len();
            let radius = batch.radius;
            let side = 2 * i64::from(radius) + 1;
            if !has_cells || side.saturating_mul(side) >= self.table.len() as i64 {
                let cx = key_x(key);
                let cz = key_z(key);
                self.candidates
                    .extend(
                        self.table
                            .iter()
                            .enumerate()
                            .filter_map(|(index, (_, pos))| {
                                let (x, z) = cell(*pos);
                                ((i64::from(x) - i64::from(cx)).abs() <= i64::from(radius)
                                    && (i64::from(z) - i64::from(cz)).abs() <= i64::from(radius))
                                .then_some(index as u32)
                            }),
                    );
            } else {
                let cx = key_x(key);
                let cz = key_z(key);
                for dz in -radius..=radius {
                    for dx in -radius..=radius {
                        if let Some((start, len)) =
                            lookup_cell(&self.cells, &self.dense, cx + dx, cz + dz)
                        {
                            self.candidates.extend_from_slice(
                                &self.members[start as usize..(start + len) as usize],
                            );
                        }
                    }
                }
            }
            batch.len = self.candidates.len() - batch.start;
        }
    }

    #[cfg(any(test, feature = "test-helpers"))]
    pub fn batch_count(&self) -> usize {
        self.batches.len()
    }

    #[cfg(any(test, all(feature = "test-helpers", debug_assertions)))]
    pub fn query_count(&self) -> usize {
        self.queries.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Table index and score of the lowest-score target (lowest index among
    /// equal scores). `score` returns `None` to reject a target and MUST
    /// reject every target more than `reach` blocks away horizontally.
    pub fn nearest(
        &self,
        from: [f64; 3],
        reach: f64,
        mut score: impl FnMut(&Target) -> Option<f64>,
    ) -> Option<(usize, f64)> {
        if self.table.is_empty() {
            return None;
        }
        #[cfg(any(test, all(feature = "test-helpers", debug_assertions)))]
        self.queries
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let mut best: Option<(usize, f64)> = None;
        let radius = ((reach / 16.0).ceil() as i32).max(0);
        if let Some(batch) = self.batches.get(&cell_pos_key(from))
            && radius <= batch.radius
        {
            for &member in &self.candidates[batch.start..batch.start + batch.len] {
                let index = member as usize;
                if let Some(value) = score(&self.table[index])
                    && best.is_none_or(|(at, lowest)| {
                        value < lowest || (value == lowest && index < at)
                    })
                {
                    best = Some((index, value));
                }
            }
            return best;
        }
        let side = 2 * i64::from(radius) + 1;
        if (self.dense.is_none() && self.cells.is_empty())
            || side.saturating_mul(side) >= self.table.len() as i64
        {
            for (index, target) in self.table.iter().enumerate() {
                if let Some(value) = score(target)
                    && best.is_none_or(|(_, lowest)| value < lowest)
                {
                    best = Some((index, value));
                }
            }
            return best;
        }
        let (cx, cz) = cell(from);
        for dz in -radius..=radius {
            for dx in -radius..=radius {
                let Some((start, len)) = lookup_cell(&self.cells, &self.dense, cx + dx, cz + dz)
                else {
                    continue;
                };
                for &member in &self.members[start as usize..(start + len) as usize] {
                    let index = member as usize;
                    if let Some(value) = score(&self.table[index])
                        && best.is_none_or(|(at, lowest)| {
                            value < lowest || (value == lowest && index < at)
                        })
                    {
                        best = Some((index, value));
                    }
                }
            }
        }
        best
    }

    /// Nearest accepted target within `range` blocks (3D distance).
    pub fn nearest_within(
        &self,
        from: [f64; 3],
        range: f64,
        accept: impl Fn(&Target) -> bool,
    ) -> Option<(usize, f64)> {
        // Keep ties: indexed iteration can encounter the earlier table entry last.
        // A farther candidate cannot win, so skip expensive visibility predicates.
        let mut limit = range;
        self.nearest(from, range, |target| {
            let dist = distance(from, target.1);
            if dist <= limit && accept(target) {
                limit = dist;
                Some(dist)
            } else {
                None
            }
        })
    }

    /// Whether any target satisfies a predicate bounded by horizontal `reach`.
    /// Unlike nearest-target selection, existence queries stop at the first hit.
    pub fn any(
        &self,
        from: [f64; 3],
        reach: f64,
        mut accepts: impl FnMut(&Target) -> bool,
    ) -> bool {
        let radius = ((reach / 16.0).ceil() as i32).max(0);
        let side = 2 * i64::from(radius) + 1;
        if (self.dense.is_none() && self.cells.is_empty())
            || side.saturating_mul(side) >= self.table.len() as i64
        {
            return self.table.iter().any(accepts);
        }
        let (cx, cz) = cell(from);
        if let Some(batch) = self.batches.get(&cell_key(cx, cz))
            && batch.radius == radius
        {
            return self.candidates[batch.start..batch.start + batch.len]
                .iter()
                .any(|&index| accepts(&self.table[index as usize]));
        }
        for dz in -radius..=radius {
            for dx in -radius..=radius {
                let Some((start, len)) = lookup_cell(&self.cells, &self.dense, cx + dx, cz + dz)
                else {
                    continue;
                };
                if self.members[start as usize..(start + len) as usize]
                    .iter()
                    .any(|&index| accepts(&self.table[index as usize]))
                {
                    return true;
                }
            }
        }
        false
    }
}

const LANES: usize = 8;
// Bound per-worker stack use. Other sizes keep the existing exact grid scan.
const MAX_RANKED: usize = 128;

/// Transpose the grid's existing indices on the stack. Neither padded lanes nor
/// unordered distances pass the mask. Keep the scalar subtraction, sum order
/// and sqrt: comparing squared distances can change a rounded tie.
fn score_packet(
    table: &[Target],
    members: &[u32],
    from: [f64; 3],
    range: f64,
) -> ([f64; LANES], u8) {
    let mut x = [0.0; LANES];
    let mut y = [0.0; LANES];
    let mut z = [0.0; LANES];
    for (lane, &member) in members.iter().enumerate() {
        [x[lane], y[lane], z[lane]] = table[member as usize].1;
    }
    let mut distances = [0.0; LANES];
    let mut mask = 0u8;
    for lane in 0..LANES {
        let dx = x[lane] - from[0];
        let dy = y[lane] - from[1];
        let dz = z[lane] - from[2];
        let d = length(dx, dy, dz);
        distances[lane] = d;
        mask |= u8::from(d <= range) << lane;
    }
    (distances, mask & (u8::MAX >> (LANES - members.len())))
}

#[inline(never)]
fn ranked_visible(
    table: &[Target],
    members: &[u32],
    from: [f64; 3],
    range: f64,
    accept: impl Fn(&Target) -> bool,
) -> Nearest {
    // The scalar sqrt of a sum of squares is nonnegative (including +0).
    // After the range mask removed NaNs, unsigned bits therefore sort in
    // exactly distance order, with the original table index breaking ties.
    let mut hits = [(0u64, 0u32); MAX_RANKED];
    let mut count = 0;
    let mut first = 0;
    for packet in members.chunks(LANES) {
        let (distances, mut mask) = score_packet(table, packet, from, range);
        while mask != 0 {
            let lane = mask.trailing_zeros() as usize;
            let hit = (distances[lane].to_bits(), packet[lane]);
            hits[count] = hit;
            if hit < hits[first] {
                first = count;
            }
            count += 1;
            mask &= mask - 1;
        }
    }
    if count == 0 {
        return None;
    }
    // Open sight needs one ray and no sort. If blocked, remove the rejected
    // minimum before ranking the rest. NaNs never enter the compacted prefix.
    let (distance, index) = hits[first];
    let target = &table[index as usize];
    if accept(target) {
        return Some((*target, f64::from_bits(distance)));
    }
    hits.swap(first, count - 1);
    let remaining = &mut hits[..count - 1];
    remaining.sort_unstable();
    for &(distance, index) in remaining.iter() {
        let target = &table[index as usize];
        if accept(target) {
            return Some((*target, f64::from_bits(distance)));
        }
    }
    None
}

/// Running nearest across target classes visited in chain order.
pub type Nearest = Option<(Target, f64)>;

impl TargetGrid<'_> {
    /// Like `consider`, but only for **pure**, order-independent visibility
    /// predicates. No RNG, observation budgets or mutable world reads. Generic
    /// callbacks retain their original visitation order through `consider`.
    #[inline]
    pub fn consider_visible(
        &self,
        best: &mut Nearest,
        from: [f64; 3],
        range: f64,
        accept: impl Fn(&Target) -> bool,
    ) {
        if self.table.len() >= LANES
            && let Some(batch) = self.batches.get(&cell_pos_key(from))
            && (LANES..=MAX_RANKED).contains(&batch.len)
            && ((range / 16.0).ceil() as i32).max(0) <= batch.radius
        {
            #[cfg(any(test, all(feature = "test-helpers", debug_assertions)))]
            self.queries
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let members = &self.candidates[batch.start..batch.start + batch.len];
            if let Some(hit) = ranked_visible(self.table, members, from, range, accept)
                && best.is_none_or(|(_, distance)| hit.1 < distance)
            {
                *best = Some(hit);
            }
        } else {
            self.consider(best, from, range, accept);
        }
    }

    /// Fold this class into `best`: a later class only replaces an earlier
    /// hit when strictly nearer, so ties keep chain order then table order,
    /// exactly like one linear strict-`<` scan over the concatenated tables.
    pub fn consider(
        &self,
        best: &mut Nearest,
        from: [f64; 3],
        range: f64,
        accept: impl Fn(&Target) -> bool,
    ) {
        if let Some((index, dist)) = self.nearest_within(from, range, accept)
            && best.is_none_or(|(_, lowest)| dist < lowest)
        {
            *best = Some((self.table[index], dist));
        }
    }
}
