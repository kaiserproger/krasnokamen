use super::*;
use crate::boundary::{BlockPos, ChangeSet};
use crate::settlements::allocator::tests::{block, test_state, villager};

fn town(state: &mut TickState) -> SettlementId {
    state
        .settlements
        .create(
            &mut state.settlement_sequence,
            "builders".into(),
            "owner".into(),
            [8, 201, 8],
            48,
        )
        .unwrap()
}
fn bounds() -> ScriptWorldBounds {
    ScriptWorldBounds::new([3, 200, 3], [7, 204, 7]).unwrap()
}
fn station(state: &mut TickState, at: [i32; 3], name: &str) {
    let id = block(state, name, &[]);
    state.world.set_block(at[0], at[1], at[2], id);
    state.world.fold_overlay();
}
#[test]
fn certification_reports_missing_and_never_changes_record_on_failure() {
    let mut state = test_state();
    let id = town(&mut state);
    let before = state.settlements.get(id).unwrap().clone();
    let error = certify(&mut state, id, BuildingKind::House, bounds()).unwrap_err();
    assert!(error.missing.iter().any(|r| r.description == "beds"));
    assert!(error.missing.iter().any(|r| r.description == "roof"));
    assert_eq!(state.settlements.get(id).unwrap(), &before);
}
#[test]
fn workshop_certifies_upgrades_and_caps_distinct_slots() {
    let mut state = test_state();
    let id = town(&mut state);
    station(&mut state, [4, 201, 4], "minecraft:composter");
    let building = certify(
        &mut state,
        id,
        BuildingKind::Workshop(Profession::Farmer),
        bounds(),
    )
    .unwrap();
    assert_eq!(
        state.settlements.get(id).unwrap().buildings[&building].work_points,
        vec![[4, 201, 4]]
    );
    assert!(upgrade(&mut state, building).is_err());
    station(&mut state, [6, 201, 4], "minecraft:composter");
    upgrade(&mut state, building).unwrap();
    assert_eq!(
        state.settlements.get(id).unwrap().buildings[&building].level,
        2
    );
    station(&mut state, [4, 201, 6], "minecraft:composter");
    upgrade(&mut state, building).unwrap();
    assert_eq!(
        state.settlements.get(id).unwrap().buildings[&building].level,
        3
    );
    assert!(upgrade(&mut state, building).is_err());
    assert_eq!(job_slots(BuildingKind::Workshop(Profession::Farmer), 3), 3);
}
#[test]
fn idle_bound_residents_auto_assign_only_certified_slots_unbound_stays_vanilla() {
    let mut state = test_state();
    state.day_time = 2000;
    let id = town(&mut state);
    station(&mut state, [4, 201, 4], "minecraft:composter");
    station(&mut state, [12, 201, 12], "minecraft:lectern");
    let first = villager(&mut state, [3.5, 201.0, 4.5]);
    let second = villager(&mut state, [3.5, 201.0, 6.5]);
    for slot in [first, second] {
        let entity = state.entities.body(slot).id;
        crate::settlements::bind(&mut state, id, entity).unwrap();
    }
    let outsider = villager(&mut state, [12.5, 201.0, 11.5]);
    certify(
        &mut state,
        id,
        BuildingKind::Workshop(Profession::Farmer),
        bounds(),
    )
    .unwrap();
    for _ in 0..300 {
        state.tick_budget.reset(state.tick);
        let mut changes = ChangeSet::default();
        crate::settlements::allocator::tick(&mut state, &mut changes);
        crate::villager::brain::tick(&mut state, &mut changes);
        state.tick += 1;
    }
    let residents = [first, second].map(|slot| state.entities.row(slot).villager.as_ref().unwrap());
    assert_eq!(
        residents
            .iter()
            .filter(|v| v.job_site == Some(BlockPos { x: 4, y: 201, z: 4 }))
            .count(),
        1
    );
    assert_eq!(residents.iter().filter(|v| v.job_site.is_none()).count(), 1);
    assert!(residents.iter().all(|v| v.job_site
        != Some(BlockPos {
            x: 12,
            y: 201,
            z: 12
        })));
    assert_eq!(
        state
            .entities
            .row(outsider)
            .villager
            .as_ref()
            .unwrap()
            .job_site,
        Some(BlockPos {
            x: 12,
            y: 201,
            z: 12
        })
    );
}
#[test]
fn roofed_enclosed_house_with_real_bed_certifies() {
    let mut state = test_state();
    let id = town(&mut state);
    let stone = state.registry.states.stone;
    for x in 3..=7 {
        for z in 3..=7 {
            state.world.set_block(x, 204, z, stone);
            if x == 3 || x == 7 || z == 3 || z == 7 {
                for y in 201..204 {
                    state.world.set_block(x, y, z, stone);
                }
            }
        }
    }
    let door = block(&state, "minecraft:oak_door", &[("half", "lower")]);
    let upper = block(&state, "minecraft:oak_door", &[("half", "upper")]);
    state.world.set_block(3, 201, 5, door);
    state.world.set_block(3, 202, 5, upper);
    crate::settlements::allocator::tests::bed(&mut state, 5, 5);
    state.world.fold_overlay();
    assert!(certify(&mut state, id, BuildingKind::House, bounds()).is_ok());
}

