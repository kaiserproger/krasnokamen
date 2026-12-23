//! Ground navigation shared by tick-owned mob goals and route probes.
//! The caller chooses the endpoint rule and movement profile. Paths are
//! stacks (next step last); even a failed search may yield a partial route.
use super::TickState;
use crate::boundary::BlockPos;
use crate::registry::CoreRegistry;
use crate::tick_budget::{Consumer, Kind};
use mc_world::BlockStateId;
use rustc_hash::FxHashMap;
use std::cmp::Reverse;
use std::collections::BinaryHeap;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Goal {
    Exact,
    Adjacent,
    Interaction,
}

#[derive(Clone, Copy)]
pub(crate) struct Node {
    pos: BlockPos,
    parent: usize,
    cost: u32,
    expanded: bool,
}

/// Reused within a dimension. The frontier and visited nodes always belong
/// to one search; only the resident loop can share terrain between searches.
#[derive(Default)]
pub(crate) struct RouteScratch {
    pub(crate) nodes: Vec<Node>,
    visited: FxHashMap<BlockPos, usize>,
    pub(crate) standing_cache: FxHashMap<BlockPos, Option<Floor>>,
    /// Solid bodies the active search must not plan through. The search
    /// clears them so no later caller inherits stale moving bodies.
    pub(super) avoid_bodies: Vec<([f64; 3], f64, f64)>,
    brain_floor_batch: Option<BrainFloorBatch>,
    #[cfg(test)]
    pub(crate) disable_standing_memo: bool,
    open: BinaryHeap<Reverse<(u32, u32, u32, usize)>>,
}

/// The resident loop fixes the world and registry. Pending edits can change
/// again without a revision bump, even cancelling completely before fold.
#[derive(Default, PartialEq)]
struct BrainFloorBatch {
    revisions: Option<(u64, u64)>,
    width: f64,
    height: f64,
    can_open_doors: bool,
}

impl RouteScratch {
    pub(crate) fn set_brain_floor_batch(&mut self, enabled: bool) {
        self.standing_cache.clear();
        self.brain_floor_batch = enabled.then(BrainFloorBatch::default);
    }

    fn prepare_floors(
        &mut self,
        ctx: &RouteCtx<'_>,
        width: f64,
        height: f64,
        can_open_doors: bool,
    ) {
        let reuse = self.brain_floor_batch.as_mut().is_some_and(|last| {
            let current = BrainFloorBatch {
                revisions: (ctx.consumer == Consumer::Brain && ctx.world.overlay_is_empty())
                    .then(|| (ctx.world.revision_now(), ctx.world.active_revision())),
                width,
                height,
                can_open_doors,
            };
            let same = current.revisions.is_some() && current == *last;
            *last = current;
            same
        });
        if !reuse {
            self.standing_cache.clear();
        }
    }
}

/// The cell key already fixes x/z. Keep the exact height and the two facts
/// about the body sweep that the router would otherwise have to resample.
#[derive(Clone, Copy)]
pub(crate) struct Floor {
    y: f64,
    clear_column: bool,
    water: bool,
}

impl Floor {
    fn position(self, cell: BlockPos) -> [f64; 3] {
        [f64::from(cell.x) + 0.5, self.y, f64::from(cell.z) + 0.5]
    }
}

/// Rises above the departure floor at which a living-entity jump (0.42
/// blocks/tick decaying under gravity; ticks above one block: 1.157, 1.234,
/// 1.229, 1.144) can cross a ledge edge: the free-flight height first, then
/// the heights a low departure ceiling caps the rise to (just over one block).
const JUMP_CROSSING_RISES: [f64; 3] = [1.16, 1.10, 1.05];

pub(crate) fn at(pos: [f64; 3]) -> BlockPos {
    BlockPos {
        x: pos[0].floor() as i32,
        y: pos[1].ceil() as i32,
        z: pos[2].floor() as i32,
    }
}
pub(crate) fn centre(pos: BlockPos) -> [f64; 3] {
    [
        f64::from(pos.x) + 0.5,
        f64::from(pos.y),
        f64::from(pos.z) + 0.5,
    ]
}
pub(crate) fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    (a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)
}

pub(crate) fn interactable_door(registry: &CoreRegistry, id: u32) -> bool {
    registry
        .mob_interactable_doors
        .get(id as usize)
        .copied()
        .unwrap_or(false)
}

