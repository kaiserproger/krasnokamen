//! Real tick capture, native writer/ACK/prune and crash replay. Hold the
//! simulation so that no hydraulic step can change the stock being saved.
use super::*;
use crate::dimensions::Dimension;
use crate::fluids::Fluid;
use crate::fluids::hydro::{self, Catchment, Column, Hydrology};
use crate::native_checkpoint::tests::store_open;
use mc_world::ChunkPos;

const X: [i32; 4] = [-1, 0, 15, 16];
fn pos(x: i32) -> BlockPos {
    BlockPos { x, y: 200, z: 4 }
}

fn ensure(state: &mut TickState, x: i32) -> ChunkPos {
    let chunk = ChunkPos {
        x: x.div_euclid(16),
        z: 0,
    };
    state
        .world
        .ensure_blocking(&[(chunk, 0)].into_iter().collect());
    chunk
}

fn register(state: &mut TickState, x: i32) {
    let chunk = ensure(state, x);
    let key = [chunk.x, chunk.z];
    let areas = &mut state.world.hydro.catchments;
    if areas.get(key).is_none() {
        let first = areas.rows.len() as u64 * 256;
        areas.put(key, Some(Catchment { first, anchor: 0 }));
    }
}

fn pour(state: &mut TickState, x: i32, kind: Fluid, q: u16) {
    let mut writes = Vec::new();
    hydro::write(state, pos(x), kind, q, &mut writes);
    state.merge_block_writes.extend(writes);
    assert_eq!(hydro::free(state, pos(x), kind), Some(q));
}

fn generated(drill: &mut Drill) {
    while let Some(bases) = crate::dimensions::checkpoint::take_generated(&mut drill.state) {
        bases.fill_generated().unwrap();
    }
}

fn check(world: &mut TickState, stock: [u16; 4]) {
    for (x, q) in X.into_iter().zip(stock) {
        let chunk = ensure(world, x);
        assert!(
            world
                .world
                .hydro
                .catchments
                .get([chunk.x, chunk.z])
                .is_some()
        );
        assert_eq!(hydro::free(world, pos(x), Fluid::Water), Some(q), "x={x}");
        assert_eq!(
            world.world.block_at(x, 200, 4),
            Some(hydro::projection(world, Fluid::Water, q))
        );
    }
    eprintln!("tick={} x={X:?} water_q={stock:?}", world.tick);
}

fn native(drill: &Drill, dimension: Dimension) -> Hydrology {
    let saved = fixture_store(&drill.config)
        .unwrap()
        .read_checkpoint()
        .unwrap();
    let image = if dimension == Dimension::Overworld {
        &drill.manifest
    } else {
        &drill.manifest.dimensions[&dimension]
    };
    image
        .hydro
        .load(dimension, saved.tick, &saved.globals)
        .unwrap()
}

