use super::*;

fn tables(names: &[&str]) -> Tables {
    let names: Vec<String> = names.iter().map(|name| (*name).into()).collect();
    Tables {
        items: IdMap::by_name(
            [("stick", 10), ("brick", 11)],
            [("stick", 3), ("brick", 4)],
            |_| None,
        ),
        legacy_brick: 4,
        components: IdMap::by_name(
            names
                .iter()
                .enumerate()
                .map(|(id, n)| (n.as_str(), id as u32)),
            names
                .iter()
                .enumerate()
                .map(|(id, n)| (n.as_str(), id as u32)),
            |_| None,
        ),
        component_shapes: Components::new(&names, &names),
        ..Tables::default()
    }
}

#[test]
fn equippable_remaps_sound_and_entity_holders_on_both_adjacent_steps() {
    for (lower, upper) in [(775, 776), (776, 777)] {
        let mut t = tables(&["equippable"]);
        t.formats.lower = lower;
        t.formats.upper = upper;
        t.sounds = IdMap::by_name(
            [("equip", 5), ("shear", 6)],
            [("equip", 7), ("shear", 8)],
            |_| None,
        );
        t.entities = IdMap::by_name([("zombie", 2)], [("zombie", 9)], |_| None);
        for named in [false, true] {
            let mut source = vec![1, 10, 1, 0, 0, 4, 6, 1];
            source
                .write_string("krasnokamen_battle:holy", 32767)
                .unwrap();
            source.extend([0, 1]);
            if named {
                source.write_varint(0);
                source.write_string("minecraft:test", 32767).unwrap();
            } else {
                source.extend([2, 2]);
            }
            source.extend([1, 1, 1, 0, 0, 7]);
            let mut legacy = Vec::new();
            let mut input = source.as_slice();
            stack(&t, To::Legacy, &mut input, &mut legacy).unwrap();
            assert!(input.is_empty());
            let mut restored = Vec::new();
            let mut input = legacy.as_slice();
            stack(&t, To::Canonical, &mut input, &mut restored).unwrap();
            assert!(input.is_empty());
            assert_eq!(restored, source);
            assert_eq!(legacy[6], 8);
            assert_eq!(*legacy.last().unwrap(), 9);
        }
    }
}

#[test]
fn nested_templates_are_item_first_not_optional_slots() {
    let t = tables(&["use_remainder", "bundle_contents", "container"]);
    for (component, payload, expected) in [
        (0, vec![10, 2, 0, 0], vec![3, 2, 0, 0]),
        (1, vec![1, 10, 2, 0, 0], vec![1, 3, 2, 0, 0]),
        (2, vec![2, 0, 1, 10, 2, 0, 0], vec![2, 0, 1, 3, 2, 0, 0]),
    ] {
        let mut body = vec![1, 10, 1, 0, component];
        body.extend(payload);
        let mut r = body.as_slice();
        let mut out = Vec::new();
        stack(&t, To::Legacy, &mut r, &mut out).unwrap();
        let mut wanted = vec![1, 3, 1, 0, component];
        wanted.extend(expected);
        assert_eq!(out, wanted);
        assert!(r.is_empty());
        let mut roundtrip = Vec::new();
        stack(&t, To::Canonical, &mut out.as_slice(), &mut roundtrip).unwrap();
        assert_eq!(roundtrip, body);
    }
}

#[test]
fn empty_death_protection_needs_no_effect_registry_mapping() {
    let t = tables(&["death_protection"]);
    let source = [1, 10, 1, 0, 0, 0];
    let mut input = source.as_slice();
    let mut legacy = Vec::new();
    stack(&t, To::Legacy, &mut input, &mut legacy).unwrap();
    assert!(input.is_empty());
    assert_eq!(legacy, [1, 3, 1, 0, 0, 0]);
}

#[test]
fn death_protection_remaps_action_effect_and_sound_holders_both_ways() {
    let mut t = tables(&["death_protection"]);
    t.registry_ids.insert(
        "consume_effect_type".into(),
        IdMap::by_name(
            [("remove", 1), ("sound", 4)],
            [("remove", 4), ("sound", 1)],
            |_| None,
        ),
    );
    t.registry_ids.insert(
        "mob_effect".into(),
        IdMap::by_name([("speed", 2)], [("speed", 8)], |_| None),
    );
    t.sounds = IdMap::by_name([("bell", 5)], [("bell", 7)], |_| None);
    // Two actions: one direct effect holder set, then one registered sound holder.
    let source = [1, 10, 1, 0, 0, 2, 1, 2, 2, 4, 6];
    let expected = [1, 3, 1, 0, 0, 2, 4, 2, 8, 1, 8];
    let mut input = source.as_slice();
    let mut legacy = Vec::new();
    stack(&t, To::Legacy, &mut input, &mut legacy).unwrap();
    assert!(input.is_empty());
    assert_eq!(legacy, expected);
    let mut input = legacy.as_slice();
    let mut canonical = Vec::new();
    stack(&t, To::Canonical, &mut input, &mut canonical).unwrap();
    assert!(input.is_empty());
    assert_eq!(canonical, source);
}

