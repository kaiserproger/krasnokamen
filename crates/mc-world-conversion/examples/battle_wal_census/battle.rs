use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use std::collections::BTreeMap;

use super::{Size, parse};

const MAX_LIST_LEN: usize = 40_000;

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
enum List {
    Members,
    Regiments,
    Fighters,
    Ids,
    Columns,
    Removed,
}

#[derive(Default, Serialize)]
pub(super) struct Parts {
    header_bytes: u64,
    record_overhead_bytes: u64,
    lists: BTreeMap<List, ListSize>,
}

#[derive(Default, Serialize)]
struct ListSize {
    wire_bytes: u64,
    elements: Size,
    patch_element_pair_bytes: u64,
}

impl Parts {
    pub(super) fn add(&mut self, other: &Self) {
        self.header_bytes += other.header_bytes;
        self.record_overhead_bytes += other.record_overhead_bytes;
        for (name, part) in &other.lists {
            let total = self.lists.entry(*name).or_default();
            total.wire_bytes += part.wire_bytes;
            total.elements.add(part.elements);
            total.patch_element_pair_bytes += part.patch_element_pair_bytes;
        }
    }

    fn list_bytes(&self) -> u64 {
        self.lists.values().map(|list| list.wire_bytes).sum()
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Image<'a> {
    version: u32,
    #[serde(borrow)]
    battle: Battle<'a>,
    #[serde(borrow)]
    columns: &'a RawValue,
    #[serde(borrow)]
    removed: &'a RawValue,
}

#[derive(Deserialize)]
struct Battle<'a> {
    #[serde(borrow)]
    formation: Formation<'a>,
    #[serde(borrow)]
    combat: Combat<'a>,
}

#[derive(Deserialize)]
struct Formation<'a> {
    #[serde(borrow)]
    members: &'a RawValue,
    #[serde(borrow)]
    regiments: &'a RawValue,
}

#[derive(Deserialize)]
struct Combat<'a> {
    #[serde(borrow)]
    fighters: &'a RawValue,
    #[serde(borrow)]
    ids: &'a RawValue,
}

fn image_lists(image: &str) -> Result<[(List, &RawValue); 6], String> {
    let image: Image<'_> = parse(image)?;
    if image.version != 1 {
        return Err(format!(
            "unsupported battle image version {}",
            image.version
        ));
    }
    Ok([
        (List::Members, image.battle.formation.members),
        (List::Regiments, image.battle.formation.regiments),
        (List::Fighters, image.battle.combat.fighters),
        (List::Ids, image.battle.combat.ids),
        (List::Columns, image.columns),
        (List::Removed, image.removed),
    ])
}

// Translate borrowed inner JSON spans back into byte widths within the actual
// outer JSON string. In particular, do not reserialize strings or floats.
struct EscapedImage<'a> {
    raw: &'a [u8],
    decoded: &'a str,
    raw_offset: usize,
    decoded_offset: usize,
}

impl EscapedImage<'_> {
    fn advance(&mut self, target: usize) -> usize {
        while self.decoded_offset < target {
            match &self.raw[self.raw_offset..] {
                [b'\\', b'u', ..] => {
                    // JSON validation already checked the escape and any surrogate pair.
                    let width = self.decoded[self.decoded_offset..]
                        .chars()
                        .next()
                        .expect("validated JSON string contains this character")
                        .len_utf8();
                    self.raw_offset += if width == 4 { 12 } else { 6 };
                    self.decoded_offset += width;
                }
                [b'\\', ..] => {
                    self.raw_offset += 2;
                    self.decoded_offset += 1;
                }
                _ => {
                    self.raw_offset += 1;
                    self.decoded_offset += 1;
                }
            }
        }
        self.raw_offset
    }
}

