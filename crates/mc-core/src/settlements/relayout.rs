//! Village paths and farmland a needed lot covers (owner D10, 2026-11-17):
//! a path that carries the road network is re-laid around the lot before its
//! old cells are retired, farmland becomes the soil it is made of, and a lot
//! crop credits its vanilla drops to storage.
//!
//! The road network is read from the world and never kept past one site pass
//! (`Walk`): its nodes are the plan's road, plaza and verge columns plus
//! every walkable dirt-path column, joined on foot (a step of at most one
//! block). A lot may retire only the path cells whose loss keeps every
//! remaining node connected to the bell and every door on the street it faces;
//! a cut piece is bridged by a detour of new path cells outside the lot and its
//! one-block clearance. The detour is laid before any old path cell is retired,
//! so the walk stays connected at every executor tick.
use std::collections::{HashMap, HashSet, VecDeque};

use mc_script::ScriptWorldBounds;

use crate::plugin_structures::settlement_builds::PlannedCell;
use crate::settlements::construction::site_refusals::Reason;
use crate::settlements::construction::{self, SITE_BAND};
use crate::settlements::layout::{self, Cell, Column, PLAZA};
use crate::settlements::{SettlementId, SettlementRecord};
use crate::tick::TickState;

/// Highest detour level above the column's natural ground: one paid fill cell
/// under the path, so a two-block dip can still be crossed.
pub(in crate::settlements) const DETOUR_RAISE: i32 = 2;
/// Surfaces a detour turns into a dirt path, exactly as street paving does.
const SOIL: [&str; 6] = [
    "grass_block",
    "dirt",
    "coarse_dirt",
    "podzol",
    "mycelium",
    "rooted_dirt",
];

/// Re-laying work for one lot, in executor order.
pub(super) struct Relayout {
    /// New path cells with the paid fill under each, in walk order.
    pub(super) detour: Vec<PlannedCell>,
    /// Lot crops: removal cells whose vanilla loot the clear stage credits.
    pub(super) cleared: Vec<PlannedCell>,
    /// Path and farmland cells replaced with the soil they are made of, after
    /// every detour cell stands.
    pub(super) retired: Vec<PlannedCell>,
    /// Ground height by column, for a lot column whose crop hides the surface
    /// from the ordinary survey.
    ground: HashMap<(i32, i32), i32>,
    /// Extent of the detour, for the executor reservation check.
    area: Option<ScriptWorldBounds>,
}

impl Relayout {
    /// The plan removes this exact cell above the lot floor.
    pub(super) fn clears(&self, at: [i32; 3]) -> bool {
        self.cleared.iter().any(|cell| cell.at == at)
    }

    /// The plan retires this exact path or farmland cell before the building.
    pub(super) fn retires(&self, at: [i32; 3]) -> bool {
        self.retired.iter().any(|cell| cell.at == at)
    }

    /// Ground height where the ordinary surface survey saw a crop instead.
    pub(super) fn height(&self, x: i32, z: i32) -> Option<i32> {
        self.ground.get(&(x, z)).copied()
    }

    /// The detour's occupied extent, if a lot needed one.
    pub(super) fn area(&self) -> Option<ScriptWorldBounds> {
        self.area
    }
}

