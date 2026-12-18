use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use mc_chunk_loader::ChunkSource;
use mc_nbt::Tag;
use mc_world::native::NativeStore;
use mc_world::{Chunk, ChunkGenerator, ChunkPos};

use crate::registry::CoreRegistry;
use crate::world::ChunkWorld;

struct CountingEmpty {
    air: u32,
    geometry: mc_world::ChunkGeometry,
    generated: Arc<AtomicUsize>,
}

impl ChunkGenerator for CountingEmpty {
    fn generate(&self, pos: ChunkPos) -> Chunk {
        self.generated.fetch_add(1, Ordering::Relaxed);
        Chunk::empty_with_geometry(
            pos,
            mc_world::BlockStateId(self.air),
            mc_data::Identifier::parse("minecraft:plains").unwrap(),
            self.geometry,
        )
    }
}

fn source(
    store: Arc<NativeStore>,
    dimension: u32,
    geometry: mc_world::ChunkGeometry,
    registry: &CoreRegistry,
    generated: &Arc<AtomicUsize>,
) -> Arc<ChunkSource> {
    crate::world::worker_source(
        42,
        Some(store),
        dimension,
        Arc::new(CountingEmpty {
            air: registry.states.air,
            geometry,
            generated: Arc::clone(generated),
        }),
        registry,
        geometry,
    )
}

#[test]
fn corrupt_native_block_entity_never_generates_or_overwrites_at_checkpoint() {
    let directory = tempfile::tempdir().unwrap();
    let registry = CoreRegistry::load(Some(
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/vanilla"),
    ))
    .unwrap();
    let store = crate::world::world_tests::native_store(directory.path(), &registry);
    let pos = ChunkPos { x: 3, z: -2 };
    let block = mc_world::BlockPos {
        x: 49,
        y: 100,
        z: -31,
    };
    let mut chunk = Chunk::empty(
        pos,
        mc_world::BlockStateId(registry.states.air),
        mc_data::Identifier::parse("minecraft:plains").unwrap(),
    );
    let mut corrupt_nbt = Vec::new();
    mc_nbt::write_network(
        &mut corrupt_nbt,
        &Tag::Compound(vec![
            ("id".into(), Tag::String("minecraft:conduit".into())),
            ("x".into(), Tag::Int(block.x)),
            ("y".into(), Tag::Int(block.y)),
            ("z".into(), Tag::Int(block.z)),
            ("Target".into(), Tag::IntArray(vec![1, 2, 3])),
        ]),
    )
    .unwrap();
    chunk.block_entities.insert(block, corrupt_nbt);
    store
        .import_chunk(0, &chunk, &registry.blocks, &registry.items)
        .unwrap();
    let original_counts = store.record_counts().unwrap();
    let generated = Arc::new(AtomicUsize::new(0));
    let source = source(
        Arc::clone(&store),
        0,
        mc_world::OVERWORLD_GEOMETRY,
        &registry,
        &generated,
    );
    let error = source.load_or_generate(pos).unwrap_err();
    assert_eq!(error.dimension, 0);
    assert_eq!(error.pos, pos);
    assert!(
        error
            .reason
            .contains("conduit Target: expected TAG_Int_Array[4]"),
        "{error}"
    );
    assert_eq!(generated.load(Ordering::Relaxed), 0);

    // Unseen corruption is discovered on journal preparation, not capture.
    // Failed preparation must keep the absent interval pending for retry.
    let mut deferred_world = ChunkWorld::new_native(
        42,
        Arc::clone(&store),
        0,
        Arc::clone(&source.generator),
        &registry,
        mc_world::BlockStateId(registry.states.air),
        [block.x, block.y, block.z],
        mc_world::OVERWORLD_GEOMETRY,
    );
    let mut replay = crate::journal::Replay {
        tick: 20,
        ..Default::default()
    };
    replay.inhabited_time.insert(
        [pos.x, pos.z],
        crate::journal::InhabitedTimeImage {
            chunk: [pos.x, pos.z],
            value: 400,
            tick: 20,
            active: false,
        },
    );
    deferred_world.restore_inhabited_time(&replay, None);
    for _ in 0..2 {
        let capture = deferred_world.capture_dirty(&Default::default());
        assert!(capture.load_error().is_none());
        assert_eq!(capture.written().len(), 1, "failed capture remains pending");
        assert!(
            capture
                .visit_native(|_| Ok(()))
                .err()
                .unwrap()
                .to_string()
                .contains(&error.to_string())
        );
        assert!(!deferred_world.has_chunk(pos.x, pos.z));
        assert_eq!(store.record_counts().unwrap(), original_counts);
        assert_eq!(store.read_checkpoint().unwrap().tick, 0);
    }
    drop(deferred_world);

    let mut world = ChunkWorld::new_native(
        42,
        Arc::clone(&store),
        0,
        Arc::clone(&source.generator),
        &registry,
        mc_world::BlockStateId(registry.states.air),
        [block.x, block.y, block.z],
        mc_world::OVERWORLD_GEOMETRY,
    );
    let want = [(pos, 0)].into_iter().collect();
    assert!(world.ensure_blocking(&want).is_empty());
    assert!(!world.has_chunk(pos.x, pos.z));
    assert_eq!(
        world.load_error(pos).unwrap().to_string(),
        error.to_string()
    );
    assert!(world.ensure_blocking(&want).is_empty());
    assert_eq!(world.load_errors().count(), 1);
    world.set_block(block.x, block.y, block.z, registry.states.dirt);
    assert_eq!(world.block_at(block.x, block.y, block.z), None);
    world.set_opaque_block_entity(block, None);
    assert_eq!(world.flush_dirty(&Default::default()).unwrap(), 0);
    assert!(world.take_generated().is_none());

    let mut scheduled = world.capture_dirty(&Default::default());
    world.capture_scheduled_block_ticks(
        &mut scheduled,
        vec![(
            pos,
            vec![mc_world::ScheduledBlockTick::new(
                block,
                mc_data::Identifier::parse("minecraft:stone").unwrap(),
                1,
                0,
            )],
        )],
    );
    // Scheduled work for an unloadable chunk is dropped and counted; it never declines.
    assert!(scheduled.load_error().is_none());
    assert_eq!(scheduled.refused().len(), 1);
    assert_eq!(scheduled.refused()[0].error.to_string(), error.to_string());
    assert_eq!(scheduled.refused()[0].unsaved, 0);
    assert_eq!(scheduled.refused()[0].scheduled, 1);
    assert!(scheduled.written().is_empty());
    scheduled.write().unwrap();
    let mut scheduled_fluid = world.capture_dirty(&Default::default());
    let mut fluids = crate::fluids::FluidTicks::default();
    assert!(fluids.schedule(
        block,
        &mc_data::Identifier::parse("minecraft:water").unwrap(),
        1,
        0
    ));
    world.capture_scheduled_fluid_ticks(&mut scheduled_fluid, &fluids);
    assert!(scheduled_fluid.load_error().is_none());
    assert_eq!(scheduled_fluid.refused()[0].scheduled, 1);
    assert!(scheduled_fluid.written().is_empty());
    scheduled_fluid.write().unwrap();

    // A container edit (or removal) mark on a refused chunk is unsaved custody: only the
    // mark remembers a removed record, so it declines, repeatedly, counted.
    world.mark_block_entity_dirty(block);
    for _ in 0..2 {
        let capture = world.capture_dirty(&Default::default());
        assert_eq!(capture.load_error().unwrap().to_string(), error.to_string());
        assert_eq!(capture.refused()[0].unsaved, 1);
        assert!(capture.write().is_err());
        assert_eq!(store.record_counts().unwrap(), original_counts);
        assert_eq!(store.read_checkpoint().unwrap().tick, 0);
    }
    // A changed block-entity record of the refused chunk (a container edit) is unsaved
    // custody: skipping it would commit the rest of the world without it.
    let mut world = {
        drop(world);
        ChunkWorld::new_native(
            42,
            Arc::clone(&store),
            0,
            Arc::clone(&source.generator),
            &registry,
            mc_world::BlockStateId(registry.states.air),
            [block.x, block.y, block.z],
            mc_world::OVERWORLD_GEOMETRY,
        )
    };
    assert!(world.ensure_blocking(&want).is_empty());
    let mut changed = crate::core::CheckpointBlockEntities::default();
    changed.insert(
        (block.x, block.y, block.z),
        crate::journal::ReplayBlockEntity {
            slots: Vec::new(),
            furnace: None,
            tick: 0,
        },
    );
    let capture = world.capture_dirty(&changed);
    assert_eq!(capture.refused()[0].unsaved, 1);
    assert!(capture.load_error().is_some());
    assert!(capture.write().is_err());
    drop(world);
    let mut world = ChunkWorld::new_native(
        42,
        Arc::clone(&store),
        0,
        Arc::clone(&source.generator),
        &registry,
        mc_world::BlockStateId(registry.states.air),
        [block.x, block.y, block.z],
        mc_world::OVERWORLD_GEOMETRY,
    );
    // A replayed block write into the refused chunk sits in the overlay and is kept.
    world.set_block(block.x, block.y, block.z, registry.states.dirt);
    assert!(world.ensure_blocking(&want).is_empty());
    for _ in 0..2 {
        let capture = world.capture_dirty(&Default::default());
        assert_eq!(capture.refused()[0].unsaved, 1);
        assert!(capture.load_error().is_some());
        assert!(capture.write().is_err());
        assert!(!world.overlay_is_empty());
        assert_eq!(store.record_counts().unwrap(), original_counts);
    }
    assert_eq!(generated.load(Ordering::Relaxed), 0);
    assert!(!directory.path().join("region").exists());
}

