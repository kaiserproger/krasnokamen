//! The client owns the player's position. Server travel still has a vertical
//! velocity after collision, distinct from the body's explicit combat impulse.
use super::PlayerState;
use crate::effects::EffectId;
use mc_physics::{
    GRAVITY_BLOCKS_PER_SECOND_SQUARED, LIVING_JUMP_SPEED_BLOCKS_PER_SECOND, TICK_SECONDS,
};

#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub(crate) struct Travel {
    // Blocks/s. Unknown (e.g. a mid-air join) is not stationary.
    vertical: Option<f64>,
    // An admitted hit captures this step, not the next pose or surface.
    pending: Option<f64>,
}

impl Travel {
    pub(crate) fn mark_hit(&mut self) {
        self.pending = self.vertical;
    }

    pub(crate) fn take_pending(&mut self) -> Option<f64> {
        self.pending.take()
    }

    pub(crate) fn jump(&mut self, boost: f32) {
        self.vertical =
            Some(LIVING_JUMP_SPEED_BLOCKS_PER_SECOND + f64::from(0.1f32 * boost) / TICK_SECONDS);
    }
}

impl PlayerState {
    /// Consume the previous tracker update before integrating the next step.
    /// Never feed this prediction back into collision, fall distance or combat.
    pub(crate) fn tick_travel(
        &mut self,
        grounded: bool,
        riding: bool,
        impulse: bool,
    ) -> (Option<f64>, f64) {
        if self.awaiting_teleport.is_some() || self.vitals.is_dead() || impulse {
            self.travel = Travel::default();
            return (None, 0.0);
        }
        let pending = self.travel.take_pending();
        let vertical = if riding || self.fall_flying || self.creative_flying || self.spectator() {
            None
        } else if grounded {
            Some(0.0)
        } else {
            self.travel.vertical
        };
        self.travel.vertical = vertical.map(|vy| self.air_velocity(vy));
        (pending, vertical.map_or(0.0, |vy| vy * TICK_SECONDS))
    }

    pub(crate) fn stop_vertical_travel(&mut self) {
        self.travel.vertical = Some(self.air_velocity(0.0));
    }

    pub(crate) fn enter_fluid(&mut self, grounded_lava: bool) {
        // Ground collision cancels the previous fall. Lava then applies a
        // quarter of gravity without air drag. Don't invent a submerged fall.
        self.travel.vertical = (grounded_lava && self.travel.vertical.is_some())
            .then(|| -self.gravity(0.0) * TICK_SECONDS / 4.0);
    }

    fn gravity(&self, vy: f64) -> f64 {
        if vy <= 0.0 && self.active_effects.has(EffectId::SlowFalling) {
            4.0 // 0.01 blocks/tick²
        } else {
            GRAVITY_BLOCKS_PER_SECOND_SQUARED
        }
    }

    fn air_velocity(&self, vy: f64) -> f64 {
        let levitation = self.active_effects.level(EffectId::Levitation);
        let next = if levitation > 0.0 {
            vy + (f64::from(levitation) - vy) * 0.2
        } else {
            vy - self.gravity(vy) * TICK_SECONDS
        };
        // LivingEntity.travelInAir promotes the float drag after subtracting gravity.
        next * f64::from(mc_physics::AIR_DRAG as f32)
    }
}
