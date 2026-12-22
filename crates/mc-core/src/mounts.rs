//! Native mount admission, exact-stack equipment transactions and rider motion.
use crate::boundary::{ChangeSet, PlayerChange};
use crate::entities::{EntityKind, EntitySlot};
use crate::intent::{Footprint, Intent, IntentKind, InvClaim};
use crate::tick::TickState;
use mc_data::ItemStack;
use mc_data::entity_attachments_26_3::attachments;
use mc_domain::{ConnectionId, EntityId, Hand};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use uuid::Uuid;
pub(crate) mod menus;
pub(crate) mod persistence;

/// Seats `sync_rider` and the persisted rider list can hold.
pub(crate) const MAX_PASSENGERS: usize = 4;
/// `Camel.DASH`: AbstractHorse flags are 18, the camel's own accessors follow (local javap).
const CAMEL_DASH_INDEX: u8 = 19;
pub(crate) const SKELETON_HORSE_ID: &str = "minecraft:skeleton_horse";

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ChestKind {
    Equine,
    Llama,
}

pub(crate) fn chest_kind(name: &str) -> Option<ChestKind> {
    match name {
        "minecraft:donkey" | "minecraft:mule" => Some(ChestKind::Equine),
        "minecraft:llama" | "minecraft:trader_llama" => Some(ChestKind::Llama),
        _ => None,
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
// An old image's scalar `rider` must fail the load, not default to no rider.
#[serde(default, deny_unknown_fields)]
pub struct MountState {
    pub riders: Vec<Uuid>,
    #[serde(skip)]
    pub input: u8,
    /// AbstractBoat.canAddPassenger reads the last baseTick sample, not the rider's eyes.
    #[serde(skip)]
    pub(crate) boat_eye_in_water: bool,
    /// Reverse link is restart-local; the retained vehicle owns its rider UUID.
    #[serde(skip)]
    pub vehicle: Option<EntityId>,
    pub cargo: Vec<ItemStack>,
    pub chested: bool,
    /// Llama cargo width; zero uses the ordinary one-column minimum.
    pub strength: u8,
    /// Vanilla Camel dash cooldown, in ticks.
    pub dash_cooldown: u8,
}
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    Taming(crate::taming::Action),
    Leash(crate::leash::Action),
    Carriage,
    Saddle,
    Armor,
    Repair,
    Strip,
    Unsaddle,
    Ride,
    Dismount,
    Inventory,
    Chest,
}
#[derive(Debug, Clone, PartialEq)]
pub struct Plan {
    pub target: EntityId,
    pub slot: usize,
    pub held: ItemStack,
    pub secondary: bool,
    pub action: Action,
}
pub(crate) fn type_id(body: &crate::entities::Body) -> Option<u32> {
    match body.kind {
        EntityKind::Mob { type_id } => Some(type_id),
        _ => None,
    }
}
pub(crate) fn name(state: &TickState, slot: EntitySlot) -> &'static str {
    type_id(state.entities.body(slot))
        .and_then(mc_data::entity_types::entity_type_contract_26_1_2_by_protocol_id)
        .map_or("", |contract| contract.name)
}
/// Stock `Camel.isTamed()` returns true unconditionally and its
/// `openCustomInventoryScreen` has no tame or rider fence (local javap), so a
/// fresh camel is inventory-tamed without carrying a persisted Tame flag.
pub(crate) fn inventory_tamed(state: &TickState, slot: EntitySlot) -> bool {
    state.entities.row(slot).entity_life.tamed || name(state, slot) == "minecraft:camel"
}
fn capabilities(state: &TickState, slot: EntitySlot) -> mc_blueprint::Capabilities {
    type_id(state.entities.body(slot))
        .and_then(|key| state.registry.blueprint(key))
        .map(|blueprint| blueprint.capabilities)
        .unwrap_or_default()
}
pub(crate) fn vehicle(state: &TickState, actor: EntityId) -> Option<EntitySlot> {
    let actor = state.entities.row(state.entities.slot_of(actor)?);
    let slot = state
        .entities
        .slot_of_any(actor.entity_life.mount.vehicle?)?;
    state
        .entities
        .row(slot)
        .entity_life
        .mount
        .riders
        .contains(&actor.uuid)
        .then_some(slot)
}
pub(crate) fn join(state: &mut TickState, actor: EntityId) {
    let Some(actor_slot) = state.entities.slot_of(actor) else {
        return;
    };
    let uuid = state.entities.row(actor_slot).uuid;
    let vehicle = state.entities.rider_slots().find(|slot| {
        state
            .entities
            .row(*slot)
            .entity_life
            .mount
            .riders
            .contains(&uuid)
    });
    if let Some(vehicle) = vehicle {
        sync_rider(state, vehicle);
    }
}
/// The sole gameplay occupancy rule. Durable claims without a live body are
/// recovery metadata, for players and mobs alike, never occupied seats.
pub(crate) fn live_riders<'a>(
    entities: &'a crate::entities::EntityStore,
    mount: &'a MountState,
) -> impl Iterator<Item = EntitySlot> + 'a {
    mount
        .riders
        .iter()
        .filter_map(|uuid| entities.slot_of_uuid(*uuid))
}

pub(crate) fn occupied(entities: &crate::entities::EntityStore, mount: &MountState) -> bool {
    if mount.riders.is_empty() {
        return false;
    }
    live_riders(entities, mount).next().is_some()
}

pub(crate) fn rider(state: &TickState, slot: EntitySlot) -> Option<EntitySlot> {
    live_riders(&state.entities, &state.entities.row(slot).entity_life.mount).next()
}
pub(crate) fn vehicle_input(state: &TickState, slot: EntitySlot) -> u8 {
    rider(state, slot).map_or(0, |r| state.entities.row(r).entity_life.mount.input)
}
pub(crate) fn input(state: &mut TickState, actor: EntityId, flags: u8) {
    let Some(actor_slot) = state.entities.slot_of(actor) else {
        return;
    };
    let previous = state.entities.row(actor_slot).entity_life.mount.input;
    let Some(slot) = vehicle(state, actor) else {
        return;
    };
    state.entities.row_mut(actor_slot).entity_life.mount.input = flags;
    if flags & 16 == 0 || previous & 16 != 0 {
        return;
    }
    dash(state, actor, slot, 90);
}

