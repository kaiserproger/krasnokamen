use super::entity_phase::sounds;
use super::{DamagePiece, TickState, spawn_item_entity};
use crate::boundary::{EntityEvent, PlayerChange};
use crate::entities::{EntityKind, EntitySlot};
use mc_data::statistics::{CustomStat, StatType};
use mc_domain::EntityId;
use mc_physics::mth;
use rustc_hash::{FxHashMap as HashMap, FxHashSet as HashSet};

#[path = "totem.rs"]
mod totem;
type AdmittedDamage = (DamagePiece, (f32, f32));

/// Accepted native damage work from the source tick, excluding command pieces.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DamageObservation {
    AcceptedVictim,
    AcceptedReactive,
}

pub(super) type DamageObserver<'a> = &'a mut dyn FnMut(&TickState, EntitySlot, DamageObservation);

impl TickState {
    pub(crate) fn commit_damage(
        &mut self,
        mut observer: Option<DamageObserver<'_>>,
        mut pending_health: Option<&mut HashSet<EntityId>>,
    ) -> (Vec<EntityId>, Vec<EntityEvent>, Vec<EntityId>) {
        let mut deaths = Vec::new();
        let mut events = Vec::new();
        let mut spawned = Vec::new();
        // Damage per slot, applied piece by piece (two attackers both
        // apply); players reduce each piece by its own kind (armor,
        // feather falling, none for void).
        // Keep each admitted source's original amount before land_hit mutates
        // it. Advancement dealt/taken evidence must not merge other hits.
        // Kept until the final observer pass, including already-applied player hits.
        let mut damage_by_slot: HashMap<EntitySlot, Vec<AdmittedDamage>> = HashMap::default();
        for (slot, piece) in std::mem::take(&mut self.merge_damage) {
            damage_by_slot
                .entry(slot)
                .or_default()
                .push((piece, (piece.amount, 0.0)));
        }
        let mut damaged: Vec<_> = damage_by_slot.into_iter().collect();
        damaged.sort_by_key(|(slot, _)| *slot);
        // Resolve ordinary hits first: sweep damage and visuals exist only
        // when their primary hit lands, regardless of dense target-slot order.
        // A player can rescue itself and change effects on any admitted hit.
        // Apply each player hit before admitting the next one, while
        // retaining admitted pieces for the single final victim observation.
        let mut successful_sweeps = HashSet::default();
        let mut projectile_followups = Vec::new();
        for (slot, pieces) in &mut damaged {
            if (slot.0 as usize) >= self.entities.len() {
                for (piece, (raw, _)) in pieces.iter() {
                    crate::command_damage::report(self, None, piece, *raw, false);
                }
                pieces.clear();
                continue;
            }
            let is_player = matches!(self.entities.body(*slot).kind, EntityKind::Player { .. });
            pieces.retain_mut(|admitted| {
                let (piece, (raw, _)) = &mut *admitted;
                if matches!(
                    piece.source,
                    Some(crate::intent::DamageSource::Sweep { .. })
                ) {
                    return true;
                }
                if crate::plugin_player::shields_damage(self, *slot, piece.source) {
                    crate::command_damage::report(self, None, piece, *raw, false);
                    return false;
                }
                let accepted = self.commit_damage_piece(*slot, piece, &mut events, &mut spawned);
                let target = self.entities.body(*slot).id;
                crate::command_damage::report(self, Some(target), piece, *raw, accepted);
                if !accepted {
                    return false;
                }
                if *raw == 0.0 {
                    return true;
                }
                if let Some(source) = piece.source {
                    let target = self.entities.body(*slot).id;
                    projectile_followups.extend(crate::projectiles::payloads::accepted_hit(
                        self,
                        target,
                        source,
                        &mut piece.amount,
                    ));
                }
                if let Some(crate::intent::DamageSource::Melee {
                    attacker,
                    position,
                    yaw,
                    sweep: true,
                    ..
                }) = piece.source
                {
                    successful_sweeps.insert((attacker, self.entities.body(*slot).id));
                    let height = self
                        .entities
                        .slot_of(attacker)
                        .map_or(1.8, |actor| self.entities.body(actor).height);
                    let angle = f64::from(yaw).to_radians();
                    events.push(EntityEvent::SweepAttack {
                        entity: attacker,
                        position: [
                            position[0] - f64::from(mth::sin(angle)),
                            position[1] + height * 0.5,
                            position[2] + f64::from(mth::cos(angle)),
                        ],
                        yaw,
                    });
                }
                if is_player && piece.amount > 0.0 {
                    self.apply_player_damage(
                        *slot,
                        admitted,
                        &mut deaths,
                        &mut events,
                        &mut spawned,
                        pending_health.as_deref_mut(),
                    );
                }
                true
            });
            for mut followup in projectile_followups.drain(..) {
                let raw = followup.amount;
                if self.commit_damage_piece(*slot, &mut followup, &mut events, &mut spawned) {
                    let mut admitted = (followup, (raw, 0.0));
                    if is_player && admitted.0.amount > 0.0 {
                        self.apply_player_damage(
                            *slot,
                            &mut admitted,
                            &mut deaths,
                            &mut events,
                            &mut spawned,
                            pending_health.as_deref_mut(),
                        );
                    }
                    pieces.push(admitted);
                }
            }
        }
        for (slot, pieces) in &mut damaged {
            if (slot.0 as usize) >= self.entities.len() {
                continue;
            }
            let is_player = matches!(self.entities.body(*slot).kind, EntityKind::Player { .. });
            pieces.retain_mut(|admitted| {
                let piece = &mut admitted.0;
                if let Some(crate::intent::DamageSource::Sweep {
                    attacker, primary, ..
                }) = piece.source
                {
                    if crate::plugin_player::shields_damage(self, *slot, piece.source) {
                        crate::command_damage::report(self, None, piece, admitted.1.0, false);
                        return false;
                    }
                    let accepted = successful_sweeps.contains(&(attacker, primary))
                        && self.commit_damage_piece(*slot, piece, &mut events, &mut spawned);
                    if accepted && is_player && piece.amount > 0.0 {
                        self.apply_player_damage(
                            *slot,
                            admitted,
                            &mut deaths,
                            &mut events,
                            &mut spawned,
                            pending_health.as_deref_mut(),
                        );
                    }
                    accepted
                } else {
                    true
                }
            });
        }
        for (slot, mut piece) in std::mem::take(&mut self.merge_damage) {
            if crate::plugin_player::shields_damage(self, slot, piece.source) {
                crate::command_damage::report(self, None, &piece, piece.amount, false);
                continue;
            }
            let raw = piece.amount;
            let accepted = (slot.0 as usize) < self.entities.len()
                && self.commit_damage_piece(slot, &mut piece, &mut events, &mut spawned);
            let target =
                ((slot.0 as usize) < self.entities.len()).then(|| self.entities.body(slot).id);
            crate::command_damage::report(self, target, &piece, raw, accepted);
            if !accepted {
                continue;
            }
            if let Some(observe) = observer.as_deref_mut()
                && !matches!(
                    piece.source,
                    Some(crate::intent::DamageSource::Command { .. })
                )
            {
                observe(self, slot, DamageObservation::AcceptedReactive);
            }
            let mut admitted = (piece, (raw, 0.0));
            if matches!(self.entities.body(slot).kind, EntityKind::Player { .. })
                && admitted.0.amount > 0.0
            {
                self.apply_player_damage(
                    slot,
                    &mut admitted,
                    &mut deaths,
                    &mut events,
                    &mut spawned,
                    pending_health.as_deref_mut(),
                );
            }
            if let Some((_, pieces)) = damaged.iter_mut().find(|(target, _)| *target == slot) {
                pieces.push(admitted);
            } else {
                damaged.push((slot, vec![admitted]));
            }
        }
        for (slot, mut pieces) in damaged {
            if (slot.0 as usize) >= self.entities.len() {
                continue;
            }
            // An admitted 0-HP snowball plays the hurt sound, but cannot
            // participate in armor wear, HP accounting or kill attribution.
            let mut snowball_reacted = false;
            let mut total = 0.0;
            pieces.retain(|(piece, (raw, _))| {
                if *raw == 0.0 {
                    snowball_reacted = true;
                    false
                } else {
                    total += piece.amount;
                    true
                }
            });
            if snowball_reacted {
                events.extend(sounds::hurt(self, slot));
            }
            if total <= 0.0 {
                continue;
            }
            if let Some(observe) = observer.as_deref_mut()
                && pieces.iter().any(|(piece, _)| {
                    piece.amount > 0.0
                        && !matches!(
                            piece.source,
                            Some(crate::intent::DamageSource::Command { .. })
                        )
                })
            {
                observe(self, slot, DamageObservation::AcceptedVictim);
            }
            let id = self.entities.body(slot).id;
            let is_player = matches!(self.entities.body(slot).kind, EntityKind::Player { .. });
            if is_player {
                continue;
            } else {
                let statistics_killer = pieces
                    .iter()
                    .rev()
                    .find_map(|(piece, _)| crate::statistics::kill_credit(self, piece.source));
                let player_hit = pieces
                    .iter()
                    .filter_map(|(piece, _)| {
                        let attacker = match piece.source? {
                            crate::intent::DamageSource::Melee { attacker, .. }
                            | crate::intent::DamageSource::Mace { attacker, .. }
                            | crate::intent::DamageSource::Sweep { attacker, .. } => attacker,
                            crate::intent::DamageSource::Projectile { owner, .. } => owner,
                            crate::intent::DamageSource::Command { cause, .. } => cause?.0,
                            crate::intent::DamageSource::Explosion { .. } => return None,
                        };
                        self.players.contains_key(&attacker).then_some(attacker)
                    })
                    .next();
                let killer = pieces
                    .iter()
                    .rev()
                    .find_map(|(piece, _)| match piece.source {
                        Some(
                            crate::intent::DamageSource::Melee { attacker, .. }
                            | crate::intent::DamageSource::Mace { attacker, .. },
                        ) => Some(attacker),
                        _ => None,
                    });
                let advancement_source = pieces.last().and_then(|(piece, _)| piece.source);
                let cause = crate::entity_loot::death_cause(
                    self,
                    slot,
                    pieces.last().and_then(|(piece, _)| piece.source),
                    pieces
                        .last()
                        .map_or(mc_survival::DamageKind::Generic, |(piece, _)| piece.kind),
                );
                let armor_stand = crate::armor_stand::is_stand(self, slot);
                let rules = self.registry.item_rules();
                let victim_uuid = self.entities.row(slot).uuid;
                let mut combat_hits = Vec::new();
                let mut infection_attacker = None;
                let mut lethal_damage = None;
                let was_alive = self.entities.body(slot).alive;
                let resists_magic = match self.entities.body(slot).kind {
                    EntityKind::Mob { type_id } => self
                        .registry
                        .blueprint(type_id)
                        .is_some_and(|bp| bp.capabilities.resists_magic),
                    _ => false,
                };
                let row = self.entities.row_mut(slot);
                let previous_health = row.health;
                if let Some(attacker) = player_hit {
                    row.last_player_hit = Some((attacker, self.tick));
                }
                for (piece, amounts) in &mut pieces {
                    let reduced = if armor_stand || piece.custom_armor {
                        piece.amount
                    } else {
                        let reduced = crate::entity_loot::reduce_damage_with_breach(
                            &rules,
                            row,
                            piece.amount,
                            piece.kind,
                            crate::mace::breach(piece.source),
                        );
                        crate::entity_loot::wear_equipment(&rules, row, piece.amount, piece.kind);
                        reduced
                    };
                    if piece.custom_armor && !armor_stand {
                        let incoming = piece
                            .physical
                            .map_or(piece.amount, |impact| impact.damage_hp);
                        crate::entity_loot::wear_equipment_after_physical(
                            &rules, row, incoming, piece.kind,
                        );
                    }
                    let reduced = if resists_magic
                        && matches!(
                            piece.kind,
                            mc_survival::DamageKind::Magic
                                | mc_survival::DamageKind::Poison
                                | mc_survival::DamageKind::Thorns
                        ) {
                        reduced * 0.15
                    } else {
                        reduced
                    };
                    let before = row.health.max(0.0);
                    let absorption = row.active_effects.absorption;
                    let amount = row.active_effects.reduce_damage(piece.kind, reduced);
                    let absorbed = (absorption - row.active_effects.absorption).max(0.0);
                    let resisted =
                        if !matches!(
                            piece.kind,
                            mc_survival::DamageKind::Void
                                | mc_survival::DamageKind::GenericKill
                                | mc_survival::DamageKind::Starvation
                        ) && row.active_effects.has(crate::effects::EffectId::Resistance)
                        {
                            (reduced - amount - absorbed).max(0.0)
                        } else {
                            0.0
                        };
                    let before_hit = row.health.max(0.0);
                    row.health -= if piece.kind == mc_survival::DamageKind::Poison {
                        amount.min((row.health - 1.0).max(0.0))
                    } else {
                        amount
                    };
                    if before_hit > 0.0 && row.health <= 0.0 {
                        lethal_damage = Some((piece.kind, piece.source));
                        infection_attacker = match piece.source {
                            Some(
                                crate::intent::DamageSource::Melee { attacker, .. }
                                | crate::intent::DamageSource::Mace { attacker, .. },
                            ) => Some(attacker),
                            _ => None,
                        };
                    }
                    crate::statistics::damage_dealt(
                        &mut self.players,
                        piece.source,
                        (before - row.health.max(0.0)).max(0.0),
                        absorbed,
                        resisted,
                    );
                    amounts.1 = (before_hit - row.health.max(0.0)).max(0.0);
                    let damage = (before_hit.max(0.0) - row.health.max(0.0)).max(0.0);
                    if damage > 0.0
                        && let Some(attacker) = crate::plugin::damage_attacker(piece.source)
                    {
                        combat_hits.push((attacker, damage, before_hit > 0.0 && row.health <= 0.0));
                    }
                }
                let health = row.health;
                // Vanilla `LivingEntity.setHealth` clamps DATA_HEALTH_ID at 0,
                // so a corpse publishes 0, never the overkill remainder.
                let appearance = std::sync::Arc::make_mut(&mut row.appearance);
                appearance.health = health.max(0.0);
                self.appearance_changed.push(id);
                let killed = row.health <= 0.0 && was_alive;
                let villager = row
                    .villager
                    .as_ref()
                    .is_some_and(|v| v.conversion_time.is_none());
                if killed && villager {
                    let resident = self.entities.row(slot).villager.as_ref().unwrap();
                    let position = self.entities.pos(slot);
                    let simulated = self.world.is_active(
                        (position[0].floor() as i32).div_euclid(16),
                        (position[2].floor() as i32).div_euclid(16),
                    );
                    let attacker_type = lethal_damage
                        .and_then(|(_, source)| crate::plugin::damage_attacker(source))
                        .and_then(|attacker| self.entities.slot_of(attacker))
                        .and_then(|attacker| match self.entities.body(attacker).kind {
                            EntityKind::Mob { type_id } => self
                                .registry
                                .blueprint(type_id)
                                .map(|blueprint| blueprint.name.as_str()),
                            EntityKind::Player { .. } => Some("minecraft:player"),
                            _ => None,
                        });
                    tracing::warn!(
                        target: "krasnokamen::settlement",
                        tick = self.tick,
                        game_time = self.day_time,
                        entity = ?id,
                        uuid = %victim_uuid,
                        settlement = ?resident.settlement,
                        profession = ?resident.data.profession,
                        activity = ?resident.activity,
                        home = ?resident.home,
                        job_site = ?resident.job_site,
                        navigation_target = ?resident.navigation_target,
                        panic_until = resident.panic_until,
                        ?position,
                        simulated,
                        ?attacker_type,
                        damage = ?lethal_damage,
                        "resident received lethal damage"
                    );
                }
                for (attacker, damage, killed) in combat_hits {
                    crate::plugin_npcs::record_combat(self, attacker, victim_uuid, damage, killed);
                }
                crate::end_fight::damage_committed(self, slot, (previous_health - health).max(0.0));
                let last = pieces.len() - 1;
                for (index, (piece, amounts)) in pieces.into_iter().enumerate() {
                    crate::advancements::damage(
                        self,
                        id,
                        piece.source,
                        piece.kind,
                        amounts,
                        killed && index == last,
                        false,
                    );
                }
                if killed {
                    crate::statistics::kill(self, statistics_killer, id);
                    crate::raids::killed(self, id, player_hit);
                    if let Some((_, Some(source))) = lethal_damage {
                        crate::piglin::anger::vehicle_destroyed(self, slot, source);
                    }
                }
                if !killed {
                    crate::entity_loot::restore(self, slot);
                }
                if self.entities.row(slot).villager.is_some() {
                    crate::tick::merchant::close_for(self, id, &mut spawned);
                }
                if villager {
                    crate::villager::brain::harmed(self, id, player_hit, killed);
                }
                if killed && crate::villager::conversion::infect(self, slot, infection_attacker) {
                    continue;
                }
                if killed && crate::end_fight::handle_killing_blow(self, slot) {
                    continue;
                }
                let (body, row) = self.entities.parts_mut(slot);
                if row.health <= 0.0 && body.alive {
                    body.alive = false;
                    let kind = body.kind;
                    if villager
                        && let Some(settlement) = row.villager.as_ref().and_then(|v| v.settlement)
                    {
                        crate::settlements::migration::note_death(self, settlement);
                    }
                    deaths.push(id);
                    events.extend(sounds::death(self, slot));
                    events.push(EntityEvent::Death { entity: id });
                    let victim_uuid = self.entities.row(slot).uuid;
                    crate::plugin_npcs::record_death(self, victim_uuid);
                    if let Some(attacker) = killer {
                        crate::plugin::kill_event(self, attacker, slot);
                    }
                    crate::effects_trigger::death(self, id, &mut spawned);
                    crate::leash::detach(self, slot);
                    crate::mounts::death(self, slot);
                    crate::entity_loot::commit_death(self, slot, cause, &mut spawned);
                    let sculk_absorbed = crate::sculk::death(self, slot);
                    if sculk_absorbed.is_some_and(|xp| xp > 0)
                        && let Some(attacker) = advancement_source.and_then(|source| match source {
                            crate::intent::DamageSource::Melee { attacker, .. }
                            | crate::intent::DamageSource::Mace { attacker, .. }
                            | crate::intent::DamageSource::Sweep { attacker, .. } => Some(attacker),
                            crate::intent::DamageSource::Projectile { owner, .. } => Some(owner),
                            crate::intent::DamageSource::Explosion { kill_credit, .. } => {
                                kill_credit.map(|(id, _)| id)
                            }
                            crate::intent::DamageSource::Command { cause, .. } => {
                                cause.map(|(id, _)| id)
                            }
                        })
                    {
                        let evidence = crate::advancements::entity_snapshot(self, id);
                        crate::advancements::trigger(
                            self,
                            attacker,
                            "minecraft:kill_mob_near_sculk_catalyst",
                            serde_json::json!({"entity":evidence}),
                        );
                    }
                    let row = self.entities.row(slot);
                    if row
                        .last_player_hit
                        .is_some_and(|(_, tick)| self.tick.saturating_sub(tick) < 100)
                        && crate::command_rules::boolean(
                            self,
                            crate::command_rules::BoolRule::MOB_DROPS,
                        )
                        && sculk_absorbed.is_none()
                        && let EntityKind::Mob { type_id } = kind
                        && let Some(blueprint) = self.registry.blueprint(type_id)
                    {
                        let xp = crate::entity_loot::death_experience(
                            &blueprint.name,
                            row,
                            self.tick ^ id.0 as u64,
                        );
                        let pos = self.entities.pos(slot);
                        crate::experience_orbs::award(self, pos, xp, &mut spawned);
                    }
                } else if !snowball_reacted
                    && health > 0.0
                    && health < previous_health
                    && body.hurt_at() == Some(self.tick)
                {
                    events.extend(sounds::hurt(self, slot));
                }
            }
        }
        (deaths, events, spawned)
    }

