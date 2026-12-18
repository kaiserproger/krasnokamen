use super::*;
use crate::dimensions::Dimension;
use crate::fluids::{Fluid, hydro};
use crate::registry::CoreRegistry;
use crate::tick::run_tick;
use mc_world::{BlockStateId, Chunk, ChunkGenerator};
use std::sync::Arc;

const ORIGIN: ChunkPos = ChunkPos { x: 0, z: 0 };
const EAST: ChunkPos = ChunkPos { x: 1, z: 0 };
const POOL: BlockPos = BlockPos { x: 8, y: 64, z: 8 };

struct Empty(BlockStateId, Dimension);

impl ChunkGenerator for Empty {
    fn generate(&self, pos: ChunkPos) -> Chunk {
        Chunk::empty_with_geometry(
            pos,
            self.0,
            mc_data::Identifier::parse("minecraft:plains").unwrap(),
            self.1.geometry(),
        )
    }
}

fn fresh(dimension: Dimension) -> TickState {
    let registry = Arc::new(CoreRegistry::load(None).unwrap());
    let air = BlockStateId(registry.states.air);
    let world = ChunkWorld::in_dimension(
        42,
        dimension,
        Arc::new(Empty(air, dimension)),
        &registry,
        air,
        [8, 65, 8],
    );
    let mut state = TickState::new(registry, world, 0, 512);
    state.dimension = dimension;
    state
}

fn install(state: &mut TickState, chunk: ChunkPos, biome: &str) {
    state.world.admit_prebuilt_test_chunk(Chunk::empty(
        chunk,
        BlockStateId(state.registry.states.air),
        mc_data::Identifier::parse(biome).unwrap(),
    ));
}

fn put(state: &mut TickState, pos: BlockPos, id: u32) {
    state.world.set_block(pos.x, pos.y, pos.z, id);
}

fn pool(state: &mut TickState, pos: BlockPos, q: u16) {
    let stone = state.registry.states.stone;
    for (dx, dy, dz) in [(0, -1, 0), (1, 0, 0), (-1, 0, 0), (0, 0, 1), (0, 0, -1)] {
        let x = pos.x + dx;
        let z = pos.z + dz;
        if state.world.has_chunk(x.div_euclid(16), z.div_euclid(16)) {
            state.world.set_block(x, pos.y + dy, z, stone);
        }
    }
    if q != 0 {
        hydro::write(state, pos, Fluid::Water, q, &mut Vec::new());
    }
    state.world.fold_overlay();
}

fn water(state: &TickState, pos: BlockPos) -> u16 {
    hydro::free(state, pos, Fluid::Water).unwrap()
}

fn active(state: &mut TickState, chunks: &[ChunkPos]) -> ChangeSet {
    state
        .world
        .set_active_chunks(chunks.iter().copied().collect(), state.tick);
    let mut changes = ChangeSet::default();
    admit(state, &mut changes);
    changes
}

fn storm(state: &mut TickState, rate: u16, ticks: u64) {
    state.weather = (Weather::Rain, 24_000);
    state.world.hydro.atmosphere.rate = rate;
    let mut writes = Vec::new();
    for _ in 0..ticks {
        step(state, &mut writes);
    }
}

