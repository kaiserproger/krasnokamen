//! A real Production form across builder recruitment, then the same owner's
//! order through checkpoint + tick WAL, delivery and cancellation. No worker
//! positioning after spawn, injected orders or edits to the simulation clock.
use super::*;
use crate::boundary::{BlockPos, ChunkPos};
use crate::crafter::tests::stack;
use crate::settlements::{autonomy::tests::native_checkpoint, construction::access, production};
use crate::{CoreConfig, dimensions::Dimension, journal::JournalWriter};

const CHEST: [i32; 3] = [13, 201, 13];
const TABLE: [i32; 3] = [4, 201, 14];

fn load(config: &CoreConfig) -> TickState {
    let mut state = crate::core::recover_dimension_state(config, Dimension::Overworld).unwrap();
    crate::plugin_startup::apply(
        Arc::make_mut(&mut state.registry),
        &mc_plugin_host::DeploymentContribution::default(),
        None,
        &[],
    )
    .unwrap();
    state
        .tickets
        .insert("town".into(), (ChunkPos { x: 0, z: 0 }, 0));
    state.world.ensure_blocking(&state.desired_chunks());
    state.refresh_active_chunks(state.tick);
    state
}

fn join_owner(state: &mut TickState) {
    run_tick(
        state,
        &[PlayerInput::Join {
            connection: CONN,
            uuid: Uuid::nil(),
            name: "Mayor".into(),
            permission_level: 0,
        }],
    );
    let player = state.connections.entity_of(CONN).unwrap();
    let teleport_id = state.players[&player].awaiting_teleport.unwrap();
    run_tick(
        state,
        &[PlayerInput::ConfirmTeleport {
            connection: CONN,
            teleport_id,
        }],
    );
}

fn deposit(state: &mut TickState, count: i32) {
    let player = state.connections.entity_of(CONN).unwrap();
    let hay = stack(state, "hay_block", count);
    let slot = &mut state.players.get_mut(&player).unwrap().inventory.slots[9];
    assert!(slot.is_empty());
    *slot = hay;
    let [x, y, z] = CHEST;
    run_tick(
        state,
        &[PlayerInput::UseItemOn {
            connection: CONN,
            hand: mc_domain::Hand::Main,
            position: BlockPos { x, y, z },
            face: 2,
            cursor: [0.5; 3],
            sequence: state.tick as i32,
        }],
    );
    let menu = state.players[&player]
        .open
        .as_ref()
        .expect("open input chest");
    let (window, state_id) = (menu.window, menu.state_id);
    run_tick(
        state,
        &[PlayerInput::ContainerClick {
            connection: CONN,
            window,
            state_id,
            slot: 27,
            button: 0,
            mode: mc_inventory::ClickMode::QuickMove,
        }],
    );
    run_tick(
        state,
        &[PlayerInput::ContainerClose {
            connection: CONN,
            window,
        }],
    );
    assert!(state.players[&player].inventory.slots[9].is_empty());
    assert!(
        state.block_entities[&(x, y, z)]
            .slots
            .contains(&stack(state, "hay_block", count))
    );
}

fn workshop(state: &mut TickState) -> (SettlementId, Uuid, Uuid) {
    let grass = block(state, "minecraft:grass_block", &[]);
    for x in 0..16 {
        for z in 0..16 {
            state.world.set_block(x, 200, z, grass);
        }
    }
    state.world.set_world_spawn([8, 201, 8], [0.0; 2]);
    state.day_time = 3_000;
    station(state, CHEST, "minecraft:chest");
    station(state, TABLE, "minecraft:crafting_table");
    station(state, [2, 201, 12], "minecraft:cartography_table");
    join_owner(state);
    stand_inside(state, [8.5, 201.0, 8.5]);
    let founded = chat(&command(state, "settlement create oak 32"));
    let record = state
        .settlements
        .find("oak")
        .unwrap_or_else(|| panic!("{founded:?}"));
    let id = record.id;
    assert_ne!(record.bootstrap_storage.unwrap(), CHEST);
    for (kind, x) in [
        (BuildingKind::Storage, 11),
        (BuildingKind::Workshop(Profession::Cartographer), 1),
    ] {
        let bounds = ScriptWorldBounds::new([x, 200, 11], [x + 4, 204, 15]).unwrap();
        buildings::certify(state, id, kind, bounds).unwrap();
    }
    stand_inside(state, [13.5, 201.0, 11.5]);
    deposit(state, 3);
    let recruit = villager(state, [8.5, 201.0, 9.5]);
    let cartographer = villager(state, [4.5, 201.0, 12.5]);
    let data = &mut state
        .entities
        .row_mut(cartographer)
        .villager
        .as_mut()
        .unwrap()
        .data;
    data.profession = Profession::Cartographer;
    data.level = 2;
    for slot in [recruit, cartographer] {
        let entity = state.entities.body(slot).id;
        crate::settlements::bind(state, id, entity).unwrap();
    }
    (
        id,
        state.entities.row(recruit).uuid,
        state.entities.row(cartographer).uuid,
    )
}

