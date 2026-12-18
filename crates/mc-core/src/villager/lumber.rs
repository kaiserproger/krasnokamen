//! Settlement lumberjack: bounded incremental tree search, one trunk block
//! per work attempt, matching sapling replant and storage deposit.
//!
//! A bound [`VillagerProfession::Lumberjack`] with a certified `LumberCamp`
//! searches outwards from its feet within the settlement radius, a fixed
//! number of columns per attempt, and walks to a nearby mature tree (log column
//! on valid soil with a wild `persistent=false` leaf crown outside every other
//! certified building footprint), cuts the trunk bottom-up across ticks and
//! replants the matching sapling. Protected bases and decorative crowns are rejected at
//! search and rechecked before every cut. Target and cursor survive
//! full-inventory and day-end deposit trips through the shared
//! [`super::mining`] helpers.
use super::VillagerState;
use super::mining;
use crate::boundary::{BlockPos, ChangeSet};
use crate::entities::EntitySlot;
use crate::settlements::buildings;
use crate::tick::TickState;
use mc_data::ItemStack;
use mc_script::ScriptWorldBounds;
use mc_villager::{Activity, VillagerProfession};

const PERIOD: u64 = 20;
/// Zone cells examined for sowing per work attempt (review D123Civ6 blocker 2).
const PLANT_SCAN_PER_ATTEMPT: u32 = 128;
/// Simulated tree columns scanned per work attempt; the cursor lives in [`Progress`].
pub(super) const SEARCH_PER_TICK: u32 = 128;
/// Inactive columns skipped per work attempt, one lookup each.
const SKIP_PER_ATTEMPT: u32 = 1024;
const REACH: f64 = 4.0;
const MIN_TRUNK: u16 = 4;
const MAX_TRUNK: u16 = 384;
/// One work window for an unreached tree, including deferred path searches.
const STALL_PATIENCE: u64 = 2_400;

#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(from = "StoredProgress")]
pub struct Progress {
    pub building: u64,
    pub revision: u64,
    pub cursor: u32,
    pub search_origin: Option<[i32; 2]>,
    pub base: [i32; 3],
    pub sapling: u32,
    pub height: u16,
    pub layer: u16,
    pub has_target: bool,
    pub returning: bool,
    pub stalled_since: u64,
    /// The column sweep passed its start again since the last found tree: a full
    /// cycle saw no mature tree, which is when the camp's zone may be sown.
    pub swept: bool,
    /// Next cell of the camp's zone volume to examine for sowing.
    pub plant_cursor: u32,
}

/// Stored shape: [`Progress`] plus `vertical`, the search band that older
/// worlds wrote and nothing reads any more. Unknown fields stay rejected.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredProgress {
    building: u64,
    revision: u64,
    cursor: u32,
    #[serde(default)]
    search_origin: Option<[i32; 2]>,
    #[serde(default)]
    #[allow(dead_code)]
    vertical: u32,
    base: [i32; 3],
    sapling: u32,
    height: u16,
    layer: u16,
    has_target: bool,
    returning: bool,
    #[serde(default)]
    stalled_since: u64,
    #[serde(default)]
    swept: bool,
    #[serde(default)]
    plant_cursor: u32,
}

impl From<StoredProgress> for Progress {
    fn from(stored: StoredProgress) -> Self {
        Self {
            building: stored.building,
            revision: stored.revision,
            cursor: stored.cursor,
            search_origin: stored.search_origin,
            base: stored.base,
            sapling: stored.sapling,
            height: stored.height,
            layer: stored.layer,
            has_target: stored.has_target,
            returning: stored.returning,
            stalled_since: stored.stalled_since,
            swept: stored.swept,
            plant_cursor: stored.plant_cursor,
        }
    }
}

