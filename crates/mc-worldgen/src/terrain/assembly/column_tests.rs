use super::*;
use crate::vanilla_density::aquifer::Fluid;
use mc_world::ChunkSection;
use mc_world::section::SectionColumns;

fn same_storage(actual: &ChunkSection, expected: &ChunkSection) {
    assert_eq!(actual.non_air_count(), expected.non_air_count());
    assert_eq!(actual.uniform_state(), expected.uniform_state());
    assert_eq!(actual.palette(), expected.palette());
    let packed = |s: &ChunkSection| s.indices().map(PackedBitArray::bits_per_entry);
    assert_eq!(packed(actual), packed(expected));
    assert_eq!(
        actual.indices().map(PackedBitArray::words),
        expected.indices().map(PackedBitArray::words)
    );
}

#[test]
fn whole_columns_preserve_dead_air_and_padded_palette_words() {
    let air = BlockStateId(81);
    for kinds in [1, 2, 5, 9, 17] {
        let mut columns = SectionColumns::new(air);
        let mut expected = ChunkSection::filled(air, air);
        for column in 0..=u8::MAX {
            let state = BlockStateId(u32::from(column).min(kinds - 1));
            columns.push(column, 0..16, state);
            for y in 0..16 {
                expected.set(column % 16, y, column / 16, state);
            }
        }
        same_storage(&columns.finish(), &expected);
    }
}

#[test]
fn native_runs_match_ordered_cells_across_density_and_geometry_edges() {
    let blocks = Arc::new(
        BlockRegistry::from_report(&mc_data::blocks::krasnokamen_required_blocks_report()).unwrap(),
    );
    let pos = ChunkPos { x: -3, z: 4 };
    // The density need not begin at the bottom of a section. Even high bits
    // beyond its partial last word are set in the dense case.
    for (min, height, field_min, depth, pattern) in [
        (-128, 496, -65, 378, 0x9555_aaaau32),
        (-96, 224, -63, 142, u32::MAX),
        (-64, 192, -71, 145, 0),
        (-48, 160, -64, 384, u32::MAX),
        (-16, 16, -64, 384, 0),
    ] {
        let geometry = ChunkGeometry::new(min, height).unwrap();
        let g = TerrainGenerator::new(-11, blocks.clone()).with_geometry(geometry);
        let words = (0..ChunkSolids::words_per_column(depth) * 256)
            .map(|i| pattern.rotate_left(i as u32))
            .collect();
        let field = ChunkSolids::from_words(words, depth);
        let levels = [min, min + 1, -10, 63, 64, 65, 80, 98, geometry.max_y() - 1];
        let biomes = ["minecraft:badlands", "minecraft:plains"];
        let columns = std::array::from_fn(|i| {
            g.plan_column_from_diagnostic(
                pos,
                (i % 16) as u8,
                (i / 16) as u8,
                None,
                TerrainDiagnosticSample {
                    surface_y: levels[i % levels.len()].clamp(min, geometry.max_y() - 1),
                    biome: Identifier::parse(biomes[i % 2]).unwrap(),
                    vegetation_density: None,
                },
            )
        });
        let empty = || Chunk::empty_with_geometry(pos, g.air, g.biomes.default.clone(), geometry);
        let fluid = |y: i32| match y.rem_euclid(4) {
            0 => Fluid::Air,
            1 => Fluid::Water,
            2 => Fluid::Lava,
            _ => Fluid::Solid,
        };
        let mut actual = empty();
        let mut visits = Vec::new();
        g.fill_native_sections(&mut actual, &columns, &field, field_min, |p, y| {
            visits.push((p.wx, y, p.wz));
            fluid(y)
        });
        let mut expected = empty();
        let mut order = visits.into_iter();
        for (column, p) in columns.iter().enumerate() {
            for y in min..=p.top_non_air {
                let offset = (y - field_min) as usize;
                let solid = offset < depth && field.solid(column, offset);
                let state = if y == min {
                    g.bedrock
                } else if y == p.height {
                    p.surface
                } else if y > p.height {
                    g.water
                } else if !solid && y < p.dirt_start {
                    assert_eq!(order.next(), Some((p.wx, y, p.wz)));
                    match fluid(y) {
                        Fluid::Air => g.air,
                        Fluid::Water => g.water,
                        Fluid::Lava => g.cave_lava,
                        Fluid::Solid => g.base_stone_for_y(p.lx, y, p.lz, pos),
                    }
                } else if p.biome.path() == "badlands" && y >= 64 {
                    g.terracotta_layers[(i64::from(y / 3) + g.seed).rem_euclid(8) as usize]
                } else if y >= p.dirt_start {
                    p.fill
                } else {
                    g.base_stone_for_y(p.lx, y, p.lz, pos)
                };
                expected.set_block(p.lx, y, p.lz, state).unwrap();
            }
        }
        assert_eq!(order.next(), None);
        for (a, e) in actual.sections.iter().zip(&expected.sections) {
            same_storage(a, e);
        }
    }
}
