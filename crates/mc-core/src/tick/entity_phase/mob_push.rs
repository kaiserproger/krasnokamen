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

struct Actor {
    slot: EntitySlot,
    row: u32,
    cell: (i32, i32),
    next: u32,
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
    fn position(&self, state: &TickState, writes: &[Output]) -> [f64; 3] {
        if self.row == NONE {
            state.entities.pos(self.slot)
        } else {
            writes[self.row as usize].as_ref().unwrap().0.pos
        }
    }

    fn push(&mut self, state: &TickState, pos: [f64; 3], other: &mut Self, at: [f64; 3]) {
        let a = state.entities.body(self.slot);
        let b = state.entities.body(other.slot);
        let width = a.half_width + b.half_width;
        let dx = at[0] - pos[0];
        let dz = at[2] - pos[2];
        let distance = dx.abs().max(dz.abs());
        if distance >= width
            || distance < MIN_PUSH_DISTANCE
            || pos[1] >= at[1] + b.height
            || at[1] >= pos[1] + a.height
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

impl Pushes {
    pub(super) fn resolve(
        &mut self,
        state: &TickState,
        ctx: &StepCtx<'_>,
        writes: &mut Vec<Output>,
        periods: &mut [u8],
        resting: &[EntitySlot],
    ) {
        #[cfg(test)]
        {
            self.candidates = 0;
        }
        let mut margin = 0.0_f64;
        let (mut min_x, mut max_x) = (i32::MAX, i32::MIN);
        let (mut min_z, mut max_z) = (i32::MAX, i32::MIN);
        for (index, slot) in slot_order(ctx.rows, resting.iter().copied()) {
            let row = if index < ctx.rows.len() {
                index as u32
            } else {
                NONE
            };
            let body = state.entities.body(slot);
            if !body.alive
                || !matches!(body.kind, EntityKind::Mob { .. })
                || crate::battle::battle_row(body.faction)
            {
                continue;
            }
            let [x, _, z] = state.entities.pos(slot);
            let (x, z) = (cell(x), cell(z));
            min_x = min_x.min(x);
            max_x = max_x.max(x);
            min_z = min_z.min(z);
            max_z = max_z.max(z);
            self.actors.push(Actor {
                slot,
                row,
                cell: (x, z),
                next: NONE,
                role: None,
                kick: [0.0; 2],
            });
            margin = margin.max(body.half_width);
        }
        let count = self.actors.len();
        if count == 0 {
            return;
        }
        // A local herd needs just a row-major table, with one extra cell
        // on each side for ordinary probes. Limit scratch by population,
        // not world span: scattered groups hash into the same two chains.
        let width = min_x.abs_diff(max_x) as usize + 3;
        let depth = min_z.abs_diff(max_z) as usize + 3;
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
        for (i, actor) in self.actors.iter_mut().enumerate() {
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
            }
            let pos = actor.position(state, writes);
            if actor.row != NONE {
                actor.cell = (cell(pos[0]), cell(pos[2]));
                actor.role = None;
            }
            let extent = state.entities.body(slot).half_width + margin;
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
                        if other.cell == (x, z) {
                            actor.push(state, pos, other, state.entities.pos(other.slot));
                        }
                    }
                    while new != NONE {
                        let other = &mut before[new as usize];
                        new = other.next;
                        #[cfg(test)]
                        {
                            self.candidates += 1;
                        }
                        if other.cell == (x, z) {
                            actor.push(state, pos, other, other.position(state, writes));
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

/// Merge already sorted admissions, then writes, without rescanning inactive
/// slots or copying the rows. Extra writes follow the worker outputs in memory.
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
