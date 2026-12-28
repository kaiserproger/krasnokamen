//! Skeleton shooting and swelling creepers (ADR 0013, Mob blueprints).
//!
//! Ranged mobs launch into the shared retained projectile authority. Creeper
//! fuses remain transient; projectile flight, ammunition and impacts are durable.

mod avoidance;
pub(crate) mod wolves;

#[cfg(test)]
mod creeper_avoidance_tests;
#[cfg(test)]
mod creeper_retaliation_tests;
#[cfg(test)]
mod skeleton_avoidance_tests;

use mc_physics::mth;
use std::collections::HashMap;
use std::sync::Arc;

use mc_physics::BlockMaterial;

use crate::boundary::{ExplosionEvent, MobBowPose};
use crate::entities::{EntityKind, EntitySlot};
use crate::intent::{Footprint, Intent, IntentKind};
use crate::natural_spawn::Rng;
use crate::tick::TickState;
use mc_blueprint::{GoalKind, MobBlueprint};
use mc_data::entity_data_value::EntityDataValue;
use mc_domain::{EntityId, Hand};
use mc_survival::Difficulty;
use mc_target_grid::TargetGrid;

/// A skeleton backs off from a target closer than this (vanilla
/// `RangedBowAttackGoal` strafes back inside a quarter of its squared radius).
pub(crate) const BOW_BACKOFF: f64 = 7.5;
/// Back-off walks at half speed.
pub(crate) const BACKOFF_SPEED: f64 = 0.5;
/// A lit fuse burns down while the target is farther than this.
const FUSE_KEEP_DISTANCE: f64 = 7.0;

/// Arrow launch speed in blocks per tick (vanilla skeleton `shoot` 1.6).
const ARROW_SPEED: f64 = 1.6;
/// Vanilla `RangedBowAttackGoal` draws for twenty ticks, then waits forty
/// ticks after release (twenty on hard) before starting the next draw.
const BOW_DRAW_TICKS: u32 = 20;
const BOW_INTERVAL: u32 = 40;
const HARD_BOW_INTERVAL: u32 = 20;
const BOW_UNSEEN_TIMEOUT: u32 = 60;
/// TargetGoal's default unseen memory, in simulated ticks.
pub(crate) const UNSEEN_MEMORY: u16 = 60;
/// `Creeper.DATA_SWELL_DIR` (-1 idle, 1 swelling): the client animates the
/// fuse from it. Indices counted on the 26.1.2 server jar: entity 0..7,
/// living 8..14, mob 15, creeper 16..18.
pub const CREEPER_SWELL_DIR_INDEX: u8 = 16;

/// What [`run`] does for a mob; resolved from its blueprint goals.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Special {
    Ranged,
    Swell,
    Projectile,
    Native(GoalKind),
}

pub(crate) fn special_of(blueprint: &MobBlueprint) -> Option<Special> {
    let mut native = None;
    let mut ranged = false;
    let mut swell = false;
    let mut projectile = false;
    for goal in &blueprint.goals {
        match goal.kind {
            GoalKind::RangedAttack => ranged = true,
            GoalKind::Swell => swell = true,
            GoalKind::Projectile => projectile = true,
            kind if crate::special_mobs::is_native_goal(kind) => {
                if native.is_none() {
                    native = Some(kind);
                }
            }
            _ => {}
        }
    }
    if ranged {
        Some(Special::Ranged)
    } else if swell {
        Some(Special::Swell)
    } else if projectile {
        Some(Special::Projectile)
    } else {
        native.map(Special::Native)
    }
}

#[derive(Debug)]
struct BowDraw {
    hand: Hand,
    ticks: u32,
    unseen: u32,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct ChaseTarget {
    pub id: EntityId,
    pub last_seen: [f64; 3],
    pub distance: f64,
    unseen: u16,
    actor_slot: Option<EntitySlot>,
    target_slot: Option<EntitySlot>,
    pub(crate) zombie: Option<crate::piglin::anger::ZombieGoal>,
    wolf_goal: Option<wolves::Goal>,
}

impl ChaseTarget {
    pub fn seen((id, last_seen): mc_target_grid::Target, distance: f64) -> Self {
        Self {
            id,
            last_seen,
            distance,
            unseen: 0,
            actor_slot: None,
            target_slot: None,
            zombie: None,
            wolf_goal: None,
        }
    }

    pub(crate) fn wolf_pursuit(&self) -> bool {
        self.wolf_goal.is_some()
    }

