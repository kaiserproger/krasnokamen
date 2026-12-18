//! Sibling regression gates for the availability classifier.
//!
//! Deterministic source-only fixtures (`&[]` stock images): shepherd presence,
//! sheep color/radius/age gating, positive real-sheep wool, and
//! representative supported/unsupported raws, plus the recipe-expansion
//! diagnostic (bed reports wool, not planks, when wood is covered).

use super::{Image, SourceReason, Sources};
use crate::entities::EntitySlot;
use crate::settlements::SettlementId;
use crate::settlements::allocator::tests::{test_state, villager};
use crate::settlements::buildings::{Building, BuildingId, BuildingKind};
use crate::tick::TickState;
use mc_script::ScriptWorldBounds;
use mc_villager::{Activity, VillagerProfession};

fn state() -> TickState {
    test_state()
}

fn missing_explanation(
    state: &TickState,
    id: SettlementId,
    item: u32,
    images: &[Image],
) -> Option<(u32, SourceReason)> {
    // Ask about one unit through the same physical deficit filter as waiting_with.
    crate::settlements::construction_crafting::missing_base(state, &[(item, 1)], images).first()?;
    Sources::new(state, state.settlements.get(id).unwrap(), images).missing_explanation(item)
}

fn missing_source(state: &TickState, id: SettlementId, item: u32, images: &[Image]) -> Option<u32> {
    missing_explanation(state, id, item, images).map(|(leaf, _)| leaf)
}

fn can_produce(state: &TickState, id: SettlementId, item: u32, images: &[Image]) -> bool {
    missing_source(state, id, item, images).is_none()
}

fn item(state: &TickState, name: &str) -> u32 {
    state
        .registry
        .items
        .id_of(&mc_data::Identifier::parse(name).unwrap())
        .unwrap()
}

fn settle(state: &mut TickState) -> SettlementId {
    state
        .settlements
        .create(
            &mut state.settlement_sequence,
            "source".into(),
            "owner".into(),
            [8, 201, 8],
            48,
        )
        .unwrap()
}

fn worker(state: &mut TickState, id: SettlementId, profession: VillagerProfession) -> EntitySlot {
    let slot = villager(state, [8.5, 201.0, 8.5]);
    let entity = state.entities.body(slot).id;
    crate::settlements::bind(state, id, entity).unwrap();
    let v = state.entities.row_mut(slot).villager.as_mut().unwrap();
    v.data.profession = profession;
    v.activity = Activity::Work;
    slot
}

fn certify(state: &mut TickState, id: SettlementId, kind: BuildingKind) {
    let record = state.settlements.get_mut(id).unwrap();
    let bid = BuildingId((id.0 << 32) | (record.building_sequence + 1));
    record.building_sequence += 1;
    record.buildings.insert(
        bid,
        Building {
            id: bid,
            settlement: id,
            kind,
            level: 1,
            bounds: ScriptWorldBounds::new([1, 200, 1], [5, 204, 5]).unwrap(),
            work_points: vec![[3, 201, 3]],
            revision: 1,
            natural_zone: matches!(kind, BuildingKind::Mine | BuildingKind::LumberCamp),
        },
    );
}

fn sheep(state: &mut TickState, pos: [f64; 3], wool: u8) -> EntitySlot {
    let type_id = state
        .registry
        .entity_types
        .id_of(&mc_data::Identifier::parse("minecraft:sheep").unwrap())
        .unwrap();
    let id = state.spawn_mob(type_id, pos, 8.0);
    let slot = state.entities.slot_of(id).unwrap();
    crate::tick::set_wool(
        std::sync::Arc::make_mut(&mut state.entities.row_mut(slot).appearance),
        wool,
    );
    slot
}

fn shepherd_town(state: &mut TickState) -> SettlementId {
    let id = settle(state);
    let slot = worker(state, id, VillagerProfession::Shepherd);
    let shears = item(state, "minecraft:shears");
    state
        .entities
        .row_mut(slot)
        .villager
        .as_mut()
        .unwrap()
        .inventory[0] = Some(mc_data::ItemStack::new(shears, 1));
    id
}

