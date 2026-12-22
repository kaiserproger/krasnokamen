//! Row preparation and admission: the per-chunk serial and parallel passes
//! that turn admitted slots into `ReadRow`s. Byte-exact move out of
//! `entity_phase.rs`; admission order and the parallel/serial equivalence are
//! unchanged.

use super::*;

/// Live, non-converting resident bodies (villager, wandering trader) in slot
/// order. The resident index replaces a dense scan; slot order is the
/// `TargetGrid` tie-break, so it must match the dense order exactly.
pub(in crate::tick) fn resident_villager_targets(
    entities: &EntityStore,
) -> Vec<(EntityId, [f64; 3])> {
    let resident_entries: usize = entities
        .villager_chunks()
        .values()
        .map(|ids| ids.len())
        .sum();
    let mut slots = Vec::with_capacity(resident_entries);
    entities.resident_slots_sorted(&mut slots);
    let mut targets = Vec::with_capacity(slots.len());
    for slot in slots {
        let body = entities.body(slot);
        if !body.alive {
            continue;
        }
        let Some(villager) = entities.row(slot).villager.as_ref() else {
            continue;
        };
        if villager.conversion_time.is_some() {
            continue;
        }
        targets.push((body.id, entities.pos(slot)));
    }
    targets
}

/// Prepare every admitted slot (`periods[slot] != 0`) into `out`, in slot
/// order. The parallel path admits disjoint ascending slot ranges over an
/// immutable view (specials, resting and the slots needing rows concatenate in
/// chunk order, which reproduces the serial order), then builds every row
/// straight into `out.rows` with an indexed parallel collect: no per-chunk row
/// vectors and no row copy. Rows needing the `TickState`-only helpers are then
/// rebuilt serially before the combined projection reduction.
pub(in crate::tick) fn prepare_rows(
    state: &TickState,
    periods: &[u8],
    env: &PrepEnv,
    parallel: bool,
    out: &mut PrepChunk,
) {
    // `out` arrives empty (entity-phase scratch is empty between ticks; only
    // its capacity is reused): the parallel collect replaces `out.rows`.
    debug_assert!(out.rows.is_empty() && out.rare.is_empty());
    let mut laps = Laps::new(
        std::env::var_os("MC_CORE_PHASE_LOG").is_some(),
        std::time::Instant::now(),
    );
    let mut view = PrepView::of(state);
    view.rest_proofs = env.rest_proofs;
    view.passive = env.passive;
    laps.lap("view");
    // While any overlay write is staged, exact fluid probes read the overlay
    // and every palette gate fails open. Skip the per-part cache reset there
    // rather than scanning the overlay once per admission part; an empty
    // overlay makes reset an O(1) clear.
    let overlay_empty = view.world.overlay_is_empty();
    if parallel {
        use rayon::prelude::*;
        let PrepChunk {
            specials,
            resting,
            parts,
            ..
        } = out;
        // The per-chunk admission vectors live in the phase scratch and are
        // reused tick to tick: one buffer set per chunk instead of three fresh
        // `Vec`s per chunk on every tick (about 2 k allocations per tick at
        // 1M slots). The concat order is still chunk order, i.e. slot order.
        // `resize_with` keeps the pooled `AdmissionPart`s (and their inner
        // capacity) across ticks; each is cleared for this tick.
        parts.resize_with(periods.len().div_ceil(PREP_CHUNK), AdmissionPart::default);
        for part in parts.iter_mut() {
            part.kept.clear();
            part.specials.clear();
            part.resting.clear();
            if overlay_empty {
                part.fluid.reset(view.world);
            }
        }
        periods
            .par_chunks(PREP_CHUNK)
            .zip(parts.par_iter_mut())
            .enumerate()
            .for_each(|(chunk, (periods, part))| {
                let base = chunk * PREP_CHUNK;
                for (offset, &period) in periods.iter().enumerate() {
                    if period != 0
                        && let Some(kept) = admit_slot(
                            &view,
                            base + offset,
                            period,
                            env,
                            &mut part.fluid,
                            &mut part.specials,
                            &mut part.resting,
                        )
                    {
                        part.kept.push(kept);
                    }
                }
            });
        laps.lap("admit_parallel");
        let mut kept = Vec::with_capacity(parts.iter().map(|part| part.kept.len()).sum());
        for part in parts.iter_mut() {
            kept.append(&mut part.kept);
            specials.append(&mut part.specials);
            resting.append(&mut part.resting);
        }
        laps.lap("admit_concat");
        let mut is_rare = Vec::new();
        kept.par_iter()
            .map(|&(slot, flags)| {
                read_row(
                    &view,
                    slot,
                    flags,
                    periods[slot.0 as usize],
                    &RarePrep::default(),
                )
            })
            .unzip_into_vecs(&mut out.rows, &mut is_rare);
        out.rare.extend(
            is_rare
                .iter()
                .enumerate()
                .filter_map(|(index, &rare): (usize, &bool)| rare.then_some(index)),
        );
        laps.lap("read_rows");
    } else {
        if overlay_empty {
            out.fluid.reset(view.world);
        }
        for (index, &period) in periods.iter().enumerate() {
            if period != 0 {
                prepare_slot(&view, index, period, env, out);
            }
        }
        laps.lap("serial_prepare");
    }
    for index in std::mem::take(&mut out.rare) {
        let slot = out.rows[index].slot;
        let flags = view.entities.motion_flags(slot);
        let period = periods[slot.0 as usize];
        out.rows[index] = read_row(&view, slot, flags, period, &RarePrep::of(state, slot)).0;
    }
    laps.lap("rare_fixup");
    // Rare helpers can change `chaser` (notably enderman anger), so project
    // only final rows. Chunk collection and concatenation retain row order.
    out.summary = if parallel {
        use rayon::prelude::*;
        let parts: Vec<_> = out
            .rows
            .par_chunks(PREP_CHUNK)
            .enumerate()
            .map(|(chunk, rows)| PrepSummary::of(rows, chunk * PREP_CHUNK))
            .collect();
        let mut summary = PrepSummary::default();
        for part in parts {
            summary.has_dolphin |= part.has_dolphin;
            for (total, count) in summary.consumers.iter_mut().zip(part.consumers) {
                *total += count;
            }
            for (cell, indices) in part.cow_cells {
                summary.cow_cells.entry(cell).or_default().extend(indices);
            }
        }
        summary
    } else {
        PrepSummary::of(&out.rows, 0)
    };
    laps.lap("summary");
    laps.print("prepare rows");
}

