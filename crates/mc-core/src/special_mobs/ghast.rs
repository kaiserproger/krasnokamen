//! Java 26.3 Ghast: RandomFloatAroundGoal and GhastMoveControl own MOVE,
//! independently of the player tracked by GhastLookGoal and the shooting goal.
use super::{Attack, EntitySlot, TickState, distance_sq, shooters};
use crate::hostile;
use mc_physics::{Aabb, BlockCollisionBox, EntityBody, TICK_SECONDS, Vec3, mth};
use mc_target_grid::TargetGrid;

static TYPE: std::sync::LazyLock<u32> =
    std::sync::LazyLock::new(|| crate::piglin::type_id_of("minecraft:ghast").expect("ghast type"));

#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub(crate) struct Drive {
    thrust: [f32; 3],
    pub drag: f32,
}

impl Drive {
    pub(crate) fn velocity(self, carried: [f64; 3]) -> [f64; 3] {
        // LivingEntity.aiStep clears sub-threshold components before AI.
        std::array::from_fn(|i| {
            let v = carried[i];
            let prior = if v.abs() < 0.003 / TICK_SECONDS {
                0.0
            } else {
                v
            };
            prior + f64::from(self.thrust[i])
        })
    }
}

#[derive(Debug, Default)]
pub(crate) struct Flight {
    wanted: Option<[f64; 3]>,
    float_duration: u8,
    pub drive: Drive,
}

/// Like companion travel, visit only indexed, admitted bodies. The worker
/// still owns the one swept physics step and ordered movement writeback.
pub(crate) fn prepare(state: &mut TickState, periods: &[u8]) {
    let mut flights = std::mem::take(&mut state.hostile.native.ghast_flights);
    let entities = &state.entities;
    flights.retain(|id, _| entities.slot_of(*id).is_some());
    for slot in entities.mob_slots(*TYPE) {
        let body = entities.body(slot);
        if periods[slot.0 as usize] == 0 || !body.alive || crate::battle::battle_row(body.faction) {
            continue;
        }
        let row = entities.row(slot);
        if row.controls.no_ai || crate::taming::suppress_ai(entities, row) {
            continue;
        }
        let flight = flights.entry(body.id).or_default();
        let at = entities.pos(slot);
        let bounds = Aabb {
            half_width: body.half_width,
            height: body.height,
        };
        flight.drive = Drive {
            thrust: flight.thrust(state, slot, at, bounds),
            drag: drag(state, at, bounds),
        };
    }
    state.hostile.native.ghast_flights = flights;
}

impl Flight {
    fn thrust(
        &mut self,
        state: &TickState,
        slot: EntitySlot,
        at: [f64; 3],
        bounds: Aabb,
    ) -> [f32; 3] {
        let id = state.entities.body(slot).id;
        let mut rng = hostile::rng_for(state, id);
        // Mob.serverAiStep runs the full selector on entry and alternate
        // ticks. WAIT doesn't spend floatDuration before the next MOVE_TO.
        let initial = self.wanted.is_none() && self.float_duration == 0;
        if (initial || (state.world.game_tick() ^ id.0 as u64) & 1 == 0)
            && self
                .wanted
                .is_none_or(|to| !(1.0..=3600.0).contains(&distance_sq(at, to)))
        {
            self.wanted = Some(at.map(|axis| axis + (rng.unit() * 2.0 - 1.0) * 16.0));
        }
        let Some(to) = self.wanted else {
            return [0.0; 3];
        };
        if self.float_duration != 0 {
            self.float_duration -= 1;
            return [0.0; 3];
        }
        // floatDuration-- <= 0, then += nextInt(5) + 2: 2..6 ticks per impulse.
        self.float_duration = 1 + rng.below(5) as u8;
        if !reachable(state, at, to, bounds) {
            self.wanted = None;
            return [0.0; 3];
        }
        // Ghast.createAttributes FLYING_SPEED * 5/3, in Core's blocks/second.
        shooters::velocity(at, to, 0.06 * 5.0 / 3.0 / TICK_SECONDS).map(|v| v as f32)
    }
}

fn drag(state: &TickState, at: [f64; 3], aabb: Aabb) -> f32 {
    let body = EntityBody {
        position: Vec3::new(at[0], at[1], at[2]),
        velocity: Vec3::ZERO,
        aabb,
        on_ground: false,
    };
    let sampler = crate::tick::TickSampler {
        world: &state.world,
        registry: &state.registry,
    };
    if !mc_physics::body_overlaps_fluid(body, &sampler) {
        0.91
    } else if crate::fluids::body_overlaps_water(state, body) {
        0.8
    } else {
        0.5
    }
}

