//! Farming on a dirt platform in an otherwise empty world, full vanilla
//! data (crop loot tables, hoe durability).

use std::sync::Arc;

use mc_world::BlockStateId;

use crate::boundary::{BlockPos, PlayerInput};
use crate::tick::{TickState, run_tick};
use crate::world::ChunkWorld;
use mc_domain::{ConnectionId, DigAction, EntityId, Hand};

#[path = "farming/irrigation_tests.rs"]
mod irrigation_tests;
#[path = "farming_yield_tests.rs"]
mod yield_tests;

/// Platform height; its top face is `Y + 1`.
pub(crate) const Y: i32 = 200;
/// Every cell of every section ticks about once per tick.
const FAST: &str = "4096";

struct EmptyWorld {
    air: u32,
}

impl mc_world::ChunkGenerator for EmptyWorld {
    fn generate(&self, pos: mc_world::ChunkPos) -> mc_world::Chunk {
        let mut chunk = mc_world::Chunk::empty(
            pos,
            BlockStateId(self.air),
            mc_data::Identifier::parse("minecraft:plains").expect("plains"),
        );
        chunk.status = "minecraft:full".into();
        chunk.dirty = true;
        chunk
    }
}

/// A joined survival player standing on a 21x21 dirt platform around the
/// origin, with a contained water source at (5, Y, 2).
pub(crate) fn setup() -> (TickState, EntityId) {
    let registry = Arc::new(crate::tick_tests::full_registry());
    let generator: Arc<dyn mc_world::ChunkGenerator> = Arc::new(EmptyWorld {
        air: registry.states.air,
    });
    let world = ChunkWorld::new(
        42,
        generator,
        &registry,
        BlockStateId(registry.states.air),
        [0, Y + 1, 0],
        mc_world::OVERWORLD_GEOMETRY,
    );
    let mut state = TickState::new(registry, world, 2, 512);
    let _ = run_tick(
        &mut state,
        &[PlayerInput::Join {
            connection: ConnectionId(1),
            uuid: uuid::Uuid::new_v4(),
            name: "farmer".to_owned(),
            permission_level: 0,
        }],
    );
    let want = state.desired_chunks();
    state.world.ensure_blocking(&want);
    let player = state
        .connections
        .entity_of(ConnectionId(1))
        .expect("joined");
    let dirt = state.registry.states.dirt;
    for x in -10..=10 {
        for z in -10..=10 {
            state.world.set_block(x, Y, z, dirt);
        }
    }
    let stone = state.registry.states.stone;
    state.world.set_block(5, Y - 1, 2, stone);
    let water = state.registry.states.water_levels[0];
    state.world.set_block(5, Y, 2, water);
    state.world.fold_overlay();
    (state, player)
}

pub(crate) fn block(state: &TickState, name: &str, props: &[(&str, &str)]) -> u32 {
    let id = mc_data::Identifier::parse(format!("minecraft:{name}")).expect("block id");
    let props: Vec<_> = props
        .iter()
        .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
        .collect();
    state
        .registry
        .blocks
        .by_name_and_props(&id, &props)
        .expect("block state")
        .0
}

pub(crate) fn put(state: &mut TickState, x: i32, y: i32, z: i32, id: u32) {
    state.world.set_block(x, y, z, id);
    state.world.fold_overlay();
}

/// An already paid deposit, independent of the display property.
pub(crate) fn saturated(state: &mut TickState, x: i32, z: i32) {
    state
        .world
        .hydro
        .soil
        .put(BlockPos { x, y: Y, z }, Some(576));
}

fn plant(state: &mut TickState, x: i32, y: i32, z: i32, name: &str, props: &[(&str, &str)]) {
    let id = block(state, name, props);
    put(state, x, y, z, id);
}

fn at(state: &TickState, x: i32, y: i32, z: i32) -> u32 {
    state.world.block_at(x, y, z).expect("resident")
}

fn give(state: &mut TickState, player: EntityId, item: &str, count: i32) {
    let id = mc_data::Identifier::parse(format!("minecraft:{item}")).expect("item id");
    let item = state.registry.items.id_of(&id).expect("item");
    state
        .players
        .get_mut(&player)
        .expect("player")
        .inventory
        .slots[0] = mc_data::ItemStack::new(item, count);
}

fn held(state: &TickState, player: EntityId) -> mc_data::ItemStack {
    state.players[&player].inventory.slots[0].clone()
}

fn use_on(state: &mut TickState, x: i32, y: i32, z: i32, face: u8) {
    let _ = run_tick(
        state,
        &[PlayerInput::UseItemOn {
            connection: ConnectionId(1),
            hand: Hand::Main,
            position: BlockPos { x, y, z },
            face,
            cursor: [0.5, 1.0, 0.5],
            sequence: 1,
        }],
    );
}

fn near(state: &mut TickState, player: EntityId, x: i32, y: i32, z: i32) {
    let slot = state.entities.slot_of(player).expect("player slot");
    state.entities.set_pos(
        slot,
        [f64::from(x) + 0.5, f64::from(y) + 1.0, f64::from(z) + 0.5],
    );
}

fn dig(state: &mut TickState, x: i32, y: i32, z: i32) {
    crate::tick::mining_tests::ready_to_finish(state, ConnectionId(1), BlockPos { x, y, z });
    let _ = run_tick(
        state,
        &[PlayerInput::Dig {
            connection: ConnectionId(1),
            position: BlockPos { x, y, z },
            action: DigAction::Finish,
            face: 0,
            sequence: 1,
        }],
    );
}

fn run(state: &mut TickState, ticks: usize) {
    for _ in 0..ticks {
        let _ = run_tick(state, &[]);
    }
}

/// Item entities on the ground as (item name, count), sorted.
fn dropped(state: &TickState) -> Vec<(String, i32)> {
    let mut out: Vec<(String, i32)> = state
        .entities
        .slots()
        .filter_map(|slot| state.entities.row(slot).item.as_ref())
        .map(|stack| {
            let name = state.registry.items.name_of(stack.item_id).expect("item");
            (name.path().to_owned(), stack.count)
        })
        .collect();
    out.sort();
    out
}

#[test]
fn redstone_wire_survives_on_hopper_until_the_hopper_is_broken() {
    let (mut state, player) = setup();
    let hopper = state
        .registry
        .blocks
        .block(&mc_data::Identifier::parse("minecraft:hopper").unwrap())
        .unwrap()
        .default
        .0;
    put(&mut state, 0, Y, -6, hopper);
    near(&mut state, player, 0, Y + 1, -6);
    give(&mut state, player, "redstone", 1);
    run_tick(
        &mut state,
        &[PlayerInput::Sneak {
            connection: ConnectionId(1),
            sneaking: true,
        }],
    );
    use_on(&mut state, 0, Y, -6, 1);
    let wire = at(&state, 0, Y + 1, -6);
    assert_eq!(
        state
            .registry
            .blocks
            .by_id(BlockStateId(wire))
            .unwrap()
            .block
            .id
            .path(),
        "redstone_wire",
        "dust must be placeable on an intact hopper"
    );
    run(&mut state, 2);
    assert_eq!(
        state
            .registry
            .blocks
            .by_id(BlockStateId(at(&state, 0, Y + 1, -6)))
            .unwrap()
            .block
            .id
            .path(),
        "redstone_wire"
    );
    dig(&mut state, 0, Y, -6);
    run(&mut state, 2);
    assert_eq!(
        at(&state, 0, Y + 1, -6),
        state.registry.states.air,
        "dust drops when its hopper is broken"
    );
}

#[test]
fn hoe_tills_dirt_and_grass_with_air_above_and_wears() {
    let (mut state, player) = setup();
    let farmland = block(&state, "farmland", &[("moisture", "0")]);
    give(&mut state, player, "wooden_hoe", 1);
    use_on(&mut state, 0, Y, 0, 1);
    assert_eq!(at(&state, 0, Y, 0), farmland, "dirt tilled");
    assert_eq!(held(&state, player).damage, Some(1), "one point of wear");

    let grass = state.registry.states.grass_block;
    put(&mut state, 1, Y, 0, grass);
    use_on(&mut state, 1, Y, 0, 1);
    assert_eq!(at(&state, 1, Y, 0), farmland, "grass tilled");
    assert_eq!(held(&state, player).damage, Some(2));

    let stone = state.registry.states.stone;
    let dirt = state.registry.states.dirt;
    put(&mut state, 2, Y, 0, dirt);
    put(&mut state, 2, Y + 1, 0, stone);
    use_on(&mut state, 2, Y, 0, 1);
    assert_eq!(
        at(&state, 2, Y, 0),
        state.registry.states.dirt,
        "covered dirt stays"
    );
    put(&mut state, 3, Y, 0, stone);
    use_on(&mut state, 3, Y, 0, 1);
    assert_eq!(at(&state, 3, Y, 0), stone, "stone is not tilled");
    assert_eq!(
        held(&state, player).damage,
        Some(2),
        "no wear without effect"
    );
}

#[test]
fn shovel_makes_paths_from_vanilla_soils_and_wears_the_used_hand() {
    let (mut state, player) = setup();
    give(&mut state, player, "iron_shovel", 1);
    let path = block(&state, "dirt_path", &[]);
    for (x, name) in [
        "dirt",
        "grass_block",
        "coarse_dirt",
        "podzol",
        "mycelium",
        "rooted_dirt",
    ]
    .into_iter()
    .enumerate()
    {
        let x = x as i32;
        let id = mc_data::Identifier::parse(format!("minecraft:{name}")).unwrap();
        let source = state.registry.blocks.block(&id).unwrap().default.0;
        put(&mut state, x, Y, 0, source);
        near(&mut state, player, x, Y, 0);
        use_on(&mut state, x, Y, 0, 1);
        assert_eq!(at(&state, x, Y, 0), path, "{name}");
        assert_eq!(held(&state, player).damage, Some(x + 1));
    }
    let dirt = state.registry.states.dirt;
    let stone = state.registry.states.stone;
    put(&mut state, 0, Y, 0, dirt);
    put(&mut state, 0, Y + 1, 0, stone);
    near(&mut state, player, 0, Y, 0);
    use_on(&mut state, 0, Y, 0, 1);
    assert_eq!(at(&state, 0, Y, 0), dirt);
    assert_eq!(held(&state, player).damage, Some(6));
    let air = state.registry.states.air;
    put(&mut state, 0, Y + 1, 0, air);
    use_on(&mut state, 0, Y, 0, 0);
    assert_eq!(at(&state, 0, Y, 0), dirt, "downward face is disallowed");
    assert_eq!(held(&state, player).damage, Some(6));

    let shovel = held(&state, player);
    state.players.get_mut(&player).unwrap().inventory.slots[mc_inventory::OFF_HAND] = shovel;
    give(&mut state, player, "apple", 1);
    let _ = run_tick(
        &mut state,
        &[PlayerInput::UseItemOn {
            connection: ConnectionId(1),
            hand: Hand::Off,
            position: BlockPos { x: 0, y: Y, z: 0 },
            face: 1,
            cursor: [0.5, 1.0, 0.5],
            sequence: 2,
        }],
    );
    assert_eq!(at(&state, 0, Y, 0), path);
    assert_eq!(
        state.players[&player].inventory.slots[mc_inventory::OFF_HAND].damage,
        Some(7)
    );
    assert_eq!(held(&state, player).count, 1, "main hand must not pay");
}

