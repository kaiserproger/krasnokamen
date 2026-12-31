use std::sync::Arc;

use mc_world::{BlockStateId, Chunk, ChunkPos};
use rustc_hash::FxHashMap;

const CENTRE: ChunkPos = ChunkPos { x: 0, z: 0 };
const EAST: ChunkPos = ChunkPos { x: 1, z: 0 };

fn admission_engine() -> super::LightEngine {
    super::LightEngine {
        table: Arc::new(mc_data::block_light::BlockLightTable::from_arrays(
            "admission-test",
            vec![0, 0, 0, 15, 0],
            vec![0, 15, 0, 0, 1],
            vec![true, false, true, true, false],
        )),
        cache: mc_world::light::LightCache::new(),
        workspace: mc_world::light::LightWorkspace::new(),
        admission_queue: Default::default(),
        admission_removal: Default::default(),
        admission_queued: Vec::new(),
        dirty_seams: Default::default(),
        admission_seed_cells: 0,
        admission_seed_face_checks: 0,
        full_recomputes: 0,
    }
}

fn admission_chunk(engine: &mut super::LightEngine, mut chunk: Chunk) -> Arc<Chunk> {
    let light = mc_world::light::compute_chunk_light_in(
        &mut engine.workspace,
        [[None; 3], [None, Some(&chunk), None], [None; 3]],
        &engine.table,
    );
    chunk.set_baked_light(&light);
    Arc::new(chunk)
}

fn admission_air(pos: ChunkPos, geometry: mc_world::ChunkGeometry, state: u32) -> Chunk {
    Chunk::empty_with_geometry(
        pos,
        BlockStateId(state),
        mc_data::Identifier::parse("minecraft:plains").unwrap(),
        geometry,
    )
}

fn assert_admission_matches_oracle(
    engine: &mut super::LightEngine,
    chunks: &mut FxHashMap<ChunkPos, Arc<Chunk>>,
    loaded: &[ChunkPos],
) {
    let mut targets: Vec<_> = chunks
        .keys()
        .copied()
        .filter(|pos| {
            loaded
                .iter()
                .any(|centre| (pos.x - centre.x).abs() <= 1 && (pos.z - centre.z).abs() <= 1)
        })
        .collect();
    targets.sort_unstable_by_key(|pos| (pos.x, pos.z));
    let untouched: Vec<_> = chunks
        .keys()
        .filter(|pos| !targets.contains(pos))
        .map(|pos| (*pos, engine.cache.get(*pos).cloned()))
        .collect();
    let updates = engine.admit(chunks, loaded);
    assert_eq!(
        updates.iter().map(|(pos, _)| *pos).collect::<Vec<_>>(),
        targets
    );
    for (pos, actual) in updates {
        let expected = mc_world::light::compute_chunk_light_in(
            &mut engine.workspace,
            super::neighbours(chunks, pos),
            &engine.table,
        );
        assert_eq!(
            actual, expected,
            "admission disagrees with the full oracle at {pos:?}"
        );
        assert_eq!(engine.cache.get(pos), Some(&actual));
        Arc::make_mut(chunks.get_mut(&pos).unwrap()).set_baked_light(&actual);
    }
    for (pos, previous) in untouched {
        assert_eq!(
            engine.cache.get(pos),
            previous.as_ref(),
            "halo cache changed at {pos:?}"
        );
    }
    assert_eq!(
        engine.full_recomputes, 0,
        "complete worker arrays must not be rebaked on tick"
    );
}

#[path = "removal_tests.rs"]
mod removal_tests;

// Post-removal channels on a sealed, three-cell horizontal tunnel. These
// values can coexist across a newly opened seam before additions settle.
fn refill_tunnel(levels: [(u8, u8); 3], sources: &[usize]) -> [(u8, u8); 3] {
    let geometry = mc_world::ChunkGeometry::new(0, 16).unwrap();
    let mut chunk = admission_air(CENTRE, geometry, 1);
    let mut light = mc_world::light::ChunkLight::filled_for_geometry(0, 0, geometry);
    let x = |i: usize| 6 + i;
    for (i, (sky, block)) in levels.into_iter().enumerate() {
        chunk.set_block(x(i) as u8, 7, 8, BlockStateId(0));
        light.sky.set(x(i), 7, 8, sky);
        light.block.set(x(i), 7, 8, block);
    }
    let mut slots = [super::AdmissionSlot {
        chunk: Some(&chunk),
        light: std::borrow::Cow::Owned(light),
        clears: Default::default(),
        seed: false,
        exposed: 0,
        outside_sky: 15,
        adjacent: [None; 4],
    }];
    let layout = super::AdmissionLayout::new(16);
    let mut queued = vec![0; layout.base(1) / 8];
    let mut queue = std::collections::VecDeque::new();
    for &i in sources {
        super::refill::enqueue_seed(&mut queue, &mut queued, 7 * 256 + 8 * 16 + x(i));
    }
    super::refill::run(
        &mut queue,
        &mut queued,
        &mut slots,
        layout,
        &admission_engine().table,
        false,
    );
    std::array::from_fn(|i| {
        let light = &slots[0].light;
        (light.sky.get(x(i), 7, 8), light.block.get(x(i), 7, 8))
    })
}

#[test]
fn refill_returns_a_later_increase_to_the_original_donor() {
    // Left queues centre at 3. Right raises that pending entry to 14.
    assert_eq!(
        refill_tunnel([(4, 2), (0, 0), (15, 0)], &[0, 2]),
        [(13, 2), (14, 1), (15, 0)]
    );
}

#[test]
fn refill_returns_the_unread_opposite_channel_across_the_incoming_face() {
    // The original block transfer does not even read the receiving sky.
    assert_eq!(
        refill_tunnel([(0, 15), (13, 0), (0, 0)], &[0]),
        [(12, 15), (13, 14), (12, 13)]
    );
}

