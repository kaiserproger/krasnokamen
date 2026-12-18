//! Observable block transitions, with no channel registration or special tool.
use super::*;
use crate::boundary::{BlockPos, ChunkPos};
use crate::dimensions::Dimension;
use crate::fluids::{Fluid, hydro};
use crate::native_checkpoint::tests::{fixture_store, read_manifest};
use crate::tick::{TickState, run_tick};
use mc_world::BlockStateId;

#[path = "fluid_runoff_canal_tests.rs"]
mod canal;
#[path = "fluid_runoff_feed_tests.rs"]
mod feed;
#[path = "fluid_runoff_lake_tests.rs"]
mod lake;
#[path = "fluid_runoff_pipe_lifecycle_tests.rs"]
mod pipe_lifecycle;
#[path = "fluid_runoff_reentry_tests.rs"]
mod reentry;

const Y: i32 = 200;
const BUCKET: u32 = 48_000;
const LAYER: u32 = 6_000;

fn at(x: i32, z: i32) -> BlockPos {
    BlockPos { x, y: Y, z }
}

fn get(state: &TickState, p: BlockPos) -> u32 {
    state.world.block_at(p.x, p.y, p.z).expect("resident block")
}

// Check both the exact free stock (including invisible films) and its wire ID.
fn water(state: &TickState, p: BlockPos) -> u32 {
    let q = u32::from(hydro::free(state, p, Fluid::Water).expect("open bed"));
    let s = state.registry.states;
    let id = if q < LAYER {
        s.air
    } else {
        s.water_levels[8 - (q / LAYER) as usize]
    };
    assert_eq!(get(state, p), id, "{p:?}: {q} q at tick {}", state.tick);
    q
}

fn mass(state: &TickState, cells: impl IntoIterator<Item = BlockPos>) -> u32 {
    cells.into_iter().map(|p| water(state, p)).sum()
}

fn row(z: i32, xs: std::ops::RangeInclusive<i32>) -> impl Iterator<Item = BlockPos> + Clone {
    xs.map(move |x| at(x, z))
}

fn settled(state: &TickState, cells: impl Iterator<Item = BlockPos> + Clone, total: u32) {
    let count = cells.clone().count() as u32;
    let range = total / count..=total.div_ceil(count);
    let mut actual = 0;
    for p in cells {
        let q = water(state, p);
        assert!(
            range.contains(&q),
            "{p:?}: {q} q, expected {range:?} at tick {}",
            state.tick
        );
        actual += q;
    }
    assert_eq!(actual, total, "tick {}", state.tick);
}

fn wall(state: &mut TickState, cells: impl IntoIterator<Item = BlockPos>) -> u32 {
    let stone = state.registry.states.stone;
    let mut displaced = 0;
    for p in cells {
        displaced += water(state, p);
        edit(state, p, stone);
        assert_eq!(hydro::free(state, p, Fluid::Water), None);
    }
    displaced
}

fn edit(state: &mut TickState, p: BlockPos, block: u32) {
    state.world.set_block(p.x, p.y, p.z, block);
    state.world.fold_overlay();
    crate::fluids::schedule(state, &[(p, block)]);
}

fn run(state: &mut TickState, ticks: usize) {
    for _ in 0..ticks {
        run_tick(state, &[]);
    }
}

fn ticket(state: &mut TickState, x: i32, z: i32) {
    state
        .tickets
        .insert(format!("test:bed_{x}_{z}"), (ChunkPos { x, z }, 0));
}

fn admit(state: &mut TickState) {
    let loaded = state.world.ensure_blocking(&state.desired_chunks());
    state.refresh_active_chunks(state.tick);
    crate::fluids::hydrate(state, &loaded, &[]);
}

fn flat() -> TickState {
    let registry = Arc::new(crate::tick_tests::full_registry());
    let world = crate::horde_bench::flat_world(&registry);
    let mut state = TickState::new(registry, world, 0, 512);
    for x in 0..=2 {
        for z in 0..=1 {
            ticket(&mut state, x, z);
        }
    }
    admit(&mut state);
    state
}

// A roof above the headroom isolates transfers from clear-sky evaporation.
// The bed, the lip and the entire horizontal flow plane stay unobstructed.
fn roof(state: &mut TickState, cells: impl IntoIterator<Item = BlockPos>) {
    let stone = state.registry.states.stone;
    for p in cells {
        state.world.set_block(p.x, Y + 2, p.z, stone);
    }
}

// Build an ordinary dry channel. Only a normal source edit wakes the liquid.
fn trench(state: &mut TickState, height: impl Fn(i32, i32) -> Option<i32>) {
    let stone = state.registry.states.stone;
    for x in 0..=42 {
        for z in 2..=28 {
            let bed = height(x, z).unwrap_or(Y + 1) - 1;
            for y in Y - 2..=bed {
                state.world.set_block(x, y, z, stone);
            }
        }
    }
    state.world.fold_overlay();
}

#[test]
fn flowing_front_turns_branches_drops_and_drains_after_cutting_the_feed() {
    let mut state = flat();
    let states = state.registry.states;
    for x in [-2, -1] {
        ticket(&mut state, x, 0);
    }
    admit(&mut state);
    trench(&mut state, |x, z| {
        let main = (2..=40).contains(&x) && (6..=10).contains(&z);
        let turn = (19..=21).contains(&x) && (11..=24).contains(&z);
        let bend = (9..=18).contains(&x) && (22..=24).contains(&z);
        (main || turn || bend).then_some(if x >= 28 { Y - 1 } else { Y })
    });
    // A level 21×5 head pond ending at the original inlet. Even a full lower
    // reach (65 buckets) leaves 320 layers for the 302 upstream bed cells.
    for x in -19..=2 {
        for z in 5..=11 {
            state.world.set_block(x, Y - 1, z, states.stone);
            if x == -19 || matches!(z, 5 | 11) {
                state.world.set_block(x, Y, z, states.stone);
            } else if (x, z) != (2, 8) {
                state.world.set_block(x, Y, z, states.water);
            }
        }
    }
    let lanes =
        |xs: std::ops::RangeInclusive<i32>| xs.flat_map(|x| (6..=10).map(move |z| at(x, z)));
    let pond = lanes(-18..=2);
    let gate = lanes(12..=12);
    let upper = lanes(3..=11);
    let tail = lanes(13..=40)
        .chain(lanes(28..=40).map(|p| BlockPos { y: Y - 1, ..p }))
        .chain((11..=21).flat_map(|z| row(z, 19..=21)))
        .chain((22..=24).flat_map(|z| row(z, 9..=21)));
    roof(&mut state, lanes(-18..=40));
    roof(&mut state, (11..=21).flat_map(|z| row(z, 19..=21)));
    roof(&mut state, (22..=24).flat_map(|z| row(z, 9..=21)));
    edit(&mut state, at(2, 8), states.water);
    let stock = 105 * BUCKET;
    assert_eq!(mass(&state, pond.clone()), stock);
    let mut crossing = None;
    for n in 1..=95 {
        let (output, _, _) = run_tick(&mut state, &[]);
        for change in output.changes.blocks.iter() {
            if change.position == at(16, 8) {
                assert_eq!(change.state, get(&state, change.position));
                assert!(water(&state, change.position) >= LAYER);
                crossing.get_or_insert(n);
            }
        }
    }
    let front = [6, 7, 8, 9, 10].map(|z| (2..=40).rfind(|&x| water(&state, at(x, z)) >= LAYER));
    assert_eq!(water(&state, at(26, 8)), 0, "no instantaneous fill");
    assert_eq!(
        stock - mass(&state, pond.clone()),
        mass(
            &state,
            upper.clone().chain(gate.clone()).chain(tail.clone())
        )
    );
    run(&mut state, 260);
    let lower = BlockPos {
        y: Y - 1,
        ..at(40, 8)
    };
    let probes = [at(16, 6), at(16, 10), at(19, 19), at(9, 23), lower];
    let before = probes.map(|p| water(&state, p));
    assert_eq!(
        get(&state, at(34, 8)),
        states.air,
        "no climbing out of the lower reach"
    );
    let left = mass(&state, pond.clone());
    let inlet = mass(&state, upper.clone());
    let downstream = mass(&state, tail.clone());
    let removed = wall(&mut state, gate.clone());
    assert!(left < stock && downstream > 0, "no delivery past x=12");
    assert_eq!(stock - left, inlet + removed + downstream);
    run(&mut state, 320);
    assert_eq!(mass(&state, pond.chain(upper)), left + inlet);
    assert_eq!(mass(&state, tail), downstream);
    for p in gate {
        assert_eq!(get(&state, p), states.stone);
    }
    let after = [at(13, 6), at(13, 10), at(19, 19), at(9, 23), lower].map(|p| water(&state, p));
    assert!(
        matches!(crossing, Some(70..=95)),
        "published crossing: {crossing:?}, front at 95: {front:?}; at 355: {before:?}, reservoir={left}, inlet={inlet}, tail={downstream}, after={after:?}"
    );
    assert!(
        before.iter().all(|&q| q >= LAYER),
        "355 ticks: {probes:?}={before:?}, pond={left}, tail={downstream}; after cut {after:?}"
    );
    for pos in [at(2, 8), at(11, 8)] {
        assert!(water(&state, pos) >= LAYER, "inlet at {pos:?}");
    }
    assert!(after.iter().all(|&q| q >= LAYER), "retained: {after:?}");
}

