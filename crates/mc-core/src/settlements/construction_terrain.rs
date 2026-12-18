//! Terrain work inside the territory (owner D7/D45, 2026-11-19).
//!
//! Inside the settlement the ground's height is no reason to refuse a lot: the
//! builder levels what is deeper or higher than a perimeter stand reaches.
//! The rule is physical and one rule for acceptance and executor:
//!
//! * the builder works from a **stand**, a dry, lava-safe cell its body can
//!   occupy, within the interaction reach of the cell (no remote edit beyond the
//!   reach every authored cell uses);
//! * stands outside the lot's footprint are natural and persistent; the walk
//!   from the door step to them is the navigator's own graph
//!   (`navigation::walk_edge`), checked once through the real router;
//! * a cell no outside stand reaches is served by a **ramp the work builds
//!   itself**, one block of rise per step, inside the footprint: a fill ramp
//!   descends along its own supports (real fill cells placed first), the builder
//!   then climbs it back filling every cell below its feet; a cut ramp is cut
//!   up into the hillside (the cells are cut cells anyway), the builder then
//!   retreats down it cutting every cell at or above its feet. Both directions
//!   are walkable (up one, down one), so a builder out of material walks out
//!   for more and back.
//!
//! No material is added and nothing is edited out of reach: the ramp cells are
//! cells of the lot's own fill or cut set, only ordered first. A builder is never
//! left where the next cut removes its support or headroom, and a cell is never
//! worked from a stand whose body or support it is.
use std::collections::{HashMap, HashSet, VecDeque};

use crate::boundary::BlockPos;
use crate::plugin_structures::settlement_builds as executor;
use crate::settlements::SettlementId;
use crate::settlements::allocator;
use crate::tick::TickState;
use crate::tick::navigation;
use mc_script::ScriptWorldBounds;
/// How far above or below the anchor's band a lot column's ground is
/// discovered, in blocks: with the eight-block band either side the whole
/// reserved volume stays within the 256 rows the structure ledger admits.
pub(crate) const SPAN: i32 = 112;

/// Reach from a stand's standing point to a cell, the builder's placement
/// reach less the arrival tolerance (the builder is snapped onto its stand).
pub(crate) const REACH: f64 =
    crate::villager::building::REACH - crate::villager::brain::WAYPOINT_REACH;
/// Columns around the footprint the walk and the stands cover.
const RING: i32 = 8;
/// A villager's body: half width and height.
pub(crate) const BODY: (f64, f64) = (0.3, 1.95);
/// Cells kept clear above a ramp stand's feet: body, and the headroom a
/// one-block jump needs over the column it leaves.
const HEAD: i32 = 4;
/// Nodes the walk may visit.
const WALK_NODES: usize = 4096;
/// Ramp search steps (a step is one column pushed on the ramp).
const SEARCH_NODES: usize = 1024;
/// Cell visits one lot's terrain plan may spend on its ramp searches: every
/// covered-cell pass, ramp step, unserved scan and arrangement pass is charged,
/// so the same count the site budget debits bounds the real work too
/// (`construction_site_refusals::UNITS_PER_LOT`).
const PLAN_WORK: u32 = 4_000_000;
/// Ramp roots tried per search.
const ROOTS: usize = 48;
/// Route nodes the real router may expand to confirm a ramp root's walk.
const ROUTE_NODES: usize = 512;

/// The lot's footprint and floor.
#[derive(Clone, Copy)]
pub(crate) struct Lot {
    pub(crate) origin: [i32; 3],
    pub(crate) size: [u8; 3],
}

impl Lot {
    pub(crate) fn column(&self, x: i32, z: i32) -> bool {
        self.gap(x, z) == 0
    }

    /// Chebyshev distance from a column to the footprint.
    pub(crate) fn gap(&self, x: i32, z: i32) -> i32 {
        let gap = |value: i32, axis: usize| {
            let min = self.origin[axis];
            (min - value)
                .max(value - (min + i32::from(self.size[axis]) - 1))
                .max(0)
        };
        gap(x, 0).max(gap(z, 2))
    }

    /// A fill cell deeper than the perimeter band: outside every perimeter
    /// stand's reach, so the stage that holds it is planned under this module.
    pub(crate) fn deep(&self, y: i32) -> bool {
        y <= self.origin[1] - crate::settlements::construction::SITE_BAND
    }

    /// A hillside cell above the authored roof.
    pub(crate) fn high(&self, y: i32) -> bool {
        y >= self.origin[1] + i32::from(self.size[1])
    }

    /// A cell this module owns the stands of.
    pub(crate) fn terrain_cell(&self, at: [i32; 3]) -> bool {
        self.column(at[0], at[2]) && (self.deep(at[1]) || self.high(at[1]))
    }
}

