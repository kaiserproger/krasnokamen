use super::*;
use crate::dimensions::Dimension;
use std::sync::Arc;

#[path = "natural_spawn_water_tests.rs"]
mod water_tests;

struct Flat {
    air: u32,
    floor: u32,
    biome: &'static str,
    y: i32,
    dimension: Dimension,
}

impl mc_world::ChunkGenerator for Flat {
    fn generate(&self, pos: mc_world::ChunkPos) -> mc_world::Chunk {
        let mut chunk = mc_world::Chunk::empty_with_geometry(
            pos,
            mc_world::BlockStateId(self.air),
            mc_data::Identifier::parse(self.biome).unwrap(),
            self.dimension.geometry(),
        );
        for x in 0..16 {
            for z in 0..16 {
                chunk.set_block(x, self.y - 1, z, mc_world::BlockStateId(self.floor));
            }
        }
        chunk
    }
}

fn flat(biome: &'static str, y: i32) -> TickState {
    flat_in(biome, y, Dimension::Overworld, 4)
}

fn flat_in(biome: &'static str, y: i32, dimension: Dimension, radius: i32) -> TickState {
    flat_in_with_registry(
        biome,
        y,
        dimension,
        radius,
        Arc::new(crate::registry::CoreRegistry::load(None).unwrap()),
    )
}

fn flat_with_registry(
    biome: &'static str,
    y: i32,
    registry: Arc<crate::registry::CoreRegistry>,
) -> TickState {
    flat_in_with_registry(biome, y, Dimension::Overworld, 4, registry)
}

fn flat_in_with_registry(
    biome: &'static str,
    y: i32,
    dimension: Dimension,
    radius: i32,
    registry: Arc<crate::registry::CoreRegistry>,
) -> TickState {
    let generator = Arc::new(Flat {
        air: registry.states.air,
        floor: registry.states.grass_block,
        biome,
        y,
        dimension,
    });
    let mut world = crate::world::ChunkWorld::in_dimension(
        42,
        dimension,
        generator,
        &registry,
        mc_world::BlockStateId(registry.states.air),
        [0, y, 0],
    );
    let wanted = crate::world::chunks_in_radius(mc_world::ChunkPos { x: 0, z: 0 }, radius)
        .into_iter()
        .map(|pos| (pos, 0))
        .collect();
    world.ensure_blocking(&wanted);
    let active = world.chunks().map(|chunk| chunk.pos).collect();
    world.set_active_chunks(active, 0);
    let mut state = TickState::new(registry, world, radius, 512);
    state.dimension = dimension;
    state.day_time = 18_000;
    state
}

fn accepts(state: &TickState, name: &str, pos: [f64; 3], seed: u64) -> bool {
    let id = state
        .registry
        .entity_types
        .id_of(&mc_data::Identifier::parse(name).unwrap())
        .unwrap();
    let blueprint = state.registry.blueprint(id).unwrap();
    let block = pos.map(|v| v.floor() as i32);
    fits_habitat(state, blueprint, pos, block)
        && light_and_space_allow(state, blueprint, pos, block, &mut Rng(seed))
}

#[test]
fn spawn_box_magma_pack_needs_three_blocks_but_birth_uses_the_rolled_size() {
    let mut state = flat_in("minecraft:basalt_deltas", 55, Dimension::Nether, 4);
    let (air, stone) = (state.registry.states.air, state.registry.states.stone);
    // Two attempts at the same point, both across the chunk boundary from
    // the sampled column. The roof changes neither its height nor the draw.
    let pack = |state: &mut TickState| {
        let players = [[47.5, 55.0, -16.5]];
        census(state, &players);
        let mut rng = Rng(3732);
        let mut changes = ChangeSet::default();
        spawn_group_in_column(
            state,
            &players,
            [2, -16],
            MobCategory::Monster,
            2,
            &mut rng,
            &mut changes,
        );
        (changes.entities_spawned, rng.0)
    };
    state.world.set_block(-1, 57, -17, stone);
    let (blocked, after_blocked) = pack(&mut state);
    assert!(blocked.is_empty(), "two-high magma births: {blocked:?}");
    assert!(state.entities.is_empty());

    state.world.set_block(-1, 57, -17, air);
    state.world.set_block(-1, 58, -17, stone);
    let (born, after_clear) = pack(&mut state);
    assert_eq!(after_clear, after_blocked);
    assert_eq!(born.len(), 1, "the first newborn blocks the second attempt");
    let slot = state.entities.slot_of(born[0]).unwrap();
    assert_eq!(state.entities.pos(slot), [-0.5, 55.0, -16.5]);
    assert_eq!(category_of(&state, slot), MobCategory::Monster);
    assert_eq!(state.spawn_census.global[0], 1);
    let body = state.entities.body(slot);
    let magma = mc_blueprint::contract_dimensions("minecraft:magma_cube");
    assert_eq!(crate::mounts::name(&state, slot), "minecraft:magma_cube");
    let size = f64::from(state.entities.row(slot).loot.slime_size.unwrap());
    assert!(size < magma.spawn_dimensions_scale);
    assert_eq!(body.half_width, magma.half_width() * size);
    assert_eq!(body.height, magma.height * size);
}

