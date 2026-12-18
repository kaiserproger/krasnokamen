//! Horse.finalizeSpawn (26.3). Only natural admission rolls a herd; the
//! checkpoint and WAL already own the packed Variant and attribute bases.
use super::{EntityDataValue, EntitySlot, TickState};
use crate::natural_spawn::Rng;
use std::sync::Arc;

/// AbstractHorse flags are at 18. Horse adds one INT accessor.
pub(crate) const VARIANT: u8 = 19;
pub(crate) const DEFAULT_JUMP: f64 = 0.7;

pub(crate) struct Herd {
    coat: i32,
    first: bool,
}

impl Herd {
    pub(crate) fn new(rng: &mut Rng) -> Self {
        Self {
            coat: rng.below(7) as i32,
            first: true,
        }
    }

    pub(crate) fn admit(&mut self, state: &mut TickState, slot: EntitySlot, rng: &mut Rng) {
        let variant = self.coat | ((rng.below(5) as i32) << 8);
        let health = (15 + rng.below(8) + rng.below(9)) as f32;
        // AbstractHorse widens the two float constants before the double rolls.
        let speed =
            (f64::from(0.45_f32) + rng.unit() * 0.3 + rng.unit() * 0.3 + rng.unit() * 0.3) * 0.25;
        let jump = f64::from(0.4_f32) + rng.unit() * 0.2 + rng.unit() * 0.2 + rng.unit() * 0.2;
        let row = state.entities.row_mut(slot);
        super::set_base(&mut row.loot, "max_health", f64::from(health));
        super::set_base(&mut row.loot, "movement_speed", speed);
        super::set_base(&mut row.loot, "jump_strength", jump);
        row.health = health;
        let appearance = Arc::make_mut(&mut row.appearance);
        appearance.health = health;
        appearance
            .extra
            .push((VARIANT, EntityDataValue::VarInt(variant)));
        super::restore(state, slot);
        // HorseGroupData calls AgeableMobGroupData(true), not the generic
        // AbstractHorse null-group fallback. Only later members can be foals.
        if !self.first && (rng.next() >> 40) as f32 / (1_u32 << 24) as f32 <= 0.05 {
            let id = state.entities.body(slot).id;
            crate::entity_life::make_child(state, id);
        }
        self.first = false;
    }
}