#[test]
fn seeds_plant_on_farmland_not_on_dirt() {
    let (mut state, player) = setup();
    let air = state.registry.states.air;
    let farmland = block(&state, "farmland", &[("moisture", "0")]);
    put(&mut state, 1, Y, 0, farmland);
    put(&mut state, 2, Y, 0, farmland);
    put(&mut state, 3, Y, 0, farmland);
    put(&mut state, 4, Y, 0, farmland);

    give(&mut state, player, "wheat_seeds", 5);
    use_on(&mut state, 0, Y, 0, 1);
    assert_eq!(at(&state, 0, Y + 1, 0), air, "no seeds on dirt");
    assert_eq!(held(&state, player).count, 5, "nothing consumed");
    use_on(&mut state, 1, Y, 0, 1);
    assert_eq!(
        at(&state, 1, Y + 1, 0),
        block(&state, "wheat", &[("age", "0")])
    );
    assert_eq!(held(&state, player).count, 4);

    for (x, item, crop) in [
        (2, "carrot", "carrots"),
        (3, "potato", "potatoes"),
        (4, "beetroot_seeds", "beetroots"),
    ] {
        give(&mut state, player, item, 2);
        use_on(&mut state, x, Y, 0, 1);
        assert_eq!(
            at(&state, x, Y + 1, 0),
            block(&state, crop, &[("age", "0")]),
            "{item}"
        );
        assert_eq!(held(&state, player).count, 1);
    }

    give(&mut state, player, "wheat", 2);
    put(&mut state, 5, Y, 0, farmland);
    use_on(&mut state, 5, Y, 0, 1);
    assert_eq!(
        at(&state, 5, Y + 1, 0),
        air,
        "the wheat item places nothing"
    );
}

#[test]
fn random_ticks_grow_wheat_to_maturity_deterministically() {
    let ticks_to_mature = || {
        let (mut state, _) = setup();
        state
            .gamerules
            .insert("random_tick_speed".into(), FAST.into());
        let wet = block(&state, "farmland", &[("moisture", "7")]);
        for x in 1..=3 {
            for z in 1..=3 {
                put(&mut state, x, Y, z, wet);
            }
        }
        plant(&mut state, 2, Y + 1, 2, "wheat", &[("age", "0")]);
        let mature = block(&state, "wheat", &[("age", "7")]);
        for tick in 1..=600 {
            let _ = run_tick(&mut state, &[]);
            if at(&state, 2, Y + 1, 2) == mature {
                return tick;
            }
        }
        panic!("wheat did not mature in 600 ticks");
    };
    let first = ticks_to_mature();
    assert_eq!(first, ticks_to_mature(), "same world, same growth");
}

#[test]
fn default_random_tick_speed_is_three_cells_per_section() {
    let (mut state, _) = setup();
    let wheat = block(&state, "wheat", &[("age", "0")]);
    let wet = block(&state, "farmland", &[("moisture", "7")]);
    put(&mut state, 2, Y, 2, wet);
    put(&mut state, 2, Y + 1, 2, wheat);
    run(&mut state, 50);
    // 3 samples of 4096 cells per tick leave a lone crop almost untouched.
    assert!(at(&state, 2, Y + 1, 2) != block(&state, "wheat", &[("age", "7")]));
}

#[test]
fn zero_random_tick_speed_freezes_crop_growth_and_farmland_drying() {
    let (mut state, _) = setup();
    state
        .gamerules
        .insert("random_tick_speed".into(), "0".into());
    let wheat = block(&state, "wheat", &[("age", "0")]);
    let dry = block(&state, "farmland", &[("moisture", "0")]);
    put(&mut state, -8, Y, -8, dry);
    put(&mut state, -8, Y + 1, -8, wheat);
    run(&mut state, 100);
    assert_eq!(at(&state, -8, Y, -8), dry);
    assert_eq!(at(&state, -8, Y + 1, -8), wheat);
}

#[test]
fn bone_meal_advances_crops_and_is_spent() {
    let (mut state, player) = setup();
    saturated(&mut state, 1, 0);
    let farmland = block(&state, "farmland", &[("moisture", "7")]);
    put(&mut state, 1, Y, 0, farmland);
    plant(&mut state, 1, Y + 1, 0, "wheat", &[("age", "0")]);
    give(&mut state, player, "bone_meal", 3);
    use_on(&mut state, 1, Y + 1, 0, 1);
    let aged = (2..=5)
        .find(|age| at(&state, 1, Y + 1, 0) == block(&state, "wheat", &[("age", &age.to_string())]))
        .expect("bone meal grows wheat by 2 to 5");
    assert!((2..=5).contains(&aged));
    assert_eq!(held(&state, player).count, 2, "one bone meal spent");

    plant(&mut state, 1, Y + 1, 0, "wheat", &[("age", "7")]);
    use_on(&mut state, 1, Y + 1, 0, 1);
    assert_eq!(held(&state, player).count, 2, "mature crops refuse it");
}

#[test]
fn mature_wheat_drops_wheat_and_seeds_immature_only_seeds() {
    let (mut state, _) = setup();
    let farmland = block(&state, "farmland", &[("moisture", "7")]);
    put(&mut state, 1, Y, 0, farmland);
    plant(&mut state, 1, Y + 1, 0, "wheat", &[("age", "7")]);
    dig(&mut state, 1, Y + 1, 0);
    let drops = dropped(&state);
    assert!(
        drops
            .iter()
            .any(|(name, count)| name == "wheat" && *count == 1),
        "mature wheat drops wheat: {drops:?}"
    );
    assert!(
        drops
            .iter()
            .all(|(name, _)| name == "wheat" || name == "wheat_seeds"),
        "{drops:?}"
    );

    let (mut state, _) = setup();
    put(&mut state, 1, Y, 0, farmland);
    plant(&mut state, 1, Y + 1, 0, "wheat", &[("age", "3")]);
    dig(&mut state, 1, Y + 1, 0);
    assert_eq!(dropped(&state), vec![("wheat_seeds".to_owned(), 1)]);
}

#[test]
fn farmland_near_water_soaks_and_far_dry_farmland_turns_to_dirt() {
    let (mut state, _) = setup();
    state
        .gamerules
        .insert("random_tick_speed".into(), FAST.into());
    let dry = block(&state, "farmland", &[("moisture", "0")]);
    put(&mut state, 2, Y, 2, dry);
    put(&mut state, -8, Y, -8, dry);
    put(&mut state, -8, Y, -6, dry);
    plant(&mut state, -8, Y + 1, -6, "wheat", &[("age", "0")]);
    let wet = block(&state, "farmland", &[("moisture", "7")]);
    let mut soaked = false;
    for _ in 0..20 {
        run(&mut state, 1);
        soaked |= at(&state, 2, Y, 2) == wet;
    }
    assert!(soaked, "the nearby well initially saturates the bed");
    assert!(
        state
            .world
            .hydro
            .soil
            .get(BlockPos { x: 2, y: Y, z: 2 })
            .is_some()
    );
    assert_eq!(
        at(&state, -8, Y, -8),
        state.registry.states.dirt,
        "bare dry farmland dries out"
    );
    assert_eq!(at(&state, -8, Y, -6), dry, "a crop keeps its farmland");
}

#[test]
fn crops_off_farmland_pop_with_their_loot() {
    let (mut state, _) = setup();
    state
        .gamerules
        .insert("random_tick_speed".into(), FAST.into());
    plant(&mut state, 9, Y + 1, 9, "wheat", &[("age", "2")]);
    run(&mut state, 20);
    assert_eq!(at(&state, 9, Y + 1, 9), state.registry.states.air);
    assert_eq!(dropped(&state), vec![("wheat_seeds".to_owned(), 1)]);
}

#[test]
fn sapling_grows_an_oak_tree() {
    let (mut state, _) = setup();
    state
        .gamerules
        .insert("random_tick_speed".into(), FAST.into());
    saturated(&mut state, -5, -5);
    plant(&mut state, -5, Y + 1, -5, "oak_sapling", &[("stage", "0")]);
    let log = block(&state, "oak_log", &[("axis", "y")]);
    for _ in 0..600 {
        let _ = run_tick(&mut state, &[]);
        if at(&state, -5, Y + 1, -5) == log {
            break;
        }
    }
    let trunk = (Y + 1..)
        .take_while(|y| at(&state, -5, *y, -5) == log)
        .count();
    assert!((4..=6).contains(&trunk), "trunk of {trunk} logs");
    let top = Y + trunk as i32;
    let leaves = |dx: i32, y: i32, dz: i32| {
        state
            .registry
            .blocks
            .by_id(BlockStateId(at(&state, -5 + dx, y, -5 + dz)))
            .is_some_and(|found| found.block.id.path() == "oak_leaves")
    };
    assert!(leaves(0, top + 1, 0), "crown above the trunk");
    assert!(leaves(2, top - 1, 0), "5x5 layer");
    assert!(!leaves(3, top - 1, 0), "no leaves beyond radius 2");
    assert_eq!(at(&state, -5, Y, -5), state.registry.states.dirt);
}

#[test]
fn grass_spreads_to_dirt_with_air_above() {
    let (mut state, _) = setup();
    state
        .gamerules
        .insert("random_tick_speed".into(), FAST.into());
    let grass = state.registry.states.grass_block;
    put(&mut state, -9, Y, -9, grass);
    saturated(&mut state, -9, -8);
    let stone = state.registry.states.stone;
    put(&mut state, -8, Y + 1, -9, stone);
    run(&mut state, 30);
    assert_eq!(at(&state, -9, Y, -8), grass, "open dirt next to grass");
    assert_eq!(
        at(&state, -8, Y, -9),
        state.registry.states.dirt,
        "dirt with a block above stays dirt"
    );
}

#[test]
fn inert_section_becomes_tickable_only_after_overlay_commit() {
    let (mut state, _) = setup();
    state
        .gamerules
        .insert("random_tick_speed".into(), FAST.into());
    // Prime the negative eligibility cache on a section of inert dirt/air.
    run(&mut state, 1);
    let wheat = block(&state, "wheat", &[("age", "2")]);
    state.world.set_block(9, Y + 1, 9, wheat);
    let mut writes = Vec::new();
    let mut spawned = Vec::new();
    crate::farming::run(&mut state, &mut writes, &mut spawned);
    assert_eq!(
        at(&state, 9, Y + 1, 9),
        wheat,
        "same-tick overlay does not enable a previously inert section"
    );
    assert!(writes.is_empty());
    state.world.fold_overlay();
    run(&mut state, 20);
    assert_eq!(
        at(&state, 9, Y + 1, 9),
        state.registry.states.air,
        "new committed revision enables random ticks"
    );
    assert_eq!(dropped(&state), vec![("wheat_seeds".to_owned(), 1)]);
}

