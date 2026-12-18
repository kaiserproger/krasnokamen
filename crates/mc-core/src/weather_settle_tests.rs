use std::sync::Arc;
use std::time::{Duration, Instant};

use mc_world::{BlockStateId, Chunk, ChunkGenerator, ChunkSection};
use rustc_hash::FxHashSet;

use super::*;
use crate::registry::CoreRegistry;
use crate::world::ChunkWorld;

const SEED: i64 = 42;

// Selection, overlay fallback and draws from before the optimization. The
// write/launch rules are shared: neither arm substitutes cheaper block work.
fn reference_settle(
    state: &mut TickState,
    chunks: &mut Vec<ChunkPos>,
    writes: &mut Vec<(BlockPos, u32)>,
) {
    if !state.dimension.has_weather() {
        return;
    }
    let phase = state.tick % 16;
    chunks.clear();
    chunks.extend(state.world.active_positions().filter(|pos| {
        let mix = (pos.x as u64).wrapping_mul(0xFF51_AFD7_ED55_8CCD)
            ^ (pos.z as u64).wrapping_mul(0xC4CE_B9FE_1A85_EC53);
        mix >> 60 == phase && state.world.is_block_active(pos.x, pos.z)
    }));
    chunks.sort_unstable_by_key(|pos| (pos.x, pos.z));
    let edited: FxHashSet<_> = state
        .world
        .overlay_entries()
        .map(|((x, _, z), _)| (x.div_euclid(16), z.div_euclid(16)))
        .collect();
    for chunk in chunks {
        let mut rng = crate::natural_spawn::Rng(
            state.world.seed() as u64
                ^ state.tick.wrapping_mul(0x9E37_79B9_7F4A_7C15)
                ^ (chunk.x as u64).wrapping_mul(0xD1B5_4A32_D192_ED03)
                ^ (chunk.z as u64).wrapping_mul(0x94D0_49BB_1331_11EB),
        );
        let x = chunk.x * 16 + rng.below(16) as i32;
        let z = chunk.z * 16 + rng.below(16) as i32;
        if let Some(pos) = reference_surface(state, &edited, x, z) {
            settle_surface(state, writes, pos, rng);
        }
    }
}

fn reference_surface(
    state: &TickState,
    edited: &FxHashSet<(i32, i32)>,
    x: i32,
    z: i32,
) -> Option<BlockPos> {
    let geometry = state.dimension.geometry();
    let solid = |id| state.registry.materials.classify(id) != mc_physics::BlockMaterial::Air;
    let column = (x.div_euclid(16), z.div_euclid(16));
    let direct = state
        .world
        .chunk(ChunkPos {
            x: column.0,
            z: column.1,
        })
        .filter(|chunk| !edited.contains(&column) && chunk.geometry() == geometry);
    let Some(chunk) = direct else {
        for y in (geometry.min_y()..geometry.max_y()).rev() {
            if solid(state.world.block_at(x, y, z)?) {
                return Some(BlockPos { x, y, z });
            }
        }
        return None;
    };
    let (local_x, local_z) = (x.rem_euclid(16) as u8, z.rem_euclid(16) as u8);
    for (index, section) in chunk.sections.iter().enumerate().rev() {
        if section.is_empty() {
            continue;
        }
        for local_y in (0..16u8).rev() {
            if solid(section.get(local_x, local_y, local_z).0) {
                return Some(BlockPos {
                    x,
                    y: geometry.min_y() + index as i32 * 16 + i32::from(local_y),
                    z,
                });
            }
        }
    }
    None
}

struct Flat {
    air: BlockStateId,
    stone: BlockStateId,
}

impl Flat {
    fn at(&self, pos: ChunkPos, biome: &str) -> Chunk {
        let mut chunk = Chunk::empty(pos, self.air, mc_data::Identifier::parse(biome).unwrap());
        let floor = chunk.geometry().world_y_to_section(63).unwrap().0;
        chunk.sections[floor] = ChunkSection::filled(self.stone, self.air);
        chunk
    }
}

impl mc_world::ChunkGenerator for Flat {
    fn generate(&self, pos: ChunkPos) -> Chunk {
        self.at(pos, "minecraft:snowy_plains")
    }
}

fn flat(registry: &CoreRegistry) -> Flat {
    Flat {
        air: BlockStateId(registry.states.air),
        stone: BlockStateId(registry.states.stone),
    }
}

fn fixture(registry: &Arc<CoreRegistry>) -> TickState {
    let generator = Arc::new(flat(registry));
    let world = ChunkWorld::new(
        SEED,
        generator,
        registry,
        BlockStateId(registry.states.air),
        [0, 64, 0],
        mc_world::OVERWORLD_GEOMETRY,
    );
    let mut state = TickState::new(Arc::clone(registry), world, 1, 512);
    state.weather = (Weather::Rain, 1_000);
    state
}

