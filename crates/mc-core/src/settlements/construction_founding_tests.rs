use super::*;
use crate::journal::{JournalEntry, JournalWriter, Replay};
use crate::settlements::allocator::tests::villager;
use crate::settlements::construction::tests::{complete, fixture, fund, open_plan};
use crate::settlements::{households, persistence};
use crate::{CoreConfig, dimensions::Dimension};

#[path = "construction_founding_access_tests.rs"]
mod access_tests;

#[path = "construction_founding_split_tests.rs"]
pub(super) mod split_tests;

pub(super) fn flat_site(state: &mut TickState, expedition: &FoundingExpedition) {
    let bounds = expedition.bounds();
    let wanted = ((bounds.min[0] - 2).div_euclid(16)..=(bounds.max[0] + 2).div_euclid(16))
        .flat_map(|x| {
            ((bounds.min[2] - 2).div_euclid(16)..=(bounds.max[2] + 2).div_euclid(16))
                .map(move |z| (crate::boundary::ChunkPos { x, z }, 0))
        })
        .collect();
    state.world.ensure_blocking(&wanted);
    for x in bounds.min[0] - 2..=bounds.max[0] + 2 {
        for z in bounds.min[2] - 2..=bounds.max[2] + 2 {
            state
                .world
                .set_block(x, bounds.min[1], z, state.registry.states.stone);
            for y in bounds.min[1] + 1..=bounds.max[1] + 3 {
                state.world.set_block(x, y, z, state.registry.states.air);
            }
        }
    }
    state.world.fold_overlay();
}

pub(super) fn prepared(stages: usize) -> (TickState, SettlementId, FoundingExpedition) {
    prepared_at(stages, [96, 200, 0])
}

fn prepared_at(
    stages: usize,
    destination: [i32; 3],
) -> (TickState, SettlementId, FoundingExpedition) {
    let (mut state, parent, builder) = fixture();
    // Establish culture through actual paid construction, not a test flag.
    super::super::tests::start(&mut state, parent, "spanish_plaza", 1, None);
    fund(&mut state, "spanish_plaza", 1);
    complete(&mut state, parent, builder);
    let mut migrants = Vec::new();
    for index in 0..23 {
        let slot = villager(&mut state, [2.5, 201.0, 2.5]);
        let entity = state.entities.body(slot).id;
        crate::settlements::bind(&mut state, parent, entity).unwrap();
        state.entities.row_mut(slot).controls.no_ai = true;
        state
            .entities
            .row_mut(slot)
            .villager
            .as_mut()
            .unwrap()
            .food_level = 12;
        if index < 3 {
            migrants.push(entity);
            let diamond = state
                .registry
                .items
                .id_of(&mc_data::Identifier::parse("minecraft:diamond").unwrap())
                .unwrap();
            state
                .entities
                .row_mut(slot)
                .villager
                .as_mut()
                .unwrap()
                .inventory[7] = Some(
                mc_data::ItemStack::new(diamond, index + 1)
                    .with_custom_name(format!("Founding heirloom {index}")),
            );
        }
    }
    let family = households::form(
        &mut state,
        parent,
        &migrants,
        households::HouseholdOrigin::Migration,
    )
    .unwrap();
    let expedition = FoundingExpedition {
        destination,
        household: family,
    };
    flat_site(&mut state, &expedition);
    state.settlements.get_mut(parent).unwrap().founding = Some(expedition.clone());
    for (name, origin) in expedition.sites().into_iter().take(stages) {
        assert!(begin(
            &mut state,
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
            },
            "oak",
            0
        ));
        fund(&mut state, name, 1);
        // Each completed outpost releases its worker. Model the next native
        // allocation, as fixture() does for the initial paid project.
        let villager = state.entities.row_mut(builder).villager.as_mut().unwrap();
        villager.data.profession = Profession::Builder;
        villager.activity = mc_villager::Activity::Work;
        complete(&mut state, parent, builder);
    }
    state.entities.row_mut(builder).controls.no_ai = true;
    (state, parent, expedition)
}

pub(super) fn members(state: &TickState) -> serde_json::Value {
    let mut rows: Vec<_> = state.entities.slots().filter_map(|slot| {
        let row = state.entities.row(slot);
        let v = row.villager.as_ref()?;
        let settlement = v.settlement?;
        Some(serde_json::json!({"uuid": row.uuid.to_string(), "id": state.entities.body(slot).id.0,
            "settlement": settlement.0, "household": v.household, "inventory": v.inventory,
            "home": v.home, "job_site": v.job_site}))
    }).collect();
    rows.sort_by(|a, b| a["uuid"].as_str().cmp(&b["uuid"].as_str()));
    serde_json::json!(rows)
}

pub(super) fn civil_image(state: &TickState) -> serde_json::Value {
    serde_json::json!({"records": state.settlements.records().collect::<Vec<_>>(),
        "sequence": state.settlement_sequence, "members": members(state), "plugins": state.plugins})
}

fn assert_member_index(state: &TickState) {
    for record in state.settlements.records() {
        let native: std::collections::BTreeSet<_> = state
            .entities
            .slots()
            .filter_map(|slot| {
                let body = state.entities.body(slot);
                (body.alive
                    && state
                        .entities
                        .row(slot)
                        .villager
                        .as_ref()
                        .is_some_and(|v| v.settlement == Some(record.id)))
                .then_some(body.id)
            })
            .collect();
        assert_eq!(
            state
                .settlements
                .member_ids(record.id)
                .collect::<std::collections::BTreeSet<_>>(),
            native
        );
        assert_eq!(state.settlements.member_count(record.id), native.len());
    }
}
#[test]
fn an_outpost_builder_outside_the_civil_radius_still_places_paid_cells() {
    let (mut state, parent, _) = prepared_at(0, [200, 200, 0]);
    // The shared fixture creates the original builder before the migrants.
    let builder = state.entities.slots().next().unwrap();
    state.entities.row_mut(builder).controls.no_ai = false;
    let v = state.entities.row_mut(builder).villager.as_mut().unwrap();
    v.data.profession = Profession::Builder;
    v.activity = mc_villager::Activity::Work;
    fund(&mut state, "spanish_house", 1);
    assert!(plan(&mut state, parent));
    let project = state
        .settlements
        .get(parent)
        .unwrap()
        .projects
        .first()
        .cloned()
        .unwrap();
    let (item, _) = executor::next_material(&state, parent, &project.structure)
        .unwrap()
        .unwrap();
    let uuid = state.entities.row(builder).uuid;
    // The executor only hauls for the project's bound builder (P2-5).
    if let Some(record) = state.settlements.get_mut(parent) {
        super::super::bind_builder(record, &project.structure, Some((uuid, None)));
    }
    executor::fetch(
        &mut state,
        uuid,
        &project.structure,
        executor::Pickup::bank([1, 201, 1]),
        item,
    )
    .unwrap();
    state
        .world
        .ensure_blocking(&rustc_hash::FxHashMap::from_iter([(
            crate::boundary::ChunkPos { x: 11, z: 0 },
            0,
        )]));
    for x in 188..=189 {
        state
            .world
            .set_block(x, 200, 2, state.registry.states.stone);
        for y in 201..=203 {
            state.world.set_block(x, y, 2, state.registry.states.air);
        }
    }
    state.world.fold_overlay();
    let position = [188.85, 201.0, 2.5];
    state.entities.set_pos(builder, position);
    assert!(
        !state
            .settlements
            .get(parent)
            .unwrap()
            .contains([188, 201, 2])
    );
    let next = executor::next_cell(&state, parent, &project.structure)
        .unwrap()
        .unwrap();
    assert_eq!(
        crate::villager::building::wait_reason(&state, builder, &project, next),
        "placement_not_advancing"
    );
    assert_eq!(
        executor::status(&state, parent, &project.structure)
            .unwrap()
            .completed_work_units,
        0
    );
    // A real construction admission, not a direct executor call or navigation aid.
    state.tick = 4;
    super::super::tick(&mut state);
    let status = executor::status(&state, parent, &project.structure).unwrap();
    assert_eq!(
        status.completed_work_units, 1,
        "civil bounds cannot hide an in-reach member builder"
    );
    assert!(
        !status.consumed.is_empty(),
        "the placed cell was paid from native carry"
    );
    assert_eq!(state.entities.pos(builder), position);
}

