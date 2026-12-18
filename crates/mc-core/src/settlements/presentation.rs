//! Read-only native POI presentation. Labels never enter the entity store/WAL.
use super::allocator::{self, Poi, PoiKind};
use super::buildings::{self, Building, BuildingId, BuildingKind};
use super::{SettlementId, SettlementRecord};
use crate::boundary::{BlockPos, ChunkPos};
use crate::dimensions::{Dimension, RosterPlayer};
use crate::tick::{Connections, TickState};
use mc_domain::EntityId;
use mc_script::ScriptWorldBounds;
use mc_villager::VillagerProfession as Profession;
use rustc_hash::FxHashMap;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq)]
pub struct SettlementLabel {
    /// The POI/entrance that owns this label; unique within one dimension.
    pub anchor: [i32; 3],
    pub position: [f64; 3],
    pub text: String,
}

type Anchor = [i32; 3];

// Each native phase takes PoiCache. Its temporary default must stay allocation-free.
#[derive(Default)]
pub(crate) struct Cache(Option<Box<Projection>>);

#[derive(Default)]
struct Projection {
    residents: Residents,
    survey: Survey,
    board: Board,
    connections: [Option<u64>; 3],
    roster: Option<Arc<[RosterPlayer]>>,
}

/// Fixed algorithm/list, independent of process hash seeds and entity wire IDs.
pub(crate) fn villager_name(uuid: uuid::Uuid) -> &'static str {
    const NAMES: [&str; 24] = [
        "Иван",
        "Анна",
        "Пётр",
        "Мария",
        "Алексей",
        "Ольга",
        "Михаил",
        "Елена",
        "Николай",
        "Наталья",
        "Сергей",
        "Татьяна",
        "Дмитрий",
        "Ирина",
        "Андрей",
        "Дарья",
        "Василий",
        "Софья",
        "Павел",
        "Вера",
        "Фёдор",
        "Надежда",
        "Борис",
        "Любовь",
    ];
    let hash = uuid.as_bytes().iter().fold(0_u64, |hash, byte| {
        hash.wrapping_mul(31).wrapping_add(u64::from(*byte))
    });
    NAMES[(hash % NAMES.len() as u64) as usize]
}

pub(crate) fn profession_name(profession: Profession) -> &'static str {
    match profession {
        Profession::None => "безработный",
        Profession::Armorer => "бронник",
        Profession::Butcher => "мясник",
        Profession::Cartographer => "картограф",
        Profession::Cleric => "священник",
        Profession::Farmer => "фермер",
        Profession::Fisherman => "рыбак",
        Profession::Fletcher => "лучник",
        Profession::Leatherworker => "кожевник",
        Profession::Librarian => "библиотекарь",
        Profession::Mason => "каменщик",
        Profession::Nitwit => "простак",
        Profession::Shepherd => "пастух",
        Profession::Toolsmith => "инструментальщик",
        Profession::Weaponsmith => "оружейник",
        Profession::Miner => "шахтёр",
        Profession::Lumberjack => "лесоруб",
        Profession::Builder => "строитель",
        Profession::Soldier => "солдат",
    }
}

pub(super) fn connected_name(connections: &Connections, uuid: uuid::Uuid) -> Option<&str> {
    connections.all_connections().find_map(|connection| {
        if connections.uuid_of(connection) != Some(uuid) {
            return None;
        }
        connections.name_of(connections.entity_of(connection)?)
    })
}

pub(super) fn roster_name(roster: &[RosterPlayer], uuid: uuid::Uuid) -> Option<&str> {
    roster
        .iter()
        .find(|p| p.uuid == uuid)
        .map(|p| p.name.as_str())
}

fn owner_display<'a>(state: &'a TickState, record: &'a SettlementRecord) -> &'a str {
    let Some(owner) = record.owner.as_deref() else {
        return "нет (автономное)";
    };
    let Ok(uuid) = uuid::Uuid::parse_str(owner) else {
        return owner;
    };
    std::iter::once(state)
        .chain(state.other_dimensions.values().map(|world| &**world))
        .find_map(|world| connected_name(&world.connections, uuid))
        .or_else(|| roster_name(&state.dimension_globals.roster, uuid))
        .or(record.owner_name.as_deref())
        .unwrap_or(owner)
}