#[test]
fn nether_repairs_stored_sky_keeps_seam_emission_and_reopens_dark() {
    use crate::dimensions::Dimension;
    use mc_world::BlockStateId;
    use mc_world::light::ChunkLight;

    let directory = tempfile::tempdir().unwrap();
    let registry = CoreRegistry::load(Some(
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/vanilla"),
    ))
    .unwrap();
    let dim = crate::native_checkpoint::dimension_id(Dimension::Nether);
    let geometry = Dimension::Nether.geometry();
    let a = ChunkPos { x: -1, z: 0 };
    let b = ChunkPos { x: 0, z: 0 };
    let air = BlockStateId(registry.states.air);
    let open = || {
        ChunkWorld::new_native(
            42,
            crate::world::world_tests::native_store(directory.path(), &registry),
            dim,
            Arc::new(CountingEmpty {
                air: air.0,
                geometry,
                generated: Arc::new(AtomicUsize::new(0)),
            }),
            &registry,
            air,
            [0, 64, 0],
            geometry,
        )
    };
    let mut world = open();
    {
        let source = world.chunk_source();
        for pos in [a, b] {
            // Previous servers baked direct sky even in this dimension.
            let mut chunk = source.generator.generate(pos);
            if pos == a {
                chunk.set_block(15, 80, 7, BlockStateId(registry.states.torch));
            }
            mc_light::bake_missing(&mut chunk, &registry.light);
            assert_eq!(
                ChunkLight::from_chunk(&chunk).unwrap().sky_at(2, 110, 2),
                15
            );
            source
                .native
                .as_ref()
                .unwrap()
                .import_chunk(dim, &chunk, &registry.blocks, &registry.items)
                .unwrap();
        }
    }
    let mut wanted = rustc_hash::FxHashMap::default();
    for pos in [a, b] {
        wanted.insert(pos, 0);
        assert!(world.ensure(&wanted).is_empty());
        world.wait_for_ready_for_test(pos);
        assert_eq!(world.ensure(&wanted), [pos]);
        assert_eq!(world.light_at(pos.x * 16, 110, 2), Some((0, 0)));
    }
    assert_eq!(world.light_at(0, 80, 7), Some((0, 13)));
    world.set_block(-1, 80, 7, registry.states.stone);
    world.fold_overlay();
    assert_eq!(world.light_at(0, 80, 7), Some((0, 0)));
    world.set_block(-1, 80, 7, registry.states.torch);
    world.fold_overlay();
    assert_eq!(world.light_at(0, 80, 7), Some((0, 13)));
    world.flush_dirty(&Default::default()).unwrap();
    drop(world);
    let mut world = open();
    for pos in [a, b] {
        let stored = world.chunk_source().load_native(pos).unwrap().unwrap();
        assert!(
            stored
                .section_lights
                .iter()
                .all(|s| s.sky.as_ref().unwrap().is_zero())
        );
    }
    world.ensure_blocking(&wanted);
    assert_eq!(world.light_at(0, 80, 7), Some((0, 13)));
    let chunk = world.chunk(b).unwrap();
    let wire = mc_world::wire::encode_chunk_light(
        &ChunkLight::from_chunk(chunk).unwrap(),
        chunk.has_skylight,
    );
    assert!(wire.sky_updates.is_empty());
    assert_eq!(
        wire.empty_sky_y_mask,
        [(1_i64 << (geometry.section_count() + 2)) - 1]
    );
    assert!(!wire.block_updates.is_empty());
}

