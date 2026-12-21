//! Tick-owned world fire. Entity contact damage and retained burning belong
//! exclusively to contact_hazards; this module changes blocks and schedules work.

use mc_data::{Identifier, ItemStack};
use mc_world::{BlockRegistry, BlockState, BlockStateId, ScheduledBlockTick};

use crate::boundary::{BlockPos, ChangeSet};
use crate::config::CoreError;
use crate::natural_spawn::Rng;
use crate::tick::TickState;
use mc_domain::{EntityId, Hand};
use mc_placement::Face;

const NEIGHBOURS: [[i32; 3]; 6] = [
    [0, -1, 0],
    [0, 1, 0],
    [0, 0, -1],
    [0, 0, 1],
    [-1, 0, 0],
    [1, 0, 0],
];

fn property<'a>(block: &'a BlockState, key: &str) -> Option<&'a str> {
    block
        .properties
        .iter()
        .find_map(|(name, value)| (name == key).then_some(value.as_str()))
}

#[derive(Debug, Clone, Copy, Default)]
struct FireFact {
    age: Option<u8>,
    ignite: u8,
    burn: u8,
    air: bool,
    sturdy: bool,
    rain_blocking: bool,
    lit: Option<u32>,
}

/// Dense startup tables keep state-property parsing out of scheduled work.
#[derive(Debug, Clone)]
pub(crate) struct FireStates {
    facts: Vec<FireFact>,
    normal: [[u32; 16]; 32],
    soul: u32,
}

impl FireStates {
    pub(crate) fn resolve(blocks: &BlockRegistry) -> Result<Self, CoreError> {
        let id = |name: &str| Identifier::parse(name).expect("static block identifier");
        let normal = blocks
            .block(&id("minecraft:fire"))
            .ok_or_else(|| CoreError::Registry("missing minecraft:fire".into()))?;
        let soul = blocks
            .block(&id("minecraft:soul_fire"))
            .ok_or_else(|| CoreError::Registry("missing minecraft:soul_fire".into()))?
            .default
            .0;
        let mut states = [[u32::MAX; 16]; 32];
        let mut facts = vec![FireFact::default(); blocks.states().count()];
        for block in blocks.states() {
            let path = block.block.id.path();
            let age = (path == "fire")
                .then(|| property(block, "age").and_then(|age| age.parse::<u8>().ok()))
                .flatten();
            let mut shape = 0;
            for (bit, name) in ["up", "north", "east", "south", "west"]
                .into_iter()
                .enumerate()
            {
                if property(block, name) == Some("true") {
                    shape |= 1 << bit;
                }
            }
            if let Some(age) = age {
                states[shape as usize][age as usize] = block.id.0;
            }
            let wet = path == "water" || property(block, "waterlogged") == Some("true");
            let (ignite_odds, burn_odds) =
                mc_data::fire_flammability::odds(block.block.id.as_str());
            let lightable = matches!(path, "campfire" | "soul_campfire" | "candle")
                || path.ends_with("_candle")
                || path.ends_with("_candle_cake")
                || path == "candle_cake";
            let lit = (lightable && !wet && property(block, "lit") == Some("false"))
                .then(|| {
                    block.block.states.iter().find_map(|next| {
                        let next_block = blocks.by_id(*next)?;
                        (property(next_block, "lit") == Some("true")
                            && block.properties.iter().all(|(key, value)| {
                                key == "lit" || property(next_block, key) == Some(value.as_str())
                            }))
                        .then_some(next.0)
                    })
                })
                .flatten();
            facts[block.id.0 as usize] = FireFact {
                age,
                ignite: if wet { 0 } else { ignite_odds },
                burn: if wet { 0 } else { burn_odds },
                air: matches!(path, "air" | "cave_air" | "void_air"),
                rain_blocking: block.has_fluid()
                    || mc_data::collision_shapes::vanilla_collision_shapes()
                        .get_for_state(block.id.0, &block.block.id, &block.properties)
                        .is_some_and(|shape| !shape.is_empty()),
                lit,
                sturdy: mc_data::block_facts::has_full_sturdy_face(
                    block.id.0,
                    &block.block.id,
                    &block.properties,
                    mc_data::block_facts::SturdyFace::Up,
                ),
            };
        }
        if states.iter().flatten().any(|state| *state == u32::MAX) {
            return Err(CoreError::Registry(format!(
                "incomplete {} age/attachment states",
                normal.id
            )));
        }
        Ok(Self {
            facts,
            normal: states,
            soul,
        })
    }

