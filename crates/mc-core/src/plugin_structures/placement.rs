//! The material transaction and the physical build share one admission.
use super::*;
use crate::fluids::{Fluid, hydro};
use crate::tick::displacement::{Receiver, apply_displacement, reserve_with};

impl Cell {
    pub(super) fn image(&self) -> (BlockPos, u32) {
        let [x, y, z] = self.at;
        (BlockPos { x, y, z }, self.state)
    }
}

pub(super) struct Placement {
    pub(super) receivers: Vec<Receiver>,
    pub(super) retired_noop: BTreeSet<[i32; 3]>,
}

/// Read the world again at the serial commit, even after a successful preview
/// or haul. A film can arrive or a receiver can fill without any ID changing.
pub(super) fn plan(
    state: &TickState,
    ledger: &Ledger,
    record: &Structure,
    bounds: ScriptWorldBounds,
    cells: &[Cell],
) -> Result<Placement, Failure> {
    let mut receivers = Vec::new();
    let mut retired_noop = BTreeSet::new();
    let mut batch = Vec::new();
    let allowed = |pos: BlockPos| {
        let at = [pos.x, pos.y, pos.z];
        let surveyed = (0..3).all(|i| (bounds.min[i]..=bounds.max[i]).contains(&at[i]));
        match record.settlement {
            None => surveyed,
            Some(id) => {
                portions::inside(state, id, at)
                    || (surveyed && !crate::settlements::forestry::vetoed(state, at))
            }
        }
    };
    let definition = |id| {
        state
            .registry
            .blocks
            .by_id(mc_world::BlockStateId(id))
            .ok_or(Failure::InvalidRequest)
    };
    for cell in cells {
        let image @ (pos, proposed) = cell.image();
        let current = state
            .world
            .block_at(pos.x, pos.y, pos.z)
            .ok_or(Failure::Unloaded)?;
        if state
            .block_entities
            .get(&(pos.x, pos.y, pos.z))
            .is_some_and(|block| block.slots.iter().any(|stack| !stack.is_empty()))
        {
            return Err(Failure::Blocked);
        }
        // Retirement and free paving can only rewrite existing soil. Neither
        // a skipped cell nor an air-to-air clear expels a film it still owns.
        if record.settlement.is_some()
            && settlement_builds::soil_work_noop(state, ledger, record, cell, current)
        {
            retired_noop.insert(cell.at);
            continue;
        }
        let new = definition(proposed)?;
        let name = new.block.id.path();
        if new.has_fluid() {
            // A slab or plant item does not pay for a second, hidden bucket.
            // Village blueprints pay for an actual source with a full bucket.
            let material = match name {
                "water" if proposed == state.registry.states.water_levels[0] => {
                    "minecraft:water_bucket"
                }
                "lava" if proposed == state.registry.states.lava_levels[0] => {
                    "minecraft:lava_bucket"
                }
                _ => return Err(Failure::Blocked),
            };
            if cell.resource.as_deref() != Some(material)
                || cell.quantity != 1
                || !hydro::active(state, pos)
            {
                return Err(Failure::Blocked);
            }
        } else if matches!(name, "water_cauldron" | "lava_cauldron" | "frosted_ice")
            || (matches!(name, "ice" | "wet_sponge")
                && cell.resource.as_deref() != Some(new.block.id.as_str()))
        {
            return Err(Failure::Blocked);
        } else if current == proposed && !matches!(name, "ice" | "wet_sponge") {
            continue;
        }
        let old = definition(current)?;
        let (kind, q) = if let Some(stock) = state.world.hydro.cells.get(pos) {
            (stock.kind, stock.q)
        } else if old.has_fluid() {
            match crate::fluids::fluid_at(&state.registry.states, current) {
                Some((kind, level)) => (kind, hydro::nominal(level)),
                // A waterlogged carrier gives up the water, not its normal drop.
                None => (Fluid::Water, hydro::BUCKET),
            }
        } else if matches!(
            old.block.id.path(),
            "water_cauldron" | "lava_cauldron" | "ice" | "frosted_ice" | "wet_sponge"
        ) {
            // A generic placement has no guaranteed custody for this content.
            return Err(Failure::Blocked);
        } else {
            continue;
        };
        if !allowed(pos) {
            return Err(Failure::Blocked);
        }
        // Exclude the entire portion, even its dry cells and no-ops. Don't
        // allocate a second copy of a dry build or of a one-cell village step.
        let images = if cells.len() == 1 {
            std::slice::from_ref(&image)
        } else {
            if batch.is_empty() {
                batch = cells.iter().map(Cell::image).collect();
            }
            batch.as_slice()
        };
        reserve_with(state, None, images, (pos, kind, q), &mut receivers, allowed)
            .ok_or(Failure::Blocked)?;
    }
    if cells.len() + receivers.len() > mc_script::precommit::MAX_PRECOMMIT_BUILD_EDITS {
        return Err(Failure::Capacity);
    }
    Ok(Placement {
        receivers,
        retired_noop,
    })
}

impl Placement {
    pub(super) fn apply(self, target: &mut TickState, cells: &[Cell]) {
        for cell in cells {
            if self.retired_noop.contains(&cell.at) {
                continue;
            }
            let (pos, block) = cell.image();
            crate::block_entity_defaults::accepted_placement(target, pos, block);
            target.world.set_block(pos.x, pos.y, pos.z, block);
            crate::block_entity_defaults::after_blocks(target, &[(pos, block)]);
            target.plugin_block_writes.push((pos, block));
        }
        if !self.receivers.is_empty() {
            let mut writes = std::mem::take(&mut target.plugin_block_writes);
            apply_displacement(target, self.receivers, &mut writes);
            target.plugin_block_writes = writes;
        }
    }
}