#[test]
fn both_banks_wet_before_a_side_drop_then_drain_when_the_inlet_closes() {
    let mut state = flat();
    let s = state.registry.states;
    trench(&mut state, |x, z| match (x, z) {
        (6..=13, 9) | (14..=19, 8..=10) | (16, 11) => Some(Y),
        (16, 12..=18) => Some(Y - 1),
        _ => None,
    });
    for p in row(9, 6..=12) {
        edit(&mut state, p, s.water);
    }
    let pond = row(9, 6..=12);
    let tail = (8..=10)
        .flat_map(|z| row(z, 14..=19))
        .chain((11..=18).map(|z| at(16, z)))
        .chain((12..=18).map(|z| BlockPos {
            y: Y - 1,
            ..at(16, z)
        }));
    roof(&mut state, row(9, 6..=13).chain(tail.clone()));
    state.world.fold_overlay();
    let stock = 7 * BUCKET;
    assert_eq!(mass(&state, pond.clone()), stock);
    let outlet = BlockPos {
        y: Y - 1,
        ..at(16, 18)
    };
    let probes = [at(16, 8), at(16, 10), at(16, 11), outlet];
    let mut banks = None;
    let mut drop = None;
    for n in 1..=160 {
        run(&mut state, 1);
        if water(&state, probes[0]) >= LAYER && water(&state, probes[1]) >= LAYER {
            banks.get_or_insert(n);
        }
        if water(&state, BlockPos { z: 12, ..outlet }) >= LAYER {
            drop.get_or_insert(n);
        }
    }
    let fed = probes.map(|p| water(&state, p));
    assert_eq!(get(&state, at(16, 7)), s.stone);
    let left = mass(&state, pond.clone());
    let downstream = mass(&state, tail.clone());
    let removed = wall(&mut state, [at(13, 9)]);
    assert_eq!(stock - left, downstream + removed);
    // Restore head behind the closed gate. The fresh charge must stay on
    // that side until the gate is actually reopened.
    let refill = BUCKET - water(&state, at(6, 9));
    assert!(refill > 0);
    edit(&mut state, at(6, 9), s.water);
    run(&mut state, 160);
    settled(&state, pond.clone(), left + refill);
    assert_eq!(mass(&state, tail.clone()), downstream);
    assert_eq!(get(&state, at(13, 9)), s.stone);
    let closed = probes.map(|p| water(&state, p));
    edit(&mut state, at(13, 9), s.air);
    run(&mut state, 160);
    let after = mass(&state, tail);
    let reopened = probes.map(|p| water(&state, p));
    assert_eq!(
        left + refill + downstream,
        mass(&state, pond) + after + water(&state, at(13, 9))
    );
    assert!(
        matches!((banks, drop), (Some(a), Some(b)) if a < b),
        "banks={banks:?}, drop={drop:?}"
    );
    assert!(
        fed.iter().all(|&q| (LAYER..BUCKET).contains(&q)),
        "banks/lip/outlet at 160: {fed:?}, closed={closed:?}, reopened={reopened:?}"
    );
    assert!(
        closed.iter().all(|&q| q >= LAYER),
        "retained: {closed:?}; 160={fed:?}, 480={reopened:?}, left={left}, downstream={downstream}"
    );
    assert!(after > downstream, "opening the inlet did not restore flow");
}

fn pressure_and_surface_scene() -> TickState {
    let mut state = flat();
    let full = state.registry.states.water;
    let fluid = mc_data::Identifier::parse("minecraft:water").unwrap();
    let square = |left| (3..=10).flat_map(move |z| row(z, left..=left + 7));
    let pipe = at(12, 3);
    let single = at(25, 5);
    let pour = at(30, 5);
    let notch = at(20, 5);
    trench(&mut state, |x, z| {
        let pond = (3..=10).contains(&z) && matches!(x, 2..=9 | 12..=19);
        (pond || (z == 5 && matches!(x, 20 | 25 | 30 | 31))).then_some(Y)
    });
    let surface = square(2).chain(square(12)).chain([single, pour]);
    roof(&mut state, surface.clone().chain([notch, at(31, 5)]));
    for p in surface {
        state.world.set_block(p.x, Y, p.z, full);
    }
    for p in square(12) {
        state.world.set_block(p.x, Y - 1, p.z, full);
    }
    state.world.fold_overlay();

    // 62 complete 8x8 searches and a single sealed cell leave 127 visits.
    // The second pond needs 64 below the surface (no outlet) and 64 above.
    // Put the cheap pour first in insertion order but last in priority.
    for p in square(2).take(62).chain([single]) {
        assert!(state.fluid_ticks.schedule(p, &fluid, 0, -2));
    }
    assert!(state.fluid_ticks.schedule(pour, &fluid, 0, 2));
    assert!(state.fluid_ticks.schedule(pipe, &fluid, 0, 1));
    state
}

#[test]
fn extra_searches_reach_the_pressurised_notch_before_the_cheap_pour() {
    // With a single additional visit the pressure + fallback reservation
    // fits exactly. The following pour still cannot reserve a whole window.
    for (extra, paid) in [(1, false), (4096, true)] {
        let mut state = pressure_and_surface_scene();
        let old = state.fluid_ticks.image();
        state
            .tick_control
            .replay_flow_allowance([extra, 0, 0])
            .unwrap();
        run(&mut state, 1);
        let pond = (3..=10).flat_map(|z| row(z, 12..=19)).chain([at(20, 5)]);
        settled(&state, pond, 64 * BUCKET);
        let edge = at(31, 5);
        assert_eq!(water(&state, edge), if paid { BUCKET / 2 } else { 0 });
        assert_eq!(mass(&state, row(5, 30..=31)), BUCKET);
        if !paid {
            assert_eq!(state.fluid_ticks.image().due[0], old.due[64]);
            run(&mut state, 1);
            settled(&state, row(5, 30..=31), BUCKET);
        }
    }
}

