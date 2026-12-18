//! H10 fences and an isolated M5-shaped diagnostic, not an entity-capacity gate.
use super::*;
use mc_world::ChunkGeometry;
use std::time::Instant;

const AIR: BlockStateId = BlockStateId(0);
const STONE: BlockStateId = BlockStateId(1);
const LAMP: BlockStateId = BlockStateId(2);

type Chunks = FxHashMap<ChunkPos, Arc<Chunk>>;

fn engine() -> LightEngine {
    LightEngine::new(Arc::new(BlockLightTable::from_arrays(
        "h10",
        vec![0, 0, 15],
        vec![0, 15, 0],
        vec![true, false, true],
    )))
}

fn roofed(pos: ChunkPos, geometry: ChunkGeometry) -> Chunk {
    let mut chunk = Chunk::empty_with_geometry(
        pos,
        AIR,
        mc_data::Identifier::parse("minecraft:plains").unwrap(),
        geometry,
    );
    for z in 0..16 {
        for x in 0..16 {
            chunk.set_block(x, 0, z, STONE);
        }
    }
    chunk
}

fn insert(engine: &mut LightEngine, chunks: &mut Chunks, mut chunk: Chunk) {
    let light = compute_chunk_light_in(
        &mut engine.workspace,
        [[None; 3], [None, Some(&chunk), None], [None; 3]],
        &engine.table,
    );
    chunk.set_baked_light(&light);
    chunks.insert(chunk.pos, Arc::new(chunk));
}

fn publish(chunks: &mut Chunks, updates: Vec<(ChunkPos, ChunkLight)>) {
    for (pos, light) in updates {
        Arc::make_mut(chunks.get_mut(&pos).unwrap()).set_baked_light(&light);
    }
}

fn assert_oracle(engine: &mut LightEngine, chunks: &Chunks) {
    for (&pos, chunk) in chunks {
        let expected = compute_chunk_light_in(
            &mut engine.workspace,
            neighbours(chunks, pos),
            &engine.table,
        );
        let actual = engine.cache.get(pos).unwrap();
        // Check individual cells to keep a failed mutant's receipt readable.
        for y in chunk.geometry().min_y()..chunk.geometry().max_y() {
            for z in 0..16 {
                for x in 0..16 {
                    assert_eq!(
                        (actual.sky_at(x, y, z), actual.block_at(x, y, z)),
                        (expected.sky_at(x, y, z), expected.block_at(x, y, z)),
                        "full oracle at {pos:?}, ({x}, {y}, {z})"
                    );
                }
            }
        }
        assert_eq!(ChunkLight::from_chunk(chunk).as_ref(), Some(actual));
    }
}

fn edit(engine: &mut LightEngine, chunks: &mut Chunks, pos: (i32, i32, i32), next: BlockStateId) {
    let chunk = Arc::make_mut(
        chunks
            .get_mut(&ChunkPos {
                x: pos.0.div_euclid(16),
                z: pos.2.div_euclid(16),
            })
            .unwrap(),
    );
    let x = pos.0.rem_euclid(16) as u8;
    let z = pos.2.rem_euclid(16) as u8;
    let previous = chunk.get_block(x, pos.1, z).unwrap();
    chunk.set_block(x, pos.1, z, next);
    let updates = engine.edit(chunks, pos, previous, next);
    publish(chunks, updates);
}

fn fixture() -> (LightEngine, Chunks) {
    let mut engine = engine();
    let mut chunks = Chunks::default();
    let geometry = ChunkGeometry::new(-16, 32).unwrap();
    for z in -1..=1 {
        for x in -1..=1 {
            insert(
                &mut engine,
                &mut chunks,
                roofed(ChunkPos { x, z }, geometry),
            );
        }
    }
    let mut loaded: Vec<_> = chunks.keys().copied().collect();
    loaded.sort_unstable_by_key(|pos| (pos.x, pos.z));
    let updates = engine.admit(&chunks, &loaded);
    publish(&mut chunks, updates);
    (engine, chunks)
}

