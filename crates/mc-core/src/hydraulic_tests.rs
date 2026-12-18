//! Conservation at gameplay boundaries, including invisible fractions.
use super::*;
use Fluid::{Lava, Water};

fn volume(state: &TickState, cells: &[BlockPos], kind: Fluid) -> u32 {
    cells
        .iter()
        .map(|&p| u32::from(hydro::free(state, p, kind).unwrap_or(0)))
        .sum()
}

fn put(state: &mut TickState, p: BlockPos, id: u32) {
    state.world.set_block(p.x, p.y, p.z, id);
}

fn reach<const N: usize>(state: &mut TickState, start: BlockPos) -> [BlockPos; N] {
    let s = state.registry.states;
    let cells = std::array::from_fn(|i| cell(start, [i as i32, 0, 0]));
    for &p in &cells {
        assert!(hydro::active(state, p), "inactive {p:?}");
        for d in [[0, -1, 0], [0, 0, -1], [0, 0, 1], [0, 5, 0]] {
            put(state, cell(p, d), s.stone);
        }
        put(state, p, s.air);
    }
    for dx in [-1, N as i32] {
        put(state, cell(start, [dx, 0, 0]), s.stone);
    }
    state.world.fold_overlay();
    cells
}

fn pour(state: &mut TickState, actor: EntityId, p: BlockPos, n: i32) {
    above(state, actor, p);
    hold(state, actor, "water_bucket", 1);
    let (_, replies, _) = run_tick(state, &[ray(Hand::Main, n)]);
    assert_eq!(acknowledgements(&replies), [n]);
    assert_eq!(held_item(state, actor), stack(state, "bucket", 1));
}

#[test]
fn survival_pours_pay_for_eight_then_thirty_two_wet_cells_across_both_seams() {
    let (mut state, actor, centre) = setup();
    let start = BlockPos { x: -2, ..centre };
    for x in -1..=1 {
        state.tickets.insert(
            format!("test:canal_{x}"),
            (
                mc_world::ChunkPos {
                    x,
                    z: centre.z.div_euclid(16),
                },
                0,
            ),
        );
    }
    state.world.ensure_blocking(&state.desired_chunks());
    state.refresh_active_chunks(state.tick);
    let cells = reach::<32>(&mut state, start);
    let s = state.registry.states;
    for n in 1..=4 {
        pour(&mut state, actor, cells[0], n);
        for tick in 0..50 {
            assert_eq!(
                volume(&state, &cells, Water),
                n as u32 * 48_000,
                "pour {n}, step {tick}"
            );
            run_tick(&mut state, &[]);
        }
        for (i, &p) in cells.iter().enumerate() {
            let wet = i < n as usize * 8;
            assert_eq!(
                stock(&state, p, Water),
                if wet { 6_000 } else { 0 },
                "pour {n} at {p:?}"
            );
            assert_eq!(
                at(&state, p, 0),
                if wet { s.water_levels[7] } else { s.air }
            );
        }
    }
    let moved = state.world.hydro.totals.water_moved_q;
    run(&mut state, 25);
    assert_eq!(volume(&state, &cells, Water), 192_000);
    assert_eq!(state.world.hydro.totals.water_moved_q, moved);
}

#[test]
fn digging_the_bank_draws_from_the_pond_and_reopening_the_cut_restarts_it() {
    let (mut state, _, p) = setup();
    let cells = reach::<10>(&mut state, p);
    let s = state.registry.states;
    for &q in &cells[..3] {
        put(&mut state, q, s.water);
    }
    for i in [3, 6] {
        put(&mut state, cells[i], s.stone);
    }
    state.world.fold_overlay();
    run(&mut state, 10);
    assert_eq!(volume(&state, &cells[..3], Water), 144_000);
    for (i, end, target) in [(3, 6, 24_000), (6, 10, 14_400)] {
        state.write_block(cells[i], s.air);
        for _ in 0..35 {
            run_tick(&mut state, &[]);
            assert_eq!(volume(&state, &cells, Water), 144_000);
            assert_eq!(volume(&state, &cells[end..], Water), 0);
        }
        for &q in &cells[..end] {
            assert_eq!(stock(&state, q, Water), target, "{q:?}");
        }
    }
}

#[test]
fn removed_floor_drops_the_same_fraction_one_cell_per_wave_then_feeds_the_lip_again() {
    let (mut state, _, p) = setup();
    let top = reach::<3>(&mut state, p);
    let s = state.registry.states;
    let shaft: [_; 4] = std::array::from_fn(|i| cell(p, [0, -1 - i as i32, 0]));
    for &q in &shaft {
        for d in [[1, 0, 0], [-1, 0, 0], [0, 0, 1], [0, 0, -1]] {
            put(&mut state, cell(q, d), s.stone);
        }
        put(&mut state, q, s.air);
    }
    put(&mut state, cell(shaft[3], [0, -1, 0]), s.stone);
    put(&mut state, shaft[0], s.stone);
    for &q in &top {
        seed(&mut state, q, Water, 7_449);
    }
    state.world.fold_overlay();
    place(&mut state, shaft[0], s.air);
    for frame in 1..=75 {
        run_tick(&mut state, &[]);
        let out = volume(&state, &shaft, Water);
        assert_eq!(volume(&state, &top, Water) + out, 22_347, "frame {frame}");
        match frame {
            1..=4 => assert_eq!(out, 0),
            5..=9 => {
                assert_eq!(out, 7_449);
                assert_eq!(stock(&state, shaft[0], Water), 7_449);
            }
            10 => assert_eq!(stock(&state, shaft[1], Water), 7_449),
            _ => {}
        }
    }
    assert_eq!(stock(&state, shaft[3], Water), 22_347);
    assert_eq!(volume(&state, &top, Water), 0);
}