#[test]
fn a_spent_head_beyond_the_cut_wets_the_next_bank_from_its_returned_row() {
    let mut state = pressure_and_surface_scene();
    let b = state.registry.states;
    let source = at(5, 14);
    let middle = at(6, 14);
    let last = at(8, 14);
    let reach = row(14, 5..=8);
    roof(&mut state, reach.clone());
    for (x, id) in [(5, b.water), (6, b.water_levels[2]), (7, b.air), (8, b.air)] {
        state.world.set_block(x, Y, 14, id);
    }
    state.world.fold_overlay();
    let total = mass(&state, reach.clone());
    let full = mc_data::Identifier::parse("minecraft:water").unwrap();
    let flow = mc_data::Identifier::parse("minecraft:flowing_water").unwrap();
    assert!(state.fluid_ticks.schedule(source, &full, 0, -3));
    assert!(state.fluid_ticks.schedule(middle, &flow, 0, 3));
    let start = state.fluid_ticks.image();
    let tail = start.due.last().unwrap();
    assert_eq!(tail.pos, [middle.x, Y, middle.z]);
    // The early pour reserves the middle. The pressure job then hits the
    // visit limit before we can examine that middle cell's own row.
    run(&mut state, 1);
    settled(&state, row(14, 5..=7), total);
    assert_eq!(water(&state, last), 0);
    let waiting = state.fluid_ticks.image();
    assert_eq!(state.world.hydro.stats.flow_deferred, 3);
    assert_eq!(&waiting.due[..3], &start.due[start.due.len() - 3..]);
    // No new edit. The wake-ups from the pour are still four ticks away.
    run(&mut state, 1);
    assert_eq!(water(&state, last), total / 4);
    settled(&state, reach, total);
}

#[test]
fn a_pressure_search_and_its_surface_fallback_keep_the_original_queue_suffix() {
    let mut state = pressure_and_surface_scene();
    let square = |left| (3..=10).flat_map(move |z| row(z, left..=left + 7));
    let notch = at(20, 5);
    let original = state.fluid_ticks.image();
    run(&mut state, 1);
    let stats = &state.world.hydro.stats;
    assert_eq!(
        (
            stats.flow_admitted,
            stats.flow_completed,
            stats.flow_deferred
        ),
        (65, 63, 2)
    );
    let next = state.fluid_ticks.image();
    assert_eq!(&next.due[..2], &original.due[63..]);
    assert_eq!(water(&state, notch), 0);
    assert_eq!(water(&state, at(31, 5)), 0);
    run(&mut state, 1);
    settled(&state, square(12).chain([notch]), 64 * BUCKET);
    settled(&state, row(5, 30..=31), BUCKET);
    assert!(state.fluid_ticks.image().due.iter().all(|t| t.deadline > 0));
}

#[test]
fn level_pools_do_not_delay_a_later_pour_due_in_the_same_wave() {
    let mut state = flat();
    let s = state.registry.states;
    // Each thin pond has a dry notch, but not one spare layer to wet it.
    // Scheduling every wet cell must not turn one survey into 56 surveys.
    let ponds = [2, 12]
        .into_iter()
        .flat_map(|left| (3..=9).flat_map(move |z| row(z, left..=left + 7)));
    trench(&mut state, |x, z| {
        let pond = (3..=9).contains(&z) && matches!(x, 2..=9 | 12..=19);
        (pond || (z == 5 && matches!(x, 10 | 20 | 30 | 31))).then_some(Y)
    });
    roof(&mut state, ponds.clone().chain(row(5, 30..=31)));
    for p in ponds.clone() {
        edit(&mut state, p, s.water_levels[7]);
    }
    edit(&mut state, at(30, 5), s.water);
    run(&mut state, 4);
    assert_eq!(water(&state, at(31, 5)), 0);
    run(&mut state, 1);
    settled(&state, ponds, 112 * LAYER);
    assert_eq!(water(&state, at(10, 5)) + water(&state, at(20, 5)), 0);
    let stats = &state.world.hydro.stats;
    assert_eq!(
        water(&state, at(31, 5)),
        BUCKET / 2,
        "admitted={}, deferred={}",
        stats.flow_admitted,
        stats.flow_deferred
    );
    assert_eq!(water(&state, at(30, 5)), BUCKET / 2);
    assert_eq!(stats.flow_deferred, 0);
}

#[test]
fn a_long_reach_has_a_finite_front_then_stops_emitting_changes() {
    let mut state = flat();
    let s = state.registry.states;
    for x in 3..=7 {
        ticket(&mut state, x, 0);
    }
    admit(&mut state);
    let reaches = [(8, 1), (12, 13)];
    for (z, buckets) in reaches {
        for x in 0..=122 {
            state.world.set_block(x, Y - 1, z, s.stone);
            for bank in [z - 1, z + 1] {
                state.world.set_block(x, Y, bank, s.stone);
            }
        }
        for x in [1, 122] {
            state.world.set_block(x, Y, z, s.stone);
        }
        roof(&mut state, row(z, 2..=121));
        for p in row(z, 2..=1 + buckets) {
            edit(&mut state, p, s.water);
        }
    }
    run(&mut state, 520);
    // The geometric limit is an upper bound: a long reach can retain
    // fractions behind the front. No gap or unpaid wet cell is allowed.
    let check = |s: &TickState| {
        for (z, buckets) in reaches {
            let mut wet = 0;
            let mut stock = 0;
            for p in row(z, 2..=121) {
                let q = water(s, p);
                if q >= LAYER {
                    assert_eq!(p.x, 2 + wet, "gap before {p:?}");
                    wet += 1;
                } else {
                    assert_eq!(q, 0, "unsupported film at {p:?}");
                }
                stock += q;
            }
            assert_eq!(stock, buckets as u32 * BUCKET);
            if buckets == 1 {
                assert_eq!(wet, 8);
            } else {
                assert!((97..=8 * buckets).contains(&wet), "front size {wet}");
            }
        }
    };
    check(&state);
    for _ in 0..20 {
        let (out, _, _) = run_tick(&mut state, &[]);
        assert!(
            !out.changes
                .blocks
                .iter()
                .any(|change| change.position.y == Y && matches!(change.position.z, 8 | 12)),
            "a stationary reach must not cycle"
        );
    }
    check(&state);
}

