use super::*;
use crate::boundary::{BlockPos, ChunkPos};
use crate::settlements::allocator::{self, tests::block};
use crate::settlements::construction::carry_release_tests::{accounted, item};
use crate::settlements::forestry::{self, tests::grown_world};

fn watch_site(state: &mut TickState) {
    state
        .tickets
        .insert("forest-house".into(), (ChunkPos { x: 0, z: 0 }, 1));
    state.refresh_active_chunks(state.tick);
}

#[test]
fn builder_returns_to_the_paid_forest_house_after_reopen_and_sleeps_in_it() {
    let dir = tempfile::tempdir().unwrap();
    let config = CoreConfig::new(dir.path().to_path_buf(), 42);
    let (mut state, id, builder) = fixture();
    open_plan(&mut state);
    let site = site_tests::ranking_lot(&state, id, "house");
    let town = state.settlements.get(id).unwrap();
    let ([x, y, z], _) =
        layout::Network::for_construction(&state, town).frontage()[site.front as usize];
    let road = [x, y + 1, z];
    let lot = [site.lot.origin[0] + 2, 201, site.lot.origin[2] + 2];
    assert!(!site.within(x, z) && site.within(lot[0], lot[2]));
    grown_world(&mut state, vec![road, lot], "birch");
    state.world = crate::world::ChunkWorld::new_native(
        42,
        crate::native_checkpoint::tests::fixture_store(&config).unwrap(),
        0,
        state.world.generator(),
        &state.registry,
        mc_world::BlockStateId(state.registry.states.air),
        [8, 201, 8],
        mc_world::OVERWORLD_GEOMETRY,
    );
    state
        .world
        .ensure_blocking(&rustc_hash::FxHashMap::from_iter(
            (-1..=1).flat_map(|x| (-1..=1).map(move |z| (ChunkPos { x, z }, 0))),
        ));
    watch_site(&mut state);
    // Inside the 64-block sweep of the very same road column, but above
    // the village's property sphere. An unproven beam is not a ninth log.
    let beam = [x, 250, z];
    let log = block(&state, "minecraft:birch_log", &[]);
    state.world.set_block(x, beam[1], z, log);
    state.world.fold_overlay();
    let town = state.settlements.get(id).unwrap();
    assert!(!town.contains(beam) && beam[1] <= y + 64);
    assert!(
        !forestry::Clearance::default()
            .within(town)
            .clearable(&state, beam, None)
    );
    let intact = |s: &TickState| assert_eq!(s.world.block_at(x, beam[1], z), Some(log));
    let mut trunks: Vec<_> = [road, lot]
        .into_iter()
        .flat_map(|[x, y, z]| (y..y + 4).map(move |y| [x, y, z]))
        .collect();
    for &[x, y, z] in &trunks {
        assert_eq!(state.world.block_at(x, y, z), Some(log));
        assert!(forestry::clearable(&state, [x, y, z], false));
    }
    let birch = item(&state, "minecraft:birch_log");
    let logs = |s: &TickState| {
        s.block_entities[&(1, 201, 1)]
            .slots
            .iter()
            .filter(|stack| stack.item_id == birch)
            .map(|stack| stack.count)
            .sum::<i32>()
    };
    let bill: BTreeMap<_, _> = fund(&mut state, "house", 1)
        .into_iter()
        .map(|(item, count)| (item, i64::from(count)))
        .collect();
    let stock = state.block_entities[&(1, 201, 1)].slots.clone();
    assert_eq!(logs(&state), 0);
    state
        .world
        .mark_block_entity_dirty(BlockPos { x: 1, y: 201, z: 1 });
    let uuid = state.entities.row(builder).uuid;
    request_build(&mut state, id, "house").unwrap();
    let seq = head_order(state.settlements.get(id).unwrap()).unwrap().seq;
    eprintln!(
        "ORDER seq={seq} builder={uuid} lot={lot:?} road={road:?} beam={beam:?} bill={bill:?}"
    );

    // One owner order; no planner calls, guided stands or clock jumps.
    let handle = loop {
        assert!(
            state.tick < 24_000,
            "admission: {:?}",
            project_status(&state, id)
        );
        crate::tick::run_tick(&mut state, &[]);
        let town = state.settlements.get(id).unwrap();
        if let Some(p) = town.projects.iter().find(|p| p.order_seq == Some(seq)) {
            assert_eq!((p.origin, p.rotation), (site.lot.origin, site.lot.rotation));
            assert_eq!(p.blueprint, "house");
            assert_eq!(state.block_entities[&(1, 201, 1)].slots, stock);
            assert!(executor::clearing(&state, id, &p.structure));
            eprintln!(
                "ADMIT tick={} seq={seq} handle={} origin={:?}",
                state.tick, p.structure, p.origin
            );
            break p.structure.clone();
        }
    };
    let mut cut = 0;
    let first = loop {
        assert!(
            state.tick < 24_000,
            "cuts={cut} {:?} feet={:?}",
            project_status(&state, id),
            state.entities.pos(builder)
        );
        let feet = state.entities.pos(builder);
        let (out, _, _) = crate::tick::run_tick(&mut state, &[]);
        crate::core::journal_entries_for_tick(&mut state, &out).unwrap();
        intact(&state);
        let project = project_for_structure(state.settlements.get(id).unwrap(), &handle).unwrap();
        trunks.retain(|&[x, y, z]| {
            if state.world.block_at(x, y, z) == Some(log) {
                return true;
            }
            assert_eq!(project.builder.unwrap().0, uuid);
            assert_eq!(
                state.world.block_at(x, y, z),
                Some(state.registry.states.air)
            );
            assert!(out.changes.blocks.iter().any(
                |c| c.position == BlockPos { x, y, z } && c.state == state.registry.states.air
            ));
            let dx = feet[0] - f64::from(x) - 0.5;
            let dz = feet[2] - f64::from(z) - 0.5;
            assert!(dx * dx + dz * dz <= 16.0, "remote cut from {feet:?}");
            cut += 1;
            eprintln!(
                "FELL tick={} xyz={x},{y},{z} feet={feet:?} bank={}",
                state.tick,
                logs(&state)
            );
            false
        });
        assert_eq!(logs(&state), cut);
        if !out.changes.blocks.is_empty() {
            let work = snapshot(&state, id, &handle);
            if !work.consumed.is_empty() {
                assert_eq!(cut, 8);
                assert!(
                    state
                        .entities
                        .row(builder)
                        .villager
                        .as_ref()
                        .unwrap()
                        .inventory
                        .iter()
                        .flatten()
                        .any(|s| !s.is_empty())
                );
                break work;
            }
        }
    };
    // The first paid placement is in the checkpoint. The next must survive
    // solely through the journal, along with the builder's remaining cargo.
    checkpoint(&mut state, &config);
    let saved = state.tick;
    let mut writer = JournalWriter::open_test(dir.path(), 1).unwrap();
    let paid = loop {
        assert!(
            state.tick < saved + 24_000,
            "{:?}",
            project_status(&state, id)
        );
        let from = state.tick + 1;
        let (out, _, _) = crate::tick::run_tick(&mut state, &[]);
        let entries = crate::core::journal_entries_for_tick(&mut state, &out).unwrap();
        writer.append(from, out.tick, &entries).unwrap();
        let current = snapshot(&state, id, &handle);
        if current.consumed != first.consumed {
            assert!(current.watermark > first.watermark);
            break current;
        }
    };
    writer.flush().unwrap();
    drop(writer);
    let image = construction_image(&state, id);
    let clock = (state.tick, state.day_time);
    drop(state);
    let mut state = reopen(dir.path()).unwrap();
    assert_eq!((state.tick, state.day_time), clock);
    assert_eq!(construction_image(&state, id), image);
    assert_eq!(snapshot(&state, id, &handle), paid);
    assert_eq!(logs(&state), 8);
    intact(&state);
    let builder = state.entities.slot_of_uuid(uuid).unwrap();
    watch_site(&mut state);
    eprintln!(
        "REOPEN handle={handle} checkpoint={saved} wal={} work={}->{} paid={:?} logs=8",
        state.tick, first.watermark, paid.watermark, paid.consumed
    );

    let deadline = state.tick + 24_000;
    while project_for_structure(state.settlements.get(id).unwrap(), &handle).is_some() {
        assert!(state.tick < deadline, "{:?}", project_status(&state, id));
        crate::tick::run_tick(&mut state, &[]);
        intact(&state);
    }
    let receipt = snapshot(&state, id, &handle);
    assert_eq!(receipt.state, ScriptStructureState::Committed);
    assert!(receipt.remaining.is_empty() && receipt.watermark > paid.watermark);
    let spent: BTreeMap<_, _> = receipt
        .consumed
        .iter()
        .map(|m| (item(&state, &m.resource), m.quantity as i64))
        .collect();
    assert_eq!(spent, bill);
    let credits: BTreeMap<u32, i64> = serde_json::from_value(
        state
            .plugins
            .get_domain(OWNER, &record_key(&handle))
            .unwrap()["cut_credits"]
            .clone(),
    )
    .unwrap();
    assert_eq!(credits[&birch], 8);
    let mut expected = bill;
    for (&kind, &count) in &credits {
        *expected.entry(kind).or_default() += count;
    }
    assert_eq!(accounted(&state, id, &handle), expected);
    assert_eq!(logs(&state), 8);
    let town = state.settlements.get(id).unwrap();
    let house = town
        .buildings
        .values()
        .find(|b| b.kind == BuildingKind::House)
        .unwrap();
    let (_, origin, turn) = placement(&state, id, house).unwrap();
    assert_eq!((origin, turn), (site.lot.origin, site.lot.rotation));
    assert_eq!(house.level, 1);
    let street = layout::Network::walk(&state, town)
        .access_column(house)
        .unwrap();
    assert_eq!(street, [road[0], road[1] - 1, road[2]]);
    let bounds = house.bounds;
    eprintln!(
        "COMMIT tick={} handle={handle} house={} street={street:?} spent={spent:?} credits={credits:?}",
        state.tick, house.id.0
    );
    let night = state.tick + 24_000;
    loop {
        assert!(
            state.tick < night,
            "builder {uuid} never slept in the paid house"
        );
        crate::tick::run_tick(&mut state, &[]);
        intact(&state);
        let row = state.entities.row(builder);
        let resident = row.villager.as_ref().unwrap();
        if resident.sleeping {
            let head = resident.home.unwrap();
            let foot = allocator::bed_pair(&state.world, &state.registry, head).unwrap();
            assert_eq!(row.uuid, uuid);
            assert_eq!(resident.settlement, Some(id));
            assert!(
                resident.last_slept.is_some()
                    && allocator::roofed(&state.world, &state.registry, head)
            );
            for pos in [head, foot] {
                assert!(
                    [pos.x, pos.y, pos.z]
                        .into_iter()
                        .enumerate()
                        .all(|(i, c)| (bounds.min[i]..=bounds.max[i]).contains(&c))
                );
            }
            eprintln!(
                "SLEEP tick={} resident={uuid} head={head:?} foot={foot:?} beam={beam:?}",
                state.tick
            );
            break;
        }
    }
}
