//! Rain is a transfer from one finite atmosphere. The paid prefix advances
//! independently of residency. Only block-active receivers run surface work.
use super::surface;
use crate::boundary::{BlockChange, BlockPos, ChangeSet, ChunkPos};
use crate::commands::Weather;
use crate::fluids::Fluid;
use crate::fluids::hydro::{self, Atmosphere, Catchment, Column, Hydrology};
use crate::tick::TickState;
use crate::world::ChunkWorld;
use rustc_hash::{FxHashMap, FxHashSet};
use std::collections::BTreeMap;

#[path = "weather_receivers.rs"]
mod receivers;

const AREA: u64 = 256;
const PERIOD: u16 = 6_000;
// Three quanta per 200 clear simulation steps = 7.5 litres per day.
const SERVICE: u64 = 200;
type Writes = Vec<(BlockPos, u32)>;

pub(crate) fn initial_hydrology(dimension: u32) -> Hydrology {
    let mut hydro = Hydrology::default();
    if dimension == crate::native_checkpoint::dimension_id(crate::dimensions::Dimension::Overworld)
    {
        hydro.atmosphere.cloud_q = 2_611_200_000;
    }
    hydro
}

/// Called at the actual insertion boundary, not on a request, a generated
/// baseline, an activation or a view. Ordinals are append-only in each world.
pub(crate) fn register(hydro: &mut Hydrology, pos: ChunkPos) {
    let key = [pos.x, pos.z];
    if hydro.catchments.get(key).is_none() {
        let first = area(hydro);
        hydro.catchments.put(
            key,
            Some(Catchment {
                first,
                anchor: hydro.atmosphere.rain_prefix,
            }),
        );
    }
}

fn area(hydro: &Hydrology) -> u64 {
    (hydro.catchments.rows.len() as u64)
        .checked_mul(AREA)
        .expect("rain catchment area overflow")
}

pub(crate) struct Debt {
    pub(crate) ordinal: u64,
    pub(crate) anchor: u64,
    pub(crate) q: u64,
}

pub(crate) fn debt(hydro: &Hydrology, [x, z]: [i32; 2]) -> Option<Debt> {
    let basin = hydro.catchments.get([x.div_euclid(16), z.div_euclid(16)])?;
    Some(interval(hydro, basin, [x, z]))
}

fn interval(hydro: &Hydrology, basin: Catchment, [x, z]: [i32; 2]) -> Debt {
    let ordinal = basin.first + (z.rem_euclid(16) * 16 + x.rem_euclid(16)) as u64;
    let anchor = hydro.columns.get([x, z]).map_or(basin.anchor, |c| c.anchor);
    let now = hydro.atmosphere.rain_prefix + u64::from(ordinal < hydro.atmosphere.cursor);
    Debt {
        ordinal,
        anchor,
        q: now
            .checked_sub(anchor)
            .expect("rain anchor ahead of payment"),
    }
}

fn intensity(seed: i64, step: u64) -> u16 {
    let mut rng = crate::natural_spawn::Rng(seed as u64 ^ step.wrapping_mul(0x94D0_49BB_1331_11EB));
    match rng.below(100) {
        0..50 => 2,
        50..90 => 10,
        90..99 => 35,
        _ => 125,
    }
}

fn advance(hydro: &mut Hydrology) {
    let sky = &mut hydro.atmosphere;
    sky.step = sky.step.checked_add(1).expect("rain clock overflow");
    if let Some(q) = hydro.vapour.get(sky.step) {
        sky.cloud_q = sky.cloud_q.checked_add(q).expect("cloud volume overflow");
        hydro.vapour.put(sky.step, None);
    }
}

/// A shortfall consumes the whole demand interval, not future condensation.
/// Retain only the fractional time. At most one q per column per step.
fn pay(sky: &mut Atmosphere, area: u64, seed: i64) -> bool {
    if sky.rate == 0 {
        sky.rate = intensity(seed, sky.step);
    }
    sky.fraction += sky.rate * 48;
    if sky.fraction < PERIOD {
        return false;
    }
    sky.fraction -= PERIOD;
    let q = area.min(sky.cloud_q);
    if q == 0 {
        return false;
    }
    let end = sky.cursor.checked_add(q).expect("rain address overflow");
    let prefix = sky
        .rain_prefix
        .checked_add(end / area)
        .expect("rain prefix overflow");
    let owed = sky.owed_q.checked_add(q).expect("rain debt overflow");
    sky.cursor = end % area;
    sky.rain_prefix = prefix;
    sky.owed_q = owed;
    sky.cloud_q -= q;
    true
}