#[test]
fn stored_nether_sky_is_repaired_without_a_block_edit_or_even_residency() {
    use crate::dimensions::Dimension;
    use mc_world::{BlockStateId, LightSection};

    let directory = tempfile::tempdir().unwrap();
    let registry = CoreRegistry::load(Some(
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/vanilla"),
    ))
    .unwrap();
    let dim = crate::native_checkpoint::dimension_id(Dimension::Nether);
    let geometry = Dimension::Nether.geometry();
    let store = crate::world::world_tests::native_store(directory.path(), &registry);
    let generated = Arc::new(AtomicUsize::new(0));
    let loader = source(Arc::clone(&store), dim, geometry, &registry, &generated);
    let mut world = ChunkWorld::new_native(
        42,
        Arc::clone(&store),
        dim,
        Arc::clone(&loader.generator),
        &registry,
        BlockStateId(registry.states.air),
        [0, 80, 0],
        geometry,
    );
    let near = ChunkPos { x: 0, z: 0 };
    let far = ChunkPos { x: 9, z: 0 };
    for pos in [near, far] {
        let mut old = loader.generator.generate(pos);
        old.set_block(8, 80, 8, BlockStateId(registry.states.torch));
        mc_light::bake_missing(&mut old, &registry.light);
        old.boundary_section_lights[1].sky = Some(LightSection::uniform(0xff));
        if pos == far {
            old.section_lights[4].sky = None;
            // The torch lighting the corner is across the chunk boundary.
            old.section_lights[5].block.as_mut().unwrap().set(0, 13);
        }
        store
            .import_chunk(dim, &old, &registry.blocks, &registry.items)
            .unwrap();
        let raw = loader.load_native(pos).unwrap().unwrap();
        assert_eq!(raw.section_lights[5].sky.as_ref().unwrap().get(0), 15);
    }
    let mut wanted = rustc_hash::FxHashMap::default();
    wanted.insert(near, 0);
    assert!(world.ensure(&wanted).is_empty());
    world.wait_for_ready_for_test(near);
    assert_eq!(world.ensure(&wanted), [near]);
    assert_eq!(world.light_at(8, 80, 8), Some((0, 14)));
    let mut capture = world.capture_dirty(&Default::default());
    world.capture_scheduled_block_ticks(
        &mut capture,
        vec![(
            far,
            vec![mc_world::ScheduledBlockTick::new(
                mc_world::BlockPos {
                    x: 152,
                    y: 80,
                    z: 8,
                },
                mc_data::Identifier::parse("minecraft:torch").unwrap(),
                1,
                0,
            )],
        )],
    );
    world.mark_flushed(&capture.write().unwrap());
    assert!(!world.has_chunk(far.x, far.z));
    drop(capture);
    drop(world);
    drop(loader);
    drop(store);
    let reopened = crate::world::world_tests::native_store(directory.path(), &registry);
    for pos in [near, far] {
        let raw = reopened
            .read_chunk(
                dim,
                pos,
                &registry.blocks,
                &registry.items,
                &registry.chest_loot,
            )
            .unwrap()
            .unwrap();
        assert!(
            raw.section_lights
                .iter()
                .all(|s| s.sky.as_ref().unwrap().is_zero()),
            "{pos:?}"
        );
        assert!(
            raw.boundary_section_lights
                .iter()
                .all(|s| s.sky.as_ref().is_none_or(LightSection::is_zero))
        );
        assert_eq!(
            raw.section_lights[5]
                .block
                .as_ref()
                .unwrap()
                .get(8 * 16 + 8),
            14
        );
        if pos == far {
            assert_eq!(raw.section_lights[5].block.as_ref().unwrap().get(0), 13);
        }
        assert_eq!(raw.scheduled_block_ticks().len(), usize::from(pos == far));
    }
}

