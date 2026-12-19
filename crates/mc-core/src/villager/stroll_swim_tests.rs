//! VILLAGER-IDLE-STROLL-UNBOUNDED-DRIFT: residents stroll inside their village
//! and swim up out of deep water (vanilla VillageBoundRandomStroll and Swim).
//! The tests drive the brain only through symbols that predate the fix, so
//! they still build with the fix reversed.

use super::*;

fn manhattan(a: BlockPos, b: BlockPos) -> u32 {
    a.x.abs_diff(b.x) + a.z.abs_diff(b.z)
}

/// Seven by seven loaded chunks of flat stone around a bell at (8, 201, 8):
/// 56 open blocks on every side of the meeting point.
fn village_state() -> (TickState, BlockPos) {
    let mut state = test_state();
    let chunks: Vec<_> = (-3..=3)
        .flat_map(|x| (-3..=3).map(move |z| crate::boundary::ChunkPos { x, z }))
        .collect();
    let want = FxHashMap::from_iter(chunks.iter().map(|&chunk| (chunk, 0)));
    state.world.ensure_blocking(&want);
    for x in -48..64 {
        for z in -48..64 {
            state
                .world
                .set_block(x, 200, z, state.registry.states.stone);
            for y in 201..206 {
                state.world.set_block(x, y, z, state.registry.states.air);
            }
        }
    }
    let meeting = BlockPos { x: 8, y: 201, z: 8 };
    let bell = block(&state, "minecraft:bell", &[]);
    state.world.set_block(meeting.x, meeting.y, meeting.z, bell);
    state.world.fold_overlay();
    for chunk in chunks {
        state
            .tickets
            .insert(format!("village-{}-{}", chunk.x, chunk.z), (chunk, 0));
    }
    state.refresh_active_chunks(0);
    state.gamerules.insert("spawn_mobs".into(), "false".into());
    (state, meeting)
}

#[test]
fn idle_strolls_stay_bound_to_the_village_over_many_decisions() {
    let (mut state, meeting) = village_state();
    state.day_time = 11_500;
    let slot = villager(&mut state, [10.5, 201.0, 8.5]);
    state
        .entities
        .row_mut(slot)
        .villager
        .as_mut()
        .unwrap()
        .meeting_point = Some(meeting);
    let mut decisions = 0;
    let mut last = None;
    let mut farthest = 0;
    for _ in 0..12_000 {
        step(&mut state);
        let cell = at(state.entities.pos(slot));
        farthest = farthest.max(cell.x.abs_diff(meeting.x).max(cell.z.abs_diff(meeting.z)));
        let v = state.entities.row(slot).villager.as_ref().unwrap();
        if v.navigation_target != last {
            last = v.navigation_target;
            decisions += 1;
        }
    }
    let v = state.entities.row(slot).villager.as_ref().unwrap();
    assert_eq!(v.activity, Activity::Idle, "setup: the resident idles");
    assert_eq!(
        v.meeting_point,
        Some(meeting),
        "setup: the meeting point stays"
    );
    assert!(decisions >= 200, "setup: only {decisions} stroll decisions");
    // In-village cells lie within one section of the meeting point's section
    // (at most 31 blocks per axis); one stroll step adds at most 6, walking
    // one more cell.
    assert!(
        farthest <= 31 + 6 + 1,
        "{decisions} strolls carried the resident {farthest} blocks from the meeting point"
    );
}

#[test]
fn idle_resident_outside_the_village_strolls_back_toward_it() {
    let mut state = test_state();
    state.day_time = 11_500;
    let slot = villager(&mut state, [8.5, 201.0, 8.5]);
    // Four sections east, in an unloaded chunk: an unloaded cell is not
    // evidence that the bell vanished, so the memory stays.
    let meeting = BlockPos {
        x: 72,
        y: 201,
        z: 8,
    };
    state
        .entities
        .row_mut(slot)
        .villager
        .as_mut()
        .unwrap()
        .meeting_point = Some(meeting);
    let mut decisions = Vec::new();
    let mut last = None;
    for _ in 0..400 {
        let from = at(state.entities.pos(slot));
        step(&mut state);
        let v = state.entities.row(slot).villager.as_ref().unwrap();
        assert_eq!(
            v.meeting_point,
            Some(meeting),
            "setup: the meeting point stays"
        );
        if v.navigation_target != last {
            last = v.navigation_target;
            if let Some(target) = last {
                assert_eq!(v.activity, Activity::Idle, "setup: the resident idles");
                decisions.push((from, target));
            }
        }
    }
    assert!(!decisions.is_empty(), "setup: the idle resident strolls");
    for (from, target) in decisions {
        assert!(
            manhattan(target, meeting) < manhattan(from, meeting),
            "stroll from {from:?} to {target:?} leads away from the meeting point {meeting:?}"
        );
    }
}

#[test]
fn idle_resident_starts_the_next_short_walk_without_a_retry_deadline_stop() {
    let (mut state, meeting) = village_state();
    state.day_time = 11_500;
    let start = [10.5, 201.0, 8.5];
    let slot = villager(&mut state, start);
    state
        .entities
        .row_mut(slot)
        .villager
        .as_mut()
        .unwrap()
        .meeting_point = Some(meeting);
    let mut previous = start;
    let mut still_run = 0u64;
    let mut longest_still = 0u64;
    let mut longest_at = 0u64;
    for tick in 0..600 {
        step(&mut state);
        let pos = state.entities.pos(slot);
        if distance(previous, pos) > 1e-9 {
            still_run = 0;
        } else {
            still_run += 1;
            if still_run > longest_still {
                longest_still = still_run;
                longest_at = tick;
            }
        }
        previous = pos;
    }
    assert!(
        longest_still <= 3,
        "resident stood for {longest_still} ticks at tick {longest_at} between short walks"
    );
}

#[test]
fn resident_in_deep_water_swims_up_to_the_surface() {
    let mut state = test_state();
    state.day_time = 11_500;
    let water = block(&state, "minecraft:water", &[]);
    for x in 0..16 {
        for z in 0..16 {
            for y in 201..=205 {
                state.world.set_block(x, y, z, water);
            }
        }
    }
    state.world.fold_overlay();
    // On the floor of five-deep water, like the seed-24 nitwit.
    let slot = villager(&mut state, [8.5, 201.0, 8.5]);
    let mut lowest_late = f64::MAX;
    for tick in 0..200 {
        step(&mut state);
        if tick >= 160 {
            lowest_late = lowest_late.min(state.entities.pos(slot)[1]);
        }
    }
    assert!(
        lowest_late > 205.0,
        "resident stayed under water: lowest feet y {lowest_late} over the last 40 ticks"
    );
    assert!(
        state.entities.pos(slot)[1] < 206.5,
        "swimming must not lift the resident out of the water: feet y {}",
        state.entities.pos(slot)[1]
    );
}

