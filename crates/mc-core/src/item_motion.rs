//! ItemEntity motion: retain launch momentum through air, fluids, and collision.

use crate::entities::EntitySlot;
use crate::tick::TickState;
use mc_data::ItemStack;
use mc_data::inventory_semantics_26_1_2::can_stack;
use mc_domain::EntityId;
use mc_physics::mth;
use mc_physics::{BlockCollisionBox, BlockMaterial, BlockSampler, EntityBody, Vec3};
use std::cell::Cell;
use std::hash::BuildHasher;

pub(crate) fn step<S: BlockSampler>(
    body: EntityBody,
    sampler: &S,
    no_gravity: bool,
    entity_tick: (EntityId, u64),
) -> EntityBody {
    let started = mc_item_perf::start();
    let body = step_untimed(body, sampler, no_gravity, entity_tick);
    mc_item_perf::finish(mc_item_perf::Part::Step, started);
    body
}

fn step_untimed<S: BlockSampler>(
    mut body: EntityBody,
    sampler: &S,
    no_gravity: bool,
    entity_tick: (EntityId, u64),
) -> EntityBody {
    let material = sampler.material_at(
        body.position.x.floor() as i32,
        (body.position.y + 0.1).floor() as i32,
        body.position.z.floor() as i32,
    );
    // ItemEntity.tick / setFluidMovement (26.1.2): velocities here are blocks/s.
    match material {
        BlockMaterial::Water | BlockMaterial::Lava => {
            let drag = if material == BlockMaterial::Water {
                0.99
            } else {
                0.95
            };
            body.velocity.x *= drag;
            body.velocity.z *= drag;
            if body.velocity.y < 0.06 * 20.0 {
                body.velocity.y += 0.0005 * 20.0;
            }
        }
        _ if !no_gravity => body.velocity.y -= 0.04 * 20.0,
        _ => {}
    }
    let requested = Vec3::new(
        body.velocity.x * mc_physics::TICK_SECONDS,
        body.velocity.y * mc_physics::TICK_SECONDS,
        body.velocity.z * mc_physics::TICK_SECONDS,
    );
    let collisions = ItemCollisionScan::new(sampler, body);
    let Some(resolved) = mc_physics::resolve_collision_displacement(
        &collisions,
        body.position,
        body.aabb,
        requested,
        body.on_ground,
        0.0,
    ) else {
        body.velocity = Vec3::ZERO;
        return body;
    };
    if collisions.embedded.get() {
        return escape_embedded(body, sampler, entity_tick);
    }
    body.position.x += resolved.delta.x;
    body.position.y += resolved.delta.y;
    body.position.z += resolved.delta.z;
    body.on_ground = resolved.grounded;
    let horizontal_drag = if body.on_ground { 0.6 * 0.98 } else { 0.98 };
    body.velocity.x = if (resolved.delta.x - requested.x).abs() > 1e-7 {
        0.0
    } else {
        body.velocity.x * horizontal_drag
    };
    body.velocity.y = if (resolved.delta.y - requested.y).abs() > 1e-7 {
        0.0
    } else {
        body.velocity.y * 0.98
    };
    body.velocity.z = if (resolved.delta.z - requested.z).abs() > 1e-7 {
        0.0
    } else {
        body.velocity.z * horizontal_drag
    };
    body
}

/// Observe the initial overlap in the existing swept shape scan, not a second
/// world query for every airborne item. Deflating the initial box distinguishes
/// resting on a block from starting the tick inside it (`ItemEntity.tick`).
struct ItemCollisionScan<'a, S> {
    sampler: &'a S,
    bounds: [f64; 6],
    embedded: Cell<bool>,
}

impl<'a, S> ItemCollisionScan<'a, S> {
    fn new(sampler: &'a S, body: EntityBody) -> Self {
        let Vec3 { x, y, z } = body.position;
        let width = body.aabb.half_width;
        Self {
            sampler,
            bounds: [
                x - width,
                y,
                z - width,
                x + width,
                y + body.aabb.height,
                z + width,
            ],
            embedded: Cell::new(false),
        }
    }
}