fn form(state: &mut TickState, recipe: &str, worker: Uuid) -> PlayerInput {
    let icon = |view: &Shown, name: &str| {
        view.icons
            .iter()
            .find(|(_, item)| icon_text(item).lines().next() == Some(name))
            .unwrap_or_else(|| panic!("missing {name}: {}", view.body))
            .0 as i16
    };
    let orders = last_dialog(&command(state, "settlement menu production"));
    let recipes = last_dialog(&press(state, icon(&orders, "New order")));
    let review = press(state, icon(&recipes, recipe));
    let dialog = review
        .iter()
        .find_map(|change| match change {
            PlayerChange::ShowDialog { dialog } => Some(dialog),
            _ => None,
        })
        .expect("production order review");
    let input = |key: &str| {
        list(field(dialog, "inputs"))
            .iter()
            .find(|input| field(input, "key").is_some_and(|value| text(value) == key))
            .unwrap_or_else(|| panic!("missing {key} on {recipe}: {dialog:?}"))
    };
    let count = field(input("count"), "initial").unwrap();
    assert_eq!(count, &Tag::Float(8.0));
    let auto = input("auto");
    assert_eq!(
        text(field(auto, "label").unwrap()),
        "Craft missing ingredients"
    );
    assert_eq!(text(field(auto, "type").unwrap()), "minecraft:boolean");
    let uuid = string(&worker.to_string());
    let selected = list(field(input("worker"), "options"))
        .iter()
        .find(|option| field(option, "id") == Some(&uuid))
        .expect("trained cartographer offered");
    assert_eq!(
        text(field(selected, "display").unwrap()),
        crate::settlements::presentation::villager_name(worker)
    );
    let action = "krasnokamen:settlement/order_create";
    let Tag::Compound(mut entries) = confirmation_payload(&review, action) else {
        panic!("missing published order fields");
    };
    entries.extend([
        ("worker".into(), field(selected, "id").unwrap().clone()),
        ("count".into(), count.clone()),
        ("auto".into(), Tag::Byte(1)),
    ]);
    PlayerInput::DialogClick {
        connection: CONN,
        id: action.into(),
        payload: Some(Tag::Compound(entries)),
    }
}

fn job<'a>(state: &'a TickState, id: SettlementId, name: &str) -> &'a production::Job {
    &state.settlements.get(id).unwrap().economy.production.jobs[name]
}

fn protected(state: &TickState, worker: Uuid) -> &crate::villager::VillagerState {
    let slot = state.entities.slot_of_uuid(worker).unwrap();
    let resident = state.entities.row(slot).villager.as_ref().unwrap();
    assert_eq!(resident.data.profession, Profession::Cartographer);
    assert!(resident.data.level > 1);
    resident
}

