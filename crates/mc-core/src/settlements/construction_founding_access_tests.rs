//! Survey scheduling, independent apron access and corridor custody.
use super::*;
use crate::settlements::allocator::tests::block;
use crate::settlements::forestry::tests::{grown_world, player_history, warm};

fn house_project(parent: SettlementId, expedition: &FoundingExpedition) -> Project {
    let (name, origin) = expedition.sites()[1];
    Project {
        settlement: parent,
        blueprint: name.into(),
        level: 1,
        origin,
        rotation: 0,
        building: None,
        structure: String::new(),
        ordered: false,
        builder: None,
        order_seq: None,
    }
}

#[test]
fn survey_reaches_a_lateral_site_during_funded_autonomous_site_search() {
    let (mut state, parent, mut expedition) = prepared(0);
    open_plan(&mut state);
    fund(&mut state, "spanish_house", 1);
    let record = state.settlements.get(parent).unwrap();
    let anchor = record.anchor;
    let distance = i32::try_from(record.radius).unwrap() + 40;
    let obsidian = block(&state, "minecraft:obsidian", &[]);
    let mut protected = Vec::new();
    for [dx, dz] in [[1, 0], [0, 1], [-1, 0], [0, -1]] {
        expedition.destination = [anchor[0] + dx * distance, 200, anchor[2] + dz * distance];
        flat_site(&mut state, &expedition);
        protected.push([
            expedition.destination[0] + 1,
            202,
            expedition.destination[2] + 1,
        ]);
    }
    expedition.destination = [anchor[0] + distance, 200, anchor[2] + 8];
    flat_site(&mut state, &expedition);
    for [x, y, z] in protected {
        state.world.set_block(x, y, z, obsidian);
    }
    // Keep funding in the physical chest, but deny every parent street lot.
    // The ordinary funded search must finish empty and overwrite its cursor
    // on every pass, not open a project that hides the shared-cursor bug.
    for x in -16..32 {
        for z in -16..32 {
            for y in 201..225 {
                if (x, y, z) != (1, 201, 1) {
                    state.world.set_block(x, y, z, obsidian);
                }
            }
        }
    }
    state.world.fold_overlay();
    state.settlements.get_mut(parent).unwrap().founding = None;
    assert!(builder_free(&state, parent));
    let bill = &blueprints::get(&state.registry, "spanish_house")
        .unwrap()
        .level(1)
        .unwrap()
        .materials;
    assert!(
        funded_variant(
            &state,
            parent,
            bill,
            &executor::source_images(&state, parent)
        )
        .is_some()
    );
    for _ in 0..4 {
        super::super::super::plan_pass(&mut state, parent, &mut site_turn::SiteBudget::default());
        let record = state.settlements.get(parent).unwrap();
        assert!(record.founding.is_none());
        assert!(record.projects.is_empty());
        assert_eq!(
            record.construction_cursor, 0,
            "autonomous search completed its empty sweep"
        );
        assert!(state.settlements.site_sweep.contains_key(&parent));
        assert!(builder_free(&state, parent));
    }
    super::super::super::plan_pass(&mut state, parent, &mut site_turn::SiteBudget::default());
    assert_eq!(
        state.settlements.get(parent).unwrap().founding.as_ref(),
        Some(&expedition)
    );
}