// The local, living contribution, not an allocator claim or a second roster.
// A reserved job shows its worker immediately; employment starts on profession take-up.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Resident {
    membership: Option<(SettlementId, bool)>,
    home: Option<BlockPos>,
    job: Option<(BlockPos, uuid::Uuid)>,
}

impl Resident {
    fn read(state: &TickState, id: EntityId) -> Self {
        let Some(slot) = state.entities.slot_of(id) else {
            return Self::default();
        };
        let row = state.entities.row(slot);
        let Some(v) = &row.villager else {
            return Self::default();
        };
        let dimension = state.dimension.name();
        let job = v.job_site.filter(|_| v.job_site_dimension == dimension);
        let works =
            job.is_some() && !matches!(v.data.profession, Profession::None | Profession::Nitwit);
        Self {
            membership: v.settlement.map(|town| (town, works)),
            home: v.home.filter(|_| v.home_dimension == dimension),
            job: job.map(|pos| (pos, row.uuid)),
        }
    }
}

#[derive(Default, Clone, Copy)]
struct Counts {
    living: usize,
    working: usize,
}

impl Counts {
    fn change(&mut self, employed: bool, add: bool) {
        if add {
            self.living += 1;
            self.working += usize::from(employed);
        } else {
            self.living -= 1;
            self.working -= usize::from(employed);
        }
    }

    fn describe(self, state: &TickState, record: &SettlementRecord) -> String {
        format!(
            "«{}» · глава: {} · жителей {} · работают {} · безработных {}",
            record.name,
            owner_display(state, record),
            self.living,
            self.working,
            self.living - self.working,
        )
    }
}

#[derive(Default)]
struct Residents {
    #[cfg(test)]
    row_reads: usize,
    rows: FxHashMap<EntityId, Resident>,
    homes: FxHashMap<BlockPos, usize>,
    jobs: FxHashMap<BlockPos, BTreeMap<EntityId, &'static str>>,
    towns: BTreeMap<SettlementId, Counts>,
}

impl Residents {
    fn counts(&self, town: SettlementId) -> Counts {
        self.towns.get(&town).copied().unwrap_or_default()
    }

    fn update(&mut self, state: &TickState, board: &mut Board, id: EntityId) {
        let old = self.rows.get(&id).copied().unwrap_or_default();
        let new = Resident::read(state, id);
        #[cfg(test)]
        {
            self.row_reads += 1;
        }
        if old == new {
            return;
        }
        if new == Resident::default() {
            self.rows.remove(&id);
        } else {
            self.rows.insert(id, new);
        }
        if old.membership != new.membership {
            for (member, add) in [(old.membership, false), (new.membership, true)] {
                if let Some((town, works)) = member {
                    let counts = self.towns.entry(town).or_default();
                    counts.change(works, add);
                    if counts.living == 0 {
                        self.towns.remove(&town);
                    }
                    if board.bells.contains_key(&town) {
                        board.changed_towns.insert(town);
                    }
                }
            }
        }
        if old.home != new.home {
            if let Some(pos) = old.home {
                let count = self.homes.get_mut(&pos).expect("indexed resident home");
                *count -= 1;
                if *count == 0 {
                    self.homes.remove(&pos);
                }
                board.move_home(pos, false);
            }
            if let Some(pos) = new.home {
                *self.homes.entry(pos).or_default() += 1;
                board.move_home(pos, true);
            }
        }
        if old.job != new.job {
            if let Some((pos, _)) = old.job {
                let workers = self.jobs.get_mut(&pos).expect("indexed resident job");
                workers.remove(&id);
                if workers.is_empty() {
                    self.jobs.remove(&pos);
                }
                board
                    .dirty
                    .extend(board.jobs.get(&pos).into_iter().flatten().copied());
            }
            if let Some((pos, uuid)) = new.job {
                self.jobs
                    .entry(pos)
                    .or_default()
                    .insert(id, villager_name(uuid));
                board
                    .dirty
                    .extend(board.jobs.get(&pos).into_iter().flatten().copied());
            }
        }
    }
}

