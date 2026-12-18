use super::modern_fixture;
use crate::{export_anvil, hashes, import_anvil, test_support};
use mc_core::CoreConfig;
use mc_core::dimensions::Dimension;
use mc_core::fluids::FluidTicksImage;
use mc_core::native_checkpoint::{RecoveredWorld, dimension_id, recover_offline};
use mc_core::registry::CoreRegistry;
use mc_data::{Identifier, item_nbt::field};
use mc_nbt::Tag;
use mc_world::{
    BlockPos, BlockStateId, Chunk, ChunkPos, ScheduledBlockTick, ScheduledFluidTick, anvil,
};
use std::path::{Path, PathBuf};

const TICK: u64 = 79;
const DIMENSION: Dimension = Dimension::Overworld;
const COVERED: ChunkPos = ChunkPos { x: -1, z: 1 };
const NATIVE: ChunkPos = ChunkPos { x: 0, z: 1 };
type Row = ([i32; 3], &'static str, i32, i32); // position, identifier, delay, priority
const OVERDUE: [Row; 2] = [
    ([-7, 64, 24], "minecraft:flowing_water", -9, 1),
    ([-8, 64, 24], "minecraft:flowing_lava", -4, -1),
];
const SEED: [Row; 3] = [
    ([9, 64, 24], "minecraft:flowing_lava", 9, -2),
    ([7, 64, 24], "minecraft:flowing_water", 9, -2),
    ([8, 64, 24], "minecraft:flowing_water", 9, 1),
];

fn fluid_chunk(registry: &CoreRegistry, pos: ChunkPos, clock: u64, rows: &[Row]) -> Chunk {
    let mut chunk = Chunk::empty_with_geometry(
        pos,
        BlockStateId(registry.states.air),
        Identifier::parse("minecraft:plains").unwrap(),
        DIMENSION.geometry(),
    );
    chunk.status = "minecraft:full".into();
    for &([x, y, z], fluid, delay, priority) in rows {
        let state = if fluid == "minecraft:flowing_lava" {
            registry.states.lava_levels[1]
        } else {
            registry.states.water_levels[1]
        };
        chunk
            .set_block(
                x.rem_euclid(16) as u8,
                y,
                z.rem_euclid(16) as u8,
                BlockStateId(state),
            )
            .unwrap();
        assert!(chunk.schedule_fluid_tick(ScheduledFluidTick::new(
            BlockPos { x, y, z },
            Identifier::parse(fluid).unwrap(),
            clock.checked_add_signed(i64::from(delay)).unwrap(),
            priority,
        )));
    }
    chunk
}

fn region(root: &Path, pos: ChunkPos) -> PathBuf {
    let (x, z) = (pos.x.div_euclid(32), pos.z.div_euclid(32));
    DIMENSION
        .directory(root)
        .join(format!("region/r.{x}.{z}.mca"))
}

fn assert_anvil_ticks(root: &Path, pos: ChunkPos, key: &str, expected: &[Row]) {
    let payload = anvil::read_chunk(
        region(root, pos),
        pos.x.rem_euclid(32) as u8,
        pos.z.rem_euclid(32) as u8,
    )
    .unwrap()
    .expect("exported terrain column");
    let (_, Tag::Compound(chunk)) =
        mc_nbt::read_named(&mut payload.uncompressed_nbt.as_slice()).unwrap()
    else {
        panic!("terrain compound for {pos:?}");
    };
    assert_eq!(field(&chunk, "LastUpdate"), Some(&Tag::Long(TICK as i64)));
    let rows = match field(&chunk, key) {
        Some(Tag::List(rows)) => rows.elements.as_slice(),
        None => &[],
        other => panic!("{key} list for {pos:?}, got {other:?}"),
    };
    let actual: Vec<_> = rows
        .iter()
        .map(|row| {
            let Tag::Compound(fields) = row else {
                panic!("{key} entry compound: {row:?}");
            };
            let int = |name| match field(fields, name) {
                Some(Tag::Int(value)) => *value,
                other => panic!("{key} entry int {name}, got {other:?}"),
            };
            let Some(Tag::String(id)) = field(fields, "i") else {
                panic!("{key} entry identifier: {row:?}");
            };
            (
                [int("x"), int("y"), int("z")],
                id.as_str(),
                int("t"),
                int("p"),
            )
        })
        .collect();
    assert_eq!(
        actual, expected,
        "ordered Anvil {key} in {pos:?} at {root:?}"
    );
}

fn import_fixture(root: &Path, registry: &CoreRegistry) -> CoreConfig {
    let source = root.join("source");
    let config = test_support::config(root.join("native"), 42);
    modern_fixture(&source, &config);
    let chunk = fluid_chunk(registry, COVERED, TICK, &OVERDUE);
    let payload = anvil::chunk_to_payload_with_items_at_tick(
        &chunk,
        &registry.blocks,
        Some(&registry.items),
        0,
        TICK,
    )
    .unwrap();
    anvil::write_region(region(&source, COVERED), &[payload]).unwrap();
    import_anvil(
        &config,
        &source,
        &config.world_dir,
        &root.join("import.json"),
    )
    .unwrap();
    config
}

fn read_native_seed(world: &RecoveredWorld) -> Chunk {
    world
        .reader
        .read_chunk(
            dimension_id(DIMENSION),
            NATIVE,
            &world.registry.blocks,
            &world.registry.items,
            &world.registry.chest_loot,
        )
        .unwrap()
        .expect("stored native seed")
}

fn assert_native_seed(world: &RecoveredWorld, covered: bool) {
    let replay = &world.dimensions[&DIMENSION];
    assert_eq!(replay.tick, TICK);
    assert_eq!(
        replay.fluid_ticks.covered.contains(&[NATIVE.x, NATIVE.z]),
        covered,
        "native seed column coverage",
    );
    assert!(replay.fluid_ticks.due.iter().all(|tick| {
        tick.pos[0].div_euclid(16) != NATIVE.x || tick.pos[2].div_euclid(16) != NATIVE.z
    }));

    let seed = read_native_seed(world);
    let rows: Vec<_> = seed
        .scheduled_fluid_ticks()
        .iter()
        .map(|tick| {
            (
                [tick.pos.x, tick.pos.y, tick.pos.z],
                tick.fluid.as_str(),
                i32::try_from(tick.trigger_tick).unwrap(),
                tick.priority,
            )
        })
        .collect();
    assert_eq!(rows, SEED, "raw native delays in {NATIVE:?}");
}

fn reexport(root: &Path, exported: &Path, config: &CoreConfig) -> PathBuf {
    let restored = test_support::config(root.join("restored"), config.seed);
    import_anvil(
        &restored,
        exported,
        &restored.world_dir,
        &root.join("reimport.json"),
    )
    .unwrap();
    let reexported = root.join("reexported");
    export_anvil(
        &restored,
        &restored.world_dir,
        &reexported,
        &root.join("reexport.json"),
    )
    .unwrap();
    reexported
}

#[test]
fn fluid_export_preserves_unowned_delays_and_covered_deadlines() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let registry = test_support::registry().unwrap();
    let config = import_fixture(root, &registry);
    let store = test_support::fixture_store(&config).unwrap();
    // Same-delay work arrives out of priority order, with a tie in reverse spatial order.
    let seed = fluid_chunk(&registry, NATIVE, 0, &[SEED[2], SEED[0], SEED[1]]);
    store
        .fill_generated(
            dimension_id(DIMENSION),
            &[seed],
            &registry.blocks,
            &registry.items,
        )
        .unwrap();
    drop(store);

    let world = recover_offline(&config).unwrap();
    assert_native_seed(&world, false);
    let queue = &world.dimensions[&DIMENSION].fluid_ticks;
    assert_eq!(queue.covered, [[COVERED.x, COVERED.z]]);
    assert_eq!(
        queue
            .due
            .iter()
            .map(|tick| tick.deadline)
            .collect::<Vec<_>>(),
        [70, 75],
    );
    drop(world);

    let exported = root.join("exported");
    export_anvil(
        &config,
        &config.world_dir,
        &exported,
        &root.join("export.json"),
    )
    .unwrap();
    assert_anvil_ticks(&exported, COVERED, "fluid_ticks", &OVERDUE);
    assert_anvil_ticks(&exported, NATIVE, "fluid_ticks", &SEED);

    let reexported = reexport(root, &exported, &config);
    assert_anvil_ticks(&reexported, COVERED, "fluid_ticks", &OVERDUE);
    assert_anvil_ticks(&reexported, NATIVE, "fluid_ticks", &SEED);
}