#[test]
fn spawn_box_magma_intersects_shapes_not_materials_at_negative_edges() {
    let mut state = flat_in("minecraft:basalt_deltas", 55, Dimension::Nether, 4);
    let pos = [-0.5, 55.0, -16.5];
    let fits = |s: &TickState| accepts(s, "minecraft:magma_cube", pos, 0);
    let blocks = &state.registry.blocks;
    let id = |name| {
        blocks
            .block(&mc_data::Identifier::parse(name).unwrap())
            .unwrap()
            .default
            .0
    };
    let slab = mc_data::Identifier::parse("minecraft:stone_slab").unwrap();
    let top = blocks
        .by_name_and_props_or_default(&slab, &[("type".into(), "top".into())])
        .unwrap()
        .0;
    let stone = state.registry.states.stone;
    // A full-height side light is also a wall, even for light-agnostic magma.
    for ((x, y, z), block, allowed) in [
        ((-3, 55, -18), stone, true),
        ((0, 55, -17), id("minecraft:lava"), true),
        ((-1, 57, -17), top, true),
        ((0, 55, -17), id("minecraft:glowstone"), false),
        ((-2, 55, -18), stone, false),
        ((-1, 57, -17), id("minecraft:stone_slab"), false),
        ((0, 54, -17), id("minecraft:oak_fence"), false),
    ] {
        let previous = state.world.block_at(x, y, z).unwrap();
        state.world.set_block(x, y, z, block);
        assert_eq!(fits(&state), allowed, "block {block} at {x},{y},{z}");
        state.world.set_block(x, y, z, previous);
    }
    // The outer column, not the candidate's own column, is nonresident.
    assert!(!accepts(
        &state,
        "minecraft:magma_cube",
        [-63.5, 55.0, 0.5],
        0
    ));
}

#[test]
fn spawn_box_magma_distinguishes_hard_collision_from_body_overlap() {
    let mut state = flat_in("minecraft:basalt_deltas", 55, Dimension::Nether, 4);
    for (i, (name, x, allowed)) in [
        ("minecraft:zombie", -0.5, false),
        ("minecraft:zombie", 0.5, true),
        ("minecraft:minecart", 0.5, true),
        ("minecraft:shulker", 1.5, true),
        ("minecraft:shulker", 0.5, false),
        ("minecraft:oak_boat", 0.5, false),
    ]
    .into_iter()
    .enumerate()
    {
        let z = -16.5 + 4.0 * i as f64;
        let id = state.registry.entity_type_id(name).unwrap();
        state.spawn_mob(id, [x, 55.0, z], 20.0);
        census(&mut state, &[]);
        assert_eq!(
            accepts(&state, "minecraft:magma_cube", [-0.5, 55.0, z], 0),
            allowed,
            "{name} at {x},55,{z}"
        );
    }

    let ghast = state
        .registry
        .entity_type_id("minecraft:happy_ghast")
        .unwrap();
    let id = state.spawn_mob(ghast, [2.0, 55.0, 8.5], 20.0);
    let slot = state.entities.slot_of(id).unwrap();
    census(&mut state, &[]);
    let clear = |s: &TickState| accepts(s, "minecraft:magma_cube", [-0.5, 55.0, 8.5], 0);
    assert!(clear(&state));
    // 26.3 HappyGhast.STAYS_STILL, also the server's still-timeout flag.
    crate::special_mobs::metadata(
        &mut state,
        slot,
        19,
        mc_data::entity_data_value::EntityDataValue::Boolean(true),
    );
    assert!(!clear(&state));
}

#[test]
fn spawn_box_sulfur_uses_its_own_scale_and_hard_entity_margin() {
    // The 26.3 sulfur_caves entry is not in the embedded fallback table.
    // Exercise admission in that biome without substituting a spawn list.
    let mut state = flat("minecraft:sulfur_caves", 55);
    let boat = state.registry.entity_type_id("minecraft:oak_boat").unwrap();
    let id = state.spawn_mob(boat, [0.6775002, 55.0, 0.5], 20.0);
    let slot = state.entities.slot_of(id).unwrap();
    let admits = |s: &TickState| {
        (0..128).any(|seed| accepts(s, "minecraft:sulfur_cube", [-0.5, 55.0, 0.5], seed))
    };
    // 26.3: sulfur half width 0.49 + boat half width 0.6875. The
    // hard-entity search expands by 1e-7; neither pose touches the body.
    census(&mut state, &[]);
    assert!(admits(&state));
    state.entities.set_pos(slot, [0.67750005, 55.0, 0.5]);
    census(&mut state, &[]);
    assert!(!admits(&state));
}

#[test]
fn spawn_box_slime_checks_the_flank_after_the_underground_draw() {
    let mut state = flat("minecraft:plains", 39);
    let pos = [32.5, 39.0, 0.5];
    let at = [32, 39, 0];
    let attempt = |s: &TickState| {
        let id = s.registry.entity_type_id("minecraft:slime").unwrap();
        let bp = s.registry.blueprint(id).unwrap();
        let mut rng = Rng(2);
        let allowed =
            fits_habitat(s, bp, pos, at) && light_and_space_allow(s, bp, pos, at, &mut rng);
        (allowed, rng.0)
    };
    let (open, drawn) = attempt(&state);
    assert!(open);
    state
        .world
        .set_block(31, 39, 0, state.registry.states.stone);
    assert_eq!(attempt(&state), (false, drawn));
}