#[test]
fn kelp_native_wal_checkpoint_and_support_loss_preserve_exact_water_and_meal_debit() {
    let directory = tempfile::tempdir().unwrap();
    let mut config = CoreConfig::new(directory.path().to_owned(), 42);
    config.simulation_distance = 0;
    config.view_distance = 0;
    let mut drill = Drill::open(config);
    drill.join();
    drill.hydrate();
    drill.state.tick_control.set_frozen(true);
    let actor = drill.state.connections.entity_of(ConnectionId(1)).unwrap();
    let meal = crate::crafter::tests::stack(&drill.state, "bone_meal", 3);
    drill.state.players.get_mut(&actor).unwrap().inventory.slots[0] = meal;
    let cases = [
        (POS, 6_000),
        (
            BlockPos {
                x: POS.x + 1,
                ..POS
            },
            47_999,
        ),
    ];
    let head = |base: BlockPos| BlockPos {
        y: base.y + 1,
        ..base
    };
    let floor = |base: BlockPos| BlockPos {
        y: base.y - 1,
        ..base
    };
    let tip = crate::farming_tests::block(&drill.state, "kelp", &[("age", "0")]);
    let grown = crate::farming_tests::block(&drill.state, "kelp", &[("age", "1")]);
    let stone = drill.state.registry.states.stone;
    for (base, q) in cases {
        drill.state.write_block(floor(base), stone);
        drill.state.write_block(base, tip);
        let mut writes = Vec::new();
        hydro::write(&mut drill.state, head(base), Fluid::Water, q, &mut writes);
        drill.state.merge_block_writes.extend(writes);
    }
    drill.run(&[]).unwrap();
    generated(&mut drill);
    drill.checkpoint();
    for (base, q) in cases {
        assert_eq!(hydro::free(&drill.state, head(base), Fluid::Water), Some(q));
        drill
            .run(&[PlayerInput::UseItemOn {
                connection: ConnectionId(1),
                position: base,
                hand: Hand::Main,
                face: 1,
                cursor: [0.5; 3],
                sequence: base.x,
            }])
            .unwrap();
        assert_eq!(
            drill.state.world.block_at(base.x, base.y + 1, base.z),
            Some(grown)
        );
    }
    generated(&mut drill);
    drill.writer.as_mut().unwrap().flush().unwrap();
    let before = native(&drill, Dimension::Overworld);
    assert_eq!(before.cells.get(head(POS)), None);
    assert_eq!(before.cells.get(head(cases[1].0)).unwrap().q, 47_999);
    for pass in ["WAL", "checkpoint"] {
        drill = drill.crash();
        drill.state.tick_control.set_frozen(true);
        assert_eq!(drill.state.offline_players[&PLAYER].inventory[0].count, 1);
        for (base, q) in cases {
            let pos = head(base);
            assert_eq!(drill.state.world.block_at(pos.x, pos.y, pos.z), Some(grown));
            assert_eq!(hydro::free(&drill.state, pos, Fluid::Water), None);
            assert_eq!(hydro::carried_water(&drill.state, pos, grown), Some(q));
            eprintln!("{pass}: closed {pos:?} q={q}");
        }
        if pass == "WAL" {
            drill.checkpoint();
            let saved = native(&drill, Dimension::Overworld);
            assert_eq!(saved.cells.get(head(POS)).unwrap().q, 6_000);
        }
    }
    drill.join();
    Arc::make_mut(&mut drill.state.registry).loot = crate::tick_tests::full_registry().loot;
    let air = drill.state.registry.states.air;
    for (base, _) in cases {
        drill.state.write_block(floor(base), air);
    }
    drill.run(&[]).unwrap();
    generated(&mut drill);
    drill.writer.as_mut().unwrap().flush().unwrap();
    for pass in ["released", "tail", "fold"] {
        let kelp = crate::crafter::tests::stack(&drill.state, "kelp", 1);
        let items = &drill.state.entities;
        let total: i32 = items
            .slots()
            .filter_map(|slot| items.row(slot).item.as_ref())
            .filter(|item| item.item_id == kelp.item_id)
            .map(|item| item.count)
            .sum();
        assert_eq!(total, 4, "{pass}: one drop per segment");
        for (base, q) in cases {
            assert_eq!(hydro::free(&drill.state, base, Fluid::Water), Some(48_000));
            assert_eq!(hydro::free(&drill.state, head(base), Fluid::Water), Some(q));
            eprintln!("{pass}: free {:?} q={q}", head(base));
        }
        assert_eq!(drill.state.world.hydro.cells.get(head(POS)), None);
        if pass == "fold" {
            break;
        }
        if pass == "tail" {
            drill.checkpoint();
        }
        drill = drill.crash();
    }
}

