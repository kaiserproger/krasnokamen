//! Consumer-visible checks for the melon patches, bamboo thickets and
//! natural bee nests in `decorations.rs`: real generated chunks, real
//! block states and block-entity bytes, no source-text assertions.

use super::*;
use mc_data::blocks::{BlockReport, BlockStateReport};
use mc_world::BlockPos;
use std::collections::BTreeMap;

/// The tiny test registry plus the multi-state blocks this module needs:
/// melon, bamboo (age/leaves/stage variants) and bee_nest (four facings).
fn decorations_registry() -> Arc<BlockRegistry> {
    fn single(id: u32, name: &str) -> BlockReport {
        BlockReport {
            id: Identifier::parse(name).unwrap(),
            properties: BTreeMap::new(),
            states: vec![BlockStateReport {
                id,
                default: true,
                properties: BTreeMap::new(),
            }],
        }
    }
    fn state(id: u32, default: bool, properties: &[(&str, &str)]) -> BlockStateReport {
        BlockStateReport {
            id,
            default,
            properties: properties
                .iter()
                .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
                .collect(),
        }
    }

    let names = [
        "minecraft:air",
        "minecraft:bedrock",
        "minecraft:stone",
        "minecraft:dirt",
        "minecraft:grass_block",
        "minecraft:sand",
        "minecraft:water",
        "minecraft:lava",
        "minecraft:deepslate",
        "minecraft:coal_ore",
        "minecraft:iron_ore",
        "minecraft:copper_ore",
        "minecraft:deepslate_coal_ore",
        "minecraft:deepslate_iron_ore",
        "minecraft:deepslate_copper_ore",
        "minecraft:gold_ore",
        "minecraft:redstone_ore",
        "minecraft:diamond_ore",
        "minecraft:lapis_ore",
        "minecraft:emerald_ore",
        "minecraft:deepslate_gold_ore",
        "minecraft:deepslate_redstone_ore",
        "minecraft:deepslate_diamond_ore",
        "minecraft:deepslate_lapis_ore",
        "minecraft:deepslate_emerald_ore",
        "minecraft:stone_bricks",
        "minecraft:oak_log",
        "minecraft:oak_leaves",
        "minecraft:short_grass",
        "minecraft:dandelion",
        "minecraft:poppy",
        "minecraft:pumpkin",
        "minecraft:sugar_cane",
        "minecraft:cactus",
        "minecraft:red_sand",
        "minecraft:gravel",
        "minecraft:podzol",
        "minecraft:snow_block",
        "minecraft:birch_log",
        "minecraft:birch_leaves",
        "minecraft:seagrass",
        "minecraft:kelp",
        "minecraft:kelp_plant",
        "minecraft:acacia_log",
        "minecraft:acacia_leaves",
        "minecraft:melon",
    ];
    let mut report: Vec<BlockReport> = names
        .iter()
        .enumerate()
        .map(|(id, name)| single(id as u32, name))
        .collect();
    let next = report.len() as u32;
    report.push(BlockReport {
        id: Identifier::parse("minecraft:bamboo").unwrap(),
        properties: BTreeMap::from([
            ("age".to_owned(), vec!["0".to_owned(), "1".to_owned()]),
            (
                "leaves".to_owned(),
                vec!["none".to_owned(), "small".to_owned(), "large".to_owned()],
            ),
            ("stage".to_owned(), vec!["0".to_owned(), "1".to_owned()]),
        ]),
        states: vec![
            state(
                next,
                true,
                &[("age", "0"), ("leaves", "none"), ("stage", "0")],
            ),
            state(
                next + 1,
                false,
                &[("age", "0"), ("leaves", "small"), ("stage", "0")],
            ),
            state(
                next + 2,
                false,
                &[("age", "1"), ("leaves", "large"), ("stage", "0")],
            ),
        ],
    });
    let nest_base = next + 3;
    report.push(BlockReport {
        id: Identifier::parse("minecraft:bee_nest").unwrap(),
        properties: BTreeMap::from([
            (
                "facing".to_owned(),
                vec![
                    "north".to_owned(),
                    "south".to_owned(),
                    "west".to_owned(),
                    "east".to_owned(),
                ],
            ),
            (
                "honey_level".to_owned(),
                (0..=5).map(|level| level.to_string()).collect(),
            ),
        ]),
        states: ["north", "south", "west", "east"]
            .iter()
            .enumerate()
            .map(|(index, facing)| {
                state(
                    nest_base + index as u32,
                    index == 0,
                    &[("facing", facing), ("honey_level", "0")],
                )
            })
            .collect(),
    });
    Arc::new(BlockRegistry::from_report(&report).unwrap())
}