/// VILLAGER-STRANDED-IN-DEEP-WATER: a 7x7 pond dug into a stone pad (banks
/// level with the water top) with no bank cell next to the centre. Vanilla
/// `setCanFloat` plus `WalkNodeEvaluator` path a floating villager over the
/// surface to the bank, and `jumpOutOfFluid` lifts it out.
#[test]
fn resident_in_a_pond_with_no_adjacent_bank_swims_to_the_bank() {
    for depth in [2, 5] {
        let mut state = test_state();
        // The meeting hour: the resident walks to its bell.
        state.day_time = 9_500;
        let water = block(&state, "minecraft:water", &[]);
        for x in 0..16 {
            for z in 0..16 {
                for y in 201..=205 {
                    let pond = (4..=10).contains(&x) && (4..=10).contains(&z) && y > 205 - depth;
                    let id = if pond {
                        water
                    } else {
                        state.registry.states.stone
                    };
                    state.world.set_block(x, y, z, id);
                }
            }
        }
        let meeting = BlockPos { x: 1, y: 206, z: 7 };
        let bell = block(&state, "minecraft:bell", &[]);
        state.world.set_block(meeting.x, meeting.y, meeting.z, bell);
        state.world.fold_overlay();
        // On the pond floor: the nearest bank cell is four blocks away.
        let slot = villager(&mut state, [7.5, f64::from(206 - depth), 7.5]);
        state
            .entities
            .row_mut(slot)
            .villager
            .as_mut()
            .unwrap()
            .meeting_point = Some(meeting);
        let mut arrived = None;
        for tick in 0..900 {
            step(&mut state);
            let pos = state.entities.pos(slot);
            if arrived.is_none()
                && (pos[0] - 1.5).powi(2) + (pos[2] - 7.5).powi(2) < 2.5 * 2.5
                && pos[1] >= 206.0
                && state.entities.ground(slot)
            {
                arrived = Some(tick);
            }
        }
        assert!(
            arrived.is_some(),
            "{depth}-deep pond: the resident never reached the bell on the bank, ended at {:?}",
            state.entities.pos(slot)
        );
    }
}

/// VILLAGER-AFTER-HOURS-CLAIM-NOT-EMPLOYED: a workstation placed after work
/// hours, 45 blocks from a jobless resident. Vanilla GoToPotentialJobSite runs
/// in the Idle package too, so the claimer walks there and takes the
/// profession instead of strolling inside the village jobless until the next
/// work period.
#[test]
fn jobless_villager_walks_to_an_after_hours_claim_and_is_employed() {
    // Idle: day ticks 10..2000 and 11000..12000.
    for time in [1_000, 11_000, 11_500] {
        let (mut state, _) = village_state();
        state.day_time = time;
        let composter = block(&state, "minecraft:composter", &[]);
        let site = BlockPos {
            x: 40,
            y: 201,
            z: 8,
        };
        state.world.set_block(site.x, site.y, site.z, composter);
        state.world.fold_overlay();
        let slot = villager(&mut state, [-5.5, 201.0, 8.5]);
        let mut employed_at = None;
        for tick in 0..600 {
            step(&mut state);
            let v = state.entities.row(slot).villager.as_ref().unwrap();
            if v.data.profession == Profession::Farmer {
                employed_at = Some(tick);
                break;
            }
        }
        let v = state.entities.row(slot).villager.as_ref().unwrap();
        assert_eq!(v.job_site, Some(site), "day time {time}: the claim");
        assert!(
            employed_at.is_some(),
            "day time {time}: claimed but still {:?} at {:?}",
            v.data.profession,
            state.entities.pos(slot)
        );
    }
}

#[test]
fn resident_wading_a_sunken_ford_climbs_out_onto_the_far_bank() {
    let mut state = test_state();
    let water = block(&state, "minecraft:water", &[]);
    // A foot-deep channel across x = 6..=7: floor at y = 199, water at y = 200,
    // banks at y = 201 on both sides (vanilla jumpOutOfFluid lifts swimmers out).
    for z in 0..16 {
        for x in 6..=7 {
            state
                .world
                .set_block(x, 199, z, state.registry.states.stone);
            state.world.set_block(x, 200, z, water);
        }
    }
    state.world.fold_overlay();
    let slot = villager(&mut state, [4.5, 201.0, 8.5]);
    let target = BlockPos {
        x: 10,
        y: 201,
        z: 8,
    };
    let mut v = VillagerState::default();
    let mut cache = PoiCache::default();
    let mut wet = false;
    for _ in 0..400 {
        move_to(&mut state, &mut cache, slot, &mut v, Some(target), false);
        state.tick += 1;
        let pos = state.entities.pos(slot);
        wet |= pos[1] < 201.0;
        // Past the channel's far edge (x = 8) by more than the half width,
        // standing on the bank; the route ends short of the target cell.
        if pos[0] > 8.3 && pos[1] >= 201.0 && state.entities.ground(slot) {
            break;
        }
    }
    let pos = state.entities.pos(slot);
    assert!(wet, "setup: the route wades the channel");
    assert!(
        pos[0] > 8.3 && pos[1] >= 201.0 && state.entities.ground(slot),
        "resident must climb out onto the far bank, stopped at {pos:?}"
    );
}

#[test]
fn short_stroll_rejects_a_roofed_well_but_keeps_a_dry_neighbor() {
    let (mut state, _) = village_state();
    let wood = block(&state, "minecraft:acacia_wood", &[]);
    let leaves = block(&state, "minecraft:acacia_leaves", &[]);
    let water = block(&state, "minecraft:water", &[]);
    for x in 7..=9 {
        for z in 7..=9 {
            state.world.set_block(x, 201, z, wood);
            state.world.set_block(x, 204, z, leaves);
        }
    }
    state.world.set_block(8, 200, 8, wood);
    state.world.set_block(8, 201, 8, water);
    state.world.fold_overlay();
    let slot = villager(&mut state, [7.5, 202.0, 8.5]);
    let mut v = VillagerState::default();
    wander_to(
        &mut state,
        slot,
        &mut v,
        Some(BlockPos { x: 9, y: 202, z: 8 }),
        Activity::Idle,
    );
    assert!(
        v.navigation_path.is_empty(),
        "a land stroll must not descend through well water: {:?}",
        v.navigation_path
    );
    wander_to(
        &mut state,
        slot,
        &mut v,
        Some(BlockPos { x: 6, y: 202, z: 8 }),
        Activity::Idle,
    );
    assert!(
        !v.navigation_path.is_empty(),
        "ordinary dry stroll still works"
    );
}

#[test]
fn resident_in_roofed_plaza_basin_reaches_an_available_worksite() {
    let mut state = test_state();
    state.day_time = 1_000;
    let wood = block(&state, "minecraft:acacia_wood", &[]);
    let water = block(&state, "minecraft:water", &[]);
    let leaves = block(&state, "minecraft:acacia_leaves", &[]);
    for x in 7..=9 {
        for z in 7..=9 {
            state.world.set_block(x, 200, z, wood);
            state.world.set_block(x, 203, z, leaves);
        }
    }
    state.world.set_block(8, 199, 8, wood);
    state.world.set_block(8, 200, 8, water);
    let site = BlockPos {
        x: 12,
        y: 201,
        z: 8,
    };
    let composter = block(&state, "minecraft:composter", &[]);
    state.world.set_block(site.x, site.y, site.z, composter);
    state.world.fold_overlay();
    let slot = villager(&mut state, [8.5, 200.6, 8.5]);
    for _ in 0..1_200 {
        step(&mut state);
        if state
            .entities
            .row(slot)
            .villager
            .as_ref()
            .unwrap()
            .data
            .profession
            == Profession::Farmer
        {
            return;
        }
    }
    let v = state.entities.row(slot).villager.as_ref().unwrap();
    assert_eq!(
        v.data.profession,
        Profession::Farmer,
        "resident must reach and claim the available worksite: pos={:?}, job_site={:?}, target={:?}, path={:?}",
        state.entities.pos(slot),
        v.job_site,
        v.navigation_target,
        v.navigation_path
    );
}

