//! Sparse per-team regiment distance samples plus bounded local steering.
//! The battlefield is natural relief: soldiers keep the formation's
//! horizontal drive, physics jumps one-block steps and gravity takes them down
//! slopes; a drive into a trunk or a wall of two or more blocks turns aside
//! ([`super::ground::deflect`]). There is no per-soldier path search.
//! Nearest front points are shared for ten ticks (AoE4 virtual-leader pattern).
//! Separation: PSCrowd's five nearest neighbours, capped cell inspection;
//! impulses use the existing mc-physics contact kernel, never mutate neighbours.

use super::formation::{FormationRuntime, Member, Regiment};
use super::{BattleState, Frame, Output};
use crate::entities::EntitySlot;
use mc_physics::entity_collision_26_1_2::{EntityPushInput, PushRecipient, vanilla_push_impulse};
use mc_physics::mth;
use rayon::prelude::*;

pub(crate) use super::ground::Escape;

pub(crate) const NEIGHBOURS: usize = 5;
const CELL_CAP: usize = 8;
pub(crate) const MIN_SPACING: f64 = 0.65;
const SENSE: f64 = 1.5;
const DRIVE_CHUNK: usize = 256;
/// Height apart, in blocks, within which bodies see each other: a body walks off
/// a drop of up to MAX_DROP blocks, from a one-block step down or from the top of
/// a step-up (its feet rest a little above the block: 64.02, 64.17), so one that
/// much lower stands where it may land. At exactly MAX_DROP, fugitives stepping
/// off a terrace ledge fell onto one point (111 in a terrace corner of
/// rehearsal-06198df4), and with it, from 2.02 above into a gully end (58-62 in
/// the rehearsals of 07222297).
pub(crate) const LEVELS: f64 = super::ground::MAX_DROP + 1.0;

/// CSR over occupied two-block cells. `member_cell[bi]` and the nine adjacent
/// cell ranges are prepared once; steering never hashes or searches cell keys.
/// Compact occupied cells avoid allocating a huge rectangle between distant
/// regiments. Sorting by (cell, bi) preserves roster order inside every cell.
#[derive(Debug, Default)]
pub(crate) struct SeparationGrid {
    keys: Vec<[i32; 2]>,
    offsets: Vec<usize>,
    items: Vec<usize>,
    member_cell: Vec<usize>,
    fine_cells: Vec<[i32; 2]>,
    adjacent: Vec<[usize; 9]>,
    entries: Vec<([i32; 2], usize)>,
    pub overflow: u64,
}

fn cell(p: [f64; 3]) -> [i32; 2] {
    [p[0].floor() as i32, p[2].floor() as i32]
}

