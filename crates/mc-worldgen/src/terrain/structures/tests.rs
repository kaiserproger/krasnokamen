use std::fs;
use std::sync::Barrier;

use super::*;
use crate::vanilla_features::{BlockSemantics, CacheTags};
use crate::village::height_query::HeightQuery;
use crate::village::{VillageDecor, load_village_closure};
use mc_data::village_data::VillageDataLoader;

const START: ChunkPos = ChunkPos { x: 517, z: -363 };
const SEED: i64 = 813;

// Keep the licensed pools, templates and biome tags. Load only the selected
// structure JSON overrides from the test directory, never edit the cache.
fn generators(edit: impl Fn(&mut serde_json::Value)) -> impl Fn() -> TerrainGenerator {
    let root = std::env::var_os("KRASNOKAMEN_CONTENT_CACHE")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/vanilla")
        });
    let blocks = Arc::new(
        BlockRegistry::from_report(&mc_data::blocks::krasnokamen_required_blocks_report()).unwrap(),
    );
    let vanilla = Arc::new(mc_data::load(&root).unwrap());
    let tags = Arc::new(mc_data::tags::load(&root, &vanilla).unwrap());
    let tags = Arc::new(CacheTags::new(blocks.clone(), vanilla, tags));
    let id = Identifier::parse("minecraft:villages").unwrap();
    let mut closure = load_village_closure(&root, &id, &blocks).unwrap();
    let selected = tempfile::tempdir().unwrap();
    fs::create_dir(selected.path().join("structure")).unwrap();
    let loader = VillageDataLoader::new(selected.path());
    for entry in &mut closure.structures {
        let path = format!("structure/{}.json", entry.id.path());
        let input = fs::read(root.join("data/minecraft/worldgen").join(&path)).unwrap();
        let mut json = serde_json::from_slice(&input).unwrap();
        edit(&mut json);
        fs::write(
            selected.path().join(path),
            serde_json::to_vec(&json).unwrap(),
        )
        .unwrap();
        entry.spec = loader.load_structure(&entry.id).unwrap();
    }
    let closure = Arc::new(closure);
    let decor = Arc::new(
        VillageDecor::compile(
            &root,
            &closure,
            &BlockSemantics::new(&blocks, tags.as_ref()),
        )
        .unwrap(),
    );
    move || {
        let source = VillagePlanSource::new(
            closure.clone(),
            decor.clone(),
            SEED,
            blocks.clone(),
            tags.clone(),
            tags.clone(),
        )
        .unwrap();
        let mut generator = TerrainGenerator::new(SEED, blocks.clone());
        generator.load_vanilla_worldgen(&root).unwrap();
        generator.with_village_plans(Arc::new(source))
    }
}

fn locate(g: &TerrainGenerator) -> Vec<mc_world::chunk::GeneratedStructureSite> {
    let village = Identifier::parse("minecraft:village_plains").unwrap();
    g.structure_sites_at(&[village], START)
}

fn compare_chunks(expected: &Chunk, actual: &Chunk) {
    assert_eq!(
        actual.highest_opaque.words(),
        expected.highest_opaque.words()
    );
    assert_eq!(actual.heightmaps.len(), expected.heightmaps.len());
    for (name, map) in &expected.heightmaps {
        assert_eq!(actual.heightmaps[name].words(), map.words(), "{name}");
    }
    assert_eq!(actual.extras, expected.extras);
    assert_eq!(actual.chests, expected.chests);
    assert_eq!(actual.block_entities, expected.block_entities);
    for y in expected.geometry().min_y()..expected.geometry().max_y() {
        for z in 0..16 {
            for x in 0..16 {
                assert_eq!(actual.get_block(x, y, z), expected.get_block(x, y, z));
            }
        }
    }
}