/// A feet cell a builder can occupy and where its body rests.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Stand {
    pub(crate) cell: [i32; 3],
    pub(crate) point: [f64; 3],
}

/// Squared reach distance from a standing point to a cell, measured as the
/// executor's `near` does (feet to the cell's own corner row, centre columns).
fn reach_squared(point: [f64; 3], cell: [i32; 3]) -> f64 {
    (point[0] - f64::from(cell[0]) - 0.5).powi(2)
        + (point[1] - f64::from(cell[1])).powi(2)
        + (point[2] - f64::from(cell[2]) - 0.5).powi(2)
}

/// Whether a builder standing at `stand` works `cell`: within reach, and the
/// cell is neither the body nor the support the body rests on.
pub(crate) fn works(stand: &Stand, cell: [i32; 3]) -> bool {
    let [x, y, z] = stand.cell;
    reach_squared(stand.point, cell) <= REACH * REACH
        && !(cell[0] == x && cell[2] == z && (y - 1..=y + 1).contains(&cell[1]))
}

/// `works` for the cell the executor is on: a fill is placed from above, into a
/// cell below the builder's feet. A builder never fills a cell at or above its
/// own feet plane, which would wall in the ramp it climbs back along.
pub(crate) fn serves(stand: &Stand, cell: [i32; 3], fill: bool) -> bool {
    works(stand, cell) && (!fill || cell[1] < stand.cell[1])
}

pub(in crate::settlements) fn standing(state: &TickState, cell: [i32; 3]) -> Option<[f64; 3]> {
    navigation::standing_for_route(
        &state.world,
        &state.registry,
        BlockPos {
            x: cell[0],
            y: cell[1],
            z: cell[2],
        },
        BODY.0,
        BODY.1,
        true,
    )
}

fn in_sites(sites: &[ScriptWorldBounds], point: [f64; 3]) -> bool {
    let lo = [point[0] - BODY.0, point[1], point[2] - BODY.0];
    let hi = [point[0] + BODY.0, point[1] + BODY.1, point[2] + BODY.0];
    sites.iter().any(|site| {
        (0..3).all(|axis| {
            lo[axis] < f64::from(site.max[axis]) + 1.0 && hi[axis] > f64::from(site.min[axis])
        })
    })
}

/// A stand to work from: dry, lava-safe and outside every other project's site.
fn usable(state: &TickState, sites: &[ScriptWorldBounds], stand: &Stand) -> bool {
    [stand.cell[1], stand.cell[1] + 1].into_iter().all(|y| {
        state
            .world
            .physics_block_at(stand.cell[0], y, stand.cell[2])
            .is_some_and(|block| !super::liquid::has_fluid(state, block))
    }) && super::liquid::stand_safe(state, stand.cell)
        && !in_sites(sites, stand.point)
}

/// One physical, dry stand for a builder, clear of other active sites.
pub(in crate::settlements) fn work_stand(
    state: &TickState,
    sites: &[ScriptWorldBounds],
    cell: [i32; 3],
) -> Option<Stand> {
    let stand = Stand {
        cell,
        point: standing(state, cell)?,
    };
    usable(state, sites, &stand).then_some(stand)
}

/// Feet cells beside the lot's door where the walk starts: the street the door
/// step opens on lies within a few blocks of the floor. With no door every
/// column two out is tried.
fn door_seeds(state: &TickState, lot: &Lot, door: Option<[i32; 2]>) -> Vec<[i32; 3]> {
    let columns: Vec<[i32; 2]> = match door {
        Some(column) => vec![column],
        None => (lot.origin[0] - 2..lot.origin[0] + i32::from(lot.size[0]) + 2)
            .flat_map(|x| {
                (lot.origin[2] - 2..lot.origin[2] + i32::from(lot.size[2]) + 2).map(move |z| [x, z])
            })
            .filter(|&[x, z]| lot.gap(x, z) == 2)
            .collect(),
    };
    columns
        .into_iter()
        .filter_map(|[x, z]| {
            [1, 2, 3, 0, -1, -2, -3, -4]
                .into_iter()
                .map(|dy| [x, lot.origin[1] + dy, z])
                .find(|cell| standing(state, *cell).is_some())
        })
        .collect()
}