    pub fn visible(self) -> bool {
        self.unseen == 0
    }
}

pub(crate) fn sees(
    world: &crate::world::ChunkWorld,
    registry: &crate::registry::CoreRegistry,
    entities: &crate::entities::EntityStore,
    observer: EntitySlot,
    target: EntitySlot,
) -> bool {
    let reader = world.physics_reader();
    sees_with_reader(registry, entities, observer, target, &reader)
}

pub(crate) fn sees_with_reader(
    registry: &crate::registry::CoreRegistry,
    entities: &crate::entities::EntityStore,
    observer: EntitySlot,
    target: EntitySlot,
    reader: &crate::world::PhysicsReader<'_>,
) -> bool {
    let eye = |slot| {
        let body = entities.body(slot);
        let mut pos = entities.pos(slot);
        pos[1] += crate::contact_hazards::eye_height(
            body.kind,
            entities.row(slot).appearance.pose,
            body.height,
        );
        pos
    };
    crate::pov_ray::unobstructed_with_reader(registry, reader, eye(observer), eye(target))
}

/// SwellGoal owns MOVE while swelling, not while the remaining ticks decay.
#[derive(Clone, Copy, Debug, Default)]
struct Fuse {
    ticks: u32,
    swelling: bool,
}

/// Runtime state of the hostile systems plus what they stage for the
/// tick's change set.
#[derive(Debug, Default)]
pub struct HostileState {
    fuses: HashMap<EntityId, Fuse>,
    // An engaged bow goal remains present between draws, until it loses its target or bow.
    bows: HashMap<EntityId, Option<BowDraw>>,
    /// Goal-based chase memory only; rebuilt from live rows each tick, never
    /// persisted or used as a wake subscription.
    pub(crate) targets: rustc_hash::FxHashMap<EntityId, ChaseTarget>,
    wolf_orders: rustc_hash::FxHashMap<EntityId, wolves::Orders>,
    escapes: rustc_hash::FxHashMap<EntityId, avoidance::Escape>,
    /// Active LeapAtTargetGoal bodies, independent of their remaining momentum.
    pub(crate) spider_leaps: rustc_hash::FxHashSet<EntityId>,
    pub(crate) native: crate::special_mobs::Runtime,
    pub(crate) battle: crate::battle::BattleState,
    pub(crate) events: Vec<crate::boundary::EntityEvent>,
    /// Blasts committed this tick (drained into the change set).
    pub(crate) explosions: Vec<ExplosionEvent>,
    /// Item entities blasts spawned (drained into the change set).
    pub(crate) spawned: Vec<EntityId>,
    /// Journaled mobs [`run`] removed (exploded creepers).
    pub(crate) removed: Vec<EntityId>,
    /// Pending enderman stare goals; runtime only, never part of a save image.
    pub(crate) enderman_gaze: rustc_hash::FxHashMap<EntityId, crate::enderman::PendingStare>,
    /// Last successful enderman transfer cue per entity, drained into the
    /// tick's entity events and mining effects at commit.
    pub(crate) enderman_cues: Vec<crate::enderman::TeleportCue>,
}

/// Native special brains and enderman anger own their target policy already.
pub(crate) fn retains_target(blueprint: &MobBlueprint) -> bool {
    if blueprint.name == "minecraft:enderman" {
        return false;
    }
    let mut melee = false;
    let mut ranged = false;
    let mut swell = false;
    let mut projectile = false;
    let mut native = false;
    for goal in &blueprint.goals {
        match goal.kind {
            GoalKind::MeleeChase => melee = true,
            GoalKind::RangedAttack => ranged = true,
            GoalKind::Swell => swell = true,
            GoalKind::Projectile => projectile = true,
            kind if crate::special_mobs::is_native_goal(kind) => native = true,
            _ => {}
        }
    }
    (ranged || swell || projectile || !native)
        && (melee
            || ranged
            || swell
            || matches!(
                blueprint.name.as_str(),
                "minecraft:llama" | "minecraft:trader_llama"
            ))
}

pub(crate) fn spider_leap_phase(id: EntityId, game_tick: u64) -> bool {
    // The clock is at the output frame; the existing activation phase uses
    // the input frame. Keep the stagger aligned until a tick is held.
    (id.0 as u64 ^ game_tick.saturating_sub(1)) & 1 == 0
}

pub(crate) fn spider_has_controlling_rider(
    registry: &crate::registry::CoreRegistry,
    entities: &crate::entities::EntityStore,
    spider: EntitySlot,
) -> bool {
    let Some(rider) = entities
        .row(spider)
        .entity_life
        .mount
        .riders
        .first()
        .and_then(|uuid| entities.slot_of_uuid(*uuid))
    else {
        return false;
    };
    let EntityKind::Mob { type_id } = entities.body(rider).kind else {
        return false;
    };
    !registry.tags.contains_raw_id(
        mc_data::tags::ENTITY_TYPE_REGISTRY,
        mc_data::tags::NON_CONTROLLING_RIDER,
        type_id as i32,
    )
}

/// Exact one-target validation, including eligibility changes that must not
/// leave creative, disconnected or dimension-transferred players attackable.
pub(crate) fn refresh_targets(state: &mut TickState) {
    state.hostile.spider_leaps.retain(|&id| {
        state.entities.slot_of(id).is_some_and(|slot| {
            let body = state.entities.body(slot);
            body.alive && !state.entities.ground(slot) && !state.entities.row(slot).controls.no_ai
        })
    });
    let sky_darken = if state.dimension.has_weather() {
        mc_light::sky_darken(state.day_time, state.rain_level, state.thunder_level)
    } else {
        15
    };
    crate::piglin::anger::sense(state);
    let mut targets = std::mem::take(&mut state.hostile.targets);
    let mut dropped = Vec::new();
    let reader = state.world.physics_reader();
    targets.retain(|&actor, memory| {
        let target = memory.id;
        let keep = (|| {
            let Some(slot) = memory
                .actor_slot
                .and_then(|cached| state.entities.live_slot_of(cached, actor))
                .or_else(|| state.entities.slot_of(actor))
            else {
                return false;
            };
            memory.actor_slot = Some(slot);
            let actor_body = state.entities.body(slot);
            let actor_row = state.entities.row(slot);
            let EntityKind::Mob { type_id } = actor_body.kind else {
                return false;
            };
            if crate::battle::battle_row(actor_body.faction) {
                return false; // BattleState is the sole battle target owner.
            }
            let from = state.entities.pos(slot);
            if !state
                .world
                .is_active((from[0].floor() as i32) >> 4, (from[2].floor() as i32) >> 4)
            {
                // Neither sense nor spend simulated memory in a cold chunk.
                return true;
            }
            let Some(blueprint) = state.registry.blueprint(type_id) else {
                return false;
            };
            if (!memory.wolf_pursuit() && !retains_target(blueprint))
                || actor_row.controls.no_ai
                || (blueprint.capabilities.dark_aggro_only
                    && !actor_row
                        .last_player_hit
                        .is_some_and(|(_, tick)| state.tick.saturating_sub(tick) < 100)
                    && {
                        let pos = state.entities.pos(slot);
                        !state
                            .world
                            .light_at(
                                pos[0].floor() as i32,
                                pos[1].floor() as i32,
                                pos[2].floor() as i32,
                            )
                            .is_some_and(|(sky, block)| {
                                block.max(sky.saturating_sub(sky_darken)) < 8
                            })
                    })
                || (blueprint.category == mc_data::entity_types::MobCategory::Monster
                    && state.difficulty == Difficulty::Peaceful)
            {
                return false;
            }
            let Some(victim) = memory
                .target_slot
                .and_then(|cached| state.entities.live_slot_of(cached, target))
                .or_else(|| state.entities.slot_of(target))
            else {
                return false;
            };
            memory.target_slot = Some(victim);
            let victim_body = state.entities.body(victim);
            let victim_row = state.entities.row(victim);
            if actor == target
                || victim_row.health <= 0.0
                || crate::axolotl::playing_dead(victim_row)
                || memory
                    .wolf_goal
                    .is_some_and(|goal| !wolves::valid(state, slot, victim, goal))
            {
                return false;
            }
            if matches!(victim_body.kind, EntityKind::Player { .. }) {
                let Some(player) = state.players.get(&target) else {
                    return false;
                };
                if !admits_target(player)
                    || state.session_locked(player.connection)
                    || matches!(
                        actor_row.special_mob.as_deref(),
                        Some(crate::special_mobs::Retained::PlayerIronGolem)
                    )
                {
                    return false;
                }
            }
            if !crate::piglin::anger::keep(state, slot, victim, &blueprint.name) {
                return false;
            }
            let at = state.entities.pos(victim);
            let distance = mc_target_grid::distance(from, at);
            if distance > f64::from(actor_row.sight_range) {
                return false;
            }
            if sees_with_reader(&state.registry, &state.entities, slot, victim, &reader) {
                memory.last_seen = at;
                memory.distance = distance;
                memory.unseen = 0;
            } else {
                // Only an explicit grudge can override the visible-player
                // sensor for either living piglin brain.
                if matches!(
                    blueprint.name.as_str(),
                    "minecraft:piglin" | "minecraft:piglin_brute"
                ) && !crate::piglin::anger::angry_at(state, slot, target)
                {
                    return false;
                }
                // Keep a route to the sighting, never a live fix through cover.
                memory.unseen += 1;
                let limit = if memory.zombie.is_some_and(|goal| goal.hurt_by)
                    || memory.wolf_goal == Some(wolves::Goal::Retaliate)
                {
                    300 // HurtByTargetGoal.start, rather than NearestAttackableTargetGoal.
                } else {
                    UNSEEN_MEMORY
                };
                if memory.unseen > limit {
                    return false;
                }
                memory.distance = mc_target_grid::distance(from, memory.last_seen);
            }
            true
        })();
        if !keep {
            dropped.push(actor);
        }
        keep
    });
    drop(reader);
    wolves::select(state, &mut targets);
    state.hostile.targets = targets;
    avoidance::prepare(state, sky_darken);
    for actor in dropped {
        if let Some(slot) = state.entities.slot_of(actor) {
            crate::piglin::anger::lost_target(state, slot);
            set_zombie_aggressive(state, slot, false);
        }
    }
}

/// The damage commit, not a polling sensor, offers the attacker as a target.
pub(crate) fn retaliate(state: &mut TickState, victim: EntitySlot, attacker: EntityId) {
    let body = state.entities.body(victim);
    let EntityKind::Mob { type_id } = body.kind else {
        return;
    };
    // Battle allegiance owns targeting, including after friendly projectile
    // hits: a battle unit answers through the battle (retaliation.rs).
    if crate::battle::battle_row(body.faction) {
        crate::battle::retaliation::hurt(state, victim, attacker);
        return;
    }
    let Some(blueprint) = state.registry.blueprint(type_id) else {
        return;
    };
    if !retains_target(blueprint)
        || matches!(
            blueprint.name.as_str(),
            "minecraft:slime" | "minecraft:magma_cube"
        )
    {
        return;
    }
    let Some(target) = state.entities.slot_of(attacker) else {
        return;
    };
    // Java 26.3 Creeper.registerGoals: HurtByTargetGoal (2) cannot
    // replace a running player goal (1) or another instance of itself.
    // Creeper.setTarget also refuses goats. Custom Swell goals are unchanged.
    if blueprint.has_goal(GoalKind::Swell)
        && (blueprint.name != "minecraft:creeper"
            || state.hostile.targets.contains_key(&body.id)
            || state.entities.row(target).controls.invulnerable
            || crate::statistics::living_type(state, attacker).is_none_or(crate::goat::is_goat)
            || wolves::friendly(state, victim, target)
            || (state.players.contains_key(&attacker)
                && crate::command_rules::boolean(
                    state,
                    crate::command_rules::BoolRule::UNIVERSAL_ANGER,
                )))
    {
        return;
    }
    if attacker != body.id
        && matches!(
            state.entities.body(target).kind,
            EntityKind::Player { .. } | EntityKind::Mob { .. }
        )
    {
        if matches!(
            blueprint.name.as_str(),
            "minecraft:piglin" | "minecraft:piglin_brute" | "minecraft:zombified_piglin"
        ) {
            crate::piglin::anger::hurt(state, victim, target);
            return;
        }
        state.hostile.targets.insert(
            body.id,
            ChaseTarget::seen((attacker, state.entities.pos(target)), 0.0),
        );
        set_zombie_aggressive(state, victim, true);
        if crate::llama::is_llama(type_id) {
            state.entities.body_mut(victim).attack_cooldown = 40;
        }
    }
}

impl HostileState {
    /// Ticks a creeper's fuse has burned.
    pub(crate) fn fuse(&self, id: EntityId) -> u32 {
        self.fuses.get(&id).map_or(0, |fuse| fuse.ticks)
    }

