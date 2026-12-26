//! Append-only operator reports. Publication order, not wall time or elapsed
//! time, orders segments: Stop can land in the same millisecond as a snapshot.

mod report;
mod transfer;

pub(crate) use transfer::{ExportReceipt, RetireOutcome, export, retire};

use bytes::Bytes;
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};
use zstd::zstd_safe;

#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, MetadataExt};

const MAX_JSON: usize = 8 << 20;
const MAX_BYTES: u64 = 1 << 30;
pub(super) const MAX_FILES: usize = 16_384;
const FULL: &str = "profile archive full (1 GiB or 16384 files); move reports offline";
const CORRUPT: &str = "invalid or damaged profile archive segment";
const UNSAFE: &str = "profile archive requires a private directory without links";

// These errors are operator-visible. Never include paths, file names, JSON,
// decoder diagnostics or other data supplied by a local file.
fn io_error(error: io::Error) -> String {
    format!("profile archive I/O: {}", error.kind())
}

fn open(path: &Path) -> io::Result<File> {
    let mut options = File::options();
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // O_NOFOLLOW | O_NONBLOCK: a replacement link or FIFO must not be
        // followed or block the worker between inspection and open.
        options.custom_flags(0o400000 | 0o4000);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(0x0020_0000); // FILE_FLAG_OPEN_REPARSE_POINT
    }
    options.read(true).open(path)
}

fn linked(info: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if info.file_attributes() & 0x0400 != 0 {
            return true; // Includes directory junctions.
        }
    }
    #[cfg(unix)]
    if info.is_file() && info.nlink() != 1 {
        return true;
    }
    info.is_symlink()
}

struct Directory {
    path: PathBuf,
    #[cfg(unix)]
    file: File,
}

impl Directory {
    fn inventory(&self) -> Result<Inventory, String> {
        inventory(&self.path)
    }

    fn sync(&self) -> Result<(), String> {
        #[cfg(unix)]
        self.file.sync_all().map_err(io_error)?;
        Ok(())
    }

    fn save(&self, json: &[u8]) -> Result<(), String> {
        let usage = self.inventory()?;
        if usage.files == MAX_FILES || usage.bytes == MAX_BYTES {
            return Err(FULL.into());
        }
        let next = usage.last.checked_add(1).ok_or(CORRUPT)?;
        let mut encoder = zstd::bulk::Compressor::new(9).map_err(io_error)?;
        encoder
            .set_parameter(zstd_safe::CParameter::ChecksumFlag(true))
            .map_err(io_error)?;
        let compressed = encoder.compress(json).map_err(io_error)?;
        if compressed.len() as u64 > MAX_BYTES - usage.bytes {
            return Err(FULL.into());
        }
        let mut staged = tempfile::NamedTempFile::new_in(&self.path).map_err(io_error)?;
        staged.write_all(&compressed).map_err(io_error)?;
        staged.as_file().sync_all().map_err(io_error)?;
        staged
            .persist_noclobber(self.path.join(name(next)))
            .map_err(|e| io_error(e.error))?;
        #[cfg(unix)]
        self.file.sync_all().map_err(io_error)?;
        Ok(())
    }

    fn latest(&self) -> Result<Option<(Header, Bytes)>, String> {
        let last = self.inventory()?.last;
        if last == 0 {
            return Ok(None);
        }
        let file = open(&self.path.join(name(last))).map_err(io_error)?;
        let info = file.metadata().map_err(io_error)?;
        if !info.is_file()
            || linked(&info)
            || info.len() > zstd_safe::compress_bound(MAX_JSON) as u64
        {
            return Err(CORRUPT.into());
        }
        let mut compressed = Vec::with_capacity(info.len() as usize + 1);
        file.take(info.len() + 1)
            .read_to_end(&mut compressed)
            .map_err(io_error)?;
        if compressed.len() as u64 != info.len()
            || zstd_safe::find_frame_compressed_size(&compressed) != Ok(compressed.len())
        {
            return Err(CORRUPT.into());
        }
        // The one-shot decoder uses the bounded output as its history window.
        let size = zstd_safe::get_frame_content_size(&compressed)
            .ok()
            .flatten()
            .filter(|&size| size <= MAX_JSON as u64)
            .ok_or(CORRUPT)?;
        let json = zstd::bulk::decompress(&compressed, size as usize).map_err(|_| CORRUPT)?;
        Ok(Some((header(&json)?, Bytes::from(json))))
    }
}

