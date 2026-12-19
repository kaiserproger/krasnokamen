use super::*;
use crate::boundary::PlayerInput;
use crate::dimensions::Dimension;
use crate::journal::{JournalWriter, Replay, replay_batches};
use crate::tick::run_tick;
use mc_domain::ConnectionId;
use std::sync::Arc;

#[path = "pillar_tests.rs"]
mod pillar_tests;

fn state() -> TickState {
    arena(42, None)
}

fn arena(seed: i64, root: Option<&std::path::Path>) -> TickState {
    let registry = Arc::new(crate::registry::CoreRegistry::load(None).unwrap());
    let generator =
        Arc::new(mc_worldgen::EndGenerator::try_new(seed, Arc::clone(&registry.blocks)).unwrap());
    let air = mc_world::BlockStateId(registry.states.air);
    let world = if let Some(dir) = root {
        crate::world::ChunkWorld::new_native(
            seed,
            crate::world::world_tests::native_store(dir, &registry),
            crate::native_checkpoint::dimension_id(Dimension::End),
            generator,
            &registry,
            air,
            [0, 70, 0],
            Dimension::End.geometry(),
        )
    } else {
        crate::world::ChunkWorld::in_dimension(
            seed,
            Dimension::End,
            generator,
            &registry,
            air,
            [0, 70, 0],
        )
    };
    let mut state = TickState::new(registry, world, 0, 4096);
    state.dimension = Dimension::End;
    state.gamerules.insert("spawn_mobs".into(), "false".into());
    let want = (-4..=4)
        .flat_map(|x| (-4..=4).map(move |z| (mc_world::ChunkPos { x, z }, 0)))
        .collect();
    state.world.ensure_blocking(&want);
    state
}
fn fighter() -> PlayerInput {
    PlayerInput::Join {
        connection: ConnectionId(1),
        uuid: Uuid::from_u128(12345),
        name: "fighter".into(),
        permission_level: 0,
    }
}
fn join(state: &mut TickState) {
    run_tick(state, &[fighter()]);
}
fn running() -> TickState {
    let mut s = state();
    join(&mut s);
    s
}
fn full_restore(source: &TickState) -> TickState {
    let mut target = state();
    target.tick = source.tick;
    target.end_fight =
        serde_json::from_slice(&serde_json::to_vec(&source.end_fight).unwrap()).unwrap();
    let (_, chunks, _) = crate::core::checkpoint_data_for(source, source.tick);
    for chunk in chunks.values() {
        for record in &chunk.entities {
            let id = record.wire_id;
            let type_id = type_id(source, &record.id);
            let slot = source.entities.slot_of_uuid(record.uuid).unwrap();
            let row = source.entities.row(slot);
            let image = crate::journal::ReplayEntity {
                uuid: record.uuid.to_string(),
                type_id,
                pos: record.pos,
                vel: record.motion.map(|v| v * 20.0),
                yaw: record.yaw,
                pitch: record.pitch,
                ground: record.on_ground,
                health: record.health,
                alive: true,
                age: row.age,
                breed_cooldown: row.breed_cooldown,
                pickup_delay: source.entities.body(slot).pickup_delay,
                item: None,
                appearance: crate::journal::EntityAppearanceImage::from(row.appearance.as_ref()),
                active_effects: row.active_effects.clone(),
                villager: None,
                state: crate::journal::EntityStateImage::from_row(source.entities.body(slot), row),
                projectile: row.projectile.clone(),
                tick: source.tick,
            };
            crate::core::restore_entity(&mut target, id, &image).unwrap();
        }
    }
    restore(&mut target).unwrap();
    crate::dimensions::validate_identity(&mut target).unwrap();
    target
}
#[test]
fn first_entry_spawns_once_and_builds_ten_crystals_two_cages() {
    let mut s = running();
    assert!(s.end_fight.initialized);
    assert_eq!(s.end_fight.crystals.len(), 10);
    let uuid = s.end_fight.dragon_uuid.unwrap();
    for _ in 0..3 {
        run_tick(&mut s, &[]);
    }
    assert_eq!(s.end_fight.dragon_uuid, Some(uuid));
    assert_eq!(
        s.entities
            .slots()
            .filter(|slot| is_dragon(&s, *slot))
            .count(),
        1
    );
    let mut guarded = 0;
    for index in 0..10 {
        let [x, y, z] = pillars::position(&s, index);
        let x = x.floor() as i32;
        let y = y as i32 - 1;
        let z = z.floor() as i32;
        assert_eq!(
            s.registry
                .blocks
                .by_id(mc_world::BlockStateId(s.world.block_at(x, y, z).unwrap()))
                .unwrap()
                .block
                .id
                .path(),
            "bedrock"
        );
        if s.registry
            .blocks
            .by_id(mc_world::BlockStateId(
                s.world.block_at(x - 2, y + 2, z).unwrap(),
            ))
            .unwrap()
            .block
            .id
            .path()
            == "iron_bars"
        {
            guarded += 1;
        }
    }
    assert_eq!(guarded, 2);
}
#[test]
fn respawn_waits_for_missing_corner_then_rebuilds_once() {
    // The east spike's 21x21 rebuild reaches this chunk, but neither of
    // the two opposite corners previously sampled lies inside it.
    let directory = tempfile::tempdir().unwrap();
    let mut s = arena(42, Some(directory.path()));
    s.world.flush_dirty(&Default::default()).unwrap();
    let missing = mc_world::ChunkPos { x: 3, z: -1 };
    let mut want: rustc_hash::FxHashMap<_, _> =
        s.world.chunks().map(|chunk| (chunk.pos, 0)).collect();
    want.remove(&missing);
    assert_eq!(s.world.evict_outside(&want), [missing]);
    assert!(!s.world.has_chunk(missing.x, missing.z));

    // A restored fight can resume on the very tick of a rebuild, before
    // the arena ticket has finished admitting all its chunks.
    let position = pillars::position(&s, 0);
    let crystal = type_id(&s, "minecraft:end_crystal");
    let old = s.spawn_mob(crystal, position, 1.0);
    for [x, z] in [[0, -3], [3, 0], [0, 3], [-3, 0]] {
        s.spawn_mob(crystal, [f64::from(x) + 0.5, 65.0, f64::from(z) + 0.5], 1.0);
    }
    s.end_fight.dragon_killed = true;
    restore(&mut s).unwrap();
    try_respawn(&mut s, &mut ChangeSet::default());
    let ritual = s.end_fight.respawn.as_mut().unwrap();
    ritual.stage = 2;
    ritual.time = 39;
    let before = s.end_fight.clone();
    let step = |s: &mut TickState| {
        let mut changes = ChangeSet::default();
        respawn_effects(s, &mut changes);
        respawn_tick(s, &mut changes);
        changes
    };
    let pending = step(&mut s);
    assert_eq!(
        (
            pending.blocks.len(),
            pending.entities_removed.len(),
            pending.entities_spawned.len(),
            s.end_fight.respawn.as_ref().unwrap().time,
        ),
        (0, 0, 0, 39),
        "partial rebuild during admission"
    );
    assert_eq!(s.end_fight, before);
    assert!(!s.world.has_chunk(missing.x, missing.z));

    want.insert(missing, 0);
    assert_eq!(s.world.ensure(&want), [missing]);
    assert!(s.world.has_chunk(missing.x, missing.z));
    let admitted = step(&mut s);
    assert_eq!(admitted.entities_removed, [old]);
    let [new] = admitted.entities_spawned[..] else {
        panic!("expected one replacement crystal");
    };
    assert_eq!(s.entities.pos(s.entities.slot_of(new).unwrap()), position);
    assert_eq!(s.end_fight.respawn.as_ref().unwrap().time, 40);
    let next = step(&mut s);
    assert!(next.blocks.is_empty());
    assert!(next.entities_spawned.is_empty() && next.entities_removed.is_empty());
    assert_eq!(s.end_fight.respawn.as_ref().unwrap().time, 41);
}

