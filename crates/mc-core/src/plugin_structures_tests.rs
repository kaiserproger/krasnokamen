use super::*;
use crate::boundary::ChunkPos;

// A small village straddling the negative/zero chunk boundary. The generator
// advertises the site; observations still come from the real resident chunks.
struct FeatureVillageGenerator {
    terrain: mc_worldgen::TerrainGenerator,
}

impl mc_world::ChunkGenerator for FeatureVillageGenerator {
    fn generate(&self, pos: mc_world::ChunkPos) -> mc_world::Chunk {
        mc_world::ChunkGenerator::generate(&self.terrain, pos)
    }

    fn village_sites_in_region(
        &self,
        min: (i32, i32),
        max: (i32, i32),
    ) -> Vec<mc_world::GeneratedVillageSite> {
        if min.0 > 0 || min.1 > 0 || max.0 < 0 || max.1 < 0 {
            return Vec::new();
        }
        vec![mc_world::GeneratedVillageSite {
            start_chunk: (0, 0),
            structure: mc_data::Identifier::parse("minecraft:village_plains").unwrap(),
            min: mc_world::BlockPos {
                x: -1,
                y: 200,
                z: 0,
            },
            max: mc_world::BlockPos { x: 0, y: 200, z: 0 },
            pieces: Vec::new(),
        }]
    }
}

#[test]
fn feature_query_hides_partial_chunks_then_reports_bounded_resident_contents() {
    let registry = Arc::new(crate::registry::CoreRegistry::load(None).unwrap());
    let terrain = mc_worldgen::TerrainGenerator::new(42, registry.blocks.clone());
    let world = crate::world::ChunkWorld::new(
        42,
        Arc::new(FeatureVillageGenerator { terrain }),
        &registry,
        mc_world::BlockStateId(registry.states.air),
        [0, 201, 0],
        mc_world::OVERWORLD_GEOMETRY,
    );
    let mut state = TickState::new(registry, world, 2, 512);
    let left = ChunkPos { x: -1, z: 0 };
    let right = ChunkPos { x: 0, z: 0 };
    state
        .world
        .ensure_blocking(&[(left, 0)].into_iter().collect());
    assert!(state.world.has_chunk(-1, 0));
    assert!(!state.world.has_chunk(0, 0));

    let composter = state
        .registry
        .blocks
        .block(&mc_data::Identifier::parse("minecraft:composter").unwrap())
        .unwrap()
        .default
        .0;
    state.world.set_block(-1, 200, 0, composter);
    let request = ScriptOperationRequest::try_new(
        "list-villages",
        ScriptOperation::WorldStructure {
            operation: ScriptWorldStructureOperation::ListFeatures {
                cursor: Some("0:0".into()),
                limit: 1,
            },
        },
    )
    .unwrap();
    let outcome = execute(&mut state, "demo", &request);
    let ScriptOperationPayload::WorldStructure { result } = outcome.payload() else {
        panic!("expected structure outcome: {outcome:?}");
    };
    let ScriptWorldStructureResult::Features { page } = result.as_ref() else {
        panic!("expected feature page");
    };
    assert_eq!(page.features.len(), 1);
    let partial = &page.features[0];
    assert_eq!(partial.bounds.min, [-1, 200, 0]);
    assert_eq!(partial.bounds.max, [0, 200, 0]);
    assert!(!partial.contents_known);
    assert!(partial.blocks.is_empty());
    assert!(partial.interaction_points.is_empty());
    assert!(partial.entity_ids.is_empty());
    let feature_id = partial.feature_id.clone();

    state
        .world
        .ensure_blocking(&[(right, 0)].into_iter().collect());
    state.world.set_block(0, 200, 0, composter);
    // Adjacent content must not leak out of the advertised inclusive bounds.
    state.world.set_block(1, 200, 0, composter);
    let request = ScriptOperationRequest::try_new(
        "query-village",
        ScriptOperation::WorldStructure {
            operation: ScriptWorldStructureOperation::QueryFeature {
                feature_id: feature_id.clone(),
            },
        },
    )
    .unwrap();
    let outcome = execute(&mut state, "demo", &request);
    let ScriptOperationPayload::WorldStructure { result } = outcome.payload() else {
        panic!("expected structure outcome: {outcome:?}");
    };
    let ScriptWorldStructureResult::Feature { feature } = result.as_ref() else {
        panic!("expected feature");
    };
    assert_eq!(feature.feature_id, feature_id);
    assert_eq!(feature.kind, "minecraft:village");
    assert_eq!(feature.dimension, "minecraft:overworld");
    assert_eq!(feature.bounds.min, [-1, 200, 0]);
    assert_eq!(feature.bounds.max, [0, 200, 0]);
    assert!(feature.contents_known);
    assert_eq!(
        feature.blocks,
        vec![
            ScriptWorldFeatureBlock::new([-1, 200, 0], "minecraft:composter".into()),
            ScriptWorldFeatureBlock::new([0, 200, 0], "minecraft:composter".into()),
        ]
    );
    assert_eq!(
        feature.interaction_points,
        vec![
            ScriptWorksiteInteractionPoint::Workstation {
                at: [-1, 200, 0],
                capability: "minecraft:composter".into(),
            },
            ScriptWorksiteInteractionPoint::Workstation {
                at: [0, 200, 0],
                capability: "minecraft:composter".into(),
            },
        ]
    );
    assert!(feature.entity_ids.is_empty());
    feature.validate().unwrap();
}

fn state() -> TickState {
    let registry = Arc::new(crate::registry::CoreRegistry::load(None).unwrap());
    let terrain = mc_worldgen::TerrainGenerator::new(42, registry.blocks.clone());
    let spawn = terrain.locate_safe_spawn().unwrap();
    let world = crate::world::ChunkWorld::new(
        42,
        Arc::new(terrain),
        &registry,
        mc_world::BlockStateId(registry.states.air),
        [spawn.block_x, spawn.surface_y + 1, spawn.block_z],
        mc_world::OVERWORLD_GEOMETRY,
    );
    let mut state = TickState::new(registry, world, 2, 512);
    state.tickets.insert(
        "structure-tests".into(),
        (
            ChunkPos {
                x: spawn.block_x.div_euclid(16),
                z: spawn.block_z.div_euclid(16),
            },
            0,
        ),
    );
    let wanted = state.desired_chunks();
    state.world.ensure_blocking(&wanted);
    state.refresh_active_chunks(state.tick);
    state
}
fn anchor(state: &TickState) -> [i32; 3] {
    let spawn = state.world.world_spawn();
    [
        spawn[0].div_euclid(16) * 16 + 4,
        200,
        spawn[2].div_euclid(16) * 16 + 4,
    ]
}
fn authored(id: &str) -> String {
    format!(
        "id = \"{id}\"\nrevision = 1\n[footprint]\nsize = [2,2,3]\nanchor = [0,0,0]\n[[palette]]\nindex = 0\nblock = \"minecraft:stone\"\nproperties = {{}}\n[[blocks]]\nx = 0\ny = 0\nz = 0\npalette = 0\n[[blocks]]\nx = 1\ny = 1\nz = 2\npalette = 0\n[[street_connection]]\nat = [0,0,1]\nfacing = \"north\"\n"
    )
}
fn blueprint(state: &TickState) -> Arc<Blueprint> {
    BlueprintCatalog::from_files(
        &state.registry.blocks,
        "authored",
        &[("house.toml".into(), authored("authored:house"))],
    )
    .unwrap()
    .get("authored:house")
    .unwrap()
    .clone()
}
fn stored_structure(state: &mut TickState) -> String {
    let blueprint = blueprint(state);
    let at = anchor(state);
    let instance = BlueprintInstance::new(blueprint.clone(), QuarterTurn::None, at);
    let (stages, cells) = planned_cells(state, &instance).unwrap();
    let plan = resource_plan(&stages);
    let remaining: Vec<_> = stages.iter().flat_map(|s| s.materials.clone()).collect();
    let snapshot = ScriptStructureSnapshot::new(
        "saved-house".into(),
        blueprint.id().into(),
        state.dimension.name().into(),
        ScriptStructureState::Prepared,
        1,
        at,
        0,
        blueprint.size(),
        stages,
        0,
        0,
        inventories::resource_plan_hash(&plan),
        None,
        0,
        Vec::new(),
        remaining,
        None,
        worksites::planned_points(state, &instance).unwrap(),
    );
    let image = fingerprint(state, bounds(at, blueprint.size()).unwrap(), false).unwrap();
    let mut ledger = LedgerView(Arc::new(Ledger::default()));
    ledger.revision = 1;
    ledger.insert_structure(
        snapshot.structure_id.clone(),
        Structure {
            owner: "demo".into(),
            settlement: None,
            liquid: None,
            settlement_preparation: None,
            snapshot,
            blueprint_hash: blueprint.content_hash().into(),
            image,
            admission: provenance::Admission::Plugin,
            cells,
            portions: Vec::new(),
            cut_credits: BTreeMap::new(),
            crafting_delta: BTreeMap::new(),
        },
    );
    save(state, ledger);
    "saved-house".into()
}

/// Every `@native-structures` key and value, the persisted ledger as written.
fn ledger_domain(state: &TickState) -> BTreeMap<String, serde_json::Value> {
    state
        .plugins
        .domain_entries(OWNER)
        .map(|(key, value)| (key.to_owned(), value.clone()))
        .collect()
}