#[test]
fn one_blocked_apron_column_after_admission_keeps_other_sites_startable() {
    let (mut state, parent, expedition) = prepared_at(0, [160, 200, 0]);
    let blocked = [expedition.destination[0] + 13, 201, expedition.anchor()[2]];
    let obstruction = block(&state, "minecraft:obsidian", &[]);
    for y in blocked[1]..blocked[1] + 4 {
        state
            .world
            .set_block(blocked[0], y, blocked[2], obstruction);
    }
    state.block_log = player_history(&state, blocked, 0);
    let project = house_project(parent, &expedition);
    let record = state.settlements.get(parent).unwrap();
    let route = outpost_access::route(&state, record, &expedition, &project).unwrap();
    assert!(
        route
            .iter()
            .all(|at| (at[0], at[2]) != (blocked[0], blocked[2]))
    );
    assert!(planned_cells(&state, &project, "oak", &mut Default::default()).is_ok());
    fund(&mut state, "spanish_house", 1);
    assert!(begin(&mut state, project, "oak", 0));
    for y in blocked[1]..blocked[1] + 4 {
        assert_eq!(
            state.world.physics_block_at(blocked[0], y, blocked[2]),
            Some(obstruction)
        );
    }
    assert_eq!(
        state.settlements.get(parent).unwrap().founding.as_ref(),
        Some(&expedition)
    );
}

#[test]
fn forestless_outpost_requires_a_route() {
    let (mut state, parent, expedition) = prepared_at(0, [160, 200, 0]);
    let project = house_project(parent, &expedition);
    let water = block(&state, "minecraft:water", &[]);
    let bounds = expedition.bounds();
    for z in bounds.min[2]..=bounds.max[2] {
        state
            .world
            .set_block(expedition.destination[0] + 12, 201, z, water);
    }
    assert!(
        outpost_access::route(
            &state,
            state.settlements.get(parent).unwrap(),
            &expedition,
            &project
        )
        .is_none()
    );
    assert!(
        planned_cells(&state, &project, "oak", &mut Default::default()).is_err(),
        "a forestless lot still requires outpost access"
    );
}

fn forested_corridor() -> (
    TickState,
    SettlementId,
    FoundingExpedition,
    Project,
    [i32; 3],
) {
    let (mut state, parent, expedition) = prepared_at(0, [160, 200, 0]);
    let project = house_project(parent, &expedition);
    let route = outpost_access::route(
        &state,
        state.settlements.get(parent).unwrap(),
        &expedition,
        &project,
    )
    .unwrap();
    let [x, y, z] = route
        .into_iter()
        .find(|at| at[0] == expedition.destination[0] + 12)
        .unwrap();
    let root = [x, y + 1, z];
    grown_world(&mut state, vec![root], "birch");
    let bounds = expedition.bounds();
    let wanted = (bounds.min[0].div_euclid(16)..=bounds.max[0].div_euclid(16))
        .flat_map(|x| {
            (bounds.min[2].div_euclid(16)..=bounds.max[2].div_euclid(16))
                .map(move |z| (crate::boundary::ChunkPos { x, z }, 0))
        })
        .collect();
    state.world.ensure_blocking(&wanted);
    for x in bounds.min[0].div_euclid(16)..=bounds.max[0].div_euclid(16) {
        for z in bounds.min[2].div_euclid(16)..=bounds.max[2].div_euclid(16) {
            warm(&state, [x * 16, 200, z * 16]);
        }
    }
    let size = blueprints::get(&state.registry, &project.blueprint)
        .unwrap()
        .footprint(Rotation(0));
    assert!(
        root[0] >= project.origin[0] + i32::from(size[0]),
        "tree is on the corridor, not on the lot"
    );
    assert!(!state.settlements.get(parent).unwrap().contains(root));
    (state, parent, expedition, project, root)
}