#[test]
fn separate_workers_cannot_pool_unavailable_carried_iron() {
    let mut state = state();
    let id = settle(&mut state);
    let first = worker(&mut state, id, VillagerProfession::None);
    let second = worker(&mut state, id, VillagerProfession::None);
    let iron = item(&state, "minecraft:iron_ingot");
    for slot in [first, second] {
        state
            .entities
            .row_mut(slot)
            .villager
            .as_mut()
            .unwrap()
            .inventory[0] = Some(mc_data::ItemStack::new(iron, 1));
    }
    sheep(&mut state, [8.5, 201.0, 8.5], 0);
    let wool = item(&state, "minecraft:white_wool");
    assert_eq!(
        missing_explanation(&state, id, wool, &[]),
        Some((wool, SourceReason::Shears))
    );
}

#[test]
fn wool_requires_shears_or_two_real_ingots() {
    let mut state = state();
    let id = settle(&mut state);
    let slot = worker(&mut state, id, VillagerProfession::None);
    sheep(&mut state, [8.5, 201.0, 8.5], 0);
    let wool = item(&state, "minecraft:white_wool");
    assert_eq!(
        missing_explanation(&state, id, wool, &[]),
        Some((wool, SourceReason::Shears))
    );
    let iron = item(&state, "minecraft:iron_ingot");
    state
        .entities
        .row_mut(slot)
        .villager
        .as_mut()
        .unwrap()
        .inventory[0] = Some(mc_data::ItemStack::new(iron, 2));
    assert!(can_produce(&state, id, wool, &[]));
}
#[test]
fn wool_smelting_requires_an_owned_live_furnace() {
    use crate::settlements::inventory::{Endpoint, Image};
    use mc_data::ItemStack;
    let mut state = state();
    let id = settle(&mut state);
    worker(&mut state, id, VillagerProfession::None);
    sheep(&mut state, [8.5, 201.0, 8.5], 0);
    let wool = item(&state, "minecraft:white_wool");
    let raw = item(&state, "minecraft:raw_iron");
    let coal = item(&state, "minecraft:coal");
    let images = vec![Image {
        endpoint: Endpoint::Container {
            dimension: "minecraft:overworld".into(),
            position: [1, 201, 1],
        },
        slots: vec![ItemStack::new(raw, 2), ItemStack::new(coal, 1)],
        fence: mc_script::ScriptInventoryFence::try_new(
            1,
            "0000000000000000000000000000000000000000000000000000000000000000".into(),
        )
        .unwrap(),
    }];
    let furnace = crate::settlements::allocator::tests::block(&state, "minecraft:furnace", &[]);
    state.world.set_block(3, 201, 3, furnace);
    state.block_entities.insert(
        (3, 201, 3),
        crate::tick::BlockEntityState {
            slots: vec![ItemStack::EMPTY; 3],
            furnace: Some(Default::default()),
        },
    );
    assert_eq!(
        missing_explanation(&state, id, wool, &images),
        Some((wool, SourceReason::Furnace))
    );
    certify(&mut state, id, BuildingKind::House);
    assert!(can_produce(&state, id, wool, &images));
    let entity = state.block_entities.get_mut(&(3, 201, 3)).unwrap();
    entity.slots[0] = ItemStack::new(raw, 2);
    entity.slots[1] = ItemStack::new(coal, 1);
    let empty_images = Vec::new();
    assert!(
        can_produce(&state, id, wool, &empty_images),
        "input already in furnace remains a source"
    );
    state
        .settlements
        .get_mut(id)
        .unwrap()
        .buildings
        .values_mut()
        .next()
        .unwrap()
        .natural_zone = true;
    assert!(
        !can_produce(&state, id, wool, &images),
        "natural zones do not own furnaces"
    );
}

