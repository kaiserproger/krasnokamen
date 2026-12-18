use super::*;
use std::time::Duration;

#[test]
fn pending_join_reserves_capacity_until_retirement_finishes() {
    let registry = ConnectionRegistry::new();
    let a = registry.alloc_id();
    let b = registry.alloc_id();
    let policy = |full: bool| full.then(|| serde_json::json!({"text":"full"}));
    assert!(registry.admit(a, 1, policy).is_none());
    assert_eq!(registry.len(), 0, "pending Join has no Play handles yet");
    assert!(registry.admit(b, 1, policy).is_some());
    registry.remove(a);
    assert!(
        registry.admit(b, 1, policy).is_some(),
        "queued Leave retains capacity"
    );
    registry.finish(a);
    assert!(registry.admit(b, 1, policy).is_none());
}

#[test]
fn retired_connections_never_recreate_join_or_reliable_stashes() {
    let registry = ConnectionRegistry::new();
    let id = registry.joining_id();
    registry.remove(id);
    let joined = JoinedSpawn {
        entity: mc_domain::EntityId(1),
        position: [0.0; 3],
        rotation: [0.0, 0.0],
        game_mode: 0,
        selected_slot: 0,
        dimension: Default::default(),
    };
    registry.stash_join(id, joined);
    registry.stash_disconnect_reason(id, "late kick".into());
    let mut changes = vec![mc_core::boundary::PlayerChange::Chat {
        message: "late".into(),
    }];
    assert!(registry.handles_or_stash(id, &mut changes).is_none());
    assert!(changes.is_empty());
    assert!(registry.take_join(id).is_none());
    assert!(registry.take_disconnect_reason(id).is_none());
    assert!(registry.inner.lock().pending_reliable.is_empty());
}

async fn writer_pair() -> (
    crate::connection::Connection,
    crate::connection::PlayReader,
    tokio::task::JoinHandle<(&'static str, Option<String>)>,
    mpsc::Sender<i64>,
    mpsc::Sender<bytes::Bytes>,
    WorldSender,
    Arc<ConnectionRegistry>,
) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let client = TcpStream::connect(listener.local_addr().unwrap())
        .await
        .unwrap();
    let (socket, _) = listener.accept().await.unwrap();
    let (reader, writer) = crate::connection::Connection::new(socket).into_play_halves();
    let (reply_tx, reply_rx) = mpsc::channel(1);
    let (reliable_tx, reliable_rx) = mpsc::channel(1);
    let (world_tx, world_rx) = world_queue(1, WORLD_QUEUE_BYTES);
    let registry = Arc::new(ConnectionRegistry::new());
    let task = tokio::spawn(play_writer(
        writer,
        Arc::new(NetCounters::new()),
        Arc::clone(&registry),
        ConnectionId(1),
        uuid::Uuid::nil(),
        PlayReceivers {
            reliable: reliable_rx,
            world: world_rx,
            dh: mpsc::channel(1).1,
            keepalive: reply_rx,
        },
    ));
    (
        crate::connection::Connection::new(client),
        reader,
        task,
        reply_tx,
        reliable_tx,
        world_tx,
        registry,
    )
}

#[tokio::test]
async fn keepalive_reply_records_latency_for_the_batched_broadcast() {
    use mc_protocol::packets::play::ClientboundKeepAlive;
    let (mut client, _reader, _task, replies, _reliable, _world, registry) = writer_pair().await;
    tokio::time::pause();
    let frame = client.read_frame_play().await.unwrap();
    let challenge = ClientboundKeepAlive::decode(&mut &frame.body[..]).unwrap();
    tokio::time::advance(Duration::from_millis(160)).await;
    replies.send(challenge.id).await.unwrap();
    tokio::task::yield_now().await;
    // A keepalive reply only records the smoothed latency for the pump's
    // batched broadcast (vanilla PlayerList cadence); it writes no per-reply
    // PlayerInfoUpdate to the socket.
    let latencies = registry.latencies();
    assert_eq!(latencies.len(), 1);
    assert_eq!(latencies[0].0, uuid::Uuid::nil());
    assert!(latencies[0].1 >= 40);
    assert!(
        tokio::time::timeout(Duration::ZERO, client.read_frame_play())
            .await
            .is_err(),
        "no per-reply player-info frame on the wire"
    );
}