    fn fact(&self, id: u32) -> FireFact {
        self.facts.get(id as usize).copied().unwrap_or_default()
    }
}

fn offset(pos: BlockPos, delta: [i32; 3]) -> Option<BlockPos> {
    Some(BlockPos {
        x: pos.x.checked_add(delta[0])?,
        y: pos.y.checked_add(delta[1])?,
        z: pos.z.checked_add(delta[2])?,
    })
}

fn at(state: &TickState, pos: BlockPos) -> Option<&BlockState> {
    state
        .registry
        .blocks
        .by_id(BlockStateId(state.world.block_at(pos.x, pos.y, pos.z)?))
}

fn fact(state: &TickState, pos: BlockPos) -> FireFact {
    state
        .world
        .block_at(pos.x, pos.y, pos.z)
        .map_or(FireFact::default(), |id| {
            state.registry.fire_states.fact(id)
        })
}

fn soul_support(state: &TickState, pos: BlockPos) -> bool {
    offset(pos, [0, -1, 0])
        .and_then(|below| at(state, below))
        .is_some_and(|block| matches!(block.block.id.path(), "soul_sand" | "soul_soil"))
}

fn has_fuel(state: &TickState, pos: BlockPos) -> bool {
    NEIGHBOURS
        .into_iter()
        .filter_map(|delta| offset(pos, delta))
        .any(|next| fact(state, next).ignite != 0)
}

fn supported(state: &TickState, pos: BlockPos) -> bool {
    offset(pos, [0, -1, 0]).is_some_and(|below| fact(state, below).sturdy) || has_fuel(state, pos)
}

fn eternal(state: &TickState, pos: BlockPos) -> bool {
    offset(pos, [0, -1, 0])
        .and_then(|below| at(state, below))
        .is_some_and(|block| {
            matches!(block.block.id.path(), "netherrack" | "magma_block")
                || (state.dimension == crate::dimensions::Dimension::End
                    && block.block.id.path() == "bedrock")
        })
}

fn normal_state(state: &TickState, pos: BlockPos, age: u8) -> u32 {
    let below = offset(pos, [0, -1, 0])
        .map(|below| fact(state, below))
        .unwrap_or_default();
    let mut shape = 0;
    if !below.sturdy && below.ignite == 0 {
        for (bit, delta) in [[0, 1, 0], [0, 0, -1], [1, 0, 0], [0, 0, 1], [-1, 0, 0]]
            .into_iter()
            .enumerate()
        {
            if offset(pos, delta).is_some_and(|next| fact(state, next).ignite != 0) {
                shape |= 1 << bit;
            }
        }
    }
    state.registry.fire_states.normal[shape][age as usize]
}

fn seed(state: &TickState, pos: BlockPos) -> u64 {
    state.world.seed() as u64
        ^ state.tick.wrapping_mul(0x9E37_79B9_7F4A_7C15)
        ^ (pos.x as i64 as u64).wrapping_mul(0xBF58_476D_1CE4_E5B9)
        ^ (pos.y as i64 as u64).rotate_left(21)
        ^ (pos.z as i64 as u64).rotate_left(42)
}

fn schedule(state: &mut TickState, pos: BlockPos) {
    let Some(id) = at(state, pos).map(|block| block.id.0) else {
        return;
    };
    changed_with_id(state, pos, id);
}

pub(crate) fn changed_with_id(state: &mut TickState, pos: BlockPos, id: u32) {
    let Some(block) = state.registry.blocks.by_id(BlockStateId(id)) else {
        return;
    };
    if !matches!(block.block.id.path(), "fire" | "soul_fire") {
        return;
    }
    if state.block_ticks.contains(pos, &block.block.id, 0) {
        return;
    }
    let block = block.block.id.clone();
    let mut rng = Rng(seed(state, pos));
    queue(state, pos, block, &mut rng);
}

