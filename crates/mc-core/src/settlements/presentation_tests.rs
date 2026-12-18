use super::*;
use crate::boundary::BlockPos;
use crate::settlements::allocator::tests::{bed, block, test_state, villager};

#[test]
fn names_are_uuid_stable_and_use_all_uuid_bytes() {
    assert_eq!(villager_name(uuid::Uuid::nil()), "Иван");
    for value in 0..256_u128 {
        let id = uuid::Uuid::from_u128(value);
        assert_eq!(villager_name(id), villager_name(id));
        assert!(!villager_name(id).is_empty());
    }
    assert_ne!(
        villager_name(uuid::Uuid::nil()),
        villager_name(uuid::Uuid::from_u128(1 << 120))
    );
}

#[test]
fn authenticated_owner_name_is_cached_round_trips_and_does_not_dirty_idle_ticks() {
    use mc_domain::ConnectionId;
    use mc_domain::EntityId;
    let mut state = test_state();
    let owner = uuid::Uuid::from_u128(42);
    let id = state
        .settlements
        .create(
            &mut state.settlement_sequence,
            "Oak".into(),
            owner.to_string(),
            [8, 201, 8],
            48,
        )
        .unwrap();
    state
        .connections
        .insert(ConnectionId(7), EntityId(700), owner, "Alex".into());
    crate::settlements::refresh_owner_names(&mut state);
    let record = state.settlements.get(id).unwrap();
    assert_eq!(
        record.owner,
        Some(owner.to_string()),
        "name must never become authorization identity"
    );
    assert_eq!(record.owner_name.as_deref(), Some("Alex"));
    assert!(summary(&state, record).contains("глава: Alex"));
    let encoded = serde_json::to_value(record).unwrap();
    let restored: SettlementRecord = serde_json::from_value(encoded.clone()).unwrap();
    assert_eq!(restored.owner_name.as_deref(), Some("Alex"));
    let mut old_save = encoded;
    old_save.as_object_mut().unwrap().remove("owner_name");
    assert!(
        serde_json::from_value::<SettlementRecord>(old_save)
            .unwrap()
            .owner_name
            .is_none()
    );
    state.settlements.take_images();
    crate::settlements::refresh_owner_names(&mut state);
    assert!(state.settlements.take_images().is_empty());
    state
        .connections
        .insert(ConnectionId(7), EntityId(700), owner, "AlexNew".into());
    crate::settlements::refresh_owner_names(&mut state);
    assert_eq!(state.settlements.take_images().len(), 1);
    state.connections.remove_by_connection(ConnectionId(7));
    assert!(summary(&state, state.settlements.get(id).unwrap()).contains("глава: AlexNew"));
}

#[test]
fn summary_counts_living_members_and_actual_jobs() {
    let mut state = test_state();
    let id = state
        .settlements
        .create(
            &mut state.settlement_sequence,
            "Oak".into(),
            "Alex".into(),
            [8, 201, 8],
            48,
        )
        .unwrap();
    let farmer = villager(&mut state, [8.5, 201.0, 8.5]);
    let idle = villager(&mut state, [9.5, 201.0, 8.5]);
    let farmer_id = state_id(&state, farmer);
    let idle_id = state_id(&state, idle);
    crate::settlements::bind(&mut state, id, farmer_id).unwrap();
    crate::settlements::bind(&mut state, id, idle_id).unwrap();
    let v = state.entities.row_mut(farmer).villager.as_mut().unwrap();
    v.data.profession = Profession::Farmer;
    v.job_site = Some(BlockPos { x: 4, y: 201, z: 4 });
    let record = state.settlements.get(id).unwrap();
    assert_eq!(
        summary(&state, record),
        "«Oak» · глава: Alex · жителей 2 · работают 1 · безработных 1"
    );
    state.entities.body_mut(idle).alive = false;
    assert!(
        summary(&state, state.settlements.get(id).unwrap())
            .ends_with("жителей 1 · работают 1 · безработных 0")
    );
}

fn state_id(state: &TickState, slot: crate::entities::EntitySlot) -> mc_domain::EntityId {
    state.entities.body(slot).id
}

fn refresh_pois(state: &mut TickState) {
    state.world.fold_overlay();
    state.tick_budget.reset(state.tick);
    allocator::tick(state, &mut Default::default());
}

fn town(state: &mut TickState, name: &str) -> SettlementId {
    state
        .settlements
        .create(
            &mut state.settlement_sequence,
            name.into(),
            "Alex".into(),
            [8, 201, 8],
            128,
        )
        .unwrap()
}

fn bounds(min: Anchor, max: Anchor) -> ScriptWorldBounds {
    ScriptWorldBounds::new(min, max).unwrap()
}

fn enclose(state: &mut TickState, area: ScriptWorldBounds) {
    let [x0, y0, z0] = area.min;
    let [x1, y1, z1] = area.max;
    let stone = state.registry.states.stone;
    for x in x0..=x1 {
        for z in z0..=z1 {
            state.world.set_block(x, y0, z, stone);
            state.world.set_block(x, y1, z, stone);
            if x == x0 || x == x1 || z == z0 || z == z1 {
                for y in y0 + 1..y1 {
                    state.world.set_block(x, y, z, stone);
                }
            }
        }
    }
    for (dy, half) in [(1, "lower"), (2, "upper")] {
        let door = block(
            state,
            "minecraft:oak_door",
            &[("half", half), ("facing", "west")],
        );
        state.world.set_block(x0, y0 + dy, (z0 + z1) / 2, door);
    }
}

