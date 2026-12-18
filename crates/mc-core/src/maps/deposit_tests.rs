//! The loot worker is gated: every observation before release is independent of
//! thread scheduling, and a single input edge must suffice after it answers.
use super::*;
use crate::command_locate::{
    LocateLane, StructureLookupRequest, await_queued_search, submit_structure_lookup,
};
use crate::crafter::tests::{block, hold_block, stack};
use mc_world::BlockPos;

const SOURCE: BlockPos = BlockPos { x: -1, y: 80, z: 0 };
const KEY: (i32, i32, i32) = (-1, 80, 0);
const TARGET: (i32, i32, i32) = (0, 80, 0);

fn machine(name: &str, item: &str, count: i32) -> (TickState, std::sync::mpsc::Sender<()>) {
    let (mut state, gate) = explorer_fixture();
    let facing = if name == "crafter" {
        ("orientation", "east_up")
    } else {
        ("facing", "east")
    };
    let id = block(&state, name, &[facing]);
    state.world.set_block(SOURCE.x, SOURCE.y, SOURCE.z, id);
    state.world.fold_overlay();
    if name == "crafter" {
        crate::crafter::register(&mut state, SOURCE);
    } else {
        crate::redstone::containers::register(&mut state, SOURCE);
    }
    let input = stack(&state, item, count);
    state.block_entities.get_mut(&KEY).unwrap().slots[0] = input;
    (state, gate)
}

fn deliver(state: &mut TickState, gate: &std::sync::mpsc::Sender<()>) {
    gate.send(()).unwrap();
    assert!(await_queued_search(
        state,
        LocateLane::Interactive,
        std::time::Duration::from_secs(10)
    ));
}

fn check_delivery(state: &TickState, product: &str, count: i32) {
    let slots = &state.block_entities[&TARGET].slots;
    assert_eq!(slots.iter().filter_map(map_id).collect::<Vec<_>>(), [0]);
    assert_eq!(state.maps.records[&0].destination, Some([328, 64, 8]));
    let item = stack(state, product, 1).item_id;
    assert_eq!(
        slots
            .iter()
            .filter(|s| s.item_id == item)
            .map(|s| s.count)
            .sum::<i32>(),
        count
    );
    assert_eq!(state.block_entities[&KEY].slots[0].count, 1);
    assert!(
        !state
            .entities
            .slots()
            .any(|slot| state.entities.row(slot).item.is_some())
    );
}

#[test]
fn one_pulse_delivers_after_explorer_lookup_without_early_debit_or_ejection() {
    for (name, input, product, count) in [
        ("crafter", "oak_log", "oak_planks", 4),
        ("dropper", "stone", "stone", 1),
    ] {
        let (mut state, gate) = machine(name, input, 2);
        let power = BlockPos { x: -2, ..SOURCE };
        let on = block(&state, "redstone_block", &[]);
        for (id, ticks) in [(on, 3), (state.registry.states.air, 9)] {
            state.world.set_block(power.x, power.y, power.z, id);
            crate::redstone::neighbours(&mut state, &[(power, id)]);
            state.world.fold_overlay();
            for _ in 0..ticks {
                run_tick(&mut state, &[]);
                assert_eq!(state.block_entities[&KEY].slots[0].count, 2);
                assert!(!state.block_entities.contains_key(&TARGET));
            }
        }
        deliver(&mut state, &gate);
        for _ in 0..16 {
            run_tick(&mut state, &[]);
        }
        check_delivery(&state, product, count);
    }
}

#[test]
fn hopper_waits_for_locate_capacity_then_wakes_without_inventory_edits() {
    let (mut state, gate) = machine("hopper", "stone", 2);
    for _ in 0..2 {
        submit_structure_lookup(
            &mut state,
            StructureLookupRequest {
                connection: crate::command_console::CONNECTION,
                origin: TARGET,
                destination: mc_data::Identifier::parse("minecraft:on_ocean_explorer_maps")
                    .unwrap(),
                search_radius_rings: 100,
                skip_existing_chunks: true,
                referenced: vec![],
                reply: Box::new(|_, hit| assert_eq!(hit.unwrap().x, 328)),
                on_failure: None,
            },
        )
        .unwrap();
    }
    for _ in 0..8 {
        run_tick(&mut state, &[]);
    }
    assert_eq!(state.block_entities[&KEY].slots[0].count, 2);
    assert!(state.maps.pending_loot.is_empty());
    for _ in 0..3 {
        deliver(&mut state, &gate);
    }
    run_tick(&mut state, &[]);
    check_delivery(&state, "stone", 1);
}

fn waiting_open() -> (TickState, std::sync::mpsc::Sender<()>, mc_domain::EntityId) {
    let (mut state, gate) = explorer_fixture();
    let connection = ConnectionId(1);
    let actor = state.connections.entity_of(connection).unwrap();
    let slot = state.entities.slot_of(actor).unwrap();
    state.entities.set_pos(slot, [0.5, 81.0, 0.5]);
    for _ in 0..2 {
        submit_structure_lookup(
            &mut state,
            StructureLookupRequest {
                connection,
                origin: TARGET,
                destination: mc_data::Identifier::parse("minecraft:on_ocean_explorer_maps")
                    .unwrap(),
                search_radius_rings: 100,
                skip_existing_chunks: true,
                referenced: vec![],
                reply: Box::new(|_, hit| assert_eq!(hit.unwrap().x, 328)),
                on_failure: None,
            },
        )
        .unwrap();
    }
    run_tick(&mut state, &[open_input(1)]);
    assert!(!state.block_entities.contains_key(&TARGET));
    assert!(state.players[&actor].open.is_none());
    (state, gate, actor)
}

