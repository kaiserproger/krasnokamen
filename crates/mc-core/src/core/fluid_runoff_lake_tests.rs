use super::*;

const POUR: BlockPos = BlockPos { x: 4, y: 62, z: 4 };
const NEXT: BlockPos = BlockPos { x: 5, ..POUR };

// The same level lake at t2, either after two real evaporation steps or
// prebuilt at rest. Neither arm edits a queue. The pour has its own roof.
fn lake(registry: Arc<CoreRegistry>, rested: bool) -> TickState {
    let world = crate::horde_bench::flat_world(&registry);
    let mut state = TickState::new(registry, world, 0, 512);
    let b = state.registry.states;
    if rested {
        state.tick = 2;
        let h = &mut state.world.hydro;
        h.atmosphere.step = 2;
        h.atmosphere.clear_steps = 2;
        for t in [1201, 1202] {
            h.vapour.put(t, Some(210 * 3));
        }
    }
    let loaded = [0, 1, 2].map(|x| ChunkPos { x, z: 0 });
    for pos in loaded {
        let mut chunk = mc_world::Chunk::empty(
            pos,
            BlockStateId(b.air),
            mc_data::Identifier::parse("minecraft:plains").unwrap(),
        );
        chunk.status = "minecraft:full".into();
        for dx in 0..16 {
            for dz in 0..16 {
                let x = 16 * pos.x + i32::from(dx);
                let z = i32::from(dz);
                if pos.x == 0 {
                    chunk.set_block(dx, 61, dz, BlockStateId(b.stone));
                    chunk.set_block(dx, 64, dz, BlockStateId(b.stone));
                    if z != 4 || !matches!(x, 4 | 5) {
                        chunk.set_block(dx, 62, dz, BlockStateId(b.stone));
                    }
                    continue;
                }
                chunk.set_block(dx, 57, dz, BlockStateId(b.stone));
                for y in 58..=62 {
                    let id = if matches!(x, 16 | 47) || matches!(z, 0 | 15) {
                        b.stone
                    } else if rested && y == 62 {
                        let stock = hydro::Remainder {
                            kind: Fluid::Water,
                            q: hydro::BUCKET - 3,
                        };
                        state
                            .world
                            .hydro
                            .cells
                            .put(BlockPos { x, y, z }, Some(stock));
                        b.water_levels[1]
                    } else {
                        b.water
                    };
                    chunk.set_block(dx, y, dz, BlockStateId(id));
                }
            }
        }
        ticket(&mut state, pos.x, pos.z);
        state.world.admit_prebuilt_test_chunk(chunk);
    }
    state.refresh_active_chunks(state.tick);
    crate::fluids::hydrate(&mut state, &loaded, &[]);
    if !rested {
        run(&mut state, 2);
    }
    state
}

fn level(state: &TickState) {
    for x in 17..=46 {
        for z in 1..=14 {
            for y in 58..=62 {
                let q = BUCKET - 3 * u32::from(y == 62);
                assert_eq!(water(state, BlockPos { x, y, z }), q);
            }
        }
    }
    assert_eq!(state.world.hydro.vapour.rows.values().sum::<u64>(), 420 * 3);
}

#[test]
fn evaporated_deep_lake_does_not_delay_an_independent_pour() {
    let registry = Arc::new(crate::tick_tests::full_registry());
    for rested in [true, false] {
        let mut state = lake(registry.clone(), rested);
        level(&state);
        assert_eq!(state.fluid_ticks.pending_count() == 0, rested);
        state.write_block(POUR, state.registry.states.water);
        run(&mut state, 1);
        let queue = state.fluid_ticks.image();
        let pour = queue.due.iter().find(|row| row.pos == [4, 62, 4]).unwrap();
        assert_eq!(pour.deadline, 8);
        run(&mut state, 4);
        assert_eq!(water(&state, NEXT), 0);
        let (output, _, _) = run_tick(&mut state, &[]);
        level(&state);
        let stats = state.world.hydro.stats;
        assert_eq!(
            water(&state, NEXT),
            BUCKET / 2,
            "rested={rested}, t={}, {stats:?}",
            state.tick
        );
        assert_eq!(water(&state, POUR), BUCKET / 2);
        assert!(
            output.changes.blocks.iter().any(|b| {
                b.position == NEXT && b.state == state.registry.states.water_levels[4]
            })
        );
        assert_eq!(stats.flow_deferred, 0);
        assert_eq!(
            state.world.hydro.totals.flow_completed,
            queue.due.len() as u64
        );
    }
}

