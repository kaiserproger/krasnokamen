//! Ownership, hitch transfer and one live seat for the native carriages:wagon.
//! Only its Interaction hitbox is a vanilla type. The body, freight and motion
//! belong to one vehicle; neither the model nor a second vehicle owns custody.
mod drawbar;

use crate::boundary::PlayerChange;
use crate::entities::{EntityKind, EntitySlot};
use crate::leash::Holder;
use crate::registry::CoreRegistry;
use crate::tick::TickState;
use mc_data::entity_data_value::EntityDataValue;
use mc_data::{Identifier, ItemStack};
use mc_domain::EntityId;
use std::sync::{Arc, LazyLock};
use uuid::Uuid;

pub(super) use drawbar::can_place;
pub(crate) use drawbar::{permits_move, step};
pub(crate) const WAGON: &str = "carriages:wagon";
const PAPER: &str = "minecraft:paper";
const HARNESS: &str = "carriages:harness";
const STICK: &str = "minecraft:stick";
const FLOOR: f64 = 0.7;
const DRAFT_NEEDED: &str =
    "Lead one tame adult saddled horse, donkey or mule in front of the wagon.";

// Reserve the first ordinal outside the guest space. Do not renumber the
// keys already in native worlds, or charge a guest one of its 64 definitions.
const _: () = assert!(mc_blueprint::limits::MAX_CUSTOM_BLUEPRINTS <= 64);
pub(crate) static TYPE_ID: LazyLock<u32> = LazyLock::new(|| {
    let wire = mc_data::entity_types::entity_type_contract_26_1_2_by_name("minecraft:interaction")
        .expect("stock interaction type")
        .protocol_id;
    mc_blueprint::CUSTOM_TYPE_FLAG | (64 << 16) | wire
});

pub(crate) fn admit(registry: &mut CoreRegistry) -> Result<(), crate::CoreError> {
    let id = Identifier::parse(WAGON).expect("wagon id");
    if registry.item_facts.custom(&id).is_none() {
        return Ok(());
    }
    for (model, carrier) in [(WAGON, PAPER), (HARNESS, STICK)] {
        if registry
            .item_facts
            .custom_for_carrier(model, carrier)
            .is_none()
        {
            return Err(crate::CoreError::Registry(format!(
                "{WAGON} requires registered {model} on {carrier}"
            )));
        }
    }
    if registry.entity_type_id(WAGON).is_some() {
        return Err(crate::CoreError::Registry(format!(
            "duplicate native vehicle {WAGON}"
        )));
    }
    registry.install_blueprint(super::blueprint(
        WAGON,
        *TYPE_ID,
        drawbar::HALF_WIDTH,
        drawbar::HEIGHT,
    ));
    Ok(())
}

pub(super) fn metadata(state: &mut TickState, slot: EntitySlot) {
    // Derived after spawn and both recovery routes, never a second saved flag.
    let (body, row) = state.entities.parts_mut(slot);
    let appearance = Arc::make_mut(&mut row.appearance);
    appearance.wagon = true;
    appearance.extra = vec![
        (
            8,
            EntityDataValue::Float((2.0 * drawbar::HALF_WIDTH) as f32),
        ),
        (9, EntityDataValue::Float(drawbar::HEIGHT as f32)),
        (10, EntityDataValue::Boolean(true)),
    ];
    state.appearance_changed.push(body.id);
}

pub(super) fn placement(state: &TickState, held: &ItemStack) -> bool {
    state
        .registry
        .item_facts
        .custom_for_stack(held, &state.registry.items)
        .is_some_and(|item| item.id.as_str() == WAGON && item.carrier.as_str() == PAPER)
        && state.registry.blueprint(*TYPE_ID).is_some()
}

pub(crate) fn handles(state: &TickState, name: &str, held: &ItemStack) -> bool {
    name == WAGON
        && !held.is_empty()
        && state
            .registry
            .item_facts
            .custom_for_stack(held, &state.registry.items)
            .is_some_and(|item| item.id.as_str() == HARNESS && item.carrier.as_str() == STICK)
}