/// A command may run before allocation or publication. Apply pending row deltas
/// to a local copy; only the first cold query needs the resident index itself.
pub(crate) fn summary(state: &TickState, record: &SettlementRecord) -> String {
    let cached = state
        .villager_pois
        .presentation
        .0
        .as_ref()
        .map(|p| &p.residents);
    let mut counts = cached.map_or_else(Counts::default, |r| r.counts(record.id));
    let mut change = |resident: Resident, add| {
        if let Some((town, works)) = resident.membership
            && town == record.id
        {
            counts.change(works, add);
        }
    };
    if let Some(residents) = cached {
        for id in state.entities.pending_label_writes() {
            if let Some(old) = residents.rows.get(&id) {
                change(*old, false);
            }
            change(Resident::read(state, id), true);
        }
    } else {
        for &id in state.entities.villager_chunks().values().flatten() {
            change(Resident::read(state, id), true);
        }
    }
    counts.describe(state, record)
}

fn coordinates(pos: BlockPos) -> [i32; 3] {
    [pos.x, pos.y, pos.z]
}

/// Search once per certificate from its first live point. Never borrow a
/// neighbouring building's entrance, even when the two doors share a chunk.
fn entrance(
    state: &TickState,
    doors: &mut crate::world::SectionMatchCache,
    poi: BlockPos,
    bounds: ScriptWorldBounds,
) -> [i32; 3] {
    // A 17x5x17 box scan costs 1445 block reads per POI; section palettes
    // prove the common door-less neighbourhood (pens, farms) without them.
    // Overlay and missing columns fail open to the exact scan below.
    let box_min = (
        poi.x.saturating_sub(8).max(bounds.min[0]),
        poi.y.saturating_sub(2).max(bounds.min[1]),
        poi.z.saturating_sub(8).max(bounds.min[2]),
    );
    let box_max = (
        poi.x.saturating_add(8).min(bounds.max[0]),
        poi.y.saturating_add(2).min(bounds.max[1]),
        poi.z.saturating_add(8).min(bounds.max[2]),
    );
    if !state
        .world
        .may_hold_matching_state_cached(box_min, box_max, doors, |id| {
            state
                .registry
                .blocks
                .by_id(id)
                .is_some_and(|block| block.block.id.path().ends_with("_door"))
        })
    {
        return coordinates(poi);
    }
    let mut nearest = None;
    for x in box_min.0..=box_max.0 {
        for z in box_min.2..=box_max.2 {
            for y in box_min.1..=box_max.1 {
                let Some(id) = state.world.block_at(x, y, z) else {
                    continue;
                };
                let Some(block) = state.registry.blocks.by_id(mc_world::BlockStateId(id)) else {
                    continue;
                };
                if !block.block.id.path().ends_with("_door")
                    || !block
                        .properties
                        .iter()
                        .any(|(key, value)| key == "half" && value == "lower")
                {
                    continue;
                }
                let distance = (i64::from(x) - i64::from(poi.x)).pow(2)
                    + (i64::from(y) - i64::from(poi.y)).pow(2)
                    + (i64::from(z) - i64::from(poi.z)).pow(2);
                let candidate = (distance, [x, y, z]);
                if nearest.is_none_or(|old| candidate < old) {
                    nearest = Some(candidate);
                }
            }
        }
    }
    nearest.map_or(coordinates(poi), |(_, at)| at)
}

fn label_position(state: &TickState, anchor: [i32; 3], source: [i32; 3]) -> [f64; 3] {
    let mut position = [
        f64::from(anchor[0]) + 0.5,
        f64::from(anchor[1]) + 2.6,
        f64::from(anchor[2]) + 0.5,
    ];
    let Some(id) = state.world.block_at(anchor[0], anchor[1], anchor[2]) else {
        return position;
    };
    let Some(block) = state.registry.blocks.by_id(mc_world::BlockStateId(id)) else {
        return position;
    };
    if !block.block.id.path().ends_with("_door") {
        return position;
    }
    let axis = match block
        .properties
        .iter()
        .find(|(key, _)| key == "facing")
        .map(|(_, value)| value.as_str())
    {
        Some("east" | "west") => 0,
        Some("north" | "south") => 2,
        _ => return position,
    };
    // Outside the house, beyond a one-block eave rather than inside its lintel.
    position[axis] += if source[axis] >= anchor[axis] {
        -1.75
    } else {
        1.75
    };
    position
}

/// A certificate's live display points. Storage is not a profession; in
/// particular a barrel in a farm is not an extra Fisherman workplace.
#[derive(PartialEq)]
struct Place {
    kind: BuildingKind,
    source: Anchor,
    anchor: Anchor,
    position: [f64; 3],
    points: Vec<BlockPos>,
}

