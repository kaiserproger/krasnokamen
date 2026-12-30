//! Off-tick chunk load/generate workers (ADR 0013: chunk generation/loading
//! runs on pure workers, owned input to owned output, joined at the tick's
//! input step).
//!
//! Workers share the native store's read-only access and immutable inputs;
//! they pull the next job from one bounded demand window. The tick can reorder
//! queued work and revoke a running ticket between stages. A claimed job keeps
//! its credit until its worker returns, even when it returns no column.

use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock, Weak};
use std::thread::JoinHandle;
use std::time::Instant;

use crossbeam_deque::{Injector, Steal};
use mc_world::native::{NativeError, NativeStore};
use mc_world::structure_starts::NativeStart;
use mc_world::{BlockRegistry, Chunk, ChunkGenerator, ChunkPos};
use tokio::sync::oneshot;

mod population;
mod structure;
#[cfg(test)]
mod survey_tests;
pub use population::Population;
pub use structure::StructureCatalog;

/// A stored chunk that cannot be loaded. It must never be replaced by worldgen.
#[derive(Debug, Clone)]
pub struct ChunkLoadError {
    pub dimension: u32,
    pub pos: ChunkPos,
    pub reason: String,
}

impl std::fmt::Display for ChunkLoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "native dimension {} chunk ({}, {}): {}",
            self.dimension, self.pos.x, self.pos.z, self.reason,
        )
    }
}

impl std::error::Error for ChunkLoadError {}

/// Immutable inputs a worker needs: native coverage wins over worldgen.
pub struct ChunkSource {
    pub native: Option<Arc<NativeStore>>,
    pub dimension: u32,
    pub has_skylight: bool,
    pub generator: Arc<dyn ChunkGenerator>,
    pub blocks: Arc<BlockRegistry>,
    pub items: Arc<mc_data::items::ItemRegistry>,
    pub chest_loot: Arc<mc_data::loot::chest_26_1_2::ChestLootCatalog>,
    pub light: Arc<mc_data::block_light::BlockLightTable>,
    pub geometry: mc_world::ChunkGeometry,
    pub population: Option<Population>,
    pub structure_catalog: Option<Arc<StructureCatalog>>,
}

impl ChunkSource {
    /// Generate only when the native store reports no coverage. Failed reads
    /// remain failed, including imported all-air and malformed stored chunks.
    pub fn load_unlit(&self, pos: ChunkPos) -> Result<Produced, ChunkLoadError> {
        self.finish_unlit(pos, self.load_native(pos)?)
    }

    fn finish_unlit(
        &self,
        pos: ChunkPos,
        native: Option<Chunk>,
    ) -> Result<Produced, ChunkLoadError> {
        let (chunk, generated) = match native {
            Some(chunk) => (chunk, false),
            None => (self.generate(pos), true),
        };
        if chunk.pos != pos || chunk.geometry() != self.geometry {
            return Err(self.load_error(
                pos,
                NativeError::Invalid("loaded/generated chunk position or geometry mismatch"),
            ));
        }
        Ok((chunk, generated))
    }

    /// Prepare a validated column for admission or terrain publication.
    pub fn load_or_generate(&self, pos: ChunkPos) -> Result<Produced, ChunkLoadError> {
        let (mut chunk, generated) = self.load_unlit(pos)?;
        self.prepare_light(&mut chunk, generated);
        Ok((chunk, generated))
    }

    fn prepare_light(&self, chunk: &mut Chunk, generated: bool) {
        // A complete pre-upgrade image may still contain daylight in the Nether.
        // Correct the effective copy here: terrain sampling and deferred saves
        // never go through resident light admission. Keep the original base.
        if !chunk.has_skylight && !generated {
            // A missing sky layer must not trigger an isolated rebake of a
            // complete block channel: light from adjacent chunks would be lost.
            // Unlike in-world layers, absent boundary arrays are already final.
            for section in &mut chunk.section_lights {
                if !section
                    .sky
                    .as_ref()
                    .is_some_and(mc_world::LightSection::is_zero)
                {
                    section.sky = Some(mc_world::LightSection::uniform(0));
                    chunk.dirty = true;
                }
            }
            for section in &mut chunk.boundary_section_lights {
                if let Some(sky) = &mut section.sky
                    && !sky.is_zero()
                {
                    *sky = mc_world::LightSection::uniform(0);
                    chunk.dirty = true;
                }
            }
        }
        mc_light::bake_missing(chunk, &self.light);
    }

