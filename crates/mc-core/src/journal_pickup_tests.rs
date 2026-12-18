//! One native checkpoint, then three actual ticks: partial, no room, last pickup.
use super::*;
use crate::boundary::{EntityEvent, PlayerChange, PlayerInput};
use crate::tick::run_tick;
use mc_data::statistics::StatType;
use mc_domain::ConnectionId;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

fn recover(config: &crate::CoreConfig, state: &TickState) -> Replay {
    let mut world = crate::native_checkpoint::recover_offline(config).unwrap();
    let replay = world.dimensions.remove(&state.dimension).unwrap();
    assert_eq!(replay.tick, state.tick);
    replay
}

// This is the pickup projection, not a hash of the entire world. Take it before
// the first Move, in query order. Probe capacity only on private inventory copies.
fn pickup_start(state: &TickState, item: EntityId) -> Value {
    let slot = state.entities.slot_of(item).unwrap();
    let row = state.entities.row(slot);
    let stack = row.item.as_ref().unwrap().full_stack();
    let rules = state.registry.item_rules();
    let actors: Vec<_> = state
        .entities
        .player_slots()
        .map(|slot| {
            let body = state.entities.body(slot);
            let player = &state.players[&body.id];
            let inventory = &player.inventory;
            let mut offer = stack.clone();
            inventory.clone().add(&rules, &mut offer);
            let slots = serde_json::to_vec(&inventory.slots).unwrap();
            json!({
                "id": body.id.0, "slot": slot.0, "connection": player.connection.0,
                "uuid": state.connections.uuid_of(player.connection).unwrap().to_string(),
                "position": state.entities.pos(slot), "alive": body.alive,
                "locked": state.entity_session_locked(body.id), "selected": inventory.selected,
                "held": inventory.slots[usize::from(inventory.selected)],
                "inventory_sha256": format!("{:x}", Sha256::digest(slots)),
                "capacity": stack.count - offer.count,
                "picked_up": player.statistics.get(StatType::PickedUp, stack.item_id),
            })
        })
        .collect();
    json!({
        "tick": state.tick, "dimension": state.dimension.name(), "actors": actors,
        "item": {
            "id": item.0, "slot": slot.0, "uuid": row.uuid.to_string(), "stack": stack,
            "position": state.entities.pos(slot), "velocity": state.entities.vel(slot),
            "delay": state.entities.body(slot).pickup_delay, "age": row.age,
        }
    })
}