/// The villager will open this door, not remove it. Both open and closed
/// states must predict the *same* hinge panel because a toggle preserves
/// villager route revisions. Look up the sibling without cloning properties.
fn open_state(registry: &CoreRegistry, id: u32) -> Option<u32> {
    let current = registry.blocks.by_id(BlockStateId(id))?;
    if current
        .properties
        .iter()
        .any(|(k, v)| k == "open" && v == "true")
    {
        return Some(id);
    }
    current.block.states.iter().find_map(|&candidate| {
        let other = registry.blocks.by_id(candidate)?;
        current
            .properties
            .iter()
            .zip(&other.properties)
            .all(|(a, b)| if a.0 == "open" { b.1 == "true" } else { a == b })
            .then_some(candidate.0)
    })
}

/// Disjoint tick borrows for route search: world/registry reads plus the one
/// global budget, with the dimension and consumer whose allowance is charged.
pub(crate) struct RouteCtx<'a> {
    pub(crate) world: &'a crate::world::ChunkWorld,
    pub(crate) registry: &'a std::sync::Arc<CoreRegistry>,
    pub(crate) dimension: crate::dimensions::Dimension,
    pub(crate) consumer: Consumer,
    pub(crate) budget: &'a mut crate::tick_budget::Budget,
}

impl<'a> RouteCtx<'a> {
    pub(crate) fn tick(state: &'a mut TickState, consumer: Consumer) -> Self {
        Self {
            world: &state.world,
            registry: &state.registry,
            dimension: state.dimension,
            consumer,
            budget: &mut state.tick_budget,
        }
    }

    pub(crate) fn admit(&mut self) -> bool {
        self.budget
            .note_demand(self.dimension, self.consumer, Kind::PathNode, 1);
        self.budget
            .allowance(self.dimension, self.consumer, Kind::PathNode)
            > 0
            // Full brain admission already paid its decision before processing.
            && (self.consumer == Consumer::Brain
                || self
                    .budget
                    .try_charge(self.dimension, self.consumer, Kind::Decision, 1))
    }
}

/// Exact shape overlap, not the material classification: stairs/slabs/fences
/// retain their real collision geometry and unloaded blocks remain obstacles.
/// Spawn/placement clearance: any fluid in the body or its support refuses.
pub(crate) fn clear_body(
    world: &crate::world::ChunkWorld,
    registry: &std::sync::Arc<CoreRegistry>,
    pos: [f64; 3],
    width: f64,
    height: f64,
) -> bool {
    body_clear(
        &world.physics_reader(),
        registry,
        pos,
        width,
        height,
        false,
        false,
    )
    .is_some()
}

/// Walking clearance for routes and motion. Like vanilla ground navigation a
/// body may wade through water that covers only its feet (a shallow flow or a
/// one-block ford, e.g. spring water spilling over village streets and
/// bridges); water reaching the head cell and all lava still refuse.
pub(crate) fn clear_body_for_route(
    world: &crate::world::ChunkWorld,
    registry: &std::sync::Arc<CoreRegistry>,
    pos: [f64; 3],
    width: f64,
    height: f64,
    can_open_doors: bool,
) -> bool {
    body_clear(
        &world.physics_reader(),
        registry,
        pos,
        width,
        height,
        can_open_doors,
        true,
    )
    .is_some()
}

