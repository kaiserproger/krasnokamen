use super::*;
use std::sync::mpsc;
use std::time::Duration;
use tracing_subscriber::prelude::*;

const DEADLINE: Duration = Duration::from_secs(10);
const BUDGET_BYTES: usize = 1 << 20;

#[derive(Default)]
struct JournalEvent {
    tick: u64,
    held: usize,
    held_before_durability: usize,
    is_append: bool,
}

impl tracing::field::Visit for JournalEvent {
    fn record_debug(&mut self, _: &tracing::field::Field, _: &dyn std::fmt::Debug) {}

    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
        if field.name() == "operation" {
            self.is_append = value == "append";
        }
    }

    fn record_u64(&mut self, field: &tracing::field::Field, value: u64) {
        match field.name() {
            "tick" | "tick_hi" => self.tick = value,
            "held_items" => self.held = value as usize,
            "held_before_durability" => self.held_before_durability = value as usize,
            _ => {}
        }
    }
}

struct HoldAppends {
    first: u64,
    last: u64,
    entered: mpsc::Sender<JournalEvent>,
    held: mpsc::Sender<()>,
    permits: parking_lot::Mutex<mpsc::Receiver<()>>,
}

impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for HoldAppends {
    fn on_event(&self, event: &tracing::Event<'_>, _: tracing_subscriber::layer::Context<'_, S>) {
        if event.metadata().target() != "server_wal" {
            return;
        }
        if event
            .metadata()
            .fields()
            .field("held_before_durability")
            .is_some()
        {
            let mut fields = JournalEvent::default();
            event.record(&mut fields);
            if fields.held_before_durability == 5 {
                let _ = self.held.send(());
            }
            return;
        }
        if event.metadata().fields().field("held_items").is_none()
            || event.metadata().fields().field("tick_hi").is_none()
        {
            return;
        }
        let mut append = JournalEvent::default();
        event.record(&mut append);
        let gate = (self.first..=self.last).contains(&append.tick);
        if self.entered.send(append).is_ok() && gate {
            let _ = self.permits.lock().recv();
        }
    }
}

struct CheckpointGate {
    root: std::path::PathBuf,
    release: Option<mpsc::Sender<()>>,
}

impl Drop for CheckpointGate {
    fn drop(&mut self) {
        drop(self.release.take());
        journal::CHECKPOINT_STAGE_OBSERVERS
            .lock()
            .retain(|(root, _)| *root != self.root);
    }
}

struct StopTick(mpsc::Sender<()>);

impl Drop for StopTick {
    fn drop(&mut self) {
        let _ = self.0.send(());
    }
}

struct FullQueue(mpsc::Sender<u64>);

impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for FullQueue {
    fn on_event(&self, event: &tracing::Event<'_>, _: tracing_subscriber::layer::Context<'_, S>) {
        if event.metadata().target() == "server_stall"
            && event.metadata().fields().field("queue_full").is_some()
        {
            let mut fields = JournalEvent::default();
            event.record(&mut fields);
            if fields.is_append {
                let _ = self.0.send(fields.tick);
            }
        }
    }
}

