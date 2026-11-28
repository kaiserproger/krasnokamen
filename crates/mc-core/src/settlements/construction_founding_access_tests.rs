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
    let planned = planned_cells(&state, &project, "oak", &mut Default::default());
    assert!(
        planned.is_ok(),
        "the remaining apron columns still reach the lot"
    );
    let (_, cells) = planned.unwrap();
    assert!(
        cells
            .iter()
            .all(|cell| (cell.at[0], cell.at[2]) != (blocked[0], blocked[2])),
        "the corridor avoids the blocked apron column"
    );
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
    // The same fixture admits while the corridor is dry: the refusal below is
    // the water barrier, not an unrelated default.
    assert!(
        planned_cells(&state, &project, "oak", &mut Default::default()).is_ok(),
        "a dry corridor admits the same outpost"
    );
    let water = block(&state, "minecraft:water", &[]);
    let bounds = expedition.bounds();
    for z in bounds.min[2]..=bounds.max[2] {
        state
            .world
            .set_block(expedition.destination[0] + 12, 201, z, water);
    }
    state.world.fold_overlay();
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
    let bounds = expedition.bounds();
    let (_, plaza) = expedition.sites()[3];
    let apron = plaza[0] - 1;
    let size = blueprints::get(&state.registry, &project.blueprint)
        .unwrap()
        .footprint(Rotation(0));
    // The walk starts at one of the seven apron seed columns, so a trunk on the
    // seed it chooses is on the corridor. Probe the seeds one at a time: one
    // tree at a time keeps every trunk its own whole-tree component.
    let mut found = None;
    for z in plaza[2]..plaza[2] + 7 {
        let probe = [apron, 201, z];
        grown_world(&mut state, vec![probe], "birch");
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
        let Ok((_, cells)) = planned_cells(&state, &project, "oak", &mut Default::default()) else {
            continue;
        };
        if cells
            .iter()
            .any(|cell| cell.at == probe && cell.portion == executor::PortionKind::Trees)
        {
            found = Some(probe);
            break;
        }
    }
    let Some(root) = found else {
        panic!("no apron seed column carries the corridor trunk");
    };
    assert!(
        root[0] >= project.origin[0] + i32::from(size[0]),
        "tree is on the corridor, not on the lot"
    );
    assert!(!state.settlements.get(parent).unwrap().contains(root));
    (state, parent, expedition, project, root)
}

