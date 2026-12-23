//! One admitted row's decision step and the pickup intents it stages.
//! Movement and look requests are selected before the shared physics step.

use super::*;

/// Intent without a sequence number (assigned at drain time).
pub(in crate::tick) struct RawIntent {
    pub(in crate::tick) actor: EntityId,
    pub(in crate::tick) kind: IntentKind,
    pub(in crate::tick) footprint: Footprint,
}

/// Step one entity: returns its movement write plus raw intents.
/// Shared read-only context for entity stepping (no locks, no copies).
pub(in crate::tick) struct StepCtx<'a> {
    pub(in crate::tick) rows: &'a [ReadRow],
    /// Immutable through the indexed worker join; writes/compaction follow it.
    pub(in crate::tick) entities: &'a crate::entities::EntityStore,
    pub(in crate::tick) battle: &'a crate::battle::BattleState,
    pub(in crate::tick) retained_targets:
        &'a rustc_hash::FxHashMap<EntityId, crate::hostile::ChaseTarget>,
    pub(in crate::tick) players: mc_target_grid::TargetGrid<'a>,
    pub(in crate::tick) passive: passive_follow::Context<'a>,
    pub(super) land_goals: &'a land_route::Goals,
    pub(in crate::tick) dolphin_toys: &'a [[f64; 3]],
    pub(in crate::tick) dolphin_targets: &'a std::collections::HashMap<EntityId, [f64; 3]>,
    pub(in crate::tick) villagers: mc_target_grid::TargetGrid<'a>,
    pub(in crate::tick) golem_targets: mc_target_grid::TargetGrid<'a>,
    pub(in crate::tick) piglin_targets: mc_target_grid::TargetGrid<'a>,
    pub(in crate::tick) zoglin_targets: mc_target_grid::TargetGrid<'a>,
    pub(in crate::tick) cow_cells: &'a HashMap<(i32, i32), Vec<usize>>,
    pub(in crate::tick) world: &'a ChunkWorld,
    pub(in crate::tick) chunk_loaded: &'a (dyn Fn(i32, i32) -> bool + Sync),
    pub(in crate::tick) registry: &'a CoreRegistry,
    pub(in crate::tick) tick: u64,
    /// Content revision of a resident chunk (`u64::MAX` when absent).
    pub(in crate::tick) chunk_revision: &'a (dyn Fn(i32, i32) -> u64 + Sync),
    /// World revision the previous entity phase read.
    pub(in crate::tick) unchanged_since: u64,
    pub(in crate::tick) difficulty: mc_survival::Difficulty,
    pub(in crate::tick) sky_darken: u8,
}

