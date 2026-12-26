//! Offline copy and explicit retirement of operator profile archives.
//!
//! The live server holds the archive directory lease for its whole lifetime.
//! Export verifies a copy of every bounded archive entry without touching the
//! source. Retirement requires that verified receipt plus explicit operator
//! confirmation that consumers have released the archive.

use super::{
    Archive, CORRUPT, FULL, MAX_BYTES, MAX_FILES, UNSAFE, io_error, linked, open, segment_serial,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::ffi::OsStr;
use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::path::{Component, Path, PathBuf};

const SCHEMA: &str = "krasnokamen.profile-export.v1";
const PATH_BAD: &str = "profile archive paths must be valid UTF-8";
const MAX_RECEIPT_BYTES: u64 = 64 << 20;
const EXPORT_DIR: &str =
    "profile archive export requires a new private directory outside the archive";
const RECEIPT_PATH: &str =
    "profile export receipt must remain outside the archive and export directory";
const RECEIPT_EXISTS: &str = "profile export receipt already exists";
const NAME_BAD: &str = "profile archive contains a file name unsafe for export";
const RELEASE: &str = "profile archive retirement requires explicit consumer release confirmation";
const RECEIPT_BAD: &str = "invalid profile export receipt";
const RECEIPT_ENCODE: &str = "failed to encode profile export receipt";
const COPY_BAD: &str = "profile archive copy verification failed";
const SOURCE_CHANGED: &str = "profile archive changed since export";
const PLATFORM: &str = "profile archive export and retirement require Unix";

#[cfg(unix)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct FileIdentity {
    dev: u64,
    ino: u64,
    len: u64,
    mtime: i64,
    mtime_nsec: i64,
    ctime: i64,
    ctime_nsec: i64,
}

#[cfg(not(unix))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct FileIdentity;

