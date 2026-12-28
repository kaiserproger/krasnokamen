//! Storage writeback for motion-only fields.
use super::{
    Body, ColdRow, EntityId, EntityKind, EntitySlot, EntityStore, MotionResult, tick_pickup_delay,
};

#[cfg(test)]
#[path = "motion_tests.rs"]
mod tests;

/// Motion-owned scalar writeback cannot read retained cold state. The caller
/// applies custody marks: air is durable, the other clocks are transient.
fn apply_motion_state(
    bodies: &mut [Body],
    impulses: &mut [[f64; 2]],
    index: usize,
    result: &MotionResult,
) -> (bool, bool) {
    let body = &mut bodies[index];
    let pickup_delay = tick_pickup_delay(body.pickup_delay);
    let attack_cooldown = result
        .attack_cooldown
        .unwrap_or_else(|| body.attack_cooldown.saturating_sub(1));
    let air_changed = body.air_supply != result.air_supply;
    let changed = air_changed
        || impulses[index] != result.horizontal_impulse
        || body.pickup_delay != pickup_delay
        || body.attack_cooldown != attack_cooldown;
    if changed {
        if air_changed {
            body.air_supply = result.air_supply;
        }
        body.pickup_delay = pickup_delay;
        body.attack_cooldown = attack_cooldown;
        impulses[index] = result.horizontal_impulse;
    }
    (air_changed, changed)
}

impl EntityStore {
    /// Falling changes neither the body extent nor its population class.
    pub(crate) fn add_fall_distance(&mut self, slot: EntitySlot, distance: f64) {
        self.projected_row(slot).controls.fall_distance += distance;
    }

    pub(crate) fn sound_clock(&mut self, slot: EntitySlot) -> SoundClock<'_> {
        let i = slot.0 as usize;
        SoundClock {
            body: &self.bodies[i],
            row: &mut self.cold[i],
        }
    }

    #[cfg(test)]
    pub(crate) fn ambient_sound_time(&self, slot: EntitySlot) -> u16 {
        self.cold[slot.0 as usize].ambient_sound_time
    }
}

/// Only these two transient audio clocks are writable through this view.
pub(crate) struct SoundClock<'a> {
    body: &'a Body,
    row: &'a mut ColdRow,
}

impl SoundClock<'_> {
    pub(crate) fn mob(&self) -> Option<(EntityId, u32)> {
        match self.body.kind {
            EntityKind::Mob { type_id } if self.body.alive => Some((self.body.id, type_id)),
            _ => None,
        }
    }

    pub(crate) fn crossed_step_sound(&mut self, travel: f32) -> bool {
        let distance = &mut self.row.step_sound_distance;
        *distance += travel;
        if *distance > 1.0 {
            *distance = distance.fract();
            true
        } else {
            false
        }
    }

    pub(crate) fn ambient_sound_due(&mut self, tick: u64, interval: u16) -> bool {
        let time = &mut self.row.ambient_sound_time;
        *time += 4;
        let Some(elapsed) = time.checked_sub(interval) else {
            return false;
        };
        // Mob.baseTick compares time past the cooldown with random.nextInt(1000).
        // Sample on a staggered four-tick cohort, scaling the chance to suit.
        let id = self.body.id;
        let mut random = crate::natural_spawn::Rng(tick.rotate_left(32) ^ u64::from(id.0 as u32));
        if random.below(1000) >= u64::from(elapsed) * 4 {
            return false;
        }
        *time = 0;
        true
    }
}

impl EntityStore {
    pub(crate) fn sound_suppressed(&self, slot: EntitySlot) -> bool {
        use mc_nbt::Tag;

        let opaque = &self.cold[slot.0 as usize].opaque_entity_fields;
        if opaque.is_empty() {
            return false;
        }
        let (_, Tag::Compound(fields)) =
            mc_nbt::read_named(&mut opaque.as_slice()).expect("validated retained entity fields")
        else {
            unreachable!("retained entity fields are compound")
        };
        fields.iter().any(|(name, value)| {
            name == "Silent" && matches!(value, Tag::Byte(value) if *value != 0)
        })
    }

