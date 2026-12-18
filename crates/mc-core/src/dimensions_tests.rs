use super::*;

#[path = "dimensions_inventory_tests.rs"]
mod inventory;
#[path = "dimensions_spectator_tests.rs"]
mod spectator;

#[test]
fn creative_flight_resets_when_dimension_change_reissues_abilities() {
    let (mut state, alice, _) = worlds();
    command(&mut state, 1, "gamemode creative Alice");
    crate::tick::run_tick(
        &mut state,
        &[PlayerInput::SetCreativeFlight {
            connection: ConnectionId(1),
            flying: true,
        }],
    );
    assert!(state.players[&alice].creative_flying);
    let (_, drains) = command(&mut state, 1, "execute in the_nether run tp Alice 8 150 8");
    assert!(
        drains
            .iter()
            .flat_map(|(_, changes)| changes)
            .any(|change| {
                matches!(
                    change,
                    PlayerChange::DimensionChanged {
                        dimension: Dimension::Nether,
                        game_mode: 1,
                        ..
                    }
                )
            })
    );
    assert!(!state.other_dimensions[&Dimension::Nether].players[&alice].creative_flying);
}

#[test]
fn command_to_end_platform_does_not_inherit_portal_rotation() {
    let (mut state, alice, _) = worlds();
    let (_, drains) = command(
        &mut state,
        1,
        "execute in the_end run tp Alice 100.5 49 0.5 90 30",
    );
    let end = &state.other_dimensions[&Dimension::End];
    let slot = end.entities.slot_of(alice).unwrap();
    assert_eq!(end.entities.pos(slot), [100.5, 49.0, 0.5]);
    assert!(
        drains
            .iter()
            .flat_map(|(_, changes)| changes)
            .any(|change| matches!(
                change,
                PlayerChange::DimensionChanged {
                    dimension: Dimension::End,
                    rotation: crate::boundary::TravelRotation::Absolute([90.0, 30.0]),
                    ..
                }
            ))
    );
}

#[test]
fn explosion_epoch_survives_same_tick_dimension_transfer() {
    let (mut state, alice, _) = worlds();
    command(&mut state, 1, "gamemode survival Alice");
    let slot = state.entities.slot_of(alice).unwrap();
    let position = state.entities.pos(slot);
    command(
        &mut state,
        1,
        &format!(
            "summon minecraft:tnt {} {} {} {{fuse:1,explosion_power:1}}",
            position[0] + 1.0,
            position[1],
            position[2]
        ),
    );
    let (mut output, drains) = command(&mut state, 1, "execute in the_nether run tp Alice 8 150 8");
    assert_eq!(travel::locate(&state, alice).unwrap().0, Dimension::Nether);
    assert!(drains.iter().any(|(connection, changes)| {
        *connection == ConnectionId(1)
            && changes.iter().any(|change| {
                matches!(
                    change,
                    PlayerChange::DimensionChanged {
                        dimension: Dimension::Nether,
                        ..
                    }
                )
            })
    }));
    assert!(output.changes.explosions.iter().any(|blast| {
        blast
            .knockback
            .iter()
            .any(|&(entity, push)| entity == alice && push != [0.0; 3])
    }));
    let mut epochs = Arc::default();
    crate::core::observe_explosion_knockback(&state, &mut output, &mut epochs);
    assert_eq!(
        output.snapshot.player_knockback_ticks.get(&ConnectionId(1)),
        Some(&(1, output.tick))
    );
}

#[test]
fn dimension_travel_reimages_full_inventory_after_the_respawn_packet() {
    let (mut state, alice, _) = worlds();
    let kit = inventory::Kit::equip(&mut state, alice);
    let (_, local) = command(&mut state, 1, "tp Alice 7 150 7");
    kit.assert_unchanged(&state, Dimension::Overworld, &local);

    for dimension in [Dimension::Nether, Dimension::End, Dimension::Overworld] {
        let (_, drains) = command(
            &mut state,
            1,
            &format!("execute in {} run tp Alice 8 150 8", dimension.name()),
        );
        kit.check_arrival(&mut state, dimension, &drains);
    }
}

#[test]
fn execute_in_commits_native_block_change_and_wal_in_destination_only() {
    let (mut state, alice, _) = worlds();
    let (output, _) = command(
        &mut state,
        1,
        "execute positioned 64 150 64 in minecraft:the_nether run setblock ~ ~ ~ minecraft:diamond_block",
    );
    let pos = crate::boundary::BlockPos { x: 8, y: 150, z: 8 };
    let nether = &output.snapshot.dimensions[&Dimension::Nether];
    assert!(
        nether
            .changes
            .blocks
            .iter()
            .any(|change| change.position == pos)
    );
    assert!(
        !output
            .changes
            .blocks
            .iter()
            .any(|change| change.position == pos)
    );
    assert_eq!(
        travel::locate(&state, alice).unwrap().0,
        Dimension::Overworld
    );
    assert!(
        state.other_dimensions[&Dimension::Nether]
            .merge_block_writes
            .is_empty()
    );
    let entries = crate::core::journal_entries_for_tick(&mut state, &output).unwrap();
    assert!(entries.iter().any(|entry| matches!(entry, crate::journal::JournalEntry::Dimension { dimension: Dimension::Nether, entries }
        if entries.iter().any(|entry| matches!(entry, crate::journal::JournalEntry::Block { pos: [8,150,8], .. })))));
}
#[test]
fn integrity_same_tick_dimension_round_trip_survives_wal_recovery() {
    let directory = TempWorld::new();
    let (mut state, _, _) = worlds();
    let stone = state
        .registry
        .items
        .id_of(&mc_data::Identifier::parse("minecraft:stone").unwrap())
        .unwrap();
    let item = crate::tick::spawn_item_entity(
        &mut state,
        [8.0, 150.0, 8.0],
        mc_data::ItemStack::new(stone, 7),
    );
    let uuid = state
        .entities
        .row(state.entities.slot_of(item).unwrap())
        .uuid;
    let inputs = [Dimension::Nether, Dimension::Overworld].map(|dimension| PlayerInput::Command {
        connection: ConnectionId(1),
        command: format!("execute in {} run tp {uuid} 8 150 8", dimension.name()),
        permission_level: 2,
    });
    let (output, _, _) = crate::tick::run_tick(&mut state, &inputs);
    assert_eq!(
        travel::locate(&state, item).unwrap().0,
        Dimension::Overworld
    );
    assert!(output.changes.entities_removed.contains(&item));
    assert!(output.changes.entities_spawned.contains(&item));
    let entries = crate::core::journal_entries_for_tick(&mut state, &output).unwrap();
    let mut writer = crate::journal::JournalWriter::open_test(&directory.0, 1).unwrap();
    writer.append(1, output.tick, &entries).unwrap();
    writer.flush().unwrap();
    drop(writer);
    let batches =
        crate::journal::read_complete_batches_after_test(&directory.0.join("journal"), 0).unwrap();
    let replay = crate::journal::replay_batches(
        Default::default(),
        &journal_for_dimension(&batches, Dimension::Overworld),
    );
    assert_eq!(
        replay
            .entities
            .get(&item.0)
            .and_then(|entity| entity.item.as_ref())
            .map(|stack| stack.count),
        Some(7)
    );
    let nether = crate::journal::replay_batches(
        Default::default(),
        &journal_for_dimension(&batches, Dimension::Nether),
    );
    assert!(!nether.entities.contains_key(&item.0));
}

#[test]
fn advancement_global_dispatch_mutates_players_in_their_own_dimensions() {
    use mc_data::advancements::{AdvancementDefinition, AdvancementTree, Criterion};
    let (mut state, alice, bob) = worlds();
    let mut registry = crate::registry::CoreRegistry::load(None).unwrap();
    let mut tree = AdvancementTree::default();
    tree.definitions.insert(
        "test:global".into(),
        AdvancementDefinition {
            criteria: [(
                "command".into(),
                Criterion {
                    trigger: "minecraft:impossible".into(),
                    ..Default::default()
                },
            )]
            .into(),
            requirements: vec![vec!["command".into()]],
            ..Default::default()
        },
    );
    registry.advancements = Arc::new(tree);
    let registry = Arc::new(registry);
    state.registry = Arc::clone(&registry);
    for world in state.other_dimensions.values_mut() {
        world.registry = Arc::clone(&registry);
    }
    command(&mut state, 1, "advancement grant @a only test:global");
    for entity in [alice, bob] {
        let (dimension, _) = travel::locate(&state, entity).unwrap();
        assert_eq!(
            travel::world(&state, dimension).unwrap().players[&entity].advancement_progress["test:global"]
                ["done"],
            true,
        );
    }
    command(
        &mut state,
        1,
        "advancement revoke Bob only test:global command",
    );
    let nether = travel::world(&state, Dimension::Nether).unwrap();
    assert_ne!(
        nether.players[&bob].advancement_progress["test:global"]["done"],
        true
    );
    assert_eq!(
        state.players[&alice].advancement_progress["test:global"]["done"],
        true
    );
}

#[test]
fn vanilla_dimension_keys_and_region_directories_are_closed() {
    let root = Path::new("world");
    for dimension in Dimension::ALL {
        assert_eq!(Dimension::parse(dimension.name()), Some(dimension));
        assert_eq!(
            serde_json::from_str::<Dimension>(&serde_json::to_string(&dimension).unwrap()).unwrap(),
            dimension
        );
    }
    assert_eq!(
        Dimension::Overworld.directory(root),
        root.join("dimensions/minecraft/overworld")
    );
    assert_eq!(
        Dimension::Nether.directory(root),
        root.join("dimensions/minecraft/the_nether")
    );
    assert_eq!(
        Dimension::End.directory(root),
        root.join("dimensions/minecraft/the_end")
    );
    assert!(serde_json::from_str::<Dimension>("\"minecraft:unknown\"").is_err());
    assert!(Dimension::Nether.water_evaporates());
    assert!(!Dimension::End.beds_work());
    assert!(!Dimension::Nether.has_weather());
}

#[test]
fn global_tick_budget_follows_dimension_swaps_without_refilling() {
    use crate::tick_budget::{Consumer, DECISIONS_PER_TICK, Kind, PATH_NODES_PER_TICK};

    let registry = Arc::new(crate::registry::CoreRegistry::load(None).unwrap());
    let mut root = dimension_state(Dimension::Overworld, Arc::clone(&registry), None);
    let mut children = [
        dimension_state(Dimension::Nether, Arc::clone(&registry), None),
        dimension_state(Dimension::End, registry, None),
    ];
    root.tick_budget.reset(7);
    assert!(
        root.tick_budget
            .try_charge(root.dimension, Consumer::Brain, Kind::Decision, 4,)
    );
    assert!(
        root.tick_budget
            .try_charge(root.dimension, Consumer::Brain, Kind::PathNode, 4,)
    );

    for (entry, index) in [0, 1, 0].into_iter().enumerate() {
        let world = &mut children[index];
        swap_globals(&mut root, world);
        assert_eq!(
            world.tick_budget.remaining(Kind::Decision),
            DECISIONS_PER_TICK - 4 - entry,
        );
        assert_eq!(
            world.tick_budget.remaining(Kind::PathNode),
            PATH_NODES_PER_TICK - 4 - entry
        );
        assert!(
            world
                .tick_budget
                .try_charge(world.dimension, Consumer::Brain, Kind::Decision, 1)
        );
        assert!(
            world
                .tick_budget
                .try_charge(world.dimension, Consumer::Brain, Kind::PathNode, 1)
        );
        swap_globals(&mut root, world);
    }

    root.tick_budget.reset(7);
    assert_eq!(
        root.tick_budget.remaining(Kind::Decision),
        DECISIONS_PER_TICK - 7
    );
    assert_eq!(
        root.tick_budget.remaining(Kind::PathNode),
        PATH_NODES_PER_TICK - 7
    );
    root.tick_budget.exhaust_for_test(Kind::Decision);
    root.tick_budget.exhaust_for_test(Kind::PathNode);
    assert_eq!(root.tick_budget.remaining(Kind::Decision), 0);
    assert_eq!(root.tick_budget.remaining(Kind::PathNode), 0);
    assert!(
        !root
            .tick_budget
            .try_charge(root.dimension, Consumer::Brain, Kind::Decision, 1)
    );
    assert!(
        !root
            .tick_budget
            .try_charge(root.dimension, Consumer::Brain, Kind::PathNode, 1)
    );
    root.tick_budget.reset(8);
    swap_globals(&mut root, &mut children[0]);
    assert_eq!(
        children[0].tick_budget.remaining(Kind::Decision),
        DECISIONS_PER_TICK,
    );
    assert_eq!(
        children[0].tick_budget.remaining(Kind::PathNode),
        PATH_NODES_PER_TICK,
    );
    swap_globals(&mut root, &mut children[0]);
}

use crate::boundary::{PlayerChange, PlayerInput};
use crate::tick::TickState;
use mc_domain::{ConnectionId, EntityId};
use std::sync::Arc;

fn dimension_state(
    dimension: Dimension,
    registry: Arc<crate::registry::CoreRegistry>,
    directory: Option<std::path::PathBuf>,
) -> TickState {
    let generator: Arc<dyn mc_world::ChunkGenerator> = match dimension {
        Dimension::Overworld => Arc::new(mc_worldgen::TerrainGenerator::new(
            42,
            Arc::clone(&registry.blocks),
        )),
        Dimension::Nether => Arc::new(
            mc_worldgen::NetherGenerator::try_new(42, Arc::clone(&registry.blocks)).unwrap(),
        ),
        Dimension::End => {
            Arc::new(mc_worldgen::EndGenerator::try_new(42, Arc::clone(&registry.blocks)).unwrap())
        }
    };
    let world = if let Some(directory) = &directory {
        crate::world::ChunkWorld::new_native(
            42,
            crate::native_checkpoint::tests::fixture_store(&import_config(directory)).unwrap(),
            crate::native_checkpoint::dimension_id(dimension),
            generator,
            &registry,
            mc_world::BlockStateId(registry.states.air),
            [8, 150, 8],
            dimension.geometry(),
        )
    } else {
        crate::world::ChunkWorld::in_dimension(
            42,
            dimension,
            generator,
            &registry,
            mc_world::BlockStateId(registry.states.air),
            [8, 150, 8],
        )
    };
    let mut state = TickState::new(registry, world, 0, 4096);
    state.dimension = dimension;
    state.gamerules.insert("spawn_mobs".into(), "false".into());
    if let Some(directory) = directory {
        crate::native_checkpoint::tests::restore_fixture_clock(
            &mut state,
            &import_config(&directory),
        )
        .unwrap();
    }
    let want = [(mc_world::ChunkPos { x: 0, z: 0 }, 0)]
        .into_iter()
        .collect();
    state.world.ensure_blocking(&want);
    assert!(
        state.world.load_errors().next().is_none(),
        "{:?}",
        state.world.load_errors().next()
    );
    for x in 0..16 {
        for z in 0..16 {
            state
                .world
                .set_block(x, 149, z, state.registry.states.stone);
        }
    }
    state.world.fold_overlay();
    state
}