pub(crate) fn owned(state: &TickState, actor: EntityId, wagon: EntitySlot) -> bool {
    let Some(actor) = state.entities.slot_of(actor) else {
        return false;
    };
    state
        .entities
        .row(wagon)
        .entity_life
        .vehicle
        .as_ref()
        .and_then(|v| v.wagon_owner)
        == Some(state.entities.row(actor).uuid)
}

pub(crate) fn can_break(
    state: &TickState,
    wagon: EntitySlot,
    source: Option<crate::intent::DamageSource>,
) -> bool {
    use crate::intent::DamageSource;
    let life = &state.entities.row(wagon).entity_life;
    life.leash.is_none()
        && life.mount.riders.is_empty()
        && matches!(source, Some(DamageSource::Melee { attacker, .. } | DamageSource::Mace { attacker, .. })
            if owned(state, attacker, wagon))
}

pub(super) fn equine(name: &str) -> bool {
    matches!(
        name,
        "minecraft:horse" | "minecraft:donkey" | "minecraft:mule"
    )
}

pub(super) fn draft(state: &TickState, wagon: EntitySlot) -> Option<EntitySlot> {
    let Holder::Entity(uuid) = state.entities.row(wagon).entity_life.leash.as_ref()? else {
        return None;
    };
    state.entities.slot_of_uuid(*uuid)
}

// The wagon's saved UUIDs are authoritative even on the first command after
// recovery, before a living animal has had its reverse link rebuilt.
fn claim(state: &TickState, animal: EntitySlot) -> Option<(EntitySlot, bool)> {
    let uuid = state.entities.row(animal).uuid;
    state.entities.mob_slots(*TYPE_ID).find_map(|wagon| {
        if !state.entities.body(wagon).alive {
            return None;
        }
        let life = &state.entities.row(wagon).entity_life;
        let draft = life.leash == Some(Holder::Entity(uuid));
        (draft || life.mount.riders.contains(&uuid)).then_some((wagon, draft))
    })
}

pub(crate) fn wagon_for(state: &TickState, animal: EntitySlot) -> Option<EntitySlot> {
    claim(state, animal).and_then(|(wagon, draft)| draft.then_some(wagon))
}

pub(super) fn valid_animal(
    registry: &CoreRegistry,
    type_id: u32,
    life: &crate::entity_life::EntityLifeState,
    owner: Uuid,
    draft: bool,
) -> bool {
    let eligible = if draft {
        registry.entity_type_name(type_id).is_some_and(equine)
            && life.tamed
            && life.child_ticks == 0
            && life.mount.riders.iter().all(|driver| *driver == owner)
    } else {
        livestock(registry, type_id) && life.mount.riders.is_empty()
    };
    eligible
        && life.leash.is_none()
        && life
            .taming
            .owner
            .is_none_or(|animal_owner| animal_owner == owner)
}

pub(crate) fn permits_edit(
    state: &TickState,
    animal: EntitySlot,
    next: &crate::entity_life::EntityLifeState,
) -> bool {
    let Some((wagon, draft)) = claim(state, animal) else {
        return true;
    };
    let EntityKind::Mob { type_id } = state.entities.body(animal).kind else {
        return false;
    };
    state
        .entities
        .row(wagon)
        .entity_life
        .vehicle
        .as_ref()
        .and_then(|v| v.wagon_owner)
        .is_some_and(|owner| valid_animal(&state.registry, type_id, next, owner, draft))
}

/// Commands can kill after the mount tick or while simulation is frozen.
/// Release the wagon in that same transaction, not on its next movement.
pub(crate) fn release_animal(state: &mut TickState, animal: EntitySlot) {
    let Some((wagon, draft)) = claim(state, animal) else {
        return;
    };
    state
        .journal_scan
        .release_carriage_animal(state.entities.body(animal).id);
    if draft {
        crate::leash::detach(state, wagon);
    } else {
        crate::mounts::clear_rider(state, wagon, state.entities.row(animal).uuid);
    }
}

