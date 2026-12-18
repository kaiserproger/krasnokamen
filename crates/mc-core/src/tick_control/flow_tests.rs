use super::*;
use crate::boundary::{BlockPos, ChunkPos};
use crate::tick::{TickState, run_tick};
use mc_domain::ConnectionId;
use std::sync::Arc;

// Timings are inputs, not assertions on the machine running this test. All
// three dimensions share the same tick, later work and journal tail.
fn frame(c: &mut TickControl, opening: u64, other: u64, prices: [u64; 3]) -> [usize; 3] {
    let period = c.period().as_micros() as u64;
    let growth = c.flow.plan(period, opening, 0);
    c.begin_tick(c.clock_tick + 1);
    let grants = c.flow_allowance();
    let mut wall = opening + other;
    for (i, price) in prices.into_iter().enumerate() {
        let visits = if price == 0 {
            0
        } else {
            BASE_FLOW_VISITS + grants[i]
        };
        let elapsed = price * visits as u64;
        c.flow.finish(i, visits, price != 0, elapsed);
        wall += elapsed.div_ceil(1_000);
    }
    c.record_tick(wall);
    eprintln!(
        "flow tick={} opening_us={opening} wall_us={wall} grants={grants:?} incremental_reserve_us={growth}",
        c.clock_tick
    );
    grants
}

#[test]
fn cheap_ticks_grow_service_but_a_spike_closes_it_and_recovery_is_gradual() {
    let mut c = TickControl::default();
    let fast = [250, 0, 0];
    let grants: Vec<_> = (0..MAX_EXTRA / BASE_FLOW_VISITS + 3)
        .map(|_| frame(&mut c, 1_000, 7_000, fast)[0])
        .collect();
    assert_eq!(grants[0], 0);
    assert!(grants[1] > 0 && grants[2] > grants[1]);
    assert!(
        grants
            .windows(2)
            .all(|w| w[1] >= w[0] && w[1] <= w[0] + BASE_FLOW_VISITS)
    );
    assert_eq!(grants.last(), Some(&MAX_EXTRA));
    // The pre-input cost is known before this tick's work starts.
    assert_eq!(frame(&mut c, 32_000, 7_000, fast)[0], 0);
    for _ in 0..4 {
        assert_eq!(frame(&mut c, 1_000, 62_000, fast)[0], 0);
    }
    assert_eq!(frame(&mut c, 1_000, 7_000, fast)[0], 0);
    let recovered: Vec<_> = (0..9)
        .map(|_| frame(&mut c, 1_000, 7_000, fast)[0])
        .collect();
    assert_eq!(recovered[0], 0);
    assert!(recovered.iter().any(|n| (1..=BASE_FLOW_VISITS).contains(n)));
    // No queue pressure: a cheap empty tick cannot authorize more work.
    frame(&mut c, 1_000, 7_000, [0; 3]);
    assert_eq!(frame(&mut c, 1_000, 7_000, fast)[0], 0);
}

#[test]
fn alternating_expensive_phase_does_not_repeatedly_reset_the_wave() {
    let mut c = TickControl::default();
    // Identical recurring costs. The short phase must not spend the time
    // needed by the next long phase. The queue stays backlogged.
    for tick in 0..80 {
        let (other, price) = if tick % 2 == 0 {
            (17_000, 600)
        } else {
            (7_000, 200)
        };
        let grant = frame(&mut c, 1_000, other, [price, 0, 0])[0];
        let wall = 1_000 + other + ((BASE_FLOW_VISITS + grant) as u64 * price).div_ceil(1_000);
        assert!(
            wall < TARGET_US,
            "steady phase overran on tick {}: {wall}",
            tick + 1
        );
        if tick > 4 {
            assert!(
                grant >= BASE_FLOW_VISITS,
                "lost catch-up service on tick {}",
                tick + 1
            );
        }
    }
}

#[test]
fn steady_search_cost_does_not_reset_service_at_the_rounding_boundary() {
    let mut c = TickControl::default();
    // The full grant would cost 40.768 ms. Without a growth reserve, half
    // of the last spare microsecond buys one more visit, reaches 35 ms
    // after rounding and repeatedly drops the next tick back to base.
    let mut previous = 0;
    for i in 0..80 {
        let grant = frame(&mut c, 1_000, 7_000, [500, 0, 0])[0];
        assert!(
            grant >= previous,
            "steady load lost service at tick {}",
            i + 1
        );
        assert!(8_000 + ((BASE_FLOW_VISITS + grant) as u64 * 500).div_ceil(1_000) < TARGET_US);
        previous = grant;
    }
    assert!(previous > 7 * BASE_FLOW_VISITS && previous < MAX_EXTRA);
}

