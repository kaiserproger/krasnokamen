use super::*;
use crate::fanout::{AddressedPacket, Priority};

/// Feed the collecting API's addressed ranges into the same per-session
/// owner the pump uses. Keep the original offsets for prefix rollback.
pub(super) fn route_planned_packets(
    server: &EdgeServer,
    viewers: &mut HashMap<ConnectionId, crate::plan::ViewerState>,
    connections: &mut HashMap<ConnectionId, ConnectionHandles>,
    packets: impl IntoIterator<Item = AddressedPacket>,
) {
    let mut packets = packets.into_iter().enumerate().peekable();
    while let Some((_, packet)) = packets.peek() {
        let id = packet.connection;
        let mut row = std::iter::from_fn(|| packets.next_if(|(_, p)| p.connection == id));
        if let Some(viewer) = viewers.get_mut(&id)
            && let Err(end) = route_viewer(viewer, &connections[&id], &mut row)
        {
            end.apply(server, id);
            connections.remove(&id);
            viewers.remove(&id);
        }
        row.for_each(drop);
    }
}

fn packet(connection: ConnectionId, data: &'static [u8], priority: Priority) -> AddressedPacket {
    AddressedPacket {
        connection,
        data: bytes::Bytes::from_static(data),
        priority,
    }
}

/// The closer a real [`ConnectionLifecycle`] owns for its id: without one a
/// `close` is bookkeeping after the session already ended and counts nothing.
fn live_session(registry: &ConnectionRegistry, id: ConnectionId) {
    let (close, _cancelled) = tokio::sync::oneshot::channel();
    registry.inner.lock().closers.insert(id, close);
}

#[tokio::test]
async fn world_refusal_stops_camera_suffix_even_when_writer_frees_capacity() {
    let root = tempfile::tempdir().unwrap();
    let server = roster_seed_tests::test_server(root.path());
    for (missing, dependent) in [
        (b"spawn".as_slice(), b"bind".as_slice()),
        (b"release".as_slice(), b"remove".as_slice()),
    ] {
        let a = ConnectionId(1);
        let b = ConnectionId(2);
        let (reliable, mut reliable_rx) = mpsc::channel(4);
        let (world, mut world_rx) = world_queue(3, WORLD_QUEUE_BYTES);
        let handles = ConnectionHandles::new(reliable, world, crate::plan::CHUNKS_PER_TICK);
        assert_eq!(handles.chunk_batches.lock().allowance(), 9);
        let pacing = Arc::clone(&handles.chunk_batches);
        let (other_reliable, _other_reliable_rx) = mpsc::channel(4);
        let (other_world, mut other_world_rx) = world_queue(3, WORLD_QUEUE_BYTES);
        let mut connections = HashMap::from([
            (a, handles),
            (
                b,
                ConnectionHandles::new(other_reliable, other_world, crate::plan::CHUNKS_PER_TICK),
            ),
        ]);
        let mut viewers = HashMap::from([
            (a, crate::plan::ViewerState::new(a, EntityId(1), [0.0; 3])),
            (b, crate::plan::ViewerState::new(b, EntityId(2), [0.0; 3])),
        ]);
        let packets = [
            packet(a, b"prefix1", Priority::BestEffort),
            packet(a, b"prefix2", Priority::BestEffort),
            packet(a, b"prefix3", Priority::BestEffort),
            packet(a, missing, Priority::BestEffort),
            packet(a, dependent, Priority::BestEffort),
            packet(a, b"start", Priority::ChunkBatch(1)),
            packet(a, b"chunk", Priority::BestEffort),
            packet(a, b"finish", Priority::BestEffort),
            packet(b, b"other viewer", Priority::BestEffort),
            packet(a, b"reliable", Priority::Reliable),
        ];
        let mut drained = false;
        // Exact producer/consumer interleaving: the first missing frame was
        // refused, then the writer frees every slot before its dependent frame.
        let packets = packets.into_iter().inspect(|packet| {
            if packet.data.as_ref() == dependent {
                for prefix in [b"prefix1", b"prefix2", b"prefix3"] {
                    assert_eq!(world_rx.try_recv().unwrap().as_ref(), prefix);
                }
                drained = true;
            }
        });
        route_planned_packets(&server, &mut viewers, &mut connections, packets);
        assert!(drained);
        assert!(
            world_rx.try_recv().is_err(),
            "dependent frame escaped after {missing:?} refusal"
        );
        assert_eq!(
            pacing.lock().allowance(),
            9,
            "skipped complete chunk group creates no ACK debt"
        );
        assert_eq!(other_world_rx.try_recv().unwrap().as_ref(), b"other viewer");
        assert_eq!(reliable_rx.try_recv().unwrap().as_ref(), b"reliable");
        route_planned_packets(
            &server,
            &mut viewers,
            &mut connections,
            [packet(a, b"next publication", Priority::BestEffort)],
        );
        assert_eq!(world_rx.try_recv().unwrap().as_ref(), b"next publication");
    }
    server.hub.shutdown();
}

