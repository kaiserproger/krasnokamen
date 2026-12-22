//! Storage writeback for motion-only fields.
use super::{Body, EntitySlot, EntityStore, MotionResult, tick_pickup_delay};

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
        body.air_supply = result.air_supply;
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

    pub(crate) fn crossed_step_sound(&mut self, slot: EntitySlot, travel: f32) -> bool {
        let distance = &mut self.cold[slot.0 as usize].step_sound_distance;
        *distance += travel;
        if *distance > 1.0 {
            *distance = distance.fract();
            true
        } else {
            false
        }
    }

    #[cfg(test)]
    pub(crate) fn ambient_sound_time(&self, slot: EntitySlot) -> u16 {
        self.cold[slot.0 as usize].ambient_sound_time
    }

    pub(crate) fn ambient_sound_due(&mut self, slot: EntitySlot, tick: u64, interval: u16) -> bool {
        let index = slot.0 as usize;
        let time = &mut self.cold[index].ambient_sound_time;
        *time += 4;
        let Some(elapsed) = time.checked_sub(interval) else {
            return false;
        };
        // Mob.baseTick compares time past the cooldown with random.nextInt(1000).
        // Sample on a staggered four-tick cohort, scaling the chance to suit.
        let id = self.bodies[index].id;
        let mut random = crate::natural_spawn::Rng(tick.rotate_left(32) ^ u64::from(id.0 as u32));
        if random.below(1000) >= u64::from(elapsed) * 4 {
            return false;
        }
        *time = 0;
        true
    }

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
        if self.vel[index] != result.vel {
            self.vel[index] = result.vel;
            wire = true;
        }
        let rot = [result.yaw, result.pitch, result.head_yaw];
        if self.rot[index] != rot {
            self.rot[index] = rot;
            wire = true;
        }
        if self.ground[index] != result.ground {
            self.ground[index] = result.ground;
            wire = true;
        }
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
}
