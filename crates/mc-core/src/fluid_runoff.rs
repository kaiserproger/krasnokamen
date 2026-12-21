//! Scheduled finite hydraulics. The queue owns deadlines and durable ordering;
//! this scratch space only prevents using one wave's inflow twice.
use super::hydro::{BUCKET, FlowStats, LAYER};
use super::ticks::BASE_BATCH;
use super::{
    BlockPos, Flow, Fluid, SIDES, TickState, contact, downhill_sides, fluid_at, hydro, offset,
    opening, opening_with_block, scheduled_fluid_with_block, set, spread_into_with_block,
    update_bubble_column, vessel_active, vessel_active_with_block,
};
use crate::tick_control::BASE_FLOW_VISITS;
use mc_domain::EntityId;
use mc_world::ChunkPos;
use rustc_hash::FxHashSet;

#[path = "fluid_runoff_admission.rs"]
mod admission;
#[path = "fluid_runoff_faces.rs"]
mod faces;
#[path = "fluid_runoff_inlets.rs"]
pub(super) mod inlets;
#[path = "fluid_runoff_lake.rs"]
mod lake;
#[path = "fluid_runoff_payments.rs"]
mod payments;
use admission::Admissions;
use lake::{DIRECTIONS, Lake};

const DOWN: [i32; 3] = [0, -1, 0];
const UP: [i32; 3] = [0, 1, 0];
const WINDOW: usize = 64;
const FRONT: usize = 4;
const MAX_HEAD: usize = 32;
// Grow selection more slowly than the search budget. An admitted row also
// costs a queue removal, reactions and gravity, even when later deferred.
const VISITS_PER_EXTRA_ROW: usize = 32;

#[derive(Debug, Default)]
pub(super) struct Runoff {
    admissions: Admissions,
    // At most four horizontal contacts per visited pipe cell. Reuse the
    // scratch only for pressure; a surface bank never registers an inlet.
    cold_pipes: Vec<inlets::Seam>,
    faces: faces::Faces,
    used: FxHashSet<BlockPos>,
    visits: usize,
}

