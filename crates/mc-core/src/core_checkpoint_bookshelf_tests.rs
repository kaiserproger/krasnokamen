use super::*;

#[test]
fn chiseled_bookshelf_two_player_tick_checkpoint_reopens_six_books() {
    use crate::boundary::{PlayerChange, PlayerInput};
    use mc_domain::{ConnectionId, Hand};

    let directory = tempfile::tempdir().unwrap();
    let mut world = World::new(directory.path());
    world
        .state
        .world
        .ensure_blocking(&[(CONTAINER_CHUNK, 0)].into_iter().collect());
    let block =
        crate::crafter::tests::block(&world.state, "chiseled_bookshelf", &[("facing", "south")]);
    world
        .state
        .world
        .set_block(TRANSFER_POS.x, TRANSFER_POS.y, TRANSFER_POS.z, block);
    world.state.world.fold_overlay();
    world.run(&[
        PlayerInput::Join {
            connection: ConnectionId(1),
            uuid: CONTAINER_PLAYER,
            name: "reader".into(),
            permission_level: 0,
        },
        PlayerInput::Join {
            connection: ConnectionId(2),
            uuid: uuid::Uuid::from_u128(0xc0570d2),
            name: "observer".into(),
            permission_level: 0,
        },
    ]);
    let actor = world.state.connections.entity_of(ConnectionId(1)).unwrap();
    for connection in [ConnectionId(1), ConnectionId(2)] {
        let entity = world.state.connections.entity_of(connection).unwrap();
        let slot = world.state.entities.slot_of(entity).unwrap();
        world.state.entities.set_pos(slot, [34.5, 200.0, 42.5]);
        world.state.entities.set_ground(slot, true);
    }
    world.state.players.get_mut(&actor).unwrap().inventory.slots[0] =
        crate::crafter::tests::stack(&world.state, "book", 6);
    let click = |slot: usize, sequence| PlayerInput::UseItemOn {
        connection: ConnectionId(1),
        position: TRANSFER_POS,
        hand: Hand::Main,
        face: 3,
        cursor: [
            [0.1, 0.5, 0.9][slot % 3],
            if slot < 3 { 0.8 } else { 0.2 },
            1.0,
        ],
        sequence,
    };
    for slot in 0..6 {
        let (output, drains, _) =
            crate::tick::run_tick(&mut world.state, &[click(slot, slot as i32 + 1)]);
        let change = output
            .changes
            .blocks
            .iter()
            .find(|change| change.position == TRANSFER_POS)
            .expect("occupied state published");
        let state = world
            .state
            .registry
            .blocks
            .by_id(mc_world::BlockStateId(change.state))
            .unwrap();
        assert!(
            state
                .properties
                .iter()
                .any(|(key, value)| *key == format!("slot_{slot}_occupied") && value == "true")
        );
        for connection in [ConnectionId(1), ConnectionId(2)] {
            let (_, changes) = drains
                .iter()
                .find(|(id, _)| *id == connection)
                .expect("viewer update");
            assert!(changes.iter().any(|change| matches!(change,
                PlayerChange::BlockEntityData { position, .. } if *position == TRANSFER_POS)));
        }
        assert_eq!(
            world.state.players[&actor].inventory.slots[0].count,
            5 - slot as i32
        );
        assert_eq!(
            world.state.block_entities[&(TRANSFER_POS.x, TRANSFER_POS.y, TRANSFER_POS.z)].slots
                [slot]
                .count,
            1
        );
        let entries = journal_entries_for_tick(&mut world.state, &output).unwrap();
        world
            .writer
            .append(output.tick, output.tick, &entries)
            .unwrap();
    }
    world.run(&[click(0, 7)]);
    assert_eq!(world.state.players[&actor].inventory.slots[0].count, 1);
    world.run(&[click(0, 8)]);
    assert!(world.state.players[&actor].inventory.slots[0].is_empty());
    world.run(&[
        PlayerInput::Leave {
            connection: ConnectionId(1),
        },
        PlayerInput::Leave {
            connection: ConnectionId(2),
        },
    ]);
    world.checkpoint();
    let config = world.config.clone();
    drop(world);
    let mut reopened = World::open(config);
    hydrate_container_chunk(&mut reopened, Dimension::Overworld);
    let slots =
        &reopened.state.block_entities[&(TRANSFER_POS.x, TRANSFER_POS.y, TRANSFER_POS.z)].slots;
    assert!(slots.iter().all(|book| book.count == 1));
    assert!(
        reopened.state.offline_players[&CONTAINER_PLAYER]
            .inventory
            .iter()
            .all(mc_data::ItemStack::is_empty)
    );

    reopened.run(&[PlayerInput::Join {
        connection: ConnectionId(1),
        uuid: CONTAINER_PLAYER,
        name: "reader".into(),
        permission_level: 0,
    }]);
    let actor = reopened
        .state
        .connections
        .entity_of(ConnectionId(1))
        .unwrap();
    let entity_slot = reopened.state.entities.slot_of(actor).unwrap();
    reopened
        .state
        .entities
        .set_pos(entity_slot, [34.5, 200.0, 42.5]);
    reopened.state.entities.set_ground(entity_slot, true);
    let books = crate::crafter::tests::stack(&reopened.state, "book", 6);
    reopened
        .state
        .players
        .get_mut(&actor)
        .unwrap()
        .inventory
        .slots[mc_inventory::OFF_HAND] = books;
    reopened.run(&[click(0, 9)]);
    assert_eq!(
        reopened.state.players[&actor].inventory.slots[mc_inventory::OFF_HAND].count,
        7
    );
    let offhand = |slot, sequence| {
        let PlayerInput::UseItemOn {
            connection,
            position,
            face,
            cursor,
            ..
        } = click(slot, sequence)
        else {
            unreachable!()
        };
        PlayerInput::UseItemOn {
            connection,
            position,
            hand: Hand::Off,
            face,
            cursor,
            sequence,
        }
    };
    reopened.run(&[offhand(0, 10)]);
    assert_eq!(
        reopened.state.players[&actor].inventory.slots[mc_inventory::OFF_HAND].count,
        6
    );
    assert_eq!(
        reopened.state.block_entities[&(TRANSFER_POS.x, TRANSFER_POS.y, TRANSFER_POS.z)].slots[0]
            .count,
        1
    );
    reopened.run(&[click(1, 11)]);
    assert_eq!(
        reopened.state.players[&actor].inventory.slots[mc_inventory::OFF_HAND].count,
        7
    );
    reopened.state.players.get_mut(&actor).unwrap().game_mode = crate::commands::GameMode::Creative;
    reopened.run(&[offhand(1, 12)]);
    assert_eq!(
        reopened.state.players[&actor].inventory.slots[mc_inventory::OFF_HAND].count,
        7
    );
    assert_eq!(
        reopened.state.block_entities[&(TRANSFER_POS.x, TRANSFER_POS.y, TRANSFER_POS.z)].slots[1]
            .count,
        1
    );
}
