#![cfg(unix)]

use super::super::{Archive, MAX_BYTES, latest, name, save};
use super::*;
use serde_json::Value;
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

const SNAPSHOT: &[u8] = br#"{"id":7,"started_unix_ms":5,"elapsed_ms":30,"complete":false,
    "options":{"min_tick_ms":0},"saved":1,"health":{"tps":20},"cpu_gap_us":0,
    "cpu":{"notes":[],"rows":[{"thread":"worker #1","stack":["run","leaf"],"weight":7,"calls":7}]}}"#;
const FINAL: &[u8] = br#"{"id":7,"started_unix_ms":5,"elapsed_ms":30,"complete":true,
    "options":{"min_tick_ms":0},"saved":2,"health":{"tps":0,"rss_bytes":null},"cpu_gap_us":5,
    "cpu":null,"wall":{"notes":[],"rows":[],"ticks":0}}"#;

fn read_all(root: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut map = BTreeMap::new();
    for entry in fs::read_dir(root).unwrap() {
        let entry = entry.unwrap();
        map.insert(
            entry.file_name().into_string().unwrap(),
            fs::read(entry.path()).unwrap(),
        );
    }
    map
}

#[test]
fn export_and_retire_verify_preserve_and_release_explicitly() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("profiles");
    save(&root, 5, 30, SNAPSHOT).unwrap();
    save(&root, 5, 30, FINAL).unwrap();
    fs::write(root.join(".tmpInterrupted"), b"staging bytes").unwrap();
    let original = read_all(&root);
    let total: u64 = original.values().map(|bytes| bytes.len() as u64).sum();

    let export = dir.path().join("export");
    let receipt = dir.path().join("receipt.json");
    let exported = super::export(&root, &export, &receipt).unwrap();
    assert_eq!(exported.files, original.len());
    assert_eq!(exported.bytes, total);
    assert_eq!(read_all(&export), original);
    assert_eq!(read_all(&root), original);
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        assert_eq!(fs::metadata(&export).unwrap().mode() & 0o077, 0);
    }
    let receipt_json: Value = serde_json::from_slice(&fs::read(&receipt).unwrap()).unwrap();
    assert_eq!(receipt_json["schema"], SCHEMA);
    assert_eq!(receipt_json["files"], original.len());
    assert_eq!(receipt_json["bytes"], total);
    assert_eq!(
        receipt_json["entries"].as_array().unwrap().len(),
        original.len()
    );
    assert_eq!(
        receipt_json["entries"][1]["name"],
        name(1),
        "entries are sorted by name and carry the SHA-256 manifest"
    );
    let (sha, identity) =
        super::file_sha256(&root, &name(2), original[&name(2)].len() as u64).unwrap();
    assert_eq!(receipt_json["entries"][2]["sha256"], sha);

    fs::write(export.join(".extra"), b"extra").unwrap();
    assert_eq!(
        super::verify_completed(&export, &exported.entries, COPY_BAD).unwrap_err(),
        COPY_BAD,
        "the completed export must retain the verified inventory"
    );
    fs::remove_file(export.join(".extra")).unwrap();

    let replaced = dir.path().join("replaced");
    fs::rename(root.join(name(2)), &replaced).unwrap();
    fs::write(root.join(name(2)), &original[&name(2)]).unwrap();
    assert_eq!(
        super::check_identity(&root.join(name(2)), identity, SOURCE_CHANGED).unwrap_err(),
        SOURCE_CHANGED,
        "deletion must bind to the verified file identity"
    );
    fs::remove_file(root.join(name(2))).unwrap();
    fs::rename(&replaced, root.join(name(2))).unwrap();

    let live_export = Archive::open(&export, false).unwrap().unwrap();
    assert!(
        super::retire(&root, &export, &receipt, true)
            .unwrap_err()
            .contains("in use")
    );
    assert_eq!(read_all(&root), original);
    drop(live_export);

    assert!(
        super::retire(&root, &export, &receipt, false)
            .unwrap_err()
            .contains("release")
    );
    assert_eq!(read_all(&root), original);

    let mut tampered = fs::read(export.join(name(2))).unwrap();
    tampered[0] ^= 0xff;
    fs::write(export.join(name(2)), &tampered).unwrap();
    assert_eq!(
        super::retire(&root, &export, &receipt, true).unwrap_err(),
        COPY_BAD,
        "same-length export tampering must fail SHA-256 verification"
    );
    assert_eq!(read_all(&root), original);
    fs::write(export.join(name(2)), &original[&name(2)]).unwrap();

    fs::write(export.join(".extra"), b"extra").unwrap();
    assert!(super::retire(&root, &export, &receipt, true).is_err());
    assert_eq!(read_all(&root), original);
    fs::remove_file(export.join(".extra")).unwrap();

    fs::write(root.join(".tmpInterrupted"), b"staging byte!").unwrap();
    let changed_source = read_all(&root);
    assert_eq!(
        super::retire(&root, &export, &receipt, true).unwrap_err(),
        SOURCE_CHANGED,
        "same-length source tampering must fail SHA-256 verification"
    );
    assert_eq!(
        read_all(&root),
        changed_source,
        "a rejected retirement deletes nothing from the source"
    );
    fs::write(root.join(".tmpInterrupted"), &original[".tmpInterrupted"]).unwrap();

    let retired = super::retire(&root, &export, &receipt, true).unwrap();
    assert_eq!(retired.files, original.len());
    assert_eq!(retired.bytes, total);
    assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
    assert_eq!(read_all(&export), original);
    assert!(latest(&root).unwrap().is_none());

    save(&root, 5, 30, SNAPSHOT).unwrap();
    assert!(root.join(name(1)).is_file());
    assert_eq!(latest(&root).unwrap().unwrap().1, SNAPSHOT);
}