#[test]
fn admission_requires_fed_household_and_loaded_buildable_outpost() {
    let (mut state, parent, mut expedition) = prepared(0);
    let migrants = households::members(&state, parent, &expedition.household);
    {
        let record = state.settlements.get_mut(parent).unwrap();
        record.founding = None;
    }
    // Binding the population expands the native radius to 96. Prepare the
    // actual outside-radius candidate, not the old 48-radius fixture's lot.
    let record = state.settlements.get(parent).unwrap();
    expedition.destination = [
        record.anchor[0] + i32::try_from(record.radius).unwrap() + 40,
        200,
        record.anchor[2],
    ];
    flat_site(&mut state, &expedition);
    for entity in &migrants {
        let slot = state.entities.slot_of(*entity).unwrap();
        let villager = state.entities.row_mut(slot).villager.as_mut().unwrap();
        villager.food_level = 0;
        villager.inventory.fill(None);
    }
    admit(&mut state, parent);
    assert!(state.settlements.get(parent).unwrap().founding.is_none());
    for entity in migrants {
        let slot = state.entities.slot_of(entity).unwrap();
        state
            .entities
            .row_mut(slot)
            .villager
            .as_mut()
            .unwrap()
            .food_level = 12;
    }
    assert_eq!(state.settlements.member_count(parent), FOUNDING_POPULATION);
    assert!(household_ready(&state, parent, &expedition.household, true));
    admit(&mut state, parent);
    let admitted = state
        .settlements
        .get(parent)
        .unwrap()
        .founding
        .as_ref()
        .unwrap();
    assert_eq!(admitted.destination, expedition.destination);
    assert_eq!(admitted.household, expedition.household);
    validate_claims(&state).unwrap();
}

#[test]
fn founding_surveys_neighbouring_lots_after_all_four_compass_sites_refuse() {
    let (mut state, parent, mut expedition) = prepared(0);
    let record = state.settlements.get(parent).unwrap();
    let anchor = record.anchor;
    let distance = i32::try_from(record.radius).unwrap() + 40;
    let obsidian = crate::settlements::allocator::tests::block(&state, "minecraft:obsidian", &[]);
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
    // A legal site just eight blocks beside the first compass point. This is
    // ordinary loaded ground, not a relaxed terrain/protection admission.
    expedition.destination = [anchor[0] + distance, 200, anchor[2] + 8];
    flat_site(&mut state, &expedition);
    for &[x, y, z] in &protected {
        state.world.set_block(x, y, z, obsidian);
    }
    state.world.fold_overlay();
    state.settlements.get_mut(parent).unwrap().founding = None;
    // The four fixed compass faces refuse; each refusal advances the survey.
    for face in 0..4 {
        admit(&mut state, parent);
        assert!(
            state.settlements.get(parent).unwrap().founding.is_none(),
            "compass face {face} is blocked"
        );
    }
    admit(&mut state, parent);
    assert_eq!(
        state.settlements.get(parent).unwrap().founding.as_ref(),
        Some(&expedition)
    );
    for [x, y, z] in protected {
        assert_eq!(state.world.physics_block_at(x, y, z), Some(obsidian));
    }
    validate_claims(&state).unwrap();
}

#[test]
fn forested_outpost_uses_its_own_access_and_conserves_felled_logs() {
    let (mut state, parent, expedition) = prepared_at(0, [160, 200, 0]);
    let root = [
        expedition.destination[0] + 2,
        201,
        expedition.destination[2] + 12,
    ];
    let bounds = expedition.bounds();
    crate::settlements::forestry::tests::grown_world(&mut state, vec![root], "birch");
    let wanted = (bounds.min[0].div_euclid(16)..=bounds.max[0].div_euclid(16))
        .flat_map(|x| {
            (bounds.min[2].div_euclid(16)..=bounds.max[2].div_euclid(16))
                .map(move |z| (crate::boundary::ChunkPos { x, z }, 0))
        })
        .collect();
    state.world.ensure_blocking(&wanted);
    for x in bounds.min[0].div_euclid(16)..=bounds.max[0].div_euclid(16) {
        for z in bounds.min[2].div_euclid(16)..=bounds.max[2].div_euclid(16) {
            crate::settlements::forestry::tests::warm(&state, [x * 16, 200, z * 16]);
        }
    }
    let project = Project {
        settlement: parent,
        blueprint: "spanish_house".into(),
        level: 1,
        origin: [
            expedition.destination[0],
            200,
            expedition.destination[2] + 10,
        ],
        rotation: 0,
        building: None,
        structure: String::new(),
        ordered: false,
        builder: None,
        order_seq: None,
    };
    let record = state.settlements.get(parent).unwrap();
    let radius = record.radius;
    assert!(
        layout::Network::for_construction(&state, record)
            .construction_access(&project)
            .is_none()
    );
    let before = chest(&state);
    let original = state
        .world
        .physics_block_at(root[0], root[1], root[2])
        .unwrap();
    let planned = planned_cells(&state, &project, "oak", &mut Default::default());
    assert!(
        planned.is_ok(),
        "the outpost lot plans on its own apron route"
    );
    let (_, plan) = planned.unwrap();
    assert!(
        plan.iter()
            .any(|cell| cell.at == root && cell.state == state.registry.states.air)
    );
    assert_eq!(
        state.world.physics_block_at(root[0], root[1], root[2]),
        Some(original)
    );
    assert!(
        plan.iter().all(|cell| {
            let at = cell.at;
            [0, 2]
                .into_iter()
                .all(|axis| (bounds.min[axis]..=bounds.max[axis]).contains(&at[axis]))
                && (bounds.min[1]..=bounds.max[1]).contains(&at[1])
        }),
        "the outpost's own work stays inside its reserved volume"
    );
    // The world is walkable beyond the claim, but a water barrier across the
    // claim must refuse access rather than silently route around its boundary.
    let water = crate::settlements::allocator::tests::block(&state, "minecraft:water", &[]);
    let barrier = expedition.destination[0] + 12;
    for z in bounds.min[2]..=bounds.max[2] {
        state.world.set_block(barrier, 201, z, water);
    }
    assert!(
        planned_cells(&state, &project, "oak", &mut Default::default()).is_err(),
        "outpost preparation retains the loaded dry-ground and claim boundary fences"
    );
    for z in bounds.min[2]..=bounds.max[2] {
        state
            .world
            .set_block(barrier, 201, z, state.registry.states.air);
    }
    assert_eq!(
        chest(&state),
        before,
        "planning has no custody side effects"
    );
    let foreign = crate::settlements::allocator::tests::block(&state, "minecraft:oak_log", &[]);
    state.world.set_block(root[0], root[1], root[2], foreign);
    assert!(
        planned_cells(&state, &project, "oak", &mut Default::default()).is_err(),
        "an outpost is not parent territory: foreign logs retain their provenance fence"
    );
    state.world.set_block(root[0], root[1], root[2], original);
    state.world.fold_overlay();
    fund(&mut state, "spanish_house", 1);
    let builder = state
        .entities
        .slots()
        .find(|slot| {
            state
                .entities
                .row(*slot)
                .villager
                .as_ref()
                .is_some_and(|v| v.data.profession == Profession::Builder)
        })
        .unwrap();
    assert!(begin(&mut state, project, "oak", 0));
    let birch = state
        .registry
        .items
        .id_of(&mc_data::Identifier::parse("minecraft:birch_log").unwrap())
        .unwrap();
    let count = |state: &TickState| {
        chest(state)
            .iter()
            .filter(|s| s.item_id == birch)
            .map(|s| s.count)
            .sum::<i32>()
    };
    let old = count(&state);
    for _ in 0..256 {
        let handle = projects(state.settlements.get(parent).unwrap())
            .next()
            .unwrap()
            .structure
            .clone();
        if executor::next_material(&state, parent, &handle)
            .unwrap()
            .is_some()
        {
            break;
        }
        crate::settlements::construction::tests::attempt(&mut state, parent, builder);
    }
    assert_eq!(
        count(&state) - old,
        4,
        "all four natural trunk logs enter ordinary physical storage"
    );
    assert_eq!(state.settlements.get(parent).unwrap().radius, radius);
}