impl Place {
    fn read(
        state: &TickState,
        b: &Building,
        doors: &mut crate::world::SectionMatchCache,
    ) -> Option<Self> {
        let points: Vec<_> = match b.kind {
            BuildingKind::House => allocator::beds_in(&state.villager_pois, b.bounds)
                .map(|poi| poi.pos)
                .filter(|&pos| {
                    allocator::bed_pair(&state.world, &state.registry, pos).is_some()
                        && allocator::roofed(&state.world, &state.registry, pos)
                })
                .collect(),
            BuildingKind::Storage => b
                .work_points
                .iter()
                .copied()
                .filter(|&at| buildings::is_chest_block(state, at))
                .map(|[x, y, z]| BlockPos { x, y, z })
                .collect(),
            kind if kind.profession().is_some() => b
                .work_points
                .iter()
                .take(buildings::job_slots(kind, b.level))
                .map(|&[x, y, z]| BlockPos { x, y, z })
                .filter(|&pos| {
                    b.live_station(state, pos)
                        && !(b.natural_zone && live_bell(state, coordinates(pos)))
                })
                .collect(),
            _ => return None,
        };
        let first = points.iter().copied().min_by_key(|&p| coordinates(p))?;
        let anchor = entrance(state, doors, first, b.bounds);
        let source = coordinates(first);
        Some(Self {
            kind: b.kind,
            source,
            anchor,
            position: label_position(state, anchor, source),
            points,
        })
    }
}

/// Doors are clipped to the certificate. Only a bed's other half can be
/// outside it; watch one extra block on each horizontal side for houses.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Coverage {
    house: bool,
    min: ChunkPos,
    max: ChunkPos,
}

impl Coverage {
    fn of(b: &Building) -> Self {
        let pad = i32::from(b.kind == BuildingKind::House);
        let corner = |[x, _, z]: Anchor, delta| ChunkPos {
            x: x.saturating_add(delta).div_euclid(16),
            z: z.saturating_add(delta).div_euclid(16),
        };
        Self {
            house: b.kind == BuildingKind::House,
            min: corner(b.bounds.min, -pad),
            max: corner(b.bounds.max, pad),
        }
    }

    fn columns(self) -> impl Iterator<Item = ChunkPos> {
        (self.min.x..=self.max.x)
            .flat_map(move |x| (self.min.z..=self.max.z).map(move |z| ChunkPos { x, z }))
    }
}

#[derive(Default)]
struct Column {
    revision: Option<u64>,
    buildings: BTreeSet<BuildingId>,
    bells: Vec<Anchor>,
}

#[derive(Default)]
struct Survey {
    #[cfg(test)]
    site_reads: usize,
    #[cfg(test)]
    bell_reads: usize,
    world_revision: (u64, u64),
    columns: FxHashMap<ChunkPos, Column>,
    sites: BTreeMap<BuildingId, (Coverage, Option<Place>)>,
    dirty: BTreeSet<BuildingId>,
    // Final POI admission by anchor: a clear and rescan can share a tick.
    pending_bells: BTreeMap<Anchor, bool>,
    bells: BTreeMap<Anchor, Option<SettlementId>>,
}

impl Survey {
    // A bounded scan can finish ticks after its chunk revision was consumed.
    // Emptying a queue entry, admitting it and unloading it are distinct events.
    fn replace_pois(&mut self, pos: ChunkPos, pois: &[Poi]) {
        let bells: Vec<_> = pois
            .iter()
            .filter(|p| p.kind == PoiKind::Bell)
            .map(|p| coordinates(p.pos))
            .collect();
        if bells.is_empty() && !self.columns.contains_key(&pos) {
            return;
        }
        let column = self.columns.entry(pos).or_default();
        // Only houses read the raw POI list. Workplaces and storage follow
        // certificate and world events, not the allocator's scan cadence.
        self.dirty.extend(
            column
                .buildings
                .iter()
                .copied()
                .filter(|id| self.sites[id].0.house),
        );
        if column.bells != bells {
            self.pending_bells
                .extend(column.bells.iter().map(|&anchor| (anchor, false)));
            self.pending_bells
                .extend(bells.iter().map(|&anchor| (anchor, true)));
            column.bells = bells;
        }
        if column.bells.is_empty() && column.buildings.is_empty() {
            self.columns.remove(&pos);
        }
    }