#[test]
fn multipart_damage_routes_head_and_reduces_body_and_reserves_ids() {
    let mut s = running();
    let slot = dragon_slot(&s).unwrap();
    let id = s.entities.body(slot).id;
    assert!(s.entities.wire_id_high_water() >= id.0 + 8);
    for offset in 1..=8 {
        assert!(part_bounds(&s, EntityId(id.0 + offset)).is_some());
    }
    let actor = s.connections.entity_of(ConnectionId(1)).unwrap();
    let mut intents = vec![Intent {
        actor,
        seq: 0,
        kind: IntentKind::DamageEntity {
            target: EntityId(id.0 + 3),
            amount: 20.0,
            kind: mc_survival::DamageKind::Melee,
            source: Some(crate::intent::DamageSource::Melee {
                attacker: actor,
                position: [0.0; 3],
                yaw: 0.0,
                bonus_knockback: 0.0,
                sweep: false,
                fire_ticks: 0,
                bane_ticks: 0,
            }),
        },
        footprint: Footprint {
            entity_writes: vec![EntityId(id.0 + 3)],
            ..Default::default()
        },
    }];
    s.merge(&mut intents);
    assert_eq!(s.merge_damage[0].1.amount, 6.0);
    let (deaths, _, _, _) = s.commit_merge_effects();
    assert!(deaths.is_empty());
    assert_eq!(s.entities.row(slot).health, 194.0);
}
#[test]
fn mid_fight_native_checkpoint_and_wal_restart_keep_phase_target_and_position() {
    let mut s = running();
    let slot = dragon_slot(&s).unwrap();
    s.end_fight.phase = Phase::Charging;
    s.end_fight.phase_ticks = 7;
    s.end_fight.fly_target = [18.0, 90.0, 3.0];
    s.end_fight.target = Some(Uuid::from_u128(12345));
    s.entities.set_pos(slot, [12.0, 91.0, 2.0]);
    let directory = tempfile::tempdir().unwrap();
    native_fixture(&s, directory.path());
    assert_eq!(
        crate::native_checkpoint::tests::read_manifest(&config(directory.path()))
            .unwrap()
            .dimensions[&Dimension::End]
            .end_fight
            .as_ref()
            .unwrap(),
        &s.end_fight,
    );
    let mut restored = full_restore(&s);
    assert_eq!(restored.end_fight, s.end_fight);
    let (out, _, _) = run_tick(&mut s, &[]);
    let entries = crate::core::journal_entries_for_tick(&mut s, &out).unwrap();
    let wal = directory.path().join("journal");
    let mut writer = JournalWriter::open_test(directory.path(), 1).unwrap();
    writer.append(1, out.tick, &entries).unwrap();
    writer.flush().unwrap();
    let base = Replay {
        end_fight: Some(restored.end_fight.clone()),
        ..Default::default()
    };
    let replay = replay_batches(
        base,
        &crate::journal::read_complete_batches_after_test(&wal, 0).unwrap(),
    );
    restored.end_fight = replay.end_fight.unwrap();
    assert_eq!(restored.end_fight, s.end_fight);
    let id = s.entities.body(slot).id.0;
    assert_eq!(replay.entities[&id].pos, s.entities.pos(slot));
}
#[test]
fn corrupt_fight_records_fail_closed_with_field_diagnostics() {
    let s = running();
    let mut json = serde_json::to_value(&s.end_fight).unwrap();
    json["gateways"] = serde_json::json!([1, 1]);
    assert!(
        serde_json::from_value::<Fight>(json)
            .unwrap_err()
            .to_string()
            .contains("duplicate index")
    );
    let mut fight = s.end_fight.clone();
    fight.crystals.push(fight.crystals[0].clone());
    assert!(
        fight
            .validate()
            .unwrap_err()
            .contains("duplicate crystal UUID")
    );
    let mut timed = s.end_fight.clone();
    timed.dragon_killed = true;
    timed.respawn = Some(Respawn {
        crystals: timed.crystals[..4]
            .iter()
            .map(|c| c.uuid)
            .collect::<Vec<_>>()
            .try_into()
            .unwrap(),
        stage: 0,
        time: 1,
    });
    assert!(
        timed
            .validate()
            .unwrap_err()
            .contains("invalid respawn stage/time")
    );
    let mut broken = s.end_fight.clone();
    broken.dragon_uuid = Some(Uuid::nil());
    let mut restored = state();
    restored.end_fight = broken;
    assert!(restore(&mut restored).unwrap_err().to_string().contains(
        "DragonFight.dragon_uuid 00000000-0000-0000-0000-000000000000: missing retained entity"
    ));
}
#[test]
fn death_restart_awards_exactly_once_activates_exit_egg_and_gateway() {
    let mut s = running();
    let slot = dragon_slot(&s).unwrap();
    begin_death(&mut s, slot);
    s.end_fight.death_ticks = 149;
    let mut total = 0;
    for _ in 150..=175 {
        let mut changes = ChangeSet::default();
        death_tick(&mut s, &mut changes, slot);
        total += changes.entities_spawned.len();
    }
    assert!(total > 0);
    assert_eq!(xp(&s), 4800);
    let mut restarted = full_restore(&s);
    let slot = dragon_slot(&restarted).unwrap();
    for _ in 176..=200 {
        death_tick(&mut restarted, &mut ChangeSet::default(), slot);
    }
    assert_eq!(xp(&restarted), 12000);
    assert!(restarted.end_fight.dragon_killed);
    assert!(restarted.end_fight.previously_killed);
    assert_eq!(restarted.end_fight.gateways.len(), 19);
    let [x, y, z] = restarted.end_fight.exit_portal;
    assert_eq!(
        restarted
            .registry
            .blocks
            .by_id(mc_world::BlockStateId(
                restarted.world.block_at(x, y + 4, z).unwrap()
            ))
            .unwrap()
            .block
            .id
            .path(),
        "dragon_egg"
    );
    assert!(
        restarted
            .entities
            .slots()
            .all(|slot| !is_dragon(&restarted, slot))
    );
}

#[test]
fn death_animation_does_not_clone_unchanged_dragon_appearance() {
    let mut s = running();
    let slot = dragon_slot(&s).unwrap();
    begin_death(&mut s, slot);
    death_tick(&mut s, &mut ChangeSet::default(), slot);
    let appearance = Arc::clone(&s.entities.row(slot).appearance);
    for tick in 2..=5 {
        death_tick(&mut s, &mut ChangeSet::default(), slot);
        assert!(
            Arc::ptr_eq(&appearance, &s.entities.row(slot).appearance),
            "unchanged phase metadata must keep the published appearance allocation on death tick {tick}"
        );
    }
}

#[test]
fn respawn_requires_four_crystals_and_survives_each_stage_restart() {
    let mut s = running();
    let slot = dragon_slot(&s).unwrap();
    begin_death(&mut s, slot);
    s.end_fight.death_ticks = 199;
    death_tick(&mut s, &mut ChangeSet::default(), slot);
    let [x, y, z] = s.end_fight.exit_portal;
    for [dx, dz] in [[0, -2], [2, 0], [0, 2], [-2, 0]] {
        let position = [
            f64::from(x + dx) + 0.5,
            f64::from(y + 1),
            f64::from(z + dz) + 0.5,
        ];
        let id = s.spawn_mob(type_id(&s, "minecraft:end_crystal"), position, 1.0);
        let slot = s.entities.slot_of(id).unwrap();
        s.end_fight.crystals.push(Crystal {
            uuid: s.entities.row(slot).uuid,
            position,
            pillar: None,
            beam: None,
            invulnerable: false,
        });
        try_respawn(&mut s, &mut ChangeSet::default());
        if dx != -2 {
            assert!(s.end_fight.respawn.is_none());
        }
    }
    assert!(s.end_fight.respawn.is_some());
    for _ in 0..604 {
        respawn_effects(&mut s, &mut ChangeSet::default());
        respawn_tick(&mut s, &mut ChangeSet::default());
        if s.end_fight.respawn.as_ref().is_some_and(|r| r.time == 1) {
            let directory = tempfile::tempdir().unwrap();
            native_fixture(&s, directory.path());
            let core = crate::Core::open(config(directory.path())).unwrap();
            assert!(core.checkpoint());
            core.shutdown();
            let manifest =
                crate::native_checkpoint::tests::read_manifest(&config(directory.path())).unwrap();
            assert_eq!(
                manifest.dimensions[&Dimension::End]
                    .end_fight
                    .as_ref()
                    .unwrap()
                    .respawn,
                s.end_fight.respawn
            );
            s = full_restore(&s);
        }
    }
    assert!(s.end_fight.respawn.is_none());
    assert!(!s.end_fight.dragon_killed);
    assert_eq!(s.end_fight.crystals.len(), 10);
    assert_eq!(s.end_fight.gateways.len(), 19);
    assert_eq!(
        s.entities
            .slots()
            .filter(|slot| is_dragon(&s, *slot))
            .count(),
        1
    );
    let before = xp(&s);
    let slot = dragon_slot(&s).unwrap();
    begin_death(&mut s, slot);
    for _ in 0..200 {
        death_tick(&mut s, &mut ChangeSet::default(), slot);
    }
    assert_eq!(xp(&s) - before, 500);
    assert_eq!(s.end_fight.gateways.len(), 18);
}

