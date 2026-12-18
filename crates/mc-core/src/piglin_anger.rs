//! Java 26.3 PiglinAi/PiglinBruteAi and ZombifiedPiglin + NeutralMob.
//! A grudge is a UUID, not a live position or a player kill-credit timestamp.
//! Only a chase in hostile::targets can steer a mob or deliver an attack.
use super::{PIGLIN_TYPE, admiring, distance, is_piglin_type, type_id_of, wears_gold};
use crate::boundary::ChunkPos;
use crate::command_rules::{BoolRule, boolean};
use crate::entities::{ColdRow, EntityKind, EntitySlot, EntityStore};
use crate::hostile::{ChaseTarget, sees};
use crate::intent::DamageSource;
use crate::natural_spawn::Rng;
use crate::special_mobs::Retained;
use crate::tick::TickState;
use mc_domain::EntityId;
use serde::{Deserialize, Serialize};
use std::sync::LazyLock;
use uuid::Uuid;

static ZOMBIE: LazyLock<u32> =
    LazyLock::new(|| type_id_of("minecraft:zombified_piglin").expect("zombified piglin"));
static BRUTE: LazyLock<u32> =
    LazyLock::new(|| type_id_of("minecraft:piglin_brute").expect("piglin brute"));
static ZOGLIN: LazyLock<u32> = LazyLock::new(|| type_id_of("minecraft:zoglin").expect("zoglin"));

pub(crate) fn zombified(type_id: u32) -> bool {
    type_id == *ZOMBIE
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Memory {
    target: Option<Uuid>,
    until: u64,
    universal: bool,
    disabled_until: u64,
    avoid: Option<(Uuid, u64)>,
}

/// The two zombie target goals have different unseen timeouts. Neither the
/// countdown nor the one-shot HurtByTargetGoal announcement survives a reload.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ZombieGoal {
    pub(crate) hurt_by: bool,
    announce_hit: bool,
    alert_in: u8,
}

pub(super) fn memory(row: &ColdRow) -> Option<&Memory> {
    match row.special_mob.as_deref()? {
        Retained::PiglinAnger(m) | Retained::BruteAnger(m) | Retained::ZombifiedPiglin(m) => {
            Some(m)
        }
        Retained::Piglin(barter) => barter.memory.as_ref(),
        _ => None,
    }
}

fn store(state: &mut TickState, slot: EntitySlot, m: Memory) {
    let value = (m != Memory::default()).then_some(m);
    if memory(state.entities.row(slot)) == value.as_ref() {
        return;
    }
    let (body, row) = state.entities.parts_mut(slot);
    if let Some(Retained::Piglin(barter)) = row.special_mob.as_deref_mut() {
        barter.memory = value;
    } else if let Some(m) = value {
        row.set_special_mob(match body.kind {
            EntityKind::Mob { type_id } if zombified(type_id) => Retained::ZombifiedPiglin(m),
            EntityKind::Mob { type_id } if type_id == *BRUTE => Retained::BruteAnger(m),
            _ => Retained::PiglinAnger(m),
        });
    } else {
        row.special_mob = None;
    }
    state.appearance_changed.push(body.id);
}

pub(crate) fn can_hunt(row: &ColdRow) -> bool {
    crate::entity_life::adult(row)
        && !admiring(row)
        && memory(row).is_none_or(|m| m.avoid.is_none())
}

pub(super) fn admiring_disabled(state: &TickState, slot: EntitySlot) -> bool {
    memory(state.entities.row(slot)).is_some_and(|m| state.world.game_tick() < m.disabled_until)
}

fn rng(state: &TickState, slot: EntitySlot) -> Rng {
    Rng(state.world.seed() as u64
        ^ state.world.game_tick().rotate_left(23)
        ^ (state.entities.body(slot).id.0 as u64).wrapping_mul(0xBF58_476D_1CE4_E5B9))
}

fn neutral_deadline(state: &TickState, slot: EntitySlot) -> u64 {
    // TimeUtil.rangeOfSeconds(20, 39) samples the inclusive tick interval.
    state.world.game_tick() + 400 + rng(state, slot).below(381)
}