#[test]
fn a_bent_pipe_reaches_the_last_outlet_but_not_one_step_farther() {
    // The blind branch has every z of the return arm. Neither its z nor
    // the bend's x is enough to prove the outlet itself was already seen.
    for (end, expected) in [(21, LAYER), (22, 0)] {
        let mut state = flat();
        for z in 0..=1 {
            ticket(&mut state, -1, z);
        }
        admit(&mut state);
        let b = state.registry.states;
        let head = at(-12, 5);
        let outlet = at(2, end);
        let pipe = row(5, -12..=2).chain((6..=end).flat_map(|z| [at(-12, z), at(2, z)]));
        for p in pipe.clone() {
            state.world.set_block(p.x, Y - 1, p.z, b.water);
            if p != head && p != outlet {
                state.world.set_block(p.x, Y, p.z, b.stone);
            }
        }
        for p in [at(-13, 5), at(-12, 4)] {
            state.world.set_block(p.x, Y, p.z, b.stone);
        }
        roof(&mut state, [head, outlet]);
        state.world.set_block(head.x, Y, head.z, b.water);
        state.world.fold_overlay();
        let id = mc_data::Identifier::parse("minecraft:water").unwrap();
        assert!(state.fluid_ticks.schedule(head, &id, 1, 0));
        run_tick(&mut state, &[]);
        assert_eq!(water(&state, outlet), expected, "end z={end}");
        assert_eq!(water(&state, head), BUCKET - expected);
        for p in pipe {
            assert_eq!(water(&state, BlockPos { y: Y - 1, ..p }), BUCKET);
        }
    }
}

#[test]
fn a_reopened_lower_outlet_requires_a_still_full_pipe() {
    let mut state = flat();
    let b = state.registry.states;
    let block = |name: &str| {
        state
            .registry
            .blocks
            .by_name_and_props_or_default(&mc_data::Identifier::parse(name).unwrap(), &[])
            .unwrap()
            .0
    };
    let kelp = block("minecraft:kelp");
    let slab = crate::fluids::waterlogged(&state, block("minecraft:oak_slab"), true).unwrap();
    let water_id = mc_data::Identifier::parse("minecraft:water").unwrap();
    let rows = [6, 9, 12, 15];
    let middle = |z| BlockPos {
        y: Y - 2,
        ..at(7, z)
    };
    let outlet = |z| BlockPos {
        y: Y - 1,
        ..at(8, z)
    };
    trench(&mut state, |x, z| {
        (x == 6 && rows.contains(&z)).then_some(Y)
    });
    for z in rows {
        roof(&mut state, [at(6, z)]);
        for p in row(z, 6..=8) {
            state.world.set_block(p.x, Y - 3, p.z, b.stone);
            state.world.set_block(p.x, Y - 2, p.z, b.water);
        }
        state.world.set_block(6, Y - 1, z, b.water);
        state.world.set_block(6, Y, z, b.water);
        for tick in [1, 2] {
            assert!(state.fluid_ticks.schedule(at(6, z), &water_id, tick, 0));
        }
    }
    state.world.fold_overlay();
    run(&mut state, 1);
    // All four pipes were full under closed outlets. Three lose continuity:
    // a one-quantum gap, a captive bucket in kelp and a waterlogged slab.
    let mut writes = Vec::new();
    hydro::write(
        &mut state,
        middle(6),
        Fluid::Water,
        hydro::BUCKET - 1,
        &mut writes,
    );
    crate::fluids::schedule(&mut state, &writes);
    edit(&mut state, middle(9), kelp);
    edit(&mut state, middle(12), slab);
    for z in rows {
        edit(&mut state, outlet(z), b.air);
    }
    run(&mut state, 1);
    assert_eq!(water(&state, middle(6)), BUCKET - 1);
    assert_eq!(get(&state, middle(9)), kelp);
    assert_eq!(get(&state, middle(12)), slab);
    for z in rows {
        let paid = if z == 15 { LAYER } else { 0 };
        assert_eq!(water(&state, at(6, z)), BUCKET - paid, "row {z}");
        assert_eq!(water(&state, outlet(z)), paid, "row {z}");
    }
}

#[test]
fn a_full_search_reaches_the_first_dry_bank_beyond_its_wet_window() {
    let mut state = flat();
    for x in [-2, -1] {
        ticket(&mut state, x, 0);
    }
    admit(&mut state);
    let b = state.registry.states;
    let source = at(-24, 7);
    let bank = at(40, 7);
    // The last probe is exactly 64 cells away, across zero. Its x must
    // not alias the source at the opposite end of this straight trough.
    for p in row(7, source.x..=bank.x) {
        state.world.set_block(p.x, Y - 1, p.z, b.stone);
        for z in [6, 8] {
            state.world.set_block(p.x, Y, z, b.stone);
        }
        if p != bank {
            state.world.set_block(p.x, Y, p.z, b.water);
        }
    }
    state.world.set_block(source.x - 1, Y, 7, b.stone);
    let reach = row(7, source.x..=bank.x);
    roof(&mut state, reach.clone());
    state.world.fold_overlay();
    let total = mass(&state, reach.clone());
    let id = mc_data::Identifier::parse("minecraft:water").unwrap();
    assert!(state.fluid_ticks.schedule(source, &id, 1, 0));
    run_tick(&mut state, &[]);
    assert_eq!(water(&state, bank), total / 65);
    settled(&state, reach, total);
}

