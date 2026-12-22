use super::{ConnectionId, EntityId, PlayerInput, TickState, flat_player_fixture, place, run_tick};
use crate::boundary::EntityEvent;
use crate::journal::{self, JournalEntry, JournalWriter, ReplayPlayer};
use mc_nbt::Tag;

fn fire(tag: Tag) -> i16 {
    let Tag::Compound(fields) = tag else {
        panic!("player compound")
    };
    fields
        .iter()
        .find_map(|(key, tag)| match (key.as_str(), tag) {
            ("Fire", Tag::Short(value)) => Some(*value),
            _ => None,
        })
        .expect("signed Fire")
}

fn assert_fire(state: &TickState, player: EntityId, expected: i16) {
    let slot = state.entities.slot_of(player).unwrap();
    let body = state.entities.body(slot);
    let bit = state.entities.row(slot).appearance.shared_flags & 1;
    assert_eq!(
        (body.burn_ticks, bit),
        (expected.max(0) as u32, u8::from(expected > 0)),
        "tick {}, expected Fire={expected}",
        state.tick
    );
    let tag = crate::core::player_data_tag(state, player).unwrap();
    assert_eq!(fire(tag), expected, "tick {}", state.tick);
}

#[test]
fn direct_fire_hits_on_first_and_eleventh_contact_before_ignition() {
    let (mut state, player, pos) = flat_player_fixture();
    let slot = state.entities.slot_of(player).unwrap();
    state.entities.row_mut(slot).protected_until = 0;
    state.players.get_mut(&player).unwrap().vitals.food = 10;
    place(&mut state, pos, "fire", &[]);
    let mut hits = Vec::new();
    let mut burning = Vec::new();
    for contact in 1..=12 {
        let (out, _, _) = run_tick(&mut state, &[]);
        for event in &out.changes.entity_events {
            if let EntityEvent::Damage {
                entity,
                source_type_id,
                ..
            } = event
                && *entity == player
            {
                hits.push((
                    contact,
                    *source_type_id,
                    state.players[&player].vitals.health,
                ));
            }
        }
        if out
            .snapshot
            .entities
            .get(player)
            .unwrap()
            .appearance
            .shared_flags
            & 1
            != 0
        {
            burning.push(contact);
        }
    }
    let source = mc_survival::damage_type_id("minecraft:in_fire");
    assert_eq!(hits, [(1, source, 19.0), (11, source, 18.0)]);
    assert!(
        burning.is_empty(),
        "premature burning on contacts {burning:?}"
    );
    assert_fire(&state, player, -8);
    place(&mut state, pos, "air", &[]);
    run_tick(&mut state, &[]);
    assert_fire(&state, player, -20);
}

#[test]
fn two_cells_count_once_and_twentieth_contact_ignites_even_when_damage_is_off() {
    for enabled in [false, true] {
        let (mut state, player, [x, y, z]) = flat_player_fixture();
        let slot = state.entities.slot_of(player).unwrap();
        state.entities.row_mut(slot).protected_until = 0;
        state.entities.set_pos(slot, [x + 0.5, y, z]);
        state
            .gamerules
            .insert("fire_damage".into(), enabled.to_string());
        for dx in [0.0, 1.0] {
            place(&mut state, [x + dx, y - 1.0, z], "netherrack", &[]);
            place(&mut state, [x + dx, y, z], "fire", &[]);
        }
        for step in 1..=20 {
            let (out, _, _) = run_tick(&mut state, &[]);
            let view = out.snapshot.entities.get(player).unwrap();
            assert_eq!(view.appearance.shared_flags & 1, u8::from(step == 20));
            if !enabled {
                assert_eq!(state.players[&player].vitals.health, 20.0);
                assert!(
                    !out.changes.entity_events.iter().any(|event| matches!(event,
                    EntityEvent::Damage { entity, .. } if *entity == player))
                );
            }
            assert_fire(&state, player, if step == 20 { 160 } else { step - 20 });
        }
        for dx in [0.0, 1.0] {
            place(&mut state, [x + dx, y, z], "air", &[]);
        }
        run_tick(&mut state, &[]);
        assert_fire(&state, player, 159);
        place(&mut state, [x, y, z], "water", &[("level", "0")]);
        run_tick(&mut state, &[]);
        assert_fire(&state, player, -20);
    }
}

