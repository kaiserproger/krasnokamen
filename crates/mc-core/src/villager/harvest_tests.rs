use super::harvest;
use crate::boundary::{BlockPos, ChangeSet};
use crate::settlements::buildings::{self, BuildingKind};
use mc_villager::{Activity, VillagerProfession};

type Farm = (
    crate::tick::TickState,
    crate::entities::EntitySlot,
    Box<super::VillagerState>,
);

fn fixture() -> Farm {
    fixture_with_extent(14)
}

fn fixture_with_extent(extent: i32) -> Farm {
    let (mut state, slot, mut v) =
        super::mining_tests::fixture(BuildingKind::Workshop(VillagerProfession::Farmer));
    let settlement = v.settlement.unwrap();
    state
        .settlements
        .get_mut(settlement)
        .unwrap()
        .buildings
        .clear();
    let composter = super::mining_tests::block(&state, "composter");
    // The certified work point is one cell off the spawn: a workstation inside
    // the farmer's own cell is a solid block, so no route could ever start.
    let work_point = BlockPos { x: 2, y: 201, z: 2 };
    state.world.set_block(3, 201, 3, state.registry.states.air);
    state
        .world
        .set_block(work_point.x, work_point.y, work_point.z, composter);
    buildings::certify(
        &mut state,
        settlement,
        BuildingKind::Workshop(VillagerProfession::Farmer),
        mc_script::ScriptWorldBounds::new([1, 200, 1], [extent, 203, extent]).unwrap(),
    )
    .unwrap();
    v.job_site = Some(work_point);
    v.data.profession = VillagerProfession::Farmer;
    state.entities.set_ground(slot, true);
    state.world.fold_overlay();
    state.tickets.insert(
        "farm-test".into(),
        (crate::boundary::ChunkPos { x: 0, z: 0 }, 0),
    );
    state.refresh_active_chunks(0);
    (state, slot, v)
}

fn crop(state: &mut crate::tick::TickState, x: i32, z: i32) -> u32 {
    let farmland = super::mining_tests::block(state, "farmland");
    let mature =
        crate::settlements::allocator::tests::block(state, "minecraft:carrots", &[("age", "7")]);
    state.world.set_block(x, 200, z, farmland);
    state.world.set_block(x, 201, z, mature);
    mature
}

#[test]
fn test_acceleration_scales_native_crop_yield() {
    for (factor, expected) in [(1.0, 3), (4.0, 12)] {
        let (mut state, slot, mut v) = fixture();
        state.test_acceleration.gathering_yield = factor;
        crop(&mut state, 12, 3);
        state.world.fold_overlay();
        state.entities.set_pos(slot, [12.5, 201.0, 3.5]);
        let mut changes = ChangeSet::default();
        for _ in 0..20 {
            harvest::work(&mut state, slot, &mut v, &mut changes);
            state.tick += 40;
            if !changes.blocks.is_empty() {
                break;
            }
        }
        assert_eq!(changes.blocks.len(), 1);
        assert_eq!(
            v.inventory
                .iter()
                .flatten()
                .map(|stack| stack.count)
                .sum::<i32>(),
            expected
        );
    }
}