#[test]
#[ignore = "requires the local licensed vanilla content cache"]
fn village_starts_do_not_depend_on_locate_or_generation_order() {
    for projection in ["WORLD_SURFACE_WG", "OCEAN_FLOOR_WG"] {
        let fresh = generators(|json| json["project_start_to_heightmap"] = projection.into());
        let cold = fresh();
        let generated = cold.generate(START);
        let saved = mc_world::structure_starts::read(&generated.extras, START, false).unwrap();
        let first = fresh();
        let located = locate(&first);
        assert_eq!(located.len(), 1);
        assert_eq!(saved, located, "cold generation with {projection}");
        assert_eq!(locate(&cold), located);
        compare_chunks(&generated, &first.generate(START));

        let adjacent = ChunkPos {
            x: START.x - 1,
            ..START
        };
        let neighbour = cold.generate(adjacent);
        let concurrent = fresh();
        let gate = Barrier::new(3);
        std::thread::scope(|scope| {
            let worker = scope.spawn(|| {
                gate.wait();
                locate(&concurrent)
            });
            let other = scope.spawn(|| {
                gate.wait();
                concurrent.generate(adjacent)
            });
            gate.wait();
            let chunk = concurrent.generate(START);
            assert_eq!(worker.join().unwrap(), located);
            compare_chunks(&neighbour, &other.join().unwrap());
            compare_chunks(&generated, &chunk);
        });
        if projection == "OCEAN_FLOOR_WG" {
            let at = (START.x, START.z);
            let region = fresh();
            let sites = region.village_sites_in_region(at, at);
            assert_eq!(sites, cold.village_sites_in_region(at, at));
            assert_eq!(sites.len(), 1);
            let column = fresh();
            let p = located[0].position;
            assert_eq!(
                column.surface_height(p.x, p.z),
                cold.surface_height(p.x, p.z)
            );
            assert_eq!(locate(&column), located);
        }
    }
}

#[test]
#[ignore = "requires the local licensed vanilla content cache"]
fn projected_columns_agree_with_independent_probes_across_quart_boundaries() {
    let g = generators(|_| {})();
    let q = JigsawHeightQuery::new(&g);
    let mut wet = false;
    let mut dry = false;
    let offsets = [
        -33, -32, -31, -17, -9, -8, -7, -1, 0, 1, 7, 8, 9, 17, 31, 32, 33,
    ];
    for (x0, z0) in [(0, 0), (START.x * 16, START.z * 16), (-64, -64)] {
        for d in offsets.into_iter().chain(offsets.into_iter().rev()) {
            let (x, z) = (x0 + d, z0 - d);
            let floor = g.base_surface_y(x, z);
            let liquid = g.world_surface_y(floor) > floor;
            wet |= liquid;
            dry |= !liquid;
            assert_eq!(q.ocean_floor(x, z), Some(floor + 1));
            assert_eq!(q.top_is_liquid(x, z), Some(liquid));
            assert_eq!(q.world_surface(x, z), g.first_free_height(x, z));
        }
    }
    assert!(wet && dry);
}

#[test]
#[ignore = "requires the local licensed vanilla content cache"]
fn selected_village_liquid_gate_accepts_dry_land_but_rejects_water() {
    let fresh = generators(|json| {
        json["type"] = "moogs_structures:moogs_structures_generic_jigsaw_structure".into();
        json["biomes"] = "#minecraft:is_overworld".into();
        json["cannot_spawn_in_liquid"] = true.into();
        json["size"] = 0.into();
        let hack = json
            .as_object_mut()
            .unwrap()
            .remove("use_expansion_hack")
            .unwrap();
        json["use_bounding_box_hack"] = hack;
    });
    let g = fresh();
    let placement = g.village_plan_source().unwrap().closure().placement;
    let liquid = |(x, z)| JigsawHeightQuery::new(&g).top_is_liquid(16 * x + 7, 16 * z + 7);
    let dry = (START.x, START.z);
    assert_eq!(liquid(dry), Some(false));
    let wet = (-8..=8)
        .map(|i| placement.potential_chunk(SEED, i * placement.spacing, 0))
        .find(|&p| liquid(p) == Some(true))
        .expect("a submerged placement column");
    assert_eq!(g.village_sites_in_region(dry, dry).len(), 1);
    assert!(g.village_sites_in_region(wet, wet).is_empty());
}