/// Plan the village work a needed lot owes. `walk` is the site pass's survey
/// of the village walk, shared by every lot that pass checks.
///
/// `Ok(None)`: the lot covers no village path, farmland or crop.
/// `Err(reason)`: a named refusal; the lot is not admitted.
pub(super) fn plan(
    state: &TickState,
    record: &SettlementRecord,
    lot: ScriptWorldBounds,
    walk: &mut Walk,
) -> Result<Option<Relayout>, Reason> {
    let mut paths = Vec::new();
    let mut worked = Vec::new();
    let mut cleared = Vec::new();
    for x in lot.min[0]..=lot.max[0] {
        for z in lot.min[2]..=lot.max[2] {
            let Some((ground, block)) = ground_at(state, record.anchor[1], x, z) else {
                continue;
            };
            let path = name(state, block).is_some_and(|name| name == "dirt_path");
            let farmland = state.registry.farming.is_farmland(block);
            if path || farmland {
                // Owner D27 p.4: inside the territory the block's history is not
                // consulted, so a village path or field the lot covers is re-laid
                // whatever placed it. Outside it the player's block stays the
                // player's.
                if !record.contains([x, ground, z])
                    && state.block_log.player_touched([x, ground, z])
                {
                    return Err(Reason::ProtectedObstruction);
                }
                worked.push((x, ground, z, path));
                if path {
                    paths.push([x, ground, z]);
                }
            }
            for above in ground + 1..=ground + 4 {
                let Some(block) = state.world.physics_block_at(x, above, z) else {
                    break;
                };
                if !crop(state, block) {
                    continue;
                }
                if !record.contains([x, above, z]) && state.block_log.player_touched([x, above, z])
                {
                    return Err(Reason::ProtectedObstruction);
                }
                // A two-block plant is one crop: its lower half carries the
                // yield, the upper half is the same plant (vanilla drops once).
                if half(state, block).is_some_and(|half| half == "upper") {
                    continue;
                }
                cleared.push(PlannedCell {
                    portion: crate::plugin_structures::settlement_builds::PortionKind::Cut,
                    at: [x, above, z],
                    state: state.registry.states.air,
                    resource: None,
                    quantity: 0,
                });
            }
        }
    }
    if worked.is_empty() && cleared.is_empty() {
        return Ok(None);
    }
    let detour = if paths.is_empty() {
        Salient::default()
    } else {
        reconnection(state, record, lot, &paths, walk)?
    };
    let mut ground_by_column = HashMap::default();
    let mut retired = Vec::new();
    for (x, ground, z, _) in worked {
        if cleared
            .iter()
            .any(|cell| cell.at[0] == x && cell.at[2] == z)
        {
            ground_by_column.insert((x, z), ground);
        }
        retired.push(PlannedCell {
            portion: crate::plugin_structures::settlement_builds::PortionKind::Build,
            at: [x, ground, z],
            // A dirt path and farmland are dirt: digging either yields the
            // soil already in place, so the floor keeps it at no material cost.
            state: state.registry.states.dirt,
            resource: None,
            quantity: 0,
        });
    }
    Ok(Some(Relayout {
        detour: detour.cells,
        cleared,
        retired,
        ground: ground_by_column,
        area: detour.area,
    }))
}

/// Village work on a lot column is free: a retired path or field leaves the
/// soil already in place (`dirt`), and a detour path only ever paves the soil
/// at its own natural level (`dirt_path`, as a shovel does). A raised detour
/// cell and every fill under it carry real material instead. Only a lot column
/// of that settlement qualifies.
pub(crate) fn free_village_work(
    state: &TickState,
    settlement: Option<crate::settlements::SettlementId>,
    at: [i32; 3],
    block: u32,
) -> bool {
    let Some(record) = settlement.and_then(|id| state.settlements.get(id)) else {
        return false;
    };
    name(state, block).is_some_and(|name| matches!(name, "dirt" | "dirt_path"))
        && matches!(layout::cell(record.anchor, at[0], at[2]), Cell::Lot)
}

/// Vanilla harvest of a lot crop the clear stage removes: the field is gone
/// with the lot, so its yield is settlement storage stock, exactly as the
/// settlement's own farmers reap one (`villager::harvest`): a ripe plant gives
/// its produce and one seed, an unripe one gives the seed back.
pub(crate) fn crop_drops(
    state: &TickState,
    [x, y, z]: [i32; 3],
    block: u32,
) -> Vec<mc_data::ItemStack> {
    use crate::villager::harvest;
    let Some(path) = name(state, block) else {
        return Vec::new();
    };
    if !crop(state, block) {
        return Vec::new();
    }
    let Some((age, maximum)) = crate::farming::age_of(&state.registry.blocks, block) else {
        return Vec::new();
    };
    let Some((produce, seed)) = harvest::crop_yield(path, age == maximum) else {
        return Vec::new();
    };
    let mut stacks = Vec::new();
    if let Some((item, count)) = produce
        && let Some(item) = harvest::item_id(state, item)
    {
        let bonus = age == maximum && state.world.fertilized(mc_world::BlockPos { x, y, z });
        stacks.push(mc_data::ItemStack::new(item, count + i32::from(bonus)));
    }
    if let Some(seed) = seed
        && let Some(item) = harvest::item_id(state, seed)
    {
        stacks.push(mc_data::ItemStack::new(item, 1));
    }
    stacks
}

