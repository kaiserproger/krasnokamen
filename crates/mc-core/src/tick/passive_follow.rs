//! Shared food temptation and juvenile following over immutable tick inputs.
//! No retained target or world-wide animal scan: children query the existing
//! chunk membership, players share the entity-phase target grid.
use super::{ReadRow, StepCtx, TickSampler};
use crate::boundary::ChunkPos;
use crate::entities::{EntityKind, EntitySlot};
use crate::player::PlayerState;
use mc_blueprint::{MobBlueprint, MovementClass};
use mc_domain::{ConnectionId, EntityId, Hand};
use mc_physics::{BlockMaterial, BlockSampler, Vec3, mth::floor_i32};
use mc_target_grid::{TargetGrid, distance};
use rustc_hash::FxHashMap;
use std::collections::BTreeSet;

pub(super) struct Context<'a> {
    pub players: &'a TargetGrid<'a>,
    states: &'a FxHashMap<EntityId, PlayerState>,
    locked: Option<&'a BTreeSet<ConnectionId>>,
}

impl<'a> Context<'a> {
    pub(super) fn new(state: &'a super::TickState, players: &'a TargetGrid<'a>) -> Self {
        Self {
            players,
            states: &state.players,
            locked: state
                .require_plugin_login
                .then_some(&*state.locked_sessions),
        }
    }

    pub(super) fn available(&self, id: EntityId) -> Option<&PlayerState> {
        self.states.get(&id).filter(|player| {
            !player.spectator()
                && !self
                    .locked
                    .is_some_and(|locked| locked.contains(&player.connection))
        })
    }
}

/// Navigation uses feet. A separate look controller also needs to know whose
/// eyes to follow, and whether the goal requested a look at all.
pub(super) enum Focus {
    Food(EntityId),
    Mate(EntitySlot),
    Parent,
}

pub(super) fn idle(row: &ReadRow, ctx: &StepCtx, look: &mut Option<(Focus, [f64; 3])>) -> [f64; 3] {
    if let Some(blueprint) = ctx.registry.blueprint(row.type_id)
        && let Some((focus, target, stop)) = target(row, ctx, blueprint)
    {
        let seek_shore = matches!(focus, Focus::Food(_))
            && row.movement == MovementClass::Walker
            && blueprint.capabilities.floats_in_fluid
            && !blueprint.capabilities.taming.equine();
        *look = Some((focus, target));
        if distance(row.pos, target) <= stop {
            return [0.0; 3];
        }
        let waypoint = if seek_shore {
            shore_waypoint(row, ctx, target, stop).unwrap_or(target)
        } else {
            target
        };
        return mc_entity_motion::steer(row.movement, row.pos, waypoint, f64::from(row.speed));
    }
    // A forager already gets a swept step in bees::run. Do not add an
    // unrelated wander step before it, even during the hover at the flower.
    if row.movement == mc_blueprint::MovementClass::Flyer
        && let Some(bee) = ctx.entities.row(row.slot).bee.as_deref()
        && !bee.stung
        && (if bee.anger_end > ctx.tick as i64 {
            bee.angry_at.is_some()
        } else if bee.nectar {
            bee.hive.is_some()
        } else {
            bee.flower.is_some()
        })
    {
        return [0.0; 3];
    }
    if row.hops {
        // `SlimeMoveControl` has no traction between hops, so a hop is a
        // hopper's only translation: the walker dwell phase must not silence
        // the direction it carries.
        return mc_entity_motion::wander_heading(row.movement, row.id.0, ctx.tick, row.speed);
    }
    if row.relative_walk {
        // Creeper.registerGoals (26.1.2/26.2): WaterAvoidingRandomStrollGoal(0.8).
        return mc_entity_motion::wander_at_speed(
            row.movement,
            row.id.0,
            ctx.tick,
            f64::from(row.speed) * 0.8,
        );
    }
    mc_entity_motion::wander(row.movement, row.id.0, ctx.tick, row.speed)
}