fn melon_eligible(generator: &TerrainGenerator, plan: &ColumnPlan) -> bool {
    // Vanilla patch_melon predicate: jungle biomes only, grass_block below.
    generator.biomes.jungle.contains(&plan.biome) && plan.surface == generator.grass_block
}

/// First chunk whose centre column plan satisfies `pick`, searched on a
/// coarse chunk grid at plan level (no chunks are generated for the search).
/// Plan biomes are the production truth at real surface heights, unlike a
/// selector probe at sea level.
fn find_plan_origin(
    generator: &TerrainGenerator,
    pick: impl Fn(&ColumnPlan) -> bool,
) -> Option<ChunkPos> {
    for chunk_x in (-160..=160).step_by(4) {
        for chunk_z in (-160..=160).step_by(4) {
            let pos = ChunkPos {
                x: chunk_x,
                z: chunk_z,
            };
            if pick(&generator.plan_column(pos, 8, 8, None)) {
                return Some(pos);
            }
        }
    }
    None
}

/// Chunk offsets tried, in order, around a biome point when hunting for a
/// decoration that only some chunks of the biome happen to roll.
const NEIGHBOUR_OFFSETS: [(i32, i32); 13] = [
    (0, 0),
    (1, 0),
    (-1, 0),
    (0, 1),
    (0, -1),
    (1, 1),
    (-1, -1),
    (1, -1),
    (-1, 1),
    (2, 0),
    (0, 2),
    (-2, 0),
    (0, -2),
];

#[test]
fn melons_grow_only_in_jungle_patches_never_on_plains() {
    let registry = decorations_registry();
    let generator = TerrainGenerator::new(42, Arc::clone(&registry));
    let melon = generator.decorations.melon.expect("melon state");

    let count_melons = |generator: &TerrainGenerator, chunk: &Chunk, pos: ChunkPos| {
        let mut found = 0usize;
        let mut misplaced = 0usize;
        for lz in 0..16u8 {
            for lx in 0..16u8 {
                let plan = generator.plan_column(pos, lx, lz, None);
                if chunk.get_block(lx, plan.height + 1, lz) == Some(melon) {
                    found += 1;
                    misplaced += usize::from(!melon_eligible(generator, &plan));
                }
            }
        }
        (found, misplaced)
    };

    // Positive: find patch-centre columns by plan alone around a
    // selector-found jungle point, then generate only those chunks (a tree
    // or bamboo roll on the centre column can still veto one patch).
    let origin = find_plan_origin(&generator, |plan| plan.biome.path() == "jungle")
        .expect("plan scan should reach a jungle chunk in range");
    let mut candidates: Vec<ChunkPos> = Vec::new();
    let mut jungle_columns = 0usize;
    let mut centre_hits = 0usize;
    'plans: for radius in 0..=6_i32 {
        for dz in -radius..=radius {
            for dx in -radius..=radius {
                let pos = ChunkPos {
                    x: origin.x + dx,
                    z: origin.z + dz,
                };
                for lz in 2..=13u8 {
                    for lx in 2..=13u8 {
                        let plan = generator.plan_column(pos, lx, lz, None);
                        jungle_columns += usize::from(plan.biome.path() == "jungle");
                        if melon_eligible(&generator, &plan)
                            && plan.biome.path() != "sparse_jungle"
                            && plan.hash.is_multiple_of(2047)
                        {
                            centre_hits += 1;
                            if !candidates.contains(&pos) {
                                candidates.push(pos);
                            }
                        }
                    }
                }
                if candidates.len() >= 24 {
                    break 'plans;
                }
            }
        }
    }
    assert!(
        !candidates.is_empty(),
        "plan scan should find melon patch centres near the jungle chunk \
         (jungle_columns={jungle_columns}, centre_hits={centre_hits})"
    );
    let mut patch_pos: Option<ChunkPos> = None;
    let mut patch_count = 0usize;
    for pos in candidates {
        let (found, misplaced) = count_melons(&generator, &generator.generate(pos), pos);
        assert_eq!(misplaced, 0, "melon patch leaked outside jungle grass");
        if found > 0 {
            patch_pos = Some(pos);
            patch_count = found;
            break;
        }
    }
    let pos = patch_pos.expect("jungle neighbourhood should roll a melon patch");
    assert!(
        patch_count >= 2,
        "melons grow in patches, not singletons (found {patch_count})"
    );

    // Deterministic: regenerating yields the identical patch count.
    let (again, _) = count_melons(&generator, &generator.generate(pos), pos);
    assert_eq!(again, patch_count, "melon patch must be seed-deterministic");

    // Negative control: a plains chunk (vanilla patch_pumpkin country, no
    // ground melons) must contain none at all.
    let pos = find_plan_origin(&generator, |plan| plan.biome.path() == "plains")
        .expect("plan scan should reach a plains chunk in range");
    let (found, _) = count_melons(&generator, &generator.generate(pos), pos);
    assert_eq!(found, 0, "plains must not grow ground melons");
}

