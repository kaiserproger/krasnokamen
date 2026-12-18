//! ABI 0.9.0 characterization, not a proposed overflow policy. Use the real
//! host thread and tick, but control when the owner sees each completed append.
//! `MC_CORE_PHASE_LOG=1` separates pump from the other run_tick spans. Host
//! fences and WAL I/O below are deliberately outside the seal and ACK samples.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::Ordering::Relaxed;
use std::time::Instant;

use mc_domain::ConnectionId;
use mc_script::precommit::{
    BuildContext, BuildEdit, HookActor, HookContext, HookDecision, HookKind,
};

use super::Deliveries;
use crate::boundary::{PlayerChange, PlayerInput};
use crate::config::CoreConfig;
use crate::dimensions::Dimension;
use crate::journal::{JournalEntry, JournalWriter, WalIdentity};
use crate::plugin::{self, PluginRuntime, PluginState};
use crate::plugin_blueprint_tests::fixture::component_bytes;
use crate::tick::{TickState, run_tick};

#[path = "plugin_fanout_fixture.rs"]
mod deployment;
use deployment::*;

const AUTHORITY: &str = "plugin native authority failed: world halted (fail closed)";

fn join(id: usize) -> PlayerInput {
    PlayerInput::Join {
        connection: ConnectionId(id as u64),
        uuid: uuid::Uuid::from_u128(id as u128),
        name: format!("Guest{id}"),
        permission_level: 0,
    }
}

fn hello() -> PlayerInput {
    PlayerInput::Command {
        connection: ConnectionId(1),
        command: "hello".into(),
        permission_level: 0,
    }
}

fn chats(drains: &Deliveries, id: usize) -> Vec<&str> {
    drains
        .iter()
        .filter(|(connection, _)| *connection == ConnectionId(id as u64))
        .flat_map(|(_, changes)| changes)
        .filter_map(|change| match change {
            PlayerChange::Chat { message } => Some(message.as_str()),
            _ => None,
        })
        .collect()
}

struct Scene {
    state: TickState,
    wal: JournalWriter,
    directory: tempfile::TempDir,
}

impl Scene {
    fn open(install: impl FnOnce(&Path, &[u8])) -> Self {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join("plugins");
        let bytes = component_bytes();
        neighbor(&root, &bytes);
        install(&root, &bytes);
        let mut config = CoreConfig::new(directory.path().join("world"), 42);
        config.plugin_directory = Some(root);
        let mut state = crate::plugin_tests::fixture();
        state.plugin_runtime = PluginRuntime::open(&config).unwrap();
        plugin::start_events(&mut state).unwrap();
        let wal = JournalWriter::open(
            &config.world_dir,
            config.journal_fsync_every_batches,
            WalIdentity::fixture(),
        )
        .unwrap();
        Self {
            state,
            wal,
            directory,
        }
    }

    fn runtime(&self) -> &PluginRuntime {
        self.state.plugin_runtime.as_ref().unwrap()
    }

    fn counts(&self) -> (u64, u64) {
        let stats = &self.runtime().stats;
        (
            stats.operations.load(Relaxed),
            stats.command_results.load(Relaxed),
        )
    }

