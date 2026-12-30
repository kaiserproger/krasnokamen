//! Native contact damage, ignition and extinguishing through merge admission.
//!
//! Multi-cell scans borrow a single resident column when overlays are empty;
//! seam and overlay scans retain the exact overlay-first world reader.

use crate::intent::{Footprint, Intent, IntentKind};
use crate::registry::{
    HAZARD_BERRY, HAZARD_CACTUS, HAZARD_CAMPFIRE, HAZARD_FIRE, HAZARD_LAVA, HAZARD_MAGMA,
    HAZARD_SOUL_CAMPFIRE, HAZARD_WATER,
};
use crate::tick::TickState;
use mc_domain::EntityId;
use mc_physics::mth::floor_i32;
use mc_survival::DamageKind;
use std::sync::{Arc, LazyLock};

mod admission;

// Test-only attribution of the whole contact pass, including the cauldron tail.
// Counts are collected on the serial owner, never on classifier worker threads.
#[cfg(test)]
std::thread_local! {
    static WORK: std::cell::Cell<[usize; 5]> = const { std::cell::Cell::new([0; 5]) };
}

#[cfg(test)]
fn count_work(index: usize, amount: usize) {
    WORK.with(|work| {
        let mut counts = work.get();
        counts[index] += amount;
        work.set(counts);
    });
}

/// Candidates, exact-scan rows, classifier quiet verdicts, exact samples,
/// classifier cauldron feet-cell probes (including probes that find air).
#[cfg(test)]
pub(crate) fn take_work_counts() -> [usize; 5] {
    WORK.with(|work| work.replace([0; 5]))
}

/// A rim miss is valid at this position only. A sampled non-cauldron is valid
/// throughout the exact feet cell, including sub-cell drift into the interior.
#[derive(Clone, Copy, PartialEq, Eq)]
enum CauldronProof {
    Unchecked,
    Outside,
    ClearCell,
}

#[derive(Clone, Copy)]
pub(crate) struct HazardProbes {
    pub(crate) cells: [[i32; 3]; 3],
    cauldron: CauldronProof,
    active_revision: u64,
}

type HazardStamp = crate::world::ContactStamp<HazardProbes>;

/// An inactive or non-living mob still participates in the cauldron tail.
/// Its feet-only proof must never satisfy a body, eye or support probe.
#[derive(Clone, Copy)]
pub(crate) enum Memo {
    Body(HazardStamp),
    Feet {
        entity: EntityId,
        kind: crate::entities::EntityKind,
        position: [f64; 3],
        active_revision: u64,
        // None is a rim miss, not a read of a missing column.
        cell: Option<(i32, i32, i32)>,
        revision: u64,
    },
}

impl Memo {
    fn body(&mut self) -> Option<&mut HazardStamp> {
        match self {
            Self::Body(stamp) => Some(stamp),
            _ => None,
        }
    }
}

/// Reused per-pass section-predicate caches for the contact run.
///
/// `hazard` gates body/foot-support samples on any nonzero hazard flag;
/// `suffocation` gates the eye-cell `block_at` on any suffocating state.
/// Both hold one fixed predicate's verdicts for a single read-only pass and
/// are `reset` once per `run`; `TickState` retains their capacity between runs.
///
/// `negative` records raw geometric absence per dense entity slot, either as
/// `HazardStamp` (support center and both eye-box corners, which can exceed
/// the clamped body envelope, plus the independent cauldron verdict) or
/// just the cauldron miss when the simulation gate excluded body contact.
/// Slots are fenced by `EntityId` against swap-remove compaction;
/// the `Vec` retains capacity across ticks. For a body proof any suffocating
/// eye, nonzero body hazard flag, or magma support blocks the memo even when
/// sneaking, frost-walker, or stationary-berry rules would
/// suppress the damage intent. A hit bypasses geometric reads only; retained
/// burn timers still decay below.
///
/// `cauldron` maps every block state to `[kind, level]` (kind 0 for non
/// cauldron states), built once from the registry on the first pass.
#[derive(Default)]
pub(crate) struct Scratch {
    pub(crate) hazard: crate::world::SectionMatchCache,
    pub(crate) suffocation: crate::world::SectionMatchCache,
    pub(crate) negative: Vec<Option<Memo>>,
    pub(crate) end_motion: crate::end_portals::motion::Batch,
    admission: admission::Admission,
    cauldron: Vec<[u8; 2]>,
}

#[cfg(test)]
impl Scratch {
    pub(crate) fn body_stamp(&self, slot: crate::entities::EntitySlot) -> Option<HazardStamp> {
        match self.negative[slot.0 as usize]? {
            Memo::Body(stamp) => Some(stamp),
            _ => None,
        }
    }
}

/// Set the retained timer and publish only the shared burning bit.
pub(crate) fn ignite(state: &mut TickState, entity: EntityId, ticks: u32) {
    let Some(slot) = state.entities.slot_of(entity) else {
        return;
    };
    if ticks == 0 {
        return;
    }
    let body = state.entities.body(slot);
    if matches!(body.kind, crate::entities::EntityKind::Player { .. })
        && let Some(player) = state.players.get_mut(&entity)
    {
        player.fire_contact_ticks = 0;
    }
    let ticks = body.burn_ticks.max(ticks);
    set_burn(state, slot, ticks);
}

fn set_burn(state: &mut TickState, slot: crate::entities::EntitySlot, ticks: u32) {
    let (body, row) = state.entities.parts_mut(slot);
    body.burn_ticks = ticks;
    let burning = ticks > 0;
    if (row.appearance.shared_flags & 1 != 0) != burning {
        let flags = &mut Arc::make_mut(&mut row.appearance).shared_flags;
        *flags = (*flags & !1) | u8::from(burning);
        state.appearance_changed.push(body.id);
    }
}

/// One drowning damage per tick in water or rain for every blueprint with
/// [`Capabilities::hurt_by_water`](mc_blueprint::Capabilities::hurt_by_water)
/// (vanilla `isSensitiveToWater`): live rows in active chunks, registry then
/// dense-slot order. Runs before the enderman pass, which teleports out.
pub(crate) fn hurt_by_water(state: &mut TickState) {
    let sensitive: Vec<_> = state
        .registry
        .blueprints
        .iter()
        .filter(|(_, blueprint)| blueprint.capabilities.hurt_by_water)
        .flat_map(|(type_id, _)| state.entities.mob_slots(*type_id))
        .collect();
    for slot in sensitive {
        let body = state.entities.body(slot);
        let pos = state.entities.pos(slot);
        if !body.alive
            || !state
                .world
                .is_active(floor_i32(pos[0]) >> 4, floor_i32(pos[2]) >> 4)
        {
            continue;
        }
        if crate::conduit::wet(state, pos)
            || crate::conduit::water(state, [pos[0], pos[1] + body.height * 0.5, pos[2]])
        {
            state.merge_damage.push((
                slot,
                crate::tick::DamagePiece {
                    physical: None,
                    custom_armor: false,
                    amount: 1.0,
                    kind: DamageKind::Drowning,
                    source: None,
                },
            ));
        }
    }
}