#[test]
fn h10_ceiling_open_close_and_edit_bursts_match_full_oracle() {
    let (mut engine, mut chunks) = fixture();
    assert_oracle(&mut engine, &chunks);
    // The actual edit owner consumes post-images serially, including edits in
    // one tick. Compare the whole batch, not only the edited chunk or cell.
    let holes = [(15, 0, 15), (16, 0, 15), (15, 0, 16), (16, 0, 16)];
    for pos in holes {
        edit(&mut engine, &mut chunks, pos, AIR);
    }
    assert_eq!(
        engine
            .cache
            .get(ChunkPos { x: 0, z: 0 })
            .unwrap()
            .sky_at(15, -1, 15),
        15
    );
    assert_oracle(&mut engine, &chunks);
    for pos in holes.into_iter().rev() {
        edit(&mut engine, &mut chunks, pos, STONE);
    }
    assert_oracle(&mut engine, &chunks);
    for pos in [(15, -4, 8), (16, -4, 8), (-1, -4, 0), (0, -4, -1)] {
        edit(&mut engine, &mut chunks, pos, LAMP);
    }
    assert_oracle(&mut engine, &chunks);
    for pos in [(16, -4, 8), (15, -4, 8), (0, -4, -1), (-1, -4, 0)] {
        edit(&mut engine, &mut chunks, pos, AIR);
    }
    assert_oracle(&mut engine, &chunks);
}

#[test]
fn h10_simultaneous_mixed_edits_are_order_independent() {
    let edits = [
        ((15, 0, 15), AIR),
        ((16, 0, 16), AIR),
        ((15, -4, 16), LAMP),
        ((16, -4, 15), LAMP),
    ];
    let mut reference = None;
    for order in [[0, 1, 2, 3], [3, 2, 1, 0], [1, 3, 0, 2], [2, 0, 3, 1]] {
        let (mut engine, mut chunks) = fixture();
        for index in order {
            let (pos, next) = edits[index];
            edit(&mut engine, &mut chunks, pos, next);
        }
        assert_oracle(&mut engine, &chunks);
        let actual: FxHashMap<_, _> = chunks
            .keys()
            .map(|pos| (*pos, engine.cache.get(*pos).unwrap().clone()))
            .collect();
        if let Some(expected) = &reference {
            assert_eq!(&actual, expected, "mixed edit order {order:?}");
        } else {
            reference = Some(actual);
        }
        for index in order.into_iter().rev() {
            let (pos, _) = edits[index];
            edit(
                &mut engine,
                &mut chunks,
                pos,
                if pos.1 == 0 { STONE } else { AIR },
            );
        }
        assert_oracle(&mut engine, &chunks);
    }
}

#[test]
fn h10_edited_corner_gets_side_sky_before_diagonal_admission() {
    let centre = ChunkPos { x: 0, z: 0 };
    for bottom in [0, -16] {
        let stone = |pos| {
            Chunk::empty_with_geometry(
                pos,
                STONE,
                mc_data::Identifier::parse("minecraft:plains").unwrap(),
                ChunkGeometry::new(bottom, 16).unwrap(),
            )
        };
        for (x, z, dx, dz) in [
            (15, 15, 1, 1),
            (0, 0, -1, -1),
            (0, 15, -1, 1),
            (15, 0, 1, -1),
        ] {
            let mut engine = engine();
            let mut chunks = Chunks::default();
            insert(&mut engine, &mut chunks, stone(centre));
            let updates = engine.admit(&chunks, &[centre]);
            publish(&mut chunks, updates);
            let corner = (x, bottom + 8, z);
            edit(&mut engine, &mut chunks, corner, AIR);
            assert_oracle(&mut engine, &chunks);

            // Neither face neighbour is present. Adding a mixed diagonal
            // must not be necessary to light the hole, or change the result.
            let diagonal = ChunkPos { x: dx, z: dz };
            let mut mixed = stone(diagonal);
            mixed.set_block(8, bottom + 15, 8, AIR);
            insert(&mut engine, &mut chunks, mixed);
            let updates = engine.admit(&chunks, &[diagonal]);
            publish(&mut chunks, updates);
            assert_oracle(&mut engine, &chunks);
            edit(&mut engine, &mut chunks, corner, STONE);
            assert_oracle(&mut engine, &chunks);
        }
    }
}

