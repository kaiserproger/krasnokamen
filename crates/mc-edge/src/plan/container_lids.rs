//! Reconcile open lids on the same FIFO as their block and chunk geometry.

use super::*;
use mc_core::boundary::{BlockPos, ContainerLids, OpenContainerLid};
use mc_protocol::packets::play::{ClientboundBlockEvent, pack_block_pos};
use mc_world::BlockRegistry;

const RANGE: f64 = 64.0;
const CHUNK_RANGE: i32 = 4;

#[derive(Debug, Default)]
pub(super) struct LidBaseline {
    source: Option<Arc<ContainerLids>>,
    position: Option<[f64; 3]>,
    sent: HashMap<BlockPos, OpenContainerLid>,
    /// `true` means a chunk replacement needs the event even if unchanged.
    pending: HashMap<BlockPos, bool>,
    work: Vec<(BlockPos, bool)>,
    /// A refused FIFO suffix may leave any retired lid open on the client.
    retired: Vec<OpenContainerLid>,
}

impl LidBaseline {
    pub(super) fn begin_plan(&mut self) {
        self.retired.clear();
    }

    pub(super) fn world_unsent(&mut self) {
        for lid in self.retired.drain(..) {
            self.sent.insert(lid.position, lid);
            self.pending.entry(lid.position).or_default();
        }
        // Open events are replayed when the existing geometry repair runs.
    }

    fn retire(&mut self, pos: BlockPos) {
        if let Some(lid) = self.sent.remove(&pos) {
            self.retired.push(lid);
        }
    }
}

pub(super) fn plan(
    snapshot: &WorldSnapshot,
    viewer: &mut ViewerState,
    blocks: &BlockRegistry,
    forgot_chunks: bool,
    out: &mut Vec<PlannedPacket>,
    credit: &mut WorldCredit,
) {
    let lids = &snapshot.container_lids;
    let baseline = &mut viewer.container_lids;
    let changed = baseline
        .source
        .as_ref()
        .is_none_or(|old| !Arc::ptr_eq(old, lids));
    if changed {
        baseline.source = Some(Arc::clone(lids));
    }
    if changed || forgot_chunks {
        // Include closes even after their observer moved out of animation
        // range: the old geometry can still be held by the client.
        for &pos in baseline.sent.keys() {
            baseline.pending.entry(pos).or_default();
        }
    }
    if !lids.is_empty() && (changed || baseline.position != Some(viewer.position)) {
        let (cx, cz) = entity_chunk(viewer.position);
        for x in cx - CHUNK_RANGE..=cx + CHUNK_RANGE {
            for z in cz - CHUNK_RANGE..=cz + CHUNK_RANGE {
                if viewer.loaded_chunks.contains_key(&(x, z)) {
                    for lid in lids.in_chunk((x, z)) {
                        if in_range(viewer.position, lid.position) {
                            baseline.pending.entry(lid.position).or_default();
                        }
                    }
                }
            }
        }
    }
    baseline.position = Some(viewer.position);
    if !lids.is_empty() {
        // The contiguous tail contains only chunk frames that survived cache
        // encoding and byte credit. The pump queues that batch before us.
        for chunk in out.iter().rev().map_while(|packet| packet.chunk) {
            for lid in lids.in_chunk(chunk) {
                if baseline.sent.contains_key(&lid.position)
                    || in_range(viewer.position, lid.position)
                {
                    baseline.pending.insert(lid.position, true);
                }
            }
        }
    }
    if baseline.pending.is_empty() || credit.spent() {
        return;
    }
    let mut work = std::mem::take(&mut baseline.work);
    work.extend(baseline.pending.drain());
    work.sort_unstable_by_key(|(pos, _)| (pos.x, pos.y, pos.z));
    for &(pos, force) in &work {
        let chunk = (pos.x.div_euclid(16), pos.z.div_euclid(16));
        if !viewer.loaded_chunks.contains_key(&chunk) {
            viewer.container_lids.retire(pos);
        } else if viewer.chunk_repairs.contains(&chunk)
            || viewer.pending_blocks.contains(&pos)
            || !plan_lid(snapshot, viewer, blocks, pos, force, out, credit)
        {
            viewer.container_lids.pending.insert(pos, force);
        }
    }
    work.clear();
    viewer.container_lids.work = work;
}

fn plan_lid(
    snapshot: &WorldSnapshot,
    viewer: &mut ViewerState,
    blocks: &BlockRegistry,
    pos: BlockPos,
    force: bool,
    out: &mut Vec<PlannedPacket>,
    credit: &mut WorldCredit,
) -> bool {
    let baseline = &mut viewer.container_lids;
    let sent = baseline.sent.get(&pos).copied();
    let desired = snapshot.container_lids.at(pos);
    let block_type = match (sent, desired) {
        (last, Some(lid)) if last.is_some() || in_range(viewer.position, pos) => {
            if !force && last == Some(lid) {
                return true;
            }
            lid.block_type
        }
        (Some(last), None) => {
            let chunk = (pos.x.div_euclid(16), pos.z.div_euclid(16));
            if let Some(resident) = find_chunk(&snapshot.chunks, chunk) {
                let Some(block) = resident
                    .chunk
                    .get_block(
                        pos.x.rem_euclid(16) as u8,
                        pos.y,
                        pos.z.rem_euclid(16) as u8,
                    )
                    .and_then(|state| blocks.by_id(state))
                    .filter(|state| OpenContainerLid::animated_kind(state).is_some())
                else {
                    // Its block update replaced the old tile, not a lid close.
                    baseline.retire(pos);
                    return true;
                };
                block.block.raw_id
            } else {
                // The server evicted the chunk but the client still holds it.
                // An event for the last open block type can close that tile.
                last.block_type
            }
        }
        _ => return true,
    };
    let packet = ClientboundBlockEvent {
        position: pack_block_pos(pos.x, pos.y, pos.z),
        block_type,
        action: 1,
        parameter: desired.map_or(0, |lid| lid.openers),
    };
    if !try_push(out, credit, |out| {
        push_best_effort(out, viewer.connection, &packet)
    }) {
        return false;
    }
    if let Some(lid) = desired {
        baseline.sent.insert(pos, lid);
    } else {
        baseline.retire(pos);
    }
    true
}

fn in_range(viewer: [f64; 3], pos: BlockPos) -> bool {
    viewer
        .into_iter()
        .zip([pos.x, pos.y, pos.z])
        .map(|(p, b)| (p - f64::from(b)).powi(2))
        .sum::<f64>()
        < RANGE * RANGE
}

#[cfg(test)]
#[path = "container_lids_tests.rs"]
mod tests;