#[tokio::test]
async fn keepalive_reply_does_not_fan_out_latency_per_reply() {
    use mc_protocol::packets::play::ClientboundKeepAlive;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let client = TcpStream::connect(listener.local_addr().unwrap())
        .await
        .unwrap();
    let (socket, _) = listener.accept().await.unwrap();
    let (_, writer) = crate::connection::Connection::new(socket).into_play_halves();
    let registry = Arc::new(ConnectionRegistry::new());
    let self_id = registry.joining_id();
    let (self_tx, mut self_rx) = mpsc::channel(4);
    registry
        .register(
            self_id,
            ConnectionHandles::new(
                self_tx,
                world_queue(1, WORLD_QUEUE_BYTES).0,
                crate::plan::CHUNKS_PER_TICK,
            ),
            || 0,
        )
        .unwrap();
    let other = registry.joining_id();
    let (other_tx, mut other_rx) = mpsc::channel(4);
    registry
        .register(
            other,
            ConnectionHandles::new(
                other_tx,
                world_queue(1, WORLD_QUEUE_BYTES).0,
                crate::plan::CHUNKS_PER_TICK,
            ),
            || 0,
        )
        .unwrap();
    let (replies, reply_rx) = mpsc::channel(1);
    let (_reliable, reliable_rx) = mpsc::channel(1);
    let (_world, world_rx) = world_queue(1, WORLD_QUEUE_BYTES);
    let profile = uuid::Uuid::from_u128(42);
    let _task = tokio::spawn(play_writer(
        writer,
        Arc::new(NetCounters::new()),
        Arc::clone(&registry),
        self_id,
        profile,
        PlayReceivers {
            reliable: reliable_rx,
            world: world_rx,
            dh: mpsc::channel(1).1,
            keepalive: reply_rx,
        },
    ));
    let mut client = crate::connection::Connection::new(client);
    tokio::time::pause();
    let frame = client.read_frame_play().await.unwrap();
    let challenge = ClientboundKeepAlive::decode(&mut &frame.body[..]).unwrap();
    tokio::time::advance(Duration::from_millis(160)).await;
    replies.send(challenge.id).await.unwrap();
    tokio::task::yield_now().await;
    // Regression fence: a keepalive reply must not fan a PlayerInfoUpdate out
    // to other connections' reliable queues — at 1000 players that per-reply
    // fan-out filled the 512-slot reliable bound of a slow reader in seconds
    // and the delivery policy disconnected it.
    assert!(other_rx.try_recv().is_err());
    assert!(self_rx.try_recv().is_err());
}

