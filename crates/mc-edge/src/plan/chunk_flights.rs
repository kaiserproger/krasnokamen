//! One flight per missing column in an immutable publication. The resident
//! cache stays frozen: an early encode must not change another viewer's
//! admission or provisional byte charges from cold to warm.
use super::*;
use parking_lot::Mutex;
use rayon::prelude::*;

// The publication fixes the centre and its four anti-xray neighbours.
type Column = (mc_core::dimensions::Dimension, (i32, i32));

fn missing(packet: &PlannedPacket) -> Option<Column> {
    packet
        .chunk
        .filter(|_| packet.data.is_empty())
        .map(|pos| (packet.chunk_dimension, pos))
}

struct Pending<T> {
    owner: T,
    packets: Vec<PlannedPacket>,
    start: usize,
}

enum Flight<T> {
    Encoding(Vec<Arc<Pending<T>>>),
    Done(Option<CachedChunk>),
}

struct Flights<T> {
    columns: HashMap<Column, Flight<T>>,
    scratch: Vec<Vec<u8>>,
}

impl<T> Flights<T> {
    // Subscription and completion linearize on the same table. Only bounded
    // batch metadata crosses this lock, never encoding, planning or routing.
    fn subscribe(&mut self, pending: &Arc<Pending<T>>) -> Vec<Column> {
        let mut claimed = Vec::new();
        for key in pending.packets[pending.start..].iter().filter_map(missing) {
            let flight = self.columns.entry(key).or_insert_with(|| {
                claimed.push(key);
                Flight::Encoding(Vec::new())
            });
            if let Flight::Encoding(waiters) = flight {
                waiters.push(Arc::clone(pending));
            }
        }
        claimed
    }

    fn complete(
        &mut self,
        key: Column,
        result: Option<CachedChunk>,
        scratch: Vec<u8>,
    ) -> Vec<Arc<Pending<T>>> {
        self.scratch.push(scratch);
        let slot = self.columns.get_mut(&key).expect("claimed column");
        let Flight::Encoding(waiters) = std::mem::replace(slot, Flight::Done(result)) else {
            unreachable!("one encoder per column");
        };
        waiters
    }

    fn fill(&self, packets: &mut [PlannedPacket]) {
        for packet in packets {
            if let Some(key) = missing(packet) {
                let Flight::Done(result) = &self.columns[&key] else {
                    unreachable!("last dependency owns the continuation");
                };
                if let Some(chunk) = result {
                    packet.data = chunk.frame.clone();
                }
            }
        }
    }
}

impl ChunkPacketCache {
    /// Each row has one exclusive owner, transferred (not copied) to its
    /// last dependency. `finish` receives empty chunk data only on failure.
    pub(crate) fn for_each_ready<T: Send + Sync>(
        &mut self,
        output: &TickOutput,
        registries: &PlanRegistries<'_>,
        rows: &mut [T],
        plan: impl Fn(&mut T, &Self) -> (Vec<PlannedPacket>, Option<usize>) + Sync,
        finish: impl Fn(&mut T, Vec<PlannedPacket>) + Sync,
        measure: bool,
    ) -> std::time::Duration {
        let cache = &*self;
        let flights = Mutex::new(Flights {
            columns: HashMap::default(),
            scratch: Vec::new(),
        });
        let plan = &plan;
        let finish = &finish;
        // Give each worker a share even on small rosters. Bound the page
        // so a skewed viewer does not strand a long unstealable suffix.
        let page = rows
            .len()
            .div_ceil(rayon::current_num_threads())
            .clamp(1, 8);
        let resume = &|mut row: Pending<&mut T>| {
            flights.lock().fill(&mut row.packets[row.start..]);
            finish(row.owner, row.packets);
        };
        rayon::scope_fifo(|scope| {
            let flights = &flights;
            // Queue the viewer pages before their columns on the submitting
            // worker. Progress never requires a particular steal order.
            for owners in rows.chunks_mut(page) {
                scope.spawn_fifo(move |scope| {
                    for owner in owners {
                        let (packets, start) = plan(owner, cache);
                        let Some(start) = start else {
                            finish(owner, packets);
                            continue;
                        };
                        let row = Arc::new(Pending {
                            owner,
                            packets,
                            start,
                        });
                        let keys = flights.lock().subscribe(&row);
                        // One reference for registration and one per in-flight
                        // miss. Exactly one into_inner succeeds, even when all
                        // columns completed before this viewer subscribed.
                        if let Some(ready) = Arc::into_inner(row) {
                            resume(ready);
                        }
                        for key in keys {
                            scope.spawn_fifo(move |_| {
                                let buffer = flights.lock().scratch.pop();
                                let mut scratch =
                                    buffer.unwrap_or_else(|| Vec::with_capacity(64 * 1024));
                                let result = cache.encode(output, registries, key, &mut scratch);
                                let waiters = flights.lock().complete(key, result, scratch);
                                // Only subscribers of this column participate.
                                // Unfinished viewers surrender their reference and
                                // return immediately, without waiting for a peer.
                                waiters
                                    .into_par_iter()
                                    .filter_map(Arc::into_inner)
                                    .for_each(resume);
                            });
                        }
                    }
                });
            }
        });
        let start = measure.then(std::time::Instant::now);
        for (key, flight) in flights.into_inner().columns {
            if let Flight::Done(Some(chunk)) = flight {
                self.entries.insert(key, chunk);
            }
        }
        start.map(|s| s.elapsed()).unwrap_or_default()
    }
}