#[test]
fn expensive_wave_and_commit_share_the_same_slack_as_admission() {
    let mut c = TickControl::default();
    frame(&mut c, 1_000, 20_000, [2_000, 0, 0]);
    let mut delayed = c.clone();
    let mut faster_rate = c.clone();
    let mut slow_tail = c.clone();
    // 35ms target - 29.192ms already spoken for. Never grant all of it.
    let growth = c.flow.plan(50_000, 1_000, 0);
    c.begin_tick(2);
    let allowance = c.flow_allowance()[0];
    assert!(allowance > 0 && allowance < BASE_FLOW_VISITS);
    assert_eq!(growth, allowance as u64 * 2);
    assert!(2 * growth <= 35_000 - 29_192);
    assert_eq!(delayed.flow.plan(50_000, 1_000, 6_000), 0);
    delayed.begin_tick(2);
    assert_eq!(delayed.flow_allowance(), [0; 3]);
    faster_rate.set_rate(40.0);
    assert_eq!(frame(&mut faster_rate, 1_000, 20_000, [2_000, 0, 0])[0], 0);
    // A spike after flow is included even though selection itself was cheap.
    assert!(frame(&mut slow_tail, 1_000, 55_000, [150, 0, 0])[0] > 0);
    assert_eq!(frame(&mut slow_tail, 1_000, 7_000, [150, 0, 0])[0], 0);
}

#[test]
fn three_backlogged_worlds_never_receive_three_global_budgets() {
    let mut c = TickControl::default();
    for i in 0..12 {
        let extra = frame(&mut c, 1_000, 7_000, [250, 300, 350]);
        assert!(extra.iter().sum::<usize>() <= MAX_EXTRA);
        if i > 0 {
            assert!(extra.iter().all(|&v| v > 0));
        }
    }
    let shared = c.flow_allowance();
    frame(&mut c, 1_000, 7_000, [0, 300, 0]);
    let single = frame(&mut c, 1_000, 7_000, [0, 300, 0]);
    assert_eq!([single[0], single[2]], [0, 0]);
    assert!(single[1] > shared[1]);
}

#[test]
fn freeze_step_sprint_and_unpaced_ticks_do_not_bank_spare_time() {
    for sprint in [false, true] {
        let mut c = TickControl::default();
        frame(&mut c, 100, 4_000, [200, 0, 0]);
        assert!(frame(&mut c, 100, 4_000, [200, 0, 0])[0] > 0);
        if sprint {
            c.request_sprint(1, ConnectionId(1));
        } else {
            c.set_frozen(true);
            assert!(c.step(1));
        }
        let now = Instant::now();
        assert_eq!(c.begin_flow_tick(now, now), 0);
        c.begin_tick(3);
        assert!(c.runs_normally());
        assert_eq!(c.flow_extra_visits(Dimension::Overworld), 0);
        c.finish_flow(Dimension::Overworld, BASE_FLOW_VISITS, true);
        c.record_tick(25);
        if sprint {
            c.stop_sprint();
        } else {
            c.set_frozen(false);
        }
        assert_eq!(frame(&mut c, 100, 4_000, [200, 0, 0]), [0; 3]);
        assert!(frame(&mut c, 100, 4_000, [200, 0, 0])[0] > 0);
        c.begin_tick(6);
        assert_eq!(c.flow_allowance(), [0; 3]);
    }
}

#[test]
fn replay_is_ordered_bounded_and_consumed_on_one_tick_only() {
    let mut c = TickControl::default();
    assert!(c.replay_flow_allowance([usize::MAX, 2, 1]).is_err());
    assert!(c.replay_flow_allowance([MAX_EXTRA, 1, 0]).is_err());
    let input = [257, 800, 2_048];
    c.replay_flow_allowance(input).unwrap();
    assert!(c.replay_flow_allowance([0; 3]).is_err());
    c.begin_tick(1);
    for (i, dim) in Dimension::ALL.into_iter().enumerate().rev() {
        assert_eq!(c.flow_extra_visits(dim), input[i]);
        c.finish_flow(dim, BASE_FLOW_VISITS + input[i], true);
    }
    assert_eq!(c.flow_allowance(), input);
    c.record_tick(1);
    c.begin_tick(2);
    assert_eq!(c.flow_allowance(), [0; 3]);
}