#[test]
fn bamboo_jungle_grows_full_height_stalks_sparse_jungle_none() {
    let registry = decorations_registry();
    let generator = TerrainGenerator::new(42, Arc::clone(&registry));
    let bottom = generator.decorations.bamboo.expect("bamboo state");
    let mid = generator.decorations.bamboo_mid.expect("bamboo mid state");
    let top = generator.decorations.bamboo_top.expect("bamboo top state");
    let family = [bottom, mid, top];

    let stalk_height = |chunk: &Chunk, plan: &ColumnPlan| {
        let mut height = 0_i32;
        while height < 20
            && family.contains(
                &chunk
                    .get_block(plan.lx, plan.height + 1 + height, plan.lz)
                    .unwrap_or(generator.air),
            )
        {
            height += 1;
        }
        height
    };
    // (chunk, full stalks, bamboo bases on sparse_jungle columns)
    let scan = |pos: ChunkPos| {
        let chunk = generator.generate(pos);
        let mut stalks = 0usize;
        let mut misplaced = 0usize;
        for lz in 0..16u8 {
            for lx in 0..16u8 {
                let plan = generator.plan_column(pos, lx, lz, None);
                let height = stalk_height(&chunk, &plan);
                if height > 0 {
                    misplaced += usize::from(plan.biome.path() == "sparse_jungle");
                    if height >= 6 && chunk.get_block(lx, plan.height + height, lz) == Some(top) {
                        stalks += 1;
                    }
                }
            }
        }
        (chunk, stalks, misplaced)
    };

    // Positive: dense bamboo only where vanilla puts it.
    let origin = find_plan_origin(&generator, |plan| plan.biome.path() == "bamboo_jungle")
        .expect("plan scan should reach a bamboo jungle chunk in range");
    let mut found: Option<(ChunkPos, usize)> = None;
    let mut jungle_columns = 0usize;
    for (dx, dz) in NEIGHBOUR_OFFSETS {
        let pos = ChunkPos {
            x: origin.x + dx,
            z: origin.z + dz,
        };
        let (_, stalks, misplaced) = scan(pos);
        assert_eq!(misplaced, 0, "bamboo grew on a sparse_jungle column");
        if stalks > 0 {
            found = Some((pos, stalks));
            break;
        }
        jungle_columns += (0..16u8)
            .map(|lz| {
                (0..16u8)
                    .filter(|&lx| {
                        generator.plan_column(pos, lx, lz, None).biome.path() == "bamboo_jungle"
                    })
                    .count()
            })
            .sum::<usize>();
    }
    let (pos, stalks) = found.unwrap_or_else(|| {
        panic!("bamboo jungle neighbourhood should grow stalks (bamboo_jungle_columns={jungle_columns})")
    });
    assert!(stalks > 0, "bamboo jungle should grow full stalks");

    // Deterministic: regenerating yields the same stalk count.
    let (_, again, _) = scan(pos);
    assert_eq!(again, stalks, "bamboo must be seed-deterministic");

    // Negative control: sparse_jungle carries no bamboo in vanilla.
    let pos = find_plan_origin(&generator, |plan| plan.biome.path() == "sparse_jungle")
        .expect("plan scan should reach a sparse jungle chunk in range");
    let (_, stalks, misplaced) = scan(pos);
    assert_eq!(misplaced, 0, "sparse_jungle grew bamboo");
    assert_eq!(stalks, 0, "sparse_jungle grew full bamboo stalks");
}