    fn generate(&self, pos: ChunkPos) -> Chunk {
        let mut chunk = self.generator.generate(pos);
        chunk.has_skylight = self.has_skylight;
        if let Some(population) = &self.population {
            population.populate(&mut chunk);
        }
        chunk
    }

    pub fn load_native(&self, pos: ChunkPos) -> Result<Option<Chunk>, ChunkLoadError> {
        let Some(store) = &self.native else {
            return Ok(None);
        };
        store
            .read_chunk(
                self.dimension,
                pos,
                &self.blocks,
                &self.items,
                &self.chest_loot,
            )
            .and_then(|mut chunk| {
                if let Some(chunk) = &mut chunk {
                    chunk.has_skylight = self.has_skylight;
                    if let Some(catalog) = &self.structure_catalog {
                        catalog.observe(chunk).map_err(NativeError::Source)?;
                    }
                }
                Ok(chunk)
            })
            .map_err(|error| self.load_error(pos, error))
    }

    /// Read local scheduled fluid delays from a cold column's native metadata
    /// without generating an absent chunk or decoding block sections.
    pub fn load_scheduled_fluid_ticks(
        &self,
        pos: ChunkPos,
    ) -> Result<Option<Vec<mc_world::ScheduledFluidTick>>, ChunkLoadError> {
        let Some(store) = &self.native else {
            return Ok(None);
        };
        store
            .read_scheduled_fluid_ticks(self.dimension, pos, &self.blocks)
            .map_err(|error| self.load_error(pos, error))
    }

    /// Resolve the immutable baseline, never the composed gameplay image.
    /// Checkpoints persist new bases, so later captures do not regenerate them.
    pub fn resolve_base(&self, pos: ChunkPos) -> Result<Chunk, ChunkLoadError> {
        let Some(store) = &self.native else {
            return Ok(self.generate(pos));
        };
        store
            .resolve_base(
                self.dimension,
                pos,
                &self.blocks,
                &self.items,
                &self.chest_loot,
                || Ok(Some(self.generate(pos))),
            )
            .and_then(|base| base.ok_or(NativeError::Invalid("missing checkpoint baseline")))
            .map(|mut base| {
                base.has_skylight = self.has_skylight;
                base
            })
            .map_err(|error| self.load_error(pos, error))
    }

    fn load_error(&self, pos: ChunkPos, error: NativeError) -> ChunkLoadError {
        ChunkLoadError {
            dimension: self.dimension,
            pos,
            reason: error.to_string(),
        }
    }
}

/// Bound all produced-but-unadmitted chunks plus queued/running jobs. Admission
/// passes its ready count back to dispatch, so draining the channel cannot
/// accidentally remove backpressure.
pub const READY_LOADS_MAX: usize = 32;
const _: () = assert!(READY_LOADS_MAX <= u32::BITS as usize);

/// One produced chunk and whether it was generated (not read from disk).
pub type Produced = (Chunk, bool);
pub type Ready = (ChunkPos, u64, Result<Produced, ChunkLoadError>);

// The bit identifies a credit, not a position or a ticket modulo 32. Only
// the producer recycles it, after withdrawing the actual Job or joining it.
#[derive(Clone, Copy)]
struct Flight {
    pos: ChunkPos,
    ticket: u64,
    bit: u32,
}

type Loaded = (
    Flight,
    std::thread::Result<Result<Option<Produced>, ChunkLoadError>>,
);

/// Overlapping requests share each metadata read, but each ticket waits for
/// its own dependencies on a worker. Cancelling the first ticket cannot
/// strand a second ticket or publish an unadmitted chunk to the simulation.
pub struct StartProbe {
    pos: ChunkPos,
    name: &'static str,
    result: OnceLock<Result<NativeStart, String>>,
}

