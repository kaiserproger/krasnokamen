use super::*;
use rayon::prelude::*;

fn unit(id: i32, faction: u16, x: f64, y: f64, z: f64) -> Unit {
    Unit {
        id: EntityId(id),
        faction,
        pos: [x, y, z],
    }
}

fn oracle(units: &[Unit], actor: Unit, reach: f64) -> Option<EnemyTarget> {
    units
        .iter()
        .filter(|other| enemies(actor.faction, other.faction))
        .filter_map(|other| {
            let d2: f64 = (0..3)
                .map(|axis| (actor.pos[axis] - other.pos[axis]).powi(2))
                .sum();
            (d2 <= reach * reach).then_some((d2, *other))
        })
        .min_by(|(a, lhs), (b, rhs)| a.total_cmp(b).then(lhs.id.cmp(&rhs.id)))
        .map(|(d2, other)| EnemyTarget {
            id: other.id,
            pos: other.pos,
            distance: d2.sqrt(),
        })
}

#[test]
fn same_faction_and_neutral_never_target_each_other() {
    let actor = unit(10, 1, -0.5, 64.0, -0.5);
    let friend = unit(1, 1, -0.4, 64.0, -0.5);
    let neutral = unit(2, 0, -0.5, 64.0, -0.4);
    let enemy = unit(3, 2, -0.5, 64.0, 5.5);
    let mut grid = TargetGrid::default();
    grid.rebuild([actor, friend, neutral, enemy].into_iter());
    let query = grid.nearest_enemy(actor, 6.0);
    assert_eq!(query.target.unwrap().id, enemy.id);
    assert_eq!(query.target.unwrap().distance, 6.0);
    assert_eq!(query.examined, 1);
    assert_eq!(grid.nearest_enemy(actor, 5.999).target, None);
    assert_eq!(grid.nearest_enemy(neutral, 100.0).target, None);
    grid.rebuild([actor, friend, neutral].into_iter());
    assert_eq!(grid.nearest_enemy(actor, 100.0), Query::default());
}

#[test]
fn nearest_enemy_matches_exhaustive_oracle_and_stable_id_ties() {
    let actor = unit(100, 1, -4.0, 64.0, 0.0);
    let mut units = vec![
        actor,
        unit(9, 2, -3.0, 64.0, 0.0),
        unit(2, 3, -5.0, 64.0, 0.0),
    ];
    let mut seed = 0x00b1_771e_u64;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    for id in 101..601 {
        let faction = (next() % 4) as u16;
        let x = (next() % 200) as f64 * 0.5 - 50.0;
        let y = (next() % 30) as f64 * 0.5 + 60.0;
        let z = (next() % 200) as f64 * 0.5 - 50.0;
        units.push(unit(id, faction, x, y, z));
    }
    let mut grid = TargetGrid::default();
    for reverse in [false, true] {
        if reverse {
            units.reverse();
        }
        grid.rebuild(units.iter().copied());
        assert_eq!(
            grid.nearest_enemy(actor, 1.0).target.unwrap().id,
            EntityId(2)
        );
        for actor in &units {
            for reach in [0.0, 1.0, 6.0, 15.0] {
                assert_eq!(
                    grid.nearest_enemy(*actor, reach).target,
                    oracle(&units, *actor, reach)
                );
            }
        }
    }
    // A nearby horizontal point on another floor is outside the 3D radius.
    grid.rebuild([unit(1, 2, -4.0, 71.0, 0.0)].into_iter());
    assert!(grid.nearest_enemy(actor, 6.0).target.is_none());
}

#[test]
fn stable_retarget_slices_visit_every_unit_once_in_any_ten_ticks() {
    for start in [0, 7, 10_000, u64::MAX - 10] {
        for id in -100..20_000 {
            let ticks: Vec<_> = (start..start + 10)
                .filter(|tick| retarget_due(EntityId(id), *tick))
                .collect();
            assert_eq!(ticks.len(), 1, "id {id}, start {start}");
        }
    }
}

#[test]
fn target_results_are_identical_on_one_two_four_threads() {
    let units: Vec<_> = (0..1024)
        .map(|id| {
            unit(
                id,
                (id % 3 + 1) as u16,
                f64::from(id % 32) - 16.5,
                64.0,
                f64::from(id / 32),
            )
        })
        .collect();
    let mut grid = TargetGrid::default();
    grid.rebuild(units.iter().copied());
    let expected: Vec<_> = units
        .iter()
        .map(|unit| grid.nearest_enemy(*unit, 6.0))
        .collect();
    for threads in [1, 2, 4] {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap();
        let actual: Vec<_> = pool.install(|| {
            units
                .par_iter()
                .map(|unit| grid.nearest_enemy(*unit, 6.0))
                .collect()
        });
        assert_eq!(actual, expected, "{threads} workers");
    }
}

fn army_units(gap: f64) -> Vec<Unit> {
    (0..20_000)
        .map(|id| {
            let team = id / 10_000;
            let local = id % 10_000;
            let x = f64::from(local % 100) + if team == 0 { -100.0 } else { gap };
            unit(id + 1, (team + 1) as u16, x, 64.0, f64::from(local / 100))
        })
        .collect()
}

/// Work, not wall time: deterministic counters survive CPU contention. Run with
/// --nocapture and retain the log as the 20k micro receipt.
#[test]
fn twenty_thousand_units_record_sliced_query_work() {
    for (scene, gap) in [("contact", 0.0), ("approach", 40.0)] {
        let units = army_units(gap);
        let mut grid = TargetGrid::default();
        grid.rebuild(units.iter().copied());
        for reach in [6.0, 15.0, 220.0] {
            let mut total = 0;
            for tick in 0..RETARGET_TICKS {
                let mut work = Work::default();
                let mut acquired = 0;
                for actor in units.iter().filter(|actor| retarget_due(actor.id, tick)) {
                    work.retargeted += 1;
                    let query = grid.nearest_enemy(*actor, reach);
                    work.examined += query.examined;
                    acquired += u64::from(query.target.is_some());
                }
                assert_eq!(work.retargeted, 2_000);
                assert!(
                    work.examined < 20_000_000,
                    "search degenerated to a full enemy scan: {work:?}"
                );
                if scene == "approach" && reach < gap {
                    assert_eq!(acquired, 0);
                }
                eprintln!(
                    "battle20k scene={scene} reach={reach} tick={tick} retargeted={} examined={} acquired={acquired}",
                    work.retargeted, work.examined
                );
                total += work.examined;
            }
            let unsliced: u64 = units
                .iter()
                .map(|actor| grid.nearest_enemy(*actor, reach).examined)
                .sum();
            assert_eq!(
                total, unsliced,
                "each decision executes exactly once in ten ticks"
            );
        }
    }
}

fn fixture() -> crate::tick::TickState {
    let registry = std::sync::Arc::new(CoreRegistry::load(None).unwrap());
    let mut world = crate::horde_bench::flat_world(&registry);
    let chunks = [crate::boundary::ChunkPos { x: 0, z: 0 }];
    world.ensure_blocking(&chunks.into_iter().map(|chunk| (chunk, 0)).collect());
    world.set_active_chunks(chunks.into_iter().collect(), 1);
    crate::tick::TickState::new(registry, world, 2, 512)
}

fn spawn(state: &mut crate::tick::TickState, faction: u16, name: &str, pos: [f64; 3]) -> EntityId {
    let type_id = state.registry.entity_type_id(name).unwrap();
    let id = state.spawn_mob(type_id, pos, 20.0);
    state
        .entities
        .set_faction(state.entities.slot_of(id).unwrap(), faction);
    id
}

#[test]
fn native_target_update_is_sliced_and_rechecks_dead_factions_and_range() {
    let mut state = fixture();
    let actor = spawn(&mut state, 1, "minecraft:zombie", [4.0, 100.0, 4.0]);
    let friend = spawn(&mut state, 1, "minecraft:zombie", [4.5, 100.0, 4.0]);
    let enemy = spawn(&mut state, 2, "minecraft:zombie", [7.0, 100.0, 4.0]);
    let slot = state.entities.slot_of(actor).unwrap();
    let enemy_slot = state.entities.slot_of(enemy).unwrap();
    let mut battle = BattleState::default();
    let update = |state: &crate::tick::TickState, battle: &mut BattleState, tick| {
        let frame = Frame {
            entities: &state.entities,
            registry: &state.registry,
            world: &state.world,
            tick,
        };
        battle.columns.prepare(
            &frame,
            &mut battle.formation,
            &mut battle.output.counters,
            &mut battle.population,
        );
        battle.formation.finish_preparation();
        targeting::update(&frame, battle);
    };
    let due = i64::from(actor.0).rem_euclid(10) as u64;
    update(&state, &mut battle, due + 1);
    assert!(battle.columns.target(slot).is_none());
    update(&state, &mut battle, due);
    assert_eq!(battle.columns.target(slot).unwrap().id, enemy);
    assert_ne!(battle.columns.target(slot).unwrap().id, friend);
    state.entities.set_pos(enemy_slot, [8.0, 100.0, 4.0]);
    update(&state, &mut battle, due + 1);
    assert_eq!(battle.columns.target(slot).unwrap().pos, [8.0, 100.0, 4.0]);
    state.entities.set_faction(enemy_slot, 1);
    update(&state, &mut battle, due + 2);
    assert!(battle.columns.target(slot).is_none());
    state.entities.set_faction(enemy_slot, 2);
    update(&state, &mut battle, due + 3);
    assert!(
        battle.columns.target(slot).is_none(),
        "no off-slice reacquisition"
    );
    update(&state, &mut battle, due + 10);
    assert_eq!(battle.columns.target(slot).unwrap().id, enemy);
    state.entities.row_mut(enemy_slot).health = 0.0;
    update(&state, &mut battle, due + 11);
    assert!(battle.columns.target(slot).is_none());
    state.entities.row_mut(enemy_slot).health = 20.0;
    state.entities.set_pos(enemy_slot, [11.0, 100.0, 4.0]);
    update(&state, &mut battle, due + 20);
    assert!(
        battle.columns.target(slot).is_none(),
        "no 35-block follow-range targeting"
    );
    assert!(retained_enemy(&state.entities, slot, enemy, 6.0).is_none());
}