#[test]
fn a_moving_waterfall_must_not_strand_the_pool_at_its_lip() {
    let mut state = flat();
    let s = state.registry.states;
    // Only the shaft depth differs. In both lanes the initial lip layer
    // falls at tick 5, leaving an entire bucket with a single open outlet.
    let lanes = [(6, 1), (10, 3)];
    for (z, depth) in lanes {
        for x in 2..=5 {
            for dz in -1..=1 {
                let top = match (x, dz) {
                    (3, 0) => Y - depth - 1,
                    (4, 0) => Y - 1,
                    _ => Y,
                };
                for y in Y - depth - 1..=top {
                    state.world.set_block(x, y, z + dz, s.stone);
                }
            }
        }
        roof(&mut state, row(z, 3..=4));
        edit(&mut state, at(3, z), s.water_levels[7]);
        edit(&mut state, at(4, z), s.water);
    }
    run(&mut state, 5);
    for (z, _) in lanes {
        assert_eq!(water(&state, at(4, z)), BUCKET);
        assert_eq!(water(&state, at(3, z)), 0);
        assert_eq!(
            water(
                &state,
                BlockPos {
                    y: Y - 1,
                    ..at(3, z)
                }
            ),
            LAYER
        );
    }
    run(&mut state, 10);
    for (z, depth) in lanes {
        let shaft = (0..=depth).map(|dy| BlockPos {
            y: Y - dy,
            ..at(3, z)
        });
        let delivered = mass(&state, shaft);
        let pool = water(&state, at(4, z));
        assert_eq!(pool + delivered, BUCKET + LAYER);
        assert!(
            delivered > LAYER,
            "depth={depth}: pool={pool}, shaft={delivered}"
        );
    }
}

#[test]
fn closing_a_cold_chunk_does_not_create_a_dam_or_force_a_load() {
    let mut state = flat();
    let states = state.registry.states;
    trench(&mut state, |x, z| {
        ((2..=28).contains(&x) && z == 8).then_some(Y)
    });
    state.tickets.remove("test:bed_1_0");
    roof(&mut state, row(8, 2..=28));
    for p in row(8, 2..=5) {
        edit(&mut state, p, states.water);
    }
    run(&mut state, 120);
    assert!(!state.world.is_block_active(1, 0));
    let stock = 4 * BUCKET;
    settled(&state, row(8, 2..=15), stock);
    assert_eq!(
        mass(&state, row(8, 16..=28)),
        0,
        "never write a cold target"
    );
    ticket(&mut state, 1, 0);
    run(&mut state, 5);
    assert_eq!(water(&state, at(16, 8)), 0);
    run(&mut state, 1);
    assert!(water(&state, at(16, 8)) >= LAYER);
    assert_eq!(water(&state, at(17, 8)), 0);
    run(&mut state, 104);
    settled(&state, row(8, 2..=28), stock);
    let east =
        |s: &TickState| -> [u32; 13] { std::array::from_fn(|i| water(s, at(16 + i as i32, 8))) };
    let frozen = east(&state);
    state.tickets.remove("test:bed_1_0");
    let left = stock - water(&state, at(2, 8));
    edit(&mut state, at(2, 8), states.air);
    run(&mut state, 100);
    assert!(!state.world.is_block_active(1, 0));
    assert_eq!(east(&state), frozen);
    assert_eq!(mass(&state, row(8, 2..=28)), left);
    ticket(&mut state, 1, 0);
    run(&mut state, 180);
    settled(&state, row(8, 2..=28), left);
    assert!(
        water(&state, at(28, 8)) < frozen[12],
        "tail paid for the cut"
    );
}

fn claim(state: &mut TickState, minimum: [i32; 3], maximum: [i32; 3]) {
    state.plugins.set_domain(
        "towns",
        "player-zones",
        serde_json::json!({
            "reach": {"dimension":"minecraft:overworld", "minimum":minimum,
                "maximum":maximum, "allowed_actors":[uuid::Uuid::nil().to_string()],
                "public_use":true}
        }),
    );
    crate::plugin_player::restore(state).unwrap();
}

#[test]
fn extra_water_never_washes_a_crop_mixes_lava_or_enters_a_claim() {
    let mut state = flat();
    let s = state.registry.states;
    trench(&mut state, |x, z| {
        ((2..=35).contains(&x) && matches!(z, 6 | 12 | 18)).then_some(Y)
    });
    let wheat = state
        .registry
        .blocks
        .block(&mc_data::Identifier::parse("minecraft:wheat").unwrap())
        .unwrap()
        .default
        .0;
    let farmland = state
        .registry
        .blocks
        .by_name_and_props(
            &mc_data::Identifier::parse("minecraft:farmland").unwrap(),
            &[("moisture".to_owned(), "7".to_owned())],
        )
        .unwrap()
        .0;
    state.world.set_block(20, Y - 1, 6, farmland);
    state.world.set_block(20, Y, 6, wheat);
    // The lava is in a side pocket with no native tick; no new wet contact
    // may be made with it, including from the dry channel next to the pocket.
    state.world.set_block(20, Y, 13, s.lava_levels[0]);
    state.world.fold_overlay();
    claim(&mut state, [20, Y, 18], [20, Y, 18]);
    // Eighteen layers reach the crop and side pocket without buying a
    // nineteenth wet cell. The claim has to resist a real surplus.
    for z in [6, 12, 18] {
        roof(&mut state, row(z, 2..=35));
        edit(&mut state, at(2, z), s.water);
        edit(&mut state, at(3, z), s.water);
        let last = if z == 18 { s.water } else { s.water_levels[6] };
        edit(&mut state, at(4, z), last);
    }
    run(&mut state, 180);
    for z in [6, 12, 18] {
        let stock = if z == 18 { 3 * BUCKET } else { 18 * LAYER };
        settled(&state, row(z, 2..=19), stock);
        assert_eq!(get(&state, at(16, z)), s.water_levels[7], "control z={z}");
        assert_eq!(mass(&state, row(z, 21..=35)), 0, "unbreached z={z}");
    }
    let crop = state
        .registry
        .blocks
        .by_id(BlockStateId(get(&state, at(20, 6))))
        .unwrap();
    assert_eq!(crop.block.id.path(), "wheat");
    assert_eq!(get(&state, at(20, 13)), s.lava_levels[0]);
    assert_eq!(hydro::free(&state, at(20, 6), Fluid::Water), None);
    assert_eq!(water(&state, at(20, 12)), 0);
    assert!(crate::plugin_player::protects_cell(&state, at(20, 18)));
    assert_eq!(water(&state, at(20, 18)), 0);
}

fn load(config: &CoreConfig) -> TickState {
    let mut state = recover_dimension_state(config, Dimension::Overworld).unwrap();
    for dimension in [Dimension::Nether, Dimension::End] {
        state.other_dimensions.insert(
            dimension,
            Box::new(recover_dimension_state(config, dimension).unwrap()),
        );
    }
    for x in 0..=1 {
        ticket(&mut state, x, 0);
    }
    admit(&mut state);
    state
}

fn durable_ticks(state: &mut TickState, writer: &mut JournalWriter, count: usize) {
    for _ in 0..count {
        let (out, _, _) = run_tick(state, &[]);
        let entries = journal_entries_for_tick(state, &out).unwrap();
        writer.append(out.tick, out.tick, &entries).unwrap();
    }
    writer.flush().unwrap();
}

fn checkpoint(
    state: &mut TickState,
    dir: &std::path::Path,
    writer: &mut JournalWriter,
    manifest: &mut CheckpointManifest,
) {
    let (tx, rx) = journal_work_channel();
    let (done, _ack) = std::sync::mpsc::channel();
    assert!(start_checkpoint(state, &tx, &done, state.tick));
    let JournalWork::Checkpoint(job) = rx.recv().unwrap() else {
        panic!("checkpoint capture")
    };
    let (written, _, _) = write_checkpoint(dir, &job, &state.plugins, writer, manifest).unwrap();
    state.world.mark_flushed(&written);
    state.fluid_ticks.acknowledge_flushed(&job.fluid_ticks);
}