#[tokio::test]
async fn refused_atomic_chunk_group_stops_later_camera_frame_without_ack_debt() {
    let root = tempfile::tempdir().unwrap();
    let server = roster_seed_tests::test_server(root.path());
    let id = ConnectionId(1);
    let (reliable, _reliable_rx) = mpsc::channel(4);
    let (world, mut world_rx) = world_queue(3, WORLD_QUEUE_BYTES);
    let handles = ConnectionHandles::new(reliable, world, crate::plan::CHUNKS_PER_TICK);
    let pacing = Arc::clone(&handles.chunk_batches);
    assert_eq!(pacing.lock().allowance(), 9);
    let mut connections = HashMap::from([(id, handles)]);
    let mut viewers =
        HashMap::from([(id, crate::plan::ViewerState::new(id, EntityId(1), [0.0; 3]))]);
    let packets = [
        packet(id, b"prefix", Priority::BestEffort),
        packet(id, b"start", Priority::ChunkBatch(1)),
        packet(id, b"chunk", Priority::BestEffort),
        packet(id, b"finish", Priority::BestEffort),
        packet(id, b"camera", Priority::BestEffort),
    ]
    .into_iter()
    .inspect(|packet| {
        if packet.data.as_ref() == b"camera" {
            assert_eq!(world_rx.try_recv().unwrap().as_ref(), b"prefix");
        }
    });
    route_planned_packets(&server, &mut viewers, &mut connections, packets);
    assert!(
        world_rx.try_recv().is_err(),
        "camera escaped after atomic chunk refusal"
    );
    assert_eq!(pacing.lock().allowance(), 9);
    assert_eq!(connections[&id].world_tx.capacity(), 3);
    server.hub.shutdown();
}