#[test]
fn sustained_cheap_rows_do_not_rebuild_a_backlog_after_a_successful_wave() {
    let registry = Arc::new(crate::tick_tests::full_registry());
    let world = crate::horde_bench::flat_world(&registry);
    let mut state = TickState::new(registry, world, 0, 512);
    state
        .tickets
        .insert("expired-water".into(), (ChunkPos { x: 0, z: 0 }, 0));
    let loaded = state.world.ensure_blocking(&state.desired_chunks());
    state.refresh_active_chunks(state.tick);
    crate::fluids::hydrate(&mut state, &loaded, &[]);
    let water = mc_data::Identifier::parse("minecraft:water").unwrap();

    // Prime capacity with a measured-price input, then let only real selection
    // feed the controller. Replaced cells cost a dequeue but no lateral visits.
    frame(&mut state.tick_control, 1_000, 6_000, [500, 0, 0]);
    for wave in 0..5 {
        let rows = if wave < 4 { 1_100 } else { 0 };
        for n in 0..rows {
            let p = BlockPos {
                x: n % 16,
                y: 200 + n / 256,
                z: (n / 16) % 16,
            };
            assert!(state.fluid_ticks.schedule(p, &water, state.tick, 0));
        }
        state.tick_control.flow.plan(50_000, 1_000, 0);
        run_tick(&mut state, &[]);
        state.tick_control.record_tick(12_000);
        let stats = &state.world.hydro.stats;
        let pending = state.fluid_ticks.pending_count();
        eprintln!(
            "wave={wave} extra={:?} admitted={} completed={} pending={pending}",
            state.tick_control.flow_allowance(),
            stats.flow_admitted,
            stats.flow_completed
        );
        assert_eq!(pending, 0, "cheap work left behind on wave {wave}");
        assert_eq!(stats.flow_completed, rows as u64);
        assert_eq!(stats.water_moved_q, 0);
    }
    state.tick_control.flow.plan(50_000, 1_000, 0);
    run_tick(&mut state, &[]);
    assert_eq!(state.tick_control.flow_allowance(), [0; 3], "idle credit");
}

fn saturated_bed(registry: Arc<crate::registry::CoreRegistry>, dimension: Dimension) -> TickState {
    let water = mc_data::Identifier::parse("minecraft:water").unwrap();
    let at = |x, z| BlockPos { x, y: 200, z };
    let world = if dimension == Dimension::End {
        crate::world::ChunkWorld::in_dimension(
            42,
            dimension,
            Arc::new(mc_worldgen::EndGenerator::new(
                42,
                Arc::clone(&registry.blocks),
            )),
            &registry,
            mc_world::BlockStateId(registry.states.air),
            [8, 150, 8],
        )
    } else {
        crate::horde_bench::flat_world(&registry)
    };
    let mut s = TickState::new(Arc::clone(&registry), world, 0, 512);
    s.dimension = dimension;
    s.tickets
        .insert("flow-test".into(), (ChunkPos { x: 0, z: 0 }, 0));
    let loaded = s.world.ensure_blocking(&s.desired_chunks());
    s.refresh_active_chunks(s.tick);
    crate::fluids::hydrate(&mut s, &loaded, &[]);
    // Each of the 64 full cells can visit its entire supported basin.
    // The independent two-cell channel follows them in the same queue.
    for x in 1..=14 {
        for z in 1..=10 {
            let wet = (2..=9).contains(&x) && (2..=9).contains(&z) || (x, z) == (12, 4);
            let id = if wet {
                registry.states.water
            } else if (x, z) == (13, 4) {
                registry.states.air
            } else {
                registry.states.stone
            };
            s.world.set_block(x, 199, z, registry.states.stone);
            s.world.set_block(x, 200, z, id);
            s.world.set_block(x, 202, z, registry.states.stone);
            if wet {
                assert!(s.fluid_ticks.schedule(at(x, z), &water, 0, 0));
            }
        }
    }
    s.world.fold_overlay();
    s
}

#[test]
fn short_lateral_search_keeps_its_admission_window() {
    short_searches(false);
}

#[test]
fn short_pressure_search_keeps_its_larger_window_after_a_lateral_search() {
    short_searches(true);
}