#[test]
fn legacy_orphan_does_not_pop_a_bank_crop_or_start_a_falling_floor() {
    let mut state = flat();
    let s = state.registry.states;
    let cane = state
        .registry
        .blocks
        .block(&mc_data::Identifier::parse("minecraft:sugar_cane").unwrap())
        .unwrap()
        .default
        .0;
    let crop = BlockPos {
        y: Y + 1,
        ..at(5, 4)
    };
    let floor = BlockPos {
        y: Y + 1,
        ..at(5, 9)
    };
    // The bank is solid but the plant on it would lose its only water.
    // The other orphan sits over sand with no pending gravity update.
    claim(&mut state, [5, Y + 1, 4], [5, Y + 1, 9]);
    assert!(crate::plugin_player::protects_cell(&state, crop));
    assert!(crate::plugin_player::protects_cell(&state, floor));
    state.world.set_block(5, Y, 4, s.dirt);
    state.world.set_block(5, Y + 1, 4, cane);
    state.world.set_block(4, Y, 4, s.water_levels[7]);
    state.world.set_block(5, Y + 1, 9, s.sand);
    state.world.set_block(5, Y + 2, 9, s.water_levels[7]);
    state.world.set_block(10, Y + 2, 11, s.water_levels[7]);
    state.world.fold_overlay();
    run(&mut state, 10);
    assert_eq!(state.world.block_at(10, Y + 2, 11), Some(s.air));
    let support = at(4, 4);
    let below = BlockPos {
        y: Y - 1,
        ..support
    };
    assert_eq!(mass(&state, [support, below]), LAYER);
    for (x, y, z) in [(5, Y + 2, 9), (10, Y + 1, 11)] {
        assert_eq!(water(&state, BlockPos { x, y, z }), LAYER);
    }
    assert_eq!(get(&state, floor), s.sand);
    let plant = state
        .registry
        .blocks
        .by_id(BlockStateId(get(&state, crop)))
        .unwrap();
    assert_eq!(plant.block.id.path(), "sugar_cane");
}

#[test]
fn legacy_recession_cannot_relay_a_wake_down_into_a_claim() {
    let mut state = flat();
    let s = state.registry.states;
    let top = BlockPos {
        y: Y + 1,
        ..at(5, 8)
    };
    let lip = BlockPos { x: 6, ..top };
    let bottom = at(5, 8);
    for x in 4..=7 {
        for z in 7..=9 {
            for y in Y - 1..=Y + 1 {
                state.world.set_block(x, y, z, s.stone);
            }
        }
    }
    // Give the lip a real drain. A level layer cannot just disappear.
    state.world.set_block(lip.x, Y, lip.z, s.air);
    for p in [top, lip, bottom] {
        state.world.set_block(p.x, p.y, p.z, s.water_levels[7]);
    }
    state.world.fold_overlay();
    claim(&mut state, [5, Y, 8], [5, Y, 8]);
    assert!(crate::plugin_player::protects_cell(&state, bottom));
    assert!(!crate::plugin_player::protects_cell(&state, top));
    assert!(state.fluid_ticks.image().due.is_empty());
    // Removing the lip leaves the top with no lateral or upper neighbour.
    // It is still connected to the claimed shallow cell directly below.
    run(&mut state, 6);
    assert_eq!(get(&state, lip), s.air);
    run(&mut state, 15);
    for p in [top, bottom, at(6, 8)] {
        assert_eq!(water(&state, p), LAYER);
    }
}

#[test]
fn legacy_orphans_do_not_tick_claims_or_powder_across_checkpoint_and_wal() {
    let dir = tempfile::tempdir().unwrap();
    let config = CoreConfig::new(dir.path().to_owned(), 42);
    let mut registry = CoreRegistry::load(None).unwrap();
    crate::plugin_startup::apply(
        &mut registry,
        &mc_plugin_host::DeploymentContribution::default(),
        None,
        &[],
    )
    .unwrap();
    let registry = Arc::new(registry);
    let s = registry.states;
    let shallow = s.water_levels[7];
    let named = |id| {
        registry
            .blocks
            .block(&mc_data::Identifier::parse(id).unwrap())
            .unwrap()
            .default
            .0
    };
    let powder = named("minecraft:white_concrete_powder");
    let concrete = named("minecraft:white_concrete");
    let mut chunk = mc_world::Chunk::empty(
        ChunkPos { x: 0, z: 0 },
        BlockStateId(s.air),
        mc_data::Identifier::parse("minecraft:plains").unwrap(),
    );
    // Give every run real banks: a failed cross-section reaching an absent
    // chunk would delay the recession independently of the claim.
    for x in 0..16 {
        for z in 0..16 {
            chunk.set_block(x, Y - 1, z, BlockStateId(s.stone));
            chunk.set_block(x, Y, z, BlockStateId(s.stone));
        }
    }
    // x=3 is claimed. Runs of touching orphans approach powder from both
    // scan directions. The last, unclaimed pair must drain on time.
    for x in 12..=13 {
        chunk.set_block(x, Y - 2, 13, BlockStateId(s.stone));
        chunk.set_block(x, Y - 1, 13, BlockStateId(s.air));
    }
    let runs = [
        (2, 2..=2),
        (4, 3..=3),
        (6, 3..=6),
        (8, 1..=2),
        (8, 4..=6),
        (8, 10..=10),
        (12, 2..=2),
        (13, 12..=13),
    ];
    for &(z, ref xs) in &runs {
        for x in xs.clone() {
            chunk.set_block(x as u8, Y, z as u8, BlockStateId(shallow));
        }
    }
    for (x, y, z) in [(3, Y, 2), (3, Y, 8), (10, Y - 1, 8), (3, Y, 12)] {
        chunk.set_block(x, y - 1, z, BlockStateId(s.stone));
        chunk.set_block(x, y, z, BlockStateId(powder));
    }
    // Opposite faces of the imported water: one claimed, one unclaimed.
    chunk.set_block(1, Y, 12, BlockStateId(powder));
    let native = at(2, 12);
    assert!(chunk.schedule_fluid_tick(mc_world::ScheduledFluidTick::new(
        native,
        mc_data::Identifier::parse("minecraft:flowing_water").unwrap(),
        14,
        0,
    )));
    chunk.status = "minecraft:full".into();
    fixture_store(&config)
        .unwrap()
        .fill_generated(
            crate::native_checkpoint::dimension_id(Dimension::Overworld),
            &[chunk],
            &registry.blocks,
            &registry.items,
        )
        .unwrap();
    let open = || {
        assert!(!crate::native_checkpoint::tests::store_open(&config));
        let store = fixture_store(&config).unwrap();
        let (mut state, manifest, _) =
            recover_tick_state(&config, &registry, &store, false, None, None).unwrap();
        ticket(&mut state, 0, 0);
        admit(&mut state);
        (state, manifest)
    };
    let (mut state, mut manifest) = open();
    claim(&mut state, [3, Y, 2], [3, Y, 12]);
    let observe = |state: &TickState| {
        assert!(state.players.is_empty());
        assert!(state.world.is_block_active(0, 0));
        assert!(!crate::plugin_player::protects_cell(state, at(2, 2)));
        let cells = [at(3, 2), at(3, 4), at(3, 6), at(3, 8), at(3, 12)];
        for cell in cells {
            assert!(crate::plugin_player::protects_cell(state, cell));
        }
        let claimed = cells.map(|p| get(state, p));
        let below = get(
            state,
            BlockPos {
                y: Y - 1,
                ..at(10, 8)
            },
        );
        let ids = [at(2, 2), at(4, 8), native, at(12, 13), at(13, 13)].map(|p| get(state, p));
        let due: Vec<_> = state
            .fluid_ticks
            .image()
            .due
            .into_iter()
            .map(|t| (t.pos, t.deadline))
            .collect();
        eprintln!(
            "tick={} players=0 claimed={claimed:?} below={below} water={ids:?} due={due:?}",
            state.tick
        );
        for &(z, ref xs) in &runs {
            for p in row(z, xs.clone()) {
                if z == 13 {
                    let lower = BlockPos { y: Y - 1, ..p };
                    let q = if state.tick < 6 { 0 } else { LAYER };
                    assert_eq!(water(state, lower), q);
                    assert_eq!(water(state, p), LAYER - q);
                } else {
                    assert_eq!(water(state, p), LAYER);
                }
            }
        }
        let outside = if state.tick < 14 { powder } else { concrete };
        assert_eq!(get(state, at(1, 12)), outside);
        (claimed, below, ids)
    };
    let intact = [powder, shallow, shallow, powder, powder];
    eprintln!(
        "air={} level7={shallow} powder={powder} concrete={concrete}",
        s.air
    );
    assert_eq!(observe(&state), (intact, powder, [shallow; 5]));
    let imported = state.fluid_ticks.image().due;
    assert_eq!(imported.len(), 1);
    assert_eq!((imported[0].pos, imported[0].deadline), ([2, Y, 12], 14));
    let mut writer = JournalWriter::open_test(dir.path(), 32).unwrap();
    durable_ticks(&mut state, &mut writer, 1);
    assert_eq!(observe(&state), (intact, powder, [shallow; 5]));
    let pending = state.fluid_ticks.image().due;
    for x in [12, 13] {
        assert!(
            pending
                .iter()
                .any(|t| t.pos == [x, Y, 13] && t.deadline == 6)
        );
    }
    checkpoint(&mut state, dir.path(), &mut writer, &mut manifest);
    drop((writer, state));
    let (mut state, manifest) = open();
    assert_eq!((manifest.tick, state.tick), (1, 1));
    assert_eq!(state.fluid_ticks.image().due, pending);
    assert_eq!(observe(&state), (intact, powder, [shallow; 5]));
    let mut writer = JournalWriter::open_recovered_test(dir.path(), 32, 1, 1).unwrap();
    durable_ticks(&mut state, &mut writer, 4);
    assert_eq!(observe(&state), (intact, powder, [shallow; 5]));
    durable_ticks(&mut state, &mut writer, 1);
    let at_six = observe(&state);
    durable_ticks(&mut state, &mut writer, 5);
    let at_eleven = observe(&state);
    drop((writer, state));
    let (mut state, manifest) = open();
    assert_eq!((manifest.tick, state.tick), (1, 11));
    assert_eq!(observe(&state), at_eleven, "fsynced WAL");
    assert_eq!(state.fluid_ticks.image().due, imported);
    run(&mut state, 2);
    let before = observe(&state);
    run(&mut state, 1);
    let after = observe(&state);
    run(&mut state, 15);
    assert_eq!(observe(&state), after, "no delayed neighbour wake");
    for (claimed, floor, water) in [at_six, at_eleven, before] {
        assert_eq!(claimed, intact);
        assert_eq!(floor, powder);
        assert_eq!(&water[2..], &[shallow, s.air, s.air]);
    }
    assert_eq!(
        after,
        (intact, powder, [shallow, shallow, shallow, s.air, s.air])
    );
}

