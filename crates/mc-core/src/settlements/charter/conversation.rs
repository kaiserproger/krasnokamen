//! Secondary use addresses one villager. A button is a short-lived quote,
//! not a reservation, civil grant or permission to select another resident.
use super::*;
use crate::boundary::PlayerChange;
use crate::dialog::{self, Button, ClickPayload, Dialog};
use crate::entities::EntitySlot;
use crate::settlements::SettlementId;
use mc_domain::Hand;
use mc_nbt::Tag;

#[derive(Debug, PartialEq)]
enum View {
    Offer(SettlementId),
    Colonist,
    Load {
        selected: u8,
        seal: Option<String>,
    },
    Deliver,
    Supply {
        destination: supply::Assignment,
        previous: Option<supply::Assignment>,
    },
}

#[derive(Debug)]
pub(super) struct Talk {
    owner: Uuid,
    actor: EntityId,
    resident: Uuid,
    nonce: Uuid,
    expires: u64,
    view: View,
}

fn say(state: &mut TickState, connection: ConnectionId, message: String) {
    state.push_player(connection, PlayerChange::Chat { message });
}

fn nearby(state: &TickState, actor: EntityId, slot: EntitySlot) -> bool {
    let Some(player) = state.players.get(&actor) else {
        return false;
    };
    let Some(from) = state.entities.slot_of(actor) else {
        return false;
    };
    let mut eye = state.entities.pos(from);
    let mut target = state.entities.pos(slot);
    eye[1] += crate::tick::player_eye_height(state.entities.row(from).appearance.pose);
    target[1] += state.entities.body(slot).height * 0.85;
    let reach = player
        .effective_attribute("entity_interaction_range")
        .unwrap_or(3.0);
    !player.spectator()
        && !player.vitals.is_dead()
        && player.open.is_none()
        && !state.session_locked(player.connection)
        && navigation::distance(eye, target) <= reach.min(4.0).powi(2)
        && crate::projectiles::flight::clear_segment(state, eye, target)
}

fn view(state: &TickState, owner: Uuid, actor: EntityId, slot: EntitySlot) -> Result<View, Key> {
    if !state.dimension.beds_work() {
        return Err(Key::CharterWrongWorld);
    }
    if !nearby(state, actor, slot) {
        return Err(Key::CharterApproach);
    }
    if !crate::plugin_player::allows_entity(state, actor, state.entities.body(slot).id) {
        return Err(Key::CharterProtected);
    }
    let book = &state.settlements.charters;
    let row = state.entities.row(slot);
    if let Some(entry) = book.entries.get(&owner) {
        if !entry
            .contract()
            .is_some_and(|c| c.personal && c.resident == row.uuid)
        {
            return Err(Key::CharterBusy);
        }
        party::live(state, row.uuid).ok_or(Key::CharterUnavailable)?;
        return Ok(match entry {
            Entry::Party {
                duty: Duty::Porter { cargo: Some(_) },
                ..
            } => View::Deliver,
            Entry::Party {
                duty: Duty::Porter { cargo: None },
                ..
            } => {
                let inventory = &state.players[&actor].inventory;
                let held = &inventory.slots[usize::from(inventory.selected)];
                View::Load {
                    selected: inventory.selected,
                    seal: (!held.is_empty()).then(|| crate::plugin_inventories::hash(held)),
                }
            }
            _ => View::Colonist,
        });
    }
    let source = row
        .villager
        .as_ref()
        .and_then(|v| v.settlement)
        .ok_or(Key::CharterUnavailable)?;
    if !travel::free(state, slot) {
        return Err(Key::CharterUnavailable);
    }
    Ok(View::Offer(source))
}

impl Talk {
    fn new(state: &TickState, owner: Uuid, actor: EntityId, resident: Uuid, view: View) -> Self {
        Self {
            owner,
            actor,
            resident,
            nonce: Uuid::new_v4(),
            expires: state.tick.saturating_add(600),
            view,
        }
    }

    pub(super) fn destination(&self) -> Option<supply::Assignment> {
        match self.view {
            View::Supply { destination, .. } => Some(destination),
            _ => None,
        }
    }

    fn register(self, state: &mut TickState, connection: ConnectionId) {
        let talks = &mut state.settlements.charters.talks;
        talks.retain(|conn, t| {
            t.expires > state.tick && state.connections.entity_of(*conn) == Some(t.actor)
        });
        talks.insert(connection, self);
    }

