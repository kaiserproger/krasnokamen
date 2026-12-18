mod index;

use super::{CPU_BYTES, CPU_FRAMES, CPU_THREADS, CpuReport, Row};
use index::{Index, Rejected};
use rustc_hash::{FxHashMap, FxHashSet};
use std::cmp::Reverse;
use std::collections::hash_map::Entry;
use std::sync::Arc;

pub(super) const FREQUENCY_HZ: u32 = 99;
const METADATA_BYTES: usize = 2048;
const MAX_LABELS: usize = 65_536;
const MAX_THREADS: usize = 16_384;
const MAX_NAME: usize = 256;
const UNRESOLVED: &str = "[unresolved]";

// pprof warms backtrace at startup, even on a cancelled run. Its global
// cache otherwise retains the executable's debug mappings after profiling.
pub(super) struct SymbolCache;

impl Drop for SymbolCache {
    fn drop(&mut self) {
        backtrace::clear_symbol_cache();
    }
}

pub(super) fn error(operation: &str, error: pprof::Error) -> String {
    // pprof's spill-file errors include the local temporary path.
    match error {
        pprof::Error::IoError(e) => format!("{operation}: {}", e.kind()),
        other => format!("{operation}: {other}"),
    }
}

// Pthread IDs can be pointers. pprof also prints them in decimal if the OS
// name lookup fails. Only the capture-local ordinal may leave this process.
fn thread_label(name: &[u8], ordinal: usize) -> Arc<str> {
    let name = std::str::from_utf8(name)
        .ok()
        .filter(|s| safe_label(s) && !s.bytes().all(|b| b.is_ascii_digit()))
        .unwrap_or("thread");
    format!("{name} #{ordinal}").into()
}

fn safe_label(s: &str) -> bool {
    !s.is_empty()
        && !s.contains(['/', '\\'])
        && !s.contains("0x")
        && !s.contains("0X")
        && !s.chars().any(char::is_control)
        && !(s.len() >= 8 && s.bytes().all(|b| b.is_ascii_hexdigit()))
}

#[derive(Clone)]
struct Label {
    text: Arc<str>,
    shortened: bool,
}

#[derive(Default)]
struct Labels {
    by_symbol: FxHashMap<Box<[u8]>, Label>,
    used: FxHashSet<Arc<str>>,
    ordinal: usize,
}

#[derive(Debug)]
enum Omission {
    NoFrames,
    Capacity,
}

impl Labels {
    fn resolve(&mut self, name: backtrace::SymbolName<'_>) -> Result<Label, Omission> {
        let symbol = name.as_bytes();
        if let Some(label) = self.by_symbol.get(symbol) {
            return Ok(label.clone());
        }
        if self.by_symbol.len() == MAX_LABELS {
            return Err(Omission::Capacity);
        }
        // Use the exact mangled name locally, but never serialize it or a
        // Backtrace, Symbol, IP, or source location. Alternate formatting
        // preserves the meaningful end of a Rust name without the hash.
        let full = format!("{name:#}");
        if !safe_label(&full) {
            return Err(Omission::NoFrames);
        }
        let (text, shortened) =
            if full.len() > MAX_NAME || full == UNRESOLVED || self.used.contains(full.as_str()) {
                self.distinct(&full)
            } else {
                (full, false)
            };
        let label = Label {
            text: text.into(),
            shortened,
        };
        self.used.insert(label.text.clone());
        self.by_symbol.insert(symbol.into(), label.clone());
        Ok(label)
    }

    fn distinct(&mut self, full: &str) -> (String, bool) {
        loop {
            self.ordinal += 1;
            let tag = format!("…#{}…", self.ordinal);
            let space = MAX_NAME - tag.len();
            let shortened = full.len() > space;
            let text = if shortened {
                let head = full.floor_char_boundary(space / 2);
                let tail = full.ceil_char_boundary(full.len() - (space - space / 2));
                format!("{}{tag}{}", &full[..head], &full[tail..])
            } else {
                format!("{full}{tag}")
            };
            // A symbol could itself spell an already assigned display label.
            if !self.used.contains(text.as_str()) {
                return (text, shortened);
            }
        }
    }
}

#[derive(Default)]
struct Symbols {
    names: Vec<Label>,
    handler: bool,
    exhausted: bool,
}

