use super::*;
use crate::vanilla_density::aquifer::Fluid;
use mc_world::ChunkSection;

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
        let mut visits = Vec::new();
        let actual = g.fill_native_sections(pos, &columns, &field, field_min, |p, y| {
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
        assert_eq!(actual.len(), expected.sections.len());
        for (a, e) in actual.into_iter().zip(&expected.sections) {
            same_storage(&a.finish(), e);
        }
    }
}

#[test]
fn ordered_edits_keep_omitted_air_collisions_and_transient_palette_slots() {
    let air = BlockStateId(81);
    for filled in [false, true] {
        let mut runs = SectionColumns::new(air);
        let mut expected = ChunkSection::filled(air, air);
        if filled {
            for c in 0..=u8::MAX {
                let first = c % 7;
                let block = BlockStateId(u32::from(c % 3));
                runs.push(c, first..15, block);
                for y in first..15 {
                    expected.set(c % 16, y, c / 16, block);
                }
            }
        }
        for i in 0..4096u32 {
            let cell = (197 * i + 4095) & 4095;
            let (x, y, z) = (cell as u8 % 16, (cell / 256) as u8, (cell / 16) as u8 % 16);
            let base = expected.get(x, y, z);
            for next in [None, Some(base), Some(BlockStateId(10 + i % 43)), Some(air)] {
                runs.update(x, y, z, |old| {
                    assert_eq!(old, expected.get(x, y, z));
                    next
                });
                if let Some(state) = next {
                    expected.set(x, y, z, state);
                }
            }
        }
        if filled {
            for (x, y, z) in [(0, 1, 15), (14, 15, 0), (15, 15, 15)] {
                runs.update(x, y, z, |_| Some(BlockStateId(47)));
                expected.set(x, y, z, BlockStateId(47));
            }
        }
        assert_eq!(expected.is_empty(), !filled);
        let mut actual = runs.finish();
        same_storage(&actual, &expected);
        for n in 100..127 {
            assert_eq!(
                actual.set(5, 3, 10, BlockStateId(n)),
                expected.set(5, 3, 10, BlockStateId(n))
            );
        }
        same_storage(&actual, &expected);
    }
}

#[test]
#[ignore = "requires the imported vanilla content cache"]
fn native_ores_match_eager_packing_through_the_last_collision() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/vanilla");
    let blocks = Arc::new(
        BlockRegistry::from_report(&mc_data::blocks::krasnokamen_required_blocks_report()).unwrap(),
    );
    let data = mc_data::load(&root).unwrap();
    let registry = data.registry("worldgen/biome").unwrap();
    let mut growth = 0;
    let mut cells = 0;
    for (seed, x, z) in [
        (813, 384, -256),
        (813, 448, -320),
        (813, 512, -384),
        (24, 1327, 274),
        (81, 0, 0),
        (712816, -430, 613),
    ] {
        let mut g = TerrainGenerator::new(seed, blocks.clone());
        g.load_vanilla_worldgen(&root).unwrap();
        let pos = ChunkPos { x, z };
        let (climate, density) = g.vanilla().unwrap();
        let field = chunk_solids(density, pos);
        let columns = std::array::from_fn(|i| g.plan_column(pos, i as u8 % 16, i as u8 / 16, None));
        let biomes = surface::NativeBiomes::sample(climate, pos, g.geometry, |_, _, _| {});
        let source = columns.each_ref().map(|p| {
            let sample = g.diagnostic_cache.get(p.wx, p.wz).unwrap();
            (p.wx, p.wz, sample.surface_y)
        });
        let fill = || {
            let mut aquifer = crate::vanilla_density::aquifer::Aquifer::new(density, seed as u64);
            let halo = ORE_COLUMN_HALO;
            let sampler = density.surface_height_sampler(
                x * 16 - halo,
                z * 16 - halo,
                x * 16 + 15 + halo,
                z * 16 + 15 + halo,
            );
            let mut heights = HeightContext::for_chunk(&g, pos, &source, Some(sampler));
            let runs = g.fill_native_sections(pos, &columns, &field, density.min_y(), |p, y| {
                aquifer.substance(p.wx, y, p.wz, || heights.pressure_density(p.wx, y, p.wz))
            });
            (runs, heights)
        };
        let empty = || Chunk::empty_with_geometry(pos, g.air, g.biomes.default.clone(), g.geometry);
        let (packed, mut early) = fill();
        let mut eager = empty();
        eager.sections = packed.into_iter().map(SectionColumns::finish).collect();
        let initial = eager.sections.clone();
        let mut cache = g.ore_column_cache(&eager, &columns, &mut early);
        g.apply_ores_with_cache(
            &mut OreBlocks::Packed(&mut eager),
            &mut cache,
            Some(&biomes),
        );
        let (mut drafts, mut late) = fill();
        let mut sealed = empty();
        let mut cache = g.ore_column_cache(&sealed, &columns, &mut late);
        g.apply_ores_with_cache(
            &mut OreBlocks::Columns(&mut drafts),
            &mut cache,
            Some(&biomes),
        );
        sealed.sections = drafts.into_iter().map(SectionColumns::finish).collect();
        let width = |s: &ChunkSection| s.indices().map_or(1, PackedBitArray::bits_per_entry);
        assert_eq!(sealed.sections.len(), eager.sections.len());
        let mut increases = 0;
        let mut changed = 0;
        for ((base, expected), actual) in initial.iter().zip(&eager.sections).zip(&sealed.sections)
        {
            same_storage(actual, expected);
            increases += usize::from(width(expected) - width(base));
            for y in 0..16 {
                for z in 0..16 {
                    for x in 0..16 {
                        changed += usize::from(base.get(x, y, z) != actual.get(x, y, z));
                    }
                }
            }
        }
        let wire = |c: &Chunk| mc_world::wire::encode_chunk_data(c, registry, &blocks).unwrap();
        let nbt = |c: &Chunk| {
            mc_world::anvil::chunk_nbt::chunk_to_payload(c, &blocks, 0)
                .unwrap()
                .uncompressed_nbt
        };
        assert_eq!(wire(&sealed), wire(&eager));
        assert_eq!(nbt(&sealed), nbt(&eager));
        println!("seed={seed} pos={x},{z} changed={changed} widths={increases}");
        growth += increases;
        cells += changed;
    }
    assert!(cells > 0 && growth > 0);
    println!("ore cells changed={cells} width increases={growth}");
}
