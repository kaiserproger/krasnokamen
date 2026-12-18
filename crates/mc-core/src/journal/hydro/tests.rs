use super::*;
use crate::fluids::Fluid;
use crate::journal_budget::entries_bytes;

const OVER: Dimension = Dimension::Overworld;
const POS: BlockPos = BlockPos { x: -1, y: 64, z: 0 };

#[test]
fn paged_paid_rain_and_cold_dust_reject_missing_swapped_or_corrupt_pages() {
    let mut hydro = Hydrology {
        atmosphere: Atmosphere {
            step: 8,
            clear_steps: 4,
            rain_prefix: 9,
            cursor: 16,
            owed_q: 256 * 3 + 16 - 4,
            ..Default::default()
        },
        ..Default::default()
    };
    hydro.catchments.put(
        [-1, 0],
        Some(Catchment {
            first: 0,
            anchor: 6,
        }),
    );
    let column = Column {
        y: 64,
        runoff_q: 334,
        anchor: 10,
    };
    hydro.columns.put([-1, 0], Some(column));
    for x in 0..PAGE_ROWS as i32 {
        let key = BlockPos { x, ..POS };
        hydro.cells.put(
            key,
            Some(Remainder {
                kind: Fluid::Water,
                q: 1,
            }),
        );
    }
    let mut globals = Globals::new();
    let header = hydro.store(OVER, 9, &mut globals).unwrap();
    let restored = header.load(OVER, 9, &globals).unwrap();
    assert_eq!(restored.columns.get([-1, 0]), Some(column));
    assert_eq!(restored.cells.rows, hydro.cells.rows);
    let last = page_key(OVER, 1);
    let mut page = globals.remove(&last).unwrap();
    assert!(header.load(OVER, 9, &globals).is_err());
    let first = page_key(OVER, 0);
    let full = globals.insert(first.clone(), page).unwrap();
    globals.insert(last.clone(), full);
    assert!(header.load(OVER, 9, &globals).is_err());
    let full = globals.remove(&last).unwrap();
    page = globals.insert(first, full).unwrap();
    page.payload.push(b' '); // Still valid JSON; the digest alone must detect it.
    globals.insert(last, page);
    assert!(
        header
            .load(OVER, 9, &globals)
            .unwrap_err()
            .to_string()
            .contains("checksum")
    );
    hydro.atmosphere.cursor -= 1; // The negative seam no longer owns the extra q.
    hydro.atmosphere.owed_q -= 1;
    assert!(
        hydro
            .validate(OVER, 9)
            .unwrap_err()
            .to_string()
            .contains("anchor")
    );
}

#[test]
fn sparse_postimages_preserve_clears_and_queue_charges_spare_capacity() {
    let mut hydro = Hydrology::default();
    let mut prior = Atmosphere::default();
    let mut batch = Vec::new();
    for x in -100..100 {
        hydro.soil.put(BlockPos { x, ..POS }, Some(51));
    }
    hydro.journal(1, &mut prior, &mut batch).unwrap();
    let mut recovered = Hydrology::default();
    let JournalEntry::Hydro { delta } = batch.pop().unwrap() else {
        unreachable!()
    };
    delta.apply(&mut recovered);
    hydro.soil.put(POS, Some(13));
    hydro.soil.put(POS, Some(11));
    hydro.soil.put(POS, None);
    hydro.journal(2, &mut prior, &mut batch).unwrap();
    let JournalEntry::Hydro { delta } = &mut batch[0] else {
        unreachable!()
    };
    assert_eq!(delta.rows, [Row::Soil(POS, None)]);
    for _ in 0..2 {
        delta
            .validate(OVER, &recovered, &mut Batch::new(2, 2))
            .unwrap();
        delta.apply(&mut recovered);
        assert_eq!(recovered.soil.get(POS), None);
        assert_eq!(recovered.soil.get(BlockPos { x: 0, ..POS }), Some(51));
    }
    delta.rows.reserve(300);
    let capacity = delta.rows.capacity() * size_of::<Row>();
    assert!(entries_bytes(&batch) >= capacity + size_of::<JournalEntry>());
    batch.clear();
    recovered.journal(3, &mut prior, &mut batch).unwrap();
    assert!(
        batch.is_empty(),
        "accepted images must not be journaled again"
    );
    recovered.atmosphere.cloud_q = 11;
    recovered.journal(4, &mut prior, &mut batch).unwrap();
    let [JournalEntry::Hydro { delta }] = batch.as_slice() else {
        panic!("cloud-only WAL lost")
    };
    assert!(delta.rows.is_empty());
    delta.apply(&mut hydro);
    assert_eq!(hydro.atmosphere.cloud_q, 11);
}