#[test]
fn strict_catalog_uses_authored_namespace_not_package_id() {
    let state = state();
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir(root.path().join("structures")).unwrap();
    std::fs::write(
        root.path().join("structures/house.toml"),
        authored("authored:house"),
    )
    .unwrap();
    let roots = BTreeMap::from([("arbitrary-package-id".into(), root.path().to_path_buf())]);
    let catalogs = load_catalog(&roots, &state.registry.blocks).unwrap();
    assert!(
        catalogs["arbitrary-package-id"]
            .get("authored:house")
            .is_some()
    );
    assert!(
        catalogs["arbitrary-package-id"]
            .get("arbitrary-package-id:house")
            .is_none()
    );
}
#[test]
fn duplicate_cross_package_blueprint_identity_fails_startup() {
    let state = state();
    let first = tempfile::tempdir().unwrap();
    let second = tempfile::tempdir().unwrap();
    for root in [&first, &second] {
        std::fs::create_dir(root.path().join("structures")).unwrap();
        std::fs::write(
            root.path().join("structures/house.toml"),
            authored("authored:house"),
        )
        .unwrap();
    }
    let roots = BTreeMap::from([
        ("one".into(), first.path().to_path_buf()),
        ("two".into(), second.path().to_path_buf()),
    ]);
    assert!(load_catalog(&roots, &state.registry.blocks).is_err());
}
#[test]
fn stray_and_symlinked_catalog_entries_are_not_silently_accepted() {
    let state = state();
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("structures");
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(dir.join("notes.txt"), "not a blueprint").unwrap();
    let roots = BTreeMap::from([("demo".into(), root.path().to_path_buf())]);
    assert!(load_catalog(&roots, &state.registry.blocks).is_err());
    std::fs::remove_file(dir.join("notes.txt")).unwrap();
    let outside = root.path().join("outside.toml");
    std::fs::write(&outside, authored("authored:house")).unwrap();
    std::os::unix::fs::symlink(outside, dir.join("house.toml")).unwrap();
    assert!(load_catalog(&roots, &state.registry.blocks).is_err());
}
#[test]
fn stage_geometry_rotates_actual_native_states_and_costs_exact_blocks() {
    let state = state();
    let at = anchor(&state);
    let instance = BlueprintInstance::new(blueprint(&state), QuarterTurn::Cw90, at);
    let (plans, cells) = planned_cells(&state, &instance).unwrap();
    assert_eq!(plans.len(), 1);
    assert_eq!(plans[0].stage, "body");
    assert_eq!(plans[0].work_units, 2);
    assert_eq!(
        plans[0].materials,
        vec![ScriptStructureMaterial::new("minecraft:stone".into(), 2)]
    );
    let positions: Vec<_> = cells[0].iter().map(|cell| cell.at).collect();
    assert_eq!(
        positions,
        vec![[at[0], at[1] + 1, at[2] + 1], [at[0] + 2, at[1], at[2]]]
    );
    assert!(cells[0].iter().all(|cell| {
        state
            .registry
            .blocks
            .by_id(mc_world::BlockStateId(cell.state))
            .unwrap()
            .block
            .id
            .as_str()
            == "minecraft:stone"
    }));
}
#[test]
fn survey_token_is_real_volume_fence_not_unrelated_chunk_revision() {
    let mut state = state();
    let at = anchor(&state);
    let bounds = ScriptWorldBounds::new(at, [at[0] + 1, at[1] + 1, at[2] + 1]).unwrap();
    let (_, result) = survey(&mut state, "demo", "minecraft:overworld", bounds).unwrap();
    let ScriptWorldStructureResult::Survey { survey } = result else {
        panic!("survey")
    };
    let stone = state.registry.states.stone;
    state.world.set_block(at[0] + 3, at[1], at[2], stone);
    let ledger = ledger(&state).unwrap();
    validate_survey(
        &state,
        "demo",
        &ledger,
        &survey.survey_token,
        "minecraft:overworld",
        bounds,
        survey.world_revision,
    )
    .unwrap();
    state.world.set_block(at[0], at[1], at[2], stone);
    assert_eq!(
        validate_survey(
            &state,
            "demo",
            &ledger,
            &survey.survey_token,
            "minecraft:overworld",
            bounds,
            survey.world_revision
        )
        .err(),
        Some(Failure::StaleRevision)
    );
}
#[test]
fn survey_unknown_chunks_refuses_instead_of_minting_air_facts() {
    let mut state = state();
    let bounds = ScriptWorldBounds::new([20_000, 100, 20_000], [20_001, 101, 20_001]).unwrap();
    assert_eq!(
        survey(&mut state, "demo", "minecraft:overworld", bounds).err(),
        Some(Failure::Unloaded)
    );
    assert!(ledger(&state).unwrap().surveys().is_empty());
    let facts = worksites::facts(&state, [20_000, 100, 20_000]).unwrap();
    assert_eq!(facts.block, None);
    assert!(!facts.standable);
    assert!(!facts.container);
}
#[test]
fn worksite_registration_checks_live_point_and_owned_survey() {
    let mut state = state();
    let at = anchor(&state);
    let bounds = ScriptWorldBounds::new(at, at).unwrap();
    let (_, result) = survey(&mut state, "demo", "minecraft:overworld", bounds).unwrap();
    let ScriptWorldStructureResult::Survey { survey } = result else {
        panic!("survey")
    };
    let request = ScriptWorksiteRequest::new(
        bounds,
        vec![ScriptWorksiteInteractionPoint::Block {
            at,
            block: "minecraft:stone".into(),
        }],
        survey.survey_token.clone(),
        survey.world_revision,
    );
    let operation = ScriptWorldStructureOperation::RegisterWorksite {
        operation_id: "register".into(),
        request: Box::new(request),
    };
    assert_eq!(
        execute_operation(&mut state, "other", &operation).err(),
        Some(Failure::Forbidden)
    );
    assert_eq!(
        execute_operation(&mut state, "demo", &operation).err(),
        Some(Failure::Blocked)
    );
    assert!(ledger(&state).unwrap().worksites().is_empty());
}
#[test]
fn saved_structure_has_real_status_and_lifecycle_fences() {
    let mut state = state();
    let id = stored_structure(&mut state);
    validate(&state).unwrap();
    let (_, result) = execute_operation(
        &mut state,
        "demo",
        &ScriptWorldStructureOperation::Status {
            structure_id: id.clone(),
        },
    )
    .unwrap();
    let ScriptWorldStructureResult::Structure { structure } = result else {
        panic!("status")
    };
    assert_eq!(structure.current_stage_index, 0);
    assert_eq!(structure.completed_work_units, 0);
    assert_eq!(
        execute_operation(
            &mut state,
            "other",
            &ScriptWorldStructureOperation::Status {
                structure_id: id.clone()
            }
        )
        .err(),
        Some(Failure::Forbidden)
    );
    let (_, paused) = execute_operation(
        &mut state,
        "demo",
        &ScriptWorldStructureOperation::PauseStructure {
            operation_id: "pause".into(),
            structure_id: id.clone(),
            expected_revision: 1,
        },
    )
    .unwrap();
    let ScriptWorldStructureResult::Structure { structure: paused } = paused else {
        panic!("pause")
    };
    assert_eq!(paused.state, ScriptStructureState::Paused);
    assert_eq!(
        execute_operation(
            &mut state,
            "demo",
            &ScriptWorldStructureOperation::ResumeStructure {
                operation_id: "resume-stale".into(),
                structure_id: id.clone(),
                expected_revision: 1
            }
        )
        .err(),
        Some(Failure::StaleRevision)
    );
    let (_, resumed) = execute_operation(
        &mut state,
        "demo",
        &ScriptWorldStructureOperation::ResumeStructure {
            operation_id: "resume".into(),
            structure_id: id,
            expected_revision: paused.revision,
        },
    )
    .unwrap();
    let ScriptWorldStructureResult::Structure { structure: resumed } = resumed else {
        panic!("resume")
    };
    assert_eq!(resumed.state, ScriptStructureState::Running);
}
#[test]
fn changed_site_prevents_resume_without_hiding_native_changes() {
    let mut state = state();
    let id = stored_structure(&mut state);
    let (revision, _) = execute_operation(
        &mut state,
        "demo",
        &ScriptWorldStructureOperation::PauseStructure {
            operation_id: "pause".into(),
            structure_id: id.clone(),
            expected_revision: 1,
        },
    )
    .unwrap();
    let at = anchor(&state);
    let stone = state.registry.states.stone;
    state.world.set_block(at[0], at[1], at[2], stone);
    assert_eq!(
        execute_operation(
            &mut state,
            "demo",
            &ScriptWorldStructureOperation::ResumeStructure {
                operation_id: "resume".into(),
                structure_id: id,
                expected_revision: revision
            }
        )
        .err(),
        Some(Failure::Blocked)
    );
    assert_eq!(state.world.block_at(at[0], at[1], at[2]), Some(stone));
}
#[test]
fn corrupt_staged_geometry_cannot_recover_as_success() {
    let mut state = state();
    let id = stored_structure(&mut state);
    let mut ledger = ledger(&state).unwrap();
    ledger.structure_mut(&id).unwrap().cells[0][0].at[0] += 100;
    save(&mut state, ledger);
    assert!(validate(&state).is_err());
}

/// PrepLifecycle §2.3 fence C: `admission` is a required field of every
/// structure record, and its kind must match the record's owner.
#[test]
fn a_structure_record_without_a_matching_admission_refuses_startup() {
    let mut state = state();
    let id = stored_structure(&mut state);
    validate(&state).unwrap();
    let key = ledger::structure_key(&id);
    let mut stripped = state.plugins.get_domain(OWNER, &key).unwrap().clone();
    stripped
        .as_object_mut()
        .unwrap()
        .remove("admission")
        .expect("every record carries its admission");
    state.plugins.set_domain(OWNER, &key, stripped);
    assert!(validate(&state).is_err(), "a record without admission");

    let mut state = self::state();
    let id = stored_structure(&mut state);
    let mut ledger = ledger_mut(&mut state).unwrap();
    ledger.structure_mut(&id).unwrap().admission = provenance::Admission::Captured { since: 0 };
    save(&mut state, ledger);
    assert!(
        validate(&state).is_err(),
        "a plugin record with a settlement admission"
    );
}

#[test]
fn survey_expiry_counts_global_plugin_transactions_not_local_domain_updates() {
    let mut state = state();
    let at = anchor(&state);
    let bounds = ScriptWorldBounds::new(at, at).unwrap();
    let (_, result) = survey(&mut state, "demo", "minecraft:overworld", bounds).unwrap();
    let ScriptWorldStructureResult::Survey { survey } = result else {
        panic!("survey")
    };
    let mut local = ledger(&state).unwrap();
    assert_eq!(local.surveys()[&survey.survey_token].expires, 64);
    local.revision += 100;
    save(&mut state, local);
    let local = ledger(&state).unwrap();
    for index in 0..64 {
        state.plugins.apply_storage(
            "other-package",
            &[ScriptStorageMutation::CompareAndSwap {
                key: format!("transaction-{index}"),
                expected_version: None,
                value: "committed".into(),
            }],
        );
    }
    validate_survey(
        &state,
        "demo",
        &local,
        &survey.survey_token,
        "minecraft:overworld",
        bounds,
        survey.world_revision,
    )
    .unwrap();
    state.plugins.apply_storage(
        "other-package",
        &[ScriptStorageMutation::CompareAndSwap {
            key: "transaction-64".into(),
            expected_version: None,
            value: "committed".into(),
        }],
    );
    assert_eq!(
        validate_survey(
            &state,
            "demo",
            &local,
            &survey.survey_token,
            "minecraft:overworld",
            bounds,
            survey.world_revision,
        ),
        Err(Failure::StaleRevision)
    );
}