impl Symbols {
    fn resolve(frame: &backtrace::Frame, labels: &mut Labels) -> Self {
        let mut result = Self::default();
        backtrace::resolve_frame(frame, |symbol| {
            let Some(name) = symbol.name() else { return };
            if name.as_bytes() == b"perf_signal_handler" {
                result.handler = true;
                return;
            }
            match labels.resolve(name) {
                Ok(label) => result.names.push(label),
                Err(Omission::Capacity) => result.exhausted = true,
                Err(Omission::NoFrames) => {}
            }
        });
        if result.names.is_empty() && !result.handler {
            result.names.push(Label {
                text: UNRESOLVED.into(),
                shortened: false,
            });
        }
        result
    }
}

#[derive(Default)]
struct Limits {
    depth_limited: bool,
    shortened_labels: bool,
}

struct Stack {
    names: Vec<Arc<str>>,
    limits: Limits,
}

impl Stack {
    fn new(native_depth: usize, interrupted_depth: usize) -> Self {
        Self {
            names: Vec::with_capacity(interrupted_depth),
            limits: Limits {
                depth_limited: native_depth == pprof::MAX_DEPTH,
                shortened_labels: false,
            },
        }
    }

    /// Returns false if an expanded frame would not fit.
    fn extend(&mut self, labels: &[Label]) -> bool {
        let space = pprof::MAX_DEPTH - self.names.len();
        for label in labels.iter().take(space) {
            self.names.push(label.text.clone());
            self.limits.shortened_labels |= label.shortened;
        }
        let fits = labels.len() <= space;
        self.limits.depth_limited |= !fits;
        fits
    }
}

#[derive(Default)]
struct Resolver {
    symbols: FxHashMap<usize, Symbols>,
    labels: Labels,
    threads: FxHashMap<u64, Arc<str>>,
}

impl Resolver {
    fn symbols(&mut self, frame: &backtrace::Frame) -> &Symbols {
        self.symbols
            .entry(frame.ip() as usize)
            .or_insert_with(|| Symbols::resolve(frame, &mut self.labels))
    }

    fn stack(&mut self, frames: &[backtrace::Frame]) -> Result<Stack, Omission> {
        // pprof 0.15's native backtrace starts in its own unwinder. As in
        // pprof::Frames, skip the handler and the following signal trampoline;
        // also discard everything inside the handler. Without this boundary
        // a stripped binary could turn the sampler into the apparent hot path.
        let handler = frames
            .iter()
            .position(|frame| self.symbols(frame).handler)
            .ok_or(Omission::NoFrames)?;
        let interrupted = frames.get(handler + 2..).ok_or(Omission::NoFrames)?;
        let mut stack = Stack::new(frames.len(), interrupted.len());
        // Both native frames and inlined symbols arrive innermost first.
        for frame in interrupted.iter().filter(|f| !f.ip().is_null()) {
            let symbols = self.symbols(frame);
            if symbols.exhausted {
                return Err(Omission::Capacity);
            }
            if !stack.extend(&symbols.names) {
                break;
            }
        }
        if stack.names.iter().all(|name| &**name == UNRESOLVED) {
            return Err(Omission::NoFrames);
        }
        stack.names.reverse();
        Ok(stack)
    }

    fn thread(&mut self, id: u64, name: &[u8]) -> Result<Arc<str>, Omission> {
        let ordinal = self.threads.len() + 1;
        match self.threads.entry(id) {
            Entry::Occupied(entry) => Ok(entry.get().clone()),
            Entry::Vacant(_) if ordinal > MAX_THREADS => Err(Omission::Capacity),
            Entry::Vacant(entry) => Ok(entry.insert(thread_label(name, ordinal)).clone()),
        }
    }
}

#[derive(Clone, Hash, PartialEq, Eq)]
struct Path {
    thread: Arc<str>,
    stack: Vec<Arc<str>>,
}

// Different native groups can resolve to one path with different limits.
#[derive(Clone, Default)]
struct Tally {
    weight: u64,
    depth_limited: u64,
    shortened_labels: u64,
    retained: bool,
}

#[derive(Clone, Default)]
struct Samples {
    counts: FxHashMap<Path, Tally>,
    missing_frames: u64,
    excluded_frames: u64,
    excluded_threads: u64,
    excluded_bytes: u64,
    excluded_resolution: u64,
}

impl Samples {
    fn record(&mut self, path: Path, count: u64, limits: Limits) {
        let tally = self.counts.entry(path).or_default();
        tally.weight += count;
        tally.depth_limited += u64::from(limits.depth_limited) * count;
        tally.shortened_labels += u64::from(limits.shortened_labels) * count;
    }

    // The open native epoch is cumulative too. A preview must never commit
    // its counts, omissions or evictions to the next reading.
    fn epoch(&mut self, seal: bool, read: impl FnOnce(&mut Self)) -> Result<CpuReport, String> {
        let mut preview;
        let samples = if seal {
            self
        } else {
            preview = self.clone();
            &mut preview
        };
        read(samples);
        samples.finish()
    }