#[test]
fn recovered_cold_actor_retains_target_without_searching_until_admission() {
    use crate::boundary::ChunkPos;

    let mut state = fixture();
    let home = ChunkPos { x: 0, z: 0 };
    let away = ChunkPos { x: 1, z: 0 };
    state
        .world
        .ensure_blocking(&[(away, 0)].into_iter().collect());
    let pos = [14.5, 64.0, 4.5];
    let actor = spawn(&mut state, 1, "minecraft:husk", pos);
    let enemy = spawn(&mut state, 2, "minecraft:husk", [17.5, 64.0, 4.5]);
    let slot = state.entities.slot_of(actor).unwrap();
    state
        .hostile
        .battle
        .formation
        .add_regiment(
            formation::RegimentSpec {
                id: 1,
                faction: 1,
                origin: pos,
                facing: [0.0, 1.0],
                files: 1,
                frontage: 1.0,
                order: formation::Order::Hold,
            },
            &[actor],
        )
        .unwrap();
    state
        .world
        .set_active_chunks([home, away].into_iter().collect(), 1);
    state.hostile.battle.running = true;
    let current_target = |state: &crate::tick::TickState| {
        state
            .hostile
            .battle
            .columns
            .target(slot)
            .map(|target| target.id)
    };
    for _ in 0..RETARGET_TICKS {
        step(&mut state);
    }
    assert_eq!(current_target(&state), Some(enemy));

    let image = persistence::encode(&state).unwrap();
    state.hostile.battle = persistence::decode(&image).unwrap();
    persistence::restore(&mut state).unwrap();
    state
        .world
        .set_active_chunks([away].into_iter().collect(), 2);
    let nearer = spawn(&mut state, 2, "minecraft:husk", [15.5, 64.0, 4.5]);
    for _ in 0..RETARGET_TICKS {
        step(&mut state);
        assert_eq!(current_target(&state), Some(enemy), "cold recovered actor");
        assert!(state.hostile.battle.columns.look_by_slot[slot.0 as usize].is_none());
    }

    state
        .world
        .set_active_chunks([home, away].into_iter().collect(), 3);
    while !retarget_due(actor, state.hostile.battle.elapsed_ticks) {
        step(&mut state);
        assert_eq!(current_target(&state), Some(enemy), "off-slice activation");
    }
    step(&mut state);
    assert_eq!(
        current_target(&state),
        Some(nearer),
        "normal retarget phase"
    );

    // Warmth is not the only eligibility condition: no-AI still clears.
    state
        .world
        .set_active_chunks([away].into_iter().collect(), 4);
    state.entities.row_mut(slot).controls.no_ai = true;
    step(&mut state);
    assert_eq!(current_target(&state), None);
}

#[test]
fn archers_target_with_attack_range_not_melee_or_follow_range() {
    let mut state = fixture();
    let archer = spawn(&mut state, 1, "minecraft:skeleton", [1.0, 100.0, 1.0]);
    let enemy = spawn(&mut state, 2, "minecraft:zombie", [11.0, 100.0, 1.0]);
    let slot = state.entities.slot_of(archer).unwrap();
    state.entities.row_mut(slot).attack_reach = 15.0;
    let mut battle = BattleState::default();
    let frame = Frame {
        entities: &state.entities,
        registry: &state.registry,
        world: &state.world,
        tick: i64::from(archer.0).rem_euclid(10) as u64,
    };
    battle.columns.prepare(
        &frame,
        &mut battle.formation,
        &mut battle.output.counters,
        &mut battle.population,
    );
    battle.formation.finish_preparation();
    targeting::update(&frame, &mut battle);
    assert_eq!(battle.columns.target(slot).unwrap().id, enemy);
    assert_eq!(battle.columns.target(slot).unwrap().distance, 10.0);
}

#[test]
fn faction_membership_survives_compaction_transfer_and_zero_reset() {
    let mut state = fixture();
    let first = spawn(&mut state, 0, "minecraft:cow", [1.0, 100.0, 1.0]);
    let last = spawn(&mut state, 7, "minecraft:cow", [2.0, 100.0, 1.0]);
    state
        .entities
        .remove(state.entities.slot_of(first).unwrap());
    let moved = state.entities.slot_of(last).unwrap();
    assert_eq!(state.entities.body(moved).faction, 7);
    assert_eq!(
        state.entities.battle_slots().collect::<Vec<_>>(),
        vec![moved]
    );
    let mut destination = EntityStore::default();
    let moved = state
        .entities
        .transfer_to(moved, &mut destination, [4.0, 100.0, 4.0], [0.0; 2]);
    assert!(state.entities.battle_slots().next().is_none());
    assert_eq!(destination.body(moved).faction, 7);
    assert_eq!(destination.battle_slots().collect::<Vec<_>>(), vec![moved]);
    destination.set_faction(moved, 0);
    assert!(destination.battle_slots().next().is_none());
}

#[test]
fn faction_fields_reject_invalid_native_and_json_values() {
    use mc_nbt::Tag;
    let state = fixture();
    for tag in [
        Tag::Int(-1),
        Tag::Int(65536),
        Tag::Short(1),
        Tag::String("2".into()),
    ] {
        let record = mc_data::entity_nbt::VanillaEntity {
            id: "minecraft:zombie".into(),
            extra_fields: vec![("krasnokamen:Faction".into(), tag)],
            ..Default::default()
        };
        assert!(crate::journal::EntityStateImage::from_record(&state.registry, &record).is_err());
    }
    for value in [-1, 65536] {
        assert!(
            serde_json::from_str::<crate::journal::EntityStateImage>(&format!(
                "{{\"faction\":{value}}}"
            ))
            .is_err()
        );
    }
}

#[test]
fn paused_battle_keeps_its_clock_and_clears_motion() {
    let mut state = fixture();
    spawn(&mut state, 0, "minecraft:cow", [1.0, 100.0, 1.0]);
    state.hostile.battle.elapsed_ticks = 41;
    state
        .hostile
        .battle
        .columns
        .drive_by_slot
        .push([1.0, 0.0, 0.0]);
    state
        .hostile
        .battle
        .columns
        .look_by_slot
        .push(Some([1.0; 3]));
    assert!(step(&mut state).is_empty());
    assert_eq!(state.hostile.battle.elapsed_ticks, 41);
    assert!(state.hostile.battle.columns.drive_by_slot.is_empty());
    assert!(state.hostile.battle.columns.look_by_slot.is_empty());
    state.hostile.battle.running = true;
    assert!(step(&mut state).is_empty());
    assert_eq!(state.hostile.battle.elapsed_ticks, 42);
    state.hostile.battle.running = false;
    assert!(step(&mut state).is_empty());
    assert_eq!(state.hostile.battle.elapsed_ticks, 42);
    assert!(state.hostile.battle.columns.drive_by_slot.is_empty());
    assert!(state.hostile.battle.columns.look_by_slot.is_empty());
}

#[test]
fn per_tick_unit_counters_report_native_liveness_by_faction_even_when_paused() {
    let mut state = fixture();
    let friendly = spawn(&mut state, 1, "minecraft:zombie", [1.0, 100.0, 1.0]);
    let enemy = spawn(&mut state, 2, "minecraft:zombie", [2.0, 100.0, 1.0]);
    let dead = spawn(&mut state, 2, "minecraft:zombie", [3.0, 100.0, 1.0]);
    spawn(&mut state, 0, "minecraft:zombie", [4.0, 100.0, 1.0]);
    state
        .entities
        .body_mut(state.entities.slot_of(dead).unwrap())
        .alive = false;
    state.tick = 9;
    step(&mut state);
    let counts = unit_counters(&state.hostile);
    assert_eq!(counts.tick, 9);
    assert_eq!(counts.units, 3);
    assert_eq!(
        counts.alive_per_faction,
        vec![
            FactionAlive {
                faction: 1,
                alive: 1
            },
            FactionAlive {
                faction: 2,
                alive: 1
            },
        ]
    );
    state
        .entities
        .set_faction(state.entities.slot_of(friendly).unwrap(), 0);
    state
        .entities
        .row_mut(state.entities.slot_of(enemy).unwrap())
        .health = 0.0;
    state.tick = 10;
    step(&mut state);
    let counts = unit_counters(&state.hostile);
    assert_eq!(counts.tick, 10);
    assert_eq!(counts.units, 2);
    assert_eq!(
        counts.alive_per_faction,
        vec![FactionAlive {
            faction: 2,
            alive: 0
        }]
    );
}

#[test]
fn published_population_recounts_post_merge_state_and_keeps_zero_alive_factions() {
    let mut state = fixture();
    let actor = spawn(&mut state, 1, "minecraft:zombie", [1.0, 100.0, 1.0]);
    let enemy = spawn(&mut state, 2, "minecraft:zombie", [2.0, 100.0, 1.0]);
    step(&mut state);
    state
        .entities
        .row_mut(state.entities.slot_of(enemy).unwrap())
        .health = 0.0;
    let counts = publication_counts(&mut state).unwrap();
    assert_eq!(counts.units, 2);
    assert_eq!(counts.alive, vec![(1, 1), (2, 0)]);
    assert_eq!(unit_counters(&state.hostile).alive_per_faction[1].alive, 0);
    state
        .entities
        .set_faction(state.entities.slot_of(actor).unwrap(), 0);
    state
        .entities
        .set_faction(state.entities.slot_of(enemy).unwrap(), 0);
    assert!(publication_counts(&mut state).is_none());
}

#[test]
fn population_cache_reads_changed_health_and_keeps_corpses_until_removal() {
    let mut state = fixture();
    spawn(&mut state, 0, "minecraft:husk", [1.5, 64.0, 1.5]);
    assert!(publication_counts(&mut state).is_none());
    assert!(
        state.hostile.battle.population.health.is_empty(),
        "ordinary worlds must not allocate a population cache"
    );
    let actor = spawn(&mut state, 1, "minecraft:husk", [4.5, 64.0, 4.5]);
    let enemy = spawn(&mut state, 2, "minecraft:husk", [12.5, 64.0, 12.5]);
    let _ = state.entities.views();
    publication_counts(&mut state).unwrap();
    let reads = state.hostile.battle.population.health_reads;
    assert_eq!(reads, 2);
    publication_counts(&mut state).unwrap();
    assert_eq!(
        state.hostile.battle.population.health_reads, reads,
        "an unchanged population reread cold health"
    );

    let enemy_slot = state.entities.slot_of(enemy).unwrap();
    state.entities.row_mut(enemy_slot).health = 0.0;
    let _ = drain_entity_views(&mut state);
    let counts = publication_counts(&mut state).unwrap();
    assert_eq!(counts.alive, vec![(1, 1), (2, 0)]);
    assert_eq!(state.hostile.battle.population.health_reads, reads + 1);

    let actor_slot = state.entities.slot_of(actor).unwrap();
    state.entities.body_mut(actor_slot).alive = false;
    state.entities.begin_dying(actor_slot);
    let _ = drain_entity_views(&mut state);
    let counts = publication_counts(&mut state).unwrap();
    assert_eq!(counts.units, 2, "the corpse is still a native row");
    assert_eq!(counts.alive, vec![(1, 0), (2, 0)]);
    assert_eq!(
        state.hostile.battle.population.health_reads,
        reads + 1,
        "a dead hot body does not need cold health"
    );

    state.entities.remove(actor_slot);
    let counts = publication_counts(&mut state).unwrap();
    assert_eq!(counts.units, 1);
    assert_eq!(counts.alive, vec![(2, 0)]);
    assert_eq!(
        state.hostile.battle.population.health_reads,
        reads + 2,
        "slot compaction must refresh the moved identity"
    );
    state
        .entities
        .set_faction(state.entities.slot_of(enemy).unwrap(), 0);
    assert!(publication_counts(&mut state).is_none());
}

