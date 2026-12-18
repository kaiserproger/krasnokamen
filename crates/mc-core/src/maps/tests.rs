use super::*;
use crate::boundary::{ChangeSet, PlayerChange};
use crate::dimensions::Dimension;
use crate::maps::{Maps, SavedMap};
use mc_domain::Hand;
use mc_inventory::cartography::map_id;

#[path = "deposit_tests.rs"]
mod deposit_tests;

#[test]
fn framed_waypoints_survive_nbt_roundtrip() {
    // MAP-FRAME-WAYPOINT-PERSISTENCE: retained markers save/load.
    let mut map = SavedMap::new([0, 0], 0, Dimension::Overworld).unwrap();
    map.frame_markers.push((10, 20, 90));
    let tag = crate::maps::nbt::to_tag(&map).unwrap();
    let loaded = crate::maps::nbt::from_tag(&tag).unwrap();
    assert_eq!(loaded.frame_markers, vec![(10, 20, 90)]);
}

#[test]
fn inventory_map_markers_include_each_distinct_map_id() {
    let mut state = test_state();
    let alice = join(&mut state, 1, "alice");
    let bob = join(&mut state, 2, "bob");
    let first = state
        .maps
        .allocate(SavedMap::new([0, 0], 0, Dimension::Overworld).unwrap())
        .unwrap();
    let second = state
        .maps
        .allocate(SavedMap::new([0, 0], 0, Dimension::Overworld).unwrap())
        .unwrap();
    let first_stack = crate::maps::filled_map(&state, first).unwrap();
    let second_stack = crate::maps::filled_map(&state, second).unwrap();
    state.players.get_mut(&alice).unwrap().inventory.slots[0] = second_stack.clone();
    state.players.get_mut(&bob).unwrap().inventory.slots[10] = first_stack;
    state.players.get_mut(&bob).unwrap().inventory.slots[11] = second_stack;
    state.outbox.clear();
    state.tick = 10;
    crate::maps::tick(&mut state);
    let updates = &state.outbox[&ConnectionId(1)];
    let update = updates
        .iter()
        .find_map(|change| match change {
            PlayerChange::Map { update } if update.id == second => Some(update),
            _ => None,
        })
        .unwrap();
    assert_eq!(
        update
            .markers
            .iter()
            .filter(|marker| marker.kind == 0)
            .count(),
        2
    );
}

#[test]
fn carved_pumpkin_hides_carrier_marker_from_other_players() {
    let mut state = test_state();
    let alice = join(&mut state, 1, "alice");
    let bob = join(&mut state, 2, "bob");
    let id = state
        .maps
        .allocate(SavedMap::new([0, 0], 0, Dimension::Overworld).unwrap())
        .unwrap();
    let map = crate::maps::filled_map(&state, id).unwrap();
    state.players.get_mut(&alice).unwrap().inventory.slots[0] = map.clone();
    state.players.get_mut(&bob).unwrap().inventory.slots[10] = map;
    let pumpkin = state
        .registry
        .items
        .id_of(&mc_data::Identifier::parse("minecraft:carved_pumpkin").unwrap())
        .unwrap();
    state.players.get_mut(&bob).unwrap().inventory.slots[39] = mc_data::ItemStack::new(pumpkin, 1);
    state.outbox.clear();
    state.tick = 10;
    crate::maps::tick(&mut state);
    let count = |connection| {
        state.outbox[&ConnectionId(connection)]
            .iter()
            .find_map(|change| match change {
                PlayerChange::Map { update } if update.id == id => Some(
                    update
                        .markers
                        .iter()
                        .filter(|marker| marker.kind == 0)
                        .count(),
                ),
                _ => None,
            })
            .unwrap()
    };
    assert_eq!(count(1), 1, "observer must not see pumpkin carrier");
    assert_eq!(count(2), 2, "carrier still sees own marker");
}

#[test]
fn framed_and_pocket_maps_do_not_explore_until_held() {
    let mut state = test_state();
    let player = join(&mut state, 1, "mapper");
    let slot = state.entities.slot_of(player).unwrap();
    state.config_view_distance = 1;
    state.entities.set_pos(slot, [6.5, 65.0, 8.5]);
    state.world.set_block(8, 65, 8, state.registry.states.stone);
    state.world.set_block(7, 65, 8, state.registry.states.air);
    state.world.fold_overlay();
    let id = state
        .maps
        .allocate(SavedMap::new([0, 0], 0, Dimension::Overworld).unwrap())
        .unwrap();
    let map = crate::maps::filled_map(&state, id).unwrap();
    let frame = crate::item_frame::spawn(
        &mut state,
        crate::boundary::BlockPos { x: 7, y: 65, z: 8 },
        4,
        false,
        map.clone(),
    )
    .expect("supported frame");
    state.players.get_mut(&player).unwrap().inventory.slots[10] = map.clone();
    state.tick = 10;
    crate::maps::tick(&mut state);
    assert!(state.entities.slot_of(frame).is_some());
    assert!(
        !state.maps.cursors.contains_key(&id),
        "pocket and framed copies must not explore"
    );
    state.players.get_mut(&player).unwrap().inventory.slots[0] = map;
    state.tick = 15;
    crate::maps::tick(&mut state);
    assert!(
        state.maps.cursors.contains_key(&id),
        "held map must explore"
    );
    assert!(!state.maps.records[&id].frame_markers.is_empty());
    state.entities.set_pos(slot, [40.0, 65.0, 8.5]);
    state.outbox.clear();
    state.tick = 20;
    crate::maps::tick(&mut state);
    let update = state.outbox[&ConnectionId(1)]
        .iter()
        .find_map(|change| match change {
            PlayerChange::Map { update } if update.id == id => Some(update),
            _ => None,
        })
        .unwrap();
    assert!(
        update.markers.iter().any(|marker| marker.kind == 1),
        "distant frame waypoint disappeared"
    );
}

