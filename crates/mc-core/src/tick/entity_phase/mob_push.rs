//! LivingEntity.pushEntities (stock 26.3): after each travel, the other
//! body is at its old position if it hasn't travelled yet. A later neighbour
//! therefore feels the impulse in this tick, an earlier one in the next.
use super::*;
use mc_physics::entity_collision_26_1_2::{
    EntityPushPairInput, MIN_PUSH_DISTANCE, vanilla_push_impulses,
};
use std::hash::BuildHasher;

const NONE: u32 = u32::MAX;
type Output = Option<(MoveWrite, Vec<RawIntent>)>;

/// Ordinals refer to all full rows of the range, including non-actors.
/// A resting actor has no worker write unless an earlier impulse wakes it.
#[derive(Default)]
pub(super) struct ContactRange {
    pub(super) first_row: u32,
    entries: Vec<(EntitySlot, u32)>,
}

impl ContactRange {
    pub(super) fn clear(&mut self) {
        self.first_row = 0;
        self.entries.clear();
    }

    pub(super) fn emit(&mut self, view: &PrepView<'_>, index: usize, row: Option<usize>) {
        let body = &view.bodies[index];
        if body.alive
            && matches!(body.kind, EntityKind::Mob { .. })
            && !crate::battle::battle_row(body.faction)
        {
            self.entries
                .push((EntitySlot(index as u32), row.map_or(NONE, |i| i as u32)));
        }
    }
}

struct Actor {
    slot: EntitySlot,
    row: u32,
    // Unstepped links see the initial pose; stepped links see the clipped endpoint.
    pos: [f64; 3],
    half_width: f64,
    height: f64,
    cell: (i32, i32),
    next: u32,
    stamp: [i16; 2],
    role: Option<Role>,
    kick: [f64; 2],
}

#[derive(Default)]
pub(super) struct Pushes {
    // Both chains descend in slot order. An entry leaves the first chain
    // (unstepped) before joining the second (stepped), even across cells.
    heads: Vec<[u32; 2]>,
    actors: Vec<Actor>,
    pub(super) woken: Vec<ReadRow>,
    #[cfg(test)]
    pub(super) candidates: usize,
}

fn cell(x: f64) -> i32 {
    mth::floor_i32(x).div_euclid(2)
}

/// A wide body should expand probes only where another body can reach it.
/// Old endpoints stay indexed: a stale or aliased band can add work, never
/// hide a contact. Repeated visits by the same slot don't make a neighbour.
#[derive(Clone, Copy, Default)]
struct Band {
    first: Option<EntitySlot>,
    shared: bool,
    margin: f64,
}

fn include(bands: &mut [Band; 32], actor: &Actor) -> Option<f64> {
    let y = actor.pos[1];
    // Cover both faces, including an exact section seam. One turn around
    // the ring covers even a body taller than the whole table.
    let top = y + actor.height;
    let start = (y / 16.0).floor() as i32;
    let end = (top / 16.0).floor() as i32;
    let last = if y <= top {
        start.abs_diff(end).min(31)
    } else {
        31
    };
    let mut reach: Option<f64> = None;
    for offset in 0..=last {
        let band = &mut bands[(start as u32).wrapping_add(offset) as usize % 32];
        band.shared |= *band.first.get_or_insert(actor.slot) != actor.slot;
        band.margin = band.margin.max(actor.half_width);
        if band.shared {
            reach = Some(reach.unwrap_or(0.0).max(band.margin));
        }
    }
    reach
}

fn add(vel: &mut [f64; 3], impulse: &mut [f64; 2], kick: [f64; 2]) {
    for (i, axis) in [0, 2].into_iter().enumerate() {
        vel[axis] += kick[i];
        impulse[i] += kick[i];
    }
}

/// `getPushableEntities` filters the neighbour, not the subject. A climber
/// can still push a neighbour but never receives a reciprocal impulse.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Role {
    Excluded,
    SourceOnly,
    Vehicle,
    Free,
}

