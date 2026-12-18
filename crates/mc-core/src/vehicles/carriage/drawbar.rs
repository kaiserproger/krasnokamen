//! The wagon is not steered by MoveVehicle. Validate the draft animal's
//! constrained endpoint, then resolve the swept loaded body on the tick owner.
use super::{FLOOR, draft, wagon_for};
use crate::boundary::{BlockPos, ChunkPos};
use crate::entities::{EntityKind, EntitySlot};
use crate::tick::{TickSampler, TickState};
use crate::vehicles::motion::clear;
use mc_domain::EntityId;
use mc_physics::{Aabb, Vec3, mth};

pub(super) const HALF_WIDTH: f64 = 1.0;
pub(super) const HEIGHT: f64 = 1.4;
const TRACK: f64 = 1.6;
const DRAWBAR: f64 = 2.35;
const TRAVEL: f64 = 0.8;
const MAX_REACH: f64 = DRAWBAR + TRAVEL + 0.2;
const TURN_PER_TICK: f32 = 15.0;

fn axes(yaw: f32) -> (f64, f64) {
    let angle = f64::from(yaw).to_radians();
    (f64::from(mth::sin(angle)), f64::from(mth::cos(angle)))
}

fn envelope(yaw: f32) -> f64 {
    let (sin, cos) = axes(yaw);
    HALF_WIDTH * (sin.abs() + cos.abs())
}

fn swept_width(yaw: f32, turn: f32) -> f64 {
    let end = yaw + turn;
    // An interior diagonal can be wider than either endpoint.
    if ((yaw + 45.0) / 90.0).floor() != ((end + 45.0) / 90.0).floor() {
        HALF_WIDTH * std::f64::consts::SQRT_2
    } else {
        envelope(yaw).max(envelope(end))
    }
}

fn bounds(state: &TickState, rider: Option<EntitySlot>, half_width: f64) -> Aabb {
    Aabb {
        half_width,
        height: rider.map_or(HEIGHT, |slot| {
            HEIGHT.max(FLOOR + state.entities.body(slot).height)
        }),
    }
}

fn sampler(state: &TickState) -> TickSampler<'_> {
    TickSampler {
        world: &state.world,
        registry: &state.registry,
    }
}

fn supported(state: &TickState, [x, y, z]: [f64; 3]) -> bool {
    mc_physics::resolve_collision_displacement(
        &sampler(state),
        Vec3::new(x, y, z),
        Aabb {
            half_width: 0.05,
            height: 0.1,
        },
        Vec3::new(0.0, -0.001, 0.0),
        false,
        0.0,
    )
    .is_some_and(|floor| floor.grounded && floor.delta.y.abs() < 1e-6)
}

/// Placement and unloading require a dry, harmless, permitted volume, not
/// merely air at the center. Include the actual foot support in the checks.
fn safe(state: &TickState, actor: EntityId, [x, y, z]: [f64; 3], shape: Aabb) -> bool {
    let w = shape.half_width - 1e-7;
    for x in mth::floor_i32(x - w)..=mth::floor_i32(x + w) {
        for z in mth::floor_i32(z - w)..=mth::floor_i32(z + w) {
            for y in mth::floor_i32(y - 1e-6)..=mth::floor_i32(y + shape.height - 1e-7) {
                let Some(block) = state.world.block_at(x, y, z) else {
                    return false;
                };
                let at = BlockPos { x, y, z };
                if state.registry.hazard_flags[block as usize] != 0
                    || state
                        .registry
                        .blocks
                        .by_id(mc_world::BlockStateId(block))
                        .is_none_or(|b| {
                            matches!(
                                b.block.id.path(),
                                "powder_snow"
                                    | "wither_rose"
                                    | "lava_cauldron"
                                    | "nether_portal"
                                    | "end_portal"
                                    | "end_gateway"
                            )
                        })
                    || !crate::plugin_player::allows_block(state, actor, at)
                    || crate::spawn_protection::protected(state, actor, at)
                {
                    return false;
                }
            }
        }
    }
    true
}