fn damage(
    state: &mut TickState,
    entity: EntityId,
    kind: DamageKind,
    amount: f32,
    intents: &mut Vec<Intent>,
) {
    damage_at(state.next_seq(entity), entity, kind, amount, intents);
}

fn damage_at(seq: u32, entity: EntityId, kind: DamageKind, amount: f32, intents: &mut Vec<Intent>) {
    intents.push(Intent {
        actor: entity,
        seq,
        kind: IntentKind::DamageEntity {
            target: entity,
            amount,
            kind,
            source: None,
        },
        footprint: Footprint {
            entity_reads: vec![entity],
            entity_writes: vec![entity],
            ..Default::default()
        },
    });
}

// The contract table is generated and immutable: resolve living once.
static LIVING_BY_TYPE: LazyLock<[bool; mc_data::entity_types::ENTITY_TYPE_COUNT]> =
    LazyLock::new(|| {
        let mut living = [false; mc_data::entity_types::ENTITY_TYPE_COUNT];
        for (index, slot) in living.iter_mut().enumerate() {
            *slot = mc_data::entity_types::entity_type_contract_26_1_2_by_protocol_id(index as u32)
                .is_some_and(|contract| {
                    contract.behavior.archetype == mc_data::entity_types::EntityArchetype::Living
                });
        }
        living
    });

type ContactCells = ((i32, i32, i32), (i32, i32, i32), [[i32; 3]; 3]);

static EYE_HEIGHT: LazyLock<[Option<(f64, f64)>; mc_data::entity_types::ENTITY_TYPE_COUNT]> =
    LazyLock::new(|| {
        let mut eyes = [None; mc_data::entity_types::ENTITY_TYPE_COUNT];
        for (index, slot) in eyes.iter_mut().enumerate() {
            if let Some(contract) =
                mc_data::entity_types::entity_type_contract_26_1_2_by_protocol_id(index as u32)
            {
                let dimensions = mc_data::entity_types::canonical_dimensions(contract);
                if dimensions.height > 0.0
                    && let Some(eye) = dimensions.eye_height
                {
                    *slot = Some((eye, dimensions.height));
                }
            }
        }
        eyes
    });

/// Vanilla `Entity.getEyeHeight` above the feet: explicit pose or baby eyes
/// where applicable, otherwise the type's eyes scaled to the live body height.
#[inline]
pub(crate) fn eye_height(kind: crate::entities::EntityKind, pose: u8, height: f64) -> f64 {
    match kind {
        crate::entities::EntityKind::Player { .. } => crate::tick::player_eye_height(pose),
        // The live height is the exact widened f32 from the age transition.
        crate::entities::EntityKind::Mob { type_id }
            if height == mc_blueprint::BABY_HOGLIN_BODY.height
                && crate::piglin::is_hoglin_type(type_id) =>
        {
            mc_blueprint::BABY_HOGLIN_BODY
                .eye_height
                .expect("hoglin eyes")
        }
        crate::entities::EntityKind::Mob { type_id }
        | crate::entities::EntityKind::Item { type_id }
        | crate::entities::EntityKind::ExperienceOrb { type_id } => EYE_HEIGHT
            .get(mc_blueprint::wire_type_id(type_id) as usize)
            .copied()
            .flatten()
            .map_or(0.9 * height, |(eye, base)| eye * height / base),
    }
}

/// Vanilla `Entity.isInWall`: `AABB.ofSize(eyePosition, width * 0.8, 1.0E-6,
/// width * 0.8)` — the eye `eye` blocks above the feet, half-size
/// `0.4 * width` (i.e. `0.8 * half_width`), and a y span so thin that only the
/// eye's own cell row is covered. A body standing near a cell boundary has its eye box in two cells
/// on x and/or z; the pin cell at the foot column is not the whole test.
#[inline]
pub(crate) fn eye_box(pos: [f64; 3], shape: [f64; 2], eye: f64) -> ([i32; 3], [i32; 3]) {
    // `shape[0]` is the body's half width, so vanilla `width * 0.8 / 2` is
    // `half_width * 0.8` (0.24 for a 0.6-wide player, not 0.12).
    let half = shape[0].min(2.0) * 0.8;
    let eye_y = pos[1] + eye;
    (
        [
            floor_i32(pos[0] - half),
            floor_i32(eye_y - 5.0e-7),
            floor_i32(pos[2] - half),
        ],
        [
            floor_i32(pos[0] + half),
            floor_i32(eye_y + 5.0e-7),
            floor_i32(pos[2] + half),
        ],
    )
}

#[inline]
fn contact_cells(pos: [f64; 3], shape: [f64; 2], foot_xz: [i32; 2], eye: f64) -> ContactCells {
    let width = shape[0].min(2.0);
    let height = shape[1].min(6.0);
    let foot_y = floor_i32(pos[1]);
    let (eye_min, eye_max) = eye_box(pos, shape, eye);
    (
        (floor_i32(pos[0] - width), foot_y, floor_i32(pos[2] - width)),
        (
            floor_i32(pos[0] + width),
            floor_i32(pos[1] + height - 1.0e-6),
            floor_i32(pos[2] + width),
        ),
        [[foot_xz[0], foot_y - 1, foot_xz[1]], eye_min, eye_max],
    )
}

/// Geometry absence never suspends this retained clock or its damage cadence.
#[inline]
fn retained_burn(
    state: &mut TickState,
    slot: crate::entities::EntitySlot,
    water: bool,
    burning_contact: bool,
    intents: &mut Vec<Intent>,
) {
    let body = state.entities.body(slot);
    if body.burn_ticks == 0 && state.entities.row(slot).appearance.shared_flags & 1 == 0 {
        return;
    }
    let entity = body.id;
    let water = water || crate::conduit::rain_exposed(state, state.entities.pos(slot));
    let ticks = if water {
        0
    } else {
        body.burn_ticks.saturating_sub(1)
    };
    set_burn(state, slot, ticks);
    if ticks > 0 && state.tick.is_multiple_of(20) && !burning_contact {
        damage(state, entity, DamageKind::OnFire, 1.0, intents);
    }
}

