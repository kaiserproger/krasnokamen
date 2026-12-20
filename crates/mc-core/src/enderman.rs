//! Enderman stare anger and safe, dry-ground teleportation. Anger is retained
//! by the existing special-mob NBT/checkpoint image; every mutation is journaled.
use crate::boundary::{BlockPos, EntityEvent, MiningEffect};
use crate::entities::{ColdRow, EntityKind, EntitySlot};
use crate::intent::DamageSource;
use crate::natural_spawn::Rng;
use crate::special_mobs::Retained;
use crate::tick::{DamagePiece, TickState};
use mc_data::entity_data_value::EntityDataValue;
use mc_domain::EntityId;
use mc_physics::BlockMaterial;
use mc_physics::mth::{self, floor_i32};
use mc_survival::DamageKind;
use mc_world::BlockStateId;

static ENDERMAN_TYPE: std::sync::LazyLock<Option<u32>> =
    std::sync::LazyLock::new(|| crate::piglin::type_id_of("minecraft:enderman"));

const DATA_CREEPY: u8 = 17;
const DATA_STARED_AT: u8 = 18;
const TELEPORT_STATUS: i8 = 46;
const TELEPORT_LEVEL_EVENT: i32 = 2018;
const STARED_ACQUIRE_TICKS: u8 = 4;

/// Runtime-only stare progress for one enderman. Vanilla keeps the pending
/// target out of the mob's committed target until the reduced goal delay
/// elapses; keeping that progress transient avoids a retained image each tick.
#[derive(Debug, Clone, Copy)]
pub(crate) struct PendingStare {
    player: EntityId,
    ticks: u8,
}

/// Last successful enderman transfer between publication drains. Vanilla
/// broadcasts status 46 immediately and resolves the world event and both
/// sounds at the destination; replacing an earlier same-entity cue keeps a
/// directly driven transfer from duplicating cues into the next tick output.
#[derive(Debug)]
pub(crate) struct TeleportCue {
    entity: EntityId,
    status: EntityEvent,
    sound: Option<EntityEvent>,
    effect: Option<MiningEffect>,
}

pub(crate) fn is_enderman(body: &crate::entities::Body) -> bool {
    matches!(body.kind, EntityKind::Mob { type_id } if Some(type_id) == *ENDERMAN_TYPE)
}

/// Rebuild the persistent anger flag and drop the transient stared-at flag
/// when a retained enderman is loaded from a checkpoint or WAL replay.
pub(crate) fn restore(state: &mut TickState, slot: EntitySlot) {
    if !is_enderman(state.entities.body(slot)) {
        return;
    }
    let angry = matches!(
        state.entities.row(slot).special_mob.as_deref(),
        Some(Retained::Enderman { .. })
    );
    for (index, value) in [(DATA_CREEPY, angry), (DATA_STARED_AT, false)] {
        let current = state
            .entities
            .row(slot)
            .appearance
            .extra
            .iter()
            .find(|(at, _)| *at == index)
            .and_then(|(_, old)| match old {
                EntityDataValue::Boolean(flag) => Some(*flag),
                _ => None,
            });
        if current != Some(value) && (value || current == Some(true)) {
            crate::special_mobs::metadata(state, slot, index, EntityDataValue::Boolean(value));
        }
    }
}

/// Cheap row gate shared by [`target`] and the tick's row preparation: only
/// rows retaining enderman anger carry a target.
pub(crate) fn needs_state(row: &ColdRow) -> bool {
    matches!(row.special_mob.as_deref(), Some(Retained::Enderman { .. }))
}

pub(crate) fn target(state: &TickState, slot: EntitySlot) -> Option<EntityId> {
    let row = state.entities.row(slot);
    if !needs_state(row) {
        return None;
    }
    let Some(&Retained::Enderman { target, until }) = row.special_mob.as_deref() else {
        return None;
    };
    if until <= state.tick {
        return None;
    }
    let target = state.entities.slot_of_uuid(target)?;
    let body = state.entities.body(target);
    (body.alive
        && state.players.get(&body.id).is_some_and(|p| {
            !p.creative() && !p.spectator() && !state.session_locked(p.connection)
        }))
    .then_some(body.id)
}

fn set_metadata_flag(state: &mut TickState, slot: EntitySlot, index: u8, value: bool) -> bool {
    let current = state
        .entities
        .row(slot)
        .appearance
        .extra
        .iter()
        .find(|(at, _)| *at == index)
        .is_some_and(|(_, old)| matches!(old, EntityDataValue::Boolean(true)));
    if current == value {
        return false;
    }
    crate::special_mobs::metadata(state, slot, index, EntityDataValue::Boolean(value));
    true
}