#[test]
fn a_remote_pipe_still_displaces_the_last_quantum_on_the_due_step() {
    for receiver in [0, 47_995] {
        let mut state = flat();
        let b = state.registry.states;
        let head = at(32, 7);
        let outlet = at(34, 7);
        let pond = (3..=10).flat_map(|z| row(z, 3..=32));
        trench(&mut state, |x, z| {
            ((3..=32).contains(&x) && (3..=10).contains(&z) || (x, z) == (34, 7)).then_some(Y)
        });
        roof(&mut state, pond.clone().chain([outlet]));
        // A full pipe under a solid wall, beyond the earlier search windows.
        for p in pond.clone().chain(row(7, 33..=34)) {
            state.world.set_block(p.x, Y - 1, p.z, b.water);
        }
        for p in pond.clone().chain([outlet]) {
            let q = if p == outlet { receiver } else { 47_997 };
            if q != 0 {
                state.world.set_block(p.x, Y, p.z, b.water_levels[1]);
                state.world.hydro.cells.put(
                    p,
                    Some(hydro::Remainder {
                        kind: Fluid::Water,
                        q,
                    }),
                );
            }
        }
        state.world.fold_overlay();
        let water_id = mc_data::Identifier::parse("minecraft:water").unwrap();
        let flowing = mc_data::Identifier::parse("minecraft:flowing_water").unwrap();
        // Thirty double windows and two submerged ones leave exactly one
        // double window. Even one extra visit on a failed proof is too many.
        for p in (3..=8).flat_map(|z| row(z, 3..=7)) {
            assert!(state.fluid_ticks.schedule(p, &flowing, 1, 0));
        }
        for p in row(3, 3..=4) {
            let below = BlockPos { y: Y - 1, ..p };
            assert!(state.fluid_ticks.schedule(below, &water_id, 1, 0));
        }
        assert!(state.fluid_ticks.schedule(head, &flowing, 1, 0));
        let before = mass(&state, pond.clone().chain([outlet]));
        let (output, _, _) = run_tick(&mut state, &[]);
        let moved = if receiver == 0 { LAYER } else { 1 };
        assert_eq!(water(&state, outlet), u32::from(receiver) + moved);
        assert_eq!(water(&state, head), 47_997 - moved);
        assert_eq!(mass(&state, pond.chain([outlet])), before);
        assert_eq!(state.world.hydro.stats.flow_deferred, 0);
        assert_eq!(output.changes.blocks.is_empty(), receiver != 0);
    }
}

#[test]
fn an_incomplete_lake_survey_keeps_the_exact_cut_between_two_pours() {
    for cold in [false, true] {
        let mut state = flat();
        let b = state.registry.states;
        // More water than can be surveyed in one wave. In the second arm
        // the east edge is also unavailable, not a closed wall.
        for x in 1..=41 {
            for z in 2..=25 {
                let rim = matches!(x, 1 | 41) || matches!(z, 2 | 25);
                state.world.set_block(x, Y - 5, z, b.stone);
                state.world.set_block(x, Y + 2, z, b.stone);
                for y in Y - 4..=Y {
                    state
                        .world
                        .set_block(x, y, z, if rim { b.stone } else { b.water });
                }
            }
        }
        let pours = [at(3, 27), at(8, 27)];
        for x in 2..=10 {
            for z in 26..=28 {
                state.world.set_block(x, Y - 1, z, b.stone);
                state.world.set_block(x, Y + 2, z, b.stone);
                let id = match (x, z) {
                    (3 | 8, 27) => b.water,
                    (4 | 9, 27) => b.air,
                    _ => b.stone,
                };
                state.world.set_block(x, Y, z, id);
            }
        }
        state.world.fold_overlay();
        if cold {
            state.tickets.remove("test:bed_1_0");
            state.tickets.remove("test:bed_1_1");
            state.refresh_active_chunks(state.tick);
            assert!(!state.world.is_block_active(1, 0));
        }
        let fluid = mc_data::Identifier::parse("minecraft:water").unwrap();
        let surface = (3..=8).flat_map(|z| row(z, 11..=15)).chain([at(14, 9)]);
        let submerged = BlockPos {
            y: Y - 1,
            ..at(14, 9)
        };
        for p in surface.chain([submerged]).chain(pours) {
            assert!(state.fluid_ticks.schedule(p, &fluid, 1, -1));
        }
        let original = state.fluid_ticks.image().due;
        run(&mut state, 1);
        assert_eq!(water(&state, at(4, 27)), BUCKET / 2);
        assert_eq!(water(&state, at(9, 27)), 0);
        assert_eq!(state.world.hydro.stats.flow_deferred, 1);
        assert_eq!(state.fluid_ticks.image().due.first(), original.last());
        run(&mut state, 1);
        assert_eq!(water(&state, at(9, 27)), BUCKET / 2);
    }
}

