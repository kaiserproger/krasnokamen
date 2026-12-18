//! Wolf target selection. The ordinary chase memory owns movement, sight and
//! expiry. A wolf without a selected target is still a passive animal: it
//! must never fall through to the monster search for the nearest player.
use super::{ChaseTarget, admits_target, sees};
use crate::entities::{EntityKind, EntitySlot};
use crate::intent::DamageSource;
use crate::tick::{DamagePiece, TickState};
use mc_domain::EntityId;
use rustc_hash::FxHashMap;

pub(crate) static TYPE: std::sync::LazyLock<u32> =
    std::sync::LazyLock::new(|| crate::piglin::type_id_of("minecraft:wolf").expect("wolf type"));

fn wolf(kind: EntityKind) -> bool {
    kind == (EntityKind::Mob { type_id: *TYPE })
}

/// Relative TARGET priorities in Wolf.registerGoals (Java 26.3).
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(super) enum Goal {
    DefendOwner,
    AssistOwner,
    Retaliate,
    Prey,
    Hatchling,
    Skeleton,
}

#[derive(Clone, Copy, Debug)]
struct Hit {
    source: EntityId,
    target: EntityId,
    tick: u64,
}

/// Only unconsumed damage notifications need storage. Separate latches let
/// each pet start its own goal once, including after a sit order is lifted.
#[derive(Debug, Default)]
pub(super) struct Orders {
    defend: Option<Hit>,
    assist: Option<Hit>,
    retaliate: Option<Hit>,
}

/// Called only after admission (protection, shield and hurt window). A sweep
/// secondary or thorns is not the player's selected attack target.
pub(crate) fn accepted_hit(
    state: &mut TickState,
    victim: EntitySlot,
    piece: &DamagePiece,
    cause: Option<EntityId>,
) {
    let body = state.entities.body(victim);
    let target = body.id;
    let pet_hit = wolf(body.kind) && !crate::battle::battle_row(body.faction);
    let player_hit = matches!(body.kind, EntityKind::Player { .. });
    if pet_hit && state.entities.row(victim).entity_life.sitting {
        // Wolf.hurtServer cancels the sit order when the wolf itself is hurt.
        state.entities.row_mut(victim).entity_life.sitting = false;
        crate::taming::sync(state, victim);
    }
    let Some(source) = cause.filter(|&id| id != target) else {
        return;
    };
    let mut wolves = state.entities.mob_slots(*TYPE).peekable();
    if wolves.peek().is_none() {
        return;
    }
    let Some(attacker) = state.entities.slot_of(source) else {
        return;
    };
    let player_attack = matches!(
        state.entities.body(attacker).kind,
        EntityKind::Player { .. }
    ) && match piece.source {
        Some(DamageSource::Melee { .. } | DamageSource::Mace { .. }) => {
            piece.kind == mc_survival::DamageKind::Melee
        }
        Some(DamageSource::Projectile { direct_type_id, .. }) => matches!(
            crate::piglin::name(direct_type_id),
            "minecraft:arrow" | "minecraft:spectral_arrow"
        ),
        _ => false,
    };
    if !player_hit && !player_attack && !pet_hit {
        return;
    }
    let hit = Hit {
        source,
        target,
        tick: state.world.game_tick(),
    };
    let entities = &state.entities;
    let requests = &mut state.hostile.wolf_orders;
    if pet_hit {
        requests.entry(target).or_default().retaliate = Some(hit);
    }
    let defend = player_hit
        && !state.registry.tags.contains_raw_id(
            "minecraft:damage_type",
            "minecraft:no_wolf_retaliation",
            crate::intent::hit_type_id(
                piece.kind,
                piece.source,
                state.players.contains_key(&source),
            ),
        );
    // The native species index, not a player proximity list: owners are UUIDs.
    for slot in wolves {
        let other = entities.body(slot);
        if !other.alive || crate::battle::battle_row(other.faction) {
            continue;
        }
        let life = &entities.row(slot).entity_life;
        let owner = life.taming.owner;
        if life.tamed && player_hit && owner == Some(entities.row(victim).uuid) {
            requests.entry(other.id).or_default().defend = defend.then_some(hit);
        }
        if life.tamed && player_attack && owner == Some(entities.row(attacker).uuid) {
            requests.entry(other.id).or_default().assist = Some(hit);
        }
        // HurtByTargetGoal alerts idle members of the same pack, not another
        // owner's dogs or a seated pet. The receiver still checks its target.
        if pet_hit
            && slot != victim
            && !life.sitting
            && owner == entities.row(victim).entity_life.taming.owner
            && !state.hostile.targets.contains_key(&other.id)
        {
            let [x, y, z] = entities.pos(slot);
            let [a, b, c] = entities.pos(victim);
            let range = f64::from(entities.row(victim).sight_range);
            if (x - a).abs().max((z - c).abs()) <= range && (y - b).abs() <= 10.0 {
                requests.entry(other.id).or_default().retaliate = Some(hit);
            }
        }
    }
}