#[test]
fn hostile_spawn_rejects_submerged_plants_but_keeps_dry_and_swimmer_habitats() {
    let mut state = flat("minecraft:plains", 65);
    let pos = [0.5, 65.0, 0.5];
    let land_mobs = ["minecraft:zombie", "minecraft:skeleton"];
    for mob in land_mobs {
        assert!(
            (0..128).any(|seed| accepts(&state, mob, pos, seed)),
            "{mob} dry"
        );
    }
    let block = |name: &str| {
        state
            .registry
            .blocks
            .block(&mc_data::Identifier::parse(name).unwrap())
            .unwrap()
            .default
            .0
    };
    let kelp_plant = block("minecraft:kelp_plant");
    let kelp = block("minecraft:kelp");
    let water = block("minecraft:water");
    for (habitat, lower, upper) in [("kelp", kelp_plant, kelp), ("water", water, water)] {
        state.world.set_block(0, 65, 0, lower);
        state.world.set_block(0, 66, 0, upper);
        for mob in land_mobs {
            assert!(
                (0..128).all(|seed| !accepts(&state, mob, pos, seed)),
                "{mob} {habitat}"
            );
        }
    }
    assert!(
        (0..128).any(|seed| accepts(&state, "minecraft:cod", pos, seed)),
        "cod water"
    );
}

#[test]
fn natural_drowned_obey_ocean_and_river_admission() {
    let content = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/vanilla/26.3");
    let mut registry = crate::registry::CoreRegistry::load(Some(&content)).unwrap();
    let ocean = "minecraft:deep_lukewarm_ocean";
    let river = "minecraft:frozen_river";
    for name in [ocean, river] {
        let biome = mc_data::Identifier::parse(name).unwrap();
        // Isolate the admission of an already selected drowned. Keep the
        // stock entry (including its count) and the real biome tags.
        let entry = registry
            .biome_spawns
            .exact_entries(&biome, "monster")
            .iter()
            .find(|entry| entry.entity_type.as_str() == "minecraft:drowned")
            .unwrap()
            .clone();
        registry
            .biome_spawns
            .define_biome_spawns(biome, [("monster".into(), vec![entry])].into());
    }
    let drowned = registry.entity_type_id("minecraft:drowned").unwrap();
    let registry = Arc::new(registry);
    let count = |biome, y, levels: &[(i32, u32)]| {
        let mut state = flat_with_registry(biome, 65, Arc::clone(&registry));
        for x in 29..=35 {
            for z in -3..=3 {
                for &(level, block) in levels {
                    state.world.set_block(x, level, z, block);
                }
            }
        }
        let players = [[0.5, 65.0, 0.5]];
        census(&mut state, &players);
        let mut changes = ChangeSet::default();
        let mut births = 0;
        for seed in 0..1024 {
            spawn_group_at(
                &mut state,
                &players,
                [32, y, 0],
                MobCategory::Monster,
                1,
                &mut Rng(seed),
                &mut changes,
            );
            if let Some(id) = changes.entities_spawned.pop() {
                let slot = state.entities.slot_of(id).unwrap();
                assert!(state.entities.mob_slots(drowned).any(|mob| mob == slot));
                assert_eq!(state.entities.pos(slot)[1], f64::from(y));
                births += 1;
                state.remove_entity(slot);
                census(&mut state, &players);
            }
        }
        births
    };
    let water = registry.states.water;
    let stone = registry.states.stone;
    let deep_water = [(56, water), (57, water), (58, water), (59, water)];
    let deep = count(ocean, 57, &deep_water);
    let shallow = count(ocean, 58, &deep_water);
    let seabed = count(ocean, 49, &[(48, stone), (49, water), (50, water)]);
    let river_submerged = count(river, 58, &deep_water);
    let river_surface = count(river, 60, &[(59, water), (60, water)]);
    let river_dry = count(river, 65, &[]);
    assert_eq!(
        [shallow, seabed, river_dry],
        [0, 0, 0],
        "drowned at sea level − 5, immediately on the seabed, or out of water",
    );
    assert!((12..40).contains(&deep), "deep ocean: {deep}/1024");
    assert!(
        (45..95).contains(&river_submerged),
        "river: {river_submerged}/1024",
    );
    assert!(
        (45..95).contains(&river_surface),
        "river surface: {river_surface}/1024",
    );
    eprintln!(
        "1024 attempts per habitat: deep={deep}, river={river_submerged}, river surface={river_surface}, invalid=[{shallow}, {seabed}, {river_dry}]"
    );
}

#[test]
fn hostile_gap_spawn_support_rejects_glass_and_bottom_slabs() {
    let mut state = flat("minecraft:plains", 65);
    for (name, slab_type, allowed) in [
        ("stone", None, true),
        ("glass", None, false),
        ("tinted_glass", None, false),
        ("white_stained_glass", None, false),
        ("stone_slab", Some("bottom"), false),
        ("stone_slab", Some("top"), true),
        ("stone_slab", Some("double"), true),
    ] {
        let name = mc_data::Identifier::parse(format!("minecraft:{name}")).unwrap();
        let block = state.registry.blocks.block(&name).unwrap();
        let mut props = state
            .registry
            .blocks
            .by_id(block.default)
            .unwrap()
            .properties
            .clone();
        if let Some(value) = slab_type {
            props.iter_mut().find(|(key, _)| key == "type").unwrap().1 = value.into();
        }
        let floor = state
            .registry
            .blocks
            .by_name_and_props(&name, &props)
            .unwrap()
            .0;
        state.world.set_block(0, 64, 0, floor);
        assert_eq!(
            valid_support(&state, 0, 64, 0, MobCategory::Monster, &[]),
            allowed,
            "{name} {slab_type:?}"
        );
    }
}