fn held_structure(state: &mut TickState) -> (String, String, ScriptInventoryEndpoint) {
    let id = stored_structure(state);
    let at = anchor(state);
    let pos = BlockPos {
        x: at[0] + 4,
        y: at[1],
        z: at[2],
    };
    let chest = state
        .registry
        .blocks
        .block(&mc_data::Identifier::parse("minecraft:chest").unwrap())
        .unwrap()
        .default
        .0;
    crate::block_entity_defaults::accepted_placement(state, pos, chest);
    state.world.set_block(pos.x, pos.y, pos.z, chest);
    crate::block_entity_defaults::after_blocks(state, &[(pos, chest)]);
    let stone = state
        .registry
        .items
        .id_of(&mc_data::Identifier::parse("minecraft:stone").unwrap())
        .unwrap();
    state
        .block_entities
        .get_mut(&(pos.x, pos.y, pos.z))
        .unwrap()
        .slots[0] = mc_data::ItemStack::new(stone, 2);
    let endpoint = ScriptInventoryEndpoint::Container {
        dimension: state.dimension.name().into(),
        position: ScriptBlockPosition::new(pos.x, pos.y, pos.z),
    };
    let mut local = ledger(state).unwrap();
    let record = local.structure_mut(&id).unwrap();
    let plan = resource_plan(&record.snapshot.stages);
    let fence = inventories::load(state, "demo", &endpoint).unwrap().fence;
    let request = ScriptOperationRequest::try_new(
        "reserve-materials",
        ScriptOperation::Inventory {
            operation: ScriptOwnedInventoryOperation::Reserve {
                operation_id: "reserve-materials".into(),
                endpoint: endpoint.clone(),
                resource_plan: plan,
                expected_revision: fence,
            },
        },
    )
    .unwrap();
    inventories::execute(state, "demo", &request);
    let reference =
        inventories::matching_reservation(state, "demo", &record.snapshot.resource_plan_hash, &id)
            .unwrap();
    let mut reservation = inventories::reservation(state, "demo", &reference).unwrap();
    reservation.snapshot.bound_to = Some(id.clone());
    inventories::save_reservation(state, reservation).unwrap();
    record.snapshot.reservation_ref = Some(reference.clone());
    save(state, local);
    (id, reference, endpoint)
}

#[test]
fn cancellation_unlocks_native_source_without_minting_refunds() {
    let mut state = state();
    let (id, reference, endpoint) = held_structure(&mut state);
    let before = inventories::load(&state, "demo", &endpoint).unwrap();
    assert_eq!(
        inventories::reserved(&state, &endpoint)["minecraft:stone"],
        2
    );
    execute_operation(
        &mut state,
        "demo",
        &ScriptWorldStructureOperation::CancelStructure {
            operation_id: "cancel".into(),
            structure_id: id,
            expected_revision: 1,
        },
    )
    .unwrap();
    let after = inventories::load(&state, "demo", &endpoint).unwrap();
    assert_eq!(before.slots, after.slots);
    assert_eq!(before.fence, after.fence);
    assert!(inventories::reserved(&state, &endpoint).is_empty());
    let reservation = inventories::reservation(&state, "demo", &reference).unwrap();
    assert!(reservation.snapshot.released);
    assert_eq!(reservation.snapshot.quantities[0].returned, 2);
    assert!(reservation.snapshot.bound_to.is_none());
    assert_eq!(reservation.snapshot.quantities[0].consumed, 0);
}

#[test]
fn cancelled_structure_survives_pruned_history_but_live_or_wrong_owner_reference_fails() {
    let mut state = state();
    let (id, reference, _) = held_structure(&mut state);
    execute_operation(
        &mut state,
        "demo",
        &ScriptWorldStructureOperation::CancelStructure {
            operation_id: "cancel".into(),
            structure_id: id.clone(),
            expected_revision: 1,
        },
    )
    .unwrap();
    let released = inventories::reservation(&state, "demo", &reference).unwrap();
    for index in 0..256 {
        let mut later = released.clone();
        later.snapshot.reservation_ref = format!("later-{index}");
        inventories::save_reservation(&mut state, later).unwrap();
    }
    assert!(!inventories::retains_reservation(&state, &reference));
    inventories::validate(&state).unwrap();
    validate(&state).unwrap();

    let mut local = ledger(&state).unwrap();
    local.structure_mut(&id).unwrap().snapshot.state = ScriptStructureState::Running;
    save(&mut state, local);
    assert!(validate(&state).is_err());

    let mut foreign = released;
    foreign.owner = "other".into();
    foreign.snapshot.reservation_ref = "foreign".into();
    inventories::save_reservation(&mut state, foreign).unwrap();
    let mut local = ledger(&state).unwrap();
    let record = local.structure_mut(&id).unwrap();
    record.snapshot.state = ScriptStructureState::Cancelled;
    record.snapshot.reservation_ref = Some("foreign".into());
    save(&mut state, local);
    assert!(validate(&state).is_err());
}

#[test]
fn cancellation_capacity_failure_keeps_source_reservation_and_domain_unchanged() {
    let mut state = state();
    let (id, reference, endpoint) = held_structure(&mut state);
    let mut local = ledger(&state).unwrap();
    local.revision = u64::MAX;
    save(&mut state, local);
    let source = inventories::load(&state, "demo", &endpoint).unwrap();
    let reservation =
        serde_json::to_value(inventories::reservation(&state, "demo", &reference).unwrap())
            .unwrap();
    let domain = ledger_domain(&state);
    assert_eq!(
        execute_operation(
            &mut state,
            "demo",
            &ScriptWorldStructureOperation::CancelStructure {
                operation_id: "cancel".into(),
                structure_id: id,
                expected_revision: 1,
            },
        )
        .err(),
        Some(Failure::Capacity)
    );
    assert_eq!(ledger_domain(&state), domain);
    assert_eq!(
        serde_json::to_value(inventories::reservation(&state, "demo", &reference).unwrap())
            .unwrap(),
        reservation
    );
    assert_eq!(
        source.slots,
        inventories::load(&state, "demo", &endpoint).unwrap().slots
    );
    assert_eq!(
        inventories::reserved(&state, &endpoint)["minecraft:stone"],
        2
    );
}

struct StructureBuildFixture {
    state: TickState,
    boundary: ScriptBoundary,
    host: ScriptHostEndpoint,
    admission: HostCommandAdmission,
    request: ScriptOperationRequest,
    endpoint: ScriptInventoryEndpoint,
}

impl StructureBuildFixture {
    fn new(hooked: bool) -> Self {
        Self::from_world(state(), hooked)
    }

    fn from_world(mut state: TickState, hooked: bool) -> Self {
        use mc_script::precommit::{HookFailurePolicy, HookKind, HookRegistration};
        use std::num::NonZeroUsize;
        let (boundary, host) = script_boundary_pair(
            NonZeroUsize::new(128).unwrap(),
            NonZeroUsize::new(128).unwrap(),
        );
        let manifest = ScriptPluginManifest::new(
            "demo",
            "Generic structure builder",
            "1",
            COMPONENT_PLUGIN_API_VERSION,
        )
        .declare_world_structures()
        .validate()
        .unwrap();
        host.register_plugin_routes(&manifest).unwrap();
        if hooked {
            boundary
                .set_precommit_hooks(vec![HookRegistration::new(
                    "protector",
                    HookKind::Build,
                    0,
                    HookFailurePolicy::Deny,
                )])
                .unwrap();
        }
        let mut runtime = crate::plugin::PluginRuntime::with_test_boundary(boundary.clone());
        runtime.set_test_catalogs(BTreeMap::from([(
            "demo".into(),
            BlueprintCatalog::from_files(
                &state.registry.blocks,
                "authored",
                &[("house.toml".into(), authored("authored:house"))],
            )
            .unwrap(),
        )]));
        state.plugin_runtime = Some(runtime);
        let (structure_id, reservation_ref, endpoint) = held_structure(&mut state);
        let request = ScriptOperationRequest::try_new(
            "advance-request",
            ScriptOperation::WorldStructure {
                operation: ScriptWorldStructureOperation::AdvanceStructure {
                    operation_id: "advance".into(),
                    structure_id,
                    stage: "body".into(),
                    reservation_ref,
                    expected_revision: 1,
                    work_units: 2,
                },
            },
        )
        .unwrap();
        Self {
            state,
            boundary,
            host,
            admission: HostCommandAdmission::from_manifest(&manifest),
            request,
            endpoint,
        }
    }

    fn submit(&self, request: ScriptOperationRequest) {
        let mut batch = CommandBatch::new(std::num::NonZeroUsize::new(1).unwrap());
        batch
            .try_push_authorized(
                ScriptCommand::Operation { request },
                self.admission.capabilities(),
            )
            .unwrap();
        self.host
            .try_submit_plugin_batch(&self.admission, batch)
            .unwrap();
    }

    fn question(&mut self) -> mc_script::precommit::Request {
        match self.host.recv_input_blocking() {
            Some(ScriptHostInput::Precommit(request)) => request,
            _ => panic!("server-owned construction must ask the canonical build hook"),
        }
    }

    fn outcomes(&self) -> Vec<ScriptOperationOutcome> {
        self.state
            .plugin_runtime
            .as_ref()
            .unwrap()
            .pending_events
            .iter()
            .filter_map(|event| {
                assert_eq!(event.target_plugin_id(), Some("demo"));
                match event.kind() {
                    ScriptEventKind::OperationResult { outcome, .. } => Some(outcome.clone()),
                    _ => None,
                }
            })
            .collect()
    }
}

