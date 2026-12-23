//! Villager schedules and owner-thread transactions. Constants follow the local
//! 26.1.2 villager brain, population, gossip, and village-defense oracle modules.
use super::{RouteOwner, VillagerState};
use crate::boundary::{BlockPos, ChangeSet, ChunkPos, EntityEvent};
use crate::entities::{EntityKind, EntitySlot};
#[cfg(test)]
use crate::registry::CoreRegistry;
use crate::settlements::allocator::{
    self, JOB_SITE_REACH_SQUARED, PICKUP_REACH, POI_REFRESH_CHUNKS_PER_TICK, Poi, PoiCache,
    PoiKind, active, capture_route, free_bed, poi_kind, route_changed, threat_range,
};
use crate::tick::navigation::{self, at, centre, distance, standing};
use crate::tick::{TickSampler, TickState};
#[cfg(test)]
use crate::tick_budget::DECISIONS_PER_TICK;
use crate::tick_budget::{Consumer, Kind};
use mc_data::ItemStack;
use mc_domain::EntityId;
use mc_physics::mth;
use mc_villager::{Activity, Gossip, VillagerProfession as Profession};
#[cfg(test)]
use rustc_hash::FxHashSet;
use std::cmp::Reverse;
mod motion;
mod poi_cache;
pub(crate) use motion::*;
mod social;
pub(crate) use social::*;

/// Ticks over which scheduled activity switches are spread per villager.
/// Fixed (once 600 on hosts with <= 2 CPUs, 200 otherwise) so the same inputs
/// produce the same world regardless of the host's core count.
const SCHEDULE_WINDOW: u64 = 200;
/// Vanilla `SleepInBed.COOLDOWN_AFTER_BEING_WOKEN`: a woken villager does not
/// lie down again for this many ticks (`LAST_WOKEN`; here the last tick asleep).
const WAKE_COOLDOWN: u64 = 100;

// Full decisions spend the global tick allowance shared with settlement
// allocation and other dimensions; the brain never refills it locally.

// Only the ignored all-brains profile enables these timers. Release servers
// compile the expression itself, with no measurement fields or clock reads.
macro_rules! decision_phase {
    ($cache:expr, $index:expr, $body:expr) => {{
        #[cfg(test)]
        let started = $cache.measure_decisions.then(std::time::Instant::now);
        let value = $body;
        #[cfg(test)]
        if let Some(started) = started {
            $cache.decision_current[$index] += started.elapsed().as_nanos();
            $cache.decision_calls[$index] += 1;
        }
        value
    }};
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct BrainCadence {
    period: u64,
    next: u64,
    was_busy: bool,
}

#[cfg(test)]
#[derive(Debug, Default)]
pub(crate) struct ExecutionTrace {
    expected: Vec<EntityId>,
    actual: Vec<EntityId>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct ResidentBrain {
    id: EntityId,
    chunk: ChunkPos,
    active: bool,
    near: bool,
    activity: Activity,
    profession: Profession,
    baby_until: u64,
    wake_at: u64,
    search_due: u64,
    panic_until: u64,
    protected_until: u64,
    hurt_at: Option<u64>,
    wake: bool,
    reactive: bool,
    motion: bool,
    clock_changes: bool,
    claims: [Option<BlockPos>; 3],
    cadence: BrainCadence,
    rank: usize,
    due_at: u64,
    due_version: u64,
    ready_band: Option<usize>,
    counted_near: bool,
    schedule_due: u64,
    last_full: u64,
    courtship_due: bool,
}

impl ResidentBrain {
    fn read(state: &TickState, slot: EntitySlot) -> Self {
        let body = state.entities.body(slot);
        let row = state.entities.row(slot);
        let pos = state.entities.pos(slot);
        let chunk = ChunkPos {
            x: (pos[0].floor() as i32).div_euclid(16),
            z: (pos[2].floor() as i32).div_euclid(16),
        };
        let loaded = state.world.is_active(chunk.x, chunk.z);
        let mut brain = Self {
            id: body.id,
            chunk,
            active: false,
            near: false,
            activity: Activity::Idle,
            profession: Profession::None,
            baby_until: 0,
            wake_at: u64::MAX,
            search_due: u64::MAX,
            panic_until: 0,
            protected_until: 0,
            hurt_at: body.hurt_at(),
            wake: false,
            reactive: false,
            motion: false,
            clock_changes: false,
            claims: [None; 3],
            cadence: BrainCadence::default(),
            rank: 0,
            due_at: u64::MAX,
            due_version: 0,
            ready_band: None,
            counted_near: false,
            schedule_due: u64::MAX,
            last_full: state.tick,
            courtship_due: false,
        };
        let Some(v) = row.villager.as_ref() else {
            return brain;
        };
        brain.active = loaded && active(state, slot);
        brain.activity = v.activity;
        brain.profession = v.data.profession;
        // This is a no-op proof, not deferred clock projection: every clock
        // which can change still advances through the shared projection now.
        brain.clock_changes =
            v.age != 0 || v.sleeping || matches!(v.activity, Activity::Work | Activity::Panic);
        if v.age < 0 {
            brain.baby_until = state.tick.saturating_add(u64::from(v.age.unsigned_abs()));
        }
        brain.wake_at = v.last_gossip_decay.saturating_add(24_000);
        if v.age != 0 {
            brain.wake_at = brain.wake_at.min(
                state
                    .tick
                    .saturating_add(u64::from(v.age.unsigned_abs()).saturating_sub(1)),
            );
        } else if body.height < 1.0 {
            brain.wake_at = state.tick;
        }
        if v.navigation_target.is_some() {
            brain.wake_at = brain.wake_at.min(v.navigation_repath_at);
        }
        brain.panic_until = v.panic_until;
        brain.protected_until = v
            .panic_until
            .max(body.hurt_at().map_or(0, |at| at.saturating_add(100)));
        brain.reactive = v.partner.is_some() || !v.navigation_path.is_empty();
        brain.motion = !v.opened_doors.is_empty()
            || (!v.sleeping
                && (!state.entities.ground(slot)
                    || state.entities.vel(slot) != [0.0; 3]
                    || state.entities.horizontal_impulse(slot) != [0.0; 2]
                    || !v.navigation_path.is_empty()));
        if body.alive && v.conversion_time.is_none() {
            let dimension = state.dimension.name();
            brain.claims = [
                v.home.filter(|_| v.home_dimension == dimension),
                v.job_site.filter(|_| v.job_site_dimension == dimension),
                v.meeting_point
                    .filter(|_| v.meeting_point_dimension == dimension),
            ];
        }
        brain
    }
}

fn player_chunk_distance(players: &[(i32, i32)], cell: (i32, i32)) -> i32 {
    players
        .iter()
        .map(|&(x, z)| cell.0.abs_diff(x).max(cell.1.abs_diff(z)))
        .min()
        .unwrap_or(i32::MAX as u32)
        .min(i32::MAX as u32) as i32
}

fn brain_period(previous: u64, chunks: i32) -> u64 {
    // Retain a ring one chunk beyond its outer boundary; promote immediately
    // at the inner boundary. A player moving on an edge cannot flap the LOD.
    match previous {
        1 if chunks <= 3 => 1,
        2 if (3..=5).contains(&chunks) => 2,
        4 if (5..=7).contains(&chunks) => 4,
        16 if (7..=9).contains(&chunks) => 16,
        32 if chunks > 8 => 32,
        _ => match chunks {
            0..=2 => 1,
            3..=4 => 2,
            5..=6 => 4,
            7..=8 => 16,
            _ => 32,
        },
    }
}

#[derive(Clone, Copy, Default)]
struct FoodItem {
    points: u8,
    farmer_pickup: bool,
}

pub(crate) fn food_points_for_name(name: &str) -> u8 {
    match name {
        "bread" => 4,
        "carrot" | "potato" | "beetroot" => 1,
        _ => 0,
    }
}

#[derive(Default)]
pub(crate) struct FoodTable {
    items: std::sync::Weak<mc_data::items::ItemRegistry>,
    entries: Vec<FoodItem>,
}

impl FoodTable {
    pub(crate) fn refresh(&mut self, items: &std::sync::Arc<mc_data::items::ItemRegistry>) {
        if self.items.as_ptr() == std::sync::Arc::as_ptr(items) {
            return;
        }
        self.entries.clear();
        for (_, id) in items.iter() {
            // The reverse map is authoritative, including duplicate protocol IDs.
            let name = items.name_of(id).expect("registered item has a name");
            let points = food_points_for_name(name.path());
            let farmer_pickup = matches!(name.path(), "wheat" | "wheat_seeds" | "beetroot_seeds");
            if points == 0 && !farmer_pickup {
                continue;
            }
            let index = id as usize;
            if self.entries.len() <= index {
                self.entries.resize(index + 1, FoodItem::default());
            }
            self.entries[index] = FoodItem {
                points,
                farmer_pickup,
            };
        }
        // Keeping a weak reference prevents allocation reuse and makes
        // Arc::make_mut extensions acquire a new registry generation.
        self.items = std::sync::Arc::downgrade(items);
    }
}

pub(super) fn bodies_near(
    state: &TickState,
    pos: [f64; 3],
    radius: f64,
    residents_only: bool,
) -> impl Iterator<Item = EntitySlot> + '_ {
    let min_x = ((pos[0] - radius).floor() as i32).div_euclid(16);
    let max_x = ((pos[0] + radius).floor() as i32).div_euclid(16);
    let min_z = ((pos[2] - radius).floor() as i32).div_euclid(16);
    let max_z = ((pos[2] + radius).floor() as i32).div_euclid(16);
    (min_x..=max_x).flat_map(move |x| {
        (min_z..=max_z).flat_map(move |z| {
            let chunk = ChunkPos { x, z };
            let villagers = state.entities.villager_chunks().get(&chunk);
            let sensors = if residents_only {
                None
            } else {
                state.entities.brain_sensor_chunks().get(&chunk)
            };
            villagers
                .into_iter()
                .chain(sensors)
                .flat_map(|ids| ids.iter().copied())
                .filter_map(|id| state.entities.slot_of(id))
        })
    })
}

fn roofed(state: &TickState, pos: BlockPos) -> bool {
    allocator::roofed(&state.world, &state.registry, pos)
}

/// Vanilla `stopSleeping`: the woken body takes its standing size on a free
/// cell beside the bed.
fn stand_up(state: &mut TickState, slot: EntitySlot, baby: bool) {
    // Vanilla `LivingEntity#getDefaultDimensions` from the type's own blueprint
    // (a baby is exactly half), the same source summon and recovery write.
    let EntityKind::Mob { type_id } = state.entities.body(slot).kind else {
        return;
    };
    let Some(blueprint) = state.registry.blueprint(type_id) else {
        return;
    };
    let (width, height) = mc_blueprint::blueprint_dimensions(blueprint, baby, false);
    state.entities.set_half_width(slot, width);
    state.entities.body_mut(slot).height = height;
    let cell = at(state.entities.pos(slot));
    // A sleeping body rests at bed.y + 0.6875, which `at` rounds up to
    // bed.y + 1; the stand-up cells beside the bed sit at bed level, so
    // search one block down first, then the rounded cell itself.
    for dy in [-1, 0] {
        for (dx, dz) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
            if let Some(p) = standing(
                &state.world,
                &state.registry,
                BlockPos {
                    x: cell.x + dx,
                    y: cell.y + dy,
                    z: cell.z + dz,
                },
                width,
                height,
            ) {
                state.entities.set_pos(slot, p);
                return;
            }
        }
    }
}

