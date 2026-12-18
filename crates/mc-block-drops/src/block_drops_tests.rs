use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

use mc_data::block_mining::BlockMiningTable;
use mc_data::item_components::{ItemFacts, ItemFactsTable, ToolFacts, ToolRuleFacts};
use mc_data::items::{ItemRegistry, ItemReport};
use mc_data::loot::LootTables;
use mc_data::tags::TagsData;
use mc_data::{Identifier, ItemEnchantment, ItemStack};
use mc_world::BlockRegistry;

use super::{BlockDropRules, block_drops, explosion_drops};
use mc_inventory::ItemRules;

const STONE: u32 = 1;
const COBBLESTONE: u32 = 2;
const PICKAXE: u32 = 3;

fn id(name: &str) -> Identifier {
    Identifier::parse(name).unwrap()
}

struct Data {
    blocks: BlockRegistry,
    loot: LootTables,
    mining: BlockMiningTable,
    items: ItemRegistry,
    facts: ItemFactsTable,
    tags: TagsData,
    stone_state: u32,
}

impl Data {
    fn new() -> Self {
        let blocks =
            BlockRegistry::from_report(&mc_data::blocks::krasnokamen_required_blocks_report())
                .unwrap();
        let stone_state = blocks.block(&id("minecraft:stone")).unwrap().default.0;
        let states = blocks.len();
        let mut requires = vec![false; states];
        requires[stone_state as usize] = true;
        let mining = BlockMiningTable::from_arrays("26.1.2", vec![1.5; states], requires);

        let dir = tempfile::tempdir().expect("isolated block-drop fixture");
        std::fs::create_dir_all(dir.path().join("blocks")).unwrap();
        let vanilla = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../data/vanilla/data/minecraft/loot_table/blocks/stone.json");
        std::fs::copy(vanilla, dir.path().join("blocks/stone.json")).unwrap();
        let loot = mc_data::loot::load_vanilla_subset(dir.path()).unwrap();

        let report = |name, protocol_id| ItemReport {
            id: id(name),
            protocol_id,
        };
        Self {
            blocks,
            loot,
            mining,
            items: ItemRegistry::from_report(&[
                report("minecraft:stone", STONE),
                report("minecraft:cobblestone", COBBLESTONE),
                report("minecraft:wooden_pickaxe", PICKAXE),
            ]),
            facts: ItemFactsTable::from_entries([(
                id("minecraft:wooden_pickaxe"),
                ItemFacts {
                    tool: Some(ToolFacts {
                        default_mining_speed: None,
                        damage_per_block: Some(1),
                        rules: vec![ToolRuleFacts {
                            blocks: vec!["minecraft:stone".to_owned()],
                            speed: Some(2.0),
                            correct_for_drops: Some(true),
                        }],
                    }),
                    ..ItemFacts::default()
                },
            )]),
            tags: TagsData::from_registries(BTreeMap::new()),
            stone_state,
        }
    }

    fn items(&self) -> ItemRules<'_> {
        ItemRules {
            items: &self.items,
            facts: &self.facts,
            tags: &self.tags,
            recipes: &[],
        }
    }

    fn rules(&self) -> BlockDropRules<'_> {
        BlockDropRules {
            blocks: &self.blocks,
            loot: &self.loot,
            mining: &self.mining,
        }
    }

    fn drops(&self, tool: &ItemStack) -> Vec<ItemStack> {
        self.mine(self.stone_state, tool, 7)
    }

    fn mine(&self, state: u32, tool: &ItemStack, seed: u64) -> Vec<ItemStack> {
        block_drops(&self.rules(), &self.items(), state, tool, seed, None, true).unwrap()
    }

    fn explode(&self, state: u32, seed: u64, radius: Option<f32>) -> Vec<ItemStack> {
        explosion_drops(&self.rules(), &self.items(), state, seed, None, radius).unwrap()
    }

    fn state(&self, name: &str, age: u8) -> u32 {
        self.blocks
            .by_name_and_props_or_default(&id(name), &[("age".into(), age.to_string())])
            .unwrap()
            .0
    }

    fn item(&self, name: &str) -> u32 {
        self.items.id_of(&id(name)).unwrap()
    }

    fn fortune_hoe(&self) -> ItemStack {
        let mut hoe = ItemStack::new(self.item("minecraft:diamond_hoe"), 1);
        hoe.enchantments.push(ItemEnchantment {
            id: id("minecraft:fortune"),
            level: 3,
        });
        hoe
    }
}

