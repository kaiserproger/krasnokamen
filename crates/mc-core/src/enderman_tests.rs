use super::{flat_player_fixture, run_tick};
use crate::boundary::EntityEvent;
use crate::enderman;
use crate::entities::EntitySlot;
use crate::special_mobs::Retained;
use crate::tick::{DamagePiece, TickState};
use mc_data::{Identifier, ItemStack};
use mc_domain::EntityId;
use mc_survival::DamageKind;

fn fixture() -> (TickState, EntityId, EntityId, EntitySlot, [f64; 3]) {
    let (mut state, player, mut pos) = flat_player_fixture();
    pos[1] = 201.0;
    for x in pos[0] as i32 - 31..=pos[0] as i32 + 31 {
        for z in pos[2] as i32 - 31..=pos[2] as i32 + 31 {
            state
                .world
                .set_block(x, 200, z, state.registry.states.stone);
            for y in 201..=235 {
                state.world.set_block(x, y, z, state.registry.states.air);
            }
        }
    }
    state.world.fold_overlay();
    let actor = state.entities.slot_of(player).unwrap();
    state.entities.set_pos(actor, pos);
    state.entities.set_rot(actor, 90.0, 0.0);
    let kind = state
        .registry
        .entity_types
        .id_of(&Identifier::parse("minecraft:enderman").unwrap())
        .unwrap();
    let mob = state.spawn_mob(kind, [pos[0], pos[1], pos[2] + 4.0], 40.0);
    let slot = state.entities.slot_of(mob).unwrap();
    state.entities.row_mut(slot).speed = 0.0;
    state.gamerules.insert("spawn_mobs".into(), "false".into());
    (state, player, mob, slot, pos)
}

fn stare(state: &mut TickState, player: EntityId, slot: EntitySlot) {
    let actor = state.entities.slot_of(player).unwrap();
    let mob = state.entities.pos(slot);
    let pos = state.entities.pos(actor);
    let dy = mob[1] + state.entities.body(slot).height * 0.9 - pos[1] - 1.62;
    let pitch = -(dy / (mob[2] - pos[2])).atan().to_degrees() as f32;
    state.entities.set_rot(actor, 0.0, pitch);
}

#[test]
fn enderman_nether_teleport_landing_rejects_liquid_and_missing_support() {
    let (mut state, _, _, slot, _) = fixture();
    state.dimension = crate::dimensions::Dimension::Nether;
    let origin = state.entities.pos(slot);
    assert!(enderman::teleport(&mut state, slot), "dry shore");
    let shore = state.entities.pos(slot);
    assert_ne!(shore, origin);
    let [x, y, z] = shore.map(|v| v.floor() as i32);
    assert_eq!(
        state.world.block_at(x, y - 1, z),
        Some(state.registry.states.stone)
    );

    let id = Identifier::parse("minecraft:oak_fence").unwrap();
    let default = state.registry.blocks.block(&id).unwrap().default;
    let mut props = state
        .registry
        .blocks
        .by_id(default)
        .unwrap()
        .properties
        .clone();
    props
        .iter_mut()
        .find(|(key, _)| key == "waterlogged")
        .unwrap()
        .1 = "true".into();
    let wet = state
        .registry
        .blocks
        .by_name_and_props(&id, &props)
        .unwrap()
        .0;
    let cases = [
        ("lava source feet", state.registry.states.lava_levels[0], 0),
        ("lava flowing feet", state.registry.states.lava_levels[3], 0),
        ("lava source body", state.registry.states.lava_levels[0], 2),
        ("lava flowing body", state.registry.states.lava_levels[3], 2),
        ("water source", state.registry.states.water_levels[0], 0),
        ("water flowing", state.registry.states.water_levels[3], 2),
        ("waterlogged", wet, 0),
        ("no support", state.registry.states.air, -1),
    ];
    for (name, block, dy) in cases {
        state.world.set_block(x, y + dy, z, block);
        state.entities.set_pos(slot, origin);
        if enderman::teleport(&mut state, slot) {
            assert_ne!(state.entities.pos(slot), shore, "{name}: unsafe landing");
        } else {
            assert_eq!(
                state.entities.pos(slot),
                origin,
                "{name}: failed transfer moved"
            );
        }
        state.world.set_block(
            x,
            y + dy,
            z,
            if dy == -1 {
                state.registry.states.stone
            } else {
                state.registry.states.air
            },
        );
    }

    state.entities.set_pos(slot, origin);
    assert!(enderman::teleport(&mut state, slot));
    assert_eq!(state.entities.pos(slot), shore, "transfer before next tick");
    state
        .world
        .set_block(x, y - 1, z, state.registry.states.air);
    assert_eq!(
        state.entities.pos(slot),
        shore,
        "support removal is not a teleport"
    );
    run_tick(&mut state, &[]);
    assert!(
        state.entities.pos(slot)[1] < shore[1],
        "fall after support is removed"
    );
}