#[tokio::test]
async fn death_respawn_alone_fences_the_old_batch_only_when_replacing_the_level() {
    use mc_core::boundary::PlayerChange;
    use mc_core::dimensions::Dimension;
    use mc_protocol::frame::{Compression, try_decode_frame};
    use mc_protocol::packets::play::ClientboundRespawn;

    let root = tempfile::tempdir().unwrap();
    let server = roster_seed_tests::test_server(root.path());
    for destination in [Dimension::Overworld, Dimension::End] {
        let (control, mut reliable) = mpsc::channel(16);
        let (world, rx) = world_queue(8, WORLD_QUEUE_BYTES);
        let mut writer = rx.for_play();
        let handles = ConnectionHandles::new(control, world, crate::plan::CHUNKS_PER_TICK);
        let mut viewer =
            crate::plan::ViewerState::new(ConnectionId(1), EntityId(1), [8.0, 64.0, 8.0]);
        viewer.loaded_chunks.insert((0, 0), 1);
        let bytes = bytes::Bytes::from_static;
        assert_eq!(handles.chunk_batches.lock().allowance(), 9);
        handles
            .world_tx
            .try_send_chunk_batch(
                &[bytes(b"["), bytes(b"old"), bytes(b"]")],
                1,
                &handles.chunk_batches,
            )
            .unwrap();
        // The writer has observed a complete old group but has not started
        // writing it. A dead player transfers without DimensionChanged.
        assert!(writer.ready().await);
        assert!(route_changes(
            &[PlayerChange::Respawned {
                teleport_id: 2,
                dimension: destination,
                position: [24.0, 64.0, 8.0],
                yaw: 0.0,
                pitch: 0.0,
                game_mode: 0,
            }],
            &mut viewer,
            &handles,
            &server,
        ));
        handles.world_tx.try_send(bytes(b"new")).unwrap();
        let mut batch = Vec::new();
        let mut seen_world = Vec::new();
        let mut respawn = None;
        while let Some(control) = writer.append_next(&mut reliable, &mut batch) {
            if control {
                let mut wire = bytes::BytesMut::from(batch.as_slice());
                let frame = try_decode_frame(&mut wire, Compression::Threshold(256))
                    .unwrap()
                    .unwrap();
                if frame.id == ClientboundRespawn::ID {
                    respawn = Some(ClientboundRespawn::decode(&mut frame.body.as_ref()).unwrap());
                }
            } else {
                assert!(respawn.is_some());
                seen_world.extend_from_slice(&batch);
            }
            batch.clear();
        }
        assert_eq!(respawn.unwrap().dimension_name.as_str(), destination.name());
        assert_eq!(viewer.dimension, destination);
        if destination == Dimension::Overworld {
            assert_eq!(seen_world.as_slice(), b"[old]new");
            assert!(viewer.loaded_chunks.contains_key(&(0, 0)));
            assert_eq!(handles.chunk_batches.lock().allowance(), 0);
        } else {
            assert_eq!(seen_world.as_slice(), b"new");
            assert!(viewer.loaded_chunks.is_empty());
            assert_eq!(handles.chunk_batches.lock().allowance(), 9);
        }
    }
    server.hub.shutdown();
}

#[tokio::test]
async fn refused_border_and_window_forgets_retry_only_the_unqueued_suffix() {
    use crate::fanout::publish;
    use mc_protocol::frame::{Compression, try_decode_frame};
    use mc_protocol::packets::play::{ClientboundInitializeBorder, ForgetLevelChunk};

    let root = tempfile::tempdir().unwrap();
    let server = roster_seed_tests::test_server(root.path());
    // Refuse the border, the first forget, then the second forget. Don't
    // move the camera or edit the snapshot to induce a retry.
    for accepted in 0..=2 {
        let id = ConnectionId(2);
        let (control, _reliable) = mpsc::channel(32);
        let (world, mut rx) = world_queue(8, WORLD_QUEUE_BYTES);
        let handles = ConnectionHandles::new(control, world, crate::plan::CHUNKS_PER_TICK);
        let mut connections = HashMap::from([(id, handles)]);
        let mut viewer = crate::plan::ViewerState::new(id, EntityId(2), [8.0, 64.0, 8.0]);
        let _ = publish(&empty_output(), [&mut viewer].into_iter(), 4);
        viewer.loaded_chunks.extend([((2, 0), 1), ((3, 0), 2)]);
        let mut viewers = HashMap::from([(id, viewer)]);
        let mut output = empty_output();
        Arc::get_mut(&mut output.snapshot).unwrap().border.center_x = 87.0;
        let mut borders = Vec::new();
        let mut forgotten = Vec::new();
        for attempt in 0..3 {
            // Earlier viewers contribute frames to the same addressed list.
            let mut earlier = crate::plan::ViewerState::new(ConnectionId(1), EntityId(1), [0.0; 3]);
            let packets = publish(
                &output,
                [&mut earlier, viewers.get_mut(&id).unwrap()].into_iter(),
                1,
            );
            if attempt == 0 {
                for _ in accepted..8 {
                    connections[&id]
                        .world_tx
                        .try_send(bytes::Bytes::from_static(b"busy"))
                        .unwrap();
                }
            }
            route_planned_packets(&server, &mut viewers, &mut connections, packets);
            if attempt == 0 {
                for _ in accepted..8 {
                    assert_eq!(rx.try_recv().unwrap().as_ref(), b"busy");
                }
            }
            while let Ok(data) = rx.try_recv() {
                let mut wire = bytes::BytesMut::from(data.as_ref());
                let frame = try_decode_frame(&mut wire, Compression::Threshold(256))
                    .unwrap()
                    .unwrap();
                match frame.id {
                    ClientboundInitializeBorder::ID => {
                        let border =
                            ClientboundInitializeBorder::decode(&mut frame.body.as_ref()).unwrap();
                        borders.push(border.center_x);
                    }
                    ForgetLevelChunk::ID => {
                        let chunk = ForgetLevelChunk::decode(&mut frame.body.as_ref()).unwrap();
                        forgotten.push((chunk.chunk_x, chunk.chunk_z));
                    }
                    _ => {}
                }
            }
            if attempt == 0 {
                assert_eq!(borders.len() + forgotten.len(), accepted);
                assert_eq!(viewers[&id].loaded_chunks.len(), 2 - forgotten.len());
            } else {
                assert_eq!(borders, [87.0]);
                forgotten.sort_unstable();
                assert_eq!(forgotten, [(2, 0), (3, 0)]);
                assert!(viewers[&id].loaded_chunks.is_empty());
            }
        }
    }
    server.hub.shutdown();
}

