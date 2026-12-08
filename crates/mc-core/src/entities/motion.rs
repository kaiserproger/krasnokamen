//! Storage writeback for motion-only fields.
use super::{EntitySlot, EntityStore};

impl EntityStore {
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
}