#[test]
fn dense_slot_projection_survives_compaction_and_classification_changes() {
    let mut state = fixture();
    let removed = spawn(&mut state, 1, "minecraft:zombie", [1.0, 100.0, 1.0]);
    let actor = spawn(&mut state, 2, "minecraft:zombie", [2.0, 100.0, 1.0]);
    state
        .entities
        .remove(state.entities.slot_of(removed).unwrap());
    let slot = state.entities.slot_of(actor).unwrap();
    let bow = state
        .registry
        .items
        .id_of(&mc_data::Identifier::parse("minecraft:bow").unwrap())
        .unwrap();
    let mut battle = BattleState::default();
    {
        let frame = Frame {
            entities: &state.entities,
            registry: &state.registry,
            world: &state.world,
            tick: 0,
        };
        battle.columns.prepare(
            &frame,
            &mut battle.formation,
            &mut battle.output.counters,
            &mut battle.population,
        );
        battle.formation.finish_preparation();
    }
    let bi = battle.columns.index(slot).unwrap();
    assert_eq!(battle.columns.ids[bi], actor);
    assert!(!battle.columns.ranged[bi]);
    battle.columns.drive[bi] = [2.0, 0.0, 1.0];
    battle.columns.project();
    assert_eq!(
        battle.columns.drive_by_slot[slot.0 as usize],
        [2.0, 0.0, 1.0]
    );
    std::sync::Arc::make_mut(&mut state.entities.row_mut(slot).appearance).equipment[0] =
        Some(mc_data::ItemStack::new(bow, 1));
    let frame = Frame {
        entities: &state.entities,
        registry: &state.registry,
        world: &state.world,
        tick: 1,
    };
    battle.columns.prepare(
        &frame,
        &mut battle.formation,
        &mut battle.output.counters,
        &mut battle.population,
    );
    battle.formation.finish_preparation();
    assert!(battle.columns.ranged[bi]);
    assert_eq!(battle.columns.drive_by_slot[slot.0 as usize], [0.0; 3]);
}

fn native_cache_fixture() -> (crate::tick::TickState, EntityId, EntityId) {
    let mut state = fixture();
    state.tickets.insert(
        "battle-cache-regression".into(),
        (crate::boundary::ChunkPos { x: 0, z: 0 }, 0),
    );
    let rider = spawn(&mut state, 1, "minecraft:husk", [4.5, 64.0, 4.5]);
    let horse = spawn(&mut state, 1, "minecraft:horse", [12.5, 64.0, 12.5]);
    for id in [rider, horse] {
        let slot = state.entities.slot_of(id).unwrap();
        state.entities.row_mut(slot).persistent = true;
    }
    state
        .hostile
        .battle
        .formation
        .add_regiment(
            formation::RegimentSpec {
                id: 1,
                faction: 1,
                origin: [4.5, 64.0, 4.5],
                facing: [0.0, 1.0],
                files: 1,
                frontage: 1.0,
                order: formation::Order::Hold,
            },
            &[rider],
        )
        .unwrap();
    state.hostile.battle.running = true;
    for _ in 0..3 {
        crate::tick::run_tick(&mut state, &[]);
    }
    (state, rider, horse)
}

#[test]
fn held_foot_soldier_does_not_undo_each_terrain_step() {
    let mut state = fixture();
    state.tickets.insert(
        "battle-foot-steering".into(),
        (crate::boundary::ChunkPos { x: 0, z: 0 }, 0),
    );
    // VISIBLE.md's held archer at the 45-degree boundary, translated onto flat
    // ground. Its nominal slot straddles the column that refuses the probe.
    let start = [8.0, 64.0, 7.5];
    let blocked = [9.0, 64.0, 8.5];
    let stone = state.registry.states.stone;
    for y in 64..66 {
        state.world.set_block(8, y, 8, stone);
    }
    state.world.fold_overlay();
    let id = spawn(&mut state, 1, "minecraft:husk", start);
    let slot = state.entities.slot_of(id).unwrap();
    state.entities.row_mut(slot).persistent = true;
    state
        .hostile
        .battle
        .formation
        .add_regiment(
            formation::RegimentSpec {
                id: 1,
                faction: 1,
                origin: blocked,
                facing: [0.0, 1.0],
                files: 1,
                frontage: 1.0,
                order: formation::Order::Hold,
            },
            &[id],
        )
        .unwrap();
    state.hostile.battle.running = true;

    let mut previous_pos = start;
    let mut previous_step = [0.0; 2];
    for tick in 0..40 {
        crate::tick::run_tick(&mut state, &[]);
        assert_eq!(state.hostile.battle.formation.heading_target(0), blocked);
        let pos = state.entities.pos(slot);
        let step = [pos[0] - previous_pos[0], pos[2] - previous_pos[2]];
        let dot = step[0] * previous_step[0] + step[1] * previous_step[1];
        assert!(
            dot >= -1e-8,
            "tick {tick}: opposite terrain steps {previous_step:?} and {step:?}"
        );
        previous_pos = pos;
        previous_step = step;
    }
    assert_eq!(previous_pos, start, "a solid nominal slot should settle");

    // A newly reachable goal must move the same body again, not latch a stop.
    let open = [5.0, 64.0, 5.5];
    state.hostile.battle.formation.regiments[0].spec.origin = open;
    for _ in 0..60 {
        crate::tick::run_tick(&mut state, &[]);
    }
    let pos = state.entities.pos(slot);
    assert!(
        mc_physics::mth::length2(pos[0] - open[0], pos[2] - open[2]) < 0.2,
        "reachable goal {open:?} was not approached: {pos:?}"
    );
}

struct FootFrame<const N: usize> {
    pos: [f64; 2],
    goal: [f64; 2],
    neighbours: [[f64; 2]; N],
}

fn replay_foot_witness<const N: usize>(
    state: &mut crate::tick::TickState,
    order: formation::Order,
    frames: [FootFrame<N>; 2],
) -> [[f64; 2]; 2] {
    let pose = |[x, z]: [f64; 2]| [x, 64.0, z];
    state.tickets.insert(
        "battle-foot-witness".into(),
        (crate::boundary::ChunkPos { x: 0, z: 0 }, 0),
    );
    state.world.fold_overlay();
    let mut add = |pos, goal, order| {
        let id = spawn(state, 1, "minecraft:husk", pose(pos));
        let slot = state.entities.slot_of(id).unwrap();
        state.entities.row_mut(slot).persistent = true;
        state
            .hostile
            .battle
            .formation
            .add_regiment(
                formation::RegimentSpec {
                    id: id.0 as u32,
                    faction: 1,
                    origin: pose(goal),
                    facing: [0.0, 1.0],
                    files: 1,
                    frontage: 1.0,
                    order,
                },
                &[id],
            )
            .unwrap();
        slot
    };
    let actor = add(frames[0].pos, frames[0].goal, order);
    let neighbours = frames[0]
        .neighbours
        .map(|pos| add(pos, pos, formation::Order::Hold));
    state.hostile.battle.running = true;
    frames.map(|frame| {
        // Replay each recorded pre-step pose and goal; record what the same
        // battle tick and entity physics publish, not the intended velocity.
        state.entities.set_pos(actor, pose(frame.pos));
        state.entities.set_vel(actor, [0.0; 3]);
        state.entities.set_ground(actor, true);
        let regiments = &mut state.hostile.battle.formation.regiments;
        regiments[0].spec.origin = pose(frame.goal);
        for ((slot, pos), regiment) in neighbours
            .into_iter()
            .zip(frame.neighbours)
            .zip(&mut regiments[1..])
        {
            state.entities.set_pos(slot, pose(pos));
            state.entities.set_vel(slot, [0.0; 3]);
            state.entities.set_ground(slot, true);
            regiment.spec.origin = pose(pos);
        }
        crate::tick::run_tick(state, &[]);
        let [x, _, z] = state.entities.pos(actor);
        [x - frame.pos[0], z - frame.pos[1]]
    })
}

#[test]
fn foot_witness_stationary_goal_moves_along_drop_instead_of_reversing() {
    let mut state = fixture();
    // Seed 935 actor 852, ticks 2514/2515: same refused diagonal drop
    // probe at both positions; the east edge remains walkable. Translate
    // the poses and refused column together onto the flat test world.
    for y in 61..64 {
        state.world.set_block(8, y, 8, state.registry.states.air);
    }
    let goal = [10.0, 9.5];
    let steps = replay_foot_witness(
        &mut state,
        formation::Order::Hold,
        [
            FootFrame {
                pos: [7.892_358_772, 7.283_448_881],
                goal,
                neighbours: [],
            },
            FootFrame {
                pos: [7.836_497_336, 7.339_310_317],
                goal,
                neighbours: [],
            },
        ],
    );
    eprintln!("actor 852 signed X/Z displacement: {steps:?}");
    assert!(
        steps.iter().all(|[dx, dz]| *dx > 0.03 && *dx > dz.abs()),
        "must advance along the open edge at both poses: {steps:?}"
    );
}

