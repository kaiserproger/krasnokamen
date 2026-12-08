//! Underwater mob conversion on the tick owner. The conversion clock and the
//! equipment transfer share the existing entity checkpoint and tick journal.
use std::sync::Arc;

use mc_data::entity_data_value::EntityDataValue;
use mc_nbt::Tag;
use serde::{Deserialize, Serialize};

use crate::boundary::ChangeSet;
use crate::entities::{EntityKind, EntitySlot};
use crate::tick::TickState;

const CONVERTING_INDEX: u8 = 18;
const WATER_TICKS: i32 = 600;
const CONVERSION_TICKS: i32 = 300;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Drowning {
    pub(crate) in_water: i32,
    pub(crate) remaining: Option<i32>,
    /// Last observed eye immersion; anchors deterministic WAL clock projection.
    pub(crate) immersed: bool,
}

impl Drowning {
    pub(crate) fn advance(&mut self, elapsed: u64) {
        if !self.immersed {
            return;
        }
        let ticks = elapsed.min(i32::MAX as u64) as i32;
        if let Some(remaining) = &mut self.remaining {
            *remaining = remaining.saturating_sub(ticks).max(0);
        } else {
            self.in_water = self.in_water.saturating_add(ticks).min(WATER_TICKS);
        }
    }
}

/// Vanilla entity interchange preserves both clocks. A freshly created mob has
/// an initial in-water clock of zero; a mob that left the water resets to -1.
pub(crate) fn from_record(
    record: &mc_data::entity_nbt::VanillaEntity,
) -> Result<Option<Box<Drowning>>, crate::config::CoreError> {
    let mut value = Drowning::default();
    let mut water_seen = false;
    let mut conversion_seen = false;
    let mut immersion_seen = false;
    for (key, tag) in &record.extra_fields {
        match key.as_str() {
            "InWaterTime" => {
                if water_seen {
                    return Err(crate::config::CoreError::Storage(
                        "InWaterTime: duplicate field".into(),
                    ));
                }
                water_seen = true;
                let Tag::Int(ticks) = tag else {
                    return Err(crate::config::CoreError::Storage(
                        "InWaterTime: expected int".into(),
                    ));
                };
                value.in_water = *ticks;
            }
            "DrownedConversionTime" => {
                if conversion_seen {
                    return Err(crate::config::CoreError::Storage(
                        "DrownedConversionTime: duplicate field".into(),
                    ));
                }
                conversion_seen = true;
                let Tag::Int(ticks) = tag else {
                    return Err(crate::config::CoreError::Storage(
                        "DrownedConversionTime: expected int".into(),
                    ));
                };
                value.remaining = (*ticks != -1).then_some(*ticks);
            }
            "krasnokamen:DrowningImmersed" => {
                if immersion_seen {
                    return Err(crate::config::CoreError::Storage(
                        "krasnokamen:DrowningImmersed: duplicate field".into(),
                    ));
                }
                immersion_seen = true;
                value.immersed = match tag {
                    Tag::Byte(0) => false,
                    Tag::Byte(1) => true,
                    _ => {
                        return Err(crate::config::CoreError::Storage(
                            "krasnokamen:DrowningImmersed: expected boolean byte".into(),
                        ));
                    }
                };
            }
            _ => {}
        }
    }
    Ok((water_seen || conversion_seen || immersion_seen).then(|| Box::new(value)))
}

pub(crate) fn fields(value: &Drowning) -> [(String, Tag); 3] {
    [
        ("InWaterTime".into(), Tag::Int(value.in_water)),
        (
            "DrownedConversionTime".into(),
            Tag::Int(value.remaining.unwrap_or(-1)),
        ),
        (
            "krasnokamen:DrowningImmersed".into(),
            Tag::Byte(i8::from(value.immersed)),
        ),
    ]
}