#[test]
fn open_sky_crops_grow_at_night_because_crops_gate_on_undarkened_light() {
    // Vanilla CropBlock.randomTick tests `getRawBrightness(pos, 0)`: no sky
    // darkening, so a night field under open sky keeps growing even though the
    // darkened spawn brightness there is 4.
    let (mut state, _) = setup();
    state.day_time = 18_000;
    state
        .gamerules
        .insert("advance_time".into(), "false".into());
    state.gamerules.insert("spawn_mobs".into(), "false".into());
    state
        .gamerules
        .insert("random_tick_speed".into(), FAST.into());
    plant(&mut state, 0, Y, 0, "farmland", &[("moisture", "7")]);
    plant(&mut state, 0, Y + 1, 0, "wheat", &[("age", "0")]);
    saturated(&mut state, 0, 0);
    let young = at(&state, 0, Y + 1, 0);
    assert_eq!(state.brightness(0, Y + 1, 0), 4);
    assert!(state.raw_brightness(0, Y + 1, 0) >= 9);
    run(&mut state, 40);
    assert_ne!(
        at(&state, 0, Y + 1, 0),
        young,
        "night does not stop an open-sky crop"
    );
}

#[path = "leaves_tests.rs"]
mod leaves_tests;
#[path = "plants_tests.rs"]
mod plants_tests;
#[path = "signs_tests.rs"]
mod signs_tests;
#[path = "soil_cover_tests.rs"]
mod soil_cover;

#[test]
fn bone_meal_reaches_column_tips_beyond_twenty_five_blocks() {
    let (mut state, player) = setup();
    // A 30-tall twisting vine column grown tip-up from the platform.
    let body = block(&state, "twisting_vines_plant", &[("age", "0")]);
    for y in 1..=29 {
        put(&mut state, 3, Y + y, 1, body);
    }
    let tip = block(&state, "twisting_vines", &[("age", "0")]);
    put(&mut state, 3, Y + 30, 1, tip);
    near(&mut state, player, 3, Y + 1, 1);
    give(&mut state, player, "bone_meal", 2);
    use_on(&mut state, 3, Y + 1, 1, 1);
    assert_eq!(
        at(&state, 3, Y + 31, 1),
        block(&state, "twisting_vines", &[("age", "1")]),
        "bone meal at the base grows a 30-block column tip"
    );
    assert_eq!(held(&state, player).count, 1);
}

#[test]
fn kelp_bonemeal_extends_into_one_water_cell_and_releases_exact_stock() {
    use crate::fluids::{Fluid, hydro};
    for (level, q) in [(0, 48_000), (1, 42_000), (8, 6_000)] {
        let (mut state, player) = setup();
        state
            .gamerules
            .insert("random_tick_speed".into(), "0".into());
        let tip = block(&state, "kelp", &[("age", "0")]);
        let base = BlockPos {
            x: -3,
            y: Y + 1,
            z: 1,
        };
        let head = BlockPos { y: Y + 2, ..base };
        let water = state.registry.states.water_levels[level];
        put(&mut state, -3, base.y, 1, tip);
        put(&mut state, -3, head.y, 1, water);
        assert_eq!(at(&state, -3, Y + 3, 1), state.registry.states.air);
        assert_eq!(hydro::free(&state, head, Fluid::Water), Some(q));
        near(&mut state, player, -3, base.y, 1);
        give(&mut state, player, "bone_meal", 2);
        use_on(&mut state, -3, base.y, 1, 1);
        assert_eq!(
            at(&state, -3, head.y, 1),
            block(&state, "kelp", &[("age", "1")]),
            "one cell, level {level}"
        );
        assert_eq!(at(&state, -3, base.y, 1), block(&state, "kelp_plant", &[]));
        assert_eq!(held(&state, player).count, 1);
        assert_eq!(hydro::free(&state, head, Fluid::Water), None);
        use_on(&mut state, -3, base.y, 1, 1);
        assert_eq!(at(&state, -3, Y + 3, 1), state.registry.states.air);
        assert_eq!(held(&state, player).count, 1, "no meal spent on air");
        dig(&mut state, -3, base.y, 1);
        assert_eq!(hydro::free(&state, base, Fluid::Water), Some(48_000));
        assert_eq!(hydro::free(&state, head, Fluid::Water), Some(q));
        assert_eq!(dropped(&state), [("kelp".into(), 1), ("kelp".into(), 1)]);
    }
}

#[test]
fn kelp_random_ticks_extend_into_one_water_cell_and_release_exact_stock() {
    use crate::fluids::{Fluid, hydro};
    let (mut state, _) = setup();
    state.refresh_active_chunks(state.tick);
    state
        .gamerules
        .insert("random_tick_speed".into(), FAST.into());
    let tip = block(&state, "kelp", &[("age", "0")]);
    let plant = block(&state, "kelp_plant", &[]);
    let cases = [(0, 0, 48_000), (6, 8, 6_000), (3, 1, 42_000)];
    let air = state.registry.states.air;
    for (x, level, q) in cases {
        let water = state.registry.states.water_levels[level];
        put(&mut state, x, Y + 1, 1, tip);
        put(&mut state, x, Y + 2, 1, water);
        let head = BlockPos { x, y: Y + 2, z: 1 };
        assert_eq!(hydro::free(&state, head, Fluid::Water), Some(q));
        assert_eq!(at(&state, x, Y + 3, 1), air);
    }
    for _ in 0..128 {
        state.tick += 1;
        crate::farming::run(&mut state, &mut Vec::new(), &mut Vec::new());
        if cases
            .iter()
            .all(|&(x, ..)| at(&state, x, Y + 1, 1) == plant)
        {
            break;
        }
    }
    for (x, level, q) in cases {
        let floor = BlockPos { x, y: Y, z: 1 };
        let base = BlockPos { y: Y + 1, ..floor };
        let head = BlockPos { y: Y + 2, ..floor };
        assert_eq!(at(&state, x, Y + 1, 1), plant, "one cell, level {level}");
        assert_eq!(
            at(&state, x, Y + 2, 1),
            block(&state, "kelp", &[("age", "1")])
        );
        assert_eq!(at(&state, x, Y + 3, 1), air);
        assert_eq!(hydro::free(&state, head, Fluid::Water), None);
        put(&mut state, x, Y, 1, air);
        crate::tick::pop_unsupported(&mut state, &mut vec![(floor, air)], &mut Vec::new());
        assert_eq!(hydro::free(&state, base, Fluid::Water), Some(48_000));
        assert_eq!(hydro::free(&state, head, Fluid::Water), Some(q));
    }
    assert_eq!(dropped(&state), vec![("kelp".into(), 1); 6]);
}

#[path = "carrier_tests.rs"]
mod carrier_tests;

#[test]
fn wheat_seeds_refuse_planting_in_darkness_but_accept_light() {
    let (mut state, player) = setup();
    let wet = block(&state, "farmland", &[("moisture", "7")]);
    put(&mut state, 6, Y, 3, wet);
    near(&mut state, player, 6, Y + 1, 3);
    // A sealed room: floor under the plot, single wall ring at crop
    // height, and a double-thick lid (single thickness leaks to 8).
    let stone = state.registry.states.stone;
    put(&mut state, 6, Y - 1, 3, stone);
    for dx in -2i32..=2 {
        for dz in -2i32..=2 {
            if dx.abs() <= 1 && dz.abs() <= 1 && (dx != 0 || dz != 0) {
                put(&mut state, 6 + dx, Y + 1, 3 + dz, stone);
            }
            put(&mut state, 6 + dx, Y + 2, 3 + dz, stone);
            put(&mut state, 6 + dx, Y + 3, 3 + dz, stone);
        }
    }
    run(&mut state, 5);
    assert!(state.raw_brightness(6, Y + 1, 3) < 8, "roofed room is dark");
    give(&mut state, player, "wheat_seeds", 2);
    use_on(&mut state, 6, Y, 3, 1);
    let air = state.registry.states.air;
    assert_eq!(at(&state, 6, Y + 1, 3), air);
    assert_eq!(held(&state, player).count, 2, "dark planting refused");
    // Daylight restores planting.
    put(&mut state, 6, Y + 2, 3, air);
    put(&mut state, 6, Y + 3, 3, air);
    put(&mut state, 6, Y + 1, 2, air);
    run(&mut state, 5);
    assert!(state.raw_brightness(6, Y + 1, 3) >= 8);
    use_on(&mut state, 6, Y, 3, 1);
    assert_eq!(
        at(&state, 6, Y + 1, 3),
        block(&state, "wheat", &[("age", "0")])
    );
    assert_eq!(held(&state, player).count, 1);
}

#[test]
fn flowers_plant_on_soil_but_not_on_bare_stone() {
    let (mut state, player) = setup();
    let stone = state.registry.states.stone;
    near(&mut state, player, 7, Y + 1, 5);
    put(&mut state, 7, Y, 5, stone);
    give(&mut state, player, "poppy", 2);
    use_on(&mut state, 7, Y, 5, 1);
    assert_eq!(at(&state, 7, Y + 1, 5), state.registry.states.air);
    assert_eq!(held(&state, player).count, 2, "stone refuses flowers");
    let dirt = state.registry.states.dirt;
    put(&mut state, 8, Y, 5, dirt);
    use_on(&mut state, 8, Y, 5, 1);
    assert_eq!(at(&state, 8, Y + 1, 5), block(&state, "poppy", &[]));
    assert_eq!(held(&state, player).count, 1);
}

#[test]
fn bone_meal_duplicates_tall_flowers_without_removing_them() {
    let (mut state, player) = setup();
    let dirt = state.registry.states.dirt;
    put(&mut state, -5, Y, 0, dirt);
    let lower = block(&state, "sunflower", &[("half", "lower")]);
    let upper = block(&state, "sunflower", &[("half", "upper")]);
    put(&mut state, -5, Y + 1, 0, lower);
    put(&mut state, -5, Y + 2, 0, upper);
    near(&mut state, player, -5, Y + 1, 0);
    give(&mut state, player, "bone_meal", 1);
    use_on(&mut state, -5, Y + 1, 0, 1);
    assert_eq!(at(&state, -5, Y + 1, 0), lower, "plant retained");
    assert_eq!(at(&state, -5, Y + 2, 0), upper);
    assert!(
        dropped(&state)
            .iter()
            .any(|(name, count)| name == "sunflower" && *count == 1),
        "one sunflower drops: {:?}",
        dropped(&state)
    );
    assert!(held(&state, player).is_empty(), "one bone meal spent");
}