#[test]
fn old_checkpoint_and_wal_rows_default_founding_to_none() {
    use mc_world::native::NativeCheckpoint;
    let (mut state, parent, _) = fixture();
    state.tick = 1;
    let directory = tempfile::tempdir().unwrap();
    let config = CoreConfig::new(directory.path().to_path_buf(), 42);
    checkpoint(&mut state, &config);
    let store = crate::native_checkpoint::tests::fixture_store(&config).unwrap();
    let mut image = store.read_checkpoint().unwrap();
    let key = persistence::row_key(parent);
    let mut row: serde_json::Value = serde_json::from_slice(&image.globals[&key].payload).unwrap();
    row["value"].as_object_mut().unwrap().remove("founding");
    image.globals.insert(
        key,
        crate::native_checkpoint::record(image.tick, serde_json::to_vec(&row).unwrap()),
    );
    let manifest = serde_json::from_slice(&image.globals["checkpoint"].payload).unwrap();
    crate::native_checkpoint::refresh_metadata(&mut image.globals, &manifest).unwrap();
    store
        .commit_checkpoint(
            NativeCheckpoint {
                tick: image.tick,
                previous_tick: image.tick,
                chunks: &[],
                entities: &image.entities,
                players: &image.players,
                globals: &image.globals,
            },
            &state.registry.blocks,
            &state.registry.items,
        )
        .unwrap();
    drop(store);
    let restored = crate::core::recover_dimension_state(&config, Dimension::Overworld).unwrap();
    assert!(restored.settlements.get(parent).unwrap().founding.is_none());
    assert_eq!(members(&restored), members(&state));
    assert_member_index(&restored);

    let tick = image.tick + 1;
    let mut record = state.settlements.get(parent).unwrap().clone();
    record.name = "legacy_wal_town".into();
    record.revision += 1;
    let entry = JournalEntry::Settlement {
        image: Box::new(crate::settlements::RecordImage {
            id: parent,
            value: Some(record),
        }),
        high_water: parent.0,
        tick,
    };
    let mut writer = JournalWriter::open_test(directory.path(), 1).unwrap();
    writer
        .append(tick, tick, std::slice::from_ref(&entry))
        .unwrap();
    writer.flush().unwrap();
    drop(writer);
    let mut old: serde_json::Value = serde_json::to_value(entry).unwrap();
    old["Settlement"]["image"]["value"]
        .as_object_mut()
        .unwrap()
        .remove("founding");
    let mut payload = serde_json::to_vec(&old).unwrap();
    payload.push(b'\n');
    // Retain the production writer's version/tick framing; replace only this
    // isolated fixture's legacy JSON payload and its length/CRC.
    let path = directory
        .path()
        .join("journal")
        .join(format!("batch-{tick:020}-{tick:020}.bin"));
    let mut frame = std::fs::read(&path).unwrap();
    let header = crate::journal::HEADER_LEN;
    frame.truncate(header);
    frame[header - 8..header - 4]
        .copy_from_slice(&u32::try_from(payload.len()).unwrap().to_le_bytes());
    frame[header - 4..header].copy_from_slice(&crc32fast::hash(&payload).to_le_bytes());
    frame.extend_from_slice(&payload);
    std::fs::write(path, frame).unwrap();
    let restored = crate::core::recover_dimension_state(&config, Dimension::Overworld).unwrap();
    let record = restored.settlements.get(parent).unwrap();
    assert!(record.founding.is_none());
    assert_eq!(
        record.name, "legacy_wal_town",
        "production recovery consumed the old WAL row"
    );
    assert_eq!(members(&restored), members(&state));
    assert_member_index(&restored);
}