/// A block the lot's field removal reaps: a crop of the shared table.
pub(crate) fn crop(state: &TickState, block: u32) -> bool {
    name(state, block).is_some_and(|name| {
        crate::villager::harvest::CROPS
            .iter()
            .any(|(crop, _, _)| *crop == name)
            || matches!(name, "torchflower_crop" | "pitcher_crop")
    })
}

/// A block a village retirement may rewrite: the path or the field itself.
pub(crate) fn village_soil(state: &TickState, block: u32) -> bool {
    state.registry.farming.is_farmland(block)
        || name(state, block).is_some_and(|name| name == "dirt_path")
}

/// The `half` property of a two-block plant, if it has one.
fn half(state: &TickState, block: u32) -> Option<&str> {
    state
        .registry
        .blocks
        .by_id(mc_world::BlockStateId(block))?
        .properties
        .iter()
        .find(|(key, _)| key == "half")
        .map(|(_, value)| value.as_str())
}

/// What a detour path cell costs: paving the column's own ground is free, a
/// cell raised above it stands on material and costs one dirt.
pub(super) fn path_cost(natural: i32, level: i32) -> u32 {
    u32::from(level > natural)
}

fn name(state: &TickState, block: u32) -> Option<&str> {
    state
        .registry
        .blocks
        .by_id(mc_world::BlockStateId(block))
        .map(|definition| definition.block.id.path())
}

/// The highest solid, non-tree ground of one column inside the survey band,
/// with a crop allowed above it (a cropped field still has its soil).
fn ground_at(state: &TickState, anchor_y: i32, x: i32, z: i32) -> Option<(i32, u32)> {
    (anchor_y - SITE_BAND..=anchor_y + SITE_BAND + 3)
        .rev()
        .find_map(|y| {
            let block = state.world.physics_block_at(x, y, z)?;
            let definition = state.registry.blocks.by_id(mc_world::BlockStateId(block))?;
            if definition.has_fluid()
                // A plant is not the ground: the field under it is.
                || crop(state, block)
                || crate::settlements::forestry::tree(state, block)
                || !state
                    .registry
                    .collision_boxes
                    .get(block as usize)
                    .is_some_and(|boxes| !boxes.is_empty())
            {
                return None;
            }
            Some((y, block))
        })
}

fn vacant(state: &TickState, block: u32) -> bool {
    name(state, block).is_some_and(|name| matches!(name, "air" | "cave_air" | "void_air"))
}

pub(crate) fn soil(state: &TickState, block: u32) -> bool {
    name(state, block).is_some_and(|name| SOIL.contains(&name))
}

/// The walk a lot's detour must keep: plan road, plaza and verge columns plus
/// every dirt-path column, joined on foot.
type Nodes = HashMap<(i32, i32), i32>;

#[derive(Default)]
struct Salient {
    cells: Vec<PlannedCell>,
    area: Option<ScriptWorldBounds>,
}

/// The village walk one site pass proves its lots against. None of it depends
/// on the lot, so the pass scans it for its first lot that cuts a path and its
/// later lots reuse it; each lot's cut, detour and reach stay its own. The
/// owning survey lives for one site pass inside one tick, so the world and the
/// territory it read cannot move under it. Pin 38c3f1cdf rescanned it for
/// every such lot: 70% of the probe's 0.93 s order tick.
#[derive(Default)]
pub(super) struct Walk {
    scanned: Option<(SettlementId, Result<Streets, Reason>)>,
}

impl Walk {
    fn streets(
        &mut self,
        state: &TickState,
        record: &SettlementRecord,
    ) -> Result<&mut Streets, Reason> {
        if self
            .scanned
            .as_ref()
            .is_some_and(|(settlement, _)| *settlement != record.id)
        {
            self.scanned = None;
        }
        let (_, streets) = self
            .scanned
            .get_or_insert_with(|| (record.id, Streets::scan(state, record)));
        streets.as_mut().map_err(|reason| *reason)
    }
}

