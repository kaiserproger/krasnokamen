//! The archive must not publish or restore a report the viewer cannot open.
//! Borrow the two payloads for byte accounting and out-of-order dictionaries;
//! stream the arrays rather than building another copy of the sample tree.

use super::Header;
use crate::dashboard::cpu::{CPU_BYTES, CPU_FRAMES, CPU_THREADS};
use serde::de::{Error, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer};
use serde_json::value::RawValue;
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::marker::PhantomData;

#[derive(Deserialize)]
#[serde(try_from = "f64")]
struct Count(u64);

impl TryFrom<f64> for Count {
    type Error = &'static str;
    fn try_from(n: f64) -> Result<Self, Self::Error> {
        if (0.0..=9_007_199_254_740_991.0).contains(&n) && n.fract() == 0.0 {
            Ok(Self(n as u64))
        } else {
            Err("invalid profile count")
        }
    }
}

#[derive(Deserialize, PartialEq, Eq, Hash)]
struct Label<'a>(#[serde(borrow)] Cow<'a, str>);

impl Label<'_> {
    fn valid(&self) -> bool {
        // Browser String.length counts UTF-16 units, not UTF-8 bytes.
        self.0.len() <= 512 || self.0.encode_utf16().take(513).count() <= 512
    }
}

fn every<'a, T: Deserialize<'a>>(
    raw: &'a RawValue,
    limit: usize,
    check: impl FnMut(T) -> bool,
) -> bool {
    struct List<T, F>(usize, F, PhantomData<T>);
    impl<'de, T: Deserialize<'de>, F: FnMut(T) -> bool> Visitor<'de> for List<T, F> {
        type Value = ();
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("bounded profile array")
        }
        fn visit_seq<S: SeqAccess<'de>>(mut self, mut seq: S) -> Result<(), S::Error> {
            while let Some(value) = seq.next_element::<T>()? {
                if self.0 == 0 || !self.1(value) {
                    return Err(S::Error::custom("invalid profile entry"));
                }
                self.0 -= 1;
            }
            Ok(())
        }
    }
    serde_json::Deserializer::from_str(raw.get())
        .deserialize_seq(List(limit, check, PhantomData))
        .is_ok()
}

fn fields<'a>(raw: &'a RawValue, check: impl FnMut(&str, &'a RawValue) -> bool) -> bool {
    struct Object<F>(F);
    impl<'de, F: FnMut(&str, &'de RawValue) -> bool> Visitor<'de> for Object<F> {
        type Value = ();
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("profile object")
        }
        fn visit_map<M: MapAccess<'de>>(mut self, mut map: M) -> Result<(), M::Error> {
            while let Some((key, value)) = map.next_entry::<Label<'de>, &'de RawValue>()? {
                if !self.0(&key.0, value) {
                    return Err(M::Error::custom("invalid profile field"));
                }
            }
            Ok(())
        }
    }
    serde_json::Deserializer::from_str(raw.get())
        .deserialize_map(Object(check))
        .is_ok()
}

#[derive(Deserialize)]
struct Report<'a> {
    id: Count,
    started_unix_ms: Count,
    elapsed_ms: Count,
    complete: bool,
    saved: Count,
    #[serde(rename = "cpu_gap_us")]
    _cpu_gap_us: Count,
    #[serde(borrow)]
    options: &'a RawValue,
    #[serde(borrow)]
    health: &'a RawValue,
    #[serde(borrow)]
    cpu: Option<&'a RawValue>,
    #[serde(borrow)]
    wall: Option<&'a RawValue>,
    #[serde(borrow)]
    cpu_error: Option<Label<'a>>,
    #[serde(borrow)]
    wall_error: Option<Label<'a>>,
}