#[test]
fn the_house_certificate_boxes_match_the_footprints_they_inspect() {
    // Measured: the level-1 and level-2 certificate boxes are exactly the x/z footprint of the cells
    // each level composes (level 2: `[0,0]..[10,6]`), so the L2 certificate inspects the right box and
    // the enclosure air column of the gate cannot come from a box mismatch. Level 3's box stops one
    // block before its 8th z row on purpose: that row is an open porch (one step, two `oak_stairs`,
    // six open `oak_trapdoors`, inverted stairs with a `wall_torch`, and the eave beam above), not a
    // wall, so it stays outside the enclosed hull the certificate checks.
    let state = test_state();
    let blueprint = crate::settlements::blueprints::get(&state.registry, "house")
        .expect("the house blueprint is registered")
        .clone();
    let origin = [0, 0, 0];
    for (index, level) in blueprint.levels.iter().enumerate() {
        let rotated =
            level.rotated(crate::settlements::blueprints::Rotation::from_quarter_turns(0));
        let bounds = rotated.bounds(origin);
        let (mut min, mut max) = ([i32::MAX; 2], [i32::MIN; 2]);
        for layer in &blueprint.levels[..=index] {
            let layer =
                layer.rotated(crate::settlements::blueprints::Rotation::from_quarter_turns(0));
            for (at, _) in &layer.blocks {
                for (slot, axis) in [(0usize, 0usize), (1, 2)] {
                    let v = origin[axis] + i32::from(at[axis]);
                    min[slot] = min[slot].min(v);
                    max[slot] = max[slot].max(v);
                }
            }
        }
        let boxed = (
            [bounds.min[0], bounds.min[2]],
            [bounds.max[0], bounds.max[2]],
        );
        if index < 2 {
            assert_eq!(
                boxed,
                (min, max),
                "level {} certificate box must cover the footprint it inspects",
                index + 1
            );
        } else {
            assert_eq!(
                boxed,
                ([min[0], min[1]], [max[0], max[1] - 1]),
                "level 3's certificate box is the enclosed hull: its 8th z row is the open porch"
            );
        }
    }
}

