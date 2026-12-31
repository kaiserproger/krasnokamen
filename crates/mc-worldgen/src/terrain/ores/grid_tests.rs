use super::*;

fn ore_cells(g: &TerrainGenerator, pos: ChunkPos) -> Vec<(u8, i32, u8, BlockStateId)> {
    let chunk = g.generate(pos);
    let mut ores = Vec::new();
    for y in g.geometry.min_y()..g.geometry.max_y() {
        for z in 0..16 {
            for x in 0..16 {
                let state = chunk.get_block(x, y, z).unwrap();
                if state != g.stone
                    && state != g.deepslate
                    && g.ores
                        .rules()
                        .iter()
                        .any(|r| state == r.normal || state == r.deepslate)
                {
                    ores.push((x, y, z, state));
                }
            }
        }
    }
    ores
}

#[test]
fn low_ores_return_after_a_clipped_generation_changes_geometry() {
    let pos = ChunkPos { x: -1, z: 0 };
    let make = || TerrainGenerator::new(813, tests::tiny_registry());
    let wanted = ore_cells(&make(), pos);
    assert!(wanted.iter().any(|&(_, y, _, _)| y < 0));
    let high = make().with_geometry(ChunkGeometry::new(320, 16).unwrap());
    assert!(ore_cells(&high, pos).is_empty());
    assert_eq!(
        ore_cells(&high.with_geometry(OVERWORLD_GEOMETRY), pos),
        wanted
    );
}

#[test]
fn adjacent_and_displaced_generations_keep_every_deposit() {
    let make = || TerrainGenerator::new(42, tests::tiny_registry());
    let positions = [(-1, -1), (0, -1), (32, -1), (-1, 32)].map(|(x, z)| ChunkPos { x, z });
    let expected = positions.map(|p| ore_cells(&make(), p));
    assert!(expected.iter().all(|v| !v.is_empty()));
    assert_ne!(expected[0], expected[2]);
    let shared = make();
    let start = std::sync::Barrier::new(positions.len());
    std::thread::scope(|workers| {
        for (pos, wanted) in positions.into_iter().zip(&expected) {
            let (generator, barrier) = (&shared, &start);
            workers.spawn(move || {
                barrier.wait();
                assert_eq!(&ore_cells(generator, pos), wanted);
            });
        }
    });
    for (pos, wanted) in positions.into_iter().zip(expected).rev() {
        assert_eq!(ore_cells(&shared, pos), wanted);
    }
}
