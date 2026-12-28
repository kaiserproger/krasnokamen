//! Entity-phase worker snapshots, writes, scratch buffers and rest memo.

use super::{AdmissionPart, EntityId, EntitySlot, HashMap, RawIntent, land_route};

/// Mutually exclusive rare MOVE goals; keep one payload in the worker row.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(super) enum RareMotion {
    #[default]
    None,
    Plugin([f64; 3]),
    Gold([f64; 3]),
    AvoidEntity([f64; 3], bool),
    Ghast(crate::special_mobs::ghast::Drive),
    CompanionWalk([f64; 3]),
    CompanionJump([f64; 3]),
    CompanionSnap([f64; 3]),
    CompanionHold,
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
    pub(super) melee_interval: u8,
    pub(super) ai_flags: u8,
    pub(super) attack_cooldown: u32,
    pub(super) love: u32,
    pub(super) is_enderman: bool,
    pub(super) is_iron_golem: bool,
    pub(super) hunts_villagers: bool,
    pub(super) hunts_living: bool,
    /// Blueprint locomotion capabilities read by the motion step.
    pub(super) climbs_walls: bool,
    pub(super) floats_in_fluid: bool,
    pub(in crate::tick) relative_walk: bool,
    pub(super) head_follows_body: bool,
    pub(in crate::tick) hops: bool,
    pub(super) aquatic_control: mc_blueprint::species::AquaticControl,
    /// Resolved from the blueprint's goal set (data, not type names).
    pub(super) chaser: bool,
    /// Breed goal, eligibility, adulthood, cooldown and love checked once.
    pub(super) breed_ready: bool,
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
    /// SwellGoal holds the mob still only while the fuse is growing.
    pub(super) standing: bool,
    pub(super) rare_motion: RareMotion,
    pub(super) leash_follow: bool,
    pub(super) has_retained_target: bool,
    pub(super) retain_target: bool,
}

impl ReadRow {
    pub(super) const ROLL_MELEE_DAMAGE: u8 = 1 << 0;
    pub(super) const SLIME_SIZE_ONE: u8 = 1 << 1;
    pub(super) const SPIDER: u8 = 1 << 2;
    pub(super) const MELEE_CONTACT: u8 = 1 << 3;
    pub(super) const SPIDER_LEAPING: u8 = 1 << 4;
    pub(super) const HOP_AGGRESSIVE: u8 = 1 << 5;
    pub(super) const AVOIDS_ARMADILLOS: u8 = 1 << 6;
    pub(super) const DARK_AGGRO: u8 = 1 << 7;

    pub(in crate::tick) fn aabb(&self) -> mc_physics::Aabb {
        mc_physics::Aabb {
            half_width: self.half_width,
            height: self.height,
        }
    }

    #[inline]
    pub(super) fn has_ai_flag(&self, flag: u8) -> bool {
        self.ai_flags & flag != 0
    }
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
    pub(super) snapped: bool,
    pub(super) horizontal_impulse: [f64; 2],
    /// `Some` starts or ends the transient launch; other motion leaves it alone.
    pub(super) spider_leap: Option<bool>,
    pub(super) land_step: Option<land_route::Step>,
    /// Only a newly acquired target needs serial memory writeback.
    pub(super) chase_target: mc_target_grid::Nearest,
}

impl MoveWrite {
    pub(super) fn motion(&self, attack_cooldown: Option<u32>) -> crate::entities::MotionResult {
        crate::entities::MotionResult {
            pos: self.pos,
            vel: self.vel,
            yaw: self.rotation[0],
            pitch: self.rotation[1],
            head_yaw: self.rotation[2],
            ground: self.ground,
            horizontal_impulse: self.horizontal_impulse,
            air_supply: self.air_supply,
            attack_cooldown,
        }
    }
    /// Commit the worker's transient MOVE decisions after its motion, in row order.
    pub(super) fn commit_goal_state(
        &self,
        state: &mut crate::tick::TickState,
        start: &ReadRow,
        land_goals: &mut land_route::Goals,
    ) {
        if let Some(step) = &self.land_step {
            land_goals.commit(state, start, self.pos, step);
        }
        if let Some(leaping) = self.spider_leap {
            if leaping {
                state.hostile.spider_leaps.insert(start.id);
            } else {
                state.hostile.spider_leaps.remove(&start.id);
            }
        }
        if self.snapped {
            crate::mob_fall::reset(state, self.slot);
            state.companion_travel.snapped.push(start.id);
        }
    }
}

#[derive(Default)]
pub(in crate::tick) struct EntityPhaseScratch {
    pub(super) rows: Vec<ReadRow>,
    pub(in crate::tick) writes: Vec<Option<(MoveWrite, Vec<RawIntent>)>>,
    pub(super) specials: Vec<(EntityId, crate::hostile::Special)>,
    pub(super) players: Vec<(EntityId, [f64; 3])>,
    pub(super) activation: HashMap<(i32, i32), u64>,
    pub(super) activation_grid: Vec<u8>,
    pub(super) periods: Vec<u8>,
    pub(super) resting: Vec<EntitySlot>,
    pub(super) pushes: super::mob_push::Pushes,
    /// Per-chunk admission buffers of the parallel prepare pass, kept between
    /// ticks so a repeated tick allocates none of them.
    pub(super) parts: Vec<AdmissionPart>,
    /// Palette memo for the serial fluid admission gate, reused tick to tick.
    pub(super) fluid: crate::world::SectionMatchCache,
    pub(in crate::tick) coreperf: Option<std::sync::Arc<crate::boundary::CorePerfTick>>,
    pub(super) rest_proofs: RestProofs,
    pub(super) land_goals: land_route::Goals,
    pub(super) ranges: Vec<super::writeback::RangeEffects>,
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
