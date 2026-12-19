//! Vanilla 26.3 `minecraft:kinetic_weapon` contact damage (local javap:
//! `KineticWeapon.damageEntities`, `Player.stabAttack`,
//! `ProjectileUtil.getHitEntitiesAlong`). While the holder keeps Use active,
//! the server samples the swept attack range each tick, remembers each reached
//! target before checking its speed and duration conditions, and applies a
//! delayed, repeating contact hit when relative speed and use duration pass.

use mc_data::ItemStack;
use mc_domain::{ConnectionId, EntityId, Hand};
use mc_physics::mth;
use mc_survival::DamageKind;

use crate::boundary::ChangeSet;
use crate::entities::{EntityKind, EntitySlot};
use crate::intent::{DamageSource, Footprint, Intent, IntentKind};
use crate::tick::{TickState, apply_player_effects, player_eye_height};

pub(crate) fn damage_entities(
    state: &mut TickState,
    connection: ConnectionId,
    entity: EntityId,
    hand: Hand,
    ticks_using: u32,
    changes: &mut ChangeSet,
    intents: &mut Vec<Intent>,
) {
    let Some(actor_slot) = state.entities.slot_of(entity) else {
        return;
    };
    let (held, kinetic, near, far, margin, weapon_wear, base_damage, known_movement) = {
        let Some(player) = state.players.get(&entity) else {
            return;
        };
        if player.spectator() || player.vitals.is_dead() {
            return;
        }
        let creative = player.creative();
        let slot = player.held_slot(hand);
        let held = player
            .inventory
            .slots
            .get(slot)
            .cloned()
            .unwrap_or(ItemStack::EMPTY);
        if held.is_empty() {
            return;
        }
        let rules = state.registry.item_rules();
        let Some(facts) = rules.facts.facts_for_stack(&held, rules.items) else {
            return;
        };
        let Some(kinetic) = facts.kinetic_weapon.clone() else {
            return;
        };
        let (near, far, margin) = match facts.attack_range {
            Some(range) if creative => (
                range.min_creative_reach,
                range.max_creative_reach,
                range.hitbox_margin,
            ),
            Some(range) => (range.min_reach, range.max_reach, range.hitbox_margin),
            None => (
                0.0,
                player
                    .effective_attribute("entity_interaction_range")
                    .unwrap_or(3.0) as f32,
                0.0,
            ),
        };
        (
            held,
            kinetic,
            near,
            far,
            margin,
            facts.weapon_damage_per_attack.unwrap_or(0),
            player.attribute_base("attack_damage").unwrap_or(1.0),
            player.known_movement,
        )
    };
    if ticks_using < kinetic.delay_ticks {
        return;
    }
    let ticks = ticks_using - kinetic.delay_ticks;
    let position = state.entities.pos(actor_slot);
    let [yaw, pitch, _] = state.entities.rot(actor_slot);
    let pose = state.entities.row(actor_slot).appearance.pose;
    let eye = [
        position[0],
        position[1] + player_eye_height(pose),
        position[2],
    ];
    let (pitch_radians, yaw_radians) = (
        f64::from(pitch.to_radians()),
        f64::from((-yaw).to_radians()),
    );
    let look = [
        f64::from(mth::sin(yaw_radians) * mth::cos(pitch_radians)),
        f64::from(-mth::sin(pitch_radians)),
        f64::from(mth::cos(yaw_radians) * mth::cos(pitch_radians)),
    ];
    let actor_motion = known_movement.map(|axis| axis * 20.0);
    let forward_speed =
        look[0] * actor_motion[0] + look[1] * actor_motion[1] + look[2] * actor_motion[2];
    let speed_scale = 1.0;
    let start = [0, 1, 2].map(|axis| eye[axis] + look[axis] * f64::from(near));
    let extension =
        (look[0] * known_movement[0] + look[1] * known_movement[1] + look[2] * known_movement[2])
            .max(0.0);
    let end = [0, 1, 2].map(|axis| eye[axis] + look[axis] * (f64::from(far) + extension));
    // A block hit anywhere in the full swept range returns an empty target
    // list; targets before the wall do not receive damage either.
    if !crate::hostile::sight_clear(state, start, end) {
        return;
    }
    let delta = [end[0] - start[0], end[1] - start[1], end[2] - start[2]];
    let grow = f64::from(margin);
    let vehicle = crate::mounts::vehicle(state, entity);
    let mut slots = Vec::new();
    crate::projectiles::flight::swept_slots(state, start, end, grow, &mut slots);
    let mut along = Vec::new();
    for slot in slots {
        let body = state.entities.body(slot);
        if !body.alive
            || slot == actor_slot
            || Some(slot) == vehicle
            || !matches!(
                body.kind,
                EntityKind::Player { .. } | EntityKind::Mob { .. }
            )
            || state.entities.row(slot).projectile.is_some()
            || state
                .players
                .get(&body.id)
                .is_some_and(|player| player.spectator())
        {
            continue;
        }
        let at = state.entities.pos(slot);
        let Some(t) = crate::projectiles::flight::segment_enters(
            start,
            delta,
            [
                at[0] - body.half_width - grow,
                at[1] - grow,
                at[2] - body.half_width - grow,
            ],
            [
                at[0] + body.half_width + grow,
                at[1] + body.height + grow,
                at[2] + body.half_width + grow,
            ],
        ) else {
            continue;
        };
        let point = [0, 1, 2].map(|axis| start[axis] + delta[axis] * t);
        if crate::hostile::sight_clear(state, start, point) {
            along.push(body.id);
        }
    }
    let mut enchantment_seed = state
        .players
        .get(&entity)
        .map_or(0, |player| player.enchantment_seed);
    let fire_ticks = mc_survival::combat::fire_aspect_ticks(&held);
    let mut hits: Vec<(EntityId, f32, u32, bool)> = Vec::new();
    for target in along {
        if !crate::plugin_player::allows_damage(state, entity, target)
            || crate::armor_stand::attack(state, entity, target, changes)
            || crate::item_frame::attack(state, entity, target, changes)
            || crate::painting::attack(state, entity, target, changes)
        {
            continue;
        }
        if state.players.get(&entity).is_some_and(|player| {
            player.was_recently_stabbed(target, kinetic.contact_cooldown_ticks, state.tick)
        }) {
            continue;
        }
        let Some(target_slot) = state.entities.slot_of(target) else {
            continue;
        };
        if let Some(player) = state.players.get_mut(&entity) {
            player.remember_stabbed_entity(target, state.tick);
        }
        let target_motion = target_motion(state, target, target_slot);
        let target_speed =
            look[0] * target_motion[0] + look[1] * target_motion[1] + look[2] * target_motion[2];
        let relative_speed = (forward_speed - target_speed).max(0.0);
        let dismount = kinetic.dismount_conditions.is_some_and(|condition| {
            condition.test(ticks, forward_speed, relative_speed, speed_scale)
        });
        let knockback = kinetic.knockback_conditions.is_some_and(|condition| {
            condition.test(ticks, forward_speed, relative_speed, speed_scale)
        });
        let damage = kinetic.damage_conditions.is_some_and(|condition| {
            condition.test(ticks, forward_speed, relative_speed, speed_scale)
        });
        if !dismount && !knockback && !damage {
            continue;
        }
        if dismount && crate::mounts::vehicle(state, target).is_some() {
            crate::mounts::dismount(state, target);
        }
        if !damage {
            continue;
        }
        let raw = base_damage as f32
            + (relative_speed * f64::from(kinetic.damage_multiplier)).floor() as f32;
        let amount = raw
            + crate::enchantments::sharpness_bonus(&held)
            + crate::enchantments::target_damage(state, target, &held);
        if !would_land_kinetic_hit(state, entity, target_slot, position, amount) {
            continue;
        }
        let bane_level = crate::enchantments::bane_level(state, target, &held);
        let bane_ticks = crate::enchantments::bane_ticks(bane_level, &mut enchantment_seed);
        hits.push((target, amount, bane_ticks, knockback));
    }
    if hits.is_empty() {
        return;
    }
    let total_wear = i32::try_from(hits.len())
        .unwrap_or(i32::MAX)
        .saturating_mul(i32::try_from(weapon_wear).unwrap_or(0));
    let wear = {
        let rules = state.registry.item_rules();
        state.players.get(&entity).map(|player| {
            player.plan_tool_wear_from_seed(&rules, hand, total_wear, enchantment_seed)
        })
    };
    let Some(wear) = wear else {
        return;
    };
    if crate::plugin_inventories::below_player_debit_floors(state, entity, &[], wear.broken_slot())
    {
        return;
    }
    let (_, effects) = state.commit_player_tool_wear(entity, wear);
    apply_player_effects(state, connection, entity, effects, changes);
    let knockback_enchantment = f64::from(mc_inventory::enchanting::level(
        &held,
        "minecraft:knockback",
    ));
    for (target, amount, bane_ticks, knockback) in hits {
        let bonus_knockback = if knockback {
            mc_survival::combat::HIT_KNOCKBACK + knockback_enchantment
        } else {
            0.0
        };
        let seq = state.next_seq(entity);
        intents.push(Intent {
            actor: entity,
            seq,
            kind: IntentKind::DamageEntity {
                target,
                amount,
                kind: DamageKind::Melee,
                source: Some(DamageSource::Melee {
                    attacker: entity,
                    position,
                    yaw,
                    bonus_knockback,
                    sweep: false,
                    fire_ticks,
                    bane_ticks,
                }),
            },
            footprint: Footprint {
                entity_reads: vec![entity],
                entity_writes: vec![target],
                ..Default::default()
            },
        });
    }
}

