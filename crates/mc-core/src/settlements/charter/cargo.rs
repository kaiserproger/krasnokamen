//! The porter has one freight lot, in one previously empty native carry slot.
//! Only the receipt is durable here. Neither wages nor the resident's own
//! matching goods can be withdrawn, even when a later pickup merged with it.
use super::*;
use crate::entities::EntitySlot;
use crate::plugin_inventories::hash;
use mc_data::ItemStack;

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Parcel {
    slot: u8,
    count: i32,
    seal: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) assignment: Option<supply::Assignment>,
}

impl Duty {
    pub(super) fn valid(&self, owner: Uuid, porter: Uuid) -> bool {
        match self {
            Self::Porter { cargo: Some(lot) } => {
                lot.slot < 8
                    && (1..=64).contains(&lot.count)
                    && lot.seal.len() == 64
                    && lot.seal.bytes().all(|b| b.is_ascii_hexdigit())
                    && lot.assignment.is_none_or(|a| a.valid(owner, porter))
            }
            _ => true,
        }
    }
}

impl Book {
    pub(in crate::settlements) fn protected_carry(&self, resident: Uuid) -> Option<[u32; 8]> {
        let owner = self.walkers.get(&resident)?;
        let Entry::Party {
            duty: Duty::Porter { cargo: Some(lot) },
            ..
        } = &self.entries[owner]
        else {
            return None;
        };
        let mut protected = [0; 8];
        protected[usize::from(lot.slot)] = lot.count as u32;
        Some(protected)
    }
}

pub(super) fn label(state: &TickState, slot: EntitySlot, lot: &Parcel) -> Option<String> {
    let stack =
        state.entities.row(slot).villager.as_ref()?.inventory[usize::from(lot.slot)].as_ref()?;
    let item = state.registry.items.name_of(stack.item_id)?;
    Some(format!("{} × {}", item.path(), lot.count))
}

fn unload(
    state: &TickState,
    lot: &Parcel,
    carry: &mut [ItemStack],
    recipient: &mut [ItemStack],
    lang: Lang,
) -> Result<(), String> {
    let source = &mut carry[usize::from(lot.slot)];
    // Work only on the unpublished candidate image. Compare and deliver the
    // signed quantity, not extra matching items picked up on the road.
    let before = source.count;
    source.count = lot.count;
    if before < lot.count || hash(source) != lot.seal {
        return Err(text(lang, Key::CharterCargoChanged).into());
    }
    commerce::add_units(state, recipient, source, lot.count as u32)
        .map_err(|_| text(lang, Key::CharterNoSpace))?;
    source.count = before - lot.count;
    if source.is_empty() {
        *source = ItemStack::EMPTY;
    }
    Ok(())
}

#[derive(Clone, Copy)]
pub(super) enum Transfer {
    Load(u8),
    Collect,
    Supply(EntitySlot),
}

pub(super) fn transfer(
    state: &mut TickState,
    owner: Uuid,
    slot: EntitySlot,
    action: Transfer,
    lang: Lang,
) -> Result<&'static str, String> {
    let resident = state.entities.row(slot).uuid;
    let blocked = |why| format!("{}: {why:?}", text(lang, Key::CharterCargoChanged));
    let endpoint = match action {
        Transfer::Supply(target) => Endpoint::VillagerCarry {
            uuid: state.entities.row(target).uuid,
        },
        Transfer::Load(_) | Transfer::Collect => Endpoint::Player { uuid: owner },
    };
    let other = inventory::load(state, &endpoint).map_err(blocked)?;
    let porter =
        inventory::load(state, &Endpoint::VillagerCarry { uuid: resident }).map_err(blocked)?;
    let mut slots = other.slots.clone();
    let mut carry = porter.slots.clone();
    let Entry::Party {
        duty: Duty::Porter { cargo },
        ..
    } = &state.settlements.charters.entries[&owner]
    else {
        unreachable!("validated porter dialog")
    };
    let (next, message) = if let Some(lot) = cargo {
        unload(state, lot, &mut carry, &mut slots, lang)?;
        let message = match action {
            Transfer::Supply(_) => {
                if slots
                    .iter()
                    .any(|s| !s.is_empty() && !crate::villager::persistence::stack_valid(s))
                {
                    return Err(text(lang, Key::CharterInvalidCargo).into());
                }
                Key::CharterSupplied
            }
            Transfer::Collect => Key::CharterUnloaded,
            Transfer::Load(_) => unreachable!("validated empty porter"),
        };
        (None, message)
    } else {
        let Transfer::Load(selected) = action else {
            unreachable!("validated loaded porter")
        };
        // Native player images are ordered by container slot 9..=44, with
        // the nine hotbar stacks last. Move precisely the stack just reviewed.
        let index = slots.len() - 9 + usize::from(selected);
        // A player image is not proof that the stack can survive a resident
        // checkpoint. Admit through the same predicate as villager NBT/WAL.
        if !crate::villager::persistence::stack_valid(&slots[index]) {
            return Err(text(lang, Key::CharterInvalidCargo).into());
        }
        let empty = carry
            .iter()
            .position(ItemStack::is_empty)
            .ok_or(text(lang, Key::CharterNoSpace))?;
        std::mem::swap(&mut slots[index], &mut carry[empty]);
        let lot = Parcel {
            slot: empty as u8,
            count: carry[empty].count,
            seal: hash(&carry[empty]),
            assignment: None,
        };
        (Some(lot), Key::CharterLoaded)
    };
    inventory::commit(
        state,
        vec![
            Change {
                before: other,
                after: slots,
            },
            Change {
                before: porter,
                after: carry,
            },
        ],
    )
    .map_err(blocked)?;
    state.appearance_changed.push(state.entities.body(slot).id);
    if let Transfer::Supply(target) = action {
        state
            .appearance_changed
            .push(state.entities.body(target).id);
    }
    let book = &mut state.settlements.charters;
    let Some(Entry::Party {
        duty: Duty::Porter { cargo },
        ..
    }) = book.entries.get_mut(&owner)
    else {
        unreachable!("inventory commit leaves the contract intact")
    };
    *cargo = next;
    book.touched.insert(owner);
    Ok(text(lang, message))
}