pub(crate) fn sync_appearance(row: &mut crate::entities::ColdRow) {
    let converting = row
        .entity_life
        .drowning
        .as_ref()
        .is_some_and(|value| value.remaining.is_some());
    let appearance = Arc::make_mut(&mut row.appearance);
    let value = EntityDataValue::Boolean(converting);
    if let Some((_, entry)) = appearance
        .extra
        .iter_mut()
        .find(|(index, _)| *index == CONVERTING_INDEX)
    {
        *entry = value;
    } else if converting {
        appearance.extra.push((CONVERTING_INDEX, value));
    }
}

/// Advance all active capable mobs, including those whose AI cadence is thinned.
/// The selected slot list is processed in reverse: a conversion spawns its new
/// row last, then swap-removes the old row, so no unvisited slot moves.
pub(crate) fn tick(state: &mut TickState, changes: &mut ChangeSet) {
    let mut slots = std::mem::take(&mut state.serial_entity_slots);
    state.entities.mob_slots_matching_into(
        |kind| {
            state
                .registry
                .blueprint(kind)
                .is_some_and(|b| b.capabilities.drowns_to.is_some())
        },
        &mut slots,
    );
    for &slot in slots.iter().rev() {
        let body = state.entities.body(slot);
        let row = state.entities.row(slot);
        let EntityKind::Mob { type_id } = body.kind else {
            continue;
        };
        let Some(target) = state
            .registry
            .blueprint(type_id)
            .and_then(|b| b.capabilities.drowns_to)
        else {
            continue;
        };
        let pos = state.entities.pos(slot);
        if !body.alive
            || row.controls.no_ai
            || !state.world.is_active(
                (pos[0].floor() as i32).div_euclid(16),
                (pos[2].floor() as i32).div_euclid(16),
            )
        {
            continue;
        }
        let id = body.id;
        let eye = crate::contact_hazards::eye_height(body.kind, row.appearance.pose, body.height);
        let immersed = crate::fluids::water_at_point(state, [pos[0], pos[1] + eye, pos[2]]);
        let old = row
            .entity_life
            .drowning
            .as_deref()
            .copied()
            .unwrap_or_default();
        let mut next = old;
        next.immersed = immersed;
        let mut convert = false;
        if immersed {
            if let Some(remaining) = next.remaining {
                if remaining <= 0 {
                    convert = true;
                } else {
                    next.remaining = Some(remaining - 1);
                }
            } else {
                next.in_water = next.in_water.saturating_add(1);
                if next.in_water >= WATER_TICKS {
                    next.remaining = Some(CONVERSION_TICKS);
                }
            }
        } else {
            next.in_water = -1;
            next.remaining = None;
        }
        if convert {
            convert_entity(state, changes, slot, target);
            continue;
        }
        if next != old || row.entity_life.drowning.is_none() {
            let appearance_changed = next.remaining.is_some() != old.remaining.is_some();
            let clock_changed = next.immersed != old.immersed
                || appearance_changed
                || row.entity_life.drowning.is_none();
            let row = state.entities.row_mut(slot);
            crate::entities::set_boxed(&mut row.entity_life.drowning, next);
            if appearance_changed {
                sync_appearance(row);
            }
            if clock_changed {
                state.appearance_changed.push(id);
            }
        }
    }
    slots.clear();
    state.serial_entity_slots = slots;
}