fn owner(state: &TickState, slot: EntitySlot) -> Option<EntityId> {
    let life = &state.entities.row(slot).entity_life;
    let player = state.entities.slot_of_uuid(life.taming.owner?)?;
    let id = state.entities.body(player).id;
    let session = state.players.get(&id)?;
    (life.tamed && !session.spectator() && !state.session_locked(session.connection)).then_some(id)
}

pub(crate) fn team(state: &TickState, slot: EntitySlot) -> Option<&crate::scoreboard::Team> {
    let id = owner(state, slot).unwrap_or(state.entities.body(slot).id);
    if let Some(name) = state.connections.name_of(id) {
        return state.scoreboard.team_for(name);
    }
    let uuid = state.entities.row(slot).uuid;
    state.scoreboard.team_for(
        uuid.as_hyphenated()
            .encode_lower(&mut uuid::Uuid::encode_buffer()),
    )
}

pub(super) fn friendly(state: &TickState, actor: EntitySlot, victim: EntitySlot) -> bool {
    let pet = &state.entities.row(actor).entity_life;
    let target = state.entities.row(victim);
    if let Some(uuid) = pet.taming.owner
        && (uuid == target.uuid || Some(uuid) == target.entity_life.taming.owner)
    {
        return true;
    }
    !state.scoreboard.teams.is_empty()
        && team(state, actor).is_some_and(|allies| {
            team(state, victim).is_some_and(|other| std::ptr::eq(allies, other))
        })
}

/// Wolf.wantsToAttack applies to owner commands, not to natural prey selection.
/// Re-evaluate alliances on retention and at merge, including newly tamed pets.
pub(super) fn valid(state: &TickState, actor: EntitySlot, victim: EntitySlot, goal: Goal) -> bool {
    let entities = &state.entities;
    let row = entities.row(actor);
    let target = entities.body(victim);
    let other = entities.row(victim);
    if !wolf(entities.body(actor).kind)
        || !entities.body(actor).alive
        || actor == victim
        || !target.alive
        || other.health <= 0.0
        || other.controls.invulnerable
        || crate::axolotl::playing_dead(other)
        || crate::taming::suppress_ai(entities, row)
        || friendly(state, actor, victim)
    {
        return false;
    }
    let player = owner(state, actor);
    if player.is_some_and(|id| crate::battle::live_players::same_side(state, id, target.id)) {
        return false;
    }
    if goal >= Goal::Prey {
        return natural_goal(state, victim, row.entity_life.tamed) == Some(goal);
    }
    let commanded = matches!(goal, Goal::DefendOwner | Goal::AssistOwner);
    if commanded && player.is_none() {
        return false;
    }
    match target.kind {
        EntityKind::Player { .. } => {
            state
                .players
                .get(&target.id)
                .is_some_and(|p| admits_target(p) && !state.session_locked(p.connection))
                && (!row.entity_life.tamed
                    || (player.is_some()
                        && crate::command_rules::boolean(
                            state,
                            crate::command_rules::BoolRule::PVP,
                        )))
        }
        EntityKind::Mob { type_id } => {
            let Some(bp) = state.registry.blueprint(type_id) else {
                return false;
            };
            bp.name != "minecraft:armor_stand"
                && (!commanded
                    || (!matches!(bp.name.as_str(), "minecraft:creeper" | "minecraft:ghast")
                        && (!other.entity_life.tamed || wolf(target.kind))))
        }
        _ => false,
    }
}