/// A bounded body scan; missing chunks never manufacture hazard or support.
/// Berry damage requires actual horizontal displacement, not packet cadence.
pub(crate) fn run(state: &mut TickState, intents: &mut Vec<Intent>) -> StageTimes {
    run_with(state, intents, MIN_PARALLEL_ROWS)
}

/// Wall time of the three stages of one contact pass (phase-log attribution).
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct StageTimes {
    /// Cache resets and the pure per-row classifier.
    pub(crate) classify: std::time::Duration,
    /// Exact serial scans and retained burns, in row order.
    pub(crate) serial: std::time::Duration,
    /// Cauldron contents tail over the classified candidates.
    pub(crate) cauldron: std::time::Duration,
}

/// Rows per rayon job; sized so a job amortizes its small result vector.
const CLASSIFY_JOB_ROWS: usize = 2048;
/// Below this row count the classifier runs inline: a rayon hand-off costs more.
pub(crate) const MIN_PARALLEL_ROWS: usize = 8192;

/// Run a pure per-row classifier over `rows` (jobs of [`CLASSIFY_JOB_ROWS`] on
/// the rayon pool once `rows.len() >= min_parallel`, otherwise inline) and
/// return ascending `(row index, work)` pairs for nonempty results, grouped
/// per job. `classify` may only mutate its own row and must not depend on any
/// other row, so the result is identical for every thread count. An empty
/// admission mask visits all rows; otherwise each set bit admits one slot.
pub(crate) fn classify_rows<S: Send, R: Send>(
    rows: &mut [S],
    min_parallel: usize,
    admission: &[u64],
    classify: impl Fn(usize, &mut S) -> Option<R> + Sync,
) -> Vec<Vec<(u32, R)>> {
    const { assert!(CLASSIFY_JOB_ROWS.is_multiple_of(64)) };
    let job = |first: usize, rows: &mut [S]| {
        let mut flagged = Vec::new();
        let mut visit = |index, row: &mut S| {
            if let Some(work) = classify(index, row) {
                flagged.push((index as u32, work));
            }
        };
        if admission.is_empty() {
            for (offset, row) in rows.iter_mut().enumerate() {
                visit(first + offset, row);
            }
        } else {
            for (word, group) in rows.chunks_mut(64).enumerate() {
                let mut bits = admission[first / 64 + word];
                while bits != 0 {
                    let bit = bits.trailing_zeros() as usize;
                    visit(first + word * 64 + bit, &mut group[bit]);
                    bits &= bits - 1;
                }
            }
        }
        flagged
    };
    if rows.len() < min_parallel {
        return vec![job(0, rows)];
    }
    use rayon::prelude::*;
    rows.par_chunks_mut(CLASSIFY_JOB_ROWS)
        .enumerate()
        .map(|(chunk, rows)| job(chunk * CLASSIFY_JOB_ROWS, rows))
        .collect()
}

/// None means the same exact cells and world revision still prove absence.
/// Resolve eye height only when computing new coverage, not on a resting row.
#[inline]
fn cells_to_scan(
    world: &crate::world::ChunkWorld,
    hazard: &crate::world::SectionMatchCache,
    previous: Option<&mut HazardStamp>,
    pos: [f64; 3],
    shape: [f64; 2],
    foot_xz: [i32; 2],
    eye: impl FnOnce() -> f64,
) -> Option<ContactCells> {
    let compute = || contact_cells(pos, shape, foot_xz, eye());
    let Some(stamp) = previous else {
        return Some(compute());
    };
    let unchanged = || {
        world.contact_proof_unchanged_since(stamp.revision, stamp.probes.active_revision, hazard)
            || world.contact_unchanged_since(stamp.min, stamp.max, stamp.revision, hazard)
    };
    if stamp.position == pos && stamp.shape == shape {
        if unchanged() {
            return None;
        }
        return Some((stamp.min, stamp.max, stamp.probes.cells));
    }
    let cells = compute();
    if cells != (stamp.min, stamp.max, stamp.probes.cells) || !unchanged() {
        return Some(cells);
    }
    stamp.position = pos;
    stamp.shape = shape;
    if stamp.probes.cauldron == CauldronProof::Outside {
        stamp.probes.cauldron = CauldronProof::Unchecked;
    }
    None
}

/// What the pure classifier leaves for the serial owner on one row.
#[derive(Default)]
struct ContactWork {
    /// The exact serial scan ([`scan_row`]) is required.
    scan: bool,
    /// Quiet row with a live burn timer or burning bit: only `retained_burn`.
    burn: bool,
    /// The feet sit in a cauldron's interior and the cell holds a cauldron.
    cauldron: bool,
    /// Attribution for [`take_work_counts`]; rows with no work are never listed otherwise.
    #[cfg(test)]
    quiet: bool,
    #[cfg(test)]
    sampled: bool,
}

/// Geometric verdict of the cold-free classifier for a living row.
enum Verdict {
    Scan,
    Quiet,
    FeetOnly,
}

/// Cauldron kind codes in [`Scratch::cauldron`].
const CAULDRON_WATER: u8 = 1;
const CAULDRON_POWDER_SNOW: u8 = 2;
const CAULDRON_LAVA: u8 = 3;

/// `[kind, level]` for every block state; kind 0 is not a cauldron.
fn cauldron_table(state: &TickState) -> Vec<[u8; 2]> {
    (0..state.registry.hazard_flags.len() as u32)
        .map(|id| {
            let Some(block) = state.registry.blocks.by_id(mc_world::BlockStateId(id)) else {
                return [0, 0];
            };
            let kind = match block.block.id.path() {
                "water_cauldron" => CAULDRON_WATER,
                "powder_snow_cauldron" => CAULDRON_POWDER_SNOW,
                "lava_cauldron" => CAULDRON_LAVA,
                _ => return [0, 0],
            };
            let level = block
                .properties
                .iter()
                .find(|(key, _)| key == "level")
                .and_then(|(_, value)| value.parse::<u8>().ok())
                .unwrap_or(0);
            [kind, level]
        })
        .collect()
}

/// The feet cell of a living, alive mob or player whose feet are inside a
/// cauldron's interior box (not the rim or wall); the block is read later.
#[inline]
fn cauldron_cell(body: &crate::entities::Body, pos: [f64; 3]) -> Option<(i32, i32, i32)> {
    if !body.alive
        || !matches!(
            body.kind,
            crate::entities::EntityKind::Mob { .. } | crate::entities::EntityKind::Player { .. }
        )
    {
        return None;
    }
    let fx = pos[0] - pos[0].floor();
    let fz = pos[2] - pos[2].floor();
    if fx < 0.125 || fx > 0.875 || fz < 0.125 || fz > 0.875 {
        return None;
    }
    let cell = (
        pos[0].floor() as i32,
        pos[1].floor() as i32,
        pos[2].floor() as i32,
    );
    // Feet must be within the cauldron's height, not standing on top.
    if pos[1] - (cell.1 as f64) >= 1.0 || pos[1] - (cell.1 as f64) < 0.0 {
        return None;
    }
    Some(cell)
}