// A settled save, not a source placement: only the receiving column is
// initially loaded. West holds the supply; north closes the corner at z=16.
fn old_seam(config: &CoreConfig) -> TickState {
    let registry = CoreRegistry::load(None).unwrap();
    let s = registry.states;
    // The fence already connects to the three stone walls around it.
    let fence = registry
        .blocks
        .by_name_and_props_or_default(
            &mc_data::Identifier::parse("minecraft:oak_fence").unwrap(),
            &["east", "north", "south"].map(|side| (side.into(), "true".into())),
        )
        .unwrap()
        .0;
    let chunks = [(0, 0), (0, 1), (1, 0), (1, 1)].map(|(cx, cz)| {
        let mut chunk = mc_world::Chunk::empty(
            ChunkPos { x: cx, z: cz },
            BlockStateId(s.air),
            mc_data::Identifier::parse("minecraft:plains").unwrap(),
        );
        for dx in 0..16u8 {
            for dz in 0..16u8 {
                let x = cx * 16 + i32::from(dx);
                let z = cz * 16 + i32::from(dz);
                let id = match (x, z) {
                    // Eight layers end at the corner, with no spare layer to
                    // turn south until the northern feeder is admitted.
                    (9..=16, 16) => s.water_levels[7],
                    (15, 15) => s.water,
                    (9..=16, 24 | 27) => s.water_levels[(x - 9) as usize],
                    (8..=15, 21) => s.water_levels[(x - 8) as usize],
                    (16, 21 | 30) => s.water_levels[7],
                    (16, 17..=18) | (17..=20, 21) => s.air,
                    (17, 24) => fence,
                    _ => s.stone,
                };
                chunk.set_block(dx, Y - 1, dz, BlockStateId(s.stone));
                chunk.set_block(dx, Y, dz, BlockStateId(id));
                if (x, z) == (16, 27) {
                    chunk.set_block(dx, Y + 1, dz, BlockStateId(s.stone));
                }
            }
        }
        chunk.status = "minecraft:full".into();
        chunk
    });
    fixture_store(config)
        .unwrap()
        .fill_generated(
            crate::native_checkpoint::dimension_id(Dimension::Overworld),
            &chunks,
            &registry.blocks,
            &registry.items,
        )
        .unwrap();
    let mut state = recover_dimension_state(config, Dimension::Overworld).unwrap();
    ticket(&mut state, 1, 1);
    admit(&mut state);
    state
}

#[test]
fn old_seam_waits_for_absent_feed_and_corner_then_drains_on_a_cut() {
    let dir = tempfile::tempdir().unwrap();
    let mut state = old_seam(&CoreConfig::new(dir.path().to_owned(), 42));
    let s = state.registry.states;
    for step in 1..=14 {
        run(&mut state, 1);
        assert!(!state.world.has_chunk(0, 1) && !state.world.has_chunk(1, 0));
        for z in [16, 21, 30] {
            assert_eq!(
                get(&state, at(16, z)),
                s.water_levels[7],
                "z={z} step={step}"
            );
        }
        assert_eq!(get(&state, at(16, 17)), s.air);
        assert_eq!(get(&state, at(17, 21)), s.air);
    }
    assert!(state.fluid_ticks.image().due.is_empty(), "no timer retries");

    state.tick_control.set_frozen(true);
    ticket(&mut state, 0, 1);
    admit(&mut state);
    run(&mut state, 12);
    assert_eq!(state.tick_control.game_ticks(state.tick), 14);
    assert_eq!(get(&state, at(16, 30)), s.water_levels[7]);
    assert_eq!(get(&state, at(17, 21)), s.air);
    for x in 8..=15 {
        assert_eq!(water(&state, at(x, 21)), (16 - x) as u32 * LAYER);
    }
    assert_eq!(water(&state, at(16, 21)), LAYER);
    assert!(state.fluid_ticks.image().due.is_empty());
    state.tick_control.set_frozen(false);
    run(&mut state, 32);
    assert_eq!(water(&state, at(16, 30)), LAYER, "dry west is not a sink");
    settled(&state, row(21, 8..=20), 37 * LAYER);
    settled(&state, row(16, 9..=16), 8 * LAYER);
    assert!(!state.world.has_chunk(1, 0) && !state.world.has_chunk(0, 0));
    assert_eq!(get(&state, at(16, 17)), s.air, "north is still unknown");
    ticket(&mut state, 1, 0);
    ticket(&mut state, 0, 0);
    admit(&mut state);
    run(&mut state, 24);
    let corner = row(16, 9..=16).chain([at(15, 15), at(16, 17), at(16, 18)]);
    settled(&state, corner, 8 * LAYER + BUCKET);
    let ends = [at(16, 16), at(16, 17), at(16, 18)];
    let retained = (mass(&state, ends), mass(&state, row(21, 16..=20)));
    let removed = wall(&mut state, [at(15, 16), at(15, 21)]);
    run(&mut state, 50);
    settled(&state, ends.into_iter(), retained.0);
    settled(&state, row(21, 16..=20), retained.1);
    let west = row(16, 9..=14).chain([at(15, 15)]).chain(row(21, 8..=14));
    assert_eq!(
        mass(&state, west) + removed + retained.0 + retained.1,
        53 * LAYER
    );
}