impl StartProbe {
    #[must_use]
    pub fn new(pos: ChunkPos, name: &'static str) -> Self {
        Self {
            pos,
            name,
            result: OnceLock::new(),
        }
    }

    /// None until a worker has actually completed this shared read.
    pub fn result(&self) -> Option<Result<NativeStart, &str>> {
        self.result
            .get()
            .map(|read| read.as_ref().copied().map_err(String::as_str))
    }
}

struct Job {
    flight: Flight,
    starts: Vec<Arc<StartProbe>>,
    survey: Option<oneshot::Sender<std::thread::Result<()>>>,
}

impl Job {
    fn read_starts(&self, source: &ChunkSource) {
        let mut reader = None;
        for start in &self.starts {
            start.result.get_or_init(|| {
                let store = source.native.as_ref().ok_or("no native store")?;
                let snapshot = reader.get_or_insert_with(|| store.checkpoint_reader());
                snapshot
                    .as_ref()
                    .map_err(ToString::to_string)?
                    .native_structure_bounds_at(source.dimension, start.pos, start.name)
                    .map_err(|error| error.to_string())
            });
        }
    }

    fn run(
        self,
        source: &ChunkSource,
        revoked: &AtomicU32,
    ) -> Result<Option<Produced>, ChunkLoadError> {
        let stale = || revoked.load(Ordering::Acquire) & self.flight.bit != 0;
        if stale() {
            return Ok(None);
        }
        let native = source.load_native(self.flight.pos)?;
        if stale() {
            return Ok(None);
        }
        let (mut chunk, generated) = source.finish_unlit(self.flight.pos, native)?;
        if stale() {
            return Ok(None);
        }
        source.prepare_light(&mut chunk, generated);
        if !self.starts.is_empty() && !stale() {
            self.read_starts(source);
        }
        Ok(Some((chunk, generated)))
    }
}

struct Survey {
    pos: ChunkPos,
    ticket: u64,
    done: oneshot::Receiver<std::thread::Result<()>>,
}

/// One producer. Only `post` adds work and charges it against READY_LOADS_MAX.
/// A survey repairs an already resident column, so it precedes speculation.
struct Work {
    loads: Injector<Job>,
    survey: Injector<Job>,
    revoked: AtomicU32,
    closed: AtomicBool,
    idle: Box<[AtomicBool]>,
}

impl Work {
    fn new(workers: usize) -> Self {
        Self {
            loads: Injector::new(),
            survey: Injector::new(),
            revoked: AtomicU32::new(0),
            closed: AtomicBool::new(false),
            idle: (0..workers).map(|_| AtomicBool::new(false)).collect(),
        }
    }

    fn claim(&self) -> Steal<Job> {
        self.survey.steal().or_else(|| self.loads.steal())
    }

    fn next(&self, index: usize) -> Option<Job> {
        while !self.closed.load(Ordering::Acquire) {
            match self.claim() {
                Steal::Success(job) => return Some(job),
                Steal::Retry => continue,
                Steal::Empty => {
                    // Advertise before rechecking. A wake between this
                    // check and park leaves a token, not a lost request.
                    self.idle[index].store(true, Ordering::SeqCst);
                    if self.survey.is_empty()
                        && self.loads.is_empty()
                        && !self.closed.load(Ordering::Acquire)
                    {
                        std::thread::park();
                    }
                    self.idle[index].store(false, Ordering::SeqCst);
                }
            }
        }
        None
    }
}

/// A claim always travels with its own world's source and return channel.
struct Worker {
    jobs: Arc<Work>,
    source: Arc<ChunkSource>,
    done: tokio::sync::mpsc::UnboundedSender<Loaded>,
}

impl Worker {
    fn execute(&self, mut job: Job) -> bool {
        if let Some(done) = job.survey.take() {
            let _ = done.send(catch_unwind(AssertUnwindSafe(|| {
                job.read_starts(&self.source)
            })));
            return true;
        }
        let flight = job.flight;
        let chunk = catch_unwind(AssertUnwindSafe(|| {
            job.run(&self.source, &self.jobs.revoked)
        }));
        self.done.send((flight, chunk)).is_ok()
    }
}

