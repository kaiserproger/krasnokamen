//! Connection-local chunk flow control (26.3 PlayerChunkSender metadata).

use std::collections::VecDeque;

// Writer dequeue returns world credit, but the socket and network can still
// hold ten whole batches ahead of a mob move. Keep a separate soft limit
// until client ACK: 188 ms of chunks at 512 KiB/s, leaving room for light,
// other Play traffic and one indivisible chunk. Never move an entity packet
// ahead of its supporting terrain to reduce latency.
const TERRAIN_WINDOW_BYTES: usize = 96 * 1024;

#[derive(Debug, Clone, Copy)]
struct PendingBatch {
    id: u64,
    chunks: usize,
    bytes: usize,
}

#[derive(Debug)]
pub(crate) struct ChunkBatchState {
    desired: f32,
    quota: f32,
    unacknowledged: VecDeque<PendingBatch>,
    in_flight_bytes: usize,
    // Only the last group matters: the writer claims them in FIFO order.
    // ACKs have no wire id and cannot prove a group left the world queue.
    queued_tail: Option<u64>,
    next_batch: u64,
    limit: usize,
    /// Chunk packets per publish at most (`[network] chunks_per_tick_per_player`).
    cap: usize,
}

impl Default for ChunkBatchState {
    fn default() -> Self {
        Self::with_cap(super::CHUNKS_PER_TICK)
    }
}

impl ChunkBatchState {
    pub(crate) fn with_cap(cap: usize) -> Self {
        Self {
            desired: 9.0,
            quota: 0.0,
            unacknowledged: VecDeque::new(),
            in_flight_bytes: 0,
            queued_tail: None,
            next_batch: 0,
            limit: 1,
            cap,
        }
    }

    pub(super) fn terrain_credit(&self) -> usize {
        TERRAIN_WINDOW_BYTES.saturating_sub(self.in_flight_bytes)
    }

    /// One publication advances credit only while another batch is allowed.
    pub(crate) fn allowance(&mut self) -> usize {
        if self.unacknowledged.len() >= self.limit || self.terrain_credit() == 0 {
            return 0;
        }
        self.quota = (self.quota + self.desired).min(self.desired.max(1.0));
        (self.quota.floor() as usize).min(self.cap)
    }

    pub(super) fn awaiting_writer(&self) -> bool {
        self.queued_tail.is_some()
    }

    pub(super) fn pacing(&self) -> (usize, usize, f32) {
        (self.unacknowledged.len(), self.limit, self.quota)
    }

    /// Recheck the actual queue admission, after any intervening ACK.
    pub(crate) fn can_send(&self, chunks: usize) -> bool {
        chunks > 0
            && chunks <= self.cap
            && self.unacknowledged.len() < self.limit
            && self.terrain_credit() > 0
            && chunks as f32 <= self.quota.min(self.desired.max(1.0))
    }

    /// Called under the admission lock, before the queue exposes the group.
    pub(crate) fn sent(&mut self, chunks: usize, bytes: usize) -> u64 {
        let id = self.next_batch;
        self.next_batch = self.next_batch.wrapping_add(1);
        self.unacknowledged
            .push_back(PendingBatch { id, chunks, bytes });
        self.in_flight_bytes += bytes;
        self.queued_tail = Some(id);
        self.quota -= chunks as f32;
        id
    }

    pub(crate) fn acknowledge(&mut self, desired: f32) {
        // Vanilla accepts even an unsolicited ACK. With no wire batch ID a
        // duplicate cannot be distinguished from a legitimate oldest ACK.
        if let Some(batch) = self.unacknowledged.pop_front() {
            self.in_flight_bytes -= batch.bytes;
        }
        self.desired = if desired.is_nan() {
            0.01
        } else {
            desired.clamp(0.01, 64.0)
        };
        if self.unacknowledged.is_empty() {
            self.quota = 1.0;
        }
        self.limit = 10;
    }

    /// The sole writer now owns this entire group, including its finish.
    /// It can no longer be overtaken by a reliable window change. This is
    /// neither a client ACK nor a quota refund.
    pub(crate) fn taken(&mut self, id: u64) {
        if self.queued_tail == Some(id) {
            self.queued_tail = None;
        }
    }

    /// Refund only this never-written group's still-unacknowledged work.
    pub(crate) fn discarded(&mut self, id: u64) {
        self.taken(id);
        if let Some(index) = self.unacknowledged.iter().position(|batch| batch.id == id) {
            let batch = self.unacknowledged.remove(index).unwrap();
            self.in_flight_bytes -= batch.bytes;
            self.quota = (self.quota + batch.chunks as f32).min(self.desired.max(1.0));
        }
    }
}

#[cfg(test)]
#[path = "chunk_batch_tests.rs"]
mod tests;
