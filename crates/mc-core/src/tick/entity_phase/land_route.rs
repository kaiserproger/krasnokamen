//! The ground router handles water edges; player contact needs a local
//! detour instead, since the block graph cannot see a moving body.
use super::{
    BlockPos, EntityId, ReadRow, StepCtx, TickSampler, TickState, WorkerSampler, navigation,
    solid_contact, unchanged_entity_footprint,
};
use crate::tick_budget::Consumer;
use mc_physics::{BlockMaterial, BlockSampler, TICK_SECONDS, mth::floor_i32};
use rustc_hash::FxHashMap;

/// Cell offsets keep rare requests out of the hot row's full-size coordinates.
pub(super) enum Step {
    Horse([i8; 2]),
    Search([i8; 3]),
    Follow,
    Pursue(u8),
    Detour,
}

struct Route {
    goal: BlockPos,
    path: Vec<BlockPos>,
    expires: u64,
}

struct Detour {
    target: EntityId,
    player: EntityId,
    obstacle: [f64; 3],
    axis: usize,
    exit: Option<[f64; 3]>,
    next_tick: u64,
    expires: u64,
}

const CLEARANCE: f64 = 0.01;

/// Check the whole swept footprint of one level, axis-aligned leg. A floor
/// under the centre alone would let the outside shoulder cross a drop.
fn level_leg(sampler: &TickSampler<'_>, row: &ReadRow, a: [f64; 3], b: [f64; 3]) -> bool {
    use mc_physics::Vec3;
    let y = a[1].ceil() as i32 - 1;
    let range = |i: usize| {
        floor_i32(a[i].min(b[i]) - row.half_width)..(a[i].max(b[i]) + row.half_width).ceil() as i32
    };
    for x in range(0) {
        for z in range(2) {
            let mut supported = false;
            sampler.collision_boxes_at(x, y, z, &mut |shape| {
                let [x0, _, z0, x1, top, z1] = shape.as_blocks();
                supported |=
                    f64::from(y) + top == a[1] && x0 == 0.0 && z0 == 0.0 && x1 == 1.0 && z1 == 1.0;
            });
            if !supported || sampler.material_at(x, floor_i32(a[1]), z).is_fluid() {
                return false;
            }
        }
    }
    mc_physics::resolve_collision_displacement(
        sampler,
        Vec3::new(a[0], a[1], a[2]),
        row.aabb(),
        Vec3::new(b[0] - a[0], 0.0, b[2] - a[2]),
        false,
        0.0,
    )
    .is_some_and(|step| !step.collided)
}

impl Detour {
    fn plan(state: &TickState, row: &ReadRow, pos: [f64; 3], axis: usize) -> Option<Self> {
        let chase = state.hostile.targets.get(&row.id)?;
        let side = 2 - axis;
        let forward = (chase.last_seen[axis] - pos[axis]).signum();
        let blocker = state.entities.player_slots().find(|&slot| {
            let player = state.entities.body(slot);
            let at = state.entities.pos(slot);
            let gap = row.half_width + player.half_width;
            player.id != chase.id
                && at[1] < pos[1] + row.height
                && at[1] + player.height > pos[1]
                && ((at[axis] - pos[axis]) * forward - gap).abs() < 1e-7
                && (at[side] - pos[side]).abs() < gap
        })?;
        let player = state.entities.body(blocker);
        let obstacle = state.entities.pos(blocker);
        let gap = row.half_width + player.half_width + CLEARANCE;
        let sampler = TickSampler {
            world: &state.world,
            registry: &state.registry,
        };
        let near = if pos[side] < obstacle[side] {
            -1.0
        } else {
            1.0
        };
        let exit = [near, -near].into_iter().find_map(|sign| {
            let mut corner = pos;
            corner[side] = obstacle[side] + sign * gap;
            let mut end = corner;
            end[axis] = obstacle[axis] + forward * gap;
            (level_leg(&sampler, row, pos, corner)
                && level_leg(&sampler, row, corner, end)
                && solid_contact::limit(state, row.slot, corner, true, &sampler, None) == corner)
                .then_some(end)
        });
        Some(Self {
            target: chase.id,
            player: player.id,
            obstacle,
            axis,
            exit,
            next_tick: state.tick + 1,
            expires: state.tick + 20,
        })
    }
}

#[derive(Default)]
pub(super) struct Goals {
    pub(super) horse_nodes: FxHashMap<EntityId, [i32; 2]>,
    routes: FxHashMap<EntityId, Route>,
    detours: FxHashMap<EntityId, Detour>,
}

impl Goals {
    pub(super) fn pursue(
        &self,
        row: &ReadRow,
        ctx: &StepCtx,
        target: EntityId,
        drive: &mut [f64; 3],
    ) -> Step {
        if let Some(turn) = self.detours.get(&row.id)
            && turn.next_tick == ctx.tick
            && ctx.tick < turn.expires
            && target == turn.target
            && let Some(player) = ctx.entities.slot_of(turn.player)
            && ctx.entities.pos(player) == turn.obstacle
            && unchanged_entity_footprint(
                turn.obstacle,
                ctx.entities.body(player).half_width + 2.0 * row.half_width + CLEARANCE,
                ctx.chunk_revision,
                ctx.world.pending_block_chunks(),
                ctx.unchanged_since,
            )
        {
            // Negative cache: keep trying the direct drive, not both probes.
            let Some(mut next) = turn.exit else {
                return Step::Detour;
            };
            let side = 2 - turn.axis;
            let radius = (next[side] - turn.obstacle[side]).abs();
            if row.pos[1] == next[1]
                && (row.pos[side] - turn.obstacle[side]).abs() <= radius
                && (row.pos[turn.axis] - turn.obstacle[turn.axis]).abs() <= radius
                && (next[turn.axis] - row.pos[turn.axis]) * drive[turn.axis] > 0.0
            {
                if (next[side] - row.pos[side]).abs() > 1e-7 {
                    next[turn.axis] = row.pos[turn.axis];
                }
                *drive = mc_entity_motion::steer(row.movement, row.pos, next, f64::from(row.speed));
                return Step::Detour;
            }
        }
        Step::Pursue(if drive[0].abs() >= drive[2].abs() {
            0
        } else {
            2
        })
    }