/// Sweep the full body, not a ray from the eyes. Short sections bound the
/// number of cells visited along a diagonal; the exact test uses the whole
/// segment against each shape expanded by the body's extents.
fn reachable(state: &TickState, from: [f64; 3], to: [f64; 3], bounds: Aabb) -> bool {
    let delta = std::array::from_fn(|i| to[i] - from[i]);
    let width = bounds.half_width;
    let height = bounds.height;
    let extra_y = f64::from(state.registry.max_collision_box_y) / 16.0 - 1.0;
    let longest = delta.iter().fold(0.0_f64, |s, d| s.max(d.abs()));
    let steps = mth::ceil_i32(longest / 4.0).max(1);
    let reader = state.world.physics_reader();
    let mut start = from;
    for step in 1..=steps {
        let t = f64::from(step) / f64::from(steps);
        let end: [f64; 3] = std::array::from_fn(|i| from[i] + delta[i] * t);
        let cells = |i: usize, below: f64, above: f64| {
            mth::floor_i32(start[i].min(end[i]) - below)
                ..mth::ceil_i32(start[i].max(end[i]) + above)
        };
        for x in cells(0, width, width) {
            for z in cells(2, width, width) {
                for y in cells(1, extra_y, height) {
                    let shapes = reader
                        .block_at(x, y, z)
                        .and_then(|id| state.registry.collision_boxes.get(id as usize))
                        .map_or(&[BlockCollisionBox::FULL_BLOCK][..], |boxes| &boxes[..]);
                    if !shapes.is_empty() && blocked(from, delta, bounds, [x, y, z], shapes) {
                        return false;
                    }
                }
            }
        }
        start = end;
    }
    true
}

fn blocked(
    from: [f64; 3],
    delta: [f64; 3],
    bounds: Aabb,
    cell: [i32; 3],
    shapes: &[BlockCollisionBox],
) -> bool {
    let [x, y, z] = cell.map(f64::from);
    let w = bounds.half_width;
    // GhastMoveControl skips cells the mob already intersects.
    if x < from[0] + w
        && x + 1.0 > from[0] - w
        && y < from[1] + bounds.height
        && y + 1.0 > from[1]
        && z < from[2] + w
        && z + 1.0 > from[2] - w
    {
        return false;
    }
    // AABB.collidedAlongVector: touching a face is not penetration.
    const EPS: f64 = 1e-7;
    shapes.iter().any(|shape| {
        let [x0, y0, z0, x1, y1, z1] = shape.as_blocks();
        let lo = [
            x + x0 - w + EPS,
            y + y0 - bounds.height + EPS,
            z + z0 - w + EPS,
        ];
        let hi = [x + x1 + w - EPS, y + y1 - EPS, z + z1 + w - EPS];
        crate::projectiles::flight::segment_enters(from, delta, lo, hi).is_some()
    })
}

/// The four-block vertical selector is for acquisition only. A held player
/// still drives yaw under cover, but only a clear shot advances charge.
pub(super) fn aim(
    state: &mut TickState,
    slot: EntitySlot,
    attack: &mut Attack,
    targets: &TargetGrid<'_>,
) -> Option<[f64; 3]> {
    let pos = state.entities.pos(slot);
    let range = f64::from(state.entities.row(slot).sight_range);
    let sees = |id| {
        state.entities.slot_of(id).is_some_and(|other| {
            hostile::sees(&state.world, &state.registry, &state.entities, slot, other)
        })
    };
    let held = attack.target.and_then(|id| {
        let &(_, at) = targets
            .table()
            .iter()
            .find(|(candidate, _)| *candidate == id)?;
        if distance_sq(pos, at) > range * range {
            return None;
        }
        attack.unseen_ticks = if sees(id) { 0 } else { attack.unseen_ticks + 1 };
        (attack.unseen_ticks <= hostile::UNSEEN_MEMORY).then_some(at)
    });
    let target = held.or_else(|| {
        attack.stage = 0;
        attack.target = None;
        attack.unseen_ticks = 0;
        let (index, _) = targets.nearest_within(pos, range, |&(id, at)| {
            (at[1] - pos[1]).abs() <= 4.0 && sees(id)
        })?;
        let (id, at) = targets.table()[index];
        attack.target = Some(id);
        Some(at)
    });
    let direction = if let Some(at) = target {
        if distance_sq(pos, at) >= f64::from(state.entities.row(slot).attack_reach).powi(2) {
            return None;
        }
        [at[0] - pos[0], at[2] - pos[2]]
    } else {
        let [vx, _, vz] = state.entities.vel(slot);
        [vx, vz]
    };
    let yaw = -mth::atan2(direction[0], direction[1]) as f32 * mth::RAD_TO_DEG;
    state.entities.set_rot(slot, yaw, 0.0);
    target.filter(|_| attack.unseen_ticks == 0)
}
