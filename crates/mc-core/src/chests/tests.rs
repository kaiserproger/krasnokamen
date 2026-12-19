//! Double chests through the tick, on a stone platform in open sky: forming
//! by placement, one 54-slot menu over both storages, breaking one half.

use std::sync::Arc;

use crate::boundary::{BlockPos, PlayerChange, PlayerInput};
use crate::registry::CoreRegistry;
use crate::tick::{BlockEntityState, TickState, run_tick};
use crate::world::ChunkWorld;
use mc_domain::{ConnectionId, DigAction, EntityId, Hand};
use mc_inventory::ClickMode;
use mc_inventory::MenuKind;

/// Platform height: far above the generated terrain.
const Y: i32 = 200;
/// Protocol id of `minecraft:generic_9x6`.
const GENERIC_9X6: u32 = 5;

fn test_state() -> TickState {
    let registry = Arc::new(CoreRegistry::load(None).expect("registry loads"));
    let terrain = mc_worldgen::TerrainGenerator::new(42, Arc::clone(&registry.blocks));
    let spawn = terrain.locate_safe_spawn().expect("test terrain spawn");
    let world_spawn = [spawn.block_x, spawn.surface_y + 1, spawn.block_z];
    let generator: Arc<dyn mc_world::ChunkGenerator> = Arc::new(terrain);
    let world = ChunkWorld::new(
        42,
        generator,
        &registry,
        mc_world::BlockStateId(registry.states.air),
        world_spawn,
        mc_world::OVERWORLD_GEOMETRY,
    );
    TickState::new(registry, world, 2, 512)
}

fn block(state: &TickState, name: &str, props: &[(&str, &str)]) -> u32 {
    let id = mc_data::Identifier::parse(name).expect("id");
    let default = state.registry.blocks.block(&id).expect("block").default;
    let mut full = state
        .registry
        .blocks
        .by_id(default)
        .expect("default")
        .properties
        .clone();
    for (key, value) in props {
        if let Some(entry) = full.iter_mut().find(|(name, _)| name == key) {
            entry.1 = (*value).to_owned();
        }
    }
    state
        .registry
        .blocks
        .by_name_and_props(&id, &full)
        .expect("state")
        .0
}

fn item(state: &TickState, name: &str, count: i32) -> mc_data::ItemStack {
    let id = state
        .registry
        .items
        .id_of(&mc_data::Identifier::parse(name).expect("id"))
        .expect("item");
    mc_data::ItemStack::new(id, count)
}

fn chest(state: &TickState, kind: &str) -> u32 {
    block(
        state,
        "minecraft:chest",
        &[("facing", "north"), ("type", kind)],
    )
}

type Drains = Vec<(ConnectionId, Vec<PlayerChange>)>;

struct Rig {
    state: TickState,
    player: EntityId,
    /// Left and right halves of the chest row (left west of right).
    left: BlockPos,
    right: BlockPos,
}

impl Rig {
    fn new() -> Self {
        let mut state = test_state();
        let _ = run_tick(
            &mut state,
            &[PlayerInput::Join {
                connection: ConnectionId(1),
                uuid: uuid::Uuid::new_v4(),
                name: "chests".to_owned(),
                permission_level: 0,
            }],
        );
        let want = state.desired_chunks();
        state.world.ensure_blocking(&want);
        let player = state
            .connections
            .entity_of(ConnectionId(1))
            .expect("joined");
        let slot = state.entities.slot_of(player).expect("slot");
        let at = state.entities.pos(slot);
        let left = BlockPos {
            x: at[0].floor() as i32,
            y: Y + 1,
            z: at[2].floor() as i32,
        };
        let right = BlockPos {
            x: left.x + 1,
            ..left
        };
        let stone = state.registry.states.stone;
        for dx in -4..=6 {
            for dz in -4..=4 {
                state.world.set_block(left.x + dx, Y, left.z + dz, stone);
            }
        }
        state.world.fold_overlay();
        state
            .entities
            .set_pos(slot, [at[0], f64::from(Y + 1), at[2] + 2.0]);
        Self {
            state,
            player,
            left,
            right,
        }
    }

    /// A finished double chest holding `left_items` / `right_items` from
    /// slot 0 of each half.
    fn double_chest(
        &mut self,
        left_items: &[mc_data::ItemStack],
        right_items: &[mc_data::ItemStack],
    ) {
        let (left_state, right_state) = (chest(&self.state, "left"), chest(&self.state, "right"));
        for (pos, state) in [(self.left, left_state), (self.right, right_state)] {
            self.state.world.set_block(pos.x, pos.y, pos.z, state);
        }
        self.state.world.fold_overlay();
        for (pos, items) in [(self.left, left_items), (self.right, right_items)] {
            let mut slots = vec![mc_data::ItemStack::EMPTY; 27];
            slots[..items.len()].clone_from_slice(items);
            self.state.block_entities.insert(
                (pos.x, pos.y, pos.z),
                BlockEntityState {
                    slots,
                    furnace: None,
                },
            );
        }
    }

    fn input(&mut self, input: PlayerInput) -> Drains {
        run_tick(&mut self.state, &[input]).1
    }

    fn open(&mut self, pos: BlockPos) -> Drains {
        self.input(PlayerInput::UseItemOn {
            connection: ConnectionId(1),
            hand: Hand::Main,
            position: pos,
            face: 1,
            cursor: [0.5; 3],
            sequence: 1,
        })
    }

