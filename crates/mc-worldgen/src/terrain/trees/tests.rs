use crate::terrain::{
    BlockRegistry, Chunk, ChunkPos, ColumnPlan, HeightContext, Heightmap, Identifier, SEA_LEVEL,
    TerrainDiagnosticSample, TerrainGenerator, TreeRule,
};
use mc_world::plant_rules_26_1_2::leaf_distance_from_state;
use std::sync::{Arc, LazyLock};

fn generator() -> TerrainGenerator {
    static BLOCKS: LazyLock<Arc<BlockRegistry>> = LazyLock::new(|| {
        Arc::new(
            BlockRegistry::from_report(&mc_data::blocks::krasnokamen_required_blocks_report())
                .unwrap(),
        )
    });
    TerrainGenerator::new(81, Arc::clone(&BLOCKS))
}

// One eligible site, two blocks from both edges. Keep real column hashes,
// terrain materials, spacing admission, leaf resolution and heightmap refresh.
fn grove(g: &TerrainGenerator, biome: &Identifier, pos: ChunkPos) -> (Chunk, ColumnPlan) {
    let height = if biome.path() == "mangrove_swamp" {
        SEA_LEVEL - 1
    } else {
        SEA_LEVEL + 8
    };
    let shore = Identifier::parse("minecraft:beach").unwrap();
    let mut chunk = Chunk::empty_with_geometry(pos, g.air, shore.clone(), g.geometry);
    chunk
        .heightmaps
        .insert("WORLD_SURFACE".into(), Heightmap::zeroed());
    let center = 13 * 16 + 2;
    let columns = std::array::from_fn(|index| {
        let column = g.plan_column_from_diagnostic(
            pos,
            (index % 16) as u8,
            (index / 16) as u8,
            None,
            TerrainDiagnosticSample {
                surface_y: height,
                biome: if index == center {
                    biome.clone()
                } else {
                    shore.clone()
                },
                vegetation_density: Some(1.0),
            },
        );
        chunk.set_block(column.lx, height, column.lz, column.surface);
        if column.top_non_air > height {
            chunk.set_block(column.lx, height + 1, column.lz, g.water);
        }
        column
    });
    let heights = columns.each_ref().map(|p| (p.wx, p.wz, p.height));
    let mut context = HeightContext::for_chunk(g, pos, &heights, None);
    g.apply_decorations(&mut chunk, &columns, &mut context, None);
    (chunk, columns[center].clone())
}

#[derive(Default)]
struct Silhouette {
    elbows: usize,
    layers: usize,
    wide: Vec<i32>,
    bush: bool,
}

fn silhouette(g: &TerrainGenerator, chunk: &Chunk, plan: &ColumnPlan, wood: &str) -> Silhouette {
    let mut shape = Silhouette::default();
    let base = plan.height + 1;
    let state = |x, y, z| g.blocks.by_id(chunk.get_block(x, y, z).unwrap()).unwrap();
    let axis = |x, y, z| {
        state(x, y, z)
            .properties
            .iter()
            .find(|(k, _)| k == "axis")
            .map(|(_, v)| v.as_str())
    };
    if wood == "mangrove" {
        assert_eq!(
            chunk.get_block(plan.lx, plan.height, plan.lz),
            g.decorations.muddy_mangrove_roots
        );
        assert_eq!(
            chunk.get_block(plan.lx, base, plan.lz),
            g.decorations.wet_mangrove_roots
        );
    } else {
        assert_eq!(axis(plan.lx, base, plan.lz), Some("y"));
    }
    shape.bush = wood == "jungle" && axis(plan.lx, base + 1, plan.lz).is_none();
    let mut logs = 0;
    for y in base..=base + 13 {
        let mut width: Option<u8> = None;
        for z in 0..16u8 {
            for x in 0..16u8 {
                let block = state(x, y, z);
                let name = block.block.id.path();
                let radius = x.abs_diff(plan.lx).max(z.abs_diff(plan.lz));
                if let Some(species) = name.strip_suffix("_log") {
                    logs += 1;
                    assert_eq!(species, wood);
                    if radius == 0 || state(x, y - 1, z).block.id == block.block.id {
                        assert_eq!(axis(x, y, z), Some("y"));
                    } else {
                        assert_eq!(x.abs_diff(plan.lx) + z.abs_diff(plan.lz), 1);
                        assert_eq!(state(plan.lx, y, plan.lz).block.id, block.block.id);
                        assert_eq!(axis(x, y, z), Some(if x == plan.lx { "z" } else { "x" }));
                        assert_eq!(axis(x, y + 1, z), Some("y"), "missing upturned tip");
                        shape.elbows += 1;
                    }
                } else if let Some(species) = name.strip_suffix("_leaves") {
                    assert_eq!(species, if shape.bush { "oak" } else { wood });
                    assert!(radius <= 2);
                    width = Some(width.unwrap_or(0).max(radius));
                    assert!(
                        block
                            .properties
                            .iter()
                            .any(|(k, v)| k == "persistent" && v == "false")
                    );
                    let distance = leaf_distance_from_state(&g.blocks, block.id);
                    assert!(
                        (1..=6).contains(&distance),
                        "unsupported leaf at {x},{y},{z}"
                    );
                    if (y + 1..=base + 13).all(|above| chunk.get_block(x, above, z) == Some(g.air))
                    {
                        assert_eq!(chunk.highest_opaque_y(x, z), Some(y));
                        assert_eq!(
                            chunk.heightmaps["WORLD_SURFACE"].get(x, z),
                            (y + 1 - g.geometry.min_y()) as u32
                        );
                    }
                }
            }
        }
        if let Some(radius) = width {
            shape.layers += 1;
            if radius == 2 {
                shape.wide.push(y);
            }
        }
    }
    assert!(
        logs > 0 && shape.layers >= 3,
        "incomplete {wood} at {:?}",
        chunk.pos
    );
    shape
}

