use super::*;

fn frame(len: usize) -> bytes::Bytes {
    bytes::Bytes::from(vec![7u8; len])
}

#[tokio::test]
async fn queued_bytes_follow_send_and_receive() {
    let (sender, mut receiver) = world_queue(4, 100);
    assert_eq!((sender.capacity(), sender.free_bytes()), (4, 100));
    sender.try_send(frame(30)).unwrap();
    sender.try_send(frame(50)).unwrap();
    assert_eq!(sender.queued_bytes(), 80);
    assert_eq!((sender.capacity(), sender.free_bytes()), (2, 20));
    assert_eq!(receiver.try_recv().unwrap().len(), 30);
    assert_eq!((sender.queued_bytes(), sender.free_bytes()), (50, 50));
    assert_eq!(receiver.recv().await.unwrap().len(), 50);
    assert_eq!((sender.queued_bytes(), receiver.len()), (0, 0));
    assert!(receiver.is_empty());
}

/// The byte bound is planning credit: an oversized frame is still queued
/// (the planner admits one group while any byte credit remains), and the
/// free count saturates instead of wrapping.
#[test]
fn byte_bound_is_soft_and_saturates() {
    let (sender, mut receiver) = world_queue(4, 100);
    sender.try_send(frame(150)).unwrap();
    assert_eq!(sender.free_bytes(), 0);
    receiver.try_recv().unwrap();
    assert_eq!(sender.free_bytes(), 100);
}

/// A refused frame (no slot) leaves the byte count as it was.
#[test]
fn full_frame_slots_refuse_without_counting() {
    let (sender, mut receiver) = world_queue(1, 100);
    sender.try_send(frame(10)).unwrap();
    assert!(matches!(
        sender.try_send(frame(20)),
        Err(TrySendError::Full(_))
    ));
    assert_eq!(sender.queued_bytes(), 10);
    receiver.try_recv().unwrap();
    assert_eq!(sender.queued_bytes(), 0);
    drop(receiver);
    assert!(sender.is_closed());
    assert!(matches!(
        sender.try_send(frame(5)),
        Err(TrySendError::Closed(_))
    ));
    assert_eq!(sender.queued_bytes(), 0);
}

/// A recorder gets the recorder bounds with its configured bytes; anyone
/// else gets the player bounds.
#[test]
fn recorder_and_player_queues_take_their_own_bounds() {
    let config = crate::recorder::RecorderSection {
        world_queue_bytes: 4096,
        ..Default::default()
    };
    let (recorder, _recorder_rx) = world_queue_for(&config, true);
    assert_eq!(
        (recorder.max_capacity(), recorder.free_bytes()),
        (RECORDER_WORLD_QUEUE_FRAMES, 4096)
    );
    let (player, _player_rx) = world_queue_for(&config, false);
    assert_eq!(
        (player.max_capacity(), player.free_bytes()),
        (WORLD_QUEUE_FRAMES, WORLD_QUEUE_BYTES)
    );
}

#[tokio::test]
async fn play_world_head_waits_for_its_reliable_prefix_not_future_traffic() {
    let (tx, rx) = world_queue(8, 100);
    let mut world = rx.for_play();
    let (control, mut reliable) = mpsc::channel(4);
    let state: Arc<parking_lot::Mutex<crate::plan::chunk_batch::ChunkBatchState>> = Arc::default();
    assert!(state.lock().allowance() > 0);
    let bytes = bytes::Bytes::from_static;
    // Both queues become readable between the old reliable poll and
    // the world poll. Split the drain at a write boundary after each item.
    assert_eq!(reliable.try_recv(), Err(TryRecvError::Empty));
    control.try_send(bytes(b"info")).unwrap();
    control.try_send(bytes(b"center")).unwrap();
    tx.try_send_chunk_batch(&[bytes(b"["), bytes(b"chunk"), bytes(b"]")], 1, &state)
        .unwrap();
    assert!(world.ready().await);
    let mut batch = Vec::new();
    for (expected, arriving) in [
        (b"info".as_slice(), b"new1"),
        (b"center".as_slice(), b"new2"),
    ] {
        assert_eq!(world.append_next(&mut reliable, &mut batch), Some(true));
        assert_eq!(batch.as_slice(), expected);
        batch.clear();
        control.try_send(bytes(arriving)).unwrap();
        assert!(world.ready().await);
    }
    assert_eq!(world.append_next(&mut reliable, &mut batch), Some(false));
    assert_eq!(batch.as_slice(), b"[chunk]");
    assert_eq!(tx.queued_bytes(), 0);
    // The non-awaiting drain must take a fresh snapshot too.
    tx.try_send(bytes(b"body")).unwrap();
    batch.clear();
    while world.append_next(&mut reliable, &mut batch).is_some() {}
    assert_eq!(batch.as_slice(), b"new1new2body");
}