fn anger(state: &mut TickState, slot: EntitySlot, player: EntityId) {
    let Some(player) = state.entities.slot_of(player) else {
        return;
    };
    let target = state.entities.row(player).uuid;
    let id = state.entities.body(slot).id;
    state
        .entities
        .row_mut(slot)
        .set_special_mob(Retained::Enderman {
            target,
            until: state.tick + 600,
        });
    set_metadata_flag(state, slot, DATA_CREEPY, true);
    state.appearance_changed.push(id);
}

pub(crate) fn hurt(state: &mut TickState, slot: EntitySlot, piece: &DamagePiece) {
    if is_enderman(state.entities.body(slot))
        && let Some(
            DamageSource::Melee { attacker, .. }
            | DamageSource::Mace { attacker, .. }
            | DamageSource::Sweep { attacker, .. },
        ) = piece.source
        && state.players.contains_key(&attacker)
    {
        anger(state, slot, attacker);
    }
}

pub(crate) fn damage_allowed(state: &mut TickState, slot: EntitySlot, piece: &DamagePiece) -> bool {
    if is_enderman(state.entities.body(slot)) && piece.kind == DamageKind::Projectile {
        teleport(state, slot);
        return false;
    }
    true
}

pub(crate) fn projectile_hit(state: &mut TickState, id: EntityId) -> bool {
    let Some(slot) = state.entities.slot_of(id) else {
        return false;
    };
    if !is_enderman(state.entities.body(slot)) {
        return false;
    }
    teleport(state, slot);
    true
}

fn pack_clamped_delta(dest: [i32; 3], origin: [i32; 3]) -> i32 {
    let component = |axis: usize| {
        ((i64::from(dest[axis]) - i64::from(origin[axis])).clamp(-127, 127) + 127) as i32
    };
    ((component(0) & 255) << 16) | ((component(1) & 255) << 8) | (component(2) & 255)
}

#[allow(clippy::too_many_arguments)]
fn find_landing(
    state: &TickState,
    pos: [f64; 3],
    width: f64,
    height: f64,
    x: i32,
    z: i32,
    top: i32,
    excluded_support: Option<&[i32]>,
) -> Option<[f64; 3]> {
    for y in (floor_i32(pos[1]) - 32..=top).rev() {
        let at = [f64::from(x) + 0.5, f64::from(y), f64::from(z) + 0.5];
        if at
            .iter()
            .zip(pos)
            .map(|(a, b)| (a - b).powi(2))
            .sum::<f64>()
            > 32.0 * 32.0
        {
            continue;
        }
        let solid = state.world.block_at(x, y - 1, z).is_some_and(|block| {
            state.registry.materials.classify(block) == BlockMaterial::Solid
                && state.registry.collision_boxes[block as usize]
                    .iter()
                    .any(|b| b.as_blocks() == [0.0, 0.0, 0.0, 1.0, 1.0, 1.0])
                && excluded_support.is_none_or(|excluded| {
                    state
                        .registry
                        .blocks
                        .by_id(BlockStateId(block))
                        .is_none_or(|block_state| !excluded.contains(&block_state.block.raw_id))
                })
        });
        if !solid {
            continue;
        }
        let clear = (floor_i32(at[0] - width)..=floor_i32(at[0] + width)).all(|bx| {
            (floor_i32(at[2] - width)..=floor_i32(at[2] + width)).all(|bz| {
                (y..=floor_i32(at[1] + height - 1.0e-6)).all(|by| {
                    state.world.block_at(bx, by, bz).is_some_and(|block| {
                        state.registry.collision_boxes[block as usize].is_empty()
                            && crate::fluids::contained(state, block).is_none()
                    })
                })
            })
        });
        if clear {
            return Some(at);
        }
    }
    None
}

