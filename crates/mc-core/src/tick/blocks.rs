//! Settled neighbor updates and native falling entities on the tick owner.
use crate::boundary::BlockPos;
use crate::tick::TickState;
use mc_domain::EntityId;
use mc_placement::ShapeRelevance;
use mc_plants::{
    chorus,
    neighbors::{horizontal, neighbours},
    rules::{bell_wall_update, detached_stem},
};

/// Keep each touched position at its last write, in publication order.
/// Duplicates in an earlier phase survive unless this phase replaced them.
/// The world itself has already observed every intermediate write.
pub(crate) fn finish_writes(writes: &mut Vec<(BlockPos, u32)>, start: usize) {
    let added = writes.len() - start;
    if added == 0 {
        return;
    }
    if added <= 8 {
        // In-place and allocation-free for the usual sparse tick. Only look
        // forward: compaction cannot overwrite an unexamined suffix entry.
        let mut out = 0;
        for i in 0..writes.len() {
            let pos = writes[i].0;
            if !writes[start.max(i + 1)..].iter().any(|&(p, _)| p == pos) {
                if out != i {
                    writes[out] = writes[i];
                }
                out += 1;
            }
        }
        writes.truncate(out);
        return;
    }
    let mut last = rustc_hash::FxHashMap::default();
    last.reserve(added);
    for (index, &(pos, _)) in writes.iter().enumerate().skip(start) {
        last.insert(pos, index);
    }
    let mut index = 0;
    writes.retain(|(pos, _)| {
        let keep = last.get(pos).is_none_or(|&latest| latest == index);
        index += 1;
        keep
    });
}

pub(crate) fn run(
    state: &mut TickState,
    writes: &mut Vec<(BlockPos, u32)>,
    spawned: &mut Vec<EntityId>,
    removed: &mut Vec<EntityId>,
) {
    crate::falling::run(state, writes, spawned, removed);
    settle_neighbors(state, writes, spawned);
    crate::falling::start(state, writes, spawned);
    crate::signs::invalidate(state, writes);
}

// Keep one immutable table per tick owner, never world observations. Its
// weak registry identity prevents a stale hit after a registry replacement.
thread_local! {
    static SHAPES: std::cell::Cell<Option<ShapeRelevance>> = const { std::cell::Cell::new(None) };
}

const SHAPE_SKIP_LIMIT: usize = 4096;

fn shape_snapshot(state: &TickState) -> (u64, u64, u64) {
    (
        state.world.revision_now(),
        state.world.active_revision(),
        state.world.resident_revision(),
    )
}

pub(crate) fn settle_neighbors(
    state: &mut TickState,
    writes: &mut Vec<(BlockPos, u32)>,
    spawned: &mut Vec<EntityId>,
) {
    // Keep the input prefix stable. All reactions append; only the final
    // compaction may replace an earlier entry, including repeated inputs.
    let start = writes.len();
    let table = (1..=SHAPE_SKIP_LIMIT).contains(&start).then(|| {
        SHAPES
            .take()
            .filter(|table| table.matches(&state.registry.blocks))
            .unwrap_or_else(|| ShapeRelevance::new(&state.registry.blocks))
    });
    let before = shape_snapshot(state);
    let mut guard = table.as_ref();
    for i in 0..start {
        let (pos, id) = writes[i];
        if let Some(shapes) = guard.filter(|shapes| shapes.is_inert(id)) {
            // Every overlay edit here appends a write, including soil and
            // lava reactions. Check before compaction can hide replacements.
            if !observe_neighbors(state, pos, writes, spawned, Some(shapes)) || writes.len() != start
            {
                guard = None;
            }
        } else {
            guard = None;
            neighbor_updates(state, pos, writes, spawned);
        }
    }
    let skip_shapes = start == 0
        || guard.is_some_and(|shapes| shapes.matches(&state.registry.blocks))
            && before == shape_snapshot(state);
    if table.is_some() {
        SHAPES.set(table);
    }
    // Do not replay a spent level over its fractional postimage when the
    // shape pass reapplies the block list.
    finish_writes(writes, start);
    // A proven empty shape pass still replays the ordered writes. Otherwise
    // a missing required read leaves the entire shape pass unapplied.
    if skip_shapes
        || mc_placement::shape_updates(&state.registry.blocks, writes, &|pos| {
            state.world.block_at(pos.x, pos.y, pos.z)
        })
        .is_some()
    {
        for (pos, block) in writes.iter() {
            state.world.set_block(pos.x, pos.y, pos.z, *block);
        }
    }
    crate::tick::pop_unsupported(state, writes, spawned);
}

