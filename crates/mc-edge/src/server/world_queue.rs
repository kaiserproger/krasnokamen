//! Per-connection world queue: a bounded frame FIFO that also counts the
//! bytes it holds.
//!
//! Before each publish the pump reads both as the viewer's world credit.
//! Frame slots are a hard limit. Queued bytes are a soft one: any remaining
//! byte credit admits one more packet group, so a frame larger than the
//! bound still goes out once the queue drains. A competing producer may still
//! consume the last frame slot after planning, so a planned send can fail.
//! Bytes, not frames, are what a slow socket backs up on: the byte bound caps
//! world-view backlog, while the frame bound caps per-frame queue memory.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use tokio::sync::mpsc;
use tokio::sync::mpsc::error::{TryRecvError, TrySendError};

mod pressure;
use pressure::{Pressure, Source};

/// Frame slots of a player's world queue. A full view of a 20,000-unit
/// battle needs about 6,700 moves plus as many head turns per tick (vanilla
/// 3-tick cadence, about 150 KB); on a slower link the byte bound decides
/// how many go out.
pub const WORLD_QUEUE_FRAMES: usize = 16_384;
/// Queued-byte bound of a player's world queue: about 0.8 s of backlog on a
/// 10 Mbit/s link before planning waits for the socket.
pub const WORLD_QUEUE_BYTES: usize = 1 << 20;
/// Frame slots of a recorder's world queue: one complete 20,000-unit tick
/// (moves, heads, swings, hurts) with room for the next.
pub const RECORDER_WORLD_QUEUE_FRAMES: usize = 65_536;

// A move and a head turn per due unit (vanilla 3-tick cadence) for two ticks.
const _: () = assert!(RECORDER_WORLD_QUEUE_FRAMES >= 2 * 2 * 20_000_usize.div_ceil(3));

/// A sync held until its support is queued, plus subsequent self-motion.
/// The writer claims the whole group, or a newer reliable position fence
/// claims only its motion before sending the superseding sync. One winner
/// prevents a delayed correction from zeroing an already delivered impulse.
#[derive(Debug, Clone)]
pub(crate) struct PositionGroup(Arc<parking_lot::Mutex<Option<PositionFrames>>>);

#[derive(Debug)]
struct PositionFrames {
    sync: bytes::Bytes,
    following: Vec<bytes::Bytes>,
    len: usize,
    queued: bool,
}

impl PositionGroup {
    pub(crate) fn new(sync: bytes::Bytes) -> Self {
        let len = sync.len();
        Self(Arc::new(parking_lot::Mutex::new(Some(PositionFrames {
            sync,
            following: Vec::new(),
            len,
            queued: false,
        }))))
    }

    pub(crate) fn claimed(&self) -> bool {
        self.0.lock().is_none()
    }

    fn take(
        &self,
        queued: &Pressure,
        queued_at_ms: Option<u64>,
        current: impl FnOnce() -> bool,
    ) -> Option<PositionFrames> {
        // The pump cancels under this lock before bumping the generation.
        // Once the writer wins, a later reset cannot discard its motion.
        let mut group = self.0.lock();
        let frames = group.take()?;
        let publish = current();
        drop(group);
        if frames.queued {
            queued.taken(
                Source::Position,
                1 + frames.following.len(),
                frames.len,
                queued_at_ms,
            );
        }
        #[cfg(test)]
        if queued_at_ms.is_some() {
            world_queue_tests::after_claim();
        }
        publish.then_some(frames)
    }
}

#[derive(Debug)]
struct WorldFrame {
    source: Source,
    queued_at_ms: u64,
    bytes: bytes::Bytes,
    additional: Vec<bytes::Bytes>,
    byte_len: usize,
    generation: u64,
    position: Option<PositionGroup>,
    // A batch is one indivisible writer item, but consumes all wire frame
    // slots. These unused permits stay charged until the item is taken.
    reservations: Vec<mpsc::OwnedPermit<WorldFrame>>,
    chunk_batch: Option<(
        Arc<parking_lot::Mutex<crate::plan::chunk_batch::ChunkBatchState>>,
        u64,
    )>,
}

/// Producer half; clones share byte accounting and warning intervals.
#[derive(Debug, Clone)]
pub struct WorldSender {
    frames: mpsc::Sender<WorldFrame>,
    queued: Arc<Pressure>,
    byte_bound: usize,
    generation: Arc<AtomicU64>,
}