fn fill_support(state: &mut TickState, origin: [f64; 3], name: &str) {
    let block = state
        .registry
        .blocks
        .block(&Identifier::parse(format!("minecraft:{name}")).unwrap())
        .unwrap()
        .default
        .0;
    let (cx, cz) = (origin[0].floor() as i32, origin[2].floor() as i32);
    for x in cx - 31..=cx + 31 {
        for z in cz - 31..=cz + 31 {
            state.world.set_block(x, origin[1] as i32 - 1, z, block);
        }
    }
    state.world.fold_overlay();
}

#[test]
fn enderman_teleport_rejects_magma_and_bedrock_support_with_stone_control() {
    let (mut state, _, _, slot, _) = fixture();
    state.dimension = crate::dimensions::Dimension::Nether;
    let origin = state.entities.pos(slot);
    for (name, accepted) in [("stone", true), ("magma_block", false), ("bedrock", false)] {
        fill_support(&mut state, origin, name);
        state.entities.set_pos(slot, origin);
        let landed = enderman::teleport(&mut state, slot);
        assert_eq!(landed, accepted, "{name}: support acceptance");
        if accepted {
            let position = state.entities.pos(slot);
            assert_ne!(position, origin, "{name}: stone control did not move");
            let [x, y, z] = position.map(|value| value.floor() as i32);
            assert_eq!(
                state.world.block_at(x, y - 1, z),
                Some(state.registry.states.stone),
                "{name}: control landed on the support"
            );
        } else {
            assert_eq!(
                state.entities.pos(slot),
                origin,
                "{name}: rejected transfer moved"
            );
        }
    }
}

#[test]
fn enderman_arrow_refusal_over_bedrock_plane_keeps_position() {
    let (mut state, player, _, slot, pos) = fixture();
    state.dimension = crate::dimensions::Dimension::Nether;
    let origin = state.entities.pos(slot);
    fill_support(&mut state, origin, "bedrock");
    let owner = state
        .entities
        .row(state.entities.slot_of(player).unwrap())
        .uuid;
    let arrow = state
        .registry
        .items
        .id_of(&Identifier::parse("minecraft:arrow").unwrap())
        .unwrap();
    let record = crate::projectiles::ProjectileState::new(
        crate::projectiles::ProjectileKind::Arrow,
        Some(owner),
        ItemStack::new(arrow, 1),
    );
    let projectile = crate::projectiles::launch(
        &mut state,
        record,
        [pos[0], pos[1] + 1.0, pos[2] + 1.0],
        [0.0, 0.0, 4.0],
    )
    .unwrap();
    run_tick(&mut state, &[]);
    assert_eq!(state.entities.pos(slot), origin, "bedrock plane landing");
    let enderman = state.entities.row(slot).uuid;
    let arrow_slot = state.entities.slot_of(projectile).unwrap();
    let record = state.entities.row(arrow_slot).projectile.as_ref().unwrap();
    assert!(
        record.hit.contains(&enderman),
        "arrow must have encountered the enderman"
    );
    assert!(
        state.entities.vel(arrow_slot)[2] > 0.0,
        "arrow must continue forward after the enderman contact"
    );
}