    fn apply_player_damage(
        &mut self,
        slot: EntitySlot,
        admitted: &mut AdmittedDamage,
        deaths: &mut Vec<EntityId>,
        events: &mut Vec<EntityEvent>,
        spawned: &mut Vec<EntityId>,
        pending_health: Option<&mut HashSet<EntityId>>,
    ) {
        let id = self.entities.body(slot).id;
        let (piece, amounts) = admitted;
        let statistics_killer = crate::statistics::kill_credit(self, piece.source);
        let registry = std::sync::Arc::clone(&self.registry);
        let rules = registry.item_rules();
        let mut died = false;
        let mut health_changed = false;
        let mut armor_changed = false;
        let mut absorption_changed = false;
        let victim_uuid = self.entities.row(slot).uuid;
        let mut combat_hit = None;
        let DamagePiece {
            amount,
            kind,
            source,
            physical,
            custom_armor,
        } = *piece;
        let mut credit = None;
        let mut rescue = None;
        if let Some(player) = self.players.get_mut(&id) {
            let before = player.vitals.health;
            let absorption_before = player.active_effects.absorption;
            let reduced = if custom_armor {
                amount
            } else if let Some((armor, toughness)) = player
                .effective_attribute("armor")
                .zip(player.effective_attribute("armor_toughness"))
            {
                mc_survival::reduce_damage_with_player_attributes(
                    &rules,
                    &player.inventory.slots[36..40],
                    amount,
                    kind,
                    crate::mace::breach(source),
                    mc_data::armor::ArmorStats {
                        armor: armor.min(30.0) as f32,
                        toughness: toughness.min(20.0) as f32,
                    },
                )
            } else {
                mc_survival::reduce_damage_with_breach(
                    &rules,
                    &player.inventory.slots[36..40],
                    amount,
                    kind,
                    crate::mace::breach(source),
                )
            };
            let after_armor = reduced;
            let absorption = player.active_effects.absorption;
            let reduced = player.active_effects.reduce_damage(kind, reduced);
            let absorbed = (absorption - player.active_effects.absorption).max(0.0);
            let resisted = if !matches!(
                kind,
                mc_survival::DamageKind::Void
                    | mc_survival::DamageKind::GenericKill
                    | mc_survival::DamageKind::Starvation
            ) && player
                .active_effects
                .has(crate::effects::EffectId::Resistance)
            {
                (after_armor - reduced - absorbed).max(0.0)
            } else {
                0.0
            };
            let reduced = if kind == mc_survival::DamageKind::Poison {
                reduced.min((player.vitals.health - 1.0).max(0.0))
            } else {
                reduced
            };
            let wear_amount = if custom_armor {
                physical.map_or(amount, |impact| impact.damage_hp)
            } else {
                amount
            };
            let wear = mc_survival::armor_wear(wear_amount, kind);
            if wear > 0 && !player.creative() && !player.spectator() && !player.vitals.is_dead() {
                for (stack, armor_slot) in player.inventory.slots[36..40]
                    .iter_mut()
                    .zip(["feet", "legs", "chest", "head"])
                {
                    if stack.is_empty() {
                        continue;
                    }
                    let Some(max_damage) = rules
                        .facts
                        .facts_for_stack(stack, rules.items)
                        .filter(|facts| {
                            !custom_armor
                                || facts
                                    .physical_profile
                                    .as_ref()
                                    .is_none_or(|profile| profile.armor.is_none())
                        })
                        .filter(|facts| {
                            facts
                                .armor
                                .as_ref()
                                .is_some_and(|armor| armor.slot == armor_slot)
                        })
                        .and_then(|facts| facts.max_damage)
                    else {
                        continue;
                    };
                    let wear = crate::enchantments::durability_damage(
                        stack,
                        wear,
                        true,
                        &mut player.enchantment_seed,
                    );
                    if wear == 0 {
                        continue;
                    }
                    let damage = stack.damage.unwrap_or(0).saturating_add(wear);
                    if u32::try_from(damage).is_ok_and(|damage| damage >= max_damage) {
                        player
                            .statistics
                            .increment(StatType::Broken, stack.item_id, 1);
                        *stack = mc_data::ItemStack::EMPTY;
                    } else {
                        stack.damage = Some(damage);
                    }
                    armor_changed = true;
                }
            }
            let before_hit = player.vitals.health;
            let lethal = player.vitals.hurt(kind, reduced);
            let health_after_hit = player.vitals.health;
            player
                .statistics
                .increment_custom(CustomStat::DamageTaken, (reduced * 10.0).round() as i32);
            player
                .statistics
                .increment_custom(CustomStat::DamageAbsorbed, (absorbed * 10.0).round() as i32);
            player
                .statistics
                .increment_custom(CustomStat::DamageResisted, (resisted * 10.0).round() as i32);
            amounts.1 = (before_hit - player.vitals.health).max(0.0);
            credit = Some(((before - player.vitals.health).max(0.0), absorbed, resisted));
            if lethal {
                rescue = totem::rescue(player, &self.registry, kind);
                if rescue.is_none() {
                    died = true;
                }
            }
            health_changed |= lethal || player.vitals.health != before;
            absorption_changed |= player.active_effects.absorption != absorption_before;
            let damage = (before_hit.max(0.0) - health_after_hit.max(0.0)).max(0.0);
            if damage > 0.0
                && let Some(attacker) = crate::plugin::damage_attacker(source)
            {
                combat_hit = Some((
                    attacker,
                    damage,
                    before_hit > 0.0 && rescue.is_none() && player.vitals.is_dead(),
                ));
            }
        }
        if let Some(mut rescue) = rescue {
            let evidence = crate::advancements::item_snapshot(self, &rescue.used);
            crate::advancements::trigger(
                self,
                id,
                "minecraft:used_totem",
                serde_json::json!({"item": evidence}),
            );
            crate::vibration::emit(
                self,
                self.entities.pos(slot),
                crate::vibration::GameEvent::ItemInteractFinish,
                Some(id),
            );
            totem::apply(self, id, &mut rescue);
            events.push(EntityEvent::Status {
                entity: id,
                event: 35,
            });
            crate::effects::sync_appearance(self, id);
        }
        if let Some((dealt, absorbed, resisted)) = credit {
            crate::statistics::damage_dealt(&mut self.players, source, dealt, absorbed, resisted);
        }
        if let Some((attacker, damage, killed)) = combat_hit {
            crate::plugin_npcs::record_combat(self, attacker, victim_uuid, damage, killed);
        }
        let health = self
            .players
            .get(&id)
            .map(|player| player.vitals.health)
            .unwrap_or(0.0);
        self.entities.row_mut(slot).health = health;
        let last_damage_source = piece.source;
        crate::advancements::damage(self, id, piece.source, piece.kind, *amounts, died, false);
        if absorption_changed && let Some(player) = self.players.get(&id) {
            let connection = player.connection;
            let amount = player.active_effects.absorption;
            self.push_player(connection, PlayerChange::Absorption { amount });
            crate::effects::sync_appearance(self, id);
        }
        if health_changed {
            let appearance = std::sync::Arc::make_mut(&mut self.entities.row_mut(slot).appearance);
            appearance.health = health;
            self.appearance_changed.push(id);
        }
        if died && self.entities.body(slot).alive {
            // A same-batch respawn can reuse the entity ID.
            if let Some(changed) = &mut self.command_health {
                changed.remove(&id);
            }
            self.entities.body_mut(slot).alive = false;
            crate::statistics::kill(self, statistics_killer, id);
            deaths.push(id);
            crate::plugin_inventories::invalidate_player(self, id);
            crate::plugin::player_died(self, id);
            crate::piglin::anger::player_died(self, slot);
            events.push(EntityEvent::Death { entity: id });
            crate::effects_trigger::death(self, id, spawned);
            crate::scoreboard::automatic(self, &[id], &[]);
            let keep_inventory =
                crate::command_rules::boolean(self, crate::command_rules::BoolRule::KEEP_INVENTORY);
            // A deployed `death_graves` package takes custody of the drops
            // this death would have scattered. `keepInventory` wins, as in
            // vanilla: a retained inventory never reaches a grave. A death
            // with no live connection keeps the vanilla drop too, because
            // nobody could be told where the grave is.
            let grave_owner = if keep_inventory || self.connections.entity_connection(id).is_none()
            {
                None
            } else {
                self.plugin_runtime
                    .as_ref()
                    .and_then(|runtime| runtime.death_graves.clone())
            };
            let keep_experience = grave_owner.is_some();
            let death_xp = if keep_inventory || keep_experience {
                0
            } else {
                self.players
                    .get(&id)
                    .map_or(0, |player| player.vitals.experience.death_drop())
            };
            let rules = self.registry.item_rules();
            let effects = self
                .players
                .get_mut(&id)
                .map(|player| player.die(&rules, keep_inventory, keep_experience))
                .unwrap_or_default();
            crate::projectiles::weapons::cancel_on_death(self, id);
            crate::physical_defense::set_item_use(self, slot, mc_domain::Hand::Main, false);
            // Death closes the menu without waiting for a client close packet.
            self.open_containers.remove(&id);
            let pos = self.entities.pos(slot);
            crate::experience_orbs::award(self, pos, death_xp, spawned);
            let mut dropped = effects.dropped;
            let grave = grave_owner
                .and_then(|owner| crate::plugin_graves::bury(self, &owner, pos, &mut dropped));
            if let Some(connection) = self.connections.entity_connection(id) {
                for change in effects.changes {
                    self.push_player(connection, change);
                }
                for stack in dropped {
                    let drop = spawn_item_entity(self, pos, stack);
                    spawned.push(drop);
                }
                // Death-screen order (commit drain = same tick as
                // the drops): Health(0) then Died. Appearance was
                // updated with the committed health above.
                if let Some(player) = self.players.get(&id) {
                    self.push_player(connection, player.health_change());
                }
                let show = crate::command_rules::boolean(
                    self,
                    crate::command_rules::BoolRule::SHOW_DEATH_MESSAGES,
                );
                let message = if show {
                    super::death_message::component(self, id, piece.kind, last_damage_source)
                } else {
                    mc_nbt::Tag::String(String::new())
                };
                self.push_player(
                    connection,
                    PlayerChange::Died {
                        message: message.clone(),
                    },
                );
                if show {
                    super::death_message::broadcast(self, id, message);
                }
            } else {
                // Offline/dead-connection victim: drops still spawn
                // (journaled below); nobody to sync to.
                for stack in dropped {
                    let drop = spawn_item_entity(self, pos, stack);
                    spawned.push(drop);
                }
            }
            if let Some(grave) = grave {
                crate::plugin::player_grave_created(self, id, &grave);
            }
        } else if health_changed {
            self.publish_damage_health(id, source.as_ref(), pending_health);
        }
        if armor_changed
            && !died
            && let Some(connection) = self.connections.entity_connection(id)
            && let Some(player) = self.players.get(&id)
        {
            self.push_player(connection, player.inventory_contents());
        }
    }

