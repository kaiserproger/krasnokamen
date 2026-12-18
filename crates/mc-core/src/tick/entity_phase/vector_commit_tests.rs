use super::*;
use crate::boundary::{EntityEvent, PlayerChange, PlayerInput};

#[test]
fn vector_move_and_command_commit_same_tick_in_both_request_orders() {
    // Exercise the short scan and the packed scan, including competition
    // across actor packets and a prior command filling the winner's last slot.
    for (n, reverse, fill) in [
        (11, false, false),
        (11, true, false),
        (35, false, false),
        (35, true, false),
        (35, true, true),
    ] {
        let mut state = scene(n);
        state.gamerules.insert("spawn_mobs".into(), "false".into());
        let apple = state
            .registry
            .items
            .id_of(&mc_data::Identifier::parse("minecraft:apple").unwrap())
            .unwrap();
        let first = state.connections.entity_of(ConnectionId(1)).unwrap();
        let second = state.connections.entity_of(ConnectionId(11)).unwrap();
        let mut inputs = Vec::new();
        // Separate collision-free aisles through the mob grid. Both players
        // enter pickup range of the same item only after their own move.
        let aisle = |connection| {
            if connection == ConnectionId(1) {
                7.5
            } else {
                9.5
            }
        };
        let mut claimants = [ConnectionId(1), ConnectionId(11)];
        for connection in claimants {
            let id = state.connections.entity_of(connection).unwrap();
            let slot = state.entities.slot_of(id).unwrap();
            state.entities.set_pos(slot, [6.5, 64.0, aisle(connection)]);
            if let Some(teleport_id) = state.players[&id].awaiting_teleport {
                inputs.push(PlayerInput::ConfirmTeleport {
                    connection,
                    teleport_id,
                });
            }
        }
        if reverse {
            claimants.reverse();
        }
        for connection in claimants {
            inputs.push(PlayerInput::Move {
                connection,
                position: [7.5, 64.0, aisle(connection)],
                yaw: 0.0,
                pitch: 0.0,
                on_ground: true,
            });
        }
        let command = |text: &str| PlayerInput::Command {
            connection: ConnectionId(1),
            command: text.into(),
            permission_level: 4,
        };
        if fill {
            let slots = &mut state.players.get_mut(&first).unwrap().inventory.slots;
            slots.fill(mc_data::ItemStack::new(apple, 64));
            slots[0].count = 63;
            inputs.push(command("give @s minecraft:apple 1"));
        }
        inputs.push(command("time set midnight"));
        inputs.push(command("damage @s 100 generic by @e[type=pig,limit=1]"));
        for i in 0..64 {
            let pos = [
                -20.5 + f64::from(i % 8) * 2.0,
                64.0,
                -20.5 + f64::from(i / 8) * 2.0,
            ];
            let id = spawn_item_entity(&mut state, pos, mc_data::ItemStack::new(apple, 1));
            let slot = state.entities.slot_of(id).unwrap();
            state.entities.body_mut(slot).pickup_delay = 0;
        }
        let item = spawn_item_entity(
            &mut state,
            [8.5, 64.0, 8.5],
            mc_data::ItemStack::new(apple, 1),
        );
        let slot = state.entities.slot_of(item).unwrap();
        state.entities.body_mut(slot).pickup_delay = 1;
        state.outbox.clear();
        let tick = state.tick;
        let start = std::time::Instant::now();
        let (output, drains, times) = run_tick(&mut state, &inputs);
        let elapsed = start.elapsed();
        assert_eq!(output.tick, tick + 1);
        for (id, z) in [(first, 7.5), (second, 9.5)] {
            assert_eq!(
                state.entities.pos(state.entities.slot_of(id).unwrap()),
                [7.5, 64.0, z]
            );
        }
        assert!(state.entities.slot_of(item).is_none());
        let collectors: Vec<_> = output
            .changes
            .entity_events
            .iter()
            .filter_map(|e| match e {
                EntityEvent::Pickup {
                    item: picked,
                    collector,
                    count,
                } if *picked == item => Some((*collector, *count)),
                _ => None,
            })
            .collect();
        let winner = if fill { second } else { first };
        assert_eq!(collectors, [(winner, 1)]);
        assert_eq!(
            state.players[&winner].inventory.slots[0],
            mc_data::ItemStack::new(apple, 1)
        );
        if fill {
            assert_eq!(state.players[&first].inventory.slots[0].count, 64);
        } else {
            assert!(state.players[&second].inventory.slots[0].is_empty());
        }
        let changes = |id| {
            &drains
                .iter()
                .find(|(c, _)| *c == ConnectionId(id))
                .unwrap()
                .1
        };
        assert!(
            changes(if fill { 11 } else { 1 })
                .iter()
                .any(|change| matches!(
                    change, PlayerChange::MenuSlot { item: Some(slot), .. }
                        if slot.item_id == apple && slot.count == 1
                ))
        );
        assert!(changes(1).iter().any(|change| matches!(
            change, PlayerChange::Chat { message } if message.contains("exactly one")
        )));
        assert!((18000..=18001).contains(&state.day_time));
        assert_eq!(state.players[&first].vitals.health, 20.0);
        eprintln!(
            "VECTOR_COMMIT players={n} reverse={reverse} fill={fill} input_tick={tick} published={} collectors={collectors:?} day_time={} input_us={} entity_us={} merge_us={} commit_us={} through_publish_us={}",
            output.tick,
            state.day_time,
            times.input_us,
            times.entity_us,
            times.merge_us,
            times.commit_us,
            elapsed.as_micros(),
        );
    }
}
