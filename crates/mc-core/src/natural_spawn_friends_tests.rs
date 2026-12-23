//! Paired serial census and pack attempts. The reference is the single sorted
//! job and two-pass picker from 31ca7a96, not H16's older direct census.
use super::*;
use mc_data::biomes::BiomeSpawnEntry;
use mc_world::{BlockStateId, ChunkPos};
use std::time::{Duration, Instant};

#[path = "natural_spawn_census_tests.rs"]
mod census_tests;

const PLAYERS: [[f64; 3]; 4] = [
    [-63.5, 65.0, -63.5],
    [-15.5, 65.0, 16.5],
    [16.5, 65.0, -15.5],
    [64.5, 65.0, 64.5],
];

fn sorted_census(state: &mut TickState) -> [usize; 7] {
    state.spawn_census.begin();
    // Independent per-row residency and biome probe for every categorized mob.
    let entities = &state.entities;
    let mut cells = Vec::with_capacity(entities.len());
    let mut categorized = Vec::new();
    let mut max_half_width = 0.0_f64;
    for (index, body) in entities.bodies().iter().enumerate() {
        visit(0);
        if !body.alive {
            continue;
        }
        let slot = EntitySlot(index as u32);
        let cell = chunk_of(entities.positions()[index]);
        let category = (!persistent(entities, entities.row(slot))
            && state.world.has_chunk(cell.0, cell.1))
        .then(|| category_in(&state.registry, body))
        .and_then(category_index);
        cells.push((cell, body.id, category.map(|c| c as u8)));
        if category.is_some() {
            categorized.push(slot);
        }
        max_half_width = max_half_width.max(body.half_width);
    }
    cells.sort_by_key(|(cell, _, _)| *cell);
    let census = &mut state.spawn_census;
    census.max_half_width = max_half_width;
    let mut start = 0;
    while start < cells.len() {
        let cell = cells[start].0;
        let end = start + cells[start..].partition_point(|(other, _, _)| *other == cell);
        let chunk = census.chunks.entry(cell).or_default();
        chunk.active = true;
        chunk
            .entities
            .extend(cells[start..end].iter().map(|(_, id, _)| *id));
        for &(_, _, category) in &cells[start..end] {
            if let Some(index) = category {
                chunk.counts[usize::from(index)] += 1;
                census.global[usize::from(index)] += 1;
            }
        }
        start = end;
    }
    for slot in categorized {
        crate::dimensions::spawning::observe(state, slot);
    }
    finish_census(state, &PLAYERS)
}

#[test]
fn census_resolves_replaced_costs_even_without_spawn_entries() {
    let mut state = fixture();
    let cow = [1.5, 250.0, 0.5];
    let zombie = [9.5, 250.0, 0.5];
    mob(&mut state, "cow", cow);
    mob(&mut state, "zombie", zombie);
    // These share a wire type but only the custom blueprint carries a charge.
    let creeper = [1.5, 250.0, 8.5];
    let sky = [9.5, 250.0, 8.5];
    mob(&mut state, "creeper", creeper);
    let definition = mc_blueprint::MobBlueprintDef::from_json(include_str!(
        "../../../sdk/rust/examples/sky-creeper/src/sky-creeper.json"
    ))
    .unwrap();
    let key = Arc::make_mut(&mut state.registry)
        .register_blueprint(definition)
        .unwrap();
    state.spawn_mob(key, sky, 20.0);
    let dir = tempfile::tempdir().unwrap();
    let biomes = dir.path().join("worldgen/biome");
    std::fs::create_dir_all(&biomes).unwrap();
    for (charged, other, min_parallel) in [(cow, zombie, usize::MAX), (zombie, cow, 0)] {
        let source = serde_json::json!({"spawn_costs": {
            "minecraft:cow": {"charge": u8::from(charged == cow), "energy_budget": 1},
            "minecraft:zombie": {"charge": u8::from(charged == zombie), "energy_budget": 1},
            "sky-creeper:sky_creeper": {"charge": 1, "energy_budget": 1},
            "minecraft:sheep": {"charge": 1, "energy_budget": 1}
        }});
        std::fs::write(biomes.join("plains.json"), source.to_string()).unwrap();
        Arc::make_mut(&mut state.registry).biome_spawns =
            mc_data::biomes::load_biome_spawn_rules(&biomes).unwrap();
        census_with(&mut state, &PLAYERS, min_parallel, 1);
        let allowed = |at| crate::dimensions::spawning::admitted(&state, "minecraft:sheep", at);
        assert!(!allowed(charged));
        assert!(allowed(other));
        assert!(!allowed(sky));
        assert!(allowed(creeper));
    }
}
fn old_height(
    state: &TickState,
    x: i32,
    z: i32,
    category: MobCategory,
    rng: &mut Rng,
) -> Option<i32> {
    if category == MobCategory::Monster {
        return hostile::height(state, x, z, rng);
    }
    if category == MobCategory::Misc
        || (category == MobCategory::Creature && state.dimension.beds_work())
    {
        return spawn_floor(state, x, z, category);
    }
    let leaves = leaves_for_support(state, category);
    let mut picked = None;
    let mut seen = 0;
    let geometry = state.dimension.geometry();
    let ceiling = if state.dimension == crate::dimensions::Dimension::Nether {
        128
    } else {
        geometry.max_y()
    };
    for y in (geometry.min_y() + 1)..(ceiling - 2) {
        let feet = state
            .registry
            .materials
            .classify(state.world.block_at(x, y, z)?);
        let above = state
            .registry
            .materials
            .classify(state.world.block_at(x, y + 1, z)?);
        let water = feet == BlockMaterial::Water && above == BlockMaterial::Water;
        let land = feet == BlockMaterial::Air
            && above == BlockMaterial::Air
            && valid_support(state, x, y - 1, z, category, leaves);
        let valid = if aquatic(category) {
            water
                && (!matches!(
                    category,
                    MobCategory::Axolotls | MobCategory::UndergroundWaterCreature
                ) || y < 63)
        } else if category == MobCategory::Ambient {
            land && y < 63
        } else {
            land || water
        };
        if valid {
            seen += 1;
            if rng.below(seen) == 0 {
                picked = Some(y);
            }
        }
    }
    picked
}

