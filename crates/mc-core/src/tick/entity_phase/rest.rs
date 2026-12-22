//! Prove unchanged motion and commit rows that stayed at rest.

use super::*;

pub(super) fn writeback(state: &mut TickState, resting: &mut Vec<EntitySlot>, mob_audio: bool) {
    retain_resting_writeback(state, resting, mob_audio);
    for slot in resting.drain(..) {
        if mob_audio {
            sounds::tick_ambient(state, slot);
        }
        let body = state.entities.body(slot);
        if !crate::battle::battle_row(body.faction) {
            let aggressive = state.hostile.targets.contains_key(&body.id);
            crate::hostile::set_zombie_aggressive(state, slot, aggressive);
        }
        // A quiet row's writeback is a no-op; the hot flag spares the cold
        // row (a cache miss per resting body).
        if state.entities.motion_flags(slot) & crate::entities::MOTION_QUIET_TIMERS != 0 {
            continue;
        }
        let body = state.entities.body(slot);
        state.entities.set_motion_state(
            slot,
            [0.0; 2],
            body.air_supply,
            crate::entities::tick_pickup_delay(body.pickup_delay),
            body.attack_cooldown.saturating_sub(1),
        );
    }
}

fn footprint_unchanged(
    view: &PrepView,
    pos: [f64; 3],
    half_width: f64,
    unchanged_since: u64,
) -> bool {
    if view.world.footprint_revisions_stable_since(unchanged_since) {
        return true;
    }
    unchanged_entity_footprint(
        pos,
        half_width,
        |cx, cz| view.world.chunk_revision(cx, cz),
        view.world.pending_block_chunks(),
        unchanged_since,
    )
}

pub(in crate::tick) fn unchanged_entity_footprint(
    pos: [f64; 3],
    half_width: f64,
    chunk_revision: impl Fn(i32, i32) -> u64,
    pending: &[ChunkPos],
    unchanged_since: u64,
) -> bool {
    let half = half_width + 0.001;
    let chunk = |v: f64| mc_physics::mth::floor_i32(v).div_euclid(16);
    let (x0, x1) = (chunk(pos[0] - half), chunk(pos[0] + half));
    let (z0, z1) = (chunk(pos[2] - half), chunk(pos[2] + half));
    (x0..=x1).all(|cx| {
        (z0..=z1).all(|cz| {
            chunk_revision(cx, cz) <= unchanged_since
                && !pending.contains(&ChunkPos { x: cx, z: cz })
        })
    })
}

pub(in crate::tick) fn motion_thinks(tick: u64, flags: u16, period: u8) -> bool {
    let phase = ((flags & MOTION_PHASE_MASK) >> MOTION_PHASE_SHIFT) as u8;
    (tick as u8).wrapping_add(phase) & (period - 1) == 0
}