fn chunk(p: BlockPos) -> ChunkPos {
    ChunkPos {
        x: p.x.div_euclid(16),
        z: p.z.div_euclid(16),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Cell {
    pos: BlockPos,
    q: u16,
}

impl Cell {
    fn at(s: &TickState, pos: BlockPos, kind: Fluid) -> Option<Self> {
        let block = s.world.block_at(pos.x, pos.y, pos.z)?;
        Self::at_with_block(s, pos, kind, block)
    }
    fn at_with_block(s: &TickState, pos: BlockPos, kind: Fluid, block: u32) -> Option<Self> {
        Some(Self {
            pos,
            q: hydro::free_with_block(s, pos, kind, block)?,
        })
    }
}

#[derive(Debug, Clone, Copy)]
struct Outlet {
    cell: Cell,
    wash: Option<u32>,
    capacity: u16,
}

impl Outlet {
    fn at_with_block(
        s: &TickState,
        from: Cell,
        pos: BlockPos,
        kind: Fluid,
        block: u32,
    ) -> Option<Self> {
        let (cell, wash) = if let Some(cell) = Cell::at_with_block(s, pos, kind, block) {
            if pos.y == from.pos.y {
                // A lateral head is already free stock. Its face to bare
                // fluid or air is fully open, including a sub-layer film.
                return Some(Self {
                    cell,
                    wash: None,
                    capacity: from.q,
                });
            }
            // A full lower cell has no room, regardless of the approach.
            if cell.q == BUCKET {
                return None;
            }
            (cell, None)
        } else {
            let Flow::Wash(id) = spread_into_with_block(s, kind, block)? else {
                return None;
            };
            (Cell { pos, q: 0 }, Some(id))
        };
        // A dry front can pass at most what was already on its approach.
        // Water due to arrive here during equalisation is not yet available.
        let capacity = opening_with_block(s, from.pos, pos, block).capacity(from.q);
        (capacity > 0).then_some(Self {
            cell,
            wash,
            capacity,
        })
    }
    fn ready(self, s: &mut TickState, spawned: &mut Vec<EntityId>) -> bool {
        self.wash
            .is_none_or(|id| s.pop_block_loot(self.cell.pos, id, spawned))
    }
}

type Writes = Vec<(BlockPos, u32)>;

fn scheduled_with_block(
    s: &TickState,
    tick: &super::ticks::DueTick,
) -> Option<(BlockPos, Fluid, u32)> {
    let [x, y, z] = tick.pos;
    let pos = BlockPos { x, y, z };
    let block = s.world.block_at(x, y, z)?;
    let (kind, level) = scheduled_fluid_with_block(s, pos, block)?;
    (kind == tick.kind && (level != 0) == tick.flowing && vessel_active_with_block(s, pos, block))
        .then_some((pos, kind, block))
}

fn scheduled(s: &TickState, tick: &super::ticks::DueTick) -> Option<(BlockPos, Fluid)> {
    scheduled_with_block(s, tick).map(|(pos, kind, _)| (pos, kind))
}

fn account(stats: &mut FlowStats, kind: Fluid, moved: u32) {
    match kind {
        Fluid::Water => stats.water_moved_q += u64::from(moved),
        Fluid::Lava => stats.lava_moved_q += u64::from(moved),
    }
}

impl Runoff {
    pub(super) fn admit(&mut self, pos: ChunkPos) {
        self.admissions.request(pos, true);
    }
    pub(super) fn evict(&mut self, chunks: &[ChunkPos], inlets: &mut inlets::Inlets) {
        self.admissions.evict(chunks, inlets);
    }

    #[cfg(test)]
    pub(super) fn has_pending_admissions(&self) -> bool {
        self.admissions.has_pending()
    }

    // The row passed the initial filter, but a subsequent wash withdrew
    // its column. Already spent endpoints never regain an old deadline.
    fn withdrawn(&self, s: &TickState, [x, y, z]: [i32; 3]) -> bool {
        s.world.write_refused(x, z) && !self.used.contains(&BlockPos { x, y, z })
    }

    pub(super) fn step(
        &mut self,
        s: &mut TickState,
        writes: &mut Writes,
        spawned: &mut Vec<EntityId>,
    ) {
        self.used.clear();
        self.visits = 0;
        let extra = s.tick_control.flow_extra_visits(s.dimension);
        let visits = BASE_FLOW_VISITS + extra;
        let rows = extra / VISITS_PER_EXTRA_ROW;
        self.admissions.scan(s);
        let now = super::now(s);
        let mut due = s.fluid_ticks.drain(now, &s.world, BASE_BATCH, rows);
        let mut limited = due.len() == BASE_BATCH + rows && s.fluid_ticks.active_due(now);
        // A replaced cell can still have a due row of the same fluid type
        // from a previous fill. This tick's deposits get their own deadline
        // when the block owner schedules the final writes, never that old one.
        if !due.is_empty() {
            self.used.extend(writes.iter().filter_map(|&(pos, id)| {
                s.registry.materials.classify(id).is_fluid().then_some(pos)
            }));
        }
        let mut stats = FlowStats {
            flow_admitted: due.len() as u64,
            ..Default::default()
        };
        // Stable compaction keeps the queue's deadline/priority/sequence order.
        // No flow can supply an earlier phase, even when both endpoints are due.
        let writes_start = writes.len();
        due.retain(|tick| {
            let Some((pos, kind, id)) = scheduled_with_block(s, tick) else {
                let [x, y, z] = tick.pos;
                let pos = BlockPos { x, y, z };
                if s.world.is_block_active(x.div_euclid(16), z.div_euclid(16))
                    && !s
                        .border
                        .is_within_bounds(f64::from(x) + 0.5, f64::from(z) + 0.5)
                    && let Some(block) = s.world.block_at(x, y, z)
                    && scheduled_fluid_with_block(s, pos, block).is_some_and(|(fluid, level)| {
                        fluid == tick.kind && (level != 0) == tick.flowing
                    })
                {
                    self.admissions.border_wait(pos, chunk(pos));
                }
                return false;
            };
            if self.used.contains(&pos) {
                return false;
            }
            !self.react(s, pos, id, kind, writes)
        });
        // A falling lava contact is due on the lava clock, never the water
        // clock. Reserve its displaced coolant before any ordinary descent.
        due.retain(|tick| {
            if tick.kind != Fluid::Lava {
                return true;
            }
            let Some((pos, _)) = scheduled(s, tick) else {
                return false;
            };
            let below = offset(pos, DOWN);
            if !self.used.contains(&below) && contact::pay(s, pos, below, writes) {
                self.used.insert(pos);
                self.used.insert(below);
                return false;
            }
            true
        });
        let unchanged = writes.len() == writes_start;
        due.retain(|tick| {
            let (pos, kind, block) = if unchanged {
                let [x, y, z] = tick.pos;
                let pos = BlockPos { x, y, z };
                let Some(block) = s.world.block_at(x, y, z) else {
                    return self.withdrawn(s, tick.pos);
                };
                (pos, tick.kind, block)
            } else {
                let Some(valid) = scheduled_with_block(s, tick) else {
                    // Keep ownership until the final pass can return the image.
                    return self.withdrawn(s, tick.pos);
                };
                valid
            };
            self.retain_descent(s, (pos, kind, block), writes, spawned, &mut stats)
        });
        // Only pressure and lateral searches can exhaust the visit budget.
        // Return their untouched suffix with the original absolute deadlines.
        let mut search_floor = 0;
        self.faces.invalidate();
        let mut lake = None;
        let mut survey = due.len() * (2 * WINDOW) > visits;
        let mut remaining = due.into_iter();
        while let Some(tick) = remaining.next() {
            // Gravity kept only admitted wet heads or withdrawn rows. Every
            // intervening payment marks its endpoints before the next head,
            // even for a change of stock invisible on the wire. Failures are
            // sticky for this wave. Neither fact applies to an unread suffix.
            let [x, y, z] = tick.pos;
            let pos = BlockPos { x, y, z };
            if self.used.contains(&pos) {
                continue;
            }
            if s.world.write_refused(x, z) {
                s.fluid_ticks.defer(tick);
                stats.flow_deferred += 1;
                continue;
            }
            let kind = tick.kind;
            debug_assert_eq!(scheduled(s, &tick), Some((pos, kind)));
            let Some(source) = Cell::at(s, pos, kind) else {
                continue;
            };
            let below = offset(pos, DOWN);
            if source.q < LAYER || self.used.contains(&below) {
                continue;
            }
            let Some(below_block) = s.world.block_at(below.x, below.y, below.z) else {
                continue;
            };
            if !hydro::active_in_column_with_block(s, below, below_block)
                || descent_to_with_block(s, pos, below, kind, below_block).is_some()
            {
                continue;
            }
            let pressurised =
                kind == Fluid::Water && Self::has_head_with_block(s, pos, below, below_block);
            // Start no earlier than the first pressure query. A transfer
            // (including q-only), a spent pipe or a reserved pool leaves
            // used cells for the rest of this wave: never reuse across one.
            if !self.used.is_empty() || kind != Fluid::Water {
                lake = None;
                survey = false;
            } else if survey && pressurised {
                lake = Some(Lake::new(source));
                survey = false;
            }
            if lake.as_ref().is_some_and(|proof| proof.settled(pos)) {
                continue;
            }
            // A failed pipe search can still need a complete surface search.
            // Never split either window, or let a cheaper row overtake it.
            let reserve = if pressurised { 2 * WINDOW } else { WINDOW };
            let required = self.visits + reserve;
            if required > visits {
                limited = true;
                stats.flow_deferred += 1 + remaining.len() as u64;
                for pending in std::iter::once(tick).chain(remaining) {
                    s.fluid_ticks.defer(pending);
                }
                break;
            }
            // A short search still needs permission to start a full window
            // next time. These windows overlap; unused space is not a visit.
            search_floor = search_floor.max(required);
            let reserved = self.used.len();
            let moved = if pressurised && let Some((to, q)) = self.pressure(s, source, &mut lake) {
                self.transfer(s, source, to, kind, q, writes)
            } else {
                self.pool(s, source, kind, writes, spawned, &mut lake)
            };
            // No more probes follow a reservation within a search. Between
            // searches `used` only grows, even when a level pool moves no water.
            if moved != 0 || self.used.len() != reserved {
                self.faces.invalidate();
            }
            account(&mut stats, kind, moved);
        }
        stats.flow_completed = stats.flow_admitted - stats.flow_deferred;
        // Extra selection and searches share one grant. Even replaced cells
        // can spend the former without a single lateral visit. Price the
        // larger claim for feedback only; keep physical visit counts intact.
        let extra_rows = (stats.flow_admitted as usize).saturating_sub(BASE_BATCH);
        let charge = self
            .visits
            .max(search_floor)
            .max(BASE_FLOW_VISITS + extra_rows * VISITS_PER_EXTRA_ROW);
        s.tick_control.finish_flow(s.dimension, charge, limited);
        s.world.hydro.record(s.tick, stats);
    }

    fn react(
        &self,
        s: &mut TickState,
        pos: BlockPos,
        id: u32,
        kind: Fluid,
        writes: &mut Writes,
    ) -> bool {
        if kind == Fluid::Lava {
            return super::harden_lava(s, pos, id, writes);
        }
        // scheduled() just admitted this source. A bubble change exits
        // immediately; otherwise the same free stock gates side reactions.
        let stock = hydro::free_with_block(s, pos, kind, id);
        if let Some(new) = update_bubble_column(s, pos, id, stock == Some(BUCKET))
            && new != id
        {
            set(s, writes, pos, new);
            return true;
        }
        if !stock.is_some_and(|q| q >= LAYER) {
            return false;
        }
        for step in [DOWN, SIDES[0], SIDES[1], SIDES[2], SIDES[3]] {
            let at = offset(pos, step);
            // A water or air neighbour cannot react. Check every other
            // target for activity, protection and quarantine before use.
            let Some(block) = s.world.block_at(at.x, at.y, at.z) else {
                continue;
            };
            if block == s.registry.states.air
                || s.registry.states.water_levels.contains(&block)
                || !vessel_active_with_block(s, at, block)
            {
                continue;
            }
            if s.registry.states.lava_levels.contains(&block) {
                if contact::pay(s, at, pos, writes)
                    && hydro::free(s, pos, kind).is_none_or(|q| q < LAYER)
                {
                    return true;
                }
            } else if let Some(hardened) = mc_placement::concrete(&s.registry.blocks, block) {
                set(s, writes, at, hardened);
            }
        }
        false
    }

    fn retain_descent(
        &mut self,
        s: &mut TickState,
        (pos, kind, block): (BlockPos, Fluid, u32),
        writes: &mut Writes,
        spawned: &mut Vec<EntityId>,
        stats: &mut FlowStats,
    ) -> bool {
        if self.used.contains(&pos) {
            return false;
        }
        let Some(source) = Cell::at_with_block(s, pos, kind, block) else {
            return false;
        };
        if source.q == 0 {
            return false;
        }
        let below = offset(pos, DOWN);
        if self.used.contains(&below) {
            return false;
        }
        let Some(out) = descent(s, pos, kind) else {
            return source.q >= LAYER;
        };
        let limit = if kind == Fluid::Water {
            BUCKET
        } else {
            BUCKET / 4
        };
        let q = source
            .q
            .min(out.capacity)
            .min(BUCKET - out.cell.q)
            .min(limit);
        if q > 0 && (out.wash.is_none() || q >= LAYER) && out.ready(s, spawned) {
            let moved = self.transfer(s, source, out.cell, kind, q, writes);
            account(stats, kind, moved);
        }
        false
    }

    /// An unavailable face never acts as a sink. Its original column is
    /// rediscovered on activation, even if the other side was completely dry.
    fn unspent(&mut self, s: &TickState, from: BlockPos, to: BlockPos, pipe: bool) -> bool {
        let target = chunk(to);
        // Every search head has already been admitted. A vertical step
        // or an interior edge cannot leave its active column.
        let owner = chunk(from);
        if owner != target && !s.world.is_block_active(target.x, target.z) {
            let seam = self.admissions.wait(target, owner);
            if pipe && self.cold_pipes.last() != Some(&seam) {
                self.cold_pipes.push(seam);
            }
            return false;
        }
        if !s
            .border
            .is_within_bounds(f64::from(to.x) + 0.5, f64::from(to.z) + 0.5)
        {
            let states = &s.registry.states;
            let open = s
                .world
                .block_at(to.x, to.y, to.z)
                .is_some_and(|block| block == states.air || fluid_at(states, block).is_some());
            if open {
                self.admissions.border_wait(to, owner);
            }
            return false;
        }
        !self.used.contains(&to)
    }

    fn available(&mut self, s: &TickState, from: BlockPos, to: BlockPos) -> bool {
        self.unspent(s, from, to, true) && vessel_active(s, to)
    }

    fn transfer(
        &mut self,
        s: &mut TickState,
        a: Cell,
        b: Cell,
        kind: Fluid,
        q: u16,
        writes: &mut Writes,
    ) -> u32 {
        self.used.insert(a.pos);
        self.used.insert(b.pos);
        hydro::write(s, a.pos, kind, a.q - q, writes);
        hydro::write(s, b.pos, kind, b.q + q, writes);
        u32::from(q)
    }

    fn has_head(s: &TickState, p: BlockPos, below: BlockPos) -> bool {
        s.world
            .block_at(below.x, below.y, below.z)
            .is_some_and(|block| Self::has_head_with_block(s, p, below, block))
    }

    fn has_head_with_block(s: &TickState, p: BlockPos, below: BlockPos, below_block: u32) -> bool {
        hydro::free_with_block(s, below, Fluid::Water, below_block) == Some(BUCKET)
            && Self::surface(s, p)
    }

    fn surface(s: &TickState, p: BlockPos) -> bool {
        !hydro::free(s, offset(p, UP), Fluid::Water).is_some_and(|q| q >= LAYER)
    }

    /// Communicating vessels: only the two free surfaces change. The path
    /// between them must be full all the way through, below the donor, and
    /// unused this wave. Never infer head through an air gap or a waterfall.
    fn pressure(
        &mut self,
        s: &mut TickState,
        source: Cell,
        lake: &mut Option<Lake>,
    ) -> Option<(Cell, u16)> {
        if lake.as_ref().is_some_and(|proof| !proof.same_head(source)) {
            *lake = None;
        }
        let first = offset(source.pos, DOWN);
        if !self.available(s, source.pos, first) {
            return None;
        }
        // The donor has at least one layer. Each pipe cell is full free
        // water; free receivers are bare water or air, never a carrier.
        // Every shared face is therefore open for the entire one-layer cap.
        // A bit identifies one queue entry, not just an occupied coordinate.
        // All points are less than MAX_HEAD steps from the source, so two
        // different values on one axis cannot wrap to the same index.
        const { assert!(WINDOW <= u64::BITS as usize) };
        const WIDTH: usize = 2 * MAX_HEAD;
        let axes = |p: BlockPos| [p.x, p.y, p.z].map(|v| v.rem_euclid(WIDTH as i32) as usize);
        let [mut xs, mut ys, mut zs] = [[0u64; WIDTH]; 3];
        let [x, y, z] = axes(first);
        xs[x] = 1;
        ys[y] = 1;
        zs[z] = 1;
        let mut queue = [(first, 0usize, 1usize); WINDOW];
        let mut tail = 1;
        let mut head = 0;
        while head < tail {
            let (p, _, depth) = queue[head];
            self.visits += 1;
            let mask = Lake::visit(lake, s, p);
            let above = offset(p, UP);
            // Each shared bit names one full pipe in this very search.
            // It cannot receive a payment from below.
            let [x, y, z] = axes(p);
            let vertical = xs[x] & zs[z];
            let up_free = vertical & ys[(y + 1) % WIDTH] == 0;
            if mask.is_none()
                && above != source.pos
                && up_free
                && let Some(to) = self.pipe_cell(s, p, above)
                && to.q < BUCKET
            {
                let difference = (source.pos.y - above.y) * i32::from(BUCKET) + i32::from(source.q)
                    - i32::from(to.q);
                let q = (difference / 2).clamp(0, i32::from(LAYER)) as u16;
                let q = q.min(BUCKET - to.q);
                if q > 0 && to.q + q >= LAYER && Self::surface(s, above) {
                    self.cold_pipes.clear();
                    let mut i = head;
                    loop {
                        self.used.insert(queue[i].0);
                        if i == 0 {
                            break;
                        }
                        i = queue[i].1;
                    }
                    return Some((to, q));
                }
            }
            if depth + 1 < MAX_HEAD && tail < WINDOW {
                // Opposite faces share a line of FIFO bits. The six targets are
                // distinct, so inserting one cannot close another in this row.
                let east_west = ys[y] & zs[z];
                let north_south = xs[x] & ys[y];
                let free = u8::from(vertical & ys[(y + WIDTH - 1) % WIDTH] == 0)
                    | (u8::from(east_west & xs[(x + 1) % WIDTH] == 0) << 1)
                    | (u8::from(east_west & xs[(x + WIDTH - 1) % WIDTH] == 0) << 2)
                    | (u8::from(north_south & zs[(z + 1) % WIDTH] == 0) << 3)
                    | (u8::from(north_south & zs[(z + WIDTH - 1) % WIDTH] == 0) << 4)
                    | (u8::from(up_free && above.y < source.pos.y) << 5);
                let mut pending = free & mask.unwrap_or(u8::MAX);
                while pending != 0 && tail < WINDOW {
                    let n = offset(p, DIRECTIONS[pending.trailing_zeros() as usize]);
                    pending &= pending - 1;
                    if mask.is_none() && self.pipe_cell(s, p, n).is_none_or(|cell| cell.q != BUCKET)
                    {
                        continue;
                    }
                    let [x, y, z] = axes(n);
                    let bit = 1u64 << tail;
                    xs[x] |= bit;
                    ys[y] |= bit;
                    zs[z] |= bit;
                    queue[tail] = (n, head, depth + 1);
                    tail += 1;
                }
            }
            head += 1;
        }
        s.world.hydro.inlets.remember(source.pos, &self.cold_pipes);
        self.cold_pipes.clear();
        None
    }
}

fn descent(s: &TickState, p: BlockPos, kind: Fluid) -> Option<Outlet> {
    let below = offset(p, DOWN);
    let block = s.world.block_at(below.x, below.y, below.z)?;
    if !vessel_active_with_block(s, below, block) {
        return None;
    }
    descent_to_with_block(s, p, below, kind, block)
}

fn descent_to(s: &TickState, p: BlockPos, below: BlockPos, kind: Fluid) -> Option<Outlet> {
    let block = s.world.block_at(below.x, below.y, below.z)?;
    descent_to_with_block(s, p, below, kind, block)
}

fn descent_to_with_block(
    s: &TickState,
    p: BlockPos,
    below: BlockPos,
    kind: Fluid,
    block: u32,
) -> Option<Outlet> {
    Outlet::at_with_block(s, Cell { pos: p, q: BUCKET }, below, kind, block)
}

/// Equalization kernel. Columns are in wet-front order; the owner handles
/// changed lanes only. A draining reach retreats instead of splitting its
/// remaining visible layer into many invisible, immobile films.
fn distribute(stock: &[u16], total: u32, after: &mut [u16]) {
    let wet = (total / u32::from(LAYER)).clamp(1, stock.len() as u32) as usize;
    let base = (total / wet as u32) as u16;
    let mut extra = total % wet as u32;
    let mut higher = stock[..wet].iter().filter(|&&q| q > base).count() as u32;
    // A stable set of 1-q differences must not circulate between neighbours.
    for (&before, result) in stock[..wet].iter().zip(after.iter_mut()) {
        let one = extra > 0 && (before > base || higher < extra);
        extra -= u32::from(one);
        higher -= u32::from(before > base);
        *result = base + u16::from(one);
    }
    after[wet..].fill(0);
}

impl Runoff {
    /// Only previously wet, supported cells transmit lateral head. No outlet
    /// becomes the route to a second outlet in the same step.
    fn pool(
        &mut self,
        s: &mut TickState,
        source: Cell,
        kind: Fluid,
        writes: &mut Writes,
        spawned: &mut Vec<EntityId>,
        lake: &mut Option<Lake>,
    ) -> u32 {
        let mut positions = [source.pos; WINDOW + FRONT];
        let mut stock = [source.q; WINDOW + FRONT];
        let mut head = 0;
        let mut n = 1;
        let mut total = u32::from(source.q);
        let mut banks = [None; FRONT];
        let mut spills = [None; FRONT];
        let mut boundary = None;
        let mut cuts = [None; FRONT];
        let mut feeds = [None; FRONT];
        let mut waiting_drop = false;
        let mut washable = false;
        // Track even the banks beyond the bounded outlet list. A cut,
        // constriction or spill may behave differently from another inlet.
        let mut exit_cost = u32::MAX;
        let phase = (super::now(s) / kind.delay(s.dimension)) as usize;
        // The wet frontier is local until it actually conducts or settles.
        // A candidate is at most WINDOW steps from any earlier wet cell,
        // including the probe one past a full window. Keep both axes exact.
        const SIDE: usize = 2 * WINDOW;
        const { assert!(SIDE <= u128::BITS as usize) };
        let address = |p: BlockPos| {
            (
                p.z.rem_euclid(SIDE as i32) as usize,
                1u128 << p.x.rem_euclid(SIDE as i32),
            )
        };
        let mut wet = [0u128; SIDE];
        let (row, bit) = address(source.pos);
        wet[row] = bit;
        while head < n {
            let cell = Cell {
                pos: positions[head],
                q: stock[head],
            };
            head += 1;
            self.visits += 1;
            if let Some(mask) = Lake::visit(lake, s, cell.pos) {
                // Only identical stock, full capacity and no drops. On the
                // first unproved head the normal owner resumes in this order.
                let sides = mask >> 1; // skip DOWN
                for (i, step) in SIDES.into_iter().enumerate() {
                    let at = offset(cell.pos, step);
                    let (row, bit) = address(at);
                    if n < WINDOW
                        && sides & (1 << i) != 0
                        && wet[row] & bit == 0
                        && !self.used.contains(&at)
                    {
                        wet[row] |= bit;
                        total += u32::from(cell.q);
                        positions[n] = at;
                        stock[n] = cell.q;
                        n += 1;
                    }
                }
                continue;
            }
            let mut open = 0;
            let mut edges = [None; 4];
            for (index, step) in SIDES.into_iter().enumerate() {
                let at = offset(cell.pos, step);
                let (row, bit) = address(at);
                if wet[row] & bit != 0 {
                    continue;
                }
                let Some((out, drops)) = self.bank(s, cell, kind, index, at, &mut waiting_drop)
                else {
                    continue;
                };
                if drops || out.capacity < cell.q {
                    exit_cost = 0;
                } else if out.cell.q < LAYER {
                    exit_cost = exit_cost.min(u32::from(LAYER - out.cell.q));
                }
                if out.cell.q >= LAYER && !drops {
                    if n < WINDOW && out.capacity >= cell.q {
                        wet[row] |= bit;
                        total += u32::from(out.cell.q);
                        positions[n] = at;
                        stock[n] = out.cell.q;
                        n += 1;
                    } else if n == WINDOW && total / n as u32 > u32::from(out.cell.q) + 1 {
                        // This is a search limit, not a physical wall. Each
                        // lower reach can receive once, just like a lip.
                        if !cuts
                            .iter()
                            .flatten()
                            .any(|(c, _): &(Cell, u16)| c.pos == at)
                            && let Some(slot) = cuts.iter_mut().find(|slot| slot.is_none())
                        {
                            *slot = Some((out.cell, out.capacity));
                        }
                    } else if n == WINDOW && u32::from(out.cell.q) > total / n as u32 + 1 {
                        if !feeds
                            .iter()
                            .flatten()
                            .any(|(_, c): &(usize, Cell)| c.pos == at)
                            && let Some(slot) = feeds.iter_mut().find(|slot| slot.is_none())
                        {
                            *slot = Some((head - 1, out.cell));
                        }
                    } else if boundary.is_none() && cell.q.abs_diff(out.cell.q) > 1 {
                        // A bounded window is not a dam. Pass a real pressure
                        // difference across its cut even with a flat interior.
                        let (a, b) = if cell.q > out.cell.q {
                            (cell, out.cell)
                        } else {
                            (out.cell, cell)
                        };
                        let q = ((a.q - b.q) / 2).min(opening(s, a.pos, b.pos).capacity(a.q));
                        if q > 0 {
                            boundary = Some((a, b, q));
                        }
                    }
                    continue;
                }
                if out.cell.q == BUCKET {
                    continue;
                }
                open |= 1 << index;
                edges[index] = Some((out, drops));
            }
            if open == 0 {
                continue;
            }
            let best = if n == 1 {
                downhill_sides(s, cell.pos, kind, open)
            } else {
                open
            };
            for i in 0..4 {
                let index = (i + phase) % 4;
                if best & (1 << index) == 0 {
                    continue;
                }
                let Some((out, drops)) = edges[index] else {
                    continue;
                };
                let list = if drops { &mut spills } else { &mut banks };
                if !list
                    .iter()
                    .flatten()
                    .any(|e: &Outlet| e.cell.pos == out.cell.pos)
                    && let Some(slot) = list.iter_mut().find(|e| e.is_none())
                {
                    washable |= out.wash.is_some();
                    *slot = Some(out);
                }
            }
        }
        let donors = n;
        let mut payments = payments::Payments::new(self, s, writes, kind, washable);
        let mut moved = 0;
        let count = spills.iter().flatten().count() as u32;
        if count > 0 {
            // An open lip shares the head of its approach with the fall.
            // Thinner sheets discharge less; the last isolated cell can
            // empty completely instead of stranding a sub-layer remainder.
            let head = if n == 1 {
                source.q
            } else {
                (total / (2 * n as u32)) as u16
            };
            for (out, remaining) in spills.into_iter().flatten().zip((1..=count).rev()) {
                let room = (BUCKET - out.cell.q)
                    .min(BUCKET / 4)
                    .min(out.capacity)
                    .min(head);
                let q = (total / remaining).min(u32::from(room)) as u16;
                if q == 0 || (out.cell.q + q < LAYER && out.wash.is_some()) {
                    continue;
                }
                if !payments.admit(out, &positions[..donors]) {
                    return 0;
                }
                payments.deposit(out.cell.pos, out.cell.q + q);
                total -= u32::from(q);
                moved += u32::from(q);
            }
        }
        // Equalise wet boundaries before extending a dry bank. Use the
        // smaller of the initial submerged face and the remaining head;
        // neither a fresh inflow nor an unsupported film can feed this cut.
        for (to, limit) in cuts.into_iter().flatten() {
            let level = ((total + u32::from(to.q)) / (n as u32 + 1)) as u16;
            let q = level.saturating_sub(to.q).min(limit);
            if q > 0 {
                payments.deposit(to.pos, to.q + q);
                total -= u32::from(q);
                moved += u32::from(q);
            }
        }
        // A distant fall has first claim, not a veto on unrelated banks.
        if n > 1 || !waiting_drop {
            for out in banks.into_iter().flatten() {
                let sum = total + u32::from(out.cell.q);
                let lanes = (n + 1) as u32;
                if sum < lanes * u32::from(LAYER) {
                    continue;
                }
                if sum.div_ceil(lanes) > u32::from(out.cell.q) + u32::from(out.capacity) {
                    // The new level lies above the approach. Its existing
                    // wetted face can feed the bank only up to that head.
                    // A face flush with the first layer must rise first.
                    let q = out.capacity;
                    if out.cell.q + q > LAYER {
                        if !payments.admit(out, &positions[..donors]) {
                            return 0;
                        }
                        payments.deposit(out.cell.pos, out.cell.q + q);
                        total -= u32::from(q);
                        moved += u32::from(q);
                    }
                    continue;
                }
                if !payments.admit(out, &positions[..donors]) {
                    return 0;
                }
                positions[n] = out.cell.pos;
                stock[n] = out.cell.q;
                n += 1;
                total = sum;
            }
        }
        payments.finish(spawned);
        let mut after = [0; WINDOW + FRONT];
        distribute(&stock[..n], total, &mut after[..n]);
        // A wet cut conducts both ways. Top up the inside face only after
        // paying for every outflow, so the inflow stops here for this wave.
        for (i, from) in feeds.into_iter().flatten() {
            let q = (from.q.saturating_sub(after[i]) / 2)
                .min(opening(s, from.pos, positions[i]).capacity(from.q))
                .min(from.q - LAYER);
            if q > 0 {
                self.used.insert(from.pos);
                hydro::write(s, from.pos, kind, from.q - q, writes);
                after[i] += q;
            }
        }
        for i in 0..n {
            if after[i] != stock[i] {
                moved += u32::from(after[i].saturating_sub(stock[i]));
                hydro::write(s, positions[i], kind, after[i], writes);
            }
        }
        if moved == 0 {
            // A complete level component without an affordable exit is
            // settled for this wave. Leave full pipes and their surfaces
            // available for pressure searches from other elevations.
            if n < WINDOW
                && total - n as u32 * u32::from(LAYER) < exit_cost
                && (kind != Fluid::Water
                    || (0..n).all(|i| {
                        stock[i] < BUCKET
                            && hydro::free(s, offset(positions[i], DOWN), kind) != Some(BUCKET)
                    }))
            {
                self.used.extend(&positions[..n]);
            } else if let Some((a, b, q)) = boundary {
                return self.transfer(s, a, b, kind, q, writes);
            }
            return 0;
        }
        self.used.extend(&positions[..n]);
        if let Some((a, b, _)) = boundary {
            super::schedule_around(
                s,
                if self.used.contains(&a.pos) {
                    b.pos
                } else {
                    a.pos
                },
            );
        }
        moved
    }
}
