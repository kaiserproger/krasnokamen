//! Same joined, moving player and collection work, with and without cold mobs.
//! Admission and custody are assertions; elapsed times are diagnostic only.
use super::*;
use crate::bees::tests::item;
use crate::boundary::{ChunkPos, PlayerInput};
use crate::tick::run_tick;
use mc_domain::ConnectionId;

const CENTRE: ChunkPos = ChunkPos { x: 20, z: 0 };
const HALO: ChunkPos = ChunkPos { x: 22, z: 0 };
const CONN: ConnectionId = ConnectionId(1);

fn joined(registry: &Arc<crate::registry::CoreRegistry>) -> TickState {
    let world = crate::horde_bench::flat_world(registry);
    let mut state = TickState::new(registry.clone(), world, 1, 512);
    state.config_view_distance = 2;
    state.tick = 17;
    state.day_time = 6000;
    state
        .tickets
        .insert(crate::forceload::owner(CENTRE), (CENTRE, 0));
    run_tick(
        &mut state,
        &[PlayerInput::Join {
            connection: CONN,
            uuid: uuid::Uuid::from_u128(42),
            name: "observer".into(),
            permission_level: 4,
        }],
    );
    let player = state.connections.entity_of(CONN).unwrap();
    state
        .entities
        .set_pos(state.entities.slot_of(player).unwrap(), [8.5, 64.0, 8.5]);
    state.world.ensure_blocking(&state.desired_chunks());
    run_tick(
        &mut state,
        &[PlayerInput::ConfirmTeleport {
            connection: CONN,
            teleport_id: 1,
        }],
    );
    assert_eq!(state.players[&player].awaiting_teleport, None);
    assert_eq!(crate::forceload::forced_chunks(&state), [CENTRE]);
    assert!(state.world.is_active(20, 0));
    assert!(state.world.is_block_active(21, 0) && !state.world.is_active(21, 0));
    assert!(state.world.has_chunk(22, 0) && !state.world.is_block_active(22, 0));
    state
}

fn marked(state: &mut TickState, name: &str, pos: [f64; 3]) -> EntityId {
    let slot = mob(state, name, pos);
    let row = state.entities.row_mut(slot);
    Arc::make_mut(&mut row.appearance).custom_name = Some("census".into());
    if let Some(allay) = row.allay.as_mut() {
        allay.duplication_cooldown = 100;
    }
    state.entities.body(slot).id
}

fn drop_stack(state: &mut TickState, name: &str, count: i32, p: [f64; 3]) -> EntityId {
    let stack = item(state, name, count);
    let id = crate::tick::spawn_item_entity(state, p, stack);
    let slot = state.entities.slot_of(id).unwrap();
    state.entities.body_mut(slot).pickup_delay = 0;
    id
}

fn collectors(state: &mut TickState) -> [EntityId; 5] {
    let p = [13.5, 64.0, 13.5];
    let husk = marked(state, "husk", p);
    let slot = state.entities.slot_of(husk).unwrap();
    let row = state.entities.row_mut(slot);
    Arc::make_mut(&mut row.appearance).equipment = Default::default();
    row.loot.can_pick_up_loot = true;
    let armor = drop_stack(state, "iron_helmet", 2, p);
    let p = [2.5, 64.0, 2.5];
    let allay = marked(state, "allay", p);
    let held = item(state, "diamond", 1);
    let slot = state.entities.slot_of(allay).unwrap();
    state.entities.row_mut(slot).allay.as_mut().unwrap().held = held;
    crate::allay::appearance(state, slot);
    let ticketed = marked(state, "allay", [328.5, 64.0, 8.5]);
    let gems = drop_stack(state, "diamond", 7, p);
    [husk, armor, allay, ticketed, gems]
}

fn cooldown(state: &TickState, id: EntityId) -> u32 {
    let slot = state.entities.slot_of(id).unwrap();
    let allay = state.entities.row(slot).allay.as_ref().unwrap();
    allay.duplication_cooldown
}

