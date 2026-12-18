use super::*;
use crate::boundary::PlayerInput;
use crate::command_console::{CONNECTION, ConsoleCommand};
use crate::config::CoreConfig;
use crate::dimensions::Dimension::{Nether, Overworld};
use crate::journal::JournalWriter;
use crate::plugin_inventories;
use mc_script::{
    ScriptInventoryEndpoint, ScriptInventoryMaterial, ScriptInventoryResourcePlan,
    ScriptInventoryWorkPortion, ScriptOperation, ScriptOperationRequest,
    ScriptOwnedInventoryOperation,
};

const ALICE: ConnectionId = ConnectionId(1);
const BOB: ConnectionId = ConnectionId(2);
type Drains = Vec<(ConnectionId, Vec<PlayerChange>)>;

fn join(connection: ConnectionId, name: &str) -> PlayerInput {
    PlayerInput::Join {
        connection,
        uuid: uuid::Uuid::from_u128(u128::from(connection.0)),
        name: name.into(),
        permission_level: 0,
    }
}

struct Game {
    state: TickState,
    writer: JournalWriter,
}

impl Game {
    fn new(config: &CoreConfig) -> Self {
        drop(crate::native_checkpoint::tests::fixture_store(config).unwrap());
        let writer = JournalWriter::open_test(&config.world_dir, 1).unwrap();
        let mut state = crate::input_log_tests::open_world_state(config);
        state.tick_control.set_frozen(true);
        let origin = [(mc_world::ChunkPos { x: 0, z: 0 }, 0)]
            .into_iter()
            .collect();
        state.world.ensure_blocking(&origin);
        state
            .other_dimensions
            .get_mut(&Nether)
            .unwrap()
            .world
            .ensure_blocking(&origin);
        let mut game = Self { state, writer };
        game.tick(&[join(ALICE, "Alice"), join(BOB, "Bob")]);
        game.console("execute in the_nether run tp Bob 8 150 8");
        assert!(
            game.state.other_dimensions[&Nether]
                .connections
                .entity_of(BOB)
                .is_some()
        );
        game
    }

    fn tick(&mut self, inputs: &[PlayerInput]) -> (crate::boundary::TickOutput, Drains) {
        let (output, drains, _) = crate::tick::run_tick(&mut self.state, inputs);
        let entries = crate::core::journal_entries_for_tick(&mut self.state, &output).unwrap();
        self.writer
            .append(output.tick, output.tick, &entries)
            .unwrap();
        (output, drains)
    }

    fn console(&mut self, text: &str) -> Drains {
        self.console_tick(text).1
    }

    fn console_tick(&mut self, text: &str) -> (crate::boundary::TickOutput, Drains) {
        let (command, _) = ConsoleCommand::new(text.into());
        self.tick(&[PlayerInput::ConsoleCommand(command)])
    }

    fn stack(&self, name: &str, count: i32) -> ItemStack {
        let id = self
            .state
            .registry
            .items
            .id_of(&mc_data::Identifier::parse(name).unwrap())
            .unwrap();
        ItemStack::new(id, count)
    }
}

fn slot(world: &TickState, player: ConnectionId, index: usize) -> &ItemStack {
    &world.players[&world.connections.entity_of(player).unwrap()]
        .inventory
        .slots[index]
}

fn assert_delivery(
    world: &TickState,
    drains: &Drains,
    recipients: &[ConnectionId],
    index: usize,
    stack: &ItemStack,
    expected: &str,
) {
    let mut updates = Vec::new();
    let mut feedback = Vec::new();
    for (connection, changes) in drains {
        for change in changes {
            match change {
                PlayerChange::MenuContents {
                    window: 0,
                    state_id,
                    slots,
                    cursor,
                } => {
                    let owner = if world.connections.entity_of(*connection).is_some() {
                        world
                    } else {
                        world
                            .other_dimensions
                            .values()
                            .find(|child| child.connections.entity_of(*connection).is_some())
                            .expect("recipient is online")
                    };
                    let player = &owner.players[&owner.connections.entity_of(*connection).unwrap()];
                    let PlayerChange::MenuContents {
                        state_id: authoritative_id,
                        slots: authoritative_slots,
                        cursor: authoritative_cursor,
                        ..
                    } = player.inventory_contents()
                    else {
                        panic!("inventory contents")
                    };
                    assert_eq!(*state_id, authoritative_id);
                    assert_eq!(*slots, authoritative_slots);
                    assert_eq!(*cursor, authoritative_cursor);
                    assert_eq!(slots[index].as_ref(), Some(stack));
                    updates.push(*connection);
                }
                PlayerChange::PlayerInventorySlot { .. }
                | PlayerChange::MenuSlot { window: 0, .. } => {
                    panic!("unexpected additional slot update: {change:?}");
                }
                PlayerChange::Chat { message } => feedback.push((*connection, message.as_str())),
                PlayerChange::StyledChat {
                    content: Tag::Compound(fields),
                } => {
                    for (key, value) in fields {
                        if key == "text"
                            && let Tag::String(text) = value
                        {
                            feedback.push((*connection, text.as_str()));
                        }
                    }
                }
                _ => {}
            }
        }
    }
    updates.sort_unstable_by_key(|id| id.0);
    assert_eq!(updates, recipients, "{drains:?}");
    assert_eq!(feedback, [(CONNECTION, expected)]);
}