/// Vanilla `BedBlock.kickVillagerOutOfBed`: wake the villager asleep in the
/// bed whose head is `head`. `false` when none sleeps there.
pub(crate) fn kick_out_of_bed(state: &mut TickState, head: BlockPos) -> bool {
    let chunk = ChunkPos {
        x: head.x.div_euclid(16),
        z: head.z.div_euclid(16),
    };
    let dimension = state.dimension.name();
    let Some(slot) = state
        .entities
        .villager_chunks()
        .get(&chunk)
        .into_iter()
        .flatten()
        .filter_map(|&id| state.entities.slot_of(id))
        .find(|&slot| {
            state.entities.row(slot).villager.as_ref().is_some_and(|v| {
                v.sleeping && v.home == Some(head) && v.home_dimension == dimension
            })
        })
    else {
        return false;
    };
    let tick = state.tick;
    let v = state.entities.row_mut(slot).villager.as_mut().unwrap();
    v.sleeping = false;
    v.last_slept = Some(tick);
    let baby = v.age < 0;
    stand_up(state, slot, baby);
    super::sync_appearance(state, slot);
    true
}

/// A roofed bottom stair beside the villager with body room above it (a stair
/// under a low ceiling or inside a wall is not a seat).
fn stair_seat(state: &TickState, slot: EntitySlot) -> Option<(BlockPos, [f64; 3])> {
    let origin = at(state.entities.pos(slot));
    let body = state.entities.body(slot);
    for dx in -1..=1 {
        for dz in -1..=1 {
            for dy in -1..=0 {
                let seat = BlockPos {
                    x: origin.x + dx,
                    y: origin.y + dy,
                    z: origin.z + dz,
                };
                let Some(block) = state
                    .world
                    .block_at(seat.x, seat.y, seat.z)
                    .and_then(|id| state.registry.blocks.by_id(mc_world::BlockStateId(id)))
                else {
                    continue;
                };
                if block.block.id.path().ends_with("_stairs")
                    && block
                        .properties
                        .iter()
                        .any(|(key, value)| key == "half" && value == "bottom")
                    && roofed(state, seat)
                    && let Some(position) = standing(
                        &state.world,
                        &state.registry,
                        BlockPos {
                            y: seat.y + 1,
                            ..seat
                        },
                        body.half_width,
                        body.height,
                    )
                {
                    return Some((seat, position));
                }
            }
        }
    }
    None
}