#[test]
fn measured_latency_broadcasts_batched_at_vanilla_cadence() {
    use mc_protocol::frame::{Compression, try_decode_frame};
    use mc_protocol::packets::play::{PlayerInfoActions, PlayerInfoUpdate};
    let registry = Arc::new(ConnectionRegistry::new());
    let a = registry.joining_id();
    let (a_tx, mut a_rx) = mpsc::channel(4);
    registry
        .register(
            a,
            ConnectionHandles::new(
                a_tx,
                world_queue(1, WORLD_QUEUE_BYTES).0,
                crate::plan::CHUNKS_PER_TICK,
            ),
            || 0,
        )
        .unwrap();
    let b = registry.joining_id();
    let (b_tx, mut b_rx) = mpsc::channel(4);
    let filler_tx = b_tx.clone();
    registry
        .register(
            b,
            ConnectionHandles::new(
                b_tx,
                world_queue(1, WORLD_QUEUE_BYTES).0,
                crate::plan::CHUNKS_PER_TICK,
            ),
            || 0,
        )
        .unwrap();
    let (pa, pb) = (uuid::Uuid::from_u128(42), uuid::Uuid::from_u128(43));
    let counters = NetCounters::new();
    let mut connections = std::collections::HashMap::new();
    connections.insert(a, registry.get(a).unwrap());
    connections.insert(b, registry.get(b).unwrap());
    let entries = |rx: &mut mpsc::Receiver<bytes::Bytes>| {
        let wire = rx.try_recv().unwrap();
        let mut wire = bytes::BytesMut::from(&wire[..]);
        let frame = try_decode_frame(&mut wire, Compression::Threshold(256))
            .unwrap()
            .unwrap();
        assert_eq!(frame.id, PlayerInfoUpdate::ID);
        let update = PlayerInfoUpdate::decode(&mut &frame.body[..]).unwrap();
        assert_eq!(update.actions, PlayerInfoActions::UPDATE_LATENCY);
        update
            .entries
            .iter()
            .map(|entry| (entry.profile_id, entry.latency))
            .collect::<Vec<_>>()
    };
    // Vanilla 26.3 PlayerList.tick: one UPDATE_LATENCY listing every player
    // per 601 ticks, to every player, whether or not a latency changed.
    registry.set_latency(a, pa, 41);
    registry.set_latency(b, pb, 50);
    broadcast_latencies(&registry, &counters, &mut connections, 600);
    assert!(b_rx.try_recv().is_err(), "off-cadence tick sends nothing");
    broadcast_latencies(&registry, &counters, &mut connections, 601);
    for rx in [&mut a_rx, &mut b_rx] {
        assert_eq!(entries(rx), vec![(pa, 41), (pb, 50)]);
        assert!(rx.try_recv().is_err(), "one frame per interval");
    }
    broadcast_latencies(&registry, &counters, &mut connections, 1202);
    assert_eq!(entries(&mut a_rx), vec![(pa, 41), (pb, 50)]);
    assert_eq!(entries(&mut b_rx), vec![(pa, 41), (pb, 50)]);

    // A full reliable queue still disconnects the victim (policy unchanged).
    for _ in 0..4 {
        filler_tx
            .try_send(bytes::Bytes::from_static(b"filler"))
            .unwrap();
    }
    broadcast_latencies(&registry, &counters, &mut connections, 1803);
    assert!(registry.get(b).is_none(), "overflow victim disconnects");
    assert_eq!(
        counters
            .reliable_drops
            .load(std::sync::atomic::Ordering::Relaxed),
        1
    );
    assert!(a_rx.try_recv().is_ok(), "healthy connections still receive");
}

#[test]
fn keepalive_latency_uses_weighted_round_trip() {
    assert_eq!(smooth_latency(0, 160), 40);
    assert_eq!(smooth_latency(40, 80), 50);
}

#[tokio::test]
async fn keepalive_requires_matching_echo_and_times_out_quiet_readers() {
    let (mut client, _reader, task, replies, _reliable, _world, _registry) = writer_pair().await;
    tokio::time::pause();
    let frame = client.read_frame_play().await.unwrap();
    assert_eq!(
        frame.id,
        mc_protocol::packets::play::ClientboundKeepAlive::ID
    );
    let mut body = frame.body;
    let first = mc_protocol::packets::play::ClientboundKeepAlive::decode(&mut body).unwrap();
    replies.send(first.id).await.unwrap();
    // A reply only records latency for the batched broadcast; no per-reply
    // PlayerInfoUpdate is written, so the next wire frame is the next challenge.
    let frame = client.read_frame_play().await.unwrap();
    let mut body = frame.body;
    let second = mc_protocol::packets::play::ClientboundKeepAlive::decode(&mut body).unwrap();
    assert_ne!(
        first.id, second.id,
        "even a paused core produces fresh challenges"
    );
    // No echo for the second challenge. Ordinary outgoing traffic cannot renew it.
    tokio::time::advance(Duration::from_secs(30)).await;
    assert_eq!(task.await.unwrap().0, "keepalive-timeout");
}

#[tokio::test]
async fn keepalive_rejects_unsolicited_reply() {
    let (_client, _reader, task, replies, _reliable, _world, _registry) = writer_pair().await;
    replies.send(99).await.unwrap();
    assert_eq!(task.await.unwrap().0, "keepalive-invalid-reply");
}