#[test]
fn native_imported_air_wins_and_only_absence_generates_in_each_dimension() {
    let directory = tempfile::tempdir().unwrap();
    let registry = CoreRegistry::load(Some(
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/vanilla"),
    ))
    .unwrap();
    let store = crate::world::world_tests::native_store(directory.path(), &registry);
    let imported_pos = ChunkPos { x: -3, z: 2 };
    let absent_pos = ChunkPos { x: -4, z: 2 };
    for dimension in 0..3 {
        let geometry = if dimension == 0 {
            mc_world::OVERWORLD_GEOMETRY
        } else {
            mc_world::ChunkGeometry::new(0, 256).unwrap()
        };
        let generated = Arc::new(AtomicUsize::new(0));
        let source = source(
            Arc::clone(&store),
            dimension,
            geometry,
            &registry,
            &generated,
        );
        let chunk = Chunk::empty_with_geometry(
            imported_pos,
            mc_world::BlockStateId(registry.states.air),
            mc_data::Identifier::parse("minecraft:plains").unwrap(),
            geometry,
        );
        store
            .import_chunk(dimension, &chunk, &registry.blocks, &registry.items)
            .unwrap();
        let (stored, was_generated) = source.load_or_generate(imported_pos).unwrap();
        assert!(!was_generated);
        assert_eq!(stored.geometry(), geometry);
        assert_eq!(generated.load(Ordering::Relaxed), 0);
        let (fresh, was_generated) = source.load_or_generate(absent_pos).unwrap();
        assert!(was_generated);
        assert_eq!(fresh.geometry(), geometry);
        let sky = if dimension
            == crate::native_checkpoint::dimension_id(crate::dimensions::Dimension::Nether)
        {
            0
        } else {
            15
        };
        for air in [&stored, &fresh] {
            let light = mc_world::light::ChunkLight::from_chunk(air).unwrap();
            assert_eq!(light.sky_at(8, 100, 8), sky, "dimension {dimension}");
        }
        assert_eq!(generated.load(Ordering::Relaxed), 1);
    }
    let generated = Arc::new(AtomicUsize::new(0));
    let unknown = source(
        store,
        99,
        mc_world::OVERWORLD_GEOMETRY,
        &registry,
        &generated,
    );
    assert!(unknown.load_or_generate(imported_pos).is_err());
    assert_eq!(
        generated.load(Ordering::Relaxed),
        0,
        "unknown native dimension is not absence"
    );
}

#[test]
fn memory_constructor_has_no_persistence_source_or_generated_saves() {
    let registry = CoreRegistry::load(Some(
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/vanilla"),
    ))
    .unwrap();
    let generated = Arc::new(AtomicUsize::new(0));
    let mut world = ChunkWorld::new(
        42,
        Arc::new(CountingEmpty {
            air: registry.states.air,
            geometry: mc_world::OVERWORLD_GEOMETRY,
            generated: Arc::clone(&generated),
        }),
        &registry,
        mc_world::BlockStateId(registry.states.air),
        [0, 64, 0],
        mc_world::OVERWORLD_GEOMETRY,
    );
    let pos = ChunkPos { x: 0, z: 0 };
    assert_eq!(
        world.ensure_blocking(&[(pos, 0)].into_iter().collect()),
        vec![pos]
    );
    assert_eq!(generated.load(Ordering::Relaxed), 1);
    assert!(
        world.take_generated().is_none(),
        "memory worlds never enqueue durable generated bases"
    );
}

#[test]
fn checkpoint_bases_are_immutable_and_persisted_bases_are_not_regenerated() {
    let directory = tempfile::tempdir().unwrap();
    let registry = CoreRegistry::load(Some(
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/vanilla"),
    ))
    .unwrap();
    let store = crate::world::world_tests::native_store(directory.path(), &registry);
    let generated = Arc::new(AtomicUsize::new(0));
    let source = source(
        Arc::clone(&store),
        0,
        mc_world::OVERWORLD_GEOMETRY,
        &registry,
        &generated,
    );
    let pos = ChunkPos { x: 0, z: 0 };
    let mut world = ChunkWorld::new_native(
        42,
        Arc::clone(&store),
        0,
        Arc::clone(&source.generator),
        &registry,
        mc_world::BlockStateId(registry.states.air),
        [0, 64, 0],
        mc_world::OVERWORLD_GEOMETRY,
    );
    world.ensure_blocking(&[(pos, 0)].into_iter().collect());
    let immutable_generated = world.take_generated().unwrap();
    world.set_block(4, 100, 4, registry.states.dirt);
    world.fold_overlay();
    let capture = world.capture_dirty(&Default::default());
    let mut visits = 0;
    capture
        .visit_native(|snapshot| {
            visits += 1;
            assert_eq!(snapshot.dimension, 0);
            assert_eq!(
                snapshot.base.get_block(4, 100, 4).unwrap().0,
                registry.states.air
            );
            assert_eq!(
                snapshot.effective.get_block(4, 100, 4).unwrap().0,
                registry.states.dirt
            );
            Ok(())
        })
        .unwrap();
    assert_eq!(visits, 1);
    assert!(Arc::ptr_eq(capture.store().unwrap(), &store));
    assert!(Arc::ptr_eq(capture.registry(), &registry.blocks));
    let written = capture.write().unwrap();
    world.mark_flushed(&written);
    let after_first_checkpoint = generated.load(Ordering::Relaxed);
    immutable_generated.fill_generated().unwrap();
    assert_eq!(
        source
            .load_native(pos)
            .unwrap()
            .unwrap()
            .get_block(4, 100, 4)
            .unwrap()
            .0,
        registry.states.dirt,
        "delayed generated save preserves effective gameplay",
    );
    world.set_block(5, 100, 4, registry.states.stone);
    world.fold_overlay();
    world.flush_dirty(&Default::default()).unwrap();
    assert_eq!(
        generated.load(Ordering::Relaxed),
        after_first_checkpoint,
        "the first checkpoint stored the immutable base",
    );
    let capture = world.capture_dirty(&Default::default());
    assert!(
        capture.fill_generated().is_err(),
        "effective captures are not generation bases"
    );
}