    fn step(&mut self, inputs: &[PlayerInput]) -> Result<Deliveries, &'static str> {
        let (out, drains, _) = run_tick(&mut self.state, inputs);
        let entries = crate::core::journal_entries_for_tick(&mut self.state, &out).unwrap();
        let start = Instant::now();
        let seal = plugin::seal_events(&mut self.state, out.tick);
        let elapsed = start.elapsed();
        eprintln!(
            "fanout tick={} (admitted,dispatch)={:?} backlog={} {} seal={seal:?} seal_wall={elapsed:?}",
            out.tick,
            self.counts(),
            self.runtime().backlog_len(),
            self.runtime().backlog_summary(),
        );
        assert!(seal?);
        let start = Instant::now();
        self.wal.append(out.tick, out.tick, &entries).unwrap();
        eprintln!(
            "fanout appended={} wal_wall={:?}",
            out.tick,
            start.elapsed()
        );
        Ok(drains)
    }

    fn ack(&mut self, written: u64) {
        assert!(written <= self.wal.covered_through().unwrap());
        let start = Instant::now();
        plugin::acknowledge_events(&mut self.state, written);
        let elapsed = start.elapsed();
        eprintln!(
            "fanout ack={written} ack_wall={elapsed:?} (admitted,dispatch)={:?} retained={} ticks_to_dir_sync={}",
            self.counts(),
            self.runtime().backlog_len(),
            self.wal.ticks_until_flush(),
        );
    }

    // A real subscribed hook on the host FIFO, not a competing command reader.
    // One observation can run before each ordinary input. Allow one turn per
    // join/subscriber pair before advancing the clock that fires those timers.
    async fn host_turns(&self, turns: usize) {
        let boundary = &self.runtime().boundary;
        assert!(boundary.has_precommit_hooks(HookKind::Build));
        let start = Instant::now();
        for _ in 0..turns {
            let build = BuildContext::try_new(
                HookActor::Environment,
                "minecraft:overworld",
                vec![BuildEdit::new(1, 64, -2, 0, 4)],
            )
            .unwrap();
            let pending = boundary.begin_precommit(HookContext::Build(build)).unwrap();
            let mut answer = pending.resolve().await.unwrap();
            assert_eq!(answer.consume(), Ok(HookDecision::Keep));
        }
        eprintln!(
            "fanout host_fifo_turns={turns} wait_including_hooks={:?}",
            start.elapsed()
        );
    }

    // The append watermark that releases messages is not a directory fsync,
    // nor are the messages a replayable plugin state mutation.
    fn durable_plugins(&mut self, through: u64) -> PluginState {
        self.wal.gate(0, through).unwrap();
        let batches = crate::journal::read_complete_batches_after(
            &self.directory.path().join("world/journal"),
            0,
            self.wal.identity(),
        )
        .unwrap();
        assert_eq!(batches.last().unwrap().1, through);
        let mut restored = PluginState::default();
        for (_, _, entries) in batches {
            for entry in entries {
                if let JournalEntry::Plugins { value } = entry {
                    restored.apply_delta(&value);
                }
            }
        }
        restored
    }
}

fn single_broadcast(root: &Path, bytes: &[u8]) {
    // An init timer, not a join callback: a real guest can emit with no players.
    package(root, bytes, "sender", "", "mode='timers'\nscript='probe'\n");
}

#[tokio::test]
async fn zero_recipients_still_consume_one_trace() {
    let mut s = Scene::open(single_broadcast);
    s.step(&[]).unwrap();
    s.ack(1);
    s.host_turns(1).await;
    assert!(s.step(&[]).unwrap().is_empty());
    assert_eq!(s.counts(), (1, 0));
    assert_eq!(s.runtime().backlog_len(), 1);
    s.ack(2);
    assert!(s.step(&[]).unwrap().is_empty());
    assert_eq!(s.counts(), (1, 0));
    assert_eq!(s.runtime().backlog_len(), 0);
}

#[tokio::test]
async fn denied_neighbor_root_does_not_gate_one_recipient_broadcast() {
    let mut s = Scene::open(|root, bytes| {
        single_broadcast(root, bytes);
        package(
            root,
            bytes,
            "provider",
            "permission_provider=true",
            "mode='permission-probe'\ngreeting='deny'\n",
        );
    });
    let first = s.step(&[join(1), hello()]).unwrap();
    assert_eq!(
        chats(&first, 1),
        ["You do not have permission to use this plugin command."]
    );
    assert_eq!(s.runtime().backlog_len(), 0);
    s.ack(1);
    s.host_turns(1).await;
    assert!(chats(&s.step(&[]).unwrap(), 1).is_empty());
    assert_eq!(s.counts(), (1, 0));
    s.ack(1);
    assert_eq!(s.runtime().backlog_len(), 2);
    s.ack(2);
    assert_eq!(chats(&s.step(&[]).unwrap(), 1), ["probe-init:1:1"]);
    assert_eq!(s.counts(), (1, 1));
}