#[tokio::test]
async fn checkpoint_wait_keeps_play_echoes_live_and_preserves_queued_input_order() {
    use mc_protocol::packets::play::{
        ClientboundKeepAlive, ServerboundChatCommand, ServerboundKeepAlive,
    };
    let (mut client, mut reader, writer, replies, _reliable, _world, _registry) =
        writer_pair().await;
    tokio::time::pause();
    let (finish, completion) = tokio::sync::oneshot::channel::<()>();
    let waiting = tokio::spawn(async move {
        let mut pending = PendingPlayFrames::default();
        let mut limiter = PacketLimiter::new(&Default::default());
        let result = await_play_operation(
            completion,
            &mut reader,
            &replies,
            &mut pending,
            &mut limiter,
        )
        .await;
        (result, pending)
    });
    for command in ["first", "second"] {
        client
            .send_packet(&ServerboundChatCommand {
                command: command.into(),
            })
            .await
            .unwrap();
    }
    // The checkpoint completion remains withheld for four 15-second heartbeat
    // intervals: longer than both the observed 45s save and the 30s echo deadline.
    for _ in 0..4 {
        tokio::time::advance(Duration::from_secs(15)).await;
        tokio::time::resume();
        let frame = client
            .read_frame_play()
            .await
            .expect("checkpoint wait must not close a responsive peer");
        assert_eq!(frame.id, ClientboundKeepAlive::ID);
        let challenge = ClientboundKeepAlive::decode(&mut &frame.body[..]).unwrap();
        client
            .send_packet(&ServerboundKeepAlive { id: challenge.id })
            .await
            .unwrap();
        // The reply only records latency for the pump's batched broadcast;
        // no per-reply PlayerInfoUpdate is written to the socket.
        tokio::time::pause();
    }
    finish.send(()).unwrap();
    let (result, mut pending) = waiting.await.unwrap();
    result.unwrap().unwrap();
    for expected in ["first", "second"] {
        let frame = pending
            .pop_front()
            .expect("queued gameplay frame")
            .into_frame()
            .unwrap();
        assert_eq!(frame.id, ServerboundChatCommand::ID);
        let command = ServerboundChatCommand::decode(&mut &frame.body[..]).unwrap();
        assert_eq!(command.command, expected);
    }
    assert!(pending.is_empty());
    writer.abort();
    let _ = writer.await;
}

#[tokio::test]
async fn completed_admin_operation_does_not_prefetch_play_input() {
    use mc_protocol::packets::play::ServerboundChatCommand;
    let (mut client, mut reader, writer, replies, _reliable, _world, _registry) =
        writer_pair().await;
    client
        .send_packet(&ServerboundChatCommand {
            command: "next".into(),
        })
        .await
        .unwrap();
    let mut pending = PendingPlayFrames::default();
    let mut limiter = PacketLimiter::new(&Default::default());
    await_play_operation(
        std::future::ready(()),
        &mut reader,
        &replies,
        &mut pending,
        &mut limiter,
    )
    .await
    .unwrap();
    assert!(
        pending.is_empty(),
        "immediate completion keeps the ordinary path"
    );
    let frame = reader.read_frame().await.unwrap().into_frame().unwrap();
    assert_eq!(frame.id, ServerboundChatCommand::ID);
    writer.abort();
    let _ = writer.await;
}