fn simulated(state: &TickState, slot: EntitySlot) -> bool {
    let body = state.entities.body(slot);
    let chunk = state.entities.chunk_of(slot);
    body.alive
        && !crate::battle::battle_row(body.faction)
        && state.world.is_active(chunk.x, chunk.z)
        && !state.entities.row(slot).controls.no_ai
}

fn visible(state: &TickState, actor: EntitySlot, target: EntitySlot) -> bool {
    sees(
        &state.world,
        &state.registry,
        &state.entities,
        actor,
        target,
    )
}

fn in_range(state: &TickState, actor: EntitySlot, target: EntitySlot) -> bool {
    distance(state.entities.pos(actor), state.entities.pos(target))
        <= f64::from(state.entities.row(actor).sight_range).powi(2)
}

fn allied(state: &TickState, actor: EntitySlot, target: EntitySlot) -> bool {
    if state.scoreboard.teams.is_empty() {
        return false;
    }
    let mut buf = Uuid::encode_buffer();
    let actor = state
        .entities
        .row(actor)
        .uuid
        .as_hyphenated()
        .encode_lower(&mut buf);
    let Some(team) = state.scoreboard.team_for(actor) else {
        return false;
    };
    let mut buf = Uuid::encode_buffer();
    let entry = match state.connections.name_of(state.entities.body(target).id) {
        Some(player) => player,
        None => state
            .entities
            .row(target)
            .uuid
            .as_hyphenated()
            .encode_lower(&mut buf),
    };
    team.members.contains(entry)
}

fn attackable(state: &TickState, actor: EntitySlot, target: EntitySlot) -> bool {
    let body = state.entities.body(target);
    if actor == target || !body.alive || allied(state, actor, target) {
        return false;
    }
    match body.kind {
        EntityKind::Player { .. } => {
            state.difficulty != mc_survival::Difficulty::Peaceful
                && state.players.get(&body.id).is_some_and(|p| {
                    !p.creative()
                        && !p.spectator()
                        && !p.vitals.is_dead()
                        && !state.session_locked(p.connection)
                })
        }
        EntityKind::Mob { type_id } => {
            mc_data::entity_types::entity_type_contract_26_1_2_by_protocol_id(type_id).is_some_and(
                |c| c.behavior.archetype == mc_data::entity_types::EntityArchetype::Living,
            ) && !crate::axolotl::playing_dead(state.entities.row(target))
        }
        _ => false,
    }
}

fn nearest_player(state: &TickState, actor: EntitySlot) -> Option<EntitySlot> {
    let pos = state.entities.pos(actor);
    state
        .entities
        .player_slots()
        .filter(|&p| {
            in_range(state, actor, p) && attackable(state, actor, p) && visible(state, actor, p)
        })
        .min_by(|&a, &b| {
            distance(pos, state.entities.pos(a)).total_cmp(&distance(pos, state.entities.pos(b)))
        })
}

/// Query current chunk membership. In particular, do not convert the zombie
/// goal's asymmetric, lower-corner unit cube into a sphere about the victim.
#[derive(Clone, Copy)]
struct Area {
    min: [f64; 3],
    max: [f64; 3],
}

impl Area {
    fn zombie(pos: [f64; 3], range: f64) -> Self {
        let [x, y, z] = pos;
        Self {
            min: [x - range, y - 10.0, z - range],
            max: [x + 1.0 + range, y + 11.0, z + 1.0 + range],
        }
    }

    fn around(entities: &EntityStore, slot: EntitySlot, range: f64) -> Self {
        let [x, y, z] = entities.pos(slot);
        let body = entities.body(slot);
        let w = body.half_width + range;
        Self {
            min: [x - w, y - range, z - w],
            max: [x + w, y + body.height + range, z + w],
        }
    }

