use crate::boundary::{PlayerChange, PlayerInput};
use crate::effects::EffectId;
use crate::end_portals::motion::{Contact, Probe};
use crate::intent::{Footprint, Intent, IntentKind};
use crate::player::ContactPrediction;
use crate::tick::{SNEAKING_FLAG, TickSampler, TickState, update_player_crouching};
use mc_domain::ConnectionId;
use mc_physics::mth;

const FLY_KICK_REASON: &str = "Flying is not enabled on this server";

/// Scaffolding collision depends on the player's feet and sneak input, not only
/// the block state. The context-free registry shape is the top platform.
struct MovementSampler<'a> {
    base: TickSampler<'a>,
    feet_y: f64,
    descending: bool,
    probe: Probe,
}

impl mc_physics::BlockSampler for MovementSampler<'_> {
    fn material_at(&self, x: i32, y: i32, z: i32) -> mc_physics::BlockMaterial {
        self.base.material_at(x, y, z)
    }

    fn max_collision_box_y(&self) -> u8 {
        self.base.max_collision_box_y()
    }

    fn motion_turn(&self) -> Option<&std::cell::Cell<[f64; 3]>> {
        self.probe.turn()
    }

    fn collision_boxes_at(
        &self,
        x: i32,
        y: i32,
        z: i32,
        emit: &mut dyn FnMut(mc_physics::BlockCollisionBox),
    ) {
        let id = self.base.world.physics_block_at(x, y, z);
        if let Some(block) =
            id.and_then(|id| self.base.registry.blocks.by_id(mc_world::BlockStateId(id)))
        {
            let path = block.block.id.path();
            if path == "scaffolding" {
                let above = |height| self.feet_y > f64::from(y) + height - f64::from(1e-5_f32);
                if !above(1.0) || self.descending {
                    let prop = |name: &str, value: &str| {
                        block
                            .properties
                            .iter()
                            .any(|(key, val)| key == name && val == value)
                    };
                    if !prop("distance", "0") && prop("bottom", "true") && above(0.0) {
                        emit(
                            mc_physics::BlockCollisionBox::from_sixteenths(0, 0, 0, 16, 2, 16)
                                .unwrap(),
                        );
                    }
                    return;
                }
            } else {
                self.probe.observe(path);
            }
        }
        crate::tick::emit_collision_boxes(self.base.registry, id, emit);
    }
}

fn movement_sampler(
    state: &TickState,
    slot: crate::entities::EntitySlot,
    feet_y: f64,
) -> MovementSampler<'_> {
    MovementSampler {
        base: TickSampler {
            world: &state.world,
            registry: &state.registry,
        },
        feet_y,
        descending: state.entities.row(slot).appearance.shared_flags & SNEAKING_FLAG != 0,
        probe: Probe::default(),
    }
}

fn supported(state: &TickState, slot: crate::entities::EntitySlot, position: [f64; 3]) -> bool {
    let body = state.entities.body(slot);
    mc_physics::resolve_collision_displacement(
        &movement_sampler(state, slot, position[1]),
        mc_physics::Vec3::new(position[0], position[1], position[2]),
        mc_physics::Aabb {
            half_width: body.half_width,
            height: body.height,
        },
        mc_physics::Vec3::new(0.0, -0.001, 0.0),
        false,
        0.0,
    )
    .is_some_and(|resolved| resolved.grounded)
}

/// ServerPlayer.doTick can touch fire above or below the accepted position.
/// Clip only the server Y leg, never reapply client velocity or change custody.
pub(in crate::tick) fn travel_fire(
    state: &mut TickState,
    slot: crate::entities::EntitySlot,
    dy: f64,
) {
    let body = state.entities.body(slot);
    let id = body.id;
    let [x, y, z] = state.entities.pos(slot);
    if !Contact::new_fire_layer(state, slot, dy)
        || state.contact_hazards_scratch.end_motion.entered(id)
        || crate::tick::elytra::in_fluid(state, slot)
    {
        return;
    }
    let Some(step) = mc_physics::resolve_collision_displacement(
        &movement_sampler(state, slot, y),
        mc_physics::Vec3::new(x, y, z),
        mc_physics::Aabb {
            half_width: body.half_width,
            height: body.height,
        },
        mc_physics::Vec3::new(0.0, dy, 0.0),
        false,
        0.0,
    ) else {
        return;
    };
    if step.collided
        && let Some(player) = state.players.get_mut(&id)
    {
        player.stop_vertical_travel();
    }
    if step.delta.y == 0.0 {
        return;
    }
    let to = [x, y + step.delta.y, z];
    let contact = Contact::along(state, slot, Some(to), to);
    if contact.heat & crate::registry::HAZARD_FIRE != 0 {
        state.contact_hazards_scratch.end_motion.travel_fire(id);
    }
}