#[test]
fn player_touched_corridor_log_is_avoided_and_preserved() {
    let (mut state, parent, expedition, project, root) = forested_corridor();
    let before = chest(&state);
    let original = state
        .world
        .physics_block_at(root[0], root[1], root[2])
        .unwrap();
    state.block_log = player_history(&state, root, 0);
    assert!(state.block_log.player_touched(root));
    let route = outpost_access::route(
        &state,
        state.settlements.get(parent).unwrap(),
        &expedition,
        &project,
    )
    .unwrap();
    assert!(route.iter().all(|at| (at[0], at[2]) != (root[0], root[2])));
    let (_, cells) = planned_cells(&state, &project, "oak", &mut Default::default()).unwrap();
    assert!(
        cells
            .iter()
            .all(|cell| (cell.at[0], cell.at[2]) != (root[0], root[2]))
    );
    assert_eq!(
        state.world.physics_block_at(root[0], root[1], root[2]),
        Some(original)
    );
    assert_eq!(chest(&state), before);
    fund(&mut state, "spanish_house", 1);
    assert!(begin(&mut state, project, "oak", 0));
    let handle = projects(state.settlements.get(parent).unwrap())
        .next()
        .unwrap()
        .structure
        .clone();
    let builder = state.entities.slots().next().unwrap();
    let uuid = state.entities.row(builder).uuid;
    crate::settlements::construction::tests::bind_project(&mut state, parent, &handle, builder);
    for _ in 0..256 {
        if executor::next_material(&state, parent, &handle)
            .unwrap()
            .is_some()
        {
            break;
        }
        executor::advance(&mut state, parent, &handle, uuid).unwrap();
    }
    for y in root[1]..root[1] + 4 {
        assert_eq!(
            state.world.physics_block_at(root[0], y, root[2]),
            Some(original)
        );
    }
    assert_eq!(
        birch_stock(&state),
        0,
        "the protected trunk is never felled"
    );
}

fn birch_stock(state: &TickState) -> i32 {
    let item = state
        .registry
        .items
        .id_of(&mc_data::Identifier::parse("minecraft:birch_log").unwrap())
        .unwrap();
    chest(state)
        .iter()
        .filter(|stack| stack.item_id == item)
        .map(|stack| stack.count)
        .sum()
}

fn recover_corridor(config: &CoreConfig) -> TickState {
    let mut state = crate::core::recover_dimension_state(config, Dimension::Overworld).unwrap();
    let wanted = [(0, 0), (10, 0), (10, 1), (11, 0), (11, 1)]
        .into_iter()
        .map(|(x, z)| (crate::boundary::ChunkPos { x, z }, 0))
        .collect();
    state.world.ensure_blocking(&wanted);
    crate::tick::sync_chunk_block_entities(&mut state);
    crate::plugin_structures::validate(&state).unwrap();
    state
}

