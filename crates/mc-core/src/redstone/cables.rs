//! Carrier states encode facing, never power. Keep only derived levels and the
//! cross-column contacts needed to wake either end on residency transitions.
use super::{ChunkPos, NEIGHBOURS, TickState, at, blocks::HORIZONTAL, offset, wake_consumer};
use mc_world::BlockPos;
use std::collections::{HashMap, HashSet};

#[derive(Default)]
pub(super) struct CablePower {
    columns: HashMap<ChunkPos, Column>,
}

#[derive(Default)]
struct Column {
    powered: HashMap<BlockPos, u8>,
    contacts: HashSet<(BlockPos, BlockPos)>,
}

fn column(pos: BlockPos) -> ChunkPos {
    ChunkPos {
        x: pos.x.div_euclid(16),
        z: pos.z.div_euclid(16),
    }
}

fn across(pos: BlockPos) -> impl Iterator<Item = BlockPos> {
    HORIZONTAL
        .into_iter()
        .filter_map(move |(_, d)| offset(pos, d))
        .filter(move |&other| column(other) != column(pos))
}

impl CablePower {
    pub(super) fn level(&self, pos: BlockPos) -> u8 {
        self.columns
            .get(&column(pos))
            .and_then(|col| col.powered.get(&pos))
            .copied()
            .unwrap_or(0)
    }

    pub(super) fn register_border(&mut self, pos: BlockPos) {
        for other in across(pos) {
            self.columns
                .entry(column(pos))
                .or_default()
                .contacts
                .insert((pos, other));
        }
    }

    pub(super) fn remove(&mut self, pos: BlockPos) {
        if let Some(col) = self.columns.get_mut(&column(pos)) {
            col.powered.remove(&pos);
            for other in across(pos) {
                col.contacts.remove(&(pos, other));
            }
        }
    }

    pub(super) fn boundary(&self, cp: ChunkPos, updates: &mut Vec<BlockPos>) {
        if self.columns.is_empty() {
            return;
        }
        for (_, (dx, _, dz)) in HORIZONTAL {
            let adjacent = ChunkPos {
                x: cp.x + dx,
                z: cp.z + dz,
            };
            if let Some(col) = self.columns.get(&adjacent) {
                for &(wire, other) in &col.contacts {
                    if column(other) == cp {
                        updates.extend([wire, other]);
                    }
                }
            }
        }
    }

    pub(super) fn evict(&mut self, cp: ChunkPos, updates: &mut Vec<BlockPos>) {
        if let Some(col) = self.columns.remove(&cp) {
            updates.extend(col.contacts.into_iter().map(|(_, other)| other));
        }
        self.boundary(cp, updates);
    }
}

pub(super) fn notify(state: &mut TickState, pos: BlockPos) {
    crate::command_blocks::changed(state, pos);
    wake_consumer(state, pos);
}

pub(super) fn publish(state: &mut TickState, changes: Vec<(BlockPos, u8)>) {
    // Publish the whole solve before any synchronous consumer samples it.
    for &(pos, level) in &changes {
        let col = state
            .redstone
            .cables
            .columns
            .entry(column(pos))
            .or_default();
        if level == 0 {
            col.powered.remove(&pos);
        } else {
            col.powered.insert(pos, level);
        }
    }
    for (pos, _) in changes {
        wake_outputs(state, pos);
    }
}

pub(super) fn wake_outputs(state: &mut TickState, pos: BlockPos) {
    for other in NEIGHBOURS.into_iter().filter_map(|d| offset(pos, d)) {
        // Wires are handled by the shared solve and its deferred frontier.
        if at(state, other).is_some_and(|b| {
            !state.registry.carrier_blocks.redstone_conductor(b.id.0)
                && !matches!(b.block.id.path(), "redstone_wire")
        }) {
            notify(state, other);
        }
    }
}