#[test]
fn stone_needs_a_pickaxe_and_drops_cobblestone() {
    let data = Data::new();
    assert!(data.drops(&ItemStack::EMPTY).is_empty());
    assert_eq!(
        data.drops(&ItemStack::new(PICKAXE, 1)),
        vec![ItemStack::new(COBBLESTONE, 1)]
    );
}

#[test]
fn silk_touch_drops_the_stone_itself() {
    let data = Data::new();
    let mut pickaxe = ItemStack::new(PICKAXE, 1);
    pickaxe.enchantments = vec![ItemEnchantment {
        id: id("minecraft:silk_touch"),
        level: 1,
    }];
    assert_eq!(data.drops(&pickaxe), vec![ItemStack::new(STONE, 1)]);
}

static VANILLA: LazyLock<Data> = LazyLock::new(|| {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/vanilla/26.3");
    let reports = root.join("reports");
    let blocks = mc_data::blocks::load_blocks_report(reports.join("blocks.json")).unwrap();
    let items = mc_data::items::load_items_report(reports.join("registries.json")).unwrap();
    let blocks = BlockRegistry::from_report(&blocks).unwrap();
    Data {
        stone_state: blocks.block(&id("minecraft:stone")).unwrap().default.0,
        blocks,
        loot: mc_data::loot::load_vanilla_subset(root.join("data/minecraft/loot_table")).unwrap(),
        mining: mc_data::block_mining::load(reports.join("block_mining.json")).unwrap(),
        items: ItemRegistry::from_report(&items),
        facts: ItemFactsTable::default(),
        tags: TagsData::from_registries(BTreeMap::new()),
    }
});

#[test]
fn crop_root_decay_applies_to_regular_and_state_pools_after_seed_bonus() {
    let data = &*VANILLA;
    let wheat = data.state("minecraft:wheat", 7);
    let grain = data.item("minecraft:wheat");
    let seeds = data.item("minecraft:wheat_seeds");
    let hoe = data.fortune_hoe();
    for (tool, max) in [(&ItemStack::EMPTY, 4), (&hoe, 7)] {
        let mut seen = BTreeSet::new();
        for seed in 0..256 {
            let drops = data.mine(wheat, tool, seed);
            let [crop, extra] = drops.as_slice() else {
                panic!("mature wheat, seed {seed}: {drops:?}");
            };
            assert_eq!(crop, &ItemStack::new(grain, 1));
            assert_eq!(extra.item_id, seeds);
            seen.insert(extra.count);
        }
        assert_eq!(seen, (1..=max).collect());
    }
    // Seed 0: the grain fails decay, then two of three seeds survive.
    let intact = data.mine(wheat, &ItemStack::EMPTY, 0);
    assert_eq!(data.explode(wheat, 0, None), intact);
    assert_eq!(data.explode(wheat, 0, Some(1.0)), intact);
    assert_eq!(
        data.explode(wheat, 0, Some(4.0)),
        [ItemStack::new(seeds, 2)]
    );
    let berries = data.state("minecraft:sweet_berry_bush", 3);
    assert_eq!(
        data.explode(berries, 0, Some(4.0)),
        [ItemStack::new(data.item("minecraft:sweet_berries"), 1)]
    );
    let pitcher = data.blocks.block(&id("minecraft:pitcher_plant")).unwrap();
    assert!(!data.explode(pitcher.default.0, 0, None).is_empty());
    assert!(data.explode(pitcher.default.0, 0, Some(4.0)).is_empty());
    for (block, age) in [
        ("minecraft:wheat", 6),
        ("minecraft:carrots", 6),
        ("minecraft:potatoes", 6),
        ("minecraft:beetroots", 2),
        ("minecraft:torchflower_crop", 0),
        ("minecraft:mangrove_propagule", 4),
        ("minecraft:pitcher_crop", 0),
    ] {
        let state = data.state(block, age);
        assert!(!data.explode(state, 0, None).is_empty(), "{block}");
        assert!(data.explode(state, 0, Some(4.0)).is_empty(), "{block}");
    }
}