/// One locked archive directory. Holding it for the profiler lifetime prevents an
/// offline export/retire from racing a live recorder's snapshots.
pub(super) struct Archive {
    dir: Directory,
}

impl Archive {
    pub(super) fn open(root: &Path, create: bool) -> Result<Option<Self>, String> {
        Ok(directory(root, create)?.map(|dir| Self { dir }))
    }

    pub(super) fn save(
        &self,
        started_unix_ms: u64,
        elapsed_ms: u64,
        json: &[u8],
    ) -> Result<(), String> {
        validated_header(json, started_unix_ms, elapsed_ms)?;
        self.dir.save(json)
    }

    pub(super) fn latest(&self) -> Result<Option<(Header, Bytes)>, String> {
        self.dir.latest()
    }
}

fn directory(root: &Path, create: bool) -> Result<Option<Directory>, String> {
    if root.file_name().is_none() {
        return Err(UNSAFE.into());
    }
    let mut path = PathBuf::new();
    #[cfg(unix)]
    let mut handle = None;
    for part in std::path::absolute(root).map_err(io_error)?.components() {
        path.push(part);
        if !matches!(part, Component::Normal(_) | Component::ParentDir) {
            continue;
        }
        let info = match fs::symlink_metadata(&path) {
            Ok(info) => info,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                if !create {
                    return Ok(None);
                }
                let mut builder = fs::DirBuilder::new();
                #[cfg(unix)]
                builder.mode(0o700);
                match builder.create(&path) {
                    Ok(()) => {}
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                    Err(e) => return Err(io_error(e)),
                }
                #[cfg(unix)]
                File::open(path.parent().ok_or(UNSAFE)?)
                    .and_then(|parent| parent.sync_all())
                    .map_err(io_error)?;
                fs::symlink_metadata(&path).map_err(io_error)?
            }
            Err(e) => return Err(io_error(e)),
        };
        if !info.is_dir() || linked(&info) {
            return Err(UNSAFE.into());
        }
        #[cfg(unix)]
        {
            let file = open(&path).map_err(io_error)?;
            // Pin each component on Linux, including the directory used for
            // staging and publication. Never re-resolve a mutable ancestor.
            #[cfg(target_os = "linux")]
            {
                use std::os::fd::AsRawFd;
                path = PathBuf::from(format!("/proc/self/fd/{}", file.as_raw_fd()));
            }
            handle = Some(file);
        }
    }
    #[cfg(unix)]
    let file = {
        let file = handle.ok_or(UNSAFE)?;
        let info = file.metadata().map_err(io_error)?;
        if !info.is_dir() || info.mode() & 0o077 != 0 {
            return Err(UNSAFE.into());
        }
        // Keep quota admission and sequence allocation in the same lease.
        file.try_lock().map_err(|error| match error {
            fs::TryLockError::WouldBlock => "profile archive in use".to_owned(),
            fs::TryLockError::Error(error) => io_error(error),
        })?;
        file
    };
    Ok(Some(Directory {
        path,
        #[cfg(unix)]
        file,
    }))
}

#[derive(Default)]
struct Inventory {
    last: u64,
    bytes: u64,
    files: usize,
}

fn name(sequence: u64) -> String {
    format!("profile-{sequence:020}.json.zst")
}