#[test]
fn enderman_projectile_is_immune_and_teleports_to_dry_solid_ground() {
    let (mut state, _, mob, slot, _) = fixture();
    let old = state.entities.pos(slot);
    state.merge_damage.push((
        slot,
        DamagePiece {
            physical: None,
            custom_armor: false,
            amount: 20.0,
            kind: DamageKind::Projectile,
            source: None,
        },
    ));
    let (output, _, _) = run_tick(&mut state, &[]);
    assert_eq!(state.entities.row(slot).health, 40.0);
    let new = state.entities.pos(slot);
    assert_ne!(new, old);
    assert!(
        new.iter()
            .zip(old)
            .map(|(a, b)| (a - b).powi(2))
            .sum::<f64>()
            <= 1024.0
    );
    assert!(!crate::conduit::water(&state, new));
    assert_eq!(
        state
            .world
            .block_at(new[0] as i32, new[1] as i32 - 1, new[2] as i32),
        Some(state.registry.states.stone)
    );
    assert!(output.changes.entities_appearance_changed.contains(&mob));
}

#[test]
fn enderman_arrow_continues_without_damage_or_consuming_ammunition() {
    for arm in ["teleport", "blocked", "miss"] {
        let (mut state, player, _, slot, pos) = fixture();
        if arm == "blocked" {
            // No full-cube support remains anywhere in the teleport scan, so
            // all 64 landing attempts are refused.
            for x in pos[0] as i32 - 31..=pos[0] as i32 + 31 {
                for z in pos[2] as i32 - 31..=pos[2] as i32 + 31 {
                    state.world.set_block(x, 200, z, state.registry.states.air);
                }
            }
            state.world.fold_overlay();
        }
        let enderman = state.entities.row(slot).uuid;
        let owner = state
            .entities
            .row(state.entities.slot_of(player).unwrap())
            .uuid;
        let arrow = state
            .registry
            .items
            .id_of(&Identifier::parse("minecraft:arrow").unwrap())
            .unwrap();
        let record = crate::projectiles::ProjectileState::new(
            crate::projectiles::ProjectileKind::Arrow,
            Some(owner),
            ItemStack::new(arrow, 1),
        );
        let launch_x = pos[0] + if arm == "miss" { 1.5 } else { 0.0 };
        let launch_z = pos[2] + 1.0;
        let projectile = crate::projectiles::launch(
            &mut state,
            record,
            [launch_x, pos[1] + 1.0, launch_z],
            [0.0, 0.0, 4.0],
        )
        .unwrap();
        let old = state.entities.pos(slot);
        run_tick(&mut state, &[]);
        assert_eq!(state.entities.row(slot).health, 40.0, "{arm}");
        if arm == "teleport" {
            assert_ne!(state.entities.pos(slot), old, "{arm}");
        } else {
            assert_eq!(
                [state.entities.pos(slot)[0], state.entities.pos(slot)[2]],
                [old[0], old[2]],
                "{arm}"
            );
        }
        let arrow_slot = state.entities.slot_of(projectile).unwrap();
        let impact = state.entities.pos(arrow_slot);
        let velocity = state.entities.vel(arrow_slot).map(|value| value / 20.0);
        {
            let record = state.entities.row(arrow_slot).projectile.as_ref().unwrap();
            assert_eq!(record.stack.count, 1, "{arm}");
            assert_eq!(record.hit.contains(&enderman), arm != "miss", "{arm}");
        }
        if arm == "miss" {
            assert!((impact[2] - (launch_z + 4.0)).abs() < 1e-9, "{arm}");
        } else {
            assert!(
                impact[2] > launch_z && impact[2] < launch_z + 4.0,
                "{arm}: {impact:?}"
            );
        }
        assert!((velocity[2] - 3.96).abs() < 1e-9, "{arm}: {velocity:?}");
        assert!((velocity[1] + 0.05).abs() < 1e-9, "{arm}: {velocity:?}");
        run_tick(&mut state, &[]);
        assert_eq!(state.entities.row(slot).health, 40.0, "{arm}");
        let after = state.entities.pos(arrow_slot);
        assert!((after[2] - impact[2] - 3.96).abs() < 1e-9, "{arm}");
        let velocity = state.entities.vel(arrow_slot).map(|value| value / 20.0);
        assert!((velocity[2] - 3.9204).abs() < 1e-9, "{arm}: {velocity:?}");
        assert!((velocity[1] + 0.0995).abs() < 1e-9, "{arm}: {velocity:?}");
    }
}