/// A loaded Builder must climb out from the observed shallow float. Eventual
/// arrival alone also passes if the body first sinks far enough to swim again.
#[test]
fn a_builder_swims_out_under_the_plaza_crown_and_places_a_paid_block() {
    use crate::plugin_structures::settlement_builds as executor;
    use crate::settlements::construction::tests::{bind_project, fixture, fund, start};

    let (mut state, id, slot) = fixture();
    start(&mut state, id, "storage", 1, None);
    fund(&mut state, "storage", 1);
    let handle = state.settlements.get(id).unwrap().projects[0]
        .structure
        .clone();
    bind_project(&mut state, id, &handle, slot);
    let [x, y, z] = executor::next_cell(&state, id, &handle).unwrap().unwrap();
    let planned = executor::next_plan_state(&state, id, &handle)
        .unwrap()
        .unwrap();
    assert_ne!(state.world.block_at(x, y, z), Some(planned));
    // One real withdrawal at the chest before the trapped starting pose.
    crate::villager::building::tick(&mut state, id);
    let (item, count) = executor::next_material(&state, id, &handle)
        .unwrap()
        .unwrap();
    let carry = |state: &TickState| {
        state
            .entities
            .row(slot)
            .villager
            .as_ref()
            .unwrap()
            .inventory
            .iter()
            .flatten()
            .filter(|stack| stack.item_id == item)
            .map(|stack| stack.count)
            .sum::<i32>()
    };
    let before = carry(&state);
    assert!(before >= count as i32);

    let wood = block(&state, "minecraft:acacia_wood", &[]);
    let water = block(&state, "minecraft:water", &[]);
    let leaves = block(&state, "minecraft:acacia_leaves", &[]);
    let trunk = block(&state, "minecraft:acacia_log", &[]);
    for bx in 12..=14 {
        for bz in 12..=14 {
            state.world.set_block(bx, 200, bz, wood);
            state.world.set_block(bx, 203, bz, leaves);
        }
    }
    state.world.set_block(13, 199, 13, wood);
    state.world.set_block(13, 200, 13, water);
    for by in 201..=204 {
        state.world.set_block(13, by, 15, trunk);
    }
    state.world.fold_overlay();
    state.entities.set_pos(slot, [13.5, 200.6, 13.5]);
    state.entities.set_ground(slot, false);
    let mut lowest_feet = state.entities.pos(slot)[1];
    let mut reached_rim = false;
    for now in 1..=1_200 {
        state.tick = now;
        state.tick_budget.reset(now);
        let mut changes = ChangeSet::default();
        crate::settlements::tick(&mut state, &mut changes);
        crate::villager::brain::tick(&mut state, &mut changes);
        state.world.fold_overlay();
        let [px, py, pz] = state.entities.pos(slot);
        if !reached_rim {
            lowest_feet = lowest_feet.min(py);
        }
        if (12.0..15.0).contains(&px) && (12.0..15.0).contains(&pz) {
            assert!(py + state.entities.body(slot).height <= 203.0 + 1e-7);
            reached_rim |= py >= 201.0
                && state.entities.ground(slot)
                && ((px - 13.5).abs() >= 0.8 || (pz - 13.5).abs() >= 0.8);
        }
        if state.world.block_at(x, y, z) == Some(planned) {
            break;
        }
    }
    let v = state.entities.row(slot).villager.as_ref().unwrap();
    assert!(
        reached_rim,
        "builder stuck under crown: pos={:?} target={:?} path={:?}",
        state.entities.pos(slot),
        v.navigation_target,
        v.navigation_path
    );
    assert_eq!(state.world.block_at(13, 200, 13), Some(water));
    assert_eq!(state.world.block_at(13, 203, 13), Some(leaves));
    assert_eq!(state.world.block_at(x, y, z), Some(planned));
    assert_eq!(carry(&state), before - count as i32);
    assert_eq!(
        executor::status(&state, id, &handle)
            .unwrap()
            .completed_work_units,
        1
    );
    // At the source's 8/9 surface, a depth over 0.4 enables Swim again.
    // This distinguishes clearing the low rim from waiting for a deeper bob.
    let depth = 200.0 + crate::fluids::surface_height(0, false) - lowest_feet;
    assert!(
        depth <= 0.4,
        "builder had to sink back into swimming depth before escape: {depth}"
    );
}

#[test]
fn work_route_avoids_roofed_well_and_reaches_the_opposite_rim() {
    let (mut state, _) = village_state();
    let wood = block(&state, "minecraft:acacia_wood", &[]);
    let leaves = block(&state, "minecraft:acacia_leaves", &[]);
    let water = block(&state, "minecraft:water", &[]);
    for x in 7..=9 {
        for z in 7..=9 {
            state.world.set_block(x, 201, z, wood);
            state.world.set_block(x, 204, z, leaves);
        }
    }
    state.world.set_block(8, 200, 8, wood);
    state.world.set_block(8, 201, 8, water);
    state.world.fold_overlay();
    let slot = villager(&mut state, [7.5, 202.0, 8.5]);
    let mut v = VillagerState::default();
    let mut cache = PoiCache::default();
    let target = BlockPos {
        x: 10,
        y: 202,
        z: 8,
    };
    for _ in 0..400 {
        begin_brain_tick(&mut state);
        move_to(&mut state, &mut cache, slot, &mut v, Some(target), false);
        let pos = state.entities.pos(slot);
        assert!(
            !(pos[0] > 8.0 && pos[0] < 9.0 && pos[2] > 8.0 && pos[2] < 9.0),
            "work routing entered the roofed well instead of its dry rim: {pos:?}, path={:?}",
            v.navigation_path
        );
        if pos[0] > 9.0 {
            return;
        }
        state.tick += 1;
    }
    panic!(
        "worker never reached the far rim: {:?}, path={:?}",
        state.entities.pos(slot),
        v.navigation_path
    );
}

#[test]
fn synthetic_resident_meeting_does_not_stack_two_arrivals_on_open_ground() {
    let mut state = test_state();
    let point = BlockPos { x: 2, y: 201, z: 8 };
    let bell = block(&state, "minecraft:bell", &[]);
    state.world.set_block(point.x, point.y, point.z, bell);
    state.world.fold_overlay();
    state.day_time = 9_100;
    let slots = [10.5, 13.5].map(|x| {
        let slot = villager(&mut state, [x, 201.0, 8.5]);
        state.entities.set_ground(slot, true);
        state
            .entities
            .row_mut(slot)
            .villager
            .as_mut()
            .unwrap()
            .meeting_point = Some(point);
        slot
    });
    let mut jointly_present = 0;
    let mut streak = 0;
    let mut longest = 0;
    for _ in 0..180 {
        let _ = crate::tick::run_tick(&mut state, &[]);
        let arrived = slots.iter().all(|&slot| {
            let v = state.entities.row(slot).villager.as_ref().unwrap();
            let p = at(state.entities.pos(slot));
            v.activity == Activity::Meet
                && v.meeting_point == Some(point)
                && v.seat.is_none()
                && !v.sleeping
                && crate::mounts::vehicle(&state, state.entities.body(slot).id).is_none()
                && p.x.abs_diff(point.x) + p.y.abs_diff(point.y) + p.z.abs_diff(point.z) <= 6
        });
        jointly_present += usize::from(arrived);
        let [a, b] = slots.map(|slot| state.entities.pos(slot));
        let [one, two] = slots.map(|slot| state.entities.body(slot));
        let width = one.half_width + two.half_width;
        let overlap = (a[0] - b[0]).abs() < width
            && (a[2] - b[2]).abs() < width
            && a[1] < b[1] + two.height
            && b[1] < a[1] + one.height;
        streak = if arrived && overlap { streak + 1 } else { 0 };
        longest = longest.max(streak);
    }
    let ends = slots.map(|slot| state.entities.pos(slot));
    println!("GATHER present={jointly_present} stacked={longest} positions={ends:?}");
    assert!(jointly_present >= 60, "both adults must reach the meeting");
    assert!(
        longest < 40,
        "adults stood inside each other for {longest} ticks: {ends:?}"
    );
}

fn gathering<const N: usize>(point: BlockPos, xs: [f64; N]) -> (TickState, [EntitySlot; N]) {
    let mut state = test_state();
    let bell = block(&state, "minecraft:bell", &[]);
    state.world.set_block(point.x, point.y, point.z, bell);
    state.world.fold_overlay();
    state.day_time = 9_100;
    let slots = xs.map(|x| add_meeter(&mut state, point, x));
    (state, slots)
}