    fn click(&mut self, slot: i16) {
        let menu = self.state.players[&self.player]
            .open
            .as_ref()
            .expect("open menu");
        let (window, state_id) = (menu.window, menu.state_id);
        self.input(PlayerInput::ContainerClick {
            connection: ConnectionId(1),
            window,
            state_id,
            slot,
            button: 0,
            mode: ClickMode::Pickup,
        });
    }

    fn dig(&mut self, pos: BlockPos) -> crate::boundary::TickOutput {
        crate::tick::mining_tests::ready_to_finish(&mut self.state, ConnectionId(1), pos);
        run_tick(
            &mut self.state,
            &[PlayerInput::Dig {
                connection: ConnectionId(1),
                position: pos,
                action: DigAction::Finish,
                face: 0,
                sequence: 2,
            }],
        )
        .0
    }

    fn storage(&self, pos: BlockPos) -> Option<&[mc_data::ItemStack]> {
        self.state
            .block_entities
            .get(&(pos.x, pos.y, pos.z))
            .map(|record| record.slots.as_slice())
    }

    fn block_at(&self, pos: BlockPos) -> Option<u32> {
        self.state.world.block_at(pos.x, pos.y, pos.z)
    }
}

fn opened(drains: &Drains) -> Option<(u32, String)> {
    drains
        .iter()
        .flat_map(|(_, queue)| queue.iter())
        .find_map(|change| match change {
            PlayerChange::MenuOpened {
                menu_type, title, ..
            } => Some((*menu_type, title.clone())),
            _ => None,
        })
}

fn contents(drains: &Drains) -> Vec<Option<mc_data::ItemStack>> {
    drains
        .iter()
        .flat_map(|(_, queue)| queue.iter())
        .find_map(|change| match change {
            PlayerChange::MenuContents { slots, .. } => Some(slots.clone()),
            _ => None,
        })
        .expect("menu contents")
}

#[test]
fn integrity_unloaded_double_chest_refuses_pickup_shift_and_drag() {
    for mode in [
        ClickMode::Pickup,
        ClickMode::QuickMove,
        ClickMode::QuickCraft,
    ] {
        let mut rig = Rig::new();
        // Put the partner across a chunk boundary so only that half unloads.
        rig.left.x = rig.left.x.div_euclid(16) * 16 + 15;
        rig.right.x = rig.left.x + 1;
        let slot = rig.state.entities.slot_of(rig.player).unwrap();
        rig.state.entities.set_pos(
            slot,
            [
                f64::from(rig.left.x),
                f64::from(Y + 1),
                f64::from(rig.left.z) + 2.0,
            ],
        );
        let diamond = item(&rig.state, "minecraft:diamond", 3);
        rig.double_chest(std::slice::from_ref(&diamond), &[]);
        rig.open(rig.left);
        let cursor = item(&rig.state, "minecraft:stone", 2);
        rig.state
            .players
            .get_mut(&rig.player)
            .unwrap()
            .open
            .as_mut()
            .unwrap()
            .carried = cursor;
        let menu = rig.state.players[&rig.player].open.as_ref().unwrap();
        let window = menu.window;
        if mode == ClickMode::QuickCraft {
            for (slot, button) in [(-999, 0), (53, 1)] {
                let state_id = rig.state.players[&rig.player]
                    .open
                    .as_ref()
                    .unwrap()
                    .state_id;
                rig.input(PlayerInput::ContainerClick {
                    connection: ConnectionId(1),
                    window,
                    state_id,
                    slot,
                    button,
                    mode,
                });
            }
        }
        let chunk = crate::boundary::ChunkPos {
            x: rig.right.x.div_euclid(16),
            z: rig.right.z.div_euclid(16),
        };
        rig.state.world.finish_inhabited_tick(rig.state.tick + 1);
        rig.state
            .world
            .set_active_chunks(Default::default(), rig.state.tick + 1);
        // Freeze the inactive inhabited interval, then acknowledge its revision.
        rig.state.world.capture_dirty(&Default::default());
        rig.state
            .world
            .mark_flushed(&[(chunk, rig.state.world.storage_revision(chunk))]);
        let mut want = rig.state.desired_chunks();
        want.remove(&chunk);
        assert!(rig.state.world.evict_outside(&want).contains(&chunk));
        assert_eq!(rig.block_at(rig.right), None);
        let state_id = rig.state.players[&rig.player]
            .open
            .as_ref()
            .unwrap()
            .state_id;
        let drains = rig.input(PlayerInput::ContainerClick {
            connection: ConnectionId(1),
            window,
            state_id,
            slot: if mode == ClickMode::QuickCraft {
                -999
            } else {
                53
            },
            button: if mode == ClickMode::QuickCraft { 2 } else { 0 },
            mode,
        });
        assert!(rig.state.players[&rig.player].open.is_none());
        assert!(!rig.state.open_containers.contains(&rig.player));
        assert!(drains.iter().flat_map(|(_, changes)| changes).any(|change|
            matches!(change, PlayerChange::MenuClosed { window: closed } if *closed == window)));
        assert_eq!(rig.storage(rig.left).unwrap()[0], diamond);
        assert!(
            rig.storage(rig.right)
                .unwrap()
                .iter()
                .all(mc_data::ItemStack::is_empty)
        );
        assert_eq!(
            rig.state.players[&rig.player]
                .inventory
                .slots
                .iter()
                .map(|stack| stack.count)
                .sum::<i32>(),
            2
        );
    }
}