/// Slot ranges larger than this admission count prepare rows in parallel.
pub(in crate::tick) const PARALLEL_PREP_MIN: usize = 4096;
pub(in crate::tick) const PREP_CHUNK: usize = 2048;

/// Read-only components row preparation needs. `TickState` owns channel
/// endpoints and is not `Sync`, so workers borrow only these.
pub(in crate::tick) struct PrepView<'a> {
    players: &'a rustc_hash::FxHashMap<EntityId, crate::player::PlayerState>,
    pub(in crate::tick) entities: &'a EntityStore,
    pub(in crate::tick) bodies: &'a [Body],
    pub(in crate::tick) positions: &'a [[f64; 3]],
    pub(in crate::tick) velocities: &'a [[f64; 3]],
    pub(in crate::tick) rotations: &'a [[f32; 3]],
    pub(in crate::tick) ground: &'a [bool],
    pub(in crate::tick) impulses: &'a [[f64; 2]],
    pub(in crate::tick) registry: &'a crate::registry::CoreRegistry,
    pub(in crate::tick) world: &'a crate::world::ChunkWorld,
    pub(in crate::tick) hostile: &'a crate::hostile::HostileState,
    companions: &'a companion_travel::Travel,
    pub(in crate::tick) tick: u64,
    pub(in crate::tick) has_tempting_items: bool,
    pub(super) passive: Option<&'a passive_follow::Context<'a>>,
    pub(in crate::tick) rest_proofs: Option<&'a RestProofs>,
}

impl<'a> PrepView<'a> {
    pub(in crate::tick) fn of(state: &'a TickState) -> Self {
        Self {
            players: &state.players,
            entities: &state.entities,
            bodies: state.entities.bodies(),
            positions: state.entities.positions(),
            velocities: state.entities.velocities(),
            rotations: state.entities.rotations(),
            ground: state.entities.grounds(),
            impulses: state.entities.impulses(),
            registry: &state.registry,
            world: &state.world,
            hostile: &state.hostile,
            companions: &state.companion_travel,
            tick: state.tick,
            rest_proofs: None,
            passive: None,
            has_tempting_items: state.players.values().any(|player| {
                !player.spectator()
                    && [Hand::Main, Hand::Off].into_iter().any(|hand| {
                        let held = &player.inventory.slots[held_slot_index(player, hand)];
                        !held.is_empty()
                            && state.registry.blueprints.iter().any(|(_, blueprint)| {
                                blueprint.capabilities.temptable
                                    && blueprint.breed_food.contains(&held.item_id)
                            })
                    })
            }),
        }
    }

    pub(super) fn companion_drive(&self, body: &Body) -> Option<companion_travel::Drive> {
        if !self.companions.is_empty()
            && matches!(body.kind, EntityKind::Mob { type_id } if companion_travel::is_companion(type_id))
        {
            self.companions.drive(body.id)
        } else {
            None
        }
    }
}

/// Helper results that need the whole `TickState` (creaking observers,
/// enderman anger, plugin routes, piglin gold). Only rows passing the cheap
/// gates in `read_row` ever carry them; workers leave the default and the
/// serial fix-up pass rebuilds those rows.
#[derive(Default)]
pub(in crate::tick) struct RarePrep {
    pub(in crate::tick) observed: bool,
    pub(in crate::tick) enderman_target: Option<EntityId>,
    pub(in crate::tick) plugin_target: Option<[f64; 3]>,
    pub(in crate::tick) gold_target: Option<[f64; 3]>,
}

impl RarePrep {
    pub(in crate::tick) fn of(state: &TickState, slot: EntitySlot) -> Self {
        Self {
            observed: crate::creaking::observed(state, slot),
            enderman_target: crate::enderman::target(state, slot),
            plugin_target: crate::plugin_npcs::motion_target(state, slot),
            gold_target: crate::piglin::gold_target(state, slot).map(|(_, pos)| pos),
        }
    }
}