#[test]
fn natural_bee_nests_hang_beside_intact_trunks_with_bees_and_clear_entrance() {
    let registry = decorations_registry();
    let nests: Vec<BlockStateId> = generator_nest_states(&registry);
    assert_eq!(nests.len(), 4, "all four nest facings should resolve");
    let generator = TerrainGenerator::new(42, Arc::clone(&registry));
    let logs = [
        generator.decorations.oak_log,
        generator.decorations.forest_log,
    ];

    // Plan-level candidates only: oak/birch tree columns (base spacing or
    // grove roll plus vegetation density) that also pass the nest roll,
    // searched in a single-pass square around a plan-verified temperate
    // forest chunk (seed 42's origin region is savanna, where no nest-
    // eligible tree grows). Only candidate chunks generate.
    let origin = find_plan_origin(&generator, |plan| {
        generator.biomes.temperate_forest.contains(&plan.biome)
    })
    .or_else(|| {
        find_plan_origin(&generator, |plan| {
            generator.biomes.grassland.contains(&plan.biome)
        })
    })
    .expect("plan scan should reach a temperate forest or grassland chunk in range");
    let mut candidates: Vec<(ChunkPos, u8, u8)> = Vec::new();
    let mut tree_roll_columns = 0usize;
    let mut nest_roll_columns = 0usize;
    let mut scanned_columns = 0usize;
    let mut oak_birch_columns = 0usize;
    let mut spacing_columns = 0usize;
    let mut density_columns = 0usize;
    let mut biome_buckets = [0usize; 7];
    'plans: for dz in -16_i32..=16 {
        for dx in -16_i32..=16 {
            let pos = ChunkPos {
                x: origin.x + dx,
                z: origin.z + dz,
            };
            for lz in 2..=13u8 {
                for lx in 2..=13u8 {
                    let plan = generator.plan_column(pos, lx, lz, None);
                    scanned_columns += 1;
                    let bucket = if generator.biomes.grassland.contains(&plan.biome) {
                        0
                    } else if generator.biomes.temperate_forest.contains(&plan.biome) {
                        1
                    } else if generator.biomes.jungle.contains(&plan.biome) {
                        2
                    } else if generator.biomes.swamp.contains(&plan.biome) {
                        3
                    } else if TerrainGenerator::is_cold_forest(&plan.biome) {
                        4
                    } else if TerrainGenerator::is_savanna(&plan.biome) {
                        5
                    } else {
                        6
                    };
                    biome_buckets[bucket] += 1;
                    spacing_columns += usize::from(
                        generator
                            .tree_spacing_for_biome(&plan.biome)
                            .is_some_and(|spacing| plan.hash.is_multiple_of(spacing)),
                    );
                    density_columns += usize::from(generator.tree_density_allows(&plan));
                    let oak_or_birch =
                        generator
                            .tree_blocks_for_biome(&plan.biome)
                            .is_some_and(|blocks| {
                                matches!(blocks.kind, TreeKind::Oak | TreeKind::Birch)
                            });
                    // Mirror of the production tree condition in
                    // apply_decorations: base spacing everywhere (no
                    // density gate) or grove spacing plus density.
                    let base_tree = {
                        let biome = &plan.biome;
                        let spacing = if generator.biomes.grassland.contains(biome) {
                            Some(5120)
                        } else if TerrainGenerator::is_savanna(biome) {
                            Some(233)
                        } else if generator.biomes.swamp.contains(biome) {
                            Some(127)
                        } else if generator.biomes.jungle.contains(biome)
                            || generator.biomes.temperate_forest.contains(biome)
                            || TerrainGenerator::is_cold_forest(biome)
                        {
                            generator.tree_spacing_for_biome(biome)
                        } else {
                            None
                        };
                        spacing.is_some_and(|spacing| plan.hash.is_multiple_of(spacing))
                    };
                    let tree_roll = base_tree
                        || (generator
                            .tree_spacing_for_biome(&plan.biome)
                            .is_some_and(|spacing| plan.hash.is_multiple_of(spacing))
                            && generator.tree_density_allows(&plan));
                    oak_birch_columns += usize::from(oak_or_birch);
                    tree_roll_columns += usize::from(oak_or_birch && tree_roll);
                    if oak_or_birch && tree_roll && (plan.hash >> 24).is_multiple_of(29) {
                        nest_roll_columns += 1;
                        if !candidates.contains(&(pos, lx, lz)) {
                            candidates.push((pos, lx, lz));
                        }
                    }
                }
            }
            if candidates.len() >= 16 {
                break 'plans;
            }
        }
    }
    assert!(
        !candidates.is_empty(),
        "plan scan should find nest-roll tree columns near the biome chunk \
         (scanned={scanned_columns}, oak_birch={oak_birch_columns}, spacing={spacing_columns}, \
         density={density_columns}, tree_roll={tree_roll_columns}, nest_roll={nest_roll_columns}, \
         buckets[grassland,temperate,jungle,swamp,cold,savanna,other]={biome_buckets:?})"
    );

    let find_nest = |chunk: &Chunk, pos: ChunkPos| {
        for lz in 0..16u8 {
            for lx in 0..16u8 {
                let plan = generator.plan_column(pos, lx, lz, None);
                for dy in 1..=8_i32 {
                    if let Some(state) = chunk.get_block(lx, plan.height + dy, lz)
                        && nests.contains(&state)
                    {
                        return Some((lx, plan.height + dy, lz, state));
                    }
                }
            }
        }
        None
    };
    let mut found: Option<(ChunkPos, u8, i32, u8, BlockStateId)> = None;
    let mut generated_chunks = 0usize;
    let mut placed_candidate_trees = 0usize;
    let mut last_pos: Option<ChunkPos> = None;
    for (pos, lx, lz) in &candidates {
        let chunk = generator.generate(*pos);
        if last_pos != Some(*pos) {
            generated_chunks += 1;
            last_pos = Some(*pos);
        }
        let plan = generator.plan_column(*pos, *lx, *lz, None);
        if logs.contains(&chunk.get_block(*lx, plan.height + 1, *lz)) {
            placed_candidate_trees += 1;
        }
        if let Some((nx, y, nz, state)) = find_nest(&chunk, *pos) {
            found = Some((*pos, nx, y, nz, state));
            break;
        }
    }
    let (pos, nest_lx, nest_y, nest_lz, nest_state) = found.unwrap_or_else(|| {
        panic!(
            "a candidate chunk should grow a side-hung bee nest \
             (candidates={}, generated_chunks={generated_chunks}, \
             placed_candidate_trees={placed_candidate_trees})",
            candidates.len()
        )
    });
    let chunk = generator.generate(pos);

    // Facing: outward from the trunk; the trunk is the cell behind the nest.
    let facing = registry
        .by_id(nest_state)
        .expect("nest state resolves")
        .properties
        .iter()
        .find(|(name, _)| name == "facing")
        .map(|(_, value)| value.clone())
        .expect("nest state carries facing");
    let (dx, dz): (i8, i8) = match facing.as_str() {
        "north" => (0, -1),
        "south" => (0, 1),
        "west" => (-1, 0),
        "east" => (1, 0),
        other => panic!("unexpected nest facing {other}"),
    };
    let trunk_x = nest_lx.checked_sub_signed(dx).expect("trunk in chunk");
    let trunk_z = nest_lz.checked_sub_signed(dz).expect("trunk in chunk");
    assert!(
        logs.contains(&chunk.get_block(trunk_x, nest_y, trunk_z)),
        "nest must hang beside a trunk log at its own height"
    );

    // The trunk stays whole: contiguous logs from the surface, no nest
    // substituted into the trunk column.
    let trunk_plan = generator.plan_column(pos, trunk_x, trunk_z, None);
    let mut trunk_len = 0_i32;
    while logs.contains(&chunk.get_block(trunk_x, trunk_plan.height + 1 + trunk_len, trunk_z)) {
        trunk_len += 1;
    }
    assert!(
        trunk_len >= 4,
        "trunk behind the nest must be intact (len {trunk_len})"
    );
    for dy in 1..=8_i32 {
        let cell = chunk.get_block(trunk_x, trunk_plan.height + dy, trunk_z);
        assert!(
            !cell.is_some_and(|state| nests.contains(&state)),
            "nest replaced a trunk log instead of hanging beside it"
        );
    }

    // Entrance: one more cell outward from the nest is clear air, which is
    // exactly the cell the core release path exits into.
    let entrance_x = nest_lx.checked_add_signed(dx).expect("entrance in chunk");
    let entrance_z = nest_lz.checked_add_signed(dz).expect("entrance in chunk");
    assert_eq!(
        chunk.get_block(entrance_x, nest_y, entrance_z),
        Some(generator.air),
        "bee nest entrance must be clear air"
    );

    // Occupants: block-entity bytes decode to a hive with live bees at
    // natural health and vanilla occupation timers.
    let world = BlockPos {
        x: pos.x * 16 + i32::from(nest_lx),
        y: nest_y,
        z: pos.z * 16 + i32::from(nest_lz),
    };
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("world.redb");
    let items = mc_data::items::krasnokamen_required_items();
    let store = mc_world::native::NativeStore::create(&path, [51; 32]).unwrap();
    store
        .fill_generated(0, std::slice::from_ref(&chunk), &registry, &items)
        .unwrap();
    drop(store);
    let store = mc_world::native::NativeStore::open(&path, [51; 32]).unwrap();
    let reopened = store
        .resolve_base(
            0,
            pos,
            &registry,
            &items,
            &mc_data::loot::chest_26_1_2::ChestLootCatalog::new(),
            || panic!("generated chunk must be in native storage"),
        )
        .unwrap()
        .expect("generated chunk must reopen");
    let bytes = reopened
        .block_entities
        .get(&world)
        .expect("reopened natural nest carries a block entity");
    let mut input: &[u8] = bytes;
    let mc_nbt::Tag::Compound(fields) = mc_nbt::read_network(&mut input).expect("nest NBT decodes")
    else {
        panic!("nest block entity must be a compound");
    };
    let field = |name: &str| fields.iter().find(|(key, _)| key == name).map(|(_, v)| v);
    assert_eq!(
        field("id"),
        Some(&mc_nbt::Tag::String("minecraft:beehive".into()))
    );
    let Some(mc_nbt::Tag::List(bees)) = field("bees") else {
        panic!("nest block entity carries a bees list");
    };
    assert!(
        (2..=3).contains(&bees.elements.len()),
        "natural nest should hold 2-3 bees, got {}",
        bees.elements.len()
    );
    for bee in &bees.elements {
        let mc_nbt::Tag::Compound(occupant) = bee else {
            panic!("occupant must be a compound");
        };
        let occupant_field = |name: &str| {
            occupant
                .iter()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value)
        };
        let Some(mc_nbt::Tag::Compound(entity_data)) = occupant_field("entity_data") else {
            panic!("occupant carries entity_data");
        };
        let entity_field = |name: &str| {
            entity_data
                .iter()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value)
        };
        assert_eq!(
            entity_field("id"),
            Some(&mc_nbt::Tag::String("minecraft:bee".into())),
            "occupant must be a bee"
        );
        assert_eq!(
            entity_field("Health"),
            Some(&mc_nbt::Tag::Float(10.0)),
            "natural nest bee health"
        );
        assert!(
            matches!(occupant_field("ticks_in_hive"), Some(mc_nbt::Tag::Int(t)) if (0..599).contains(t)),
            "occupant ticks_in_hive must be a fresh occupation timer"
        );
        assert_eq!(
            occupant_field("min_ticks_in_hive"),
            Some(&mc_nbt::Tag::Int(600)),
            "nectar-free natural occupants must use the vanilla minimum"
        );
    }

    // Deterministic: the regenerated chunk keeps the same nest.
    let regenerated = generator.generate(pos);
    assert_eq!(
        regenerated.get_block(nest_lx, nest_y, nest_lz),
        Some(nest_state),
        "bee nest must be seed-deterministic"
    );
}