#[test]
fn paid_outpost_handover_preserves_bodies_items_and_inherits_committed_style() {
    let (mut state, parent, expedition) = prepared(4);
    assert_eq!(state.settlements.records().count(), 1);
    assert_eq!(
        state.settlements.get(parent).unwrap().buildings.len(),
        1,
        "outpost beds are not allocated to the parent"
    );
    let migrant_ids = households::members(&state, parent, &expedition.household);
    let before: Vec<_> = migrant_ids
        .iter()
        .map(|id| {
            let slot = state.entities.slot_of(*id).unwrap();
            (
                state.entities.row(slot).uuid,
                state.entities.pos(slot),
                state
                    .entities
                    .row(slot)
                    .villager
                    .as_ref()
                    .unwrap()
                    .inventory
                    .clone(),
            )
        })
        .collect();
    let population = state.entities.slots().count();
    assert!(finish(&mut state, parent, &expedition));
    let child = state.settlements.find("colony_2").unwrap().id;
    assert_eq!(
        state.entities.slots().count(),
        population,
        "no replacement bodies"
    );
    assert!(state.settlements.get(parent).unwrap().founding.is_none());
    assert_eq!(state.settlements.member_count(parent), 21);
    assert_eq!(state.settlements.member_count(child), 3);
    let town = state.settlements.get(child).unwrap();
    assert_eq!(town.owner, state.settlements.get(parent).unwrap().owner);
    assert_eq!(town.buildings.len(), 4);
    assert_eq!(
        catalog(&state, town)
            .find(|blueprint| blueprint.kind == BuildingKind::House)
            .unwrap()
            .id,
        "spanish_house"
    );
    for (name, origin) in expedition.sites() {
        assert!(!executor::built_at(&state, parent, name, origin));
        assert!(executor::built_at(&state, child, name, origin));
    }
    for building in town.buildings.values() {
        assert_eq!(building.id.0 >> 32, child.0);
        assert_eq!(building.settlement, child);
        assert!(placement(&state, child, building).is_some());
    }
    for (id, (uuid, position, inventory)) in migrant_ids.iter().zip(before) {
        let slot = state.entities.slot_of(*id).unwrap();
        let row = state.entities.row(slot);
        assert_eq!(row.uuid, uuid);
        assert_eq!(
            state.entities.pos(slot),
            position,
            "no teleport on founding"
        );
        assert_eq!(row.villager.as_ref().unwrap().inventory, inventory);
        assert_eq!(row.villager.as_ref().unwrap().settlement, Some(child));
        assert_eq!(
            row.villager.as_ref().unwrap().household.as_deref(),
            Some(expedition.household.as_str())
        );
    }
    crate::plugin_structures::validate(&state).unwrap();
    persistence::finish_recovery(&mut state).unwrap();
}

#[test]
fn automatic_settlement_name_collision_preserves_paid_outpost_handover() {
    let (mut state, parent, expedition) = prepared(4);
    let owner = "another-owner";
    let anchor = [-256, 201, 0];
    let occupied = state
        .settlements
        .create(
            &mut state.settlement_sequence,
            "colony_3".into(),
            owner.into(),
            anchor,
            48,
        )
        .unwrap();
    let slot = villager(&mut state, [-255.5, 201.0, 0.5]);
    let resident = state.entities.body(slot).id;
    crate::settlements::bind(&mut state, occupied, resident).unwrap();
    let emerald = state
        .registry
        .items
        .id_of(&mc_data::Identifier::parse("minecraft:emerald").unwrap())
        .unwrap();
    let heirloom = mc_data::ItemStack::new(emerald, 7).with_custom_name("Old town stock");
    state
        .entities
        .row_mut(slot)
        .villager
        .as_mut()
        .unwrap()
        .inventory[0] = Some(heirloom);

    let migrants = households::members(&state, parent, &expedition.household);
    let mut expected_members = members(&state);
    let bank = chest(&state);
    let parent_owner = state
        .settlements
        .get(parent)
        .unwrap()
        .owner
        .clone()
        .unwrap();
    let original = state.settlements.get(occupied).unwrap().clone();
    let [x, y, z] = expedition.destination;
    let foundation = state.world.physics_block_at(x, y, z).unwrap();
    state.world.set_block(x, y, z, state.registry.states.air);
    let before = civil_image(&state);
    state.settlements.take_images();
    plan(&mut state, parent);
    assert_eq!(
        civil_image(&state),
        before,
        "refused handover must be atomic"
    );
    assert!(state.settlements.take_images().is_empty());
    assert_eq!(chest(&state), bank);

    state.world.set_block(x, y, z, foundation);
    plan(&mut state, parent);
    let child = state
        .settlements
        .find("colony_4")
        .expect("a valid paid outpost founds even if the default name is taken")
        .id;
    assert_eq!(child, SettlementId(4));
    assert_eq!(state.settlement_sequence, child.0);
    assert_eq!(state.settlements.get(occupied), Some(&original));
    assert_eq!(state.settlements.find("colony_3").unwrap().id, occupied);
    assert!(state.settlements.get(parent).unwrap().founding.is_none());
    for (name, origin) in expedition.sites() {
        assert!(!executor::built_at(&state, parent, name, origin));
        assert!(executor::built_at(&state, child, name, origin));
    }
    for row in expected_members.as_array_mut().unwrap() {
        if migrants
            .iter()
            .any(|id| row["id"].as_i64() == Some(i64::from(id.0)))
        {
            row["settlement"] = serde_json::json!(child.0);
            row["home"] = serde_json::Value::Null;
            row["job_site"] = serde_json::Value::Null;
        }
    }
    assert_eq!(members(&state), expected_members);
    assert_eq!(chest(&state), bank);
    assert_member_index(&state);
    let founded = civil_image(&state);
    plan(&mut state, parent);
    assert_eq!(
        civil_image(&state),
        founded,
        "re-entry cannot repeat the handover"
    );

    let directory = tempfile::tempdir().unwrap();
    let config = CoreConfig::new(directory.path().to_path_buf(), 42);
    state.tick += 1;
    checkpoint(&mut state, &config);
    let restored = crate::core::recover_dimension_state(&config, Dimension::Overworld).unwrap();
    assert_eq!(civil_image(&restored), founded);
    let daughter = restored.settlements.find("colony_4").unwrap();
    assert_eq!(daughter.id, child);
    assert_eq!(daughter.owner.as_ref(), Some(&parent_owner));
    assert_member_index(&restored);
}

#[test]
fn incomplete_or_broken_outpost_cannot_partially_publish_a_daughter() {
    let (mut state, parent, expedition) = prepared(3);
    let before = civil_image(&state);
    assert!(!finish(&mut state, parent, &expedition));
    assert_eq!(civil_image(&state), before);
    let (mut state, parent, expedition) = prepared(4);
    state.world.set_block(96, 200, 0, state.registry.states.air);
    let before = civil_image(&state);
    assert!(!finish(&mut state, parent, &expedition));
    assert_eq!(civil_image(&state), before);
}

fn queue_unfunded_order(state: &mut TickState, parent: SettlementId, blueprint: &str) {
    state
        .block_entities
        .get_mut(&(1, 201, 1))
        .unwrap()
        .slots
        .fill(mc_data::ItemStack::EMPTY);
    super::super::request_build(state, parent, blueprint).unwrap();
    assert!(!state.settlements.get(parent).unwrap().orders.is_empty());
    assert!(state.settlements.get(parent).unwrap().projects.is_empty());
}

#[test]
fn pending_order_does_not_block_completed_founding_handover() {
    let (mut state, parent, expedition) = prepared(4);
    queue_unfunded_order(&mut state, parent, "house");
    super::super::plan(&mut state, parent);
    let child = state
        .settlements
        .find("colony_2")
        .expect("completed expedition publishes its daughter")
        .id;
    let record = state.settlements.get(parent).unwrap();
    assert!(record.founding.is_none());
    assert!(record.projects.is_empty());
    assert_eq!(record.orders[0].blueprint, "house");
    assert_eq!(state.settlements.member_count(child), 3);
    for (name, origin) in expedition.sites() {
        assert!(!executor::built_at(&state, parent, name, origin));
        assert!(executor::built_at(&state, child, name, origin));
    }
}