impl SeparationGrid {
    pub fn rebuild(&mut self, members: &[Member]) {
        self.keys.clear();
        self.offsets.clear();
        self.items.clear();
        self.entries.clear();
        // Any later spread/rout still has at most N occupied cells. Warm to
        // that bound once, not again when a tight formation disperses.
        self.keys.reserve(members.len());
        self.offsets.reserve(members.len() + 1);
        self.items.reserve(members.len());
        self.entries.reserve(members.len());
        self.adjacent
            .reserve(members.len().saturating_sub(self.adjacent.len()));
        self.member_cell.resize(members.len(), usize::MAX);
        self.member_cell.fill(usize::MAX);
        self.fine_cells.resize(members.len(), [0; 2]);
        self.overflow = 0;
        for (bi, member) in members.iter().enumerate().filter(|(_, m)| m.alive) {
            let fine = cell(member.pos);
            self.fine_cells[bi] = fine;
            // Keys sort by z then x, so translating a whole key stream keeps
            // it sorted and adjacent-cell ranges can be built by linear merge.
            self.entries
                .push(([fine[1].div_euclid(2), fine[0].div_euclid(2)], bi));
        }
        self.entries.sort_unstable();
        let mut previous = None;
        let mut counts = [0_u8; 4];
        for &(key, bi) in &self.entries {
            if previous != Some(key) {
                self.keys.push(key);
                self.offsets.push(self.items.len());
                counts.fill(0);
                previous = Some(key);
            }
            self.member_cell[bi] = self.keys.len() - 1;
            let fine = self.fine_cells[bi];
            let subcell = (fine[0].rem_euclid(2) + 2 * fine[1].rem_euclid(2)) as usize;
            // Keep the old first-eight-per-one-block-cell policy exactly:
            // CSR must change access cost, not dense-overlap behavior.
            if usize::from(counts[subcell]) < CELL_CAP {
                self.items.push(bi);
                counts[subcell] += 1;
            } else {
                self.overflow += 1;
            }
        }
        self.offsets.push(self.items.len());
        self.adjacent.resize(self.keys.len(), [usize::MAX; 9]);
        self.adjacent.fill([usize::MAX; 9]);
        for dz in -1..=1 {
            for dx in -1..=1 {
                let direction = ((dz + 1) * 3 + dx + 1) as usize;
                let mut next = 0;
                for own in 0..self.keys.len() {
                    let key = self.keys[own];
                    let wanted = [key[0] + dz, key[1] + dx];
                    while next < self.keys.len() && self.keys[next] < wanted {
                        next += 1;
                    }
                    if self.keys.get(next) == Some(&wanted) {
                        self.adjacent[own][direction] = next;
                    }
                }
            }
        }
    }

    pub(super) fn nearest(
        &self,
        index: usize,
        members: &[Member],
    ) -> ([(f64, usize); NEIGHBOURS], u64) {
        self.nearest_where(index, members, SENSE, |_| true)
    }

    /// [`Self::nearest`] within `radius` (at most 2 blocks, the candidate
    /// window) among the bodies `keep` accepts: the horses round a rider in a
    /// melee, where the five nearest bodies are often all foot.
    pub(super) fn nearest_where(
        &self,
        index: usize,
        members: &[Member],
        radius: f64,
        keep: impl Fn(&Member) -> bool,
    ) -> ([(f64, usize); NEIGHBOURS], u64) {
        let actor = &members[index];
        let mut best = [(f64::INFINITY, usize::MAX); NEIGHBOURS];
        let mut examined = 0;
        let Some(&own) = self.member_cell.get(index).filter(|&&c| c != usize::MAX) else {
            return (best, examined);
        };
        let fine = self.fine_cells[index];
        // Nine direct CSR ranges, at most 32 packed indices per macro-cell.
        for &adjacent in &self.adjacent[own] {
            if adjacent == usize::MAX {
                continue;
            }
            for &other in &self.items[self.offsets[adjacent]..self.offsets[adjacent + 1]] {
                if other == index {
                    continue;
                }
                let candidate_cell = self.fine_cells[other];
                // Preserve the legacy +/-2 one-block-cell candidate window,
                // including its exact examined counter and boundary behavior.
                if candidate_cell[0].abs_diff(fine[0]) > 2
                    || candidate_cell[1].abs_diff(fine[1]) > 2
                {
                    continue;
                }
                examined += 1;
                let m = &members[other];
                if (actor.pos[1] - m.pos[1]).abs() > LEVELS {
                    continue;
                }
                let d2 = (actor.pos[0] - m.pos[0]).powi(2) + (actor.pos[2] - m.pos[2]).powi(2);
                if d2 > radius * radius || !keep(m) {
                    continue;
                }
                let Some(at) = best.iter().position(|&(distance, old)| {
                    d2 < distance
                        || (d2 == distance && (old == usize::MAX || m.id < members[old].id))
                }) else {
                    continue;
                };
                for k in (at + 1..NEIGHBOURS).rev() {
                    best[k] = best[k - 1];
                }
                best[at] = (d2, other);
            }
        }
        (best, examined)
    }
}