#[test]
#[should_panic(expected = "lighting neighbourhood chunks must share skylight policy")]
fn admission_rejects_mixed_sky_at_identical_height() {
    let geometry = mc_world::ChunkGeometry::new(0, 256).unwrap();
    let mut engine = admission_engine();
    let mut dark = admission_air(CENTRE, geometry, 0);
    dark.has_skylight = false;
    let mut chunks = FxHashMap::default();
    chunks.insert(CENTRE, admission_chunk(&mut engine, dark));
    chunks.insert(
        EAST,
        admission_chunk(&mut engine, admission_air(EAST, geometry, 0)),
    );
    let _ = engine.admit(&chunks, &[CENTRE]);
}

#[test]
fn admission_bounds_skip_faces_for_intrinsic_sky_without_block_support() {
    let geometry = mc_world::ChunkGeometry::new(0, 16).unwrap();
    let mut engine = admission_engine();
    let mut chunk = admission_air(CENTRE, geometry, 0);
    chunk.set_block(8, 8, 8, BlockStateId(3));
    let mut chunks = FxHashMap::default();
    chunks.insert(CENTRE, admission_chunk(&mut engine, chunk));
    assert_admission_matches_oracle(&mut engine, &mut chunks, &[CENTRE]);
    eprintln!(
        "admission seed operations: face_checks={} seeds={}",
        engine.admission_seed_face_checks, engine.admission_seed_cells,
    );
    assert!(
        engine.admission_seed_cells > 0,
        "emitter seams must reconcile"
    );
    assert!(
        engine.admission_seed_face_checks < engine.admission_seed_cells * 3,
        "{} face checks for {} seeds: inert direct-sky cells need no material reads",
        engine.admission_seed_face_checks,
        engine.admission_seed_cells,
    );
}

#[test]
fn admission_reconciles_sky_decreases_and_emitters_through_missing_corner_air() {
    let geometry = mc_world::ChunkGeometry::new(-32, 64).unwrap();
    let centre = ChunkPos { x: -3, z: -2 };
    let east = ChunkPos { x: -2, z: -2 };
    let diagonal = ChunkPos { x: -2, z: -1 };
    let north = ChunkPos { x: -3, z: -3 };
    let mut engine = admission_engine();
    let mut roof = admission_air(centre, geometry, 0);
    for x in 0..16 {
        for z in 0..16 {
            roof.set_block(x, -2, z, BlockStateId(1));
        }
    }
    let mut chunks = FxHashMap::default();
    chunks.insert(centre, admission_chunk(&mut engine, roof));
    assert_admission_matches_oracle(&mut engine, &mut chunks, &[centre]);
    let before = engine.cache.get(centre).unwrap().sky_at(15, -4, 8);
    assert_eq!(before, 14, "missing air supplies side light under the roof");

    chunks.insert(
        east,
        admission_chunk(&mut engine, admission_air(east, geometry, 1)),
    );
    assert_admission_matches_oracle(&mut engine, &mut chunks, &[east]);
    assert!(engine.cache.get(centre).unwrap().sky_at(15, -4, 8) < before);

    let mut emitter = admission_air(diagonal, geometry, 0);
    emitter.set_block(0, -4, 0, BlockStateId(3));
    chunks.insert(diagonal, admission_chunk(&mut engine, emitter));
    assert_admission_matches_oracle(&mut engine, &mut chunks, &[diagonal]);
    assert_eq!(
        engine.cache.get(centre).unwrap().block_at(15, -4, 15),
        13,
        "the absent south chunk must transmit light around the opaque east chunk"
    );

    chunks.remove(&diagonal);
    engine.remove(diagonal);
    assert!(!engine.dirty_seams.is_empty());
    assert!(engine.dirty_seams.len() <= engine.cache.len());
    chunks.insert(
        north,
        admission_chunk(&mut engine, admission_air(north, geometry, 0)),
    );
    assert_admission_matches_oracle(&mut engine, &mut chunks, &[north]);
    assert_eq!(engine.cache.get(centre).unwrap().block_at(15, -4, 15), 0);
    assert!(
        engine.dirty_seams.is_empty(),
        "installed targets consume eviction markers"
    );
}

#[test]
fn admission_last_light_step_keeps_the_other_channel_across_a_reopened_seam() {
    // A 28-cell tunnel: sky and block sources are each 13 steps from
    // their near end of the seam. Level 2 must cross, level 1 must not.
    let geometry = mc_world::ChunkGeometry::new(-16, 32).unwrap();
    for (sky, lamp, sky_edge, lamp_edge) in [(CENTRE, EAST, 15u8, 0u8), (EAST, CENTRE, 0, 15)] {
        let mut engine = admission_engine();
        let mut shaft = admission_air(sky, geometry, 1);
        let mut gallery = admission_air(lamp, geometry, 1);
        for distance in 0..=13 {
            shaft.set_block(sky_edge.abs_diff(distance), -1, 8, BlockStateId(0));
            gallery.set_block(lamp_edge.abs_diff(distance), -1, 8, BlockStateId(0));
        }
        for y in 0..16 {
            shaft.set_block(sky_edge.abs_diff(13), y, 8, BlockStateId(0));
        }
        gallery.set_block(lamp_edge.abs_diff(13), -1, 8, BlockStateId(3));
        let mut chunks = FxHashMap::default();
        chunks.insert(sky, admission_chunk(&mut engine, shaft));
        chunks.insert(lamp, admission_chunk(&mut engine, gallery));
        assert_admission_matches_oracle(&mut engine, &mut chunks, &[sky, lamp]);
        let levels = |engine: &super::LightEngine, pos, x| {
            let light = engine.cache.get(pos).unwrap();
            (light.sky_at(x, -1, 8), light.block_at(x, -1, 8))
        };
        for (pos, edge, expected) in [(sky, sky_edge, (2, 1)), (lamp, lamp_edge, (1, 2))] {
            assert_eq!(levels(&engine, pos, edge), expected);
            let saved = chunks.remove(&pos).unwrap();
            engine.remove(pos);
            let wall = admission_air(pos, geometry, 1);
            chunks.insert(pos, admission_chunk(&mut engine, wall));
            assert_admission_matches_oracle(&mut engine, &mut chunks, &[pos]);
            assert_eq!(levels(&engine, pos, edge), (0, 0));
            if pos == sky {
                assert_eq!(levels(&engine, lamp, lamp_edge), (0, 2));
            } else {
                assert_eq!(levels(&engine, sky, sky_edge), (2, 0));
            }
            engine.remove(pos);
            chunks.insert(pos, saved);
            assert_admission_matches_oracle(&mut engine, &mut chunks, &[pos]);
            assert_eq!(levels(&engine, sky, sky_edge), (2, 1));
            assert_eq!(levels(&engine, lamp, lamp_edge), (1, 2));
        }
    }
}

