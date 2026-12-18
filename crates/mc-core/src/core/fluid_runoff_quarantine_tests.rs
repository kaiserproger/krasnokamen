use super::*;

#[test]
fn a_surviving_donor_wets_its_other_bank_on_the_normal_water_clock() {
    for (source, duplicate) in [(16, false), (16, true), (15, false)] {
        let mut state = flat();
        let water_id = mc_data::Identifier::parse("minecraft:water").unwrap();
        let skull = at(source - 1, 7);
        let head = player_head(&state);
        let b = state.registry.states;
        trench(&mut state, |x, z| {
            ((skull.x..=17).contains(&x) && z == 7).then_some(Y)
        });
        roof(&mut state, row(7, skull.x..=17));
        state.world.set_block(skull.x, Y, 7, head);
        for x in source..=16 {
            state.world.set_block(x, Y, 7, b.water);
        }
        state.world.fold_overlay();
        bad_skull(&mut state, skull);
        assert!(state.fluid_ticks.schedule(at(source, 7), &water_id, 1, -1));
        if duplicate {
            assert!(state.fluid_ticks.schedule(at(source, 7), &water_id, 1, 1));
        }
        run(&mut state, 1);
        assert!(state.world.load_error(ChunkPos { x: 0, z: 0 }).is_some());
        assert_eq!(water(&state, at(16, 7)), BUCKET);
        assert_eq!(water(&state, at(17, 7)), 0, "no second attempt this wave");
        run(&mut state, 4);
        assert_eq!(water(&state, at(17, 7)), 0, "no early credit");
        run(&mut state, 1);
        settled(&state, row(7, 16..=17), BUCKET);
    }
}

#[test]
fn a_vertical_rejection_keeps_pending_sides_but_not_the_paid_fall() {
    let mut state = flat();
    let b = state.registry.states;
    let head = player_head(&state);
    let skull = BlockPos {
        y: Y - 1,
        ..at(18, 7)
    };
    let fall = at(24, 7);
    let receiver = BlockPos { y: Y - 1, ..fall };
    trench(&mut state, |x, z| match (x, z) {
        (18 | 24, 7) => Some(Y - 1),
        (20..=21, 4 | 10) => Some(Y),
        _ => None,
    });
    let water_id = mc_data::Identifier::parse("minecraft:water").unwrap();
    let flowing_id = mc_data::Identifier::parse("minecraft:flowing_water").unwrap();
    for (i, p) in [at(20, 4), fall, at(18, 7), at(20, 10)]
        .into_iter()
        .enumerate()
    {
        state.world.set_block(p.x, p.y, p.z, b.water);
        assert!(state.fluid_ticks.schedule(p, &water_id, 0, i as i32 - 2));
    }
    state.world.set_block(skull.x, skull.y, skull.z, head);
    state
        .world
        .set_block(receiver.x, receiver.y, receiver.z, b.water_levels[7]);
    state.world.fold_overlay();
    bad_skull(&mut state, skull);
    assert!(state.fluid_ticks.schedule(receiver, &flowing_id, 0, 2));
    let original = state.fluid_ticks.image().due;
    crate::fluids::run(&mut state, &mut Vec::new(), &mut Vec::new());
    assert!(state.world.load_error(ChunkPos { x: 1, z: 0 }).is_some());
    let stats = state.world.hydro.stats;
    assert_eq!(stats.water_moved_q, u64::from(BUCKET - LAYER));
    let queue = state.fluid_ticks.image();
    let pending: Vec<_> = queue.due.iter().filter(|t| t.deadline == 0).collect();
    assert_eq!(pending, [&original[0], &original[3]]);
    assert_eq!(
        (
            stats.flow_admitted,
            stats.flow_completed,
            stats.flow_deferred
        ),
        (5, 3, 2)
    );
}