#[test]
fn enderman_water_and_exposed_rain_damage_and_teleport_but_roof_is_dry() {
    for rain in [false, true] {
        let (mut state, _, mob, slot, _) = fixture();
        let old = state.entities.pos(slot);
        if rain {
            state.weather = (crate::commands::Weather::Rain, 1000);
        } else {
            state.world.set_block(
                old[0] as i32,
                old[1] as i32,
                old[2] as i32,
                state.registry.states.water,
            );
        }
        let (output, _, _) = run_tick(&mut state, &[]);
        assert_eq!(state.entities.row(slot).health, 39.0);
        assert_ne!(state.entities.pos(slot), old);
        assert!(output.changes.entities_appearance_changed.contains(&mob));
    }
    let (mut state, _, _, slot, _) = fixture();
    let old = state.entities.pos(slot);
    state.weather = (crate::commands::Weather::Rain, 1000);
    state.world.set_block(
        old[0] as i32,
        205,
        old[2] as i32,
        state.registry.states.stone,
    );
    run_tick(&mut state, &[]);
    assert_eq!(state.entities.row(slot).health, 40.0);
    assert_eq!(state.entities.pos(slot), old);
}

#[test]
fn enderman_stare_aggro_pumpkin_range_and_occlusion() {
    for (pumpkin, blocked, far, expected) in [
        (false, false, false, true),
        (true, false, false, false),
        (false, true, false, false),
        (false, false, true, false),
    ] {
        let (mut state, player, mob, slot, pos) = fixture();
        if far {
            state
                .entities
                .set_pos(slot, [pos[0], pos[1], pos[2] + 65.0]);
        }
        if pumpkin {
            let pumpkin = state
                .registry
                .items
                .id_of(&Identifier::parse("minecraft:carved_pumpkin").unwrap())
                .unwrap();
            state.players.get_mut(&player).unwrap().inventory.slots[39] =
                ItemStack::new(pumpkin, 1);
        }
        if blocked {
            for y in 201..205 {
                state.world.set_block(
                    pos[0] as i32,
                    y,
                    pos[2] as i32 + 2,
                    state.registry.states.stone,
                );
            }
        }
        stare(&mut state, player, slot);
        let mut saw_change = false;
        for _ in 0..4 {
            let (output, _, _) = run_tick(&mut state, &[]);
            saw_change |= output.changes.entities_appearance_changed.contains(&mob);
        }
        assert_eq!(enderman::target(&state, slot).is_some(), expected);
        if expected {
            assert!(saw_change);
        } else {
            assert!(!saw_change);
        }
    }
}

fn checkpoint(state: &TickState, store: &mc_world::native::NativeStore) {
    use crate::dimensions::Dimension;
    use crate::native_checkpoint::{encode_entities, record, refresh_metadata};
    use mc_world::native::NativeCheckpoint;
    let tick = state.tick;
    let (_, captured, _) = crate::core::checkpoint_data_for(state, tick);
    let entities =
        encode_entities(Dimension::Overworld, &captured, &state.registry.items, tick).unwrap();
    let mut image = store.read_checkpoint().unwrap();
    let mut manifest: crate::journal::CheckpointManifest =
        serde_json::from_slice(&image.globals["checkpoint"].payload).unwrap();
    manifest.tick = tick;
    for child in manifest.dimensions.values_mut() {
        child.tick = tick;
    }
    image.globals.insert(
        "checkpoint".into(),
        record(tick, serde_json::to_vec(&manifest).unwrap()),
    );
    refresh_metadata(&mut image.globals, &manifest).unwrap();
    for global in image.globals.values_mut() {
        global.captured_tick = tick;
    }
    store
        .commit_checkpoint(
            NativeCheckpoint {
                tick,
                previous_tick: image.tick,
                chunks: &[],
                entities: &entities,
                players: &[],
                globals: &image.globals,
            },
            &state.registry.blocks,
            &state.registry.items,
        )
        .unwrap();
}

