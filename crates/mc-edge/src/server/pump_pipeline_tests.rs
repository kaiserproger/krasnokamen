//! Observe the actual Play writer while a foreign column is still in the encoder.
use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

fn scene(workers: usize) -> PumpFixture {
    let mut pump = PumpFixture::new();
    pump.pool = rayon::ThreadPoolBuilder::new()
        .num_threads(workers)
        .build()
        .unwrap();
    Arc::get_mut(&mut pump.server)
        .unwrap()
        .cfg
        .server
        .view_distance = 2;
    pump
}

fn at(pump: &mut PumpFixture, id: u64, x: i32) -> Client {
    let id = ConnectionId(id);
    let client = pump.client(id, Dimension::Overworld);
    pump.viewers.get_mut(&id).unwrap().position[0] = f64::from(x) * 16.0 + 8.0;
    client
}

async fn batch(client: &mut Client) -> Vec<i32> {
    let mut frames = Vec::new();
    loop {
        assert!(client.world.ready().await);
        frames.extend(client.drain());
        if frames
            .iter()
            .any(|(id, _)| *id == ClientboundChunkBatchFinished::ID)
        {
            return chunks_received(&frames);
        }
    }
}

// A test-only latch scoped to this cache. No pool worker waits for another
// pool job: only the external observer can release the blocked encoder.
fn pause_center(
    pump: &mut PumpFixture,
) -> (
    mpsc::Receiver<std::sync::mpsc::Sender<()>>,
    Arc<AtomicUsize>,
) {
    let (started, rx) = mpsc::channel(1);
    let count = Arc::new(AtomicUsize::new(0));
    let encoded = Arc::clone(&count);
    pump.cache.observe_encode(move |pos| {
        encoded.fetch_add(1, Ordering::Relaxed);
        if pos == (0, 0) {
            let (release, resume) = std::sync::mpsc::channel();
            started.try_send(release).unwrap();
            resume.recv_timeout(Duration::from_secs(10)).unwrap();
        }
    });
    (rx, count)
}

fn publish_on_pump(mut pump: PumpFixture, out: TickOutput) -> tokio::task::JoinHandle<PumpFixture> {
    tokio::task::spawn_blocking(move || {
        tokio::runtime::Handle::current().block_on(pump.publish(&out));
        pump
    })
}

#[tokio::test]
async fn warm_and_independent_cold_writers_finish_before_shared_column_is_released() {
    let mut pump = scene(2);
    let dim = Dimension::Overworld;
    let chunks = [0, 4, 10].map(|x| chunk(dim, x, 1, false));
    let mut seed = at(&mut pump, 5, 10);
    pump.publish(&output(1, dim, &chunks, vec![])).await;
    assert_eq!(chunks_received(&seed.drain()), [10]);
    let mut slow = at(&mut pump, 1, 0);
    let mut both = at(&mut pump, 2, 2);
    let mut independent = at(&mut pump, 3, 4);
    let mut warm = at(&mut pump, 4, 10);
    let (mut started, encoded) = pause_center(&mut pump);
    let task = publish_on_pump(pump, output(2, dim, &chunks, vec![]));
    let release = tokio::time::timeout(Duration::from_secs(3), started.recv())
        .await
        .unwrap()
        .unwrap();
    // The timeout only breaks a deadlock in an implementation with a barrier.
    // The proof is consumption of both whole batches before sending release.
    let early = tokio::time::timeout(Duration::from_secs(3), async {
        (batch(&mut warm).await, batch(&mut independent).await)
    })
    .await;
    let premature = (slow.drain(), both.drain());
    release.send(()).unwrap();
    let _pump = task.await.unwrap();
    assert_eq!(
        early.expect("unrelated writers blocked on column 0"),
        (vec![10], vec![4])
    );
    assert!(premature.0.is_empty() && premature.1.is_empty());
    assert_eq!(chunks_received(&slow.drain()), [0]);
    assert_eq!(chunks_received(&both.drain()), [0, 4]);
    assert_eq!(
        encoded.load(Ordering::Relaxed),
        2,
        "one encode per unique miss"
    );
}