#[test]
fn water_map_pixels_keep_water_color_and_distinguish_depth() {
    let mut state = test_state();
    let player = join(&mut state, 1, "mapper");
    let slot = state.entities.slot_of(player).unwrap();
    let pos = state.entities.pos(slot);
    let (x, z) = (pos[0].floor() as i32, pos[2].floor() as i32);
    let id = state
        .maps
        .allocate(SavedMap::new([x, z], 0, Dimension::Overworld).unwrap())
        .unwrap();
    state.players.get_mut(&player).unwrap().inventory.slots[0] =
        crate::maps::filled_map(&state, id).unwrap();
    let water = state.registry.states.water;
    let stone = state.registry.states.stone;
    for dx in 0..=1 {
        state.world.set_block(x + dx, 100, z, stone);
        for y in 101..=if dx == 0 { 101 } else { 104 } {
            state.world.set_block(x + dx, y, z, water);
        }
    }
    state.world.set_block(x + 2, 100, z, stone);
    state.world.set_block(x + 2, 100, z - 1, stone);
    state.world.set_block(x + 3, 102, z, stone);
    state.world.set_block(x + 3, 100, z - 1, stone);
    let map = &state.maps.records[&id];
    let index = ((z - map.center[1] + 64) * 128 + x - map.center[0] + 64) as usize;
    state.maps.cursors.insert(id, index);
    state.tick = 10;
    crate::maps::tick(&mut state);
    let colors = &state.maps.records[&id].colors;
    let water_color = state.registry.map_colors[water as usize];
    assert_eq!(colors[index] / 4, water_color);
    assert_eq!(colors[index + 1] / 4, water_color);
    assert_ne!(
        colors[index],
        colors[index + 1],
        "water depth must change shade"
    );
    assert_eq!(
        colors[index + 2] / 4,
        state.registry.map_colors[stone as usize]
    );
    assert_eq!(
        colors[index + 3] / 4,
        state.registry.map_colors[stone as usize]
    );
    assert_ne!(
        colors[index + 2],
        colors[index + 3],
        "height must change shade"
    );
}

#[test]
fn nether_map_noise_uses_vanilla_colors_not_roof_blocks() {
    let mut state = test_state();
    let player = join(&mut state, 1, "mapper");
    state.dimension = Dimension::Nether;
    let slot = state.entities.slot_of(player).unwrap();
    let pos = state.entities.pos(slot);
    let (x, z) = (pos[0].floor() as i32, pos[2].floor() as i32);
    let id = state
        .maps
        .allocate(SavedMap::new([x, z], 0, Dimension::Nether).unwrap())
        .unwrap();
    state.players.get_mut(&player).unwrap().inventory.slots[0] =
        crate::maps::filled_map(&state, id).unwrap();
    let map = &state.maps.records[&id];
    let index = ((z - map.center[1] + 64) * 128 + x - map.center[0] + 64) as usize;
    state.maps.cursors.insert(id, index);
    state.tick = 10;
    crate::maps::tick(&mut state);
    let colors = state.maps.records[&id].colors[index..index + 32].to_vec();
    let stone = state.registry.map_colors[state.registry.states.stone as usize];
    let dirt = state.registry.map_colors[state.registry.states.dirt as usize];
    assert!(
        colors
            .iter()
            .all(|color| *color / 4 == stone || *color / 4 == dirt)
    );
    state
        .world
        .set_block(x, 200, z, state.registry.states.stone);
    state.maps.cursors.insert(id, index);
    state.tick = 15;
    crate::maps::tick(&mut state);
    assert_eq!(&state.maps.records[&id].colors[index..index + 32], &colors);
}