#[test]
fn h10_closing_a_boundary_shaft_relights_its_depth_from_the_missing_side() {
    let centre = ChunkPos { x: 0, z: 0 };
    let mut shaft = Chunk::empty_with_geometry(
        centre,
        STONE,
        mc_data::Identifier::parse("minecraft:plains").unwrap(),
        ChunkGeometry::new(-16, 32).unwrap(),
    );
    for y in -16..16 {
        shaft.set_block(0, y, 8, AIR);
    }
    let mut engine = engine();
    let mut chunks = Chunks::default();
    insert(&mut engine, &mut chunks, shaft);
    let updates = engine.admit(&chunks, &[centre]);
    publish(&mut chunks, updates);
    // Removing direct sky clears the whole column. A seed only at the
    // edit could not possibly reach the floor thirty-one blocks below.
    edit(&mut engine, &mut chunks, (0, 15, 8), STONE);
    assert_oracle(&mut engine, &chunks);
    edit(&mut engine, &mut chunks, (0, 15, 8), AIR);
    assert_oracle(&mut engine, &chunks);
}

#[test]
fn h10_edit_and_removal_cross_virtual_air_without_caching_it() {
    let centre = ChunkPos { x: 0, z: 0 };
    let diagonal = ChunkPos { x: 1, z: 1 };
    let geometry = ChunkGeometry::new(-16, 32).unwrap();
    let mut engine = engine();
    let mut chunks = Chunks::default();
    for pos in [centre, diagonal] {
        insert(&mut engine, &mut chunks, roofed(pos, geometry));
    }
    let updates = engine.admit(&chunks, &[centre, diagonal]);
    publish(&mut chunks, updates);
    for state in [LAMP, AIR] {
        edit(&mut engine, &mut chunks, (15, -4, 15), state);
        assert_oracle(&mut engine, &chunks);
        assert_eq!(engine.cache.len(), 2);
    }
    // Seal a slit at the edge. The lamp still reaches its other side by
    // travelling out of the resident column and back in through the opening.
    for x in 13..=15 {
        for y in -6..=-2 {
            edit(&mut engine, &mut chunks, (x, y, 9), STONE);
        }
    }
    edit(&mut engine, &mut chunks, (15, -4, 8), LAMP);
    assert_eq!(engine.cache.get(centre).unwrap().block_at(15, -4, 10), 11);
    assert_oracle(&mut engine, &chunks);
    edit(&mut engine, &mut chunks, (15, -4, 10), STONE);
    assert_oracle(&mut engine, &chunks);
    edit(&mut engine, &mut chunks, (15, -4, 10), AIR);
    assert_oracle(&mut engine, &chunks);
}

#[test]
fn h10_removal_preserves_intrinsic_emission_on_the_old_gradient() {
    let centre = ChunkPos { x: 0, z: 0 };
    let mut engine = LightEngine::new(Arc::new(BlockLightTable::from_arrays(
        "two sources",
        vec![0, 0, 15, 14],
        vec![0, 15, 0, 0],
        vec![true, false, true, true],
    )));
    let mut chunks = Chunks::default();
    let mut room = roofed(centre, ChunkGeometry::new(-16, 32).unwrap());
    room.set_block(8, -4, 8, LAMP);
    room.set_block(9, -4, 8, BlockStateId(3));
    insert(&mut engine, &mut chunks, room);
    let updates = engine.admit(&chunks, &[centre]);
    publish(&mut chunks, updates);
    edit(&mut engine, &mut chunks, (8, -4, 8), AIR);
    assert_oracle(&mut engine, &chunks);
}

