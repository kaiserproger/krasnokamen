use super::*;
use std::sync::Arc;

use crate::boundary::PlayerInput;
use crate::commands::GameMode;
use crate::registry::CoreRegistry;
use crate::tick::run_tick;
use crate::world::ChunkWorld;
use mc_domain::ConnectionId;

pub(crate) const POS: BlockPos = BlockPos { x: 1, y: 200, z: 0 };

struct EmptyWorld(u32);
impl mc_world::ChunkGenerator for EmptyWorld {
    fn generate(&self, pos: mc_world::ChunkPos) -> mc_world::Chunk {
        let mut chunk = mc_world::Chunk::empty(
            pos,
            BlockStateId(self.0),
            Identifier::parse("minecraft:plains").unwrap(),
        );
        chunk.status = "minecraft:full".into();
        chunk
    }
}

pub(crate) fn data_dir() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../data/vanilla")
        .canonicalize()
        .expect("vanilla content cache")
}

pub(crate) fn fixture(start: u8) -> (TickState, EntityId) {
    static REGISTRY: std::sync::LazyLock<Arc<CoreRegistry>> =
        std::sync::LazyLock::new(|| Arc::new(CoreRegistry::load(Some(&data_dir())).unwrap()));
    let registry = Arc::clone(&REGISTRY);
    let world = ChunkWorld::new(
        42,
        Arc::new(EmptyWorld(registry.states.air)),
        &registry,
        BlockStateId(registry.states.air),
        [0, 200, 0],
        mc_world::OVERWORLD_GEOMETRY,
    );
    let mut state = TickState::new(registry, world, 1, 512);
    run_tick(
        &mut state,
        &[PlayerInput::Join {
            connection: ConnectionId(1),
            uuid: uuid::Uuid::new_v4(),
            name: "composter".into(),
            permission_level: 0,
        }],
    );
    let wanted = state.desired_chunks();
    state.world.ensure_blocking(&wanted);
    let entity = state.connections.entity_of(ConnectionId(1)).unwrap();
    let slot = state.entities.slot_of(entity).unwrap();
    state.entities.set_pos(slot, [0.5, 200.0, 0.5]);
    for x in -3..=3 {
        for z in -3..=3 {
            state
                .world
                .set_block(x, 199, z, state.registry.states.stone);
        }
    }
    let composter = state
        .registry
        .blocks
        .by_name_and_props(
            &Identifier::parse("minecraft:composter").unwrap(),
            &[("level".into(), start.to_string())],
        )
        .unwrap()
        .0;
    state.world.set_block(POS.x, POS.y, POS.z, composter);
    state.world.fold_overlay();
    (state, entity)
}

fn give(state: &mut TickState, entity: EntityId, item: &str, count: i32, hand: Hand) {
    let item_id = state
        .registry
        .items
        .id_of(&Identifier::parse(format!("minecraft:{item}")).unwrap())
        .unwrap();
    let player = state.players.get_mut(&entity).unwrap();
    let slot = crate::tick::held_slot_index(player, hand);
    player.inventory.slots[slot] = ItemStack::new(item_id, count);
}

fn use_input(sequence: i32, hand: Hand) -> PlayerInput {
    PlayerInput::UseItemOn {
        connection: ConnectionId(1),
        position: POS,
        hand,
        face: 1,
        cursor: [0.5; 3],
        sequence,
    }
}

pub(crate) fn snapshot_block(output: &crate::boundary::TickOutput) -> Option<u32> {
    output
        .snapshot
        .chunks
        .iter()
        .find(|chunk| chunk.pos.x == POS.x.div_euclid(16) && chunk.pos.z == POS.z.div_euclid(16))?
        .chunk
        .get_block(
            POS.x.rem_euclid(16) as u8,
            POS.y,
            POS.z.rem_euclid(16) as u8,
        )
        .map(|id| id.0)
}