/// Prepared rows, serial special pass entries and resting slots of a slot
/// range, plus indexes (into `rows`) of rows that need the rare helpers.
#[derive(Default)]
pub(in crate::tick) struct PrepChunk {
    pub(in crate::tick) rows: Vec<ReadRow>,
    pub(in crate::tick) specials: Vec<(EntityId, crate::hostile::Special)>,
    pub(in crate::tick) resting: Vec<EntitySlot>,
    pub(in crate::tick) rare: Vec<usize>,
    pub(in crate::tick) summary: PrepSummary,
    /// One admission buffer set per [`PREP_CHUNK`] of the parallel pass,
    /// pooled in the phase scratch (kept after the concat).
    pub(in crate::tick) parts: Vec<AdmissionPart>,
    /// Palette memo for the fluid admission gate of this pass, reused across ticks.
    pub(in crate::tick) fluid: crate::world::SectionMatchCache,
}

/// Admission output of one [`PREP_CHUNK`] range, pooled across ticks.
#[cfg_attr(not(test), derive(Default))]
pub(in crate::tick) struct AdmissionPart {
    pub(in crate::tick) kept: Vec<(EntitySlot, u16)>,
    pub(in crate::tick) specials: Vec<(EntityId, crate::hostile::Special)>,
    pub(in crate::tick) resting: Vec<EntitySlot>,
    pub(in crate::tick) fluid: crate::world::SectionMatchCache,
}

#[cfg(test)]
static ADMISSION_PARTS_CONSTRUCTED: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);

/// Test-only: how many [`AdmissionPart`]s were constructed since the last call.
/// The pooled pass constructs none on a repeated prepare; the pre-fix pass
/// built a fresh set per chunk per tick.
#[cfg(test)]
pub(in crate::tick) fn take_admission_parts_constructed() -> usize {
    ADMISSION_PARTS_CONSTRUCTED.swap(0, std::sync::atomic::Ordering::Relaxed)
}

#[cfg(test)]
impl Default for AdmissionPart {
    fn default() -> Self {
        ADMISSION_PARTS_CONSTRUCTED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Self {
            kept: Vec::new(),
            specials: Vec::new(),
            resting: Vec::new(),
            fluid: crate::world::SectionMatchCache::default(),
        }
    }
}

#[derive(Default, Debug, PartialEq, Eq)]
pub(in crate::tick) struct PrepSummary {
    pub(in crate::tick) has_dolphin: bool,
    pub(in crate::tick) consumers: [usize; 5],
    pub(in crate::tick) cow_cells: HashMap<(i32, i32), Vec<usize>>,
}

impl PrepSummary {
    pub(in crate::tick) fn of(rows: &[ReadRow], base: usize) -> Self {
        let mut summary = Self::default();
        for (offset, row) in rows.iter().enumerate() {
            summary.has_dolphin |= row.movement == mc_blueprint::MovementClass::Swimmer
                && crate::dolphin::is_dolphin(row.type_id);
            if row.chaser && row.alive {
                if row.is_iron_golem {
                    summary.consumers[3] += 1;
                } else if crate::piglin::is_piglin_type(row.type_id) {
                    summary.consumers[1] += 1;
                } else {
                    summary.consumers[0] += 1;
                }
                if row.hunts_villagers {
                    summary.consumers[2] += 1;
                }
                if row.hunts_living {
                    summary.consumers[4] += 1;
                }
            }
            if row.breed_ready && row.alive {
                let cell = (
                    mc_physics::mth::floor_i32(row.pos[0]) / 4,
                    mc_physics::mth::floor_i32(row.pos[2]) / 4,
                );
                summary
                    .cow_cells
                    .entry(cell)
                    .or_default()
                    .push(base + offset);
            }
        }
        summary
    }
}

pub(in crate::tick) struct PrepEnv<'a> {
    /// Without a live grid the reference path defers glances to full steps.
    pub(super) passive: Option<&'a passive_follow::Context<'a>>,
    pub(in crate::tick) targets_empty: bool,
    pub(in crate::tick) villagers_empty: bool,
    pub(in crate::tick) unchanged_since: u64,
    /// The rest-proof memo, or `None` to run every proof (tests, reference).
    pub(in crate::tick) rest_proofs: Option<&'a RestProofs>,
}

/// Admit one slot: record its serial special entry and either rest it
/// (`None`) or return the slot and its motion flags for a worker row.
/// Reads the immutable store only; the caller owns ordering.
pub(in crate::tick) fn admit_slot(
    view: &PrepView,
    index: usize,
    period: u8,
    env: &PrepEnv,
    fluid: &mut crate::world::SectionMatchCache,
    specials: &mut Vec<(EntityId, crate::hostile::Special)>,
    resting: &mut Vec<EntitySlot>,
) -> Option<(EntitySlot, u16)> {
    let PrepEnv {
        targets_empty,
        villagers_empty,
        unchanged_since,
        ..
    } = *env;
    let slot = EntitySlot(index as u32);
    let flags = view.entities.motion_flags(slot);
    let mut special_idle = true;
    if flags & MOTION_SPECIAL != 0 {
        let hint = view.entities.motion_hint(slot);
        if let Some(special) = crate::battle::special(view.bodies[index].faction, hint.special) {
            let id = view.bodies[slot.0 as usize].id;
            special_idle = targets_empty
                && !view.hostile.targets.contains_key(&id)
                && view
                    .hostile
                    .idle_without_targets(id, special, hint.swell_metadata_neutral);
            if !special_idle {
                specials.push((id, special));
            }
        }
    }
    if early_entity_rest(
        view,
        slot,
        period,
        unchanged_since,
        // Avoidance wakes MOVE independently of a player or a weapon goal.
        special_idle && !view.hostile.escaping(view.bodies[index].id),
        targets_empty
            && (villagers_empty
                || !matches!(
                    view.bodies[index].kind,
                    EntityKind::Mob { type_id }
                        if view.registry.blueprint(type_id).is_some_and(|bp| bp.capabilities.hunts_villagers)
                )),
        fluid,
    ) {
        resting.push(slot);
        return None;
    }
    Some((slot, flags))
}