fn file_identity(info: &fs::Metadata) -> FileIdentity {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        FileIdentity {
            dev: info.dev(),
            ino: info.ino(),
            len: info.len(),
            mtime: info.mtime(),
            mtime_nsec: info.mtime_nsec(),
            ctime: info.ctime(),
            ctime_nsec: info.ctime_nsec(),
        }
    }
    #[cfg(not(unix))]
    {
        let _ = info;
        FileIdentity
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct ExportReceipt {
    schema: String,
    source: String,
    export: String,
    pub(crate) files: usize,
    pub(crate) bytes: u64,
    entries: Vec<ExportEntry>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
struct ExportEntry {
    name: String,
    bytes: u64,
    sha256: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct RetireOutcome {
    pub(crate) files: usize,
    pub(crate) bytes: u64,
}

fn text(path: &Path) -> Result<String, String> {
    path.to_str()
        .map(str::to_owned)
        .ok_or_else(|| PATH_BAD.to_owned())
}

fn normal_name(name: &OsStr) -> bool {
    let mut components = Path::new(name).components();
    matches!(
        (components.next(), components.next()),
        (Some(Component::Normal(_)), None)
    )
}

fn resolved_child(path: &Path) -> Result<PathBuf, String> {
    let absolute = std::path::absolute(path).map_err(io_error)?;
    let name = absolute.file_name().ok_or(EXPORT_DIR)?;
    if !normal_name(name) {
        return Err(EXPORT_DIR.into());
    }
    let parent = absolute.parent().ok_or(EXPORT_DIR)?;
    let parent = fs::canonicalize(parent).map_err(io_error)?;
    Ok(parent.join(name))
}

fn outside(first: &Path, second: &Path) -> bool {
    !first.starts_with(second) && !second.starts_with(first)
}

fn read_entries(root: &Path, canonical_names: bool) -> Result<(Vec<(String, u64)>, u64), String> {
    let mut entries = Vec::new();
    let mut bytes = 0u64;
    for entry in fs::read_dir(root).map_err(io_error)? {
        let entry = entry.map_err(io_error)?;
        let info = fs::symlink_metadata(entry.path()).map_err(io_error)?;
        if !info.is_file() || linked(&info) {
            return Err(UNSAFE.into());
        }
        let files = entries.len() + 1;
        if files > MAX_FILES || info.len() > MAX_BYTES - bytes {
            return Err(FULL.into());
        }
        bytes += info.len();
        let name = entry
            .file_name()
            .into_string()
            .map_err(|_| NAME_BAD.to_owned())?;
        if !normal_name(OsStr::new(&name)) {
            return Err(NAME_BAD.into());
        }
        if canonical_names {
            let _ = segment_serial(OsStr::new(&name), info.len())?;
        }
        entries.push((name, info.len()));
    }
    entries.sort_by(|left, right| left.0.cmp(&right.0));
    Ok((entries, bytes))
}

fn sync_directory(path: &Path) -> Result<(), String> {
    #[cfg(unix)]
    {
        let dir = open(path).map_err(io_error)?;
        dir.sync_all().map_err(io_error)?;
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

fn copy_verified(
    source_dir: &Path,
    export_dir: &Path,
    name: &str,
    expected_len: u64,
) -> Result<String, String> {
    let mut source = open(&source_dir.join(name)).map_err(io_error)?;
    let info = source.metadata().map_err(io_error)?;
    if !info.is_file() || linked(&info) || info.len() != expected_len {
        return Err(SOURCE_CHANGED.into());
    }
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut output = options.open(export_dir.join(name)).map_err(io_error)?;
    let mut source_hash = Sha256::new();
    let mut buffer = [0u8; 64 << 10];
    let mut bytes = 0u64;
    loop {
        let read = source.read(&mut buffer).map_err(io_error)?;
        if read == 0 {
            break;
        }
        bytes = bytes.saturating_add(read as u64);
        if bytes > expected_len {
            return Err(SOURCE_CHANGED.into());
        }
        source_hash.update(&buffer[..read]);
        output.write_all(&buffer[..read]).map_err(io_error)?;
    }
    if bytes != expected_len {
        return Err(SOURCE_CHANGED.into());
    }
    if bytes != 0 {
        output.sync_all().map_err(io_error)?;
    }
    drop(output);

    let mut export = open(&export_dir.join(name)).map_err(io_error)?;
    let export_info = export.metadata().map_err(io_error)?;
    if !export_info.is_file() || linked(&export_info) || export_info.len() != expected_len {
        return Err(COPY_BAD.into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if export_info.mode() & 0o077 != 0 {
            return Err(UNSAFE.into());
        }
    }
    let mut export_hash = Sha256::new();
    let mut export_bytes = 0u64;
    loop {
        let read = export.read(&mut buffer).map_err(io_error)?;
        if read == 0 {
            break;
        }
        export_bytes = export_bytes.saturating_add(read as u64);
        if export_bytes > expected_len {
            return Err(COPY_BAD.into());
        }
        export_hash.update(&buffer[..read]);
    }
    if export_bytes != expected_len {
        return Err(COPY_BAD.into());
    }
    let source_hash = format!("{:x}", source_hash.finalize());
    let export_hash = format!("{:x}", export_hash.finalize());
    if source_hash != export_hash {
        return Err(COPY_BAD.into());
    }
    Ok(source_hash)
}

fn write_receipt(path: &Path, receipt: &ExportReceipt) -> Result<(), String> {
    let bytes = serde_json::to_vec_pretty(receipt).map_err(|_| RECEIPT_ENCODE.to_owned())?;
    if bytes.len() as u64 + 1 > MAX_RECEIPT_BYTES {
        return Err(RECEIPT_ENCODE.into());
    }
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path).map_err(io_error)?;
    file.write_all(&bytes).map_err(io_error)?;
    file.write_all(b"\n").map_err(io_error)?;
    file.sync_all().map_err(io_error)?;
    let info = file.metadata().map_err(io_error)?;
    if !info.is_file() || linked(&info) {
        return Err(UNSAFE.into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if info.mode() & 0o077 != 0 {
            return Err(UNSAFE.into());
        }
    }
    Ok(())
}

fn read_receipt(path: &Path) -> Result<ExportReceipt, String> {
    let file = open(path).map_err(io_error)?;
    let info = file.metadata().map_err(io_error)?;
    if !info.is_file() || linked(&info) || info.len() > MAX_RECEIPT_BYTES {
        return Err(RECEIPT_BAD.into());
    }
    let mut bytes = Vec::with_capacity(info.len() as usize);
    file.take(MAX_RECEIPT_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(io_error)?;
    if bytes.len() as u64 != info.len() {
        return Err(RECEIPT_BAD.into());
    }
    serde_json::from_slice(&bytes).map_err(|_| RECEIPT_BAD.into())
}

fn file_sha256(
    root: &Path,
    name: &str,
    expected_len: u64,
) -> Result<(String, FileIdentity), String> {
    let mut file = open(&root.join(name)).map_err(io_error)?;
    let info = file.metadata().map_err(io_error)?;
    if !info.is_file() || linked(&info) || info.len() != expected_len {
        return Err(CORRUPT.into());
    }
    let identity = file_identity(&info);
    let mut hash = Sha256::new();
    let mut buffer = [0u8; 64 << 10];
    let mut bytes = 0u64;
    loop {
        let read = file.read(&mut buffer).map_err(io_error)?;
        if read == 0 {
            break;
        }
        bytes = bytes.saturating_add(read as u64);
        if bytes > expected_len {
            return Err(CORRUPT.into());
        }
        hash.update(&buffer[..read]);
    }
    let after = file.metadata().map_err(io_error)?;
    if bytes != expected_len
        || !after.is_file()
        || linked(&after)
        || file_identity(&after) != identity
    {
        return Err(CORRUPT.into());
    }
    Ok((format!("{:x}", hash.finalize()), identity))
}

fn verify_completed(
    root: &Path,
    entries: &[ExportEntry],
    mismatch: &str,
) -> Result<Vec<FileIdentity>, String> {
    let (current, _) = read_entries(root, false).map_err(|_| mismatch.to_owned())?;
    if current.len() != entries.len()
        || current
            .iter()
            .zip(entries)
            .any(|((name, bytes), entry)| name != &entry.name || *bytes != entry.bytes)
    {
        return Err(mismatch.into());
    }
    let mut identities = Vec::with_capacity(entries.len());
    for ((name, bytes), entry) in current.iter().zip(entries) {
        let (sha256, identity) =
            file_sha256(root, name, *bytes).map_err(|_| mismatch.to_owned())?;
        if sha256 != entry.sha256 {
            return Err(mismatch.into());
        }
        identities.push(identity);
    }
    for ((name, _), identity) in current.iter().zip(&identities) {
        check_identity(&root.join(name), *identity, mismatch)?;
    }
    Ok(identities)
}

fn check_identity(path: &Path, identity: FileIdentity, error: &str) -> Result<(), String> {
    let info = fs::symlink_metadata(path).map_err(|_| error.to_owned())?;
    if !info.is_file() || linked(&info) || file_identity(&info) != identity {
        return Err(error.into());
    }
    Ok(())
}

fn source_indices(
    source_entries: &[(String, u64)],
    entries: &[ExportEntry],
) -> Result<Vec<usize>, String> {
    let mut indices = Vec::with_capacity(source_entries.len());
    let mut next = 0usize;
    for (name, bytes) in source_entries {
        while next < entries.len() && entries[next].name.as_str() < name.as_str() {
            next += 1;
        }
        let Some(entry) = entries.get(next) else {
            return Err(SOURCE_CHANGED.into());
        };
        if entry.name != *name || entry.bytes != *bytes {
            return Err(SOURCE_CHANGED.into());
        }
        indices.push(next);
        next += 1;
    }
    Ok(indices)
}

fn verify_source_present(
    root: &Path,
    entries: &[ExportEntry],
) -> Result<Vec<(String, u64, FileIdentity)>, String> {
    let (current, _) = read_entries(root, false)?;
    let indices = source_indices(&current, entries)?;
    let mut verified = Vec::with_capacity(current.len());
    for ((name, bytes), index) in current.iter().zip(indices) {
        let (sha256, identity) = file_sha256(root, name, *bytes)?;
        if sha256 != entries[index].sha256 {
            return Err(SOURCE_CHANGED.into());
        }
        verified.push((name.clone(), *bytes, identity));
    }
    for (name, _, identity) in &verified {
        check_identity(&root.join(name), *identity, SOURCE_CHANGED)?;
    }
    Ok(verified)
}

fn remove_verified(root: &Path, verified: &[(String, u64, FileIdentity)]) -> Result<(), String> {
    for (name, _, identity) in verified {
        check_identity(&root.join(name), *identity, SOURCE_CHANGED)?;
        fs::remove_file(root.join(name)).map_err(io_error)?;
    }
    Ok(())
}

fn validate_receipt(
    receipt: &ExportReceipt,
    source: &Path,
    export: &Path,
    export_entries: &[(String, u64)],
    export_bytes: u64,
) -> Result<(), String> {
    if receipt.schema != SCHEMA
        || receipt.source != text(source)?
        || receipt.export != text(export)?
        || receipt.files != receipt.entries.len()
        || receipt.bytes != export_bytes
        || receipt.entries.len() > MAX_FILES
    {
        return Err(RECEIPT_BAD.into());
    }
    let mut previous: Option<&str> = None;
    for entry in &receipt.entries {
        if !normal_name(OsStr::new(&entry.name))
            || entry.sha256.len() != 64
            || !entry.sha256.bytes().all(|byte| byte.is_ascii_hexdigit())
            || entry.sha256.bytes().any(|byte| byte.is_ascii_uppercase())
            || previous.is_some_and(|last| last >= entry.name.as_str())
        {
            return Err(RECEIPT_BAD.into());
        }
        previous = Some(&entry.name);
    }
    if export_entries.len() != receipt.entries.len()
        || export_entries
            .iter()
            .zip(&receipt.entries)
            .any(|((name, bytes), entry)| *name != entry.name || *bytes != entry.bytes)
    {
        return Err(COPY_BAD.into());
    }
    Ok(())
}

/// Copy and SHA-256 verify every source entry into a new private directory.
/// The source remains open and locked, untouched, until the verified receipt
/// exists and the operator separately calls [`retire`].
pub(crate) fn export(
    root: &Path,
    destination: &Path,
    receipt_path: &Path,
) -> Result<ExportReceipt, String> {
    if cfg!(not(unix)) {
        return Err(PLATFORM.into());
    }
    let archive =
        Archive::open(root, false)?.ok_or_else(|| "profile archive not found".to_owned())?;
    let source = fs::canonicalize(&archive.dir.path).map_err(io_error)?;
    let export = resolved_child(destination)?;
    let receipt_path = resolved_child(receipt_path)?;
    if !outside(&source, &export)
        || receipt_path.starts_with(&source)
        || receipt_path.starts_with(&export)
    {
        return Err(EXPORT_DIR.into());
    }
    match fs::symlink_metadata(&export) {
        Ok(_) => return Err("profile export destination already exists".into()),
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(error) => return Err(io_error(error)),
    }
    match fs::symlink_metadata(&receipt_path) {
        Ok(_) => return Err(RECEIPT_EXISTS.into()),
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(error) => return Err(io_error(error)),
    }
    let source_text = text(&source)?;
    let export_text = text(&export)?;
    let (source_entries, source_bytes) = read_entries(&archive.dir.path, true)?;
    let parent = export.parent().ok_or(EXPORT_DIR)?;
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(&export).map_err(io_error)?;
    let export_lease = Archive::open(&export, false)?.ok_or_else(|| UNSAFE.to_owned())?;
    if fs::canonicalize(&export_lease.dir.path).map_err(io_error)? != export {
        return Err(UNSAFE.into());
    }
    sync_directory(parent)?;

    let mut entries = Vec::with_capacity(source_entries.len());
    for (name, bytes) in &source_entries {
        let sha256 = copy_verified(&archive.dir.path, &export_lease.dir.path, name, *bytes)?;
        entries.push(ExportEntry {
            name: name.clone(),
            bytes: *bytes,
            sha256,
        });
    }
    export_lease.dir.sync()?;
    verify_completed(&archive.dir.path, &entries, SOURCE_CHANGED)?;
    verify_completed(&export_lease.dir.path, &entries, COPY_BAD)?;
    let receipt = ExportReceipt {
        schema: SCHEMA.into(),
        source: source_text,
        export: export_text,
        files: entries.len(),
        bytes: source_bytes,
        entries,
    };
    write_receipt(&receipt_path, &receipt)?;
    if let Some(parent) = receipt_path.parent() {
        sync_directory(parent)?;
    }
    Ok(receipt)
}

/// Retire source files only after re-verifying the exact source and export
/// inventories against the receipt and requiring explicit consumer release.
pub(crate) fn retire(
    root: &Path,
    export_dir: &Path,
    receipt_path: &Path,
    confirm_release: bool,
) -> Result<RetireOutcome, String> {
    if cfg!(not(unix)) {
        return Err(PLATFORM.into());
    }
    if !confirm_release {
        return Err(RELEASE.into());
    }
    let archive =
        Archive::open(root, false)?.ok_or_else(|| "profile archive not found".to_owned())?;
    let source = fs::canonicalize(&archive.dir.path).map_err(io_error)?;
    let export_lease =
        Archive::open(export_dir, false)?.ok_or_else(|| "profile archive not found".to_owned())?;
    let export = fs::canonicalize(&export_lease.dir.path).map_err(io_error)?;
    if !outside(&source, &export) {
        return Err(EXPORT_DIR.into());
    }
    let receipt_path = resolved_child(receipt_path)?;
    if receipt_path.starts_with(&source) || receipt_path.starts_with(&export) {
        return Err(RECEIPT_PATH.into());
    }
    let receipt = read_receipt(&receipt_path)?;
    let (export_entries, export_bytes) = read_entries(&export_lease.dir.path, true)?;
    validate_receipt(&receipt, &source, &export, &export_entries, export_bytes)?;
    let export_ids = verify_completed(&export_lease.dir.path, &receipt.entries, COPY_BAD)?;
    let source_verified = verify_source_present(&archive.dir.path, &receipt.entries)?;
    for (entry, identity) in receipt.entries.iter().zip(&export_ids) {
        check_identity(
            &export_lease.dir.path.join(&entry.name),
            *identity,
            COPY_BAD,
        )?;
    }
    for (name, _, identity) in &source_verified {
        check_identity(&archive.dir.path.join(name), *identity, SOURCE_CHANGED)?;
    }
    let files = source_verified.len();
    let bytes = source_verified.iter().map(|(_, bytes, _)| *bytes).sum();
    remove_verified(&archive.dir.path, &source_verified)?;
    archive.dir.sync()?;
    Ok(RetireOutcome { files, bytes })
}

#[cfg(test)]
#[path = "transfer_tests.rs"]
mod tests;