#[test]
fn integrity_opening_chest_preserves_window_zero_custody_in_wal_and_checkpoint() {
    use crate::journal::{JournalWriter, Replay, replay_batches};
    for cursor in [false, true] {
        for full in [false, true] {
            let mut rig = Rig::new();
            rig.double_chest(&[], &[]);
            let diamond = item(&rig.state, "minecraft:diamond", 3);
            let stone = item(&rig.state, "minecraft:stone", 64);
            let player = rig.state.players.get_mut(&rig.player).unwrap();
            if full {
                player.inventory.slots.fill(stone);
            }
            if cursor {
                player.inventory_menu.carried = diamond.clone();
            } else {
                player.inventory_menu.grid[0] = diamond.clone();
            }
            let (output, _, _) = run_tick(
                &mut rig.state,
                &[PlayerInput::UseItemOn {
                    connection: ConnectionId(1),
                    hand: Hand::Main,
                    position: rig.left,
                    face: 1,
                    cursor: [0.5; 3],
                    sequence: 1,
                }],
            );
            assert!(rig.state.players[&rig.player].open.is_some());
            let uuid = rig
                .state
                .entities
                .row(rig.state.entities.slot_of(rig.player).unwrap())
                .uuid
                .to_string();
            let record =
                crate::core::player_record_for(&rig.state, rig.player, output.tick).unwrap();
            let entries = crate::core::journal_entries_for_tick(&mut rig.state, &output).unwrap();
            let dir = tempfile::tempdir().unwrap();
            let mut writer = JournalWriter::open_test(dir.path(), 1).unwrap();
            writer.append(1, output.tick, &entries).unwrap();
            writer.flush().unwrap();
            drop(writer);
            let replay = replay_batches(
                Replay::default(),
                &crate::journal::read_complete_batches_after_test(&dir.path().join("journal"), 0)
                    .unwrap(),
            );
            let count = |player: &crate::journal::ReplayPlayer| {
                player
                    .inventory
                    .iter()
                    .chain(std::iter::once(&player.carried))
                    .chain(player.grid.iter())
                    .filter(|stack| stack.item_id == diamond.item_id)
                    .map(|stack| stack.count)
                    .sum::<i32>()
            };
            let dropped: i32 = replay
                .entities
                .values()
                .filter_map(|entity| entity.item.as_ref())
                .filter(|stack| stack.item_id == diamond.item_id)
                .map(|stack| stack.count)
                .sum();
            assert_eq!(count(&replay.players[&uuid]) + dropped, 3);
            assert_eq!(dropped, if full { 3 } else { 0 });
            let config = crate::config::CoreConfig::new(dir.path().join("checkpoint"), 42);
            let restored = crate::native_checkpoint::tests::roundtrip_player(
                &config,
                &uuid,
                &record,
                &rig.state.registry.items,
            )
            .unwrap();
            assert_eq!(count(&restored), if full { 0 } else { 3 });
        }
    }
}