/// No volumes here: only the addresses to visit on a chunk's return. Restore
/// installs absolute hydro tables before admission; build from those once.
#[derive(Default)]
pub(crate) struct Addresses {
    by_chunk: Option<FxHashMap<[i32; 2], FxHashSet<BlockPos>>>,
}

fn chunk(pos: BlockPos) -> [i32; 2] {
    [pos.x.div_euclid(16), pos.z.div_euclid(16)]
}

fn addresses(world: &mut ChunkWorld) -> &mut FxHashMap<[i32; 2], FxHashSet<BlockPos>> {
    world.rain_addresses.by_chunk.get_or_insert_with(|| {
        let mut by_chunk = FxHashMap::<_, FxHashSet<_>>::default();
        for &pos in world.hydro.held.rows.keys() {
            by_chunk.entry(chunk(pos)).or_default().insert(pos);
        }
        by_chunk
    })
}

fn hold(world: &mut ChunkWorld, pos: BlockPos, q: Option<u64>) {
    if world.hydro.held.get(pos).is_some() != q.is_some() {
        let index = addresses(world);
        let key = chunk(pos);
        if q.is_some() {
            index.entry(key).or_default().insert(pos);
        } else if let Some(entries) = index.get_mut(&key) {
            entries.remove(&pos);
            if entries.is_empty() {
                index.remove(&key);
            }
        }
    }
    world.hydro.held.put(pos, q);
}

fn restore_addresses(state: &mut TickState, entering: &[ActiveKey], writes: &mut Writes) {
    let world = &mut state.world;
    if entering.is_empty() || world.hydro.held.rows.is_empty() {
        return;
    }
    let index = addresses(world);
    let mut held = Vec::new();
    for (_, key) in entering {
        if let Some(positions) = index.get(key) {
            held.extend(positions.iter().copied());
        }
    }
    held.sort_unstable_by_key(|pos| (pos.x, pos.z, pos.y));
    for pos in held {
        receivers::restore(state, pos, writes);
    }
}

// Group by immutable phase so a clear tick ranges over its own chunks,
// not the whole simulation distance.
type ActiveKey = (u64, [i32; 2]);

fn active_key(world: &ChunkWorld, key: [i32; 2]) -> Option<ActiveKey> {
    let basin = world.hydro.catchments.get(key)?;
    Some((basin.first / AREA % SERVICE, key))
}

/// Derivable exposure index. Active consumable targets must see the same
/// prefix on both sides of a seam. Inert surfaces need no per-drop writes:
/// close them at a staggered runoff window, or earlier on edit or admission.
#[derive(Default)]
pub(super) struct Work {
    revision: Option<u64>,
    active: BTreeMap<ActiveKey, Vec<BlockPos>>,
    overlay: FxHashSet<(i32, i32)>,
    indexed: bool,
}

fn positions([cx, cz]: [i32; 2]) -> impl Iterator<Item = [i32; 2]> {
    (0..16).flat_map(move |dz| (0..16).map(move |dx| [cx * 16 + dx, cz * 16 + dz]))
}

fn index(
    state: &TickState,
    overlay: &FxHashSet<(i32, i32)>,
    key: [i32; 2],
    targets: &mut Vec<BlockPos>,
) {
    targets.clear();
    for [x, z] in positions(key) {
        if let Some(pos) = surface::rain_top(&state.world, overlay.contains(&(x, z)), x, z)
            && receivers::direct(&state.world, pos)
        {
            targets.push(pos);
        }
    }
}