#[test]
fn aggregate_anchor_cannot_reassign_regress_overdraw_or_hide_unpaid_rain() {
    let mut base = Hydrology::default();
    let key = [-1, 0];
    base.catchments.put(
        key,
        Some(Catchment {
            first: 0,
            anchor: 2,
        }),
    );
    base.atmosphere.rain_prefix = 4;
    base.atmosphere.owed_q = 512;
    let change = |tick, first, anchor, owed_q| Delta {
        tick,
        atmosphere: Atmosphere {
            owed_q,
            ..base.atmosphere
        },
        rows: vec![Row::Catchment(key, Catchment { first, anchor })],
    };
    for delta in [
        change(1, 256, 2, 512),
        change(1, 0, 1, 768),
        change(1, 0, 5, 0),
    ] {
        assert!(delta.validate(OVER, &base, &mut Batch::new(1, 1)).is_err());
    }

    let mut batch = Batch::new(1, 3);
    change(1, 0, 3, 256)
        .validate(OVER, &base, &mut batch)
        .unwrap();
    // Comparing tick 3 only to the checkpoint would allow the old anchor again.
    assert!(
        change(3, 0, 2, 512)
            .validate(OVER, &base, &mut batch)
            .is_err()
    );

    let mut unpaid = base.capture();
    change(1, 0, 3, 512).apply(&mut unpaid);
    assert!(
        unpaid
            .validate(OVER, 1)
            .unwrap_err()
            .to_string()
            .contains("unpaid")
    );
    change(1, 0, 3, 256).apply(&mut unpaid);
    let mut globals = Globals::new();
    let header = unpaid.store(OVER, 1, &mut globals).unwrap();
    assert_eq!(
        header.load(OVER, 1, &globals).unwrap().atmosphere.owed_q,
        256
    );

    let mut entries = Vec::new();
    let mut prior = unpaid.atmosphere;
    unpaid.catchments.put(key, None);
    let error = unpaid.journal(2, &mut prior, &mut entries).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("cannot delete registered catchment")
    );
    assert!(entries.is_empty());
}

#[test]
fn held_postimage_requires_a_paid_overworld_column_not_a_second_debt() {
    let mut hydro = Hydrology::default();
    hydro.held.put(POS, Some(96_001));
    hydro.catchments.put([-1, 0], Some(Catchment::default()));
    assert!(hydro.validate(OVER, 0).is_err());
    hydro.columns.put(
        [-1, 0],
        Some(Column {
            y: 95,
            ..Default::default()
        }),
    );
    let mut globals = Globals::new();
    let header = hydro.store(OVER, 0, &mut globals).unwrap();
    let restored = header.load(OVER, 0, &globals).unwrap();
    assert_eq!(restored.held.get(POS), Some(96_001));
    assert_eq!(restored.atmosphere.owed_q, 0);
    assert!(hydro.validate(Dimension::End, 0).is_err());
    hydro.catchments.put([-1, 0], None);
    assert!(hydro.validate(OVER, 0).is_err());
}

#[test]
fn kelp_layers_need_a_matching_dimension_and_final_block_without_relaxing_bounds() {
    let registry = crate::tick_tests::full_registry();
    let kelp = registry
        .blocks
        .block(&mc_data::Identifier::parse("minecraft:kelp").unwrap())
        .unwrap()
        .default
        .0;
    let block = |x, state| JournalEntry::Block {
        pos: [x, POS.y, POS.z],
        state,
    };
    let layer = Remainder {
        kind: Fluid::Water,
        q: 6_000,
    };
    let mut delta = Delta {
        tick: 1,
        atmosphere: Atmosphere::default(),
        rows: vec![Row::Cell(POS, Some(layer))],
    };
    let mut hydro = Hydrology::default();
    let entries = vec![
        JournalEntry::Hydro {
            delta: delta.clone(),
        },
        block(POS.x + 1, kelp),
        JournalEntry::Dimension {
            dimension: Dimension::End,
            entries: vec![block(POS.x, kelp)],
        },
    ];
    let routed = crate::dimensions::journal_for_dimension(&[(1, 1, entries)], OVER);
    let mut wrong = Batch::new(1, 1);
    wrong.bind_layers(&routed[0].2, &registry.blocks);
    assert!(delta.validate(OVER, &hydro, &mut wrong).is_err());
    let mut valid = Batch::new(1, 1);
    let local = [
        JournalEntry::Hydro {
            delta: delta.clone(),
        },
        block(POS.x, kelp),
    ];
    valid.bind_layers(&local, &registry.blocks);
    delta.validate(OVER, &hydro, &mut valid).unwrap();
    delta.apply(&mut hydro);
    delta.validate(OVER, &hydro, &mut Batch::new(1, 1)).unwrap();
    let clear = Delta {
        tick: 2,
        atmosphere: Atmosphere::default(),
        rows: vec![Row::Cell(POS, None)],
    };
    let release = block(POS.x, registry.states.water_levels[7]);
    for cleared in [false, true] {
        let mut entries = local.to_vec();
        if cleared {
            entries.push(JournalEntry::Hydro {
                delta: clear.clone(),
            });
        }
        entries.push(release.clone());
        let mut batch = Batch::new(1, 2);
        batch.bind_layers(&entries, &registry.blocks);
        let prior = Hydrology::default();
        for entry in &entries {
            if let JournalEntry::Hydro { delta } = entry {
                let result = delta.validate(OVER, &prior, &mut batch);
                if cleared {
                    result.unwrap();
                } else {
                    // No second marker: even the intermediate owner is unproven.
                    assert!(result.unwrap_err().to_string().contains("unowned layer"));
                }
            }
        }
        let replay = crate::journal::apply_batch_images(
            crate::journal::Replay::default(),
            &[(1, 2, entries)],
        );
        let water = replay.hydro.unwrap();
        assert_eq!(
            water.validate_tail(&registry, &replay.blocks).is_ok(),
            cleared
        );
        assert_eq!(water.cells.get(POS), (!cleared).then_some(layer));
    }
    for (kind, q) in [
        (Fluid::Lava, 6_000),
        (Fluid::Water, 0),
        (Fluid::Water, 48_000),
        (Fluid::Water, 48_001),
    ] {
        delta.rows[0] = Row::Cell(POS, Some(Remainder { kind, q }));
        let mut batch = Batch::new(1, 1);
        batch.bind_layers(&local, &registry.blocks);
        assert!(
            delta.validate(OVER, &hydro, &mut batch).is_err(),
            "{kind:?} {q}"
        );
    }
}

