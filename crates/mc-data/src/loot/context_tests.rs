use std::collections::BTreeMap;
use std::fs;

use super::*;

fn id(value: &str) -> Identifier {
    Identifier::parse(value).unwrap()
}

fn load_block_table(name: &str, raw: &str) -> LootTables {
    let temp = tempfile::tempdir().unwrap();
    let blocks = temp.path().join("blocks");
    fs::create_dir_all(&blocks).unwrap();
    fs::write(blocks.join(format!("{name}.json")), raw).unwrap();
    load_vanilla_subset(temp.path()).unwrap()
}

fn block_context<'a>(
    block: &'a Identifier,
    properties: &[(String, String)],
    tool: &'a LootContextItem,
    sequence: Option<&str>,
    seed: u64,
) -> BlockLootContext<'a> {
    BlockLootContext::try_new(
        block,
        properties,
        tool,
        LootRandomBinding::new(sequence.map(id), seed),
    )
    .unwrap()
}

#[test]
fn nether_wart_hand_and_fortune_yields_follow_growth_stage() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../data/vanilla/26.3/data/minecraft/loot_table");
    let loot = load_vanilla_subset(root).unwrap();
    let wart = id("minecraft:nether_wart");
    let hand = LootContextItem::empty();
    let fortune = LootContextItem::new(id("minecraft:diamond_hoe"))
        .try_with_enchantment(id("minecraft:fortune"), 3)
        .unwrap();
    for age in 0..=3 {
        let properties = [("age".to_owned(), age.to_string())];
        for (tool, maximum) in [(&hand, 4), (&fortune, 7)] {
            let mut seen = std::collections::BTreeSet::new();
            for seed in 0..256 {
                let context = block_context(
                    &wart,
                    &properties,
                    tool,
                    Some("minecraft:blocks/nether_wart"),
                    seed,
                );
                let drops = loot.evaluate_block(&context).unwrap().unwrap();
                let [drop] = drops.as_slice() else {
                    panic!("age {age}, seed {seed}: expected one wart stack, got {drops:?}");
                };
                assert_eq!(drop.item, wart);
                let LootCount::Fixed(count) = drop.count else {
                    panic!("unevaluated wart count");
                };
                seen.insert(count);
            }
            let expected = if age == 3 { 2..=maximum } else { 1..=1 };
            assert_eq!(seen, expected.collect(), "age {age}, max {maximum}");
        }
    }
}

#[test]
fn state_functions_keep_entry_order_and_pool_override() {
    let table = load_block_table(
        "crop",
        r#"{"pools":[{"entries":[{"type":"minecraft:item","name":"minecraft:wheat",
             "functions":[{"function":"minecraft:apply_bonus","enchantment":"minecraft:fortune",
                "formula":"minecraft:binomial_with_bonus_count",
                "parameters":{"probability":1,"extra":2},
                "conditions":[{"condition":"minecraft:block_state_property",
                  "block":"minecraft:crop","properties":{"age":"3"}}]},
               {"function":"minecraft:set_count","count":5,
                "conditions":[{"condition":"minecraft:block_state_property",
                  "block":"minecraft:crop","properties":{"cut":"true"}}]}]}]},
           {"entries":[{"type":"minecraft:item","name":"minecraft:wheat_seeds",
             "functions":[{"function":"minecraft:apply_bonus","enchantment":"minecraft:fortune",
                "formula":"minecraft:binomial_with_bonus_count",
                "parameters":{"probability":1,"extra":2},
                "conditions":[{"condition":"minecraft:block_state_property",
                  "block":"minecraft:crop","properties":{"age":"3"}}]}]}],
             "functions":[{"function":"minecraft:set_count","count":4}]}]}"#,
    );
    let crop = id("minecraft:crop");
    let hand = LootContextItem::empty();
    for (age, cut, expected) in [("0", "false", 1), ("3", "false", 3), ("3", "true", 5)] {
        let properties = [("age".into(), age.into()), ("cut".into(), cut.into())];
        let context = block_context(&crop, &properties, &hand, None, 1);
        assert_eq!(
            table.evaluate_block(&context).unwrap().unwrap(),
            [
                LootDrop::fixed(id("minecraft:wheat"), expected),
                LootDrop::fixed(id("minecraft:wheat_seeds"), 4),
            ]
        );
    }
}

