//! Order live block acknowledgements and position syncs behind held terrain.
//!
//! Written block repairs still use the reliable prefix. A geometry-dependent
//! control uses the world FIFO after the relevant held chunks reconcile, so it
//! cannot overtake their updates or an already queued full chunk image.

use std::collections::VecDeque;

use bytes::Bytes;
use mc_core::boundary::{PlayerChange, TickOutput, WorldSnapshot};
use tokio::sync::mpsc::error::TrySendError;

use super::{HashMap, ViewerState, entity_chunk, find_chunk};
use crate::server::{PositionGroup, WorldSender};

type Chunk = (i32, i32);

#[derive(Debug)]
pub(crate) struct Support {
    chunks: Vec<Chunk>,
    position_sync: bool,
    vehicle: Option<mc_domain::EntityId>,
    prepared: bool,
}

impl Support {
    pub(crate) fn ack(viewer: &ViewerState, prefix: &[PlayerChange]) -> Option<Self> {
        if viewer.loaded_chunks.is_empty() && viewer.support_order.pending.is_empty() {
            return None;
        }
        let mut support = Self {
            chunks: Vec::new(),
            position_sync: false,
            vehicle: None,
            prepared: false,
        };
        support.add_player(&viewer.loaded_chunks, viewer.position);
        for change in prefix {
            if let PlayerChange::BlockResynced { position, .. } = change {
                // A placed block and the face that supported its placement can
                // be on opposite sides of a chunk boundary. The ACK boundary
                // has a sequence but not the face or the input position.
                let x = position.x;
                let z = position.z;
                for (x, z) in [
                    (x, z),
                    (x.saturating_sub(1), z),
                    (x.saturating_add(1), z),
                    (x, z.saturating_sub(1)),
                    (x, z.saturating_add(1)),
                ] {
                    support.add(&viewer.loaded_chunks, (x.div_euclid(16), z.div_euclid(16)));
                }
            }
        }
        Some(support)
    }

    pub(crate) fn position(viewer: &ViewerState, destination: [f64; 3]) -> Option<Self> {
        let mut support = Self {
            chunks: Vec::new(),
            position_sync: true,
            vehicle: viewer.vehicles.get(&viewer.entity_id).copied(),
            prepared: false,
        };
        support.add_player(&viewer.loaded_chunks, destination);
        (!support.chunks.is_empty() || support.vehicle.is_some()).then_some(support)
    }

    fn add_player(&mut self, held: &HashMap<Chunk, u64>, [x, y, z]: [f64; 3]) {
        // Horizontal footprint of the native player body. A centre-chunk
        // lookup alone misses support at an edge or a corner of four chunks.
        let half = mc_blueprint::PLAYER_BODY.half_width();
        let (min_x, min_z) = entity_chunk([x - half, y, z - half]);
        let (max_x, max_z) = entity_chunk([x + half, y, z + half]);
        for x in min_x..=max_x {
            for z in min_z..=max_z {
                self.add(held, (x, z));
            }
        }
    }

    fn add(&mut self, held: &HashMap<Chunk, u64>, chunk: Chunk) {
        if held.contains_key(&chunk) && !self.chunks.contains(&chunk) {
            self.chunks.push(chunk);
        }
    }

    fn ready(&self, viewer: &ViewerState, snapshot: &WorldSnapshot) -> bool {
        // Java snaps the rider back to its mount if it receives the landing
        // position before SetPassengers detaches it. A refused detach must
        // complete its entity repair before the correction, too.
        if let Some(id) = self.vehicle
            && let Some(tracked) = viewer.tracked_entities.get(&id)
            && (tracked.resend
                || tracked.type_id == super::UNDELIVERED_TYPE
                || (viewer.vehicles.get(&viewer.entity_id) == Some(&id)
                    && !snapshot.entities.get(id).is_some_and(|entity| {
                        entity.appearance.passengers.contains(&viewer.entity_id)
                    })))
        {
            return false;
        }
        self.prepared
            && self.chunks.iter().all(|pos| {
                let Some(revision) = viewer.loaded_chunks.get(pos) else {
                    // An enqueued forget supersedes old-level debt for this chunk.
                    return true;
                };
                !viewer.skipped
                    && !viewer.forget_all
                    && !viewer.chunk_repairs.contains(pos)
                    && find_chunk(&snapshot.chunks, *pos)
                        .is_some_and(|chunk| chunk.revision == *revision)
                    && !viewer
                        .pending_blocks
                        .iter()
                        .any(|block| (block.x.div_euclid(16), block.z.div_euclid(16)) == *pos)
            })
    }
}

