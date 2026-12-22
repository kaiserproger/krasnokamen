//! The derived hot column of one slot: the cold-row scalars a clean row's
//! `ReadRow` needs, refreshed only for dirty slots in
//! [`crate::entities::EntityStore::prepare_motion_hints`]. The cold row stays
//! the authority; `needs_cold` routes every row whose read touches retained
//! state outside this list to the live cold row.
use super::{
    Body, ColdRow, EntityKind, EntitySlot, EntityStore, MOTION_EFFECTS, MotionHint, motion_gate,
};

/// Bits of [`HotRow`].
const HOT_NO_AI: u16 = 1 << 0;
const HOT_NO_GRAVITY: u16 = 1 << 1;
const HOT_PERSISTENT: u16 = 1 << 2;
const HOT_VILLAGER: u16 = 1 << 3;
const HOT_SITTING: u16 = 1 << 4;
const HOT_TAMED: u16 = 1 << 5;
const HOT_LEASH: u16 = 1 << 6;
const HOT_RIDERS: u16 = 1 << 7;
const HOT_SPECIAL: u16 = 1 << 8;
const HOT_NEEDS_COLD: u16 = 1 << 9;
const HOT_CONVERTING: u16 = 1 << 10;
const HOT_WANDERING: u16 = 1 << 11;

/// Derived cold-row scalars of one slot, refreshed only for dirty slots in
/// [`EntityStore::prepare_motion_hints`]. The cold row stays the authority: the
/// column is never serialized, and `needs_cold` routes every row whose
/// `ReadRow` reads retained state outside this list to the live cold row —
/// `age`, `harvest_ticks`, `no_action_time`, `uuid`, villager internals,
/// `active_effects`, `appearance` and live seat occupancy are never here.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct HotRow {
    speed: f32,
    sight_range: f32,
    attack_reach: f32,
    attack_damage: f32,
    love: u32,
    breed_cooldown: u32,
    child_ticks: u32,
    slime_size: Option<u8>,
    bits: u16,
}

impl Body {
    #[must_use]
    pub fn hurt_at(&self) -> Option<u64> {
        self.hurt_at.checked_sub(1)
    }

    pub fn set_hurt_at(&mut self, tick: Option<u64>) {
        self.hurt_at = tick.map_or(0, |tick| {
            tick.checked_add(1)
                .expect("entity hurt tick must be below u64::MAX")
        });
    }
}

impl HotRow {
    /// Projection of one cold row. `flags` is the motion column refreshed in the
    /// same pass, so `MOTION_EFFECTS` routes an effect row to the cold row.
    pub(crate) fn of(row: &ColdRow, body: &Body, flags: u16) -> Self {
        let piglin = matches!(
            body.kind,
            EntityKind::Mob { type_id } if crate::piglin::is_piglin_type(type_id)
        );
        Self::of_with_piglin(row, flags, piglin)
    }

    pub(crate) fn of_with_piglin(row: &ColdRow, flags: u16, piglin: bool) -> Self {
        let special = row.special_mob.is_some();
        let riders = !row.entity_life.mount.riders.is_empty();
        let tamed = row.entity_life.tamed;
        let villager = row.villager.as_deref();
        let mut bits = 0;
        if row.controls.no_ai {
            bits |= HOT_NO_AI;
        }
        if row.controls.no_gravity {
            bits |= HOT_NO_GRAVITY;
        }
        if row.persistent {
            bits |= HOT_PERSISTENT;
        }
        if villager.is_some() {
            bits |= HOT_VILLAGER;
        }
        if row.entity_life.sitting {
            bits |= HOT_SITTING;
        }
        if tamed {
            bits |= HOT_TAMED;
        }
        if row.entity_life.leash.is_some() {
            bits |= HOT_LEASH;
        }
        if riders {
            bits |= HOT_RIDERS;
        }
        if special {
            bits |= HOT_SPECIAL;
        }
        if let Some(villager) = villager {
            if villager.conversion_time.is_some() {
                bits |= HOT_CONVERTING;
            }
            if villager.wandering {
                bits |= HOT_WANDERING;
            }
        }
        if special || riders || tamed || flags & MOTION_EFFECTS != 0 || piglin {
            bits |= HOT_NEEDS_COLD;
        }
        Self {
            speed: row.speed,
            sight_range: row.sight_range,
            attack_reach: row.attack_reach,
            attack_damage: row.attack_damage,
            love: row.love,
            breed_cooldown: row.breed_cooldown,
            child_ticks: row.entity_life.child_ticks,
            slime_size: row.loot.slime_size,
            bits,
        }
    }