impl<S: BlockSampler> BlockSampler for ItemCollisionScan<'_, S> {
    fn material_at(&self, x: i32, y: i32, z: i32) -> BlockMaterial {
        self.sampler.material_at(x, y, z)
    }

    fn max_collision_box_y(&self) -> u8 {
        self.sampler.max_collision_box_y()
    }

    fn collision_boxes_at(&self, x: i32, y: i32, z: i32, emit: &mut dyn FnMut(BlockCollisionBox)) {
        self.sampler.collision_boxes_at(x, y, z, &mut |shape| {
            if !self.embedded.get() {
                let [x, y, z] = [f64::from(x), f64::from(y), f64::from(z)];
                let [x0, y0, z0, x1, y1, z1] = shape.as_blocks();
                self.embedded
                    .set(mc_physics::aabb_intersects_deflated_obstacle(
                        self.bounds,
                        [x + x0, y + y0, z + z0, x + x1, y + y1, z + z1],
                        1e-7,
                    ));
            }
            emit(shape);
        });
    }
}

fn escape_embedded(
    mut body: EntityBody,
    sampler: &impl BlockSampler,
    entity_tick: (EntityId, u64),
) -> EntityBody {
    let point = [
        body.position.x,
        body.position.y + body.aabb.height * 0.5,
        body.position.z,
    ];
    let cell = point.map(mth::floor_i32);
    let mut exit = (1, 1);
    let mut nearest = f64::INFINITY;
    // Stock 26.3 Entity.moveTowardsClosestSpace: north, south, west,
    // east, up; strict distance ordering, up if all five are full cubes.
    for (axis, sign) in [(2, -1), (2, 1), (0, -1), (0, 1), (1, 1)] {
        let offset = point[axis] - f64::from(cell[axis]);
        let distance = if sign > 0 { 1.0 - offset } else { offset };
        if distance >= nearest {
            continue;
        }
        let mut neighbour = cell;
        neighbour[axis] += sign;
        let [x, y, z] = neighbour;
        let mut full = false;
        sampler.collision_boxes_at(x, y, z, &mut |shape| {
            full |= shape == BlockCollisionBox::FULL_BLOCK;
        });
        if !full {
            nearest = distance;
            exit = (axis, sign);
        }
    }

    // Stock replaces the selected component with 0.1..0.3 blocks/tick
    // and keeps 75% of the two others, after gravity. Draw locally so
    // parallel worker scheduling cannot change the impulse.
    let bits = rustc_hash::FxBuildHasher.hash_one(entity_tick) >> 40;
    let unit = bits as f32 * (1.0 / (1u32 << 24) as f32);
    let speed = f64::from(0.1 + 0.2 * unit) / mc_physics::TICK_SECONDS;
    let mut velocity = [
        body.velocity.x * 0.75,
        body.velocity.y * 0.75,
        body.velocity.z * 0.75,
    ];
    velocity[exit.0] = f64::from(exit.1) * speed;
    let [x, y, z] = velocity;
    // Stock temporarily bypasses collision clipping to let the embedded
    // body traverse the obstructing face. The next tick rechecks overlap.
    body.position.x += x * mc_physics::TICK_SECONDS;
    body.position.y += y * mc_physics::TICK_SECONDS;
    body.position.z += z * mc_physics::TICK_SECONDS;
    body.velocity = Vec3::new(x * 0.98, y * 0.98, z * 0.98);
    body.on_ground = false;
    body
}