#[test]
fn kelp_stock_cannot_borrow_an_untimed_block_from_a_later_tick() {
    let directory = tempfile::tempdir().unwrap();
    let mut config = CoreConfig::new(directory.path().to_owned(), 42);
    config.simulation_distance = 0;
    config.view_distance = 0;
    let mut drill = Drill::open(config.clone());
    drill.join();
    drill.hydrate();
    drill.state.tick_control.set_frozen(true);
    let stone = drill.state.registry.states.stone;
    drill.state.write_block(POS, stone);
    drill.run(&[]).unwrap();
    generated(&mut drill);
    drill.checkpoint();
    // A two-tick frame with no second marker cannot distinguish the first
    // tick's owner from a later kelp placement over checkpointed stone.
    let lo = drill.manifest.tick + 1;
    let mut stock = native(&drill, Dimension::Overworld);
    assert_eq!(stock.cells.get(POS), None);
    assert_eq!(drill.state.world.block_at(POS.x, POS.y, POS.z), Some(stone));
    let mut prior = stock.atmosphere;
    stock.cells.put(
        POS,
        Some(hydro::Remainder {
            kind: Fluid::Water,
            q: hydro::LAYER,
        }),
    );
    let mut entries = Vec::new();
    stock.journal(lo, &mut prior, &mut entries).unwrap();
    assert!(matches!(entries.as_slice(), [JournalEntry::Hydro { .. }]));
    let tip = crate::farming_tests::block(&drill.state, "kelp", &[("age", "0")]);
    entries.push(JournalEntry::Block {
        pos: [POS.x, POS.y, POS.z],
        state: tip,
    });
    let writer = drill.writer.as_mut().unwrap();
    writer.append(lo, lo + 1, &entries).unwrap();
    writer.flush().unwrap();
    drop(drill);
    let error = crate::native_checkpoint::recover_offline(&config)
        .err()
        .expect("an untimed kelp block cannot prove earlier ownership");
    assert!(error.to_string().contains("unowned layer"), "{error}");
}

#[test]
fn idle_hydro_clocks_follow_game_time_across_clear_rain_hold_and_reopen() {
    use crate::commands::Weather;
    let directory = tempfile::tempdir().unwrap();
    let config = CoreConfig::new(directory.path().to_owned(), 42);
    let mut drill = Drill::open(config.clone());
    drill.run(&[]).unwrap();
    drill.checkpoint();
    let clocks = |s: &TickState| {
        [
            s.world.hydro.atmosphere,
            s.other_dimensions[&Dimension::Nether]
                .world
                .hydro
                .atmosphere,
            s.other_dimensions[&Dimension::End].world.hydro.atmosphere,
        ]
    };
    let start = clocks(&drill.state);
    for (weather, frozen, ticks) in [
        (Weather::Clear, false, 4),
        (Weather::Rain, false, 2),
        (Weather::Clear, false, 1),
        (Weather::Clear, true, 3),
        (Weather::Clear, false, 4),
    ] {
        crate::weather::set_command(&mut drill.state, weather, Some(500));
        drill.state.tick_control.set_frozen(frozen);
        for _ in 0..ticks {
            drill.run(&[]).unwrap();
        }
    }
    let expected = clocks(&drill.state);
    for index in 0..3 {
        assert_eq!(expected[index].step - start[index].step, 11);
        assert_eq!(
            expected[index].clear_steps - start[index].clear_steps,
            if index == 0 { 9 } else { 0 }
        );
    }
    drill.writer.as_mut().unwrap().flush().unwrap();
    drop(drill);
    let mut reopened = Drill::open(config.clone());
    assert_eq!(clocks(&reopened.state), expected);
    reopened.checkpoint();
    drop(reopened);
    assert_eq!(clocks(&Drill::open(config).state), expected);
}