#[test]
fn h10_eviction_then_interior_edit_publishes_reopened_seam() {
    let centre = ChunkPos { x: 0, z: 0 };
    let east = ChunkPos { x: 1, z: 0 };
    let mut engine = engine();
    let mut chunks = Chunks::default();
    for pos in [centre, east] {
        let stone = Chunk::empty_with_geometry(
            pos,
            STONE,
            mc_data::Identifier::parse("minecraft:plains").unwrap(),
            ChunkGeometry::new(-16, 32).unwrap(),
        );
        insert(&mut engine, &mut chunks, stone);
    }
    let updates = engine.admit(&chunks, &[centre, east]);
    publish(&mut chunks, updates);
    edit(&mut engine, &mut chunks, (15, 8, 8), AIR);
    assert_oracle(&mut engine, &chunks);
    engine.remove(east);
    let saved = chunks.remove(&east).unwrap();
    edit(&mut engine, &mut chunks, (14, 8, 8), AIR);
    assert_oracle(&mut engine, &chunks);
    chunks.insert(east, saved);
    let updates = engine.admit(&chunks, &[east]);
    publish(&mut chunks, updates);
    assert_oracle(&mut engine, &chunks);
}

#[test]
fn eviction_without_admission_reopens_the_two_missing_chunk_path() {
    let geometry = ChunkGeometry::new(-16, 32).unwrap();
    let solid = |pos| {
        Chunk::empty_with_geometry(
            pos,
            STONE,
            mc_data::Identifier::parse("minecraft:plains").unwrap(),
            geometry,
        )
    };
    let source = ChunkPos { x: 0, z: 0 };
    let east = ChunkPos { x: 1, z: 0 };
    let cover = ChunkPos { x: 1, z: 1 };
    let north = ChunkPos { x: 1, z: -1 };
    let north_west = ChunkPos { x: 0, z: -1 };
    for before in [true, false] {
        let mut engine = engine();
        let mut chunks = Chunks::default();
        let mut lamp = solid(source);
        lamp.set_block(12, -2, 15, LAMP);
        let mut room = solid(east);
        room.set_block(5, 1, 15, AIR);
        for chunk in [lamp, room] {
            insert(&mut engine, &mut chunks, chunk);
        }
        let updates = engine.admit(&chunks, &[source, east]);
        publish(&mut chunks, updates);
        assert_oracle(&mut engine, &chunks);
        assert_eq!(engine.cache.get(east).unwrap().block_at(5, 1, 15), 1);
        for pos in [cover, north_west] {
            if pos == north_west && !before {
                continue;
            }
            insert(&mut engine, &mut chunks, solid(pos));
            let updates = engine.admit(&chunks, &[pos]);
            publish(&mut chunks, updates);
            assert_oracle(&mut engine, &chunks);
        }
        assert_eq!(engine.cache.get(east).unwrap().block_at(5, 1, 15), 0);

        // The only path is through both missing southern chunks. Eviction,
        // not a later arrival to the north, must restore its last level.
        chunks.remove(&cover);
        engine.remove(cover);
        let updates = engine.admit(&chunks, &[]);
        let cached = engine.cache.get(east).unwrap().block_at(5, 1, 15);
        assert_eq!(cached, 1);
        assert_eq!(updates.len(), 1);
        assert_eq!(updates[0].0, east);
        publish(&mut chunks, updates);
        assert_oracle(&mut engine, &chunks);
        assert!(engine.dirty_seams.is_empty());
        assert_eq!(engine.cache.len(), chunks.len());

        insert(&mut engine, &mut chunks, solid(north));
        let updates = engine.admit(&chunks, &[north]);
        publish(&mut chunks, updates);
        assert_oracle(&mut engine, &chunks);
        let lamp = chunks.remove(&source).unwrap();
        engine.remove(source);
        let updates = engine.admit(&chunks, &[]);
        publish(&mut chunks, updates);
        assert_oracle(&mut engine, &chunks);
        assert_eq!(engine.cache.get(east).unwrap().block_at(5, 1, 15), 0);
        chunks.insert(source, lamp);
        let updates = engine.admit(&chunks, &[source]);
        publish(&mut chunks, updates);
        assert_oracle(&mut engine, &chunks);
        assert_eq!(engine.cache.get(east).unwrap().block_at(5, 1, 15), 1);
        assert_eq!(engine.full_recomputes, 0);
    }
}

