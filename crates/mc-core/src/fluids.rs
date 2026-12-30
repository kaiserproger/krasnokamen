//! Native water/lava scheduled work and atomic source/bucket interactions.
//!
//! Fluid delays count simulation steps, not frozen input frames. Absolute
//! deadlines, identity, priority and insertion order survive WAL/checkpoint
//! recovery; unloaded work waits for admission without restarting its delay. Still
//! fluid wakes on neighbor writes. Lava ignition belongs to random ticks.
//! Waterlogged sources retain their enclosing block; buckets fill/drain them
//! explicitly, while flowing water never washes a waterloggable block away.
//! Free volume moves by gravity and bounded exchange between open faces.
//! One source is one bucket, not a permanent boundary condition.

use crate::boundary::{BlockPos, ChunkPos};
use crate::registry::{CoreRegistry, ResolvedStates};
use crate::tick::TickState;
use mc_data::{Identifier, block_facts::FluidKind};
use mc_domain::EntityId;
use rustc_hash::FxHashSet;
use std::sync::LazyLock;

mod contact;
pub(crate) mod hydro;
#[path = "fluid_runoff.rs"]
mod runoff;
#[path = "fluid_ticks.rs"]
mod ticks;
pub(crate) use ticks::{FluidTickCapture, tick_identity};
pub use ticks::{FluidTicks, FluidTicksImage};

/// Waterlogged blocks contain a source without becoming liquid blocks.
pub(crate) fn contained(state: &TickState, block: u32) -> Option<(Fluid, u8)> {
    contained_in(&state.registry, block)
}

static BUBBLE_COLUMN: LazyLock<Identifier> =
    LazyLock::new(|| Identifier::parse("minecraft:bubble_column").expect("static block id"));

pub(crate) fn is_bubble_column(entry: &mc_world::BlockState) -> bool {
    entry.block.id == *BUBBLE_COLUMN
}

fn contained_in(registry: &CoreRegistry, block: u32) -> Option<(Fluid, u8)> {
    fluid_at(&registry.states, block).or_else(|| {
        registry
            .blocks
            .by_id(mc_world::BlockStateId(block))
            .filter(|entry| {
                is_bubble_column(entry)
                    || entry
                        .properties
                        .iter()
                        .any(|(key, value)| key == "waterlogged" && value == "true")
            })
            .map(|_| (Fluid::Water, 0))
    })
}

fn water_plant(name: &str) -> bool {
    matches!(name, "kelp" | "kelp_plant" | "seagrass" | "tall_seagrass")
}

/// Point immersion includes flowing fluid height and pose-dependent eye samples.
pub(crate) fn water_at_point(state: &TickState, point: [f64; 3]) -> bool {
    water_at_point_in(&state.world, &state.registry, point)
}

pub(crate) fn water_at_point_in(
    world: &crate::world::ChunkWorld,
    registry: &CoreRegistry,
    point: [f64; 3],
) -> bool {
    let [x, y, z] = point.map(|v| v.floor() as i32);
    let height = water_surface(world, registry, x, y, z);
    height > 0.0 && point[1] < f64::from(y) + height
}

fn water_level(registry: &CoreRegistry, id: u32) -> Option<u8> {
    if id == registry.states.air {
        return None;
    }
    if let Some((fluid, level)) = contained_in(registry, id) {
        return (fluid == Fluid::Water).then_some(level);
    }
    registry
        .blocks
        .by_id(mc_world::BlockStateId(id))
        .filter(|entry| water_plant(entry.block.id.path()))
        .map(|_| 0)
}

fn water_surface(
    world: &crate::world::ChunkWorld,
    registry: &CoreRegistry,
    x: i32,
    y: i32,
    z: i32,
) -> f64 {
    let level = |y| water_level(registry, world.block_at(x, y, z)?);
    level(y).map_or(0.0, |amount| surface_height(amount, level(y + 1).is_some()))
}

struct WaterSampler<'a>(&'a TickState);

impl mc_physics::BlockSampler for WaterSampler<'_> {
    fn material_at(&self, x: i32, y: i32, z: i32) -> mc_physics::BlockMaterial {
        if self.fluid_height_at(x, y, z) > 0.0 {
            mc_physics::BlockMaterial::Water
        } else {
            mc_physics::BlockMaterial::Air
        }
    }

    fn fluid_height_at(&self, x: i32, y: i32, z: i32) -> f64 {
        water_surface(&self.0.world, &self.0.registry, x, y, z)
    }
}

