//! Farmer work: vanilla farmers harvest mature crops, replant them and bake
//! bread from wheat. That produce is the village food supply that willingness
//! to breed (`brain::willing`) and `share_food` consume.
//!
//! A farmer bound to a certified Farmer workshop walks its farm: a resumable
//! cursor sweeps the certificate volume for the nearest mature crop, the
//! selected crop becomes the normal navigation target, and it is broken and
//! replanted within [`FARM_REACH`]. Unbound farmers keep the original
//! [`REACH`]-block local scan.
use super::VillagerState;
use crate::boundary::{BlockChange, BlockPos, ChangeSet};
use crate::entities::EntitySlot;
use crate::settlements::buildings::{self, BuildingKind};
use crate::tick::TickState;
use mc_data::ItemStack;
use mc_script::ScriptWorldBounds;
use mc_villager::{Activity, VillagerProfession};

mod approach;

/// Block scan radius of an unbound farmer around its feet.
const REACH: i32 = 4;
/// Certificate cells probed per brain decision; the cursor lives in [`Progress`].
pub(super) const SCAN_PROBES: u32 = 128;
/// A bound farmer breaks its selected crop only from this distance.
const FARM_REACH: f64 = 2.0;
/// Ticks between harvest attempts of one working farmer.
const PERIOD: u64 = 40;
const WHEAT_PER_BREAD: i32 = 3;

/// Resumable certified-farm sweep: cursor over the certificate volume, the
/// nearest mature crop of the current sweep, and the crop being walked to.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Progress {
    pub building: u64,
    pub revision: u64,
    pub bounds: Option<ScriptWorldBounds>,
    pub cursor: u32,
    pub origin: Option<[i32; 3]>,
    pub best: Option<(i64, BlockPos)>,
    pub target: Option<BlockPos>,
    /// One completed search for this approach. A deferred search has no result.
    route_found: Option<bool>,
    evidence: approach::Evidence,
}

impl Progress {
    pub(super) fn searched(&mut self, found: bool, exhausted: bool, changed: bool) {
        if changed || (!found && exhausted) {
            self.evidence = approach::Evidence::default();
        }
        self.route_found = (found || !exhausted).then_some(found);
    }
}

/// The crop a certified farmer is walking to, if any. The brain forwards it as
/// the ordinary worker navigation target.
pub(super) fn target(v: &VillagerState) -> Option<BlockPos> {
    v.harvest_progress.target
}

/// Certificate extents, bounded exactly like certification: at most 64 blocks
/// per axis and 32768 cells, so one sweep is finite and cheap.
fn dimensions(bounds: ScriptWorldBounds) -> Option<[u32; 3]> {
    let mut dims = [0u32; 3];
    for (axis, dim) in dims.iter_mut().enumerate() {
        let span = i64::from(bounds.max[axis]) - i64::from(bounds.min[axis]) + 1;
        *dim = u32::try_from(span).ok()?;
        if *dim == 0 || *dim > 64 {
            return None;
        }
    }
    (u64::from(dims[0]) * u64::from(dims[1]) * u64::from(dims[2]) <= 32768).then_some(dims)
}

fn cell(bounds: ScriptWorldBounds, dims: [u32; 3], index: u32) -> BlockPos {
    let plane = dims[1] * dims[2];
    let x = index / plane;
    let rest = index % plane;
    BlockPos {
        x: bounds.min[0] + x as i32,
        y: bounds.min[1] + (rest % dims[1]) as i32,
        z: bounds.min[2] + (rest / dims[1]) as i32,
    }
}

fn distance_sq(origin: [i32; 3], pos: BlockPos) -> i64 {
    [pos.x, pos.y, pos.z]
        .into_iter()
        .zip(origin)
        .map(|(p, o)| i64::from(p) - i64::from(o))
        .map(|d| d * d)
        .sum()
}

fn inside(bounds: ScriptWorldBounds, pos: BlockPos) -> bool {
    [pos.x, pos.y, pos.z]
        .into_iter()
        .enumerate()
        .all(|(axis, value)| (bounds.min[axis]..=bounds.max[axis]).contains(&value))
}