fn block_path(state: &TickState, x: i32, y: i32, z: i32) -> Option<&str> {
    let id = state.world.block_at(x, y, z)?;
    state
        .registry
        .blocks
        .by_id(mc_world::BlockStateId(id))
        .map(|definition| definition.block.id.path())
}

fn is_log(path: &str) -> bool {
    path.ends_with("_log") && !path.starts_with("stripped_")
}

fn is_leaves(path: &str) -> bool {
    path.ends_with("_leaves")
}

fn is_soil(path: &str) -> bool {
    matches!(
        path,
        "grass_block"
            | "dirt"
            | "coarse_dirt"
            | "podzol"
            | "rooted_dirt"
            | "mud"
            | "farmland"
            | "moss_block"
    )
}

fn column_height(state: &TickState, x: i32, y: i32, z: i32) -> u16 {
    let mut height = 0;
    while height < MAX_TRUNK && block_path(state, x, y + i32::from(height), z).is_some_and(is_log) {
        height += 1;
    }
    height
}

/// Only wild crowns count: every accepted leaf state carries
/// `persistent=false`. Hand-placed decoration (`persistent=true`) never
/// marks a trunk as a tree.
fn natural_leaves(state: &TickState, x: i32, y: i32, z: i32) -> bool {
    let Some(id) = state.world.block_at(x, y, z) else {
        return false;
    };
    let Some(definition) = state.registry.blocks.by_id(mc_world::BlockStateId(id)) else {
        return false;
    };
    if !is_leaves(definition.block.id.path()) {
        return false;
    }
    definition
        .properties
        .iter()
        .any(|(name, value)| name == "persistent" && value == "false")
}

fn has_leaves(state: &TickState, x: i32, top: i32, z: i32) -> bool {
    for dx in -2..=2 {
        for dz in -2..=2 {
            for dy in -2..=2 {
                if natural_leaves(state, x + dx, top + dy, z + dz) {
                    return true;
                }
            }
        }
    }
    false
}

/// Certificates protect every base except this worker's designated natural grove.
fn base_protected(
    state: &TickState,
    settlement: Option<crate::settlements::SettlementId>,
    camp: u64,
    base: [i32; 3],
) -> bool {
    let Some(settlement) = settlement else {
        return false;
    };
    let Some(record) = state.settlements.get(settlement) else {
        return false;
    };
    record.buildings.values().any(|building| {
        !(building.id.0 == camp && building.natural_zone)
            && (0..3)
                .all(|i| base[i] >= building.bounds.min[i] && base[i] <= building.bounds.max[i])
    })
}

/// `(sapling block, trunk height)` when `(x, y, z)` is a mature tree base: a
/// log over valid soil with a contiguous log column and leaves at its
/// crown. Nether stems never match: they are not `_log` and have no sapling.
fn mature_tree(state: &TickState, x: i32, y: i32, z: i32) -> Option<(u32, u16)> {
    let path = block_path(state, x, y, z)?;
    if !is_log(path) {
        return None;
    }
    if !block_path(state, x, y - 1, z).is_some_and(is_soil) {
        return None;
    }
    let height = column_height(state, x, y, z);
    if height < MIN_TRUNK {
        return None;
    }
    if !has_leaves(state, x, y + i32::from(height) - 1, z) {
        return None;
    }
    let stem = path.strip_suffix("_log")?;
    let sapling_name = if stem == "mangrove" {
        "mangrove_propagule".to_owned()
    } else {
        format!("{stem}_sapling")
    };
    let id = mc_data::Identifier::parse(format!("minecraft:{sapling_name}")).ok()?;
    let sapling = state.registry.blocks.block(&id)?.default.0;
    Some((sapling, height))
}

pub(super) fn columns_total(radius: u32) -> u32 {
    let side = radius.saturating_mul(2).saturating_add(1);
    side.saturating_mul(side).max(1)
}

