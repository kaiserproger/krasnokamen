use super::{commit, globals};
use crate::native::{
    NativeDomainRecord, NativeStore,
    fluid_queue::{FluidTickImage, Header},
};
use redb::ReadableTable;
use serde_json::{Value, json};
use std::collections::BTreeMap;

type Records = BTreeMap<String, NativeDomainRecord>;
const NAME: &str = "minecraft:the_nether";
const P0: &str = "fluid_ticks/minecraft:the_nether/0";
const P1: &str = "fluid_ticks/minecraft:the_nether/1";

fn edit(record: &mut NativeDomainRecord, change: impl FnOnce(&mut Value)) {
    let mut value = serde_json::from_slice(&record.payload).unwrap();
    change(&mut value);
    record.payload = serde_json::to_vec(&value).unwrap();
}

fn pages(tick: u64, n: usize) -> Records {
    let mut records = globals(tick);
    let water = mc_data::Identifier::parse("minecraft:flowing_water").unwrap();
    let due: Vec<_> = (0..n)
        .map(|i| FluidTickImage {
            pos: [i as i32 * 16, 60, 0],
            fluid: water.clone(),
            deadline: 2 + i as u64,
            priority: -1,
            sequence: i as u64,
        })
        .collect();
    let covered: Vec<_> = (0..n).map(|i| [i as i32, 0]).collect();
    let header = Header::store(NAME, tick, 7, 50_000, &due, &covered, &mut records).unwrap();
    edit(records.get_mut("checkpoint").unwrap(), |manifest| {
        manifest["dimensions"][NAME]["fluid_ticks"] = json!(header)
    });
    records
}

#[test]
fn fluid_pages_bind_each_ordinal_and_shrink_to_empty_in_one_commit() {
    let dir = tempfile::tempdir().unwrap();
    let store = NativeStore::create(&dir.path().join("state.redb"), [1; 32]).unwrap();
    let mut records = pages(1, 16_385);
    let last = records.remove(P1).unwrap();
    let missing = commit(&store, 1, 0, &records, &[], &[]).unwrap_err();
    assert!(missing.to_string().contains(P1), "{missing}");
    records.insert(P1.into(), records[P0].clone());
    assert!(
        commit(&store, 1, 0, &records, &[], &[])
            .unwrap_err()
            .to_string()
            .contains("ordinal")
    );
    let first = records.insert(P0.into(), last.clone()).unwrap();
    assert!(
        commit(&store, 1, 0, &records, &[], &[])
            .unwrap_err()
            .to_string()
            .contains(P0)
    );
    records.insert(P0.into(), first);
    records.insert(P1.into(), last);
    commit(&store, 1, 0, &records, &[], &[]).unwrap();
    let pinned = store.checkpoint_reader().unwrap();
    for (tick, n) in [(2, 1), (3, 0)] {
        let next = pages(tick, n);
        commit(&store, tick, tick - 1, &next, &[], &[]).unwrap();
        let image = store
            .checkpoint_reader()
            .unwrap()
            .read_checkpoint_metadata()
            .unwrap();
        assert_eq!(image.tick, tick);
        assert_eq!(image.globals.contains_key(P0), n != 0);
        assert!(!image.globals.contains_key(P1));
        let manifest: Value = serde_json::from_slice(&image.globals["checkpoint"].payload).unwrap();
        assert_eq!(
            manifest["dimensions"][NAME]["fluid_ticks"]["next_sequence"],
            50_000
        );
    }
    let old = pinned.read_checkpoint_metadata().unwrap();
    assert_eq!(old.tick, 1);
    let page: Value = serde_json::from_slice(&old.globals[P1].payload).unwrap();
    assert_eq!(page[3][0]["deadline"], 16_393);
    assert_eq!(page[4], json!([[16_384, 0]]));
}