// Two neighbouring half-open beds share the lip's support. The upper pair
// is initially level; only the lower pour can make its eastern lip a drop.
#[test]
fn a_second_inlet_search_sees_the_floor_drain_earlier_in_the_wave() {
    let mut state = flat();
    let b = state.registry.states;
    let inlet = at(6, 7);
    let lip = at(7, 7);
    let pipe = BlockPos { y: Y - 1, ..lip };
    let outlet = BlockPos { x: 8, ..pipe };
    trench(&mut state, |x, z| {
        ((x, z) == (6, 7) || (x, z) == (7, 7)).then_some(Y)
    });
    roof(&mut state, [inlet, lip, outlet]);
    for p in [inlet, lip] {
        state.world.set_block(p.x, p.y, p.z, b.water_levels[6]);
    }
    state.world.set_block(pipe.x, pipe.y, pipe.z, b.water);
    state.world.set_block(outlet.x, outlet.y, outlet.z, b.air);
    state.world.fold_overlay();
    let flowing = mc_data::Identifier::parse("minecraft:flowing_water").unwrap();
    let water_id = mc_data::Identifier::parse("minecraft:water").unwrap();
    assert!(state.fluid_ticks.schedule(inlet, &flowing, 0, 0));
    assert!(state.fluid_ticks.schedule(pipe, &water_id, 0, 0));
    assert!(state.fluid_ticks.schedule(inlet, &flowing, 1, 0));
    run(&mut state, 1);
    assert_eq!([pipe, outlet].map(|p| water(&state, p)), [BUCKET / 2; 2]);
    assert_eq!([inlet, lip].map(|p| water(&state, p)), [0, 4 * LAYER]);
}

#[test]
fn a_side_pipe_probe_does_not_make_a_partial_lip_supported() {
    let mut state = flat();
    let b = state.registry.states;
    let water_id = mc_data::Identifier::parse("minecraft:water").unwrap();
    let flowing = mc_data::Identifier::parse("minecraft:flowing_water").unwrap();
    trench(&mut state, |x, z| {
        ((15..=17).contains(&x) && matches!(z, 6 | 10)).then_some(if x == 16 && z == 6 {
            Y - 1
        } else {
            Y
        })
    });
    for z in [6, 10] {
        let high = BlockPos {
            y: Y + 1,
            ..at(15, z)
        };
        roof(&mut state, row(z, 15..=17));
        state.world.set_block(high.x, high.y, z, b.water);
        for (x, dz) in [(14, 0), (16, 0), (15, -1), (15, 1)] {
            state.world.set_block(x, high.y, z + dz, b.stone);
        }
        // Probe the partial cell sideways from the full pipe, then approach
        // it from the opposite bank. Only the first bed has a fall.
        state.world.set_block(15, Y, z, b.water);
        state.world.set_block(16, Y, z, b.water_levels[6]);
        state.world.set_block(17, Y, z, b.water_levels[4]);
        assert!(state.fluid_ticks.schedule(high, &water_id, 1, 0));
        assert!(state.fluid_ticks.schedule(at(17, z), &flowing, 1, 0));
    }
    state.world.fold_overlay();
    run(&mut state, 1);
    assert_eq!(
        [15, 16, 17].map(|x| water(&state, at(x, 6))),
        [BUCKET, 4 * LAYER, 2 * LAYER]
    );
    settled(&state, row(10, 15..=17), BUCKET + 6 * LAYER);
}

#[test]
fn a_partial_lip_loses_its_pipe_support_within_the_same_wave() {
    let mut state = flat();
    let b = state.registry.states;
    let flowing = mc_data::Identifier::parse("minecraft:flowing_water").unwrap();
    let water_id = mc_data::Identifier::parse("minecraft:water").unwrap();
    trench(&mut state, |x, z| {
        ((15..=17).contains(&x) && matches!(z, 6 | 10)).then_some(Y)
    });
    for z in [6, 10] {
        roof(&mut state, row(z, 15..=17));
        for x in 15..=17 {
            state.world.set_block(x, Y, z, b.water_levels[6]);
        }
        for x in 15..=16 {
            state.world.set_block(x, Y - 1, z, b.water);
        }
        let pocket = BlockPos {
            y: Y - 1,
            ..at(16, z + 1)
        };
        hydro::write(
            &mut state,
            pocket,
            Fluid::Water,
            if z == 6 {
                hydro::BUCKET - 3
            } else {
                hydro::BUCKET
            },
            &mut Vec::new(),
        );
        // The western inlet probes upwards over the pipe. The lower
        // deadline then levels three cells before the eastern inlet runs.
        assert!(state.fluid_ticks.schedule(at(15, z), &flowing, 1, 0));
        assert!(state.fluid_ticks.schedule(
            BlockPos {
                y: Y - 1,
                ..at(16, z)
            },
            &water_id,
            1,
            0
        ));
        assert!(state.fluid_ticks.schedule(at(17, z), &flowing, 1, 0));
    }
    state.world.fold_overlay();
    run(&mut state, 1);
    for z in [6, 10] {
        let expected = if z == 6 { BUCKET - 1 } else { BUCKET };
        for p in [at(15, z), at(16, z), at(16, z + 1)] {
            assert_eq!(water(&state, BlockPos { y: Y - 1, ..p }), expected);
        }
    }
    assert_eq!(
        [15, 16, 17].map(|x| water(&state, at(x, 6))),
        [2 * LAYER, 4 * LAYER, 0]
    );
    settled(&state, row(10, 15..=17), 6 * LAYER);
}