/// Step one prepared row. The row is borrowed (a `ReadRow` is ~248 B and a
/// per-entity copy is pure snapshot traffic) and the physics reader belongs to
/// the calling lane, so its last-chunk/last-section memo survives between rows.
pub(in crate::tick) fn step_entity(
    row: &ReadRow,
    ctx: &StepCtx,
    reader: &crate::world::PhysicsReader<'_>,
) -> (MoveWrite, Vec<RawIntent>) {
    let rows = ctx.rows;
    let players = ctx.players.table();
    let cow_cells = ctx.cow_cells;
    let block_at = &|x, y, z| reader.block_at(x, y, z);
    let chunk_loaded = ctx.chunk_loaded;
    let registry = ctx.registry;
    let tick = ctx.tick;
    let mut intents = Vec::new();
    let mut chase_target = None;
    if row.item_entity {
        let sampler = WorkerSampler { block_at, registry };
        let body = crate::item_motion::step(
            mc_physics::EntityBody {
                position: mc_physics::Vec3::new(row.pos[0], row.pos[1], row.pos[2]),
                velocity: mc_physics::Vec3::new(row.vel[0], row.vel[1], row.vel[2]),
                aabb: row.aabb(),
                on_ground: row.ground,
            },
            &sampler,
            row.no_gravity,
            (row.id, tick),
        );
        return (
            MoveWrite {
                slot: row.slot,
                chase_target: None,
                pos: [body.position.x, body.position.y, body.position.z],
                vel: [body.velocity.x, body.velocity.y, body.velocity.z],
                ground: body.on_ground,
                wall_climbing: false,
                snapped: false,
                horizontal_impulse: [0.0; 2],
                spider_leap: None,
                land_step: None,
                rotation: row.rotation,
                air_supply: row.air_supply,
            },
            intents,
        );
    }
    if row.special == Some(crate::hostile::Special::Projectile) {
        // Arrows fly in `hostile::run`: they read the world and every entity.
        return (
            MoveWrite {
                slot: row.slot,
                chase_target: None,
                pos: row.pos,
                vel: row.vel,
                ground: row.ground,
                wall_climbing: false,
                snapped: false,
                horizontal_impulse: [0.0; 2],
                spider_leap: None,
                land_step: None,
                rotation: row.rotation,
                air_supply: row.air_supply,
            },
            intents,
        );
    }
    if crate::end_fight::dragon_type(row.type_id) {
        // EnderDragon.aiStep owns flight and integrates its own deltaMovement;
        // the generic stationary kernel would zero the carried velocity.
        return (
            MoveWrite {
                chase_target: None,
                slot: row.slot,
                pos: row.pos,
                vel: row.vel,
                ground: row.ground,
                wall_climbing: false,
                snapped: false,
                horizontal_impulse: [0.0; 2],
                spider_leap: None,
                land_step: None,
                rotation: row.rotation,
                air_supply: row.air_supply,
            },
            intents,
        );
    }
    if row.player {
        return (
            MoveWrite {
                chase_target: None,
                slot: row.slot,
                pos: row.pos,
                vel: [0.0; 3],
                ground: row.ground,
                wall_climbing: false,
                snapped: false,
                horizontal_impulse: [0.0; 2],
                spider_leap: None,
                land_step: None,
                rotation: row.rotation,
                air_supply: row.air_supply,
            },
            intents,
        );
    }
    // Mobs decide on their activation period, phase-shifted by id so each
    // tick carries an even share. Between decisions the last one keeps
    // executing (its horizontal velocity); physics and collision run every
    // tick either way.
    let think = row.think;
    let animal = livestock::autonomous(row, ctx);
    // `standing` includes `fields.no_ai()` from the immutable snapshot: a
    // non-standing row proves the cold field is false without touching it.
    let no_ai = row.standing && ctx.entities.row(row.slot).controls.no_ai;
    if row.standing
        && let Some(kind) = animal
        && no_ai
    {
        let (write, drowning) = livestock::without_travel(kind, row, ctx);
        if drowning {
            intents.push(drowning_intent(row.id));
        }
        return (write, intents);
    }
    let sampler = WorkerSampler { block_at, registry };
    let mut horse_node = None;
    let mut idle_drive = |target: &mut _| {
        let drive = passive_follow::idle(row, ctx, target);
        if animal == Some(livestock::Animal::Horse) {
            passive_follow::navigate_horse(
                row,
                &sampler,
                drive,
                target.as_ref(),
                row.ground.then_some(&ctx.land_goals.horse_nodes),
                &mut horse_node,
            )
        } else {
            drive
        }
    };
    let mut passive_target = None;
    let mut pursuit = None;
    let mut wolf_target = None;
    let mut look_target = None;
    let mut vel = [0.0; 3];
    let mut vertical_velocity = row.vel[1];
    let mut impulse = row.horizontal_impulse;
    let mut started_spider_leap = false;
    let mut flight_drag = None;
    if row.battle {
        if !row.standing {
            let index = row.slot.0 as usize;
            vel = ctx
                .battle
                .columns
                .drive_by_slot
                .get(index)
                .copied()
                .unwrap_or([0.0; 3]);
            look_target = ctx
                .battle
                .columns
                .look_by_slot
                .get(index)
                .copied()
                .flatten();
        }
    } else if let RareMotion::Plugin(target) = row.rare_motion {
        vel = mc_entity_motion::steer(row.movement, row.pos, target, f64::from(row.speed));
        look_target = Some(target);
    } else if row.standing || row.has_ai_flag(ReadRow::SPIDER_LEAPING) {
        // An active leap owns MOVE until landing, even if a collision killed its impulse.
        // Riding/sitting also suppress decisions but not gravity or collision.
        if row.standing && row.leash_follow {
            vel = row.vel;
        }
    } else if let RareMotion::Ghast(drive) = row.rare_motion {
        // The carried velocity already includes hit impulses. MOVE adds thrust
        // even off the walker decision ring; the collision kernel clips it once.
        vel = drive.velocity(row.vel);
        impulse = [0.0; 2];
        flight_drag = Some(f64::from(drive.drag));
    } else if row.panic_multiplier > 0.0 {
        // Rare branch only: the one `last_player_hit` cold read on the
        // worker path.
        let panic_source = ctx
            .entities
            .row(row.slot)
            .last_player_hit
            .filter(|(_, at)| tick.saturating_sub(*at) < 100)
            .and_then(|(attacker, _)| ctx.entities.slot_of(attacker))
            .map(|attacker| ctx.entities.pos(attacker));
        vel = mc_entity_motion::panic(
            row.movement,
            row.id.0,
            tick,
            f64::from(row.speed) * row.panic_multiplier,
            row.pos,
            panic_source,
        );
    } else if row.has_ai_flag(ReadRow::AVOIDS_ARMADILLOS)
        && let Some(threat) =
            crate::armadillo::avoidance_target(ctx.entities, ctx.world, ctx.registry, row.pos)
    {
        let target = [
            row.pos[0] + row.pos[0] - threat[0],
            row.pos[1],
            row.pos[2] + row.pos[2] - threat[2],
        ];
        vel = mc_entity_motion::steer(row.movement, row.pos, target, f64::from(row.speed) * 1.2);
    } else if crate::goat::is_goat(row.type_id)
        && let Some((target, speed)) = crate::goat::drive(ctx.entities.row(row.slot))
    {
        vel = mc_entity_motion::steer(row.movement, row.pos, target, speed);
        look_target = Some(target);
    } else if crate::turtle::is_turtle(row.type_id)
        && let Some((target, speed)) = crate::turtle::drive(ctx.entities.row(row.slot))
    {
        vel = mc_entity_motion::steer(row.movement, row.pos, target, speed);
        look_target = Some(target);
    } else if mc_blueprint::is_frog(row.type_id)
        && let Some((target, speed)) = crate::frog::drive(ctx.entities.row(row.slot))
    {
        vel = mc_entity_motion::steer(row.movement, row.pos, target, speed);
        look_target = Some(target);
    } else if crate::cat::is_cat(row.type_id)
        && let Some((target, speed)) = crate::cat::drive(
            ctx.entities.row(row.slot).entity_life.cat_relax.as_ref(),
            ctx.entities.row(row.slot).speed,
        )
    {
        vel = mc_entity_motion::steer(row.movement, row.pos, target, speed);
        look_target = Some(target);
    } else if let RareMotion::CompanionSnap(target) = row.rare_motion {
        return (
            MoveWrite {
                slot: row.slot,
                chase_target: None,
                pos: target,
                vel: [0.0; 3],
                ground: true,
                wall_climbing: false,
                snapped: true,
                horizontal_impulse: [0.0; 2],
                spider_leap: None,
                land_step: None,
                rotation: row.rotation,
                air_supply: row.air_supply,
            },
            intents,
        );
    } else if let RareMotion::CompanionWalk(target) | RareMotion::CompanionJump(target) =
        row.rare_motion
    {
        vel = mc_entity_motion::steer(row.movement, row.pos, target, f64::from(row.speed));
        look_target = Some(target);
        if matches!(row.rare_motion, RareMotion::CompanionJump(_)) {
            // Match the native hop input: the generic solver applies gravity
            // and drag before integrating this tick's launch.
            vertical_velocity = mc_physics::LIVING_JUMP_SPEED_BLOCKS_PER_SECOND / 0.98
                + mc_physics::GRAVITY_BLOCKS_PER_SECOND_SQUARED * mc_physics::TICK_SECONDS;
        }
    } else if row.rare_motion == RareMotion::CompanionHold {
        // No path while an active follow goal stops or waits for a safe landing.
    } else if !row.breed_ready
        && let Some((target, speed)) = crate::sniffer::drive(ctx.entities.row(row.slot))
    {
        vel = mc_entity_motion::steer(row.movement, row.pos, target, speed);
        look_target = Some(target);
    } else if !think {
        // A mob standing on the ground with no standing decision has nothing
        // to integrate while every chunk under its footprint is unchanged
        // since the last entity phase read it (a block edit, load or
        // eviction there wakes it this tick).
        if row.movement == mc_blueprint::MovementClass::Walker
            && row.ground
            && row.vel == [0.0; 3]
            && row.levitation <= 0.0
            && row.horizontal_impulse == [0.0; 2]
            && (row.rotation[1] == 0.0 || no_ai)
            && !(animal.is_some() && livestock::awake(row.id, tick, row.rotation))
            && !(row.floats_in_fluid
                && mc_physics::fluid_reaches_swim_threshold(
                    mc_physics::EntityBody {
                        position: mc_physics::Vec3::new(row.pos[0], row.pos[1], row.pos[2]),
                        velocity: mc_physics::Vec3::ZERO,
                        aabb: row.aabb(),
                        on_ground: true,
                    },
                    &sampler,
                ))
            && unchanged_entity_footprint(
                row.pos,
                row.half_width,
                ctx.chunk_revision,
                ctx.world.pending_block_chunks(),
                ctx.unchanged_since,
            )
        {
            return (
                MoveWrite {
                    chase_target: None,
                    slot: row.slot,
                    pos: row.pos,
                    vel: [0.0; 3],
                    ground: true,
                    wall_climbing: false,
                    snapped: false,
                    horizontal_impulse: [0.0; 2],
                    spider_leap: None,
                    land_step: None,
                    rotation: row.rotation,
                    air_supply: row.air_supply,
                },
                intents,
            );
        }
        vel = [
            row.vel[0] - row.horizontal_impulse[0],
            row.vel[1],
            row.vel[2] - row.horizontal_impulse[1],
        ];
    } else if crate::piglin::is_piglin_type(row.type_id)
        && let Some(threat) = crate::piglin::anger::avoid(ctx.entities, row.slot)
    {
        let away = [
            row.pos[0] * 2.0 - threat[0],
            row.pos[1],
            row.pos[2] * 2.0 - threat[2],
        ];
        vel = mc_entity_motion::steer(row.movement, row.pos, away, f64::from(row.speed));
    } else if let RareMotion::Gold(target) = row.rare_motion {
        vel = mc_entity_motion::steer(row.movement, row.pos, target, f64::from(row.speed));
        look_target = Some(target);
    } else if crate::piglin::is_hoglin_type(row.type_id)
        && let Some(target) = crate::piglin::warped_fungus(row.pos, registry, ctx.world, block_at)
    {
        let away = [
            row.pos[0] * 2.0 - target[0],
            row.pos[1],
            row.pos[2] * 2.0 - target[2],
        ];
        vel = mc_entity_motion::steer(row.movement, row.pos, away, f64::from(row.speed));
    } else if registry
        .blueprint(row.type_id)
        .is_some_and(|bp| bp.capabilities.avoids_armadillos)
        && let Some(target) = crate::armadillo::flee_target(ctx.entities, row.pos)
    {
        vel = mc_entity_motion::steer(row.movement, row.pos, target, f64::from(row.speed) * 1.2);
    } else if row.special
        == Some(crate::hostile::Special::Native(
            mc_blueprint::GoalKind::SonicBoom,
        ))
    {
        // Only the anger owner may select a victim and commit either attack.
        if let Some(at) = crate::warden::pursuit(ctx.entities, row.slot, ctx.players.table()) {
            look_target = Some(at);
            if mc_target_grid::distance(row.pos, at) > f64::from(row.attack_reach) {
                vel = mc_entity_motion::steer(row.movement, row.pos, at, f64::from(row.speed));
            }
        }
    } else if row.chaser && !row.breed_ready {
        // Goals by priority: MeleeAttack, MeleeChase, Wander. Only chasers
        // need the nearest live player (compact table, no full-row scan).
        let retained = if row.has_retained_target {
            ctx.retained_targets.get(&row.id).copied()
        } else {
            None
        };
        let mut nearest = retained.map(|m| ((m.id, m.last_seen), m.distance));
        let visible = retained.is_none_or(crate::hostile::ChaseTarget::visible);
        // Native brains and anger goals own their own senses.
        let detectable = |id| {
            !row.retain_target
                || ctx.entities.slot_of(id).is_some_and(|victim| {
                    crate::hostile::sees(ctx.world, registry, ctx.entities, row.slot, victim)
                })
        };
        let sight = f64::from(if row.is_enderman {
            64.0
        } else {
            row.sight_range
        });
        let hunts_villagers = row.hunts_villagers;
        let golem = row.is_iron_golem;
        let players = if crate::piglin::is_piglin_type(row.type_id) {
            &ctx.piglin_targets
        } else {
            &ctx.players
        };
        // Chain order (players, villagers, golem targets, zoglin targets)
        // and table order break distance ties, as one linear scan did.
        if nearest.is_none() && !row.battle {
            if !golem {
                players.consider_visible(&mut nearest, row.pos, sight, |(id, _)| {
                    row.enderman_target.is_none_or(|target| target == *id) && detectable(*id)
                });
            }
            if hunts_villagers {
                ctx.villagers
                    .consider_visible(&mut nearest, row.pos, sight, |(id, _)| detectable(*id));
            }
            if golem {
                // Vanilla IronGolem.canAttackType: a player-created golem never
                // targets players, even ones it was hit by. Player creation is
                // rare cold state; read it only on this branch.
                let spared = matches!(
                    ctx.entities.row(row.slot).special_mob.as_deref(),
                    Some(crate::special_mobs::Retained::PlayerIronGolem)
                );
                ctx.golem_targets
                    .consider_visible(&mut nearest, row.pos, sight, |(id, _)| {
                        !(spared
                            && ctx.entities.slot_of(*id).is_some_and(|slot| {
                                matches!(ctx.entities.body(slot).kind, EntityKind::Player { .. })
                            }))
                            && detectable(*id)
                    });
            }
            if row.hunts_living {
                ctx.zoglin_targets
                    .consider_visible(&mut nearest, row.pos, sight, |(id, _)| {
                        *id != row.id && detectable(*id)
                    });
            }
        }
        let target_admitted = !row.has_ai_flag(ReadRow::DARK_AGGRO)
            || ctx
                .entities
                .row(row.slot)
                .last_player_hit
                .is_some_and(|(_, tick)| ctx.tick.saturating_sub(tick) < 100)
            || ctx
                .world
                .light_at(
                    row.pos[0].floor() as i32,
                    row.pos[1].floor() as i32,
                    row.pos[2].floor() as i32,
                )
                .is_some_and(|(sky, block)| block.max(sky.saturating_sub(ctx.sky_darken)) < 8);
        if row.retain_target && !row.has_retained_target && target_admitted {
            chase_target = nearest;
        }
        let mut acted = false;
        // A running fuse already owns `standing`. Give a newly acquired
        // target in ignition reach the same priority before the first step.
        if let RareMotion::AvoidEntity(at, sprint) = row.rare_motion
            && !(row.special == Some(crate::hostile::Special::Swell)
                && visible
                && nearest.is_some_and(|(_, d)| d < f64::from(row.attack_reach)))
        {
            let speed = f64::from(row.speed) * if sprint { 1.2 } else { 1.0 };
            vel = mc_entity_motion::steer(row.movement, row.pos, at, speed);
            acted = true;
        } else if let Some(((target, target_pos), dist)) = nearest
            && target_admitted
        {
            // Java keeps the live entity through the unseen window, and the
            // bow goal calls lookAt(target) every tick. Only the route holds
            // the last sighting; facing follows the target behind cover.
            let facing = if !visible && row.special == Some(crate::hostile::Special::Ranged) {
                ctx.entities
                    .slot_of(target)
                    .map_or(target_pos, |slot| ctx.entities.pos(slot))
            } else {
                target_pos
            };
            look_target = Some(facing);
            let unarmed_archer = row.special == Some(crate::hostile::Special::Ranged)
                && crate::hostile::bow_hand(ctx.registry, ctx.entities.row(row.slot)).is_none();
            let wolf_pursuit = retained
                .as_ref()
                .is_some_and(crate::hostile::ChaseTarget::wolf_pursuit);
            let in_reach = if !visible {
                false
            } else if row.has_ai_flag(ReadRow::MELEE_CONTACT) || unarmed_archer || wolf_pursuit {
                crate::hostile::mob_melee_in_range(registry, ctx.entities, row.slot, target)
            } else {
                dist <= f64::from(row.attack_reach)
            };
            if row.standing {
                // A creeper mid-fuse stands still.
                acted = true;
            } else if visible
                && row.has_ai_flag(ReadRow::SPIDER)
                && let Some(launch) = spider_leap(row, ctx.world.game_tick(), target_pos, dist)
                && !crate::hostile::spider_has_controlling_rider(registry, ctx.entities, row.slot)
            {
                vertical_velocity = launch[1];
                impulse = [launch[0], launch[2]];
                started_spider_leap = true;
                acted = true;
            } else if in_reach {
                // In reach the mob stands and swings once per interval; a
                // bow user backs off from a close target instead.
                let ranged = !unarmed_archer
                    && matches!(
                        row.special,
                        Some(crate::hostile::Special::Ranged | crate::hostile::Special::Native(_))
                    )
                    && !matches!(
                        row.special,
                        Some(crate::hostile::Special::Native(
                            mc_blueprint::GoalKind::VexLife
                        ))
                    );
                let mut attack_damage = if row.has_ai_flag(ReadRow::SLIME_SIZE_ONE) {
                    0.0
                } else {
                    (row.attack_damage + row.melee_bonus).max(0.0)
                };
                // MeleeAttackGoal counts down before checking the next swing.
                // Motion applies that decrement after this decision.
                if !ranged && attack_damage > 0.0 && row.attack_cooldown <= 1 {
                    if row.has_ai_flag(ReadRow::ROLL_MELEE_DAMAGE) && attack_damage >= 1.0 {
                        // Stock adults with base 6 hit for one of 3..=8 before
                        // difficulty or defenses. No RNG is needed until a swing.
                        let mut rng = crate::natural_spawn::Rng(
                            ctx.world.seed() as u64
                                ^ ctx.world.game_tick().rotate_left(32)
                                ^ u64::from(row.id.0 as u32),
                        );
                        attack_damage =
                            attack_damage * 0.5 + rng.below(attack_damage as u64) as f32;
                    }
                    intents.push(RawIntent {
                        actor: row.id,
                        kind: IntentKind::DamageEntity {
                            target,
                            amount: if ctx.entities.slot_of(target).is_some_and(|slot| {
                                matches!(ctx.entities.body(slot).kind, EntityKind::Player { .. })
                            }) {
                                ctx.difficulty.scale_mob_damage(attack_damage)
                            } else {
                                attack_damage
                            },
                            kind: mc_survival::DamageKind::Melee,
                            source: Some(crate::intent::DamageSource::Melee {
                                attacker: row.id,
                                position: row.pos,
                                yaw: 0.0,
                                bonus_knockback: 0.0,
                                sweep: false,
                                fire_ticks: 0,
                                bane_ticks: 0,
                            }),
                        },
                        footprint: Footprint {
                            entity_reads: vec![row.id],
                            entity_writes: vec![target],
                            ..Default::default()
                        },
                    });
                }
                if ranged && dist < crate::hostile::BOW_BACKOFF {
                    vel = mc_entity_motion::steer(
                        row.movement,
                        row.pos,
                        target_pos,
                        f64::from(row.speed) * crate::hostile::BACKOFF_SPEED,
                    )
                    .map(|value| -value);
                }
                acted = true;
            } else if dist > 0.5 {
                pursuit = Some(target_pos);
                wolf_target = wolf_pursuit.then_some(target);
                vel = mc_entity_motion::steer(
                    row.movement,
                    row.pos,
                    target_pos,
                    f64::from(row.speed),
                );
                acted = true;
            }
        }
        if !acted {
            vel = idle_drive(&mut passive_target);
        }
    } else if row.breed_ready {
        // Goals by priority: Breed, Wander.
        let mut bred = false;
        let cell = (
            mc_physics::mth::floor_i32(row.pos[0]) / 4,
            mc_physics::mth::floor_i32(row.pos[2]) / 4,
        );
        let mut found: Option<&ReadRow> = None;
        'cells: for dx in -2..=2 {
            for dz in -2..=2 {
                let Some(members) = cow_cells.get(&(cell.0 + dx, cell.1 + dz)) else {
                    continue;
                };
                for index in members {
                    let other = &rows[*index];
                    if other.id == row.id
                        || crate::entity_life::breeding::offspring(
                            registry,
                            row.type_id,
                            other.type_id,
                        )
                        .is_none()
                    {
                        continue;
                    }
                    let ox = other.pos[0] - row.pos[0];
                    let oy = other.pos[1] - row.pos[1];
                    let oz = other.pos[2] - row.pos[2];
                    if ox * ox + oy * oy + oz * oz < 64.0 {
                        found = Some(other);
                        break 'cells;
                    }
                }
            }
        }
        if let Some(other) = found {
            let delta = [
                other.pos[0] - row.pos[0],
                other.pos[1] - row.pos[1],
                other.pos[2] - row.pos[2],
            ];
            let distance = delta
                .into_iter()
                .map(|component| component * component)
                .sum::<f64>()
                .sqrt();
            passive_target = Some((passive_follow::Focus::Mate(other.slot), other.pos));
            vel = [
                delta[0] / distance.max(0.001) * f64::from(row.speed),
                0.0,
                delta[2] / distance.max(0.001) * f64::from(row.speed),
            ];
            bred = true;
            if distance < 3.0
                && (row.id < other.id || other.standing)
                && row.love <= crate::entity_life::LOVE_TICKS - 60
                && other.love <= crate::entity_life::LOVE_TICKS - 60
                && let Some(child_type) =
                    crate::entity_life::breeding::offspring(registry, row.type_id, other.type_id)
            {
                let partner = other.id;
                intents.push(RawIntent {
                    actor: row.id,
                    kind: IntentKind::Breed {
                        partner,
                        child_pos: std::array::from_fn(|axis| {
                            (row.pos[axis] + other.pos[axis]) * 0.5
                        }),
                        child_type,
                    },
                    footprint: Footprint {
                        entity_reads: vec![row.id, partner],
                        entity_writes: vec![row.id, partner],
                        ..Default::default()
                    },
                });
            }
        }
        if !bred {
            vel = idle_drive(&mut passive_target);
        }
    } else {
        vel = idle_drive(&mut passive_target);
    }
    let mut land_step = pursuit
        .or_else(|| passive_target.as_ref().map(|(_, pos)| *pos))
        .and_then(|target| ctx.land_goals.redirect(row, &sampler, target, &mut vel))
        .or_else(|| horse_node.map(land_route::Step::Horse));
    if land_step.is_none()
        && let Some(target) = wolf_target
        && row.ground
        && row.movement == mc_blueprint::MovementClass::Walker
        && (vel[0] != 0.0 || vel[2] != 0.0)
    {
        land_step = Some(ctx.land_goals.pursue(row, ctx, target, &mut vel));
    }
    if !row.standing
        && crate::dolphin::is_dolphin(row.type_id)
        && let Some(drive) = crate::dolphin::drive(
            row.pos,
            row.air_supply,
            row.speed,
            ctx.dolphin_targets.get(&row.id).copied(),
            players.iter().map(|(_, pos)| *pos),
            ctx.dolphin_toys.iter().copied(),
            block_at,
            registry,
        )
    {
        vel = drive;
    }
    // Only a hopping body needs its blueprint's delay scale and jump bonus; the
    // registry lookup and the cold row's slime size would otherwise be paid by
    // every mob every tick.
    let hop = row.hops.then(|| {
        let scale = registry
            .blueprint(row.type_id)
            .map_or(1, |bp| bp.capabilities.hop_delay_scale.max(1));
        let lift = registry.blueprint(row.type_id).map_or(0.0, |bp| {
            f64::from(ctx.entities.row(row.slot).loot.slime_size.unwrap_or(1))
                * bp.capabilities.hop_lift_per_size
        });
        (scale, lift)
    });
    let horse_tempt = animal == Some(livestock::Animal::Horse)
        && row.ground
        && matches!(passive_target, Some((passive_follow::Focus::Food(_), _)));
    let battle_motion = row.battle && !row.standing;
    let facing = if battle_motion {
        ctx.battle.facing.of(row.slot)
    } else if flight_drag.is_some() {
        // GhastLookGoal writes the final yaw with the shooter's live target.
        Some(mc_entity_motion::Facing::Set {
            rotation: row.rotation,
            body: row.rotation[0],
        })
    } else if animal.is_some() {
        Some(livestock::facing(
            row,
            ctx,
            vel,
            passive_target.map(|(focus, _)| focus),
        ))
    } else {
        if let Some((_, target)) = passive_target {
            look_target = Some(target);
        }
        None
    };
    let mut body = mc_physics::EntityBody {
        position: mc_physics::Vec3::new(row.pos[0], row.pos[1], row.pos[2]),
        velocity: mc_physics::Vec3::new(row.vel[0], vertical_velocity, row.vel[2]),
        aabb: row.aabb(),
        on_ground: row.ground,
    };
    let driving = vel[0] != 0.0 || vel[2] != 0.0;
    let relative_walk = if horse_tempt && !mc_physics::body_overlaps_fluid(body, &sampler) {
        // AbstractHorse.TemptGoal (26.3) uses 1.25 times movement speed.
        // MoveControl applies forward input along the *turned* heading.
        // Finishing the path clears input, not remaining travel.
        if driving && let Some(mc_entity_motion::Facing::Set { body: yaw, .. }) = facing {
            let speed = f64::from(row.speed) * 1.25;
            let angle = f64::from(yaw).to_radians();
            vel[0] = -f64::from(mth::sin(angle)) * speed;
            vel[2] = f64::from(mth::cos(angle)) * speed;
        }
        for axis in [&mut body.velocity.x, &mut body.velocity.z] {
            if axis.abs() < 0.003 / mc_physics::TICK_SECONDS {
                *axis = 0.0;
            }
        }
        true
    } else {
        row.relative_walk && driving && !row.standing && !row.battle
    };
    let mut motion = mc_entity_motion::step(
        mc_entity_motion::MotionInput {
            body,
            movement: row.movement,
            drive: vel,
            relative_walk,
            impulse,
            rotation: row.rotation,
            look_target,
            facing,
            battle_facing: battle_motion,
            legacy_facing: row.battle,
            no_ai,
            mount_yaw: if battle_motion && look_target.is_none() {
                let columns = &ctx.battle.columns;
                columns
                    .index(row.slot)
                    .filter(|&bi| columns.carried[bi])
                    .map(|_| {
                        // A skipped or paused cavalry step did not publish a drive.
                        let course = if vel[0] != 0.0 || vel[2] != 0.0 {
                            columns.mount_courses.get(&row.slot).copied()
                        } else {
                            None
                        };
                        course.map_or(
                            mc_entity_motion::MountYaw::DriveOnClip,
                            mc_entity_motion::MountYaw::Course,
                        )
                    })
            } else {
                None
            },
            head_follows_body: row.head_follows_body,
            hops: row.hops && !row.standing,
            hop_delay_scale: hop.map_or(1, |(delay, _)| delay),
            hop_lift: hop.map_or(0.0, |(_, lift)| lift),
            hop_aggressive: row.has_ai_flag(ReadRow::HOP_AGGRESSIVE),
            climbs_walls: row.climbs_walls,
            floats_in_fluid: row.floats_in_fluid,
            aquatic_control: row.aquatic_control,
            air_supply: row.air_supply,
            levitation: row.levitation,
            slow_falling: row.slow_falling,
            no_gravity: row.no_gravity,
            id: row.id.0,
            tick,
        },
        &sampler,
        chunk_loaded,
    );
    if let Some(drag) = flight_drag {
        motion.body.velocity.x *= drag;
        motion.body.velocity.y *= drag;
        motion.body.velocity.z *= drag;
    }
    if let Some(land_route::Step::Pursue(axis)) = land_step {
        // Only a forward step that actually cleared terrain can be lost
        // to player contact between the worker and ordered writeback.
        let axis = usize::from(axis);
        let at = motion.body.position;
        if !motion.body.on_ground
            || at.y != row.pos[1]
            || ([at.x, at.y, at.z][axis] - row.pos[axis]) * vel[axis] <= 0.0
        {
            land_step = None;
        }
    }
    if motion.drowning {
        intents.push(drowning_intent(row.id));
    }
    (
        MoveWrite {
            chase_target,
            slot: row.slot,
            pos: [
                motion.body.position.x,
                motion.body.position.y,
                motion.body.position.z,
            ],
            vel: [
                motion.body.velocity.x,
                motion.body.velocity.y,
                motion.body.velocity.z,
            ],
            ground: motion.body.on_ground,
            wall_climbing: motion.wall_climbing,
            snapped: false,
            horizontal_impulse: motion.impulse,
            land_step,
            spider_leap: if motion.body.on_ground {
                row.has_ai_flag(ReadRow::SPIDER_LEAPING).then_some(false)
            } else {
                started_spider_leap.then_some(true)
            },
            rotation: motion.rotation,
            air_supply: motion.air_supply,
        },
        intents,
    )
}