    /// Serial movement writeback after the parallel entity step.
    /// Only air is a retained image key. Impulse and attack/pickup timers are
    /// transient or covered by full images, and none changes the wire view.
    pub(crate) fn set_motion_state(
        &mut self,
        slot: EntitySlot,
        horizontal_impulse: [f64; 2],
        air_supply: i32,
        pickup_delay: u32,
        attack_cooldown: u32,
    ) {
        let index = slot.0 as usize;
        let body = &self.bodies[index];
        if self.impulse[index] != horizontal_impulse
            || body.air_supply != air_supply
            || body.pickup_delay != pickup_delay
            || body.attack_cooldown != attack_cooldown
        {
            if body.air_supply != air_supply {
                let (body, _) = self.parts_mut(slot);
                body.air_supply = air_supply;
                body.pickup_delay = pickup_delay;
                body.attack_cooldown = attack_cooldown;
                self.impulse[index] = horizontal_impulse;
            } else {
                self.mark_motion_dirty(index);
                if self.bodies[index].pickup_delay != pickup_delay {
                    self.mark_changed(index);
                }
                self.bodies[index].pickup_delay = pickup_delay;
                self.bodies[index].attack_cooldown = attack_cooldown;
                self.impulse[index] = horizontal_impulse;
            }
        }
    }

    /// Serial movement writeback for one entity step: pos/vel/rotation/ground
    /// and motion state land together under a single wire/brain notification.
    /// Equivalent to `set_pos; set_vel; set_ground; set_rot; set_motion_state`
    /// (pickup delay always decrements): a chunk-crossing move still reindexes
    /// and lists the row for the journal, and only an air change takes
    /// `row_mut` custody. Returns the previous position.
    pub(crate) fn apply_motion_result(
        &mut self,
        slot: EntitySlot,
        result: &MotionResult,
    ) -> [f64; 3] {
        let index = slot.0 as usize;
        let old = self.pos[index];
        let mut wire = false;
        if old != result.pos {
            self.write_moved_pos(slot, old, result.pos);
            wire = true;
        }
        wire |= apply_pose(
            &mut self.vel[index],
            &mut self.rot[index],
            &mut self.ground[index],
            result,
        );
        let (air_changed, motion_changed) =
            apply_motion_state(&mut self.bodies, &mut self.impulse, index, result);
        if motion_changed {
            self.mark_motion_dirty(index);
            if air_changed {
                self.mark_touched(index);
            }
        }
        if motion_changed || wire {
            self.mark_changed(index);
        }
        if air_changed || wire {
            let body = &self.bodies[index];
            let resident = air_changed && self.cold[index].villager.is_some();
            self.entity_changed(body.id, resident, slot);
        }
        old
    }

    pub(crate) fn motion_range(&mut self) -> MotionRangeMut<'_> {
        MotionRangeMut {
            base: 0,
            captured: self.captured_tick,
            pos: &mut self.pos,
            vel: &mut self.vel,
            rot: &mut self.rot,
            ground: &mut self.ground,
            impulse: &mut self.impulse,
            bodies: &mut self.bodies,
            cold: &mut self.cold,
            flags: &self.flags,
            changed: &mut self.changed_tick,
            wire: &mut self.wire_marked,
            dirty: &mut self.dirty_flag,
        }
    }
}

fn apply_pose(
    vel: &mut [f64; 3],
    rot: &mut [f32; 3],
    ground: &mut bool,
    result: &MotionResult,
) -> bool {
    fn update<T: PartialEq>(old: &mut T, new: T) -> bool {
        if *old == new {
            return false;
        }
        *old = new;
        true
    }
    update(vel, result.vel)
        | update(rot, [result.yaw, result.pitch, result.head_yaw])
        | update(ground, result.ground)
}

/// Disjoint borrow of a dense interval, never of the store's global queues.
/// Changes to identity, liveness, membership and persisted cold fields require
/// the ordered owner, so neither mutable body nor row references escape.
pub(crate) struct MotionRangeMut<'a> {
    base: usize,
    captured: u64,
    pos: &'a mut [[f64; 3]],
    vel: &'a mut [[f64; 3]],
    rot: &'a mut [[f32; 3]],
    ground: &'a mut [bool],
    impulse: &'a mut [[f64; 2]],
    bodies: &'a mut [Body],
    cold: &'a mut [ColdRow],
    flags: &'a [u16],
    changed: &'a mut [u64],
    wire: &'a mut [bool],
    dirty: &'a mut [bool],
}