/// Pure per-row classifier. Quiet survivors only need `retained_burn`, and
/// only while a burn timer or the burning bit is live: both are read here, on
/// the pool, so the serial owner never touches the cold row of a cold mob. A
/// cauldron under the feet is found here too; no block write of this pass
/// turns a non-cauldron cell into one, so the serial pass need only revisit
/// the flagged rows and re-read their live state.
fn classify_row(pass: &Pass, index: usize, memo: &mut Option<Memo>) -> Option<ContactWork> {
    let entities = pass.entities;
    let body = &entities.bodies()[index];
    let world = pass.world;
    let mut work = ContactWork::default();
    let mut proof = None;
    match classify_contact(pass, index, memo)? {
        Verdict::FeetOnly => {}
        Verdict::Scan => work.scan = true,
        Verdict::Quiet => {
            proof = memo.as_mut().and_then(Memo::body);
            #[cfg(test)]
            {
                work.quiet = true;
            }
            let slot = crate::entities::EntitySlot(index as u32);
            work.burn = body.burn_ticks != 0
                || entities
                    .clean_burning_bit(slot)
                    .unwrap_or_else(|| entities.row(slot).appearance.shared_flags & 1 != 0);
        }
    }
    if proof
        .as_ref()
        .is_none_or(|s| s.probes.cauldron == CauldronProof::Unchecked)
    {
        let position = entities.positions()[index];
        let cell = cauldron_cell(body, position);
        let revision = world.revision_now();
        let clear = cell.is_none_or(|c| {
            #[cfg(test)]
            {
                work.sampled = true;
            }
            let Some(id) = world.block_at(c.0, c.1, c.2) else {
                return false;
            };
            work.cauldron = pass.cauldrons.get(id as usize).is_some_and(|c| c[0] != 0);
            // Neither a real cauldron nor an overlay that can revert before
            // fold without a revision bump can prove absence.
            !work.cauldron
                && (world.overlay_is_empty()
                    || world.contact_unchanged_since(c, c, revision, pass.hazard))
        });
        if clear && !work.scan {
            if let Some(stamp) = proof {
                stamp.probes.cauldron = if cell.is_some() {
                    CauldronProof::ClearCell
                } else {
                    CauldronProof::Outside
                };
            } else {
                *memo = Some(Memo::Feet {
                    entity: body.id,
                    kind: body.kind,
                    position,
                    active_revision: world.active_revision(),
                    cell,
                    revision,
                });
            }
        }
    }
    let any = work.scan || work.burn || work.cauldron;
    #[cfg(test)]
    let any = any || work.quiet || work.sampled;
    any.then_some(work)
}

/// Read-only inputs shared by every row of one classification pass.
struct Pass<'a> {
    entities: &'a crate::entities::EntityStore,
    world: &'a crate::world::ChunkWorld,
    registry: &'a crate::registry::CoreRegistry,
    hazard: &'a crate::world::SectionMatchCache,
    cauldrons: &'a [[u8; 2]],
    border: crate::command_border::Border,
}

/// Share one resident-column lookup across a multi-cell eye/body scan.
/// Seam and pending-overlay reads still use the full world reader.
#[inline]
fn contact_reader(
    world: &crate::world::ChunkWorld,
    min: (i32, i32, i32),
    max: (i32, i32, i32),
    [support, eye_min, eye_max]: [[i32; 3]; 3],
    multi_cell: bool,
) -> impl Fn(i32, i32, i32) -> Option<u32> + Copy + '_ {
    let borrowed = if multi_cell && world.overlay_is_empty() {
        let column = crate::boundary::ChunkPos {
            x: min.0 >> 4,
            z: min.2 >> 4,
        };
        let same = |x: i32, z: i32| x >> 4 == column.x && z >> 4 == column.z;
        (same(max.0, max.2)
            && same(support[0], support[2])
            && same(eye_min[0], eye_min[2])
            && same(eye_max[0], eye_max[2]))
        .then(|| world.chunk(column))
        .flatten()
    } else {
        None
    };
    move |x: i32, y: i32, z: i32| match borrowed {
        Some(chunk) => chunk
            .get_block((x & 15) as u8, y, (z & 15) as u8)
            .map(|id| id.0),
        None => world.block_at(x, y, z),
    }
}

/// Whether the exact cells of one body hold neither a suffocating eye block
/// nor a hazard (body cells or magma support): the verdict the serial scan
/// would reach for a row with no hazard, as pure reads.
///
/// The section-palette gates alone rule out most rows. A gate that fires only
/// says some state in the 16-high section matches (a roof, a wall or a pond
/// elsewhere in it), so the exact cells are read here, on the pool, instead of
/// handing every moved mob in such a section to the serial scan. Missing
/// chunks read as `None`, which neither suffocates nor holds a hazard, as in
/// [`scan_row`]; overlay edits are seen through `block_at`.
fn exactly_clear(
    pass: &Pass,
    min: (i32, i32, i32),
    max: (i32, i32, i32),
    [support, eye_min, eye_max]: [[i32; 3]; 3],
) -> bool {
    let (world, hazard, registry) = (pass.world, pass.hazard, pass.registry);
    let suffocates = |id: u32| registry.light.suffocating(id) == Some(true);
    let flags = &registry.hazard_flags;
    let eye_gate = world.may_hold_matching_state_shared(
        (eye_min[0], eye_min[1], eye_min[2]),
        (eye_max[0], eye_max[1], eye_max[2]),
        hazard,
        |seen| suffocates(seen.0),
    );
    let gated =
        world.may_hold_matching_state_shared((min.0, support[1], min.2), max, hazard, |seen| {
            flags.get(seen.0 as usize).copied().unwrap_or(0) != 0
        });
    let block_at = contact_reader(
        world,
        min,
        max,
        [support, eye_min, eye_max],
        gated || (eye_gate && eye_min != eye_max),
    );
    if eye_gate {
        for x in eye_min[0]..=eye_max[0] {
            for y in eye_min[1]..=eye_max[1] {
                for z in eye_min[2]..=eye_max[2] {
                    if block_at(x, y, z).is_some_and(suffocates) {
                        return false;
                    }
                }
            }
        }
    }
    if !gated {
        return true;
    }
    let flag_at = |x, y, z| {
        block_at(x, y, z)
            .and_then(|id| flags.get(id as usize).copied())
            .unwrap_or(0)
    };
    flag_at(support[0], support[1], support[2]) & HAZARD_MAGMA == 0
        && (min.0..=max.0)
            .all(|x| (min.1..=max.1).all(|y| (min.2..=max.2).all(|z| flag_at(x, y, z) == 0)))
}