#[tokio::test]
async fn play_reset_while_draining_reliable_prefix_fences_unclaimed_batch() {
    let (tx, rx) = world_queue(4, 100);
    let mut world = rx.for_play();
    let (control, mut reliable) = mpsc::channel(4);
    let state: Arc<parking_lot::Mutex<crate::plan::chunk_batch::ChunkBatchState>> = Arc::default();
    assert_eq!(state.lock().allowance(), 9);
    let bytes = bytes::Bytes::from_static;
    control.try_send(bytes(b"old-center")).unwrap();
    tx.try_send_chunk_batch(&[bytes(b"["), bytes(b"old"), bytes(b"]")], 1, &state)
        .unwrap();
    assert!(world.ready().await);
    let mut batch = Vec::new();
    assert_eq!(world.append_next(&mut reliable, &mut batch), Some(true));
    assert_eq!(batch.as_slice(), b"old-center");
    assert_eq!(state.lock().allowance(), 0);
    tx.reset();
    control.try_send(bytes(b"reset")).unwrap();
    tx.try_send(bytes(b"new")).unwrap();
    batch.clear();
    while world.append_next(&mut reliable, &mut batch).is_some() {}
    assert_eq!(batch.as_slice(), b"resetnew");
    assert_eq!(state.lock().allowance(), 9);
    assert_eq!((tx.queued_bytes(), tx.capacity()), (0, 4));
}

#[tokio::test]
async fn reset_discards_only_previous_generation_and_releases_its_credit() {
    let (sender, mut receiver) = world_queue(4, 100);
    let other = sender.clone();
    sender.try_send(frame(30)).unwrap();
    other.reset();
    sender.try_send(frame(50)).unwrap();
    assert_eq!(receiver.recv().await.unwrap().len(), 50);
    assert_eq!((sender.queued_bytes(), sender.capacity()), (0, 4));
    sender.try_send(frame(20)).unwrap();
    sender.reset();
    assert_eq!(receiver.try_recv(), Err(TryRecvError::Empty));
    assert_eq!(sender.queued_bytes(), 0);
    sender.try_send(frame(10)).unwrap();
    assert_eq!(receiver.try_recv().unwrap().len(), 10);
}

#[derive(Clone, Default)]
struct Warnings(Arc<parking_lot::Mutex<Vec<u8>>>);

impl std::io::Write for Warnings {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Warnings {
    fn capture() -> (Self, impl Drop) {
        let log = Self::default();
        let writer = log.clone();
        let subscriber = tracing_subscriber::fmt()
            .with_max_level(tracing::Level::WARN)
            .without_time()
            .with_ansi(false)
            .with_target(false)
            .with_writer(move || writer.clone())
            .finish();
        (log, tracing::subscriber::set_default(subscriber))
    }

    fn take(&self) -> String {
        String::from_utf8(std::mem::take(&mut *self.0.lock())).unwrap()
    }