fn same_phase(count: usize) -> Vec<ChunkPos> {
    (-16..16)
        .flat_map(|x| (-16..16).map(move |z| ChunkPos { x, z }))
        .filter(|&pos| settle_phase(pos) == 0)
        .take(count)
        .collect()
}

fn block_chunk(pos: BlockPos) -> ChunkPos {
    ChunkPos {
        x: pos.x.div_euclid(16),
        z: pos.z.div_euclid(16),
    }
}

fn reset_cells(state: &mut TickState, cells: impl IntoIterator<Item = BlockPos>) {
    // The micro samples one isolated block phase. Restore its exact preimages
    // before folding, so a previous sample does not inflate the next overlay
    // or turn a dense fixture into one which has already filled/frozen.
    for p in cells {
        let old = state.world.stored_block_at(p.x, p.y, p.z).unwrap();
        state.world.set_block(p.x, p.y, p.z, old);
    }
    state.world.fold_overlay();
}

#[test]
fn settle_honors_overlay_roofs_removals_and_order_across_phase_revisits() {
    let registry = Arc::new(CoreRegistry::load(None).unwrap());
    let grid = same_phase(4);
    let mut state = fixture(&registry);
    let flat = flat(&registry);
    let stone = flat.stone.0;
    let air = flat.air.0;
    let snow = crate::portals::state_id(&state, "minecraft:snow", &[("layers", "1")]);
    let tick = 160;
    for (index, &pos) in grid.iter().enumerate() {
        let mut chunk = flat.generate(pos);
        if index == 0 {
            let (x, z, _) = sample_column(SEED, tick, pos);
            chunk.set_block(
                x.rem_euclid(16) as u8,
                192,
                z.rem_euclid(16) as u8,
                flat.stone,
            );
        }
        state.world.admit_prebuilt_test_chunk(chunk);
    }
    state
        .world
        .set_active_chunks(grid.iter().copied().collect(), tick);
    state.tick = tick;
    let sampled: Vec<_> = grid.iter().map(|&c| sample_column(SEED, tick, c)).collect();
    let (x, z, _) = sampled[0];
    state.world.set_block(x, 192, z, air);
    let (x, z, _) = sampled[1];
    state.world.set_block(x, 193, z, stone);
    let (x, z, _) = sampled[2];
    state.world.set_block(x ^ 1, 300, z, stone);

    let mut writes = Vec::new();
    settle(&mut state, &mut writes);
    let expected: Vec<_> = sampled
        .iter()
        .zip([64, 194, 64, 64])
        .map(|(&(x, z, _), y)| (BlockPos { x, y, z }, snow))
        .collect();
    assert_eq!(writes, expected);

    // Revisit the same phase and column without any activity change. New
    // terrain edits must be observed even when the sorted worklist is warm.
    let (x, z, _) = sampled[1];
    state.world.set_block(x, 195, z, stone);
    writes.clear();
    settle(&mut state, &mut writes);
    assert_eq!(writes, [(BlockPos { x, y: 196, z }, snow)]);
}

#[test]
fn settle_preserves_late_admission_block_only_and_active_exit() {
    let registry = Arc::new(CoreRegistry::load(None).unwrap());
    let [first, pending, ticket, inactive]: [ChunkPos; 4] = same_phase(4).try_into().unwrap();
    let mut state = fixture(&registry);
    let flat = flat(&registry);
    for pos in [first, inactive] {
        state.world.admit_prebuilt_test_chunk(flat.generate(pos));
    }
    state.tick = 160;
    state
        .world
        .set_block_only_chunks([ticket].into_iter().collect());
    state
        .world
        .set_active_chunks([first, pending].into_iter().collect(), 160);
    let mut writes = Vec::new();
    let mut sample = |state: &mut TickState| {
        writes.clear();
        settle(state, &mut writes);
        writes
            .iter()
            .map(|(p, _)| block_chunk(*p))
            .collect::<Vec<_>>()
    };
    assert_eq!(sample(&mut state), [first]);
    for pos in [pending, ticket] {
        state.world.admit_prebuilt_test_chunk(flat.generate(pos));
    }
    // At the same tick, block-only demand is live on admission; entity
    // demand still waits for its authoritative active clock reconciliation.
    assert_eq!(sample(&mut state), [ticket]);
    state.world.refresh_active_clock(160);
    assert_eq!(sample(&mut state), [pending]);

    reset_cells(
        &mut state,
        [first, pending, ticket].map(|chunk| {
            let (x, z, _) = sample_column(SEED, 160, chunk);
            BlockPos { x, y: 64, z }
        }),
    );
    state.world.set_block_only_chunks(FxHashSet::default());
    state
        .world
        .set_active_chunks([inactive].into_iter().collect(), 160);
    assert_eq!(sample(&mut state), [inactive]);
}