/// Square rings visit nearby columns before crossing the settlement.
pub(super) fn column_at([x, z]: [i32; 2], index: u32) -> [i32; 2] {
    if index == 0 {
        return [x, z];
    }
    let ring = index.isqrt().div_ceil(2);
    let edge = ring * 2;
    let offset = index - (edge - 1).pow(2);
    let r = ring as i32;
    let n = (offset % edge) as i32;
    let [dx, dz] = match offset / edge {
        0 => [-r + n, -r],
        1 => [r, -r + n],
        2 => [r - n, r],
        _ => [-r, r - n],
    };
    [x + dx, z + dz]
}

/// The first mature unprotected tree in one column of the settlement sphere.
/// A trunk is at least [`MIN_TRUNK`] logs tall, so probing every fourth block
/// of the sphere's vertical chord touches every trunk; the base is found by
/// walking down its log column.
fn scan_column(
    state: &TickState,
    anchor: [i32; 3],
    radius: u32,
    settlement: Option<crate::settlements::SettlementId>,
    camp: u64,
    wood: Option<&str>,
    [x, z]: [i32; 2],
) -> Option<([i32; 3], u32, u16)> {
    let dx = i64::from(x) - i64::from(anchor[0]);
    let dz = i64::from(z) - i64::from(anchor[2]);
    let chord = (i64::from(radius).pow(2) - dx * dx - dz * dz).max(-1);
    if chord < 0 {
        return None;
    }
    let half = (chord as u64).isqrt() as i32;
    let lowest = anchor[1] - half;
    let mut y = anchor[1] + half;
    while y >= lowest {
        if !block_path(state, x, y, z).is_some_and(is_log) {
            y -= i32::from(MIN_TRUNK);
            continue;
        }
        let mut base = y;
        while y - base < i32::from(MAX_TRUNK)
            && block_path(state, x, base - 1, z).is_some_and(is_log)
        {
            base -= 1;
        }
        if wood.is_none_or(|wanted| {
            block_path(state, x, base, z).and_then(|path| path.strip_suffix("_log")) == Some(wanted)
        }) && let Some((sapling, height)) = mature_tree(state, x, base, z)
        {
            // A certified footprint over the base protects even a
            // natural-looking tree: player buildings are never harvestable.
            if !base_protected(state, settlement, camp, [x, base, z]) {
                return Some(([x, base, z], sapling, height));
            }
        }
        y = base - 1;
    }
    None
}

/// Scan a bounded number of active columns in rings around a saved search
/// origin. Keep that origin while searching or skipping an inaccessible tree;
/// restart at the worker's feet after a successful harvest. The outer ring
/// covers the entire settlement even when the worker is away from its anchor.
fn search(
    state: &TickState,
    anchor: [i32; 3],
    radius: u32,
    settlement: Option<crate::settlements::SettlementId>,
    wood: Option<&str>,
    position: [i32; 2],
    progress: &mut Progress,
) -> Option<([i32; 3], u32, u16)> {
    let origin = *progress.search_origin.get_or_insert_with(|| {
        progress.cursor = 0;
        position
    });
    let reach = radius.saturating_add(
        origin[0]
            .abs_diff(anchor[0])
            .max(origin[1].abs_diff(anchor[2])),
    );
    let total = columns_total(reach);
    let (mut scanned, mut skipped) = (0, 0);
    while scanned < SEARCH_PER_TICK && skipped < SKIP_PER_ATTEMPT {
        let slot = progress.cursor % total;
        let [x, z] = column_at(origin, slot);
        progress.cursor = (slot + 1) % total;
        // The overflow is decided from the slot, before the activity check: the
        // last ring corner (slot total-1) may lie in an unloaded chunk, and a
        // `continue` there used to swallow the wrap so `swept` was never set
        // (review D123Civ7 blocker; seed-24 village radius 136 vs
        // simulation_distance 6 puts that corner out of the loaded set).
        if slot + 1 == total {
            progress.swept = true;
        }
        if !state.world.is_active(x.div_euclid(16), z.div_euclid(16)) {
            skipped += 1;
            continue;
        }
        scanned += 1;
        if let Some(tree) = scan_column(
            state,
            anchor,
            radius,
            settlement,
            progress.building,
            wood,
            [x, z],
        ) {
            progress.swept = false;
            return Some(tree);
        }
    }
    None
}