/// The walk with every pending project's hold, the bell's seed columns, the
/// nodes they reach and, once a lot needs them, the doors on those nodes.
struct Streets {
    nodes: Nodes,
    seeds: Vec<(i32, i32)>,
    reached: HashSet<(i32, i32)>,
    doors: Option<Vec<(i32, i32)>>,
}

impl Streets {
    fn scan(state: &TickState, record: &SettlementRecord) -> Result<Self, Reason> {
        let nodes = plan_walk(state, record)?;
        let seeds = bell_columns(record, &nodes);
        let reached = within(&nodes, &seeds);
        Ok(Self {
            nodes,
            seeds,
            reached,
            doors: None,
        })
    }

    /// Test against the walk with pending projects mounted, not the raw terrain.
    fn misses_walk(&self, paths: &[[i32; 3]]) -> bool {
        paths
            .iter()
            .all(|&[x, _, z]| !self.reached.contains(&(x, z)))
    }

    /// Access columns of the standing buildings that the bell's walk reaches:
    /// a lot must leave every one of them on the walk.
    fn doors(&mut self, state: &TickState, record: &SettlementRecord) -> &[(i32, i32)] {
        let reached = &self.reached;
        self.doors.get_or_insert_with(|| {
            let network = layout::Network::walk(state, record);
            record
                .buildings
                .values()
                .filter_map(|building| network.access_column(building))
                .map(|at| (at[0], at[2]))
                .filter(|column| reached.contains(column))
                .collect()
        })
    }
}

/// Bridge every piece the lot cuts off the bell with new path cells, then
/// prove the whole network and every door still walk to it.
fn reconnection(
    state: &TickState,
    record: &SettlementRecord,
    lot: ScriptWorldBounds,
    paths: &[[i32; 3]],
    walk: &mut Walk,
) -> Result<Salient, Reason> {
    let streets = walk.streets(state, record)?;
    if streets.seeds.is_empty() {
        // No walk starts from the bell: nothing can be proved about the
        // network, so a lot may not cut it.
        return Err(Reason::NoPathDetour);
    }
    // Removing only unreachable columns preserves every path from every seed
    // and cannot add a path. Doors are a subset of that same reached set. Keep
    // their lazy survey at the same point in the pass (including forest reads).
    if streets.misses_walk(paths) {
        streets.doors(state, record);
        return Ok(Salient::default());
    }
    let removed: HashSet<(i32, i32)> = paths.iter().map(|at| (at[0], at[2])).collect();
    let before = &streets.reached;
    let mut passable: Nodes = streets
        .nodes
        .iter()
        .filter(|(column, _)| !removed.contains(column))
        .map(|(column, &y)| (*column, y))
        .collect();
    let mut reach = within(&passable, &streets.seeds);
    let mut cut: Vec<(i32, i32)> = before
        .iter()
        .filter(|column| !removed.contains(column) && !reach.contains(column))
        .copied()
        .collect();
    cut.sort_unstable();
    let mut plan = Salient::default();
    let mut laid: HashSet<[i32; 3]> = HashSet::default();
    while !cut.is_empty() {
        let start = cut[0];
        let (bridged, cells) =
            bridge(state, record, lot, &passable, &reach, start).ok_or(Reason::NoPathDetour)?;
        plan.cells
            .extend(cells.into_iter().filter(|cell| laid.insert(cell.at)));
        passable.extend(bridged);
        reach = within(&passable, &streets.seeds);
        let held = reach.clone();
        cut.retain(|column| !held.contains(column));
    }
    // Prove the network before admission: every node the lot does not retire
    // still walks to the bell, and every door still faces such a street.
    if before
        .iter()
        .any(|column| !removed.contains(column) && !reach.contains(column))
    {
        return Err(Reason::NoPathDetour);
    }
    if streets
        .doors(state, record)
        .iter()
        .any(|column| !reach.contains(column))
    {
        return Err(Reason::NoPathDetour);
    }
    if let Some(first) = plan.cells.first() {
        let mut min = first.at;
        let mut max = first.at;
        for cell in &plan.cells {
            for axis in 0..3 {
                min[axis] = min[axis].min(cell.at[axis]);
                max[axis] = max[axis].max(cell.at[axis]);
            }
        }
        plan.area = ScriptWorldBounds::new(min, max).ok();
    }
    Ok(plan)
}