fn drowning_intent(id: EntityId) -> RawIntent {
    RawIntent {
        actor: id,
        kind: IntentKind::DamageEntity {
            target: id,
            amount: 2.0,
            kind: mc_survival::DamageKind::Drowning,
            source: None,
        },
        footprint: Footprint {
            entity_writes: vec![id],
            ..Default::default()
        },
    }
}

/// Mob activation rings in chunks around each player (see the entity
/// phase): every tick within [`MOB_NEAR_CHUNKS`], every 2 ticks within
/// [`MOB_MID_CHUNKS`], every [`MOB_FAR_PERIOD`] ticks beyond.
pub(in crate::tick) const MOB_NEAR_CHUNKS: i32 = 2;
pub(in crate::tick) const MOB_MID_CHUNKS: i32 = 4;
pub(in crate::tick) const MOB_FAR_PERIOD: u64 = 4;

/// Item pickup intents: live players collect mature item entities in reach.
pub(in crate::tick) fn collect_pickup_intents(state: &TickState, intents: &mut Vec<Intent>) {
    collect_pickup_intents_from(
        state.entities.bodies(),
        state.entities.positions(),
        state
            .entities
            .player_slots()
            .filter(|slot| !state.entity_session_locked(state.entities.body(*slot).id)),
        state.entities.item_slots(),
        |player, item| state.can_pickup_item(player, item),
        &state.seq_counter,
        intents,
    );
}

