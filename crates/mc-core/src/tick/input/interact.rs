use crate::boundary::{BlockPos, ChangeSet, PlayerChange, PlayerInput};
use crate::intent::{Footprint, Intent, IntentKind};
use crate::tick::{
    TickState, apply_player_effects, bucket_eye, container_cells, container_menu_for,
    container_slots, held_slot_index, inventory_transition_refused, merchant, plan_break,
    plan_placement, stations, within_block_reach, within_entity_reach,
};
use mc_domain::{ConnectionId, DigAction, EntityId, Hand};

#[path = "placement_batch.rs"]
mod placement_batch;
pub(in crate::tick) use placement_batch::PlacementBatch;

pub(in crate::tick) fn build_preview_fence(fence: &crate::build_precommit::PreviewFence) {
    fence.apply();
}

pub(in crate::tick) fn dig(
    state: &mut TickState,
    (connection, position, action, face, sequence): (
        &ConnectionId,
        &BlockPos,
        &DigAction,
        &u8,
        &i32,
    ),
    intents: &mut Vec<Intent>,
    changes: &mut ChangeSet,
) {
    let Some(entity) = state.connections.by_connection.get(connection).copied() else {
        return;
    };
    state.push_player(
        *connection,
        PlayerChange::BlockActionsAcked {
            sequence: *sequence,
        },
    );
    if matches!(action, DigAction::Start | DigAction::Cancel) {
        crate::tick::mining::cancel(state, entity, *action == DigAction::Cancel);
    }
    if *action == DigAction::Cancel {
        return;
    }
    let Some(current) = state.world.block_at(position.x, position.y, position.z) else {
        return;
    };
    if crate::block_log::inspect(
        state,
        *connection,
        entity,
        *position,
        matches!(action, DigAction::Start),
    ) {
        changes.blocks.push(crate::boundary::BlockChange {
            position: *position,
            state: current,
        });
        return;
    }
    if !crate::plugin_player::allows_block(
        state,
        entity,
        mc_world::BlockPos {
            x: position.x,
            y: position.y,
            z: position.z,
        },
    ) || crate::spawn_protection::protected(state, entity, *position)
        || crate::plugin_inventories::has_reservations_for_block(state, *position)
    {
        changes.blocks.push(crate::boundary::BlockChange {
            position: *position,
            state: current,
        });
        return;
    }
    if !within_block_reach(state, entity, *position) {
        changes.blocks.push(crate::boundary::BlockChange {
            position: *position,
            state: current,
        });
        return;
    }
    if current == state.registry.states.air {
        return;
    }
    if *action == DigAction::Start
        && state
            .players
            .get(&entity)
            .is_some_and(|player| !player.creative())
        && crate::vanilla_interact::dragon_egg(state, entity, *position)
    {
        return;
    }
    if *action == DigAction::Finish {
        crate::tick::mining::trace_finish(state, entity, *position, current);
    }
    let breaks = crate::tick::mining::allows(state, entity, *position, current, *action);
    if *action == DigAction::Start && !breaks {
        crate::tick::mining::start(state, entity, *position, current, *face);
    }
    if !breaks {
        if *action == DigAction::Finish {
            crate::tick::mining::delay(state, entity, *position, current, || {
                crate::tick::mining::PendingFinish::Native {
                    sequence: *sequence,
                }
            });
            changes.blocks.push(crate::boundary::BlockChange {
                position: *position,
                state: current,
            });
        }
        return;
    }
    let mut intent = plan_break(state, entity, *position, current);
    intent.seq = state.next_seq(entity);
    intents.push(intent);
}