#[test]
fn pending_order_does_not_block_lost_founding_household_cancellation() {
    let (mut state, parent, expedition) = prepared(0);
    queue_unfunded_order(&mut state, parent, "house");
    for member in households::members(&state, parent, &expedition.household)
        .into_iter()
        .take(2)
    {
        households::detach(&mut state, member);
    }
    assert!(state.settlements.get(parent).unwrap().founding.is_some());
    super::super::plan(&mut state, parent);
    let record = state.settlements.get(parent).unwrap();
    assert!(
        record.founding.is_none(),
        "lost family releases the expedition claim"
    );
    assert!(record.projects.is_empty());
    assert_eq!(record.orders[0].blueprint, "house");
    assert_eq!(state.settlements.records().count(), 1);
}

#[test]
fn pending_order_still_blocks_new_founding_construction() {
    let (mut state, parent, expedition) = prepared(0);
    queue_unfunded_order(&mut state, parent, "farm");
    let name = expedition.sites()[0].0;
    fund(&mut state, name, 1);
    let bill = &blueprints::get(&state.registry, name)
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
    super::super::plan(&mut state, parent);
    let record = state.settlements.get(parent).unwrap();
    assert_eq!(
        record.founding.as_ref().unwrap().destination,
        expedition.destination
    );
    assert!(
        record.projects.is_empty(),
        "even funded new outpost work waits"
    );
    assert_eq!(record.orders[0].blueprint, "farm");
    assert_eq!(state.settlements.records().count(), 1);
}

#[test]
fn recovery_refuses_overlapping_or_missing_household_claims_and_retirement_cancels() {
    let (mut state, parent, expedition) = prepared(0);
    assert!(validate_claims(&state).is_ok());
    let other = state
        .settlements
        .create(
            &mut state.settlement_sequence,
            "intruder".into(),
            "another-owner".into(),
            [512, 200, 0],
            32,
        )
        .unwrap();
    // Recovery still refuses a corrupt persisted image; real create/adopt
    // consumers are covered separately and now refuse before publication.
    state.settlements.get_mut(other).unwrap().anchor = expedition.anchor();
    assert!(validate_claims(&state).is_err());
    assert!(state.settlements.remove(other));
    for entity in households::members(&state, parent, &expedition.household) {
        households::detach(&mut state, entity);
    }
    households::finish(&mut state);
    assert!(state.settlements.get(parent).unwrap().founding.is_none());
    assert!(
        !state
            .settlements
            .get(parent)
            .unwrap()
            .households
            .contains_key(&expedition.household)
    );
    state.settlements.get_mut(parent).unwrap().founding = Some(expedition);
    assert!(crate::settlements::validate_record(state.settlements.get(parent).unwrap()).is_err());
}

/// Commit `state` as the world's durable native checkpoint; later WAL frames
/// replay on top of it through production recovery.
pub(in crate::settlements::construction) fn checkpoint(state: &mut TickState, config: &CoreConfig) {
    use crate::native_checkpoint::{encode_entities, encode_players, record, refresh_metadata};
    use mc_world::native::NativeCheckpoint;
    let store = crate::native_checkpoint::tests::fixture_store(config).unwrap();
    let tick = state.tick;
    let (players, captured, block_entities) = crate::core::checkpoint_data_for(state, tick);
    let entities =
        encode_entities(Dimension::Overworld, &captured, &state.registry.items, tick).unwrap();
    let players = encode_players(players.iter(), &state.registry.items, tick).unwrap();
    let capture = state.world.capture_dirty(&block_entities);
    let written = capture.written();
    let mut image = store.read_checkpoint().unwrap();
    let mut manifest: crate::journal::CheckpointManifest =
        serde_json::from_slice(&image.globals["checkpoint"].payload).unwrap();
    manifest.tick = tick;
    manifest.climate = Some(crate::weather::ClimateImage::capture(state));
    manifest.world_spawn = Some(state.world.world_spawn());
    for child in manifest.dimensions.values_mut() {
        child.tick = tick;
    }
    image
        .globals
        .extend(persistence::checkpoint_rows(state, tick).unwrap());
    image.globals.insert(
        "plugins".into(),
        record(tick, serde_json::to_vec(&state.plugins).unwrap()),
    );
    image.globals.insert(
        "checkpoint".into(),
        record(tick, serde_json::to_vec(&manifest).unwrap()),
    );
    refresh_metadata(&mut image.globals, &manifest).unwrap();
    for global in image.globals.values_mut() {
        global.captured_tick = tick;
    }
    store
        .commit_checkpoint_stream(
            NativeCheckpoint {
                tick,
                previous_tick: image.tick,
                chunks: &[],
                entities: &[],
                players: &players,
                globals: &image.globals,
            },
            |write| {
                capture
                    .visit_native(|snapshot| {
                        write(snapshot)
                            .map_err(|error| crate::CoreError::Storage(error.to_string()))
                    })
                    .map_err(|error| mc_world::native::NativeError::Source(error.to_string()))
            },
            entities.iter().map(Ok),
            &state.registry.blocks,
            &state.registry.items,
        )
        .unwrap();
    state.world.mark_flushed(&written);
}