    /// Shared hit admission, shield response, hurt window and motion pipeline.
    fn commit_damage_piece(
        &mut self,
        slot: EntitySlot,
        piece: &mut DamagePiece,
        events: &mut Vec<EntityEvent>,
        spawned: &mut Vec<EntityId>,
    ) -> bool {
        if matches!(self.entities.body(slot).kind, EntityKind::Mob { type_id } if type_id == *crate::vehicles::carriage::TYPE_ID)
            && !crate::vehicles::carriage::can_break(self, slot, piece.source)
        {
            return false;
        }
        // Vanilla `hurtServer` refuses a body that is already dead or dying.
        if !self.entities.body(slot).alive {
            return false;
        }
        let victim = self.entities.body(slot).id;
        if self
            .players
            .get(&victim)
            .is_some_and(|player| player.vitals.is_dead())
        {
            return false;
        }
        if !piece.kind.bypasses_invulnerability()
            && self
                .players
                .get(&victim)
                .is_some_and(|player| player.creative() || player.spectator())
        {
            return false;
        }
        // Recheck current geometry at merge, not just the earlier target search.
        if let Some(crate::intent::DamageSource::Melee { attacker, .. }) = piece.source
            && !self.players.contains_key(&attacker)
            && let Some(actor) = self.entities.slot_of(attacker)
        {
            // A sit order or a new alliance can commit after goal selection.
            if piece.kind == mc_survival::DamageKind::Melee
                && !crate::hostile::wolves::permits_strike(self, actor, slot)
            {
                return false;
            }
            let mut from = self.entities.pos(actor);
            let mut to = self.entities.pos(slot);
            from[1] += self.entities.body(actor).height * 0.85;
            to[1] += self.entities.body(slot).height * 0.85;
            if !crate::hostile::sight_clear(self, from, to) {
                return false;
            }
        }
        if self.entity_session_locked(self.entities.body(slot).id) {
            return false;
        }
        let snowball_contact = piece.amount == 0.0
            && piece.kind == mc_survival::DamageKind::Projectile
            && matches!(self.entities.body(slot).kind, EntityKind::Mob { .. })
            && matches!(
                piece.source,
                Some(crate::intent::DamageSource::Projectile { direct_type_id, .. })
                    if mc_data::entity_types::entity_type_contract_26_1_2_by_protocol_id(direct_type_id)
                        .is_some_and(|contract| contract.name == "minecraft:snowball")
            );
        if !snowball_contact
            && crate::physical_defense::impact_from_piece(self, slot, piece).is_some_and(|impact| {
                crate::plugin_npcs::absorb_deployed_impact(self, slot, impact)
            })
        {
            return false;
        }
        if !crate::enderman::damage_allowed(self, slot, piece) {
            return false;
        }
        if !crate::end_fight::damage_allowed(self, slot, piece) {
            return false;
        }
        let row = self.entities.row(slot);
        if !crate::special_mobs::damage_allowed(row, piece) {
            return false;
        }
        if row.tnt.is_some() || row.falling.is_some() {
            return false;
        }
        if matches!(self.entities.body(slot).kind, EntityKind::Player { .. }) {
            let rule = match piece.kind {
                mc_survival::DamageKind::Fall | mc_survival::DamageKind::EnderPearl => {
                    Some(crate::command_rules::BoolRule::FALL_DAMAGE)
                }
                mc_survival::DamageKind::Drowning => {
                    Some(crate::command_rules::BoolRule::DROWNING_DAMAGE)
                }
                mc_survival::DamageKind::InFire
                | mc_survival::DamageKind::OnFire
                | mc_survival::DamageKind::Lava
                | mc_survival::DamageKind::HotFloor
                | mc_survival::DamageKind::Fireball
                | mc_survival::DamageKind::Campfire => {
                    Some(crate::command_rules::BoolRule::FIRE_DAMAGE)
                }
                _ => None,
            };
            if rule.is_some_and(|rule| !crate::command_rules::boolean(self, rule)) {
                return false;
            }
        }
        if matches!(
            piece.kind,
            mc_survival::DamageKind::InFire
                | mc_survival::DamageKind::OnFire
                | mc_survival::DamageKind::Lava
                | mc_survival::DamageKind::HotFloor
                | mc_survival::DamageKind::Fireball
                | mc_survival::DamageKind::Campfire
        ) {
            let body = self.entities.body(slot);
            let row = self.entities.row(slot);
            let effects = self
                .players
                .get(&body.id)
                .map(|player| &player.active_effects)
                .unwrap_or(&row.active_effects);
            if effects.has(crate::effects::EffectId::FireResistance) {
                return false;
            }
        }
        if let Some(
            crate::intent::DamageSource::Melee { attacker, .. }
            | crate::intent::DamageSource::Mace { attacker, .. }
            | crate::intent::DamageSource::Sweep { attacker, .. }
            | crate::intent::DamageSource::Projectile {
                owner: attacker, ..
            }
            | crate::intent::DamageSource::Command {
                cause: Some((attacker, _)),
                ..
            },
        ) = piece.source
        {
            let target = self.entities.body(slot).id;
            if !crate::scoreboard::permits_player_damage(self, attacker, target)
                || crate::battle::live_players::same_side(self, attacker, target)
                || (attacker != target
                    && self.players.contains_key(&attacker)
                    && self.players.contains_key(&target)
                    && !crate::command_rules::boolean(self, crate::command_rules::BoolRule::PVP))
            {
                return false;
            }
        }
        // LivingEntity.hurtServer wakes before blocking, hurt cooldown or
        // absorption, but after invulnerability and source rejection.
        if !self.sleepers.is_empty() && piece.amount > 0.0 {
            let row = self.entities.row(slot);
            if piece.kind.bypasses_invulnerability()
                || (!row.controls.invulnerable && self.tick >= row.protected_until)
            {
                crate::sleep::wake(self, victim);
            }
        }
        if self.commit_shield_block(slot, piece, events) {
            let victim = self.entities.body(slot).id;
            crate::advancements::damage(
                self,
                victim,
                piece.source,
                piece.kind,
                (piece.amount, 0.0),
                false,
                true,
            );
            return false;
        }
        if !snowball_contact && crate::physical_defense::block_damage(self, slot, piece) {
            return false;
        }
        let previous = self.entities.body(slot).hurt_at();
        piece.amount = self
            .entities
            .land_hit(slot, self.tick, piece.amount, piece.kind);
        // A fresh hit alone moves the window, including zero-damage snowballs.
        // Bypass damage never moves it but retains normal event suppression.
        let fresh = if piece.kind.bypasses_invulnerability() {
            self.entities.hit_is_fresh(slot, self.tick)
        } else {
            self.entities.body(slot).hurt_at() != previous
        };
        if piece.amount <= 0.0 && !(snowball_contact && fresh) {
            return false;
        }
        let id = self.entities.body(slot).id;
        if !snowball_contact && !crate::physical_defense::reduce_damage(self, slot, piece) {
            return false;
        }
        if fresh && !piece.kind.bypasses_invulnerability() {
            // Java 26.3 no_impact excludes drowning. A sourceless hit
            // still dirties tracker velocity; it does not push the body.
            if !matches!(
                piece.kind,
                mc_survival::DamageKind::Thorns | mc_survival::DamageKind::Drowning
            ) {
                if let Some(source) = piece.source {
                    self.commit_hit_knockback(slot, source, mc_survival::combat::HIT_KNOCKBACK);
                } else if let Some(player) = self.players.get_mut(&id) {
                    player.travel.mark_hit();
                }
            }
            events.push(EntityEvent::Hurt { entity: id });
        }
        let (cause, direct) = match piece.source {
            Some(
                crate::intent::DamageSource::Melee { attacker, .. }
                | crate::intent::DamageSource::Mace { attacker, .. }
                | crate::intent::DamageSource::Sweep { attacker, .. },
            ) => (Some(attacker), Some(attacker)),
            Some(crate::intent::DamageSource::Projectile {
                owner, projectile, ..
            }) => (
                self.entities.slot_of(owner).map(|_| owner),
                Some(projectile),
            ),
            Some(crate::intent::DamageSource::Explosion {
                source,
                kill_credit,
                ..
            }) => (kill_credit.map(|(owner, _)| owner), source),
            Some(crate::intent::DamageSource::Command { cause, direct, .. }) => (
                cause.map(|(entity, _)| entity),
                direct.map(|(entity, _)| entity),
            ),
            None => (None, None),
        };
        // Vanilla broadcasts the damage event only for a fresh hit; a stronger
        // hit inside the hurt window changes health (journaled through the
        // appearance post-image) without a new client hurt animation.
        if fresh {
            let source_type_id = crate::intent::hit_type_id(
                piece.kind,
                piece.source,
                cause.is_some_and(|id| self.players.contains_key(&id)),
            );
            let source_position = match piece.source {
                Some(crate::intent::DamageSource::Command {
                    direct: None,
                    position,
                    ..
                }) => position,
                _ => None,
            };
            // The outbox precedes world fanout. Publish to the victim now,
            // before applying this piece can enqueue Health or Died.
            if let Some(connection) = self.connections.entity_connection(id) {
                self.push_player(
                    connection,
                    PlayerChange::Damage {
                        source_type_id,
                        cause,
                        direct,
                        source_position,
                    },
                );
            }
            events.push(EntityEvent::Damage {
                entity: id,
                source_type_id,
                cause,
                direct,
                source_position,
            });
        }
        crate::hostile::wolves::accepted_hit(self, slot, piece, cause);
        if snowball_contact {
            if let Some(attacker) = cause {
                crate::hostile::retaliate(self, slot, attacker);
            }
            return true;
        }
        crate::enderman::hurt(self, slot, piece);
        if matches!(
            piece.source,
            Some(crate::intent::DamageSource::Projectile { flame: true, .. })
        ) {
            let target = self.entities.body(slot).id;
            crate::contact_hazards::ignite(self, target, 100);
        }
        if let Some(
            crate::intent::DamageSource::Melee { fire_ticks, .. }
            | crate::intent::DamageSource::Mace { fire_ticks, .. }
            | crate::intent::DamageSource::Sweep { fire_ticks, .. },
        ) = piece.source
            && fire_ticks > 0
        {
            let target = self.entities.body(slot).id;
            crate::contact_hazards::ignite(self, target, fire_ticks);
        }
        if let Some(
            crate::intent::DamageSource::Melee { bane_ticks, .. }
            | crate::intent::DamageSource::Mace { bane_ticks, .. }
            | crate::intent::DamageSource::Sweep { bane_ticks, .. },
        ) = piece.source
            && bane_ticks > 0
        {
            let target = self.entities.body(slot).id;
            crate::projectiles::payloads::give_effect(
                self,
                target,
                crate::effects::ActiveEffect::new(
                    crate::effects::EffectId::Slowness,
                    bane_ticks.min(i32::MAX as u32) as i32,
                    3,
                ),
            );
        }
        crate::axolotl::hurt(self, slot, piece);
        crate::entity_loot::accepted_hit(self, slot, piece.source);
        if let Some(attacker) = crate::plugin::damage_attacker(piece.source) {
            crate::hostile::retaliate(self, slot, attacker);
            crate::llama::defend_trader(self, slot, attacker);
        }
        crate::projectiles::embedded_projectiles::accepted_hit(self, slot, piece.source);
        crate::bees::accepted_hit(self, slot, piece.source);
        crate::enchantment_thorns::accepted_hit(self, slot, piece);
        crate::mace::accepted_hit(self, slot, piece.source);
        crate::effects_trigger::accepted_hit(self, slot, spawned);
        // Charge the primary player hit once, never a swing or a sweep victim.
        if piece.kind == mc_survival::DamageKind::Melee
            && piece.physical.is_none()
            && let Some(
                crate::intent::DamageSource::Melee { attacker, .. }
                | crate::intent::DamageSource::Mace { attacker, .. },
            ) = piece.source
            && let Some(player) = self.players.get_mut(&attacker)
            && !player.creative()
            && !player.spectator()
        {
            player.vitals.add_exhaustion(mc_survival::ATTACK_EXHAUSTION);
        }
        true
    }