#[test]
fn automation_regression_compost_table() {
    assert_eq!(
        chance(&Identifier::parse("minecraft:mushroom_stem").unwrap()),
        Some(65)
    );
    assert_eq!(
        chance(&Identifier::parse("minecraft:grass_block").unwrap()),
        None
    );
    for name in ["open_eyeblossom", "closed_eyeblossom"] {
        let (mut state, entity) = fixture(0);
        give(&mut state, entity, name, 1, Hand::Main);
        run_tick(&mut state, &[use_input(0, Hand::Main)]);
        assert_eq!(level(&state, POS), Some(1), "{name}");
        assert!(
            state.players[&entity].inventory.slots[0].is_empty(),
            "{name}"
        );
    }
}

fn assert_published_level(state: &mut TickState, output: &crate::boundary::TickOutput, want: u8) {
    use crate::journal::{JournalEntry, block_pos_array};

    assert_eq!(level(state, POS), Some(want));
    let expected = level_state(state, POS, want).unwrap();
    assert_eq!(snapshot_block(output), Some(expected));
    let mut changes = output.changes.blocks.iter().filter(|c| c.position == POS);
    assert_eq!(changes.next().map(|c| c.state), Some(expected));
    assert!(changes.next().is_none(), "published an intermediate level");
    let entries = crate::core::journal_entries_for_tick(state, output).unwrap();
    let mut images = entries.iter().filter_map(|entry| match entry {
        JournalEntry::Block { pos, state } if *pos == block_pos_array(POS) => Some(*state),
        _ => None,
    });
    assert_eq!(images.next(), Some(expected));
    assert!(images.next().is_none(), "journaled an intermediate level");
}

#[test]
fn player_and_hoppers_publish_the_final_compost_level_each_tick() {
    let (mut state, entity) = fixture(5);
    let hopper = state
        .registry
        .blocks
        .by_name_and_props(
            &Identifier::parse("minecraft:hopper").unwrap(),
            &[
                ("enabled".into(), "true".into()),
                ("facing".into(), "down".into()),
            ],
        )
        .unwrap()
        .0;
    let upper = (POS.x, POS.y + 1, POS.z);
    let lower = (POS.x, POS.y - 1, POS.z);
    for (x, y, z) in [upper, lower] {
        state.world.set_block(x, y, z, hopper);
        crate::redstone::containers::register(&mut state, BlockPos { x, y, z });
    }
    state.world.fold_overlay();
    give(&mut state, entity, "pumpkin_pie", 1, Hand::Main);
    let pie = state.players[&entity].inventory.slots[0].item_id;
    state.block_entities.get_mut(&upper).unwrap().slots[0] = ItemStack::new(pie, 2);

    let due = state.tick + DELAY;
    let (filled, _, _) = run_tick(&mut state, &[use_input(1, Hand::Main)]);
    assert!(state.players[&entity].inventory.slots[0].is_empty());
    assert_eq!(
        state.block_entities[&upper].slots[0],
        ItemStack::new(pie, 1)
    );
    assert_published_level(&mut state, &filled, 7);

    while state.tick < due {
        run_tick(&mut state, &[]);
        assert_eq!(level(&state, POS), Some(7));
        assert!(state.block_entities[&lower].slots[0].is_empty());
    }
    // The lower hopper empties the newly ready composter before the upper
    // hopper feeds it again. Neither intermediate level may escape the tick.
    let (refilled, _, _) = run_tick(&mut state, &[]);
    let bone_meal = state
        .registry
        .items
        .id_of(&Identifier::parse("minecraft:bone_meal").unwrap())
        .unwrap();
    assert_eq!(
        state.block_entities[&lower].slots[0],
        ItemStack::new(bone_meal, 1)
    );
    assert!(state.block_entities[&upper].slots[0].is_empty());
    assert_published_level(&mut state, &refilled, 1);
}

#[test]
fn due_maturation_and_final_player_fill_publish_only_the_ready_level() {
    let (mut state, entity) = fixture(6);
    // A scheduled tick for the previous composter can outlive its replacement.
    state.block_ticks.schedule(ScheduledBlockTick::new(
        POS,
        Identifier::parse("minecraft:composter").unwrap(),
        state.tick,
        0,
    ));
    give(&mut state, entity, "pumpkin_pie", 1, Hand::Main);
    let (output, _, _) = run_tick(&mut state, &[use_input(1, Hand::Main)]);
    assert!(state.players[&entity].inventory.slots[0].is_empty());
    assert_published_level(&mut state, &output, READY);
}

