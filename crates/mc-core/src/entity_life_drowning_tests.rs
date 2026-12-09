use super::*;
use crate::bees::tests::{item, mob, place, state};
use mc_domain::EntityId;
use std::sync::Arc;

fn submerged(state: &mut TickState) {
    state
        .world
        .set_block(4, 202, 4, state.registry.states.water);
    state.world.fold_overlay();
}

fn zombie(state: &mut TickState) -> EntityId {
    mob(state, "minecraft:zombie", [4.5, 201.0, 4.5])
}

fn data(state: &TickState, id: EntityId) -> Option<Drowning> {
    state
        .entities
        .row(state.entities.slot_of(id).unwrap())
        .entity_life
        .drowning
        .as_deref()
        .copied()
}

fn conversion_flag(state: &TickState, id: EntityId) -> bool {
    state
        .entities
        .row(state.entities.slot_of(id).unwrap())
        .appearance
        .extra
        .iter()
        .any(|(index, value)| {
            *index == CONVERTING_INDEX && *value == EntityDataValue::Boolean(true)
        })
}

#[test]
fn conversion_event_respects_retained_silent_tag() {
    use crate::boundary::PlayerChange;
    use mc_domain::ConnectionId;

    for silent in [false, true] {
        let mut state = state(None);
        crate::bees::tests::joined(&mut state);
        let id = zombie(&mut state);
        let slot = state.entities.slot_of(id).unwrap();
        mc_nbt::write_named(
            &mut state.entities.row_mut(slot).opaque_entity_fields,
            "",
            &Tag::Compound(vec![("Silent".into(), Tag::Byte(i8::from(silent)))]),
        )
        .unwrap();
        state.outbox.clear();
        let target = state.registry.entity_type_id("minecraft:drowned").unwrap();
        let mut changes = ChangeSet::default();
        convert_entity(&mut state, &mut changes, slot, target);
        let successor = state.entities.slot_of(changes.entities_spawned[0]).unwrap();
        assert!(
            !state
                .entities
                .row(successor)
                .opaque_entity_fields
                .is_empty()
        );
        let audible = state.outbox.get(&ConnectionId(1)).is_some_and(|events| {
            events
                .iter()
                .any(|event| matches!(event, PlayerChange::LocalLevelEvent { event: 1040, .. }))
        });
        assert_eq!(audible, !silent);
    }
}

#[test]
fn drowning_matches_stock_timing_and_transfers_equipment_to_new_identity() {
    let mut state = state(None);
    submerged(&mut state);
    let id = zombie(&mut state);
    let slot = state.entities.slot_of(id).unwrap();
    let old_uuid = state.entities.row(slot).uuid;
    let sword = item(&state, "minecraft:golden_sword", 1);
    let boots = item(&state, "minecraft:iron_boots", 1);
    {
        let row = state.entities.row_mut(slot);
        row.health = 7.0;
        row.loot.drop_chances[0] = 1.0;
        let appearance = Arc::make_mut(&mut row.appearance);
        appearance.health = 7.0;
        appearance.equipment = [
            Some(sword.clone()),
            None,
            Some(boots.clone()),
            None,
            None,
            None,
        ];
    }
    let mut changes = ChangeSet::default();
    for _ in 0..599 {
        state.tick += 1;
        tick(&mut state, &mut changes);
    }
    assert_eq!(data(&state, id).unwrap().remaining, None);
    assert!(!conversion_flag(&state, id));
    state.tick += 1;
    tick(&mut state, &mut changes);
    assert_eq!(data(&state, id).unwrap().remaining, Some(300));
    assert!(conversion_flag(&state, id));
    for _ in 0..300 {
        state.tick += 1;
        tick(&mut state, &mut changes);
    }
    assert_eq!(data(&state, id).unwrap().remaining, Some(0));
    assert!(state.entities.slot_of(id).is_some());
    state.tick += 1;
    tick(&mut state, &mut changes);
    let new_id = *changes.entities_spawned.last().unwrap();
    assert_ne!(id, new_id);
    assert_eq!(changes.entities_removed, vec![id]);
    assert!(state.entities.slot_of(id).is_none());
    let new_slot = state.entities.slot_of(new_id).unwrap();
    let row = state.entities.row(new_slot);
    assert_ne!(row.uuid, old_uuid);
    assert_eq!(
        state.entities.body(new_slot).kind,
        EntityKind::Mob {
            type_id: state.registry.entity_type_id("minecraft:drowned").unwrap(),
        }
    );
    assert_eq!(row.health, 20.0);
    assert_eq!(row.appearance.equipment[0], Some(sword));
    assert_eq!(row.appearance.equipment[2], Some(boots));
    assert_eq!(row.loot.drop_chances[0], 1.0);
    assert!(!conversion_flag(&state, new_id));
}