fn add_meeter(state: &mut TickState, point: BlockPos, x: f64) -> EntitySlot {
    let slot = villager(state, [x, 201.0, 8.5]);
    state.entities.set_ground(slot, true);
    let v = state.entities.row_mut(slot).villager.as_mut().unwrap();
    v.meeting_point = Some(point);
    v.activity = Activity::Meet;
    slot
}

// Count contact per pair, not just on the last frame. The quiet tail must
// consist of the same dry, disjoint positions and no outstanding walks.
fn watch_gathering<const N: usize>(
    state: &mut TickState,
    point: BlockPos,
    slots: [EntitySlot; N],
    ticks: usize,
) -> usize {
    let mut previous = slots.map(|s| state.entities.pos(s));
    let mut streaks = [[0; N]; N];
    let (mut longest, mut together, mut quiet) = (0, 0, 0);
    for _ in 0..ticks {
        let _ = crate::tick::run_tick(state, &[]);
        let now = slots.map(|s| state.entities.pos(s));
        let mut present = true;
        let mut separate = true;
        let mut still = now == previous;
        for (i, &slot) in slots.iter().enumerate() {
            let v = state.entities.row(slot).villager.as_ref().unwrap();
            let body = state.entities.body(slot);
            let p = now[i];
            assert!(
                distance(previous[i], p) <= 0.150001_f64.powi(2),
                "not an ordinary step: {previous:?} -> {now:?}"
            );
            assert_eq!(v.activity, Activity::Meet);
            assert_eq!(v.meeting_point, Some(point));
            assert!(
                v.seat.is_none() && !v.sleeping && crate::mounts::vehicle(state, body.id).is_none()
            );
            assert!(navigation::clear_body(
                &state.world,
                &state.registry,
                p,
                body.half_width,
                body.height
            ));
            present &= manhattan(at(p), point) + at(p).y.abs_diff(point.y) <= 6;
            still &= v.navigation_path.is_empty() && state.entities.vel(slot) == [0.0; 3];
            for j in 0..i {
                let other = state.entities.body(slots[j]);
                let width = body.half_width + other.half_width;
                let q = now[j];
                let overlap = (p[0] - q[0]).abs() < width
                    && (p[2] - q[2]).abs() < width
                    && p[1] < q[1] + other.height
                    && q[1] < p[1] + body.height;
                separate &= !overlap;
                streaks[i][j] = if overlap { streaks[i][j] + 1 } else { 0 };
                longest = longest.max(streaks[i][j]);
            }
        }
        together += usize::from(present);
        quiet = if present && separate && still {
            quiet + 1
        } else {
            0
        };
        previous = now;
    }
    println!(
        "GATHER n={N} ticks={ticks} together={together} longest_pair={longest} quiet_tail={quiet} positions={previous:?}"
    );
    assert!(quiet >= 60, "the gathering never settled: {previous:?}");
    assert!(longest < 40, "a pair overlapped for {longest} ticks");
    together
}

#[test]
fn meeting_already_still_overlap_is_released_in_either_slot_order() {
    let point = BlockPos { x: 2, y: 201, z: 8 };
    for reverse in [false, true] {
        let (mut state, [spare, one, two]) = gathering(point, [5.5, 8.5, 7.5]);
        let id = state.entities.body(two).id;
        if reverse {
            state.remove_entity(spare);
        }
        let two = state.entities.slot_of(id).unwrap();
        assert_eq!(two < one, reverse);
        assert!(state.entities.body(one).id < id);
        for _ in 0..40 {
            let _ = crate::tick::run_tick(&mut state, &[]);
        }
        for s in [one, two] {
            assert!(
                state
                    .entities
                    .row(s)
                    .villager
                    .as_ref()
                    .unwrap()
                    .navigation_path
                    .is_empty()
            );
            assert_eq!(state.entities.vel(s), [0.0; 3]);
        }
        let home = state.entities.pos(one);
        state.entities.set_pos(two, home);
        assert_eq!(watch_gathering(&mut state, point, [one, two], 120), 120);
        assert_eq!(
            state.entities.pos(one),
            home,
            "lower ID keeps the standing place"
        );
    }
}

#[test]
fn meeting_eight_adults_share_one_approach_and_let_the_incumbent_stay() {
    let point = BlockPos { x: 2, y: 201, z: 8 };
    // Smallest ID arrives last, highest ID is already standing on the rim.
    let (mut state, slots) = gathering(point, [15.5, 14.6, 13.7, 12.8, 11.9, 11.0, 10.1, 8.5]);
    assert!(watch_gathering(&mut state, point, slots, 220) >= 150);
    assert_eq!(state.entities.pos(slots[7]), [8.5, 201.0, 8.5]);
}

#[test]
fn meeting_no_exit_waits_then_walks_the_only_dry_lane() {
    let point = BlockPos {
        x: 12,
        y: 201,
        z: 8,
    };
    let (mut state, [one, two]) = gathering(point, [15.5; 2]);
    let water = block(&state, "minecraft:water", &[]);
    let stone = state.registry.states.stone;
    // East is absent, west is a ford, north is a wall, south lacks headroom.
    assert!(state.world.block_at(16, 201, 8).is_none());
    state.world.set_block(14, 201, 8, water);
    state.world.set_block(15, 201, 7, stone);
    state.world.set_block(15, 202, 7, stone);
    state.world.set_block(15, 202, 9, stone);
    state.world.fold_overlay();
    let mut v = state.entities.row_mut(two).villager.take().unwrap();
    v.navigation_target = Some(point);
    let mut charged = 0;
    let mut choices = 0;
    for tick in 0..120 {
        if tick == 35 {
            state.world.set_block(15, 202, 9, state.registry.states.air);
            state.world.fold_overlay();
        }
        begin_brain_tick(&mut state);
        let before = state.tick_budget.remaining(Kind::PathNode);
        let prev = state.entities.pos(two);
        move_committed(&mut state, two, &mut v, Activity::Meet);
        let cost = before - state.tick_budget.remaining(Kind::PathNode);
        charged += cost;
        choices += usize::from(cost != 0);
        let p = state.entities.pos(two);
        assert_eq!(state.entities.pos(one), [15.5, 201.0, 8.5]);
        assert_eq!([p[0], p[1]], [15.5, 201.0]);
        assert!(p[2] >= prev[2] && p[2] - prev[2] <= 0.150001);
        if tick < 35 {
            assert_eq!(p, prev, "unsafe movement without an exit");
        }
        state.tick += 1;
    }
    let end = state.entities.pos(two);
    println!("GATHER tight choices={choices} nodes={charged} position={end:?}");
    assert!(
        end[2] - 8.5 >= state.entities.body(two).half_width + state.entities.body(one).half_width
    );
    assert_eq!(state.entities.vel(two), [0.0; 3]);
    assert!(
        choices <= 2,
        "repeatedly searched the sealed exit or the same walk"
    );
}