/// Serial admission: admit one slot and snapshot its worker row into `out`.
pub(in crate::tick) fn prepare_slot(
    view: &PrepView,
    index: usize,
    period: u8,
    env: &PrepEnv,
    out: &mut PrepChunk,
) {
    let PrepChunk {
        rows,
        specials,
        resting,
        rare,
        fluid,
        ..
    } = out;
    let Some((slot, flags)) = admit_slot(view, index, period, env, fluid, specials, resting) else {
        return;
    };
    let (row, needs_rare) = read_row(view, slot, flags, period, &RarePrep::default());
    if needs_rare {
        rare.push(rows.len());
    }
    rows.push(row);
}

/// The worker snapshot of one admitted slot, and whether the row needs the
/// `TickState`-only helpers in `RarePrep` (every helper below returns its
/// default when that is false).
pub(in crate::tick) fn read_row(
    view: &PrepView,
    slot: EntitySlot,
    flags: u16,
    period: u8,
    rare: &RarePrep,
) -> (ReadRow, bool) {
    let hot = view.entities.hot_row(slot);
    // The derived column answers only for a clean row that carries nothing the
    // column leaves out: a row mutated after `prepare_motion_hints` (the dirty
    // queue) and every `needs_cold` row read the live cold row, exactly as
    // before the column existed.
    let cold = if view.entities.motion_dirty(slot) || hot.needs_cold() {
        Some(view.entities.row(slot))
    } else {
        None
    };
    read_row_with(view, slot, flags, period, rare, hot, cold)
}

/// Cold-row inputs of one `ReadRow`. `cold` is the live row when it must be
/// read (dirty or `HotRow::needs_cold`); otherwise `hot` is the only source.
struct RowFields<'a> {
    hot: &'a crate::entities::HotRow,
    cold: Option<&'a crate::entities::ColdRow>,
}

impl RowFields<'_> {
    fn no_ai(&self) -> bool {
        self.cold
            .map_or_else(|| self.hot.no_ai(), |row| row.controls.no_ai)
    }
    fn no_gravity(&self) -> bool {
        self.cold
            .map_or_else(|| self.hot.no_gravity(), |row| row.controls.no_gravity)
    }
    fn slime_size(&self) -> Option<u8> {
        self.cold
            .map_or_else(|| self.hot.slime_size(), |row| row.loot.slime_size)
    }
    fn speed(&self) -> f32 {
        self.cold.map_or_else(|| self.hot.speed(), |row| row.speed)
    }
    fn sight_range(&self) -> f32 {
        self.cold
            .map_or_else(|| self.hot.sight_range(), |row| row.sight_range)
    }
    fn attack_reach(&self) -> f32 {
        self.cold
            .map_or_else(|| self.hot.attack_reach(), |row| row.attack_reach)
    }
    fn attack_damage(&self) -> f32 {
        self.cold
            .map_or_else(|| self.hot.attack_damage(), |row| row.attack_damage)
    }
    fn love(&self) -> u32 {
        self.cold.map_or_else(|| self.hot.love(), |row| row.love)
    }
    fn breed_cooldown(&self) -> u32 {
        self.cold
            .map_or_else(|| self.hot.breed_cooldown(), |row| row.breed_cooldown)
    }
    fn child_ticks(&self) -> u32 {
        self.cold
            .map_or_else(|| self.hot.child_ticks(), |row| row.entity_life.child_ticks)
    }
    fn persistent(&self) -> bool {
        self.cold
            .map_or_else(|| self.hot.persistent(), |row| row.persistent)
    }
    fn has_villager(&self) -> bool {
        self.cold
            .map_or_else(|| self.hot.has_villager(), |row| row.villager.is_some())
    }
    fn sitting(&self) -> bool {
        self.cold
            .map_or_else(|| self.hot.sitting(), |row| row.entity_life.sitting)
    }
    fn has_leash(&self) -> bool {
        self.cold.map_or_else(
            || self.hot.has_leash(),
            |row| row.entity_life.leash.is_some(),
        )
    }
}