#[test]
fn a_side_rejection_preserves_the_unstarted_row_through_checkpoint_and_wal() {
    let dir = tempfile::tempdir().unwrap();
    let config = CoreConfig::new(dir.path().to_owned(), 42);
    let mut registry = crate::tick_tests::full_registry();
    crate::plugin_startup::apply(
        &mut registry,
        &mc_plugin_host::DeploymentContribution::default(),
        None,
        &[],
    )
    .unwrap();
    let registry = Arc::new(registry);
    let b = registry.states;
    let head = registry
        .blocks
        .block(&mc_data::Identifier::parse("minecraft:player_head").unwrap())
        .unwrap()
        .default;
    let chunks = [0, 1].map(|cx| {
        let mut chunk = mc_world::Chunk::empty(
            ChunkPos { x: cx, z: 0 },
            BlockStateId(b.air),
            mc_data::Identifier::parse("minecraft:plains").unwrap(),
        );
        for dx in 0..16u8 {
            for z in 3..=11u8 {
                let block = match (cx * 16 + i32::from(dx), z) {
                    (15, 7) => head,
                    (16, 7) | (8, 4 | 10) => BlockStateId(b.water),
                    (9, 10) => BlockStateId(b.air),
                    _ => BlockStateId(b.stone),
                };
                chunk.set_block(dx, Y - 1, z, BlockStateId(b.stone));
                chunk.set_block(dx, Y, z, block);
                chunk.set_block(dx, Y + 2, z, BlockStateId(b.stone));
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
    let open = || {
        let store = fixture_store(&config).unwrap();
        let (mut state, _, _) =
            recover_tick_state(&config, &registry, &store, false, None, None).unwrap();
        for x in 0..=1 {
            ticket(&mut state, x, 0);
        }
        admit(&mut state);
        state
    };
    let mut state = open();
    let water_id = mc_data::Identifier::parse("minecraft:water").unwrap();
    // The last service in priority order was inserted first. A fresh issue
    // after quarantine would lose its original place even at equal deadline.
    for (p, priority) in [(at(8, 10), 2), (at(16, 7), 0), (at(8, 4), -1)] {
        assert!(state.fluid_ticks.schedule(p, &water_id, 2, priority));
    }
    let mut writer = JournalWriter::open_test(dir.path(), 32).unwrap();
    durable_ticks(&mut state, &mut writer, 1);
    let mut manifest = read_manifest(&config).unwrap();
    checkpoint(&mut state, dir.path(), &mut writer, &mut manifest);
    let pending = state.fluid_ticks.image().due;
    assert_eq!(pending.len(), 3);
    // Only the live block entity is malformed. Reopen the last good column
    // from the checkpoint plus the actual post-rejection queue delta.
    assert_eq!(get(&state, at(15, 7)), head.0);
    assert_eq!(water(&state, at(16, 7)), BUCKET);
    bad_skull(&mut state, at(15, 7));
    durable_ticks(&mut state, &mut writer, 1);
    let stats = state.world.hydro.stats;
    let error = state
        .world
        .load_error(ChunkPos { x: 0, z: 0 })
        .unwrap_or_else(|| {
            panic!(
                "expected head rejection: {stats:?}, {:?}",
                state.fluid_ticks.image().due
            )
        });
    assert!(
        error.reason.contains("components must be a compound"),
        "{error}"
    );
    let still_due = |s: &TickState| {
        let image = s.fluid_ticks.image();
        let old: Vec<_> = image.due.iter().filter(|t| t.deadline <= 2).collect();
        assert_eq!(old, [&pending[2]], "only the last row had not run");
    };
    still_due(&state);
    assert_eq!(
        (
            stats.flow_admitted,
            stats.flow_completed,
            stats.flow_deferred
        ),
        (3, 2, 1)
    );
    drop((state, writer));
    let mut reopened = open();
    assert_eq!(reopened.tick, 2);
    still_due(&reopened);
    assert_eq!(water(&reopened, at(9, 10)), 0);
    run(&mut reopened, 1);
    settled(&reopened, row(10, 8..=9), BUCKET);
    assert!(
        reopened
            .fluid_ticks
            .image()
            .due
            .iter()
            .all(|t| t.deadline > 2)
    );
}