pub(in crate::tick) fn use_item_on<'a>(
    state: &mut TickState,
    input: &'a PlayerInput,
    intents: &mut Vec<Intent>,
    changes: &mut ChangeSet,
    placements: &mut PlacementBatch<'a>,
) {
    let PlayerInput::UseItemOn {
        connection,
        position,
        hand,
        face,
        cursor,
        ..
    } = input
    else {
        unreachable!()
    };
    let Some(entity) = state.connections.entity_of(*connection) else {
        return;
    };
    if crate::block_log::inspect(state, *connection, entity, *position, true)
        || crate::tick::client_build_refused(state, entity, input)
        || placements.missing_support(entity, *position)
    {
        placements.refuse(state, entity, input, &[]);
        return;
    }
    // A new container's storage is installed in the block phase. Keep its
    // ordinary next-tick open, but never defer a build on a committed support.
    if intents
        .iter()
        .any(|intent| crate::build_precommit::is_placement(intent, *position))
        || (placements.placed(*position)
            && !crate::tick::secondary_use(state, entity)
            && container_menu_for(state, position.x, position.y, position.z).is_some())
    {
        state.deferred_uses.push(input.clone());
        return;
    }
    let first = intents.len();
    let mut place = None;
    if let PlayerInput::UseItemOn { sequence, .. } = input
        && let Some(player) = state.players.get(&entity)
        && !crate::tick::secondary_use(state, entity)
        && crate::fluids::cauldron_click(
            state,
            *position,
            &player.inventory.slots[crate::tick::held_slot_index(player, *hand)],
        )
    {
        placements.cauldron_use(entity, *hand, *sequence);
    }
    use_block_or_item(state, entity, input, intents, changes, &mut place);
    if let Some(held) = place {
        if held.is_empty() {
            // A previous click may have used the last item in this batch.
            if placements.placed(*position) {
                placements.refuse(state, entity, input, &[]);
                return;
            }
        } else if let Some(mut intent) =
            plan_placement(state, entity, *hand, *position, *face, *cursor, &held)
        {
            intent.seq = state.next_seq(entity);
            placements.stage(state, input, intent, intents);
            return;
        } else if crate::tick::block_for_item(state, &held).is_some() {
            placements.refuse(state, entity, input, &[]);
            return;
        }
    }
    placements.finish_use(state, input, intents, first);
}