#[test]
fn dry_break_and_water_each_require_twenty_new_contacts() {
    let (mut state, player, pos) = flat_player_fixture();
    for gap in ["air", "water"] {
        place(&mut state, pos, "fire", &[]);
        for _ in 0..19 {
            run_tick(&mut state, &[]);
        }
        assert_fire(&state, player, -1);
        place(&mut state, pos, gap, &[]);
        run_tick(&mut state, &[]);
        assert_fire(&state, player, -20);
    }
    place(&mut state, pos, "fire", &[]);
    run_tick(&mut state, &[]);
    assert_fire(&state, player, -19);
}

#[test]
fn lava_bypasses_partial_contact_and_open_fire_does_not_shorten_its_timer() {
    let (mut state, player, pos) = flat_player_fixture();
    place(&mut state, pos, "fire", &[]);
    for _ in 0..6 {
        run_tick(&mut state, &[]);
    }
    place(&mut state, pos, "lava", &[("level", "0")]);
    run_tick(&mut state, &[]);
    assert_fire(&state, player, 300);
    place(&mut state, pos, "air", &[]);
    for expected in [299, 298] {
        run_tick(&mut state, &[]);
        assert_fire(&state, player, expected);
    }
    let slot = state.entities.slot_of(player).unwrap();
    place(&mut state, pos, "fire", &[]);
    let mut previous = 298;
    let mut observed = [false; 2];
    for _ in 0..32 {
        run_tick(&mut state, &[]);
        let now = state.entities.body(slot).burn_ticks;
        assert!(
            (previous..=previous + 1).contains(&now),
            "{previous} → {now}"
        );
        observed[(now - previous) as usize] = true;
        assert_fire(&state, player, now as i16);
        previous = now;
    }
    assert_eq!(observed, [true, true]);
    place(&mut state, pos, "air", &[]);
    run_tick(&mut state, &[]);
    assert_fire(&state, player, previous as i16 - 1);
    place(&mut state, pos, "water", &[("level", "0")]);
    run_tick(&mut state, &[]);
    assert_fire(&state, player, -20);
}

#[test]
fn open_fire_regeneration_uses_the_same_contact_tick_and_next_tick_debit() {
    let (mut state, player, pos) = flat_player_fixture();
    let slot = state.entities.slot_of(player).unwrap();
    state.entities.row_mut(slot).protected_until = 0;
    place(&mut state, pos, "fire", &[]);
    for contact in 1..=10 {
        run_tick(&mut state, &[]);
        let vitals = &state.players[&player].vitals;
        if contact < 10 {
            assert_eq!(
                (vitals.health, vitals.food, vitals.saturation),
                (19.0, 20, 5.0),
                "contact {contact}"
            );
            assert!(
                (vitals.exhaustion - 0.1).abs() < 0.0001,
                "contact {contact}: {}",
                vitals.exhaustion
            );
        } else {
            assert!(
                (vitals.health - 19.833_334).abs() < 0.0001,
                "contact {contact}: {}",
                vitals.health
            );
            assert_eq!((vitals.food, vitals.saturation), (20, 5.0));
            assert!(
                (vitals.exhaustion - 5.1).abs() < 0.0001,
                "contact {contact}: {}",
                vitals.exhaustion
            );
        }
    }
    run_tick(&mut state, &[]);
    let vitals = &state.players[&player].vitals;
    assert!(
        (vitals.health - 18.833_334).abs() < 0.0001,
        "next tick health {}",
        vitals.health
    );
    assert_eq!((vitals.food, vitals.saturation), (20, 4.0));
    assert!(
        (vitals.exhaustion - 1.2).abs() < 0.0001,
        "next tick exhaustion {}",
        vitals.exhaustion
    );
}

#[test]
fn open_fire_damage_event_precedes_the_matching_health_update() {
    use crate::boundary::PlayerChange;
    let (mut state, player, pos) = flat_player_fixture();
    let slot = state.entities.slot_of(player).unwrap();
    state.entities.row_mut(slot).protected_until = 0;
    state.players.get_mut(&player).unwrap().vitals.food = 10;
    place(&mut state, pos, "fire", &[]);
    let source = mc_survival::damage_type_id("minecraft:in_fire");
    for contact in 1..=11 {
        let (out, drains, _) = run_tick(&mut state, &[]);
        let has_event = out.changes.entity_events.iter().any(|event| {
            matches!(event,
            EntityEvent::Damage { entity, source_type_id, .. }
                if *entity == player && *source_type_id == source)
        });
        assert_eq!(has_event, matches!(contact, 1 | 11), "contact {contact}");
        let changes: Vec<_> = drains
            .iter()
            .filter(|(connection, _)| *connection == ConnectionId(1))
            .flat_map(|(_, changes)| changes)
            .collect();
        let event_at = changes.iter().position(|change| {
            matches!(change,
            PlayerChange::Damage { source_type_id, .. } if *source_type_id == source)
        });
        let health_at = changes
            .iter()
            .position(|change| matches!(change, PlayerChange::Health { .. }));
        if matches!(contact, 1 | 11) {
            assert!(event_at.is_some(), "contact {contact}: {changes:?}");
            assert!(health_at.is_some(), "contact {contact}: {changes:?}");
            assert!(
                event_at < health_at,
                "contact {contact}: damage event must precede health: {changes:?}"
            );
        } else {
            assert!(event_at.is_none(), "contact {contact}: {changes:?}");
        }
    }
}