#[test]
fn chest_sounds_follow_real_viewers_and_double_chest_geometry() {
    for name in ["minecraft:chest", "minecraft:trapped_chest"] {
        for double in [false, true] {
            for first_right in [false, true] {
                if !double && first_right {
                    continue;
                }
                let mut rig = Rig::new();
                let left = rig.left;
                let right = rig.right;
                for (pos, kind) in if double {
                    vec![(left, "left"), (right, "right")]
                } else {
                    vec![(left, "single")]
                } {
                    let id = block(&rig.state, name, &[("facing", "north"), ("type", kind)]);
                    rig.state.world.set_block(pos.x, pos.y, pos.z, id);
                    rig.state.block_entities.insert(
                        (pos.x, pos.y, pos.z),
                        BlockEntityState {
                            slots: vec![mc_data::ItemStack::EMPTY; 27],
                            furnace: None,
                        },
                    );
                }
                rig.state.world.fold_overlay();
                for id in [2, 3] {
                    rig.input(PlayerInput::Join {
                        connection: ConnectionId(id),
                        uuid: uuid::Uuid::from_u128(u128::from(id) + 100),
                        name: format!("listener{id}"),
                        permission_level: 0,
                    });
                    let entity = rig.state.connections.entity_of(ConnectionId(id)).unwrap();
                    let slot = rig.state.entities.slot_of(entity).unwrap();
                    let x = if id == 2 {
                        f64::from(left.x)
                    } else {
                        f64::from(left.x) + 40.0
                    };
                    rig.state
                        .entities
                        .set_pos(slot, [x, f64::from(left.y), f64::from(left.z) + 2.0]);
                }
                let first = if first_right { right } else { left };
                let second = if double && !first_right { right } else { left };
                let use_on = |connection, position| PlayerInput::UseItemOn {
                    connection: ConnectionId(connection),
                    hand: Hand::Main,
                    position,
                    face: 1,
                    cursor: [0.5; 3],
                    sequence: 1,
                };
                let expected = [
                    left.x * 8 + if double { 8 } else { 4 },
                    left.y * 8 + 4,
                    left.z * 8 + 4,
                ];
                let check = |drains: &Drains, wanted: Option<&str>, recipients: &[ConnectionId]| {
                    let mut heard = Vec::new();
                    for (connection, changes) in drains {
                        for change in changes {
                            if let PlayerChange::CommandSound {
                                sound,
                                fixed_range,
                                source,
                                position,
                                volume,
                                pitch,
                            } = change
                                && sound.as_str().starts_with("minecraft:block.chest.")
                            {
                                assert_eq!(Some(sound.as_str()), wanted);
                                assert_eq!(*fixed_range, None);
                                assert_eq!(*source, 4);
                                assert_eq!(*position, expected);
                                assert_eq!(*volume, 0.5);
                                assert!((0.9..1.0).contains(pitch));
                                heard.push(*connection);
                            }
                        }
                    }
                    heard.sort_by_key(|id| id.0);
                    assert_eq!(heard, recipients);
                };
                let first_open = rig.input(use_on(1, first));
                assert!(rig.state.players[&rig.player].open.is_some());
                check(
                    &first_open,
                    Some("minecraft:block.chest.open"),
                    &[ConnectionId(1), ConnectionId(2)],
                );
                let second_open = rig.input(use_on(2, second));
                let second_entity = rig.state.connections.entity_of(ConnectionId(2)).unwrap();
                assert!(rig.state.players[&second_entity].open.is_some());
                check(&second_open, None, &[]);

                // A listener reconnecting while the chest is open must not
                // cause the physical open sound to be played a second time.
                check(
                    &rig.input(PlayerInput::Leave {
                        connection: ConnectionId(3),
                    }),
                    None,
                    &[],
                );
                let rejoin = rig.input(PlayerInput::Join {
                    connection: ConnectionId(3),
                    uuid: uuid::Uuid::from_u128(103),
                    name: "listener3".to_owned(),
                    permission_level: 0,
                });
                check(&rejoin, None, &[]);
                let listener = rig.state.connections.entity_of(ConnectionId(3)).unwrap();
                let slot = rig.state.entities.slot_of(listener).unwrap();
                rig.state.entities.set_pos(
                    slot,
                    [
                        f64::from(left.x),
                        f64::from(left.y),
                        f64::from(left.z) + 2.0,
                    ],
                );
                let window = rig.state.players[&rig.player].open.as_ref().unwrap().window;
                let close = rig.input(PlayerInput::ContainerClose {
                    connection: ConnectionId(1),
                    window,
                });
                check(&close, None, &[]);
                let leave = rig.input(PlayerInput::Leave {
                    connection: ConnectionId(2),
                });
                check(
                    &leave,
                    Some("minecraft:block.chest.close"),
                    &[ConnectionId(1), ConnectionId(3)],
                );
                assert!(!rig.state.open_containers.contains(&second_entity));
                let reopen = rig.input(use_on(1, second));
                check(
                    &reopen,
                    Some("minecraft:block.chest.open"),
                    &[ConnectionId(1), ConnectionId(3)],
                );
                let window = rig.state.players[&rig.player].open.as_ref().unwrap().window;
                let same_tick = run_tick(
                    &mut rig.state,
                    &[
                        PlayerInput::ContainerClose {
                            connection: ConnectionId(1),
                            window,
                        },
                        use_on(1, first),
                    ],
                )
                .1;
                let sounds: Vec<_> = same_tick
                    .iter()
                    .filter(|(connection, _)| *connection == ConnectionId(1))
                    .flat_map(|(_, changes)| changes.iter())
                    .filter_map(|change| match change {
                        PlayerChange::CommandSound { sound, .. }
                            if sound.as_str().starts_with("minecraft:block.chest.") =>
                        {
                            Some(sound.as_str())
                        }
                        _ => None,
                    })
                    .collect();
                assert_eq!(
                    sounds,
                    ["minecraft:block.chest.close", "minecraft:block.chest.open"]
                );
                let window = rig.state.players[&rig.player].open.as_ref().unwrap().window;
                let last_close = rig.input(PlayerInput::ContainerClose {
                    connection: ConnectionId(1),
                    window,
                });
                check(
                    &last_close,
                    Some("minecraft:block.chest.close"),
                    &[ConnectionId(1), ConnectionId(3)],
                );
            }
        }
    }
}
#[test]
fn placing_a_chest_beside_a_chest_forms_a_double_chest() {
    let mut rig = Rig::new();
    let chests = item(&rig.state, "minecraft:chest", 2);
    rig.state
        .players
        .get_mut(&rig.player)
        .expect("player")
        .inventory
        .slots[0] = chests;
    let floor = |pos: BlockPos| BlockPos { y: Y, ..pos };
    for pos in [rig.left, rig.right] {
        rig.input(PlayerInput::UseItemOn {
            connection: ConnectionId(1),
            hand: Hand::Main,
            position: floor(pos),
            face: 1,
            cursor: [0.5, 1.0, 0.5],
            sequence: 1,
        });
    }
    assert_eq!(rig.block_at(rig.left), Some(chest(&rig.state, "left")));
    assert_eq!(rig.block_at(rig.right), Some(chest(&rig.state, "right")));
    // The placer's two chests are spent.
    assert!(rig.state.players[&rig.player].inventory.slots[0].is_empty());
}

#[test]
fn a_double_chest_opens_54_slots_over_both_storages() {
    let mut rig = Rig::new();
    let (dirt, stone, planks) = (
        item(&rig.state, "minecraft:dirt", 3),
        item(&rig.state, "minecraft:stone", 1),
        item(&rig.state, "minecraft:oak_planks", 2),
    );
    // Left half: stone, planks; right half: dirt.
    rig.double_chest(
        &[stone.clone(), planks.clone()],
        std::slice::from_ref(&dirt),
    );
    let (left, right) = (rig.left, rig.right);

    // Either half opens the same menu: the right half's 27 slots first.
    let drains = rig.open(left);
    assert_eq!(
        opened(&drains),
        Some((GENERIC_9X6, "Large Chest".to_owned()))
    );
    assert_eq!(
        rig.state.players[&rig.player]
            .open
            .as_ref()
            .map(|menu| menu.kind),
        Some(MenuKind::Chest { rows: 6 })
    );
    let slots = contents(&drains);
    assert_eq!(slots.len(), 54 + 36);
    assert_eq!(slots[0], Some(dirt.clone()));
    assert_eq!(slots[27], Some(stone.clone()));
    assert_eq!(slots[28], Some(planks.clone()));
    assert_eq!(slots[1], None);

    // Move the left half's stone (menu slot 27) into the right half (slot 5).
    rig.click(27);
    rig.click(5);
    assert_eq!(rig.storage(right).expect("right")[5], stone);
    assert_eq!(rig.storage(right).expect("right")[0], dirt);
    assert!(rig.storage(left).expect("left")[0].is_empty());
    assert_eq!(rig.storage(left).expect("left")[1], planks);

    // Closing and opening from the other half shows the new arrangement.
    rig.input(PlayerInput::ContainerClose {
        connection: ConnectionId(1),
        window: 1,
    });
    let slots = contents(&rig.open(right));
    assert_eq!(slots.len(), 54 + 36);
    assert_eq!(slots[5], Some(stone));
    assert_eq!(slots[28], Some(planks));
    assert_eq!(slots[27], None);
}