/// Close a whole chunk as one serial operation. Read lagging columns from
/// the old catchment; write exceptions against its new common paid anchor.
/// In particular a rainless or empty biome needs no 256-row journal fanout.
fn sweep(
    state: &mut TickState,
    overlay: &FxHashSet<(i32, i32)>,
    key: [i32; 2],
    service: Option<bool>,
    writes: &mut Writes,
    quiet: &mut Vec<BlockPos>,
) {
    let old = state
        .world
        .hydro
        .catchments
        .get(key)
        .expect("admitted rain area");
    let anchor = state.world.hydro.atmosphere.rain_prefix;
    if old.anchor != anchor {
        state
            .world
            .hydro
            .catchments
            .put(key, Some(Catchment { anchor, ..old }));
    }
    let mut evaporated = Vec::new();
    for [x, z] in positions(key) {
        let due = interval(&state.world.hydro, old, [x, z]);
        if due.q == 0
            && old.anchor != anchor
            && let Some(column) = state.world.hydro.columns.get([x, z])
        {
            store(&mut state.world, [x, z], column);
        }
        if due.q == 0 && service.is_none() {
            continue;
        }
        let top = surface::rain_top(&state.world, overlay.contains(&(x, z)), x, z);
        if due.q != 0 {
            receivers::close(state, [x, z], top, due, writes);
        }
        if let Some(clear) = service {
            receivers::service(state, [x, z], top, clear, writes, quiet, &mut evaporated);
        }
    }
    if evaporated.is_empty() {
        return;
    }
    let losses: FxHashMap<BlockPos, u16> = evaporated
        .iter()
        .map(|&(pos, loss, _)| (pos, loss))
        .collect();
    let mut wake = Vec::new();
    for &(pos, loss, changed) in &evaporated {
        for [dx, dz] in [[1, 0], [-1, 0], [0, 1], [0, -1]] {
            let next = BlockPos {
                x: pos.x + dx,
                z: pos.z + dz,
                ..pos
            };
            if !state
                .world
                .is_block_active(next.x.div_euclid(16), next.z.div_euclid(16))
            {
                continue;
            }
            let Some(q) = hydro::free(state, next, Fluid::Water).filter(|&q| q >= hydro::LAYER)
            else {
                continue;
            };
            if losses.get(&next) == Some(&loss) {
                continue;
            }
            let exposed = surface::rain_top(
                &state.world,
                overlay.contains(&(next.x, next.z)),
                next.x,
                next.z,
            ) == Some(next);
            if !changed && !losses.contains_key(&next) && exposed && q.min(3) == loss {
                continue;
            }
            wake.push(pos);
            break;
        }
    }
    for pos in wake {
        crate::fluids::schedule_around(state, pos);
    }
}

impl Work {
    fn refresh(&mut self, state: &mut TickState, writes: &mut Writes) {
        let revision = state.world.active_revision();
        if self.revision == Some(revision) {
            return;
        }
        self.revision = Some(revision);
        self.active
            .retain(|&(_, [x, z]), _| state.world.is_block_active(x, z));
        let mut entering: Vec<_> = state
            .world
            .active_positions()
            .filter(|pos| state.world.is_block_active(pos.x, pos.z))
            .filter_map(|pos| active_key(&state.world, [pos.x, pos.z]))
            .filter(|key| !self.active.contains_key(key))
            .collect();
        entering.sort_unstable();
        if !entering.is_empty() && (self.indexed || state.world.hydro.atmosphere.owed_q != 0) {
            surface::overlay_columns(state, &mut self.overlay);
        }
        for &(phase, key) in &entering {
            let targets = self.active.entry((phase, key)).or_default();
            if self.indexed {
                index(state, &self.overlay, key, targets);
            }
            if state.world.hydro.atmosphere.owed_q != 0 {
                let mut quiet = Vec::new();
                sweep(state, &self.overlay, key, None, writes, &mut quiet);
            }
        }
        // Pay the current sky line before changing any old receiver's block:
        // its write must not seal the new sky's interval a second time.
        restore_addresses(state, &entering, writes);
    }