fn night_shelter(
    state: &mut TickState,
    cache: &mut PoiCache,
    slot: EntitySlot,
    v: &mut VillagerState,
    pos: [f64; 3],
) -> (Option<BlockPos>, bool) {
    let Some(record) = v.settlement.and_then(|id| state.settlements.get(id)) else {
        return (None, true);
    };
    let body = state.entities.body(slot);
    let (width, height) = (body.half_width, body.height);
    let mut candidates = std::mem::take(&mut cache.candidates);
    candidates.clear();
    for poi in cache.chunks.values().flat_map(|chunk| &chunk.pois) {
        let bed = poi.pos;
        if poi.kind != PoiKind::Home
            || !record.contains([bed.x, bed.y, bed.z])
            || !roofed(state, bed)
        {
            continue;
        }
        let mut cells = [bed; 17];
        let mut count = 1;
        let mut next = 0;
        while next < count && count < cells.len() {
            let origin = cells[next];
            next += 1;
            for (dx, dz) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                let target = BlockPos {
                    x: origin.x + dx,
                    y: bed.y,
                    z: origin.z + dz,
                };
                if cells[..count].contains(&target)
                    || !roofed(state, target)
                    || standing(&state.world, &state.registry, target, width, height).is_none()
                {
                    continue;
                }
                cells[count] = target;
                count += 1;
                let reserved = cache.residents.iter().copied().any(|other| {
                    other != slot
                        && state
                            .entities
                            .row(other)
                            .villager
                            .as_ref()
                            .is_some_and(|resident| {
                                resident.navigation_target == Some(target)
                                    || at(state.entities.pos(other)) == target
                            })
                });
                let doorway = state
                    .world
                    .block_at(target.x, target.y, target.z)
                    .and_then(|id| state.registry.blocks.by_id(mc_world::BlockStateId(id)))
                    .is_some_and(|block| block.block.id.path().ends_with("_door"));
                if !reserved && !doorway {
                    if v.navigation_target == Some(target) {
                        cache.candidates = candidates;
                        return (Some(target), true);
                    }
                    candidates.push((
                        distance(pos, centre(bed)),
                        Poi {
                            pos: target,
                            kind: PoiKind::Home,
                        },
                    ));
                }
                if count == cells.len() {
                    break;
                }
            }
        }
    }
    candidates.sort_unstable_by(|a, b| {
        a.0.total_cmp(&b.0)
            .then_with(|| (a.1.pos.x, a.1.pos.y, a.1.pos.z).cmp(&(b.1.pos.x, b.1.pos.y, b.1.pos.z)))
    });
    let mut path = std::mem::take(&mut cache.candidate_path);
    let mut selected = None;
    for &(_, poi) in &candidates {
        if !cache.spend_path(state, Consumer::Brain) {
            break;
        }
        let (horizontal, vertical) = allocator::route_bounds(at(pos), poi.pos);
        crate::tick::solid_contact::prepare_route_players(state, slot, pos, width, horizontal);
        let mut ctx = navigation::RouteCtx {
            world: &state.world,
            registry: &state.registry,
            dimension: state.dimension,
            consumer: Consumer::Brain,
            budget: &mut state.tick_budget,
        };
        if allocator::find_path_ctx(
            &mut ctx,
            &mut state.route_scratch,
            pos,
            poi.pos,
            width,
            height,
            &mut path,
            true,
            horizontal,
            vertical,
            usize::MAX,
        ) {
            std::mem::swap(&mut path, &mut v.navigation_path);
            v.navigation_target = Some(poi.pos);
            v.navigation_repath_at = state.tick + 40;
            capture_route(state, v, pos, true);
            selected = Some(poi.pos);
            break;
        }
    }
    path.clear();
    cache.candidate_path = path;
    candidates.clear();
    cache.candidates = candidates;
    (selected, true)
}

pub(super) fn schedule(age: i32, profession: Profession, day_time: i64) -> Activity {
    let time = day_time.rem_euclid(24_000);
    if profession == Profession::Soldier && age >= 0 {
        return Activity::Work;
    }
    if profession == Profession::Nitwit && age >= 0 {
        return if !(2_000..14_000).contains(&time) {
            Activity::Rest
        } else {
            Activity::Idle
        };
    }
    if age < 0 {
        match time {
            0..=9 | 12_000.. => Activity::Rest,
            3_000..=5_999 | 10_000..=11_999 => Activity::Play,
            _ => Activity::Idle,
        }
    } else {
        match time {
            0..=9 | 12_000.. => Activity::Rest,
            2_000..=8_999 => Activity::Work,
            9_000..=10_999 => Activity::Meet,
            _ => Activity::Idle,
        }
    }
}

fn clear_step(state: &TickState, begin: [f64; 3], end: [f64; 3], width: f64, height: f64) -> bool {
    // A jump needs headroom over the starting column; a drop crosses the
    // edge horizontally before falling. Keep A* and short strolls identical.
    let travel_y = begin[1].max(end[1]);
    navigation::clear_body_for_route(
        &(state).world,
        &(state).registry,
        [begin[0], travel_y, begin[2]],
        width,
        height,
        true,
    ) && navigation::clear_body_for_route(
        &(state).world,
        &(state).registry,
        [
            (begin[0] + end[0]) * 0.5,
            travel_y,
            (begin[2] + end[2]) * 0.5,
        ],
        width,
        height,
        true,
    )
}

/// Vanilla `VillageBoundRandomStroll`: inside the village (within one chunk
/// section of a village POI section) a strolling resident steps at random;
/// outside it walks back toward the village. The resident's own POIs (meeting
/// point, home, job site) stand in for vanilla's POI-section village. Sections
/// compare horizontally only, so a resident in a mine below them still
/// strolls instead of standing still. `random` is the in-village step, at most
/// 6 blocks (Manhattan); the step home is as long. Without any POI the stroll
/// is random, as in vanilla away from villages.
fn village_bound_stroll(
    origin: BlockPos,
    random: (i32, i32),
    anchors: [Option<BlockPos>; 3],
) -> BlockPos {
    let section = |pos: BlockPos| (pos.x >> 4, pos.z >> 4);
    let (sx, sz) = section(origin);
    let mut nearest: Option<(BlockPos, u32)> = None;
    for anchor in anchors.into_iter().flatten() {
        let (ax, az) = section(anchor);
        if sx.abs_diff(ax) <= 1 && sz.abs_diff(az) <= 1 {
            nearest = None;
            break;
        }
        let far = origin.x.abs_diff(anchor.x) + origin.z.abs_diff(anchor.z);
        if nearest.is_none_or(|(_, best)| far < best) {
            nearest = Some((anchor, far));
        }
    }
    let (dx, dz) = match nearest {
        // Outside the village: at least one section away, so `far` > 6.
        Some((anchor, far)) => (
            (i64::from(anchor.x - origin.x) * 6 / i64::from(far)) as i32,
            (i64::from(anchor.z - origin.z) * 6 / i64::from(far)) as i32,
        ),
        None => random,
    };
    BlockPos {
        x: origin.x + dx,
        y: origin.y,
        z: origin.z + dz,
    }
}

/// Only replace an unassigned stroll. A door can face either way and its
/// doorstep can be under an eave, so compare the two sides one cell farther
/// out. A gate or interior door with no clear outside is not an exit.
fn doorway_stroll(
    state: &TickState,
    slot: EntitySlot,
    origin: BlockPos,
    (door, [dx, dz]): (BlockPos, [i32; 2]),
    mut stroll: BlockPos,
) -> (BlockPos, bool) {
    let point = |along: i32, across: i32| BlockPos {
        x: door.x + dx * along + dz * across,
        z: door.z + dz * along - dx * across,
        ..door
    };
    let sign = match (roofed(state, point(-2, 0)), roofed(state, point(2, 0))) {
        (true, false) => 1,
        (false, true) => -1,
        _ => return (stroll, false),
    };
    let outward = |p: BlockPos| sign * ((p.x - door.x) * dx + (p.z - door.z) * dz);
    let lateral = |p: BlockPos| (p.x - door.x) * dz - (p.z - door.z) * dx;
    let side = outward(origin);
    if side >= 2 {
        // Don't pick the porch or a path back inside on the next stroll.
        if outward(stroll) < 2 && lateral(stroll).abs() <= 2 {
            if dx != 0 {
                stroll.x = origin.x;
            } else {
                stroll.z = origin.z;
            }
        }
        return (stroll, false);
    }
    if (side >= 0 && lateral(origin).abs() > 2) || (side < 0 && !roofed(state, origin)) {
        return (stroll, false);
    }
    let body = state.entities.body(slot);
    // Separate the destinations as well as the passage through the doorway.
    // Only a real walkable, active, dry landing can replace the random stroll.
    let offset = body.id.0.rem_euclid(5) - 2;
    for across in [offset, 0] {
        let target = point(sign * 3, across);
        if state
            .world
            .is_active(target.x.div_euclid(16), target.z.div_euclid(16))
            && let Some(p) = standing(
                &state.world,
                &state.registry,
                target,
                body.half_width,
                body.height,
            )
            && state
                .world
                .block_at(target.x, p[1].floor() as i32, target.z)
                .is_some_and(|id| {
                    state.registry.materials.classify(id) != mc_physics::BlockMaterial::Water
                })
        {
            return (target, side <= 0);
        }
    }
    (stroll, false)
}

fn can_work_at(state: &TickState, pos: [f64; 3], job: BlockPos) -> bool {
    distance(pos, centre(job)) <= JOB_SITE_REACH_SQUARED
        && navigation::interaction_clear(&state.world, &state.registry, pos, job)
}