fn air_time_exception(
    state: &TickState,
    entity: mc_domain::EntityId,
    slot: crate::entities::EntitySlot,
    position: [f64; 3],
) -> bool {
    let Some(player) = state.players.get(&entity) else {
        return true;
    };
    if player.creative()
        || player.spectator()
        || player.fall_flying
        || player.active_effects.has(EffectId::Levitation)
        || player.active_effects.has(EffectId::SlowFalling)
        || state.entities.vel(slot)[1] > 0.0
    {
        return true;
    }
    let at = |y: f64| {
        state
            .world
            .block_at(
                position[0].floor() as i32,
                y.floor() as i32,
                position[2].floor() as i32,
            )
            .and_then(|id| state.registry.blocks.by_id(mc_world::BlockStateId(id)))
    };
    let water = |y| {
        at(y).is_some_and(|block| {
            crate::fluids::contained(state, block.id.0)
                .is_some_and(|(fluid, _)| fluid == crate::fluids::Fluid::Water)
        })
    };
    water(position[1])
        || water(
            position[1] + crate::tick::player_eye_height(state.entities.row(slot).appearance.pose),
        )
        || at(position[1])
            .is_some_and(|block| crate::statistics::climbable(state, block.block.raw_id))
        || supported(state, slot, position)
}

fn exceeds_air_time(
    state: &mut TickState,
    entity: mc_domain::EntityId,
    slot: crate::entities::EntitySlot,
    old: [f64; 3],
    new: [f64; 3],
    has_position: bool,
) -> Option<[f64; 3]> {
    if state.max_airtime_ticks == 0 || !has_position {
        return None;
    }
    let reset = state.entities.ground(slot)
        || new[1] < old[1]
        || air_time_exception(state, entity, slot, new);
    let player = state.players.get_mut(&entity)?;
    if reset {
        player.airtime_ticks = 0;
        player.airtime_sample_tick = Some(state.tick);
        player.airtime_safe_position = Some(new);
        return None;
    }
    if player.airtime_safe_position.is_none() {
        player.airtime_safe_position = Some(old);
    }
    if player.airtime_sample_tick != Some(state.tick) {
        player.airtime_sample_tick = Some(state.tick);
        player.airtime_ticks = player.airtime_ticks.saturating_add(1);
    }
    (player.airtime_ticks >= state.max_airtime_ticks).then_some(
        player
            .airtime_safe_position
            .expect("airtime sample initialized safe position"),
    )
}

/// Java 26.3 wraps both axes before absSnapRotationTo clamps the pitch.
pub(in crate::tick) fn checked_rotation(yaw: f32, pitch: f32) -> Option<(f32, f32)> {
    fn wrap(angle: f32) -> f32 {
        if (-180.0..180.0).contains(&angle) {
            return angle;
        }
        let angle = angle % 360.0;
        if angle >= 180.0 {
            angle - 360.0
        } else if angle < -180.0 {
            angle + 360.0
        } else {
            angle
        }
    }
    (yaw.is_finite() && pitch.is_finite()).then(|| (wrap(yaw), wrap(pitch).clamp(-90.0, 90.0)))
}