#[tokio::test]
async fn pump_membership_is_rechecked_by_connection_at_ack_across_dimensions() {
    let mut s = Scene::open(single_broadcast);
    let registry = Arc::clone(&s.state.registry);
    let nether = Dimension::Nether;
    let world = crate::world::ChunkWorld::in_dimension(
        42,
        nether,
        Arc::new(mc_worldgen::NetherGenerator::try_new(42, Arc::clone(&registry.blocks)).unwrap()),
        &registry,
        mc_world::BlockStateId(registry.states.air),
        [8, 150, 8],
    );
    let mut child = TickState::new(registry, world, 2, 512);
    child.dimension = nether;
    s.state.other_dimensions.insert(nether, Box::new(child));
    let travel = PlayerInput::Command {
        connection: ConnectionId(1),
        command: "execute in the_nether run tp Guest3 8 150 8".into(),
        permission_level: 2,
    };
    s.step(&[join(1), join(2), join(3), hello()]).unwrap();
    // Give the command an established roster. Do not advance the writer
    // watermark until the command has moved the existing session.
    let travel_result = s.step(&[travel]).unwrap();
    assert!(
        s.state.other_dimensions[&nether]
            .connections
            .entity_of(ConnectionId(3))
            .is_some(),
        "transfer feedback: {:?}",
        chats(&travel_result, 1)
    );
    s.ack(1);
    s.host_turns(1).await;
    // Pump precedes inputs: three recipients at queue_change, four online at
    // ACK, but only two are still on the targeted connections.
    let before = s
        .step(&[
            PlayerInput::Leave {
                connection: ConnectionId(2),
            },
            join(4),
            join(5),
        ])
        .unwrap();
    assert!((1..=5).all(|id| chats(&before, id).is_empty()));
    let present = |id| s.state.connections.entity_of(ConnectionId(id)).is_some();
    assert!(present(1) && !present(2) && !present(3) && present(4) && present(5));
    let other = &s.state.other_dimensions[&nether].connections;
    assert!(other.entity_of(ConnectionId(3)).is_some());
    assert!(other.entity_of(ConnectionId(2)).is_none());
    assert_eq!(s.counts(), (2, 0));
    assert_eq!(s.runtime().backlog_len(), 6);
    s.ack(2);
    assert_eq!(s.counts(), (2, 0));
    s.ack(3);
    s.ack(3);
    let sent = s.step(&[]).unwrap();
    assert_eq!(chats(&sent, 1), ["probe-init:1:1", REPLY]);
    assert_eq!(chats(&sent, 3), ["probe-init:1:1"]);
    for id in [2, 4, 5] {
        assert!(chats(&sent, id).is_empty());
    }
    assert_eq!(s.counts(), (2, 3));
    eprintln!("fanout targeted=1,2,3 current=1,3,4,5 broadcast=1,3 nether=3 direct=1");
}

#[tokio::test]
async fn ungranted_storage_batch_has_no_prefix_while_broadcast_and_neighbor_progress() {
    let mut s = Scene::open(|root, bytes| {
        single_broadcast(root, bytes);
        package(
            root,
            bytes,
            "store",
            "events=['player.joined']",
            "mode='storage'\n",
        );
    });
    assert!(s.runtime().boundary.plugin_is_active("store"));
    s.step(&[join(1), hello()]).unwrap();
    s.ack(1);
    s.host_turns(2).await;
    assert!(!s.runtime().boundary.plugin_is_active("store"));
    s.step(&[]).unwrap();
    assert_eq!(s.counts(), (2, 0));
    assert_eq!(s.runtime().backlog_len(), 4);
    s.ack(2);
    assert_eq!(chats(&s.step(&[]).unwrap(), 1), ["probe-init:1:1", REPLY]);
    assert_eq!(s.counts(), (2, 2));
    assert_eq!(s.durable_plugins(3), PluginState::default());
}