pub(crate) fn body_overlaps_water(state: &TickState, body: mc_physics::EntityBody) -> bool {
    mc_physics::body_overlaps_fluid(body, &WaterSampler(state))
}

pub(crate) fn surface_height(level: u8, same_fluid_above: bool) -> f64 {
    if same_fluid_above {
        1.0
    } else {
        f64::from(amount(level)) / 9.0
    }
}

/// Bare fluid cells used by motion. The solid state of a waterlogged block
/// remains authoritative for collision, but its fluid can cap a liquid column.
pub(crate) fn motion_fluid_height(
    registry: &CoreRegistry,
    block_at: impl Fn(i32, i32, i32) -> Option<u32>,
    x: i32,
    y: i32,
    z: i32,
) -> f64 {
    let Some(block) = block_at(x, y, z).filter(|&id| registry.materials.classify(id).is_fluid())
    else {
        return 0.0;
    };
    let Some((fluid, level)) = fluid_at(&registry.states, block) else {
        return 0.0;
    };
    let above = block_at(x, y + 1, z)
        .and_then(|id| contained_in(registry, id))
        .is_some_and(|(kind, _)| kind == fluid);
    surface_height(level, above)
}

/// Open quadrants of a shared face. Dry lower quadrants are a sill, not
/// headroom: water below it cannot leave through an opening at the top.
#[derive(Clone, Copy)]
struct FaceOpening {
    open: u8,
    lower: u8,
}

impl FaceOpening {
    fn capacity(self, stock: u16) -> u16 {
        if self.open == 15 {
            return stock;
        }
        if self.lower == 0 {
            return stock.min(self.open.count_ones() as u16 * (hydro::BUCKET / 4));
        }
        let half = hydro::BUCKET / 2;
        let low = (self.open & self.lower).count_ones() as u16;
        let high = (self.open & !self.lower).count_ones() as u16;
        ((u32::from(stock.min(half)) * u32::from(low)
            + u32::from(stock.saturating_sub(half)) * u32::from(high))
            / 2) as u16
    }
}

fn opening_axis(from: BlockPos, to: BlockPos) -> (usize, bool) {
    let (axis, positive) = if from.x != to.x {
        (0, to.x > from.x)
    } else if from.y != to.y {
        (1, to.y > from.y)
    } else {
        (2, to.z > from.z)
    };
    (axis, positive)
}

fn face_quadrants(state: &TickState, id: u32, axis: usize, positive: bool) -> Option<u8> {
    if id == state.registry.states.air || state.registry.materials.classify(id).is_fluid() {
        return Some(0);
    }
    let block = state.registry.blocks.by_id(mc_world::BlockStateId(id))?;
    mc_data::collision_shapes::vanilla_collision_shapes()
        .get_for_state(id, &block.block.id, &block.properties)
        .map(|shape| shape.face_quadrants(axis, positive))
}

fn open_from_faces(a: Option<u8>, b: Option<u8>, axis: usize) -> FaceOpening {
    let open = match (a, b) {
        (Some(a), Some(b)) => !(a | b) & 15,
        _ => 0,
    };
    FaceOpening {
        open,
        lower: [0b0011, 0, 0b0101][axis],
    }
}

fn opening(state: &TickState, from: BlockPos, to: BlockPos) -> FaceOpening {
    let (axis, positive) = opening_axis(from, to);
    let a = state
        .world
        .block_at(from.x, from.y, from.z)
        .and_then(|id| face_quadrants(state, id, axis, positive));
    let b = state
        .world
        .block_at(to.x, to.y, to.z)
        .and_then(|id| face_quadrants(state, id, axis, !positive));
    open_from_faces(a, b, axis)
}

fn opening_with_block(
    state: &TickState,
    from: BlockPos,
    to: BlockPos,
    to_block: u32,
) -> FaceOpening {
    let (axis, positive) = opening_axis(from, to);
    let a = state
        .world
        .block_at(from.x, from.y, from.z)
        .and_then(|id| face_quadrants(state, id, axis, positive));
    let b = face_quadrants(state, to_block, axis, !positive);
    open_from_faces(a, b, axis)
}

fn passage(state: &TickState, from: BlockPos, to: BlockPos) -> bool {
    opening(state, from, to).open != 0
}