#[test]
fn synthetic_resident_farmer_replants_accessible_crop_despite_a_closer_blocked_one() {
    for decoy in [false, true] {
        let (mut state, slot, worker) = fixture();
        let ripe = crop(&mut state, 3, 8);
        let young = crate::settlements::allocator::tests::block(
            &state,
            "minecraft:carrots",
            &[("age", "0")],
        );
        let carrot = harvest::item_id(&state, "carrot").unwrap();
        // A one-block-high space over the central crop: no adult can stand
        // there or on a neighbouring block. The open row is five blocks away.
        for x in 4..=8 {
            for z in 1..=5 {
                state
                    .world
                    .set_block(x, 202, z, state.registry.states.stone);
            }
        }
        if decoy {
            crop(&mut state, 6, 3);
        }
        state.entities.row_mut(slot).villager = Some(worker);
        state.world.fold_overlay();
        let mut reaped = None;
        let mut work = 0;
        let mut blocked = 0;
        let mut failed = 0;
        for t in 1..=720 {
            let _ = crate::tick::run_tick(&mut state, &[]);
            let v = state.entities.row(slot).villager.as_ref().unwrap();
            work += usize::from(v.activity == Activity::Work);
            if harvest::target(v) == Some(BlockPos { x: 6, y: 201, z: 3 }) {
                blocked += 1;
                failed += usize::from(v.navigation_search_failed);
            }
            if state.world.block_at(3, 201, 8) == Some(young)
                && v.inventory
                    .iter()
                    .flatten()
                    .any(|s| s.item_id == carrot && s.count > 0)
            {
                reaped = Some(t);
                break;
            }
        }
        let open = state.world.block_at(3, 201, 8);
        let covered = state.world.block_at(6, 201, 3);
        let pos = state.entities.pos(slot);
        println!(
            "PLOT decoy={decoy} work={work} chosen_covered={blocked} failed={failed} pos={pos:?} replanted={reaped:?} open={open:?} covered={covered:?}"
        );
        assert!(work > 0, "worker did not enter its shift");
        if decoy {
            assert_eq!(covered, Some(ripe), "harvested through a solid roof");
        }
        assert!(
            reaped.is_some(),
            "reachable crop stayed unharvested: decoy={decoy}, selected inaccessible crop {blocked} ticks"
        );
    }
}

fn carried(v: &super::VillagerState, item: u32) -> i32 {
    v.inventory
        .iter()
        .flatten()
        .filter(|stack| stack.item_id == item)
        .map(|stack| stack.count)
        .sum()
}

#[test]
fn certified_farmer_moves_on_when_navigation_arrives_outside_harvest_reach() {
    let (mut state, slot, worker) = fixture_with_extent(5);
    // Both raised crops are one cell away on each axis. The first wins
    // the sweep tie and the ordinary proximity route succeeds with no
    // steps, but the body is 2.099 blocks from it and 1.416 from the other.
    let start = [4.69, 201.0, 4.91];
    state.entities.set_pos(slot, start);
    let first = BlockPos { x: 3, y: 202, z: 3 };
    let farmland = super::mining_tests::block(&state, "farmland");
    let ripe =
        crate::settlements::allocator::tests::block(&state, "minecraft:carrots", &[("age", "7")]);
    let young =
        crate::settlements::allocator::tests::block(&state, "minecraft:carrots", &[("age", "0")]);
    let carrot = harvest::item_id(&state, "carrot").unwrap();
    for n in [3, 5] {
        state.world.set_block(n, 201, n, farmland);
        state.world.set_block(n, 202, n, ripe);
    }
    state.entities.row_mut(slot).villager = Some(worker);
    state.world.fold_overlay();
    let (mut still, mut failed, mut reaped) = (0, 0, None);
    for t in 1..=400 {
        let _ = crate::tick::run_tick(&mut state, &[]);
        let v = state.entities.row(slot).villager.as_ref().unwrap();
        if v.activity == Activity::Work
            && v.navigation_target == Some(first)
            && harvest::target(v) == Some(first)
        {
            failed += usize::from(v.navigation_search_failed);
            still += usize::from(v.navigation_path.is_empty() && state.entities.pos(slot) == start);
        }
        if state.world.block_at(5, 202, 5) == Some(young) && carried(v, carrot) == 3 {
            reaped = Some(t);
            break;
        }
    }
    let pos = state.entities.pos(slot);
    let distance = |n| crate::tick::navigation::distance(start, [n, 202.0, n]).sqrt();
    println!(
        "PLOT arrived distances={:.3}/{:.3} still={still} failed={failed} pos={pos:?} replanted={reaped:?}",
        distance(3.5),
        distance(5.5)
    );
    assert!(still > 0, "expected a stationary proximity arrival");
    assert_eq!(failed, 0, "this is not a failed path search");
    assert_eq!(
        state.world.block_at(3, 202, 3),
        Some(ripe),
        "out-of-reach crop was consumed"
    );
    assert!(
        reaped.is_some(),
        "arrival pinned the farmer beside a reachable crop"
    );
}