/// A stroll or TemptGoal requests navigation, not a permanent drive into
/// the target. Ramming a wall would both turn the body and keep triggering
/// jumpOutOfFluid. Probe the next cell, allowing a walkable step or bank;
/// the real jump and collision are still decided by the motion kernel.
pub(super) fn navigate_horse(
    row: &ReadRow,
    sampler: &super::WorkerSampler<'_, '_>,
    drive: [f64; 3],
    focus: Option<&(Focus, [f64; 3])>,
    previous: Option<&FxHashMap<EntityId, [i32; 2]>>,
    selected: &mut Option<[i8; 2]>,
) -> [f64; 3] {
    if drive[0] == 0.0 && drive[2] == 0.0 {
        return drive;
    }
    let [x, y, z] = row.pos;
    let (dx, dz, end) = match focus {
        None => (drive[0], drive[2], f64::INFINITY),
        Some((Focus::Food(_), at)) => (at[0] - x, at[2] - z, 1.0),
        _ => return drive,
    };
    let aabb = row.aabb();
    let reachable = |delta: Vec3| {
        mc_physics::resolve_collision_displacement(
            sampler,
            Vec3::new(x, y, z),
            aabb,
            delta,
            true,
            1.0,
        )
        .is_some_and(|step| step.delta.x == delta.x && step.delta.z == delta.z)
    };
    // Follow the direct course up to the first adjacent cell centerline.
    // Looking a fixed distance ahead could reject a clear node because of
    // a wall beyond it, or miss the wall when starting partway into a cell.
    let next = |p: f64, d: f64| {
        if d == 0.0 {
            f64::INFINITY
        } else {
            (p.floor() + 0.5 + d.signum() - p) / d
        }
    };
    let scale = end.min(next(x, dx)).min(next(z, dz));
    if reachable(Vec3::new(dx * scale, 0.0, dz * scale)) {
        return drive;
    }
    let Some((_, target)) = focus else {
        return [0.0; 3];
    };

    // A blocked approach can still reach the adjacent node toward the lure.
    // PathNavigation tests arrival against the block center, but Path's
    // movement point is centered on the whole node footprint (26.3).
    let node = |p: f64, goal: f64| p.floor() + (goal.floor() - p.floor()).clamp(-1.0, 1.0);
    let nx = node(x, target[0]);
    let nz = node(z, target[2]);
    let reach = aabb.half_width.max(0.75 - aabb.half_width);
    let reached = (nx + 0.5 - x).abs() < reach && (nz + 0.5 - z).abs() < reach;
    // A fresh path advances past its start first, not both nodes at
    // once. PathNavigation.moveTo retains a finished identical path.
    if let Some(previous) = previous {
        *selected = Some([(nx - x.floor()) as i8, (nz - z.floor()) as i8]);
        if reached && previous.get(&row.id) == Some(&[nx as i32, nz as i32]) {
            return [0.0; 3];
        }
    } else if reached {
        return [0.0; 3];
    }
    let offset = (aabb.half_width * 2.0 + 1.0).floor() * 0.5;
    let point = [nx + offset, y, nz + offset];
    if !reachable(Vec3::new(point[0] - x, 0.0, point[2] - z)) {
        *selected = None;
        return [0.0; 3];
    }
    mc_entity_motion::steer(row.movement, row.pos, point, f64::from(row.speed))
}

