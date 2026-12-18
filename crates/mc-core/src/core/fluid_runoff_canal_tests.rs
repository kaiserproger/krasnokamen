use super::*;

const fn cell(y: i32, z: i32) -> BlockPos {
    BlockPos { x: -10, y, z }
}

fn floor(z: i32) -> i32 {
    match z {
        ..=-899 => 142,
        -898..=-896 => 141,
        _ => 140,
    }
}

fn cells() -> impl Iterator<Item = BlockPos> {
    (-900..=-889).flat_map(|z| (floor(z)..=142).map(move |y| cell(y, z)))
}

// Open from the start, with a roof above the headroom to isolate finite stock.
// The middle shelf crosses the -897/-896 chunk boundary.
fn stepped(initial: &[(BlockPos, u16)]) -> TickState {
    let mut state = flat();
    for z in [-57, -56] {
        ticket(&mut state, -1, z);
    }
    admit(&mut state);
    let stone = state.registry.states.stone;
    for z in -901..=-888 {
        for x in -11..=-9 {
            let top = if x == -10 && (-900..=-889).contains(&z) {
                floor(z) - 1
            } else {
                142
            };
            for y in 139..=top {
                state.world.set_block(x, y, z, stone);
            }
        }
        state.world.set_block(-10, 144, z, stone);
    }
    state.world.fold_overlay();
    assert_eq!(mass(&state, cells()), 0);
    let mut writes = Vec::new();
    for &(pos, q) in initial {
        hydro::write(&mut state, pos, Fluid::Water, q, &mut writes);
    }
    crate::fluids::schedule(&mut state, &writes);
    state
}

const BACK: (BlockPos, u16) = (cell(142, -900), 24_168);
const EDGE: (BlockPos, u16) = (cell(142, -899), 24_167);

fn reaches_both(initial: [(BlockPos, u16); 2]) {
    let mut state = stepped(&initial);
    let targets = [cell(140, -890), cell(140, -889)];
    let mut first = [None; 2];
    for _ in 0..200 {
        let (out, _, _) = run_tick(&mut state, &[]);
        assert_eq!(mass(&state, cells()), 48_335, "tick {}", state.tick);
        for (i, pos) in targets.into_iter().enumerate() {
            if first[i].is_none() && water(&state, pos) >= LAYER {
                let id = get(&state, pos);
                assert!(
                    out.changes
                        .blocks
                        .iter()
                        .any(|b| b.position == pos && b.state == id),
                    "missing visible front at {pos:?} on tick {}",
                    state.tick
                );
                first[i] = Some(state.tick);
            }
        }
    }
    assert!(
        matches!(first, [Some(a), Some(b)] if a < b),
        "expected the lower continuation before its end, got {first:?}"
    );
    settled(&state, (-895..=-889).map(|z| cell(140, z)), 48_335);
}

#[test]
fn upper_pair_crosses_both_drops_and_publishes_the_lower_front() {
    reaches_both([BACK, EDGE]);
}

#[test]
fn reversing_initial_writes_still_delivers_to_the_lower_end() {
    reaches_both([EDGE, BACK]);
}

