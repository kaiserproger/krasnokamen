//! Beds, vanilla `BedBlock.useWithoutItem` + `Player.startSleepInBed`: a
//! player lies down in a free bed at night (or in a thunderstorm) with no
//! monster near. A valid bed also sets respawn during daytime. Once the
//! configured quorum has slept long enough, the night is skipped and rain
//! clears. Waking and respawning share the bed's safe-exit search.

mod cat;

use std::sync::Arc;

use crate::boundary::{BlockPos, PlayerChange};
use crate::commands::Weather;
use crate::tick::TickState;
use mc_data::entity_data_value::EntityDataValue;
use mc_data::entity_types::MobCategory;
use mc_domain::{ConnectionId, EntityId};

/// Vanilla `Pose.SLEEPING` ordinal.
const SLEEPING_POSE: u8 = 2;
/// `LivingEntity.SLEEPING_POS_ID` entity data index; the edge's
/// `mc_protocol` `LIVING_ENTITY_DATA_SLEEPING_POS_INDEX` is the wire evidence.
pub const SLEEPING_POS_DATA_INDEX: u8 = 14;
/// Ticks a player must have slept before the night may be skipped.
pub(crate) const SLEEP_TICKS: u32 = 100;
/// Day times (ticks into the day) at which beds work (vanilla `BedRule`).
const NIGHT: std::ops::Range<i64> = 12_542..23_460;
/// Monsters this close to a bed keep its sleeper awake.
const MONSTER_RANGE: [f64; 2] = [8.0, 5.0];
/// Vanilla bed height above its block's floor, and the sleeper's offset in it.
const BED_TOP: f64 = 0.5625;
const SLEEPER_HEIGHT: f64 = 0.6875;

/// A player lying in a bed.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sleeper {
    /// Head cell of the bed.
    pub bed: BlockPos,
    /// Ticks slept so far, capped at [`SLEEP_TICKS`].
    pub ticks: u32,
    /// Health when lying down: a hit wakes the sleeper.
    health: f32,
}

/// Whether the clock or the weather allows sleeping.
pub(crate) fn can_sleep_now(state: &TickState) -> bool {
    NIGHT.contains(&state.day_time.rem_euclid(24_000)) || state.weather.0 == Weather::Thunder
}

fn say(state: &mut TickState, connection: ConnectionId, message: &str) {
    state.push_player(
        connection,
        PlayerChange::Chat {
            message: message.to_owned(),
        },
    );
}

/// Whether `pos` holds a bed block.
fn is_bed(state: &TickState, pos: BlockPos) -> bool {
    state
        .world
        .block_at(pos.x, pos.y, pos.z)
        .and_then(|current| state.registry.blocks.by_id(mc_world::BlockStateId(current)))
        .is_some_and(|block| block.block.id.path().ends_with("_bed"))
}

/// A monster whose box meets the box around `bed` that keeps sleepers up.
/// Vanilla exempts slimes/magma cubes entirely and zombified piglins unless
/// angered by a player; endermen still block sleep.
fn monster_near(state: &TickState, bed: BlockPos, sleeper: EntityId) -> bool {
    let centre = [f64::from(bed.x) + 0.5, f64::from(bed.z) + 0.5];
    let floor = f64::from(bed.y);
    state.entities.slots().any(|slot| {
        let row = state.entities.body(slot);
        if !row.alive || crate::natural_spawn::category_of(state, slot) != MobCategory::Monster {
            return false;
        }
        if mob_exempt_from_bed_check(state, slot, sleeper) {
            return false;
        }
        let at = state.entities.pos(slot);
        (at[0] - centre[0]).abs() < MONSTER_RANGE[0] + row.half_width
            && (at[2] - centre[1]).abs() < MONSTER_RANGE[0] + row.half_width
            && at[1] + row.height > floor - MONSTER_RANGE[1]
            && at[1] < floor + MONSTER_RANGE[1]
    })
}