    fn expose(&mut self, state: &mut TickState) {
        if !self.indexed {
            surface::overlay_columns(state, &mut self.overlay);
            for (&(_, key), targets) in &mut self.active {
                index(state, &self.overlay, key, targets);
            }
            self.indexed = true;
            state.world.rain_edits.clear();
        } else if !state.world.rain_edits.is_empty() {
            surface::overlay_columns(state, &mut self.overlay);
            let mut edits = std::mem::take(&mut state.world.rain_edits);
            for [x, z] in edits.drain() {
                let chunk = [x.div_euclid(16), z.div_euclid(16)];
                let Some(targets) =
                    active_key(&state.world, chunk).and_then(|k| self.active.get_mut(&k))
                else {
                    continue;
                };
                let top = surface::rain_top(&state.world, self.overlay.contains(&(x, z)), x, z)
                    .filter(|&pos| receivers::direct(&state.world, pos));
                match (targets.binary_search_by_key(&(z, x), |p| (p.z, p.x)), top) {
                    (Ok(i), Some(pos)) => targets[i] = pos,
                    (Err(i), Some(pos)) => targets.insert(i, pos),
                    (Ok(i), None) => {
                        targets.remove(i);
                    }
                    (Err(_), None) => {}
                }
            }
            state.world.rain_edits = edits;
        }
    }

    fn service(
        &mut self,
        state: &mut TickState,
        paid: bool,
        clear: bool,
        writes: &mut Writes,
        quiet: &mut Vec<BlockPos>,
    ) {
        let sky = state.world.hydro.atmosphere;
        let clock = if clear { sky.clear_steps } else { sky.step };
        // Finish both sides of every seam on the same paid prefix before
        // any lip is allowed to discharge to a neighbouring pool.
        if paid {
            for &pos in self.active.values().flatten() {
                let key = [pos.x, pos.z];
                if let Some(due) = debt(&state.world.hydro, key).filter(|d| d.q != 0) {
                    receivers::close(state, key, Some(pos), due, writes);
                }
            }
        }
        let phase = clock % SERVICE;
        let window = (phase, [i32::MIN; 2])..=(phase, [i32::MAX; 2]);
        let mut chunks = self.active.range(window).peekable();
        if chunks.peek().is_some() {
            surface::overlay_columns(state, &mut self.overlay);
            for (&(_, key), _) in chunks {
                sweep(state, &self.overlay, key, Some(clear), writes, quiet);
            }
        }
    }
}

/// Membership changes may happen several times per tick, even in a hold.
/// Reconcile the old prefix before input, physics and the first snapshot.
pub(crate) fn admit(state: &mut TickState, changes: &mut ChangeSet) {
    if !state.dimension.has_weather()
        || state.weather_work.rain.revision == Some(state.world.active_revision())
    {
        return;
    }
    let mut work = std::mem::take(&mut state.weather_work.rain);
    let mut writes = Vec::new();
    work.refresh(state, &mut writes);
    state.weather_work.rain = work;
    crate::fluids::schedule(state, &writes);
    changes.blocks.extend(
        writes
            .into_iter()
            .map(|(position, state)| BlockChange { position, state }),
    );
}

/// Sole running-step boundary, after accepted writes and before farm and flow.
#[cfg(test)]
pub(crate) fn step(state: &mut TickState, writes: &mut Writes) {
    let _ = step_quiet(state, writes);
}

/// Run the same step and return block writes whose fractional surface loss
/// must not re-wake every pool in the dimension's generic write schedule.
pub(crate) fn step_quiet(state: &mut TickState, writes: &mut Writes) -> Vec<BlockPos> {
    advance(&mut state.world.hydro);
    let mut quiet = Vec::new();
    if !state.dimension.has_weather() {
        return quiet;
    }
    let mut work = std::mem::take(&mut state.weather_work.rain);
    work.refresh(state, writes);
    let clear = state.weather.0 == Weather::Clear;
    let paid = if clear {
        let sky = &mut state.world.hydro.atmosphere;
        sky.rate = 0;
        sky.clear_steps = sky
            .clear_steps
            .checked_add(1)
            .expect("clear rain clock overflow");
        work.indexed = false;
        false
    } else {
        let n = area(&state.world.hydro);
        let seed = state.world.seed();
        pay(&mut state.world.hydro.atmosphere, n, seed)
    };
    if paid {
        work.expose(state);
    }
    work.service(state, paid, clear, writes, &mut quiet);
    state.weather_work.rain = work;
    quiet
}