fn queue(state: &mut TickState, pos: BlockPos, block: Identifier, rng: &mut Rng) {
    let deadline = state.tick.saturating_add(30 + rng.below(10));
    state
        .block_ticks
        .schedule(ScheduledBlockTick::new(pos, block, deadline, 0));
}

/// Only mutates the loaded target and its durable tick queue. The caller owns
/// adding the successful post-image to its input/committing block-write list.
pub(crate) fn ignite_block(state: &mut TickState, pos: BlockPos) -> bool {
    let mut portal_writes = Vec::new();
    if crate::portals::nether::ignite(state, pos, &mut portal_writes) {
        state.merge_block_writes.extend(portal_writes);
        return true;
    }
    let Some(current) = state.world.block_at(pos.x, pos.y, pos.z) else {
        return false;
    };
    let next = if let Some(lit) = state.registry.fire_states.fact(current).lit {
        lit
    } else {
        let Some(block) = at(state, pos) else {
            return false;
        };
        if !matches!(block.block.id.path(), "air" | "cave_air" | "void_air") {
            return false;
        }
        if soul_support(state, pos) {
            state.registry.fire_states.soul
        } else if supported(state, pos) {
            normal_state(state, pos, 0)
        } else {
            return false;
        }
    };
    if current == next {
        return false;
    }
    state.world.set_block(pos.x, pos.y, pos.z, next);
    schedule(state, pos);
    true
}

/// A random tick samples the liquid, not the fire or fluid deadline queue.
/// Misses never enter the random-tick change list, including deep lava.
pub(crate) fn lava_tick(
    state: &TickState,
    pos: BlockPos,
    roll: &mut mc_plants::roll::Roll,
    mut request: impl FnMut(BlockPos),
) {
    if !spread_enabled(state, pos) {
        return;
    }
    let steps = roll.below(3);
    let mut sample = |origin, dy| {
        let dx = roll.below(3) as i32 - 1;
        let dz = roll.below(3) as i32 - 1;
        offset(origin, [dx, dy, dz])
    };
    if steps == 0 {
        // Three independent samples at lava level may light more than one cell.
        for _ in 0..3 {
            let Some(base) = sample(pos, 0) else { return };
            let Some(id) = state.world.block_at(base.x, base.y, base.z) else {
                return;
            };
            if state.registry.fire_states.fact(id).ignite != 0
                && let Some(target) = offset(base, [0, 1, 0])
                && fact(state, target).air
            {
                request(target);
            }
        }
        return;
    }
    // Each rising step starts from the previous one, including a diagonal.
    let mut target = pos;
    for _ in 0..steps {
        let Some(next) = sample(target, 1) else {
            return;
        };
        target = next;
        let Some(id) = state.world.block_at(target.x, target.y, target.z) else {
            return;
        };
        if state.registry.fire_states.fact(id).air {
            if has_fuel(state, target) {
                request(target);
                return;
            }
        } else if state.registry.materials.classify(id).is_solid() {
            return;
        }
    }
}

/// A previous sample may have changed the target or removed its fuel.
pub(crate) fn ignite_lava_air(state: &mut TickState, target: BlockPos) -> Option<u32> {
    if !fact(state, target).air || !has_fuel(state, target) || !spread_into_enabled(state, target) {
        return None;
    }
    // Rain acts at the new fire's scheduled tick, not during lava ignition.
    if !ignite_block(state, target) {
        return None;
    }
    state.world.block_at(target.x, target.y, target.z)
}

fn raining_at(state: &TickState, pos: BlockPos) -> bool {
    if !state.dimension.has_weather()
        || state.rain_level <= 0.2
        || !crate::weather::rains_at(state, pos)
    {
        return false;
    }
    // Full sky light can arrive sideways beneath a roof; direct exposure must
    // consult the actual column, including this tick's overlay writes.
    (pos.y..state.dimension.geometry().max_y()).all(|y| {
        state
            .world
            .block_at(pos.x, y, pos.z)
            .is_some_and(|id| !state.registry.fire_states.fact(id).rain_blocking)
    })
}