#[test]
fn death_protection_hidden_effect_limit_matches_canonical_codec_in_both_directions() {
    let mut t = tables(&["death_protection"]);
    t.registry_ids.insert(
        "consume_effect_type".into(),
        IdMap::by_name([("apply", 0)], [("apply", 0)], |_| None),
    );
    t.registry_ids.insert(
        "mob_effect".into(),
        IdMap::by_name([("speed", 2)], [("speed", 8)], |_| None),
    );
    for depth in [8, 9, 31, 32] {
        for to in [To::Legacy, To::Canonical] {
            let (source_item, source_effect, target_item, target_effect) = match to {
                To::Legacy => (10, 2, 3, 8),
                To::Canonical => (3, 8, 10, 2),
            };
            let mut source = vec![1, source_item, 1, 0, 0, 1, 0, 1, source_effect];
            for level in 0..=depth {
                source.extend([0, 1, 0, 1, 1, u8::from(level < depth)]);
            }
            source.extend(1.0_f32.to_be_bytes());
            let mut result = Vec::new();
            let translated = stack(&t, to, &mut source.as_slice(), &mut result);
            if depth == 32 {
                assert!(translated.is_err(), "depth {depth}, {to:?}");
            } else {
                translated.unwrap();
                let mut expected = source;
                expected[1] = target_item;
                expected[8] = target_effect;
                assert_eq!(result, expected, "depth {depth}, {to:?}");
            }
        }
    }
}

#[test]
fn pot_decorations_convert_optional_templates_to_four_item_ids() {
    let t = tables(&["pot_decorations"]);
    let body = [1, 10, 1, 0, 0, 1, 10, 1, 0, 0, 0, 1, 11, 1, 0, 0, 0];
    let mut r = body.as_slice();
    let mut out = Vec::new();
    stack(&t, To::Legacy, &mut r, &mut out).unwrap();
    assert!(r.is_empty());
    assert_eq!(out, [1, 3, 1, 0, 0, 4, 3, 4, 4, 4]);
    let mut canonical = Vec::new();
    stack(&t, To::Canonical, &mut out.as_slice(), &mut canonical).unwrap();
    assert_eq!(&canonical[..5], &[1, 10, 1, 0, 0]);
    assert_eq!(
        &canonical[5..],
        &[
            1, 10, 1, 0, 0, 1, 11, 1, 0, 0, 1, 11, 1, 0, 0, 1, 11, 1, 0, 0
        ]
    );
}

#[test]
fn every_emitted_component_has_a_walker() {
    for (name, _) in mc_data::data_component_types_26_1_2::ITEM_COMPONENT_CODECS {
        assert!(payload(name).is_some(), "missing walker for {name}");
    }
}

#[test]
fn chicken_variant_component_remaps_registry_ids_in_both_directions() {
    let mut t = tables(&["chicken/variant", "max_stack_size"]);
    t.registry_ids.insert(
        "chicken_variant".into(),
        IdMap::by_name(
            [("cold", 0), ("warm", 2)],
            [("cold", 2), ("warm", 0)],
            |_| None,
        ),
    );
    // ChickenVariant.STREAM_CODEC -> ByteBufCodecs.holderRegistry -> direct
    // registry VarInt (26.1.2 javap, ChickenVariant and ByteBufCodecs$29).
    let source = [1, 10, 2, 0, 0, 0, 1, 32];
    let mut input = source.as_slice();
    let mut legacy = Vec::new();
    stack(&t, To::Legacy, &mut input, &mut legacy).unwrap();
    assert!(input.is_empty());
    assert_eq!(legacy, [1, 3, 2, 0, 0, 2, 1, 32]);
    let mut back = Vec::new();
    let mut input = legacy.as_slice();
    stack(&t, To::Canonical, &mut input, &mut back).unwrap();
    assert!(input.is_empty());
    assert_eq!(back, source);
    let mut unknown = [1, 10, 1, 0, 0, 1].as_slice();
    assert!(stack(&t, To::Legacy, &mut unknown, &mut Vec::new()).is_err());
}