#[test]
fn a_full_submerged_pipe_wakes_when_its_far_column_returns() {
    let inlet = at(14, 8);
    let outlet = at(17, 8);
    let id = mc_data::Identifier::parse("minecraft:water").unwrap();
    for cold in [false, true] {
        let mut state = flat();
        let b = state.registry.states;
        trench(&mut state, |x, z| {
            [inlet, outlet].contains(&at(x, z)).then_some(Y)
        });
        roof(&mut state, [inlet, outlet]);
        // The only cross-column passage is the full layer at Y-1, not
        // the surface of the inlet. Neither end can flow sideways.
        for x in inlet.x..=outlet.x {
            state.world.set_block(x, Y - 1, 8, b.water);
        }
        state.world.set_block(inlet.x, Y, inlet.z, b.water);
        state.world.fold_overlay();
        if cold {
            state.tickets.remove("test:bed_1_0");
            state.refresh_active_chunks(state.tick);
            assert!(!state.world.is_block_active(1, 0));
        }
        assert!(state.fluid_ticks.schedule(inlet, &id, 1, 0));
        run(&mut state, 1);
        let ends = |s: &TickState| [inlet, outlet].map(|p| water(s, p));
        if !cold {
            assert_eq!(ends(&state), [BUCKET - LAYER, LAYER]);
            continue;
        }
        run(&mut state, 7);
        assert!(!state.world.is_block_active(1, 0));
        assert_eq!(ends(&state), [BUCKET, 0]);

        ticket(&mut state, 1, 0);
        run(&mut state, 5);
        assert!(state.world.is_block_active(1, 0));
        assert_eq!(ends(&state), [BUCKET, 0]);
        run(&mut state, 59);
        for p in row(8, inlet.x..=outlet.x) {
            assert_eq!(water(&state, BlockPos { y: Y - 1, ..p }), BUCKET);
        }
        let [donor, receiver] = ends(&state);
        assert_eq!(donor + receiver, BUCKET);
        assert!(
            receiver >= LAYER,
            "64 active ticks after readmission: donor={donor}, receiver={receiver}, pending={:?}",
            state.fluid_ticks.image().due
        );
    }
}

#[test]
fn lower_bed_extends_only_when_the_next_layer_is_paid() {
    for (q, reach) in [
        (19_013, 3),
        (35_999, 5),
        (36_000, 6),
        (41_999, 6),
        (42_000, 7),
    ] {
        let mut state = stepped(&[(cell(140, -895), q)]);
        for _ in 0..200 {
            run_tick(&mut state, &[]);
            assert_eq!(mass(&state, cells()), u32::from(q), "tick {}", state.tick);
            for i in reach..7 {
                assert_eq!(
                    water(&state, cell(140, -895 + i)),
                    0,
                    "unpaid front for {q} q"
                );
            }
        }
        for i in 0..reach {
            assert!(
                water(&state, cell(140, -895 + i)) >= LAYER,
                "dry gap at offset {i} for {q} q"
            );
        }
    }
}