#[test]
fn draining_cancels_conversion_and_no_ai_never_starts() {
    let mut state = state(None);
    submerged(&mut state);
    let id = zombie(&mut state);
    let mut changes = ChangeSet::default();
    for _ in 0..602 {
        tick(&mut state, &mut changes);
    }
    assert!(conversion_flag(&state, id));
    state.world.set_block(4, 202, 4, state.registry.states.air);
    tick(&mut state, &mut changes);
    assert_eq!(
        data(&state, id).unwrap(),
        Drowning {
            in_water: -1,
            remaining: None,
            immersed: false,
        }
    );
    assert!(!conversion_flag(&state, id));
    submerged(&mut state);
    let slot = state.entities.slot_of(id).unwrap();
    state.entities.row_mut(slot).controls.no_ai = true;
    for _ in 0..1000 {
        tick(&mut state, &mut changes);
    }
    assert_eq!(data(&state, id).unwrap().in_water, -1);
    assert!(state.entities.slot_of(id).is_some());
    assert!(changes.entities_spawned.is_empty());
}

#[test]
fn conversion_moves_vehicle_claim_to_new_uuid() {
    let mut state = state(None);
    let id = zombie(&mut state);
    let chicken = mob(&mut state, "minecraft:chicken", [4.5, 201.0, 4.5]);
    let zombie_slot = state.entities.slot_of(id).unwrap();
    let chicken_slot = state.entities.slot_of(chicken).unwrap();
    let old_uuid = state.entities.row(zombie_slot).uuid;
    state
        .entities
        .row_mut(zombie_slot)
        .entity_life
        .mount
        .vehicle = Some(chicken);
    // The reverse link is transient and is absent immediately after recovery.
    state
        .entities
        .row_mut(zombie_slot)
        .entity_life
        .mount
        .vehicle = None;
    state.entities.set_riders(chicken_slot, vec![old_uuid]);
    let target = state.registry.entity_type_id("minecraft:drowned").unwrap();
    let mut changes = ChangeSet::default();
    convert_entity(&mut state, &mut changes, zombie_slot, target);
    let id = changes.entities_spawned[0];
    let slot = state.entities.slot_of(id).unwrap();
    let chicken_slot = state.entities.slot_of(chicken).unwrap();
    assert_eq!(
        state.entities.row(chicken_slot).entity_life.mount.riders,
        vec![state.entities.row(slot).uuid]
    );
    assert_eq!(
        state.entities.row(slot).entity_life.mount.vehicle,
        Some(chicken)
    );
    assert_eq!(
        state.entities.row(chicken_slot).appearance.passengers,
        vec![id]
    );
}

#[test]
fn conversion_clock_interchange_retains_progress_and_rejects_bad_types() {
    let mut state = state(None);
    let id = zombie(&mut state);
    let slot = state.entities.slot_of(id).unwrap();
    state.entities.row_mut(slot).entity_life.drowning = Some(Box::new(Drowning {
        in_water: 600,
        remaining: Some(127),
        immersed: true,
    }));
    let fields = crate::entity_life::to_fields(&state.entities.row(slot).entity_life, 0);
    let record = mc_data::entity_nbt::VanillaEntity {
        id: "minecraft:zombie".into(),
        extra_fields: fields,
        ..Default::default()
    };
    let image = crate::journal::EntityStateImage::from_record(&state.registry, &record).unwrap();
    assert_eq!(
        image.entity_life.drowning.as_deref().copied(),
        Some(Drowning {
            in_water: 600,
            remaining: Some(127),
            immersed: true,
        })
    );
    let mut invalid = record.clone();
    invalid
        .extra_fields
        .iter_mut()
        .find(|(key, _)| key == "DrownedConversionTime")
        .unwrap()
        .1 = Tag::String("bad".into());
    assert!(crate::journal::EntityStateImage::from_record(&state.registry, &invalid).is_err());
    let mut invalid = record.clone();
    invalid
        .extra_fields
        .iter_mut()
        .find(|(key, _)| key == "krasnokamen:DrowningImmersed")
        .unwrap()
        .1 = Tag::Byte(2);
    assert!(crate::journal::EntityStateImage::from_record(&state.registry, &invalid).is_err());
    let mut vanilla = record;
    vanilla
        .extra_fields
        .retain(|(key, _)| key != "krasnokamen:DrowningImmersed");
    let image = crate::journal::EntityStateImage::from_record(&state.registry, &vanilla).unwrap();
    assert!(!image.entity_life.drowning.unwrap().immersed);
}