#[test]
fn collection_keeps_one_spawn_scan_with_a_distant_inactive_population() {
    let registry = Arc::new(crate::registry::CoreRegistry::load(None).unwrap());
    let mut pair = [joined(&registry), joined(&registry)];
    let local = collectors(&mut pair[0]);
    assert_eq!(collectors(&mut pair[1]), local);
    let [husk, armor, allay, ticketed, gems] = local;
    // The two levels outside a forced centre are block-only and load-only.
    let mut cold = Vec::new();
    for i in 0..2048 {
        let p = [
            336.5 + (i % 32) as f64,
            64.0 + (i / 512) as f64 * 2.0,
            0.5 + ((i / 32) % 16) as f64,
        ];
        let name = if i % 127 == 0 { "allay" } else { "cow" };
        let id = marked(&mut pair[1], name, p);
        let slot = pair[1].entities.slot_of(id).unwrap();
        pair[1].entities.set_vel(slot, [0.125, 0.0, 0.0]);
        pair[1].entities.body_mut(slot).attack_cooldown = 40;
        cold.push((id, pair[1].entities.row(slot).uuid, p));
    }
    let mut scans_by_arm = [0; 2];
    let mut pickup_visits = [[0; 2]; 2];
    for step in 0..10 {
        let mut outputs = [None, None];
        for arm in [step % 2, 1 - step % 2] {
            let state = &mut pair[arm];
            let player = state.connections.entity_of(CONN).unwrap();
            let position = [8.5 + (step + 1) as f64 / 16.0, 64.0, 8.5];
            let input = PlayerInput::Move {
                connection: CONN,
                position,
                yaw: 30.0,
                pitch: 0.0,
                on_ground: true,
            };
            let rows = state.entities.len();
            visits();
            PICKUP_VISITS.set([0; 2]);
            let start = std::time::Instant::now();
            let (out, _, t) = run_tick(state, &[input]);
            let us = start.elapsed().as_micros();
            let [scans, burn, graze] = visits();
            let [equipment, sensors] = PICKUP_VISITS.get();
            pickup_visits[arm][0] += equipment;
            pickup_visits[arm][1] += sensors;
            assert!(scans <= rows, "more than one population scan");
            scans_by_arm[arm] += scans;
            let census = &state.spawn_census;
            if arm == 1 {
                for pos in [CENTRE.x + 1, HALO.x] {
                    let count = census.chunks[&(pos, 0)].entities.len();
                    assert_eq!(count, cold.len() / 2, "cold overlap membership");
                }
            }
            let active = state
                .world
                .active_positions()
                .filter(|c| state.world.is_active(c.x, c.z))
                .count();
            let inactive = state.world.resident_count() - active;
            let evicted = out.changes.chunks_unloaded.len();
            let removed = &out.changes.entities_removed;
            let motion = t.coreperf.as_ref().map(|sample| &sample.regions);
            eprintln!(
                "pair arm={arm} step={step} tick={} rows={rows} active={active} \
                 inactive={inactive} evicted={evicted} scans={scans} burn={burn} graze={graze} \
                 equipment={equipment} sensors={sensors} \
                 removed={removed:?} us={us} input={} chunks={} entity={} merge={} block={} \
                 commit={} snapshot={} views={} publish={} plugins={} coordination={} motion={motion:?}",
                out.tick,
                t.input_us,
                t.chunks_us,
                t.entity_us,
                t.merge_us,
                t.block_us,
                t.commit_us,
                t.snapshot_us,
                t.views_us,
                t.publish_us,
                t.plugins_us,
                t.coordination_us
            );
            let player_slot = state.entities.slot_of(player).unwrap();
            assert_eq!(state.entities.pos(player_slot), position);
            assert_eq!((active, inactive, evicted), (10, 64, 0));
            for id in [allay, ticketed] {
                assert_eq!(cooldown(state, id), 99 - step as u32);
            }
            outputs[arm] = Some(out.changes);
        }
        assert_eq!(pickup_visits[0], pickup_visits[1]);
        let [a, b] = outputs.map(Option::unwrap);
        assert_eq!(a.blocks, b.blocks);
        assert_eq!(a.entities_removed, b.entities_removed);
        assert_eq!(a.entities_spawned, b.entities_spawned);
        assert_eq!(a.entity_events, b.entity_events);
        for id in [husk, armor, allay, ticketed] {
            let [left, right] = pair.each_ref().map(|s| s.entities.slot_of(id).unwrap());
            assert_eq!(pair[0].entities.pos(left), pair[1].entities.pos(right));
            assert_eq!(pair[0].entities.body(left), pair[1].entities.body(right));
            assert_eq!(pair[0].entities.row(left), pair[1].entities.row(right));
        }
        for &(id, uuid, p) in &cold {
            let entities = &pair[1].entities;
            let slot = entities.slot_of(id).unwrap();
            let row = entities.row(slot);
            assert_eq!((row.uuid, row.age, row.no_action_time), (uuid, 0, 0));
            assert_eq!(entities.pos(slot), p);
            assert_eq!(entities.vel(slot), [0.125, 0.0, 0.0]);
            assert_eq!(entities.body(slot).attack_cooldown, 40);
            if let Some(allay) = &row.allay {
                assert_eq!(allay.duplication_cooldown, 100);
            }
        }
    }
    for state in &pair {
        let row = |id| state.entities.row(state.entities.slot_of(id).unwrap());
        assert_eq!(
            row(husk).appearance.equipment[5],
            Some(item(state, "iron_helmet", 1))
        );
        assert_eq!(row(armor).item.as_ref().unwrap().count, 1);
        assert_eq!(
            row(allay).allay.as_ref().unwrap().inventory,
            item(state, "diamond", 7)
        );
        assert!(state.entities.slot_of_any(gems).is_none());
    }
    assert!(scans_by_arm[1] >= cold.len(), "initial cold admission");
    // Removing the picked-up item may move one cold tail into its hole.
    assert!(
        scans_by_arm[1] <= scans_by_arm[0] + cold.len() + 1,
        "unchanged cold rows were rescanned: {scans_by_arm:?}"
    );
    assert!(pickup_visits[0].iter().all(|&n| n > 0));
}