pub(crate) fn waterlogged(state: &TickState, block: u32, wet: bool) -> Option<u32> {
    let entry = state.registry.blocks.by_id(mc_world::BlockStateId(block))?;
    if entry
        .properties
        .iter()
        .any(|(key, value)| key == "type" && value == "double")
    {
        return None;
    }
    let index = entry
        .properties
        .iter()
        .position(|(key, _)| key == "waterlogged")?;
    if (entry.properties[index].1 == "true") == wet {
        return None;
    }
    let mut props = entry.properties.clone();
    props[index].1 = wet.to_string();
    state
        .registry
        .blocks
        .by_name_and_props(&entry.block.id, &props)
        .map(|id| id.0)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum Fluid {
    Water,
    Lava,
}

impl Fluid {
    fn from_id(id: &Identifier) -> Option<Self> {
        mc_world::ScheduledFluidTick::fluid_kind(id).map(|kind| match kind {
            FluidKind::Water => Self::Water,
            FluidKind::Lava => Self::Lava,
        })
    }

    /// Sources (including waterlogged blocks) and flowing states have distinct tick IDs.
    fn tick_id(self, level: u8) -> &'static Identifier {
        static WATER: LazyLock<Identifier> =
            LazyLock::new(|| Identifier::parse("minecraft:water").expect("static fluid id"));
        static FLOWING_WATER: LazyLock<Identifier> = LazyLock::new(|| {
            Identifier::parse("minecraft:flowing_water").expect("static fluid id")
        });
        static LAVA: LazyLock<Identifier> =
            LazyLock::new(|| Identifier::parse("minecraft:lava").expect("static fluid id"));
        static FLOWING_LAVA: LazyLock<Identifier> =
            LazyLock::new(|| Identifier::parse("minecraft:flowing_lava").expect("static fluid id"));
        match (self, level == 0) {
            (Self::Water, true) => &WATER,
            (Self::Water, false) => &FLOWING_WATER,
            (Self::Lava, true) => &LAVA,
            (Self::Lava, false) => &FLOWING_LAVA,
        }
    }

    /// Vanilla fluid tick delay for the owning dimension.
    fn delay(self, dimension: crate::dimensions::Dimension) -> u64 {
        match self {
            Self::Water => 5,
            Self::Lava if dimension == crate::dimensions::Dimension::Nether => 10,
            Self::Lava => 30,
        }
    }

    fn levels(self, states: &ResolvedStates) -> &[u32; 16] {
        match self {
            Self::Water => &states.water_levels,
            Self::Lava => &states.lava_levels,
        }
    }

    fn source(self, states: &ResolvedStates) -> u32 {
        self.levels(states)[0]
    }

    /// Flowing state holding `amount` (1-7).
    fn flowing(self, states: &ResolvedStates, amount: u8) -> u32 {
        self.levels(states)[usize::from(8 - amount.clamp(1, 7))]
    }
}

/// Fluid and `level` of a fluid block state.
pub fn fluid_at(states: &ResolvedStates, state: u32) -> Option<(Fluid, u8)> {
    [Fluid::Water, Fluid::Lava].into_iter().find_map(|fluid| {
        fluid
            .levels(states)
            .iter()
            .position(|level| *level == state)
            .map(|level| (fluid, level as u8))
    })
}

/// Vanilla `getAmount`: sources and falling fluid hold 8.
fn amount(level: u8) -> u8 {
    if level == 0 || level >= 8 {
        8
    } else {
        8 - level
    }
}

pub(crate) fn hydrate(
    state: &mut TickState,
    chunks: &[crate::boundary::ChunkPos],
    unloaded: &[crate::boundary::ChunkPos],
) {
    state
        .fluid_ticks
        .runoff
        .evict(unloaded, &mut state.world.hydro.inlets);
    for pos in chunks {
        if let Some(chunk) = state.world.chunk(*pos) {
            state.fluid_ticks.hydrate(chunk, now(state));
        }
    }
}

/// Live deadlines stay in a single frame for the lifetime of the queue.
/// The active world owns the shared TickControl, including deferred commands.
fn now(state: &TickState) -> u64 {
    state.tick_control.session_tick(state.tick)
}

const SIDES: [[i32; 3]; 4] = [[1, 0, 0], [-1, 0, 0], [0, 0, 1], [0, 0, -1]];

fn offset(pos: BlockPos, step: [i32; 3]) -> BlockPos {
    BlockPos {
        x: pos.x + step[0],
        y: pos.y + step[1],
        z: pos.z + step[2],
    }
}

/// Schedule the fluid cells at and around every written position.
pub fn schedule(state: &mut TickState, writes: &[(BlockPos, u32)]) {
    if writes.len() < 64 {
        for &(pos, _) in writes {
            schedule_around(state, pos);
        }
        return;
    }
    schedule_batch(state, writes);
}