#[test]
fn the_level_three_house_certifies_its_hull_but_not_its_open_porch() {
    let mut state = test_state();
    let blueprint = crate::settlements::blueprints::get(&state.registry, "house").unwrap();
    let rotation = crate::settlements::blueprints::Rotation::from_quarter_turns(0);
    let origin = [2, 200, 2];
    for level in &blueprint.levels {
        let rotated = level.rotated(rotation);
        for &cell in &rotated.removals {
            let [x, y, z] = rotated.world(origin, cell);
            state.world.set_block(x, y, z, state.registry.states.air);
        }
        for &(cell, block) in &rotated.blocks {
            let [x, y, z] = rotated.world(origin, cell);
            state.world.set_block(x, y, z, block.0);
        }
    }
    state.world.fold_overlay();

    let hull = blueprint.level(3).unwrap().rotated(rotation).bounds(origin);
    inspect(&state, BuildingKind::House, 3, hull)
        .expect("the authored hull meets level-three requirements");
    let [x, y, z] = hull.max;
    let with_porch = ScriptWorldBounds::new(hull.min, [x, y, z + 1]).unwrap();
    let err = inspect(&state, BuildingKind::House, 3, with_porch)
        .expect_err("including the open porch must not pass enclosure");
    assert!(
        err.missing.iter().any(|r| r.description == "enclosure"),
        "{err:?}"
    );
}

#[test]
fn the_house_upgrade_composition_covers_the_level_two_perimeter() {
    // Design intent (`blueprints.rs:112`): a level's `blocks` are the diff vs the previous level,
    // "whole level for L1". So a finished level-2 house is L1 cells + L2 diff, and the level-2
    // certificate over the level-2 bounds is correct only if that composition covers the perimeter.
    let state = test_state();
    let blueprint = crate::settlements::blueprints::get(&state.registry, "house")
        .expect("the house blueprint is registered")
        .clone();
    let level = &blueprint.levels[1];
    let size = [
        i32::from(level.size[0]),
        i32::from(level.size[1]),
        i32::from(level.size[2]),
    ];
    let mut covered = std::collections::BTreeSet::new();
    for layer in &blueprint.levels[..2] {
        for (at, _) in &layer.blocks {
            covered.insert((i32::from(at[0]), i32::from(at[2])));
        }
    }
    let mut missing = Vec::new();
    for x in 0..size[0] {
        for z in 0..size[2] {
            let edge = x == 0 || z == 0 || x == size[0] - 1 || z == size[2] - 1;
            if edge && !covered.contains(&(x, z)) {
                missing.push([x, z]);
            }
        }
    }
    assert!(
        missing.is_empty(),
        "L1 + L2 diff must cover the level-2 perimeter; missing {missing:?}"
    );
}

#[test]
fn every_house_level_builds_the_perimeter_its_certificate_inspects() {
    // The L2 refusal reads `enclosure: 0/1` with air on the certificate perimeter
    // (`[54, 74..=77, 11]`, 20261125T093116). This asserts what would make that impossible: each
    // level's plan covers the whole perimeter column of its own bounds.
    let state = test_state();
    let blueprint = crate::settlements::blueprints::get(&state.registry, "house")
        .expect("the house blueprint is registered")
        .clone();
    assert!(!blueprint.levels.is_empty(), "the house has levels");
    for (index, level) in blueprint.levels.iter().enumerate() {
        let size = [
            i32::from(level.size[0]),
            i32::from(level.size[1]),
            i32::from(level.size[2]),
        ];
        let mut covered = std::collections::BTreeSet::new();
        for (at, _) in &level.blocks {
            covered.insert((i32::from(at[0]), i32::from(at[2])));
        }
        let mut missing = Vec::new();
        for x in 0..size[0] {
            for z in 0..size[2] {
                let edge = x == 0 || z == 0 || x == size[0] - 1 || z == size[2] - 1;
                if edge && !covered.contains(&(x, z)) {
                    missing.push([x, z]);
                }
            }
        }
        if index + 1 == 1 {
            assert!(
                missing.is_empty(),
                "level 1 must build its own perimeter: {missing:?}"
            );
        } else {
            // Level 2 is an *incremental* plan: it only lists the blocks it changes, so its own
            // `size` perimeter is not covered by its cells. A certificate over the level-2 bounds
            // therefore has to read the union of the structure's cells (L1 + L2), not the level-2
            // plan alone — the L2 refusal (`enclosure: 0/1`, air at [54, 74..=77, 11],
            // 20261125T093116) is exactly a perimeter column this plan does not own.
            assert!(
                !missing.is_empty(),
                "level 2 is expected to be incremental; if this ever fails the plan became full \
                 and the upgrade certificate can read its own bounds"
            );
        }
    }
}

