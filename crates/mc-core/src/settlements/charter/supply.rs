//! A delivery address on the signed parcel, not another military roster. The
//! civilian's navigator follows the live soldier, never a copy of their order.
use super::*;
use crate::boundary::PlayerChange;
use crate::entities::EntitySlot;
use crate::settlements::{SettlementId, allocator, army, management};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Assignment {
    town: SettlementId,
    soldier: Uuid,
    /// Zero denotes the founder. Reissuing a revoked grant must not revive a trip.
    grant: u64,
}

impl Assignment {
    pub(super) fn valid(self, owner: Uuid, porter: Uuid) -> bool {
        self.town.0 != 0 && self.soldier != owner && self.soldier != porter
    }

    fn authority(state: &TickState, town: SettlementId, owner: Uuid) -> Option<u64> {
        let record = state.settlements.get(town)?;
        if management::owner(record) == Some(owner) {
            return Some(0);
        }
        // An operator override is not a personal, durable right to this army.
        management::grant(record, owner)
            .filter(|g| g.accepted && g.role.manages())
            .map(|g| g.version)
    }

    pub(super) fn new(
        state: &TickState,
        owner: Uuid,
        town: SettlementId,
        soldier: Uuid,
    ) -> Option<Self> {
        let grant = Self::authority(state, town, owner)?;
        army::supply_recipient(state, town, soldier)?;
        Some(Self {
            town,
            soldier,
            grant,
        })
    }

    pub(super) fn target(self, state: &TickState, owner: Uuid) -> Option<EntitySlot> {
        // Logout does not withdraw a paid order. A dead or spectating player
        // in this world, however, cannot command a delivery.
        if Self::authority(state, self.town, owner)? != self.grant
            || state
                .entities
                .slot_of_uuid_any(owner)
                .and_then(|slot| state.players.get(&state.entities.body(slot).id))
                .is_some_and(|p| p.spectator() || p.vitals.is_dead())
        {
            return None;
        }
        army::supply_recipient(state, self.town, self.soldier)
    }

    pub(super) fn status(self, state: &TickState, lang: Lang, label: &str) -> String {
        let Some(record) = state.settlements.get(self.town) else {
            return text(lang, Key::CharterReturning).into();
        };
        let town = &record.name;
        let soldier = self.soldier;
        match lang {
            Lang::En => format!(
                "Army supply • {town}: delivering {label} to soldier {soldier}. Recall on the soldier's page: /settlement menu army."
            ),
            Lang::Ru => format!(
                "Армейское снабжение • {town}: носильщик несёт {label} солдату {soldier}. Отозвать можно в карточке солдата: /settlement menu army."
            ),
        }
    }
}

impl Entry {
    pub(super) fn shipment(&self) -> Option<(Uuid, &cargo::Parcel)> {
        let Entry::Party {
            contract,
            duty: Duty::Porter { cargo: Some(lot) },
            ..
        } = self
        else {
            return None;
        };
        Some((contract.resident, lot))
    }

    pub(super) fn assignment(&self) -> Option<Assignment> {
        self.shipment()?.1.assignment
    }
}

impl Book {
    pub(super) fn assign(&mut self, owner: Uuid, assignment: Option<Assignment>) {
        let Some(Entry::Party {
            duty: Duty::Porter { cargo: Some(lot) },
            ..
        }) = self.entries.get_mut(&owner)
        else {
            unreachable!("validated shipment")
        };
        lot.assignment = assignment;
        self.touched.insert(owner);
    }
}

fn recall(state: &mut TickState, owner: Uuid) {
    state.settlements.charters.assign(owner, None);
    if let Some((connection, lang)) = travel::recipient(state, owner) {
        state.push_player(
            connection,
            PlayerChange::Chat {
                message: text(lang, Key::CharterReturning).into(),
            },
        );
    }
}

/// On a successful Return or dismissal, withdraw before another order or a
/// re-enlistment in the same input batch. Only this town's founder and bounded
/// grant list can have issued a dispatch. No scan of the world's contracts.
pub(in crate::settlements) fn withdraw(
    state: &mut TickState,
    town: SettlementId,
    target: Option<Uuid>,
) {
    let Some(record) = state.settlements.get(town) else {
        return;
    };
    let book = &state.settlements.charters;
    let addressed = |a: Assignment| a.town == town && target.is_none_or(|uuid| uuid == a.soldier);
    let effects: Vec<_> = management::owner(record)
        .into_iter()
        .chain(record.managers.iter().map(|g| g.player))
        .filter_map(|owner| {
            let (_, lot) = book.entries.get(&owner)?.shipment()?;
            let returning = lot.assignment.is_some_and(addressed);
            // A pending quote must not outlive the enlistment either, even
            // when that same resident is recruited again in this input batch.
            let stale = travel::recipient(state, owner)
                .map(|(connection, _)| connection)
                .filter(|conn| {
                    book.talks
                        .get(conn)
                        .and_then(conversation::Talk::destination)
                        .is_some_and(addressed)
                });
            (returning || stale.is_some()).then_some((owner, returning, stale))
        })
        .collect();
    for (owner, returning, stale) in effects {
        if let Some(connection) = stale {
            state.settlements.charters.talks.remove(&connection);
        }
        if returning {
            recall(state, owner);
        }
    }
}

fn in_reach(state: &TickState, porter: EntitySlot, soldier: EntitySlot) -> bool {
    let mut from = state.entities.pos(porter);
    let mut to = state.entities.pos(soldier);
    if navigation::distance(from, to) > 4.0
        || !allocator::active(state, porter)
        || !allocator::active(state, soldier)
    {
        return false;
    }
    from[1] += state.entities.body(porter).height * 0.85;
    to[1] += state.entities.body(soldier).height * 0.85;
    crate::projectiles::flight::clear_segment(state, from, to)
}

/// One turn of the existing ordered walker cursor. Re-resolve both the grant
/// and the recipient immediately before the two-carry inventory transaction.
pub(super) fn arrive(
    state: &mut TickState,
    owner: Uuid,
    porter: EntitySlot,
    assignment: Assignment,
) {
    let Some(soldier) = assignment.target(state, owner) else {
        return recall(state, owner);
    };
    if !in_reach(state, porter, soldier) {
        return;
    }
    let player = travel::recipient(state, owner);
    let lang = player.map_or(Lang::En, |(_, lang)| lang);
    let result = cargo::transfer(state, owner, porter, cargo::Transfer::Supply(soldier), lang);
    if result.is_err() {
        // Full bag, changed seal or failed inventory fence: no partial lot.
        state.settlements.charters.assign(owner, None);
    }
    if let Some((connection, _)) = player {
        let message = match result {
            Ok(message) => message.into(),
            Err(reason) => format!("{reason} {}", text(lang, Key::CharterReturning)),
        };
        state.push_player(connection, PlayerChange::Chat { message });
    }
}
