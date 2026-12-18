use super::*;

#[test]
fn active_sniffer_dig_survives_real_wal_and_region_checkpoint() {
    use crate::journal::{JournalWriter, Replay, read_complete_batches_after_test, replay_batches};
    let (mut state, actor, [x, y, z]) = fixture();
    let x = x + 4.0;
    let dirt = block(&state, "minecraft:dirt", &[]);
    state
        .world
        .set_block(x as i32, y as i32 - 1, z as i32, dirt);
    state.world.fold_overlay();
    let summon = PlayerInput::Command {
        connection: state.players[&actor].connection,
        permission_level: 4,
        command: format!("summon minecraft:sniffer {x} {y} {z} {{UUID:[I;1,2,3,4]}}"),
    };
    let dir = tempfile::tempdir().unwrap();
    let mut writer = JournalWriter::open_test(dir.path(), 1).unwrap();
    let mut advance = |state: &mut TickState, inputs: &[PlayerInput]| {
        let (output, _, _) = run_tick(state, inputs);
        let entries = crate::core::journal_entries_for_tick(state, &output).unwrap();
        writer.append(output.tick, output.tick, &entries).unwrap();
        output
    };
    let joined_tick = state.tick;
    let birth = advance(&mut state, &[summon]);
    let &[sniffer] = birth.changes.entities_spawned.as_slice() else {
        panic!("expected one summoned sniffer");
    };
    let sniffer_slot = slot(&state, sniffer);
    let digging = (18, EntityDataValue::SnifferState(5));
    assert!(
        (0..460).any(|_| {
            let output = advance(&mut state, &[]);
            output
                .snapshot
                .entities
                .get(sniffer)
                .unwrap()
                .appearance
                .extra
                .contains(&digging)
        }),
        "sniffer never entered the visible digging phase"
    );
    let expected = state
        .entities
        .row(sniffer_slot)
        .entity_life
        .sniffer
        .as_deref()
        .unwrap();
    assert_eq!(expected.target, Some([x as i32, y as i32 - 1, z as i32]));
    writer.flush().unwrap();
    drop(writer);
    let batches =
        read_complete_batches_after_test(&dir.path().join("journal"), joined_tick).unwrap();
    let replay = replay_batches(Replay::default(), &batches);
    let mut restored = fixture().0;
    restored.tick = replay.tick;
    crate::core::restore_entity(&mut restored, sniffer.0, &replay.entities[&sniffer.0]).unwrap();
    let row = restored.entities.row(slot(&restored, sniffer));
    assert_eq!(row.entity_life.sniffer.as_deref(), Some(expected));
    assert!(row.appearance.extra.contains(&digging));

    let (_, regions, _) = crate::core::checkpoint_data_for(&state, state.tick);
    mc_world::anvil::entity_regions::write_entity_regions(
        dir.path(),
        &state.registry.items,
        &regions,
        state.tick as u32,
    )
    .unwrap();
    let regions =
        mc_world::anvil::entity_regions::read_entity_regions(dir.path(), &state.registry.items)
            .unwrap();
    let uuid = state.entities.row(sniffer_slot).uuid;
    let record = regions
        .values()
        .flat_map(|chunk| &chunk.entities)
        .find(|entity| entity.uuid == uuid)
        .unwrap();
    let image = crate::journal::EntityStateImage::from_record(&state.registry, record).unwrap();
    assert_eq!(image.entity_life.sniffer.as_deref(), Some(expected));
}

#[test]
fn sniffer_memory_round_trip_and_rejects_malformed_fields() {
    use mc_nbt::{ListTag, Tag, tag_type};
    let before = crate::sniffer::Sniffer {
        cooldown_until: 9270,
        explored: vec![[2, 63, -4], [19, 64, 7]],
        elapsed: 73,
        target: Some([20, 63, 7]),
    };
    let record = mc_data::entity_nbt::VanillaEntity {
        id: "minecraft:sniffer".into(),
        extra_fields: crate::sniffer::to_fields(&before),
        ..Default::default()
    };
    assert_eq!(
        *crate::sniffer::from_record(&record).unwrap().unwrap(),
        before
    );
    for fields in [
        vec![("Target".into(), Tag::IntArray(vec![1, 2]))],
        vec![
            ("CooldownUntil".into(), Tag::Long(2)),
            ("CooldownUntil".into(), Tag::Long(3)),
        ],
        vec![(
            "Explored".into(),
            Tag::List(ListTag {
                element_type: tag_type::INT_ARRAY,
                elements: vec![Tag::IntArray(vec![1, 2])],
            }),
        )],
    ] {
        assert!(crate::sniffer::from_record(&sniffer_record(fields)).is_err());
    }
}