#[test]
fn absent_checkpoint_metadata_is_frozen_and_prepared_off_tick_in_each_dimension() {
    let directory = tempfile::tempdir().unwrap();
    let registry = CoreRegistry::load(Some(
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/vanilla"),
    ))
    .unwrap();
    let store = crate::world::world_tests::native_store(directory.path(), &registry);
    for dimension in 0..3 {
        let geometry = if dimension == 0 {
            mc_world::OVERWORLD_GEOMETRY
        } else {
            mc_world::ChunkGeometry::new(0, 256).unwrap()
        };
        let generated = Arc::new(AtomicUsize::new(0));
        let source = source(
            Arc::clone(&store),
            dimension,
            geometry,
            &registry,
            &generated,
        );
        let pos = ChunkPos { x: 3, z: -2 };
        let block = mc_world::BlockPos {
            x: 49,
            y: 100,
            z: -31,
        };
        let mut world = ChunkWorld::new_native(
            42,
            Arc::clone(&store),
            dimension,
            Arc::clone(&source.generator),
            &registry,
            mc_world::BlockStateId(registry.states.air),
            [block.x, block.y, block.z],
            geometry,
        );
        let mut replay = crate::journal::Replay {
            tick: 20,
            ..Default::default()
        };
        replay.inhabited_time.insert(
            [pos.x, pos.z],
            crate::journal::InhabitedTimeImage {
                chunk: [pos.x, pos.z],
                value: 70,
                tick: 10,
                active: true,
            },
        );
        world.restore_inhabited_time(&replay, None);
        let blocks = vec![mc_world::ScheduledBlockTick::new(
            block,
            mc_data::Identifier::parse("minecraft:stone").unwrap(),
            3,
            -1,
        )];
        let mut fluids = crate::fluids::FluidTicks::default();
        assert!(fluids.schedule(
            block,
            &mc_data::Identifier::parse("minecraft:water").unwrap(),
            24,
            1
        ));
        let original_counts = store.record_counts().unwrap();
        let mut capture = world.capture_dirty(&Default::default());
        world.capture_scheduled_block_ticks(&mut capture, vec![(pos, blocks.clone())]);
        world.capture_scheduled_fluid_ticks(&mut capture, &fluids);
        assert_eq!(
            generated.load(Ordering::Relaxed),
            0,
            "capture must not load, generate, or bake an absent base"
        );
        assert!(!world.has_chunk(pos.x, pos.z));
        assert!(
            world.snapshot().is_empty(),
            "no incidental simulation admission"
        );
        assert_eq!(store.record_counts().unwrap(), original_counts);
        assert_eq!(capture.written().len(), 1, "domains compose into one image");

        // Gameplay admission before journal preparation restores the live
        // interval, without changing the capture's frozen counter or queues.
        world.ensure_blocking(&[(pos, 0)].into_iter().collect());
        assert_eq!(world.chunk(pos).unwrap().inhabited_time(), 80);
        world.tick_inhabited_time(pos, 21);
        world.finish_inhabited_tick(21);
        world.set_scheduled_block_ticks(pos, Vec::new());
        assert!(fluids.schedule(
            block,
            &mc_data::Identifier::parse("minecraft:lava").unwrap(),
            30,
            0
        ));
        let mut visits = 0;
        capture
            .visit_native(|snapshot| {
                visits += 1;
                assert_eq!(snapshot.dimension, dimension);
                assert_eq!(snapshot.base.inhabited_time(), 0);
                assert!(snapshot.base.scheduled_block_ticks().is_empty());
                assert!(snapshot.base.scheduled_fluid_ticks().is_empty());
                assert_eq!(snapshot.effective.inhabited_time(), 80);
                assert_eq!(snapshot.effective.scheduled_block_ticks(), blocks);
                assert!(snapshot.effective.scheduled_fluid_ticks().is_empty());
                Ok(())
            })
            .unwrap();
        assert_eq!(visits, 1);
        world.mark_flushed(&capture.write().unwrap());
        assert!(
            !world.evict_outside(&Default::default()).contains(&pos),
            "admission and a newer interval fence the old absent ACK"
        );
        assert_eq!(world.inhabited_time(pos), 81);
        world.flush_dirty(&Default::default()).unwrap();
        let durable = source.load_native(pos).unwrap().unwrap();
        assert_eq!(durable.inhabited_time(), 81);
        assert!(durable.scheduled_block_ticks().is_empty());
        assert!(durable.scheduled_fluid_ticks().is_empty());
    }
}