    fn expect_one(&self, fields: &[&str]) {
        let line = self.take();
        assert_eq!(line.lines().count(), 1, "{line}");
        assert!(line.contains("world queue pressure"), "{line}");
        assert!(!line.contains("private"), "{line}");
        for field in fields {
            assert!(
                line.split_ascii_whitespace().any(|part| part == *field),
                "missing {field}: {line}"
            );
        }
    }
}

async fn advance_ms(ms: u64) {
    tokio::time::advance(std::time::Duration::from_millis(ms)).await;
}

#[tokio::test(start_paused = true)]
async fn pressure_quiet_while_draining_but_reports_a_stalled_writer() {
    let (log, _guard) = Warnings::capture();
    let (tx, mut rx) = world_queue(8, 128);
    for _ in 0..240 {
        tx.try_send(frame(16)).unwrap();
        advance_ms(50).await;
        assert_eq!(tx.free_bytes(), 112);
        assert_eq!(rx.try_recv().unwrap().len(), 16);
        assert_eq!(tx.free_bytes(), 128);
    }
    // No ACK allowance and a closed channel are not queue saturation.
    let state = Arc::default();
    assert!(
        tx.try_send_chunk_batch(&[frame(1), frame(1), frame(1)], 1, &state)
            .is_err()
    );
    let (closed, reader) = world_queue(1, 8);
    closed.try_send(frame(8)).unwrap();
    drop(reader);
    assert!(matches!(
        closed.try_send(frame(8)),
        Err(TrySendError::Closed(_))
    ));
    let _ = closed.free_bytes();
    assert_eq!(log.take(), "");

    tx.try_send(frame(7)).unwrap();
    advance_ms(249).await;
    tx.try_send(frame(12)).unwrap();
    assert_eq!(rx.try_recv().unwrap().len(), 7);
    advance_ms(249).await;
    assert_eq!(tx.free_bytes(), 116);
    assert_eq!(log.take(), "");
    advance_ms(1).await;
    assert_eq!(tx.free_bytes(), 116);
    log.expect_one(&[
        "pressure=early",
        "cause=writer_wait",
        "wait_ms=250",
        "last_taken_wait_ms=249",
        "slots=1",
        "bytes=12",
    ]);
}

#[tokio::test(start_paused = true)]
async fn pressure_detects_a_long_frame_wait_even_just_after_a_partial_drain() {
    let (log, _guard) = Warnings::capture();
    let (tx, mut rx) = world_queue(8, 100);
    tx.try_send(frame(15)).unwrap();
    advance_ms(320).await;
    tx.try_send(frame(5)).unwrap();
    assert_eq!(rx.try_recv().unwrap().len(), 15);
    assert_eq!(tx.free_bytes(), 95);
    log.expect_one(&[
        "pressure=early",
        "cause=frame_wait",
        "wait_ms=0",
        "last_taken_wait_ms=320",
        "direct_frames=1",
        "bytes=5",
    ]);
}

#[tokio::test(start_paused = true)]
async fn pressure_escalates_once_across_clones_and_rearms_without_more_sends() {
    let (log, _guard) = Warnings::capture();
    let (tx, mut rx) = world_queue(4, 100);
    let other = tx.clone();
    tx.try_send(bytes::Bytes::from_static(b"private")).unwrap();
    other.try_send_at(other.generation(), frame(8)).unwrap();
    tx.try_send(frame(9)).unwrap();
    advance_ms(80).await;
    {
        let _scope = tracing::warn_span!("session", player = "private-player").entered();
        assert_eq!(tx.free_bytes(), 76);
        assert_eq!(other.free_bytes(), 76);
    }
    log.expect_one(&[
        "pressure=early",
        "cause=slots",
        "slots=3",
        "slot_limit=4",
        "bytes=24",
        "byte_limit=100",
        "wait_ms=80",
        "direct_frames=2",
        "sampled_frames=1",
    ]);

    other.try_send(frame(11)).unwrap();
    assert!(
        matches!(tx.try_send(frame(55)), Err(TrySendError::Full(rejected)) if rejected == frame(55))
    );
    assert_eq!(other.free_bytes(), 65);
    log.expect_one(&[
        "pressure=full",
        "cause=slot_refused",
        "trigger=direct",
        "requested_slots=1",
        "slots=4",
        "bytes=35",
        "direct_frames=3",
        "sampled_frames=1",
        "wait_ms=80",
    ]);
    advance_ms(9_999).await;
    assert!(matches!(
        other.try_send(frame(1)),
        Err(TrySendError::Full(_))
    ));
    assert_eq!(tx.free_bytes(), 65);
    assert_eq!(log.take(), "");
    advance_ms(1).await;
    assert_eq!(other.free_bytes(), 65);
    log.expect_one(&[
        "pressure=full",
        "cause=slots",
        "trigger=credit",
        "wait_ms=10080",
    ]);
    assert_eq!(
        rx.try_recv().unwrap(),
        bytes::Bytes::from_static(b"private")
    );
    assert_eq!(tx.free_bytes(), 72);
    assert_eq!(log.take(), "");
}

#[tokio::test(start_paused = true)]
async fn pressure_counts_batch_markers_and_motion_then_forgets_cancelled_and_stale_frames() {
    let (log, _guard) = Warnings::capture();
    let (tx, mut rx) = world_queue(16, 100);
    let state: Arc<parking_lot::Mutex<crate::plan::chunk_batch::ChunkBatchState>> = Arc::default();
    assert!(state.lock().allowance() > 0);
    tx.try_send(frame(10)).unwrap();
    tx.try_send_chunk_batch(&[frame(1), frame(64), frame(1)], 1, &state)
        .unwrap();
    let position = PositionGroup::new(frame(8));
    assert_eq!(tx.attach_motion(&position, frame(6)), Ok(None));
    advance_ms(17).await;
    assert_eq!(tx.free_bytes(), 24);
    log.expect_one(&[
        "pressure=early",
        "cause=bytes",
        "slots=4",
        "bytes=76",
        "direct_frames=1",
        "chunk_batch_frames=3",
        "position_frames=0",
    ]);

    tx.try_send_position(&position).unwrap();
    assert_eq!(tx.attach_motion(&position, frame(15)), Ok(None));
    assert_eq!(tx.free_bytes(), 0);
    log.expect_one(&[
        "pressure=full",
        "cause=bytes",
        "slots=5",
        "bytes=105",
        "byte_limit=100",
        "wait_ms=17",
        "direct_frames=1",
        "chunk_batch_frames=3",
        "position_frames=3",
    ]);
    assert_eq!(tx.cancel_position(position), vec![frame(6), frame(15)]);
    tx.reset();
    assert_eq!(rx.try_recv(), Err(TryRecvError::Empty));
    assert_eq!((tx.capacity(), tx.queued_bytes()), (16, 0));
    advance_ms(10_000).await;
    tx.try_send_at(tx.generation(), frame(76)).unwrap();
    assert_eq!(tx.free_bytes(), 24);
    log.expect_one(&[
        "pressure=early",
        "wait_ms=0",
        "last_taken_wait_ms=0",
        "direct_frames=0",
        "sampled_frames=1",
        "chunk_batch_frames=0",
        "position_frames=0",
    ]);
}

#[tokio::test(start_paused = true)]
async fn pressure_reports_refused_groups_without_their_partial_reservations() {
    let (log, _guard) = Warnings::capture();
    let (tx, _rx) = world_queue(4, 100);
    let state: Arc<parking_lot::Mutex<crate::plan::chunk_batch::ChunkBatchState>> = Arc::default();
    assert!(state.lock().allowance() > 0);
    tx.try_send(frame(8)).unwrap();
    tx.try_send(frame(9)).unwrap();
    advance_ms(50).await;
    assert!(
        tx.try_send_chunk_batch(&[frame(1), frame(40), frame(1)], 1, &state)
            .is_err()
    );
    assert_eq!((tx.capacity(), tx.queued_bytes()), (2, 17));
    log.expect_one(&[
        "pressure=full",
        "cause=slot_refused",
        "trigger=chunk_batch",
        "requested_slots=3",
        "slots=2",
        "bytes=17",
        "wait_ms=50",
        "direct_frames=2",
        "chunk_batch_frames=0",
    ]);

    let (other, _other_rx) = world_queue(1, 100);
    other.try_send(frame(10)).unwrap();
    let position = PositionGroup::new(frame(25));
    assert!(matches!(
        other.try_send_position(&position),
        Err(TrySendError::Full(()))
    ));
    assert!(!position.claimed());
    log.expect_one(&[
        "pressure=full",
        "trigger=position",
        "slots=1",
        "bytes=10",
        "position_frames=0",
    ]);
}

thread_local! {
    static CLAIMED: std::cell::Cell<Option<Box<dyn FnOnce()>>> = const { std::cell::Cell::new(None) };
}

pub(super) fn after_claim() {
    if let Some(run) = CLAIMED.take() {
        run();
    }
}

#[test]
fn writer_claim_before_cancel_and_reset_publishes_the_complete_group() {
    let (tx, rx) = world_queue(4, 100);
    let (control, mut reliable) = mpsc::channel(4);
    let bytes = bytes::Bytes::from_static;
    let position = PositionGroup::new(bytes(b"sync"));
    assert_eq!(tx.attach_motion(&position, bytes(b"-a")), Ok(None));
    tx.try_send_position(&position).unwrap();
    assert_eq!(tx.attach_motion(&position, bytes(b"-b")), Ok(None));
    let pump = tx.clone();
    CLAIMED.set(Some(Box::new(move || {
        assert!(pump.cancel_position(position).is_empty());
        pump.reset();
        control.try_send(bytes(b"-reset")).unwrap();
    })));
    let mut world = rx.for_play();
    let mut batch = Vec::new();
    while world.append_next(&mut reliable, &mut batch).is_some() {}
    assert_eq!(batch.as_slice(), b"sync-a-b-reset");
    assert_eq!((tx.queued_bytes(), tx.capacity()), (0, 4));
}

#[test]
fn cancellation_or_stale_generation_never_sends_the_queued_position() {
    for cancel in [true, false] {
        let (tx, mut rx) = world_queue(4, 100);
        let position = PositionGroup::new(frame(8));
        tx.try_send_position(&position).unwrap();
        assert_eq!(tx.attach_motion(&position, frame(6)), Ok(None));
        if cancel {
            assert_eq!(tx.cancel_position(position.clone()), [frame(6)]);
        }
        tx.reset();
        assert_eq!(rx.try_recv(), Err(TryRecvError::Empty));
        assert!(tx.cancel_position(position).is_empty());
        assert_eq!((tx.queued_bytes(), tx.capacity()), (0, 4));
    }
}