#[test]
fn breaking_one_half_keeps_the_other_halfs_items() {
    for break_right in [true, false] {
        let mut rig = Rig::new();
        let (dirt, planks) = (
            item(&rig.state, "minecraft:dirt", 3),
            item(&rig.state, "minecraft:oak_planks", 2),
        );
        rig.double_chest(std::slice::from_ref(&planks), std::slice::from_ref(&dirt));
        let (left, right) = (rig.left, rig.right);
        rig.open(left);
        assert!(rig.state.open_containers.contains(&rig.player));

        let (broken, kept, lost, kept_items) = if break_right {
            (right, left, &dirt, &planks)
        } else {
            (left, right, &planks, &dirt)
        };
        let output = rig.dig(broken);
        let air = rig.state.registry.states.air;
        assert_eq!(rig.block_at(broken), Some(air));
        // The survivor is a single chest again, with its own items.
        assert_eq!(rig.block_at(kept), Some(chest(&rig.state, "single")));
        assert_eq!(rig.storage(kept).expect("kept")[0], *kept_items);
        assert!(rig.storage(broken).is_none());
        assert!(
            rig.state
                .block_entity_removed
                .contains(&(broken.x, broken.y, broken.z))
        );
        // Only the broken half's contents dropped, and the viewer lost the menu.
        let dropped: Vec<u32> = output
            .changes
            .entities_spawned
            .iter()
            .filter_map(|id| rig.state.entities.slot_of_any(*id))
            .filter_map(|slot| {
                rig.state
                    .entities
                    .row(slot)
                    .item
                    .as_ref()
                    .map(|row| row.item_id)
            })
            .collect();
        assert!(dropped.contains(&lost.item_id), "{dropped:?}");
        assert!(!dropped.contains(&kept_items.item_id), "{dropped:?}");
        assert!(rig.state.open_containers.is_empty());
        assert!(rig.state.players[&rig.player].open.is_none());

        // The survivor now opens as a plain 27-slot chest.
        let drains = rig.open(kept);
        assert_eq!(opened(&drains), Some((2, "Chest".to_owned())));
        assert_eq!(contents(&drains).len(), 27 + 36);
    }
}

#[test]
fn sneak_use_places_against_chest_instead_of_opening_it() {
    let mut rig = Rig::new();
    rig.double_chest(&[], &[]);
    let dirt = item(&rig.state, "minecraft:dirt", 2);
    rig.state
        .players
        .get_mut(&rig.player)
        .unwrap()
        .inventory
        .slots[0] = dirt;
    rig.input(PlayerInput::Sneak {
        connection: ConnectionId(1),
        sneaking: true,
    });
    assert!(opened(&rig.open(rig.left)).is_none());
    assert_eq!(rig.state.players[&rig.player].inventory.slots[0].count, 1);
    assert_eq!(
        rig.state
            .world
            .block_at(rig.left.x, rig.left.y + 1, rig.left.z),
        Some(block(&rig.state, "minecraft:dirt", &[]))
    );
}

#[test]
fn either_chest_half_obstruction_blocks_open_but_barrel_does_not() {
    let mut rig = Rig::new();
    rig.double_chest(&[], &[]);
    let stone = block(&rig.state, "minecraft:stone", &[]);
    rig.state
        .world
        .set_block(rig.right.x, rig.right.y + 1, rig.right.z, stone);
    rig.state.world.fold_overlay();
    assert!(opened(&rig.open(rig.left)).is_none());
    let barrel = block(&rig.state, "minecraft:barrel", &[]);
    rig.state
        .world
        .set_block(rig.right.x, rig.right.y, rig.right.z, barrel);
    rig.state.world.fold_overlay();
    assert!(opened(&rig.open(rig.right)).is_some());
}

#[test]
fn shulker_lid_obstruction_respects_facing_and_half_block_sweep() {
    for (facing, delta) in [
        ("up", (0, 1, 0)),
        ("north", (0, 0, -1)),
        ("east", (1, 0, 0)),
    ] {
        let mut rig = Rig::new();
        let shulker = block(&rig.state, "minecraft:shulker_box", &[("facing", facing)]);
        let stone = block(&rig.state, "minecraft:stone", &[]);
        let pos = rig.left;
        let obstruction = BlockPos {
            x: pos.x + delta.0,
            y: pos.y + delta.1,
            z: pos.z + delta.2,
        };
        rig.state.world.set_block(pos.x, pos.y, pos.z, shulker);
        rig.state
            .world
            .set_block(obstruction.x, obstruction.y, obstruction.z, stone);
        rig.state.world.fold_overlay();
        assert!(opened(&rig.open(pos)).is_none(), "{facing}");
        rig.state.world.set_block(
            obstruction.x,
            obstruction.y,
            obstruction.z,
            rig.state.registry.states.air,
        );
        rig.state.world.fold_overlay();
        assert!(opened(&rig.open(pos)).is_some(), "{facing}");
    }
}