#[test]
fn deferred_native_metadata_rebakes_untrusted_imported_light_without_admission() {
    let directory = tempfile::tempdir().unwrap();
    let registry = CoreRegistry::load(Some(
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/vanilla"),
    ))
    .unwrap();
    let store = crate::world::world_tests::native_store(directory.path(), &registry);
    let generated = Arc::new(AtomicUsize::new(0));
    let source = source(
        Arc::clone(&store),
        0,
        mc_world::OVERWORLD_GEOMETRY,
        &registry,
        &generated,
    );
    let pos = ChunkPos { x: 0, z: 0 };
    let mut imported = source.generator.generate(pos);
    imported.set_block(8, 100, 8, mc_world::BlockStateId(registry.states.torch));
    // No baked arrays: importing metadata must never certify derived lighting.
    assert!(mc_world::light::ChunkLight::from_chunk(&imported).is_none());
    store
        .import_chunk(0, &imported, &registry.blocks, &registry.items)
        .unwrap();
    let mut oracle = imported.clone();
    mc_light::bake_missing(&mut oracle, &registry.light);
    generated.store(0, Ordering::Relaxed);
    let mut world = ChunkWorld::new_native(
        42,
        Arc::clone(&store),
        0,
        Arc::clone(&source.generator),
        &registry,
        mc_world::BlockStateId(registry.states.air),
        [0, 100, 0],
        mc_world::OVERWORLD_GEOMETRY,
    );
    let block = mc_world::BlockPos { x: 8, y: 100, z: 8 };
    let mut capture = world.capture_dirty(&Default::default());
    world.capture_scheduled_block_ticks(
        &mut capture,
        vec![(
            pos,
            vec![mc_world::ScheduledBlockTick::new(
                block,
                mc_data::Identifier::parse("minecraft:torch").unwrap(),
                1,
                0,
            )],
        )],
    );
    let mut visits = 0;
    capture
        .visit_native(|snapshot| {
            visits += 1;
            assert_eq!(snapshot.effective.section_lights, oracle.section_lights);
            assert_eq!(
                snapshot.effective.boundary_section_lights,
                oracle.boundary_section_lights
            );
            Ok(())
        })
        .unwrap();
    assert_eq!(visits, 1);
    assert_eq!(
        generated.load(Ordering::Relaxed),
        0,
        "imported coverage wins"
    );
    assert!(!world.has_chunk(pos.x, pos.z));
}

#[test]
fn absent_metadata_visitor_streams_one_chunk_and_late_failure_never_acks() {
    let directory = tempfile::tempdir().unwrap();
    let registry = CoreRegistry::load(Some(
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/vanilla"),
    ))
    .unwrap();
    let store = crate::world::world_tests::native_store(directory.path(), &registry);
    let generated = Arc::new(AtomicUsize::new(0));
    let source = source(
        Arc::clone(&store),
        0,
        mc_world::OVERWORLD_GEOMETRY,
        &registry,
        &generated,
    );
    let mut world = ChunkWorld::new_native(
        42,
        Arc::clone(&store),
        0,
        Arc::clone(&source.generator),
        &registry,
        mc_world::BlockStateId(registry.states.air),
        [8, 100, 8],
        mc_world::OVERWORLD_GEOMETRY,
    );
    // Three absent metadata-only captures: nothing resident, nothing generated.
    let mut replay = crate::journal::Replay {
        tick: 20,
        ..Default::default()
    };
    for (x, z) in [(0, 0), (1, 0), (2, 0)] {
        replay.inhabited_time.insert(
            [x, z],
            crate::journal::InhabitedTimeImage {
                chunk: [x, z],
                value: 40,
                tick: 20,
                active: false,
            },
        );
    }
    world.restore_inhabited_time(&replay, None);
    let capture = world.capture_dirty(&Default::default());
    assert_eq!(capture.written().len(), 3);
    assert_eq!(generated.load(Ordering::Relaxed), 0);
    assert!(world.snapshot().is_empty());
    // The visitor resolves one absent base/effective pair at a time: a late
    // preparation error aborts the stream without ACK or partial publish.
    let mut visited = 0;
    let late = capture
        .visit_native(|snapshot| {
            visited += 1;
            assert_eq!(snapshot.effective.inhabited_time(), 40);
            if visited == 2 {
                return Err(crate::config::CoreError::Storage(
                    "late chunk preparation failure".into(),
                ));
            }
            Ok(())
        })
        .unwrap_err()
        .to_string();
    assert!(late.contains("late chunk preparation failure"), "{late}");
    assert_eq!(visited, 2, "stream stops at the failing chunk");
    assert_eq!(store.read_checkpoint().unwrap().tick, 0);
    assert_eq!(capture.written().len(), 3, "failed capture remains pending");
    assert_eq!(generated.load(Ordering::Relaxed), 2);
    assert!(world.snapshot().is_empty(), "visiting never admits");
    // Retry succeeds end to end through the streaming fixture commit.
    let retry = world.capture_dirty(&Default::default());
    assert_eq!(retry.written(), capture.written());
    let mut retried = 0;
    retry
        .visit_native(|_| {
            retried += 1;
            Ok(())
        })
        .unwrap();
    assert_eq!(retried, 3);
    world.mark_flushed(&retry.write().unwrap());
    assert!(
        world
            .capture_dirty(&Default::default())
            .written()
            .is_empty(),
        "only a successful revision-matching ACK clears the absent images"
    );
}