#[test]
fn admission_crosses_two_missing_chunks_and_reopens_after_eviction() {
    missing_path(true);
}

#[test]
fn admission_no_sky_crosses_two_missing_chunks_and_reopens_after_eviction() {
    missing_path(false);
}

fn missing_path(skylight: bool) {
    let geometry = mc_world::ChunkGeometry::new(-16, 32).unwrap();
    let solid = |pos| {
        let mut chunk = admission_air(pos, geometry, 1);
        chunk.has_skylight = skylight;
        chunk
    };
    let mut engine = admission_engine();
    let mut chunks = FxHashMap::default();
    let mut source = solid(CENTRE);
    source.set_block(12, -2, 15, BlockStateId(3));
    let mut receiver = solid(EAST);
    receiver.set_block(5, 1, 15, BlockStateId(0));
    chunks.insert(CENTRE, admission_chunk(&mut engine, source));
    chunks.insert(EAST, admission_chunk(&mut engine, receiver));

    // The only route is out through the south face, nine across the
    // two missing chunks, three up and back in. One level survives.
    let south_east = ChunkPos { x: 1, z: 1 };
    for (blocked, expected) in [(false, 1), (true, 0), (false, 1)] {
        if blocked {
            chunks.insert(south_east, admission_chunk(&mut engine, solid(south_east)));
        } else if chunks.remove(&south_east).is_some() {
            engine.remove(south_east);
        }
        assert_admission_matches_oracle(&mut engine, &mut chunks, &[EAST]);
        let light = engine.cache.get(EAST).unwrap();
        assert_eq!(light.block_at(5, 1, 15), expected);
        assert_eq!(
            light.sky_at(5, 1, 15),
            if skylight && !blocked { 14 } else { 0 }
        );
    }
}

#[test]
fn admission_asymmetric_roofs_holes_and_attenuation_match_oracle_in_any_batch_order() {
    for geometry in [
        mc_world::ChunkGeometry::new(-64, 96).unwrap(),
        mc_world::ChunkGeometry::new(0, 32).unwrap(),
        mc_world::ChunkGeometry::new(-32, 64).unwrap(),
    ] {
        let mut forward = admission_engine();
        let mut chunks = FxHashMap::default();
        let mut loaded = Vec::new();
        for dz in -1..=1 {
            for dx in -1..=1 {
                let pos = ChunkPos {
                    x: -4 + dx,
                    z: 7 + dz,
                };
                let roof_y = geometry.min_y() + geometry.height() / 2 + dx + dz;
                let mut chunk = admission_air(pos, geometry, 0);
                for x in 0..16 {
                    for z in 0..16 {
                        if (x, z) != ((4 + dx) as u8, (7 + dz) as u8) {
                            chunk.set_block(x, roof_y, z, BlockStateId(1));
                        }
                    }
                }
                chunk.set_block(7, roof_y - 1, 7, BlockStateId(4));
                chunk.set_block(7, roof_y - 2, 7, BlockStateId(4));
                if (dx + dz) % 2 == 0 {
                    chunk.set_block(15, roof_y - 4, 15, BlockStateId(3));
                }
                chunks.insert(pos, admission_chunk(&mut forward, chunk));
                loaded.push(pos);
            }
        }
        let mut backwards = admission_engine();
        let mut reversed_chunks = chunks.clone();
        assert_admission_matches_oracle(&mut forward, &mut chunks, &loaded);
        loaded.reverse();
        assert_admission_matches_oracle(&mut backwards, &mut reversed_chunks, &loaded);
        for pos in loaded {
            assert_eq!(forward.cache.get(pos), backwards.cache.get(pos));
        }
    }
}

#[test]
fn admission_halo_reconciliation_does_not_publish_or_cache_wider_changes() {
    let geometry = mc_world::ChunkGeometry::new(-16, 32).unwrap();
    let mut engine = admission_engine();
    let mut chunks = FxHashMap::default();
    let mut loaded = Vec::new();
    for x in 0..=4 {
        let pos = ChunkPos { x, z: 0 };
        let mut chunk = admission_air(pos, geometry, 0);
        chunk.set_block(15, 0, 8, BlockStateId(3));
        chunks.insert(pos, admission_chunk(&mut engine, chunk));
        loaded.push(pos);
    }
    assert_admission_matches_oracle(&mut engine, &mut chunks, &loaded);
    let snapshots = chunks.clone();
    let pos = ChunkPos { x: -1, z: 0 };
    chunks.insert(
        pos,
        admission_chunk(&mut engine, admission_air(pos, geometry, 1)),
    );
    assert_admission_matches_oracle(&mut engine, &mut chunks, &[pos]);
    for x in 1..=4 {
        let pos = ChunkPos { x, z: 0 };
        assert!(Arc::ptr_eq(&chunks[&pos], &snapshots[&pos]));
    }
}

