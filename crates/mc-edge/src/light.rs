//! Authoritative baked-light transport and per-viewer reconciliation.
//!
//! Loads and repairs carry full light. Updates replace only changed layers.
//! A baseline owns only section descriptors; their nibble allocations remain
//! shared (COW). It advances only after a packet fits the world queue, so a
//! deferred update is encoded from the newest snapshot, including zero masks
//! that clear light after an emitter disappears.

use mc_domain::ConnectionId;
use mc_protocol::packets::play::{GameEvent, LightData, LightUpdate};
use mc_world::chunk::{Chunk, SectionLight};
use rustc_hash::FxHashMap;

use crate::plan::{PlannedPacket, WorldCredit, push_best_effort, push_reliable, try_push};

/// Full frames and light-only repairs share the unbaked snapshot policy.
pub(crate) fn baked_light(chunk: &Chunk) -> Option<mc_world::light::ChunkLight> {
    let baked = mc_world::light::ChunkLight::from_chunk(chunk);
    if baked.is_none() {
        tracing::warn!(
            chunk_x = chunk.pos.x,
            chunk_z = chunk.pos.z,
            "unbaked core snapshot: sending empty wire light"
        );
    }
    baked
}

pub(crate) fn chunk_light(chunk: &Chunk) -> LightData {
    let Some(baked) = baked_light(chunk) else {
        return LightData::empty();
    };
    let wire = mc_world::wire::encode_chunk_light(&baked, chunk.has_skylight);
    LightData {
        sky_y_mask: wire.sky_y_mask,
        block_y_mask: wire.block_y_mask,
        empty_sky_y_mask: wire.empty_sky_y_mask,
        empty_block_y_mask: wire.empty_block_y_mask,
        sky_updates: wire.sky_updates,
        block_updates: wire.block_updates,
    }
}

/// Slot zero and the slab above the column are constant for the lifetime of
/// a held chunk. An omitted bit retains the receiver's layer; an empty bit
/// clears it. Never expand unchanged COW sections or infer an unknown base.
fn changed_light(sent: &[SectionLight], chunk: &Chunk) -> LightData {
    let current = &chunk.section_lights;
    if sent.len() != current.len() || current.len() != chunk.geometry().section_count() {
        return chunk_light(chunk);
    }
    let mut light = LightData::empty();
    let mut masks = [0_i64; 4];
    for (index, (before, after)) in sent.iter().zip(current).enumerate() {
        let bit = 1_i64 << (index + 1);
        for (channel, old, new, updates) in [
            (0, &before.sky, &after.sky, &mut light.sky_updates),
            (1, &before.block, &after.block, &mut light.block_updates),
        ] {
            if channel == 0 && !chunk.has_skylight {
                continue;
            }
            let (Some(old), Some(new)) = (old, new) else {
                return chunk_light(chunk);
            };
            if old == new {
                continue;
            }
            if new.is_zero() {
                masks[channel + 2] |= bit;
            } else {
                masks[channel] |= bit;
                updates.push(new.to_vec());
            }
        }
    }
    for (mask, output) in masks.into_iter().zip([
        &mut light.sky_y_mask,
        &mut light.block_y_mask,
        &mut light.empty_sky_y_mask,
        &mut light.empty_block_y_mask,
    ]) {
        if mask != 0 {
            output.push(mask);
        }
    }
    light
}

#[derive(Debug, Default)]
pub(crate) struct LightBaseline {
    sent: FxHashMap<(i32, i32), LightState>,
}

#[derive(Debug, Default)]
struct LightState {
    sent: Vec<SectionLight>,
    observed: Vec<SectionLight>,
    /// Chunk revision whose light was last proven equal to `sent`. Core bumps
    /// the revision on every light change, so the same revision needs no diff.
    verified: Option<u64>,
}

impl LightBaseline {
    /// `revision` is the snapshot chunk's content revision for `chunk`.
    pub(crate) fn record(&mut self, pos: (i32, i32), chunk: &Chunk, revision: u64) {
        let state = self.sent.entry(pos).or_default();
        state.sent.clone_from(&chunk.section_lights);
        state.observed.clone_from(&chunk.section_lights);
        state.verified = Some(revision);
    }