    fn button(&self, lang: Lang, key: Key, action: &str) -> Button {
        Button::custom(text(lang, key), &format!("krasnokamen:charter/{action}"))
            .with("resident", Tag::String(self.resident.to_string()))
            .with("offer", Tag::String(self.nonce.to_string()))
    }

    fn controls(
        &self,
        state: &TickState,
        slot: EntitySlot,
        lang: Lang,
        actions: &mut Vec<Button>,
    ) -> String {
        let t = |key| text(lang, key);
        let button = |key, action: &str| self.button(lang, key, action);
        match &self.view {
            View::Offer(source) => {
                actions.push(button(Key::CharterColonist, "colonist"));
                actions.push(button(Key::CharterPorter, "porter"));
                let name = &state.settlements.get(*source).unwrap().name;
                format!("{name} · {}", t(Key::CharterTerms))
            }
            View::Colonist => {
                actions.push(button(Key::CharterDismiss, "dismiss"));
                t(Key::CharterColonistTerms).into()
            }
            View::Load { selected, seal } => {
                let mut info = t(Key::CharterLoadHint).to_owned();
                if seal.is_some() {
                    let held = &state.players[&self.actor].inventory.slots[usize::from(*selected)];
                    let name = state.registry.items.name_of(held.item_id).unwrap();
                    info.push_str(&format!("\n{} × {}", name.path(), held.count));
                    actions.push(button(Key::CharterLoad, "load"));
                }
                actions.push(button(Key::CharterDismiss, "dismiss"));
                info
            }
            View::Deliver | View::Supply { .. } => {
                let (_, lot) = state.settlements.charters.entries[&self.owner]
                    .shipment()
                    .unwrap();
                let label = cargo::label(state, slot, lot)
                    .unwrap_or_else(|| t(Key::CharterCargoChanged).to_owned());
                if let View::Supply {
                    destination,
                    previous,
                } = self.view
                {
                    let recall = previous == Some(destination);
                    actions.push(if recall {
                        button(Key::CharterRecall, "recall")
                    } else {
                        button(Key::CharterSupply, "supply")
                    });
                    let hint = if recall {
                        Key::CharterRecallHint
                    } else {
                        Key::CharterSupplyHint
                    };
                    format!("{}\n{} · {label}", t(hint), self.resident)
                } else {
                    actions.push(button(Key::CharterUnload, "unload"));
                    match lot.assignment {
                        Some(route) => route.status(state, lang, &label),
                        None => format!("{label}\n{}", t(Key::CharterUnloadHint)),
                    }
                }
            }
        }
    }

    fn respond(
        self,
        state: &mut TickState,
        connection: ConnectionId,
        action: &str,
        lang: Lang,
    ) -> Result<String, String> {
        let stale = text(lang, Key::CharterExpired);
        if state.connections.entity_of(connection) != Some(self.actor)
            || state.connections.uuid_of(connection) != Some(self.owner)
            || state.tick >= self.expires
        {
            return Err(stale.into());
        }
        if action == "cancel" {
            return Ok(text(lang, Key::CharterClosed).into());
        }
        let slot = state
            .entities
            .slot_of_uuid(self.resident)
            .ok_or(text(lang, Key::CharterUnavailable))?;
        // Unlike a face-to-face load, this is a remote army order. The
        // reviewed destination lives in the quote, not in the click payload.
        if let View::Supply {
            destination,
            previous,
        } = self.view
        {
            let recall = previous == Some(destination);
            let expected = if recall { "recall" } else { "supply" };
            let (porter, lot) = state
                .settlements
                .charters
                .entries
                .get(&self.owner)
                .and_then(Entry::shipment)
                .ok_or(stale)?;
            if action != expected
                || !state.dimension.beds_work()
                || state.session_locked(connection)
                || porter != self.resident
                || lot.assignment != previous
                || party::live(state, self.resident).is_none()
                || destination.target(state, self.owner).is_none()
            {
                return Err(stale.into());
            }
            state
                .settlements
                .charters
                .assign(self.owner, (!recall).then_some(destination));
            if recall {
                return Ok(text(lang, Key::CharterReturning).into());
            }
            let Entry::Party { contract, duty, .. } =
                &state.settlements.charters.entries[&self.owner]
            else {
                unreachable!("loaded porter")
            };
            return Ok(party::status(state, *contract, duty, lang));
        }
        let current = view(state, self.owner, self.actor, slot).map_err(|key| text(lang, key))?;
        if current != self.view {
            return Err(stale.into());
        }
        match (self.view, action) {
            (View::Offer(_), "colonist") => {
                party::enlist(state, self.owner, slot, Duty::Colonist, lang)
            }
            (View::Offer(_), "porter") => {
                party::enlist(state, self.owner, slot, Duty::Porter { cargo: None }, lang)
            }
            (
                View::Load {
                    selected,
                    seal: Some(_),
                },
                "load",
            ) => cargo::transfer(
                state,
                self.owner,
                slot,
                cargo::Transfer::Load(selected),
                lang,
            )
            .map(Into::into),
            (View::Deliver, "unload") => {
                cargo::transfer(state, self.owner, slot, cargo::Transfer::Collect, lang)
                    .map(Into::into)
            }
            (View::Colonist | View::Load { .. } | View::Deliver, "dismiss") => {
                party::dismiss(state, self.owner, lang)
            }
            _ => Err(stale.into()),
        }
    }
}