fn role(state: &TickState, slot: EntitySlot, at: [f64; 3]) -> Role {
    let body = state.entities.body(slot);
    let Some(kind) = crate::mounts::type_id(body)
        .map(mc_blueprint::wire_type_id)
        .and_then(mc_data::entity_types::entity_type_contract_26_1_2_by_protocol_id)
    else {
        return Role::Excluded;
    };
    let row = state.entities.row(slot);
    if kind.behavior.archetype != mc_data::entity_types::EntityArchetype::Living
        || matches!(kind.name, "minecraft:armor_stand" | "minecraft:bat" | "minecraft:ender_dragon")
        || row.health <= 0.0
        || row.appearance.pose == 2 // sleeping
        || (row.entity_life.mount.vehicle.is_some() && crate::mounts::vehicle(state, body.id).is_some())
    {
        return Role::Excluded;
    }
    let occupied = crate::mounts::occupied(&state.entities, &row.entity_life.mount);
    let [x, y, z] = at.map(mth::floor_i32);
    if (occupied
        && (crate::taming::horse(kind.name)
            || matches!(kind.name, "minecraft:camel" | "minecraft:camel_husk")))
        || (kind.name == "minecraft:warden" && matches!(row.appearance.pose, 13 | 14))
        || crate::creaking::observed(state, slot)
        || !state.world.is_active(x.div_euclid(16), z.div_euclid(16))
        || state
            .world
            .block_at(x, y, z)
            .and_then(|id| state.registry.blocks.by_id(mc_world::BlockStateId(id)))
            .is_some_and(|block| crate::statistics::climbable(state, block.block.raw_id))
    {
        Role::SourceOnly
    } else if occupied {
        Role::Vehicle
    } else {
        Role::Free
    }
}

impl Actor {
    const UNKNOWN: [i16; 2] = [i16::MIN; 2];

    fn stamp(x: f64, z: f64) -> [i16; 2] {
        if x.is_finite() && z.is_finite() {
            [x, z].map(|p| (p * 16.0).floor() as i32 as i16)
        } else {
            Self::UNKNOWN
        }
    }

    // Reject distant links before the exact overlap and role checks.
    // Floors of two points closer than r differ by at most ceil(16*r).
    // Saturation and shortest distance on the ring can only shrink this
    // separation. A stamp alias therefore admits extra work, never a kick.
    fn near(&self, other: &Self, radius: u16) -> bool {
        (self.stamp[0].wrapping_sub(other.stamp[0]).unsigned_abs() <= radius
            && self.stamp[1].wrapping_sub(other.stamp[1]).unsigned_abs() <= radius)
            || self.stamp == Self::UNKNOWN
            || other.stamp == Self::UNKNOWN
    }

    fn push(&mut self, state: &TickState, other: &mut Self) {
        let pos = self.pos;
        let at = other.pos;
        let width = self.half_width + other.half_width;
        let dx = at[0] - pos[0];
        let dz = at[2] - pos[2];
        let distance = dx.abs().max(dz.abs());
        if distance >= width
            || distance < MIN_PUSH_DISTANCE
            || pos[1] >= at[1] + other.height
            || at[1] >= pos[1] + self.height
        {
            return;
        }
        // Cache cold-row and terrain reads only for actual overlaps. Each
        // participant occupies at most two positions during this pass.
        let source = *self.role.get_or_insert_with(|| role(state, self.slot, pos));
        let target = *other
            .role
            .get_or_insert_with(|| role(state, other.slot, at));
        if source == Role::Excluded
            || matches!(target, Role::Excluded | Role::SourceOnly)
            || !solid_contact::teams_allow(state, self.slot, other.slot)
        {
            return;
        }
        let pair = vanilla_push_impulses(EntityPushPairInput {
            caller_to_other_x: dx,
            caller_to_other_z: dz,
            caller_physics_enabled: true,
            other_physics_enabled: true,
            passenger_of_same_vehicle: false,
            caller_pushable: source != Role::SourceOnly,
            other_pushable: true,
            caller_is_vehicle: source == Role::Vehicle,
            other_is_vehicle: target == Role::Vehicle,
        })
        .expect("finite entity positions");
        for (actor, delta) in [(self, pair.caller), (other, pair.other)] {
            actor.kick[0] += delta.x / mc_physics::TICK_SECONDS;
            actor.kick[1] += delta.z / mc_physics::TICK_SECONDS;
        }
    }
}

