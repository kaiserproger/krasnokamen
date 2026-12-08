//! Entity-phase worker snapshots, writes, scratch buffers and rest memo.

use super::{AdmissionPart, EntityId, EntitySlot, HashMap, RawIntent};

/// Rare motion target of one row: a plugin route (villager) or a piglin's gold.
/// A plugin target needs a villager and a gold target needs a piglin, so the two
/// never co-occur; one 32-byte field replaces the two `Option<[f64; 3]>` (64 B).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(super) enum RareMotion {
    #[default]
    None,
    Plugin([f64; 3]),
    Gold([f64; 3]),
}

/// Hot worker snapshot; rare state is read by slot while the store is immutable.
#[derive(Debug, Clone, Copy)]
pub(in crate::tick) struct ReadRow {
    pub(in crate::tick) slot: EntitySlot,
    pub(in crate::tick) id: EntityId,
    pub(super) battle: bool,
    /// Current column's ID-staggered activation decision.
    pub(super) think: bool,
    pub(in crate::tick) pos: [f64; 3],
    pub(super) panic_multiplier: f64,
    /// Velocity written last tick: the standing decision between AI thinks.
    pub(super) vel: [f64; 3],
    pub(super) rotation: [f32; 3],
    pub(in crate::tick) movement: mc_blueprint::MovementClass,
    pub(super) air_supply: i32,
    pub(super) horizontal_impulse: [f64; 2],
    pub(in crate::tick) alive: bool,
    pub(super) ground: bool,
    pub(super) half_width: f64,
    pub(super) height: f64,
    pub(super) sight_range: f32,
    pub(super) attack_reach: f32,
    pub(super) attack_damage: f32,
    pub(super) melee_bonus: f32,
    pub(super) attack_cooldown: u32,
    pub(super) love: u32,
    pub(super) is_enderman: bool,
    pub(super) is_iron_golem: bool,
    pub(super) hunts_villagers: bool,
    pub(super) hunts_living: bool,
    pub(super) is_slime_size_one: bool,
    /// Blueprint locomotion capabilities read by the motion step.
    pub(super) climbs_walls: bool,
    pub(super) spider: bool,
    pub(super) spider_leaping: bool,
    pub(super) floats_in_fluid: bool,
    pub(super) head_follows_body: bool,
    pub(in crate::tick) hops: bool,
    pub(super) hop_aggressive: bool,
    pub(super) avoids_armadillos: bool,
    pub(super) aquatic_control: mc_blueprint::species::AquaticControl,
    /// Resolved from the blueprint's goal set (data, not type names).
    pub(super) chaser: bool,
    /// Breed goal, eligibility, adulthood, cooldown and love checked once.
    pub(super) breed_ready: bool,
    pub(super) temptable: bool,
    /// Blueprint key used for pair compatibility and following.
    pub(in crate::tick) type_id: u32,
    /// Mature item snapshot (item kind, alive, zero pickup delay).
    pub(super) pickup_ready: bool,
    pub(super) item_entity: bool,
    pub(super) player: bool,
    pub(in crate::tick) speed: f32,
    pub(super) enderman_target: Option<EntityId>,
    pub(super) levitation: f32,
    pub(super) slow_falling: bool,
    pub(super) no_gravity: bool,
    pub(super) special: Option<crate::hostile::Special>,
    /// Target acquisition uses local light, except recent retaliation.
    pub(super) dark_aggro: bool,
    /// A lit fuse holds the mob still.
    pub(super) standing: bool,
    pub(super) rare_motion: RareMotion,
    pub(super) leash_follow: bool,
    pub(super) has_retained_target: bool,
    pub(super) retain_target: bool,
}