/// The soldier card and the face-to-face controls share the same single-use
/// quote. Opening another card or loading another lot invalidates this one.
pub(in crate::settlements) fn supply_controls(
    state: &mut TickState,
    connection: ConnectionId,
    town: SettlementId,
    soldier: Uuid,
    lang: Lang,
    actions: &mut Vec<Button>,
) -> Option<String> {
    let owner = state.connections.uuid_of(connection)?;
    let actor = state.connections.entity_of(connection)?;
    let (resident, lot) = state.settlements.charters.entries.get(&owner)?.shipment()?;
    let slot = party::live(state, resident)?;
    let view = View::Supply {
        destination: supply::Assignment::new(state, owner, town, soldier)?,
        previous: lot.assignment,
    };
    let talk = Talk::new(state, owner, actor, resident, view);
    let note = talk.controls(state, slot, lang, actions);
    talk.register(state, connection);
    Some(note)
}

pub(crate) fn open(
    state: &mut TickState,
    connection: ConnectionId,
    slot: EntitySlot,
    hand: Hand,
) -> bool {
    let row = state.entities.row(slot);
    if row.villager.as_ref().is_none_or(|v| {
        v.wandering
            || v.conversion_time.is_some()
            || (v.settlement.is_none() && !state.settlements.charters.walking(row.uuid))
    }) {
        return false;
    }
    if hand != Hand::Main {
        return true;
    }
    let resident = row.uuid;
    let lang = Lang::of(state.connections.locale_of(connection));
    let (Some(actor), Some(owner)) = (
        state.connections.entity_of(connection),
        state.connections.uuid_of(connection),
    ) else {
        return true;
    };
    state.settlements.charters.talks.remove(&connection);
    let view = match view(state, owner, actor, slot) {
        Ok(view) => view,
        Err(reason) => {
            say(state, connection, text(lang, reason).into());
            return true;
        }
    };
    let talk = Talk::new(state, owner, actor, resident, view);
    let mut actions = Vec::with_capacity(2);
    let body = talk.controls(state, slot, lang, &mut actions);
    let dialog = Dialog::multi_action(text(lang, Key::CharterTalk), actions)
        .text_width(format!("{resident}\n{body}"), 310)
        .exit(talk.button(lang, Key::Close, "cancel"));
    dialog::open(state, connection, dialog).expect("valid charter controls");
    talk.register(state, connection);
    true
}

pub(crate) fn click(
    state: &mut TickState,
    connection: ConnectionId,
    action: &str,
    payload: ClickPayload<'_>,
) {
    let lang = Lang::of(state.connections.locale_of(connection));
    // A delayed packet for an earlier conversation cannot close a current one.
    let result = match state.settlements.charters.talks.entry(connection) {
        std::collections::btree_map::Entry::Occupied(talk)
            if payload.string("offer").and_then(|s| s.parse().ok()) == Some(talk.get().nonce)
                && payload.string("resident").and_then(|s| s.parse().ok())
                    == Some(talk.get().resident) =>
        {
            talk.remove().respond(state, connection, action, lang)
        }
        _ => Err(text(lang, Key::CharterExpired).into()),
    };
    say(state, connection, result.unwrap_or_else(|reason| reason));
}