#[test]
fn finite_storm_rates_split_at_roof_and_wet_only_exact_crop_bases() {
    for (rate, expected) in [(2, 96), (10, 480), (35, 1_680), (125, 6_000)] {
        let mut state = fresh(Dimension::Overworld);
        install(&mut state, ORIGIN, "minecraft:plains");
        let stone = state.registry.states.stone;
        let air = state.registry.states.air;
        let roof = BlockPos { y: 68, ..POOL };
        let farm = crate::portals::state_id(&state, "minecraft:farmland", &[]);
        let wheat = crate::portals::state_id(&state, "minecraft:wheat", &[]);
        let sapling = crate::portals::state_id(&state, "minecraft:oak_sapling", &[]);
        let dirt = state.registry.states.dirt;
        for x in [1, 3, 5] {
            put(
                &mut state,
                BlockPos { x, ..POOL },
                if x == 5 { dirt } else { farm },
            );
            put(
                &mut state,
                BlockPos { x, y: 65, ..POOL },
                if x == 5 { sapling } else { wheat },
            );
        }
        put(&mut state, BlockPos { x: 3, ..roof }, stone);
        pool(&mut state, POOL, 24_000);
        active(&mut state, &[ORIGIN]);
        storm(&mut state, rate, 3_000);
        put(&mut state, roof, stone);
        storm(&mut state, rate, 3_000);
        put(&mut state, roof, air);
        let hydro = &state.world.hydro;
        assert_eq!(water(&state, POOL), 24_000 + expected / 2);
        assert_eq!(
            hydro.columns.get([8, 8]).unwrap().runoff_q,
            u64::from(expected / 2)
        );
        assert_eq!(hydro.soil.get(BlockPos { x: 3, ..POOL }), None);
        for x in [1, 5] {
            assert_eq!(
                hydro.soil.get(BlockPos { x, ..POOL }),
                Some(expected.min(576))
            );
            assert_eq!(
                hydro.columns.get([x, 8]).map_or(0, |c| c.runoff_q),
                u64::from(expected.saturating_sub(576))
            );
        }
        eprintln!(
            "rain rate_mm={rate} pool_q={} roof_q={} farm_q={}",
            water(&state, POOL),
            hydro.columns.get([8, 8]).unwrap().runoff_q,
            hydro.soil.get(BlockPos { x: 1, ..POOL }).unwrap()
        );
    }
}

#[test]
fn dry_and_snowy_biomes_return_the_reservation_while_an_empty_bowl_fills() {
    let mut state = fresh(Dimension::Overworld);
    let west = ChunkPos { x: -1, z: 0 };
    for (chunk, biome) in [
        (west, "minecraft:desert"),
        (ORIGIN, "minecraft:plains"),
        (EAST, "minecraft:snowy_plains"),
    ] {
        install(&mut state, chunk, biome);
        pool(
            &mut state,
            BlockPos {
                x: chunk.x * 16 + 8,
                ..POOL
            },
            0,
        );
    }
    storm(&mut state, 125, 6_000);
    assert_eq!(state.world.hydro.atmosphere.owed_q, 6_000 * 768);
    let changes = active(&mut state, &[west, ORIGIN, EAST]);
    assert_eq!(changes.blocks.len(), 1);
    assert_eq!(changes.blocks[0].position, POOL);
    assert_eq!(water(&state, POOL), 6_000);
    for x in [-8, 24] {
        assert_eq!(water(&state, BlockPos { x, ..POOL }), 0);
    }
    assert_eq!(state.world.hydro.atmosphere.owed_q, 0);
    assert_eq!(
        state.world.hydro.atmosphere.cloud_q,
        2_611_200_000 - 5 * 6_000
    );
}

#[test]
fn catchment_compaction_preserves_a_partially_paid_prefix_on_reentry() {
    let mut state = fresh(Dimension::Overworld);
    install(&mut state, ORIGIN, "minecraft:plains");
    state.world.hydro.atmosphere.cloud_q = 259;
    storm(&mut state, 125, 2);
    active(&mut state, &[ORIGIN]);
    let hydro = &state.world.hydro;
    assert_eq!(hydro.atmosphere.owed_q, 0);
    assert_eq!(hydro.atmosphere.cloud_q, 259);
    assert_eq!(hydro.columns.rows.len(), 3);
    for key in [[0, 0], [2, 0], [3, 0], [15, 15]] {
        assert_eq!(debt(hydro, key).unwrap().q, 0);
    }
    active(&mut state, &[]);
    storm(&mut state, 125, 1);
    assert_eq!(debt(&state.world.hydro, [0, 0]).unwrap().q, 1);
    assert_eq!(debt(&state.world.hydro, [3, 0]).unwrap().q, 1);
    active(&mut state, &[ORIGIN]);
    assert_eq!(state.world.hydro.atmosphere.cloud_q, 259);
    assert_eq!(state.world.hydro.atmosphere.owed_q, 0);
}

