use super::*;
use crate::boundary::PlayerInput;
use mc_domain::ConnectionId;

const CHUNK: mc_world::ChunkPos = mc_world::ChunkPos { x: 2, z: 2 };
const AT: [f64; 3] = [40.5, 200.0, 40.5];

fn activate(state: &mut TickState) {
    state.tickets.insert("custody".into(), (CHUNK, 0));
    state
        .world
        .ensure_blocking(&[(CHUNK, 0)].into_iter().collect());
}

#[test]
fn resting_item_spends_chunk_debt_once_across_checkpoint_and_wal() {
    let directory = tempfile::tempdir().unwrap();
    let mut world = World::new(directory.path());
    world
        .state
        .gamerules
        .insert("spawn_mobs".into(), "false".into());
    world.tick(activate);
    let state = &mut world.state;
    state
        .world
        .set_block(40, 199, 40, state.registry.states.stone);
    state.world.fold_overlay();
    let stone = state
        .registry
        .items
        .id_of(&mc_data::Identifier::parse("minecraft:stone").unwrap())
        .unwrap();
    let id = crate::tick::spawn_item_entity(state, AT, mc_data::ItemStack::new(stone, 1));
    let item = slot(state, id);
    let uuid = state.entities.row(item).uuid;
    state.entities.row_mut(item).age = 31;
    state.entities.body_mut(item).pickup_delay = 215;
    world.tick(|_| {});
    world.checkpoint();

    let check = |world: &World, age, delay, debt| {
        let state = &world.state;
        let item = state.entities.slot_of_uuid(uuid).expect("original drop");
        assert_eq!(state.entities.pos(item), AT);
        assert_eq!(state.entities.vel(item), [0.0; 3]);
        assert_eq!(
            (
                state.entities.row(item).age,
                state.entities.body(item).pickup_delay,
                state.world.simulation_debt(CHUNK),
            ),
            (age, delay, debt),
            "{uuid} at tick {}: Age, PickupDelay, remaining debt",
            state.tick
        );
    };
    let restart = |mut world: World, spent_at: Option<u64>, age, delay, debt| {
        check(&world, age, delay, debt);
        world.writer.flush().unwrap();
        let journal = world.config.world_dir.join("journal");
        crate::journal::visit_complete_batches_after(
            &journal,
            world.manifest.tick,
            world.writer.identity(),
            |(_, tick, entries)| {
                assert!(
                    !entries.iter().any(|entry| match entry {
                        JournalEntry::Entity { id: saved, .. }
                        | JournalEntry::EntityState { id: saved, .. } => *saved == id.0,
                        JournalEntry::ItemMotion { id: saved, .. } => {
                            *saved == id.0 && Some(tick) != spent_at
                        }
                        _ => false,
                    }),
                    "unexpected resting item image at {tick}"
                );
                Ok(())
            },
        )
        .unwrap();
        let reopened = world.crash();
        check(&reopened, age, delay, debt);
        eprintln!(
            "{uuid} live = restart at {}: Age={age}, PickupDelay={delay}, debt={debt}",
            reopened.state.tick
        );
        reopened
    };

    // Real inactive ticks accrue a gap, not item time. Reopen before spending it.
    world.state.tickets.remove("custody");
    for _ in 0..202 {
        world.tick(|_| {});
    }
    assert!(!world.state.world.is_active(CHUNK.x, CHUNK.z));
    let mut world = restart(world, None, 32, 214, 0);
    // Keep each restart's first (baseline-seeding) batch outside the quiet tail.
    world.tick(|_| {});
    world.checkpoint();
    world.tick(activate);
    let first = world.state.tick;
    // One live tick plus the first bounded step of the 203-tick gap.
    let mut world = restart(world, Some(first), 233, 13, 3);

    world.state.tickets.remove("custody");
    world.tick(|_| {});
    world.checkpoint();
    world.tick(|_| {});
    check(&world, 233, 13, 3);
    world.tick(activate);
    let second = world.state.tick;
    // Three still owed, two newly dormant and one live. Then one ordinary tick.
    check(&world, 239, 7, 0);
    world.tick(|_| {});
    world.state.tickets.remove("custody");
    world.tick(|_| {});
    let mut world = restart(world, Some(second), 240, 6, 0);

    // Only the last dormant tick and this live tick are due on the next wake.
    activate(&mut world.state);
    let connection = ConnectionId(77);
    world.run(&[PlayerInput::Join {
        connection,
        uuid: uuid::Uuid::from_u128(77),
        name: "Collector".into(),
        permission_level: 0,
    }]);
    check(&world, 242, 4, 0);
    let player = world.state.connections.entity_of(connection).unwrap();
    let player_slot = slot(&world.state, player);
    world.state.entities.set_pos(player_slot, AT);
    world.state.entities.set_vel(player_slot, [0.0; 3]);
    let collected = |world: &World| {
        world.state.players[&player]
            .inventory
            .slots
            .iter()
            .filter(|stack| stack.item_id == stone)
            .map(|stack| stack.count)
            .sum::<i32>()
    };
    for elapsed in 1..4 {
        world.tick(|_| {});
        check(&world, 242 + elapsed, 4 - elapsed, 0);
        assert_eq!(collected(&world), 0);
    }
    world.tick(|_| {});
    assert!(world.state.entities.slot_of_uuid(uuid).is_none());
    assert_eq!(collected(&world), 1);
    eprintln!("{uuid} collected once at tick {}", world.state.tick);
}