fn near_rain(state: &TickState, pos: BlockPos) -> bool {
    state.rain_level > 0.2
        && (raining_at(state, pos)
            || [[1, 0, 0], [-1, 0, 0], [0, 0, 1], [0, 0, -1]]
                .into_iter()
                .filter_map(|delta| offset(pos, delta))
                .any(|next| raining_at(state, next)))
}

fn spread_radius(state: &TickState) -> i32 {
    crate::command_rules::integer(
        state,
        crate::command_rules::IntRule::FIRE_SPREAD_RADIUS_AROUND_PLAYER,
    )
}

fn spread_players(state: &TickState) -> impl Iterator<Item = [f64; 3]> + '_ {
    state.players.iter().filter_map(|(entity, player)| {
        if player.spectator() {
            return None;
        }
        Some(state.entities.pos(state.entities.slot_of(*entity)?))
    })
}

/// Conservative lower bound for all lava draws in a column. The distance
/// between the two XZ boxes cannot exceed any player's 3D distance to a
/// sampled block. Rebuild each pass: motion does not change block revisions.
pub(crate) fn lava_columns(
    state: &TickState,
) -> impl Fn(crate::boundary::ChunkPos) -> bool + use<> {
    let radius = spread_radius(state);
    let mut min_x = f64::INFINITY;
    let mut min_z = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut max_z = f64::NEG_INFINITY;
    if radius > 0 {
        for [x, _, z] in spread_players(state) {
            min_x = min_x.min(x);
            min_z = min_z.min(z);
            max_x = max_x.max(x);
            max_z = max_z.max(z);
        }
    }
    let squared = f64::from(radius) * f64::from(radius);
    move |chunk: crate::boundary::ChunkPos| {
        if radius == -1 {
            return true;
        }
        let x = f64::from(chunk.x) * 16.0;
        let z = f64::from(chunk.z) * 16.0;
        let dx = (min_x - (x + 15.0)).max(x - max_x).max(0.0);
        let dz = (min_z - (z + 15.0)).max(z - max_z).max(0.0);
        dx * dx + dz * dz < squared
    }
}

fn spread_enabled(state: &TickState, pos: BlockPos) -> bool {
    let radius = spread_radius(state);
    if radius == -1 {
        return true;
    }
    let radius_squared = f64::from(radius) * f64::from(radius);
    spread_players(state).any(|point| {
        let dx = point[0] - f64::from(pos.x);
        let dy = point[1] - f64::from(pos.y);
        let dz = point[2] - f64::from(pos.z);
        dx * dx + dy * dy + dz * dz < radius_squared
    })
}

/// Fire, from fire blocks or lava, never spreads into a protected zone's cells.
pub(crate) fn spread_into_enabled(state: &TickState, pos: BlockPos) -> bool {
    spread_enabled(state, pos) && !crate::plugin_player::protects_cell(state, pos)
}

fn write(state: &mut TickState, writes: &mut Vec<(BlockPos, u32)>, pos: BlockPos, next: u32) {
    if state.world.block_at(pos.x, pos.y, pos.z) != Some(next) {
        crate::block_log::note_fire(state, pos, next);
        state.world.set_block(pos.x, pos.y, pos.z, next);
    }
    writes.retain(|(cell, _)| *cell != pos);
    writes.push((pos, next));
}