fn body_clear(
    reader: &crate::world::PhysicsReader<'_>,
    registry: &std::sync::Arc<CoreRegistry>,
    pos: [f64; 3],
    width: f64,
    height: f64,
    can_open_doors: bool,
    wade: bool,
) -> Option<Floor> {
    let mut clear_column = true;
    let mut water = false;
    let min = [pos[0] - width, pos[1] + 1e-6, pos[2] - width];
    let max = [pos[0] + width, pos[1] + height - 1e-6, pos[2] + width];
    let foot = min[1].floor() as i32;
    // A body shorter than one block has its head in the foot row, so a ford
    // also needs a dry row above the feet: a pond floor is not a ford.
    let top = (max[1].floor() as i32).max(if wade { foot + 1 } else { foot });
    for x in min[0].floor() as i32..=max[0].floor() as i32 {
        for y in (foot - 1)..=top {
            for z in min[2].floor() as i32..=max[2].floor() as i32 {
                let id = reader.resident_block_at(x, y, z)?;
                // Fractional-height floors put water in the sampled row below
                // the feet; it cannot obstruct a walking body above the floor.
                match registry.materials.classify(id) {
                    mc_physics::BlockMaterial::Lava => return None,
                    mc_physics::BlockMaterial::Water if !wade || y > foot => return None,
                    mc_physics::BlockMaterial::Water => {
                        // The route penalty uses only the actual centre foot
                        // block, not the support or a wide body's wet flank.
                        water |= x == pos[0].floor() as i32
                            && y == pos[1].floor() as i32
                            && z == pos[2].floor() as i32;
                    }
                    _ => {}
                }
                let id = if can_open_doors && interactable_door(registry, id) {
                    open_state(registry, id)?
                } else {
                    id
                };
                for shape in registry.collision_boxes.get(id as usize)?.iter() {
                    let b = shape.as_blocks();
                    if min[1] < f64::from(y) + b[4] - 1e-6 && max[1] > f64::from(y) + b[1] + 1e-6 {
                        clear_column = false;
                        if min[0] < f64::from(x) + b[3] - 1e-6
                            && max[0] > f64::from(x) + b[0] + 1e-6
                            && min[2] < f64::from(z) + b[5] - 1e-6
                            && max[2] > f64::from(z) + b[2] + 1e-6
                        {
                            return None;
                        }
                    }
                }
            }
        }
    }
    Some(Floor {
        y: pos[1],
        clear_column,
        water,
    })
}

pub(crate) fn standing(
    world: &crate::world::ChunkWorld,
    registry: &std::sync::Arc<CoreRegistry>,
    cell: BlockPos,
    width: f64,
    height: f64,
) -> Option<[f64; 3]> {
    standing_for_route(world, registry, cell, width, height, false)
}

/// `can_open_doors` marks the villager navigation profile: such a body opens
/// `#mob_interactable_doors` and, like vanilla `setCanFloat`, floats over deep
/// water (see [`floating_stand`]).
pub(crate) fn standing_for_route(
    world: &crate::world::ChunkWorld,
    registry: &std::sync::Arc<CoreRegistry>,
    cell: BlockPos,
    width: f64,
    height: f64,
    can_open_doors: bool,
) -> Option<[f64; 3]> {
    route_floor(world, registry, cell, width, height, can_open_doors)
        .map(|floor| floor.position(cell))
}

fn route_floor(
    world: &crate::world::ChunkWorld,
    registry: &std::sync::Arc<CoreRegistry>,
    cell: BlockPos,
    width: f64,
    height: f64,
    can_open_doors: bool,
) -> Option<Floor> {
    let reader = world.physics_reader();
    let id = reader.resident_block_at(cell.x, cell.y - 1, cell.z)?;
    let shapes = registry.collision_boxes.get(id as usize)?;
    let top = shapes
        .iter()
        .filter_map(|b| {
            let b = b.as_blocks();
            (b[0] <= 0.5 && b[3] >= 0.5 && b[2] <= 0.5 && b[5] >= 0.5 && b[4] <= 1.0)
                .then_some(b[4])
        })
        .max_by(f64::total_cmp);
    let mut pos = centre(cell);
    pos[1] = match top {
        Some(top) => f64::from(cell.y - 1) + top,
        None if can_open_doors => floating_level(world, registry, cell, id)?,
        None => return None,
    };
    body_clear(&reader, registry, pos, width, height, can_open_doors, true)
}

/// A swimmer's feet rest this far below the water surface (vanilla swims up
/// until the water is shallower than its 0.4-block fluid jump threshold).
const FLOAT_DEPTH: f64 = 0.3;

/// Vanilla `setCanFloat` with `WalkNodeEvaluator`: a floating mob uses the
/// water surface as its floor. Over water at least two blocks deep (shallower
/// water is waded on its bed) the first row above the water is standable with
/// the feet [`FLOAT_DEPTH`] under the surface, if the body fits there.
pub(crate) fn floating_stand(
    world: &crate::world::ChunkWorld,
    registry: &std::sync::Arc<CoreRegistry>,
    cell: BlockPos,
    width: f64,
    height: f64,
) -> Option<[f64; 3]> {
    let id = world.block_at(cell.x, cell.y - 1, cell.z)?;
    let mut pos = centre(cell);
    pos[1] = floating_level(world, registry, cell, id)?;
    clear_body_for_route(world, registry, pos, width, height, true).then_some(pos)
}