pub(crate) fn permits_strike(state: &TickState, actor: EntitySlot, victim: EntitySlot) -> bool {
    let body = state.entities.body(actor);
    if !wolf(body.kind) || crate::battle::battle_row(body.faction) {
        return true;
    }
    let id = state.entities.body(victim).id;
    state
        .hostile
        .targets
        .get(&body.id)
        .filter(|memory| memory.id == id)
        .and_then(|memory| memory.wolf_goal)
        .is_some_and(|goal| valid(state, actor, victim, goal))
        && !state.entities.row(actor).controls.no_ai
        && super::mob_melee_in_range(&state.registry, &state.entities, actor, id)
}

pub(super) fn active(state: &TickState, slot: EntitySlot) -> bool {
    let chunk = state.entities.chunk_of(slot);
    let body = state.entities.body(slot);
    let row = state.entities.row(slot);
    body.alive
        && !crate::battle::battle_row(body.faction)
        && !row.controls.no_ai
        && !crate::taming::suppress_ai(&state.entities, row)
        && state.world.is_active(chunk.x, chunk.z)
}

fn acquire(
    state: &TickState,
    actor: EntitySlot,
    victim: EntitySlot,
    goal: Goal,
    distance: f64,
) -> Option<ChaseTarget> {
    let entities = &state.entities;
    if distance > f64::from(entities.row(actor).sight_range)
        || !sees(&state.world, &state.registry, entities, actor, victim)
    {
        return None;
    }
    let target = (entities.body(victim).id, entities.pos(victim));
    Some(ChaseTarget {
        wolf_goal: Some(goal),
        ..ChaseTarget::seen(target, distance)
    })
}

impl Orders {
    fn choose(
        &mut self,
        state: &TickState,
        actor: EntitySlot,
        targets: &mut FxHashMap<EntityId, ChaseTarget>,
    ) -> bool {
        let id = state.entities.body(actor).id;
        let ready = active(state, actor);
        for (goal, request) in [
            (Goal::DefendOwner, &mut self.defend),
            (Goal::AssistOwner, &mut self.assist),
            (Goal::Retaliate, &mut self.retaliate),
        ] {
            let Some(hit) = *request else { continue };
            let (player, target) = match goal {
                Goal::DefendOwner => (Some(hit.target), hit.source),
                Goal::AssistOwner => (Some(hit.source), hit.target),
                _ => (None, hit.source),
            };
            let Some(victim) = state.entities.slot_of(target) else {
                *request = None;
                continue;
            };
            // LastHurtByMob expires; LastHurtMob lives until replaced or dead.
            if player.is_some_and(|p| owner(state, actor) != Some(p))
                || (goal != Goal::AssistOwner
                    && state.world.game_tick().saturating_sub(hit.tick) > 100)
            {
                *request = None;
                continue;
            }
            if !ready
                || targets
                    .get(&id)
                    .and_then(|m| m.wolf_goal)
                    .is_some_and(|g| g <= goal)
            {
                continue;
            }
            if !valid(state, actor, victim, goal) {
                *request = None;
                continue;
            }
            let distance =
                mc_target_grid::distance(state.entities.pos(actor), state.entities.pos(victim));
            if let Some(memory) = acquire(state, actor, victim, goal, distance) {
                targets.insert(id, memory);
                *request = None;
            }
        }
        self.defend.is_some() || self.assist.is_some() || self.retaliate.is_some()
    }
}