fn flavor(pos: ChunkPos) -> i32 {
    ((pos.x * 97) ^ (pos.z * 1337)).rem_euclid(64)
}

fn bench_world(registry: &Arc<CoreRegistry>, residents: &[ChunkPos], dense: bool) -> TickState {
    let mut state = fixture(registry);
    let flat = flat(registry);
    let base = ChunkPos { x: 0, z: 0 };
    let stone = flat.at(base, "minecraft:plains");
    let mut water = flat.at(base, "minecraft:snowy_plains");
    let mut pots = stone.clone();
    let cauldron = BlockStateId(crate::portals::state_id(&state, "minecraft:cauldron", &[]));
    for z in 0..16 {
        for x in 0..16 {
            if x % 2 == 0 {
                water.set_block(x, 64, z, BlockStateId(registry.states.water));
            }
            pots.set_block(x, 64, z, cauldron);
        }
    }
    let (snowy, wet) = if dense { (48, 60) } else { (2, 4) };
    for &pos in residents {
        let f = flavor(pos);
        let mut chunk = if f < snowy {
            water.clone()
        } else if f < wet {
            pots.clone()
        } else {
            stone.clone()
        };
        chunk.pos = pos;
        state.world.admit_prebuilt_test_chunk(chunk);
    }
    state
}

fn compare_effects(states: &[TickState; 2], writes: &[Vec<(BlockPos, u32)>; 2], bolts: [usize; 2]) {
    assert_eq!(
        writes[0], writes[1],
        "ordered writes at tick {}",
        states[0].tick
    );
    for (pos, id) in &writes[0] {
        for state in states {
            assert_eq!(state.world.block_at(pos.x, pos.y, pos.z), Some(*id));
        }
    }
    let first = &states[0].projectiles.spawned[bolts[0]..];
    let second = &states[1].projectiles.spawned[bolts[1]..];
    assert_eq!(first, second, "ordered bolts at tick {}", states[0].tick);
    for &id in first {
        let position = |state: &TickState| state.entities.pos(state.entities.slot_of(id).unwrap());
        assert_eq!(position(&states[0]), position(&states[1]));
    }
}

#[test]
fn settle_seeded_thunder_keeps_ordered_bolts_freezing_and_cauldron_roll() {
    // Fixed preimage coordinates for seed 42, tick 26 (phase 10).
    // Both bolt rolls are 1; the old lucky pot draw must not mint water.
    let bolts = [
        BlockPos {
            x: -936,
            y: 64,
            z: -161,
        },
        BlockPos {
            x: 952,
            y: 64,
            z: 191,
        },
    ];
    let cauldron = BlockPos {
        x: -1023,
        y: 64,
        z: 458,
    };
    let water = BlockPos {
        x: -1016,
        y: 64,
        z: -798,
    };
    let registry = Arc::new(CoreRegistry::load(None).unwrap());
    let mut states = [fixture(&registry), fixture(&registry)];
    let flat = flat(&registry);
    let empty_pot = crate::portals::state_id(&states[0], "minecraft:cauldron", &[]);
    let ice = crate::portals::state_id(&states[0], "minecraft:ice", &[]);
    for state in &mut states {
        let cells = [water, cauldron, bolts[0], bolts[1]];
        let tops = [Some(registry.states.water), Some(empty_pot), None, None];
        for (pos, top) in cells.into_iter().zip(tops) {
            let biome = if pos == water {
                "minecraft:snowy_plains"
            } else {
                "minecraft:plains"
            };
            let mut chunk = flat.at(block_chunk(pos), biome);
            if let Some(id) = top {
                chunk.set_block(
                    pos.x.rem_euclid(16) as u8,
                    pos.y,
                    pos.z.rem_euclid(16) as u8,
                    BlockStateId(id),
                );
            }
            state.world.admit_prebuilt_test_chunk(chunk);
        }
        state
            .world
            .set_active_chunks(cells.into_iter().map(block_chunk).collect(), 26);
        state.tick = 26;
        state.weather = (Weather::Thunder, 1000);
    }
    let mut writes = [Vec::new(), Vec::new()];
    reference_settle(&mut states[0], &mut Vec::new(), &mut writes[0]);
    settle(&mut states[1], &mut writes[1]);
    compare_effects(&states, &writes, [0, 0]);
    assert_eq!(writes[1], [(water, ice)]);
    assert_eq!(
        states[1].world.block_at(cauldron.x, cauldron.y, cauldron.z),
        Some(empty_pot)
    );
    let spawned: Vec<_> = states[1]
        .projectiles
        .spawned
        .iter()
        .map(|&id| {
            states[1]
                .entities
                .pos(states[1].entities.slot_of(id).unwrap())
        })
        .collect();
    assert_eq!(
        spawned,
        bolts.map(|p| [f64::from(p.x) + 0.5, f64::from(p.y), f64::from(p.z) + 0.5]),
    );
}