/// Inner pickup matcher over borrowed Body/position slices: exact kind lanes
/// (players, then items), authoritative maturity and post-move positions.
pub(in crate::tick) fn collect_pickup_intents_from(
    bodies: &[Body],
    positions: &[[f64; 3]],
    player_slots: impl Iterator<Item = EntitySlot>,
    item_slots: impl Iterator<Item = EntitySlot>,
    can_pickup: impl Fn(EntityId, EntityId) -> bool,
    seq_counter: &HashMap<EntityId, u32>,
    intents: &mut Vec<Intent>,
) {
    if item_slots.size_hint().1 == Some(0) {
        return;
    }
    let mut players = Vec::new();
    for slot in player_slots {
        let body = &bodies[slot.0 as usize];
        if body.alive {
            players.push((body.id, positions[slot.0 as usize]));
        }
    }
    if players.is_empty() {
        return;
    }
    let mut emit = |player, item| {
        intents.push(Intent {
            actor: player,
            seq: seq_counter.get(&player).copied().unwrap_or(0),
            kind: IntentKind::PickupItem {
                item,
                count: i32::MAX,
            },
            footprint: Footprint {
                entity_reads: vec![player],
                item_take: Some(item),
                ..Default::default()
            },
        });
    };
    let slots = item_slots.size_hint().0;
    if pickup_tiles::use_tiles(players.len(), slots) {
        let items = item_slots.filter_map(|slot| {
            let body = &bodies[slot.0 as usize];
            (body.alive && body.pickup_delay == 0).then(|| (body.id, positions[slot.0 as usize]))
        });
        pickup_tiles::collect(&players, items, can_pickup, emit);
        return;
    }
    if let &[(player, [x, y, z])] = players.as_slice() {
        for slot in item_slots {
            let body = &bodies[slot.0 as usize];
            if !body.alive || body.pickup_delay != 0 {
                continue;
            }
            let [a, b, c] = positions[slot.0 as usize];
            if pickup_tiles::in_reach(x, y, z, a, b, c) && can_pickup(player, body.id) {
                emit(player, body.id);
                break;
            }
        }
        return;
    }
    let mut items = Vec::with_capacity(slots);
    for slot in item_slots {
        let body = &bodies[slot.0 as usize];
        if body.alive && body.pickup_delay == 0 {
            items.push((body.id, positions[slot.0 as usize]));
        }
    }
    for (player, [x, y, z]) in players {
        for &(item, [a, b, c]) in &items {
            if !pickup_tiles::in_reach(x, y, z, a, b, c) || !can_pickup(player, item) {
                continue;
            }
            emit(player, item);
            break;
        }
    }
}

