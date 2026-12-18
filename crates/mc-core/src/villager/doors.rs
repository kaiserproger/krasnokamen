//! Tick-owned interaction with `#mob_interactable_doors` (wooden and copper),
//! as vanilla `InteractWithDoor`: a door on the route is opened if closed and
//! remembered either way, so the villager
//! closes every door it passed through, whoever opened it, once no other
//! villager is in or approaching the doorway.
use super::VillagerState;
use crate::boundary::{BlockChange, BlockPos, ChangeSet};
use crate::entities::EntitySlot;
use crate::tick::TickState;
use crate::tick::navigation::interactable_door;
use mc_world::BlockStateId;

fn door(state: &TickState, pos: BlockPos) -> Option<(BlockPos, bool)> {
    let id = state.world.block_at(pos.x, pos.y, pos.z)?;
    if !interactable_door(&state.registry, id) {
        return None;
    }
    let block = state.registry.blocks.by_id(BlockStateId(id))?;
    let upper = block
        .properties
        .iter()
        .any(|(key, value)| key == "half" && value == "upper");
    let open = block
        .properties
        .iter()
        .any(|(key, value)| key == "open" && value == "true");
    Some((
        BlockPos {
            y: pos.y - i32::from(upper),
            ..pos
        },
        open,
    ))
}

fn set_open(state: &mut TickState, pos: BlockPos, open: bool, changes: &mut ChangeSet) {
    if door(state, pos).is_none_or(|(_, current)| current == open) {
        return;
    }
    if let Some(cells) = mc_placement::use_block(&state.registry.blocks, pos, 0.0, &|p| {
        state.world.block_at(p.x, p.y, p.z)
    }) {
        for (position, block) in cells {
            state
                .world
                .set_block(position.x, position.y, position.z, block);
            changes.blocks.push(BlockChange {
                position,
                state: block,
            });
        }
    }
}

fn needed_by_other(state: &TickState, opener: EntitySlot, lower: BlockPos) -> bool {
    let centre = [
        f64::from(lower.x) + 0.5,
        f64::from(lower.y),
        f64::from(lower.z) + 0.5,
    ];
    // Two path cells plus the waypoint arrival tolerance can span a chunk edge.
    super::brain::bodies_near(state, centre, 3.0, true).any(|other| {
        if other == opener {
            return false;
        }
        let body = state.entities.body(other);
        let Some(v) = state.entities.row(other).villager.as_ref() else {
            return false;
        };
        if !body.alive || v.conversion_time.is_some() {
            return false;
        }
        let p = state.entities.pos(other);
        let overlaps = (p[0] - centre[0]).abs() < 0.5 + body.half_width
            && (p[2] - centre[2]).abs() < 0.5 + body.half_width
            && p[1] < centre[1] + 2.0
            && p[1] + body.height > centre[1];
        overlaps
            || (!v.sleeping
                && v.route_owner != super::RouteOwner::Proposal
                && v.navigation_path.iter().rev().take(2).any(|cell| {
                    cell.x == lower.x && cell.z == lower.z && cell.y.abs_diff(lower.y) <= 1
                }))
    })
}

/// Arbitrate only the next doorway, not the entire route. Let anyone already
/// crossing leave first. Among entrants the nearest goes first, then lowest ID.
/// Yielding suppresses steering only: gravity, pushes and block collision stay on.
pub(super) fn yield_doorway(
    state: &TickState,
    slot: EntitySlot,
    v: &VillagerState,
    next: [f64; 3],
) -> bool {
    use crate::settlements::allocator::active;
    use crate::tick::navigation::{at, centre, distance};
    if v.opened_doors.is_empty() {
        return false;
    }
    let cell = at(next);
    if !v.opened_doors.contains(&cell) {
        return false;
    }
    let door = centre(cell);
    let here = state.entities.pos(slot);
    let inside = |p: [f64; 3], width: f64| {
        (p[0] - door[0]).abs() < 0.5 + width && (p[2] - door[2]).abs() < 0.5 + width
    };
    let body = state.entities.body(slot);
    if inside(here, body.half_width) {
        return false;
    }
    let priority = (distance(here, door), body.id);
    super::brain::bodies_near(state, door, 3.0, true).any(|other| {
        if other == slot || !active(state, other) {
            return false;
        }
        let resident = state.entities.row(other).villager.as_ref().unwrap();
        if resident.sleeping
            || resident.route_owner == super::RouteOwner::Proposal
            || resident.navigation_path.is_empty()
        {
            return false;
        }
        let p = state.entities.pos(other);
        let b = state.entities.body(other);
        p[1] < door[1] + 2.0
            && p[1] + b.height > door[1]
            && (inside(p, b.half_width)
                || (resident.navigation_path.last() == Some(&cell)
                    && (distance(p, door), b.id) < priority))
    })
}

