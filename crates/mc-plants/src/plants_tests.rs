//! Rule and preimage tests; tick/loot/flow integration stays in mc-core.

use std::sync::LazyLock;

use mc_data::Identifier;
use mc_world::plant_rules_26_1_2::PlantBlockRead;
use mc_world::{BlockPos, BlockRegistry, BlockStateId};
use rustc_hash::FxHashMap;

use crate::properties::prop;
use crate::rules::{Plan, PlantRules};
use mc_data::block_light::BlockLightTable;
use mc_physics::BlockMaterialIds;

const Y: i32 = 200;

struct Registry {
    blocks: BlockRegistry,
    materials: BlockMaterialIds,
    light: BlockLightTable,
    air: u32,
    dirt: u32,
    water: u32,
}

static REGISTRY: LazyLock<Registry> = LazyLock::new(|| {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/vanilla/reports");
    let report =
        mc_data::blocks::load_blocks_report(root.join("blocks.json")).expect("block report");
    let blocks = BlockRegistry::from_report(&report).expect("block registry");
    let light =
        mc_data::block_light::load(root.join("block_light.json"), &report).expect("light report");
    let id = |name| {
        blocks
            .block(&Identifier::parse(name).unwrap())
            .unwrap()
            .default
            .0
    };
    let air = id("minecraft:air");
    let dirt = id("minecraft:dirt");
    let water = id("minecraft:water");
    let materials = BlockMaterialIds::new(air, Some(water), Some(id("minecraft:lava")));
    Registry {
        blocks,
        materials,
        light,
        air,
        dirt,
        water,
    }
});

/// The farming tests' dirt platform, with a water source at (5, Y, 2).
struct TestWorld {
    edits: FxHashMap<BlockPos, u32>,
    light: u8,
}

impl PlantBlockRead for TestWorld {
    fn get_cached_block(&self, at: BlockPos) -> Option<BlockStateId> {
        let id = self.edits.get(&at).copied().unwrap_or_else(|| {
            if at == (BlockPos { x: 5, y: Y, z: 2 }) {
                REGISTRY.water
            } else if at.y == Y && (-10..=10).contains(&at.x) && (-10..=10).contains(&at.z) {
                REGISTRY.dirt
            } else {
                REGISTRY.air
            }
        });
        Some(BlockStateId(id))
    }

    fn combined_light_at(&self, _: BlockPos) -> Option<u8> {
        Some(self.light)
    }
}

fn setup() -> TestWorld {
    TestWorld {
        edits: FxHashMap::default(),
        light: 15,
    }
}

fn rules() -> PlantRules<'static> {
    let registry = &*REGISTRY;
    PlantRules::new(
        &registry.blocks,
        &registry.materials,
        &registry.light,
        registry.air,
    )
}

fn pos(x: i32, dy: i32, z: i32) -> BlockPos {
    BlockPos { x, y: Y + dy, z }
}

fn block(name: &str, props: &[(&str, &str)]) -> u32 {
    let id = Identifier::parse(format!("minecraft:{name}")).expect("block id");
    let props: Vec<_> = props
        .iter()
        .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
        .collect();
    REGISTRY
        .blocks
        .by_name_and_props(&id, &props)
        .expect("block state")
        .0
}

fn put(state: &mut TestWorld, x: i32, y: i32, z: i32, id: u32) {
    state.edits.insert(BlockPos { x, y, z }, id);
}

fn plant(state: &mut TestWorld, x: i32, y: i32, z: i32, name: &str, props: &[(&str, &str)]) {
    put(state, x, y, z, block(name, props));
}

fn at(state: &TestWorld, x: i32, y: i32, z: i32) -> u32 {
    state
        .get_cached_block(BlockPos { x, y, z })
        .expect("resident")
        .0
}

fn apply(state: &mut TestWorld, plan: Plan) {
    assert!(
        plan.expects
            .iter()
            .all(|(pos, id)| state.get_cached_block(*pos) == Some(BlockStateId(*id)))
    );
    state.edits.extend(plan.writes);
}

