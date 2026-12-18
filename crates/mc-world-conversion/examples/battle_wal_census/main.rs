//! Byte accounting of a stopped world's published WAL or a detached WalArchive.
mod battle;

use mc_core::{
    dimensions::Dimension,
    journal::{WalIdentity, verify_batch_file},
};
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use std::{
    collections::{BTreeMap, HashMap},
    env,
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    process::ExitCode,
};

const WARMUP: u64 = 200;
const MEASURED: u64 = 200;
// The native reader owns live-format validation. Accounting also accepts the
// original bytes of the archived regression after its separate typed readback.
const HEADER: usize = 64;
const MAX_FRAME: u64 = 64 * 1024 * 1024;
const USAGE: &str = "usage: battle_wal_census <stopped-world-or-journal> <first-warmup-tick>";

fn parse<'a, T: Deserialize<'a>>(raw: &'a str) -> Result<T, String> {
    serde_json::from_str(raw).map_err(|error| error.to_string())
}

fn at(path: &Path, tick: impl std::fmt::Display, cause: impl std::fmt::Display) -> String {
    format!("census {} tick {tick}: {cause}", path.display())
}

#[derive(Clone, Copy, Default, Serialize)]
struct Size {
    records: u64,
    bytes: u64,
}

impl Size {
    fn record(&mut self, len: usize) {
        self.records += 1;
        self.bytes += len as u64;
    }

    fn add(&mut self, other: Self) {
        self.records += other.records;
        self.bytes += other.bytes;
    }
}

fn record_size(sizes: &mut BTreeMap<String, Size>, kind: &str, len: usize) {
    if let Some(size) = sizes.get_mut(kind) {
        size.record(len);
    } else {
        sizes.insert(
            kind.into(),
            Size {
                records: 1,
                bytes: len as u64,
            },
        );
    }
}

#[derive(Default, Serialize)]
struct Totals {
    batches: u64,
    frame_bytes: u64,
    frame_header_bytes: u64,
    payload_bytes: u64,
    newline_bytes: u64,
    native_readback_records: u64,
    by_variant: BTreeMap<String, Size>,
    battle: BTreeMap<String, battle::Parts>,
    entity_appearance_fields: BTreeMap<String, Size>,
    chunk_association: BTreeMap<&'static str, u64>,
}

impl Totals {
    fn add(&mut self, tick: &Self) {
        self.batches += tick.batches;
        self.frame_bytes += tick.frame_bytes;
        self.frame_header_bytes += tick.frame_header_bytes;
        self.payload_bytes += tick.payload_bytes;
        self.newline_bytes += tick.newline_bytes;
        self.native_readback_records += tick.native_readback_records;
        for (kind, size) in &tick.by_variant {
            self.by_variant.entry(kind.clone()).or_default().add(*size);
        }
        for (kind, parts) in &tick.battle {
            self.battle.entry(kind.clone()).or_default().add(parts);
        }
        for (kind, size) in &tick.entity_appearance_fields {
            self.entity_appearance_fields
                .entry(kind.clone())
                .or_default()
                .add(*size);
        }
        for (label, count) in &tick.chunk_association {
            *self.chunk_association.entry(*label).or_default() += count;
        }
    }
}

type Chunk = [i32; 2];
type Poses = HashMap<Dimension, HashMap<i32, Chunk>>;

#[derive(Default)]
struct Activity {
    chunk: Option<Chunk>,
    removed: bool,
    full: u64,
    motion: bool,
}

type Activities = HashMap<Dimension, HashMap<i32, Activity>>;

#[derive(Deserialize)]
struct Entity<'a> {
    id: i32,
    pos: Option<[f64; 3]>,
    alive: Option<bool>,
    #[serde(borrow)]
    appearance: Option<&'a RawValue>,
}

fn observe(
    kind: &str,
    body: &str,
    dimension: Dimension,
    activity: &mut Activities,
    totals: &mut Totals,
) -> Result<(), String> {
    let entity: Entity<'_> = parse(body)?;
    if let Some(appearance) = entity.appearance {
        record_size(
            &mut totals.entity_appearance_fields,
            kind,
            appearance.get().len(),
        );
    }
    if kind == "EntityAppearance" {
        return Ok(());
    }
    if entity.pos.is_none() && entity.alive != Some(false) && kind != "RemoveEntity" {
        return Ok(());
    }
    let row = activity
        .entry(dimension)
        .or_default()
        .entry(entity.id)
        .or_default();
    if let Some(pos) = entity.pos {
        row.chunk = Some([pos[0], pos[2]].map(|axis| (axis.floor() as i32).div_euclid(16)));
    }
    row.removed = kind == "RemoveEntity" || entity.alive == Some(false);
    if kind == "Entity" {
        row.full += 1;
    }
    row.motion |= kind == "EntityMotion";
    Ok(())
}