#[test]
fn founding_sigkill_publishes_all_or_nothing_at_native_wal_boundary() {
    use std::io::{BufRead, Write};
    if let Ok(stage) = std::env::var("MC_SPAIN_FOUNDING_CRASH_STAGE") {
        let directory =
            std::path::PathBuf::from(std::env::var_os("MC_SPAIN_FOUNDING_CRASH_DIR").unwrap());
        let config = CoreConfig::new(directory.clone(), 42);
        let (mut state, parent, expedition) = prepared(4);
        // One frozen actual tick establishes the production entity/WAL baseline.
        // The next actual tick is exactly a native founding planning admission.
        state.tick = (state.tick / PLAN_CADENCE + 1) * PLAN_CADENCE - 1;
        state.tick_control.set_frozen(true);
        let (baseline, _, _) = crate::tick::run_tick(&mut state, &[]);
        crate::core::journal_entries_for_tick(&mut state, &baseline).unwrap();
        assert!(state.settlements.get(parent).unwrap().founding.is_some());
        checkpoint(&mut state, &config);
        let replay_baseline = Replay {
            tick: state.tick,
            climate: Some(crate::weather::ClimateImage::capture(&state)),
            ..Default::default()
        };
        std::fs::write(
            directory.join("before.json"),
            serde_json::to_vec(&civil_image(&state)).unwrap(),
        )
        .unwrap();
        state.tick_control.set_frozen(false);
        let (output, _, _) = crate::tick::run_tick(&mut state, &[]);
        let entries = crate::core::journal_entries_for_tick(&mut state, &output).unwrap();
        assert!(
            state.settlements.get(parent).unwrap().founding.is_none(),
            "actual planning tick must found"
        );
        let child = state.settlements.find("colony_2").unwrap().id;
        let replay = crate::journal::apply_batch_images(
            replay_baseline,
            &[(output.tick, output.tick, entries.clone())],
        );
        crate::journal::validate_replay(&replay).unwrap();
        assert_eq!(
            replay
                .entities
                .values()
                .filter(|row| row
                    .villager
                    .as_ref()
                    .is_some_and(|v| v.settlement == Some(child)))
                .count(),
            3
        );
        assert!(
            replay.settlement_tail.settlements[&parent.0]
                .founding
                .is_none()
        );
        assert_eq!(
            replay.settlement_tail.settlements[&child.0].buildings.len(),
            4
        );
        for (name, origin) in expedition.sites() {
            assert!(executor::built_at(&state, child, name, origin));
        }
        std::fs::write(
            directory.join("after.json"),
            serde_json::to_vec(&civil_image(&state)).unwrap(),
        )
        .unwrap();
        if stage == "unpublished" {
            *crate::journal::WAL_WRITE_OBSERVER.lock() = Some((
                directory.join("journal"),
                Box::new(|file, frame| {
                    file.write_all(&frame[..frame.len() / 2]).unwrap();
                    file.sync_all().unwrap();
                    println!("READY unpublished");
                    std::io::stdout().flush().unwrap();
                    loop {
                        std::thread::park();
                    }
                }),
            ));
        }
        let mut writer = JournalWriter::open_test(&directory, 1).unwrap();
        writer.append(output.tick, output.tick, &entries).unwrap();
        writer.flush().unwrap();
        println!("READY published");
        std::io::stdout().flush().unwrap();
        loop {
            std::thread::park();
        }
    }
    struct CrashChild(std::process::Child);
    impl Drop for CrashChild {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    for stage in ["unpublished", "published"] {
        let directory = tempfile::tempdir().unwrap();
        let mut child = CrashChild(
            std::process::Command::new(std::env::current_exe().unwrap())
                .arg("founding_sigkill_publishes_all_or_nothing_at_native_wal_boundary")
                .arg("--nocapture")
                .env("MC_SPAIN_FOUNDING_CRASH_STAGE", stage)
                .env("MC_SPAIN_FOUNDING_CRASH_DIR", directory.path())
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::inherit())
                .spawn()
                .unwrap(),
        );
        let stdout = child.0.stdout.take().unwrap();
        let (sender, ready) = std::sync::mpsc::channel();
        let reader = std::thread::spawn(move || {
            let observed = (|| {
                for line in std::io::BufReader::new(stdout).lines() {
                    let line = line.map_err(|error| error.to_string())?;
                    if line.trim() == format!("READY {stage}") {
                        return Ok(());
                    }
                }
                Err(format!("founding crash child exited before {stage}"))
            })();
            let _ = sender.send(observed);
        });
        ready
            .recv_timeout(std::time::Duration::from_secs(90))
            .expect("founding crash child did not reach its WAL boundary")
            .unwrap();
        reader.join().unwrap();
        child.0.kill().unwrap();
        let status = child.0.wait().unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::process::ExitStatusExt;
            assert_eq!(status.signal(), Some(9));
        }
        let config = CoreConfig::new(directory.path().to_path_buf(), 42);
        let restored = crate::core::recover_dimension_state(&config, Dimension::Overworld).unwrap();
        let expected = if stage == "published" {
            "after.json"
        } else {
            "before.json"
        };
        let expected: serde_json::Value =
            serde_json::from_slice(&std::fs::read(directory.path().join(expected)).unwrap())
                .unwrap();
        assert_eq!(
            civil_image(&restored),
            expected,
            "{stage}: records, memberships and ledger publish together"
        );
        crate::plugin_structures::validate(&restored).unwrap();
    }
}

#[test]
fn review_create_command_cannot_publish_inside_an_expedition_claim() {
    let (mut state, parent, expedition) = prepared(0);
    let at = expedition.anchor().map(|value| f64::from(value) + 0.5);
    let executor = villager(&mut state, at);
    let executor = state.entities.body(executor).id;
    let sequence = state.settlement_sequence;
    crate::command_execution::execute(
        &mut state,
        crate::command_console::CONNECTION,
        executor,
        &crate::commands::Command::Settlement(
            crate::settlements::commands::SettlementCommand::Create {
                name: "intruder".into(),
                radius: 32,
            },
        ),
        &mut crate::boundary::ChangeSet::default(),
    );
    let directory = tempfile::tempdir().unwrap();
    let config = CoreConfig::new(directory.path().to_path_buf(), 42);
    checkpoint(&mut state, &config);
    let restored = crate::core::recover_dimension_state(&config, Dimension::Overworld).unwrap();
    assert!(restored.settlements.find("intruder").is_none());
    assert_eq!(
        state.settlement_sequence, sequence,
        "refusal consumes no identity"
    );
    assert!(restored.settlements.get(parent).unwrap().founding.is_some());
}

#[test]
fn review_command_certificate_cannot_outlive_a_cancelled_expedition_claim() {
    let (mut state, parent, expedition) = prepared_at(0, [192, 200, 0]);
    let executor = state.entities.slots().next().unwrap();
    let executor = state.entities.body(executor).id;
    let (name, origin) = expedition.sites()[0];
    // Ordinary certification accepts physical, player-authored geometry; it
    // must not gain civil authority merely because an expedition reserves it.
    let rotated = blueprints::get(&state.registry, name)
        .unwrap()
        .level(1)
        .unwrap()
        .rotated(Rotation(0));
    for (offset, id) in &rotated.blocks {
        let [x, y, z] = rotated.world(origin, *offset);
        state.world.set_block(x, y, z, id.0);
    }
    let bounds = rotated.bounds(origin);
    state.world.fold_overlay();
    let result = crate::settlements::building_commands::certify(
        &mut state,
        executor,
        Some("owner"),
        true,
        "house",
        bounds.min,
        bounds.max,
    );
    for entity in households::members(&state, parent, &expedition.household) {
        households::detach(&mut state, entity);
    }
    households::finish(&mut state);
    assert!(state.settlements.get(parent).unwrap().founding.is_none());
    let directory = tempfile::tempdir().unwrap();
    let config = CoreConfig::new(directory.path().to_path_buf(), 42);
    checkpoint(&mut state, &config);
    let restored = crate::core::recover_dimension_state(&config, Dimension::Overworld).unwrap();
    assert!(
        result.is_err(),
        "generic certification cannot borrow an outpost claim"
    );
    assert_eq!(restored.settlements.get(parent).unwrap().buildings.len(), 1);
}

#[test]
fn review_future_daughter_radius_fences_a_second_real_admission() {
    let (mut state, parent, expedition) = prepared(4);
    let other = state
        .settlements
        .create(
            &mut state.settlement_sequence,
            "neighbor".into(),
            "owner".into(),
            [272, 201, 0],
            96,
        )
        .unwrap();
    let mut family = Vec::new();
    for index in 0..24 {
        let slot = villager(&mut state, [272.5, 201.0, 0.5]);
        let entity = state.entities.body(slot).id;
        crate::settlements::bind(&mut state, other, entity).unwrap();
        state.entities.row_mut(slot).controls.no_ai = true;
        state
            .entities
            .row_mut(slot)
            .villager
            .as_mut()
            .unwrap()
            .food_level = 12;
        if index < 3 {
            family.push(entity);
        }
    }
    let household = households::form(
        &mut state,
        other,
        &family,
        households::HouseholdOrigin::Migration,
    )
    .unwrap();
    let candidate = FoundingExpedition {
        destination: [136, 200, 0],
        household,
    };
    assert!(
        !overlaps(candidate.bounds(), expedition.bounds()),
        "rectangles are disjoint"
    );
    flat_site(&mut state, &candidate);
    // The east and south faces are outside the loaded fixture, so they refuse
    // and only advance the survey; the third candidate is the fenced west lot.
    for face in 0..2 {
        admit(&mut state, other);
        assert!(
            state.settlements.get(other).unwrap().founding.is_none(),
            "unloaded face {face} cannot admit"
        );
    }
    admit(&mut state, other);
    assert!(finish(&mut state, parent, &expedition));
    let directory = tempfile::tempdir().unwrap();
    let config = CoreConfig::new(directory.path().to_path_buf(), 42);
    checkpoint(&mut state, &config);
    let restored = crate::core::recover_dimension_state(&config, Dimension::Overworld).unwrap();
    assert!(restored.settlements.get(other).unwrap().founding.is_none());
    assert_eq!(restored.settlements.records().count(), 3);
}

