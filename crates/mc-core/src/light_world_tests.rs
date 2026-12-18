use std::sync::Arc;

use mc_world::{BlockStateId, Chunk, ChunkGenerator, ChunkPos};
use rustc_hash::FxHashMap;

use crate::registry::CoreRegistry;
use crate::world::ChunkWorld;

struct EmptyWorld {
    air: u32,
    stone: u32,
    roof: bool,
}

impl ChunkGenerator for EmptyWorld {
    fn generate(&self, pos: ChunkPos) -> Chunk {
        let mut chunk = Chunk::empty(
            pos,
            BlockStateId(self.air),
            mc_data::Identifier::parse("minecraft:plains").unwrap(),
        );
        if self.roof && pos == (ChunkPos { x: 0, z: 0 }) {
            for x in 0..16 {
                for z in 0..16 {
                    chunk.set_block(x, 101, z, BlockStateId(self.stone));
                }
            }
        }
        chunk
    }
}

#[cfg(test)]
fn light_root() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/vanilla")
}

fn world(dir: Option<std::path::PathBuf>, roof: bool) -> (ChunkWorld, Arc<CoreRegistry>) {
    let registry = Arc::new(CoreRegistry::load(Some(&light_root())).unwrap());
    let generator: Arc<dyn ChunkGenerator> = Arc::new(EmptyWorld {
        air: registry.states.air,
        stone: registry.states.stone,
        roof,
    });
    let air = BlockStateId(registry.states.air);
    let world = if let Some(dir) = dir {
        let config = crate::CoreConfig::new(dir, 42);
        ChunkWorld::new_native(
            42,
            crate::native_checkpoint::tests::fixture_store(&config).unwrap(),
            crate::native_checkpoint::dimension_id(crate::dimensions::Dimension::Overworld),
            generator,
            &registry,
            air,
            [0, 100, 0],
            mc_world::OVERWORLD_GEOMETRY,
        )
    } else {
        ChunkWorld::new(
            42,
            generator,
            &registry,
            air,
            [0, 100, 0],
            mc_world::OVERWORLD_GEOMETRY,
        )
    };
    (world, registry)
}

fn want(positions: &[ChunkPos]) -> FxHashMap<ChunkPos, i32> {
    positions.iter().map(|pos| (*pos, 0)).collect()
}

const CENTRE: ChunkPos = ChunkPos { x: 0, z: 0 };
const EAST: ChunkPos = ChunkPos { x: 1, z: 0 };

#[test]
fn physics_slab_bottom_blocks_direct_skylight_below_it() {
    let (mut world, registry) = world(None, true);
    world.ensure_blocking(&want(&[CENTRE]));
    world.set_block(8, 101, 8, registry.states.air);
    world.fold_overlay();
    assert_eq!(world.light_at(8, 100, 8).unwrap().0, 15);
    let slab = registry
        .blocks
        .block(&mc_data::Identifier::parse("minecraft:stone_slab").unwrap())
        .unwrap()
        .default
        .0;
    world.set_block(8, 101, 8, slab);
    world.fold_overlay();
    assert!(world.light_at(8, 100, 8).unwrap().0 < 15);
    let chunk = world.chunk(CENTRE).unwrap();
    let baked = mc_world::light::compute_chunk_light(
        [[None; 3], [None, Some(chunk), None], [None; 3]],
        &registry.light,
    );
    assert!(baked.sky_at(8, 100, 8) < 15);
    world.set_block(8, 101, 8, registry.states.air);
    world.fold_overlay();
    assert_eq!(world.light_at(8, 100, 8).unwrap().0, 15);
}

