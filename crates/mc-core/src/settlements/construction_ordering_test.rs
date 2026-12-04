//! Feature-only ordering witness. FIFO I/O belongs to a startup worker, not the tick owner.
use std::io::{BufRead, BufReader, Read};
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};
use std::sync::{OnceLock, mpsc};

use super::{TickState, construction::access};

const DISARMED: u8 = 0;
const ARMED: u8 = 1;
const PAUSED: u8 = 2;
const RESUMED: u8 = 3;
const INPUT_ERROR: u8 = 4;

struct Fence {
    status: AtomicU8,
    high: AtomicU64,
    low: AtomicU64,
}

impl Fence {
    const fn new() -> Self {
        Self {
            status: AtomicU8::new(DISARMED),
            high: AtomicU64::new(0),
            low: AtomicU64::new(0),
        }
    }

    fn arm(&self, target: uuid::Uuid) {
        let value = target.as_u128();
        self.high.store((value >> 64) as u64, Ordering::Relaxed);
        self.low.store(value as u64, Ordering::Relaxed);
        self.status.store(ARMED, Ordering::Release);
    }
    fn accept(&self, result: &Result<uuid::Uuid, String>) {
        match result {
            Ok(target) => self.arm(*target),
            Err(_) => self.status.store(INPUT_ERROR, Ordering::Release),
        }
    }

    fn target(&self) -> uuid::Uuid {
        uuid::Uuid::from_u128(
            (u128::from(self.high.load(Ordering::Relaxed)) << 64)
                | u128::from(self.low.load(Ordering::Relaxed)),
        )
    }

    fn observe(&self, state: &mut TickState) {
        let status = self.status.load(Ordering::Acquire);
        if status != ARMED && status != PAUSED {
            return;
        }
        let target = self.target();
        if state.entities.slot_of_uuid(target).is_none() {
            return;
        }
        if status == PAUSED && state.tick_control.frozen() {
            return;
        }
        if status == ARMED {
            if !access::bound_builder(&state.settlements, target) {
                return;
            }
            state.tick_control.set_frozen(true);
            self.status.store(PAUSED, Ordering::Release);
            self.emit(state, target, "paused");
        } else {
            // Called only on the next simulated planner tick, not frozen input ticks.
            self.status.store(RESUMED, Ordering::Release);
            self.emit(state, target, "resumed");
        }
    }

    fn emit(&self, state: &TickState, target: uuid::Uuid, event: &'static str) {
        if let Some(sender) = EVENTS.get()
            && sender.try_send(snapshot(state, target, event)).is_err()
        {
            self.status.store(INPUT_ERROR, Ordering::Release);
        }
    }
}

static FENCE: Fence = Fence::new();
static EVENTS: OnceLock<mpsc::SyncSender<Snapshot>> = OnceLock::new();

#[derive(serde::Serialize)]
struct Snapshot {
    event: &'static str,
    tick: u64,
    game_tick: u64,
    uuid: String,
    binding_count: usize,
    binding: Option<String>,
    worker_slot: String,
}

fn snapshot(state: &TickState, target: uuid::Uuid, event: &'static str) -> Snapshot {
    let mut bindings = 0;
    let mut binding = None;
    for record in state.settlements.records() {
        for project in access::projects(record) {
            if project.builder.is_some_and(|(worker, _)| worker == target) {
                bindings += 1;
                binding = Some((record.id, project.structure.as_str()));
            }
        }
    }
    let (structure, worker_slot) = match binding {
        Some((id, handle)) => (
            Some(handle.to_owned()),
            format!("{:?}", super::production::worker_slot(state, id, target)),
        ),
        None => (None, "no binding".to_owned()),
    };
    Snapshot {
        event,
        tick: state.tick,
        game_tick: state.tick_control.game_ticks(state.tick),
        uuid: target.to_string(),
        binding_count: bindings,
        binding: structure,
        worker_slot,
    }
}
fn read_arm(path: &std::path::Path) -> Result<uuid::Uuid, String> {
    let file = std::fs::File::open(path).map_err(|error| format!("open FIFO: {error}"))?;
    let mut line = String::new();
    let count = BufReader::new(file.take(64))
        .read_line(&mut line)
        .map_err(|error| format!("read FIFO: {error}"))?;
    if count == 0 {
        return Err("FIFO EOF before UUID".into());
    }
    line.trim()
        .parse()
        .map_err(|error| format!("invalid UUID: {error}"))
}