/// Every stand the walk reaches from `seeds` inside the lot's ring, nearest
/// first, with the nodes visited. The walk is the navigator's own graph: the
/// same neighbours and the same edge rule (`navigation::walk_edge`).
fn walk(
    state: &TickState,
    lot: &Lot,
    sites: &[ScriptWorldBounds],
    seeds: &[[i32; 3]],
) -> (Vec<Stand>, u32) {
    let mut seen: HashMap<[i32; 3], [f64; 3]> = HashMap::new();
    let mut queue = VecDeque::new();
    for &cell in seeds {
        if let Some(point) = standing(state, cell)
            && seen.insert(cell, point).is_none()
        {
            queue.push_back(cell);
        }
    }
    let mut stands = Vec::new();
    while let Some(cell) = queue.pop_front() {
        let point = seen[&cell];
        let stand = Stand { cell, point };
        if usable(state, sites, &stand) {
            stands.push(stand);
        }
        if seen.len() >= WALK_NODES {
            continue;
        }
        for (dx, dz) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
            for dy in [0, 1, -1, -2, -3] {
                let next = [cell[0] + dx, cell[1] + dy, cell[2] + dz];
                if lot.gap(next[0], next[2]) > RING || seen.contains_key(&next) {
                    continue;
                }
                let Some(end) = standing(state, next) else {
                    continue;
                };
                if !navigation::walk_edge(
                    &state.world,
                    &state.registry,
                    point,
                    end,
                    BODY.0,
                    BODY.1,
                    true,
                ) {
                    continue;
                }
                seen.insert(next, end);
                queue.push_back(next);
                break;
            }
        }
    }
    (stands, seen.len() as u32)
}

/// The stands a builder at `from` can walk to, nearest first. A builder on a
/// stand of the lot's ring walks from it; one outside the ring, or between two
/// stands (stepping down a ramp: its centre cell has no floor yet), walks from
/// the lot's door step, whose region reaches every stand the builder can.
pub(crate) fn reachable(
    state: &TickState,
    settlement: SettlementId,
    handle: &str,
    lot: &Lot,
    door: Option<[i32; 2]>,
    from: [f64; 3],
) -> Vec<Stand> {
    let sites = executor::other_sites(state, settlement, handle);
    let here = navigation::at(from);
    let own: Vec<[i32; 3]> = if lot.gap(here.x, here.z) <= RING {
        (0..3)
            .map(|down| [here.x, here.y - down, here.z])
            .filter(|cell| standing(state, *cell).is_some())
            .collect()
    } else {
        Vec::new()
    };
    let seeds = if own.is_empty() {
        door_seeds(state, lot, door)
    } else {
        own
    };
    walk(state, lot, &sites, &seeds).0
}

/// The stand a builder at `pos` occupies, if it is one it can work from.
pub(crate) fn current(
    state: &TickState,
    settlement: SettlementId,
    handle: &str,
    lot: &Lot,
    pos: [f64; 3],
) -> Option<Stand> {
    let here = navigation::at(pos);
    if lot.gap(here.x, here.z) > RING {
        return None;
    }
    let sites = executor::other_sites(state, settlement, handle);
    work_stand(state, &sites, [here.x, here.y, here.z])
}

/// `cell`'s block has no collision and holds no fluid: a body passes it.
fn passable(state: &TickState, cell: [i32; 3]) -> bool {
    state
        .world
        .physics_block_at(cell[0], cell[1], cell[2])
        .is_some_and(|block| {
            !super::liquid::has_fluid(state, block)
                && state
                    .registry
                    .collision_boxes
                    .get(block as usize)
                    .is_some_and(|boxes| boxes.is_empty())
        })
}

/// A full block under a body's centre: a stand's floor.
pub(in crate::settlements::construction) fn supports(state: &TickState, cell: [i32; 3]) -> bool {
    state
        .world
        .physics_block_at(cell[0], cell[1], cell[2])
        .is_some_and(|block| {
            !super::liquid::has_fluid(state, block)
                && state
                    .registry
                    .collision_boxes
                    .get(block as usize)
                    .is_some_and(|boxes| {
                        boxes.iter().any(|shape| {
                            let b = shape.as_blocks();
                            b[0] <= 0.0 && b[2] <= 0.0 && b[3] >= 1.0 && b[5] >= 1.0 && b[4] >= 1.0
                        })
                    })
        })
}

/// The work the plan puts first, in order, and what finding it cost.
#[derive(Default)]
pub(crate) struct Order {
    pub(crate) fill: Vec<[i32; 3]>,
    pub(crate) cuts: Vec<[i32; 3]>,
}

#[derive(Default)]
pub(crate) struct Verdict {
    pub(crate) order: Order,
    /// Work units the plan cost: its terrain cells, walk nodes, ramp steps and
    /// every covered-cell, stand and arrangement read its searches made. It is
    /// bounded by `PLAN_WORK`; the site search charges it to the shared budget.
    pub(crate) units: u32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Fill,
    Cut,
}

struct Ramp<'a> {
    state: &'a TickState,
    lot: Lot,
    kind: Kind,
    /// Discovered ground per footprint column.
    ground: &'a HashMap<[i32; 2], i32>,
    /// Every cell the plan cuts.
    cuts: &'a HashSet<[i32; 3]>,
}

