//! Plan from one serial snapshot. No reads may load a chunk, and no receiver
//! may also be a structural edit (including a vacated piston source).
use crate::boundary::BlockPos;
use crate::fluids::{Fluid, hydro};
use crate::tick::TickState;
use mc_domain::EntityId;
use mc_placement::Face;

/// Absolute postimage for a distinct cell outside the structural footprint.
pub(crate) struct Receiver {
    pub(crate) pos: BlockPos,
    pub(crate) kind: Fluid,
    pub(crate) q: u16,
}

impl Receiver {
    pub(crate) fn cell(&self, state: &TickState) -> (BlockPos, u32) {
        (self.pos, hydro::projection(state, self.kind, self.q))
    }

    pub(super) fn write(self, state: &mut TickState, writes: &mut Vec<(BlockPos, u32)>) {
        hydro::write(state, self.pos, self.kind, self.q, writes);
    }
}

/// For construction and moving blocks: displace only *open* stock. The
/// caller authorizes the unique structural postimages and must separately
/// prove that closed carriers are preserved one-to-one, not created or lost.
pub(crate) fn displacement(
    state: &TickState,
    actor: Option<EntityId>,
    cells: &[(BlockPos, u32)],
) -> Option<Vec<Receiver>> {
    displacement_with(state, actor, cells, |_| true)
}

/// A surveyed build must not export displaced stock beyond its authority.
pub(crate) fn displacement_with(
    state: &TickState,
    actor: Option<EntityId>,
    cells: &[(BlockPos, u32)],
    allowed: impl Fn(BlockPos) -> bool,
) -> Option<Vec<Receiver>> {
    let mut receivers = Vec::new();
    for &(pos, _) in cells {
        let (kind, q) = if let Some(q) = hydro::free(state, pos, Fluid::Water) {
            (Fluid::Water, q)
        } else if let Some(q) = hydro::free(state, pos, Fluid::Lava) {
            (Fluid::Lava, q)
        } else {
            continue;
        };
        if q != 0 {
            reserve_with(
                state,
                actor,
                cells,
                (pos, kind, q),
                &mut receivers,
                &allowed,
            )?;
        }
    }
    Some(receivers)
}

/// Player placement also uses this for a previously occupied wet slab, etc.
pub(crate) fn reserve(
    state: &TickState,
    actor: Option<EntityId>,
    cells: &[(BlockPos, u32)],
    pos: BlockPos,
    kind: Fluid,
    q: u16,
    receivers: &mut Vec<Receiver>,
) -> Option<()> {
    reserve_with(state, actor, cells, (pos, kind, q), receivers, |_| true)
}

pub(crate) fn reserve_with(
    state: &TickState,
    actor: Option<EntityId>,
    cells: &[(BlockPos, u32)],
    (pos, kind, mut left): (BlockPos, Fluid, u16),
    receivers: &mut Vec<Receiver>,
    allowed: impl Fn(BlockPos) -> bool,
) -> Option<()> {
    if left == 0 {
        return Some(());
    }
    if !hydro::active(state, pos) {
        return None;
    }
    for face in [
        Face::Down,
        Face::North,
        Face::South,
        Face::West,
        Face::East,
        Face::Up,
    ] {
        let [dx, dy, dz] = face.offset();
        let at = BlockPos {
            x: pos.x + dx,
            y: pos.y + dy,
            z: pos.z + dz,
        };
        if !allowed(at)
            || cells.iter().any(|&(p, _)| p == at)
            || !hydro::active(state, at)
            || actor.is_some_and(|actor| crate::spawn_protection::protected(state, actor, at))
        {
            continue;
        }
        let existing = receivers.iter_mut().find(|r| r.pos == at);
        let Some(q) = (match &existing {
            Some(r) => (r.kind == kind).then_some(r.q),
            None => hydro::free(state, at, kind),
        }) else {
            continue;
        };
        let amount = left.min(hydro::BUCKET - q);
        if amount == 0 {
            continue;
        }
        if let Some(r) = existing {
            r.q += amount;
        } else {
            receivers.push(Receiver {
                pos: at,
                kind,
                q: q + amount,
            });
        }
        left -= amount;
        if left == 0 {
            return Some(());
        }
    }
    None
}

/// Only after every structural edit, receiver and debit has been admitted.
pub(crate) fn apply_displacement(
    state: &mut TickState,
    receivers: Vec<Receiver>,
    writes: &mut Vec<(BlockPos, u32)>,
) {
    let start = writes.len();
    for receiver in receivers {
        receiver.write(state, writes);
    }
    // Shape settlement replays the block list. Replaying an older ID first
    // would invalidate a newly stored fractional remainder in the same cell.
    crate::tick::blocks::finish_writes(writes, start);
}