#[test]
fn named_banner_marker_reaches_friend_copy_after_checkpoint() {
    use mc_inventory::{ClickMode, MenuKind};

    let mut state = test_state();
    let alice = join(&mut state, 1, "mapper");
    let bob = join(&mut state, 2, "friend");
    let slot = state.entities.slot_of(alice).unwrap();
    state.entities.set_pos(slot, [6.5, 65.0, 8.5]);
    state.world.set_block(8, 64, 8, state.registry.states.stone);
    state.world.fold_overlay();

    let banner_id = state
        .registry
        .items
        .id_of(&mc_data::Identifier::parse("minecraft:white_banner").unwrap())
        .unwrap();
    state.players.get_mut(&alice).unwrap().game_mode = crate::commands::GameMode::Creative;
    let registry = Arc::clone(&state.registry);
    let player = state.players.get_mut(&alice).unwrap();
    player.open_menu(&registry.item_rules(), MenuKind::Anvil, "Anvil".into(), &[]);
    let menu = player.open.as_mut().unwrap();
    menu.grid[0] = mc_data::ItemStack::new(banner_id, 1);
    let window = menu.window;
    run_tick(
        &mut state,
        &[PlayerInput::RenameItem {
            connection: ConnectionId(1),
            name: "Home harbor".into(),
        }],
    );
    let revision = state.players[&alice].open.as_ref().unwrap().state_id;
    run_tick(
        &mut state,
        &[PlayerInput::ContainerClick {
            connection: ConnectionId(1),
            window,
            state_id: revision,
            slot: 2,
            button: 0,
            mode: ClickMode::Pickup,
        }],
    );
    let renamed = std::mem::take(
        &mut state
            .players
            .get_mut(&alice)
            .unwrap()
            .open
            .as_mut()
            .unwrap()
            .carried,
    );
    assert_eq!(
        renamed.custom_name.as_deref(),
        Some("Home harbor"),
        "anvil rename"
    );
    run_tick(
        &mut state,
        &[PlayerInput::ContainerClose {
            connection: ConnectionId(1),
            window,
        }],
    );
    state.players.get_mut(&alice).unwrap().inventory.slots[0] = renamed;
    run_tick(
        &mut state,
        &[PlayerInput::UseItemOn {
            connection: ConnectionId(1),
            hand: Hand::Main,
            position: crate::boundary::BlockPos { x: 8, y: 64, z: 8 },
            face: 1,
            cursor: [0.5, 1.0, 0.5],
            sequence: 1,
        }],
    );

    let id = state
        .maps
        .allocate(SavedMap::new([0, 0], 0, Dimension::Overworld).unwrap())
        .unwrap();
    state.players.get_mut(&alice).unwrap().inventory.slots[0] =
        crate::maps::filled_map(&state, id).unwrap();
    run_tick(
        &mut state,
        &[PlayerInput::UseItemOn {
            connection: ConnectionId(1),
            hand: Hand::Main,
            position: crate::boundary::BlockPos { x: 8, y: 65, z: 8 },
            face: 1,
            cursor: [0.5; 3],
            sequence: 2,
        }],
    );

    let map_item = state.players[&alice].inventory.slots[0].clone();
    let empty = state
        .registry
        .items
        .id_of(&mc_data::Identifier::parse("minecraft:map").unwrap())
        .unwrap();
    let registry = Arc::clone(&state.registry);
    let player = state.players.get_mut(&alice).unwrap();
    player.open_menu(
        &registry.item_rules(),
        MenuKind::Cartography,
        "Cartography".into(),
        &[],
    );
    let menu = player.open.as_mut().unwrap();
    menu.grid[0] = map_item;
    menu.grid[1] = mc_data::ItemStack::new(empty, 1);
    let (window, revision) = (menu.window, menu.state_id);
    crate::maps::cartography::click(
        &mut state,
        alice,
        (window, revision, 2, 0, ClickMode::Pickup),
        &mut ChangeSet::default(),
    );
    let copy = state.players[&alice].open.as_ref().unwrap().carried.clone();
    assert_eq!(copy.count, 2, "cartography must produce the friend's copy");
    state.players.get_mut(&bob).unwrap().inventory.slots[0] = copy;

    state.outbox.clear();
    state.tick = 10;
    crate::maps::tick(&mut state);
    let label = |state: &TickState, connection| {
        state.outbox[&ConnectionId(connection)]
            .iter()
            .find_map(|change| match change {
                PlayerChange::Map { update } if update.id == id => update
                    .markers
                    .iter()
                    .find(|marker| {
                        marker.kind == crate::maps::decoration_id("banner_white").unwrap()
                    })
                    .and_then(|marker| marker.name.clone()),
                _ => None,
            })
    };
    let before_restart = label(&state, 2);

    let mut globals = std::collections::BTreeMap::new();
    crate::maps::checkpoint(&state.maps.records, state.tick, &mut globals).unwrap();
    let banner_block = state.world.block_at(8, 65, 8).unwrap();
    let mut restarted = test_state();
    restarted.world.set_block(8, 65, 8, banner_block);
    restarted.world.fold_overlay();
    let friend = join(&mut restarted, 2, "friend");
    restarted.maps = Maps::restore(
        crate::maps::recover(&globals).unwrap(),
        crate::maps::sequence(&globals).unwrap(),
    )
    .unwrap();
    restarted.players.get_mut(&friend).unwrap().inventory.slots[0] =
        state.players[&bob].inventory.slots[0].clone();
    restarted.outbox.clear();
    restarted.tick = 10;
    crate::maps::tick(&mut restarted);
    assert_eq!(
        label(&restarted, 2).as_deref(),
        Some("Home harbor"),
        "friend sees name after rejoin"
    );
    assert_eq!(
        before_restart.as_deref(),
        Some("Home harbor"),
        "friend sees banner name"
    );
}

#[test]
fn locked_map_can_toggle_banner_waypoint() {
    let mut state = test_state();
    let player = join(&mut state, 1, "mapper");
    let slot = state.entities.slot_of(player).unwrap();
    state.entities.set_pos(slot, [6.5, 65.0, 8.5]);
    let position = crate::boundary::BlockPos { x: 8, y: 65, z: 8 };
    let banner = state
        .registry
        .blocks
        .block(&mc_data::Identifier::parse("minecraft:white_banner").unwrap())
        .unwrap()
        .default
        .0;
    state.world.set_block(8, 64, 8, state.registry.states.stone);
    state.world.set_block(8, 65, 8, banner);
    state.world.fold_overlay();
    let mut map = SavedMap::new([0, 0], 0, Dimension::Overworld).unwrap();
    map.locked = true;
    let id = state.maps.allocate(map).unwrap();
    state.players.get_mut(&player).unwrap().inventory.slots[0] =
        crate::maps::filled_map(&state, id).unwrap();
    let click = PlayerInput::UseItemOn {
        connection: ConnectionId(1),
        hand: Hand::Main,
        position,
        face: 1,
        cursor: [0.5, 0.5, 0.5],
        sequence: 1,
    };
    run_tick(&mut state, std::slice::from_ref(&click));
    assert_eq!(state.maps.records[&id].banners.len(), 1);
    run_tick(&mut state, &[click]);
    assert!(state.maps.records[&id].banners.is_empty());
}

#[test]
fn revisiting_destroyed_banner_removes_its_map_waypoint() {
    let mut state = test_state();
    let player = join(&mut state, 1, "mapper");
    state.players.get_mut(&player).unwrap().game_mode = crate::commands::GameMode::Creative;
    let slot = state.entities.slot_of(player).unwrap();
    state.entities.set_pos(slot, [6.5, 65.0, 8.5]);
    let position = crate::boundary::BlockPos { x: 8, y: 65, z: 8 };
    let banner = state
        .registry
        .blocks
        .block(&mc_data::Identifier::parse("minecraft:white_banner").unwrap())
        .unwrap()
        .default
        .0;
    state.world.set_block(8, 64, 8, state.registry.states.stone);
    state.world.set_block(8, 65, 8, banner);
    state.world.fold_overlay();
    let id = state
        .maps
        .allocate(SavedMap::new([0, 0], 0, Dimension::Overworld).unwrap())
        .unwrap();
    state.players.get_mut(&player).unwrap().inventory.slots[0] =
        crate::maps::filled_map(&state, id).unwrap();
    run_tick(
        &mut state,
        &[PlayerInput::UseItemOn {
            connection: ConnectionId(1),
            hand: Hand::Main,
            position,
            face: 1,
            cursor: [0.5, 0.5, 0.5],
            sequence: 1,
        }],
    );
    assert_eq!(state.maps.records[&id].banners.len(), 1);
    run_tick(
        &mut state,
        &[PlayerInput::Dig {
            connection: ConnectionId(1),
            position,
            action: DigAction::Start,
            face: 0,
            sequence: 2,
        }],
    );
    assert_eq!(
        state.world.block_at(8, 65, 8),
        Some(state.registry.states.air)
    );
    state.tick = 10;
    crate::maps::tick(&mut state);
    assert!(state.maps.records[&id].banners.is_empty());
}