#[test]
fn home_job_and_bell_labels_share_entrance_and_snapshot_is_reused() {
    let mut state = test_state();
    let first = bed(&mut state, 8, 8);
    bed(&mut state, 8, 10);
    let door = block(
        &state,
        "minecraft:oak_door",
        &[("half", "lower"), ("facing", "north")],
    );
    state.world.set_block(6, 201, 9, door);
    state
        .world
        .set_block(6, 203, 9, state.registry.states.stone); // lintel
    state
        .world
        .set_block(6, 203, 10, state.registry.states.stone); // eave
    state
        .world
        .set_block(6, 203, 8, state.registry.states.stone);
    // The generated house/workplace pair shares this exact piece and door.
    for z in [8, 10] {
        state
            .world
            .set_block(8, 204, z, state.registry.states.stone);
    }
    let composter = block(&state, "minecraft:composter", &[]);
    state.world.set_block(4, 201, 4, composter);
    let bell = block(&state, "minecraft:bell", &[]);
    state.world.set_block(12, 201, 12, bell);
    state.world.fold_overlay();
    let slot = villager(&mut state, [8.5, 201.0, 8.5]);
    let v = state.entities.row_mut(slot).villager.as_mut().unwrap();
    v.home = Some(first);
    v.job_site = Some(BlockPos { x: 4, y: 201, z: 4 });
    v.data.profession = Profession::Farmer;
    let mut cache = std::mem::take(&mut state.villager_pois);
    cache.refresh_poi_revisions(&state);
    // The canonical bounded POI refresh is driven by the allocator tick.
    state.villager_pois = cache;
    crate::settlements::allocator::tick(&mut state, &mut Default::default());
    let uncertified = snapshot(&mut state);
    assert_eq!(
        uncertified.len(),
        1,
        "raw beds and stations do not certify a building"
    );
    assert!(
        uncertified
            .iter()
            .any(|label| label.text == "Деревня (без хозяина) · /settlement create <name>")
    );
    let settlement = state
        .settlements
        .create(
            &mut state.settlement_sequence,
            "Oak".into(),
            "Alex".into(),
            [12, 201, 12],
            48,
        )
        .unwrap();
    let area = bounds([3, 200, 3], [10, 204, 11]);
    buildings::certify_generated(&mut state, settlement, BuildingKind::House, area).unwrap();
    buildings::certify_generated(
        &mut state,
        settlement,
        BuildingKind::Workshop(Profession::Farmer),
        area,
    )
    .unwrap();
    let labels = snapshot(&mut state);
    let home = labels
        .iter()
        .find(|label| label.text.contains("Дом"))
        .unwrap();
    assert_eq!(home.anchor, [6, 201, 9]);
    assert_eq!(
        home.position,
        [6.5, 203.6, 11.25],
        "entrance label must sit outside the door plane, away from the home"
    );
    assert_eq!(
        state.world.block_at(
            home.position[0].floor() as i32,
            home.position[1].floor() as i32,
            home.position[2].floor() as i32
        ),
        Some(state.registry.states.air),
        "label must not be embedded in the opaque lintel/eave"
    );
    assert_eq!(
        label_position(&state, [6, 201, 9], [8, 201, 10]),
        [6.5, 203.6, 7.75],
        "the opposite exterior also clears a one-block eave"
    );
    assert!(home.text.contains("Дом · жильцов 1/2"));
    assert!(home.text.contains("Ферма · фермер"));
    assert_eq!(
        home.text.lines().count(),
        2,
        "one home and one workshop line"
    );
    assert_eq!(labels[1].anchor, [12, 201, 12]);
    let entity_count = state.entities.len();
    let again = snapshot(&mut state);
    assert!(Arc::ptr_eq(&labels, &again));
    state.tick += 1;
    state.entities.set_pos(slot, [9.5, 201.0, 8.5]);
    assert!(
        Arc::ptr_eq(&labels, &snapshot(&mut state)),
        "ordinary movement must not rebuild labels"
    );
    assert_eq!(
        state.entities.len(),
        entity_count,
        "labels must never become gameplay entities"
    );
    state.entities.row_mut(slot).villager.as_mut().unwrap().home = None;
    let changed = snapshot(&mut state);
    assert!(!Arc::ptr_eq(&labels, &changed));
    assert!(
        changed
            .iter()
            .any(|label| label.text.contains("Дом · жильцов 0/2"))
    );
    let resident = state_id(&state, slot);
    crate::settlements::bind(&mut state, settlement, resident).unwrap();
    let expected = summary(&state, state.settlements.get(settlement).unwrap());
    assert!(
        snapshot(&mut state)
            .iter()
            .any(|label| label.anchor == [12, 201, 12] && label.text == expected)
    );
    let before_door_removal = snapshot(&mut state);
    state.world.set_block(6, 201, 9, state.registry.states.air);
    state.world.fold_overlay();
    let after_door_removal = snapshot(&mut state);
    assert!(!Arc::ptr_eq(&before_door_removal, &after_door_removal));
    assert!(
        after_door_removal
            .iter()
            .all(|label| label.anchor != [6, 201, 9])
    );
}