impl Ramp<'_> {
    /// A cell a body passes when the ramp's work reaches it: free now, or cut
    /// before the stage that needs it.
    fn open(&self, cell: [i32; 3]) -> bool {
        passable(self.state, cell) || self.cuts.contains(&cell)
    }

    /// Whether a stand with feet at `f` in `column` can be part of the ramp.
    fn stand(&self, column: [i32; 2], f: i32) -> bool {
        let [x, z] = column;
        if !self.lot.column(x, z) {
            return false;
        }
        if !(0..HEAD).all(|dy| self.open([x, f + dy, z])) {
            return false;
        }
        let support = [x, f - 1, z];
        let supported = match self.kind {
            // The support is a fill cell placed on the way down.
            Kind::Fill => {
                f <= self.lot.origin[1]
                    && self
                        .ground
                        .get(&column)
                        .is_some_and(|ground| *ground < f - 1)
            }
            // The support is natural, solid, and stays until the retreat.
            Kind::Cut => supports(self.state, support),
        };
        if !supported {
            return false;
        }
        // A falling block above the head would fill the ramp the moment the
        // cells under it are cut.
        if self.kind == Kind::Cut
            && let Some(block) = self.state.world.physics_block_at(x, f + HEAD, z)
            && block != self.state.registry.states.air
            && crate::falling::gravity(&self.state.registry.blocks, block)
        {
            return false;
        }
        super::liquid::stand_safe(self.state, [x, f, z])
    }

    fn next(&self, f: i32) -> i32 {
        match self.kind {
            Kind::Fill => f - 1,
            Kind::Cut => f + 1,
        }
    }

    /// Whether a stand at `f` in `column` works `cell` once the ramp stands: a
    /// fill stand works the cells below its feet, a cut stand those at or above
    /// them (the lowest cut stand any cell: it is the last to stand on).
    fn covers(&self, column: [i32; 2], f: i32, first: bool, cell: [i32; 3]) -> bool {
        let stand = Stand {
            cell: [column[0], f, column[1]],
            point: [
                f64::from(column[0]) + 0.5,
                f64::from(f),
                f64::from(column[1]) + 0.5,
            ],
        };
        let side = match self.kind {
            Kind::Fill => cell[1] < f,
            Kind::Cut => cell[1] >= f || first,
        };
        side && works(&stand, cell)
    }
}

/// One stand of a ramp: its feet column and feet height.
type Step = ([i32; 2], i32);