/// Clear a stale tree target; the radius cursor is kept, never rewound.
fn drop_target(v: &mut VillagerState) {
    v.lumber_progress.has_target = false;
    v.lumber_progress.base = [0, 0, 0];
    v.lumber_progress.sapling = 0;
    v.lumber_progress.height = 0;
    v.lumber_progress.layer = 0;
    v.lumber_progress.stalled_since = 0;
}

/// Sow one carried sapling on vacant soil inside the camp's own certified zone.
///
/// The cell still needs the ordinary crown/access proof (owner D42 `Replant`):
/// a `NotYet` or `Refused` verdict skips it, so a sapling never takes a lot or
/// the street headroom a house will need. The zone volume is walked with a
/// cursor (`PLANT_SCAN_PER_ATTEMPT` cells per attempt), never rescanned whole
/// (review D123Civ6 blocker 2), and the walk restarts after a planting.
fn plant_zone(
    state: &mut TickState,
    changes: &mut ChangeSet,
    v: &mut VillagerState,
    bounds: ScriptWorldBounds,
) {
    let Some(index) = v.inventory.iter().position(|stack| {
        stack.as_ref().is_some_and(|stack| {
            !stack.is_empty()
                && state
                    .registry
                    .items
                    .name_of(stack.item_id)
                    .is_some_and(|name| name.path().ends_with("_sapling"))
        })
    }) else {
        return;
    };
    let Some(planted) = v.inventory[index]
        .as_ref()
        .and_then(|stack| state.registry.items.name_of(stack.item_id))
        .and_then(|name| {
            let stem = name.path().strip_suffix("_sapling")?;
            let id = mc_data::Identifier::parse(format!("minecraft:{stem}_sapling")).ok()?;
            state
                .registry
                .blocks
                .block(&id)
                .map(|block| block.default.0)
        })
    else {
        return;
    };
    let dx = i64::from(bounds.max[0]) - i64::from(bounds.min[0]) + 1;
    let dy = i64::from(bounds.max[1]) - i64::from(bounds.min[1]) + 1;
    let dz = i64::from(bounds.max[2]) - i64::from(bounds.min[2]) + 1;
    if dx <= 0 || dy <= 0 || dz <= 0 {
        return;
    }
    let total = dx * dz * dy;
    let planes = dz * dy;
    let mut scanned = 0;
    while i64::from(scanned) < PLANT_SCAN_PER_ATTEMPT as i64 && i64::from(scanned) < total {
        let cursor = i64::from(v.lumber_progress.plant_cursor) % total;
        v.lumber_progress.plant_cursor = ((cursor + 1) % total) as u32;
        scanned += 1;
        let x = bounds.min[0] + (cursor / planes) as i32;
        let z = bounds.min[2] + ((cursor / dy) % dz) as i32;
        let y = bounds.min[1] + (cursor % dy) as i32;
        if !block_path(state, x, y, z).is_some_and(is_soil)
            || !matches!(
                block_path(state, x, y + 1, z),
                Some("air" | "cave_air" | "void_air")
            )
        {
            continue;
        }
        let root = [x, y + 1, z];
        if crate::settlements::construction::replant_verdict(state, root)
            != crate::settlements::construction::Replant::Plant
        {
            continue;
        }
        if !plant(
            state,
            changes,
            v,
            BlockPos { x, y: y + 1, z },
            planted,
            Some(bounds),
        ) {
            continue;
        }
        if let Some(record) = v.settlement.and_then(|id| state.settlements.get_mut(id))
            && record.planted_trees.insert(root)
        {
            record.revision = record.revision.saturating_add(1);
        }
        if let Some(stack) = v.inventory[index].as_mut() {
            stack.count -= 1;
            if stack.count == 0 {
                v.inventory[index] = None;
            }
        }
        v.lumber_progress.plant_cursor = 0;
        return;
    }
}