#[test]
fn fluid_pages_refuse_bad_shape_checksum_and_stale_child_before_publication() {
    let dir = tempfile::tempdir().unwrap();
    let store = NativeStore::create(&dir.path().join("state.redb"), [1; 32]).unwrap();
    commit(&store, 0, 0, &globals(0), &[], &[]).unwrap();
    let good = pages(1, 2);
    for reason in [
        "extra",
        "stale",
        "dimension",
        "tick",
        "ordinal",
        "rows",
        "columns",
        "malformed",
        "payload",
        "next",
        "count",
        "version",
        "duplicated-local",
        "manifest",
        "inline",
    ] {
        let mut records = good.clone();
        let page = records.get_mut(P0).unwrap();
        match reason {
            "extra" => {
                records.insert(P1.into(), good[P0].clone());
            }
            "stale" => page.captured_tick = 0,
            "dimension" => edit(page, |p| p[0] = json!("minecraft:the_end")),
            "tick" => edit(page, |p| p[1] = json!(0)),
            "ordinal" => edit(page, |p| p[2] = json!(1)),
            "rows" => edit(page, |p| p[3] = json!([])),
            "columns" => edit(page, |p| p[4] = json!([[0, 0]])),
            "malformed" => page.payload = b"[]".to_vec(),
            "payload" => edit(page, |p| p[3][0]["priority"] = json!(2)),
            _ => edit(records.get_mut("checkpoint").unwrap(), |m| {
                let child = &mut m["dimensions"][NAME];
                match reason {
                    "next" => child["fluid_ticks"]["next_sequence"] = json!(50_001),
                    "count" => child["fluid_ticks"]["due"] = json!(3),
                    "version" => child["domain_versions"]["fluid_ticks"] = json!(1),
                    "duplicated-local" => child["domain_versions"]["fluid_ticks"] = json!(2),
                    "manifest" => child["domain_versions"]["manifest"] = json!(2),
                    "inline" => child["fluid_ticks"]["due"] = json!([]),
                    _ => unreachable!(),
                }
            }),
        }
        let refusal = commit(&store, 1, 0, &records, &[], &[]).expect_err(reason);
        if reason == "extra" {
            assert!(
                refusal.to_string().contains("unexpected fluid_ticks"),
                "{refusal}"
            );
        }
        if matches!(reason, "payload" | "next") {
            assert!(
                refusal.to_string().contains("checksum"),
                "{reason}: {refusal}"
            );
        }
        assert_eq!(store.read_checkpoint().unwrap().tick, 0, "{reason}");
    }
    commit(&store, 1, 0, &good, &[], &[]).unwrap();
    // Damage only one valid JSON digit in a published page, keeping length and
    // envelope intact. The metadata-only reader must notice without a game load.
    let tx = store.database.begin_write().unwrap();
    {
        let table: redb::TableDefinition<&str, &[u8]> = redb::TableDefinition::new("global");
        let mut globals = tx.open_table(table).unwrap();
        let mut raw = globals.get(P0).unwrap().unwrap().value().to_vec();
        let field = b"\"deadline\":9";
        let at = raw.windows(field.len()).position(|w| w == field).unwrap() + field.len() - 1;
        raw[at] = b'8';
        globals.insert(P0, raw.as_slice()).unwrap();
    }
    tx.commit().unwrap();
    let error = store
        .checkpoint_reader()
        .unwrap()
        .read_checkpoint_metadata()
        .err()
        .expect("corrupt scheduler page");
    assert!(error.to_string().contains("checksum"), "{error}");
}

#[test]
fn zero_page_previous_fluid_domain_refuses_open_and_carry_over_at_tick_zero() {
    for child in [None, Some(NAME), Some("minecraft:the_end")] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state.redb");
        let store = NativeStore::create(&path, [1; 32]).unwrap();
        commit(&store, 0, 0, &globals(0), &[], &[]).unwrap();
        let tx = store.database.begin_write().unwrap();
        {
            let definition: redb::TableDefinition<&str, &[u8]> =
                redb::TableDefinition::new("global");
            let mut table = tx.open_table(definition).unwrap();
            let mut raw = table.get("checkpoint").unwrap().unwrap().value().to_vec();
            let mut manifest: Value = serde_json::from_slice(&raw[16..]).unwrap();
            let target = match child {
                None => &mut manifest,
                Some(name) => &mut manifest["dimensions"][name],
            };
            target["domain_versions"]["fluid_ticks"] = json!(2);
            raw[16..].copy_from_slice(&serde_json::to_vec(&manifest).unwrap());
            table.insert("checkpoint", raw.as_slice()).unwrap();
        }
        tx.commit().unwrap();
        let refused = |e: crate::native::NativeError| {
            assert!(
                e.to_string().contains("checkpoint/fluid_ticks"),
                "{child:?}: {e}"
            )
        };
        refused(store.read_checkpoint().err().expect("metadata"));
        refused(store.repack_rows().unwrap_err());
        refused(commit(&store, 1, 0, &globals(1), &[], &[]).unwrap_err());
        let dirty = dir.path().join("unclean.redb");
        std::io::copy(
            &mut store.snapshot_reader(),
            &mut std::fs::File::create(&dirty).unwrap(),
        )
        .unwrap();
        drop(store);
        for file in [&path, &dirty] {
            let before = std::fs::read(file).unwrap();
            refused(
                NativeStore::open(file, [1; 32])
                    .err()
                    .expect("old fluid owner"),
            );
            assert!(
                std::fs::read(file).unwrap() == before,
                "refused open wrote the original"
            );
            refused(
                NativeStore::open_learning_identity(file, crate::native::DB_CACHE_BYTES)
                    .err()
                    .expect("offline old fluid owner"),
            );
            assert!(
                std::fs::read(file).unwrap() == before,
                "refused offline open wrote the original"
            );
        }
    }
}