#[test]
fn deficit_cycles_past_negative_coordinates_and_late_admission_is_not_a_refill() {
    let mut state = fresh(Dimension::Overworld);
    let west = ChunkPos { x: -1, z: -1 };
    install(&mut state, west, "minecraft:plains");
    assert_eq!(state.world.hydro.atmosphere.cloud_q, 2_611_200_000);
    state.world.hydro.atmosphere.cloud_q = 259;
    storm(&mut state, 125, 10);
    assert_eq!(state.world.hydro.atmosphere.cloud_q, 0);
    assert_eq!(state.world.hydro.atmosphere.owed_q, 259);
    assert_eq!(debt(&state.world.hydro, [-14, -16]).unwrap().q, 2);
    assert_eq!(debt(&state.world.hydro, [-13, -16]).unwrap().q, 1);
    assert_eq!(debt(&state.world.hydro, [-1, -1]).unwrap().ordinal, 255);
    install(&mut state, ORIGIN, "minecraft:plains");
    register(&mut state.world.hydro, west);
    assert_eq!(debt(&state.world.hydro, [0, 0]).unwrap().q, 0);
    assert_eq!(state.world.hydro.atmosphere.cloud_q, 0);
    state.world.hydro.evaporate(1);
    storm(&mut state, 125, 1_200);
    assert_eq!(debt(&state.world.hydro, [-13, -16]).unwrap().q, 2);
    assert_eq!(state.world.hydro.atmosphere.owed_q, 260);
    let mut nether = fresh(Dimension::Nether);
    nether
        .world
        .ensure_blocking(&[(ORIGIN, 0)].into_iter().collect());
    nether.weather = (Weather::Rain, 100);
    step(&mut nether, &mut Vec::new());
    assert_eq!(debt(&nether.world.hydro, [0, 0]).unwrap().q, 0);
    assert_eq!(nether.world.hydro.atmosphere.cloud_q, 0);
}

#[test]
fn paid_overflow_cannot_cross_a_cold_seam_or_a_wall() {
    let mut state = fresh(Dimension::Overworld);
    install(&mut state, ORIGIN, "minecraft:plains");
    install(&mut state, EAST, "minecraft:plains");
    let left = BlockPos { x: 15, ..POOL };
    let right = BlockPos { x: 16, ..POOL };
    let stone = state.registry.states.stone;
    for pos in [left, right] {
        put(&mut state, BlockPos { y: 63, ..pos }, stone);
    }
    hydro::write(&mut state, left, Fluid::Water, 48_000, &mut Vec::new());
    hydro::write(&mut state, right, Fluid::Water, 24_000, &mut Vec::new());
    state.world.fold_overlay();
    active(&mut state, &[ORIGIN]);
    storm(&mut state, 125, 200);
    assert_eq!(water(&state, right), 24_000);
    assert_eq!(
        state.world.hydro.columns.get([15, 8]).unwrap().runoff_q,
        200
    );
    active(&mut state, &[ORIGIN, EAST]);
    assert_eq!(water(&state, right), 24_200);
    state.weather = (Weather::Clear, 1_000);
    let mut writes = Vec::new();
    for _ in 0..200 {
        step(&mut state, &mut writes);
    }
    assert_eq!(water(&state, right), 24_397);
    assert_eq!(
        state
            .world
            .hydro
            .columns
            .get([15, 8])
            .map_or(0, |c| c.runoff_q),
        0
    );
    assert_eq!(water(&state, left), 47_997);
}

#[test]
fn reentering_block_only_seals_old_pool_and_roof_once_before_use() {
    let mut state = fresh(Dimension::Overworld);
    let right = BlockPos { x: 16, ..POOL };
    install(&mut state, ORIGIN, "minecraft:plains");
    install(&mut state, EAST, "minecraft:plains");
    pool(&mut state, right, 23_999);
    active(&mut state, &[ORIGIN]);
    storm(&mut state, 125, 41);
    assert_eq!(water(&state, right), 23_999);
    let roof = BlockPos { y: 67, ..right };
    let stone = state.registry.states.stone;
    put(&mut state, roof, stone);
    storm(&mut state, 125, 61);
    state
        .world
        .set_block_only_chunks([EAST].into_iter().collect());
    let mut changes = ChangeSet::default();
    admit(&mut state, &mut changes);
    assert!(
        changes
            .blocks
            .iter()
            .any(|c| c.position == right && c.state == state.registry.states.water_levels[4])
    );
    assert_eq!(water(&state, right), 24_040);
    assert_eq!(state.world.hydro.columns.get([16, 8]).unwrap().runoff_q, 61);
    state.world.set_block_only_chunks(Default::default());
    active(&mut state, &[ORIGIN, EAST]);
    active(&mut state, &[ORIGIN]);
    active(&mut state, &[ORIGIN, EAST]);
    assert_eq!(water(&state, right), 24_040);
    assert_eq!(debt(&state.world.hydro, [16, 8]).unwrap().q, 0);
}

