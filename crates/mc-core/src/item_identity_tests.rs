//! Exercise the same registered carriers through menus, hoppers and loaded machines.
use std::sync::Arc;

use crate::boundary::BlockPos;
use crate::crafter::tests::{block, fixture, stack};
use crate::redstone::containers;
use crate::tick::TickState;
use mc_data::item_components::{CustomItemDefinition, ItemFacts};
use mc_data::recipes::{CookingKind, parse_datapack_recipe};
use mc_data::{Identifier, ItemStack};
use mc_inventory::furnace::FurnaceState;
use mc_inventory::{ClickMode, Menu, MenuKind, PlayerInventory};

const MACHINE: (i32, i32, i32) = (8, 201, 8);

pub(crate) fn register(state: &mut TickState, carriers: &[&str]) {
    let registry = Arc::make_mut(&mut state.registry);
    let definitions = carriers.iter().map(|name| CustomItemDefinition {
        id: Identifier::parse(format!("test:{name}")).unwrap(),
        carrier: Identifier::parse(format!("minecraft:{name}")).unwrap(),
        name: format!("Custom {name}"),
        crafting_ingredient: None,
        facts: ItemFacts {
            max_stack_size: Some(64),
            ..Default::default()
        },
    });
    registry.item_facts = std::mem::take(&mut registry.item_facts)
        .with_custom_items(definitions, &registry.items)
        .unwrap();
}

pub(crate) fn custom(state: &TickState, name: &str, count: i32) -> ItemStack {
    stack(state, name, count).with_item_model(Identifier::parse(format!("test:{name}")).unwrap())
}

pub(crate) fn decorated(state: &TickState, name: &str, count: i32) -> ItemStack {
    stack(state, name, count)
        .with_custom_name("Keepsake")
        .with_item_model(Identifier::parse("test:unregistered").unwrap())
}

fn place(state: &mut TickState, cell: (i32, i32, i32), name: &str, props: &[(&str, &str)]) {
    let (x, y, z) = cell;
    let id = block(state, name, props);
    state.world.set_block(x, y, z, id);
    state.world.fold_overlay();
    containers::register(state, BlockPos { x, y, z });
}

#[test]
fn menu_placement_keeps_custom_fuel_bottles_and_ingredients_on_the_cursor() {
    let (mut state, _) = fixture(None);
    register(
        &mut state,
        &["coal", "bucket", "potion", "nether_wart", "blaze_powder"],
    );
    let rules = state.registry.item_rules();
    let furnace = MenuKind::Furnace(CookingKind::Furnace);
    for (kind, slot, name) in [
        (furnace, 1, "coal"),
        (furnace, 1, "bucket"),
        (MenuKind::BrewingStand, 0, "potion"),
        (MenuKind::BrewingStand, 3, "nether_wart"),
        (MenuKind::BrewingStand, 4, "blaze_powder"),
    ] {
        let mut menu = Menu::new(1, kind);
        let mut inventory = PlayerInventory::default();
        let mut slots = vec![ItemStack::EMPTY; kind.container_size()];
        let wrong = stack(&state, name, 1).with_item_model(
            Identifier::parse(if name == "coal" {
                "test:bucket"
            } else {
                "test:coal"
            })
            .unwrap(),
        );
        for rejected in [custom(&state, name, 1), wrong] {
            menu.carried = rejected.clone();
            menu.click(
                &rules,
                &mut inventory,
                &mut slots,
                menu.state_id,
                slot,
                0,
                ClickMode::Pickup,
                false,
            );
            assert_eq!(menu.carried, rejected, "{name}");
            assert!(slots[slot as usize].is_empty());
        }
        menu.carried = decorated(&state, name, 1);
        menu.click(
            &rules,
            &mut inventory,
            &mut slots,
            menu.state_id,
            slot,
            0,
            ClickMode::Pickup,
            false,
        );
        assert!(menu.carried.is_empty(), "{name}");
        assert_eq!(slots[slot as usize], decorated(&state, name, 1));
    }
}