/// Classify body contact separately from the live cauldron tail. `None`
/// means neither pass needs work; `FeetOnly` still requires the inset check.
///
/// A mob without a valid proof (new, moved to other cells, or its chunk
/// changed) is proven quiet here when its exact eye cell, body cells and
/// foot-support cell hold no hazard or suffocating state ([`exactly_clear`]):
/// the serial scan would then find nothing, bank this exact stamp and only run
/// `retained_burn`. Rows with a real hazard or suffocation keep the exact
/// serial scan.
fn classify_contact(pass: &Pass, index: usize, memo: &mut Option<Memo>) -> Option<Verdict> {
    let (entities, world, hazard) = (pass.entities, pass.world, pass.hazard);
    let row = &entities.bodies()[index];
    let type_id = match row.kind {
        crate::entities::EntityKind::Mob { type_id } if row.alive => type_id,
        crate::entities::EntityKind::Player { .. } | crate::entities::EntityKind::Item { .. } => {
            return Some(Verdict::Scan);
        }
        _ => {
            *memo = None;
            return None;
        }
    };
    let pos = entities.positions()[index];
    // Only the same excluded mob in the same simulation set can reuse a
    // feet-only miss. Chunk edits and pending writes are a separate fence.
    if let Some(Memo::Feet {
        entity,
        kind,
        position,
        active_revision,
        cell,
        revision,
    }) = memo
        && *entity == row.id
        && *kind == row.kind
        && *position == pos
        && *active_revision == world.active_revision()
        && cell.is_none_or(|c| {
            world.contact_proof_unchanged_since(*revision, *active_revision, hazard)
                || world.contact_unchanged_since(c, c, *revision, hazard)
        })
    {
        return None;
    }
    // Data-defined blueprints are living through their presentation type.
    let living = LIVING_BY_TYPE
        .get(mc_blueprint::wire_type_id(type_id) as usize)
        .copied()
        .unwrap_or(false);
    let shape = [row.half_width, row.height];
    let previous = memo
        .as_mut()
        .and_then(Memo::body)
        .filter(|stamp| stamp.entity == row.id);
    // Membership is independent of block revisions. A body proof was made
    // in an active column; only the same x/z and activity epoch inherit it.
    let (foot_xz, known_active) = if let Some(stamp) = previous.as_ref()
        && stamp.position[0] == pos[0]
        && stamp.position[2] == pos[2]
    {
        (
            [stamp.probes.cells[0][0], stamp.probes.cells[0][2]],
            stamp.probes.active_revision == world.active_revision(),
        )
    } else {
        ([floor_i32(pos[0]), floor_i32(pos[2])], false)
    };
    if !living || (!known_active && !world.is_active(foot_xz[0] >> 4, foot_xz[1] >> 4)) {
        *memo = None;
        return Some(Verdict::FeetOnly);
    }
    let border = pass.border;
    if border.damage_per_block > 0.0
        && (pos[0] - border.center_x)
            .abs()
            .max((pos[2] - border.center_z).abs())
            > border.size * 0.5 + border.safe_zone
    {
        return Some(Verdict::Scan);
    }
    let Some((min, max, probes)) =
        cells_to_scan(world, hazard, previous, pos, shape, foot_xz, || {
            eye_height(row.kind, 0, row.height)
        })
    else {
        if !known_active && let Some(Memo::Body(stamp)) = memo {
            stamp.probes.active_revision = world.active_revision();
        }
        return Some(Verdict::Quiet);
    };
    if !exactly_clear(pass, min, max, probes) {
        return Some(Verdict::Scan);
    }
    *memo = Some(Memo::Body(crate::world::ContactStamp {
        entity: row.id,
        position: pos,
        shape,
        min,
        max,
        probes: HazardProbes {
            cells: probes,
            cauldron: CauldronProof::Unchecked,
            active_revision: world.active_revision(),
        },
        revision: world.revision_now(),
    }));
    Some(Verdict::Quiet)
}

/// Classify admitted rows on the pool (pure reads), then run the exact serial
/// scan, in row order, only for rows that need it, so intent, fire and
/// appearance sequences match the all-serial pass. Cauldron contact follows
/// all scans, as before, over the rows the classifier flagged.
pub(crate) fn run_with(
    state: &mut TickState,
    intents: &mut Vec<Intent>,
    min_parallel: usize,
) -> StageTimes {
    let start = std::time::Instant::now();
    // Take the reused predicate caches out of tick state (restored at the end
    // so capacity survives across ticks); reset once for this read-only pass.
    // `negative` retains capacity; stale slots beyond the live length are ignored.
    let mut scratch = std::mem::take(&mut state.contact_hazards_scratch);
    scratch.hazard.reset(&state.world);
    scratch.suffocation.reset(&state.world);
    if scratch.cauldron.is_empty() {
        scratch.cauldron = cauldron_table(state);
    }
    let rows = state.entities.len();
    if scratch.negative.len() < rows {
        scratch.negative.resize(rows, None);
    }
    let admission = scratch
        .admission
        .select(state, &mut scratch.negative[..rows]);
    #[cfg(test)]
    count_work(
        0,
        if admission.is_empty() {
            rows
        } else {
            admission
                .iter()
                .map(|word| word.count_ones() as usize)
                .sum()
        },
    );
    let pending = {
        let pass = Pass {
            entities: &state.entities,
            world: &state.world,
            registry: &state.registry,
            hazard: &scratch.hazard,
            cauldrons: &scratch.cauldron,
            border: state.border,
        };
        classify_rows(
            &mut scratch.negative[..rows],
            min_parallel,
            admission,
            |index, stamp| classify_row(&pass, index, stamp),
        )
    };
    let classified = std::time::Instant::now();
    // This pass cannot spawn/remove rows; indexing avoids an ID snapshot.
    let mut has_cauldron = false;
    for &(index, ref work) in pending.iter().flatten() {
        has_cauldron |= work.cauldron;
        #[cfg(test)]
        if work.sampled {
            count_work(4, 1);
        }
        #[cfg(test)]
        if work.quiet {
            count_work(2, 1);
        }
        if work.scan {
            #[cfg(test)]
            count_work(1, 1);
            scan_row(state, &mut scratch, intents, index as usize);
        } else if work.burn {
            retained_burn(
                state,
                crate::entities::EntitySlot(index),
                false,
                false,
                intents,
            );
        }
    }
    let cauldron_start = std::time::Instant::now();
    if has_cauldron {
        for &(index, ref work) in pending.iter().flatten() {
            if work.cauldron {
                cauldron_row(
                    state,
                    &scratch.cauldron,
                    crate::entities::EntitySlot(index),
                    intents,
                );
            }
        }
    }
    state.contact_hazards_scratch = scratch;
    StageTimes {
        classify: classified - start,
        serial: cauldron_start - classified,
        cauldron: cauldron_start.elapsed(),
    }
}