/// Called for each settled block write; cascades through unsupported columns.
pub(crate) fn neighbor_updates(
    state: &mut TickState,
    changed: BlockPos,
    writes: &mut Vec<(BlockPos, u32)>,
    spawned: &mut Vec<EntityId>,
) {
    observe_neighbors(state, changed, writes, spawned, None);
}

fn observe_neighbors(
    state: &mut TickState,
    mut changed: BlockPos,
    writes: &mut Vec<(BlockPos, u32)>,
    spawned: &mut Vec<EntityId>,
    mut guard: Option<&ShapeRelevance>,
) -> bool {
    let mut pending = Vec::new();
    loop {
        let changed_id = state.world.block_at(changed.x, changed.y, changed.z);
        if let Some(id) = changed_id {
            crate::leaves::schedule(state, changed, id);
            crate::fluids::harden_lava(state, changed, id, writes);
        }
        for at in neighbours(changed).into_iter().chain(horizontal(BlockPos {
            y: changed.y + 1,
            ..changed
        })) {
            // The six faces cover all non-self shape candidates. Require
            // all ten direct reads to be known negatives, even early exits.
            let Some(id) = state.world.block_at(at.x, at.y, at.z) else {
                guard = None;
                continue;
            };
            guard = guard.filter(|shapes| shapes.is_inert(id));
            // Air and bare water have no attachment, crop or shape of their
            // own. Only skip the neighbour, never the change that woke it:
            // adjacent lava must still react. Waterlogged blocks are not water IDs.
            let states = &state.registry.states;
            if id == states.air || states.water_levels.contains(&id) {
                continue;
            }
            crate::leaves::schedule(state, at, id);
            if at.y < changed.y {
                crate::farming::soil::cover_changed(state, at, id, changed, writes);
            }
            if at.y <= changed.y
                && state.registry.states.lava_levels.contains(&id)
                && changed_id.is_some_and(|block| crate::fluids::contains_water(state, block))
                && crate::fluids::harden_lava(state, at, id, writes)
            {
                pending.push(at);
            } else if crate::farming::covered_farmland(state, at, id) {
                let dirt = state.registry.states.dirt;
                state.world.set_block(at.x, at.y, at.z, dirt);
                writes.push((at, dirt));
                pending.push(at);
            } else if !state.registry.plant_rules().can_stand(state, id, at) {
                if crate::plugin_player::protects_cell(state, at) {
                    continue;
                }
                // GrowingPlantBlock defers support loss by one tick per segment.
                if let Some(block) = state.registry.blocks.by_id(mc_world::BlockStateId(id))
                    && matches!(
                        block.block.id.path(),
                        "twisting_vines" | "twisting_vines_plant"
                    )
                {
                    if changed == (BlockPos { y: at.y - 1, ..at })
                        && !state.block_ticks.contains(at, &block.block.id, 0)
                    {
                        state
                            .block_ticks
                            .schedule(mc_world::ScheduledBlockTick::new(
                                at,
                                block.block.id.clone(),
                                crate::command_context::execution_tick(state).saturating_add(1),
                                0,
                            ));
                    }
                    continue;
                }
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
                writes.push((at, replacement));
                pending.push(at);
            } else if let Some(new) = bell_wall_update(&state.registry.blocks, state, at, id) {
                state.world.set_block(at.x, at.y, at.z, new);
                writes.push((at, new));
            } else if let Some(new) = detached_stem(&state.registry.blocks, state, at, id) {
                state.world.set_block(at.x, at.y, at.z, new);
                writes.push((at, new));
            } else if let Some(new) = chorus::connections(&state.registry.blocks, state, at, id) {
                state.world.set_block(at.x, at.y, at.z, new);
                writes.push((at, new));
            }
        }
        let Some(next) = pending.pop() else {
            return guard.is_some();
        };
        guard = None;
        changed = next;
    }
}
