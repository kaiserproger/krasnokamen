use crate::terrain::{
    BlockRegistry, Chunk, ChunkGenerator, ChunkPos, HeightContext, Heightmap, Identifier,
    SEA_LEVEL, TerrainDiagnosticSample, TerrainGenerator,
};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::io::Write;
use std::sync::{Arc, LazyLock};

static BLOCKS: LazyLock<Arc<BlockRegistry>> = LazyLock::new(|| {
    Arc::new(
        BlockRegistry::from_report(&mc_data::blocks::krasnokamen_required_blocks_report()).unwrap(),
    )
});

// A controlled shoreline through a rare red patch. Use the real column planner,
// retained terrain, vegetation pass and heightmaps, without licensed data.
#[test]
fn red_patch_stops_at_the_waterline_and_grassland() {
    let terrain = TerrainGenerator::new(42, Arc::clone(&BLOCKS));
    let pos = ChunkPos { x: 189, z: -16 };
    let fields = Identifier::parse("minecraft:mushroom_fields").unwrap();
    let plains = Identifier::parse("minecraft:plains").unwrap();
    let mut chunk = Chunk::empty_with_geometry(pos, terrain.air, fields.clone(), terrain.geometry);
    let mut surface = Heightmap::zeroed();
    let columns = std::array::from_fn(|i| {
        let (x, z) = ((i % 16) as u8, (i / 16) as u8);
        let plan = terrain.plan_column_from_diagnostic(
            pos,
            x,
            z,
            None,
            TerrainDiagnosticSample {
                surface_y: if z < 13 { SEA_LEVEL + 1 } else { SEA_LEVEL - 1 },
                biome: if x < 10 {
                    fields.clone()
                } else {
                    plains.clone()
                },
                vegetation_density: Some(1.0),
            },
        );
        terrain.fill_column(&mut chunk, &plan);
        surface.set(
            x,
            z,
            (plan.top_non_air + 1 - terrain.geometry.min_y()) as u32,
        );
        plan
    });
    chunk
        .heightmaps
        .insert("WORLD_SURFACE".into(), surface.clone());
    chunk.heightmaps.insert("MOTION_BLOCKING".into(), surface);
    let sources = columns.each_ref().map(|p| (p.wx, p.wz, p.height));
    let mut heights = HeightContext::for_chunk(&terrain, pos, &sources, None);
    terrain.apply_decorations(&mut chunk, &columns, &mut heights, None);

    let mut exposed_red = 0;
    for p in columns {
        let name = |y| {
            let id = chunk.get_block(p.lx, y, p.lz).unwrap();
            BLOCKS.by_id(id).unwrap().block.id.path()
        };
        if p.lx >= 10 {
            assert_eq!(name(p.height), "grass_block");
        } else if p.lz >= 13 {
            assert_eq!(name(p.height), "dirt");
            assert_eq!(name(p.height + 1), "water");
        } else {
            assert_eq!(name(p.height), "mycelium");
        }
        for y in p.height + 1..=p.height + 13 {
            // The brown giant's centre is on dry soil, but its cap would
            // cross into the plains. Reject the whole shape, not just the rim.
            let block = name(y);
            assert!(!matches!(
                block,
                "mushroom_stem" | "red_mushroom_block" | "brown_mushroom_block"
            ));
            if matches!(block, "red_mushroom" | "brown_mushroom") {
                assert!(p.lx < 10 && p.lz < 13, "spill at {},{y},{}", p.wx, p.wz);
                assert_eq!(name(y - 1), "mycelium");
                // A neighbouring tree can overhang the patch. A small
                // mushroom must neither replace nor raise its canopy height.
                let canopy = (y + 1..=p.height + 13).rev().find(|&h| name(h) != "air");
                let offset = |h| (h + 1 - terrain.geometry.min_y()) as u32;
                let motion = chunk.heightmaps["MOTION_BLOCKING"].get(p.lx, p.lz);
                let world = chunk.heightmaps["WORLD_SURFACE"].get(p.lx, p.lz);
                assert_eq!(motion, offset(canopy.unwrap_or(p.height)));
                assert_eq!(world, offset(canopy.unwrap_or(y)));
                exposed_red += usize::from(block == "red_mushroom" && canopy.is_none());
            }
        }
    }
    assert!(
        exposed_red > 0,
        "rare red patch did not reach the open shore"
    );
}

type Region = BTreeMap<(i32, i32), Chunk>;