/// Both sowing and stump replacement require air, which can still hold a film.
fn plant(
    state: &mut TickState,
    changes: &mut ChangeSet,
    v: &VillagerState,
    pos: BlockPos,
    sapling: u32,
    zone: Option<ScriptWorldBounds>,
) -> bool {
    use crate::tick::displacement::{apply_displacement, displacement_with};
    let Some(receivers) = displacement_with(state, None, &[(pos, sapling)], |p| {
        let at = [p.x, p.y, p.z];
        within_radius(state, v, p)
            && zone.is_none_or(|b| (0..3).all(|i| (b.min[i]..=b.max[i]).contains(&at[i])))
    }) else {
        return false;
    };
    mining::replace(state, changes, pos, sapling);
    let mut writes = Vec::new();
    apply_displacement(state, receivers, &mut writes);
    changes.blocks.extend(
        writes
            .into_iter()
            .map(|(position, state)| crate::boundary::BlockChange { position, state }),
    );
    true
}

/// The bound settlement still owns the tree after radius/edit churn.
fn within_radius(state: &TickState, v: &VillagerState, base: BlockPos) -> bool {
    let Some(settlement) = v.settlement else {
        return false;
    };
    let Some(record) = state.settlements.get(settlement) else {
        return false;
    };
    let squared = [base.x, base.y, base.z]
        .into_iter()
        .zip(record.anchor)
        .map(|(n, a)| i64::from(n) - i64::from(a))
        .map(|d| d * d)
        .sum::<i64>();
    squared <= i64::from(record.radius) * i64::from(record.radius)
}

/// Plant the stored sapling into cleared air over valid soil, then release
/// the target. Soil or space lost mid-trunk skips the planting, never loops.
/// A house-lot proof still waiting for site budget keeps the stump: the
/// worker asks again on its next brain run (owner D42).
fn replant(state: &mut TickState, changes: &mut ChangeSet, v: &mut VillagerState) {
    use crate::settlements::construction::{Replant, replant_verdict};
    let [x, y, z] = v.lumber_progress.base;
    let sapling = v.lumber_progress.sapling;
    let empty = matches!(
        block_path(state, x, y, z),
        Some("air" | "cave_air" | "void_air")
    );
    let soil = block_path(state, x, y - 1, z).is_some_and(is_soil);
    if empty && soil {
        match replant_verdict(state, [x, y, z]) {
            Replant::NotYet => {
                v.harvest_at = state.tick + 1;
                return;
            }
            Replant::Plant => {
                if !plant(state, changes, v, BlockPos { x, y, z }, sapling, None) {
                    v.harvest_at = state.tick + 1;
                    return;
                }
                if let Some(record) = v.settlement.and_then(|id| state.settlements.get_mut(id))
                    && record.planted_trees.insert([x, y, z])
                {
                    record.revision = record.revision.saturating_add(1);
                }
            }
            Replant::Refused => {}
        }
    }
    drop_target(v);
    v.lumber_progress.search_origin = None;
    v.lumber_progress.cursor = 0;
    v.lumber_progress.swept = false;
    v.lumber_progress.plant_cursor = 0;
}

/// Identify a load that required the mixed-load rule, before a storage deposit.
fn mixed_log_haul(state: &TickState, v: &VillagerState) -> Option<([bool; 8], i32)> {
    if mining::needs_deposit(v) {
        return None;
    }
    let mut first = None;
    let mut mixed = false;
    let mut logs = 0;
    let slots = std::array::from_fn(|index| {
        let Some(stack) = v.inventory[index].as_ref().filter(|stack| {
            state
                .registry
                .items
                .name_of(stack.item_id)
                .is_some_and(|id| id.namespace() == "minecraft" && is_log(id.path()))
        }) else {
            return false;
        };
        mixed |= *first.get_or_insert(stack.item_id) != stack.item_id;
        logs += stack.count;
        true
    });
    (mixed && logs >= 64).then_some((slots, logs))
}