fn worlds() -> (TickState, EntityId, EntityId) {
    let registry = Arc::new(crate::registry::CoreRegistry::load(None).unwrap());
    let mut state = dimension_state(Dimension::Overworld, Arc::clone(&registry), None);
    for dimension in [Dimension::Nether, Dimension::End] {
        state.other_dimensions.insert(
            dimension,
            Box::new(dimension_state(dimension, Arc::clone(&registry), None)),
        );
    }
    crate::tick::run_tick(
        &mut state,
        &[
            PlayerInput::Join {
                connection: ConnectionId(1),
                uuid: uuid::Uuid::from_u128(1),
                name: "Alice".into(),
                permission_level: 0,
            },
            PlayerInput::Join {
                connection: ConnectionId(2),
                uuid: uuid::Uuid::from_u128(2),
                name: "Bob".into(),
                permission_level: 0,
            },
        ],
    );
    let alice = state.connections.entity_of(ConnectionId(1)).unwrap();
    let bob = state.connections.entity_of(ConnectionId(2)).unwrap();
    command(&mut state, 1, "execute in the_nether run tp Bob 8 150 8");
    assert_eq!(travel::locate(&state, bob).unwrap().0, Dimension::Nether);
    (state, alice, bob)
}

fn command(
    state: &mut TickState,
    connection: u64,
    command: &str,
) -> (
    crate::boundary::TickOutput,
    Vec<(ConnectionId, Vec<PlayerChange>)>,
) {
    let (output, drains, _) = crate::tick::run_tick(
        state,
        &[PlayerInput::Command {
            connection: ConnectionId(connection),
            command: command.into(),
            permission_level: 2,
        }],
    );
    (output, drains)
}

fn translation(change: &PlayerChange, key: &str) -> bool {
    matches!(change, PlayerChange::StyledChat { content: mc_nbt::Tag::Compound(fields), .. }
        if fields.iter().any(|(name, value)| name == "translate" && value == &mc_nbt::Tag::String(key.into())))
}

#[test]
fn frozen_cross_world_query_reports_the_published_age_after_a_step() {
    let (mut state, _, _) = worlds();
    state.tick_control.set_frozen(true);
    for advance in [false, true, false] {
        if advance {
            assert!(state.tick_control.step(1));
            crate::tick::run_tick(&mut state, &[]);
        }
        let (out, drains) = command(
            &mut state,
            1,
            "execute in the_nether run time query gametime",
        );
        let age = out.snapshot.dimensions[&Dimension::Nether]
            .snapshot
            .game_time;
        let expected = mc_command_feedback::translated(
            "commands.time.query",
            vec![mc_command_feedback::text(age)],
        );
        assert!(
            drains.iter().any(|(connection, changes)| {
                *connection == ConnectionId(1) && changes.iter().any(|change| {
                matches!(change, PlayerChange::StyledChat { content } if *content == expected)
            })
            }),
            "cross-world query must match Nether age {age}: {drains:?}"
        );
    }
}

#[test]
fn paused_daylight_survives_nether_effect_and_block_refreshes() {
    let (mut state, _, _) = worlds();
    let (paused, _) = command(&mut state, 1, "gamerule minecraft:advance_time false");
    let day = paused.snapshot.day_time;
    let mut age = paused.snapshot.game_time;
    for (text, effect) in [
        ("effect give Bob minecraft:hunger 20 255 true", Some(true)),
        ("", None),
        ("effect clear Bob minecraft:hunger", Some(false)),
        ("execute in the_nether run time query gametime", None),
        (
            "execute in the_nether run setblock 10 150 10 minecraft:stone",
            None,
        ),
        ("", None),
    ] {
        let input = (!text.is_empty()).then(|| {
            PlayerInput::ConsoleCommand(crate::command_console::ConsoleCommand::new(text.into()).0)
        });
        let (out, drains, _) = crate::tick::run_tick(&mut state, input.as_slice());
        let nether = &out.snapshot.dimensions[&Dimension::Nether];
        if let Some(give) = effect {
            assert!(
                drains.iter().any(|(id, changes)| {
                    *id == ConnectionId(2)
                        && changes.iter().any(|change| match change {
                            PlayerChange::MobEffect { effect, .. } => {
                                give && effect.id == crate::effects::EffectId::Hunger
                            }
                            PlayerChange::RemoveMobEffect { id } => {
                                !give && *id == crate::effects::EffectId::Hunger
                            }
                            _ => false,
                        })
                }),
                "{text}"
            );
        }
        if text.contains("setblock") {
            assert!(nether.changes.blocks.iter().any(|c| c.position
                == crate::boundary::BlockPos {
                    x: 10,
                    y: 150,
                    z: 10
                }));
        }
        age += 1;
        assert_eq!(nether.snapshot.game_time, age);
        assert_eq!(nether.snapshot.day_time, day);
        assert_eq!(nether.snapshot.day_time_rate, 0.0, "{text}");
    }
}

#[test]
fn daylight_changes_from_the_nether_reach_every_view_in_the_same_tick() {
    let (mut state, _, _) = worlds();
    for (value, rate) in [("false", 0.0), ("true", 1.0)] {
        let (out, _) = command(
            &mut state,
            2,
            &format!("gamerule minecraft:advance_time {value}"),
        );
        let root = &out.snapshot;
        assert_eq!(root.day_time_rate, rate);
        for child in root.dimensions.values() {
            assert_eq!(child.snapshot.day_time_rate, rate);
        }
        let (next, _, _) = crate::tick::run_tick(&mut state, &[]);
        assert_eq!(next.snapshot.day_time, root.day_time + rate as i64);
    }
}

/// Gamerules are server-wide: a rule set by a player in the Nether reaches the edge's cell too.
#[test]
fn send_command_feedback_set_from_the_nether_is_published_for_the_edge() {
    let (mut state, _, bob) = worlds();
    let published = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
    state.published_command_feedback = Some(std::sync::Arc::clone(&published));
    let shown = || published.load(std::sync::atomic::Ordering::Relaxed);
    assert_eq!(travel::locate(&state, bob).unwrap().0, Dimension::Nether);
    command(&mut state, 2, "gamerule send_command_feedback false");
    assert!(!shown());
    command(&mut state, 2, "gamerule send_command_feedback true");
    assert!(shown());
}