/// Vanilla BedBlock monster exceptions: slimes and magma cubes never block
/// sleep; zombified piglins block only while hostile to a player.
fn mob_exempt_from_bed_check(
    state: &TickState,
    slot: crate::entities::EntitySlot,
    sleeper: EntityId,
) -> bool {
    let crate::entities::EntityKind::Mob { type_id } = state.entities.body(slot).kind else {
        return false;
    };
    let Some(blueprint) = state.registry.blueprint(type_id) else {
        return false;
    };
    match blueprint.name.as_str() {
        "minecraft:slime" | "minecraft:magma_cube" => true,
        "minecraft:zombified_piglin" => !crate::piglin::anger::angry_at(state, slot, sleeper),
        _ => false,
    }
}

/// Publish the sleeping position (and pose) of `entity`.
fn set_lying(state: &mut TickState, entity: EntityId, bed: Option<BlockPos>) {
    let Some(slot) = state.entities.slot_of_any(entity) else {
        return;
    };
    // Vanilla `LivingEntity#getDefaultDimensions`: the sleeping pose's square
    // body while lying, the player contract body after waking.
    let (half_width, height) =
        mc_blueprint::living_dimensions(mc_blueprint::PLAYER_TYPE_NAME, false, bed.is_some());
    state.entities.set_half_width(slot, half_width);
    state.entities.body_mut(slot).height = height;
    let row = state.entities.row_mut(slot);
    let appearance = Arc::make_mut(&mut row.appearance);
    appearance.pose = if bed.is_some() { SLEEPING_POSE } else { 0 };
    if bed.is_some() {
        appearance.shared_flags &= !crate::tick::SNEAKING_FLAG;
    }
    let value = EntityDataValue::OptionalBlockPos(bed.map(|bed| [bed.x, bed.y, bed.z]));
    match appearance
        .extra
        .iter_mut()
        .find(|(index, _)| *index == SLEEPING_POS_DATA_INDEX)
    {
        Some(entry) => entry.1 = value,
        None => appearance.extra.push((SLEEPING_POS_DATA_INDEX, value)),
    }
    state.appearance_changed.push(entity);
}

/// A hand use of the block at `clicked`. `false` when it is not a bed;
/// otherwise the use is consumed: the player lies down or is told why not.
pub(crate) fn use_bed(
    state: &mut TickState,
    entity: EntityId,
    connection: ConnectionId,
    clicked: BlockPos,
) -> bool {
    let Some(current) = state.world.block_at(clicked.x, clicked.y, clicked.z) else {
        return false;
    };
    if !is_bed(state, clicked) {
        return false;
    }
    // Either half sleeps in the head cell.
    let Some((other, head)) = mc_placement::other_half(&state.registry.blocks, clicked, current)
    else {
        return false;
    };
    let Some(player) = state.players.get(&entity) else {
        return true;
    };
    if player.spectator() || state.sleepers.contains_key(&entity) {
        return true;
    }
    let creative = player.creative();
    let Some(slot) = state.entities.slot_of(entity) else {
        return true;
    };
    // Vanilla BedBlock.useWithoutItem: an occupied bed only wakes the villager
    // asleep in it; the player is not put to bed on that click.
    if is_bed(state, head) && crate::villager::brain::kick_out_of_bed(state, head) {
        return true;
    }
    if !is_bed(state, head) || state.sleepers.values().any(|other| other.bed == head) {
        say(state, connection, "This bed is occupied");
        return true;
    }
    let [yaw, _, _] = state.entities.rot(slot);
    // Vanilla ServerPlayer.isReachableBedBlock: within 3/2/3 blocks of either
    // half's bottom centre. Packet reach (4.5+1) can target farther beds.
    if !creative {
        let at = state.entities.pos(slot);
        let near_half = |half: BlockPos| {
            (f64::from(half.x) + 0.5 - at[0]).abs() <= 3.0
                && (f64::from(half.y) - at[1]).abs() <= 2.0
                && (f64::from(half.z) + 0.5 - at[2]).abs() <= 3.0
        };
        if !near_half(clicked) && !near_half(other) {
            say(state, connection, "You are too far away");
            return true;
        }
    }
    // Vanilla tests the block above each bed half for suffocation, not
    // whether a wake-up position exists around the bed.
    if [clicked, other].into_iter().any(|half| {
        state
            .world
            .block_at(half.x, half.y + 1, half.z)
            .and_then(|id| state.registry.light.suffocating(id))
            != Some(false)
    }) {
        say(state, connection, "This bed is obstructed");
        return true;
    }
    if let Some(player) = state.players.get_mut(&entity) {
        player.respawn_point = Some([head.x, head.y, head.z]);
        player.respawn_dimension = state.dimension;
        player.respawn_forced = false;
        player.respawn_yaw = yaw;
        player.respawn_pitch = 0.0;
    }
    if !can_sleep_now(state) {
        say(state, connection, "You can sleep only at night");
        return true;
    }
    if !creative && monster_near(state, head, entity) {
        say(
            state,
            connection,
            "You may not rest now; there are monsters nearby",
        );
        return true;
    }
    let lying = [
        f64::from(head.x) + 0.5,
        f64::from(head.y) + SLEEPER_HEIGHT,
        f64::from(head.z) + 0.5,
    ];
    let [yaw, pitch, _] = state.entities.rot(slot);
    let health = state.entities.row(slot).health;
    state.entities.set_pos(slot, lying);
    state.entities.set_vel(slot, [0.0; 3]);
    state.sleepers.insert(
        entity,
        Sleeper {
            bed: head,
            ticks: 0,
            health,
        },
    );
    if let Some(player) = state.players.get_mut(&entity) {
        // The spawn was set even if sleeping would have been refused above.
        player
            .statistics
            .increment_custom(mc_data::statistics::CustomStat::SleepInBed, 1);
        player
            .statistics
            .set_custom(mc_data::statistics::CustomStat::TimeSinceRest, 0);
    }
    set_lying(state, entity, Some(head));
    crate::advancements::trigger(
        state,
        entity,
        "minecraft:slept_in_bed",
        serde_json::json!({}),
    );
    state.correct_position(connection, lying, yaw, pitch);
    true
}