    /// Resolve shielding before hurt invulnerability, armor wear or victim motion.
    fn commit_shield_block(
        &mut self,
        slot: EntitySlot,
        piece: &DamagePiece,
        events: &mut Vec<EntityEvent>,
    ) -> bool {
        use crate::intent::DamageSource;
        use mc_survival::DamageKind;
        if piece.amount <= 0.0
            || !matches!(
                piece.kind,
                DamageKind::Melee
                    | DamageKind::Projectile
                    | DamageKind::Fireball
                    | DamageKind::Explosion
            )
            || self.tick < self.entities.row(slot).protected_until
        {
            return false;
        }
        if let Some(DamageSource::Projectile { projectile, .. }) = piece.source {
            let record = self
                .entities
                .slot_of(projectile)
                .and_then(|slot| self.entities.row(slot).projectile.as_deref())
                .or_else(|| self.projectiles.retired_crossbows.get(&projectile));
            if record.is_some_and(|record| record.piercing > 0) {
                return false;
            }
        }
        let id = self.entities.body(slot).id;
        let rules = self.registry.item_rules();
        let Some(hand) = self
            .players
            .get(&id)
            .and_then(|player| player.raised_shield(&rules))
        else {
            return false;
        };
        let pos = self.entities.pos(slot);
        let (direction, attacker) = match piece.source {
            Some(
                DamageSource::Melee {
                    attacker, position, ..
                }
                | DamageSource::Mace {
                    attacker, position, ..
                }
                | DamageSource::Sweep {
                    attacker, position, ..
                },
            ) => ([position[0] - pos[0], position[2] - pos[2]], Some(attacker)),
            Some(DamageSource::Projectile { velocity, .. }) => ([-velocity[0], -velocity[1]], None),
            Some(DamageSource::Explosion { position, .. }) => {
                ([position[0] - pos[0], position[2] - pos[2]], None)
            }
            Some(DamageSource::Command {
                position: Some(position),
                ..
            }) => ([position[0] - pos[0], position[2] - pos[2]], None),
            Some(DamageSource::Command { position: None, .. }) => return false,
            None => return false,
        };
        let yaw = f64::from(self.entities.rot(slot)[0]).to_radians();
        if direction[0] * direction[0] + direction[1] * direction[1] < 1.0e-12
            || direction[0] * -f64::from(mth::sin(yaw)) + direction[1] * f64::from(mth::cos(yaw))
                < 0.0
        {
            return false;
        }
        let disables = attacker
            .and_then(|attacker| self.players.get(&attacker))
            .and_then(|player| {
                rules.facts.facts_for_stack(
                    &player.inventory.slots[usize::from(player.inventory.selected.min(8))],
                    rules.items,
                )
            })
            .and_then(|facts| facts.weapon_disable_blocking_seconds)
            .is_some_and(|seconds| seconds > 0.0);
        let plan = self.players[&id].plan_shield_wear(&rules, hand, piece.amount);
        if crate::plugin_inventories::below_player_debit_floors(self, id, &[], plan.broken_slot()) {
            return false;
        }
        let player = self.players.get_mut(&id).expect("blocking player");
        let connection = player.connection;
        player.statistics.increment_custom(
            CustomStat::DamageBlockedByShield,
            (piece.amount * 10.0).round() as i32,
        );
        self.apply_player_tool_wear(id, Some(plan));
        let player = self.players.get_mut(&id).expect("blocking player");
        let broke = player.raised_shield(&self.registry.item_rules()).is_none();
        // Vanilla rechecks the blocking item after durability; a broken
        // shield has already stopped use and cannot receive a cooldown.
        let cooldown = (disables && !broke).then(|| player.disable_shield());
        if let Some(change) = cooldown {
            self.push_player(connection, change);
        }
        events.push(EntityEvent::ShieldBlock {
            entity: id,
            disabled: false,
        });
        if disables || broke {
            events.push(EntityEvent::ShieldBlock {
                entity: id,
                disabled: true,
            });
        }
        if let Some(DamageSource::Projectile { projectile, .. }) = piece.source
            && let Some(arrow) = self.entities.slot_of(projectile)
            && self
                .entities
                .row(arrow)
                .projectile
                .as_ref()
                .is_some_and(|record| record.kind.arrow())
        {
            self.projectiles.pending_arrow_removals.remove(&projectile);
            let velocity = self.entities.vel(arrow).map(|v| v / -200.0);
            crate::projectiles::set_flight(self, arrow, velocity);
            if let Some(record) = self.entities.row_mut(arrow).projectile.as_mut() {
                record.critical = false;
            }
            self.appearance_changed.push(projectile);
        }
        if let Some(attacker) = attacker
            && let Some(attacker_slot) = self.entities.slot_of(attacker)
        {
            self.commit_hit_knockback(
                attacker_slot,
                DamageSource::Melee {
                    attacker: id,
                    position: pos,
                    yaw: 0.0,
                    bonus_knockback: 0.0,
                    sweep: false,
                    fire_ticks: 0,
                    bane_ticks: 0,
                },
                0.5,
            );
        }
        true
    }