/// Owned movement write from one worker.
pub(in crate::tick) struct MoveWrite {
    pub(super) slot: EntitySlot,
    pub(super) pos: [f64; 3],
    pub(super) vel: [f64; 3],
    pub(super) rotation: [f32; 3],
    pub(super) air_supply: i32,
    pub(super) ground: bool,
    pub(super) wall_climbing: bool,
    pub(super) horizontal_impulse: [f64; 2],
    /// `Some` starts or ends the transient launch; other motion leaves it alone.
    pub(super) spider_leap: Option<bool>,
    /// Only a newly acquired target needs serial memory writeback.
    pub(super) chase_target: mc_target_grid::Nearest,
}

#[derive(Default)]
pub(in crate::tick) struct EntityPhaseScratch {
    pub(super) rows: Vec<ReadRow>,
    pub(in crate::tick) writes: Vec<Option<(MoveWrite, Vec<RawIntent>)>>,
    pub(super) specials: Vec<(EntityId, crate::hostile::Special)>,
    pub(super) players: Vec<(EntityId, [f64; 3])>,
    pub(super) activation: HashMap<(i32, i32), u64>,
    pub(super) periods: Vec<u8>,
    pub(super) resting: Vec<EntitySlot>,
    /// Per-chunk admission buffers of the parallel prepare pass, kept between
    /// ticks so a repeated tick allocates none of them.
    pub(super) parts: Vec<AdmissionPart>,
    pub(in crate::tick) coreperf: Option<std::sync::Arc<crate::boundary::CorePerfTick>>,
    pub(super) rest_proofs: RestProofs,
    /// Zombie-arms decisions of the serial writeback (capacity reused tick to tick).
    pub(super) arms: Vec<Option<(EntityId, i8)>>,
}

/// Memo of the idle-rest physics proof ([`idle_wander_motion_unchanged`]).
///
/// Bottleneck: every decision tick of every resting, wander-quiet mob re-ran
/// the full motion step to prove it is a bit-exact no-op, although neither the
/// mob nor the blocks around it had changed since the last proof (about 6.9 %
/// of the native-100 cycles; admission 2.8 ms per tick). Boundary: one stamp
/// per dense slot, written and read only by the worker that admits that slot,
/// valid for no longer than the blocks of its footprint chunks stay unchanged.
/// Correctness fence: the step is a pure function of the key inputs (body,
/// pose, velocity, impulse, air, gravity and effect inputs: see
/// [`rest_proof_key`]) and the blocks of the footprint chunks, which is the
/// premise `unchanged_entity_footprint` already uses on non-decision ticks. A
/// stamp is honoured only for an equal 64-bit key and while no footprint chunk
/// is newer than the proof's revision or has a pending write; stamps are
/// written only for footprints with no pending write; swimmers never use it
/// (their step reads the tick). The entity id is part of the key, so a reused
/// slot never inherits a stamp. Removal path: delete the memo, keeping the
/// proof call (identical result).
///
/// [`idle_wander_motion_unchanged`]: super::rest::idle_wander_motion_unchanged
/// [`rest_proof_key`]: super::rest::rest_proof_key
#[derive(Default)]
pub(in crate::tick) struct RestProofs {
    /// Per slot: key, revision the proof was made at.
    stamps: Vec<[std::sync::atomic::AtomicU64; 2]>,
    /// World revision at the start of this phase: the revision a new proof is
    /// made at.
    revision: u64,
}

impl RestProofs {
    /// Start a phase over `len` slots at world revision `revision`.
    pub(super) fn begin(&mut self, len: usize, revision: u64) {
        if self.stamps.len() < len {
            self.stamps.resize_with(len, Default::default);
        }
        self.revision = revision;
    }

    pub(super) fn get(&self, slot: EntitySlot) -> Option<(u64, u64)> {
        use std::sync::atomic::Ordering::Relaxed;
        let [key, revision] = self.stamps.get(slot.0 as usize)?;
        Some((key.load(Relaxed), revision.load(Relaxed)))
    }

    pub(super) fn set(&self, slot: EntitySlot, key: u64) {
        use std::sync::atomic::Ordering::Relaxed;
        if let Some([stored, revision]) = self.stamps.get(slot.0 as usize) {
            stored.store(key, Relaxed);
            revision.store(self.revision, Relaxed);
        }
    }
}