fn config(dir: &tempfile::TempDir) -> CoreConfig {
    let mut config = CoreConfig::new(dir.path().to_owned(), 42);
    config.view_distance = 0;
    config.simulation_distance = 0;
    config
}

#[test]
fn console_item_named_nether_player_copies_across_worlds_and_reopens_from_wal() {
    let dir = tempfile::tempdir().unwrap();
    let config = config(&dir);
    let mut game = Game::new(&config);
    let diamond = game.stack("minecraft:diamond", 5);
    let apple = game.stack("minecraft:apple", 2);
    game.state.tick_control.set_frozen(false);
    game.console("item replace entity Alice hotbar.5 with minecraft:apple 2");
    let PlayerChange::MenuContents { state_id, .. } =
        game.state.players[&game.state.connections.entity_of(ALICE).unwrap()].inventory_contents()
    else {
        panic!("inventory contents")
    };
    game.tick(&[PlayerInput::ContainerClick {
        connection: ALICE,
        window: 0,
        state_id,
        slot: 41,
        button: 0,
        mode: mc_inventory::ClickMode::Pickup,
    }]);
    let PlayerChange::MenuContents { cursor, .. } =
        game.state.players[&game.state.connections.entity_of(ALICE).unwrap()].inventory_contents()
    else {
        panic!("inventory contents")
    };
    assert_eq!(cursor.as_ref(), Some(&apple));
    let drains = game.console("item replace entity Bob hotbar.2 with minecraft:diamond 5");
    assert_eq!(
        slot(&game.state.other_dimensions[&Nether], BOB, 2),
        &diamond
    );
    assert!(slot(&game.state, ALICE, 2).is_empty());
    assert_delivery(
        &game.state,
        &drains,
        &[BOB],
        38,
        &diamond,
        "Replaced item in 1 slot(s)",
    );

    game.console("summon minecraft:cow 4 150 4 {CustomName:'Bob',NoAI:1b,PersistenceRequired:1b}");
    let cow = game
        .state
        .entities
        .slots()
        .find(|&slot| {
            game.state
                .entities
                .row(slot)
                .appearance
                .custom_name
                .as_deref()
                == Some("Bob")
        })
        .expect("same-name Overworld cow");
    let drains = game.console("item replace entity Bob weapon.offhand with minecraft:apple 2");
    assert!(game.state.entities.row(cow).appearance.equipment[1].is_none());
    assert_delivery(
        &game.state,
        &drains,
        &[BOB],
        45,
        &apple,
        "Replaced item in 1 slot(s)",
    );
    let drains = game.console("item replace entity Alice hotbar.4 from entity Bob hotbar.2");
    assert_delivery(
        &game.state,
        &drains,
        &[ALICE],
        40,
        &diamond,
        "Replaced item in 1 slot(s)",
    );
    assert_eq!(slot(&game.state, ALICE, 4), &diamond);
    assert_eq!(
        slot(&game.state.other_dimensions[&Nether], BOB, 2),
        &diamond
    );

    // The cow is nearest but has no hotbar. Neither a local-only lookup
    // nor taking the first entity instead of the first slot can copy this.
    let drains = game.console("execute positioned 4 150 4 run item replace entity Alice hotbar.3 from entity @e[name=Bob,sort=nearest] hotbar.2");
    assert_delivery(
        &game.state,
        &drains,
        &[ALICE],
        39,
        &diamond,
        "Replaced item in 1 slot(s)",
    );
    let drains =
        game.console("item replace entity @e[name=Bob] hotbar.7 from entity Alice hotbar.3");
    assert_delivery(
        &game.state,
        &drains,
        &[BOB],
        43,
        &diamond,
        "Replaced item in 1 slot(s)",
    );

    game.console("setblock 5 150 5 minecraft:chest");
    game.console("item replace block 5 150 5 container.0 from entity Bob weapon.offhand");
    assert_eq!(game.state.block_entities[&(5, 150, 5)].slots[0], apple);
    let drains = game.console("item replace entity bOb hotbar.1 from block 5 150 5 container.0");
    assert_delivery(
        &game.state,
        &drains,
        &[BOB],
        37,
        &apple,
        "Replaced item in 1 slot(s)",
    );
    game.console(
        "execute in the_nether run summon minecraft:cow 4 150 4 {NoAI:1b,PersistenceRequired:1b}",
    );
    let nether = &game.state.other_dimensions[&Nether];
    let cow_uuid = nether
        .entities
        .slots()
        .find_map(|slot| {
            (crate::command_execution::entity_type_name(nether, nether.entities.body(slot).id)
                == Some("minecraft:cow"))
            .then(|| nether.entities.row(slot).uuid)
        })
        .unwrap();
    let assert_published = |output: &crate::boundary::TickOutput, stack: &ItemStack| {
        let published = output.in_dimension(Nether).unwrap();
        assert_eq!(published.tick, output.tick);
        let visible_cow = published
            .snapshot
            .entities
            .iter()
            .find(|entity| entity.uuid == cow_uuid)
            .expect("Nether observer's same-tick snapshot contains the cow");
        assert_eq!(visible_cow.appearance.equipment[1].as_ref(), Some(stack));
        assert!(
            published
                .changes
                .entities_appearance_changed
                .contains(&visible_cow.id)
        );
        published.snapshot.game_time
    };
    let (output, drains) = game.console_tick(
        "item replace entity @e[type=minecraft:cow] weapon.offhand with minecraft:apple 2",
    );
    assert_delivery(
        &game.state,
        &drains,
        &[],
        45,
        &apple,
        "Replaced item in 2 slot(s)",
    );
    assert_eq!(
        game.state.entities.row(cow).appearance.equipment[1].as_ref(),
        Some(&apple)
    );
    let before_time = assert_published(&output, &apple);
    let (output, drains) = game.console_tick(
        "execute in minecraft:the_nether positioned 4 150 4 run item replace entity @e[type=minecraft:cow,distance=..20] weapon.offhand with minecraft:diamond 5",
    );
    assert_delivery(
        &game.state,
        &drains,
        &[],
        45,
        &diamond,
        "Replaced item in 1 slot(s)",
    );
    let after_time = assert_published(&output, &diamond);
    assert!(after_time > before_time, "the game is not frozen");
    let bob = game.state.other_dimensions[&Nether]
        .connections
        .entity_of(BOB)
        .unwrap();
    assert!(
        output
            .in_dimension(Nether)
            .unwrap()
            .snapshot
            .entities
            .iter()
            .any(|entity| entity.id == bob)
    );
    assert_eq!(
        game.state.entities.row(cow).appearance.equipment[1].as_ref(),
        Some(&apple)
    );
    let tick = game.state.tick;
    game.writer.flush().unwrap();
    drop(game);

    let mut reopened = crate::input_log_tests::open_world_state(&config);
    assert_eq!(reopened.tick, tick);
    let (owner, cow) = travel::locate_uuid(&reopened, cow_uuid).unwrap();
    assert_eq!(owner, Nether);
    let nether = &reopened.other_dimensions[&Nether];
    assert_eq!(
        nether
            .entities
            .row(nether.entities.slot_of(cow).unwrap())
            .appearance
            .equipment[1]
            .as_ref(),
        Some(&diamond)
    );
    crate::tick::run_tick(&mut reopened, &[join(ALICE, "Alice"), join(BOB, "Bob")]);
    assert_eq!(reopened.dimension, Overworld);
    let nether = &reopened.other_dimensions[&Nether];
    assert!(reopened.connections.entity_of(BOB).is_none());
    assert!(nether.connections.entity_of(ALICE).is_none());
    assert_eq!(slot(&reopened, ALICE, 4), &diamond);
    assert_eq!(slot(&reopened, ALICE, 3), &diamond);
    assert_eq!(slot(nether, BOB, 2), &diamond);
    assert_eq!(slot(nether, BOB, 7), &diamond);
    assert_eq!(slot(nether, BOB, 1), &apple);
    assert_eq!(slot(nether, BOB, 40), &apple);
    let registry = reopened.registry.clone();
    drop(reopened);

    // Capture a new native checkpoint through the running core, then inspect its
    // records separately from the WAL-only recovery above and reopen again.
    let core = crate::core::Core::open(config.clone()).unwrap();
    assert!(core.checkpoint());
    core.shutdown();
    drop(core);
    let store = crate::native_checkpoint::tests::fixture_store(&config).unwrap();
    let image = store.read_checkpoint().unwrap();
    assert!(image.tick >= tick);
    let bob = image
        .players
        .iter()
        .find(|player| player.uuid == *uuid::Uuid::from_u128(2).as_bytes())
        .unwrap();
    let bob_tag = crate::native_checkpoint::decode_tag(&bob.record, "player").unwrap();
    let bob_record = crate::journal::player_from_tag(&bob_tag, &registry.items).unwrap();
    assert_eq!(bob_record.inventory[2], diamond);
    let saved_cow = image
        .entities
        .iter()
        .find(|entity| entity.identity == *cow_uuid.as_bytes())
        .unwrap();
    let mut native_cow = crate::journal::Replay::default();
    crate::native_checkpoint::hydrate_entity(
        &registry,
        &mut native_cow,
        saved_cow.payload.as_ref().unwrap(),
        image.tick,
    )
    .unwrap();
    assert_eq!(
        native_cow
            .entities
            .values()
            .next()
            .unwrap()
            .appearance
            .equipment[1]
            .as_ref(),
        Some(&diamond)
    );
    drop(store);
    let mut checkpoint_reopened = crate::input_log_tests::open_world_state(&config);
    let (owner, cow) = travel::locate_uuid(&checkpoint_reopened, cow_uuid).unwrap();
    assert_eq!(owner, Nether);
    let nether = &checkpoint_reopened.other_dimensions[&Nether];
    assert_eq!(
        nether
            .entities
            .row(nether.entities.slot_of(cow).unwrap())
            .appearance
            .equipment[1]
            .as_ref(),
        Some(&diamond)
    );
    crate::tick::run_tick(&mut checkpoint_reopened, &[join(BOB, "Bob")]);
    assert_eq!(
        slot(&checkpoint_reopened.other_dimensions[&Nether], BOB, 2),
        &diamond
    );
}