#[test]
fn bone_meal_duplicates_each_tall_flower_from_either_half() {
    for name in ["sunflower", "lilac", "rose_bush", "peony"] {
        for half in [0, 1] {
            let (mut state, player) = setup();
            let lower = block(&state, name, &[("half", "lower")]);
            let upper = block(&state, name, &[("half", "upper")]);
            put(&mut state, 0, Y + 1, 0, lower);
            put(&mut state, 0, Y + 2, 0, upper);
            near(&mut state, player, 0, Y + 1, 0);
            give(&mut state, player, "bone_meal", 1);
            use_on(&mut state, 0, Y + 1 + half, 0, 1);
            assert_eq!(at(&state, 0, Y + 1, 0), lower);
            assert_eq!(at(&state, 0, Y + 2, 0), upper);
            assert!(
                dropped(&state)
                    .iter()
                    .any(|(item, count)| item == name && *count == 1),
                "{name} half {half}"
            );
            assert!(held(&state, player).is_empty());
        }
    }
}

#[test]
fn sniffer_seeds_plant_their_crops_on_farmland() {
    let (mut state, player) = setup();
    let wet = block(&state, "farmland", &[("moisture", "7")]);
    put(&mut state, 0, Y, 6, wet);
    put(&mut state, 1, Y, 6, wet);
    near(&mut state, player, 0, Y + 1, 6);
    give(&mut state, player, "torchflower_seeds", 1);
    use_on(&mut state, 0, Y, 6, 1);
    assert_eq!(
        at(&state, 0, Y + 1, 6),
        block(&state, "torchflower_crop", &[("age", "0")])
    );
    assert!(held(&state, player).is_empty());
    give(&mut state, player, "pitcher_pod", 1);
    use_on(&mut state, 1, Y, 6, 1);
    assert_eq!(
        at(&state, 1, Y + 1, 6),
        block(&state, "pitcher_crop", &[("age", "0"), ("half", "lower")])
    );
    assert!(held(&state, player).is_empty());
}

#[test]
fn pitcher_pod_planting_preserves_moist_farmland() {
    let (mut state, player) = setup();
    let wet = block(&state, "farmland", &[("moisture", "7")]);
    put(&mut state, 1, Y, 6, wet);
    near(&mut state, player, 1, Y + 1, 6);
    give(&mut state, player, "pitcher_pod", 1);

    use_on(&mut state, 1, Y, 6, 1);
    assert_eq!(
        at(&state, 1, Y + 1, 6),
        block(&state, "pitcher_crop", &[("age", "0"), ("half", "lower")])
    );
    assert!(held(&state, player).is_empty(), "pod was planted");
    assert_eq!(at(&state, 1, Y, 6), wet, "planting must not cover farmland");

    state
        .gamerules
        .insert("random_tick_speed".into(), FAST.into());
    run(&mut state, 10);
    assert_eq!(at(&state, 1, Y, 6), wet, "water keeps the soil moist");
}

#[test]
fn placed_vines_attach_to_the_clicked_wall_and_can_spread() {
    let (mut state, player) = setup();
    let wall = state.registry.states.stone;
    put(&mut state, 4, Y + 1, 7, wall);
    near(&mut state, player, 3, Y + 1, 7);
    give(&mut state, player, "vine", 2);
    // Click the west face of the stone so the vine lands against it.
    use_on(&mut state, 4, Y + 1, 7, 4);
    assert_eq!(
        at(&state, 3, Y + 1, 7),
        block(
            &state,
            "vine",
            &[
                ("east", "true"),
                ("north", "false"),
                ("south", "false"),
                ("up", "false"),
                ("west", "false"),
            ]
        ),
        "player-planted vine attaches east to the wall"
    );
    assert_eq!(held(&state, player).count, 1);
    // Click the ceiling above an empty cell: the vine hangs overhead.
    put(&mut state, 3, Y + 2, 6, wall);
    give(&mut state, player, "vine", 1);
    use_on(&mut state, 3, Y + 2, 6, 0);
    assert_eq!(
        at(&state, 3, Y + 1, 6),
        block(
            &state,
            "vine",
            &[
                ("east", "false"),
                ("north", "false"),
                ("south", "false"),
                ("up", "true"),
                ("west", "false"),
            ]
        ),
        "ceiling click hangs the vine overhead"
    );
}

#[test]
fn bone_meal_grows_azalea_and_fungi_but_rejects_wrong_soil() {
    let (mut state, player) = setup();
    let dirt = state.registry.states.dirt;
    put(&mut state, -6, Y, 2, dirt);
    plant(&mut state, -6, Y + 1, 2, "azalea", &[]);
    saturated(&mut state, -6, 2);
    near(&mut state, player, -6, Y + 1, 2);
    // One 45% roll per meal: repeat until the tree lands.
    give(&mut state, player, "bone_meal", 20);
    let trunk = block(&state, "oak_log", &[("axis", "y")]);
    for _ in 0..20 {
        if at(&state, -6, Y + 2, 2) == trunk {
            break;
        }
        use_on(&mut state, -6, Y + 1, 2, 1);
        give(&mut state, player, "bone_meal", 20);
    }
    assert_eq!(at(&state, -6, Y + 2, 2), trunk, "azalea grows a trunk");
    assert!(
        (4..=9).any(|dy| {
            (-2..=2).any(|dx| {
                (-2..=2).any(|dz| {
                    (dx != 0 || dz != 0) && at(&state, -6 + dx, Y + 1 + dy, 2 + dz) == trunk
                })
            })
        }),
        "azalea trunk bends rather than using a straight schematic"
    );
    assert_eq!(at(&state, -6, Y, 2), block(&state, "rooted_dirt", &[]));
    // Crimson fungus on dirt refuses; on crimson nylium it grows huge.
    put(&mut state, -7, Y, 2, dirt);
    plant(&mut state, -7, Y + 1, 2, "crimson_fungus", &[]);
    give(&mut state, player, "bone_meal", 3);
    use_on(&mut state, -7, Y + 1, 2, 1);
    assert_eq!(held(&state, player).count, 3, "wrong soil refuses");
    // Far from the azalea canopy above (its leaves reach x=-8).
    let nylium = block(&state, "crimson_nylium", &[]);
    put(&mut state, 8, Y, 2, nylium);
    plant(&mut state, 8, Y + 1, 2, "crimson_fungus", &[]);
    near(&mut state, player, 8, Y + 1, 2);
    // One 40% roll per meal: repeat until the fungus lands.
    give(&mut state, player, "bone_meal", 20);
    let stem = block(&state, "crimson_stem", &[("axis", "y")]);
    for _ in 0..20 {
        if at(&state, 8, Y + 2, 2) == stem {
            break;
        }
        use_on(&mut state, 8, Y + 1, 2, 1);
        give(&mut state, player, "bone_meal", 20);
    }
    assert_eq!(
        at(&state, 8, Y + 2, 2),
        stem,
        "crimson fungus grows huge on its nylium"
    );
    let height = (0..27)
        .take_while(|dy| at(&state, 8, Y + 1 + dy, 2) == stem)
        .count();
    assert!(
        (4..=26).contains(&height),
        "huge fungus stem height {height}"
    );
    let wart = block(&state, "nether_wart_block", &[]);
    assert!(
        (-3..=3)
            .any(|dx| { (-3..=3).any(|dz| at(&state, 8 + dx, Y + height as i32, 2 + dz) == wart) }),
        "huge fungus has a wart cap"
    );
}

#[test]
fn fungus_plans_include_normal_and_doubled_stems_with_wart_caps() {
    let (mut state, _) = setup();
    let soil = block(&state, "crimson_nylium", &[]);
    let stem = block(&state, "crimson_stem", &[("axis", "y")]);
    let wart = block(&state, "nether_wart_block", &[]);
    let pos = BlockPos {
        x: 0,
        y: Y + 1,
        z: 0,
    };
    put(&mut state, 0, Y, 0, soil);
    plant(&mut state, 0, Y + 1, 0, "crimson_fungus", &[]);
    let (mut normal, mut doubled) = (false, false);
    for seed in 0..1000 {
        let Some(plan) = state.registry.plant_rules().bonemeal(&state, pos, seed) else {
            continue;
        };
        let height = plan
            .writes
            .iter()
            .filter(|(p, id)| p.x == pos.x && p.z == pos.z && *id == stem)
            .count();
        let mut roll = mc_plants::roll::Roll::new(seed);
        let base = 4 + roll.below(10) as usize;
        let is_doubled = roll.below(12) == 0;
        assert_eq!(height, base * if is_doubled { 2 } else { 1 }, "seed {seed}");
        normal |= !is_doubled;
        doubled |= is_doubled;
        let brim = BlockPos {
            x: pos.x + 3,
            y: pos.y + height as i32 - 1,
            z: pos.z,
        };
        let crown = BlockPos {
            y: pos.y + height as i32 + 2,
            ..pos
        };
        assert!(plan.writes.contains(&(brim, wart)), "wide wart brim");
        assert!(plan.writes.contains(&(crown, wart)), "raised wart crown");
        if normal && doubled {
            break;
        }
    }
    assert!(
        normal && doubled,
        "both ordinary and doubled fungus heights must be reachable"
    );
}

#[test]
fn flowering_azalea_and_warped_fungus_grow_with_bone_meal() {
    for (plant_name, soil, trunk) in [
        ("flowering_azalea", "dirt", "oak_log"),
        ("warped_fungus", "warped_nylium", "warped_stem"),
    ] {
        let (mut state, player) = setup();
        let soil = block(&state, soil, &[]);
        put(&mut state, 0, Y, -6, soil);
        plant(&mut state, 0, Y + 1, -6, plant_name, &[]);
        if plant_name == "flowering_azalea" {
            saturated(&mut state, 0, -6);
        }
        near(&mut state, player, 0, Y + 1, -6);
        give(&mut state, player, "bone_meal", 32);
        let trunk = block(&state, trunk, &[("axis", "y")]);
        for _ in 0..32 {
            if at(&state, 0, Y + 2, -6) == trunk {
                break;
            }
            use_on(&mut state, 0, Y + 1, -6, 1);
        }
        assert_eq!(at(&state, 0, Y + 2, -6), trunk, "{plant_name}");
    }
}

#[test]
fn planted_mangrove_propagule_grows_with_bone_meal() {
    let (mut state, player) = setup();
    saturated(&mut state, 0, -6);
    plant(
        &mut state,
        0,
        Y + 1,
        -6,
        "mangrove_propagule",
        &[
            ("hanging", "false"),
            ("age", "0"),
            ("stage", "0"),
            ("waterlogged", "false"),
        ],
    );
    near(&mut state, player, 0, Y + 1, -6);
    give(&mut state, player, "bone_meal", 32);
    let trunk = block(&state, "mangrove_log", &[("axis", "y")]);
    for _ in 0..32 {
        if at(&state, 0, Y + 2, -6) == trunk {
            break;
        }
        use_on(&mut state, 0, Y + 1, -6, 1);
    }
    assert_eq!(at(&state, 0, Y + 2, -6), trunk);
}