#[test]
fn foot_witness_moving_goal_fits_crowd_without_leaving_terrain_course() {
    let mut state = fixture();
    // Seed 935 actor 116, ticks 2964/2965: a moving goal beyond the
    // corner, with a west detour and two adjacent bodies squeezing it.
    let stone = state.registry.states.stone;
    for (x, z) in [(9, 7), (8, 8), (9, 8)] {
        for y in 64..67 {
            state.world.set_block(x, y, z, stone);
        }
    }
    let steps = replay_foot_witness(
        &mut state,
        formation::Order::Advance,
        [
            FootFrame {
                pos: [8.349_146_095, 7.658_324_339],
                goal: [9.4, 11.388],
                neighbours: [[7.7, 7.724_255_077], [7.982_063_243, 7.121_876_752]],
            },
            FootFrame {
                pos: [8.351_060_675, 7.689_474_745],
                goal: [9.4, 11.454],
                neighbours: [[7.7, 7.724_255_077], [7.982_063_338, 7.121_888_727]],
            },
        ],
    );
    eprintln!("actor 116 signed X/Z displacement: {steps:?}");
    assert!(
        steps.iter().all(|[dx, dz]| *dx < -1e-6 && -*dx > dz.abs()),
        "must use the available west gap rather than reverse north/south: {steps:?}"
    );
}

#[test]
fn native_cached_facts_invalidate_no_ai_between_ticks() {
    let (mut state, rider, _) = native_cache_fixture();
    let slot = state.entities.slot_of(rider).unwrap();
    let bi = state.hostile.battle.columns.index(slot).unwrap();
    assert!(state.hostile.battle.columns.active[bi]);
    state.entities.row_mut(slot).controls.no_ai = true;
    crate::tick::run_tick(&mut state, &[]);
    let bi = state.hostile.battle.columns.index(slot).unwrap();
    assert!(!state.hostile.battle.columns.active[bi]);
}

#[test]
fn native_cached_facts_invalidate_equipment_and_latch_inactive_changes() {
    let (mut state, rider, _) = native_cache_fixture();
    let slot = state.entities.slot_of(rider).unwrap();
    state.entities.row_mut(slot).controls.no_ai = true;
    crate::tick::run_tick(&mut state, &[]);
    let bow = state
        .registry
        .items
        .id_of(&mc_data::Identifier::parse("minecraft:bow").unwrap())
        .unwrap();
    std::sync::Arc::make_mut(&mut state.entities.row_mut(slot).appearance).equipment[0] =
        Some(mc_data::ItemStack::new(bow, 1));
    crate::tick::run_tick(&mut state, &[]);
    let bi = state.hostile.battle.columns.index(slot).unwrap();
    assert!(state.hostile.battle.columns.ranged[bi]);
    assert!(state.hostile.battle.columns.equipment_dirty[bi]);
    state.entities.row_mut(slot).controls.no_ai = false;
    crate::tick::run_tick(&mut state, &[]);
    let bi = state.hostile.battle.columns.index(slot).unwrap();
    assert_eq!(
        state.hostile.battle.combat.fighters[bi].weapon,
        combat::Weapon::Bow
    );
    assert!(!state.hostile.battle.columns.equipment_dirty[bi]);
}

#[test]
fn native_cached_facts_invalidate_mounts_between_ticks() {
    let (mut state, rider, horse) = native_cache_fixture();
    let slot = state.entities.slot_of(horse).unwrap();
    let bi = state.hostile.battle.columns.index(slot).unwrap();
    assert!(!state.hostile.battle.columns.carried[bi]);
    cavalry::mount(&mut state, rider, horse).unwrap();
    crate::tick::run_tick(&mut state, &[]);
    let bi = state.hostile.battle.columns.index(slot).unwrap();
    assert!(state.hostile.battle.columns.carried[bi]);
}

#[test]
fn native_cached_facts_release_carried_when_the_rider_row_disappears() {
    let (mut state, rider, horse) = native_cache_fixture();
    // Keep horse's dense slot unchanged when remove swap-removes the rider.
    spawn(&mut state, 0, "minecraft:cow", [6.5, 64.0, 6.5]);
    cavalry::mount(&mut state, rider, horse).unwrap();
    step(&mut state);
    let horse_slot = state.entities.slot_of(horse).unwrap();
    let bi = state.hostile.battle.columns.index(horse_slot).unwrap();
    assert!(state.hostile.battle.columns.carried[bi]);
    drain_entity_views(&mut state);
    let rider_slot = state.entities.slot_of(rider).unwrap();
    state.entities.remove(rider_slot);
    assert_eq!(state.entities.slot_of(horse), Some(horse_slot));
    step(&mut state);
    let bi = state.hostile.battle.columns.index(horse_slot).unwrap();
    assert!(
        !state.hostile.battle.columns.carried[bi],
        "a valid cold-row cache must not retain vanished occupancy"
    );
}

#[test]
fn late_wire_fact_invalidation_precedes_the_views_drain() {
    let (mut state, rider, _) = native_cache_fixture();
    step(&mut state);
    let slot = state.entities.slot_of(rider).unwrap();
    // A canonical late-phase write after the frozen battle frame. Its wire
    // notification will be gone at the next battle frame, just as in run_tick.
    state.entities.row_mut(slot).controls.no_ai = true;
    let _ = drain_entity_views(&mut state);
    step(&mut state);
    let bi = state.hostile.battle.columns.index(slot).unwrap();
    assert!(!state.hostile.battle.columns.active[bi]);
}

#[test]
fn deferred_multi_dimension_commands_invalidate_facts_before_the_travel_drain() {
    let (mut state, rider, _) = native_cache_fixture();
    // A second dimension defers player commands to travel::finish, after the
    // tick's own publication drain; its refresh drains the wire feed again.
    let registry = std::sync::Arc::clone(&state.registry);
    let mut nether = crate::tick::TickState::new(
        std::sync::Arc::clone(&registry),
        crate::horde_bench::flat_world(&registry),
        2,
        512,
    );
    nether.dimension = crate::dimensions::Dimension::Nether;
    state
        .other_dimensions
        .insert(crate::dimensions::Dimension::Nether, Box::new(nether));
    let connection = mc_domain::ConnectionId(1);
    crate::tick::run_tick(
        &mut state,
        &[crate::boundary::PlayerInput::Join {
            connection,
            uuid: uuid::Uuid::from_u128(7),
            name: "battle-op".into(),
            permission_level: 2,
        }],
    );
    let slot = state.entities.slot_of(rider).unwrap();
    let bi = state.hostile.battle.columns.index(slot).unwrap();
    assert!(!state.hostile.battle.columns.ranged[bi]);
    let command = |command: &str| crate::boundary::PlayerInput::Command {
        connection,
        command: command.into(),
        permission_level: 2,
    };
    // The spawn makes the deferred work publish entity changes, so refresh
    // drains the rider's equipment notification together with it.
    crate::tick::run_tick(
        &mut state,
        &[
            command(
                "item replace entity @e[type=minecraft:husk] weapon.mainhand with minecraft:bow",
            ),
            command("summon minecraft:pig 12 64 4"),
        ],
    );
    let slot = state.entities.slot_of(rider).unwrap();
    let bow = state
        .registry
        .items
        .id_of(&mc_data::Identifier::parse("minecraft:bow").unwrap())
        .unwrap();
    assert_eq!(
        state.entities.row(slot).appearance.equipment[0]
            .as_ref()
            .map(|stack| stack.item_id),
        Some(bow),
        "the deferred command ran this tick"
    );
    crate::tick::run_tick(&mut state, &[]);
    let bi = state.hostile.battle.columns.index(slot).unwrap();
    assert!(
        state.hostile.battle.columns.ranged[bi],
        "the travel drain consumed the equipment change without invalidating battle facts"
    );
}

#[test]
fn fused_population_matches_the_native_sparse_scan_after_roster_changes() {
    let (mut state, rider, horse) = native_cache_fixture();
    let dead = spawn(&mut state, 1, "minecraft:husk", [6.5, 64.0, 6.5]);
    let zero = spawn(&mut state, 2, "minecraft:husk", [7.5, 64.0, 7.5]);
    let mismatch = spawn(&mut state, 2, "minecraft:husk", [9.5, 64.0, 9.5]);
    let gone = spawn(&mut state, 1, "minecraft:husk", [10.5, 64.0, 10.5]);
    state
        .hostile
        .battle
        .formation
        .add_regiment(
            formation::RegimentSpec {
                id: 11,
                faction: 1,
                origin: [6.5, 64.0, 6.5],
                facing: [0.0, 1.0],
                files: 4,
                frontage: 1.0,
                order: formation::Order::Hold,
            },
            &[dead, zero, mismatch, gone],
        )
        .unwrap();
    state
        .entities
        .body_mut(state.entities.slot_of(dead).unwrap())
        .alive = false;
    state
        .entities
        .row_mut(state.entities.slot_of(zero).unwrap())
        .health = 0.0;
    state.entities.remove(state.entities.slot_of(gone).unwrap());
    let tail_dead = spawn(&mut state, 3, "minecraft:husk", [13.5, 64.0, 13.5]);
    state
        .entities
        .body_mut(state.entities.slot_of(tail_dead).unwrap())
        .alive = false;
    spawn(&mut state, 3, "minecraft:husk", [14.5, 64.0, 14.5]);
    spawn(&mut state, 0, "minecraft:husk", [15.5, 64.0, 15.5]);
    let mut expected = UnitCounters::default();
    for round in 0..3 {
        if round == 1 {
            state
                .entities
                .set_faction(state.entities.slot_of(rider).unwrap(), 0);
            state
                .entities
                .set_faction(state.entities.slot_of(horse).unwrap(), 2);
        } else if round == 2 {
            state
                .entities
                .remove(state.entities.slot_of(mismatch).unwrap());
        }
        state.tick += 1;
        step(&mut state);
        expected.sample(&state.entities, state.tick);
        assert_eq!(unit_counters(&state.hostile), &expected, "round {round}");
    }
}