#[test]
fn furnace_refuses_loaded_custom_fuel_and_only_cooks_an_explicit_custom_input() {
    let (mut state, _) = fixture(None);
    register(&mut state, &["coal", "raw_iron", "lava_bucket"]);
    let ore = stack(&state, "raw_iron", 2);
    let fuel = decorated(&state, "coal", 2);
    let custom_ore = custom(&state, "raw_iron", 2);
    let kind = CookingKind::Furnace;
    for (input, fuel) in [
        (ore.clone(), custom(&state, "coal", 2)),
        (ore.clone(), custom(&state, "lava_bucket", 1)),
        (
            ore.clone(),
            stack(&state, "coal", 2).with_item_model(Identifier::parse("test:raw_iron").unwrap()),
        ),
        (custom_ore.clone(), fuel.clone()),
    ] {
        let mut furnace = FurnaceState::default();
        let mut slots = [input.clone(), fuel.clone(), ItemStack::EMPTY];
        furnace.catch_up(&state.registry.item_rules(), kind, &mut slots, 200);
        assert_eq!(slots, [input, fuel, ItemStack::EMPTY]);
        assert!(!furnace.is_lit());
    }
    let recipe = parse_datapack_recipe(
        Identifier::parse("test:refine").unwrap(),
        r#"{"type":"minecraft:smelting","ingredient":"test:raw_iron","result":{"id":"minecraft:gold_ingot"},"cookingtime":200}"#,
    )
    .unwrap();
    Arc::make_mut(&mut state.registry).recipes.push(recipe);
    for (mut input, product) in [(custom_ore, "gold_ingot"), (ore, "iron_ingot")] {
        let mut furnace = FurnaceState::default();
        let mut slots = [input.clone(), fuel.clone(), ItemStack::EMPTY];
        furnace.catch_up(&state.registry.item_rules(), kind, &mut slots, 200);
        input.count = 1;
        assert_eq!(
            slots,
            [
                input,
                decorated(&state, "coal", 1),
                stack(&state, product, 1)
            ]
        );
    }
}

#[test]
fn furnace_quick_move_leaves_custom_ore_and_fuel_in_player_custody() {
    let (mut state, _) = fixture(None);
    register(&mut state, &["raw_iron", "coal"]);
    let rules = state.registry.item_rules();
    let kind = CookingKind::Furnace;
    let mut menu = Menu::new(1, MenuKind::Furnace(kind));
    let mut inventory = PlayerInventory::default();
    let mut slots = [ItemStack::EMPTY, ItemStack::EMPTY, ItemStack::EMPTY];
    for (index, name) in ["raw_iron", "coal"].into_iter().enumerate() {
        let special = custom(&state, name, 2);
        for item in [special.clone(), decorated(&state, name, 2)] {
            inventory.slots[9] = item;
            menu.click(
                &rules,
                &mut inventory,
                &mut slots,
                menu.state_id,
                3,
                0,
                ClickMode::QuickMove,
                false,
            );
            assert!(inventory.slots[..9].contains(&special));
        }
        assert_eq!(slots[index], decorated(&state, name, 2));
    }
    FurnaceState::default().catch_up(&rules, kind, &mut slots, 200);
    assert_eq!(slots[0], decorated(&state, "raw_iron", 1));
    assert_eq!(slots[1], decorated(&state, "coal", 1));
    assert_eq!(slots[2], stack(&state, "iron_ingot", 1));
}

#[test]
fn drying_sponge_fills_only_a_vanilla_bucket_in_an_already_lit_furnace() {
    let (mut state, _) = fixture(None);
    register(&mut state, &["bucket"]);
    let rules = state.registry.item_rules();
    let kind = CookingKind::Furnace;
    for (bucket, expected) in [
        (custom(&state, "bucket", 1), custom(&state, "bucket", 1)),
        (
            decorated(&state, "bucket", 1),
            stack(&state, "water_bucket", 1),
        ),
    ] {
        let mut slots = [
            stack(&state, "wet_sponge", 1),
            stack(&state, "coal", 1),
            ItemStack::EMPTY,
        ];
        let mut furnace = FurnaceState::default();
        furnace.tick(&rules, kind, &mut slots);
        assert!(slots[1].is_empty());
        slots[1] = bucket;
        furnace.catch_up(&rules, kind, &mut slots, 199);
        assert_eq!(
            slots,
            [ItemStack::EMPTY, expected, stack(&state, "sponge", 1)]
        );
    }
}

#[test]
fn hoppers_skip_custom_machine_inputs_and_move_one_decorated_item() {
    let (mut state, _) = fixture(None);
    register(
        &mut state,
        &["coal", "potion", "blaze_powder", "nether_wart"],
    );
    let transfers = [
        ((3, 201, 3), (4, 201, 3), "east", "furnace", 1, "coal"),
        (
            (6, 201, 3),
            (7, 201, 3),
            "east",
            "brewing_stand",
            0,
            "potion",
        ),
        (
            (9, 201, 3),
            (10, 201, 3),
            "east",
            "brewing_stand",
            4,
            "blaze_powder",
        ),
        (
            (10, 202, 3),
            (10, 201, 3),
            "down",
            "brewing_stand",
            3,
            "nether_wart",
        ),
    ];
    for (source, target, facing, machine, _, name) in transfers {
        place(&mut state, target, machine, &[]);
        place(&mut state, source, "hopper", &[("facing", facing)]);
        let items = [custom(&state, name, 1), decorated(&state, name, 1)];
        state.block_entities.get_mut(&source).unwrap().slots[..2].clone_from_slice(&items);
    }
    crate::redstone::run(&mut state, &mut Vec::new(), &mut Vec::new());
    for (source, target, _, _, index, name) in transfers {
        let slots = &state.block_entities[&source].slots;
        assert_eq!(slots[0], custom(&state, name, 1));
        assert!(slots[1].is_empty(), "{name}");
        assert_eq!(
            state.block_entities[&target].slots[index],
            decorated(&state, name, 1)
        );
    }
}