#[test]
fn admission_seeds_only_new_seams_in_a_cached_resident_halo() {
    let geometry = mc_world::ChunkGeometry::new(-16, 32).unwrap();
    let mut engine = admission_engine();
    let mut chunks = FxHashMap::default();
    let mut resident = Vec::new();
    let roofed = |pos| {
        let mut chunk = admission_air(pos, geometry, 0);
        for x in 0..16 {
            for z in 0..16 {
                chunk.set_block(x, 0, z, BlockStateId(1));
            }
        }
        chunk
    };
    for z in -2..=2 {
        for x in -2..=2 {
            let pos = ChunkPos { x, z };
            if pos == CENTRE {
                continue;
            }
            chunks.insert(pos, admission_chunk(&mut engine, roofed(pos)));
            resident.push(pos);
        }
    }
    assert_admission_matches_oracle(&mut engine, &mut chunks, &resident);
    chunks.insert(CENTRE, admission_chunk(&mut engine, roofed(CENTRE)));
    assert_admission_matches_oracle(&mut engine, &mut chunks, &[CENTRE]);
    assert!(
        engine.admission_seed_cells <= geometry.height() as usize * 128,
        "one admission must not seed every cached target/halo face: {} cells",
        engine.admission_seed_cells,
    );
}

#[test]
fn eviction_brighter_sky_crosses_a_previously_shaded_strip() {
    let geometry = mc_world::ChunkGeometry::new(0, 16).unwrap();
    let mut engine = admission_engine();
    let mut chunks = FxHashMap::default();
    for pos in [CENTRE, EAST] {
        let mut chunk = admission_air(pos, geometry, 0);
        for z in 0..16 {
            for x in 0..16 {
                chunk.set_block(x, 8, z, BlockStateId(1));
            }
        }
        chunks.insert(pos, admission_chunk(&mut engine, chunk));
    }
    assert_admission_matches_oracle(&mut engine, &mut chunks, &[CENTRE, EAST]);
    let joined = engine.cache.get(CENTRE).unwrap().clone();
    assert_eq!(joined.sky_at(14, 4, 8), 7);

    // The first interior strip still has weak light from the south.
    // Reopening the east side must brighten cells *behind* that strip too.
    let east = chunks.remove(&EAST).unwrap();
    engine.remove(EAST);
    let updates = engine.admit(&chunks, &[]);
    let [(pos, reopened)] = updates.as_slice() else {
        panic!("eviction must publish the surviving column");
    };
    assert_eq!(*pos, CENTRE);
    assert_eq!(reopened.sky_at(13, 4, 8), 12);
    let expected = mc_world::light::compute_chunk_light_in(
        &mut engine.workspace,
        super::neighbours(&chunks, CENTRE),
        &engine.table,
    );
    assert_eq!(reopened, &expected);
    Arc::make_mut(chunks.get_mut(&CENTRE).unwrap()).set_baked_light(reopened);
    chunks.insert(EAST, east);
    assert_admission_matches_oracle(&mut engine, &mut chunks, &[EAST]);
    assert_eq!(engine.cache.get(CENTRE).unwrap(), &joined);
}

#[test]
fn eviction_seeds_only_exposed_faces_not_the_retained_ridge() {
    let geometry = mc_world::ChunkGeometry::new(-16, 32).unwrap();
    let mut engine = admission_engine();
    let mut chunks = FxHashMap::default();
    let mut loaded = Vec::new();
    for x in -1..=1 {
        for z in -1..=1 {
            let pos = ChunkPos { x, z };
            let mut chunk = admission_air(pos, geometry, 1);
            // The underground galleries on retained real/real seams have
            // lateral sky gradients. The east wall is solid on both sides.
            if x <= 0 {
                for x in 0..16 {
                    for z in 0..16 {
                        if pos.x < 0 || x < 15 {
                            chunk.set_block(x, -2, z, BlockStateId(0));
                        }
                    }
                }
            }
            chunks.insert(pos, admission_chunk(&mut engine, chunk));
            loaded.push(pos);
        }
    }
    assert_admission_matches_oracle(&mut engine, &mut chunks, &loaded);
    for z in -1..=1 {
        let pos = ChunkPos { x: 1, z };
        chunks.remove(&pos);
        engine.remove(pos);
    }
    let updates = engine.admit(&chunks, &[]);
    assert!(updates.is_empty());
    assert_eq!(engine.cache.len(), 6);
    assert!(engine.dirty_seams.is_empty());
    assert_eq!(engine.full_recomputes, 0);
    assert_eq!(engine.admission_seed_cells, 0);
}

#[test]
fn admission_also_seeds_uncached_real_context_seams() {
    let geometry = mc_world::ChunkGeometry::new(-16, 32).unwrap();
    let diagonal = ChunkPos { x: 1, z: 1 };
    let mut engine = admission_engine();
    let mut chunks = FxHashMap::default();
    for pos in [CENTRE, EAST, diagonal] {
        let mut chunk = admission_air(pos, geometry, 0);
        if pos == EAST {
            // This source is too far from CENTRE's seam to start a correction
            // there, but must illuminate the other uncached resident.
            chunk.set_block(15, 0, 15, BlockStateId(3));
        }
        chunks.insert(pos, admission_chunk(&mut engine, chunk));
    }
    assert_admission_matches_oracle(&mut engine, &mut chunks, &[CENTRE]);
    assert_eq!(engine.cache.get(diagonal).unwrap().block_at(15, 0, 0), 14);
}

#[test]
fn admission_uniform_bulk_allocates_no_queue_scratch() {
    let geometry = mc_world::ChunkGeometry::new(-32, 64).unwrap();
    for state in [0, 1] {
        let mut engine = admission_engine();
        let mut chunks = FxHashMap::default();
        let mut loaded = Vec::new();
        for z in -2..=2 {
            for x in -2..=2 {
                let pos = ChunkPos { x, z };
                chunks.insert(
                    pos,
                    admission_chunk(&mut engine, admission_air(pos, geometry, state)),
                );
                loaded.push(pos);
            }
        }
        assert_admission_matches_oracle(&mut engine, &mut chunks, &loaded);
        assert_eq!(engine.admission_seed_cells, 0, "uniform state {state}");
        assert_eq!(
            engine.admission_queue.capacity(),
            0,
            "uniform state {state}"
        );
        assert_eq!(
            engine.admission_queued.capacity(),
            0,
            "uniform state {state}"
        );
    }
}

