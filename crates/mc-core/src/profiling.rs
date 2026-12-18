//! Tick-owner wall time, independent of the `/debug` stopwatch and phase log.
//! The controller brackets a capture, not individual ticks. Only a complete
//! `wall_us` interval can publish its thread-local tree to the capture.

use parking_lot::Mutex;
use rustc_hash::FxHashMap;
use serde::Serialize;
use std::cell::{Cell, RefCell};
use std::marker::PhantomData;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

// Three dimension passes currently produce fewer than 500 spans per tick.
// Bound both the tick scratch and the union of paths across the whole run.
const MAX_SPANS: usize = 1024;
const MAX_PATHS: usize = 2048;
const MAX_DEPTH: usize = 12;
const ROOT_PARENT: usize = usize::MAX;

#[derive(Debug, Serialize)]
pub struct WallRow {
    pub thread: Arc<str>,
    pub stack: Vec<&'static str>,
    /// Exclusive wall ns. A subtree sum gives inclusive wall ns.
    pub weight: u64,
    pub calls: u64,
}

#[derive(Debug, Serialize)]
pub struct WallReport {
    pub unit: &'static str,
    pub rows: Vec<WallRow>,
    pub notes: Vec<&'static str>,
    pub ticks: u64,
    pub observed_ticks: u64,
    pub dropped_ticks: u64,
    pub first_tick: Option<u64>,
    pub last_tick: Option<u64>,
    pub min_tick_us: u64,
}

struct Controller {
    enabled: AtomicBool,
    active: Mutex<Option<Arc<Session>>>,
}

static CONTROL: Controller = Controller::new();

struct Session {
    min_tick_us: u64,
    totals: Mutex<Option<Totals>>,
    contended: AtomicU64,
}

/// Single process-wide capture. Dropping the handle cancels it.
#[must_use]
pub struct WallCapture {
    controller: &'static Controller,
    session: Arc<Session>,
}

impl WallCapture {
    /// Include complete Core tick-loop iterations whose wall time is at least
    /// `min_tick_us`. Standalone simulations have no owner wall boundary.
    pub fn start(min_tick_us: u64) -> Result<Self, String> {
        CONTROL.start(min_tick_us)
    }

    /// Snapshot completed ticks without switching the capture or cutting the
    /// tick currently being measured. Do not copy the interning index.
    pub fn snapshot(&self) -> WallReport {
        let mut nodes = Vec::with_capacity(MAX_PATHS);
        let totals = {
            let slot = self.session.totals.lock();
            let current = slot.as_ref().expect("one capture owner");
            nodes.extend_from_slice(&current.nodes);
            Totals {
                thread: current.thread.clone(),
                nodes,
                observed: current.observed,
                dropped: current.dropped,
                included: current.included,
                first: current.first,
                last: current.last,
                ..Totals::default()
            }
        };
        totals.report(
            self.session.min_tick_us,
            self.session.contended.load(Ordering::Relaxed),
        )
    }

    /// Seal first; expand interned paths on the caller, never on the tick.
    pub fn finish(self) -> Result<WallReport, String> {
        let totals = self
            .session
            .totals
            .lock()
            .take()
            .expect("one capture owner");
        let lost = self.session.contended.load(Ordering::Relaxed);
        let min_tick_us = self.session.min_tick_us;
        drop(self);
        Ok(totals.report(min_tick_us, lost))
    }
}

impl Drop for WallCapture {
    fn drop(&mut self) {
        self.controller.enabled.store(false, Ordering::Release);
        *self.controller.active.lock() = None;
        // Cancellation also seals the old Arc. Do not leave a late tick to
        // merge into, and then deallocate, an abandoned profile.
        self.session.totals.lock().take();
    }
}

impl Controller {
    const fn new() -> Self {
        Self {
            enabled: AtomicBool::new(false),
            active: Mutex::new(None),
        }
    }

    fn start(&'static self, min_tick_us: u64) -> Result<WallCapture, String> {
        if self.enabled.load(Ordering::Acquire) {
            return Err("wall capture already running".into());
        }
        let mut active = self.active.lock();
        if active.is_some() {
            return Err("wall capture already running".into());
        }
        let session = Arc::new(Session {
            min_tick_us,
            totals: Mutex::new(Some(Totals::default())),
            contended: AtomicU64::new(0),
        });
        *active = Some(Arc::clone(&session));
        self.enabled.store(true, Ordering::Release);
        Ok(WallCapture {
            controller: self,
            session,
        })
    }