#[test]
fn three_poured_buckets_and_an_opened_stepped_inlet_reach_dry_cells() {
    let mut state = flat();
    for z in [-57, -56] {
        ticket(&mut state, -1, z);
        ticket(&mut state, 0, z);
    }
    admit(&mut state);
    let b = state.registry.states;

    // Same XZ as X63HydroAck/canal/channel.py, at its real Y instead of the
    // fixture's +80 offset. The platform closes the trench and pond except
    // for the 3x3 stone gate at z=-891.
    for x in -8..=2 {
        for z in -901..=-884 {
            for y in 139..=142 {
                state.world.set_block(x, y, z, b.stone);
            }
        }
    }
    let mut channel = Vec::new();
    for x in -5..=-1 {
        for z in -900..=-892 {
            let p = BlockPos { x, y: 142, z };
            state.world.set_block(x, 142, z, b.air);
            if p != (BlockPos {
                x: -5,
                y: 142,
                z: -895,
            }) {
                channel.push(p);
            }
        }
    }
    state.world.set_block(-5, 142, -895, b.stone);
    for x in -4..=-2 {
        for z in -900..=-892 {
            let p = BlockPos { x, y: 141, z };
            state.world.set_block(x, 141, z, b.air);
            channel.push(p);
        }
        for z in -894..=-892 {
            let p = BlockPos { x, y: 140, z };
            state.world.set_block(x, 140, z, b.air);
            channel.push(p);
        }
    }
    assert_eq!(channel.len(), 80);

    let mut pond = Vec::new();
    for x in -7..=1 {
        for z in -889..=-885 {
            for y in 140..=142 {
                let p = BlockPos { x, y, z };
                state.world.set_block(x, y, z, b.water);
                pond.push(p);
            }
        }
    }
    for x in -4..=1 {
        for y in 140..=142 {
            let p = BlockPos { x, y, z: -890 };
            state.world.set_block(x, y, -890, b.water);
            pond.push(p);
        }
    }
    // The western top ledge is full water immediately over stone; it is
    // still part of the level pond, not an open depth.
    for x in -7..=-5 {
        let p = BlockPos { x, y: 142, z: -890 };
        state.world.set_block(x, 142, -890, b.water);
        pond.push(p);
    }
    assert_eq!(pond.len(), 156);

    let mut gate = Vec::new();
    for x in -4..=-2 {
        for y in 140..=142 {
            gate.push(BlockPos { x, y, z: -891 });
        }
    }
    assert_eq!(gate.len(), 9);
    for &p in &gate {
        assert_eq!(get(&state, p), b.stone);
    }

    // Unrelated due work in the same wave: a closed full basin two layers
    // deep, on loaded chunks away from the canal and pond.
    let mut pool = Vec::new();
    for x in 4..=21 {
        for z in 4..=21 {
            state.world.set_block(x, 140, z, b.stone);
            for y in 141..=142 {
                let p = BlockPos { x, y, z };
                if x == 4 || x == 21 || z == 4 || z == 21 {
                    state.world.set_block(x, y, z, b.stone);
                } else {
                    state.world.set_block(x, y, z, b.water);
                    pool.push(p);
                }
            }
        }
    }
    assert_eq!(pool.len(), 512);
    state.world.fold_overlay();

    let n02 = BlockPos {
        x: -4,
        y: 141,
        z: -898,
    };
    let n04 = BlockPos {
        x: -5,
        y: 142,
        z: -897,
    };
    let n06 = BlockPos {
        x: -5,
        y: 142,
        z: -896,
    };
    let first = BlockPos {
        x: -4,
        y: 142,
        z: -890,
    };
    let mut scheduled = vec![first];
    scheduled.extend(pond.iter().copied().filter(|&p| p != first));
    scheduled.extend(pool.iter().copied());
    let writes: Vec<(BlockPos, u32)> = scheduled.into_iter().map(|p| (p, b.water)).collect();
    crate::fluids::schedule(&mut state, &writes);

    let pour = |state: &mut TickState, pos: BlockPos| -> bool {
        let Some(change) = crate::fluids::bucket_previous(&*state, pos, Fluid::Water) else {
            return false;
        };
        let mut writes = Vec::new();
        change.apply(&mut *state, &mut writes);
        crate::fluids::schedule(&mut *state, &writes);
        true
    };
    let base_mass = u64::from(mass(&state, pond.iter().copied()))
        + u64::from(mass(&state, pool.iter().copied()));
    assert_eq!(base_mass, u64::from(BUCKET) * (156 + 512));
    let pool_mass = mass(&state, pool.iter().copied());
    let vapour0 = state.world.hydro.vapour.rows.values().sum::<u64>();
    let mut poured = 0u32;
    assert!(pour(&mut state, n02));
    poured += 1;

    // The first pour is due on tick 5. Twelve ticks is ample for the level
    // proof to settle the two basins and run the pour; a scheduler that
    // rescans the 668 full rows leaves N02 behind them.
    let mut published = false;
    for _ in 0..12 {
        let (out, _, _) = run_tick(&mut state, &[]);
        for change in out.changes.blocks.iter() {
            if change.position != n02
                && channel.contains(&change.position)
                && b.water_levels.contains(&change.state)
            {
                published = true;
            }
        }
    }
    let n02_now = water(&state, n02);
    let outside = channel
        .iter()
        .copied()
        .filter(|&p| p != n02 && p != n04 && p != n06 && water(&state, p) >= LAYER)
        .count();
    assert!(
        outside > 0 && n02_now < BUCKET,
        "poured water stayed in {n02:?} or behind due work: n02={n02_now}, outside={outside}, pending={}, tick={}",
        state.fluid_ticks.pending_count(),
        state.tick
    );
    assert!(
        published,
        "poured canal water was not published at tick {}",
        state.tick
    );
    let vapour1 = state.world.hydro.vapour.rows.values().sum::<u64>();
    let domain1 = u64::from(mass(&state, pond.iter().chain(channel.iter()).copied()))
        + u64::from(mass(&state, pool.iter().copied()));
    assert_eq!(
        domain1 + (vapour1 - vapour0),
        base_mass + u64::from(BUCKET) * u64::from(poured),
        "finite stock changed before the inlet opened"
    );
    let pool_after_first = mass(&state, pool.iter().copied());
    assert!(
        pool_mass.saturating_sub(pool_after_first) < BUCKET && pool_after_first <= pool_mass,
        "unrelated basin lost stock beyond surface evaporation: {pool_mass} -> {pool_after_first}"
    );

    assert!(pour(&mut state, n04));
    assert!(pour(&mut state, n06));
    poured += 2;
    run(&mut state, 20);
    let wet_outside = channel
        .iter()
        .copied()
        .filter(|&p| p != n02 && p != n04 && p != n06 && water(&state, p) >= LAYER)
        .count();
    assert!(
        wet_outside > 0,
        "three pours left every non-target canal cell dry at tick {}",
        state.tick
    );
    let vapour2 = state.world.hydro.vapour.rows.values().sum::<u64>();
    let domain2 = u64::from(mass(&state, pond.iter().chain(channel.iter()).copied()))
        + u64::from(mass(&state, pool.iter().copied()));
    assert_eq!(
        domain2 + (vapour2 - vapour0),
        base_mass + u64::from(BUCKET) * u64::from(poured),
        "finite stock changed while pouring"
    );
    let pool_after_pours = mass(&state, pool.iter().copied());
    assert!(
        pool_mass.saturating_sub(pool_after_pours) < BUCKET && pool_after_pours <= pool_mass,
        "unrelated basin lost stock beyond surface evaporation after pours: {pool_mass} -> {pool_after_pours}"
    );
    let channel_before = mass(&state, channel.iter().copied());

    for &p in &gate {
        state.world.set_block(p.x, p.y, p.z, b.air);
    }
    state.world.fold_overlay();
    let gate_writes: Vec<(BlockPos, u32)> = gate.iter().map(|&p| (p, b.air)).collect();
    crate::fluids::schedule(&mut state, &gate_writes);

    let mut gate_published = false;
    for _ in 0..200 {
        let (out, _, _) = run_tick(&mut state, &[]);
        for change in out.changes.blocks.iter() {
            if gate.contains(&change.position) && b.water_levels.contains(&change.state) {
                gate_published = true;
            }
        }
    }
    let wet_gate = gate
        .iter()
        .copied()
        .filter(|&p| water(&state, p) >= LAYER)
        .count();
    let gate_mass = u64::from(mass(&state, gate.iter().copied()));
    let channel_after = u64::from(mass(&state, channel.iter().copied()));
    assert!(
        wet_gate >= 3,
        "opened 3x3 inlet stayed dry: {wet_gate}/9 wet, channel={channel_after}, gate={gate_mass}, pending={}, tick={}",
        state.fluid_ticks.pending_count(),
        state.tick
    );
    assert!(
        gate_published,
        "opened inlet never published a water block at tick {}",
        state.tick
    );
    assert!(
        channel_after + gate_mass > u64::from(channel_before) + 12 * u64::from(LAYER),
        "pond did not enter the opened canal: channel {channel_before}->{channel_after}, gate {gate_mass}"
    );
    let pool_after_open = mass(&state, pool.iter().copied());
    assert!(
        pool_mass.saturating_sub(pool_after_open) < BUCKET && pool_after_open <= pool_mass,
        "unrelated basin lost stock beyond surface evaporation after inlet open: {pool_mass} -> {pool_after_open}"
    );
    let vapour3 = state.world.hydro.vapour.rows.values().sum::<u64>();
    let total_after = u64::from(mass(
        &state,
        pond.iter()
            .chain(channel.iter())
            .chain(gate.iter())
            .copied(),
    )) + u64::from(mass(&state, pool.iter().copied()));
    assert_eq!(
        total_after + (vapour3 - vapour0),
        base_mass + u64::from(BUCKET) * u64::from(poured),
        "finite stock changed across the opened inlet"
    );
}