fn import_seed_with_fluid_coverage(config: &CoreConfig, registry: &CoreRegistry, seed: &Chunk) {
    let store = test_support::fixture_store(config).unwrap();
    store
        .import_chunk(
            dimension_id(DIMENSION),
            seed,
            &registry.blocks,
            &registry.items,
        )
        .unwrap();
    let manifest = test_support::read_manifest(&store).unwrap();
    let checkpoint = store
        .checkpoint_reader()
        .unwrap()
        .read_checkpoint_metadata()
        .unwrap();
    let mut queue = FluidTicksImage::load(
        manifest.fluid_ticks,
        DIMENSION,
        checkpoint.tick,
        &checkpoint.globals,
    )
    .unwrap();
    // Persist the same coverage left after the scheduler consumes its last tick.
    queue.covered.push([NATIVE.x, NATIVE.z]);
    test_support::write_manifest_with_fluids(config, &store, &manifest, Some(&queue)).unwrap();
}

#[test]
fn fluid_export_does_not_resurrect_seed_in_covered_empty_column() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let registry = test_support::registry().unwrap();
    let config = import_fixture(root, &registry);
    let seed = fluid_chunk(&registry, NATIVE, 0, &SEED);
    import_seed_with_fluid_coverage(&config, &registry, &seed);

    assert_native_seed(&recover_offline(&config).unwrap(), true);
    let exported = root.join("exported");
    export_anvil(
        &config,
        &config.world_dir,
        &exported,
        &root.join("export.json"),
    )
    .unwrap();
    assert_anvil_ticks(&exported, NATIVE, "fluid_ticks", &[]);
    assert_anvil_ticks(
        &reexport(root, &exported, &config),
        NATIVE,
        "fluid_ticks",
        &[],
    );
}