fn pickup_world(arm: &str, miss_first: bool) -> (String, Vec<Value>) {
    let root = tempfile::tempdir().unwrap();
    let config = crate::CoreConfig::new(root.path().to_owned(), 42);
    let registry = Arc::new(crate::registry::CoreRegistry::load(None).unwrap());
    let world = crate::horde_bench::flat_world(&registry);
    let mut state = TickState::new(registry, world, 2, 512);
    state.gamerules.insert("spawn_mobs".into(), "false".into());
    // The earliest player slot has the larger connection and moves last.
    let connections = [ConnectionId(2), ConnectionId(1)];
    let uuids = connections.map(|c| uuid::Uuid::from_u128(c.0.into()));
    let joins = [0, 1].map(|i| PlayerInput::Join {
        connection: connections[i],
        uuid: uuids[i],
        name: format!("picker{i}"),
        permission_level: 0,
    });
    run_tick(&mut state, &joins);
    let chunks = state.desired_chunks();
    state.world.ensure_blocking(&chunks);
    let actors = connections.map(|c| state.connections.entity_of(c).unwrap());
    let confirms = [0, 1].map(|i| PlayerInput::ConfirmTeleport {
        connection: connections[i],
        teleport_id: state.players[&actors[i]].awaiting_teleport.unwrap(),
    });
    run_tick(&mut state, &confirms);
    assert!(actors[0] < actors[1]);
    assert_eq!(
        state
            .entities
            .player_slots()
            .map(|s| state.entities.body(s).id)
            .collect::<Vec<_>>(),
        actors
    );
    let position = |i: usize, near: bool| {
        let offset = if near { 1.0 } else { 2.0 };
        [8.5, 64.0, if i == 0 { 8.5 - offset } else { 8.5 + offset }]
    };
    let stone = stone(&state);
    let named = |count| ItemStack::new(stone, count).with_custom_name("quarry");
    let room = [4, 6];
    for (i, actor) in actors.into_iter().enumerate() {
        let slot = state.entities.slot_of(actor).unwrap();
        state.entities.set_pos(slot, position(i, false));
        let slots = &mut state.players.get_mut(&actor).unwrap().inventory.slots;
        slots[..36].fill(ItemStack::new(stone, 64));
        slots[0] = named(64 - room[i]);
        // A partly empty stack with the wrong components is not spare room.
        slots[1].count = 1;
    }
    let item = crate::tick::spawn_item_entity(&mut state, [8.5, 64.0, 8.5], named(10));
    let slot = state.entities.slot_of(item).unwrap();
    state.entities.body_mut(slot).pickup_delay = 2;
    step(&mut state);
    assert_eq!(state.entities.body(slot).pickup_delay, 1);
    write_item_checkpoint(&config, &state);
    let base = recover(&config, &state);
    assert_item(&base, &state, item, 10);
    let ids = uuids.map(|id| id.to_string());
    let mut expected = [0, 1].map(|i| {
        let inventory = &state.players[&actors[i]].inventory.slots;
        assert_eq!(base.players[&ids[i]].inventory, *inventory);
        inventory.clone()
    });
    let start = pickup_start(&state, item).to_string();
    let digest = format!("{:x}", Sha256::digest(start.as_bytes()));
    eprintln!("PICKUP_START {arm} {digest} {start}");
    let mut writer = JournalWriter::open_test(root.path(), 1).unwrap();
    let mut rows = Vec::new();
    let mut credits = [0, 0];
    let first = usize::from(miss_first);
    for (near, move_count, winner) in [
        ([!miss_first, true], 2, Some(first)),
        // Only the second actor moves out. The first stays full and in range
        // (or out of range in the control). Later inputs are identical.
        ([!miss_first, false], 1, None),
        ([true, true], 2, Some(1 - first)),
    ] {
        let moves = [1, 0].map(|i| PlayerInput::Move {
            connection: connections[i],
            position: position(i, near[i]),
            yaw: 0.0,
            pitch: 0.0,
            on_ground: true,
        });
        let moves = &moves[..move_count];
        let (out, drains, _) = run_tick(&mut state, moves);
        for (i, actor) in actors.into_iter().enumerate() {
            let slot = state.entities.slot_of(actor).unwrap();
            assert_eq!(state.entities.pos(slot), position(i, near[i]));
        }
        let dimension = state.dimension.name();
        let mut observe = |phase: &str, field: &str, value: Value, input: Value| {
            rows.push(json!({
                "tick": out.tick, "dimension": dimension, "phase": phase,
                "ordinal": rows.len(), "key": format!("item:{}", item.0), "field": field,
                "value": value, "input": input, "rng": null, "fifo": null, "budget": null
            }));
        };
        let pickups: Vec<_> = out
            .changes
            .entity_events
            .iter()
            .filter_map(|event| match event {
                EntityEvent::Pickup {
                    item,
                    collector,
                    count,
                } => Some((item.0, collector.0, i32::from(*count))),
                _ => None,
            })
            .collect();
        observe("publish", "pickup", json!(pickups), json!(moves));
        let slots: Vec<_> = drains
            .iter()
            .flat_map(|(c, changes)| {
                changes.iter().filter_map(move |change| match change {
                    PlayerChange::MenuSlot {
                        window, slot, item, ..
                    } => Some((c.0, *window, *slot, item)),
                    _ => None,
                })
            })
            .collect();
        if let Some(i) = winner {
            assert_eq!(pickups, [(item.0, actors[i].0, room[i])]);
            credits[i] += room[i];
            expected[i][0] = named(64);
            assert_eq!(slots, [(connections[i].0, 0, 36, &Some(named(64)))]);
        } else {
            assert!(pickups.is_empty() && slots.is_empty());
        }
        let left = 10 - credits.iter().sum::<i32>();
        let ground = (left > 0).then(|| named(left));
        let live = state
            .entities
            .slot_of_any(item)
            .map(|s| state.entities.row(s));
        assert_eq!(state.entities.item_slots().count(), usize::from(left > 0));
        assert_eq!(live.map(|r| r.item.as_ref().unwrap().full_stack()), ground);
        let appearance = live.and_then(|r| r.appearance.item.as_ref());
        assert_eq!(appearance, ground.as_ref());
        let published = out.snapshot.entities.get(item);
        assert_eq!(published.is_some(), live.is_some());
        assert_eq!(
            published.and_then(|r| r.appearance.item.as_ref()),
            appearance
        );
        let changed = &out.changes.entities_appearance_changed;
        let removed = &out.changes.entities_removed;
        assert_eq!(
            changed.iter().filter(|&&id| id == item).count(),
            usize::from(left > 0 && winner.is_some())
        );
        assert_eq!(removed.as_slice(), (left == 0).then_some(item).as_slice());
        let stats = actors.map(|a| state.players[&a].statistics.get(StatType::PickedUp, stone));
        assert_eq!(stats, credits);
        for i in 0..2 {
            assert_eq!(state.players[&actors[i]].inventory.slots, expected[i]);
        }
        let custody = json!({
            "hotbar": slots, "picked_up": stats, "appearance": appearance,
            "changed": changed, "removed": removed,
            "held": actors.map(|a| &state.players[&a].inventory.slots[0]),
        });
        observe("publish", "custody", custody, json!(moves));

        let entries = journal_entries_for_tick(&mut state, &out).unwrap();
        let wal: Vec<_> = entries.iter().filter_map(|entry| match entry {
            JournalEntry::Player { uuid, inventory, statistics, .. } => Some(json!({
                "player": uuid, "held": inventory[0], "picked_up": statistics.get(StatType::PickedUp, stone)
            })),
            JournalEntry::Entity { id, item: Some(stack), .. } => Some(json!({"entity": id, "stack": stack})),
            JournalEntry::RemoveEntity { id, .. } => Some(json!({"remove": id})),
            _ => None,
        }).collect();
        writer.append(out.tick, out.tick, &entries).unwrap();
        writer.flush().unwrap();
        let replay = recover(&config, &state);
        let players = [0, 1].map(|i| {
            let player = &replay.players[&ids[i]];
            assert_eq!(player.inventory, expected[i]);
            let stat = player.statistics.get(StatType::PickedUp, stone);
            assert_eq!(stat, credits[i]);
            (actors[i].0, &player.inventory[0], stat)
        });
        if left > 0 {
            assert_item(&replay, &state, item, left);
        } else {
            assert!(!replay.entities.contains_key(&item.0));
            assert!(!replay.entities.values().any(|r| r.item.is_some()));
        }
        let saved = replay.entities.get(&item.0).and_then(|r| r.item.as_ref());
        assert_eq!(saved, ground.as_ref());
        assert_eq!(
            players[0].1.count + players[1].1.count + saved.map_or(0, |s| s.count),
            128
        );
        observe(
            "checkpoint+wal",
            "custody",
            json!({"players": players, "ground": saved}),
            Value::Array(wal),
        );
    }
    (digest, rows)
}

#[test]
fn pickup_contest_preserves_components_and_balance_through_checkpoint_and_wal() {
    let (start, expected) = pickup_world("expected", false);
    let (repeat_start, actual) = pickup_world("actual", false);
    // Change a real Move: the first claimant stays one block outside pickup range.
    let (control_start, control) = pickup_world("control", true);
    assert_eq!(start, repeat_start);
    assert_eq!(start, control_start);
    for (arm, rows) in [
        ("expected", &expected),
        ("actual", &actual),
        ("control", &control),
    ] {
        for row in rows {
            eprintln!("PICKUP_TRACE {arm} {row}");
        }
    }
    assert_eq!(expected, actual);
    assert_ne!(expected[0]["value"], control[0]["value"]);
}