fn schedule_batch(state: &mut TickState, writes: &[(BlockPos, u32)]) {
    // Only the queue changes during this pass. First touch still imports the
    // column's saved delays. Never carry a hit into a later write or payment.
    let frame = now(state);
    let mut seen = [None; 256];
    for &(pos, _) in writes {
        for step in WAKE_STEPS {
            let cell = offset(pos, step);
            // One plane of slots, skewed by height. Aliases only cost a miss.
            let slot = ((cell.x ^ (cell.z << 4) ^ (cell.y << 6)) & 255) as usize;
            if seen[slot] != Some(cell) {
                schedule_cell(state, cell, frame);
                seen[slot] = Some(cell);
            }
        }
    }
}

/// Generic writes normally wake every contacted fluid cell. Weather already
/// woke only cells whose exposed evaporation differed from a wet neighbour;
/// consume its quiet write occurrence here before any later real edit.
pub(crate) fn schedule_quiet_weather(
    state: &mut TickState,
    writes: &[(BlockPos, u32)],
    quiet: &[BlockPos],
) {
    if writes.len() < 2 {
        if let Some(&(pos, _)) = writes.first()
            && !quiet.contains(&pos)
        {
            schedule_around(state, pos);
        }
        return;
    }
    let mut quiet: FxHashSet<BlockPos> = quiet.iter().copied().collect();
    // Only this final pass has a fixed block/film image and clock. Within it
    // every later visit to a cell requests exactly the same scheduled row.
    // A tile holds 4x4x4 cells. Evicting a tag merely repeats a lookup; the
    // queue still owns exact identity, ordering and all previous deadlines.
    let frame = now(state);
    // Four ways retain colliding tiles while keeping the cache bounded.
    // Round-robin replacement only affects repeated lookups, never ordering.
    let mut tiles = [[([0; 3], 0u64); 4]; 32];
    let mut next = [0usize; 32];
    for (pos, _) in writes {
        if quiet.remove(pos) {
            continue;
        }
        for step in WAKE_STEPS {
            let cell = offset(*pos, step);
            let BlockPos { x, y, z } = cell;
            let key = [x >> 2, y >> 2, z >> 2];
            let slot = (key[0] ^ key[1].wrapping_mul(11) ^ key[2].wrapping_mul(43)) as usize & 31;
            let bit = 1u64 << ((x & 3) | ((y & 3) << 2) | ((z & 3) << 4));
            let ways = &mut tiles[slot];
            if let Some((_, seen)) = ways
                .iter_mut()
                .find(|(tag, seen)| *seen != 0 && *tag == key)
            {
                if *seen & bit != 0 {
                    continue;
                }
                *seen |= bit;
            } else {
                ways[next[slot]] = (key, bit);
                next[slot] = (next[slot] + 1) & 3;
            }
            schedule_cell(state, cell, frame);
        }
    }
}

/// A film is still a physical cell: losing its support must wake it even
/// though its wire ID is air. It cannot feed a visible side, crop wash or fire.
fn scheduled_fluid(state: &TickState, pos: BlockPos) -> Option<(Fluid, u8)> {
    let block = state.world.block_at(pos.x, pos.y, pos.z)?;
    scheduled_fluid_with_block(state, pos, block)
}

pub(crate) fn scheduled_fluid_with_block(
    state: &TickState,
    pos: BlockPos,
    block: u32,
) -> Option<(Fluid, u8)> {
    if block == state.registry.states.air {
        return state
            .world
            .hydro
            .cells
            .get(pos)
            .filter(|cell| cell.belongs_to(&state.registry, block))
            .map(|cell| (cell.kind, 7));
    }
    contained(state, block)
}

const WAKE_STEPS: [[i32; 3]; 7] = [
    [0, 0, 0],
    [0, 1, 0],
    [0, -1, 0],
    [1, 0, 0],
    [-1, 0, 0],
    [0, 0, 1],
    [0, 0, -1],
];

pub(crate) fn schedule_around(state: &mut TickState, pos: BlockPos) {
    let frame = now(state);
    for step in WAKE_STEPS {
        schedule_cell(state, offset(pos, step), frame);
    }
}