#[test]
fn crop_pool_functions_keep_json_order_and_parameters_after_entry_counts() {
    let loot = load_block_table(
        "crop",
        r#"{"pools":[{"entries":[{"type":"minecraft:item","name":"minecraft:melon_seeds",
          "functions":[{"function":"minecraft:set_count","count":9}]}],
          "functions":[
            {"function":"minecraft:apply_bonus","enchantment":"minecraft:fortune",
             "formula":"minecraft:binomial_with_bonus_count","parameters":{"extra":4,"probability":1}},
            {"function":"minecraft:set_count","count":{"type":"minecraft:binomial","n":5,"p":1}},
            {"function":"minecraft:apply_bonus","enchantment":"minecraft:fortune",
             "formula":"minecraft:uniform_bonus_count","parameters":{"bonusMultiplier":2},
             "conditions":[{"condition":"minecraft:block_state_property",
               "block":"minecraft:crop","properties":{"age":"2"}}]}
          ]}]}"#,
    );
    let crop = id("minecraft:crop");
    let tool = LootContextItem::new(id("minecraft:diamond_hoe"))
        .try_with_enchantment(id("minecraft:fortune"), 2)
        .unwrap();
    for (age, max) in [("1", 5), ("2", 9)] {
        let props = [("age".into(), age.into())];
        let mut seen = std::collections::BTreeSet::new();
        for seed in 0..64 {
            let context = block_context(&crop, &props, &tool, None, seed);
            let drops = loot.evaluate_block(&context).unwrap().unwrap();
            let [drop] = drops.as_slice() else {
                panic!("age {age}, seed {seed}: {drops:?}");
            };
            assert_eq!(drop.item, id("minecraft:melon_seeds"));
            seen.insert(drop.count.try_sample(0).unwrap());
        }
        assert_eq!(seen, (5..=max).collect());
    }
}

#[test]
fn crop_binomial_plain_entry_zero_and_invalid_providers_never_mint_seeds() {
    let crop = id("minecraft:crop");
    let hand = LootContextItem::empty();
    let context = block_context(&crop, &[], &hand, None, 0);
    for (n, p, valid) in [
        (0, 1.0, true),
        (5, 0.0, true),
        (-1, 0.5, false),
        (2, 1.1, false),
    ] {
        let table = serde_json::json!({"pools":[{"entries":[{
            "type":"minecraft:item","name":"minecraft:pumpkin_seeds",
            "functions":[{"function":"minecraft:set_count",
                "count":{"type":"minecraft:binomial","n":n,"p":p}}]
        }]}]});
        let loot = load_block_table("crop", &table.to_string());
        assert_eq!(
            loot.evaluate_block(&context).unwrap(),
            valid.then(Vec::new),
            "n={n}, p={p}"
        );
    }
}

#[test]
fn vanilla_gravel_alternatives_choose_flint_and_preserve_silk_and_fortune() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../data/vanilla/26.3/data/minecraft/loot_table");
    let loot = load_vanilla_subset(root).unwrap();
    let block = id("minecraft:gravel");
    let bare = LootContextItem::empty();
    let silk = LootContextItem::new(id("minecraft:diamond_shovel"))
        .try_with_enchantment(id("minecraft:silk_touch"), 1)
        .unwrap();
    let fortune: Vec<_> = (1..=3)
        .map(|level| {
            LootContextItem::new(id("minecraft:diamond_shovel"))
                .try_with_enchantment(id("minecraft:fortune"), level)
                .unwrap()
        })
        .collect();
    let mut flint = 0;
    let mut gravel = 0;
    let mut bonus_counts = [0; 3];
    for seed in 0..256 {
        let output = |tool| {
            loot.evaluate_block(&block_context(
                &block,
                &[],
                tool,
                Some("minecraft:blocks/gravel"),
                seed,
            ))
            .unwrap()
            .unwrap()
        };
        match output(&bare).as_slice() {
            [item] if item.item == id("minecraft:flint") => flint += 1,
            [item] if item.item == block => gravel += 1,
            other => panic!("unexpected gravel drops: {other:?}"),
        }
        assert_eq!(output(&silk), vec![LootDrop::single(block.clone())]);
        for (level, tool) in fortune.iter().enumerate() {
            match output(tool).as_slice() {
                [item] if item.item == id("minecraft:flint") => bonus_counts[level] += 1,
                [item] if item.item == block => {}
                other => panic!("unexpected Fortune gravel drops: {other:?}"),
            }
        }
    }
    assert!(
        flint > 0 && gravel > 0,
        "bare gravel must produce both outcomes"
    );
    assert!(bonus_counts[0] > flint && bonus_counts[1] > bonus_counts[0]);
    assert_eq!(bonus_counts[2], 256, "Fortune III always drops flint");
}