/// Probe at most [`SCAN_PROBES`] certificate cells from the cursor, keeping the
/// nearest mature crop of the sweep measured from its origin. Returns whether
/// the whole volume has now been swept.
fn sweep(
    state: &TickState,
    slot: EntitySlot,
    v: &mut VillagerState,
    bounds: ScriptWorldBounds,
    dims: [u32; 3],
    feet: BlockPos,
) -> bool {
    let total = dims[0] * dims[1] * dims[2];
    let after = v.harvest_progress.resume_after(state);
    if v.harvest_progress.cursor == 0 {
        if after.is_none() {
            v.harvest_progress.origin = Some([feet.x, feet.y, feet.z]);
        }
        v.harvest_progress.best = None;
    }
    let origin = v
        .harvest_progress
        .origin
        .unwrap_or([feet.x, feet.y, feet.z]);
    // Keep the same origin across failed approaches. The sweep's x/z/y tie
    // order gives a strict lower bound, not a blacklist that can fill up.
    let lower = after.map(|p| (distance_sq(origin, p), p.x, p.z, p.y));
    let cursor = v.harvest_progress.cursor;
    let end = cursor.saturating_add(SCAN_PROBES).min(total);
    // Fold the bounded candidate batch in certificate order. Only improving,
    // unreserved crops need a stance query; publish the winner once per slice.
    let mut best = v.harvest_progress.best;
    for index in cursor..end {
        let pos = cell(bounds, dims, index);
        let distance = distance_sq(origin, pos);
        if best.is_some_and(|(best, _)| best <= distance)
            || lower.is_some_and(|key| (distance, pos.x, pos.z, pos.y) <= key)
        {
            continue;
        }
        if mature_crop(state, pos)
            .is_some_and(|(item, count, _)| !crop_deferred(state, slot, v, item, count))
            && approach::has_stand(state, slot, pos)
        {
            best = Some((distance, pos));
        }
    }
    v.harvest_progress.best = best;
    v.harvest_progress.cursor = end;
    end == total
}

/// Crop block path, its item, and the items one mature plant yields.
pub(crate) const CROPS: [(&str, &str, i32); 4] = [
    ("wheat", "wheat", 1),
    ("carrots", "carrot", 3),
    ("potatoes", "potato", 3),
    ("beetroots", "beetroot", 1),
];

/// The seed one of those crops leaves when it is reaped or uprooted.
#[must_use]
pub(crate) fn crop_seed(path: &str) -> Option<&'static str> {
    match path {
        "wheat" => Some("wheat_seeds"),
        "beetroots" => Some("beetroot_seeds"),
        _ => None,
    }
}