fn schedule_cell(state: &mut TickState, cell: BlockPos, frame: u64) {
    let Some((fluid, level)) = scheduled_fluid(state, cell) else {
        return;
    };
    let key = [cell.x.div_euclid(16), cell.z.div_euclid(16)];
    if !state.fluid_ticks.covers(&key) {
        // The first schedule claims the whole column. Preserve its local
        // native deadlines without starting the runoff scan or consuming
        // admission; cold columns are read without materializing them.
        if let Some(chunk) = state.world.pending_fluid_chunk(cell) {
            state.fluid_ticks.hydrate_scheduled(chunk, frame);
        } else {
            let ticks = state.world.cold_scheduled_fluid_ticks(ChunkPos {
                x: key[0],
                z: key[1],
            });
            state
                .fluid_ticks
                .hydrate_scheduled_ticks(key, &ticks, frame);
        }
    }
    state.fluid_ticks.schedule_resolved(
        cell,
        (fluid, level != 0),
        frame + fluid.delay(state.dimension),
        0,
    );
}

/// Run the fluid ticks due now. New states go to the world and `writes`;
/// blocks the flow washes away drop their loot into `spawned`.
pub fn run(state: &mut TickState, writes: &mut Vec<(BlockPos, u32)>, spawned: &mut Vec<EntityId>) {
    let start = writes.len();
    let mut wave = std::mem::take(&mut state.fluid_ticks.runoff);
    wave.step(state, writes, spawned);
    state.fluid_ticks.runoff = wave;
    crate::tick::blocks::finish_writes(writes, start);
}

fn set(state: &mut TickState, writes: &mut Vec<(BlockPos, u32)>, pos: BlockPos, new: u32) {
    state.world.set_block(pos.x, pos.y, pos.z, new);
    writes.push((pos, new));
}

/// Reconcile admitted water with the bubble producer immediately below it.
/// Writes schedule the next cell above through the ordinary fluid queue.
fn update_bubble_column(state: &TickState, pos: BlockPos, current: u32, full: bool) -> Option<u32> {
    let entry = state
        .registry
        .blocks
        .by_id(mc_world::BlockStateId(current))?;
    let is_column = is_bubble_column(entry);
    if !is_column && !full {
        return None;
    }
    let below = offset(pos, [0, -1, 0]);
    let support = state.world.block_at(below.x, below.y, below.z)?;
    let support = state
        .registry
        .blocks
        .by_id(mc_world::BlockStateId(support))?;
    let drag = match support.block.id.path() {
        "soul_sand" => Some(false),
        "magma_block" => Some(true),
        "bubble_column" => support
            .properties
            .iter()
            .find(|(key, _)| key == "drag")
            .map(|(_, value)| value == "true"),
        _ => None,
    };
    let Some(drag) = drag else {
        return is_column.then_some(state.registry.states.water_levels[0]);
    };
    static UP: LazyLock<[(String, String); 1]> =
        LazyLock::new(|| [("drag".into(), "false".into())]);
    static DOWN: LazyLock<[(String, String); 1]> =
        LazyLock::new(|| [("drag".into(), "true".into())]);
    state
        .registry
        .blocks
        .by_name_and_props(&BUBBLE_COLUMN, if drag { &*DOWN } else { &*UP })
        .map(|id| id.0)
}

pub(crate) fn contains_water(state: &TickState, block: u32) -> bool {
    block != state.registry.states.air && matches!(contained(state, block), Some((Fluid::Water, _)))
}

/// Contact with the lower face is a delayed downward step, not a side reaction.
pub(crate) fn harden_lava(
    state: &mut TickState,
    pos: BlockPos,
    block: u32,
    writes: &mut Vec<(BlockPos, u32)>,
) -> bool {
    if !state.registry.states.lava_levels.contains(&block) {
        return false;
    }
    [[0, 1, 0], SIDES[0], SIDES[1], SIDES[2], SIDES[3]]
        .into_iter()
        .any(|step| contact::pay(state, pos, offset(pos, step), writes))
}

/// What flowing into `pos` does: `None` when the cell holds it back.
pub(crate) enum Flow {
    /// Air or the same fluid: write the fluid.
    Open,
    /// A block of the `washed_away_by_fluids` tag (grass, flowers, torches):
    /// washed away.
    Wash(u32),
}

/// Bucket placement: a non-colliding block is replaced (vanilla
/// `canBeReplaced(fluid)`).
pub(crate) fn flow_into(state: &TickState, pos: BlockPos, fluid: Fluid) -> Option<Flow> {
    enter(state, pos, fluid, false)
}

/// Spreading flow: vanilla `FlowingFluid.canHoldFluid`. Kelp and seagrass
/// already hold a water source and refuse spreading fluid (`LiquidBlockContainer`
/// with `canPlaceLiquid` false), so flow neither enters nor washes them.
fn spread_into(state: &TickState, pos: BlockPos, fluid: Fluid) -> Option<Flow> {
    enter(state, pos, fluid, true)
}