#[test]
fn gilded_blackstone_keeps_silk_and_rolls_its_own_fortune_count() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../data/vanilla/26.3/data/minecraft/loot_table");
    let loot = load_vanilla_subset(root).unwrap();
    let block = id("minecraft:gilded_blackstone");
    let silk = LootContextItem::new(id("minecraft:diamond_pickaxe"))
        .try_with_enchantment(id("minecraft:silk_touch"), 1)
        .unwrap();
    let fortune = LootContextItem::new(id("minecraft:diamond_pickaxe"))
        .try_with_enchantment(id("minecraft:fortune"), 3)
        .unwrap();
    let output = |tool, seed| {
        loot.evaluate_block(&block_context(
            &block,
            &[],
            tool,
            Some("minecraft:blocks/gilded_blackstone"),
            seed,
        ))
        .unwrap()
        .unwrap()
    };
    assert_eq!(output(&silk, 7), vec![LootDrop::single(block.clone())]);
    let mut counts = [false; 4];
    for seed in 0..64 {
        match output(&fortune, seed).as_slice() {
            [
                LootDrop {
                    item,
                    count: LootCount::Fixed(count @ 2..=5),
                    ..
                },
            ] if item == &id("minecraft:gold_nugget") => {
                counts[(*count - 2) as usize] = true;
            }
            other => panic!("unexpected gilded blackstone drops: {other:?}"),
        }
    }
    assert_eq!(counts, [true; 4]);
}

#[test]
fn an_empty_this_entity_predicate_requires_an_acting_entity() {
    // Vanilla source: data/vanilla/26.3/data/minecraft/loot_table/blocks/snow.json:7-10.
    for predicate in [
        serde_json::json!({}),
        serde_json::json!({"type":"minecraft:pig"}),
    ] {
        let supported = predicate.as_object().unwrap().is_empty();
        let raw = serde_json::json!({
            "type":"minecraft:block",
            "pools":[{
                "conditions":[{"condition":"minecraft:entity_properties",
                    "entity":"this", "predicate":predicate}],
                "entries":[{"type":"minecraft:item", "name":"minecraft:fragment"}],
                "rolls":1.0
            }]
        })
        .to_string();
        let loot = load_block_table("fragment", &raw);
        let block = id("minecraft:fragment");
        let tool = LootContextItem::empty();
        let context = block_context(&block, &[], &tool, None, 7);
        if supported {
            assert_eq!(loot.evaluate_block(&context).unwrap(), Some(Vec::new()));
            assert_eq!(
                loot.evaluate_block(&context.with_this_entity()).unwrap(),
                Some(vec![LootDrop::single(block.clone())])
            );
        } else {
            assert!(loot.block_loot(&block).is_none());
            assert!(loot.block_drop_stacks(&block).is_none());
            assert_eq!(loot.evaluate_block(&context).unwrap(), None);
            assert_eq!(
                loot.evaluate_block(&context.with_this_entity()).unwrap(),
                None
            );
        }
    }
}