/// Shared scheduler validates the queued identifier before entering this hook.
pub(crate) fn scheduled_tick(
    state: &mut TickState,
    pos: BlockPos,
    writes: &mut Vec<(BlockPos, u32)>,
    _spawned: &mut Vec<EntityId>,
) {
    let Some(block) = at(state, pos) else {
        return;
    };
    let air = state.registry.states.air;
    if block.block.id.path() == "soul_fire" {
        if soul_support(state, pos) {
            schedule(state, pos);
        } else {
            write(state, writes, pos, air);
        }
        return;
    }
    let Some(age) = state.registry.fire_states.fact(block.id.0).age else {
        return;
    };
    // The next deadline is the first draw, even while fire spread is disabled.
    // Keep the native replayable stream, not the low bits of the position hash.
    let mut rng = Rng(seed(state, pos));
    queue(state, pos, block.block.id.clone(), &mut rng);
    if !spread_enabled(state, pos) {
        return;
    }

    let permanent = eternal(state, pos);
    if !permanent && near_rain(state, pos) && rng.unit() < 0.2 + 0.03 * f64::from(age) {
        write(state, writes, pos, air);
        return;
    }
    // Extinction and propagation use the age at entry, not the pending age.
    let next_age = (age + (rng.below(3) / 2) as u8).min(15);
    if !permanent {
        let below = offset(pos, [0, -1, 0])
            .map(|below| fact(state, below))
            .unwrap_or_default();
        if !has_fuel(state, pos) {
            if !below.sturdy || age > 3 {
                write(state, writes, pos, air);
            } else if age != next_age {
                write(state, writes, pos, normal_state(state, pos, next_age));
            }
            return;
        }
        if age == 15 && rng.below(4) == 0 && below.ignite == 0 {
            write(state, writes, pos, air);
            return;
        }
    }
    if age != next_age {
        write(state, writes, pos, normal_state(state, pos, next_age));
    }

    // Biomes with the 26.3 gameplay/increased_fire_burnout attribute.
    let damp = state
        .world
        .biome_at(pos.x, pos.y, pos.z)
        .is_some_and(|biome| {
            matches!(
                biome.path(),
                "bamboo_jungle"
                    | "frozen_peaks"
                    | "jagged_peaks"
                    | "jungle"
                    | "mangrove_swamp"
                    | "mushroom_fields"
                    | "snowy_slopes"
                    | "swamp"
            )
        });
    let consumed = burn_neighbours(state, pos, age, damp, &mut rng, writes);
    spread_to_air(state, pos, age, damp, &mut rng, writes);
    // A burnt floor or the last attached fuel can remove the fire's support
    // in this very update. Do not publish a floating flame until its next tick.
    if consumed && !permanent && !supported(state, pos) {
        write(state, writes, pos, air);
    }
}

fn spread_age(age: u8, rng: &mut Rng) -> u8 {
    (age + (rng.below(5) / 4) as u8).min(15)
}

fn burn_neighbours(
    state: &mut TickState,
    pos: BlockPos,
    age: u8,
    damp: bool,
    rng: &mut Rng,
    writes: &mut Vec<(BlockPos, u32)>,
) -> bool {
    let mut consumed = false;
    for delta in [
        [1, 0, 0],
        [-1, 0, 0],
        [0, -1, 0],
        [0, 1, 0],
        [0, 0, -1],
        [0, 0, 1],
    ] {
        let Some(target) = offset(pos, delta) else {
            continue;
        };
        let odds = fact(state, target).burn;
        let bound = if delta[1] == 0 { 300 } else { 250 };
        if rng.below(bound - 50 * u64::from(damp)) >= u64::from(odds)
            || !spread_into_enabled(state, target)
        {
            continue;
        }
        if at(state, target).is_some_and(|block| block.block.id.path() == "tnt") {
            consumed |= crate::tnt::prime_block(state, target, 80).is_some();
            continue;
        }
        let catches = rng.below(u64::from(age) + 10) < 5 && !raining_at(state, target);
        let next = if catches {
            normal_state(state, target, spread_age(age, rng))
        } else {
            state.registry.states.air
        };
        state.stage_container_removal(target, true);
        write(state, writes, target, next);
        consumed = true;
        if catches {
            schedule(state, target);
        }
    }
    consumed
}

fn spread_to_air(
    state: &mut TickState,
    pos: BlockPos,
    age: u8,
    damp: bool,
    rng: &mut Rng,
    writes: &mut Vec<(BlockPos, u32)>,
) {
    let difficulty = match state.difficulty {
        mc_survival::Difficulty::Peaceful => 0,
        mc_survival::Difficulty::Easy => 1,
        mc_survival::Difficulty::Normal => 2,
        mc_survival::Difficulty::Hard => 3,
    };
    for dx in -1..=1 {
        for dz in -1..=1 {
            for dy in -1..=4 {
                let Some(target) = offset(pos, [dx, dy, dz]) else {
                    continue;
                };
                if !fact(state, target).air {
                    continue;
                }
                let odds = NEIGHBOURS
                    .into_iter()
                    .filter_map(|delta| offset(target, delta))
                    .map(|p| fact(state, p).ignite)
                    .max()
                    .unwrap_or(0);
                if odds == 0 {
                    continue;
                }
                let chance = ((u64::from(odds) + 40 + difficulty * 7) / (u64::from(age) + 30))
                    >> u32::from(damp);
                let bound = 100 * dy.max(1) as u64;
                if chance == 0
                    || rng.below(bound) > chance
                    || near_rain(state, target)
                    || !spread_into_enabled(state, target)
                {
                    continue;
                }
                let next = normal_state(state, target, spread_age(age, rng));
                write(state, writes, target, next);
                schedule(state, target);
            }
        }
    }
}