#[test]
fn certified_farmer_skips_multiple_walled_crops_then_returns_when_open() {
    let (mut state, slot, worker) = fixture_with_extent(5);
    let ripe = crop(&mut state, 5, 3);
    crop(&mut state, 5, 4);
    crop(&mut state, 1, 5);
    let young =
        crate::settlements::allocator::tests::block(&state, "minecraft:carrots", &[("age", "0")]);
    let carrot = harvest::item_id(&state, "carrot").unwrap();
    // The nearest crop is exactly two blocks away, but its ray crosses stone.
    for z in 0..16 {
        for y in 201..=203 {
            state.world.set_block(4, y, z, state.registry.states.stone);
        }
    }
    state.entities.row_mut(slot).villager = Some(worker);
    state.world.fold_overlay();
    let mut reaped = None;
    for t in 1..=480 {
        let _ = crate::tick::run_tick(&mut state, &[]);
        let v = state.entities.row(slot).villager.as_ref().unwrap();
        assert_eq!(
            state.world.block_at(5, 201, 3),
            Some(ripe),
            "harvested through stone at tick {t}"
        );
        assert_eq!(state.world.block_at(5, 201, 4), Some(ripe));
        if state.world.block_at(1, 201, 5) == Some(young) {
            assert_eq!(carried(v, carrot), 3);
            reaped = Some(t);
            break;
        }
    }
    assert!(reaped.is_some(), "two blocked crops starved the open row");
    for y in 201..=203 {
        state.world.set_block(4, y, 3, state.registry.states.air);
    }
    state.world.fold_overlay();
    for t in 1..=480 {
        let _ = crate::tick::run_tick(&mut state, &[]);
        let v = state.entities.row(slot).villager.as_ref().unwrap();
        if [3, 4]
            .into_iter()
            .any(|z| state.world.block_at(5, 201, z) == Some(young))
        {
            assert_eq!(carried(v, carrot), 6);
            println!("PLOT wall open_row={reaped:?} after_opening={t} carrots=6");
            return;
        }
    }
    panic!("the next harvest must reconsider the reopened row");
}

#[test]
fn certified_farmer_rechecks_stance_and_ray_at_the_harvest_deadline() {
    for obstruction in ["roof", "water", "gap"] {
        let (mut state, slot, mut worker) = fixture_with_extent(5);
        let ripe = crop(&mut state, 4, 3);
        let carrot = harvest::item_id(&state, "carrot").unwrap();
        let mut changes = ChangeSet::default();
        harvest::work(&mut state, slot, &mut worker, &mut changes);
        assert_eq!(
            harvest::target(&worker),
            Some(BlockPos { x: 4, y: 201, z: 3 })
        );
        let (x, y, block) = match obstruction {
            "roof" => (4, 202, state.registry.states.stone),
            "water" => (3, 201, super::mining_tests::block(&state, "water")),
            _ => (3, 200, state.registry.states.air),
        };
        let original = state.world.block_at(x, y, 3).unwrap();
        state.world.set_block(x, y, 3, block);
        state.tick += 40;
        harvest::work(&mut state, slot, &mut worker, &mut changes);
        assert_eq!(state.world.block_at(4, 201, 3), Some(ripe), "{obstruction}");
        assert!(changes.blocks.is_empty(), "{obstruction}");
        assert_eq!(carried(&worker, carrot), 0, "{obstruction}");
        state.world.set_block(x, y, 3, original);
        state.tick += 40;
        harvest::work(&mut state, slot, &mut worker, &mut changes);
        assert_eq!(changes.blocks.len(), 1, "{obstruction}");
        assert_eq!(carried(&worker, carrot), 3, "{obstruction}");
    }
}