struct IdleWindow {
    pools: Box<[Arc<Worker>]>,
    epoch: Instant,
    until_ns: AtomicU64,
}

impl IdleWindow {
    const STOP: u64 = u64::MAX;

    fn run(&self) {
        let mut cursor = 0;
        'turn: loop {
            let limit = self.until_ns.load(Ordering::Acquire);
            if limit == Self::STOP {
                return;
            }
            // No second queue or reserved credits. Rotate after each job, not
            // after draining a dimension. A racing regular worker can win.
            if limit != 0 && self.epoch.elapsed().as_nanos() < u128::from(limit) {
                for _ in 0..self.pools.len() {
                    let pool = &self.pools[cursor];
                    cursor = (cursor + 1) % self.pools.len();
                    if !pool.jobs.closed.load(Ordering::Acquire)
                        && let Steal::Success(job) = pool.jobs.claim()
                    {
                        pool.execute(job);
                        continue 'turn;
                    }
                }
            }
            std::thread::park();
        }
    }
}

/// One extra consumer across the tick owner's worlds, awake only during
/// an existing pacing wait. Offline and blocking producers never start it.
pub struct IdleLoader {
    window: Arc<IdleWindow>,
    thread: Option<JoinHandle<()>>,
}

impl IdleLoader {
    pub fn spawn<'a>(loaders: impl IntoIterator<Item = &'a ChunkLoader>) -> Self {
        let window = Arc::new(IdleWindow {
            pools: loaders
                .into_iter()
                .map(|loader| loader.worker.upgrade().expect("chunk loader workers alive"))
                .collect(),
            epoch: Instant::now(),
            until_ns: AtomicU64::new(0),
        });
        let worker = Arc::clone(&window);
        let thread = std::thread::Builder::new()
            .name("chunk-load-idle".into())
            .spawn(move || worker.run())
            .expect("spawn idle chunk loader");
        Self {
            window,
            thread: Some(thread),
        }
    }

    /// A wake or an early return ends the grant. Never wait for an in-progress
    /// claim: like any ordinary worker it retains its credit through join.
    pub fn lend_until(&mut self, deadline: Instant) -> Option<impl Drop + '_> {
        struct Grant<'a>(&'a AtomicU64);
        impl Drop for Grant<'_> {
            fn drop(&mut self) {
                self.0.store(0, Ordering::Release);
            }
        }
        if self
            .window
            .pools
            .iter()
            .all(|p| p.jobs.loads.is_empty() && p.jobs.survey.is_empty())
            || deadline <= Instant::now()
        {
            return None;
        }
        let until = deadline.duration_since(self.window.epoch).as_nanos() as u64;
        self.window.until_ns.store(until, Ordering::Release);
        self.thread.as_ref().unwrap().thread().unpark();
        Some(Grant(&self.window.until_ns))
    }
}

impl Drop for IdleLoader {
    fn drop(&mut self) {
        self.window
            .until_ns
            .store(IdleWindow::STOP, Ordering::Release);
        let thread = self.thread.take().unwrap();
        thread.thread().unpark();
        let _ = thread.join();
    }
}

/// Fixed pool of chunk workers with one producer of jobs and one consumer of
/// results, used by both the live world and offline pregeneration.
pub struct ChunkLoader {
    jobs: Arc<Work>,
    worker: Weak<Worker>,
    next_worker: usize,
    done: tokio::sync::mpsc::UnboundedReceiver<Loaded>,
    // Submission order, minus joined and withdrawn jobs. The unclaimed
    // injector tail is always a suffix, even with out-of-order completion.
    pending: Vec<Flight>,
    occupied: u32,
    workers: Vec<JoinHandle<()>>,
    native: bool,
    survey: Option<Survey>,
}