/// Consumer half, owned by the connection's writer task.
#[derive(Debug)]
pub struct WorldReceiver {
    frames: mpsc::Receiver<WorldFrame>,
    queued: Arc<Pressure>,
    generation: Arc<AtomicU64>,
    batch: std::vec::IntoIter<bytes::Bytes>,
}

/// A world queue of `frames` slots and a soft `bytes` bound.
#[must_use]
pub fn world_queue(frames: usize, bytes: usize) -> (WorldSender, WorldReceiver) {
    let (sender, receiver) = mpsc::channel(frames);
    let queued = Arc::new(Pressure::new());
    let generation = Arc::new(AtomicU64::new(0));
    (
        WorldSender {
            frames: sender,
            queued: Arc::clone(&queued),
            byte_bound: bytes,
            generation: Arc::clone(&generation),
        },
        WorldReceiver {
            frames: receiver,
            queued,
            generation,
            batch: Vec::new().into_iter(),
        },
    )
}

/// The world queue of a new connection: recorder bounds for a recorder
/// ([`crate::recorder`]), player bounds otherwise.
#[must_use]
pub fn world_queue_for(
    config: &crate::recorder::RecorderSection,
    recorder: bool,
) -> (WorldSender, WorldReceiver) {
    if recorder {
        world_queue(RECORDER_WORLD_QUEUE_FRAMES, config.world_queue_bytes)
    } else {
        world_queue(WORLD_QUEUE_FRAMES, WORLD_QUEUE_BYTES)
    }
}

impl WorldSender {
    /// Current dimension generation. Capture it before a payload is sampled
    /// outside the queue (a LOD tile) and pass it to [`Self::try_send_at`], so
    /// a reset while sampling discards the stale frame.
    #[must_use]
    pub fn generation(&self) -> u64 {
        self.generation.load(Ordering::Acquire)
    }

    /// Queue one item (one or more whole frames) when a slot is free. The
    /// byte bound never refuses: it is credit for the planner, not a drop.
    pub fn try_send(&self, frame: bytes::Bytes) -> Result<(), TrySendError<bytes::Bytes>> {
        self.send_frame(self.generation(), frame, Source::Direct)
    }

    /// Queue a frame stamped with `generation`. The writer delivers it only
    /// while that generation is current, so a frame whose payload was sampled
    /// before a reliable dimension reset is dropped instead of applying to
    /// the new dimension.
    pub fn try_send_at(
        &self,
        generation: u64,
        frame: bytes::Bytes,
    ) -> Result<(), TrySendError<bytes::Bytes>> {
        self.send_frame(generation, frame, Source::Sampled)
    }

    fn send_frame(
        &self,
        generation: u64,
        frame: bytes::Bytes,
        source: Source,
    ) -> Result<(), TrySendError<bytes::Bytes>> {
        let len = frame.len();
        // Counted before the receiver can see the frame, so its decrement
        // never runs ahead of this increment.
        let queued_at_ms = self.queued.charge(source, 1, len);
        self.frames
            .try_send(WorldFrame {
                source,
                queued_at_ms,
                bytes: frame,
                additional: Vec::new(),
                byte_len: len,
                generation,
                position: None,
                reservations: Vec::new(),
                chunk_batch: None,
            })
            .map_err(|error| {
                let bytes = self.queued.uncharge(source, 1, len);
                match error {
                    TrySendError::Full(frame) => {
                        self.queued.observe(self, bytes, Some((source, 1)));
                        TrySendError::Full(frame.bytes)
                    }
                    TrySendError::Closed(frame) => TrySendError::Closed(frame.bytes),
                }
            })
    }

    /// A position and its attached movement share one queue item, like a
    /// merged reliable packet. Charge the actual bytes, including additions.
    pub(crate) fn try_send_position(
        &self,
        position: &PositionGroup,
    ) -> Result<(), TrySendError<()>> {
        let slot = self.frames.try_reserve().inspect_err(|error| {
            if matches!(error, TrySendError::Full(())) {
                self.queued
                    .observe(self, self.queued_bytes(), Some((Source::Position, 1)));
            }
        })?;
        let mut payload = position.0.lock();
        let frames = payload.as_mut().expect("unclaimed staged position");
        let queued_at_ms =
            self.queued
                .charge(Source::Position, 1 + frames.following.len(), frames.len);
        frames.queued = true;
        slot.send(WorldFrame {
            source: Source::Position,
            queued_at_ms,
            bytes: bytes::Bytes::new(),
            additional: Vec::new(),
            byte_len: 0,
            generation: self.generation(),
            position: Some(position.clone()),
            reservations: Vec::new(),
            chunk_batch: None,
        });
        Ok(())
    }