    fn column_changed(&mut self, pos: ChunkPos, revision: Option<u64>) {
        let Some(column) = self.columns.get_mut(&pos) else {
            return;
        };
        if revision.is_some() && column.revision == revision {
            return;
        }
        column.revision = revision;
        self.dirty.extend(column.buildings.iter().copied());
        self.pending_bells
            .extend(column.bells.iter().map(|&anchor| (anchor, true)));
    }

    fn subscribe(&mut self, state: &TickState, id: BuildingId, next: Option<Coverage>) {
        let old = self.sites.get(&id).map(|(coverage, _)| *coverage);
        if old == next {
            return;
        }
        if let Some(coverage) = old {
            for pos in coverage.columns() {
                let column = self.columns.get_mut(&pos).expect("subscribed column");
                column.buildings.remove(&id);
                if column.bells.is_empty() && column.buildings.is_empty() {
                    self.columns.remove(&pos);
                }
            }
        }
        if let Some(coverage) = next {
            for pos in coverage.columns() {
                let column = self.columns.entry(pos).or_default();
                column.revision = Some(state.world.chunk_revision(pos.x, pos.z));
                column.buildings.insert(id);
            }
        }
    }

    fn refresh(&mut self, state: &TickState, records_changed: bool) -> bool {
        let mut changed = false;
        if !self.dirty.is_empty() {
            let mut doors = crate::world::SectionMatchCache::default();
            doors.reset(&state.world);
            while let Some(id) = self.dirty.pop_first() {
                let building = state
                    .settlements
                    .get(SettlementId(id.0 >> 32))
                    .and_then(|r| r.buildings.get(&id))
                    .filter(|b| {
                        matches!(b.kind, BuildingKind::House | BuildingKind::Storage)
                            || b.kind.profession().is_some()
                    });
                self.subscribe(state, id, building.map(Coverage::of));
                if let Some(b) = building {
                    let place = Place::read(state, b, &mut doors);
                    #[cfg(test)]
                    {
                        self.site_reads += 1;
                    }
                    let old = self
                        .sites
                        .get(&id)
                        .and_then(|(_, previous)| previous.as_ref());
                    changed |= old != place.as_ref();
                    self.sites.insert(id, (Coverage::of(b), place));
                } else {
                    changed |= self.sites.remove(&id).is_some_and(|(_, old)| old.is_some());
                }
            }
        }
        // Ownership can change without any block edit. Conversely, an edit
        // near one bell says nothing about other columns or town boundaries.
        if records_changed {
            for (&anchor, owner) in &mut self.bells {
                let next = bell_owner(state, anchor);
                changed |= *owner != next;
                *owner = next;
            }
        }
        for (anchor, admitted) in std::mem::take(&mut self.pending_bells) {
            #[cfg(test)]
            {
                self.bell_reads += usize::from(admitted);
            }
            if !admitted || !live_bell(state, anchor) {
                changed |= self.bells.remove(&anchor).is_some();
            } else if let std::collections::btree_map::Entry::Vacant(entry) =
                self.bells.entry(anchor)
            {
                entry.insert(bell_owner(state, anchor));
                changed = true;
            }
        }
        changed
    }
}

fn live_bell(state: &TickState, [x, y, z]: Anchor) -> bool {
    state
        .world
        .block_at(x, y, z)
        .and_then(|id| allocator::poi_kind(&state.registry, id))
        == Some(PoiKind::Bell)
}

fn bell_owner(state: &TickState, anchor: Anchor) -> Option<SettlementId> {
    state
        .settlements
        .records()
        .filter_map(|record| {
            let distance = anchor
                .iter()
                .zip(record.anchor)
                .map(|(&at, centre)| (i128::from(at) - i128::from(centre)).pow(2))
                .sum::<i128>();
            (distance <= i128::from(record.radius).pow(2)).then_some((distance, record.id))
        })
        .min()
        .map(|(_, id)| id)
}

#[derive(Default)]
struct Group {
    // Prefer the home when a generated piece is also its own workshop.
    source: Option<(bool, Anchor)>,
    position: [f64; 3],
    homes: usize,
    occupants: usize,
    storage: usize,
    jobs: Vec<(Profession, BlockPos)>,
    bell: bool,
    town: Option<SettlementId>,
}