#[test]
fn refused_chunk_never_blocks_other_chunks_and_stays_refused() {
    let directory = tempfile::tempdir().unwrap();
    let registry = CoreRegistry::load(Some(
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/vanilla"),
    ))
    .unwrap();
    let store = crate::world::world_tests::native_store(directory.path(), &registry);
    let refused = ChunkPos { x: 3, z: -2 };
    let refused_block = mc_world::BlockPos {
        x: 49,
        y: 100,
        z: -31,
    };
    let healthy = ChunkPos { x: 0, z: 0 };
    let air = mc_world::BlockStateId(registry.states.air);
    let biome = mc_data::Identifier::parse("minecraft:plains").unwrap();
    let mut bad = Chunk::empty(refused, air, biome.clone());
    let mut corrupt_nbt = Vec::new();
    mc_nbt::write_network(
        &mut corrupt_nbt,
        &Tag::Compound(vec![
            ("id".into(), Tag::String("minecraft:conduit".into())),
            ("x".into(), Tag::Int(refused_block.x)),
            ("y".into(), Tag::Int(refused_block.y)),
            ("z".into(), Tag::Int(refused_block.z)),
            ("Target".into(), Tag::IntArray(vec![1, 2, 3])),
        ]),
    )
    .unwrap();
    bad.block_entities.insert(refused_block, corrupt_nbt);
    store
        .import_chunk(0, &bad, &registry.blocks, &registry.items)
        .unwrap();
    store
        .import_chunk(
            0,
            &Chunk::empty(healthy, air, biome),
            &registry.blocks,
            &registry.items,
        )
        .unwrap();
    let imported = store.record_counts().unwrap();
    let generated = Arc::new(AtomicUsize::new(0));
    let source = source(
        Arc::clone(&store),
        0,
        mc_world::OVERWORLD_GEOMETRY,
        &registry,
        &generated,
    );
    let reason = source.load_or_generate(refused).unwrap_err().to_string();
    let new_world = || {
        ChunkWorld::new_native(
            42,
            Arc::clone(&store),
            0,
            Arc::clone(&source.generator),
            &registry,
            air,
            [1, 100, 1],
            mc_world::OVERWORLD_GEOMETRY,
        )
    };

    let mut world = new_world();
    let want = [(refused, 0), (healthy, 0)].into_iter().collect();
    assert_eq!(world.ensure_blocking(&want), vec![healthy]);
    assert!(!world.has_chunk(refused.x, refused.z));
    assert!(world.has_chunk(healthy.x, healthy.z));
    world.set_block(1, 100, 1, registry.states.dirt);

    // The refusal lists the chunk but never fails the checkpoint.
    let capture = world.capture_dirty(&Default::default());
    assert!(capture.load_error().is_none());
    assert_eq!(capture.refused().len(), 1);
    assert_eq!(capture.refused()[0].error.pos, refused);
    assert_eq!(capture.refused()[0].unsaved, 0);
    assert_eq!(capture.refused()[0].error.to_string(), reason);
    assert_eq!(
        capture
            .written()
            .iter()
            .map(|(pos, _)| *pos)
            .collect::<Vec<_>>(),
        vec![healthy]
    );
    world.mark_flushed(&capture.write().unwrap());
    let committed = store.record_counts().unwrap();
    assert_eq!(committed.imported_chunks, imported.imported_chunks);
    assert!(committed.applied_chunks > imported.applied_chunks);
    // Later checkpoints keep committing and keep listing the refusal.
    let later = world.capture_dirty(&Default::default());
    assert!(later.load_error().is_none());
    assert_eq!(later.refused().len(), 1);
    drop(world);

    // Restart: the stored record is untouched, still refused with the same
    // reason, and never generated over; the healthy edit is durable.
    let mut world = new_world();
    assert_eq!(world.ensure_blocking(&want), vec![healthy]);
    assert_eq!(world.load_error(refused).unwrap().to_string(), reason);
    assert_eq!(world.block_at(1, 100, 1), Some(registry.states.dirt));
    assert_eq!(store.record_counts().unwrap(), committed);
    assert_eq!(
        source.load_or_generate(refused).unwrap_err().to_string(),
        reason
    );
    assert_eq!(generated.load(Ordering::Relaxed), 0);
}

#[test]
fn refusing_a_resident_chunk_keeps_custody_of_its_unsaved_edits() {
    let directory = tempfile::tempdir().unwrap();
    let registry = CoreRegistry::load(Some(
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/vanilla"),
    ))
    .unwrap();
    let store = crate::world::world_tests::native_store(directory.path(), &registry);
    let air = mc_world::BlockStateId(registry.states.air);
    let biome = mc_data::Identifier::parse("minecraft:plains").unwrap();
    let edited = ChunkPos { x: 0, z: 0 };
    let untouched = ChunkPos { x: 1, z: 0 };
    for pos in [edited, untouched] {
        store
            .import_chunk(
                0,
                &Chunk::empty(pos, air, biome.clone()),
                &registry.blocks,
                &registry.items,
            )
            .unwrap();
    }
    let generated = Arc::new(AtomicUsize::new(0));
    let source = source(
        Arc::clone(&store),
        0,
        mc_world::OVERWORLD_GEOMETRY,
        &registry,
        &generated,
    );
    let mut world = ChunkWorld::new_native(
        42,
        Arc::clone(&store),
        0,
        Arc::clone(&source.generator),
        &registry,
        air,
        [1, 100, 1],
        mc_world::OVERWORLD_GEOMETRY,
    );
    let want = [(edited, 0), (untouched, 0)].into_iter().collect();
    assert_eq!(world.ensure_blocking(&want).len(), 2);

    // A chunk refused as freshly loaded has nothing unsaved: the checkpoint skips it.
    world.reject_resident(untouched, "undecodable record".to_string());
    let capture = world.capture_dirty(&Default::default());
    assert!(capture.load_error().is_none());
    assert_eq!(capture.refused().len(), 1);
    assert_eq!(capture.refused()[0].unsaved, 0);

    // Edits made while it was resident are unsaved custody: committing the rest of
    // the world without them could duplicate an item that left such a chest, so the
    // checkpoint is declined, repeatedly, until the chunk is repaired.
    world.set_block(1, 100, 1, registry.states.dirt);
    world.reject_resident(edited, "undecodable record".to_string());
    for _ in 0..2 {
        let capture = world.capture_dirty(&Default::default());
        assert_eq!(capture.load_error().unwrap().pos, edited);
        assert_eq!(capture.refused().len(), 2);
        assert_eq!(capture.refused()[0].error.pos, edited);
        assert_eq!(capture.refused()[0].unsaved, 1);
        assert_eq!(capture.refused()[1].unsaved, 0);
        assert!(capture.write().is_err());
    }
}