#[test]
fn a_full_bank_does_not_pass_water_after_its_support_loses_one_quantum() {
    let mut state = flat();
    let b = state.registry.states;
    let rows = [6, 9];
    let floor = |z| BlockPos {
        y: Y - 1,
        ..at(7, z)
    };
    let pocket = |z| BlockPos {
        y: Y - 1,
        ..at(8, z)
    };
    let water_id = mc_data::Identifier::parse("minecraft:water").unwrap();
    trench(&mut state, |x, z| {
        ((6..=7).contains(&x) && rows.contains(&z)).then_some(Y)
    });
    for z in rows {
        roof(&mut state, row(z, 6..=8));
        for p in [at(6, z), at(7, z), floor(z), pocket(z)] {
            state.world.set_block(p.x, p.y, p.z, b.water);
        }
        for tick in [1, 2] {
            assert!(state.fluid_ticks.schedule(at(6, z), &water_id, tick, 0));
        }
    }
    let mut writes = Vec::new();
    hydro::write(
        &mut state,
        pocket(6),
        Fluid::Water,
        hydro::BUCKET - 2,
        &mut writes,
    );
    state.world.fold_overlay();
    // Both full banks have been examined before the lower pair levels.
    assert!(state.fluid_ticks.schedule(floor(6), &water_id, 1, 1));
    run(&mut state, 1);
    assert_eq!(water(&state, floor(6)), BUCKET - 1);
    assert_eq!(water(&state, pocket(6)), BUCKET - 1);
    assert_eq!(state.world.hydro.stats.water_moved_q, 1);
    for z in rows {
        edit(&mut state, at(8, z), b.air);
    }
    run(&mut state, 1);
    assert_eq!(water(&state, at(8, 6)), 0);
    assert_eq!(water(&state, at(7, 6)), BUCKET);
    settled(&state, row(9, 6..=8), 2 * BUCKET);
}

#[path = "fluid_runoff_quarantine_tests.rs"]
mod quarantine;

fn bad_skull(state: &mut TickState, pos: BlockPos) {
    // The block entity loads normally. Its invalid item components are
    // first read when water actually tries to wash the head away.
    let mut bytes = Vec::new();
    mc_nbt::write_network(
        &mut bytes,
        &mc_nbt::Tag::Compound(vec![
            ("id".into(), mc_nbt::Tag::String("minecraft:skull".into())),
            ("components".into(), mc_nbt::Tag::Int(1)),
        ]),
    )
    .unwrap();
    state.world.set_opaque_block_entity(pos, Some(bytes));
}

fn player_head(state: &TickState) -> u32 {
    state
        .registry
        .blocks
        .by_name_and_props_or_default(
            &mc_data::Identifier::parse("minecraft:player_head").unwrap(),
            &[],
        )
        .unwrap()
        .0
}

#[test]
fn a_rejected_wash_keeps_the_earlier_torch_and_both_independent_pours() {
    for corrupt in [true, false] {
        let mut state = flat();
        let b = state.registry.states;
        let skull = at(18, 7);
        let torch = at(15, 7);
        let head = player_head(&state);
        trench(&mut state, |x, z| {
            ((z == 7 && (15..=18).contains(&x)) || (matches!(z, 4 | 10) && (4..=5).contains(&x)))
                .then_some(Y)
        });
        for p in [at(4, 4), at(16, 7), at(17, 7), at(4, 10)] {
            state.world.set_block(p.x, Y, p.z, b.water);
        }
        state.world.set_block(torch.x, Y, torch.z, b.torch);
        state.world.set_block(skull.x, Y, skull.z, head);
        state.world.fold_overlay();
        if corrupt {
            bad_skull(&mut state, skull);
        }
        let id = mc_data::Identifier::parse("minecraft:water").unwrap();
        for p in [at(4, 4), at(16, 7), at(4, 10)] {
            assert!(state.fluid_ticks.schedule(p, &id, 0, 0));
        }
        let mut writes = Vec::new();
        let mut spawned = Vec::new();
        crate::fluids::run(&mut state, &mut writes, &mut spawned);
        for z in [4, 10] {
            settled(&state, row(z, 4..=5), BUCKET);
        }
        if corrupt {
            assert_eq!(get(&state, torch), b.torch);
            assert!(spawned.is_empty());
            assert!(writes.iter().all(|(p, _)| p.z != 7));
            assert_eq!(state.world.hydro.stats.water_moved_q, u64::from(BUCKET));
        } else {
            settled(&state, row(7, 15..=18), 2 * BUCKET);
            let loot: Vec<_> = spawned
                .iter()
                .map(|&id| {
                    let row = state.entities.row(state.entities.slot_of(id).unwrap());
                    let item = row.item.as_ref().unwrap();
                    (
                        state.registry.items.name_of(item.item_id).unwrap().path(),
                        item.count,
                    )
                })
                .collect();
            assert_eq!(loot, [("torch", 1), ("player_head", 1)]);
        }
    }
}

