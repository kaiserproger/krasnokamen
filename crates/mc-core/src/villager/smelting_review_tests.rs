//! Regression tests for furnace task custody and stalled loads.
use super::*;
use crate::boundary::BlockPos;
use crate::entities::EntitySlot;
use crate::villager::smelting;

fn step(state: &mut TickState, slot: EntitySlot) -> Option<Option<BlockPos>> {
    let mut worker = state.entities.row_mut(slot).villager.take().unwrap();
    let result = smelting::work(state, slot, &mut worker);
    state.entities.row_mut(slot).villager = Some(worker);
    result
}

fn legacy_load(state: &mut TickState, slot: EntitySlot) {
    // Deserialize the actual old persisted shape; do not invent a receipt for it.
    let task = serde_json::from_value(serde_json::json!({
        "furnace": [FURNACE.0, FURNACE.1, FURNACE.2],
        "phase": "Load"
    }))
    .unwrap();
    state
        .entities
        .row_mut(slot)
        .villager
        .as_mut()
        .unwrap()
        .smelting = Some(task);
}

fn assert_not_loading(state: &TickState, slot: EntitySlot) {
    let worker = state.entities.row(slot).villager.as_ref().unwrap();
    assert!(
        !worker
            .smelting
            .is_some_and(|task| task.phase == smelting::Phase::Load),
        "no available fuel must not leave the worker parked in Load: {:?}",
        worker.smelting
    );
}

#[test]
fn unfueled_furnace_without_fuel_does_not_park_fresh_or_legacy_task() {
    for persisted in [false, true] {
        let (mut state, worker, _) = setup();
        let slot = state.entities.slot_of(worker).unwrap();
        let raw = mining::item_id(&state, "raw_iron").unwrap();
        state.block_entities.get_mut(&CHEST).unwrap().slots[1] = ItemStack::EMPTY;
        // Move one ore from storage into the already committed furnace batch.
        state.block_entities.get_mut(&CHEST).unwrap().slots[0].count -= 1;
        state.block_entities.get_mut(&FURNACE).unwrap().slots[0] = ItemStack::new(raw, 1);
        if persisted {
            legacy_load(&mut state, slot);
        }
        state.entities.set_pos(slot, [10.5, 201.0, 3.5]);
        let before = counts(&state);
        step(&mut state, slot);
        assert_eq!(
            counts(&state),
            before,
            "stock must be conserved, persisted={persisted}"
        );
        assert_eq!(state.block_entities[&FURNACE].slots[0].count, 1);
        assert!(state.block_entities[&FURNACE].slots[1].is_empty());
        assert_not_loading(&state, slot);
    }
}

#[test]
fn legacy_load_does_not_burn_unrelated_carried_wool_or_planks() {
    for name in ["white_wool", "oak_planks"] {
        let (mut state, worker, _) = setup();
        let slot = state.entities.slot_of(worker).unwrap();
        let raw = mining::item_id(&state, "raw_iron").unwrap();
        let unrelated = mining::item_id(&state, name).unwrap();
        state.block_entities.get_mut(&CHEST).unwrap().slots[0].count -= 1;
        state.block_entities.get_mut(&FURNACE).unwrap().slots[0] = ItemStack::new(raw, 1);
        state
            .entities
            .row_mut(slot)
            .villager
            .as_mut()
            .unwrap()
            .inventory[0] = Some(ItemStack::new(unrelated, 4));
        legacy_load(&mut state, slot);
        state.entities.set_pos(slot, [10.5, 201.0, 3.5]);
        let before = counts(&state);
        step(&mut state, slot);
        assert_eq!(counts(&state), before, "stock must be conserved for {name}");
        assert!(
            state.block_entities[&FURNACE].slots[1].is_empty(),
            "legacy task must not insert unrelated {name} as fuel"
        );
        assert_not_loading(&state, slot);
    }
}

#[test]
fn fetched_ore_and_fuel_load_while_unrelated_carry_remains_untouched() {
    let (mut state, worker, _) = setup();
    let slot = state.entities.slot_of(worker).unwrap();
    let raw = mining::item_id(&state, "raw_iron").unwrap();
    let coal = mining::item_id(&state, "coal").unwrap();
    // Held shears satisfy this fixture's entire iron demand.
    let diamond = mining::item_id(&state, "diamond").unwrap();
    state
        .entities
        .row_mut(slot)
        .villager
        .as_mut()
        .unwrap()
        .inventory[0] = Some(ItemStack::new(diamond, 1));
    let before = counts(&state);
    assert_eq!(step(&mut state, slot), Some(None), "fetch ore");
    assert_eq!(state.block_entities[&CHEST].slots[0].count, 7);
    assert_eq!(step(&mut state, slot), Some(None), "fetch fuel");
    assert_eq!(state.block_entities[&CHEST].slots[1].count, 2);
    state.entities.set_pos(slot, [10.5, 201.0, 3.5]);
    assert_eq!(step(&mut state, slot), Some(None), "load furnace");
    let furnace = &state.block_entities[&FURNACE].slots;
    assert_eq!((furnace[0].item_id, furnace[0].count), (raw, 2));
    assert_eq!((furnace[1].item_id, furnace[1].count), (coal, 1));
    let held = &state
        .entities
        .row(slot)
        .villager
        .as_ref()
        .unwrap()
        .inventory[0];
    assert_eq!(
        held.as_ref().map(|stack| (stack.item_id, stack.count)),
        Some((diamond, 1))
    );
    assert_eq!(
        counts(&state),
        before,
        "transfers must conserve all physical stock"
    );
}