/// The common runtime case: a plain block edit (no container, so no record and no
/// dirty mark) that tick end has already folded into the chunk's sections. Only
/// the chunk's dirty sections remember it; skipping the chunk would commit the
/// drop and the player's inventory while the stored chunk still has the block.
#[test]
fn refusing_a_resident_chunk_keeps_custody_of_folded_block_edits() {
    let directory = tempfile::tempdir().unwrap();
    let registry = CoreRegistry::load(Some(
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/vanilla"),
    ))
    .unwrap();
    let store = crate::world::world_tests::native_store(directory.path(), &registry);
    let air = mc_world::BlockStateId(registry.states.air);
    let biome = mc_data::Identifier::parse("minecraft:plains").unwrap();
    let pos = ChunkPos { x: 0, z: 0 };
    store
        .import_chunk(
            0,
            &Chunk::empty(pos, air, biome),
            &registry.blocks,
            &registry.items,
        )
        .unwrap();
    let generated = Arc::new(AtomicUsize::new(0));
    let source = source(
        Arc::clone(&store),
        0,
        mc_world::OVERWORLD_GEOMETRY,
        &registry,
        &generated,
    );
    let mut world = ChunkWorld::new_native(
        42,
        Arc::clone(&store),
        0,
        Arc::clone(&source.generator),
        &registry,
        air,
        [1, 100, 1],
        mc_world::OVERWORLD_GEOMETRY,
    );
    let want = [(pos, 0)].into_iter().collect();
    assert_eq!(world.ensure_blocking(&want).len(), 1);

    world.set_block(1, 100, 1, registry.states.dirt);
    world.fold_overlay();
    world.reject_resident(pos, "undecodable record".to_string());
    let capture = world.capture_dirty(&Default::default());
    assert_eq!(capture.load_error().unwrap().pos, pos);
    assert_eq!(capture.refused().len(), 1);
    assert!(capture.refused()[0].unsaved >= 1);
    assert!(capture.write().is_err());
}

/// Negative control for the frozen-world Anvil round trip
/// (`FREEZE-EXPORT-IMPORT-QUARANTINE`): a stored chunk whose debt anchor is
/// ahead of the prefix the served clock offers must stay refused, and a clock
/// that carries the exported prefix must admit the same chunk. The fix travels
/// the prefix; it never weakens this admission check.
#[test]
fn stored_debt_anchor_ahead_of_the_served_held_prefix_stays_refused() {
    let directory = tempfile::tempdir().unwrap();
    let registry = CoreRegistry::load(Some(
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/vanilla"),
    ))
    .unwrap();
    let store = crate::world::world_tests::native_store(directory.path(), &registry);
    let pos = ChunkPos { x: 12, z: -28 };
    let air = mc_world::BlockStateId(registry.states.air);
    let mut chunk = Chunk::empty(
        pos,
        air,
        mc_data::Identifier::parse("minecraft:plains").unwrap(),
    );
    // The row's exported chunk: frozen at 240, last simulated 251, anchor 11.
    crate::debt::project(&mut chunk, 251, 0, Some(11)).unwrap();
    store
        .import_chunk(0, &chunk, &registry.blocks, &registry.items)
        .unwrap();
    let original_counts = store.record_counts().unwrap();
    let generated = Arc::new(AtomicUsize::new(0));
    let source = source(
        Arc::clone(&store),
        0,
        mc_world::OVERWORLD_GEOMETRY,
        &registry,
        &generated,
    );
    let world = |recovered_held_ticks: u64| {
        let mut world = ChunkWorld::new_native(
            42,
            Arc::clone(&store),
            0,
            Arc::clone(&source.generator),
            &registry,
            air,
            [13, 100, -28],
            mc_world::OVERWORLD_GEOMETRY,
        );
        let replay = crate::journal::Replay {
            tick: 308,
            recovered_held_ticks,
            ..Default::default()
        };
        world.restore_sim_debt(&replay, None).unwrap();
        world
    };
    let want = [(pos, 0)].into_iter().collect();
    // No exported prefix (an older export): the anchor is ahead of the clock.
    let mut refused = world(0);
    assert!(refused.ensure_blocking(&want).is_empty());
    assert!(!refused.has_chunk(pos.x, pos.z));
    assert_eq!(
        refused.load_error(pos).unwrap().to_string(),
        "native dimension 0 chunk (12, -28): storage: simulation debt at chunk (12, -28): \
         invalid held anchor 11 at native 251; current tick 308, held ticks 0"
    );
    assert_eq!(
        generated.load(Ordering::Relaxed),
        0,
        "a refused stored chunk is never regenerated"
    );
    assert_eq!(store.record_counts().unwrap(), original_counts);
    // The fixed export's witness (308 - 240): the same chunk is admitted.
    let mut admitted = world(68);
    assert_eq!(admitted.ensure_blocking(&want).len(), 1);
    assert!(admitted.has_chunk(pos.x, pos.z));
    assert!(admitted.load_error(pos).is_none());
    assert_eq!(generated.load(Ordering::Relaxed), 0);
}