/// `read_row` over an explicit cold-row source: `None` reads the derived hot
/// column, `Some` the live cold row. Test callers force the cold row to compare
/// the two paths bit for bit.
fn read_row_with(
    view: &PrepView,
    slot: EntitySlot,
    flags: u16,
    period: u8,
    rare: &RarePrep,
    hot: &crate::entities::HotRow,
    cold: Option<&crate::entities::ColdRow>,
) -> (ReadRow, bool) {
    let fields = RowFields { hot, cold };
    let body = &view.bodies[slot.0 as usize];
    let battle =
        crate::battle::battle_row(body.faction) && matches!(body.kind, EntityKind::Mob { .. });
    let observed = rare.observed;
    // Snapshot predicates share one immutable blueprint lookup per mob.
    let blueprint = match body.kind {
        EntityKind::Mob { type_id } => view.registry.blueprint(type_id),
        _ => None,
    };
    // A hop tick must be an AI decision tick even when the activation ring
    // would not decide: otherwise mid/far slimes hop only on decision phases
    // and some never line up at all. NoAI keeps the vanilla no-move-control
    // rule. `MagmaCube` multiplies the delay and lifts by its size.
    let hops = blueprint.is_some_and(|blueprint| blueprint.capabilities.hops);
    let hop_delay_scale =
        blueprint.map_or(1, |blueprint| blueprint.capabilities.hop_delay_scale.max(1));
    // `Slime$SlimeMoveControl.tick` divides the delay by three only while its
    // move control is aggressive: `SlimeAttackGoal` sets that when a target
    // exists and `isDealsDamage` holds (any magma size, slime size > 1;
    // `Slime.isDealsDamage`, `MagmaCube.canDealDamage`). An idle hopper keeps
    // the full delay.
    let retained_target = view.hostile.targets.get(&body.id);
    let has_retained_target = retained_target.is_some();
    // Only an explicitly selected wolf target enables melee; a passive wolf
    // never enters the generic nearest-player sensor.
    let pursuing = retained_target.is_some_and(crate::hostile::ChaseTarget::wolf_pursuit);
    let aggressive = hops
        && has_retained_target
        && blueprint.is_some_and(|blueprint| {
            blueprint.capabilities.hop_lift_per_size > 0.0 || fields.slime_size().unwrap_or(1) > 1
        });
    let hop_tick = hops
        && !fields.no_ai()
        && mc_entity_motion::hop_due(body.id.0, view.tick, hop_delay_scale, aggressive);
    let spider = blueprint.is_some_and(|blueprint| blueprint.capabilities.spider_attack);
    // Relative walking consumes input every tick; its stored velocity is
    // the remainder after friction, not a drive that can be held for a ring.
    let relative_walk = blueprint.is_some_and(|bp| bp.capabilities.relative_walk);
    let think = battle
        || pursuing
        || relative_walk
        || motion_thinks(view.tick, flags, period)
        || hop_tick
        // An activation ring can have the opposite parity from simulated time
        // after a freeze. Don't suppress a retained target's leap opportunity.
        || (spider
            && view.ground[slot.0 as usize]
            && retained_target.is_some_and(|memory| memory.visible() && (2.0..=4.0).contains(&memory.distance))
            && crate::hostile::spider_leap_phase(body.id, view.world.game_tick()));
    let needs_rare = match cold {
        Some(row) => {
            crate::enderman::needs_state(row)
                || crate::plugin_npcs::needs_state(row)
                || crate::creaking::needs_state(body)
                || crate::piglin::eligible(body, row)
        }
        // No retained special state and no piglin body (both route to the cold
        // row), so only the plugin-NPC shape can need a rare input.
        None => {
            (fields.no_ai() && fields.persistent() && fields.has_villager())
                || crate::creaking::needs_state(body)
        }
    };
    let (chaser, breeder, item_entity, player, special, dark_aggro) = match body.kind {
        EntityKind::Mob { .. } => {
            let special = blueprint.and_then(crate::hostile::special_of);
            (
                blueprint.is_some_and(|blueprint| {
                    blueprint.has_goal(mc_blueprint::GoalKind::MeleeChase)
                }) || matches!(
                    special,
                    Some(crate::hostile::Special::Ranged | crate::hostile::Special::Swell)
                ),
                blueprint
                    .is_some_and(|blueprint| blueprint.has_goal(mc_blueprint::GoalKind::Breed)),
                false,
                false,
                special,
                blueprint.is_some_and(|blueprint| blueprint.capabilities.dark_aggro_only),
            )
        }
        EntityKind::Item { .. } => (false, false, true, false, None, false),
        EntityKind::ExperienceOrb { .. } => (false, false, false, false, None, false),
        EntityKind::Player { .. } => (false, false, false, true, None, false),
    };
    // Kind classification and scalar combat/defense inputs are snapshotted
    // here so `step_entity` never touches the cold row for the moved fields.
    let is_enderman = crate::enderman::is_enderman(body);
    let type_id = match body.kind {
        EntityKind::Mob { type_id }
        | EntityKind::Item { type_id }
        | EntityKind::ExperienceOrb { type_id } => type_id,
        EntityKind::Player { .. } => u32::MAX,
    };
    let is_iron_golem = blueprint.is_some_and(|bp| bp.capabilities.hunts_monsters);
    let is_slime_size_one = fields.slime_size() == Some(1)
        && blueprint
            .is_some_and(|bp| bp.capabilities.size_profile == mc_blueprint::SizeProfile::Slime);
    let has_effects = flags & MOTION_EFFECTS != 0;
    let chaser = !battle
        && (chaser || pursuing)
        && !fields.no_ai()
        && (!matches!(body.kind, EntityKind::Mob { type_id } if crate::piglin::is_piglin_type(type_id))
            || cold.is_some_and(crate::piglin::anger::can_hunt))
        && (has_retained_target || !crate::piglin::anger::zombified(type_id))
        && (battle || !is_enderman || rare.enderman_target.is_some());
    let breeder = !battle && breeder && !fields.no_ai();
    let special = crate::battle::special(body.faction, special).filter(|_| !fields.no_ai());
    let escape = if chaser {
        view.hostile.escape_step(body.id)
    } else {
        None
    };
    let panic_multiplier = if !battle
        && (body.burn_ticks > 0
            || (!(pursuing
                || chaser && has_retained_target && crate::piglin::is_piglin_type(type_id))
                && body
                    .hurt_at()
                    .is_some_and(|at| view.tick.saturating_sub(at) < 100)))
        && blueprint.is_some_and(|blueprint| blueprint.has_goal(mc_blueprint::GoalKind::FleeFire))
    {
        if body.burn_ticks > 0 { 2.0 } else { 1.25 }
    } else {
        0.0
    };
    let impulse = view.impulses[slot.0 as usize];
    debug_assert!(
        !has_effects || cold.is_some(),
        "a row with effects must be read from the cold row"
    );
    let (speed, melee_bonus, levitation, slow_falling) = match cold {
        // `MOTION_EFFECTS` routes a row to the cold path, so an effect row is
        // always read live.
        Some(row) if has_effects => {
            let effects = &row.active_effects;
            (
                row.speed
                    * ((1.0 + 0.2 * effects.level(crate::effects::EffectId::Speed))
                        * (1.0 - 0.15 * effects.level(crate::effects::EffectId::Slowness))
                            .max(0.0)),
                effects.melee_bonus(),
                effects.level(crate::effects::EffectId::Levitation),
                effects.has(crate::effects::EffectId::SlowFalling),
            )
        }
        _ => (fields.speed(), 0.0, 0.0, false),
    };
    let (melee_interval, attack_damage, roll_melee_damage) =
        match blueprint.and_then(|bp| bp.capabilities.age_rolled_melee) {
            Some(profile) if fields.child_ticks() > 0 => {
                (profile.baby_interval, profile.baby_damage, false)
            }
            Some(profile) => (profile.adult_interval, fields.attack_damage(), true),
            // Vanilla MeleeAttackGoal.
            None => (20, fields.attack_damage(), false),
        };
    let companion = view.companion_drive(body);
    // Panic source stays a rare-branch worker read (see `step_entity`).
    let flag = |enabled: bool, bit| if enabled { bit } else { 0 };
    let read = ReadRow {
        think: think || escape.is_some(),
        battle,
        ai_flags: flag(roll_melee_damage, ReadRow::ROLL_MELEE_DAMAGE)
            | flag(is_slime_size_one, ReadRow::SLIME_SIZE_ONE)
            | flag(spider, ReadRow::SPIDER)
            | flag(spider || blueprint.is_some_and(|bp| bp.capabilities.melee_contact), ReadRow::MELEE_CONTACT)
            | flag(spider && view.hostile.spider_leaps.contains(&body.id), ReadRow::SPIDER_LEAPING)
            | flag(aggressive, ReadRow::HOP_AGGRESSIVE)
            | flag(blueprint.is_some_and(|bp| bp.capabilities.avoids_armadillos), ReadRow::AVOIDS_ARMADILLOS)
            | flag(!battle && dark_aggro, ReadRow::DARK_AGGRO),
        has_retained_target,
        retain_target: !battle && blueprint.is_some_and(crate::hostile::retains_target),
        enderman_target: rare.enderman_target,
        rare_motion: match (rare.plugin_target, rare.gold_target, escape) {
            (Some(target), _, _) => RareMotion::Plugin(target),
            (None, Some(target), _) => RareMotion::Gold(target),
            (None, None, Some((at, sprint))) => RareMotion::AvoidEntity(at, sprint),
            (None, None, None)
                if special
                    == Some(crate::hostile::Special::Native(
                        mc_blueprint::GoalKind::SiegeShot,
                    )) =>
            {
                view.hostile
                    .native
                    .ghast_flights
                    .get(&body.id)
                    .map_or(RareMotion::None, |flight| RareMotion::Ghast(flight.drive))
            }
            (None, None, None) => match companion {
                Some(companion_travel::Drive::Walk(at)) => RareMotion::CompanionWalk(at),
                Some(companion_travel::Drive::Jump(at)) => RareMotion::CompanionJump(at),
                Some(companion_travel::Drive::Snap(at)) => RareMotion::CompanionSnap(at),
                Some(companion_travel::Drive::Hold) => RareMotion::CompanionHold,
                Some(companion_travel::Drive::Sit) | None => RareMotion::None,
            },
        },
        panic_multiplier,
        slot,
        id: body.id,
        pos: view.positions[slot.0 as usize],
        vel: view.velocities[slot.0 as usize],
        rotation: view.rotations[slot.0 as usize],
        movement: body.movement,
        air_supply: body.air_supply,
        horizontal_impulse: if observed { [0.0; 2] } else { impulse },
        alive: body.alive,
        ground: view.ground[slot.0 as usize],
        half_width: body.half_width,
        height: body.height,
        sight_range: fields.sight_range(),
        attack_reach: fields.attack_reach(),
        attack_damage,
        melee_bonus,
        melee_interval,
        attack_cooldown: body.attack_cooldown,
        love: fields.love(),
        is_enderman,
        is_iron_golem,
        hunts_villagers: blueprint.is_some_and(|bp| bp.capabilities.hunts_villagers),
        hunts_living: blueprint.is_some_and(|bp| bp.capabilities.hunts_living),
        climbs_walls: blueprint.is_some_and(|blueprint| blueprint.capabilities.climbs_walls),
        floats_in_fluid: blueprint.is_some_and(|bp| bp.capabilities.floats_in_fluid)
            && !fields.no_ai(),
        relative_walk,
        head_follows_body: blueprint
            .is_some_and(|blueprint| blueprint.capabilities.head_follows_body),
        hops: hops && !fields.no_ai(),
        aquatic_control: blueprint.map_or(mc_blueprint::species::AquaticControl::Other, |blueprint| {
            blueprint.capabilities.aquatic
        }),
        chaser,
        breed_ready: breeder
            && !pursuing
            && match cold {
                Some(row) => {
                    crate::entity_life::can_breed_in(view.registry, view.entities, body, row)
                }
                // A tamed row is `needs_cold`, so only an unrestricted rule can
                // breed here; the column's projection check guards the mapping.
                None => crate::entity_life::can_breed_untamed(view.registry, body),
            }
            && fields.child_ticks() == 0
            && fields.breed_cooldown() == 0
            && fields.love() > 0,
        type_id,
        pickup_ready: item_entity && body.alive && body.pickup_delay == 0,
        item_entity,
        player,
        speed,
        levitation,
        slow_falling,
        // An accepted MoveVehicle already integrated the local horse jump.
        // Do not subtract another gravity step from that airborne position.
        // Missing or rejected moves still get the normal physics step.
        no_gravity: fields.no_gravity()
            || (!view.ground[slot.0 as usize]
                && cold.is_some_and(|row| {
                    !row.entity_life.mount.riders.is_empty()
                        && blueprint.is_some_and(|bp| bp.name == mc_data::entity_types::HORSE)
                        && crate::mounts::live_riders(view.entities, &row.entity_life.mount)
                            .next()
                            .and_then(|rider| view.players.get(&view.entities.body(rider).id))
                            .is_some_and(|player| player.last_vehicle_motion_tick == Some(view.tick))
                })),
        special,
        standing: companion == Some(companion_travel::Drive::Sit)
            || (special == Some(crate::hostile::Special::Swell)
                && view.hostile.swelling(body.id))
            || cold.is_some_and(|row| {
                matches!(row.special_mob.as_deref(), Some(crate::special_mobs::Retained::Wither { invulnerable }) if *invulnerable > 0)
            })
            || (matches!(
                special,
                Some(crate::hostile::Special::Native(
                    mc_blueprint::GoalKind::Beam | mc_blueprint::GoalKind::ElderBeam
                ))
            ) && view
                .hostile
                .native
                .attacks
                .get(&body.id)
                .is_some_and(|attack| attack.stage > 0))
            || fields.no_ai()
            || cold.is_some_and(crate::axolotl::playing_dead)
            || observed
            || blueprint.is_some_and(|blueprint| blueprint.goals.is_empty())
            || (!battle
                && match cold {
                    Some(row) => crate::taming::suppress_ai(view.entities, row),
                    // Riding rows are `needs_cold`, so a clean row's only
                    // suppression is sitting or a leash (`mounts::occupied` is
                    // false without riders).
                    None => fields.sitting() || fields.has_leash(),
                })
            || cold.is_some_and(crate::warden::suppress_ai)
            || cold.is_some_and(crate::piglin::admiring),
        leash_follow: fields.has_leash()
            && !fields.no_ai()
            && !fields.sitting()
            && !cold.is_some_and(|row| {
                crate::mounts::occupied(view.entities, &row.entity_life.mount)
            }),
    };
    (read, needs_rare)
}