#[test]
fn h10_missing_diagonal_admission_and_seam_removal_match_full_oracle() {
    let geometry = ChunkGeometry::new(-16, 32).unwrap();
    let centre = ChunkPos { x: -2, z: -2 };
    let east = ChunkPos { x: -1, z: -2 };
    let diagonal = ChunkPos { x: -1, z: -1 };
    let mut engine = engine();
    let mut chunks = Chunks::default();
    insert(&mut engine, &mut chunks, roofed(centre, geometry));
    let updates = engine.admit(&chunks, &[centre]);
    publish(&mut chunks, updates);
    assert_oracle(&mut engine, &chunks);
    let mut source = roofed(diagonal, geometry);
    source.set_block(0, -4, 0, LAMP);
    insert(&mut engine, &mut chunks, source);
    let updates = engine.admit(&chunks, &[diagonal]);
    publish(&mut chunks, updates);
    assert_oracle(&mut engine, &chunks);
    assert_eq!(engine.cache.get(centre).unwrap().block_at(15, -4, 15), 13);
    // An opaque neighbour replaces virtual open air. Its seam removal wave
    // must reach the resident interior, while the other corner stays absent.
    let opaque = Chunk::empty_with_geometry(
        east,
        STONE,
        mc_data::Identifier::parse("minecraft:plains").unwrap(),
        geometry,
    );
    insert(&mut engine, &mut chunks, opaque);
    let updates = engine.admit(&chunks, &[east]);
    publish(&mut chunks, updates);
    assert_oracle(&mut engine, &chunks);
    chunks.remove(&diagonal);
    engine.remove(diagonal);
    let updates = engine.admit(&chunks, &[east]);
    publish(&mut chunks, updates);
    assert_oracle(&mut engine, &chunks);
    assert_eq!(engine.cache.get(centre).unwrap().block_at(15, -4, 15), 0);
}

// Linux's per-thread scheduler clock avoids attributing Cargo, other tests or
// the run-queue wait to the light solver. Wall times still reflect host load.
fn thread_cpu_ns() -> u64 {
    std::fs::read_to_string("/proc/thread-self/schedstat")
        .unwrap()
        .split_whitespace()
        .next()
        .unwrap()
        .parse()
        .unwrap()
}

#[test]
#[ignore = "M5-shaped diagnostic, not capacity evidence; run the built executable under mem-run"]
fn h10_edit_burst_diagnostic() {
    let (mut engine, mut chunks) = fixture();
    let mut samples = Vec::new();
    let mut cpu_start = 0;
    // Four holes straddle a diagonal seam. Each sample opens/closes them and
    // inserts/removes four emitters: equal geometry and 16 useful edits.
    for sample in 0..220 {
        if sample == 20 {
            cpu_start = thread_cpu_ns();
        }
        let start = Instant::now();
        for state in [AIR, STONE] {
            for pos in [(15, 0, 15), (16, 0, 15), (15, 0, 16), (16, 0, 16)] {
                edit(&mut engine, &mut chunks, pos, state);
            }
        }
        for state in [LAMP, AIR] {
            for pos in [(15, -4, 8), (16, -4, 8), (-1, -4, 0), (0, -4, -1)] {
                edit(&mut engine, &mut chunks, pos, state);
            }
        }
        if sample >= 20 {
            samples.push(start.elapsed().as_secs_f64() * 1000.0);
        }
    }
    let cpu_ms = (thread_cpu_ns() - cpu_start) as f64 / 1_000_000.0;
    assert_oracle(&mut engine, &chunks);
    samples.sort_by(f64::total_cmp);
    eprintln!(
        "H10 diagnostic chunks=9 height=32 background_entities=0 warmup_batches=20 measured_batches=200 edits_per_batch=16 cpu_ms={:.6} p50_ms={:.6} p95_ms={:.6} p99_ms={:.6} max_ms={:.6}",
        cpu_ms, samples[100], samples[190], samples[198], samples[199]
    );
}