    /// Return the frame for ordinary reliable delivery if the writer already
    /// claimed the position; its bytes then precede future reliable writes.
    pub(crate) fn attach_motion(
        &self,
        position: &PositionGroup,
        frame: bytes::Bytes,
    ) -> Result<Option<bytes::Bytes>, ()> {
        let mut payload = position.0.lock();
        let Some(frames) = payload.as_mut() else {
            return Ok(Some(frame));
        };
        if frames.following.len() == crate::fanout::RELIABLE_QUEUE_BOUND {
            return Err(());
        }
        frames.len += frame.len();
        if frames.queued {
            self.queued.charge(Source::Position, 1, frame.len());
        }
        frames.following.push(frame);
        Ok(None)
    }

    pub(crate) fn cancel_position(&self, position: PositionGroup) -> Vec<bytes::Bytes> {
        position
            .take(&self.queued, None, || true)
            .map_or_else(Vec::new, |frames| frames.following)
    }

    /// Reserve every batch frame or queue nothing. A single writer item keeps
    /// framing intact across reliable dimension resets and competing LOD sends.
    pub(crate) fn try_send_chunk_batch(
        &self,
        frames: &[bytes::Bytes],
        chunks: usize,
        state: &Arc<parking_lot::Mutex<crate::plan::chunk_batch::ChunkBatchState>>,
    ) -> Result<(), ()> {
        let mut batch = state.lock();
        if !batch.can_send(chunks) {
            return Err(());
        }
        let mut reservations = Vec::with_capacity(frames.len());
        for _ in frames {
            match self.frames.clone().try_reserve_owned() {
                Ok(permit) => reservations.push(permit),
                Err(TrySendError::Closed(_)) => return Err(()),
                Err(TrySendError::Full(_)) => {
                    // Don't charge this rejected group's temporary permits to
                    // the existing backlog, or log under the admission lock.
                    drop(reservations);
                    drop(batch);
                    self.queued.observe(
                        self,
                        self.queued_bytes(),
                        Some((Source::ChunkBatch, frames.len())),
                    );
                    return Err(());
                }
            }
        }
        let sender = reservations.pop().ok_or(())?;
        let len = frames.iter().map(bytes::Bytes::len).sum();
        let queued_at_ms = self.queued.charge(Source::ChunkBatch, frames.len(), len);
        let id = batch.sent(chunks, len);
        sender.send(WorldFrame {
            source: Source::ChunkBatch,
            queued_at_ms,
            bytes: frames[0].clone(),
            additional: frames[1..].to_vec(),
            byte_len: len,
            generation: self.generation.load(Ordering::Acquire),
            position: None,
            reservations,
            chunk_batch: Some((Arc::clone(state), id)),
        });
        Ok(())
    }

    /// Fence queued world frames before enqueueing a reliable dimension reset.
    /// Frames already taken by the writer precede that reset in its byte stream.
    pub(crate) fn reset(&self) {
        self.generation.fetch_add(1, Ordering::AcqRel);
    }

    /// Free frame slots (includes outstanding reservations, like `mpsc`).
    #[must_use]
    pub fn capacity(&self) -> usize {
        self.frames.capacity()
    }

    #[must_use]
    pub fn max_capacity(&self) -> usize {
        self.frames.max_capacity()
    }

    /// Bytes the planner may still queue before the soft bound.
    #[must_use]
    pub fn free_bytes(&self) -> usize {
        let bytes = self.queued_bytes();
        // The pump samples credit even when exhausted credit stops sends.
        self.queued.observe(self, bytes, None);
        self.byte_bound.saturating_sub(bytes)
    }

    /// Bytes queued and not yet taken by the writer.
    #[must_use]
    pub fn queued_bytes(&self) -> usize {
        self.queued.bytes()
    }

    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.frames.is_closed()
    }
}