/// Evict the chunks of `halves` from residency, keeping the rest desired.
fn evict_halves(rig: &mut Rig, halves: &[BlockPos]) {
    let mut want = rig.state.desired_chunks();
    for half in halves {
        let chunk = crate::boundary::ChunkPos {
            x: half.x.div_euclid(16),
            z: half.z.div_euclid(16),
        };
        rig.state.world.finish_inhabited_tick(rig.state.tick + 1);
        rig.state
            .world
            .set_active_chunks(Default::default(), rig.state.tick + 1);
        rig.state.world.capture_dirty(&Default::default());
        rig.state
            .world
            .mark_flushed(&[(chunk, rig.state.world.storage_revision(chunk))]);
        want.remove(&chunk);
    }
    assert!(!rig.state.world.evict_outside(&want).is_empty());
    for half in halves {
        assert_eq!(rig.block_at(*half), None, "half at {half:?} is evicted");
    }
}

/// A reserved refusal with a cold half must close the menu, never resend it:
/// a 27-real-plus-27-empty image, or records of the cold half from the overlay,
/// would tell the client a lie about custody. `open_left` selects which half the
/// menu is anchored on; `cold` names the halves whose chunks are evicted.
fn reserved_refusal_with_a_cold_half(open_left: bool, cold: [bool; 2]) -> Rig {
    let mut rig = Rig::new();
    // Put the halves across a chunk boundary so they evict separately.
    rig.left.x = rig.left.x.div_euclid(16) * 16 + 15;
    rig.right.x = rig.left.x + 1;
    let slot = rig.state.entities.slot_of(rig.player).unwrap();
    rig.state.entities.set_pos(
        slot,
        [
            f64::from(rig.left.x),
            f64::from(Y + 1),
            f64::from(rig.left.z) + 2.0,
        ],
    );
    let diamond = item(&rig.state, "minecraft:diamond", 3);
    let gold = item(&rig.state, "minecraft:gold_ingot", 2);
    rig.double_chest(std::slice::from_ref(&diamond), std::slice::from_ref(&gold));
    rig.open(if open_left { rig.left } else { rig.right });
    let window = rig.state.players[&rig.player].open.as_ref().unwrap().window;
    // A cursor stack the close must return to the player's inventory.
    rig.state
        .players
        .get_mut(&rig.player)
        .unwrap()
        .open
        .as_mut()
        .unwrap()
        .carried = item(&rig.state, "minecraft:emerald", 2);
    let cold_halves: Vec<BlockPos> = [rig.left, rig.right]
        .into_iter()
        .zip(cold)
        .filter_map(|(half, cold)| cold.then_some(half))
        .collect();
    evict_halves(&mut rig, &cold_halves);
    let effects = crate::tick::inventory_transition_refused(&mut rig.state, rig.player);
    let player = &rig.state.players[&rig.player];
    assert!(
        !effects.changes.iter().any(|change| matches!(
            change,
            PlayerChange::MenuContents { window: sent, .. } if *sent == window
        )),
        "a cold half must not resend the menu: {:?}",
        effects.changes
    );
    let connection = player.connection;
    assert!(
        rig.state.outbox.get(&connection).is_some_and(|queue| queue
            .iter()
            .any(|change| matches!(change, PlayerChange::MenuClosed { window: closed } if *closed == window))),
        "the refusal closes window {window}: {:?}",
        rig.state.outbox.get(&connection)
    );
    assert!(
        player.open.is_none(),
        "the cold-half refusal closes the menu"
    );
    assert!(!rig.state.open_containers.contains(&rig.player));
    // The window-0 resync rolls back predictions (NB2).
    assert!(
        effects
            .changes
            .iter()
            .any(|change| matches!(change, PlayerChange::MenuContents { window: 0, .. })),
        "the refusal resyncs the player's inventory: {:?}",
        effects.changes
    );
    rig
}

#[test]
fn integrity_reserved_refusal_with_a_cold_partner_closes_the_menu() {
    let rig = reserved_refusal_with_a_cold_half(true, [false, true]);
    // The close returns the cursor stack to the player's inventory.
    let emerald = rig
        .state
        .registry
        .items
        .id_of(&mc_data::Identifier::parse("minecraft:emerald").expect("id"))
        .expect("emerald");
    let carried: i32 = rig.state.players[&rig.player]
        .inventory
        .slots
        .iter()
        .filter(|stack| stack.item_id == emerald)
        .map(|stack| stack.count)
        .sum();
    assert_eq!(carried, 2, "the cursor stack returns to the inventory");
    assert_eq!(rig.storage(rig.left).unwrap()[0].count, 3);
}

#[test]
fn integrity_reserved_refusal_with_a_cold_open_half_closes_the_menu() {
    // The menu is anchored on the half whose chunk is cold; the partner is
    // resident. The cold check must not depend on the partner position.
    reserved_refusal_with_a_cold_half(false, [false, true]);
}

#[test]
fn integrity_reserved_refusal_with_both_halves_cold_closes_the_menu() {
    reserved_refusal_with_a_cold_half(true, [true, true]);
}