/// Get `entity` out of its bed (leave-bed command, morning, hit, death).
pub(crate) fn wake(state: &mut TickState, entity: EntityId) {
    if let Some(sleeper) = state.sleepers.remove(&entity) {
        cat::wake(state, entity, sleeper.ticks);
        if let Some(slot) = state.entities.slot_of(entity) {
            let [yaw, pitch, _] = state.entities.rot(slot);
            if let Some(exit) = bed_exit(state, sleeper.bed, yaw) {
                state.entities.set_pos(slot, exit);
                state.entities.set_vel(slot, [0.0; 3]);
                if let Some(connection) = state.connections.entity_connection(entity) {
                    state.correct_position(connection, exit, yaw, pitch);
                }
            } else if is_bed(state, sleeper.bed) {
                // Vanilla falls back above the bed when no stand-up position exists.
                let above = [
                    f64::from(sleeper.bed.x) + 0.5,
                    f64::from(sleeper.bed.y) + 1.0 + 0.1,
                    f64::from(sleeper.bed.z) + 0.5,
                ];
                state.entities.set_pos(slot, above);
                state.entities.set_vel(slot, [0.0; 3]);
                if let Some(connection) = state.connections.entity_connection(entity) {
                    state.correct_position(connection, above, yaw, pitch);
                }
            }
        }
        set_lying(state, entity, None);
    }
}