#[test]
fn vanilla_snow_layers_keep_entity_and_nested_tool_conditions() {
    // Parse the actual table, including entity_properties at :7 and nested
    // no-Silk alternatives at :15-200, not a snow-specific extraction rule.
    let raw = fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../data/vanilla/26.3/data/minecraft/loot_table/blocks/snow.json"),
    )
    .unwrap();
    let loot = load_block_table("snow", &raw);
    let block = id("minecraft:snow");
    let tool = LootContextItem::new(id("minecraft:wooden_shovel"));
    let silk = tool.clone().with_enchantments(
        LootEnchantments::try_from_levels([(id("minecraft:silk_touch"), 1)]).unwrap(),
    );
    for layers in 1..=8 {
        let properties = [("layers".into(), layers.to_string())];
        let context = block_context(&block, &properties, &tool, Some("minecraft:blocks/snow"), 7);
        assert_eq!(loot.evaluate_block(&context).unwrap(), Some(Vec::new()));
        assert_eq!(
            loot.evaluate_block(&context.with_this_entity()).unwrap(),
            Some(vec![LootDrop::fixed(id("minecraft:snowball"), layers)])
        );
        let context = block_context(&block, &properties, &silk, Some("minecraft:blocks/snow"), 7)
            .with_this_entity();
        let expected = if layers == 8 {
            LootDrop::single(id("minecraft:snow_block"))
        } else {
            LootDrop::fixed(block.clone(), layers)
        };
        assert_eq!(loot.evaluate_block(&context).unwrap(), Some(vec![expected]));
    }
}

#[test]
fn vanilla_slab_conditional_count_preserves_single_and_double_drops() {
    let loot = load_block_table(
        "oak_slab",
        &std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../data/vanilla/data/minecraft/loot_table/blocks/oak_slab.json"),
        )
        .unwrap(),
    );
    let block = id("minecraft:oak_slab");
    let empty = LootContextItem::empty();
    for (kind, wet, count) in [
        ("bottom", "false", 1),
        ("bottom", "true", 1),
        ("top", "false", 1),
        ("top", "true", 1),
        ("double", "false", 2),
    ] {
        let properties = vec![
            ("type".into(), kind.into()),
            ("waterlogged".into(), wet.into()),
        ];
        let expected = vec![LootDrop::fixed(block.clone(), count)];
        let context = block_context(
            &block,
            &properties,
            &empty,
            Some("minecraft:blocks/oak_slab"),
            42,
        );
        assert_eq!(
            loot.evaluate_block(&context).unwrap(),
            Some(expected.clone())
        );
        assert_eq!(
            loot.block_explosion_drops(&block, &properties, None, || {
                panic!("no explosion radius must not consume decay RNG")
            }),
            Some(expected.clone())
        );
        assert_eq!(
            loot.block_explosion_drops(&block, &properties, Some(1.0), || 0.5),
            Some(expected)
        );
    }
}

#[test]
fn conditional_count_functions_keep_assignment_order_and_pool_override() {
    let raw = r#"{
      "pools":[{
        "entries":[{
          "type":"minecraft:item",
          "name":"minecraft:fragment",
          "functions":[
            {"function":"minecraft:set_count","count":3},
            {
              "function":"minecraft:set_count",
              "conditions":[{
                "condition":"minecraft:block_state_property",
                "block":"minecraft:layered",
                "properties":{"layers":"2"}
              }],
              "count":{"type":"minecraft:uniform","min":5,"max":7}
            },
            {"function":"minecraft:explosion_decay"}
          ]
        }]
      }]
    }"#;
    let loot = load_block_table("layered", raw);
    let block = id("minecraft:layered");
    let empty = LootContextItem::empty();
    let unmatched = vec![("layers".into(), "1".into())];
    assert_eq!(
        loot.evaluate_block(&block_context(&block, &unmatched, &empty, None, 42))
            .unwrap(),
        Some(vec![LootDrop::fixed(id("minecraft:fragment"), 3)])
    );
    let matched = vec![("layers".into(), "2".into())];
    for seed in 0..16 {
        let drops = loot
            .evaluate_block(&block_context(&block, &matched, &empty, None, seed))
            .unwrap()
            .unwrap();
        assert_eq!(drops.len(), 1);
        assert!((5..=7).contains(&drops[0].count.try_sample(0).unwrap()));
    }
    let mut table: serde_json::Value = serde_json::from_str(raw).unwrap();
    table["pools"][0]["functions"] = serde_json::json!([
        {"function":"minecraft:set_count","count":9}
    ]);
    let overridden = load_block_table("layered", &table.to_string());
    assert_eq!(
        overridden
            .evaluate_block(&block_context(&block, &matched, &empty, None, 42))
            .unwrap(),
        Some(vec![LootDrop::fixed(id("minecraft:fragment"), 9)])
    );
    // The simple explosion API refuses a matching random count provider
    // before drawing explosion RNG.
    assert!(
        loot.block_explosion_drops(&block, &matched, Some(4.0), || {
            panic!("unsupported count must fail before explosion RNG")
        })
        .is_none()
    );
}