/// An external custody change while the menu's partner half is cold must close
/// the viewer's menu instead of republishing an image whose cold half reads
/// empty: the click, recipe and refusal paths make the same residency check,
/// and this path (block log, command loot, plugin inventory writes) runs while
/// a viewer still has the menu open. `open_left` mirrors the case; the helper
/// always evicts the partner of the anchor.
fn refreshed_with_a_cold_partner(open_left: bool) -> Rig {
    let mut rig = Rig::new();
    // Put the halves across a chunk boundary so they evict separately.
    rig.left.x = rig.left.x.div_euclid(16) * 16 + 15;
    rig.right.x = rig.left.x + 1;
    let slot = rig.state.entities.slot_of(rig.player).unwrap();
    rig.state.entities.set_pos(
        slot,
        [
            f64::from(rig.left.x),
            f64::from(Y + 1),
            f64::from(rig.left.z) + 2.0,
        ],
    );
    let diamond = item(&rig.state, "minecraft:diamond", 3);
    let gold = item(&rig.state, "minecraft:gold_ingot", 2);
    rig.double_chest(std::slice::from_ref(&diamond), std::slice::from_ref(&gold));
    rig.open(if open_left { rig.left } else { rig.right });
    let window = rig.state.players[&rig.player].open.as_ref().unwrap().window;
    let connection = rig.state.players[&rig.player].connection;
    // The partner half goes cold while the menu stays open.
    let partner = if open_left { rig.right } else { rig.left };
    evict_halves(&mut rig, &[partner]);
    let anchor = if open_left { rig.left } else { rig.right };
    crate::tick::refresh_container_viewers(&mut rig.state, anchor);
    let queue = rig
        .state
        .outbox
        .get(&connection)
        .cloned()
        .unwrap_or_default();
    assert!(
        !queue.iter().any(|change| matches!(
            change,
            PlayerChange::MenuContents { window: sent, .. } if *sent == window
        )),
        "a cold half must not be republished as a partial image: {queue:?}"
    );
    assert!(
        queue.iter().any(|change| matches!(
            change,
            PlayerChange::MenuClosed { window: closed } if *closed == window
        )),
        "the refresh closes window {window}: {queue:?}"
    );
    assert!(
        queue
            .iter()
            .any(|change| matches!(change, PlayerChange::MenuContents { window: 0, .. })),
        "the close resyncs the player's inventory: {queue:?}"
    );
    rig
}

#[test]
fn external_custody_refresh_with_a_cold_partner_closes_the_menu() {
    let rig = refreshed_with_a_cold_partner(true);
    assert!(
        rig.state.players[&rig.player].open.is_none(),
        "the cold-partner refresh closes the menu"
    );
    assert!(!rig.state.open_containers.contains(&rig.player));
}

/// The residual the row names: the menu is anchored on the half whose own
/// chunk goes cold while the partner stays resident. `container_cells` of the
/// cold half resolves to itself, so a custody refresh of the resident partner
/// never matched the viewer and the menu kept the old image until the first
/// click closed it. A refresh must close it instead.
#[test]
fn external_custody_refresh_closes_a_menu_anchored_on_the_cold_half() {
    let mut rig = Rig::new();
    // Put the halves across a chunk boundary so they evict separately.
    rig.left.x = rig.left.x.div_euclid(16) * 16 + 15;
    rig.right.x = rig.left.x + 1;
    let slot = rig.state.entities.slot_of(rig.player).unwrap();
    rig.state.entities.set_pos(
        slot,
        [
            f64::from(rig.left.x),
            f64::from(Y + 1),
            f64::from(rig.left.z) + 2.0,
        ],
    );
    let diamond = item(&rig.state, "minecraft:diamond", 3);
    rig.double_chest(std::slice::from_ref(&diamond), &[]);
    // The menu is anchored on the half that will go cold.
    rig.open(rig.left);
    let window = rig.state.players[&rig.player].open.as_ref().unwrap().window;
    let connection = rig.state.players[&rig.player].connection;
    let anchor = rig.left;
    evict_halves(&mut rig, &[anchor]);
    // The resident partner's custody change is the only refresh this menu gets.
    crate::tick::refresh_container_viewers(&mut rig.state, rig.right);
    let queue = rig
        .state
        .outbox
        .get(&connection)
        .cloned()
        .unwrap_or_default();
    assert!(
        queue.iter().any(|change| matches!(
            change,
            PlayerChange::MenuClosed { window: closed } if *closed == window
        )),
        "the refresh closes a menu anchored on the cold half: {queue:?}"
    );
    assert!(
        !queue.iter().any(|change| matches!(
            change,
            PlayerChange::MenuContents { window: sent, .. } if *sent == window
        )),
        "the closed window is never republished: {queue:?}"
    );
    assert!(
        rig.state.players[&rig.player].open.is_none(),
        "the cold anchor closes the menu"
    );
    assert!(!rig.state.open_containers.contains(&rig.player));
}

#[test]
fn external_custody_refresh_with_a_cold_partner_of_a_right_anchor_closes_the_menu() {
    // The mirror of the case above: the menu is anchored on the right half and
    // the left half — its partner — goes cold. A refresh of the resident half
    // then closes the menu because its imaged cells include the cold partner;
    // a viewer whose own anchor went cold is closed by the anchor test
    // (`external_custody_refresh_closes_a_menu_anchored_on_the_cold_half`).
    let rig = refreshed_with_a_cold_partner(false);
    assert!(rig.state.players[&rig.player].open.is_none());
    assert!(!rig.state.open_containers.contains(&rig.player));
}