#[test]
fn physics_complementary_slab_faces_block_light_and_shape_edits_relight() {
    let (mut world, registry) = world(None, false);
    world.ensure_blocking(&want(&[CENTRE]));
    let slab = registry
        .blocks
        .block(&mc_data::Identifier::parse("minecraft:stone_slab").unwrap())
        .unwrap();
    let bottom = slab.default.0;
    let mut props = registry
        .blocks
        .by_id(slab.default)
        .unwrap()
        .properties
        .clone();
    props.iter_mut().find(|(key, _)| key == "type").unwrap().1 = "top".into();
    let top = registry
        .blocks
        .by_name_and_props(&slab.id, &props)
        .unwrap()
        .0;
    for x in 2..=10 {
        for y in 99..=101 {
            for z in 7..=9 {
                world.set_block(x, y, z, registry.states.stone);
            }
        }
    }
    for x in 3..=9 {
        world.set_block(x, 100, 8, registry.states.air);
    }
    world.set_block(3, 100, 8, registry.states.torch);
    world.set_block(5, 100, 8, bottom);
    world.set_block(6, 100, 8, top);
    world.fold_overlay();
    assert_eq!(world.light_at(7, 100, 8).unwrap().1, 0);
    world.set_block(6, 100, 8, bottom);
    world.fold_overlay();
    assert!(world.light_at(7, 100, 8).unwrap().1 > 0);
    world.set_block(6, 100, 8, top);
    world.fold_overlay();
    assert_eq!(world.light_at(7, 100, 8).unwrap().1, 0);
    let chunk = world.chunk(CENTRE).unwrap();
    let baked = mc_world::light::compute_chunk_light(
        [[None; 3], [None, Some(chunk), None], [None; 3]],
        &registry.light,
    );
    assert_eq!(
        baked.block_at(7, 100, 8),
        0,
        "fresh bake uses the same faces"
    );
}

fn oak_door(registry: &CoreRegistry, facing: &str, half: &str, open: bool) -> BlockStateId {
    registry
        .blocks
        .by_name_and_props_or_default(
            &mc_data::Identifier::parse("minecraft:oak_door").unwrap(),
            &[
                ("facing".into(), facing.into()),
                ("half".into(), half.into()),
                ("open".into(), open.to_string()),
            ],
        )
        .unwrap()
}

#[test]
fn door_passes_torch_light_on_both_halves_before_and_after_use() {
    let (mut world, registry) = world(None, false);
    world.ensure_blocking(&want(&[CENTRE, EAST]));
    // A sealed two-high passage: stone blocks the only path, a door does not.
    for x in 12..=19 {
        for y in 96..=99 {
            for z in 7..=9 {
                if x == 12 || x == 19 || y == 96 || y == 99 || z != 8 {
                    world.set_block(x, y, z, registry.states.stone);
                }
            }
        }
    }
    world.set_block(13, 97, 8, registry.states.torch);
    for y in [97, 98] {
        world.set_block(15, y, 8, registry.states.stone);
    }
    world.fold_overlay();
    for y in [97, 98] {
        assert_eq!(world.light_at(16, y, 8), Some((0, 0)));
    }
    for facing in ["east", "west"] {
        for open in [false, true, false] {
            for (half, y) in [("lower", 97), ("upper", 98)] {
                let id = oak_door(&registry, facing, half, open);
                world.set_block(15, y, 8, id.0);
            }
            world.fold_overlay();
            let baked = mc_world::light::compute_chunk_light(
                [
                    [None; 3],
                    [world.chunk(CENTRE), world.chunk(EAST), None],
                    [None; 3],
                ],
                &registry.light,
            );
            for (y, door_level) in [(97, 12), (98, 11)] {
                assert_eq!(world.light_at(15, y, 8), Some((0, door_level)));
                let level = world.light_at(16, y, 8).unwrap();
                assert_eq!(level, (0, door_level - 1), "{facing} open={open} y={y}");
                assert_eq!(level.1, baked.block_at(0, y, 8));
            }
        }
    }
    world.set_block(13, 97, 8, registry.states.air);
    world.fold_overlay();
    for y in [97, 98] {
        for x in [15, 16] {
            assert_eq!(world.light_at(x, y, 8), Some((0, 0)));
        }
    }
}