#[test]
fn cauldron_only_publishes_whole_bottles_including_cold_payment() {
    let mut state = fresh(Dimension::Overworld);
    install(&mut state, ORIGIN, "minecraft:plains");
    let empty = crate::portals::state_id(&state, "minecraft:cauldron", &[]);
    put(&mut state, POOL, empty);
    state.world.fold_overlay();
    storm(&mut state, 125, 15_999);
    active(&mut state, &[ORIGIN]);
    assert_eq!(state.world.block_at(8, 64, 8), Some(empty));
    assert_eq!(state.world.hydro.held.get(POOL), Some(15_999));
    state.tickets.insert("rain".into(), (ORIGIN, 0));
    let (out, _, _) = run_tick(&mut state, &[]);
    let filled = crate::portals::state_id(&state, "minecraft:water_cauldron", &[("level", "1")]);
    assert!(
        out.changes
            .blocks
            .iter()
            .any(|c| c.position == POOL && c.state == filled)
    );
    assert_eq!(state.world.block_at(8, 64, 8), Some(filled));
    let hydro = &state.world.hydro;
    assert_eq!(hydro.held.get(POOL), None);
    assert_eq!(hydro.columns.get([8, 8]).map_or(0, |c| c.runoff_q), 0);
    assert_eq!(debt(hydro, [8, 8]).unwrap().q, 0);
    assert_eq!(
        hydro.atmosphere.cloud_q + hydro.atmosphere.owed_q + 16_000,
        2_611_200_000
    );
}

#[test]
fn two_covered_receivers_are_paid_at_distinct_heights_before_use() {
    let mut state = fresh(Dimension::Overworld);
    install(&mut state, ORIGIN, "minecraft:plains");
    pool(&mut state, POOL, 23_999);
    let upper = BlockPos { y: 70, ..POOL };
    let pot = crate::portals::state_id(&state, "minecraft:cauldron", &[]);
    let filled = crate::portals::state_id(&state, "minecraft:water_cauldron", &[("level", "1")]);
    let stone = state.registry.states.stone;
    storm(&mut state, 125, 7);
    put(&mut state, upper, pot);
    storm(&mut state, 125, 16_000);
    put(&mut state, BlockPos { y: 72, ..POOL }, stone);
    storm(&mut state, 125, 11);
    assert_eq!(state.world.hydro.held.get(POOL), Some(7));
    assert_eq!(state.world.hydro.held.get(upper), Some(16_000));
    assert_eq!(debt(&state.world.hydro, [8, 8]).unwrap().q, 11);
    let changes = active(&mut state, &[ORIGIN]);
    assert!(
        changes
            .blocks
            .iter()
            .any(|c| c.position == upper && c.state == filled)
    );
    assert_eq!(water(&state, POOL), 24_006);
    active(&mut state, &[]);
    let again = active(&mut state, &[ORIGIN]);
    assert!(again.blocks.is_empty());
    assert_eq!(water(&state, POOL), 24_006);
    assert_eq!(state.world.block_at(8, 70, 8), Some(filled));
    let hydro = &state.world.hydro;
    assert!(hydro.held.rows.is_empty());
    assert_eq!(hydro.columns.get([8, 8]).unwrap().runoff_q, 11);
    assert_eq!(hydro.atmosphere.owed_q, 0);
    let runoff: u64 = hydro.columns.rows.values().map(|c| c.runoff_q).sum();
    assert_eq!(hydro.atmosphere.cloud_q + runoff + 16_007, 2_611_200_000);
}

