use super::*;

#[test]
fn real_veins_touching_a_corner_survive_anchor_bounds() {
    let mut offsets = [[0; 3]; MAX_ORE_VEIN_SIZE];
    let mut crosses = [false; 4];
    for size in 1..=MAX_ORE_VEIN_SIZE {
        for seed in 0..32 {
            let hash = feature_hash(seed, -1, 12, 1, 0);
            let n = ore_veins::ore_offsets(&mut offsets, hash, size);
            for (x, z, top) in [
                (-16, 0, -17),
                (0, -16, 77),
                (i32::MIN, i32::MAX - 15, i32::MIN),
                (i32::MAX - 15, i32::MIN, i32::MAX - 16),
            ] {
                let bounds = ore_veins::AnchorBounds::new(i64::from(x), i64::from(z), top, size);
                for &[dx, dy, dz] in &offsets[..n] {
                    // Translate this actual offset to touch the highest block
                    // at the corner most distant from the anchor.
                    let ax = i64::from(x + if dx < 0 { 15 } else { 0 }) - i64::from(dx);
                    let az = i64::from(z + if dz < 0 { 15 } else { 0 }) - i64::from(dz);
                    let Some(ay) = top.checked_sub(i32::from(dy)) else {
                        continue;
                    };
                    assert!(
                        bounds.x.contains(&ax) && bounds.z.contains(&az) && ay <= bounds.max_y,
                        "lost offset {dx},{dy},{dz} for size={size}, seed={seed}"
                    );
                    crosses[0] |= ax < i64::from(x);
                    crosses[1] |= ax > i64::from(x + 15);
                    crosses[2] |= az < i64::from(z);
                    crosses[3] |= az > i64::from(z + 15);
                }
            }
        }
    }
    assert!(crosses.into_iter().all(|seen| seen));
}

fn shelf(g: &TerrainGenerator, pos: ChunkPos) -> ([ColumnPlan; 256], Chunk) {
    let mut chunk = Chunk::empty_with_geometry(pos, g.air, g.biomes.default.clone(), g.geometry);
    let columns = std::array::from_fn(|i| {
        let plan = g.plan_column_from_diagnostic(
            pos,
            (i % 16) as u8,
            (i / 16) as u8,
            None,
            TerrainDiagnosticSample {
                surface_y: 8,
                biome: g.biomes.default.clone(),
                vegetation_density: None,
            },
        );
        g.fill_column(&mut chunk, &plan);
        plan
    });
    (columns, chunk)
}

#[test]
#[ignore = "requires the imported vanilla content cache"]
fn sampled_tunnel_across_a_seam_exposes_both_cells_of_the_layer() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/vanilla");
    let blocks =
        BlockRegistry::from_report(&mc_data::blocks::krasnokamen_required_blocks_report()).unwrap();
    let mut g = TerrainGenerator::new(42, Arc::new(blocks));
    g.load_vanilla_worldgen(&root).unwrap();
    // The connected tunnel at x=-512 opens into the east face of this
    // shelf. The other five neighbours of each target are closed.
    let pos = ChunkPos { x: -33, z: -12 };
    let (columns, original) = shelf(&g, pos);
    let rule = OreRule {
        y: YRange::new(-48, -24),
        size: 9,
        discard_chance_on_air_exposure: 0.5,
        ..g.ores.rules()[0].clone()
    };
    let mut offsets = [[0; 3]; MAX_ORE_VEIN_SIZE];
    assert!(ore_veins::ore_offsets(&mut offsets, 0, 9) > 0);
    for y in [-36, -35] {
        let target = [-513, y, -191];
        let anchor = std::array::from_fn(|i| target[i] - i32::from(offsets[0][i]));
        let mut heights = HeightContext::for_chunk(&g, pos, &[], None);
        let mut cache = g.ore_column_cache(&original, &columns, &mut heights);
        // Bit 63 changes the exposure draw from zero to exactly 1/2
        // without changing the 48-bit geometry seed. Repeat on a warm halo.
        for (hash, expected) in [
            (1_u64 << 63, rule.deepslate),
            (0, g.deepslate),
            (0, g.deepslate),
        ] {
            let mut chunk = original.clone();
            g.place_ore_vein(
                &mut ores::OreBlocks::Packed(&mut chunk),
                &mut cache,
                &rule,
                ores::Vein {
                    anchor,
                    hash,
                    size: 9,
                    halo: None,
                },
            );
            assert_eq!(
                chunk.get_block(15, y, 1),
                Some(expected),
                "y={y}, hash={hash}"
            );
        }
    }
}