#[test]
fn only_a_filled_elbow_transmits_head_not_a_film_air_or_a_wet_slab() {
    for plug in [0, 3_001, 48_000, u16::MAX] {
        let (mut state, _, p) = setup();
        let pipe = reach::<5>(&mut state, p);
        let s = state.registry.states;
        for (i, &q) in pipe.iter().enumerate() {
            if i == 2 && plug == u16::MAX {
                let slab = block(
                    &state,
                    "oak_slab",
                    &[("type", "bottom"), ("waterlogged", "true")],
                );
                put(&mut state, q, slab);
            } else {
                seed(&mut state, q, Water, if i == 2 { plug } else { 48_000 });
            }
            if i != 0 && i != 4 {
                put(&mut state, cell(q, [0, 1, 0]), s.stone);
            }
        }
        let surfaces = [pipe[0], pipe[4]].map(|q| cell(q, [0, 1, 0]));
        for (i, &q) in surfaces.iter().enumerate() {
            for d in [[if i == 0 { -1 } else { 1 }, 0, 0], [0, 0, 1], [0, 0, -1]] {
                put(&mut state, cell(q, d), s.stone);
            }
        }
        let initial = volume(&state, &pipe, Water);
        place(&mut state, surfaces[0], s.water);
        run(&mut state, 5);
        let transit = volume(&state, &pipe, Water);
        assert_eq!(transit + volume(&state, &surfaces, Water), initial + 48_000);
        let paid = if plug == 48_000 { 6_000 } else { 0 };
        assert_eq!(stock(&state, surfaces[1], Water), paid, "plug={plug}");
        if plug == 48_000 {
            assert_eq!(stock(&state, surfaces[0], Water), 42_000);
            run(&mut state, 30);
            assert_eq!(surfaces.map(|q| stock(&state, q, Water)), [24_000; 2]);
            assert_eq!(volume(&state, &pipe, Water), 240_000);
        } else if plug == u16::MAX {
            run(&mut state, 30);
            assert_eq!(surfaces.map(|q| stock(&state, q, Water)), [48_000, 0]);
        }
    }
}

#[test]
fn one_survival_bucket_quenches_four_faces_not_the_fifth_until_resupplied() {
    let (mut state, actor, p) = setup();
    let s = state.registry.states;
    let lake: [_; 64] =
        std::array::from_fn(|i| cell(p, [(i % 8) as i32 - 3, 0, (i / 8) as i32 - 3]));
    for &q in &lake {
        put(&mut state, q, s.lava_levels[0]);
    }
    for k in -4..=5 {
        for d in [[k, 0, -4], [k, 0, 5], [-4, 0, k], [5, 0, k]] {
            put(&mut state, cell(p, d), s.stone);
        }
    }
    state.world.fold_overlay();
    above(&mut state, actor, p);
    hold(&mut state, actor, "bucket", 1);
    let (_, replies, _) = run_tick(&mut state, &[ray(Hand::Main, 2)]);
    assert_eq!(acknowledgements(&replies), [2]);
    assert_eq!(held_item(&state, actor), stack(&state, "lava_bucket", 1));
    assert_eq!(at(&state, p, 0), s.air);
    assert_eq!(volume(&state, &lake, Lava), 63 * 48_000);
    let cloud = state.world.hydro.atmosphere.cloud_q;
    let before = state.world.hydro.atmosphere.step;
    pour(&mut state, actor, p, 3);
    let count = |st: &TickState| lake.iter().filter(|&&q| at(st, q, 0) == s.obsidian).count();
    assert_eq!(count(&state), 4);
    assert_eq!(volume(&state, &lake, Lava), 59 * 48_000);
    assert_eq!(volume(&state, &lake, Water), 0);
    assert_eq!(state.world.hydro.totals.quenched_q, 48_000);
    // Re-expose a fifth face. The empty site itself cannot pay for it.
    let opened = cell(p, [1, 0, 0]);
    let fifth = cell(p, [2, 0, 0]);
    assert_eq!(at(&state, opened, 0), s.obsidian);
    state.write_block(opened, s.air);
    run(&mut state, 1);
    assert_eq!(at(&state, fifth, 0), s.lava_levels[0]);
    let mut writes = Vec::new();
    assert!(!crate::fluids::harden_lava(
        &mut state,
        fifth,
        s.lava_levels[0],
        &mut writes
    ));
    assert!(writes.is_empty());
    assert_eq!(state.world.hydro.totals.quenched_q, 48_000);
    let due = state
        .world
        .hydro
        .vapour
        .rows
        .iter()
        .find_map(|(&t, &q)| (q == 48_000).then_some(t))
        .unwrap();
    assert!((before + 1_200..=before + 1_201).contains(&due));
    pour(&mut state, actor, opened, 4);
    assert_eq!(at(&state, fifth, 0), s.obsidian);
    let paid = state.world.hydro.totals.quenched_q;
    assert_eq!(paid, 84_000);
    assert_eq!(u64::from(volume(&state, &lake, Water)) + paid, 96_000);
    assert_eq!(
        u64::from(volume(&state, &lake, Lava)) + paid * 4,
        63 * 48_000
    );
    let mut staged = Vec::new();
    for _ in state.world.hydro.atmosphere.step..due - 1 {
        crate::weather::rain::step(&mut state, &mut staged);
    }
    state.tick_control.set_frozen(true);
    run(&mut state, 4);
    assert_eq!(state.world.hydro.atmosphere.step, due - 1);
    assert_eq!(state.world.hydro.vapour.get(due), Some(48_000));
    assert_eq!(state.world.hydro.atmosphere.cloud_q, cloud);
    assert!(state.tick_control.step(1));
    run(&mut state, 1);
    assert_eq!(state.world.hydro.vapour.get(due), None);
    assert_eq!(state.world.hydro.atmosphere.cloud_q, cloud + 48_000);
}