#[derive(Debug)]
enum Control {
    Ack(Bytes),
    Position(PositionGroup),
}

#[derive(Debug, Default)]
pub(crate) struct SupportOrder {
    pending: VecDeque<(Control, Support)>,
    positions: VecDeque<PositionGroup>,
}

impl SupportOrder {
    pub(crate) fn defer(&mut self, frame: Bytes, support: Support) -> Result<(), ()> {
        if self.pending.len() == crate::fanout::RELIABLE_QUEUE_BOUND {
            return Err(());
        }
        let control = if support.position_sync {
            let group = PositionGroup::new(frame);
            self.positions.push_back(group.clone());
            Control::Position(group)
        } else {
            Control::Ack(frame)
        };
        self.pending.push_back((control, support));
        Ok(())
    }

    pub(crate) fn attach_motion(
        &self,
        world: &WorldSender,
        frame: Bytes,
    ) -> Result<Option<Bytes>, ()> {
        match self.positions.back() {
            Some(position) => world.attach_motion(position, frame),
            None => Ok(Some(frame)),
        }
    }

    pub(crate) fn cancel_positions<'a>(
        &'a mut self,
        world: &'a WorldSender,
    ) -> impl Iterator<Item = Bytes> + 'a {
        self.pending
            .retain(|(control, _)| matches!(control, Control::Ack(_)));
        self.positions
            .drain(..)
            .flat_map(move |position| world.cancel_position(position))
    }

    pub(crate) fn clear(&mut self) {
        self.pending.clear();
        self.positions.clear();
    }
}

/// Keep unsent controls in order on refusal. No world-credit exemption for
/// geometry, and no dependency on admission or repair of an unrelated chunk.
/// Before planning, flush only older controls with no debt in this snapshot;
/// after routing, optimistic planner baselines have been rolled back on refusal.
pub(crate) fn flush_support(
    viewer: &mut ViewerState,
    world: &WorldSender,
    output: &TickOutput,
    before_plan: bool,
) {
    while viewer
        .support_order
        .positions
        .front()
        .is_some_and(PositionGroup::claimed)
    {
        viewer.support_order.positions.pop_front();
    }
    if viewer.support_order.pending.is_empty() {
        return;
    }
    let Some(projection) = output.in_dimension(viewer.dimension) else {
        return;
    };
    let snapshot = &projection.snapshot;
    while world.capacity() != 0
        && viewer
            .support_order
            .pending
            .front()
            .is_some_and(|(_, support)| support.ready(viewer, snapshot))
    {
        let (control, support) = viewer
            .support_order
            .pending
            .pop_front()
            .expect("ready support");
        let refused = match control {
            Control::Ack(frame) => match world.try_send(frame) {
                Ok(()) => continue,
                Err(TrySendError::Full(frame)) => Some(Control::Ack(frame)),
                Err(TrySendError::Closed(_)) => None,
            },
            Control::Position(group) => match world.try_send_position(&group) {
                Ok(()) => continue,
                Err(TrySendError::Full(())) => Some(Control::Position(group)),
                Err(TrySendError::Closed(())) => None,
            },
        };
        if let Some(control) = refused {
            viewer.support_order.pending.push_front((control, support));
            break;
        }
        viewer.support_order.clear();
        return;
    }
    if before_plan {
        let position = snapshot
            .entities
            .get(viewer.entity_id)
            .map_or(viewer.position, |entity| entity.position);
        for (_, support) in viewer
            .support_order
            .pending
            .iter_mut()
            .rev()
            .take_while(|(_, support)| !support.prepared)
        {
            if !support.position_sync {
                support.add_player(&viewer.loaded_chunks, position);
            }
            support.prepared = true;
        }
    }
}
