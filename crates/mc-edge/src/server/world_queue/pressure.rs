//! Observe the credit the pump actually finds at publication, not every
//! transient burst between two publications. A failed slot reservation is
//! evidence of contention even if the writer frees space before that sample.

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use tokio::time::Instant;

use super::WorldSender;

const WARN_INTERVAL_MS: u64 = 10_000;
const STALLED_MS: u64 = 250;

/// Admission paths, not wire IDs. Never inspect, decompress or log a frame.
/// `Sampled` is an externally generation-stamped send (native LOD); `Direct`
/// includes ordinary best-effort traffic, support ACKs and Horizon LOD.
#[derive(Clone, Copy, Debug)]
pub(super) enum Source {
    Direct,
    Sampled,
    ChunkBatch,
    Position,
}

/// Shared by all producers and the writer. Bytes remain the planner's sole
/// byte ledger. Source counts are pending frames, including batch markers
/// and attached motions, not mpsc slots. Like the two credit gauges, these
/// are concurrent samples, not a transaction across sender and writer.
#[derive(Debug)]
pub(super) struct Pressure {
    bytes: AtomicUsize,
    frames: [AtomicUsize; 4],
    origin: Instant,
    progress_ms: AtomicU64,
    last_taken_wait_ms: AtomicU64,
    next_early_ms: AtomicU64,
    next_full_ms: AtomicU64,
}

impl Pressure {
    pub(super) fn new() -> Self {
        Self {
            bytes: AtomicUsize::new(0),
            frames: Default::default(),
            origin: Instant::now(),
            progress_ms: AtomicU64::new(0),
            last_taken_wait_ms: AtomicU64::new(0),
            next_early_ms: AtomicU64::new(0),
            next_full_ms: AtomicU64::new(0),
        }
    }

    fn now_ms(&self) -> u64 {
        self.origin.elapsed().as_millis() as u64
    }

    pub(super) fn bytes(&self) -> usize {
        self.bytes.load(Ordering::Acquire)
    }

    pub(super) fn charge(&self, source: Source, count: usize, len: usize) -> u64 {
        let now = self.now_ms();
        if self.bytes.fetch_add(len, Ordering::AcqRel) == 0 {
            self.progress_ms.store(now, Ordering::Relaxed);
            self.last_taken_wait_ms.store(0, Ordering::Relaxed);
        }
        self.frames[source as usize].fetch_add(count, Ordering::Relaxed);
        now
    }

    /// A failed send rolls back the charge, but is not writer progress.
    pub(super) fn uncharge(&self, source: Source, count: usize, len: usize) -> usize {
        self.frames[source as usize].fetch_sub(count, Ordering::Relaxed);
        self.bytes.fetch_sub(len, Ordering::AcqRel) - len
    }

    /// Keep an actual residence time alongside the ongoing stall. A moving
    /// backlog can have long waits even just after the writer took a group.
    /// Cancellation releases bytes but is not a writer sample.
    pub(super) fn taken(
        &self,
        source: Source,
        count: usize,
        len: usize,
        queued_at_ms: Option<u64>,
    ) {
        if self.uncharge(source, count, len) != 0 {
            let now = self.now_ms();
            self.progress_ms.store(now, Ordering::Relaxed);
            if let Some(queued_at_ms) = queued_at_ms {
                self.last_taken_wait_ms
                    .store(now.saturating_sub(queued_at_ms), Ordering::Relaxed);
            }
        }
    }

    /// One producer wins each interval. Escalation can always break through
    /// an early warning; falling back to early pressure cannot echo a full one.
    fn claim(&self, full: bool, now: u64) -> bool {
        let next = if full {
            &self.next_full_ms
        } else {
            if now < self.next_full_ms.load(Ordering::Relaxed) {
                return false;
            }
            &self.next_early_ms
        };
        let deadline = next.load(Ordering::Relaxed);
        now >= deadline
            && next
                .compare_exchange(
                    deadline,
                    now + WARN_INTERVAL_MS,
                    Ordering::Relaxed,
                    Ordering::Relaxed,
                )
                .is_ok()
    }

    pub(super) fn observe(
        &self,
        sender: &WorldSender,
        bytes: usize,
        refused: Option<(Source, usize)>,
    ) {
        let slot_limit = sender.max_capacity();
        let slots = slot_limit - sender.capacity();
        if refused.is_none() && slots == 0 && bytes == 0 {
            return;
        }
        let byte_limit = sender.byte_bound;
        let now = self.now_ms();
        // Continuous time without a byte release: a lower bound on the
        // oldest outstanding wait, exact for a stopped writer. A partial
        // drain starts a new observation, not a claim about the next head.
        let (wait_ms, last_taken_wait_ms) = if bytes == 0 {
            (0, 0)
        } else {
            (
                now.saturating_sub(self.progress_ms.load(Ordering::Relaxed)),
                self.last_taken_wait_ms.load(Ordering::Relaxed),
            )
        };
        let (full, cause) = if refused.is_some() {
            (true, "slot_refused")
        } else if slots == slot_limit && bytes >= byte_limit {
            (true, "slots_and_bytes")
        } else if slots == slot_limit {
            (true, "slots")
        } else if bytes >= byte_limit {
            (true, "bytes")
        } else if slots >= slot_limit - slot_limit / 4 {
            (false, "slots")
        } else if bytes >= byte_limit - byte_limit / 4 {
            (false, "bytes")
        } else if wait_ms >= STALLED_MS {
            (false, "writer_wait")
        } else if last_taken_wait_ms >= STALLED_MS {
            (false, "frame_wait")
        } else {
            return;
        };
        if sender.is_closed() || !self.claim(full, now) {
            return;
        }
        let pressure = if full { "full" } else { "early" };
        let (trigger, requested_slots) = match refused {
            None => ("credit", 0),
            Some((Source::Direct, n)) => ("direct", n),
            Some((Source::Sampled, n)) => ("sampled", n),
            Some((Source::ChunkBatch, n)) => ("chunk_batch", n),
            Some((Source::Position, n)) => ("position", n),
        };
        let count = |source: Source| self.frames[source as usize].load(Ordering::Relaxed);
        tracing::warn!(
            parent: None,
            pressure = %pressure,
            cause = %cause,
            trigger = %trigger,
            requested_slots,
            slots,
            slot_limit,
            bytes,
            byte_limit,
            wait_ms,
            wait_basis = "no_byte_release",
            last_taken_wait_ms,
            direct_frames = count(Source::Direct),
            sampled_frames = count(Source::Sampled),
            chunk_batch_frames = count(Source::ChunkBatch),
            position_frames = count(Source::Position),
            "world queue pressure"
        );
    }
}