fn use_block_or_item(
    state: &mut TickState,
    entity: EntityId,
    input: &PlayerInput,
    intents: &mut Vec<Intent>,
    changes: &mut ChangeSet,
    place: &mut Option<mc_data::ItemStack>,
) {
    let PlayerInput::UseItemOn {
        connection,
        position,
        hand,
        face,
        cursor,
        sequence,
    } = input
    else {
        unreachable!()
    };
    if crate::leash::use_fence(state, entity, *position) {
        return;
    }
    // A zone's public-use flag admits a non-member to this one block alone, so
    // the click skips every held-item handler that could touch other cells.
    if crate::plugin_player::public_use_override(state, entity, *position) {
        use_interactive_block(state, entity, *hand, *position, intents);
        return;
    }
    // Empty-hand collection must precede the ordinary held-item
    // placement path; composting owns its single inventory debit.
    if crate::copper::use_on(state, entity, *hand, *position)
        || crate::spawn_egg::use_on(state, entity, *hand, *position, *face)
        || crate::armor_stand::use_on(state, entity, *hand, *position, *face)
        || crate::item_frame::use_on(state, entity, *hand, *position, *face)
        || crate::painting::use_on(state, entity, *hand, *position, *face)
        || crate::vanilla_interact::dragon_egg(state, entity, *position)
    {
        return;
    }
    if crate::composter::use_on(state, entity, *hand, *position, *sequence, changes) {
        return;
    }
    if crate::vehicles::place(state, entity, *hand, Some((*position, *face)), changes) {
        return;
    }
    if crate::maps::banner::use_on(state, entity, *hand, *position) {
        return;
    }
    if crate::special_storage::use_on(state, entity, *hand, *position, *face, *cursor)
        || crate::chiseled_shelf::use_on(state, entity, *hand, *position, *face, *cursor, changes)
    {
        return;
    }
    if crate::shelf::use_on(state, entity, *hand, *position, *face, *cursor) {
        return;
    }
    if crate::lectern::use_on(state, entity, *hand, *position, changes) {
        return;
    }
    if crate::ender_chest::open(state, entity, *connection, *position, changes) {
        return;
    }
    // Containers open on use: chest/barrel/crafting/furnace family.
    if !crate::tick::secondary_use(state, entity)
        && let Some((kind, title, size)) =
            container_menu_for(state, position.x, position.y, position.z)
    {
        if !crate::tick::container_access::can_open(state, *position) {
            return;
        }
        if kind == mc_inventory::MenuKind::Beacon {
            crate::beacon::open(state, entity, *connection, *position, changes);
            return;
        }
        if kind.is_station() {
            stations::open(state, entity, *connection, *position, kind, title, changes);
            return;
        }
        // One storage per cell; the menu shows them back to back
        // (a double chest's two halves share its 54 slots).
        let cells = container_cells(state, (position.x, position.y, position.z));
        if crate::maps::loot::before_open(state, *connection, input, &cells) {
            return;
        }
        let each = size / cells.len();
        for cell in &cells {
            let storage =
                state
                    .block_entities
                    .get_or_insert_with(*cell, || crate::tick::BlockEntityState {
                        slots: vec![mc_data::ItemStack::EMPTY; each],
                        furnace: None,
                    });
            // Resize legacy/smaller storages to the menu size.
            if storage.slots.len() != each {
                storage.slots.resize(each, mc_data::ItemStack::EMPTY);
            }
        }
        let slots = container_slots(state, &cells);
        let rules = state.registry.item_rules();
        let effects = state
            .players
            .get_mut(&entity)
            .map(|player| player.open_menu(&rules, kind, title, &slots))
            .unwrap_or_default();
        apply_player_effects(state, *connection, entity, effects, changes);
        crate::statistics::opened(state, entity, *position);
        if matches!(
            kind,
            mc_inventory::MenuKind::Chest { .. } | mc_inventory::MenuKind::ShulkerBox
        ) {
            crate::piglin::anger::opened(state, entity);
        }
        state
            .open_containers
            .insert(entity, (position.x, position.y, position.z));
        if matches!(kind, mc_inventory::MenuKind::Furnace(_)) {
            let properties = state
                .block_entities
                .get_mut(&(position.x, position.y, position.z))
                .expect("opened container storage")
                .furnace
                .get_or_insert_with(Default::default)
                .properties();
            let window = state.players[&entity]
                .open
                .as_ref()
                .expect("opened menu")
                .window;
            for (property, value) in properties.into_iter().enumerate() {
                state.push_player(
                    *connection,
                    PlayerChange::MenuProperty {
                        window,
                        property: property as i16,
                        value: value as i16,
                    },
                );
            }
        }
        if kind == mc_inventory::MenuKind::BrewingStand {
            crate::brewing::opened(state, entity, *connection, *position);
        }
        if kind == mc_inventory::MenuKind::Crafter {
            crate::crafter::opened(state, entity, *position);
        }
        return;
    }
    if crate::end_portals::use_eye(state, entity, *hand, *position) {
        return;
    }
    if crate::end_fight::use_crystal(state, entity, *position, *hand, changes) {
        return;
    }
    if crate::dimensions::rules::use_block(state, entity, *position, *hand, intents) {
        return;
    }
    // Beds put the player to sleep.
    if crate::sleep::use_bed(state, entity, *connection, *position) {
        return;
    }
    if use_bell(state, *connection, *position, *face) {
        return;
    }
    // An occupied hand while sneaking skips the block reaction, not the
    // held item's use-on-block path below.
    if !crate::tick::secondary_use(state, entity)
        && use_interactive_block(state, entity, *hand, *position, intents)
    {
        return;
    }
    // Otherwise place the held block item (vanilla placement
    // state, second cell of doors and beds).
    let held = state
        .players
        .get(&entity)
        .map(|player| {
            player
                .inventory
                .slots
                .get(held_slot_index(player, *hand))
                .cloned()
                .unwrap_or(mc_data::ItemStack::EMPTY)
        })
        .unwrap_or(mc_data::ItemStack::EMPTY);
    if crate::jukebox::use_on(state, entity, *hand, *position, changes) {
        return;
    }
    if held.is_empty() {
        if !crate::signs::use_on(state, entity, *hand, *position) {
            *place = Some(held);
        }
        return;
    }
    if crate::vault::use_key(state, entity, *hand, *position, &held, changes) {
        return;
    }
    if crate::vanilla_interact::axe(state, entity, *hand, *position)
        || crate::brushing::use_on(state, entity, *hand)
    {
        return;
    }
    if crate::fire::use_on(
        state,
        entity,
        *hand,
        *position,
        mc_placement::Face::from_code(*face),
        changes,
    ) {
        return;
    }
    // Plugin-owned tools replace the clicked block (chisel-style edits).
    if let Some(intent) = crate::block_tools::use_intent(
        state,
        entity,
        *hand,
        *position,
        mc_placement::Face::from_code(*face),
        &held,
    ) {
        intents.push(intent);
        return;
    }
    // Hoes till soil and bone meal grows crops.
    if let Some(intent) = crate::farming::use_intent(
        state,
        entity,
        *hand,
        *position,
        mc_placement::Face::from_code(*face),
        &held,
    ) {
        intents.push(intent);
        return;
    }
    if crate::bees::use_on(state, entity, *hand, *position, &held, changes) {
        return;
    }
    if !crate::tick::secondary_use(state, entity)
        && crate::fluids::cauldron_click(state, *position, &held)
    {
        if let Some(mut intent) =
            crate::fluids::plan_cauldron(state, entity, *hand, *position, &held)
        {
            intent.seq = state.next_seq(entity);
            intents.push(intent);
        } else {
            crate::build_precommit::repair(state, *connection, vec![*position]);
        }
        return;
    }
    if crate::cauldron_wash::use_on(state, entity, *hand, *position, changes) {
        return;
    }
    if crate::campfire::use_food(state, entity, *hand, *position, &held) {
        return;
    }
    if crate::signs::use_on(state, entity, *hand, *position) {
        return;
    }
    if crate::projectiles::weapons::use_rocket_on_block(
        state,
        entity,
        *hand,
        *position,
        mc_placement::Face::from_code(*face),
        *cursor,
    ) {
        return;
    }
    *place = Some(held);
}