/// The ramp that serves `cells`, from a root stand in `roots`: its stands in
/// order (feet cell columns and heights), or none. `nodes` counts the steps.
fn search(
    ramp: &Ramp<'_>,
    roots: &[Stand],
    cells: &[[i32; 3]],
    nodes: &mut u32,
) -> Option<(Vec<Step>, Stand)> {
    // Aim at the far end of the uncovered work: the deepest fill, the highest cut.
    let target = match ramp.kind {
        Kind::Fill => cells.iter().min_by_key(|cell| cell[1]),
        Kind::Cut => cells.iter().max_by_key(|cell| cell[1]),
    }
    .copied()?;
    let aim = |column: [i32; 2]| -> i64 {
        i64::from(column[0] - target[0]).pow(2) + i64::from(column[1] - target[2]).pow(2)
    };
    let mut starts: Vec<([i32; 2], i32, Stand)> = Vec::new();
    for root in roots {
        let [x, y, z] = root.cell;
        // The root's own column must clear the climb out of the ramp.
        if !(0..HEAD).all(|dy| dy == 0 || passable(ramp.state, [x, y + dy, z])) {
            continue;
        }
        for column in [[x + 1, z], [x - 1, z], [x, z + 1], [x, z - 1]] {
            for f in match ramp.kind {
                Kind::Fill => [y, y - 1],
                Kind::Cut => [y, y + 1],
            } {
                if ramp.stand(column, f) {
                    starts.push((column, f, *root));
                }
            }
        }
    }
    starts.sort_by_key(|(column, _, _)| aim(*column));
    starts.truncate(ROOTS);
    // Real work: every pass below reads `cells`, so it is billed per cell read
    // and the plan stops once the lot's bound is spent.
    let base = *nodes;
    let mut work = 0u32;
    let covered_by = |work: &mut u32,
                      column: [i32; 2],
                      f: i32,
                      first: bool,
                      flags: &[bool]|
     -> Option<Vec<usize>> {
        *work = work.saturating_add(cells.len() as u32);
        if base.saturating_add(*work) > PLAN_WORK {
            return None;
        }
        Some(
            cells
                .iter()
                .enumerate()
                .filter(|(index, cell)| !flags[*index] && ramp.covers(column, f, first, **cell))
                .map(|(index, _)| index)
                .collect(),
        )
    };
    let mut steps = 0usize;
    for (column, f, root) in starts {
        let mut flags = vec![false; cells.len()];
        let mut remaining = cells.len();
        let mut path: Vec<Step> = vec![(column, f)];
        let mut won: Vec<Vec<usize>> = Vec::new();
        let mut options: Vec<Vec<[i32; 2]>> = Vec::new();
        let Some(first) = covered_by(&mut work, column, f, true, &flags) else {
            *nodes = base.saturating_add(work).saturating_add(steps as u32);
            return None;
        };
        for index in &first {
            flags[*index] = true;
        }
        remaining -= first.len();
        won.push(first);
        // A column may host a second stand once the head of the first (and its
        // support) is clear of it: a long ramp winds through a small lot.
        let free = |at: [i32; 2], f: i32, path: &[Step]| {
            ramp.lot.column(at[0], at[1])
                && !path
                    .iter()
                    .any(|(column, other)| *column == at && (other - f).abs() <= HEAD)
        };
        let neighbours = |column: [i32; 2], f: i32, path: &[Step]| {
            let f_next = ramp.next(f);
            let mut around: Vec<[i32; 2]> = [
                [column[0] + 1, column[1]],
                [column[0] - 1, column[1]],
                [column[0], column[1] + 1],
                [column[0], column[1] - 1],
            ]
            .into_iter()
            .filter(|next| free(*next, f_next, path))
            .collect();
            // Fewest onward columns first (Warnsdorff) keeps a long ramp from
            // sealing itself in; the one nearer the aim breaks ties. Best last:
            // popped first.
            let onward = |at: [i32; 2]| {
                [
                    [at[0] + 1, at[1]],
                    [at[0] - 1, at[1]],
                    [at[0], at[1] + 1],
                    [at[0], at[1] - 1],
                ]
                .into_iter()
                .filter(|next| free(*next, ramp.next(f_next), path))
                .count()
            };
            around.sort_by_key(|next| {
                (
                    std::cmp::Reverse(onward(*next)),
                    std::cmp::Reverse(aim(*next)),
                )
            });
            around
        };
        options.push(neighbours(column, f, &path));
        while remaining > 0 {
            if steps >= SEARCH_NODES {
                *nodes = base.saturating_add(work).saturating_add(steps as u32);
                return None;
            }
            let (_, here_f) = *path.last()?;
            let Some(next) = options.last_mut()?.pop() else {
                // Dead end: take the last stand back.
                path.pop()?;
                for index in won.pop()? {
                    flags[index] = false;
                    remaining += 1;
                }
                options.pop();
                if path.is_empty() {
                    break;
                }
                continue;
            };
            let f_next = ramp.next(here_f);
            steps += 1;
            if !ramp.stand(next, f_next) {
                continue;
            }
            let Some(newly) = covered_by(&mut work, next, f_next, false, &flags) else {
                *nodes = base.saturating_add(work).saturating_add(steps as u32);
                return None;
            };
            for index in &newly {
                flags[*index] = true;
            }
            remaining -= newly.len();
            path.push((next, f_next));
            won.push(newly);
            options.push(neighbours(next, f_next, &path));
        }
        if remaining == 0 {
            *nodes = base.saturating_add(work).saturating_add(steps as u32);
            return Some((path, root));
        }
    }
    *nodes = base.saturating_add(work).saturating_add(steps as u32);
    None
}