#[test]
fn crop_root_decay_thins_each_mature_wheat_and_carrot_drop_independently() {
    let data = &*VANILLA;
    for (block, primary, bonus) in [
        (
            "minecraft:wheat",
            "minecraft:wheat",
            "minecraft:wheat_seeds",
        ),
        ("minecraft:carrots", "minecraft:carrot", "minecraft:carrot"),
    ] {
        let state = data.state(block, 7);
        let primary = data.item(primary);
        let bonus = data.item(bonus);
        let mut outcomes = BTreeSet::new();
        let mut total = 0;
        let mut survived = 0;
        for seed in 0..256 {
            let mined = data.mine(state, &ItemStack::EMPTY, seed);
            assert_eq!(data.explode(state, seed, None), mined);
            let [first, second] = mined.as_slice() else {
                panic!("{block}, seed {seed}: {mined:?}");
            };
            assert_eq!(first, &ItemStack::new(primary, 1));
            assert_eq!(second.item_id, bonus);
            assert!((1..=4).contains(&second.count));
            total += first.count + second.count;
            let decayed = data.explode(state, seed, Some(4.0));
            survived += decayed.iter().map(|stack| stack.count).sum::<i32>();
            if primary != bonus {
                outcomes.insert((
                    decayed.iter().any(|stack| stack.item_id == primary),
                    decayed.iter().any(|stack| stack.item_id == bonus),
                ));
            }
        }
        if primary != bonus {
            assert_eq!(outcomes.len(), 4, "grain and seeds can survive separately");
        }
        let ratio = f64::from(survived) / f64::from(total);
        assert!((0.19..0.31).contains(&ratio), "{block}: {survived}/{total}");
    }
}

#[test]
fn crop_berry_pool_applies_fortune_only_at_fruiting_ages() {
    let data = &*VANILLA;
    let berries = data.item("minecraft:sweet_berries");
    let hoe = data.fortune_hoe();
    for age in 0..=3 {
        let bush = data.state("minecraft:sweet_berry_bush", age);
        for (tool, bonus) in [(&ItemStack::EMPTY, 0), (&hoe, 3)] {
            let mut seen = BTreeSet::new();
            for seed in 0..128 {
                let drops = data.mine(bush, tool, seed);
                if age < 2 {
                    assert!(drops.is_empty());
                    continue;
                }
                let [stack] = drops.as_slice() else {
                    panic!("berry age {age}, seed {seed}: {drops:?}");
                };
                assert_eq!(stack.item_id, berries);
                seen.insert(stack.count);
            }
            if age >= 2 {
                let base = i32::from(age);
                assert_eq!(seen, (base - 1..=base + bonus).collect(), "age {age}");
            }
        }
    }
}

#[test]
fn crop_stem_binomial_varies_by_age_not_fortune_and_attached_matches_mature() {
    let data = &*VANILLA;
    let hoe = data.fortune_hoe();
    for fruit in ["melon", "pumpkin"] {
        let stem = format!("minecraft:{fruit}_stem");
        let seeds = data.item(&format!("minecraft:{fruit}_seeds"));
        let attached = id(&format!("minecraft:attached_{fruit}_stem"));
        let attached = data.blocks.block(&attached).unwrap().default.0;
        for age in 0..=7 {
            let state = data.state(&stem, age);
            let mut total = 0;
            let mut seen = BTreeSet::new();
            for seed in 0..256 {
                let drops = data.mine(state, &ItemStack::EMPTY, seed);
                let count = match drops.as_slice() {
                    [] => 0,
                    [stack] if stack.item_id == seeds && stack.count > 0 => stack.count,
                    _ => panic!("{stem} age {age}, seed {seed}: {drops:?}"),
                };
                assert!(count <= 3);
                seen.insert(count);
                total += count;
                if age == 7 {
                    assert_eq!(data.mine(attached, &hoe, seed), drops);
                    assert_eq!(data.mine(state, &hoe, seed), drops);
                }
            }
            // Three trials, each with success probability (age + 1) / 15.
            let mean = f64::from(total) / 256.0;
            assert!(
                (mean - f64::from(age + 1) / 5.0).abs() < 0.12,
                "{stem} age {age}: mean {mean}"
            );
            if age == 7 {
                assert_eq!(seen, BTreeSet::from([0, 1, 2, 3]));
                for block in [state, attached] {
                    assert_eq!(data.explode(block, 0, None), [ItemStack::new(seeds, 2)]);
                    assert_eq!(
                        data.explode(block, 0, Some(4.0)),
                        [ItemStack::new(seeds, 1)]
                    );
                }
            }
        }
    }
}