/// Query the same spatial membership as vehicle contacts without allocating
/// candidates; the order of this boolean reduction does not affect admission.
fn vacant(
    state: &TickState,
    [x, y, z]: [f64; 3],
    shape: Aabb,
    wagon: Option<EntitySlot>,
    passenger: Option<EntitySlot>,
) -> bool {
    // The animal pulling this wagon is connected at the drawbar, not an
    // obstacle to the conservative square swept out by a turn. It still
    // blocks unloading, for which the rider-sized box has no vehicle.
    let towing = wagon.and_then(|slot| draft(state, slot));
    let driver = towing.and_then(|animal| crate::mounts::rider(state, animal));
    let reach = shape.half_width + state.entities.max_half_width();
    let chunk = |v| mth::floor_i32(v).div_euclid(16);
    for cz in chunk(z - reach)..=chunk(z + reach) {
        for cx in chunk(x - reach)..=chunk(x + reach) {
            let mut occupied = false;
            state
                .entities
                .for_each_slot_in_chunk(ChunkPos { x: cx, z: cz }, |other| {
                    if occupied
                        || Some(other) == wagon
                        || Some(other) == passenger
                        || Some(other) == towing
                        || Some(other) == driver
                    {
                        return;
                    }
                    let body = state.entities.body(other);
                    if !body.alive
                        || matches!(
                            body.kind,
                            EntityKind::Item { .. } | EntityKind::ExperienceOrb { .. }
                        )
                    {
                        return;
                    }
                    let [ox, oy, oz] = state.entities.pos(other);
                    let width = shape.half_width + body.half_width;
                    occupied = (x - ox).abs() < width
                        && (z - oz).abs() < width
                        && y < oy + body.height
                        && oy < y + shape.height;
                });
            if occupied {
                return false;
            }
        }
    }
    true
}

pub(in crate::vehicles) fn can_place(
    state: &TickState,
    actor: EntityId,
    at: [f64; 3],
    yaw: f32,
) -> bool {
    let shape = bounds(state, None, envelope(yaw));
    let [x, y, z] = at;
    let (sin, cos) = axes(yaw);
    clear(state, at, shape.half_width, shape.height)
        && safe(state, actor, at, shape)
        && vacant(state, at, shape, None, None)
        && [-TRACK / 2.0, 0.0, TRACK / 2.0]
            .into_iter()
            .all(|offset| supported(state, [x + offset * cos, y, z + offset * sin]))
}

pub(super) fn can_board(state: &TickState, wagon: EntitySlot, animal: EntitySlot) -> bool {
    let at = state.entities.pos(wagon);
    let shape = bounds(state, Some(animal), envelope(state.entities.rot(wagon)[0]));
    let mut from = state.entities.pos(animal);
    from[1] += state.entities.body(animal).height * 0.5;
    let to = [at[0], at[1] + FLOOR, at[2]];
    state.entities.body(animal).half_width <= HALF_WIDTH
        && clear(state, at, shape.half_width, shape.height)
        && crate::hostile::sight_clear(state, from, to)
        && vacant(state, at, shape, Some(wagon), Some(animal))
}

pub(super) fn landing(
    state: &TickState,
    actor: EntityId,
    wagon: EntitySlot,
    rider: EntitySlot,
) -> Option<[f64; 3]> {
    let body = state.entities.body(rider);
    let width = body.half_width + envelope(state.entities.rot(wagon)[0]) + 0.2;
    let shape = Aabb {
        half_width: body.half_width,
        height: body.height,
    };
    let [x, floor, z] = state.entities.pos(wagon);
    let y = floor + FLOOR;
    let sampler = sampler(state);
    for (dx, dz) in [(width, 0.0), (-width, 0.0), (0.0, width), (0.0, -width)] {
        let Some(path) = mc_physics::resolve_collision_displacement(
            &sampler,
            Vec3::new(x, y, z),
            shape,
            Vec3::new(dx, 0.0, dz),
            false,
            0.0,
        ) else {
            continue;
        };
        if path.collided {
            continue;
        }
        let Some(step) = mc_physics::resolve_collision_displacement(
            &sampler,
            Vec3::new(x + dx, y, z + dz),
            shape,
            Vec3::new(0.0, -1.5, 0.0),
            false,
            0.0,
        ) else {
            continue;
        };
        let exit = [x + dx, y + step.delta.y, z + dz];
        if step.grounded
            && supported(state, exit)
            && clear(state, exit, shape.half_width, shape.height)
            && safe(state, actor, exit, shape)
            && vacant(state, exit, shape, None, Some(rider))
        {
            return Some(exit);
        }
    }
    None
}

fn bearing(dx: f64, dz: f64, yaw: f32) -> f32 {
    let target = mth::atan2(-dx, dz) as f32 * mth::RAD_TO_DEG;
    (target - yaw + 180.0).rem_euclid(360.0) - 180.0
}

pub(super) fn within_hitch(
    state: &TickState,
    wagon: EntitySlot,
    animal: EntitySlot,
    to: [f64; 3],
) -> bool {
    let [x, y, z] = state.entities.pos(wagon);
    let dx = to[0] - x;
    let dz = to[2] - z;
    let yaw = state.entities.rot(wagon)[0];
    let radius = HALF_WIDTH + state.entities.body(animal).half_width;
    dx * dx + dz * dz >= radius * radius
        && dx * dx + dz * dz <= MAX_REACH * MAX_REACH
        && (to[1] - y).abs() <= 1.5
        && bearing(dx, dz, yaw).abs() <= 70.0
        && crate::hostile::sight_clear(state, [x, y + 1.1, z], [to[0], to[1] + 1.1, to[2]])
}