/// Build the ramp first, then serve its work on the way back and close the
/// ramp after the rest of the dry fill. Return the length of the ramp work
/// separately: rim cleanup has the ordinary fill admission rules.
fn arrange(
    ramp: &Ramp<'_>,
    path: &[Step],
    cells: &[[i32; 3]],
    units: &mut u32,
) -> Option<(Vec<[i32; 3]>, usize)> {
    let cost = (cells.len() as u64)
        .saturating_mul(path.len().max(1) as u64 + HEAD as u64)
        .min(u64::from(u32::MAX)) as u32;
    *units = units.saturating_add(cost);
    if *units > PLAN_WORK {
        return None;
    }
    let mut order: Vec<[i32; 3]> = Vec::new();
    match ramp.kind {
        Kind::Fill => {
            // Down: each stand's support, from the first; the builder drops one
            // block each time.
            for (column, f) in path {
                order.push([column[0], f - 1, column[1]]);
            }
        }
        Kind::Cut => {
            // Up: cut each stand's head cells top-down (nothing above a cut cell
            // is left to fall onto the builder), the builder steps up into them.
            for (column, f) in path {
                for dy in (0..HEAD).rev() {
                    let cell = [column[0], f + dy, column[1]];
                    if ramp.cuts.contains(&cell) {
                        order.push(cell);
                    }
                }
            }
        }
    }
    let mut taken: HashSet<_> = order.iter().copied().collect();
    // Back along the ramp: each cell goes to the last stand that reaches it.
    for (rank, (column, f)) in path.iter().enumerate().rev() {
        let mut mine: Vec<[i32; 3]> = cells
            .iter()
            .copied()
            .filter(|cell| !taken.contains(cell) && ramp.covers(*column, *f, rank == 0, *cell))
            .collect();
        for cell in &mine {
            taken.insert(*cell);
        }
        match ramp.kind {
            Kind::Fill => mine.sort_by_key(|cell| (cell[1], cell[0], cell[2])),
            Kind::Cut => mine.sort_by_key(|cell| (std::cmp::Reverse(cell[1]), cell[0], cell[2])),
        }
        order.extend(mine);
    }
    if cells.iter().any(|cell| !taken.contains(cell)) {
        return None;
    }
    let ramp_work = order.len();
    if ramp.kind == Kind::Fill {
        // The liquid stage runs before the ramp exists and cannot use it.
        if order.iter().any(|&cell| fluid_at(ramp.state, cell)) {
            return None;
        }
        finish_fill(ramp, path, &taken, &mut order, units)?;
    }
    Some((order, ramp_work))
}

/// The upper band is still part of the ramped fill: a shallow block can
/// replace the step leading out of deep work with a one-way drop. Keep each
/// step's swept headroom open while placing the other dry cells. Then close
/// the steps from low to high, working from above as on the way back.
fn finish_fill(
    ramp: &Ramp<'_>,
    path: &[Step],
    taken: &HashSet<[i32; 3]>,
    order: &mut Vec<[i32; 3]>,
    units: &mut u32,
) -> Option<()> {
    let floor = ramp.lot.origin[1];
    let visits = ramp
        .ground
        .values()
        .map(|&g| (floor - g).max(0) as u32)
        .sum();
    *units = units.saturating_add(visits);
    if *units > PLAN_WORK {
        return None;
    }
    let tail = order.len();
    order.extend(
        ramp.ground
            .iter()
            .flat_map(|(&[x, z], &g)| (g + 1..=floor).map(move |y| [x, y, z]))
            .filter(|cell| !taken.contains(cell) && !fluid_at(ramp.state, *cell)),
    );
    let remaining = (order.len() - tail) as u32;
    if remaining == 0 {
        return Some(());
    }
    let ordering = remaining.saturating_mul(remaining.ilog2() + 1);
    *units = units.saturating_add(ordering + path.len() as u32 * HEAD as u32);
    if *units > PLAN_WORK {
        return None;
    }
    let headroom: HashSet<_> = path
        .iter()
        .flat_map(|&([x, z], f)| (f..f + HEAD).map(move |y| [x, y, z]))
        .collect();
    order[tail..].sort_unstable_by_key(|cell| (headroom.contains(cell), cell[1], cell[0], cell[2]));
    Some(())
}

/// Whether the real router walks from `from` to `to`.
fn routes(state: &TickState, from: [f64; 3], to: Stand) -> bool {
    let mut cache = navigation::RouteScratch::default();
    let mut path = Vec::new();
    let mut budget = crate::tick_budget::Budget::default();
    let mut ctx = navigation::RouteCtx {
        world: &state.world,
        registry: &state.registry,
        dimension: state.dimension,
        consumer: crate::tick_budget::Consumer::Allocator,
        budget: &mut budget,
    };
    ctx.admit()
        && allocator::find_path_ctx(
            &mut ctx,
            &mut cache,
            from,
            BlockPos {
                x: to.cell[0],
                y: to.cell[1],
                z: to.cell[2],
            },
            BODY.0,
            BODY.1,
            &mut path,
            true,
            64,
            64,
            ROUTE_NODES,
        )
}

/// Whether writing air into `at` is unsafe now: it is the builder's last support
/// (its body box rests on that cell and on no other full block), or a falling
/// block above it would lose its support. Re-read from the live world
/// immediately before the write: a late block, however it came, is not what the
/// plan was certified against. A body straddling two columns keeps standing on
/// the one it does not lose.
pub(crate) fn cut_unsafe(
    state: &TickState,
    builder: crate::entities::EntitySlot,
    at: [i32; 3],
) -> bool {
    let pos = state.entities.pos(builder);
    let half = state.entities.body(builder).half_width;
    let row = (pos[1] - 1e-4).floor() as i32;
    let span = |centre: f64| (centre - half).floor() as i32..=(centre + half).floor() as i32;
    let under = |x: i32, z: i32| span(pos[0]).contains(&x) && span(pos[2]).contains(&z);
    let loses_support = at[1] == row
        && under(at[0], at[2])
        && !span(pos[0]).any(|x| {
            span(pos[2]).any(|z| [x, z] != [at[0], at[2]] && supports(state, [x, row, z]))
        });
    loses_support
        || state
            .world
            .physics_block_at(at[0], at[1] + 1, at[2])
            .is_some_and(|block| crate::falling::gravity(&state.registry.blocks, block))
}