#[test]
fn hydro_native_wal_only_checkpoint_tail_clear_and_repeat() {
    let directory = tempfile::tempdir().unwrap();
    let mut config = CoreConfig::new(directory.path().to_owned(), 42);
    config.simulation_distance = 0;
    config.view_distance = 0;
    let mut drill = Drill::open(config.clone());
    drill.join();
    drill.state.tick_control.set_frozen(true);
    let actor = drill.state.connections.entity_of(ConnectionId(1)).unwrap();
    let bucket = crate::crafter::tests::stack(&drill.state, "bucket", 1);
    drill.state.players.get_mut(&actor).unwrap().inventory.slots[0] = bucket.clone();
    let stock = [59, 5_999, 6_001, 47_999];
    let ground = BlockPos { y: 199, ..pos(16) };
    for (x, q) in X.into_iter().zip(stock) {
        register(&mut drill.state, x);
        let stone = drill.state.registry.states.stone;
        for (dx, dy, dz) in [(0, -1, 0), (0, 0, -1), (0, 0, 1), (1, 0, 0), (-1, 0, 0)] {
            if !X.contains(&(x + dx)) || dx == 0 {
                let cell = BlockPos {
                    x: x + dx,
                    y: 200 + dy,
                    z: 4 + dz,
                };
                let id = if cell == ground {
                    drill.state.registry.states.dirt
                } else {
                    stone
                };
                drill.state.write_block(cell, id);
            }
        }
        pour(&mut drill.state, x, Fluid::Water, q);
    }
    for (dimension, kind, q) in [
        (Dimension::Nether, Fluid::Lava, 12_001),
        (Dimension::End, Fluid::Water, 17),
    ] {
        let child = drill.state.other_dimensions.get_mut(&dimension).unwrap();
        register(child, -1);
        pour(child, -1, kind, q);
    }
    let roof = BlockPos { y: 202, ..pos(-1) };
    let water = &mut drill.state.world.hydro;
    water.soil.put(ground, Some(513));
    water.atmosphere.step = 1;
    water.atmosphere.clear_steps = 1;
    water.evaporate(12_000);
    water.atmosphere.cloud_q = 80_000;
    water.atmosphere.rain_prefix = 3;
    water.atmosphere.cursor = 1;
    water.atmosphere.rate = 35;
    water.atmosphere.fraction = 431;
    water.atmosphere.owed_q = 3 * 256 * water.catchments.rows.len() as u64 + 1 - 2;
    let column = Column {
        anchor: 2,
        runoff_q: 24_001,
        y: 200,
    };
    water.columns.put([-1, 4], Some(column));
    water.held.put(roof, Some(72_003));
    let expected = water.atmosphere;
    let batch = drill.capture_tick(&[]);
    assert_eq!(
        drill.state.world.block_at(ground.x, ground.y, ground.z),
        Some(drill.state.registry.states.dirt)
    );
    assert_eq!(drill.state.world.hydro.soil.get(ground), Some(513));
    assert!(batch.entries.iter().any(|e| matches!(
        e,
        JournalEntry::Block {
            pos: [15, 200, 4],
            ..
        }
    )));
    assert!(
        batch
            .entries
            .iter()
            .any(|e| matches!(e, JournalEntry::Player { inventory, .. } if inventory[0] == bucket))
    );
    assert!(
        batch
            .entries
            .iter()
            .any(|e| matches!(e, JournalEntry::Hydro { .. }))
    );
    generated(&mut drill);
    drill.append(&batch).unwrap();
    drill.writer.as_mut().unwrap().flush().unwrap();
    assert_eq!(drill.manifest.tick, 0);
    assert!(native(&drill, Dimension::Overworld).cells.rows.is_empty());
    drop(drill);
    assert!(!store_open(&config));

    let mut drill = Drill::open(config.clone());
    assert_eq!(drill.state.offline_players[&PLAYER].inventory[0], bucket);
    assert_eq!(drill.state.world.hydro.atmosphere, expected);
    assert_eq!(drill.state.world.hydro.columns.get([-1, 4]), Some(column));
    assert_eq!(
        drill.state.world.hydro.vapour.get(expected.step + 1200),
        Some(12_000)
    );
    assert_eq!(drill.state.world.hydro.soil.get(ground), Some(513));
    assert_eq!(drill.state.world.hydro.held.get(roof), Some(72_003));
    assert_eq!(
        drill.state.other_dimensions[&Dimension::End]
            .world
            .hydro
            .cells
            .get(pos(-1))
            .unwrap()
            .q,
        17
    );
    let nether = drill
        .state
        .other_dimensions
        .get_mut(&Dimension::Nether)
        .unwrap();
    assert_eq!(hydro::free(nether, pos(-1), Fluid::Lava), Some(12_001));
    check(&mut drill.state, stock);
    drill.state.tick_control.set_frozen(true);
    drill.checkpoint();
    let frozen = native(&drill, Dimension::Overworld);
    assert_eq!(frozen.atmosphere, expected);
    assert_eq!(frozen.cells.get(pos(0)).unwrap().q, 5_999);
    assert_eq!(frozen.columns.get([-1, 4]), Some(column));
    assert_eq!(frozen.soil.get(ground), Some(513));
    assert_eq!(frozen.held.get(roof), Some(72_003));
    assert_eq!(frozen.vapour.get(expected.step + 1200), Some(12_000));
    let order: Vec<_> =
        crate::native_checkpoint::tests::read_fluids(&drill.config, Dimension::Overworld)
            .due
            .iter()
            .map(|t| (t.pos, t.priority, t.sequence))
            .collect();
    assert!(order.iter().any(|(p, _, _)| *p == [15, 200, 4]));
    drop(drill);
    assert!(!store_open(&config));

    let mut drill = Drill::open(config.clone());
    drill.state.tick_control.set_frozen(true);
    assert_eq!(
        drill
            .state
            .fluid_ticks
            .image()
            .due
            .iter()
            .map(|t| (t.pos, t.priority, t.sequence))
            .collect::<Vec<_>>(),
        order
    );
    assert!(!drill.state.world.has_chunk(-1, 0));
    assert_eq!(drill.state.world.hydro.cells.get(pos(-1)).unwrap().q, 59);
    ensure(&mut drill.state, 0);
    pour(&mut drill.state, 0, Fluid::Water, 777);
    let batch = drill.capture_tick(&[]);
    generated(&mut drill);
    drill.append(&batch).unwrap();
    let (job, ack, reply) = drill.capture_checkpoint();
    let cut = job.tick;
    ensure(&mut drill.state, 0);
    pour(&mut drill.state, 0, Fluid::Water, 23);
    pour(&mut drill.state, 0, Fluid::Water, 9);
    pour(&mut drill.state, 15, Fluid::Water, 6_000);
    let water = &mut drill.state.world.hydro;
    water.soil.put(ground, None);
    water.columns.put([-1, 4], None);
    water.held.put(roof, None);
    water.vapour.put(expected.step + 1200, None);
    water.atmosphere.owed_q += 2;
    let tail = drill.capture_tick(&[]);
    assert!(!tail.entries.iter().any(|e| matches!(
        e,
        JournalEntry::Block {
            pos: [0 | 15, 200, 4],
            ..
        }
    )));
    generated(&mut drill);
    let (tx, rx) = mpsc::channel();
    drill.dispatch_checkpoint(job, None, Some((tail, tx)));
    assert_eq!(rx.recv().unwrap(), cut + 1);
    assert!(reply.recv().unwrap());
    acknowledge_checkpoint(&mut drill.state, ack.recv().unwrap());
    assert_eq!(drill.manifest.tick, cut);
    let old = native(&drill, Dimension::Overworld);
    assert_eq!(old.cells.get(pos(0)).unwrap().q, 777);
    assert_eq!(old.cells.get(pos(15)).unwrap().q, 6_001);
    assert_eq!(old.soil.get(ground), Some(513));
    assert_eq!(old.held.get(roof), Some(72_003));
    drop(drill);
    assert!(!store_open(&config));

    for pass in 0..3 {
        assert!(!store_open(&config));
        let mut drill = Drill::open(config.clone());
        assert_eq!(drill.state.tick, cut + 1);
        assert_eq!(drill.manifest.tick, if pass == 2 { cut + 1 } else { cut });
        let water = &drill.state.world.hydro;
        assert_eq!(water.atmosphere.owed_q, expected.owed_q + 2);
        assert_eq!(water.cells.get(pos(15)), None);
        assert_eq!(water.soil.get(ground), None);
        assert_eq!(water.held.get(roof), None);
        assert_eq!(water.columns.get([-1, 4]), None);
        assert_eq!(water.vapour.get(expected.step + 1200), None);
        assert_eq!(water.cells.get(pos(-1)).unwrap().q, 59);
        assert_eq!(water.cells.get(pos(16)).unwrap().q, 47_999);
        if pass == 1 {
            // The unchanged cold pages and the WAL-only deletions must reach
            // native even without a new block write or admission in this run.
            drill.checkpoint();
        }
        check(&mut drill.state, [59, 9, 6_000, 47_999]);
    }
}