#[test]
fn fill_debits_once_matures_after_twenty_ticks_and_collects_one_bone_meal() {
    let (mut state, entity) = fixture(0);
    give(&mut state, entity, "pumpkin_pie", 9, Hand::Main);
    let inputs: Vec<_> = (0..9)
        .map(|sequence| use_input(sequence, Hand::Main))
        .collect();
    let (filled, _, _) = run_tick(&mut state, &inputs);
    assert_eq!(level(&state, POS), Some(FULL));
    assert_eq!(
        state.players[&entity].inventory.slots[0].count, 2,
        "seven successful fills debit seven items, never nine"
    );
    assert!(filled.changes.entities_spawned.is_empty());
    let image = state.block_ticks.image();
    assert_eq!(
        image
            .chunks
            .iter()
            .map(|chunk| chunk.ticks.len())
            .sum::<usize>(),
        1
    );
    let deadline = image
        .chunks
        .iter()
        .flat_map(|chunk| &chunk.ticks)
        .next()
        .unwrap()
        .trigger_tick;
    assert_eq!(deadline, filled.tick - 1 + DELAY);
    while state.tick < deadline {
        run_tick(&mut state, &[]);
        assert_eq!(level(&state, POS), Some(FULL));
    }
    let (matured, _, _) = run_tick(&mut state, &[]);
    assert_eq!(level(&state, POS), Some(READY));
    assert!(
        matured
            .changes
            .blocks
            .iter()
            .any(|change| change.position == POS
                && change.state == level_state(&state, POS, READY).unwrap())
    );
    let (collected, _, _) = run_tick(
        &mut state,
        &[
            PlayerInput::Command {
                connection: ConnectionId(1),
                command: "clear @s".into(),
                permission_level: 4,
            },
            use_input(10, Hand::Main),
            use_input(11, Hand::Main),
        ],
    );
    assert_eq!(level(&state, POS), Some(0));
    assert_eq!(
        collected.changes.entities_spawned.len(),
        1,
        "the second empty-hand use cannot duplicate the output"
    );
    let drop = state
        .entities
        .slot_of(collected.changes.entities_spawned[0])
        .unwrap();
    let stack = state.entities.row(drop).item.as_ref().unwrap();
    assert_eq!(
        state
            .registry
            .items
            .name_of(stack.item_id)
            .unwrap()
            .as_str(),
        "minecraft:bone_meal"
    );
    assert_eq!(stack.count, 1);
}

#[test]
fn failed_roll_full_use_offhand_and_creative_do_not_double_debit() {
    let (mut state, entity) = fixture(1);
    give(&mut state, entity, "wheat_seeds", 2, Hand::Off);
    let failed = (0..1000)
        .find(|sequence| fill_seed(POS, *sequence) % 100 >= 30)
        .unwrap();
    run_tick(&mut state, &[use_input(failed, Hand::Off)]);
    assert_eq!(level(&state, POS), Some(1));
    assert_eq!(
        state.players[&entity].inventory.slots[mc_inventory::OFF_HAND].count,
        1
    );
    give(&mut state, entity, "cake", 2, Hand::Off);
    run_tick(&mut state, &[use_input(1, Hand::Off)]);
    assert_eq!(level(&state, POS), Some(2));
    assert_eq!(
        state.players[&entity].inventory.slots[mc_inventory::OFF_HAND].count,
        1
    );
    state.players.get_mut(&entity).unwrap().game_mode = GameMode::Creative;
    run_tick(&mut state, &[use_input(2, Hand::Off)]);
    assert_eq!(level(&state, POS), Some(3));
    assert_eq!(
        state.players[&entity].inventory.slots[mc_inventory::OFF_HAND].count,
        1
    );
}