    fn intersects(self, entities: &EntityStore, slot: EntitySlot) -> bool {
        let [x, y, z] = entities.pos(slot);
        let body = entities.body(slot);
        x + body.half_width > self.min[0]
            && x - body.half_width < self.max[0]
            && y + body.height > self.min[1]
            && y < self.max[1]
            && z + body.half_width > self.min[2]
            && z - body.half_width < self.max[2]
    }

    fn visit(self, entities: &EntityStore, mut f: impl FnMut(EntitySlot, u32)) {
        let w = entities.max_half_width();
        let chunk = |v: f64| (v.floor() as i32).div_euclid(16);
        for x in chunk(self.min[0] - w)..=chunk(self.max[0] + w) {
            for z in chunk(self.min[2] - w)..=chunk(self.max[2] + w) {
                // Piglins and zoglins are sensor bodies, never resident
                // villagers. Ignore stale memberships after a type change.
                let pos = ChunkPos { x, z };
                let Some(ids) = entities.brain_sensor_chunks().get(&pos) else {
                    continue;
                };
                for &id in ids {
                    if let Some(slot) = entities.slot_of(id)
                        && let EntityKind::Mob { type_id } = entities.body(slot).kind
                        && entities.chunk_of(slot) == pos
                        && self.intersects(entities, slot)
                    {
                        f(slot, type_id);
                    }
                }
            }
        }
    }
}

fn engage(state: &mut TickState, slot: EntitySlot, target: EntitySlot, zombie: Option<ZombieGoal>) {
    let id = state.entities.body(slot).id;
    let other = state.entities.body(target).id;
    let at = state.entities.pos(target);
    let mut chase = ChaseTarget::seen(
        (other, at),
        mc_target_grid::distance(state.entities.pos(slot), at),
    );
    chase.zombie = zombie;
    state.hostile.targets.insert(id, chase);
    if zombie.is_some() {
        crate::hostile::set_zombie_aggressive(state, slot, true);
    }
}

fn anger_living(state: &mut TickState, slot: EntitySlot, target: EntitySlot, universal: bool) {
    if !in_range(state, slot, target) || !attackable(state, slot, target) {
        return;
    }
    let row = state.entities.row(slot);
    let m = Memory {
        target: Some(state.entities.row(target).uuid),
        until: state.world.game_tick() + 600,
        universal,
        ..memory(row).copied().unwrap_or_default()
    };
    let fight = can_hunt(row);
    store(state, slot, m);
    if fight {
        engage(state, slot, target, None);
    }
}

fn broadcast_living(
    state: &mut TickState,
    source: EntitySlot,
    target: EntitySlot,
    universal: bool,
) {
    let range = f64::from(state.entities.row(source).sight_range);
    let mut recipients = Vec::new();
    Area::around(&state.entities, source, range).visit(&state.entities, |slot, ty| {
        if slot != source
            && (is_piglin_type(ty) || ty == *BRUTE)
            && simulated(state, slot)
            && crate::entity_life::adult(state.entities.row(slot))
        {
            recipients.push(slot);
        }
    });
    for slot in recipients {
        let target = if universal {
            let Some(nearest) = nearest_player(state, slot) else {
                continue;
            };
            nearest
        } else {
            let pos = state.entities.pos(slot);
            if let Some(old) = memory(state.entities.row(slot))
                .filter(|m| m.until > state.world.game_tick())
                .and_then(|m| state.entities.slot_of_uuid(m.target?))
                && (old == target
                    || distance(pos, state.entities.pos(old))
                        < distance(pos, state.entities.pos(target)))
            {
                continue;
            }
            target
        };
        anger_living(state, slot, target, universal);
    }
}

fn alert_delay(state: &TickState, slot: EntitySlot) -> u8 {
    80 + rng(state, slot).below(41) as u8
}