fn floating_level(
    world: &crate::world::ChunkWorld,
    registry: &CoreRegistry,
    cell: BlockPos,
    support: u32,
) -> Option<f64> {
    let water = |id| registry.materials.classify(id) == mc_physics::BlockMaterial::Water;
    (water(support) && water(world.block_at(cell.x, cell.y - 2, cell.z)?))
        .then_some(f64::from(cell.y) - FLOAT_DEPTH)
}

/// The body falls straight down the landing column from `from_y` to the
/// landing position `end`; every unit-spaced body position on the way (a body
/// is taller than one block) must be clear.
fn drop_shaft_clear(
    world: &crate::world::ChunkWorld,
    registry: &std::sync::Arc<CoreRegistry>,
    end: [f64; 3],
    from_y: f64,
    width: f64,
    height: f64,
    can_open_doors: bool,
) -> bool {
    let mut y = from_y;
    while y > end[1] + 1e-6 {
        if !clear_body_for_route(
            world,
            registry,
            [end[0], y, end[2]],
            width,
            height,
            can_open_doors,
        ) {
            return false;
        }
        y -= 1.0;
    }
    true
}

/// Short work/interaction ray, from an adult's eye to the block.
/// Callers have already bounded the range. The target's own shape is usable;
/// another block, including a closed door, cannot be used through. Check the
/// row below for shapes taller than one block, just like walking clearance.
pub(crate) fn interaction_clear(
    world: &crate::world::ChunkWorld,
    registry: &CoreRegistry,
    mut from: [f64; 3],
    target: BlockPos,
) -> bool {
    from[1] += 1.62;
    let mut end = centre(target);
    end[1] += 0.5;
    // For stacked cubes (e.g. a trunk) a steeper-than-45° centre ray hits
    // the upper cube first. Aim at the near face of the lower one instead.
    // Keep the ordinary centre ray over low obstacles to an uncovered block.
    let axis = if (from[0] - end[0]).abs() >= (from[2] - end[2]).abs() {
        0
    } else {
        2
    };
    let reader = world.physics_reader();
    let side = from[axis] - end[axis];
    if side.abs() > 0.5
        && side.abs() < from[1] - end[1]
        && [target.y + 1, target.y].into_iter().all(|y| {
            reader
                .resident_block_at(target.x, y, target.z)
                .and_then(|id| registry.collision_boxes.get(id as usize))
                .is_some_and(|boxes| boxes.as_ref() == [mc_physics::BlockCollisionBox::FULL_BLOCK])
        })
    {
        end[axis] += side.signum() * 0.5;
    }
    let delta = std::array::from_fn(|i| end[i] - from[i]);
    let lo = |i: usize| from[i].min(end[i]).floor() as i32;
    let hi = |i: usize| from[i].max(end[i]).floor() as i32;
    for x in lo(0)..=hi(0) {
        for z in lo(2)..=hi(2) {
            for y in lo(1) - 1..=hi(1) {
                if (x, y, z) == (target.x, target.y, target.z) {
                    continue;
                }
                let Some(boxes) = reader
                    .resident_block_at(x, y, z)
                    .and_then(|id| registry.collision_boxes.get(id as usize))
                else {
                    return false;
                };
                for shape in boxes.iter() {
                    let bounds = shape.as_blocks();
                    let offset = [f64::from(x), f64::from(y), f64::from(z)];
                    let min = std::array::from_fn(|i| offset[i] + bounds[i]);
                    let max = std::array::from_fn(|i| offset[i] + bounds[i + 3]);
                    if crate::projectiles::flight::segment_enters(from, delta, min, max).is_some() {
                        return false;
                    }
                }
            }
        }
    }
    true
}