#[test]
fn meeting_protected_bodies_block_the_only_stand_and_never_yield() {
    let point = BlockPos { x: 2, y: 201, z: 8 };
    let (mut state, [owner, mover, occupant]) = gathering(point, [8.5, 8.5, 7.5]);
    let mut v = state.entities.row_mut(mover).villager.take().unwrap();
    let horse = state
        .registry
        .entity_types
        .id_of(&mc_data::Identifier::parse("minecraft:horse").unwrap())
        .unwrap();
    let id = state.spawn_mob(horse, [4.5, 201.0, 8.5], 20.0);
    let mount = state.entities.slot_of(id).unwrap();
    for protected in 0..3 {
        let other = state.entities.row_mut(occupant).villager.as_mut().unwrap();
        other.sleeping = protected == 0;
        other.seat = (protected == 1).then_some(at([7.5, 201.0, 8.5]));
        if protected == 2 {
            state
                .entities
                .set_riders(mount, vec![state.entities.row(occupant).uuid]);
            crate::mounts::sync_rider(&mut state, mount);
            state.entities.set_pos(occupant, [7.5, 201.0, 8.5]);
            state.entities.set_ground(occupant, true);
            assert_eq!(
                crate::mounts::vehicle(&state, state.entities.body(occupant).id),
                Some(mount)
            );
        }
        state.tick += 41;
        begin_brain_tick(&mut state);
        v.navigation_target = Some(point);
        move_committed(&mut state, mover, &mut v, Activity::Meet);
        assert_eq!(state.entities.pos(mover), state.entities.pos(owner));
        assert!(
            v.navigation_path.is_empty(),
            "walked into protected body {protected}"
        );
        // Even if a stale committed approach is presented for the protected
        // resident itself, the lower-ID owner must not cause it to walk away.
        let mut other = state.entities.row_mut(occupant).villager.take().unwrap();
        state.entities.set_pos(occupant, state.entities.pos(owner));
        other.navigation_target = Some(point);
        move_committed(&mut state, occupant, &mut other, Activity::Meet);
        assert_eq!(state.entities.pos(occupant), state.entities.pos(owner));
        state.entities.set_pos(occupant, [7.5, 201.0, 8.5]);
        state.entities.row_mut(occupant).villager = Some(other);
    }
}

// Keep ID order fixed while reversing dense order with a real swap-remove.
fn contact_pair(
    state: &mut TickState,
    point: BlockPos,
    xs: [f64; 2],
    reverse: bool,
) -> [EntitySlot; 2] {
    let spare = add_meeter(state, point, 4.5);
    let [one, two] = xs.map(|x| add_meeter(state, point, x));
    let id = state.entities.body(two).id;
    if reverse {
        state.remove_entity(spare);
    }
    let two = state.entities.slot_of(id).unwrap();
    assert_eq!(two < one, reverse);
    assert!(state.entities.body(one).id < id);
    [one, two]
}

fn shopper(point: BlockPos) -> (TickState, EntityId) {
    use crate::boundary::PlayerInput;
    let (mut state, []) = gathering(point, []);
    state.gamerules.insert("spawn_mobs".into(), "false".into());
    let connection = mc_domain::ConnectionId(1);
    crate::tick::run_tick(
        &mut state,
        &[PlayerInput::Join {
            connection,
            uuid: uuid::Uuid::from_u128(1),
            name: "Customer".into(),
            permission_level: 0,
        }],
    );
    let player = state.connections.entity_of(connection).unwrap();
    let slot = state.entities.slot_of(player).unwrap();
    state.entities.set_pos(slot, [8.5, 201.0, 10.5]);
    (state, player)
}

fn trade_at_meeting(state: &mut TickState, player: EntityId, merchant: EntitySlot, open: bool) {
    use crate::boundary::PlayerInput;
    let connection = mc_domain::ConnectionId(1);
    let target = state.entities.body(merchant).id;
    let input = if open {
        let farmer = state.entities.row_mut(merchant).villager.as_mut().unwrap();
        farmer.data.profession = Profession::Farmer;
        farmer.xp = 1;
        PlayerInput::InteractEntity {
            connection,
            target,
            hand: mc_domain::Hand::Main,
            location: [0.0; 3],
        }
    } else {
        PlayerInput::ContainerClose {
            connection,
            window: state.players[&player].open.as_ref().unwrap().window,
        }
    };
    crate::tick::run_tick(state, &[input]);
    assert_eq!(
        state.players[&player]
            .open
            .as_ref()
            .and_then(crate::villager::trades::merchant_entity),
        open.then_some(target)
    );
}

#[test]
fn meeting_trade_window_protects_either_id_until_close_in_both_slot_orders() {
    let bell = BlockPos { x: 2, y: 201, z: 8 };
    for reverse in [false, true] {
        for busy in [1, 0] {
            let (mut state, player) = shopper(bell);
            let pair = contact_pair(&mut state, bell, [8.5; 2], reverse);
            let merchant = pair[busy];
            let other = pair[1 - busy];
            let start = state.entities.pos(merchant);
            trade_at_meeting(&mut state, player, merchant, true);
            let mut prev = start;
            for _ in 0..45 {
                assert_eq!(state.entities.pos(merchant), start);
                assert_eq!(state.entities.vel(merchant), [0.0; 3]);
                let now = state.entities.pos(other);
                assert!(distance(prev, now) <= 0.150001_f64.powi(2));
                assert_eq!(
                    state.players[&player]
                        .open
                        .as_ref()
                        .and_then(crate::villager::trades::merchant_entity),
                    Some(state.entities.body(merchant).id)
                );
                prev = now;
                crate::tick::run_tick(&mut state, &[]);
            }
            assert_eq!(state.entities.pos(merchant), start);
            assert_eq!(
                state.entities.pos(other),
                [7.5, 201.0, 8.5],
                "busy={busy}, reverse={reverse}"
            );
            // Only the visitor re-enters the overlap. Closing restores the
            // ordinary tie: the larger ID walks, even if it just traded.
            state.entities.set_pos(other, start);
            trade_at_meeting(&mut state, player, merchant, false);
            for _ in 0..45 {
                crate::tick::run_tick(&mut state, &[]);
            }
            let after = pair.map(|s| state.entities.pos(s));
            println!("GATHER trade busy={busy} reverse={reverse} after_close={after:?}");
            assert_eq!(after, [start, [7.5, 201.0, 8.5]]);
        }
    }
}

#[test]
fn meeting_trade_window_blocks_the_only_passage_until_close() {
    let bell = BlockPos { x: 2, y: 201, z: 8 };
    let (mut state, player) = shopper(bell);
    let [owner, mover, merchant] = [8.5, 8.5, 7.5].map(|x| add_meeter(&mut state, bell, x));
    trade_at_meeting(&mut state, player, merchant, true);
    for _ in 0..50 {
        assert_eq!(state.entities.pos(merchant), [7.5, 201.0, 8.5]);
        assert_eq!(state.entities.pos(owner), [8.5, 201.0, 8.5]);
        assert_eq!(state.entities.pos(mover), state.entities.pos(owner));
        crate::tick::run_tick(&mut state, &[]);
    }
    trade_at_meeting(&mut state, player, merchant, false);
    for _ in 0..80 {
        crate::tick::run_tick(&mut state, &[]);
    }
    assert_eq!(state.entities.pos(mover), [6.5, 201.0, 8.5]);
    assert_eq!(state.entities.pos(merchant), [7.5, 201.0, 8.5]);
}