/// Recover a blocked surface approach with a short shape-checked sidestep.
fn shore_waypoint(row: &ReadRow, ctx: &StepCtx, target: [f64; 3], stop: f64) -> Option<[f64; 3]> {
    let [x, y, z] = row.pos;
    let [dx, dz] = [target[0] - x, target[2] - z];
    let [vx, _, vz] = ctx.entities.vel(row.slot);
    let forward = dx * vx + dz * vz;
    if forward > 0.0 && (dx * vz - dz * vx).abs() <= 0.01 * forward {
        return None; // The previous step is already making progress toward the lure.
    }
    let length = mc_physics::mth::length2(dx, dz);
    if length <= stop {
        return None;
    }

    let sampler = TickSampler {
        world: ctx.world,
        registry: ctx.registry,
    };
    let [bx, by, bz] = row.pos.map(floor_i32);
    let water = |y| sampler.material_at(bx, y, bz) == BlockMaterial::Water;
    let surface = if water(by) {
        // GroundPathNavigation.getSurfaceY (Java 26.3) looks above the
        // FloatGoal's water column. A flush bank must not look like a wall
        // just because the feet bob below the top edge.
        (by + 1..=by + 16).find(|&y| !water(y))?
    } else if water(by - 1) {
        by // The animal can bob above water for a tick without reaching land.
    } else {
        return None;
    };

    let aabb = row.aabb();
    let clear = |from: [f64; 2], delta: [f64; 2]| {
        mc_physics::resolve_collision_displacement(
            &sampler,
            Vec3::new(from[0], f64::from(surface), from[1]),
            aabb,
            Vec3::new(delta[0], 0.0, delta[1]),
            false,
            0.0,
        )
        .is_some_and(|move_| !move_.collided)
    };
    let scale = 1.0 - stop / length;
    let direct = [dx * scale, dz * scale];
    let from = [x, z];
    if clear(from, direct) {
        return None;
    }

    let axis = usize::from(dx.abs() < dz.abs());
    let side = 1 - axis;
    let mut advance = direct;
    advance[side] = 0.0;
    // Check both the bypass and the return toward the lure before taking
    // a sidestep. An open forward leg will use the direct drive next tick.
    for offset in [-1.0, 1.0, -2.0, 2.0] {
        let mut sideways = [0.0; 2];
        sideways[side] = offset;
        let mut corner = from;
        corner[side] += offset;
        let mut end = corner;
        end[axis] += advance[axis];
        let mut back = [0.0; 2];
        back[side] = direct[side] - offset;
        if clear(from, sideways) && clear(corner, advance) && clear(end, back) {
            return Some([corner[0], y, corner[1]]);
        }
    }
    None
}

fn target(
    row: &ReadRow,
    ctx: &StepCtx,
    blueprint: &MobBlueprint,
) -> Option<(Focus, [f64; 3], f64)> {
    if blueprint.capabilities.temptable
        && !blueprint.breed_food.is_empty()
        && let Some((index, _)) = ctx
            .passive
            .players
            .nearest_within(row.pos, 10.0, |(id, _)| {
                let Some(player) = ctx.passive.available(*id) else {
                    return false;
                };
                [Hand::Main, Hand::Off].into_iter().any(|hand| {
                    let held = &player.inventory.slots[super::held_slot_index(player, hand)];
                    !held.is_empty() && blueprint.breed_food.contains(&held.item_id)
                })
            })
    {
        let (player, pos) = ctx.passive.players.table()[index];
        return Some((Focus::Food(player), pos, 2.5));
    }
    if !blueprint.capabilities.follows_adults
        || crate::entity_life::adult(ctx.entities.row(row.slot))
    {
        return None;
    }
    let chunk = |v: f64| mc_physics::mth::floor_i32(v).div_euclid(16);
    let mut nearest: Option<(EntityId, [f64; 3], f64)> = None;
    for z in chunk(row.pos[2] - 8.0)..=chunk(row.pos[2] + 8.0) {
        for x in chunk(row.pos[0] - 8.0)..=chunk(row.pos[0] + 8.0) {
            ctx.entities
                .for_each_slot_in_chunk(ChunkPos { x, z }, |slot| {
                    let body = ctx.entities.body(slot);
                    if !body.alive
                        || body.id == row.id
                        || body.kind
                            != (EntityKind::Mob {
                                type_id: row.type_id,
                            })
                        || !crate::entity_life::adult(ctx.entities.row(slot))
                    {
                        return;
                    }
                    let pos = ctx.entities.pos(slot);
                    let dist = distance(row.pos, pos);
                    if dist <= 8.0
                        && nearest.is_none_or(|(id, _, best)| {
                            dist < best || (dist == best && body.id < id)
                        })
                    {
                        nearest = Some((body.id, pos, dist));
                    }
                });
        }
    }
    nearest.map(|(_, pos, _)| (Focus::Parent, pos, 3.0))
}