#[test]
fn hydro_aggregate_anchor_keeps_cold_debt_across_checkpoint_tail_and_fold() {
    let directory = tempfile::tempdir().unwrap();
    let config = CoreConfig::new(directory.path().to_owned(), 42);
    let mut drill = Drill::open(config.clone());
    drill.state.tick_control.set_frozen(true);
    let water = &mut drill.state.world.hydro;
    let paid = [-2, 1];
    let cold = [-1, 1];
    water.catchments.put(
        paid,
        Some(Catchment {
            first: 0,
            anchor: 2,
        }),
    );
    water.catchments.put(
        cold,
        Some(Catchment {
            first: 256,
            anchor: 1,
        }),
    );
    water.atmosphere.rain_prefix = 3;
    water.atmosphere.cursor = 1;
    water.atmosphere.cloud_q = 512;
    let address = |i: i32| BlockPos {
        x: -32 + i % 16,
        y: 68,
        z: 16 + i / 16,
    };
    // The first column has been paid through prefix+1. The last is
    // outstanding; the second catchment still owns 2q per address.
    for i in 0..255 {
        let p = address(i);
        let anchor = if i == 0 { 4 } else { 3 };
        water.columns.put(
            [p.x, p.z],
            Some(Column {
                anchor,
                runoff_q: 0,
                y: p.y,
            }),
        );
        water.soil.put(p, Some((anchor - 2) as u16));
    }
    water.atmosphere.owed_q = 1 + 2 * 256;
    drill.run(&[]).unwrap();
    drill.checkpoint();
    let checkpoint_tick = drill.manifest.tick;
    let saved = native(&drill, Dimension::Overworld);
    assert_eq!(saved.atmosphere.owed_q, 513);
    assert_eq!(saved.columns.rows.len(), 255);

    // One tick pays the last address and compacts all equal anchors. A new
    // cloud payment then buys a full round over both catchments in that tick.
    let water = &mut drill.state.world.hydro;
    water.soil.put(address(255), Some(1));
    water.catchments.put(
        paid,
        Some(Catchment {
            first: 0,
            anchor: 3,
        }),
    );
    for i in 1..255 {
        let p = address(i);
        water.columns.put([p.x, p.z], None);
    }
    water.atmosphere.rain_prefix += 1;
    water.atmosphere.cloud_q -= 512;
    water.atmosphere.owed_q += 512 - 1;
    drill.run(&[]).unwrap();
    drill.writer.as_mut().unwrap().flush().unwrap();
    drop(drill);

    for folded in [false, true] {
        assert!(!store_open(&config));
        let mut drill = Drill::open(config.clone());
        assert_eq!(drill.manifest.tick, checkpoint_tick + u64::from(folded));
        let water = &drill.state.world.hydro;
        assert_eq!(
            water.catchments.get(paid),
            Some(Catchment {
                first: 0,
                anchor: 3
            })
        );
        assert_eq!(
            water.catchments.get(cold),
            Some(Catchment {
                first: 256,
                anchor: 1
            })
        );
        assert_eq!(water.columns.rows.len(), 1);
        assert_eq!(water.columns.get([-32, 16]).unwrap().anchor, 4);
        assert_eq!(water.soil.get(address(255)), Some(1));
        assert_eq!(water.atmosphere.owed_q, 256 + 768);
        assert_eq!(water.atmosphere.cloud_q, 0);
        assert_eq!(
            water
                .soil
                .rows
                .values()
                .copied()
                .map(u64::from)
                .sum::<u64>(),
            257
        );
        assert!(!drill.state.world.has_chunk(cold[0], cold[1]));
        eprintln!("folded={folded} anchors=3,1 paid_soil_q=257 outstanding_q=1024");
        if !folded {
            drill.checkpoint();
        }
    }
}

