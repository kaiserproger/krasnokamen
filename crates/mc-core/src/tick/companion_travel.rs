//! Follow-owner MOVE goal for wolves and cats (Java 26.3).
use super::{BlockPos, ChunkPos, EntityId, EntityKind, EntitySlot, HashMap, TickState};
use crate::hostile::wolves::TYPE as WOLF_TYPE;
use crate::tick::navigation::{self, Goal, RouteCtx, distance as squared_distance};
use crate::tick_budget::Consumer;
use mc_physics::mth::floor_i32;

const START_SQUARED: f64 = 100.0;
const CATCH_UP_SQUARED: f64 = 144.0;
const RECALCULATE_TICKS: u64 = 10;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Drive {
    Walk([f64; 3]),
    Jump([f64; 3]),
    Snap([f64; 3]),
    Hold,
    Sit,
}

struct Follow {
    owner: Option<uuid::Uuid>,
    tick: u64,
    next_search: u64,
    catching_up: bool,
    path: Vec<BlockPos>,
    drive: Drive,
}

impl Follow {
    fn new(owner: Option<uuid::Uuid>, tick: u64, drive: Drive) -> Self {
        Self {
            owner,
            tick,
            next_search: tick,
            catching_up: false,
            path: Vec::new(),
            drive,
        }
    }
}

/// Path and goal state are derived, not part of the retained tame image.
#[derive(Default)]
pub(crate) struct Travel {
    goals: HashMap<EntityId, Follow>,
    pub(crate) snapped: Vec<EntityId>,
}

impl Travel {
    pub(super) fn drive(&self, id: EntityId) -> Option<Drive> {
        self.goals.get(&id).map(|goal| goal.drive)
    }

    pub(super) fn is_empty(&self) -> bool {
        self.goals.is_empty()
    }
}

pub(super) fn is_companion(type_id: u32) -> bool {
    type_id == *WOLF_TYPE || crate::cat::is_cat(type_id)
}

/// A local owner may be present but ineligible for FollowOwnerGoal.
fn owner_position(state: &TickState, slot: EntitySlot) -> Option<[f64; 3]> {
    let body = state.entities.body(slot);
    match body.kind {
        EntityKind::Player { .. } => state.players.get(&body.id).is_some_and(|player| {
            !player.spectator()
                && !player.vitals.is_dead()
                && !state.session_locked(player.connection)
        }),
        EntityKind::Mob { type_id } => {
            use mc_data::entity_types::{
                EntityArchetype, entity_type_contract_26_1_2_by_protocol_id,
            };
            entity_type_contract_26_1_2_by_protocol_id(mc_blueprint::wire_type_id(type_id))
                .is_some_and(|ty| ty.behavior.archetype == EntityArchetype::Living)
        }
        _ => false,
    }
    .then(|| state.entities.pos(slot))
}