fn image_parts(value: &RawValue) -> Result<Parts, String> {
    let decoded: String = parse(value.get())?;
    let raw = value.get().as_bytes();
    let mut lists = image_lists(&decoded)?;
    lists.sort_unstable_by_key(|(_, list)| list.get().as_ptr());
    let mut cursor = EscapedImage {
        raw,
        decoded: &decoded,
        raw_offset: 1, // opening quote
        decoded_offset: 0,
    };
    let offset = |part: &RawValue| part.get().as_ptr() as usize - decoded.as_ptr() as usize;
    let mut parts = Parts::default();
    for (name, list) in lists {
        let entries: Vec<&RawValue> = parse(list.get())?;
        if entries.len() > MAX_LIST_LEN {
            return Err(format!(
                "battle image {name:?} exceeds {MAX_LIST_LEN} elements"
            ));
        }
        let list_start = offset(list);
        let wire_start = cursor.advance(list_start);
        let mut size = ListSize::default();
        for element in entries {
            let start = cursor.advance(offset(element));
            let end = cursor.advance(offset(element) + element.get().len());
            if element.get() == "null" {
                return Err(format!("battle image {name:?} contains a null element"));
            }
            size.elements.record(end - start);
        }
        size.wire_bytes = (cursor.advance(list_start + list.get().len()) - wire_start) as u64;
        parts.lists.insert(name, size);
    }
    parts.header_bytes = (raw.len() - 2) as u64 - parts.list_bytes();
    Ok(parts)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Patch<'a> {
    #[serde(borrow)]
    header: Option<&'a RawValue>,
    #[serde(default, borrow)]
    lists: Vec<&'a RawValue>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Change<'a> {
    list: List,
    len: usize,
    #[serde(borrow)]
    set: Vec<&'a RawValue>,
    #[serde(default, borrow)]
    fields: Vec<&'a RawValue>,
}

fn list_change(raw: &RawValue) -> Result<(List, ListSize), String> {
    let Change {
        list,
        len,
        set,
        fields,
    } = parse(raw.get())?;
    if len > MAX_LIST_LEN {
        return Err(format!(
            "battle patch {list:?} length {len} exceeds {MAX_LIST_LEN}"
        ));
    }
    let mut size = ListSize {
        wire_bytes: raw.get().len() as u64,
        ..ListSize::default()
    };
    for (pairs, field_updates) in [(set, false), (fields, true)] {
        let mut previous = None;
        for pair in pairs {
            let [index, element]: [&RawValue; 2] = parse(pair.get())?;
            let index: usize = parse(index.get())?;
            if index >= len
                || previous.is_some_and(|prior| prior >= index)
                || element.get() == "null"
                || field_updates && !element.get().starts_with('{')
            {
                return Err(format!(
                    "invalid battle patch {list:?} element at index {index}, length {len}"
                ));
            }
            previous = Some(index);
            size.elements.record(element.get().len());
            size.patch_element_pair_bytes += pair.get().len() as u64;
        }
    }
    Ok((list, size))
}

fn patch_parts(value: &RawValue) -> Result<Parts, String> {
    let Patch { header, lists } = parse(value.get())?;
    let mut parts = Parts::default();
    if header.is_none() && lists.is_empty() {
        return Err("empty battle patch".into());
    }
    if let Some(header) = header {
        for (name, list) in image_lists(header.get())? {
            let entries: Vec<&RawValue> = parse(list.get())?;
            if !entries.is_empty() {
                return Err(format!("battle patch header must leave {name:?} empty"));
            }
        }
        parts.header_bytes = header.get().len() as u64;
    }
    for raw in lists {
        let (name, size) = list_change(raw)?;
        if parts.lists.insert(name, size).is_some() {
            return Err(format!("duplicate battle patch list {name:?}"));
        }
    }
    Ok(parts)
}

pub(super) fn measure(kind: &str, body: &str, record_len: usize) -> Result<Parts, String> {
    #[derive(Deserialize)]
    struct Body<'a> {
        #[serde(borrow)]
        value: &'a RawValue,
    }
    let Body { value } = parse(body)?;
    let mut parts = if kind == "Battle" {
        image_parts(value)?
    } else {
        patch_parts(value)?
    };
    parts.record_overhead_bytes = record_len as u64 - parts.header_bytes - parts.list_bytes();
    Ok(parts)
}
