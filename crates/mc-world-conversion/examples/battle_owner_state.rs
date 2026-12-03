//! Read the committed battle checkpoint of a stopped private copy. This is
//! deliberately not a recovery tool, and never scans stale redb pages or writes.

use std::{collections::BTreeSet, error::Error, io, path::PathBuf};

use mc_nbt::Tag;
use mc_world::native::{NATIVE_DATABASE, NativeReadOnlyStore};
use serde_json::{Value, json};
use uuid::Uuid;

fn field<'a>(tag: &'a Tag, name: &str) -> Option<&'a Tag> {
    let Tag::Compound(fields) = tag else {
        return None;
    };
    fields
        .iter()
        .find(|(key, _)| key == name)
        .map(|(_, tag)| tag)
}

fn entity(payload: &Tag, ids: &BTreeSet<i64>, uuid: Uuid) -> Option<Value> {
    let Tag::Int(wire) = field(payload, "krasnokamen:WireId")? else {
        return None;
    };
    let riders = field(payload, "krasnokamen:Riders");
    if !ids.contains(&i64::from(*wire)) && riders.is_none() {
        return None;
    }
    let Tag::List(position) = field(payload, "Pos")? else {
        return None;
    };
    let [Tag::Double(x), Tag::Double(y), Tag::Double(z)] = position.elements.as_slice() else {
        return None;
    };
    let Tag::String(kind) = field(payload, "id")? else {
        return None;
    };
    let Tag::List(rotation) = field(payload, "Rotation")? else {
        return None;
    };
    let [Tag::Float(yaw), Tag::Float(pitch)] = rotation.elements.as_slice() else {
        return None;
    };
    let mainhand =
        match field(payload, "equipment").and_then(|equipment| field(equipment, "mainhand")) {
            Some(stack) => match field(stack, "id")? {
                Tag::String(id) => Some(id),
                _ => return None,
            },
            None => None,
        };
    let riders = match riders {
        Some(Tag::List(list)) => list
            .elements
            .iter()
            .map(|tag| {
                let Tag::IntArray(words) = tag else {
                    return None;
                };
                let words: [i32; 4] = words.as_slice().try_into().ok()?;
                let mut bytes = [0; 16];
                for (chunk, word) in bytes.as_chunks_mut::<4>().0.iter_mut().zip(words) {
                    chunk.copy_from_slice(&word.to_be_bytes());
                }
                Some(Uuid::from_bytes(bytes))
            })
            .collect::<Option<Vec<_>>>()?,
        None => Vec::new(),
        Some(_) => return None,
    };
    Some(json!({
        "uuid": uuid, "wire_id": wire, "kind": kind, "pos": [x, y, z], "rotation": [yaw, pitch],
        "mainhand": mainhand, "riders": riders,
    }))
}

fn main() -> Result<(), Box<dyn Error>> {
    let mut args = std::env::args_os().skip(1);
    let world = PathBuf::from(
        args.next()
            .ok_or("usage: battle_owner_state STOPPED_WORLD")?,
    );
    if args.next().is_some() {
        return Err("usage: battle_owner_state STOPPED_WORLD".into());
    }
    let (store, _) =
        NativeReadOnlyStore::open_learning_identity(&world.join(NATIVE_DATABASE), 32 << 20)?;
    store.verify_marker(&world)?;
    let marker = mc_world::store_marker::read(&world)?.ok_or("missing checkpoint marker")?;
    let reader = store.checkpoint_reader()?;
    let checkpoint = reader.read_checkpoint_metadata()?;
    if marker.checkpoint_tick != checkpoint.tick {
        return Err("checkpoint marker is not current; refuse non-stopped snapshot".into());
    }
    let journal = world.join("journal");
    if journal.is_dir() {
        for entry in journal.read_dir()? {
            let name = entry?.file_name();
            let name = name.to_str().ok_or("invalid WAL filename")?;
            if let Some(batch) = name
                .strip_prefix("batch-")
                .and_then(|s| s.strip_suffix(".bin"))
            {
                let (_, hi) = batch.split_once('-').ok_or("invalid WAL batch name")?;
                if hi.parse::<u64>()? > checkpoint.tick {
                    return Err("uncheckpointed WAL tail; stop cleanly before decoding".into());
                }
            }
        }
    }
    let row = checkpoint
        .globals
        .get("battle/0")
        .ok_or("missing overworld battle checkpoint")?;
    if row.version != 1 || row.captured_tick != checkpoint.tick {
        return Err("battle checkpoint format or capture tick does not match".into());
    }
    let image: Value = serde_json::from_slice(&row.payload)?;
    if image["version"].as_u64() != Some(1) {
        return Err("unknown battle image version".into());
    }
    let members = image["battle"]["formation"]["members"]
        .as_array()
        .ok_or("missing formation members")?;
    let ids = members
        .iter()
        .map(|m| m["id"].as_i64().ok_or("missing member wire id"))
        .collect::<Result<BTreeSet<_>, _>>()?;
    let mut entities = Vec::new();
    reader.visit_entities(|row| {
        if row.dimension == 0
            && let Some(body) = row
                .payload
                .as_ref()
                .and_then(|payload| entity(payload, &ids, Uuid::from_bytes(row.identity)))
        {
            entities.push(body);
        }
        Ok(())
    })?;
    serde_json::to_writer(
        io::stdout().lock(),
        &json!({
            "checkpoint_tick": checkpoint.tick,
            "store_uuid": Uuid::from_bytes(marker.store_uuid),
            "image": image,
            "entities": entities,
        }),
    )?;
    Ok(())
}