fn generator_nest_states(registry: &Arc<BlockRegistry>) -> Vec<BlockStateId> {
    let generator = TerrainGenerator::new(0, Arc::clone(registry));
    generator
        .decorations
        .bee_nest
        .into_iter()
        .flatten()
        .collect()
}

fn diagnostic_chunk(
    generator: &TerrainGenerator,
    pos: ChunkPos,
    mut make_column: impl FnMut(u8, u8) -> (Identifier, i32, Option<f64>, u64),
) -> (Chunk, [ColumnPlan; 256]) {
    let mut chunk = Chunk::empty_with_geometry(
        pos,
        generator.air,
        Identifier::parse("minecraft:plains").unwrap(),
        generator.geometry,
    );
    let mut surface = Heightmap::zeroed();
    let columns = std::array::from_fn(|index| {
        let lx = (index % 16) as u8;
        let lz = (index / 16) as u8;
        let (biome, height, vegetation_density, hash) = make_column(lx, lz);
        let mut plan = generator.plan_column_from_diagnostic(
            pos,
            lx,
            lz,
            None,
            TerrainDiagnosticSample {
                surface_y: height,
                biome,
                vegetation_density,
            },
        );
        plan.hash = hash;
        generator.fill_column(&mut chunk, &plan);
        surface.set(
            lx,
            lz,
            (plan.top_non_air + 1 - generator.geometry.min_y()) as u32,
        );
        plan
    });
    chunk
        .heightmaps
        .insert("WORLD_SURFACE".into(), surface.clone());
    chunk.heightmaps.insert("MOTION_BLOCKING".into(), surface);
    (chunk, columns)
}