#[test]
fn hydro_two_batches_cannot_retire_and_swap_registered_ordinals() {
    let directory = tempfile::tempdir().unwrap();
    let config = CoreConfig::new(directory.path().to_owned(), 42);
    let mut drill = Drill::open(config.clone());
    drill.state.tick_control.set_frozen(true);
    let k = [-1, 0];
    let j = [0, 0];
    let a = Catchment {
        first: 0,
        anchor: 0,
    };
    let b = Catchment {
        first: 256,
        anchor: 0,
    };
    drill.state.world.hydro.catchments.put(k, Some(a));
    drill.state.world.hydro.catchments.put(j, Some(b));
    drill.run(&[]).unwrap();
    drill.checkpoint();
    let cut = drill.manifest.tick;
    let identity = drill_identity(&config, &drill.state);
    drill.state.world.hydro.atmosphere.cloud_q = 1;
    drill.run(&[]).unwrap();
    drill.state.world.hydro.catchments.put(k, Some(b));
    drill.state.world.hydro.catchments.put(j, Some(a));
    drill.run(&[]).unwrap();
    drill.writer.as_mut().unwrap().flush().unwrap();
    drop(drill);
    assert!(!store_open(&config));

    let journal = directory.path().join("journal");
    let batches = crate::journal::read_complete_batches_after(&journal, cut, identity).unwrap();
    let [(tick, hi, first), (next, end, _)] = batches.as_slice() else {
        panic!("expected exactly two published batches");
    };
    assert_eq!(
        (*tick, *hi, *next, *end),
        (cut + 1, cut + 1, cut + 2, cut + 2)
    );
    let refuse = || {
        crate::native_checkpoint::recover_offline(&config)
            .err()
            .expect("must reject ordinal reassignment")
            .to_string()
    };
    assert!(refuse().contains("reassigned"));

    // Retire both keys in the first frame without disturbing the second.
    // Before the fix there was no longer an old ordinal to compare against.
    let mut payload = Vec::new();
    for entry in first {
        let mut wire = serde_json::to_value(entry).unwrap();
        if let JournalEntry::Hydro { .. } = entry {
            wire["Hydro"]["delta"]["rows"] = serde_json::json!([
                {"Catchment": [k, null]}, {"Catchment": [j, null]}
            ]);
        }
        serde_json::to_writer(&mut payload, &wire).unwrap();
        payload.push(b'\n');
    }
    let path = journal.join(format!("batch-{tick:020}-{hi:020}.bin"));
    let frame = crate::journal::frame_batch(*tick, *hi, &payload, identity).unwrap();
    std::fs::write(&path, &frame).unwrap();
    let error = refuse();
    assert!(error.contains(&path.display().to_string()), "{error}");
    assert!(
        error.contains("kind Hydro") && error.contains("Catchment"),
        "{error}"
    );
}