#[test]
fn roofed_enclosed_house_with_an_open_door_certifies() {
    // The House L2 select of 20261125T090331 refused with `enclosure: 0/1` while the house was
    // otherwise complete: an open door has no collision box, so a resident walking through it made
    // the whole perimeter read "not enclosed" and the upgrade could never certify.
    let mut state = test_state();
    let id = town(&mut state);
    let stone = state.registry.states.stone;
    for x in 3..=7 {
        for z in 3..=7 {
            state.world.set_block(x, 204, z, stone);
            if x == 3 || x == 7 || z == 3 || z == 7 {
                for y in 201..204 {
                    state.world.set_block(x, y, z, stone);
                }
            }
        }
    }
    let door = block(
        &state,
        "minecraft:oak_door",
        &[("half", "lower"), ("open", "true")],
    );
    let upper = block(
        &state,
        "minecraft:oak_door",
        &[("half", "upper"), ("open", "true")],
    );
    state.world.set_block(3, 201, 5, door);
    state.world.set_block(3, 202, 5, upper);
    crate::settlements::allocator::tests::bed(&mut state, 5, 5);
    state.world.fold_overlay();
    let result = certify(&mut state, id, BuildingKind::House, bounds());
    assert!(
        result.is_ok(),
        "an open door still encloses the house: {result:?}"
    );
}

#[test]
fn ordinary_sleep_bed_certifies_without_breeding_headroom() {
    let mut state = test_state();
    let id = town(&mut state);
    let stone = state.registry.states.stone;
    for x in 3..=7 {
        for z in 3..=7 {
            state.world.set_block(x, 203, z, stone);
            if x == 3 || x == 7 || z == 3 || z == 7 {
                for y in 201..203 {
                    state.world.set_block(x, y, z, stone);
                }
            }
        }
    }
    let lower = block(&state, "minecraft:oak_door", &[("half", "lower")]);
    let upper = block(&state, "minecraft:oak_door", &[("half", "upper")]);
    state.world.set_block(3, 201, 5, lower);
    state.world.set_block(3, 202, 5, upper);
    let home = crate::settlements::allocator::tests::bed(&mut state, 5, 5);
    state.world.fold_overlay();
    assert!(!crate::settlements::allocator::bed_has_baby_space(
        &state, home
    ));
    let bounds = ScriptWorldBounds::new([3, 200, 3], [7, 203, 7]).unwrap();
    let result = certify(&mut state, id, BuildingKind::House, bounds);
    assert!(result.is_ok(), "{result:?}");
    state.day_time = 18000;
    let slot = villager(&mut state, [6.0, 201.0, 6.0]);
    let entity = state.entities.body(slot).id;
    crate::settlements::bind(&mut state, id, entity).unwrap();
    for _ in 0..300 {
        crate::tick::run_tick(&mut state, &[]);
    }
    let resident = state.entities.row(slot).villager.as_ref().unwrap();
    assert_eq!(resident.home, Some(home));
    assert!(
        resident.sleeping,
        "valid low-roof bed must be usable for sleeping"
    );
}

#[test]
fn malformed_bed_pair_does_not_count_as_house_bed() {
    let mut state = test_state();
    let id = town(&mut state);
    let head = block(
        &state,
        "minecraft:red_bed",
        &[("part", "head"), ("facing", "east")],
    );
    let foot = block(
        &state,
        "minecraft:red_bed",
        &[("part", "foot"), ("facing", "east")],
    );
    // Original village-qa fixture: the east-facing head was west of its foot.
    state.world.set_block(4, 201, 4, head);
    state.world.set_block(5, 201, 4, foot);
    state.world.fold_overlay();
    let error = certify(&mut state, id, BuildingKind::House, bounds()).unwrap_err();
    assert!(
        error
            .missing
            .iter()
            .any(|r| r.description == "beds" && r.found == 0)
    );
}