#[test]
fn hostile_columns_use_the_outer_128_block_area() {
    let mut outer = 0;
    for seed in 0..1024 {
        let [x, z] = spawn_column([0.5, 65.0, 0.5], MobCategory::Monster, &mut Rng(seed));
        let distance = f64::from(x * x + z * z).sqrt();
        assert!(distance < 130.0);
        outer += usize::from(distance > 80.0);
    }
    assert!(
        outer > 400,
        "hostile candidates must not concentrate inside 64 blocks: {outer}"
    );
}

#[test]
fn hostile_height_sampling_keeps_invalid_air_and_solid_attempts() {
    let state = flat("minecraft:plains", 65);
    let mut floor = 0;
    let mut below = false;
    for seed in 0..512 {
        let y = spawn_height(&state, 0, 0, MobCategory::Monster, &mut Rng(seed)).unwrap();
        assert!((-64..=65).contains(&y));
        floor += usize::from(y == 65);
        below |= y < 64;
    }
    assert!(
        below && floor < 20,
        "do not retry until a valid surface is found: {floor}"
    );
}

/// The block-by-block walk `hostile::height` used before its section skip.
fn walked_top(state: &TickState, x: i32, z: i32, max_y: i32) -> Option<i32> {
    let min_y = state.dimension.geometry().min_y();
    let mut top = max_y - 1;
    while state
        .registry
        .materials
        .classify(state.world.block_at(x, top, z)?)
        == BlockMaterial::Air
    {
        top -= 1;
        if top < min_y {
            return None;
        }
    }
    Some(top)
}

fn walked_height(state: &TickState, top: Option<i32>, max_y: i32, rng: &mut Rng) -> Option<i32> {
    let min_y = state.dimension.geometry().min_y();
    let ceiling = (top? + 1).min(max_y - 1);
    Some(min_y + rng.below((ceiling - min_y + 1) as u64) as i32)
}

fn walk_limit(state: &TickState) -> i32 {
    match state.dimension {
        Dimension::Nether => 128,
        _ => state.dimension.geometry().max_y(),
    }
}

fn compare_columns(state: &TickState, columns: impl IntoIterator<Item = (i32, i32)>) {
    let max_y = walk_limit(state);
    let edits = hostile::overlay_columns(state);
    for (x, z) in columns {
        let mask = edits.get(&(x, z)).copied().unwrap_or(0);
        let top = walked_top(state, x, z, max_y);
        assert_eq!(
            hostile::column_top(state, x, z, max_y, mask),
            top,
            "{:?} column {x},{z}",
            state.dimension
        );
        let (mut old, mut pass, mut single) = (Rng(7), Rng(7), Rng(7));
        let expected = walked_height(state, top, max_y, &mut old);
        let batch = hostile::height_with_edits(state, x, z, mask, &mut pass);
        let direct = hostile::height(state, x, z, &mut single);
        assert_eq!((batch, pass.0), (expected, old.0), "pass {x},{z}");
        assert_eq!((direct, single.0), (expected, old.0), "single {x},{z}");
    }
}

#[test]
fn hostile_column_top_matches_the_block_walk_with_floaters_overlay_and_missing_chunks() {
    let mut state = flat("minecraft:plains", 65);
    let stone = state.registry.states.stone;
    let air = state.registry.states.air;
    let max_y = state.dimension.geometry().max_y();
    // Floaters in distinct sections, the world's top and bottom cells, a hole in
    // the flat floor, and a column that is air all the way down.
    for (x, y, z) in [(3, 200, 3), (17, max_y - 1, 5), (40, -64, 0), (-5, 100, 9)] {
        state.world.set_block(x, y, z, stone);
    }
    for y in -64..65 {
        state.world.set_block(8, y, 8, air);
    }
    state.world.fold_overlay();
    let compare = |state: &TickState| {
        let zs = [-70, -17, -1, 0, 3, 5, 8, 9, 15, 16, 70, 79];
        let columns = (-70..80).flat_map(|x| zs.into_iter().map(move |z| (x, z)));
        compare_columns(state, columns.chain([(4000, 4000)]));
    };
    compare(&state);
    // Remove the top floater and add one beneath the old top.
    state.world.set_block(3, 200, 3, air);
    state.world.set_block(3, 150, 3, stone);
    assert!(!state.world.overlay_is_empty());
    compare(&state);
}