pub(super) struct Bounds {
    span_x: u32,
    span_z: u32,
    margin: f64,
}

impl Pushes {
    /// Read the same old endpoints as movement, without merging the full and
    /// resting lists again. Only the owner links and mutates the two chains.
    pub(super) fn gather(&mut self, entities: &EntityStore, parts: &[AdmissionPart]) -> Bounds {
        #[cfg(test)]
        {
            self.candidates = 0;
        }
        let mut margin = 0.0_f64;
        let (mut min_x, mut max_x) = (i32::MAX, i32::MIN);
        let (mut min_z, mut max_z) = (i32::MAX, i32::MIN);
        for part in parts {
            for &(slot, ordinal) in &part.contacts.entries {
                let body = entities.body(slot);
                let pos = entities.pos(slot);
                let (x, z) = (cell(pos[0]), cell(pos[2]));
                min_x = min_x.min(x);
                max_x = max_x.max(x);
                min_z = min_z.min(z);
                max_z = max_z.max(z);
                margin = margin.max(body.half_width);
                self.actors.push(Actor {
                    slot,
                    row: if ordinal == NONE {
                        NONE
                    } else {
                        part.contacts.first_row + ordinal
                    },
                    pos,
                    half_width: body.half_width,
                    height: body.height,
                    cell: (x, z),
                    next: NONE,
                    stamp: Actor::stamp(pos[0], pos[2]),
                    role: None,
                    kick: [0.0; 2],
                });
            }
        }
        Bounds {
            span_x: min_x.abs_diff(max_x),
            span_z: min_z.abs_diff(max_z),
            margin,
        }
    }