#[test]
fn server_owned_build_keeps_displacement_inside_its_survey_before_charging() {
    use crate::fluids::{Fluid, hydro};
    for hooked in [false, true] {
        let mut state = state();
        let [x, y, z] = anchor(&state);
        let from = BlockPos { x, y, z };
        let south = BlockPos { z: z + 1, ..from };
        let outside = BlockPos { y: y - 1, ..from };
        // The first free face is outside the permit. South is one unit short
        // and the other two permitted faces are solid.
        state
            .world
            .set_block(x + 1, y, z, state.registry.states.stone);
        state
            .world
            .set_block(x, y + 1, z, state.registry.states.stone);
        hydro::write(&mut state, from, Fluid::Water, 5999, &mut Vec::new());
        hydro::write(&mut state, south, Fluid::Water, 42002, &mut Vec::new());
        let mut fixture = StructureBuildFixture::from_world(state, hooked);
        let before = ledger_domain(&fixture.state);
        let inventory = inventories::load(&fixture.state, "demo", &fixture.endpoint)
            .unwrap()
            .slots;
        fixture.submit(fixture.request.clone());
        crate::plugin::pump(&mut fixture.state);
        assert_eq!(fixture.outcomes()[0].failure(), Some(Failure::Blocked));
        assert_eq!(ledger_domain(&fixture.state), before);
        assert_eq!(
            inventories::load(&fixture.state, "demo", &fixture.endpoint)
                .unwrap()
                .slots,
            inventory
        );
        assert!(fixture.state.plugin_block_writes.is_empty());
        assert_eq!(hydro::free(&fixture.state, from, Fluid::Water), Some(5999));
        assert_eq!(
            hydro::free(&fixture.state, south, Fluid::Water),
            Some(42002)
        );
        assert_eq!(hydro::free(&fixture.state, outside, Fluid::Water), Some(0));
    }
}

#[test]
fn server_owned_build_releases_only_the_kelp_stock_once() {
    use crate::fluids::{Fluid, hydro};
    use mc_script::precommit::HookDecision;
    let mut state = state();
    let [x, y, z] = anchor(&state);
    let from = BlockPos { x, y, z };
    let south = BlockPos { z: z + 1, ..from };
    let kelp = crate::farming_tests::block(&state, "kelp", &[("age", "0")]);
    hydro::write(&mut state, from, Fluid::Water, 12_000, &mut Vec::new());
    state.world.set_block(x, y, z, kelp);
    hydro::write(&mut state, south, Fluid::Water, 1, &mut Vec::new());
    let mut fixture = StructureBuildFixture::from_world(state, true);
    fixture.submit(fixture.request.clone());
    crate::plugin::pump(&mut fixture.state);
    assert!(fixture.outcomes().is_empty());
    let question = fixture.question();
    assert_eq!(
        hydro::carried_water(&fixture.state, from, kelp),
        Some(12_000)
    );
    assert_eq!(hydro::free(&fixture.state, south, Fluid::Water), Some(1));
    question.answer(HookDecision::Keep, Vec::new()).unwrap();
    crate::plugin::pump(&mut fixture.state);
    let outcome = &fixture.outcomes()[0];
    assert_eq!(outcome.state(), ScriptOperationState::Committed);
    assert_eq!(
        &crate::plugin::operation(&mut fixture.state, "demo", &fixture.request),
        outcome
    );
    let state = &fixture.state;
    assert_eq!(
        state.world.block_at(x, y, z),
        Some(state.registry.states.stone)
    );
    assert_eq!(state.world.hydro.cells.get(from), None);
    assert_eq!(hydro::free(state, south, Fluid::Water), Some(12_001));
    assert_eq!(
        state
            .plugin_block_writes
            .iter()
            .filter(|(p, _)| *p == south)
            .count(),
        1
    );
    assert!(
        inventories::load(state, "demo", &fixture.endpoint)
            .unwrap()
            .slots
            .values()
            .all(|stack| stack.is_empty())
    );
}

#[test]
fn server_owned_build_fences_hidden_source_and_receiver_before_keep() {
    use crate::fluids::{Fluid, hydro};
    use mc_script::precommit::{HookContext, HookDecision};
    for change in ["source", "receiver", "none"] {
        let mut fixture = StructureBuildFixture::new(true);
        let [x, y, z] = anchor(&fixture.state);
        let from = BlockPos { x, y, z };
        let south = BlockPos { z: z + 1, ..from };
        let down = BlockPos { y: y - 1, ..from };
        hydro::write(
            &mut fixture.state,
            from,
            Fluid::Water,
            4100,
            &mut Vec::new(),
        );
        hydro::write(
            &mut fixture.state,
            south,
            Fluid::Water,
            3900,
            &mut Vec::new(),
        );
        let before = ledger_domain(&fixture.state);
        let inventory = inventories::load(&fixture.state, "demo", &fixture.endpoint)
            .unwrap()
            .slots;
        fixture.submit(fixture.request.clone());
        crate::plugin::pump(&mut fixture.state);
        assert!(fixture.outcomes().is_empty());
        let question = fixture.question();
        let HookContext::Build(context) = question.context() else {
            panic!("build")
        };
        assert!(
            context
                .edits()
                .iter()
                .any(|edit| [edit.x, edit.y, edit.z] == [x, y, z + 1]
                    && edit.proposed_state == fixture.state.registry.states.water_levels[7])
        );
        match change {
            "source" => hydro::write(
                &mut fixture.state,
                from,
                Fluid::Water,
                4101,
                &mut Vec::new(),
            ),
            "receiver" => hydro::write(
                &mut fixture.state,
                south,
                Fluid::Water,
                3901,
                &mut Vec::new(),
            ),
            _ => {}
        }
        question.answer(HookDecision::Keep, Vec::new()).unwrap();
        crate::plugin::pump(&mut fixture.state);
        assert_eq!(hydro::free(&fixture.state, down, Fluid::Water), Some(0));
        let stock = inventories::load(&fixture.state, "demo", &fixture.endpoint)
            .unwrap()
            .slots;
        if change != "none" {
            assert_eq!(
                fixture.outcomes()[0].failure(),
                Some(Failure::StaleRevision)
            );
            assert_eq!(ledger_domain(&fixture.state), before);
            assert_eq!(stock, inventory);
            assert!(fixture.state.plugin_block_writes.is_empty());
            assert_eq!(
                hydro::free(&fixture.state, from, Fluid::Water),
                Some(4100 + u16::from(change == "source"))
            );
            assert_eq!(
                hydro::free(&fixture.state, south, Fluid::Water),
                Some(3900 + u16::from(change == "receiver"))
            );
        } else {
            assert_eq!(
                fixture.outcomes()[0].state(),
                ScriptOperationState::Committed
            );
            assert!(stock.values().all(|stack| stack.is_empty()));
            assert_eq!(
                fixture.state.world.block_at(x, y, z),
                Some(fixture.state.registry.states.stone)
            );
            assert_eq!(fixture.state.world.hydro.cells.get(from), None);
            assert_eq!(hydro::free(&fixture.state, south, Fluid::Water), Some(8000));
            assert!(
                fixture
                    .state
                    .plugin_block_writes
                    .contains(&(south, fixture.state.registry.states.water_levels[7]))
            );
        }
    }
}

#[test]
fn server_owned_build_waits_nonblocking_for_keep_and_coalesces_exact_once_retries() {
    use mc_script::precommit::{HookActor, HookContext, HookDecision};
    let mut fixture = StructureBuildFixture::new(true);
    let plan = prepare_build(&fixture.state, "demo", &fixture.request)
        .unwrap()
        .unwrap();
    let before = serde_json::to_value(&fixture.state.plugins).unwrap();
    fixture.submit(fixture.request.clone());
    fixture.submit(
        ScriptOperationRequest::try_new("retry-request", fixture.request.operation().clone())
            .unwrap(),
    );
    crate::plugin::pump(&mut fixture.state);
    assert!(fixture.outcomes().is_empty());
    assert_eq!(
        serde_json::to_value(&fixture.state.plugins).unwrap(),
        before
    );
    assert!(fixture.state.plugin_block_writes.is_empty());
    let question = fixture.question();
    assert_eq!(question.context(), &plan.context);
    let HookContext::Build(context) = question.context() else {
        panic!("construction asks a build question");
    };
    assert_eq!(context.actor(), &HookActor::Plugin("demo".into()));
    assert_eq!(context.dimension(), fixture.state.dimension.name());
    assert_eq!(context.edits().len(), 2);
    for edit in context.edits() {
        assert_eq!(
            fixture.state.world.block_at(edit.x, edit.y, edit.z),
            Some(edit.previous_state)
        );
    }
    question.answer(HookDecision::Keep, Vec::new()).unwrap();
    crate::plugin::pump(&mut fixture.state);
    let outcomes = fixture.outcomes();
    assert_eq!(outcomes.len(), 2);
    assert_eq!(outcomes[0], outcomes[1]);
    assert_eq!(outcomes[0].state(), ScriptOperationState::Committed);
    assert_eq!(fixture.state.plugin_block_writes.len(), 2);
    assert!(
        inventories::load(&fixture.state, "demo", &fixture.endpoint)
            .unwrap()
            .slots
            .values()
            .all(|stack| stack.is_empty())
    );
    let committed = serde_json::to_value(&fixture.state.plugins).unwrap();
    assert_eq!(
        crate::plugin::operation(&mut fixture.state, "demo", &fixture.request),
        outcomes[0]
    );
    assert_eq!(
        serde_json::to_value(&fixture.state.plugins).unwrap(),
        committed
    );
}

#[test]
fn denied_failed_and_expired_server_owned_builds_leave_no_world_or_plugin_post_image() {
    use mc_script::precommit::{HookDecision, HookFailure};
    for failure in [
        None,
        Some(HookFailure::Unavailable),
        Some(HookFailure::Expired),
    ] {
        let mut fixture = StructureBuildFixture::new(true);
        let before = serde_json::to_value(&fixture.state.plugins).unwrap();
        let inventory = inventories::load(&fixture.state, "demo", &fixture.endpoint).unwrap();
        fixture.submit(fixture.request.clone());
        crate::plugin::pump(&mut fixture.state);
        let question = fixture.question();
        if let Some(failure) = failure {
            question.fail(failure).unwrap();
        } else {
            question.answer(HookDecision::Cancel, Vec::new()).unwrap();
        }
        crate::plugin::pump(&mut fixture.state);
        let outcomes = fixture.outcomes();
        assert_eq!(outcomes.len(), 1);
        assert_eq!(outcomes[0].state(), ScriptOperationState::Rejected);
        assert_eq!(
            serde_json::to_value(&fixture.state.plugins).unwrap(),
            before
        );
        assert_eq!(
            inventories::load(&fixture.state, "demo", &fixture.endpoint)
                .unwrap()
                .slots,
            inventory.slots
        );
        assert!(fixture.state.plugin_block_writes.is_empty());
        assert!(
            fixture
                .state
                .plugins
                .operation_receipt("demo", "advance")
                .is_none()
        );
    }
}