#[test]
#[ignore = "paired block-phase timing; run the pinned test executable in the profiling lane"]
fn friends_weather_settle_micro() {
    const RESIDENTS: usize = 5_989;
    const WARMUP: u64 = 16;
    const TICKS_PER_BATCH: u64 = 32;
    const BATCHES: usize = 7;
    let registry = Arc::new(CoreRegistry::load(None).unwrap());
    let residents: Vec<_> = (-39..=39)
        .flat_map(|x| (-38..=37).map(move |z| ChunkPos { x, z }))
        .take(RESIDENTS)
        .collect();
    let active: FxHashSet<_> = [-23, 23]
        .into_iter()
        .flat_map(|x| {
            [-23, 23]
                .into_iter()
                .flat_map(move |z| crate::world::chunks_in_radius(ChunkPos { x, z }, 10))
        })
        .collect();
    let mut moving = active.clone();
    for pos in crate::world::chunks_in_radius(ChunkPos { x: -23, z: -23 }, 10) {
        moving.remove(&pos);
    }
    moving.extend(crate::world::chunks_in_radius(
        ChunkPos { x: -22, z: -23 },
        10,
    ));

    for (weather, dense, churn) in [
        (Weather::Clear, false, false),
        (Weather::Clear, true, false),
        (Weather::Rain, false, false),
        (Weather::Rain, true, false),
        (Weather::Thunder, false, false),
        (Weather::Thunder, true, false),
        (Weather::Rain, false, true),
    ] {
        let mut states = [
            bench_world(&registry, &residents, dense),
            bench_world(&registry, &residents, dense),
        ];
        let overlay_density = if dense { 8 } else { 1 };
        let disturbances: Vec<_> = residents
            .iter()
            .filter(|&&pos| active.contains(&pos) && flavor(pos) < overlay_density)
            .map(|pos| BlockPos {
                x: pos.x * 16 + 7,
                y: 160,
                z: pos.z * 16 + 9,
            })
            .collect();
        let mut writes = [Vec::new(), Vec::new()];
        let mut worklist = Vec::new();
        let mut batches = [[Duration::ZERO; BATCHES]; 2];
        let mut effects = 0;
        for tick in 0..WARMUP + TICKS_PER_BATCH * BATCHES as u64 {
            for state in &mut states {
                if tick == 0 || (churn && tick % 8 == 0) {
                    let demand = if churn && tick % 16 != 0 {
                        &moving
                    } else {
                        &active
                    };
                    state.world.set_active_chunks(demand.clone(), tick);
                }
                state.weather = (weather, 1_000);
                state.tick = tick;
                for &p in &disturbances {
                    state.world.set_block(p.x, p.y, p.z, registry.states.stone);
                }
            }
            let spawn_start = states
                .each_ref()
                .map(|state| state.projectiles.spawned.len());
            let first = tick as usize % 2;
            for arm in [first, 1 - first] {
                writes[arm].clear();
                let started = Instant::now();
                if arm == 0 {
                    reference_settle(&mut states[arm], &mut worklist, &mut writes[arm]);
                } else {
                    settle(&mut states[arm], &mut writes[arm]);
                }
                let elapsed = started.elapsed();
                if tick >= WARMUP {
                    batches[arm][((tick - WARMUP) / TICKS_PER_BATCH) as usize] += elapsed;
                }
            }
            compare_effects(&states, &writes, spawn_start);
            if tick >= WARMUP {
                effects += writes[0].len();
            }
            for (state, writes) in states.iter_mut().zip(&writes) {
                reset_cells(
                    state,
                    disturbances
                        .iter()
                        .copied()
                        .chain(writes.iter().map(|&(pos, _)| pos)),
                );
            }
        }
        assert_eq!(states[0].world.resident_count(), RESIDENTS);
        let minimum = if dense { 2_000 } else { 100 };
        assert!(effects > minimum, "{weather:?} {dense}: {effects} writes");
        assert!(
            dense || effects < 2_000,
            "sparse {weather:?} did {effects} writes"
        );
        let samples = batches
            .map(|batches| batches.map(|elapsed| elapsed.as_nanos() / u128::from(TICKS_PER_BATCH)));
        let medians = samples.map(|mut arm| {
            arm.sort_unstable();
            arm[BATCHES / 2]
        });
        eprintln!(
            "weather_settle_micro weather={weather:?} dense={dense} churn={churn} resident={RESIDENTS} active={} overlay_entries={} ticks={} writes={effects} projectiles_including_warmup={} median_ns_per_tick={medians:?} baseline_candidate_batches_ns_per_tick={samples:?}",
            active.len(),
            disturbances.len(),
            TICKS_PER_BATCH * BATCHES as u64,
            states[0].projectiles.spawned.len(),
        );
    }
}