#[test]
fn twenty_thousand_registered_archers_use_one_regiment_candidate_per_decision() {
    let mut state = fixture();
    let mut battle = BattleState::default();
    for side in 1..=2_u16 {
        let pos = [if side == 1 { 4.0 } else { 12.0 }, 100.0, 4.0];
        for regiment in 0..10_u32 {
            let ids: Vec<_> = (0..1000)
                .map(|_| spawn(&mut state, side, "minecraft:skeleton", pos))
                .collect();
            for id in &ids {
                state
                    .entities
                    .row_mut(state.entities.slot_of(*id).unwrap())
                    .attack_reach = 220.0;
            }
            battle
                .formation
                .add_regiment(
                    formation::RegimentSpec {
                        id: u32::from(side) * 100 + regiment,
                        faction: side,
                        origin: pos,
                        facing: [if side == 1 { 1.0 } else { -1.0 }, 0.0],
                        files: 20,
                        frontage: 1.0,
                        order: formation::Order::Hold,
                    },
                    &ids,
                )
                .unwrap();
        }
    }
    let mut examined = 0;
    for tick in 0..10 {
        let frame = Frame {
            entities: &state.entities,
            registry: &state.registry,
            world: &state.world,
            tick,
        };
        battle.columns.prepare(
            &frame,
            &mut battle.formation,
            &mut battle.output.counters,
            &mut battle.population,
        );
        battle.formation.finish_preparation();
        targeting::update(&frame, &mut battle);
        assert_eq!(battle.work.retargeted, 2000);
        assert!(battle.work.examined <= battle.work.retargeted);
        assert!(battle.work.examined < 10_000);
        examined += battle.work.examined;
        eprintln!(
            "battle20k registered_archers tick={tick} retargeted={} examined={}",
            battle.work.retargeted, battle.work.examined
        );
        for (bi, target) in battle.columns.targets.iter().enumerate() {
            if let Some(target) = target {
                let slot = state.entities.slot_of(target.id).unwrap();
                assert!(enemies(
                    battle.columns.factions[bi],
                    state.entities.body(slot).faction
                ));
                assert!(target.distance <= 220.0);
            }
        }
    }
    assert!(
        examined > 0,
        "live enemy regiments must supply actual candidates"
    );
}

#[test]
fn tick_metrics_publish_staged_battle_counts_and_clear_them_after_reset() {
    let mut state = fixture();
    let first = spawn(&mut state, 1, "minecraft:cow", [1.0, 100.0, 1.0]);
    let second = spawn(&mut state, 2, "minecraft:cow", [2.0, 100.0, 1.0]);
    for id in [first, second] {
        let row = state.entities.row_mut(state.entities.slot_of(id).unwrap());
        row.persistent = true;
        row.controls.no_ai = true;
    }
    assert!(!state.hostile.battle.running);
    let (output, _, times) = crate::tick::run_tick(&mut state, &[]);
    let counts = times
        .battle
        .as_ref()
        .expect("staged rows are observable before start");
    assert_eq!(counts.units, 2);
    assert_eq!(counts.alive, vec![(1, 1), (2, 1)]);
    assert_eq!(unit_counters(&state.hostile).tick, output.tick);
    for id in [first, second] {
        state
            .entities
            .set_faction(state.entities.slot_of(id).unwrap(), 0);
    }
    let (_, _, times) = crate::tick::run_tick(&mut state, &[]);
    assert!(times.battle.is_none());
}

#[test]
fn native_battle_arrows_clear_allied_ranks_without_changing_unaffiliated_hits() {
    for (owner_faction, near_faction, near_hit, player) in [
        (1, 1, false, false),
        (1, 2, true, false),
        (0, 0, true, false),
        (1, 1, true, true),
    ] {
        let mut state = fixture();
        let chunks = (0..=8)
            .map(|z| (crate::boundary::ChunkPos { x: 0, z }, 0))
            .collect();
        state.world.ensure_blocking(&chunks);
        for z in 0..=8 {
            state.tickets.insert(
                format!("battle-arrow-regression-{z}"),
                (crate::boundary::ChunkPos { x: 0, z }, 0),
            );
        }
        state.refresh_active_chunks(state.tick);
        let owner = spawn(
            &mut state,
            owner_faction,
            "minecraft:husk",
            [8.5, 64.0, 8.5],
        );
        let near = if player {
            let connection = mc_domain::ConnectionId(1);
            crate::tick::run_tick(
                &mut state,
                &[crate::boundary::PlayerInput::Join {
                    connection,
                    uuid: uuid::Uuid::new_v4(),
                    name: "battle-arrow-player".into(),
                    permission_level: 0,
                }],
            );
            let id = state.connections.entity_of(connection).unwrap();
            let slot = state.entities.slot_of(id).unwrap();
            state.entities.set_pos(slot, [8.5, 64.0, 10.5]);
            state.entities.set_faction(slot, near_faction);
            state.entities.row_mut(slot).protected_until = 0;
            id
        } else {
            spawn(
                &mut state,
                near_faction,
                "minecraft:husk",
                [8.5, 64.0, 10.5],
            )
        };
        let enemy = spawn(&mut state, 2, "minecraft:husk", [8.5, 64.0, 128.5]);
        for id in [owner, near, enemy] {
            let slot = state.entities.slot_of(id).unwrap();
            let row = state.entities.row_mut(slot);
            row.controls.no_ai = true;
            row.persistent = true;
        }
        let owner_slot = state.entities.slot_of(owner).unwrap();
        let mut from = state.entities.pos(owner_slot);
        from[1] += state.entities.body(owner_slot).height * 0.85;
        let (velocity, _) = archery::aimed_arc(from, [8.5, 64.8, 128.5]).unwrap();
        crate::hostile::launch_arrow(&mut state, owner, from, velocity, 2.0).unwrap();
        let mut near_damage = 0;
        let mut enemy_damage = 0;
        for _ in 0..90 {
            let (output, _, _) = crate::tick::run_tick(&mut state, &[]);
            for event in &output.changes.entity_events {
                if let crate::boundary::EntityEvent::Damage { entity, .. } = event {
                    near_damage += usize::from(*entity == near);
                    enemy_damage += usize::from(*entity == enemy);
                }
            }
        }
        assert_eq!(
            near_damage > 0,
            near_hit,
            "owner={owner_faction} near={near_faction}"
        );
        assert_eq!(
            enemy_damage > 0,
            !near_hit,
            "owner={owner_faction} near={near_faction}"
        );
    }
}

pub(super) fn staged_flat_fixture(side: usize) -> crate::tick::TickState {
    let mut state = fixture();
    staging::execute(
        &mut state,
        &mut crate::boundary::ChangeSet::default(),
        [8.5, 64.0, 8.5],
        &staging::BattleCommand::Setup {
            seed: 42,
            count: side,
        },
    )
    .unwrap();
    let desired = state.desired_chunks();
    state.world.ensure_blocking(&desired);
    state.refresh_active_chunks(state.tick);
    for _ in 0..8 {
        crate::tick::run_tick(&mut state, &[]);
    }
    state
}

#[test]
fn stall_census_excludes_live_contact_but_not_blocked_or_stale_targets() {
    let mut state = staged_flat_fixture(100);
    let mut battle = std::mem::take(&mut state.hostile.battle);
    battle.columns.prepare(
        &Frame {
            entities: &state.entities,
            registry: &state.registry,
            world: &state.world,
            tick: 0,
        },
        &mut battle.formation,
        &mut battle.output.counters,
        &mut battle.population,
    );
    let start = battle.formation.regiments[0].start;
    let actor = battle.columns.slots[start].unwrap();
    let faction = state.entities.body(actor).faction;
    let target = battle
        .columns
        .slots
        .iter()
        .flatten()
        .copied()
        .find(|&slot| {
            let other = state.entities.body(slot).faction;
            other != 0 && other != faction
        })
        .unwrap();
    let target_id = state.entities.body(target).id;
    let actor_pos = state.entities.pos(actor);
    let target_pos = [actor_pos[0] + 1.0, actor_pos[1], actor_pos[2]];
    state.entities.set_pos(target, target_pos);
    battle.columns.targets.fill(None);
    battle.columns.targets[start] = Some(EnemyTarget {
        id: target_id,
        pos: target_pos,
        distance: 1.0,
    });
    for (index, member) in battle.formation.members.iter_mut().enumerate() {
        member.alive = index == start || index == start + 1;
        member.wounded = false;
        member.routing = false;
        member.anchor = [member.pos[0], member.pos[2]];
    }
    for expected in [(1, 1), (2, 2)] {
        let regiment = &mut battle.formation.regiments[0];
        regiment.anchor = [regiment.spec.origin[0] - 5.0, regiment.spec.origin[2]];
        regiment.gap = 10.0;
        regiment.morale.broken = false;
        let frame = Frame {
            entities: &state.entities,
            registry: &state.registry,
            world: &state.world,
            tick: formation::STALL_TICKS,
        };
        battle.formation.census_stalls(&frame, &battle.columns);
        assert_eq!(
            (battle.formation.advancing, battle.formation.stalled),
            expected
        );
        // A retained target that is no longer an enemy cannot hide a stall.
        state.entities.set_faction(target, 0);
    }
}

#[test]
fn native_tick_pursues_routed_enemies_only_for_the_staged_scenario() {
    use formation::Order;
    for staged in [true, false] {
        let mut state = staged_flat_fixture(100);
        staging::execute(
            &mut state,
            &mut crate::boundary::ChangeSet::default(),
            [8.5, 64.0, 8.5],
            &staging::BattleCommand::Start,
        )
        .unwrap();
        if !staged {
            state.tickets.remove(staging::OWNER);
        }
        let regiment_id = state
            .hostile
            .battle
            .formation
            .regiments
            .iter()
            .filter(|regiment| regiment.spec.faction == 1 && regiment.spec.order == Order::Advance)
            .max_by_key(|regiment| regiment.len)
            .unwrap()
            .spec
            .id;
        // A controlled native morale state, not a mocked staging callback.
        for regiment in &mut state.hostile.battle.formation.regiments {
            if regiment.spec.faction == 2 {
                regiment.morale.broken = true;
            }
        }
        for _ in 0..21 {
            crate::tick::run_tick(&mut state, &[]);
        }
        let regiment = state
            .hostile
            .battle
            .formation
            .regiments
            .iter()
            .find(|regiment| regiment.spec.id == regiment_id)
            .unwrap();
        assert!(regiment.enemy_routing);
        assert_eq!(
            regiment.spec.order,
            if staged {
                Order::Pursue
            } else {
                Order::Advance
            }
        );
        assert!(
            state
                .hostile
                .battle
                .formation
                .regiments
                .iter()
                .any(|regiment| regiment.spec.faction == 1 && regiment.spec.order == Order::Hold),
            "holding archers lost their order"
        );
    }
}

fn melee_contact(battle: &BattleState) -> bool {
    battle.formation.regiments.iter().any(|regiment| {
        !battle.columns.ranged[regiment.start]
            && regiment.enemy.is_some()
            && regiment.gap <= 6.0
            && !regiment.morale.broken
            && regiment.live_count > 0
    })
}