pub(crate) fn riding_jump(state: &mut TickState, connection: ConnectionId, power: i32) {
    let Some(actor) = state.connections.entity_of(connection) else {
        return;
    };
    let Some(slot) = vehicle(state, actor) else {
        return;
    };
    dash(state, actor, slot, power);
}

fn dash(state: &mut TickState, actor: EntityId, slot: EntitySlot, power: i32) {
    if power <= 0
        || name(state, slot) != "minecraft:camel"
        || !controllable(state, slot, actor)
        || rider(state, slot).is_none_or(|r| state.entities.body(r).id != actor)
        || !state.entities.ground(slot)
        || state.entities.row(slot).entity_life.mount.dash_cooldown != 0
    {
        return;
    }
    state.entities.row_mut(slot).entity_life.mount.dash_cooldown = 55;
    crate::special_mobs::metadata(
        state,
        slot,
        CAMEL_DASH_INDEX,
        mc_data::entity_data_value::EntityDataValue::Boolean(true),
    );
    let yaw = f64::from(state.entities.rot(slot)[0]).to_radians();
    let charge = if power >= 90 {
        1.0
    } else {
        0.4 + 0.4 * f64::from(power) / 90.0
    };
    // Camel.executeRidersJump uses blocks/tick; native motion uses blocks/second.
    let power = f64::from(state.entities.row(slot).speed) / 10.0 * 22.2222
        / mc_physics::TICK_SECONDS
        * charge;
    state.entities.set_horizontal_impulse(
        slot,
        [
            -f64::from(mc_physics::mth::sin(yaw)) * power,
            f64::from(mc_physics::mth::cos(yaw)) * power,
        ],
    );
    let mut velocity = state.entities.vel(slot);
    velocity[1] += 0.6 / mc_physics::TICK_SECONDS * charge;
    state.entities.set_vel(slot, velocity);
    state.entities.set_ground(slot, false);
}

/// Admission, checkpoint loading and replay share the same supported seat layouts.
pub(crate) fn seat_capacity(type_id: u32) -> usize {
    mc_data::entity_types::entity_type_contract_26_1_2_by_protocol_id(type_id).map_or(1, |kind| {
        if kind.behavior.physical_simulation == mc_data::entity_types::PhysicalSimulationClass::Boat
            || matches!(kind.name, "minecraft:camel" | "minecraft:happy_ghast")
        {
            usize::from(kind.behavior.vehicle_passenger.max_passengers).min(MAX_PASSENGERS)
        } else {
            1
        }
    })
}

fn passenger_limit(state: &TickState, slot: EntitySlot) -> usize {
    type_id(state.entities.body(slot)).map_or(1, seat_capacity)
}

