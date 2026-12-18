//! Break-it regressions on settlement claims (BreakIssue1x11): a workstation
//! moved inside its certified building keeps the job (F2), and a resident
//! never holds an open-air bed it will not sleep in (F4): not by acquisition,
//! not as a breeding spare bed, not after its roof is removed, not from a
//! claim recorded before the rule.
use super::tests::{bed, block, test_state, villager};
use crate::boundary::{BlockPos, ChangeSet};
use crate::entities::EntitySlot;
use crate::settlements::SettlementId;
use crate::settlements::buildings::{BuildingKind, certify};
use crate::tick::TickState;
use mc_villager::VillagerProfession as Profession;

fn step(state: &mut TickState) {
    state.tick_budget.reset(state.tick);
    let mut changes = ChangeSet::default();
    super::tick(state, &mut changes);
    crate::villager::brain::tick(state, &mut changes);
    state.tick += 1;
}

fn settlement(state: &mut TickState) -> SettlementId {
    state
        .settlements
        .create(
            &mut state.settlement_sequence,
            "qa".into(),
            "owner".into(),
            [8, 201, 8],
            48,
        )
        .unwrap()
}

fn bound_villager(state: &mut TickState, id: SettlementId, pos: [f64; 3]) -> EntitySlot {
    let slot = villager(state, pos);
    let entity = state.entities.body(slot).id;
    crate::settlements::bind(state, id, entity).unwrap();
    slot
}

fn home(state: &TickState, slot: EntitySlot) -> Option<BlockPos> {
    state.entities.row(slot).villager.as_ref().unwrap().home
}

fn roof(state: &mut TickState, bed: BlockPos, block: u32) {
    state.world.set_block(bed.x, bed.y + 3, bed.z, block);
    state.world.fold_overlay();
}

#[test]
fn bed_shelter_needs_collision_above_the_head_in_the_live_column() {
    let mut state = test_state();
    let head = bed(&mut state, 15, 3);
    let top = state.world.geometry().max_y() - 1;
    let glass = block(&state, "minecraft:glass", &[]);
    let torch = block(&state, "minecraft:torch", &[]);
    state.world.set_block(head.x - 1, top, head.z, glass);
    state.world.set_block(head.x, head.y + 1, head.z, torch);
    state.world.fold_overlay();
    let sheltered = |state: &TickState| super::roofed(&state.world, &state.registry, head);
    assert!(
        !sheltered(&state),
        "neither the foot's roof nor a torch shelters the head"
    );

    state.world.set_block(head.x, top, head.z, glass);
    assert!(sheltered(&state), "unfolded glass is already a roof");
    state.world.fold_overlay();
    assert!(
        sheltered(&state),
        "a transparent roof at build height counts"
    );
    state
        .world
        .set_block(head.x, top, head.z, state.registry.states.air);
    assert!(!sheltered(&state), "an unfolded removal opens the column");
    state.world.fold_overlay();
    assert!(
        !sheltered(&state),
        "adjacent glass must not shelter the head"
    );
}

#[test]
fn breeding_spare_bed_of_a_resident_is_never_an_open_air_bed() {
    let mut state = test_state();
    state.day_time = 6000;
    let open_air = bed(&mut state, 12, 12);
    let roofed = bed(&mut state, 12, 4);
    let stone = state.registry.states.stone;
    roof(&mut state, roofed, stone);
    let id = settlement(&mut state);
    let resident = bound_villager(&mut state, id, [8.5, 201.0, 8.5]);
    for _ in 0..60 {
        step(&mut state);
    }
    assert_eq!(home(&state, resident), Some(roofed));
    // free_bed is the breeding spare bed and the newborn's home.
    state.tick_budget.reset(state.tick);
    let mut cache = std::mem::take(&mut state.villager_pois);
    let mut path = Vec::new();
    let spare = super::free_bed(&mut state, &mut cache, resident, &mut path);
    state.villager_pois = cache;
    assert_ne!(spare, Some(open_air), "a resident's spare bed is roofed");
    assert_eq!(spare, None);
}

#[test]
fn breeding_spare_bed_needs_no_headroom_like_vanilla() {
    // VillagerMakeLove.takeVacantBed takes any reachable home POI; a certified
    // low-roof house must still provide a breeding bed.
    let mut state = test_state();
    state.day_time = 6000;
    let home_bed = bed(&mut state, 12, 4);
    let low = bed(&mut state, 12, 12);
    let stone = state.registry.states.stone;
    roof(&mut state, home_bed, stone);
    state.world.set_block(low.x, low.y + 2, low.z, stone);
    state.world.fold_overlay();
    assert!(
        !crate::settlements::allocator::bed_has_baby_space(&state, low),
        "the fixture bed has no baby headroom"
    );
    let id = settlement(&mut state);
    let resident = bound_villager(&mut state, id, [10.5, 201.0, 4.5]);
    for _ in 0..60 {
        step(&mut state);
    }
    assert_eq!(home(&state, resident), Some(home_bed));
    state.tick_budget.reset(state.tick);
    let mut cache = std::mem::take(&mut state.villager_pois);
    let mut path = Vec::new();
    let spare = super::free_bed(&mut state, &mut cache, resident, &mut path);
    state.villager_pois = cache;
    assert_eq!(spare, Some(low), "a low-roof bed is a valid breeding bed");
}