    /// Apply hit knockback or shield recoil in vanilla blocks/tick, then
    /// store core blocks/second and reliably notify the affected player.
    pub(crate) fn commit_hit_knockback(
        &mut self,
        slot: EntitySlot,
        source: crate::intent::DamageSource,
        strength: f64,
    ) {
        let pos = self.entities.pos(slot);
        let ground = self.entities.ground(slot);
        let old = self.entities.vel(slot);
        let (mut direction, bonus, yaw) = match source {
            crate::intent::DamageSource::Melee {
                position,
                yaw,
                bonus_knockback,
                ..
            }
            | crate::intent::DamageSource::Mace {
                position,
                yaw,
                bonus_knockback,
                ..
            } => (
                [position[0] - pos[0], position[2] - pos[2]],
                bonus_knockback,
                yaw,
            ),
            crate::intent::DamageSource::Sweep { yaw, .. } => {
                let angle = f64::from(yaw).to_radians();
                (
                    [f64::from(mth::sin(angle)), -f64::from(mth::cos(angle))],
                    0.0,
                    yaw,
                )
            }
            crate::intent::DamageSource::Projectile { velocity, .. } => {
                ([-velocity[0], -velocity[1]], 0.0, 0.0)
            }
            crate::intent::DamageSource::Command {
                position: Some(position),
                ..
            } => ([position[0] - pos[0], position[2] - pos[2]], 0.0, 0.0),
            crate::intent::DamageSource::Command { position: None, .. } => {
                // An absent origin is not a coincident attacker. The tracker
                // still sends the player's existing travel on a fresh hit.
                if let Some(player) = self.players.get_mut(&self.entities.body(slot).id) {
                    player.travel.mark_hit();
                }
                return;
            }
            crate::intent::DamageSource::Explosion { .. } => return,
        };
        // Vanilla randomizes a coincident source. A tick/id-derived angle
        // preserves a nonzero unbiased direction and deterministic merge.
        if direction[0] * direction[0] + direction[1] * direction[1] < 1.0e-5 {
            let seed = self.tick.wrapping_mul(0x9E37_79B9_7F4A_7C15)
                ^ self.entities.body(slot).id.0 as u64;
            let angle = (seed as f64) * (std::f64::consts::TAU / u64::MAX as f64);
            direction = [f64::from(mth::sin(angle)), f64::from(mth::cos(angle))];
        }
        let mut resistance = crate::entity_loot::effective_attribute(
            &self.registry.item_rules(),
            self.entities.row(slot),
            "knockback_resistance",
            0.0,
        );
        // A staged soldier stands in his rank: vanilla knockback of every arrow and
        // blow scattered whole regiments before contact. A fraction of it remains.
        if self
            .hostile
            .battle
            .formation
            .has_member(self.entities.body(slot).id)
        {
            resistance = resistance.max(crate::battle::formation::SOLDIER_KNOCKBACK_RESISTANCE);
        }
        let mut velocity = mc_survival::combat::knockback_velocity(
            old.map(|v| v / 20.0),
            ground,
            strength,
            direction[0],
            direction[1],
            resistance,
        );
        if bonus > 0.0 {
            let yaw = f64::from(yaw).to_radians();
            velocity = mc_survival::combat::knockback_velocity(
                velocity,
                ground,
                bonus,
                f64::from(mth::sin(yaw)),
                -f64::from(mth::cos(yaw)),
                resistance,
            );
        }
        if let crate::intent::DamageSource::Projectile {
            velocity: flight,
            punch,
            ..
        } = source
            && punch > 0
        {
            let length = mth::length2(flight[0], flight[1]);
            if length > 1.0e-9 {
                let force = f64::from(punch) * 0.6;
                velocity[0] += flight[0] / length * force;
                velocity[2] += flight[1] / length * force;
                velocity[1] += 0.1;
            }
        }
        let velocity = velocity.map(|v| v * 20.0);
        self.entities.set_vel(slot, velocity);
        let impulse = self.entities.horizontal_impulse(slot);
        self.entities.set_horizontal_impulse(
            slot,
            [
                impulse[0] + (velocity[0] - old[0]),
                impulse[1] + (velocity[2] - old[2]),
            ],
        );
        let id = self.entities.body(slot).id;
        if let Some(connection) = self.connections.entity_connection(id) {
            self.push_player(
                connection,
                PlayerChange::Motion {
                    entity: id,
                    velocity,
                },
            );
        }
    }
}