pub(super) fn parse(text: &str) -> Option<Header> {
    let report: Report = serde_json::from_str(text).ok()?;
    if report.cpu.is_none() && report.wall.is_none()
        || report.cpu_error.is_some_and(|s| !s.valid())
        || report.wall_error.is_some_and(|s| !s.valid())
        || !report.options.get().starts_with('{')
    {
        return None;
    }
    let options: super::super::Options = serde_json::from_str(report.options.get()).ok()?;
    if options.min_tick_ms > 60_000 || options.seconds.is_some_and(|s| !(1..=60).contains(&s)) {
        return None;
    }
    let mut tps = false;
    let health = fields(report.health, |key, value| {
        if key == "tps" {
            tps = true;
        } else if value.get() == "null" {
            return true;
        }
        serde_json::from_str::<f64>(value.get()).is_ok_and(f64::is_finite)
    });
    if !health || !tps {
        return None;
    }
    let mut budget = Budget::default();
    if let Some(cpu) = report.cpu {
        if cpu.get().len() > CPU_BYTES {
            return None;
        }
        budget.series(cpu, true)?;
    }
    if let Some(wall) = report.wall {
        budget.series(wall, false)?;
    }
    Some(Header {
        id: report.id.0,
        started_unix_ms: report.started_unix_ms.0,
        elapsed_ms: report.elapsed_ms.0,
        complete: report.complete,
        options,
        saved: report.saved.0,
    })
}

fn dictionary<'a>(raw: &'a RawValue, limit: usize) -> Option<HashMap<Label<'a>, usize>> {
    let mut names = HashMap::new();
    every(raw, limit, |s: Label<'a>| {
        !s.0.is_empty() && s.valid() && names.insert(s, names.len()).is_none()
    })
    .then_some(names)
}

#[derive(Deserialize)]
struct Row<'a, T> {
    thread: T,
    #[serde(borrow)]
    stack: &'a RawValue,
    #[serde(rename = "weight")]
    _weight: Count,
    #[serde(rename = "calls")]
    _calls: Count,
}

fn rows<'a, T: Deserialize<'a>>(
    raw: &'a RawValue,
    nodes: &mut usize,
    limit: usize,
    mut thread: impl FnMut(T) -> bool,
    mut frame: impl FnMut(T) -> bool,
) -> bool {
    every(raw, limit, |item: &'a RawValue| {
        // Serde also accepts positional arrays for structs; the viewer does not.
        if !item.get().starts_with('{') || *nodes == limit {
            return false;
        }
        let Ok(row) = serde_json::from_str::<Row<T>>(item.get()) else {
            return false;
        };
        *nodes += 1;
        thread(row.thread)
            && every(row.stack, 256, |value| {
                *nodes += 1;
                *nodes <= limit && frame(value)
            })
    })
}

#[derive(Default)]
struct Budget<'a> {
    nodes: usize,
    threads: HashSet<Label<'a>>,
}

impl<'a> Budget<'a> {
    fn series(&mut self, raw: &'a RawValue, cpu: bool) -> Option<()> {
        let (mut entries, mut threads, mut frames) = (None, None, None);
        let (mut indexed, mut notes) = (false, false);
        let valid = fields(raw, |key, value| match key {
            "rows" => entries.replace(value).is_none(),
            "threads" => threads.replace(value).is_none(),
            "frames" => frames.replace(value).is_none(),
            "encoding" => {
                indexed = cpu
                    && serde_json::from_str::<Label>(value.get())
                        .is_ok_and(|s| s.0 == "indexed-v1");
                indexed
            }
            "notes" => {
                notes = every(value, 64, |s: Label| s.valid());
                notes
            }
            "unit" => serde_json::from_str::<Label>(value.get()).is_ok_and(|s| s.valid()),
            _ => value.get() == "null" || serde_json::from_str::<Count>(value.get()).is_ok(),
        });
        if !valid || !notes {
            return None;
        }
        match (indexed, threads, frames) {
            (true, Some(t), Some(f)) => {
                let count = dictionary(f, CPU_FRAMES)?.len();
                let names = dictionary(t, CPU_THREADS)?;
                let mut used = vec![false; names.len()];
                rows(
                    entries?,
                    &mut self.nodes,
                    CPU_FRAMES,
                    |id: Count| {
                        if id.0 >= names.len() as u64 {
                            return false;
                        }
                        used[id.0 as usize] = true;
                        true
                    },
                    |id| id.0 < count as u64,
                )
                .then_some(())?;
                for (name, id) in names {
                    if used[id] {
                        self.threads.insert(name);
                    }
                }
                Some(())
            }
            // Older plain CPU writers predate the wall reservation. Like the
            // viewer, apply only the combined limits to these archives.
            (false, None, None) => rows(
                entries?,
                &mut self.nodes,
                100_000,
                |name: Label<'a>| {
                    name.valid() && (!self.threads.insert(name) || self.threads.len() <= 4096)
                },
                |name| name.valid(),
            )
            .then_some(()),
            _ => None,
        }
    }
}