#[test]
fn contact_commits_only_after_both_pools_have_the_last_quantum() {
    for (hot, extra, wet, product) in [
        (48_000, 0, 11_999, None),
        (48_000, 0, 12_000, Some("obsidian")),
        (36_000, 11_999, 12_000, None),
        (36_000, 12_000, 12_000, Some("cobblestone")),
        (35_999, 12_000, 12_000, None),
        (35_999, 12_001, 12_000, Some("cobblestone")),
    ] {
        let (mut state, _, p) = setup();
        let cells = reach::<3>(&mut state, p);
        let [donor, lava, water] = cells;
        seed(&mut state, donor, Lava, extra);
        seed(&mut state, lava, Lava, hot);
        seed(&mut state, water, Water, wet);
        state.world.fold_overlay();
        let id = at(&state, water, 0);
        state.write_block(water, id);
        run(&mut state, 1);
        let paid = state.world.hydro.totals.quenched_q;
        assert_eq!(
            paid,
            if product.is_some() { 12_000 } else { 0 },
            "{hot}+{extra} vs {wet}"
        );
        assert_eq!(
            volume(&state, &cells, Lava) + paid as u32 * 4,
            u32::from(hot) + u32::from(extra)
        );
        assert_eq!(volume(&state, &cells, Water) + paid as u32, u32::from(wet));
        if let Some(name) = product {
            assert_eq!(at(&state, lava, 0), block(&state, name, &[]));
        } else {
            assert_eq!(stock(&state, lava, Lava), hot);
            assert_eq!(stock(&state, donor, Lava), extra);
        }
    }
}

#[test]
fn neighbor_cascade_replaces_repeated_soil_and_water_without_skipping_the_final_cover() {
    for repeats in [2, 12] {
        let (mut state, _, p) = setup();
        let s = state.registry.states;
        let soil = cell(p, [0, -1, 0]);
        let second = cell(soil, [4, 0, 0]);
        let grass = cell(soil, [6, 0, 0]);
        let snow = cell(grass, [0, 1, 0]);
        let cap = cell(second, [0, 1, 0]);
        let unrelated = cell(p, [-3, 0, 0]);
        let water = cell(p, [1, 0, 0]);
        let farmland = block(&state, "farmland", &[("moisture", "7")]);
        let snow_id = block(&state, "snow", &[("layers", "1")]);
        let mut writes = vec![(unrelated, s.air), (unrelated, s.stone)];
        for _ in 0..repeats {
            writes.extend([(soil, farmland), (grass, s.grass_block), (water, s.water)]);
        }
        writes.extend([
            (p, s.lava_levels[0]),
            (snow, snow_id),
            (second, farmland),
            (cap, s.stone),
        ]);
        for &(q, id) in &writes {
            put(&mut state, q, id);
        }
        seed(&mut state, water, Water, 47_999);
        crate::tick::blocks::settle_neighbors(&mut state, &mut writes, &mut Vec::new());
        assert_eq!(&writes[..2], &[(unrelated, s.air), (unrelated, s.stone)]);
        for (q, id) in [
            (p, s.obsidian),
            (soil, s.dirt),
            (second, s.dirt),
            (grass, block(&state, "grass_block", &[("snowy", "true")])),
            (water, s.water_levels[3]),
        ] {
            assert_eq!(at(&state, q, 0), id, "{q:?}");
            assert_eq!(
                writes
                    .iter()
                    .filter(|(pos, _)| *pos == q)
                    .copied()
                    .collect::<Vec<_>>(),
                [(q, id)]
            );
        }
        assert_eq!(stock(&state, water, Water), 35_999);
        assert_eq!(state.world.hydro.totals.quenched_q, 12_000);
    }
}
