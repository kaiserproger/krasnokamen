use super::*;
use crate::fluids::bucket_target;

fn fence(registry: &CoreRegistry) -> u32 {
    registry
        .blocks
        .by_name_and_props_or_default(
            &mc_data::Identifier::parse("minecraft:oak_fence").unwrap(),
            &["west", "north", "south"].map(|side| (side.into(), "true".into())),
        )
        .unwrap()
        .0
}

#[test]
fn waterlogged_fence_feeds_across_admission_and_restart_until_scooped() {
    let dir = tempfile::tempdir().unwrap();
    let config = CoreConfig::new(dir.path().to_owned(), 42);
    let registry = CoreRegistry::load(None).unwrap();
    let s = registry.states;
    let dry = fence(&registry);
    let chunks = [0, 1].map(|cx| {
        let mut chunk = mc_world::Chunk::empty(
            ChunkPos { x: cx, z: 0 },
            BlockStateId(s.air),
            mc_data::Identifier::parse("minecraft:plains").unwrap(),
        );
        for dx in 0..16u8 {
            let x = cx * 16 + i32::from(dx);
            // Parallel control: free water, unlike the fence's captive
            // bucket, can cross the seam and finance exactly 23 wet cells.
            chunk.set_block(dx, Y + 2, 12, BlockStateId(s.stone));
            for z in [8, 12] {
                chunk.set_block(dx, Y - 1, z, BlockStateId(s.stone));
                for bank in [z - 1, z + 1] {
                    chunk.set_block(dx, Y, bank, BlockStateId(s.stone));
                }
                let id = match (x, z) {
                    (7 | 31, _) => s.stone,
                    (8, 8) => dry,
                    (8 | 9, 12) => s.water,
                    (10, 12) => s.water_levels[1],
                    _ => continue,
                };
                chunk.set_block(dx, Y, z, BlockStateId(id));
            }
        }
        chunk.status = "minecraft:full".into();
        chunk
    });
    fixture_store(&config)
        .unwrap()
        .fill_generated(
            crate::native_checkpoint::dimension_id(Dimension::Overworld),
            &chunks,
            &registry.blocks,
            &registry.items,
        )
        .unwrap();
    let mut state = load(&config);
    let mut writer = JournalWriter::open_test(dir.path(), 32).unwrap();
    state.tickets.remove("test:bed_1_0");
    let eye = [8.5, f64::from(Y + 3), 8.5];
    let (source, wet) = bucket_target(&state, eye, 0.0, 90.0, Some(Fluid::Water)).unwrap();
    assert_eq!(source, at(8, 8));
    assert_eq!(crate::fluids::waterlogged(&state, dry, true), Some(wet));
    state.write_block(source, wet);
    durable_ticks(&mut state, &mut writer, 50);
    assert!(!state.world.is_block_active(1, 0));
    let captive = |state: &TickState| {
        assert_eq!(get(state, source), wet);
        assert_eq!(hydro::free(state, source, Fluid::Water), None);
        assert_eq!(mass(state, row(8, 9..=30)), 0);
    };
    captive(&state);
    let stock = 23 * LAYER;
    settled(&state, row(12, 8..=15), stock);
    assert_eq!(mass(&state, row(12, 16..=30)), 0);

    ticket(&mut state, 1, 0);
    admit(&mut state);
    durable_ticks(&mut state, &mut writer, 30);
    assert!(water(&state, at(20, 12)) >= LAYER, "admitted tail");
    assert_eq!(water(&state, at(24, 12)), 0, "no instantaneous fill");
    captive(&state);
    // Tickets are durable too. Save with only the receiver requested.
    state.tickets.remove("test:bed_0_0");
    durable_ticks(&mut state, &mut writer, 1);
    let tick = state.tick;
    let east =
        |s: &TickState| -> [u32; 15] { std::array::from_fn(|i| water(s, at(16 + i as i32, 12))) };
    let saved = east(&state);
    let budget = saved.iter().sum::<u32>();
    assert_eq!(mass(&state, row(12, 8..=15)) + budget, stock);
    let mut manifest = read_manifest(&config).unwrap();
    checkpoint(&mut state, dir.path(), &mut writer, &mut manifest);
    drop(writer);

    // The independent front may redistribute only what it already received.
    let isolated = |s: &TickState| {
        assert!(!s.world.has_chunk(0, 0));
        assert_eq!(mass(s, row(8, 16..=30)), 0);
        assert_eq!(mass(s, row(12, 16..=30)), budget);
        assert!(water(s, at(20, 12)) >= LAYER);
        assert_eq!(water(s, at(30, 12)), 0);
    };
    let removed = state.world.evict_outside(&state.desired_chunks());
    assert_eq!(removed, [ChunkPos { x: 0, z: 0 }]);
    crate::fluids::hydrate(&mut state, &[], &removed);
    run(&mut state, 24);
    isolated(&state);
    let redistributed = east(&state);
    drop(state);
    let mut state = recover_dimension_state(&config, Dimension::Overworld).unwrap();
    assert_eq!(state.tick, tick);
    admit(&mut state);
    assert_eq!(east(&state), saved);
    run(&mut state, 24);
    isolated(&state);
    assert_eq!(east(&state), redistributed);
    ticket(&mut state, 0, 0);
    admit(&mut state);
    run(&mut state, 80);
    captive(&state);
    settled(&state, row(12, 8..=30), stock);
    let pickup = bucket_target(&state, eye, 0.0, 90.0, None).unwrap();
    assert_eq!(pickup, (source, dry));
    state.write_block(pickup.0, pickup.1);
    run(&mut state, 180);
    assert_eq!(get(&state, source), dry);
    assert_eq!(hydro::free(&state, source, Fluid::Water), None);
    assert_eq!(mass(&state, row(8, 9..=30)), 0);
    settled(&state, row(12, 8..=30), stock);
}