#[test]
fn cached_dispatch_and_gated_surface_reads_cover_256_idle_columns() {
    let registry = decorations_registry();
    let generator = TerrainGenerator::new(42, Arc::clone(&registry));
    let plains = Identifier::parse("minecraft:plains").unwrap();
    let desert = Identifier::parse("minecraft:desert").unwrap();
    let height = SEA_LEVEL + 8;
    let pos = ChunkPos { x: 0, z: 0 };
    let (mut chunk, columns) = diagnostic_chunk(&generator, pos, |lx, lz| {
        let biome = if (lx + lz) % 2 == 0 {
            plains.clone()
        } else {
            desert.clone()
        };
        (biome, height, Some(0.0), 1)
    });
    let sources = columns
        .each_ref()
        .map(|plan| (plan.wx, plan.wz, plan.height));
    let mut heights = HeightContext::for_chunk(&generator, pos, &sources, None);

    super::decorations::diagnostics::reset();
    generator.apply_decorations(&mut chunk, &columns, &mut heights, None);
    let counters = super::decorations::diagnostics::snapshot();

    assert_eq!(
        counters.biome_dispatches, 2,
        "two biomes across 256 columns"
    );
    assert_eq!(counters.column_surface_reads, 0, "no branch can place");
    assert_eq!(counters.tree_site_checks, 0);
    assert_eq!(counters.tree_height_calls, 0);
}

