//! Real solver, block/entity writer and native store, with authored NBT only.
use super::*;
use crate::nether::content_tests::loaded_generator;
use mc_world::structure_starts::{NativeStart, native_bounds};

fn list(element_type: u8, elements: Vec<Tag>) -> Tag {
    Tag::List(ListTag {
        element_type,
        elements,
    })
}

fn ints(values: [i32; 3]) -> Tag {
    list(tag_type::INT, values.map(Tag::Int).to_vec())
}

fn cargo_template(fixture: &Fixture, registry: &mc_world::BlockRegistry) -> Tag {
    let r = fixture.size[0] / 2;
    let block = |pos, state, nbt: Option<Tag>| {
        let mut fields = vec![("pos".into(), ints(pos)), ("state".into(), Tag::Int(state))];
        if let Some(data) = nbt {
            fields.push(("nbt".into(), data));
        }
        Tag::Compound(fields)
    };
    let palette = ["diamond_block", "chest", "spawner", "air"].map(|s| {
        let name = format!("minecraft:{s}");
        let state = registry.block(&id(&name)).unwrap().default;
        let props = registry
            .by_id(state)
            .unwrap()
            .properties
            .iter()
            .map(|(k, v)| (k.clone(), Tag::String(v.clone())))
            .collect();
        Tag::Compound(vec![
            ("Name".into(), Tag::String(name)),
            ("Properties".into(), Tag::Compound(props)),
        ])
    });
    let chest = Tag::Compound(vec![(
        "LootTable".into(),
        Tag::String("minecraft:chests/nether_bridge".into()),
    )]);
    let mut blocks = vec![
        block([r, 0, r], 0, None),
        block([r - 1, 1, r], 1, Some(chest)),
        block([r + 1, 1, r], 2, None),
    ];
    // The perimeter is authored air. Only a remote air cell can
    // touch the rival start, never one of the payload-bearing columns.
    for d in 0..=2 * r {
        for side in [0, 2 * r] {
            blocks.push(block([side, 0, d], 3, None));
            if d > 0 && d < 2 * r {
                blocks.push(block([d, 0, side], 3, None));
            }
        }
    }
    let centre = f64::from(r) + 0.5;
    let actor = Tag::Compound(vec![
        ("blockPos".into(), ints([r, 1, r])),
        (
            "pos".into(),
            list(
                tag_type::DOUBLE,
                [centre, 1.0, centre].map(Tag::Double).to_vec(),
            ),
        ),
        (
            "nbt".into(),
            Tag::Compound(vec![("id".into(), Tag::String("minecraft:piglin".into()))]),
        ),
    ]);
    Tag::Compound(vec![
        ("size".into(), ints(fixture.size)),
        ("palette".into(), list(tag_type::COMPOUND, palette.to_vec())),
        ("blocks".into(), list(tag_type::COMPOUND, blocks)),
        ("entities".into(), list(tag_type::COMPOUND, vec![actor])),
    ])
}

fn source(
    g: &NetherGenerator,
    (owner, salt): (ChunkPos, i32),
    name: &'static str,
    width: i32,
    y: i32,
) -> Arc<VillagePlanSource> {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let fixture = Fixture {
        name,
        size: [width, 7, width],
        spacing: 24,
        separation: 1,
        salt,
        pool: name,
        template: name,
        terrain_range: None,
    };
    write_fixture_graph(root, &fixture);
    let mut spec = structure(&fixture);
    spec["y_allowance"] = json!({"min_y_allowed": y, "max_y_allowed": y + 6});
    write_json(
        root,
        &format!("data/mvs/worldgen/structure/{name}.json"),
        &spec,
    );
    write_json(
        root,
        "data/minecraft/worldgen/processor_list/empty.json",
        &json!({
            "processors": [{"processor_type": "moogs_structures:spawner_randomizing_processor",
                "weighted_entities":[{"entity":"minecraft:blaze", "weight":1.0}]}]
        }),
    );
    write_template(root, &fixture, &cargo_template(&fixture, &g.registry));
    let mut isolated = NetherGenerator::new(g.seed, g.registry.clone());
    isolated
        .load_jigsaw_worldgen(root, fixture_cache_tags(g.registry.clone()))
        .unwrap();
    let src = isolated.jigsaw_sources.pop().unwrap();
    let query = NetherMoogQuery { generator: g };
    let plan = src
        .plan_for_start_chunk(owner.x, owner.z, &query, &|x, y, z| query.biome_at(x, y, z))
        .expect("real land, placement and biome admission before arbitration");
    let piece = &plan.assembly().pieces[0];
    assert_eq!(piece.bounds_min.y, y);
    assert_eq!(piece.bounds_max.x - piece.bounds_min.x + 1, width);
    src
}