fn action(
    state: &TickState,
    actor: EntityId,
    target: EntitySlot,
    held: &ItemStack,
    secondary: bool,
) -> Option<Action> {
    use mc_blueprint::RidingProfile;
    let body = state.entities.body(target);
    let row = state.entities.row(target);
    if !body.alive {
        return None;
    }
    let uuid = state.entities.row(state.entities.slot_of(actor)?).uuid;
    let kind = name(state, target);
    if crate::vehicles::name(state, target)
        .is_some_and(|name| crate::vehicles::carriage::handles(state, name, held))
    {
        return crate::plugin_player::allows_entity(state, actor, body.id)
            .then_some(Action::Carriage);
    }
    let item = if held.is_empty() {
        ""
    } else {
        state.registry.items.name_of(held.item_id)?.as_str()
    };
    if !crate::vehicles::carriage::permits_interaction(state, actor, target, item) {
        return None;
    }
    let capabilities = type_id(body)
        .and_then(|id| state.registry.blueprint(id))
        .map(|blueprint| blueprint.capabilities)
        .unwrap_or_default();
    if let Some(action) = crate::leash::action(row, uuid, capabilities.leashable, item, held) {
        return Some(Action::Leash(action));
    }
    // Stock SkeletonHorse.mobInteract passes until tamed, before AbstractHorse handles use.
    if kind == SKELETON_HORSE_ID && !row.entity_life.tamed {
        return None;
    }
    let adult = crate::entity_life::adult(row);
    let owner = row.entity_life.taming.owner == Some(uuid);
    if adult && inventory_tamed(state, target) && menus::kind(state, target).is_some() {
        if secondary {
            return Some(Action::Inventory);
        }
        if item == "minecraft:chest" && chest_kind(kind).is_some() && !row.entity_life.mount.chested
        {
            return Some(Action::Chest);
        }
    }
    if adult {
        if item == "minecraft:saddle"
            && row.loot.saddle.is_none()
            && ((capabilities.riding == RidingProfile::TamedSaddle
                && row.entity_life.tamed
                && !secondary)
                || matches!(
                    capabilities.riding,
                    RidingProfile::Saddle | RidingProfile::CarrotStick | RidingProfile::FungusStick
                ))
        {
            return Some(Action::Saddle);
        }
        if kind == "minecraft:happy_ghast"
            && item.ends_with("_harness")
            && row.loot.body_armor.is_none()
        {
            return Some(Action::Armor);
        }
        if item == "minecraft:wolf_armor"
            && kind == "minecraft:wolf"
            && row.entity_life.tamed
            && owner
            && row.loot.body_armor.is_none()
        {
            return Some(Action::Armor);
        }
        if kind == "minecraft:happy_ghast"
            && row.loot.body_armor.is_none()
            && state.registry.tags.contains_raw_id(
                "minecraft:item",
                "minecraft:harnesses",
                held.item_id as i32,
            )
        {
            return Some(Action::Armor);
        }
        if item.ends_with("_horse_armor")
            && matches!(
                item,
                "minecraft:leather_horse_armor"
                    | "minecraft:copper_horse_armor"
                    | "minecraft:iron_horse_armor"
                    | "minecraft:golden_horse_armor"
                    | "minecraft:diamond_horse_armor"
                    | "minecraft:netherite_horse_armor"
            )
            && capabilities.equine_body_armor
            && row.entity_life.tamed
            && row.loot.body_armor.is_none()
        {
            return Some(Action::Armor);
        }
        if item == "minecraft:armadillo_scute"
            && kind == "minecraft:wolf"
            && owner
            && row
                .loot
                .body_armor
                .as_ref()
                .is_some_and(|s| s.damage.unwrap_or(0) > 0)
        {
            return Some(Action::Repair);
        }
        if item == "minecraft:shears"
            && row.loot.body_armor.is_some()
            && ((kind == "minecraft:wolf" && owner) || capabilities.equine_body_armor)
        {
            return Some(Action::Strip);
        }
        if secondary && item == "minecraft:shears" && row.loot.saddle.is_some() {
            return Some(Action::Unsaddle);
        }
    }
    if secondary && row.entity_life.mount.riders.contains(&uuid) {
        return Some(Action::Dismount);
    }
    let food = !held.is_empty() && crate::taming::food(state, capabilities.food, held.item_id);
    if let Some(action) =
        crate::taming::action(state, uuid, body, row, capabilities.taming, item, food)
    {
        return Some(Action::Taming(action));
    }
    // A wild horse refuses the saddle before AbstractHorse can start riding.
    // A wild zombie horse also refuses the saddle without seating the player.
    if adult
        && !secondary
        && !food
        && (capabilities.riding != RidingProfile::None || crate::vehicles::rideable(state, target))
        && live_riders(&state.entities, &row.entity_life.mount).count()
            < passenger_limit(state, target)
        && vehicle(state, actor).is_none()
        && (!matches!(
            capabilities.riding,
            RidingProfile::CarrotStick | RidingProfile::FungusStick
        ) || row.loot.saddle.is_some())
        && (kind != "minecraft:happy_ghast" || row.loot.body_armor.is_some())
        && !(matches!(kind, "minecraft:horse" | "minecraft:zombie_horse")
            && item == "minecraft:saddle"
            && !row.entity_life.tamed)
    {
        return Some(Action::Ride);
    }
    None
}
pub(crate) fn interact(
    state: &mut TickState,
    actor: EntityId,
    target: EntityId,
    hand: Hand,
    secondary: bool,
    intents: &mut Vec<Intent>,
) -> bool {
    let Some(slot) = state.entities.slot_of(target) else {
        return false;
    };
    let Some(player) = state.players.get(&actor) else {
        return false;
    };
    if player.spectator() || player.vitals.is_dead() {
        return false;
    }
    let inv_slot = match hand {
        Hand::Main => usize::from(player.inventory.selected.min(8)),
        Hand::Off => mc_inventory::OFF_HAND,
    };
    let held = player.inventory.slots[inv_slot].clone();
    if crate::leash::knot_interact(state, slot) {
        return true;
    }
    let Some(action) = action(state, actor, slot, &held, secondary) else {
        return false;
    };
    // Admission is at use time. Motion refreshes the sample before merge,
    // where action() must recheck seat availability but not the next tick's water.
    if action == Action::Ride && state.entities.row(slot).entity_life.mount.boat_eye_in_water {
        return false;
    }
    let (expect_item, expect_count) = (held.item_id, held.count);
    let plan = Plan {
        target,
        slot: inv_slot,
        held,
        secondary,
        action,
    };
    let seq = state.next_seq(actor);
    intents.push(Intent {
        actor,
        seq,
        kind: IntentKind::MountInteract { plan },
        footprint: Footprint {
            entity_reads: vec![actor],
            entity_writes: vec![target],
            inv: vec![InvClaim {
                owner: actor,
                slot: inv_slot as u16,
                expect_item,
                expect_count,
                take: 0,
                put_item: None,
                put_count: 0,
            }],
            ..Default::default()
        },
    });
    true
}
pub(crate) fn valid(state: &TickState, actor: EntityId, plan: &Plan) -> bool {
    state.players.get(&actor).is_some_and(|p| {
        !p.spectator()
            && !p.vitals.is_dead()
            && p.inventory.slots.get(plan.slot) == Some(&plan.held)
            && !below_native_cost_floors(state, actor, plan)
    }) && state.entities.slot_of(plan.target).is_some_and(|s| {
        action(state, actor, s, &plan.held, plan.secondary).as_ref() == Some(&plan.action)
    })
}