#[test]
fn saved_door_light_is_repaired_on_streaming_admission_and_checkpointed() {
    let dir = tempfile::tempdir().unwrap();
    let (mut world, registry) = world(Some(dir.path().to_owned()), false);
    let source = world.chunk_source();
    let mut saved = source.generator.generate(CENTRE);
    let stone = BlockStateId(registry.states.stone);
    let air = BlockStateId(registry.states.air);
    let lantern = registry
        .blocks
        .block(&mc_data::Identifier::parse("minecraft:sea_lantern").unwrap())
        .unwrap()
        .default;
    // Reconstruct the old baked levels with a plug on the source or room
    // side of a door. The third passage has only indirect sky, not a lamp.
    for (z, plug) in [(4, 8), (8, 9), (12, 8)] {
        for x in 6..=10 {
            for y in 94..=97 {
                for side in z - 1..=z + 1 {
                    if x == 6 || x == 10 || x == plug || side != z || y == 94 || y == 97 {
                        saved.set_block(x, y, side, stone);
                    }
                }
            }
        }
        if z == 12 {
            saved.set_block(7, 97, z, air);
        } else {
            saved.set_block(7, 96, z, lantern);
        }
    }
    mc_light::bake_missing(&mut saved, &registry.light);
    for (z, facing) in [(4, "east"), (8, "west"), (12, "east")] {
        for (y, half) in [(95, "lower"), (96, "upper")] {
            saved.set_block(8, y, z, oak_door(&registry, facing, half, false));
            saved.set_block(9, y, z, air);
        }
    }
    source
        .native
        .as_ref()
        .unwrap()
        .import_chunk(source.dimension, &saved, &registry.blocks, &registry.items)
        .unwrap();
    let stored = source.load_native(CENTRE).unwrap().unwrap();
    assert_eq!(stored.section_lights, saved.section_lights);
    let old = mc_world::light::ChunkLight::from_chunk(&stored).unwrap();
    assert_eq!((old.block_at(8, 96, 4), old.block_at(8, 96, 8)), (0, 14));
    assert_eq!((old.block_at(9, 96, 8), old.sky_at(9, 96, 12)), (0, 0));

    // Blocking startup already bakes from scratch. Exercise tick admission
    // with a complete native image and no block edit or neighbour changes.
    let wanted = want(&[CENTRE]);
    assert!(world.ensure(&wanted).is_empty());
    world.wait_for_ready_for_test(CENTRE);
    assert_eq!(world.ensure(&wanted), [CENTRE]);
    assert_eq!(world.light.full_recomputes, 0);
    for (y, level) in [(95, 13), (96, 14)] {
        for z in [4, 8] {
            assert_eq!(world.light_at(8, y, z), Some((0, level)));
            assert_eq!(world.light_at(9, y, z), Some((0, level - 1)));
        }
        assert_eq!(world.light_at(8, y, 12), Some((14, 0)));
        assert_eq!(world.light_at(9, y, 12), Some((13, 0)));
    }
    assert_eq!(world.flush_dirty(&Default::default()).unwrap(), 1);
    let durable = source.load_native(CENTRE).unwrap().unwrap();
    assert_eq!(
        durable.section_lights,
        world.chunk(CENTRE).unwrap().section_lights
    );
    assert_eq!(
        durable.get_block(8, 96, 8),
        Some(oak_door(&registry, "west", "upper", false))
    );
}

#[test]
fn real_slab_and_water_at_missing_corner_match_baked_light_after_edits() {
    let (mut world, registry) = world(None, false);
    let diagonal = ChunkPos { x: 1, z: 1 };
    world.ensure_blocking(&want(&[CENTRE, diagonal]));
    let block = |name| {
        registry
            .blocks
            .block(&mc_data::Identifier::parse(name).unwrap())
            .unwrap()
            .default
            .0
    };
    let slab = block("minecraft:stone_slab");
    let water = block("minecraft:water");
    world.set_block(16, 100, 16, slab);
    world.set_block(17, 100, 16, water);
    world.fold_overlay();
    let mut lit = false;
    for state in [registry.states.torch, registry.states.air] {
        world.set_block(15, 100, 15, state);
        world.fold_overlay();
        let baked = mc_world::light::compute_chunk_light(
            [
                [world.chunk(CENTRE), None, None],
                [None, world.chunk(diagonal), None],
                [None; 3],
            ],
            &registry.light,
        );
        for x in 0..=2 {
            let actual = world.light_at(16 + i32::from(x), 100, 16).unwrap();
            assert_eq!(actual, (baked.sky_at(x, 100, 0), baked.block_at(x, 100, 0)));
        }
        let through_water = world.light_at(17, 100, 16).unwrap().1;
        if state == registry.states.torch {
            lit = through_water > 0;
        } else {
            assert!(lit && through_water == 0);
        }
    }
}