    fn finish(&mut self) -> Result<CpuReport, String> {
        if self.counts.is_empty() {
            return Err(format!(
                "no usable CPU samples ({} without a recognizable stack, {} excluded by resolver capacity); check workload and native symbols",
                self.missing_frames, self.excluded_resolution
            ));
        }
        // Rank *after* merging with history. A full early checkpoint must
        // not lock out a later hot stack. Keep the incumbent on equal weight.
        let mut ranked: Vec<_> = self.counts.iter_mut().collect();
        ranked.sort_unstable_by_key(|(_, t)| Reverse((t.weight, t.retained)));
        let mut index = Index::default();
        let mut samples = 0;
        let mut depth_limited = 0;
        let mut shortened_labels = 0;
        for (path, tally) in ranked {
            let result = index.push(path, tally.weight);
            tally.retained = result.is_ok();
            match result {
                Ok(()) => {
                    samples += tally.weight;
                    depth_limited += tally.depth_limited;
                    shortened_labels += tally.shortened_labels;
                }
                Err(Rejected::Frames) => self.excluded_frames += tally.weight,
                Err(Rejected::Threads) => self.excluded_threads += tally.weight,
                Err(Rejected::Bytes) => self.excluded_bytes += tally.weight,
            }
        }
        let (threads, frames, rows) = index.finish();
        self.counts.retain(|_, tally| tally.retained);
        let excluded_budget = self.excluded_frames + self.excluded_threads + self.excluded_bytes;
        Ok(CpuReport {
            unit: "samples",
            encoding: "indexed-v1",
            threads,
            frames,
            frequency_hz: FREQUENCY_HZ,
            samples,
            rows,
            notes: vec![
                "Process CPU timer, not wall time or invocation counts. Delivery across threads may be uneven; thread numbers are local to this capture.",
                "Lost count unknown: SIGPROF can coalesce, collide or be blocked. Samples in libc, libgcc, pthread, vDSO, ld-linux and libunwind are skipped.",
                "Only visible native frames. Optimizations, missing symbols and JIT code can hide calls. [unresolved] marks an unnamed frame.",
                "samples is retained weight. missing_frames counts unrecognizable stacks. excluded = excluded_budget + excluded_resolution (symbol or thread capacity). Budget counts the first limit hit: frames, threads, then bytes.",
                "Heavier paths can displace colder ones. Excluded weight stays excluded even if a path returns. samples + missing_frames + excluded covers the capture since Start, not the last interval.",
                "depth_limited is the retained weight that hit the native capture depth cap or exceeded the expanded frame cap. The native cap does not tell how many frames were lost.",
                "shortened_labels is the retained weight with at least one shortened frame label. Numbered label markers distinguish symbols within this capture. Both subsets are included in samples and may overlap; do not add them.",
            ],
            missing_frames: self.missing_frames,
            excluded: excluded_budget + self.excluded_resolution,
            excluded_budget,
            excluded_frames: self.excluded_frames,
            excluded_threads: self.excluded_threads,
            excluded_bytes: self.excluded_bytes,
            excluded_resolution: self.excluded_resolution,
            depth_limited,
            shortened_labels,
            lost: None,
        })
    }
}

#[derive(Default)]
pub(super) struct History {
    sealed: Samples,
    resolver: Resolver,
}

impl History {
    pub(super) fn report(
        &mut self,
        raw: pprof::UnresolvedReport,
        seal: bool,
    ) -> Result<CpuReport, String> {
        let resolver = &mut self.resolver;
        self.sealed.epoch(seal, |samples| {
            for (group, &count) in &raw.data {
                if resolver.symbols.len() >= 65_536 {
                    resolver.symbols.clear();
                }
                // build_unresolved only returns positive counts.
                let count = count as u64;
                let name = &group.thread_name[..group.thread_name_length];
                let resolved = resolver.stack(&group.frames).and_then(|stack| {
                    let thread = resolver.thread(group.thread_id, name)?;
                    Ok((thread, stack))
                });
                match resolved {
                    Ok((thread, Stack { names, limits })) => samples.record(
                        Path {
                            thread,
                            stack: names,
                        },
                        count,
                        limits,
                    ),
                    Err(Omission::NoFrames) => samples.missing_frames += count,
                    Err(Omission::Capacity) => samples.excluded_resolution += count,
                }
            }
        })
    }
}

#[cfg(test)]
mod tests;