/// Vanilla cauldron contents contact for one flagged row: a burning living
/// entity inside a water cauldron is extinguished (one level debited); powder
/// snow melts one level into water; a living entity inside lava is burned and
/// ignited. Only the interior counts, not touching the exterior wall. The
/// block is re-read live: an earlier row of this pass may have debited it.
fn cauldron_row(
    state: &mut TickState,
    cauldrons: &[[u8; 2]],
    slot: crate::entities::EntitySlot,
    intents: &mut Vec<Intent>,
) {
    let body = state.entities.body(slot);
    let Some(cell) = cauldron_cell(body, state.entities.pos(slot)) else {
        return;
    };
    let Some(current) = state.world.block_at(cell.0, cell.1, cell.2) else {
        return;
    };
    let [kind, level] = cauldrons.get(current as usize).copied().unwrap_or([0, 0]);
    let id = body.id;
    match kind {
        CAULDRON_WATER | CAULDRON_POWDER_SNOW if level > 0 && body.burn_ticks > 0 => {
            if !lower_cauldron(state, cell, level) {
                return;
            }
            let (body, row) = state.entities.parts_mut(slot);
            body.burn_ticks = 0;
            Arc::make_mut(&mut row.appearance).shared_flags &= !1;
            state.appearance_changed.push(id);
        }
        CAULDRON_LAVA => {
            damage(state, id, DamageKind::Lava, 4.0, intents);
            ignite(state, id, 300);
        }
        _ => {}
    }
}

/// The pre-split cauldron pass over every row, by block name. Differential
/// tests compare it against the flagged-row pass.
#[cfg(test)]
pub(crate) fn cauldron_contact(state: &mut TickState, intents: &mut Vec<Intent>) {
    let count = state.entities.len();
    for index in 0..count {
        let slot = crate::entities::EntitySlot(index as u32);
        let body = state.entities.body(slot);
        let pos = state.entities.pos(slot);
        if !body.alive {
            continue;
        }
        let living = matches!(
            body.kind,
            crate::entities::EntityKind::Mob { .. } | crate::entities::EntityKind::Player { .. }
        );
        if !living {
            continue;
        }
        // Interior: feet inside the cell's inset box, not on the rim or wall.
        let fx = pos[0] - pos[0].floor();
        let fz = pos[2] - pos[2].floor();
        if fx < 0.125 || fx > 0.875 || fz < 0.125 || fz > 0.875 {
            continue;
        }
        let cell = (
            pos[0].floor() as i32,
            pos[1].floor() as i32,
            pos[2].floor() as i32,
        );
        let Some(current) = state.world.block_at(cell.0, cell.1, cell.2) else {
            continue;
        };
        let Some(block) = state.registry.blocks.by_id(mc_world::BlockStateId(current)) else {
            continue;
        };
        let name = block.block.id.path().to_owned();
        let level = block
            .properties
            .iter()
            .find(|(key, _)| key == "level")
            .and_then(|(_, value)| value.parse::<u8>().ok())
            .unwrap_or(0);
        let id = body.id;
        match name.as_str() {
            "water_cauldron" | "powder_snow_cauldron" if level > 0 && body.burn_ticks > 0 => {
                if !lower_cauldron(state, cell, level) {
                    continue;
                }
                let (body, row) = state.entities.parts_mut(slot);
                body.burn_ticks = 0;
                Arc::make_mut(&mut row.appearance).shared_flags &= !1;
                state.appearance_changed.push(id);
            }
            "lava_cauldron" => {
                damage(state, id, DamageKind::Lava, 4.0, intents);
                ignite(state, id, 300);
            }
            _ => {}
        }
    }
}

/// Debit one cauldron level serially: water drops one level (1 empties);
/// powder snow melts into water one level lower.
fn lower_cauldron(state: &mut TickState, cell: (i32, i32, i32), level: u8) -> bool {
    use mc_data::Identifier;
    let at = crate::boundary::BlockPos {
        x: cell.0,
        y: cell.1,
        z: cell.2,
    };
    if !crate::fluids::vessel_active(state, at) {
        return false;
    }
    let next = if level <= 1 {
        state
            .registry
            .blocks
            .block(&Identifier::parse(mc_data::blocks::CAULDRON).expect("vanilla block"))
            .expect("cauldron")
            .default
            .0
    } else {
        state
            .registry
            .blocks
            .by_name_and_props(
                &Identifier::parse(mc_data::blocks::WATER_CAULDRON).expect("vanilla block"),
                &[("level".into(), (level - 1).to_string())],
            )
            .expect("water cauldron level")
            .0
    };
    state.world.set_block(at.x, at.y, at.z, next);
    state
        .world
        .hydro
        .evaporate(u64::from(crate::fluids::hydro::BOTTLE));
    if let Some((_, value)) = state
        .merge_block_writes
        .iter_mut()
        .find(|(written, _)| *written == at)
    {
        *value = next;
    } else {
        state.merge_block_writes.push((at, next));
    }
    true
}

/// The pre-split behaviour: the exact serial scan over every row. Differential
/// tests compare it against [`run_with`] on any thread count.
#[cfg(test)]
pub(crate) fn run_all_serial(state: &mut TickState, intents: &mut Vec<Intent>) {
    let mut scratch = std::mem::take(&mut state.contact_hazards_scratch);
    scratch.hazard.reset(&state.world);
    scratch.suffocation.reset(&state.world);
    if scratch.negative.len() < state.entities.len() {
        scratch.negative.resize(state.entities.len(), None);
    }
    for index in 0..state.entities.len() {
        scan_row(state, &mut scratch, intents, index);
    }
    state.contact_hazards_scratch = scratch;
    cauldron_contact(state, intents);
}

