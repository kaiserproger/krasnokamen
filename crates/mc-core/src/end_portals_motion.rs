//! The first End contact ends the source sweep for heat and landing.
//! The saved position is inside the accepted hull. Hold its cell while the
//! player changes pose in the same session; a rejoin starts standing again.
use super::{BlockPos, Dimension, EntityId, PORTAL, TickState};
use crate::entities::EntitySlot;
use crate::portals::travel::CONTACT_INSET;
use crate::registry::{HAZARD_FIRE, HAZARD_LAVA};
use mc_physics::mth::floor_i32;
use rustc_hash::FxHashMap;
use std::cell::Cell;

/// The same open Minkowski bounds for motion and final admission. Do not
/// infer a positive overlap from floor(centre + radius) at a cell boundary.
pub(crate) struct Bounds {
    min: [f64; 3],
    max: [f64; 3],
}

impl Bounds {
    const FIRE_INSET: f64 = 1e-5_f32 as f64;

    pub(crate) fn portal(cell: BlockPos, width: f64, height: f64) -> Self {
        Self::new(cell, width - CONTACT_INSET, height, 0.375, 0.75)
    }

    /// Java 26.3 checkInsideBlocks deflates the moving body on every axis.
    /// Fire's inside shape is the entire cell, not its outline or the End slab.
    pub(crate) fn fire(cell: BlockPos, width: f64, height: f64) -> Self {
        let inset = Self::FIRE_INSET;
        Self::new(cell, width - inset, height, inset, 1.0 - inset)
    }

    fn new(cell: BlockPos, w: f64, h: f64, bottom: f64, top: f64) -> Self {
        let [x, y, z] = [cell.x, cell.y, cell.z].map(f64::from);
        Self {
            min: [x - w, y + bottom - h, z - w],
            max: [x + 1.0 + w, y + top, z + 1.0 + w],
        }
    }

    pub(crate) fn contains(&self, pos: [f64; 3]) -> bool {
        (0..3).all(|i| self.min[i] < pos[i] && pos[i] < self.max[i])
    }
}

/// The existing collision sampler visits the entire motion envelope, including
/// the step margin. Only a positive broad phase needs the winning turn or any
/// additional world reads. A rejected prediction leaves no state behind.
#[derive(Default)]
pub(crate) struct Probe {
    candidate: Cell<bool>,
    turn: Cell<[f64; 3]>,
}

impl Probe {
    #[inline]
    pub(crate) fn observe(&self, path: &str) {
        if matches!(path, "end_portal" | "lava" | "fire" | "soul_fire") {
            self.candidate.set(true);
        }
    }