#[test]
fn server_owned_build_rechecks_blocks_material_custody_and_source_registration_before_commit() {
    use mc_script::precommit::{HookContext, HookDecision};
    for changed in ["footprint", "inventory", "source", "roster"] {
        let mut fixture = StructureBuildFixture::new(true);
        fixture.submit(fixture.request.clone());
        crate::plugin::pump(&mut fixture.state);
        let question = fixture.question();
        match changed {
            "footprint" => {
                let HookContext::Build(context) = question.context() else {
                    unreachable!()
                };
                let edit = context.edits()[0];
                fixture
                    .state
                    .world
                    .set_block(edit.x, edit.y, edit.z, edit.proposed_state);
            }
            "inventory" => {
                let ScriptInventoryEndpoint::Container { position, .. } = &fixture.endpoint else {
                    unreachable!()
                };
                fixture
                    .state
                    .block_entities
                    .get_mut(&(position.x, position.y, position.z))
                    .unwrap()
                    .slots[0]
                    .count -= 1;
            }
            "source" => fixture.host.unregister_plugin_routes("demo"),
            "roster" => fixture.boundary.set_precommit_hooks(Vec::new()).unwrap(),
            _ => unreachable!(),
        }
        let before = serde_json::to_value(&fixture.state.plugins).unwrap();
        question.answer(HookDecision::Keep, Vec::new()).unwrap();
        crate::plugin::pump(&mut fixture.state);
        assert_eq!(
            fixture.outcomes()[0].failure(),
            Some(Failure::StaleRevision),
            "{changed}"
        );
        assert_eq!(
            serde_json::to_value(&fixture.state.plugins).unwrap(),
            before,
            "{changed}"
        );
        assert!(fixture.state.plugin_block_writes.is_empty(), "{changed}");
    }
}

#[test]
fn server_owned_build_rechecks_hook_storage_guards_in_the_handlers_namespace() {
    use mc_script::precommit::{HookDecision, HookStorageVersionGuards};
    let mut fixture = StructureBuildFixture::new(true);
    fixture.state.plugins.apply_storage(
        "protector",
        &[ScriptStorageMutation::compare_and_swap("claim", None, "allowed").unwrap()],
    );
    let version = fixture.state.plugins.version("protector", "claim").unwrap();
    fixture.submit(fixture.request.clone());
    crate::plugin::pump(&mut fixture.state);
    fixture
        .question()
        .answer(
            HookDecision::Keep,
            vec![HookStorageVersionGuards::new(
                "protector".into(),
                vec![ScriptPluginStorageVersionGuard::new(
                    "claim".into(),
                    version,
                )],
            )],
        )
        .unwrap();
    fixture.state.plugins.apply_storage(
        "protector",
        &[ScriptStorageMutation::compare_and_swap("claim", Some(version), "denied").unwrap()],
    );
    let before = serde_json::to_value(&fixture.state.plugins).unwrap();
    crate::plugin::pump(&mut fixture.state);
    assert_eq!(
        fixture.outcomes()[0].failure(),
        Some(Failure::StaleRevision)
    );
    assert_eq!(
        serde_json::to_value(&fixture.state.plugins).unwrap(),
        before
    );
    assert!(fixture.state.plugin_block_writes.is_empty());
}

#[test]
fn pending_server_owned_operation_conflicts_do_not_replace_the_original_build() {
    use mc_script::precommit::HookDecision;
    let mut fixture = StructureBuildFixture::new(true);
    fixture.submit(fixture.request.clone());
    let mut conflicting = fixture.request.operation().clone();
    let ScriptOperation::WorldStructure {
        operation: ScriptWorldStructureOperation::AdvanceStructure { work_units, .. },
    } = &mut conflicting
    else {
        unreachable!()
    };
    *work_units = 1;
    fixture.submit(ScriptOperationRequest::try_new("conflicting-request", conflicting).unwrap());
    crate::plugin::pump(&mut fixture.state);
    assert_eq!(
        fixture.outcomes()[0].failure(),
        Some(Failure::OperationConflict)
    );
    fixture
        .question()
        .answer(HookDecision::Keep, Vec::new())
        .unwrap();
    crate::plugin::pump(&mut fixture.state);
    assert_eq!(
        fixture.outcomes()[1].state(),
        ScriptOperationState::Committed
    );
    assert_eq!(fixture.state.plugin_block_writes.len(), 2);
}

#[test]
fn hook_free_server_owned_construction_retains_its_immediate_native_path() {
    let mut fixture = StructureBuildFixture::new(false);
    fixture.submit(fixture.request.clone());
    crate::plugin::pump(&mut fixture.state);
    assert_eq!(
        fixture.outcomes()[0].state(),
        ScriptOperationState::Committed
    );
    assert_eq!(fixture.state.plugin_block_writes.len(), 2);
}

#[test]
fn pending_server_owned_retry_state_is_bounded_and_overflow_fails_closed() {
    use mc_script::precommit::{HookDecision, MAX_PRECOMMIT_REQUESTS};
    let mut fixture = StructureBuildFixture::new(true);
    let before = serde_json::to_value(&fixture.state.plugins).unwrap();
    for index in 0..=MAX_PRECOMMIT_REQUESTS {
        fixture.submit(
            ScriptOperationRequest::try_new(
                format!("retry-{index}"),
                fixture.request.operation().clone(),
            )
            .unwrap(),
        );
    }
    crate::plugin::pump(&mut fixture.state);
    assert_eq!(fixture.outcomes().len(), 1);
    assert_eq!(fixture.outcomes()[0].failure(), Some(Failure::Busy));
    assert_eq!(
        serde_json::to_value(&fixture.state.plugins).unwrap(),
        before
    );
    fixture
        .question()
        .answer(HookDecision::Cancel, Vec::new())
        .unwrap();
    crate::plugin::pump(&mut fixture.state);
    assert_eq!(fixture.outcomes().len(), MAX_PRECOMMIT_REQUESTS + 1);
    assert_eq!(
        serde_json::to_value(&fixture.state.plugins).unwrap(),
        before
    );
    assert!(fixture.state.plugin_block_writes.is_empty());
}

#[test]
fn server_owned_build_rechecks_the_callers_original_storage_preconditions() {
    use mc_script::precommit::HookDecision;
    let mut fixture = StructureBuildFixture::new(true);
    fixture.state.plugins.apply_storage(
        "demo",
        &[ScriptStorageMutation::compare_and_swap("budget", None, "2").unwrap()],
    );
    let version = fixture.state.plugins.version("demo", "budget").unwrap();
    fixture.request = fixture
        .request
        .clone()
        .with_expected_plugin_storage_versions(vec![ScriptPluginStorageVersionGuard::new(
            "budget".into(),
            version,
        )])
        .unwrap();
    fixture.submit(fixture.request.clone());
    crate::plugin::pump(&mut fixture.state);
    fixture
        .question()
        .answer(HookDecision::Keep, Vec::new())
        .unwrap();
    fixture.state.plugins.apply_storage(
        "demo",
        &[ScriptStorageMutation::compare_and_swap("budget", Some(version), "1").unwrap()],
    );
    let before = serde_json::to_value(&fixture.state.plugins).unwrap();
    crate::plugin::pump(&mut fixture.state);
    assert_eq!(
        fixture.outcomes()[0].failure(),
        Some(Failure::StaleRevision)
    );
    assert_eq!(
        serde_json::to_value(&fixture.state.plugins).unwrap(),
        before
    );
    assert!(fixture.state.plugin_block_writes.is_empty());
}

#[test]
fn initial_native_build_rejection_keeps_its_queryable_exact_once_operation_receipt() {
    let mut fixture = StructureBuildFixture::new(true);
    let mut invalid = fixture.request.operation().clone();
    let ScriptOperation::WorldStructure {
        operation:
            ScriptWorldStructureOperation::AdvanceStructure {
                expected_revision, ..
            },
    } = &mut invalid
    else {
        unreachable!()
    };
    *expected_revision = 999;
    fixture.request = ScriptOperationRequest::try_new("stale-request", invalid).unwrap();
    fixture.submit(fixture.request.clone());
    crate::plugin::pump(&mut fixture.state);
    let rejected = fixture.outcomes()[0].clone();
    assert_eq!(rejected.failure(), Some(Failure::StaleRevision));
    assert_eq!(
        fixture.state.plugins.operation_receipt("demo", "advance"),
        Some(&rejected)
    );
    let status = ScriptOperationRequest::try_new(
        "status",
        ScriptOperation::Status {
            operation_id: "advance".into(),
        },
    )
    .unwrap();
    assert_eq!(
        crate::plugin::operation(&mut fixture.state, "demo", &status),
        rejected
    );
    let before = serde_json::to_value(&fixture.state.plugins).unwrap();
    assert_eq!(
        crate::plugin::operation(&mut fixture.state, "demo", &fixture.request),
        rejected
    );
    assert_eq!(
        serde_json::to_value(&fixture.state.plugins).unwrap(),
        before
    );
    assert_eq!(fixture.boundary.event_queue_depth(), 0);
    assert!(fixture.state.plugin_block_writes.is_empty());
}