fn below_native_cost_floors(state: &TickState, actor: EntityId, plan: &Plan) -> bool {
    let Some(player) = state.players.get(&actor) else {
        return false;
    };
    if player.creative() {
        return false;
    }
    let consume = match &plan.action {
        Action::Taming(action) => !matches!(action, crate::taming::Action::Sit),
        Action::Leash(action) => !matches!(action, crate::leash::Action::Detach),
        Action::Saddle | Action::Armor | Action::Repair | Action::Chest => true,
        _ => false,
    };
    let wear = matches!(plan.action, Action::Strip | Action::Unsaddle);
    let rules = state.registry.item_rules();
    let breaks = wear
        && rules
            .facts
            .facts_for_stack(&plan.held, rules.items)
            .and_then(|facts| facts.max_damage)
            .is_some_and(|max| plan.held.damage.unwrap_or(0).saturating_add(1) as u32 >= max);
    let debit = [(plan.slot, 1)];
    crate::plugin_inventories::below_player_debit_floors(
        state,
        actor,
        if consume { &debit } else { &[] },
        breaks.then_some(plan.slot),
    )
}
pub(crate) fn apply(state: &mut TickState, actor: EntityId, plan: &Plan) {
    let slot = state
        .entities
        .slot_of(plan.target)
        .expect("validated mount");
    let uuid = state
        .entities
        .row(state.entities.slot_of(actor).expect("validated actor"))
        .uuid;
    let mut consume = false;
    let mut wear = false;
    match &plan.action {
        Action::Carriage => {
            crate::vehicles::carriage::apply(state, actor, uuid, slot, plan.secondary);
            return;
        }
        Action::Inventory => {
            menus::open(state, actor, plan.target);
            return;
        }
        Action::Chest => {
            let columns = if matches!(
                name(state, slot),
                "minecraft:llama" | "minecraft:trader_llama"
            ) {
                state
                    .entities
                    .row(slot)
                    .entity_life
                    .mount
                    .strength
                    .clamp(1, 5)
            } else {
                5
            };
            let mount = &mut state.entities.row_mut(slot).entity_life.mount;
            mount.chested = true;
            mount
                .cargo
                .resize(usize::from(columns) * 3, ItemStack::EMPTY);
            consume = true;
        }
        Action::Taming(action) => {
            consume = !matches!(action, crate::taming::Action::Sit);
            crate::taming::apply(state, slot, uuid, action);
        }
        Action::Leash(action) => {
            consume = !matches!(action, crate::leash::Action::Detach);
            crate::leash::apply(state, slot, uuid, action, &plan.held);
        }
        Action::Saddle | Action::Armor => {
            let mut stack = plan.held.clone();
            stack.count = 1;
            let row = state.entities.row_mut(slot);
            if plan.action == Action::Saddle {
                crate::entities::set_boxed(&mut row.loot.saddle, stack);
            } else {
                crate::entities::set_boxed(&mut row.loot.body_armor, stack);
            }
            consume = true;
        }
        Action::Repair => {
            let armor = state
                .entities
                .row_mut(slot)
                .loot
                .body_armor
                .as_mut()
                .expect("validated armor");
            armor.damage = Some(armor.damage.unwrap_or(0).saturating_sub(8)).filter(|d| *d > 0);
            consume = true;
        }
        Action::Strip | Action::Unsaddle => {
            let row = state.entities.row_mut(slot);
            let stack = if plan.action == Action::Strip {
                row.loot.body_armor.take()
            } else {
                row.loot.saddle.take()
            };
            if let Some(stack) = stack {
                state
                    .merge_life_drops
                    .push((state.entities.pos(slot), *stack));
            }
            wear = true;
        }
        Action::Ride => {
            // The vehicle's UUID list is authority; a missing reverse link
            // must not let one live rider survive on two persisted vehicles.
            let mut others = std::mem::take(&mut state.serial_entity_slots);
            others.clear();
            others.extend(state.entities.rider_slots().filter(|other| {
                *other != slot
                    && state
                        .entities
                        .row(*other)
                        .entity_life
                        .mount
                        .riders
                        .contains(&uuid)
            }));
            for &other in &others {
                clear_rider(state, other, uuid);
            }
            others.clear();
            state.serial_entity_slots = others;
            let mut riders =
                std::mem::take(&mut state.entities.row_mut(slot).entity_life.mount.riders);
            // A new live admission releases absent recovery claims. Until
            // then they can still be restored by their passenger's reconnect.
            riders.retain(|rider| *rider != uuid && state.entities.slot_of_uuid(*rider).is_some());
            // A passenger joining the driver must not brake a moving boat.
            if riders.is_empty()
                || crate::vehicles::kind(state, slot) != Some(crate::vehicles::VehicleKind::Boat)
            {
                state.entities.set_vel(slot, [0.0; 3]);
            }
            riders.push(uuid);
            state.entities.set_riders(slot, riders);
            sync_rider(state, slot);
            crate::advancements::trigger(
                state,
                actor,
                "minecraft:started_riding",
                serde_json::json!({}),
            );
        }
        Action::Dismount => dismount(state, actor),
    }
    let rules = state.registry.item_rules();
    let player = state.players.get_mut(&actor).expect("validated player");
    if wear {
        player.statistics.increment(
            mc_data::statistics::StatType::Used,
            player.inventory.slots[plan.slot].item_id,
            1,
        );
    }
    if !player.creative() {
        let held = &mut player.inventory.slots[plan.slot];
        if consume {
            held.count -= 1;
            if held.count <= 0 {
                *held = ItemStack::EMPTY;
            }
        }
        if wear
            && let Some(max) = rules
                .facts
                .facts_for_stack(held, rules.items)
                .and_then(|f| f.max_damage)
        {
            let damage = held.damage.unwrap_or(0).saturating_add(1);
            if damage as u32 >= max {
                player
                    .statistics
                    .increment(mc_data::statistics::StatType::Broken, held.item_id, 1);
                *held = ItemStack::EMPTY;
            } else {
                held.damage = Some(damage);
            }
        }
    }
    let contents = player.inventory_contents();
    if let Some(c) = state.connections.entity_connection(actor) {
        state.push_player(c, contents);
    }
    let row = state.entities.row_mut(slot);
    let appearance = Arc::make_mut(&mut row.appearance);
    appearance.saddle = row.loot.saddle.as_deref().cloned();
    appearance.body_armor = row.loot.body_armor.as_deref().cloned();
    appearance.health = row.health;
    if plan.action == Action::Chest && chest_kind(name(state, slot)) == Some(ChestKind::Equine) {
        crate::taming::sync(state, slot);
    } else {
        state.appearance_changed.push(plan.target);
    }
    if menus::kind(state, slot).is_some() {
        menus::sync(state, plan.target);
    }
}
/// Release seats without destroying the vehicle's chest or item custody.
pub(crate) fn eject(state: &mut TickState, slot: EntitySlot) {
    while let Some(uuid) = state
        .entities
        .row(slot)
        .entity_life
        .mount
        .riders
        .first()
        .copied()
    {
        if let Some(rider) = state.entities.slot_of_uuid(uuid) {
            leave_vehicle(state, slot, state.entities.body(rider).id);
        } else {
            clear_rider(state, slot, uuid);
        }
    }
}