fn assert_cargo(
    g: &NetherGenerator,
    chunks: &[Chunk],
    baseline: &[Chunk],
    start: ChunkPos,
    y: i32,
) {
    let owner = chunks.iter().find(|c| c.pos == start).unwrap();
    let marker = owner.get_block(0, y, 0).unwrap();
    assert_eq!(
        g.registry.by_id(marker).unwrap().block.id.path(),
        "diamond_block"
    );
    let actors: Vec<_> = chunks.iter().flat_map(Chunk::generated_entities).collect();
    assert_eq!(actors.len(), 1);
    assert_eq!(actors[0].entity_type, "minecraft:piglin");
    assert_eq!(
        actors[0].position,
        [
            f64::from(start.x * 16) + 0.5,
            f64::from(y + 1),
            f64::from(start.z * 16) + 0.5
        ]
    );
    let block_at = |chunk: &Chunk, p: &BlockPos| {
        chunk
            .get_block(p.x.rem_euclid(16) as u8, p.y, p.z.rem_euclid(16) as u8)
            .unwrap()
    };
    // The citadel and the template use the same loot table. Preserve each
    // existing chest and its block before accounting for the new payload.
    assert!(baseline.is_empty() || baseline.len() == chunks.len());
    let mut chest_at = None;
    let mut spawner_at = None;
    for (i, chunk) in chunks.iter().enumerate() {
        let prior = baseline.get(i);
        if let Some(old) = prior {
            assert_eq!(chunk.pos, old.pos);
            for (pos, chest) in &old.chests {
                assert_eq!(chunk.chests.get(pos), Some(chest));
                assert_eq!(block_at(chunk, pos), block_at(old, pos));
            }
        }
        for (pos, chest) in &chunk.chests {
            let block = g.registry.by_id(block_at(chunk, pos)).unwrap();
            assert_eq!(block.block.id.path(), "chest");
            assert_eq!(
                chest.loot_table.as_ref().unwrap().as_str(),
                "minecraft:chests/nether_bridge"
            );
            if !prior.is_some_and(|old| old.chests.contains_key(pos)) {
                assert!(chest_at.replace(*pos).is_none(), "extra chest at {pos:?}");
            }
        }
        for (pos, bytes) in &chunk.block_entities {
            let state = block_at(chunk, pos);
            assert_eq!(g.registry.by_id(state).unwrap().block.id.path(), "spawner");
            let Tag::Compound(nbt) = mc_nbt::read_network(&mut bytes.as_slice()).unwrap() else {
                panic!("missing generated spawner at {pos:?}")
            };
            let blaze = Tag::Compound(vec![("id".into(), Tag::String("minecraft:blaze".into()))]);
            let spawn = Tag::Compound(vec![("entity".into(), blaze)]);
            assert!(nbt.contains(&("SpawnData".into(), spawn)));
            for (axis, value) in [("x", pos.x), ("y", pos.y), ("z", pos.z)] {
                assert!(nbt.contains(&(axis.into(), Tag::Int(value))));
            }
            assert!(
                spawner_at.replace(*pos).is_none(),
                "extra spawner at {pos:?}"
            );
        }
    }
    let chest = chest_at.expect("missing template chest");
    let spawner = spawner_at.expect("missing template spawner");
    let (x, z) = (start.x * 16, start.z * 16);
    let (dx, dz) = (chest.x - x, chest.z - z);
    assert_eq!(chest.y, y + 1);
    assert_eq!(dx.abs() + dz.abs(), 1);
    assert_eq!((spawner.x, spawner.y, spawner.z), (x - dx, y + 1, z - dz));
}