#[test]
fn a_replaced_container_does_not_inherit_the_waiting_click() {
    let (mut state, gate, actor) = waiting_open();
    let barrel = block(&state, "barrel", &[]);
    state.world.set_block(0, 80, 0, barrel);
    state.world.fold_overlay();
    deliver(&mut state, &gate);
    deliver(&mut state, &gate);
    run_tick(&mut state, &[]);
    assert!(state.players[&actor].open.is_none());
    assert!(state.maps.records.is_empty());
}

#[test]
fn one_open_behind_a_full_owner_queue_reaches_the_menu_when_capacity_returns() {
    let (mut state, gate, actor) = waiting_open();
    deliver(&mut state, &gate);
    run_tick(&mut state, &[]);
    assert_eq!(state.maps.pending_loot.len(), 1);
    deliver(&mut state, &gate);
    deliver(&mut state, &gate);
    run_tick(&mut state, &[]);
    assert!(state.players[&actor].open.is_some());
    assert_eq!(
        state.block_entities[&TARGET]
            .slots
            .iter()
            .filter_map(map_id)
            .collect::<Vec<_>>(),
        [0]
    );
}

fn lose_first_worker(state: &mut TickState, inputs: &[PlayerInput]) {
    let (release, wait) = std::sync::mpsc::channel();
    let wait = parking_lot::Mutex::new(wait);
    state.locate.arm_interactive_gate(Arc::new(move || {
        wait.lock().recv().unwrap();
        panic!("lose the worker before it can answer");
    }));
    run_tick(state, inputs);
    assert_eq!(state.maps.pending_loot.len(), 1);
    release.send(()).unwrap();
    assert!(await_queued_search(
        state,
        LocateLane::Interactive,
        std::time::Duration::from_secs(10)
    ));
    assert!(!state.block_entities.contains_key(&TARGET));
    assert_eq!(
        state.maps.pending_loot.len(),
        1,
        "no owner after losing the only job"
    );
}

#[test]
fn a_lost_worker_does_not_consume_the_openers_only_click() {
    let (mut state, gate) = explorer_fixture();
    let actor = state.connections.entity_of(ConnectionId(1)).unwrap();
    let slot = state.entities.slot_of(actor).unwrap();
    state.entities.set_pos(slot, [0.5, 81.0, 0.5]);
    lose_first_worker(&mut state, &[open_input(1)]);
    deliver(&mut state, &gate);
    run_tick(&mut state, &[]);
    assert!(state.players[&actor].open.is_some());
    assert_eq!(state.maps.next_id, 1);
}

#[test]
fn losing_the_replacement_worker_stops_without_debit_or_a_third_job() {
    let (mut state, gate) = machine("hopper", "stone", 2);
    lose_first_worker(&mut state, &[]);
    // Removing the generator's gate ends the second worker in its lookup.
    drop(gate);
    assert!(await_queued_search(
        &mut state,
        LocateLane::Interactive,
        std::time::Duration::from_secs(10)
    ));
    assert!(state.maps.pending_loot.is_empty());
    assert_eq!(state.block_entities[&KEY].slots[0].count, 2);
    assert!(!state.block_entities.contains_key(&TARGET));
}

#[test]
fn a_lost_worker_hands_the_unpaid_hopper_intent_to_its_replacement() {
    let (mut state, gate) = machine("hopper", "stone", 2);
    lose_first_worker(&mut state, &[]);
    assert_eq!(state.block_entities[&KEY].slots[0].count, 2);
    deliver(&mut state, &gate);
    run_tick(&mut state, &[]);
    check_delivery(&state, "stone", 1);
}

#[test]
fn a_failed_lookup_keeps_the_hopper_payment_until_a_new_capacity_signal() {
    let (mut state, gate) = machine("hopper", "stone", 2);
    run_tick(&mut state, &[]);
    let release = crate::command_locate::take_pending_callback_release(&mut state).unwrap();
    release(&mut state, crate::command_locate::LookupFailure::Refused);
    assert_eq!(state.block_entities[&KEY].slots[0].count, 2);
    assert!(state.maps.pending_loot.is_empty());
    assert!(!state.block_entities.contains_key(&TARGET));
    // The original worker response is stale. Only a new capacity signal
    // from an accepted job may hand the device back to a live lookup.
    deliver(&mut state, &gate);
    assert!(state.maps.pending_loot.is_empty());
    submit_structure_lookup(
        &mut state,
        StructureLookupRequest {
            connection: ConnectionId(1),
            origin: TARGET,
            destination: mc_data::Identifier::parse("minecraft:on_ocean_explorer_maps").unwrap(),
            search_radius_rings: 100,
            skip_existing_chunks: true,
            referenced: vec![],
            reply: Box::new(|_, hit| assert_eq!(hit.unwrap().x, 328)),
            on_failure: None,
        },
    )
    .unwrap();
    deliver(&mut state, &gate);
    assert_eq!(state.maps.pending_loot.len(), 1);
    assert!(!state.block_entities.contains_key(&TARGET));
    deliver(&mut state, &gate);
    run_tick(&mut state, &[]);
    check_delivery(&state, "stone", 1);
}

#[test]
fn reservation_before_or_during_lookup_keeps_unopened_chest_sealed() {
    for during in [false, true] {
        let (mut state, gate) = machine("hopper", "stone", 1);
        if during {
            run_tick(&mut state, &[]);
        }
        hold_block(&mut state, SOURCE, "stone", 1);
        if during {
            deliver(&mut state, &gate);
        }
        run_tick(&mut state, &[]);
        assert!(!state.block_entities.contains_key(&TARGET));
        assert_eq!(state.block_entities[&KEY].slots[0].count, 1);
        assert!(state.maps.pending_loot.is_empty());
        assert_eq!(state.maps.next_id, 0);
    }
}