#[test]
fn removing_the_roof_releases_a_residents_bed() {
    let mut state = test_state();
    state.day_time = 6000;
    let bed = bed(&mut state, 12, 12);
    let stone = state.registry.states.stone;
    roof(&mut state, bed, stone);
    let id = settlement(&mut state);
    let resident = bound_villager(&mut state, id, [8.5, 201.0, 8.5]);
    for _ in 0..60 {
        step(&mut state);
    }
    assert_eq!(home(&state, resident), Some(bed));
    let air = state.registry.states.air;
    roof(&mut state, bed, air);
    for _ in 0..5 {
        step(&mut state);
    }
    assert_eq!(home(&state, resident), None, "an open-air bed is released");
    assert!(
        !state
            .villager_pois
            .homes
            .get(&bed)
            .is_some_and(|owners| owners.contains(&state.entities.body(resident).id))
    );
}

#[test]
fn open_air_claim_recorded_before_the_rule_is_released_on_load() {
    let mut state = test_state();
    state.day_time = 6000;
    let bed = bed(&mut state, 12, 12);
    state.world.fold_overlay();
    let id = settlement(&mut state);
    let resident = bound_villager(&mut state, id, [8.5, 201.0, 8.5]);
    // The loaded row carries the old claim; the first allocator pass hydrates it.
    let dimension = state.dimension.name().to_owned();
    let v = state.entities.row_mut(resident).villager.as_mut().unwrap();
    v.home = Some(bed);
    v.home_dimension = dimension;
    for _ in 0..5 {
        step(&mut state);
    }
    assert_eq!(home(&state, resident), None);
}

#[test]
fn workstation_moved_inside_its_certified_workshop_keeps_the_job() {
    let mut state = test_state();
    state.day_time = 3000;
    let composter = block(&state, "minecraft:composter", &[]);
    state.world.set_block(4, 201, 4, composter);
    state.world.fold_overlay();
    let id = settlement(&mut state);
    let workshop = certify(
        &mut state,
        id,
        BuildingKind::Workshop(Profession::Farmer),
        mc_script::ScriptWorldBounds::new([3, 200, 3], [7, 204, 7]).unwrap(),
    )
    .unwrap();
    let slot = bound_villager(&mut state, id, [2.5, 201.0, 2.5]);
    for _ in 0..400 {
        step(&mut state);
    }
    let v = state.entities.row(slot).villager.as_ref().unwrap();
    assert_eq!(v.job_site, Some(BlockPos { x: 4, y: 201, z: 4 }));
    assert_eq!(v.data.profession, Profession::Farmer);

    // The player moves the composter two blocks within the same workshop.
    let air = state.registry.states.air;
    state.world.set_block(4, 201, 4, air);
    state.world.set_block(4, 201, 6, composter);
    state.world.fold_overlay();
    let moved = BlockPos { x: 4, y: 201, z: 6 };
    // A resident already within reach of the new composter can take the
    // profession again in this same tick. Check the release at its owner.
    state.tick_budget.reset(state.tick);
    let mut changes = ChangeSet::default();
    super::tick(&mut state, &mut changes);
    let released = state.entities.row(slot).villager.as_ref().unwrap();
    assert_eq!(
        released.data.profession,
        Profession::None,
        "breaking the old composter ends the novice's job"
    );
    assert_ne!(released.job_site, Some(BlockPos { x: 4, y: 201, z: 4 }));
    crate::villager::brain::tick(&mut state, &mut changes);
    state.tick += 1;
    for _ in 1..800 {
        let v = state.entities.row(slot).villager.as_ref().unwrap();
        if v.job_site == Some(moved) && v.data.profession == Profession::Farmer {
            break;
        }
        step(&mut state);
    }
    let v = state.entities.row(slot).villager.as_ref().unwrap();
    assert_eq!(
        v.job_site,
        Some(moved),
        "the jobless resident claims the re-placed composter in its work period"
    );
    assert_eq!(v.data.profession, Profession::Farmer);
    assert_eq!(
        state.settlements.get(id).unwrap().buildings[&workshop].work_points,
        vec![[4, 201, 6]],
        "the certified slot follows its station"
    );
}

#[test]
fn bound_resident_leaves_an_open_air_bed_to_a_villager_that_sleeps_in_it() {
    let mut state = test_state();
    state.day_time = 18_000;
    let open_air = bed(&mut state, 12, 12);
    state.world.fold_overlay();
    let id = settlement(&mut state);
    // A homeless resident searches first: it shelters at night, so an
    // open-air bed would stay its unused claim forever.
    let resident = bound_villager(&mut state, id, [2.5, 201.0, 2.5]);
    for _ in 0..60 {
        step(&mut state);
    }
    assert_eq!(
        state.entities.row(resident).villager.as_ref().unwrap().home,
        None,
        "a resident claims only a bed it sleeps in"
    );
    let vanilla = villager(&mut state, [10.5, 201.0, 14.5]);
    let mut slept = false;
    for _ in 0..3000 {
        step(&mut state);
        if state
            .entities
            .row(vanilla)
            .villager
            .as_ref()
            .unwrap()
            .sleeping
        {
            slept = true;
            break;
        }
    }
    let v = state.entities.row(vanilla).villager.as_ref().unwrap();
    assert_eq!(
        v.home,
        Some(open_air),
        "the unbound villager claims the free bed"
    );
    assert!(slept, "and sleeps in it at night");
    assert_eq!(
        state.entities.row(resident).villager.as_ref().unwrap().home,
        None
    );
}