#[test]
fn unemployed_resident_with_shears_supplies_wool_without_a_workshop() {
    let mut state = state();
    let id = settle(&mut state);
    let slot = worker(&mut state, id, VillagerProfession::None);
    let shears = item(&state, "minecraft:shears");
    state
        .entities
        .row_mut(slot)
        .villager
        .as_mut()
        .unwrap()
        .inventory[0] = Some(mc_data::ItemStack::new(shears, 1));
    sheep(&mut state, [8.5, 201.0, 8.5], 0);
    let wool = item(&state, "minecraft:white_wool");
    assert!(can_produce(&state, id, wool, &[]));
}

#[test]
fn employed_miner_with_shears_is_a_wool_source_but_excluded_roles_are_not() {
    let mut state = state();
    let id = settle(&mut state);
    let slot = worker(&mut state, id, VillagerProfession::Miner);
    let shears = item(&state, "minecraft:shears");
    let wool = item(&state, "minecraft:white_wool");
    sheep(&mut state, [8.5, 201.0, 8.5], 0);
    state
        .entities
        .row_mut(slot)
        .villager
        .as_mut()
        .unwrap()
        .inventory[0] = Some(mc_data::ItemStack::new(shears, 1));
    assert!(
        can_produce(&state, id, wool, &[]),
        "employed miner can shear"
    );
    for profession in [
        VillagerProfession::Nitwit,
        VillagerProfession::Builder,
        VillagerProfession::Soldier,
    ] {
        state
            .entities
            .row_mut(slot)
            .villager
            .as_mut()
            .unwrap()
            .data
            .profession = profession;
        assert!(
            !can_produce(&state, id, wool, &[]),
            "{profession:?} must not shear"
        );
    }
    let resident = state.entities.row_mut(slot).villager.as_mut().unwrap();
    resident.data.profession = VillagerProfession::Miner;
    resident.age = -1;
    assert!(
        !can_produce(&state, id, wool, &[]),
        "children must not shear"
    );
}

#[test]
fn no_resident_means_no_wool() {
    let mut state = state();
    let id = settle(&mut state);
    sheep(&mut state, [8.5, 201.0, 8.5], 0);
    let wool = item(&state, "minecraft:white_wool");
    assert!(!can_produce(&state, id, wool, &[]));
    assert_eq!(missing_source(&state, id, wool, &[]), Some(wool));
}

#[test]
fn no_sheep_means_no_wool() {
    let mut state = state();
    let id = settle(&mut state);
    worker(&mut state, id, VillagerProfession::Shepherd);
    let wool = item(&state, "minecraft:white_wool");
    assert!(!can_produce(&state, id, wool, &[]));
    assert_eq!(missing_source(&state, id, wool, &[]), Some(wool));
}

#[test]
fn white_sheep_supplies_white_wool_but_not_red() {
    let mut state = state();
    let id = shepherd_town(&mut state);
    sheep(&mut state, [8.5, 201.0, 8.5], 0);
    let white = item(&state, "minecraft:white_wool");
    let red = item(&state, "minecraft:red_wool");
    assert!(can_produce(&state, id, white, &[]));
    assert_eq!(missing_source(&state, id, white, &[]), None);
    assert!(!can_produce(&state, id, red, &[]));
    assert_eq!(missing_source(&state, id, red, &[]), Some(red));
}

#[test]
fn colored_sheep_supplies_matching_wool() {
    let mut state = state();
    let id = shepherd_town(&mut state);
    sheep(&mut state, [8.5, 201.0, 8.5], 14);
    let red = item(&state, "minecraft:red_wool");
    let white = item(&state, "minecraft:white_wool");
    assert!(can_produce(&state, id, red, &[]));
    assert_eq!(missing_source(&state, id, red, &[]), None);
    assert_eq!(missing_source(&state, id, white, &[]), Some(white));
}