/// Hand use of a door, trapdoor, fence gate, lever or button. Returns whether
/// the block reacts to a hand at all (and so consumed the click).
fn use_interactive_block(
    state: &mut TickState,
    entity: EntityId,
    hand: Hand,
    position: BlockPos,
    intents: &mut Vec<Intent>,
) -> bool {
    let rotation = state
        .entities
        .slot_of(entity)
        .map(|slot| state.entities.rot(slot));
    let Some([yaw, _, _]) = rotation else {
        return false;
    };
    let Some(cells) =
        mc_placement::use_block(&state.registry.blocks, position, yaw, &|pos: BlockPos| {
            state.world.block_at(pos.x, pos.y, pos.z)
        })
    else {
        return false;
    };
    let Some(block_expect) = cells
        .iter()
        .map(|(pos, _)| {
            state
                .world
                .block_at(pos.x, pos.y, pos.z)
                .map(|current| (*pos, current))
        })
        .collect::<Option<Vec<_>>>()
    else {
        return true;
    };
    let seq = state.next_seq(entity);
    intents.push(Intent {
        actor: entity,
        seq,
        kind: IntentKind::UseBlock {
            pos: position,
            hand: Some(hand),
        },
        footprint: Footprint {
            block_expect,
            block_write: cells,
            ..Default::default()
        },
    });
    true
}