/// Exercise the real bounded POI intake before spawning the residents. The
/// timer covers only projection of 6000 independent homes, never terrain setup.
#[test]
fn label_rebuild_is_linear_in_villagers_and_points_of_interest() {
    let mut state = test_state();
    let chunks =
        FxHashMap::from_iter((0..5).flat_map(|x| (0..4).map(move |z| (ChunkPos { x, z }, 0))));
    state.world.ensure_blocking(&chunks);
    let towns: Vec<_> = (0..6)
        .map(|n| town(&mut state, &format!("Area{n}")))
        .collect();
    let foot = block(
        &state,
        "minecraft:red_bed",
        &[("part", "foot"), ("facing", "east")],
    );
    let head = block(
        &state,
        "minecraft:red_bed",
        &[("part", "head"), ("facing", "east")],
    );
    let count = 6000;
    let mut homes = Vec::with_capacity(count);
    for index in 0..count {
        let x = (index % 20) as i32 * 4;
        let y = 200 + (index / 400) as i32 * 4;
        let z = ((index / 20) % 20) as i32 * 3;
        let area = bounds([x, y, z], [x + 3, y + 3, z + 2]);
        enclose(&mut state, area);
        state.world.set_block(x + 1, y + 1, z + 1, foot);
        state.world.set_block(x + 2, y + 1, z + 1, head);
        buildings::certify(&mut state, towns[index / 1000], BuildingKind::House, area).unwrap();
        homes.push(BlockPos {
            x: x + 2,
            y: y + 1,
            z: z + 1,
        });
    }
    for _ in 0..chunks
        .len()
        .div_ceil(allocator::POI_REFRESH_CHUNKS_PER_TICK)
    {
        refresh_pois(&mut state);
        state.tick += 1;
    }
    for pos in homes {
        let slot = villager(&mut state, [8.5, 201.0, 8.5]);
        state.entities.row_mut(slot).villager.as_mut().unwrap().home = Some(pos);
    }
    let begin = std::time::Instant::now();
    let labels = snapshot(&mut state);
    let elapsed = begin.elapsed();
    assert_eq!(labels.len(), count);
    assert!(
        labels.iter().all(|label| label.text == "Дом · жильцов 1/1"),
        "every home counts exactly its own resident"
    );
    assert!(
        elapsed < std::time::Duration::from_secs(1),
        "label rebuild for {count} villagers took {elapsed:?}"
    );

    // The allocator has not consumed the 6000 spawn events. Motion must
    // neither replay that batch nor turn a chunk crossing into a row read.
    let slot = state.entities.slots().next().unwrap();
    let home = state
        .entities
        .row(slot)
        .villager
        .as_ref()
        .unwrap()
        .home
        .unwrap();
    let anchor = [home.x - 2, home.y, home.z];
    let work = |state: &TickState| {
        let view = state.villager_pois.presentation.0.as_ref().unwrap();
        (view.residents.row_reads, view.survey.site_reads)
    };
    let cold = work(&state);
    let start = std::time::Instant::now();
    for _ in 0..64 {
        state.tick += 1;
        assert!(Arc::ptr_eq(&labels, &snapshot(&mut state)));
    }
    let idle = start.elapsed();
    let after_idle = work(&state);
    assert_eq!(after_idle, cold, "idle tick replayed resident or site work");
    let start = std::time::Instant::now();
    for tick in 0..64 {
        state.tick += 1;
        let x = if tick % 2 == 0 { 17.5 } else { 8.5 };
        state.entities.set_pos(slot, [x, 201.0, 8.5]);
        assert!(Arc::ptr_eq(&labels, &snapshot(&mut state)));
    }
    let moving = start.elapsed();
    let after_motion = work(&state);
    assert_eq!(
        after_motion, after_idle,
        "motion replayed resident or site work"
    );
    state.entities.row_mut(slot).villager.as_mut().unwrap().home = None;
    let start = std::time::Instant::now();
    let changed = snapshot(&mut state);
    let delta = start.elapsed();
    let after_release = work(&state);
    assert_eq!(after_release, (cold.0 + 1, cold.1));
    assert_eq!(changed.len(), labels.len());
    for (old, new) in labels.iter().zip(changed.iter()) {
        if old.anchor == anchor {
            assert_eq!(new.anchor, anchor);
            assert_eq!(new.text, "Дом · жильцов 0/1");
        } else {
            assert_eq!(new, old);
        }
    }
    assert!(changed.iter().any(|l| l.anchor == anchor));
    eprintln!(
        "labels: {count} homes/residents; cold={elapsed:?} idle_64={idle:?} moving_64={moving:?} release_one={delta:?}; cumulative (row,site) reads: {cold:?} {after_idle:?} {after_motion:?} {after_release:?}"
    );
}

