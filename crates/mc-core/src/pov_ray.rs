//! Shared voxel traversal: item POV clips outlines, mob sight clips collision shapes.

use mc_data::collision_shapes::CollisionShape;
use mc_physics::mth;

use crate::boundary::BlockPos;
use crate::tick::TickState;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum FluidClip {
    None,
    Pickup,
    Any,
}

#[derive(Clone, Copy, Default)]
pub(crate) struct OutlineState {
    pub shape: Option<CollisionShape<'static>>,
    pub horizontal: f64,
}

impl OutlineState {
    fn offset(self, pos: BlockPos) -> [f64; 3] {
        if self.horizontal == 0.0 {
            return [0.0; 3];
        }
        // BlockBehaviour.Properties.offsetType / Mth.getSeed, javap 26.1.2.
        // X multiplies as an int before widening; all subsequent arithmetic wraps long.
        let seed =
            i64::from(pos.x.wrapping_mul(3_129_871)) ^ i64::from(pos.z).wrapping_mul(116_129_781);
        let seed = seed
            .wrapping_mul(seed)
            .wrapping_mul(42_317_861)
            .wrapping_add(seed.wrapping_mul(11))
            >> 16;
        let fraction = |shift: u32| f64::from(((seed >> shift) & 15_i64) as f32 / 15.0);
        [
            ((fraction(0) - 0.5) * 0.5).clamp(-self.horizontal, self.horizontal),
            0.0,
            ((fraction(8) - 0.5) * 0.5).clamp(-self.horizontal, self.horizontal),
        ]
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Hit {
    pub pos: BlockPos,
    pub face: [i32; 3],
    pub location: [f64; 3],
}

/// Item POV uses the first outline or eligible fluid surface along the look ray.
pub(crate) fn clip(
    state: &TickState,
    eye: [f64; 3],
    yaw: f32,
    pitch: f32,
    fluids: FluidClip,
    reach: f64,
) -> Option<Hit> {
    let (pitch, yaw) = (pitch.to_radians(), (-yaw).to_radians());
    let dir = [
        f64::from(mth::sin(f64::from(yaw)) * mth::cos(f64::from(pitch))),
        f64::from(-mth::sin(f64::from(pitch))),
        f64::from(mth::cos(f64::from(yaw)) * mth::cos(f64::from(pitch))),
    ];
    for cell in cells(eye, dir, reach) {
        let pos = BlockPos {
            x: cell[0],
            y: cell[1],
            z: cell[2],
        };
        if fluids == FluidClip::Pickup && !crate::fluids::vessel_active(state, pos) {
            return None;
        }
        let block = state.world.block_at(pos.x, pos.y, pos.z)?;
        let outline = *state.registry.outlines.get(block as usize)?;
        let translation = outline.offset(pos);
        let local_eye =
            std::array::from_fn(|axis| eye[axis] - f64::from(cell[axis]) - translation[axis]);
        let mut nearest = None;
        if let Some(shape) = outline.shape {
            for bounds in shape.iter().map(|bounds| bounds.as_blocks()) {
                retain_nearest(&mut nearest, clip_box(local_eye, dir, bounds, reach));
            }
        }
        if fluids != FluidClip::None
            && let Some((fluid, level)) = crate::fluids::contained(state, block)
        {
            let above_same = state
                .world
                .block_at(pos.x, pos.y + 1, pos.z)
                .and_then(|above| crate::fluids::contained(state, above))
                .is_some_and(|(above, _)| above == fluid);
            let height = f64::from(crate::fluids::surface_height(level, above_same) as f32);
            let local_eye = std::array::from_fn(|axis| eye[axis] - f64::from(cell[axis]));
            retain_nearest(
                &mut nearest,
                clip_box(local_eye, dir, [0.0, 0.0, 0.0, 1.0, height, 1.0], reach),
            );
        }
        if let Some((distance, face)) = nearest {
            return Some(Hit {
                pos,
                face,
                location: std::array::from_fn(|axis| eye[axis] + distance * dir[axis]),
            });
        }
    }
    None
}

pub(crate) fn unobstructed_with_reader(
    registry: &crate::registry::CoreRegistry,
    reader: &crate::world::PhysicsReader<'_>,
    eye: [f64; 3],
    target: [f64; 3],
) -> bool {
    let dx = target[0] - eye[0];
    let dy = target[1] - eye[1];
    let dz = target[2] - eye[2];
    let dir = [dx, dy, dz];
    let mut cell = [
        eye[0].floor() as i32,
        eye[1].floor() as i32,
        eye[2].floor() as i32,
    ];
    let mut steps = [0_i32; 3];
    let mut next = [f64::INFINITY; 3];
    let mut delta = [f64::INFINITY; 3];
    if dx > 0.0 {
        steps[0] = 1;
        next[0] = (f64::from(cell[0]) + 1.0 - eye[0]) / dx;
        delta[0] = 1.0 / dx;
    } else if dx < 0.0 {
        steps[0] = -1;
        next[0] = (f64::from(cell[0]) - eye[0]) / dx;
        delta[0] = 1.0 / -dx;
    }
    if dy > 0.0 {
        steps[1] = 1;
        next[1] = (f64::from(cell[1]) + 1.0 - eye[1]) / dy;
        delta[1] = 1.0 / dy;
    } else if dy < 0.0 {
        steps[1] = -1;
        next[1] = (f64::from(cell[1]) - eye[1]) / dy;
        delta[1] = 1.0 / -dy;
    }
    if dz > 0.0 {
        steps[2] = 1;
        next[2] = (f64::from(cell[2]) + 1.0 - eye[2]) / dz;
        delta[2] = 1.0 / dz;
    } else if dz < 0.0 {
        steps[2] = -1;
        next[2] = (f64::from(cell[2]) - eye[2]) / dz;
        delta[2] = 1.0 / -dz;
    }
    let mut empty_section: Option<(i32, i32, i32)> = None;
    loop {
        let mut empty = None;
        if let Some((sx, sz, base)) = empty_section
            && cell[0] >> 4 == sx
            && cell[2] >> 4 == sz
            && cell[1] >= base
            && cell[1] < base + 16
        {
            empty = Some((sx, sz, base));
        }
        if empty.is_none() {
            let Some(block) = reader.resident_block_at(cell[0], cell[1], cell[2]) else {
                return false;
            };
            let shapes = &registry.collision_boxes[block as usize];
            if !shapes.is_empty() {
                let local = [
                    eye[0] - f64::from(cell[0]),
                    eye[1] - f64::from(cell[1]),
                    eye[2] - f64::from(cell[2]),
                ];
                for shape in shapes {
                    if clip_box(local, dir, shape.as_blocks(), 1.0).is_some() {
                        return false;
                    }
                }
            }
            empty_section = reader
                .cached_uniform_section(cell[0], cell[1], cell[2])
                .filter(|&(state, _, _, _)| {
                    registry
                        .collision_boxes
                        .get(state as usize)
                        .is_some_and(|shapes| shapes.is_empty())
                })
                .map(|(_, sx, sz, base)| (sx, sz, base));
            empty = empty_section;
        }
        if let Some((sx, sz, base)) = empty {
            let min_x = sx << 4;
            let min_z = sz << 4;
            let ex = if dx > 0.0 {
                (f64::from(min_x + 16) - eye[0]) / dx
            } else if dx < 0.0 {
                (f64::from(min_x) - eye[0]) / dx
            } else {
                f64::INFINITY
            };
            let ey = if dy > 0.0 {
                (f64::from(base + 16) - eye[1]) / dy
            } else if dy < 0.0 {
                (f64::from(base) - eye[1]) / dy
            } else {
                f64::INFINITY
            };
            let ez = if dz > 0.0 {
                (f64::from(min_z + 16) - eye[2]) / dz
            } else if dz < 0.0 {
                (f64::from(min_z) - eye[2]) / dz
            } else {
                f64::INFINITY
            };
            let exit = ex.min(ey).min(ez);
            if !exit.is_finite() || exit > 1.0 {
                return true;
            }
            if dx > 0.0 {
                cell[0] = if ex <= exit {
                    min_x + 16
                } else {
                    ((eye[0] + dx * exit).floor() as i32)
                        .min(min_x + 15)
                        .max(min_x)
                };
                next[0] = (f64::from(cell[0]) + 1.0 - eye[0]) / dx;
            } else if dx < 0.0 {
                cell[0] = if ex <= exit {
                    min_x - 1
                } else {
                    ((eye[0] + dx * exit).floor() as i32)
                        .min(min_x + 15)
                        .max(min_x)
                };
                next[0] = (f64::from(cell[0]) - eye[0]) / dx;
            }
            if dy > 0.0 {
                cell[1] = if ey <= exit {
                    base + 16
                } else {
                    ((eye[1] + dy * exit).floor() as i32)
                        .min(base + 15)
                        .max(base)
                };
                next[1] = (f64::from(cell[1]) + 1.0 - eye[1]) / dy;
            } else if dy < 0.0 {
                cell[1] = if ey <= exit {
                    base - 1
                } else {
                    ((eye[1] + dy * exit).floor() as i32)
                        .min(base + 15)
                        .max(base)
                };
                next[1] = (f64::from(cell[1]) - eye[1]) / dy;
            }
            if dz > 0.0 {
                cell[2] = if ez <= exit {
                    min_z + 16
                } else {
                    ((eye[2] + dz * exit).floor() as i32)
                        .min(min_z + 15)
                        .max(min_z)
                };
                next[2] = (f64::from(cell[2]) + 1.0 - eye[2]) / dz;
            } else if dz < 0.0 {
                cell[2] = if ez <= exit {
                    min_z - 1
                } else {
                    ((eye[2] + dz * exit).floor() as i32)
                        .min(min_z + 15)
                        .max(min_z)
                };
                next[2] = (f64::from(cell[2]) - eye[2]) / dz;
            }
            continue;
        }
        let axis = if next[0] < next[1] {
            if next[0] < next[2] { 0 } else { 2 }
        } else if next[1] < next[2] {
            1
        } else {
            2
        };
        if next[axis] > 1.0 {
            return true;
        }
        cell[axis] += steps[axis];
        next[axis] += delta[axis];
    }
}

fn cells(eye: [f64; 3], dir: [f64; 3], reach: f64) -> impl Iterator<Item = [i32; 3]> {
    let mut cell = eye.map(|value| value.floor() as i32);
    let mut steps = [0; 3];
    let mut next = [f64::INFINITY; 3];
    let mut delta = [f64::INFINITY; 3];
    for axis in 0..3 {
        if dir[axis] > 0.0 {
            steps[axis] = 1;
            next[axis] = (f64::from(cell[axis]) + 1.0 - eye[axis]) / dir[axis];
            delta[axis] = 1.0 / dir[axis];
        } else if dir[axis] < 0.0 {
            steps[axis] = -1;
            next[axis] = (f64::from(cell[axis]) - eye[axis]) / dir[axis];
            delta[axis] = 1.0 / -dir[axis];
        }
    }
    std::iter::once(cell).chain(std::iter::from_fn(move || {
        let axis = if next[0] < next[1] {
            if next[0] < next[2] { 0 } else { 2 }
        } else if next[1] < next[2] {
            1
        } else {
            2
        };
        if next[axis] > reach {
            return None;
        }
        cell[axis] += steps[axis];
        next[axis] += delta[axis];
        Some(cell)
    }))
}

fn retain_nearest(nearest: &mut Option<(f64, [i32; 3])>, candidate: Option<(f64, [i32; 3])>) {
    if let Some(candidate) = candidate
        && nearest.is_none_or(|current| candidate.0 < current.0)
    {
        *nearest = Some(candidate);
    }
}

fn clip_box(eye: [f64; 3], dir: [f64; 3], bounds: [f64; 6], reach: f64) -> Option<(f64, [i32; 3])> {
    // VoxelShape.clip first probes 0.001 of the complete ray for an inside hit.
    let probe = std::array::from_fn::<_, 3, _>(|axis| eye[axis] + dir[axis] * reach * 0.001);
    if (0..3).all(|axis| probe[axis] >= bounds[axis] && probe[axis] < bounds[axis + 3]) {
        let mut axis = 1;
        for other in [2, 0] {
            if dir[other].abs() > dir[axis].abs() {
                axis = other;
            }
        }
        let mut face = [0; 3];
        face[axis] = if dir[axis] > 0.0 { -1 } else { 1 };
        return Some((reach * 0.001, face));
    }
    let mut enter: f64 = 0.0;
    let mut exit = reach;
    let mut face = [0; 3];
    for axis in 0..3 {
        if dir[axis].abs() < 1.0e-7 {
            if eye[axis] < bounds[axis] - 1.0e-7 || eye[axis] > bounds[axis + 3] + 1.0e-7 {
                return None;
            }
            continue;
        }
        let (near, far, normal) = if dir[axis] > 0.0 {
            (
                (bounds[axis] - eye[axis]) / dir[axis],
                (bounds[axis + 3] - eye[axis]) / dir[axis],
                -1,
            )
        } else {
            (
                (bounds[axis + 3] - eye[axis]) / dir[axis],
                (bounds[axis] - eye[axis]) / dir[axis],
                1,
            )
        };
        if near > enter {
            enter = near;
            face = [0; 3];
            face[axis] = normal;
        }
        exit = exit.min(far);
        if enter > exit {
            return None;
        }
    }
    (enter > 0.0 && enter < reach && exit > 0.0).then_some((enter, face))
}

/// Actual selection-offset users reported by the 26.1.2 outline extractor.
/// Short/tall grass and fern model offsets do not move their selection shapes.
pub(crate) fn offset_bounds(name: &str) -> f64 {
    match name {
        "minecraft:mangrove_propagule"
        | "minecraft:dandelion"
        | "minecraft:golden_dandelion"
        | "minecraft:torchflower"
        | "minecraft:poppy"
        | "minecraft:blue_orchid"
        | "minecraft:allium"
        | "minecraft:azure_bluet"
        | "minecraft:red_tulip"
        | "minecraft:orange_tulip"
        | "minecraft:white_tulip"
        | "minecraft:pink_tulip"
        | "minecraft:oxeye_daisy"
        | "minecraft:cornflower"
        | "minecraft:wither_rose"
        | "minecraft:lily_of_the_valley"
        | "minecraft:bamboo_sapling"
        | "minecraft:bamboo"
        | "minecraft:open_eyeblossom"
        | "minecraft:closed_eyeblossom" => 0.25,
        "minecraft:pointed_dripstone" => 0.125,
        _ => 0.0,
    }
}