#[test]
fn dimensional_teleport_success_obeys_player_feedback_rule() {
    let (mut state, alice, _) = worlds();
    command(&mut state, 1, "gamerule send_command_feedback false");
    let (_, drains) = command(&mut state, 1, "tp @s 10 150 10");
    let slot = state.entities.slot_of(alice).unwrap();
    assert_eq!(state.entities.pos(slot)[0], 10.0);
    assert!(
        !drains
            .iter()
            .flat_map(|(_, changes)| changes)
            .any(|change| translation(change, "commands.teleport.success.location.single"))
    );
    let (_, drains) = command(&mut state, 1, r#"title @s title {"text":"Visible"}"#);
    assert!(
        drains
            .iter()
            .flat_map(|(_, changes)| changes)
            .any(|change| matches!(change, PlayerChange::Title(_)))
    );
    assert!(
        !drains
            .iter()
            .flat_map(|(_, changes)| changes)
            .any(|change| translation(change, "commands.title.show.title.single"))
    );
    let (_, drains) = command(&mut state, 1, "spawnpoint @s 9 150 9");
    assert_eq!(state.players[&alice].respawn_point, Some([9, 150, 9]));
    assert!(!drains.iter().flat_map(|(_, changes)| changes).any(|change|
        matches!(change, PlayerChange::Chat { message } if message.contains("Set spawn point"))));
    command(&mut state, 1, "gamerule send_command_feedback true");
    let (_, drains) = command(&mut state, 1, "tp @s 11 150 10");
    assert!(
        drains
            .iter()
            .flat_map(|(_, changes)| changes)
            .any(|change| translation(change, "commands.teleport.success.location.single"))
    );
}

#[test]
fn shared_command_execution_reports_missing_player_and_entity_targets() {
    let (mut state, _, _) = worlds();
    for connection in [1, 2] {
        for (input, key) in [
            (
                "gamemode creative Missing",
                "argument.entity.notfound.player",
            ),
            (
                "give Missing minecraft:stone",
                "argument.entity.notfound.player",
            ),
            ("kill Missing", "argument.entity.notfound.entity"),
            (
                "effect give Missing minecraft:speed",
                "argument.entity.notfound.entity",
            ),
        ] {
            let (_, drains) = command(&mut state, connection, input);
            let feedback: Vec<_> = drains
                .iter()
                .filter(|(recipient, _)| *recipient == ConnectionId(connection))
                .flat_map(|(_, changes)| changes)
                .collect();
            assert!(
                format!("{feedback:?}").contains(key),
                "{input}: {feedback:?}"
            );
        }
    }
}

#[test]
fn cross_world_damage_publishes_to_target_after_local_food_without_carrying_a_debt() {
    let (mut state, alice, bob) = worlds();
    let world = state.other_dimensions.get_mut(&Dimension::Nether).unwrap();
    let slot = world.entities.slot_of(bob).unwrap();
    world.entities.row_mut(slot).protected_until = 0;
    let owner = ConnectionId(2);
    let pulses = |batch: &[(ConnectionId, Vec<PlayerChange>)]| {
        batch
            .iter()
            .flat_map(|(conn, list)| {
                list.iter().filter_map(move |change| match change {
                    PlayerChange::Health { health, .. } => Some((*conn, Some(*health))),
                    PlayerChange::Damage { .. } => Some((*conn, None)),
                    _ => None,
                })
            })
            .collect::<Vec<_>>()
    };
    let (_, first) = command(&mut state, 1, "damage Bob 0.5 minecraft:generic");
    assert_eq!(pulses(&first), [(owner, None), (owner, Some(19.5))]);
    let (_, second) = command(&mut state, 1, "damage Bob 1 minecraft:generic");
    assert_eq!(pulses(&second), [(owner, Some(19.0))]);
    let (_, quiet, _) = crate::tick::run_tick(&mut state, &[]);
    assert!(pulses(&quiet).is_empty());
    assert_eq!(state.players[&alice].vitals.health, 20.0);
    assert_eq!(
        state.other_dimensions[&Dimension::Nether].players[&bob]
            .vitals
            .health,
        19.0
    );
}

#[test]
fn global_give_and_message_reach_the_nether_player_once() {
    let (mut state, alice, bob) = worlds();
    command(&mut state, 1, "give @a minecraft:stone 3");
    let stone = state
        .registry
        .items
        .id_of(&mc_data::Identifier::parse("minecraft:stone").unwrap())
        .unwrap();
    for entity in [alice, bob] {
        let (dimension, _) = travel::locate(&state, entity).unwrap();
        let player = &travel::world(&state, dimension).unwrap().players[&entity];
        assert_eq!(
            player
                .inventory
                .slots
                .iter()
                .filter(|stack| stack.item_id == stone)
                .map(|stack| stack.count)
                .sum::<i32>(),
            3
        );
    }
    let (_, drains) = command(&mut state, 1, "msg Bob hello");
    let incoming: Vec<_> = drains
        .iter()
        .filter(|(connection, _)| *connection == ConnectionId(2))
        .flat_map(|(_, queue)| queue)
        .filter(|change| translation(change, "commands.message.display.incoming"))
        .collect();
    assert_eq!(incoming.len(), 1);
    assert!(format!("{:?}", incoming[0]).contains("Alice"));
    let (_, drains) = command(&mut state, 2, "msg Alice reply");
    assert_eq!(
        drains
            .iter()
            .filter(|(connection, _)| *connection == ConnectionId(1))
            .flat_map(|(_, queue)| queue)
            .filter(|change| translation(change, "commands.message.display.incoming"))
            .count(),
        1
    );
}

#[test]
fn global_selector_limit_is_applied_once_across_worlds() {
    let (mut state, alice, bob) = worlds();
    command(
        &mut state,
        1,
        "give @a[limit=1,sort=arbitrary] minecraft:diamond 1",
    );
    let diamond = state
        .registry
        .items
        .id_of(&mc_data::Identifier::parse("minecraft:diamond").unwrap())
        .unwrap();
    let total: i32 = [alice, bob]
        .into_iter()
        .map(|entity| {
            let (dimension, _) = travel::locate(&state, entity).unwrap();
            travel::world(&state, dimension).unwrap().players[&entity]
                .inventory
                .slots
                .iter()
                .filter(|stack| stack.item_id == diamond)
                .map(|stack| stack.count)
                .sum::<i32>()
        })
        .sum();
    assert_eq!(total, 1);
}

#[test]
fn weather_command_from_the_nether_only_changes_the_overworld() {
    let (mut state, _, _) = worlds();
    let (output, _) = command(&mut state, 2, "weather rain 60");
    assert!(output.snapshot.raining);
    for dimension in [Dimension::Nether, Dimension::End] {
        let snapshot = &output.in_dimension(dimension).unwrap().snapshot;
        assert!(!snapshot.raining);
        assert_eq!(snapshot.rain_level, 0.0);
        assert_eq!(snapshot.thunder_level, 0.0);
        assert_eq!(
            state.other_dimensions[&dimension].weather.0,
            crate::commands::Weather::Clear
        );
    }
    assert_eq!(state.weather.0, crate::commands::Weather::Rain);
    let (output, _, _) = crate::tick::run_tick(&mut state, &[]);
    assert!(output.snapshot.rain_level > 0.0);
}

#[test]
fn scoreboard_and_chat_are_global_but_entity_visibility_is_not() {
    let (mut state, _, bob) = worlds();
    let (_, drains) = command(&mut state, 1, "scoreboard objectives add points dummy");
    assert!(
        drains
            .iter()
            .filter(|(connection, _)| *connection == ConnectionId(2))
            .flat_map(|(_, queue)| queue)
            .any(|change| matches!(change, PlayerChange::Scoreboard { .. }))
    );
    command(&mut state, 1, "scoreboard players set @a points 7");
    assert_eq!(state.scoreboard.scores["Alice"]["points"].value, 7);
    assert_eq!(state.scoreboard.scores["Bob"]["points"].value, 7);
    let (output, drains, _) = crate::tick::run_tick(
        &mut state,
        &[PlayerInput::Chat {
            connection: ConnectionId(2),
            message: "nether chat".into(),
        }],
    );
    assert!(
        !output
            .snapshot
            .entities
            .iter()
            .any(|entity| entity.id == bob)
    );
    for connection in [ConnectionId(1), ConnectionId(2)] {
        assert_eq!(
            drains
                .iter()
                .filter(|(recipient, _)| *recipient == connection)
                .flat_map(|(_, queue)| queue)
                .filter(
                    |change| matches!(change, PlayerChange::StyledChat { content, .. }
                if format!("{content:?}").contains("nether chat"))
                )
                .count(),
            1
        );
    }
}

#[test]
fn private_and_team_messages_cross_dimensions() {
    let (mut state, _, _) = worlds();
    for alias in ["msg", "tell", "w"] {
        let (_, drains) = command(&mut state, 1, &format!("{alias} Bob hello"));
        assert!(
            drains
                .iter()
                .filter(|(id, _)| *id == ConnectionId(2))
                .flat_map(|(_, changes)| changes)
                .any(|change| translation(change, "commands.message.display.incoming"))
        );
    }
    command(&mut state, 1, "team add red");
    command(&mut state, 1, "team join red Alice");
    command(&mut state, 1, "team join red Bob");
    for alias in ["teammsg", "tm"] {
        let (_, drains) = command(&mut state, 1, &format!("{alias} hello"));
        assert!(
            drains
                .iter()
                .filter(|(id, _)| *id == ConnectionId(2))
                .flat_map(|(_, changes)| changes)
                .any(|change| translation(change, "chat.type.team.text"))
        );
    }
}

#[test]
fn roster_spans_dimensions_without_changing_on_travel() {
    let (mut state, _, _) = worlds();
    assert_eq!(state.dimension_globals.roster.len(), 2);
    let roster = Arc::clone(&state.dimension_globals.roster);
    command(&mut state, 2, "execute in the_end run tp @s 8 150 8");
    assert!(Arc::ptr_eq(&roster, &state.dimension_globals.roster));
    let (_, drains, _) = crate::tick::run_tick(
        &mut state,
        &[PlayerInput::Leave {
            connection: ConnectionId(2),
        }],
    );
    assert_eq!(state.dimension_globals.roster.len(), 1);
    assert!(
        drains
            .iter()
            .filter(|(connection, _)| *connection == ConnectionId(1))
            .flat_map(|(_, queue)| queue)
            .any(
                |change| matches!(change, PlayerChange::Roster { removed, .. }
            if removed.as_ref() == [uuid::Uuid::from_u128(2)])
            )
    );
}

#[test]
fn global_spawnpoint_uses_source_dimension_and_cross_dimension_death_returns_there() {
    let (mut state, alice, bob) = worlds();
    command(&mut state, 2, "spawnpoint Alice 8 150 8");
    assert_eq!(state.players[&alice].respawn_dimension, Dimension::Nether);
    let want = crate::world::chunks_in_radius(mc_world::ChunkPos { x: 0, z: 0 }, 1)
        .into_iter()
        .map(|position| (position, 0))
        .collect();
    state.world.ensure_blocking(&want);
    let (sprinting, _, _) = crate::tick::run_tick(
        &mut state,
        &[PlayerInput::Sprint {
            connection: ConnectionId(2),
            sprinting: true,
        }],
    );
    assert_ne!(
        sprinting.snapshot.dimensions[&Dimension::Nether]
            .snapshot
            .entities
            .get(bob)
            .unwrap()
            .appearance
            .shared_flags
            & 0x08,
        0,
        "fixture: Bob sprints before dying in the Nether"
    );
    command(&mut state, 1, "kill Bob");
    assert!(
        !state.other_dimensions[&Dimension::Nether]
            .entities
            .body(travel::locate(&state, bob).unwrap().1)
            .alive
    );
    let (output, drains, _) = crate::tick::run_tick(
        &mut state,
        &[PlayerInput::Respawn {
            connection: ConnectionId(2),
        }],
    );
    assert_eq!(travel::locate(&state, bob).unwrap().0, Dimension::Overworld);
    assert!(
        output
            .snapshot
            .entities
            .iter()
            .any(|entity| entity.id == bob)
    );
    assert_eq!(
        output
            .snapshot
            .entities
            .get(bob)
            .unwrap()
            .appearance
            .shared_flags
            & 0x18,
        0,
        "the first destination image must not inherit the previous life's sprint"
    );
    assert_eq!(
        output.snapshot.entities.get(bob).unwrap().appearance.pose,
        0
    );
    assert_eq!(
        state
            .entities
            .body(travel::locate(&state, bob).unwrap().1)
            .height,
        mc_blueprint::PLAYER_BODY.height
    );
    assert!(
        drains
            .iter()
            .filter(|(connection, _)| *connection == ConnectionId(2))
            .flat_map(|(_, queue)| queue)
            .any(|change| matches!(
                change,
                PlayerChange::Respawned {
                    dimension: Dimension::Overworld,
                    ..
                }
            ))
    );
}

struct TempWorld(std::path::PathBuf);

impl TempWorld {
    fn new() -> Self {
        let directory =
            std::env::temp_dir().join(format!("mc-core-dimensions-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&directory).unwrap();
        Self(directory)
    }
}

impl Drop for TempWorld {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn real_generators_and_native_roundtrip_keep_same_coordinates_isolated() {
    let directory = TempWorld::new();
    let registry = Arc::new(crate::registry::CoreRegistry::load(None).unwrap());
    let position = mc_world::ChunkPos { x: 0, z: 0 };
    for (dimension, marker) in Dimension::ALL.into_iter().zip([
        "minecraft:stone",
        "minecraft:glowstone",
        "minecraft:obsidian",
    ]) {
        let id = registry
            .blocks
            .block(&mc_data::Identifier::parse(marker).unwrap())
            .unwrap()
            .default
            .0;
        let mut state =
            dimension_state(dimension, Arc::clone(&registry), Some(directory.0.clone()));
        assert_eq!(
            state.world.chunk(position).unwrap().geometry(),
            dimension.geometry()
        );
        state.world.set_block(8, 150, 8, id);
        state.world.fold_overlay();
        let capture = state.world.capture_dirty(&Default::default());
        assert_eq!(capture.write().unwrap().len(), 1);
        drop(state);
        let reopened = dimension_state(dimension, Arc::clone(&registry), Some(directory.0.clone()));
        assert_eq!(reopened.world.block_at(8, 150, 8), Some(id));
        assert_eq!(
            reopened.world.chunk(position).unwrap().geometry(),
            dimension.geometry()
        );
        assert!(directory.0.join("native/state.redb").is_file());
    }
}

#[test]
fn dimension_contract_rejects_changed_geometry_and_missing_history_registry() {
    for missing in [false, true] {
        let directory = TempWorld::new();
        let config = crate::CoreConfig::new(directory.0.clone(), 42);
        let store = crate::native_checkpoint::tests::fixture_store(&config).unwrap();
        let mut image = store.read_checkpoint().unwrap();
        let mut dimensions: serde_json::Value =
            serde_json::from_slice(&image.globals["dimensions"].payload).unwrap();
        if missing {
            dimensions.as_object_mut().unwrap().remove("1");
        } else {
            dimensions["1"]["min_y"] = serde_json::json!(-64);
        }
        image.globals.get_mut("dimensions").unwrap().payload =
            serde_json::to_vec(&dimensions).unwrap();
        for global in image.globals.values_mut() {
            global.captured_tick = 1;
        }
        let mut manifest: crate::journal::CheckpointManifest =
            serde_json::from_slice(&image.globals["checkpoint"].payload).unwrap();
        manifest.tick = 1;
        for child in manifest.dimensions.values_mut() {
            child.tick = 1;
        }
        image.globals.get_mut("checkpoint").unwrap().payload =
            serde_json::to_vec(&manifest).unwrap();
        let registry = crate::registry::CoreRegistry::load(None).unwrap();
        let committed = store.commit_checkpoint(
            mc_world::native::NativeCheckpoint {
                tick: 1,
                previous_tick: 0,
                chunks: &[],
                entities: &[],
                players: &[],
                globals: &image.globals,
            },
            &registry.blocks,
            &registry.items,
        );
        let error = match committed {
            Ok(()) => {
                drop(store);
                crate::Core::open(config).unwrap_err().to_string()
            }
            Err(error) => error.to_string(),
        };
        assert!(
            error.contains("generation") || error.contains("dimension"),
            "{error}",
        );
    }
}

#[test]
fn void_collision_and_damage_use_each_world_minimum() {
    let registry = Arc::new(crate::registry::CoreRegistry::load(None).unwrap());
    for dimension in Dimension::ALL {
        let mut state = dimension_state(dimension, Arc::clone(&registry), None);
        let minimum = dimension.geometry().min_y();
        assert_eq!(state.world.block_at(8, minimum - 1, 8), None);
        assert_eq!(
            state.world.physics_block_at(8, minimum - 1, 8),
            Some(state.registry.states.air)
        );
        assert_eq!(state.world.physics_block_at(1000, minimum - 1, 1000), None);
        let entity = state.spawn_mob(
            state.registry.cow_type_id,
            [8.0, f64::from(minimum - 65), 8.0],
            10.0,
        );
        state
            .entities
            .row_mut(state.entities.slot_of(entity).unwrap())
            .protected_until = 0;
        state.tick = 10;
        let mut intents = Vec::new();
        rules::void_intents(&mut state, &mut intents);
        assert_eq!(intents.len(), 1);
        state.merge(&mut intents);
        state.commit_merge_effects();
        let row = state.entities.row(state.entities.slot_of(entity).unwrap());
        assert_eq!(row.health, 6.0);
    }
}

#[test]
fn nether_lava_retains_short_delay_and_longer_horizontal_flow() {
    use crate::boundary::BlockPos;
    use crate::fluids::{self, Fluid, hydro};

    let registry = Arc::new(crate::registry::CoreRegistry::load(None).unwrap());
    for (dimension, delay) in [
        (Dimension::Overworld, 30),
        (Dimension::Nether, 10),
        (Dimension::End, 30),
    ] {
        for drop_at_four in [false, true] {
            let mut state = dimension_state(dimension, Arc::clone(&registry), None);
            let b = state.registry.states;
            let cells =
                [(8, 8), (9, 8), (7, 8), (8, 9), (8, 7)].map(|(x, z)| BlockPos { x, y: 150, z });
            if drop_at_four {
                state.world.set_block(12, 149, 8, b.air);
            }
            state.world.set_block(8, 150, 8, b.lava_levels[0]);
            fluids::schedule(&mut state, &[(cells[0], b.lava_levels[0])]);
            assert_eq!(state.fluid_ticks.image().due[0].deadline, delay);
            state.world.set_active_chunks(
                [mc_world::ChunkPos { x: 0, z: 0 }].into_iter().collect(),
                state.tick,
            );
            let stock = |s: &TickState| cells.map(|p| hydro::free(s, p, Fluid::Lava).unwrap());
            let mut writes = Vec::new();
            state.tick = delay - 1;
            fluids::run(&mut state, &mut writes, &mut Vec::new());
            assert!(writes.is_empty());
            assert_eq!(stock(&state), [48_000, 0, 0, 0, 0]);
            state.tick = delay;
            fluids::run(&mut state, &mut writes, &mut Vec::new());

            // A finite source pays for the whole front. Only Nether lava
            // can see a drop four blocks away and prefer its first step.
            let toward_drop = drop_at_four && dimension == Dimension::Nether;
            let (expected, blocks) = if toward_drop {
                let half = b.lava_levels[4];
                ([24_000, 24_000, 0, 0, 0], [half, half, b.air, b.air, b.air])
            } else {
                ([9_600; 5], [b.lava_levels[7]; 5])
            };
            assert_eq!(stock(&state), expected, "{dimension:?} drop={drop_at_four}");
            assert_eq!(writes.len(), if toward_drop { 2 } else { 5 });
            for (p, block) in cells.into_iter().zip(blocks) {
                assert_eq!(state.world.block_at(p.x, p.y, p.z), Some(block));
                assert_eq!(writes.contains(&(p, block)), block != b.air);
            }
        }
    }
}

#[test]
fn cross_dimension_wal_then_checkpoint_restart_preserves_player_and_world_custody() {
    let directory = TempWorld::new();
    let (mut state, _, bob) = worlds();
    command(&mut state, 2, "gamemode creative");
    command(&mut state, 2, "give @s minecraft:diamond 5");
    command(&mut state, 2, "item replace entity Bob hotbar.4 with bow");
    command(&mut state, 2, "experience add @s 71 points");
    crate::tick::run_tick(
        &mut state,
        &[PlayerInput::SelectSlot {
            connection: ConnectionId(2),
            slot: 4,
        }],
    );
    let player = &state.other_dimensions[&Dimension::Nether].players[&bob];
    let xp = player.vitals.experience;
    let selected = player.inventory.slots[4].clone();
    assert!(xp.level > 0 && xp.progress > 0.0 && xp.total == 71);
    assert!(!selected.is_empty());
    command(&mut state, 2, "spawnpoint @s 8 150 8");
    command(&mut state, 1, "execute in overworld run tp Bob 8 150 8");
    let items = Arc::clone(&state.registry.items);
    let stack = |name: &str, count| {
        let key = mc_data::Identifier::parse(format!("minecraft:{name}")).unwrap();
        mc_data::ItemStack::new(items.id_of(&key).unwrap(), count)
    };
    let player = state.players.get_mut(&bob).unwrap();
    let filler = stack("stone", 64);
    for slot in &mut player.inventory.slots[..36] {
        if slot.is_empty() {
            *slot = filler.clone();
        }
    }
    let returned = stack("apple", 7);
    let overflow = stack("dirt", 12);
    player.inventory.slots[10] = mc_data::ItemStack::EMPTY;
    player.open_menu(
        &state.registry.item_rules(),
        mc_inventory::MenuKind::CraftingTable,
        "Crafting".into(),
        &[],
    );
    let menu = player.open.as_mut().unwrap();
    let window = menu.window;
    menu.carried = returned.clone();
    menu.grid[0] = overflow.clone();
    let uuid = uuid::Uuid::from_u128(2);
    let base = crate::core::player_record_for(&state, bob, state.tick).unwrap();
    assert_eq!(base.dimension, Dimension::Overworld);
    assert_eq!(base.carried, returned);
    assert_eq!(base.grid[0], overflow);
    let commands = [
        "execute in the_nether run setblock 8 150 8 minecraft:glowstone",
        "execute in the_nether run tp Bob 8 150 8",
    ]
    .map(|text| {
        PlayerInput::ConsoleCommand(crate::command_console::ConsoleCommand::new(text.into()).0)
    });
    let (output, drains, _) = crate::tick::run_tick(&mut state, &commands);
    assert_eq!(output.tick, base.tick + 1);
    let mut changes = drains
        .iter()
        .filter(|(id, _)| *id == ConnectionId(2))
        .flat_map(|(_, queue)| queue);
    let first = changes.find(|c| {
        matches!(
            c,
            PlayerChange::MenuClosed { .. } | PlayerChange::DimensionChanged { .. }
        )
    });
    assert_eq!(first, Some(&PlayerChange::MenuClosed { window }));
    assert!(changes.any(|c| matches!(
        c,
        PlayerChange::DimensionChanged {
            dimension: Dimension::Nether,
            ..
        }
    )));
    assert_eq!(changes.next(), Some(&PlayerChange::HeldSlot { slot: 4 }));
    assert!(
        matches!(changes.next(), Some(PlayerChange::MenuContents { window: 0, cursor: None, slots, .. })
        if slots[10].as_ref() == Some(&returned) && slots[40].as_ref() == Some(&selected))
    );
    assert!(!changes.any(|c| matches!(c, PlayerChange::MenuClosed { .. })));
    let diamond = items
        .id_of(&mc_data::Identifier::parse("minecraft:diamond").unwrap())
        .unwrap();
    let glowstone = state
        .registry
        .blocks
        .block(&mc_data::Identifier::parse("minecraft:glowstone").unwrap())
        .unwrap()
        .default
        .0;
    let entries = crate::core::journal_entries_for_tick(&mut state, &output).unwrap();
    let config = import_config(&directory.0);
    let initial = crate::journal::CheckpointManifest {
        world_spawn: Some([8, 150, 8]),
        dimensions: [Dimension::Nether, Dimension::End]
            .into_iter()
            .map(|dimension| {
                (
                    dimension,
                    Box::new(crate::journal::CheckpointManifest {
                        world_spawn: Some([8, 150, 8]),
                        ..Default::default()
                    }),
                )
            })
            .collect(),
        ..Default::default()
    };
    crate::native_checkpoint::tests::write_manifest(&config, &initial).unwrap();
    let mut writer = crate::journal::JournalWriter::open_test(&directory.0, 1).unwrap();
    // The pre-transfer checkpoint still owns the real open grid and cursor.
    // Only the transfer tick can account for both the new owner and the drop.
    crate::native_checkpoint::tests::write_player(&config, &uuid.to_string(), &base, &items)
        .unwrap();
    writer.append(1, base.tick, &[]).unwrap();
    writer.append(output.tick, output.tick, &entries).unwrap();
    writer.flush().unwrap();
    let batches =
        crate::journal::read_complete_batches_after_test(&directory.0.join("journal"), 0).unwrap();
    let replay = crate::journal::replay_batches(
        Default::default(),
        &journal_for_dimension(&batches, Dimension::Nether),
    );
    let source = crate::journal::replay_batches(
        Default::default(),
        &journal_for_dimension(&batches, Dimension::Overworld),
    );
    let mut dropped = source.entities.values().filter(|e| e.item.is_some());
    let drop_image = dropped.next().unwrap();
    assert_eq!(drop_image.item.as_ref(), Some(&overflow));
    assert_eq!(drop_image.pos, base.pos);
    assert!(dropped.next().is_none());
    let drop_uuid = uuid::Uuid::parse_str(&drop_image.uuid).unwrap();
    assert!(replay.entities.values().all(|e| e.item.is_none()));
    let record = &replay.players[&uuid.to_string()];
    assert_eq!(record.dimension, Dimension::Nether);
    let mut expected = base.inventory.clone();
    expected[10] = returned.clone();
    let assert_restored = |record: &crate::journal::ReplayPlayer| {
        assert_eq!(record.inventory, expected);
        assert!(record.carried.is_empty());
        assert!(record.grid.iter().all(mc_data::ItemStack::is_empty));
        assert_eq!(record.selected, 4);
        assert_eq!(record.inventory[4], selected);
        assert_eq!(record.experience_level, xp.level);
        assert_eq!(record.experience_progress, xp.progress);
        assert_eq!(record.experience_total, xp.total);
    };
    assert_restored(record);
    assert_eq!(record.respawn_dimension, Dimension::Nether);
    assert_eq!(record.respawn, Some([8, 150, 8]));
    assert_eq!(replay.blocks[&(8, 150, 8)], glowstone);
    assert_eq!(travel::locate(&state, bob).unwrap().0, Dimension::Nether);
    drop(writer);
    drop(state);
    for restart in 0..2 {
        let reopened = crate::input_log_tests::open_world_state(&config);
        assert!(!reopened.offline_players.contains_key(&uuid));
        let nether = &reopened.other_dimensions[&Dimension::Nether];
        assert_restored(&nether.offline_players[&uuid]);
        let drops: Vec<_> = std::iter::once(&reopened)
            .chain(reopened.other_dimensions.values().map(Box::as_ref))
            .flat_map(|world| {
                world.entities.slots().filter_map(move |slot| {
                    let row = world.entities.row(slot);
                    row.item
                        .as_ref()
                        .map(|item| (world.dimension, row.uuid, item.full_stack()))
                })
            })
            .collect();
        assert_eq!(drops, [(Dimension::Overworld, drop_uuid, overflow.clone())]);
        drop(reopened);
        let core = crate::Core::open(config.clone()).unwrap();
        let mut receiver = core.subscribe();
        assert!(core.submit(PlayerInput::Join {
            permission_level: 0,
            connection: ConnectionId(9),
            uuid,
            name: "Bob".into()
        }));
        let mut joined = false;
        let mut inventory = false;
        let mut experience = false;
        let mut resident = false;
        for _ in 0..100 {
            let output = receiver.blocking_recv().unwrap();
            let child = output.in_dimension(Dimension::Nether).unwrap();
            resident |= child
                .snapshot
                .chunks
                .iter()
                .any(|chunk| chunk.pos == mc_world::ChunkPos { x: 0, z: 0 });
            for (connection, queue) in core.try_drain_outbox() {
                if connection != ConnectionId(9) {
                    continue;
                }
                for change in queue {
                    match change {
                        PlayerChange::Joined {
                            dimension,
                            selected_slot,
                            ..
                        } => {
                            assert_eq!(dimension, Dimension::Nether);
                            assert_eq!(selected_slot, 4);
                            joined = true;
                        }
                        PlayerChange::Experience {
                            level,
                            progress,
                            total,
                        } => {
                            assert_eq!((level, progress, total), (xp.level, xp.progress, xp.total));
                            experience = true;
                        }
                        PlayerChange::MenuContents {
                            window: 0, slots, ..
                        } => {
                            assert_eq!(slots[40].as_ref(), Some(&selected));
                            assert_eq!(slots[10].as_ref(), Some(&returned));
                            inventory |= slots
                                .iter()
                                .flatten()
                                .filter(|stack| stack.item_id == diamond)
                                .map(|stack| stack.count)
                                .sum::<i32>()
                                == 5;
                        }
                        _ => {}
                    }
                }
            }
            if joined && inventory && experience && resident {
                break;
            }
        }
        assert!(
            joined && inventory && experience && resident,
            "restart {restart}: join={joined}, inventory={inventory}, xp={experience}, resident={resident}"
        );
        assert!(core.checkpoint(), "all-world checkpoint");
        core.shutdown();
        let manifest = crate::native_checkpoint::tests::read_manifest(&config).unwrap();
        assert_eq!(manifest.dimensions.len(), 2);
        let record =
            crate::native_checkpoint::tests::read_player(&config, &uuid.to_string(), &items)
                .unwrap();
        assert_eq!(record.dimension, Dimension::Nether);
        assert_restored(&record);
        assert_eq!(record.respawn_dimension, Dimension::Nether);
        assert_eq!(record.respawn, Some([8, 150, 8]));
        assert_eq!(
            record
                .inventory
                .iter()
                .filter(|stack| stack.item_id == diamond)
                .map(|stack| stack.count)
                .sum::<i32>(),
            5
        );
    }
    assert!(directory.0.join("native/state.redb").is_file());
}

fn native_import_fixture(root: &std::path::Path) -> mc_data::items::ItemRegistry {
    let registry = crate::registry::CoreRegistry::load(None).unwrap();
    let config = import_config(root);
    let store = crate::native_checkpoint::tests::fixture_store(&config).unwrap();
    let mut image = store.read_checkpoint().unwrap();
    let mut manifest: crate::journal::CheckpointManifest =
        serde_json::from_slice(&image.globals["checkpoint"].payload).unwrap();
    manifest.world_spawn = Some([8, 150, 8]);
    image.globals.insert(
        "checkpoint".into(),
        crate::native_checkpoint::record(0, serde_json::to_vec(&manifest).unwrap()),
    );
    let mut entities = Vec::new();
    for (dimension, records) in [
        (Dimension::Overworld, vec![(1, 101), (2, 102)]),
        (Dimension::Nether, vec![(3, 103)]),
        (Dimension::End, vec![(4, 100)]),
    ] {
        let chunks = [(
            (0, 0),
            mc_world::anvil::EntityChunk {
                x: 0,
                z: 0,
                entities: records
                    .into_iter()
                    .map(|(uuid, wire_id)| mc_data::entity_nbt::VanillaEntity {
                        id: "minecraft:cow".into(),
                        uuid: uuid::Uuid::from_u128(uuid),
                        pos: [8.0, 150.0, 8.0],
                        health: 10.0,
                        wire_id,
                        ..Default::default()
                    })
                    .collect(),
            },
        )]
        .into_iter()
        .collect();
        entities.extend(
            crate::native_checkpoint::encode_entities(dimension, &chunks, &registry.items, 0)
                .unwrap(),
        );
    }
    store
        .commit_checkpoint(
            mc_world::native::NativeCheckpoint {
                tick: 1,
                previous_tick: image.tick,
                chunks: &[],
                entities: &entities,
                players: &[],
                globals: &{
                    manifest.tick = 1;
                    for child in manifest.dimensions.values_mut() {
                        child.tick = 1;
                    }
                    for value in image.globals.values_mut() {
                        value.captured_tick = 1;
                    }
                    image.globals.insert(
                        "checkpoint".into(),
                        crate::native_checkpoint::record(1, serde_json::to_vec(&manifest).unwrap()),
                    );
                    image.globals
                },
            },
            &registry.blocks,
            &registry.items,
        )
        .unwrap();
    (*registry.items).clone()
}

fn native_ids(
    root: &std::path::Path,
    _items: &mc_data::items::ItemRegistry,
) -> std::collections::BTreeMap<uuid::Uuid, i32> {
    crate::native_checkpoint::recover_offline(&import_config(root))
        .unwrap()
        .dimensions
        .values()
        .flat_map(|replay| &replay.entities)
        .map(|(&id, entity)| (entity.uuid.parse().unwrap(), id))
        .collect()
}

fn import_config(root: &std::path::Path) -> crate::config::CoreConfig {
    let mut config = crate::config::CoreConfig::new(root.to_owned(), 42);
    config.view_distance = 1;
    config.simulation_distance = 0;
    config.checkpoint_every_ticks = u64::MAX;
    config.journal_fsync_every_batches = 1;
    config
}

#[test]
fn native_checkpoint_warden_receives_nearby_step_after_core_open() {
    let directory = TempWorld::new();
    let items = native_import_fixture(&directory.0);
    let registry = Arc::new(crate::registry::CoreRegistry::load(None).unwrap());
    let mut floor = dimension_state(Dimension::Overworld, registry, Some(directory.0.clone()));
    floor
        .world
        .capture_dirty(&Default::default())
        .write()
        .unwrap();
    drop(floor);
    let config = import_config(&directory.0);
    let store = crate::native_checkpoint::tests::fixture_store(&config).unwrap();
    let mut image = store.read_checkpoint().unwrap();
    let warden_uuid = uuid::Uuid::from_u128(1);
    let warden = image
        .entities
        .iter_mut()
        .find(|entity| entity.identity == *warden_uuid.as_bytes())
        .unwrap();
    let Some(mc_nbt::Tag::Compound(fields)) = &mut warden.payload else {
        panic!()
    };
    for (name, value) in fields.iter_mut() {
        match name.as_str() {
            "id" => *value = mc_nbt::Tag::String("minecraft:warden".into()),
            "Pos" => {
                *value = mc_nbt::Tag::List(mc_nbt::ListTag {
                    element_type: mc_nbt::tag_type::DOUBLE,
                    elements: [12.5, 150.0, 8.5]
                        .into_iter()
                        .map(mc_nbt::Tag::Double)
                        .collect(),
                })
            }
            "Health" => *value = mc_nbt::Tag::Float(500.0),
            _ => {}
        }
    }
    fields.push(("NoAI".into(), mc_nbt::Tag::Byte(1)));
    let tick = image.tick + 1;
    let mut manifest: crate::journal::CheckpointManifest =
        serde_json::from_slice(&image.globals["checkpoint"].payload).unwrap();
    manifest.tick = tick;
    for child in manifest.dimensions.values_mut() {
        child.tick = tick;
    }
    for value in image.globals.values_mut() {
        value.captured_tick = tick;
    }
    image.globals.insert(
        "checkpoint".into(),
        crate::native_checkpoint::record(tick, serde_json::to_vec(&manifest).unwrap()),
    );
    store
        .commit_checkpoint(
            mc_world::native::NativeCheckpoint {
                tick,
                previous_tick: image.tick,
                chunks: &[],
                entities: &image.entities,
                players: &[],
                globals: &image.globals,
            },
            &crate::registry::CoreRegistry::load(None).unwrap().blocks,
            &items,
        )
        .unwrap();
    drop(store);

    let core = crate::Core::open(config).unwrap();
    let final_id = EntityId(101);
    let mut receiver = core.subscribe();
    let connection = ConnectionId(500);
    let player_uuid = uuid::Uuid::from_u128(500);
    core.submit(PlayerInput::Join {
        connection,
        uuid: player_uuid,
        name: "warden-import-probe".into(),
        permission_level: 0,
    });
    let mut player_pos = None;
    for _ in 0..8 {
        let output = receiver.blocking_recv().unwrap();
        let _ = core.try_drain_outbox();
        if let Some(player) = output
            .snapshot
            .entities
            .iter()
            .find(|entity| entity.uuid == player_uuid)
        {
            player_pos = Some(player.position);
            break;
        }
    }
    let mut position = player_pos.expect("joined player is published");
    position[0] += 0.3;
    position[1] -= 0.01;
    core.submit(PlayerInput::ConfirmTeleport {
        connection,
        teleport_id: 1,
    });
    core.submit(PlayerInput::Move {
        connection,
        position,
        yaw: 0.0,
        pitch: 0.0,
        on_ground: true,
    });
    let mut heard = false;
    for _ in 0..8 {
        let output = receiver.blocking_recv().unwrap();
        let _ = core.try_drain_outbox();
        heard |= output.changes.entity_events.iter().any(|event| {
            matches!(
                event,
                crate::boundary::EntityEvent::Status { entity, event: 61 } if *entity == final_id
            )
        });
        if heard {
            break;
        }
    }
    core.shutdown();
    assert!(
        heard,
        "imported warden with final wire ID did not hear nearby Step"
    );
}

#[test]
fn native_checkpoint_keeps_ids_stable_for_wal_only_removal_and_health_replay() {
    let directory = TempWorld::new();
    let items = native_import_fixture(&directory.0);
    let original = native_ids(&directory.0, &items);
    assert!(original.values().all(|id| *id > 0));
    let config = import_config(&directory.0);
    let core = crate::Core::open(config.clone()).unwrap();
    core.shutdown();
    let assigned = native_ids(&directory.0, &items);
    assert_eq!(assigned.len(), 4);
    assert!(assigned.values().all(|id| *id > 0));
    assert_eq!(
        assigned
            .values()
            .copied()
            .collect::<std::collections::BTreeSet<_>>()
            .len(),
        4
    );
    assert_eq!(assigned[&uuid::Uuid::from_u128(4)], 100);
    let base = crate::native_checkpoint::tests::read_manifest(&config)
        .unwrap()
        .tick;
    let removed = assigned[&uuid::Uuid::from_u128(1)];
    let modified = assigned[&uuid::Uuid::from_u128(2)];
    let mut writer = crate::journal::JournalWriter::open_test(&directory.0, 1).unwrap();
    writer
        .append(
            base + 1,
            base + 1,
            &[
                crate::journal::JournalEntry::RemoveEntity {
                    id: removed,
                    tick: base + 1,
                },
                crate::journal::JournalEntry::EntityVitals {
                    id: modified,
                    health: 5.0,
                    alive: true,
                    tick: base + 1,
                },
            ],
        )
        .unwrap();
    writer.flush().unwrap();
    drop(writer); // Crash image: durable WAL tail, no checkpoint of these changes.
    assert_eq!(
        crate::native_checkpoint::tests::read_manifest(&config)
            .unwrap()
            .tick,
        base
    );
    let core = crate::Core::open(config).unwrap();
    let mut receiver = core.subscribe();
    let output = receiver.blocking_recv().unwrap();
    let entities: Vec<_> = std::iter::once(&output)
        .chain(output.snapshot.dimensions.values())
        .flat_map(|world| &world.snapshot.entities)
        .collect();
    assert_eq!(entities.len(), 3);
    assert!(
        entities
            .iter()
            .all(|entity| entity.uuid != uuid::Uuid::from_u128(1))
    );
    assert_eq!(
        entities
            .iter()
            .map(|entity| entity.uuid)
            .collect::<std::collections::BTreeSet<_>>()
            .len(),
        3
    );
    for entity in entities {
        assert_eq!(entity.id.0, assigned[&entity.uuid]);
        if entity.uuid == uuid::Uuid::from_u128(2) {
            assert_eq!(entity.appearance.health, 5.0);
        }
    }
    core.shutdown();
}

fn join_one(state: &mut TickState) -> EntityId {
    crate::tick::run_tick(
        state,
        &[PlayerInput::Join {
            connection: ConnectionId(1),
            uuid: uuid::Uuid::from_u128(1),
            name: "Alice".into(),
            permission_level: 0,
        }],
    );
    state.connections.entity_of(ConnectionId(1)).unwrap()
}

fn block(state: &TickState, name: &str) -> u32 {
    state
        .registry
        .blocks
        .block(&mc_data::Identifier::parse(format!("minecraft:{name}")).unwrap())
        .unwrap()
        .default
        .0
}

fn held(state: &mut TickState, actor: EntityId, name: &str, count: i32) -> usize {
    let item = state
        .registry
        .items
        .id_of(&mc_data::Identifier::parse(format!("minecraft:{name}")).unwrap())
        .unwrap();
    let player = state.players.get_mut(&actor).unwrap();
    let slot = crate::tick::held_slot_index(player, mc_domain::Hand::Main);
    player.inventory.slots[slot] = mc_data::ItemStack::new(item, count);
    slot
}

fn load_spawn_area(state: &mut TickState) {
    let want = crate::world::chunks_in_radius(mc_world::ChunkPos { x: 0, z: 0 }, 1)
        .into_iter()
        .map(|position| (position, 0))
        .collect();
    state.world.ensure_blocking(&want);
}

#[test]
fn duplicate_login_kicks_the_old_session_and_hands_over_inventory_without_duplicating() {
    let (mut state, alice, bob) = worlds();
    command(&mut state, 1, "give @a minecraft:diamond 3");
    let before = state.players[&alice].inventory.slots.clone();
    let alice_pos = state.entities.pos(state.entities.slot_of(alice).unwrap());
    let nether = &state.other_dimensions[&Dimension::Nether];
    let nether_before = nether.players[&bob].inventory.slots.clone();
    let bob_pos = nether.entities.pos(nether.entities.slot_of(bob).unwrap());
    let (_, drains, _) = crate::tick::run_tick(
        &mut state,
        &[
            PlayerInput::ProfileLogin {
                connection: ConnectionId(3),
                uuid: uuid::Uuid::from_u128(1),
            },
            PlayerInput::Join {
                connection: ConnectionId(3),
                uuid: uuid::Uuid::from_u128(1),
                name: "Alice".into(),
                permission_level: 0,
            },
            PlayerInput::ProfileLogin {
                connection: ConnectionId(4),
                uuid: uuid::Uuid::from_u128(2),
            },
            PlayerInput::Join {
                connection: ConnectionId(4),
                uuid: uuid::Uuid::from_u128(2),
                name: "Bob".into(),
                permission_level: 0,
            },
            PlayerInput::ProfileLogin {
                connection: ConnectionId(5),
                uuid: uuid::Uuid::from_u128(5),
            },
            PlayerInput::Join {
                connection: ConnectionId(5),
                uuid: uuid::Uuid::from_u128(5),
                name: "Fresh".into(),
                permission_level: 0,
            },
            PlayerInput::ProfileLogin {
                connection: ConnectionId(6),
                uuid: uuid::Uuid::from_u128(5),
            },
            PlayerInput::Join {
                connection: ConnectionId(6),
                uuid: uuid::Uuid::from_u128(5),
                name: "Fresh".into(),
                permission_level: 0,
            },
        ],
    );
    let worlds =
        || std::iter::once(&state).chain(state.other_dimensions.values().map(|world| &**world));
    // The newer login wins: each older session gets vanilla's duplicate-login kick.
    for connection in [1, 2, 5].map(ConnectionId) {
        assert!(drains.iter().filter(|(id, _)| *id == connection).flat_map(|(_, queue)| queue)
            .any(|change| matches!(change, PlayerChange::Disconnect { reason, .. } if reason == "You logged in from another location")));
        assert!(!worlds().any(|world| world.connections.entity_of(connection).is_some()));
    }
    for connection in [3, 4, 6].map(ConnectionId) {
        assert!(worlds().any(|world| world.connections.entity_of(connection).is_some()));
    }
    for entity in [alice, bob] {
        assert!(!worlds().any(|world| world.entities.slot_of_any(entity).is_some()));
    }
    let new_alice = state.connections.entity_of(ConnectionId(3)).unwrap();
    assert_eq!(state.players[&new_alice].inventory.slots, before);
    assert_eq!(
        state
            .entities
            .pos(state.entities.slot_of(new_alice).unwrap()),
        alice_pos
    );
    let nether = &state.other_dimensions[&Dimension::Nether];
    let new_bob = nether.connections.entity_of(ConnectionId(4)).unwrap();
    assert_eq!(nether.players[&new_bob].inventory.slots, nether_before);
    assert_eq!(
        nether
            .entities
            .pos(nether.entities.slot_of(new_bob).unwrap()),
        bob_pos
    );
    // No second copy waits offline for a later join.
    for uuid in [1, 2, 5].map(uuid::Uuid::from_u128) {
        assert!(!worlds().any(|world| world.offline_players.contains_key(&uuid)));
    }
    assert_eq!(state.dimension_globals.roster.len(), 3);
    let uuids: Vec<_> = std::iter::once(&state)
        .chain(state.other_dimensions.values().map(|world| &**world))
        .flat_map(|world| {
            world
                .connections
                .all_connections()
                .map(|connection| world.connections.uuid_of(connection).unwrap())
        })
        .collect();
    assert_eq!(
        uuids.len(),
        uuids
            .iter()
            .collect::<std::collections::BTreeSet<_>>()
            .len()
    );
}

#[test]
fn wrong_dimension_beds_and_anchors_explode_without_source_loot() {
    let registry = Arc::new(crate::registry::CoreRegistry::load(None).unwrap());
    for (dimension, name) in [
        (Dimension::Nether, "red_bed"),
        (Dimension::End, "red_bed"),
        (Dimension::Overworld, "respawn_anchor"),
        (Dimension::End, "respawn_anchor"),
    ] {
        let mut state = dimension_state(dimension, Arc::clone(&registry), None);
        let actor = join_one(&mut state);
        let slot = state.entities.slot_of(actor).unwrap();
        state.entities.set_pos(slot, [8.5, 150.0, 8.5]);
        state.entities.row_mut(slot).protected_until = 0;
        let position = crate::boundary::BlockPos { x: 8, y: 150, z: 8 };
        let mut source = block(&state, name);
        if name == "respawn_anchor" {
            source = rules::anchor_state(&state, source, 1).unwrap();
        }
        state.world.set_block(8, 150, 8, source);
        let other = if name == "red_bed" {
            let (other, _) =
                mc_placement::other_half(&state.registry.blocks, position, source).unwrap();
            state.world.set_block(other.x, other.y, other.z, source);
            Some(other)
        } else {
            None
        };
        let mut intents = Vec::new();
        assert!(rules::use_block(
            &mut state,
            actor,
            position,
            mc_domain::Hand::Main,
            &mut intents
        ));
        state.merge(&mut intents);
        state.commit_merge_effects();
        assert_eq!(
            state.world.block_at(8, 150, 8),
            Some(state.registry.states.air)
        );
        if let Some(other) = other {
            assert_eq!(
                state.world.block_at(other.x, other.y, other.z),
                Some(state.registry.states.air)
            );
        }
        assert!(state.entities.row(slot).health < 20.0);
        let source_item = registry
            .items
            .id_of(&mc_data::Identifier::parse(format!("minecraft:{name}")).unwrap())
            .unwrap();
        assert!(!state.entities.slots().any(|slot| {
            state
                .entities
                .row(slot)
                .item
                .as_ref()
                .is_some_and(|item| item.item_id == source_item)
        }));
    }
}

#[test]
fn simultaneous_anchor_charges_claim_one_glowstone_once() {
    let registry = Arc::new(crate::registry::CoreRegistry::load(None).unwrap());
    let mut state = dimension_state(Dimension::Nether, registry, None);
    let first = join_one(&mut state);
    crate::tick::run_tick(
        &mut state,
        &[PlayerInput::Join {
            connection: ConnectionId(2),
            uuid: uuid::Uuid::from_u128(2),
            name: "Bob".into(),
            permission_level: 0,
        }],
    );
    let second = state.connections.entity_of(ConnectionId(2)).unwrap();
    let first_slot = held(&mut state, first, "glowstone", 2);
    let second_slot = held(&mut state, second, "glowstone", 2);
    let anchor = block(&state, "respawn_anchor");
    let position = crate::boundary::BlockPos { x: 8, y: 150, z: 8 };
    state.world.set_block(8, 150, 8, anchor);
    let input = |connection| PlayerInput::UseItemOn {
        connection: ConnectionId(connection),
        hand: mc_domain::Hand::Main,
        position,
        face: 1,
        cursor: [0.5; 3],
        sequence: 1,
    };
    for (actor, position) in [(first, [7.5, 150.0, 8.5]), (second, [9.5, 150.0, 8.5])] {
        state
            .entities
            .set_pos(state.entities.slot_of(actor).unwrap(), position);
    }
    crate::tick::run_tick(&mut state, &[input(1), input(2)]);
    assert_eq!(
        rules::anchor_charge(&state, state.world.block_at(8, 150, 8).unwrap()),
        Some(1)
    );
    assert_eq!(
        state.players[&first].inventory.slots[first_slot].count
            + state.players[&second].inventory.slots[second_slot].count,
        3
    );
    let full = rules::anchor_state(&state, anchor, 4).unwrap();
    state.world.set_block(8, 150, 8, full);
    let counts = [
        state.players[&first].inventory.slots[first_slot].count,
        state.players[&second].inventory.slots[second_slot].count,
    ];
    crate::tick::run_tick(&mut state, &[input(1)]);
    assert_eq!(
        counts[0],
        state.players[&first].inventory.slots[first_slot].count
    );
    assert_eq!(
        rules::anchor_charge(&state, state.world.block_at(8, 150, 8).unwrap()),
        Some(4)
    );
    assert_eq!(state.players[&first].respawn_point, Some([8, 150, 8]));
    assert_eq!(state.players[&first].respawn_dimension, Dimension::Nether);
}

#[test]
fn anchor_offhand_glowstone_charges_instead_of_exploding() {
    let registry = Arc::new(crate::registry::CoreRegistry::load(None).unwrap());
    for dimension in [Dimension::Overworld, Dimension::Nether, Dimension::End] {
        let mut state = dimension_state(dimension, Arc::clone(&registry), None);
        let actor = join_one(&mut state);
        let main = held(&mut state, actor, "stick", 1);
        let glowstone = state
            .registry
            .items
            .id_of(&mc_data::Identifier::parse("minecraft:glowstone").unwrap())
            .unwrap();
        let player = state.players.get_mut(&actor).unwrap();
        let off = crate::tick::held_slot_index(player, mc_domain::Hand::Off);
        player.inventory.slots[off] = mc_data::ItemStack::new(glowstone, 2);
        let anchor = rules::anchor_state(&state, block(&state, "respawn_anchor"), 1).unwrap();
        state.world.set_block(8, 150, 8, anchor);
        let slot = state.entities.slot_of(actor).unwrap();
        state.entities.set_pos(slot, [7.5, 150.0, 8.5]);
        crate::tick::run_tick(
            &mut state,
            &[PlayerInput::UseItemOn {
                connection: ConnectionId(1),
                hand: mc_domain::Hand::Main,
                position: crate::boundary::BlockPos { x: 8, y: 150, z: 8 },
                face: 1,
                cursor: [0.5; 3],
                sequence: 1,
            }],
        );
        assert_eq!(
            rules::anchor_charge(&state, state.world.block_at(8, 150, 8).unwrap()),
            Some(2)
        );
        assert_eq!(state.players[&actor].inventory.slots[off].count, 1);
        assert_eq!(state.players[&actor].inventory.slots[main].count, 1);
        assert_eq!(state.players[&actor].respawn_point, None);
    }
}

#[test]
fn anchor_respawn_can_stand_on_top_when_surrounded() {
    let (mut state, _, bob) = worlds();
    let nether = state.other_dimensions.get_mut(&Dimension::Nether).unwrap();
    load_spawn_area(nether);
    let anchor = rules::anchor_state(nether, block(nether, "respawn_anchor"), 2).unwrap();
    let stone = nether.registry.states.stone;
    let air = nether.registry.states.air;
    for x in 7..=9 {
        for z in 7..=9 {
            for y in 149..=153 {
                nether
                    .world
                    .set_block(x, y, z, if x == 8 && z == 8 { air } else { stone });
            }
        }
    }
    nether.world.set_block(8, 150, 8, anchor);
    let player = nether.players.get_mut(&bob).unwrap();
    player.respawn_point = Some([8, 150, 8]);
    player.respawn_dimension = Dimension::Nether;
    player.respawn_forced = false;
    command(&mut state, 2, "kill");
    let nether = state.other_dimensions.get_mut(&Dimension::Nether).unwrap();
    let mut changes = crate::boundary::ChangeSet::default();
    assert!(crate::tick::respawn_player(
        nether,
        ConnectionId(2),
        &mut changes
    ));
    let slot = nether.entities.slot_of(bob).unwrap();
    assert_eq!(nether.entities.pos(slot), [8.5, 151.0, 8.5]);
    assert_eq!(
        rules::anchor_charge(nether, nether.world.block_at(8, 150, 8).unwrap()),
        Some(1)
    );
}

#[test]
fn anchor_respawn_uses_carpet_collision_height() {
    let (mut state, _, bob) = worlds();
    let nether = state.other_dimensions.get_mut(&Dimension::Nether).unwrap();
    load_spawn_area(nether);
    let anchor = rules::anchor_state(nether, block(nether, "respawn_anchor"), 2).unwrap();
    let stone = nether.registry.states.stone;
    let carpet = block(nether, "white_carpet");
    for x in 7..=9 {
        for z in 7..=9 {
            nether.world.set_block(x, 149, z, stone);
            nether.world.set_block(x, 150, z, carpet);
            nether
                .world
                .set_block(x, 151, z, nether.registry.states.air);
            nether.world.set_block(x, 152, z, stone);
        }
    }
    nether.world.set_block(8, 150, 8, anchor);
    let player = nether.players.get_mut(&bob).unwrap();
    player.respawn_point = Some([8, 150, 8]);
    player.respawn_dimension = Dimension::Nether;
    player.respawn_forced = false;
    command(&mut state, 2, "kill");
    let nether = state.other_dimensions.get_mut(&Dimension::Nether).unwrap();
    let mut changes = crate::boundary::ChangeSet::default();
    assert!(crate::tick::respawn_player(
        nether,
        ConnectionId(2),
        &mut changes
    ));
    let at = nether.entities.pos(nether.entities.slot_of(bob).unwrap());
    assert_eq!(at[1], 150.0625, "{at:?}");
    assert_eq!(
        rules::anchor_charge(nether, nether.world.block_at(8, 150, 8).unwrap()),
        Some(1)
    );
}

#[test]
fn anchor_respawn_waits_for_loaded_area_and_consumes_one_charge() {
    let (mut state, _, bob) = worlds();
    let nether = state.other_dimensions.get_mut(&Dimension::Nether).unwrap();
    let anchor = rules::anchor_state(nether, block(nether, "respawn_anchor"), 2).unwrap();
    nether.world.set_block(8, 150, 8, anchor);
    let player = nether.players.get_mut(&bob).unwrap();
    player.respawn_point = Some([8, 150, 8]);
    player.respawn_dimension = Dimension::Nether;
    player.respawn_forced = false;
    command(&mut state, 2, "kill");
    let nether = state.other_dimensions.get_mut(&Dimension::Nether).unwrap();
    let dead_incarnation = nether
        .entities
        .views()
        .get(bob)
        .unwrap()
        .appearance
        .respawn_count;
    let mut changes = crate::boundary::ChangeSet::default();
    assert!(!crate::tick::respawn_player(
        nether,
        ConnectionId(2),
        &mut changes
    ));
    assert_eq!(
        rules::anchor_charge(nether, nether.world.block_at(8, 150, 8).unwrap()),
        Some(2)
    );
    load_spawn_area(nether);
    assert!(crate::tick::respawn_player(
        nether,
        ConnectionId(2),
        &mut changes
    ));
    assert_eq!(
        rules::anchor_charge(nether, nether.world.block_at(8, 150, 8).unwrap()),
        Some(1)
    );
    assert!(crate::tick::respawn_player(
        nether,
        ConnectionId(2),
        &mut changes
    ));
    assert_eq!(
        rules::anchor_charge(nether, nether.world.block_at(8, 150, 8).unwrap()),
        Some(1)
    );
    let slot = nether.entities.slot_of(bob).unwrap();
    let views = nether.entities.views();
    let respawned = views.get(bob).unwrap();
    assert_eq!(respawned.appearance.respawn_count, dead_incarnation + 1);
    assert_eq!(respawned.appearance.health, 20.0);
    assert_eq!(nether.entities.pos(slot), [9.5, 150.0, 8.5]);
    assert!(
        changes
            .blocks
            .iter()
            .any(|change| change.position == crate::boundary::BlockPos { x: 8, y: 150, z: 8 })
    );
    // A depleted/destroyed personal anchor returns through the same native
    // publication boundary to the Overworld, never an unsafe Nether fallback.
    nether
        .world
        .set_block(8, 150, 8, nether.registry.states.air);
    load_spawn_area(&mut state);
    command(&mut state, 2, "kill");
    crate::tick::run_tick(
        &mut state,
        &[PlayerInput::Respawn {
            connection: ConnectionId(2),
        }],
    );
    assert_eq!(travel::locate(&state, bob).unwrap().0, Dimension::Overworld);
    assert_eq!(state.players[&bob].respawn_point, None);
}

/// A respawn into another dimension spends the anchor charge at the
/// coordinator boundary. The published Nether projection carries that block
/// change, so its chunk image and revision must carry the spent charge too.
#[test]
fn cross_dimension_anchor_respawn_publishes_the_spent_charge_in_its_chunk_image() {
    let (mut state, alice, _) = worlds();
    let nether = state.other_dimensions.get_mut(&Dimension::Nether).unwrap();
    load_spawn_area(nether);
    nether.tickets.insert(
        "anchor-respawn".into(),
        (mc_world::ChunkPos { x: 0, z: 0 }, 1),
    );
    let anchor = block(nether, "respawn_anchor");
    let charged = rules::anchor_state(nether, anchor, 2).unwrap();
    let spent = rules::anchor_state(nether, anchor, 1).unwrap();
    nether.world.set_block(4, 150, 4, charged);
    nether.world.fold_overlay();
    let player = state.players.get_mut(&alice).unwrap();
    player.respawn_point = Some([4, 150, 4]);
    player.respawn_dimension = Dimension::Nether;
    player.respawn_forced = false;
    let (killed, _) = command(&mut state, 1, "kill");
    let image = |output: &crate::boundary::TickOutput| {
        let chunk = output.snapshot.dimensions[&Dimension::Nether]
            .snapshot
            .chunks
            .iter()
            .find(|chunk| (chunk.pos.x, chunk.pos.z) == (0, 0))
            .unwrap();
        (chunk.revision, chunk.chunk.get_block(4, 150, 4))
    };
    let (before, _) = image(&killed);
    let (respawned, _, _) = crate::tick::run_tick(
        &mut state,
        &[PlayerInput::Respawn {
            connection: ConnectionId(1),
        }],
    );
    assert_eq!(travel::locate(&state, alice).unwrap().0, Dimension::Nether);
    let anchor_at = crate::boundary::BlockPos { x: 4, y: 150, z: 4 };
    assert!(
        respawned.snapshot.dimensions[&Dimension::Nether]
            .changes
            .blocks
            .iter()
            .any(|change| change.position == anchor_at && change.state == spent),
        "the coordinator respawn spends the charge in this tick"
    );
    let (revision, published) = image(&respawned);
    assert_eq!(published, Some(mc_world::BlockStateId(spent)));
    assert_ne!(
        revision, before,
        "the spent charge moves the chunk revision"
    );
}

#[test]
fn nether_bucket_water_evaporates_but_cauldron_retains_it() {
    let registry = Arc::new(crate::registry::CoreRegistry::load(None).unwrap());
    let mut state = dimension_state(Dimension::Nether, registry, None);
    let actor = join_one(&mut state);
    let actor_slot = state.entities.slot_of(actor).unwrap();
    state.entities.set_pos(actor_slot, [8.5, 150.0, 8.5]);
    state
        .world
        .set_block(8, 149, 8, state.registry.states.stone);
    for paired in [true, false] {
        let inventory_slot = held(&mut state, actor, "water_bucket", 1);
        if paired {
            let full = state.players[&actor].inventory.slots[inventory_slot].clone();
            crate::tick::run_tick(
                &mut state,
                &[PlayerInput::UseItemOn {
                    connection: ConnectionId(1),
                    hand: mc_domain::Hand::Main,
                    position: crate::boundary::BlockPos { x: 8, y: 149, z: 8 },
                    face: 1,
                    cursor: [0.5; 3],
                    sequence: 1,
                }],
            );
            assert_eq!(state.players[&actor].inventory.slots[inventory_slot], full);
        }
        crate::tick::run_tick(
            &mut state,
            &[PlayerInput::UseItem {
                connection: ConnectionId(1),
                hand: mc_domain::Hand::Main,
                yaw: 0.0,
                pitch: 90.0,
                sequence: if paired { 2 } else { 3 },
            }],
        );
        assert_eq!(
            state.world.block_at(8, 150, 8),
            Some(state.registry.states.air)
        );
        let stack = &state.players[&actor].inventory.slots[inventory_slot];
        assert_eq!(
            state.registry.items.name_of(stack.item_id).unwrap().path(),
            "bucket"
        );
        assert_eq!(stack.count, 1);
    }
    let inventory_slot = held(&mut state, actor, "water_bucket", 1);
    let cauldron = block(&state, "cauldron");
    state.world.set_block(9, 150, 8, cauldron);
    crate::tick::run_tick(
        &mut state,
        &[PlayerInput::UseItemOn {
            connection: ConnectionId(1),
            hand: mc_domain::Hand::Main,
            position: crate::boundary::BlockPos { x: 9, y: 150, z: 8 },
            face: 1,
            cursor: [0.5; 3],
            sequence: 4,
        }],
    );
    let current = state
        .registry
        .blocks
        .by_id(mc_world::BlockStateId(
            state.world.block_at(9, 150, 8).unwrap(),
        ))
        .unwrap();
    assert_eq!(current.block.id.path(), "water_cauldron");
    assert!(
        current
            .properties
            .iter()
            .any(|(key, value)| key == "level" && value == "3")
    );
    assert_eq!(
        state
            .registry
            .items
            .name_of(state.players[&actor].inventory.slots[inventory_slot].item_id)
            .unwrap()
            .path(),
        "bucket"
    );
}

#[test]
fn native_dimension_spawn_tables_and_census_are_local() {
    let (mut state, _, _) = worlds();
    for dimension in [Dimension::Nether, Dimension::End] {
        let world = state.other_dimensions.get_mut(&dimension).unwrap();
        let biome = world.world.biome_at(8, 64, 8).unwrap();
        match dimension {
            Dimension::Nether => assert!(matches!(
                biome.as_str(),
                "minecraft:nether_wastes"
                    | "minecraft:soul_sand_valley"
                    | "minecraft:crimson_forest"
                    | "minecraft:warped_forest"
                    | "minecraft:basalt_deltas"
            )),
            Dimension::End => assert_eq!(biome.as_str(), "minecraft:the_end"),
            Dimension::Overworld => unreachable!(),
        }
        let entries = world.registry.biome_spawns.exact_entries(biome, "monster");
        let selected = crate::natural_spawn::choose_spawn(&world.registry, entries, 0).unwrap();
        let id = world
            .registry
            .entity_types
            .id_of(&selected.entity_type)
            .unwrap();
        let blueprint = world.registry.blueprint(id).unwrap();
        assert!(entries.iter().all(|entry| {
            world
                .registry
                .entity_types
                .id_of(&entry.entity_type)
                .is_some()
        }));
        world.spawn_mob(id, [8.5, 64.0, 8.5], blueprint.params.max_health);
        assert_eq!(
            crate::natural_spawn::census(world, &[[8.5, 64.0, 8.5]])[0],
            1
        );
    }
    assert_eq!(
        crate::natural_spawn::census(&mut state, &[[8.5, 150.0, 8.5]])[0],
        0
    );
}

struct SpawnBiome {
    biome: mc_data::Identifier,
    dimension: Dimension,
    air: mc_world::BlockStateId,
    floor: mc_world::BlockStateId,
}

impl mc_world::ChunkGenerator for SpawnBiome {
    fn generate(&self, position: mc_world::ChunkPos) -> mc_world::Chunk {
        let mut chunk = mc_world::Chunk::empty_with_geometry(
            position,
            self.air,
            self.biome.clone(),
            self.dimension.geometry(),
        );
        for x in 0..16 {
            for z in 0..16 {
                chunk.set_block(x, 100, z, self.floor);
            }
        }
        chunk
    }
}

fn spawn_biome_state(
    registry: Arc<crate::registry::CoreRegistry>,
    biome: &str,
    dimension: Dimension,
) -> TickState {
    let generator = Arc::new(SpawnBiome {
        biome: mc_data::Identifier::parse(format!("minecraft:{biome}")).unwrap(),
        dimension,
        air: mc_world::BlockStateId(registry.states.air),
        floor: mc_world::BlockStateId(registry.states.stone),
    });
    let world = crate::world::ChunkWorld::in_dimension(
        42,
        dimension,
        generator,
        &registry,
        mc_world::BlockStateId(registry.states.air),
        [0, 101, 0],
    );
    let mut state = TickState::new(registry, world, 0, 4096);
    state.dimension = dimension;
    let want = crate::world::chunks_in_radius(mc_world::ChunkPos { x: 0, z: 0 }, 4)
        .into_iter()
        .map(|position| (position, 0))
        .collect();
    state.world.ensure_blocking(&want);
    state
}

#[test]
fn every_embedded_nether_and_end_biome_spawns_its_characteristic_mob() {
    let registry = Arc::new(crate::registry::CoreRegistry::load(None).unwrap());
    for (biome, characteristic, dimension) in [
        (
            "nether_wastes",
            "minecraft:zombified_piglin",
            Dimension::Nether,
        ),
        ("soul_sand_valley", "minecraft:skeleton", Dimension::Nether),
        ("crimson_forest", "minecraft:hoglin", Dimension::Nether),
        ("warped_forest", "minecraft:enderman", Dimension::Nether),
        ("basalt_deltas", "minecraft:magma_cube", Dimension::Nether),
        ("the_end", "minecraft:enderman", Dimension::End),
        ("end_highlands", "minecraft:enderman", Dimension::End),
        ("end_midlands", "minecraft:enderman", Dimension::End),
        ("small_end_islands", "minecraft:enderman", Dimension::End),
        ("end_barrens", "minecraft:enderman", Dimension::End),
    ] {
        let mut state = spawn_biome_state(Arc::clone(&registry), biome, dimension);
        let observer = [0.5, 101.0, 0.5];
        crate::natural_spawn::census(&mut state, &[observer]);
        let mut found = false;
        for seed in 0..64 {
            let mut changes = crate::boundary::ChangeSet::default();
            crate::natural_spawn::spawn_group(
                &mut state,
                &[observer],
                observer,
                mc_data::entity_types::MobCategory::Monster,
                1,
                &mut crate::natural_spawn::Rng(seed),
                &mut changes,
            );
            found |= changes.entities_spawned.iter().any(|id| {
                let slot = state.entities.slot_of(*id).unwrap();
                let crate::entities::EntityKind::Mob { type_id } = state.entities.body(slot).kind
                else {
                    return false;
                };
                state.registry.blueprint(type_id).unwrap().name == characteristic
            });
            if found {
                break;
            }
        }
        assert!(
            found,
            "{biome} must physically admit {characteristic} through the native pack path"
        );
        // Local cap admission uses only this world's census, not any other
        // world's same-coordinate population.
        for _ in 0..70 {
            state.spawn_mob(registry.zombie_type_id, [0.5, 101.0, 0.5], 20.0);
        }
        crate::natural_spawn::census(&mut state, &[observer]);
        assert_eq!(
            crate::natural_spawn::spawn_group(
                &mut state,
                &[observer],
                observer,
                mc_data::entity_types::MobCategory::Monster,
                70,
                &mut crate::natural_spawn::Rng(0),
                &mut crate::boundary::ChangeSet::default()
            ),
            0
        );
    }
}

#[test]
fn warped_forest_spawn_energy_is_local_and_rebuilt_without_stale_charges() {
    let registry = Arc::new(crate::registry::CoreRegistry::load(None).unwrap());
    let mut state = spawn_biome_state(registry, "warped_forest", Dimension::Nether);
    let name = "minecraft:enderman";
    let id = state
        .registry
        .entity_types
        .id_of(&mc_data::Identifier::parse(name).unwrap())
        .unwrap();
    let entity = state.spawn_mob(id, [30.5, 101.0, 0.5], 40.0);
    crate::natural_spawn::census(&mut state, &[]);
    assert!(!spawning::admitted(&state, name, [32.5, 101.0, 0.5]));
    assert!(spawning::admitted(&state, name, [62.5, 101.0, 0.5]));
    state
        .entities
        .remove(state.entities.slot_of(entity).unwrap());
    crate::natural_spawn::census(&mut state, &[]);
    assert!(spawning::admitted(&state, name, [30.5, 101.0, 0.5]));
}

#[test]
fn native_checkpoint_preserves_chunks_and_entities_in_all_dimensions() {
    let directory = TempWorld::new();
    let items = native_import_fixture(&directory.0);
    let registry = Arc::new(crate::registry::CoreRegistry::load(None).unwrap());
    let marker = registry
        .blocks
        .block(&mc_data::Identifier::parse("minecraft:diamond_block").unwrap())
        .unwrap()
        .default;
    for dimension in Dimension::ALL {
        let mut state =
            dimension_state(dimension, Arc::clone(&registry), Some(directory.0.clone()));
        state.world.set_block(8, 150, 8, marker.0);
        state.world.fold_overlay();
        state
            .world
            .capture_dirty(&Default::default())
            .write()
            .unwrap();
    }
    let core = crate::Core::open(import_config(&directory.0)).unwrap();
    let mut receiver = core.subscribe();
    let output = receiver.blocking_recv().unwrap();
    assert_eq!(
        std::iter::once(&output)
            .chain(output.snapshot.dimensions.values())
            .map(|world| world.snapshot.entities.len())
            .sum::<usize>(),
        4
    );
    core.submit(PlayerInput::Join {
        connection: ConnectionId(262),
        uuid: uuid::Uuid::from_u128(262),
        name: "LayoutProbe".into(),
        permission_level: 0,
    });
    let mut output = output;
    for _ in 0..20 {
        output = receiver.blocking_recv().unwrap();
        core.try_drain_outbox();
        if output
            .snapshot
            .chunks
            .iter()
            .any(|chunk| chunk.pos == mc_world::ChunkPos { x: 0, z: 0 })
        {
            break;
        }
    }
    let chunk = output
        .snapshot
        .chunks
        .iter()
        .find(|chunk| chunk.pos == mc_world::ChunkPos { x: 0, z: 0 })
        .unwrap();
    assert_eq!(
        chunk.chunk.get_block(8, 150, 8),
        Some(marker),
        "imported chunk must not be regenerated"
    );
    assert!(core.checkpoint());
    core.shutdown();
    for dimension in Dimension::ALL {
        let state = dimension_state(dimension, Arc::clone(&registry), Some(directory.0.clone()));
        assert_eq!(state.world.block_at(8, 150, 8), Some(marker.0));
    }
    assert_eq!(native_ids(&directory.0, &items).len(), 4);
    for legacy in ["region", "entities", "DIM-1", "DIM1"] {
        assert!(!directory.0.join(legacy).exists());
    }
}

#[test]
fn legacy_only_dimension_layout_is_rejected_without_creating_modern_world() {
    for legacy in ["region", "DIM-1", "DIM1"] {
        let directory = TempWorld::new();
        std::fs::create_dir_all(directory.0.join(legacy)).unwrap();
        let error = crate::Core::open(import_config(&directory.0))
            .unwrap_err()
            .to_string();
        assert!(error.contains("krasnokamen world import-anvil"), "{error}");
        assert!(!directory.0.join("dimensions").exists());
        assert!(!directory.0.join("CHECKPOINT-MANIFEST.json").exists());
    }
}

#[test]
fn summon_uuid_preflight_covers_other_worlds_offline_players_and_same_tick_claims() {
    let (mut state, alice, bob) = worlds();
    let alice_slot = state.entities.slot_of(alice).unwrap();
    let alice_uuid = state.entities.row(alice_slot).uuid;
    let cow = state.spawn_mob(state.registry.cow_type_id, [8.0, 150.0, 8.0], 10.0);
    let cow_uuid = state
        .entities
        .row(state.entities.slot_of(cow).unwrap())
        .uuid;
    for (connection, uuid) in [(2, alice_uuid), (2, cow_uuid), (1, cow_uuid)] {
        command(
            &mut state,
            connection,
            &format!("summon cow 8 150 8 {{UUID:\"{uuid}\"}}"),
        );
        assert!(
            state.other_dimensions[&Dimension::Nether]
                .entities
                .slot_of_uuid(uuid)
                .is_none()
        );
    }
    let bob_uuid = state.other_dimensions[&Dimension::Nether]
        .entities
        .row(
            state.other_dimensions[&Dimension::Nether]
                .entities
                .slot_of(bob)
                .unwrap(),
        )
        .uuid;
    crate::tick::run_tick(
        &mut state,
        &[PlayerInput::Leave {
            connection: ConnectionId(2),
        }],
    );
    assert!(
        state.other_dimensions[&Dimension::Nether]
            .offline_players
            .contains_key(&bob_uuid)
    );
    command(
        &mut state,
        1,
        &format!("summon cow 8 150 8 {{UUID:\"{bob_uuid}\"}}"),
    );
    assert!(state.entities.slot_of_uuid(bob_uuid).is_none());
    crate::tick::run_tick(
        &mut state,
        &[PlayerInput::Join {
            connection: ConnectionId(2),
            uuid: bob_uuid,
            name: "Bob".into(),
            permission_level: 0,
        }],
    );
    assert!(
        state.other_dimensions[&Dimension::Nether]
            .connections
            .entity_of(ConnectionId(2))
            .is_some()
    );
    let fresh = uuid::Uuid::from_u128(0x123456789);
    let authored = format!("summon cow 8 150 8 {{UUID:\"{fresh}\"}}");
    crate::tick::run_tick(
        &mut state,
        &[
            PlayerInput::Command {
                connection: ConnectionId(1),
                command: authored.clone(),
                permission_level: 2,
            },
            PlayerInput::Command {
                connection: ConnectionId(2),
                command: authored,
                permission_level: 2,
            },
        ],
    );
    assert!(state.entities.slot_of_uuid(fresh).is_some());
    assert!(
        state.other_dimensions[&Dimension::Nether]
            .entities
            .slot_of_uuid(fresh)
            .is_none()
    );
    validate_identity(&mut state).unwrap();
}

fn open_diamond_chest(state: &mut TickState, connection: u64) -> PlayerInput {
    let entity = state
        .connections
        .entity_of(ConnectionId(connection))
        .unwrap();
    let slot = state.entities.slot_of(entity).unwrap();
    state.entities.set_pos(slot, [8.5, 150.0, 8.5]);
    let chest = state
        .registry
        .blocks
        .block(&mc_data::Identifier::parse("minecraft:chest").unwrap())
        .unwrap()
        .default
        .0;
    state.world.set_block(10, 150, 8, chest);
    state.world.fold_overlay();
    let mut slots = vec![mc_data::ItemStack::EMPTY; 27];
    slots[0] = mc_data::ItemStack::new(diamond_id(state), 5);
    state.block_entities.insert(
        (10, 150, 8),
        crate::tick::BlockEntityState {
            slots,
            furnace: None,
        },
    );
    crate::tick::run_tick(
        state,
        &[PlayerInput::UseItemOn {
            connection: ConnectionId(connection),
            hand: mc_domain::Hand::Main,
            position: crate::boundary::BlockPos {
                x: 10,
                y: 150,
                z: 8,
            },
            face: 1,
            cursor: [0.5; 3],
            sequence: 1,
        }],
    );
    let menu = state.players[&entity].open.as_ref().expect("chest menu");
    PlayerInput::ContainerClick {
        connection: ConnectionId(connection),
        window: menu.window,
        state_id: menu.state_id,
        slot: 0,
        button: 0,
        mode: mc_inventory::ClickMode::QuickMove,
    }
}

fn diamond_id(state: &TickState) -> u32 {
    state
        .registry
        .items
        .id_of(&mc_data::Identifier::parse("minecraft:diamond").unwrap())
        .unwrap()
}

/// Diamonds held, carried on the cursor, or lying on the ground.
fn diamonds(state: &TickState, player: EntityId) -> i32 {
    let diamond = diamond_id(state);
    let player = &state.players[&player];
    let held: i32 = player
        .inventory
        .slots
        .iter()
        .chain(player.open.as_ref().map(|menu| &menu.carried))
        .filter(|stack| stack.item_id == diamond)
        .map(|stack| stack.count)
        .sum();
    let ground: i32 = state
        .entities
        .slots()
        .filter(|slot| state.entities.body(*slot).alive)
        .filter_map(|slot| state.entities.row(slot).item.as_ref())
        .filter(|item| item.item_id == diamond)
        .map(|item| item.count)
        .sum();
    held + ground
}

#[test]
fn shared_destroy_command_settles_open_chest_before_the_next_click() {
    let (mut state, alice, _) = worlds();
    let click = open_diamond_chest(&mut state, 1);
    command(&mut state, 1, "setblock 10 150 8 air destroy");
    assert!(
        !state.open_containers.contains(&alice),
        "the viewer closes with the command"
    );
    assert!(state.merge_command_broken.is_empty());
    assert!(state.merge_container_contents.is_empty());
    assert!(state.merge_closed_viewers.is_empty());
    assert!(!state.block_entities.contains_key(&(10, 150, 8)));
    crate::tick::run_tick(&mut state, &[click]);
    assert_eq!(diamonds(&state, alice), 5);
}

#[test]
fn destroyed_open_chest_rejects_extract_and_insert_clicks() {
    for insert in [false, true] {
        let (mut state, alice, _) = worlds();
        let mut click = open_diamond_chest(&mut state, 1);
        if insert {
            state.block_entities.get_mut(&(10, 150, 8)).unwrap().slots[0] =
                mc_data::ItemStack::EMPTY;
            let diamond = diamond_id(&state);
            state.players.get_mut(&alice).unwrap().inventory.slots[9] =
                mc_data::ItemStack::new(diamond, 5);
            if let PlayerInput::ContainerClick { slot, .. } = &mut click {
                *slot = 27;
            }
        }
        command(&mut state, 1, "setblock 10 150 8 air destroy");
        assert!(state.players[&alice].open.is_none(), "insert={insert}");
        crate::tick::run_tick(&mut state, &[click]);
        assert_eq!(diamonds(&state, alice), 5, "insert={insert}");
        if insert {
            assert_eq!(state.players[&alice].inventory.slots[9].count, 5);
        } else {
            assert!(
                state.players[&alice]
                    .inventory
                    .slots
                    .iter()
                    .all(|stack| { stack.item_id != diamond_id(&state) || stack.is_empty() })
            );
        }
    }
}

/// The wire race itself: the destroying command and the stale container click
/// arrive in the same tick's input batch (one TCP read), so the click runs
/// before any later commit and must find the viewer already closed.
#[test]
fn destroying_command_and_stale_click_in_one_input_batch_never_duplicate_or_discard() {
    for (insert, destroy) in [
        (false, "setblock 10 150 8 air destroy"),
        (true, "setblock 10 150 8 air destroy"),
        (false, "fill 10 150 8 10 150 8 air destroy"),
        (true, "fill 10 150 8 10 150 8 air destroy"),
    ] {
        let (mut state, alice, _) = worlds();
        let mut click = open_diamond_chest(&mut state, 1);
        if insert {
            state.block_entities.get_mut(&(10, 150, 8)).unwrap().slots[0] =
                mc_data::ItemStack::EMPTY;
            let diamond = diamond_id(&state);
            state.players.get_mut(&alice).unwrap().inventory.slots[9] =
                mc_data::ItemStack::new(diamond, 5);
            if let PlayerInput::ContainerClick { slot, .. } = &mut click {
                *slot = 27;
            }
        }
        crate::tick::run_tick(
            &mut state,
            &[
                PlayerInput::Command {
                    connection: ConnectionId(1),
                    command: destroy.into(),
                    permission_level: 2,
                },
                click,
            ],
        );
        assert!(
            state.players[&alice].open.is_none(),
            "{destroy} insert={insert}"
        );
        // Whichever of the two inputs ran first, the five diamonds exist exactly once.
        assert_eq!(diamonds(&state, alice), 5, "{destroy} insert={insert}");
    }
}

#[test]
fn rejoin_child_dimension_keeps_initial_client_locale() {
    for (dimension, split, include_view) in [
        (Dimension::Nether, false, true),
        (Dimension::Nether, true, true),
        (Dimension::Nether, false, false),
        (Dimension::End, false, true),
        (Dimension::End, true, true),
        (Dimension::End, false, false),
    ] {
        let (mut state, _, bob) = worlds();
        if dimension == Dimension::End {
            command(&mut state, 1, "execute in the_end run tp Bob 8 150 8");
            assert_eq!(travel::locate(&state, bob).unwrap().0, dimension);
        }
        crate::tick::run_tick(
            &mut state,
            &[PlayerInput::Leave {
                connection: ConnectionId(2),
            }],
        );
        let connection = ConnectionId(4);
        let mut metadata = Vec::new();
        if include_view {
            metadata.push(PlayerInput::SetViewDistance {
                connection,
                view_distance: 5,
            });
        }
        metadata.push(PlayerInput::SetLocale {
            connection,
            locale: "ru_ru".into(),
        });
        let join = PlayerInput::Join {
            connection,
            uuid: uuid::Uuid::from_u128(2),
            name: "Bob".into(),
            permission_level: 0,
        };
        if split {
            crate::tick::run_tick(&mut state, &metadata);
            crate::tick::run_tick(&mut state, &[join]);
        } else {
            metadata.push(join);
            crate::tick::run_tick(&mut state, &metadata);
        }
        let child = &state.other_dimensions[&dimension];
        assert!(child.connections.entity_of(connection).is_some());
        assert_eq!(
            child.connections.locale_of(connection),
            Some("ru_ru"),
            "dimension={dimension:?}, split={split}, view={include_view}"
        );
        assert_eq!(
            child.connections.view_distance_of(connection),
            include_view.then_some(5)
        );
        assert_eq!(state.connections.locale_of(connection), None);
    }
}

fn nether_cow(state: &TickState) -> (crate::entities::EntitySlot, uuid::Uuid) {
    let nether = &state.other_dimensions[&Dimension::Nether];
    let slot = nether
        .entities
        .slots()
        .find(|slot| {
            crate::command_execution::entity_type_name(nether, nether.entities.body(*slot).id)
                == Some("minecraft:cow")
        })
        .expect("the nether cow");
    (slot, nether.entities.row(slot).uuid)
}

#[test]
fn data_merge_entity_edits_an_entity_in_another_loaded_dimension() {
    let (mut state, _, _) = worlds();
    command(
        &mut state,
        1,
        "execute in the_nether run summon minecraft:cow 8 150 8 {Health:9f}",
    );
    let (slot, uuid) = nether_cow(&state);
    assert_eq!(
        state.other_dimensions[&Dimension::Nether]
            .entities
            .row(slot)
            .health,
        9.0
    );
    let (_, drains) = command(
        &mut state,
        1,
        &format!("data merge entity {uuid} {{Health:5f,NoAI:1b}}"),
    );
    let said = format!("{drains:?}");
    let nether = &state.other_dimensions[&Dimension::Nether];
    assert_eq!(nether.entities.row(slot).health, 5.0, "{said}");
    assert!(
        nether
            .appearance_changed
            .contains(&nether.entities.body(slot).id),
        "the edit must reach the owning world's WAL"
    );
    assert!(
        state.entities.slots().all(|slot| {
            crate::command_execution::entity_type_name(&state, state.entities.body(slot).id)
                != Some("minecraft:cow")
        }),
        "the entity stays in its own dimension"
    );
    let (_, drains) = command(&mut state, 1, &format!("data get entity {uuid} Health"));
    assert!(format!("{drains:?}").contains("5.0"), "{drains:?}");
    // The same edit through `execute in` takes the swapped-world route.
    command(
        &mut state,
        1,
        "execute in the_nether run data modify entity @e[type=minecraft:cow,limit=1] Health set value 3f",
    );
    assert_eq!(
        state.other_dimensions[&Dimension::Nether]
            .entities
            .row(slot)
            .health,
        3.0
    );
}

#[test]
fn data_edits_a_block_entity_in_another_loaded_dimension() {
    let (mut state, _, _) = worlds();
    command(
        &mut state,
        1,
        "execute in the_nether run setblock 8 151 8 minecraft:chest",
    );
    let (_, drains) = command(
        &mut state,
        1,
        "execute in the_nether run data modify block 8 151 8 Items set value [{Slot:1b,id:'minecraft:stone',count:4}]",
    );
    let nether = &state.other_dimensions[&Dimension::Nether];
    assert_eq!(
        nether.block_entities[&(8, 151, 8)].slots[1].count,
        4,
        "{drains:?}"
    );
    assert!(
        !state.block_entities.contains_key(&(8, 151, 8)),
        "the overworld at the same coordinates is untouched"
    );
}

#[test]
fn rejoin_child_dimension_keeps_the_clients_chat_setting() {
    use mc_domain::ChatVisibility;
    for (dimension, split) in [
        (Dimension::Nether, false),
        (Dimension::Nether, true),
        (Dimension::End, false),
        (Dimension::End, true),
    ] {
        let (mut state, _, bob) = worlds();
        if dimension == Dimension::End {
            command(&mut state, 1, "execute in the_end run tp Bob 8 150 8");
            assert_eq!(travel::locate(&state, bob).unwrap().0, dimension);
        }
        crate::tick::run_tick(
            &mut state,
            &[PlayerInput::Leave {
                connection: ConnectionId(2),
            }],
        );
        let connection = ConnectionId(4);
        let metadata = PlayerInput::SetChatVisibility {
            connection,
            visibility: ChatVisibility::Hidden,
        };
        let join = PlayerInput::Join {
            connection,
            uuid: uuid::Uuid::from_u128(2),
            name: "Bob".into(),
            permission_level: 0,
        };
        if split {
            crate::tick::run_tick(&mut state, std::slice::from_ref(&metadata));
            crate::tick::run_tick(&mut state, &[join]);
        } else {
            crate::tick::run_tick(&mut state, &[metadata, join]);
        }
        let child = &state.other_dimensions[&dimension];
        assert!(child.connections.entity_of(connection).is_some());
        assert_eq!(
            child.connections.chat_visibility_of(connection),
            ChatVisibility::Hidden,
            "dimension={dimension:?}, split={split}"
        );
        // The overworld sender's public chat does not reach him in his own world.
        let (_, drains) = command(&mut state, 1, "say zzchat42");
        let heard: String = drains
            .iter()
            .filter(|(id, _)| *id == connection)
            .map(|(_, changes)| format!("{changes:?}"))
            .collect();
        assert!(!heard.contains("zzchat42"), "{heard}");
        let others: String = drains
            .iter()
            .filter(|(id, _)| *id == ConnectionId(1))
            .map(|(_, changes)| format!("{changes:?}"))
            .collect();
        assert!(
            others.contains("zzchat42"),
            "the sender still hears it: {others}"
        );
    }
}

#[test]
fn kill_from_the_nether_clears_the_live_nether_cow_and_spares_the_root() {
    let (mut state, _, bob) = worlds();
    assert_eq!(travel::locate(&state, bob).unwrap().0, Dimension::Nether);
    let cow = state
        .registry
        .entity_types
        .id_of(&mc_data::Identifier::parse("minecraft:cow").unwrap())
        .unwrap();
    // Fixture injection: create both cows directly through the real state
    // API, before the one command. Both stand at the same coordinates, so only
    // the sender's dimension decides which one the command reaches. The third
    // `spawn_mob` argument is health, so both get a live value (10.0), unlike a
    // 0.0 death-state sentinel.
    let root_cow = state.spawn_mob(cow, [8.0, 150.0, 8.0], 10.0);
    // The two worlds otherwise allocate wire ids independently; synchronize
    // after the root spawn so the Nether cow cannot reuse root_cow's EntityId.
    travel::sync_wire_ids(&mut state);
    let nether_cow = state
        .other_dimensions
        .get_mut(&Dimension::Nether)
        .unwrap()
        .spawn_mob(cow, [8.0, 150.0, 8.0], 10.0);
    assert_ne!(
        root_cow, nether_cow,
        "cross-world EntityIds must be distinct"
    );
    let root_slot = state.entities.slot_of(root_cow).expect("root sentinel");
    assert!(
        state.entities.body(root_slot).alive,
        "root sentinel must be alive"
    );
    assert!(
        state.entities.row(root_slot).health > 0.0,
        "root sentinel must have positive health"
    );
    let nether = &state.other_dimensions[&Dimension::Nether];
    let nether_slot = nether.entities.slot_of(nether_cow).expect("Nether cow");
    assert!(
        nether.entities.body(nether_slot).alive,
        "Nether cow must be alive"
    );
    assert!(
        nether.entities.row(nether_slot).health > 0.0,
        "Nether cow must have positive health"
    );
    // `distance` is what scopes the selector to the sender's dimension. A bare
    // `@e[type=minecraft:cow,limit=1]` is routed globally and, with arbitrary
    // id order, would take the earlier-spawned root cow even on a fixed tree.
    let (_, drains) = command(
        &mut state,
        2,
        "kill @e[type=minecraft:cow,limit=1,distance=..2]",
    );
    let nether = &state.other_dimensions[&Dimension::Nether];
    // `slot_of` intentionally hides dead rows, so this means "no live cow",
    // not "physically removed"; the corpse may stay for its 20-tick death.
    assert!(
        nether.entities.slot_of(nether_cow).is_none(),
        "the child kill left a live Nether cow: {drains:?}"
    );
    if let Some(corpse) = nether.entities.slot_of_any(nether_cow) {
        assert!(
            !nether.entities.body(corpse).alive,
            "the Nether cow corpse must be dead, not merely aged out"
        );
        assert_eq!(
            nether.entities.row(corpse).appearance.health,
            0.0,
            "the corpse health is clamped to zero"
        );
    }
    assert!(
        state.entities.slot_of(root_cow).is_some(),
        "the child kill cleared the live root sentinel"
    );
}

#[test]
fn data_edits_an_entity_for_senders_in_the_nether_and_the_end() {
    for (dimension, sender) in [(Dimension::Nether, 2), (Dimension::End, 1)] {
        let (mut state, alice, bob) = worlds();
        if dimension == Dimension::End {
            command(&mut state, 1, "execute in the_end run tp @s 8 150 8");
            assert_eq!(travel::locate(&state, alice).unwrap().0, dimension);
        } else {
            assert_eq!(travel::locate(&state, bob).unwrap().0, dimension);
        }
        command(&mut state, sender, "summon minecraft:cow ~ ~ ~ {Health:9f}");
        let world = &state.other_dimensions[&dimension];
        let slot = world
            .entities
            .slots()
            .find(|slot| {
                crate::command_execution::entity_type_name(world, world.entities.body(*slot).id)
                    == Some("minecraft:cow")
            })
            .expect("the cow lives in the sender's world");
        let (_, drains) = command(
            &mut state,
            sender,
            "data merge entity @e[type=minecraft:cow,limit=1] {Health:4f}",
        );
        let world = &state.other_dimensions[&dimension];
        assert_eq!(
            world.entities.row(slot).health,
            4.0,
            "{dimension:?}: {drains:?}"
        );
    }
}

#[test]
fn data_edit_of_a_villager_keeps_trades_gossip_inventory_and_replays_from_the_wal() {
    use mc_villager::{Gossip, VillagerTradeOffer};
    let (mut state, _, _) = worlds();
    let (_, summoned) = command(
        &mut state,
        1,
        "summon minecraft:villager 9 150 9 {VillagerData:{type:'minecraft:plains',profession:'minecraft:farmer',level:3}}",
    );
    drop(summoned);
    let slot = state
        .entities
        .slots()
        .find(|slot| {
            crate::command_execution::entity_type_name(&state, state.entities.body(*slot).id)
                == Some("minecraft:villager")
        })
        .expect("the villager");
    let id = state.entities.body(slot).id;
    let stack = |name: &str, count: i32| {
        mc_data::ItemStack::new(
            state
                .registry
                .items
                .id_of(&mc_data::Identifier::parse(format!("minecraft:{name}")).unwrap())
                .unwrap(),
            count,
        )
    };
    let (emerald, bread, wheat) = (stack("emerald", 2), stack("bread", 3), stack("wheat", 5));
    let villager = state.entities.row_mut(slot).villager.as_mut().unwrap();
    villager.offers.push(VillagerTradeOffer {
        cost_a: emerald,
        cost_b: None,
        result: bread,
        uses: 1,
        max_uses: 12,
        reward_exp: true,
        xp: 5,
        special_price: -2,
        demand: 3,
        price_multiplier: 0.05,
    });
    villager.gossips.push(Gossip {
        target: uuid::Uuid::from_u128(77),
        kind: "major_positive".into(),
        value: 30,
    });
    villager.xp = 55;
    villager.last_restock = 4321;
    villager.inventory[0] = Some(wheat);
    let before = state.entities.row(slot).villager.clone().unwrap();

    // An unrelated edit, through the real command path and tick.
    let (output, drains) = command(
        &mut state,
        1,
        "data merge entity @e[type=minecraft:villager,limit=1] {CustomName:'\"Vic\"'}",
    );
    let after = state.entities.row(slot).villager.clone().unwrap();
    assert_eq!(after.offers, before.offers, "{drains:?}");
    assert_eq!(after.gossips, before.gossips);
    assert_eq!(after.xp, before.xp);
    assert_eq!(after.last_restock, before.last_restock);
    assert_eq!(after.inventory, before.inventory);
    assert_eq!(after.data, before.data);
    assert_eq!(
        state.entities.row(slot).appearance.custom_name.as_deref(),
        Some("\"Vic\"")
    );

    // Editing a villager field keeps the trades it did not touch.
    command(
        &mut state,
        1,
        "data modify entity @e[type=minecraft:villager,limit=1] VillagerData.level set value 4",
    );
    let leveled = state.entities.row(slot).villager.clone().unwrap();
    assert_eq!(leveled.data.level, 4);
    assert_eq!(leveled.offers, before.offers);
    assert_eq!(leveled.gossips, before.gossips);
    assert_eq!(leveled.inventory, before.inventory);

    // What the WAL stores for the edited tick replays to the same villager.
    let entries = crate::core::journal_entries_for_tick(&mut state, &output).unwrap();
    let replay = crate::journal::replay_batches(Default::default(), &[(1, output.tick, entries)]);
    let replayed = replay
        .entities
        .get(&id.0)
        .and_then(|entity| entity.villager.as_ref())
        .expect("the edit journals the villager's image");
    assert_eq!(replayed.offers, before.offers);
    assert_eq!(replayed.gossips, before.gossips);
    assert_eq!(replayed.xp, 55);
    assert_eq!(replayed.inventory, before.inventory);
}

/// A `data merge` of a villager's runtime image journals the live row, not the merged
/// NBT: membership stays the settlement allocator's through the merge and through the
/// WAL, so a reload cannot move the villager to the number the edit named.
#[test]
fn data_merge_of_a_villager_journals_the_live_membership_from_the_wal() {
    use crate::settlements::SettlementId;
    let (mut state, _, _) = worlds();
    let (_, summoned) = command(
        &mut state,
        1,
        "summon minecraft:villager 9 150 9 {VillagerData:{type:'minecraft:plains',profession:'minecraft:farmer',level:3}}",
    );
    drop(summoned);
    let slot = state
        .entities
        .slots()
        .find(|slot| {
            crate::command_execution::entity_type_name(&state, state.entities.body(*slot).id)
                == Some("minecraft:villager")
        })
        .expect("the villager");
    let id = state.entities.body(slot).id;
    {
        let row = state.entities.row_mut(slot).villager.as_mut().unwrap();
        row.settlement = Some(SettlementId(7));
        row.household = Some("Baker".into());
    }
    // One merge moves what the villager carries and does, and names a foreign
    // membership the allocator must override.
    let (output, drains) = command(
        &mut state,
        1,
        "data merge entity @e[type=minecraft:villager,limit=1] {Inventory:[{Slot:0b,id:'minecraft:wheat',count:2}],Brain:{memories:{\"minecraft:home\":{value:{pos:[I;11,150,9],dimension:'minecraft:overworld'}}}},\"krasnokamen:VillagerRuntime\":{last_gossip:5L,settlement:99L,household:'Other'}}",
    );
    assert!(drains.iter().any(|(_, changes)| !changes.is_empty()));
    let live = state.entities.row(slot).villager.clone().unwrap();
    assert_eq!(live.inventory[0].as_ref().unwrap().count, 2);
    assert_eq!(
        live.home,
        Some(mc_world::BlockPos {
            x: 11,
            y: 150,
            z: 9
        })
    );
    assert_eq!(live.last_gossip, 5, "the runtime clock is editable");
    assert_eq!(
        live.settlement,
        Some(SettlementId(7)),
        "the merge cannot move the villager to the settlement it names"
    );
    assert_eq!(live.household.as_deref(), Some("Baker"));

    let entries = crate::core::journal_entries_for_tick(&mut state, &output).unwrap();
    let replay = crate::journal::replay_batches(Default::default(), &[(1, output.tick, entries)]);
    let replayed = replay
        .entities
        .get(&id.0)
        .and_then(|entity| entity.villager.as_ref())
        .expect("the merge journals the villager's image");
    assert_eq!(
        replayed.settlement,
        Some(SettlementId(7)),
        "the WAL replays the live membership, not the merged NBT's"
    );
    assert_eq!(replayed.household.as_deref(), Some("Baker"));
    assert_eq!(replayed.last_gossip, 5);
    assert_eq!(replayed.home, live.home);
    assert_eq!(replayed.inventory, live.inventory);
}

// B6 (CS341 REPORT-B.md): the knockback epoch publication turned the "tick
// output snapshot is unique" assumption into an `.expect` panic. The fix
// rebuilds a shared snapshot instead of panicking, and keeps the epoch
// assignment outside the change condition so an unchanged tick republishes the
// same (non-empty) map handle. The per-impulse `Arc::make_mut` copy is kept by
// decision (an O(K) node walk over tracked connections, measured and recorded
// in the row); these checks pin the two properties above, not that copy.

#[test]
fn shared_tick_snapshot_never_panics_the_knockback_observer() {
    let (mut state, alice, _) = worlds();
    command(&mut state, 1, "gamemode survival Alice");
    let slot = state.entities.slot_of(alice).unwrap();
    let position = state.entities.pos(slot);
    command(
        &mut state,
        1,
        &format!(
            "summon minecraft:tnt {} {} {} {{fuse:1,explosion_power:1}}",
            position[0] + 1.0,
            position[1],
            position[2]
        ),
    );
    let (mut output, _) = command(&mut state, 1, "time set day");
    assert!(
        output.changes.explosions.iter().any(|blast| blast
            .knockback
            .iter()
            .any(|&(entity, push)| entity == alice && push != [0.0; 3])),
        "the fixture tick carries a real impulse"
    );
    // A reader that cloned this tick's snapshot before publication: the old
    // `Arc::get_mut(..).expect(..)` made this a tick-owner panic.
    let held = Arc::clone(&output.snapshot);
    let mut epochs = Arc::default();
    crate::core::observe_explosion_knockback(&state, &mut output, &mut epochs);
    let tick = output.tick;
    assert_eq!(
        output.snapshot.player_knockback_ticks.get(&ConnectionId(1)),
        Some(&(1, tick)),
        "the tick's own snapshot carries the impulse"
    );
    assert_eq!(
        held.player_knockback_ticks.get(&ConnectionId(1)),
        None,
        "the snapshot a reader already holds is never mutated"
    );
}

#[test]
fn unchanged_knockback_ticks_republish_the_same_map_without_a_copy() {
    let (mut state, alice, _) = worlds();
    command(&mut state, 1, "gamemode survival Alice");
    let slot = state.entities.slot_of(alice).unwrap();
    let position = state.entities.pos(slot);
    command(
        &mut state,
        1,
        &format!(
            "summon minecraft:tnt {} {} {} {{fuse:1,explosion_power:1}}",
            position[0] + 1.0,
            position[1],
            position[2]
        ),
    );
    let (mut impulse, _) = command(&mut state, 1, "time set day");
    let mut epochs = Arc::default();
    crate::core::observe_explosion_knockback(&state, &mut impulse, &mut epochs);
    let published = Arc::clone(&impulse.snapshot.player_knockback_ticks);
    assert_eq!(published.len(), 1, "non-empty: the map is the point");
    let first_tick = impulse.tick;

    // An idle tick carries no impulse: same handle, no clone, same content.
    let (mut idle, _) = command(&mut state, 1, "time set noon");
    crate::core::observe_explosion_knockback(&state, &mut idle, &mut epochs);
    assert!(
        Arc::ptr_eq(&published, &idle.snapshot.player_knockback_ticks),
        "an unchanged tick republishes the same epoch map handle"
    );
    assert_eq!(
        idle.snapshot.player_knockback_ticks.get(&ConnectionId(1)),
        Some(&(1, first_tick)),
        "and it is still the earlier impulse"
    );
    // `Arc::ptr_eq` above is the no-copy proof: a copy would be a new Arc.
}

#[test]
fn knockback_epoch_clone_cost_is_informative_not_a_gate() {
    // Debug, shared host, informative: the epoch map is cloned on impulse
    // ticks only (O(K) node walk, K = tracked connections). Printed, never
    // asserted, so a loaded host cannot fail the gate.
    use std::collections::BTreeMap;
    use std::time::Instant;
    for entries in [100usize, 1_000] {
        let map: BTreeMap<ConnectionId, (u64, u64)> = (0..entries as u64)
            .map(|id| (ConnectionId(id + 1), (id, id)))
            .collect();
        let started = Instant::now();
        let mut checksum = 0u64;
        for _ in 0..1_000 {
            checksum += map.clone().len() as u64;
        }
        let per_clone = started.elapsed().as_nanos() / 1_000;
        assert_eq!(checksum, 1_000 * entries as u64);
        println!(
            "knockback epoch map clone, K={entries}: {per_clone} ns/clone (debug, shared host, informative)"
        );
    }
}