pub(crate) type CropYield = (Option<(&'static str, i32)>, Option<&'static str>);

/// Produce and seed of one crop block: `(produce, seed)` for the item of a
/// plant reaped `ripe` (a mature plant) or uprooted (an immature one). The one
/// table both the settlement's farmers and a lot's field removal read, so a
/// crop on a needed lot yields exactly what reaping it does.
#[must_use]
pub(crate) fn crop_yield(path: &str, ripe: bool) -> Option<CropYield> {
    if let Some(&(_, item, count)) = CROPS.iter().find(|(crop, _, _)| *crop == path) {
        // An unripe grain plant leaves only its seed; an unripe root vegetable
        // still yields one, as vanilla's own harvest does.
        let produce = if ripe {
            Some((item, count))
        } else if matches!(path, "wheat" | "beetroots") {
            None
        } else {
            Some((item, 1))
        };
        return Some((produce, crop_seed(path)));
    }
    match path {
        // A flower crop's block always leaves its seed; the flower is the
        // separate `torchflower`/`pitcher_plant` block's own drop.
        "torchflower_crop" => Some((None, Some("torchflower_seeds"))),
        "pitcher_crop" => Some((None, Some("pitcher_pod"))),
        _ => None,
    }
}

pub(crate) fn item_id(state: &TickState, name: &str) -> Option<u32> {
    state
        .registry
        .items
        .id_of(&mc_data::Identifier::parse(format!("minecraft:{name}")).ok()?)
}

/// `(item, yield, replanted state)` when the block at `pos` is a mature crop.
fn mature_crop(state: &TickState, pos: BlockPos) -> Option<(u32, i32, u32)> {
    let id = state.world.block_at(pos.x, pos.y, pos.z)?;
    let path = state
        .registry
        .blocks
        .by_id(mc_world::BlockStateId(id))?
        .block
        .id
        .path();
    let &(_, item, count) = CROPS.iter().find(|(crop, _, _)| *crop == path)?;
    let (age, maximum) = crate::farming::age_of(&state.registry.blocks, id)?;
    if age != maximum {
        return None;
    }
    let replanted = mc_plants::properties::with_prop(&state.registry.blocks, id, "age", "0")?;
    let count = count + i32::from(state.world.fertilized(pos));
    Some((item_id(state, item)?, count, replanted))
}

fn net_seed(state: &TickState, v: &VillagerState, item: u32) -> Option<u32> {
    v.settlement?;
    state
        .registry
        .items
        .name_of(item)
        .and_then(|name| match name.path() {
            "wheat" => item_id(state, "wheat_seeds"),
            "beetroot" => item_id(state, "beetroot_seeds"),
            _ => None,
        })
}

/// A matching crop or net-seed output must not enter an exact owed pool.
/// The index lookup is pause-independent; unrelated crops remain candidates.
fn crop_deferred(
    state: &TickState,
    slot: EntitySlot,
    v: &VillagerState,
    item: u32,
    count: i32,
) -> bool {
    let worker = state.entities.row(slot).uuid;
    if !crate::settlements::economy::has_output_obligation(state, v.settlement, worker) {
        return false;
    }
    crate::settlements::economy::defer_output_pickup(
        state,
        v.settlement,
        worker,
        &ItemStack::new(item, count),
    ) || net_seed(state, v, item).is_some_and(|seed| {
        let count = state.test_acceleration.gathered_count(
            1,
            state.world.seed() as u64
                ^ state.tick.rotate_left(17)
                ^ state.entities.body(slot).id.0 as u64
                ^ u64::from(seed),
        );
        crate::settlements::economy::defer_output_pickup(
            state,
            v.settlement,
            worker,
            &ItemStack::new(seed, count),
        )
    })
}

fn count_of(v: &VillagerState, item: u32) -> i32 {
    v.inventory
        .iter()
        .flatten()
        .filter(|stack| stack.item_id == item)
        .map(|stack| stack.count)
        .sum()
}

fn take(v: &mut VillagerState, item: u32, mut count: i32, protected: &[u32; 8]) {
    for (index, slot) in v.inventory.iter_mut().enumerate() {
        if let Some(stack) = slot
            && stack.item_id == item
        {
            let used = stack
                .count
                .saturating_sub(protected[index] as i32)
                .min(count);
            stack.count -= used;
            count -= used;
            if stack.count == 0 {
                *slot = None;
            }
        }
        if count == 0 {
            break;
        }
    }
}

/// One harvest attempt per [`PERIOD`] for a working, awake farmer, scheduled
/// by a per-villager deadline so reduced brain cadences still harvest. A crop is
/// only broken when its whole yield fits the inventory, then replanted at age 0.
/// Returns the crop a certified farmer is walking to.
pub(super) fn work(
    state: &mut TickState,
    slot: EntitySlot,
    v: &mut VillagerState,
    changes: &mut ChangeSet,
) -> Option<BlockPos> {
    if v.data.profession != VillagerProfession::Farmer
        || v.age < 0
        || v.sleeping
        || v.activity != Activity::Work
        || !crate::command_rules::mob_griefing(
            state,
            crate::command_rules::MobGrief::VillagerFarming,
        )
    {
        if v.harvest_progress.target.is_some() {
            v.harvest_progress.release();
        }
        return None;
    }
    if v.settlement.is_none() {
        local(state, slot, v, changes);
        return None;
    }
    let Some(building) = buildings::building_for_job(state, v)
        .filter(|building| building.kind == BuildingKind::Workshop(VillagerProfession::Farmer))
    else {
        v.harvest_progress = Progress::default();
        return None;
    };
    let (id, revision, bounds) = (building.id.0, building.revision, building.bounds);
    certified(state, slot, v, changes, id, revision, bounds)
}

/// Unbound farmers retain their local scan radius, not a certified route.
fn local(state: &mut TickState, slot: EntitySlot, v: &mut VillagerState, changes: &mut ChangeSet) {
    v.harvest_progress = Progress::default();
    if state.tick < v.harvest_at {
        return;
    }
    v.harvest_at = state.tick + PERIOD;
    let feet = crate::tick::navigation::at(state.entities.pos(slot));
    let found = (-REACH..=REACH)
        .flat_map(|dx| (-1..=1).flat_map(move |dy| (-REACH..=REACH).map(move |dz| (dx, dy, dz))))
        .map(|(dx, dy, dz)| BlockPos {
            x: feet.x + dx,
            y: feet.y + dy,
            z: feet.z + dz,
        })
        .find_map(|pos| {
            mature_crop(state, pos)
                .filter(|(item, count, _)| !crop_deferred(state, slot, v, *item, *count))
                .filter(|_| approach::can_work(state, slot, pos))
                .map(|crop| (pos, crop))
        });
    let Some((pos, crop)) = found else {
        return;
    };
    harvest(state, slot, v, changes, pos, crop);
}

/// Certified farm: sweep the certificate volume with a bounded cursor, walk to
/// the nearest mature crop and break it only from [`FARM_REACH`]. The cursor,
/// nearest candidate of the current sweep and selected crop survive normal
/// navigation and invalidate together with the certificate identity.
fn certified(
    state: &mut TickState,
    slot: EntitySlot,
    v: &mut VillagerState,
    changes: &mut ChangeSet,
    id: u64,
    revision: u64,
    bounds: ScriptWorldBounds,
) -> Option<BlockPos> {
    let Some(dims) = dimensions(bounds) else {
        // An impossible certificate never leaves a stale crop target behind.
        v.harvest_progress = Progress::default();
        return None;
    };
    if v.harvest_progress.building != id
        || v.harvest_progress.revision != revision
        || v.harvest_progress.bounds != Some(bounds)
    {
        v.harvest_progress = Progress {
            building: id,
            revision,
            bounds: Some(bounds),
            ..Progress::default()
        };
    }
    if let Some(target) = v.harvest_progress.target {
        if inside(bounds, target)
            && let Some(crop) = mature_crop(state, target)
            && !crop_deferred(state, slot, v, crop.0, crop.1)
        {
            approach::observe(state, slot, v, target, crop, changes);
        } else {
            // A picked or newly reserved crop is not a navigation failure.
            v.harvest_progress.release();
        }
    }
    if v.harvest_progress.target.is_none() && state.tick >= v.harvest_at {
        let feet = crate::tick::navigation::at(state.entities.pos(slot));
        v.harvest_at = state.tick + PERIOD;
        if sweep(state, slot, v, bounds, dims, feet) {
            let progress = &mut v.harvest_progress;
            progress.cursor = 0;
            progress.evidence = approach::Evidence::default();
            progress.target = progress.best.take().map(|(_, pos)| pos);
        }
    }
    target(v)
}

/// Break and replant one mature crop, banking its whole yield and one net seed.
/// Returns whether the block changed.
fn harvest(
    state: &mut TickState,
    slot: EntitySlot,
    v: &mut VillagerState,
    changes: &mut ChangeSet,
    pos: BlockPos,
    (item, count, replanted): (u32, i32, u32),
) -> bool {
    let seed_key = state.world.seed() as u64
        ^ state.tick.rotate_left(17)
        ^ state.entities.body(slot).id.0 as u64;
    let count = state.test_acceleration.gathered_count(count, seed_key);
    if crop_deferred(state, slot, v, item, count) {
        return false;
    }
    let mut produce = ItemStack::new(item, count);
    let maximum = state.registry.item_rules().max_stack(&produce);
    let room: i32 = v
        .inventory
        .iter()
        .map(|slot| match slot {
            None => maximum,
            Some(existing)
                if mc_data::inventory_semantics_26_1_2::can_stack(existing, &produce) =>
            {
                (maximum - existing.count).max(0)
            }
            Some(_) => 0,
        })
        .sum();
    if room < count {
        return false;
    }
    // One net seed after replant is a deterministic vanilla-attainable yield.
    // Keep it real stock so the settlement can seed its own future fields.
    let seed = net_seed(state, v, item)
        .map(|item| {
            (
                item,
                state
                    .test_acceleration
                    .gathered_count(1, seed_key ^ u64::from(item)),
            )
        })
        .filter(|(_, count)| *count > 0);
    let before = seed.map(|_| v.inventory.clone());
    super::brain::add_inventory(v, &mut produce, maximum);
    if let Some((item, count)) = seed {
        let mut seed = ItemStack::new(item, count);
        let maximum = state.registry.item_rules().max_stack(&seed);
        if super::brain::add_inventory(v, &mut seed, maximum) != count {
            v.inventory = before.expect("seed output has a transaction pre-image");
            return false;
        }
    }
    state.world.set_block(pos.x, pos.y, pos.z, replanted);
    changes.blocks.push(BlockChange {
        position: pos,
        state: replanted,
    });
    let (Some(wheat), Some(bread)) = (item_id(state, "wheat"), item_id(state, "bread")) else {
        return false;
    };
    let protected = crate::settlements::economy::protected_carry(state, slot, v);
    let available_wheat: i32 = v
        .inventory
        .iter()
        .enumerate()
        .filter_map(|(index, stack)| {
            stack
                .as_ref()
                .filter(|stack| stack.item_id == wheat)
                .map(|stack| stack.count.saturating_sub(protected[index] as i32))
        })
        .sum();
    let loaves = available_wheat / WHEAT_PER_BREAD;
    let loaves = if v.settlement.is_some() {
        loaves.min((3 - count_of(v, bread)).max(0))
    } else {
        loaves
    };
    if loaves > 0 {
        let mut baked = ItemStack::new(bread, loaves);
        if crate::settlements::economy::defer_output_pickup(
            state,
            v.settlement,
            state.entities.row(slot).uuid,
            &baked,
        ) {
            return true;
        }
        let maximum = state.registry.item_rules().max_stack(&baked);
        let stored = super::brain::add_inventory(v, &mut baked, maximum);
        take(v, wheat, stored * WHEAT_PER_BREAD, &protected);
    }
    true
}

/// Farmers keep the vanilla three-bread breeding ration and deliver surplus
/// produce through the same physical storage transactions as other gatherers.
pub(super) fn deposit(
    state: &mut TickState,
    slot: EntitySlot,
    v: &mut VillagerState,
) -> Option<BlockPos> {
    if v.data.profession != VillagerProfession::Farmer
        || v.settlement.is_none()
        || v.age < 0
        || v.sleeping
        || v.activity == Activity::Panic
    {
        return None;
    }
    let bread = item_id(state, "bread")?;
    let wheat = item_id(state, "wheat")?;
    let mut protected = crate::settlements::economy::protected_carry(state, slot, v);
    let mut needed = 3;
    let mut reserved: [Option<ItemStack>; 8] = std::array::from_fn(|_| None);
    for (index, stack) in v.inventory.iter_mut().enumerate() {
        if let Some(stack) = stack
            && stack.item_id == bread
            && needed > 0
        {
            let count = stack.count.min(needed);
            let mut ration = stack.clone();
            ration.count = count;
            reserved[index] = Some(ration);
            stack.count -= count;
            protected[index] = protected[index].saturating_sub(count as u32);
            needed -= count;
        }
    }
    // Preserve ingredients for the farmer's own breeding ration; depositing
    // individual harvests before three wheat accumulate prevents bread baking.
    let mut wheat_needed = needed * WHEAT_PER_BREAD;
    for (index, stack) in v.inventory.iter().enumerate() {
        if let Some(stack) = stack
            && stack.item_id == wheat
            && wheat_needed > 0
        {
            let available = stack.count.saturating_sub(protected[index] as i32);
            let keep = available.min(wheat_needed);
            protected[index] += keep as u32;
            wheat_needed -= keep;
        }
    }
    for stack in &mut v.inventory {
        if stack.as_ref().is_some_and(|stack| stack.count == 0) {
            *stack = None;
        }
    }
    let target = super::mining::deposit_with_protected(state, slot, v, protected);
    for mut ration in reserved.into_iter().flatten() {
        let maximum = state.registry.item_rules().max_stack(&ration);
        super::brain::add_inventory(v, &mut ration, maximum);
        debug_assert_eq!(ration.count, 0, "deposit only removes inventory");
    }
    target
}