/// Replace, rather than retype, the entity: vanilla allocates a new identity,
/// heals to the target's default health, and transfers equipped stacks once.
fn convert_entity(state: &mut TickState, changes: &mut ChangeSet, slot: EntitySlot, target: u32) {
    let body = state.entities.body(slot);
    let old_id = body.id;
    let faction = body.faction;
    let pos = state.entities.pos(slot);
    let velocity = state.entities.vel(slot);
    let [yaw, pitch, _] = state.entities.rot(slot);
    let ground = state.entities.ground(slot);
    let row = state.entities.row(slot);
    let old_uuid = row.uuid;
    let controls = row.controls;
    let persistent = row.persistent;
    let effects = row.active_effects.clone();
    let appearance = Arc::clone(&row.appearance);
    let mut life = row.entity_life.clone();
    let pickup = row.loot.can_pick_up_loot;
    let chances = row.loot.drop_chances;
    let player_credit = row.loot.player_credit.clone();
    let body_armor = row.loot.body_armor.clone();
    let saddle = row.loot.saddle.clone();
    let extra_chances = row.loot.extra_drop_chances;
    let last_player_hit = row.last_player_hit;
    let opaque = row.opaque_entity_fields.clone();
    let vehicle = life.mount.vehicle.or_else(|| {
        state.entities.rider_slots().find_map(|vehicle| {
            state
                .entities
                .row(vehicle)
                .entity_life
                .mount
                .riders
                .contains(&old_uuid)
                .then_some(state.entities.body(vehicle).id)
        })
    });
    life.drowning = None;
    let health = state
        .registry
        .blueprint(target)
        .expect("registered conversion target")
        .params
        .max_health;
    let new_id = state.spawn_mob(target, pos, health);
    let new_slot = state
        .entities
        .slot_of(new_id)
        .expect("spawned conversion target");
    let new_uuid = state.entities.row(new_slot).uuid;
    state.entities.set_vel(new_slot, velocity);
    state.entities.set_rot(new_slot, yaw, pitch);
    state.entities.set_ground(new_slot, ground);
    state.entities.body_mut(new_slot).faction = faction;
    if appearance.baby {
        let half_width = state.entities.body(new_slot).half_width * 0.5;
        state.entities.set_half_width(new_slot, half_width);
        state.entities.body_mut(new_slot).height *= 0.5;
    }
    {
        let next = state.entities.row_mut(new_slot);
        next.controls = controls;
        next.persistent = persistent;
        next.active_effects = effects;
        next.loot.can_pick_up_loot = pickup;
        next.loot.drop_chances = chances;
        next.loot.player_credit = player_credit;
        next.loot.body_armor = body_armor;
        next.loot.saddle = saddle;
        next.loot.extra_drop_chances = extra_chances;
        next.last_player_hit = last_player_hit;
        next.opaque_entity_fields = opaque;
        next.appearance = appearance;
        let image = Arc::make_mut(&mut next.appearance);
        image.health = health;
        image.extra.retain(|(index, _)| *index != CONVERTING_INDEX);
    }
    state.entities.set_entity_life(new_slot, life);
    crate::entity_loot::restore(state, new_slot);
    if let Some(vehicle) = vehicle.and_then(|id| state.entities.slot_of(id)) {
        let mut riders = state.entities.row(vehicle).entity_life.mount.riders.clone();
        if let Some(rider) = riders.iter_mut().find(|rider| **rider == old_uuid) {
            *rider = new_uuid;
            state.entities.set_riders(vehicle, riders);
            crate::mounts::sync_rider(state, vehicle);
        }
    }
    if !state
        .entities
        .row(new_slot)
        .entity_life
        .mount
        .riders
        .is_empty()
    {
        crate::mounts::sync_rider(state, new_slot);
    }
    state.remove_entity(slot);
    changes.entities_removed.push(old_id);
    changes.entities_spawned.push(new_id);
    state.appearance_changed.push(new_id);
    let successor = state
        .entities
        .slot_of(new_id)
        .expect("conversion successor");
    let opaque = &state.entities.row(successor).opaque_entity_fields;
    let silent = if opaque.is_empty() {
        false
    } else {
        let (_, Tag::Compound(fields)) =
            mc_nbt::read_named(&mut opaque.as_slice()).expect("validated retained entity fields")
        else {
            unreachable!("retained entity fields are compound")
        };
        fields.iter().any(|(name, value)| {
            name == "Silent" && matches!(value, Tag::Byte(value) if *value != 0)
        })
    };
    if !silent {
        let event = if state
            .registry
            .blueprint(target)
            .is_some_and(|b| b.capabilities.drowns_to.is_some())
        {
            1041
        } else {
            1040
        };
        crate::projectiles::payloads::level_event(state, pos, event, 0);
    }
}

#[cfg(test)]
#[path = "entity_life_drowning_tests.rs"]
mod tests;