#[test]
fn hostile_top_tracks_pending_and_folded_columns_in_each_dimension() {
    for dimension in Dimension::ALL {
        let mut state = flat_in("minecraft:plains", 65, dimension, 1);
        let stone = state.registry.states.stone;
        let air = state.registry.states.air;
        let air_variant = |name| {
            state
                .registry
                .blocks
                .block(&mc_data::Identifier::parse(name).unwrap())
                .unwrap()
                .default
                .0
        };
        let cave = air_variant("minecraft:cave_air");
        let void = air_variant("minecraft:void_air");
        let last = walk_limit(&state) - 1;
        let columns = [
            (-16, -1),
            (-1, -16),
            (-1, -1),
            (0, 0),
            (1, 0),
            (48, 0),
            (49, 0),
            (50, 0),
        ];
        for (x, y, z, id) in [
            (-16, 85, -1, stone),
            (-16, 97, -1, stone),
            (-1, 64, -16, air),
            (-1, dimension.geometry().min_y(), -16, stone),
            (-1, 64, -1, air),
            (0, 128, 0, stone),
            (1, 127, 0, stone),
            // Missing chunks: an edit at the ceiling, a gap before the
            // edit, and a contiguous overlay prefix starting with air.
            (48, last, 0, stone),
            (49, last - 1, 0, stone),
            (50, last, 0, air),
            (50, last - 1, 0, stone),
        ] {
            state.world.set_block(x, y, z, id);
        }
        compare_columns(&state, columns);
        state.world.fold_overlay();
        compare_columns(&state, columns);
        // Same tick, different pending columns. Remove a resident top and
        // replace an edit twice; neither an old mask nor an old top is valid.
        state.world.set_block(-16, 97, -1, air);
        state.world.set_block(-16, 84, -1, stone);
        state.world.set_block(-1, 106, -1, stone);
        state.world.set_block(-1, 106, -1, cave);
        state.world.set_block(0, 122, 0, void);
        state.world.set_block(1, 127, 0, air);
        compare_columns(&state, columns);
        state.world.fold_overlay();
        compare_columns(&state, columns);
        let missing = mc_world::ChunkPos { x: 3, z: 0 };
        let wanted = [(missing, 0)].into_iter().collect();
        state.world.ensure_blocking(&wanted);
        assert!(state.world.has_chunk(3, 0));
        compare_columns(&state, columns);
        state.world.fold_overlay();
        assert!(state.world.overlay_is_empty());
        compare_columns(&state, columns);

        // Equal-size overlays on consecutive passes at the same tick.
        for x in [-16, -1] {
            state.world.set_block(x, 117, -1, stone);
            compare_columns(&state, columns);
            state.world.fold_overlay();
        }
    }
}

/// The chunk walk `hostile::run` used before its visited set: every earlier
/// observer is re-tested for every chunk of every observer's square.
fn old_hostile_run(
    state: &mut TickState,
    players: &[[f64; 3]],
    rng: &mut Rng,
    changes: &mut ChangeSet,
) {
    let category = MobCategory::Monster;
    let cap = natural_cap(state, category);
    let global_cap = cap * state.spawn_census.eligible.len() / 289;
    let max_y = walk_limit(state);
    for (observer, player) in players.iter().enumerate() {
        let cell = chunk_of(*player);
        for x in cell.0 - 8..=cell.0 + 8 {
            for z in cell.1 - 8..=cell.1 + 8 {
                let room = global_cap.saturating_sub(state.spawn_census.global[0]);
                if room == 0 {
                    return;
                }
                if !state.spawn_census.eligible.contains(&(x, z))
                    || players[..observer]
                        .iter()
                        .any(|p| near_chunks(chunk_of(*p), (x, z)))
                    || !players.iter().any(|p| {
                        (p[0] - f64::from(x * 16 + 8)).powi(2)
                            + (p[2] - f64::from(z * 16 + 8)).powi(2)
                            < SPAWN_MAX * SPAWN_MAX
                    })
                {
                    continue;
                }
                let x = x * 16 + rng.below(16) as i32;
                let z = z * 16 + rng.below(16) as i32;
                let top = walked_top(state, x, z, max_y);
                if let Some(y) = walked_height(state, top, max_y, rng) {
                    spawn_group_at(state, players, [x, y, z], category, room, rng, changes);
                }
            }
        }
    }
}

#[test]
fn hostile_attempts_visit_each_shared_chunk_once_in_the_old_order() {
    let outcome = |old: bool| {
        let mut state = flat("minecraft:plains", 65);
        for connection in 1..=5_u64 {
            let _ = crate::tick::run_tick(
                &mut state,
                &[crate::boundary::PlayerInput::Join {
                    connection: mc_domain::ConnectionId(connection),
                    uuid: uuid::Uuid::from_u128(u128::from(connection)),
                    name: format!("observer{connection}"),
                    permission_level: 0,
                }],
            );
        }
        // Overlapping squares, one far observer whose square only partly
        // lies in the resident flat world, and two in the same chunk.
        let spots = [
            [0.5, 65.0, 0.5],
            [40.5, 65.0, 0.5],
            [44.5, 65.0, 60.5],
            [3.5, 65.0, 2.5],
            [-50.5, 65.0, 10.5],
        ];
        let mut observers: Vec<_> = state
            .players
            .keys()
            .map(|id| (*id, state.entities.slot_of(*id).unwrap()))
            .collect();
        observers.sort_by_key(|(id, _)| id.0);
        for ((_, slot), spot) in observers.iter().zip(spots) {
            state.entities.set_pos(*slot, spot);
        }
        let positions: Vec<[f64; 3]> = observers
            .iter()
            .map(|(_, slot)| state.entities.pos(*slot))
            .collect();
        state.day_time = 18_000;
        census(&mut state, &positions);
        let mut rng = Rng(99);
        let mut changes = ChangeSet::default();
        if old {
            old_hostile_run(&mut state, &positions, &mut rng, &mut changes);
        } else {
            hostile::run(&mut state, &positions, &mut rng, &mut changes);
        }
        let spawned: Vec<[f64; 3]> = changes
            .entities_spawned
            .iter()
            .map(|id| state.entities.pos(state.entities.slot_of(*id).unwrap()))
            .collect();
        (rng.0, spawned)
    };
    let (old_rng, old_spawned) = outcome(true);
    let (new_rng, new_spawned) = outcome(false);
    assert!(old_rng != 99, "the walk drew random numbers");
    assert_eq!((new_rng, new_spawned), (old_rng, old_spawned));
}