    pub(crate) fn swelling(&self, id: EntityId) -> bool {
        self.fuses.get(&id).is_some_and(|fuse| fuse.swelling)
    }

    /// Whether a special mob with no live survival/adventure target can skip
    /// this tick's serial pass. The caller has already established target
    /// absence (see [`has_live_targets`]).
    ///
    /// Ranged is skippable only without an engaged bow goal; Swell only
    /// with fuse 0 and neutral swell metadata (`swell_metadata_neutral`).
    /// Every other special never skips, so a positive fuse or retained
    /// swelling metadata still reaches the serial pass to unwind/reset.
    pub(crate) fn idle_without_targets(
        &self,
        id: EntityId,
        special: Special,
        swell_metadata_neutral: bool,
    ) -> bool {
        match special {
            Special::Ranged => !self.bows.contains_key(&id),
            Special::Swell => self.fuse(id) == 0 && swell_metadata_neutral,
            Special::Projectile | Special::Native(_) => false,
        }
    }
}

pub(crate) fn swell_metadata_neutral(row: &crate::entities::ColdRow) -> bool {
    !row.controls.ignited
        && row
            .appearance
            .extra
            .iter()
            .find(|(index, _)| *index == CREEPER_SWELL_DIR_INDEX)
            .is_none_or(|(_, value)| *value == EntityDataValue::VarInt(-1))
}

/// One serial pass over this tick's active special mobs. NoAI bodies retain
/// restart-local decisions while absent from the active pass.
pub(crate) fn run(
    state: &mut TickState,
    intents: &mut Vec<Intent>,
    specials: &[(EntityId, Special)],
) {
    if specials.is_empty() {
        let entities = &state.entities;
        state
            .hostile
            .fuses
            .retain(|id, _| entities.slot_of(*id).is_some());
        state
            .hostile
            .bows
            .retain(|id, _| entities.slot_of(*id).is_some());
        state
            .hostile
            .native
            .attacks
            .retain(|id, _| entities.slot_of(*id).is_some());
        return;
    }
    let targets = player_targets(state);
    let target_grid = TargetGrid::for_consumers(&targets, specials.len());
    let mut gone: Vec<EntityId> = Vec::new();
    for &(id, special) in specials {
        // Targetless, disengaged Ranged skips before any slot/ColdRow lookup.
        // Swell never skips here (neutrality needs the row, so `false`
        // defers it to the post-lookup guard); Ranged ignores the flag.
        let targets_empty = targets.is_empty() && !state.hostile.targets.contains_key(&id);
        if special == Special::Projectile
            || targets_empty && state.hostile.idle_without_targets(id, special, false)
        {
            continue;
        }
        let active = state.entities.slot_of_any(id).is_some_and(|slot| {
            if targets_empty
                && state.hostile.idle_without_targets(
                    id,
                    special,
                    special == Special::Swell && swell_metadata_neutral(state.entities.row(slot)),
                )
            {
                return false;
            }
            let pos = state.entities.pos(slot);
            state
                .world
                .is_active((pos[0].floor() as i32) >> 4, (pos[2].floor() as i32) >> 4)
        });
        if !active {
            continue;
        }
        match special {
            Special::Ranged => shoot(state, id, &target_grid),
            Special::Swell => swell(state, intents, id, &target_grid, &mut gone),
            Special::Projectile => {}
            Special::Native(kind) => {
                crate::special_mobs::run(state, intents, id, kind, &target_grid)
            }
        }
    }
    // Removal swaps the last row into the hole: highest slots first.
    let mut slots: Vec<EntitySlot> = gone
        .iter()
        .filter_map(|id| state.entities.slot_of_any(*id))
        .collect();
    slots.sort_unstable_by_key(|slot| std::cmp::Reverse(slot.0));
    slots.dedup();
    for slot in slots {
        state.remove_entity(slot);
    }
    let entities = &state.entities;
    state
        .hostile
        .fuses
        .retain(|id, _| entities.slot_of(*id).is_some());
    state
        .hostile
        .bows
        .retain(|id, _| entities.slot_of(*id).is_some());
    state
        .hostile
        .native
        .attacks
        .retain(|id, _| entities.slot_of(*id).is_some());
}

/// Whether a player admits monster targeting: survival/adventure with a live
/// row (not creative, not spectating). Shared by [`has_live_targets`] and
/// `player_targets` so the allocation-free check agrees with the table.
fn admits_target(player: &crate::player::PlayerState) -> bool {
    !player.creative() && !player.spectator()
}

/// Whether any live player can be targeted this tick, without allocating:
/// exactly `!player_targets(state).is_empty()`.
pub(crate) fn has_live_targets(state: &TickState) -> bool {
    state.players.iter().any(|(id, player)| {
        admits_target(player)
            && !state.session_locked(player.connection)
            && state.entities.slot_of(*id).is_some()
    })
}

/// Live players a monster may target: not creative, not spectating.
fn player_targets(state: &TickState) -> Vec<(EntityId, [f64; 3])> {
    let mut out: Vec<(EntityId, [f64; 3])> = state
        .players
        .iter()
        .filter(|(_, player)| admits_target(player) && !state.session_locked(player.connection))
        .filter_map(|(id, _)| {
            state
                .entities
                .slot_of(*id)
                .map(|slot| (*id, state.entities.pos(slot)))
        })
        .collect();
    out.sort_unstable_by_key(|(id, _)| id.0);
    out
}

fn nearest(
    state: &TickState,
    actor: EntityId,
    targets: &TargetGrid<'_>,
    from: [f64; 3],
    reach: f64,
) -> Option<ChaseTarget> {
    let slot = state.entities.slot_of(actor)?;
    if crate::battle::battle_row(state.entities.body(slot).faction) {
        return None; // Battle archery owns faction shots and cadence.
    }
    // Specials run after motion, so check the new eye positions before acting.
    let visible = |id| {
        state.entities.slot_of(id).is_some_and(|victim| {
            sees(&state.world, &state.registry, &state.entities, slot, victim)
        })
    };
    if let Some(mut memory) = state.hostile.targets.get(&actor).copied() {
        memory.distance = mc_target_grid::distance(from, memory.last_seen);
        if memory.distance > reach {
            return None;
        }
        if memory.visible() && !visible(memory.id) {
            memory.unseen = 1;
        }
        return Some(memory);
    }
    targets
        .nearest_within(from, reach, |(id, _)| visible(*id))
        .map(|(index, distance)| ChaseTarget::seen(targets.table()[index], distance))
}

fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

/// Whether no solid block lies between `from` and `to` (sampled every
/// quarter block, the end cells excluded; unloaded space blocks). Shared
/// with the explosion exposure rays.
pub(crate) fn sight_clear(state: &TickState, from: [f64; 3], to: [f64; 3]) -> bool {
    sight_clear_in(&state.world, &state.registry, from, to)
}

pub(crate) fn sight_clear_in(
    world: &crate::world::ChunkWorld,
    registry: &crate::registry::CoreRegistry,
    from: [f64; 3],
    to: [f64; 3],
) -> bool {
    ray_clear(from, to, |x, y, z| {
        world
            .block_at(x, y, z)
            .is_some_and(|block| registry.materials.classify(block) != BlockMaterial::Solid)
    })
}

pub(crate) fn ray_clear(
    from: [f64; 3],
    to: [f64; 3],
    passable: impl Fn(i32, i32, i32) -> bool,
) -> bool {
    let length = distance(from, to);
    let steps = (length / 0.25).ceil().max(1.0) as u32;
    (1..steps).all(|i| {
        let t = f64::from(i) / f64::from(steps);
        let at = |axis: usize| (from[axis] + (to[axis] - from[axis]) * t).floor() as i32;
        passable(at(0), at(1), at(2))
    })
}

pub(crate) fn rng_for(state: &TickState, id: EntityId) -> Rng {
    Rng((state.world.seed() as u64)
        ^ state.tick.wrapping_mul(0x9E37_79B9_7F4A_7C15)
        ^ (id.0 as u64).wrapping_mul(0xBF58_476D_1CE4_E5B9))
}

/// Writes changed metadata only and returns whether it changed. No-op reads take
/// no mutable custody; the edge and native journal diff real appearance changes.
pub(crate) fn set_extra(
    state: &mut TickState,
    slot: EntitySlot,
    index: u8,
    default: EntityDataValue,
    value: EntityDataValue,
) -> bool {
    let row = state.entities.row(slot);
    let current = row
        .appearance
        .extra
        .iter()
        .find(|(at, _)| *at == index)
        .map_or(&default, |(_, value)| value);
    if *current == value {
        return false;
    }
    let row = state.entities.row_mut(slot);
    let appearance = Arc::make_mut(&mut row.appearance);
    match appearance.extra.iter_mut().find(|(at, _)| *at == index) {
        Some(entry) => entry.1 = value,
        None => appearance.extra.push((index, value)),
    }
    true
}

/// The mob-flags byte [`set_zombie_aggressive`] would write for this slot and
/// the entity it belongs to, or `None` when the write is a no-op. A pure read:
/// the resting writeback runs it in parallel to find the few rows that change.
pub(crate) fn zombie_arms_update(
    entities: &crate::entities::EntityStore,
    registry: &crate::registry::CoreRegistry,
    slot: EntitySlot,
    aggressive: bool,
) -> Option<(EntityId, i8)> {
    zombie_arms_update_row(
        entities.body(slot),
        entities.row(slot),
        registry,
        aggressive,
    )
}

pub(crate) fn zombie_arms_update_row(
    body: &crate::entities::Body,
    row: &crate::entities::ColdRow,
    registry: &crate::registry::CoreRegistry,
    aggressive: bool,
) -> Option<(EntityId, i8)> {
    let EntityKind::Mob { type_id } = body.kind else {
        return None;
    };
    if !registry
        .blueprint(type_id)
        .is_some_and(|blueprint| blueprint.capabilities.aggressive_arms)
    {
        return None;
    }
    let flags = row
        .appearance
        .extra
        .iter()
        .find_map(|(index, value)| match (index, value) {
            (15, EntityDataValue::Byte(flags)) => Some(*flags),
            _ => None,
        })
        .unwrap_or(0);
    let next = if aggressive { flags | 4 } else { flags & !4 };
    (next != flags).then_some((body.id, next))
}

/// Publish the zombie chase pose without disturbing unrelated mob-flag bits.
pub(crate) fn set_zombie_aggressive(state: &mut TickState, slot: EntitySlot, aggressive: bool) {
    if let Some((id, next)) = zombie_arms_update(&state.entities, &state.registry, slot, aggressive)
    {
        set_zombie_arms(state, slot, id, next);
    }
}

/// Write a [`zombie_arms_update`] result.
pub(crate) fn set_zombie_arms(state: &mut TickState, slot: EntitySlot, id: EntityId, next: i8) {
    set_extra(
        state,
        slot,
        15,
        EntityDataValue::Byte(0),
        EntityDataValue::Byte(next),
    );
    state.appearance_changed.push(id);
}

// --- skeleton ---------------------------------------------------------

pub(crate) fn bow_hand(
    registry: &crate::registry::CoreRegistry,
    row: &crate::entities::ColdRow,
) -> Option<Hand> {
    [Hand::Main, Hand::Off]
        .into_iter()
        .zip(&row.appearance.equipment)
        .find_map(|(hand, stack)| {
            let item = stack.as_ref().filter(|stack| !stack.is_empty())?;
            registry
                .items
                .name_of(item.item_id)
                .is_some_and(|name| name.as_str() == "minecraft:bow")
                .then_some(hand)
        })
}

pub(crate) fn mob_melee_in_range(
    registry: &crate::registry::CoreRegistry,
    entities: &crate::entities::EntityStore,
    actor: EntitySlot,
    target: EntityId,
) -> bool {
    let Some(target) = entities.slot_of(target) else {
        return false;
    };
    let range = entities.row(actor).appearance.equipment[0]
        .as_ref()
        .and_then(|held| registry.item_facts.facts_for_stack(held, &registry.items))
        .and_then(|facts| facts.attack_range);
    crate::battle::in_melee_range(entities, actor, target, crate::battle::melee_reach(range))
}

fn set_bow_pose(state: &mut TickState, slot: EntitySlot, pose: Option<MobBowPose>) {
    if state.entities.row(slot).appearance.mob_bow_pose != pose {
        Arc::make_mut(&mut state.entities.row_mut(slot).appearance).mob_bow_pose = pose;
    }
}

fn stop_bow(state: &mut TickState, slot: EntitySlot, id: EntityId) {
    if state.hostile.bows.remove(&id).is_some() {
        set_bow_pose(state, slot, None);
    }
}

/// Shoot the nearest visible player in range once the cooldown ran down
/// (vanilla `AbstractSkeleton.performRangedAttack`: aim at the target's
/// body with a gravity lift, 1.6 blocks/tick, inaccuracy `14 - 4 *
/// difficulty`).
fn shoot(state: &mut TickState, id: EntityId, targets: &TargetGrid<'_>) {
    let Some(slot) = state.entities.slot_of(id) else {
        return;
    };
    // AvoidEntityGoal already owns MOVE. Stop the draw, even on the
    // would-be release tick; a later bow goal starts a fresh draw.
    if state.hostile.escaping(id) {
        stop_bow(state, slot, id);
        return;
    }
    let body = state.entities.body(slot);
    let row = state.entities.row(slot);
    let Some(hand) = bow_hand(&state.registry, row) else {
        stop_bow(state, slot, id);
        return;
    };
    let (reach, height, base_damage) =
        (f64::from(row.attack_reach), body.height, row.attack_damage);
    let pos = state.entities.pos(slot);
    let Some(memory) = nearest(state, id, targets, pos, reach) else {
        stop_bow(state, slot, id);
        return;
    };
    if body.attack_cooldown > 0 {
        return;
    }
    let eye = [pos[0], pos[1] + height * 0.85, pos[2]];
    let target = memory.last_seen;
    let visible = memory.visible();
    let bow = state.hostile.bows.entry(id).or_default();
    if let Some(draw) = bow.as_mut().filter(|draw| draw.hand == hand) {
        draw.ticks = draw.ticks.saturating_add(1);
        draw.unseen = if visible { 0 } else { draw.unseen + 1 };
        if !visible && draw.unseen > BOW_UNSEEN_TIMEOUT {
            *bow = None;
            set_bow_pose(state, slot, Some(MobBowPose::Ready));
            return;
        }
        if !visible || draw.ticks < BOW_DRAW_TICKS {
            return;
        }
    } else {
        *bow = visible.then_some(BowDraw {
            hand,
            ticks: 0,
            unseen: 0,
        });
        let pose = if visible {
            MobBowPose::Drawing(hand)
        } else {
            MobBowPose::Ready
        };
        set_bow_pose(state, slot, Some(pose));
        return;
    }
    let muzzle = [eye[0], eye[1] - 0.1, eye[2]];
    let dx = target[0] - muzzle[0];
    let dz = target[2] - muzzle[2];
    // Vanilla aims at the body third of the target and lifts for gravity.
    let dy = target[1] + 0.6 - muzzle[1];
    let lift = mth::length2(dx, dz) * 0.2;
    let aim = [dx, dy + lift, dz];
    let length = (aim[0] * aim[0] + aim[1] * aim[1] + aim[2] * aim[2]).sqrt();
    let inaccuracy = match state.difficulty {
        Difficulty::Peaceful => 14.0,
        Difficulty::Easy => 10.0,
        Difficulty::Normal => 6.0,
        Difficulty::Hard => 2.0,
    };
    let mut rng = rng_for(state, id);
    let spread = 0.017_227_5 * inaccuracy;
    let velocity: [f64; 3] = std::array::from_fn(|axis| {
        (aim[axis] / length + (rng.unit() - rng.unit()) * spread) * ARROW_SPEED
    });
    if launch_arrow(state, id, muzzle, velocity, base_damage).is_some() {
        state.hostile.bows.insert(id, None);
        set_bow_pose(state, slot, Some(MobBowPose::Ready));
        let parched = matches!(state.entities.body(slot).kind, EntityKind::Mob { type_id }
            if state.registry.blueprint(type_id).is_some_and(|bp| bp.capabilities.parched_bow));
        state.entities.body_mut(slot).attack_cooldown = match (parched, state.difficulty) {
            (true, Difficulty::Hard) => 50,
            (true, _) => 70,
            (false, Difficulty::Hard) => HARD_BOW_INTERVAL,
            (false, _) => BOW_INTERVAL,
        };
    }
}

/// Spawn an arrow at `from` flying `velocity` blocks per tick; it hits for
/// `ceil(speed * base_damage)` (vanilla) and never hits `owner`.
pub(crate) fn launch_arrow(
    state: &mut TickState,
    owner: EntityId,
    from: [f64; 3],
    velocity: [f64; 3],
    base_damage: f32,
) -> Option<EntityId> {
    let shooter = state.entities.slot_of(owner);
    let owner_uuid = shooter.map(|slot| state.entities.row(slot).uuid);
    let mut record = crate::projectiles::ProjectileState::new(
        crate::projectiles::ProjectileKind::Arrow,
        owner_uuid,
        mc_data::ItemStack::EMPTY,
    );
    record.damage = base_damage;
    record.mob_damage = true;
    let mob = shooter.and_then(|slot| {
        let body = state.entities.body(slot);
        let EntityKind::Mob { type_id } = body.kind else {
            return None;
        };
        Some((state.registry.blueprint(type_id)?, body.faction))
    });
    let effect = mob.and_then(|(bp, _)| {
        if bp.capabilities.poison_arrows {
            Some(("minecraft:poison", 100))
        } else if bp.capabilities.parched_bow {
            Some(("minecraft:weakness", 600))
        } else {
            None
        }
    });
    if let Some((effect, duration)) = effect {
        let item = mc_data::Identifier::parse("minecraft:tipped_arrow").expect("vanilla item");
        let item_id = state.registry.items.id_of(&item)?;
        record.stack = mc_data::ItemStack::new(item_id, 1);
        record
            .stack
            .extended_mut()
            .potion_custom_effects
            .push(mc_data::item_stack::PotionEffect {
                id: mc_data::Identifier::parse(effect).expect("vanilla effect"),
                amplifier: 0,
                duration,
                ambient: false,
                show_particles: true,
                show_icon: true,
                hidden: None,
            });
    } else if mob.is_some_and(|(bp, faction)| {
        bp.name == "minecraft:skeleton" && !crate::battle::battle_row(faction)
    }) {
        // Server rule: an ordinary skeleton's arrow is recoverable once it sticks.
        static ARROW: std::sync::LazyLock<mc_data::Identifier> = std::sync::LazyLock::new(|| {
            mc_data::Identifier::parse("minecraft:arrow").expect("vanilla item")
        });
        record.stack = mc_data::ItemStack::new(state.registry.items.id_of(&ARROW)?, 1);
        record.pickup = true;
    }
    crate::projectiles::launch(state, record, from, velocity)
}

// --- swell (creeper) ----------------------------------------------------

/// Clients animate the fuse from [`CREEPER_SWELL_DIR_INDEX`] only on the
/// creeper wire layout; other presentations keep the fuse server-side.
static CREEPER_WIRE_TYPE: std::sync::LazyLock<Option<u32>> =
    std::sync::LazyLock::new(|| crate::piglin::type_id_of("minecraft:creeper"));

/// Native entity-use admission. The outer dispatcher checks reach and plugin
/// custody; inventory debit and retained ignition are applied together here.
pub(crate) fn ignite(
    state: &mut TickState,
    actor: EntityId,
    target: EntityId,
    hand: mc_domain::Hand,
) -> bool {
    let Some(slot) = state.entities.slot_of(target) else {
        return false;
    };
    let body = state.entities.body(slot);
    let crate::entities::EntityKind::Mob { type_id } = body.kind else {
        return false;
    };
    if !body.alive
        || !state
            .registry
            .blueprint(type_id)
            .is_some_and(|bp| bp.capabilities.explodes.is_some())
    {
        return false;
    }
    let Some(player) = state.players.get(&actor) else {
        return false;
    };
    let held = &player.inventory.slots[crate::tick::held_slot_index(player, hand)];
    let Some(name) = state.registry.items.name_of(held.item_id) else {
        return false;
    };
    let tool = name.as_str() == "minecraft:flint_and_steel";
    if held.is_empty() || (!tool && name.as_str() != "minecraft:fire_charge") {
        return false;
    }
    if player.spectator() || player.vitals.is_dead() || player.item_on_cooldown(held.item_id) {
        return true;
    }
    if tool {
        let Ok(wear) = crate::copper::prepare_tool_wear(state, actor, hand) else {
            return true;
        };
        state.apply_player_tool_wear(actor, wear);
    } else {
        if crate::tick::held_debit_below_floor(state, actor, hand, 1) {
            return true;
        }
        let player = state.players.get_mut(&actor).expect("admitted player");
        let connection = player.connection;
        let effects = player.consume_held(hand, 1);
        for change in effects.changes {
            state.push_player(connection, change);
        }
    }
    state.entities.row_mut(slot).controls.ignited = true;
    true
}

/// Advance a swell fuse (vanilla `SwellGoal`): it starts within the
/// blueprint's reach of a visible target, keeps burning while the target
/// stays within 7 blocks in sight and loses a tick per tick otherwise. The
/// fuse length and blast are the blueprint's [`Capabilities::explodes`](mc_blueprint::Capabilities::explodes).
fn swell(
    state: &mut TickState,
    intents: &mut Vec<Intent>,
    id: EntityId,
    targets: &TargetGrid<'_>,
    gone: &mut Vec<EntityId>,
) {
    let Some(slot) = state.entities.slot_of(id) else {
        return;
    };
    let body = state.entities.body(slot);
    let crate::entities::EntityKind::Mob { type_id } = body.kind else {
        return;
    };
    let Some(explosion) = state
        .registry
        .blueprint(type_id)
        .and_then(|blueprint| blueprint.capabilities.explodes)
    else {
        return;
    };
    let row = state.entities.row(slot);
    let charged = row.entity_life.charged_lightning;
    let start = f64::from(row.attack_reach);
    let pos = state.entities.pos(slot);
    let previous = state.hostile.fuses.get(&id).copied().unwrap_or_default();
    let fuse = previous.ticks;
    // The seven-block leash only sustains a positive direction. After
    // losing the target, a nonzero remainder alone cannot restart SwellGoal.
    let swelling = row.controls.ignited
        || nearest(state, id, targets, pos, FUSE_KEEP_DISTANCE).is_some_and(|memory| {
            memory.visible() && (previous.swelling || memory.distance < start)
        });
    let next = if swelling {
        fuse + 1
    } else {
        fuse.saturating_sub(1)
    };
    if Some(mc_blueprint::wire_type_id(type_id)) == *CREEPER_WIRE_TYPE {
        // The swell direction animates the client. Like Creeper.tick, send a
        // separate level sound only at zero, not when a decaying fuse resumes.
        if swelling && fuse == 0 && !state.entities.sound_suppressed(slot) {
            crate::command_sound::play_at(
                state,
                pos,
                "minecraft:entity.creeper.primed",
                crate::command_sound::HOSTILE,
                1.0,
                0.5,
            );
        }
        set_extra(
            state,
            slot,
            CREEPER_SWELL_DIR_INDEX,
            EntityDataValue::VarInt(-1),
            EntityDataValue::VarInt(if swelling { 1 } else { -1 }),
        );
    }
    if next >= explosion.fuse_ticks {
        let seq = state.next_seq(id);
        intents.push(Intent {
            actor: id,
            seq,
            kind: IntentKind::Explode {
                center: pos,
                power: explosion.power * if charged { 2.0 } else { 1.0 },
                mob_grief: Some(if explosion.griefing {
                    crate::command_rules::MobGrief::Creeper
                } else {
                    crate::command_rules::MobGrief::Never
                }),
                kill_credit: crate::statistics::living_type(state, id).map(|type_id| (id, type_id)),
            },
            footprint: Footprint::default(),
        });
        state.hostile.fuses.remove(&id);
        state.hostile.removed.push(id);
        gone.push(id);
    } else if next == 0 {
        state.hostile.fuses.remove(&id);
    } else {
        state.hostile.fuses.insert(
            id,
            Fuse {
                ticks: next,
                swelling,
            },
        );
    }
}