#[test]
fn admission_matching_mixed_section_seams_need_no_cell_queue() {
    let geometry = mc_world::ChunkGeometry::new(-16, 32).unwrap();
    let mut engine = admission_engine();
    let mut chunks = FxHashMap::default();
    for z in -2..=2 {
        for x in -2..=2 {
            let pos = ChunkPos { x, z };
            let mut chunk = admission_air(pos, geometry, 0);
            for y in -16..-8 {
                for z in 0..16 {
                    for x in 0..16 {
                        chunk.set_block(x, y, z, BlockStateId(1));
                    }
                }
            }
            let chunk = admission_chunk(&mut engine, chunk);
            if pos != CENTRE {
                engine.cache.insert(
                    pos,
                    mc_world::light::ChunkLight::from_chunk(&chunk).unwrap(),
                );
            }
            chunks.insert(pos, chunk);
        }
    }
    assert_admission_matches_oracle(&mut engine, &mut chunks, &[CENTRE]);
    assert_eq!(engine.admission_seed_cells, 0);
    assert_eq!(engine.admission_queue.capacity(), 0);
    assert_eq!(engine.admission_queued.capacity(), 0);
}

#[test]
fn admission_cached_bulk_repairs_mixed_emitter_and_opaque_boundary_decreases() {
    let geometry = mc_world::ChunkGeometry::new(-32, 64).unwrap();
    let roofed = |pos| {
        let mut chunk = admission_air(pos, geometry, 0);
        for x in 0..16 {
            for z in 0..16 {
                chunk.set_block(x, 0, z, BlockStateId(1));
            }
        }
        chunk
    };
    let mut engine = admission_engine();
    let mut chunks = FxHashMap::default();
    let mut loaded = Vec::new();
    for z in -1..=1 {
        for x in -1..=1 {
            let pos = ChunkPos { x, z };
            let mut chunk = if pos == EAST {
                admission_air(pos, geometry, 0)
            } else {
                roofed(pos)
            };
            if pos == CENTRE {
                chunk.set_block(15, -2, 15, BlockStateId(3));
            }
            chunks.insert(pos, admission_chunk(&mut engine, chunk));
            loaded.push(pos);
        }
    }
    assert_admission_matches_oracle(&mut engine, &mut chunks, &loaded);
    let previous_sky = engine.cache.get(CENTRE).unwrap().sky_at(15, -2, 8);
    let diagonal = ChunkPos { x: 1, z: 1 };
    assert_eq!(previous_sky, 14);
    assert_eq!(engine.cache.get(diagonal).unwrap().block_at(0, -2, 0), 13);

    // Recent chunks retain their authoritative derived arrays when evicted.
    // Return those old arrays alongside a changed emitter/opaque neighbour.
    let mut recent = std::mem::take(&mut chunks);
    for pos in &loaded {
        engine.remove(*pos);
    }
    assert!(engine.cache.is_empty());
    assert!(engine.dirty_seams.is_empty());
    recent.insert(CENTRE, admission_chunk(&mut engine, roofed(CENTRE)));
    recent.insert(
        EAST,
        admission_chunk(&mut engine, admission_air(EAST, geometry, 1)),
    );
    chunks = recent;
    loaded.reverse();
    assert_admission_matches_oracle(&mut engine, &mut chunks, &loaded);
    assert!(
        engine.admission_seed_cells > 0,
        "mixed seams still require reconciliation"
    );
    assert!(engine.cache.get(CENTRE).unwrap().sky_at(15, -2, 8) < previous_sky);
    assert_eq!(engine.cache.get(diagonal).unwrap().block_at(0, -2, 0), 0);
}

// A previously sealed water cell is exposed to sky on Z only. The east
// neighbour blocks the other path at the shared corner. Populate every
// code before the edit so the section retains old, unused palette slots.
fn exposed_water_corner(bits: u8, count: usize, water: usize, z: u8) {
    use mc_world::{ChunkSection, PackedBitArray, SECTION_VOLUME};

    let geometry = mc_world::ChunkGeometry::new(0, 32).unwrap();
    let mut opacity = vec![15; 16];
    opacity[0] = 0;
    opacity[4] = 1;
    let mut sky = vec![false; 16];
    sky[0] = true;
    let mut engine = crate::LightEngine::new(Arc::new(
        mc_data::block_light::BlockLightTable::from_arrays("water", vec![0; 16], opacity, sky),
    ));
    let mut palette: Vec<_> = (0..count as u32).map(BlockStateId).collect();
    palette.swap(4, water);
    let entries = 64 / usize::from(bits);
    let mut codes = PackedBitArray::from_words(
        bits,
        SECTION_VOLUME,
        vec![u64::MAX; SECTION_VOLUME.div_ceil(entries)],
    );
    for i in 0..SECTION_VOLUME {
        codes.set(i, if i < count { i as u32 } else { 1 });
    }
    let mut section = ChunkSection::from_indirect(palette, codes, BlockStateId(0));
    for x in 0..count {
        section.set(x as u8, 0, 0, BlockStateId(1));
    }
    section.set(15, 15, z, BlockStateId(4));
    let mut chamber = admission_air(CENTRE, geometry, 1);
    chamber.sections[0] = section;
    chamber.set_baked_light(&mc_world::light::ChunkLight::filled_for_geometry(
        0, 0, geometry,
    ));
    let mut chunks = FxHashMap::default();
    chunks.insert(CENTRE, Arc::new(chamber));
    chunks.insert(
        EAST,
        admission_chunk(&mut engine, admission_air(EAST, geometry, 1)),
    );
    let offers = engine.admit(&chunks, &[CENTRE]);
    let light = offers.iter().find(|(p, _)| *p == CENTRE).unwrap();
    assert_eq!(light.1.sky_at(15, 15, z), 14);
    assert_eq!(light.1.sky_at(14, 15, z), 0);
}

#[test]
fn admission_z_strip_does_not_join_padding_to_the_last_water_cell() {
    // Cell 4095 is the first entry of the final three-bit word. OR-ing
    // the preceding pad bit into code zero would change water to stone.
    exposed_water_corner(3, 5, 0, 15);
}

#[test]
fn admission_z_strip_checks_late_nonopaque_codes_after_unused_slots() {
    exposed_water_corner(4, 16, 15, 0);
}

