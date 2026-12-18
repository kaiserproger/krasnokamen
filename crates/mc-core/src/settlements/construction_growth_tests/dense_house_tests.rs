use super::*;
use crate::boundary::{ChangeSet, ChunkPos};
use crate::settlements::autonomy;

/// Load the village around the seed-24 gate's observation point, not a flat
/// build pad. Adoption owns the bell, storage, residents and mine route proof.
fn seed_24_village() -> (TickState, SettlementId) {
    let mut config = crate::CoreConfig::new(std::path::PathBuf::new(), 24);
    config.vanilla_data_dir =
        Some(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/vanilla"));
    let registry =
        Arc::new(crate::registry::CoreRegistry::load(config.vanilla_data_dir.as_deref()).unwrap());
    let terrain = crate::core::overworld_terrain(&config, &registry).unwrap();
    let world = crate::world::ChunkWorld::new(
        config.seed,
        Arc::new(terrain),
        &registry,
        mc_world::BlockStateId(registry.states.air),
        [136, 70, -216],
        mc_world::OVERWORLD_GEOMETRY,
    );
    let mut state = TickState::new(registry, world, 4, 512);
    let center = ChunkPos { x: 8, z: -14 };
    let chunks: Vec<_> = (4..=12)
        .flat_map(|x| (-18..=-10).map(move |z| ChunkPos { x, z }))
        .collect();
    state
        .world
        .ensure_blocking(&chunks.iter().map(|p| (*p, 0)).collect());
    state.tickets.insert("seed24".into(), (center, 4));
    state.refresh_active_chunks(0);
    let mut changes = ChangeSet::default();
    crate::villager::generated::load(&mut state, &chunks, &mut changes);
    changes.chunks_loaded = chunks;
    autonomy::tick(&mut state, &mut changes);
    for _ in 0..64 {
        state.tick += 20;
        state.tick_budget.reset(state.tick);
        autonomy::tick(&mut state, &mut ChangeSet::default());
    }
    state.world.fold_overlay();
    let mut cache = std::mem::take(&mut state.villager_pois);
    cache.refresh_poi_revisions(&state);
    for _ in 0..cache.pending_chunks.len() {
        cache.refresh(&state);
        if cache.pending_chunks.is_empty() {
            break;
        }
    }
    state.villager_pois = cache;
    let town = state
        .settlements
        .records()
        .find(|town| town.anchor == [131, 78, -217])
        .expect("seed-24 village adopted at the generated bell");
    let id = town.id;
    let residents = state.settlements.member_count(id);
    let beds = roofed_beds(&state, town).expect("bed survey finished");
    eprintln!(
        "bell={:?} buildings={} residents={residents} beds={beds}",
        town.anchor,
        town.buildings.len()
    );
    assert!(town.buildings.len() >= 6, "dense village certificates");
    let mine = town
        .buildings
        .values()
        .find(|b| b.kind == BuildingKind::Mine && b.natural_zone)
        .expect("certified natural mine");
    eprintln!("mine={:?}..{:?}", mine.bounds.min, mine.bounds.max);
    assert!(residents > 0 && beds <= residents, "a spare bed is needed");
    (state, id)
}

#[test]
fn a_funded_house_gets_a_site_in_the_adopted_seed_24_village() {
    let (mut state, id) = seed_24_village();
    let town = state.settlements.get(id).unwrap();
    let [x, y, z] = town.bootstrap_storage.unwrap();
    let house = catalog(&state, town)
        .find(|bp| bp.kind == BuildingKind::House)
        .unwrap();
    let item = |name| {
        state
            .registry
            .items
            .id_of(&mc_data::Identifier::parse(name).unwrap())
            .unwrap()
    };
    let cobble = item("minecraft:cobblestone");
    let planks = item("minecraft:oak_planks");
    let bill = tests::fund_at(&mut state, (x, y, z), &house.id, 1);
    let slots = &mut state.block_entities.get_mut(&(x, y, z)).unwrap().slots;
    let required = |item| bill.iter().find(|(i, _)| *i == item).unwrap().1;
    assert!(required(cobble) < 194, "194 cobblestone exceeds the bill");
    let mut extra = 194 - required(cobble);
    for slot in slots.iter_mut().filter(|stack| stack.is_empty()) {
        let count = extra.min(64);
        *slot = mc_data::ItemStack::new(cobble, count as i32);
        extra -= count;
        if extra == 0 {
            break;
        }
    }
    assert_eq!(extra, 0);
    // The later series had just four planks. Cobblestone alone does not
    // decide whether the planner ever reaches the House's frontage sweep.
    let mut wood = slots.iter_mut().filter(|stack| stack.item_id == planks);
    wood.next().unwrap().count = 4;
    for slot in wood {
        *slot = mc_data::ItemStack::EMPTY;
    }
    eprintln!(
        "cobblestone=194/{} oak_planks=4/{}",
        required(cobble),
        required(planks)
    );
    let town = state.settlements.get(id).unwrap();
    assert!(priority_house(&state, town, &executor::source_images(&state, id)).is_none());
    tests::fund_at(&mut state, (x, y, z), &house.id, 1);
    let town = state.settlements.get(id).unwrap();
    let images = executor::source_images(&state, id);
    assert!(priority_house(&state, town, &images).is_some());
    // Sample the first bounded slice without advancing the town's own cursor.
    let first = site_project(
        &state,
        town,
        std::iter::once(house),
        &mut Default::default(),
        town.construction_cursor,
        site_turn::SiteBudget::default().take(),
        &images,
    );
    eprintln!("first={:?} refusals={:?}", first.summary(), first.report);
    assert!(first.running && first.report.examined > 0);
    assert!(first.report.counts[site_refusals::Reason::BuildingBuffer as usize] > 0);
    for pass in 1..=256 {
        let mut log = decision_log::Plan::default();
        plan_pass_observed(&mut state, id, &mut Default::default(), Some(&mut log));
        let town = state.settlements.get(id).unwrap();
        if let Some(project) = town.projects.first() {
            eprintln!("pass={pass} verdict={} project={project:?}", log.verdict);
            assert_eq!(project.blueprint, house.id);
            assert_eq!(project.level, 1);
            assert!(!project.ordered && project.building.is_none());
            let lot = footprint(&state, project).unwrap();
            let site = executor::site_bounds(&state, id, &project.structure).unwrap();
            assert!((0..3).all(|axis| {
                site.min[axis] <= lot.min[axis] && site.max[axis] >= lot.max[axis]
            }));
            return;
        }
        assert!(log.priority_house.is_some(), "pass={pass}: {}", log.verdict);
    }
    panic!("no House admitted after 256 bounded planning passes");
}