#[test]
fn admitted_prefix_cannot_draw_through_a_closed_face_or_from_non_water() {
    let mut state = flat();
    let s = state.registry.states;
    let stair = |facing: &str| {
        state
            .registry
            .blocks
            .by_name_and_props_or_default(
                &mc_data::Identifier::parse("minecraft:oak_stairs").unwrap(),
                &[
                    ("facing".into(), facing.into()),
                    ("waterlogged".into(), "true".into()),
                ],
            )
            .unwrap()
            .0
    };
    let inlets = [
        (4, stair("west")),
        (7, stair("east")),
        (10, fence(&state.registry)),
        (13, s.lava_levels[0]),
    ];
    trench(&mut state, |x, z| {
        ((8..=26).contains(&x) && matches!(z, 4 | 7 | 10 | 13)).then_some(Y)
    });
    // A residual wet prefix tests the admission proof itself. A dry bed
    // would only test whether ordinary flow can start through the inlet.
    for (z, inlet) in inlets {
        roof(&mut state, row(z, 8..=26));
        state.world.set_block(8, Y, z, inlet);
        for dx in 1..=10 {
            state
                .world
                .set_block(8 + dx, Y, z, s.water_levels[dx.min(7) as usize]);
        }
    }
    state.world.fold_overlay();
    let stock = 31 * LAYER;
    for (z, _) in inlets {
        assert_eq!(mass(&state, row(z, 9..=18)), stock);
    }
    run(&mut state, 5);
    for (z, inlet) in inlets {
        assert_eq!(get(&state, at(8, z)), inlet);
        assert_eq!(water(&state, at(19, z)), 0);
    }
    run(&mut state, 55);
    for (z, inlet) in inlets {
        // Neither orientation of a wet stair is a free source. The real
        // lava contact costs two layers from the prefix, not the whole run.
        let (block, paid) = if z == 13 {
            (s.obsidian, 2 * LAYER)
        } else {
            (inlet, 0)
        };
        assert_eq!(get(&state, at(8, z)), block, "changed inlet z={z}");
        assert_eq!(hydro::free(&state, at(8, z), Fluid::Water), None);
        settled(&state, row(z, 9..=26), stock - paid);
    }
    assert_eq!(state.world.hydro.vapour.rows.values().sum::<u64>(), 12_000);
}