pub(crate) fn unit(delta: [f64; 2], fallback: [f64; 2]) -> [f64; 2] {
    let length = mth::length2(delta[0], delta[1]);
    if length < 1e-9 {
        fallback
    } else {
        delta.map(|v| v / length)
    }
}

/// Distance field sampled only at regiment leaders, with one seed segment per
/// enemy front. O(R²/10), bounded R<=128; at 20x1000 men it is 20 samples/tick,
/// not 20,000 long-range target scans. Clamping to a front segment (not its
/// centroid) preserves parallel frontage instead of converging every file.
pub(crate) fn nearest_front(
    regiments: &[Regiment],
    actor: usize,
) -> (Option<usize>, Option<[f64; 3]>, bool, u64) {
    let own = &regiments[actor];
    let mut nearest = None;
    let mut selected = None;
    let mut routing = false;
    let mut best = f64::INFINITY;
    let mut best_id = u32::MAX;
    let mut examined = 0;
    for (index, enemy) in regiments
        .iter()
        .enumerate()
        .filter(|(_, r)| super::enemies(r.spec.faction, own.spec.faction) && r.removed < r.len)
    {
        examined += 1;
        let right = [enemy.spec.facing[1], -enemy.spec.facing[0]];
        let delta = [
            own.spec.origin[0] - enemy.spec.origin[0],
            own.spec.origin[2] - enemy.spec.origin[2],
        ];
        let half_width = f64::from(enemy.spec.files - 1) * enemy.interval * 0.5;
        let lateral = (delta[0] * right[0] + delta[1] * right[1]).clamp(-half_width, half_width);
        let p = [
            enemy.spec.origin[0] + right[0] * lateral,
            enemy.spec.origin[1],
            enemy.spec.origin[2] + right[1] * lateral,
        ];
        let d2 = (own.spec.origin[0] - p[0]).powi(2) + (own.spec.origin[2] - p[2]).powi(2);
        if d2 < best || (d2 == best && enemy.spec.id < best_id) {
            best = d2;
            best_id = enemy.spec.id;
            nearest = Some(p);
            selected = Some(index);
            routing = enemy.morale.broken;
        }
    }
    (selected, nearest, routing, examined)
}

#[cfg(test)]
pub(crate) fn movement(runtime: &mut FormationRuntime, index: usize) -> [f64; 3] {
    if !runtime.members[index].alive {
        return [0.0; 3];
    }
    let (near, examined) = runtime.neighbours.nearest(index, &runtime.members);
    movement_with_neighbours(runtime, index, near, examined)
}

#[cfg(test)]
fn movement_with_neighbours(
    runtime: &mut FormationRuntime,
    index: usize,
    near: [(f64, usize); NEIGHBOURS],
    examined: u64,
) -> [f64; 3] {
    let sample = drive_with_neighbours(runtime, index, near, true);
    runtime.work.separation_candidates += examined;
    runtime.work.push_calls += sample.pushes;
    sample.fitted
}