/// A single certificate with 6000 paired beds and 6000 separate bells catches
/// both a resident scan per bell and a door search per bed. Every bell has the
/// same independently known census. A single death changes every count once.
#[test]
fn large_house_and_many_bells_publish_one_census() {
    let mut state = test_state();
    let chunks =
        FxHashMap::from_iter((0..2).flat_map(|x| (0..2).map(move |z| (ChunkPos { x, z }, 0))));
    state.world.ensure_blocking(&chunks);
    let town = town(&mut state, "Large");
    let area = bounds([0, 200, 0], [31, 229, 31]);
    enclose(&mut state, area);
    let foot = block(
        &state,
        "minecraft:red_bed",
        &[("part", "foot"), ("facing", "east")],
    );
    let head = block(
        &state,
        "minecraft:red_bed",
        &[("part", "head"), ("facing", "east")],
    );
    let bell = block(&state, "minecraft:bell", &[]);
    let mut heads = Vec::with_capacity(6000);
    for i in 0..6000 {
        let x = 2 + (i % 15) * 2;
        let z = 1 + (i / 15) % 30;
        let y = 201 + (i / 450) * 2;
        state.world.set_block(x - 1, y, z, foot);
        state.world.set_block(x, y, z, head);
        state
            .world
            .set_block(i % 32, 230 + i / 1024, (i / 32) % 32, bell);
        heads.push(BlockPos { x, y, z });
    }
    refresh_pois(&mut state);
    buildings::certify(&mut state, town, BuildingKind::House, area).unwrap();
    for home in heads {
        let slot = villager(&mut state, [8.5, 201.0, 8.5]);
        let resident = state.entities.row_mut(slot).villager.as_mut().unwrap();
        resident.home = Some(home);
        resident.settlement = Some(town);
    }
    let begin = std::time::Instant::now();
    let labels = snapshot(&mut state);
    let elapsed = begin.elapsed();
    assert_eq!(labels.len(), 6001);
    assert!(
        labels
            .windows(2)
            .all(|pair| pair[0].anchor < pair[1].anchor)
    );
    // The door at z=15 is outside the first bed's entrance search. The
    // resulting bed anchor sorts after the bells on columns x=0 and x=1.
    let house = labels
        .binary_search_by_key(&[2, 201, 1], |l| l.anchor)
        .unwrap();
    assert_eq!(labels[house].text, "Дом · жильцов 6000/6000");
    for (i, label) in labels.iter().enumerate() {
        if i != house {
            assert!(label.anchor[1] >= 230);
            assert_eq!(
                label.text,
                "«Large» · глава: Alex · жителей 6000 · работают 0 · безработных 6000"
            );
        }
    }
    assert!(
        elapsed < std::time::Duration::from_secs(1),
        "6000-resident bell census took {elapsed:?}"
    );
    let before = state.villager_pois.presentation.0.as_ref().unwrap();
    let work = (before.residents.row_reads, before.survey.site_reads);
    assert_eq!(work, (6000, 1), "one cold pass, one building survey");
    state.tick += 1;
    assert!(Arc::ptr_eq(&labels, &snapshot(&mut state)));
    let after = state.villager_pois.presentation.0.as_ref().unwrap();
    assert_eq!(
        (after.residents.row_reads, after.survey.site_reads),
        work,
        "no idle traversal"
    );
    let slot = state.entities.slots().next().unwrap();
    state.entities.body_mut(slot).alive = false;
    let changed = snapshot(&mut state);
    assert_eq!(changed.len(), labels.len());
    for (i, label) in changed.iter().enumerate() {
        assert_eq!(label.anchor, labels[i].anchor);
        if i == house {
            assert_eq!(label.text, "Дом · жильцов 5999/6000");
        } else {
            assert_eq!(
                label.text,
                "«Large» · глава: Alex · жителей 5999 · работают 0 · безработных 5999"
            );
        }
    }
}