/// The pump's routing view is kept between ticks and only refreshed when the
/// registry generation moves, which happens when the session's lifecycle ends.
/// In that window a session whose writer already released the receivers answers
/// `Closed`: it is ending on its own, not a new close, so the rollup takes no
/// cause (REVIEW-wave2-10 M1).
#[tokio::test]
async fn a_closed_reliable_receiver_in_the_routing_view_counts_no_cause() {
    let root = tempfile::tempdir().unwrap();
    let server = roster_seed_tests::test_server(root.path());
    let id = server.connections.joining_id();
    live_session(&server.connections, id);
    let (reliable, reliable_rx) = mpsc::channel(4);
    drop(reliable_rx);
    let (world, _world_rx) = world_queue(3, WORLD_QUEUE_BYTES);
    server
        .connections
        .register(
            id,
            ConnectionHandles::new(reliable, world, crate::plan::CHUNKS_PER_TICK),
            || 0,
        )
        .unwrap();
    let mut connections = HashMap::from([(id, server.connections.get(id).unwrap())]);
    let mut viewers =
        HashMap::from([(id, crate::plan::ViewerState::new(id, EntityId(1), [0.0; 3]))]);
    route_planned_packets(
        &server,
        &mut viewers,
        &mut connections,
        [packet(id, b"reliable", Priority::Reliable)],
    );
    assert!(
        !connections.contains_key(&id),
        "the ended session leaves the routing view"
    );
    assert!(
        server.connections.close_causes().is_empty(),
        "a receiver the writer already released is a normal end, not an error: {:?}",
        server.connections.close_causes()
    );
    server.hub.shutdown();
}

