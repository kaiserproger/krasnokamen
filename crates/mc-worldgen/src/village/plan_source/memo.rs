//! One memo per plan source. Only placement candidates enter it; a completed
//! negative is as reusable as a plan. Neither solves nor waits hold the index.

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, OnceLock};

use super::VillagePlan;

type Start = (i32, i32);
type Plan = Option<Arc<VillagePlan>>;
type Slot = Arc<OnceLock<Plan>>;

pub(super) const CAPACITY: usize = 64;

#[derive(Default)]
pub(super) struct PlanCache(Mutex<Index>);

#[derive(Default)]
struct Index {
    order: VecDeque<Start>,
    slots: HashMap<Start, Slot>,
}

pub(super) enum Lookup {
    Ready(Plan),
    Fill(Start, Slot),
    Pending(Start, Slot),
    Uncached(Start),
}

impl PlanCache {
    pub(super) fn lookup(&self, start: Start) -> Lookup {
        let mut index = self.0.lock().expect("plan index contains no user code");
        if let Some(slot) = index.slots.get(&start) {
            return match slot.get() {
                Some(plan) => Lookup::Ready(plan.clone()),
                None if Arc::strong_count(slot) == 1 => Lookup::Fill(start, Arc::clone(slot)),
                None => Lookup::Pending(start, Arc::clone(slot)),
            };
        }

        // FIFO among unpinned slots. Only this index hands out references,
        // so a count of one under its lock remains exclusive until reuse.
        let mut retired = None;
        let slot = if index.order.len() == CAPACITY {
            let Some(i) = index
                .order
                .iter()
                .position(|key| Arc::strong_count(&index.slots[key]) == 1)
            else {
                // Every slot is in use. Don't serialize unrelated keys or
                // displace a pending solve just to admit another candidate.
                return Lookup::Uncached(start);
            };
            let key = index.order.remove(i).expect("selected FIFO entry");
            let mut slot = index.slots.remove(&key).expect("indexed start");
            retired = Arc::get_mut(&mut slot).expect("unpinned slot").take();
            slot
        } else {
            Arc::new(OnceLock::new())
        };
        index.slots.insert(start, Arc::clone(&slot));
        index.order.push_back(start);
        drop(index);
        drop(retired); // potentially the last reference to a large assembly
        Lookup::Fill(start, slot)
    }
}

impl Lookup {
    pub(super) fn resolve(self, solve: impl FnOnce(Start) -> Plan) -> Plan {
        let (start, slot) = match self {
            Self::Ready(plan) => return plan,
            Self::Fill(start, slot) | Self::Pending(start, slot) => (start, Some(slot)),
            Self::Uncached(start) => (start, None),
        };
        // Solve synchronously, never queue behind the requesting worker. The
        // borrow detects a non-plan-free callback before it can self-wait.
        // On unwind both the borrow and OnceLock's initialization are released;
        // another caller can supply its own equivalent, thread-local queries.
        thread_local! {
            static RESOLVING: RefCell<()> = const { RefCell::new(()) };
        }
        RESOLVING.with(|active| {
            let _guard = active
                .try_borrow_mut()
                .expect("plan queries must be plan-free");
            match slot {
                Some(slot) => slot.get_or_init(|| solve(start)).clone(),
                None => solve(start),
            }
        })
    }
}