#[test]
fn fresh_task_inserts_only_fetched_fuel_not_other_carried_fuel() {
    let (mut state, worker, _) = setup();
    let slot = state.entities.slot_of(worker).unwrap();
    let diamond = mining::item_id(&state, "diamond").unwrap();
    let wool = mining::item_id(&state, "white_wool").unwrap();
    let coal = mining::item_id(&state, "coal").unwrap();
    // Occupy the first slot so the actual ore and coal receipts refer to
    // later slots. Add unrelated wool before the load, not to the receipt.
    state
        .entities
        .row_mut(slot)
        .villager
        .as_mut()
        .unwrap()
        .inventory[0] = Some(ItemStack::new(diamond, 1));
    assert_eq!(step(&mut state, slot), Some(None));
    assert_eq!(step(&mut state, slot), Some(None));
    let inventory = &mut state
        .entities
        .row_mut(slot)
        .villager
        .as_mut()
        .unwrap()
        .inventory;
    inventory[3] = inventory[0].take();
    inventory[0] = Some(ItemStack::new(wool, 4));
    state.entities.set_pos(slot, [10.5, 201.0, 3.5]);
    let before = counts(&state);
    assert_eq!(step(&mut state, slot), Some(None));
    let fuel = &state.block_entities[&FURNACE].slots[1];
    assert_eq!((fuel.item_id, fuel.count), (coal, 1));
    let held = &state
        .entities
        .row(slot)
        .villager
        .as_ref()
        .unwrap()
        .inventory[0];
    assert_eq!(
        held.as_ref().map(|stack| (stack.item_id, stack.count)),
        Some((wool, 4))
    );
    assert_eq!(
        counts(&state),
        before,
        "transfers must conserve all physical stock"
    );
}

const PLAYER: mc_domain::ConnectionId = mc_domain::ConnectionId(1);
const AT: [i32; 3] = [FURNACE.0, FURNACE.1, FURNACE.2];

fn load_for_custody_test(state: &mut TickState, worker: EntitySlot, raw: u32, coal: u32) {
    assert_eq!(step(state, worker), Some(None), "fetch ore");
    assert_eq!(step(state, worker), Some(None), "fetch fuel");
    arrive(state, worker, AT);
    assert_eq!(step(state, worker), Some(None), "load furnace");
    assert_eq!(
        state.block_entities[&FURNACE].slots[..2],
        [ItemStack::new(raw, 2), ItemStack::new(coal, 1)]
    );
    assert_eq!(step(state, worker), Some(None), "finish the load task");
}

fn custody_player(state: &mut TickState, raw: u32, amount: i32) -> EntityId {
    // Accept native player packets without putting an AI/cooking tick between
    // the two actions that exchange custody.
    state.tick_control.set_frozen(true);
    let actor = crate::plugin_tests::join_native_player(state);
    state.players.get_mut(&actor).unwrap().inventory.slots[0] = ItemStack::new(raw, amount);
    actor
}

fn open_custody_furnace(state: &mut TickState, actor: EntityId) {
    let slots = &state.block_entities[&FURNACE].slots;
    state.players.get_mut(&actor).unwrap().open_menu(
        &state.registry.item_rules(),
        mc_inventory::MenuKind::Furnace(mc_data::recipes::CookingKind::Furnace),
        "Furnace".into(),
        slots,
    );
    state.open_containers.insert(actor, FURNACE);
}

fn custody_click(
    state: &mut TickState,
    actor: EntityId,
    slot: i16,
    button: i8,
    mode: mc_inventory::ClickMode,
) {
    let menu = state.players[&actor].open.as_ref().unwrap();
    let click = crate::boundary::PlayerInput::ContainerClick {
        connection: PLAYER,
        window: menu.window,
        state_id: menu.state_id,
        slot,
        button,
        mode,
    };
    crate::tick::run_tick(state, &[click]);
}