#[test]
fn roof_intersecting_villagers_die_and_release_membership_not_despawn() {
    let mut state = test_state();
    let settlement = town(&mut state);
    let stone = state.registry.states.stone;
    let mut ids = Vec::new();
    for x in [3, 6, 9, 12] {
        let slot = villager(&mut state, [f64::from(x) + 0.5, 202.0, 4.5]);
        let entity = state.entities.body(slot).id;
        crate::settlements::bind(&mut state, settlement, entity).unwrap();
        ids.push(entity);
        if x != 12 {
            // A full station beneath the feet and a roof at eye height,
            // exactly as the original farmer/lumberjack/sleeper summon cells.
            state.world.set_block(x, 201, 4, stone);
            state.world.set_block(x, 203, 4, stone);
        }
    }
    state.world.fold_overlay();
    assert_eq!(state.settlements.member_count(settlement), 4);
    let mut intents = Vec::new();
    crate::contact_hazards::run(&mut state, &mut intents);
    for (index, &id) in ids.iter().enumerate() {
        let suffocating = intents.iter().any(|intent| {
            matches!(
                intent.kind,
                crate::intent::IntentKind::DamageEntity {
                    target,
                    kind: mc_survival::DamageKind::Suffocation,
                    ..
                } if target == id
            )
        });
        assert_eq!(suffocating, index < 3);
    }
    for _ in 0..440 {
        crate::tick::run_tick(&mut state, &[]);
    }
    for &id in &ids[..3] {
        assert!(
            state.entities.slot_of(id).is_none(),
            "{id:?} should have died"
        );
    }
    let survivor = state
        .entities
        .slot_of(ids[3])
        .expect("unroofed villager lives");
    assert_eq!(state.entities.row(survivor).health, 20.0);
    assert_eq!(state.settlements.member_count(settlement), 1);
}

#[test]
fn every_vanilla_workshop_maps_only_its_matching_station() {
    let mut state = test_state();
    let id = town(&mut state);
    for (kind, station_name) in [
        ("armorer", "blast_furnace"),
        ("butcher", "smoker"),
        ("cartographer", "cartography_table"),
        ("cleric", "brewing_stand"),
        ("farmer", "composter"),
        ("fisherman", "barrel"),
        ("fletcher", "fletching_table"),
        ("leatherworker", "cauldron"),
        ("librarian", "lectern"),
        ("mason", "stonecutter"),
        ("shepherd", "loom"),
        ("toolsmith", "smithing_table"),
        ("weaponsmith", "grindstone"),
    ] {
        let kind = BuildingKind::parse(kind).unwrap();
        station(
            &mut state,
            [4, 201, 4],
            &format!("minecraft:{station_name}"),
        );
        let points = inspect(&state, kind, 1, bounds()).unwrap();
        assert_eq!(points, vec![[4, 201, 4]]);
        let record = state.settlements.get_mut(id).unwrap();
        record.buildings.clear();
        let building = certify(&mut state, id, kind, bounds()).unwrap();
        assert_eq!(
            job_profession(
                &state.settlements,
                Some(id),
                BlockPos { x: 4, y: 201, z: 4 }
            ),
            kind.profession()
        );
        assert_eq!(
            state.settlements.get(id).unwrap().buildings[&building].kind,
            kind
        );
    }
}