/// Serial native input admission, success-only debit/wear for either hand.
/// Returns true for an ignition item even when the target refuses ignition.
pub(crate) fn use_on(
    state: &mut TickState,
    entity: EntityId,
    hand: Hand,
    clicked: BlockPos,
    face: Face,
    _changes: &mut ChangeSet,
) -> bool {
    let Some(player) = state.players.get(&entity) else {
        return false;
    };
    let slot = crate::tick::held_slot_index(player, hand);
    let held = &player.inventory.slots[slot];
    if held.is_empty() {
        return false;
    }
    let Some(name) = state.registry.items.name_of(held.item_id) else {
        return false;
    };
    let tool = name.as_str() == "minecraft:flint_and_steel";
    if !tool && name.as_str() != "minecraft:fire_charge" {
        return false;
    }
    if player.spectator() || player.vitals.is_dead() || player.item_on_cooldown(held.item_id) {
        return true;
    }
    let wear = if tool && !player.creative() {
        let max = state
            .registry
            .item_facts
            .facts_for_stack(held, &state.registry.items)
            .and_then(|facts| facts.max_damage)
            .unwrap_or(64);
        let damage = held.damage.unwrap_or(0).saturating_add(1);
        Some((damage, damage as u32 >= max))
    } else {
        None
    };
    if let Some((_, broken)) = wear {
        if crate::plugin_inventories::below_player_debit_floors(
            state,
            entity,
            &[],
            broken.then_some(slot),
        ) {
            return true;
        }
    } else if !tool && crate::tick::held_debit_below_floor(state, entity, hand, 1) {
        return true;
    }
    let target = if at(state, clicked).is_some_and(|block| block.block.id.path() == "tnt") {
        if crate::tnt::prime_block(state, clicked, 80).is_none() {
            return true;
        }
        None
    } else {
        let target = if fact(state, clicked).lit.is_some() {
            clicked
        } else {
            let Some(target) = offset(clicked, face.offset()) else {
                return true;
            };
            target
        };
        if !ignite_block(state, target) {
            return true;
        }
        Some(target)
    };
    if let Some(target) = target {
        let next = state
            .world
            .block_at(target.x, target.y, target.z)
            .expect("ignited loaded block");
        state.merge_block_writes.retain(|(cell, _)| *cell != target);
        state.merge_block_writes.push((target, next));
    }
    let before = state.players[&entity].inventory.slots[slot].clone();
    let player = state.players.get_mut(&entity).expect("admitted player");
    let connection = player.connection;
    if tool {
        player.statistics.increment(
            mc_data::statistics::StatType::Used,
            player.inventory.slots[slot].item_id,
            1,
        );
        if let Some((damage, broken)) = wear {
            let held = &mut player.inventory.slots[slot];
            if broken {
                player
                    .statistics
                    .increment(mc_data::statistics::StatType::Broken, held.item_id, 1);
                *held = ItemStack::EMPTY;
            } else {
                held.damage = Some(damage);
            }
            let change = player.inventory_contents();
            state.push_player(connection, change);
        }
    } else {
        let effects = player.consume_held(hand, 1);
        for change in effects.changes {
            state.push_player(connection, change);
        }
    }
    crate::advancements::accepted_block(
        state,
        entity,
        "minecraft:item_used_on_block",
        clicked,
        None,
        Some(before),
    );
    true
}

#[cfg(test)]
#[path = "fire_tests.rs"]
mod tests;