#[test]
fn loot_enchantments_reject_invalid_levels_and_accept_vanilla_maximum() {
    for invalid in [0, u32::from(MAX_LOOT_ENCHANTMENT_LEVEL) + 1, u32::MAX] {
        let error = LootEnchantments::try_from_levels([(id("minecraft:fortune"), invalid)])
            .expect_err("levels outside the serialized vanilla range must fail");
        assert_eq!(
            error,
            LootContextError::InvalidEnchantmentLevel {
                enchantment: id("minecraft:fortune"),
                level: invalid,
            }
        );
    }

    let levels = LootEnchantments::try_from_levels([
        (
            id("minecraft:fortune"),
            u32::from(MAX_LOOT_ENCHANTMENT_LEVEL),
        ),
        (id("minecraft:silk_touch"), 1),
    ])
    .unwrap();
    assert_eq!(
        levels.level(&id("minecraft:fortune")),
        u32::from(MAX_LOOT_ENCHANTMENT_LEVEL)
    );
    assert_eq!(levels.level(&id("minecraft:looting")), 0);

    let mut replacement = LootEnchantments::default();
    assert_eq!(
        replacement.try_insert(id("minecraft:fortune"), 2).unwrap(),
        ()
    );
    assert_eq!(
        replacement.try_insert(id("minecraft:fortune"), 3),
        Err(LootContextError::DuplicateEnchantment {
            enchantment: id("minecraft:fortune"),
        })
    );
}

#[test]
fn loot_enchantments_reject_duplicate_entries() {
    let error = LootEnchantments::try_from_levels([
        (id("minecraft:fortune"), 1),
        (id("minecraft:fortune"), 1),
    ])
    .expect_err("duplicate enchantments must not silently overwrite");

    assert_eq!(
        error,
        LootContextError::DuplicateEnchantment {
            enchantment: id("minecraft:fortune"),
        }
    );
}

#[test]
fn absent_tool_context_has_zero_silk_touch_fortune_and_looting() {
    let tool = LootContextItem::empty();

    assert!(tool.item().is_none());
    assert_eq!(tool.silk_touch_level(), 0);
    assert_eq!(tool.fortune_level(), 0);
    assert_eq!(tool.looting_level(), 0);
}