#[test]
fn bone_meal_on_nylium_produces_nether_ground_cover() {
    for name in ["crimson_nylium", "warped_nylium"] {
        let (mut state, player) = setup();
        let nylium = block(&state, name, &[]);
        for x in -3..=3 {
            for z in -9..=-3 {
                put(&mut state, x, Y, z, nylium);
            }
        }
        near(&mut state, player, 0, Y + 1, -6);
        give(&mut state, player, "bone_meal", 16);
        let cover = |state: &TickState| {
            (-3..=3).any(|x| {
                (-9..=-3).any(|z| {
                    state
                        .registry
                        .blocks
                        .by_id(BlockStateId(at(state, x, Y + 1, z)))
                        .is_some_and(|b| {
                            matches!(
                                b.block.id.path(),
                                "crimson_roots"
                                    | "warped_roots"
                                    | "nether_sprouts"
                                    | "crimson_fungus"
                                    | "warped_fungus"
                            )
                        })
                })
            })
        };
        for _ in 0..16 {
            use_on(&mut state, 0, Y, -6, 1);
            if cover(&state) {
                break;
            }
        }
        assert!(cover(&state), "{name} must produce foliage");
    }
}

#[test]
fn bone_meal_spreads_moss_and_nylium_and_converts_netherrack() {
    let (mut state, player) = setup();
    let moss = block(&state, "moss_block", &[]);
    let stone = state.registry.states.stone;
    put(&mut state, 5, Y, 8, moss);
    near(&mut state, player, 5, Y + 1, 8);
    for dx in -2..=2 {
        for dz in -2..=2 {
            if dx == 0 && dz == 0 {
                continue;
            }
            put(&mut state, 5 + dx, Y, 8 + dz, stone);
        }
    }
    give(&mut state, player, "bone_meal", 8);
    for sequence in 0..8 {
        let _ = sequence;
        use_on(&mut state, 5, Y, 8, 1);
        let converted = (-2..=2)
            .flat_map(|dx| (-2..=2).map(move |dz| (dx, dz)))
            .filter(|(dx, dz)| (*dx != 0 || *dz != 0) && at(&state, 5 + dx, Y, 8 + dz) == moss)
            .count();
        if converted > 0 {
            break;
        }
    }
    let converted = (-2..=2)
        .flat_map(|dx| (-2..=2).map(move |dz| (dx, dz)))
        .filter(|(dx, dz)| (*dx != 0 || *dz != 0) && at(&state, 5 + dx, Y, 8 + dz) == moss)
        .count();
    assert!(converted > 0, "moss spreads to neighboring stone");
    // Netherrack beside nylium converts.
    let nylium = block(&state, "warped_nylium", &[]);
    let netherrack = state
        .registry
        .blocks
        .by_name_and_props(
            &mc_data::Identifier::parse("minecraft:netherrack").unwrap(),
            &[],
        )
        .unwrap()
        .0;
    put(&mut state, -5, Y, 8, netherrack);
    near(&mut state, player, -5, Y + 1, 8);
    put(&mut state, -4, Y, 8, nylium);
    give(&mut state, player, "bone_meal", 2);
    use_on(&mut state, -5, Y, 8, 1);
    assert_eq!(
        at(&state, -5, Y, 8),
        nylium,
        "netherrack converts to nylium"
    );
}

#[test]
fn bone_meal_grows_waterlogged_sea_pickle_colonies() {
    let (mut state, player) = setup();
    // A shallow tank: live coral floor, water above, glass walls.
    let coral = block(&state, "tube_coral_block", &[]);
    for dx in -1..=1 {
        for dz in -1..=1 {
            put(&mut state, dx, Y, -6 + dz, coral);
        }
    }
    let water = state.registry.states.water_levels[0];
    for dx in -1..=1 {
        for dz in -1..=1 {
            put(&mut state, dx, Y + 1, -6 + dz, water);
            put(&mut state, dx, Y + 2, -6 + dz, water);
        }
    }
    let pickle = block(
        &state,
        "sea_pickle",
        &[("pickles", "1"), ("waterlogged", "true")],
    );
    put(&mut state, 0, Y + 1, -6, pickle);
    near(&mut state, player, 0, Y + 1, -6);
    give(&mut state, player, "bone_meal", 8);
    for _ in 0..8 {
        use_on(&mut state, 0, Y + 1, -6, 1);
        let grown = at(&state, 0, Y + 1, -6);
        let spread = (-1..=1)
            .flat_map(|dx| (-1..=1).map(move |dz| (dx, dz)))
            .filter(|(dx, dz)| *dx != 0 || *dz != 0)
            .any(|(dx, dz)| {
                state
                    .registry
                    .blocks
                    .by_id(mc_world::BlockStateId(at(&state, dx, Y + 1, -6 + dz)))
                    .is_some_and(|block| block.block.id.path() == "sea_pickle")
            });
        if grown != pickle || spread {
            break;
        }
    }
    let grown = at(&state, 0, Y + 1, -6);
    let spread = (-1..=1)
        .flat_map(|dx| (-1..=1).map(move |dz| (dx, dz)))
        .filter(|(dx, dz)| *dx != 0 || *dz != 0)
        .any(|(dx, dz)| {
            state
                .registry
                .blocks
                .by_id(mc_world::BlockStateId(at(&state, dx, Y + 1, -6 + dz)))
                .is_some_and(|block| block.block.id.path() == "sea_pickle")
        });
    assert!(grown != pickle || spread, "colony grows or spreads");
}

#[test]
fn pickle_bonemeal_requires_coral_and_fills_colony() {
    let (mut state, player) = setup();
    let pickle = block(
        &state,
        "sea_pickle",
        &[("pickles", "1"), ("waterlogged", "true")],
    );
    put(&mut state, 0, Y + 1, -6, pickle);
    near(&mut state, player, 0, Y + 1, -6);
    give(&mut state, player, "bone_meal", 2);
    use_on(&mut state, 0, Y + 1, -6, 1);
    assert_eq!(at(&state, 0, Y + 1, -6), pickle);
    assert_eq!(held(&state, player).count, 2);
    let coral = block(&state, "tube_coral_block", &[]);
    put(&mut state, 0, Y, -6, coral);
    use_on(&mut state, 0, Y + 1, -6, 1);
    assert_eq!(
        at(&state, 0, Y + 1, -6),
        block(
            &state,
            "sea_pickle",
            &[("pickles", "4"), ("waterlogged", "true")]
        )
    );
    assert_eq!(held(&state, player).count, 1);
}

#[test]
fn bone_meal_spreads_full_sea_pickle_colony_over_live_coral() {
    let (mut state, player) = setup();
    let coral = block(&state, "tube_coral_block", &[]);
    let water = state.registry.states.water_levels[0];
    for dx in -2_i32..=2 {
        for dz in -2_i32..=2 {
            if dx.abs() + dz.abs() <= 2 {
                put(&mut state, dx, Y, dz, coral);
                put(&mut state, dx, Y + 1, dz, water);
                put(&mut state, dx, Y + 2, dz, water);
            }
        }
    }
    let full = block(
        &state,
        "sea_pickle",
        &[("pickles", "4"), ("waterlogged", "true")],
    );
    put(&mut state, 0, Y + 1, 0, full);
    near(&mut state, player, 0, Y + 1, 0);
    give(&mut state, player, "bone_meal", 16);
    for _ in 0..16 {
        use_on(&mut state, 0, Y + 1, 0, 1);
        if (-2_i32..=2).any(|dx| {
            (-2_i32..=2).any(|dz| {
                (dx != 0 || dz != 0)
                    && dx.abs() + dz.abs() <= 2
                    && state
                        .registry
                        .blocks
                        .by_id(BlockStateId(at(&state, dx, Y + 1, dz)))
                        .is_some_and(|entry| entry.block.id.path() == "sea_pickle")
            })
        }) {
            return;
        }
    }
    panic!("full colony did not spread");
}

#[test]
fn dripstone_grows_without_cauldron_below() {
    let (mut state, _) = setup();
    let tip = block(
        &state,
        "pointed_dripstone",
        &[
            ("thickness", "tip"),
            ("vertical_direction", "down"),
            ("waterlogged", "false"),
        ],
    );
    let cap = block(&state, "dripstone_block", &[]);
    let water = state.registry.states.water_levels[0];
    let pos = BlockPos {
        x: 0,
        y: Y + 5,
        z: 0,
    };
    put(&mut state, 0, Y + 5, 0, tip);
    put(&mut state, 0, Y + 6, 0, cap);
    put(&mut state, 0, Y + 7, 0, water);
    assert!(
        (0..10000).any(|seed| state
            .registry
            .plant_rules()
            .random_growth(&state, pos, tip, seed)
            .is_some_and(|plan| plan.writes.iter().any(|(p, _)| p.y == Y + 4))),
        "water-fed dripstone must grow without a cauldron"
    );
}

#[test]
fn amethyst_picks_only_one_random_face_per_tick() {
    let (mut state, _) = setup();
    let budding = block(&state, "budding_amethyst", &[]);
    let stone = state.registry.states.stone;
    let pos = BlockPos {
        x: 0,
        y: Y + 4,
        z: 0,
    };
    put(&mut state, 0, Y + 4, 0, budding);
    for (x, y, z) in [
        (0, Y + 3, 0),
        (0, Y + 5, 0),
        (0, Y + 4, -1),
        (0, Y + 4, 1),
        (-1, Y + 4, 0),
    ] {
        put(&mut state, x, y, z, stone);
    }
    let count = (0..6000)
        .filter(|seed| {
            state
                .registry
                .plant_rules()
                .random_growth(&state, pos, budding, *seed)
                .is_some()
        })
        .count();
    assert!(
        (100..350).contains(&count),
        "one-in-five gate and one-in-six face: {count}"
    );
}

#[test]
fn amethyst_advances_waterlogged_buds_to_cluster() {
    let (mut state, _) = setup();
    let budding = block(&state, "budding_amethyst", &[]);
    let pos = BlockPos {
        x: 0,
        y: Y + 4,
        z: 0,
    };
    put(&mut state, 0, Y + 4, 0, budding);
    let water = state.registry.states.water_levels[0];
    put(&mut state, 1, Y + 4, 0, water);
    for stage in [
        "small_amethyst_bud",
        "medium_amethyst_bud",
        "large_amethyst_bud",
        "amethyst_cluster",
    ] {
        let expected = block(
            &state,
            stage,
            &[("facing", "east"), ("waterlogged", "true")],
        );
        let plan = (0..1000)
            .find_map(|seed| {
                state
                    .registry
                    .plant_rules()
                    .random_growth(&state, pos, budding, seed)
                    .filter(|plan| {
                        plan.writes
                            .iter()
                            .any(|(p, id)| p.x == 1 && p.y == Y + 4 && p.z == 0 && *id == expected)
                    })
            })
            .expect("next waterlogged stage");
        for (cell, id) in plan.writes {
            put(&mut state, cell.x, cell.y, cell.z, id);
        }
    }
}