#[test]
fn torch_place_remove_relights_across_chunk_boundary_without_full_recompute() {
    let (mut world, registry) = world(None, false);
    world.ensure_blocking(&want(&[CENTRE, EAST]));
    assert_eq!(world.light_at(8, i32::MIN, 8), None);
    assert_eq!(world.light_at(8, i32::MAX, 8), None);
    assert_eq!(world.light_at(8, mc_world::MAX_Y, 8), None);
    let before = world.snapshot();
    let full = world.light.full_recomputes;
    assert!(
        full > 0,
        "blocking startup uses its full oracle before incremental tick edits"
    );
    world.set_block(15, 100, 8, registry.states.torch);
    world.fold_overlay();
    assert_eq!(world.light_at(15, 100, 8), Some((15, 14)));
    assert_eq!(world.light_at(16, 100, 8), Some((15, 13)));
    assert_eq!(world.light_at(28, 100, 8), Some((15, 1)));
    assert_eq!(world.light_at(29, 100, 8), Some((15, 0)));
    assert_eq!(
        world.light.full_recomputes, full,
        "single edits never recompute a chunk"
    );
    let old_east = before.iter().find(|entry| entry.chunk.pos == EAST).unwrap();
    assert_eq!(
        mc_world::light::ChunkLight::from_chunk(&old_east.chunk)
            .unwrap()
            .block_at(0, 100, 8),
        0,
        "snapshot stays immutable"
    );
    assert_ne!(
        world.chunk_revision(1, 0),
        old_east.revision,
        "neighbor light-only update bumps revision"
    );
    for old in before.iter() {
        let current = world.chunk(old.pos).unwrap();
        let changed_sections = old
            .chunk
            .section_lights
            .iter()
            .zip(&current.section_lights)
            .filter(|(previous, next)| previous != next)
            .count();
        assert!(
            changed_sections <= 3,
            "torch affects only its bounded vertical radius"
        );
    }
    world.set_block(15, 100, 8, registry.states.air);
    world.fold_overlay();
    for x in 2..=28 {
        assert_eq!(
            world.light_at(x, 100, 8).unwrap().1,
            0,
            "stale torch light at x={x}"
        );
    }
    assert_eq!(world.light.full_recomputes, full);
}

#[test]
fn removal_keeps_an_independent_neighbouring_emitter() {
    let (mut world, registry) = world(None, false);
    world.ensure_blocking(&want(&[CENTRE, EAST]));
    world.set_block(15, 100, 8, registry.states.torch);
    world.set_block(18, 100, 8, registry.states.torch);
    world.fold_overlay();
    world.set_block(15, 100, 8, registry.states.air);
    world.fold_overlay();
    assert_eq!(world.light_at(18, 100, 8).unwrap().1, 14);
    assert_eq!(world.light_at(15, 100, 8).unwrap().1, 11);
}

#[test]
fn sky_under_overhang_uses_sideways_light_and_reseeds_opened_column() {
    let (mut world, registry) = world(None, true);
    world.ensure_blocking(&want(&[CENTRE]));
    assert_eq!(world.light_at(8, 102, 8).unwrap().0, 15);
    let shaded = world.light_at(8, 100, 8).unwrap().0;
    assert!(
        shaded < 9 && shaded > 0,
        "overhang gets lateral sky light, got {shaded}"
    );
    assert_eq!(world.light_at(0, 100, 8).unwrap().0, 14);
    let full = world.light.full_recomputes;
    world.set_block(8, 101, 8, registry.states.air);
    world.fold_overlay();
    assert_eq!(world.light_at(8, 100, 8).unwrap().0, 15);
    assert_eq!(
        world.light_at(8, mc_world::MIN_Y, 8).unwrap().0,
        15,
        "opening skylight reseeds the full vertical column"
    );
    world.set_block(8, 101, 8, registry.states.stone);
    world.fold_overlay();
    assert_eq!(world.light_at(8, 100, 8).unwrap().0, shaded);
    assert_eq!(world.light.full_recomputes, full);
}