#[test]
fn admission_alternating_sky_reaches_sealed_mouths_on_each_face() {
    let geometry = mc_world::ChunkGeometry::new(0, 16).unwrap();
    let mut engine = admission_engine();
    let mut chunks = FxHashMap::default();
    let mut chamber = admission_air(CENTRE, geometry, 1);
    let mouths = [(0, 8), (15, 8), (5, 0), (6, 15)];
    for (x, z) in mouths {
        chamber.set_block(x, 7, z, BlockStateId(0));
    }
    // Previously enclosed by stone, so the mouths have no intrinsic sky.
    chamber.set_baked_light(&mc_world::light::ChunkLight::filled_for_geometry(
        0, 0, geometry,
    ));
    chunks.insert(CENTRE, Arc::new(chamber));
    for (x, z, parity) in [(-1, 0, 1), (1, 0, 0), (0, -1, 1), (0, 1, 0)] {
        let pos = ChunkPos { x, z };
        let mut striped = admission_air(pos, geometry, 1);
        for y in 0..16 {
            for z in 0..16 {
                for x in (parity..16).step_by(2) {
                    striped.set_block(x, y, z, BlockStateId(0));
                }
            }
        }
        let mut striped = admission_chunk(&mut engine, striped);
        // Each byte repeats, but adjacent X lanes have different levels.
        let packed = mc_world::LightSection::uniform(if parity == 0 { 0x0f } else { 0xf0 });
        let layer = &mut Arc::make_mut(&mut striped).section_lights[0].sky;
        assert_eq!(layer.as_ref(), Some(&packed));
        *layer = Some(packed);
        engine.cache.insert(
            pos,
            mc_world::light::ChunkLight::from_chunk(&striped).unwrap(),
        );
        chunks.insert(pos, striped);
    }
    assert_admission_matches_oracle(&mut engine, &mut chunks, &[CENTRE]);
    let light = engine.cache.get(CENTRE).unwrap();
    for (x, z) in mouths {
        assert_eq!(light.sky_at(x, 7, z), 14);
    }
}

#[test]
fn admission_receives_a_skyless_emitter_from_the_other_side_of_each_axis() {
    let geometry = mc_world::ChunkGeometry::new(0, 16).unwrap();
    let mut engine = admission_engine();
    let mut chunks = FxHashMap::default();
    let south = ChunkPos { x: 0, z: 1 };
    let mut chamber = admission_air(CENTRE, geometry, 1);
    chamber.has_skylight = false;
    chamber.set_block(15, 7, 8, BlockStateId(0));
    chamber.set_block(5, 7, 15, BlockStateId(0));
    chunks.insert(CENTRE, admission_chunk(&mut engine, chamber));
    for (pos, x, z) in [(EAST, 0, 8), (south, 5, 0)] {
        let mut source = admission_air(pos, geometry, 1);
        source.has_skylight = false;
        source.set_block(x, 7, z, BlockStateId(3));
        chunks.insert(pos, admission_chunk(&mut engine, source));
    }
    assert_admission_matches_oracle(&mut engine, &mut chunks, &[south, EAST, CENTRE]);
    let light = engine.cache.get(CENTRE).unwrap();
    assert_eq!(light.block_at(15, 7, 8), 14);
    assert_eq!(light.block_at(5, 7, 15), 14);
}

#[test]
fn admission_cached_dark_nonopaque_sections_relight_beside_missing_air() {
    let geometry = mc_world::ChunkGeometry::new(-16, 32).unwrap();
    let mut engine = admission_engine();
    let mut chunks = FxHashMap::default();
    let mut loaded = Vec::new();
    for z in -1..=1 {
        for x in -1..=1 {
            let pos = ChunkPos { x, z };
            chunks.insert(
                pos,
                admission_chunk(&mut engine, admission_air(pos, geometry, 4)),
            );
            loaded.push(pos);
        }
    }
    assert_admission_matches_oracle(&mut engine, &mut chunks, &loaded);
    assert_eq!(engine.cache.get(CENTRE).unwrap().sky_at(0, 0, 8), 0);
    let recent = chunks.remove(&CENTRE).unwrap();
    chunks.clear();
    for pos in loaded {
        engine.remove(pos);
    }
    chunks.insert(CENTRE, recent);
    assert_admission_matches_oracle(&mut engine, &mut chunks, &[CENTRE]);
    assert_eq!(engine.cache.get(CENTRE).unwrap().sky_at(0, 0, 8), 14);
}

#[test]
fn admission_open_gallery_rim_needs_no_wave_until_its_sky_source_changes() {
    let geometry = mc_world::ChunkGeometry::new(-16, 32).unwrap();
    let mut engine = admission_engine();
    let mut chunks = FxHashMap::default();
    let mut gallery = admission_air(CENTRE, geometry, 1);
    for x in 5..16 {
        gallery.set_block(x, -1, 8, BlockStateId(0));
    }
    // Water admits diffuse sky but not direct sunlight. The open side is
    // the sole source, and disappears when the eastern wall is installed.
    gallery.set_block(15, -1, 8, BlockStateId(4));
    super::bake_missing(&mut gallery, &engine.table);
    chunks.insert(CENTRE, Arc::new(gallery));
    assert_admission_matches_oracle(&mut engine, &mut chunks, &[CENTRE]);
    let at_end = |engine: &super::LightEngine| engine.cache.get(CENTRE).unwrap().sky_at(5, -1, 8);
    assert_eq!(at_end(&engine), 4);
    assert_eq!(
        engine.admission_seed_cells, 0,
        "the baked entrance already faces open sky"
    );

    chunks.insert(
        EAST,
        admission_chunk(&mut engine, admission_air(EAST, geometry, 1)),
    );
    assert_admission_matches_oracle(&mut engine, &mut chunks, &[EAST]);
    assert_eq!(at_end(&engine), 0);
    chunks.remove(&EAST);
    engine.remove(EAST);
    let updates = engine.admit(&chunks, &[]);
    let [(pos, reopened)] = updates.as_slice() else {
        panic!("the newly exposed gallery must publish on eviction");
    };
    assert_eq!(*pos, CENTRE);
    assert_eq!(at_end(&engine), 4);
    let expected =
        mc_world::light::compute_chunk_light(super::neighbours(&chunks, CENTRE), &engine.table);
    assert_eq!(reopened, &expected);
}