fn associate(activity: Activities, poses: &mut Poses, totals: &mut Totals) {
    let mut add = |label, count| {
        if count != 0 {
            *totals.chunk_association.entry(label).or_default() += count;
        }
    };
    for (dimension, rows) in activity {
        let previous = poses.entry(dimension).or_default();
        for (id, row) in rows {
            if let Some(chunk) = row.chunk {
                let old = previous.insert(id, chunk);
                match (old, row.full) {
                    (Some(old), 0) if old != chunk => {
                        add("observed_crossings_without_full_image", 1)
                    }
                    (Some(old), full) if old != chunk => {
                        add("full_images_with_observed_crossing", full)
                    }
                    (Some(_), full) => add("full_images_same_chunk_as_prior_pose", full),
                    (None, full) => add("full_images_without_prior_pose", full),
                }
                if row.motion {
                    add("full_images_with_same_tick_entity_motion", row.full);
                }
            }
            if row.removed {
                previous.remove(&id);
            }
        }
    }
}

#[derive(Deserialize)]
struct DimensionEntries<'a> {
    dimension: Dimension,
    #[serde(borrow)]
    entries: Vec<&'a RawValue>,
}

fn measure_record(
    raw: &str,
    dimension: Dimension,
    activity: &mut Activities,
    totals: &mut Totals,
) -> Result<(), String> {
    // Native decode already checked the externally tagged enum. Borrow the
    // exact body and recursively debit children from their Dimension wrapper.
    let (kind, body) = raw
        .trim()
        .strip_prefix('{')
        .and_then(|raw| raw.strip_suffix('}'))
        .and_then(|raw| raw.split_once(':'))
        .ok_or("expected an externally tagged JournalEntry")?;
    let kind: &str = parse(kind)?;
    let mut own_bytes = raw.len();
    match kind {
        "Dimension" => {
            let DimensionEntries { dimension, entries } = parse(body)?;
            for child in entries {
                own_bytes -= child.get().len();
                measure_record(child.get(), dimension, activity, totals)?;
            }
        }
        "Entity" | "EntityMotion" | "EntityAppearance" | "ItemMotion" | "ProjectileFlight"
        | "EntityVitals" | "RemoveEntity" => observe(kind, body, dimension, activity, totals)?,
        "Battle" | "BattlePatch" => {
            let parts = battle::measure(kind, body, raw.len())
                .map_err(|cause| format!("{kind}: {cause}"))?;
            totals.battle.entry(kind.into()).or_default().add(&parts);
        }
        _ => {} // All other variants were checked by verify_batch_file and are counted below.
    }
    record_size(&mut totals.by_variant, kind, own_bytes);
    Ok(())
}

fn selected_batches(
    journal: &Path,
    first: u64,
    last: u64,
) -> Result<BTreeMap<u64, PathBuf>, String> {
    let context = |cause: io::Error| at(journal, format_args!("{first}..={last}"), cause);
    let mut batches = BTreeMap::new();
    for entry in fs::read_dir(journal).map_err(context)? {
        let entry = entry.map_err(context)?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let Some(stem) = name
            .strip_prefix("batch-")
            .and_then(|name| name.strip_suffix(".bin"))
        else {
            continue; // Unpublished .tmp files and checkpoint metadata are not batch inputs.
        };
        let path = entry.path();
        let (lo, hi) = stem
            .split_once('-')
            .and_then(|(lo, hi)| Some((lo.parse::<u64>().ok()?, hi.parse::<u64>().ok()?)))
            .ok_or_else(|| at(&path, stem, "malformed published batch name"))?;
        if lo > hi {
            return Err(at(
                &path,
                format_args!("{lo}..={hi}"),
                "reversed published batch range",
            ));
        }
        if hi < first || lo > last {
            continue;
        }
        if lo != hi {
            return Err(at(
                &path,
                format_args!("{lo}..={hi}"),
                "per-tick census needs exactly one tick per batch",
            ));
        }
        if let Some(previous) = batches.insert(lo, path.clone()) {
            return Err(at(
                &path,
                lo,
                format_args!("duplicate batch also at {}", previous.display()),
            ));
        }
    }
    for tick in first..=last {
        if !batches.contains_key(&tick) {
            return Err(at(
                journal,
                tick,
                "missing published batch; retain the archive before final checkpoint pruning",
            ));
        }
    }
    Ok(batches)
}

#[derive(Serialize)]
struct Tick {
    tick: u64,
    batch: String,
    payload_crc32: String,
    #[serde(flatten)]
    totals: Totals,
}