#[test]
fn first_converting_tick_runs_through_the_native_tick() {
    let mut state = state(None);
    submerged(&mut state);
    let id = zombie(&mut state);
    let slot = state.entities.slot_of(id).unwrap();
    state.entities.row_mut(slot).entity_life.drowning = Some(Box::new(Drowning {
        in_water: 599,
        remaining: None,
        immersed: true,
    }));
    let (output, _, _) = crate::tick::run_tick(&mut state, &[]);
    assert_eq!(data(&state, id).unwrap().remaining, Some(300));
    assert!(conversion_flag(&state, id));
    assert!(output.changes.entities_appearance_changed.contains(&id));
}

#[test]
fn conversion_wal_replay_keeps_one_equipment_owner() {
    use crate::journal::{JournalWriter, Replay, replay_batches};
    let mut state = state(None);
    let (mut output, _, _) = crate::tick::run_tick(&mut state, &[]);
    submerged(&mut state);
    let old = zombie(&mut state);
    let slot = state.entities.slot_of(old).unwrap();
    let sword = item(&state, "minecraft:golden_sword", 1);
    {
        let row = state.entities.row_mut(slot);
        row.entity_life.drowning = Some(Box::new(Drowning {
            in_water: 600,
            remaining: Some(0),
            immersed: true,
        }));
        Arc::make_mut(&mut row.appearance).equipment[0] = Some(sword.clone());
    }
    output.changes = Arc::new(ChangeSet {
        entities_spawned: vec![old],
        ..Default::default()
    });
    let birth = crate::core::journal_entries_for_tick(&mut state, &output).unwrap();
    state.appearance_changed.clear();
    state.tick += 1;
    let mut changes = ChangeSet::default();
    tick(&mut state, &mut changes);
    let new = changes.entities_spawned[0];
    changes.entities_appearance_changed = std::mem::take(&mut state.appearance_changed);
    output.tick = state.tick;
    output.changes = Arc::new(changes);
    let tail = crate::core::journal_entries_for_tick(&mut state, &output).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let mut writer = JournalWriter::open_test(dir.path(), 1).unwrap();
    writer.append(1, 1, &birth).unwrap();
    writer.append(2, state.tick, &tail).unwrap();
    writer.flush().unwrap();
    drop(writer);
    let replay = replay_batches(
        Replay::default(),
        &crate::journal::read_complete_batches_after_test(&dir.path().join("journal"), 0).unwrap(),
    );
    assert!(!replay.entities.contains_key(&old.0));
    let record = &replay.entities[&new.0];
    assert_eq!(record.appearance.equipment[0], Some(sword));
    assert_eq!(record.health, 20.0);
}