#[test]
fn certified_farm_and_house_ignore_nearby_barrels_and_beds_and_update_live() {
    let mut state = test_state();
    let town = town(&mut state, "Oak");
    let area = bounds([3, 200, 3], [7, 204, 7]);
    enclose(&mut state, area);
    let home = bed(&mut state, 5, 5);
    bed(&mut state, 6, 6);
    bed(&mut state, 14, 12);
    let barrel = block(&state, "minecraft:barrel", &[]);
    for x in 10..=12 {
        state.world.set_block(x, 201, 4, barrel);
    }
    let composter = block(&state, "minecraft:composter", &[]);
    for x in 10..=11 {
        state.world.set_block(x, 201, 6, composter);
    }
    let bell = block(&state, "minecraft:bell", &[]);
    state.world.set_block(14, 201, 14, bell);
    refresh_pois(&mut state);
    // Verify the allocator really admitted the raw points, rather than
    // accidentally passing because the projection saw an empty POI cache.
    let pois = &state.villager_pois.chunks[&ChunkPos { x: 0, z: 0 }].pois;
    for x in 10..=12 {
        assert!(pois.iter().any(|p| p.pos == BlockPos { x, y: 201, z: 4 }
            && p.kind == PoiKind::Job(Profession::Fisherman)));
    }
    for x in 10..=11 {
        assert!(
            pois.iter().any(|p| p.pos == BlockPos { x, y: 201, z: 6 }
                && p.kind == PoiKind::Job(Profession::Farmer))
        );
    }
    assert_eq!(pois.iter().filter(|p| p.kind == PoiKind::Home).count(), 3);
    let before = snapshot(&mut state);
    assert_eq!(before.len(), 1);
    assert_eq!(before[0].anchor, [14, 201, 14]);
    assert_eq!(
        before[0].text,
        "«Oak» · глава: Alex · жителей 0 · работают 0 · безработных 0"
    );

    let house = buildings::certify(&mut state, town, BuildingKind::House, area).unwrap();
    let farm = buildings::certify(
        &mut state,
        town,
        BuildingKind::Workshop(Profession::Farmer),
        bounds([9, 200, 3], [13, 204, 7]),
    )
    .unwrap();
    let certified = snapshot(&mut state);
    assert_eq!(certified[1].text, "Ферма · фермер 0/1: нет");
    buildings::upgrade(&mut state, farm).unwrap();
    let upgraded = snapshot(&mut state);
    assert_eq!(upgraded[1].text, "Ферма · фермер 0/2: нет");
    let slot = villager(&mut state, [8.5, 201.0, 8.5]);
    let name = villager_name(state.entities.row(slot).uuid);
    let v = state.entities.row_mut(slot).villager.as_mut().unwrap();
    v.home = Some(home);
    v.job_site = Some(BlockPos {
        x: 10,
        y: 201,
        z: 6,
    });
    v.data.profession = Profession::Farmer;
    let labels = snapshot(&mut state);
    assert_eq!(labels.len(), 3);
    assert_eq!(labels[0].text, "Дом · жильцов 1/2");
    assert_eq!(labels[0].anchor, [3, 201, 5]);
    assert_eq!(labels[0].position, [1.75, 203.6, 5.5]);
    assert_eq!(
        labels[1].anchor,
        [10, 201, 6],
        "must not borrow a door from another certificate"
    );
    assert_eq!(labels[1].text, format!("Ферма · фермер 1/2: {name}"));
    assert_eq!(labels[2], before[0]);
    // Foreign memories, even at the same coordinates, are not local claims.
    let v = state.entities.row_mut(slot).villager.as_mut().unwrap();
    v.home_dimension = Dimension::Nether.name().into();
    v.job_site_dimension = Dimension::Nether.name().into();
    let changed = snapshot(&mut state);
    assert_eq!(*changed, *upgraded);
    assert_eq!(
        labels[0].text, "Дом · жильцов 1/2",
        "older snapshots are immutable"
    );
    state.world.set_block(3, 201, 5, state.registry.states.air);
    state.world.fold_overlay();
    let moved = snapshot(&mut state);
    assert_eq!(moved[0].anchor, [5, 201, 5]);
    let mut record = state.settlements.get(town).unwrap().clone();
    record.buildings.get_mut(&farm).unwrap().kind = BuildingKind::Workshop(Profession::Fisherman);
    state.settlements.apply_image(super::super::RecordImage {
        id: town,
        value: Some(record.clone()),
    });
    let wrong_kind = snapshot(&mut state);
    assert_eq!(
        wrong_kind.len(),
        2,
        "a composter is not a fisherman workstation"
    );
    assert_eq!(wrong_kind[0], moved[0]);
    assert_eq!(wrong_kind[1], moved[2]);
    let field = record.buildings.get_mut(&farm).unwrap();
    field.kind = BuildingKind::Workshop(Profession::Farmer);
    field.level = 1;
    field.work_points.truncate(1);
    let reads = |state: &TickState| {
        state
            .villager_pois
            .presentation
            .0
            .as_ref()
            .unwrap()
            .survey
            .site_reads
    };
    let before_edit = reads(&state);
    state.settlements.apply_image(super::super::RecordImage {
        id: town,
        value: Some(record.clone()),
    });
    let replaced = snapshot(&mut state);
    assert_eq!(replaced[0], moved[0]);
    assert_eq!(replaced[1].text, "Ферма · фермер 0/1: нет");
    assert_eq!(replaced[2], moved[2]);
    assert!(
        replaced
            .windows(2)
            .all(|pair| pair[0].anchor < pair[1].anchor)
    );
    assert_eq!(
        reads(&state),
        before_edit + 1,
        "unchanged house was surveyed"
    );
    record.buildings.remove(&house);
    record.buildings.remove(&farm);
    state.settlements.apply_image(super::super::RecordImage {
        id: town,
        value: Some(record),
    });
    assert_eq!(*snapshot(&mut state), *before);
}