#[test]
fn saved_maps_creation_grid_colors_and_checkpoint_restart() {
    let mut state = test_state();
    let actor = join(&mut state, 1, "mapper");
    let empty = state
        .registry
        .items
        .id_of(&mc_data::Identifier::parse("minecraft:map").unwrap())
        .unwrap();
    state.players.get_mut(&actor).unwrap().inventory.slots[0] = mc_data::ItemStack::new(empty, 1);
    let mut changes = ChangeSet::default();
    assert!(crate::maps::use_empty(
        &mut state,
        actor,
        Hand::Main,
        &mut changes
    ));
    let id = map_id(&state.players[&actor].inventory.slots[0]).unwrap();
    assert_eq!(id, 0);
    let slot = state.entities.slot_of(actor).unwrap();
    let pos = state.entities.pos(slot);
    let map = &state.maps.records[&id];
    assert_eq!(
        map.center,
        SavedMap::new([pos[0] as i32, pos[2] as i32], 0, Dimension::Overworld)
            .unwrap()
            .center
    );
    let x = pos[0].floor() as i32;
    let z = pos[2].floor() as i32;
    let index = ((z - map.center[1] + 64) * 128 + x - map.center[0] + 64) as usize;
    let stone = state.registry.states.stone;
    // Same height to the north: flat shade (base + 1), not a lit slope.
    state.world.set_block(x, 100, z, stone);
    state.world.set_block(x, 100, z - 1, stone);
    state.maps.cursors.insert(id, index);
    state.tick = 10;
    crate::maps::tick(&mut state);
    assert_eq!(
        state.maps.records[&id].colors[index],
        state.registry.map_colors[stone as usize] * 4 + 1
    );
    let mut globals = std::collections::BTreeMap::new();
    crate::maps::checkpoint(&state.maps.records, state.tick, &mut globals).unwrap();
    let mut restored = Maps::restore(
        crate::maps::recover(&globals).unwrap(),
        crate::maps::sequence(&globals).unwrap(),
    )
    .unwrap();
    assert_eq!(restored.records, state.maps.records);
    assert_eq!(
        restored
            .allocate(SavedMap::new([0, 0], 0, Dimension::Overworld).unwrap())
            .unwrap(),
        1
    );
}

#[test]
fn saved_maps_grid_negative_edges_and_exploration_target() {
    assert_eq!(
        SavedMap::new([-65, -64], 0, Dimension::Overworld)
            .unwrap()
            .center,
        [-128, 0]
    );
    assert_eq!(
        SavedMap::new([64, 63], 0, Dimension::Overworld)
            .unwrap()
            .center,
        [128, 0]
    );
    let mut state = test_state();
    let destination = [1320, 64, -2432];
    let stack = crate::maps::create_exploration_map(
        &mut state,
        destination,
        Dimension::Overworld,
        "minecraft:mansion",
        2,
    )
    .unwrap();
    let map = &state.maps.records[&map_id(&stack).unwrap()];
    let marker = &map.decorations["destination"];
    assert_eq!(
        [marker.x, marker.z],
        [f64::from(destination[0]), f64::from(destination[2])]
    );
    assert_eq!(marker.kind, "minecraft:mansion");
    let tag = crate::maps::nbt::to_tag(map).unwrap();
    let decoded = crate::maps::nbt::from_tag(&tag).unwrap();
    assert_eq!(decoded.center, map.center);
    assert_eq!(decoded.colors, map.colors);
    let mut malformed = (**map).clone();
    malformed.colors.pop();
    assert!(malformed.validate().is_err());
}