#[test]
fn retirement_resumes_after_first_removal_and_rejects_source_changes() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("profiles");
    save(&root, 5, 30, SNAPSHOT).unwrap();
    save(&root, 5, 30, FINAL).unwrap();
    fs::write(root.join(".tmpInterrupted"), b"staging bytes").unwrap();
    let original = read_all(&root);
    let export = dir.path().join("export");
    let receipt = dir.path().join("receipt.json");
    super::export(&root, &export, &receipt).unwrap();
    let verified =
        super::verify_source_present(&root, &super::read_receipt(&receipt).unwrap().entries)
            .unwrap();

    let removed = verified[0].0.clone();
    let remaining_bytes: u64 = original
        .iter()
        .filter(|(name, _)| **name != removed)
        .map(|(_, bytes)| bytes.len() as u64)
        .sum();
    super::remove_verified(&root, &verified[..1]).unwrap();
    assert_eq!(read_all(&root).len(), original.len() - 1);
    assert_eq!(read_all(&export), original);

    fs::write(root.join(".unexpected"), b"x").unwrap();
    let partial = read_all(&root);
    assert_eq!(
        super::retire(&root, &export, &receipt, true).unwrap_err(),
        SOURCE_CHANGED
    );
    assert_eq!(read_all(&root), partial);
    assert_eq!(read_all(&export), original);
    fs::remove_file(root.join(".unexpected")).unwrap();

    let retired = super::retire(&root, &export, &receipt, true).unwrap();
    assert_eq!(retired.files, original.len() - 1);
    assert_eq!(retired.bytes, remaining_bytes);
    assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
    assert_eq!(read_all(&export), original);
    let repeated = super::retire(&root, &export, &receipt, true).unwrap();
    assert_eq!(repeated.files, 0);
    assert_eq!(repeated.bytes, 0);
    assert_eq!(read_all(&root).len(), 0);
    assert_eq!(read_all(&export), original);
}

#[test]
fn export_refuses_a_live_archive_unsafe_paths_and_over_bound_sources() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("profiles");
    save(&root, 5, 30, SNAPSHOT).unwrap();
    let original = read_all(&root);

    let live = Archive::open(&root, true).unwrap().unwrap();
    let export = dir.path().join("export");
    let receipt = dir.path().join("receipt.json");
    assert!(
        super::export(&root, &export, &receipt)
            .unwrap_err()
            .contains("in use")
    );
    drop(live);

    fs::create_dir(&export).unwrap();
    assert!(
        super::export(&root, &export, &receipt)
            .unwrap_err()
            .contains("already exists")
    );
    fs::remove_dir(&export).unwrap();

    assert!(
        super::export(&root, &root.join("inside"), &receipt)
            .unwrap_err()
            .contains("outside")
    );
    assert!(!root.join("inside").exists());
    let second_export = dir.path().join("second-export");
    assert!(
        super::export(&root, &second_export, &root.join("receipt.json"))
            .unwrap_err()
            .contains("outside")
    );
    assert!(!second_export.exists());
    assert_eq!(read_all(&root), original);

    fs::write(root.join("profile-1.json.zst"), b"malformed").unwrap();
    assert_eq!(
        super::export(&root, &second_export, &receipt).unwrap_err(),
        CORRUPT
    );
    assert!(!second_export.exists());
    fs::remove_file(root.join("profile-1.json.zst")).unwrap();

    let bounded = dir.path().join("bounded");
    drop(Archive::open(&bounded, true).unwrap().unwrap());
    let sparse = bounded.join(".tmpboundary");
    let file = fs::File::create(&sparse).unwrap();
    file.set_len(MAX_BYTES).unwrap();
    let archive = Archive::open(&bounded, false).unwrap().unwrap();
    assert_eq!(read_entries(&archive.dir.path, true).unwrap().1, MAX_BYTES);
    drop(archive);
    file.set_len(MAX_BYTES + 1).unwrap();
    assert_eq!(
        super::export(&bounded, &dir.path().join("bounded-export"), &receipt).unwrap_err(),
        FULL
    );
    assert!(!dir.path().join("bounded-export").exists());
    assert_eq!(fs::symlink_metadata(&sparse).unwrap().len(), MAX_BYTES + 1);
}