/// Vanilla `ItemEntity.mergeWithNeighbours`: every twentieth entity tick,
/// merge compatible item boxes expanded by `.5, 0, .5`. Returns how many
/// item entities the pass examined (zero off the cadence).
pub(crate) fn merge_neighbours(state: &mut TickState) -> usize {
    if mc_item_perf::enabled() {
        print_census(state);
    }
    if !state.tick.is_multiple_of(20) {
        return 0;
    }
    let profile = mc_item_perf::enabled();
    let gather_start = profile.then(std::time::Instant::now);
    let mut counters = (0u64, 0u64, 0u64);
    let mut slots = std::mem::take(&mut state.serial_entity_slots);
    slots.clear();
    slots.extend(state.entities.item_slots().filter(|slot| {
        let body = state.entities.body(*slot);
        body.alive
            && state
                .entities
                .row(*slot)
                .item
                .as_ref()
                .is_some_and(|item| item.count > 0)
    }));
    slots.sort_unstable_by_key(|slot| item_cell(state, *slot));
    // Merging never moves an item, so each cell is read once. Receivers run in
    // sorted cell order and a fixed neighbour offset keeps that order, so the
    // sorted run of each of the 27 neighbour cells only moves forward: one
    // cursor pair per offset replaces two binary searches per neighbour whose
    // every probe re-read a position (about 800 reads per item, a 160-180 ms
    // spike every twentieth tick at native-100 scale).
    let mut cells = std::mem::take(&mut state.item_merge_cells);
    cells.clear();
    cells.extend(slots.iter().map(|slot| item_cell(state, *slot)));
    let mut runs = [(0, 0); 27];
    let scan_start = profile.then(std::time::Instant::now);

    for (index, receiver) in slots.iter().copied().enumerate() {
        if !state.entities.body(receiver).alive {
            continue;
        }
        let position = state.entities.pos(receiver);
        let receiver_id = state.entities.body(receiver).id;
        let cell = cells[index];
        let mut receiver_changed = false;
        let mut neighbour = 0;
        for y in cell.1 - 1..=cell.1 + 1 {
            for z in cell.2 - 1..=cell.2 + 1 {
                for x in cell.0 - 1..=cell.0 + 1 {
                    let candidate_cell = (x, y, z);
                    let (start, end) = &mut runs[neighbour];
                    neighbour += 1;
                    while *start < cells.len() && cells[*start] < candidate_cell {
                        *start += 1;
                    }
                    while *end < cells.len() && cells[*end] <= candidate_cell {
                        *end += 1;
                    }
                    for source in slots[*start..*end].iter().copied() {
                        if source.0 <= receiver.0 || !state.entities.body(source).alive {
                            continue;
                        }
                        counters.0 += 1;
                        if !merge_boxes_overlap(
                            position,
                            state.entities.pos(source),
                            state.entities.body(receiver).half_width,
                            state.entities.body(receiver).height,
                            state.entities.body(source).half_width,
                            state.entities.body(source).height,
                        ) {
                            continue;
                        }
                        counters.1 += 1;
                        let Some((moved, pickup_delay, age, source_id)) =
                            merge_amount(state, receiver, source)
                        else {
                            continue;
                        };
                        counters.2 += 1;
                        {
                            let row = state.entities.row_mut(receiver);
                            let item = row.item.as_mut().unwrap();
                            item.count += moved;
                            item.stack.as_mut().unwrap().count += moved;
                            row.age = age;
                        }
                        let source_empty = {
                            let item = state.entities.row_mut(source).item.as_mut().unwrap();
                            item.count -= moved;
                            item.stack.as_mut().unwrap().count = item.count;
                            if item.count == 0 {
                                item.stack = Some(ItemStack::EMPTY);
                            }
                            item.count == 0
                        };
                        state.entities.body_mut(receiver).pickup_delay = pickup_delay;
                        receiver_changed = true;
                        if source_empty {
                            state.entities.body_mut(source).alive = false;
                            state.merge_consumed_items.insert(source);
                        } else {
                            let row = state.entities.row_mut(source);
                            std::sync::Arc::make_mut(&mut row.appearance).item =
                                row.item.as_ref().map(|item| item.full_stack());
                            state.appearance_changed.push(source_id);
                        }
                    }
                }
            }
        }
        if receiver_changed {
            let row = state.entities.row_mut(receiver);
            std::sync::Arc::make_mut(&mut row.appearance).item =
                row.item.as_ref().map(|item| item.full_stack());
            state.appearance_changed.push(receiver_id);
        }
    }
    let examined = slots.len();
    if let (Some(gather_start), Some(scan_start)) = (gather_start, scan_start) {
        mc_item_perf::print_merge(
            state.tick,
            state.dimension,
            &mc_item_perf::MergeScan {
                gather_sort: scan_start.duration_since(gather_start),
                scan: scan_start.elapsed(),
                examined,
                candidates: counters.0,
                overlapping: counters.1,
                merged: counters.2,
            },
        );
    }
    slots.clear();
    state.serial_entity_slots = slots;
    cells.clear();
    state.item_merge_cells = cells;
    examined
}