#[test]
fn whole_layer_proof_cannot_cross_a_tick_or_revive_cleared_stock() {
    let registry = crate::tick_tests::full_registry();
    let kelp = registry
        .blocks
        .block(&mc_data::Identifier::parse("minecraft:kelp_plant").unwrap())
        .unwrap()
        .default
        .0;
    let block = |state| JournalEntry::Block {
        pos: [POS.x, POS.y, POS.z],
        state,
    };
    let stock = Remainder {
        kind: Fluid::Water,
        q: 2 * LAYER,
    };
    let image = |tick, value| JournalEntry::Hydro {
        delta: Delta {
            tick,
            atmosphere: Atmosphere::default(),
            rows: vec![Row::Cell(POS, value)],
        },
    };
    let check = |prior: &Hydrology, hi, entries: &[JournalEntry]| {
        let mut batch = Batch::new(1, hi);
        batch.bind_layers(entries, &registry.blocks);
        for entry in entries {
            if let JournalEntry::Hydro { delta } = entry {
                delta.validate(OVER, prior, &mut batch)?;
            }
        }
        Ok::<_, CoreError>(())
    };
    let mut prior = Hydrology::default();
    let grow = || image(1, Some(stock));
    let owner = || block(kelp);
    // A later marker proves where the first tick ended. Its own block
    // cannot authorize a missing, overwritten or ambiguous earlier owner.
    check(&prior, 1, &[grow(), owner()]).unwrap();
    check(&prior, 2, &[grow(), owner(), image(2, Some(stock))]).unwrap();
    for (hi, entries) in [
        (2, vec![grow(), owner()]),
        (2, vec![grow(), image(2, None), owner()]),
        (3, vec![grow(), owner(), image(3, None)]),
        (1, vec![grow(), owner(), block(registry.states.stone)]),
    ] {
        let error = check(&prior, hi, &entries).unwrap_err();
        assert!(error.to_string().contains("unowned layer"), "{error}");
    }
    prior.cells.put(POS, Some(stock));
    let restore = || image(2, Some(stock));
    let cleared = || image(1, None);
    check(&prior, 2, &[grow(), restore()]).unwrap();
    check(
        &prior,
        2,
        &[grow(), block(registry.states.stone), owner(), restore()],
    )
    .unwrap();
    let overwritten = [grow(), block(registry.states.stone), restore(), owner()];
    let error = check(&prior, 2, &overwritten).unwrap_err();
    assert!(error.to_string().contains("unowned layer"), "{error}");
    check(&prior, 2, &[cleared(), restore(), owner()]).unwrap();
    let error = check(&prior, 2, &[cleared(), restore()]).unwrap_err();
    assert!(error.to_string().contains("unowned layer"), "{error}");
}

#[test]
fn duplicate_cell_and_unpaid_vapour_are_not_accepted_as_absolute_stock() {
    let mut delta = Delta {
        tick: 5,
        atmosphere: Atmosphere {
            step: 3,
            ..Default::default()
        },
        rows: vec![
            Row::Cell(
                POS,
                Some(Remainder {
                    kind: Fluid::Lava,
                    q: 17,
                }),
            ),
            Row::Cell(POS, None),
        ],
    };
    let hydro = Hydrology::default();
    assert!(delta.validate(OVER, &hydro, &mut Batch::new(5, 5)).is_err());
    for bad in [
        Row::Vapour(3, Some(1)),
        Row::Vapour(1204, Some(1)),
        Row::Vapour(4, Some(0)),
        Row::Soil(POS, Some(577)),
        Row::Held(POS, Some(0)),
        Row::Held(BlockPos { y: 320, ..POS }, Some(8)),
        Row::Cell(
            POS,
            Some(Remainder {
                kind: Fluid::Water,
                q: 6000,
            }),
        ),
    ] {
        delta.rows.clear();
        delta.rows.push(bad);
        assert!(
            delta.validate(OVER, &hydro, &mut Batch::new(5, 5)).is_err(),
            "{bad:?}"
        );
    }
}