pub(crate) fn permits_interaction(
    state: &TickState,
    actor: EntityId,
    target: EntitySlot,
    item: &str,
) -> bool {
    claim(state, target).is_none_or(|(wagon, draft)| {
        draft && item != "minecraft:lead" && owned(state, actor, wagon)
    })
}

/// The persisted seat belongs to the wagon. Its passenger may appear later
/// in the checkpoint, so bind only after the full dimension is present.
pub(crate) fn restore_seats(state: &mut TickState) {
    let mut slots = std::mem::take(&mut state.serial_entity_slots);
    slots.extend(state.entities.mob_slots(*TYPE_ID));
    for wagon in slots.drain(..) {
        sync_seat(state, wagon);
    }
    state.serial_entity_slots = slots;
}

/// The seat is a retained mount relation for simulation and recovery, but
/// Interaction has no client-side seat. Publish the animal's real transform
/// instead of asking Java to remount it at a vanilla attachment offset.
pub(crate) fn sync_seat(state: &mut TickState, wagon: EntitySlot) {
    let Some(rider) = crate::mounts::rider(state, wagon) else {
        return;
    };
    let id = state.entities.body(rider).id;
    let vehicle = state.entities.body(wagon).id;
    let row = state.entities.row(rider);
    if row.entity_life.mount.vehicle != Some(vehicle)
        || !row.appearance.wagon_passenger
        || row.controls.fall_distance != 0.0
    {
        let row = state.entities.row_mut(rider);
        Arc::make_mut(&mut row.appearance).wagon_passenger = true;
        row.entity_life.mount.vehicle = Some(vehicle);
        row.controls.fall_distance = 0.0;
        state.appearance_changed.push(id);
    }
    let [x, y, z] = state.entities.pos(wagon);
    state.entities.set_pos(rider, [x, y + FLOOR, z]);
    state.entities.set_vel(rider, [0.0; 3]);
    state.entities.set_ground(rider, true);
    state.journal_scan.track_carriage_animal(id);
}

/// MountInteract validates the captured hand and serializes lead transfers.
pub(crate) fn apply(
    state: &mut TickState,
    actor: EntityId,
    uuid: Uuid,
    wagon: EntitySlot,
    secondary: bool,
) {
    let connection = state.players[&actor].connection;
    let message = operate(state, actor, uuid, wagon, secondary);
    state.push_player(
        connection,
        PlayerChange::Chat {
            message: message.into(),
        },
    );
}

fn allowed(state: &TickState, actor: EntityId, uuid: Uuid, animal: EntitySlot) -> bool {
    let body = state.entities.body(animal);
    let row = state.entities.row(animal);
    body.alive
        && row.health > 0.0
        && !state.entity_session_locked(body.id)
        && row
            .entity_life
            .taming
            .owner
            .is_none_or(|owner| owner == uuid)
        && crate::plugin_player::allows_entity(state, actor, body.id)
}

pub(super) fn livestock(registry: &CoreRegistry, type_id: u32) -> bool {
    registry.blueprint(type_id).is_some_and(|blueprint| {
        blueprint.category == mc_data::entity_types::MobCategory::Creature
            && blueprint.capabilities.leashable
            && blueprint.capabilities.riding == mc_blueprint::RidingProfile::None
            && blueprint.half_width <= drawbar::HALF_WIDTH
    })
}

fn single_led(
    state: &TickState,
    uuid: Uuid,
    wagon: EntitySlot,
    hitched: bool,
) -> Result<EntitySlot, &'static str> {
    let at = state.entities.pos(wagon);
    let mut led = state.entities.leashed_slots().filter(|&slot| {
        state.entities.row(slot).entity_life.leash == Some(Holder::Entity(uuid))
            && state
                .entities
                .pos(slot)
                .into_iter()
                .zip(at)
                .map(|(x, y)| (x - y).powi(2))
                .sum::<f64>()
                <= 16.0
    });
    let animal = led.next().ok_or(if hitched {
        "Lead one animal beside the wagon to board it."
    } else {
        DRAFT_NEEDED
    })?;
    if led.next().is_some() {
        return Err("Bring only one led animal beside the wagon.");
    }
    Ok(animal)
}