#[test]
fn forced_halo_eviction_return_and_distance_despawn_preserve_live_identity() {
    let mut state = joined(&Arc::new(
        crate::registry::CoreRegistry::load(None).unwrap(),
    ));
    let retained = marked(&mut state, "allay", [357.5, 64.0, 8.5]);
    let slot = state.entities.slot_of(retained).unwrap();
    let uuid = state.entities.row(slot).uuid;
    let wild = mob(&mut state, "husk", [364.5, 64.0, 8.5]);
    let wild = state.entities.body(wild).id;
    run_tick(&mut state, &[]);
    assert_eq!(
        state.spawn_census.global[0], 1,
        "loaded inactive hostile counts"
    );
    let ticket = state.tickets.remove(&crate::forceload::owner(CENTRE));
    assert_eq!(ticket, Some((CENTRE, 0)));
    // In-memory fixture: keep the generated image and acknowledge only
    // its version. Real demand removal and eviction still run in run_tick.
    let chunks = state.world.snapshot();
    let saved = chunks.iter().find(|c| c.pos == HALO).unwrap();
    assert_eq!(saved.revision, state.world.storage_revision(HALO));
    state.world.mark_flushed(&[(HALO, saved.revision)]);
    let (out, _, _) = run_tick(&mut state, &[]);
    assert!(
        out.changes.chunks_unloaded.contains(&HALO),
        "demand={:?} pinned={} unloaded={:?}",
        state.desired_chunks().get(&HALO),
        state.world.dirty_pins().any(|c| c == HALO),
        out.changes.chunks_unloaded
    );
    assert!(!state.world.has_chunk(22, 0));
    let evicted = out.changes.chunks_unloaded.len();
    run_tick(&mut state, &[]);
    assert_eq!(
        state.spawn_census.global[0], 0,
        "evicted hostile no longer counts"
    );
    assert_eq!(cooldown(&state, retained), 100);
    let slot = state.entities.slot_of(retained).unwrap();
    assert_eq!(state.entities.row(slot).age, 0);
    assert!(state.entities.slot_of(wild).is_some());
    let travel = |state: &mut TickState, x| {
        run_tick(
            state,
            &[PlayerInput::Command {
                connection: CONN,
                command: format!("tp @s {x} 64 8.5"),
                permission_level: 4,
            }],
        )
        .0
    };
    travel(&mut state, 360);
    state.world.ensure_blocking(&state.desired_chunks());
    run_tick(&mut state, &[]);
    assert!(state.world.has_chunk(22, 0) && state.world.is_active(22, 0));
    let slot = state.entities.slot_of_uuid(uuid).unwrap();
    assert_eq!(state.entities.body(slot).id, retained);
    assert!(cooldown(&state, retained) < 100);
    assert_eq!(state.entities.row(slot).age, 1);
    assert!(state.entities.slot_of(wild).is_some());
    state
        .tickets
        .insert(crate::forceload::owner(HALO), (HALO, 0));
    travel(&mut state, 8);
    let (out, _, _) = run_tick(&mut state, &[]);
    assert!(state.world.is_active(22, 0));
    assert!(out.changes.entities_removed.contains(&wild));
    assert!(state.entities.slot_of_any(wild).is_none());
    let slot = state.entities.slot_of_uuid(uuid).unwrap();
    assert_eq!(state.entities.body(slot).id, retained);
    eprintln!(
        "evicted={evicted} halo={HALO:?} retained={retained:?} uuid={uuid} \
         forced_despawn={wild:?} age={} cooldown={}",
        state.entities.row(slot).age,
        cooldown(&state, retained)
    );
}

