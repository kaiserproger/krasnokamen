//! A sealed destination can outlive the redstone edge that requested it.
//! Hold the intent only: the source continues to own all items until delivery.
use super::*;
use crate::maps::loot;
use crate::redstone::{at, offset, prop, schedule_cell};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Device {
    Hopper,
    Dropper(usize),
    Crafter,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Deposit {
    source: BlockPos,
    target: BlockPos,
    device: Device,
}

impl Deposit {
    pub(super) fn hopper(source: BlockPos, target: BlockPos) -> Self {
        Self {
            source,
            target,
            device: Device::Hopper,
        }
    }

    pub(crate) fn crafter(source: BlockPos, target: BlockPos) -> Self {
        Self {
            source,
            target,
            device: Device::Crafter,
        }
    }

    pub(crate) fn prepare(self, state: &mut TickState) -> bool {
        // A fresh source event supersedes its parked intent. If admission
        // still fails, before_insert parks the current slot/target instead.
        state.redstone_containers.waiting.remove(&key(self.source));
        for cell in cells(state, self.target) {
            if register_unless_sealed(state, cell) {
                continue;
            }
            // Pulses arrive here after their ingredient/slot preflight. A
            // hopper probes even when empty, to wake an adjacent hopper.
            if self.device == Device::Hopper && !hopper_can_push(state, self.source) {
                return false;
            }
            if loot::before_insert(state, cell, self) {
                return false;
            }
        }
        true
    }

    pub(crate) fn current(self, state: &TickState, cell: BlockPos) -> bool {
        let Some(block) = at(state, self.source) else {
            return false;
        };
        let Some(record) = state.block_entities.get(&key(self.source)) else {
            return false;
        };
        let face = match (self.device, block.block.id.path()) {
            (Device::Hopper, "hopper")
                if prop(block, "enabled") != Some("false")
                    && crate::redstone::power_at(state, self.source) == 0
                    && hopper_can_push(state, self.source) =>
            {
                prop(block, "facing").and_then(direction)
            }
            (Device::Dropper(index), "dropper")
                if record.slots.get(index).is_some_and(|s| !s.is_empty())
                    && can_debit(state, self.source, index) =>
            {
                prop(block, "facing").and_then(direction)
            }
            (Device::Crafter, "crafter") if crate::crafter::can_resume(state, self.source) => {
                prop(block, "orientation").map(crate::crafter::direction)
            }
            _ => return false,
        };
        face.and_then(|step| offset(self.source, step)) == Some(self.target)
            && matches!(
                kind(state, cell),
                Some("chest" | "trapped_chest" | "barrel")
            )
            && (cell == self.target || cells(state, self.target).contains(&cell))
    }

    pub(crate) fn defer(self, state: &mut TickState, cell: BlockPos) {
        state
            .redstone_containers
            .waiting
            .insert(key(self.source), (cell, self));
    }

    pub(crate) fn resume(self, state: &mut TickState) {
        state.redstone_containers.waiting.remove(&key(self.source));
        match self.device {
            Device::Hopper => {
                state.redstone_containers.sleeping.remove(&key(self.source));
            }
            Device::Crafter => schedule_cell(state, self.source, 1, 8),
            // The selected slot belongs to this edge, not the completion tick.
            Device::Dropper(index) => drop_into(state, self.source, self.target, index),
        }
    }
}

fn hopper_can_push(state: &TickState, source: BlockPos) -> bool {
    state
        .block_entities
        .get(&key(source))
        .is_some_and(|hopper| {
            hopper
                .slots
                .iter()
                .enumerate()
                .any(|(index, stack)| !stack.is_empty() && can_debit(state, source, index))
        })
}

/// The locate worker freed one slot. Skip obsolete intents, but never wake
/// every sleeping hopper or spin on a busy lane.
pub(crate) fn slot_released(state: &mut TickState) {
    while let Some((source, (cell, deposit))) = state.redstone_containers.waiting.pop_first() {
        if !deposit.current(state, cell) {
            continue;
        }
        if !loot::before_insert(state, cell, deposit) {
            deposit.resume(state);
        } else if state.redstone_containers.waiting.contains_key(&source)
            || state
                .maps
                .pending_loot
                .contains_key(&(state.dimension, [cell.x, cell.y, cell.z]))
        {
            break;
        }
    }
}

pub(super) fn drop_into(state: &mut TickState, pos: BlockPos, target: BlockPos, index: usize) {
    let deposit = Deposit {
        source: pos,
        target,
        device: Device::Dropper(index),
    };
    if !deposit.prepare(state) {
        return;
    }
    let travel = (target.x - pos.x, target.y - pos.y, target.z - pos.z);
    let moving = state.block_entities[&key(pos)].slots[index].clone();
    let Some((destination, slot)) = insertion_slot(state, target, &moving, travel) else {
        return;
    };
    let empty = state.block_entities[&key(destination)]
        .slots
        .iter()
        .all(ItemStack::is_empty);
    insert(state, destination, slot, &moving, 1);
    decrement_stack(
        &mut state
            .block_entities
            .get_mut(&key(pos))
            .expect("dropper custody")
            .slots[index],
    );
    if empty && kind(state, destination) == Some("hopper") {
        state
            .redstone_containers
            .set_cooldown(key(destination), 8, state.tick);
    }
    changed(state, pos);
    changed(state, destination);
    persist(state, pos);
    persist(state, destination);
}