/// A departing player no longer has a row when the dimension contact batch
/// runs. Consume that row here, once, with the same scan and retained clock.
pub(crate) fn departing_contact(
    state: &mut TickState,
    slot: crate::entities::EntitySlot,
    intents: &mut Vec<Intent>,
) {
    let mut scratch = std::mem::take(&mut state.contact_hazards_scratch);
    scratch.hazard.reset(&state.world);
    scratch.suffocation.reset(&state.world);
    let index = slot.0 as usize;
    if scratch.negative.len() <= index {
        scratch.negative.resize(index + 1, None);
    }
    scan_row(state, &mut scratch, intents, index);
    state.contact_hazards_scratch = scratch;
}

/// One renewal per player contact, not per touched block. The old clock
/// loses one tick before a positive burn gains one or two, net zero or one.
fn player_fire_ticks(
    state: &mut TickState,
    slot: crate::entities::EntitySlot,
    contact_ticks: u8,
) -> u32 {
    let body = state.entities.body(slot);
    if body.burn_ticks > 0 {
        let mut rng = crate::natural_spawn::Rng(
            state.world.seed() as u64 ^ state.tick.rotate_left(17) ^ body.id.0 as u64,
        );
        return body.burn_ticks.saturating_add(rng.below(2) as u32).max(160);
    }
    if contact_ticks + 1 == crate::player::FIRE_IGNITION_TICKS {
        return 160;
    }
    if let Some(player) = state.players.get_mut(&body.id) {
        player.fire_contact_ticks = contact_ticks + 1;
    }
    0
}