fn wild_leaf(definition: &mc_world::BlockState) -> bool {
    definition.block.id.path().ends_with("_leaves")
        && definition
            .properties
            .iter()
            .any(|(key, value)| key == "persistent" && value == "false")
}

/// Clear wild foliage in the two approach columns of a nearby resident door.
/// Placed leaves have `persistent=true`; retained player edits are also vetoed.
/// Logs are not touched: baseline matching alone cannot distinguish a tree
/// trunk from an authored or player-built doorway.
/// For a possible stroll also return the nearest opening and its axis, so
/// picking a way out never needs another neighbourhood scan.
pub(super) fn clear_approaches(
    state: &mut TickState,
    slot: EntitySlot,
    may_stroll: bool,
    changes: &mut ChangeSet,
) -> Option<(BlockPos, [i32; 2])> {
    let resident = state.entities.row(slot).villager.as_ref().unwrap();
    let settlement = resident.settlement.filter(|_| !resident.sleeping)?;
    let origin = crate::tick::navigation::at(state.entities.pos(slot));
    // A lower half can be four cells away and one above or below. Its
    // approaches extend one farther horizontally and two higher. A stroll
    // still needs a doorway even when the entire area is free of leaves.
    // Earlier residents' unfolded edits are not in the section palettes.
    if state.world.overlay_is_empty()
        && !state.world.may_hold_matching_state_shared(
            (
                origin.x.saturating_sub(5),
                origin.y.saturating_sub(1),
                origin.z.saturating_sub(5),
            ),
            (
                origin.x.saturating_add(5),
                origin.y.saturating_add(3),
                origin.z.saturating_add(5),
            ),
            &Default::default(),
            |id| {
                if may_stroll {
                    interactable_door(&state.registry, id.0)
                } else {
                    state.registry.blocks.by_id(id).is_some_and(wild_leaf)
                }
            },
        )
    {
        return None;
    }
    let mut nearest = None;
    let mut best = i32::MAX;
    for dx in -4..=4 {
        for dy in -1..=1 {
            for dz in -4..=4 {
                let door_pos = BlockPos {
                    x: origin.x + dx,
                    y: origin.y + dy,
                    z: origin.z + dz,
                };
                let Some(id) = state.world.block_at(door_pos.x, door_pos.y, door_pos.z) else {
                    continue;
                };
                if !interactable_door(&state.registry, id) {
                    continue;
                }
                let Some(block) = state.registry.blocks.by_id(BlockStateId(id)) else {
                    continue;
                };
                if !block
                    .properties
                    .iter()
                    .any(|(key, value)| key == "half" && value == "lower")
                {
                    continue;
                }
                let facing = block
                    .properties
                    .iter()
                    .find(|(key, _)| key == "facing")
                    .map(|(_, value)| value.as_str());
                let (sx, sz) = match facing {
                    Some("north" | "south") => (0, 1),
                    Some("east" | "west") => (1, 0),
                    _ => continue,
                };
                if may_stroll {
                    let distance = dx * dx + dy * dy + dz * dz;
                    if distance < best {
                        nearest = Some((door_pos, [sx, sz]));
                        best = distance;
                    }
                }
                for sign in [-1, 1] {
                    for height in 0..=2 {
                        let at = [
                            door_pos.x + sx * sign,
                            door_pos.y + height,
                            door_pos.z + sz * sign,
                        ];
                        let Some(block) = state.world.block_at(at[0], at[1], at[2]) else {
                            continue;
                        };
                        let Some(definition) = state.registry.blocks.by_id(BlockStateId(block))
                        else {
                            continue;
                        };
                        if !wild_leaf(definition) || state.block_log.player_touched(at) {
                            continue;
                        }
                        let position = BlockPos {
                            x: at[0],
                            y: at[1],
                            z: at[2],
                        };
                        // Removing a wet leaf opens its own cell. The contained
                        // bucket stays there; no neighbouring cell is claimed.
                        let wet = definition.has_fluid();
                        if wet && !crate::fluids::hydro::active(state, position) {
                            continue;
                        }
                        let Ok(drops) = crate::settlements::forestry::roll(state, at, block) else {
                            continue;
                        };
                        if !drops.is_empty() {
                            let images = crate::plugin_structures::settlement_builds::source_images(
                                state, settlement,
                            );
                            let mut post: Vec<_> =
                                images.iter().map(|image| image.slots.clone()).collect();
                            if drops.iter().any(|stack| {
                                !crate::settlements::construction_crafting::add_stack(
                                    state, &mut post, stack,
                                )
                            }) {
                                continue;
                            }
                            let transfers = images
                                .into_iter()
                                .zip(post)
                                .filter_map(|(before, after)| {
                                    (before.slots != after).then_some(
                                        crate::settlements::inventory::Change { before, after },
                                    )
                                })
                                .collect();
                            if crate::settlements::inventory::commit(state, transfers).is_err() {
                                continue;
                            }
                        }
                        let after = if wet {
                            state.registry.states.water_levels[0]
                        } else {
                            state.registry.states.air
                        };
                        state.world.set_block(at[0], at[1], at[2], after);
                        changes.blocks.push(BlockChange {
                            position,
                            state: after,
                        });
                        if wet {
                            crate::fluids::schedule_around(state, position);
                        }
                    }
                }
            }
        }
    }
    nearest
}