#[test]
fn late_neighbour_admission_recovers_boundary_light() {
    let (mut world, registry) = world(None, false);
    world.ensure_blocking(&want(&[CENTRE]));
    world.set_block(15, 100, 8, registry.states.torch);
    world.fold_overlay();
    assert_eq!(world.light_at(16, 100, 8), None);
    world.ensure_blocking(&want(&[CENTRE, EAST]));
    assert_eq!(world.light_at(16, 100, 8).unwrap().1, 13);
}

#[test]
fn player_view_shrink_publishes_eviction_light_before_any_arrival_or_edit() {
    use crate::boundary::PlayerInput;
    use crate::tick::{TickState, run_tick};
    use mc_world::light::{ChunkLight, LightWorkspace, compute_chunk_light_in};

    const LAMP: ChunkPos = ChunkPos { x: 2, z: 0 };
    struct Gallery {
        stone: BlockStateId,
        air: BlockStateId,
        lamp: BlockStateId,
        geometry: mc_world::ChunkGeometry,
    }
    impl ChunkGenerator for Gallery {
        fn generate(&self, pos: ChunkPos) -> Chunk {
            let mut chunk = Chunk::empty_with_geometry(
                pos,
                if pos == EAST || pos == LAMP {
                    self.stone
                } else {
                    self.air
                },
                mc_data::Identifier::parse("minecraft:plains").unwrap(),
                self.geometry,
            );
            if pos == LAMP {
                chunk.set_block(0, 0, 8, self.lamp);
            } else if pos == EAST {
                for x in 10..16 {
                    chunk.set_block(x, 0, 8, self.air);
                }
            }
            chunk
        }
    }

    let registry = Arc::new(CoreRegistry::load(Some(&light_root())).unwrap());
    let geometry = mc_world::ChunkGeometry::new(-16, 32).unwrap();
    let air = BlockStateId(registry.states.air);
    let generator = Gallery {
        stone: BlockStateId(registry.states.stone),
        air,
        lamp: registry
            .blocks
            .block(&mc_data::Identifier::parse("minecraft:sea_lantern").unwrap())
            .unwrap()
            .default,
        geometry,
    };
    let mut world = ChunkWorld::new(42, Arc::new(generator), &registry, air, [8, 1, 8], geometry);
    world.ensure_blocking(&want(&crate::world::chunks_in_radius(CENTRE, 2)));
    let full = world.light.full_recomputes;
    let mut state = TickState::new(registry, world, 0, 128);
    state.config_view_distance = 1;
    state.gamerules.insert("respawn_radius".into(), "0".into());
    let connection = mc_domain::ConnectionId(1);
    let (before, _, _) = run_tick(
        &mut state,
        &[PlayerInput::Join {
            connection,
            uuid: uuid::Uuid::from_u128(1),
            name: "Viewer".into(),
            permission_level: 0,
        }],
    );
    assert!(state.connections.entity_of(connection).is_some());
    assert_eq!(before.snapshot.chunks.len(), 25);
    let (gone, _, _) = run_tick(
        &mut state,
        &[PlayerInput::SetViewDistance {
            connection,
            view_distance: 0,
        }],
    );
    assert!(gone.changes.blocks.is_empty());
    assert!(gone.changes.chunks_loaded.is_empty());
    assert_eq!(gone.changes.chunks_unloaded.len(), 16);
    assert!(gone.changes.chunks_unloaded.contains(&LAMP));
    assert_eq!(gone.snapshot.chunks.len(), 9);
    assert_eq!(state.world.light_at(31, 0, 8), Some((14, 0)));
    for entry in gone.snapshot.chunks.iter() {
        let old = before
            .snapshot
            .chunks
            .iter()
            .find(|e| e.pos == entry.pos)
            .unwrap();
        assert_eq!(entry.revision != old.revision, entry.pos == EAST);
        assert_eq!(Arc::ptr_eq(&entry.chunk, &old.chunk), entry.pos != EAST);
    }
    let (quiet, _, _) = run_tick(&mut state, &[]);
    assert!(Arc::ptr_eq(&quiet.snapshot.chunks, &gone.snapshot.chunks));
    state.tickets.insert("gallery".into(), (LAMP, 0));
    let (back, _, _) = run_tick(&mut state, &[]);
    assert_eq!(back.changes.chunks_loaded, [LAMP]);
    assert_eq!(back.snapshot.chunks.len(), 10);
    // A failed resident is also absent from the oracle, even while its
    // ticket stays live. Reconciliation must not re-admit the refused chunk.
    state.world.reject_resident(LAMP, "invalid metadata".into());
    let (refused, _, _) = run_tick(&mut state, &[]);
    assert!(state.world.load_error(LAMP).is_some());
    assert!(refused.changes.chunks_loaded.is_empty());
    assert_eq!(refused.snapshot.chunks.len(), 9);
    assert_eq!(state.world.light.full_recomputes, full);

    let mut workspace = LightWorkspace::new();
    for (output, expected) in [
        (&before, (0, 14)),
        (&gone, (14, 0)),
        (&back, (0, 14)),
        (&refused, (14, 0)),
    ] {
        let columns = &output.snapshot.chunks;
        for entry in columns.iter() {
            let refs = std::array::from_fn(|z| {
                std::array::from_fn(|x| {
                    let pos = ChunkPos {
                        x: entry.pos.x + x as i32 - 1,
                        z: entry.pos.z + z as i32 - 1,
                    };
                    columns
                        .iter()
                        .find(|e| e.pos == pos)
                        .map(|e| e.chunk.as_ref())
                })
            });
            let actual = ChunkLight::from_chunk(&entry.chunk).unwrap();
            let oracle = compute_chunk_light_in(&mut workspace, refs, state.world.light.table());
            assert_eq!(actual, oracle, "tick={} pos={:?}", output.tick, entry.pos);
            if entry.pos == EAST {
                let mouth = (actual.sky_at(15, 0, 8), actual.block_at(15, 0, 8));
                let wire = mc_world::wire::encode_chunk_light(&actual, true);
                assert_eq!(mouth, expected);
                assert_eq!(wire.empty_block_y_mask[0] & 4 != 0, expected.1 == 0);
            }
        }
    }
}