#[test]
fn an_unfunded_wash_does_not_read_or_quarantine_the_skull() {
    let mut state = flat();
    let b = state.registry.states;
    let origin = at(15, 7);
    let skull = at(16, 7);
    let head = player_head(&state);
    trench(&mut state, |x, z| {
        ((15..=16).contains(&x) && z == 7).then_some(Y)
    });
    roof(&mut state, [origin, skull]);
    state
        .world
        .set_block(origin.x, Y, origin.z, b.water_levels[7]);
    state.world.set_block(skull.x, Y, skull.z, head);
    state.world.fold_overlay();
    bad_skull(&mut state, skull);
    let id = mc_data::Identifier::parse("minecraft:flowing_water").unwrap();
    assert!(state.fluid_ticks.schedule(origin, &id, 1, 0));
    run(&mut state, 1);
    assert_eq!(water(&state, origin), LAYER);
    assert_eq!(get(&state, skull), head);
    assert!(state.world.is_block_active(1, 0));
}

#[test]
fn a_rejected_wash_does_not_pay_a_spill_from_a_quarantined_pool() {
    for corrupt in [false, true] {
        let mut state = flat();
        let b = state.registry.states;
        let lip = at(15, 7);
        let skull = at(18, 7);
        let head = player_head(&state);
        trench(&mut state, |x, z| {
            ((15..=18).contains(&x) && z == 7).then_some(if x == 15 { Y - 1 } else { Y })
        });
        roof(&mut state, row(7, 15..=18));
        for x in 16..=17 {
            state.world.set_block(x, Y, 7, b.water);
        }
        state.world.set_block(skull.x, Y, skull.z, head);
        state.world.fold_overlay();
        if corrupt {
            bad_skull(&mut state, skull);
        }
        let id = mc_data::Identifier::parse("minecraft:water").unwrap();
        assert!(state.fluid_ticks.schedule(at(16, 7), &id, 1, 0));
        run(&mut state, 1);
        if corrupt {
            assert!(!state.world.is_block_active(1, 0));
            assert_eq!(water(&state, lip), 0);
        } else {
            assert_eq!(water(&state, lip), 2 * LAYER);
            settled(&state, row(7, 16..=18), 2 * BUCKET - 2 * LAYER);
        }
    }
}

#[test]
fn a_rejected_wash_breaks_an_already_walked_pressure_pipe() {
    for corrupt in [false, true] {
        let mut state = flat();
        let b = state.registry.states;
        let weak = at(15, 6);
        let strong = at(15, 10);
        let wash = at(15, 13);
        let skull = at(16, 13);
        let head = player_head(&state);
        trench(&mut state, |x, z| {
            [weak, strong, wash, skull].contains(&at(x, z)).then_some(Y)
        });
        roof(&mut state, [weak, strong, wash, skull]);
        for p in [weak, strong]
            .into_iter()
            .chain((6..=10).map(|z| at(16, z)))
        {
            state.world.set_block(p.x, Y - 1, p.z, b.water);
        }
        for (p, id) in [
            (weak, b.water_levels[6]),
            (strong, b.water),
            (wash, b.water),
            (skull, head),
        ] {
            state.world.set_block(p.x, p.y, p.z, id);
        }
        state.world.fold_overlay();
        if corrupt {
            bad_skull(&mut state, skull);
        }
        // First the weak end probes the full U-bend through the east
        // column. Only the final, stronger end can send a layer back.
        let flowing = mc_data::Identifier::parse("minecraft:flowing_water").unwrap();
        let water_id = mc_data::Identifier::parse("minecraft:water").unwrap();
        for (p, id) in [(weak, &flowing), (wash, &water_id), (strong, &water_id)] {
            assert!(state.fluid_ticks.schedule(p, id, 1, 0));
        }
        run(&mut state, 1);
        let east = ChunkPos { x: 1, z: 0 };
        if corrupt {
            let error = state.world.load_error(east).expect("head loot rejected");
            assert!(
                error
                    .reason
                    .contains("block loot block entity: components must be a compound"),
                "{error}"
            );
            assert!(!state.world.is_block_active(1, 0));
            assert_eq!(water(&state, wash), BUCKET);
        } else {
            assert_eq!(water(&state, skull), BUCKET / 2);
        }
        let paid = if corrupt { 0 } else { LAYER };
        assert_eq!(water(&state, weak), 2 * LAYER + paid, "corrupt={corrupt}");
        assert_eq!(water(&state, strong), BUCKET - paid);
    }
}