#[test]
fn opening_named_chest_and_barrel_uses_saved_custom_name_and_keeps_slots() {
    let mut rig = Rig::new();
    let named_chest = rig.left;
    let named_barrel = rig.right;
    let plain_chest = BlockPos {
        x: rig.left.x + 2,
        y: rig.left.y,
        z: rig.left.z,
    };
    let plain_barrel = BlockPos {
        x: rig.left.x + 3,
        y: rig.left.y,
        z: rig.left.z,
    };
    let chest_state = chest(&rig.state, "single");
    let barrel_state = block(&rig.state, "minecraft:barrel", &[("facing", "north")]);
    for (pos, state) in [
        (named_chest, chest_state),
        (named_barrel, barrel_state),
        (plain_chest, chest_state),
        (plain_barrel, barrel_state),
    ] {
        rig.state.world.set_block(pos.x, pos.y, pos.z, state);
    }
    rig.state.world.fold_overlay();
    let image = |pos: BlockPos, id: &str, custom_name: Option<mc_nbt::Tag>| {
        let mut fields = vec![
            ("id".to_owned(), mc_nbt::Tag::String(id.to_owned())),
            ("x".to_owned(), mc_nbt::Tag::Int(pos.x)),
            ("y".to_owned(), mc_nbt::Tag::Int(pos.y)),
            ("z".to_owned(), mc_nbt::Tag::Int(pos.z)),
        ];
        if let Some(name) = custom_name {
            fields.push(("CustomName".to_owned(), name));
        }
        let mut bytes = Vec::new();
        mc_nbt::write_network(&mut bytes, &mc_nbt::Tag::Compound(fields)).unwrap();
        bytes
    };
    rig.state.world.set_opaque_block_entity(
        named_chest,
        Some(image(
            named_chest,
            "minecraft:chest",
            Some(mc_nbt::Tag::String("Emerald Vault".to_owned())),
        )),
    );
    rig.state.world.set_opaque_block_entity(
        named_barrel,
        Some(image(
            named_barrel,
            "minecraft:barrel",
            Some(mc_nbt::Tag::Compound(vec![
                (
                    "text".to_owned(),
                    mc_nbt::Tag::String("Field Barrel".to_owned()),
                ),
                ("color".to_owned(), mc_nbt::Tag::String("gold".to_owned())),
            ])),
        )),
    );
    rig.state.world.set_opaque_block_entity(
        plain_chest,
        Some(image(plain_chest, "minecraft:chest", None)),
    );
    rig.state.world.set_opaque_block_entity(
        plain_barrel,
        Some(image(plain_barrel, "minecraft:barrel", None)),
    );
    let diamond = item(&rig.state, "minecraft:diamond", 4);
    let dirt = item(&rig.state, "minecraft:dirt", 7);
    for (pos, stack) in [(named_chest, diamond.clone()), (named_barrel, dirt.clone())] {
        let mut slots = vec![mc_data::ItemStack::EMPTY; 27];
        slots[5] = stack;
        rig.state.block_entities.insert(
            (pos.x, pos.y, pos.z),
            BlockEntityState {
                slots,
                furnace: None,
            },
        );
    }
    let mut open = |pos: BlockPos, expected: &str| {
        let drains = rig.open(pos);
        assert_eq!(opened(&drains), Some((2, expected.to_owned())));
        let slots = contents(&drains);
        assert_eq!(slots.len(), 27 + 36);
        let window = rig.state.players[&rig.player].open.as_ref().unwrap().window;
        rig.input(PlayerInput::ContainerClose {
            connection: ConnectionId(1),
            window,
        });
        slots
    };
    assert_eq!(open(named_chest, "Emerald Vault")[5], Some(diamond.clone()));
    assert_eq!(open(named_barrel, "Field Barrel")[5], Some(dirt.clone()));
    assert_eq!(open(plain_chest, "Chest")[5], None);
    assert_eq!(open(plain_barrel, "Barrel")[5], None);
}

#[test]
fn placing_renamed_chest_and_barrel_preserves_name_for_open() {
    let mut rig = Rig::new();
    for (item_name, dx, expected) in [
        ("minecraft:chest", -2, "Placed Vault"),
        ("minecraft:barrel", 2, "Placed Barrel"),
    ] {
        let floor = BlockPos {
            x: rig.left.x + dx,
            y: Y,
            z: rig.left.z,
        };
        rig.state
            .players
            .get_mut(&rig.player)
            .unwrap()
            .inventory
            .slots[0] = item(&rig.state, item_name, 1).with_custom_name(expected);
        rig.input(PlayerInput::UseItemOn {
            connection: ConnectionId(1),
            hand: Hand::Main,
            position: floor,
            face: 1,
            cursor: [0.5, 1.0, 0.5],
            sequence: 1,
        });
        let pos = BlockPos {
            x: floor.x,
            y: Y + 1,
            z: floor.z,
        };
        assert!(rig.block_at(pos).is_some(), "{expected} placed");
        let bytes = &rig
            .state
            .world
            .chunk(crate::boundary::ChunkPos {
                x: pos.x.div_euclid(16),
                z: pos.z.div_euclid(16),
            })
            .expect("resident chunk")
            .block_entities[&pos];
        let mc_nbt::Tag::Compound(fields) = mc_nbt::read_network(&mut bytes.as_slice()).unwrap()
        else {
            panic!("{expected} block entity is a compound");
        };
        assert_eq!(
            mc_data::item_nbt::field(&fields, "CustomName"),
            Some(&mc_nbt::Tag::Compound(vec![(
                "text".into(),
                mc_nbt::Tag::String(expected.into())
            )]))
        );
        let drains = rig.open(pos);
        assert_eq!(opened(&drains), Some((2, expected.to_owned())));
        let window = rig.state.players[&rig.player].open.as_ref().unwrap().window;
        rig.input(PlayerInput::ContainerClose {
            connection: ConnectionId(1),
            window,
        });
    }
}