/// With a durable baseline and a held WAL tail, each append must make room
/// for the real tick owner without letting later work pass the held tail.
#[tokio::test]
async fn held_wal_drain_unblocks_outer_tick_and_next_console_command() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let config = CoreConfig::new(root.to_owned(), 42);
    let store = crate::native_checkpoint::tests::fixture_store(&config).unwrap();
    let mut registry = CoreRegistry::load(None).unwrap();
    crate::plugin_startup::apply(
        &mut registry,
        &mc_plugin_host::DeploymentContribution::default(),
        None,
        &[],
    )
    .unwrap();
    let registry = Arc::new(registry);
    let (mut state, manifest, _) =
        recover_tick_state(&config, &registry, &store, false, None, None).unwrap();
    let prefix = manifest.tick + 1;
    let stalled_tick = prefix + 6;
    let budget = Arc::new(JournalBudget::new(BUDGET_BYTES));
    let (work_tx, work_rx) = mpsc::sync_channel(1);
    let (before_ack, checkpoint_entered) = mpsc::channel();
    let (release, released) = mpsc::channel();
    let gate = CheckpointGate {
        root: root.to_owned(),
        release: Some(release),
    };
    let released = parking_lot::Mutex::new(released);
    journal::CHECKPOINT_STAGE_OBSERVERS.lock().push((
        root.to_owned(),
        Box::new(move |stage| {
            if stage == "before_ack" && before_ack.send(()).is_ok() {
                let _ = released.lock().recv();
            }
        }),
    ));

    let (held, hold_filled) = mpsc::channel();
    let (entered, appends) = mpsc::channel();
    let (permit, permits) = mpsc::channel();
    let (journal_finished, journal_done) = mpsc::channel();
    let journal_owner = {
        let root = root.to_owned();
        let store = Arc::clone(&store);
        let budget = Arc::clone(&budget);
        std::thread::spawn(move || {
            let subscriber = tracing_subscriber::registry().with(HoldAppends {
                first: prefix + 1,
                last: prefix + 4,
                held,
                entered,
                permits: parking_lot::Mutex::new(permits),
            });
            tracing::subscriber::with_default(subscriber, || {
                journal::journal_loop(
                    &root,
                    store,
                    work_rx,
                    JournalWriter::open_test(&root, 1).unwrap(),
                    &budget,
                    manifest,
                    crate::plugin::PluginState::default(),
                );
            });
            let _ = journal_finished.send(());
        })
    };
    let first = crate::boundary::ChunkPos { x: 3, z: -2 };
    let second = crate::boundary::ChunkPos { x: 6, z: -2 };
    let source = state.world.chunk_source();
    let (ready, primed) = mpsc::channel();
    let (checkpoint, checkpoint_done) = mpsc::channel();
    let prime = {
        let work_tx = work_tx.clone();
        let budget = Arc::clone(&budget);
        std::thread::spawn(move || {
            state.tick = prefix;
            send_append(&work_tx, &budget, prefix, Vec::new(), None).unwrap();
            assert!(start_checkpoint(&mut state, &work_tx, &checkpoint, prefix));
            for (pos, range) in [
                (first, prefix + 1..=prefix + 3),
                (second, prefix + 4..=prefix + 4),
            ] {
                assert_eq!(
                    state
                        .world
                        .ensure_blocking(&[(pos, 0)].into_iter().collect()),
                    vec![pos],
                );
                work_tx
                    .send(JournalWork::RequireGenerated {
                        capture: Box::new(
                            crate::dimensions::checkpoint::take_generated(&mut state).unwrap(),
                        ),
                        wake: work_tx.clone(),
                    })
                    .unwrap();
                for tick in range {
                    send_append(
                        &work_tx,
                        &budget,
                        tick,
                        vec![JournalEntry::Block {
                            pos: [pos.x * 16, 200, pos.z * 16],
                            state: state.registry.states.dirt,
                        }],
                        None,
                    )
                    .unwrap();
                }
            }
            let _ = ready.send(state);
        })
    };
    checkpoint_entered.recv_timeout(DEADLINE).unwrap();
    let mut state = primed.recv_timeout(DEADLINE).unwrap();
    prime.join().unwrap();
    hold_filled.recv_timeout(DEADLINE).unwrap();
    assert!(source.load_native(first).unwrap().is_none());
    assert_eq!(budget.try_reserve(BUDGET_BYTES), Ok(false));
    drop(gate);
    assert!(checkpoint_done.recv_timeout(DEADLINE).unwrap().is_some());

    let next_append = || appends.recv_timeout(DEADLINE).unwrap();
    assert_eq!(next_append().tick, prefix);
    let head = next_append();
    assert_eq!(head.tick, prefix + 1);
    assert_eq!(
        head.held, 4,
        "the baseline must leave an undrained WAL tail"
    );
    assert!(source.load_native(first).unwrap().is_some());
    assert!(source.load_native(second).unwrap().is_none());
    // The baseline wake was received before draining. Fill the one free work
    // slot with an ordinary append while the journal owner is at its gate.
    work_tx
        .try_send(JournalWork::Append {
            tick_lo: stalled_tick - 1,
            tick_hi: stalled_tick - 1,
            entries: Vec::new(),
            plugin_ack: None,
            reserved: 0,
        })
        .unwrap();
    state.tick = stalled_tick - 1;
    let (input_tx, input_rx) = mpsc_channel(4);
    let (tick_broadcast, mut published) = broadcast::channel(8);
    let (timing_broadcast, mut completed_ticks) = broadcast::channel(8);
    let (shutdown_tx, shutdown_rx) = mpsc::channel();
    let stop_tick = StopTick(shutdown_tx);
    let (outbox_tx, _outbox_rx) = mpsc::channel();
    let channels = TickChannels {
        checkpoint_every: u64::MAX,
        pause_when_empty_seconds: 0,
        input_rx,
        spawn_rx: mpsc_channel(1).1,
        ticket_rx: mpsc_channel(1).1,
        moderation_selector_rx: mpsc_channel(1).1,
        outbox: OutboxSender::new(outbox_tx, Arc::new(OutboxBudget::new(1 << 20))),
        outbox_stall: StallWatch::new(DEADLINE),
        tick_broadcast,
        knockback_publication: Arc::new(parking_lot::RwLock::new(Arc::default())),
        timing_broadcast,
        #[cfg(unix)]
        tick_health: None,
        pause_state: tokio::sync::watch::channel(None).0,
        work_tx: work_tx.clone(),
        journal_budget: Arc::clone(&budget),
        unlocked_sessions: Arc::new(session_mirror::SessionMirror::new()),
        halt_reason: Arc::new(std::sync::OnceLock::new()),
        shutdown_rx,
        checkpoint_rx: mpsc::channel().1,
        backup_rx: mpsc::channel().1,
        terrain: std::array::from_fn(|_| {
            Arc::new(crate::terrain::TerrainSource::new(
                Arc::clone(&source),
                String::new(),
            ))
        }),
        input_log: None,
    };
    let (waiting, wait) = mpsc::channel();
    let (tick_finished, tick_done) = mpsc::channel();
    let owner = std::thread::spawn(move || {
        let subscriber = tracing_subscriber::registry().with(FullQueue(waiting));
        tracing::subscriber::with_default(subscriber, || tick_loop(state, channels));
        let _ = tick_finished.send(());
    });

    assert_eq!(
        wait.recv_timeout(DEADLINE)
            .expect("tick did not reach the full WAL append queue"),
        stalled_tick,
    );
    let (command, mut ack) = crate::command_console::ConsoleCommand::new("time set 1234".into());
    input_tx
        .try_send(PlayerInput::ConsoleCommand(command))
        .unwrap();
    assert!(matches!(
        published.try_recv(),
        Err(broadcast::error::TryRecvError::Empty)
    ));
    assert!(matches!(
        completed_ticks.try_recv(),
        Err(broadcast::error::TryRecvError::Empty)
    ));
    assert_eq!(
        ack.try_recv(),
        Err(tokio::sync::oneshot::error::TryRecvError::Empty)
    );

    permit.send(()).unwrap();
    let after_first = next_append();
    assert_eq!(after_first.tick, prefix + 2);
    // The first held append returned, but the second has not taken its
    // credit yet. The old loop makes WAL progress here without waking tick.
    let completion = tokio::time::timeout(DEADLINE, completed_ticks.recv()).await;
    assert!(
        completion.is_ok(),
        "outer tick remained parked on the full work queue after a held append completed"
    );
    assert_eq!(completion.unwrap().unwrap().0, stalled_tick);
    assert_eq!(published.try_recv().unwrap().tick, stalled_tick);
    // The command's tick should still need a second slot. Observe the actual
    // full-count send after its byte reservation, not a scheduling delay.
    assert_eq!(wait.recv_timeout(DEADLINE).unwrap(), stalled_tick + 1);
    assert_eq!(budget.try_reserve(BUDGET_BYTES), Ok(false));
    assert_eq!(after_first.held, head.held);
    permit.send(()).unwrap();
    let after_second = next_append();
    assert_eq!(after_second.tick, prefix + 3);
    assert_eq!(after_second.held, head.held);
    assert!(after_second.held < journal::JOURNAL_HOLD_LIMIT);
    assert!(source.load_native(second).unwrap().is_none());
    let command_tick = tokio::time::timeout(DEADLINE, ack).await.unwrap().unwrap();
    assert_eq!(command_tick, stalled_tick + 1);
    let output = tokio::time::timeout(DEADLINE, published.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(output.tick, command_tick);
    assert!((1234..=1235).contains(&output.snapshot.day_time));
    assert_eq!(
        tokio::time::timeout(DEADLINE, completed_ticks.recv())
            .await
            .unwrap()
            .unwrap()
            .0,
        command_tick,
    );

    // Stop with exactly one final append in flight, not at a race between
    // the command tick's deadline wait and the next ordinary tick.
    let final_tick = command_tick + 1;
    assert_eq!(wait.recv_timeout(DEADLINE).unwrap(), final_tick);
    drop(stop_tick);
    permit.send(()).unwrap();
    assert_eq!(next_append().tick, prefix + 4);
    assert!(source.load_native(second).unwrap().is_some());
    drop(permit);
    tick_done.recv_timeout(DEADLINE).unwrap();
    owner.join().unwrap();
    journal_done.recv_timeout(DEADLINE).unwrap();
    journal_owner.join().unwrap();
    assert_eq!(completed_ticks.try_recv().unwrap().0, final_tick);
    assert_eq!(store.read_checkpoint().unwrap().tick, final_tick);
    assert_eq!(
        appends
            .try_iter()
            .map(|append| append.tick)
            .collect::<Vec<_>>(),
        (stalled_tick - 1..=final_tick).collect::<Vec<_>>(),
    );
    assert_eq!(budget.reserve(0), Err(crate::journal_budget::Closed));
    assert!(matches!(
        work_tx.try_send(JournalWork::Shutdown),
        Err(mpsc::TrySendError::Disconnected(_))
    ));
}