#[test]
fn dripstone_fills_water_and_grows_stalagmite() {
    let (mut state, _) = setup();
    let tip = block(
        &state,
        "pointed_dripstone",
        &[
            ("thickness", "tip"),
            ("vertical_direction", "down"),
            ("waterlogged", "false"),
        ],
    );
    let cap = block(&state, "dripstone_block", &[]);
    let water = state.registry.states.water_levels[0];
    let pos = BlockPos {
        x: 0,
        y: Y + 5,
        z: 0,
    };
    put(&mut state, 0, Y + 5, 0, tip);
    put(&mut state, 0, Y + 6, 0, cap);
    put(&mut state, 0, Y + 7, 0, water);
    let cauldron = block(&state, "cauldron", &[]);
    put(&mut state, 0, Y + 1, 0, cauldron);
    let filled = block(&state, "water_cauldron", &[("level", "1")]);
    assert!((0..1000).any(|seed| {
        state
            .registry
            .plant_rules()
            .random_growth(&state, pos, tip, seed)
            .is_some_and(|plan| plan.writes.iter().any(|(_, id)| *id == filled))
    }));
    let air = state.registry.states.air;
    put(&mut state, 0, Y + 1, 0, air);
    let stalagmite = block(
        &state,
        "pointed_dripstone",
        &[
            ("thickness", "tip"),
            ("vertical_direction", "up"),
            ("waterlogged", "false"),
        ],
    );
    assert!((0..10000).any(|seed| {
        state
            .registry
            .plant_rules()
            .random_growth(&state, pos, tip, seed)
            .is_some_and(|plan| plan.writes.iter().any(|(_, id)| *id == stalagmite))
    }));
}

#[test]
fn bone_meal_reaches_head_of_long_kelp_column() {
    let (mut state, player) = setup();
    let body = block(&state, "kelp_plant", &[]);
    let head = block(&state, "kelp", &[("age", "0")]);
    let water = state.registry.states.water_levels[0];
    for y in Y + 1..Y + 31 {
        put(&mut state, 0, y, 0, body);
    }
    put(&mut state, 0, Y + 31, 0, head);
    put(&mut state, 0, Y + 32, 0, water);
    near(&mut state, player, 0, Y + 1, 0);
    give(&mut state, player, "bone_meal", 1);
    use_on(&mut state, 0, Y + 1, 0, 1);
    assert_eq!(at(&state, 0, Y + 31, 0), body);
    assert_ne!(at(&state, 0, Y + 32, 0), water);
    assert!(held(&state, player).is_empty());
}

#[test]
fn dripstone_with_lava_source_fills_the_cauldron_below() {
    let (mut state, _) = setup();
    state
        .gamerules
        .insert("random_tick_speed".into(), FAST.into());
    // Lava source over a dripstone block, down tip, empty cauldron below.
    let lava = state.registry.states.lava_levels[0];
    let dripstone_block = block(&state, "dripstone_block", &[]);
    let tip = block(
        &state,
        "pointed_dripstone",
        &[
            ("thickness", "tip"),
            ("vertical_direction", "down"),
            ("waterlogged", "false"),
        ],
    );
    let cauldron = block(&state, "cauldron", &[]);
    put(&mut state, 0, Y + 6, -8, lava);
    put(&mut state, 0, Y + 5, -8, dripstone_block);
    put(&mut state, 0, Y + 4, -8, tip);
    put(&mut state, 0, Y + 1, -8, cauldron);
    let lava_cauldron = block(&state, "lava_cauldron", &[]);
    for _ in 0..400 {
        run(&mut state, 1);
        if at(&state, 0, Y + 1, -8) == lava_cauldron {
            return;
        }
    }
    panic!("dripstone never filled the lava cauldron");
}
#[test]
fn dripstone_mid_column_tip_does_not_grow_but_top_tip_fills() {
    // Pinned PointedDripstoneBlock.isStalactiteStartPos: only the column
    // top (no pointed dripstone above) ticks; it fills through findTip, and
    // the tip below it never runs its own transfer or growth. Lava fill is
    // the control path.
    let (mut state, _) = setup();
    state
        .gamerules
        .insert("random_tick_speed".into(), FAST.into());
    let lava = state.registry.states.lava_levels[0];
    let dripstone_block = block(&state, "dripstone_block", &[]);
    let top = block(
        &state,
        "pointed_dripstone",
        &[
            ("thickness", "frustum"),
            ("vertical_direction", "down"),
            ("waterlogged", "false"),
        ],
    );
    let mid = block(
        &state,
        "pointed_dripstone",
        &[
            ("thickness", "tip"),
            ("vertical_direction", "down"),
            ("waterlogged", "false"),
        ],
    );
    let cauldron = block(&state, "cauldron", &[]);
    put(&mut state, 0, Y + 7, -10, lava);
    put(&mut state, 0, Y + 6, -10, dripstone_block);
    put(&mut state, 0, Y + 5, -10, top);
    put(&mut state, 0, Y + 4, -10, mid);
    put(&mut state, 0, Y + 1, -10, cauldron);
    let lava_cauldron = block(&state, "lava_cauldron", &[]);
    for _ in 0..400 {
        run(&mut state, 1);
        if at(&state, 0, Y + 1, -10) == lava_cauldron {
            // Mid-column tip must still be a tip (never grew into middle).
            assert_eq!(at(&state, 0, Y + 4, -10), mid);
            return;
        }
    }
    panic!("dripstone never filled the lava cauldron");
}
#[test]
fn water_fed_dripstone_growth_only_runs_at_column_start() {
    let (mut state, _) = setup();
    let top = block(
        &state,
        "pointed_dripstone",
        &[
            ("thickness", "frustum"),
            ("vertical_direction", "down"),
            ("waterlogged", "false"),
        ],
    );
    let tip = block(
        &state,
        "pointed_dripstone",
        &[
            ("thickness", "tip"),
            ("vertical_direction", "down"),
            ("waterlogged", "false"),
        ],
    );
    let cap = block(&state, "dripstone_block", &[]);
    let water = state.registry.states.water_levels[0];
    let start = BlockPos {
        x: 0,
        y: Y + 5,
        z: -10,
    };
    let middle = BlockPos { y: Y + 4, ..start };
    put(&mut state, 0, Y + 7, -10, water);
    put(&mut state, 0, Y + 6, -10, cap);
    put(&mut state, 0, Y + 5, -10, top);
    put(&mut state, 0, Y + 4, -10, tip);
    let mut positive = false;
    for seed in 0..10_000 {
        assert!(
            state
                .registry
                .plant_rules()
                .random_growth(&state, middle, tip, seed)
                .is_none(),
            "mid-column seed {seed}"
        );
        positive |= state
            .registry
            .plant_rules()
            .random_growth(&state, start, top, seed)
            .is_some_and(|plan| plan.writes.iter().any(|(pos, _)| pos.y == Y + 3));
    }
    assert!(
        positive,
        "the same water-fed column must grow from its start"
    );
}

#[test]
fn budding_amethyst_sprouts_buds_that_advance_to_clusters() {
    let (mut state, _) = setup();
    state
        .gamerules
        .insert("random_tick_speed".into(), FAST.into());
    let budding = block(&state, "budding_amethyst", &[]);
    put(&mut state, 0, Y + 1, -9, budding);
    for _ in 0..600 {
        run(&mut state, 1);
        let grown = [(-1, 0), (1, 0), (0, -1), (0, 1)].iter().any(|(dx, dz)| {
            let (dx, dz) = (*dx, *dz);
            state
                .registry
                .blocks
                .by_id(mc_world::BlockStateId(at(&state, dx, Y + 1, -9 + dz)))
                .is_some_and(|block| {
                    matches!(
                        block.block.id.path(),
                        "small_amethyst_bud"
                            | "medium_amethyst_bud"
                            | "large_amethyst_bud"
                            | "amethyst_cluster"
                    )
                })
        }) || [0, 1, 2].iter().any(|dy| {
            state
                .registry
                .blocks
                .by_id(mc_world::BlockStateId(at(&state, 0, Y + dy, -9)))
                .is_some_and(|block| {
                    matches!(
                        block.block.id.path(),
                        "small_amethyst_bud"
                            | "medium_amethyst_bud"
                            | "large_amethyst_bud"
                            | "amethyst_cluster"
                    )
                })
        });
        if grown {
            return;
        }
    }
    panic!("budding amethyst never sprouted");
}

#[test]
fn fertilizer_probability_boundaries_match_vanilla() {
    let (mut state, _) = setup();
    let pos = BlockPos {
        x: 0,
        y: Y + 1,
        z: -6,
    };
    // First Roll::below(20) gives 8 and 9 respectively; below(5) gives 1 and 2.
    let cases = [
        (
            "azalea",
            "dirt",
            8_286_297_876_530_903_288,
            14_064_217_863_332_259_180,
        ),
        (
            "mangrove_propagule",
            "dirt",
            8_286_297_876_530_903_288,
            14_064_217_863_332_259_180,
        ),
        (
            "crimson_fungus",
            "crimson_nylium",
            13_738_729_952_772_673_305,
            8_286_297_876_530_903_288,
        ),
    ];
    for (name, soil, passing, failing) in cases {
        let soil = block(&state, soil, &[]);
        put(&mut state, pos.x, Y, pos.z, soil);
        let id = state
            .registry
            .blocks
            .block(&mc_data::Identifier::parse(format!("minecraft:{name}")).unwrap())
            .unwrap()
            .default
            .0;
        put(&mut state, pos.x, pos.y, pos.z, id);
        assert!(
            state
                .registry
                .plant_rules()
                .bonemeal(&state, pos, passing)
                .is_some(),
            "{name} below threshold"
        );
        assert!(
            state
                .registry
                .plant_rules()
                .bonemeal(&state, pos, failing)
                .is_none(),
            "{name} at threshold"
        );
    }
}

