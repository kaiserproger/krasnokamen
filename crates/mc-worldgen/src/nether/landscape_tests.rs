use super::*;
use std::collections::BTreeSet;

#[path = "landscape/routes.rs"]
mod routes;

fn registry() -> Arc<BlockRegistry> {
    Arc::new(
        BlockRegistry::from_report(&mc_data::blocks::krasnokamen_required_blocks_report()).unwrap(),
    )
}

#[test]
fn warped_fungus_cap_does_not_replace_a_ledge_under_roots() {
    let generator = NetherGenerator::new(1234, registry());
    // Find a real cap crossing two adjacent root sites at the chunk edge.
    // The control must actually fill both contested cells, not merely pass
    // nearby. Select the fixture before introducing the ledge.
    let (pos, x, y, z, support) = (-24..=24)
        .flat_map(|cz| (-24..=24).map(move |cx| ChunkPos { x: cx, z: cz }))
        .filter(|p| generator.biome_index(p.x * 16 + 8, p.z * 16 + 8) == 2)
        .find_map(|pos| cap_over_root_sites(&generator, pos))
        .expect("warped canopy crossing a root-bearing edge");
    let mut chunk = Chunk::empty_with_geometry(
        pos,
        generator.air,
        generator.biomes[0].clone(),
        generator.geometry,
    );
    generator.fill_landscape(&mut chunk);
    // A two-block cantilever, supported from the side outside the cap.
    // Filling directly beneath the wart would also cut a stem or lamp.
    for h in (NETHER_LAVA_LEVEL..=y).rev() {
        if chunk.get_block(support, h, z) != Some(generator.air) {
            break;
        }
        let _ = chunk.set_block(support, h, z, generator.netherrack);
    }
    for lx in [x, x + 1] {
        assert_eq!(chunk.get_block(lx, y, z), Some(generator.air));
        let _ = chunk.set_block(lx, y, z, generator.palette.nylium[1]);
    }
    generator.decorate_reserved(&mut chunk, &[]);
    let inside = if z == 0 { 2 } else { 13 };
    assert_eq!(
        chunk.get_block(x, y, inside),
        Some(generator.palette.wart[1])
    );
    for lx in [x, x + 1] {
        assert_eq!(
            chunk.get_block(lx, y + 1, z),
            Some(generator.palette.roots[1])
        );
        assert_eq!(chunk.get_block(lx, y, z), Some(generator.palette.nylium[1]));
    }
}

fn cap_over_root_sites(g: &NetherGenerator, pos: ChunkPos) -> Option<(ChunkPos, u8, i32, u8, u8)> {
    let control = g.generate(pos);
    let wart = Some(g.palette.wart[1]);
    for (z, inside) in [(0u8, 2), (15, 13)] {
        let wz = pos.z * 16 + i32::from(z);
        for x in 1..14 {
            for y in 33..117 {
                if control.get_block(x, y, inside) == wart
                    && control.get_block(x, y, z.midpoint(inside)) == wart
                    && [x, x + 1].into_iter().all(|lx| {
                        let wx = pos.x * 16 + i32::from(lx);
                        control.get_block(lx, y, z) == wart
                            && control.get_block(lx, y + 1, z) == Some(g.air)
                            && g.biome_index(wx, wz) == 2
                            && (1..=4).contains(&(g.hash(wx, y, wz, 0x504c414e54) % 13))
                    })
                    && let Some(support) = [x - 1, x + 2].into_iter().find(|&sx| {
                        let wx = pos.x * 16 + i32::from(sx);
                        g.floor(wx, wz).is_some_and(|base| {
                            base < y
                                && (base + 1..=y)
                                    .all(|h| control.get_block(sx, h, z) == Some(g.air))
                        })
                    })
                {
                    return Some((pos, x, y, z, support));
                }
            }
        }
    }
    None
}

#[test]
fn all_five_nether_biomes_are_reachable() {
    let generator = NetherGenerator::new(1234, registry());
    let mut biomes = BTreeSet::new();
    for x in -12..=12 {
        for z in -12..=12 {
            biomes.insert(
                generator
                    .noise_biome(x * 128, 64, z * 128)
                    .unwrap()
                    .to_string(),
            );
        }
    }
    assert_eq!(
        biomes.len(),
        5,
        "Nether must not be a single wastes biome: {biomes:?}"
    );
}

#[test]
fn terrain_contains_stacked_caverns_not_one_height_field() {
    let generator = NetherGenerator::new(1234, registry());
    let mut stacked = false;
    for cx in -2..=2 {
        let chunk = generator.generate(ChunkPos {
            x: cx * 9,
            z: cx * 7,
        });
        for x in 0..16 {
            for z in 0..16 {
                let openings = (10..120)
                    .filter(|&y| {
                        chunk.get_block(x, y, z) == Some(generator.air)
                            && chunk.get_block(x, y - 1, z) != Some(generator.air)
                    })
                    .count();
                stacked |= openings >= 2;
            }
        }
    }
    assert!(stacked, "no column contains multiple cavern floors");
}