#[test]
fn certified_farmer_keeps_the_crop_across_path_budget_prefixes_and_a_long_detour() {
    use crate::tick_budget::{Consumer, Kind};
    let (mut state, slot, worker) = fixture();
    let goal = BlockPos {
        x: 12,
        y: 201,
        z: 3,
    };
    crop(&mut state, goal.x, goal.z);
    let carrot = harvest::item_id(&state, "carrot").unwrap();
    let young =
        crate::settlements::allocator::tests::block(&state, "minecraft:carrots", &[("age", "0")]);
    // The dry way round the end is much longer than the direct approach.
    for z in 0..14 {
        for y in 201..=203 {
            state.world.set_block(4, y, z, state.registry.states.stone);
        }
    }
    state.world.fold_overlay();
    state.entities.row_mut(slot).villager = Some(worker);
    let (mut chosen, mut waiting, mut prefix, mut walked) = (false, 0, false, 0);
    for t in 1..=1400 {
        state.tick_budget.reset(state.tick);
        let mut changes = ChangeSet::default();
        crate::settlements::allocator::tick(&mut state, &mut changes);
        // One node admits the start but cannot expand the next step. Two
        // nodes can yield a short prefix. Neither completes the approach.
        let limited = waiting < 240;
        if limited {
            for dimension in crate::dimensions::Dimension::ALL {
                for consumer in [Consumer::Allocator, Consumer::Brain] {
                    state.tick_budget.finish(dimension, consumer);
                }
            }
            let available = state.tick_budget.remaining(Kind::PathNode);
            let nodes = if waiting < 160 { 1 } else { 2 };
            assert!(state.tick_budget.try_charge(
                state.dimension,
                Consumer::Brain,
                Kind::PathNode,
                available - nodes,
            ));
        }
        let before = state.entities.pos(slot);
        super::brain::tick(&mut state, &mut changes);
        let v = state.entities.row(slot).villager.as_ref().unwrap();
        if state.world.block_at(goal.x, goal.y, goal.z) == Some(young) {
            println!("PLOT detour waiting={waiting} prefix={prefix} moving={walked} replanted={t}");
            assert_eq!(carried(v, carrot), 3);
            assert!(prefix && walked > 120);
            return;
        }
        chosen |= harvest::target(v) == Some(goal);
        if chosen {
            assert_eq!(
                harvest::target(v),
                Some(goal),
                "lost a live approach on tick {t}"
            );
            if limited {
                waiting += 1;
                prefix |= !v.navigation_path.is_empty() && v.navigation_target == Some(goal);
            } else if before != state.entities.pos(slot) {
                walked += 1;
            }
        }
        state.tick += 1;
    }
    panic!(
        "no detour harvest: waiting={waiting} prefix={prefix} moving={walked} pos={:?}",
        state.entities.pos(slot)
    );
}

#[test]
fn failed_storage_trip_does_not_reject_the_farmers_crop() {
    let (mut state, slot, mut worker) = fixture_with_extent(5);
    let goal = BlockPos { x: 5, y: 201, z: 5 };
    let storage = BlockPos { x: 8, y: 201, z: 3 };
    let ripe = crop(&mut state, goal.x, goal.z);
    let young =
        crate::settlements::allocator::tests::block(&state, "minecraft:carrots", &[("age", "0")]);
    let chest = super::mining_tests::block(&state, "chest");
    state.world.set_block(8, 201, 3, chest);
    state.block_entities.insert(
        (8, 201, 3),
        crate::tick::BlockEntityState {
            slots: vec![mc_data::ItemStack::EMPTY; 27],
            furnace: None,
        },
    );
    state
        .settlements
        .get_mut(worker.settlement.unwrap())
        .unwrap()
        .bootstrap_storage = Some([8, 201, 3]);
    let cobble = harvest::item_id(&state, "cobblestone").unwrap();
    worker.inventory[0] = Some(mc_data::ItemStack::new(cobble, 1));
    for z in 0..16 {
        for y in 201..=203 {
            state.world.set_block(6, y, z, state.registry.states.stone);
        }
    }
    state.world.fold_overlay();
    state.entities.row_mut(slot).villager = Some(worker);
    let mut preempted = 0;
    for _ in 0..180 {
        let _ = crate::tick::run_tick(&mut state, &[]);
        let v = state.entities.row(slot).villager.as_ref().unwrap();
        if v.navigation_target == Some(storage) && v.navigation_search_failed {
            assert_eq!(harvest::target(v), Some(goal));
            preempted += 1;
        }
    }
    assert!(preempted > 120);
    assert_eq!(state.world.block_at(goal.x, goal.y, goal.z), Some(ripe));
    for y in 201..=203 {
        state.world.set_block(6, y, 3, state.registry.states.air);
    }
    for t in 1..=360 {
        let _ = crate::tick::run_tick(&mut state, &[]);
        if state.world.block_at(goal.x, goal.y, goal.z) == Some(young)
            && state.block_entities[&(8, 201, 3)]
                .slots
                .iter()
                .any(|s| s.item_id == cobble && s.count == 1)
        {
            println!("PLOT preempted={preempted} delivered_and_replanted={t}");
            return;
        }
    }
    panic!("storage did not release the farmer to harvest");
}