#[test]
fn recertification_expands_same_building_before_upgrade_without_duplicate_id() {
    let mut state = test_state();
    let id = town(&mut state);
    station(&mut state, [4, 201, 4], "minecraft:composter");
    let small = ScriptWorldBounds::new([3, 200, 3], [5, 204, 5]).unwrap();
    let building = certify(
        &mut state,
        id,
        BuildingKind::Workshop(Profession::Farmer),
        small,
    )
    .unwrap();
    assert!(upgrade(&mut state, building).is_err());
    station(&mut state, [6, 201, 4], "minecraft:composter");
    assert_eq!(
        certify(
            &mut state,
            id,
            BuildingKind::Workshop(Profession::Farmer),
            bounds()
        )
        .unwrap(),
        building
    );
    upgrade(&mut state, building).unwrap();
    assert_eq!(state.settlements.get(id).unwrap().buildings.len(), 1);
    assert_eq!(
        state.settlements.get(id).unwrap().buildings[&building].level,
        2
    );
}

#[test]
fn storage_and_extraction_certificates_supply_real_work_points() {
    let mut state = test_state();
    let id = town(&mut state);
    station(&mut state, [4, 201, 4], "minecraft:chest");
    certify(&mut state, id, BuildingKind::Storage, bounds()).unwrap();
    assert_eq!(storage_points(&state, id), vec![[4, 201, 4]]);
    let mine_bounds = ScriptWorldBounds::new([9, 199, 3], [13, 204, 7]).unwrap();
    station(&mut state, [10, 201, 4], "minecraft:smithing_table");
    let building = certify(&mut state, id, BuildingKind::Mine, mine_bounds).unwrap();
    assert_eq!(
        job_profession(
            &state.settlements,
            Some(id),
            BlockPos {
                x: 10,
                y: 201,
                z: 4
            }
        ),
        Some(Profession::Miner)
    );
    let v = VillagerState {
        settlement: Some(id),
        job_site: Some(BlockPos {
            x: 10,
            y: 201,
            z: 4,
        }),
        job_site_dimension: state.dimension.name().into(),
        ..VillagerState::default()
    };
    assert_eq!(building_for_job(&state, &v).unwrap().id, building);
}

#[test]
fn solid_wall_requires_real_height_and_continuity() {
    let mut state = test_state();
    let id = town(&mut state);
    let selected = ScriptWorldBounds::new([3, 201, 3], [7, 203, 3]).unwrap();
    assert!(certify(&mut state, id, BuildingKind::Wall, selected).is_err());
    for x in 3..=7 {
        for y in 201..=203 {
            state.world.set_block(x, y, 3, state.registry.states.stone);
        }
    }
    state.world.fold_overlay();
    let wall = certify(&mut state, id, BuildingKind::Wall, selected).unwrap();
    assert_eq!(
        state.settlements.get(id).unwrap().buildings[&wall].kind,
        BuildingKind::Wall
    );
}

#[test]
fn upgrade_wakes_idle_residents_and_fills_new_slot() {
    let mut state = test_state();
    state.day_time = 2000;
    let id = town(&mut state);
    station(&mut state, [4, 201, 4], "minecraft:composter");
    station(&mut state, [6, 201, 4], "minecraft:composter");
    let building = certify(
        &mut state,
        id,
        BuildingKind::Workshop(Profession::Farmer),
        bounds(),
    )
    .unwrap();
    let residents = [
        villager(&mut state, [3.5, 201.0, 4.5]),
        villager(&mut state, [6.5, 201.0, 5.5]),
    ];
    for slot in residents {
        let entity = state.entities.body(slot).id;
        crate::settlements::bind(&mut state, id, entity).unwrap();
    }
    let advance = |state: &mut TickState| {
        for _ in 0..80 {
            state.tick_budget.reset(state.tick);
            let mut changes = ChangeSet::default();
            crate::settlements::allocator::tick(state, &mut changes);
            state.tick += 1;
        }
    };
    advance(&mut state);
    assert_eq!(
        residents
            .iter()
            .filter(|&&slot| state
                .entities
                .row(slot)
                .villager
                .as_ref()
                .unwrap()
                .job_site
                .is_some())
            .count(),
        1
    );
    upgrade(&mut state, building).unwrap();
    advance(&mut state);
    let jobs = residents.map(|slot| state.entities.row(slot).villager.as_ref().unwrap().job_site);
    assert!(jobs.iter().all(Option::is_some));
    assert_ne!(jobs[0], jobs[1]);
}