/// Plan only for the two indexed species and only on admitted simulation ticks.
/// The worker owns motion/facing and the regular ordered store write commits it.
pub(super) fn prepare(state: &mut TickState, periods: &[u8]) {
    let mut travel = std::mem::take(&mut state.companion_travel);
    // Non-journaling tick consumers do not drain the previous frame.
    travel.snapped.clear();
    let entities = &state.entities;
    let candidates = [(*WOLF_TYPE, 4.0), (*crate::cat::TYPE, 25.0)]
        .into_iter()
        .flat_map(|(ty, stop)| entities.mob_slots(ty).map(move |slot| (slot, stop)));
    let tick = state.world.game_tick();
    for (slot, stop) in candidates {
        let body = state.entities.body(slot);
        let id = body.id;
        if periods[slot.0 as usize] == 0 || !body.alive || crate::battle::battle_row(body.faction) {
            continue;
        }
        let row = state.entities.row(slot);
        let life = &row.entity_life;
        if !life.tamed || life.sitting {
            continue;
        }
        let owner = life.taming.owner;
        let Some(local) = owner.and_then(|uuid| entities.slot_of_uuid(uuid)) else {
            // An absent or cross-level owner supplies no walk or teleport
            // target. Discard the old path, including its search cooldown.
            if crate::taming::can_wait_for_owner(state, slot) {
                travel
                    .goals
                    .insert(id, Follow::new(owner, tick, Drive::Sit));
            }
            continue;
        };
        if row.controls.no_ai
            || crate::taming::suppress_ai(&state.entities, row)
            || crate::mounts::vehicle(state, id).is_some()
            || life.cat_relax.is_some()
            || state.hostile.targets.contains_key(&id)
        {
            continue;
        }
        let at = state.entities.pos(slot);
        let goal = owner_position(state, local).and_then(|target| {
            let distance = squared_distance(at, target);
            let continuing = travel.goals.get(&id).is_some_and(|goal| {
                goal.owner == owner
                    && goal.tick + 1 == tick
                    && matches!(goal.drive, Drive::Walk(_) | Drive::Jump(_))
            });
            (distance >= START_SQUARED || (continuing && distance > stop))
                .then_some((target, distance))
        });
        let Some((target, distance)) = goal else {
            if let Some(goal) = travel.goals.get_mut(&id)
                && matches!(goal.drive, Drive::Walk(_) | Drive::Jump(_))
            {
                // Clear MOVE even off-ring. A new start on the next tick
                // must plan toward the new position, not the stopped path.
                goal.drive = Drive::Hold;
                goal.tick = tick;
                goal.next_search = tick;
                goal.path.clear();
            }
            continue;
        };
        let goal = travel
            .goals
            .entry(id)
            .or_insert_with(|| Follow::new(owner, tick, Drive::Hold));
        if goal.owner != owner || goal.tick + 1 < tick {
            goal.owner = owner;
            goal.next_search = tick;
            goal.path.clear();
        }
        goal.tick = tick;
        let catching_up = distance >= CATCH_UP_SQUARED;
        if goal.catching_up != catching_up {
            goal.catching_up = catching_up;
            goal.next_search = tick;
            goal.path.clear();
        }
        let (width, height) = (body.half_width, body.height);
        goal.drive = if catching_up {
            if tick >= goal.next_search {
                goal.next_search = tick + RECALCULATE_TICKS;
                catch_up(state, id, target, width, height).map_or(Drive::Hold, Drive::Snap)
            } else {
                Drive::Hold
            }
        } else {
            if tick >= goal.next_search {
                goal.next_search = tick + RECALCULATE_TICKS;
                let mut ctx = RouteCtx {
                    world: &state.world,
                    registry: &state.registry,
                    dimension: state.dimension,
                    consumer: Consumer::Allocator,
                    budget: &mut state.tick_budget,
                };
                if ctx.admit() {
                    navigation::find_path_limited_ctx(
                        &mut ctx,
                        &mut state.route_scratch,
                        at,
                        navigation::at(target),
                        width,
                        height,
                        &mut goal.path,
                        Goal::Adjacent,
                        20,
                        16,
                        false,
                        192,
                    );
                }
            }
            waypoint(state, slot, at, width, height, &mut goal.path).unwrap_or(Drive::Hold)
        };
    }
    travel.goals.retain(|_, goal| goal.tick == tick);
    state.companion_travel = travel;
}

fn waypoint(
    state: &TickState,
    slot: EntitySlot,
    at: [f64; 3],
    width: f64,
    height: f64,
    path: &mut Vec<BlockPos>,
) -> Option<Drive> {
    while let Some(&cell) = path.last() {
        let Some(next) = navigation::standing(&state.world, &state.registry, cell, width, height)
        else {
            path.clear();
            return None;
        };
        if squared_distance(at, next) < 0.04 {
            path.pop();
            continue;
        }
        let horizontal = mc_physics::mth::length2(next[0] - at[0], next[2] - at[2]);
        let jump = next[1] - at[1] > mc_physics::STEP_HEIGHT
            && horizontal <= 0.5 + width + 0.2
            && state.entities.ground(slot);
        return Some(if jump {
            Drive::Jump(next)
        } else {
            Drive::Walk(next)
        });
    }
    None
}

fn catch_up(
    state: &TickState,
    id: EntityId,
    target: [f64; 3],
    width: f64,
    height: f64,
) -> Option<[f64; 3]> {
    let center = target.map(floor_i32);
    let mut rng = crate::natural_spawn::Rng(
        state.world.seed() as u64 ^ state.world.game_tick().wrapping_mul(0x9E37_79B9) ^ id.0 as u64,
    );
    for _ in 0..10 {
        let dx = rng.below(7) as i32 - 3;
        let dz = rng.below(7) as i32 - 3;
        if dx.abs() < 2 && dz.abs() < 2 {
            continue;
        }
        let [x, y, z] = [
            center[0] + dx,
            center[1] + rng.below(3) as i32 - 1,
            center[2] + dz,
        ];
        if let Some(pos) = landing(state, BlockPos { x, y, z }, width, height) {
            return Some(pos);
        }
    }
    None
}