pub(super) fn native_battle_losses(
    state: &crate::tick::TickState,
) -> ([usize; 2], [usize; 2], usize) {
    let mut dead = [0; 2];
    let mut removed = [0; 2];
    let mut native_wounds = 0;
    for member in &state.hostile.battle.formation.members {
        let faction = state.hostile.battle.formation.regiments[member.regiment]
            .spec
            .faction;
        let i = usize::from(faction - 1);
        let health = state
            .entities
            .slot_of(member.id)
            .map(|slot| state.entities.row(slot).health)
            .filter(|health| *health > 0.0);
        dead[i] += usize::from(health.is_none());
        removed[i] += usize::from(health.is_none() || member.wounded);
        native_wounds += usize::from(member.wounded && health.is_some_and(|health| health < 20.0));
    }
    (dead, removed, native_wounds)
}

fn log_attrition(state: &crate::tick::TickState, elapsed: usize, engaged_ticks: u64) {
    let (dead, removed, native_wounds) = native_battle_losses(state);
    let minutes = engaged_ticks as f64 / (20.0 * 60.0);
    if minutes > 0.0 {
        eprintln!(
            "BATTLE_ATTRITION elapsed={elapsed} engaged_ticks={engaged_ticks} native_deaths={dead:?} removed={removed:?} native_wounds={native_wounds} deaths_per_engaged_minute={:?} removals_per_engaged_minute={:?}",
            dead.map(|count| count as f64 / minutes),
            removed.map(|count| count as f64 / minutes)
        );
    }
}

#[test]
#[ignore = "20k native three-minute contact curve; run explicitly in release"]
fn battle20k_reaches_melee_attrition_and_a_timed_first_break() {
    let mut state = staged_flat_fixture(10_000);
    staging::execute(
        &mut state,
        &mut crate::boundary::ChangeSet::default(),
        [8.5, 64.0, 8.5],
        &staging::BattleCommand::Start,
    )
    .unwrap();
    let mut contact = None;
    let mut first_break = None;
    let mut frontline = Vec::new();
    let mut strikes = 0;
    let mut parries = 0;
    let mut routing_at_150 = None;
    let mut active_front_ticks = vec![0u64; state.hostile.battle.formation.regiments.len()];
    let mut melee_kills = 0;
    let mut wounds = 0;
    let mut previous_losses = vec![(0, 0); state.hostile.battle.formation.regiments.len()];
    for _ in 0..6000 {
        crate::tick::run_tick(&mut state, &[]);
        let battle = &state.hostile.battle;
        let tick = battle.elapsed_ticks;
        melee_kills += battle.combat.work.killed;
        wounds += battle.combat.work.wounded;
        strikes += battle.combat.work.strikes;
        parries += battle.combat.work.parries;
        if first_break.is_none()
            && let Some((index, _)) = battle
                .formation
                .regiments
                .iter()
                .enumerate()
                .find(|(_, regiment)| regiment.morale.broken)
        {
            first_break = Some((tick, index, active_front_ticks[index]));
        }
        if contact.is_none() && melee_contact(battle) {
            contact = Some(tick);
            for (bi, member) in battle.formation.members.iter().enumerate() {
                let regiment = &battle.formation.regiments[member.regiment];
                if member.rank == 0
                    && !battle.columns.ranged[bi]
                    && regiment.gap <= 6.0
                    && !member.wounded
                    && state.entities.slot_of(member.id).is_some()
                {
                    frontline.push((bi, None));
                }
            }
        }
        if let Some(start) = contact {
            let elapsed = tick - start;
            for (bi, member) in battle.formation.members.iter().enumerate() {
                if !battle.columns.ranged[bi]
                    && battle.formation.can_attack_at(bi)
                    && battle.columns.targets[bi].is_some()
                {
                    active_front_ticks[member.regiment] += 1;
                }
            }
            if elapsed == 3000 {
                routing_at_150 = Some(
                    battle
                        .formation
                        .members
                        .iter()
                        .filter(|member| {
                            member.routing
                                && !member.wounded
                                && state
                                    .entities
                                    .slot_of(member.id)
                                    .is_some_and(|slot| state.entities.row(slot).health > 0.0)
                        })
                        .count(),
                );
            }
            for (bi, removed_at) in &mut frontline {
                let member = &battle.formation.members[*bi];
                if removed_at.is_none()
                    && (member.wounded || state.entities.slot_of(member.id).is_none())
                {
                    *removed_at = Some(elapsed);
                }
            }
            if elapsed.is_multiple_of(200) {
                log_regiment_activity(&state, elapsed as usize, &mut previous_losses);
            }
            if elapsed == 3600 {
                break;
            }
        }
    }
    let contact = contact.expect("native armies never reached melee contact");
    let elapsed = state.hostile.battle.elapsed_ticks - contact;
    assert_eq!(elapsed, 3600, "did not capture three contact minutes");
    let (first_break, first_regiment, first_active_ticks) =
        first_break.expect("no regiment broke within three contact minutes");
    let break_after_contact = first_break.saturating_sub(contact);
    assert!(!frontline.is_empty(), "no real native frontline samples");
    // Restricted mean: survivors are censored at the shot's end, so this is a
    // lower bound on wall-clock survival, not a claim about uncensored lifetimes.
    let mean_frontline_seconds = frontline
        .iter()
        .map(|(_, removed_at)| removed_at.unwrap_or(elapsed) as f64 / 20.0)
        .sum::<f64>()
        / frontline.len() as f64;
    let (dead, removed, native_wounds) = native_battle_losses(&state);
    let first_regiment = &state.hostile.battle.formation.regiments[first_regiment];
    let first_active_seconds =
        first_active_ticks as f64 / (20.0 * f64::from(first_regiment.spec.files));
    let routing_at_150 = routing_at_150.expect("missing 150-second routing sample");
    eprintln!(
        "BATTLE_FILM contact_tick={contact} first_break_tick={first_break} break_contact_ticks={break_after_contact} frontline_samples={} restricted_mean_frontline_seconds={mean_frontline_seconds} melee_kills={melee_kills} wounds={wounds} native_deaths={dead:?} native_removed={removed:?} native_wounds={native_wounds} strikes={strikes} parries={parries} first_regiment={} pulse_target_front_seconds_at_break={first_active_seconds} routing_at_150={routing_at_150} routing_fraction_at_150={}",
        frontline.len(),
        first_regiment.spec.id,
        routing_at_150 as f64 / 20_000.0
    );
    for (regiment, ticks) in state
        .hostile
        .battle
        .formation
        .regiments
        .iter()
        .zip(active_front_ticks)
    {
        eprintln!(
            "BATTLE_EXPOSURE id={} side={} pulse_target_front_seconds={}",
            regiment.spec.id,
            regiment.spec.faction,
            ticks as f64 / (20.0 * f64::from(regiment.spec.files))
        );
    }
    assert!(
        (1200..=1800).contains(&break_after_contact),
        "first break after {} contact seconds",
        break_after_contact as f64 / 20.0
    );
    assert!(mean_frontline_seconds >= 8.0, "{mean_frontline_seconds}");
    assert!(melee_kills >= 200, "melee_kills={melee_kills}");
    assert!(
        melee_kills + wounds >= 800,
        "melee removals={}",
        melee_kills + wounds
    );
    // 28de515e1 deliberately finishes wounded men; 9edae78e7 reduces press
    // removals fivefold. Count wounds inflicted, not survivors still wounded
    // at the end of the shot (the old 754accb61 film used a 60% wounded share).
    // Retain the original 100 nonfatal-removal budget within the unchanged
    // >=800 melee removals (12.5%). Combat's intended nonfatal shares are
    // 30% in the press and 10% in pursuit; this is an exposure floor, not a
    // fitted count of the wounded who happened to survive the whole shot.
    assert!(wounds >= 100, "wounds={wounds}");
    assert!(
        native_wounds > 0 && native_wounds as u64 <= wounds,
        "native_wounds={native_wounds}"
    );
    assert!(dead.into_iter().all(|count| count >= 50), "{dead:?}");
    assert!(removed.into_iter().all(|count| count >= 200), "{removed:?}");
}

/// In-process native tick diagnostic, not a paced/networked TPS or checkpoint
/// gate. Build in the ordinary lane; run its frozen release test binary in -p
/// with MC_CORE_PHASE_LOG=1 and retain host load alongside the receipt.
#[test]
#[ignore = "release battle phase diagnostic; run in the perf lane"]
fn battle_phase_micro() {
    assert!(std::env::var_os("MC_CORE_PHASE_LOG").is_some());
    let side =
        std::env::var("BATTLE_UNITS_PER_SIDE").map_or(10_000, |value| value.parse().unwrap());
    let ticks =
        std::env::var("BATTLE_MICRO_TICKS").map_or(200, |value| value.parse::<usize>().unwrap());
    assert!(ticks > 0);
    let mut state = staged_flat_fixture(side);
    let mut changes = crate::boundary::ChangeSet::default();
    let origin = [8.5, 64.0, 8.5];
    for running in [false, true] {
        if running {
            staging::execute(
                &mut state,
                &mut changes,
                origin,
                &staging::BattleCommand::Start,
            )
            .unwrap();
        }
        let phase_ticks = if running { ticks } else { ticks.min(100) };
        let mut samples = Vec::with_capacity(phase_ticks);
        let mut swings = 0;
        let mut strikes = 0;
        let mut kills = 0;
        let mut arrows = 0;
        let mut parries = 0;
        let mut wounds = 0;
        let mut friendly_hits = 0;
        let mut enemy_hits = 0;
        let mut engaged_ticks = 0;
        let mut previous_losses = vec![(0, 0); state.hostile.battle.formation.regiments.len()];
        for elapsed in 1..=phase_ticks {
            let (output, _, _) = crate::tick::run_tick(&mut state, &[]);
            for event in &output.changes.entity_events {
                let crate::boundary::EntityEvent::Damage {
                    entity,
                    cause: Some(cause),
                    ..
                } = event
                else {
                    continue;
                };
                let Some(victim) = state.entities.slot_of_any(*entity) else {
                    continue;
                };
                let Some(attacker) = state.entities.slot_of_any(*cause) else {
                    continue;
                };
                let a = state.entities.body(attacker).faction;
                let b = state.entities.body(victim).faction;
                if a != 0 && b != 0 {
                    friendly_hits += u64::from(a == b);
                    enemy_hits += u64::from(a != b);
                }
            }
            let work = state.hostile.battle.combat.work;
            swings += work.swings;
            strikes += work.strikes;
            kills += work.killed;
            arrows += work.arrows;
            parries += work.parries;
            wounds += work.wounded;
            if running {
                engaged_ticks += u64::from(melee_contact(&state.hostile.battle));
            }
            if elapsed % 200 == 0 || elapsed == phase_ticks {
                eprintln!(
                    "BATTLE_ACTIVITY running={running} elapsed={elapsed} swings={swings} strikes={strikes} parries={parries} melee_kills={kills} wounds={wounds} arrows={arrows} friendly_hits={friendly_hits} enemy_hits={enemy_hits}"
                );
                if running {
                    log_regiment_activity(&state, elapsed, &mut previous_losses);
                    log_attrition(&state, elapsed, engaged_ticks);
                }
            }
            samples.push(state.hostile.battle.timings);
        }
        let percentile = |pick: fn(Timings) -> u64, percentile: usize| {
            let mut values: Vec<_> = samples.iter().copied().map(pick).collect();
            values.sort_unstable();
            values[((values.len() - 1) * percentile) / 100]
        };
        eprintln!(
            "BATTLE_MICRO side={side} running={running} ticks={phase_ticks} units={} total_us_p50={} total_us_p95={} total_us_p99={} counters_us_p95={} formation_us_p95={} columns_us_p95={} targets_us_p95={} steering_us_p95={} combat_us_p95={} morale_us_p95={} projection_us_p95={} emit_us_p95={}",
            unit_counters(&state.hostile).units,
            percentile(|t| t.total_us, 50),
            percentile(|t| t.total_us, 95),
            percentile(|t| t.total_us, 99),
            percentile(|t| t.counters_us, 95),
            percentile(|t| t.formation_us, 95),
            percentile(|t| t.columns_us, 95),
            percentile(|t| t.targeting_us, 95),
            percentile(|t| t.steering_us, 95),
            percentile(|t| t.combat_us, 95),
            percentile(|t| t.morale_us, 95),
            percentile(|t| t.projection_us, 95),
            percentile(|t| t.emit_us, 95),
        );
    }
}