    #[inline]
    pub(crate) fn turn(&self) -> Option<&Cell<[f64; 3]>> {
        self.candidate.get().then_some(&self.turn)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SourcePose {
    Clipped,
    Accepted,
    Predicted,
}

#[derive(Clone, Copy)]
pub(crate) struct Entry {
    pub position: [f64; 3],
    pub cell: BlockPos,
    pose: SourcePose,
}

impl Entry {
    /// A descent can finish safely within the portal instead of snapping
    /// back to its upper face. Never move the source body through the
    /// bottom or past an intervening block on the remaining horizontal leg.
    pub(crate) fn settle(
        &mut self,
        state: &TickState,
        slot: EntitySlot,
        to: [f64; 3],
        unobstructed: bool,
    ) -> bool {
        let body = state.entities.body(slot);
        let bounds = Bounds::portal(self.cell, body.half_width, body.height);
        if !unobstructed || !bounds.contains(to) {
            self.pose = SourcePose::Clipped;
            return false;
        }
        if self.pose != SourcePose::Clipped {
            if to == self.position {
                return false;
            }
            // The destination sync supersedes predictions inside this same
            // overlap. Keep the previously accepted dry point for custody.
            self.pose = SourcePose::Predicted;
            return true;
        }
        if state.entities.pos(slot)[1] >= bounds.max[1]
            && to[1] >= f64::from(self.cell.y)
            && self.clear_tail(state, to, body.half_width, body.height)
        {
            self.position = to;
            self.pose = SourcePose::Accepted;
        }
        false
    }

    fn clear_tail(&self, state: &TickState, to: [f64; 3], width: f64, height: f64) -> bool {
        let from = self.position;
        let range = |axis: usize, low: f64, high: f64| {
            floor_i32(from[axis].min(to[axis]) - low)..=floor_i32(from[axis].max(to[axis]) + high)
        };
        for x in range(0, width, width) {
            for z in range(2, width, width) {
                for y in range(1, 0.0, height) {
                    let Some(block) = state.world.block_at(x, y, z) else {
                        return false;
                    };
                    if block != state.registry.states.air
                        && !state
                            .registry
                            .blocks
                            .by_id(mc_world::BlockStateId(block))
                            .is_some_and(|b| b.block.id.as_str() == PORTAL)
                    {
                        return false;
                    }
                }
            }
        }
        true
    }

    fn reconcile(self, state: &mut TickState, id: EntityId) {
        if self.pose == SourcePose::Predicted
            && let Some(slot) = state.entities.slot_of_any(id)
            && let Some(player) = state.players.get(&id)
            && player.awaiting_teleport.is_none()
        {
            let [yaw, pitch, _] = state.entities.rot(slot);
            state.correct_position(player.connection, state.entities.pos(slot), yaw, pitch);
        }
    }
}

/// One contact hit per tick, with lava taking precedence over fire. The
/// hazard pass emits the hit, but a later fall must not get its place in
/// the actor's merge order just because falls are emitted during input.
#[derive(Clone, Copy, Default)]
pub(crate) struct Heat {
    pub flags: u8,
    pub seq: Option<u32>,
}

impl Heat {
    fn observe(&mut self, flags: u8) {
        if flags & HAZARD_LAVA != 0 && self.flags & HAZARD_LAVA == 0 {
            // A later lava hit cannot inherit an earlier fire's priority.
            self.seq = None;
        }
        self.flags |= flags;
    }
}

#[derive(Default)]
struct Exposure {
    heat: Heat,
    entry: Option<Entry>,
}

/// One sparse row per exposed player, not per packet. Fire along the
/// accepted path counts even when the final pose has left the block.
#[derive(Default)]
pub(crate) struct Batch {
    available: [bool; Dimension::ALL.len()],
    exposures: FxHashMap<EntityId, Exposure>,
}

/// The coordinator takes sibling worlds out of TickState during local ticks.
/// A missing world must not hold the player like a cold destination does.
pub(crate) fn begin_tick(state: &mut TickState) {
    let available = Dimension::ALL.map(|d| crate::dimensions::travel::world(state, d).is_some());
    let prepare = |world: &mut TickState| {
        let mut batch = std::mem::take(&mut world.contact_hazards_scratch.end_motion);
        batch.available = available;
        // A removed gate must fence outstanding predictions before the
        // next move can be interpreted as ordinary source-world movement.
        batch.exposures.retain(|id, row| {
            row.heat = Heat::default();
            let Some(entry) = row.entry else { return false };
            let held = world.entities.slot_of(*id).is_some_and(|slot| {
                let timer = world.entities.row(slot).entity_life.portal;
                timer.elapsed != 0
                    && timer.cooldown == 0
                    && world.entities.pos(slot) == entry.position
                    && (entry.pose != SourcePose::Predicted
                        || (available[destination(world, *id) as usize]
                            && super::named(world, entry.cell, "end_portal")))
            });
            if !held {
                entry.reconcile(world, *id);
            }
            held
        });
        world.contact_hazards_scratch.end_motion = batch;
    };
    prepare(state);
    for world in state.other_dimensions.values_mut() {
        prepare(world);
    }
}

fn destination(state: &TickState, id: EntityId) -> Dimension {
    if state.dimension != Dimension::End {
        Dimension::End
    } else {
        let player = &state.players[&id];
        if player.respawn_point.is_some() {
            player.respawn_dimension
        } else {
            Dimension::Overworld
        }
    }
}

pub(crate) fn cancel_admission(state: &mut TickState, id: EntityId) {
    if let Some(entry) = state
        .contact_hazards_scratch
        .end_motion
        .exposures
        .remove(&id)
        .and_then(|row| row.entry)
    {
        entry.reconcile(state, id);
    }
}

impl Batch {
    /// Reserve a slot only when a real landing competes with earlier heat,
    /// including heat from another accepted Move in this input batch.
    pub(crate) fn reserve_before_fall(
        &mut self,
        id: EntityId,
        contact: &Contact,
        seq: u32,
    ) -> bool {
        let row = if contact.before_landing != 0 {
            self.exposures.entry(id).or_default()
        } else if let Some(row) = self.exposures.get_mut(&id) {
            row
        } else {
            return false;
        };
        row.heat.observe(contact.before_landing);
        if row.heat.flags == 0 || row.heat.seq.is_some() {
            return false;
        }
        row.heat.seq = Some(seq);
        true
    }

    pub(crate) fn accept(&mut self, id: EntityId, contact: Contact) {
        let row = self.exposures.entry(id).or_default();
        row.heat.observe(contact.heat);
        row.entry = contact.entry;
    }

    pub(crate) fn travel_fire(&mut self, id: EntityId) {
        self.exposures
            .entry(id)
            .or_default()
            .heat
            .observe(HAZARD_FIRE);
    }

    pub(crate) fn entered(&self, id: EntityId) -> bool {
        self.exposures
            .get(&id)
            .is_some_and(|row| row.entry.is_some())
    }

    pub(crate) fn accepted_heat(&self, id: EntityId) -> Heat {
        let Some(row) = self.exposures.get(&id) else {
            return Heat::default();
        };
        // Lava is a fluid: its pre-transfer sweep only applies at an End
        // crossing. Ordinary fluid immersion still belongs to the body scan.
        if row.entry.is_some() {
            row.heat
        } else {
            Heat {
                flags: row.heat.flags & HAZARD_FIRE,
                seq: row.heat.seq,
            }
        }
    }

    pub(crate) fn cancel(&mut self, id: EntityId) {
        self.exposures.remove(&id);
    }

    /// Movement and portal admission both check live eligibility first. A
    /// shorter pose does not undo the crossing, but removing the cell does.
    pub(crate) fn held(&self, state: &TickState, slot: EntitySlot) -> Option<Entry> {
        let entry = self.exposures.get(&state.entities.body(slot).id)?.entry?;
        if entry.position != state.entities.pos(slot) {
            return None;
        }
        #[cfg(test)]
        READS.with(|reads| reads.set(reads.get() + 1));
        super::named(state, entry.cell, "end_portal").then_some(entry)
    }
}

#[cfg(test)]
std::thread_local! {
    static READS: Cell<usize> = const { Cell::new(0) };
}

#[cfg(test)]
pub(crate) fn take_reads() -> usize {
    READS.with(|reads| reads.replace(0))
}

#[derive(Default)]
pub(crate) struct Contact {
    pub entry: Option<Entry>,
    pub heat: u8,
    before_landing: u8,
}

impl Contact {
    /// The ordinary scan already covers the body. Probe only the new leading
    /// layers, before paying for a collision sweep on a possible fire contact.
    pub(crate) fn new_fire_layer(state: &TickState, slot: EntitySlot, dy: f64) -> bool {
        let body = state.entities.body(slot);
        let [x, y, z] = state.entities.pos(slot);
        let edge = if dy > 0.0 {
            y + body.height - Bounds::FIRE_INSET
        } else {
            y + Bounds::FIRE_INSET
        };
        let start = floor_i32(edge);
        let end = floor_i32(edge + dy);
        if start == end {
            return false;
        }
        let layers = if start < end {
            start + 1..=end
        } else {
            end..=start - 1
        };
        let width = body.half_width - Bounds::FIRE_INSET;
        for layer in layers {
            for bx in floor_i32(x - width)..=floor_i32(x + width) {
                for bz in floor_i32(z - width)..=floor_i32(z + width) {
                    if state
                        .world
                        .block_at(bx, layer, bz)
                        .and_then(|id| state.registry.hazard_flags.get(id as usize))
                        .is_some_and(|flags| flags & HAZARD_FIRE != 0)
                    {
                        return true;
                    }
                }
            }
        }
        false
    }

    pub(crate) fn along(
        state: &TickState,
        slot: EntitySlot,
        turn: Option<[f64; 3]>,
        to: [f64; 3],
    ) -> Self {
        let mut contact = Self::default();
        let body = state.entities.body(slot);
        let life = &state.entities.row(slot).entity_life;
        let player = &state.players[&body.id];
        if player.vitals.is_dead() || life.mount.vehicle.is_some() {
            return contact;
        }
        let batch = &state.contact_hazards_scratch.end_motion;
        let can_enter = batch.available[destination(state, body.id) as usize]
            && life.portal.cooldown == 0
            && !crate::mounts::occupied(&state.entities, &life.mount);
        if can_enter && let Some(entry) = batch.held(state, slot) {
            contact.entry = Some(entry);
            return contact;
        }
        let Some(turn) = turn else {
            return contact;
        };
        let mut from = state.entities.pos(slot);
        let shape = [body.half_width, body.height];
        if from == to {
            contact.leg(state, shape, from, to, can_enter);
            contact.before_landing = contact.heat;
            return contact;
        }
        let vertical_end = [from[0], turn[1], from[2]];
        if from != vertical_end {
            contact.leg(state, shape, from, vertical_end, can_enter);
            contact.before_landing = contact.heat;
            if contact.entry.is_some() {
                return contact;
            }
            from = vertical_end;
        }
        for next in [turn, [to[0], turn[1], to[2]], to] {
            if next != from {
                contact.leg(state, shape, from, next, can_enter);
                if contact.entry.is_some() {
                    break;
                }
                from = next;
            }
        }
        // A winning raised step settles only *after* the horizontal legs.
        if turn[1] > to[1] {
            contact.before_landing = contact.heat;
        }
        contact
    }

    /// Earliest open overlap on this leg. The only diagonal leg is a real
    /// combined terrain/body sweep. Never interpolate across a step or slide.
    fn leg(
        &mut self,
        state: &TickState,
        [width, height]: [f64; 2],
        from: [f64; 3],
        to: [f64; 3],
        can_enter: bool,
    ) {
        let delta = std::array::from_fn(|i| to[i] - from[i]);
        let mut portal = f64::INFINITY;
        let mut lava = f64::INFINITY;
        let mut fire = f64::INFINITY;
        for y in floor_i32(from[1].min(to[1]))..=floor_i32(from[1].max(to[1]) + height) {
            for x in floor_i32(from[0].min(to[0]) - width)..=floor_i32(from[0].max(to[0]) + width) {
                for z in
                    floor_i32(from[2].min(to[2]) - width)..=floor_i32(from[2].max(to[2]) + width)
                {
                    #[cfg(test)]
                    READS.with(|reads| reads.set(reads.get() + 1));
                    let Some(id) = state.world.block_at(x, y, z) else {
                        continue;
                    };
                    let flags = state
                        .registry
                        .hazard_flags
                        .get(id as usize)
                        .copied()
                        .unwrap_or(0);
                    let cell = BlockPos { x, y, z };
                    let bounds = if flags & HAZARD_FIRE != 0 {
                        Bounds::fire(cell, width, height)
                    } else if !can_enter {
                        continue;
                    } else if flags & HAZARD_LAVA != 0 {
                        Bounds::new(cell, width, height, 0.0, 1.0)
                    } else if state
                        .registry
                        .blocks
                        .by_id(mc_world::BlockStateId(id))
                        .is_some_and(|block| block.block.id.as_str() == PORTAL)
                    {
                        Bounds::portal(cell, width, height)
                    } else {
                        continue;
                    };
                    let Some((near, exit)) = overlap(from, delta, bounds.min, bounds.max) else {
                        continue;
                    };
                    let enter = near.max(0.0);
                    if flags & (HAZARD_FIRE | HAZARD_LAVA) == 0 && enter < portal {
                        portal = enter;
                        // An existing overlap holds the exact same pose. For
                        // new contact, advance at most the collision tolerance
                        // into the open slab, never beyond the accepted leg.
                        if near < 0.0 {
                            self.entry = Some(Entry {
                                position: from,
                                cell,
                                pose: SourcePose::Clipped,
                            });
                            return;
                        }
                        let length = delta[0].abs().max(delta[1].abs()).max(delta[2].abs());
                        let t = enter + ((exit - enter) * 0.5).min(1e-7 / length);
                        // Half of a one-ULP crossing can round back onto
                        // the open face. Keep an interior representable point.
                        let position = std::array::from_fn(|i| {
                            (from[i] + t * delta[i])
                                .clamp(bounds.min[i].next_up(), bounds.max[i].next_down())
                        });
                        self.entry = Some(Entry {
                            position,
                            cell,
                            pose: SourcePose::Clipped,
                        });
                    } else if flags & HAZARD_LAVA != 0 {
                        lava = lava.min(enter);
                    } else if flags & HAZARD_FIRE != 0 {
                        fire = fire.min(enter);
                    }
                }
            }
        }
        if lava < portal {
            self.heat |= HAZARD_LAVA;
        }
        if fire < portal {
            self.heat |= HAZARD_FIRE;
        }
    }
}

/// Minkowski-expanded cell versus the feet segment, excluding grazing faces
/// and isolated edge/corner hits (unlike a projectile's closed hit box).
fn overlap(from: [f64; 3], delta: [f64; 3], min: [f64; 3], max: [f64; 3]) -> Option<(f64, f64)> {
    let (mut enter, mut exit) = (f64::NEG_INFINITY, 1.0_f64);
    for i in 0..3 {
        if delta[i] == 0.0 {
            if from[i] <= min[i] || from[i] >= max[i] {
                return None;
            }
        } else {
            let a = (min[i] - from[i]) / delta[i];
            let b = (max[i] - from[i]) / delta[i];
            enter = enter.max(a.min(b));
            exit = exit.min(a.max(b));
        }
    }
    (enter.max(0.0) < exit).then_some((enter, exit))
}