impl MotionRangeMut<'_> {
    pub(crate) fn split(self, cut: usize) -> (Self, Self) {
        let at = cut - self.base;
        let (left, right) = self.flags.split_at(at);
        macro_rules! split_columns {
            ($($field:ident),+) => {{
                $(let $field = self.$field.split_at_mut(at);)+
                (Self {base:self.base, captured:self.captured, flags:left, $($field:$field.0,)+},
                 Self {base:cut, captured:self.captured, flags:right, $($field:$field.1,)+})
            }};
        }
        split_columns!(
            pos, vel, rot, ground, impulse, bodies, cold, changed, wire, dirty
        )
    }

    pub(crate) fn read(&self, slot: EntitySlot) -> (&Body, &ColdRow, u16) {
        let i = slot.0 as usize - self.base;
        (&self.bodies[i], &self.cold[i], self.flags[i])
    }

    pub(crate) fn sound_clock(&mut self, slot: EntitySlot) -> SoundClock<'_> {
        let i = slot.0 as usize - self.base;
        SoundClock {
            body: &self.bodies[i],
            row: &mut self.cold[i],
        }
    }

    /// Only intra-chunk mob moves can bypass the shared indexes and journal.
    /// Refusal leaves all columns intact for the ordered owner.
    pub(crate) fn try_apply(
        &mut self,
        slot: EntitySlot,
        result: &MotionResult,
        marks: &mut MotionMarks,
    ) -> bool {
        let i = slot.0 as usize - self.base;
        let body = &self.bodies[i];
        if !body.alive
            || !matches!(body.kind, EntityKind::Mob { .. })
            || body.air_supply != result.air_supply
        {
            return false;
        }
        let moved = self.pos[i] != result.pos;
        if moved {
            if EntityStore::brain_chunk(self.pos[i]) != EntityStore::brain_chunk(result.pos) {
                return false;
            }
            self.pos[i] = result.pos;
        }
        let wire = moved
            | apply_pose(
                &mut self.vel[i],
                &mut self.rot[i],
                &mut self.ground[i],
                result,
            );
        let (_, motion) = apply_motion_state(self.bodies, self.impulse, i, result);
        if wire || motion {
            self.changed[i] = self.captured + 1;
        }
        if motion && !std::mem::replace(&mut self.dirty[i], true) {
            marks.dirty.push(self.bodies[i].id);
        }
        if wire {
            marks.revision += 1;
            if !std::mem::replace(&mut self.wire[i], true) {
                marks.wire.push((self.bodies[i].id, slot));
            }
        }
        true
    }
}

#[derive(Default, Clone, Copy)]
pub(crate) struct Cut {
    wire: u32,
    dirty: u32,
    revision: u64,
}

#[derive(Default)]
pub(crate) struct MotionMarks {
    wire: Vec<(EntityId, EntitySlot)>,
    dirty: Vec<EntityId>,
    revision: u64,
    published: Cut,
}

impl MotionMarks {
    pub(crate) fn clear(&mut self) {
        self.wire.clear();
        self.dirty.clear();
        self.revision = 0;
        self.published = Cut::default();
    }

    pub(crate) fn cut(&self) -> Cut {
        Cut {
            wire: self.wire.len() as u32,
            dirty: self.dirty.len() as u32,
            revision: self.revision,
        }
    }

    /// First marks of independent slots between two serial writes. Each wire
    /// change still advances the revision even if the slot was already marked.
    pub(crate) fn publish(&mut self, store: &mut EntityStore, end: Cut) {
        let from = std::mem::replace(&mut self.published, end);
        if end.wire != from.wire {
            store
                .wire_pending
                .extend_from_slice(&self.wire[from.wire as usize..end.wire as usize]);
        }
        if end.dirty != from.dirty {
            store
                .dirty_ids
                .extend_from_slice(&self.dirty[from.dirty as usize..end.dirty as usize]);
        }
        store.projection_revision = store
            .projection_revision
            .wrapping_add(end.revision - from.revision);
    }
}