struct ExplorerWorld {
    terrain: Arc<dyn mc_world::ChunkGenerator>,
    chest: u32,
    table: mc_data::Identifier,
    gate: parking_lot::Mutex<std::sync::mpsc::Receiver<()>>,
}
impl mc_world::ChunkGenerator for ExplorerWorld {
    fn generate(&self, pos: ChunkPos) -> mc_world::Chunk {
        let mut chunk = self.terrain.generate(pos);
        if pos == (ChunkPos { x: 0, z: 0 }) {
            chunk.set_block(0, 80, 0, mc_world::BlockStateId(self.chest));
            chunk.chests.insert(
                mc_world::BlockPos { x: 0, y: 80, z: 0 },
                mc_world::ChestBlockEntity {
                    loot_table: Some(self.table.clone()),
                    loot_seed: 17,
                    ..Default::default()
                },
            );
        }
        chunk
    }
    fn structure_candidates_in_ring(
        &self,
        _: &[mc_data::Identifier],
        _: (i32, i32),
        ring: u32,
    ) -> Vec<ChunkPos> {
        if ring == 0 {
            vec![ChunkPos { x: 20, z: 0 }]
        } else {
            Vec::new()
        }
    }
    fn structure_sites_in_region(
        &self,
        _: (i32, i32),
        _: (i32, i32),
    ) -> Vec<mc_world::chunk::GeneratedStructureSite> {
        self.gate.lock().recv().unwrap();
        ["minecraft:monument", "minecraft:trial_chambers"]
            .into_iter()
            .map(|name| mc_world::chunk::GeneratedStructureSite {
                structure: mc_data::Identifier::parse(name).unwrap(),
                position: mc_world::BlockPos {
                    x: 328,
                    y: 64,
                    z: 8,
                },
                start_chunk: (20, 0),
            })
            .collect()
    }
}
fn explorer_fixture() -> (TickState, std::sync::mpsc::Sender<()>) {
    let mut registry = (*test_registry()).clone();
    let table_id = mc_data::Identifier::parse("minecraft:chests/map_regression").unwrap();
    let table = mc_data::loot::chest_26_1_2::ChestLootTable::compile(table_id.clone(),r#"{
        "type":"minecraft:chest","pools":[{"rolls":1,"entries":[{"type":"minecraft:item","name":"minecraft:map",
        "functions":[{"function":"minecraft:exploration_map","destination":"minecraft:on_ocean_explorer_maps",
        "decoration":"minecraft:monument","zoom":2,"search_radius":100,"skip_existing_chunks":true}]}]}]}"#).unwrap();
    Arc::make_mut(&mut registry.chest_loot).insert(table);
    let chest = registry
        .blocks
        .block(&mc_data::Identifier::parse("minecraft:chest").unwrap())
        .unwrap()
        .default
        .0;
    let registry = Arc::new(registry);
    let base = flat_world(&registry);
    let (send, recv) = std::sync::mpsc::channel();
    let world = ChunkWorld::new(
        42,
        Arc::new(ExplorerWorld {
            terrain: base.generator(),
            chest,
            table: table_id,
            gate: parking_lot::Mutex::new(recv),
        }),
        &registry,
        mc_world::BlockStateId(registry.states.air),
        [0, 81, 0],
        mc_world::OVERWORLD_GEOMETRY,
    );
    let mut state = TickState::new(registry, world, 2, 512);
    join(&mut state, 1, "first");
    join(&mut state, 2, "second");
    (state, send)
}
fn open_input(connection: u64) -> PlayerInput {
    PlayerInput::UseItemOn {
        connection: ConnectionId(connection),
        hand: Hand::Main,
        position: crate::boundary::BlockPos { x: 0, y: 80, z: 0 },
        face: 1,
        cursor: [0.5; 3],
        sequence: 1,
    }
}
fn finish_lookup(state: &mut TickState) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while !state.maps.pending_loot.is_empty() {
        assert!(
            std::time::Instant::now() < deadline,
            "map worker did not complete"
        );
        crate::command_locate::drain(state);
        std::thread::yield_now();
    }
}
#[test]
fn a_released_locate_plan_lets_the_container_open_again() {
    // F2: a metadata error, a wrong-dimension reply and a lost worker all call
    // this same release; each must drop the pending plan so the container is
    // not wedged behind a search that will never answer.
    let (mut state, _gate) = explorer_fixture();
    let cells = [(0, 80, 0)];
    assert!(crate::maps::loot::before_open(
        &mut state,
        ConnectionId(1),
        &open_input(1),
        &cells
    ));
    let key = *state
        .maps
        .pending_loot
        .keys()
        .next()
        .expect("a pending plan");
    let release = crate::command_locate::take_pending_callback_release(&mut state)
        .expect("the queued container search must be releasable");
    release(&mut state, crate::command_locate::LookupFailure::Refused);
    assert!(
        !state.maps.pending_loot.contains_key(&key),
        "a released plan must leave pending_loot"
    );
    assert!(crate::maps::loot::before_open(
        &mut state,
        ConnectionId(1),
        &open_input(1),
        &cells
    ));
    assert_eq!(state.maps.pending_loot.len(), 1, "reopening re-plans");
    assert_eq!(state.maps.next_id, 0, "no map was created");
}

#[test]
fn saved_maps_two_first_opens_one_map_and_wal_restart_never_regenerates() {
    use crate::journal::{JournalWriter, Replay, replay_batches};
    let (mut state, gate) = explorer_fixture();
    let cells = [(0, 80, 0)];
    assert!(crate::maps::loot::before_open(
        &mut state,
        ConnectionId(1),
        &open_input(1),
        &cells
    ));
    assert!(crate::maps::loot::before_open(
        &mut state,
        ConnectionId(2),
        &open_input(2),
        &cells
    ));
    assert_eq!(state.maps.pending_loot.len(), 1);
    assert_eq!(state.maps.next_id, 0);
    gate.send(()).unwrap();
    finish_lookup(&mut state);
    assert_eq!(state.maps.next_id, 1);
    let items = state.block_entities[&(0, 80, 0)].slots.clone();
    assert_eq!(
        items.iter().filter(|item| map_id(item).is_some()).count(),
        1
    );
    let map = &state.maps.records[&0];
    assert_eq!(map.destination, Some([328, 64, 8]));
    let root = tempfile::tempdir().unwrap();
    let checkpoint_tick = state.tick;
    let (output, _, _) = run_tick(&mut state, &[]);
    let entries = crate::core::journal_entries_for_tick(&mut state, &output).unwrap();
    let mut writer = JournalWriter::open_test(root.path(), 1).unwrap();
    writer.append(output.tick, output.tick, &entries).unwrap();
    writer.flush().unwrap();
    drop(writer);
    let batches = crate::journal::read_complete_batches_after_test(
        &root.path().join("journal"),
        checkpoint_tick,
    )
    .unwrap();
    let replay = replay_batches(
        Replay {
            tick: checkpoint_tick,
            ..Default::default()
        },
        &batches,
    );
    assert_eq!(replay.saved_maps.len(), 1);
    assert_eq!(replay.block_entities[&(0, 80, 0)].slots, items);
    let (mut restarted, _gate) = explorer_fixture();
    restarted.maps = Maps::restore(replay.saved_maps, 0).unwrap();
    restarted.block_entities.insert(
        (0, 80, 0),
        crate::tick::BlockEntityState {
            slots: items.clone(),
            furnace: None,
        },
    );
    assert!(!crate::maps::loot::before_open(
        &mut restarted,
        ConnectionId(1),
        &open_input(1),
        &cells
    ));
    assert_eq!(restarted.maps.next_id, 1);
    assert_eq!(restarted.block_entities[&(0, 80, 0)].slots, items);
}
#[test]
fn saved_maps_hopper_deposit_waits_for_the_original_map_and_then_moves_one_item() {
    let (mut state, gate) = explorer_fixture();
    let hopper = mc_world::BlockPos { x: 1, y: 80, z: 0 };
    let block = crate::crafter::tests::block(&state, "hopper", &[("facing", "west")]);
    state.world.set_block(hopper.x, hopper.y, hopper.z, block);
    state.world.fold_overlay();
    crate::redstone::containers::register(&mut state, hopper);
    let stone = crate::crafter::tests::stack(&state, "stone", 2);
    state.block_entities.get_mut(&(1, 80, 0)).unwrap().slots[0] = stone.clone();
    crate::tick::run_tick(&mut state, &[]);
    assert_eq!(state.block_entities[&(1, 80, 0)].slots[0], stone);
    assert!(!state.block_entities.contains_key(&(0, 80, 0)));
    gate.send(()).unwrap();
    finish_lookup(&mut state);
    crate::tick::run_tick(&mut state, &[]);
    let chest = &state.block_entities[&(0, 80, 0)].slots;
    assert_eq!(chest.iter().filter_map(map_id).collect::<Vec<_>>(), [0]);
    assert_eq!(
        chest
            .iter()
            .filter(|s| s.item_id == stone.item_id)
            .map(|s| s.count)
            .sum::<i32>(),
        1
    );
    assert_eq!(state.block_entities[&(1, 80, 0)].slots[0].count, 1);
    assert_eq!(state.maps.next_id, 1);
}

