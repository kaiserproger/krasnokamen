//! One durable owner row. Buying land advances the existing colonist contract
//! to a plot, never a second hire. Old plot rows retain their wire shape.
use super::*;
use crate::entities::EntitySlot;

#[derive(Debug, Serialize, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub(super) enum Entry {
    Plot(Claim),
    Party {
        owner: Uuid,
        contract: Contract,
        duty: Duty,
    },
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum Duty {
    Colonist,
    Porter { cargo: Option<cargo::Parcel> },
}

impl Entry {
    pub(super) fn plot(&self) -> Option<&Claim> {
        match self {
            Self::Plot(claim) => Some(claim),
            Self::Party { .. } => None,
        }
    }

    pub(super) fn contract(&self) -> Option<Contract> {
        match self {
            Self::Plot(claim) => claim.contract,
            Self::Party { contract, .. } => Some(*contract),
        }
    }
}

impl Book {
    /// The normal migration navigator consumes this goal. Keep the walker
    /// reserved even when its leader has logged out or changed dimension.
    pub(in crate::settlements) fn target(
        &self,
        state: &TickState,
        resident: Uuid,
    ) -> Option<BlockPos> {
        let &owner = self.walkers.get(&resident)?;
        // Until inspection, keep the colonist outside the builder's reach:
        // even standing in the doorway would prevent placing the door.
        let entry = &self.entries[&owner];
        let follow_distance_sq = match entry.plot() {
            Some(Claim {
                house: Some(house), ..
            }) => return Some(house.goal),
            Some(_) => 5.0 * 5.0,
            None => 2.0 * 2.0,
        };
        let here = state
            .entities
            .pos(state.entities.slot_of_uuid_any(resident)?);
        let active = |cell: BlockPos| {
            state
                .world
                .is_active(cell.x.div_euclid(16), cell.z.div_euclid(16))
        };
        let wait = navigation::at(here);
        if let Some(assignment) = entry.assignment() {
            // Never chase the employer between dispatch and handoff. A cold
            // endpoint waits for simulation, while the cursor retires stale trips.
            return Some(
                assignment
                    .target(state, owner)
                    .map(|slot| navigation::at(state.entities.pos(slot)))
                    .filter(|&cell| active(wait) && active(cell))
                    .unwrap_or(wait),
            );
        }
        if active(wait)
            && let Some(slot) = state.entities.slot_of_uuid(owner)
            && let Some(player) = state.players.get(&state.entities.body(slot).id)
            && !player.spectator()
            && !player.vitals.is_dead()
            && !state.session_locked(player.connection)
        {
            let pos = state.entities.pos(slot);
            let cell = navigation::at(pos);
            if navigation::distance(here, pos) > follow_distance_sq && active(cell) {
                return Some(cell);
            }
        }
        Some(wait)
    }

    pub(super) fn release(&mut self, owner: Uuid, resident: Uuid) {
        self.walkers.remove(&resident);
        if let Some(Entry::Plot(claim)) = self.entries.get_mut(&owner) {
            claim.contract = None;
            claim.recheck_at = 0;
        } else {
            self.entries.remove(&owner);
        }
        self.touched.insert(owner);
    }
}

pub(super) fn live(state: &TickState, resident: Uuid) -> Option<EntitySlot> {
    state.entities.slot_of_uuid(resident).filter(|&slot| {
        let row = state.entities.row(slot);
        row.health > 0.0
            && row.villager.as_ref().is_some_and(|v| {
                v.conversion_time.is_none() && !v.wandering && v.settlement.is_none()
            })
    })
}

pub(super) fn enlist(
    state: &mut TickState,
    owner: Uuid,
    slot: EntitySlot,
    duty: Duty,
    lang: Lang,
) -> Result<String, String> {
    let contract = travel::sign(state, owner, slot, None, lang)?;
    let message = status(state, contract, &duty, lang);
    let book = &mut state.settlements.charters;
    book.walkers.insert(contract.resident, owner);
    book.entries.insert(
        owner,
        Entry::Party {
            owner,
            contract,
            duty,
        },
    );
    book.touched.insert(owner);
    Ok(message)
}

/// A cancellation ends only the employment, never an already paid plot.
/// A porter must return the lot in person first, even on command cancellation.
pub(super) fn dismiss(state: &mut TickState, owner: Uuid, lang: Lang) -> Result<String, String> {
    let book = &state.settlements.charters;
    let entry = &book.entries[&owner];
    if matches!(
        entry,
        Entry::Party {
            duty: Duty::Porter { cargo: Some(_) },
            ..
        }
    ) {
        return Err(text(lang, Key::CharterUnloadHint).into());
    }
    let contract = entry
        .contract()
        .filter(|hire| hire.personal)
        .ok_or(text(lang, Key::CharterInUse))?;
    let slot = live(state, contract.resident).ok_or(text(lang, Key::CharterUnavailable))?;
    let id = state.entities.body(slot).id;
    let kept_plot = entry.plot().is_some();
    state.settlements.charters.release(owner, contract.resident);
    crate::settlements::allocator::release_members(state, &[id]);
    state.appearance_changed.push(id);
    let ended = text(lang, Key::CharterDismissed);
    if kept_plot {
        Ok(format!("{ended} {}", text(lang, Key::CharterPlotKept)))
    } else {
        Ok(ended.into())
    }
}

pub(super) fn status(state: &TickState, contract: Contract, duty: &Duty, lang: Lang) -> String {
    let Contract { resident, paid, .. } = contract;
    let slot = live(state, resident);
    let at = slot.map_or_else(
        || text(lang, Key::CharterUnknown).to_owned(),
        |slot| format!("{:?}", state.entities.pos(slot).map(|p| p.floor() as i32)),
    );
    let dispatch;
    let hint = match duty {
        Duty::Colonist => text(lang, Key::CharterLead),
        Duty::Porter { cargo: None } => text(lang, Key::CharterLoadHint),
        Duty::Porter { cargo: Some(lot) } => {
            if let Some(assignment) = lot.assignment {
                let label = slot.and_then(|slot| cargo::label(state, slot, lot));
                dispatch = assignment.status(
                    state,
                    lang,
                    label.as_deref().unwrap_or(text(lang, Key::CharterUnknown)),
                );
                &dispatch
            } else {
                text(lang, Key::CharterUnloadHint)
            }
        }
    };
    match lang {
        Lang::En => format!("{resident} at {at}. Paid {paid} emeralds. {hint}"),
        Lang::Ru => format!("{resident}, место: {at}. Уплачено {paid} изумрудов. {hint}"),
    }
}