#[test]
fn review_cancelled_history_does_not_poison_a_rebuilt_outpost_handover() {
    let (mut state, parent, expedition) = prepared(0);
    let (name, origin) = expedition.sites()[0];
    assert!(begin(
        &mut state,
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
        },
        "oak",
        0
    ));
    cancel(&mut state, parent);
    state.settlements.get_mut(parent).unwrap().founding = Some(expedition.clone());
    let builder = state.entities.slots().next().unwrap();
    for (name, origin) in expedition.sites() {
        assert!(begin(
            &mut state,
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
            },
            "oak",
            0
        ));
        fund(&mut state, name, 1);
        let v = state.entities.row_mut(builder).villager.as_mut().unwrap();
        v.data.profession = Profession::Builder;
        v.activity = mc_villager::Activity::Work;
        complete(&mut state, parent, builder);
    }
    assert!(
        finish(&mut state, parent, &expedition),
        "cancelled receipt is history, not live provenance"
    );
    let directory = tempfile::tempdir().unwrap();
    let config = CoreConfig::new(directory.path().to_path_buf(), 42);
    checkpoint(&mut state, &config);
    let restored = crate::core::recover_dimension_state(&config, Dimension::Overworld).unwrap();
    crate::plugin_structures::validate(&restored).unwrap();
    assert_eq!(restored.settlements.records().count(), 2);
}

#[test]
fn review_population_radius_growth_cannot_steal_a_founding_claim() {
    let (mut state, parent, _) = prepared(0);
    let other = state
        .settlements
        .create(
            &mut state.settlement_sequence,
            "growing_neighbor".into(),
            "other".into(),
            [168, 201, 8],
            16,
        )
        .unwrap();
    for _ in 0..24 {
        let slot = villager(&mut state, [168.5, 201.0, 8.5]);
        let entity = state.entities.body(slot).id;
        crate::settlements::bind(&mut state, other, entity).unwrap();
    }
    state.settlements.grow_radii();
    assert_eq!(
        state.settlements.get(other).unwrap().radius,
        44,
        "unobstructed growth remains allowed"
    );
    assert!(state.settlements.get(parent).unwrap().founding.is_some());
    let directory = tempfile::tempdir().unwrap();
    let config = CoreConfig::new(directory.path().to_path_buf(), 42);
    checkpoint(&mut state, &config);
    crate::core::recover_dimension_state(&config, Dimension::Overworld).unwrap();
}

#[path = "construction_ledger_tests.rs"]
mod ledger;