#[test]
fn active_fire_renews_without_a_new_warmup_or_a_second_hit() {
    for prior in [1, 159, 160, u32::MAX] {
        let (mut state, player, pos) = flat_player_fixture();
        let slot = state.entities.slot_of(player).unwrap();
        state.entities.row_mut(slot).protected_until = 0;
        crate::contact_hazards::ignite(&mut state, player, prior);
        place(&mut state, pos, "fire", &[]);
        let (out, _, _) = run_tick(&mut state, &[]);
        let now = state.entities.body(slot).burn_ticks;
        match prior {
            1 | 159 => assert_eq!(now, 160),
            160 => assert!((160..=161).contains(&now)),
            _ => assert_eq!(now, u32::MAX),
        }
        let view = out.snapshot.entities.get(player).unwrap();
        assert_eq!(
            (view.appearance.health, view.appearance.shared_flags & 1),
            (19.0, 1)
        );
        let mut hits = out
            .changes
            .entity_events
            .iter()
            .filter_map(|event| match event {
                EntityEvent::Damage {
                    entity,
                    source_type_id,
                    ..
                } if *entity == player => Some(*source_type_id),
                _ => None,
            });
        assert_eq!(
            hits.next(),
            Some(mc_survival::damage_type_id("minecraft:in_fire"))
        );
        assert!(hits.next().is_none());
    }
}

#[test]
fn active_fire_roll_is_independent_of_cell_count_and_damage_rule() {
    let mut histories = Vec::new();
    for both in [false, true] {
        let (mut state, player, [x, y, z]) = flat_player_fixture();
        let slot = state.entities.slot_of(player).unwrap();
        state.entities.set_pos(slot, [x + 0.5, y, z]);
        state.entities.row_mut(slot).protected_until = 0;
        state
            .gamerules
            .insert("fire_damage".into(), (!both).to_string());
        place(&mut state, [x, y, z], "fire", &[]);
        if both {
            place(&mut state, [x + 1.0, y, z], "fire", &[]);
        }
        crate::contact_hazards::ignite(&mut state, player, 298);
        let mut history = Vec::new();
        for _ in 0..16 {
            run_tick(&mut state, &[]);
            history.push(state.entities.body(slot).burn_ticks);
        }
        if both {
            assert_eq!(state.players[&player].vitals.health, 20.0);
        } else {
            assert!(state.players[&player].vitals.health < 20.0);
        }
        histories.push(history);
    }
    assert_eq!(histories[0], histories[1]);
    assert!(histories[0][0] >= 298);
}

#[test]
fn player_lava_clock_counts_down_only_the_previous_burn() {
    for prior in [0, 1, 307] {
        let (mut state, player, pos) = flat_player_fixture();
        let slot = state.entities.slot_of(player).unwrap();
        state.entities.row_mut(slot).protected_until = 0;
        state.players.get_mut(&player).unwrap().vitals.food = 10;
        crate::contact_hazards::ignite(&mut state, player, prior);
        place(&mut state, pos, "lava", &[("level", "0")]);
        for contact in 1..=11 {
            let (out, _, _) = run_tick(&mut state, &[]);
            let hit = contact == 1 || contact == 11;
            let mut sources = out
                .changes
                .entity_events
                .iter()
                .filter_map(|event| match event {
                    EntityEvent::Damage {
                        entity,
                        source_type_id,
                        ..
                    } if *entity == player => Some(*source_type_id),
                    _ => None,
                });
            assert_eq!(
                sources.next(),
                hit.then(|| mc_survival::damage_type_id("minecraft:lava"))
            );
            assert!(sources.next().is_none());
            assert_eq!(
                state.players[&player].vitals.health,
                if contact < 11 { 16.0 } else { 12.0 }
            );
            assert_fire(&state, player, (prior as i16 - contact).max(300));
            assert_eq!(
                out.snapshot
                    .entities
                    .get(player)
                    .unwrap()
                    .appearance
                    .shared_flags
                    & 1,
                1
            );
        }
        place(&mut state, pos, "air", &[]);
        run_tick(&mut state, &[]);
        assert_fire(&state, player, 299);
    }
}