// SHA-256 of relative (x,y,z) and canonical block-state strings from two
// complete Java 26.3 caps, seed 12345. Both cross a chunk seam. These are
// shape/skin references, not a claim of matching a Java decoration stream.
fn check_cap(region: &Region, x: i32, top: i32, z: i32, name: &str) -> bool {
    let (radius, depth, expected) = match name {
        // Top (48,93,-171).
        "red_mushroom_block" => (
            2,
            3,
            "1011185a96a21591304abb721b3552b68dc2dd8275bb27350da17d4eb3bc9bfd",
        ),
        // Top (87,120,-159).
        "brown_mushroom_block" => (
            3,
            0,
            "928618a6ff905d1cd4e7e32f8584edf458b35f448bccbd48a4987ea6db2b4844",
        ),
        _ => panic!("stem at {x},{top},{z} ends in {name}"),
    };
    let mut hash = Sha256::new();
    let mut seam = false;
    for dx in -radius..=radius {
        for dy in -depth..=0 {
            for dz in -radius..=radius {
                let (px, pz) = (x + dx, z + dz);
                let key = (px.div_euclid(16), pz.div_euclid(16));
                let Some(chunk) = region.get(&key) else {
                    // We can verify complete footprints only inside this sample.
                    return false;
                };
                let id = chunk
                    .get_block(px.rem_euclid(16) as u8, top + dy, pz.rem_euclid(16) as u8)
                    .unwrap();
                let state = BLOCKS.by_id(id).unwrap();
                if state.block.id.path() != name {
                    continue;
                }
                seam |= key != (x.div_euclid(16), z.div_euclid(16));
                write!(hash, "{dx},{dy},{dz}:{}[", state.block.id).unwrap();
                for (i, (face, value)) in state.properties.iter().enumerate() {
                    if i > 0 {
                        hash.update(b",");
                    }
                    write!(hash, "{face}={value}").unwrap();
                }
                hash.update(b"]\n");
            }
        }
    }
    assert_eq!(
        format!("{:x}", hash.finalize()),
        expected,
        "{name} at {x},{top},{z}"
    );
    seam
}

#[test]
fn generated_islands_have_intact_mushrooms_in_either_chunk_order() {
    let root = std::env::var_os("KRASNOKAMEN_CONTENT_CACHE")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/vanilla")
        });
    // The original two 3x3 land samples, including Java's (3080,69,-376).
    let mut seam = false;
    for (seed, cx, cz) in [(42, 192, -24), (81, 24, 408)] {
        let make = || {
            let mut terrain = TerrainGenerator::new(seed, Arc::clone(&BLOCKS));
            terrain.load_vanilla_worldgen(&root).unwrap();
            terrain
        };
        let terrain = make();
        let mut region = Region::new();
        for z in cz - 1..=cz + 1 {
            for x in cx - 1..=cx + 1 {
                region.insert((x, z), terrain.generate(ChunkPos { x, z }));
            }
        }
        let replay = make();
        let mut caps = [0, 0];
        let mut small = 0;
        let mut submerged = 0;
        for chunk in region.values().rev() {
            let other = replay.generate(chunk.pos);
            for lz in 0..16 {
                for lx in 0..16 {
                    let x = chunk.pos.x * 16 + i32::from(lx);
                    let z = chunk.pos.z * 16 + i32::from(lz);
                    let floor = terrain.diagnostic_sample(x, z).surface_y;
                    let state = |y| BLOCKS.by_id(chunk.get_block(lx, y, lz).unwrap()).unwrap();
                    assert_eq!(state(floor - 1).block.id.path(), "dirt");
                    if floor < SEA_LEVEL - 1 {
                        assert_eq!(state(floor).block.id.path(), "dirt");
                        assert_eq!(state(floor + 1).block.id.path(), "water");
                        eprintln!("submerged seed={seed} at {x},{floor},{z}");
                        submerged += 1;
                    } else {
                        assert_eq!(
                            state(floor).block.id.path(),
                            "mycelium",
                            "{seed}: {x},{floor},{z}"
                        );
                        assert!(
                            state(floor)
                                .properties
                                .iter()
                                .any(|(k, v)| k == "snowy" && v == "false")
                        );
                    }
                    let mut top = floor;
                    for y in floor..terrain.geometry.max_y() {
                        let block = state(y);
                        assert_eq!(
                            other.get_block(lx, y, lz),
                            Some(block.id),
                            "replay at {x},{y},{z}"
                        );
                        if y == floor || block.id == terrain.air {
                            continue;
                        }
                        let name = block.block.id.path();
                        match name {
                            "water" if y < SEA_LEVEL => {}
                            "red_mushroom" | "brown_mushroom" => {
                                assert_eq!(y, floor + 1);
                                small += 1;
                            }
                            "mushroom_stem" => {
                                assert_eq!(block.properties.len(), 6);
                                for (face, value) in &block.properties {
                                    assert_eq!(
                                        value == "true",
                                        !matches!(face.as_str(), "up" | "down")
                                    );
                                }
                                let above = state(y + 1).block.id.path();
                                if above != name {
                                    assert!(matches!(y - floor, 4..=6 | 8 | 10 | 12));
                                    seam |= check_cap(&region, x, y + 1, z, above);
                                    caps[usize::from(above == "red_mushroom_block")] += 1;
                                }
                                top = y;
                            }
                            "red_mushroom_block" | "brown_mushroom_block" => top = y,
                            _ => panic!("foreign decoration {name} at {x},{y},{z}"),
                        }
                    }
                    assert_eq!(chunk.highest_opaque_y(lx, lz), Some(top));
                }
            }
        }
        eprintln!(
            "seed={seed} submerged={submerged} small={small} huge_brown={} huge_red={}",
            caps[0], caps[1]
        );
        assert!(small > 0 && caps.iter().all(|&n| n > 0));
    }
    assert!(seam, "no complete cap crossed a sampled seam");
}
