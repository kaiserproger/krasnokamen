//! Physical farm access and the lifetime of a single navigation result.
use super::{FARM_REACH, PERIOD, Progress, harvest};
use crate::boundary::{BlockPos, ChangeSet, ChunkPos};
use crate::entities::EntitySlot;
use crate::settlements::allocator;
use crate::tick::{TickState, navigation};
use crate::villager::{RouteOwner, VillagerState, mining};

/// The last position sampled on a completed approach, or the lower bound for
/// its replacement sweep. Nothing here survives the villager journal image.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(super) enum Evidence {
    #[default]
    None,
    Position([f64; 3]),
    Rejected {
        crop: BlockPos,
        revision: u64,
    },
}

impl Progress {
    pub(super) fn release(&mut self) {
        self.target = None;
        self.route_found = None;
        self.evidence = Evidence::None;
    }

    pub(super) fn resume_after(&mut self, state: &TickState) -> Option<BlockPos> {
        let Evidence::Rejected { crop, revision } = self.evidence else {
            return None;
        };
        let x = crop.x.div_euclid(16);
        let z = crop.z.div_euclid(16);
        // Do not rewind a large sweep for unrelated changes across the world.
        if state.world.villager_route_revision(x, z) != revision
            || state
                .world
                .pending_villager_route_chunks()
                .contains(&ChunkPos { x, z })
            || !state.world.is_active(x, z)
        {
            self.evidence = Evidence::None;
            self.cursor = 0;
            return None;
        }
        Some(crop)
    }
}

fn stand(state: &TickState, slot: EntitySlot, cell: BlockPos) -> Option<[f64; 3]> {
    if !state
        .world
        .is_active(cell.x.div_euclid(16), cell.z.div_euclid(16))
    {
        return None;
    }
    let body = state.entities.body(slot);
    navigation::standing(
        &state.world,
        &state.registry,
        cell,
        body.half_width,
        body.height,
    )
}

fn clear(state: &TickState, slot: EntitySlot, point: [f64; 3], crop: BlockPos) -> bool {
    let body = state.entities.body(slot);
    // Standing alone permits wading. A work stance requires a dry, clear
    // body and the same unobstructed interaction ray as the worker router.
    navigation::clear_body(
        &state.world,
        &state.registry,
        point,
        body.half_width,
        body.height,
    ) && navigation::interaction_clear(&state.world, &state.registry, point, crop)
}

/// Local feasibility only. Try the crop itself first (ordinary open fields),
/// then nearby supports. No route search or path budget belongs to the sweep.
pub(super) fn has_stand(state: &TickState, slot: EntitySlot, crop: BlockPos) -> bool {
    let centre = navigation::centre(crop);
    const OFFSETS: [i32; 5] = [0, 1, -1, 2, -2];
    for dx in OFFSETS {
        for dz in OFFSETS {
            // Mask the five possible foot rows in OFFSETS order. A stand
            // in row +2 may rest on a fractional block, but row -2 is at
            // least two below. At the horizontal reach limit only dy=0 fits.
            let mut rows: u8 = match dx * dx + dz * dz {
                0 => 0b11111,
                1 | 2 => 0b01111,
                4 => 0b00001,
                _ => continue,
            };
            while rows != 0 {
                let dy = OFFSETS[rows.trailing_zeros() as usize];
                rows &= rows - 1;
                let cell = BlockPos {
                    x: crop.x + dx,
                    y: crop.y + dy,
                    z: crop.z + dz,
                };
                if let Some(point) = stand(state, slot, cell)
                    && navigation::distance(point, centre) <= FARM_REACH * FARM_REACH
                    && clear(state, slot, point, crop)
                {
                    return true;
                }
            }
        }
    }
    false
}

pub(super) fn can_work(state: &TickState, slot: EntitySlot, crop: BlockPos) -> bool {
    let pos = state.entities.pos(slot);
    stand(state, slot, navigation::at(pos))
        .is_some_and(|point| point[1] == pos[1] || state.entities.ground(slot))
        && clear(state, slot, pos, crop)
}

pub(super) fn observe(
    state: &mut TickState,
    slot: EntitySlot,
    v: &mut VillagerState,
    target: BlockPos,
    crop: (u32, i32, u32),
    changes: &mut ChangeSet,
) {
    if v.navigation_target != Some(target) || v.route_owner != RouteOwner::Directed {
        v.harvest_progress.route_found = None;
        v.harvest_progress.evidence = Evidence::None;
    }
    if state.tick < v.harvest_at {
        return;
    }
    if mining::near(state, slot, target, FARM_REACH) && can_work(state, slot, target) {
        v.harvest_at = state.tick + PERIOD;
        // Inventory and delivery constraints say nothing about accessibility.
        v.harvest_progress.route_found = None;
        v.harvest_progress.evidence = Evidence::None;
        if harvest(state, slot, v, changes, target, crop) {
            v.harvest_progress.release();
        }
        return;
    }
    if blocked(state, slot, v) {
        // Spend this deadline on one slice of the replacement sweep.
        v.harvest_progress.target = None;
        v.harvest_progress.evidence = Evidence::Rejected {
            crop: target,
            revision: state
                .world
                .villager_route_revision(target.x.div_euclid(16), target.z.div_euclid(16)),
        };
    } else {
        v.harvest_at = state.tick + PERIOD;
    }
}

fn blocked(state: &TickState, slot: EntitySlot, v: &mut VillagerState) -> bool {
    // Consume each completed search at most once. Missing quota, a retained
    // prefix, and the time spent following a long route are not failures.
    let Some(found) = v.harvest_progress.route_found.take() else {
        return false;
    };
    if allocator::route_changed(state, v) {
        v.harvest_progress.evidence = Evidence::None;
        return false;
    }
    if !found {
        return true;
    }
    // A successful proximity route can still stop outside actual reach.
    // Require two completed searches a work period apart at the same spot.
    let pos = state.entities.pos(slot);
    let previous = std::mem::replace(&mut v.harvest_progress.evidence, Evidence::Position(pos));
    matches!(previous, Evidence::Position(last) if last == pos)
}
