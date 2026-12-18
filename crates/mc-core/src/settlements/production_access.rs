//! Production uses the villager's collision, interaction and walking rules.
//! A navigation target never authorizes an inventory transfer.
use super::{BlockPos, Job, TickState, park};
use crate::entities::EntitySlot;
use crate::settlements::allocator;
use crate::tick::navigation;
use crate::tick_budget::{Budget, Consumer};

const REACH_SQ: f64 = 2.5 * 2.5;

fn block([x, y, z]: [i32; 3]) -> BlockPos {
    BlockPos { x, y, z }
}

pub(super) fn distance(pos: [f64; 3], at: [i32; 3]) -> f64 {
    navigation::distance(pos, navigation::centre(block(at)))
}

fn clear(world: &TickState, pos: [f64; 3], at: [i32; 3]) -> bool {
    navigation::interaction_clear(&world.world, &world.registry, pos, block(at))
}

/// Only for adjacent candidates, never unbounded command coordinates.
fn stand(
    world: &TickState,
    slot: EntitySlot,
    cell: [i32; 3],
    target: [i32; 3],
) -> Option<[f64; 3]> {
    let body = world.entities.body(slot);
    let pos = navigation::standing(
        &world.world,
        &world.registry,
        block(cell),
        body.half_width,
        body.height,
    )?;
    clear(world, pos, target).then_some(pos)
}

pub(super) fn valid_post(
    world: &TickState,
    slot: EntitySlot,
    station: [i32; 3],
    post: [i32; 3],
) -> bool {
    station[1] == post[1]
        && station[0]
            .abs_diff(post[0])
            .max(station[2].abs_diff(post[2]))
            == 1
        && stand(world, slot, post, station).is_some()
}

/// One-shot admission, not part of the recurring job tick. Use the same
/// exact goal and door profile as the brain, with a bounded planning budget.
pub(super) fn walks_to(world: &TickState, slot: EntitySlot, post: [i32; 3]) -> bool {
    // A station may have been placed at the worker's feet since the last
    // brain tick. Never route from inside it or mutate the body on admission.
    let start = crate::villager::brain::recovery_position(world, slot)
        .unwrap_or_else(|| world.entities.pos(slot));
    let target = block(post);
    let from = navigation::at(start);
    if from == target {
        return true;
    }
    let (horizontal, vertical) = allocator::route_bounds(from, target);
    let body = world.entities.body(slot);
    let mut ctx = navigation::RouteCtx {
        world: &world.world,
        registry: &world.registry,
        dimension: world.dimension,
        consumer: Consumer::Allocator,
        budget: &mut Budget::default(),
    };
    ctx.admit()
        && allocator::find_path_ctx(
            &mut ctx,
            &mut navigation::RouteScratch::default(),
            start,
            target,
            body.half_width,
            body.height,
            &mut Vec::new(),
            true,
            horizontal,
            vertical,
            usize::MAX,
        )
}

pub(super) fn reached_station(world: &TickState, slot: EntitySlot, job: &Job) -> bool {
    let pos = world.entities.pos(slot);
    distance(pos, job.stand_at) <= REACH_SQ
        && distance(pos, job.station) <= REACH_SQ
        && clear(world, pos, job.station)
}

/// Only consider containers with transferable stock or available space. Keep
/// a blocked approach distinct from a missing item or a full warehouse.
#[derive(Default)]
pub(super) struct StorageRoute {
    blocked: bool,
    walk: Option<([i32; 3], f64)>,
}

impl StorageRoute {
    pub(super) fn has_destination(&self) -> bool {
        self.walk.is_some()
    }

    pub(super) fn reached(&mut self, world: &TickState, slot: EntitySlot, chest: [i32; 3]) -> bool {
        let pos = world.entities.pos(slot);
        let range = distance(pos, chest);
        if range <= REACH_SQ && clear(world, pos, chest) {
            return true;
        }
        self.blocked = true;
        if self.walk.is_none_or(|(_, nearest)| range < nearest)
            && let Some(at) = supply_stand(world, slot, chest)
        {
            self.walk = Some((at, range));
        }
        false
    }

    pub(super) fn wait(self, job: &mut Job, retry: u64, missing: &str, waiting: &str) -> bool {
        job.fetch_at = self.walk.map(|(at, _)| at);
        park(job, if self.blocked { waiting } else { missing }, retry)
    }
}

fn supply_stand(world: &TickState, slot: EntitySlot, chest: [i32; 3]) -> Option<[i32; 3]> {
    let pos = world.entities.pos(slot);
    let mut best = None;
    for dy in [0, 1, -1] {
        for (dx, dz) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
            let cell = [chest[0] + dx, chest[1] + dy, chest[2] + dz];
            let Some(point) = stand(world, slot, cell, chest) else {
                continue;
            };
            let distance = navigation::distance(point, pos);
            if best.is_none_or(|(_, nearest)| distance < nearest) {
                best = Some((cell, distance));
            }
        }
    }
    best.map(|(at, _)| at)
}
