//! Horizontal contact after a terrain step. Living bodies are not floors:
//! gravity, stepping, fall damage and support remain terrain-owned.

use super::{
    Aabb, BlockSampler, EntityBody, MAX_COLLISION_CANDIDATES, Vec3, WorldAabb, clip_y,
    collision_boxes_for_motion, first_sweep_hit, horizontal_slide, overlaps_across,
};
use smallvec::SmallVec;

/// Feed all nearby bodies before resolving: a slide off the first face can
/// meet a second one. No velocity or position is ever added to a neighbour.
#[derive(Default)]
pub struct Contacts {
    boxes: SmallVec<[WorldAabb; 4]>,
    overflow: bool,
}

fn bounds([x, y, z]: [f64; 3], aabb: Aabb) -> WorldAabb {
    WorldAabb::for_body(EntityBody {
        position: Vec3::new(x, y, z),
        velocity: Vec3::ZERO,
        aabb,
        on_ground: false,
    })
}

impl Contacts {
    pub fn add(&mut self, position: [f64; 3], aabb: Aabb) {
        if self.boxes.len() == MAX_COLLISION_CANDIDATES {
            self.overflow = true;
        } else {
            self.boxes.push(bounds(position, aabb));
        }
    }

    /// `to` already passed the terrain solver. Only an actual body hit
    /// changes that answer. Re-sweep the *combined* set on contact: shortening
    /// one axis alone could put the new tangent inside a previously missed wall.
    #[must_use]
    pub fn limit(
        &self,
        sampler: &impl BlockSampler,
        from: [f64; 3],
        to: [f64; 3],
        aabb: Aabb,
        grounded: bool,
    ) -> [f64; 3] {
        let start = [from[0], to[1], from[2]];
        let stop = || {
            if let Some(turn) = sampler.motion_turn() {
                turn.set(start);
            }
            start
        };
        if self.overflow {
            return stop();
        }
        let body = bounds(start, aabb);
        let desired = Vec3::new(to[0] - from[0], 0.0, to[2] - from[2]);
        let mut travel = desired;
        for other in &self.boxes {
            // A spawn, teleport or pose change can start inside another body.
            // Allow egress, not a crossing through its centre. Never eject a
            // stationary body or choose an arbitrary side at coincident centres.
            if overlaps_across(body.min_x, body.max_x, other.min_x, other.max_x)
                && overlaps_across(body.min_z, body.max_z, other.min_z, other.max_z)
                && overlaps_across(body.min_y, body.max_y, other.min_y, other.max_y)
            {
                let dx = (other.min_x - body.min_x) + (other.max_x - body.max_x);
                let dz = (other.min_z - body.min_z) + (other.max_z - body.max_z);
                if dx.abs() >= dz.abs() && dx * travel.x > 0.0 {
                    travel.x = 0.0;
                }
                if dz.abs() >= dx.abs() && dz * travel.z > 0.0 {
                    travel.z = 0.0;
                }
            }
        }
        if travel == desired && first_sweep_hit(body, desired, &self.boxes).is_none() {
            return to;
        }
        // The original terrain solution may have stepped onto a slab beyond
        // the contact. Settle that rise at the new footprint, never onto an
        // entity. Airborne jumps keep their own vertical trajectory.
        let down = if grounded {
            (from[1] - to[1]).min(0.0)
        } else {
            0.0
        };
        let scan = Vec3::new(travel.x, down, travel.z);
        let mut obstacles = SmallVec::new();
        if collision_boxes_for_motion(sampler, body, scan, 0.0, &mut obstacles).is_none() {
            return stop();
        }
        let terrain = obstacles.len();
        obstacles.extend_from_slice(&self.boxes);
        let actual = horizontal_slide(body, travel, &obstacles, |leg| {
            if let Some(turn) = sampler.motion_turn() {
                turn.set([from[0] + leg.x, to[1], from[2] + leg.z]);
            }
        });
        let y = if down < 0.0 {
            to[1] + clip_y(body.moved(actual), down, &obstacles[..terrain])
        } else {
            to[1]
        };
        [from[0] + actual.x, y, from[2] + actual.z]
    }
}