#[test]
fn block_export_preserves_unowned_delays_in_fluid_covered_column() {
    const BLOCK_SEED: [Row; 3] = [
        ([12, 64, 24], "minecraft:sand", 9, -2),
        ([10, 64, 24], "minecraft:gravel", 9, -2),
        ([11, 64, 24], "minecraft:sand", 9, 1),
    ];
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let registry = test_support::registry().unwrap();
    let config = import_fixture(root, &registry);
    let mut seed = fluid_chunk(&registry, NATIVE, 0, &SEED);
    // Insert the low-priority tick first and break the equal-priority tie by insertion order.
    for ([x, y, z], name, delay, priority) in [BLOCK_SEED[2], BLOCK_SEED[0], BLOCK_SEED[1]] {
        let block = Identifier::parse(name).unwrap();
        let state = registry.blocks.block(&block).unwrap().default;
        seed.set_block(x.rem_euclid(16) as u8, y, z.rem_euclid(16) as u8, state)
            .unwrap();
        assert!(seed.schedule_block_tick(ScheduledBlockTick::new(
            BlockPos { x, y, z },
            block,
            u64::try_from(delay).unwrap(),
            priority,
        )));
    }
    import_seed_with_fluid_coverage(&config, &registry, &seed);

    let world = recover_offline(&config).unwrap();
    assert_native_seed(&world, true);
    let replay = &world.dimensions[&DIMENSION];
    assert!(
        replay
            .block_ticks
            .chunks
            .iter()
            .all(|entry| entry.chunk != [NATIVE.x, NATIVE.z]),
        "block scheduler must not own the fluid-covered column"
    );
    let raw = read_native_seed(&world);
    let rows: Vec<_> = raw
        .scheduled_block_ticks()
        .iter()
        .map(|tick| {
            (
                [tick.pos.x, tick.pos.y, tick.pos.z],
                tick.block.as_str(),
                i32::try_from(tick.trigger_tick).unwrap(),
                tick.priority,
            )
        })
        .collect();
    assert_eq!(rows, BLOCK_SEED, "ordered raw native block delays");
    drop(world);

    let native_before = hashes(&config.world_dir).unwrap();
    let exported = root.join("exported");
    export_anvil(
        &config,
        &config.world_dir,
        &exported,
        &root.join("export.json"),
    )
    .unwrap();
    let exported_before = hashes(&exported).unwrap();
    let reexported = reexport(root, &exported, &config);
    assert_eq!(
        hashes(&config.world_dir).unwrap(),
        native_before,
        "native export source changed"
    );
    assert_eq!(
        hashes(&exported).unwrap(),
        exported_before,
        "Anvil reimport source changed"
    );

    for path in [&exported, &reexported] {
        assert_anvil_ticks(path, NATIVE, "fluid_ticks", &[]);
        assert_anvil_ticks(path, NATIVE, "block_ticks", &BLOCK_SEED);
    }
}