/// A rider is turned through its horse in cavalry (its own feet are a seat,
/// not the ground); every body on foot, a dismounted rider too, here.
fn sample_movement(
    frame: &Frame<'_>,
    runtime: &FormationRuntime,
    index: usize,
    world_tick: u64,
) -> ([f64; 3], u64, u64) {
    let m = &runtime.members[index];
    if !m.alive {
        return ([0.0; 3], 0, 0);
    }
    let (near, examined) = runtime.neighbours.nearest(index, &runtime.members);
    let foot = m
        .slot
        .filter(|&slot| frame.entities.row(slot).entity_life.mount.vehicle.is_none());
    let sample = drive_with_neighbours(runtime, index, near, foot.is_some());
    let mut drive = sample.fitted;
    if let Some(slot) = foot {
        let target = runtime.heading_target(index);
        let heading = [target[0] - m.pos[0], target[2] - m.pos[2]];
        let regiment = &runtime.regiments[m.regiment];
        let mover = if regiment.spec.order == super::formation::Order::Hold
            && regiment.speed == 0.0
            && !m.routing
            && !m.wounded
            && !m.wavering
            && m.close_on.is_none()
        {
            Mover::HeldFoot
        } else {
            Mover::Foot
        };
        let turned = around_obstacles(frame, runtime, slot, drive, heading, mover);
        // Terrain has selected a crossable course. Reserve the half-gaps by
        // shortening that step, not by projecting it onto another heading
        // that terrain did not admit. Under rock the walk out takes priority.
        drive = if turned == drive
            || super::ground::under_rock(frame.world, frame.registry, frame.entities.pos(slot))
        {
            turned
        } else {
            fit_gap(
                runtime,
                index,
                &near,
                MIN_SPACING,
                m.pos,
                turned,
                GapFit::Course,
            )
        };
        tracing::trace!(
            target: "mc_core::battle_foot_steering",
            tick = world_tick,
            actor = m.id.0,
            x = m.pos[0],
            z = m.pos[2],
            goal_x = sample.target[0],
            goal_z = sample.target[1],
            raw_x = sample.raw[0],
            raw_z = sample.raw[2],
            gap_x = sample.fitted[0],
            gap_z = sample.fitted[2],
            terrain_x = turned[0],
            terrain_z = turned[2],
            final_x = drive[0],
            final_z = drive[2],
            "foot steering step",
        );
    }
    (drive, examined, sample.pushes)
}

/// Which terrain rules turn a body ([`around_obstacles`]).
pub(crate) enum Mover<'a> {
    /// On foot: boxed in, it stands ([`super::ground::deflect_foot`]).
    Foot,
    /// On foot, fitting a stationary slot in a held regiment.
    HeldFoot,
    /// A mounted body and its bounded way out of a terrain pocket
    /// ([`super::ground::deflect_mounted`]).
    Mounted {
        escape: &'a mut Option<Escape>,
        course: &'a mut Option<[f64; 2]>,
        /// Advancing horses retain any bypass; withdrawing horses keep
        /// purely lateral steps temporary so they can climb out of gullies.
        keep_bypass: bool,
    },
}

/// Terrain turn for a final physics velocity; `heading` is where the body is
/// going without crowd pushes or lateral dressing. Bounds are re-applied only
/// when the drive turned, so an unobstructed drive stays bit-identical.
pub(crate) fn around_obstacles(
    frame: &Frame<'_>,
    runtime: &FormationRuntime,
    slot: EntitySlot,
    velocity: [f64; 3],
    heading: [f64; 2],
    mover: Mover<'_>,
) -> [f64; 3] {
    let pos = frame.entities.pos(slot);
    let drive = [velocity[0], velocity[2]];
    let half_width = frame.entities.body(slot).half_width;
    let (world, registry) = (frame.world, frame.registry);
    let turned = match mover {
        Mover::Foot => {
            super::ground::deflect_foot(world, registry, pos, half_width, drive, heading, 1.0)
        }
        Mover::HeldFoot => {
            super::ground::deflect_held_foot(world, registry, pos, half_width, drive, heading)
        }
        Mover::Mounted {
            escape,
            course,
            keep_bypass,
        } => {
            let (drive, selected) = super::ground::deflect_mounted(
                world,
                registry,
                pos,
                half_width,
                drive,
                heading,
                1.0,
                escape,
                frame.tick,
                keep_bypass,
            );
            *course = selected;
            drive
        }
    };
    if turned == drive {
        return velocity;
    }
    runtime.constrain_velocity(pos, [turned[0], velocity[1], turned[1]])
}

struct CrowdStep {
    target: [f64; 2],
    raw: [f64; 3],
    fitted: [f64; 3],
    pushes: u64,
}