fn stock(state: &TickState, id: SettlementId, worker: Uuid, wheat: i32, bread: i32) {
    let carry = &protected(state, worker).inventory;
    let wheat_id = stack(state, "wheat", 1).item_id;
    let mut remainder = 0;
    for item in carry.iter().flatten() {
        assert_eq!(item.item_id, wheat_id, "{carry:?}");
        remainder += item.count;
    }
    assert_eq!(remainder, wheat);
    // Input and output can use different chests. Inspect both physical
    // inventories, independently of production's destination selection.
    let starter = state
        .settlements
        .get(id)
        .unwrap()
        .bootstrap_storage
        .unwrap();
    let bread_id = stack(state, "bread", 1).item_id;
    let mut delivered = 0;
    for [x, y, z] in [CHEST, starter] {
        for item in &state.block_entities[&(x, y, z)].slots {
            if !item.is_empty() {
                assert_eq!(item.item_id, bread_id, "{item:?}");
                delivered += item.count;
            }
        }
    }
    assert_eq!(delivered, bread);
}

fn refuse_without_jobs(state: &mut TickState, id: SettlementId, recruit: Uuid, worker: Uuid) {
    // Keep the actual form open while the planner recruits the other resident.
    let saddle = form(state, "saddle", worker);
    assert!(!access::bound_builder(&state.settlements, recruit));
    for _ in 0..100 {
        if access::bound_builder(&state.settlements, recruit) {
            break;
        }
        run_tick(state, &[]);
    }
    let binding = access::project_of_builder(state.settlements.get(id).unwrap(), recruit)
        .expect("ordinary street project must recruit a builder")
        .structure
        .clone();
    assert_eq!(
        production::worker_slot(state, id, recruit),
        Err(Failure::Busy)
    );
    protected(state, worker);
    let refusal = last_dialog(&run(state, &[saddle]));
    assert_eq!(
        refusal.body,
        "Refused: missing 24 minecraft:leather: not in storage and no recipe makes it."
    );
    protected(state, worker);
    let record = state.settlements.get(id).unwrap();
    assert!(record.economy.production.jobs.is_empty());
    assert_eq!(
        access::project_of_builder(record, recruit)
            .unwrap()
            .structure,
        binding
    );
    let cycle = form(state, "hay_block", worker);
    let refusal = last_dialog(&run(state, &[cycle]));
    assert!(
        refusal.body.contains(
            "missing 5 minecraft:hay_block: its recipes form a cycle (hay_block -> open_hay -> hay_block)"
        ),
        "{}",
        refusal.body
    );
    let record = state.settlements.get(id).unwrap();
    assert!(record.economy.production.jobs.is_empty());
}

fn bake_and_reopen(
    mut state: TickState,
    config: &CoreConfig,
    id: SettlementId,
    worker: Uuid,
) -> TickState {
    let bread = form(&mut state, "bread", worker);
    // The order and all three dependency receipts must come from published
    // ticks, not from a copy of the live production map.
    let tick = state.tick;
    native_checkpoint(&mut state, config, tick);
    let mut writer = JournalWriter::open_test(&config.world_dir, 1).unwrap();
    let mut publish = |state: &mut TickState, inputs: &[PlayerInput]| {
        let (out, changes, _) = run_tick(state, inputs);
        let entries = crate::core::journal_entries_for_tick(state, &out).unwrap();
        writer.append(out.tick, out.tick, &entries).unwrap();
        changes
    };
    let changes = publish(&mut state, &[bread]);
    let (_, reply) = changes.iter().find(|(conn, _)| *conn == CONN).unwrap();
    assert_eq!(
        last_dialog(reply).body,
        "Order ui-1 planned: open_hay x3 -> bread x8."
    );
    let product = job(&state, id, "ui-1");
    assert_eq!(product.after.as_deref(), Some("ui-1-1"));
    assert_eq!(product.order.as_deref(), Some("ui-1"));
    assert_eq!(product.worker, worker);
    for _ in 0..1_000 {
        if job(&state, id, "ui-1-1").done == 3 {
            break;
        }
        assert_eq!(job(&state, id, "ui-1").done, 0);
        publish(&mut state, &[]);
    }
    let dependency = job(&state, id, "ui-1-1");
    assert_eq!(
        (
            dependency.worker,
            dependency.done,
            dependency.receipts.len()
        ),
        (worker, 3, 3),
        "{dependency:?}"
    );
    assert!(!dependency.cancelled);
    let product = job(&state, id, "ui-1");
    assert_eq!((product.after.as_deref(), product.done), (None, 0));
    stock(&state, id, worker, 27, 0);
    let receipts = dependency.receipts.clone();
    writer.flush().unwrap();
    drop(writer);
    drop(state);

    let mut state = load(config);
    let product = job(&state, id, "ui-1");
    assert_eq!(product.order.as_deref(), Some("ui-1"));
    assert_eq!(
        (product.worker, product.after.as_deref(), product.done),
        (worker, None, 0)
    );
    assert!(product.receipts.is_empty());
    assert_eq!(job(&state, id, "ui-1-1").receipts, receipts);
    join_owner(&mut state);
    stock(&state, id, worker, 27, 0);
    for _ in 0..3_000 {
        if job(&state, id, "ui-1").delivery_complete() {
            break;
        }
        run_tick(&mut state, &[]);
    }
    let product = job(&state, id, "ui-1");
    assert!(product.delivery_complete(), "{product:?}");
    assert_eq!(
        (product.worker, product.done, product.receipts.len()),
        (worker, 8, 8)
    );
    assert_eq!(job(&state, id, "ui-1-1").receipts, receipts);
    stock(&state, id, worker, 3, 8);
    state
}