fn short_searches(pressure: bool) {
    use crate::fluids::{Fluid, hydro};
    let registry = Arc::new(crate::tick_tests::full_registry());
    let mut s = saturated_bed(Arc::clone(&registry), Dimension::Overworld);
    let water = mc_data::Identifier::parse("minecraft:water").unwrap();
    let at = |x, z| BlockPos { x, y: 200, z };
    // The first basin consumes the normal allowance each tick. Independent
    // short outlets follow, including a shallow pipe before a cheaper search.
    for (deadline, z) in [(1, 8), (0, 6), (1, 2)] {
        if !pressure && z != 8 {
            continue;
        }
        s.world.set_block(12, 200, z, registry.states.water);
        s.world.set_block(13, 200, z, registry.states.air);
        if deadline == 0 {
            assert!(s.fluid_ticks.schedule(at(12, z), &water, deadline, 0));
        }
    }
    if pressure {
        for z in [4, 8] {
            s.world.set_block(12, 199, z, registry.states.water);
            s.world.set_block(12, 198, z, registry.states.stone);
        }
    }
    s.world.fold_overlay();
    frame(&mut s.tick_control, 1_000, 6_000, [500, 0, 0]);
    for wave in 0..2 {
        if wave == 1 {
            for x in 2..=9 {
                for z in 2..=9 {
                    assert!(s.fluid_ticks.schedule(at(x, z), &water, 1, 0));
                }
            }
            assert!(s.fluid_ticks.schedule(at(12, 8), &water, 1, 0));
            if pressure {
                assert!(s.fluid_ticks.schedule(at(12, 2), &water, 1, 0));
            }
        }
        s.tick_control.flow.plan(50_000, 1_000, 0);
        run_tick(&mut s, &[]);
        s.tick_control.record_tick(12_000);
        let stats = &s.world.hydro.stats;
        eprintln!(
            "pressure={pressure} wave={wave} extra={:?} admitted={} completed={} deferred={} q={}",
            s.tick_control.flow_allowance(),
            stats.flow_admitted,
            stats.flow_completed,
            stats.flow_deferred,
            stats.water_moved_q
        );
        let channel = |z| [12, 13].map(|x| hydro::free(&s, at(x, z), Fluid::Water).unwrap());
        assert_eq!(
            channel(if wave == 0 { 4 } else { 8 }),
            [24_000, 24_000],
            "first outlet wave {wave}"
        );
        if pressure {
            assert_eq!(channel(if wave == 0 { 6 } else { 2 }), [24_000, 24_000]);
        }
        assert_eq!(stats.flow_deferred, 0);
    }
    s.tick_control.flow.plan(50_000, 1_000, 0);
    run_tick(&mut s, &[]);
    s.tick_control.record_tick(12_000);
    assert_eq!(s.world.hydro.stats.flow_admitted, 0);
    s.tick_control.flow.plan(50_000, 1_000, 0);
    run_tick(&mut s, &[]);
    assert_eq!(s.tick_control.flow_allowance(), [0; 3]);
}

#[test]
fn later_world_borrows_time_without_speeding_up_the_first_and_replays() {
    use crate::fluids::{Fluid, hydro};
    let registry = Arc::new(crate::tick_tests::full_registry());
    let at = |x, z| BlockPos { x, y: 200, z };
    let bed = |dimension| saturated_bed(Arc::clone(&registry), dimension);
    let pair = || {
        let mut root = bed(Dimension::Overworld);
        root.other_dimensions
            .insert(Dimension::End, Box::new(bed(Dimension::End)));
        root
    };
    let observe = |s: &TickState| {
        let stock = [12, 13].map(|x| hydro::free(s, at(x, 4), Fluid::Water).unwrap());
        (stock, s.fluid_ticks.image())
    };
    let mut live = pair();
    frame(&mut live.tick_control, 1_000, 6_000, [0, 0, 500]);
    live.tick_control.flow.plan(50_000, 1_000, 0);
    run_tick(&mut live, &[]);
    let first = observe(&live);
    let second = observe(&live.other_dimensions[&Dimension::End]);
    assert_eq!(first.0, [48_000, 0]);
    assert_eq!(second.0, [24_000, 24_000]);
    assert_eq!(live.world.hydro.stats.flow_deferred, 1);
    assert_eq!(
        live.other_dimensions[&Dimension::End]
            .world
            .hydro
            .stats
            .flow_deferred,
        0
    );
    let decision = live.tick_control.flow_allowance();
    let mut replay = pair();
    replay.tick_control.replay_flow_allowance(decision).unwrap();
    run_tick(&mut replay, &[]);
    assert_eq!(observe(&replay), first);
    assert_eq!(observe(&replay.other_dimensions[&Dimension::End]), second);
    run_tick(&mut replay, &[]);
    assert_eq!(observe(&replay).0, second.0);
}