#[test]
fn simultaneous_conversions_keep_each_equipment_owner() {
    let mut state = state(None);
    submerged(&mut state);
    let first = zombie(&mut state);
    let second = zombie(&mut state);
    let sword = item(&state, "minecraft:golden_sword", 1);
    let boots = item(&state, "minecraft:iron_boots", 1);
    for (id, stack) in [(first, sword.clone()), (second, boots.clone())] {
        let slot = state.entities.slot_of(id).unwrap();
        let row = state.entities.row_mut(slot);
        row.entity_life.drowning = Some(Box::new(Drowning {
            in_water: 600,
            remaining: Some(0),
            immersed: true,
        }));
        Arc::make_mut(&mut row.appearance).equipment[0] = Some(stack);
    }
    let mut changes = ChangeSet::default();
    tick(&mut state, &mut changes);
    assert!(state.entities.slot_of(first).is_none());
    assert!(state.entities.slot_of(second).is_none());
    assert_eq!(changes.entities_spawned.len(), 2);
    let equipment: Vec<_> = changes
        .entities_spawned
        .iter()
        .map(|id| {
            let row = state.entities.row(state.entities.slot_of(*id).unwrap());
            row.appearance.equipment[0].clone()
        })
        .collect();
    assert_eq!(
        equipment
            .iter()
            .filter(|stack| **stack == Some(sword.clone()))
            .count(),
        1
    );
    assert_eq!(
        equipment
            .iter()
            .filter(|stack| **stack == Some(boots.clone()))
            .count(),
        1
    );
}

#[test]
fn submerged_husk_first_becomes_a_zombie() {
    let mut state = state(None);
    submerged(&mut state);
    let id = mob(&mut state, "minecraft:husk", [4.5, 201.0, 4.5]);
    let slot = state.entities.slot_of(id).unwrap();
    state.entities.row_mut(slot).entity_life.drowning = Some(Box::new(Drowning {
        in_water: 600,
        remaining: Some(0),
        immersed: true,
    }));
    let mut changes = ChangeSet::default();
    tick(&mut state, &mut changes);
    let new = changes.entities_spawned[0];
    let slot = state.entities.slot_of(new).unwrap();
    assert_eq!(
        state.entities.body(slot).kind,
        EntityKind::Mob {
            type_id: state.registry.entity_type_id("minecraft:zombie").unwrap(),
        }
    );
}

#[test]
fn aquatic_plants_preserve_eye_immersion_and_start_conversion() {
    for name in [
        "minecraft:kelp",
        "minecraft:kelp_plant",
        "minecraft:seagrass",
        "minecraft:tall_seagrass",
    ] {
        let mut state = state(None);
        place(
            &mut state,
            crate::boundary::BlockPos { x: 4, y: 202, z: 4 },
            name,
        );
        let id = zombie(&mut state);
        let slot = state.entities.slot_of(id).unwrap();
        state.entities.row_mut(slot).entity_life.drowning = Some(Box::new(Drowning {
            in_water: 599,
            remaining: None,
            immersed: true,
        }));
        tick(&mut state, &mut ChangeSet::default());
        assert_eq!(data(&state, id).unwrap().remaining, Some(300), "{name}");
    }
}

#[test]
fn conversion_preserves_body_equipment_and_recalculates_attributes() {
    let mut state = state(None);
    let id = zombie(&mut state);
    let slot = state.entities.slot_of(id).unwrap();
    let sword = item(&state, "minecraft:diamond_sword", 1);
    let armor = item(&state, "minecraft:iron_horse_armor", 1);
    let saddle = item(&state, "minecraft:saddle", 1);
    {
        let row = state.entities.row_mut(slot);
        Arc::make_mut(&mut row.appearance).equipment[0] = Some(sword.clone());
        row.loot.body_armor = Some(Box::new(armor.clone()));
        row.loot.saddle = Some(Box::new(saddle.clone()));
        row.loot.extra_drop_chances = [1.0, 0.75];
    }
    let target = state.registry.entity_type_id("minecraft:drowned").unwrap();
    let mut changes = ChangeSet::default();
    convert_entity(&mut state, &mut changes, slot, target);
    let new = state.entities.slot_of(changes.entities_spawned[0]).unwrap();
    let row = state.entities.row(new);
    assert_eq!(row.loot.body_armor.as_deref(), Some(&armor));
    assert_eq!(row.loot.saddle.as_deref(), Some(&saddle));
    assert_eq!(row.loot.extra_drop_chances, [1.0, 0.75]);
    assert_eq!(row.appearance.body_armor.as_ref(), Some(&armor));
    assert_eq!(row.appearance.saddle.as_ref(), Some(&saddle));
    let expected = crate::entity_loot::effective_attribute(
        &state.registry.item_rules(),
        row,
        "attack_damage",
        f64::from(
            state
                .registry
                .blueprint(target)
                .unwrap()
                .params
                .attack_damage,
        ),
    ) as f32;
    assert!(
        expected
            > state
                .registry
                .blueprint(target)
                .unwrap()
                .params
                .attack_damage
    );
    assert_eq!(row.attack_damage, expected);
}