fn anger_zombie(state: &mut TickState, slot: EntitySlot, target: EntitySlot, hit: bool) {
    let universal = hit
        && matches!(state.entities.body(target).kind, EntityKind::Player { .. })
        && boolean(state, BoolRule::UNIVERSAL_ANGER);
    let m = Memory {
        target: (!universal).then(|| state.entities.row(target).uuid),
        until: neutral_deadline(state, slot),
        universal,
        ..Memory::default()
    };
    store(state, slot, m);
    engage(
        state,
        slot,
        target,
        Some(ZombieGoal {
            hurt_by: hit && !universal,
            announce_hit: hit,
            alert_in: alert_delay(state, slot),
        }),
    );
}

fn alert_zombies(state: &mut TickState, source: EntitySlot, target: EntitySlot, reset_all: bool) {
    let area = Area::zombie(
        state.entities.pos(source),
        f64::from(state.entities.row(source).sight_range),
    );
    let mut recipients = Vec::new();
    area.visit(&state.entities, |slot, ty| {
        if zombified(ty)
            && slot != source
            && simulated(state, slot)
            && (reset_all
                || (!state
                    .hostile
                    .targets
                    .contains_key(&state.entities.body(slot).id)
                    && attackable(state, slot, target)))
        {
            recipients.push(slot);
        }
    });
    for slot in recipients {
        if reset_all {
            reset_universal(state, slot);
        } else {
            anger_zombie(state, slot, target, false);
        }
    }
}

fn reset_universal(state: &mut TickState, slot: EntitySlot) {
    state.hostile.targets.remove(&state.entities.body(slot).id);
    store(
        state,
        slot,
        Memory {
            universal: true,
            until: neutral_deadline(state, slot),
            ..Memory::default()
        },
    );
    if let Some(player) = nearest_player(state, slot) {
        anger_zombie(state, slot, player, false);
    }
}

pub(crate) fn hurt(state: &mut TickState, victim: EntitySlot, attacker: EntitySlot) {
    let body = state.entities.body(victim);
    let EntityKind::Mob { type_id } = body.kind else {
        return;
    };
    if state.entities.row(victim).controls.no_ai {
        return;
    }
    if zombified(type_id) {
        if attackable(state, victim, attacker) {
            anger_zombie(state, victim, attacker, true);
        }
        return;
    }
    let id = body.id;
    let ordinary = is_piglin_type(type_id);
    let other = state.entities.body(attacker).kind;
    if matches!(other, EntityKind::Mob { type_id: ty } if is_piglin_type(ty) || (!ordinary && ty == *BRUTE))
    {
        return;
    }
    let player = matches!(other, EntityKind::Player { .. });
    let baby = ordinary && !crate::entity_life::adult(state.entities.row(victim));
    if ordinary {
        if let Some(&Retained::Piglin(barter)) = state.entities.row(victim).special_mob.as_deref() {
            // wasHurtBy calls stopHoldingOffHandItem(false): no refund or payout.
            super::stop_admiring(state, victim, barter);
        }
        let mut m = memory(state.entities.row(victim))
            .copied()
            .unwrap_or_default();
        if player {
            m.disabled_until = state.world.game_tick() + 400;
        }
        let avoiding = m.avoid.is_some();
        if baby {
            m.avoid = Some((
                state.entities.row(attacker).uuid,
                state.world.game_tick() + 100,
            ));
        } else if let Some((uuid, _)) = m.avoid
            && state.entities.slot_of_uuid(uuid).is_none_or(|avoided| {
                !matches!((state.entities.body(avoided).kind, other),
                    (EntityKind::Mob { type_id: a }, EntityKind::Mob { type_id: b }) if a == b)
            })
        {
            m.avoid = None;
        }
        store(state, victim, m);
        if avoiding && !baby {
            return;
        }
    }
    if !attackable(state, victim, attacker) || !in_range(state, victim, attacker) {
        return;
    }
    let universal = !baby && player && boolean(state, BoolRule::UNIVERSAL_ANGER);
    if !baby {
        let pos = state.entities.pos(victim);
        if let Some(old) = state
            .hostile
            .targets
            .get(&id)
            .and_then(|m| state.entities.slot_of(m.id))
            && distance(pos, state.entities.pos(attacker))
                > distance(pos, state.entities.pos(old)) + 16.0
        {
            return;
        }
        let target = if universal {
            nearest_player(state, victim).unwrap_or(attacker)
        } else {
            attacker
        };
        anger_living(state, victim, target, universal);
    }
    broadcast_living(state, victim, attacker, universal);
}