#[test]
fn cane_and_cactus_age_sixteen_random_ticks_before_extending() {
    // Vanilla SugarCaneBlock/CactusBlock.randomTick: ages 0..15 advance the
    // stalk's own `age`; only the 16th tick (age 15) adds the next segment.
    for (name, support) in [("sugar_cane", "sand"), ("cactus", "sand")] {
        let mut state = setup();
        let sand = block(support, &[]);
        put(&mut state, 2, Y, 2, sand);
        if name == "sugar_cane" {
            let water = REGISTRY.water;
            put(&mut state, 3, Y, 2, water);
        }
        plant(&mut state, 2, Y + 1, 2, name, &[("age", "0")]);
        for tick in 0..15 {
            let id = at(&state, 2, Y + 1, 2);
            let plan = rules()
                .random_growth(&state, pos(2, 1, 2), id, 0)
                .expect(name);
            apply(&mut state, plan);
            assert_eq!(
                at(&state, 2, Y + 2, 2),
                REGISTRY.air,
                "{name} tick {tick}: ageing never extends"
            );
        }
        assert_eq!(at(&state, 2, Y + 1, 2), block(name, &[("age", "15")]));
        let id = at(&state, 2, Y + 1, 2);
        let plan = rules()
            .random_growth(&state, pos(2, 1, 2), id, 0)
            .expect(name);
        apply(&mut state, plan);
        assert_eq!(at(&state, 2, Y + 2, 2), block(name, &[("age", "0")]));
        assert_eq!(at(&state, 2, Y + 1, 2), block(name, &[("age", "0")]));
    }
}

#[test]
fn bamboo_seedling_and_terminal_height_are_native() {
    let mut state = setup();
    plant(&mut state, 2, Y + 1, 2, "bamboo_sapling", &[]);
    let id = at(&state, 2, Y + 1, 2);
    let plan = rules().random_growth(&state, pos(2, 1, 2), id, 0).unwrap();
    apply(&mut state, plan);
    assert_eq!(
        prop(&REGISTRY.blocks, at(&state, 2, Y + 2, 2), "leaves"),
        Some("small")
    );
    for dy in 1..=16 {
        plant(
            &mut state,
            2,
            Y + dy,
            2,
            "bamboo",
            &[("age", "1"), ("leaves", "none"), ("stage", "0")],
        );
    }
    let id = at(&state, 2, Y + 16, 2);
    assert!(
        rules()
            .random_growth(&state, pos(2, 16, 2), id, 0)
            .is_none()
    );
    assert_eq!(at(&state, 2, Y + 17, 2), REGISTRY.air);
}

#[test]
fn extra_crops_and_cocoa_support() {
    let mut state = setup();
    plant(&mut state, 2, Y, 2, "soul_sand", &[]);
    plant(&mut state, 2, Y + 1, 2, "nether_wart", &[("age", "0")]);
    let id = at(&state, 2, Y + 1, 2);
    state.light = 0;
    let plan = rules()
        .random_growth(&state, pos(2, 1, 2), id, 0)
        .expect("wart ignores light");
    apply(&mut state, plan);
    assert_eq!(
        at(&state, 2, Y + 1, 2),
        block("nether_wart", &[("age", "1")])
    );
    assert!(rules().bonemeal(&state, pos(2, 1, 2), 0).is_none());
    plant(
        &mut state,
        3,
        Y + 1,
        2,
        "cocoa",
        &[("age", "0"), ("facing", "east")],
    );
    let cocoa = at(&state, 3, Y + 1, 2);
    assert!(!rules().can_stand(&state, cocoa, pos(3, 1, 2)));
    plant(&mut state, 4, Y + 1, 2, "jungle_log", &[("axis", "y")]);
    assert!(rules().can_stand(&state, cocoa, pos(3, 1, 2)));
    let plan = rules().bonemeal(&state, pos(3, 1, 2), 0).unwrap();
    apply(&mut state, plan);
    assert_eq!(
        prop(&REGISTRY.blocks, at(&state, 3, Y + 1, 2), "age"),
        Some("1")
    );
}

#[test]
fn all_old_tree_families_and_two_by_two_requirements() {
    for family in ["oak", "birch", "spruce", "jungle", "acacia", "dark_oak"] {
        let mut state = setup();
        let name = format!("{family}_sapling");
        plant(&mut state, 2, Y + 1, 2, &name, &[("stage", "1")]);
        if family == "dark_oak" {
            assert!(
                rules().bonemeal(&state, pos(2, 1, 2), 0).is_none(),
                "single dark oak"
            );
        }
        if matches!(family, "dark_oak" | "spruce" | "jungle") {
            for (x, z) in [(2, 3), (3, 2), (3, 3)] {
                plant(&mut state, x, Y + 1, z, &name, &[("stage", "1")]);
            }
        }
        let plan = rules()
            .bonemeal(&state, pos(2, 1, 2), 0)
            .expect("old tree family");
        assert!(
            plan.expects.iter().any(|(pos, _)| pos.y > Y + 1),
            "room guarded"
        );
        apply(&mut state, plan);
        let log = block(&format!("{family}_log"), &[("axis", "y")]);
        assert_eq!(at(&state, 2, Y + 1, 2), log);
        if matches!(family, "dark_oak" | "spruce" | "jungle") {
            assert_eq!(at(&state, 3, Y + 1, 3), log);
        }
    }
}