fn segment_serial(file_name: &OsStr, len: u64) -> Result<Option<u64>, String> {
    let Some(tail) = file_name.to_str().and_then(|s| s.strip_prefix("profile-")) else {
        return Ok(None);
    };
    let serial = tail.strip_suffix(".json.zst").ok_or(CORRUPT)?;
    if serial.len() != 20 || !serial.bytes().all(|b| b.is_ascii_digit()) {
        return Err(CORRUPT.into());
    }
    let serial = serial.parse::<u64>().map_err(|_| CORRUPT)?;
    if serial == 0 || len == 0 || len > zstd_safe::compress_bound(MAX_JSON) as u64 {
        return Err(CORRUPT.into());
    }
    Ok(Some(serial))
}

fn inventory(root: &Path) -> Result<Inventory, String> {
    let mut result = Inventory::default();
    for entry in fs::read_dir(root).map_err(io_error)? {
        let entry = entry.map_err(io_error)?;
        let info = entry.metadata().map_err(io_error)?;
        if !info.is_file() || linked(&info) {
            return Err(UNSAFE.into());
        }
        // Count abandoned staging files and unrelated files too, but never
        // open them. Only our canonical numeric segment names are readable.
        result.files += 1;
        if result.files > MAX_FILES || info.len() > MAX_BYTES - result.bytes {
            return Err(FULL.into());
        }
        result.bytes += info.len();
        if let Some(serial) = segment_serial(&entry.file_name(), info.len())? {
            result.last = result.last.max(serial);
        }
    }
    Ok(result)
}

#[derive(Debug)]
pub(super) struct Header {
    pub(super) id: u64,
    started_unix_ms: u64,
    pub(super) elapsed_ms: u64,
    pub(super) complete: bool,
    pub(super) options: super::Options,
    pub(super) saved: u64,
}

fn header(json: &[u8]) -> Result<Header, String> {
    if json.len() > MAX_JSON {
        return Err("profile report exceeds 8 MiB".into());
    }
    let text = std::str::from_utf8(json).map_err(|_| CORRUPT)?;
    if !text.trim_start().starts_with('{') {
        return Err(CORRUPT.into());
    }
    report::parse(text).ok_or_else(|| CORRUPT.into())
}

fn validated_header(json: &[u8], started_unix_ms: u64, elapsed_ms: u64) -> Result<Header, String> {
    let report = header(json)?;
    if (report.started_unix_ms, report.elapsed_ms) != (started_unix_ms, elapsed_ms) {
        return Err(CORRUPT.into());
    }
    Ok(report)
}

#[cfg(test)]
pub(super) fn save(
    root: &Path,
    started_unix_ms: u64,
    elapsed_ms: u64,
    json: &[u8],
) -> Result<(), String> {
    validated_header(json, started_unix_ms, elapsed_ms)?;
    let dir = directory(root, true)?.ok_or(UNSAFE)?;
    dir.save(json)
}