pub(crate) fn opened(state: &mut TickState, player: EntityId) {
    guard(state, player, true);
}

pub(crate) fn broken(state: &mut TickState, player: EntityId, block: u32) {
    if super::piglin_present(state)
        && state
            .registry
            .blocks
            .by_id(mc_world::BlockStateId(block))
            .is_some_and(|b| {
                state.registry.tags.contains_raw_id(
                    mc_data::tags::BLOCK_REGISTRY,
                    "minecraft:guarded_by_piglins",
                    b.block.raw_id,
                )
            })
    {
        guard(state, player, false);
    }
}

pub(crate) fn vehicle_destroyed(state: &mut TickState, slot: EntitySlot, source: DamageSource) {
    let direct = match source {
        DamageSource::Melee { attacker, .. }
        | DamageSource::Sweep { attacker, .. }
        | DamageSource::Mace { attacker, .. } => attacker,
        DamageSource::Command {
            direct: Some((id, _)),
            ..
        }
        | DamageSource::Explosion {
            source: Some(id), ..
        } => id,
        _ => return,
    };
    if state.players.contains_key(&direct)
        && super::piglin_present(state)
        && let Some(name) = crate::vehicles::name(state, slot)
        && name != crate::vehicles::carriage::WAGON
        && crate::vehicles::container_size(name) > 0
        && boolean(state, BoolRule::ENTITY_DROPS)
    {
        opened(state, direct);
    }
}

fn guard(state: &mut TickState, player: EntityId, require_sight: bool) {
    if !super::piglin_present(state) || !state.players.contains_key(&player) {
        return;
    }
    let Some(target) = state.entities.slot_of(player) else {
        return;
    };
    let universal = boolean(state, BoolRule::UNIVERSAL_ANGER);
    let mut witnesses = Vec::new();
    Area::around(&state.entities, target, 16.0).visit(&state.entities, |slot, ty| {
        if !is_piglin_type(ty) || !simulated(state, slot) {
            return;
        }
        let row = state.entities.row(slot);
        if can_hunt(row)
            && !state
                .hostile
                .targets
                .contains_key(&state.entities.body(slot).id)
            && (!require_sight || (in_range(state, slot, target) && visible(state, slot, target)))
        {
            witnesses.push(slot);
        }
    });
    for slot in witnesses {
        let victim = if universal {
            nearest_player(state, slot).unwrap_or(target)
        } else {
            target
        };
        anger_living(state, slot, victim, universal);
    }
}

pub(crate) fn angry_at(state: &TickState, slot: EntitySlot, target: EntityId) -> bool {
    let Some(other) = state.entities.slot_of(target) else {
        return false;
    };
    memory(state.entities.row(slot)).is_some_and(|m| {
        m.until > state.world.game_tick()
            && (m.target == Some(state.entities.row(other).uuid)
                || (m.universal
                    && state.players.contains_key(&target)
                    && (m.target.is_some() || boolean(state, BoolRule::UNIVERSAL_ANGER))))
    })
}

pub(crate) fn keep(state: &TickState, slot: EntitySlot, target: EntitySlot, species: &str) -> bool {
    let id = state.entities.body(target).id;
    match species {
        "minecraft:zombified_piglin" => {
            angry_at(state, slot, id) && attackable(state, slot, target)
        }
        "minecraft:piglin" => {
            can_hunt(state.entities.row(slot))
                && attackable(state, slot, target)
                && (angry_at(state, slot, id)
                    || (state.players.contains_key(&id) && !wears_gold(state, id)))
        }
        "minecraft:piglin_brute" => {
            attackable(state, slot, target)
                && (state.players.contains_key(&id) || angry_at(state, slot, id))
        }
        _ => true,
    }
}

