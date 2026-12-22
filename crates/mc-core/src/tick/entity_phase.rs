//! Entity phase: worker row preparation, parallel `step_entity` and pickup
//! intent collection. Resolve living-body contact in slot order after the join.

use super::*;

mod coreperf;
mod land_route;
mod livestock;
mod mob_push;
mod pickup_tiles;
mod prepare;
mod rest;
pub(super) mod sounds;
mod step;
mod worker;
pub(crate) use coreperf::coreperf_block_region;
use coreperf::{coreperf_active_chunks, coreperf_index, coreperf_region, coreperf_slot_region};
pub(super) use coreperf::{coreperf_damage_observation, coreperf_productive_changes};
pub(super) use prepare::*;
pub(super) use rest::*;
pub(super) use step::*;
pub(super) use worker::{EntityPhaseScratch, MoveWrite, ReadRow};
use worker::{RareMotion, RestProofs};

#[cfg(test)]
#[path = "../entity_phase_tests.rs"]
mod entity_phase_tests;

#[cfg(test)]
#[path = "../sensor_bench_tests.rs"]
mod sensor_bench_tests;

#[cfg(test)]
#[path = "../entity_prephase_tests.rs"]
mod entity_prephase_tests;

/// Entity phase: every simulated entity reads the snapshot and emits its own
/// next state plus intents. Parallel by data over scoped threads; workers
/// return owned writes applied in slot order afterwards. No locks: the only
/// synchronization is the scope join.
pub(super) fn run_entity_phase(state: &mut TickState, sim: bool) -> Vec<Intent> {
    #[cfg(all(test, debug_assertions))]
    sensor_bench_tests::COUNTS.set((0, 0));
    let pre_start = std::time::Instant::now();
    let mut laps = Laps::new(std::env::var_os("MC_CORE_PHASE_LOG").is_some(), pre_start);
    if sim {
        crate::contact_hazards::hurt_by_water(state);
        crate::enderman::tick(state);
    }
    let battle_intents = if sim {
        crate::battle::step(state)
    } else {
        Vec::new()
    };
    laps.lap("battle");
    laps.lap("pre");
    state.entities.prepare_motion_hints(&state.registry);
    laps.lap("motion_hints");
    let unchanged_since = state.entity_phase_revision;
    state.entity_phase_revision = state.world.revision_now();
    let EntityPhaseScratch {
        mut rows,
        writes: mut ordered,
        mut specials,
        mut players,
        mut activation,
        mut activation_grid,
        mut periods,
        mut resting,
        mut pushes,
        mut parts,
        mut fluid,
        coreperf: _,
        mut rest_proofs,
        mut land_goals,
        mut arms,
    } = std::mem::take(&mut state.entity_phase_scratch);
    periods.resize(state.entities.len(), 0);
    rest_proofs.begin(state.entities.len(), state.entity_phase_revision);
    let mut admitted = 0;
    let perf_index = coreperf_index();
    let mut perf_counts = perf_index.map(|_| HashMap::default());
    if let (Some(index), Some(counts)) = (perf_index, &mut perf_counts) {
        coreperf_active_chunks(
            index,
            state
                .world
                .active_positions()
                .filter(|chunk| state.world.is_active(chunk.x, chunk.z))
                .map(|chunk| (chunk.x, chunk.z)),
            counts,
        );
    }
    // Compact flags preserve synthetic player bodies without PlayerState,
    // including global motion admission for players outside active chunks.
    for slot in state.entities.motion_slots(MOTION_OWNED | MOTION_PLAYER) {
        periods[slot.0 as usize] = 1;
        admitted += 1;
        if state.entities.motion_flags(slot) & MOTION_ALIVE != 0 {
            players.push((state.entities.body(slot).id, state.entities.pos(slot)));
        }
    }
    laps.lap("player_motion");
    mark_activation_periods(&players, &mut activation, &mut activation_grid);
    laps.lap("activation");
    // Exact, mostly active membership lets hot flags/positions replace per-ID
    // index traversal even when a few occupied chunks are inactive.
    if !sim {
        // Frozen (`/tick freeze`): only player bodies step; every other
        // entity keeps its position, velocity and timers.
    } else if prefer_dense_entity_admission(state) {
        if perf_index.is_some() {
            // Per-region attribution needs the serial visit order and `state`.
            admitted += dense_period_marks(
                &state.entities,
                &state.world,
                &activation,
                0,
                &mut periods,
                |slot| {
                    if let (Some(index), Some(counts)) = (perf_index, &mut perf_counts)
                        && let Some(region) = coreperf_slot_region(index, state, slot)
                    {
                        coreperf_region(counts, region).motion_admitted += 1;
                    }
                },
            );
        } else {
            let parallel = periods.len() >= PARALLEL_PREP_MIN;
            admitted += mark_dense_admission(
                &state.entities,
                &state.world,
                &activation,
                &mut periods,
                parallel,
            );
        }
    } else {
        // Preserve the indexed union and period order for old type-transition
        // entries rather than silently replacing them with current positions.
        for chunk in state.world.active_positions() {
            if !state.world.is_active(chunk.x, chunk.z) {
                continue;
            }
            let period = activation
                .get(&(chunk.x, chunk.z))
                .copied()
                .unwrap_or(MOB_FAR_PERIOD) as u8;
            state.entities.for_each_slot_in_chunk(chunk, |slot| {
                let flags = state.entities.motion_flags(slot);
                if flags & MOTION_OWNED != 0 && flags & MOTION_PLAYER == 0 {
                    let mark = &mut periods[slot.0 as usize];
                    if *mark == 0
                        && let (Some(index), Some(counts)) = (perf_index, &mut perf_counts)
                        && let Some(region) = coreperf_slot_region(index, state, slot)
                    {
                        coreperf_region(counts, region).motion_admitted += 1;
                    }
                    admitted += usize::from(*mark == 0);
                    *mark = period;
                }
            });
        }
    }
    laps.lap("admission");
    if sim {
        crate::hostile::refresh_targets(state);
        companion_travel::prepare(state, &periods);
        crate::special_mobs::ghast::prepare(state, &periods);
    }
    let targets_empty = !crate::hostile::has_live_targets(state);
    // Reuse the sensor's current resident table before admission. Any
    // candidate conservatively wakes decision ticks, even out of range or
    // occluded: normal sensor cadence catches same-chunk range crossings,
    // spawn, teleport and dimension travel without a cached wake dependency.
    let villagers = if admitted == 0 {
        Vec::new()
    } else {
        resident_villager_targets(&state.entities)
    };
    laps.lap("targets_villagers");
    rows.reserve(admitted);
    let mut prepared = PrepChunk {
        rows: std::mem::take(&mut rows),
        specials: std::mem::take(&mut specials),
        resting: std::mem::take(&mut resting),
        rare: Vec::new(),
        summary: PrepSummary::default(),
        parts: std::mem::take(&mut parts),
        fluid,
    };
    // Even a motionless observer can be a player-grid consumer. Share the
    // same target order and access rules between rest admission and steps.
    let grid = mc_target_grid::TargetGrid::for_consumers;
    let passive_players = grid(&players, admitted - players.len());
    prepare_rows(
        state,
        &periods,
        &PrepEnv {
            passive: Some(&passive_follow::Context::new(state, &passive_players)),
            targets_empty,
            villagers_empty: villagers.is_empty(),
            unchanged_since,
            rest_proofs: Some(&rest_proofs),
        },
        admitted >= PARALLEL_PREP_MIN,
        &mut prepared,
    );
    laps.lap("prepare_rows");
    let PrepSummary {
        has_dolphin,
        consumers,
        cow_cells,
    } = std::mem::take(&mut prepared.summary);
    PrepChunk {
        rows,
        specials,
        resting,
        parts,
        fluid,
        ..
    } = prepared;
    if let (Some(index), Some(counts)) = (perf_index, &mut perf_counts) {
        for row in &rows {
            if let Some(region) = coreperf_slot_region(index, state, row.slot) {
                coreperf_region(counts, region).motion_full += 1;
            }
        }
        for &slot in &resting {
            if let Some(region) = coreperf_slot_region(index, state, slot) {
                coreperf_region(counts, region).motion_resting += 1;
            }
        }
        for &(id, special) in &specials {
            if special == crate::hostile::Special::Projectile
                && let Some(slot) = state.entities.slot_of(id)
            {
                let chunk = state.entities.chunk_of(slot);
                if let Some(&region) = index.chunks.get(&(chunk.x, chunk.z)) {
                    coreperf_region(counts, region).projectile_candidates += 1;
                }
            }
        }
    }
    let coreperf = perf_counts.map(|counts| {
        std::sync::Arc::new(crate::boundary::CorePerfTick {
            tick: state.tick + 1,
            resident_entities: state.entities.len(),
            xp_orbs_processed: 0,
            regions: counts.into_values().collect(),
            ..Default::default()
        })
    });
    laps.lap("prep_summary");
    if rows.is_empty() && resting.is_empty() {
        periods.clear();
        activation.clear();
        if sim {
            land_goals.begin_writeback(state.tick);
        }
        state.entity_phase_scratch = EntityPhaseScratch {
            land_goals,
            rows,
            writes: ordered,
            specials,
            players,
            activation,
            activation_grid,
            periods,
            resting,
            pushes,
            parts,
            fluid,
            coreperf,
            rest_proofs,
            arms,
        };
        return Vec::new();
    }
    let golem_targets = if consumers[3] != 0 {
        crate::villager::defense::targets(state)
    } else {
        Vec::new()
    };
    laps.lap("golem_targets");
    let world = &state.world;
    let registry = &state.registry;
    let chunk_loaded = |x: i32, z: i32| world.has_chunk(x.div_euclid(16), z.div_euclid(16));
    let tick = state.tick;
    let chunk_revision = |cx: i32, cz: i32| world.chunk_revision(cx, cz);
    let dolphin_toys: Vec<[f64; 3]> = if has_dolphin {
        rows.iter()
            .filter(|row| row.item_entity && row.alive && row.pickup_ready)
            .map(|row| row.pos)
            .collect()
    } else {
        Vec::new()
    };
    // Chase targets: vanilla monsters ignore creative and spectator players.
    let targets: Vec<(EntityId, [f64; 3])> = players
        .iter()
        .filter(|(id, _)| {
            state.players.get(id).is_some_and(|player| {
                !player.creative()
                    && !player.spectator()
                    && !state.session_locked(player.connection)
            })
        })
        .copied()
        .collect();
    let piglin_targets: Vec<_> = if crate::piglin::piglin_present(state) {
        targets
            .iter()
            .filter(|(id, _)| !crate::piglin::wears_gold(state, *id))
            .copied()
            .collect()
    } else {
        Vec::new()
    };
    let zoglin_targets: Vec<_> = if consumers[4] != 0 {
        state
            .entities
            .slots()
            .filter_map(|slot| {
                let body = state.entities.body(slot);
                let EntityKind::Mob { type_id } = body.kind else {
                    return None;
                };
                (body.alive
                    && state.entities.row(slot).health > 0.0
                    && !crate::axolotl::playing_dead(state.entities.row(slot))
                    && mc_data::entity_types::entity_type_contract_26_1_2_by_protocol_id(
                        mc_blueprint::wire_type_id(type_id),
                    )
                    .is_some_and(|contract| {
                        contract.behavior.archetype
                            == mc_data::entity_types::EntityArchetype::Living
                    })
                    && !state
                        .registry
                        .blueprint(type_id)
                        .is_some_and(|bp| bp.capabilities.ignored_by_living_hunters))
                .then(|| (body.id, state.entities.pos(slot)))
            })
            .collect()
    } else {
        Vec::new()
    };
    laps.lap("zoglin_targets");
    // Chase searches per class this tick (over-counted: not every chaser
    // thinks). Only a class with many consumers pays for an index; the rest
    // scan linearly as before (see mc-target-grid for boundary and fence).
    let mut player_grid = grid(&targets, consumers[0]);
    let mut piglin_grid = grid(&piglin_targets, consumers[1]);
    let mut villager_grid = grid(&villagers, consumers[2]);
    let mut golem_grid = grid(&golem_targets, consumers[3]);
    let mut zoglin_grid = grid(&zoglin_targets, consumers[4]);
    let searches = rows.iter().filter(|row| {
        row.alive
            && !row.battle
            && row.chaser
            && row.think
            && !row.breed_ready
            && !row.standing
            && !matches!(row.rare_motion, RareMotion::Plugin(_))
            && row.panic_multiplier == 0.0
            && !row.has_retained_target
    });
    let query = |row: &ReadRow| {
        (
            row.pos,
            if row.is_enderman {
                64.0
            } else {
                f64::from(row.sight_range)
            },
        )
    };
    player_grid.batch(
        searches
            .clone()
            .filter(|row| !row.is_iron_golem && !crate::piglin::is_piglin_type(row.type_id))
            .map(query),
    );
    piglin_grid.batch(
        searches
            .clone()
            .filter(|row| crate::piglin::is_piglin_type(row.type_id))
            .map(query),
    );
    villager_grid.batch(
        searches
            .clone()
            .filter(|row| row.hunts_villagers)
            .map(query),
    );
    golem_grid.batch(searches.clone().filter(|row| row.is_iron_golem).map(query));
    zoglin_grid.batch(searches.filter(|row| row.hunts_living).map(query));
    laps.lap("target_grids");
    // Only fed dolphins with a live route are copied, and only their own
    // dimension's targets; the map is borrowed by the step, not shared by Arc.
    let dolphin_targets = state.locate.dolphin_targets(state.dimension);
    // Work-stealing over the core's long-lived rayon workers (no threads
    // spawned per tick); `collect` keeps slot order.
    let ctx = StepCtx {
        dolphin_targets: &dolphin_targets,
        land_goals: &land_goals,
        rows: &rows,
        entities: &state.entities,
        battle: &state.hostile.battle,
        retained_targets: &state.hostile.targets,
        players: player_grid,
        passive: passive_follow::Context::new(state, &passive_players),
        dolphin_toys: &dolphin_toys,
        villagers: villager_grid,
        golem_targets: golem_grid,
        piglin_targets: piglin_grid,
        zoglin_targets: zoglin_grid,
        cow_cells: &cow_cells,
        world,
        chunk_loaded: &chunk_loaded,
        registry,
        tick,
        chunk_revision: &chunk_revision,
        unchanged_since,
        difficulty: state.difficulty,
        sky_darken: if state.dimension.has_weather() {
            mc_light::sky_darken(state.day_time, state.rain_level, state.thunder_level)
        } else {
            15
        },
    };
    system_graph::run(&ctx, &mut ordered);
    laps.lap("step_scope");
    #[cfg(all(test, debug_assertions))]
    {
        let grids = [
            &ctx.players,
            &ctx.piglin_targets,
            &ctx.villagers,
            &ctx.golem_targets,
            &ctx.zoglin_targets,
        ];
        sensor_bench_tests::COUNTS.set((
            grids.iter().map(|grid| grid.query_count()).sum(),
            grids.iter().map(|grid| grid.batch_count()).sum(),
        ));
    }
    if sim && admitted > players.len() {
        pushes.resolve(state, &ctx, &mut ordered, &mut periods, &resting);
        if !pushes.woken.is_empty() {
            resting.retain(|slot| periods[slot.0 as usize] != 0);
        }
        laps.lap("mob_push");
    }
    let mut seq = std::mem::take(&mut state.seq_counter);
    let mut intents = battle_intents;
    let physical_profiles = state.registry.item_facts.has_physical_profiles();
    let mob_audio = sim && !state.players.is_empty();
    rest::writeback(state, &mut resting, mob_audio);
    laps.lap("resting_writeback");
    // Zombie arms (PerfEntity2). Bottleneck: the serial writeback read the body,
    // cold row and appearance of every stepped zombie to learn that nothing
    // changes (3 ms of 12 at 48,000 rows in the native-100-like micro). Boundary:
    // the decision only; the writes below stay serial and in row order. Fence:
    // `zombie_arms_update` is a pure read of the store and the target table;
    // a row's own earlier target insert is folded in as `chase_target.is_some()`
    // and no other row's writeback touches this row's appearance or id, so the
    // decision equals the in-loop one. Removal path: call `set_zombie_aggressive`
    // per row as the small-population path below does.
    if ordered.len() >= PARALLEL_PREP_MIN {
        use rayon::prelude::*;
        let (entities, registry, targets) =
            (&state.entities, &*state.registry, &state.hostile.targets);
        ordered
            .par_iter()
            .map(|entry| {
                let (write, _) = entry.as_ref()?;
                crate::hostile::zombie_arms_update(
                    entities,
                    registry,
                    write.slot,
                    write.chase_target.is_some()
                        || targets.contains_key(&entities.body(write.slot).id),
                )
            })
            .collect_into_vec(&mut arms);
    } else {
        arms.clear();
    }
    if sim {
        land_goals.begin_writeback(tick);
    }
    for (index, _) in mob_push::slot_order(&rows, pushes.woken.iter().map(|row| row.slot)) {
        let Some((write, mut raw)) = ordered[index].take() else {
            continue;
        };
        let row = rows
            .get(index)
            .unwrap_or_else(|| &pushes.woken[index - rows.len()]);
        if let Some((target, distance)) = write.chase_target {
            state.hostile.targets.insert(
                state.entities.body(write.slot).id,
                crate::hostile::ChaseTarget::seen(target, distance),
            );
            crate::hostile::set_zombie_aggressive(state, write.slot, true);
        }
        if arms.is_empty() {
            let aggressive = write.chase_target.is_some()
                || state
                    .hostile
                    .targets
                    .contains_key(&state.entities.body(write.slot).id);
            crate::hostile::set_zombie_aggressive(state, write.slot, aggressive);
        } else if let Some((id, next)) = arms[index] {
            crate::hostile::set_zombie_arms(state, write.slot, id, next);
        }
        let attack_cooldown = raw
            .iter()
            .any(|intent| {
                matches!(
                    intent.kind,
                    IntentKind::DamageEntity {
                        kind: mc_survival::DamageKind::Melee,
                        ..
                    }
                )
            })
            .then(|| u32::from(row.melee_interval));
        let was_ground = state.entities.ground(write.slot);
        let old = state.entities.apply_motion_result(
            write.slot,
            &crate::entities::MotionResult {
                pos: write.pos,
                vel: write.vel,
                yaw: write.rotation[0],
                pitch: write.rotation[1],
                head_yaw: write.rotation[2],
                ground: write.ground,
                horizontal_impulse: write.horizontal_impulse,
                air_supply: write.air_supply,
                attack_cooldown,
            },
        );
        write.commit_goal_state(state, row, &mut land_goals);
        if mob_audio {
            if write.ground && !write.snapped {
                sounds::after_step(state, write.slot, old, write.pos);
            }
            sounds::tick_ambient(state, write.slot);
        }
        if row.item_entity {
            if state
                .entities
                .advance_new_item_age(write.slot)
                .is_some_and(crate::natural_spawn::item_expired)
            {
                // An authored Age can expire on the first step. Exclude the
                // drop before pickup, but keep staged dense slots until commit.
                state.entities.body_mut(write.slot).alive = false;
                state.pending_removals.push(row.id);
            } else {
                crate::redstone::containers::item_moved(&mut state.redstone_containers, write.pos);
            }
        }
        let (fall, stalagmite) = if write.snapped {
            (0.0, false)
        } else {
            crate::mob_fall::after_move(
                state,
                write.slot,
                old,
                write.pos,
                was_ground,
                write.ground,
                write.wall_climbing,
            )
        };
        if fall > 0.0 {
            let actor = state.entities.body(write.slot).id;
            raw.push(RawIntent {
                actor,
                kind: IntentKind::DamageEntity {
                    target: actor,
                    amount: fall,
                    kind: if stalagmite {
                        mc_survival::DamageKind::Stalagmite
                    } else {
                        mc_survival::DamageKind::Fall
                    },
                    source: None,
                },
                footprint: Footprint {
                    entity_writes: vec![actor],
                    ..Default::default()
                },
            });
        }
        // Only a player or a body wearing armor can spend movement stamina;
        // the hot flags answer that without dereferencing the row's
        // appearance (a cache miss per unarmored mob).
        if !write.snapped
            && physical_profiles
            && state.entities.motion_flags(write.slot)
                & (crate::entities::MOTION_PLAYER | crate::entities::MOTION_ARMORED)
                != 0
        {
            crate::physical_defense::accepted_movement(
                state,
                write.slot,
                mth::length2(write.pos[0] - old[0], write.pos[2] - old[2]),
            );
        }
        for raw_intent in raw {
            let next = seq.get(&raw_intent.actor).copied().unwrap_or(0);
            seq.insert(raw_intent.actor, next + 1);
            intents.push(Intent {
                actor: raw_intent.actor,
                seq: next,
                kind: raw_intent.kind,
                footprint: raw_intent.footprint,
            });
        }
    }
    ordered.clear();
    pushes.finish_resting(state);
    laps.lap("ordered_writeback");
    state.seq_counter = seq;
    if sim {
        crate::item_motion::merge_neighbours(state);
    }
    laps.lap("item_merge");
    let post_start = std::time::Instant::now();
    state.projectiles.post = crate::projectiles::PostTimes::default();
    // Pickup intents: players collect mature item entities in reach.
    // Exact kind lanes, authoritative maturity and post-move positions.
    let pickup_start = std::time::Instant::now();
    if sim {
        collect_pickup_intents(state, &mut intents);
    }
    state.projectiles.post.pickup_us = pickup_start.elapsed().as_micros() as u64;
    laps.lap("pickup_intents");
    // Shooting skeletons, flying arrows, swelling creepers (serial: they
    // read the world and every entity).
    if sim {
        let hostile_start = std::time::Instant::now();
        crate::hostile::run(state, &mut intents, &specials);
        state.projectiles.post.hostile_us = hostile_start.elapsed().as_micros() as u64;
        laps.lap("hostile");
        crate::projectiles::run(state, &mut intents, &specials);
        laps.lap("projectiles");
    }
    let post_time = post_start.elapsed();
    state.projectiles.post.total_us = post_time.as_micros() as u64;
    if std::env::var("MC_CORE_PHASE_LOG").is_ok() {
        laps.print("entity phase");
        let post = state.projectiles.post;
        eprintln!(
            "  post detail us: pickup={} hostile={} weapons={} hittables={} candidates={} shots={} projectiles={} grounded={}",
            post.pickup_us,
            post.hostile_us,
            post.weapons_us,
            post.hittables_us,
            post.candidates_us,
            post.shots_us,
            post.shots,
            post.grounded,
        );
        let (battle, probe) = crate::battle::phase_log_detail(state);
        eprintln!(
            "  battle detail us: total={} counters={} formation={} columns={} targets={} retaliation={} steering={} combat={} morale={} projection={} emit={} stepped_battle_rows={} battle_slots={} {}",
            battle.total_us,
            battle.counters_us,
            battle.formation_us,
            battle.columns_us,
            battle.targeting_us,
            battle.retaliation_us,
            battle.steering_us,
            battle.combat_us,
            battle.morale_us,
            battle.projection_us,
            battle.emit_us,
            rows.iter().filter(|row| row.battle).count(),
            state.entities.battle_slots().count(),
            probe,
        );
    }
    rows.clear();
    specials.clear();
    players.clear();
    activation.clear();
    periods.clear();
    state.entity_phase_scratch = EntityPhaseScratch {
        rows,
        writes: ordered,
        specials,
        players,
        activation,
        activation_grid,
        periods,
        resting,
        pushes,
        parts,
        fluid,
        coreperf,
        rest_proofs,
        land_goals,
        arms,
    };
    intents
}