fn spread_into_with_block(state: &TickState, fluid: Fluid, block: u32) -> Option<Flow> {
    enter_with_block(state, fluid, true, block)
}

fn enter(state: &TickState, pos: BlockPos, fluid: Fluid, spreading: bool) -> Option<Flow> {
    let block = state.world.block_at(pos.x, pos.y, pos.z)?;
    enter_with_block(state, fluid, spreading, block)
}

fn enter_with_block(state: &TickState, fluid: Fluid, spreading: bool, block: u32) -> Option<Flow> {
    let states = &state.registry.states;
    if block == states.air {
        return Some(Flow::Open);
    }
    if let Some((other, level)) = fluid_at(states, block) {
        return (other == fluid && level != 0).then_some(Flow::Open);
    }
    // A lava bucket replaces these non-solid blocks even though their liquid
    // container refuses spreading fluid (26.3 BucketItem.emptyContents).
    if !spreading
        && fluid == Fluid::Lava
        && state
            .registry
            .blocks
            .by_id(mc_world::BlockStateId(block))
            .is_some_and(|entry| water_plant(entry.block.id.path()))
    {
        return Some(Flow::Wash(block));
    }
    // Vanilla 26.3 `FlowingFluid.canHoldFluid`: only tagged blocks give way, and
    // `LiquidBlockContainer`s (kelp, seagrass, waterloggable blocks) hold a
    // flow back; the table already excludes them. Everything else blocks.
    state
        .registry
        .washed_by_fluids
        .get(block as usize)
        .copied()
        .unwrap_or(false)
        .then_some(Flow::Wash(block))
}

/// Search all open sides together, out to the first step plus four more
/// (two more for slow lava). Equal shortest paths can merge: each cell
/// carries the union of their first steps until its whole layer is ready.
/// A longer path to the same cell cannot win, even with backtracking.
fn downhill_sides(state: &TickState, origin: BlockPos, fluid: Fluid, open: u8) -> u8 {
    if open.is_power_of_two() {
        return open;
    }
    const RADIUS: i32 = 5;
    const WIDTH: i32 = 2 * RADIUS + 1;
    const VISITED: u8 = u8::MAX;
    let limit = if fluid == Fluid::Lava && state.dimension != crate::dimensions::Dimension::Nether {
        2
    } else {
        RADIUS - 1
    };
    let index = |p: BlockPos| {
        let x = p.x - origin.x + RADIUS;
        let z = p.z - origin.z + RADIUS;
        (z * WIDTH + x) as usize
    };
    let mut paths = [0u8; (WIDTH * WIDTH) as usize];
    paths[index(origin)] = VISITED;
    // A Manhattan disk contains 4 * (1 + ... + RADIUS) non-centre cells.
    let mut queue = [origin; (2 * RADIUS * (RADIUS + 1)) as usize];
    let mut tail = 0;
    for (i, step) in SIDES.into_iter().enumerate() {
        if open & (1 << i) != 0 {
            let side = offset(origin, step);
            paths[index(side)] = 1 << i;
            queue[tail] = side;
            tail += 1;
        }
    }
    let mut head = 0;
    for depth in 0..=limit {
        let end = tail;
        let mut best = 0;
        while head < end {
            let pos = queue[head];
            head += 1;
            let routes = std::mem::replace(&mut paths[index(pos)], VISITED);
            let below = offset(pos, [0, -1, 0]);
            if vessel_active(state, below)
                && spread_into(state, below, fluid).is_some()
                && passage(state, pos, below)
            {
                best |= routes;
            }
            if best != 0 || depth == limit {
                continue;
            }
            for step in SIDES {
                let side = offset(pos, step);
                let mask = &mut paths[index(side)];
                if *mask == VISITED
                    || !vessel_active(state, side)
                    || spread_into(state, side, fluid).is_none()
                    || !passage(state, pos, side)
                {
                    continue;
                }
                if *mask == 0 {
                    queue[tail] = side;
                    tail += 1;
                }
                *mask |= routes;
            }
        }
        if best != 0 {
            return best;
        }
    }
    open
}

/// First affected block for the item POV preview. The actual click carries
/// the complete transfer, not just this projection.
pub fn bucket_target(
    state: &TickState,
    eye: [f64; 3],
    yaw: f32,
    pitch: f32,
    carried: Option<Fluid>,
) -> Option<(BlockPos, u32)> {
    let hit = bucket_clip(state, eye, yaw, pitch, carried, 4.5)?;
    let change = bucket_change(state, hit, carried, false)?;
    Some((change.pos, change.new))
}