#[test]
fn console_item_combined_selection_counts_once_and_refuses_before_writing() {
    let dir = tempfile::tempdir().unwrap();
    let mut game = Game::new(&config(&dir));
    let emerald = game.stack("minecraft:emerald", 3);
    let stone = game.stack("minecraft:stone", 1);
    game.console("scoreboard objectives add slots dummy");
    let drains = game.console("execute store result score changed slots run item replace entity @a hotbar.0 with emerald 3");
    assert_eq!(game.state.scoreboard.scores["changed"]["slots"].value, 2);
    assert_delivery(
        &game.state,
        &drains,
        &[ALICE, BOB],
        36,
        &emerald,
        "Replaced item in 2 slot(s)",
    );
    let drains = game.console("execute positioned 8 150 8 run item replace entity @a[sort=nearest,limit=1] hotbar.1 with stone");
    assert_delivery(
        &game.state,
        &drains,
        &[BOB],
        37,
        &stone,
        "Replaced item in 1 slot(s)",
    );
    let drains = game.console("item replace entity @a[distance=..1000] hotbar.0 with stone");
    assert_delivery(
        &game.state,
        &drains,
        &[ALICE],
        36,
        &stone,
        "Replaced item in 1 slot(s)",
    );

    let endpoint = ScriptInventoryEndpoint::PlayerInventory { player_id: BOB.0 };
    let image = plugin_inventories::load(&game.state, "owner", &endpoint).unwrap();
    let request = ScriptOperationRequest::try_new(
        "reserve-remote",
        ScriptOperation::Inventory {
            operation: ScriptOwnedInventoryOperation::Reserve {
                operation_id: "reserve-remote".into(),
                endpoint,
                resource_plan: ScriptInventoryResourcePlan::new(vec![
                    ScriptInventoryWorkPortion::new(
                        1,
                        vec![ScriptInventoryMaterial::new("minecraft:emerald".into(), 3)],
                    ),
                ]),
                expected_revision: image.fence,
            },
        },
    )
    .unwrap();
    let outcome = plugin_inventories::execute(&mut game.state, "owner", &request);
    assert_eq!(outcome.failure(), None, "{outcome:?}");
    for (input, reason) in [
        (
            "entity @a hotbar.0 with air",
            "Item is reserved by a plugin",
        ),
        (
            "entity Bob hotbar.9 with stone",
            "No entity has the specified slot",
        ),
        (
            "entity Bob armor.head with stone",
            "Item cannot be placed in the specified armor slot",
        ),
        (
            "entity Alice hotbar.0 from entity Bob hotbar.9",
            "Invalid slot",
        ),
    ] {
        let drains = game.console(&format!(
            "execute store result score changed slots run item replace {input}"
        ));
        assert_delivery(&game.state, &drains, &[], 36, &emerald, reason);
        assert_eq!(game.state.scoreboard.scores["changed"]["slots"].value, 0);
        assert_eq!(slot(&game.state, ALICE, 0), &stone);
        assert_eq!(
            slot(&game.state.other_dimensions[&Nether], BOB, 0),
            &emerald
        );
    }
}