fn commit_teleport(
    state: &mut TickState,
    slot: EntitySlot,
    origin: [f64; 3],
    dest: [f64; 3],
    id: EntityId,
) {
    state.entities.set_pos(slot, dest);
    state.entities.set_vel(slot, [0.0; 3]);
    state.entities.set_ground(slot, true);
    state.appearance_changed.push(id);
    let sound = crate::tick::entity_sound_event(
        state,
        slot,
        5,
        mc_data::builtin_sounds_26_3::ENTITY_ENDERMAN_TELEPORT,
        1.0,
        1.0,
    );
    let effect = sound.map(|_| {
        let origin = origin.map(floor_i32);
        let dest_block = dest.map(floor_i32);
        MiningEffect {
            position: BlockPos {
                x: origin[0],
                y: origin[1],
                z: origin[2],
            },
            event: TELEPORT_LEVEL_EVENT,
            data: pack_clamped_delta(dest_block, origin),
            except: None,
        }
    });
    let cue = TeleportCue {
        entity: id,
        status: EntityEvent::Status {
            entity: id,
            event: TELEPORT_STATUS,
        },
        sound,
        effect,
    };
    if let Some(existing) = state
        .hostile
        .enderman_cues
        .iter_mut()
        .find(|pending| pending.entity == id)
    {
        *existing = cue;
    } else {
        state.hostile.enderman_cues.push(cue);
    }
}

pub(crate) fn teleport(state: &mut TickState, slot: EntitySlot) -> bool {
    let pos = state.entities.pos(slot);
    let body = state.entities.body(slot);
    let (width, height, id) = (body.half_width, body.height, body.id);
    let found = {
        let excluded_support = state.registry.tags.raw_ids(
            mc_data::tags::BLOCK_REGISTRY,
            mc_data::tags::ENDERMAN_DOES_NOT_TELEPORT_TO,
        );
        let mut rng = Rng(state.tick ^ id.0 as u64 ^ state.world.seed() as u64);
        let mut found = None;
        for _ in 0..64 {
            let x = floor_i32(pos[0]) + (rng.next() % 63) as i32 - 31;
            let z = floor_i32(pos[2]) + (rng.next() % 63) as i32 - 31;
            let top = floor_i32(pos[1]) + (rng.next() % 32) as i32;
            if let Some(at) = find_landing(state, pos, width, height, x, z, top, excluded_support) {
                found = Some(at);
                break;
            }
        }
        found
    };
    if let Some(at) = found {
        commit_teleport(state, slot, pos, at, id);
        true
    } else {
        false
    }
}

fn gaze_teleport_attempt(state: &mut TickState, slot: EntitySlot) -> bool {
    let pos = state.entities.pos(slot);
    let body = state.entities.body(slot);
    let (width, height, id) = (body.half_width, body.height, body.id);
    let found = {
        let excluded_support = state.registry.tags.raw_ids(
            mc_data::tags::BLOCK_REGISTRY,
            mc_data::tags::ENDERMAN_DOES_NOT_TELEPORT_TO,
        );
        let mut rng = Rng(state.tick ^ id.0 as u64 ^ state.world.seed() as u64);
        let x = floor_i32(pos[0]) + (rng.next() % 63) as i32 - 31;
        let z = floor_i32(pos[2]) + (rng.next() % 63) as i32 - 31;
        let top = floor_i32(pos[1]) + (rng.next() % 32) as i32;
        find_landing(state, pos, width, height, x, z, top, excluded_support)
    };
    if let Some(at) = found {
        commit_teleport(state, slot, pos, at, id);
        true
    } else {
        false
    }
}

pub(crate) fn drain_teleport_cues(
    state: &mut TickState,
    events: &mut Vec<EntityEvent>,
    effects: &mut Vec<MiningEffect>,
) {
    let cues = std::mem::take(&mut state.hostile.enderman_cues);
    for cue in cues {
        events.push(cue.status);
        if let Some(sound) = cue.sound {
            events.push(sound);
            events.push(sound);
        }
        if let Some(effect) = cue.effect {
            effects.push(effect);
        }
    }
}

fn looking(state: &TickState, slot: EntitySlot, player: EntityId) -> bool {
    let Some(player_slot) = state.entities.slot_of(player) else {
        return false;
    };
    let Some(player_state) = state.players.get(&player) else {
        return false;
    };
    if player_state.creative()
        || player_state.spectator()
        || state.session_locked(player_state.connection)
    {
        return false;
    }
    let helmet = &player_state.inventory.slots[39];
    if !helmet.is_empty()
        && state
            .registry
            .items
            .name_of(helmet.item_id)
            .is_some_and(|name| name.path() == "carved_pumpkin")
    {
        return false;
    }
    let pos = state.entities.pos(slot);
    let head = [
        pos[0],
        pos[1] + state.entities.body(slot).height * 0.9,
        pos[2],
    ];
    let pos = state.entities.pos(player_slot);
    let eye = [pos[0], pos[1] + 1.62, pos[2]];
    let delta: [f64; 3] = std::array::from_fn(|axis| head[axis] - eye[axis]);
    let distance = delta.iter().map(|v| v * v).sum::<f64>().sqrt();
    if !(0.01..=64.0).contains(&distance) {
        return false;
    }
    let [yaw, pitch, _] = state.entities.rot(player_slot);
    let (yaw, pitch) = (f64::from(yaw).to_radians(), f64::from(pitch).to_radians());
    let look = [
        -f64::from(mth::sin(yaw)) * f64::from(mth::cos(pitch)),
        -f64::from(mth::sin(pitch)),
        f64::from(mth::cos(yaw)) * f64::from(mth::cos(pitch)),
    ];
    delta.iter().zip(look).map(|(a, b)| a * b).sum::<f64>() / distance > 1.0 - 0.025 / distance
        && crate::hostile::sight_clear(state, eye, head)
}