/// The cold path of [`read_row`] for tests: the same function with the live cold
/// row forced, so a test can compare the derived-column read bit for bit.
#[cfg(test)]
pub(in crate::tick) fn read_row_from_cold(
    view: &PrepView,
    slot: EntitySlot,
    flags: u16,
    period: u8,
    rare: &RarePrep,
) -> (ReadRow, bool) {
    let hot = view.entities.hot_row(slot);
    read_row_with(
        view,
        slot,
        flags,
        period,
        rare,
        hot,
        Some(view.entities.row(slot)),
    )
}

/// Overlapping player rings use the shortest mob decision period. Chunks
/// outside all rings default to `MOB_FAR_PERIOD` during admission.
pub(super) fn mark_activation_periods(
    players: &[(EntityId, [f64; 3])],
    activation: &mut HashMap<(i32, i32), u64>,
    grid: &mut Vec<u8>,
) {
    if players.is_empty() {
        return;
    }
    let mut min_x = i32::MAX;
    let mut max_x = i32::MIN;
    let mut min_z = i32::MAX;
    let mut max_z = i32::MIN;
    for (_, pos) in players {
        let cx = mc_physics::mth::floor_i32(pos[0]).div_euclid(16);
        let cz = mc_physics::mth::floor_i32(pos[2]).div_euclid(16);
        min_x = min_x.min(cx);
        max_x = max_x.max(cx);
        min_z = min_z.min(cz);
        max_z = max_z.max(cz);
    }
    let span = MOB_MID_CHUNKS;
    let width = i64::from(max_x) - i64::from(min_x) + 1 + 2 * i64::from(span);
    let height = i64::from(max_z) - i64::from(min_z) + 1 + 2 * i64::from(span);
    let base_x = min_x - span;
    let base_z = min_z - span;
    if let Some(area) = width
        .checked_mul(height)
        .and_then(|area| usize::try_from(area).ok())
        && area <= 16_384
    {
        let width = width as usize;
        grid.clear();
        grid.resize(area, 0);
        for (_, pos) in players {
            let cx = mc_physics::mth::floor_i32(pos[0]).div_euclid(16) - base_x;
            let cz = mc_physics::mth::floor_i32(pos[2]).div_euclid(16) - base_z;
            for dz in -MOB_MID_CHUNKS..=MOB_MID_CHUNKS {
                let row = (cz + dz) as usize * width;
                for dx in -MOB_MID_CHUNKS..=MOB_MID_CHUNKS {
                    let cell = &mut grid[row + (cx + dx) as usize];
                    if dx.abs().max(dz.abs()) <= MOB_NEAR_CHUNKS {
                        *cell = 1;
                    } else if *cell == 0 {
                        *cell = 2;
                    }
                }
            }
        }
        for (row, chunk) in grid.chunks_exact(width).enumerate() {
            for (col, &period) in chunk.iter().enumerate() {
                if period == 0 {
                    continue;
                }
                let point = (base_x + col as i32, base_z + row as i32);
                activation
                    .entry(point)
                    .and_modify(|best| *best = (*best).min(u64::from(period)))
                    .or_insert(u64::from(period));
            }
        }
        return;
    }
    for (_, pos) in players {
        let cx = mc_physics::mth::floor_i32(pos[0]).div_euclid(16);
        let cz = mc_physics::mth::floor_i32(pos[2]).div_euclid(16);
        for dz in -MOB_MID_CHUNKS..=MOB_MID_CHUNKS {
            for dx in -MOB_MID_CHUNKS..=MOB_MID_CHUNKS {
                let period = if dx.abs().max(dz.abs()) <= MOB_NEAR_CHUNKS {
                    1
                } else {
                    2
                };
                activation
                    .entry((cx + dx, cz + dz))
                    .and_modify(|best| *best = (*best).min(period))
                    .or_insert(period);
            }
        }
    }
}