#[test]
fn a_warm_bank_cannot_feed_a_new_inlet_after_its_ticket_expires() {
    let mut state = flat();
    let b = state.registry.states;
    let [inlet, middle, east] = [14, 15, 16].map(|x| at(x, 7));
    trench(&mut state, |x, z| {
        (z == 7 && (15..=16).contains(&x)).then_some(Y)
    });
    roof(&mut state, [inlet, middle, east]);
    for p in [middle, east] {
        state.world.set_block(p.x, p.y, p.z, b.water);
    }
    state.world.fold_overlay();
    let id = mc_data::Identifier::parse("minecraft:water").unwrap();
    assert!(state.fluid_ticks.schedule(middle, &id, 1, 0));
    run(&mut state, 1);
    assert_eq!(state.world.hydro.stats.flow_completed, 1);
    assert_eq!(state.world.hydro.stats.water_moved_q, 0);

    // The east bucket is still resident and unchanged, but only the two
    // western cells can participate when the new inlet comes due.
    edit(&mut state, inlet, b.water_levels[6]);
    state.tickets.remove("test:bed_1_0");
    state.refresh_active_chunks(state.tick);
    assert!(!state.world.is_block_active(1, 0));
    run(&mut state, 5);
    let stock = |s: &TickState| [inlet, middle, east].map(|p| water(s, p));
    assert_eq!(stock(&state), [5 * LAYER, 5 * LAYER, BUCKET]);

    ticket(&mut state, 1, 0);
    run(&mut state, 5);
    assert_eq!(stock(&state), [6 * LAYER; 3]);
}

// The east neighbours of these two inlets share an observation slot.
// A stationary upper pool must not hide an open bank lower down.
#[test]
fn upper_pool_cannot_fill_a_different_bank_five_blocks_below() {
    let mut state = flat();
    ticket(&mut state, -1, 0);
    admit(&mut state);
    let b = state.registry.states;
    let upper = at(-2, 7);
    let lower = BlockPos {
        x: 1,
        y: Y - 5,
        z: 8,
    };
    let east = |p: BlockPos| BlockPos { x: p.x + 1, ..p };
    for source in [upper, lower] {
        for x in source.x - 1..=source.x + 2 {
            for z in source.z - 1..=source.z + 1 {
                for y in source.y - 1..=source.y {
                    state.world.set_block(x, y, z, b.stone);
                }
            }
        }
        state.world.set_block(source.x, source.y, source.z, b.water);
        let bank = east(source);
        state.world.set_block(
            bank.x,
            bank.y,
            bank.z,
            if source == upper { b.water } else { b.air },
        );
        roof(&mut state, [source, bank]);
    }
    state.world.fold_overlay();
    let id = mc_data::Identifier::parse("minecraft:water").unwrap();
    for source in [upper, lower] {
        assert!(state.fluid_ticks.schedule(source, &id, 1, 0));
    }
    run(&mut state, 1);
    assert_eq!(
        [upper, east(upper), lower, east(lower)].map(|p| water(&state, p)),
        [BUCKET, BUCKET, BUCKET / 2, BUCKET / 2]
    );
}

#[test]
fn a_cold_negative_seam_wakes_a_dry_lip_before_its_first_fall() {
    let mut state = flat();
    ticket(&mut state, -1, 0);
    admit(&mut state);
    let b = state.registry.states;
    let inlet = at(0, 7);
    let lip = at(-1, 7);
    let below = BlockPos { y: Y - 1, ..lip };
    for x in -2..=1 {
        for z in 6..=8 {
            for y in Y - 2..=Y {
                state.world.set_block(x, y, z, b.stone);
            }
        }
    }
    roof(&mut state, [inlet, lip]);
    state
        .world
        .set_block(inlet.x, Y, inlet.z, b.water_levels[6]);
    state.world.set_block(lip.x, Y, lip.z, b.air);
    state.world.set_block(below.x, below.y, below.z, b.air);
    state.world.fold_overlay();
    state.tickets.remove("test:bed_-1_0");
    state.refresh_active_chunks(state.tick);
    assert!(!state.world.is_block_active(-1, 0));
    let id = mc_data::Identifier::parse("minecraft:flowing_water").unwrap();
    assert!(state.fluid_ticks.schedule(inlet, &id, 1, 0));
    let profile = |s: &TickState| [inlet, lip, below].map(|p| water(s, p));
    run(&mut state, 8);
    assert_eq!(profile(&state), [2 * LAYER, 0, 0]);
    ticket(&mut state, -1, 0);
    run(&mut state, 5);
    assert_eq!(profile(&state), [2 * LAYER, 0, 0]);
    run(&mut state, 1);
    assert_eq!(profile(&state), [0, 2 * LAYER, 0]);
    run(&mut state, 5);
    assert_eq!(profile(&state), [0, 0, 2 * LAYER]);
}

#[test]
fn a_reopened_bank_receives_the_next_waves_share_from_the_same_head() {
    let mut state = flat();
    let b = state.registry.states;
    let inlet = at(6, 7);
    let lip = at(7, 7);
    trench(&mut state, |x, z| ((x, z) == (6, 7)).then_some(Y));
    roof(&mut state, [inlet, lip]);
    state
        .world
        .set_block(inlet.x, inlet.y, inlet.z, b.water_levels[6]);
    state.world.fold_overlay();
    let flowing = mc_data::Identifier::parse("minecraft:flowing_water").unwrap();
    assert!(state.fluid_ticks.schedule(inlet, &flowing, 1, 0));
    run(&mut state, 1);
    assert_eq!(water(&state, inlet), 2 * LAYER);
    edit(&mut state, lip, b.air);
    run(&mut state, 5);
    assert_eq!([inlet, lip].map(|p| water(&state, p)), [LAYER; 2]);
}