#[test]
fn old_seam_under_a_roof_or_beside_a_fence_keeps_its_missing_supplier() {
    let dir = tempfile::tempdir().unwrap();
    let mut state = old_seam(&CoreConfig::new(dir.path().to_owned(), 42));
    let s = state.registry.states;
    let ends = [at(16, 24), at(16, 27)];
    let fence = get(&state, at(17, 24));
    for step in 1..=14 {
        run(&mut state, 1);
        assert!(!state.world.has_chunk(0, 1));
        assert_eq!(
            ends.map(|p| get(&state, p)),
            [s.water_levels[7]; 2],
            "fence and roof at step {step}"
        );
    }
    ticket(&mut state, 0, 1);
    admit(&mut state);
    run(&mut state, 14);
    for p in ends {
        settled(&state, row(p.z, 9..=16), 36 * LAYER);
    }
    assert_eq!(wall(&mut state, ends.map(|p| at(15, p.z))), 54_000);
    run(&mut state, 14);
    assert_eq!(ends.map(|p| water(&state, p)), [27_000; 2]);
    for p in ends {
        settled(&state, row(p.z, 9..=14), 6 * 27_000);
    }
    assert_eq!(get(&state, at(17, 24)), fence);
    assert_eq!(
        get(
            &state,
            BlockPos {
                y: Y + 1,
                ..at(16, 27)
            }
        ),
        s.stone
    );
}

// One-step sumps keep each swept layer observable even after more waves.
fn catch_layer(state: &mut TickState, p: BlockPos) {
    let stone = state.registry.states.stone;
    roof(state, [p]);
    state.world.set_block(p.x, p.y - 2, p.z, stone);
    for (dx, dz) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
        state.world.set_block(p.x + dx, p.y - 1, p.z + dz, stone);
    }
}

#[test]
fn legacy_scan_rotates_busy_columns_and_revisits_changed_prefix_once() {
    let mut state = flat();
    let s = state.registry.states;
    // Enough candidates under falling water to interrupt within the section.
    for x in 0..16 {
        for z in 3..=12 {
            state.world.set_block(x, Y, z, s.water_levels[7]);
            state.world.set_block(x, Y + 1, z, s.water_levels[8]);
        }
    }
    for p in [at(5, 1), at(5, 14), at(21, 5)] {
        catch_layer(&mut state, p);
    }
    state.world.set_block(5, Y, 14, s.water_levels[7]);
    state.world.set_block(21, Y, 5, s.water_levels[7]);
    state.world.fold_overlay();
    run(&mut state, 1);
    // One new admission, no later nudge: include the changed prefix in
    // this pass, but do not strand the other chunk behind a dense section.
    state.world.set_block(5, Y, 1, s.water_levels[7]);
    state.world.fold_overlay();
    crate::fluids::hydrate(&mut state, &[ChunkPos { x: 0, z: 0 }], &[]);
    run(&mut state, 8);
    assert_eq!(get(&state, at(21, 5)), s.air, "later column starved");
    assert_eq!(
        water(
            &state,
            BlockPos {
                y: Y - 1,
                ..at(21, 5)
            }
        ),
        LAYER
    );
    run(&mut state, 20);
    for z in [1, 14] {
        assert_eq!(get(&state, at(5, z)), s.air, "unswept row z={z}");
        assert_eq!(
            water(
                &state,
                BlockPos {
                    y: Y - 1,
                    ..at(5, z)
                }
            ),
            LAYER
        );
    }
}

fn interrupted_scan(evict: bool) {
    let mut state = flat();
    let s = state.registry.states;
    let pos = ChunkPos { x: 0, z: 0 };
    // A lower section containing an ineligible level 7 still costs a full
    // palette scan. A restart at section zero can never reach the upper one.
    for p in [
        at(5, 5),
        at(21, 5),
        BlockPos {
            y: Y - 32,
            ..at(8, 5)
        },
    ] {
        catch_layer(&mut state, p);
    }
    state.world.set_block(5, Y - 33, 5, s.stone);
    state.world.set_block(5, Y - 32, 5, s.water_levels[7]);
    state.world.set_block(5, Y - 31, 5, s.water);
    state.world.set_block(5, Y, 5, s.water_levels[7]);
    state.world.set_block(21, Y, 5, s.water_levels[7]);
    state.world.fold_overlay();
    run(&mut state, 1);
    // New legacy contents behind the cursor must also get a turn.
    state.world.set_block(8, Y - 32, 5, s.water_levels[7]);
    state.world.fold_overlay();
    for _ in 0..16 {
        if evict {
            let mut keep = state.desired_chunks();
            keep.remove(&pos);
            let _ = state.world.capture_dirty(&Default::default());
            state
                .world
                .mark_flushed(&[(pos, state.world.storage_revision(pos))]);
            let removed = state.world.evict_outside(&keep);
            assert_eq!(removed, [pos]);
            crate::fluids::hydrate(&mut state, &[], &removed);
            admit(&mut state);
        } else {
            crate::fluids::hydrate(&mut state, &[pos], &[]);
        }
        run(&mut state, 1);
        let pending = state.fluid_ticks.image();
        for p in [[5, Y, 5], [8, Y - 32, 5]] {
            assert!(pending.due.iter().filter(|tick| tick.pos == p).count() <= 1);
        }
    }
    assert_eq!(get(&state, at(5, 5)), s.air, "upper orphan never reached");
    assert_eq!(
        state.world.block_at(8, Y - 32, 5),
        Some(s.air),
        "new prefix"
    );
    assert_eq!(get(&state, at(21, 5)), s.air, "later column starved");
    for (x, y) in [(5, Y - 1), (8, Y - 33), (21, Y - 1), (5, Y - 32)] {
        assert_eq!(water(&state, BlockPos { x, y, z: 5 }), LAYER);
    }
    assert_eq!(
        water(
            &state,
            BlockPos {
                x: 5,
                y: Y - 31,
                z: 5
            }
        ),
        BUCKET
    );
}

#[test]
fn legacy_scan_survives_repeated_admission_requests() {
    interrupted_scan(false);
}

#[test]
fn legacy_scan_survives_repeated_eviction_and_readmission() {
    interrupted_scan(true);
}