#[test]
fn certified_storage_counts_live_containers_once_not_fishermen() {
    let mut state = test_state();
    let town = town(&mut state, "Bay");
    let barrel = block(&state, "minecraft:barrel", &[]);
    for x in [4, 5, 6, 10, 11, 12, 15] {
        state.world.set_block(x, 201, 4, barrel);
    }
    refresh_pois(&mut state);
    assert!(snapshot(&mut state).is_empty());
    buildings::certify(
        &mut state,
        town,
        BuildingKind::Storage,
        bounds([3, 200, 3], [7, 204, 7]),
    )
    .unwrap();
    let fishery = buildings::certify(
        &mut state,
        town,
        BuildingKind::Workshop(Profession::Fisherman),
        bounds([9, 200, 3], [13, 204, 7]),
    )
    .unwrap();
    buildings::upgrade(&mut state, fishery).unwrap();
    buildings::upgrade(&mut state, fishery).unwrap();
    let labels = snapshot(&mut state);
    assert_eq!(labels.len(), 2);
    assert_eq!(labels[0].text, "Склад · хранилищ 3");
    assert_eq!(labels[1].text, "Мастерская · рыбак 0/3: нет");
    let mut names = Vec::new();
    for x in [12, 10] {
        let slot = villager(&mut state, [8.5, 201.0, 8.5]);
        names.push(villager_name(state.entities.row(slot).uuid));
        state
            .entities
            .row_mut(slot)
            .villager
            .as_mut()
            .unwrap()
            .job_site = Some(BlockPos { x, y: 201, z: 4 });
    }
    names.sort_unstable();
    let text = format!("Мастерская · рыбак 2/3: {}", names.join(", "));
    assert_eq!(snapshot(&mut state)[1].text, text);
    state.world.set_block(6, 201, 4, state.registry.states.air);
    state.world.fold_overlay();
    let changed = snapshot(&mut state);
    assert_eq!(changed[0].text, "Склад · хранилищ 2");
    assert_eq!(changed[1].text, text);
}

#[test]
fn storage_change_after_allocator_is_seen_before_next_allocator_tick() {
    let mut state = test_state();
    let town = town(&mut state, "Chest");
    let chest = block(&state, "minecraft:chest", &[]);
    let air = state.registry.states.air;
    state.world.set_block(4, 201, 4, chest);
    refresh_pois(&mut state);
    buildings::certify(
        &mut state,
        town,
        BuildingKind::Storage,
        bounds([3, 200, 3], [7, 204, 7]),
    )
    .unwrap();
    let original = snapshot(&mut state);
    assert_eq!(original[0].text, "Склад · хранилищ 1");
    state.world.set_block(4, 201, 4, air);
    assert!(
        snapshot(&mut state).is_empty(),
        "pending edits are visible before fold"
    );
    state.world.set_block(4, 201, 4, chest);
    state.world.fold_overlay();
    assert_eq!(*snapshot(&mut state), *original, "undo within one fold");
    state.world.set_block(4, 201, 4, air);
    state.world.fold_overlay();
    assert!(
        snapshot(&mut state).is_empty(),
        "the commit tail has no second allocator tick"
    );
    state.world.set_block(4, 201, 4, chest);
    refresh_pois(&mut state);
    refresh_pois(&mut state);
    assert_eq!(
        *snapshot(&mut state),
        *original,
        "one skipped publication cannot lose a change"
    );
    assert!(state.settlements.remove(town));
    assert!(snapshot(&mut state).is_empty());
}

#[test]
fn one_column_and_one_row_change_do_not_rebuild_unrelated_anchors() {
    let mut state = test_state();
    let town = town(&mut state, "Pine");
    let chunks = FxHashMap::from_iter([0, 1, 4].map(|x| (ChunkPos { x, z: 0 }, 0)));
    state.world.ensure_blocking(&chunks);
    let area = bounds([16, 200, 3], [20, 204, 7]);
    enclose(&mut state, area);
    let head = bed(&mut state, 16, 6);
    let foot = state.world.block_at(15, 201, 6).unwrap();
    let bell = block(&state, "minecraft:bell", &[]);
    state.world.set_block(8, 201, 8, bell);
    refresh_pois(&mut state);
    buildings::certify(&mut state, town, BuildingKind::House, area).unwrap();
    let active = villager(&mut state, [8.5, 201.0, 8.5]);
    let other = villager(&mut state, [8.5, 201.0, 8.5]);
    let resident = state.entities.row_mut(active).villager.as_mut().unwrap();
    resident.home = Some(head);
    resident.settlement = Some(town);
    let initial = snapshot(&mut state);
    assert_eq!(initial[1].text, "Дом · жильцов 1/1");
    let surveyed = |state: &TickState| {
        state
            .villager_pois
            .presentation
            .0
            .as_ref()
            .unwrap()
            .survey
            .site_reads
    };
    let before = surveyed(&state);
    state
        .world
        .set_block(70, 201, 4, state.registry.states.stone);
    state.world.fold_overlay();
    state.entities.set_pos(other, [17.5, 201.0, 8.5]);
    state
        .entities
        .row_mut(other)
        .villager
        .as_mut()
        .unwrap()
        .home = Some(BlockPos {
        x: 70,
        y: 201,
        z: 4,
    });
    assert!(
        Arc::ptr_eq(&initial, &snapshot(&mut state)),
        "unrelated claims, columns and movement"
    );
    assert_eq!(
        surveyed(&state),
        before,
        "the distant column did not run the local survey"
    );
    state.world.set_block(15, 201, 6, state.registry.states.air);
    state.world.fold_overlay();
    let broken = snapshot(&mut state);
    assert_eq!(
        surveyed(&state),
        before + 1,
        "the foot column invalidates this certificate"
    );
    assert_eq!(
        broken.as_slice(),
        &initial[..1],
        "the bed foot lives across a chunk boundary"
    );
    state.world.set_block(15, 201, 6, foot);
    state.world.fold_overlay();
    assert_eq!(*snapshot(&mut state), *initial);
    state.entities.body_mut(active).alive = false;
    let dead = snapshot(&mut state);
    assert_eq!(dead[1].text, "Дом · жильцов 0/1");
    assert_eq!(
        dead[0].text,
        "«Pine» · глава: Alex · жителей 0 · работают 0 · безработных 0"
    );
}