#[test]
fn tied_pickups_follow_chunk_then_original_slot_order_across_compaction() {
    let registry = Arc::new(crate::registry::CoreRegistry::load(None).unwrap());
    for allays in [false, true] {
        let mut state = joined(&registry);
        state.tick = 20;
        let centre = [0.0, 64.0, 0.0];
        // The final collector searches a disjoint region, across a
        // forced-active to block-only border, on the first eligible tick.
        let collectors: [EntityId; 7] = std::array::from_fn(|index| {
            let p = if index == 6 {
                [335.5, 64.0, 8.5]
            } else {
                centre
            };
            let id = marked(&mut state, if allays { "allay" } else { "husk" }, p);
            let slot = state.entities.slot_of(id).unwrap();
            if allays {
                let held = item(&state, "diamond", 1);
                let allay = state.entities.row_mut(slot).allay.as_mut().unwrap();
                allay.held = held;
                allay.pickup_cooldown = 1;
            } else {
                let row = state.entities.row_mut(slot);
                Arc::make_mut(&mut row.appearance).equipment = Default::default();
                row.loot.can_pick_up_loot = true;
            }
            id
        });
        let name = if allays { "diamond" } else { "iron_helmet" };
        let border = drop_stack(&mut state, name, 1, [336.25, 64.0, 8.5]);
        let hole = drop_stack(&mut state, "dirt", 1, centre);
        let mut drop =
            |x, z, n| drop_stack(&mut state, name, if allays { n } else { 1 }, [x, 64.0, z]);
        let d = drop(0.5, -0.5, 4);
        let e = drop(0.5, 0.5, 5);
        let c = drop(-0.5, 0.5, 3);
        let b = drop(-0.5, -0.5, 2);
        let next = drop(-0.5, -0.5, 6);
        let a = drop(-0.5, -0.5, 1);
        // A was spawned last but now precedes B in the same chunk. Taking
        // A moves NEXT ahead of B in the live store, not in the snapshot.
        state.remove_entity(state.entities.slot_of(hole).unwrap());
        let mut changes = ChangeSet::default();
        if allays {
            crate::allay::run(&mut state, &mut changes);
        } else {
            crate::mob_equipment_pickup::run(&mut state, &mut changes);
        }
        let expected = [a, b, next, c, d, e, border];
        assert_eq!(changes.entities_removed, expected);
        assert!(changes.entities_spawned.is_empty());
        for (id, count) in collectors.into_iter().zip([1, 2, 6, 3, 4, 5, 1]) {
            let slot = state.entities.slot_of(id).unwrap();
            let row = state.entities.row(slot);
            if allays {
                let cargo = &row.allay.as_ref().unwrap().inventory;
                assert_eq!(cargo, &item(&state, name, count));
            } else {
                assert_eq!(row.appearance.equipment[5], Some(item(&state, name, 1)));
            }
        }
        for id in expected {
            assert!(state.entities.slot_of_any(id).is_none());
        }
    }
}