fn within_four_blocks(state: &TickState, slot: EntitySlot, player: EntityId) -> bool {
    let Some(player_slot) = state.entities.slot_of(player) else {
        return false;
    };
    let mob = state.entities.pos(slot);
    let pos = state.entities.pos(player_slot);
    mob.iter()
        .zip(pos)
        .map(|(a, b)| (a - b).powi(2))
        .sum::<f64>()
        < 16.0
}

pub(crate) fn tick(state: &mut TickState) {
    let endermen: Vec<_> = ENDERMAN_TYPE
        .iter()
        .flat_map(|&type_id| state.entities.mob_slots(type_id))
        .collect();
    for slot in endermen {
        let body = state.entities.body(slot);
        let id = body.id;
        if !body.alive {
            state.hostile.enderman_gaze.remove(&id);
            continue;
        }
        let pos = state.entities.pos(slot);
        if !state.world.is_active(
            floor_i32(pos[0]).div_euclid(16),
            floor_i32(pos[2]).div_euclid(16),
        ) {
            continue;
        }
        // The water damage itself is the generic `hurt_by_water` capability
        // (`contact_hazards::hurt_by_water`); escaping it is enderman-only.
        if crate::conduit::wet(state, pos)
            || crate::conduit::water(state, [pos[0], pos[1] + body.height * 0.5, pos[2]])
        {
            teleport(state, slot);
        }
        if state.entities.row(slot).controls.no_ai {
            let had_pending = state.hostile.enderman_gaze.remove(&id).is_some();
            if had_pending && set_metadata_flag(state, slot, DATA_STARED_AT, false) {
                state.appearance_changed.push(id);
            }
            continue;
        }
        if let Some(player) = target(state, slot) {
            state.hostile.enderman_gaze.remove(&id);
            // EndermanLookForPlayerGoal ticks on the alternating AI decision
            // phase; within four blocks a continuously stared enderman makes
            // one protected teleport attempt, not a 64-column search.
            if ((state.tick.wrapping_add(id.0 as u64)) & 1) == 0
                && looking(state, slot, player)
                && within_four_blocks(state, slot, player)
            {
                gaze_teleport_attempt(state, slot);
            }
            continue;
        }
        if matches!(
            state.entities.row(slot).special_mob.as_deref(),
            Some(Retained::Enderman { .. })
        ) {
            state.entities.row_mut(slot).special_mob = None;
            set_metadata_flag(state, slot, DATA_CREEPY, false);
            set_metadata_flag(state, slot, DATA_STARED_AT, false);
            state.appearance_changed.push(id);
        }
        let pending = state.hostile.enderman_gaze.get(&id).copied();
        if let Some(pending) = pending {
            if looking(state, slot, pending.player) {
                if pending.ticks.saturating_add(1) >= STARED_ACQUIRE_TICKS {
                    state.hostile.enderman_gaze.remove(&id);
                    anger(state, slot, pending.player);
                } else {
                    state.hostile.enderman_gaze.insert(
                        id,
                        PendingStare {
                            player: pending.player,
                            ticks: pending.ticks.saturating_add(1),
                        },
                    );
                }
                continue;
            }
            state.hostile.enderman_gaze.remove(&id);
            if set_metadata_flag(state, slot, DATA_STARED_AT, false) {
                state.appearance_changed.push(id);
            }
        }
        let player = state
            .players
            .keys()
            .copied()
            .filter(|player| looking(state, slot, *player))
            .min_by_key(|player| player.0);
        if let Some(player) = player {
            state
                .hostile
                .enderman_gaze
                .insert(id, PendingStare { player, ticks: 1 });
            if set_metadata_flag(state, slot, DATA_STARED_AT, true) {
                state.appearance_changed.push(id);
            }
        } else if set_metadata_flag(state, slot, DATA_STARED_AT, false) {
            // A restored appearance may still carry the transient flag.
            state.appearance_changed.push(id);
        }
    }
}