/// Shortest chain of new path cells from the bell's walk to `start`, honouring
/// the walk's one-block step and the detour's fill rule.
fn bridge(
    state: &TickState,
    record: &SettlementRecord,
    lot: ScriptWorldBounds,
    passable: &Nodes,
    reach: &HashSet<(i32, i32)>,
    start: (i32, i32),
) -> Option<(Nodes, Vec<PlannedCell>)> {
    let fill_resource = state
        .registry
        .blocks
        .by_id(mc_world::BlockStateId(state.registry.states.dirt))
        .map(|definition| definition.block.id.as_str().to_owned());
    // The survey is immutable for this bridge. Test a column's natural level
    // and each possible fill once, not for every incoming edge and height.
    let mut columns: HashMap<(i32, i32), Option<(i32, u8)>> = HashMap::default();
    let mut seen: HashSet<(i32, i32, i32)> = HashSet::default();
    let mut parent: HashMap<(i32, i32, i32), (i32, i32, i32)> = HashMap::default();
    let mut queue: VecDeque<(i32, i32, i32)> = VecDeque::new();
    for &column in reach {
        if let Some(&y) = passable.get(&column)
            && seen.insert((column.0, column.1, y))
        {
            queue.push_back((column.0, column.1, y));
        }
    }
    let mut arrived = None;
    while let Some((x, z, y)) = queue.pop_front() {
        if (x, z) == start {
            arrived = Some((x, z, y));
            break;
        }
        for [dx, dz] in [[1, 0], [-1, 0], [0, 1], [0, -1]] {
            let next = (x + dx, z + dz);
            let (base, mut levels) = if let Some(&ny) = passable.get(&next) {
                (ny, 1)
            } else {
                let column = columns.entry(next).or_insert_with(|| {
                    let ground = candidate_ground(state, record, lot, next)?;
                    let mut mask = 0;
                    for raise in 0..=DETOUR_RAISE {
                        if path_ok(state, record, ground, next, ground.0 + raise) {
                            mask |= 1 << raise;
                        }
                    }
                    Some((ground.0, mask))
                });
                let Some(levels) = *column else {
                    continue;
                };
                levels
            };
            // Ascending level order preserves the original BFS tie-break.
            while levels != 0 {
                let level = base + levels.trailing_zeros() as i32;
                levels &= levels - 1;
                if (level - y).abs() > 1 || !seen.insert((next.0, next.1, level)) {
                    continue;
                }
                parent.insert((next.0, next.1, level), (x, z, y));
                queue.push_back((next.0, next.1, level));
            }
        }
    }
    let end = arrived?;
    let mut chain = Vec::new();
    let mut at = end;
    while let Some(&previous) = parent.get(&at) {
        chain.push(at);
        at = previous;
    }
    chain.reverse();
    let mut cells = Vec::new();
    let mut nodes = Nodes::default();
    for (x, z, level) in chain {
        // A chain may pass through street the walk already has: it needs no
        // new cell, only its own level in the graph.
        if passable.contains_key(&(x, z)) {
            nodes.insert((x, z), level);
            continue;
        }
        let natural = columns
            .get(&(x, z))
            .and_then(|ground| ground.map(|(natural, _)| natural))
            .unwrap_or(level);
        for under in natural + 1..level {
            // Fill under a raised detour cell is real storage dirt.
            cells.push(PlannedCell {
                portion: crate::plugin_structures::settlement_builds::PortionKind::Fill,
                at: [x, under, z],
                state: state.registry.states.dirt,
                resource: fill_resource.clone(),
                quantity: 1,
            });
        }
        if let Some(path) = dirt_path(state) {
            // Natural level paves the soil already there; a raised path cell
            // stands on a fill of its own and costs one dirt like any block.
            let quantity = path_cost(natural, level);
            let resource = (quantity != 0).then(|| fill_resource.clone()).flatten();
            cells.push(PlannedCell {
                portion: crate::plugin_structures::settlement_builds::PortionKind::Build,
                at: [x, level, z],
                state: path,
                resource,
                quantity,
            });
        }
        nodes.insert((x, z), level);
    }
    Some((nodes, cells))
}