/// The other half of the same rule: a reliable queue that is genuinely full is
/// the delivery policy's own end and this session's single cause.
#[tokio::test]
async fn a_full_reliable_receiver_in_the_routing_view_counts_its_cause() {
    let root = tempfile::tempdir().unwrap();
    let server = roster_seed_tests::test_server(root.path());
    let id = server.connections.joining_id();
    live_session(&server.connections, id);
    let (reliable, mut reliable_rx) = mpsc::channel(1);
    let (world, _world_rx) = world_queue(3, WORLD_QUEUE_BYTES);
    server
        .connections
        .register(
            id,
            ConnectionHandles::new(reliable, world, crate::plan::CHUNKS_PER_TICK),
            || 0,
        )
        .unwrap();
    let handles = server.connections.get(id).unwrap();
    handles
        .reliable_tx
        .try_send(bytes::Bytes::from_static(b"queued"))
        .unwrap();
    let mut connections = HashMap::from([(id, handles)]);
    let mut viewers =
        HashMap::from([(id, crate::plan::ViewerState::new(id, EntityId(1), [0.0; 3]))]);
    route_planned_packets(
        &server,
        &mut viewers,
        &mut connections,
        [packet(id, b"reliable", Priority::Reliable)],
    );
    assert!(!connections.contains_key(&id));
    assert_eq!(
        server.connections.close_causes().get("reliable-queue-full"),
        Some(&1),
        "a full reliable queue is the delivery policy's end"
    );
    assert_eq!(reliable_rx.try_recv().unwrap().as_ref(), b"queued");
    server.hub.shutdown();
}

/// REVIEW-wave2-11 minor-8: `EdgeServer::send` and `kick` must tell a full queue
/// (the delivery policy's own end, counted) from a queue whose writer already left
/// (the session is ending on its own, counted nowhere). Both are reachable without
/// a socket: only the registry and its queue handles are involved.
#[tokio::test]
async fn send_and_kick_report_a_released_queue_without_a_cause() {
    let root = tempfile::tempdir().unwrap();
    let server = roster_seed_tests::test_server(root.path());
    let id = server.connections.joining_id();
    live_session(&server.connections, id);
    let (reliable, reliable_rx) = mpsc::channel(1);
    drop(reliable_rx);
    let (world, _world_rx) = world_queue(1, WORLD_QUEUE_BYTES);
    server
        .connections
        .register(
            id,
            ConnectionHandles::new(reliable, world, crate::plan::CHUNKS_PER_TICK),
            || 0,
        )
        .unwrap();
    assert!(
        matches!(
            server.send(
                id,
                &mc_protocol::packets::play::ClientboundKeepAlive { id: 1 }
            ),
            Err(SendFailure::Closed)
        ),
        "a receiver the writer released is not a full queue"
    );
    let error = server
        .kick(id, serde_json::json!({"text": "bye"}))
        .unwrap_err();
    assert!(error.to_string().contains("already closed"), "{error}");
    assert!(
        server.connections.close_causes().is_empty(),
        "neither a released queue nor its kick is a close cause: {:?}",
        server.connections.close_causes()
    );
    server.hub.shutdown();
}

/// REVIEW-wave2-11 minor-8: the latency broadcast is the third caller that must not
/// turn a released receiver into a close cause (and must not charge a drop).
#[tokio::test]
async fn a_closed_latency_receiver_leaves_the_view_without_a_cause() {
    let root = tempfile::tempdir().unwrap();
    let server = roster_seed_tests::test_server(root.path());
    let id = server.connections.joining_id();
    live_session(&server.connections, id);
    let (reliable, reliable_rx) = mpsc::channel(1);
    drop(reliable_rx);
    let (world, _world_rx) = world_queue(1, WORLD_QUEUE_BYTES);
    server
        .connections
        .register(
            id,
            ConnectionHandles::new(reliable, world, crate::plan::CHUNKS_PER_TICK),
            || 0,
        )
        .unwrap();
    server.connections.set_latency(id, uuid::Uuid::nil(), 42);
    let mut connections = HashMap::from([(id, server.connections.get(id).unwrap())]);
    broadcast_latencies(
        &server.connections,
        &server.net_counters,
        &mut connections,
        LATENCY_BROADCAST_INTERVAL_TICKS,
    );
    assert!(
        !connections.contains_key(&id),
        "the ended session leaves the view"
    );
    assert_eq!(
        server
            .net_counters
            .reliable_drops
            .load(std::sync::atomic::Ordering::Relaxed),
        0,
        "a session ending on its own is not a reliable drop"
    );
    assert!(
        server.connections.close_causes().is_empty(),
        "{:?}",
        server.connections.close_causes()
    );
    server.hub.shutdown();
}