/// Dense admission of the slots `base..base + marks.len()`: every owned,
/// non-player row in an active chunk gets its chunk's decision period;
/// player rows and unowned rows keep their mark. Returns the number admitted
/// and calls `admitted` for each, in slot order. Reads the store only; the
/// result of a slot depends on nothing but that slot, so disjoint ranges are
/// independent.
pub(super) fn dense_period_marks(
    entities: &EntityStore,
    world: &crate::world::ChunkWorld,
    activation: &HashMap<(i32, i32), u64>,
    base: usize,
    marks: &mut [u8],
    mut admitted: impl FnMut(EntitySlot),
) -> usize {
    let mut count = 0;
    let mut previous: Option<(ChunkPos, u8)> = None;
    for (offset, mark) in marks.iter_mut().enumerate() {
        let slot = EntitySlot((base + offset) as u32);
        let flags = entities.motion_flags(slot);
        if flags & MOTION_OWNED == 0 || flags & MOTION_PLAYER != 0 {
            continue;
        }
        let chunk = entities.chunk_of(slot);
        let period = match previous {
            Some((last, period)) if last == chunk => period,
            _ => {
                let period = if world.is_active_position(chunk.x, chunk.z) {
                    activation
                        .get(&(chunk.x, chunk.z))
                        .copied()
                        .unwrap_or(MOB_FAR_PERIOD) as u8
                } else {
                    0
                };
                previous = Some((chunk, period));
                period
            }
        };
        if period != 0 {
            *mark = period;
            count += 1;
            admitted(slot);
        }
    }
    count
}