#[tokio::test]
async fn mixed_guest_batch_disconnect_seals_the_recipient_before_chat_ack() {
    let mut s = Scene::open(|root, bytes| {
        package(
            root,
            bytes,
            "mixed",
            "events=['player.joined']",
            "mode='messaging'\nsize=1\n",
        );
    });
    s.step(&[join(1)]).unwrap();
    s.ack(1);
    s.host_turns(1).await;
    let immediate = s.step(&[]).unwrap();
    assert_eq!(s.counts(), (3, 0));
    assert_eq!(s.runtime().backlog_len(), 5);
    assert!(immediate.iter().any(|(id, queue)| {
        *id == ConnectionId(1)
            && matches!(queue.last(), Some(PlayerChange::Disconnect { reason }) if reason == "x")
    }));
    assert!(chats(&immediate, 1).is_empty());
    s.ack(2);
    // command_results counts calls to push_player, not accepted output.
    assert_eq!(s.counts(), (3, 2));
    assert!(chats(&s.step(&[]).unwrap(), 1).is_empty());
}

async fn armed(players: usize) -> Scene {
    let mut s = Scene::open(broadcasters);
    s.step(&(1..=players).map(join).collect::<Vec<_>>())
        .unwrap();
    s.ack(1);
    s.host_turns(players * SENDERS).await;
    s.step(&[]).unwrap();
    assert_eq!(s.counts(), (0, 0));
    s.ack(2);
    s.host_turns(1).await;
    s
}

#[tokio::test]
async fn exact_seal_capacity_delivers_in_order_and_neighbor_recovers_after_ack() {
    let mut s = armed(AT_LIMIT).await;
    let busy = s.step(&[hello()]).unwrap();
    assert_eq!(chats(&busy, 1), [plugin::COMMAND_BACKLOG_REFUSAL]);
    assert_eq!(
        s.runtime().backlog_len(),
        mc_script::MAX_SCRIPT_EVENT_QUEUE_CAPACITY
    );
    s.ack(2);
    assert_eq!(s.counts(), (BROADCASTS as u64, 0));
    let retained = s.step(&[hello()]).unwrap();
    assert_eq!(chats(&retained, 1), [plugin::COMMAND_BACKLOG_REFUSAL]);
    s.ack(4);
    let sent = s.step(&[hello()]).unwrap();
    let expected = (0..TIMERS)
        .map(|i| format!("timer-{i:02}:2:2"))
        .collect::<Vec<_>>();
    for id in 1..=AT_LIMIT {
        let messages = chats(&sent, id);
        assert_eq!(messages.len(), BROADCASTS);
        let (batches, remainder) = messages.as_chunks::<TIMERS>();
        assert!(remainder.is_empty());
        for batch in batches {
            assert_eq!(batch.as_slice(), expected);
        }
    }
    let total = (AT_LIMIT * BROADCASTS) as u64;
    assert_eq!(s.counts(), (BROADCASTS as u64, total));
    assert_eq!(s.runtime().backlog_len(), 1);
    s.ack(5);
    s.host_turns(1).await;
    assert!(chats(&s.step(&[]).unwrap(), 1).is_empty());
    s.ack(6);
    assert_eq!(chats(&s.step(&[]).unwrap(), 1), [REPLY]);
    assert_eq!(s.counts(), (BROADCASTS as u64 + 1, total + 1));
    assert_eq!(s.durable_plugins(7), PluginState::default());
    eprintln!(
        "fanout ordered_core_outputs={total} recipients={AT_LIMIT} neighbor refused=3,4 accepted=5 delivered=7"
    );
}

#[tokio::test]
async fn one_more_recipient_overflows_seal_then_queue_change_itself_saturates() {
    for (players, reason) in [(AT_LIMIT + 1, BACKLOG), (AT_LIMIT + 2, AUTHORITY)] {
        let mut s = armed(players).await;
        assert_eq!(s.step(&[]).unwrap_err(), reason);
        assert_eq!(s.counts(), (BROADCASTS as u64, 0));
        assert_eq!(
            s.runtime().backlog_len(),
            mc_script::MAX_SCRIPT_EVENT_QUEUE_CAPACITY + BROADCASTS
        );
        assert_eq!(s.durable_plugins(2), PluginState::default());
        eprintln!("fanout recipients={players} seal_refusal={reason} last_wal=2");
    }
}