#[test]
fn repeated_cold_roof_edits_cannot_mix_covered_water_and_roof_stock() {
    let mut state = fresh(Dimension::Overworld);
    install(&mut state, ORIGIN, "minecraft:plains");
    pool(&mut state, POOL, 24_000);
    let roof = BlockPos { y: 70, ..POOL };
    let stone = state.registry.states.stone;
    let air = state.registry.states.air;
    for _ in 0..4 {
        storm(&mut state, 125, 7);
        put(&mut state, roof, stone);
        storm(&mut state, 125, 13);
        put(&mut state, roof, air);
    }
    assert_eq!(water(&state, POOL), 24_000);
    assert_eq!(state.world.hydro.held.get(POOL), Some(28));
    assert_eq!(debt(&state.world.hydro, [8, 8]).unwrap().q, 0);
    active(&mut state, &[ORIGIN]);
    active(&mut state, &[]);
    active(&mut state, &[ORIGIN]);
    let lip = state.world.hydro.columns.get([8, 8]).unwrap();
    assert_eq!((lip.y, lip.runoff_q), (70, 52));
    assert_eq!(water(&state, POOL), 24_028);
    assert_eq!(state.world.hydro.held.get(POOL), None);
}

#[test]
fn replacing_a_dormant_receiver_preserves_payment_but_does_not_fill_its_successor() {
    let mut state = fresh(Dimension::Overworld);
    install(&mut state, ORIGIN, "minecraft:plains");
    let pot = crate::portals::state_id(&state, "minecraft:cauldron", &[]);
    let stone = state.registry.states.stone;
    put(&mut state, POOL, pot);
    let air = state.registry.states.air;
    let roof = BlockPos { y: 69, ..POOL };
    put(&mut state, roof, stone);
    storm(&mut state, 125, 11);
    put(&mut state, roof, air);
    let lip = state.world.hydro.columns.get([8, 8]).unwrap();
    assert_eq!((lip.y, lip.runoff_q), (69, 11));
    storm(&mut state, 125, 16_000);
    put(&mut state, roof, stone);
    assert_eq!(state.world.hydro.held.get(POOL), Some(16_000));
    put(&mut state, POOL, stone);
    put(&mut state, POOL, pot);
    storm(&mut state, 125, 3);
    put(&mut state, roof, air);
    active(&mut state, &[ORIGIN]);
    assert_eq!(state.world.block_at(8, 64, 8), Some(pot));
    assert_eq!(state.world.hydro.held.get(POOL), None);
    let lip = state.world.hydro.columns.get([8, 8]).unwrap();
    assert_eq!((lip.y, lip.runoff_q), (64, 16_014));
    storm(&mut state, 125, 1);
    assert_eq!(state.world.hydro.held.get(POOL), Some(1));
    assert_eq!(state.world.block_at(8, 64, 8), Some(pot));
}

#[test]
fn clear_frozen_admission_publishes_paid_bottle_in_the_first_snapshot_once() {
    let mut state = fresh(Dimension::Overworld);
    install(&mut state, ORIGIN, "minecraft:plains");
    let pot = crate::portals::state_id(&state, "minecraft:cauldron", &[]);
    let filled = crate::portals::state_id(&state, "minecraft:water_cauldron", &[("level", "1")]);
    put(&mut state, POOL, pot);
    state.world.fold_overlay();
    storm(&mut state, 125, 16_000);
    crate::weather::set_command(&mut state, Weather::Clear, Some(200));
    state.tick_control.set_frozen(true);
    state.tickets.insert("basin".into(), (ORIGIN, 0));
    let (frame, _, _) = run_tick(&mut state, &[]);
    let published = frame
        .snapshot
        .chunks
        .iter()
        .find(|c| c.pos == ORIGIN)
        .unwrap();
    assert_eq!(
        published.chunk.get_block(8, 64, 8),
        Some(BlockStateId(filled))
    );
    assert!(
        frame
            .changes
            .blocks
            .iter()
            .any(|c| c.position == POOL && c.state == filled)
    );
    let (next, _, _) = run_tick(&mut state, &[]);
    assert!(!next.changes.blocks.iter().any(|c| c.position == POOL));
    assert_eq!(state.world.hydro.atmosphere.step, 16_000);
    assert_eq!(state.world.hydro.held.get(POOL), None);
    assert_eq!(debt(&state.world.hydro, [8, 8]).unwrap().q, 0);
}