/// [`dense_period_marks`] over every slot, split into [`PREP_CHUNK`] ranges
/// on the worker pool when `parallel`.
///
/// Bottleneck: the serial pass over all 100,000 slots cost 1.6 ms of every
/// native-100 tick before any row work started. Boundary: dense admission
/// only (the indexed path and the per-region perf attribution stay serial);
/// each range owns its disjoint marks. Correctness fence: every mark is a
/// function of its own slot (the per-range chunk cache only skips repeated
/// lookups), so any partition yields the serial marks and count; the
/// equivalence test pins it. Removal path: pass `parallel = false`.
pub(super) fn mark_dense_admission(
    entities: &EntityStore,
    world: &crate::world::ChunkWorld,
    activation: &HashMap<(i32, i32), u64>,
    periods: &mut [u8],
    parallel: bool,
) -> usize {
    if !parallel {
        return dense_period_marks(entities, world, activation, 0, periods, |_| {});
    }
    use rayon::prelude::*;
    periods
        .par_chunks_mut(PREP_CHUNK)
        .enumerate()
        .map(|(chunk, marks)| {
            dense_period_marks(
                entities,
                world,
                activation,
                chunk * PREP_CHUNK,
                marks,
                |_| {},
            )
        })
        .sum()
}

/// Keeps in `resting` only the slots whose writeback does anything, in slot
/// order; `resting` keeps its capacity (it is reused tick to tick).
///
/// A skipped row must have quiet movement timers, no arm change and no
/// ambient turn with a listener. Even a silent turn can advance the sound
/// clock. Leave the clock, RNG and event emission to serial slot order.
pub(super) fn retain_resting_writeback(
    state: &TickState,
    resting: &mut Vec<EntitySlot>,
    mob_audio: bool,
) {
    if resting.len() < PARALLEL_PREP_MIN {
        return;
    }
    use rayon::prelude::*;
    let tick = state.tick;
    let (entities, registry, targets) = (&state.entities, &*state.registry, &state.hostile.targets);
    let rows: Vec<EntitySlot> = resting
        .par_iter()
        .copied()
        .filter(|&slot| {
            entities.motion_flags(slot) & crate::entities::MOTION_QUIET_TIMERS == 0
                || (mob_audio && sounds::ambient_turn(tick, entities.body(slot).id))
                || crate::hostile::zombie_arms_update(
                    entities,
                    registry,
                    slot,
                    targets.contains_key(&entities.body(slot).id),
                )
                .is_some()
        })
        .collect();
    resting.clear();
    resting.extend_from_slice(&rows);
}