/// The writer observes a world item before sampling its reliable predecessors.
/// A biased select alone can poll an empty reliable queue, then see both
/// publications arrive before polling world. Keep the item unclaimed across
/// writes until that finite prefix has gone out; new control traffic cannot
/// indefinitely postpone it.
pub(super) struct PlayWorld {
    rx: WorldReceiver,
    head: Option<WorldFrame>,
    ahead: Option<usize>,
}

impl PlayWorld {
    pub(super) async fn ready(&mut self) -> bool {
        if self.head.is_none() {
            self.head = self.rx.frames.recv().await;
        }
        self.head.is_some()
    }

    /// Append one reliable frame or one complete world group. A generation
    /// reset while draining predecessors still discards the unclaimed group.
    pub(super) fn append_next(
        &mut self,
        reliable: &mut mpsc::Receiver<bytes::Bytes>,
        batch: &mut Vec<u8>,
    ) -> Option<bool> {
        loop {
            if self.head.is_none() {
                self.head = self.rx.frames.try_recv().ok();
            }
            if self.head.is_none() || *self.ahead.get_or_insert_with(|| reliable.len()) > 0 {
                let bytes = reliable.try_recv().ok()?;
                if let Some(left) = &mut self.ahead {
                    *left -= 1;
                }
                batch.extend_from_slice(&bytes);
                return Some(true);
            }
            self.ahead = None;
            let frame = self.head.take().expect("observed world item");
            if let Some(bytes) = self.rx.taken(frame) {
                batch.extend_from_slice(&bytes);
                for bytes in self.rx.batch.by_ref() {
                    batch.extend_from_slice(&bytes);
                }
                return Some(false);
            }
        }
    }
}

impl WorldReceiver {
    pub(super) fn for_play(self) -> PlayWorld {
        PlayWorld {
            rx: self,
            head: None,
            ahead: None,
        }
    }

    /// Next current-generation item; `None` once every sender is gone.
    /// Cancel safe: only stale items can be discarded before another await.
    pub async fn recv(&mut self) -> Option<bytes::Bytes> {
        if let Some(frame) = self.next_in_batch() {
            return Some(frame);
        }
        loop {
            let frame = self.frames.recv().await?;
            if let Some(bytes) = self.taken(frame) {
                return Some(bytes);
            }
        }
    }

    pub fn try_recv(&mut self) -> Result<bytes::Bytes, TryRecvError> {
        if let Some(frame) = self.next_in_batch() {
            return Ok(frame);
        }
        loop {
            let frame = self.frames.try_recv()?;
            if let Some(bytes) = self.taken(frame) {
                return Ok(bytes);
            }
        }
    }

    /// Wire frame slots queued or reserved, including grouped batch frames.
    #[must_use]
    pub fn len(&self) -> usize {
        self.frames.max_capacity() - self.frames.capacity() + self.batch.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.frames.is_empty() && self.batch.len() == 0
    }

    /// The writer drains a taken batch before selecting another queue, so a
    /// reliable dimension reset cannot split its start/chunks/finish sequence.
    pub(crate) fn next_in_batch(&mut self) -> Option<bytes::Bytes> {
        self.batch.next()
    }

    fn taken(&mut self, frame: WorldFrame) -> Option<bytes::Bytes> {
        if let Some(position) = frame.position {
            let frames = position.take(&self.queued, Some(frame.queued_at_ms), || {
                frame.generation == self.generation.load(Ordering::Acquire)
            })?;
            self.batch = frames.following.into_iter();
            return Some(frames.sync);
        }
        self.queued.taken(
            frame.source,
            1 + frame.additional.len(),
            frame.byte_len,
            Some(frame.queued_at_ms),
        );
        // Releasing the reservations here matches an ordinary frame's slot.
        drop(frame.reservations);
        if frame.generation == self.generation.load(Ordering::Acquire) {
            // PlayWorld::append_next drains all of `additional` before it
            // can sample reliable again, even across the write byte limit.
            if let Some((state, id)) = frame.chunk_batch {
                state.lock().taken(id);
            }
            self.batch = frame.additional.into_iter();
            Some(frame.bytes)
        } else {
            if let Some((state, id)) = frame.chunk_batch {
                state.lock().discarded(id);
            }
            None
        }
    }
}

#[cfg(test)]
#[path = "world_queue_tests.rs"]
mod world_queue_tests;