#[test]
fn decorated_tree_silhouettes_vary_beyond_height_and_keep_live_leaf_support() {
    let mut g = generator();
    for (name, wood) in [
        ("minecraft:plains", "oak"),
        ("minecraft:birch_forest", "birch"),
        ("minecraft:taiga", "spruce"),
        ("minecraft:jungle", "jungle"),
        ("minecraft:savanna", "acacia"),
        ("minecraft:mangrove_swamp", "mangrove"),
    ] {
        let biome = Identifier::parse(name).unwrap();
        g.define_tree_rule(biome.clone(), TreeRule::new(1, -1.0).unwrap())
            .unwrap();
        let shapes: Vec<_> = (-16..16)
            .map(|x| {
                let (chunk, plan) = grove(&g, &biome, ChunkPos { x, z: -3 });
                silhouette(&g, &chunk, &plan, wood)
            })
            .collect();
        let has_arms = |n| shapes.iter().any(|s| !s.bush && s.elbows == n);
        match wood {
            "oak" | "mangrove" => assert!(has_arms(0) && has_arms(2), "{wood} forks"),
            "acacia" => assert!(has_arms(1) && has_arms(2), "bent and forked parasols"),
            "birch" => {
                assert!(shapes.iter().any(|s| s.wide.is_empty()), "slender birch");
                assert!(shapes.iter().any(|s| s.wide.len() >= 2), "round birch");
            }
            "spruce" => {
                assert!(shapes.iter().any(|s| s.layers <= 4), "high pine tuft");
                assert!(
                    shapes
                        .iter()
                        .any(|s| s.wide.windows(2).any(|pair| pair[1] - pair[0] > 1)),
                    "separate spruce skirts"
                );
            }
            "jungle" => {
                assert!(has_arms(0) && has_arms(1), "high jungle side crown");
                assert!(shapes.iter().any(|s| s.bush && s.wide.is_empty()));
                assert!(shapes.iter().any(|s| s.bush && !s.wide.is_empty()));
            }
            _ => unreachable!(),
        }
    }
}

#[test]
fn neighbouring_groves_replay_identically_in_reverse_order() {
    let biome = Identifier::parse("minecraft:savanna").unwrap();
    let configured = || {
        let mut g = generator();
        g.define_tree_rule(biome.clone(), TreeRule::new(1, -1.0).unwrap())
            .unwrap();
        g
    };
    let west = ChunkPos { x: -1, z: 0 };
    let east = ChunkPos { x: 0, z: 0 };
    let first = configured();
    let (left, _) = grove(&first, &biome, west);
    let (right, _) = grove(&first, &biome, east);
    let other = configured();
    for (pos, expected) in [(east, right), (west, left)] {
        let (actual, plan) = grove(&other, &biome, pos);
        assert_eq!(
            actual.get_block(plan.lx, plan.height + 1, plan.lz),
            other.decorations.acacia_log
        );
        for z in 0..16 {
            for x in 0..16 {
                for y in plan.height..=plan.height + 8 {
                    assert_eq!(
                        actual.get_block(x, y, z),
                        expected.get_block(x, y, z),
                        "order-dependent tree at {pos:?} ({x},{y},{z})"
                    );
                }
            }
        }
    }
}