#[test]
fn opened_wall_invalidates_a_rejection_during_the_replacement_sweep() {
    for reload in [false, true] {
        let (mut state, slot, worker) = fixture();
        let goal = BlockPos { x: 6, y: 201, z: 3 };
        crop(&mut state, goal.x, goal.z);
        let carrot = harvest::item_id(&state, "carrot").unwrap();
        let young = crate::settlements::allocator::tests::block(
            &state,
            "minecraft:carrots",
            &[("age", "0")],
        );
        for z in 0..16 {
            for y in 201..=203 {
                state.world.set_block(4, y, z, state.registry.states.stone);
            }
        }
        state.world.fold_overlay();
        state.entities.row_mut(slot).villager = Some(worker);
        let mut failed = 0;
        let mut replacing = false;
        for _ in 0..520 {
            let _ = crate::tick::run_tick(&mut state, &[]);
            let v = state.entities.row(slot).villager.as_ref().unwrap();
            failed += usize::from(v.navigation_target == Some(goal) && v.navigation_search_failed);
            if failed > 0 && harvest::target(v).is_none() && v.harvest_progress.cursor > 0 {
                replacing = true;
                break;
            }
        }
        assert!(
            replacing,
            "the blocked crop never released navigation: failed={failed}"
        );
        if reload {
            let image = super::persistence::journal_image(
                state.entities.row(slot).villager.as_ref().unwrap(),
            );
            state.entities.row_mut(slot).villager = Some(Box::new(image));
        }
        for y in 201..=203 {
            state.world.set_block(4, y, 3, state.registry.states.air);
        }
        state.world.fold_overlay();
        let mut reaped = None;
        for t in 1..=400 {
            let _ = crate::tick::run_tick(&mut state, &[]);
            let v = state.entities.row(slot).villager.as_ref().unwrap();
            if state.world.block_at(goal.x, goal.y, goal.z) == Some(young)
                && carried(v, carrot) == 3
            {
                reaped = Some(t);
                break;
            }
        }
        println!("PLOT reopened reload={reload} failed={failed} replanted={reaped:?}");
        assert!(
            reaped.is_some(),
            "old rejection survived opening: reload={reload}"
        );
    }
}

#[test]
fn certified_farmer_can_reap_the_same_crop_when_inventory_space_returns() {
    let (mut state, slot, mut worker) = fixture_with_extent(5);
    let goal = BlockPos { x: 4, y: 201, z: 3 };
    let ripe = crop(&mut state, goal.x, goal.z);
    let carrot = harvest::item_id(&state, "carrot").unwrap();
    let cobble = harvest::item_id(&state, "cobblestone").unwrap();
    worker.inventory = std::array::from_fn(|_| Some(mc_data::ItemStack::new(cobble, 64)));
    state.world.fold_overlay();
    state.entities.row_mut(slot).villager = Some(worker);
    for _ in 0..180 {
        let _ = crate::tick::run_tick(&mut state, &[]);
        let v = state.entities.row(slot).villager.as_ref().unwrap();
        assert_eq!(harvest::target(v), Some(goal));
        assert_eq!(state.world.block_at(goal.x, goal.y, goal.z), Some(ripe));
    }
    state
        .entities
        .row_mut(slot)
        .villager
        .as_mut()
        .unwrap()
        .inventory[0] = None;
    for _ in 0..64 {
        let _ = crate::tick::run_tick(&mut state, &[]);
        let v = state.entities.row(slot).villager.as_ref().unwrap();
        if carried(v, carrot) == 3 {
            assert_ne!(state.world.block_at(goal.x, goal.y, goal.z), Some(ripe));
            return;
        }
    }
    panic!("inventory pressure was mistaken for an inaccessible crop");
}