fn spider_leap(row: &ReadRow, game_tick: u64, target: [f64; 3], distance: f64) -> Option<[f64; 3]> {
    // Stock 26.3 checks new goals on alternate ticks. LeapAtTargetGoal
    // requires grounded feet two to four blocks away and nextInt(ceil(5/2)) == 0.
    if !row.ground
        || !(2.0..=4.0).contains(&distance)
        || !crate::hostile::spider_leap_phase(row.id, game_tick)
        || mc_entity_motion::unit(row.id.0, game_tick) >= 1.0 / 3.0
    {
        return None;
    }
    let dx = target[0] - row.pos[0];
    let dz = target[2] - row.pos[2];
    let length_squared = dx * dx + dz * dz;
    let dt = mc_physics::TICK_SECONDS;
    let speed = 0.4 / dt;
    let horizontal = if length_squared > 1.0e-7 {
        let scale = speed / length_squared.sqrt();
        [dx * scale + row.vel[0] * 0.2, dz * scale + row.vel[2] * 0.2]
    } else {
        [dx / dt, dz / dt]
    };
    // Vanilla travel moves by +0.4 blocks before gravity/drag. The native
    // solver applies both before moving, so invert them for the launch tick.
    let lift = speed / 0.98 + mc_physics::GRAVITY_BLOCKS_PER_SECOND_SQUARED * dt;
    Some([horizontal[0], lift, horizontal[1]])
}

#[cfg(test)]
#[path = "step_tests.rs"]
mod tests;
