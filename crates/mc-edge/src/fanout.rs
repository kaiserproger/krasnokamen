//! Slow-consumer fanout: [`TickOutput`] -> per-connection framed bytes.
//!
//! Split traffic classes:
//!
//! - **World state** (chunks, entity snapshots, block deltas) and one-shot
//!   visuals, including visual-only explosions: best-effort within world
//!   credit. A competing producer can still refuse a planned send; snapshot
//!   state is re-planned, but visuals may drop.
//! - **Player changes and explosion knockback**: reliable FIFO; overflow
//!   disconnects rather than silently dropping an authoritative effect.
//!   Each publish sums a recipient's explosion impulses into one packet, so
//!   a large visual burst cannot fill that FIFO. On broadcast lag, cumulative
//!   knockback epochs identify affected recipients for an explicit disconnect;
//!   unaffected viewers reconcile against retained snapshots.
//!
//! `publish` plans with `rayon` (one owner per viewer); each packet is
//! framed once at plan time with threshold-256 compression, and encoded
//! chunk frames are shared across viewers by refcount.
//! The adaptation point for a future reliable-channel split in
//! `TickOutput` delivery is here: the caller already routes by
//! [`Priority`], so a split source only changes the input side.

use std::collections::HashMap;

use mc_core::boundary::TickOutput;
use mc_domain::ConnectionId;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::plan::{PlanRegistries, PlannedPacket, TickPlanIndex, ViewerState, plan_viewer_indexed};

/// Per-connection reliable queue bound, in items. World queues are bounded
/// in frames and bytes ([`crate::server::world_queue()`]).
pub const RELIABLE_QUEUE_BOUND: usize = 512;

/// Routing priority for one framed packet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Priority {
    /// Never dropped; overflow disconnects the connection.
    Reliable,
    /// Reliable self-motion, ordered after an outstanding position sync.
    Impulse,
    /// World queue; snapshot state is repaired on refusal, visuals may drop.
    BestEffort,
    /// Batch start followed by exactly `count` chunks and one finished frame.
    /// The pump queues the entire group atomically, charging every frame slot.
    ChunkBatch(usize),
}

/// One framed, addressed packet ready for the per-connection queues.
#[derive(Debug, Clone)]
pub struct AddressedPacket {
    pub connection: ConnectionId,
    pub data: bytes::Bytes,
    pub priority: Priority,
}

/// Test-only single-publish fixture. The pump supplies the real world's
/// registries, tag rules and shared frame cache to `publish_with_registries_chain`.
#[cfg(test)]
pub(crate) fn publish<'a>(
    output: &TickOutput,
    viewers: impl Iterator<Item = &'a mut ViewerState> + Send,
    view_distance: i32,
) -> Vec<AddressedPacket> {
    use std::sync::LazyLock;
    struct Fallback {
        biomes: mc_data::Registry,
        blocks: mc_world::BlockRegistry,
        items: mc_data::items::ItemRegistry,
        block_entity_types: mc_data::block_entity_types::BlockEntityTypeRegistry,
    }
    static FALLBACK: LazyLock<Fallback> = LazyLock::new(|| {
        let biomes = mc_data::Registry {
            id: mc_data::Identifier::parse("minecraft:worldgen/biome").expect("static id parses"),
            entries: vec![
                mc_data::Identifier::parse("minecraft:plains").expect("static id parses"),
            ],
        };
        let blocks = mc_world::BlockRegistry::from_report(
            &mc_data::blocks::krasnokamen_required_blocks_report(),
        )
        .expect("required blocks report builds");
        Fallback {
            biomes,
            blocks,
            items: mc_data::items::krasnokamen_required_items(),
            block_entity_types:
                mc_data::block_entity_types::krasnokamen_required_block_entity_types(),
        }
    });
    let registries = PlanRegistries {
        biomes: &FALLBACK.biomes,
        blocks: &FALLBACK.blocks,
        items: &FALLBACK.items,
        block_entity_types: &FALLBACK.block_entity_types,
    };
    // Fallback path has no shared cache (tests/single calls); per-call
    // cache still dedups viewers within this publish.
    let mut cache = crate::plan::ChunkPacketCache::new();
    publish_with_registries(output, viewers, view_distance, &registries, &mut cache)
}