#[test]
fn saved_maps_broken_pending_chest_discards_lookup_without_allocating() {
    let (mut state, gate) = explorer_fixture();
    assert!(crate::maps::loot::before_open(
        &mut state,
        ConnectionId(1),
        &open_input(1),
        &[(0, 80, 0)]
    ));
    state.world.set_block(0, 80, 0, state.registry.states.air);
    gate.send(()).unwrap();
    finish_lookup(&mut state);
    assert!(state.maps.records.is_empty());
    assert_eq!(state.maps.next_id, 0);
    assert!(!state.block_entities.contains_key(&(0, 80, 0)));
}

#[test]
fn saved_maps_cartography_clone_scale_lock_consumes_one_and_cancels_without_ids() {
    use mc_inventory::MenuKind;
    for (ingredient, new_map, locked, scale, count) in [
        ("map", false, false, 0, 2),
        ("paper", true, false, 1, 1),
        ("glass_pane", true, true, 0, 1),
    ] {
        let mut state = test_state();
        let actor = join(&mut state, 1, "cartographer");
        let mut map = SavedMap::new([0, 0], 0, Dimension::Overworld).unwrap();
        map.tracking = false;
        map.unlimited_tracking = true;
        let original = state.maps.allocate(map).unwrap();
        let map_item = crate::maps::filled_map(&state, original).unwrap();
        let input = state
            .registry
            .items
            .id_of(&mc_data::Identifier::parse(format!("minecraft:{ingredient}")).unwrap())
            .unwrap();
        let registry = Arc::clone(&state.registry);
        let player = state.players.get_mut(&actor).unwrap();
        player.open_menu(
            &registry.item_rules(),
            MenuKind::Cartography,
            "Cartography".into(),
            &[],
        );
        let menu = player.open.as_mut().unwrap();
        menu.grid[0] = map_item;
        menu.grid[1] = mc_data::ItemStack::new(input, 3);
        let window = menu.window;
        let revision = menu.state_id;
        let mut changes = ChangeSet::default();
        // Wrong windows cannot allocate a map or debit input.
        crate::maps::cartography::click(
            &mut state,
            actor,
            (
                window.wrapping_add(1),
                revision,
                2,
                0,
                mc_inventory::ClickMode::Pickup,
            ),
            &mut changes,
        );
        assert_eq!(state.maps.next_id, 1);
        assert_eq!(
            state.players[&actor].open.as_ref().unwrap().grid[1].count,
            3
        );
        assert!(
            state.players[&actor]
                .open
                .as_ref()
                .unwrap()
                .carried
                .is_empty()
        );
        // Like other vanilla menus, a stale revision executes against current
        // server state and resynchronizes, rather than refusing the take.
        crate::maps::cartography::click(
            &mut state,
            actor,
            (window, revision - 1, 2, 0, mc_inventory::ClickMode::Pickup),
            &mut changes,
        );
        let menu = state.players[&actor].open.as_ref().unwrap();
        assert_eq!(menu.carried.count, count);
        assert_eq!(menu.grid[1].count, 2);
        assert!(menu.grid[0].is_empty());
        let id = map_id(&menu.carried).unwrap();
        assert_eq!(id, if new_map { 1 } else { 0 });
        assert_eq!(state.maps.records[&id].locked, locked);
        assert_eq!(state.maps.records[&id].scale, scale);
        assert!(!state.maps.records[&id].tracking);
        assert!(state.maps.records[&id].unlimited_tracking);
        assert_eq!(state.maps.next_id, if new_map { 2 } else { 1 });
    }
}