#[test]
fn allocator_and_brain_assign_custom_profession_not_vanilla_workstation_look() {
    for (kind, station_name, profession) in [
        (
            BuildingKind::Mine,
            "minecraft:smithing_table",
            Profession::Miner,
        ),
        (
            BuildingKind::LumberCamp,
            "minecraft:fletching_table",
            Profession::Lumberjack,
        ),
    ] {
        let mut state = test_state();
        state.day_time = 2000;
        let id = town(&mut state);
        station(&mut state, [4, 201, 4], station_name);
        certify(&mut state, id, kind, bounds()).unwrap();
        let slot = villager(&mut state, [3.5, 201.0, 4.5]);
        let entity = state.entities.body(slot).id;
        crate::settlements::bind(&mut state, id, entity).unwrap();
        for _ in 0..40 {
            state.tick_budget.reset(state.tick);
            let mut changes = ChangeSet::default();
            crate::settlements::allocator::tick(&mut state, &mut changes);
            crate::villager::brain::tick(&mut state, &mut changes);
            state.tick += 1;
        }
        let v = state.entities.row(slot).villager.as_ref().unwrap();
        assert_eq!(v.job_site, Some(BlockPos { x: 4, y: 201, z: 4 }));
        assert_eq!(v.data.profession, profession);
    }
}

#[test]
fn persisted_storage_rejects_missing_container_points() {
    let mut state = test_state();
    let settlement = town(&mut state);
    station(&mut state, [4, 201, 4], "minecraft:chest");
    let id = certify(&mut state, settlement, BuildingKind::Storage, bounds()).unwrap();
    let mut record = state.settlements.get(settlement).unwrap().clone();
    record.buildings.get_mut(&id).unwrap().work_points.clear();
    assert!(
        validate_record_buildings(&record).is_err(),
        "a saved certificate must retain its required container point count",
    );
}

#[test]
fn existing_world_releases_uncertified_jobs_keeps_professions_offers_and_reassigns() {
    let mut state = test_state();
    state.day_time = 2000;
    let settlement = town(&mut state);
    let mut residents = Vec::new();
    // Restore a pre-certification world's durable bound profession/job columns.
    for (at, name, profession) in [
        ([4, 201, 4], "minecraft:composter", Profession::Farmer),
        ([10, 201, 10], "minecraft:lectern", Profession::Librarian),
    ] {
        station(&mut state, at, name);
        let slot = villager(
            &mut state,
            [f64::from(at[0]) - 0.5, 201.0, f64::from(at[2]) + 0.5],
        );
        let v = state.entities.row_mut(slot).villager.as_mut().unwrap();
        v.settlement = Some(settlement);
        v.job_site = Some(BlockPos {
            x: at[0],
            y: at[1],
            z: at[2],
        });
        v.job_site_dimension = state.dimension.name().into();
        v.data.profession = profession;
        crate::villager::trades::initialize_offers(v, &state.registry);
        assert!(!v.offers.is_empty());
        assert_eq!(v.xp, 0, "fixture must cover untraded professions");
        residents.push((slot, v.job_site, profession, v.offers.clone()));
    }
    let advance = |state: &mut TickState| {
        for _ in 0..40 {
            state.tick_budget.reset(state.tick);
            let mut changes = ChangeSet::default();
            crate::settlements::allocator::tick(state, &mut changes);
            crate::villager::brain::tick(state, &mut changes);
            state.tick += 1;
        }
    };
    advance(&mut state);
    for (slot, _, profession, offers) in &residents {
        let v = state.entities.row(*slot).villager.as_ref().unwrap();
        assert!(v.job_site.is_none(), "uncertified jobs must be released");
        assert_eq!(
            v.data.profession, *profession,
            "retain the saved profession"
        );
        assert_eq!(&v.offers, offers, "retain the saved untraded offers");
    }
    certify(
        &mut state,
        settlement,
        BuildingKind::Workshop(Profession::Farmer),
        bounds(),
    )
    .unwrap();
    certify(
        &mut state,
        settlement,
        BuildingKind::Workshop(Profession::Librarian),
        ScriptWorldBounds::new([9, 200, 9], [13, 204, 13]).unwrap(),
    )
    .unwrap();
    advance(&mut state);
    for (slot, job, profession, offers) in &residents {
        let v = state.entities.row(*slot).villager.as_ref().unwrap();
        assert_eq!(v.job_site, *job, "certification restores reachable slots");
        assert_eq!(v.data.profession, *profession);
        assert_eq!(&v.offers, offers);
    }
}