/// [`publish`] with explicit registries (tests + future server wiring).
/// `chunk_cache` is owned by the caller across publishes: framed chunk
/// packets (including authoritative baked light) are reused by revision.
/// Viewers plan against a frozen cache and resume on their own last miss.
pub fn publish_with_registries<'a>(
    output: &TickOutput,
    viewers: impl Iterator<Item = &'a mut ViewerState> + Send,
    view_distance: i32,
    registries: &PlanRegistries<'_>,
    chunk_cache: &mut crate::plan::ChunkPacketCache,
) -> Vec<AddressedPacket> {
    publish_with_registries_chain(
        output,
        viewers,
        view_distance,
        registries,
        chunk_cache,
        None,
    )
}

/// [`publish_with_registries`] with the pump's coalesced publication history:
/// a viewer whose publish was skipped stays contiguous through `chain` instead
/// of paying a full rescan, and history the chain cannot reach still rescans
/// with the reason recorded.
pub(crate) fn publish_with_registries_chain<'a>(
    output: &TickOutput,
    viewers: impl Iterator<Item = &'a mut ViewerState> + Send,
    view_distance: i32,
    registries: &PlanRegistries<'_>,
    chunk_cache: &mut crate::plan::ChunkPacketCache,
    history: Option<&crate::plan::PublicationHistory>,
) -> Vec<AddressedPacket> {
    let rows = publish_each(
        output,
        viewers,
        view_distance,
        registries,
        chunk_cache,
        history,
        |_, batch| batch,
    );
    // The collecting API promises input order and global refusal offsets.
    // The pump instead addresses a single session as soon as it is ready.
    let mut packets = Vec::new();
    for (viewer, batch) in rows {
        batch.append_to(viewer, &mut packets);
    }
    packets
}

pub(crate) struct ViewerBatch {
    packets: Vec<PlannedPacket>,
    marker: Option<bytes::Bytes>,
}

#[derive(Default)]
struct PlanCounts {
    packets: AtomicUsize,
    chunks: AtomicUsize,
    unplanned: AtomicUsize,
    bytes: AtomicUsize,
}