pub(crate) fn death(state: &mut TickState, slot: EntitySlot) {
    crate::vehicles::carriage::release_animal(state, slot);
    eject(state, slot);
    let position = state.entities.pos(slot);
    let mount = &mut state.entities.row_mut(slot).entity_life.mount;
    let chested = std::mem::take(&mut mount.chested);
    let cargo = std::mem::take(&mut mount.cargo);
    state.merge_life_drops.extend(
        cargo
            .into_iter()
            .filter(|stack| !stack.is_empty())
            .map(|stack| (position, stack)),
    );
    if chested
        && let Some(item) = state
            .registry
            .items
            .id_of(&mc_data::Identifier::parse("minecraft:chest").unwrap())
    {
        state
            .merge_life_drops
            .push((position, ItemStack::new(item, 1)));
    }
}
pub(crate) fn status(state: &mut TickState, entity: EntityId, event: i8) {
    let connections: Vec<_> = state.connections.all_connections().collect();
    for connection in connections {
        state.push_player(connection, PlayerChange::EntityStatus { entity, event });
    }
}
pub(crate) fn clear_rider(state: &mut TickState, slot: EntitySlot, uuid: Uuid) {
    if let Some(rider) = state.entities.slot_of_uuid_any(uuid) {
        if let Some(player) = state.players.get_mut(&state.entities.body(rider).id) {
            player.vehicle_airtime_ticks = 0;
            player.vehicle_last_reported_y = None;
        }
        let row = state.entities.row_mut(rider);
        row.entity_life.mount.vehicle = None;
        row.entity_life.mount.input = 0;
        if row.appearance.wagon_passenger {
            Arc::make_mut(&mut row.appearance).wagon_passenger = false;
        }
    }
    let mut riders = std::mem::take(&mut state.entities.row_mut(slot).entity_life.mount.riders);
    riders.retain(|id| *id != uuid);
    state.entities.set_riders(slot, riders);
    if crate::vehicles::kind(state, slot) == Some(crate::vehicles::VehicleKind::Wagon) {
        state.appearance_changed.push(state.entities.body(slot).id);
    }
    sync_rider(state, slot);
}

pub(crate) fn reset_player(state: &mut TickState, actor: EntityId) {
    let Some(actor_slot) = state.entities.slot_of_any(actor) else {
        return;
    };
    let row = state.entities.row(actor_slot);
    if let Some(vehicle) = row.entity_life.mount.vehicle
        && let Some(slot) = state.entities.slot_of_any(vehicle)
        && state
            .entities
            .row(slot)
            .entity_life
            .mount
            .riders
            .contains(&row.uuid)
    {
        clear_rider(state, slot, row.uuid);
    }
    let mount = &mut state.entities.row_mut(actor_slot).entity_life.mount;
    mount.vehicle = None;
    mount.input = 0;
}

pub(crate) fn dismount(state: &mut TickState, actor: EntityId) {
    let Some(slot) = vehicle(state, actor) else {
        return;
    };
    leave_vehicle(state, slot, actor);
}