fn end_iron_demand(state: &mut TickState, worker: EntitySlot) {
    let wool = mining::item_id(state, "white_wool").unwrap();
    state.block_entities.get_mut(&CHEST).unwrap().slots[3] = ItemStack::new(wool, 3);
    // The demand plan advances independently of the frozen menu actions.
    state.tick += crate::settlements::construction::PLAN_CADENCE;
    let town = state
        .entities
        .row(worker)
        .villager
        .as_ref()
        .unwrap()
        .settlement
        .unwrap();
    assert_eq!(
        crate::settlements::construction::iron_demand(state, town, None),
        0
    );
}

#[test]
fn furnace_recovery_cannot_withdraw_byte_identical_player_replacement() {
    use mc_inventory::ClickMode;
    for one_click in [false, true] {
        let (mut state, worker, _) = setup();
        let worker = state.entities.slot_of(worker).unwrap();
        let raw = mining::item_id(&state, "raw_iron").unwrap();
        let coal = mining::item_id(&state, "coal").unwrap();
        let actor = custody_player(&mut state, raw, 2);
        load_for_custody_test(&mut state, worker, raw, coal);
        open_custody_furnace(&mut state, actor);
        if !one_click {
            custody_click(&mut state, actor, 0, 1, ClickMode::Swap);
            assert!(state.block_entities[&FURNACE].slots[0].is_empty());
            assert_eq!(
                state.players[&actor].inventory.slots[1],
                ItemStack::new(raw, 2)
            );
        }
        custody_click(&mut state, actor, 0, 0, ClickMode::Swap);
        assert_eq!(
            state.block_entities[&FURNACE].slots[0],
            ItemStack::new(raw, 2)
        );
        let withdrawn_slot = if one_click { 0 } else { 1 };
        assert_eq!(
            state.players[&actor].inventory.slots[withdrawn_slot],
            ItemStack::new(raw, 2)
        );
        end_iron_demand(&mut state, worker);
        step(&mut state, worker);
        assert_eq!(
            state.block_entities[&FURNACE].slots[0],
            ItemStack::new(raw, 2),
            "recovery must not take the player's byte-identical replacement (one_click={one_click})"
        );
        assert_eq!(
            state.block_entities[&CHEST].slots[0],
            ItemStack::new(raw, 7)
        );
        assert_eq!(counts(&state).get(&raw), Some(&9));
    }
}

#[test]
fn furnace_recovery_returns_only_the_uncooked_town_remainder_after_an_append() {
    let (mut state, worker, _) = setup();
    let worker = state.entities.slot_of(worker).unwrap();
    let raw = mining::item_id(&state, "raw_iron").unwrap();
    let coal = mining::item_id(&state, "coal").unwrap();
    let iron = mining::item_id(&state, "iron_ingot").unwrap();
    let actor = custody_player(&mut state, raw, 2);
    load_for_custody_test(&mut state, worker, raw, coal);
    let mut writes = Vec::new();
    for _ in 0..200 {
        crate::tick::tick_furnaces(&mut state, &mut writes, None);
        for (at, block) in writes.drain(..) {
            state.world.set_block(at.x, at.y, at.z, block);
        }
    }
    assert_eq!(
        state.block_entities[&FURNACE].slots[0],
        ItemStack::new(raw, 1)
    );
    assert_eq!(
        state.block_entities[&FURNACE].slots[2],
        ItemStack::new(iron, 1)
    );
    open_custody_furnace(&mut state, actor);
    // Quick-move hotbar zero into the still-occupied, compatible input.
    custody_click(&mut state, actor, 30, 0, mc_inventory::ClickMode::QuickMove);
    assert!(state.players[&actor].inventory.slots[0].is_empty());
    assert_eq!(
        state.block_entities[&FURNACE].slots[0],
        ItemStack::new(raw, 3)
    );
    end_iron_demand(&mut state, worker);

    assert_eq!(
        step(&mut state, worker),
        Some(None),
        "collect native output"
    );
    assert!(state.block_entities[&FURNACE].slots[2].is_empty());
    arrive(&mut state, worker, [CHEST.0, CHEST.1, CHEST.2]);
    assert_eq!(step(&mut state, worker), Some(None), "bank native output");
    assert!(
        state.block_entities[&CHEST]
            .slots
            .contains(&ItemStack::new(iron, 1))
    );

    arrive(&mut state, worker, AT);
    assert_eq!(
        step(&mut state, worker),
        Some(None),
        "recover leftover town ore"
    );
    assert_eq!(
        state.block_entities[&FURNACE].slots[0],
        ItemStack::new(raw, 2)
    );
    arrive(&mut state, worker, [CHEST.0, CHEST.1, CHEST.2]);
    assert_eq!(step(&mut state, worker), Some(None), "bank recovered ore");
    assert_eq!(
        state.block_entities[&CHEST].slots[0],
        ItemStack::new(raw, 8)
    );
    assert_eq!(counts(&state).get(&raw), Some(&10));
}