#[test]
fn player_lava_with_damage_off_still_ignites_and_survives_the_first_clear_tick() {
    let (mut state, player, pos) = flat_player_fixture();
    let slot = state.entities.slot_of(player).unwrap();
    state.entities.row_mut(slot).protected_until = 0;
    state.gamerules.insert("fire_damage".into(), "false".into());
    assert_fire(&state, player, -20);
    for (block, expected) in [("lava", 300), ("lava", 300), ("air", 299), ("water", -20)] {
        place(&mut state, pos, block, &[]);
        let (out, _, _) = run_tick(&mut state, &[]);
        let view = out.snapshot.entities.get(player).unwrap();
        assert_eq!(view.appearance.health, 20.0);
        assert_eq!(view.appearance.shared_flags & 1, u8::from(expected > 0));
        assert!(
            !out.changes.entity_events.iter().any(|event| matches!(event,
            EntityEvent::Damage { entity, .. } if *entity == player))
        );
        assert_fire(&state, player, expected);
    }
}

#[test]
fn new_life_does_not_inherit_a_nearly_complete_fire_contact() {
    let (mut state, player, pos) = flat_player_fixture();
    place(&mut state, pos, "fire", &[]);
    for _ in 0..19 {
        run_tick(&mut state, &[]);
    }
    assert_fire(&state, player, -1);
    let connection = ConnectionId(1);
    run_tick(
        &mut state,
        &[PlayerInput::Command {
            connection,
            command: "kill @s".into(),
            permission_level: 2,
        }],
    );
    assert!(state.players[&player].vitals.is_dead());
    assert!(crate::tick::respawn_player(
        &mut state,
        connection,
        &mut Default::default()
    ));
    assert_eq!(state.players[&player].vitals.health, 20.0);
    assert_fire(&state, player, -20);
}