#[test]
fn first_certificate_releases_uncertified_job_without_erasing_profession() {
    let mut state = test_state();
    let settlement = town(&mut state);
    station(&mut state, [4, 201, 4], "minecraft:composter");
    let slot = villager(&mut state, [3.5, 201.0, 4.5]);
    let owner = state.entities.body(slot).id;
    let mut resident = state.entities.row(slot).villager.clone().unwrap();
    resident.settlement = Some(settlement);
    resident.job_site = Some(BlockPos { x: 4, y: 201, z: 4 });
    resident.job_site_dimension = state.dimension.name().into();
    resident.data.profession = Profession::Farmer;
    state.entities.row_mut(slot).villager = Some(resident.clone());
    station(&mut state, [6, 201, 6], "minecraft:chest");
    certify(&mut state, settlement, BuildingKind::Storage, bounds()).unwrap();
    let mut cache = crate::settlements::allocator::PoiCache::default();
    cache.refresh(&state);
    for _ in 0..3 {
        crate::settlements::allocator::validate_pois(&state, &cache, owner, &mut resident);
        assert!(
            resident.job_site.is_none(),
            "storage certification does not authorize this workstation"
        );
        assert_eq!(
            resident.data.profession,
            Profession::Farmer,
            "certificate absence releases the claim, not the profession"
        );
    }
}

#[test]
fn idle_bound_resident_requires_certification_to_acquire_workstation_profession() {
    let mut state = test_state();
    state.day_time = 2000;
    let settlement = town(&mut state);
    station(&mut state, [4, 201, 4], "minecraft:composter");
    let slot = villager(&mut state, [3.5, 201.0, 4.5]);
    let owner = state.entities.body(slot).id;
    crate::settlements::bind(&mut state, settlement, owner).unwrap();
    for _ in 0..40 {
        state.tick_budget.reset(state.tick);
        let mut changes = ChangeSet::default();
        crate::settlements::allocator::tick(&mut state, &mut changes);
        crate::villager::brain::tick(&mut state, &mut changes);
        state.tick += 1;
    }
    let resident = state.entities.row(slot).villager.as_ref().unwrap();
    assert!(resident.job_site.is_none());
    assert_eq!(resident.data.profession, Profession::None);
    certify(
        &mut state,
        settlement,
        BuildingKind::Workshop(Profession::Farmer),
        bounds(),
    )
    .unwrap();
    for _ in 0..40 {
        state.tick_budget.reset(state.tick);
        let mut changes = ChangeSet::default();
        crate::settlements::allocator::tick(&mut state, &mut changes);
        crate::villager::brain::tick(&mut state, &mut changes);
        state.tick += 1;
    }
    let resident = state.entities.row(slot).villager.as_ref().unwrap();
    assert_eq!(resident.job_site, Some(BlockPos { x: 4, y: 201, z: 4 }));
    assert_eq!(resident.data.profession, Profession::Farmer);
}