fn leave_vehicle(state: &mut TickState, slot: EntitySlot, actor: EntityId) {
    let uuid = state
        .entities
        .row(state.entities.slot_of(actor).expect("live rider"))
        .uuid;
    clear_rider(state, slot, uuid);
    if let Some(rider) = state.entities.slot_of(actor) {
        let pos = state.entities.pos(slot);
        let width = state.entities.body(slot).half_width + 0.8;
        let sampler = crate::tick::TickSampler {
            world: &state.world,
            registry: &state.registry,
        };
        let resolved = mc_physics::resolve_collision_displacement(
            &sampler,
            mc_physics::Vec3::new(pos[0], pos[1], pos[2]),
            mc_physics::Aabb {
                half_width: mc_blueprint::PLAYER_BODY.half_width(),
                height: mc_blueprint::PLAYER_BODY.height,
            },
            mc_physics::Vec3::new(width, 0.0, 0.0),
            state.entities.ground(slot),
            mc_physics::STEP_HEIGHT,
        );
        let p = resolved.map_or(
            [pos[0], pos[1] + state.entities.body(slot).height, pos[2]],
            |r| [pos[0] + r.delta.x, pos[1] + r.delta.y, pos[2] + r.delta.z],
        );
        state.entities.set_pos(rider, p);
        if let Some(connection) = state.connections.entity_connection(actor) {
            let rot = state.entities.rot(rider);
            state.correct_position(connection, p, rot[0], rot[1]);
        }
    }
}
pub(crate) fn sync_rider(state: &mut TickState, slot: EntitySlot) {
    let vehicle_kind = crate::vehicles::kind(state, slot);
    if vehicle_kind == Some(crate::vehicles::VehicleKind::Wagon) {
        crate::vehicles::carriage::sync_seat(state, slot);
        return;
    }
    let vehicle = state.entities.body(slot).id;
    let pos = state.entities.pos(slot);
    // Both boat offsets depend on the published count, not on offline UUID claims.
    let mut seats = [EntitySlot(0); MAX_PASSENGERS];
    let mut passengers = [EntityId(0); MAX_PASSENGERS];
    let mut passenger_count = 0;
    for rider in live_riders(&state.entities, &state.entities.row(slot).entity_life.mount) {
        let id = state.entities.body(rider).id;
        if state.entity_session_locked(id) {
            continue;
        }
        seats[passenger_count] = rider;
        passengers[passenger_count] = id;
        passenger_count += 1;
    }
    let kind = name(state, slot);
    for (index, &rider) in seats[..passenger_count].iter().enumerate() {
        let id = passengers[index];
        let old = state.entities.pos(rider);
        let already_mounted = state.entities.row(slot).appearance.passengers.contains(&id);
        if state.entities.row(rider).entity_life.mount.vehicle != Some(vehicle) {
            state.entities.row_mut(rider).entity_life.mount.vehicle = Some(vehicle);
        }
        if matches!(state.entities.body(rider).kind, EntityKind::Mob { .. })
            && state.entities.row(rider).controls.fall_distance != 0.0
        {
            state.entities.row_mut(rider).controls.fall_distance = 0.0;
        }
        let (height, forward, side) = if vehicle_kind == Some(crate::vehicles::VehicleKind::Boat) {
            let body_height = state.entities.body(slot).height as f32;
            let attachment = if kind.ends_with("_raft") {
                body_height * 0.888_888_9_f32
            } else {
                body_height / 3.0
            };
            // 26.3 AbstractBoat.getPassengerAttachmentPoint: local Z before yaw.
            let forward = match (passenger_count, index) {
                (1, _) if crate::vehicles::container_size(kind) != 0 => 0.15_f32,
                (1, _) => 0.0,
                (_, 0) => 0.2,
                _ => -0.6,
            };
            (
                f64::from(attachment) - f64::from(0.6_f32),
                f64::from(forward),
                0.0,
            )
        } else if kind == "minecraft:happy_ghast" {
            // EntityTypes.HAPPY_GHAST passengerAttachments (local javap): (x, 4.0, z) with
            // x lateral and z forward, so index 0 is 1.7 ahead and index 1 is x = -1.7.
            let (forward, side) = [(1.7, 0.0), (0.0, -1.7), (-1.7, 0.0), (0.0, 1.7)][index];
            (state.entities.body(slot).height, forward, side)
        } else if kind == "minecraft:camel" {
            (
                state.entities.body(slot).height * 0.75,
                if index == 0 { 0.5 } else { -0.7 },
                0.0,
            )
        } else {
            let point = attachments(kind).passenger.unwrap_or([
                0.0,
                state.entities.body(slot).height as f32,
                0.0,
            ]);
            let rider_point = match state.entities.body(rider).kind {
                EntityKind::Player { .. } => attachments("minecraft:player").vehicle,
                _ => attachments(name(state, rider)).vehicle,
            };
            (
                f64::from(point[1]) - f64::from(rider_point[1]),
                f64::from(point[2]) - f64::from(rider_point[2]),
                f64::from(point[0]) - f64::from(rider_point[0]),
            )
        };
        let yaw = f64::from(state.entities.rot(slot)[0]).to_radians();
        let (sin, cos) = (
            f64::from(mc_physics::mth::sin(yaw)),
            f64::from(mc_physics::mth::cos(yaw)),
        );
        state.entities.set_pos(
            rider,
            [
                pos[0] - forward * sin + side * cos,
                pos[1] + height,
                pos[2] + forward * cos + side * sin,
            ],
        );
        state.entities.set_vel(rider, [0.0; 3]);
        if already_mounted {
            crate::statistics::riding(state, id, slot, old, state.entities.pos(rider));
        }
    }
    if state.entities.row(slot).appearance.passengers != passengers[..passenger_count] {
        let (body, row) = state.entities.parts_mut(slot);
        let appearance = Arc::make_mut(&mut row.appearance);
        appearance.passengers.clear();
        appearance
            .passengers
            .extend_from_slice(&passengers[..passenger_count]);
        state.appearance_changed.push(body.id);
    }
}
fn controllable(state: &TickState, slot: EntitySlot, actor: EntityId) -> bool {
    let Some(player) = state.players.get(&actor) else {
        return false;
    };
    if player.spectator() || player.vitals.is_dead() {
        return false;
    }
    if let Some(kind) = crate::vehicles::kind(state, slot) {
        return kind == crate::vehicles::VehicleKind::Boat;
    }
    let row = state.entities.row(slot);
    if name(state, slot) == "minecraft:happy_ghast" {
        return row.loot.body_armor.is_some();
    }
    let capabilities = capabilities(state, slot);
    if (row.loot.saddle.is_none() && name(state, slot) != "minecraft:happy_ghast")
        || capabilities.riding == mc_blueprint::RidingProfile::Unsteered
        || (capabilities.taming.equine() && !row.entity_life.tamed)
    {
        return false;
    }
    let stick = match capabilities.riding {
        mc_blueprint::RidingProfile::CarrotStick => "minecraft:carrot_on_a_stick",
        mc_blueprint::RidingProfile::FungusStick => "minecraft:warped_fungus_on_a_stick",
        _ => return true,
    };
    [
        usize::from(player.inventory.selected.min(8)),
        mc_inventory::OFF_HAND,
    ]
    .into_iter()
    .any(|i| {
        let held = &player.inventory.slots[i];
        !held.is_empty()
            && state
                .registry
                .items
                .name_of(held.item_id)
                .is_some_and(|n| n.as_str() == stick)
    })
}
/// Vanilla's vehicle floating scan: inflated body, extended 0.55 blocks down.
/// Any non-air block (including water) interrupts floating; missing cells are
/// conservative obstacles, as they are for native movement collision.
fn no_blocks_around(state: &TickState, slot: EntitySlot) -> bool {
    let p = state.entities.pos(slot);
    let body = state.entities.body(slot);
    let min = [
        (p[0] - body.half_width - 0.0625).floor() as i32,
        (p[1] - 0.0625 - 0.55).floor() as i32,
        (p[2] - body.half_width - 0.0625).floor() as i32,
    ];
    let max = [
        (p[0] + body.half_width + 0.0625).floor() as i32,
        (p[1] + body.height + 0.0625).floor() as i32,
        (p[2] + body.half_width + 0.0625).floor() as i32,
    ];
    for x in min[0]..=max[0] {
        for y in min[1]..=max[1] {
            for z in min[2]..=max[2] {
                let air = state
                    .world
                    .block_at(x, y, z)
                    .and_then(|id| state.registry.blocks.by_id(mc_world::BlockStateId(id)))
                    .is_some_and(|block| {
                        matches!(block.block.id.path(), "air" | "cave_air" | "void_air")
                    });
                if !air {
                    return false;
                }
            }
        }
    }
    true
}