    pub(crate) fn speed(&self) -> f32 {
        self.speed
    }
    pub(crate) fn sight_range(&self) -> f32 {
        self.sight_range
    }
    pub(crate) fn attack_reach(&self) -> f32 {
        self.attack_reach
    }
    pub(crate) fn attack_damage(&self) -> f32 {
        self.attack_damage
    }
    pub(crate) fn love(&self) -> u32 {
        self.love
    }
    pub(crate) fn breed_cooldown(&self) -> u32 {
        self.breed_cooldown
    }
    pub(crate) fn child_ticks(&self) -> u32 {
        self.child_ticks
    }
    pub(crate) fn slime_size(&self) -> Option<u8> {
        self.slime_size
    }
    pub(crate) fn no_ai(&self) -> bool {
        self.bits & HOT_NO_AI != 0
    }
    pub(crate) fn no_gravity(&self) -> bool {
        self.bits & HOT_NO_GRAVITY != 0
    }
    pub(crate) fn persistent(&self) -> bool {
        self.bits & HOT_PERSISTENT != 0
    }
    pub(crate) fn has_villager(&self) -> bool {
        self.bits & HOT_VILLAGER != 0
    }
    pub(crate) fn converting(&self) -> bool {
        self.bits & HOT_CONVERTING != 0
    }
    pub(crate) fn wandering(&self) -> bool {
        self.bits & HOT_WANDERING != 0
    }
    pub(crate) fn sitting(&self) -> bool {
        self.bits & HOT_SITTING != 0
    }
    pub(crate) fn has_leash(&self) -> bool {
        self.bits & HOT_LEASH != 0
    }
    /// The row's `ReadRow` reads retained state the column leaves out; its read
    /// takes the live cold row.
    pub(crate) fn needs_cold(&self) -> bool {
        self.bits & HOT_NEEDS_COLD != 0
    }
}

impl EntityStore {
    /// Whether the slot was mutated after `prepare_motion_hints` refreshed the
    /// derived columns; such a row's `flags`/`hints`/`hot` are stale on purpose
    /// and its read goes to the live cold row.
    pub(crate) fn motion_dirty(&self, slot: EntitySlot) -> bool {
        self.dirty_flag[slot.0 as usize]
    }

    /// Villager presence from the derived column while the slot is clean.
    /// `None` means the slot was mutated after the last hint refresh and the
    /// caller must read the live cold row instead.
    #[inline]
    pub(crate) fn clean_has_villager(&self, slot: EntitySlot) -> Option<bool> {
        let index = slot.0 as usize;
        (!self.dirty_flag[index]).then(|| self.hot[index].has_villager())
    }

    /// Clean villager target eligibility without a cold-row read.
    pub(crate) fn clean_villager_target(&self, slot: EntitySlot) -> Option<bool> {
        let index = slot.0 as usize;
        (!self.dirty_flag[index])
            .then(|| self.hot[index].has_villager() && !self.hot[index].converting())
    }

    /// Whether a clean villager is wandering; `None` requires the live row.
    #[inline]
    pub(crate) fn clean_wandering_villager(&self, slot: EntitySlot) -> Option<bool> {
        let index = slot.0 as usize;
        (!self.dirty_flag[index]).then(|| self.hot[index].wandering())
    }

    /// Whether a clean villager row is converting; `None` requires the live row.
    #[inline]
    pub(crate) fn clean_villager_converting(&self, slot: EntitySlot) -> Option<bool> {
        let index = slot.0 as usize;
        (!self.dirty_flag[index])
            .then(|| self.hot[index].has_villager() && self.hot[index].converting())
    }