#[cfg(test)]
pub(super) fn latest(root: &Path) -> Result<Option<(Header, Bytes)>, String> {
    let Some(dir) = directory(root, false)? else {
        return Ok(None);
    };
    dir.latest()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    const SNAPSHOT: &[u8] = br#"{"id":7,"started_unix_ms":5,"elapsed_ms":30,"complete":false,
        "options":{"min_tick_ms":0},"saved":1,"health":{"tps":20},"cpu_gap_us":0,
        "cpu":{"notes":[],"rows":[{"thread":"worker #1","stack":["run","leaf"],"weight":7,"calls":7}]}}"#;
    const FINAL: &[u8] = br#"{"id":7,"started_unix_ms":5,"elapsed_ms":30,"complete":true,
        "options":{"min_tick_ms":0},"saved":2,"health":{"tps":0,"rss_bytes":null},"cpu_gap_us":5,
        "cpu":null,"wall":{"notes":[],"rows":[],"ticks":0}}"#;

    #[test]
    fn same_millisecond_stop_survives_restart_and_interrupted_write() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("profiles");
        assert!(latest(&root).unwrap().is_none());
        assert!(!root.exists());
        save(&root, 5, 30, SNAPSHOT).unwrap();
        assert_eq!(latest(&root).unwrap().unwrap().1, SNAPSHOT);
        let first = fs::read(root.join(name(1))).unwrap();
        save(&root, 5, 30, FINAL).unwrap();
        fs::write(root.join(".tmpABCD"), b"interrupted").unwrap();
        assert_eq!(latest(&root).unwrap().unwrap().1, FINAL);
        assert_eq!(fs::read(root.join(name(1))).unwrap(), first);
        assert_eq!(zstd::decode_all(first.as_slice()).unwrap(), SNAPSHOT);
        #[cfg(unix)]
        {
            assert_eq!(root.metadata().unwrap().mode() & 0o077, 0);
            assert_eq!(root.join(name(1)).metadata().unwrap().mode() & 0o077, 0);
        }
    }

    fn indexed() -> Value {
        let mut report: Value = serde_json::from_slice(FINAL).unwrap();
        report["cpu"] = json!({
            "encoding":"indexed-v1","threads":["worker #1"],"frames":["run","a\"b"],
            "rows":[{"thread":0.0,"stack":[0,1.0,0],"weight":7,"calls":7}],
            "notes":["sample counts"], "lost":null, "excluded_bytes":0
        });
        report
    }

    // Reject before opening a new segment, and independently on restart if
    // the very same bytes arrive from a damaged or replaced last segment.
    fn reject(bytes: &[u8]) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("profiles");
        assert_eq!(save(&root, 5, 30, bytes).unwrap_err(), CORRUPT);
        assert!(!root.exists());
        save(&root, 5, 30, SNAPSHOT).unwrap();
        fs::write(root.join(name(2)), zstd::bulk::compress(bytes, 1).unwrap()).unwrap();
        assert_eq!(latest(&root).unwrap_err(), CORRUPT);
    }

    #[test]
    fn rejects_malformed_reports_before_publication_and_on_restart() {
        let plain: Value = serde_json::from_slice(SNAPSHOT).unwrap();
        let mut wall = plain.clone();
        wall["wall"] = wall["cpu"].take();
        let indexed = indexed();
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("profiles");
        for report in [&plain, &wall, &indexed] {
            let bytes = serde_json::to_vec(report).unwrap();
            save(&root, 5, 30, &bytes).unwrap();
            assert_eq!(latest(&root).unwrap().unwrap().1, bytes);
            let series = if report["cpu"].is_null() {
                "wall"
            } else {
                "cpu"
            };
            for (key, value) in [
                ("weight", json!(-1)),
                ("weight", json!("1")),
                ("calls", json!(0.5)),
                ("calls", json!(9_007_199_254_740_992_u64)),
                ("stack", json!(vec![0; 257])),
            ] {
                let mut invalid = report.clone();
                invalid[series]["rows"][0][key] = value;
                reject(&serde_json::to_vec(&invalid).unwrap());
            }
            let mut missing = report.clone();
            missing[series]["rows"][0]
                .as_object_mut()
                .unwrap()
                .remove("weight");
            reject(&serde_json::to_vec(&missing).unwrap());
            for (key, value) in [
                ("encoding", Value::Null),
                ("threads", Value::Null),
                ("frames", Value::Null),
                ("notes", json!(vec!["n"; 65])),
                ("notes", json!(["x".repeat(513)])),
                ("samples", json!(-1)),
            ] {
                let mut invalid = report.clone();
                invalid[series][key] = value;
                reject(&serde_json::to_vec(&invalid).unwrap());
            }
        }
        let mut invalid = wall.clone();
        invalid["cpu_error"] = json!("x".repeat(513));
        reject(&serde_json::to_vec(&invalid).unwrap());
        for (base, key, value) in [
            (&indexed, "/cpu/frames", json!(["run", "run"])),
            (&indexed, "/cpu/threads", json!([])),
            (&indexed, "/cpu/rows/0/thread", json!("0")),
            (&indexed, "/cpu/rows/0/thread", json!(1)),
            (&indexed, "/cpu/rows/0/stack/0", json!(-1)),
            (&indexed, "/cpu/rows/0/stack/1", json!(2)),
            (&indexed, "/cpu/rows/0/stack/2", json!(0.5)),
            (&indexed, "/cpu/encoding", json!("unknown")),
            (&indexed, "/wall", indexed["cpu"].clone()),
            (&plain, "/cpu", Value::Null),
            (&plain, "/cpu/rows/0/thread", json!("x".repeat(513))),
            (&wall, "/wall/rows/0/stack", json!(["𝄞".repeat(257)])),
            (&wall, "/wall/rows/0", json!(["thread", [], 1, 1])),
            (&wall, "/health", json!({})),
            (&wall, "/health", json!({"tps":20,"tick":"x"})),
            (&wall, "/cpu_gap_us", Value::Null),
            (&wall, "/id", json!(9_007_199_254_740_992_u64)),
        ] {
            let mut invalid = base.clone();
            *invalid.pointer_mut(key).unwrap() = value;
            reject(&serde_json::to_vec(&invalid).unwrap());
        }
    }

    #[test]
    fn combines_wall_and_cpu_limits_by_name_and_stack_depth() {
        let mut report = indexed();
        let row = json!({"thread":0,"stack":vec![1;255],"weight":1,"calls":1});
        let mut rows = vec![row; 286];
        rows.push(json!({"thread":0,"stack":vec![0;159],"weight":1,"calls":1}));
        report["cpu"]["rows"] = json!(rows);
        let wall = json!({"thread":"tick","stack":vec!["frame";12],"weight":1,"calls":1});
        report["wall"]["rows"] = json!(vec![wall; 2048]);
        header(&serde_json::to_vec(&report).unwrap()).unwrap();
        report["wall"]["rows"][0]["stack"]
            .as_array_mut()
            .unwrap()
            .push(json!("extra"));
        reject(&serde_json::to_vec(&report).unwrap());

        let mut report = indexed();
        let mut threads = Vec::new();
        let mut rows = Vec::new();
        for i in 0..4095 {
            threads.push(format!("thread #{i}"));
            rows.push(json!({"thread":i,"stack":[0],"weight":1,"calls":1}));
        }
        report["cpu"]["threads"] = json!(threads);
        report["cpu"]["rows"] = json!(rows);
        report["wall"]["rows"] = json!([
            {"thread":"tick","stack":[],"weight":1,"calls":1},
            {"thread":"thread #0","stack":[],"weight":1,"calls":1}
        ]);
        header(&serde_json::to_vec(&report).unwrap()).unwrap();
        report["wall"]["rows"][1]["thread"] = json!("other");
        reject(&serde_json::to_vec(&report).unwrap());
    }

    #[test]
    fn both_cpu_encodings_and_combined_report_have_separate_byte_limits() {
        use crate::dashboard::cpu::CPU_BYTES;

        let plain: Value = serde_json::from_slice(SNAPSHOT).unwrap();
        for mut report in [plain, indexed()] {
            let cpu = report["cpu"].take().to_string();
            let prefix = report.to_string();
            let doc = |len| {
                let padding = " ".repeat(len - cpu.len());
                let padded = format!("{{{padding}{}", &cpu[1..]);
                prefix.replace("\"cpu\":null", &format!("\"cpu\":{padded}"))
            };
            header(doc(CPU_BYTES).as_bytes()).unwrap();
            reject(doc(CPU_BYTES + 1).as_bytes());
        }
        let mut bytes = FINAL.to_vec();
        bytes.resize(MAX_JSON, b' ');
        header(&bytes).unwrap();
        bytes.push(b' ');
        assert_eq!(header(&bytes).unwrap_err(), "profile report exceeds 8 MiB");
    }

    #[test]
    fn corrupt_latest_never_falls_back_or_echoes_contents() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("profiles");
        save(&root, 5, 30, SNAPSHOT).unwrap();
        save(&root, 5, 30, FINAL).unwrap();
        let last = root.join(name(2));
        let mut frame = fs::read(&last).unwrap();
        *frame.last_mut().unwrap() ^= 1;
        fs::write(&last, frame).unwrap();
        assert_eq!(latest(&root).unwrap_err(), CORRUPT);
        for (key, invalid) in [
            ("id", "local-secret"),
            ("options", "private-options"),
            ("saved", "private-count"),
            ("elapsed_ms", "-1"),
            ("started_unix_ms", "5"),
            ("complete", "true"),
            ("health", "{}"),
        ] {
            let mut report: serde_json::Value = serde_json::from_slice(FINAL).unwrap();
            report[key] = invalid.into();
            let json = serde_json::to_vec(&report).unwrap();
            fs::write(&last, zstd::bulk::compress(&json, 9).unwrap()).unwrap();
            assert_eq!(latest(&root).unwrap_err(), CORRUPT);
        }
    }

    #[test]
    fn full_archive_keeps_existing_bytes_and_rejects_partial_overflow() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("profiles");
        save(&root, 5, 30, SNAPSHOT).unwrap();
        let size = root.join(name(1)).metadata().unwrap().len();
        let partial = File::create(root.join(".tmpold")).unwrap();
        partial.set_len(MAX_BYTES - size - 1).unwrap();
        assert_eq!(save(&root, 5, 30, FINAL).unwrap_err(), FULL);
        assert_eq!(latest(&root).unwrap().unwrap().1, SNAPSHOT);
        assert_eq!(partial.metadata().unwrap().len(), MAX_BYTES - size - 1);
        assert_eq!(fs::read_dir(&root).unwrap().count(), 2);
    }

    #[test]
    fn file_count_limit_counts_all_files_and_preserves_reports() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("profiles");
        save(&root, 5, 30, SNAPSHOT).unwrap();
        let first = fs::read(root.join(name(1))).unwrap();
        fs::write(root.join(".tmpInterrupted"), b"staging bytes").unwrap();
        for i in 0..16_381 {
            fs::write(root.join(format!("unrelated-{i:05}")), b"other bytes").unwrap();
        }
        assert_eq!(fs::read_dir(&root).unwrap().count(), 16_383);

        save(&root, 5, 30, FINAL).unwrap();
        assert_eq!(fs::read_dir(&root).unwrap().count(), 16_384);
        let second = fs::read(root.join(name(2))).unwrap();
        assert_eq!(save(&root, 5, 30, SNAPSHOT).unwrap_err(), FULL);
        assert_eq!(fs::read_dir(&root).unwrap().count(), 16_384);

        assert_eq!(fs::read(root.join(name(1))).unwrap(), first);
        assert_eq!(fs::read(root.join(name(2))).unwrap(), second);
        assert_eq!(
            fs::read(root.join(".tmpInterrupted")).unwrap(),
            b"staging bytes"
        );
        for i in 0..16_381 {
            assert_eq!(
                fs::read(root.join(format!("unrelated-{i:05}"))).unwrap(),
                b"other bytes"
            );
        }
        assert_eq!(zstd::decode_all(first.as_slice()).unwrap(), SNAPSHOT);
        assert_eq!(zstd::decode_all(second.as_slice()).unwrap(), FINAL);
        assert_eq!(latest(&root).unwrap().unwrap().1, FINAL);
    }

    #[cfg(unix)]
    #[test]
    fn rejects_linked_directory_or_report_without_changing_target() {
        use std::os::unix::fs::symlink;
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("profiles");
        save(&root, 5, 30, SNAPSHOT).unwrap();
        let alias = temp.path().join("alias");
        symlink(&root, &alias).unwrap();
        assert_eq!(latest(&alias).unwrap_err(), UNSAFE);
        assert_eq!(
            save(&alias.join("nested"), 5, 30, FINAL).unwrap_err(),
            UNSAFE
        );
        assert!(!root.join("nested").exists());
        let other = temp.path().join("private");
        fs::write(&other, b"secret").unwrap();
        symlink(&other, root.join(name(2))).unwrap();
        assert_eq!(latest(&root).unwrap_err(), UNSAFE);
        assert_eq!(save(&root, 5, 30, FINAL).unwrap_err(), UNSAFE);
        assert_eq!(fs::read(other).unwrap(), b"secret");
    }
}