/// Whether a lot column's ground lies beyond the discovery window of
/// `liquid::ground_y_for_lot` (`SPAN` rows past the band, either way): solid at
/// the window's top (a slope that never ends) or open at its bottom (a pit
/// that never ends). Inside the territory that is no access, not a missing
/// surface (owner D7/D45).
pub(crate) fn beyond_window(state: &TickState, floor: i32, x: i32, z: i32) -> bool {
    let band = crate::settlements::construction::SITE_BAND;
    let reach = band * (SPAN / band + 1);
    let solid = |y: i32| {
        state.world.physics_block_at(x, y, z).is_some_and(|block| {
            block != state.registry.states.air && !super::liquid::has_fluid(state, block)
        })
    };
    let open = |y: i32| {
        state
            .world
            .physics_block_at(x, y, z)
            .is_some_and(|block| block == state.registry.states.air)
    };
    solid(floor + reach) || open(floor - reach)
}

/// The cells no stand of `stands` serves by the executor's own condition
/// (`serves`): what the persistent stands leave to a ramp. A fill is served only
/// from a stand above it, so a stand beside or below a cell does not count it.
/// `units` receives the pass's real work: every cell read and every stand
/// compared for a column whose near stands were not cached yet.
fn unserved(stands: &[Stand], cells: &[[i32; 3]], fill: bool, units: &mut u32) -> Vec<[i32; 3]> {
    let mut near: HashMap<[i32; 2], Vec<&Stand>> = HashMap::new();
    *units = units.saturating_add(cells.len() as u32);
    cells
        .iter()
        .copied()
        .filter(|cell| {
            let around = near.entry([cell[0], cell[2]]).or_insert_with(|| {
                *units = units.saturating_add(stands.len() as u32);
                stands
                    .iter()
                    .filter(|stand| {
                        let dx = stand.point[0] - f64::from(cell[0]) - 0.5;
                        let dz = stand.point[2] - f64::from(cell[2]) - 0.5;
                        dx * dx + dz * dz <= REACH * REACH
                    })
                    .collect()
            });
            !around.iter().any(|stand| serves(stand, *cell, fill))
        })
        .collect()
}

/// Why a lot's terrain work has no plan.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Why {
    /// No builder can reach the work, or the ramp that would reach it cannot be
    /// walked or executed in order.
    NoAccess,
    /// A ramp step or one of its fill edits lies outside the territory.
    FillBeyondTerritory,
    /// A ramp step or one of its cuts lies outside the territory.
    CutBeyondTerritory,
}

/// A refused plan and the work finding that out cost: the site search debits it
/// all the same.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Denied {
    pub(crate) why: Why,
    pub(crate) units: u32,
}

/// Whether the world cell holds fluid.
fn fluid_at(state: &TickState, cell: [i32; 3]) -> bool {
    state
        .world
        .physics_block_at(cell[0], cell[1], cell[2])
        .is_some_and(|block| super::liquid::has_fluid(state, block))
}