fn measure_batch(
    path: &Path,
    tick: u64,
    identity: &mut Option<WalIdentity>,
    poses: &mut Poses,
    bytes: &mut Vec<u8>,
) -> Result<Tick, String> {
    let context = |cause: io::Error| at(path, tick, cause);
    let metadata = fs::metadata(path).map_err(context)?;
    if !metadata.is_file() || metadata.len() > MAX_FRAME {
        return Err(at(
            path,
            tick,
            format_args!("expected a regular batch file of at most {MAX_FRAME} bytes"),
        ));
    }
    let file = File::open(path).map_err(context)?;
    bytes.clear();
    file.take(MAX_FRAME + 1)
        .read_to_end(bytes)
        .map_err(context)?;
    if bytes.len() as u64 != metadata.len() || bytes.len() < HEADER {
        return Err(at(
            path,
            tick,
            "incomplete batch header or file size changed while reading",
        ));
    }
    let epoch = *identity.get_or_insert_with(|| WalIdentity {
        store: bytes[8..24].try_into().unwrap(),
        branch: bytes[24..32].try_into().unwrap(),
        palette: bytes[32..40].try_into().unwrap(),
    });
    let (lo, hi, readback_records) =
        verify_batch_file(path, epoch).map_err(|cause| at(path, tick, cause))?;
    measure_frame(path, tick, (lo, hi, readback_records), bytes, poses)
}