#[tokio::test]
async fn prior_storage_results_awaiting_ack_leave_too_little_room_at_the_boundary() {
    let mut s = Scene::open(|root, bytes| {
        broadcasters(root, bytes);
        package(
            root,
            bytes,
            "store",
            "events=['player.joined']\ncapabilities=['storage']",
            "mode='storage'\n",
        );
    });
    s.step(&(1..=AT_LIMIT).map(join).collect::<Vec<_>>())
        .unwrap();
    // A legal lagged writer schedule: tick 1 becomes visible at tick 3, then
    // tick 2 at tick 4. No command is injected into the host's output queue.
    s.step(&[]).unwrap();
    s.ack(1);
    s.host_turns(AT_LIMIT * (SENDERS + 1)).await;
    s.step(&[]).unwrap();
    assert_eq!(s.counts(), ((2 * AT_LIMIT) as u64, 0));
    s.ack(2);
    s.host_turns(1).await;
    let retained = 4 * AT_LIMIT; // one read and one CAS, each with a result and trace
    assert_eq!(s.runtime().backlog_len(), retained);
    assert_eq!(s.step(&[]).unwrap_err(), BACKLOG);
    assert_eq!(s.counts(), ((2 * AT_LIMIT + BROADCASTS) as u64, 0));
    assert_eq!(
        s.runtime().backlog_len(),
        retained + mc_script::MAX_SCRIPT_EVENT_QUEUE_CAPACITY
    );
    let restored = s.durable_plugins(3);
    assert_eq!(
        restored.storage_value_version("store", "coins:player"),
        Some((Some("3"), 1))
    );
    eprintln!(
        "fanout previous_results={} retained={retained} last_wal=3 restored_coins=3",
        2 * AT_LIMIT
    );
}

#[tokio::test]
async fn two_individually_legal_waves_overlap_when_first_seal_still_awaits_ack() {
    let mut s = Scene::open(broadcasters);
    // Join in two ticks. Both cohorts are already online when the first
    // broadcast is emitted. Clocks 2 and 3 each fire eight batches.
    s.step(&(1..AT_LIMIT).map(join).collect::<Vec<_>>())
        .unwrap();
    s.step(&[join(AT_LIMIT)]).unwrap();
    s.ack(1);
    s.host_turns((AT_LIMIT - 1) * SENDERS).await;
    s.step(&[]).unwrap();
    s.ack(2);
    s.host_turns(SENDERS).await;
    s.step(&[]).unwrap();
    s.ack(3);
    s.host_turns(1).await;
    assert_eq!(s.counts(), (BROADCASTS as u64, 0));
    let capacity = mc_script::MAX_SCRIPT_EVENT_QUEUE_CAPACITY;
    assert_eq!(s.runtime().backlog_len(), capacity);
    assert_eq!(s.step(&[]).unwrap_err(), BACKLOG);
    assert_eq!(s.counts(), ((2 * BROADCASTS) as u64, 0));
    assert_eq!(s.runtime().backlog_len(), 2 * capacity);
    assert_eq!(s.durable_plugins(4), PluginState::default());
}

#[test]
fn without_plugins_ticks_publish_no_callback_work_or_wal_ack_request() {
    let mut state = crate::plugin_tests::fixture();
    let directory = tempfile::tempdir().unwrap();
    let config = CoreConfig::new(directory.path().into(), 42);
    state.plugin_runtime = PluginRuntime::open(&config).unwrap();
    let inputs = [join(1)];
    for batch in [inputs.as_slice(), &[], &[]] {
        let start = Instant::now();
        let previous = state.tick;
        plugin::acknowledge_events(&mut state, previous);
        let ack = start.elapsed();
        let (out, drains, times) = run_tick(&mut state, batch);
        let start = Instant::now();
        assert_eq!(plugin::seal_events(&mut state, out.tick), Ok(false));
        let seal = start.elapsed();
        assert!(chats(&drains, 1).is_empty());
        assert!(state.connections.entity_of(ConnectionId(1)).is_some());
        eprintln!(
            "fanout no_plugins tick={} ack_wall={ack:?} seal_wall={seal:?} wrapper_plugins_us={}",
            out.tick, times.plugins_us
        );
    }
}