pub(crate) fn lost_target(state: &mut TickState, slot: EntitySlot) {
    let Some(&Retained::ZombifiedPiglin(mut m)) = state.entities.row(slot).special_mob.as_deref()
    else {
        return;
    };
    // NeutralMob refreshes while a target is held. Sample at the transition
    // instead of journaling a different random deadline on every chase tick.
    m.until = neutral_deadline(state, slot);
    store(state, slot, m);
}

pub(crate) fn player_died(state: &mut TickState, player: EntitySlot) {
    if !boolean(state, BoolRule::FORGIVE_DEAD_PLAYERS) {
        return;
    }
    let uuid = state.entities.row(player).uuid;
    let area = Area::zombie(state.entities.pos(player).map(f64::floor), 32.0);
    let affected: Vec<_> = [*ZOMBIE, *BRUTE]
        .into_iter()
        .chain(PIGLIN_TYPE.iter().copied())
        .flat_map(|ty| state.entities.mob_slots(ty))
        .filter(|&slot| {
            memory(state.entities.row(slot)).is_some_and(|m| m.target == Some(uuid))
                && (!matches!(
                    state.entities.row(slot).special_mob.as_deref(),
                    Some(Retained::ZombifiedPiglin(_))
                ) || area.intersects(&state.entities, slot))
        })
        .collect();
    for slot in affected {
        state.hostile.targets.remove(&state.entities.body(slot).id);
        let mut m = *memory(state.entities.row(slot)).unwrap();
        m.target = None;
        m.until = 0;
        m.universal = false;
        store(state, slot, m);
    }
}

fn sense_zombie(state: &mut TickState, slot: EntitySlot, mut m: Memory) {
    let id = state.entities.body(slot).id;
    let now = state.world.game_tick();
    let known = m
        .target
        .and_then(|uuid| state.entities.slot_of_uuid_any(uuid));
    let target = known.filter(|&slot| state.entities.body(slot).alive);
    if state.difficulty == mc_survival::Difficulty::Peaceful
        || known.is_some_and(|t| {
            let body = state.entities.body(t);
            (matches!(body.kind, EntityKind::Mob { .. }) && !body.alive)
                || state
                    .players
                    .get(&body.id)
                    .is_some_and(|p| p.creative() || p.spectator())
        })
    {
        store(state, slot, Memory::default());
        return;
    }
    if let Some(chase) = state.hostile.targets.get(&id).copied()
        && let Some(mut goal) = chase.zombie
        && let Some(other) = state.entities.slot_of(chase.id)
        && attackable(state, slot, other)
    {
        if goal.announce_hit && m.universal {
            alert_zombies(state, slot, other, true);
            reset_universal(state, slot);
            return;
        }
        // Keep any checkpoint in the same [400,780] interval while chasing.
        // The exact post-chase sample is taken in lost_target.
        if m.until < now + 400 {
            m.until = neutral_deadline(state, slot);
            store(state, slot, m);
        }
        // HurtByTargetGoal runs only on a surviving mob. Its initial call
        // needs no sight. Later, every alerted zombie can relay, but only
        // when it can actually see its own target at the alert deadline.
        if goal.announce_hit {
            goal.announce_hit = false;
            alert_zombies(state, slot, other, false);
        } else if goal.alert_in == 0 {
            if in_range(state, slot, other) && visible(state, slot, other) {
                alert_zombies(state, slot, other, false);
            }
            goal.alert_in = alert_delay(state, slot);
        } else {
            goal.alert_in -= 1;
        }
        state.hostile.targets.get_mut(&id).unwrap().zombie = Some(goal);
        return;
    }
    if now >= m.until {
        store(state, slot, Memory::default());
        return;
    }
    if let Some(target) = target {
        if matches!(state.entities.body(target).kind, EntityKind::Player { .. })
            && in_range(state, slot, target)
            && attackable(state, slot, target)
            && visible(state, slot, target)
        {
            anger_zombie(state, slot, target, false);
        }
    } else if m.universal
        && boolean(state, BoolRule::UNIVERSAL_ANGER)
        && let Some(player) = nearest_player(state, slot)
    {
        anger_zombie(state, slot, player, false);
    }
}