/// Whether a body walks from the standing point `begin` to the adjacent
/// standing point `end`: the navigator's own edge rule, shared so a planner that
/// proves a route proves the graph the router searches. A jump requires
/// headroom over the starting column; a drop traverses the edge horizontally
/// before falling. A real jump (above step height) clears the ledge only while
/// the body is high, so the crossing needs headroom at the highest height the
/// departure column lets the jump reach.
pub(crate) fn walk_edge(
    world: &crate::world::ChunkWorld,
    registry: &std::sync::Arc<CoreRegistry>,
    begin: [f64; 3],
    end: [f64; 3],
    width: f64,
    height: f64,
    can_open_doors: bool,
) -> bool {
    let clear =
        |pos: [f64; 3]| clear_body_for_route(world, registry, pos, width, height, can_open_doors);
    let travel_y = begin[1].max(end[1]);
    let crossing_y = if end[1] > begin[1] + mc_physics::STEP_HEIGHT {
        JUMP_CROSSING_RISES
            .iter()
            .map(|rise| begin[1] + rise)
            .find(|&y| clear([begin[0], y, begin[2]]))
            .map_or(travel_y, |y| y.max(travel_y))
    } else {
        travel_y
    };
    clear([begin[0], travel_y, begin[2]])
        && clear([
            (begin[0] + end[0]) * 0.5,
            crossing_y,
            (begin[2] + end[2]) * 0.5,
        ])
        && (end[1] >= begin[1]
            || drop_shaft_clear(
                world,
                registry,
                end,
                travel_y,
                width,
                height,
                can_open_doors,
            ))
}

/// Highest a body may hover above the floor it just left, measured from that
/// floor: a jump rises 1.25 blocks.
const JUMP_APEX: f64 = 1.3;

/// Whether a collision top lies under the body's feet.
fn resting(ctx: &RouteCtx<'_>, body: [f64; 3], width: f64) -> bool {
    let row = (body[1] - 1e-4).floor() as i32;
    for x in (body[0] - width).floor() as i32..=(body[0] + width).floor() as i32 {
        for z in (body[2] - width).floor() as i32..=(body[2] + width).floor() as i32 {
            let boxes = ctx
                .world
                .block_at(x, row, z)
                .and_then(|id| ctx.registry.collision_boxes.get(id as usize));
            for shape in boxes.into_iter().flat_map(|boxes| boxes.iter()) {
                let b = shape.as_blocks();
                if (f64::from(row) + b[4] - body[1]).abs() < 1e-3
                    && body[0] - width < f64::from(x) + b[3] - 1e-6
                    && body[0] + width > f64::from(x) + b[0] + 1e-6
                    && body[2] - width < f64::from(z) + b[5] - 1e-6
                    && body[2] + width > f64::from(z) + b[2] + 1e-6
                {
                    return true;
                }
            }
        }
    }
    false
}

/// Cell a route starts from. A body mid-jump hovers above its floor, so its
/// cell is one or two rows too high: a step the floor cannot make looks like a
/// one-block rise, and a builder jumping at a two-block wall replanned the same
/// impossible route forever. Such a body starts from the floor it left.
fn grounded_start(
    ctx: &RouteCtx<'_>,
    cache: &mut RouteScratch,
    body: [f64; 3],
    width: f64,
    height: f64,
    can_open_doors: bool,
) -> BlockPos {
    let cell = at(body);
    if resting(ctx, body, width) {
        return cell;
    }
    (0..=2)
        .map(|drop| BlockPos {
            y: cell.y - drop,
            ..cell
        })
        .find(|&below| {
            standing_memo(ctx, cache, below, width, height, can_open_doors)
                .is_some_and(|floor| floor.y <= body[1] + 1e-6 && body[1] - floor.y <= JUMP_APEX)
        })
        .unwrap_or(cell)
}

/// Whether a body sweeping from `from` to `to` overlaps a solid body outside
/// the static block graph. Cardinal edges sweep an axis-aligned box.
fn body_blocks_route(
    avoid: &[([f64; 3], f64, f64)],
    from: [f64; 3],
    to: [f64; 3],
    width: f64,
    height: f64,
) -> bool {
    let min_x = from[0].min(to[0]) - width;
    let max_x = from[0].max(to[0]) + width;
    let min_z = from[2].min(to[2]) - width;
    let max_z = from[2].max(to[2]) + width;
    let min_y = from[1].min(to[1]);
    let max_y = from[1].max(to[1]) + height;
    avoid.iter().any(|&(pos, half_width, body_height)| {
        pos[0] + half_width > min_x
            && pos[0] - half_width < max_x
            && pos[2] + half_width > min_z
            && pos[2] - half_width < max_z
            && pos[1] + body_height > min_y
            && pos[1] < max_y
    })
}

fn heuristic(a: BlockPos, b: BlockPos) -> u32 {
    (a.x.abs_diff(b.x) + a.z.abs_diff(b.z) + a.y.abs_diff(b.y)).saturating_mul(10)
}