fn target_motion(state: &TickState, target: EntityId, slot: EntitySlot) -> [f64; 3] {
    if let Some(player) = state.players.get(&target) {
        return player.known_movement.map(|axis| axis * 20.0);
    }
    state.entities.vel(slot)
}

/// Conservative mirror of the merge damage admission checks that decide
/// whether `hurtOrSimulate` will return true (and therefore whether
/// `itemAttackInteraction` wears the weapon).
fn would_land_kinetic_hit(
    state: &TickState,
    attacker: EntityId,
    target_slot: EntitySlot,
    position: [f64; 3],
    amount: f32,
) -> bool {
    let body = state.entities.body(target_slot);
    if !body.alive {
        return false;
    }
    let row = state.entities.row(target_slot);
    if let Some(player) = state.players.get(&body.id)
        && (player.vitals.is_dead() || player.creative() || player.spectator())
    {
        return false;
    }
    if row.controls.invulnerable || state.tick < row.protected_until {
        return false;
    }
    if !crate::scoreboard::permits_player_damage(state, attacker, body.id)
        || crate::battle::live_players::same_side(state, attacker, body.id)
        || (attacker != body.id
            && state.players.contains_key(&attacker)
            && state.players.contains_key(&body.id)
            && !crate::command_rules::boolean(state, crate::command_rules::BoolRule::PVP))
    {
        return false;
    }
    if !state.entities.hit_is_fresh(target_slot, state.tick) && amount <= row.last_hurt {
        return false;
    }
    if let Some(player) = state.players.get(&body.id) {
        let rules = state.registry.item_rules();
        if player.raised_shield(&rules).is_some() && shield_faces(state, target_slot, position) {
            return false;
        }
    }
    true
}

fn shield_faces(state: &TickState, slot: EntitySlot, position: [f64; 3]) -> bool {
    let pos = state.entities.pos(slot);
    let direction = [position[0] - pos[0], position[2] - pos[2]];
    if direction[0] * direction[0] + direction[1] * direction[1] < 1.0e-12 {
        return false;
    }
    let yaw = f64::from(state.entities.rot(slot)[0]).to_radians();
    direction[0] * -f64::from(mth::sin(yaw)) + direction[1] * f64::from(mth::cos(yaw)) >= 0.0
}