#[test]
fn first_layer_always_succeeds_and_stale_maturation_never_resurrects_a_block() {
    let (mut state, entity) = fixture(0);
    give(&mut state, entity, "wheat_seeds", 1, Hand::Main);
    let failed_later = (0..1000)
        .find(|sequence| fill_seed(POS, *sequence) % 100 >= 30)
        .unwrap();
    run_tick(&mut state, &[use_input(failed_later, Hand::Main)]);
    assert_eq!(level(&state, POS), Some(1));
    assert!(state.players[&entity].inventory.slots[0].is_empty());
    let full = level_state(&state, POS, FULL).unwrap();
    state.world.set_block(POS.x, POS.y, POS.z, full);
    state.block_ticks.schedule(ScheduledBlockTick::new(
        POS,
        Identifier::parse("minecraft:composter").unwrap(),
        state.tick + DELAY,
        0,
    ));
    let stone = state.registry.states.stone;
    state.world.set_block(POS.x, POS.y, POS.z, stone);
    state.world.fold_overlay();
    for _ in 0..=DELAY {
        let (output, _, _) = run_tick(&mut state, &[]);
        assert!(output.changes.entities_spawned.is_empty());
    }
    assert_eq!(state.world.block_at(POS.x, POS.y, POS.z), Some(stone));
    assert!(
        state
            .block_ticks
            .image()
            .chunks
            .iter()
            .all(|chunk| chunk.ticks.is_empty())
    );
}