#[test]
fn hydro_removed_last_page_survives_wal_fold_and_native_prune() {
    let directory = tempfile::tempdir().unwrap();
    let config = CoreConfig::new(directory.path().to_owned(), 42);
    let mut drill = Drill::open(config.clone());
    drill.state.tick_control.set_frozen(true);
    let end = drill
        .state
        .other_dimensions
        .get_mut(&Dimension::End)
        .unwrap();
    end.world.hydro.evaporate(16_000);
    drill.run(&[]).unwrap();
    drill.checkpoint();
    let saved = native(&drill, Dimension::End);
    assert_eq!(saved.vapour.get(1200), Some(16_000));
    let end = drill
        .state
        .other_dimensions
        .get_mut(&Dimension::End)
        .unwrap();
    end.world.hydro.vapour.put(1200, None);
    end.world.hydro.atmosphere.cloud_q = 16_000;
    drill.run(&[]).unwrap();
    drill.writer.as_mut().unwrap().flush().unwrap();
    drop(drill);
    assert!(!store_open(&config));
    {
        let world = crate::native_checkpoint::recover_offline(&config).unwrap();
        let image = crate::native_checkpoint::encode_checkpoint(&world).unwrap();
        assert!(
            !image
                .globals
                .keys()
                .any(|k| k.starts_with("hydro/minecraft:the_end/"))
        );
        let root: CheckpointManifest =
            serde_json::from_slice(&image.globals["checkpoint"].payload).unwrap();
        let child = &root.dimensions[&Dimension::End];
        let dry = child
            .hydro
            .load(Dimension::End, image.tick, &image.globals)
            .unwrap();
        assert_eq!(dry.atmosphere.cloud_q, 16_000);
        assert!(dry.vapour.rows.is_empty());
    }
    let mut drill = Drill::open(config.clone());
    drill.checkpoint();
    let pages = fixture_store(&config)
        .unwrap()
        .read_checkpoint()
        .unwrap()
        .globals;
    assert!(
        !pages
            .keys()
            .any(|k| k.starts_with("hydro/minecraft:the_end/"))
    );
    drop(drill);
    assert!(!store_open(&config));
    let drill = Drill::open(config);
    let end = &drill.state.other_dimensions[&Dimension::End].world.hydro;
    assert!(end.vapour.rows.is_empty());
    assert_eq!(end.atmosphere.cloud_q, 16_000);
}