#[test]
fn enderman_anger_and_teleport_survive_wal_native_restart_and_anvil_export() {
    use crate::dimensions::Dimension;
    let (mut state, player, mob, slot, _) = fixture();
    let directory = tempfile::tempdir().unwrap();
    let config = crate::CoreConfig::new(directory.path().to_path_buf(), 42);
    let store = crate::native_checkpoint::tests::fixture_store(&config).unwrap();
    let uuid = state.entities.row(slot).uuid;
    let tick = state.tick;
    checkpoint(&state, &store);
    state.appearance_changed.clear();
    stare(&mut state, player, slot);
    let mut writer = crate::journal::JournalWriter::open_test(directory.path(), 1).unwrap();
    for _ in 0..4 {
        let (output, _, _) = run_tick(&mut state, &[]);
        let entries = crate::core::journal_entries_for_tick(&mut state, &output).unwrap();
        writer.append(output.tick, output.tick, &entries).unwrap();
    }
    let expected = state.entities.row(slot).special_mob.as_deref().cloned();
    assert!(matches!(expected, Some(Retained::Enderman { .. })));
    let old = state.entities.pos(slot);
    state.merge_damage.push((
        slot,
        DamagePiece {
            physical: None,
            custom_armor: false,
            amount: 20.0,
            kind: DamageKind::Projectile,
            source: None,
        },
    ));
    let (output, _, _) = run_tick(&mut state, &[]);
    let new = state.entities.pos(slot);
    assert_ne!(new, old);
    assert_eq!(state.entities.row(slot).health, 40.0);
    assert!(output.changes.entities_appearance_changed.contains(&mob));
    let entries = crate::core::journal_entries_for_tick(&mut state, &output).unwrap();
    writer.append(output.tick, output.tick, &entries).unwrap();
    writer.flush().unwrap();
    drop(writer);
    drop(store);
    let restored = crate::core::recover_dimension_state(&config, Dimension::Overworld).unwrap();
    let slot = restored.entities.slot_of_uuid(uuid).unwrap();
    assert_eq!(
        restored.entities.row(slot).special_mob.as_deref(),
        expected.as_ref()
    );
    assert_eq!(restored.entities.pos(slot), new);
    let store = crate::native_checkpoint::tests::fixture_store(&config).unwrap();
    checkpoint(&restored, &store);
    drop(store);
    drop(restored);
    let restored = crate::core::recover_dimension_state(&config, Dimension::Overworld).unwrap();
    let slot = restored.entities.slot_of_uuid(uuid).unwrap();
    assert_eq!(
        restored.entities.row(slot).special_mob.as_deref(),
        expected.as_ref()
    );
    assert_eq!(restored.entities.pos(slot), new);
    let (_, exported, _) = crate::core::checkpoint_data_for(&restored, tick);
    let path = directory.path().join("anvil");
    mc_world::anvil::entity_regions::write_entity_regions(
        &path,
        &restored.registry.items,
        &exported,
        tick.try_into().unwrap(),
    )
    .unwrap();
    let reread =
        mc_world::anvil::entity_regions::read_entity_regions(&path, &restored.registry.items)
            .unwrap();
    let record = reread
        .values()
        .flat_map(|chunk| &chunk.entities)
        .find(|record| record.uuid == uuid)
        .unwrap();
    assert_eq!(
        crate::special_mobs::persistence::from_record(record).unwrap(),
        expected
    );
}