    fn begin(&self) -> (Instant, Tick) {
        // Bind before taking the wall timestamp. A start during a tick cannot
        // capture its suffix; even an immediate restart gets a different Arc.
        let session = if self.enabled.load(Ordering::Acquire) {
            self.active.try_lock().and_then(|slot| slot.clone())
        } else {
            None
        };
        let start = Instant::now();
        if session.is_some() {
            TREE.with_borrow_mut(|tree| tree.push("tick"));
            RECORDING.set(true);
        }
        (start, Tick(session, PhantomData))
    }
}

pub(crate) fn begin_tick() -> (Instant, Tick) {
    CONTROL.begin()
}

// The Arc is the session identity, not a reference to a replaceable global
// slot. Only this thread may close its scopes or reset its scratch.
pub(crate) struct Tick(Option<Arc<Session>>, PhantomData<Rc<()>>);

impl Tick {
    pub(crate) fn finish(self, tick: u64, wall: Duration) {
        let Some(session) = self.0.as_ref() else {
            return;
        };
        let Some(mut slot) = session.totals.try_lock() else {
            session.contended.fetch_add(1, Ordering::Relaxed);
            return;
        };
        if let Some(totals) = slot.as_mut() {
            totals.observed += 1;
            if wall >= Duration::from_micros(session.min_tick_us) {
                TREE.with_borrow_mut(|tree| {
                    tree.pop(wall);
                    if tree.invalid || tree.depth != 0 || !totals.merge(tick, &mut tree.spans) {
                        totals.dropped += 1;
                    }
                });
            }
        }
    }
}

impl Drop for Tick {
    fn drop(&mut self) {
        if self.0.is_some() {
            // Includes paused iterations, authority failures and unwinding.
            RECORDING.set(false);
            TREE.with_borrow_mut(|tree| {
                tree.spans.clear();
                tree.parent = ROOT_PARENT;
                tree.depth = 0;
                tree.invalid = false;
            });
        }
    }
}

thread_local! {
    static RECORDING: Cell<bool> = const { Cell::new(false) };
    static TREE: RefCell<Tree> = const { RefCell::new(Tree {
        spans: Vec::new(), parent: ROOT_PARENT, depth: 0, invalid: false,
    }) };
}

struct Tree {
    spans: Vec<Span>,
    parent: usize,
    depth: usize,
    invalid: bool,
}

struct Span {
    name: &'static str,
    parent: usize,
    // While open: sum of immediate children. Once closed: exclusive time.
    ns: u64,
}

impl Tree {
    fn push(&mut self, name: &'static str) {
        if self.invalid || self.spans.len() == MAX_SPANS || self.depth == MAX_DEPTH {
            self.invalid = true;
            return;
        }
        self.spans.push(Span {
            name,
            parent: self.parent,
            ns: 0,
        });
        self.parent = self.spans.len() - 1;
        self.depth += 1;
    }

    fn pop(&mut self, elapsed: Duration) {
        if self.invalid {
            return;
        }
        let ns = elapsed.as_nanos() as u64;
        let span = &mut self.spans[self.parent];
        let Some(own) = ns.checked_sub(span.ns) else {
            // Overlapping instrumentation must not inflate a partial tree.
            self.invalid = true;
            return;
        };
        span.ns = own;
        self.parent = span.parent;
        self.depth -= 1;
        if self.parent != ROOT_PARENT {
            self.spans[self.parent].ns += ns;
        }
    }
}

/// A named, synchronous tick-thread interval. No clock read when disabled.
#[must_use]
pub(crate) struct Scope(Option<Instant>, PhantomData<Rc<()>>);

impl Scope {
    #[inline]
    pub(crate) fn new(name: &'static str) -> Self {
        Self::open(name, RECORDING.get().then(Instant::now))
    }

    pub(crate) fn off() -> Self {
        Self(None, PhantomData)
    }

    pub(crate) fn at(name: &'static str, start: Instant) -> Self {
        Self::open(name, RECORDING.get().then_some(start))
    }

    #[inline]
    fn open(name: &'static str, start: Option<Instant>) -> Self {
        if start.is_some() {
            TREE.with_borrow_mut(|tree| tree.push(name));
        }
        Self(start, PhantomData)
    }

    pub(crate) fn enabled(&self) -> bool {
        self.0.is_some()
    }