#[test]
fn sheep_outside_radius_is_no_source() {
    let mut state = state();
    let id = shepherd_town(&mut state);
    // Radius is 48 around [8, 201, 8]; +100 blocks out is well outside.
    sheep(&mut state, [108.5, 201.0, 8.5], 0);
    let wool = item(&state, "minecraft:white_wool");
    assert!(!can_produce(&state, id, wool, &[]));
    assert_eq!(missing_source(&state, id, wool, &[]), Some(wool));
}

#[test]
fn sheared_white_sheep_remains_a_source() {
    let mut state = state();
    let id = shepherd_town(&mut state);
    sheep(&mut state, [8.5, 201.0, 8.5], 0x10);
    let wool = item(&state, "minecraft:white_wool");
    assert!(can_produce(&state, id, wool, &[]));
    assert_eq!(missing_source(&state, id, wool, &[]), None);
}

#[test]
fn baby_sheep_is_no_source() {
    let mut state = state();
    let id = shepherd_town(&mut state);
    let lamb = sheep(&mut state, [8.5, 201.0, 8.5], 0);
    state.entities.row_mut(lamb).entity_life.child_ticks = 200;
    let wool = item(&state, "minecraft:white_wool");
    assert!(!can_produce(&state, id, wool, &[]));
    assert_eq!(missing_source(&state, id, wool, &[]), Some(wool));
}

#[test]
fn miner_plus_mine_supplies_cobble_but_lumber_needs_camp() {
    let mut state = state();
    let id = settle(&mut state);
    worker(&mut state, id, VillagerProfession::Miner);
    certify(&mut state, id, BuildingKind::Mine);
    let cobble = item(&state, "minecraft:cobblestone");
    let log = item(&state, "minecraft:oak_log");
    assert!(can_produce(&state, id, cobble, &[]));
    assert_eq!(missing_source(&state, id, cobble, &[]), None);
    assert!(!can_produce(&state, id, log, &[]));
    assert_eq!(missing_source(&state, id, log, &[]), Some(log));
}

#[test]
fn missing_explanation_reports_the_same_leaf_and_its_missing_capability() {
    let mut state = state();
    let id = settle(&mut state);
    let cobble = item(&state, "minecraft:cobblestone");
    let log = item(&state, "minecraft:oak_log");
    assert_eq!(
        missing_explanation(&state, id, cobble, &[]),
        Some((cobble, SourceReason::Mine))
    );
    assert_eq!(
        missing_explanation(&state, id, log, &[]),
        Some((log, SourceReason::LumberCamp))
    );
    certify(&mut state, id, BuildingKind::Mine);
    certify(&mut state, id, BuildingKind::LumberCamp);
    assert_eq!(
        missing_explanation(&state, id, cobble, &[]),
        Some((cobble, SourceReason::Miner))
    );
    assert_eq!(
        missing_explanation(&state, id, log, &[]),
        Some((log, SourceReason::Lumberjack))
    );
    worker(&mut state, id, VillagerProfession::Miner);
    worker(&mut state, id, VillagerProfession::Lumberjack);
    assert_eq!(missing_explanation(&state, id, cobble, &[]), None);
    assert_eq!(missing_explanation(&state, id, log, &[]), None);
}

#[test]
fn lumberjack_plus_camp_supplies_logs() {
    let mut state = state();
    let id = settle(&mut state);
    worker(&mut state, id, VillagerProfession::Lumberjack);
    certify(&mut state, id, BuildingKind::LumberCamp);
    let log = item(&state, "minecraft:oak_log");
    assert!(can_produce(&state, id, log, &[]));
    assert_eq!(missing_source(&state, id, log, &[]), None);
}

#[test]
fn farmer_plus_workshop_supplies_wheat() {
    let mut state = state();
    let id = settle(&mut state);
    worker(&mut state, id, VillagerProfession::Farmer);
    certify(
        &mut state,
        id,
        BuildingKind::Workshop(VillagerProfession::Farmer),
    );
    let wheat = item(&state, "minecraft:wheat");
    assert!(can_produce(&state, id, wheat, &[]));
    assert_eq!(missing_source(&state, id, wheat, &[]), None);
}