fn deposit(
    state: &mut TickState,
    slot: EntitySlot,
    v: &mut VillagerState,
    working: bool,
) -> Option<BlockPos> {
    let haul = if working && tracing::enabled!(target: "settlement_audit", tracing::Level::INFO) {
        mixed_log_haul(state, v)
    } else {
        None
    };
    let target = mining::deposit(state, slot, v);
    // The native storage commit is the only path that removes these slots.
    // Merely routing to the chest or depositing part of the haul is not proof.
    if let Some((slots, logs)) = haul
        && let Some(settlement) = v.settlement
        && slots
            .into_iter()
            .zip(&v.inventory)
            .all(|(log, stack)| !log || stack.is_none())
    {
        tracing::info!(
            target: "settlement_audit",
            settlement = settlement.0,
            worker = %state.entities.row(slot).uuid,
            logs,
            tick = state.tick,
            "settlement_mixed_log_haul_deposited"
        );
    }
    target
}

pub(super) fn work(
    state: &mut TickState,
    slot: EntitySlot,
    v: &mut VillagerState,
    changes: &mut ChangeSet,
) -> Option<BlockPos> {
    if v.data.profession != VillagerProfession::Lumberjack
        || v.age < 0
        || v.sleeping
        || v.activity == Activity::Panic
    {
        v.lumber_progress.stalled_since = 0;
        return None;
    }
    // Owned binding snapshot: the borrow of `state` ends before `v` mutates.
    let bound = buildings::building_for_job(state, v)
        .filter(|building| building.kind == buildings::BuildingKind::LumberCamp)
        .map(|building| (building.id.0, building.revision, building.bounds));
    let Some((id, revision, camp_bounds)) = bound else {
        // Unbound or rebound away from the camp: never route to a stale tree.
        drop_target(v);
        return None;
    };
    if v.lumber_progress.building != id {
        v.lumber_progress = Progress {
            building: id,
            revision,
            ..Progress::default()
        };
    }
    v.lumber_progress.revision = revision;
    let working =
        v.activity == Activity::Work && (2_000..9_000).contains(&state.day_time.rem_euclid(24_000));
    if v.lumber_progress.returning
        || !working
        || mining::heavy_load(v)
        || (state.tick.is_multiple_of(PERIOD)
            && v.settlement.is_some_and(|id| {
                crate::settlements::construction::candidate_funded_by_delivery(
                    state,
                    id,
                    &v.inventory,
                )
            }))
    {
        v.lumber_progress.returning = true;
    }
    if v.lumber_progress.returning {
        let target = deposit(state, slot, v, working);
        v.lumber_progress.stalled_since = 0;
        v.lumber_progress.returning = mining::depositable(state, slot, v);
        return target;
    }
    if !working
        || !crate::command_rules::boolean(state, crate::command_rules::BoolRule::MOB_GRIEFING)
    {
        return None;
    }
    if !v.lumber_progress.has_target {
        let record = state.settlements.get(v.settlement?)?;
        let (anchor, radius) = (record.anchor, record.radius);
        if state.tick < v.harvest_at {
            return None;
        }
        v.harvest_at = state.tick + PERIOD;
        let settlement = v.settlement;
        let wood = settlement
            .and_then(|id| crate::settlements::construction::active_project_wood(state, id));
        let found = search(
            state,
            anchor,
            radius,
            settlement,
            wood,
            {
                let [x, _, z] = state.entities.pos(slot);
                [x.floor() as i32, z.floor() as i32]
            },
            &mut v.lumber_progress,
        );
        let Some((base, sapling, height)) = found else {
            // A slice with no tree is the normal state while the sweep is still
            // running; sow only after a whole cycle found none, so the camp's
            // zone never gets saplings ahead of a tree the sweep would have cut
            // (review D123Civ6 blocker 1). A replanted stump only refills the
            // tree that was cut, so without this a zone would never become the
            // grove its certificate describes (certify_zone: ">= 4 log blocks").
            if v.lumber_progress.swept {
                plant_zone(state, changes, v, camp_bounds);
            }
            return None;
        };
        v.lumber_progress.base = base;
        v.lumber_progress.sapling = sapling;
        v.lumber_progress.height = height;
        v.lumber_progress.layer = 0;
        v.lumber_progress.has_target = true;
    }
    let base = BlockPos {
        x: v.lumber_progress.base[0],
        y: v.lumber_progress.base[1],
        z: v.lumber_progress.base[2],
    };
    // A shrunk radius or a moved camp must not keep routing to the old tree.
    if !within_radius(state, v, base) {
        drop_target(v);
        return None;
    }
    if !mining::near(state, slot, base, REACH) {
        let started = &mut v.lumber_progress.stalled_since;
        if *started == 0 {
            *started = state.tick.max(1);
        }
        if state.tick.saturating_sub(*started) >= STALL_PATIENCE {
            drop_target(v);
            return None;
        }
        // On the walk back after one cut, the overhanging log occludes the
        // empty base. Aim at the log, but never reroute a worker already
        // within reach or raise the goal once the base has headroom.
        let mut target = base;
        if v.lumber_progress.layer == 1 && v.lumber_progress.height > 1 {
            target.y += 1;
            if !block_path(state, target.x, target.y, target.z).is_some_and(is_log) {
                drop_target(v);
                return None;
            }
        }
        // The brain has exhausted its approach and reached a retry deadline
        // without getting into harvesting reach. Keep the sweep cursor, not
        // an inaccessible tree that would pin this worker for every workday.
        if v.navigation_target == Some(target)
            && v.navigation_search_failed
            && v.navigation_path.is_empty()
            && state.tick >= v.navigation_repath_at
        {
            drop_target(v);
            return None;
        }
        return Some(target);
    }
    v.lumber_progress.stalled_since = 0;
    if state.tick < v.harvest_at {
        return Some(base);
    }
    v.harvest_at = state.tick + PERIOD;
    if v.lumber_progress.height == 0 {
        drop_target(v);
        return None;
    }
    let layer = v.lumber_progress.layer;
    if layer >= v.lumber_progress.height {
        replant(state, changes, v);
        return None;
    }
    // Recheck the stored crown and all certificates at the actual cut
    // deadline, not on every intervening navigation tick.
    let top = base.y + i32::from(v.lumber_progress.height) - 1;
    if base_protected(
        state,
        v.settlement,
        v.lumber_progress.building,
        v.lumber_progress.base,
    ) || !has_leaves(state, base.x, top, base.z)
    {
        drop_target(v);
        return None;
    }
    let pos = BlockPos {
        y: base.y + i32::from(layer),
        ..base
    };
    let item = (|| {
        let path = block_path(state, pos.x, pos.y, pos.z)?;
        if !is_log(path) {
            return None;
        }
        mining::item_id(state, path)
    })();
    let Some(item) = item else {
        // Trunk changed under us; release the target, keep the cursor.
        drop_target(v);
        return None;
    };
    let count = state.test_acceleration.gathered_count(
        1,
        state.world.seed() as u64
            ^ state.tick.rotate_left(17)
            ^ state.entities.body(slot).id.0 as u64,
    );
    if mining::room(state, v, &ItemStack::new(item, count)) < count {
        v.lumber_progress.returning = true;
        return mining::deposit(state, slot, v);
    }
    let air = state.registry.states.air;
    mining::collect(state, v, item, count);
    mining::replace(state, changes, pos, air);
    v.lumber_progress.layer += 1;
    if v.lumber_progress.layer >= v.lumber_progress.height {
        replant(state, changes, v);
        return None;
    }
    Some(base)
}