#[test]
fn serial_edit_before_admission_refunds_unknown_surface_but_replay_never_spends() {
    let mut state = fresh(Dimension::Overworld);
    install(&mut state, ORIGIN, "minecraft:plains");
    state
        .world
        .evict_outside(&[(ORIGIN, 0)].into_iter().collect());
    assert_eq!(state.world.evict_outside(&Default::default()), vec![ORIGIN]);
    storm(&mut state, 125, 23);
    let before = state.world.hydro.atmosphere;
    let stone = state.registry.states.stone;
    state.world.set_block_catch_up(7, 64, 8, stone);
    assert_eq!(state.world.hydro.atmosphere, before);
    assert_eq!(debt(&state.world.hydro, [7, 8]).unwrap().q, 23);
    state.write_block(POOL, stone);
    assert!(!state.world.has_chunk(0, 0));
    assert_eq!(debt(&state.world.hydro, [8, 8]).unwrap().q, 0);
    assert_eq!(state.world.hydro.atmosphere.cloud_q, before.cloud_q + 23);
    assert_eq!(state.world.hydro.atmosphere.owed_q, before.owed_q - 23);
    let settled = state.world.hydro.atmosphere;
    state.write_block(POOL, stone);
    assert_eq!(state.world.hydro.atmosphere, settled);
}

#[test]
fn consecutive_rain_and_thunder_commands_share_one_selected_intensity() {
    let mut state = fresh(Dimension::Overworld);
    install(&mut state, ORIGIN, "minecraft:plains");
    let before = state.world.hydro.atmosphere.cloud_q;
    let mut writes = Vec::new();
    crate::weather::set_command(&mut state, Weather::Rain, Some(500));
    for _ in 0..40 {
        step(&mut state, &mut writes);
    }
    let rate = state.world.hydro.atmosphere.rate;
    assert!(matches!(rate, 2 | 10 | 35 | 125));
    crate::weather::set_command(&mut state, Weather::Thunder, Some(500));
    for _ in 40..125 {
        step(&mut state, &mut writes);
    }
    let sky = state.world.hydro.atmosphere;
    assert_eq!((sky.rate, sky.fraction), (rate, 0));
    assert_eq!(sky.owed_q, 256 * u64::from(rate));
    assert_eq!(sky.cloud_q + sky.owed_q, before);
    crate::weather::set_command(&mut state, Weather::Clear, Some(500));
    step(&mut state, &mut writes);
    assert_eq!(state.world.hydro.atmosphere.rate, 0);
    assert_eq!(state.world.hydro.atmosphere.owed_q, sky.owed_q);
}

#[test]
fn invisible_film_becomes_the_open_receiver_without_a_wire_change() {
    let mut state = fresh(Dimension::Overworld);
    install(&mut state, ORIGIN, "minecraft:plains");
    let floor = BlockPos { y: 63, ..POOL };
    let stone = state.registry.states.stone;
    put(&mut state, floor, stone);
    state.world.fold_overlay();
    active(&mut state, &[ORIGIN]);
    // Even a sub-layer edit must seal the floor's old interval first.
    storm(&mut state, 125, 17);
    let mut writes = Vec::new();
    hydro::write(&mut state, POOL, Fluid::Water, 38, &mut writes);
    assert!(writes.is_empty());
    storm(&mut state, 125, 1);
    assert_eq!(water(&state, POOL), 39);
    assert_eq!(state.world.hydro.columns.get([8, 8]).unwrap().runoff_q, 17);
    hydro::write(&mut state, POOL, Fluid::Water, 0, &mut writes);
    storm(&mut state, 125, 1);
    assert_eq!(water(&state, POOL), 0);
    assert_eq!(debt(&state.world.hydro, [8, 8]).unwrap().q, 1);
}

#[test]
fn frozen_native_ticks_cannot_mature_vapour_or_pay_cloud() {
    let mut state = fresh(Dimension::Overworld);
    install(&mut state, ORIGIN, "minecraft:plains");
    state.world.hydro.atmosphere.cloud_q = 0;
    state.world.hydro.evaporate(256);
    storm(&mut state, 125, 1_199);
    state.tick_control.set_frozen(true);
    for _ in 0..5 {
        let _ = run_tick(&mut state, &[]);
    }
    assert_eq!(state.world.hydro.vapour.get(1_200), Some(256));
    assert_eq!(state.world.hydro.atmosphere.owed_q, 0);
    assert_eq!(state.world.hydro.atmosphere.step, 1_199);
    assert!(state.tick_control.step(1));
    let _ = run_tick(&mut state, &[]);
    assert_eq!(state.world.hydro.vapour.get(1_200), None);
    assert_eq!(state.world.hydro.atmosphere.step, 1_200);
    assert_eq!(state.world.hydro.atmosphere.owed_q, 256);
    assert_eq!(state.world.hydro.atmosphere.cloud_q, 0);
}