#[test]
fn certified_farmer_walks_to_distant_crop_and_repeats() {
    let (mut state, slot, v) = fixture();
    crop(&mut state, 12, 3);
    crop(&mut state, 12, 12);
    state.world.fold_overlay();
    state.entities.row_mut(slot).villager = Some(v);
    let young =
        crate::settlements::allocator::tests::block(&state, "minecraft:carrots", &[("age", "0")]);
    let mut journal = Vec::new();
    for _ in 0..1800 {
        state.tick_budget.reset(state.tick);
        let mut changes = ChangeSet::default();
        crate::settlements::allocator::tick(&mut state, &mut changes);
        super::brain::tick(&mut state, &mut changes);
        journal.extend(changes.blocks);
        state.tick += 1;
        if state.world.block_at(12, 201, 12) == Some(young) {
            break;
        }
    }
    assert_eq!(state.world.block_at(12, 201, 3), Some(young));
    assert_eq!(state.world.block_at(12, 201, 12), Some(young));
    assert!(
        state.entities.pos(slot)[0] > 10.0,
        "real brain motion must reach the field"
    );
    assert_eq!(journal.len(), 2, "both harvests are journaled");
}

/// `[mob_griefing] villager_farming = false` stops crop work while the
/// master gamerule stays on.
#[test]
fn villager_farming_switch_stops_harvesting() {
    let (mut state, slot, mut v) = fixture();
    state.mob_griefing.villager_farming = false;
    let mature = crop(&mut state, 12, 3);
    state.world.fold_overlay();
    state.entities.set_pos(slot, [12.5, 201.0, 3.5]);
    let mut changes = ChangeSet::default();
    for _ in 0..20 {
        harvest::work(&mut state, slot, &mut v, &mut changes);
        state.tick += 40;
    }
    assert_eq!(state.world.block_at(12, 201, 3), Some(mature));
    assert!(
        changes.blocks.is_empty(),
        "the disabled switch harvests nothing"
    );
}

#[test]
fn certified_farmer_never_harvests_outside_bounds_or_after_work() {
    let (mut state, slot, mut v) = fixture();
    let outside = crop(&mut state, 0, 3);
    let inside = crop(&mut state, 12, 3);
    let mut changes = ChangeSet::default();
    for _ in 0..20 {
        harvest::work(&mut state, slot, &mut v, &mut changes);
        state.tick += 40;
    }
    assert_eq!(state.world.block_at(0, 201, 3), Some(outside));
    assert!(
        changes.blocks.is_empty(),
        "no remote harvesting before walking"
    );
    state.entities.set_pos(slot, [12.5, 201.0, 3.5]);
    v.activity = Activity::Rest;
    harvest::work(&mut state, slot, &mut v, &mut changes);
    assert_eq!(state.world.block_at(12, 201, 3), Some(inside));
    assert!(changes.blocks.is_empty());
}

#[test]
fn certified_farmer_walks_to_the_nearest_crop_not_the_first_scanned() {
    let (mut state, slot, mut v) = fixture();
    // The sweep order reaches x=2 long before x=12; the farmer stands by the
    // later one, so only a nearest-crop selection may harvest it first.
    let far = crop(&mut state, 2, 2);
    crop(&mut state, 12, 12);
    state.world.fold_overlay();
    state.entities.set_pos(slot, [11.5, 201.0, 11.5]);
    let young =
        crate::settlements::allocator::tests::block(&state, "minecraft:carrots", &[("age", "0")]);
    let mut changes = ChangeSet::default();
    for _ in 0..8 {
        harvest::work(&mut state, slot, &mut v, &mut changes);
        state.tick += 40;
    }
    assert_eq!(
        state.world.block_at(12, 201, 12),
        Some(young),
        "the nearest mature crop is broken and replanted first"
    );
    assert_eq!(
        state.world.block_at(2, 201, 2),
        Some(far),
        "the farther crop scanned first stays standing"
    );
    assert_eq!(changes.blocks.len(), 1);
}