impl Group {
    fn text(&self, people: &Residents, summary: Option<&str>) -> String {
        let mut text = String::new();
        if self.homes != 0 {
            let _ = writeln!(text, "Дом · жильцов {}/{}", self.occupants, self.homes);
        }
        if self.storage != 0 {
            let _ = writeln!(text, "Склад · хранилищ {}", self.storage);
        }
        for jobs in self.jobs.chunk_by(|a, b| a.0 == b.0) {
            let profession = jobs[0].0;
            let title = match profession {
                Profession::Farmer => "Ферма",
                Profession::Miner => "Шахта",
                Profession::Lumberjack => "Лесопилка",
                _ => "Мастерская",
            };
            let mut names: Vec<_> = jobs
                .iter()
                .filter_map(|(_, pos)| people.jobs.get(pos))
                .flat_map(|workers| workers.values().copied())
                .collect();
            names.sort_unstable();
            let _ = write!(
                text,
                "{title} · {} {}/{}: ",
                profession_name(profession),
                names.len(),
                jobs.len()
            );
            if names.is_empty() {
                text.push_str("нет");
            } else {
                for (index, name) in names.into_iter().enumerate() {
                    if index != 0 {
                        text.push_str(", ");
                    }
                    text.push_str(name);
                }
            }
            text.push('\n');
        }
        if self.bell {
            text.push_str(summary.unwrap_or("Деревня (без хозяина) · /settlement create <name>"));
        } else {
            text.pop();
        }
        text
    }
}

/// The edge binary-searches unique anchors. Reindex only on actual geometry
/// or bell ownership changes; ordinary resident deltas touch their anchors only.
#[derive(Default)]
struct Board {
    groups: BTreeMap<Anchor, Group>,
    homes: FxHashMap<BlockPos, Vec<Anchor>>,
    jobs: FxHashMap<BlockPos, Vec<Anchor>>,
    bells: BTreeMap<SettlementId, Vec<Anchor>>,
    changed_towns: BTreeSet<SettlementId>,
    dirty: BTreeSet<Anchor>,
    current: Arc<Vec<SettlementLabel>>,
}

impl Board {
    fn move_home(&mut self, pos: BlockPos, add: bool) {
        for &anchor in self.homes.get(&pos).into_iter().flatten() {
            let group = self.groups.get_mut(&anchor).expect("indexed home");
            if add {
                group.occupants += 1;
            } else {
                group.occupants -= 1;
            }
            self.dirty.insert(anchor);
        }
    }

    fn arrange(&mut self, state: &TickState, survey: &Survey, people: &Residents) {
        self.groups.clear();
        self.homes.clear();
        self.jobs.clear();
        self.bells.clear();
        self.dirty.clear();
        self.changed_towns.clear();
        for place in survey
            .sites
            .values()
            .filter_map(|(_, place)| place.as_ref())
        {
            let anchor = place.anchor;
            let group = self.groups.entry(anchor).or_default();
            let source = (place.kind != BuildingKind::House, place.source);
            if group.source.is_none_or(|old| source < old) {
                group.source = Some(source);
                group.position = place.position;
            }
            if place.kind == BuildingKind::House {
                for &point in &place.points {
                    self.homes.entry(point).or_default().push(anchor);
                    group.homes += 1;
                    group.occupants += people.homes.get(&point).copied().unwrap_or(0);
                }
            } else if place.kind == BuildingKind::Storage {
                group.storage += place.points.len();
            } else if let Some(profession) = place.kind.profession() {
                for &point in &place.points {
                    self.jobs.entry(point).or_default().push(anchor);
                    group.jobs.push((profession, point));
                }
            }
        }
        for (&anchor, &town) in &survey.bells {
            let group = self.groups.entry(anchor).or_default();
            group.bell = true;
            group.town = town;
            group.position = label_position(state, anchor, anchor);
            if let Some(id) = town {
                self.bells.entry(id).or_default().push(anchor);
            }
        }
        for group in self.groups.values_mut() {
            group
                .jobs
                .sort_unstable_by_key(|(profession, _)| *profession as u8);
        }
    }