#[test]
fn surface_gate_preserves_tree_height_calls_only_after_real_surface_match() {
    let registry = decorations_registry();
    let generator = TerrainGenerator::new(42, Arc::clone(&registry));
    let plains = Identifier::parse("minecraft:plains").unwrap();
    let height = SEA_LEVEL + 8;
    let pos = ChunkPos { x: 0, z: 0 };
    let (mut chunk, columns) = diagnostic_chunk(&generator, pos, |lx, lz| {
        let hash = if (lx, lz) == (5, 5) || (lx, lz) == (10, 10) {
            5120
        } else {
            1
        };
        (plains.clone(), height, Some(0.0), hash)
    });
    // Candidate tree column whose real column surface no longer matches the
    // planned surface: it is read once, then skipped before any height query.
    chunk.set_block(5, height, 5, generator.sand);
    let sources = columns
        .each_ref()
        .map(|plan| (plan.wx, plan.wz, plan.height));
    let mut heights = HeightContext::for_chunk(&generator, pos, &sources, None);

    super::decorations::diagnostics::reset();
    generator.apply_decorations(&mut chunk, &columns, &mut heights, None);
    let counters = super::decorations::diagnostics::snapshot();

    assert_eq!(counters.biome_dispatches, 1);
    assert_eq!(counters.column_surface_reads, 2);
    assert_eq!(counters.tree_site_checks, 1);
    assert_eq!(counters.tree_height_calls, 25);
    assert_eq!(chunk.get_block(5, height + 1, 5), Some(generator.air));
    assert_eq!(
        chunk.get_block(10, height + 1, 10),
        generator.decorations.oak_log
    );
}

#[test]
fn tree_rule_override_is_resolved_by_the_cached_dispatch() {
    let registry = decorations_registry();
    let mut generator = TerrainGenerator::new(42, Arc::clone(&registry));
    let plains = Identifier::parse("minecraft:plains").unwrap();
    let desert = Identifier::parse("minecraft:desert").unwrap();
    generator
        .define_tree_rule(plains.clone(), TreeRule::new(1, -1.0).unwrap())
        .unwrap();
    let height = SEA_LEVEL + 8;
    let pos = ChunkPos { x: 0, z: 0 };
    let (mut chunk, columns) = diagnostic_chunk(&generator, pos, |lx, lz| {
        if (lx, lz) == (10, 10) {
            (plains.clone(), height, Some(0.0), 1)
        } else {
            (desert.clone(), height, Some(0.0), 1)
        }
    });
    let sources = columns
        .each_ref()
        .map(|plan| (plan.wx, plan.wz, plan.height));
    let mut heights = HeightContext::for_chunk(&generator, pos, &sources, None);

    super::decorations::diagnostics::reset();
    generator.apply_decorations(&mut chunk, &columns, &mut heights, None);
    let counters = super::decorations::diagnostics::snapshot();

    assert_eq!(counters.biome_dispatches, 2);
    assert_eq!(counters.column_surface_reads, 1);
    assert_eq!(counters.tree_site_checks, 1);
    assert_eq!(counters.tree_height_calls, 25);
    assert_eq!(
        chunk.get_block(10, height + 1, 10),
        generator.decorations.oak_log
    );
}