    /// Compare against the last observed revision, not the last delivery:
    /// a credit-starved torch placement/removal may return to the sent arrays.
    pub(crate) fn observe(&mut self, pos: (i32, i32), chunk: &Chunk) -> bool {
        let Some(state) = self.sent.get_mut(&pos) else {
            return false;
        };
        let changed = state.observed != chunk.section_lights;
        if changed {
            state.observed.clone_from(&chunk.section_lights);
        }
        changed
    }

    pub(crate) fn forget(&mut self, pos: (i32, i32)) {
        self.sent.remove(&pos);
    }

    pub(crate) fn retain_held(&mut self, held: &FxHashMap<(i32, i32), u64>) {
        self.sent.retain(|pos, _| held.contains_key(pos));
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.sent.len()
    }

    /// True when no light debt remains for `pos` at `revision`: its light was
    /// verified or delivered, or the baseline tracks nothing for it.
    pub(crate) fn update(
        &mut self,
        pos: (i32, i32),
        chunk: &Chunk,
        revision: u64,
        connection: ConnectionId,
        out: &mut Vec<PlannedPacket>,
        credit: &mut WorldCredit,
    ) -> bool {
        let Some(state) = self.sent.get_mut(&pos) else {
            return true;
        };
        if state.verified == Some(revision) {
            return true;
        }
        if credit.spent() {
            return false;
        }
        if state.sent == chunk.section_lights {
            state.verified = Some(revision);
            return true;
        }
        if try_push(out, credit, |out| {
            push_best_effort(
                out,
                connection,
                &LightUpdate {
                    chunk_x: pos.0,
                    chunk_z: pos.1,
                    light: changed_light(&state.sent, chunk),
                },
            );
        }) {
            self.record(pos, chunk, revision);
            return true;
        }
        false
    }
}

/// Normal fades send changed levels first. Crossing 20% rain sends the
/// vanilla state event and full level snapshot afterwards (including duplicates).
#[derive(Debug, Default)]
pub(crate) struct WeatherBaseline {
    sent: Option<(bool, f32, f32)>,
    force_state_sync: bool,
}

impl WeatherBaseline {
    pub(crate) fn reset(&mut self) {
        self.sent = None;
        self.force_state_sync = true;
    }

    pub(crate) fn snapshot(
        &mut self,
        connection: ConnectionId,
        raining: bool,
        rain: f32,
        thunder: f32,
        out: &mut Vec<PlannedPacket>,
    ) {
        // Login's dry defaults already describe a newly connected dry viewer.
        if self.sent.is_none()
            && !self.force_state_sync
            && !raining
            && rain == 0.0
            && thunder == 0.0
        {
            self.sent = Some((false, 0.0, 0.0));
            return;
        }
        self.update(connection, raining, rain, thunder, out);
    }

    pub(crate) fn update(
        &mut self,
        connection: ConnectionId,
        raining: bool,
        rain: f32,
        thunder: f32,
        out: &mut Vec<PlannedPacket>,
    ) {
        let Some(previous) = self.sent else {
            self.state_sync(connection, raining, rain, thunder, out);
            self.force_state_sync = false;
            self.sent = Some((raining, rain, thunder));
            return;
        };
        for (event, value, previous) in [
            (GameEvent::EVENT_RAIN_LEVEL_CHANGE, rain, previous.1),
            (GameEvent::EVENT_THUNDER_LEVEL_CHANGE, thunder, previous.2),
        ] {
            if previous.to_bits() != value.to_bits() {
                push_reliable(out, connection, &GameEvent { event, value });
            }
        }
        if (raining && previous.1 < 0.2 && rain >= 0.2)
            || (!raining && previous.1 >= 0.2 && rain < 0.2)
        {
            self.state_sync(connection, raining, rain, thunder, out);
        }
        self.sent = Some((raining, rain, thunder));
    }

    fn state_sync(
        &self,
        connection: ConnectionId,
        raining: bool,
        rain: f32,
        thunder: f32,
        out: &mut Vec<PlannedPacket>,
    ) {
        for (event, value) in [
            (
                if raining {
                    GameEvent::EVENT_START_RAINING
                } else {
                    GameEvent::EVENT_STOP_RAINING
                },
                0.0,
            ),
            (GameEvent::EVENT_RAIN_LEVEL_CHANGE, rain),
            (GameEvent::EVENT_THUNDER_LEVEL_CHANGE, thunder),
        ] {
            push_reliable(out, connection, &GameEvent { event, value });
        }
    }
}

#[cfg(test)]
#[path = "light_tests.rs"]
mod light_tests;