#[cfg(test)]
#[path = "lumber_replant_tests.rs"]
mod replant_tests;

#[cfg(test)]
mod approach_tests {
    use super::*;
    use crate::settlements::{allocator, bind};
    use crate::villager::mining_tests::{block, fixture};

    #[test]
    fn a_missing_or_unreachable_overhang_releases_the_worker_to_cut_another_tree() {
        for blocked in [false, true] {
            let (mut state, slot, mut worker) = fixture(buildings::BuildingKind::LumberCamp);
            let log = block(&state, "oak_log");
            let leaves =
                allocator::tests::block(&state, "minecraft:oak_leaves", &[("distance", "1")]);
            // Start with a saved one-cut cursor. While the worker was away,
            // either the next log disappeared or a wall cut off the tree.
            for x in [6, 12] {
                state.world.set_block(x, 200, x, state.registry.states.dirt);
                for y in 201..205 {
                    if x == 6 || y > 202 || (blocked && y == 202) {
                        state.world.set_block(x, y, x, log);
                    }
                }
                state.world.set_block(x, 205, x, leaves);
            }
            if blocked {
                for z in 0..16 {
                    for y in 201..205 {
                        state.world.set_block(8, y, z, state.registry.states.stone);
                    }
                }
            }
            state.world.fold_overlay();
            let camp = buildings::building_for_job(&state, &worker).unwrap();
            worker.lumber_progress = Progress {
                building: camp.id.0,
                revision: camp.revision,
                base: [12, 201, 12],
                sapling: block(&state, "oak_sapling"),
                height: 4,
                layer: 1,
                has_target: true,
                ..Progress::default()
            };
            let town = worker.settlement.take().unwrap();
            state.entities.set_pos(slot, [2.5, 201.0, 3.5]);
            state.entities.row_mut(slot).villager = Some(worker);
            let entity = state.entities.body(slot).id;
            bind(&mut state, town, entity).unwrap();

            let mut failed_due = None;
            let mut released = false;
            let mut cuts = 0;
            for _ in 0..500 {
                let tick = state.tick;
                crate::tick::run_tick(&mut state, &[]);
                let v = state.entities.row(slot).villager.as_ref().unwrap();
                let p = &v.lumber_progress;
                if !released && p.has_target {
                    assert!(blocked, "do not walk to a vanished log");
                    if v.navigation_search_failed {
                        assert_eq!(
                            v.navigation_target,
                            Some(BlockPos {
                                x: 12,
                                y: 202,
                                z: 12
                            })
                        );
                        failed_due.get_or_insert(v.navigation_repath_at);
                    }
                } else if !released {
                    if blocked {
                        assert_eq!(
                            Some(tick),
                            failed_due,
                            "release on the real failed approach"
                        );
                    }
                    eprintln!("RELEASE blocked={blocked} tick={tick} failed_due={failed_due:?}");
                    released = true;
                }
                if p.base == [6, 201, 6] && p.layer > cuts {
                    cuts += 1;
                    assert_eq!(p.layer, cuts);
                    assert_eq!(v.navigation_target, Some(BlockPos { x: 6, y: 201, z: 6 }));
                    assert_eq!(
                        state.world.block_at(6, 200 + i32::from(cuts), 6),
                        Some(state.registry.states.air)
                    );
                    eprintln!(
                        "RECUT blocked={blocked} tick={tick} layer={cuts} target={:?}",
                        v.navigation_target
                    );
                    if cuts == 2 {
                        break;
                    }
                }
            }
            assert!(
                released && cuts == 2,
                "blocked={blocked}: failed to resume harvesting"
            );
        }
    }
}