#[tokio::test]
async fn shared_encode_failure_and_recovery_match_every_frame_across_pool_widths() {
    let mut pump = scene(1);
    let dim = Dimension::Overworld;
    let mut invalid = chunk(dim, 1, 1, false);
    invalid.chunk = Arc::new(Chunk::empty_with_geometry(
        invalid.pos,
        BlockStateId(0),
        mc_data::Identifier::parse("test:unknown").unwrap(),
        dim.geometry(),
    ));
    let mut chunks = [chunk(dim, 0, 1, false), invalid, chunk(dim, 2, 1, true)];
    let cow = cow(5, 24.0, &Arc::default());
    let failed = entity_output(1, dim, &chunks, vec![cow.clone()]);
    chunks[1] = chunk(dim, 1, 2, false);
    let fixed = entity_output(2, dim, &chunks, vec![cow]);
    let mut expected = None;
    for width in [1, 2, 4] {
        pump.pool = rayon::ThreadPoolBuilder::new()
            .num_threads(width)
            .build()
            .unwrap();
        pump.cache = crate::plan::ChunkPacketCache::new();
        let count = Arc::new(AtomicUsize::new(0));
        let encodes = Arc::clone(&count);
        pump.cache.observe_encode(move |_| {
            encodes.fetch_add(1, Ordering::Relaxed);
        });
        let mut clients = [at(&mut pump, 1, 0), at(&mut pump, 2, 2)];
        pump.viewers.get_mut(&BUILDER).unwrap().recorder = true;
        pump.publish(&failed).await;
        assert_eq!(count.load(Ordering::Relaxed), 3);
        let first = clients.each_mut().map(Client::drain);
        assert_eq!(chunks_received(&first[0]), [0, 2]);
        assert_eq!(chunks_received(&first[1]), [2, 0]);
        for (id, frames) in [OBSERVER, BUILDER].into_iter().zip(&first) {
            assert!(mob_events(frames).is_empty());
            assert!(!pump.viewers[&id].loaded_chunks.contains_key(&(1, 0)));
            pump.acknowledge_batch(id);
        }
        pump.publish(&fixed).await;
        assert_eq!(count.load(Ordering::Relaxed), 4);
        let second = clients.each_mut().map(Client::drain);
        for frames in &second {
            assert_eq!(chunks_received(frames), [1]);
            assert_eq!(mob_events(frames), [MobEvent::Add([24.0, 64.0, 8.5])]);
        }
        let tape = (first, second);
        if let Some(reference) = &expected {
            assert_eq!(&tape, reference, "different delivery at width {width}");
        } else {
            expected = Some(tape);
        }
    }
}

#[tokio::test]
async fn late_ack_between_real_encode_and_admission_rolls_back_terrain_and_entity_suffix() {
    let mut pump = scene(1);
    let dim = Dimension::Overworld;
    let mut client = at(&mut pump, 1, 0);
    let chunks = [0, 1].map(|x| chunk(dim, x, 1, false));
    let entity = cow(50, 24., &Arc::default());
    let out = entity_output(1, dim, &chunks, vec![entity]);
    let state = Arc::clone(&pump.connections[&OBSERVER].chunk_batches);
    let (mut started, _) = pause_center(&mut pump);
    let task = publish_on_pump(pump, out.clone());
    let release = tokio::time::timeout(Duration::from_secs(3), started.recv())
        .await
        .unwrap()
        .unwrap();
    state.lock().acknowledge(9.0); // the two-column group no longer fits
    release.send(()).unwrap();
    let mut pump = task.await.unwrap();
    let first = client.drain();
    assert!(!first.iter().any(|(id, _)| matches!(
        *id,
        ClientboundChunkBatchStart::ID
            | LevelChunkWithLight::ID
            | ClientboundChunkBatchFinished::ID
            | mc_protocol::packets::play::AddEntity::ID
    )));
    assert!(pump.viewers[&OBSERVER].loaded_chunks.is_empty());
    pump.publish(&out).await;
    let repaired = client.drain();
    assert_eq!(chunks_received(&repaired), [0, 1]);
    let finish = repaired
        .iter()
        .position(|(id, _)| *id == ClientboundChunkBatchFinished::ID)
        .unwrap();
    let spawn = repaired
        .iter()
        .position(|(id, _)| *id == mc_protocol::packets::play::AddEntity::ID)
        .unwrap();
    assert!(finish < spawn);
}