#[test]
fn hydro_console_epoch_names_the_native_store_across_checkpoint_and_reopen() {
    use crate::command_console::{CONNECTION, ConsoleCommand};
    let dir = tempfile::tempdir().unwrap();
    let mut config = CoreConfig::new(dir.path().to_owned(), 42);
    config.simulation_distance = 0;
    config.view_distance = 0;
    fn read(drill: &mut Drill) -> uuid::Uuid {
        drill.state.tick_control.set_frozen(true);
        let (cmd, _done) = ConsoleCommand::new("hydro".to_owned());
        let (batch, replies) = drill.capture_with_changes(&[PlayerInput::ConsoleCommand(cmd)]);
        drill.append(&batch).unwrap();
        let message = replies
            .iter()
            .filter(|(id, _)| *id == CONNECTION)
            .flat_map(|(_, rows)| rows)
            .find_map(|change| match change {
                PlayerChange::Chat { message } => Some(message),
                _ => None,
            })
            .expect("console reply");
        let snapshot: serde_json::Value = serde_json::from_str(message).unwrap();
        let epoch = uuid::Uuid::from_bytes(fixture_store(&drill.config).unwrap().store_uuid());
        assert!(!epoch.is_nil());
        assert_eq!(snapshot["epoch"], epoch.to_string());
        epoch
    }
    let mut drill = Drill::open(config.clone());
    let epoch = read(&mut drill);
    drill.checkpoint();
    let cut = drill.manifest.tick;
    assert_eq!(read(&mut drill), epoch);
    drill.writer.as_mut().unwrap().flush().unwrap();
    drop(drill);
    assert!(!store_open(&config));
    let mut reopened = Drill::open(config.clone());
    assert_eq!(reopened.manifest.tick, cut);
    assert_eq!(reopened.state.tick, cut + 1);
    assert_eq!(read(&mut reopened), epoch);
    let other = tempfile::tempdir().unwrap();
    let mut fresh = Drill::open(CoreConfig::new(other.path().to_owned(), 42));
    assert_ne!(read(&mut fresh), epoch);
}