#[test]
fn melon_precedes_flowers_and_does_not_cross_a_same_path_biome_boundary() {
    let generator = TerrainGenerator::new(42, decorations_registry());
    let jungle = Identifier::parse("minecraft:jungle").unwrap();
    let other = Identifier::parse("example:jungle").unwrap();
    let pos = ChunkPos { x: -1, z: 0 };
    let h = SEA_LEVEL + 8;
    let (mut chunk, columns) = diagnostic_chunk(&generator, pos, |x, z| {
        let biome = if (x, z) == (9, 9) { &other } else { &jungle };
        // 2047 admits both a melon patch and its centre's dandelion.
        let roll = if (x, z) == (8, 8) { 2047 } else { 1 };
        (biome.clone(), h, Some(-1.0), roll)
    });
    let sources = columns.each_ref().map(|p| (p.wx, p.wz, p.height));
    let mut heights = HeightContext::for_chunk(&generator, pos, &sources, None);
    generator.apply_decorations(&mut chunk, &columns, &mut heights, None);
    let melon = generator.decorations.melon.unwrap();
    assert_eq!(chunk.get_block(8, h + 1, 8), Some(melon));
    assert_eq!(chunk.get_block(8, h + 1, 9), Some(melon));
    assert_eq!(chunk.get_block(9, h + 1, 9), Some(generator.air));
}

#[test]
fn seagrass_only_replaces_the_water_left_after_a_rejected_kelp_stalk() {
    let g = TerrainGenerator::new(42, decorations_registry());
    let ocean = Identifier::parse("minecraft:ocean").unwrap();
    let h = SEA_LEVEL - 5;
    let pos = ChunkPos { x: 1, z: -1 };
    let (mut chunk, columns) = diagnostic_chunk(&g, pos, |x, z| {
        let roll = if z == 8 && (x == 7 || x == 8) {
            31 * 17
        } else {
            1
        };
        (ocean.clone(), h, None, roll)
    });
    chunk.set_block(7, h + 2, 8, g.stone);
    let sources = columns.each_ref().map(|p| (p.wx, p.wz, p.height));
    let mut heights = HeightContext::for_chunk(&g, pos, &sources, None);
    g.apply_decorations(&mut chunk, &columns, &mut heights, None);
    assert_eq!(chunk.get_block(7, h + 1, 8), g.decorations.seagrass);
    assert_eq!(chunk.get_block(7, h + 2, 8), Some(g.stone));
    assert_eq!(chunk.get_block(8, h + 1, 8), g.decorations.kelp_plant);
    assert_eq!(chunk.get_block(8, h + 4, 8), g.decorations.kelp);
}

#[test]
fn overlapping_tree_and_plant_groups_preserve_independent_priorities() {
    let mut g = TerrainGenerator::new(42, decorations_registry());
    let biome = Identifier::parse("minecraft:savanna").unwrap();
    g.biomes.grassland.push(biome.clone());
    g.biomes.swamp.push(biome.clone());
    g.biomes.jungle.push(biome.clone());
    g.define_tree_rule(biome.clone(), TreeRule::new(3, 0.5).unwrap())
        .unwrap();
    let pos = ChunkPos { x: -1, z: -1 };
    let h = SEA_LEVEL + 8;
    let (mut chunk, columns) = diagnostic_chunk(&g, pos, |x, z| {
        let (roll, density) = match (x, z) {
            (3, 3) => (5120, -1.0), // grassland base, independent of override
            (11, 11) => (3, 0.5),   // just at the override threshold
            (3, 11) => (3, 0.49),
            (11, 3) => (31 * 1021, -1.0), // savanna grass before pumpkin
            _ => (1, -1.0),
        };
        (biome.clone(), h, Some(density), roll)
    });
    let sources = columns.each_ref().map(|p| (p.wx, p.wz, p.height));
    let mut heights = HeightContext::for_chunk(&g, pos, &sources, None);
    g.apply_decorations(&mut chunk, &columns, &mut heights, None);
    for (x, z) in [(3, 3), (11, 11)] {
        assert_eq!(chunk.get_block(x, h + 1, z), g.decorations.acacia_log);
    }
    assert_eq!(chunk.get_block(3, h + 1, 11), Some(g.air));
    assert_eq!(chunk.get_block(11, h + 1, 3), g.decorations.short_grass);
}