fn bucket_clip(
    state: &TickState,
    eye: [f64; 3],
    yaw: f32,
    pitch: f32,
    carried: Option<Fluid>,
    reach: f64,
) -> Option<crate::pov_ray::Hit> {
    let mode = if carried.is_none() {
        crate::pov_ray::FluidClip::Pickup
    } else {
        crate::pov_ray::FluidClip::None
    };
    crate::pov_ray::clip(state, eye, yaw, pitch, mode, reach)
}

/// A bounded FIFO of admitted faces doubles as the immutable volume fence.
/// A full cell between two free spaces is a read, never a second source.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Portion {
    pos: BlockPos,
    before: u16,
    after: u16,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BucketChange {
    pub(crate) pos: BlockPos,
    pub(crate) new: u32,
    trigger_pos: BlockPos,
    pool: Option<(Fluid, Vec<Portion>)>,
    pub(crate) washed: Option<u32>,
}

pub(crate) fn vessel_active(state: &TickState, pos: BlockPos) -> bool {
    hydro::active(state, pos) && !state.world.write_refused(pos.x, pos.z)
}

pub(crate) fn vessel_active_with_block(state: &TickState, pos: BlockPos, block: u32) -> bool {
    hydro::active_with_block(state, pos, block) && !state.world.write_refused(pos.x, pos.z)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PoolUse {
    Pour,
    Draw,
    Contact,
}

impl BucketChange {
    pub(crate) fn fixed(pos: BlockPos, new: u32) -> Self {
        Self {
            pos,
            new,
            trigger_pos: pos,
            pool: None,
            washed: None,
        }
    }

    fn pool(
        state: &TickState,
        origin: BlockPos,
        kind: Fluid,
        amount: u16,
        exchange: PoolUse,
    ) -> Option<Self> {
        let pour = exchange == PoolUse::Pour;
        let mut cells = Vec::<Portion>::new();
        let mut remaining = amount;
        let mut head = 0;
        // Dry space accepts a pour. A falling trace may itself be the
        // contact face, but neither can bridge to a remote pool.
        let admit = |cells: &mut Vec<Portion>, remaining: &mut u16, pos: BlockPos| {
            if !vessel_active(state, pos) || cells.iter().any(|cell| cell.pos == pos) {
                return;
            }
            let Some(before) = hydro::free(state, pos, kind) else {
                return;
            };
            if before < hydro::LAYER {
                if !pour
                    && !(exchange == PoolUse::Contact
                        && pos == origin
                        && kind == Fluid::Lava
                        && before > 0)
                {
                    return;
                }
            } else {
                let id = state.world.block_at(pos.x, pos.y, pos.z).unwrap();
                if fluid_at(&state.registry.states, id).is_none_or(|(_, level)| {
                    level >= 8 && !(exchange == PoolUse::Contact && pos == origin)
                }) {
                    return;
                }
            }
            let capacity = if pour { hydro::BUCKET - before } else { before };
            let moved = capacity.min(*remaining);
            *remaining -= moved;
            cells.push(Portion {
                pos,
                before,
                after: if pour { before + moved } else { before - moved },
            });
        };
        admit(&mut cells, &mut remaining, origin);
        while remaining != 0 && head < cells.len() && cells.len() < 8 {
            let cell = &cells[head];
            head += 1;
            // A film can accept a deposit, but never bridges a dry break.
            if cell.before < hydro::LAYER && cell.pos != origin {
                continue;
            }
            let from = cell.pos;
            for step in [
                SIDES[0],
                SIDES[1],
                SIDES[2],
                SIDES[3],
                [0, -1, 0],
                [0, 1, 0],
            ] {
                if exchange == PoolUse::Contact && step[1] != 0 {
                    break;
                }
                let pos = offset(from, step);
                if vessel_active(state, pos) && passage(state, from, pos) {
                    admit(&mut cells, &mut remaining, pos);
                }
                if remaining == 0 || cells.len() == 8 {
                    break;
                }
            }
        }
        if remaining != 0 {
            return None;
        }
        let first = cells.iter().find(|cell| cell.before != cell.after)?;
        let mut change = Self::fixed(first.pos, hydro::projection(state, kind, first.after));
        change.pool = Some((kind, cells));
        Some(change)
    }

    pub(crate) fn draw(state: &TickState, pos: BlockPos, q: u16) -> Option<(Self, Fluid)> {
        if !vessel_active(state, pos) {
            return None;
        }
        let id = state.world.block_at(pos.x, pos.y, pos.z)?;
        if let Some((kind, _)) = fluid_at(&state.registry.states, id) {
            if q == hydro::BOTTLE && kind != Fluid::Water {
                return None;
            }
            return Some((Self::pool(state, pos, kind, q, PoolUse::Draw)?, kind));
        }
        // A wet carrier is indivisible. It pays a bucket by actually drying;
        // it is never part of the neighbouring free stock.
        if q != hydro::BUCKET || contained(state, id) != Some((Fluid::Water, 0)) {
            return None;
        }
        let dry = waterlogged(state, id, false).or_else(|| {
            let entry = state.registry.blocks.by_id(mc_world::BlockStateId(id))?;
            is_bubble_column(entry).then_some(state.registry.states.air)
        })?;
        Some((Self::fixed(pos, dry), Fluid::Water))
    }

    pub(crate) fn apply(&self, state: &mut TickState, writes: &mut Vec<(BlockPos, u32)>) {
        if let Some((kind, cells)) = &self.pool {
            for cell in cells {
                if cell.before != cell.after {
                    hydro::write(state, cell.pos, *kind, cell.after, writes);
                }
            }
        } else if let Some((kind, 0)) = fluid_at(&state.registry.states, self.new) {
            hydro::write(state, self.pos, kind, hydro::BUCKET, writes);
        } else {
            set(state, writes, self.pos, self.new);
        }
    }
}

// BucketItem.use chooses a LiquidBlockContainer before emptyContents checks
// whether it accepts water. Even a double slab is a container for that choice.
fn water_container(state: &TickState, block: u32) -> bool {
    state
        .registry
        .blocks
        .by_id(mc_world::BlockStateId(block))
        .is_some_and(|entry| {
            water_plant(entry.block.id.path())
                || entry.properties.iter().any(|(key, _)| key == "waterlogged")
        })
}

fn bucket_change(
    state: &TickState,
    hit: crate::pov_ray::Hit,
    carried: Option<Fluid>,
    sneaking: bool,
) -> Option<BucketChange> {
    let pos = hit.pos;
    let block = state.world.block_at(pos.x, pos.y, pos.z)?;
    if !vessel_active(state, pos) {
        return None;
    }
    let Some(fluid) = carried else {
        return BucketChange::draw(state, pos, hydro::BUCKET).map(|(change, _)| change);
    };
    let adjacent = offset(pos, hit.face);
    let container = fluid == Fluid::Water && water_container(state, block);
    if container && !sneaking {
        if water_level(&state.registry, block).is_some() {
            return None;
        }
        if let Some(new) = waterlogged(state, block, true) {
            return Some(BucketChange::fixed(pos, new));
        }
        return None;
    }
    let mut change = bucket_previous(state, adjacent, fluid)?;
    if container {
        change.trigger_pos = pos;
    }
    Some(change)
}

#[path = "fluid_buckets.rs"]
mod buckets;
pub use buckets::Exchange;
pub(crate) use buckets::{
    BucketRay, Transfer, capture_mob, cauldron, cauldron_click, plan_cauldron, vessel_item,
};

/// A bucket must fit in full. A partial or full pool may accept the balance
/// through connected faces; a different liquid or a wet carrier never does.
pub(crate) fn bucket_previous(
    state: &TickState,
    previous: BlockPos,
    fluid: Fluid,
) -> Option<BucketChange> {
    if !vessel_active(state, previous) {
        return None;
    }
    let open = state.world.block_at(previous.x, previous.y, previous.z)?;
    if hydro::free(state, previous, fluid).is_some() {
        return BucketChange::pool(state, previous, fluid, hydro::BUCKET, PoolUse::Pour);
    }
    if state.world.hydro.cells.get(previous).is_some()
        || fluid_at(&state.registry.states, open).is_some()
        || water_level(&state.registry, open).is_some()
    {
        return None;
    }
    if fluid == Fluid::Water && water_container(state, open) {
        return Some(BucketChange::fixed(
            previous,
            waterlogged(state, open, true)?,
        ));
    }
    if state
        .registry
        .blocks
        .by_id(mc_world::BlockStateId(open))
        .is_some_and(|entry| matches!(entry.block.id.path(), "powder_snow" | "ice" | "frosted_ice"))
    {
        return None;
    }
    let Flow::Wash(block) = flow_into(state, previous, fluid)? else {
        return None;
    };
    let mut change = BucketChange::fixed(previous, fluid.source(&state.registry.states));
    change.washed = Some(block);
    Some(change)
}