pub(in crate::tick) fn move_input(
    state: &mut TickState,
    connection: &ConnectionId,
    input: &PlayerInput,
    intents: &mut Vec<Intent>,
) {
    let (position, look, on_ground) = match input {
        PlayerInput::Move {
            position,
            yaw,
            pitch,
            on_ground,
            ..
        } => (Some(position), Some((*yaw, *pitch)), on_ground),
        PlayerInput::MovePosition {
            position,
            on_ground,
            ..
        } => (Some(position), None, on_ground),
        PlayerInput::MoveRotation {
            yaw,
            pitch,
            on_ground,
            ..
        } => (None, Some((*yaw, *pitch)), on_ground),
        PlayerInput::MoveStatus { on_ground, .. } => (None, None, on_ground),
        PlayerInput::ConfirmTeleportWithPose {
            position,
            yaw,
            pitch,
            ..
        } => (Some(position), Some((*yaw, *pitch)), &false),
        _ => unreachable!(),
    };
    if position.is_some_and(|p| !p.iter().all(|value| value.is_finite())) {
        return;
    }
    let look = if let Some((yaw, pitch)) = look {
        let Some(rotation) = checked_rotation(yaw, pitch) else {
            return;
        };
        Some(rotation)
    } else {
        None
    };
    // A stale/duplicate confirmation has no independent movement or look.
    // Locked sessions may confirm the sync but may not apply the pose.
    if let PlayerInput::ConfirmTeleportWithPose { teleport_id, .. } = input
        && (!super::session::confirm_teleport(state, (connection, teleport_id))
            || state.session_locked(*connection))
    {
        return;
    }
    let Some(entity) = state.connections.by_connection.get(connection).copied() else {
        return;
    };
    if state.cameras.contains_key(&entity) {
        return;
    }
    let Some(slot) = state.entities.slot_of(entity) else {
        return;
    };
    if state
        .players
        .get(&entity)
        .is_some_and(|player| player.awaiting_teleport.is_some())
    {
        // Awaiting a sync fences displacement, not the look used by a
        // subsequent action (notably ReleaseUseItem, which carries no angles).
        if let Some((yaw, pitch)) = look {
            state.entities.set_rot(slot, yaw, pitch);
        }
        return;
    }
    let old = state.entities.pos(slot);
    let has_position = position.is_some();
    let position = position.unwrap_or(&old);
    let (yaw, pitch) = &look.unwrap_or_else(|| {
        let [yaw, pitch, _] = state.entities.rot(slot);
        (yaw, pitch)
    });
    if crate::mounts::vehicle(state, entity).is_some() {
        state.entities.set_rot(slot, *yaw, *pitch);
        return;
    }
    let displacement = [
        position[0] - old[0],
        position[1] - old[1],
        position[2] - old[2],
    ];
    let distance_sq = mth::length_squared3(displacement[0], displacement[1], displacement[2]);
    // Java 26.3 measures from the tick's firstGood position. After the bed
    // sync is acknowledged, that is the sleeper's unchanged position.
    if state.sleepers.contains_key(&entity) {
        if distance_sq > 1.0 {
            state.correct_position(*connection, old, *yaw, *pitch);
        }
        return;
    }
    crate::tick::elytra::refresh(state, entity);
    let fall_flying = state
        .players
        .get(&entity)
        .is_some_and(|player| player.fall_flying);
    let was_grounded = state.entities.ground(slot);
    // Local 26.1.2 ServerGamePacketListenerImpl.handleMovePlayer uses a
    // 300 squared-distance allowance for gliding, versus 100 for walking.
    // Rocket acceleration is client-simulated; collision checks still apply.
    let movement_limit = if fall_flying { 300.0 } else { 100.0 };
    if distance_sq > movement_limit {
        state.correct_position(*connection, old, *yaw, *pitch);
        return;
    }
    let sampler = movement_sampler(state, slot, old[1]);
    let body = state.entities.body(slot);
    let half_width = body.half_width;
    let height = body.height;
    let spectator = state
        .players
        .get(&entity)
        .is_some_and(|player| player.spectator());
    let mut body_clipped = false;
    let mut portal_prediction = false;
    let mut contact = Contact::default();
    let mut prior_landing = None;
    let new_pos = if spectator {
        // Spectators are not collision-checked at all (vanilla skips
        // `collide` for them), so the reported move is accepted as-is and the
        // solver never runs for them.
        state.entities.set_pos(slot, *position);
        state.entities.set_rot(slot, *yaw, *pitch);
        state.entities.set_ground(slot, *on_ground);
        *position
    } else if let Some(fixed) = mc_physics::resolve_collision_displacement(
        &sampler,
        mc_physics::Vec3::new(old[0], old[1], old[2]),
        mc_physics::Aabb { half_width, height },
        mc_physics::Vec3::new(displacement[0], displacement[1], displacement[2]),
        *on_ground,
        mc_physics::STEP_HEIGHT,
    ) {
        let terrain = [
            old[0] + fixed.delta.x,
            old[1] + fixed.delta.y,
            old[2] + fixed.delta.z,
        ];
        let fixed_pos =
            crate::tick::solid_contact::limit(state, slot, terrain, fixed.grounded, &sampler, None);
        let turn = sampler.probe.turn().map(std::cell::Cell::get);
        // A new pose can shrink the entire sweep below a pending head
        // contact. Revalidate its cell even on a negative broad phase.
        if turn.is_some() || state.contact_hazards_scratch.end_motion.entered(entity) {
            contact = Contact::along(state, slot, turn, fixed_pos);
        }
        body_clipped = contact.entry.is_none() && fixed_pos != terrain;
        let endpoint = fixed_pos;
        let fixed_pos = contact.entry.map_or(endpoint, |entry| entry.position);
        // Client movement can stop exactly at a surface without shortening
        // the server's sweep. For an ordinary descent, Y resolves at the old
        // footprint before horizontal motion, which can leave that surface
        // in the same packet. A grounded bit alone never proves contact.
        let grounded = if contact.entry.is_some() {
            // The combined body sweep can replace a raised terrain step
            // with a low slide. Only its actual first Y leg can have landed
            // before the gate; the step's remote floor is not proof.
            if let Some(turn) = turn
                && turn[1] < old[1]
                && fixed_pos[1] == turn[1]
            {
                let floor = [old[0], turn[1], old[2]];
                // At exact contact Y need not clip. Probe the old footprint
                // even if the client predicted that it was still airborne.
                if (!fixed.stepped && fixed.grounded) || supported(state, slot, floor) {
                    prior_landing = Some(floor);
                }
            }
            prior_landing.is_some()
        } else {
            (fixed.grounded && (!fixed.stepped || !body_clipped))
                || (*on_ground
                    && displacement[1] <= 0.0
                    && (supported(state, slot, fixed_pos)
                        || (!fixed.stepped
                            && fixed.delta.y < 0.0
                            && supported(state, slot, [old[0], fixed_pos[1], old[2]]))))
        };
        // Only the first sweep up to the gate can prove a landing.
        let fixed_pos = if let Some(entry) = &mut contact.entry {
            let unobstructed = !fixed.stepped
                && endpoint == terrain
                && endpoint
                    .iter()
                    .zip(position)
                    .all(|(a, b)| (a - b).abs() <= 0.001);
            portal_prediction = entry.settle(state, slot, endpoint, unobstructed);
            entry.position
        } else {
            fixed_pos
        };
        state.entities.set_pos(slot, fixed_pos);
        state.entities.set_rot(slot, *yaw, *pitch);
        state.entities.set_ground(slot, grounded);
        fixed_pos
    } else {
        // The solver refused the reported displacement: non-finite, past the
        // per-step collision budget, or a scan-budget overrun. Never accept it
        // (R6 G3): the server keeps the position it still holds, tells the
        // client to go back to it, and drops this move.
        state.entities.set_rot(slot, *yaw, *pitch);
        state.correct_position(*connection, old, *yaw, *pitch);
        return;
    };
    if !(contact.entry.is_some() && old == new_pos)
        && let Some(safe_position) =
            exceeds_air_time(state, entity, slot, old, new_pos, has_position)
    {
        state.entities.set_pos(slot, safe_position);
        state.entities.set_ground(slot, false);
        state.correct_position(*connection, safe_position, *yaw, *pitch);
        state.push_player(
            *connection,
            PlayerChange::Disconnect {
                reason: FLY_KICK_REASON.to_owned(),
            },
        );
        return;
    }
    crate::physical_defense::accepted_movement(
        state,
        slot,
        mth::length2(new_pos[0] - old[0], new_pos[2] - old[2]),
    );
    if state.entities.ground(slot) && mth::length2(new_pos[0] - old[0], new_pos[2] - old[2]) >= 0.1
    {
        crate::vibration::emit(
            state,
            new_pos,
            crate::vibration::GameEvent::Step,
            Some(entity),
        );
    }
    if let Some(player) = state.players.get_mut(&entity) {
        if new_pos != old
            || (has_position
                && *position == old
                && player.contact_prediction == Some(ContactPrediction::Deferred))
        {
            player.contact_prediction = None;
        }
        player.known_horizontal_movement_squared =
            (new_pos[0] - old[0]).powi(2) + (new_pos[2] - old[2]).powi(2);
        player.known_movement = [
            new_pos[0] - old[0],
            new_pos[1] - old[1],
            new_pos[2] - old[2],
        ];
    }
    let sneaking = state.entities.row(slot).appearance.shared_flags & SNEAKING_FLAG != 0;
    let swept_height = state.entities.body(slot).height;
    update_player_crouching(state, entity, slot, sneaking);
    if !spectator && contact.entry.is_none() && state.entities.body(slot).height > swept_height {
        // Standing up at the end of a low passage is the last leg, not a
        // taller sweep of the preceding path. Retain that path's heat.
        contact.entry = Contact::along(state, slot, Some(new_pos), new_pos).entry;
    }
    let (in_water, travel_exhaustion) =
        crate::statistics::movement(state, entity, slot, old, new_pos, *on_ground);
    if !portal_prediction
        && new_pos
            .iter()
            .zip(position)
            .any(|(actual, reported)| (actual - reported).abs() > 0.001)
    {
        let player = state.players.get_mut(&entity).expect("moving player");
        // Java predicts a different stride after every ACK. Keep clipping
        // every packet, but don't teleport on each step into a stationary
        // body. Bound the unsynced error by the mover's own footprint.
        if body_clipped
            && player.direction_held
            && player.contact_prediction.is_some()
            && displacement[1] == 0.0
            && distance_sq < half_width * half_width
        {
            player.contact_prediction = Some(ContactPrediction::Deferred);
        } else if !body_clipped
            || player.contact_prediction != Some(ContactPrediction::Synced(*position))
        {
            state.correct_position(*connection, new_pos, *yaw, *pitch);
            if body_clipped {
                state
                    .players
                    .get_mut(&entity)
                    .expect("moving player")
                    .contact_prediction = Some(ContactPrediction::Synced(*position));
            }
        }
    }
    // Charge only accepted movement, not a clipped client prediction.
    if let Some(player) = state.players.get_mut(&entity)
        && !player.creative()
        && !player.spectator()
    {
        let before = (player.vitals.food, player.vitals.saturation);
        player.vitals.add_exhaustion(travel_exhaustion);
        // An accepted horizontal move off a lip consumes no vertical step.
        // Server travel sees the new support once, after the entire batch.
        if was_grounded && new_pos[1] > old[1] && !on_ground {
            player
                .travel
                .jump(player.active_effects.level(EffectId::JumpBoost));
            player.vitals.add_exhaustion(if player.sprinting {
                mc_survival::SPRINT_JUMP_EXHAUSTION
            } else {
                mc_survival::JUMP_EXHAUSTION
            });
        }
        if before != (player.vitals.food, player.vitals.saturation) {
            let health = player.health_change();
            state.push_player(*connection, health);
        }
    }
    // Landing uses authoritative support; flowing/contained water cancels falls.
    let landing = prior_landing.unwrap_or(new_pos);
    let in_water = prior_landing.map_or(in_water, |[x, y, z]| {
        crate::fluids::water_at_point(state, [x, y + 0.01, z])
    });
    let feet = landing.map(|v| v.floor() as i32);
    let cushioned = state
        .world
        .block_at(feet[0], feet[1], feet[2])
        .is_some_and(|id| {
            in_water
                || state
                    .registry
                    .blocks
                    .by_id(mc_world::BlockStateId(id))
                    .is_some_and(|block| crate::statistics::climbable(state, block.block.raw_id))
        });
    if state.entities.ground(slot) && !cushioned {
        let distance = state.players.get(&entity).map_or(0.0, |player| {
            player.fall_distance + (old[1] - new_pos[1]).max(0.0)
        });
        if let Some(mut intent) = crate::farming::trample_intent(state, entity, landing, distance) {
            intent.seq = state.next_seq(entity);
            intents.push(intent);
        }
    }
    let grounded = state.entities.ground(slot);
    let stalagmite = grounded && crate::mob_fall::stalagmite_at(state, landing);
    let landing_factors = if grounded {
        state
            .world
            .block_at(feet[0], (landing[1] - 0.01).floor() as i32, feet[2])
            .and_then(|id| state.registry.blocks.by_id(mc_world::BlockStateId(id)))
            .map_or((1.0, 1.0), |block| match block.block.id.path() {
                "hay_block" | "honey_block" => (1.0, 0.2),
                "slime_block" if !sneaking => (1.0, 0.0),
                // A bed shortens the fall before the safe distance is subtracted.
                name if name.ends_with("_bed") => (0.5, 1.0),
                _ => (1.0, 1.0),
            })
    } else {
        (1.0, 1.0)
    };
    let damage = state.players.get_mut(&entity).map_or(0.0, |player| {
        let dy = new_pos[1] - old[1];
        if fall_flying && has_position && dy > -0.5 {
            player.fall_distance = 0.0;
        }
        player.fall_with_stalagmite(dy, grounded, cushioned, stalagmite, landing_factors)
    });
    if damage > 0.0 {
        let mut seq = state.next_seq(entity);
        if state
            .contact_hazards_scratch
            .end_motion
            .reserve_before_fall(entity, &contact, seq)
        {
            seq = state.next_seq(entity);
        }
        intents.push(Intent {
            actor: entity,
            seq,
            kind: IntentKind::DamageEntity {
                target: entity,
                amount: damage,
                kind: if stalagmite {
                    mc_survival::DamageKind::Stalagmite
                } else {
                    mc_survival::DamageKind::Fall
                },
                source: None,
            },
            footprint: Footprint {
                entity_reads: vec![entity],
                entity_writes: vec![entity],
                ..Default::default()
            },
        });
    }
    if contact.heat != 0 || contact.entry.is_some() {
        state
            .contact_hazards_scratch
            .end_motion
            .accept(entity, contact);
    }
    if grounded {
        crate::tick::elytra::land(state, entity);
    } else {
        crate::tick::elytra::refresh(state, entity);
    }
}