#[test]
fn dripstone_probability_boundaries_match_vanilla() {
    let (mut state, _) = setup();
    let pos = BlockPos {
        x: 0,
        y: Y + 4,
        z: -6,
    };
    let tip = block(
        &state,
        "pointed_dripstone",
        &[
            ("thickness", "tip"),
            ("vertical_direction", "down"),
            ("waterlogged", "false"),
        ],
    );
    let cauldron = block(&state, "cauldron", &[]);
    put(&mut state, pos.x, pos.y, pos.z, tip);
    let stone = state.registry.states.stone;
    put(&mut state, pos.x, pos.y + 1, pos.z, stone);
    put(&mut state, pos.x, Y + 1, pos.z, cauldron);
    // The first draw is exactly 14/15 for lava and 44/45 for water.
    for (fluid, passing, failing) in [
        (
            state.registry.states.lava_levels[0],
            2_347_401_945_407_843_774,
            8_482_843_204_123_728_610,
        ),
        (
            state.registry.states.water_levels[0],
            14_307_026_246_815_748_904,
            3_845_133_516_461_381_281,
        ),
    ] {
        put(&mut state, pos.x, pos.y + 2, pos.z, fluid);
        assert!(
            state
                .registry
                .plant_rules()
                .random_growth(&state, pos, tip, passing)
                .is_some()
        );
        assert!(
            state
                .registry
                .plant_rules()
                .random_growth(&state, pos, tip, failing)
                .is_none()
        );
    }
    let dripstone = block(&state, "dripstone_block", &[]);
    let water = state.registry.states.water_levels[0];
    let air = state.registry.states.air;
    put(&mut state, pos.x, pos.y + 1, pos.z, dripstone);
    put(&mut state, pos.x, pos.y + 2, pos.z, water);
    put(&mut state, pos.x, Y + 1, pos.z, air);
    // Growth's first 24-bit draw is exactly 190887/190888; the following
    // draw chooses downward growth, with clear space below the tip.
    assert!(
        state
            .registry
            .plant_rules()
            .random_growth(&state, pos, tip, 2_992_461_225_911_410_315)
            .is_some()
    );
    assert!(
        state
            .registry
            .plant_rules()
            .random_growth(&state, pos, tip, 9_672_009_492_391_560_349)
            .is_none()
    );
}

#[test]
fn placed_sniffer_egg_cracks_on_each_scheduled_boundary() {
    for (moss, interval) in [(false, 8_000), (true, 4_000)] {
        let (mut state, player) = setup();
        state.gamerules.insert("spawn_mobs".into(), "false".into());
        if moss {
            let id = block(&state, "moss_block", &[]);
            put(&mut state, 0, Y, -2, id);
        }
        near(&mut state, player, 0, Y + 1, -2);
        give(&mut state, player, "sniffer_egg", 1);
        use_on(&mut state, 0, Y, -2, 1);
        let pos = BlockPos {
            x: 0,
            y: Y + 1,
            z: -2,
        };
        let image = state.block_ticks.image();
        let first = image
            .chunks
            .iter()
            .flat_map(|chunk| &chunk.ticks)
            .find(|tick| tick.pos == [pos.x, pos.y, pos.z])
            .expect("placement schedules egg")
            .trigger_tick;
        assert_eq!(first, state.tick - 1 + interval);
        for stage in 0..3 {
            let deadline = first + stage * interval;
            state.tick = deadline - 1;
            run_tick(&mut state, &[]);
            let expected = block(&state, "sniffer_egg", &[("hatch", &stage.to_string())]);
            assert_eq!(
                at(&state, pos.x, pos.y, pos.z),
                expected,
                "before edge {stage}"
            );
            let (output, _, _) = run_tick(&mut state, &[]);
            if stage < 2 {
                let next = block(
                    &state,
                    "sniffer_egg",
                    &[("hatch", &(stage + 1).to_string())],
                );
                assert_eq!(at(&state, pos.x, pos.y, pos.z), next);
                assert!(output.changes.entities_spawned.is_empty(), "no early birth");
            } else {
                assert_eq!(at(&state, pos.x, pos.y, pos.z), state.registry.states.air);
                let babies: Vec<_> = output
                    .changes
                    .entities_spawned
                    .iter()
                    .filter_map(|id| state.entities.slot_of(*id))
                    .collect();
                assert_eq!(babies.len(), 1);
                let slot = babies[0];
                assert!(state.entities.row(slot).entity_life.child_ticks > 0);
                let crate::entities::EntityKind::Mob { type_id } = state.entities.body(slot).kind
                else {
                    panic!("sniffer must be a mob")
                };
                assert_eq!(
                    state.registry.blueprint(type_id).unwrap().name,
                    "minecraft:sniffer"
                );
            }
        }
    }
}

#[test]
fn frogspawn_gameplay_write_schedules_and_hatches_at_deadline() {
    let (mut state, _) = setup();
    state.gamerules.insert("spawn_mobs".into(), "false".into());
    let stone = state.registry.states.stone;
    let water = state.registry.states.water_levels[0];
    put(&mut state, 0, Y - 1, -2, stone);
    put(&mut state, 0, Y, -2, water);
    let start = state.tick;
    run_tick(
        &mut state,
        &[PlayerInput::Command {
            connection: ConnectionId(1),
            command: format!("setblock 0 {} -2 minecraft:frogspawn", Y + 1),
            permission_level: 4,
        }],
    );
    let pos = BlockPos {
        x: 0,
        y: Y + 1,
        z: -2,
    };
    let image = state.block_ticks.image();
    let deadline = image
        .chunks
        .iter()
        .flat_map(|chunk| &chunk.ticks)
        .find(|tick| tick.pos == [pos.x, pos.y, pos.z])
        .expect("gameplay write schedules frogspawn")
        .trigger_tick;
    assert!((start + 3_600..=start + 12_000).contains(&deadline));
    state.tick = deadline - 1;
    let (early, _, _) = run_tick(&mut state, &[]);
    assert!(early.changes.entities_spawned.is_empty());
    assert_eq!(
        at(&state, pos.x, pos.y, pos.z),
        block(&state, "frogspawn", &[])
    );
    let (output, _, _) = run_tick(&mut state, &[]);
    assert_eq!(at(&state, pos.x, pos.y, pos.z), state.registry.states.air);
    assert!((2..=5).contains(&output.changes.entities_spawned.len()));
    for id in &output.changes.entities_spawned {
        let slot = state.entities.slot_of(*id).unwrap();
        let crate::entities::EntityKind::Mob { type_id } = state.entities.body(slot).kind else {
            panic!("tadpole must be a mob")
        };
        assert_eq!(
            state.registry.blueprint(type_id).unwrap().name,
            "minecraft:tadpole"
        );
    }
}

#[test]
fn egg_scheduled_clocks_use_vanilla_delays() {
    let (mut state, _) = setup();
    let start = state.tick;
    let moss = block(&state, "moss_block", &[]);
    let water = state.registry.states.water_levels[0];
    put(&mut state, 1, Y, -2, moss);
    put(&mut state, 3, Y, -2, water);
    for (x, name, props) in [
        (1, "sniffer_egg", &[("hatch", "0")][..]),
        (2, "sniffer_egg", &[("hatch", "0")][..]),
        (3, "frogspawn", &[][..]),
        (4, "turtle_egg", &[("eggs", "1"), ("hatch", "0")][..]),
    ] {
        plant(&mut state, x, Y + 1, -2, name, props);
        crate::eggs::changed(&mut state, BlockPos { x, y: Y + 1, z: -2 });
    }
    let image = state.block_ticks.image();
    let deadline = |x| {
        image
            .chunks
            .iter()
            .flat_map(|chunk| &chunk.ticks)
            .find(|tick| tick.pos == [x, Y + 1, -2])
            .map(|tick| tick.trigger_tick)
    };
    assert_eq!(deadline(1), Some(start + 4_000));
    assert_eq!(deadline(2), Some(start + 8_000));
    assert!((start + 3_600..=start + 12_000).contains(&deadline(3).unwrap()));
    assert_eq!(deadline(4), None);
}

#[test]
fn turtle_eggs_crack_at_night_into_baby_turtles() {
    let (mut state, _) = setup();
    state
        .gamerules
        .insert("random_tick_speed".into(), FAST.into());
    state.day_time = 15_000;
    let sand = state
        .registry
        .blocks
        .block(&mc_data::Identifier::parse("minecraft:sand").unwrap())
        .unwrap()
        .default
        .0;
    // Sand is a falling block: bed it on stone like a real beach, or it
    // drops away and the egg (correctly) never hatches on the bare air.
    let stone = state.registry.states.stone;
    put(&mut state, 2, Y - 1, -2, stone);
    put(&mut state, 2, Y, -2, sand);
    let eggs = block(&state, "turtle_egg", &[("eggs", "2"), ("hatch", "0")]);
    put(&mut state, 2, Y + 1, -2, eggs);
    for _ in 0..3000 {
        run(&mut state, 1);
        let slots: Vec<_> = state.entities.slots().collect();
        let babies = slots
            .iter()
            .filter(|slot| {
                let row = state.entities.row(**slot);
                let body = state.entities.body(**slot);
                row.entity_life.child_ticks > 0
                    && matches!(body.kind, crate::entities::EntityKind::Mob { type_id }
                        if state.registry.blueprint(type_id).is_some_and(|blueprint| blueprint.name == "minecraft:turtle"))
            })
            .count();
        if babies >= 2 {
            return;
        }
    }
    panic!("turtle eggs never hatched");
}

#[test]
fn sniffer_moss_interval_matches_warp_without_other_simulation() {
    fn isolated() -> TickState {
        let registry = Arc::new(crate::tick_tests::full_registry());
        let world = ChunkWorld::new(
            42,
            Arc::new(EmptyWorld {
                air: registry.states.air,
            }),
            &registry,
            BlockStateId(registry.states.air),
            [0, Y + 1, 0],
            mc_world::OVERWORLD_GEOMETRY,
        );
        let mut state = TickState::new(registry, world, 0, 512);
        let chunk = mc_world::ChunkPos { x: 0, z: 0 };
        state.tickets.insert("egg-fixture".into(), (chunk, 0));
        state
            .world
            .ensure_blocking(&[(chunk, 0)].into_iter().collect());
        state.refresh_active_chunks(state.tick);
        state.gamerules.insert("spawn_mobs".into(), "false".into());
        state
            .gamerules
            .insert("random_tick_speed".into(), "0".into());
        let moss = block(&state, "moss_block", &[]);
        let egg = block(&state, "sniffer_egg", &[("hatch", "0")]);
        put(&mut state, 3, Y, 2, moss);
        put(&mut state, 3, Y + 1, 2, egg);
        crate::eggs::changed(
            &mut state,
            BlockPos {
                x: 3,
                y: Y + 1,
                z: 2,
            },
        );
        state
    }

    let (mut ordinary, mut warped) = (isolated(), isolated());
    let pos = BlockPos {
        x: 3,
        y: Y + 1,
        z: 2,
    };
    let due = crate::tick_tests::warp_to_block_tick(&mut warped, pos);
    assert_eq!(due - ordinary.tick, 4_000);
    while ordinary.tick < due {
        run(&mut ordinary, 1);
    }
    assert_eq!(
        at(&ordinary, pos.x, pos.y, pos.z),
        block(&ordinary, "sniffer_egg", &[("hatch", "0")])
    );
    run(&mut ordinary, 1);
    run(&mut warped, 1);
    assert_eq!(
        at(&ordinary, pos.x, pos.y, pos.z),
        block(&ordinary, "sniffer_egg", &[("hatch", "1")])
    );
    assert_eq!(
        at(&ordinary, pos.x, pos.y, pos.z),
        at(&warped, pos.x, pos.y, pos.z)
    );
    assert_eq!(ordinary.block_ticks.image(), warped.block_ticks.image());
}