fn drive_with_neighbours(
    runtime: &FormationRuntime,
    index: usize,
    near: [(f64, usize); NEIGHBOURS],
    on_foot: bool,
) -> CrowdStep {
    let m = &runtime.members[index];
    let (mut target, max_step) = runtime.destination(index);
    if let Some((min, max)) = runtime.bounds {
        target[0] = target[0].clamp(min[0], max[0]);
        target[2] = target[2].clamp(min[1], max[1]);
    }
    let delta = [target[0] - m.pos[0], target[2] - m.pos[2]];
    let length = mth::length2(delta[0], delta[1]);
    let mut drive = delta.map(|v| v * (max_step / length.max(max_step)).min(1.0));
    let mut pushes = 0;
    for &(distance, other) in &near {
        if other == usize::MAX || distance >= MIN_SPACING * MIN_SPACING {
            continue;
        }
        let contact = &runtime.members[other];
        let mut separation = [contact.pos[0] - m.pos[0], contact.pos[2] - m.pos[2]];
        if distance < 1e-8 {
            // Vanilla intentionally returns zero for exact overlap. This named
            // battle-only tie-break unsticks coincident bodies symmetrically.
            separation = if m.id < contact.id {
                [0.01, 0.0]
            } else {
                [-0.01, 0.0]
            };
        }
        let impulse = vanilla_push_impulse(EntityPushInput {
            caller_to_other_x: separation[0],
            caller_to_other_z: separation[1],
            recipient: PushRecipient::Caller,
            caller_physics_enabled: true,
            other_physics_enabled: true,
            passenger_of_same_vehicle: false,
            recipient_pushable: true,
            recipient_is_vehicle: false,
        })
        .expect("finite battle snapshot contact");
        pushes += 1;
        drive[0] += impulse.x;
        drive[1] += impulse.z;
    }
    let max_step = max_step.max(0.05);
    let speed = mth::length2(drive[0], drive[1]);
    if speed > max_step {
        drive = drive.map(|v| v * max_step / speed);
    }
    // Physics drive is blocks/SECOND, whereas all battle tuning is blocks/tick.
    let tick = mc_physics::TICK_SECONDS;
    let raw = [drive[0] / tick, 0.0, drive[1] / tick];
    let fit = if on_foot {
        GapFit::Forward
    } else {
        GapFit::Project
    };
    CrowdStep {
        fitted: fit_gap(runtime, index, &near, MIN_SPACING, m.pos, raw, fit),
        raw,
        target: [target[0], target[2]],
        pushes,
    }
}