/// Check the collision-resolved endpoint, not the client's reported position.
/// A blocked trailer constrains subsequent steps instead of stretching a lead
/// indefinitely or teleporting the trailer to catch up.
pub(crate) fn permits_move(
    state: &TickState,
    animal: EntitySlot,
    actor: EntityId,
    to: [f64; 3],
) -> bool {
    let Some(wagon) = wagon_for(state, animal) else {
        return true;
    };
    let old = state.entities.pos(animal);
    super::owned(state, actor, wagon)
        && mth::length2(to[0] - old[0], to[2] - old[2]) <= TRAVEL + 1e-6
        && within_hitch(state, wagon, animal, to)
}

fn pull(
    state: &TickState,
    wagon: EntitySlot,
    animal: EntitySlot,
    rider: Option<EntitySlot>,
) -> (f64, f64, f32) {
    let [x, _, z] = state.entities.pos(wagon);
    let [tx, _, tz] = state.entities.pos(animal);
    let (dx, dz) = (tx - x, tz - z);
    let yaw = state.entities.rot(wagon)[0];
    let turn = bearing(dx, dz, yaw).clamp(-TURN_PER_TICK, TURN_PER_TICK);
    let shape = bounds(state, rider, swept_width(yaw, turn));
    if turn != 0.0
        && (!clear(
            state,
            state.entities.pos(wagon),
            shape.half_width,
            shape.height,
        ) || !vacant(state, state.entities.pos(wagon), shape, Some(wagon), rider))
    {
        return (0.0, 0.0, 0.0);
    }
    let distance = mth::length2(dx, dz);
    let travel = (distance - DRAWBAR).clamp(0.0, TRAVEL);
    let (sin, cos) = axes(yaw + turn);
    (-sin * travel, cos * travel, turn)
}

pub(crate) fn step(state: &mut TickState, wagon: EntitySlot) {
    let rider = crate::mounts::rider(state, wagon);
    if let Some(slot) = rider {
        state
            .journal_scan
            .track_carriage_animal(state.entities.body(slot).id);
    }
    let mut move_by = (0.0, 0.0, 0.0);
    if let Some(animal) = draft(state, wagon) {
        let id = state.entities.body(animal).id;
        if within_hitch(state, wagon, animal, state.entities.pos(animal)) {
            state.journal_scan.track_carriage_animal(id);
            move_by = pull(state, wagon, animal, rider);
        } else {
            // AI or an external displacement broke the rigid coupling. Manual
            // drive inputs are fenced before mutation; detach drops one lead.
            state.journal_scan.release_carriage_animal(id);
            crate::leash::detach(state, wagon);
        }
    }
    let (dx, dz, turn) = move_by;
    let sim = state.tick_control.runs_normally();
    if !sim && dx == 0.0 && dz == 0.0 && turn == 0.0 {
        return;
    }
    let [x, y, z] = state.entities.pos(wagon);
    let yaw = state.entities.rot(wagon)[0];
    let shape = bounds(state, rider, swept_width(yaw, turn));
    let dy = if !sim || state.entities.row(wagon).controls.no_gravity {
        0.0
    } else {
        state.entities.vel(wagon)[1] * mc_physics::TICK_SECONDS - 0.04
    };
    let resolve = |dx, dz| {
        mc_physics::resolve_collision_displacement(
            &sampler(state),
            Vec3::new(x, y, z),
            shape,
            Vec3::new(dx, dy, dz),
            state.entities.ground(wagon),
            1.0,
        )
    };
    let Some(mut step) = resolve(dx, dz) else {
        return;
    };
    if (step.delta.x != 0.0 || step.delta.z != 0.0)
        && !vacant(
            state,
            [x + step.delta.x, y + step.delta.y, z + step.delta.z],
            shape,
            Some(wagon),
            rider,
        )
    {
        let Some(vertical) = resolve(0.0, 0.0) else {
            return;
        };
        step = vertical;
    }
    let delta = step.delta;
    state
        .entities
        .set_pos(wagon, [x + delta.x, y + delta.y, z + delta.z]);
    if sim {
        state
            .entities
            .set_ground(wagon, step.grounded || step.stepped);
        let vy = if step.grounded || step.stepped {
            0.0
        } else {
            dy * 0.95
        };
        state
            .entities
            .set_vel(wagon, [0.0, vy / mc_physics::TICK_SECONDS, 0.0]);
    }
    if turn != 0.0 {
        state.entities.set_rot(wagon, yaw + turn, 0.0);
    }
    if rider.is_some() && (delta.x != 0.0 || delta.y != 0.0 || delta.z != 0.0) {
        // Vehicle motion runs even while the later animal simulation is paused.
        super::sync_seat(state, wagon);
    }
}