#[test]
fn slime_split_children_are_journaled_and_export_size_name_and_persistence() {
    for name in ["slime", "magma_cube"] {
        for size in [1, 2, 4] {
            let (mut state, _, _, _, pos) = fixture();
            let type_id = state
                .registry
                .entity_types
                .id_of(&Identifier::parse(format!("minecraft:{name}")).unwrap())
                .unwrap();
            let parent = state.spawn_mob(type_id, pos, 1.0);
            let slot = state.entities.slot_of(parent).unwrap();
            crate::entity_loot::set_size(&mut state, slot, size, true);
            state.entities.row_mut(slot).persistent = true;
            std::sync::Arc::make_mut(&mut state.entities.row_mut(slot).appearance).custom_name =
                Some("split family".into());
            state.merge_damage.push((
                slot,
                DamagePiece {
                    physical: None,
                    custom_armor: false,
                    amount: 1000.0,
                    kind: DamageKind::Void,
                    source: None,
                },
            ));
            let (output, _, _) = run_tick(&mut state, &[]);
            let children: Vec<_> = output.changes.entities_spawned.iter().copied().filter(|id| {
                state.entities.slot_of(*id).is_some_and(|slot| matches!(state.entities.body(slot).kind, crate::entities::EntityKind::Mob { type_id: kind } if kind == type_id))
            }).collect();
            if size == 1 {
                assert!(children.is_empty());
                continue;
            }
            assert!((2..=4).contains(&children.len()));
            let entries = crate::core::journal_entries_for_tick(&mut state, &output).unwrap();
            let replay = crate::journal::replay_batches(
                crate::journal::Replay::default(),
                &[(0, output.tick, entries)],
            );
            assert!(!replay.entities.contains_key(&parent.0));
            for child in &children {
                let image = &replay.entities[&child.0];
                assert_eq!(image.state.loot.slime_size, Some(size / 2));
                assert!(image.state.persistent);
                assert_eq!(
                    image.appearance.custom_name.as_deref(),
                    Some("split family")
                );
            }
            let (_, captured, _) = crate::core::checkpoint_data_for(&state, output.tick);
            let dir = tempfile::tempdir().unwrap();
            let config = crate::CoreConfig::new(dir.path().to_path_buf(), 42);
            let store = crate::native_checkpoint::tests::fixture_store(&config).unwrap();
            checkpoint(&state, &store);
            drop(store);
            let restored = crate::core::recover_dimension_state(
                &config,
                crate::dimensions::Dimension::Overworld,
            )
            .unwrap();
            for child in &children {
                let uuid = state
                    .entities
                    .row(state.entities.slot_of(*child).unwrap())
                    .uuid;
                let row = restored
                    .entities
                    .row(restored.entities.slot_of_uuid(uuid).unwrap());
                assert_eq!(row.loot.slime_size, Some(size / 2));
                assert!(row.persistent);
                assert_eq!(row.appearance.custom_name.as_deref(), Some("split family"));
            }
            mc_world::anvil::entity_regions::write_entity_regions(
                dir.path(),
                &state.registry.items,
                &captured,
                output.tick.try_into().unwrap(),
            )
            .unwrap();
            let recovered = mc_world::anvil::entity_regions::read_entity_regions(
                dir.path(),
                &state.registry.items,
            )
            .unwrap();
            let records: Vec<_> = recovered
                .values()
                .flat_map(|chunk| &chunk.entities)
                .filter(|entity| entity.id == format!("minecraft:{name}"))
                .collect();
            assert_eq!(records.len(), children.len());
            for record in records {
                let fields =
                    mc_data::entity_nbt::entity_to_fields(&state.registry.items, record).unwrap();
                assert!(fields.contains(&(
                    "CustomName".into(),
                    mc_nbt::Tag::String("split family".into())
                )));
                assert!(
                    fields.contains(&("Size".into(), mc_nbt::Tag::Int(i32::from(size / 2) - 1)))
                );
                assert!(fields.contains(&("PersistenceRequired".into(), mc_nbt::Tag::Byte(1))));
            }
        }
    }
}