#[test]
fn saved_maps_cartographer_offer_and_map_share_replayed_wal_commit() {
    use crate::journal::{JournalWriter, Replay, replay_batches};
    let (mut state, gate) = explorer_fixture();
    let type_id = state
        .registry
        .entity_types
        .id_of(&mc_data::Identifier::parse("minecraft:villager").unwrap())
        .unwrap();
    let merchant = state.spawn_mob(type_id, [2.0, 81.0, 0.0], 20.0);
    let slot = state.entities.slot_of(merchant).unwrap();
    let row = state.entities.row_mut(slot);
    let uuid = row.uuid;
    let villager = row.villager.as_mut().unwrap();
    villager.data.profession = mc_villager::VillagerProfession::Cartographer;
    villager.data.level = 3;
    villager.xp = 70;
    villager.offers.clear();
    state.maps.attempted_trades.insert((uuid, 2));
    let checkpoint_tick = state.tick;
    let root = tempfile::tempdir().unwrap();
    let mut writer = JournalWriter::open_test(root.path(), 1).unwrap();
    let (birth, _, _) = run_tick(&mut state, &[]);
    let birth_entries = crate::core::journal_entries_for_tick(&mut state, &birth).unwrap();
    writer
        .append(birth.tick, birth.tick, &birth_entries)
        .unwrap();
    assert!(crate::maps::trades::before_open(
        &mut state,
        merchant,
        ConnectionId(1),
        Hand::Main
    ));
    assert!(crate::maps::trades::before_open(
        &mut state,
        merchant,
        ConnectionId(2),
        Hand::Main
    ));
    assert_eq!(state.maps.pending_trades.len(), 1);
    gate.send(()).unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while !state.maps.pending_trades.is_empty() {
        assert!(
            std::time::Instant::now() < deadline,
            "merchant map worker did not complete"
        );
        crate::command_locate::drain(&mut state);
        std::thread::yield_now();
    }
    assert!(state.appearance_changed.contains(&merchant));
    let (output, _, _) = run_tick(&mut state, &[]);
    let entries = crate::core::journal_entries_for_tick(&mut state, &output).unwrap();
    writer.append(output.tick, output.tick, &entries).unwrap();
    writer.flush().unwrap();
    drop(writer);
    let batches = crate::journal::read_complete_batches_after_test(
        &root.path().join("journal"),
        checkpoint_tick,
    )
    .unwrap();
    let replay = replay_batches(
        Replay {
            tick: checkpoint_tick,
            ..Default::default()
        },
        &batches,
    );
    let villager = replay.entities[&merchant.0].villager.as_ref().unwrap();
    let offers: Vec<_> = villager
        .offers
        .iter()
        .filter_map(|offer| map_id(&offer.result))
        .collect();
    assert_eq!(offers, [0]);
    assert_eq!(
        replay.saved_maps[&offers[0]].destination,
        Some([328, 64, 8])
    );
    state.maps.attempted_trades.clear();
    state.maps.attempted_trades.insert((uuid, 2));
    assert!(!crate::maps::trades::before_open(
        &mut state,
        merchant,
        ConnectionId(1),
        Hand::Main
    ));
    assert_eq!(state.maps.next_id, 1);
}

#[test]
fn using_an_empty_map_sends_the_filled_map_slot_to_the_player() {
    let mut state = test_state();
    let actor = join(&mut state, 1, "mapper");
    let connection = state.players[&actor].connection;
    let items = &state.registry.items;
    let empty = items
        .id_of(&mc_data::Identifier::parse("minecraft:map").unwrap())
        .unwrap();
    let filled = items
        .id_of(&mc_data::Identifier::parse("minecraft:filled_map").unwrap())
        .unwrap();
    state.players.get_mut(&actor).unwrap().inventory.slots[0] = mc_data::ItemStack::new(empty, 1);
    state.outbox.clear();
    let mut changes = ChangeSet::default();
    assert!(crate::maps::use_empty(
        &mut state,
        actor,
        Hand::Main,
        &mut changes
    ));
    let sent = state.outbox.get(&connection).cloned().unwrap_or_default();
    assert!(
        sent.iter().any(|change| matches!(
            change,
            crate::boundary::PlayerChange::MenuSlot { slot: 36, item: Some(item), .. }
                if item.item_id == filled
        )),
        "client must be told hotbar slot 0 now holds the filled map: {sent:?}"
    );
}

/// MAP-FRAME-MARKER-RECOVERY-LIMIT: vanilla's `MapItemSavedData.frameMarkers` is an uncapped map
/// keyed by frame position (javap `MapItemSavedData.tickCarriedBy` puts without a count check;
/// only the banner/decoration tracking has the 256 limit), so a save holding more than 256
/// markers is valid and must recover. The live writer keeps its documented bound
/// (`docs/architecture/persistence.md`): beyond it a frame still shows while nearby, it is just
/// not retained as a distant waypoint.
#[test]
fn more_than_256_retained_frame_markers_checkpoint_and_recover() {
    let mut state = test_state();
    let player = join(&mut state, 1, "mapper");
    state.config_view_distance = 1;
    let slot = state.entities.slot_of(player).unwrap();
    state.entities.set_pos(slot, [8.0, 65.0, 8.0]);
    let id = state
        .maps
        .allocate(SavedMap::new([0, 0], 0, Dimension::Overworld).unwrap())
        .unwrap();
    let map = crate::maps::filled_map(&state, id).unwrap();
    // 16 columns x 17 rows of distinct frame blocks, each against its own stone wall.
    let mut frames = 0;
    for z in 0..17 {
        for x in (-7..=23).step_by(2) {
            state
                .world
                .set_block(x + 1, 65, z, state.registry.states.stone);
            state.world.set_block(x, 65, z, state.registry.states.air);
        }
    }
    state.world.fold_overlay();
    for z in 0..17 {
        for x in (-7..=23).step_by(2) {
            crate::item_frame::spawn(
                &mut state,
                crate::boundary::BlockPos { x, y: 65, z },
                4,
                false,
                map.clone(),
            )
            .expect("supported frame");
            frames += 1;
        }
    }
    assert!(frames > 256);
    state.tick = 10;
    crate::maps::tick(&mut state);
    let live = state.maps.records[&id].frame_markers.len();
    assert_eq!(
        live, 256,
        "the live writer stays at its documented bound, saw {live}"
    );
    // A save made by vanilla or by a build without the bound can hold more than
    // the writer keeps: recovery hands it back unchanged instead of refusing the
    // world.
    let record = std::sync::Arc::make_mut(state.maps.records.get_mut(&id).unwrap());
    record.frame_markers = (0..300).map(|index| (index, 0, 0)).collect();
    let mut globals = std::collections::BTreeMap::new();
    crate::maps::checkpoint(&state.maps.records, state.tick, &mut globals).unwrap();
    let recovered = crate::maps::recover(&globals).expect("a save valid in vanilla must recover");
    assert_eq!(recovered[&id].frame_markers.len(), 300);
    assert_eq!(
        recovered[&id].frame_markers,
        state.maps.records[&id].frame_markers
    );
}