// Return to the same terrain both as a batch of saved arrays and one moving
// column at a time. A complete column can still carry the old door shadow:
// bake a plug on either side of a door spanning a section boundary.
fn travel_fixture(compact: bool) -> (LightEngine, Chunks) {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/vanilla/reports");
    let blocks = mc_data::blocks::load_blocks_report(root.join("blocks.json")).unwrap();
    let table = mc_data::block_light::load(root.join("block_light.json"), &blocks).unwrap();
    let engine = LightEngine::new(Arc::new(table));
    let state = |name: &str, half: Option<&str>| {
        let block = blocks.iter().find(|b| b.id.path() == name).unwrap();
        let state = block
            .states
            .iter()
            .find(|s| match half {
                Some(half) => {
                    s.properties["half"] == half
                        && s.properties["facing"] == "east"
                        && s.properties["open"] == "false"
                }
                None => s.default,
            })
            .unwrap();
        BlockStateId(state.id)
    };
    let air = state("air", None);
    let stone = state("stone", None);
    let lamp = state("sea_lantern", None);
    let doors = ["lower", "upper"].map(|half| state("oak_door", Some(half)));
    let mut recent = Chunks::default();
    for x in -2..=2 {
        for z in -1..=1 {
            let pos = ChunkPos { x, z };
            let mut chunk = Chunk::empty(
                pos,
                air,
                mc_data::Identifier::parse("minecraft:plains").unwrap(),
            );
            for u in 0..16 {
                for v in 0..16 {
                    let top = 68 + (x + z + i32::from(u / 4 + v / 4)).rem_euclid(8);
                    for y in mc_world::MIN_Y..top {
                        // A roofed gallery, a shaft and lamps on alternating seams.
                        if !(45..50).contains(&y) && !(u == 3 && v == 12 && y >= 50) {
                            chunk.set_block(u, y, v, stone);
                        }
                    }
                }
            }
            if (x + z) % 2 == 0 {
                chunk.set_block(15, 47, 8, lamp);
            }
            for (v, plug) in [(4, 8), (8, 9)] {
                for y in 63..=64 {
                    for u in 7..=9 {
                        if u != plug {
                            chunk.set_block(u, y, v, air);
                        }
                    }
                }
                chunk.set_block(7, 64, v, lamp);
            }
            bake_missing(&mut chunk, &engine.table);
            let saved = ChunkLight::from_chunk(&chunk).unwrap();
            assert_eq!(saved.block_at(8, 64, 4), 0);
            assert_eq!(saved.block_at(8, 64, 8), 14);
            assert_eq!(saved.block_at(9, 64, 8), 0);
            for v in [4, 8] {
                for (y, door) in [63, 64].into_iter().zip(doors) {
                    chunk.set_block(8, y, v, door);
                    chunk.set_block(9, y, v, air);
                }
            }
            // Include both fresh palettes and the native writer's compact
            // ones, which drop unused air from solid underground sections.
            if compact {
                for section in &mut chunk.sections {
                    *section = section.with_cells_replaced(&[]);
                }
            }
            recent.insert(pos, Arc::new(chunk));
        }
    }
    (engine, recent)
}

#[test]
#[ignore = "26.3 cache; run the built executable under mem-run -p, not a capacity gate"]
fn admission_travel_diagnostic() {
    for compact in [false, true] {
        replay_travel(compact);
    }
}