fn wander_to(
    state: &mut TickState,
    slot: EntitySlot,
    v: &mut VillagerState,
    target: Option<BlockPos>,
    scheduled: Activity,
) {
    let pos = state.entities.pos(slot);
    let mut unchanged = false;
    if let Some(target) = target {
        let new_target = v.route_owner != RouteOwner::Stroll || v.navigation_target != Some(target);
        let due = state.tick >= v.navigation_repath_at;
        unchanged = !v.navigation_path.is_empty() && !route_changed(state, v);
        // Failed/exhausted strolls keep their deadline, even when an unknown
        // neighboring chunk would otherwise report invalidation every tick.
        if new_target || due || (!v.navigation_path.is_empty() && !unchanged) {
            let body = state.entities.body(slot);
            let (width, height) = (body.half_width, body.height);
            let start = at(pos);
            let work_site = v.job_site.filter(|_| {
                v.activity == Activity::Work && v.job_site_dimension == state.dimension.name()
            });
            let mut cell = start;
            let nx = start.x.abs_diff(target.x);
            let nz = start.z.abs_diff(target.z);
            let mut walked_x = 0;
            let mut walked_z = 0;
            v.navigation_path.clear();
            if nx.saturating_add(nz) <= 6 {
                while cell.x != target.x || cell.z != target.z {
                    // Cardinal rasterization of the straight segment: never
                    // cut a diagonal corner or search around an obstruction.
                    let along_x = walked_z == nz
                        || (walked_x < nx && (2 * walked_x + 1) * nz <= (2 * walked_z + 1) * nx);
                    let (dx, dz) = if along_x {
                        walked_x += 1;
                        ((target.x - cell.x).signum(), 0)
                    } else {
                        walked_z += 1;
                        (0, (target.z - cell.z).signum())
                    };
                    let begin = navigation::standing_for_route(
                        &(state).world,
                        &(state).registry,
                        cell,
                        width,
                        height,
                        true,
                    )
                    .unwrap_or_else(|| centre(cell));
                    let next = [0, 1, -1, -2, -3].into_iter().find_map(|dy| {
                        let next = BlockPos {
                            x: cell.x + dx,
                            y: cell.y + dy,
                            z: cell.z + dz,
                        };
                        if !state
                            .world
                            .is_active(next.x.div_euclid(16), next.z.div_euclid(16))
                        {
                            return None;
                        }
                        let end = navigation::standing_for_route(
                            &(state).world,
                            &(state).registry,
                            next,
                            width,
                            height,
                            true,
                        )?;
                        // LandRandomPos rejects water. A short land stroll
                        // must not inherit the work router's wading/floating
                        // permission and descend into a roofed village well.
                        let foot = state
                            .world
                            .block_at(next.x, end[1].floor() as i32, next.z)?;
                        if state.registry.materials.classify(foot)
                            == mc_physics::BlockMaterial::Water
                        {
                            return None;
                        }
                        // Don't plan a stroll that the next work decision must undo.
                        if work_site.is_some_and(|job| !can_work_at(state, end, job)) {
                            return None;
                        }
                        clear_step(state, begin, end, width, height).then_some(next)
                    });
                    let Some(next) = next else {
                        // An incomplete stroll must not move toward the wall.
                        v.navigation_path.clear();
                        break;
                    };
                    v.navigation_path.push(next);
                    cell = next;
                }
            }
            let already_there = start.x == target.x && start.z == target.z;
            v.navigation_path.reverse();
            v.navigation_target = Some(target);
            if new_target || due {
                // A stroll that needs no step is complete immediately. The
                // forty-tick retry belongs only to a blocked route.
                v.navigation_repath_at = if already_there && v.navigation_path.is_empty() {
                    state.tick
                } else {
                    state.tick + 40
                };
            }
            capture_route(state, v, pos, true);
            v.route_owner = RouteOwner::Stroll;
            if already_there && v.navigation_path.is_empty() {
                v.completed_stroll();
            }
            v.navigation_search_failed = false;
            unchanged = !route_changed(state, v);
        }
    } else {
        v.navigation_path.clear();
        v.navigation_target = None;
        v.navigation_chunks.clear();
    }
    move_committed_with_route(state, slot, v, scheduled, unchanged);
}

fn nearest_threat(
    cache: &PoiCache,
    pos: [f64; 3],
    visible: impl Fn([f64; 3]) -> bool,
) -> Option<[f64; 3]> {
    let range = cache.threat_max_range;
    let min_x = ((pos[0] - range).floor() as i32).div_euclid(16);
    let max_x = ((pos[0] + range).floor() as i32).div_euclid(16);
    let min_z = ((pos[2] - range).floor() as i32).div_euclid(16);
    let max_z = ((pos[2] + range).floor() as i32).div_euclid(16);
    let mut best = None;
    for &index in (min_x..=max_x)
        .flat_map(|x| (min_z..=max_z).map(move |z| (x, z)))
        .filter_map(|chunk| cache.threat_chunks.get(&chunk))
        .flatten()
    {
        let (at, range) = cache.threats[index];
        let d = distance(pos, at);
        // Only visible candidates tighten the bound. At equal distance the
        // original sensor index, not chunk traversal order, breaks the tie.
        if d <= range * range
            && best.as_ref().is_none_or(|(best_d, best_index, _)| {
                d.total_cmp(best_d)
                    .then_with(|| index.cmp(best_index))
                    .is_lt()
            })
            && visible(at)
        {
            best = Some((d, index, at));
        }
    }
    best.map(|(_, _, at)| at)
}
/// Where the brain will start walking after resolving a block overlap.
/// Route admission can project this same position without moving the resident.
/// Unloaded cells do not authorize relocation; candidates are bounded to two
/// blocks and must have the navigator's normal supported standing clearance.
/// A suffocating block at eye height is vanilla's in-wall case: the resident
/// takes suffocation damage there and is not moved; only geometry that cannot
/// suffocate (stairs, slabs) is recovered from.
pub(crate) fn recovery_position(state: &TickState, slot: EntitySlot) -> Option<[f64; 3]> {
    if state.entities.row(slot).villager.as_ref()?.sleeping {
        return None;
    }
    let pos = state.entities.pos(slot);
    let body = state.entities.body(slot);
    let kind = body.kind;
    let width = body.half_width;
    let height = body.height;
    let pose = state.entities.row(slot).appearance.pose;
    let embedded = {
        let reader = state.world.physics_reader();
        let bounds = [
            pos[0] - width,
            pos[1],
            pos[2] - width,
            pos[0] + width,
            pos[1] + height,
            pos[2] + width,
        ];
        let mut embedded = false;
        let feet = bounds[1].floor() as i32;
        for x in bounds[0].floor() as i32..=bounds[3].floor() as i32 {
            for y in (feet - 1)..=bounds[4].floor() as i32 {
                for z in bounds[2].floor() as i32..=bounds[5].floor() as i32 {
                    let id = reader.resident_block_at(x, y, z)?;
                    let shapes = state.registry.collision_boxes.get(id as usize)?;
                    // An ordinary support ends at or below the feet. Fences
                    // and partial shapes still need the exact overlap test.
                    if shapes.is_empty()
                        || (y < feet
                            && shapes.as_ref() == [mc_physics::BlockCollisionBox::FULL_BLOCK])
                    {
                        continue;
                    }
                    for shape in shapes.iter() {
                        let b = shape.as_blocks();
                        let obstacle = [
                            f64::from(x) + b[0],
                            f64::from(y) + b[1],
                            f64::from(z) + b[2],
                            f64::from(x) + b[3],
                            f64::from(y) + b[4],
                            f64::from(z) + b[5],
                        ];
                        embedded |=
                            mc_physics::aabb_intersects_deflated_obstacle(bounds, obstacle, 1e-6);
                    }
                }
            }
        }
        // Only a relocation needs the suffocation veto. Use the same vanilla
        // eye box and eye height as `contact_hazards`, with the body scan's
        // resident reader.
        let eye_suffocating = embedded && {
            let eye = crate::contact_hazards::eye_height(kind, pose, height);
            let (eye_min, eye_max) = crate::contact_hazards::eye_box(pos, [width, height], eye);
            let mut suffocating = false;
            'eye: for y in eye_min[1]..=eye_max[1] {
                for z in eye_min[2]..=eye_max[2] {
                    for x in eye_min[0]..=eye_max[0] {
                        if reader
                            .resident_block_at(x, y, z)
                            .is_some_and(|id| state.registry.light.suffocating(id) == Some(true))
                        {
                            suffocating = true;
                            break 'eye;
                        }
                    }
                }
            }
            suffocating
        };
        embedded && !eye_suffocating
    };
    if !embedded {
        return None;
    }
    let origin = at(pos);
    let mut best: Option<([f64; 3], f64)> = None;
    for dx in -2..=2 {
        for dy in -2..=2 {
            for dz in -2..=2 {
                let cell = BlockPos {
                    x: origin.x + dx,
                    y: origin.y + dy,
                    z: origin.z + dz,
                };
                if let Some(point) = standing(&state.world, &state.registry, cell, width, height) {
                    let d = distance(pos, point);
                    if best.is_none_or(|(_, previous)| d < previous) {
                        best = Some((point, d));
                    }
                }
            }
        }
    }
    best.map(|(point, _)| point)
}