fn contact_on_edge(water: bool) {
    let bell = BlockPos { x: 3, y: 201, z: 8 };
    for reverse in [false, true] {
        for protected in [1, 0] {
            let (mut state, []) = gathering(bell, []);
            let mut xs = [8.55; 2];
            // The wet box touches the ford but its centre cell is dry.
            // The other case stands on the lip, not the lower floor under x=9.
            xs[protected] = if water { 8.85 } else { 9.05 };
            let pair = contact_pair(&mut state, bell, xs, reverse);
            let fixed = pair[protected];
            let mover = pair[1 - protected];
            let start = state.entities.pos(fixed);
            if water {
                let ford = block(&state, "minecraft:water", &[("level", "7")]);
                state.world.set_block(9, 201, 8, ford);
            } else {
                state.world.set_block(9, 200, 8, state.registry.states.air);
                state
                    .world
                    .set_block(9, 199, 8, state.registry.states.stone);
            }
            state.world.fold_overlay();
            let b = state.entities.body(fixed);
            assert_eq!(
                navigation::clear_body(
                    &state.world,
                    &state.registry,
                    start,
                    b.half_width,
                    b.height
                ),
                !water
            );
            assert_eq!(
                standing(
                    &state.world,
                    &state.registry,
                    at(start),
                    b.half_width,
                    b.height
                )
                .is_some_and(|p| p[1] == start[1]),
                water
            );
            let width = b.half_width + state.entities.body(mover).half_width;
            assert!(start[0] - xs[1 - protected] < width);
            // Execute the visitor's real committed motion only. No swimming,
            // gravity, AI overrides or moving the other body out of the way.
            let mut v = state.entities.row_mut(mover).villager.take().unwrap();
            for _ in 0..16 {
                begin_brain_tick(&mut state);
                let prev = state.entities.pos(mover);
                v.navigation_target = Some(bell);
                move_committed(&mut state, mover, &mut v, Activity::Meet);
                assert_eq!(state.entities.pos(fixed), start);
                assert!(distance(prev, state.entities.pos(mover)) <= 0.150001_f64.powi(2));
                state.tick += 1;
            }
            assert!(
                start[0] - state.entities.pos(mover)[0] >= width,
                "water={water} protected={protected} reverse={reverse}"
            );
            assert_eq!(state.entities.vel(mover), [0.0; 3]);
        }
    }
}

#[test]
fn meeting_wet_edge_keeps_the_dry_neighbour_responsible() {
    contact_on_edge(true);
}

#[test]
fn meeting_unsupported_cell_keeps_the_supported_neighbour_responsible() {
    contact_on_edge(false);
}

#[test]
fn meeting_standing_incumbent_keeps_priority_over_a_moving_lower_id() {
    let bell = BlockPos { x: 2, y: 201, z: 8 };
    for reverse in [false, true] {
        let (mut state, []) = gathering(bell, []);
        let [visitor, incumbent] = contact_pair(&mut state, bell, [8.5; 2], reverse);
        state.entities.set_vel(visitor, [-3.0, 0.0, 0.0]);
        for _ in 0..40 {
            step(&mut state);
            assert_eq!(state.entities.pos(incumbent), [8.5, 201.0, 8.5]);
        }
        assert_eq!(state.entities.pos(visitor), [7.5, 201.0, 8.5]);
    }
}

#[test]
fn meeting_motion_only_finishes_the_captured_walk_without_new_choices() {
    let bell = BlockPos { x: 2, y: 201, z: 8 };
    let (mut state, [_, slot]) = gathering(bell, [8.5; 2]);
    let mut v = state.entities.row_mut(slot).villager.take().unwrap();
    begin_brain_tick(&mut state);
    move_to(
        &mut state,
        &mut PoiCache::default(),
        slot,
        &mut v,
        Some(bell),
        false,
    );
    assert!(!route_changed(&state, &v));
    assert!(!v.navigation_can_open_doors);
    state.tick += 1;
    move_committed(&mut state, slot, &mut v, Activity::Meet);
    assert!(v.motion_geometry.standing_hits > 0);
    state.entities.row_mut(slot).villager = Some(v);
    for _ in 0..60 {
        state.tick += 1;
        begin_brain_tick(&mut state);
        let before = state.tick_budget.remaining(Kind::PathNode);
        let pos = state.entities.pos(slot);
        move_skipped(&mut state, slot, false, false, Activity::Meet);
        assert!(distance(pos, state.entities.pos(slot)) <= 0.150001_f64.powi(2));
        assert_eq!(state.tick_budget.remaining(Kind::PathNode), before);
    }
    let v = state.entities.row(slot).villager.as_ref().unwrap();
    assert!(v.navigation_target.is_none() && v.navigation_path.is_empty());
    assert_eq!(state.entities.pos(slot), [7.5, 201.0, 8.5]);
    assert_eq!(state.entities.vel(slot), [0.0; 3]);
    let g = &v.motion_geometry;
    println!(
        "GATHER skip=60 nodes=0 geometry hits={} misses={} standing_hits={}",
        g.geometry_hits, g.geometry_misses, g.standing_hits
    );
    assert!(g.geometry_hits > 0 && g.standing_hits > 1);
}

#[test]
fn meeting_motion_only_rejects_expired_walk_after_live_obstruction_clears() {
    let bell = BlockPos { x: 2, y: 201, z: 8 };
    let (mut state, [_, slot]) = gathering(bell, [8.5; 2]);
    let mut v = state.entities.row_mut(slot).villager.take().unwrap();
    begin_brain_tick(&mut state);
    move_to(
        &mut state,
        &mut PoiCache::default(),
        slot,
        &mut v,
        Some(bell),
        false,
    );
    let stopped = state.entities.pos(slot);
    let due = v.navigation_repath_at;
    state
        .world
        .set_block(7, 201, 8, state.registry.states.stone);
    assert!(route_changed(&state, &v));
    state.entities.row_mut(slot).villager = Some(v);
    for _ in 0..60 {
        state.tick += 1;
        if state.tick == due {
            state.world.set_block(7, 201, 8, state.registry.states.air);
        }
        begin_brain_tick(&mut state);
        let before = state.tick_budget.remaining(Kind::PathNode);
        move_skipped(&mut state, slot, true, false, Activity::Meet);
        assert_eq!(
            state.entities.pos(slot),
            stopped,
            "stale walk on tick {}",
            state.tick
        );
        assert_eq!(state.tick_budget.remaining(Kind::PathNode), before);
        state.world.fold_overlay();
    }
    let mut v = state.entities.row_mut(slot).villager.take().unwrap();
    assert!(v.navigation_target.is_none() && v.navigation_path.is_empty());
    state.tick += 1;
    begin_brain_tick(&mut state);
    move_to(
        &mut state,
        &mut PoiCache::default(),
        slot,
        &mut v,
        Some(bell),
        false,
    );
    assert!(
        state.entities.pos(slot)[0] < stopped[0],
        "admitted brain did not replan"
    );
}

#[test]
fn meeting_choice_charges_only_on_contact_and_obeys_exhaustion() {
    let bell = BlockPos { x: 2, y: 201, z: 8 };
    let (mut state, [one, slot]) = gathering(bell, [6.5, 8.5]);
    let mut cache = PoiCache::default();
    let mut v = state.entities.row_mut(slot).villager.take().unwrap();
    begin_brain_tick(&mut state);
    let before = state.tick_budget.remaining(Kind::PathNode);
    move_to(&mut state, &mut cache, slot, &mut v, Some(bell), false);
    assert_eq!(before, state.tick_budget.remaining(Kind::PathNode));
    state.entities.set_pos(one, state.entities.pos(slot));
    set_node_allowance(&mut state, 0);
    move_to(&mut state, &mut cache, slot, &mut v, Some(bell), false);
    assert_eq!(state.entities.pos(slot), state.entities.pos(one));
    state.tick += 41;
    begin_brain_tick(&mut state);
    let before = state.tick_budget.remaining(Kind::PathNode);
    move_to(&mut state, &mut cache, slot, &mut v, Some(bell), false);
    let cost = before - state.tick_budget.remaining(Kind::PathNode);
    assert!(state.entities.pos(slot)[0] < state.entities.pos(one)[0]);
    for _ in 0..60 {
        state.tick += 1;
        begin_brain_tick(&mut state);
        let remaining = state.tick_budget.remaining(Kind::PathNode);
        move_to(&mut state, &mut cache, slot, &mut v, Some(bell), false);
        assert_eq!(state.tick_budget.remaining(Kind::PathNode), remaining);
    }
    assert!(state.entities.pos(slot)[0] < 7.8 && state.entities.vel(slot) == [0.0; 3]);
    println!("GATHER open choice_nodes={cost} continuation_nodes=0 quiet_nodes=0");
    assert_eq!(
        cost, 1,
        "one adjacent dry spot needs only the origin expansion"
    );
}