/// Stock the bootstrap chest with exactly the level-1 bills of `sites`.
fn fund_sites(state: &mut TickState, sites: &[(&'static str, [i32; 3])]) {
    let mut bill = std::collections::BTreeMap::<u32, u32>::new();
    for (name, _) in sites {
        let blueprint = blueprints::get(&state.registry, name).unwrap();
        for (item, quantity) in &blueprint.level(1).unwrap().materials {
            *bill.entry(*item).or_default() += quantity;
        }
    }
    let slots = &mut state.block_entities.get_mut(&(1, 201, 1)).unwrap().slots;
    // The bills of several sites exceed one chest; the test stock is a larger one.
    slots.resize(54, mc_data::ItemStack::EMPTY);
    slots.fill(mc_data::ItemStack::EMPTY);
    let mut index = 0;
    for (item, mut quantity) in bill {
        while quantity > 0 {
            let count = quantity.min(64);
            slots[index] = mc_data::ItemStack::new(item, count as i32);
            quantity -= count;
            index += 1;
        }
    }
}

/// An ordinary parent project far from the expedition; returns its handle.
fn unrelated_project(state: &mut TickState, parent: SettlementId) -> String {
    let elsewhere = FoundingExpedition {
        // Keep the independent lot inside the parent territory, clear of its plaza.
        destination: [8, 200, 40],
        household: String::new(),
    };
    flat_site(state, &elsewhere);
    assert!(begin(
        state,
        Project {
            settlement: parent,
            blueprint: "spanish_house".into(),
            level: 1,
            origin: elsewhere.destination,
            rotation: 0,
            building: None,
            structure: String::new(),
            ordered: false,
            builder: None,
            order_seq: None,
        },
        "oak",
        0
    ));
    projects(state.settlements.get(parent).unwrap())
        .last()
        .unwrap()
        .structure
        .clone()
}

fn member_uuid(state: &TickState, parent: SettlementId, household: &str) -> uuid::Uuid {
    let member = households::members(state, parent, household)[0];
    state
        .entities
        .row(state.entities.slot_of(member).unwrap())
        .uuid
}

fn chest(state: &TickState) -> Vec<mc_data::ItemStack> {
    state.block_entities[&(1, 201, 1)].slots.clone()
}

#[test]
fn outpost_sites_are_ordinary_projects_one_per_site() {
    let (mut state, parent, expedition) = prepared(0);
    fund_sites(&mut state, &expedition.sites()[..2]);
    // One admission per pass; the joint proof funds exactly the two sites
    // the stock covers together, so both run side by side.
    for _ in 0..6 {
        plan(&mut state, parent);
    }
    let record = state.settlements.get(parent).unwrap();
    let owned: Vec<_> = projects(record)
        .filter(|project| owns_project(record, project))
        .collect();
    assert_eq!(owned.len(), 2);
    assert_eq!(owned.len(), projects(record).count());
    let origins: std::collections::BTreeSet<_> = owned.iter().map(|p| p.origin).collect();
    let handles: std::collections::BTreeSet<_> = owned.iter().map(|p| &p.structure).collect();
    assert_eq!(origins.len(), owned.len(), "one project per site");
    assert_eq!(handles.len(), owned.len(), "one structure per project");
    for project in owned {
        assert!(project_for_structure(record, &project.structure).is_some());
    }
}

#[test]
fn a_site_under_construction_is_never_admitted_twice() {
    let (mut state, parent, expedition) = prepared(0);
    let (name, origin) = expedition.sites()[0];
    fund_sites(&mut state, &expedition.sites()[..1]);
    assert!(plan(&mut state, parent));
    let first = projects(state.settlements.get(parent).unwrap())
        .map(|project| project.structure.clone())
        .collect::<Vec<_>>();
    assert_eq!(first.len(), 1);
    // The other sites are fundable alone but not jointly with the first.
    let stock = chest(&state);
    for _ in 0..4 {
        plan(&mut state, parent);
    }
    let record = state.settlements.get(parent).unwrap();
    assert!(
        project_for_structure(record, &first[0]).is_some(),
        "the first project is kept"
    );
    assert_eq!(
        projects(record)
            .filter(|project| is_site(project, name, origin))
            .count(),
        1,
        "the site keeps its single project"
    );
    assert_eq!(projects(record).count(), 1, "the joint proof refuses more");
    assert_eq!(chest(&state), stock, "no new reservation or movement");
}

#[test]
fn an_owner_order_starts_while_every_outpost_site_is_under_construction() {
    let (mut state, parent, expedition) = prepared(0);
    open_plan(&mut state);
    fund_sites(&mut state, &expedition.sites());
    for _ in 0..8 {
        plan(&mut state, parent);
    }
    let record = state.settlements.get(parent).unwrap();
    assert_eq!(
        projects(record)
            .filter(|project| owns_project(record, project))
            .count(),
        4,
        "every site is admitted"
    );
    super::super::request_build(&mut state, parent, "storage").unwrap();
    assert_eq!(orders(state.settlements.get(parent).unwrap()).count(), 1);
    let mut stock: Vec<_> = expedition.sites().into_iter().collect();
    stock.push(("storage", [0, 0, 0]));
    fund_sites(&mut state, &stock);
    // The site scan is bounded per pass and keeps a cursor.
    for _ in 0..24 {
        super::super::plan(&mut state, parent);
        if orders(state.settlements.get(parent).unwrap())
            .next()
            .is_none()
        {
            break;
        }
    }
    let record = state.settlements.get(parent).unwrap();
    assert_eq!(
        orders(record).count(),
        0,
        "the funded order started: {:?}",
        pending_reason_at(&state, parent, 0)
    );
    assert!(
        projects(record).any(|project| project.ordered && project.blueprint == "storage"),
        "beside the outpost projects"
    );
    assert_eq!(projects(record).count(), 5);
}

#[test]
fn handover_refuses_while_a_household_member_builds_another_project() {
    let (mut state, parent, expedition) = prepared(4);
    let handle = unrelated_project(&mut state, parent);
    let uuid = member_uuid(&state, parent, &expedition.household);
    let record = state.settlements.get_mut(parent).unwrap();
    assert!(access::bind_builder(record, &handle, Some((uuid, None))));
    let before = civil_image(&state);
    assert!(!finish(&mut state, parent, &expedition));
    assert!(plan(&mut state, parent));
    assert_eq!(
        civil_image(&state),
        before,
        "the refusal changes nothing and does not unbind the member"
    );
    assert!(bound_builder(&state.settlements, uuid));
    assert!(state.settlements.find("colony_2").is_none());
    assert!(state.settlements.get(parent).unwrap().founding.is_some());
    // Allowed again once the member is released.
    let record = state.settlements.get_mut(parent).unwrap();
    assert!(access::unbind_builder(record, uuid));
    assert!(plan(&mut state, parent));
    let child = state.settlements.find("colony_2").unwrap().id;
    assert!(state.settlements.get(parent).unwrap().founding.is_none());
    assert_eq!(state.settlements.member_count(child), 3);
}

#[test]
fn handover_waits_for_a_member_to_return_owed_carry() {
    let (mut state, parent, expedition) = prepared(4);
    let uuid = member_uuid(&state, parent, &expedition.household);
    let log = state
        .registry
        .items
        .id_of(&mc_data::Identifier::parse("minecraft:oak_log").unwrap())
        .unwrap();
    let record = state.settlements.get_mut(parent).unwrap();
    record.carry_pending.insert(uuid, vec![(log, 3)]);
    let before = civil_image(&state);
    assert!(!finish(&mut state, parent, &expedition));
    assert_eq!(civil_image(&state), before, "the refusal changes nothing");
    assert!(state.settlements.find("colony_2").is_none());
    // Allowed once the debt is closed.
    let record = state.settlements.get_mut(parent).unwrap();
    record.carry_pending.remove(&uuid);
    assert!(finish(&mut state, parent, &expedition));
    assert!(state.settlements.find("colony_2").is_some());
}

#[test]
fn handover_waits_only_for_the_expeditions_own_projects() {
    let (mut state, parent, expedition) = prepared(4);
    let handle = unrelated_project(&mut state, parent);
    // A non-member builds the unrelated project: the handover proceeds and
    // leaves that project, and its builder, with the parent.
    let builder = state.entities.slots().next().unwrap();
    let uuid = state.entities.row(builder).uuid;
    assert!(
        !households::members(&state, parent, &expedition.household)
            .contains(&state.entities.body(builder).id)
    );
    let record = state.settlements.get_mut(parent).unwrap();
    assert!(access::bind_builder(record, &handle, Some((uuid, None))));
    assert!(finish(&mut state, parent, &expedition));
    let record = state.settlements.get(parent).unwrap();
    assert!(project_for_structure(record, &handle).is_some());
    assert!(bound_builder(&state.settlements, uuid));
}

#[test]
fn handover_refuses_while_an_expedition_project_is_active() {
    let (mut state, parent, expedition) = prepared(3);
    let (name, origin) = expedition.sites()[3];
    assert!(begin(
        &mut state,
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
        },
        "oak",
        0
    ));
    let before = civil_image(&state);
    assert!(!finish(&mut state, parent, &expedition));
    assert_eq!(civil_image(&state), before);
}

#[test]
fn cancelling_an_expedition_cancels_every_project_it_owns() {
    let (mut state, parent, expedition) = prepared(0);
    let unrelated = unrelated_project(&mut state, parent);
    for (name, origin) in expedition.sites().into_iter().take(2) {
        assert!(begin(
            &mut state,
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
            },
            "oak",
            0
        ));
    }
    let record = state.settlements.get(parent).unwrap();
    let owned: Vec<String> = projects(record)
        .filter(|project| owns_project(record, project))
        .map(|project| project.structure.clone())
        .collect();
    assert_eq!(owned.len(), 2);
    let builder = state.entities.slots().next().unwrap();
    let uuid = state.entities.row(builder).uuid;
    let record = state.settlements.get_mut(parent).unwrap();
    assert!(access::bind_builder(record, &owned[1], Some((uuid, None))));
    let stock = chest(&state);
    let people = members(&state);
    cancel(&mut state, parent);
    let record = state.settlements.get(parent).unwrap();
    assert!(record.founding.is_none());
    assert_eq!(
        projects(record)
            .map(|project| project.structure.as_str())
            .collect::<Vec<_>>(),
        [unrelated.as_str()],
        "only the unrelated project survives"
    );
    for handle in &owned {
        assert_eq!(
            executor::status(&state, parent, handle).unwrap().state,
            ScriptStructureState::Cancelled
        );
    }
    assert_ne!(
        executor::status(&state, parent, &unrelated).unwrap().state,
        ScriptStructureState::Cancelled
    );
    assert!(!bound_builder(&state.settlements, uuid), "builder released");
    assert_eq!(chest(&state), stock, "cancel frees by construction");
    assert_eq!(members(&state), people, "no item moved or created");
}
