//! Settled neighbor updates and native falling entities on the tick owner.
use crate::boundary::BlockPos;
use crate::tick::TickState;
use mc_domain::EntityId;
use mc_plants::{
    chorus,
    neighbors::{horizontal, neighbours},
    rules::{bell_wall_update, detached_stem},
};

pub(crate) fn run(
    state: &mut TickState,
    writes: &mut Vec<(BlockPos, u32)>,
    spawned: &mut Vec<EntityId>,
    removed: &mut Vec<EntityId>,
) {
    crate::falling::run(state, writes, spawned, removed);
    // Stair transitions also react to breaks, fluid wash and piston edits.
    // shape_updates stages its changes until all required reads succeed.
    if mc_placement::shape_updates(&state.registry.blocks, writes, &|pos| {
        state.world.block_at(pos.x, pos.y, pos.z)
    })
    .is_some()
    {
        for (pos, block) in writes.iter() {
            state.world.set_block(pos.x, pos.y, pos.z, *block);
        }
    }
    let settled: Vec<_> = writes.iter().map(|(pos, _)| *pos).collect();
    for pos in settled {
        neighbor_updates(state, pos, writes, spawned);
    }
    crate::tick::pop_unsupported(state, writes, spawned);
    crate::falling::start(state, writes, spawned);
    crate::signs::invalidate(state, writes);
}

/// Called for each settled block write; cascades through unsupported columns.
pub(crate) fn neighbor_updates(
    state: &mut TickState,
    changed: BlockPos,
    writes: &mut Vec<(BlockPos, u32)>,
    spawned: &mut Vec<EntityId>,
) {
    let mut pending = vec![changed];
    while let Some(changed) = pending.pop() {
        for at in neighbours(changed).into_iter().chain(horizontal(BlockPos {
            y: changed.y + 1,
            ..changed
        })) {
            let Some(id) = state.world.block_at(at.x, at.y, at.z) else {
                continue;
            };
            crate::leaves::schedule(state, at, id);
            if crate::farming::covered_farmland(state, at, id) {
                let dirt = state.registry.states.dirt;
                state.world.set_block(at.x, at.y, at.z, dirt);
                writes.retain(|(pos, _)| *pos != at);
                writes.push((at, dirt));
                pending.push(at);
            } else if !state.registry.plant_rules().can_stand(state, id, at) {
                if !state.pop_block_loot(at, id, spawned) {
                    continue;
                }
                let replacement = mc_placement::break_state(
                    &state.registry.blocks,
                    id,
                    state.registry.states.air,
                    state.registry.states.water_levels[0],
                );
                state.world.set_block(at.x, at.y, at.z, replacement);
                writes.retain(|(pos, _)| *pos != at);
                writes.push((at, replacement));
                pending.push(at);
            } else if let Some(new) = bell_wall_update(&state.registry.blocks, state, at, id) {
                state.world.set_block(at.x, at.y, at.z, new);
                writes.retain(|(pos, _)| *pos != at);
                writes.push((at, new));
            } else if let Some(new) = detached_stem(&state.registry.blocks, state, at, id) {
                state.world.set_block(at.x, at.y, at.z, new);
                writes.retain(|(pos, _)| *pos != at);
                writes.push((at, new));
            } else if let Some(new) = chorus::connections(&state.registry.blocks, state, at, id) {
                state.world.set_block(at.x, at.y, at.z, new);
                writes.retain(|(pos, _)| *pos != at);
                writes.push((at, new));
            }
        }
        if let Some(id) = state.world.block_at(changed.x, changed.y, changed.z) {
            crate::leaves::schedule(state, changed, id);
        }
    }
}