#[test]
fn meeting_walk_stops_on_preemption_or_an_unsafe_or_occupied_destination() {
    let bell = BlockPos { x: 2, y: 201, z: 8 };
    let (mut state, [_, slot]) = gathering(bell, [8.5; 2]);
    let mut cache = PoiCache::default();
    let mut v = state.entities.row_mut(slot).villager.take().unwrap();
    begin_brain_tick(&mut state);
    move_to(&mut state, &mut cache, slot, &mut v, Some(bell), false);
    let p = state.entities.pos(slot);
    assert!(p[0] < 8.5 && p[0] >= 8.349999);
    state.entities.row_mut(slot).villager = Some(v);
    let water = block(&state, "minecraft:water", &[]);
    state.world.set_block(7, 201, 8, water);
    move_skipped(&mut state, slot, true, false, Activity::Meet);
    assert_eq!(state.entities.pos(slot), p);
    state.world.set_block(7, 201, 8, state.registry.states.air);
    let new_owner = villager(&mut state, [7.5, 201.0, 8.5]);
    move_skipped(&mut state, slot, false, false, Activity::Meet);
    assert_eq!(state.entities.pos(slot), p);
    state.remove_entity(new_owner);
    move_skipped(&mut state, slot, false, false, Activity::Work);
    assert_eq!(state.entities.pos(slot), p);
    state
        .entities
        .row_mut(slot)
        .villager
        .as_mut()
        .unwrap()
        .meeting_point = None;
    move_skipped(&mut state, slot, false, false, Activity::Meet);
    assert_eq!(state.entities.pos(slot), p);
    let mut v = state.entities.row_mut(slot).villager.take().unwrap();
    move_committed(&mut state, slot, &mut v, Activity::Meet);
    assert!(v.navigation_path.is_empty() && v.navigation_target.is_none());
    assert_eq!(state.entities.pos(slot), p);
}

#[test]
fn meeting_route_stays_on_the_dry_rim_of_a_roofed_well() {
    for start in [[9.5, 202.0, 8.5], [15.5, 201.0, 8.5]] {
        let (mut state, _) = village_state();
        let wood = block(&state, "minecraft:acacia_wood", &[]);
        let water = block(&state, "minecraft:water", &[]);
        let leaves = block(&state, "minecraft:acacia_leaves", &[]);
        let fence = block(&state, "minecraft:acacia_fence", &[]);
        let slab = block(&state, "minecraft:acacia_slab", &[]);
        let bell = block(&state, "minecraft:bell", &[]);
        let chest = block(&state, "minecraft:chest", &[]);
        for x in 5..=11 {
            for z in 3..=12 {
                state
                    .world
                    .set_block(x, 201, z, state.registry.states.stone);
            }
        }
        for x in 7..=9 {
            for z in [4, 5, 7, 8, 9] {
                state.world.set_block(x, 201, z, wood);
            }
            for z in 5..=7 {
                state.world.set_block(x, 204, z, slab);
            }
            for z in 8..=9 {
                state.world.set_block(x, 204, z, leaves);
            }
        }
        for x in [7, 9] {
            for z in [5, 7] {
                for y in 202..=203 {
                    state.world.set_block(x, y, z, fence);
                }
            }
        }
        state.world.set_block(8, 201, 4, water);
        state.world.set_block(8, 201, 8, water);
        state.world.set_block(8, 200, 8, wood);
        let meeting = BlockPos { x: 8, y: 203, z: 6 };
        state.world.set_block(meeting.x, meeting.y, meeting.z, bell);
        state.world.set_block(9, 202, 6, chest);
        state.world.fold_overlay();
        state.day_time = 10_000;
        let slot = villager(&mut state, start);
        state
            .entities
            .row_mut(slot)
            .villager
            .as_mut()
            .unwrap()
            .meeting_point = Some(meeting);
        let mut arrived = false;
        for _ in 0..400 {
            step(&mut state);
            let pos = state.entities.pos(slot);
            let v = state.entities.row(slot).villager.as_ref().unwrap();
            assert_eq!(v.activity, Activity::Meet);
            assert!(
                !(pos[0] > 8.0 && pos[0] < 9.0 && pos[2] > 8.0 && pos[2] < 9.0),
                "MEET enters the well at {pos:?}; target={:?}, path={:?}",
                v.navigation_target,
                v.navigation_path
            );
            let here = at(pos);
            arrived |= here.x.abs_diff(meeting.x)
                + here.y.abs_diff(meeting.y)
                + here.z.abs_diff(meeting.z)
                <= 6;
        }
        assert!(
            arrived,
            "MEET from {start:?} never reached the bell's gathering area"
        );
    }
}

#[test]
fn meeting_arrival_stops_committed_motion_but_not_a_different_delivery() {
    let mut state = test_state();
    let meeting = BlockPos { x: 8, y: 201, z: 8 };
    let bell = block(&state, "minecraft:bell", &[]);
    state.world.set_block(meeting.x, meeting.y, meeting.z, bell);
    state.world.fold_overlay();
    let slot = villager(&mut state, [10.5, 201.0, 8.5]);
    let mut v = VillagerState {
        meeting_point: Some(meeting),
        navigation_target: Some(meeting),
        navigation_path: vec![BlockPos { x: 9, y: 201, z: 8 }],
        ..Default::default()
    };
    move_committed(&mut state, slot, &mut v, Activity::Meet);
    assert!(
        v.navigation_path.is_empty(),
        "a committed meeting route must stop on arrival"
    );
    assert_eq!(state.entities.pos(slot)[0], 10.5);
    let delivery = BlockPos {
        x: 14,
        y: 201,
        z: 8,
    };
    v.navigation_target = Some(delivery);
    v.navigation_path.push(delivery);
    move_committed(&mut state, slot, &mut v, Activity::Meet);
    assert!(
        state.entities.pos(slot)[0] > 10.5,
        "a different destination must still be approached"
    );
}

/// VILLAGER-SWIM-BOBS-ABOVE-BED-WAYPOINT: the allocator gives a cell of
/// one-block water the bed top under it as its standing point
/// (`crate::tick::navigation::standing`), while Swim holds the body 0.59-0.73 above that
/// point (Spain trace, Farmer 45, ticks 111148-111150). The waypoint must be
/// committed on the arrival proof, not when the bob dips under the band.
fn one_deep_channel(state: &mut TickState) {
    let water = block(state, "minecraft:water", &[]);
    for x in 4..=12 {
        state.world.set_block(x, 201, 8, water);
    }
    state.world.fold_overlay();
}

#[test]
fn a_swimmer_over_a_bed_waypoint_advances_before_the_bob_dips() {
    let mut state = test_state();
    one_deep_channel(&mut state);
    // The trace height: feet 0.70 above the bed top of the waypoint cell, dead
    // over its centre, as the bob holds them at ticks 111148-111150.
    let slot = villager(&mut state, [7.5, 201.70, 8.5]);
    state.entities.set_vel(slot, [0.0; 3]);
    state.entities.set_ground(slot, false);
    let mut v = state.entities.row_mut(slot).villager.take().unwrap();
    v.activity = Activity::Idle;
    let waypoint = BlockPos { x: 7, y: 201, z: 8 };
    let onward = BlockPos { x: 8, y: 201, z: 8 };
    v.navigation_path = vec![onward, waypoint];
    move_committed(&mut state, slot, &mut v, Activity::Idle);
    assert_eq!(
        v.navigation_path,
        vec![onward],
        "a swimmer 0.70 above its water-bed waypoint must commit it"
    );
}