/// Release a session immediately. Only the small, ordered result of each
/// owner crosses the final publication fence on the pump path.
pub(crate) fn publish_each<'a, R: Send + Sync>(
    output: &TickOutput,
    viewers: impl Iterator<Item = &'a mut ViewerState> + Send,
    view_distance: i32,
    registries: &PlanRegistries<'_>,
    chunk_cache: &mut crate::plan::ChunkPacketCache,
    history: Option<&crate::plan::PublicationHistory>,
    deliver: impl Fn(&mut ViewerState, ViewerBatch) -> R + Sync,
) -> impl Iterator<Item = (&'a mut ViewerState, R)> {
    let probe = crate::plan::item_probe::enabled().then(std::time::Instant::now);
    chunk_cache.retain_resident(output);
    chunk_cache.deltas.begin();
    // One delta per dimension, even if the root also lists its own projection.
    let mut chunk_deltas: HashMap<_, Option<std::sync::Arc<_>>> = HashMap::new();
    for projection in std::iter::once(output).chain(output.snapshot.dimensions.values()) {
        chunk_deltas
            .entry(projection.snapshot.dimension)
            .or_insert_with(|| {
                chunk_cache
                    .deltas
                    .delta(projection)
                    .map(std::sync::Arc::new)
            });
    }
    let mut rows: Vec<_> = viewers
        .map(|v| {
            let reserved = v.recorder && v.world_credit > 0;
            (v, reserved, None)
        })
        .collect();
    let index_start = probe.map(|_| std::time::Instant::now());
    let cache = &*chunk_cache;
    let indices: HashMap<_, _> = std::iter::once(output)
        .chain(output.snapshot.dimensions.values())
        .map(|projection| {
            let dimension = projection.snapshot.dimension;
            let entities = &projection.snapshot.entities;
            // A viewer that already holds a direct predecessor of this
            // snapshot gives the cheapest index, so it wins. Otherwise a
            // viewer that already holds the published revision is a `same`
            // viewer and needs no delta at all: it must not preempt the chain
            // for the viewers that are behind, so it is only the fallback when
            // nobody is behind.
            let mut direct = None;
            let mut current = None;
            let mut behind = false;
            for (viewer, ..) in rows
                .iter()
                .filter(|(viewer, ..)| viewer.dimension == dimension)
            {
                let Some(previous) = viewer.previous_entities() else {
                    continue;
                };
                if previous.revision() == entities.base_revision() {
                    direct.get_or_insert(previous);
                } else if previous.revision() == entities.revision() {
                    current.get_or_insert(previous);
                } else {
                    behind = true;
                }
            }
            let mut index = TickPlanIndex::with_previous(projection, direct.or(current));
            let chain = history.map(|history| history.chain(dimension));
            if direct.is_none()
                && behind
                && let Some(chain) = chain
            {
                // The chain keeps the viewers whose publish the pump skipped
                // contiguous: bridge the base most of them hold, and let the
                // rest rescan with a named reason.
                let bridge = TickPlanIndex::bridge(
                    chain,
                    entities.revision(),
                    rows.iter()
                        .filter(|(viewer, ..)| viewer.dimension == dimension)
                        .filter_map(|(viewer, ..)| viewer.previous_entities()),
                );
                if let Some((base, _, changed)) = bridge {
                    index = TickPlanIndex::with_chain(projection, base, &changed);
                }
            }
            (
                dimension,
                index
                    .with_reveals(projection, cache.anti_xray())
                    .with_chunk_delta(chunk_deltas.get(&dimension).cloned().flatten())
                    .with_chain_info(chain.map(|chain| chain.info()).unwrap_or_default()),
            )
        })
        .collect();
    // A recorder's tick marker is the first world frame of the publish. Its
    // slot and bytes are reserved before planning so the bounds hold;
    // without a free slot nothing else is planned either, and that tick has
    // no marker.
    let marker = rows
        .iter()
        .any(|(viewer, ..)| viewer.recorder)
        .then(|| crate::recorder::tick_marker_frame(output.tick, output.times.wall_start_unix_ns));
    let marker_bytes = marker.as_ref().map_or(0, bytes::Bytes::len);
    // Counters for the plan debug line: a rescan is per-viewer O(chunk square), so its
    // per-publish delta says whether a fanout step comes from rescans or from move volume.
    // The guard must name the target the line is emitted on: a bare `enabled!(DEBUG)` asks the
    // default target (this module, mc_edge::fanout), which a `mc_edge::server::plan=debug` filter
    // leaves off, and the line would never be written.
    let plan_debug = tracing::enabled!(target: "mc_edge::server::plan", tracing::Level::DEBUG);
    let rescans_before = if plan_debug {
        rows.iter().map(|(v, ..)| v.rescans).sum::<u64>()
    } else {
        0
    };
    let scanned_before = if plan_debug {
        rows.iter().map(|(v, ..)| v.entities_scanned).sum::<u64>()
    } else {
        0
    };
    let counts = PlanCounts::default();
    // Planning, encoding and delivery now overlap. Report the inclusive
    // pipeline wall and the disjoint cache publication tail, never their sum
    // with individual worker intervals.
    let plan_clock = (plan_debug || probe.is_some()).then(std::time::Instant::now);
    let fill_time = chunk_cache.for_each_ready(
        output,
        registries,
        &mut rows,
        |(viewer, reserved, _), cache| {
            if *reserved {
                viewer.world_credit -= 1;
                viewer.world_bytes = viewer.world_bytes.saturating_sub(marker_bytes);
            }
            viewer.deferred_updates = 0;
            let dimension = viewer.dimension;
            let packets = output
                .in_dimension(dimension)
                .map_or_else(Vec::new, |projection| {
                    plan_viewer_indexed(
                        projection,
                        viewer,
                        view_distance,
                        cache,
                        &indices[&dimension],
                        registries,
                    )
                });
            (packets, viewer.cold_batch.map(|(start, _, _)| start))
        },
        |(viewer, reserved, result), mut packets| {
            if viewer.cold_batch.is_some() {
                packets.retain(|packet| {
                    if let Some(pos) = packet.chunk
                        && packet.data.is_empty()
                    {
                        viewer.defer_chunk(pos);
                        return false;
                    }
                    true
                });
                let dimension = viewer.dimension;
                let projection = output.in_dimension(dimension).expect("planned dimension");
                viewer.finish_cold_batch(
                    projection,
                    &indices[&dimension],
                    registries,
                    &mut packets,
                );
            }
            if plan_clock.is_some() {
                counts.packets.fetch_add(packets.len(), Ordering::Relaxed);
                counts
                    .unplanned
                    .fetch_add(usize::from(packets.is_empty()), Ordering::Relaxed);
                counts.chunks.fetch_add(
                    packets.iter().filter(|p| p.chunk.is_some()).count(),
                    Ordering::Relaxed,
                );
                if probe.is_some() {
                    counts.bytes.fetch_add(
                        packets.iter().map(|p| p.data.len()).sum(),
                        Ordering::Relaxed,
                    );
                }
            }
            let marker = marker.as_ref().filter(|_| *reserved).cloned();
            *result = Some(deliver(viewer, ViewerBatch { packets, marker }));
        },
        plan_clock.is_some(),
    );
    let plan_time = plan_clock
        .map(|start| start.elapsed().saturating_sub(fill_time))
        .unwrap_or_default();
    let packets = counts.packets.into_inner();
    if plan_debug {
        let chunk_packets = counts.chunks.into_inner();
        let viewers_unplanned = counts.unplanned.into_inner();
        let (hit, miss) = indices.values().fold((0u64, 0u64), |(hit, miss), index| {
            let (h, m) = index.move_tallies();
            (hit + h, miss + m)
        });
        tracing::debug!(
            target: "mc_edge::server::plan",
            tick = output.tick,
            viewers = rows.len(),
            viewers_unplanned,
            packets,
            chunk_packets,
            plan_ns = plan_time.as_nanos() as u64,
            plan_us = plan_time.as_micros() as u64,
            rescans = rows.iter().map(|(v, ..)| v.rescans).sum::<u64>() - rescans_before,
            entities_scanned = rows.iter().map(|(v, ..)| v.entities_scanned).sum::<u64>()
                - scanned_before,
            rescan_gap = rows.iter().map(|(v, ..)| v.rescans_gap).sum::<u64>(),
            rescan_no_history = rows.iter().map(|(v, ..)| v.rescans_no_history).sum::<u64>(),
            move_hits = hit,
            move_misses = miss,
            "pump plan"
        );
    }
    if let (Some(start), Some(index_start), Some(plan_clock)) = (probe, index_start, plan_clock) {
        let total_time = start.elapsed();
        let bytes = counts.bytes.into_inner();
        let (item_pairs, all_pairs) =
            crate::plan::item_probe::tracked_item_pairs(rows.iter().map(|(viewer, ..)| &**viewer));
        eprintln!(
            "edge items: tick={} viewers={} packets={packets} bytes={bytes} item_pairs={item_pairs} \
             all_pairs={all_pairs} {} prelude_ms={:.3} index_ms={:.3} plan_ms={:.3} fill_ms={:.3} \
             total_ms={:.3} probe_ms={:.3}",
            output.tick,
            rows.len(),
            crate::plan::item_probe::take_line(),
            index_start.duration_since(start).as_secs_f64() * 1000.0,
            plan_clock.duration_since(index_start).as_secs_f64() * 1000.0,
            plan_time.as_secs_f64() * 1000.0,
            fill_time.as_secs_f64() * 1000.0,
            total_time.as_secs_f64() * 1000.0,
            (start.elapsed() - total_time).as_secs_f64() * 1000.0,
        );
    }
    rows.into_iter().map(|(viewer, _, result)| {
        (
            viewer,
            result.expect("every viewer released before publication ends"),
        )
    })
}