#[test]
fn overlapping_veins_read_the_last_replacement_even_when_air_is_rock() {
    let pos = ChunkPos { x: -1, z: 0 };
    let mut g = TerrainGenerator::new(42, tests::tiny_registry());
    let (columns, chunk) = shelf(&g, pos);
    let stone = g.stone;
    g.deepslate = g.air;
    let mut heights = HeightContext::for_chunk(&g, pos, &[], None);
    let mut cache = g.ore_column_cache(&chunk, &columns, &mut heights);
    let mut offsets = [[0; 3]; MAX_ORE_VEIN_SIZE];
    assert!(ore_veins::ore_offsets(&mut offsets, 0, 9) > 0);
    let target = [-1, 128, 3];
    let anchor = std::array::from_fn(|i| target[i] - i32::from(offsets[0][i]));
    let mut sections: Vec<_> = (0..g.geometry.section_count())
        .map(|_| mc_world::section::SectionColumns::new(g.air))
        .collect();
    for (normal, deep) in [(g.gravel, stone), (g.water, g.bedrock), (g.bedrock, stone)] {
        let rule = OreRule {
            normal,
            deepslate: deep,
            y: YRange::new(120, 135),
            discard_chance_on_air_exposure: 0.0,
            ..g.ores.rules()[0].clone()
        };
        g.place_ore_vein(
            &mut ores::OreBlocks::Columns(&mut sections),
            &mut cache,
            &rule,
            ores::Vein {
                anchor,
                hash: 0,
                size: 9,
                halo: None,
            },
        );
    }
    let (i, y) = g.geometry.world_y_to_section(target[1]).unwrap();
    let touched = sections.swap_remove(i).finish();
    assert_eq!(touched.get(15, y, 3), g.water);
    assert!(touched.palette().unwrap().contains(&stone));
}

#[test]
fn replaceable_water_floor_and_air_remain_reachable() {
    let pos = ChunkPos { x: -1, z: 0 };
    let mut g = TerrainGenerator::new(42, tests::tiny_registry());
    for (base, lower, upper) in [(g.water, 50, 62), (g.bedrock, -64, -60), (g.air, 120, 135)] {
        g.deepslate = base;
        let rule = OreRule {
            y: YRange::new(lower, upper),
            spacing: OreSpacing::Fixed(8),
            size: 9,
            biomes: BiomeScope::Any,
            discard_chance_on_air_exposure: 0.0,
            ..g.ores.rules()[0].clone()
        };
        let ore = rule.deepslate;
        g.replace_ores(OreRules::new(vec![rule]).unwrap());
        let (columns, mut chunk) = shelf(&g, pos);
        let mut heights = HeightContext::for_chunk(&g, pos, &[], None);
        let mut cache = g.ore_column_cache(&chunk, &columns, &mut heights);
        g.apply_ores_with_cache(&mut ores::OreBlocks::Packed(&mut chunk), &mut cache, None);
        let top = if base == g.bedrock { lower } else { upper };
        assert!(
            (lower..=top)
                .any(|y| (0..16).any(|z| (0..16).any(|x| chunk.get_block(x, y, z) == Some(ore)))),
            "missing replacement for {base:?}"
        );
    }
}

#[test]
#[ignore = "requires the imported vanilla content cache"]
fn crossing_vein_uses_external_anchor_not_destination_biome() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/vanilla");
    let climate = VanillaClimate::new(42, root).unwrap();
    let g = TerrainGenerator::new(42, tests::tiny_registry());
    // For size 9 the receiving offsets in this band occupy one quart:
    // x in [-2,-1], y in [-60,-57] and z in [4,7].
    let x = (-128..=128)
        .map(|cx| cx * 16)
        .find(|&x| climate.sample(x, -57, 6).biome != climate.sample(x - 1, -57, 6).biome)
        .expect("a biome boundary crossing a chunk edge");
    let pos = ChunkPos {
        x: x / 16 - 1,
        z: 0,
    };
    let id = Identifier::parse(climate.sample(x, -57, 6).biome).unwrap();
    let (columns, original) = shelf(&g, pos);
    let run = |biomes| {
        let mut chunk = original.clone();
        let rule = OreRule {
            y: YRange::new(-60, -57),
            biomes,
            discard_chance_on_air_exposure: 0.0,
            ..g.ores.rules()[0].clone()
        };
        let mut heights = HeightContext::for_chunk(&g, pos, &[], None);
        let mut cache = g.ore_column_cache(&chunk, &columns, &mut heights);
        for hash in 0..8 {
            g.place_ore_vein(
                &mut ores::OreBlocks::Packed(&mut chunk),
                &mut cache,
                &rule,
                ores::Vein {
                    anchor: [x, -57, 6],
                    hash,
                    size: 9,
                    halo: Some(&climate),
                },
            );
        }
        let mut placed = Vec::new();
        for y in -60..=-57 {
            for z in 4..8 {
                for lx in 14..16 {
                    if chunk.get_block(lx, y, z) == Some(rule.deepslate) {
                        placed.push((lx, y, z));
                    }
                }
            }
        }
        placed
    };
    let any = run(BiomeScope::Any);
    assert!(!any.is_empty());
    assert_eq!(run(BiomeScope::Only(vec![id.clone()])), any);
    assert!(run(BiomeScope::Except(vec![id])).is_empty());
}
