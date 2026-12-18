//! Only the final ranked paths get local IDs. Never put IDs in the history:
//! a later snapshot can assign zero to an entirely different hot frame.

use super::{CPU_BYTES, CPU_FRAMES, CPU_THREADS, METADATA_BYTES, Path, Row};
use rustc_hash::FxHashMap;
use std::collections::hash_map::Entry;
use std::sync::Arc;

#[derive(Default)]
struct Table<'a> {
    ids: FxHashMap<&'a str, u32>,
    names: Vec<Arc<str>>,
}

impl<'a> Table<'a> {
    fn intern(&mut self, name: &'a Arc<str>, bytes: &mut usize) -> u32 {
        match self.ids.entry(name) {
            Entry::Occupied(entry) => *entry.get(),
            Entry::Vacant(entry) => {
                // Already sanitized: only double quotes need escaping. Charge
                // two delimiters and a comma, even for the first name.
                *bytes += name.len() + name.matches('"').count() + 3;
                let id = self.names.len() as u32;
                self.names.push(name.clone());
                entry.insert(id);
                id
            }
        }
    }

    fn rollback(&mut self, len: usize) {
        for name in self.names.drain(len..) {
            self.ids.remove(name.as_ref());
        }
    }
}

#[derive(Default)]
pub(super) struct Index<'a> {
    threads: Table<'a>,
    frames: Table<'a>,
    rows: Vec<Row>,
    nodes: usize,
    bytes: usize,
}

pub(super) enum Rejected {
    Frames,
    Threads,
    Bytes,
}

impl<'a> Index<'a> {
    pub(super) fn push(&mut self, path: &'a Path, weight: u64) -> Result<(), Rejected> {
        let nodes = self.nodes + 1 + path.stack.len();
        if nodes > CPU_FRAMES {
            return Err(Rejected::Frames);
        }
        let threads = self.threads.names.len();
        if threads == CPU_THREADS && !self.threads.ids.contains_key(path.thread.as_ref()) {
            return Err(Rejected::Threads);
        }
        // JSON syntax including comma, 4 thread digits and two 20-digit
        // counters; 5 digits + comma per frame. A renumbering or an increase
        // in an incumbent's weight alone must not make the set stop fitting.
        let mut bytes = self.bytes + 86 + 6 * path.stack.len();
        if bytes + METADATA_BYTES > CPU_BYTES {
            return Err(Rejected::Bytes);
        }
        let frames = self.frames.names.len();
        let thread = self.threads.intern(&path.thread, &mut bytes);
        let mut stack = Vec::with_capacity(path.stack.len());
        for name in &path.stack {
            if bytes + METADATA_BYTES > CPU_BYTES {
                break;
            }
            stack.push(self.frames.intern(name, &mut bytes));
        }
        if bytes + METADATA_BYTES > CPU_BYTES {
            // A smaller path can still fit. It must not inherit orphan
            // slots, missing labels or costs from this rejected path.
            self.frames.rollback(frames);
            self.threads.rollback(threads);
            return Err(Rejected::Bytes);
        }
        self.nodes = nodes;
        self.bytes = bytes;
        self.rows.push(Row {
            thread,
            stack,
            weight,
            calls: weight,
        });
        Ok(())
    }

    pub(super) fn finish(self) -> (Vec<Arc<str>>, Vec<Arc<str>>, Vec<Row>) {
        (self.threads.names, self.frames.names, self.rows)
    }
}