// The middle cell does not change when the two ends exchange one quantum.
// Starting level is a control with identical mass and identical visible blocks.
fn roofed_trio(uneven: bool) -> TickState {
    let mut state = flat();
    let b = state.registry.states;
    trench(&mut state, |x, z| {
        ((6..=8).contains(&x) && z == 7).then_some(Y)
    });
    roof(&mut state, row(7, 6..=8));
    let stock = if uneven {
        [12_002, 12_001, 12_000]
    } else {
        [12_001; 3]
    };
    for (p, q) in row(7, 6..=8).zip(stock) {
        state.world.set_block(p.x, p.y, p.z, b.water_levels[6]);
        if q != 12_000 {
            state.world.hydro.cells.put(
                p,
                Some(hydro::Remainder {
                    kind: Fluid::Water,
                    q,
                }),
            );
        }
    }
    state.world.fold_overlay();
    let flowing = mc_data::Identifier::parse("minecraft:flowing_water").unwrap();
    assert!(state.fluid_ticks.schedule(at(6, 7), &flowing, 1, 0));
    state
}

#[test]
fn one_quantum_exchange_wakes_the_unchanged_middle_before_its_floor_drain_does() {
    for uneven in [true, false] {
        let mut state = roofed_trio(uneven);
        let b = state.registry.states;
        let middle = at(7, 7);
        let floor = BlockPos { y: Y - 1, ..middle };
        let pocket = BlockPos { z: 8, ..floor };
        state.world.set_block(floor.x, floor.y, floor.z, b.water);
        state.world.set_block(pocket.x, pocket.y, pocket.z, b.air);
        state.world.fold_overlay();
        let full = mc_data::Identifier::parse("minecraft:water").unwrap();
        assert!(state.fluid_ticks.schedule(floor, &full, 2, 0));
        run(&mut state, 1);
        settled(&state, row(7, 6..=8), 36_003);
        run(&mut state, 4);
        assert_eq!([floor, pocket].map(|p| water(&state, p)), [24_000; 2]);
        assert_eq!(water(&state, middle), 12_001);
        run(&mut state, 1);
        // The exchange at t1 wakes the middle at t6. The floor's own
        // change at t2 cannot wake it until t7.
        let fall = if uneven { 12_001 } else { 0 };
        assert_eq!(water(&state, floor), 24_000 + fall);
        assert_eq!(water(&state, middle), 12_001 - fall);
        assert_eq!(mass(&state, row(7, 6..=8).chain([floor, pocket])), 84_003);
        if !uneven {
            run(&mut state, 1);
            assert_eq!(water(&state, floor), 36_001);
        }
    }
}

#[test]
fn one_quantum_exchange_wakes_lava_above_on_the_lava_clock() {
    for uneven in [true, false] {
        let mut state = roofed_trio(uneven);
        let b = state.registry.states;
        let lower = at(6, 7);
        let upper = BlockPos { y: Y + 1, ..lower };
        state
            .world
            .set_block(upper.x, upper.y, upper.z, b.lava_levels[0]);
        state.world.fold_overlay();
        let lava = mc_data::Identifier::parse("minecraft:lava").unwrap();
        assert!(state.fluid_ticks.schedule(upper, &lava, 32, 0));
        run(&mut state, 30);
        settled(&state, row(7, 6..=8), 36_003);
        assert_eq!(get(&state, upper), b.lava_levels[0]);
        run(&mut state, 1);
        if !uneven {
            assert_eq!(water(&state, lower), 12_001);
            assert_eq!(get(&state, upper), b.lava_levels[0]);
            run(&mut state, 1);
        }
        assert_eq!(get(&state, lower), b.stone);
        assert_eq!(water(&state, upper), 1);
        assert_eq!(mass(&state, row(7, 7..=8)), 24_002);
    }
}

#[test]
fn a_protected_floor_blocks_either_end_of_an_unclaimed_pool() {
    let mut state = flat();
    let lanes = [(14, 7), (15, 11), (14, 15)];
    trench(&mut state, |x, z| {
        lanes
            .iter()
            .any(|&(start, lane)| lane == z && (start..=start + 1).contains(&x))
            .then_some(Y)
    });
    // Only the supporting block is protected: first under the bank, then
    // under the inlet. The third lane has the same unclaimed upper cells.
    claim(&mut state, [15, Y - 1, 7], [15, Y - 1, 11]);
    let source = state.registry.states.water;
    for (x, z) in lanes {
        let cells = [at(x, z), at(x + 1, z)];
        for p in cells {
            assert!(!crate::plugin_player::protects_cell(&state, p));
        }
        roof(&mut state, cells);
        edit(&mut state, cells[0], source);
    }
    run(&mut state, 5);
    let pools = lanes.map(|(x, z)| [at(x, z), at(x + 1, z)].map(|p| water(&state, p)));
    assert_eq!(pools, [[BUCKET, 0], [BUCKET, 0], [BUCKET / 2; 2]]);
}