/// Handles the vanilla bell block action and returns whether `position` was a bell.
fn use_bell(
    state: &mut TickState,
    connection: ConnectionId,
    position: BlockPos,
    parameter: u8,
) -> bool {
    let Some(state_id) = state.world.block_at(position.x, position.y, position.z) else {
        return false;
    };
    let Some(block_state) = state
        .registry
        .blocks
        .by_id(mc_world::BlockStateId(state_id))
    else {
        return false;
    };
    if block_state.block.id.path() != "bell" {
        return false;
    }
    let Ok(block) = u32::try_from(block_state.block.raw_id) else {
        return false;
    };
    let settlement = state
        .settlements
        .records()
        .find(|record| record.anchor == [position.x, position.y, position.z])
        .map(|record| record.id);
    crate::redstone::ring_bell(state, position, block, state_id, parameter);
    if let Some(settlement) = settlement {
        crate::settlements::ui::open_for_settlement(state, connection, settlement);
    }
    true
}

pub(in crate::tick) fn interact_entity(
    state: &mut TickState,
    (connection, target, hand, location): (&ConnectionId, &EntityId, &Hand, &[f64; 3]),
    input: &PlayerInput,
    intents: &mut Vec<Intent>,
    changes: &mut ChangeSet,
) {
    let Some(entity) = state.connections.by_connection.get(connection).copied() else {
        return;
    };
    let (Some(_), Some(target_slot)) = (
        state.entities.slot_of(entity),
        state.entities.slot_of(*target),
    ) else {
        return;
    };
    if !within_entity_reach(state, entity, *target)
        || !crate::plugin_player::allows_entity(state, entity, *target)
    {
        return;
    }
    let secondary = matches!(input, PlayerInput::InteractEntitySecondary { .. });
    if crate::fluids::capture_mob(state, entity, *target, *hand, secondary, changes) {
        return;
    }
    if crate::armor_stand::interact(state, entity, *target, *hand, *location)
        || crate::item_frame::interact(state, entity, *target, *hand)
    {
        crate::plugin::entity_interaction(state, entity, *target, *hand, secondary, None);
        return;
    }
    if crate::golems::repair(state, entity, *target, *hand) {
        crate::plugin::entity_interaction(state, entity, *target, *hand, secondary, None);
        return;
    }
    if crate::hostile::ignite(state, entity, *target, *hand) {
        crate::plugin::entity_interaction(state, entity, *target, *hand, secondary, None);
        return;
    }
    if crate::piglin::interact(state, entity, *target, *hand) {
        crate::plugin::entity_interaction(state, entity, *target, *hand, secondary, None);
        return;
    }
    if crate::golden_dandelion::interact(state, entity, *target, *hand) {
        crate::plugin::entity_interaction(state, entity, *target, *hand, secondary, None);
        return;
    }
    if crate::allay::interact(state, entity, *target, *hand, changes) {
        crate::plugin::entity_interaction(state, entity, *target, *hand, secondary, None);
        return;
    }
    if crate::copper_golem::interact(state, entity, *target, *hand) {
        crate::plugin::entity_interaction(state, entity, *target, *hand, secondary, None);
        return;
    }
    if crate::vehicles::interact(state, entity, *target, *hand, secondary, changes) {
        crate::plugin::entity_interaction(state, entity, *target, *hand, secondary, None);
        return;
    }
    if crate::armadillo::interact(state, entity, *target, *hand) {
        crate::plugin::entity_interaction(state, entity, *target, *hand, secondary, None);
        return;
    }
    let first_intent = intents.len();
    if crate::mounts::interact(state, entity, *target, *hand, secondary, intents) {
        crate::plugin::entity_interaction(
            state,
            entity,
            *target,
            *hand,
            secondary,
            intents.get(first_intent),
        );
        return;
    }
    if crate::villager::conversion::interact(state, entity, target_slot, *hand) {
        crate::plugin::entity_interaction(state, entity, *target, *hand, secondary, None);
        return;
    }
    if (secondary
        && crate::settlements::charter::conversation::open(state, *connection, target_slot, *hand))
        || merchant::open(state, entity, *target, *connection, *hand, changes)
    {
        crate::plugin::entity_interaction(state, entity, *target, *hand, secondary, None);
        return;
    }
    let first_intent = intents.len();
    if crate::dolphin::interact(state, entity, *target, *hand, intents) {
        crate::plugin::entity_interaction(
            state,
            entity,
            *target,
            *hand,
            secondary,
            intents.get(first_intent),
        );
        return;
    }
    let first_intent = intents.len();
    crate::entity_life::interact(state, entity, *target, *hand, intents);
    if let Some(intent) = intents.get(first_intent) {
        crate::plugin::entity_interaction(state, entity, *target, *hand, secondary, Some(intent));
    }
}