/// Rest before the wide snapshot. Decision ticks additionally prove that the
/// final wander branch's complete motion step is bit-identical to the input.
pub(in crate::tick) fn early_entity_rest(
    view: &PrepView,
    slot: EntitySlot,
    period: u8,
    unchanged_since: u64,
    special_idle: bool,
    targets_empty: bool,
    fluid: &mut crate::world::SectionMatchCache,
) -> bool {
    let flags = view.entities.motion_flags(slot);
    // The rotation the skipped step would write must be the stored one. A
    // battle projection and livestock LOOK can hold a head away from the
    // body. All other heads have to finish settling before they can rest.
    let body = &view.bodies[slot.0 as usize];
    let battle = crate::battle::battle_row(body.faction);
    let animal = !battle
        && matches!(body.kind, EntityKind::Mob { type_id } if livestock::animal(type_id).is_some());
    let rotation = view.rotations[slot.0 as usize];
    // A non-battle body without a projection also needs a level pitch: its
    // skipped step would reset it to zero (vanilla LookControl). Battle rows
    // keep their authored pitch, as before.
    if !view.hostile.battle.facing.of(slot).map_or(
        animal || (rotation[2] == rotation[0] && (battle || rotation[1] == 0.0)),
        |facing| facing.rests(rotation),
    ) {
        return false;
    }
    let think = motion_thinks(view.tick, flags, period)
        || matches!(view.bodies[slot.0 as usize].kind, EntityKind::Mob { type_id }
            if view.registry.blueprint(type_id).is_some_and(|bp| bp.capabilities.relative_walk));
    let battle_thrust = view
        .hostile
        .battle
        .columns
        .drive_by_slot
        .get(slot.0 as usize)
        .is_some_and(|drive| *drive != [0.0; 3]);
    if battle && battle_thrust
        || flags & MOTION_REST == 0
        || view
            .companion_drive(&view.bodies[slot.0 as usize])
            .is_some()
        || matches!(view.bodies[slot.0 as usize].kind, EntityKind::Mob { type_id } if crate::goat::is_goat(type_id))
            && crate::goat::drive(view.entities.row(slot)).is_some()
        || matches!(view.bodies[slot.0 as usize].kind, EntityKind::Mob { type_id } if crate::turtle::is_turtle(type_id))
            && crate::turtle::drive(view.entities.row(slot)).is_some()
        || matches!(view.bodies[slot.0 as usize].kind, EntityKind::Mob { type_id } if mc_blueprint::is_frog(type_id))
            && crate::frog::drive(view.entities.row(slot)).is_some()
        || matches!(view.bodies[slot.0 as usize].kind, EntityKind::Mob { type_id } if crate::cat::is_cat(type_id))
            && crate::cat::drive(
                view.entities.row(slot).entity_life.cat_relax.as_ref(),
                view.entities.row(slot).speed,
            )
            .is_some()
        || view
            .entities
            .row(slot)
            .entity_life
            .sniffer
            .as_ref()
            .is_some_and(|s| s.target.is_some())
        || !special_idle
        || (!battle
            && think
            && flags & crate::entities::MOTION_WANDER_REST == 0
            && !(targets_empty && flags & crate::entities::MOTION_TARGETLESS_WANDER_REST != 0))
        || (flags & MOTION_EFFECTS != 0
            && view
                .entities
                .row(slot)
                .active_effects
                .has(crate::effects::EffectId::Levitation))
        || !view.ground[slot.0 as usize]
        || view.velocities[slot.0 as usize] != [0.0; 3]
    {
        return false;
    }
    // A hop tick is a decision tick even in rings that would otherwise rest:
    // refuse before the ring/footprint shortcut, not only before the memo.
    if let crate::entities::EntityKind::Mob { type_id } = body.kind
        && let Some(blueprint) = view.registry.blueprint(type_id)
        && blueprint.capabilities.hops
        && !view.entities.row(slot).controls.no_ai
    {
        let aggressive = (blueprint.capabilities.hop_lift_per_size > 0.0
            || view.entities.row(slot).loot.slime_size.unwrap_or(1) > 1)
            && view.hostile.targets.contains_key(&body.id);
        if mc_entity_motion::hop_due(
            body.id.0,
            view.tick,
            blueprint.capabilities.hop_delay_scale.max(1),
            aggressive,
        ) {
            return false;
        }
    }
    // Reject known movement before sampling the whole fluid box. A retained
    // target or recent hit wakes even a non-decision row.
    if view.hostile.targets.contains_key(&body.id)
        || body
            .hurt_at()
            .is_some_and(|at| view.tick.saturating_sub(at) < 100)
    {
        return false;
    }
    let decision = !battle && think;
    if decision {
        // Food and adult positions may change without a terrain revision.
        if let EntityKind::Mob { type_id } = body.kind
            && view.registry.blueprint(type_id).is_some_and(|blueprint| {
                (blueprint.capabilities.temptable && view.has_tempting_items)
                    || (blueprint.capabilities.follows_adults
                        && !crate::entity_life::adult(view.entities.row(slot)))
            })
        {
            return false;
        }
        // Between hops a slime keeps horizontal velocity: the ordinary
        // wander step must still have zero drive before proving a no-op.
        if mc_entity_motion::wander(
            body.movement,
            body.id.0,
            view.tick,
            view.entities.row(slot).speed,
        ) != [0.0; 3]
        {
            return false;
        }
    } else if !footprint_unchanged(
        view,
        view.positions[slot.0 as usize],
        body.half_width,
        unchanged_since,
    ) {
        return false;
    }
    // A motion stamp is not a proof of dry feet. Probe before any memo hit.
    if let EntityKind::Mob { type_id } = body.kind
        && view
            .registry
            .blueprint(type_id)
            .is_some_and(|bp| bp.capabilities.floats_in_fluid)
        && !view.entities.row(slot).controls.no_ai
        && body_box_may_hold_fluid(
            view,
            view.positions[slot.0 as usize],
            body.half_width,
            body.height,
            fluid,
        )
    {
        let pos = view.positions[slot.0 as usize];
        let reader = view.world.physics_reader();
        let sampler = WorkerSampler {
            block_at: &|x, y, z| reader.block_at(x, y, z),
            registry: view.registry,
        };
        let physics_body = mc_physics::EntityBody {
            position: mc_physics::Vec3::new(pos[0], pos[1], pos[2]),
            velocity: mc_physics::Vec3::ZERO,
            aabb: mc_physics::Aabb {
                half_width: body.half_width,
                height: body.height,
            },
            on_ground: true,
        };
        if mc_physics::fluid_reaches_swim_threshold(physics_body, &sampler) {
            return false;
        }
    }
    let motion_rests = !decision || idle_rest_proved(view, slot, flags, animal);
    motion_rests && (!animal || livestock::rests(view, slot, rotation))
}