#[test]
fn native_only_components_are_consumed_before_legacy_omission() {
    // These 14 names are absent from the local 26.1.2 component registry.
    // Payload bytes follow the 26.3 component-codec fixtures.
    let mut sign = Vec::new();
    for line in ["A", "B", "C", "D"] {
        mc_nbt::write_network_value(&mut sign, &mc_nbt::Tag::String(line.into())).unwrap();
    }
    sign.extend([0, 11, 1]); // no filtered lines, blue, glowing
    let mut fuel = vec![1];
    fuel.extend(1600_i32.to_be_bytes());
    fuel.push(1);
    fuel.extend(1.5_f32.to_be_bytes());
    let mut visibility = vec![0];
    visibility
        .write_string("minecraft:skeletons", 32767)
        .unwrap();
    visibility.extend(0.5_f32.to_be_bytes());
    for (name, payload) in [
        ("attack_animation", vec![2, 130, 1]),
        ("interact_animation", vec![1, 6]),
        ("block_transformer", vec![0]),
        ("villager_food", vec![130, 1]),
        ("sulfur_cube_content", vec![11, 2, 1, 0, 1, 120]),
        ("compostable", vec![1, 0, 0, 0, 2]),
        ("cooking_fuel", fuel.clone()),
        ("brewing_fuel", fuel),
        ("mob_visibility", visibility),
        ("provides_pottery_pattern", vec![0]),
        ("sign_text_front", sign.clone()),
        ("sign_text_back", sign),
        ("waxed", vec![]),
        ("cushion/color", vec![14]),
    ] {
        let mut t = tables(&[name, "max_stack_size"]);
        t.components = IdMap::by_name(
            [(name, 0), ("max_stack_size", 1)],
            [("max_stack_size", 0)],
            |_| None,
        );
        // Follow the omitted component with a retained component and another
        // stack, catching payload under/over-consumption including nested patches.
        let mut body = vec![1, 10, 2, 0, 0];
        body.extend(payload);
        body.extend([1, 32, 2, 11, 0, 0]);
        let mut cursor = body.as_slice();
        let mut legacy = Vec::new();
        stack(&t, To::Legacy, &mut cursor, &mut legacy)
            .unwrap_or_else(|error| panic!("{name}: {error:#}"));
        stack(&t, To::Legacy, &mut cursor, &mut legacy).unwrap();
        assert!(cursor.is_empty(), "{name}");
        assert_eq!(legacy, [1, 3, 1, 0, 0, 32, 2, 4, 0, 0], "{name}");
    }
    let t = tables(&["attack_animation"]);
    let mut truncated = [1, 10, 1, 0, 0, 2].as_slice();
    assert!(stack(&t, To::Legacy, &mut truncated, &mut Vec::new()).is_err());
}

#[test]
fn intermediate_sulfur_content_retains_and_remaps_its_nested_template() {
    let mut t = tables(&["sulfur_cube_content", "max_stack_size"]);
    t.formats = super::super::tables::Formats {
        upper: 777,
        lower: 776,
    };
    let source = [1, 10, 1, 0, 0, 11, 2, 1, 0, 1, 32];
    let mut input = source.as_slice();
    let mut intermediate = Vec::new();
    stack(&t, To::Legacy, &mut input, &mut intermediate).unwrap();
    assert!(input.is_empty());
    assert_eq!(intermediate, [1, 3, 1, 0, 0, 4, 2, 1, 0, 1, 32]);
    let mut back = Vec::new();
    stack(&t, To::Canonical, &mut intermediate.as_slice(), &mut back).unwrap();
    assert_eq!(back, source);
}

#[test]
fn bucket_entity_data_maps_between_canonical_61_and_legacy_59_verbatim() {
    let mut t = tables(&[]);
    t.components = IdMap::by_name(
        [("bucket_entity_data", 61)],
        [("bucket_entity_data", 59)],
        |_| None,
    );
    let mut canonical = vec![String::new(); 62];
    canonical[61] = "minecraft:bucket_entity_data".into();
    let mut legacy_names = vec![String::new(); 60];
    legacy_names[59] = "minecraft:bucket_entity_data".into();
    t.component_shapes = Components::new(&canonical, &legacy_names);
    let payload = vec![
        10, 5, 0, 6, b'H', b'e', b'a', b'l', b't', b'h', 0x41, 0xa0, 0, 0, 3, 0, 3, b'A', b'g',
        b'e', 0, 0, 0, 5, 1, 0, 9, b'A', b'g', b'e', b'L', b'o', b'c', b'k', b'e', b'd', 1, 0,
    ];
    let mut body = vec![1, 10, 1, 0, 61];
    body.extend_from_slice(&payload);
    let mut input = body.as_slice();
    let mut legacy = Vec::new();
    stack(&t, To::Legacy, &mut input, &mut legacy).unwrap();
    assert!(input.is_empty());
    let mut expected = vec![1, 3, 1, 0, 59];
    expected.extend_from_slice(&payload);
    assert_eq!(legacy, expected);
    let mut input = legacy.as_slice();
    let mut restored = Vec::new();
    stack(&t, To::Canonical, &mut input, &mut restored).unwrap();
    assert!(input.is_empty());
    assert_eq!(restored, body);
}