#[test]
fn certified_farm_still_needs_a_farmer_not_another_meadow() {
    use crate::settlements::construction::{request_build, tests, waiting};
    let (mut state, id, _) = tests::fixture();
    request_build(&mut state, id, "farm").unwrap();
    certify(
        &mut state,
        id,
        BuildingKind::Workshop(VillagerProfession::Farmer),
    );
    let seed = waiting(&state, id)
        .into_iter()
        .flat_map(|kind| kind.needs)
        .find(|need| need.item == "minecraft:wheat_seeds")
        .unwrap();
    assert_eq!(seed.source_reason, Some(SourceReason::Farmer));
    assert_eq!(seed.total - seed.have, 12);
}

#[test]
fn unsupported_item_reports_itself() {
    let mut state = state();
    let id = settle(&mut state);
    worker(&mut state, id, VillagerProfession::Miner);
    certify(&mut state, id, BuildingKind::Mine);
    worker(&mut state, id, VillagerProfession::Lumberjack);
    certify(&mut state, id, BuildingKind::LumberCamp);
    worker(&mut state, id, VillagerProfession::Farmer);
    certify(
        &mut state,
        id,
        BuildingKind::Workshop(VillagerProfession::Farmer),
    );
    worker(&mut state, id, VillagerProfession::Shepherd);
    sheep(&mut state, [8.5, 201.0, 8.5], 0);
    // Netherite scrap has no settlement source and no grid recipe path.
    let scrap = item(&state, "minecraft:netherite_scrap");
    assert!(!can_produce(&state, id, scrap, &[]));
    assert_eq!(missing_source(&state, id, scrap, &[]), Some(scrap));
}

#[test]
fn bed_with_wood_covered_reports_wool_not_planks() {
    let mut state = state();
    let id = settle(&mut state);
    worker(&mut state, id, VillagerProfession::Lumberjack);
    certify(&mut state, id, BuildingKind::LumberCamp);
    // No shearer and no sheep: the planks leg is covered, wool is not.
    let white_bed = item(&state, "minecraft:white_bed");
    let wool = item(&state, "minecraft:white_wool");
    assert!(!can_produce(&state, id, white_bed, &[]));
    assert_eq!(missing_source(&state, id, white_bed, &[]), Some(wool));
}

#[test]
fn bed_with_wool_and_wood_is_producible() {
    let mut state = state();
    let id = settle(&mut state);
    worker(&mut state, id, VillagerProfession::Lumberjack);
    certify(&mut state, id, BuildingKind::LumberCamp);
    let shearer = worker(&mut state, id, VillagerProfession::Shepherd);
    let shears = item(&state, "minecraft:shears");
    state
        .entities
        .row_mut(shearer)
        .villager
        .as_mut()
        .unwrap()
        .inventory[0] = Some(mc_data::ItemStack::new(shears, 1));
    sheep(&mut state, [8.5, 201.0, 8.5], 0);
    let white_bed = item(&state, "minecraft:white_bed");
    assert!(can_produce(&state, id, white_bed, &[]));
    assert_eq!(missing_source(&state, id, white_bed, &[]), None);
}

#[test]
fn stocked_leaf_satisfies_without_worker() {
    use crate::settlements::inventory;
    use mc_data::ItemStack;
    use mc_script::ScriptInventoryFence;

    let mut state = state();
    let id = settle(&mut state);
    // No workers at all: stocked white wool satisfies the leaf directly.
    let wool = item(&state, "minecraft:white_wool");
    let white_bed = item(&state, "minecraft:white_bed");
    let images = vec![inventory::Image {
        endpoint: inventory::Endpoint::Container {
            dimension: "minecraft:overworld".into(),
            position: [0, 0, 0],
        },
        slots: vec![ItemStack::new(wool, 1)],
        fence: ScriptInventoryFence::try_new(
            1,
            "0000000000000000000000000000000000000000000000000000000000000000".into(),
        )
        .unwrap(),
    }];
    assert!(can_produce(&state, id, wool, &images));
    assert_eq!(missing_source(&state, id, wool, &images), None);
    assert!(!can_produce(&state, id, white_bed, &images));
}