#[test]
fn contact_only_writes_player_images_when_progress_changes() {
    let (mut state, player, pos) = flat_player_fixture();
    state.gamerules.insert("fire_damage".into(), "false".into());
    let mut images = |block: &str, count: usize| {
        place(&mut state, pos, block, &[]);
        (0..count)
            .map(|_| {
                let (output, _, _) = run_tick(&mut state, &[]);
                let entries = crate::core::journal_entries_for_tick(&mut state, &output).unwrap();
                entries
                    .iter()
                    .filter(|e| matches!(e, JournalEntry::Player { .. }))
                    .count()
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(images("air", 3), [1, 0, 0]);
    assert_eq!(images("fire", 3), [1, 1, 1]);
    assert_eq!(images("air", 4), [1, 0, 0, 0]);
    assert_fire(&state, player, -20);
}

fn saved_fire(state: &TickState, record: &ReplayPlayer) -> i16 {
    fire(journal::player_to_tag(record, &state.registry.items).unwrap())
}

#[test]
fn six_contacts_survive_checkpoint_and_disk_wal_then_rejoin_needs_fourteen() {
    let (mut state, player, pos) = flat_player_fixture();
    // Keep the same fire cell active across disconnect and both admissions.
    super::super::join(&mut state, 2, "Witness");
    let connection = ConnectionId(1);
    let uuid = state.connections.uuid_of(connection).unwrap();
    let key = uuid.to_string();
    let dir = tempfile::tempdir().unwrap();
    let config = crate::CoreConfig::new(dir.path().to_owned(), 42);
    place(&mut state, pos, "fire", &[]);
    for _ in 0..3 {
        run_tick(&mut state, &[]);
    }
    let early = crate::core::player_record_for(&state, player, state.tick).unwrap();
    let base = crate::native_checkpoint::tests::roundtrip_player(
        &config,
        &key,
        &early,
        &state.registry.items,
    )
    .unwrap();
    assert_eq!(saved_fire(&state, &base), -17);
    let mut writer = JournalWriter::open_test(dir.path(), 1).unwrap();
    for step in 4..=7 {
        let leave = [PlayerInput::Leave { connection }];
        let (out, _, _) = run_tick(&mut state, if step == 7 { &leave } else { &[] });
        let entries = crate::core::journal_entries_for_tick(&mut state, &out).unwrap();
        writer.append(out.tick, out.tick, &entries).unwrap();
    }
    writer
        .append(state.tick + 1, state.tick + 248, &[])
        .unwrap();
    writer.flush().unwrap();
    drop(writer);
    let frozen = &state.offline_players[&uuid];
    assert_eq!(saved_fire(&state, frozen), -14);
    let batches =
        journal::read_complete_batches_after_test(&dir.path().join("journal"), base.tick).unwrap();
    let mut checkpoint = journal::Replay::default();
    checkpoint.players.insert(key.clone(), base);
    let mut replay = journal::replay_batches(checkpoint, &batches);
    let tail = replay.players.remove(&key).unwrap();
    assert_eq!(saved_fire(&state, &tail), -14);
    let other = tempfile::tempdir().unwrap();
    let persisted = crate::native_checkpoint::tests::roundtrip_player(
        &crate::CoreConfig::new(other.path().to_owned(), 42),
        &key,
        frozen,
        &state.registry.items,
    )
    .unwrap();
    assert_eq!(saved_fire(&state, &persisted), -14);
    for (locked, record) in [(false, persisted), (true, tail)] {
        state.require_plugin_login = locked;
        state.offline_players.insert(uuid, record);
        let (out, _, _) = run_tick(
            &mut state,
            &[PlayerInput::Join {
                connection,
                uuid,
                name: "sweep".into(),
                permission_level: 0,
            }],
        );
        let actor = state.connections.entity_of(connection).unwrap();
        assert_eq!(
            out.snapshot
                .entities
                .get(actor)
                .unwrap()
                .appearance
                .shared_flags
                & 1,
            0
        );
        if locked {
            assert!(state.session_locked(connection));
            assert_eq!(saved_fire(&state, &state.offline_players[&uuid]), -14);
            crate::tick::unlock_session(&mut state, connection);
            assert!(!state.session_locked(connection));
            assert_fire(&state, actor, -14);
            run_tick(&mut state, &[]);
        }
        assert_eq!(
            state.entities.pos(state.entities.slot_of(actor).unwrap()),
            pos
        );
        assert_fire(&state, actor, -13);
        for remaining in (1..=12).rev() {
            run_tick(&mut state, &[]);
            assert_fire(&state, actor, -remaining);
        }
        run_tick(&mut state, &[]);
        assert_fire(&state, actor, 160);
        run_tick(&mut state, &[PlayerInput::Leave { connection }]);
    }
}

#[test]
fn legacy_player_images_and_vanilla_negative_fire_keep_their_meaning() {
    let (mut state, _, _) = flat_player_fixture();
    let unknown = ("other:history".to_owned(), Tag::Long(43));
    for (ticks, expected, burn) in [(0, -20, 0), (-20, -20, 0), (-14, -14, 0), (123, 123, 123)] {
        let root = Tag::Compound(vec![
            ("Fire".to_owned(), Tag::Short(ticks)),
            unknown.clone(),
        ]);
        let record = journal::player_from_tag(&root, &state.registry.items).unwrap();
        assert_eq!(record.burn_ticks, burn);
        let image = journal::player_to_tag(&record, &state.registry.items).unwrap();
        assert!(matches!(&image, Tag::Compound(fields) if fields.contains(&unknown)));
        assert_eq!(fire(image), expected);
    }
    let (out, _, _) = run_tick(&mut state, &[]);
    let entries = crate::core::journal_entries_for_tick(&mut state, &out).unwrap();
    let entry = entries
        .iter()
        .find(|e| matches!(e, JournalEntry::Player { .. }))
        .unwrap();
    let mut old = serde_json::to_value(entry).unwrap();
    old["Player"]
        .as_object_mut()
        .unwrap()
        .remove("fire_contact_ticks");
    for ticks in [0, u32::MAX] {
        old["Player"]["burn_ticks"] = ticks.into();
        let entry = serde_json::from_value(old.clone()).unwrap();
        let replay =
            journal::replay_batches(Default::default(), &[(out.tick, out.tick, vec![entry])]);
        let record = replay.players.values().next().unwrap();
        let image = journal::player_to_tag(record, &state.registry.items).unwrap();
        assert_eq!(
            journal::player_from_tag(&image, &state.registry.items)
                .unwrap()
                .burn_ticks,
            ticks
        );
        assert_eq!(fire(image), if ticks == 0 { -20 } else { i16::MAX });
    }
    old["Player"]["burn_ticks"] = 0.into();
    old["Player"]["fire_contact_ticks"] = 20.into();
    assert!(serde_json::from_value::<JournalEntry>(old).is_err());
}