/// Whether any cell of the conservative body box can hold a fluid state in
/// this read-only pass. A staged overlay or missing column fails open to the
/// exact fluid probe; the palette memo is only used on an empty overlay.
fn body_box_may_hold_fluid(
    view: &PrepView,
    pos: [f64; 3],
    half_width: f64,
    height: f64,
    fluid: &mut crate::world::SectionMatchCache,
) -> bool {
    if !view.world.overlay_is_empty() {
        return true;
    }
    let min = (
        mc_physics::mth::floor_i32(pos[0] - half_width),
        mc_physics::mth::floor_i32(pos[1]),
        mc_physics::mth::floor_i32(pos[2] - half_width),
    );
    let max = (
        mc_physics::mth::floor_i32(pos[0] + half_width),
        mc_physics::mth::floor_i32(pos[1] + height),
        mc_physics::mth::floor_i32(pos[2] + half_width),
    );
    view.world
        .may_hold_matching_state_cached(min, max, fluid, |state| {
            view.registry.materials.classify(state.0).is_fluid()
        })
}

/// Every input of the idle motion step except the blocks and the tick, folded
/// into one 64-bit key (see [`RestProofs`]).
fn rest_proof_key(view: &PrepView, slot: EntitySlot, flags: u16) -> u64 {
    use std::hash::Hasher;
    let index = slot.0 as usize;
    let body = &view.bodies[index];
    let row = view.entities.row(slot);
    let mut hash = rustc_hash::FxHasher::default();
    hash.write_i32(body.id.0);
    if let EntityKind::Mob { type_id } = body.kind {
        hash.write_u32(type_id);
    }
    hash.write_u8(body.movement as u8);
    hash.write_i32(body.air_supply);
    hash.write_u64(body.half_width.to_bits());
    hash.write_u64(body.height.to_bits());
    for value in view.positions[index].iter().chain(&view.velocities[index]) {
        hash.write_u64(value.to_bits());
    }
    for value in view.impulses[index] {
        hash.write_u64(value.to_bits());
    }
    for value in view.rotations[index] {
        hash.write_u32(value.to_bits());
    }
    hash.write_u8(u8::from(view.ground[index]) | u8::from(row.controls.no_gravity) << 1);
    if flags & MOTION_EFFECTS != 0 {
        hash.write_u32(
            row.active_effects
                .level(crate::effects::EffectId::Levitation)
                .to_bits(),
        );
        hash.write_u8(u8::from(
            row.active_effects
                .has(crate::effects::EffectId::SlowFalling),
        ));
    }
    hash.finish()
}

/// [`idle_wander_motion_unchanged`] through the [`RestProofs`] memo.
fn idle_rest_proved(view: &PrepView, slot: EntitySlot, flags: u16, animal: bool) -> bool {
    let index = slot.0 as usize;
    let body = &view.bodies[index];
    let Some(proofs) = view
        .rest_proofs
        .filter(|_| body.movement != mc_blueprint::MovementClass::Swimmer)
    else {
        return idle_wander_motion_unchanged(view, slot, animal);
    };
    let key = rest_proof_key(view, slot, flags);
    let pos = view.positions[index];
    let pending = view.world.pending_block_chunks();
    if let Some((stamped, revision)) = proofs.get(slot)
        && stamped == key
        && footprint_unchanged(view, pos, body.half_width, revision)
    {
        return true;
    }
    let proved = idle_wander_motion_unchanged(view, slot, animal);
    // A pending write is visible to the sampler but not yet in any revision.
    if proved && unchanged_entity_footprint(pos, body.half_width, |_, _| 0, pending, 0) {
        proofs.set(slot, key);
    }
    proved
}