#[test]
fn queued_bill_prefers_canonical_registry_order_but_accepts_a_stocked_alternative() {
    use crate::settlements::construction::{request_build, tests, waiting};
    use mc_data::recipes::{Ingredient, IngredientAlternative, RecipeKind, ShapelessRecipe};
    use std::collections::BTreeMap;
    use std::sync::Arc;

    let (mut state, id, _) = tests::fixture();
    request_build(&mut state, id, "storage").unwrap();
    let oak = item(&state, "oak_log");
    let birch = item(&state, "birch_log");
    let stone = item(&state, "cobblestone");
    let name = |text: &str| mc_data::Identifier::parse(text).unwrap();
    let tag = name("test:logs");
    let registry = Arc::make_mut(&mut state.registry);
    let planks = registry
        .recipes
        .iter()
        .find(|recipe| recipe.result.item == name("oak_planks"))
        .unwrap();
    let recipe = |id, input| mc_data::recipes::Recipe {
        id,
        kind: RecipeKind::Shapeless(ShapelessRecipe {
            ingredients: vec![Ingredient {
                alternatives: vec![input],
            }],
        }),
        ..planks.clone()
    };
    registry.recipes = vec![
        recipe(
            name("alternate"),
            IngredientAlternative::Item(name("cobblestone")),
        ),
        recipe(name("oak_planks"), IngredientAlternative::Tag(tag.clone())),
    ];
    let logs = |ids| {
        Arc::new(mc_data::tags::TagsData::from_registries(BTreeMap::from([
            (
                name(mc_data::tags::ITEM_REGISTRY),
                BTreeMap::from([(tag.clone(), ids)]),
            ),
        ])))
    };
    registry.tags = logs(vec![oak as i32, birch as i32]);
    registry.refresh_recipe_indexes();
    let shortage = |state: &TickState| {
        let line = waiting(state, id)
            .into_iter()
            .flat_map(|kind| kind.needs)
            .find(|need| need.item == "minecraft:oak_planks")
            .unwrap();
        (line.source_item, line.source_reason)
    };
    assert_eq!(
        shortage(&state),
        (
            Some("minecraft:birch_log".into()),
            Some(SourceReason::LumberCamp)
        )
    );
    let registry = Arc::make_mut(&mut state.registry);
    registry.tags = logs(vec![oak as i32]);
    registry.refresh_recipe_indexes();
    certify(&mut state, id, BuildingKind::LumberCamp);
    assert_eq!(
        shortage(&state),
        (
            Some("minecraft:oak_log".into()),
            Some(SourceReason::Lumberjack)
        )
    );
    state.block_entities.get_mut(&(1, 201, 1)).unwrap().slots[0] =
        mc_data::ItemStack::new(stone, 1);
    assert_eq!(shortage(&state), (None, None));
}