/// Vanilla `LivingEntity#startSleeping` / `stopSleeping` set the bed block's
/// `occupied` property while a sleeper lies in it. Solaris derives occupancy
/// from its sleepers, so one pass per tick mirrors it: a player in
/// [`TickState::sleepers`] and a resident whose brain set `sleeping` both own
/// their bed's cell, and a bed that lost its sleeper is cleared again. Doing it
/// here covers every wake path (leave-bed, morning, hit, death, resident
/// reassignment, dimension travel), not just [`wake`]. The tick calls it after
/// `state.merge` and before the block phase, so an accepted write to a bed this
/// tick (a break or a replace) wins over the mirror, and the mirror's own write
/// still lands in this tick's block phase. A bed whose durable `occupied=true`
/// no sleeper here owns (a property a mid-sleep checkpoint persisted across a
/// restart) enters `occupied_beds` through [`seed_occupied_beds`] on every
/// hydration pass, so this same pass clears it.
pub(crate) fn mirror_occupied_beds(state: &mut TickState) {
    let dimension = state.dimension.name();
    let previous = std::mem::take(&mut state.occupied_beds);
    let mut wanted: rustc_hash::FxHashSet<BlockPos> =
        state.sleepers.values().map(|sleeper| sleeper.bed).collect();
    for ids in state.entities.villager_chunks().values() {
        for &id in ids {
            let Some(slot) = state.entities.slot_of_any(id) else {
                continue;
            };
            let row = state.entities.row(slot);
            let Some(resident) = row.villager.as_ref() else {
                continue;
            };
            if resident.sleeping
                && resident.home_dimension == dimension
                && let Some(home) = resident.home
            {
                wanted.insert(home);
            }
        }
    }
    // No sleeper and no occupied cell: nothing to compare, and the per-tick pass must not build
    // the written-cell set for every dimension on every tick (review wave2-8 m8).
    if previous.is_empty() && wanted.is_empty() {
        return;
    }
    // One set for the pass: an accepted write to any cell this tick wins.
    let written: rustc_hash::FxHashSet<BlockPos> = state
        .merge_block_writes
        .iter()
        .map(|(pos, _)| *pos)
        .collect();
    for bed in previous.difference(&wanted) {
        set_bed_occupied(state, *bed, false, &written);
    }
    for bed in &wanted {
        set_bed_occupied(state, *bed, true, &written);
    }
    state.occupied_beds = wanted;
}

/// Collect the head cell of every bed a hydration pass finds with
/// `occupied=true`.
///
/// Sleepers and a resident's `sleeping` flag are runtime state, so a
/// checkpoint written mid-sleep can outlive the process that owns the
/// durable property (a crash or a stop before the next tick). Seeding
/// [`TickState::occupied_beds`] with these cells lets the next
/// [`mirror_occupied_beds`] pass clear the ones no sleeper wants, exactly as
/// it clears a bed whose sleeper woke; a persisted sleeping resident keeps its
/// bed because the mirror counts it as wanted.
///
/// The seed names the **head** cell for either half, because that is the key
/// the mirror keeps ([`Sleeper::bed`] and a resident's `home`). Seeding both
/// halves would put the foot in `previous` while `wanted` names only the head,
/// so every hydration of a sleeping player's chunk would clear both halves and
/// set them again (four block changes to clients and the WAL), and a bed
/// straddling a chunk boundary could be double-counted. Hydration itself runs
/// on every storage-revision bump (`ChunkWorld::bump_storage_revision`), not
/// only when the chunk becomes resident, so this must agree with the mirror's
/// keys exactly.
pub(crate) fn seed_occupied_beds(
    state: &TickState,
    pos: mc_world::ChunkPos,
    chunk: &mc_world::Chunk,
    out: &mut Vec<BlockPos>,
) {
    let registry = &state.registry.blocks;
    let mut matching: Vec<u32> = Vec::new();
    for (index, section) in chunk.sections.iter().enumerate() {
        matching.clear();
        match section.palette() {
            Some(palette) => matching.extend(
                palette
                    .iter()
                    .filter(|state| is_occupied_bed(registry, state.0))
                    .map(|state| state.0),
            ),
            None => {
                let state = section.get(0, 0, 0).0;
                if is_occupied_bed(registry, state) {
                    matching.push(state);
                }
            }
        }
        if matching.is_empty() {
            continue;
        }
        let base_y = chunk.geometry().min_y() + index as i32 * 16;
        for y in 0..16u8 {
            for z in 0..16u8 {
                for x in 0..16u8 {
                    let cell = section.get(x, y, z).0;
                    if !matching.contains(&cell) {
                        continue;
                    }
                    let at = BlockPos {
                        x: pos.x * 16 + i32::from(x),
                        y: base_y + i32::from(y),
                        z: pos.z * 16 + i32::from(z),
                    };
                    // The mirror keys by the head. A lone half (its partner
                    // missing) keeps its own cell, and `set_bed_occupied` then
                    // writes that cell only.
                    let head = mc_placement::other_half(&state.registry.blocks, at, cell)
                        .map_or(at, |(_, head)| head);
                    out.push(head);
                }
            }
        }
    }
}