#[test]
fn old_settled_edge_resumes_from_a_checkpoint_and_fsynced_wal_then_recedes() {
    let dir = tempfile::tempdir().unwrap();
    let config = CoreConfig::new(dir.path().to_owned(), 42);
    let registry = CoreRegistry::load(None).unwrap();
    let s = registry.states;
    let store = fixture_store(&config).unwrap();
    // Legacy world: a natural source and its settled seven cells, zero
    // scheduled work. Store the actual blocks, not a handcrafted queue image.
    let chunks = [0, 1].map(|cx| {
        let mut chunk = mc_world::Chunk::empty(
            ChunkPos { x: cx, z: 0 },
            BlockStateId(s.air),
            mc_data::Identifier::parse("minecraft:plains").unwrap(),
        );
        for dx in 0..16u8 {
            let x = cx * 16 + i32::from(dx);
            chunk.set_block(dx, Y - 1, 8, BlockStateId(s.stone));
            for z in [7, 9] {
                chunk.set_block(dx, Y, z, BlockStateId(s.stone));
            }
            chunk.set_block(dx, Y + 2, 8, BlockStateId(s.stone));
            // A closed sump under the first flowing cell. Opening its lid at
            // the cut gives the disconnected water somewhere real to drain.
            if cx == 0 {
                for y in Y - 32..Y {
                    if matches!(x, 2 | 4) {
                        chunk.set_block(dx, y, 8, BlockStateId(s.stone));
                    } else if x == 3 {
                        for z in [7, 9] {
                            chunk.set_block(dx, y, z, BlockStateId(s.stone));
                        }
                    }
                }
                if x == 3 {
                    chunk.set_block(dx, Y - 33, 8, BlockStateId(s.stone));
                }
            }
            let id = match x {
                1 | 31 => s.stone,
                2..=9 => s.water_levels[(x - 2) as usize],
                _ => s.air,
            };
            chunk.set_block(dx, Y, 8, BlockStateId(id));
        }
        chunk.status = "minecraft:full".into();
        chunk
    });
    store
        .fill_generated(
            crate::native_checkpoint::dimension_id(Dimension::Overworld),
            &chunks,
            &registry.blocks,
            &registry.items,
        )
        .unwrap();
    drop(store);
    let mut state = load(&config);
    let mut writer = JournalWriter::open_test(dir.path(), 32).unwrap();
    let stock = 36 * LAYER;
    let surface =
        |s: &TickState| -> [u32; 29] { std::array::from_fn(|i| water(s, at(2 + i as i32, 8))) };
    let sump = |s: &TickState| -> [u32; 32] {
        std::array::from_fn(|i| {
            let y = Y - 1 - i as i32;
            water(s, BlockPos { y, ..at(3, 8) })
        })
    };
    assert_eq!(mass(&state, row(8, 2..=9)), stock);
    assert!(state.fluid_ticks.image().due.is_empty());
    durable_ticks(&mut state, &mut writer, 22);
    settled(&state, row(8, 2..=12), stock);
    assert_eq!(mass(&state, row(8, 13..=30)), 0);
    let saved = surface(&state);
    let deadlines = state.fluid_ticks.image().due;
    let mut manifest = read_manifest(&config).unwrap();
    let tick = state.tick;
    checkpoint(&mut state, dir.path(), &mut writer, &mut manifest);
    // Actually evict and re-admit the wet chunk from the saved world, not
    // just an inactive simulation ticket or a copied scheduler image.
    let removed = state.world.evict_outside(&Default::default());
    assert!(removed.contains(&ChunkPos { x: 0, z: 0 }));
    assert!(!state.world.has_chunk(0, 0));
    admit(&mut state);
    assert_eq!(surface(&state), saved);
    assert_eq!(state.fluid_ticks.image().due, deadlines);
    drop(state);
    let mut state = load(&config);
    assert_eq!(surface(&state), saved);
    assert_eq!(state.fluid_ticks.image().due, deadlines);
    durable_ticks(&mut state, &mut writer, 35);
    settled(&state, row(8, 2..=19), stock);
    assert_eq!(mass(&state, row(8, 20..=30)), 0);
    let extension = surface(&state);
    let pending = state.fluid_ticks.image().due;
    let before = state.tick;
    drop(state);
    drop(writer);
    let mut reopened = load(&config);
    assert_eq!(reopened.tick, before);
    assert_eq!(surface(&reopened), extension, "WAL-only extension");
    assert_eq!(reopened.fluid_ticks.image().due, pending);
    let mut writer = JournalWriter::open_recovered_test(dir.path(), 32, tick, before).unwrap();
    durable_ticks(&mut reopened, &mut writer, 90);
    settled(&reopened, row(8, 2..=30), stock);
    let remaining = stock - water(&reopened, at(2, 8));
    reopened.write_block(at(2, 8), s.air);
    reopened.write_block(
        BlockPos {
            y: Y - 1,
            ..at(3, 8)
        },
        s.air,
    );
    durable_ticks(&mut reopened, &mut writer, 50);
    let mid = (surface(&reopened), sump(&reopened));
    let below = mid.1.iter().sum::<u32>();
    assert!(below > 0 && below < remaining);
    assert_eq!(mid.0.iter().sum::<u32>() + below, remaining);
    let pending = reopened.fluid_ticks.image().due;
    drop(reopened);
    drop(writer);
    let mut draining = load(&config);
    assert_eq!((surface(&draining), sump(&draining)), mid, "WAL cut");
    assert_eq!(draining.fluid_ticks.image().due, pending);
    assert_eq!(get(&draining, at(2, 8)), s.air, "the cut survived the WAL");
    assert_eq!(
        get(&draining, at(30, 8)),
        s.water_levels[7],
        "mid-recession"
    );
    run(&mut draining, 200);
    let caught = sump(&draining);
    let end = surface(&draining);
    let delivered = caught.iter().sum::<u32>();
    assert_eq!(end.iter().sum::<u32>() + delivered, remaining);
    assert!(caught[31] >= LAYER, "water never reached the bottom");
    assert!(
        delivered > below,
        "recession stopped: sump {below} -> {delivered} q, surface {:?} -> {end:?}",
        mid.0
    );
}

#[test]
fn a_burst_publishes_only_final_flows_in_order_without_collapsing_other_writes() {
    for lanes in [1, 12] {
        let mut state = flat();
        let s = state.registry.states;
        let mut writes = vec![(at(0, 0), s.air), (at(0, 0), s.dirt)];
        let mut expected = writes.clone();
        for lane in 0..lanes {
            let x = lane * 3 + 2;
            let p = at(x, 4);
            for (dx, dz) in [(1, 0), (-1, 0), (0, -1)] {
                state.world.set_block(x + dx, Y, 4 + dz, s.stone);
            }
            state.world.set_block(x, Y - 1, 4, s.stone);
            state.world.set_block(x, Y - 1, 5, s.stone);
            edit(&mut state, p, s.water);
            writes.push((at(x, 5), s.air));
            expected.push((p, s.water_levels[4]));
            expected.push((at(x, 5), s.water_levels[4]));
        }
        state.tick += 5;
        let mut spawned = Vec::new();
        crate::fluids::run(&mut state, &mut writes, &mut spawned);
        assert_eq!(writes, expected);
        for &(p, _) in &writes[2..] {
            assert_eq!(water(&state, p), BUCKET / 2);
        }
        assert!(spawned.is_empty());
    }
}