    /// Derived cold scalars of one slot. A clean slot's column must equal its
    /// cold projection: only `prepare_motion_hints` writes it, and every writer
    /// that can change a projected field marks the slot dirty.
    pub(crate) fn hot_row(&self, slot: EntitySlot) -> &HotRow {
        let index = slot.0 as usize;
        debug_assert!(
            self.dirty_flag[index]
                || self.hot[index]
                    == HotRow::of(&self.cold[index], &self.bodies[index], self.flags[index]),
            "a clean slot's hot row diverges from its cold projection"
        );
        &self.hot[index]
    }

    /// Refresh motion flags for dirty slots only. Resolves each queued
    /// stable id to its current slot through `id_index` (removed ids are
    /// ignored) and retains the queue capacity across ticks. The same pass
    /// rewrites the derived `hot` column for those slots.
    pub(crate) fn prepare_motion_hints(&mut self, registry: &crate::registry::CoreRegistry) {
        if self.dirty_ids.is_empty() {
            return;
        }
        static CHICKEN: std::sync::LazyLock<mc_data::Identifier> = std::sync::LazyLock::new(|| {
            mc_data::Identifier::parse("minecraft:chicken").expect("static identifier parses")
        });
        static TADPOLE: std::sync::LazyLock<mc_data::Identifier> = std::sync::LazyLock::new(|| {
            mc_data::Identifier::parse("minecraft:tadpole").expect("static identifier parses")
        });
        let chicken = registry.entity_types.id_of(&CHICKEN);
        let tadpole = registry.entity_types.id_of(&TADPOLE);
        let piglin_type = crate::piglin::type_id();
        let dirty = std::mem::take(&mut self.dirty_ids);
        // Most dirty ids arrive in ascending slot order from serial
        // writeback. Probe the next slot before hashing the stable id.
        let mut next_index = 0usize;
        for id in &dirty {
            let index = if self
                .bodies
                .get(next_index)
                .is_some_and(|body| body.id == *id)
            {
                next_index
            } else {
                let Some(slot) = self.id_index.get(id).copied() else {
                    continue;
                };
                let index = slot.0 as usize;
                if self.bodies.get(index).is_none_or(|body| body.id != *id) {
                    continue;
                }
                index
            };
            next_index = index + 1;
            let body = &self.bodies[index];
            self.dirty_flag[index] = false;
            let row = &self.cold[index];
            let type_id = match body.kind {
                EntityKind::Mob { type_id } => Some(type_id),
                _ => None,
            };
            let (blueprint, special, melee_chase) = match type_id {
                Some(type_id) if body.alive && !row.controls.no_ai => {
                    match registry.blueprint_motion(type_id) {
                        Some((blueprint, special, melee_chase)) => {
                            (Some(blueprint), special, melee_chase)
                        }
                        None => (None, None, false),
                    }
                }
                _ => (None, None, false),
            };
            let flags = motion_gate::motion_flags_for(
                self,
                body,
                row,
                self.impulse[index],
                blueprint,
                special,
                chicken,
                tadpole,
                melee_chase,
            );
            let piglin = type_id.is_some_and(|type_id| Some(type_id) == piglin_type);
            let hot = HotRow::of_with_piglin(row, flags, piglin);
            let swell_metadata_neutral = !matches!(special, Some(crate::hostile::Special::Swell))
                || crate::hostile::swell_metadata_neutral(row);
            self.flags[index] = flags;
            self.hints[index] = MotionHint {
                special,
                swell_metadata_neutral,
            };
            self.hot[index] = hot;
        }
        let mut dirty = dirty;
        dirty.clear();
        self.dirty_ids = dirty;
    }
}

/// Test-only: cold rows read through [`EntityStore::row`]. The derived column
/// answers a clean plain row, so a prepare reads none of them.
#[cfg(test)]
pub(crate) static COLD_ROW_READS: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);

/// Test-only: cold reads since the last call.
#[cfg(test)]
pub(crate) fn take_cold_row_reads() -> usize {
    COLD_ROW_READS.swap(0, std::sync::atomic::Ordering::Relaxed)
}
