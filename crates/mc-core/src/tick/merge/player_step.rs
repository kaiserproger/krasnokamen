//! Resolve player-owned body effects before food, without running the world's
//! commit twice. Hold IDs, not a queue of dense slots across the entity phase.
use super::*;
use crate::tick::damage::{DamageObservation, DamageObserver};

#[cfg(test)]
#[path = "player_step_tests.rs"]
mod tests;

#[derive(Default)]
pub(in crate::tick) struct PlayerStep {
    roster: Vec<(EntitySlot, EntityId, ConnectionId)>,
    contacts: Vec<Intent>,
    changed: HashSet<EntityId>,
}

impl PlayerStep {
    /// This cut is after movement, breathing, effects and the one contact scan,
    /// but before void, entity AI, projectiles or plugin damage. Preserve the
    /// sequence reserved for a crossing that preceded its own landing.
    pub(in crate::tick) fn capture(
        state: &TickState,
        roster: Vec<(EntitySlot, EntityId, ConnectionId)>,
        intents: &mut Vec<Intent>,
        changed: HashSet<EntityId>,
    ) -> Self {
        if roster.is_empty() {
            return Self::default();
        }
        let contacts = intents
            .extract_if(.., |intent| {
                matches!(intent.kind, IntentKind::DamageEntity { target, source: None, .. }
                    if intent.actor == target && state.players.contains_key(&target)
                        && !state.entity_session_locked(target))
            })
            .collect();
        Self {
            roster,
            contacts,
            changed,
        }
    }

    /// Stay at the existing commit boundary: Infested, Oozing, Weaving, wind,
    /// player drops and grave writes must not run in this tick's entity pass.
    pub(super) fn settle(
        self,
        state: &mut TickState,
        observer: Option<DamageObserver<'_>>,
    ) -> (Vec<EntityId>, Vec<EntityEvent>, Vec<EntityId>) {
        if !self.contacts.is_empty()
            && let Some(record) = observer
        {
            // Only player victims can occur in both queues. Reactive pieces
            // retain their individual observations.
            let mut seen = HashSet::default();
            return self.resolve(
                state,
                Some(&mut |world, slot, observation| {
                    if observation != DamageObservation::AcceptedVictim
                        || !matches!(world.entities.body(slot).kind, EntityKind::Player { .. })
                        || seen.insert(slot)
                    {
                        record(world, slot, observation);
                    }
                }),
            );
        }
        self.resolve(state, observer)
    }

    fn resolve(
        mut self,
        state: &mut TickState,
        mut observer: Option<DamageObserver<'_>>,
    ) -> (Vec<EntityId>, Vec<EntityEvent>, Vec<EntityId>) {
        if self.roster.is_empty() {
            return state.commit_damage(observer, None);
        }
        let mut early = if self.contacts.is_empty() {
            Default::default()
        } else if let Some(record) = &mut observer {
            state.commit_isolated(&mut self.contacts, Some(record), Some(&mut self.changed))
        } else {
            state.commit_isolated(&mut self.contacts, None, Some(&mut self.changed))
        };
        self.food(state);
        if !self.contacts.is_empty() {
            // Hunger follows real contact, including rejected and mixed hits.
            // Keep the rest of the world's already staged attacks behind it.
            let mut other = std::mem::take(&mut state.merge_damage);
            state.merge_ordered(&mut self.contacts);
            state.merge_damage.append(&mut other);
        }
        if state.merge_damage.is_empty() {
            return early;
        }
        let (mut deaths, mut events, mut spawned) = state.commit_damage(observer, None);
        if early.0.is_empty() && early.1.is_empty() && early.2.is_empty() {
            return (deaths, events, spawned);
        }
        early.0.append(&mut deaths);
        early.1.append(&mut events);
        early.2.append(&mut spawned);
        early
    }

    fn food(&mut self, state: &mut TickState) {
        let regen = crate::command_rules::boolean(
            state,
            crate::command_rules::BoolRule::NATURAL_HEALTH_REGENERATION,
        );
        for &(_, entity, connection) in &self.roster {
            let Some(player) = state.players.get_mut(&entity) else {
                continue;
            };
            let cap = player.effective_attribute("max_health").unwrap_or(20.0) as f32;
            let food = player.vitals.tick_food(state.difficulty, regen, cap);
            // Death has already published Health(0) and Died. A totem, on
            // the other hand, left a living player with a new health value.
            let Some(slot) = state.entities.slot_of(entity) else {
                continue;
            };
            if food.health_changed || self.changed.contains(&entity) {
                let hp = player.vitals.health;
                let change = player.health_change();
                if food.health_changed {
                    state.sync_living_health(slot, hp);
                }
                state.push_player(connection, change);
            }
            push_vitals_damage(state, entity, food, &mut self.contacts);
        }
    }
}

impl TickState {
    /// Only our own pre-food command and body damage share a publication.
    /// A command commit can also settle unrelated hits; those still publish now.
    pub(in crate::tick) fn publish_damage_health(
        &mut self,
        id: EntityId,
        source: Option<&crate::intent::DamageSource>,
        body: Option<&mut HashSet<EntityId>>,
    ) {
        let pending = match source {
            Some(crate::intent::DamageSource::Command { .. })
                if !self.entity_session_locked(id) =>
            {
                self.command_health.as_mut()
            }
            _ => body,
        };
        if let Some(changed) = pending {
            changed.insert(id);
        } else if let Some(connection) = self.connections.entity_connection(id) {
            // A body hit leaves its pending travel for the next tracker step.
            // Only command damage committed after the food phase must flush it
            // before the immediate health update it shares this drain with.
            if matches!(source, Some(crate::intent::DamageSource::Command { .. })) {
                let motion = if self.entity_session_locked(id) {
                    None
                } else {
                    self.players
                        .get_mut(&id)
                        .and_then(|player| player.travel.take_pending())
                };
                if let Some(vy) = motion {
                    self.push_player(
                        connection,
                        PlayerChange::Motion {
                            entity: id,
                            velocity: [0.0, vy, 0.0],
                        },
                    );
                }
            }
            if let Some(player) = self.players.get(&id) {
                self.push_player(connection, player.health_change());
            }
        }
    }

    /// Leave and the body step both own only the intents they remove. In
    /// particular, neither is allowed to flush another actor's pending hits.
    pub(super) fn commit_isolated(
        &mut self,
        intents: &mut Vec<Intent>,
        observer: Option<DamageObserver<'_>>,
        pending_health: Option<&mut HashSet<EntityId>>,
    ) -> (Vec<EntityId>, Vec<EntityEvent>, Vec<EntityId>) {
        let mut staged = std::mem::take(&mut self.merge_damage);
        self.merge_ordered(intents);
        let result = self.commit_damage(observer, pending_health);
        staged.append(&mut self.merge_damage);
        self.merge_damage = staged;
        result
    }
}