#[test]
fn enderman_is_neutral_until_stared_at_then_commits_melee_attacks() {
    for provoke in [false, true] {
        let (mut state, player, _, slot, pos) = fixture();
        state.entities.set_pos(slot, [pos[0], pos[1], pos[2] + 1.0]);
        let actor = state.entities.slot_of(player).unwrap();
        state.entities.row_mut(actor).protected_until = 0;
        if provoke {
            stare(&mut state, player, slot);
        }
        for _ in 0..6 {
            run_tick(&mut state, &[]);
        }
        assert_eq!(state.entities.row(actor).health < 20.0, provoke);
    }
}

fn extra_flag(state: &TickState, slot: EntitySlot, index: u8) -> Option<bool> {
    use mc_data::entity_data_value::EntityDataValue;
    state
        .entities
        .row(slot)
        .appearance
        .extra
        .iter()
        .find(|(at, _)| *at == index)
        .and_then(|(_, value)| match value {
            EntityDataValue::Boolean(value) => Some(*value),
            _ => None,
        })
}

fn event_counts(output: &crate::boundary::TickOutput, mob: EntityId) -> (usize, usize) {
    let mut statuses = 0;
    let mut sounds = 0;
    for event in &output.changes.entity_events {
        match *event {
            EntityEvent::Status { entity, event: 46 } if entity == mob => statuses += 1,
            EntityEvent::Sound { entity, sound, .. }
                if entity == mob && sound == "minecraft:entity.enderman.teleport" =>
            {
                sounds += 1
            }
            _ => {}
        }
    }
    (statuses, sounds)
}

#[test]
fn enderman_teleport_publishes_status_46_world_2018_and_destination_sounds() {
    let (mut state, _, mob, slot, _) = fixture();
    state.dimension = crate::dimensions::Dimension::Nether;
    let origin = state.entities.pos(slot);
    assert!(enderman::teleport(&mut state, slot));
    let dest = state.entities.pos(slot);
    let (output, _, _) = run_tick(&mut state, &[]);
    assert_eq!(event_counts(&output, mob), (1, 2));
    let origin_block = origin.map(|value| value.floor() as i32);
    let dest_block = dest.map(|value| value.floor() as i32);
    let deltas =
        [0, 1, 2].map(|axis| (dest_block[axis] - origin_block[axis]).clamp(-127, 127) + 127);
    let packed = ((deltas[0] & 255) << 16) | ((deltas[1] & 255) << 8) | (deltas[2] & 255);
    let world: Vec<_> = output
        .changes
        .mining_effects
        .iter()
        .filter(|effect| effect.event == 2018)
        .collect();
    assert_eq!(world.len(), 1);
    assert_eq!(world[0].position.x, origin_block[0]);
    assert_eq!(world[0].position.y, origin_block[1]);
    assert_eq!(world[0].position.z, origin_block[2]);
    assert_eq!(world[0].data, packed);
    assert_eq!(world[0].except, None);
    let sounds: Vec<_> = output
        .changes
        .entity_events
        .iter()
        .filter_map(|event| match *event {
            EntityEvent::Sound {
                entity,
                sound,
                position,
                source,
                volume,
                pitch,
                ..
            } if entity == mob && sound == "minecraft:entity.enderman.teleport" => {
                Some((position, source, volume, pitch))
            }
            _ => None,
        })
        .collect();
    assert_eq!(sounds.len(), 2);
    for (position, source, volume, pitch) in sounds {
        assert_eq!(position, dest);
        assert_eq!(source, 5);
        assert_eq!(volume, 1.0);
        assert_eq!(pitch, 1.0);
    }
}