#[test]
fn citadel_rejects_remote_moog_air_contact_without_orphan_cargo_or_locate() {
    let mut g = loaded_generator();
    // West edge of the 49-wide template meets only the easternmost
    // column of (17,-10). Its floor cuts real rock at (312,91,-127).
    let owner = ChunkPos { x: 21, z: -9 };
    // Advanced spread scales the fixture's 24/1 grid to 40/2.
    let placement = (owner, 584);
    let cell = (owner.x, owner.z);
    let target = id("mvs:air_quay");
    let targets = std::slice::from_ref(&target);
    let small = source(&g, placement, "air_quay", 49, 91);
    let isolated =
        NetherGenerator::new(g.seed, g.registry.clone()).with_jigsaw_source(small.clone());
    let solo = isolated.generate(owner);
    let NativeStart::Bounds(bb) = native_bounds(&solo.extras, owner, target.as_str()).unwrap()
    else {
        panic!("uncontested Moog start missing")
    };
    let rect = ([bb.min.x, bb.min.z], [bb.max.x, bb.max.z]);
    let mut positions = Vec::new();
    for x in bb.min.x.div_euclid(16)..=bb.max.x.div_euclid(16) {
        for z in bb.min.z.div_euclid(16)..=bb.max.z.div_euclid(16) {
            positions.push(ChunkPos { x, z });
        }
    }
    let raw: Vec<_> = positions.iter().map(|&p| isolated.generate(p)).collect();
    assert_cargo(&isolated, &raw, &[], owner, 91);
    persist_and_reload(tempfile::tempdir().unwrap().path(), &isolated, &raw);
    let castle = ChunkPos { x: 17, z: -10 };
    let NativeStart::Bounds(citadel) =
        native_bounds(&g.generate(castle).extras, castle, "minecraft:fortress").unwrap()
    else {
        panic!("missing citadel")
    };
    assert_eq!(bb.min.y, citadel.max.y);
    assert_eq!(bb.min.x, citadel.max.x);
    assert!(bb.min.z <= citadel.max.z && bb.max.z >= citadel.min.z);
    let expected: Vec<_> = positions.iter().map(|&p| g.generate(p)).collect();
    let air = g.registry.block(&id("minecraft:air")).unwrap().default;
    let mut carved = 0;
    for (baseline, placed) in expected.iter().zip(&raw) {
        if placed.pos.x == bb.min.x.div_euclid(16) {
            for z in 0..16 {
                let world_z = placed.pos.z * 16 + i32::from(z);
                if (bb.min.z..=bb.max.z).contains(&world_z) {
                    let x = bb.min.x.rem_euclid(16) as u8;
                    assert_eq!(placed.get_block(x, bb.min.y, z), Some(air));
                    if (citadel.min.z..=citadel.max.z).contains(&world_z) {
                        carved += usize::from(baseline.get_block(x, bb.min.y, z).unwrap() != air);
                    }
                }
            }
        }
    }
    assert!(
        carved > 0,
        "air must have a visible effect in the positive control"
    );
    g = g.with_jigsaw_source(small);
    assert_eq!(g.structure_candidates_in_ring(targets, cell, 0), [owner]);
    assert!(g.structure_sites_at(targets, owner).is_empty());
    for (min, max) in [(cell, cell), ((10, -15), (24, -4))] {
        let sites = g.structure_sites_in_region(min, max);
        assert!(!sites.iter().any(|s| s.structure == target));
    }
    let mut persisted = vec![g.generate(castle)];
    for baseline in expected.iter().rev() {
        let c = g.generate(baseline.pos);
        assert!(!g.structure_plan(c.pos).reservations().contains(&rect));
        assert_eq!(c.extras, baseline.extras);
        assert_eq!(c.chests, baseline.chests);
        assert_eq!(c.generated_entities(), baseline.generated_entities());
        assert_eq!(c.block_entities, baseline.block_entities);
        for x in 0..16 {
            for z in 0..16 {
                for y in 0..128 {
                    assert_eq!(c.get_block(x, y, z), baseline.get_block(x, y, z));
                }
            }
        }
        persisted.push(c);
    }
    persist_and_reload(tempfile::tempdir().unwrap().path(), &g, &persisted);
    let clear = source(&g, placement, "air_quay", 49, 92);
    g.jigsaw_sources.pop().unwrap();
    let g = g.with_jigsaw_source(clear);
    assert_eq!(g.structure_sites_at(targets, owner).len(), 1);
    assert!(g.structure_plan(owner).reservations().contains(&rect));
    let raised: Vec<_> = positions.iter().map(|&p| g.generate(p)).collect();
    assert_cargo(&g, &raised, &expected, owner, 92);
    persist_and_reload(tempfile::tempdir().unwrap().path(), &g, &raised);
    eprintln!(
        "{owner:?} Moog {bb:?} contacts {citadel:?} by authored air only ({carved} solid cells); \
         {} chunks match uncontested vanilla; Y+1 admits",
        positions.len()
    );
}

#[test]
fn competing_moog_sets_keep_one_larger_start_in_either_attachment_order() {
    let registry =
        Arc::new(
            mc_world::BlockRegistry::from_report(
                &mc_data::blocks::krasnokamen_required_blocks_report(),
            )
            .unwrap(),
        );
    let g = NetherGenerator::new(1234, registry);
    let pos = ChunkPos { x: 21, z: -10 };
    let placement = (pos, 833);
    let small = source(&g, placement, "a_small", 11, 68);
    let large = source(&g, placement, "z_large", 19, 68);
    let targets = [id("mvs:a_small"), id("mvs:z_large")];
    let mut images = Vec::new();
    for order in [[&small, &large], [&large, &small]] {
        let mut generator = NetherGenerator::new(g.seed, g.registry.clone());
        for src in order {
            generator = generator.with_jigsaw_source(Arc::clone(src));
        }
        let sites = generator.structure_sites_at(&targets, pos);
        assert_eq!(sites.len(), 1);
        assert_eq!(sites[0].structure, targets[1]);
        assert!(generator.structure_sites_at(&targets[..1], pos).is_empty());
        let mut chunks = Vec::new();
        for x in pos.x - 1..=pos.x {
            for z in pos.z - 1..=pos.z {
                chunks.push(generator.generate(ChunkPos { x, z }));
            }
        }
        let start = chunks.last().unwrap();
        assert_eq!(
            mc_world::structure_starts::read(&start.extras, pos, false).unwrap(),
            sites
        );
        assert_cargo(&generator, &chunks, &[], pos, 68);
        images.push(chunks);
    }
    for (a, b) in images[0].iter().zip(&images[1]) {
        assert_eq!(a.extras, b.extras);
        assert_eq!(a.chests, b.chests);
        assert_eq!(a.block_entities, b.block_entities);
    }
}