fn is_occupied_bed(registry: &mc_world::BlockRegistry, state: u32) -> bool {
    registry
        .by_id(mc_world::BlockStateId(state))
        .is_some_and(|block| {
            block.block.id.path().ends_with("_bed")
                && block
                    .properties
                    .iter()
                    .any(|(name, value)| name == "occupied" && value == "true")
        })
}

/// Write a bed's `occupied` property on both halves when it differs. A cell
/// that no longer holds a bed (or is unloaded) is left alone, and so is a bed
/// an accepted write already targets this tick: the merge's write wins, so a
/// break or a replace is never undone by the mirror.
fn set_bed_occupied(
    state: &mut TickState,
    head: BlockPos,
    occupied: bool,
    written: &rustc_hash::FxHashSet<BlockPos>,
) {
    let value = if occupied { "true" } else { "false" };
    let Some(current) = state.world.block_at(head.x, head.y, head.z) else {
        return;
    };
    // Vanilla `BedBlock.updateShape` copies `OCCUPIED` to the connected half.
    let other = mc_placement::other_half(&state.registry.blocks, head, current)
        .map_or(head, |(other, _)| other);
    if written.contains(&head) || written.contains(&other) {
        return;
    }
    for cell in [head, other] {
        if let Some(next) = crate::bees::property(state, cell, "occupied", value)
            && state.world.block_at(cell.x, cell.y, cell.z) != Some(next)
        {
            state.write_block(cell, next);
        }
    }
}

/// Once per tick: count sleep time, wake those whose bed is gone, whose
/// night is over or who were hurt, and skip the night when the gamerule's
/// percentage of active non-spectator players sleeps soundly.
pub(crate) fn run(state: &mut TickState) {
    cat::run(state);
    if state.sleepers.is_empty() {
        return;
    }
    let can_sleep = can_sleep_now(state);
    let mut sleepers: Vec<EntityId> = state.sleepers.keys().copied().collect();
    sleepers.sort_unstable();
    for entity in sleepers {
        let Some(sleeper) = state.sleepers.get_mut(&entity) else {
            continue;
        };
        sleeper.ticks = (sleeper.ticks + 1).min(SLEEP_TICKS);
        let (bed, health) = (sleeper.bed, sleeper.health);
        let hurt = state
            .entities
            .slot_of(entity)
            .is_none_or(|slot| state.entities.row(slot).health < health);
        if hurt || !can_sleep || !is_bed(state, bed) {
            wake(state, entity);
        }
    }
    let mut active = 0_u64;
    let mut deep_sleepers = 0_u64;
    for (id, player) in &state.players {
        if player.spectator() || state.entities.slot_of(*id).is_none() {
            continue;
        }
        active += 1;
        if state
            .sleepers
            .get(id)
            .is_some_and(|sleeper| sleeper.ticks >= SLEEP_TICKS)
        {
            deep_sleepers += 1;
        }
    }
    let percentage = crate::command_rules::integer(
        state,
        crate::command_rules::IntRule::PLAYERS_SLEEPING_PERCENTAGE,
    ) as u64;
    let required = (u128::from(active) * u128::from(percentage))
        .div_ceil(100)
        .max(1);
    if u128::from(deep_sleepers) >= required {
        if crate::command_rules::boolean(state, crate::command_rules::BoolRule::ADVANCE_TIME) {
            state.day_time = (state.day_time.div_euclid(24_000) + 1) * 24_000;
        }
        if crate::command_rules::boolean(state, crate::command_rules::BoolRule::ADVANCE_WEATHER)
            && state.weather.0 != Weather::Clear
        {
            state.weather = (Weather::Clear, 0);
            state.thundering = false;
            state.thunder_remaining_ticks = 0;
            state.clear_remaining_ticks = 0;
        }
        let sleepers: Vec<EntityId> = state.sleepers.keys().copied().collect();
        for entity in sleepers {
            wake(state, entity);
        }
    }
}