#[test]
fn hostile_walk_sees_unfolded_floor_removals_before_drawing_pack_members() {
    // At the bottom of the world the only two height samples are the floor
    // and the air above it. A removed floor leaves no height (and no draw).
    let outcome = |old: bool| {
        let mut state = flat("minecraft:plains", -63);
        let players = [[0.5, -63.0, 0.5]];
        // A write to a missing chunk survives a fold, even though the
        // current tick's touched-chunk list no longer mentions it.
        let chunk = mc_world::ChunkPos { x: -5, z: -4 };
        for x in -80..-64 {
            for z in -64..-48 {
                state.world.set_block(x, -64, z, state.registry.states.air);
            }
        }
        state.world.fold_overlay();
        state
            .world
            .ensure_blocking(&[(chunk, 0)].into_iter().collect());
        let active = state.world.chunks().map(|chunk| chunk.pos).collect();
        state.world.set_active_chunks(active, state.tick);
        assert_eq!(
            state.world.stored_block_at(-80, -64, -64),
            Some(state.registry.states.grass_block)
        );
        assert_eq!(
            state.world.block_at(-80, -64, -64),
            Some(state.registry.states.air)
        );
        census(&mut state, &players);
        let mut rng = Rng(99);
        let mut changes = ChangeSet::default();
        if old {
            old_hostile_run(&mut state, &players, &mut rng, &mut changes);
        } else {
            hostile::run(&mut state, &players, &mut rng, &mut changes);
        }
        let pack: Vec<_> = changes
            .entities_spawned
            .iter()
            .map(|id| {
                let slot = state.entities.slot_of(*id).unwrap();
                (state.entities.body(slot).kind, state.entities.pos(slot))
            })
            .collect();
        (rng.0, pack)
    };
    let expected = outcome(true);
    assert!(!expected.1.is_empty());
    assert_eq!(outcome(false), expected);
}

#[test]
fn hostile_edits_preserve_the_rng_stream_and_ordered_births() {
    let play = |run: fn(&mut TickState, &[[f64; 3]], &mut Rng, &mut ChangeSet)| {
        let mut state = flat("minecraft:plains", 65);
        let players = [[0.5, 65.0, 0.5], [-15.5, 65.0, -15.5], [22.5, 65.0, 0.5]];
        let mut rng = Rng(23);
        let mut stream = Vec::new();
        let mut births = Vec::new();
        for tick in 1..=16 {
            state.tick = tick;
            if tick % 3 == 0 {
                state.world.fold_overlay();
            }
            // Alter the actual first attempt, not a nearby unused column.
            // All-air columns must not draw a height or roll a pack.
            let mut preview = Rng(rng.0);
            let x = -64 + preview.below(16) as i32;
            let z = -64 + preview.below(16) as i32;
            state.world.set_block(x, 64, z, state.registry.states.air);
            if tick % 2 == 0 {
                state
                    .world
                    .set_block(x, 111, z, state.registry.states.stone);
            }
            census(&mut state, &players);
            let mut changes = ChangeSet::default();
            run(&mut state, &players, &mut rng, &mut changes);
            stream.push((rng.0, state.spawn_census.global));
            for id in changes.entities_spawned {
                let slot = state.entities.slot_of(id).unwrap();
                let kind = state.entities.body(slot).kind;
                births.push((tick, id, kind, state.entities.pos(slot)));
            }
        }
        (stream, births, rng.next())
    };
    let reference = play(old_hostile_run);
    assert!(!reference.1.is_empty());
    assert_eq!(play(hostile::run), reference);
}

#[test]
fn surface_slimes_require_swamp_habitat() {
    let state = flat("minecraft:plains", 65);
    assert!((0..128).all(|seed| !accepts(&state, "minecraft:slime", [0.5, 65.0, 0.5], seed)));
    assert!((0..128).any(|seed| accepts(&state, "minecraft:zombie", [0.5, 65.0, 0.5], seed)));
}

#[test]
fn swamp_slimes_respect_moon_altitude_and_light() {
    let mut state = flat("minecraft:swamp", 65);
    assert!((0..256).any(|seed| accepts(&state, "minecraft:slime", [0.5, 65.0, 0.5], seed)));
    state.day_time += 4 * 24_000;
    assert!((0..256).all(|seed| !accepts(&state, "minecraft:slime", [0.5, 65.0, 0.5], seed)));
    state.day_time = 6_000;
    assert!((0..128).all(|seed| !accepts(&state, "minecraft:slime", [0.5, 65.0, 0.5], seed)));
    let high = flat("minecraft:swamp", 70);
    assert!((0..128).all(|seed| !accepts(&high, "minecraft:slime", [0.5, 70.0, 0.5], seed)));
}