#[test]
fn bell_assignment_names_and_membership_match_a_live_independent_census() {
    use mc_domain::ConnectionId;
    let mut state = test_state();
    let owner = uuid::Uuid::from_u128(42);
    let first = state
        .settlements
        .create(
            &mut state.settlement_sequence,
            "East".into(),
            owner.to_string(),
            [6, 201, 8],
            8,
        )
        .unwrap();
    let second = state
        .settlements
        .create(
            &mut state.settlement_sequence,
            "West".into(),
            "Rae".into(),
            [10, 201, 8],
            8,
        )
        .unwrap();
    let bell = block(&state, "minecraft:bell", &[]);
    for x in [6, 8, 10] {
        state.world.set_block(x, 201, 8, bell);
    }
    refresh_pois(&mut state);
    state
        .connections
        .insert(ConnectionId(7), EntityId(700), owner, "Jo".into());
    let mut ids = Vec::new();
    for i in 0..257 {
        let slot = villager(&mut state, [8.5, 201.0, 8.5]);
        ids.push(state_id(&state, slot));
        let v = state.entities.row_mut(slot).villager.as_mut().unwrap();
        v.settlement = Some(if i % 2 == 0 { first } else { second });
        if i % 3 == 0 {
            v.job_site = Some(BlockPos { x: 4, y: 201, z: 4 });
            v.data.profession = Profession::Farmer;
        }
    }
    // Read the authoritative dense rows, not the projection or registry counters.
    let check = |state: &mut TickState, name: &str, town_name: &str| {
        let mut expected = Vec::new();
        for (id, title, owner) in [(first, town_name, name), (second, "West", "Rae")] {
            let mut population = 0;
            let mut working = 0;
            for slot in state.entities.slots() {
                let Some(v) = &state.entities.row(slot).villager else {
                    continue;
                };
                if state.entities.body(slot).alive && v.settlement == Some(id) {
                    population += 1;
                    if v.data.profession == Profession::Farmer
                        && v.job_site.is_some()
                        && v.job_site_dimension == Dimension::Overworld.name()
                    {
                        working += 1;
                    }
                }
            }
            let text = format!(
                "«{title}» · глава: {owner} · жителей {population} · работают {working} · безработных {}",
                population - working
            );
            assert_eq!(summary(state, state.settlements.get(id).unwrap()), text);
            expected.push(text);
        }
        let labels = snapshot(state);
        assert_eq!(labels.len(), 3);
        for (label, (x, index)) in labels.iter().zip([(6, 0), (8, 0), (10, 1)]) {
            assert_eq!(label.anchor, [x, 201, 8]);
            assert_eq!(
                label.text, expected[index],
                "equidistant bell uses the smaller settlement ID"
            );
        }
    };
    check(&mut state, "Jo", "East");
    let slot = |state: &TickState, i: usize| state.entities.slot_of(ids[i]).unwrap();
    let a = slot(&state, 6);
    state
        .entities
        .row_mut(a)
        .villager
        .as_mut()
        .unwrap()
        .data
        .profession = Profession::Nitwit;
    let b = slot(&state, 9);
    state
        .entities
        .row_mut(b)
        .villager
        .as_mut()
        .unwrap()
        .job_site_dimension = Dimension::Nether.name().into();
    let c = slot(&state, 18);
    state
        .entities
        .row_mut(c)
        .villager
        .as_mut()
        .unwrap()
        .settlement = Some(second);
    let d = slot(&state, 3);
    state.entities.body_mut(d).alive = false;
    let e = slot(&state, 8);
    state.remove_entity(e);
    check(&mut state, "Jo", "East");
    state
        .connections
        .insert(ConnectionId(7), EntityId(700), owner, "Ana".into());
    check(&mut state, "Ana", "East");
    crate::settlements::refresh_owner_names(&mut state);
    state.connections.remove_by_connection(ConnectionId(7));
    state.settlements.rename(first, "Dawn".into()).unwrap();
    check(&mut state, "Ana", "Dawn");
}

#[test]
fn deferred_poi_admission_and_removal_publish_without_an_extra_world_change() {
    let mut state = test_state();
    let chunks =
        FxHashMap::from_iter((-1..=1).flat_map(|x| (-1..=1).map(move |z| (ChunkPos { x, z }, 0))));
    state.world.ensure_blocking(&chunks);
    let bell = block(&state, "minecraft:bell", &[]);
    for chunk in chunks.keys() {
        state
            .world
            .set_block(chunk.x * 16 + 8, 201, chunk.z * 16 + 8, bell);
    }
    refresh_pois(&mut state);
    let pending = *state
        .villager_pois
        .pending_chunks
        .front()
        .expect("one column deferred");
    let anchor = [pending.x * 16 + 8, 201, pending.z * 16 + 8];
    let first = snapshot(&mut state);
    assert!(first.iter().all(|label| label.anchor != anchor));
    state.tick += 1;
    refresh_pois(&mut state);
    let second = snapshot(&mut state);
    assert_eq!(second.len(), 9);
    assert!(second.iter().any(|label| label.anchor == anchor));
    state
        .world
        .set_block(anchor[0], anchor[1], anchor[2], state.registry.states.air);
    state.world.fold_overlay();
    assert_eq!(*snapshot(&mut state), *first);
    refresh_pois(&mut state);
    assert_eq!(*snapshot(&mut state), *first);
}