fn sense_avoid(state: &TickState, slot: EntitySlot, m: &mut Memory) {
    let now = state.world.game_tick();
    if let Some((uuid, until)) = m.avoid {
        if until <= now || state.entities.slot_of_uuid(uuid).is_none() {
            m.avoid = None;
        } else if !crate::entity_life::adult(state.entities.row(slot)) {
            return;
        }
    }
    let pos = state.entities.pos(slot);
    let mut closest = None;
    let mut limit = if m.avoid.is_some() {
        f64::from(state.entities.row(slot).sight_range)
    } else {
        6.0
    };
    let area = Area::around(&state.entities, slot, limit);
    limit *= limit;
    area.visit(&state.entities, |other, ty| {
        if zombified(ty) || ty == *ZOGLIN {
            let d = distance(pos, state.entities.pos(other));
            if d < limit && visible(state, slot, other) {
                closest = Some(state.entities.row(other).uuid);
                limit = d;
            }
        }
    });
    if m.avoid.map(|(id, _)| id) != closest {
        m.avoid = closest
            .filter(|_| limit < 36.0)
            .map(|id| (id, now + 100 + rng(state, slot).below(41)));
    }
}

pub(crate) fn avoid(entities: &EntityStore, slot: EntitySlot) -> Option<[f64; 3]> {
    let (uuid, _) = memory(entities.row(slot))?.avoid?;
    let threat = entities.pos(entities.slot_of_uuid(uuid)?);
    (distance(entities.pos(slot), threat) < 144.0).then_some(threat)
}

fn sense_living(state: &mut TickState, slot: EntitySlot, ordinary: bool) {
    let row = state.entities.row(slot);
    if admiring(row) {
        return;
    }
    let mut m = memory(row).copied().unwrap_or_default();
    let now = state.world.game_tick();
    if m.until <= now {
        m.until = 0;
        m.target = None;
        m.universal = false;
    }
    if m.disabled_until <= now {
        m.disabled_until = 0;
    }
    if ordinary {
        sense_avoid(state, slot, &mut m);
    }
    store(state, slot, m);
    if m.avoid.is_some() || m.until == 0 {
        return;
    }
    let mut target = m
        .target
        .and_then(|uuid| state.entities.slot_of_uuid(uuid))
        .filter(|&t| attackable(state, slot, t) && in_range(state, slot, t));
    if target.is_none() && m.universal {
        target = nearest_player(state, slot);
    }
    // PiglinAi tests ANGRY_AT with isEntityAttackableIgnoringLineOfSight.
    // The common refresh still marks covered victims unseen before melee.
    if let Some(target) = target
        && state
            .hostile
            .targets
            .get(&state.entities.body(slot).id)
            .is_none_or(|t| t.id != state.entities.body(target).id)
    {
        engage(state, slot, target, None);
    }
}

pub(crate) fn sense(state: &mut TickState) {
    let danger = state.entities.mob_slots(*ZOMBIE).next().is_some()
        || state.entities.mob_slots(*ZOGLIN).next().is_some();
    let slots: Vec<_> = [*ZOMBIE, *BRUTE]
        .into_iter()
        .chain(PIGLIN_TYPE.iter().copied())
        .flat_map(|ty| state.entities.mob_slots(ty))
        .filter(|&slot| {
            let body = state.entities.body(slot);
            ((danger
                && matches!(body.kind, EntityKind::Mob { type_id } if is_piglin_type(type_id)))
                || state.entities.row(slot).special_mob.is_some())
                && simulated(state, slot)
        })
        .collect();
    for slot in slots {
        if let Some(&Retained::ZombifiedPiglin(m)) = state.entities.row(slot).special_mob.as_deref()
        {
            sense_zombie(state, slot, m);
        } else {
            sense_living(state, slot, super::is_piglin(state.entities.body(slot)));
        }
    }
}