/// At an ordinary edit there is no permission to run a dormant simulation.
/// Seal the paid interval against the old top, not the replacement roof.
pub(crate) fn before_write(world: &mut ChunkWorld, pos: BlockPos, next: u32) {
    let key = [pos.x, pos.z];
    let geometry = world.geometry();
    if !(geometry.min_y()..geometry.max_y()).contains(&pos.y) {
        return;
    }
    let [cx, cz] = chunk(pos);
    if !world.has_chunk(cx, cz) {
        // A new serial edit can precede off-tick admission. There is no
        // authoritative old surface here; never load it or touch known holds.
        // Journal replay bypasses this path entirely.
        if let Some(due) = debt(&world.hydro, key).filter(|d| d.q != 0) {
            let column = world.hydro.columns.get(key).unwrap_or_default();
            retire(world, key, column, due, true);
        }
        return;
    }
    let pot = |id| {
        world
            .registry()
            .by_id(mc_world::BlockStateId(id))
            .is_some_and(|b| matches!(b.block.id.path(), "cauldron" | "water_cauldron"))
    };
    let same_pot = pot(next) && world.block_at(pos.x, pos.y, pos.z).is_some_and(pot);
    if !same_pot && let Some(q) = world.hydro.held.get(pos) {
        let mut column = world
            .hydro
            .columns
            .get(key)
            .expect("addressed rain payment");
        retain(&mut column, pos.y, q);
        world.hydro.columns.put(key, Some(column));
        hold(world, pos, None);
    }
    if world.hydro.atmosphere.owed_q == 0 {
        return;
    }
    let Some(due) = debt(&world.hydro, key).filter(|d| d.q != 0) else {
        return;
    };
    let top = surface::rain_top(world, !world.overlay_is_empty(), pos.x, pos.z);
    let mut column = world.hydro.columns.get(key).unwrap_or_default();
    let Some(old) = top.filter(|p| {
        world.biome_at(p.x, p.y, p.z).is_some_and(|biome| {
            surface::climate(biome.as_str(), p.y) == surface::Precipitation::Rain
        })
    }) else {
        retire(world, key, column, due, true);
        return;
    };
    if (old != pos || same_pot) && receivers::direct(world, old) {
        let held = world.hydro.held.get(old).unwrap_or(0);
        let total = held.checked_add(due.q).expect("addressed rain overflow");
        hold(world, old, Some(total));
    } else {
        // The old receiver disappeared, or this was already an inert roof.
        // A replacement at the same address must not inherit a withdrawal.
        retain(&mut column, old.y, due.q);
    }
    retire(world, key, column, due, false);
}

/// Only discharged water joins this column's drain. Never pump the drain up
/// to a higher roof, or use it to reimburse a replacement receiver.
fn retain(column: &mut Column, y: i32, q: u64) {
    if q != 0 {
        column.y = if column.runoff_q == 0 {
            y
        } else {
            column.y.min(y)
        };
        column.runoff_q = column
            .runoff_q
            .checked_add(q)
            .expect("rain runoff overflow");
    }
}

fn retire(world: &mut ChunkWorld, key: [i32; 2], mut column: Column, due: Debt, refund: bool) {
    column.anchor = due.anchor + due.q;
    let sky = &mut world.hydro.atmosphere;
    if refund {
        sky.cloud_q = sky
            .cloud_q
            .checked_add(due.q)
            .expect("cloud refund overflow");
    }
    sky.owed_q = sky.owed_q.checked_sub(due.q).expect("rain paid twice");
    store(world, key, column);
}

fn store(world: &mut ChunkWorld, [x, z]: [i32; 2], column: Column) {
    let key = [x.div_euclid(16), z.div_euclid(16)];
    let compact = column.runoff_q == 0
        && world
            .hydro
            .catchments
            .get(key)
            .is_some_and(|c| column.anchor == c.anchor)
        && (world.hydro.held.rows.is_empty()
            || !addresses(world)
                .get(&key)
                .is_some_and(|held| held.iter().any(|pos| pos.x == x && pos.z == z)));
    world
        .hydro
        .columns
        .put([x, z], (!compact).then_some(column));
}

#[cfg(test)]
#[path = "weather_rain_tests.rs"]
mod tests;