impl ChunkLoader {
    pub fn spawn(source: Arc<ChunkSource>, workers: usize) -> Self {
        let (done_tx, done) = tokio::sync::mpsc::unbounded_channel();
        let jobs = Arc::new(Work::new(workers.max(1)));
        let worker = Arc::new(Worker {
            jobs: Arc::clone(&jobs),
            source,
            done: done_tx,
        });
        let mut handles = Vec::new();
        for index in 0..workers.max(1) {
            let worker = Arc::clone(&worker);
            handles.push(
                std::thread::Builder::new()
                    .name(format!("chunk-load-{index}"))
                    .spawn(move || {
                        while let Some(job) = worker.jobs.next(index) {
                            if !worker.execute(job) {
                                return;
                            }
                        }
                    })
                    .expect("spawn chunk loader thread"),
            );
        }
        Self {
            jobs,
            worker: Arc::downgrade(&worker),
            next_worker: 0,
            done,
            pending: Vec::with_capacity(READY_LOADS_MAX),
            occupied: 0,
            workers: handles,
            native: worker.source.native.is_some(),
            survey: None,
        }
    }

    /// Publish one request without waiting for a worker or its next tick.
    /// `false` means the shared outstanding-work bound has been reached.
    pub fn try_submit(&mut self, pos: ChunkPos, ticket: u64, ready: usize) -> bool {
        self.try_submit_with_starts(pos, ticket, ready, Vec::new())
    }

    /// Read optional neighbouring native start metadata under the same job
    /// and queue bounds, never generating a missing neighbour.
    pub fn try_submit_with_starts(
        &mut self,
        pos: ChunkPos,
        ticket: u64,
        ready: usize,
        starts: Vec<Arc<StartProbe>>,
    ) -> bool {
        let flight = Flight {
            pos,
            ticket,
            bit: (!self.occupied).isolate_lowest_one(),
        };
        if !self.post(
            Job {
                flight,
                starts,
                survey: None,
            },
            ready,
        ) {
            return false;
        }
        self.occupied |= flight.bit;
        self.pending.push(flight);
        true
    }

    /// A synchronous checkpoint admission already has the chunk. Reuse the
    /// same bounded queues to fetch only the missing neighbourhood, never a
    /// second block image. At most one such job can be outstanding per pool.
    pub fn try_survey(
        &mut self,
        pos: ChunkPos,
        ticket: u64,
        ready: usize,
        starts: Vec<Arc<StartProbe>>,
    ) -> bool {
        if !self.native || self.survey.is_some() {
            return false;
        }
        let (tx, done) = oneshot::channel();
        if !self.post(
            Job {
                flight: Flight {
                    pos,
                    ticket,
                    bit: 0,
                },
                starts,
                survey: Some(tx),
            },
            ready,
        ) {
            return false;
        }
        self.survey = Some(Survey { pos, ticket, done });
        true
    }

    pub fn surveying(&self) -> bool {
        self.survey.is_some()
    }

    /// `blocking` is reserved for the offline/initial-load barrier. Returning
    /// the ticket signals completion, not success: the caller resolves each
    /// shared StartProbe and quarantines missing as well as failed reads.
    pub fn join_survey(&mut self, blocking: bool) -> Option<(ChunkPos, u64)> {
        let survey = self.survey.as_mut()?;
        let (pos, ticket) = (survey.pos, survey.ticket);
        let result = if blocking {
            self.survey.take()?.done.blocking_recv().ok()
        } else {
            let result = match survey.done.try_recv() {
                Ok(result) => Some(result),
                Err(oneshot::error::TryRecvError::Empty) => return None,
                Err(oneshot::error::TryRecvError::Closed) => None,
            };
            self.survey = None;
            result
        };
        match result {
            Some(Ok(())) => {}
            Some(Err(panic)) => resume_unwind(panic),
            None => tracing::error!(
                ?pos,
                ticket,
                "chunk start survey worker closed without a result"
            ),
        }
        Some((pos, ticket))
    }

    fn post(&mut self, job: Job, ready: usize) -> bool {
        if (!self.native && !job.starts.is_empty())
            || self.pending() + ready + usize::from(self.surveying()) >= READY_LOADS_MAX
        {
            return false;
        }
        if job.survey.is_some() {
            self.jobs.survey.push(job);
        } else {
            self.jobs.loads.push(job);
        }
        for _ in 0..self.workers.len() {
            let index = self.next_worker;
            self.next_worker = (index + 1) % self.workers.len();
            if self.jobs.idle[index].swap(false, Ordering::SeqCst) {
                self.workers[index].thread().unpark();
                break;
            }
        }
        true
    }