fn assign_construct_work(
    fixture: &mut StructureBuildFixture,
) -> (String, crate::entities::EntitySlot) {
    let at = anchor(&fixture.state);
    let spawn = ScriptOperationRequest::try_new(
        "worker-spawn",
        ScriptOperation::Npc {
            operation: ScriptNpcOperation::Spawn {
                operation_id: "worker-spawn".into(),
                generation_id: "native-constructor".into(),
                position: ScriptPosition::try_new(
                    f64::from(at[0] + 6) + 0.5,
                    200.0,
                    f64::from(at[2]) + 0.5,
                )
                .unwrap(),
                entity_type: "minecraft:villager".into(),
            },
        },
    )
    .unwrap();
    let spawned = crate::plugin_npcs::execute(&mut fixture.state, "demo", &spawn);
    let ScriptOperationPayload::Npc { result } = spawned.payload() else {
        panic!("native worker spawn: {spawned:?}");
    };
    let ScriptNpcResult::Snapshot { npc } = &**result else {
        unreachable!()
    };
    let handle = npc.handle.clone();
    let ScriptOperation::WorldStructure {
        operation:
            ScriptWorldStructureOperation::AdvanceStructure {
                structure_id,
                stage,
                expected_revision,
                ..
            },
    } = fixture.request.operation()
    else {
        unreachable!()
    };
    let assign = ScriptOperationRequest::try_new(
        "assign-construction",
        ScriptOperation::NpcOrder {
            operation: ScriptNpcOrderOperation::AssignWork {
                operation_id: "construct".into(),
                handle: handle.clone(),
                work: ScriptNpcWorkOrder::Construct {
                    structure_id: structure_id.clone(),
                    stage: stage.clone(),
                    expected_revision: *expected_revision,
                },
                work_units: 2,
                expected_revision: 0,
            },
        },
    )
    .unwrap();
    let assigned = crate::plugin_npcs::execute(&mut fixture.state, "demo", &assign);
    assert_eq!(assigned.failure(), None, "{assigned:?}");
    let slot = crate::plugin_npcs::owned_slot(&fixture.state, "demo", &handle).unwrap();
    let controls = crate::plugin_npcs::npc_controls(&fixture.state, slot).unwrap();
    fixture.state.tick = controls.work.unwrap().due_tick.unwrap();
    (handle, slot)
}

#[test]
fn npc_construct_waits_for_the_canonical_hook_then_counts_one_real_committed_portion() {
    use mc_script::precommit::{HookActor, HookContext, HookDecision};
    let mut fixture = StructureBuildFixture::new(true);
    let (_, slot) = assign_construct_work(&mut fixture);
    let before = serde_json::to_value(&fixture.state.plugins).unwrap();
    crate::plugin_npcs::advance(&mut fixture.state);
    assert_eq!(
        serde_json::to_value(&fixture.state.plugins).unwrap(),
        before
    );
    assert!(fixture.state.plugin_block_writes.is_empty());
    let question = fixture.question();
    let HookContext::Build(context) = question.context() else {
        unreachable!()
    };
    assert_eq!(context.actor(), &HookActor::Plugin("demo".into()));
    assert_eq!(context.edits().len(), 1);
    crate::plugin_npcs::advance(&mut fixture.state);
    assert_eq!(
        serde_json::to_value(&fixture.state.plugins).unwrap(),
        before
    );
    assert_eq!(
        fixture.boundary.event_queue_depth(),
        0,
        "no duplicate question while pending"
    );
    question.answer(HookDecision::Keep, Vec::new()).unwrap();
    crate::plugin_npcs::advance(&mut fixture.state);
    let assignment = crate::plugin_npcs::npc_controls(&fixture.state, slot)
        .unwrap()
        .work
        .unwrap();
    assert_eq!(assignment.work_units_done, 1);
    assert_eq!(assignment.changes.len(), 1);
    assert_eq!(assignment.changes[0].delta, -1);
    assert_eq!(fixture.state.plugin_block_writes.len(), 1);
    let local = ledger(&fixture.state).unwrap();
    let structure = local.structures().get("saved-house").unwrap();
    assert_eq!(structure.snapshot.watermark, 1);
    assert_eq!(structure.snapshot.completed_work_units, 1);
    assert_eq!(
        inventories::load(&fixture.state, "demo", &fixture.endpoint)
            .unwrap()
            .slots[&0]
            .count,
        1
    );
    crate::plugin_npcs::advance(&mut fixture.state);
    assert_eq!(fixture.state.plugin_block_writes.len(), 1);
    assert_eq!(
        crate::plugin_npcs::npc_controls(&fixture.state, slot)
            .unwrap()
            .work
            .unwrap()
            .work_units_done,
        1
    );
}

#[test]
fn npc_hook_denial_and_stale_guards_do_not_mint_work_receipts_or_debit_custody() {
    use mc_script::precommit::{HookDecision, HookFailure, HookStorageVersionGuards};
    for denied in ["cancel", "expired", "guard", "source"] {
        let mut fixture = StructureBuildFixture::new(true);
        let (_, slot) = assign_construct_work(&mut fixture);
        fixture.state.plugins.apply_storage(
            "protector",
            &[ScriptStorageMutation::compare_and_swap("claim", None, "allowed").unwrap()],
        );
        let version = fixture.state.plugins.version("protector", "claim").unwrap();
        let structure = ledger_domain(&fixture.state);
        let inventory = inventories::load(&fixture.state, "demo", &fixture.endpoint).unwrap();
        crate::plugin_npcs::advance(&mut fixture.state);
        let question = fixture.question();
        match denied {
            "cancel" => question.answer(HookDecision::Cancel, Vec::new()).unwrap(),
            "expired" => question.fail(HookFailure::Expired).unwrap(),
            "source" => {
                fixture.host.unregister_plugin_routes("demo");
                question.answer(HookDecision::Keep, Vec::new()).unwrap();
            }
            "guard" => {
                question
                    .answer(
                        HookDecision::Keep,
                        vec![HookStorageVersionGuards::new(
                            "protector".into(),
                            vec![ScriptPluginStorageVersionGuard::new(
                                "claim".into(),
                                version,
                            )],
                        )],
                    )
                    .unwrap();
                fixture.state.plugins.apply_storage(
                    "protector",
                    &[
                        ScriptStorageMutation::compare_and_swap("claim", Some(version), "denied")
                            .unwrap(),
                    ],
                );
            }
            _ => unreachable!(),
        }
        crate::plugin_npcs::advance(&mut fixture.state);
        let work = crate::plugin_npcs::npc_controls(&fixture.state, slot)
            .unwrap()
            .work
            .unwrap();
        assert_eq!(work.work_units_done, 0, "{denied}");
        assert!(work.changes.is_empty(), "{denied}");
        assert!(work.receipts.is_empty(), "{denied}");
        assert_eq!(work.state, ScriptWorkState::Paused, "{denied}");
        assert_eq!(ledger_domain(&fixture.state), structure, "{denied}");
        assert_eq!(
            inventories::load(&fixture.state, "demo", &fixture.endpoint)
                .unwrap()
                .slots,
            inventory.slots,
            "{denied}"
        );
        assert!(fixture.state.plugin_block_writes.is_empty(), "{denied}");
    }
}

#[test]
fn canceled_npc_construction_abandons_its_pending_hook_without_spending_an_answer() {
    use mc_script::precommit::{HookAnswerError, HookDecision};
    let mut fixture = StructureBuildFixture::new(true);
    let (handle, slot) = assign_construct_work(&mut fixture);
    crate::plugin_npcs::advance(&mut fixture.state);
    let question = fixture.question();
    let controls = crate::plugin_npcs::npc_controls(&fixture.state, slot).unwrap();
    let cancel = ScriptOperationRequest::try_new(
        "cancel-construction",
        ScriptOperation::NpcOrder {
            operation: ScriptNpcOrderOperation::CancelWork {
                operation_id: "cancel-construction".into(),
                handle,
                expected_revision: controls.revision,
            },
        },
    )
    .unwrap();
    assert_eq!(
        crate::plugin_npcs::execute(&mut fixture.state, "demo", &cancel).failure(),
        None
    );
    crate::plugin::pump(&mut fixture.state);
    assert_eq!(
        question.answer(HookDecision::Keep, Vec::new()),
        Err(HookAnswerError::Abandoned)
    );
    crate::plugin_npcs::advance(&mut fixture.state);
    let work = crate::plugin_npcs::npc_controls(&fixture.state, slot)
        .unwrap()
        .work
        .unwrap();
    assert_eq!(work.state, ScriptWorkState::Cancelled);
    assert_eq!(work.work_units_done, 0);
    assert!(work.receipts.is_empty());
    assert!(fixture.state.plugin_block_writes.is_empty());
}

#[test]
fn hook_free_npc_construct_still_commits_at_its_native_work_deadline() {
    let mut fixture = StructureBuildFixture::new(false);
    let (_, slot) = assign_construct_work(&mut fixture);
    crate::plugin_npcs::advance(&mut fixture.state);
    assert_eq!(
        crate::plugin_npcs::npc_controls(&fixture.state, slot)
            .unwrap()
            .work
            .unwrap()
            .work_units_done,
        1
    );
    assert_eq!(fixture.state.plugin_block_writes.len(), 1);
}

#[test]
fn npc_construct_revalidates_its_frozen_footprint_and_material_before_images() {
    use mc_script::precommit::{HookContext, HookDecision};
    for changed in ["footprint", "materials"] {
        let mut fixture = StructureBuildFixture::new(true);
        let (_, slot) = assign_construct_work(&mut fixture);
        let structure_before = ledger_domain(&fixture.state);
        crate::plugin_npcs::advance(&mut fixture.state);
        let question = fixture.question();
        if changed == "footprint" {
            let HookContext::Build(context) = question.context() else {
                unreachable!()
            };
            let edit = context.edits()[0];
            fixture
                .state
                .world
                .set_block(edit.x, edit.y, edit.z, edit.proposed_state);
        } else {
            let ScriptInventoryEndpoint::Container { position, .. } = &fixture.endpoint else {
                unreachable!()
            };
            fixture
                .state
                .block_entities
                .get_mut(&(position.x, position.y, position.z))
                .unwrap()
                .slots[0]
                .count = 1;
        }
        let inventory_before =
            inventories::load(&fixture.state, "demo", &fixture.endpoint).unwrap();
        question.answer(HookDecision::Keep, Vec::new()).unwrap();
        crate::plugin_npcs::advance(&mut fixture.state);
        let assignment = crate::plugin_npcs::npc_controls(&fixture.state, slot)
            .unwrap()
            .work
            .unwrap();
        assert_eq!(assignment.work_units_done, 0, "{changed}");
        assert!(assignment.changes.is_empty(), "{changed}");
        assert!(assignment.receipts.is_empty(), "{changed}");
        assert_eq!(ledger_domain(&fixture.state), structure_before, "{changed}");
        assert_eq!(
            inventories::load(&fixture.state, "demo", &fixture.endpoint)
                .unwrap()
                .slots,
            inventory_before.slots,
            "{changed}"
        );
        assert!(fixture.state.plugin_block_writes.is_empty(), "{changed}");
    }
}