#[test]
fn canonical_wool_cost_tracks_repeated_tag_cells_yield_and_reload() {
    use crate::settlements::construction::{executor, tests};
    use mc_data::recipes::{Ingredient, IngredientAlternative, RecipeKind, ShapelessRecipe};
    use std::collections::BTreeMap;
    use std::sync::Arc;

    let (mut state, id, _) = tests::fixture();
    let name = |id: &str| mc_data::Identifier::parse(id).unwrap();
    let wool = item(&state, "minecraft:red_wool");
    let planks = item(&state, "minecraft:oak_planks");
    let tag = name("test:colored_fiber");
    let registry = Arc::make_mut(&mut state.registry);
    registry.tags = Arc::new(mc_data::tags::TagsData::from_registries(BTreeMap::from([
        (
            name(mc_data::tags::ITEM_REGISTRY),
            BTreeMap::from([(tag.clone(), vec![wool as i32])]),
        ),
    ])));
    let mut recipe = registry
        .recipes
        .iter()
        .find(|r| r.result.item == name("oak_planks"))
        .unwrap()
        .clone();
    recipe.id = recipe.result.item.clone();
    recipe.result.count = 4;
    let tagged = IngredientAlternative::Tag(tag);
    recipe.kind = RecipeKind::Shapeless(ShapelessRecipe {
        ingredients: vec![
            Ingredient {
                alternatives: vec![tagged.clone()],
            },
            Ingredient {
                alternatives: vec![tagged, IngredientAlternative::Item(name("red_wool"))],
            },
            // The isolated line stays unfundable even with all the wool.
            Ingredient {
                alternatives: vec![IngredientAlternative::Item(name("diamond"))],
            },
        ],
    });
    registry.recipes = vec![recipe];
    registry.refresh_recipe_indexes();
    let mut stock = executor::source_images(&state, id);
    stock[0].slots[0] = mc_data::ItemStack::new(planks, 1);
    stock[0].slots[1] = mc_data::ItemStack::new(wool, 3);
    assert!(super::needs_wool(&state, &[(planks, 6)], &stock));
    assert!(!super::needs_wool(&state, &[(planks, 5)], &stock));
    stock[0].slots[1].count = 4;
    assert!(!super::needs_wool(&state, &[(planks, 6)], &stock));
    stock[0].slots[1].count = 3;
    let registry = Arc::make_mut(&mut state.registry);
    registry.recipes[0].id = name("minecraft:alternative_planks");
    registry.refresh_recipe_indexes();
    assert!(!super::needs_wool(&state, &[(planks, 6)], &stock));
}

#[test]
fn colorless_project_admits_workers_but_does_not_mask_the_next_concrete_bed() {
    use crate::settlements::construction::{request_build, smelting_tests, tests, wool_demand};
    let (mut state, id, _) = tests::fixture();
    smelting_tests::start_bill(&mut state, id, &[("minecraft:red_carpet", 3)]);
    request_build(&mut state, id, "house").unwrap();
    let bed = item(&state, "minecraft:white_bed");
    state.block_entities.get_mut(&(1, 201, 1)).unwrap().slots[0] = mc_data::ItemStack::new(bed, 1);
    assert_eq!(wool_demand(&state, id).map(|need| need.color), Some(None));
    state.block_entities.get_mut(&(1, 201, 1)).unwrap().slots[0] = mc_data::ItemStack::EMPTY;
    sheep(&mut state, [8.5, 201.0, 8.5], 14);
    assert_eq!(
        wool_demand(&state, id).and_then(|need| need.color),
        Some(14)
    );
}

#[test]
fn inactive_sheep_is_not_a_live_wool_source() {
    let mut state = state();
    let id = settle(&mut state);
    let slot = worker(&mut state, id, VillagerProfession::Miner);
    let shears = item(&state, "minecraft:shears");
    let wool = item(&state, "minecraft:white_wool");
    state
        .entities
        .row_mut(slot)
        .villager
        .as_mut()
        .unwrap()
        .inventory[0] = Some(mc_data::ItemStack::new(shears, 1));
    state
        .world
        .ensure_blocking(&rustc_hash::FxHashMap::from_iter([(
            crate::boundary::ChunkPos { x: 1, z: 0 },
            0,
        )]));
    assert!(!state.world.is_active(1, 0));
    sheep(&mut state, [16.5, 201.0, 8.5], 0);
    assert!(!can_produce(&state, id, wool, &[]));
    sheep(&mut state, [8.5, 201.0, 8.5], 0);
    assert!(can_produce(&state, id, wool, &[]));
}