#[test]
fn eviction_and_readmission_refresh_only_the_affected_bell_and_storage() {
    let mut state = test_state();
    let town = town(&mut state, "Bay");
    let home = ChunkPos { x: 0, z: 0 };
    let port = ChunkPos { x: 4, z: 0 };
    let wanted = FxHashMap::from_iter([(home, 0), (port, 0)]);
    state.world.ensure_blocking(&wanted);
    let bell = block(&state, "minecraft:bell", &[]);
    let barrel = block(&state, "minecraft:barrel", &[]);
    let stone = state.registry.states.stone;
    for x in 66..=70 {
        for z in 3..=7 {
            state.world.set_block(x, 200, z, stone);
        }
    }
    state.world.set_block(8, 201, 8, bell);
    state.world.set_block(74, 201, 8, bell);
    state.world.set_block(68, 201, 5, barrel);
    refresh_pois(&mut state);
    buildings::certify(
        &mut state,
        town,
        BuildingKind::Storage,
        bounds([66, 200, 3], [70, 204, 7]),
    )
    .unwrap();
    let all = snapshot(&mut state);
    assert_eq!(all.len(), 3);
    assert_eq!(all[0].anchor, [8, 201, 8]);
    assert_eq!(all[1].text, "Склад · хранилищ 1");
    assert_eq!(all[2].anchor, [74, 201, 8]);
    assert_eq!(all[2].text, all[0].text);
    let reads = |state: &TickState| {
        state
            .villager_pois
            .presentation
            .0
            .as_ref()
            .unwrap()
            .survey
            .bell_reads
    };
    let initial = reads(&state);
    state.world.set_block(70, 202, 6, stone);
    state.world.fold_overlay();
    assert!(Arc::ptr_eq(&all, &snapshot(&mut state)));
    assert_eq!(reads(&state), initial + 1, "unrelated bell reread");
    state
        .world
        .mark_flushed(&[(port, state.world.storage_revision(port))]);
    let keep = FxHashMap::from_iter([(home, 0)]);
    assert_eq!(state.world.evict_outside(&keep), [port]);
    assert_eq!(snapshot(&mut state).as_slice(), &all[..1]);
    refresh_pois(&mut state);
    assert_eq!(snapshot(&mut state).as_slice(), &all[..1]);
    assert_eq!(state.world.ensure_blocking(&wanted), [port]);
    // Containers follow residency directly, bells await bounded POI admission.
    assert_eq!(snapshot(&mut state).as_slice(), &all[..2]);
    refresh_pois(&mut state);
    assert_eq!(*snapshot(&mut state), *all);
}

#[test]
fn a_detached_allocator_claim_is_visible_before_the_brain_runs() {
    let mut state = test_state();
    let town = town(&mut state, "Mill");
    let composter = block(&state, "minecraft:composter", &[]);
    state.world.set_block(4, 201, 4, composter);
    refresh_pois(&mut state);
    buildings::certify(
        &mut state,
        town,
        BuildingKind::Workshop(Profession::Farmer),
        bounds([3, 200, 3], [7, 204, 7]),
    )
    .unwrap();
    let slot = villager(&mut state, [2.5, 201.0, 2.5]);
    let id = state_id(&state, slot);
    crate::settlements::bind(&mut state, town, id).unwrap();
    let name = villager_name(state.entities.row(slot).uuid);
    assert_eq!(snapshot(&mut state)[0].text, "Ферма · фермер 0/1: нет");
    // Stop at the first acquisition in the allocator's staggered 20-tick cycle.
    for _ in 0..20 {
        state.tick += 1;
        refresh_pois(&mut state);
        if state
            .entities
            .row(slot)
            .villager
            .as_ref()
            .unwrap()
            .job_site
            .is_some()
        {
            break;
        }
    }
    let resident = state.entities.row(slot).villager.as_ref().unwrap();
    assert_eq!(resident.job_site, Some(BlockPos { x: 4, y: 201, z: 4 }));
    assert_eq!(
        snapshot(&mut state)[0].text,
        format!("Ферма · фермер 1/1: {name}")
    );
    let uuid = if name == "Иван" {
        uuid::Uuid::from_u128(1)
    } else {
        uuid::Uuid::nil()
    };
    state.entities.set_uuid(slot, uuid);
    let renamed = format!("Ферма · фермер 1/1: {}", villager_name(uuid));
    assert_eq!(snapshot(&mut state)[0].text, renamed);
    let mut away = crate::entities::EntityStore::default();
    let pos = [2.5, 201.0, 2.5];
    let visiting = state.entities.transfer_to(slot, &mut away, pos, [0.0; 2]);
    assert_eq!(snapshot(&mut state)[0].text, "Ферма · фермер 0/1: нет");
    let returned = away.transfer_to(visiting, &mut state.entities, pos, [0.0; 2]);
    assert_eq!(snapshot(&mut state)[0].text, renamed);
    state.remove_entity(returned);
    assert_eq!(snapshot(&mut state)[0].text, "Ферма · фермер 0/1: нет");
}