#[test]
fn npc_construction_shares_the_programmatic_pending_build_capacity_bound() {
    let mut fixture = StructureBuildFixture::new(true);
    let (_, slot) = assign_construct_work(&mut fixture);
    for index in 0..mc_script::precommit::MAX_PRECOMMIT_REQUESTS {
        fixture.submit(
            ScriptOperationRequest::try_new(
                format!("pending-{index}"),
                fixture.request.operation().clone(),
            )
            .unwrap(),
        );
    }
    crate::plugin::pump(&mut fixture.state);
    crate::plugin_npcs::advance(&mut fixture.state);
    let assignment = crate::plugin_npcs::npc_controls(&fixture.state, slot)
        .unwrap()
        .work
        .unwrap();
    assert_eq!(assignment.work_units_done, 0);
    assert_eq!(assignment.reason, Some(ScriptWorkPauseReason::Interrupted));
    assert!(assignment.changes.is_empty());
    assert!(assignment.receipts.is_empty());
    assert_eq!(
        fixture.boundary.event_queue_depth(),
        1,
        "only the coalesced guest question exists"
    );
    assert!(fixture.state.plugin_block_writes.is_empty());
}

#[test]
fn district_requires_committed_matching_structure_and_loses_destroyed_readiness() {
    use crate::settlements::districts::{DistrictPlan, observe, plan};
    let mut fixture = StructureBuildFixture::new(false);
    let at = anchor(&fixture.state);
    let stone = fixture
        .state
        .registry
        .blocks
        .block(&mc_data::Identifier::parse("minecraft:stone").unwrap())
        .unwrap()
        .default
        .0;
    for x in at[0]..=at[0] + 7 {
        for z in at[2]..=at[2] + 3 {
            fixture.state.world.set_block(x, at[1] - 1, z, stone);
        }
    }
    let id = fixture
        .state
        .settlements
        .create(
            &mut fixture.state.settlement_sequence,
            "structure-district".into(),
            "demo".into(),
            at,
            32,
        )
        .unwrap();
    let structure = |purpose: &str| {
        ScriptSettlementBuildingRef::new("structure".into(), "saved-house".into(), purpose.into())
    };
    let district = |buildings| DistrictPlan {
        owner: "demo".into(),
        branch: "none".into(),
        level: 0,
        buildings,
    };
    assert_eq!(
        plan(
            &mut fixture.state,
            id,
            1,
            district(vec![structure("authored:house")]),
        ),
        Err(Failure::Blocked)
    );
    fixture.submit(fixture.request.clone());
    crate::plugin::pump(&mut fixture.state);
    assert_eq!(
        fixture.outcomes()[0].state(),
        ScriptOperationState::Committed
    );
    assert_eq!(
        ledger(&fixture.state).unwrap().structures()["saved-house"]
            .snapshot
            .state,
        ScriptStructureState::Committed
    );
    assert_eq!(
        plan(
            &mut fixture.state,
            id,
            1,
            district(vec![structure("krasnokamen:farm")]),
        ),
        Err(Failure::InvalidRequest)
    );
    let chest = [at[0] + 4, at[1], at[2]];
    let bread = fixture
        .state
        .registry
        .items
        .id_of(&mc_data::Identifier::parse("minecraft:bread").unwrap())
        .unwrap();
    fixture
        .state
        .block_entities
        .get_mut(&(chest[0], chest[1], chest[2]))
        .unwrap()
        .slots[0] = mc_data::ItemStack::new(bread, 1);
    fixture.state.world.fold_overlay();
    let footprint = ScriptWorldBounds::new([at[0] + 3, at[1], at[2]], chest).unwrap();
    let (_, result) = survey(&mut fixture.state, "demo", "minecraft:overworld", footprint).unwrap();
    let ScriptWorldStructureResult::Survey { survey } = result else {
        panic!("native survey")
    };
    let mut buildings = vec![structure("authored:house")];
    // Distinct certificates referring to one physical chest cannot double food.
    for operation_id in ["store-one", "store-two"] {
        let (_, result) = execute_operation(
            &mut fixture.state,
            "demo",
            &ScriptWorldStructureOperation::RegisterWorksite {
                operation_id: operation_id.into(),
                request: Box::new(ScriptWorksiteRequest::new(
                    footprint,
                    vec![
                        ScriptWorksiteInteractionPoint::Entrance {
                            at: [at[0] + 3, at[1], at[2]],
                        },
                        ScriptWorksiteInteractionPoint::Container { at: chest },
                    ],
                    survey.survey_token.clone(),
                    survey.world_revision,
                )),
            },
        )
        .unwrap();
        let ScriptWorldStructureResult::Worksite { worksite } = result else {
            panic!("native warehouse")
        };
        buildings.push(ScriptSettlementBuildingRef::new(
            "worksite".into(),
            worksite.worksite_id,
            "krasnokamen:warehouse".into(),
        ));
    }
    let foot = [at[0] + 6, at[1], at[2] + 1];
    let head = BlockPos {
        x: foot[0] + 1,
        y: foot[1],
        z: foot[2],
    };
    let bed = mc_data::Identifier::parse("minecraft:red_bed").unwrap();
    for (position, part) in [(foot, "foot"), ([head.x, head.y, head.z], "head")] {
        let default = fixture.state.registry.blocks.block(&bed).unwrap().default;
        let mut properties = fixture
            .state
            .registry
            .blocks
            .by_id(default)
            .unwrap()
            .properties
            .clone();
        for (key, value) in &mut properties {
            match key.as_str() {
                "part" => *value = part.into(),
                "facing" => *value = "east".into(),
                _ => {}
            }
        }
        let state = fixture
            .state
            .registry
            .blocks
            .by_name_and_props(&bed, &properties)
            .unwrap();
        fixture
            .state
            .world
            .set_block(position[0], position[1], position[2], state.0);
    }
    fixture.state.world.fold_overlay();
    let kind = fixture
        .state
        .registry
        .entity_types
        .id_of(&mc_data::Identifier::parse("minecraft:villager").unwrap())
        .unwrap();
    let entity = fixture.state.spawn_mob(
        kind,
        [f64::from(at[0] + 6), f64::from(at[1]), f64::from(at[2] + 3)],
        20.0,
    );
    let slot = fixture.state.entities.slot_of(entity).unwrap();
    fixture.state.entities.row_mut(slot).villager =
        Some(Box::new(crate::villager::VillagerState {
            home: Some(head),
            home_dimension: "minecraft:overworld".into(),
            ..Default::default()
        }));
    crate::settlements::bind(&mut fixture.state, id, entity).unwrap();
    plan(&mut fixture.state, id, 1, district(buildings)).unwrap();
    let record = fixture.state.settlements.get(id).unwrap().clone();
    let ready = observe(
        &mut fixture.state,
        record.id,
        record.anchor,
        record.radius,
        record.district.as_ref(),
    )
    .unwrap();
    assert_eq!(ready.stage.as_deref(), Some("hamlet"));
    assert_eq!((ready.population, ready.housed, ready.food), (1, 1, 1));
    assert_eq!(ready.working, ["authored:house", "krasnokamen:warehouse"]);
    let air = fixture.state.registry.states.air;
    fixture
        .state
        .world
        .set_block(at[0], at[1] - 1, at[2] + 1, air);
    fixture.state.world.fold_overlay();
    let destroyed = observe(
        &mut fixture.state,
        record.id,
        record.anchor,
        record.radius,
        record.district.as_ref(),
    )
    .unwrap();
    assert!(destroyed.stage.is_none());
    assert_eq!(
        destroyed.reason.as_deref(),
        Some("Native district building unavailable: Blocked.")
    );
}

#[test]
fn stored_generic_cells_without_quantity_keep_one_item_semantics() {
    let cell: Cell = serde_json::from_value(serde_json::json!({
        "at": [1, 200, 1], "state": 1, "resource": "minecraft:stone"
    }))
    .unwrap();
    assert_eq!(cell.quantity, 1);
    let explicit: Cell = serde_json::from_value(serde_json::json!({
        "at": [1, 200, 1], "state": 1, "resource": "minecraft:stone_slab", "quantity": 2
    }))
    .unwrap();
    assert_eq!(explicit.quantity, 2);
}

#[test]
fn decoded_structure_ledger_observes_every_domain_write_without_stale_reads() {
    let mut state = state();
    stored_structure(&mut state);
    let original = state
        .plugins
        .get_domain(OWNER, ledger::META)
        .unwrap()
        .clone();
    let first = ledger(&state).unwrap();
    assert_eq!(first.revision, 1);
    reset_ledger_stats();
    assert!(Arc::ptr_eq(&first.0, &ledger(&state).unwrap().0));
    state
        .plugins
        .set_domain("other-owner", ledger::META, serde_json::json!({}));
    assert!(Arc::ptr_eq(&first.0, &ledger(&state).unwrap().0));
    assert_eq!(
        ledger_stats().decodes,
        0,
        "unrelated domains retain the exact cached image"
    );

    let mut replacement = original.clone();
    replacement["revision"] = serde_json::json!(2);
    state.plugins.set_domain(OWNER, ledger::META, replacement);
    assert_eq!(ledger(&state).unwrap().revision, 2);
    assert_eq!(
        first.revision, 1,
        "a published read snapshot stays immutable"
    );
    state.plugins.get_domain_mut(OWNER, ledger::META).unwrap()["revision"] = serde_json::json!(3);
    assert_eq!(ledger(&state).unwrap().revision, 3);
    let mut pending = ledger(&state).unwrap();
    pending.revision = 4;
    assert_eq!(
        ledger(&state).unwrap().revision,
        3,
        "unsaved mutations are not published"
    );
    save(&mut state, pending);
    assert_eq!(ledger(&state).unwrap().revision, 4);
    state.plugins.delete_domain(OWNER, ledger::META);
    assert_eq!(
        ledger(&state).err(),
        Some(Failure::RuntimeUnavailable),
        "records without the meta key are not a fresh ledger"
    );
    state.plugins.set_domain(
        OWNER,
        ledger::META,
        serde_json::json!({"revision": "invalid"}),
    );
    assert_eq!(ledger(&state).err(), Some(Failure::RuntimeUnavailable));
    state.plugins.set_domain(OWNER, ledger::META, original);
    assert_eq!(
        ledger(&state).unwrap().revision,
        1,
        "a replacement also invalidates cached errors"
    );
}