/// Weighted A* keeps a route bounded when a nearby target is behind a
/// wall: favour closing the remaining distance over flooding every equally
/// short street on the wrong side. Routes need only be valid, not shortest.
fn search_priority(cost: u32, pos: BlockPos, target: BlockPos) -> (u32, u32) {
    let remaining = heuristic(pos, target);
    (cost.saturating_add(remaining.saturating_mul(8)), remaining)
}

pub(crate) fn find_path_exact(
    state: &mut TickState,
    cache: &mut RouteScratch,
    start: [f64; 3],
    target: BlockPos,
    width: f64,
    height: f64,
    path: &mut Vec<BlockPos>,
) -> bool {
    let mut ctx = RouteCtx::tick(state, Consumer::Allocator);
    find_path_exact_ctx(&mut ctx, cache, start, target, width, height, path)
}

pub(crate) fn find_path_exact_ctx(
    ctx: &mut RouteCtx<'_>,
    cache: &mut RouteScratch,
    start: [f64; 3],
    target: BlockPos,
    width: f64,
    height: f64,
    path: &mut Vec<BlockPos>,
) -> bool {
    if !ctx.admit() {
        return false;
    }
    let cell = at(start);
    let horizontal = cell
        .x
        .abs_diff(target.x)
        .max(cell.z.abs_diff(target.z))
        .saturating_add(8)
        .clamp(48, 128);
    let vertical = cell.y.abs_diff(target.y).saturating_add(4).clamp(16, 128);
    find_path_limited_ctx(
        ctx,
        cache,
        start,
        target,
        width,
        height,
        path,
        Goal::Exact,
        horizontal,
        vertical,
        false,
        usize::MAX,
    )
}