pub(in crate::tick) fn sneak(
    state: &mut TickState,
    (connection, sneaking): (&ConnectionId, &bool),
) {
    let Some(entity) = state.connections.by_connection.get(connection).copied() else {
        return;
    };
    let Some(slot) = state.entities.slot_of(entity) else {
        return;
    };
    if *sneaking {
        super::super::spectator::stop(state, entity);
        crate::mounts::dismount(state, entity);
    }
    update_player_crouching(state, entity, slot, *sneaking);
}

pub(in crate::tick) fn vehicle_input(
    state: &mut TickState,
    (connection, flags): (&ConnectionId, &u8),
) {
    let Some(entity) = state.connections.entity_of(*connection) else {
        return;
    };
    crate::mounts::input(state, entity, *flags);
    // PlayerInput sends the four direction bits on foot too. Release can
    // be the last packet with new information: don't wait for another move.
    let Some(player) = state.players.get_mut(&entity) else {
        return;
    };
    player.direction_held = flags & 0x0f != 0;
    if !player.direction_held
        && player.contact_prediction.take() == Some(ContactPrediction::Deferred)
        && crate::mounts::vehicle(state, entity).is_none()
        && let Some(slot) = state.entities.slot_of(entity)
    {
        let [yaw, pitch, _] = state.entities.rot(slot);
        state.correct_position(*connection, state.entities.pos(slot), yaw, pitch);
    }
}

pub(in crate::tick) fn move_vehicle(
    state: &mut TickState,
    (connection, position, yaw, pitch, on_ground): (&ConnectionId, &[f64; 3], &f32, &f32, &bool),
) {
    crate::mounts::move_vehicle(state, *connection, *position, *yaw, *pitch, *on_ground);
}

pub(in crate::tick) fn sprint(
    state: &mut TickState,
    (connection, sprinting): (&ConnectionId, &bool),
) {
    if let Some(entity) = state.connections.entity_of(*connection)
        && state.entities.slot_of(entity).is_some()
        && let Some(player) = state.players.get_mut(&entity)
        && player.sprinting != *sprinting
    {
        player.sprinting = *sprinting;
        player.attribute_equipment = None;
    }
}

pub(in crate::tick) fn leave_bed(state: &mut TickState, connection: &ConnectionId) {
    if let Some(entity) = state.connections.by_connection.get(connection).copied() {
        crate::sleep::wake(state, entity);
    }
}