/// A detour column's natural ground, if the column may carry a path at all:
/// outside the lot and its one-block clearance, inside the territory, off a
/// wall column and off a certified building.
fn candidate_ground(
    state: &TickState,
    record: &SettlementRecord,
    lot: ScriptWorldBounds,
    (x, z): (i32, i32),
) -> Option<(i32, u32)> {
    if lot.min[0] - 1 <= x && x <= lot.max[0] + 1 && lot.min[2] - 1 <= z && z <= lot.max[2] + 1 {
        return None;
    }
    let (dx, dz) = (
        i64::from(x - record.anchor[0]),
        i64::from(z - record.anchor[2]),
    );
    if dx * dx + dz * dz > i64::from(record.radius) * i64::from(record.radius) {
        return None;
    }
    if matches!(layout::cell(record.anchor, x, z), Cell::Wall)
        || record
            .buildings
            .values()
            .any(|building| inside(building.bounds, x, z))
    {
        return None;
    }
    ground_at(state, record.anchor[1], x, z)
}

fn inside(bounds: ScriptWorldBounds, x: i32, z: i32) -> bool {
    (bounds.min[0]..=bounds.max[0]).contains(&x) && (bounds.min[2]..=bounds.max[2]).contains(&z)
}

/// All supports beneath a raised walk must be present in the loaded survey,
/// clear of water and containers, and inside the settlement's own sphere.
pub(in crate::settlements) fn raised_clear(
    state: &TickState,
    record: &SettlementRecord,
    (x, z): (i32, i32),
    natural: i32,
    level: i32,
) -> bool {
    (1..=DETOUR_RAISE).contains(&(level - natural))
        && (natural + 1..=level).all(|y| {
            record.contains([x, y, z])
                && !state.block_entities.contains_key(&(x, y, z))
                && state
                    .world
                    .physics_block_at(x, y, z)
                    .is_some_and(|b| construction::clearable(state, b))
        })
}

/// A street tread and the direction in which its upper half rises; [0, 0]
/// is a landing. Retain orientation in the search key: a step that enters
/// a bend sideways cannot replace a flat landing on the same column.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(in crate::settlements) struct Tread {
    pub(in crate::settlements) at: [i32; 3],
    pub(in crate::settlements) up: [i32; 2],
}