#[test]
fn obstructed_tree_never_leaves_a_stump_or_replaces_a_neighbour() {
    let mut g = generator();
    let biome = Identifier::parse("minecraft:savanna").unwrap();
    g.define_tree_rule(biome.clone(), TreeRule::new(1, -1.0).unwrap())
        .unwrap();
    let pos = ChunkPos { x: -2, z: 1 };
    let (tree, plan) = grove(&g, &biome, pos);
    let blocks = g.tree_blocks_for_biome(&biome).unwrap();
    let part = |suffix: &str| {
        (plan.height + 2..=plan.height + 8)
            .find_map(|y| {
                (plan.lz - 2..=plan.lz + 2).find_map(|z| {
                    (plan.lx - 2..=plan.lx + 2).find_map(|x| {
                        let id = tree.get_block(x, y, z)?;
                        ((x, z) != (plan.lx, plan.lz)
                            && g.blocks.by_id(id)?.block.id.path().ends_with(suffix))
                        .then_some((x, y, z))
                    })
                })
            })
            .unwrap()
    };
    for ((x, y, z), blocker) in [
        (part("_log"), g.stone),
        (part("_leaves"), g.stone),
        ((plan.lx + 1, plan.height + 2, plan.lz), blocks.log),
    ] {
        let mut chunk = Chunk::empty_with_geometry(pos, g.air, biome.clone(), g.geometry);
        chunk.set_block(plan.lx, plan.height, plan.lz, plan.surface);
        chunk.set_block(x, y, z, blocker);
        let mut touched = [None; 256];
        let mut leaves = Vec::new();
        assert!(!g.place_tree(
            &mut chunk,
            &plan,
            Some(blocks),
            &mut touched,
            &mut leaves,
            None
        ));
        assert_eq!(chunk.get_block(x, y, z), Some(blocker));
        assert_eq!(
            chunk.get_block(plan.lx, plan.height + 1, plan.lz),
            Some(g.air)
        );
        assert!(leaves.is_empty() && touched.iter().all(Option::is_none));
    }
}

#[test]
fn tree_placement_rejects_unrootable_soil_and_incomplete_footprints() {
    let g = generator();
    let pos = ChunkPos { x: 0, z: 0 };
    let biome = Identifier::parse("minecraft:plains").unwrap();
    let blocks = g.tree_blocks_for_biome(&biome);
    for (x, z, height, soil, accepted) in [
        (2, 13, SEA_LEVEL + 1, g.grass_block, true),
        (1, 13, SEA_LEVEL + 1, g.grass_block, false),
        (2, 14, SEA_LEVEL + 1, g.grass_block, false),
        (2, 13, SEA_LEVEL + 1, g.sand, false),
        (2, 13, g.geometry.max_y() - 5, g.grass_block, false),
    ] {
        let mut plan = g.plan_column_from_diagnostic(
            pos,
            x,
            z,
            None,
            TerrainDiagnosticSample {
                surface_y: height,
                biome: biome.clone(),
                vegetation_density: Some(1.0),
            },
        );
        plan.surface = soil;
        let mut chunk = Chunk::empty_with_geometry(pos, g.air, biome.clone(), g.geometry);
        chunk.set_block(x, height, z, soil);
        let mut leaves = Vec::new();
        assert_eq!(
            g.place_tree(
                &mut chunk,
                &plan,
                blocks,
                &mut [None; 256],
                &mut leaves,
                None
            ),
            accepted
        );
        assert_eq!(chunk.get_block(x, height, z), Some(soil));
        assert_eq!(
            chunk.get_block(x, height + 1, z),
            Some(if accepted { blocks.unwrap().log } else { g.air })
        );
        assert_eq!(leaves.is_empty(), !accepted);
    }
}