fn excessive_boat_floating(
    state: &mut TickState,
    actor: EntityId,
    slot: EntitySlot,
    old_y: f64,
    reported_y: f64,
) -> bool {
    if crate::vehicles::kind(state, slot) != Some(crate::vehicles::VehicleKind::Boat) {
        return false;
    }
    // Native gravity may have moved the body since the previous report. Compare
    // consecutive client heights, not a descending report to that lower body.
    let dy = reported_y
        - state.players[&actor]
            .vehicle_last_reported_y
            .unwrap_or(old_y);
    let floating = state.max_airtime_ticks != 0 && dy >= -0.03125 && no_blocks_around(state, slot);
    let player = state.players.get_mut(&actor).expect("live rider");
    player.vehicle_last_reported_y = Some(reported_y);
    player.vehicle_airtime_ticks = if floating {
        player.vehicle_airtime_ticks.saturating_add(1)
    } else {
        0
    };
    // 26.3 getMaximumFlyingTicks: base * max(0.08 / gravity, 1).
    // Native boats, like AbstractBoat.getDefaultGravity, use 0.04.
    player.vehicle_airtime_ticks > state.max_airtime_ticks.saturating_mul(2)
}

pub(crate) fn move_vehicle(
    state: &mut TickState,
    connection: ConnectionId,
    position: [f64; 3],
    yaw: f32,
    pitch: f32,
    on_ground: bool,
) {
    let Some(actor) = state.connections.entity_of(connection) else {
        return;
    };
    let Some(slot) = vehicle(state, actor) else {
        return;
    };
    let Some(player) = state.players.get_mut(&actor) else {
        return;
    };
    // Fence before validation too: malformed packet floods must not multiply
    // collision work or correction messages, nor reset the displacement budget.
    if player.last_vehicle_move_tick == Some(state.tick) {
        return;
    }
    player.last_vehicle_move_tick = Some(state.tick);
    let old = state.entities.pos(slot);
    let delta = [
        position[0] - old[0],
        position[1] - old[1],
        position[2] - old[2],
    ];
    let valid = position.iter().all(|x| x.is_finite())
        && yaw.is_finite()
        && pitch.is_finite()
        && delta.iter().map(|d| d * d).sum::<f64>() <= 100.0
        && controllable(state, slot, actor)
        && rider(state, slot).is_some_and(|r| state.entities.body(r).id == actor);
    let mut floating_too_long = false;
    if valid {
        let body = state.entities.body(slot);
        let sampler = crate::tick::TickSampler {
            world: &state.world,
            registry: &state.registry,
        };
        if let Some(r) = mc_physics::resolve_collision_displacement(
            &sampler,
            mc_physics::Vec3::new(old[0], old[1], old[2]),
            mc_physics::Aabb {
                half_width: body.half_width,
                height: body.height,
            },
            mc_physics::Vec3::new(delta[0], delta[1], delta[2]),
            on_ground,
            mc_physics::STEP_HEIGHT,
        ) && crate::vehicles::carriage::permits_move(
            state,
            slot,
            actor,
            [old[0] + r.delta.x, old[1] + r.delta.y, old[2] + r.delta.z],
        ) {
            state.entities.set_pos(
                slot,
                [old[0] + r.delta.x, old[1] + r.delta.y, old[2] + r.delta.z],
            );
            let horse = name(state, slot) == mc_data::entity_types::HORSE;
            let unclipped = r.delta.x == delta[0] && r.delta.y == delta[1] && r.delta.z == delta[2];
            // A repeated airborne height isn't another jump step. Preserve the
            // falling body, including any velocity accumulated since takeoff.
            if horse
                && unclipped
                && !r.grounded
                && state.players[&actor].vehicle_last_reported_y == Some(position[1])
                && !crate::vehicles::motion::supported(state, slot)
                && !crate::fluids::water_at_point(state, position)
            {
                state.entities.set_pos(slot, old);
                correct_vehicle(state, slot, connection, false);
                return;
            }
            state.entities.set_rot(slot, yaw, pitch);
            // A locally ridden horse can stop exactly on the floor without
            // clipping the sweep. Its accepted motion skips airborne gravity,
            // so confirm support here rather than waiting for another step.
            let grounded = r.grounded
                || (on_ground
                    && delta[1] <= 0.0
                    && horse
                    && crate::vehicles::motion::supported(state, slot));
            state.entities.set_ground(slot, grounded);
            // Airborne boats still run native gravity after client admission.
            // Retain its accumulated vertical momentum across accepted packets.
            let velocity_y =
                if crate::vehicles::kind(state, slot) == Some(crate::vehicles::VehicleKind::Boat) {
                    state.entities.vel(slot)[1]
                } else {
                    0.0
                };
            state.entities.set_vel(slot, [0.0, velocity_y, 0.0]);
            // Accepted client steering is not a correction. Echoing every
            // accepted boat packet resets prediction and generates an echo loop.
            if unclipped {
                if excessive_boat_floating(state, actor, slot, old[1], position[1]) {
                    state.entities.set_pos(slot, old);
                    floating_too_long = true;
                } else {
                    let player = state.players.get_mut(&actor).expect("live rider");
                    if horse {
                        player.vehicle_last_reported_y = Some(position[1]);
                    }
                    player.last_vehicle_motion_tick = Some(state.tick);
                    sync_rider(state, slot);
                    return;
                }
            }
        }
    }
    correct_vehicle(state, slot, connection, floating_too_long);
}