#[test]
fn checkpoint_persists_both_light_channels_and_journal_replay_removes_light() {
    let dir = tempfile::tempdir().unwrap();
    let (mut first, registry) = world(Some(dir.path().to_path_buf()), true);
    first.ensure_blocking(&want(&[CENTRE, EAST]));
    first.set_block(15, 100, 8, registry.states.torch);
    first.fold_overlay();
    let expected: Vec<_> = [CENTRE, EAST]
        .into_iter()
        .map(|pos| {
            (
                pos,
                mc_world::light::ChunkLight::from_chunk(first.chunk(pos).unwrap()).unwrap(),
            )
        })
        .collect();
    assert_eq!(first.flush_dirty(&Default::default()).unwrap(), 2);
    drop(first);
    let config = crate::CoreConfig::new(dir.path().to_owned(), 42);
    let store = crate::native_checkpoint::tests::fixture_store(&config).unwrap();
    let dimension = crate::native_checkpoint::dimension_id(crate::dimensions::Dimension::Overworld);
    for (pos, light) in &expected {
        let base = store
            .resolve_base(
                dimension,
                *pos,
                &registry.blocks,
                &registry.items,
                &registry.chest_loot,
                || Ok(None),
            )
            .unwrap()
            .expect("checkpoint persists the immutable native base");
        let chunk = store
            .compose(
                dimension,
                &base,
                &registry.blocks,
                &registry.items,
                &registry.chest_loot,
            )
            .unwrap();
        assert_eq!(
            mc_world::light::ChunkLight::from_chunk(&chunk).as_ref(),
            Some(light),
            "actual native storage retains sky+block arrays"
        );
    }
    drop(store);
    let mut writer = crate::journal::JournalWriter::open_test(dir.path(), 1).unwrap();
    writer
        .append(
            1,
            1,
            &[crate::journal::JournalEntry::Block {
                pos: [15, 100, 8],
                state: registry.states.air,
            }],
        )
        .unwrap();
    let batches =
        crate::journal::read_complete_batches_after_test(&dir.path().join("journal"), 0).unwrap();
    let replay = crate::journal::replay_batches(Default::default(), &batches);
    let (mut reopened, _) = world(Some(dir.path().to_path_buf()), true);
    for ((x, y, z), state) in replay.blocks {
        reopened.set_block(x, y, z, state);
    }
    reopened.ensure_blocking(&want(&[CENTRE, EAST]));
    let full = reopened.light.full_recomputes;
    reopened.fold_overlay();
    assert_eq!(reopened.light_at(15, 100, 8).unwrap().1, 0);
    assert_eq!(reopened.light_at(16, 100, 8).unwrap().1, 0);
    assert!(
        reopened.light_at(8, 100, 8).unwrap().0 < 9,
        "persisted roof still shades sky"
    );
    assert_eq!(
        reopened.light.full_recomputes, full,
        "replayed edits use incremental lighting too"
    );
}