impl ViewerBatch {
    /// Refuse an overflowing session before exposing any of its frames.
    pub(crate) fn overflows(&self) -> bool {
        self.packets.len() > RELIABLE_QUEUE_BOUND
            && self.packets.iter().filter(|packet| packet.reliable).count() > RELIABLE_QUEUE_BOUND
    }

    pub(crate) fn append_to(self, viewer: &mut ViewerState, addressed: &mut Vec<AddressedPacket>) {
        let connection = viewer.connection;
        let Self { marker, packets } = self;
        let count = packets
            .iter()
            .filter(|packet| packet.chunk.is_some())
            .count();
        addressed
            .reserve(packets.len() + usize::from(marker.is_some()) + 2 * usize::from(count > 0));
        if let Some(marker) = marker {
            addressed.push(AddressedPacket {
                connection,
                data: marker,
                priority: Priority::BestEffort,
            });
        }
        viewer.address_world_prefix(addressed.len());
        let mut chunks_left = count;
        let mut started = false;
        for packet in packets {
            if packet.chunk.is_some() && !started {
                use mc_protocol::packets::{Packet, play::ClientboundChunkBatchStart};
                addressed.push(AddressedPacket {
                    connection,
                    data: mc_protocol::frame::encode_frame(
                        ClientboundChunkBatchStart::ID,
                        &[],
                        mc_protocol::frame::Compression::Threshold(256),
                    )
                    .expect("empty batch start frames"),
                    priority: Priority::ChunkBatch(count),
                });
                started = true;
            }
            let chunk = packet.chunk.is_some();
            addressed.push(AddressedPacket {
                connection,
                data: packet.data,
                priority: if packet.reliable {
                    use mc_protocol::packets::{Packet as _, play::ClientboundExplode};
                    if packet.id == ClientboundExplode::ID {
                        Priority::Impulse
                    } else {
                        Priority::Reliable
                    }
                } else {
                    Priority::BestEffort
                },
            });
            if chunk {
                chunks_left -= 1;
                if chunks_left == 0 {
                    use mc_protocol::packets::{Packet, play::ClientboundChunkBatchFinished};
                    let mut body = Vec::new();
                    ClientboundChunkBatchFinished {
                        batch_size: count as i32,
                    }
                    .encode(&mut body)
                    .expect("bounded batch count encodes");
                    addressed.push(AddressedPacket {
                        connection,
                        data: mc_protocol::frame::encode_frame(
                            ClientboundChunkBatchFinished::ID,
                            &body,
                            mc_protocol::frame::Compression::Threshold(256),
                        )
                        .expect("batch finished frames"),
                        priority: Priority::BestEffort,
                    });
                }
            }
        }
    }
}

/// Connections whose reliable output exceeds the bound. The caller must
/// disconnect them: reliable packets are never skipped, so an over-full
/// reliable queue means the consumer is gone.
///
/// Counts reliable packets per connection; any connection with more than
/// [`RELIABLE_QUEUE_BOUND`] queued reliable packets overflows. (The
/// live queue depth is owned by the server layer; this pure helper lets
/// the pump decide from a single `publish` batch.)
pub fn reliable_overflow(packets: &[AddressedPacket]) -> Vec<ConnectionId> {
    let mut counts: HashMap<ConnectionId, usize> = HashMap::new();
    for packet in packets {
        if matches!(packet.priority, Priority::Reliable | Priority::Impulse) {
            *counts.entry(packet.connection).or_default() += 1;
        }
    }
    counts
        .into_iter()
        .filter(|(_, count)| *count > RELIABLE_QUEUE_BOUND)
        .map(|(connection, _)| connection)
        .collect()
}

#[cfg(test)]
#[path = "fanout_tests.rs"]
mod fanout_tests;

#[cfg(test)]
#[path = "chunk_batch_tests.rs"]
mod chunk_batch_tests;