#[test]
fn underground_slimes_require_seeded_chunks_and_ignore_light() {
    let mut state = flat("minecraft:plains", 39);
    state.day_time = 6_000;
    // Java Random slime-chunk vectors for world seed 42: (2,0) yes,
    // (0,0) no. Open daytime sky intentionally rejects ordinary monsters.
    assert!((0..256).any(|seed| accepts(&state, "minecraft:slime", [32.5, 39.0, 0.5], seed)));
    assert!((0..256).all(|seed| !accepts(&state, "minecraft:slime", [0.5, 39.0, 0.5], seed)));
    assert!((0..256).all(|seed| !accepts(&state, "minecraft:zombie", [32.5, 39.0, 0.5], seed)));
    let high = flat("minecraft:plains", 40);
    assert!((0..256).all(|seed| !accepts(&high, "minecraft:slime", [32.5, 40.0, 0.5], seed)));
}

#[test]
fn distant_hostiles_despawn_on_non_spawn_cycle_ticks() {
    let mut state = flat("minecraft:plains", 65);
    let _ = crate::tick::run_tick(
        &mut state,
        &[crate::boundary::PlayerInput::Join {
            connection: mc_domain::ConnectionId(1),
            uuid: uuid::Uuid::new_v4(),
            name: "observer".into(),
            permission_level: 0,
        }],
    );
    let zombie = state
        .registry
        .entity_types
        .id_of(&mc_data::Identifier::parse("minecraft:zombie").unwrap())
        .unwrap();
    let id = state.spawn_mob(zombie, [0.5, 250.0, 0.5], 20.0);
    state.tick = 21;
    let mut changes = ChangeSet::default();
    run(&mut state, &mut changes);
    assert!(changes.entities_removed.contains(&id));
}

#[test]
fn hostile_attempts_run_between_twenty_tick_passes() {
    let mut state = flat("minecraft:plains", 65);
    let _ = crate::tick::run_tick(
        &mut state,
        &[crate::boundary::PlayerInput::Join {
            connection: mc_domain::ConnectionId(1),
            uuid: uuid::Uuid::new_v4(),
            name: "observer".into(),
            permission_level: 0,
        }],
    );
    let mut spawned = 0;
    for tick in 21..200 {
        if tick % 20 == 0 {
            continue;
        }
        state.tick = tick;
        let mut changes = ChangeSet::default();
        run(&mut state, &mut changes);
        for id in changes.entities_spawned {
            let slot = state.entities.slot_of(id).unwrap();
            if category_of(&state, slot) == MobCategory::Monster {
                spawned += 1;
            }
        }
    }
    assert!(
        spawned > 0,
        "hostiles attempt spawning every tick, not once per second"
    );
}

#[test]
fn local_counts_use_128_block_circle_from_chunk_centers() {
    let mut state = flat("minecraft:plains", 65);
    let zombie = state.registry.zombie_type_id;
    state.world.ensure_blocking(
        &[(8, 8), (7, 0), (-8, 0)]
            .map(|(x, z)| (mc_world::ChunkPos { x, z }, 0))
            .into_iter()
            .collect(),
    );
    // Chunk (8, 8) sits inside the 17x17 square around the observer's chunk,
    // but its center (136, 136) is ~192 blocks away: outside vanilla's
    // 128-block horizontal circle.
    state.spawn_mob(zombie, [128.5, 65.0, 128.5], 20.0);
    // Chunk (7, 0) center (120, 8) is ~120 blocks away: inside the circle.
    state.spawn_mob(zombie, [112.5, 65.0, 0.5], 20.0);
    let global = census(&mut state, &[[0.5, 65.0, 0.5]]);
    assert_eq!(global[0], 2, "global cap still counts every loaded mob");
    assert_eq!(
        state.spawn_census.local_count(0, 0),
        1,
        "only the mob whose chunk center is within 128 blocks counts locally"
    );
    // Players in the same chunk can lie on opposite sides of a local-cap
    // boundary: use actual positions, not the observer's chunk center.
    state.spawn_mob(zombie, [-127.5, 65.0, 0.5], 20.0);
    census(&mut state, &[[15.9, 65.0, 8.0], [0.1, 65.0, 8.0]]);
    assert_eq!(state.spawn_census.local_count(0, 0), 1);
    assert_eq!(state.spawn_census.local_count(1, 0), 2);
}

#[test]
fn spawn_admission_allows_chunk_with_any_uncapped_observer_in_range() {
    let mut state = flat("minecraft:plains", 65);
    let zombie = state.registry.zombie_type_id;
    state.world.ensure_blocking(
        &[(mc_world::ChunkPos { x: -7, z: 0 }, 0)]
            .into_iter()
            .collect(),
    );
    // Fractional observer posts straddle chunk centers: vanilla measures
    // from actual x/z, not observer chunk centers.
    let capped = [15.9, 65.0, 0.5];
    let free = [150.5, 65.0, 0.5];
    // Fill the capped observer's circle without entering the other's: chunk
    // (-7, 0) center (-104, 8) is ~120 blocks from `capped`, ~255 from `free`.
    for i in 0..70 {
        state.spawn_mob(zombie, [-111.5 + f64::from(i) * 0.2, 65.0, 0.5], 20.0);
    }
    census(&mut state, &[capped, free]);
    assert_eq!(state.spawn_census.local_count(0, 0), 70);
    assert_eq!(state.spawn_census.local_count(1, 0), 0);
    // Chunk (4, 0) center (72, 8) is within 128 blocks of both observers, so
    // vanilla allows the spawn: at least one in-range observer is uncapped.
    assert!(
        !state
            .spawn_census
            .local_cap_reached([72.5, 65.0, 0.5], 0, 70),
        "a capped observer must not veto a chunk that an uncapped observer also covers"
    );
    // Chunk (-7, 0) is covered only by the capped observer: spawns stay
    // blocked there even though an uncapped observer exists elsewhere.
    assert!(
        state
            .spawn_census
            .local_cap_reached([-111.5, 65.0, 0.5], 0, 70),
        "a fully capped circle still blocks its own chunks"
    );
    // A chunk center beyond 128 blocks of every observer also stays blocked.
    assert!(
        state
            .spawn_census
            .local_cap_reached([600.5, 65.0, 600.5], 0, 70),
        "chunks outside every observer circle admit no spawns"
    );
}