fn operate(
    state: &mut TickState,
    actor: EntityId,
    uuid: Uuid,
    wagon: EntitySlot,
    secondary: bool,
) -> &'static str {
    if !owned(state, actor, wagon) {
        return "Only the wagon owner can operate it.";
    }
    if crate::mounts::vehicle(state, actor).is_some() {
        return "Dismount before handling the wagon.";
    }
    let pulling = draft(state, wagon);
    if let Some(rider) = crate::mounts::rider(state, wagon) {
        if !secondary || !allowed(state, actor, uuid, rider) {
            return "This wagon's seat is occupied.";
        }
        // A broken hitch must never strand livestock. Select the real exit
        // before clearing either side of the claim; do not use player geometry.
        let Some(exit) = drawbar::landing(state, actor, wagon, rider) else {
            return "No clear, supported space to unload beside the wagon.";
        };
        let passenger = state.entities.row(rider).uuid;
        crate::mounts::clear_rider(state, wagon, passenger);
        state.entities.set_pos(rider, exit);
        state.entities.set_ground(rider, true);
        state.entities.set_vel(rider, [0.0; 3]);
        let id = state.entities.body(rider).id;
        state.journal_scan.release_carriage_animal(id);
        state.appearance_changed.push(id);
        return "Passenger unloaded.";
    }
    if pulling.is_some_and(|animal| !allowed(state, actor, uuid, animal)) {
        return "You cannot handle this draft animal.";
    }
    if secondary {
        let Some(animal) = pulling else {
            return "This wagon is not hitched.";
        };
        state
            .journal_scan
            .release_carriage_animal(state.entities.body(animal).id);
        crate::leash::detach(state, wagon);
        return "Wagon unhitched. Pick up the lead.";
    }
    let animal = match single_led(state, uuid, wagon, pulling.is_some()) {
        Ok(animal) => animal,
        Err(message) => return message,
    };
    let row = state.entities.row(animal);
    let animal_uuid = row.uuid;
    if !allowed(state, actor, uuid, animal)
        || !row.entity_life.mount.riders.is_empty()
        || state.entities.rider_slots().any(|slot| {
            state
                .entities
                .row(slot)
                .entity_life
                .mount
                .riders
                .contains(&animal_uuid)
        })
        || state.entities.leashed_slots().any(|slot| {
            state.entities.row(slot).entity_life.leash == Some(Holder::Entity(animal_uuid))
        })
    {
        return "That animal is unavailable or already in use.";
    }
    if pulling.is_none() {
        if state.entities.row(wagon).entity_life.leash.is_some()
            || !equine(crate::mounts::name(state, animal))
            || !row.entity_life.tamed
            || !crate::entity_life::adult(row)
            || row.loot.saddle.is_none()
            || !drawbar::within_hitch(state, wagon, animal, state.entities.pos(animal))
        {
            return DRAFT_NEEDED;
        }
        state.entities.set_leash(animal, None);
        Arc::make_mut(&mut state.entities.row_mut(animal).appearance).leash_holder = None;
        state
            .appearance_changed
            .push(state.entities.body(animal).id);
        state
            .entities
            .set_leash(wagon, Some(Holder::Entity(animal_uuid)));
        state.appearance_changed.push(state.entities.body(wagon).id);
        state
            .journal_scan
            .track_carriage_animal(state.entities.body(animal).id);
        return "Wagon hitched. Mount the draft animal to drive.";
    }
    if !matches!(state.entities.body(animal).kind, EntityKind::Mob { type_id } if livestock(&state.registry, type_id))
    {
        return "Lead non-rideable livestock such as a cow, sheep or chicken.";
    }
    if !drawbar::can_board(state, wagon, animal) {
        return "Not enough space for that passenger.";
    }
    crate::leash::detach(state, animal);
    state.entities.set_riders(wagon, vec![animal_uuid]);
    state.appearance_changed.push(state.entities.body(wagon).id);
    sync_seat(state, wagon);
    "Passenger aboard. Sneak-use the harness to unload."
}