#[test]
fn outpost_corridor_trees_restart_credits_each_log_once() {
    let work = tempfile::tempdir().unwrap();
    let mut config = CoreConfig::new(work.path().to_path_buf(), 42);
    config.vanilla_data_dir =
        Some(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/vanilla"));
    let (mut state, parent, _, project, root) = forested_corridor();
    let generator = state.world.generator();
    // Use the same fixture generator, now backed by the actual native store:
    // memory-only ChunkWorld intentionally captures no checkpoint chunks.
    state.world = crate::world::ChunkWorld::new_native(
        42,
        crate::native_checkpoint::tests::fixture_store(&config).unwrap(),
        0,
        std::sync::Arc::clone(&generator),
        &state.registry,
        mc_world::BlockStateId(state.registry.states.air),
        [8, 201, 8],
        mc_world::OVERWORLD_GEOMETRY,
    );
    let wanted = [(0, 0), (10, 0), (10, 1), (11, 0), (11, 1)]
        .into_iter()
        .map(|(x, z)| (crate::boundary::ChunkPos { x, z }, 0))
        .collect();
    state.world.ensure_blocking(&wanted);
    let (_, cells) = planned_cells(&state, &project, "oak", &mut Default::default()).unwrap();
    assert!(
        cells
            .iter()
            .any(|cell| cell.at == root && cell.portion == executor::PortionKind::Trees)
    );
    let builder = state.entities.slots().next().unwrap();
    let builder_uuid = state.entities.row(builder).uuid;
    fund(&mut state, "spanish_house", 1);
    assert!(begin(&mut state, project, "oak", 0));
    let handle = projects(state.settlements.get(parent).unwrap())
        .next()
        .unwrap()
        .structure
        .clone();
    crate::settlements::construction::tests::bind_project(&mut state, parent, &handle, builder);
    state
        .world
        .mark_block_entity_dirty(crate::boundary::BlockPos { x: 1, y: 201, z: 1 });
    // This fixture uses a synthetic generator, unlike production recovery.
    // Dirty the tree's chunk so its complete generated image, including the
    // remaining trunk, is in the native checkpoint rather than regenerated.
    let original = state
        .world
        .physics_block_at(root[0], root[1], root[2])
        .unwrap();
    state
        .world
        .set_block(root[0], root[1], root[2], state.registry.states.air);
    state.world.set_block(root[0], root[1], root[2], original);
    state.world.fold_overlay();
    state.tick_control.set_frozen(true);
    let (baseline, _, _) = crate::tick::run_tick(&mut state, &[]);
    crate::core::journal_entries_for_tick(&mut state, &baseline).unwrap();
    checkpoint(&mut state, &config);
    let before = birch_stock(&state);
    let from = state.tick + 1;
    for _ in 0..256 {
        executor::advance(&mut state, parent, &handle, builder_uuid).unwrap();
        if birch_stock(&state) != before {
            break;
        }
    }
    assert_eq!(birch_stock(&state), before + 1);
    let status = executor::status(&state, parent, &handle).unwrap();
    assert_eq!(
        status.stages[status.current_stage_index as usize].stage,
        "trees"
    );
    let next = executor::next_cell(&state, parent, &handle).unwrap();
    let (output, _, _) = crate::tick::run_tick(&mut state, &[]);
    let entries = crate::core::journal_entries_for_tick(&mut state, &output).unwrap();
    let mut writer = JournalWriter::open_test(work.path(), 1).unwrap();
    writer.append(from, output.tick, &entries).unwrap();
    writer.flush().unwrap();
    drop(writer);
    drop(state);
    // Replaying the same durable checkpoint/WAL twice neither loses nor
    // duplicates the first log, and resumes the middle of the Trees portion.
    for _ in 0..2 {
        let restored = recover_corridor(&config);
        assert_eq!(birch_stock(&restored), before + 1);
        assert_eq!(
            executor::next_cell(&restored, parent, &handle).unwrap(),
            next
        );
        assert_eq!(
            restored.world.physics_block_at(root[0], root[1], root[2]),
            Some(restored.registry.states.air)
        );
        for y in root[1] + 1..root[1] + 4 {
            assert_eq!(
                restored.world.physics_block_at(root[0], y, root[2]),
                Some(original)
            );
        }
    }
    let mut restored = recover_corridor(&config);
    // CoreConfig cannot encode the synthetic fixture generator. Regenerate
    // cold immutable evidence with that same generator and the recovered native
    // baseline. Preserve the entire recovered physical world, including WAL
    // overlays, while the existing worker warms its evidence through its channel.
    let evidence_world = crate::world::ChunkWorld::new_native(
        42,
        crate::native_checkpoint::tests::fixture_store(&config).unwrap(),
        0,
        generator,
        &restored.registry,
        mc_world::BlockStateId(restored.registry.states.air),
        [8, 201, 8],
        mc_world::OVERWORLD_GEOMETRY,
    );
    let physical_world = std::mem::replace(&mut restored.world, evidence_world);
    warm(&restored, root);
    restored.world = physical_world;
    for _ in 0..256 {
        if executor::next_material(&restored, parent, &handle)
            .unwrap()
            .is_some()
        {
            break;
        }
        executor::advance(&mut restored, parent, &handle, builder_uuid).unwrap();
    }
    assert_eq!(
        birch_stock(&restored),
        before + 4,
        "the full corridor trunk is credited once"
    );
    for y in root[1]..root[1] + 4 {
        assert_eq!(
            restored.world.physics_block_at(root[0], y, root[2]),
            Some(restored.registry.states.air)
        );
    }
    checkpoint(&mut restored, &config);
    drop(restored);
    let restored = recover_corridor(&config);
    assert_eq!(birch_stock(&restored), before + 4);
}