#[test]
fn drowning_clock_replays_active_pause_and_no_ai_without_timer_images() {
    use crate::journal::{JournalEntry, Replay, replay_batches};

    fn step(
        state: &mut TickState,
        batches: &mut Vec<(u64, u64, Vec<JournalEntry>)>,
        id: EntityId,
        transition: bool,
    ) {
        let (output, _, _) = crate::tick::run_tick(state, &[]);
        assert!(
            !output.changes.entities_appearance_changed.contains(&id),
            "clock bookkeeping published as an appearance change at tick {}",
            output.tick
        );
        let entries = crate::core::journal_entries_for_tick(state, &output).unwrap();
        if !transition {
            assert!(
                !entries.iter().any(|entry| matches!(
                    entry, JournalEntry::Entity { id: image, .. }
                        | JournalEntry::EntityState { id: image, .. }
                        | JournalEntry::EntityAppearance { id: image, .. } if *image == id.0
                )),
                "timer-only WAL at tick {}: {entries:#?}",
                output.tick
            );
        }
        batches.push((output.tick, output.tick, entries));
    }

    fn check(state: &TickState, batches: &[(u64, u64, Vec<JournalEntry>)], id: EntityId) {
        let replay = replay_batches(Replay::default(), batches);
        assert_eq!(
            replay.entities[&id.0]
                .state
                .entity_life
                .drowning
                .as_deref()
                .copied(),
            data(state, id),
        );
    }

    let mut state = state(None);
    state.day_time = 18000;
    state
        .gamerules
        .insert("advance_time".into(), "false".into());
    state.gamerules.insert("spawn_mobs".into(), "false".into());
    let (command, _) = crate::command_console::ConsoleCommand::new(
        "summon minecraft:zombie 4.5 201 4.5 {NoGravity:1b,PersistenceRequired:1b}".into(),
    );
    let (output, _, _) = crate::tick::run_tick(
        &mut state,
        &[crate::boundary::PlayerInput::ConsoleCommand(command)],
    );
    let &[id] = output.changes.entities_spawned.as_slice() else {
        panic!("summon did not publish one zombie");
    };
    let entries = crate::core::journal_entries_for_tick(&mut state, &output).unwrap();
    let mut batches = vec![(output.tick, output.tick, entries)];
    let slot = state.entities.slot_of(id).unwrap();
    state.entities.row_mut(slot).speed = 0.0;
    submerged(&mut state);
    step(&mut state, &mut batches, id, true);
    for _ in 0..12 {
        step(&mut state, &mut batches, id, false);
    }
    check(&state, &batches, id);
    let before_pause = data(&state, id).unwrap();

    state.tickets.clear();
    step(&mut state, &mut batches, id, true);
    assert!(!state.world.is_active(0, 0));
    for _ in 0..12 {
        step(&mut state, &mut batches, id, false);
    }
    assert_eq!(data(&state, id), Some(before_pause));
    check(&state, &batches, id);

    state.tickets.insert(
        "drowning-clock".into(),
        (crate::boundary::ChunkPos { x: 0, z: 0 }, 0),
    );
    state.entities.row_mut(slot).controls.no_ai = true;
    step(&mut state, &mut batches, id, true);
    for _ in 0..12 {
        step(&mut state, &mut batches, id, false);
    }
    assert_eq!(data(&state, id), Some(before_pause));
    check(&state, &batches, id);

    state.entities.row_mut(slot).controls.no_ai = false;
    step(&mut state, &mut batches, id, true);
    for _ in 0..12 {
        step(&mut state, &mut batches, id, false);
    }
    assert_eq!(
        data(&state, id).unwrap().in_water,
        before_pause.in_water + 13
    );
    check(&state, &batches, id);

    state.world.set_block(4, 202, 4, state.registry.states.air);
    step(&mut state, &mut batches, id, true);
    assert_eq!(data(&state, id).unwrap().in_water, -1);
    check(&state, &batches, id);
}