#[test]
fn cartographer_order_survives_builder_recruitment_reopen_and_finished_step_cancel() {
    let dir = tempfile::tempdir().unwrap();
    let mut config = CoreConfig::new(dir.path().into(), 42);
    config.view_distance = 0;
    config.simulation_distance = 0;
    config.spawn_protection = 0;
    let mut state = load(&config);
    let (id, recruit, worker) = workshop(&mut state);
    refuse_without_jobs(&mut state, id, recruit, worker);
    let mut state = bake_and_reopen(state, &config, id, worker);

    let product = job(&state, id, "ui-1");
    let [x, y, z] = product.stand_at;
    let [tx, ty, tz] = TABLE;
    let workshop = &product.building.id;
    let order = |name: &str, count| {
        format!(
            "settlement production oak order {name} {worker} krasnokamen-settlements:bread \
             {count} {workshop} {tx},{ty},{tz} {x},{y},{z}"
        )
    };
    let retry = order("ui-1", 8);
    let cancel_order = order("qa-cancel", 4);
    let reply = chat(&command(&mut state, &retry)).join(" ");
    assert!(
        reply.contains("Autocraft refused: order ui-1 already exists"),
        "{reply}"
    );
    let record = state.settlements.get(id).unwrap();
    assert_eq!(record.economy.production.jobs.len(), 2);
    assert_eq!(job(&state, id, "ui-1").receipts.len(), 8);

    deposit(&mut state, 1);
    let reply = chat(&command(&mut state, &cancel_order)).join(" ");
    assert!(
        reply.contains("Autocraft order qa-cancel planned: open_hay x1 -> bread x4"),
        "{reply}"
    );
    for _ in 0..1_000 {
        if job(&state, id, "qa-cancel-1").done == 1 {
            break;
        }
        run_tick(&mut state, &[]);
    }
    let finished = job(&state, id, "qa-cancel-1");
    assert_eq!(
        (finished.done, finished.receipts.len()),
        (1, 1),
        "{finished:?}"
    );
    let receipt = finished.receipts[0].clone();
    let product = job(&state, id, "qa-cancel");
    assert!(!product.cancelled && product.after.is_none() && product.done == 0);
    let reply = chat(&command(
        &mut state,
        "settlement production oak cancel qa-cancel-1",
    ));
    let stopped = job(&state, id, "qa-cancel");
    assert!(stopped.cancelled && stopped.done == 0, "{reply:?}");
    stock(&state, id, worker, 12, 8);
    for _ in 0..240 {
        run_tick(&mut state, &[]);
    }
    let stopped = job(&state, id, "qa-cancel");
    assert!(stopped.cancelled && stopped.done == 0 && stopped.receipts.is_empty());
    let finished = job(&state, id, "qa-cancel-1");
    assert!(!finished.cancelled);
    assert_eq!(finished.receipts, [receipt]);
    stock(&state, id, worker, 12, 8);
}