#[test]
fn shore_transects_have_walkable_dry_anchors_and_open_lava_basins() {
    let blocks = registry();
    let mut longest_walk = 0;
    let mut longest_basin = 0;
    for seed in [81, 1234, 712816] {
        let g = NetherGenerator::new(seed, blocks.clone());
        let mut previous = None;
        let (mut walk, mut basin) = (0, 0);
        for cx in -4..4 {
            let mut chunk = Chunk::empty_with_geometry(
                ChunkPos { x: cx, z: 0 },
                g.air,
                g.biomes[0].clone(),
                g.geometry,
            );
            g.fill_landscape(&mut chunk);
            for x in 0..16 {
                let wx = cx * 16 + i32::from(x);
                let at = |y| chunk.get_block(x, y, 0).unwrap();
                let ground = (33..90).rev().find(|&y| {
                    at(y) != g.air && at(y) != g.lava && (1..=10).all(|dy| at(y + dy) == g.air)
                });
                assert_eq!(g.floor(wx, 0), ground, "seed={seed} x={wx}");
                if let Some(y) = ground {
                    assert_ne!(at(y), g.palette.magma);
                    let biome = g.biome_index(wx, 0);
                    if matches!(biome, 1 | 2) {
                        assert_eq!(at(y), g.palette.nylium[biome - 1]);
                    }
                    walk = if previous.is_some_and(|last| y.abs_diff(last) <= 1) {
                        walk + 1
                    } else {
                        1
                    };
                    longest_walk = longest_walk.max(walk);
                }
                previous = ground;
                let open = at(31) == g.lava && (32..52).all(|y| at(y) == g.air);
                basin = if open { basin + 1 } else { 0 };
                longest_basin = longest_basin.max(basin);
            }
        }
    }
    assert!(longest_walk > 16, "no continuous walk across a chunk edge");
    assert!(longest_basin > 16, "no open channel across a chunk edge");
}

#[test]
fn mixed_negative_chunk_keeps_quart_center_biomes_at_every_height() {
    let generator = NetherGenerator::new(1234, registry());
    let pos = ChunkPos { x: -5, z: 1 };
    let chunk = generator.generate(pos);
    assert_ne!(
        chunk.biomes[0].get(0, 0, 0),
        chunk.biomes[0].get(3, 0, 3),
        "the sampled quart grid must straddle a biome transition"
    );
    for (section_y, section) in chunk.biomes.iter().enumerate() {
        for z in 0..4u8 {
            for x in 0..4u8 {
                let wx = pos.x * 16 + i32::from(x) * 4 + 2;
                let wz = pos.z * 16 + i32::from(z) * 4 + 2;
                for y in 0..4u8 {
                    let wy = section_y as i32 * 16 + i32::from(y) * 4 + 2;
                    let expected = generator.noise_biome(wx, wy, wz).unwrap();
                    assert_eq!(section.get(x, y, z), &expected, "quart at {wx},{wy},{wz}");
                }
            }
        }
    }
}

#[test]
fn basalt_cave_decoration_prefers_spike_and_requires_exposed_basalt() {
    let generator = NetherGenerator::new(1234, registry());
    let mut chunk = Chunk::empty_with_geometry(
        ChunkPos { x: 6, z: 0 },
        generator.air,
        generator.biomes[0].clone(),
        generator.geometry,
    );
    let basalt = generator.palette.basalt;
    let netherrack = generator.netherrack;
    // The first column is eligible for spike and magma; the rest exercise
    // magma, a wrong ground block and a covered floor, respectively.
    for (x, y, state) in [
        (4, 37, basalt),
        (4, 39, netherrack),
        (6, 33, basalt),
        (5, 33, netherrack),
        (9, 33, basalt),
        (9, 34, netherrack),
    ] {
        let _ = chunk.set_block(x, y, 8, state);
    }
    generator.decorate_reserved(&mut chunk, &[]);
    for (x, y, expected) in [
        (4, 37, basalt),
        (4, 38, basalt),
        (4, 39, netherrack),
        (6, 33, generator.palette.magma),
        (5, 33, netherrack),
        (5, 34, generator.air),
        (9, 33, basalt),
        (9, 34, netherrack),
    ] {
        assert_eq!(chunk.get_block(x, y, 8), Some(expected), "at {x},{y},8");
    }

    // The same spike would close the passage under a low glowstone fork.
    // The magma site is now the inclusive upper corner of a reserved approach.
    for (x, y, state) in [
        (4, 38, generator.air),
        (4, 39, generator.air),
        (4, 40, generator.palette.glowstone),
        (4, 41, netherrack),
        (6, 33, basalt),
    ] {
        chunk.set_block(x, y, 8, state).unwrap();
    }
    generator.decorate_reserved(&mut chunk, &[([101, 7], [102, 8])]);
    assert_eq!(chunk.get_block(4, 38, 8), Some(generator.air));
    assert_eq!(chunk.get_block(4, 39, 8), Some(generator.air));
    assert_eq!(chunk.get_block(4, 40, 8), Some(generator.palette.glowstone));
    assert_eq!(chunk.get_block(6, 33, 8), Some(basalt));
}