#[test]
fn block_context_applies_silk_touch_fortune_and_probability_boundaries() {
    let loot = load_block_table(
        "test_ore",
        r#"{
          "random_sequence":"test:blocks/test_ore",
          "pools":[{
            "entries":[{
              "type":"minecraft:alternatives",
              "children":[{
                "type":"minecraft:item",
                "conditions":[{
                  "condition":"minecraft:match_tool",
                  "predicate":{"predicates":{"minecraft:enchantments":[{
                    "enchantments":"minecraft:silk_touch",
                    "levels":{"min":1}
                  }]}}
                }],
                "name":"minecraft:test_ore"
              },{
                "type":"minecraft:item",
                "functions":[{
                  "enchantment":"minecraft:fortune",
                  "formula":"minecraft:uniform_bonus_count",
                  "function":"minecraft:apply_bonus",
                  "parameters":{"bonusMultiplier":1}
                }],
                "name":"minecraft:gem"
              }]
            }]
          },{
            "entries":[{
              "type":"minecraft:item",
              "conditions":[{"condition":"minecraft:random_chance","chance":0.0}],
              "name":"minecraft:never"
            }]
          },{
            "entries":[{
              "type":"minecraft:item",
              "conditions":[{"condition":"minecraft:random_chance","chance":1.0}],
              "name":"minecraft:always"
            }]
          }]
        }"#,
    );
    let block = id("minecraft:test_ore");
    assert_eq!(
        loot.block_random_sequence(&block),
        Some(&id("test:blocks/test_ore"))
    );

    let empty = LootContextItem::empty();
    let regular = loot
        .evaluate_block(&block_context(
            &block,
            &[],
            &empty,
            Some("test:blocks/test_ore"),
            7,
        ))
        .unwrap()
        .unwrap();
    assert_eq!(
        regular
            .iter()
            .map(|drop| drop.item.as_str())
            .collect::<Vec<_>>(),
        ["minecraft:gem", "minecraft:always"]
    );

    let fortune = LootContextItem::new(id("minecraft:diamond_pickaxe"))
        .try_with_enchantment(id("minecraft:fortune"), 3)
        .unwrap();
    let first = loot
        .evaluate_block(&block_context(
            &block,
            &[],
            &fortune,
            Some("test:blocks/test_ore"),
            0x5eed,
        ))
        .unwrap()
        .unwrap();
    let second = loot
        .evaluate_block(&block_context(
            &block,
            &[],
            &fortune,
            Some("test:blocks/test_ore"),
            0x5eed,
        ))
        .unwrap()
        .unwrap();
    assert_eq!(
        first, second,
        "an explicit seed must make evaluation replayable"
    );
    assert!(matches!(first[0].count, LootCount::Fixed(1..=4)));

    let silk = LootContextItem::new(id("minecraft:diamond_pickaxe"))
        .try_with_enchantment(id("minecraft:silk_touch"), 1)
        .unwrap();
    let silk_drops = loot
        .evaluate_block(&block_context(
            &block,
            &[],
            &silk,
            Some("test:blocks/test_ore"),
            7,
        ))
        .unwrap()
        .unwrap();
    assert_eq!(silk_drops[0], LootDrop::single(block));
}

#[test]
fn explosion_context_validates_radius_and_covers_survival_boundaries() {
    for radius in [0.0, -1.0, f32::INFINITY, f32::NEG_INFINITY, f32::NAN] {
        assert!(matches!(
            LootExplosion::try_new(radius),
            Err(LootContextError::InvalidExplosionRadius { .. })
        ));
    }

    let certain = LootExplosion::try_new(1.0).unwrap();
    assert!(certain.survives(0.0));
    assert!(certain.survives(1.0));

    let minimum = LootExplosion::try_new(f32::MAX).unwrap();
    assert!(minimum.survives(0.0));
    assert!(!minimum.survives(f32::EPSILON));
}

#[test]
fn block_context_explosion_decay_is_seeded_and_count_overflow_is_bounded() {
    let loot = load_block_table(
        "dense",
        r#"{
          "pools":[{
            "entries":[{
              "type":"minecraft:item",
              "functions":[
                {"function":"minecraft:set_count","count":8},
                {"function":"minecraft:explosion_decay"}
              ],
              "name":"minecraft:fragment"
            }]
          }]
        }"#,
    );
    let block = id("minecraft:dense");
    let empty = LootContextItem::empty();
    let explosion = LootExplosion::try_new(4.0).unwrap();
    let context = block_context(&block, &[], &empty, None, 42).with_explosion(explosion);
    let first = loot.evaluate_block(&context).unwrap().unwrap();
    let second = loot.evaluate_block(&context).unwrap().unwrap();
    assert_eq!(first, second);

    let oversized = load_block_table(
        "oversized_decay",
        r#"{
          "pools":[{
            "entries":[{
              "type":"minecraft:item",
              "functions":[
                {"function":"minecraft:set_count","count":64},
                {
                  "enchantment":"minecraft:fortune",
                  "formula":"minecraft:uniform_bonus_count",
                  "function":"minecraft:apply_bonus",
                  "parameters":{"bonusMultiplier":4294967295}
                },
                {"function":"minecraft:explosion_decay"}
              ],
              "name":"minecraft:fragment"
            }]
          }]
        }"#,
    );
    let oversized_block = id("minecraft:oversized_decay");
    let max_fortune = LootContextItem::new(id("minecraft:diamond_pickaxe"))
        .try_with_enchantment(
            id("minecraft:fortune"),
            u32::from(MAX_LOOT_ENCHANTMENT_LEVEL),
        )
        .unwrap();
    let error = oversized
        .evaluate_block(
            &block_context(&oversized_block, &[], &max_fortune, None, 42).with_explosion(explosion),
        )
        .expect_err("decay work must be bounded before per-item iteration");
    assert!(matches!(
        error,
        BlockLootEvaluationError::ArithmeticOverflow { .. }
    ));

    assert!(matches!(
        FortuneBonus::UniformBonusCount {
            bonus_multiplier: u32::MAX,
        }
        .try_apply(
            u32::MAX,
            u32::from(MAX_LOOT_ENCHANTMENT_LEVEL),
            &mut context::LootRandom::new(u64::MAX),
        ),
        Err(BlockLootEvaluationError::ArithmeticOverflow { .. })
    ));
    assert_eq!(
        LootCount::UniformInclusive {
            min: 0,
            max: u32::MAX,
        }
        .try_sample(u64::MAX)
        .unwrap(),
        u32::MAX
    );
}