fn xp(state: &TickState) -> i32 {
    state
        .entities
        .slots()
        .filter_map(|s| state.entities.row(s).appearance.experience_orb)
        .map(|(value, count)| value * count)
        .sum()
}
fn native_fixture(state: &TickState, root: &std::path::Path) {
    let config = config(root);
    let store = crate::native_checkpoint::tests::fixture_store(&config).unwrap();
    let mut image = store.read_checkpoint().unwrap();
    let mut manifest: crate::journal::CheckpointManifest =
        serde_json::from_slice(&image.globals["checkpoint"].payload).unwrap();
    let tick = state.tick.max(1);
    manifest.tick = tick;
    for child in manifest.dimensions.values_mut() {
        child.tick = tick;
    }
    manifest
        .dimensions
        .get_mut(&Dimension::End)
        .unwrap()
        .end_fight = Some(state.end_fight.clone());
    let (_, entities, _) = crate::core::checkpoint_data_for(state, tick);
    let entities = crate::native_checkpoint::encode_entities(
        Dimension::End,
        &entities,
        &state.registry.items,
        tick,
    )
    .unwrap();
    for global in image.globals.values_mut() {
        global.captured_tick = tick;
    }
    image.globals.insert(
        "checkpoint".into(),
        crate::native_checkpoint::record(tick, serde_json::to_vec(&manifest).unwrap()),
    );
    store
        .commit_checkpoint(
            mc_world::native::NativeCheckpoint {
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
fn config(root: &std::path::Path) -> crate::config::CoreConfig {
    let mut config = crate::config::CoreConfig::new(root.to_owned(), 42);
    config.view_distance = 1;
    config.simulation_distance = 0;
    config.checkpoint_every_ticks = u64::MAX;
    config.journal_fsync_every_batches = 1;
    config
}
#[test]
fn peaceful_end_checkpoint_reopens_with_the_same_dragon() {
    let mut s = running();
    let uuid = s.end_fight.dragon_uuid.unwrap();
    s.difficulty = mc_survival::Difficulty::Peaceful;
    run_tick(&mut s, &[]);
    let directory = tempfile::tempdir().unwrap();
    native_fixture(&s, directory.path());
    let core = crate::Core::open(config(directory.path())).unwrap();
    core.shutdown();
    assert_eq!(s.end_fight.dragon_uuid, Some(uuid));
    assert!(s.entities.slot_of_uuid(uuid).is_some());
    let core = crate::Core::open(config(directory.path())).unwrap();
    core.shutdown();
}
#[test]
fn checkpoint_reopens_live_and_dead_dragon_fights() {
    for killed in [false, true] {
        let mut state = running();
        let uuid = state.end_fight.dragon_uuid.unwrap();
        if killed {
            let slot = dragon_slot(&state).unwrap();
            begin_death(&mut state, slot);
            for _ in 0..200 {
                death_tick(&mut state, &mut ChangeSet::default(), slot);
            }
        } else {
            state.difficulty = mc_survival::Difficulty::Peaceful;
            run_tick(&mut state, &[]);
        }
        let directory = tempfile::tempdir().unwrap();
        native_fixture(&state, directory.path());
        drop(state);
        let config = config(directory.path());
        let core = crate::Core::open(config.clone()).unwrap();
        assert!(core.checkpoint());
        core.shutdown();
        let restored = crate::core::recover_dimension_state(&config, Dimension::End).unwrap();
        assert_eq!(restored.end_fight.dragon_killed, killed);
        if killed {
            assert_eq!(restored.end_fight.dragon_uuid, None);
            assert!(restored.entities.slot_of_uuid(uuid).is_none());
        } else {
            assert_eq!(restored.end_fight.dragon_uuid, Some(uuid));
            assert!(restored.entities.slot_of_uuid(uuid).is_some());
        }
    }
}

#[test]
fn native_metadata_uses_measured_26_1_keys_and_rejects_malformed_phase_beam() {
    let mut s = running();
    let slot = dragon_slot(&s).unwrap();
    s.end_fight.phase = Phase::Strafing;
    s.end_fight.death_ticks = 0;
    let fields = entity_fields(&s, slot);
    assert!(fields.contains(&("DragonPhase".into(), mc_nbt::Tag::Int(1))));
    let mut record = mc_data::entity_nbt::VanillaEntity {
        id: "minecraft:ender_dragon".into(),
        extra_fields: vec![("DragonPhase".into(), mc_nbt::Tag::Int(99))],
        ..Default::default()
    };
    assert!(
        native_appearance(&record, &mut Default::default())
            .unwrap_err()
            .contains("DragonPhase")
    );
    record.id = "minecraft:end_crystal".into();
    record.extra_fields = vec![("beam_target".into(), mc_nbt::Tag::IntArray(vec![1, 2]))];
    assert!(
        native_appearance(&record, &mut Default::default())
            .unwrap_err()
            .contains("beam_target")
    );
    let mut nbt = persistence::to_nbt(&s.end_fight);
    let mc_nbt::Tag::Compound(root) = &mut nbt else {
        unreachable!()
    };
    let mc_nbt::Tag::Compound(data) = &mut root.iter_mut().find(|(k, _)| k == "data").unwrap().1
    else {
        unreachable!()
    };
    *data
        .iter_mut()
        .find(|(k, _)| k == "needs_state_scanning")
        .unwrap() = ("needs_state_scanning".into(), mc_nbt::Tag::Byte(1));
    assert!(
        persistence::from_nbt(&nbt)
            .unwrap_err()
            .contains("native fields disagree")
    );
}
#[test]
fn interrupted_wal_death_award_reopens_native_checkpoint_without_duplicate_xp() {
    let mut s = running();
    let slot = dragon_slot(&s).unwrap();
    begin_death(&mut s, slot);
    s.end_fight.death_ticks = 149;
    let directory = tempfile::tempdir().unwrap();
    native_fixture(&s, directory.path());
    drop(s);
    let cfg = config(directory.path());
    let core = crate::Core::open(cfg.clone()).unwrap();
    // Empty server ticks advance the End's atmosphere but not its fight.
    // Let the checkpoint diverge from the original arena deterministically.
    let mut live = core.subscribe();
    for _ in 0..3 {
        live.blocking_recv().unwrap();
    }
    assert!(core.checkpoint());
    core.shutdown();
    drop(core);
    // Recover through the same identity fence as Core::open. A dimension
    // alone has not reserved the boss's eight multipart IDs for the next join.
    let mut s = {
        let registry = Arc::new(crate::native_checkpoint::recovery_registry(&cfg).unwrap());
        let store = crate::native_checkpoint::tests::fixture_store(&cfg).unwrap();
        let (mut root, _, _) =
            crate::core::recover_tick_state(&cfg, &registry, &store, false, None, None).unwrap();
        *root.other_dimensions.remove(&Dimension::End).unwrap()
    };
    assert_eq!(s.end_fight.death_ticks, 149);
    let child_end = s.entities.body(dragon_slot(&s).unwrap()).id.0 + 8;
    assert!(s.entities.wire_id_high_water() >= child_end);
    let start = s.world.hydro.atmosphere.step;
    assert!(start >= 3, "empty ticks must precede the interrupted tail");
    let mut writer = JournalWriter::open_test(directory.path(), 1).unwrap();
    let join = [fighter()];
    for i in 0..6 {
        let (out, _, _) = run_tick(&mut s, if i == 0 { &join } else { &[] });
        let entries = crate::core::journal_entries_for_tick(&mut s, &out).unwrap();
        writer
            .append(
                out.tick,
                out.tick,
                &[crate::journal::JournalEntry::Dimension {
                    dimension: Dimension::End,
                    entries,
                }],
            )
            .unwrap();
    }
    writer.flush().unwrap();
    drop(writer);
    assert_eq!(s.end_fight.death_ticks, 155);
    assert_eq!(s.world.hydro.atmosphere.step, start + 6);
    assert_eq!(xp(&s), 960);
    drop(s);
    // A process interruption leaves an unpublished temporary batch, never a
    // valid post-image. Recovery must retain the six complete atomic batches.
    std::fs::write(
        directory.path().join("journal/interrupted.tmp"),
        b"{partial",
    )
    .unwrap();
    for _ in 0..2 {
        let core = crate::Core::open(config(directory.path())).unwrap();
        let mut receiver = core.subscribe();
        let out = receiver.blocking_recv().unwrap();
        let end = out.in_dimension(Dimension::End).unwrap();
        let actual: i32 = end
            .snapshot
            .entities
            .iter()
            .filter_map(|e| e.appearance.experience_orb)
            .map(|(v, n)| v * n)
            .sum();
        assert_eq!(actual, 960);
        assert_eq!(
            end.snapshot
                .entities
                .iter()
                .filter(|e| dragon_type(e.type_id))
                .count(),
            1
        );
        assert!(core.checkpoint());
        core.shutdown();
        let manifest =
            crate::native_checkpoint::tests::read_manifest(&config(directory.path())).unwrap();
        assert_eq!(
            manifest.dimensions[&Dimension::End]
                .end_fight
                .as_ref()
                .unwrap()
                .death_ticks,
            155
        );
    }
}

#[test]
fn restored_ritual_crystal_loss_aborts_and_reactivates_exit_portal() {
    let mut s = running();
    let slot = dragon_slot(&s).unwrap();
    begin_death(&mut s, slot);
    s.end_fight.death_ticks = 199;
    death_tick(&mut s, &mut ChangeSet::default(), slot);
    let [x, y, z] = s.end_fight.exit_portal;
    let mut ids = [Uuid::nil(); 4];
    for (index, [dx, dz]) in [[0, -2], [2, 0], [0, 2], [-2, 0]].into_iter().enumerate() {
        let id = s.spawn_mob(
            type_id(&s, "minecraft:end_crystal"),
            [
                f64::from(x + dx) + 0.5,
                f64::from(y + 1),
                f64::from(z + dz) + 0.5,
            ],
            1.0,
        );
        let slot = s.entities.slot_of(id).unwrap();
        ids[index] = s.entities.row(slot).uuid;
    }
    sync_crystals(&mut s);
    try_respawn(&mut s, &mut ChangeSet::default());
    assert!(s.end_fight.respawn.is_some());
    let slot = s.entities.slot_of_uuid(ids[0]).unwrap();
    s.entities.remove(slot);
    commit(&mut s, &mut ChangeSet::default());
    assert!(s.end_fight.respawn.is_none());
    assert!(s.end_fight.dragon_killed);
    assert!(
        s.end_fight
            .crystals
            .iter()
            .all(|c| c.beam.is_none() && !c.invulnerable)
    );
    let portal = s.world.block_at(x + 1, y, z).unwrap();
    assert_eq!(
        s.registry
            .blocks
            .by_id(mc_world::BlockStateId(portal))
            .unwrap()
            .block
            .id
            .path(),
        "end_portal"
    );
}
#[test]
fn perched_projectiles_are_immune_and_only_committed_damage_triggers_takeoff() {
    let mut s = running();
    let slot = dragon_slot(&s).unwrap();
    let player = s.connections.entity_of(ConnectionId(1)).unwrap();
    s.end_fight.phase = Phase::PerchingFlaming;
    let mut piece = crate::tick::DamagePiece {
        physical: None,
        custom_armor: false,
        amount: 20.0,
        kind: mc_survival::DamageKind::Projectile,
        source: Some(crate::intent::DamageSource::Melee {
            attacker: player,
            position: [0.0; 3],
            yaw: 0.0,
            bonus_knockback: 0.0,
            sweep: false,
            fire_ticks: 0,
            bane_ticks: 0,
        }),
    };
    assert!(!damage_allowed(&mut s, slot, &mut piece));
    assert_eq!(s.end_fight.perched_damage, 0.0);
    piece.kind = mc_survival::DamageKind::Melee;
    assert!(damage_allowed(&mut s, slot, &mut piece));
    assert_eq!(s.end_fight.perched_damage, 0.0);
    damage_committed(&mut s, slot, 50.0);
    assert_eq!(s.end_fight.phase, Phase::PerchingFlaming);
    damage_committed(&mut s, slot, 1.0);
    assert_eq!(s.end_fight.phase, Phase::Takeoff);
}

#[test]
fn a_perched_dragon_takes_an_unowned_firework_blast_but_not_a_player_arrow() {
    let mut s = running();
    let slot = dragon_slot(&s).unwrap();
    s.end_fight.phase = Phase::PerchingFlaming;
    s.entities.set_pos(slot, [0.0, 150.0, 0.0]);
    s.entities.set_rot(slot, 0.0, 0.0);
    s.entities.row_mut(slot).controls.no_ai = true;
    s.end_fight.flight_history = [[150.0, 0.0]; 17];
    s.end_fight.yaw_accel = 0.0;
    let player = s.connections.entity_of(ConnectionId(1)).unwrap();
    let owner = s.entities.row(s.entities.slot_of(player).unwrap()).uuid;
    let arrow = crate::projectiles::ProjectileState::new(
        crate::projectiles::ProjectileKind::Arrow,
        Some(owner),
        mc_data::ItemStack::EMPTY,
    );
    crate::projectiles::launch(&mut s, arrow, [0.0, 150.5, -10.0], [0.0, 0.0, 5.0]).unwrap();
    run_tick(&mut s, &[]);
    let slot = dragon_slot(&s).unwrap();
    assert_eq!(
        s.entities.row(slot).health,
        200.0,
        "a player's arrow must not damage the perched dragon"
    );

    s.entities.set_pos(slot, [0.0, 150.0, 0.0]);
    s.end_fight.flight_history = [[150.0, 0.0]; 17];
    let rocket_item = mc_data::ItemStack {
        components: Some(Box::new(mc_data::item_stack::ExtendedItemComponents {
            fireworks: Some(mc_data::item_stack::Fireworks {
                flight_duration: 1,
                explosions: vec![mc_data::item_stack::FireworkExplosion {
                    shape: 0,
                    colors: Vec::new(),
                    fade_colors: Vec::new(),
                    has_trail: false,
                    has_twinkle: false,
                }],
            }),
            ..mc_data::item_stack::ExtendedItemComponents::EMPTY
        })),
        ..mc_data::ItemStack::new(
            s.registry
                .items
                .id_of(&mc_data::Identifier::parse("minecraft:firework_rocket").unwrap())
                .unwrap(),
            1,
        )
    };
    let mut rocket = crate::projectiles::ProjectileState::new(
        crate::projectiles::ProjectileKind::Firework,
        None,
        rocket_item,
    );
    rocket.data =
        crate::projectiles::ProjectileData::Firework(crate::projectiles::payloads::FireworkState {
            lifetime: 0,
        });
    crate::projectiles::launch(&mut s, rocket, [0.0, 150.0, 0.0], [0.0; 3]).unwrap();
    run_tick(&mut s, &[]);
    let slot = dragon_slot(&s).unwrap();
    assert_eq!(
        s.entities.row(slot).health,
        193.0,
        "an unowned one-star firework blast deals seven damage"
    );
}

#[test]
fn an_arrow_through_the_neck_takes_the_same_health_as_a_head_hit() {
    let mut s = running();
    let actor = s.connections.entity_of(ConnectionId(1)).unwrap();
    let owner = s.entities.row(s.entities.slot_of(actor).unwrap()).uuid;
    assert_eq!(
        neck_shot(&mut s, Some(owner)),
        190.0,
        "neck must receive the full ten points from a speed-five arrow"
    );
}

#[test]
fn a_skeleton_arrow_intersects_the_neck_without_dragon_damage() {
    let mut s = running();
    let archer = s.spawn_mob(type_id(&s, "minecraft:skeleton"), [17.0, 90.0, 0.0], 20.0);
    let uuid = s.entities.row(s.entities.slot_of(archer).unwrap()).uuid;
    assert_eq!(
        neck_shot(&mut s, Some(uuid)),
        200.0,
        "a skeleton is not a player source"
    );
}

#[test]
fn an_ownerless_arrow_intersects_the_neck_without_dragon_damage() {
    let mut s = running();
    assert_eq!(
        neck_shot(&mut s, None),
        200.0,
        "no player owns the projectile"
    );
}

fn neck_shot(s: &mut TickState, owner: Option<Uuid>) -> f32 {
    let slot = dragon_slot(s).unwrap();
    let boss = s.entities.body(slot).id;
    // A horizontal shot two blocks above the neck base clears the head;
    // the body and wings are outside its Z plane.
    let (lo, hi) = part_bounds(s, EntityId(boss.0 + 2)).unwrap();
    let target = [(lo[0] + hi[0]) * 0.5, lo[1] + 2.0, (lo[2] + hi[2]) * 0.5];
    for part in [1, 3, 4, 5, 6, 7, 8] {
        let (a, b) = part_bounds(s, EntityId(boss.0 + part)).unwrap();
        assert!(
            target[1] > b[1] + 0.3
                || target[1] < a[1] - 0.3
                || target[2] > b[2] + 0.3
                || target[2] < a[2] - 0.3,
            "part {part} reaches the shot plane"
        );
    }
    let arrow = crate::projectiles::ProjectileState::new(
        crate::projectiles::ProjectileKind::Arrow,
        owner,
        mc_data::ItemStack::EMPTY,
    );
    let shot = crate::projectiles::launch(
        s,
        arrow,
        [target[0] + 5.0, target[1], target[2]],
        [-5.0, 0.0, 0.0],
    )
    .unwrap();
    run_tick(s, &[]);
    assert!(
        s.entities.slot_of(shot).is_none(),
        "arrow still flying after crossing the neck"
    );
    let slot = s.entities.slot_of(boss).unwrap();
    s.entities.row(slot).health
}

#[test]
fn an_unattributed_explosion_still_damages_the_dragon() {
    let mut s = running();
    let slot = dragon_slot(&s).unwrap();
    s.merge_damage.push((
        slot,
        crate::tick::DamagePiece {
            physical: None,
            custom_armor: false,
            amount: 7.0,
            kind: mc_survival::DamageKind::Explosion,
            source: None,
        },
    ));
    let (deaths, _, _, _) = s.commit_merge_effects();
    assert!(deaths.is_empty());
    assert_eq!(s.entities.row(slot).health, 193.0);
}

#[test]
fn strafe_emits_owned_fireball_and_perch_cycle_emits_retained_dragon_cloud() {
    let mut s = running();
    let slot = dragon_slot(&s).unwrap();
    let player = s.connections.entity_of(ConnectionId(1)).unwrap();
    let player_slot = s.entities.slot_of(player).unwrap();
    s.entities.set_pos(slot, [0.0, 128.0, 0.0]);
    s.entities.set_rot(slot, 0.0, 0.0);
    s.entities.set_pos(player_slot, [0.0, 128.0, -40.0]);
    s.end_fight.target = Some(s.entities.row(player_slot).uuid);
    s.end_fight.phase = Phase::Strafing;
    s.end_fight.phase_ticks = 0;
    s.end_fight.fly_target = [0.0, 128.0, -40.0];
    for _ in 0..4 {
        flight::run(&mut s, &mut Vec::new(), slot);
    }
    assert_eq!(s.end_fight.fireball_charge, 4);
    assert!(s.entities.slots().all(|slot| {
        s.entities
            .row(slot)
            .projectile
            .as_ref()
            .is_none_or(|p| p.kind != crate::projectiles::ProjectileKind::DragonFireball)
    }));
    flight::run(&mut s, &mut Vec::new(), slot);
    assert!(
        s.entities.slots().any(
            |slot| s
                .entities
                .row(slot)
                .projectile
                .as_ref()
                .is_some_and(
                    |p| p.kind == crate::projectiles::ProjectileKind::DragonFireball
                        && p.owner == s.end_fight.dragon_uuid
                )
        )
    );
    let [x, y, z] = s.end_fight.exit_portal;
    s.entities
        .set_pos(slot, [f64::from(x), f64::from(y + 4), f64::from(z)]);
    s.entities.set_pos(
        player_slot,
        [f64::from(x), f64::from(y + 4), f64::from(z - 8)],
    );
    s.end_fight.phase = Phase::PerchingScanning;
    s.end_fight.phase_ticks = 0;
    for _ in 0..75 {
        flight::run(&mut s, &mut Vec::new(), slot);
    }
    assert_eq!(s.end_fight.phase, Phase::PerchingFlaming);
    let cloud = s
        .entities
        .slots()
        .filter_map(|slot| s.entities.row(slot).projectile.as_ref())
        .find(|p| p.kind == crate::projectiles::ProjectileKind::AreaEffectCloud)
        .unwrap();
    assert_eq!(cloud.owner, s.end_fight.dragon_uuid);
    let crate::projectiles::ProjectileData::Cloud(payload) = &cloud.data else {
        unreachable!()
    };
    assert_eq!(payload.radius, 5.0);
    assert_eq!(payload.duration, 200);
    let restarted = full_restore(&s);
    assert!(restarted.entities.slots().any(|slot| {
        restarted
            .entities
            .row(slot)
            .projectile
            .as_ref()
            .is_some_and(|p| {
                p.kind == crate::projectiles::ProjectileKind::AreaEffectCloud
                    && p.owner == restarted.end_fight.dragon_uuid
            })
    }));
    let cloud_uuid = s.end_fight.flame_cloud.unwrap();
    s.end_fight.phase = Phase::Takeoff;
    let mut changes = ChangeSet::default();
    commit(&mut s, &mut changes);
    assert!(s.entities.slot_of_uuid(cloud_uuid).is_none());
    assert!(s.end_fight.flame_cloud.is_none());
    assert!(!changes.entities_removed.is_empty());
}

#[test]
fn healing_crystal_restores_one_health_and_its_loss_deals_ten() {
    let mut s = running();
    let slot = dragon_slot(&s).unwrap();
    let crystal = s.end_fight.crystals[0].clone();
    let mut at = crystal.position;
    at[1] += 5.0;
    s.entities.set_pos(slot, at);
    s.entities.row_mut(slot).health = 190.0;
    s.end_fight.phase = Phase::Hover;
    s.end_fight.fly_target = at;
    s.tick = 10;
    flight::run(&mut s, &mut Vec::new(), slot);
    assert_eq!(s.entities.row(slot).health, 191.0);
    assert_eq!(s.end_fight.healing_crystal, Some(crystal.uuid));
    let crystal_slot = s.entities.slot_of_uuid(crystal.uuid).unwrap();
    s.entities.remove(crystal_slot);
    sync_crystals(&mut s);
    assert_eq!(s.entities.row(dragon_slot(&s).unwrap()).health, 181.0);
    assert!(s.end_fight.healing_crystal.is_none());
}
#[test]
fn crystal_hit_is_lethal_and_chained_explosion_does_not_emit_second_blast() {
    let mut s = running();
    let first = s.spawn_mob(type_id(&s, "minecraft:end_crystal"), [0.5, 150.0, 0.5], 1.0);
    let second = s.spawn_mob(type_id(&s, "minecraft:end_crystal"), [2.5, 150.0, 0.5], 1.0);
    let slot = s.entities.slot_of(first).unwrap();
    s.merge_damage.push((
        slot,
        crate::tick::DamagePiece {
            physical: None,
            custom_armor: false,
            amount: 1.0,
            kind: mc_survival::DamageKind::Melee,
            source: None,
        },
    ));
    crystal_hits(&mut s);
    assert_eq!(s.hostile.explosions.len(), 1);
    assert_eq!(s.hostile.explosions[0].radius, 6.0);
    assert!(
        s.merge_damage
            .iter()
            .any(|(slot, piece)| s.entities.body(*slot).id == second && piece.amount >= 1000.0)
    );
    let (deaths, _, _, _) = s.commit_merge_effects();
    assert!(deaths.contains(&first));
    assert!(deaths.contains(&second));
}

#[test]
fn an_orbit_gains_speed_across_full_ticks() {
    let mut s = running();
    let uuid = s.end_fight.dragon_uuid.unwrap();
    let slot = dragon_slot(&s).unwrap();
    let [x, y, z] = s.entities.pos(slot);
    for _ in 0..20 {
        run_tick(&mut s, &[]);
    }
    let slot = s.entities.slot_of_uuid(uuid).unwrap();
    let pos = s.entities.pos(slot);
    let travel = mc_physics::mth::length2(pos[0] - x, pos[2] - z);
    assert!(
        travel > 3.0 && y - pos[1] > 0.3,
        "opening flight did not accelerate: start={:?}, end={pos:?}, distance={travel}, motion={:?}",
        [x, y, z],
        s.entities.vel(slot),
    );
    // Arrival within 10 blocks advances the orbit cycle even before the
    // perching/strafe timers can redirect the untouched Circling phase.
    for _ in 0..1200 {
        if s.end_fight.cycle > 1 {
            break;
        }
        run_tick(&mut s, &[]);
    }
    assert!(
        s.end_fight.cycle > 1,
        "dragon never reached its first waypoint {:?}: at={:?}, cycle={}",
        s.end_fight.fly_target,
        s.entities.pos(dragon_slot(&s).unwrap()),
        s.end_fight.cycle,
    );
}

#[test]
fn descending_flight_moves_before_drag_and_carries_the_previous_impulse() {
    let mut s = running();
    let slot = dragon_slot(&s).unwrap();
    let [x, y, z] = s.entities.pos(slot);
    s.entities.set_vel(slot, [0.0; 3]);
    s.end_fight.fly_target = [x, y - 48.0, z - 32.0];
    s.end_fight.phase_ticks = 10;
    // Java 26.3 EnderDragon.aiStep, unobstructed descent at the vertical
    // steering limit. These are successive displacements, not stored speeds.
    let mut drops = [0.0; 3];
    let mut previous = y;
    for dy in &mut drops {
        run_tick(&mut s, &[]);
        let next = s.entities.pos(dragon_slot(&s).unwrap())[1];
        *dy = next - previous;
        previous = next;
    }
    let expected = [-0.006000000238, -0.011460000613, -0.016428601097];
    assert!(
        drops
            .into_iter()
            .zip(expected)
            .all(|(a, b)| (a - b).abs() < 1.0e-9),
        "descending flight: {drops:?}"
    );
}

#[test]
fn observe_motion_before_specialized_flight() {
    let mut s = running();
    let slot = dragon_slot(&s).unwrap();
    let before = (s.entities.pos(slot), s.entities.vel(slot));
    assert!(before.1[1] < 0.0);
    crate::tick::test_item_motion_phase(&mut s);
    let after = (s.entities.pos(slot), s.entities.vel(slot));
    assert_eq!(
        after,
        before,
        "generic motion changed the fight-owned actor; movement={:?}",
        s.entities.body(slot).movement
    );
}

#[test]
fn dragon_flight_keeps_momentum_across_freeze_and_resume() {
    let mut s = running();
    let mut control = running();
    for _ in 0..4 {
        run_tick(&mut s, &[]);
        run_tick(&mut control, &[]);
    }
    let uuid = s.end_fight.dragon_uuid.unwrap();
    let slot = s.entities.slot_of_uuid(uuid).unwrap();
    let before = (s.entities.pos(slot), s.entities.vel(slot));
    assert!(
        before.1.iter().any(|v| *v != 0.0),
        "dragon has no flight momentum before freeze"
    );
    s.tick_control.set_frozen(true);
    for _ in 0..3 {
        run_tick(&mut s, &[]);
    }
    let slot = s.entities.slot_of_uuid(uuid).unwrap();
    assert_eq!(s.entities.pos(slot), before.0, "frozen dragon moved");
    assert_eq!(
        s.entities.vel(slot),
        before.1,
        "frozen dragon lost velocity"
    );
    s.tick_control.set_frozen(false);
    run_tick(&mut s, &[]);
    run_tick(&mut control, &[]);
    let slot = s.entities.slot_of_uuid(uuid).unwrap();
    let control_slot = control.entities.slot_of_uuid(uuid).unwrap();
    assert_ne!(s.entities.pos(slot), before.0, "dragon did not resume");
    assert_eq!(control.entities.pos(control_slot), s.entities.pos(slot));
    assert_eq!(control.entities.vel(control_slot), s.entities.vel(slot));
}

#[test]
fn second_dragon_keeps_its_flight_velocity_and_fight_ownership() {
    let mut s = running();
    let first_uuid = s.end_fight.dragon_uuid.unwrap();
    let first = s.entities.slot_of_uuid(first_uuid).unwrap();
    let second_id = s.spawn_mob(
        type_id(&s, "minecraft:ender_dragon"),
        [2.0, 128.0, 2.0],
        200.0,
    );
    let second = s.entities.slot_of(second_id).unwrap();
    s.entities.set_vel(first, [0.5, -0.2, -0.5]);
    s.entities.set_vel(second, [0.0, -0.25, 0.3]);
    let before = [
        (s.entities.pos(first), s.entities.vel(first)),
        (s.entities.pos(second), s.entities.vel(second)),
    ];
    crate::tick::test_item_motion_phase(&mut s);
    let after = [
        (s.entities.pos(first), s.entities.vel(first)),
        (s.entities.pos(second), s.entities.vel(second)),
    ];
    assert_eq!(after, before, "generic motion changed a dragon");
    assert_eq!(s.end_fight.dragon_uuid, Some(first_uuid));
}

#[test]
fn dragon_flight_momentum_survives_checkpoint_restore() {
    let mut s = running();
    for _ in 0..4 {
        run_tick(&mut s, &[]);
    }
    let uuid = s.end_fight.dragon_uuid.unwrap();
    let slot = s.entities.slot_of_uuid(uuid).unwrap();
    let before = (s.entities.pos(slot), s.entities.vel(slot));
    assert!(before.1.iter().any(|v| *v != 0.0));
    let mut restored = full_restore(&s);
    let restored_slot = restored.entities.slot_of_uuid(uuid).unwrap();
    assert_eq!(restored.entities.pos(restored_slot), before.0);
    assert_eq!(restored.entities.vel(restored_slot), before.1);
    // full_restore restores the entity rows, not the player table; join the
    // restored fight and advance both sides one tick from the same flight state.
    join(&mut restored);
    run_tick(&mut s, &[]);
    let slot = s.entities.slot_of_uuid(uuid).unwrap();
    let restored_slot = restored.entities.slot_of_uuid(uuid).unwrap();
    assert_ne!(restored.entities.pos(restored_slot), before.0);
    assert_eq!(
        restored.entities.pos(restored_slot),
        s.entities.pos(slot),
        "restored flight diverged"
    );
    assert_eq!(
        restored.entities.vel(restored_slot),
        s.entities.vel(slot),
        "restored velocity diverged"
    );
}

#[test]
fn obsidian_eye_contact_suffocates_a_cow_but_not_the_end_dragon() {
    let mut s = state();
    let obsidian = crate::portals::state_id(&s, "obsidian", &[]);
    let air = s.registry.states.air;
    for x in -36..=-31 {
        for z in -7..=9 {
            assert_eq!(s.world.block_at(x, 76, z), Some(air));
            assert_eq!(s.world.block_at(x, 77, z), Some(air));
            s.world.set_block(x, 75, z, obsidian);
        }
    }
    let pads = [[-31.5, 76.0, 5.5], [-31.5, 76.0, -1.5]];
    let connections = [ConnectionId(2), ConnectionId(3)];
    let uuids = [
        Uuid::parse_str("da2dbfa5-d6c4-36cb-b3a1-451050847359").unwrap(),
        Uuid::parse_str("0553558d-02cb-3bd1-bc66-160397b7f9c3").unwrap(),
    ];
    let actors = std::array::from_fn::<_, 2, _>(|i| PlayerInput::Join {
        connection: connections[i],
        uuid: uuids[i],
        name: format!("JMatrix0{i}"),
        permission_level: 4,
    });
    run_tick(&mut s, &actors);
    let start = s.tick;
    let boss = s.end_fight.dragon_uuid.unwrap();
    let player = connections.map(|c| s.connections.entity_of(c).unwrap());
    let mut inputs = Vec::new();
    for i in 0..2 {
        let slot = s.entities.slot_of(player[i]).unwrap();
        s.entities.set_pos(slot, pads[i]);
        inputs.push(PlayerInput::ConfirmTeleport {
            connection: connections[i],
            teleport_id: s.players[&player[i]].awaiting_teleport.unwrap(),
        });
        inputs.push(PlayerInput::Move {
            connection: connections[i],
            position: pads[i],
            yaw: -90.0,
            pitch: -10.0,
            on_ground: true,
        });
    }
    run_tick(&mut s, &inputs);
    let verify = |s: &TickState| {
        for i in 0..2 {
            let actor = &s.players[&player[i]];
            let slot = s.entities.slot_of(player[i]).unwrap();
            assert_eq!(actor.game_mode, crate::commands::GameMode::Survival);
            assert!(!s.session_locked(connections[i]));
            assert_eq!(actor.awaiting_teleport, None);
            assert_eq!(actor.vitals.health, 20.0);
            assert_eq!(s.entities.pos(slot), pads[i]);
            assert!(s.entities.ground(slot));
            assert_eq!(
                s.world.block_at(-32, 75, pads[i][2].floor() as i32),
                Some(obsidian)
            );
        }
    };
    verify(&s);
    let command = |text: &str| PlayerInput::Command {
        connection: connections[0],
        command: text.into(),
        permission_level: 4,
    };
    for _ in 1..77 {
        run_tick(&mut s, &[]);
    }
    assert_eq!(s.end_fight.crystals.len(), 10);
    run_tick(
        &mut s,
        &[command(
            "execute positioned 0 64 0 as @e[type=minecraft:end_crystal,distance=..192] run damage @s 1 minecraft:explosion",
        )],
    );
    for _ in 78..88 {
        run_tick(&mut s, &[]);
    }
    assert!(s.end_fight.crystals.is_empty());
    assert!(s.entities.slots().all(|slot| !is_crystal(&s, slot)));
    run_tick(
        &mut s,
        &[command(
            "execute positioned 0 64 0 unless entity @e[type=minecraft:end_crystal,distance=..192] run data merge entity @e[type=minecraft:ender_dragon,distance=..192,limit=1] {Health:1.0f}",
        )],
    );
    assert_eq!(s.tick - start, 89);
    verify(&s);
    let slot = s.entities.slot_of_uuid(boss).unwrap();
    // The observed seed-42 LandingApproach position: the eye box reaches the
    // generated obsidian pillar at [46, 98, -1]. A cow inside the same pillar
    // keeps the vanilla eye suffocation as the control.
    let contact = [48.319068949056685, 91.60628950533136, -1.0459020595612936];
    assert_eq!(s.world.block_at(46, 98, -1), Some(obsidian));
    s.entities.set_pos(slot, contact);
    s.end_fight.phase = Phase::LandingApproach;
    s.end_fight.phase_ticks = 0;
    s.end_fight.fly_target = [40.0, 85.0, 0.0];
    let cow = s.spawn_mob(s.registry.cow_type_id, [42.5, 97.0, 0.5], 10.0);
    let cow_slot = s.entities.slot_of(cow).unwrap();
    assert_eq!(s.world.block_at(42, 98, 0), Some(obsidian));
    run_tick(&mut s, &[]);
    let slot = s.entities.slot_of_uuid(boss).unwrap();
    assert_eq!(s.entities.row(slot).health, 1.0);
    assert!(s.entities.body(slot).alive);
    assert_ne!(s.end_fight.phase, Phase::Dying);
    assert!(
        matches!(s.end_fight.phase, Phase::LandingApproach | Phase::Landing),
        "phase={:?}",
        s.end_fight.phase
    );
    assert!(
        s.contact_hazards_scratch.body_stamp(slot).is_none(),
        "the raw obsidian eye hit must not be banked as a quiet body proof"
    );
    assert_eq!(
        s.entities.row(cow_slot).health,
        9.0,
        "a normal living mob in the same obsidian pillar still takes eye suffocation"
    );
    verify(&s);
}

#[test]
fn landing_approach_reaches_exit_fountain_and_enters_perch_without_teleport() {
    let mut s = running();
    let slot = dragon_slot(&s).unwrap();
    s.end_fight.phase = Phase::LandingApproach;
    s.end_fight.phase_ticks = 0;
    s.end_fight.fly_target = [40.0, 85.0, 0.0];
    for _ in 0..3000 {
        flight::run(&mut s, &mut Vec::new(), slot);
        if s.end_fight.phase == Phase::PerchingScanning {
            break;
        }
    }
    assert_eq!(s.end_fight.phase, Phase::PerchingScanning);
    let [x, y, z] = s.end_fight.exit_portal;
    let at = s.entities.pos(slot);
    assert!(
        (at[0] - (f64::from(x) + 0.5)).powi(2)
            + (at[1] - f64::from(y + 4)).powi(2)
            + (at[2] - (f64::from(z) + 0.5)).powi(2)
            < 1.0
    );
}

#[test]
fn swept_arrows_hit_derived_head_and_body_boxes_through_tick_damage_pipeline() {
    let mut s = running();
    let slot = dragon_slot(&s).unwrap();
    s.entities.set_pos(slot, [0.0, 150.0, 0.0]);
    s.entities.set_rot(slot, 0.0, 0.0);
    s.entities.row_mut(slot).controls.no_ai = true;
    s.end_fight.flight_history = [[150.0, 0.0]; 17];
    s.end_fight.yaw_accel = 0.0;
    let player = s.connections.entity_of(ConnectionId(1)).unwrap();
    let owner = s.entities.row(s.entities.slot_of(player).unwrap()).uuid;
    let arrow = crate::projectiles::ProjectileState::new(
        crate::projectiles::ProjectileKind::Arrow,
        Some(owner),
        mc_data::ItemStack::EMPTY,
    );
    crate::projectiles::launch(&mut s, arrow.clone(), [0.0, 150.5, -10.0], [0.0, 0.0, 5.0])
        .unwrap();
    run_tick(&mut s, &[]);
    let slot = dragon_slot(&s).unwrap();
    assert_eq!(s.entities.row(slot).health, 190.0);
    s.tick += 11;
    crate::projectiles::launch(&mut s, arrow, [0.0, 150.5, 5.0], [0.0, 0.0, -7.0]).unwrap();
    run_tick(&mut s, &[]);
    let slot = dragon_slot(&s).unwrap();
    assert_eq!(s.entities.row(slot).health, 185.5);
}

#[test]
fn native_gateway_int_array_import_preserves_order_and_rejects_invalid_indices() {
    use mc_nbt::Tag;
    let root = |gateways| {
        Tag::Compound(vec![(
            "data".into(),
            Tag::Compound(vec![("gateways".into(), gateways)]),
        )])
    };
    let order = vec![
        8, 11, 10, 13, 15, 14, 3, 9, 0, 12, 6, 2, 18, 7, 19, 4, 5, 1, 16, 17,
    ];
    let fight = from_nbt(&root(Tag::IntArray(order.clone()))).unwrap();
    assert_eq!(
        fight.gateways,
        order.iter().map(|i| *i as u8).collect::<Vec<_>>()
    );
    // Krasnokamen's existing native writer emits an Int list, also accepted by the
    // vanilla Codec.list(INT) reader. Keep its round-trip alongside IntArray.
    let encoded = to_nbt(&fight);
    assert_eq!(from_nbt(&encoded).unwrap().gateways, fight.gateways);
    for values in [vec![-1], vec![20], vec![i32::MAX], vec![1, 1]] {
        assert!(from_nbt(&root(Tag::IntArray(values))).is_err());
    }
    assert!(from_nbt(&root(Tag::LongArray(vec![1]))).is_err());
}
#[test]
fn dragon_killed_outside_the_end_finishes_dying_and_is_removed() {
    let (mut s, _, _) = crate::hostile_tests::setup(8.0);
    assert_ne!(s.dimension, Dimension::End);
    let id = s.spawn_mob(
        type_id(&s, "minecraft:ender_dragon"),
        [0.5, 90.0, 0.5],
        200.0,
    );
    let slot = s.entities.slot_of(id).unwrap();
    assert!(begin_death(&mut s, slot));
    for _ in 0..199 {
        commit(&mut s, &mut ChangeSet::default());
    }
    assert!(
        s.entities.slot_of(id).is_some(),
        "death animation runs 200 ticks"
    );
    let mut changes = ChangeSet::default();
    commit(&mut s, &mut changes);
    assert!(s.entities.slot_of(id).is_none());
    assert!(changes.entities_removed.contains(&id));
    assert_eq!(s.end_fight.phase, Phase::Circling);
    assert_eq!(s.end_fight.death_ticks, 0);
    assert!(!s.end_fight.dragon_killed, "no fight owns this dragon");
}
#[test]
fn several_dragons_dying_outside_the_end_are_removed_without_stale_slots() {
    // Without mob drops no xp orb trails the dragons, so they are the last dense slots and
    // each swap-removal moves another dying dragon.
    for mob_drops in ["false", "true"] {
        let (mut s, _, _) = crate::hostile_tests::setup(8.0);
        s.gamerules.insert("mob_drops".into(), mob_drops.into());
        let dragon = type_id(&s, "minecraft:ender_dragon");
        let ids: Vec<_> = (0..3)
            .map(|i| s.spawn_mob(dragon, [0.5 + f64::from(i), 90.0, 0.5], 200.0))
            .collect();
        for &id in &ids {
            let slot = s.entities.slot_of(id).unwrap();
            assert!(begin_death(&mut s, slot));
        }
        let mut removed = Vec::new();
        for _ in 0..200 {
            let mut changes = ChangeSet::default();
            commit(&mut s, &mut changes);
            removed.extend(changes.entities_removed);
        }
        assert!(ids.iter().all(|&id| s.entities.slot_of(id).is_none()));
        removed.sort_by_key(|id| id.0);
        let mut expected = ids.clone();
        expected.sort_by_key(|id| id.0);
        assert_eq!(removed, expected, "mob_drops={mob_drops}");
    }
}

#[test]
fn a_lethal_arrow_in_flight_starts_the_return_before_the_death_clock() {
    let mut s = running();
    let uuid = s.end_fight.dragon_uuid.unwrap();
    let slot = s.entities.slot_of_uuid(uuid).unwrap();
    s.entities.set_pos(slot, [0.0, 150.0, 0.0]);
    s.entities.set_rot(slot, 0.0, 0.0);
    s.entities.set_vel(slot, [0.0; 3]);
    s.end_fight.phase = Phase::Circling;
    s.end_fight.phase_ticks = 5;
    s.end_fight.fly_target = [0.0, 150.0, 60.0];
    s.end_fight.flight_history = [[150.0, 0.0]; 17];
    s.end_fight.yaw_accel = 0.0;
    s.entities.row_mut(slot).health = 1.0;
    let player = s.connections.entity_of(ConnectionId(1)).unwrap();
    let owner = s.entities.row(s.entities.slot_of(player).unwrap()).uuid;
    let arrow = crate::projectiles::ProjectileState::new(
        crate::projectiles::ProjectileKind::Arrow,
        Some(owner),
        mc_data::ItemStack::EMPTY,
    );
    crate::projectiles::launch(&mut s, arrow, [0.0, 150.5, -10.0], [0.0, 0.0, 5.0]).unwrap();
    run_tick(&mut s, &[]);
    let slot = s.entities.slot_of_uuid(uuid).unwrap();
    assert_eq!(s.entities.row(slot).health, 1.0);
    assert_eq!(s.entities.row(slot).appearance.health, 1.0);
    assert!(s.entities.body(slot).alive);
    assert_eq!(s.end_fight.phase, Phase::Dying);
    assert_eq!(s.end_fight.death_ticks, 0);
    assert!(
        s.entities
            .row(slot)
            .appearance
            .extra
            .contains(&(16, EntityDataValue::VarInt(Phase::Dying as i32))),
        "the lethal hit must publish phase 9 before returning"
    );

    let [x, y, z] = s.end_fight.exit_portal;
    let fountain = [f64::from(x) + 0.5, f64::from(y + 4), f64::from(z) + 0.5];
    let distance_to_fountain = |at: [f64; 3]| -> f64 {
        at.into_iter()
            .zip(fountain)
            .map(|(at, target)| (at - target).powi(2))
            .sum()
    };
    let start = s.entities.pos(s.entities.slot_of_uuid(uuid).unwrap());
    for tick in 0..20 {
        run_tick(&mut s, &[]);
        let slot = s.entities.slot_of_uuid(uuid).unwrap();
        assert_eq!(s.entities.row(slot).health, 1.0, "return tick {tick}");
        assert_eq!(s.entities.row(slot).appearance.health, 1.0);
        assert!(s.entities.body(slot).alive);
        assert_eq!(s.end_fight.phase, Phase::Dying);
        assert_eq!(s.end_fight.death_ticks, 0);
    }
    let mid = s.entities.pos(s.entities.slot_of_uuid(uuid).unwrap());
    assert!(
        distance_to_fountain(mid) < distance_to_fountain(start),
        "the dying dragon must fly back toward the podium: start={start:?} mid={mid:?}"
    );
    let mut restarted = full_restore(&s);
    join(&mut restarted);
    s = restarted;
    let slot = s.entities.slot_of_uuid(uuid).unwrap();
    assert_eq!(s.entities.row(slot).health, 1.0);
    assert_eq!(s.end_fight.phase, Phase::Dying);
    assert_eq!(s.end_fight.death_ticks, 0);

    let mut first_zero = None;
    for _ in 0..2000 {
        run_tick(&mut s, &[]);
        let slot = s.entities.slot_of_uuid(uuid).unwrap();
        if s.entities.row(slot).health <= 0.0 {
            first_zero = Some(slot);
            break;
        }
        assert_eq!(s.end_fight.phase, Phase::Dying);
        assert_eq!(s.end_fight.death_ticks, 0);
    }
    let slot = first_zero.expect("the returning dragon reaches the central column");
    assert_eq!(s.end_fight.phase, Phase::Dying);
    assert_eq!(
        s.end_fight.death_ticks, 0,
        "the first zero-health frame must not advance the death clock"
    );
    let at = s.entities.pos(slot);
    assert!(
        distance_to_fountain(at) < 100.0,
        "zero-health transition must happen at the podium, not at altitude: {at:?}"
    );
    assert_eq!(s.entities.row(slot).appearance.health, 0.0);

    for tick in 1..=200 {
        run_tick(&mut s, &[]);
        if tick < 200 {
            assert_eq!(s.end_fight.death_ticks, tick as u16);
            assert_eq!(s.end_fight.phase, Phase::Dying);
            assert!(s.entities.slot_of_uuid(uuid).is_some());
        }
    }
    assert_eq!(s.end_fight.death_ticks, 200);
    assert!(s.entities.slot_of_uuid(uuid).is_none());
    assert!(s.end_fight.dragon_killed);
    assert!(s.end_fight.previously_killed);
    assert_eq!(s.end_fight.gateways.len(), 19);
    let egg = s
        .registry
        .blocks
        .by_id(mc_world::BlockStateId(
            s.world.block_at(x, y + 4, z).unwrap(),
        ))
        .unwrap()
        .block
        .id
        .path();
    assert_eq!(egg, "dragon_egg");
    let portal = s
        .registry
        .blocks
        .by_id(mc_world::BlockStateId(
            s.world.block_at(x + 1, y, z).unwrap(),
        ))
        .unwrap()
        .block
        .id
        .path();
    assert_eq!(portal, "end_portal");
    assert_eq!(xp(&s), 12000);
    for orb in s
        .entities
        .slots()
        .filter(|slot| s.entities.row(*slot).appearance.experience_orb.is_some())
    {
        let at = s.entities.pos(orb);
        let horizontal_sq = (at[0] - fountain[0]).powi(2) + (at[2] - fountain[2]).powi(2);
        assert!(
            horizontal_sq < 100.0 && at[1] < 120.0,
            "dragon XP must drop near the exit, not at altitude: {at:?}"
        );
    }
}