/// Called after merge effects and conversion, before publication. No player
/// item reservations survive here; all villager mutations have one owner.
pub(crate) fn tick(state: &mut TickState, changes: &mut ChangeSet) {
    #[cfg(test)]
    let brain_start = std::time::Instant::now();
    if state.entities.villager_chunks().is_empty() && state.villager_pois.residents.is_empty() {
        state.route_scratch.set_brain_floor_batch(false);
        state.tick_budget.finish(state.dimension, Consumer::Brain);
        return;
    }
    // POI allocation precedes settlement policy. Reconcile only the entity
    // projection after policy can remove, move or introduce bodies.
    let mut cache = std::mem::take(&mut state.villager_pois);
    cache.reconcile_entities(state);
    #[cfg(test)]
    let refreshed = brain_start.elapsed().as_micros();
    cache.prepare_brains(state);
    #[cfg(test)]
    let prepared = brain_start.elapsed().as_micros();
    #[cfg(test)]
    if let Some(trace) = cache.execution_trace.as_mut() {
        trace.expected.clear();
        trace.actual.clear();
        trace
            .expected
            .extend(cache.execution_indices.iter().filter_map(|&index| {
                let brain = cache.resident_data[index];
                brain.active.then_some(brain.id)
            }));
    }
    #[cfg(test)]
    let acquired = brain_start.elapsed().as_micros();
    #[cfg(test)]
    let mut full_ns = 0;
    // Admission is finished. Expose the same sorted trade IDs to all motion
    // paths (including motion-only ticks) without copying or scanning players.
    std::mem::swap(&mut cache.merchants, &mut state.villager_pois.merchants);
    // Share only terrain samples. Every expansion still spends a path node,
    // bounding the batch by the same tick allowance as the ordered searches.
    state.route_scratch.set_brain_floor_batch(true);
    for execution in 0..cache.execution_indices.len() {
        let index = cache.execution_indices[execution];
        if !cache.resident_data[index].active {
            continue;
        }
        let slot = cache.residents[index];
        let id = cache.resident_data[index].id;
        let previous_errand = state
            .entities
            .row(slot)
            .villager
            .as_deref()
            .and_then(PoiCache::errand_target);
        #[cfg(test)]
        if let Some(trace) = cache.execution_trace.as_mut() {
            trace.actual.push(state.entities.body(slot).id);
        }
        if let Some(point) = recovery_position(state, slot) {
            state.entities.set_pos(slot, point);
            state.entities.set_vel(slot, [0.0; 3]);
            let resident = state.entities.row_mut(slot).villager.as_mut().unwrap();
            resident.seat = None;
            resident.navigation_path.clear();
            resident.navigation_chunks.clear();
            resident.navigation_repath_at = 0;
        }
        let merchant_busy = state.villager_pois.merchants.binary_search(&id).is_ok();
        let scheduled = cache.activity_for(
            if state.tick < cache.resident_data[index].baby_until {
                -1
            } else {
                0
            },
            cache.resident_data[index].profession,
            state.day_time,
        );
        let clear_seat = state.entities.row(slot).villager.as_ref().is_some_and(|v| {
            v.seat.is_some_and(|seat| {
                merchant_busy
                    || v.sleeping
                    || state.tick < v.panic_until
                    || !matches!(
                        schedule(v.age, v.data.profession, state.day_time),
                        Activity::Rest | Activity::Idle
                    )
                    || distance(state.entities.pos(slot), centre(seat)) > 4.0
                    || stair_seat(state, slot).map(|(position, _)| position) != Some(seat)
            })
        });
        if clear_seat {
            state.entities.row_mut(slot).villager.as_mut().unwrap().seat = None;
        }
        if state
            .entities
            .row(slot)
            .villager
            .as_ref()
            .is_some_and(|v| !v.opened_doors.is_empty() || !v.navigation_path.is_empty())
        {
            let mut v = state
                .entities
                .row_mut_unmarked(slot)
                .villager
                .take()
                .unwrap();
            super::doors::interact(state, slot, &mut v, changes);
            state.entities.row_mut_unmarked(slot).villager = Some(v);
        }
        if !cache.admitted(slot) {
            let brain = &mut cache.resident_data[index];
            if brain.clock_changes {
                let was_baby = state
                    .entities
                    .row(slot)
                    .villager
                    .as_ref()
                    .is_some_and(|v| v.age < 0);
                if let Some(panic_until) = state.entities.advance_villager_clocks(
                    slot,
                    state.tick,
                    state.tick.saturating_add(1),
                ) {
                    brain.panic_until = panic_until;
                    brain.protected_until = brain.protected_until.max(panic_until);
                    // Only the baby -> adult crossing changes the wire projection.
                    if was_baby
                        && state
                            .entities
                            .row(slot)
                            .villager
                            .as_ref()
                            .is_some_and(|v| v.age >= 0)
                    {
                        super::sync_appearance(state, slot);
                    }
                }
            }
            let terrain_changed = cache.motion_chunks.contains(&brain.chunk);
            if brain.motion || terrain_changed {
                move_skipped(state, slot, terrain_changed, merchant_busy, scheduled);
                let row = state.entities.row(slot);
                brain.motion = row.villager.as_ref().is_some_and(|v| {
                    !v.opened_doors.is_empty()
                        || (!v.sleeping
                            && (!state.entities.ground(slot)
                                || state.entities.vel(slot) != [0.0; 3]
                                || state.entities.horizontal_impulse(slot) != [0.0; 2]
                                || !v.navigation_path.is_empty()))
                });
            }
            cache.sync_errand(
                id,
                previous_errand,
                state
                    .entities
                    .row(slot)
                    .villager
                    .as_deref()
                    .and_then(PoiCache::errand_target),
            );
            cache.update_execution(index);
            continue;
        }
        let resident = state.entities.row(slot).villager.as_ref().unwrap();
        let next_age = resident.age - resident.age.signum();
        let job_site = resident
            .job_site
            .filter(|_| resident.job_site_dimension == state.dimension.name());
        // Only a jobless stroll consumes the nearest entrance. Use the age
        // after this decision's clock step, including the last baby tick.
        let may_stroll = !merchant_busy
            && job_site.is_none()
            && matches!(
                schedule(next_age, resident.data.profession, state.day_time),
                Activity::Work | Activity::Idle | Activity::Play
            );
        let doorway = super::doors::clear_approaches(state, slot, may_stroll, changes);
        #[cfg(test)]
        if cache.measure_decisions {
            cache.measure_actor = Some(id);
            cache.decision_current = [0; 8];
        }
        #[cfg(test)]
        let full_start = std::time::Instant::now();
        let pos = state.entities.pos(slot);
        // A bound Builder's shift belongs to its project: a breeding ration
        // waits for the shift's end. Taken mid-haul it turned builders back to
        // storage 20-60 blocks short of a site 110 blocks away, and the stall
        // watch released them (Spain seed 100, ticks 85800-86850).
        let needs_ration = state.entities.row(slot).villager.as_ref().is_some_and(|v| {
            v.settlement.is_some()
                && v.home.is_some()
                && v.age == 0
                && v.partner.is_none()
                && !v.sleeping
                && !merchant_busy
                && !crate::settlements::economy::worker_reserved(
                    state,
                    v.settlement,
                    state.entities.row(slot).uuid,
                )
                && !(super::building::working(state, v)
                    && crate::settlements::construction::bound_builder(
                        &state.settlements,
                        state.entities.row(slot).uuid,
                    ))
                && available_food(state, slot, &cache.food, v) < 12
        });
        // A ration trip owns its destination separately from worker hauling.
        // Its admitted bed may be outside the local scan at the storage end.
        let resident = state.entities.row(slot).villager.as_ref().unwrap();
        let storage_route = if needs_ration {
            resident.ration_target.filter(|target| {
                resident.settlement.is_some_and(|settlement| {
                    crate::settlements::buildings::storage_points(state, settlement)
                        .contains(&[target.x, target.y, target.z])
                })
            })
        } else {
            None
        };
        let ration_due = needs_ration
            && state.tick >= resident.ration_at
            && (storage_route.is_some_and(|target| {
                resident.navigation_search_failed
                    || super::mining::at_container(state, slot, target)
            }) || (storage_route.is_none() && state.tick >= resident.navigation_repath_at));
        let ration_admitted = if ration_due && storage_route.is_some() {
            true
        } else if ration_due {
            let mut path = std::mem::take(&mut cache.candidate_path);
            let found = free_bed(state, &mut cache, slot, &mut path).is_some();
            path.clear();
            cache.candidate_path = path;
            found
        } else {
            false
        };
        let mut v = state.entities.row_mut(slot).villager.take().unwrap();
        v.ration_target = storage_route;
        if ration_due {
            // The independent cadence leaves navigation budget on later ticks
            // even when an unreachable spare bed exhausts this search.
            v.ration_at = state.tick.saturating_add(40);
        }
        let baby = v.age < 0;
        let old_data = v.data;
        let old_activity = v.activity;
        v.age = next_age;
        decay_gossip(&mut v, state.tick);
        // POI memories are allocator-owned (validated + acquired in the
        // allocator pass immediately before this tick): the brain only reads
        // them through the local-dimension filter below.
        let home = v
            .home
            .filter(|_| v.home_dimension == state.dimension.name());
        let meeting_point = v
            .meeting_point
            .filter(|_| v.meeting_point_dimension == state.dimension.name());
        let at_job = job_site.is_some_and(|job| can_work_at(state, pos, job));
        let assigned_profession = job_site.and_then(|job| {
            if v.settlement.is_some() {
                crate::settlements::buildings::job_profession(&state.settlements, v.settlement, job)
            } else {
                state
                    .world
                    .block_at(job.x, job.y, job.z)
                    .and_then(|id| match cache.kind(id) {
                        Some(PoiKind::Job(profession)) => Some(profession),
                        _ => None,
                    })
            }
        });
        if let Some(job) = job_site
            && v.age >= 0
            && !matches!(v.data.profession, Profession::Builder | Profession::Soldier)
            && !crate::settlements::allocator::traded(&v)
            && at_job
            && let Some(profession) = assigned_profession
            && v.data.profession != profession
            && crate::settlements::allocator::confirm_profession(
                state,
                &cache,
                id,
                v.settlement,
                job,
                profession,
            )
        {
            v.data.profession = profession;
            v.offers.clear();
        }
        let threat = decision_phase!(
            cache,
            2,
            nearest_threat(&cache, pos, |at| {
                let eye = [
                    pos[0],
                    pos[1] + state.entities.body(slot).height * 0.85,
                    pos[2],
                ];
                // A sleeping eye lies above the bed shape, but inside its
                // voxel: full-voxel sight would hide even visible hostiles.
                crate::projectiles::flight::clear_segment(state, eye, [at[0], at[1] + 1.62, at[2]])
            })
        );
        if v.data.profession == Profession::Soldier {
            v.panic_until = 0;
        } else {
            if let Some(hurt_at) = state.entities.body(slot).hurt_at() {
                v.panic_until = v.panic_until.max(hurt_at.saturating_add(100));
            }
            if threat.is_some() {
                v.panic_until = state.tick.saturating_add(100);
            }
        }
        v.activity = if v.data.profession == Profession::Soldier && v.age >= 0 {
            Activity::Work
        } else if state.tick < v.panic_until {
            Activity::Panic
        } else {
            cache.activity_for(v.age, v.data.profession, state.day_time)
        };
        // Residents with a roofed home bed go to that bed; the rest shelter beside one.
        let shelter_night = v.settlement.is_some()
            && (12_000..24_000).contains(&state.day_time.rem_euclid(24_000))
            && matches!(v.activity, Activity::Rest | Activity::Idle)
            && !home.is_some_and(|bed| roofed(state, bed));
        if shelter_night {
            v.activity = Activity::Rest;
        }
        // Reach the newly assigned workstation before running an old resource
        // role: its independent work target must not prevent profession takeover.
        // Vanilla GoToPotentialJobSite runs in the IDLE, WORK and PLAY packages
        // (children never claim a job), so an after-hours claim is walked to in
        // Idle as well, not only in the work period.
        let awaiting_profession = v.age >= 0
            && matches!(v.activity, Activity::Work | Activity::Idle)
            && !matches!(v.data.profession, Profession::Builder | Profession::Soldier)
            && !crate::settlements::allocator::traded(&v)
            && assigned_profession.is_some_and(|profession| profession != v.data.profession);
        if old_activity != v.activity {
            v.navigation_target = None;
            v.navigation_repath_at = 0;
            v.navigation_path.clear();
            v.navigation_chunks.clear();
        }
        let sleep_home_allowed = !shelter_night;
        let was_sleeping = v.sleeping;
        if merchant_busy || v.activity != Activity::Rest || home.is_none() || !sleep_home_allowed {
            v.sleeping = false;
        }
        if !merchant_busy
            && sleep_home_allowed
            && !v.sleeping
            && v.activity == Activity::Rest
            && !v
                .last_slept
                .and_then(|slept| state.tick.checked_sub(slept))
                .is_some_and(|elapsed| elapsed < WAKE_COOLDOWN)
            && let Some(home) = home
        {
            let available = decision_phase!(cache, 1, {
                !cache.occupied_beds.contains(&home)
                    && state.world.block_at(home.x, home.y, home.z).is_some()
            });
            if available && distance(pos, centre(home)) <= 4.0 {
                v.sleeping = true;
                state.entities.set_pos(
                    slot,
                    [
                        f64::from(home.x) + 0.5,
                        f64::from(home.y) + 0.6875,
                        f64::from(home.z) + 0.5,
                    ],
                );
                state.entities.set_vel(slot, [0.0; 3]);
            }
        }
        if was_sleeping && !v.sleeping {
            stand_up(state, slot, v.age < 0);
        }
        let changing_seated_activity = old_activity != v.activity && v.seat.is_some();
        // A resident heading to its own bed at rest never stops on a seat.
        let bed_bound = v.activity == Activity::Rest && sleep_home_allowed && home.is_some();
        let can_sit = !merchant_busy
            && !v.sleeping
            && !bed_bound
            && !changing_seated_activity
            && matches!(v.activity, Activity::Rest | Activity::Idle)
            && v.navigation_path.is_empty()
            && !crate::settlements::charter::travelling(
                &state.settlements,
                state.entities.row(slot).uuid,
            );
        if !can_sit
            || v.seat.is_some_and(|seat| {
                distance(state.entities.pos(slot), centre(seat)) > 4.0
                    || stair_seat(state, slot).map(|(position, _)| position) != Some(seat)
            })
        {
            v.seat = None;
        }
        if can_sit
            && v.seat.is_none()
            && let Some((seat, position)) = stair_seat(state, slot).filter(|(seat, _)| {
                !cache.residents.iter().copied().any(|other| {
                    other != slot
                        && state
                            .entities
                            .row(other)
                            .villager
                            .as_ref()
                            .is_some_and(|resident| resident.seat == Some(*seat))
                })
            })
        {
            v.seat = Some(seat);
            state.entities.set_pos(slot, position);
            state.entities.set_vel(slot, [0.0; 3]);
            v.navigation_target = None;
        }
        if v.sleeping {
            v.last_slept = Some(state.tick);
        } else if v.seat.is_none() {
            let pickup_pos = state.entities.pos(slot);
            decision_phase!(cache, 3, {
                cache.items_near(pickup_pos);
                pickup(
                    state,
                    &cache.food,
                    &cache.nearby_items,
                    slot,
                    &mut v,
                    changes,
                )
            });
            let blocks_before_work = changes.blocks.len();
            let carry_before_work = v
                .inventory
                .each_ref()
                .map(|stack| stack.as_ref().map(|stack| (stack.item_id, stack.count)));
            decision_phase!(cache, 4, {
                super::harvest::work(state, slot, &mut v, changes);
                share_food(state, &cache.food, slot, &mut v, changes)
            });
            let mut worker_exact = false;
            let mut builder_work_target = false;
            let mut shared_work = false;
            let worker_target = if merchant_busy
                || awaiting_profession
                || v.activity == Activity::Rest
            {
                None
            } else if let Some(target) = super::smelting::work(state, slot, &mut v) {
                // A free pickup is contested until debit. A carrier already
                // committed to a furnace must keep its own delivery route.
                shared_work = v.smelting.is_none();
                target.filter(|p| !shared_work || cache.errand_available(*p, id))
            } else {
                let target = match v.data.profession {
                    Profession::Miner => {
                        let target = super::mining::work(state, slot, &mut v, changes);
                        // A diagonal stop above the shaft can be outside
                        // dig reach. Storage, unlike the open end, is solid.
                        worker_exact = target
                            .is_some_and(|p| v.mining_progress.last_open == Some([p.x, p.y, p.z]));
                        target
                    }
                    Profession::Lumberjack => super::lumber::work(state, slot, &mut v, changes),
                    Profession::Builder => {
                        super::building::work(state, slot, &mut v, changes).map(|target| {
                            worker_exact = target.exact;
                            target.pos
                        })
                    }
                    Profession::Soldier => {
                        super::soldier::work(state, slot, &mut v).map(|(target, exact)| {
                            worker_exact = exact;
                            target
                        })
                    }
                    Profession::Farmer => super::harvest::deposit(state, slot, &mut v)
                        .or_else(|| super::harvest::target(&v)),
                    _ => None,
                };
                if changes.blocks.len() != blocks_before_work
                    || v.inventory
                        .each_ref()
                        .map(|stack| stack.as_ref().map(|stack| (stack.item_id, stack.count)))
                        != carry_before_work
                {
                    target
                } else if let Some(shearing) = super::shepherd::work(state, slot, &mut v, &cache) {
                    // Sheep and tools are filtered during selection. A wool
                    // deposit can still name a contested shared container.
                    if shearing.is_some_and(|p| !cache.errand_available(p, id)) {
                        target
                    } else {
                        worker_exact = false;
                        shared_work = true;
                        shearing
                    }
                } else {
                    target
                }
            };
            let food_target = if matches!(v.activity, Activity::Rest | Activity::Panic) {
                None
            } else if ration_admitted {
                let food = std::mem::take(&mut cache.food);
                let target = provision_food(state, &mut cache, slot, &food, &mut v);
                v.ration_target = target;
                cache.food = food;
                target
            } else if !ration_due {
                storage_route.filter(|p| cache.errand_available(*p, id))
            } else {
                None
            };
            let mut short_wander = false;
            let mut exiting = false;
            let mut exact_target = false;
            let mut errand = false;
            let outbound = (v.activity != Activity::Panic)
                .then(|| {
                    crate::settlements::migration::target(state, state.entities.row(slot).uuid)
                })
                .flatten();
            let soldier_target = v.data.profession == Profession::Soldier
                && !crate::settlements::economy::worker_reserved(
                    state,
                    v.settlement,
                    state.entities.row(slot).uuid,
                );
            let economy_target =
                if !soldier_target && !matches!(v.activity, Activity::Rest | Activity::Panic) {
                    crate::settlements::economy::target(
                        state,
                        v.settlement,
                        state.entities.row(slot).uuid,
                    )
                } else {
                    None
                };
            let useful_target = merchant_busy
                || outbound.is_some()
                || v.activity == Activity::Panic
                || if v.activity == Activity::Rest {
                    home.is_some()
                } else if soldier_target {
                    worker_target.is_some()
                } else {
                    economy_target.is_some()
                        || v.partner
                            .is_some_and(|id| state.entities.slot_of(id).is_some())
                        || food_target.is_some()
                        || (awaiting_profession && job_site.is_some())
                        || worker_target.is_some()
                        || (v.activity == Activity::Work && job_site.is_some() && !at_job)
                };
            let returning =
                super::return_home::step(state, &mut cache, slot, &mut v, useful_target);
            let target = if returning {
                None
            } else if let Some(exit) = outbound {
                exact_target = true;
                Some(exit)
            } else if shelter_night {
                let (target, exact) = night_shelter(state, &mut cache, slot, &mut v, pos);
                exact_target = exact;
                target
            } else if v.activity == Activity::Panic {
                let retreat = home.or(job_site).or(meeting_point);
                // A flee route that found no step (a shaft or tunnel whose
                // "away" side is rock) would freeze the villager beside the
                // threat for as long as it lasts. Retreat to a known place and
                // keep retreating while that route is progressing, instead of
                // alternating with the unreachable flee target.
                let walled_off = v.navigation_path.is_empty()
                    && v.navigation_target
                        .is_some_and(|goal| distance(pos, centre(goal)) > 16.0);
                let retreating = v.navigation_target == retreat && !v.navigation_path.is_empty();
                if retreat.is_some() && (retreating || walled_off) {
                    retreat
                } else if state.tick >= v.navigation_repath_at || v.navigation_target.is_none() {
                    let source = threat.or_else(|| {
                        state
                            .entities
                            .row(slot)
                            .last_player_hit
                            .and_then(|(id, _)| state.entities.slot_of(id))
                            .map(|s| state.entities.pos(s))
                    });
                    let direction = source
                        .map(|p| [pos[0] - p[0], pos[2] - p[2]])
                        .unwrap_or([1.0, 0.0]);
                    let length = mth::length2(direction[0], direction[1]).max(1e-6);
                    Some(BlockPos {
                        x: (pos[0] + direction[0] / length * 12.0).floor() as i32,
                        y: pos[1].ceil() as i32,
                        z: (pos[2] + direction[1] / length * 12.0).floor() as i32,
                    })
                } else {
                    v.navigation_target
                }
            } else if v.activity == Activity::Rest {
                // Rest owns the destination even when a worker still carries
                // a delivery or an economy task has reserved its next shift.
                home
            } else if soldier_target {
                exact_target = worker_exact;
                worker_target
            } else if let Some(target) = economy_target {
                exact_target = true;
                Some(target)
            } else if let Some(partner) = v.partner.and_then(|id| state.entities.slot_of(id)) {
                Some(at(state.entities.pos(partner)))
            } else if food_target.is_some() {
                errand = true;
                food_target
            } else if awaiting_profession {
                job_site
            } else if worker_target.is_some()
                || (v.activity == Activity::Work
                    && matches!(
                        v.data.profession,
                        Profession::Miner | Profession::Lumberjack | Profession::Builder
                    ))
            {
                // A one-cell arrival tolerance can leave a builder inside the
                // future footprint despite its selected perimeter goal.
                errand = shared_work && worker_target.is_some();
                builder_work_target =
                    v.data.profession == Profession::Builder && worker_target.is_some();
                exact_target = worker_exact;
                // Nothing to work on yet (e.g. just woken, or between tree
                // sweeps): walk to the job site like any vanilla worker in its
                // work period instead of standing wherever the villager is.
                worker_target.or(job_site.filter(|_| !at_job))
            } else {
                match v.activity {
                    Activity::Work
                        if job_site.is_some()
                            && (!at_job
                                || (v.route_owner == RouteOwner::Directed
                                    && !v.navigation_path.is_empty()
                                    && v.navigation_target == job_site)) =>
                    {
                        job_site
                    }
                    Activity::Meet => meeting_point,
                    Activity::Rest => home,
                    Activity::Work | Activity::Idle | Activity::Play => {
                        short_wander = true;
                        if v.route_owner != RouteOwner::Stroll
                            || state.tick >= v.navigation_repath_at
                            || v.navigation_target.is_none()
                        {
                            // A fresh decision follows every completed stroll,
                            // not only the forty-tick retry boundary.
                            let mut seed =
                                state.tick ^ (id.0 as u64).wrapping_mul(0x9E3779B97F4A7C15);
                            // Vary both axes each attempt, including before the
                            // low tick counter reaches the upper 16 bits.
                            seed ^= seed >> 30;
                            seed = seed.wrapping_mul(0xBF58476D1CE4E5B9);
                            seed ^= seed >> 27;
                            // Strolls step at most 6 blocks from the current
                            // cell, including Work already within workstation
                            // reach, and stay bound to the village.
                            let origin = at(pos);
                            let range = if v.activity == Activity::Work { 5 } else { 13 };
                            let radius = range as i32 / 2;
                            let dx = (seed % range) as i32 - radius;
                            let remaining = 6 - dx.abs();
                            let dz = (((seed >> 16) % range) as i32 - radius)
                                .clamp(-remaining, remaining);
                            let mut stroll = village_bound_stroll(
                                origin,
                                (dx, dz),
                                [meeting_point, home, job_site],
                            );
                            // Preserve a local stroll instead of always aiming across
                            // the workstation. Keep its five-cell work area centred
                            // on the job, including when starting right at the edge.
                            if let Some(job) = job_site.filter(|_| v.activity == Activity::Work) {
                                stroll.x = stroll.x.clamp(job.x - radius, job.x + radius);
                                stroll.z = stroll.z.clamp(job.z - radius, job.z + radius);
                            }
                            // A zero-offset target is already reached and would
                            // leave the resident unprotected for a whole far
                            // cadence period before its next decision. Step
                            // back toward the workstation, or pick a neighbor.
                            if stroll.x == origin.x && stroll.z == origin.z {
                                if dx != 0 {
                                    stroll.x -= dx.signum();
                                } else if let Some(job) = job_site {
                                    let bx = (job.x - origin.x).signum();
                                    let bz = (job.z - origin.z).signum();
                                    if bx != 0 {
                                        stroll.x += bx;
                                    } else {
                                        stroll.z += if bz != 0 { bz } else { 1 };
                                    }
                                } else {
                                    stroll.x += 1;
                                }
                            }
                            if let Some(doorway) = doorway {
                                let (goal, route_out) =
                                    doorway_stroll(state, slot, origin, doorway, stroll);
                                // The raster walk cannot turn around an interior
                                // corner. Only egress uses a budgeted exact route.
                                exiting = route_out;
                                short_wander = !route_out;
                                exact_target = route_out;
                                Some(goal)
                            } else {
                                Some(stroll)
                            }
                        } else {
                            v.navigation_target
                        }
                    }
                    Activity::Panic => None,
                }
            };
            if !merchant_busy && v.activity == Activity::Work && at_job {
                super::trades::ensure_seed(&mut v, state.entities.row(slot).uuid);
                decision_phase!(
                    cache,
                    6,
                    super::trades::work(&mut v, &state.registry, state.tick, state.day_time)
                );
            }
            let scheduled = cache.activity_for(v.age, v.data.profession, state.day_time);
            decision_phase!(
                cache,
                5,
                if returning {
                    let unchanged = !route_changed(state, &v);
                    move_committed_with_route(state, slot, &mut v, scheduled, unchanged);
                } else if short_wander {
                    wander_to(
                        state,
                        slot,
                        &mut v,
                        if merchant_busy { None } else { target },
                        scheduled,
                    )
                } else {
                    move_to(
                        state,
                        &mut cache,
                        slot,
                        &mut v,
                        if merchant_busy { None } else { target },
                        exact_target,
                    )
                }
            );
            // Keep the walk through the doorway for this stroll's normal
            // duration, but never let it masquerade as a job or errand path.
            if exiting && v.navigation_target == target {
                v.route_owner = RouteOwner::Stroll;
            }
            // Only the winner of goal selection with a real route owns the
            // approach. Failed searches, interruptions and arrivals release it.
            if errand && !v.navigation_path.is_empty() && v.navigation_target.is_some() {
                v.route_owner = RouteOwner::Errand;
            }
            if !builder_work_target || v.navigation_target != worker_target {
                v.work_navigation = None;
            }
        }
        super::doors::interact(state, slot, &mut v, changes);
        cache.sync_errand(id, previous_errand, PoiCache::errand_target(&v));
        let appearance_changed =
            was_sleeping != v.sleeping || baby != (v.age < 0) || old_data != v.data;
        state.entities.row_mut(slot).villager = Some(v);
        if appearance_changed {
            super::sync_appearance(state, slot);
        }
        #[cfg(test)]
        {
            let elapsed = full_start.elapsed().as_nanos();
            full_ns += elapsed;
            if cache.measure_decisions {
                cache.decision_ns.push(elapsed);
                for (samples, elapsed) in
                    cache.decision_phases.iter_mut().zip(cache.decision_current)
                {
                    samples.push(elapsed);
                }
            }
        }
    }
    state.route_scratch.set_brain_floor_batch(false);
    std::mem::swap(&mut cache.merchants, &mut state.villager_pois.merchants);
    #[cfg(test)]
    let evaluated = brain_start.elapsed().as_micros();
    interact_gossip(state, &cache);
    courtship(state, &mut cache, changes);
    golems(state, &mut cache, changes);
    // Remove by id/descending slot only after every slot-based transaction.
    cache.removed_items.clear();
    for &slot in cache.items.values().flatten() {
        let body = state.entities.body(slot);
        let row = state.entities.row(slot);
        if !body.alive && row.item.is_none() {
            cache.removed_items.push(slot);
        }
    }
    cache.removed_items.sort_unstable_by_key(|s| Reverse(s.0));
    for &slot in &cache.removed_items {
        let body = state.entities.body(slot);
        let row = state.entities.row(slot);
        if matches!(body.kind, EntityKind::Item { .. }) && !body.alive && row.item.is_none() {
            let id = body.id;
            state.remove_entity(slot);
            changes.entities_removed.push(id);
        }
    }
    cache.motion_revision = Some(state.world.revision_now());
    #[cfg(test)]
    {
        cache.brain_us = brain_start.elapsed().as_micros();
        cache.phase_us = [
            refreshed,
            prepared - refreshed,
            evaluated - prepared,
            cache.brain_us - evaluated,
            acquired - prepared,
            full_ns / 1_000,
            evaluated - acquired - full_ns / 1_000,
        ];
    }
    state.villager_pois = cache;
    state
        .tick_budget
        .finish(state.dimension, crate::tick_budget::Consumer::Brain);
}

#[cfg(test)]
#[path = "brain_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "roster_tests.rs"]
pub(crate) mod roster_tests;