#[test]
fn block_context_bounds_binomial_rolls_and_handles_zero_one_probabilities() {
    let loot = load_block_table(
        "bounded_bonus",
        &format!(
            r#"{{
              "pools":[
                {{
                  "entries":[{{
                    "type":"minecraft:item",
                    "functions":[{{
                      "enchantment":"minecraft:fortune",
                      "formula":"minecraft:binomial_with_bonus_count",
                      "function":"minecraft:apply_bonus",
                      "parameters":{{"extra":3,"probability":0.0}}
                    }}],
                    "name":"minecraft:zero"
                  }}]
                }},
                {{
                  "entries":[{{
                    "type":"minecraft:item",
                    "functions":[{{
                      "enchantment":"minecraft:fortune",
                      "formula":"minecraft:binomial_with_bonus_count",
                      "function":"minecraft:apply_bonus",
                      "parameters":{{"extra":3,"probability":1.0}}
                    }}],
                    "name":"minecraft:one"
                  }}]
                }},
                {{
                  "entries":[{{
                    "type":"minecraft:item",
                    "functions":[{{
                      "enchantment":"minecraft:fortune",
                      "formula":"minecraft:binomial_with_bonus_count",
                      "function":"minecraft:apply_bonus",
                      "parameters":{{"extra":{},"probability":0.5}}
                    }}],
                    "name":"minecraft:too_many"
                  }}]
                }}
              ]
            }}"#,
            MAX_BLOCK_BONUS_ROLLS + 1
        ),
    );
    let block = id("minecraft:bounded_bonus");
    let tool = LootContextItem::empty();
    let error = loot
        .evaluate_block(&block_context(&block, &[], &tool, None, 13))
        .expect_err("crafted bonus rounds must fail before iteration");
    assert_eq!(
        error,
        BlockLootEvaluationError::BonusRollLimitExceeded {
            actual: u64::from(MAX_BLOCK_BONUS_ROLLS) + 1,
            maximum: u64::from(MAX_BLOCK_BONUS_ROLLS),
        }
    );

    let bounded = load_block_table(
        "probabilities",
        r#"{
          "pools":[
            {
              "entries":[{
                "type":"minecraft:item",
                "functions":[{
                  "enchantment":"minecraft:fortune",
                  "formula":"minecraft:binomial_with_bonus_count",
                  "function":"minecraft:apply_bonus",
                  "parameters":{"extra":3,"probability":0.0}
                }],
                "name":"minecraft:zero"
              }]
            },
            {
              "entries":[{
                "type":"minecraft:item",
                "functions":[{
                  "enchantment":"minecraft:fortune",
                  "formula":"minecraft:binomial_with_bonus_count",
                  "function":"minecraft:apply_bonus",
                  "parameters":{"extra":3,"probability":1.0}
                }],
                "name":"minecraft:one"
              }]
            }
          ]
        }"#,
    );
    let block = id("minecraft:probabilities");
    let drops = bounded
        .evaluate_block(&block_context(&block, &[], &tool, None, 13))
        .unwrap()
        .unwrap();
    assert_eq!(drops[0].count, LootCount::Fixed(1));
    assert_eq!(drops[1].count, LootCount::Fixed(4));
}

