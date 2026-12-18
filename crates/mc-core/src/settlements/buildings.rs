//! Player-built certification. Scans happen only on explicit certify/upgrade;
//! allocator reads the persisted, bounded work-point list, never building volumes.
//! A moved station keeps its slot through the allocator's POI index.
use std::collections::BTreeSet;
use std::fmt;

use mc_script::ScriptWorldBounds;
use serde::{Deserialize, Serialize};

use super::{Registry, SettlementId, SettlementRecord};
use crate::boundary::{BlockPos, ChunkPos};
use crate::registry::CoreRegistry;
use crate::tick::TickState;
use crate::villager::VillagerState;
use mc_villager::VillagerProfession as Profession;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct BuildingId(pub u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BuildingKind {
    House,
    Storage,
    Workshop(Profession),
    Mine,
    LumberCamp,
    Barracks,
    Wall,
    Tower,
    Gate,
}
impl BuildingKind {
    /// Mines leave a shaft open. Walls are checked for continuity, not area.
    pub(super) fn needs_floor(self) -> bool {
        !matches!(self, Self::Mine | Self::Wall)
    }

    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "house" => Self::House,
            "storage" => Self::Storage,
            "mine" => Self::Mine,
            "lumber_camp" | "lumbercamp" => Self::LumberCamp,
            "barracks" => Self::Barracks,
            "wall" => Self::Wall,
            "tower" => Self::Tower,
            "gate" => Self::Gate,
            "armorer" => Self::Workshop(Profession::Armorer),
            "butcher" => Self::Workshop(Profession::Butcher),
            "cartographer" => Self::Workshop(Profession::Cartographer),
            "cleric" => Self::Workshop(Profession::Cleric),
            "farmer" => Self::Workshop(Profession::Farmer),
            "fisherman" => Self::Workshop(Profession::Fisherman),
            "fletcher" => Self::Workshop(Profession::Fletcher),
            "leatherworker" => Self::Workshop(Profession::Leatherworker),
            "librarian" => Self::Workshop(Profession::Librarian),
            "mason" => Self::Workshop(Profession::Mason),
            "builder" => Self::Workshop(Profession::Builder),
            "shepherd" => Self::Workshop(Profession::Shepherd),
            "toolsmith" => Self::Workshop(Profession::Toolsmith),
            "weaponsmith" => Self::Workshop(Profession::Weaponsmith),
            _ => return None,
        })
    }
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::House => "house",
            Self::Storage => "storage",
            Self::Mine => "mine",
            Self::LumberCamp => "lumber_camp",
            Self::Barracks => "barracks",
            Self::Wall => "wall",
            Self::Tower => "tower",
            Self::Gate => "gate",
            Self::Workshop(p) => match p {
                Profession::Armorer => "armorer",
                Profession::Butcher => "butcher",
                Profession::Cartographer => "cartographer",
                Profession::Cleric => "cleric",
                Profession::Farmer => "farmer",
                Profession::Fisherman => "fisherman",
                Profession::Fletcher => "fletcher",
                Profession::Leatherworker => "leatherworker",
                Profession::Librarian => "librarian",
                Profession::Mason => "mason",
                Profession::Builder => "builder",
                Profession::Shepherd => "shepherd",
                Profession::Toolsmith => "toolsmith",
                Profession::Weaponsmith => "weaponsmith",
                _ => "invalid_workshop",
            },
        }
    }
    #[must_use]
    pub fn profession(self) -> Option<Profession> {
        match self {
            Self::Workshop(p)
                if !matches!(
                    p,
                    Profession::None
                        | Profession::Nitwit
                        | Profession::Miner
                        | Profession::Lumberjack
                        | Profession::Soldier
                ) =>
            {
                Some(p)
            }
            Self::Mine => Some(Profession::Miner),
            Self::LumberCamp => Some(Profession::Lumberjack),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Building {
    pub id: BuildingId,
    pub settlement: SettlementId,
    pub kind: BuildingKind,
    pub level: u8,
    pub bounds: ScriptWorldBounds,
    /// Sorted workstation positions (or container positions for Storage).
    pub work_points: Vec<[i32; 3]>,
    pub revision: u64,
    /// Terrain zone certified without placed blocks (`certify_zone`): Mine or
    /// LumberCamp at level 1 only. Provenance, not a configuration flag.
    #[serde(default)]
    pub natural_zone: bool,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Requirement {
    pub description: String,
    pub required: u32,
    pub found: u32,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CertError {
    pub missing: Vec<Requirement>,
}
impl fmt::Display for CertError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (index, r) in self.missing.iter().enumerate() {
            if index != 0 {
                write!(f, "; ")?;
            }
            write!(f, "{}: {}/{}", r.description, r.found, r.required)?;
        }
        Ok(())
    }
}
impl std::error::Error for CertError {}
fn failure(description: &str) -> CertError {
    CertError {
        missing: vec![Requirement {
            description: description.into(),
            required: 1,
            found: 0,
        }],
    }
}
#[must_use]
pub fn job_slots(kind: BuildingKind, level: u8) -> usize {
    if !(1..=3).contains(&level) {
        return 0;
    }
    if kind == BuildingKind::Barracks {
        usize::from(level) * 2
    } else if kind.profession().is_some() {
        usize::from(level)
    } else {
        0
    }
}
#[must_use]
pub fn requirements(kind: BuildingKind, level: u8) -> Vec<Requirement> {
    let l = u32::from(level.clamp(1, 3));
    let height = if kind == BuildingKind::Tower {
        2 * l + 4
    } else {
        4
    };
    let mut entries = vec![("footprint", (l + 2).pow(2)), ("height", height)];
    match kind {
        BuildingKind::House | BuildingKind::Barracks => {
            entries.extend([
                (
                    "beds",
                    if kind == BuildingKind::Barracks {
                        l * 2
                    } else {
                        l
                    },
                ),
                ("roof", 1),
                ("enclosure", 1),
                ("entrance", 1),
            ]);
        }
        BuildingKind::Storage => entries.push(("containers", l)),
        BuildingKind::Workshop(_) | BuildingKind::Mine | BuildingKind::LumberCamp => {
            entries.push(("workstations", l))
        }
        BuildingKind::Wall => {
            entries = vec![
                ("wall length", 4 * l + 1),
                ("wall height", l + 2),
                ("continuous wall", 1),
            ]
        }
        BuildingKind::Tower => entries.extend([("roof", 1), ("enclosure", 1)]),
        BuildingKind::Gate => entries.extend([("entrance", l), ("gate frame", 1)]),
    }
    entries
        .into_iter()
        .map(|(description, required)| Requirement {
            description: description.into(),
            required,
            found: 0,
        })
        .collect()
}
fn dimensions(bounds: ScriptWorldBounds) -> Option<[u32; 3]> {
    let mut dims = [0; 3];
    for (axis, dim) in dims.iter_mut().enumerate() {
        *dim = u32::try_from(i64::from(bounds.max[axis]) - i64::from(bounds.min[axis]) + 1).ok()?;
        if *dim == 0 || *dim > 64 {
            return None;
        }
    }
    (u64::from(dims[0]) * u64::from(dims[1]) * u64::from(dims[2]) <= 32768).then_some(dims)
}
impl Building {
    /// Only a certified slot with a loaded endpoint can be used. Natural zones
    /// have an entrance instead of a placed workstation.
    pub(super) fn live_station(&self, state: &TickState, pos: BlockPos) -> bool {
        state.world.block_at(pos.x, pos.y, pos.z).is_some_and(|id| {
            self.natural_zone || workstation_matches(&state.registry, self.kind, id)
        })
    }
}

fn storage_block(name: &str) -> bool {
    matches!(name, "chest" | "trapped_chest" | "barrel")
}

pub(super) fn is_chest_block(state: &TickState, at: [i32; 3]) -> bool {
    state
        .world
        .block_at(at[0], at[1], at[2])
        .and_then(|id| state.registry.blocks.by_id(mc_world::BlockStateId(id)))
        .is_some_and(|block| storage_block(block.block.id.path()))
}

pub(super) fn inside(bounds: ScriptWorldBounds, pos: [i32; 3]) -> bool {
    (0..3).all(|i| pos[i] >= bounds.min[i] && pos[i] <= bounds.max[i])
}
fn overlaps(a: ScriptWorldBounds, b: ScriptWorldBounds) -> bool {
    (0..3).all(|i| a.min[i] <= b.max[i] && b.min[i] <= a.max[i])
}
fn within(record: &SettlementRecord, bounds: ScriptWorldBounds) -> bool {
    record.encloses(bounds, record.radius)
}
/// Krasnokamen job stations: builder huts, mines and lumber camps are staffed at crafting
/// tables or barrels. Resolved by building kind, so vanilla fishermen keep their barrels.
fn krasnokamen_station(kind: BuildingKind, name: &str) -> bool {
    matches!(
        kind,
        BuildingKind::Workshop(Profession::Builder) | BuildingKind::Mine | BuildingKind::LumberCamp
    ) && matches!(name, "crafting_table" | "barrel")
}
/// Whether `block` is a work station for a building of `kind`: the vanilla profession POI
/// block, or a crafting table for the Krasnokamen kinds above.
pub(crate) fn workstation_matches(registry: &CoreRegistry, kind: BuildingKind, block: u32) -> bool {
    registry
        .blocks
        .by_id(mc_world::BlockStateId(block))
        .is_some_and(|def| krasnokamen_station(kind, def.block.id.path()))
        || matches!(
            super::allocator::poi_kind(registry, block),
            Some(super::allocator::PoiKind::Job(p)) if expected_station(kind, p)
        )
}
fn expected_station(kind: BuildingKind, p: Profession) -> bool {
    match kind {
        BuildingKind::Mine => p == Profession::Toolsmith,
        BuildingKind::LumberCamp => p == Profession::Fletcher,
        BuildingKind::Workshop(expected) => expected == p,
        _ => false,
    }
}
pub(crate) struct Inspection {
    pub(crate) requirements: Vec<Requirement>,
    points: BTreeSet<[i32; 3]>,
}

/// Use the certificate's collision rule, not the stricter liquid-retaining shell.
pub(super) fn solid(state: &TickState, id: u32) -> bool {
    !state.registry.collision_boxes[id as usize].is_empty()
}

#[allow(clippy::too_many_lines)]
pub(crate) fn assess(
    state: &TickState,
    kind: BuildingKind,
    level: u8,
    bounds: ScriptWorldBounds,
) -> Result<Inspection, CertError> {
    let dims = dimensions(bounds).ok_or_else(|| {
        failure("bounds must be ordered, at most 64 blocks per axis and 32768 blocks total")
    })?;
    if matches!(kind, BuildingKind::Workshop(_)) && kind.profession().is_none() {
        return Err(failure("vanilla workshop profession required"));
    }
    let mut beds = 0;
    let mut entrances = 0;
    let mut points = BTreeSet::new();
    let mut roof = true;
    let mut enclosure = true;
    let mut floor = true;
    let mut wall = true;
    let mut gate_frame = true;
    for x in bounds.min[0]..=bounds.max[0] {
        for z in bounds.min[2]..=bounds.max[2] {
            for y in bounds.min[1]..=bounds.max[1] {
                let id = state
                    .world
                    .block_at(x, y, z)
                    .ok_or_else(|| failure("all building chunks must be loaded"))?;
                let definition = state
                    .registry
                    .blocks
                    .by_id(mc_world::BlockStateId(id))
                    .ok_or_else(|| failure("unknown block"))?;
                let name = definition.block.id.path();
                let prop = |key: &str, value: &str| {
                    definition
                        .properties
                        .iter()
                        .any(|(k, v)| k == key && v == value)
                };
                let solid = solid(state, id);
                let edge = x == bounds.min[0]
                    || x == bounds.max[0]
                    || z == bounds.min[2]
                    || z == bounds.max[2];
                if y == bounds.max[1] {
                    roof &= solid;
                }
                if y == bounds.min[1] {
                    floor &= solid;
                }
                if edge && y > bounds.min[1] && y < bounds.max[1] {
                    if solid {
                        enclosure &= true;
                    } else {
                        // Name the cell that breaks the enclosure: the L2 refusal reads
                        // `enclosure: 0/1` with every other requirement met and no way to tell which
                        // block it means (20261125T090331).
                        tracing::warn!(
                            cause = "enclosure_cell",
                            at = ?[x, y, z],
                            block = name,
                            kind = ?kind,
                            "assess: perimeter cell is not solid"
                        );
                        enclosure = false;
                    }
                }
                if (if dims[0] >= dims[2] {
                    z == bounds.min[2]
                } else {
                    x == bounds.min[0]
                }) && y < bounds.min[1] + i32::from(level) + 2
                {
                    wall &= solid;
                }
                if (x == bounds.min[0] || x == bounds.max[0])
                    && (z == bounds.min[2] || z == bounds.max[2])
                {
                    gate_frame &= solid;
                }
                if name.ends_with("_bed")
                    && prop("part", "head")
                    && super::allocator::bed_pair(
                        &state.world,
                        &state.registry,
                        BlockPos { x, y, z },
                    )
                    .is_some()
                {
                    beds += 1;
                }
                if name.ends_with("_door") && prop("half", "lower") {
                    entrances += 1;
                }
                if kind == BuildingKind::Storage && storage_block(name) {
                    points.insert([x, y, z]);
                }
                if workstation_matches(&state.registry, kind, id) {
                    points.insert([x, y, z]);
                }
            }
        }
    }
    let checks: Vec<_> = requirements(kind, level)
        .into_iter()
        .map(|mut r| {
            r.found = match r.description.as_str() {
                "footprint" => {
                    if floor || !kind.needs_floor() {
                        dims[0] * dims[2]
                    } else {
                        0
                    }
                }
                "height" => dims[1],
                "beds" => beds,
                "containers" | "workstations" => points.len() as u32,
                "roof" => u32::from(roof),
                "enclosure" => u32::from(enclosure),
                "entrance" => entrances,
                "wall length" => dims[0].max(dims[2]),
                "wall height" => dims[1],
                "continuous wall" => u32::from(wall),
                "gate frame" => u32::from(gate_frame),
                _ => 0,
            };
            r
        })
        .collect();
    Ok(Inspection {
        requirements: checks,
        points,
    })
}

/// Solid cells a generated piece must hold before its function is counted at
/// all: the seed-24 plains_small_house_1 box measures 169 and
/// plains_medium_house_1 543 solid cells, while a lone bed pair and door is 4
/// and an air or open-water box is 0.
const GENERATED_STRUCTURE_CELLS: u32 = 32;

/// What adoption requires of a generated piece, or `None` for a kind adoption
/// never produces (the strict `requirements` list then applies unchanged).
///
/// A vanilla jigsaw box is not a filled box: the gabled ridge and eaves leave
/// air on its top layer, the door opening and porch leave gaps on its perimeter,
/// and part of its bottom layer is yard. `assess`'s envelope flags are
/// all-or-nothing over the whole box, so a completed generated house cannot meet
/// them. They stay in force for every box this engine places itself (owner,
/// operator, construction, discovery); adoption only confirms that the piece is
/// present (`structure`) and carries its function (beds and a door, a
/// workstation, a container).
fn generated_requirements(kind: BuildingKind, level: u8) -> Option<Vec<Requirement>> {
    let l = u32::from(level.clamp(1, 3));
    let entries: Vec<(&str, u32)> = match kind {
        BuildingKind::House => vec![("beds", l), ("entrance", 1)],
        BuildingKind::Workshop(_) => vec![("workstations", l)],
        BuildingKind::Storage => vec![("containers", l)],
        BuildingKind::Mine
        | BuildingKind::LumberCamp
        | BuildingKind::Barracks
        | BuildingKind::Wall
        | BuildingKind::Tower
        | BuildingKind::Gate => return None,
    };
    Some(
        entries
            .into_iter()
            .chain(std::iter::once(("structure", GENERATED_STRUCTURE_CELLS)))
            .map(|(description, required)| Requirement {
                description: description.into(),
                required,
                found: 0,
            })
            .collect(),
    )
}

/// The generated-piece counterpart of `assess`: the same functional counts, with
/// the piece's substance instead of the envelope. See `generated_requirements`.
pub(crate) fn assess_generated(
    state: &TickState,
    kind: BuildingKind,
    level: u8,
    bounds: ScriptWorldBounds,
) -> Result<Inspection, CertError> {
    let Some(functional) = generated_requirements(kind, level) else {
        return assess(state, kind, level, bounds);
    };
    dimensions(bounds).ok_or_else(|| {
        failure("bounds must be ordered, at most 64 blocks per axis and 32768 blocks total")
    })?;
    let (mut beds, mut entrances, mut solid) = (0_u32, 0_u32, 0_u32);
    let mut points = BTreeSet::new();
    for x in bounds.min[0]..=bounds.max[0] {
        for z in bounds.min[2]..=bounds.max[2] {
            for y in bounds.min[1]..=bounds.max[1] {
                let id = state
                    .world
                    .block_at(x, y, z)
                    .ok_or_else(|| failure("all building chunks must be loaded"))?;
                let definition = state
                    .registry
                    .blocks
                    .by_id(mc_world::BlockStateId(id))
                    .ok_or_else(|| failure("unknown block"))?;
                let name = definition.block.id.path();
                if !state.registry.collision_boxes[id as usize].is_empty() {
                    solid += 1;
                }
                // A generated House needs a bed a resident can sleep in, so the
                // same roof predicate the allocator and migration use decides
                // whether the piece's bed counts (`certified_beds`,
                // `bed_allowed`): a floor or terrain cell above nothing is not
                // a House, and a certified bed that no resident may claim would
                // only inflate the housing demand `needed_kinds` reads.
                if name.ends_with("_bed")
                    && definition
                        .properties
                        .iter()
                        .any(|(key, value)| key == "part" && value == "head")
                    && super::allocator::bed_pair(
                        &state.world,
                        &state.registry,
                        BlockPos { x, y, z },
                    )
                    .is_some()
                    && super::allocator::roofed(&state.world, &state.registry, BlockPos { x, y, z })
                {
                    beds += 1;
                }
                if name.ends_with("_door")
                    && definition
                        .properties
                        .iter()
                        .any(|(key, value)| key == "half" && value == "lower")
                {
                    entrances += 1;
                }
                if kind == BuildingKind::Storage && storage_block(name) {
                    points.insert([x, y, z]);
                }
                if workstation_matches(&state.registry, kind, id) {
                    points.insert([x, y, z]);
                }
            }
        }
    }
    let checks = functional
        .into_iter()
        .map(|mut r| {
            r.found = match r.description.as_str() {
                "beds" => beds,
                "containers" | "workstations" => points.len() as u32,
                "entrance" => entrances,
                "structure" => solid,
                _ => 0,
            };
            r
        })
        .collect();
    Ok(Inspection {
        requirements: checks,
        points,
    })
}

fn inspection_points(
    kind: BuildingKind,
    level: u8,
    inspection: Result<Inspection, CertError>,
) -> Result<Vec<[i32; 3]>, CertError> {
    let Inspection {
        mut requirements,
        points,
    } = inspection?;
    requirements.retain(|requirement| requirement.found < requirement.required);
    if !requirements.is_empty() {
        return Err(CertError {
            missing: requirements,
        });
    }
    let cap = if kind == BuildingKind::Storage {
        64
    } else {
        job_slots(kind, level)
    };
    Ok(points.into_iter().take(cap).collect())
}

pub(crate) fn inspect(
    state: &TickState,
    kind: BuildingKind,
    level: u8,
    bounds: ScriptWorldBounds,
) -> Result<Vec<[i32; 3]>, CertError> {
    inspection_points(kind, level, assess(state, kind, level, bounds))
}

/// Generated-piece admission: the functional rule of `assess_generated`.
pub(crate) fn inspect_generated(
    state: &TickState,
    kind: BuildingKind,
    level: u8,
    bounds: ScriptWorldBounds,
) -> Result<Vec<[i32; 3]>, CertError> {
    inspection_points(kind, level, assess_generated(state, kind, level, bounds))
}

/// Certify a building an owner, an operator or construction authored.
///
/// Every different-kind overlap is refused; see `certify_generated` for the one
/// generated piece that is both a house and its own workplace.
pub(crate) fn certify(
    state: &mut TickState,
    settlement: SettlementId,
    kind: BuildingKind,
    bounds: ScriptWorldBounds,
) -> Result<BuildingId, CertError> {
    certify_impl(state, settlement, kind, bounds, Caller::Strict)
}

/// Certify one kind of a generated piece: only this caller may add a Workshop to
/// a House's exact bounds (and the other way round), because a plains library
/// really is both, and only this caller inspects by piece function and substance
/// (`assess_generated`) instead of the builder envelope. Owner, operator and
/// construction callers keep the strict rule.
pub(crate) fn certify_generated(
    state: &mut TickState,
    settlement: SettlementId,
    kind: BuildingKind,
    bounds: ScriptWorldBounds,
) -> Result<BuildingId, CertError> {
    certify_impl(state, settlement, kind, bounds, Caller::Generated)
}

/// Which inspection a certification answers to. `Generated` is the adoption
/// caller alone; expansion of an existing certificate stays strict either way.
#[derive(Debug, Clone, Copy)]
enum Caller {
    Strict,
    Generated,
}

fn certify_impl(
    state: &mut TickState,
    settlement: SettlementId,
    kind: BuildingKind,
    bounds: ScriptWorldBounds,
    caller: Caller,
) -> Result<BuildingId, CertError> {
    let allow_pair = matches!(caller, Caller::Generated);
    let record = state
        .settlements
        .get(settlement)
        .ok_or_else(|| failure("settlement not found"))?;
    if dimensions(bounds).is_none() || !within(record, bounds) {
        return Err(failure("invalid bounds or outside settlement"));
    }
    let overlapping: Vec<&Building> = record
        .buildings
        .values()
        .filter(|b| overlaps(b.bounds, bounds))
        .collect();
    // This exact certificate already exists: a second re-certification of the
    // same building is satisfied by it, even when a House shares its bounds.
    if let Some(exact) = overlapping
        .iter()
        .find(|b| b.kind == kind && b.bounds.min == bounds.min && b.bounds.max == bounds.max)
    {
        return Ok(exact.id);
    }
    if let Some(existing) = overlapping.first() {
        if overlapping.len() > 1 {
            return Err(failure(
                "building overlaps another certificate; expansion must contain the original bounds",
            ));
        }
        let existing = *existing;
        if existing.kind != kind {
            // One generated piece can be both a house and its own workstation
            // (a plains library holds a lectern beside beds), so exactly that
            // pair certifies twice, on the piece's own bounds: the House record
            // owns the beds and the Workshop record the job site, and neither
            // fact is counted twice.
            if !(allow_pair
                && house_workshop_pair(existing.kind, kind)
                && existing.bounds.min == bounds.min
                && existing.bounds.max == bounds.max)
            {
                return Err(failure(
                    "building overlaps another certificate; expansion must contain the original bounds",
                ));
            }
        } else {
            if !inside(bounds, existing.bounds.min) || !inside(bounds, existing.bounds.max) {
                return Err(failure(
                    "building overlaps another certificate; expansion must contain the original bounds",
                ));
            }
            return expand(state, settlement, existing.id, existing.level, kind, bounds);
        }
    }
    if record.buildings.len() >= 1024 {
        return Err(failure("maximum 1024 buildings per settlement"));
    }
    let sequence = record
        .building_sequence
        .checked_add(1)
        .filter(|n| *n <= u64::from(u32::MAX))
        .ok_or_else(|| failure("building identity exhausted"))?;
    if settlement.0 > u64::from(u32::MAX) {
        return Err(failure("settlement identity exhausted"));
    }
    let points = match caller {
        Caller::Generated => inspect_generated(state, kind, 1, bounds)?,
        Caller::Strict => inspect(state, kind, 1, bounds)?,
    };
    let id = BuildingId((settlement.0 << 32) | sequence);
    let record = state
        .settlements
        .get_mut(settlement)
        .expect("validated settlement");
    record.building_sequence = sequence;
    record.revision = record.revision.saturating_add(1);
    record.buildings.insert(
        id,
        Building {
            id,
            settlement,
            kind,
            level: 1,
            bounds,
            work_points: points,
            revision: 1,
            natural_zone: false,
        },
    );
    state.settlements.label_buildings.insert(id);
    wake_residents(state, settlement);
    Ok(id)
}
/// The one generated piece that is both a house and its own workplace: a plains
/// library's lectern beside its beds. Only this pair certifies twice, and only on
/// the piece's own bounds.
fn house_workshop_pair(a: BuildingKind, b: BuildingKind) -> bool {
    matches!(
        (a, b),
        (BuildingKind::House, BuildingKind::Workshop(_))
            | (BuildingKind::Workshop(_), BuildingKind::House)
    )
}

/// Grow an existing certificate to contain `bounds`; the caller checked same kind
/// and containment.
fn expand(
    state: &mut TickState,
    settlement: SettlementId,
    id: BuildingId,
    level: u8,
    kind: BuildingKind,
    bounds: ScriptWorldBounds,
) -> Result<BuildingId, CertError> {
    let points = inspect(state, kind, level, bounds)?;
    let record = state
        .settlements
        .get_mut(settlement)
        .expect("validated settlement");
    record.revision = record.revision.saturating_add(1);
    let building = record.buildings.get_mut(&id).expect("validated building");
    building.bounds = bounds;
    building.work_points = points;
    building.natural_zone = false;
    building.revision = building.revision.saturating_add(1);
    state.settlements.label_buildings.insert(id);
    wake_residents(state, settlement);
    Ok(id)
}

pub(crate) fn upgrade(state: &mut TickState, id: BuildingId) -> Result<(), CertError> {
    let settlement = SettlementId(id.0 >> 32);
    let record = state
        .settlements
        .get(settlement)
        .ok_or_else(|| failure("settlement not found"))?;
    let building = record
        .buildings
        .get(&id)
        .ok_or_else(|| failure("building not found"))?;
    if building.level >= 3 {
        return Err(failure("maximum level is 3"));
    }
    let points = inspect(state, building.kind, building.level + 1, building.bounds)?;
    let record = state
        .settlements
        .get_mut(settlement)
        .expect("validated settlement");
    record.revision = record.revision.saturating_add(1);
    let building = record.buildings.get_mut(&id).expect("validated building");
    building.level += 1;
    building.revision = building.revision.saturating_add(1);
    building.work_points = points;
    building.natural_zone = false;
    state.settlements.label_buildings.insert(id);
    wake_residents(state, settlement);
    Ok(())
}

/// Natural zone certification (Mine / LumberCamp level 1): no placed blocks, the
/// terrain itself is the building. `entrance` is the single work point (an open cell
/// inside `bounds`); the allocator treats it as the certified job endpoint.
/// Requirements: lumber zone holds >= 4 log blocks (a grove); mine zone is at least
/// 5x5 with two blocks of depth under the entrance and holds >= 32 stone/ore blocks.
pub(crate) fn certify_zone(
    state: &mut TickState,
    settlement: SettlementId,
    kind: BuildingKind,
    bounds: ScriptWorldBounds,
    entrance: [i32; 3],
) -> Result<BuildingId, CertError> {
    if !matches!(kind, BuildingKind::Mine | BuildingKind::LumberCamp) {
        return Err(failure("only mine and lumber camp zones are natural"));
    }
    let dims = dimensions(bounds).ok_or_else(|| failure("invalid zone bounds"))?;
    if !inside(bounds, entrance) {
        return Err(failure("zone entrance must be inside the zone"));
    }
    let record = state
        .settlements
        .get(settlement)
        .ok_or_else(|| failure("settlement not found"))?;
    if !within(record, bounds) {
        return Err(failure("zone outside settlement"));
    }
    if record
        .buildings
        .values()
        .any(|b| overlaps(b.bounds, bounds))
    {
        return Err(failure("zone overlaps another certificate"));
    }
    if record.buildings.len() >= 1024 {
        return Err(failure("maximum 1024 buildings per settlement"));
    }
    let sequence = record
        .building_sequence
        .checked_add(1)
        .filter(|n| *n <= u64::from(u32::MAX))
        .ok_or_else(|| failure("building identity exhausted"))?;
    if settlement.0 > u64::from(u32::MAX) {
        return Err(failure("settlement identity exhausted"));
    }
    let (mut logs, mut stone) = (0_u32, 0_u32);
    for x in bounds.min[0]..=bounds.max[0] {
        for z in bounds.min[2]..=bounds.max[2] {
            for y in bounds.min[1]..=bounds.max[1] {
                let id = state
                    .world
                    .block_at(x, y, z)
                    .ok_or_else(|| failure("all zone chunks must be loaded"))?;
                let path = state
                    .registry
                    .blocks
                    .by_id(mc_world::BlockStateId(id))
                    .ok_or_else(|| failure("unknown block"))?
                    .block
                    .id
                    .path();
                logs += u32::from(path.ends_with("_log"));
                stone += u32::from(
                    matches!(
                        path,
                        "stone"
                            | "deepslate"
                            | "andesite"
                            | "diorite"
                            | "granite"
                            | "tuff"
                            | "cobblestone"
                    ) || path.ends_with("_ore"),
                );
            }
        }
    }
    let mut missing = Vec::new();
    let mut need = |description: &str, required: u32, found: u32| {
        if found < required {
            missing.push(Requirement {
                description: description.into(),
                required,
                found,
            });
        }
    };
    if kind == BuildingKind::LumberCamp {
        need("zone logs", 4, logs);
    } else {
        need("zone stone", 32, stone);
        need("zone width", 5, dims[0].min(dims[2]));
        let depth = (i64::from(entrance[1]) - i64::from(bounds.min[1])).clamp(0, 255) as u32;
        need("depth under entrance", 2, depth);
    }
    let open = |y: i32| {
        state
            .world
            .block_at(entrance[0], y, entrance[2])
            .is_some_and(|id| state.registry.collision_boxes[id as usize].is_empty())
    };
    need(
        "open entrance",
        1,
        u32::from(open(entrance[1]) && open(entrance[1] + 1)),
    );
    if !missing.is_empty() {
        return Err(CertError { missing });
    }
    let id = BuildingId((settlement.0 << 32) | sequence);
    let record = state
        .settlements
        .get_mut(settlement)
        .expect("validated settlement");
    record.building_sequence = sequence;
    record.revision = record.revision.saturating_add(1);
    record.buildings.insert(
        id,
        Building {
            id,
            settlement,
            kind,
            level: 1,
            bounds,
            work_points: vec![entrance],
            revision: 1,
            natural_zone: true,
        },
    );
    state.settlements.label_buildings.insert(id);
    wake_residents(state, settlement);
    Ok(id)
}

fn wake_residents(state: &mut TickState, settlement: SettlementId) {
    for slot in state.entities.slots() {
        if state
            .entities
            .row(slot)
            .villager
            .as_ref()
            .is_some_and(|v| v.settlement == Some(settlement))
        {
            let id = state.entities.body(slot).id;
            state.villager_pois.search_at.remove(&id);
            state.villager_pois.dirty_claim(id);
        }
    }
}
/// Vanilla villagers take any unclaimed workstation in range, so a station
/// moved inside its certified building keeps that building's slot: the
/// certificate fixes the slot count, not the cell. A loaded point that no
/// longer holds its station moves to an unlisted station of the same kind in
/// the bounds, read from the allocator's POI index (never a volume scan).
pub(crate) fn follow_moved_stations(
    state: &mut TickState,
    settlement: SettlementId,
    pois: &rustc_hash::FxHashMap<ChunkPos, super::allocator::ChunkPois>,
) {
    let Some(record) = state.settlements.get(settlement) else {
        return;
    };
    let station = |[x, y, z]: [i32; 3], kind| {
        state
            .world
            .block_at(x, y, z)
            .map(|id| workstation_matches(&state.registry, kind, id))
    };
    let mut moved = Vec::new();
    for b in record.buildings.values() {
        if b.natural_zone
            || b.kind.profession().is_none()
            || !b
                .work_points
                .iter()
                .any(|&point| station(point, b.kind) == Some(false))
        {
            continue;
        }
        let (min, max) = (b.bounds.min, b.bounds.max);
        let mut free = (min[0].div_euclid(16)..=max[0].div_euclid(16))
            .flat_map(|x| {
                (min[2].div_euclid(16)..=max[2].div_euclid(16)).map(move |z| ChunkPos { x, z })
            })
            .filter_map(|chunk| pois.get(&chunk))
            .flat_map(|chunk| &chunk.pois)
            .map(|poi| [poi.pos.x, poi.pos.y, poi.pos.z])
            .filter(|&point| {
                inside(b.bounds, point)
                    && !b.work_points.contains(&point)
                    && station(point, b.kind) == Some(true)
            });
        let mut points = b.work_points.clone();
        for point in &mut points {
            if station(*point, b.kind) == Some(false)
                && let Some(next) = free.next()
            {
                *point = next;
            }
        }
        if points != b.work_points {
            points.sort_unstable();
            moved.push((b.id, points));
        }
    }
    if moved.is_empty() {
        return;
    }
    state
        .settlements
        .label_buildings
        .extend(moved.iter().map(|(id, _)| *id));
    let record = state.settlements.get_mut(settlement).expect("read above");
    record.revision = record.revision.saturating_add(1);
    for (id, points) in moved {
        let building = record.buildings.get_mut(&id).expect("read above");
        building.work_points = points;
        building.revision = building.revision.saturating_add(1);
    }
}
/// Certification is the job authority; the allocator separately validates the live workstation.
pub(crate) fn job_profession(
    registry: &Registry,
    settlement: Option<SettlementId>,
    pos: BlockPos,
) -> Option<Profession> {
    let record = registry.get(settlement?)?;
    record.buildings.values().find_map(|b| {
        b.work_points
            .iter()
            .take(job_slots(b.kind, b.level))
            .any(|p| *p == [pos.x, pos.y, pos.z])
            .then(|| b.kind.profession())
            .flatten()
    })
}
pub(crate) fn building_for_job<'a>(
    state: &'a TickState,
    v: &VillagerState,
) -> Option<&'a Building> {
    if v.job_site_dimension != state.dimension.name() {
        return None;
    }
    let job = v.job_site?;
    state
        .settlements
        .get(v.settlement?)?
        .buildings
        .values()
        .find(|b| {
            b.kind.profession().is_some()
                && b.work_points
                    .iter()
                    .take(job_slots(b.kind, b.level))
                    .any(|p| *p == [job.x, job.y, job.z])
        })
}
pub(crate) fn storage_points(state: &TickState, settlement: SettlementId) -> Vec<[i32; 3]> {
    let Some(record) = state.settlements.get(settlement) else {
        return Vec::new();
    };
    let mut points: Vec<_> = record
        .bootstrap_storage
        .into_iter()
        .chain(
            record
                .buildings
                .values()
                .filter(|b| b.kind == BuildingKind::Storage)
                .flat_map(|b| b.work_points.iter().copied()),
        )
        .collect();
    points.sort_unstable();
    points.dedup();
    points
}
pub(super) fn validate_record_buildings(record: &SettlementRecord) -> Result<(), &'static str> {
    if record.building_sequence > u64::from(u32::MAX) || record.buildings.len() > 1024 {
        return Err("building capacity exceeded");
    }
    for (id, b) in &record.buildings {
        if b.id != *id
            || b.settlement != record.id
            || id.0 >> 32 != record.id.0
            || id.0 & u64::from(u32::MAX) == 0
            || id.0 & u64::from(u32::MAX) > record.building_sequence
            || !(1..=3).contains(&b.level)
            || (b.natural_zone
                && (b.level != 1
                    || !matches!(b.kind, BuildingKind::Mine | BuildingKind::LumberCamp)))
            || b.revision == 0
            || dimensions(b.bounds).is_none()
            || !within(record, b.bounds)
        {
            return Err("invalid certified building");
        }
        let cap = if b.kind == BuildingKind::Storage {
            64
        } else {
            job_slots(b.kind, b.level)
        };
        if b.work_points.len() > cap
            || b.work_points.windows(2).any(|p| p[0] >= p[1])
            || b.work_points.iter().any(|p| !inside(b.bounds, *p))
            || (b.kind.profession().is_some() && b.work_points.len() != cap)
            || (b.kind == BuildingKind::Storage && b.work_points.len() < usize::from(b.level))
            || (matches!(b.kind, BuildingKind::Workshop(_)) && b.kind.profession().is_none())
        {
            return Err("invalid certified building work points");
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "buildings_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "building_zone_tests.rs"]
mod zone_tests;