    pub(super) fn redirect(
        &self,
        row: &ReadRow,
        sampler: &WorkerSampler<'_, '_>,
        target: [f64; 3],
        drive: &mut [f64; 3],
    ) -> Option<Step> {
        if row.movement != mc_blueprint::MovementClass::Walker
            || (drive[0] == 0.0 && drive[2] == 0.0)
        {
            return None;
        }
        if let Some(route) = self.routes.get(&row.id)
            && route.goal == navigation::at(target)
        {
            // An empty, short-lived route means no usable bypass: wade normally.
            let cell = *route.path.last()?;
            let next = navigation::centre(cell);
            if (next[0] - row.pos[0]).abs() < 2.0 && (next[2] - row.pos[2]).abs() < 2.0 {
                *drive = mc_entity_motion::steer(row.movement, row.pos, next, f64::from(row.speed));
                return Some(Step::Follow);
            }
        }
        if !row.ground {
            return None;
        }
        let from = navigation::at(row.pos);
        let lead = |axis: usize| {
            let v = drive[axis];
            let edge = if v == 0.0 {
                0.0
            } else {
                row.half_width.copysign(v)
            };
            floor_i32(row.pos[axis] + edge + v * TICK_SECONDS)
        };
        let (x, z) = (lead(0), lead(2));
        if (x, z) == (from.x, from.z) {
            return None;
        }
        // Both surface flows and sunken fords. Never divert a body already
        // wading: its ordinary drive (including shore recovery) owns the exit.
        let water = |x, y, z| sampler.material_at(x, y, z) == BlockMaterial::Water;
        // A relative walker integrates its drive as acceleration, not a
        // one-tick displacement. Cutting it at a surface flow discards the
        // previous dry step's momentum before the body reaches the water.
        // A sunken ford still needs a route before stepping off its bank.
        if !(water(x, from.y - 1, z) || (!row.relative_walk && water(x, from.y, z)))
            || water(from.x, from.y, from.z)
        {
            return None;
        }
        let goal = navigation::at(target);
        let offset = [goal.x - from.x, goal.y - from.y, goal.z - from.z];
        *drive = [0.0; 3];
        Some(Step::Search(offset.map(|n| n.clamp(-64, 64) as i8)))
    }

    pub(super) fn begin_writeback(&mut self, tick: u64) {
        self.horse_nodes.clear();
        self.routes.retain(|_, route| tick < route.expires);
        self.detours
            .retain(|_, turn| tick <= turn.next_tick && tick < turn.expires);
    }

    pub(super) fn commit(
        &mut self,
        state: &mut TickState,
        row: &ReadRow,
        pos: [f64; 3],
        step: &Step,
    ) {
        match *step {
            Step::Pursue(axis) => {
                let axis = usize::from(axis);
                if pos[axis] == row.pos[axis]
                    && let Some(turn) = Detour::plan(state, row, pos, axis)
                {
                    self.detours.insert(row.id, turn);
                }
            }
            Step::Detour => {
                if let Some(turn) = self.detours.get_mut(&row.id) {
                    turn.next_tick = state.tick + 1;
                }
            }
            Step::Horse([dx, dz]) => {
                self.horse_nodes.insert(
                    row.id,
                    [
                        floor_i32(row.pos[0]) + i32::from(dx),
                        floor_i32(row.pos[2]) + i32::from(dz),
                    ],
                );
            }
            Step::Search([dx, dy, dz]) => {
                let from = navigation::at(row.pos);
                let goal = BlockPos {
                    x: from.x + i32::from(dx),
                    y: from.y + i32::from(dy),
                    z: from.z + i32::from(dz),
                };
                let route = self.routes.entry(row.id).or_insert_with(|| Route {
                    goal,
                    path: Vec::new(),
                    expires: 0,
                });
                route.goal = goal;
                route.expires = state.tick + 20;
                let mut ctx = navigation::RouteCtx {
                    world: &state.world,
                    registry: &state.registry,
                    dimension: state.dimension,
                    consumer: Consumer::Allocator,
                    budget: &mut state.tick_budget,
                };
                if !ctx.admit()
                    || !navigation::find_path_limited_ctx(
                        &mut ctx,
                        &mut state.route_scratch,
                        pos,
                        goal,
                        row.half_width,
                        row.height,
                        &mut route.path,
                        navigation::Goal::Adjacent,
                        64,
                        16,
                        false,
                        192,
                    )
                {
                    route.path.clear();
                }
            }
            Step::Follow => {
                if let Some(route) = self.routes.get_mut(&row.id)
                    && let Some(&cell) = route.path.last()
                {
                    let next = navigation::centre(cell);
                    // Finish the turn before steering across a narrow bridge.
                    let tolerance = (0.5 - row.half_width).clamp(0.04, 0.2);
                    if (next[0] - pos[0]).abs() <= tolerance
                        && (next[2] - pos[2]).abs() <= tolerance
                    {
                        route.path.pop();
                        route.expires = state.tick + 20;
                    }
                }
            }
        }
    }
}