#[test]
fn evaporation_is_finite_and_only_on_open_active_water() {
    let mut state = fresh(Dimension::Overworld);
    install(&mut state, ORIGIN, "minecraft:plains");
    install(&mut state, EAST, "minecraft:plains");
    let covered = BlockPos { x: 3, ..POOL };
    let cold = BlockPos { x: 23, ..POOL };
    for pos in [POOL, covered, cold] {
        pool(&mut state, pos, 24_000);
    }
    let stone = state.registry.states.stone;
    put(&mut state, BlockPos { y: 69, ..covered }, stone);
    state.world.fold_overlay();
    active(&mut state, &[ORIGIN]);
    let mut writes = Vec::new();
    for _ in 0..24_000 {
        step(&mut state, &mut writes);
    }
    assert_eq!(water(&state, POOL), 23_640);
    assert_eq!(water(&state, covered), 24_000);
    assert_eq!(water(&state, cold), 24_000);
    let hydro = &state.world.hydro;
    let vapor: u64 = hydro.vapour.rows.values().sum();
    assert_eq!(hydro.atmosphere.cloud_q + vapor, 2_611_200_360);
}

#[test]
fn an_open_eight_by_eight_pool_crosses_one_visible_threshold_together() {
    let mut state = fresh(Dimension::Overworld);
    install(&mut state, ORIGIN, "minecraft:plains");
    let stone = state.registry.states.stone;
    let mut writes = Vec::new();
    for z in 3..=12 {
        for x in 3..=12 {
            let cell = BlockPos { x, z, ..POOL };
            if x == 3 || z == 3 || x == 12 || z == 12 {
                put(&mut state, cell, stone);
            } else {
                put(&mut state, BlockPos { y: 63, ..cell }, stone);
                hydro::write(&mut state, cell, Fluid::Water, 23_900, &mut writes);
            }
        }
    }
    state.world.fold_overlay();
    active(&mut state, &[ORIGIN]);
    state.weather = (Weather::Rain, 500);
    state.world.hydro.atmosphere.rate = 125;
    writes.clear();
    let start = std::time::Instant::now();
    for _ in 0..99 {
        step(&mut state, &mut writes);
    }
    assert!(writes.is_empty());
    step(&mut state, &mut writes);
    let elapsed = start.elapsed();
    assert_eq!(writes.len(), 64);
    for z in 4..12 {
        for x in 4..12 {
            let cell = BlockPos { x, z, ..POOL };
            assert_eq!(water(&state, cell), 24_000);
            assert!(writes.contains(&(cell, state.registry.states.water_levels[4])));
        }
    }
    let sky = state.world.hydro.atmosphere;
    assert_eq!(sky.cloud_q + sky.owed_q + 6_400, 2_611_200_000);
    eprintln!(
        "active_rain_api pool_8x8 ticks=100 paid_q=6400 visible={} elapsed_us={}",
        writes.len(),
        elapsed.as_micros()
    );
}

#[test]
fn paid_active_step_cost_and_fraction_survive_alternating_roofs() {
    let mut state = fresh(Dimension::Overworld);
    install(&mut state, ORIGIN, "minecraft:plains");
    pool(&mut state, POOL, 24_000);
    active(&mut state, &[ORIGIN]);
    let air = state.registry.states.air;
    let stone = state.registry.states.stone;
    let roof = BlockPos { y: 68, ..POOL };
    let started = std::time::Instant::now();
    for tick in 0..250 {
        put(&mut state, roof, if tick % 2 == 0 { air } else { stone });
        storm(&mut state, 2, 1);
    }
    put(&mut state, roof, air);
    eprintln!(
        "active_rain_api alternating_roof tick_count=250 chunks=1 elapsed_us={}",
        started.elapsed().as_micros()
    );
    assert_eq!(water(&state, POOL), 24_002);
    assert_eq!(state.world.hydro.columns.get([8, 8]).unwrap().runoff_q, 2);
}