/// The plan for a lot's terrain work, or why it has none. `ground` is each
/// footprint column's discovered ground, `cuts` every cell the plan cuts. Lots
/// whose cells all lie within a perimeter stand's reach return an empty order
/// and cost nothing: they keep the perimeter rule unchanged.
///
/// Admission is the executor's own condition: a fill cell counts as reached only
/// by a stand above it (`serves`), a fluid cell may not need a ramp (a source
/// fills before the ramp's supports exist), every ramp step and edit lies inside
/// the territory, and the real router walks the ramp's root both ways.
pub(crate) fn plan(
    state: &TickState,
    settlement: SettlementId,
    handle: &str,
    lot: Lot,
    door: Option<[i32; 2]>,
    ground: &[([i32; 2], i32)],
    cuts: &[[i32; 3]],
) -> Result<Verdict, Denied> {
    let floor = lot.origin[1];
    // The perimeter rule serves everything within the old band and the authored
    // roof: such a lot costs nothing here and keeps its order untouched.
    if !ground.iter().any(|&(_, g)| lot.deep(g + 1)) && !cuts.iter().any(|cell| lot.high(cell[1])) {
        return Ok(Verdict::default());
    }
    let fill: Vec<[i32; 3]> = ground
        .iter()
        .flat_map(|&([x, z], g)| {
            (g + 1..=floor - crate::settlements::construction::SITE_BAND).map(move |y| [x, y, z])
        })
        .collect();
    let ground: HashMap<[i32; 2], i32> = ground.iter().copied().collect();
    let high: Vec<[i32; 3]> = cuts
        .iter()
        .copied()
        .filter(|cell| lot.high(cell[1]))
        .collect();
    let mut verdict = Verdict {
        order: Order::default(),
        units: (fill.len() + high.len()) as u32,
    };
    if fill.is_empty() && high.is_empty() {
        return Ok(verdict);
    }
    let sites = executor::other_sites(state, settlement, handle);
    let seeds = door_seeds(state, &lot, door);
    let (stands, nodes) = walk(state, &lot, &sites, &seeds);
    verdict.units += nodes;
    let denied = |units: u32, why: Why| Denied { why, units };
    let cut_set: HashSet<[i32; 3]> = cuts.iter().copied().collect();
    // Stands that outlast the stages of this plan: every stand outside the
    // footprint, and the footprint's own natural ground above the floor row
    // whose support no cut removes.
    let fixed: Vec<Stand> = stands
        .into_iter()
        .filter(|stand| {
            lot.gap(stand.cell[0], stand.cell[2]) >= 1
                || (stand.cell[1] > floor
                    && !cut_set.contains(&[stand.cell[0], stand.cell[1] - 1, stand.cell[2]]))
        })
        .collect();
    let Some(from) = seeds.first().and_then(|cell| standing(state, *cell)) else {
        return Err(denied(verdict.units, Why::NoAccess));
    };
    let door_stand = Stand {
        cell: seeds[0],
        point: from,
    };
    let territory = state.settlements.get(settlement);
    for kind in [Kind::Cut, Kind::Fill] {
        let fill_kind = kind == Kind::Fill;
        let cells = if fill_kind { &fill } else { &high };
        let uncovered = unserved(&fixed, cells, fill_kind, &mut verdict.units);
        if uncovered.is_empty() {
            continue;
        }
        let ramp = Ramp {
            state,
            lot,
            kind,
            ground: &ground,
            cuts: &cut_set,
        };
        let Some((path, root)) = search(&ramp, &fixed, &uncovered, &mut verdict.units) else {
            return Err(denied(verdict.units, Why::NoAccess));
        };
        let Some((order, ramp_work)) = arrange(&ramp, &path, &uncovered, &mut verdict.units) else {
            return Err(denied(verdict.units, Why::NoAccess));
        };
        // Every ramp step and ramp-dependent edit must be within the territory.
        let beyond = if fill_kind {
            Why::FillBeyondTerritory
        } else {
            Why::CutBeyondTerritory
        };
        let steps = path
            .iter()
            .map(|(column, f)| [column[0], *f, column[1]])
            .chain(order[..ramp_work].iter().copied());
        if territory.is_none_or(|record| steps.clone().any(|cell| !record.contains(cell))) {
            return Err(denied(verdict.units, beyond));
        }
        // The ramp's root is a stand the router must reach from the door step and
        // return from: the builder deposits and fetches between trips.
        if !routes(state, from, root) || !routes(state, root.point, door_stand) {
            return Err(denied(verdict.units, Why::NoAccess));
        }
        if fill_kind {
            verdict.order.fill = order;
        } else {
            verdict.order.cuts = order;
        }
    }
    Ok(verdict)
}

#[cfg(test)]
pub(crate) mod unit_tests {
    use super::*;

    fn stand(x: i32, y: i32, z: i32) -> Stand {
        Stand {
            cell: [x, y, z],
            point: [f64::from(x) + 0.5, f64::from(y), f64::from(z) + 0.5],
        }
    }

    /// Owner D7/D45: admission is the executor's own condition. A stand beside or
    /// below a fill cell reaches it (`works`) but never places it (`serves`).
    #[test]
    fn a_fill_is_served_only_from_above() {
        let low = [stand(0, 100, 0)];
        let cell = [3, 104, 0];
        assert!(
            works(&low[0], cell),
            "the cell is within reach of the stand"
        );
        let mut units = 0;
        assert_eq!(
            unserved(&low, &[cell], true, &mut units),
            vec![cell],
            "but a fill is not placed upward"
        );
        assert!(units >= 2, "the scan and its stand comparison are billed");
        let mut units = 0;
        assert!(
            unserved(&low, &[cell], false, &mut units).is_empty(),
            "a cut is worked from any stand in reach"
        );
        let high = [stand(0, 108, 0)];
        let mut units = 0;
        assert!(unserved(&high, &[cell], true, &mut units).is_empty());
    }
}