fn replay_travel(compact: bool) {
    use std::hash::{Hash, Hasher};

    let (mut engine, mut recent) = travel_fixture(compact);
    let mut chunks = Chunks::default();
    for (mode, route) in [("reimport", &[0][..]), ("move", &[-1, 0, 1, 0][..])] {
        let mut expected = Vec::new();
        let mut trace = rustc_hash::FxHasher::default();
        let mut samples = Vec::new();
        let (mut seeds, mut checks, mut published, mut changed) = (0, 0, 0, 0);
        let mut cpu_start = 0;
        for lap in 0..=12 {
            if lap == 1 {
                cpu_start = thread_cpu_ns();
            }
            for (step, &centre) in route.iter().enumerate() {
                chunks.retain(|&pos, chunk| {
                    if mode == "move" && (pos.x - centre).abs() <= 1 {
                        return true;
                    }
                    engine.remove(pos);
                    recent.insert(pos, Arc::clone(chunk));
                    false
                });
                let mut loaded = Vec::new();
                for x in centre - 1..=centre + 1 {
                    for z in (-1..=1).rev() {
                        let pos = ChunkPos { x, z };
                        if let Some(chunk) = recent.remove(&pos) {
                            chunks.insert(pos, chunk);
                            loaded.push(pos);
                        }
                    }
                }
                let start = Instant::now();
                let updates = engine.admit(&chunks, &loaded);
                let elapsed = start.elapsed();
                if lap == 0 {
                    let mut targets: Vec<_> = chunks
                        .keys()
                        .copied()
                        .filter(|pos| loaded.iter().any(|p| (p.x - pos.x).abs() <= 1))
                        .collect();
                    targets.sort_unstable_by_key(|p| (p.x, p.z));
                    let oracle: Vec<_> = targets
                        .into_iter()
                        .map(|pos| {
                            let light = compute_chunk_light_in(
                                &mut engine.workspace,
                                neighbours(&chunks, pos),
                                &engine.table,
                            );
                            pos.hash(&mut trace);
                            for i in 0..chunks[&pos].geometry().section_count() {
                                for layer in [&light.sky, &light.block] {
                                    for byte in layer.section(i).unwrap().bytes() {
                                        trace.write_u8(byte);
                                    }
                                }
                            }
                            (pos, light)
                        })
                        .collect();
                    expected.push(oracle);
                } else {
                    samples.push(elapsed.as_secs_f64() * 1000.0);
                    seeds += engine.admission_seed_cells;
                    checks += engine.admission_seed_face_checks;
                    published += updates.len();
                }
                assert_eq!(updates.len(), expected[step].len());
                for ((pos, light), (target, oracle)) in updates.iter().zip(&expected[step]) {
                    assert_eq!(pos, target);
                    assert!(light == oracle, "{mode} lap={lap} step={step} pos={pos:?}");
                    assert!(engine.cache.get(*pos) == Some(light));
                    for v in [4, 8] {
                        assert_eq!(light.block_at(9, 63, v), 12);
                        assert_eq!(light.block_at(9, 64, v), 13);
                    }
                    if lap != 0
                        && chunks[pos].section_lights.iter().enumerate().any(|(i, s)| {
                            s.sky.as_ref() != light.sky.section(i)
                                || s.block.as_ref() != light.block.section(i)
                        })
                    {
                        changed += 1;
                    }
                }
                publish(&mut chunks, updates);
            }
        }
        let cpu_ms = (thread_cpu_ns() - cpu_start) as f64 / 1_000_000.0;
        assert_eq!(engine.full_recomputes, 0);
        samples.sort_by(f64::total_cmp);
        let n = samples.len();
        let total_ms: f64 = samples.iter().sum();
        eprintln!(
            "travel compact={compact} mode={mode} height=384 route={route:?} calls={n} published={published} changed={changed} ordered_light={:016x} seeds={seeds} checks={checks} replay_cpu_ms={cpu_ms:.3} admit_ms={total_ms:.3} p50_ms={:.3} p95_ms={:.3} max_ms={:.3}",
            trace.finish(),
            samples[n / 2],
            samples[n * 95 / 100],
            samples[n - 1]
        );
    }
}