#[test]
fn player_touched_corridor_log_is_avoided_and_preserved() {
    let (mut state, parent, _expedition, project, root) = forested_corridor();
    let before = chest(&state);
    let original = state
        .world
        .physics_block_at(root[0], root[1], root[2])
        .unwrap();
    state.block_log = player_history(&state, root, 0);
    assert!(state.block_log.player_touched(root));
    let planned = planned_cells(&state, &project, "oak", &mut Default::default());
    assert!(
        planned.is_ok(),
        "the walk detours around the protected trunk"
    );
    let (_, cells) = planned.unwrap();
    assert!(
        cells
            .iter()
            .all(|cell| (cell.at[0], cell.at[2]) != (root[0], root[2])),
        "the protected trunk is not on the manifest"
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
        executor::advance(&mut state, parent, &handle, uuid).unwrap();
        if executor::status(&state, parent, &handle)
            .unwrap()
            .completed_work_units
            > 0
        {
            break;
        }
    }
    // The same work list advanced: lot and detour work was committed, while
    // every block of the protected trunk is still there and no log was
    // credited, because the only tree on this fixture is that trunk.
    let status = executor::status(&state, parent, &handle).unwrap();
    assert!(
        status.completed_work_units > 0,
        "the executor advanced work instead of exiting early"
    );
    assert_eq!(
        birch_stock(&state),
        0,
        "the protected trunk is never felled"
    );
    for y in root[1]..root[1] + 4 {
        assert_eq!(
            state.world.physics_block_at(root[0], y, root[2]),
            Some(original)
        );
    }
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
    let planned = planned_cells(&state, &project, "oak", &mut Default::default());
    assert!(
        planned.is_ok(),
        "the outpost corridor still plans after the native restart"
    );
    let (_, cells) = planned.unwrap();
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

/// A settlement whose outpost survey is off, with a small radius so the whole
/// ring fits in a test world.
fn surveyed(radius: u32) -> (TickState, SettlementId) {
    let (mut state, parent, _) = prepared(0);
    let record = state.settlements.get_mut(parent).unwrap();
    record.founding = None;
    record.radius = radius;
    (state, parent)
}

/// Every ring point on the grid, independently of the survey's own formula.
fn ring_points(
    anchor: [i32; 3],
    distance: i32,
    step: i32,
) -> std::collections::BTreeSet<(i32, i32)> {
    let mut points = std::collections::BTreeSet::new();
    let mut t = -distance;
    while t <= distance {
        points.insert((anchor[0] + distance, anchor[2] + t));
        points.insert((anchor[0] - distance, anchor[2] + t));
        points.insert((anchor[0] + t, anchor[2] + distance));
        points.insert((anchor[0] + t, anchor[2] - distance));
        t += step;
    }
    points
}

#[test]
fn founding_survey_sweeps_every_ring_position_exactly_once() {
    let (mut state, parent) = surveyed(16);
    let record = state.settlements.get(parent).unwrap();
    let anchor = record.anchor;
    let distance = i32::try_from(record.radius).unwrap() + 40;
    let household = record.households.keys().next().unwrap().clone();
    let ring = ring_points(anchor, distance, 8);
    // Make the whole ring buildable, then let the survey walk it.
    for &(x, z) in &ring {
        flat_site(
            &mut state,
            &FoundingExpedition {
                destination: [x, 200, z],
                household: household.clone(),
            },
        );
    }
    let mut visited = std::collections::BTreeSet::new();
    for step in 0..ring.len() {
        admit(&mut state, parent);
        let admitted = state
            .settlements
            .get(parent)
            .unwrap()
            .founding
            .as_ref()
            .unwrap_or_else(|| panic!("ring position {step} was not admitted"))
            .destination;
        assert!(
            visited.insert((admitted[0], admitted[2])),
            "position {step} repeats {:?}",
            (admitted[0], admitted[2])
        );
        // Release the claim so the next ring position can be admitted.
        state.settlements.get_mut(parent).unwrap().founding = None;
    }
    assert_eq!(
        visited, ring,
        "one sweep covers the whole ring, corners included, once each"
    );
}

#[test]
fn founding_survey_continues_after_replay_without_a_civil_change() {
    // The natural radius: recovery regrows it from the population, so a
    // shrunken fixture radius would move the ring under the test.
    let (mut state, parent) = surveyed(96);
    let record = state.settlements.get(parent).unwrap();
    let anchor = record.anchor;
    let distance = i32::try_from(record.radius).unwrap() + 40;
    let household = record.households.keys().next().unwrap().clone();
    // The first three ring positions are outside the loaded fixture: each
    // refusal advances only the survey.
    let before = tests::civil_image(&state);
    let records = serde_json::to_value(state.settlements.records().collect::<Vec<_>>()).unwrap();
    let sequence = state.settlement_sequence;
    for step in 0..3 {
        admit(&mut state, parent);
        assert!(
            state.settlements.get(parent).unwrap().founding.is_none(),
            "unloaded position {step} cannot admit"
        );
        assert_eq!(
            tests::civil_image(&state),
            before,
            "a refusal changes no civil state"
        );
    }
    // Durable hand-off: checkpoint plus the tick's WAL tail.
    let directory = tempfile::tempdir().unwrap();
    let config = CoreConfig::new(directory.path().to_path_buf(), 42);
    state.tick_control.set_frozen(true);
    let (output, _, _) = crate::tick::run_tick(&mut state, &[]);
    let entries = crate::core::journal_entries_for_tick(&mut state, &output).unwrap();
    tests::checkpoint(&mut state, &config);
    let mut writer = crate::journal::JournalWriter::open_test(directory.path(), 1).unwrap();
    writer.append(output.tick, output.tick, &entries).unwrap();
    writer.flush().unwrap();
    drop(writer);
    let recovered = crate::core::recover_dimension_state(&config, Dimension::Overworld);
    assert!(
        recovered.is_ok(),
        "the checkpoint and its survey side rows recover"
    );
    let mut restored = recovered.unwrap();
    // The recovered civil records are byte-for-byte the ones that were
    // checkpointed; only the survey side rows moved.
    assert_eq!(
        serde_json::to_value(restored.settlements.records().collect::<Vec<_>>()).unwrap(),
        records
    );
    assert_eq!(restored.settlement_sequence, sequence);
    // The next position is the fourth of the ring (the north compass point:
    // east, south, west, then north), not the first, so the replay continued
    // the sweep instead of repeating it.
    let north = FoundingExpedition {
        destination: [anchor[0], 200, anchor[2] - distance],
        household,
    };
    flat_site(&mut restored, &north);
    admit(&mut restored, parent);
    assert_eq!(
        restored.settlements.get(parent).unwrap().founding.as_ref(),
        Some(&north),
        "the survey continues after the restart instead of repeating itself"
    );
}

#[test]
fn outpost_corridor_stays_inside_the_reserved_volume_height() {
    let (mut state, parent, expedition) = prepared_at(0, [160, 200, 0]);
    let project = house_project(parent, &expedition);
    assert!(planned_cells(&state, &project, "oak", &mut Default::default()).is_ok());
    let (_, plaza) = expedition.sites()[3];
    let apron = plaza[0] - 1;
    let seeds = plaza[2]..plaza[2] + 7;
    // A one-block rise inside the claim is a legal step, not a refusal.
    for z in seeds.clone() {
        state
            .world
            .set_block(apron, 201, z, state.registry.states.stone);
    }
    state.world.fold_overlay();
    assert!(
        planned_cells(&state, &project, "oak", &mut Default::default()).is_ok(),
        "a height step inside the reserved volume stays walkable"
    );
    // Two blocks below the claim floor leaves the reserved volume.
    for z in seeds {
        state
            .world
            .set_block(apron, 201, z, state.registry.states.air);
        state
            .world
            .set_block(apron, 200, z, state.registry.states.air);
        state
            .world
            .set_block(apron, 199, z, state.registry.states.air);
        state
            .world
            .set_block(apron, 198, z, state.registry.states.stone);
    }
    state.world.fold_overlay();
    assert!(
        planned_cells(&state, &project, "oak", &mut Default::default()).is_err(),
        "a corridor below the reserved volume has no route"
    );
}