/// The ordinary native router with an additional caller-owned expansion cap.
/// Admission still belongs to RouteCtx and every expanded node charges the
/// same global budget. A false result includes truncation.
#[allow(clippy::too_many_arguments)]
pub(crate) fn find_path_limited_ctx(
    ctx: &mut RouteCtx<'_>,
    cache: &mut RouteScratch,
    start: [f64; 3],
    target: BlockPos,
    width: f64,
    height: f64,
    path: &mut Vec<BlockPos>,
    goal: Goal,
    horizontal: u32,
    vertical: u32,
    can_open_doors: bool,
    node_limit: usize,
) -> bool {
    path.clear();
    cache.nodes.clear();
    cache.visited.clear();
    cache.open.clear();
    cache.prepare_floors(ctx, width, height, can_open_doors);
    let body = start;
    let start = grounded_start(ctx, cache, body, width, height, can_open_doors);
    cache.nodes.push(Node {
        pos: start,
        parent: 0,
        cost: 0,
        expanded: false,
    });
    cache.visited.insert(start, 0);
    let (score, remaining) = search_priority(0, start, target);
    cache.open.push(Reverse((score, remaining, 0, 0)));
    let mut closest = 0;
    // The heap already stores this position's heuristic as its tie-breaker.
    let mut closest_remaining = remaining;
    let mut expanded = 0;
    while let Some(Reverse((_, remaining, queued_cost, index))) = cache.open.pop() {
        let node = cache.nodes[index];
        // A cheaper predecessor may have superseded this queued entry. Do not
        // spend one of the shared tick nodes expanding it a second time.
        if node.cost != queued_cost {
            continue;
        }
        // An A* node needs expansion at most once. Retaining the first route
        // is sufficient for navigation and prevents terrain alternatives from
        // repeatedly consuming the shared per-tick allowance.
        if cache.nodes[index].expanded {
            continue;
        }
        cache.nodes[index].expanded = true;
        if expanded == node_limit {
            break;
        }
        expanded += 1;
        if !ctx
            .budget
            .try_charge(ctx.dimension, ctx.consumer, Kind::PathNode, 1)
        {
            break;
        }
        if remaining < closest_remaining {
            closest = index;
            closest_remaining = remaining;
        }
        let reached = if goal == Goal::Exact {
            node.pos == target
        } else {
            node.pos.x.abs_diff(target.x) <= 1
                && node.pos.z.abs_diff(target.z) <= 1
                && node.pos.y.abs_diff(target.y) <= 1
                // Diagonal proximity alone can end a route across a sealed
                // corner. Continue A* around it to an actual interaction side.
                && (goal != Goal::Interaction || interaction_clear(
                    ctx.world,
                    ctx.registry,
                    if index == 0 { body } else { centre(node.pos) },
                    target,
                ))
        };
        if reached {
            let mut i = index;
            while i != 0 {
                path.push(cache.nodes[i].pos);
                i = cache.nodes[i].parent;
            }
            cache.avoid_bodies.clear();
            return true;
        }
        if cache.nodes.len() >= 8_192 {
            break;
        }
        // The first node is where the body really is: a rim over water or a
        // ledge edge has no standable support below its cell centre.
        let origin = standing_memo(ctx, cache, node.pos, width, height, can_open_doors);
        let begin = origin.map_or_else(
            || if index == 0 { body } else { centre(node.pos) },
            |floor| floor.position(node.pos),
        );
        for (dx, dz) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
            let (x, z) = (node.pos.x + dx, node.pos.z + dz);
            // Activity is a column property. Only resident brains must stay
            // within simulation distance; other consumers may use the margin.
            if start.x.abs_diff(x) > horizontal
                || start.z.abs_diff(z) > horizontal
                || (ctx.consumer == Consumer::Brain
                    && !ctx.world.is_active(x.div_euclid(16), z.div_euclid(16)))
            {
                continue;
            }
            for dy in [0, 1, -1, -2, -3] {
                let y = node.pos.y + dy;
                if start.y.abs_diff(y) > vertical {
                    continue;
                }
                let next = BlockPos { x, y, z };
                let Some(end) = standing_memo(ctx, cache, next, width, height, can_open_doors)
                else {
                    continue;
                };
                if body_blocks_route(
                    &cache.avoid_bodies,
                    begin,
                    end.position(next),
                    width,
                    height,
                ) {
                    continue;
                }
                let old = cache.visited.get(&next).copied();
                if old.is_some_and(|i| cache.nodes[i].expanded) {
                    continue;
                }
                // At equal height the midpoint samples a subset of the two
                // adjacent bodies' blocks. No box in their vertical span means
                // the whole crossing is clear, not merely the two centres.
                let level_clear = end.clear_column
                    && origin.is_some_and(|floor| floor.clear_column && floor.y == end.y);
                if !level_clear
                    && !walk_edge(
                        ctx.world,
                        ctx.registry,
                        begin,
                        end.position(next),
                        width,
                        height,
                        can_open_doors,
                    )
                {
                    continue;
                }
                // The 8x heuristic can spend vanilla's WATER malus (8) in
                // one forward step. Charge 32 cardinal steps instead: prefer
                // dry detours and well rims, but keep a sole ford traversable.
                let water_cost = if end.water { 32 * 10 } else { 0 };
                let cost = node.cost + 10 + dy.unsigned_abs() * 4 + water_cost;
                let i = if let Some(old) = old {
                    if cache.nodes[old].cost <= cost {
                        break;
                    }
                    cache.nodes[old].parent = index;
                    cache.nodes[old].cost = cost;
                    old
                } else {
                    let i = cache.nodes.len();
                    cache.nodes.push(Node {
                        pos: next,
                        parent: index,
                        cost,
                        expanded: false,
                    });
                    cache.visited.insert(next, i);
                    i
                };
                let (score, remaining) = search_priority(cost, next, target);
                cache.open.push(Reverse((score, remaining, cost, i)));
                break;
            }
        }
    }
    cache.avoid_bodies.clear();
    // Navigation may still flee/stroll toward the closest reachable cell;
    // POI acquisition requires the successful return and never claims it.
    while closest != 0 {
        path.push(cache.nodes[closest].pos);
        closest = cache.nodes[closest].parent;
    }
    false
}

fn standing_memo(
    ctx: &RouteCtx<'_>,
    cache: &mut RouteScratch,
    cell: BlockPos,
    width: f64,
    height: f64,
    can_open_doors: bool,
) -> Option<Floor> {
    let sample = || route_floor(ctx.world, ctx.registry, cell, width, height, can_open_doors);
    #[cfg(test)]
    if cache.disable_standing_memo {
        return sample();
    }
    *cache.standing_cache.entry(cell).or_insert_with(sample)
}

#[cfg(test)]
#[path = "navigation_tests.rs"]
mod tests;