    /// Revoke one exact outstanding request. A racing claimant may have
    /// passed its last cancellation point; join still rejects its result.
    pub fn revoke(&mut self, pos: ChunkPos, ticket: u64) {
        if let Some(flight) = self
            .pending
            .iter()
            .find(|f| (f.pos, f.ticket) == (pos, ticket))
        {
            self.jobs.revoked.fetch_or(flight.bit, Ordering::Release);
        }
    }

    /// Scheduling hint only: workers can claim more of this prefix at any
    /// time. Ask about coverage only for gaps (running, ready or cached).
    pub fn queue_matches(
        &self,
        mut demand: impl Iterator<Item = ChunkPos>,
        covered: impl Fn(ChunkPos) -> bool,
    ) -> bool {
        let first = self.pending.len() - self.jobs.loads.len();
        let revoked = self.jobs.revoked.load(Ordering::Relaxed);
        for flight in &self.pending[first..] {
            if revoked & flight.bit != 0 {
                return false;
            }
            loop {
                let Some(pos) = demand.next() else {
                    return false;
                };
                if pos == flight.pos {
                    break;
                }
                if !covered(pos) {
                    return false;
                }
            }
        }
        true
    }

    /// Transfer only unclaimed jobs, including their start reservations, to
    /// the producer for reordering. A racing claimant retains its credit.
    pub fn recall_queued(&mut self, mut take: impl FnMut(ChunkPos, u64, Vec<Arc<StartProbe>>)) {
        for _ in 0..self.pending() {
            match self.jobs.loads.steal() {
                Steal::Empty => break,
                Steal::Retry => continue,
                Steal::Success(job) => {
                    self.release(job.flight);
                    take(job.flight.pos, job.flight.ticket, job.starts);
                }
            }
        }
    }

    fn release(&mut self, flight: Flight) -> bool {
        let index = self
            .pending
            .iter()
            .position(|f| f.bit == flight.bit)
            .unwrap();
        self.pending.remove(index);
        self.occupied &= !flight.bit;
        // Only the producer mutates this mask. Don't invalidate workers'
        // shared read cache line when returning an ordinary live credit.
        let revoked = self.jobs.revoked.load(Ordering::Relaxed);
        if revoked & flight.bit == 0 {
            return false;
        }
        self.jobs
            .revoked
            .store(revoked & !flight.bit, Ordering::Relaxed);
        true
    }

    fn join(&mut self, (flight, result): Loaded) -> Option<Ready> {
        let revoked = self.release(flight);
        let result = match result {
            Ok(chunk) => chunk,
            Err(panic) => resume_unwind(panic),
        };
        if revoked {
            return None;
        }
        result
            .transpose()
            .map(|image| (flight.pos, flight.ticket, image))
    }

    /// Finished loads since the last call; never blocks.
    pub fn drain(&mut self) -> Vec<Ready> {
        let mut out = Vec::new();
        while let Ok(loaded) = self.done.try_recv() {
            if let Some(ready) = self.join(loaded) {
                out.push(ready);
            }
        }
        out
    }

    pub fn pending(&self) -> usize {
        self.pending.len()
    }

    /// Join exactly one credit, including a revoked worker's empty return.
    /// For blocking admission only, never on the tick.
    pub fn recv_event(&mut self) -> Option<Ready> {
        let loaded = self
            .done
            .blocking_recv()
            .expect("chunk loader workers alive");
        self.join(loaded)
    }

    /// Offline producers without revocation expect an image for every job.
    pub fn recv(&mut self) -> Ready {
        self.recv_event().expect("load was revoked")
    }
}

impl Drop for ChunkLoader {
    fn drop(&mut self) {
        // Do not start the abandoned tail during shutdown.
        self.jobs.closed.store(true, Ordering::Release);
        for worker in &self.workers {
            worker.thread().unpark();
        }
        self.done.close();
        for worker in self.workers.drain(..) {
            let _ = worker.join();
        }
    }
}