#[test]
fn distant_players_spawn_hostiles_despite_frozen_old_population() {
    use crate::boundary::PlayerInput;
    use mc_domain::ConnectionId;

    for frozen_count in [0, 70] {
        let mut state = flat("minecraft:plains", 65);
        state.config_sim_distance = 6;
        state.config_view_distance = 6;
        crate::tick::run_tick(
            &mut state,
            &[1, 2].map(|id| PlayerInput::Join {
                connection: ConnectionId(id),
                uuid: uuid::Uuid::new_v4(),
                name: format!("observer{id}"),
                permission_level: 0,
            }),
        );
        let observers = [[0.5, 65.0, 0.5], [1312.5, 65.0, 0.5]];
        for (id, position) in [1, 2].into_iter().zip(observers) {
            let player = state.connections.entity_of(ConnectionId(id)).unwrap();
            state.players.get_mut(&player).unwrap().game_mode = crate::commands::GameMode::Creative;
            let slot = state.entities.slot_of(player).unwrap();
            state.entities.set_pos(slot, position);
        }
        state.world.ensure_blocking(&state.desired_chunks());
        state.refresh_active_chunks(state.tick + 1);
        let zombie = state.registry.zombie_type_id;
        for _ in 0..64 {
            state.spawn_mob(zombie, [8.5, 65.0, 0.5], 20.0);
        }
        // Native rows survive chunk deactivation. They must not consume the
        // cap scaled to the two current simulation areas.
        let frozen: Vec<_> = (0..frozen_count)
            .map(|_| state.spawn_mob(zombie, [656.5, 65.0, 0.5], 20.0))
            .collect();
        assert!(!state.world.is_active(41, 0));
        census(&mut state, &observers);
        assert!(state.spawn_census.eligible.len() >= 2 * 13 * 13);
        assert_eq!(state.spawn_census.local_count(0, 0), 64);
        assert_eq!(state.spawn_census.local_count(1, 0), 0);
        let started = std::time::Instant::now();
        let mut far_births = 0;
        for tick in 21..277 {
            state.tick = tick;
            let mut changes = ChangeSet::default();
            run(&mut state, &mut changes);
            for id in changes.entities_spawned {
                let slot = state.entities.slot_of(id).unwrap();
                if category_of(&state, slot) == MobCategory::Monster
                    && state.entities.pos(slot)[0] > 1200.0
                {
                    far_births += 1;
                }
            }
        }
        eprintln!(
            "natural-spawn debug loaded-host: frozen={frozen_count}, 256 passes={:?}, far births={far_births}",
            started.elapsed()
        );
        assert!(
            far_births > 0,
            "64 hostiles beside one observer must not starve another 1312 blocks away; frozen={frozen_count}"
        );
        assert!(
            frozen
                .iter()
                .all(|id| state.entities.slot_of(*id).is_some())
        );
    }
}

#[test]
fn census_excludes_unresident_rows_but_keeps_loaded_inactive_mobs() {
    let mut state = flat("minecraft:plains", 65);
    let zombie = state.registry.zombie_type_id;
    state.spawn_mob(zombie, [64.5, 65.0, 0.5], 20.0);
    state.spawn_mob(zombie, [656.5, 65.0, 0.5], 20.0);
    state
        .world
        .set_active_chunks([mc_world::ChunkPos { x: 0, z: 0 }].into_iter().collect(), 0);
    assert!(state.world.has_chunk(4, 0));
    assert!(!state.world.is_active(4, 0));
    assert!(!state.world.has_chunk(41, 0));
    assert_eq!(census(&mut state, &[[0.5, 65.0, 0.5]])[0], 1);
    assert_eq!(state.spawn_census.local_count(0, 0), 1);
    assert!(
        state
            .spawn_census
            .overlaps(&state.entities, [656.5, 65.0, 0.5], 0.3, 1.8,)
    );

    // Reuse the same bucket and body after the distant chunk loads. The
    // previous pass's nonresident result must not suppress its mob cap.
    let distant = mc_world::ChunkPos { x: 41, z: 0 };
    let wanted = [(distant, 0)].into_iter().collect();
    state.world.ensure_blocking(&wanted);
    let observers = [[0.5, 65.0, 0.5], [656.5, 65.0, 0.5]];
    assert_eq!(census(&mut state, &observers)[0], 2);
    assert_eq!(state.spawn_census.local_count(0, 0), 1);
    assert_eq!(state.spawn_census.local_count(1, 0), 1);
}