#[test]
fn enderman_failed_or_silent_teleport_omits_teleport_cues() {
    let (mut state, _, mob, slot, _) = fixture();
    let origin = state.entities.pos(slot);
    fill_support(&mut state, origin, "air");
    assert!(!enderman::teleport(&mut state, slot));
    let (output, _, _) = run_tick(&mut state, &[]);
    assert_eq!(event_counts(&output, mob), (0, 0));
    assert!(
        !output
            .changes
            .mining_effects
            .iter()
            .any(|effect| effect.event == 2018)
    );

    let (mut state, _, mob, slot, _) = fixture();
    let mut opaque = Vec::new();
    mc_nbt::write_named(
        &mut opaque,
        "",
        &mc_nbt::Tag::Compound(vec![("Silent".into(), mc_nbt::Tag::Byte(1))]),
    )
    .unwrap();
    state.entities.row_mut(slot).opaque_entity_fields = opaque;
    assert!(enderman::teleport(&mut state, slot));
    let (output, _, _) = run_tick(&mut state, &[]);
    assert_eq!(event_counts(&output, mob), (1, 0));
    assert!(
        !output
            .changes
            .mining_effects
            .iter()
            .any(|effect| effect.event == 2018)
    );
}

#[test]
fn enderman_pending_stare_delay_metadata_and_interruption() {
    let (mut state, player, _, slot, _) = fixture();
    stare(&mut state, player, slot);
    let (_, _, _) = run_tick(&mut state, &[]);
    assert!(enderman::target(&state, slot).is_none());
    assert_eq!(extra_flag(&state, slot, 18), Some(true));
    assert_ne!(extra_flag(&state, slot, 17), Some(true));
    for _ in 0..2 {
        run_tick(&mut state, &[]);
        assert!(enderman::target(&state, slot).is_none());
        assert_ne!(extra_flag(&state, slot, 17), Some(true));
    }
    run_tick(&mut state, &[]);
    assert_eq!(enderman::target(&state, slot), Some(player));
    assert_eq!(extra_flag(&state, slot, 17), Some(true));
    assert_eq!(extra_flag(&state, slot, 18), Some(true));

    let (mut state, player, _, slot, _) = fixture();
    stare(&mut state, player, slot);
    run_tick(&mut state, &[]);
    assert_eq!(extra_flag(&state, slot, 18), Some(true));
    let actor = state.entities.slot_of(player).unwrap();
    state.entities.set_rot(actor, 180.0, 0.0);
    run_tick(&mut state, &[]);
    assert!(enderman::target(&state, slot).is_none());
    assert_ne!(extra_flag(&state, slot, 18), Some(true));
    assert_ne!(extra_flag(&state, slot, 17), Some(true));
    for _ in 0..4 {
        run_tick(&mut state, &[]);
        assert!(enderman::target(&state, slot).is_none());
        assert_ne!(extra_flag(&state, slot, 17), Some(true));
    }
}

#[test]
fn enderman_sustained_close_gaze_teleports_with_visible_cues() {
    let (mut state, player, mob, slot, pos) = fixture();
    state.entities.set_pos(slot, [pos[0], pos[1], pos[2] + 3.0]);
    stare(&mut state, player, slot);
    let mut teleported = false;
    for tick in 1..=16u32 {
        let before = state.entities.pos(slot);
        let (output, _, _) = run_tick(&mut state, &[]);
        let (statuses, sounds) = event_counts(&output, mob);
        let worlds = output
            .changes
            .mining_effects
            .iter()
            .filter(|effect| effect.event == 2018)
            .count();
        if tick < 4 {
            assert!(enderman::target(&state, slot).is_none());
            assert_eq!((statuses, sounds, worlds), (0, 0, 0));
        }
        if tick == 4 {
            assert_eq!(enderman::target(&state, slot), Some(player));
            assert_eq!((statuses, sounds, worlds), (0, 0, 0));
        }
        if statuses != 0 {
            assert_eq!(statuses, 1);
            assert_eq!(sounds, 2);
            assert_eq!(worlds, 1);
            assert_ne!(state.entities.pos(slot), before);
            teleported = true;
            break;
        }
    }
    assert!(
        teleported,
        "sustained close gaze must trigger a visible teleport"
    );
}