/// The short street variant of a relayout. Unlike a lot detour it may not
/// walk across undeveloped lots or use a one-block jump as a stair. The
/// caller shares its current Network survey and prices only legal changes.
pub(in crate::settlements) fn terrace(
    start: [i32; 3],
    target: [i32; 3],
    mut price: impl FnMut(Tread, Tread) -> Option<u32>,
) -> Option<Vec<Tread>> {
    use std::cmp::Reverse;
    use std::collections::BinaryHeap;
    const FLAT: [i32; 2] = [0, 0];
    const STRIDE: u32 = 12;
    const LIMIT: usize = 1024;
    let distance = |at: [i32; 3]| target[0].abs_diff(at[0]) + target[2].abs_diff(at[2]);
    let steps = |at: [i32; 3]| distance(at).max(target[1].abs_diff(at[1]));
    let start = Tread {
        at: start,
        up: FLAT,
    };
    let direct = distance(start.at);
    let mut best = HashMap::from([(start, (0_u32, start))]);
    let mut queue = BinaryHeap::from([Reverse((steps(start.at) * STRIDE, direct, start))]);
    while let Some(Reverse((estimate, _remaining, here))) = queue.pop() {
        let cost = best[&here].0;
        if cost + steps(here.at) * STRIDE != estimate {
            continue;
        }
        if here.at == target && here.up == FLAT {
            let mut route = Vec::with_capacity(direct as usize + 1);
            let mut cursor = here;
            let mut columns = HashSet::new();
            loop {
                if !columns.insert((cursor.at[0], cursor.at[2])) {
                    return None;
                }
                route.push(cursor);
                if cursor == start {
                    break;
                }
                cursor = best[&cursor].1;
            }
            route.reverse();
            return Some(route);
        }
        if best.len() >= LIMIT {
            return None;
        }
        let [x, y, z] = here.at;
        for [dx, dz] in [[1, 0], [0, 1], [-1, 0], [0, -1]] {
            let (forward, back) = ([dx, dz], [-dx, -dz]);
            if here.up != FLAT && here.up != forward && here.up != back {
                continue;
            }
            let left = distance([x + dx, y, z + dz]);
            // A dry shoulder adds at most four steps each way. Never turn a
            // blocked frontage into a search of the entire territory.
            if cost / STRIDE + left + 1 > direct + 8 + direct / 2 {
                continue;
            }
            let mut visit = |rise: i32, up| {
                let next = Tread {
                    at: [x + dx, y + rise, z + dz],
                    up,
                };
                if best
                    .get(&next)
                    .is_some_and(|&(old, _)| old <= cost + STRIDE)
                {
                    return;
                }
                // A tread route never revisits a column, so never grow a
                // branch that loops back to gain a level or a facings change.
                let mut cursor = here;
                loop {
                    if cursor.at[0] == next.at[0] && cursor.at[2] == next.at[2] {
                        return;
                    }
                    if cursor == start {
                        break;
                    }
                    cursor = best[&cursor].1;
                }
                let Some(extra) = price(next, here) else {
                    return;
                };
                let total = cost + STRIDE + extra;
                if best.get(&next).is_none_or(|&(old, _)| total < old) {
                    best.insert(next, (total, here));
                    queue.push(Reverse((total + steps(next.at) * STRIDE, left, next)));
                }
            };
            if here.up == back {
                visit(-1, FLAT);
                visit(-1, back);
            } else {
                visit(0, FLAT);
                visit(0, back);
                visit(1, forward);
            }
        }
    }
    None
}

/// Whether a detour path may stand at `(x, z)` on `level`: it paves natural
/// soil, or sits on a paid fill of vacant cells, with two clear blocks above.
fn path_ok(
    state: &TickState,
    record: &SettlementRecord,
    (natural, block): (i32, u32),
    (x, z): (i32, i32),
    level: i32,
) -> bool {
    if level == natural {
        if !soil(state, block) {
            return false;
        }
    } else {
        // The path cell itself is vacant, and every gap down to the ground is
        // filled with storage dirt: a raised path never stands over a gap.
        if !raised_clear(state, record, (x, z), natural, level)
            || !(natural + 1..=level).all(|y| {
                state
                    .world
                    .physics_block_at(x, y, z)
                    .is_some_and(|block| vacant(state, block))
            })
        {
            return false;
        }
    }
    [level + 1, level + 2].into_iter().all(|above| {
        state
            .world
            .physics_block_at(x, above, z)
            .is_some_and(|block| vacant(state, block) || construction::clearable(state, block))
    }) && (record.contains([x, level, z]) || !state.block_log.player_touched([x, level, z]))
        && !state.block_entities.contains_key(&(x, level, z))
        && !state.block_entities.contains_key(&(x, level + 1, z))
}