#[test]
fn fortune_formulas_preserve_structural_draws_and_fail_closed_on_invalid_arithmetic() {
    fn next_after(seed: u64, draws: usize) -> u64 {
        let mut random = context::LootRandom::new(seed);
        for _ in 0..draws {
            random.next_u64();
        }
        random.next_u64()
    }

    let seed = 0x5eed;
    let mut uniform_zero = context::LootRandom::new(seed);
    assert_eq!(
        FortuneBonus::UniformBonusCount {
            bonus_multiplier: 17,
        }
        .try_apply(4, 0, &mut uniform_zero),
        Ok(4)
    );
    assert_eq!(uniform_zero.next_u64(), next_after(seed, 0));

    let mut ore_zero = context::LootRandom::new(seed);
    assert_eq!(FortuneBonus::OreDrops.try_apply(4, 0, &mut ore_zero), Ok(4));
    assert_eq!(ore_zero.next_u64(), next_after(seed, 0));

    for probability in [0.0, 1.0] {
        let mut binomial = context::LootRandom::new(seed);
        assert_eq!(
            FortuneBonus::BinomialWithBonusCount {
                extra_rounds: 3,
                probability,
            }
            .try_apply(4, 0, &mut binomial),
            Ok(if probability == 0.0 { 4 } else { 7 })
        );
        assert_eq!(binomial.next_u64(), next_after(seed, 0));
    }

    let mut nonfinite = context::LootRandom::new(seed);
    assert_eq!(
        FortuneBonus::BinomialWithBonusCount {
            extra_rounds: 1,
            probability: f32::NAN,
        }
        .try_apply(1, 0, &mut nonfinite),
        Err(BlockLootEvaluationError::InvalidProbability)
    );
    assert_eq!(nonfinite.next_u64(), next_after(seed, 0));

    let mut overflow = context::LootRandom::new(seed);
    assert_eq!(
        FortuneBonus::BinomialWithBonusCount {
            extra_rounds: 1,
            probability: 1.0,
        }
        .try_apply(u32::MAX, 0, &mut overflow),
        Err(BlockLootEvaluationError::ArithmeticOverflow {
            operation: "applying binomial Fortune bonus",
        })
    );
    assert_eq!(overflow.next_u64(), next_after(seed, 0));

    let mut oversized = context::LootRandom::new(seed);
    assert_eq!(
        FortuneBonus::BinomialWithBonusCount {
            extra_rounds: u32::MAX,
            probability: 0.5,
        }
        .try_apply(1, u32::from(MAX_LOOT_ENCHANTMENT_LEVEL), &mut oversized),
        Err(BlockLootEvaluationError::BonusRollLimitExceeded {
            actual: u64::from(u32::MAX) + u64::from(MAX_LOOT_ENCHANTMENT_LEVEL),
            maximum: u64::from(MAX_BLOCK_BONUS_ROLLS),
        })
    );
    assert_eq!(oversized.next_u64(), next_after(seed, 0));
}

#[test]
fn block_context_reports_unknown_blocks_and_samples_simple_fallbacks() {
    let known = id("minecraft:known");
    let unknown = id("minecraft:unknown");
    let loot = LootTables::from_drop_maps(BTreeMap::from([(
        known.clone(),
        LootDrop::uniform(id("minecraft:fragment"), u32::MAX, u32::MAX),
    )]));
    let tool = LootContextItem::empty();

    assert_eq!(
        loot.evaluate_block(&block_context(&unknown, &[], &tool, None, 1))
            .unwrap(),
        None
    );
    assert_eq!(loot.block_random_sequence(&unknown), None);
    assert_eq!(
        loot.evaluate_block(&block_context(&known, &[], &tool, None, u64::MAX))
            .expect_err("oversized fallback output must fail before publication"),
        BlockLootEvaluationError::OutputItemLimitExceeded {
            actual: u64::from(u32::MAX),
            maximum: MAX_BLOCK_OUTPUT_ITEMS,
        }
    );

    let fallback = LootTables::from_drop_maps(BTreeMap::from([(
        known.clone(),
        LootDrop::single(id("minecraft:fragment")),
    )]));
    let destructive = LootExplosion::try_new(f32::MAX).unwrap();
    assert_eq!(
        fallback
            .evaluate_block(&block_context(&known, &[], &tool, None, 1).with_explosion(destructive))
            .unwrap(),
        Some(Vec::new())
    );
}