fn log_regiment_activity(
    state: &crate::tick::TickState,
    elapsed: usize,
    previous_losses: &mut [(usize, usize)],
) {
    let battle = &state.hostile.battle;
    for (ri, regiment) in battle.formation.regiments.iter().enumerate() {
        let mut alive = 0;
        let mut moving = 0;
        let mut targets = 0;
        let mut resting = 0;
        let mut front = [0.0; 3];
        let mut front_count = 0;
        let mut ammunition = 0_u64;
        let mut wounded = 0;
        for bi in regiment.start..regiment.start + regiment.len {
            let member = &battle.formation.members[bi];
            let Some(slot) = state.entities.slot_of(member.id) else {
                continue;
            };
            if state.entities.row(slot).health <= 0.0 {
                continue;
            }
            alive += 1;
            moving += usize::from(state.entities.vel(slot).iter().any(|v| *v != 0.0));
            resting +=
                usize::from(state.entities.motion_flags(slot) & crate::entities::MOTION_REST != 0);
            targets += usize::from(battle.columns.targets.get(bi).is_some_and(Option::is_some));
            wounded += usize::from(member.wounded);
            ammunition += u64::from(battle.combat.fighters[bi].arrows);
            if member.rank == 0 {
                let pos = state.entities.pos(slot);
                for axis in 0..3 {
                    front[axis] += pos[axis];
                }
                front_count += 1;
            }
        }
        if front_count != 0 {
            front = front.map(|v| v / front_count as f64);
        }
        let pulsing = regiment
            .sections
            .iter()
            .filter(|section| section.pulse_until > battle.elapsed_ticks)
            .count();
        eprintln!(
            "BATTLE_REGIMENT elapsed={elapsed} id={} side={} order={:?} alive={alive} dead={} moving={moving} rest_hint={resting} targets={targets} wounded={wounded} ammunition={ammunition} origin={:?} front={front:?} gap={} enemy={:?} speed={} stamina={} morale={} broken={} pulsing={pulsing}",
            regiment.spec.id,
            regiment.spec.faction,
            regiment.spec.order,
            regiment.len - alive,
            regiment.spec.origin,
            regiment.gap,
            regiment.enemy_regiment,
            regiment.speed,
            regiment.stamina,
            regiment.morale.value,
            regiment.morale.broken
        );
        let dead = regiment.len - alive;
        let removed = dead + wounded;
        eprintln!(
            "BATTLE_WINDOW elapsed={elapsed} id={} side={} deaths={} removals={}",
            regiment.spec.id,
            regiment.spec.faction,
            dead as i64 - previous_losses[ri].0 as i64,
            removed as i64 - previous_losses[ri].1 as i64
        );
        previous_losses[ri] = (dead, removed);
    }
}

/// G2 contact rework: a steady rear-rank man with an enemy at his shoulder
/// (mixing, flanks, gaps) takes that enemy as his target and counts as
/// fighting; before it only the front rank searched and rear ranks stood idle
/// next to the enemy.
#[test]
fn rear_rank_soldier_with_an_enemy_in_reach_targets_it_and_counts_as_fighting() {
    let mut state = fixture();
    let mut battle = BattleState::default();
    // Two files, three ranks two blocks apart: z 4 (front), 2, 0.
    let red: Vec<_> = (0..6)
        .map(|i| {
            let pos = [4.0 + (i % 2) as f64, 100.0, 4.0 - 2.0 * (i / 2) as f64];
            spawn(&mut state, 1, "minecraft:zombie", pos)
        })
        .collect();
    battle
        .formation
        .add_regiment(
            formation::RegimentSpec {
                id: 1,
                faction: 1,
                origin: [4.5, 100.0, 4.0],
                facing: [0.0, 1.0],
                files: 2,
                frontage: 1.0,
                order: formation::Order::Advance,
            },
            &red,
        )
        .unwrap();
    // A lone enemy among the last rank, half a block ahead of it and between
    // its two men (inside the fixture's active chunk), 3.5 blocks from the
    // front; the rank ahead stands 1.5 blocks from him, out of reach.
    let blue = spawn(&mut state, 2, "minecraft:zombie", [4.5, 100.0, 0.5]);
    let rear = state.entities.slot_of(red[5]).unwrap();
    let mut out = Output::default();
    for tick in 0..RETARGET_TICKS {
        let frame = Frame {
            entities: &state.entities,
            registry: &state.registry,
            world: &state.world,
            tick,
        };
        battle.columns.prepare(
            &frame,
            &mut battle.formation,
            &mut battle.output.counters,
            &mut battle.population,
        );
        battle.formation.finish_preparation();
        targeting::update(&frame, &mut battle);
        combat::step(&frame, &mut battle, &mut out);
        // red[4], red[5] and blue are within the vanilla mob melee reach
        // (boxes grown by sqrt(2.04) - 0.6) on every tick, with or without a
        // target acquired yet; the rank in front (two blocks) is not.
        assert_eq!(battle.combat.work.in_weapon_reach, 3, "tick {tick}");
    }
    assert_eq!(
        battle.formation.context(red[5]).map(|c| c.front_rank),
        Some(false)
    );
    let target = battle
        .columns
        .target(rear)
        .expect("a rear-rank man searches for the enemy beside him");
    assert_eq!(target.id, blue);
    let work = battle.combat.work;
    assert_eq!(work.fighting, 3, "{work:?}");
    // A wavering man standing guard (shield up) fights; a fugitive does not;
    // a parried stagger stays inside the fight window, a long one leaves it.
    let member = |id| {
        battle
            .formation
            .members
            .iter()
            .position(|m| m.id == id)
            .unwrap()
    };
    let (wavering, fugitive) = (member(red[5]), member(red[4]));
    battle.formation.members[wavering].wavering = true;
    battle.formation.members[fugitive].routing = true;
    let mut combat_state = std::mem::take(&mut battle.combat);
    for (tick, stagger, fighting) in [
        (RETARGET_TICKS, false, 2),
        (RETARGET_TICKS + 1, true, 2),
        (RETARGET_TICKS + 40, true, 0),
    ] {
        if stagger {
            for fighter in &mut combat_state.fighters {
                fighter.action = combat::Action::Stagger { until: u64::MAX };
            }
        }
        let frame = Frame {
            entities: &state.entities,
            registry: &state.registry,
            world: &state.world,
            tick,
        };
        combat::count_fighting(&frame, &battle, &mut combat_state);
        assert_eq!(combat_state.work.in_weapon_reach, 3, "tick {tick}");
        assert_eq!(combat_state.work.fighting, fighting, "tick {tick}");
    }
}

/// Vanilla 26.3 mob melee reach (`Mob.isWithinMeleeAttackRange`, local javap):
/// an iron spear (attack_range 2..4.5, mob factor 0.5) reaches a target whose
/// box lies beyond the soldier's box grown by 1 and within it grown by 2.25; a
/// sword, without the component, reaches within the box grown by the mob
/// default sqrt(2.04) - 0.6. Decision, impact and telemetry share this test.
#[test]
fn melee_range_follows_the_held_items_attack_range_as_for_a_mob() {
    let mut state = fixture();
    let range_of = |state: &crate::tick::TickState, item: &str| {
        faction::melee_reach(
            state
                .registry
                .item_facts
                .get(&mc_data::Identifier::parse(item).unwrap())
                .and_then(|facts| facts.attack_range),
        )
    };
    let spear = range_of(&state, "minecraft:iron_spear");
    assert_eq!(
        spear,
        mc_melee_range::MeleeReach {
            min: 1.0,
            max: 2.25
        }
    );
    let sword = range_of(&state, "minecraft:iron_sword");
    assert_eq!(sword, mc_melee_range::MeleeReach::mob(None));
    assert!((sword.max - (2.04_f32.sqrt() as f64 - 0.6)).abs() < 1e-6);
    let actor = spawn(&mut state, 1, "minecraft:zombie", [4.0, 100.0, 4.0]);
    let target = spawn(&mut state, 2, "minecraft:zombie", [5.0, 100.0, 4.0]);
    let (a, t) = (
        state.entities.slot_of(actor).unwrap(),
        state.entities.slot_of(target).unwrap(),
    );
    // Centre distance along x; 0.3-block half-widths on both sides.
    for (dx, spear_hits, sword_hits) in [
        (1.0, false, true),  // inside the spear's minimum, inside sword reach
        (1.5, false, false), // 1.5 < 0.6 + 1.0: still inside the spear's minimum
        (2.0, true, false),  // inside the spear window, past sword reach
        (2.8, true, false),  // 2.8 < 0.6 + 2.25
        (2.9, false, false), // past both
    ] {
        state.entities.set_pos(t, [4.0 + dx, 100.0, 4.0]);
        assert_eq!(
            faction::in_melee_range(&state.entities, a, t, spear),
            spear_hits,
            "spear dx={dx}"
        );
        assert_eq!(
            faction::in_melee_range(&state.entities, a, t, sword),
            sword_hits,
            "sword dx={dx}"
        );
    }
}