/// Reserve half the free gap to each of `near` for its simultaneous movement.
/// Input/output velocity is blocks per second; limits are blocks per tick.
/// Closing is bounded even when the other row is steering towards us.
pub(super) fn keep_gap(
    runtime: &FormationRuntime,
    index: usize,
    near: &[(f64, usize); NEIGHBOURS],
    spacing: f64,
    position: [f64; 3],
    velocity: [f64; 3],
) -> [f64; 3] {
    fit_gap(
        runtime,
        index,
        near,
        spacing,
        position,
        velocity,
        GapFit::Project,
    )
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum GapFit {
    Project,
    Forward,
    Course,
}

fn fit_gap(
    runtime: &FormationRuntime,
    index: usize,
    near: &[(f64, usize); NEIGHBOURS],
    spacing: f64,
    position: [f64; 3],
    velocity: [f64; 3],
    fit: GapFit,
) -> [f64; 3] {
    let members = &runtime.members;
    let tick = mc_physics::TICK_SECONDS;
    let requested = [velocity[0] * tick, velocity[2] * tick];
    let mut drive = requested;
    let m = &members[index];
    let mut limits = [([0.0; 2], 0.0); NEIGHBOURS];
    for (limit, &(distance, other)) in limits.iter_mut().zip(near) {
        if other == usize::MAX || distance < 1e-8 {
            continue;
        }
        let contact = &members[other];
        let dist = distance.sqrt();
        let towards = [
            (contact.pos[0] - m.pos[0]) / dist,
            (contact.pos[2] - m.pos[2]) / dist,
        ];
        let allowed = ((dist - spacing) * 0.5).max(0.0);
        *limit = (towards, allowed);
        if fit != GapFit::Course {
            let closing = drive[0] * towards[0] + drive[1] * towards[1];
            if closing > allowed {
                drive[0] -= towards[0] * (closing - allowed);
                drive[1] -= towards[1] * (closing - allowed);
            }
        }
    }
    let bounded =
        runtime.constrain_velocity(position, [drive[0] / tick, velocity[1], drive[1] / tick]);
    if runtime.bounds.is_some_and(|(min, max)| {
        position[0] < min[0] || position[0] > max[0] || position[2] < min[1] || position[2] > max[1]
    }) {
        // External knockback must still recover into the loaded ticket.
        return bounded;
    }
    drive = [bounded[0] * tick, bounded[2] * tick];
    if fit == GapFit::Forward && drive[0] * requested[0] + drive[1] * requested[1] < 0.0 {
        // Successive oblique projections can turn a step backwards even though
        // slowing along the original course fits every gap. In that case keep
        // its direction and let the same half-gap limits choose its length.
        let direct = runtime.constrain_velocity(position, velocity);
        drive = [direct[0] * tick, direct[2] * tick];
    }
    // Oblique projections and boundary clipping can reopen an earlier gap.
    // All limits include zero drive, so a final common scale satisfies every
    // half-gap without reopening another, allocating or iterating to convergence.
    let mut scale: f64 = 1.0;
    for (towards, allowed) in limits {
        let closing = drive[0] * towards[0] + drive[1] * towards[1];
        if closing > allowed {
            scale = scale.min(allowed / closing);
        }
    }
    let drive = drive.map(|component| component * scale);
    [drive[0] / tick, bounded[1], drive[1] / tick]
}

/// Mirror the grid's dropped-candidate count into the battle work counters. The
/// grid keeps at most [`CELL_CAP`] bodies per one-block sub-cell; without this a
/// heap measurement cannot tell whether neighbours were missing.
pub(crate) fn record_grid_overflow(formation: &mut FormationRuntime) {
    formation.work.separation_overflow = formation.neighbours.overflow;
}

pub(crate) fn step(frame: &Frame<'_>, battle: &mut BattleState, out: &mut Output) {
    battle
        .formation
        .neighbours
        .rebuild(&battle.formation.members);
    record_grid_overflow(&mut battle.formation);
    let formation = &battle.formation;
    let drives = &mut battle.columns.drive[..formation.members.len()];
    let world_tick = out.counters.tick;
    let sample = |(chunk_index, chunk): (usize, &mut [[f64; 3]])| {
        let mut work = (0_u64, 0_u64);
        for (offset, drive) in chunk.iter_mut().enumerate() {
            let (value, examined, pushes) = sample_movement(
                frame,
                formation,
                chunk_index * DRIVE_CHUNK + offset,
                world_tick,
            );
            *drive = value;
            work.0 += examined;
            work.1 += pushes;
        }
        work
    };
    let merge = |a: (u64, u64), b: (u64, u64)| (a.0 + b.0, a.1 + b.1);
    let work = if drives.len() >= DRIVE_CHUNK * 2 && rayon::current_num_threads() > 1 {
        drives
            .par_chunks_mut(DRIVE_CHUNK)
            .enumerate()
            .map(sample)
            .reduce(|| (0, 0), merge)
    } else {
        drives
            .chunks_mut(DRIVE_CHUNK)
            .enumerate()
            .map(sample)
            .fold((0, 0), merge)
    };
    battle.formation.work.separation_candidates += work.0;
    battle.formation.work.push_calls += work.1;
}

#[cfg(test)]
#[path = "steering_tests.rs"]
mod tests;