fn natural_goal(state: &TickState, slot: EntitySlot, tamed: bool) -> Option<Goal> {
    let body = state.entities.body(slot);
    let EntityKind::Mob { type_id } = body.kind else {
        return None;
    };
    if super::avoidance::SKELETONS.contains(&type_id) {
        return Some(Goal::Skeleton);
    }
    match crate::piglin::name(type_id) {
        "minecraft:sheep" | "minecraft:rabbit" | "minecraft:fox" if !tamed => Some(Goal::Prey),
        "minecraft:turtle" if !tamed && !crate::entity_life::adult(state.entities.row(slot)) => {
            let [x, y, z] = state.entities.pos(slot);
            let bounds = mc_physics::EntityBody {
                position: mc_physics::Vec3::new(x, y, z),
                velocity: mc_physics::Vec3::ZERO,
                aabb: mc_physics::Aabb {
                    half_width: body.half_width,
                    height: body.height,
                },
                on_ground: state.entities.ground(slot),
            };
            (!crate::fluids::body_overlaps_water(state, bounds)).then_some(Goal::Hatchling)
        }
        _ => None,
    }
}

/// One staggered local query for all natural goals. Priority outranks distance;
/// an equal-priority sighting never steals the current goal.
fn hunt(state: &TickState, actor: EntitySlot, current: Option<Goal>) -> Option<ChaseTarget> {
    let row = state.entities.row(actor);
    let from = state.entities.pos(actor);
    let range = f64::from(row.sight_range);
    let chunk = |v: f64| mc_physics::mth::floor_i32(v).div_euclid(16);
    let xs = chunk(from[0] - range)..=chunk(from[0] + range);
    let zs = chunk(from[2] - range)..=chunk(from[2] + range);
    let mut best: Option<(Goal, ChaseTarget)> = None;
    let mut visit = |slot| {
        let body = state.entities.body(slot);
        if !body.alive {
            return;
        }
        let Some(goal) = natural_goal(state, slot, row.entity_life.tamed) else {
            return;
        };
        if current.is_some_and(|g| g <= goal) {
            return;
        }
        let distance = mc_target_grid::distance(from, state.entities.pos(slot));
        if distance <= range
            && best
                .is_none_or(|(rank, old)| (goal, distance, body.id) < (rank, old.distance, old.id))
            && valid(state, actor, slot, goal)
            && let Some(memory) = acquire(state, actor, slot, goal, distance)
        {
            best = Some((goal, memory));
        }
    };
    // Bound oversized custom follow ranges by occupied columns, not empty space.
    let columns = state.entities.brain_sensor_chunks();
    let cells = (i64::from(*xs.end()) - i64::from(*xs.start()) + 1)
        * (i64::from(*zs.end()) - i64::from(*zs.start()) + 1);
    if cells > columns.len() as i64 {
        for &pos in columns.keys() {
            if xs.contains(&pos.x) && zs.contains(&pos.z) {
                state.entities.for_each_slot_in_chunk(pos, &mut visit);
            }
        }
    } else {
        for z in zs {
            for x in xs.clone() {
                state
                    .entities
                    .for_each_slot_in_chunk(crate::boundary::ChunkPos { x, z }, &mut visit);
            }
        }
    }
    best.map(|(_, memory)| memory)
}

pub(super) fn select(state: &mut TickState, targets: &mut FxHashMap<EntityId, ChaseTarget>) {
    if !state.hostile.wolf_orders.is_empty() {
        let mut orders = std::mem::take(&mut state.hostile.wolf_orders);
        orders.retain(|&id, pending| {
            state.entities.slot_of(id).is_some_and(|slot| {
                wolf(state.entities.body(slot).kind) && pending.choose(state, slot, targets)
            })
        });
        state.hostile.wolf_orders = orders;
    }
    let tick = state.world.game_tick();
    for actor in state.entities.mob_slots(*TYPE) {
        let id = state.entities.body(actor).id;
        if !tick.wrapping_add(id.0 as u64).is_multiple_of(10) || !active(state, actor) {
            continue;
        }
        let current = targets.get(&id).and_then(|m| m.wolf_goal);
        if current
            .is_some_and(|goal| goal <= Goal::Prey || state.entities.row(actor).entity_life.tamed)
        {
            continue;
        }
        if let Some(memory) = hunt(state, actor, current) {
            targets.insert(id, memory);
        }
    }
}

#[cfg(test)]
#[path = "wolves_tests.rs"]
mod tests;