    /// Close one sibling and open the next at the very same instant.
    pub(crate) fn next(&mut self, name: &'static str) {
        if let Some(start) = &mut self.0 {
            let now = Instant::now();
            TREE.with_borrow_mut(|tree| {
                tree.pop(now - *start);
                tree.push(name);
            });
            *start = now;
        }
    }

    pub(crate) fn leaf(&self, name: &'static str, elapsed: Duration) {
        if self.enabled() {
            TREE.with_borrow_mut(|tree| {
                tree.push(name);
                tree.pop(elapsed);
            });
        }
    }

    pub(crate) fn end(&mut self, end: Instant) {
        if let Some(start) = self.0.take() {
            TREE.with_borrow_mut(|tree| tree.pop(end - start));
        }
    }
}

impl Drop for Scope {
    fn drop(&mut self) {
        if self.enabled() {
            self.end(Instant::now());
        }
    }
}

#[derive(Default)]
struct Totals {
    thread: Option<std::thread::Thread>,
    paths: FxHashMap<(usize, &'static str), usize>,
    nodes: Vec<Node>,
    observed: u64,
    dropped: u64,
    included: u64,
    first: Option<u64>,
    last: Option<u64>,
}

#[derive(Clone)]
struct Node {
    name: &'static str,
    parent: usize,
    ns: u64,
    calls: u64,
}

impl Totals {
    fn merge(&mut self, tick: u64, spans: &mut [Span]) -> bool {
        let current = std::thread::current();
        if self
            .thread
            .as_ref()
            .is_some_and(|owner| owner.id() != current.id())
        {
            return false;
        }
        self.thread.get_or_insert(current);
        // Parent precedes child. Reuse the scratch parent field as the
        // interned path ID. Commit weights only when every path fits.
        for i in 0..spans.len() {
            let Span { name, parent, .. } = spans[i];
            let parent = if parent == ROOT_PARENT {
                ROOT_PARENT
            } else {
                spans[parent].parent
            };
            let id = match self.paths.entry((parent, name)) {
                std::collections::hash_map::Entry::Occupied(entry) => *entry.get(),
                std::collections::hash_map::Entry::Vacant(entry) => {
                    if self.nodes.len() == MAX_PATHS {
                        return false;
                    }
                    let id = self.nodes.len();
                    self.nodes.push(Node {
                        name,
                        parent,
                        ns: 0,
                        calls: 0,
                    });
                    entry.insert(id);
                    id
                }
            };
            spans[i].parent = id;
        }
        for span in spans {
            let node = &mut self.nodes[span.parent];
            node.ns += span.ns;
            node.calls += 1;
        }
        self.included += 1;
        self.first.get_or_insert(tick);
        self.last = Some(tick);
        true
    }

    fn report(self, min_tick_us: u64, lost: u64) -> WallReport {
        let mut rows = Vec::with_capacity(self.nodes.len());
        if let Some(owner) = self.thread {
            let thread: Arc<str> = match owner.name() {
                Some(name) => name.into(),
                None => format!("{:?}", owner.id()).into(),
            };
            for node in &self.nodes {
                if node.calls == 0 {
                    continue;
                }
                let mut stack = vec![node.name];
                let mut parent = node.parent;
                while parent != ROOT_PARENT {
                    let ancestor = &self.nodes[parent];
                    stack.push(ancestor.name);
                    parent = ancestor.parent;
                }
                stack.reverse();
                rows.push(WallRow {
                    thread: Arc::clone(&thread),
                    stack,
                    weight: node.ns,
                    calls: node.calls,
                });
            }
        }
        WallReport {
            unit: "ns",
            rows,
            notes: vec![
                "Tick owner wall only: no inter-tick wait, paused iterations, unfinished ticks or separate worker, network and journal thread stacks.",
                "Self time includes uninstrumented work, waits and instrumentation. Phase laps measure intervals, not individual block or entity calls.",
                "Observed counts complete ticks before filtering. First and last refer to included ticks.",
                "Dropped counts whole ticks lost to capacity, invalid nesting, contention or a different owner, not ticks below the minimum.",
            ],
            ticks: self.included,
            observed_ticks: self.observed + lost,
            dropped_ticks: self.dropped + lost,
            first_tick: self.first,
            last_tick: self.last,
            min_tick_us,
        }
    }
}

#[cfg(test)]
mod tests;