#[test]
fn certified_farm_sweep_is_bounded_and_resets_with_the_certificate() {
    let (mut state, slot, mut v) = fixture();
    let distant = crop(&mut state, 14, 14);
    state.world.fold_overlay();
    state.entities.set_pos(slot, [1.5, 201.0, 1.5]);
    let mut changes = ChangeSet::default();
    let volume: u32 = 14 * 4 * 14;
    let calls = volume.div_ceil(harvest::SCAN_PROBES);
    for done in 1..calls {
        harvest::work(&mut state, slot, &mut v, &mut changes);
        assert_eq!(
            v.harvest_progress.cursor,
            done * harvest::SCAN_PROBES,
            "one decision probes at most SCAN_PROBES cells"
        );
        assert_eq!(
            harvest::target(&v),
            None,
            "no crop is selected before the certificate volume is fully swept"
        );
        state.tick += 40;
    }
    harvest::work(&mut state, slot, &mut v, &mut changes);
    assert_eq!(
        harvest::target(&v),
        Some(BlockPos {
            x: 14,
            y: 201,
            z: 14
        })
    );
    assert_eq!(
        state.world.block_at(14, 201, 14),
        Some(distant),
        "a distant crop is only walked to, never broken remotely"
    );
    // A new certificate revision invalidates the cached crop and cursor.
    let settlement = v.settlement.unwrap();
    let record = state.settlements.get_mut(settlement).unwrap();
    record.buildings.values_mut().next().unwrap().revision += 1;
    state.tick += 40;
    harvest::work(&mut state, slot, &mut v, &mut changes);
    assert_eq!(harvest::target(&v), None);
    assert_eq!(v.harvest_progress.cursor, harvest::SCAN_PROBES);
}

#[test]
fn farmer_with_nearby_storage_bakes_wheat_harvested_through_brain_ticks() {
    let (mut state, slot, villager) = fixture();
    let chest = super::mining_tests::block(&state, "chest");
    state.world.set_block(4, 201, 3, chest);
    state.block_entities.insert(
        (4, 201, 3),
        crate::tick::BlockEntityState {
            slots: vec![mc_data::ItemStack::EMPTY; 27],
            furnace: None,
        },
    );
    state
        .settlements
        .get_mut(villager.settlement.unwrap())
        .unwrap()
        .bootstrap_storage = Some([4, 201, 3]);
    let farmland = super::mining_tests::block(&state, "farmland");
    let wheat =
        crate::settlements::allocator::tests::block(&state, "minecraft:wheat", &[("age", "7")]);
    for x in 6..9 {
        state.world.set_block(x, 200, 3, farmland);
        state.world.set_block(x, 201, 3, wheat);
    }
    state.world.fold_overlay();
    state.entities.row_mut(slot).villager = Some(villager);
    let bread = super::mining::item_id(&state, "bread").unwrap();
    for _ in 0..6000 {
        state.tick_budget.reset(state.tick);
        let mut changes = ChangeSet::default();
        crate::settlements::allocator::tick(&mut state, &mut changes);
        super::brain::tick(&mut state, &mut changes);
        state.tick += 1;
    }
    let villager = state.entities.row(slot).villager.as_ref().unwrap();
    assert!(
        villager
            .inventory
            .iter()
            .flatten()
            .any(|stack| stack.item_id == bread && stack.count > 0),
        "bread missing: pos={:?} activity={:?} job={:?} carry={:?} crops={:?} chest={:?}",
        state.entities.pos(slot),
        villager.activity,
        villager.job_site,
        villager.inventory,
        (6..9)
            .map(|x| state.world.block_at(x, 201, 3))
            .collect::<Vec<_>>(),
        state.block_entities.get(&(4, 201, 3))
    );
}

#[path = "delivery_harvest_tests.rs"]
mod delivery_harvest;