/// Start the diagnostic input before the tick owner exists. The FIFO opens and
/// reads once on this worker; an absent arm path leaves the feature disarmed.
pub fn start() {
    let Some(path) = std::env::var_os("KRASNOKAMEN_AUTOCRAFT_ORDERING_ARM") else {
        return;
    };
    let (sender, receiver) = mpsc::sync_channel::<Snapshot>(4);
    assert!(EVENTS.set(sender).is_ok(), "ordering witness started twice");
    std::thread::Builder::new()
        .name("autocraft-ordering-input".into())
        .spawn(move || {
            let result = read_arm(std::path::Path::new(&path));
            FENCE.accept(&result);
            match result {
                Ok(target) => {
                    eprintln!("autocraft ordering: armed uuid={target}");
                    for event in receiver {
                        eprintln!(
                            "autocraft ordering: {}",
                            serde_json::to_string(&event).expect("ordering snapshot")
                        );
                    }
                }
                Err(error) => {
                    eprintln!("autocraft ordering: input error: {error}");
                }
            }
        })
        .expect("spawn autocraft ordering input");
}

pub(super) fn observe(state: &mut TickState) {
    FENCE.observe(state);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settlements::construction::{Project, access, tests::fixture};
    use crate::settlements::production;
    use mc_script::ScriptOperationFailure;

    #[test]
    fn disarmed_and_unrelated_arms_never_freeze() {
        let (mut state, id, slot) = fixture();
        let worker = state.entities.row(slot).uuid;
        access::push_project(
            state.settlements.get_mut(id).unwrap(),
            Project {
                settlement: id,
                blueprint: "road".into(),
                level: 1,
                origin: [1, 201, 1],
                rotation: 0,
                building: None,
                structure: "real-binding".into(),
                ordered: false,
                builder: Some((worker, None)),
                order_seq: None,
            },
        );
        let fence = Fence::new();
        fence.observe(&mut state); // no arm input, including no FIFO file
        assert!(!state.tick_control.frozen());
        let absent = Fence::new();
        let dir = tempfile::tempdir().unwrap();
        let result = read_arm(&dir.path().join("missing-fifo"));
        assert!(result.is_err());
        absent.accept(&result);
        absent.observe(&mut state);
        assert!(!state.tick_control.frozen());
        assert_eq!(absent.status.load(Ordering::Acquire), INPUT_ERROR);
        fence.arm(uuid::Uuid::from_u128(worker.as_u128() ^ 1));
        fence.observe(&mut state);
        assert!(!state.tick_control.frozen());
        assert_eq!(fence.status.load(Ordering::Acquire), ARMED);
        assert_eq!(
            access::project_of_builder(state.settlements.get(id).unwrap(), worker)
                .unwrap()
                .structure,
            "real-binding"
        );
    }

    #[test]
    fn pause_resume_is_one_shot_and_preserves_binding_and_worker_slot() {
        let (mut state, id, slot) = fixture();
        let worker = state.entities.row(slot).uuid;
        access::push_project(
            state.settlements.get_mut(id).unwrap(),
            Project {
                settlement: id,
                blueprint: "road".into(),
                level: 1,
                origin: [1, 201, 1],
                rotation: 0,
                building: None,
                structure: "real-binding".into(),
                ordered: false,
                builder: Some((worker, None)),
                order_seq: None,
            },
        );
        let before = state.settlements.get(id).unwrap().clone();
        assert_eq!(
            production::worker_slot(&state, id, worker),
            Err(ScriptOperationFailure::Busy)
        );
        let fence = Fence::new();
        fence.arm(worker);
        fence.observe(&mut state);
        assert!(state.tick_control.frozen());
        assert_eq!(fence.status.load(Ordering::Acquire), PAUSED);
        fence.observe(&mut state);
        assert!(state.tick_control.frozen());
        assert_eq!(fence.status.load(Ordering::Acquire), PAUSED);
        let game_before = snapshot(&state, worker, "paused").game_tick;
        state.tick_control.set_frozen(false);
        state.tick += 1;
        state.tick_control.begin_tick(state.tick);
        fence.observe(&mut state);
        fence.observe(&mut state);
        assert!(snapshot(&state, worker, "resumed").game_tick > game_before);
        assert!(!state.tick_control.frozen());
        assert_eq!(fence.status.load(Ordering::Acquire), RESUMED);
        assert_eq!(state.settlements.get(id).unwrap().revision, before.revision);
        let after = state.settlements.get(id).unwrap();
        assert_eq!(access::projects(after).count(), 1);
        assert_eq!(
            access::project_of_builder(after, worker).unwrap().builder,
            Some((worker, None))
        );
        assert_eq!(
            production::worker_slot(&state, id, worker),
            Err(ScriptOperationFailure::Busy)
        );
    }
}