#[tokio::test]
async fn pending_admin_input_budget_fails_explicitly_instead_of_dropping_frames() {
    use mc_protocol::packets::play::ServerboundChatCommand;
    let (mut client, mut reader, writer, replies, _reliable, _world, _registry) =
        writer_pair().await;
    let waiting = tokio::spawn(async move {
        let mut pending = PendingPlayFrames::default();
        let mut limiter = PacketLimiter::new(&Default::default());
        await_play_operation(
            std::future::pending::<()>(),
            &mut reader,
            &replies,
            &mut pending,
            &mut limiter,
        )
        .await
    });
    let command = ServerboundChatCommand {
        command: "x".repeat(32700),
    };
    for _ in 0..40 {
        if client.send_packet(&command).await.is_err() {
            break;
        }
    }
    let error = waiting.await.unwrap().unwrap_err();
    assert_eq!(
        error.to_string(),
        "Too much pending input while an administrative command is running (1 MiB limit)"
    );
    writer.abort();
    let _ = writer.await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn edge_kick_flushes_terminal_packet_after_an_earlier_reliable_batch() {
    use mc_protocol::frame::Compression;
    use mc_protocol::packets::play::{ClientboundKeepAlive, PlayDisconnect};
    let root = tempfile::tempdir().unwrap();
    let server = crate::console::tests::server(root.path());
    let text = format!(
        "Pending administrative input exceeded its limit: {}",
        "x".repeat(60000)
    );
    for _ in 0..32 {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let socket = TcpStream::connect(listener.local_addr().unwrap())
            .await
            .unwrap();
        let (peer, _) = listener.accept().await.unwrap();
        let mut peer = crate::connection::Connection::new(peer);
        peer.set_compression(Compression::Threshold(256));
        let (_reader, writer) = peer.into_play_halves();
        let mut client = crate::connection::Connection::new(socket);
        client.set_compression(Compression::Threshold(256));
        let id = server.connections.joining_id();
        let (reliable, reliable_rx) = mpsc::channel(4);
        let (world, world_rx) = world_queue(1, WORLD_QUEUE_BYTES);
        server
            .connections
            .register(
                id,
                ConnectionHandles::new(reliable.clone(), world, crate::plan::CHUNKS_PER_TICK),
                || server.hub.published_knockback_count(id),
            )
            .unwrap();
        let (_replies, keepalive) = mpsc::channel(1);
        let task = tokio::spawn(play_writer(
            writer,
            Arc::new(NetCounters::new()),
            Arc::clone(&server.connections),
            id,
            uuid::Uuid::nil(),
            PlayReceivers {
                reliable: reliable_rx,
                world: world_rx,
                dh: mpsc::channel(1).1,
                keepalive,
            },
        ));
        let mut body = Vec::new();
        ClientboundKeepAlive { id: 42 }.encode(&mut body).unwrap();
        let mut previous = bytes::BytesMut::new();
        mc_protocol::frame::append_frame(
            &mut previous,
            ClientboundKeepAlive::ID,
            &body,
            Compression::Threshold(256),
        )
        .unwrap();
        reliable.send(previous.freeze()).await.unwrap();
        server.kick(id, serde_json::json!({"text": &text})).unwrap();
        let previous = client.read_frame_play().await.unwrap();
        assert_eq!(previous.id, ClientboundKeepAlive::ID);
        let terminal = client
            .read_frame_play()
            .await
            .expect("terminal packet must precede writer shutdown");
        assert_eq!(terminal.id, PlayDisconnect::ID);
        let terminal = PlayDisconnect::decode(&mut &terminal.body[..]).unwrap();
        let reason = mc_nbt::read_network(&mut &terminal.reason_nbt[..]).unwrap();
        assert_eq!(
            reason,
            mc_nbt::Tag::Compound(vec![("text".into(), mc_nbt::Tag::String(text.clone()))])
        );
        assert_eq!(task.await.unwrap().0, "core-disconnect");
        server.connections.remove(id);
        server.connections.finish(id);
    }
    server.hub.shutdown();
}

/// PERF-RECEIPT-HAS-NO-ERROR-COUNTER-ROLLUP: the socket write failures the row is
/// about reach the error rollup. A dropped peer is made real by shutting down the
/// server socket's write half, so the next write fails with EPIPE: no sleep, no
/// oversized burst, no mock writer.
#[tokio::test]
async fn a_play_write_failure_is_counted_by_cause() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let _client = TcpStream::connect(listener.local_addr().unwrap())
        .await
        .unwrap();
    let (socket, _) = listener.accept().await.unwrap();
    let std_socket = socket.into_std().unwrap();
    let broken = std_socket.try_clone().unwrap();
    let (reader, writer) =
        crate::connection::Connection::new(TcpStream::from_std(std_socket).unwrap())
            .into_play_halves();
    let (reply_tx, reply_rx) = mpsc::channel(1);
    let (reliable_tx, reliable_rx) = mpsc::channel(1);
    let (world_tx, world_rx) = world_queue(1, WORLD_QUEUE_BYTES);
    let registry = Arc::new(ConnectionRegistry::new());
    let task = tokio::spawn(play_writer(
        writer,
        Arc::new(NetCounters::new()),
        Arc::clone(&registry),
        ConnectionId(1),
        uuid::Uuid::nil(),
        PlayReceivers {
            reliable: reliable_rx,
            world: world_rx,
            dh: mpsc::channel(1).1,
            keepalive: reply_rx,
        },
    ));
    broken.shutdown(std::net::Shutdown::Write).unwrap();
    reliable_tx
        .try_send(bytes::Bytes::from_static(b"payload"))
        .unwrap();
    let (stage, _) = tokio::time::timeout(Duration::from_secs(10), task)
        .await
        .expect("the writer ends")
        .expect("the writer task did not panic");
    assert_eq!(stage, "reliable-write-failed");
    assert_eq!(
        registry.close_causes().get("reliable-write-failed"),
        Some(&1),
        "a real socket write failure reaches the error rollup"
    );
    drop((reader, reply_tx, world_tx));
}