fn correct_vehicle(
    state: &mut TickState,
    slot: EntitySlot,
    connection: ConnectionId,
    floating_too_long: bool,
) {
    sync_rider(state, slot);
    let position = state.entities.pos(slot);
    let rot = state.entities.rot(slot);
    state.push_player(
        connection,
        PlayerChange::VehicleCorrected {
            position,
            yaw: rot[0],
            pitch: rot[1],
        },
    );
    if floating_too_long {
        state.push_player(
            connection,
            PlayerChange::Disconnect {
                reason: "Flying is not enabled on this server".into(),
            },
        );
    }
}
pub(crate) fn tick(state: &mut TickState, changes: &mut ChangeSet) {
    let mut slots = std::mem::take(&mut state.serial_entity_slots);
    let camel = crate::piglin::type_id_of("minecraft:camel").expect("camel type");
    slots.extend(state.entities.mob_slots(camel));
    for &slot in &slots {
        let pos = state.entities.pos(slot);
        if !state.entities.body(slot).alive
            || !state.world.is_active(
                (pos[0].floor() as i32).div_euclid(16),
                (pos[2].floor() as i32).div_euclid(16),
            )
        {
            continue;
        }
        // The cooldown is persisted: write only while it is running.
        let cooldown = state.entities.row(slot).entity_life.mount.dash_cooldown;
        if cooldown > 0 {
            state.entities.row_mut(slot).entity_life.mount.dash_cooldown = cooldown - 1;
        }
        let dashing = state.entities.row(slot).appearance.extra.contains(&(
            CAMEL_DASH_INDEX,
            mc_data::entity_data_value::EntityDataValue::Boolean(true),
        ));
        let liquid = if dashing && cooldown < 50 && !state.entities.ground(slot) {
            let body = state.entities.body(slot);
            let x = (pos[0] - body.half_width).floor() as i32
                ..=(pos[0] + body.half_width).floor() as i32;
            let y = pos[1].floor() as i32..=(pos[1] + body.height).floor() as i32;
            let z = (pos[2] - body.half_width).floor() as i32
                ..=(pos[2] + body.half_width).floor() as i32;
            x.into_iter().any(|x| {
                z.clone().any(|z| {
                    y.clone().any(|y| {
                        state
                            .world
                            .block_at(x, y, z)
                            .and_then(|block| crate::fluids::contained(state, block))
                            .is_some()
                    })
                })
            })
        } else {
            false
        };
        // Vanilla Camel.tick (26.3 javap): isDashing && dashCooldown < 50 &&
        // (onGround || isInLiquid || isPassenger), checked before the decrement.
        if cooldown < 50
            && (state.entities.ground(slot)
                || liquid
                || vehicle(state, state.entities.body(slot).id).is_some())
            && dashing
        {
            crate::special_mobs::metadata(
                state,
                slot,
                CAMEL_DASH_INDEX,
                mc_data::entity_data_value::EntityDataValue::Boolean(false),
            );
        }
    }
    slots.clear();
    slots.extend(state.entities.rider_slots());
    for &slot in &slots {
        if state.entities.row(slot).entity_life.mount.riders.is_empty() {
            continue;
        }
        let mpos = state.entities.pos(slot);
        if !state.world.is_active(
            (mpos[0].floor() as i32).div_euclid(16),
            (mpos[2].floor() as i32).div_euclid(16),
        ) {
            continue;
        }
        let mut index = 0;
        while index < state.entities.row(slot).entity_life.mount.riders.len() {
            let uuid = state.entities.row(slot).entity_life.mount.riders[index];
            // Recovered player passengers have no live body until they join.
            // Absence is not a dismount; leave/death explicitly clears custody.
            let live = state.entities.slot_of_uuid_any(uuid).is_none_or(|r| {
                let body = state.entities.body(r);
                body.alive
                    && match body.kind {
                        EntityKind::Player { .. } => state
                            .players
                            .get(&body.id)
                            .is_some_and(|p| !p.spectator() && !p.vitals.is_dead()),
                        EntityKind::Mob { .. } => state.entities.row(r).health > 0.0,
                        _ => false,
                    }
            });
            // Unlike an offline player, a missing wagon passenger is a
            // removed animal. Never publish a dangling claim in the WAL.
            let lost_animal = crate::vehicles::kind(state, slot)
                == Some(crate::vehicles::VehicleKind::Wagon)
                && state.entities.slot_of_uuid_any(uuid).is_none();
            if !state.entities.body(slot).alive || !live || lost_animal {
                clear_rider(state, slot, uuid);
            } else {
                index += 1;
            }
        }
        if state.entities.row(slot).entity_life.mount.riders.is_empty() {
            continue;
        }
        let rider_slot = rider(state, slot);
        let equine = capabilities(state, slot).taming.equine()
            && rider_slot
                .is_some_and(|r| matches!(state.entities.body(r).kind, EntityKind::Player { .. }));
        if equine
            && !state.entities.row(slot).entity_life.tamed
            && crate::taming::roll(state.entities.row_mut(slot), 50) == 0
        {
            let uuid = state
                .entities
                .row(rider_slot.expect("live equine rider"))
                .uuid;
            let row = state.entities.row_mut(slot);
            let success = crate::taming::roll(row, 100) < u32::from(row.entity_life.taming.temper);
            if success {
                row.entity_life.tamed = true;
                row.entity_life.taming.owner = Some(uuid);
                row.persistent = true;
            } else {
                row.entity_life.taming.temper =
                    row.entity_life.taming.temper.saturating_add(5).min(100);
                let actor = state
                    .entities
                    .body(rider(state, slot).expect("live rider"))
                    .id;
                dismount(state, actor);
            }
            crate::taming::sync(state, slot);
            status(
                state,
                state.entities.body(slot).id,
                if success { 7 } else { 6 },
            );
            if success {
                let player = state
                    .entities
                    .body(rider(state, slot).expect("live rider"))
                    .id;
                let entity =
                    crate::advancements::entity_snapshot(state, state.entities.body(slot).id);
                crate::advancements::trigger(
                    state,
                    player,
                    "minecraft:tame_animal",
                    serde_json::json!({ "entity": entity }),
                );
            }
            // A failed roll dismounts: resolve the rider again.
            sync_rider(state, slot);
            continue;
        }
        sync_rider(state, slot);
    }
    slots.clear();
    state.serial_entity_slots = slots;
    crate::leash::tick(state, changes);
}

#[cfg(test)]
#[path = "mounts_tests.rs"]
pub(crate) mod tests;

#[cfg(test)]
#[path = "mount_saddle_use_tests.rs"]
mod saddle_use_tests;