fn measure_frame(
    path: &Path,
    tick: u64,
    (lo, hi, readback_records): (u64, u64, usize),
    bytes: &[u8],
    poses: &mut Poses,
) -> Result<Tick, String> {
    let payload = &bytes[HEADER..];
    let declared_size = u32::from_le_bytes(bytes[56..60].try_into().unwrap()) as usize;
    let declared_crc = u32::from_le_bytes(bytes[60..64].try_into().unwrap());
    let actual_crc = crc32fast::hash(payload);
    if actual_crc != declared_crc {
        return Err(at(
            path,
            tick,
            format_args!(
                "read-back CRC mismatch: declared {declared_crc:08x}, read {actual_crc:08x}"
            ),
        ));
    }
    let record_context =
        |index, cause: &str| at(path, tick, format_args!("record {index}: {cause}"));
    let mut totals = Totals {
        batches: 1,
        frame_bytes: bytes.len() as u64,
        frame_header_bytes: HEADER as u64,
        payload_bytes: payload.len() as u64,
        native_readback_records: readback_records as u64,
        ..Totals::default()
    };
    let mut activity = Activities::new();
    for (index, line) in payload.split_inclusive(|byte| *byte == b'\n').enumerate() {
        let raw = line
            .strip_suffix(b"\n")
            .ok_or_else(|| record_context(index + 1, "missing LF terminator"))?;
        let raw = std::str::from_utf8(raw)
            .map_err(|cause| record_context(index + 1, &cause.to_string()))?;
        totals.newline_bytes += 1;
        measure_record(raw, Dimension::Overworld, &mut activity, &mut totals)
            .map_err(|cause| record_context(index + 1, &cause))?;
    }
    let attributed = totals
        .by_variant
        .values()
        .map(|size| size.bytes)
        .sum::<u64>();
    if (lo, hi) != (tick, tick)
        || totals.newline_bytes != readback_records as u64
        || payload.len() != declared_size
        || attributed + totals.newline_bytes != totals.payload_bytes
    {
        return Err(at(
            path,
            tick,
            format_args!(
                "read-back mismatch: native {lo}..={hi} with {readback_records} records, {} LF, {declared_size} declared payload bytes, {} read, {attributed} attributed",
                totals.newline_bytes,
                payload.len()
            ),
        ));
    }
    associate(activity, poses, &mut totals);
    Ok(Tick {
        tick,
        batch: path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned(),
        payload_crc32: format!("{declared_crc:08x}"),
        totals,
    })
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[derive(Serialize)]
struct Identity {
    store: String,
    branch: String,
    palette: String,
}

#[derive(Serialize)]
struct Receipt {
    journal: PathBuf,
    format: u32,
    identity: Identity,
    warmup_ticks_inclusive: [u64; 2],
    measured_ticks_inclusive: [u64; 2],
    warmup: Totals,
    measured: Totals,
    measured_frame_bytes_per_tick: f64,
    readback: &'static str,
    ticks: Vec<Tick>,
}

fn census(source: &Path, first: u64) -> Result<Receipt, String> {
    let last = first
        .checked_add(WARMUP + MEASURED - 1)
        .ok_or_else(|| at(source, first, "400-tick window overflows"))?;
    let source = source
        .canonicalize()
        .map_err(|cause| at(source, first, cause))?;
    let world_journal = source.join("journal");
    let journal = if world_journal.is_dir() {
        world_journal
    } else {
        source
    };
    let batches = selected_batches(&journal, first, last)?;
    let mut identity = None;
    let mut poses = Poses::new();
    let mut bytes = Vec::new();
    let mut ticks = Vec::with_capacity(batches.len());
    let (mut warmup, mut measured) = (Totals::default(), Totals::default());
    for (tick, path) in batches {
        let row = measure_batch(&path, tick, &mut identity, &mut poses, &mut bytes)?;
        if tick < first + WARMUP {
            warmup.add(&row.totals);
        } else {
            measured.add(&row.totals);
        }
        ticks.push(row);
    }
    let identity = identity.expect("400 ticks validated");
    Ok(Receipt {
        journal,
        format: 3,
        identity: Identity {
            store: hex(&identity.store),
            branch: hex(&identity.branch),
            palette: hex(&identity.palette),
        },
        warmup_ticks_inclusive: [first, first + WARMUP - 1],
        measured_ticks_inclusive: [first + WARMUP, last],
        warmup,
        measured_frame_bytes_per_tick: measured.frame_bytes as f64 / MEASURED as f64,
        measured,
        readback: "native frame and JournalEntry decode; per-tick LF count, payload CRC, length and exclusive variant byte sum agree",
        ticks,
    })
}

fn run() -> Result<(), String> {
    let mut args = env::args_os().skip(1);
    let source = args.next().ok_or(USAGE)?;
    if source == "--help" && args.len() == 0 {
        println!("{USAGE}");
        return Ok(());
    }
    let first = args
        .next()
        .and_then(|value| value.to_str()?.parse::<u64>().ok())
        .ok_or(USAGE)?;
    if args.next().is_some() {
        return Err(USAGE.into());
    }
    let receipt = census(Path::new(&source), first)?;
    let mut output = io::BufWriter::new(io::stdout().lock());
    serde_json::to_writer_pretty(&mut output, &receipt)
        .map_err(|cause| format!("write WAL census to stdout: {cause}"))?;
    writeln!(output)
        .and_then(|()| output.flush())
        .map_err(|cause| format!("write WAL census to stdout: {cause}"))
}

fn main() -> ExitCode {
    if let Err(error) = run() {
        eprintln!("{error}");
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn census_counts_regiment_fields_in_original_tick34() {
        // Byte-original 918fcad612-after frame, SHA-256
        // 28c58f3b388a514d4e8251e942ad698e34c9d80ffa7a6eb3b164cc42c4e1ed9e.
        let original = &include_bytes!("fixtures/tick34.bin.gz")[..];
        let directory = tempfile::tempdir().unwrap();
        let path = directory
            .path()
            .join("batch-00000000000000000034-00000000000000000034.bin");
        io::copy(
            &mut flate2::read::GzDecoder::new(original),
            &mut File::create(&path).unwrap(),
        )
        .unwrap();

        // Recovery must refuse a pre-fluid WAL. Do not upgrade the header or
        // relax the native reader to measure this historical battle payload.
        let mut bytes = Vec::new();
        let error = measure_batch(&path, 34, &mut None, &mut Poses::new(), &mut bytes)
            .err()
            .expect("the original frame is not a current-format WAL");
        assert!(error.contains("batch format 3 predates"), "{error}");
        let mut count = 0;
        for line in bytes[HEADER..].split_inclusive(|byte| *byte == b'\n') {
            let _: mc_core::journal::JournalEntry = serde_json::from_slice(line)
                .expect("the archived record must still decode as its native variant");
            count += 1;
        }
        let lo = u64::from_le_bytes(bytes[40..48].try_into().unwrap());
        let hi = u64::from_le_bytes(bytes[48..56].try_into().unwrap());
        let tick = measure_frame(&path, 34, (lo, hi, count), &bytes, &mut Poses::new())
            .expect("census must read the published regiment field edits");
        assert_eq!(tick.payload_crc32, "0edb40f3");
        assert_eq!(tick.totals.frame_bytes, 105_225);
        assert_eq!(tick.totals.native_readback_records, 130);
        let receipt = serde_json::to_value(&tick).unwrap();
        assert_eq!(
            receipt["battle"]["BattlePatch"]["lists"]["regiments"],
            serde_json::json!({
                "wire_bytes": 497,
                "elements": {"records": 2, "bytes": 438},
                "patch_element_pair_bytes": 446,
            }),
            "the published field edits must be counted as regiment changes, not just wrapper bytes"
        );
    }
}