pub(super) fn interact(
    state: &mut TickState,
    slot: EntitySlot,
    v: &mut VillagerState,
    changes: &mut ChangeSet,
) {
    let pos = state.entities.pos(slot);
    let walking = !v.sleeping && v.route_owner != super::RouteOwner::Proposal;
    if walking {
        // Look one step ahead as well: open before the collision box reaches
        // the door plane, not after physics has stopped against it.
        for index in 0..v.navigation_path.len().min(2) {
            let cell = v.navigation_path[v.navigation_path.len() - 1 - index];
            if (pos[0] - (f64::from(cell.x) + 0.5)).powi(2)
                + (pos[2] - (f64::from(cell.z) + 0.5)).powi(2)
                > 2.25
            {
                continue;
            }
            if let Some((lower, _)) = door(state, cell) {
                set_open(state, lower, true, changes);
                if !v.opened_doors.contains(&lower) {
                    v.opened_doors.push(lower);
                }
            }
        }
    }
    let width = state.entities.body(slot).half_width;
    v.opened_doors.retain(|&lower| {
        let Some((_, open)) = door(state, lower) else {
            return false;
        };
        if !open {
            return false;
        }
        // Do not swing the door into the villager while it occupies the cell.
        let in_door = (pos[0] - (f64::from(lower.x) + 0.5)).abs() < 0.5 + width
            && (pos[2] - (f64::from(lower.z) + 0.5)).abs() < 0.5 + width;
        let approaching = walking
            && v.navigation_path.iter().rev().take(2).any(|cell| {
                cell.x == lower.x && cell.z == lower.z && cell.y.abs_diff(lower.y) <= 1
            });
        if in_door || approaching || needed_by_other(state, slot, lower) {
            return true;
        }
        set_open(state, lower, false, changes);
        false
    });
}