/// Forced command points allow a safe non-bed cell; ordinary bed points
/// remain valid only while the bed and an exit stand.
pub(crate) fn respawn_position(state: &TickState, entity: EntityId) -> Option<[f64; 3]> {
    let player = state.players.get(&entity)?;
    respawn_position_for(state, player)
}

pub(crate) fn respawn_position_for(
    state: &TickState,
    player: &crate::player::PlayerState,
) -> Option<[f64; 3]> {
    let [x, y, z] = player.respawn_point?;
    if player.respawn_dimension != state.dimension {
        return None;
    }
    if let Some(position) = crate::dimensions::rules::anchor_spawn(state, BlockPos { x, y, z }) {
        return Some(position);
    }
    if !state.dimension.beds_work() && is_bed(state, BlockPos { x, y, z }) {
        return None;
    }
    if !is_bed(state, BlockPos { x, y, z }) {
        let safe = |y| {
            state.world.block_at(x, y, z).is_some_and(|block| {
                state.registry.materials.classify(block) != mc_physics::BlockMaterial::Solid
                    && state
                        .registry
                        .blocks
                        .by_id(mc_world::BlockStateId(block))
                        .is_some_and(|state| !state.has_fluid())
            })
        };
        return (player.respawn_forced && safe(y) && safe(y + 1)).then_some([
            f64::from(x) + 0.5,
            f64::from(y) + 0.1,
            f64::from(z) + 0.5,
        ]);
    }
    bed_exit(state, BlockPos { x, y, z }, player.respawn_yaw)
}

/// Fit a standing player above the collision surface in a candidate column.
pub(crate) fn stand_up_position(state: &TickState, cell: BlockPos) -> Option<[f64; 3]> {
    let shapes = mc_data::collision_shapes::vanilla_collision_shapes();
    let surface = |pos: BlockPos| {
        let id = state.world.block_at(pos.x, pos.y, pos.z)?;
        let block = state.registry.blocks.by_id(mc_world::BlockStateId(id))?;
        if block.has_fluid() || state.registry.hazard_flags.get(id as usize) != Some(&0) {
            return None;
        }
        let shape = shapes.get_for_state(id, &block.block.id, &block.properties)?;
        Some(
            shape
                .iter()
                .map(|bounds| bounds.as_blocks()[4])
                .fold(0.0_f64, f64::max),
        )
    };
    let height = surface(cell)?;
    let height = if height == 0.0 {
        surface(BlockPos {
            y: cell.y - 1,
            ..cell
        })? - 1.0
    } else {
        height
    };
    if height <= -1.0 {
        return None;
    }
    let position = [
        f64::from(cell.x) + 0.5,
        f64::from(cell.y) + height,
        f64::from(cell.z) + 0.5,
    ];
    stand_up_clear(state, position).then_some(position)
}

fn stand_up_clear(state: &TickState, [x, y, z]: [f64; 3]) -> bool {
    let shapes = mc_data::collision_shapes::vanilla_collision_shapes();
    for by in y.floor() as i32..=(y + 1.8 - 1.0e-6).floor() as i32 {
        let bx = x.floor() as i32;
        let bz = z.floor() as i32;
        let Some(id) = state.world.block_at(bx, by, bz) else {
            return false;
        };
        let Some(block) = state.registry.blocks.by_id(mc_world::BlockStateId(id)) else {
            return false;
        };
        if block.has_fluid() || state.registry.hazard_flags.get(id as usize) != Some(&0) {
            return false;
        }
        let Some(shape) = shapes.get_for_state(id, &block.block.id, &block.properties) else {
            return false;
        };
        for bounds in shape.iter() {
            let [min_x, min_y, min_z, max_x, max_y, max_z] = bounds.as_blocks();
            if x + 0.3 > f64::from(bx) + min_x
                && x - 0.3 < f64::from(bx) + max_x
                && y + 1.8 > f64::from(by) + min_y
                && y < f64::from(by) + max_y
                && z + 0.3 > f64::from(bz) + min_z
                && z - 0.3 < f64::from(bz) + max_z
            {
                return false;
            }
        }
    }
    true
}