/// One battle tick of the decision pipeline at `tick`, as the tick owner runs it.
fn battle_tick(
    state: &crate::tick::TickState,
    battle: &mut BattleState,
    out: &mut Output,
    tick: u64,
) {
    let frame = Frame {
        entities: &state.entities,
        registry: &state.registry,
        world: &state.world,
        tick,
    };
    battle.columns.prepare(
        &frame,
        &mut battle.formation,
        &mut battle.output.counters,
        &mut battle.population,
    );
    battle.formation.finish_preparation();
    targeting::update(&frame, battle);
    combat::step(&frame, battle, out);
}

/// The in-reach counter takes any enemy within the melee range, not only the
/// nearest: a spearman whose nearest enemy stands inside his minimum still
/// reaches a farther one in his window.
#[test]
fn spearman_with_the_nearest_enemy_inside_his_minimum_reaches_a_farther_one() {
    let mut state = fixture();
    let mut battle = BattleState::default();
    let red = spawn(&mut state, 1, "minecraft:zombie", [4.0, 100.0, 4.0]);
    // Nearest: one block beside him, inside the spear's minimum (0.6 + 1.0).
    spawn(&mut state, 2, "minecraft:zombie", [5.0, 100.0, 4.0]);
    // Farther: two blocks ahead, inside the spear window (0.6 + 2.25), past
    // the sword default (0.6 + 0.83).
    spawn(&mut state, 2, "minecraft:zombie", [4.0, 100.0, 6.0]);
    let mut out = Output::default();
    battle_tick(&state, &mut battle, &mut out, 0);
    let bi = battle
        .columns
        .index(state.entities.slot_of(red).unwrap())
        .unwrap();
    battle.combat.fighters[bi].range = mc_melee_range::MeleeReach {
        min: 1.0,
        max: 2.25,
    };
    let mut combat_state = std::mem::take(&mut battle.combat);
    let frame = Frame {
        entities: &state.entities,
        registry: &state.registry,
        world: &state.world,
        tick: 1,
    };
    combat::count_fighting(&frame, &battle, &mut combat_state);
    // The spearman and the near enemy (sword reach); the far one reaches no one.
    assert_eq!(combat_state.work.in_weapon_reach, 2);
}

/// Human reaction: a man who first finds an enemy within reach stands guard at
/// least four ticks before his first decision, whatever his decision phase.
#[test]
fn first_blow_waits_for_a_human_reaction() {
    let mut state = fixture();
    let mut battle = BattleState::default();
    // Forty pairs one block apart inside the fixture's active chunk (pairs two
    // blocks apart sideways, three between rows, out of each other's reach):
    // every decision phase of the 20-tick cadence is held by some man.
    let men: Vec<_> = (0..40)
        .flat_map(|i| {
            let (x, z) = (1.0 + 2.0 * f64::from(i % 8), 1.0 + 3.0 * f64::from(i / 8));
            [
                spawn(&mut state, 1, "minecraft:zombie", [x, 100.0, z]),
                spawn(&mut state, 2, "minecraft:zombie", [x, 100.0, z + 1.0]),
            ]
        })
        .collect();
    let mut out = Output::default();
    let mut first_windup = vec![None; men.len()];
    for tick in 0..60 {
        battle_tick(&state, &mut battle, &mut out, tick);
        for (i, id) in men.iter().enumerate() {
            let bi = battle
                .columns
                .index(state.entities.slot_of(*id).unwrap())
                .unwrap();
            if matches!(
                battle.combat.fighters[bi].action,
                combat::Action::Windup { .. }
            ) {
                first_windup[i].get_or_insert(tick);
            }
        }
    }
    let swung: Vec<u64> = first_windup.iter().flatten().copied().collect();
    assert!(swung.len() >= 10, "{first_windup:?}");
    assert!(swung.iter().all(|&tick| tick >= 4), "{first_windup:?}");
}

/// Vanilla 26.3 `Entity.positionRider`: a husk on a horse sits at the horse's
/// PASSENGER point (1.44375) less his VEHICLE point (`ridingOffset(-0.7)`),
/// 0.74375 above the horse's feet. His strike box joins the horse's sideways
/// at his own height: an enemy whose box ends below his seat is out of reach
/// however close, one level with him is in reach from the horse's flank.
#[test]
fn husk_rides_at_the_vanilla_seat_and_strikes_from_it() {
    let mut state = fixture();
    let rider = spawn(&mut state, 1, "minecraft:husk", [4.5, 100.0, 4.5]);
    let horse = spawn(&mut state, 1, "minecraft:horse", [6.5, 100.0, 6.5]);
    cavalry::mount(&mut state, rider, horse).unwrap();
    let (r, h) = (
        state.entities.slot_of(rider).unwrap(),
        state.entities.slot_of(horse).unwrap(),
    );
    let seat = f64::from(1.443_75_f32) - f64::from(0.7_f32);
    let (rp, hp) = (state.entities.pos(r), state.entities.pos(h));
    assert_eq!([rp[0], rp[2]], [hp[0], hp[2]]);
    assert!(
        (rp[1] - hp[1] - seat).abs() < 1e-12,
        "seat {}",
        rp[1] - hp[1]
    );
    let reach = mc_melee_range::MeleeReach::mob(None);
    // 1.6 blocks from the horse's centre: past the husk's own box grown by
    // the reach (0.3 + 0.83), within the horse's (0.7 + 0.83).
    let level = spawn(
        &mut state,
        2,
        "minecraft:zombie",
        [6.5 + 1.6, hp[1] + seat, 6.5],
    );
    let level = state.entities.slot_of(level).unwrap();
    assert!(faction::in_melee_range(&state.entities, r, level, reach));
    // A man 1.96 lower: his box (1.95 tall) ends under the rider's seat.
    state
        .entities
        .set_pos(level, [6.5 + 1.0, hp[1] + seat - 1.96, 6.5]);
    assert!(!faction::in_melee_range(&state.entities, r, level, reach));
    state
        .entities
        .set_pos(level, [6.5 + 1.0, hp[1] + seat - 1.9, 6.5]);
    assert!(faction::in_melee_range(&state.entities, r, level, reach));
}

// --- FACTION-LOOKUP narrow form: indexed faction tables (B1/B2) ---

/// 64 factions in a shuffled arrival order with several units each; the
/// independent oracle is a BTreeMap (never `UnitCounters::sample`, which calls
/// the same `record`).
fn sixty_four_faction_units() -> Vec<(u16, bool)> {
    let mut seed = 0x64_0f_0f_0f_u64;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    let mut units = Vec::new();
    for faction in 1..=64u16 {
        for _ in 0..(next() % 3 + 1) {
            units.push((faction, next() % 2 == 0));
        }
    }
    // Shuffle the arrival order without touching the multiset.
    for index in (1..units.len()).rev() {
        let other = (next() as usize) % (index + 1);
        units.swap(index, other);
    }
    units
}

#[test]
fn faction_population_matches_a_btreemap_oracle_at_sixty_four_factions() {
    let units = sixty_four_faction_units();
    let mut counts = UnitCounters::default();
    let mut oracle: std::collections::BTreeMap<u16, u64> = std::collections::BTreeMap::new();
    for (faction, alive) in &units {
        counts.record(*faction, *alive);
        *oracle.entry(*faction).or_default() += u64::from(*alive);
    }
    counts.finish();
    let expected: Vec<FactionAlive> = oracle
        .iter()
        .map(|(faction, alive)| FactionAlive {
            faction: *faction,
            alive: *alive,
        })
        .collect();
    assert_eq!(counts.alive_per_faction, expected);
    assert_eq!(counts.units, units.len() as u64);
}

#[test]
fn faction_probes_stay_logarithmic_per_sample_and_per_rebuild() {
    use std::sync::atomic::Ordering;
    // `FACTION_COMPARES` is process-global; the deltas below are exact under
    // nextest's per-test process isolation, not under a shared thread pool.
    // Both tables answer through `faction_cmp`; the bound is what a sorted probe
    // needs (ceil(log2(len+1)) = 8 for at most 192 rows), not what the pre-fix
    // per-unit faction scan visits.
    let units = sixty_four_faction_units();
    let bound = units.len() * 9;
    let before = FACTION_COMPARES.load(Ordering::Relaxed);
    let mut counts = UnitCounters::default();
    for (faction, alive) in &units {
        counts.record(*faction, *alive);
    }
    let compares = FACTION_COMPARES.load(Ordering::Relaxed) - before;
    // The first sample inserts into an empty table and compares nothing.
    assert!(
        compares <= bound && compares >= units.len().saturating_sub(1),
        "{compares} faction comparisons for {} samples; a sorted probe stays within {bound}",
        units.len()
    );

    let rows: Vec<Unit> = units
        .iter()
        .enumerate()
        .map(|(index, (faction, _))| unit(index as i32 + 1, *faction, index as f64, 64.0, 0.0))
        .collect();
    let bound = rows.len() * 9;
    let before = FACTION_COMPARES.load(Ordering::Relaxed);
    let mut grid = TargetGrid::default();
    grid.rebuild(rows.iter().copied());
    let compares = FACTION_COMPARES.load(Ordering::Relaxed) - before;
    assert!(
        compares <= bound && compares >= rows.len().saturating_sub(1),
        "{compares} faction comparisons for {} rebuild rows; a sorted probe stays within {bound}",
        rows.len()
    );
}

#[test]
fn target_grid_publishes_the_ascending_distinct_faction_set() {
    let units: Vec<Unit> = sixty_four_faction_units()
        .into_iter()
        .enumerate()
        .map(|(index, (faction, _))| unit(index as i32 + 1, faction, index as f64, 64.0, 0.0))
        .collect();
    let mut grid = TargetGrid::default();
    grid.rebuild(units.iter().copied());
    let mut distinct: Vec<u16> = units.iter().map(|unit| unit.faction).collect();
    distinct.sort_unstable();
    distinct.dedup();
    assert_eq!(grid.factions(), distinct.as_slice());
}