#[cfg(test)]
thread_local! {
    /// Full proofs after the zero-drive gate; no walk refusals or memo hits.
    pub(in crate::tick) static REST_PHYSICS_PROOFS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The caller has ruled out wander drive, including for uncached rows.
/// Keep the same physics, breathing and effect integration as `step_entity`.
/// In particular, an imported on-ground flag is not itself a support proof.
fn idle_wander_motion_unchanged(view: &PrepView, slot: EntitySlot, animal: bool) -> bool {
    let body = &view.bodies[slot.0 as usize];
    let row = view.entities.row(slot);
    debug_assert_eq!(
        mc_entity_motion::wander(body.movement, body.id.0, view.tick, row.speed),
        [0.0; 3]
    );
    #[cfg(test)]
    REST_PHYSICS_PROOFS.with(|runs| runs.set(runs.get() + 1));
    let pos = view.positions[slot.0 as usize];
    let vel = view.velocities[slot.0 as usize];
    let rotation = view.rotations[slot.0 as usize];
    let physics_body = mc_physics::EntityBody {
        position: mc_physics::Vec3::new(pos[0], pos[1], pos[2]),
        velocity: mc_physics::Vec3::new(vel[0], vel[1], vel[2]),
        aabb: mc_physics::Aabb {
            half_width: body.half_width,
            height: body.height,
        },
        on_ground: view.ground[slot.0 as usize],
    };
    let reader = view.world.physics_reader();
    let sampler = WorkerSampler {
        block_at: &|x, y, z| reader.block_at(x, y, z),
        registry: view.registry,
    };
    let capabilities = match body.kind {
        EntityKind::Mob { type_id } => view
            .registry
            .blueprint(type_id)
            .map(|blueprint| blueprint.capabilities)
            .unwrap_or_default(),
        _ => return false,
    };
    let effects =
        (view.entities.motion_flags(slot) & MOTION_EFFECTS != 0).then_some(&row.active_effects);
    let result = mc_entity_motion::step(
        mc_entity_motion::MotionInput {
            body: physics_body,
            movement: body.movement,
            drive: [0.0; 3],
            relative_walk: false,
            impulse: view.impulses[slot.0 as usize],
            rotation,
            look_target: None,
            // LOOK is projected independently after this motion-only proof.
            facing: animal.then_some(mc_entity_motion::Facing::Set {
                rotation,
                body: rotation[0],
            }),
            battle_facing: false,
            legacy_facing: false,
            no_ai: row.controls.no_ai,
            mount_yaw: None,
            head_follows_body: capabilities.head_follows_body,
            hops: false,
            hop_delay_scale: 1,
            hop_lift: 0.0,
            hop_aggressive: false,
            climbs_walls: capabilities.climbs_walls,
            floats_in_fluid: capabilities.floats_in_fluid && !row.controls.no_ai,
            aquatic_control: capabilities.aquatic,
            air_supply: body.air_supply,
            levitation: effects.map_or(0.0, |effects| {
                effects.level(crate::effects::EffectId::Levitation)
            }),
            slow_falling: effects
                .is_some_and(|effects| effects.has(crate::effects::EffectId::SlowFalling)),
            no_gravity: row.controls.no_gravity,
            id: body.id.0,
            tick: view.tick,
        },
        &sampler,
        |x, z| view.world.has_chunk(x.div_euclid(16), z.div_euclid(16)),
    );
    result.body.position.x.to_bits() == pos[0].to_bits()
        && result.body.position.y.to_bits() == pos[1].to_bits()
        && result.body.position.z.to_bits() == pos[2].to_bits()
        && result.body.velocity.x.to_bits() == vel[0].to_bits()
        && result.body.velocity.y.to_bits() == vel[1].to_bits()
        && result.body.velocity.z.to_bits() == vel[2].to_bits()
        && result.body.on_ground == physics_body.on_ground
        && result.rotation.map(f32::to_bits) == rotation.map(f32::to_bits)
        && result.impulse.map(f64::to_bits) == view.impulses[slot.0 as usize].map(f64::to_bits)
        && result.air_supply == body.air_supply
        && !result.drowning
}