fn old_roll<'a>(
    registry: &'a crate::registry::CoreRegistry,
    entries: &'a [BiomeSpawnEntry],
    rng: &mut Rng,
) -> Option<&'a BiomeSpawnEntry> {
    let total = supported_entries(registry, entries)
        .map(|entry| u64::from(entry.weight))
        .sum();
    if total == 0 {
        return None;
    }
    let mut roll = rng.below(total);
    for entry in supported_entries(registry, entries) {
        let weight = u64::from(entry.weight);
        if roll < weight {
            return Some(entry);
        }
        roll -= weight;
    }
    None
}

#[test]
fn reservoir_preserves_height_and_next_draw_across_overlay_and_cutoffs() {
    use crate::dimensions::Dimension;
    for dimension in Dimension::ALL {
        let mut state = fixture_in(dimension);
        // Consecutive uniform water sections still draw for every valid pair.
        let air = BlockStateId(state.registry.states.air);
        let water = BlockStateId(state.registry.states.water);
        let mut ocean = mc_world::Chunk::empty_with_geometry(
            ChunkPos { x: -5, z: 0 },
            air,
            mc_data::Identifier::parse("minecraft:ocean").unwrap(),
            dimension.geometry(),
        );
        ocean
            .sections
            .fill(mc_world::ChunkSection::filled(water, air));
        state.world.admit_prebuilt_test_chunk(ocean);
        // First feet in a uniform air section; last feet before an air seam.
        let stone = state.registry.states.stone;
        state.world.set_block(-17, 15, 0, stone);
        state.world.set_block(-33, 30, 0, stone);
        for y in [0, 13, 55, 68, 123] {
            state.world.set_block(-1, y, 0, stone);
        }
        for y in (40..44).chain(61..67).chain(124..130) {
            state.world.set_block(-1, y, 0, state.registry.states.water);
        }
        state.world.fold_overlay();
        for overlay in [false, true] {
            if overlay {
                // The prefix consumes water draws below the cutoff. The gap
                // above it must still abort, not return the selected height.
                for y in dimension.geometry().min_y() + 1..=65 {
                    state.world.set_block(4097, y, 0, water.0);
                }
                state.world.set_block(-1, 62, 0, state.registry.states.air);
                state
                    .world
                    .set_block(-1, 20, 0, state.registry.states.stone);
            }
            for x in [-80, -33, -17, -1, 0, 4096, 4097] {
                for category in CATEGORIES {
                    for seed in 0..12 {
                        let (mut a, mut b) = (Rng(seed), Rng(seed));
                        let old = old_height(&state, x, 0, category, &mut a);
                        let new = spawn_height(&state, x, 0, category, &mut b);
                        assert_eq!(
                            (new, b.0),
                            (old, a.0),
                            "{dimension:?} {category:?} x={x} overlay={overlay} seed={seed}"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn pack_roll_keeps_unsupported_and_zero_weight_entries_out_of_the_draw() {
    let registry = crate::registry::CoreRegistry::load(None).unwrap();
    let entry = |name, weight| BiomeSpawnEntry {
        entity_type: mc_data::Identifier::parse(name).unwrap(),
        weight,
        min_count: 1,
        max_count: 3,
    };
    let table = [
        entry("minecraft:cow", 0),
        entry("minecraft:arrow", u32::MAX),
        entry("minecraft:sheep", u32::MAX),
        entry("minecraft:pig", u32::MAX),
    ];
    for entries in [&table[..0], &table[..2], &table[..], &table[2..]] {
        for seed in 0..64 {
            let (mut a, mut b) = (Rng(seed), Rng(seed));
            let old = old_roll(&registry, entries, &mut a);
            let new = roll_spawn(&registry, entries, &mut b);
            assert_eq!((new, b.0), (old, a.0));
        }
    }
}

// Pre-change pack order: look up every member's exact biome before the
// cap and habitat gates. The light/slime draws and pack writes are shared.
fn old_pack(
    state: &mut TickState,
    players: &[[f64; 3]],
    column: [i32; 2],
    category: MobCategory,
    room: usize,
    rng: &mut Rng,
    changes: &mut ChangeSet,
) -> usize {
    if room == 0 || category == MobCategory::Misc {
        return 0;
    }
    debug_assert_eq!(state.spawn_census.tick, Some(state.tick));
    debug_assert_eq!(state.spawn_census.local_counts.len(), players.len());
    let Some(height) = old_height(state, column[0], column[1], category, rng) else {
        return 0;
    };
    let entries = entries_at(state, column[0], height, column[1], category).list;
    let Some(entry) = old_roll(&state.registry, entries, rng) else {
        return 0;
    };
    let Some(type_id) = state.registry.entity_types.id_of(&entry.entity_type) else {
        return 0;
    };
    let registry = Arc::clone(&state.registry);
    let Some(blueprint) = registry.blueprint(type_id) else {
        return 0;
    };
    let health = blueprint.params.max_health;
    let name = blueprint.name.as_str();
    let min = entry.min_count.min(entry.max_count).max(1);
    let max = entry.max_count.max(min);
    let size = u64::from(min) + rng.below(u64::from(max - min) + 1);
    let mut spawned = 0;
    for _ in 0..size {
        if spawned == room {
            break;
        }
        let x = column[0] + rng.below(7) as i32 - 3;
        let z = column[1] + rng.below(7) as i32 - 3;
        let y = if category == MobCategory::Creature && state.dimension.beds_work() {
            let Some(y) = spawn_floor(state, x, z, category) else {
                continue;
            };
            y
        } else {
            height
        };
        let pos = [f64::from(x) + 0.5, f64::from(y), f64::from(z) + 0.5];
        let distance = nearest_sq(players, pos);
        if distance <= SPAWN_MIN * SPAWN_MIN
            || (!players.is_empty() && distance > f64::from(category.despawn_distance()).powi(2))
            || !entries_at(state, x, y, z, category)
                .list
                .iter()
                .any(|entry| entry.entity_type.as_str() == name)
        {
            continue;
        }
        if state.spawn_census.local_cap_reached(
            pos,
            category_index(category).expect("natural category"),
            category.max_instances_per_chunk() as usize,
        ) {
            continue;
        }
        let blueprint = state
            .registry
            .blueprint(type_id)
            .expect("selected blueprint");
        let block = pos.map(|v| v.floor() as i32);
        if !fits_habitat(state, blueprint, pos, block)
            || !light_and_space_allow(state, blueprint, pos, block, rng)
            || !crate::dimensions::spawning::admitted(state, name, pos)
        {
            continue;
        }
        let id = state.spawn_mob(type_id, pos, health);
        let slot = state.entities.slot_of(id).expect("new spawn");
        crate::mob_equipment::natural(state, slot);
        observe_slot(state, slot);
        changes.entities_spawned.push(id);
        spawned += 1;
    }
    spawned
}

struct Terrain {
    air: BlockStateId,
    grass: BlockStateId,
    water: BlockStateId,
}

impl mc_world::ChunkGenerator for Terrain {
    fn generate(&self, pos: ChunkPos) -> mc_world::Chunk {
        // A biome boundary for pack members and non-empty, ordered charges
        // for endermen in the census. The outer ring can be resident-inactive.
        let biome = if pos.x == 0 {
            "warped_forest"
        } else {
            "plains"
        };
        let mut chunk =
            mc_world::Chunk::empty(pos, self.air, mc_data::Identifier::parse(biome).unwrap());
        for x in 0..16 {
            for z in 0..16 {
                chunk.set_block(x, 64, z, self.grass);
                chunk.set_block(x, 39, z, self.grass);
                if x < 8 {
                    for y in 40..44 {
                        chunk.set_block(x, y, z, self.water);
                    }
                }
            }
        }
        chunk
    }
}

fn pair() -> [TickState; 2] {
    let registry = Arc::new(crate::registry::CoreRegistry::load(None).unwrap());
    let terrain = Arc::new(Terrain {
        air: BlockStateId(registry.states.air),
        grass: BlockStateId(registry.states.grass_block),
        water: BlockStateId(registry.states.water),
    });
    let wanted = crate::world::chunks_in_radius(ChunkPos { x: 0, z: 0 }, 4)
        .into_iter()
        .map(|pos| (pos, 0))
        .collect();
    std::array::from_fn(|_| {
        let mut world = crate::world::ChunkWorld::new(
            42,
            terrain.clone(),
            &registry,
            terrain.air,
            [0, 65, 0],
            mc_world::OVERWORLD_GEOMETRY,
        );
        world.ensure_blocking(&wanted);
        assert_eq!(world.resident_count(), wanted.len());
        world.set_active_chunks(wanted.keys().copied().collect(), 0);
        TickState::new(Arc::clone(&registry), world, 4, 512)
    })
}

const ROWS: usize = 6_800;
const ROUNDS: u32 = 40;

fn measure_census(states: &mut [TickState; 2], spread: bool) {
    for state in states.iter_mut() {
        let active = crate::world::chunks_in_radius(ChunkPos { x: 0, z: 0 }, 3);
        state
            .world
            .set_active_chunks(active.into_iter().collect(), state.tick);
        let side = if spread { 9 } else { 3 };
        let mut positions = Rng(42);
        for index in 0..ROWS {
            let mut axis = || (positions.below(side) as i32 - side as i32 / 2) * 16;
            let offset = (index % 8) as f64 + 4.5;
            let x = if index.is_multiple_of(37) {
                4096
            } else {
                axis()
            };
            let pos = [f64::from(x) + offset, 65.0, f64::from(axis()) + offset];
            if spread {
                state.entities.set_pos(EntitySlot(index as u32), pos);
            } else {
                let name = ["enderman", "cow", "zombie", "squid", "bat"][index % 5];
                let slot = mob(state, name, pos);
                state.entities.row_mut(slot).persistent = index.is_multiple_of(11);
                state.entities.body_mut(slot).alive = !index.is_multiple_of(101);
            }
        }
        assert_eq!(state.entities.len(), ROWS);
        assert!(state.entities.len() < MIN_PARALLEL_ROWS);
    }
    let mut elapsed = [Duration::ZERO; 2];
    for round in 0..=ROUNDS {
        let first = round as usize % 2;
        let mut totals = [[0; 7]; 2];
        for arm in [first, 1 - first] {
            visits();
            let start = Instant::now();
            totals[arm] = if arm == 0 {
                sorted_census(&mut states[arm])
            } else {
                census(&mut states[arm], &PLAYERS)
            };
            let duration = start.elapsed();
            let [scanned, burn, graze] = visits();
            assert_eq!((burn, graze), (0, 0));
            if arm == 0 || (round == 0 && !spread) {
                assert_eq!(scanned, ROWS);
            } else if round > 0 {
                assert_eq!(scanned, 0, "unchanged pass");
            } else {
                assert!(scanned > 0 && scanned <= ROWS, "redistributed bodies");
            }
            if round != 0 {
                elapsed[arm] += duration;
            }
        }
        assert_eq!(totals[0], totals[1]);
    }
    assert_census(&states[1], &states[0]);
    let snapshot = &states[0].spawn_census;
    assert_eq!(snapshot.eligible.len(), 49);
    if spread {
        assert_ne!(snapshot.local_counts[0], snapshot.local_counts[1]);
    }
    assert!(!crate::dimensions::spawning::admitted(
        &states[0],
        "minecraft:enderman",
        [8.5, 65.0, 8.5],
    ));
    println!(
        "census spread={spread} rows={ROWS} observers=4 cells={} eligible={} counts={:?} pairs={ROUNDS} before={:?} after={:?} per pass",
        snapshot.chunks.len(),
        snapshot.eligible.len(),
        snapshot.global,
        elapsed[0] / ROUNDS,
        elapsed[1] / ROUNDS,
    );
}

// Both arms start each batch empty. Count actual attempts, not just successful
// births, and retain every attempted column, remaining room and RNG boundary.
fn measure_rolls(states: &mut [TickState; 2]) {
    let mut elapsed = [Duration::ZERO; 2];
    let mut attempts = [0; 7];
    let mut births = 0;
    for round in 0..=ROUNDS {
        let mut changes = [ChangeSet::default(), ChangeSet::default()];
        let mut traces = [Vec::with_capacity(105), Vec::with_capacity(105)];
        let first = round as usize % 2;
        for arm in [first, 1 - first] {
            let state = &mut states[arm];
            state.tick = 400 + u64::from(round);
            state.day_time = if (round / 2).is_multiple_of(2) {
                6_000
            } else {
                18_000
            };
            census(state, &PLAYERS);
            let eligible = state.spawn_census.eligible.len();
            assert_eq!(eligible, 81);
            let mut rng = Rng(42 ^ state.tick.wrapping_mul(0x9E37_79B9_7F4A_7C15));
            let pack = if arm == 0 {
                old_pack
            } else {
                spawn_group_in_column
            };
            let start = Instant::now();
            let mut attempt = |state: &mut TickState, column, index: usize, room, rng: &mut Rng| {
                let n = pack(
                    state,
                    &PLAYERS,
                    column,
                    CATEGORIES[index],
                    room,
                    rng,
                    &mut changes[arm],
                );
                traces[arm].push((index, column, room, n, rng.0));
                n
            };
            // Every active cell is in the first observer's square and inside
            // the union of circles. Use the same x-major order as hostile::run.
            let mut room = MobCategory::Monster.max_instances_per_chunk() as usize * eligible / 289;
            for x in -4..=4 {
                for z in -4..=4 {
                    if room != 0 {
                        let column = [x * 16 + rng.below(16) as i32, z * 16 + rng.below(16) as i32];
                        room -= attempt(state, column, 0, room, &mut rng);
                    }
                }
            }
            for (observer, &around) in PLAYERS.iter().enumerate() {
                for (index, category) in CATEGORIES.into_iter().enumerate().skip(1) {
                    let cap = category.max_instances_per_chunk() as usize;
                    let room = (cap * eligible / 289)
                        .saturating_sub(state.spawn_census.global[index])
                        .min(cap.saturating_sub(state.spawn_census.local_count(observer, index)));
                    if room != 0 {
                        let column = spawn_column(around, category, &mut rng);
                        attempt(state, column, index, room, &mut rng);
                    }
                }
            }
            let duration = start.elapsed();
            if round != 0 {
                elapsed[arm] += duration;
            }
        }
        assert_eq!(traces[0], traces[1], "batch {round}");
        assert_state(&states[1], &states[0], &changes[1], &changes[0]);
        assert_census(&states[1], &states[0]);
        if round != 0 {
            for &(index, ..) in &traces[0] {
                attempts[index] += 1;
            }
            births += changes[0].entities_spawned.len();
        }
        for state in states.iter_mut() {
            for index in (0..state.entities.len()).rev() {
                state.remove_entity(EntitySlot(index as u32));
            }
        }
    }
    assert!(births > 0 && attempts[0] > 0 && attempts[1] > 0);
    println!(
        "spawn rolls observers=4 eligible=81 attempts={attempts:?} births={births} pairs={ROUNDS} before={:?} after={:?} per batch",
        elapsed[0] / ROUNDS,
        elapsed[1] / ROUNDS,
    );
}

#[test]
#[ignore = "paired serial census and spawn rolls microbenchmark"]
fn friends_spawn_micro() {
    let mut states = pair();
    measure_rolls(&mut states);
    measure_census(&mut states, false);
    measure_census(&mut states, true);
}