#[test]
fn bottom_hoppers_only_take_vanilla_bucket_and_bottle_remainders() {
    let (mut state, _) = fixture(None);
    register(&mut state, &["bucket", "glass_bottle"]);
    for (x, machine, index, name) in [
        (3, "furnace", 1, "bucket"),
        (6, "brewing_stand", 3, "glass_bottle"),
    ] {
        for (z, allowed) in [(3, false), (6, true)] {
            let hopper = (x, 201, z);
            let target = (x, 202, z);
            place(&mut state, hopper, "hopper", &[]);
            place(&mut state, target, machine, &[]);
            let item = if allowed {
                decorated(&state, name, 1)
            } else {
                custom(&state, name, 1)
            };
            state.block_entities.get_mut(&target).unwrap().slots[index] = item.clone();
            crate::redstone::run(&mut state, &mut Vec::new(), &mut Vec::new());
            let source = &state.block_entities[&target].slots[index];
            let dest = &state.block_entities[&hopper].slots[0];
            if allowed {
                assert!(source.is_empty());
                assert_eq!(dest, &item);
            } else {
                assert_eq!(source, &item);
                assert!(dest.is_empty());
            }
        }
    }
}

fn stand() -> TickState {
    let (mut state, _) = fixture(None);
    register(&mut state, &["potion", "nether_wart", "blaze_powder"]);
    place(&mut state, MACHINE, "brewing_stand", &[]);
    let mut water = stack(&state, "potion", 1);
    water.extended_mut().potion = Some(Identifier::parse("minecraft:water").unwrap());
    let special = water
        .clone()
        .with_item_model(Identifier::parse("test:potion").unwrap());
    let slots = vec![
        water,
        special,
        ItemStack::EMPTY,
        decorated(&state, "nether_wart", 2),
        decorated(&state, "blaze_powder", 2),
    ];
    state.block_entities.get_mut(&MACHINE).unwrap().slots = slots;
    state
}

fn brew(state: &mut TickState, ticks: usize) {
    for _ in 0..ticks {
        state.tick += 1;
        crate::brewing::run(state, &mut Vec::new(), &mut Vec::new());
    }
}

#[test]
fn stand_never_burns_loaded_custom_powder_or_starts_with_custom_wart() {
    let mut state = stand();
    let mut expected = state.block_entities[&MACHINE].slots.clone();
    let powder = custom(&state, "blaze_powder", 2);
    state.block_entities.get_mut(&MACHINE).unwrap().slots[4] = powder.clone();
    brew(&mut state, 1);
    assert_eq!(state.block_entities[&MACHINE].slots[4], powder);
    assert_eq!(state.brewing[&MACHINE].fuel, 0);
    assert_eq!(state.brewing[&MACHINE].brew_time, 0);
    expected[3] = custom(&state, "nether_wart", 2);
    state.block_entities.get_mut(&MACHINE).unwrap().slots = expected.clone();
    brew(&mut state, 1);
    expected[4].count -= 1;
    assert_eq!(state.block_entities[&MACHINE].slots, expected);
    assert_eq!(state.brewing[&MACHINE].fuel, 20);
    assert_eq!(state.brewing[&MACHINE].brew_time, 0);
}

#[test]
fn last_tick_custom_ingredient_cancels_and_only_vanilla_bottles_brew() {
    let mut state = stand();
    brew(&mut state, 400);
    assert_eq!(state.brewing[&MACHINE].brew_time, 1);
    let wart = custom(&state, "nether_wart", 2);
    state.block_entities.get_mut(&MACHINE).unwrap().slots[3] = wart;
    let before = state.block_entities[&MACHINE].slots.clone();
    brew(&mut state, 1);
    assert_eq!(state.block_entities[&MACHINE].slots, before);
    assert_eq!(state.brewing[&MACHINE].brew_time, 0);
    assert_eq!(state.brewing[&MACHINE].fuel, 19);
    let ordinary = decorated(&state, "nether_wart", 2);
    state.block_entities.get_mut(&MACHINE).unwrap().slots[3] = ordinary;
    brew(&mut state, 401);
    let slots = &state.block_entities[&MACHINE].slots;
    assert_eq!(
        slots[0].extended().potion.as_ref().unwrap().path(),
        "awkward"
    );
    assert_eq!(slots[1], before[1]);
    assert_eq!(slots[3], decorated(&state, "nether_wart", 1));
    assert_eq!(slots[4], decorated(&state, "blaze_powder", 1));
    assert_eq!(state.brewing[&MACHINE].fuel, 18);
}