#[test]
fn map_tick_prunes_stale_loaded_frame_markers_and_keeps_live_and_unloaded() {
    for locked in [false, true] {
        let mut state = test_state();
        let player = join(&mut state, 1, "mapper");
        let slot = state.entities.slot_of(player).unwrap();
        state.config_view_distance = 1;
        state.entities.set_pos(slot, [6.5, 65.0, 8.5]);
        state.world.set_block(8, 65, 8, state.registry.states.stone);
        state.world.set_block(7, 65, 8, state.registry.states.air);
        state.world.fold_overlay();

        let mut map_a = SavedMap::new([0, 0], 0, Dimension::Overworld).unwrap();
        map_a.locked = locked;
        // One live marker, two stale markers in loaded chunk (0, 0), and one
        // distant marker in an unloaded chunk.
        map_a.frame_markers = vec![(7, 8, 90), (9, 8, 90), (7, 8, 180), (1000, 1000, 90)];
        let id_a = state.maps.allocate(map_a).unwrap();
        let id_b = state
            .maps
            .allocate(SavedMap::new([0, 0], 0, Dimension::Overworld).unwrap())
            .unwrap();
        let stack_a = crate::maps::filled_map(&state, id_a).unwrap();
        let stack_b = crate::maps::filled_map(&state, id_b).unwrap();

        let frame = crate::item_frame::spawn(
            &mut state,
            crate::boundary::BlockPos { x: 7, y: 65, z: 8 },
            4,
            false,
            stack_a.clone(),
        )
        .expect("supported frame");
        state.players.get_mut(&player).unwrap().inventory.slots[0] = stack_a;
        state.maps.dirty.clear();
        state.outbox.clear();
        state.tick = 10;
        crate::maps::tick(&mut state);

        assert_eq!(
            state.maps.records[&id_a].frame_markers,
            vec![(7, 8, 90), (1000, 1000, 90)],
            "locked={locked}: loaded stale markers must prune while live and unloaded survive"
        );
        assert!(state.maps.dirty.contains(&id_a));

        // Direct display replacement to map_b (bypassing drop_display) must
        // also reconcile on normal tick.
        let frame_slot = state.entities.slot_of(frame).unwrap();
        let appearance =
            std::sync::Arc::make_mut(&mut state.entities.row_mut(frame_slot).appearance);
        appearance.extra.retain(|(index, _)| *index != 9);
        appearance.extra.push((
            9,
            mc_data::entity_data_value::EntityDataValue::Item(Some(stack_b)),
        ));
        state.maps.dirty.clear();
        state.outbox.clear();
        state.tick = 15;
        crate::maps::tick(&mut state);

        assert_eq!(
            state.maps.records[&id_a].frame_markers,
            vec![(1000, 1000, 90)],
            "locked={locked}: switched frame must prune old map marker on normal tick"
        );
        assert_eq!(state.maps.records[&id_b].frame_markers, vec![(7, 8, 90)]);
        assert!(state.maps.dirty.contains(&id_a));
        assert!(state.maps.dirty.contains(&id_b));

        // Client update for map_a only projects the surviving unloaded marker
        // (clamped to border), not (7, 8).
        let update = state.outbox[&ConnectionId(1)]
            .iter()
            .find_map(|change| match change {
                PlayerChange::Map { update } if update.id == id_a => Some(update),
                _ => None,
            })
            .unwrap();
        let frame_pins: Vec<_> = update.markers.iter().filter(|m| m.kind == 1).collect();
        assert_eq!(frame_pins.len(), 1);
        assert_eq!(
            [frame_pins[0].x, frame_pins[0].z],
            state.maps.records[&id_a].project(1000.0, 1000.0)
        );
    }
}

#[test]
fn teleporting_frame_evicts_old_marker_and_cross_dimension_frames_stay_isolated() {
    let mut state = test_state();
    let player = join(&mut state, 1, "mapper");
    let player_slot = state.entities.slot_of(player).unwrap();
    state.config_view_distance = 2;
    state.entities.set_pos(player_slot, [6.5, 65.0, 8.5]);
    state.world.set_block(8, 65, 8, state.registry.states.stone);
    state.world.set_block(7, 65, 8, state.registry.states.air);
    state.world.fold_overlay();

    let id = state
        .maps
        .allocate(SavedMap::new([0, 0], 0, Dimension::Overworld).unwrap())
        .unwrap();
    let stack = crate::maps::filled_map(&state, id).unwrap();
    let frame = crate::item_frame::spawn(
        &mut state,
        crate::boundary::BlockPos { x: 7, y: 65, z: 8 },
        4,
        false,
        stack,
    )
    .expect("supported frame");
    state.tick = 10;
    crate::maps::tick(&mut state);
    assert_eq!(state.maps.records[&id].frame_markers, vec![(7, 8, 90)]);

    // Execute the real command path, not the eviction helper directly.
    let frame_slot = state.entities.slot_of(frame).unwrap();
    let uuid = state.entities.row(frame_slot).uuid;
    run_tick(
        &mut state,
        &[crate::boundary::PlayerInput::Command {
            connection: ConnectionId(1),
            command: format!("tp {uuid} 20.5 65 8.5"),
            permission_level: 4,
        }],
    );
    assert_eq!(
        state.entities.pos(state.entities.slot_of(frame).unwrap()),
        [20.5, 65.0, 8.5]
    );
    assert!(state.maps.records[&id].frame_markers.is_empty());

    // After the next tick in Overworld, only the new location is recorded.
    state.tick = 15;
    crate::maps::tick(&mut state);
    assert_eq!(state.maps.records[&id].frame_markers, vec![(20, 8, 90)]);

    // In the Nether, viewing or removing a frame carrying this Overworld map must neither add
    // a Nether coordinate nor wipe the Overworld map's real marker.
    state.dimension = Dimension::Nether;
    let nether_slot = state.entities.slot_of(frame).unwrap();
    state.entities.set_pos(nether_slot, [2.5, 65.0, 8.5]);
    state.tick = 20;
    crate::maps::tick(&mut state);
    assert_eq!(state.maps.records[&id].frame_markers, vec![(20, 8, 90)]);

    state.entities.set_pos(nether_slot, [20.5, 65.0, 8.5]);
    state.remove_entity(nether_slot);
    assert_eq!(
        state.maps.records[&id].frame_markers,
        vec![(20, 8, 90)],
        "removing a cross-dimension frame must not clobber the map's home-dimension marker"
    );
}