pub(in crate::tick) fn use_item(
    state: &mut TickState,
    entity: EntityId,
    (connection, hand, yaw, pitch): (&ConnectionId, &Hand, &f32, &f32),
    intents: &mut Vec<Intent>,
    changes: &mut ChangeSet,
) {
    let Some(slot) = state.entities.slot_of(entity) else {
        return;
    };
    // Vanilla use packets carry the look direction used by blocking.
    state.entities.set_rot(slot, *yaw, *pitch);
    if crate::physical_defense::set_item_use(state, slot, *hand, true) {
        super::super::players::set_player_active_hand(state, slot, Some(*hand));
        return;
    }
    if crate::physical_attacks::try_use(state, slot, *hand)
        != crate::physical_attacks::AttackAdmission::NotCustom
    {
        return;
    }
    if crate::maps::use_empty(state, entity, *hand, changes)
        || crate::tick::book_actions::use_item(state, entity, *hand)
        || crate::brushing::use_on(state, entity, *hand)
    {
        return;
    }
    if crate::vehicles::place(state, entity, *hand, None, changes) {
        return;
    }
    if let Some(bucket) =
        crate::fluids::BucketRay::cast(state, entity, *hand, bucket_eye(state, slot), *yaw, *pitch)
    {
        if let Some(mut intent) = bucket.plan(state) {
            intent.seq = state.next_seq(entity);
            intents.push(intent);
        } else {
            let positions = bucket.prediction().map_or_else(Vec::new, Vec::from);
            crate::build_precommit::repair(state, *connection, positions);
        }
        return;
    }
    if crate::projectiles::weapons::use_item(state, entity, *hand) {
        return;
    }
    let rules = state.registry.item_rules();
    let player_type = crate::entities::player_type_id() as i32;
    if crate::plugin_inventories::has_reservations_for_player(state, entity) {
        let Some(player) = state.players.get(&entity) else {
            return;
        };
        let mut swapped = false;
        let plan = player.plan_inventory_transition(&[], |candidate, _| {
            let effects = candidate.swap_equippable(&rules, *hand, player_type);
            swapped = effects.is_some();
            effects.unwrap_or_default()
        });
        let effects =
            if crate::plugin_inventories::below_player_floors(state, entity, plan.player_slots()) {
                inventory_transition_refused(state, entity)
            } else {
                let player = state
                    .players
                    .get_mut(&entity)
                    .expect("prepared equipment owner");
                let effects = player.apply_inventory_transition(plan, &mut []);
                if !swapped {
                    player.use_item(&rules, *hand);
                }
                effects
            };
        apply_player_effects(state, *connection, entity, effects, changes);
        return;
    }
    let effects = state.players.get_mut(&entity).and_then(|player| {
        let effects = player.swap_equippable(&rules, *hand, player_type);
        if effects.is_none() {
            player.use_item(&rules, *hand);
        }
        effects
    });
    if let Some(effects) = effects {
        apply_player_effects(state, *connection, entity, effects, changes);
    }
}

pub(in crate::tick) fn release_use_item(state: &mut TickState, connection: &ConnectionId) {
    let Some(entity) = state.connections.by_connection.get(connection).copied() else {
        return;
    };
    let Some(slot) = state.entities.slot_of(entity) else {
        return;
    };
    if crate::projectiles::weapons::release(state, entity) {
        return;
    }
    if crate::physical_defense::set_item_use(state, slot, mc_domain::Hand::Main, false)
        || crate::physical_attacks::try_release(state, slot)
            != crate::physical_attacks::AttackAdmission::NotCustom
    {
        return;
    }
    if let Some(player) = state.players.get_mut(&entity) {
        player.release_use_item();
    }
}
