//! Pure, bounded plans over the tick owner's retained world.
use super::blocks::{HORIZONTAL, NEIGHBOURS, offset};
use mc_world::{BlockPos, BlockRegistry, BlockState, BlockStateId};
use std::collections::HashMap;

#[derive(Clone, Copy)]
pub(super) struct BlockEdit {
    pub pos: BlockPos,
    pub new_state: BlockStateId,
}
pub(super) trait BlockPlanningRead {
    fn get_cached_block(&self, pos: BlockPos) -> Option<BlockStateId>;
    fn emission(&self, source: BlockPos, target: BlockPos) -> u8;
    fn is_cable(&self, id: BlockStateId) -> bool;
    fn cable_power(&self, pos: BlockPos) -> u8;
    fn protection_allows(&self, pos: BlockPos) -> bool;
}
pub(super) fn block_state_property<'a>(state: &'a BlockState, key: &str) -> Option<&'a str> {
    super::prop(state, key)
}
pub(super) fn sibling_state_with_bool_property(
    blocks: &BlockRegistry,
    state: &BlockState,
    key: &str,
    value: bool,
) -> Option<BlockStateId> {
    super::sibling(blocks, state, key, if value { "true" } else { "false" })
}
pub(super) fn air_state_id(blocks: &BlockRegistry) -> BlockStateId {
    blocks
        .block(&mc_data::Identifier::parse("minecraft:air").expect("static identifier"))
        .expect("air registry")
        .default
}
pub(super) struct Settle<'a, R: BlockPlanningRead + ?Sized> {
    pub blocks: &'a BlockRegistry,
    read: &'a R,
    overlay: HashMap<BlockPos, BlockStateId>,
    edits: Vec<BlockEdit>,
}
impl<'a, R: BlockPlanningRead + ?Sized> Settle<'a, R> {
    pub fn new(blocks: &'a BlockRegistry, read: &'a R) -> Self {
        Self {
            blocks,
            read,
            overlay: HashMap::new(),
            edits: Vec::new(),
        }
    }
    pub fn block_at(&self, pos: BlockPos) -> Option<BlockStateId> {
        self.overlay
            .get(&pos)
            .copied()
            .or_else(|| self.read.get_cached_block(pos))
    }
    pub fn state_at(&self, pos: BlockPos) -> Option<&'a BlockState> {
        self.blocks.by_id(self.block_at(pos)?)
    }
    pub fn protection_allows(&self, pos: BlockPos) -> bool {
        self.block_at(pos).is_some() && self.read.protection_allows(pos)
    }
    pub fn plan(&mut self, pos: BlockPos, new_state: BlockStateId) -> bool {
        if self.block_at(pos) == Some(new_state) {
            return false;
        }
        self.overlay.insert(pos, new_state);
        if let Some(edit) = self.edits.iter_mut().find(|edit| edit.pos == pos) {
            edit.new_state = new_state;
        } else {
            self.edits.push(BlockEdit { pos, new_state });
        }
        true
    }
    pub fn into_edits(self) -> Vec<BlockEdit> {
        self.edits
    }
    fn dust(&self, pos: BlockPos) -> bool {
        self.state_at(pos)
            .is_some_and(|state| state.block.id.path() == "redstone_wire")
    }
    fn cable(&self, pos: BlockPos) -> bool {
        self.block_at(pos).is_some_and(|id| self.read.is_cable(id))
    }
    fn wire(&self, pos: BlockPos) -> bool {
        self.state_at(pos).is_some_and(|block| {
            self.read.is_cable(block.id) || matches!(block.block.id.path(), "redstone_wire")
        })
    }
    fn stored_power(&self, pos: BlockPos) -> u8 {
        if self.cable(pos) {
            self.read.cable_power(pos)
        } else {
            self.state_at(pos)
                .and_then(|s| super::prop(s, "power")?.parse().ok())
                .unwrap_or(0)
        }
    }
    fn conductor(&self, pos: BlockPos) -> bool {
        self.state_at(pos).is_some_and(super::conducts)
    }
    fn neighbours(&self, pos: BlockPos) -> impl Iterator<Item = BlockPos> {
        let mut out = [None; 10];
        if self.cable(pos) {
            for (slot, d) in out.iter_mut().zip(NEIGHBOURS) {
                *slot = offset(pos, d).filter(|&p| self.wire(p));
            }
            return out.into_iter().flatten();
        }
        for (slot, dy) in out[8..].iter_mut().zip([-1, 1]) {
            *slot = offset(pos, (0, dy, 0)).filter(|&p| self.cable(p));
        }
        for (index, (_, d)) in HORIZONTAL.into_iter().enumerate() {
            let Some(side) = offset(pos, d) else {
                continue;
            };
            if self.wire(side) {
                out[index * 2] = Some(side);
            }
            if self.conductor(side)
                && offset(pos, (0, 1, 0)).is_some_and(|above| !self.conductor(above))
            {
                if let Some(up) = offset(side, (0, 1, 0))
                    && self.dust(up)
                {
                    out[index * 2 + 1] = Some(up);
                }
            } else if !self.conductor(side)
                && let Some(down) = offset(side, (0, -1, 0))
                && self.dust(down)
            {
                out[index * 2 + 1] = Some(down);
            }
        }
        out.into_iter().flatten()
    }
    /// Dust and carrier wires share a budget and one solve. Only external
    /// emitters and the deferred boundary seed it, never old interior power.
    pub fn wire_component(
        &mut self,
        start: BlockPos,
        pass: &mut super::WirePass,
    ) -> (Vec<BlockPos>, Vec<(BlockPos, u8)>) {
        let mut cells = vec![start];
        let mut index = HashMap::from([(start, 0)]);
        let mut levels = Vec::new();
        let mut edges = Vec::new();
        while levels.len() < cells.len() && levels.len() < pass.remaining {
            let i = levels.len();
            let pos = cells[i];
            let mut level = NEIGHBOURS
                .into_iter()
                .filter_map(|d| offset(pos, d))
                .filter(|&n| !self.wire(n))
                .map(|n| self.read.emission(n, pos))
                .max()
                .unwrap_or(0);
            for n in self.neighbours(pos) {
                if !pass.settled.contains(&n) {
                    let j = *index.entry(n).or_insert_with(|| {
                        cells.push(n);
                        cells.len() - 1
                    });
                    if j < pass.remaining {
                        edges.push((i, j));
                        continue;
                    }
                }
                level = level.max(self.stored_power(n).saturating_sub(1));
            }
            levels.push(level);
        }
        // Each positive path has at most fourteen wire-to-wire hops. Resolve
        // world lookups once above; relaxation touches only compact indices.
        for _ in 1..15 {
            let mut changed = false;
            for &(i, j) in &edges {
                let incoming = levels[j].saturating_sub(1);
                if incoming > levels[i] {
                    levels[i] = incoming;
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        let frontier = cells.split_off(levels.len());
        pass.remaining -= cells.len();
        let mut cables = Vec::new();
        for (&p, level) in cells.iter().zip(levels) {
            let Some(state) = self.state_at(p) else {
                continue;
            };
            if self.read.is_cable(state.id) {
                if self.read.cable_power(p) != level {
                    cables.push((p, level));
                }
                continue;
            }
            let mut props = state.properties.clone();
            for (key, value) in &mut props {
                if key == "power" {
                    *value = level.to_string();
                    continue;
                }
                if let Some((_, d)) = HORIZONTAL.iter().find(|(name, _)| name == key) {
                    let Some(n) = offset(p, *d) else {
                        continue;
                    };
                    let shape = if self.wire(n)
                        || self
                            .state_at(n)
                            .is_some_and(|s| super::signal::connects(s, *d))
                    {
                        "side"
                    } else if self.conductor(n)
                        && offset(p, (0, 1, 0)).is_some_and(|above| !self.conductor(above))
                        && offset(n, (0, 1, 0)).is_some_and(|up| self.dust(up))
                    {
                        "up"
                    } else if !self.conductor(n)
                        && offset(n, (0, -1, 0)).is_some_and(|down| self.dust(down))
                    {
                        "side"
                    } else {
                        "none"
                    };
                    *value = shape.into();
                }
            }
            let mut connected = [false; 4];
            for (index, (name, _)) in HORIZONTAL.iter().enumerate() {
                connected[index] = props
                    .iter()
                    .any(|(key, value)| key == name && value != "none");
            }
            let count = connected.iter().filter(|connected| **connected).count();
            if count <= 1 {
                for (index, (name, _)) in HORIZONTAL.iter().enumerate() {
                    if (count == 0 || connected[index ^ 1])
                        && let Some((_, value)) = props.iter_mut().find(|(key, _)| key == name)
                    {
                        *value = "side".into();
                    }
                }
            }
            if let Some(new) = self.blocks.by_name_and_props(&state.block.id, &props) {
                self.plan(p, new);
            }
        }
        pass.settled.extend(cells);
        (frontier, cables)
    }
}