/// Resident item population for the `MC_CORE_PHASE_LOG` item census (diagnostic).
fn print_census(state: &TickState) {
    let census_start = std::time::Instant::now();
    let mut census = mc_item_perf::Census::default();
    for slot in state.entities.item_slots() {
        census.items += 1;
        let body = state.entities.body(slot);
        if !body.alive {
            continue;
        }
        census.alive += 1;
        census.ground += u64::from(state.entities.ground(slot));
        let v = state.entities.vel(slot);
        census.moving += u64::from(v[0] * v[0] + v[1] * v[1] + v[2] * v[2] > 1e-6);
        census.mature += u64::from(body.pickup_delay == 0);
        census.stack_count += state
            .entities
            .row(slot)
            .item
            .as_ref()
            .map_or(0, |item| u64::from(item.count.max(0) as u32));
    }
    if census.items > 0 || state.dimension == crate::dimensions::Dimension::Overworld {
        mc_item_perf::print_census(state.tick, state.dimension, &census, census_start.elapsed());
    }
}

fn item_cell(state: &TickState, slot: EntitySlot) -> (i32, i32, i32) {
    let pos = state.entities.pos(slot);
    (
        pos[0].floor() as i32,
        pos[1].floor() as i32,
        pos[2].floor() as i32,
    )
}

fn merge_boxes_overlap(
    a: [f64; 3],
    b: [f64; 3],
    a_half_width: f64,
    a_height: f64,
    b_half_width: f64,
    b_height: f64,
) -> bool {
    (a[0] - b[0]).abs() < a_half_width + b_half_width + 0.5
        && (a[2] - b[2]).abs() < a_half_width + b_half_width + 0.5
        && a[1] < b[1] + b_height
        && b[1] < a[1] + a_height
}

fn merge_amount(
    state: &TickState,
    receiver: EntitySlot,
    source: EntitySlot,
) -> Option<(i32, u32, u32, mc_domain::EntityId)> {
    let receiver_body = state.entities.body(receiver);
    let source_body = state.entities.body(source);
    // Vanilla `ItemEntity.isMergable`: neither an infinite pickup delay nor an
    // infinite lifetime takes part in a merge.
    let frozen = |slot: EntitySlot, body: &crate::entities::Body| {
        body.pickup_delay == crate::entities::PICKUP_DELAY_NEVER
            || state.entities.row(slot).age == crate::entities::ITEM_AGE_NEVER
    };
    if frozen(receiver, receiver_body) || frozen(source, source_body) {
        return None;
    }
    let receiver_item = state.entities.row(receiver).item.as_ref()?;
    let source_item = state.entities.row(source).item.as_ref()?;
    let receiver_stack = receiver_item.stack.as_ref()?;
    let source_stack = source_item.stack.as_ref()?;
    if receiver_item.count <= 0
        || source_item.count <= 0
        || !can_stack(receiver_stack, source_stack)
    {
        return None;
    }
    let moved = (state.registry.item_rules().max_stack(receiver_stack) - receiver_item.count)
        .min(source_item.count);
    (moved > 0).then_some((
        moved,
        receiver_body.pickup_delay.max(source_body.pickup_delay),
        state
            .entities
            .row(receiver)
            .age
            .min(state.entities.row(source).age),
        source_body.id,
    ))
}

pub(crate) fn throw_selected(
    state: &mut crate::tick::TickState,
    actor: mc_domain::EntityId,
    drops: &[mc_domain::EntityId],
) {
    let Some(actor_slot) = state.entities.slot_of(actor) else {
        return;
    };
    let mut pos = state.entities.pos(actor_slot);
    let rotation = state.entities.rot(actor_slot);
    let eye = crate::tick::player_eye_height(state.entities.row(actor_slot).appearance.pose);
    pos[1] += eye - 0.3;
    let yaw = f64::from(rotation[0]).to_radians();
    let pitch = f64::from(rotation[1]).to_radians();
    let velocity = [
        -f64::from(mth::sin(yaw)) * f64::from(mth::cos(pitch)) * 6.0,
        -f64::from(mth::sin(pitch)) * 6.0 + 2.0,
        f64::from(mth::cos(yaw)) * f64::from(mth::cos(pitch)) * 6.0,
    ];
    for id in drops {
        if let Some(slot) = state.entities.slot_of(*id) {
            state.entities.set_pos(slot, pos);
            state.entities.set_vel(slot, velocity);
            state.entities.body_mut(slot).pickup_delay = 40;
        }
    }
}

#[cfg(test)]
#[path = "item_merge_tests.rs"]
mod merge_tests;