#[test]
fn sky_darkening_is_time_and_weather_dependent_but_does_not_change_block_light() {
    assert_eq!(mc_light::sky_darken(6_000, 0.0, 0.0), 0);
    assert_eq!(mc_light::sky_darken(18_000, 0.0, 0.0), 11);
    assert_eq!(mc_light::sky_darken(13_000, 0.0, 0.0), 6);
    assert_eq!(mc_light::sky_darken(13_670, 0.0, 0.0), 11);
    assert_eq!(mc_light::sky_darken(23_000, 0.0, 0.0), 6);
    assert!(mc_light::sky_darken(6_000, 1.0, 1.0) > mc_light::sky_darken(6_000, 1.0, 0.0));
    let (mut world, registry) = world(None, false);
    world.ensure_blocking(&want(&[CENTRE]));
    world.set_block(8, 100, 8, registry.states.torch);
    world.fold_overlay();
    let mut state = crate::tick::TickState::new(registry, world, 0, 64);
    state.day_time = 18_000;
    assert_eq!(state.brightness(8, 100, 8), 14);
    assert_eq!(state.brightness(0, 100, 0), 4);
    assert_eq!(
        state.world.light_at(0, 100, 0).unwrap().0,
        15,
        "night never changes baked skylight"
    );
}

#[test]
fn worker_preserves_complete_arrays_and_bakes_omitted_layers() {
    let registry = CoreRegistry::load(Some(&light_root())).unwrap();
    let mut chunk = Chunk::empty(
        CENTRE,
        BlockStateId(registry.states.air),
        mc_data::Identifier::parse("minecraft:plains").unwrap(),
    );
    chunk.set_block(8, 0, 8, BlockStateId(registry.states.stone));
    chunk.set_baked_light(&mc_world::light::ChunkLight::filled(15, 15));
    mc_light::bake_missing(&mut chunk, &registry.light);
    assert_eq!(
        mc_world::light::ChunkLight::from_chunk(&chunk).unwrap(),
        mc_world::light::ChunkLight::filled(15, 15),
        "complete producer arrays are not rebaked"
    );
    chunk.section_lights[0].sky = None;
    mc_light::bake_missing(&mut chunk, &registry.light);
    let actual = mc_world::light::ChunkLight::from_chunk(&chunk).unwrap();
    let expected = mc_world::light::compute_chunk_light(
        [[None; 3], [None, Some(&chunk), None], [None; 3]],
        &registry.light,
    );
    assert_eq!(actual, expected);
    assert_eq!(actual.block_at(8, -1, 8), 0);
    assert_eq!(actual.sky_at(8, -1, 8), 14);
}
