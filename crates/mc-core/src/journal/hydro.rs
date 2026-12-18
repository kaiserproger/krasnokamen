//! One snapshot per dimension at the native fence. Large maps live in bounded
//! global records, not in the 16 MiB manifest. Only changed keys ride the WAL.
use super::{BlockPos, CoreError, JournalEntry};
use crate::dimensions::Dimension;
use crate::fluids::Fluid;
use crate::fluids::hydro::{
    Atmosphere, BUCKET, Catchment, Column, Hydrology, LAYER, Remainder, Table, kelp,
};
use mc_world::native::NativeDomainRecord;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::hash::Hash;

type Globals = BTreeMap<String, NativeDomainRecord>;
const PAGE_ROWS: usize = 16_384;

#[derive(Debug, Default, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub struct Header {
    atmosphere: Atmosphere,
    pages: u64,
    crc32: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Delta {
    pub(crate) tick: u64,
    atmosphere: Atmosphere,
    rows: Vec<Row>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
enum Row {
    Cell(BlockPos, Option<Remainder>),
    Soil(BlockPos, Option<u16>),
    // A registration allocates permanent ordinals. A null post-image must
    // never be able to erase their ownership before the next batch.
    Catchment([i32; 2], Catchment),
    Column([i32; 2], Option<Column>),
    Held(BlockPos, Option<u64>),
    Vapour(u64, Option<u64>),
}

fn invalid(detail: impl std::fmt::Display) -> CoreError {
    CoreError::Storage(format!("hydro: {detail}"))
}

impl Header {
    pub(crate) fn validate(&self, tick: u64) -> Result<(), CoreError> {
        validate_atmosphere(self.atmosphere, tick)?;
        if self.pages == 0
            && (self.crc32 != 0 || self.atmosphere.owed_q != 0 || self.atmosphere.cursor != 0)
        {
            return Err(invalid("missing pages for a non-empty rain balance"));
        }
        Ok(())
    }

    pub(crate) fn load(
        self,
        dimension: Dimension,
        tick: u64,
        globals: &Globals,
    ) -> Result<Hydrology, CoreError> {
        let mut hydro = Hydrology {
            atmosphere: self.atmosphere,
            ..Default::default()
        };
        let mut digest = crc32fast::Hasher::new();
        for index in 0..self.pages {
            let name = page_key(dimension, index);
            let page = globals
                .get(&name)
                .ok_or_else(|| invalid(format!("missing {name}")))?;
            digest.update(&page.payload);
            let rows: Vec<Row> = serde_json::from_slice(&page.payload)
                .map_err(|e| invalid(format!("{name}: {e}")))?;
            if rows.is_empty()
                || rows.len() > PAGE_ROWS
                || (index + 1 < self.pages && rows.len() != PAGE_ROWS)
            {
                return Err(invalid(format!("{name}: invalid page size {}", rows.len())));
            }
            for row in rows {
                if !row.install(&mut hydro) {
                    return Err(invalid(format!(
                        "{name}: duplicate key or tombstone {row:?}"
                    )));
                }
            }
        }
        if digest.finalize() != self.crc32 {
            return Err(invalid(format!(
                "{dimension:?}: checkpoint page checksum mismatch"
            )));
        }
        hydro.validate(dimension, tick)?;
        Ok(hydro)
    }
}

fn page_key(dimension: Dimension, index: u64) -> String {
    format!("hydro/{}/{index}", dimension.name())
}

fn validate_atmosphere(a: Atmosphere, tick: u64) -> Result<(), CoreError> {
    if a.clear_steps > a.step
        || a.step > tick
        || a.fraction >= LAYER
        || !matches!(a.rate, 0 | 2 | 10 | 35 | 125)
        || a.rain_prefix == u64::MAX
    {
        return Err(invalid(format!("tick {tick}: invalid atmosphere {a:?}")));
    }
    Ok(())
}

impl Row {
    fn validate(self, dimension: Dimension, a: Atmosphere) -> Result<(), CoreError> {
        let valid_y = |y| dimension.geometry().world_y_to_section(y).is_some();
        let valid = match self {
            Self::Cell(pos, value) => {
                // A cold checkpoint has no resident block yet. Only water
                // can hide whole layers; the block owner is checked on use.
                valid_y(pos.y)
                    && value.is_none_or(|cell| {
                        (1..BUCKET).contains(&cell.q)
                            && (cell.kind == Fluid::Water || !cell.q.is_multiple_of(LAYER))
                    })
            }
            Self::Soil(pos, value) => {
                valid_y(pos.y) && value.is_none_or(|q| (1..=576).contains(&q))
            }
            Self::Catchment(key, area) => {
                key.iter().all(|n| n.checked_mul(16).is_some())
                    && area.first.is_multiple_of(256)
                    && area.anchor <= a.rain_prefix
            }
            Self::Column(_, value) => {
                value.is_none_or(|column| valid_y(column.y) && column.anchor <= a.rain_prefix + 1)
            }
            Self::Held(pos, value) => {
                dimension == Dimension::Overworld && valid_y(pos.y) && value != Some(0)
            }
            Self::Vapour(due, value) => {
                value.is_none_or(|q| q != 0 && due > a.step && due - a.step <= 1200)
            }
        };
        if !valid {
            return Err(invalid(format!("{dimension:?}: invalid {self:?}")));
        }
        Ok(())
    }

    /// Restore without marking the accepted WAL tail dirty again. A complete
    /// checkpoint must consist solely of first insertions, never clears.
    fn install(self, hydro: &mut Hydrology) -> bool {
        fn assign<K: Eq + Hash, V>(table: &mut Table<K, V>, key: K, value: Option<V>) -> bool {
            if let Some(value) = value {
                table.rows.insert(key, value).is_none()
            } else {
                table.rows.remove(&key);
                false
            }
        }
        match self {
            Self::Cell(key, value) => assign(&mut hydro.cells, key, value),
            Self::Soil(key, value) => assign(&mut hydro.soil, key, value),
            Self::Catchment(key, value) => assign(&mut hydro.catchments, key, Some(value)),
            Self::Column(key, value) => assign(&mut hydro.columns, key, value),
            Self::Held(key, value) => assign(&mut hydro.held, key, value),
            Self::Vapour(key, value) => assign(&mut hydro.vapour, key, value),
        }
    }
}

/// Routed images are validated before their reducer runs. Only a multi-tick
/// frame can have a newer registration than the one in the incoming replay.
pub(crate) struct Batch {
    lo: u64,
    hi: u64,
    previous: Option<(u64, Atmosphere)>,
    advanced: rustc_hash::FxHashMap<[i32; 2], Catchment>,
    cells: rustc_hash::FxHashMap<BlockPos, Option<Remainder>>,
    kelp: rustc_hash::FxHashMap<(u64, BlockPos), Option<bool>>,
}

impl Batch {
    pub(crate) fn new(lo: u64, hi: u64) -> Self {
        Self {
            lo,
            hi,
            previous: None,
            advanced: Default::default(),
            cells: Default::default(),
            kelp: Default::default(),
        }
    }

    /// Hydro precedes its block writes. A Block has no tick, so its owner
    /// is provable only between consecutive Hydro ticks, or in the final
    /// tick of the frame. A skipped image leaves an ambiguous interval.
    pub(crate) fn bind_layers(
        &mut self,
        entries: &[JournalEntry],
        blocks: &mc_world::BlockRegistry,
    ) {
        let mut end = entries.len();
        let mut last = Some(self.hi);
        for (index, entry) in entries.iter().enumerate().rev() {
            let JournalEntry::Hydro { delta } = entry else {
                continue;
            };
            // Index only whole-layer rows, not every block in a busy tick.
            // An explicit non-kelp write also rules out carrying old stock.
            let mut layers = false;
            for &row in &delta.rows {
                if let Row::Cell(pos, Some(cell)) = row
                    && cell.q.is_multiple_of(LAYER)
                {
                    self.kelp.insert((delta.tick, pos), None);
                    layers = true;
                }
            }
            if layers {
                for entry in &entries[index + 1..end] {
                    if let JournalEntry::Block {
                        pos: [x, y, z],
                        state,
                    } = *entry
                        && let Some(owner) = self.kelp.get_mut(&(delta.tick, BlockPos { x, y, z }))
                    {
                        if !kelp(blocks, state) {
                            *owner = Some(false);
                        } else if last == Some(delta.tick) {
                            *owner = Some(true);
                        }
                    }
                }
            }
            last = delta.tick.checked_sub(1);
            end = index;
        }
    }
}

impl Delta {
    pub(crate) fn heap(&self) -> usize {
        self.rows.capacity() * std::mem::size_of::<Row>()
    }

    pub(crate) fn validate(
        &self,
        dimension: Dimension,
        prior: &Hydrology,
        batch: &mut Batch,
    ) -> Result<(), CoreError> {
        if !(batch.lo..=batch.hi).contains(&self.tick)
            || batch.previous.is_some_and(|(last, _)| last >= self.tick)
        {
            return Err(invalid(format!(
                "misordered image for {dimension:?} in batch {}..{}",
                batch.lo, batch.hi
            )));
        }
        validate_atmosphere(self.atmosphere, self.tick)?;
        let a = batch.previous.map_or(prior.atmosphere, |(_, image)| image);
        if self.atmosphere.step < a.step || self.atmosphere.rain_prefix < a.rain_prefix {
            return Err(invalid(format!(
                "{dimension:?}: regressing atmosphere at {}",
                self.tick
            )));
        }
        #[derive(Hash, PartialEq, Eq)]
        enum Key {
            Cell(BlockPos),
            Soil(BlockPos),
            Catchment([i32; 2]),
            Column([i32; 2]),
            Held(BlockPos),
            Vapour(u64),
        }
        let mut seen = rustc_hash::FxHashSet::default();
        for &row in &self.rows {
            row.validate(dimension, self.atmosphere)?;
            if let Row::Cell(pos, value) = row {
                if let Some(cell) = value
                    && cell.q.is_multiple_of(LAYER)
                    && !batch
                        .kelp
                        .get(&(self.tick, pos))
                        .copied()
                        .flatten()
                        .unwrap_or_else(|| {
                            batch
                                .cells
                                .get(&pos)
                                .copied()
                                .unwrap_or_else(|| prior.cells.get(pos))
                                == value
                        })
                {
                    return Err(invalid(format!(
                        "{dimension:?}: unowned layer at {pos:?} on tick {}",
                        self.tick
                    )));
                }
                // Validation precedes the fold. A clear in this frame must
                // supersede the checkpoint even when the same stock returns.
                if self.tick < batch.hi {
                    batch.cells.insert(pos, value);
                }
            }
            if self.rows.len() > 1 {
                let key = match row {
                    Row::Cell(k, _) => Key::Cell(k),
                    Row::Soil(k, _) => Key::Soil(k),
                    Row::Catchment(k, _) => Key::Catchment(k),
                    Row::Column(k, _) => Key::Column(k),
                    Row::Held(k, _) => Key::Held(k),
                    Row::Vapour(k, _) => Key::Vapour(k),
                };
                if !seen.insert(key) {
                    return Err(invalid(format!("{dimension:?}: duplicate WAL key {row:?}")));
                }
            }
            if let Row::Catchment(key, area) = row {
                let old = batch
                    .advanced
                    .get(&key)
                    .copied()
                    .or_else(|| prior.catchments.get(key));
                // Paying all 256 addresses can fold their common prefix into
                // the anchor. The ordinal is permanent, the prefix monotone.
                if old.is_some_and(|old| old.first != area.first || old.anchor > area.anchor) {
                    return Err(invalid(format!(
                        "{dimension:?}: reassigned or regressing catchment {key:?}"
                    )));
                }
                if self.tick < batch.hi {
                    batch.advanced.insert(key, area);
                }
            }
        }
        batch.previous = Some((self.tick, self.atmosphere));
        Ok(())
    }

    pub(crate) fn apply(&self, hydro: &mut Hydrology) {
        hydro.atmosphere = self.atmosphere;
        for row in &self.rows {
            row.install(hydro);
        }
    }
}

fn drain<K: Copy + Hash + Eq, V: Copy>(
    rows: &mut Vec<Row>,
    table: &mut Table<K, V>,
    row: fn(K, Option<V>) -> Row,
) {
    rows.extend(
        table
            .dirty
            .drain()
            .map(|key| row(key, table.rows.get(&key).copied())),
    );
}

impl Atmosphere {
    /// Mirror only clocks implied by the committed interval. Any other change
    /// (including a different actual weather step) keeps its full postimage.
    pub(crate) fn project_clocks(
        &mut self,
        elapsed: u64,
        dimension: Dimension,
        prior: Option<crate::weather::ClimateImage>,
    ) {
        // Stored clocks are bounded by their frame tick. Elapsed excludes
        // frozen ticks and cannot exceed the distance to the next frame.
        self.step += elapsed;
        if dimension.has_weather() && prior.is_some_and(|c| c.weather_kind == 0) {
            self.clear_steps += elapsed;
        }
    }
}

impl Hydrology {
    pub(crate) fn validate_tail(
        &self,
        registry: &crate::registry::CoreRegistry,
        overlay: &BTreeMap<(i32, i32, i32), u32>,
    ) -> Result<(), CoreError> {
        if self.cells.rows.is_empty() {
            return Ok(());
        }
        // Only WAL postimages are known here. Never load a checkpoint
        // chunk just to resolve a cold owner; hydro::active checks on use.
        for (&(x, y, z), &block) in overlay {
            let pos = BlockPos { x, y, z };
            if let Some(cell) = self.cells.get(pos)
                && !cell.belongs_to(registry, block)
            {
                return Err(invalid(format!(
                    "invalid stock {cell:?} for {block} at {pos:?}"
                )));
            }
        }
        Ok(())
    }

    pub(crate) fn journal(
        &mut self,
        tick: u64,
        prior: &mut Atmosphere,
        entries: &mut Vec<JournalEntry>,
    ) -> Result<(), CoreError> {
        let count = self.cells.dirty.len()
            + self.soil.dirty.len()
            + self.catchments.dirty.len()
            + self.columns.dirty.len()
            + self.held.dirty.len()
            + self.vapour.dirty.len();
        if count == 0 && self.atmosphere == *prior {
            return Ok(());
        }
        let mut rows = Vec::with_capacity(count);
        for &key in &self.catchments.dirty {
            let area = self
                .catchments
                .get(key)
                .ok_or_else(|| invalid(format!("cannot delete registered catchment {key:?}")))?;
            rows.push(Row::Catchment(key, area));
        }
        self.catchments.dirty.clear();
        drain(&mut rows, &mut self.cells, Row::Cell);
        drain(&mut rows, &mut self.soil, Row::Soil);
        drain(&mut rows, &mut self.columns, Row::Column);
        drain(&mut rows, &mut self.held, Row::Held);
        drain(&mut rows, &mut self.vapour, Row::Vapour);
        *prior = self.atmosphere;
        entries.push(JournalEntry::Hydro {
            delta: Delta {
                tick,
                atmosphere: self.atmosphere,
                rows,
            },
        });
        Ok(())
    }

    /// Checkpoints never consume WAL dirt or depend on chunk residency. A failed
    /// fence needs no dirty-set rollback: the next fence captures all rows again.
    pub(crate) fn capture(&self) -> Self {
        fn freeze<K: Clone, V: Clone>(table: &Table<K, V>) -> Table<K, V> {
            Table {
                rows: table.rows.clone(),
                ..Default::default()
            }
        }
        Self {
            atmosphere: self.atmosphere,
            cells: freeze(&self.cells),
            soil: freeze(&self.soil),
            catchments: freeze(&self.catchments),
            columns: freeze(&self.columns),
            held: freeze(&self.held),
            vapour: freeze(&self.vapour),
            ..Default::default()
        }
    }

    fn rows(&self) -> impl Iterator<Item = Row> + '_ {
        self.cells
            .rows
            .iter()
            .map(|(&k, &v)| Row::Cell(k, Some(v)))
            .chain(self.soil.rows.iter().map(|(&k, &v)| Row::Soil(k, Some(v))))
            .chain(
                self.catchments
                    .rows
                    .iter()
                    .map(|(&k, &v)| Row::Catchment(k, v)),
            )
            .chain(
                self.columns
                    .rows
                    .iter()
                    .map(|(&k, &v)| Row::Column(k, Some(v))),
            )
            .chain(self.held.rows.iter().map(|(&k, &v)| Row::Held(k, Some(v))))
            .chain(
                self.vapour
                    .rows
                    .iter()
                    .map(|(&k, &v)| Row::Vapour(k, Some(v))),
            )
    }

    pub(crate) fn validate(&self, dimension: Dimension, tick: u64) -> Result<(), CoreError> {
        let a = self.atmosphere;
        validate_atmosphere(a, tick)?;
        let mut ordinals = vec![false; self.catchments.rows.len()];
        if a.cursor >= (ordinals.len() as u64 * 256).max(1) {
            return Err(invalid(format!(
                "{dimension:?}: rain cursor {} outside catchments",
                a.cursor
            )));
        }
        // Only explicit columns diverge from the catchment anchor. Held
        // runoff is already paid out of that interval, never additional debt.
        let mut owed = u128::from(a.cursor);
        for row in self.rows() {
            row.validate(dimension, a)?;
            match row {
                Row::Catchment(key, area) => {
                    let ordinal = area.first / 256;
                    if ordinal >= ordinals.len() as u64
                        || std::mem::replace(&mut ordinals[ordinal as usize], true)
                    {
                        return Err(invalid(format!(
                            "{dimension:?}: invalid catchment ordinal at {key:?}"
                        )));
                    }
                    owed += u128::from(a.rain_prefix - area.anchor) * 256;
                }
                Row::Column([x, z], Some(column)) => {
                    let area = self
                        .catchments
                        .get([x.div_euclid(16), z.div_euclid(16)])
                        .ok_or_else(|| {
                            invalid(format!("{dimension:?}: unregistered column [{x},{z}]"))
                        })?;
                    let i = area.first + (16 * z.rem_euclid(16) + x.rem_euclid(16)) as u64;
                    if !(area.anchor..=a.rain_prefix + u64::from(i < a.cursor))
                        .contains(&column.anchor)
                    {
                        return Err(invalid(format!(
                            "{dimension:?}: invalid rain anchor at [{x},{z}]"
                        )));
                    }
                    owed -= u128::from(column.anchor - area.anchor);
                }
                Row::Held(pos, Some(_)) if self.columns.get([pos.x, pos.z]).is_none() => {
                    return Err(invalid(format!(
                        "held water without a paid column at {pos:?}"
                    )));
                }
                _ => {}
            }
        }
        if owed != u128::from(a.owed_q) {
            return Err(invalid(format!(
                "{dimension:?}: unpaid rain balance {owed} != {}",
                a.owed_q
            )));
        }
        Ok(())
    }

    pub(crate) fn store(
        &self,
        dimension: Dimension,
        tick: u64,
        globals: &mut Globals,
    ) -> Result<Header, CoreError> {
        self.validate(dimension, tick)?;
        let mut digest = crc32fast::Hasher::new();
        let mut pages = 0;
        let mut rows = self.rows();
        let mut page = Vec::new();
        loop {
            page.extend(rows.by_ref().take(PAGE_ROWS));
            if page.is_empty() {
                break;
            }
            let payload = serde_json::to_vec(&page).map_err(invalid)?;
            digest.update(&payload);
            globals.insert(
                page_key(dimension, pages),
                crate::native_checkpoint::record(tick, payload),
            );
            pages += 1;
            page.clear();
        }
        Ok(Header {
            atmosphere: self.atmosphere,
            pages,
            crc32: digest.finalize(),
        })
    }
}

#[cfg(test)]
mod tests;