#[test]
fn decoded_structure_ledger_is_derived_from_checkpoint_and_wal_bytes() {
    let mut original = state();
    let id = stored_structure(&mut original);
    let mut discarded = Vec::new();
    crate::plugin::journal(&mut original, &mut discarded);
    let checkpoint = serde_json::to_vec(&original.plugins).unwrap();
    let keys = serde_json::to_value(&original.plugins).unwrap();
    assert_eq!(
        keys.as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect::<BTreeSet<_>>(),
        BTreeSet::from(["storage", "receipts", "domains", "revision"]),
        "decoded state and its local revision never enter persisted plugin bytes"
    );
    assert!(ledger(&original).unwrap().structures().contains_key(&id));
    assert_eq!(serde_json::to_vec(&original.plugins).unwrap(), checkpoint);
    original
        .plugins
        .get_domain_mut(OWNER, ledger::META)
        .unwrap()["revision"] = serde_json::json!(2);
    let mut entries = Vec::new();
    crate::plugin::journal(&mut original, &mut entries);
    assert!(matches!(
        entries.as_slice(),
        [crate::journal::JournalEntry::Plugins { .. }]
    ));
    let wal = serde_json::to_vec(&entries).unwrap();
    let directory = tempfile::tempdir().unwrap();
    std::fs::write(
        directory.path().join("plugins-checkpoint.json"),
        &checkpoint,
    )
    .unwrap();
    std::fs::write(directory.path().join("plugins-wal.json"), &wal).unwrap();
    let mut restored = state();
    restored.plugins = serde_json::from_slice(
        &std::fs::read(directory.path().join("plugins-checkpoint.json")).unwrap(),
    )
    .unwrap();
    reset_ledger_stats();
    assert_eq!(ledger(&restored).unwrap().revision, 1);
    assert_eq!(
        ledger_stats().decodes,
        1,
        "checkpoint recovery starts from persisted JSON"
    );
    let recovered_entries: Vec<crate::journal::JournalEntry> =
        serde_json::from_slice(&std::fs::read(directory.path().join("plugins-wal.json")).unwrap())
            .unwrap();
    let replay = crate::journal::Replay {
        plugins: restored.plugins,
        ..Default::default()
    };
    let replay = crate::journal::replay_batches(replay, &[(1, 1, recovered_entries)]);
    restored.plugins = replay.plugins;
    assert_eq!(ledger(&restored).unwrap().revision, 2);
    assert_eq!(
        ledger_stats().decodes,
        2,
        "WAL replay invalidates the warmed checkpoint image"
    );
    assert_eq!(
        serde_json::to_vec(&restored.plugins).unwrap(),
        serde_json::to_vec(&original.plugins).unwrap(),
        "the recovered authoritative bytes are unchanged by decoding"
    );
}

#[test]
fn cached_building_projection_keeps_duplicate_refusal_without_copying_the_ledger() {
    let mut state = state();
    let id = stored_structure(&mut state);
    let mut local = ledger(&state).unwrap();
    local.structure_mut(&id).unwrap().snapshot.state = ScriptStructureState::Committed;
    save(&mut state, local);
    reset_ledger_stats();
    assert_eq!(
        building_facts(
            &state,
            "demo",
            [(id.as_str(), false), (id.as_str(), false)].into_iter()
        )
        .err(),
        Some(Failure::NotFound),
    );
    assert_eq!(
        ledger_stats().copies,
        0,
        "read projections do not clone every stored cell"
    );
}

#[test]
fn exclusive_ledger_writer_reuses_decoded_allocation_and_publishes_exact_bytes() {
    let mut state = state();
    stored_structure(&mut state);
    let record = ledger_domain(&state)[&ledger::structure_key("saved-house")].clone();
    reset_ledger_stats();
    let mut local = ledger_mut(&mut state).unwrap();
    local.revision = 2;
    save(&mut state, local);
    assert_eq!(ledger(&state).unwrap().revision, 2);
    assert_eq!(ledger_stats().copies, 0);
    assert_eq!(ledger_stats().decodes, 0);
    assert_eq!(
        state.plugins.get_domain(OWNER, ledger::META).unwrap(),
        &serde_json::json!({"schema": 2, "revision": 2})
    );
    assert_eq!(
        ledger_domain(&state)[&ledger::structure_key("saved-house")],
        record
    );
}

#[test]
fn active_structure_recovery_is_a_cached_read_not_a_ledger_mutation() {
    let mut state = state();
    let handle = stored_structure(&mut state);
    let settlement = crate::settlements::SettlementId(7);
    let mut local = ledger_mut(&mut state).unwrap();
    let record = local.structure_mut(&handle).unwrap();
    record.owner = settlement_builds::owner(settlement);
    record.settlement = Some(settlement);
    record.snapshot.state = ScriptStructureState::Running;
    save(&mut state, local);
    let mut initial = Vec::new();
    crate::plugin::journal(&mut state, &mut initial);
    let before = serde_json::to_vec(&state.plugins).unwrap();
    reset_ledger_stats();
    for _ in 0..4 {
        assert!(!settlement_builds::recover(&mut state, settlement, &handle).unwrap());
    }
    assert_eq!(ledger_stats().decodes, 0);
    assert_eq!(ledger_stats().copies, 0);
    assert_eq!(serde_json::to_vec(&state.plugins).unwrap(), before);
    let mut entries = Vec::new();
    crate::plugin::journal(&mut state, &mut entries);
    assert!(
        entries.is_empty(),
        "read-only recovery adds no WAL post-image"
    );
}

#[test]
fn persisted_expedition_claim_refuses_plugin_prepare_without_reserving_or_charging() {
    use crate::settlements::construction::FoundingExpedition;
    use crate::settlements::households::{Household, HouseholdOrigin};
    let mut state = state();
    let at = anchor(&state);
    let parent = state
        .settlements
        .create(
            &mut state.settlement_sequence,
            "parent".into(),
            "owner".into(),
            [at[0] - 100, at[1] + 1, at[2]],
            48,
        )
        .unwrap();
    let family = format!("{}-1", parent.0);
    let record = state.settlements.get_mut(parent).unwrap();
    record.household_sequence = 1;
    record.households.insert(
        family.clone(),
        Household {
            id: family.clone(),
            revision: 1,
            origin: HouseholdOrigin::Migration,
            home: None,
            needs: None,
            policy: None,
        },
    );
    record.founding = Some(FoundingExpedition {
        destination: at,
        household: family,
    });
    // Decode the actual serialized native record, not an ephemeral test flag.
    let encoded = serde_json::to_vec(record).unwrap();
    let restored: crate::settlements::SettlementRecord = serde_json::from_slice(&encoded).unwrap();
    crate::settlements::validate_record(&restored).unwrap();
    *state.settlements.get_mut(parent).unwrap() = restored;
    let (boundary, _host) = script_boundary_pair(
        std::num::NonZeroUsize::new(16).unwrap(),
        std::num::NonZeroUsize::new(16).unwrap(),
    );
    let mut runtime = crate::plugin::PluginRuntime::with_test_boundary(boundary);
    runtime.set_test_catalogs(BTreeMap::from([(
        "demo".into(),
        BlueprintCatalog::from_files(
            &state.registry.blocks,
            "authored",
            &[("house.toml".into(), authored("authored:house"))],
        )
        .unwrap(),
    )]));
    state.plugin_runtime = Some(runtime);
    let bounds = ScriptWorldBounds::new(at, [at[0] + 1, at[1] + 1, at[2] + 2]).unwrap();
    let (_, result) = survey(&mut state, "demo", "minecraft:overworld", bounds).unwrap();
    let ScriptWorldStructureResult::Survey { survey } = result else {
        panic!("survey")
    };
    let before = serde_json::to_value(&state.plugins).unwrap();
    let operation = ScriptWorldStructureOperation::PrepareStructure {
        operation_id: "outpost-interference".into(),
        dimension: "minecraft:overworld".into(),
        blueprint_id: "authored:house".into(),
        anchor: at,
        rotation: 0,
        survey_token: survey.survey_token,
        expected_world_revision: survey.world_revision,
        expected_blueprint_hash: None,
    };
    assert_eq!(
        execute_operation(&mut state, "demo", &operation).err(),
        Some(Failure::Blocked)
    );
    assert_eq!(serde_json::to_value(&state.plugins).unwrap(), before);
    assert!(ledger(&state).unwrap().structures().is_empty());
    // Removing only the durable claim restores the exact same admitted path.
    state.settlements.get_mut(parent).unwrap().founding = None;
    assert!(execute_operation(&mut state, "demo", &operation).is_ok());
}

#[path = "plugin_structures/ledger_tests.rs"]
mod ledger_split;

/// The liquid proof is a required ledger key that may be null: a record saved
/// before the key existed (or hand-edited to drop it) refuses to load rather
/// than reading as a dry plan. There is no old-save compatibility: the ledger
/// breaks once, in the single reset (LedgerSplit).
#[test]
fn a_structure_record_without_the_liquid_key_refuses_to_load() {
    let mut state = state();
    stored_structure(&mut state);
    let ledger = ledger(&state).expect("ledger");
    let record = ledger
        .structures()
        .get("saved-house")
        .expect("saved structure");
    let mut value = serde_json::to_value(record).expect("record json");
    assert!(
        value.get("liquid").is_some_and(serde_json::Value::is_null),
        "a dry plan stores a null liquid proof"
    );
    assert!(
        serde_json::from_value::<Structure>(value.clone()).is_ok(),
        "a null liquid proof loads"
    );
    value.as_object_mut().expect("object").remove("liquid");
    let missing = serde_json::from_value::<Structure>(value);
    assert!(
        missing.is_err(),
        "a record without the liquid key refuses to load"
    );
}