#[test]
fn a_swimming_resident_does_not_hover_over_its_waypoint() {
    let mut state = test_state();
    one_deep_channel(&mut state);
    // Dead over the first waypoint at the trace height, so the first tick meets
    // the 0.6-1.0 band by construction and every later one is measured.
    let slot = villager(&mut state, [6.5, 201.70, 8.5]);
    state.entities.set_vel(slot, [0.0; 3]);
    state.entities.set_ground(slot, false);
    let mut v = state.entities.row_mut(slot).villager.take().unwrap();
    v.activity = Activity::Idle;
    // The next waypoint is the path's last element: cells 6, 7, 8, 9 east.
    v.navigation_path = (6..=9)
        .rev()
        .map(|x| BlockPos { x, y: 201, z: 8 })
        .collect();
    let (mut bobs, mut hold, mut worst, mut advanced) = (0, 0, 0, 0);
    for _ in 0..80 {
        let pos = state.entities.pos(slot);
        let next = v.navigation_path.last().copied();
        let before = v.navigation_path.len();
        move_committed(&mut state, slot, &mut v, Activity::Idle);
        state.tick += 1;
        let Some(next) = next else { break };
        // A full-block bed puts the standing point on the waypoint cell's own y.
        let gap = pos[1] - f64::from(next.y);
        let banded = (0.6..1.0).contains(&gap);
        let near = (pos[0] - (f64::from(next.x) + 0.5)).powi(2)
            + (pos[2] - (f64::from(next.z) + 0.5)).powi(2)
            < crate::villager::brain::WAYPOINT_REACH.powi(2);
        if near && banded {
            bobs += 1;
            if v.navigation_path.len() == before {
                hold += 1;
                worst = worst.max(hold);
                continue;
            }
        }
        hold = 0;
        if v.navigation_path.len() < before {
            advanced += 1;
        }
    }
    assert!(
        bobs >= 1,
        "setup: the swimmer must meet the 0.6-1.0 band over its waypoint ({bobs} ticks)"
    );
    assert_eq!(
        worst, 0,
        "the swimmer hovered {worst} ticks over its water-bed waypoint instead of advancing"
    );
    assert_eq!(advanced, 4, "every channel waypoint is committed");
}

#[test]
fn a_dry_body_above_its_waypoint_keeps_the_tight_vertical_band() {
    // The only guard against widening the band for every body: the D6 ledge
    // test starts exactly 1.0 above its waypoint and would stay green under a
    // global `< 1.0`. Only a body overlapping fluid gets the one-cell band.
    let mut state = test_state();
    let slot = villager(&mut state, [7.5, 201.70, 8.5]);
    state.entities.set_vel(slot, [0.0; 3]);
    state.entities.set_ground(slot, false);
    let mut v = state.entities.row_mut(slot).villager.take().unwrap();
    v.activity = Activity::Idle;
    v.navigation_path = vec![
        BlockPos { x: 8, y: 201, z: 8 },
        BlockPos { x: 7, y: 201, z: 8 },
    ];
    move_committed(&mut state, slot, &mut v, Activity::Idle);
    assert_eq!(
        v.navigation_path.len(),
        2,
        "a dry body 0.70 above its waypoint must keep it committed"
    );
}

#[test]
fn an_unsupported_waypoint_keeps_the_tight_band_for_a_wet_body() {
    // `standing == None` falls back to `centre(cell)` (`allocator.rs:424-430`),
    // whose y is the cell's own y (motion.rs:493): an unsupported node is a
    // route that changed under the body, so the wide wet band must not apply.
    let mut state = test_state();
    let water = block(&state, "minecraft:water", &[]);
    for x in 4..=12 {
        // Water where the body floats, nothing under it: no standing point and
        // no floating stand, so the route falls back to the cell centre.
        state.world.set_block(x, 200, 8, state.registry.states.air);
        state.world.set_block(x, 201, 8, water);
    }
    state.world.fold_overlay();
    let waypoint = BlockPos { x: 7, y: 201, z: 8 };
    let onward = BlockPos { x: 8, y: 201, z: 8 };
    // A floater 0.3 under the water surface is 0.70 above the cell bottom.
    let slot = villager(&mut state, [7.5, 201.70, 8.5]);
    state.entities.set_vel(slot, [0.0; 3]);
    state.entities.set_ground(slot, false);
    assert!(
        crate::tick::navigation::standing(&state.world, &state.registry, waypoint, 0.3, 1.95)
            .is_none(),
        "setup: the waypoint has no support"
    );
    let mut v = state.entities.row_mut(slot).villager.take().unwrap();
    v.activity = Activity::Idle;
    v.navigation_path = vec![onward, waypoint];
    move_committed(&mut state, slot, &mut v, Activity::Idle);
    assert_eq!(
        v.navigation_path,
        vec![onward, waypoint],
        "a wet body 0.70 above the fallback centre must not take the unsupported waypoint"
    );
}

#[test]
fn a_skipped_swim_decision_advances_a_bed_waypoint_before_the_bob_dips() {
    // Between brain decisions the resident moves through `move_skipped`; both
    // arrival sites must apply the same proof.
    let mut state = test_state();
    one_deep_channel(&mut state);
    let start = [7.5, 201.70, 8.5];
    let slot = villager(&mut state, start);
    state.entities.set_vel(slot, [0.0; 3]);
    state.entities.set_ground(slot, false);
    let waypoint = BlockPos { x: 7, y: 201, z: 8 };
    let onward = BlockPos { x: 8, y: 201, z: 8 };
    let mut v = VillagerState {
        activity: Activity::Idle,
        navigation_path: vec![onward, waypoint],
        navigation_target: Some(onward),
        ..VillagerState::default()
    };
    capture_route(&state, &mut v, start, true);
    state.entities.row_mut(slot).villager = Some(Box::new(v));
    move_skipped(&mut state, slot, false, false, Activity::Idle);
    let v = state.entities.row(slot).villager.as_ref().unwrap();
    assert_eq!(
        v.navigation_path,
        vec![onward],
        "a skipped decision must commit the water-bed waypoint too"
    );
}

/// The reviewer's bank hazard: `body_overlaps_fluid` samples block rows, so a
/// resident standing on dirt-path banks level with the water counts as wet. It
/// must still wade the ford and climb out on the far bank (green on both trees).
#[test]
fn a_resident_wading_a_ford_with_dirt_path_banks_climbs_out_onto_the_far_bank() {
    let mut state = test_state();
    let water = block(&state, "minecraft:water", &[]);
    let path = block(&state, "minecraft:dirt_path", &[]);
    for z in 0..16 {
        for x in 6..=7 {
            state
                .world
                .set_block(x, 199, z, state.registry.states.stone);
            state.world.set_block(x, 200, z, water);
        }
        for x in [5, 8] {
            state.world.set_block(x, 200, z, path);
        }
    }
    state.world.fold_overlay();
    let slot = villager(&mut state, [4.5, 201.0, 8.5]);
    let target = BlockPos {
        x: 10,
        y: 201,
        z: 8,
    };
    let mut v = VillagerState::default();
    let mut cache = PoiCache::default();
    let mut wet = false;
    for _ in 0..400 {
        move_to(&mut state, &mut cache, slot, &mut v, Some(target), false);
        state.tick += 1;
        let pos = state.entities.pos(slot);
        wet |= pos[1] < 200.9;
        if pos[0] > 8.3 && pos[1] >= 200.9375 && state.entities.ground(slot) {
            break;
        }
    }
    let pos = state.entities.pos(slot);
    assert!(wet, "setup: the route wades the channel");
    assert!(
        pos[0] > 8.3 && pos[1] >= 200.9375 && state.entities.ground(slot),
        "resident must climb out onto the dirt-path bank, stopped at {pos:?}"
    );
}