#[test]
fn admission_mixed_hillside_reopens_both_tunnel_ends_on_return() {
    let geometry = mc_world::ChunkGeometry::new(-16, 32).unwrap();
    let west = ChunkPos { x: -1, z: 0 };
    let mut engine = admission_engine();
    let mut hill = admission_air(CENTRE, geometry, 1);
    for x in 0..16 {
        hill.set_block(x, 3, 8, BlockStateId(0));
        for z in 0..16 {
            hill.set_block(x, 15, z, BlockStateId(0));
        }
    }
    let mut chunks = FxHashMap::default();
    chunks.insert(CENTRE, admission_chunk(&mut engine, hill));
    for (state, level) in [(1, 0), (0, 14), (1, 0)] {
        // The same dark-to-open seam must work in either slot order, and
        // only the tunnel mouths (not the adjacent rock) admit skylight.
        for pos in [west, EAST] {
            if chunks.remove(&pos).is_some() {
                engine.remove(pos);
            }
            chunks.insert(
                pos,
                admission_chunk(&mut engine, admission_air(pos, geometry, state)),
            );
        }
        assert_admission_matches_oracle(&mut engine, &mut chunks, &[EAST, west]);
        let light = engine.cache.get(CENTRE).unwrap();
        for x in [0, 15] {
            assert_eq!(light.sky_at(x, 3, 8), level);
            assert_eq!(light.sky_at(x, 3, 7), 0);
        }
    }
}

#[test]
fn admission_uniform_new_chunk_receives_cached_diagonal_emitter_through_air() {
    let geometry = mc_world::ChunkGeometry::new(-16, 32).unwrap();
    let diagonal = ChunkPos { x: 1, z: 1 };
    let mut engine = admission_engine();
    let mut chunks = FxHashMap::default();
    let mut source = admission_air(CENTRE, geometry, 0);
    source.set_block(15, -2, 15, BlockStateId(3));
    chunks.insert(CENTRE, admission_chunk(&mut engine, source));
    assert_admission_matches_oracle(&mut engine, &mut chunks, &[CENTRE]);

    chunks.insert(
        diagonal,
        admission_chunk(&mut engine, admission_air(diagonal, geometry, 0)),
    );
    assert_admission_matches_oracle(&mut engine, &mut chunks, &[diagonal]);
    assert_eq!(engine.cache.get(diagonal).unwrap().block_at(0, -2, 0), 13);
}

#[test]
fn no_sky_cached_corner_emitter_reaches_diagonal_after_last_opening_moves() {
    let geometry = mc_world::ChunkGeometry::new(-16, 32).unwrap();
    let diagonal = ChunkPos { x: 1, z: 1 };
    let south = ChunkPos { x: 0, z: 1 };
    let dark = |pos, state| {
        let mut chunk = admission_air(pos, geometry, state);
        chunk.has_skylight = false;
        chunk
    };
    let mut engine = admission_engine();
    let mut chunks = FxHashMap::default();
    let mut source = dark(CENTRE, 1);
    source.set_block(15, -1, 15, BlockStateId(3));
    chunks.insert(CENTRE, admission_chunk(&mut engine, source));
    assert_admission_matches_oracle(&mut engine, &mut chunks, &[CENTRE]);
    chunks.insert(diagonal, admission_chunk(&mut engine, dark(diagonal, 0)));
    chunks.insert(EAST, admission_chunk(&mut engine, dark(EAST, 1)));
    assert_admission_matches_oracle(&mut engine, &mut chunks, &[EAST, diagonal]);
    assert_eq!(engine.cache.get(diagonal).unwrap().block_at(0, -1, 0), 13);
    chunks.insert(south, admission_chunk(&mut engine, dark(south, 1)));
    assert_admission_matches_oracle(&mut engine, &mut chunks, &[south]);
    assert_eq!(engine.cache.get(diagonal).unwrap().block_at(0, -1, 0), 0);
    chunks.remove(&EAST);
    engine.remove(EAST);
    for (pos, light) in engine.admit(&chunks, &[]) {
        let expected = mc_world::light::compute_chunk_light_in(
            &mut engine.workspace,
            super::neighbours(&chunks, pos),
            &engine.table,
        );
        assert_eq!(light, expected, "eviction at {pos:?}");
        Arc::make_mut(chunks.get_mut(&pos).unwrap()).set_baked_light(&light);
    }
    let target = engine.cache.get(diagonal).unwrap();
    assert_eq!(target.block_at(0, -1, 0), 13);
    assert_eq!(target.block_at(0, 0, 0), 12);
    assert_eq!(target.sky_at(0, 0, 0), 0);
    assert_eq!(engine.full_recomputes, 0);
}