    pub(super) fn resolve(
        &mut self,
        state: &TickState,
        ctx: &StepCtx<'_>,
        writes: &mut Vec<Output>,
        periods: &mut [u8],
        bounds: Bounds,
    ) {
        let count = self.actors.len();
        if count == 0 {
            return;
        }
        let margin = bounds.margin;
        // A local herd needs just a row-major table, with one extra cell
        // on each side for ordinary probes. Limit scratch by population,
        // not world span: scattered groups hash into the same two chains.
        let width = bounds.span_x as usize + 3;
        let depth = bounds.span_z as usize + 3;
        let area = width.saturating_mul(depth);
        let local = area <= 8 * count;
        let buckets = if local { area } else { 2 * count }.next_power_of_two();
        let bucket = |(x, z): (i32, i32)| {
            let index = if local {
                (i64::from(z) * width as i64 + i64::from(x)) as usize
            } else {
                rustc_hash::FxBuildHasher.hash_one((x, z)) as usize
            };
            index & (buckets - 1)
        };
        self.heads.clear();
        self.heads.resize(buckets, [NONE; 2]);
        // With ordinary bodies the global radius fits one cell either way.
        let mut bands = (margin > 1.0).then(|| [Band::default(); 32]);
        for (i, actor) in self.actors.iter_mut().enumerate() {
            if let Some(bands) = &mut bands {
                let _ = include(bands, actor);
            }
            let head = &mut self.heads[bucket(actor.cell)];
            actor.next = std::mem::replace(&mut head[0], i as u32);
        }
        let mut reader = None;
        let mut view = None;
        for i in 0..self.actors.len() {
            let (before, rest) = self.actors.split_at_mut(i);
            let (actor, after) = rest.split_first_mut().unwrap();
            let slot = actor.slot;
            // Only a nonzero incoming push invalidates a worker's speculative
            // result (or an early-rest proof). Replace it, never commit both.
            if actor.kick != [0.0; 2] {
                let mut row = if actor.row != NONE {
                    ctx.rows[actor.row as usize]
                } else {
                    let period = std::mem::take(&mut periods[slot.0 as usize]);
                    let (row, _) = read_row(
                        view.get_or_insert_with(|| PrepView::of(state)),
                        slot,
                        state.entities.motion_flags(slot),
                        period,
                        &RarePrep::of(state, slot),
                    );
                    self.woken.push(row);
                    actor.row = writes.len() as u32;
                    writes.push(None);
                    row
                };
                add(
                    &mut row.vel,
                    &mut row.horizontal_impulse,
                    std::mem::take(&mut actor.kick),
                );
                writes[actor.row as usize] = Some(step_entity(
                    &row,
                    ctx,
                    reader.get_or_insert_with(|| ctx.world.physics_reader()),
                ));
            }
            if actor.row != NONE {
                let write = &mut writes[actor.row as usize].as_mut().unwrap().0;
                if !write.snapped {
                    solid_contact::limit_mob(
                        state,
                        slot,
                        Some(ctx.passive.players),
                        write.ground,
                        &mut write.pos,
                        &mut write.vel,
                        &mut write.horizontal_impulse,
                    );
                }
                actor.pos = write.pos;
                actor.cell = (cell(write.pos[0]), cell(write.pos[2]));
                actor.stamp = Actor::stamp(write.pos[0], write.pos[2]);
                actor.role = None;
            }
            let pos = actor.pos;
            let reach = match &mut bands {
                Some(bands) => include(bands, actor),
                None => Some(margin),
            };
            if let Some(reach) = reach {
                let extent = actor.half_width + reach;
                let radius = (extent * 16.0).ceil() as u16;
                for z in cell(pos[2] - extent)..=cell(pos[2] + extent) {
                    for x in cell(pos[0] - extent)..=cell(pos[0] + extent) {
                        // Even local indices can wrap after fast travel. Match
                        // the exact cell so aliases never add or reorder a kick.
                        let [mut old, mut new] = self.heads[bucket((x, z))];
                        // Old links at or below i have been reused. Never follow them.
                        while old != NONE && old as usize > i {
                            let other = &mut after[old as usize - i - 1];
                            old = other.next;
                            #[cfg(test)]
                            {
                                self.candidates += 1;
                            }
                            if other.cell == (x, z) && actor.near(other, radius) {
                                actor.push(state, other);
                            }
                        }
                        while new != NONE {
                            let other = &mut before[new as usize];
                            new = other.next;
                            #[cfg(test)]
                            {
                                self.candidates += 1;
                            }
                            if other.cell == (x, z) && actor.near(other, radius) {
                                actor.push(state, other);
                            }
                        }
                    }
                }
            }
            let head = &mut self.heads[bucket(actor.cell)];
            actor.next = std::mem::replace(&mut head[1], i as u32);
        }
        self.actors.retain(|actor| {
            if actor.kick == [0.0; 2] {
                return false;
            }
            if actor.row == NONE {
                return true;
            }
            let write = &mut writes[actor.row as usize].as_mut().unwrap().0;
            add(&mut write.vel, &mut write.horizontal_impulse, actor.kick);
            false
        });
    }

    // Resting rows with only post-travel contacts keep this tick's pose but
    // need both the published velocity and the carried impulse for next tick.
    pub(super) fn finish_resting(&mut self, state: &mut TickState) {
        self.woken.clear();
        for actor in self.actors.drain(..) {
            let mut vel = state.entities.vel(actor.slot);
            let mut impulse = state.entities.horizontal_impulse(actor.slot);
            add(&mut vel, &mut impulse, actor.kick);
            state.entities.set_vel(actor.slot, vel);
            state.entities.set_horizontal_impulse(actor.slot, impulse);
        }
    }
}

/// Merge the original and woken writes without rescanning inactive slots or
/// copying the rows. Extra writes follow the worker outputs in memory.
pub(super) fn slot_order(
    rows: &[ReadRow],
    extra: impl Iterator<Item = EntitySlot>,
) -> impl Iterator<Item = (usize, EntitySlot)> {
    let mut regular = rows.iter().enumerate().peekable();
    let mut extra = extra.enumerate().peekable();
    std::iter::from_fn(move || {
        if let Some(&(i, slot)) = extra.peek()
            && regular.peek().is_none_or(|(_, row)| slot < row.slot)
        {
            extra.next();
            Some((rows.len() + i, slot))
        } else {
            regular.next().map(|(i, row)| (i, row.slot))
        }
    })
}