fn landing(state: &TickState, feet: BlockPos, width: f64, height: f64) -> Option<[f64; 3]> {
    let BlockPos { x, y, z } = feet;
    let geometry = state.world.geometry();
    if y <= geometry.min_y() || f64::from(y) + height > f64::from(geometry.max_y()) {
        return None;
    }
    let support = state.world.block_at(x, y - 1, z)?;
    let block_name = |id| {
        state
            .registry
            .blocks
            .by_id(mc_world::BlockStateId(id))
            .map(|block| block.block.id.path())
    };
    let floor = block_name(support)?;
    if floor.ends_with("_leaves") || floor.ends_with("_trapdoor") {
        return None;
    }
    let pos = navigation::standing(&state.world, &state.registry, feet, width, height)?;
    // Integer-y snap needs exact support, not the route helper's step onto a
    // lower slab; require dry, non-hazardous clearance at the actual centre.
    if pos[1] != f64::from(y)
        || !state
            .border
            .is_within_bounds(pos[0] - width, pos[2] - width)
        || !state
            .border
            .is_within_bounds(pos[0] + width, pos[2] + width)
        || !navigation::clear_body(&state.world, &state.registry, pos, width, height)
    {
        return None;
    }
    let feet_name = block_name(state.world.block_at(x, y, z)?)?;
    if feet_name.ends_with("_door")
        || feet_name.ends_with("_trapdoor")
        || feet_name.ends_with("_rail")
        || matches!(feet_name, "rail" | "cocoa")
    {
        return None;
    }
    // WalkNodeEvaluator's WALKABLE rejects adjacent dangerous path types as
    // well as hazardous feet or support. Unknown cells are not safe landings.
    for dx in -1..=1 {
        for dz in -1..=1 {
            for dy in -1..=1 {
                let id = state.world.block_at(x + dx, y + dy, z + dz)?;
                let name = block_name(id)?;
                if state.registry.hazard_flags[id as usize] != 0
                    || crate::fluids::fluid_at(&state.registry.states, id).is_some()
                    || matches!(
                        name,
                        "powder_snow"
                            | "wither_rose"
                            | "pointed_dripstone"
                            | "sweet_berry_bush"
                            | "lava_cauldron"
                    )
                    || (dx == 0
                        && dz == 0
                        && matches!(name, "honey_block" | "lily_pad" | "big_dripleaf"))
                {
                    return None;
                }
            }
        }
    }
    let aabb = body_box(pos, width, height);
    let mut clear = true;
    // Boats, carts, shulkers and adult happy ghasts are hard entity collisions;
    // ordinary mobs and players don't prevent Vanilla noCollision.
    for cx in (x - 3).div_euclid(16)..=(x + 3).div_euclid(16) {
        for cz in (z - 3).div_euclid(16)..=(z + 3).div_euclid(16) {
            state
                .entities
                .for_each_slot_in_chunk(ChunkPos { x: cx, z: cz }, |slot| {
                    let other = state.entities.body(slot);
                    if clear && other.alive && matches!(other.kind, EntityKind::Mob { .. }) {
                        let obstacle =
                            body_box(state.entities.pos(slot), other.half_width, other.height);
                        if mc_physics::aabb_intersects_deflated_obstacle(aabb, obstacle, 0.0) {
                            let life = &state.entities.row(slot).entity_life;
                            clear = life.vehicle.is_none()
                                && match crate::mounts::name(state, slot) {
                                    "minecraft:shulker" => false,
                                    "minecraft:happy_ghast" => life.child_ticks != 0,
                                    _ => true,
                                };
                        }
                    }
                });
        }
    }
    clear.then_some(pos)
}

fn body_box([x, y, z]: [f64; 3], width: f64, height: f64) -> [f64; 6] {
    [x - width, y, z - width, x + width, y + height, z + width]
}

#[cfg(test)]
#[path = "companion_travel_tests.rs"]
mod tests;