/// Both bed halves, all perimeter cells and the lower floor tier. The search is
/// bounded to 36 cells and ordered toward the player's saved facing.
fn bed_exit(state: &TickState, head: BlockPos, yaw: f32) -> Option<[f64; 3]> {
    let current = state.world.block_at(head.x, head.y, head.z)?;
    let foot = mc_placement::other_half(&state.registry.blocks, head, current)
        .map_or(head, |(other, _)| other);
    let offsets = [
        [1, 0],
        [1, 1],
        [0, 1],
        [-1, 1],
        [-1, 0],
        [-1, -1],
        [0, -1],
        [1, -1],
    ];
    let first = (((f64::from(yaw).to_radians() + std::f64::consts::FRAC_PI_2)
        / std::f64::consts::FRAC_PI_4)
        .round() as i32)
        .rem_euclid(8) as usize;
    // Bed and anchor respawns share the same player-shaped collision check.
    for dy in [0, -1] {
        for anchor in [head, foot] {
            for index in 0..8 {
                let [dx, dz] = offsets[(first + index) % 8];
                let (x, y, z) = (anchor.x + dx, head.y + dy, anchor.z + dz);
                if let Some(position) = stand_up_position(state, BlockPos { x, y, z }) {
                    return Some(position);
                }
            }
        }
    }
    [head, foot].into_iter().find_map(|pos| {
        let position = [
            f64::from(pos.x) + 0.5,
            f64::from(pos.y) + BED_TOP,
            f64::from(pos.z) + 0.5,
        ];
        stand_up_clear(state, position).then_some(position)
    })
}

pub(crate) fn respawn_rotation(state: &TickState, entity: EntityId) -> [f32; 2] {
    if respawn_position(state, entity).is_some() {
        let player = &state.players[&entity];
        [player.respawn_yaw, player.respawn_pitch]
    } else {
        state.world.world_spawn_rotation()
    }
}

/// The same 3x3 areas drive residency and admission, even before a player
/// belongs to the destination world.
pub(crate) fn respawn_centers(
    spawn: [i32; 3],
    personal: Option<[i32; 3]>,
) -> impl Iterator<Item = mc_world::ChunkPos> {
    let chunk = |[x, _, z]: [i32; 3]| mc_world::ChunkPos {
        x: x.div_euclid(16),
        z: z.div_euclid(16),
    };
    let center = chunk(spawn);
    std::iter::once(center).chain(personal.map(chunk).filter(move |pos| *pos != center))
}

pub(crate) fn respawn_area_loaded(state: &TickState, personal: Option<[i32; 3]>) -> bool {
    respawn_centers(state.world.world_spawn(), personal).all(|pos| {
        (-1..=1).all(|dx| (-1..=1).all(|dz| state.world.has_chunk(pos.x + dx, pos.z + dz)))
    })
}

/// Respawn waits for its off-tick loads rather than treating an unloaded
/// personal point as an invalid bed and silently falling back.
pub(crate) fn respawn_chunks_loaded(state: &TickState, entity: EntityId) -> bool {
    respawn_area_loaded(
        state,
        state.players.get(&entity).and_then(|p| p.respawn_point),
    )
}

pub(crate) fn clear_invalid_spawn(state: &mut TickState, entity: EntityId) {
    let player = state.players.get_mut(&entity).expect("respawning player");
    player.respawn_dimension = crate::dimensions::Dimension::Overworld;
    if player.respawn_point.take().is_some() {
        let connection = player.connection;
        state.push_player(
            connection,
            PlayerChange::Chat {
                message: "You have no home bed or charged respawn anchor, or it was obstructed"
                    .to_owned(),
            },
        );
    }
}

#[cfg(test)]
#[path = "sleep_tests.rs"]
mod tests;