#[cfg(test)]
thread_local! {
    /// Village walks scanned from the world on this thread (cost observer).
    pub(super) static WALKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn walk(state: &TickState, record: &SettlementRecord) -> Nodes {
    #[cfg(test)]
    WALKS.with(|count| count.set(count.get() + 1));
    let anchor = record.anchor;
    let path = layout::paved_state(state);
    let reach = i32::try_from(record.radius)
        .unwrap_or(i32::MAX)
        .max(layout::RING)
        + 1;
    let mut nodes = Nodes::default();
    for dx in -reach..=reach {
        for dz in -reach..=reach {
            let (x, z) = (anchor[0] + dx, anchor[2] + dz);
            let Column::Ground { y, .. } = layout::sample(state, record, x, z, false) else {
                continue;
            };
            let plan = layout::cell(anchor, x, z);
            let paved =
                path.is_some_and(|path| state.world.physics_block_at(x, y, z) == Some(path));
            if paved || matches!(plan, Cell::Road | Cell::Plaza | Cell::Verge) {
                nodes.insert((x, z), y);
            }
        }
    }
    nodes
}

/// The network a plan sees: the world's own walk plus every pending project's
/// hold, so two individually valid plans cannot cut it together (D8, P2-5).
fn plan_walk(state: &TickState, record: &SettlementRecord) -> Result<Nodes, Reason> {
    let mut nodes = walk(state, record);
    mount_pending(state, record, &mut nodes)?;
    Ok(nodes)
}

/// Mount the relayouts of the settlement's other unfinished projects: their
/// detour stands, the village line they retire is gone.
fn mount_pending(
    state: &TickState,
    record: &SettlementRecord,
    nodes: &mut Nodes,
) -> Result<(), Reason> {
    let owner = crate::plugin_structures::settlement_builds::owner(record.id);
    let path = layout::paved_state(state);
    let mut retired: HashSet<(i32, i32)> = HashSet::default();
    for project in crate::settlements::construction::projects(record) {
        if project.structure.is_empty() {
            continue;
        }
        let Ok(cells) = crate::plugin_structures::pending_cells(state, &owner, &project.structure)
        else {
            continue;
        };
        for (at, target) in cells {
            if Some(target) == path
                || (project.blueprint == layout::ROAD
                    && matches!(
                        name(state, target),
                        Some("cobblestone" | "cobblestone_stairs")
                    ))
            {
                nodes.insert((at[0], at[2]), at[1]);
                continue;
            }
            if project.blueprint == layout::ROAD
                && target == state.registry.states.air
                && nodes.get(&(at[0], at[2])) == Some(&at[1])
            {
                nodes.insert((at[0], at[2]), at[1] - 1);
                continue;
            }
            // The manifest re-soils or clears this cell: village work under it
            // is the old line the project retires before its building stands.
            let village = state
                .world
                .physics_block_at(at[0], at[1], at[2])
                .and_then(|block| name(state, block))
                .is_some_and(|name| matches!(name, "dirt_path" | "farmland"));
            if village {
                retired.insert((at[0], at[2]));
            }
        }
    }
    nodes.retain(|column, _| !retired.contains(column));
    Ok(())
}

fn bell_columns(record: &SettlementRecord, nodes: &Nodes) -> Vec<(i32, i32)> {
    let [ax, _, az] = record.anchor;
    let mut seeds = Vec::new();
    for ring in 0..=PLAZA {
        for dx in -ring..=ring {
            for dz in -ring..=ring {
                if dx.abs().max(dz.abs()) == ring && nodes.contains_key(&(ax + dx, az + dz)) {
                    seeds.push((ax + dx, az + dz));
                }
            }
        }
    }
    seeds
}

/// Nodes reachable on foot from `seeds`.
fn within(nodes: &Nodes, seeds: &[(i32, i32)]) -> HashSet<(i32, i32)> {
    let mut seen: HashSet<(i32, i32)> = HashSet::default();
    let mut queue: VecDeque<(i32, i32)> = VecDeque::new();
    for &seed in seeds {
        if nodes.contains_key(&seed) && seen.insert(seed) {
            queue.push_back(seed);
        }
    }
    while let Some(column) = queue.pop_front() {
        let y = nodes[&column];
        for [dx, dz] in [[1, 0], [-1, 0], [0, 1], [0, -1]] {
            let next = (column.0 + dx, column.1 + dz);
            if seen.contains(&next) {
                continue;
            }
            if let Some(&ny) = nodes.get(&next)
                && (ny - y).abs() <= 1
            {
                seen.insert(next);
                queue.push_back(next);
            }
        }
    }
    seen
}

pub(crate) fn dirt_path(state: &TickState) -> Option<u32> {
    layout::paved_state(state)
}

#[cfg(test)]
#[path = "relayout_tests.rs"]
mod tests;