#[test]
fn sniffer_scheduled_edge_windows_match_continuous_ticks() {
    let (mut ordinary, _) = setup();
    let (mut warped, _) = setup();
    let pos = BlockPos {
        x: 3,
        y: Y + 1,
        z: -2,
    };
    for state in [&mut ordinary, &mut warped] {
        let egg = block(state, "sniffer_egg", &[("hatch", "0")]);
        put(state, pos.x, pos.y, pos.z, egg);
        crate::eggs::changed(state, pos);
    }

    for stage in 0..3 {
        let image = ordinary.block_ticks.image();
        let due = image
            .chunks
            .iter()
            .flat_map(|chunk| &chunk.ticks)
            .find(|tick| tick.pos == [pos.x, pos.y, pos.z])
            .unwrap()
            .trigger_tick;
        // Only the four ticks immediately before each edge are continuous;
        // this does not compare the intervening 8,000-tick intervals.
        ordinary.tick = due - 4;
        warped.tick = due - 4;
        while ordinary.tick < due {
            run(&mut ordinary, 1);
        }
        assert_eq!(crate::tick_tests::warp_to_block_tick(&mut warped, pos), due);
        run(&mut ordinary, 1);
        run(&mut warped, 1);

        let ordinary_block = at(&ordinary, pos.x, pos.y, pos.z);
        assert_eq!(ordinary_block, at(&warped, pos.x, pos.y, pos.z));
        if stage < 2 {
            assert_eq!(
                ordinary_block,
                block(
                    &ordinary,
                    "sniffer_egg",
                    &[("hatch", if stage == 0 { "1" } else { "2" })]
                )
            );
        } else {
            assert_eq!(ordinary_block, ordinary.registry.states.air);
        }
        assert_eq!(ordinary.block_ticks.image(), warped.block_ticks.image());
        let babies = |state: &TickState| {
            state
                .entities
                .slots()
                .filter(|slot| {
                    let row = state.entities.row(*slot);
                    row.entity_life.child_ticks > 0
                        && matches!(state.entities.body(*slot).kind, crate::entities::EntityKind::Mob { type_id }
                            if state.registry.blueprint(type_id).is_some_and(|blueprint| blueprint.name == "minecraft:sniffer"))
                })
                .map(|slot| (state.entities.row(slot).entity_life.child_ticks, state.entities.pos(slot)))
                .collect::<Vec<_>>()
        };
        assert_eq!(babies(&ordinary).len(), usize::from(stage == 2));
        assert_eq!(babies(&ordinary), babies(&warped));
    }
}

#[test]
fn sniffer_eggs_hatch_into_baby_sniffers() {
    // Vanilla SnifferEggBlock: scheduled thirds of 24000 ticks (12000 on
    // moss); each third cracks hatch+1, the third hatches a snifferlet.
    let (mut state, _) = setup();
    let egg = block(&state, "sniffer_egg", &[("hatch", "0")]);
    put(&mut state, 3, Y + 1, -2, egg);
    let pos = crate::boundary::BlockPos {
        x: 3,
        y: Y + 1,
        z: -2,
    };
    crate::eggs::changed(&mut state, pos);
    let end = state.tick + 30_000;
    for _ in 0..3 {
        let due = crate::tick_tests::warp_to_block_tick(&mut state, pos);
        assert!(
            due < end,
            "sniffer egg deadline exceeded the original limit"
        );
        run(&mut state, 1);
        let babies = state
            .entities
            .slots()
            .filter(|slot| state.entities.row(*slot).entity_life.child_ticks > 0)
            .count();
        if babies >= 1 {
            return;
        }
    }
    panic!("sniffer egg never hatched");
}

#[test]
fn frogspawn_hatches_tadpoles_in_water() {
    // Vanilla FrogspawnBlock: one scheduled tick 3600..12000 hatches 2-5
    // tadpoles; no random-tick clock.
    let (mut state, _) = setup();
    let water = state.registry.states.water_levels[0];
    put(&mut state, 4, Y, -2, water);
    let spawn = block(&state, "frogspawn", &[]);
    put(&mut state, 4, Y + 1, -2, spawn);
    crate::eggs::changed(
        &mut state,
        crate::boundary::BlockPos {
            x: 4,
            y: Y + 1,
            z: -2,
        },
    );
    for _ in 0..15_000 {
        run(&mut state, 1);
        let kinds: Vec<_> = state
            .entities
            .slots()
            .map(|slot| state.entities.body(slot).kind)
            .collect();
        let tadpoles = kinds
            .iter()
            .filter(|kind| match kind {
                crate::entities::EntityKind::Mob { type_id } => state
                    .registry
                    .blueprint(*type_id)
                    .is_some_and(|blueprint| blueprint.name == "minecraft:tadpole"),
                _ => false,
            })
            .count();
        if tadpoles >= 2 {
            return;
        }
    }
    panic!("frogspawn never hatched");
}

#[test]
fn bone_meal_cadence_gates_azalea_fungus_and_mangrove() {
    // Azalea: one 45% roll per meal; success grows, failure consumes.
    let (mut state, player) = setup();
    let dirt = state.registry.states.dirt;
    put(&mut state, -6, Y, 2, dirt);
    plant(&mut state, -6, Y + 1, 2, "azalea", &[]);
    saturated(&mut state, -6, 2);
    near(&mut state, player, -6, Y + 1, 2);
    give(&mut state, player, "bone_meal", 20);
    for _ in 0..20 {
        if at(&state, -6, Y + 2, 2) == block(&state, "oak_log", &[("axis", "y")]) {
            break;
        }
        use_on(&mut state, -6, Y + 1, 2, 1);
    }
    assert_eq!(
        at(&state, -6, Y + 2, 2),
        block(&state, "oak_log", &[("axis", "y")]),
        "repeated meals grow the azalea (45% each)"
    );
    // A single meal must be able to fail while still consuming the item.
    let (mut state, player) = setup();
    let dirt0 = state.registry.states.dirt;
    put(&mut state, -6, Y, 2, dirt0);
    plant(&mut state, -6, Y + 1, 2, "azalea", &[]);
    saturated(&mut state, -6, 2);
    near(&mut state, player, -6, Y + 1, 2);
    give(&mut state, player, "bone_meal", 1);
    use_on(&mut state, -6, Y + 1, 2, 1);
    assert_eq!(
        held(&state, player).count,
        0,
        "meal is spent even on a miss"
    );
    // Huge fungus: 40% per meal on matching nylium.
    let (mut state, player) = setup();
    let nylium = block(&state, "crimson_nylium", &[]);
    put(&mut state, 8, Y, 2, nylium);
    plant(&mut state, 8, Y + 1, 2, "crimson_fungus", &[]);
    near(&mut state, player, 8, Y + 1, 2);
    give(&mut state, player, "bone_meal", 20);
    for _ in 0..20 {
        if at(&state, 8, Y + 2, 2) == block(&state, "crimson_stem", &[("axis", "y")]) {
            break;
        }
        use_on(&mut state, 8, Y + 1, 2, 1);
    }
    assert_eq!(
        at(&state, 8, Y + 2, 2),
        block(&state, "crimson_stem", &[("axis", "y")]),
        "repeated meals grow the fungus (40% each)"
    );
    // Hanging propagule ages instead of growing a tree.
    let (mut state, player) = setup();
    plant(
        &mut state,
        2,
        Y + 1,
        4,
        "mangrove_propagule",
        &[
            ("hanging", "true"),
            ("age", "0"),
            ("stage", "0"),
            ("waterlogged", "false"),
        ],
    );
    near(&mut state, player, 2, Y + 1, 4);
    give(&mut state, player, "bone_meal", 2);
    use_on(&mut state, 2, Y + 1, 4, 1);
    assert_eq!(
        at(&state, 2, Y + 1, 4),
        block(
            &state,
            "mangrove_propagule",
            &[
                ("hanging", "true"),
                ("age", "1"),
                ("stage", "0"),
                ("waterlogged", "false")
            ]
        ),
        "hanging propagule ages one stage"
    );
}

#[test]
fn ice_random_tick_melts_in_block_light() {
    let (mut state, _) = setup();
    state
        .gamerules
        .insert("random_tick_speed".into(), FAST.into());
    let ice = block(&state, "ice", &[]);
    let glowstone = block(&state, "glowstone", &[]);
    put(&mut state, 0, Y + 1, 0, ice);
    put(&mut state, -9, Y + 1, 0, ice);
    put(&mut state, 1, Y + 1, 0, glowstone);
    // Isolate the platform's other water from the evaporation budget.
    let stone = state.registry.states.stone;
    put(&mut state, 5, Y + 1, 2, stone);
    let volume = |state: &TickState, x, z| {
        crate::fluids::hydro::free(
            state,
            BlockPos { x, y: Y + 1, z },
            crate::fluids::Fluid::Water,
        )
        .unwrap_or(0)
    };
    let mut melted = false;
    for _ in 0..30 {
        run(&mut state, 1);
        if !melted && at(&state, 0, Y + 1, 0) != ice {
            assert_eq!(at(&state, 0, Y + 1, 0), state.registry.states.water);
            assert_eq!(volume(&state, 0, 0), 48_000);
            melted = true;
        }
    }
    assert!(melted);
    let mut spread = 0_u64;
    for x in -10..=10 {
        for z in -10..=10 {
            if (x, z) != (0, 0) {
                spread += u64::from(volume(&state, x, z));
            }
        }
    }
    let remaining = volume(&state, 0, 0);
    assert!(remaining >= 6_000 && spread >= 6_000);
    assert_eq!(
        spread + u64::from(remaining) + state.world.hydro.vapour.rows.values().sum::<u64>(),
        48_000
    );
    assert_eq!(
        at(&state, -9, Y + 1, 0),
        ice,
        "sky light alone must not melt ice"
    );
}

#[test]
fn snow_random_tick_melts_in_block_light() {
    let (mut state, _) = setup();
    state
        .gamerules
        .insert("random_tick_speed".into(), FAST.into());
    let snow = block(&state, "snow", &[("layers", "1")]);
    let glowstone = block(&state, "glowstone", &[]);
    put(&mut state, 0, Y + 1, 0, snow);
    put(&mut state, -9, Y + 1, 0, snow);
    put(&mut state, 1, Y + 1, 0, glowstone);
    run(&mut state, 30);
    assert_eq!(at(&state, 0, Y + 1, 0), state.registry.states.air);
    assert_eq!(
        at(&state, -9, Y + 1, 0),
        snow,
        "sky light alone must not melt snow"
    );
}