fn scan_row(state: &mut TickState, scratch: &mut Scratch, intents: &mut Vec<Intent>, index: usize) {
    let living_by_type = &*LIVING_BY_TYPE;
    let slot = crate::entities::EntitySlot(index as u32);
    let body = state.entities.body(slot);
    let kind = body.kind;
    let body_height = body.height;
    let is_player = matches!(kind, crate::entities::EntityKind::Player { .. });
    let living = if is_player {
        true
    } else if let crate::entities::EntityKind::Mob { type_id } = kind {
        living_by_type
            .get(mc_blueprint::wire_type_id(type_id) as usize)
            .copied()
            .unwrap_or(false)
    } else {
        false
    };
    let item = matches!(kind, crate::entities::EntityKind::Item { .. });
    let entity = body.id;
    if !body.alive || (!living && !item) {
        scratch.negative[index] = None;
        return;
    }
    let pos = state.entities.pos(slot);
    let shape = [body.half_width, body.height];
    // A dry endpoint cannot disprove a fire crossing. An End portal
    // truncates the accepted path before the remaining source-world leg.
    let prior = if is_player {
        scratch.end_motion.accepted_heat(entity)
    } else {
        Default::default()
    };
    let previous = scratch.negative[index]
        .as_mut()
        .and_then(Memo::body)
        .filter(|stamp| prior.flags == 0 && !item && stamp.entity == entity);
    // Reuse exact foot coordinates as well as body cells on a resting row.
    // Activity still gets checked every pass, even when content is unchanged.
    let foot_xz = if let Some(stamp) = previous.as_ref()
        && stamp.position[0] == pos[0]
        && stamp.position[2] == pos[2]
    {
        [stamp.probes.cells[0][0], stamp.probes.cells[0][2]]
    } else {
        [floor_i32(pos[0]), floor_i32(pos[2])]
    };
    let mut sneaking = state.entities.row(slot).appearance.shared_flags & 2 != 0;
    let mut moving = true;
    let mut immune = false;
    // Leave may precede the active-centre refresh. An accepted crossing
    // still counts, but an unavailable chunk isn't proof of a dry tick.
    let active = prior.flags != 0 || state.world.is_active(foot_xz[0] >> 4, foot_xz[1] >> 4);
    let mut fire_contact_ticks = 0;
    // Non-players keep `moving = true`; only players have player-map rows.
    if is_player && let Some(player) = state.players.get_mut(&entity) {
        immune = player.creative() || player.spectator() || player.vitals.is_dead();
        // A dry tick, including a cached negative scan, breaks the streak.
        if active || immune {
            fire_contact_ticks = std::mem::take(&mut player.fire_contact_ticks);
        }
        moving = player.last_contact_position.is_some_and(|old| {
            (old[0] - pos[0]).abs() > 1.0e-9 || (old[2] - pos[2]).abs() > 1.0e-9
        });
        player.last_contact_position = Some(pos);
        sneaking |= state.entities.row(slot).appearance.pose == 5;
    }
    if immune {
        // Contact hazards do not apply, but the fire clock still runs and water
        // still douses it (vanilla Entity.baseTick), so a creative player does
        // not leave creative burning. The damage pass is discarded.
        let water = crate::conduit::water(state, [pos[0], pos[1] + shape[1] * 0.5, pos[2]]);
        retained_burn(state, slot, water, false, &mut Vec::new());
        scratch.negative[index] = None;
        return;
    }
    if living && state.border.damage_per_block > 0.0 {
        let border = state.border;
        let outside = (pos[0] - border.center_x)
            .abs()
            .max((pos[2] - border.center_z).abs())
            - border.size * 0.5
            - border.safe_zone;
        if outside > 0.0 {
            damage(
                state,
                entity,
                DamageKind::OutsideBorder,
                (outside * border.damage_per_block) as f32,
                intents,
            );
        }
    }
    if !active {
        scratch.negative[index] = None;
        return;
    }
    let row = state.entities.row(slot);
    let Some((body_min, body_max, [support, eye_min, eye_max])) = cells_to_scan(
        &state.world,
        &scratch.hazard,
        previous,
        pos,
        shape,
        foot_xz,
        || eye_height(kind, row.appearance.pose, body_height),
    ) else {
        retained_burn(state, slot, false, false, intents);
        return;
    };
    // Gate the eye-box reads on resident sections holding any
    // suffocating state; overlay/missing chunks fail open to the exact
    // read so a fresh wall still suffocates.
    let eye_gate = state.world.may_hold_matching_state_cached(
        (eye_min[0], eye_min[1], eye_min[2]),
        (eye_max[0], eye_max[1], eye_max[2]),
        &mut scratch.suffocation,
        |seen| state.registry.light.suffocating(seen.0) == Some(true),
    );
    // Player-only: after the suffocation probe so mobs skip the lookup.
    let frost_walker = is_player
        && state.players.get(&entity).is_some_and(|p| {
            p.inventory.slots[36]
                .enchantments
                .iter()
                .any(|enchantment| {
                    enchantment.id.as_str() == "minecraft:frost_walker" && enchantment.level > 0
                })
        });
    // Gate body hazard samples (plus the magma support read) on section
    // palettes matching any nonzero hazard flag. The box conservatively
    // covers every scanned body cell plus the foot-center support cell
    // below; overlay/missing chunks fail open to the exact scan.
    let gate_min = (body_min.0, support[1], body_min.2);
    let gate_max = body_max;
    // A raw hit blocks memoization even when sneaking, frost-walker or
    // berry-motion rules suppress its current damage.
    let mut raw_body_hazard = false;
    let gated = {
        let flags = &state.registry.hazard_flags;
        state.world.may_hold_matching_state_cached(
            gate_min,
            gate_max,
            &mut scratch.hazard,
            |seen| flags.get(seen.0 as usize).copied().unwrap_or(0) != 0,
        )
    };
    let block_at = contact_reader(
        &state.world,
        body_min,
        body_max,
        [support, eye_min, eye_max],
        gated || (eye_gate && eye_min != eye_max),
    );
    #[cfg(test)]
    let block_at = |x, y, z| {
        count_work(3, 1);
        block_at(x, y, z)
    };
    let flag_at = |x, y, z| {
        block_at(x, y, z)
            .and_then(|id| state.registry.hazard_flags.get(id as usize).copied())
            .unwrap_or(0)
    };
    let mut suffocates = false;
    if eye_gate {
        'eye: for x in eye_min[0]..=eye_max[0] {
            for y in eye_min[1]..=eye_max[1] {
                for z in eye_min[2]..=eye_max[2] {
                    if block_at(x, y, z)
                        .is_some_and(|id| state.registry.light.suffocating(id) == Some(true))
                    {
                        suffocates = true;
                        break 'eye;
                    }
                }
            }
        }
    }
    let raw_magma_support =
        gated && flag_at(support[0], support[1], support[2]) & HAZARD_MAGMA != 0;
    let hot = gated && !sneaking && !frost_walker && raw_magma_support;
    let (mut water, mut lava, mut fire, mut cactus, mut berry, mut campfire, mut soul_campfire) =
        (false, false, false, false, false, false, false);
    if gated {
        for x in body_min.0..=body_max.0 {
            for y in body_min.1..=body_max.1 {
                for z in body_min.2..=body_max.2 {
                    let flags = flag_at(x, y, z);
                    if flags == 0 {
                        continue;
                    }
                    raw_body_hazard = true;
                    // State flags bake in age/lit properties; movement
                    // and posture still gate only the damage intent.
                    if flags & HAZARD_WATER != 0 {
                        water = true;
                    } else if flags & HAZARD_LAVA != 0 {
                        lava = true;
                    } else if flags & HAZARD_FIRE != 0 {
                        fire |= !is_player
                            || crate::end_portals::motion::Bounds::fire(
                                crate::boundary::BlockPos { x, y, z },
                                shape[0],
                                shape[1],
                            )
                            .contains(pos);
                    } else if flags & HAZARD_CACTUS != 0 {
                        cactus = true;
                    } else if flags & HAZARD_BERRY != 0 {
                        berry |= moving;
                    } else if flags & HAZARD_CAMPFIRE != 0 {
                        campfire = true;
                    } else if flags & HAZARD_SOUL_CAMPFIRE != 0 {
                        soul_campfire = true;
                    }
                }
            }
        }
    }
    if item {
        let kind = if cactus {
            Some(DamageKind::Cactus)
        } else if lava {
            Some(DamageKind::Lava)
        } else if fire {
            Some(DamageKind::InFire)
        } else {
            None
        };
        if let Some(kind) = kind
            && !row
                .item
                .as_ref()
                .is_some_and(|item| crate::item_hazards::resistant(state, item, kind))
        {
            damage(state, entity, kind, 1.0, intents);
        }
        scratch.negative[index] = None;
        return;
    }
    // A dragon has noPhysics: inWall slows its flight, but its eye box
    // never deals damage. Keep the raw wall hit out of the absence cache.
    if suffocates && !crate::end_fight::is_dragon(state, slot) {
        damage(state, entity, DamageKind::Suffocation, 1.0, intents)
    }
    if cactus {
        damage(state, entity, DamageKind::Cactus, 1.0, intents)
    }
    if berry {
        damage(state, entity, DamageKind::SweetBerryBush, 1.0, intents)
    }
    if hot {
        damage(state, entity, DamageKind::HotFloor, 1.0, intents)
    }
    // Vanilla campfires hurt sneaking players; Frost Walker boots (which
    // freeze the fire's footing) prevent it. Soul fires deal 2 HP per hit.
    if (campfire || soul_campfire) && !frost_walker {
        damage(
            state,
            entity,
            DamageKind::Campfire,
            if soul_campfire { 2.0 } else { 1.0 },
            intents,
        )
    }
    if is_player
        && (water || lava)
        && let Some(player) = state.players.get_mut(&entity)
    {
        // Only the endpoint affects travel, not lava crossed on the way out.
        player.enter_fluid(lava && !water && state.entities.ground(slot));
    }
    lava |= prior.flags & HAZARD_LAVA != 0;
    fire |= prior.flags & HAZARD_FIRE != 0;
    if lava || fire {
        let (flag, kind, amount) = if lava {
            (HAZARD_LAVA, DamageKind::Lava, 4.0)
        } else {
            (HAZARD_FIRE, DamageKind::InFire, 1.0)
        };
        let seq = prior
            .seq
            .filter(|_| prior.flags & flag != 0)
            .unwrap_or_else(|| state.next_seq(entity));
        damage_at(seq, entity, kind, amount, intents);
    }
    // Bank raw absence independently of the live burn clock. A newly
    // ignited body can remain geometrically quiet throughout its burn.
    scratch.negative[index] = if !suffocates && !raw_body_hazard && !raw_magma_support {
        Some(Memo::Body(crate::world::ContactStamp {
            entity,
            position: pos,
            shape,
            min: body_min,
            max: body_max,
            probes: HazardProbes {
                cells: [support, eye_min, eye_max],
                cauldron: CauldronProof::Unchecked,
                active_revision: state.world.active_revision(),
            },
            revision: state.world.revision_now(),
        }))
    } else {
        None
    };
    if is_player && (lava || fire) {
        // The old clock advances before ignition. FIRE_DAMAGE gates the
        // injury at merge, not the player's timer or first burning image.
        let ticks = if water || crate::conduit::rain_exposed(state, pos) {
            0
        } else if lava {
            state
                .entities
                .body(slot)
                .burn_ticks
                .saturating_sub(1)
                .max(300)
        } else {
            player_fire_ticks(state, slot, fire_contact_ticks)
        };
        set_burn(state, slot, ticks);
        return;
    }
    if (lava || fire) && !water {
        ignite(state, entity, if lava { 300 } else { 160 });
    }
    retained_burn(state, slot, water, lava || fire, intents);
}