    fn publish(&mut self, state: &TickState, people: &Residents, layout: bool) {
        let mut summaries = BTreeMap::new();
        let mut render = |anchor, group: &Group| {
            let summary = if let Some(town) = group.town {
                let text = summaries.entry(town).or_insert_with(|| {
                    let record = state.settlements.get(town).expect("resolved bell owner");
                    people.counts(town).describe(state, record)
                });
                Some(text.as_str())
            } else {
                None
            };
            SettlementLabel {
                anchor,
                position: group.position,
                text: group.text(people, summary),
            }
        };
        if layout {
            let labels: Vec<_> = self.groups.iter().map(|(&a, g)| render(a, g)).collect();
            if *self.current != labels {
                self.current = Arc::new(labels);
            }
            return;
        }
        while let Some(town) = self.changed_towns.pop_first() {
            self.dirty
                .extend(self.bells.get(&town).into_iter().flatten().copied());
        }
        while let Some(anchor) = self.dirty.pop_first() {
            let index = self
                .current
                .binary_search_by_key(&anchor, |label| label.anchor)
                .expect("published anchor");
            let next = render(anchor, &self.groups[&anchor]);
            if next != self.current[index] {
                Arc::make_mut(&mut self.current)[index] = next;
            }
        }
    }
}

impl Cache {
    pub(crate) fn replace_pois(&mut self, pos: ChunkPos, pois: &[Poi]) {
        if let Some(view) = &mut self.0 {
            view.survey.replace_pois(pos, pois);
        }
    }

    // Bound the batch even when publication is skipped between allocator
    // passes. The allocator still owns the brain and POI drains.
    pub(super) fn observe(&mut self, state: &mut TickState) {
        let Some(view) = &mut self.0 else { return };
        for id in state.entities.pending_label_writes() {
            view.residents.update(state, &mut view.board, id);
        }
        state.entities.reset_label_writes();
        let world_revision = (state.world.revision_now(), state.world.active_revision());
        if view.survey.world_revision == world_revision {
            return;
        }
        view.survey.world_revision = world_revision;
        for &pos in state.world.pending_poi_revisions() {
            if view.survey.columns.contains_key(&pos) {
                view.survey
                    .column_changed(pos, Some(state.world.chunk_revision(pos.x, pos.z)));
            }
        }
    }
}

impl Projection {
    fn bootstrap(state: &mut TickState) -> Self {
        let mut view = Self::default();
        for &id in state.entities.villager_chunks().values().flatten() {
            view.residents.update(state, &mut view.board, id);
        }
        state.entities.reset_label_writes();
        view.survey.world_revision = (state.world.revision_now(), state.world.active_revision());
        for (&pos, chunk) in &state.villager_pois.chunks {
            if !chunk.pois.is_empty() {
                view.survey.replace_pois(pos, &chunk.pois);
            }
        }
        for record in state.settlements.records() {
            view.survey.dirty.extend(record.buildings.keys().copied());
        }
        view
    }

    fn names_changed(&mut self, state: &TickState) -> bool {
        let mut connections = [None; Dimension::ALL.len()];
        for world in std::iter::once(state).chain(state.other_dimensions.values().map(|w| &**w)) {
            connections[world.dimension as usize] = Some(world.connections.membership_generation());
        }
        let roster = &state.dimension_globals.roster;
        if self.connections == connections
            && self
                .roster
                .as_ref()
                .is_some_and(|old| Arc::ptr_eq(old, roster))
        {
            return false;
        }
        self.connections = connections;
        self.roster = Some(Arc::clone(roster));
        true
    }

    fn refresh(&mut self, state: &mut TickState) {
        self.survey
            .dirty
            .append(&mut state.settlements.label_buildings);
        let records_changed = std::mem::take(&mut state.settlements.bell_records_changed);
        // The normal publication follows fold_overlay. A direct read between
        // writes must also see the overlay, even if the final edit undoes it.
        for &pos in state.world.pending_block_chunks() {
            self.survey.column_changed(pos, None);
        }
        let layout = self.survey.refresh(state, records_changed);
        let names_changed = self.names_changed(state);
        if layout {
            self.board.arrange(state, &self.survey, &self.residents);
        } else if records_changed || names_changed {
            self.board
                .changed_towns
                .extend(self.board.bells.keys().copied());
        }
        self.board.publish(state, &self.residents, layout);
        for &pos in state.world.pending_block_chunks() {
            self.survey.column_changed(pos, None);
        }
    }
}

pub(crate) fn snapshot(state: &mut TickState) -> Arc<Vec<SettlementLabel>> {
    let mut cache = std::mem::take(&mut state.villager_pois.presentation);
    cache.observe(state);
    let view = cache
        .0
        .get_or_insert_with(|| Box::new(Projection::bootstrap(state)));
    view.refresh(state);
    let labels = Arc::clone(&view.board.current);
    state.villager_pois.presentation = cache;
    labels
}

#[cfg(test)]
#[path = "presentation_tests.rs"]
mod tests;