#[test]
fn blocking_bulk_uses_full_oracle_then_returns_to_incremental_admission() {
    let geometry = mc_world::ChunkGeometry::new(-16, 32).unwrap();
    let mut engine = admission_engine();
    let mut chunks = FxHashMap::default();
    let mut loaded = Vec::new();
    for z in -1..=1 {
        for x in -1..=1 {
            let pos = ChunkPos { x, z };
            let mut chunk = admission_air(pos, geometry, 0);
            for x in 0..16 {
                for z in 0..16 {
                    chunk.set_block(x, 0, z, BlockStateId(1));
                }
            }
            if pos == CENTRE {
                chunk.set_block(15, -2, 15, BlockStateId(3));
            }
            chunks.insert(pos, admission_chunk(&mut engine, chunk));
            loaded.push(pos);
        }
    }
    let mut workspace = mc_world::light::LightWorkspace::new();
    let order: Vec<_> = super::admission_targets(&chunks, &loaded)
        .into_keys()
        .collect();
    let updates = engine.admit_blocking(&chunks, &loaded);
    assert_eq!(
        updates.iter().map(|(pos, _)| *pos).collect::<Vec<_>>(),
        order
    );
    for (pos, actual) in updates {
        let expected = mc_world::light::compute_chunk_light_in(
            &mut workspace,
            super::neighbours(&chunks, pos),
            &engine.table,
        );
        assert_eq!(actual, expected, "blocking target {pos:?}");
        assert_eq!(engine.cache.get(pos), Some(&actual));
        Arc::make_mut(chunks.get_mut(&pos).unwrap()).set_baked_light(&actual);
    }
    assert_eq!(engine.full_recomputes, loaded.len());
    assert_eq!(engine.admission_queue.capacity(), 0);
    assert_eq!(engine.admission_queued.capacity(), 0);
    let full = engine.full_recomputes;
    let new = ChunkPos { x: 2, z: 1 };
    chunks.insert(
        new,
        admission_chunk(&mut engine, admission_air(new, geometry, 0)),
    );
    for (pos, actual) in engine.admit(&chunks, &[new]) {
        let expected = mc_world::light::compute_chunk_light_in(
            &mut workspace,
            super::neighbours(&chunks, pos),
            &engine.table,
        );
        assert_eq!(actual, expected, "incremental target {pos:?}");
    }
    assert_eq!(
        engine.full_recomputes, full,
        "tick admission stays incremental"
    );
}

#[test]
fn admission_evicted_emitter_decreases_resident_when_a_different_neighbour_arrives() {
    let geometry = mc_world::ChunkGeometry::new(-16, 32).unwrap();
    let west = ChunkPos { x: -1, z: 0 };
    let mut engine = admission_engine();
    let mut chunks = FxHashMap::default();
    let mut resident = admission_air(CENTRE, geometry, 0);
    resident.set_block(4, -2, 8, BlockStateId(3));
    let mut source = admission_air(EAST, geometry, 0);
    source.set_block(0, -2, 8, BlockStateId(3));
    chunks.insert(CENTRE, admission_chunk(&mut engine, resident));
    chunks.insert(EAST, admission_chunk(&mut engine, source));
    assert_admission_matches_oracle(&mut engine, &mut chunks, &[CENTRE, EAST]);
    assert_eq!(engine.cache.get(CENTRE).unwrap().block_at(15, -2, 8), 14);

    chunks.remove(&EAST);
    engine.remove(EAST);
    assert!(engine.dirty_seams.contains_key(&CENTRE));
    chunks.insert(
        west,
        admission_chunk(&mut engine, admission_air(west, geometry, 0)),
    );
    // EAST is outside this batch's target square. The stale cached light in
    // CENTRE must still be removed, without erasing its independent emitter.
    assert_admission_matches_oracle(&mut engine, &mut chunks, &[west]);
    let light = engine.cache.get(CENTRE).unwrap();
    assert_eq!(light.block_at(15, -2, 8), 4);
    assert_eq!(light.block_at(4, -2, 8), 15);
}

#[test]
fn admission_increasing_residual_cannot_mask_stale_dirty_halo_support() {
    let geometry = mc_world::ChunkGeometry::new(-16, 32).unwrap();
    let south = ChunkPos { x: 0, z: 1 };
    let diagonal = ChunkPos { x: 1, z: 1 };
    let far_south = ChunkPos { x: 0, z: 2 };
    let roofed = |pos| {
        let mut chunk = admission_air(pos, geometry, 0);
        for x in 0..16 {
            for z in 0..16 {
                chunk.set_block(x, 0, z, BlockStateId(1));
            }
        }
        chunk
    };
    let mut engine = admission_engine();
    let mut chunks = FxHashMap::default();
    let mut emitter = roofed(EAST);
    emitter.set_block(5, -2, 15, BlockStateId(3));
    // Columns force the old emitter path into CENTRE to be longer than its
    // later path through missing diagonal air. Prevent vertical shortcuts.
    for (x, z) in [(3, 15), (2, 14), (0, 14), (0, 13)] {
        for y in geometry.min_y()..0 {
            emitter.set_block(x, y, z, BlockStateId(1));
        }
    }
    chunks.insert(CENTRE, admission_chunk(&mut engine, roofed(CENTRE)));
    chunks.insert(EAST, admission_chunk(&mut engine, emitter));
    chunks.insert(south, admission_chunk(&mut engine, roofed(south)));
    chunks.insert(
        diagonal,
        admission_chunk(&mut engine, admission_air(diagonal, geometry, 1)),
    );
    assert_admission_matches_oracle(&mut engine, &mut chunks, &[CENTRE, EAST, south, diagonal]);
    assert_eq!(engine.cache.get(CENTRE).unwrap().block_at(15, -2, 15), 5);

    chunks.remove(&diagonal);
    engine.remove(diagonal);
    chunks.insert(far_south, admission_chunk(&mut engine, roofed(far_south)));
    assert_admission_matches_oracle(&mut engine, &mut chunks, &[far_south]);
    // SOUTH publishes the shorter path through virtual diagonal air. CENTRE
    // is a dirty halo: its scratch correction to 7 must not enter its cache.
    assert_eq!(engine.cache.get(south).unwrap().block_at(15, -2, 0), 8);
    assert_eq!(engine.cache.get(CENTRE).unwrap().block_at(15, -2, 15), 5);
    assert!(engine.dirty_seams.contains_key(&CENTRE));

    chunks.remove(&EAST);
    engine.remove(EAST);
    chunks.insert(
        diagonal,
        admission_chunk(&mut engine, admission_air(diagonal, geometry, 1)),
    );
    // CENTRE's east face is classified before SOUTH's masking old level 8
    // falls. Its increasing residual 5 -> 7 must invalidate old support too.
    assert_admission_matches_oracle(&mut engine, &mut chunks, &[diagonal]);
    assert_eq!(engine.cache.get(CENTRE).unwrap().block_at(15, -2, 15), 0);
    assert_eq!(engine.cache.get(south).unwrap().block_at(15, -2, 0), 0);
}