#[test]
fn wal_restart_matures_and_checkpoint_restart_collects_without_recrediting_or_redebiting() {
    use crate::journal::{JournalEntry, JournalWriter};
    use crate::native_checkpoint::tests::{read_manifest, read_player};
    use crate::{Core, CoreConfig};

    let dir = std::env::temp_dir().join(format!("mc-core-composter-{}", uuid::Uuid::new_v4()));
    let mut config = CoreConfig::new(dir.clone(), 42);
    config.vanilla_data_dir = Some(data_dir());
    config.view_distance = 1;
    config.simulation_distance = 1;
    config.checkpoint_every_ticks = u64::MAX;
    config.journal_fsync_every_batches = 1;
    let initial = Core::open(config.clone()).unwrap();
    initial.shutdown();
    let base = read_manifest(&config).unwrap().tick;
    let (mut state, entity) = fixture(6);
    let uuid = state
        .entities
        .row(state.entities.slot_of(entity).unwrap())
        .uuid;
    state.tick = base;
    give(&mut state, entity, "cake", 1, Hand::Main);
    let (filled, _, _) = run_tick(
        &mut state,
        &[
            PlayerInput::Command {
                connection: ConnectionId(1),
                command: "gamerule commandModificationBlockLimit 2".into(),
                permission_level: 4,
            },
            PlayerInput::Command {
                connection: ConnectionId(1),
                command: "gamerule playersSleepingPercentage 50".into(),
                permission_level: 4,
            },
            use_input(1, Hand::Main),
        ],
    );
    let mut entries = crate::core::journal_entries_for_tick(&mut state, &filled).unwrap();
    for x in -3..=3 {
        for z in -3..=3 {
            entries.push(JournalEntry::Block {
                pos: [x, 199, z],
                state: state.registry.states.stone,
            });
        }
    }
    let deadline = state
        .block_ticks
        .image()
        .chunks
        .iter()
        .flat_map(|chunk| &chunk.ticks)
        .next()
        .unwrap()
        .trigger_tick;
    {
        let mut writer = JournalWriter::open_test(&dir, 1).unwrap();
        writer.append(base + 1, filled.tick, &entries).unwrap();
        writer.flush().unwrap();
    }
    let reopened = Core::open(config.clone()).unwrap();
    let mut rx = reopened.subscribe();
    assert!(reopened.submit(PlayerInput::Join {
        permission_level: 0,
        connection: ConnectionId(1),
        uuid,
        name: "composter".into()
    }));
    let ready = level_state(&state, POS, READY).unwrap();
    let mut matured = false;
    for _ in 0..200 {
        let output = rx.blocking_recv().unwrap();
        reopened.try_drain_outbox();
        if output
            .changes
            .blocks
            .iter()
            .any(|change| change.position == POS && change.state == ready)
        {
            assert!(output.tick >= deadline);
            matured = true;
            break;
        }
    }
    assert!(matured, "real Core::open resumes WAL-backed maturation");
    assert!(reopened.checkpoint());
    reopened.shutdown();
    assert!(
        read_manifest(&config)
            .unwrap()
            .block_ticks
            .chunks
            .iter()
            .all(|chunk| chunk.ticks.is_empty())
    );
    assert_eq!(
        read_manifest(&config)
            .unwrap()
            .gamerules
            .get("max_block_modifications")
            .map(String::as_str),
        Some("2")
    );
    assert_eq!(
        read_manifest(&config)
            .unwrap()
            .gamerules
            .get("players_sleeping_percentage")
            .map(String::as_str),
        Some("50")
    );

    let collected_core = Core::open(config.clone()).unwrap();
    let mut rx = collected_core.subscribe();
    assert!(collected_core.submit(PlayerInput::Join {
        permission_level: 0,
        connection: ConnectionId(1),
        uuid,
        name: "composter".into()
    }));
    let mut joined = false;
    for _ in 0..200 {
        let output = rx.blocking_recv().unwrap();
        collected_core.try_drain_outbox();
        if output.snapshot.entities.iter().any(|row| row.uuid == uuid)
            && snapshot_block(&output) == Some(ready)
        {
            joined = true;
            break;
        }
    }
    assert!(joined);
    assert!(collected_core.submit(PlayerInput::Command {
        connection: ConnectionId(1),
        command: "fill 2 200 2 4 200 2 stone".into(),
        permission_level: 4,
    }));
    assert!(collected_core.submit(use_input(2, Hand::Main)));
    let mut drops = 0;
    let mut refused_fill = false;
    for _ in 0..40 {
        let output = rx.blocking_recv().unwrap();
        let drains = collected_core.try_drain_outbox();
        refused_fill |= drains.iter().flat_map(|(_, changes)| changes).any(|change| {
            matches!(change, crate::boundary::PlayerChange::Chat { message, .. } if message.contains("maximum 2"))
        });
        drops += output
            .changes
            .entities_spawned
            .iter()
            .filter(|id| {
                output
                    .snapshot
                    .entities
                    .iter()
                    .find(|row| row.id == **id)
                    .and_then(|row| row.appearance.item.as_ref())
                    .is_some_and(|item| {
                        item.item_id
                            == state
                                .registry
                                .items
                                .id_of(&Identifier::parse("minecraft:bone_meal").unwrap())
                                .unwrap()
                    })
            })
            .count();
    }
    assert!(
        refused_fill,
        "checkpoint-restored gamerule still rejects a three-cell fill"
    );
    assert_eq!(
        drops, 1,
        "ready checkpoint produces exactly one item after restart"
    );
    assert!(collected_core.checkpoint());
    collected_core.shutdown();
    let consumed = read_player(&config, &uuid.to_string(), &state.registry.items).unwrap();
    let cake = state
        .registry
        .items
        .id_of(&Identifier::parse("minecraft:cake").unwrap())
        .unwrap();
    assert!(
        consumed
            .inventory
            .iter()
            .all(|item| item.is_empty() || item.item_id != cake),
        "the single fill debit remains durable even if the output was picked up"
    );
    let final_core = Core::open(config).unwrap();
    let mut rx = final_core.subscribe();
    assert!(final_core.submit(PlayerInput::Join {
        permission_level: 0,
        connection: ConnectionId(1),
        uuid,
        name: "composter".into()
    }));
    let empty = level_state(&state, POS, 0).unwrap();
    let mut loaded_empty = false;
    for _ in 0..200 {
        let output = rx.blocking_recv().unwrap();
        final_core.try_drain_outbox();
        if output.snapshot.entities.iter().any(|row| row.uuid == uuid)
            && snapshot_block(&output) == Some(empty)
        {
            loaded_empty = true;
            break;
        }
    }
    assert!(
        loaded_empty,
        "collected checkpoint restores an empty composter"
    );
    assert!(final_core.submit(PlayerInput::Command {
        connection: ConnectionId(1),
        command: "clear @s".into(),
        permission_level: 4,
    }));
    assert!(final_core.submit(use_input(3, Hand::Main)));
    for _ in 0..25 {
        let output = rx.blocking_recv().unwrap();
        final_core.try_drain_outbox();
        assert!(
            !output.changes.entities_spawned.iter().any(|id| {
                output
                    .snapshot
                    .entities
                    .iter()
                    .find(|row| row.id == *id)
                    .and_then(|row| row.appearance.item.as_ref())
                    .is_some_and(|item| {
                        state
                            .registry
                            .items
                            .name_of(item.item_id)
                            .is_some_and(|name| name.as_str() == "minecraft:bone_meal")
                    })
            }),
            "collected checkpoint cannot produce the output again"
        );
    }
    final_core.shutdown();
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn composter_reserved_source_refusal_precedes_fill_and_maturation_effects() {
    let (mut state, actor) = fixture(6);
    give(&mut state, actor, "wheat", 1, Hand::Main);
    crate::crafter::tests::hold(
        &mut state,
        mc_script::ScriptInventoryEndpoint::PlayerInventory { player_id: 1 },
        "wheat",
        1,
    );
    let percent = chance(&Identifier::parse("minecraft:wheat").unwrap()).unwrap();
    let sequence = (0..1024)
        .find(|sequence| fill_seed(POS, *sequence) % 100 < u64::from(percent))
        .unwrap();
    let before = state.world.block_at(POS.x, POS.y, POS.z);
    let writes = state.merge_block_writes.len();
    let mut changes = ChangeSet::default();
    assert!(use_on(
        &mut state,
        actor,
        Hand::Main,
        POS,
        sequence,
        &mut changes
    ));
    assert_eq!(state.world.block_at(POS.x, POS.y, POS.z), before);
    assert_eq!(state.merge_block_writes.len(), writes);
    assert_eq!(state.players[&actor].inventory.slots[0].count, 1);
    assert!(changes.entities_spawned.is_empty());
    state.players.get_mut(&actor).unwrap().inventory.slots[0].count = 2;
    assert!(use_on(
        &mut state,
        actor,
        Hand::Main,
        POS,
        sequence,
        &mut changes
    ));
    assert_eq!(level(&state, POS), Some(FULL));
    assert_eq!(state.players[&actor].inventory.slots[0].count, 1);
}

#[test]
fn creative_composter_fill_retains_reserved_input() {
    let (mut state, actor) = fixture(0);
    give(&mut state, actor, "wheat", 1, Hand::Main);
    state.players.get_mut(&actor).unwrap().game_mode = GameMode::Creative;
    crate::crafter::tests::hold(
        &mut state,
        mc_script::ScriptInventoryEndpoint::PlayerInventory { player_id: 1 },
        "wheat",
        1,
    );
    assert!(use_on(
        &mut state,
        actor,
        Hand::Main,
        POS,
        0,
        &mut ChangeSet::default()
    ));
    assert_eq!(level(&state, POS), Some(1));
    assert_eq!(state.players[&actor].inventory.slots[0].count, 1);
}

#[test]
fn omitted_java_flowers_compost_and_grass_block_does_not() {
    // First layer from empty always succeeds; later layers are chance-gated.
    let (mut state, entity) = fixture(0);
    let empty = state.world.block_at(POS.x, POS.y, POS.z).unwrap();
    for flower in [
        "red_tulip",
        "orange_tulip",
        "white_tulip",
        "pink_tulip",
        "blue_orchid",
        "allium",
        "azure_bluet",
        "lily_of_the_valley",
    ] {
        state.world.set_block(POS.x, POS.y, POS.z, empty);
        state.world.fold_overlay();
        give(&mut state, entity, flower, 1, Hand::Main);
        let _ = run_tick(&mut state, &[use_input(0, Hand::Main)]);
        assert_eq!(level(&state, POS), Some(1), "{flower} composts");
        assert!(state.players[&entity].inventory.slots[0].is_empty());
    }
    // Java: grass blocks compost on Bedrock only: the level never rises.
    state.world.set_block(POS.x, POS.y, POS.z, empty);
    state.world.fold_overlay();
    give(&mut state, entity, "grass_block", 1, Hand::Main);
    let _ = run_tick(&mut state, &[use_input(0, Hand::Main)]);
    assert_eq!(level(&state, POS), Some(0), "grass never composts");
}
