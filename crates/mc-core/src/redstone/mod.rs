//! Native tick-owner redstone. Delayed components retain their queue through WAL
//! and checkpoints; block-state changes use the ordinary published block writes.
pub(crate) mod big_dripleaf;
mod blocks;
mod cables;
pub(crate) mod containers;
pub(crate) mod custody;
#[cfg(test)]
mod dirty_signals_tests;
mod dispenser_anchor;
mod dispenser_blocks;
pub(super) mod dispenser_construct;
mod dispenser_equipment;
mod dispenser_hive;
pub(super) mod dispenser_vehicle;
mod entity_query;
mod piston;
mod piston_motion;
mod planning;
mod rails;
mod signal;
#[cfg(test)]
#[path = "redstone_tests.rs"]
mod tests;

use crate::boundary::ChunkPos;
use crate::tick::TickState;
use blocks::offset;
use blocks::{NEIGHBOURS, facing_delta};
use mc_domain::EntityId;
use mc_world::{BlockPos, BlockRegistry, BlockState, BlockStateId, ScheduledBlockTick};
use planning::BlockPlanningRead;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::LazyLock;

static COMPARATOR_ID: LazyLock<mc_data::Identifier> =
    LazyLock::new(|| mc_data::Identifier::parse(mc_data::blocks::COMPARATOR).unwrap());
static REDSTONE_WIRE_ID: LazyLock<mc_data::Identifier> =
    LazyLock::new(|| mc_data::Identifier::parse(mc_data::blocks::REDSTONE_WIRE).unwrap());
static FROSTED_ICE_ID: LazyLock<mc_data::Identifier> =
    LazyLock::new(|| mc_data::Identifier::parse(mc_data::blocks::FROSTED_ICE).unwrap());

#[derive(Default)]
pub(crate) struct RedstoneState {
    loaded: HashSet<ChunkPos>,
    signal_residents: HashSet<ChunkPos>,
    /// World residency stamp of the last completed hydration pass.
    hydrated: Option<(u64, usize)>,
    /// Per block state id: whether the residency scan must visit it (reactive,
    /// tnt or command block). Built from the registry at the first scan.
    scan_states: Vec<bool>,
    signals: BTreeMap<(i32, i32, i32), u16>,
    wake: Vec<BlockPos>,
    dirty_signals: Vec<(i32, i32, i32)>,
    #[cfg(test)]
    signal_recomputes: usize,
    settled_wires: HashSet<BlockPos>,
    cables: cables::CablePower,
    entity_query: entity_query::EntityQuery,
    event_viewers: Vec<mc_domain::ConnectionId>,
    piston_entities: Vec<crate::entities::EntitySlot>,
}

struct WirePass {
    remaining: usize,
    settled: HashSet<BlockPos>,
}

fn chest_viewers(state: &TickState, pos: BlockPos) -> u8 {
    if at(state, pos).is_none_or(|block| block.block.id.path() != "trapped_chest") {
        return 0;
    }
    let partner = mc_placement::chests::storage_partner(&state.registry.blocks, pos, &|cell| {
        state.world.block_at(cell.x, cell.y, cell.z)
    })
    .map(|(_, cell)| (cell.x, cell.y, cell.z));
    // 26.3 ContainerOpenersCounter includes copper golems; trapped power
    // reads the same count as the lid, clamped to fifteen.
    state
        .open_containers
        .count_at((pos.x, pos.y, pos.z), partner)
        .min(15) as u8
}
pub(super) fn prop<'a>(state: &'a BlockState, key: &str) -> Option<&'a str> {
    state
        .properties
        .iter()
        .find(|(name, _)| name == key)
        .map(|(_, value)| value.as_str())
}
pub(super) fn sibling(
    blocks: &BlockRegistry,
    state: &BlockState,
    key: &str,
    value: &str,
) -> Option<BlockStateId> {
    if prop(state, key) == Some(value) {
        return Some(state.id);
    }
    let mut props = state.properties.clone();
    let (_, entry) = props.iter_mut().find(|(name, _)| name == key)?;
    *entry = value.into();
    blocks.by_name_and_props(&state.block.id, &props)
}
pub(super) fn reactive(path: &str) -> bool {
    matches!(
        path,
        "redstone_wire"
            | "redstone_torch"
            | "redstone_wall_torch"
            | "repeater"
            | "comparator"
            | "observer"
            | "piston"
            | "sticky_piston"
            | "redstone_lamp"
            | "daylight_detector"
            | "hopper"
            | "dispenser"
            | "dropper"
            | "crafter"
            | "powered_rail"
            | "detector_rail"
            | "activator_rail"
            | "rail"
            | "note_block"
            | "jukebox"
            | "lectern"
            | "sculk_sensor"
            | "calibrated_sculk_sensor"
            | "target"
    ) || path.ends_with("_door")
        || path.ends_with("copper_bulb")
        || path.ends_with("_trapdoor")
        || path.ends_with("_fence_gate")
        || path.ends_with("_button")
        || path.ends_with("_pressure_plate")
        || path.ends_with("lightning_rod")
        || crate::shelf::is_shelf(path)
}
fn at(state: &TickState, pos: BlockPos) -> Option<&BlockState> {
    state
        .registry
        .blocks
        .by_id(BlockStateId(state.world.block_at(pos.x, pos.y, pos.z)?))
}
pub(crate) fn conducts(block: &BlockState) -> bool {
    signal::conductor(block)
}
pub(crate) fn output(state: &TickState, source: BlockPos, target: BlockPos) -> u8 {
    signal::received(state, source, target, true)
}
/// Weak output of one explicit block state, independent of the world's current
/// state at `source` (the pre-write state may no longer be resident there).
fn weak_output_of(state: &TickState, block: &BlockState, source: BlockPos, target: BlockPos) -> u8 {
    let path = block.block.id.path();
    match path {
        "redstone_block" => 15,
        "lectern" => {
            if prop(block, "powered") == Some("true") {
                15
            } else {
                0
            }
        }
        "jukebox" => {
            if crate::jukebox::playing(state, source) {
                15
            } else {
                0
            }
        }
        "sculk_sensor" | "calibrated_sculk_sensor" => {
            crate::sculk::signal_of(block, source, target)
        }
        "redstone_wire" => signal::dust(block, source, target),
        "daylight_detector" => prop(block, "power")
            .and_then(|p| p.parse().ok())
            .unwrap_or(0),
        "redstone_torch" | "redstone_wall_torch" => signal::torch(block, source, target),
        "repeater" | "observer" | "comparator" => {
            // Vanilla diodes face their input; observers face their watched cell.
            let Some(d) = prop(block, "facing").and_then(facing_delta) else {
                return 0;
            };
            if offset(source, (-d.0, -d.1, -d.2)) != Some(target) {
                return 0;
            }
            if path == "comparator" {
                comparator_output(state, source)
            } else if prop(block, "powered") == Some("true") {
                15
            } else {
                0
            }
        }
        "trapped_chest" => chest_viewers(state, source),
        "target" => prop(block, "power")
            .and_then(|p| p.parse().ok())
            .unwrap_or(0),
        _ if matches!(path, "lever" | "detector_rail") || path.ends_with("lightning_rod") => {
            if prop(block, "powered") == Some("true") {
                15
            } else {
                0
            }
        }
        _ if path.ends_with("_button") || path.ends_with("_pressure_plate") => prop(block, "power")
            .and_then(|p| p.parse().ok())
            .unwrap_or_else(|| {
                if prop(block, "powered") == Some("true") {
                    15
                } else {
                    0
                }
            }),
        _ => 0,
    }
}
pub(crate) fn power_at(state: &TickState, pos: BlockPos) -> u8 {
    NEIGHBOURS
        .into_iter()
        .filter_map(|d| offset(pos, d))
        .map(|source| output(state, source, pos))
        .max()
        .unwrap_or(0)
}
/// Vanilla quasi-connectivity: a component also reacts to power at the block above it
/// (`hasNeighborSignal(pos.above())`, i.e. the above cell's neighbours except the one below),
/// but only when a neighbour update reaches the component itself.
pub(crate) fn quasi_connected(state: &TickState, pos: BlockPos) -> bool {
    let Some(above) = offset(pos, (0, 1, 0)) else {
        return false;
    };
    NEIGHBOURS
        .into_iter()
        .filter(|d| *d != (0, -1, 0))
        .filter_map(|d| offset(above, d))
        .any(|source| output(state, source, above) > 0)
}
/// Vanilla `PistonBaseBlock.getNeighborSignal`: power from every side except the piston's own
/// face, plus quasi-connectivity through the block above.
pub(crate) fn piston_powered(state: &TickState, pos: BlockPos, facing: &str) -> bool {
    let face = facing_delta(facing);
    NEIGHBOURS
        .into_iter()
        .filter(|d| Some(*d) != face)
        .filter_map(|d| offset(pos, d))
        .any(|source| output(state, source, pos) > 0)
        || quasi_connected(state, pos)
}
struct Read<'a>(&'a TickState);
impl BlockPlanningRead for Read<'_> {
    fn get_cached_block(&self, pos: BlockPos) -> Option<BlockStateId> {
        self.0.world.block_at(pos.x, pos.y, pos.z).map(BlockStateId)
    }
    fn emission(&self, source: BlockPos, target: BlockPos) -> u8 {
        signal::received(self.0, source, target, false)
    }
    fn is_cable(&self, id: BlockStateId) -> bool {
        self.0.registry.carrier_blocks.redstone_conductor(id.0)
    }
    fn cable_power(&self, pos: BlockPos) -> u8 {
        self.0.redstone.cables.level(pos)
    }
    fn protection_allows(&self, pos: BlockPos) -> bool {
        // Pistons have no player identity: use the same environmental zone
        // admission as fire/explosions, including public-use protected claims.
        !crate::plugin_player::protects_cell(self.0, pos)
    }
}
pub(crate) fn schedule_cell(state: &mut TickState, pos: BlockPos, delay: u64, priority: i32) {
    let Some(block) = at(state, pos) else {
        return;
    };
    let cable = state.registry.carrier_blocks.redstone_conductor(block.id.0);
    if !cable && !reactive(block.block.id.path()) {
        return;
    }
    let queued = state.block_ticks.contains(pos, &block.block.id, priority);
    let id = (!queued).then(|| block.block.id.clone());
    if cable {
        state.redstone.cables.register_border(pos);
    }
    let Some(id) = id else {
        return;
    };
    state.block_ticks.schedule(ScheduledBlockTick::new(
        pos,
        id,
        crate::command_context::execution_tick(state).saturating_add(delay),
        priority,
    ));
}
pub(crate) fn set(
    state: &mut TickState,
    writes: &mut Vec<(BlockPos, u32)>,
    pos: BlockPos,
    new: u32,
) {
    if state.world.block_at(pos.x, pos.y, pos.z) == Some(new) {
        return;
    }
    state.world.set_block(pos.x, pos.y, pos.z, new);
    writes.retain(|(p, _)| *p != pos);
    writes.push((pos, new));
}
fn change(
    state: &mut TickState,
    writes: &mut Vec<(BlockPos, u32)>,
    pos: BlockPos,
    key: &str,
    value: &str,
) {
    let Some(new) =
        at(state, pos).and_then(|block| sibling(&state.registry.blocks, block, key, value))
    else {
        return;
    };
    set(state, writes, pos, new.0);
}

/// Whether a write can change the directional strong power the written cell
/// sends into the adjacent conductor `cell`. When it can, consumers around that
/// conductor must re-evaluate; ordinary stone, air and redstone-block writes
/// leave the output at zero, while a component change or removal still relays.
fn strong_relay(
    state: &TickState,
    pos: BlockPos,
    written: u32,
    previous: Option<u32>,
    cell: BlockPos,
) -> bool {
    let Some(previous) = previous else {
        // Pre-image is unavailable (write into an unadmitted chunk): keep the
        // previous conservative relay instead of dropping a component update.
        return true;
    };
    let blocks = &state.registry.blocks;
    let (Some(old), Some(new)) = (
        blocks.by_id(BlockStateId(previous)),
        blocks.by_id(BlockStateId(written)),
    ) else {
        return true;
    };
    // A world-backed output (comparator signal, trapped-chest viewers) cannot be
    // recomputed for the old block after the write. Its direction still tells
    // which conductor it powered, so keep the support update on exactly that
    // conductor. A sculk sensor is not world-backed: its power lives in the
    // block state, so a 0->0 phase change compares equal and relays nothing.
    let old_path = old.block.id.path();
    let new_path = new.block.id.path();
    if (signal::strong_directed(old, pos, cell, true) && signal::output_world_backed(old_path))
        || (signal::strong_directed(new, pos, cell, true) && signal::output_world_backed(new_path))
    {
        return true;
    }
    signal::strong_of(state, old, pos, cell, true) != signal::strong_of(state, new, pos, cell, true)
}

/// Signal changes are not physical writes: do not pulse observers or arm buttons.
fn wake_consumer(state: &mut TickState, pos: BlockPos) {
    let Some(id) = state.world.block_at(pos.x, pos.y, pos.z) else {
        return;
    };
    let (tnt, drip, schedule) = {
        let Some(block) = state.registry.blocks.by_id(BlockStateId(id)) else {
            return;
        };
        let path = block.block.id.path();
        (
            block.block.id.as_str() == "minecraft:tnt",
            block.block.id.as_str() == mc_data::blocks::BIG_DRIPLEAF,
            state.registry.carrier_blocks.redstone_conductor(block.id.0)
                || (reactive(path)
                    && path != "observer"
                    && !path.ends_with("_button")
                    && !path.ends_with("lightning_rod")),
        )
    };
    if tnt {
        crate::tnt::changed(state, pos);
    }
    if drip {
        big_dripleaf::changed(state, pos);
    }
    if schedule {
        schedule_cell(state, pos, 1, 0);
    }
}

pub(crate) fn neighbours(state: &mut TickState, writes: &[(BlockPos, u32)]) {
    // Only remember states with no hook, reaction or relay in this registry.
    // Always reread the cell: earlier TNT and dripleaf effects can change it.
    // A missed direction (observer, button, comparator) is not a passive state.
    let mut passive = [None; 32];
    for (pos, written) in writes {
        rails::wake_diagonals(state, *pos);
        // The extra hop through a conducting neighbour models vanilla's
        // component update of its support's neighbours; it is gated on a
        // directional strong-power change from the written cell (qc-piston-bud
        // stayed retracted in vanilla when a passive block was written above
        // the block in front of a quasi-powered sticky piston).
        let previous = state.world.stored_block_at(pos.x, pos.y, pos.z);
        let live = state.world.block_at(pos.x, pos.y, pos.z);
        let current = live.unwrap_or(*written);
        if previous.is_some_and(|id| state.registry.carrier_blocks.redstone_conductor(id))
            && !state.registry.carrier_blocks.redstone_conductor(current)
        {
            state.redstone.cables.remove(*pos);
        }
        for d in std::iter::once((0, 0, 0)).chain(NEIGHBOURS) {
            let Some(cell) = offset(*pos, d) else {
                continue;
            };
            // The centre is first and removing a cable only changes its index.
            let observed = if cell == *pos {
                live
            } else {
                state.world.block_at(cell.x, cell.y, cell.z)
            };
            let Some(mut state_id) = observed else {
                continue;
            };
            let cached = &mut passive[state_id as usize & 31];
            if *cached == Some(state_id) {
                continue;
            }
            let (fire, egg, tnt, drip, command) = {
                let Some(block) = state.registry.blocks.by_id(BlockStateId(state_id)) else {
                    continue;
                };
                (
                    matches!(block.block.id.path(), "fire" | "soul_fire"),
                    matches!(block.block.id.path(), "sniffer_egg" | "frogspawn"),
                    block.block.id.as_str() == mc_data::blocks::TNT,
                    block.block.id.as_str() == mc_data::blocks::BIG_DRIPLEAF,
                    state.enable_command_block
                        && crate::command_blocks::is_block(block.block.id.path()),
                )
            };
            if fire {
                crate::fire::changed_with_id(state, cell, state_id);
            }
            if egg {
                crate::eggs::changed_with_id(state, cell, state_id);
            }
            if tnt {
                crate::tnt::changed(state, cell);
                let Some(current) = state.world.block_at(cell.x, cell.y, cell.z) else {
                    continue;
                };
                state_id = current;
            }
            if drip {
                big_dripleaf::changed(state, cell);
                let Some(current) = state.world.block_at(cell.x, cell.y, cell.z) else {
                    continue;
                };
                state_id = current;
            }
            if command {
                crate::command_blocks::changed(state, cell);
            }
            let frosted = state
                .registry
                .blocks
                .by_id(BlockStateId(state_id))
                .is_some_and(|block| block.block.id == *FROSTED_ICE_ID);
            if frosted {
                crate::enchantment_locations::changed_with_id(state, cell, state_id);
            }
            let Some(block) = state.registry.blocks.by_id(BlockStateId(state_id)) else {
                continue;
            };
            if state.registry.carrier_blocks.redstone_conductor(block.id.0) {
                schedule_cell(state, cell, 1, 0);
                continue;
            }
            let path = block.block.id.path();
            let reactive = reactive(path);
            let reaction = {
                if !reactive {
                    None
                } else if path == "observer" {
                    if prop(block, "powered") == Some("true")
                        || prop(block, "facing")
                            .and_then(facing_delta)
                            .and_then(|d| offset(cell, d))
                            != Some(*pos)
                    {
                        None
                    } else {
                        Some((2, 2))
                    }
                } else if path.ends_with("_button") {
                    (cell == *pos && prop(block, "powered") == Some("true")).then_some({
                        if matches!(path, "stone_button" | "polished_blackstone_button") {
                            (20, 3)
                        } else {
                            (30, 3)
                        }
                    })
                } else {
                    Some((1, 0))
                }
            };
            if conducts(block) {
                let relay = cell == *pos || strong_relay(state, *pos, current, previous, cell);
                if !relay {
                    // Analog inputs and item frames can change without
                    // emitting strong power. Wake only the comparator
                    // looking through this conductor at the changed cell.
                    let delta = (cell.x - pos.x, cell.y - pos.y, cell.z - pos.z);
                    if let Some(consumer) = offset(cell, delta)
                        && at(state, consumer).is_some_and(|block| {
                            block.block.id.path() == "comparator"
                                && prop(block, "facing").and_then(facing_delta)
                                    == Some((-delta.0, -delta.1, -delta.2))
                        })
                    {
                        schedule_cell(state, consumer, 1, 0);
                    }
                } else {
                    for direction in NEIGHBOURS {
                        let Some(consumer) = offset(cell, direction) else {
                            continue;
                        };
                        wake_consumer(state, consumer);
                    }
                }
            } else if !reactive && !fire && !egg && !tnt && !drip && !command && !frosted {
                *cached = Some(state_id);
            }
            if let Some((delay, priority)) = reaction {
                schedule_cell(state, cell, delay, priority);
            }
        }
    }
}
pub(crate) fn wake(state: &mut TickState, pos: BlockPos) {
    state.redstone.wake.push(pos);
}

/// TARGET-PROJECTILE-POWER (TargetBlock.updateRedstoneOutput, 26.1.2):
/// a projectile striking a target block charges it; power follows hit
/// accuracy on the struck face (bullseye = 15, edge = 1) and decays after
/// 20 ticks for arrows, 8 for other projectiles. Mirrors the
/// campfire-relight direct-mutation path.
pub(crate) fn charge_target(
    state: &mut TickState,
    pos: BlockPos,
    impact: [f64; 3],
    velocity: [f64; 3],
    arrows: bool,
) {
    let Some(current) = state.world.block_at(pos.x, pos.y, pos.z) else {
        return;
    };
    let Some(block) = state.registry.blocks.by_id(mc_world::BlockStateId(current)) else {
        return;
    };
    if block.block.id.path() != "target" {
        return;
    }
    // Accuracy (TargetBlock.getRedstoneStrength): over the two face-plane
    // axes, max |frac(coord) - 0.5|; power = 1 + ceil(15 * clamp((0.5 -
    // maxfrac) / 0.5, 0, 1)). The struck face is the dominant velocity axis.
    let ax = velocity
        .into_iter()
        .enumerate()
        .max_by(|(_, a), (_, b)| a.abs().total_cmp(&b.abs()))
        .map(|(i, _)| i)
        .unwrap_or(0);
    let mut maxfrac = 0.0_f64;
    for (i, c) in impact.into_iter().enumerate() {
        if i == ax {
            continue;
        }
        let frac = c - c.floor();
        maxfrac = maxfrac.max((frac - 0.5).abs());
    }
    let ratio = ((0.5 - maxfrac) / 0.5).clamp(0.0, 1.0);
    // 1 + max(1, ceil(15 * ratio)): an edge hit (ratio 0) yields 2, never 1.
    let power = (1 + (1_i64).max((15.0 * ratio).ceil() as i64)).clamp(1, 15);
    let mut properties = block.properties.clone();
    let Some((_, value)) = properties.iter_mut().find(|(key, _)| key == "power") else {
        return;
    };
    *value = power.to_string();
    let Some(next) = state
        .registry
        .blocks
        .by_name_and_props(&block.block.id, &properties)
    else {
        return;
    };
    state.write_block(
        crate::boundary::BlockPos {
            x: pos.x,
            y: pos.y,
            z: pos.z,
        },
        next.0,
    );
    let delay = if arrows { 20 } else { 8 };
    schedule_cell(
        state,
        crate::boundary::BlockPos {
            x: pos.x,
            y: pos.y,
            z: pos.z,
        },
        delay,
        4,
    );
    wake(
        state,
        crate::boundary::BlockPos {
            x: pos.x,
            y: pos.y,
            z: pos.z,
        },
    );
}

/// Called after all ordinary world writes, before folding the overlay.
pub(crate) fn run(
    state: &mut TickState,
    writes: &mut Vec<(BlockPos, u32)>,
    spawned: &mut Vec<EntityId>,
) {
    hydrate(state);
    neighbours(state, writes);
    // Inventory and lid changes wake comparator and trapped-chest neighbours.
    let mut wake = std::mem::take(&mut state.redstone.wake);
    refresh_signals(state, writes, &mut wake);
    #[cfg(test)]
    dirty_signals_tests::assert_signal_cache_matches_full_scan(state);
    for pos in wake.drain(..) {
        neighbours(
            state,
            &[(pos, state.world.block_at(pos.x, pos.y, pos.z).unwrap_or(0))],
        );
    }
    state.redstone.wake = wake;
    let due = state
        .block_ticks
        .drain_loaded(state.tick, 1024, &state.world);
    let registry = std::sync::Arc::clone(&state.registry);
    let mut wires = WirePass {
        remaining: 1024,
        settled: std::mem::take(&mut state.redstone.settled_wires),
    };
    wires.settled.clear();
    let mut entity_query = std::mem::take(&mut state.redstone.entity_query);
    for tick in due {
        if at(state, tick.pos).is_some_and(|b| b.block.id == tick.block) {
            tick_cell(
                state,
                writes,
                spawned,
                tick,
                &registry,
                &mut wires,
                &mut entity_query,
            );
        }
    }
    state.redstone.settled_wires = wires.settled;
    state.redstone.entity_query = entity_query;
    neighbours(state, writes);
    containers::run(state, writes, spawned);
}
/// Detect signal changes only at custody/viewer mutations and world transitions.
/// Buffers retain capacity; the sorted positions preserve the former map order.
fn refresh_signals(state: &mut TickState, writes: &[(BlockPos, u32)], wake: &mut Vec<BlockPos>) {
    let mut dirty = std::mem::take(&mut state.redstone.dirty_signals);
    state.block_entities.drain_dirty_into(&mut dirty);
    state.open_containers.drain_dirty_into(&mut dirty);
    // Shape changes/removal can split a pair: include potential previous halves,
    // even though they no longer resolve as a pair in the post-write world.
    {
        let entities = &state.block_entities;
        let signals = &state.redstone.signals;
        let mut consider = |x: i32, y: i32, z: i32| {
            let cell = (x, y, z);
            if entities.contains_key(&cell) || signals.contains_key(&cell) {
                dirty.push(cell);
            }
        };
        for &(pos, _) in writes {
            consider(pos.x, pos.y, pos.z);
            for d in [(1, 0, 0), (-1, 0, 0), (0, 0, 1), (0, 0, -1)] {
                if let Some(cell) = offset(pos, d) {
                    consider(cell.x, cell.y, cell.z);
                }
            }
        }
    }
    // Resolve each cell once against the post-write world. The prefix stays
    // sorted while we append only partners missing from the original set.
    dirty.sort_unstable();
    dirty.dedup();
    let input_len = dirty.len();
    // Contents or viewers of either half affect both halves' comparator/lid
    // output, but unrelated nearby single containers remain asleep.
    for index in 0..input_len {
        let (x, y, z) = dirty[index];
        let pos = BlockPos { x, y, z };
        if let Some((_, partner)) =
            mc_placement::chests::storage_partner(&state.registry.blocks, pos, &|cell| {
                state.world.block_at(cell.x, cell.y, cell.z)
            })
        {
            let cell = (partner.x, partner.y, partner.z);
            if dirty[..input_len].binary_search(&cell).is_err() {
                dirty.push(cell);
            }
        }
    }
    if dirty.len() != input_len {
        dirty.sort_unstable();
        dirty.dedup();
    }
    #[cfg(test)]
    {
        state.redstone.signal_recomputes = 0;
    }
    for &(x, y, z) in &dirty {
        let pos = BlockPos { x, y, z };
        if state.block_entities.contains_key(&(x, y, z)) {
            #[cfg(test)]
            {
                state.redstone.signal_recomputes += 1;
            }
            let level = u16::from(containers::signal(state, pos)) << 8
                | u16::from(chest_viewers(state, pos));
            if state.redstone.signals.insert((x, y, z), level) != Some(level) {
                wake.push(pos);
            }
        } else if state.redstone.signals.remove(&(x, y, z)).is_some() {
            wake.push(pos);
        }
    }
    dirty.clear();
    state.redstone.dirty_signals = dirty;
}

fn hydrate(state: &mut TickState) {
    let stamp = (state.world.active_revision(), state.world.resident_count());
    if state.redstone.hydrated == Some(stamp) {
        // Every resident was scanned. The storage owner imports scheduled ticks
        // when draining hydration; only edits since that drain can add work.
        // Keep the old column order for the scheduler's sequence numbers.
        let mut pending: Vec<_> = state
            .world
            .pending_hydration_chunks()
            .filter(|chunk| !chunk.scheduled_block_ticks().is_empty())
            .collect();
        pending.sort_unstable_by_key(|chunk| (chunk.pos.x, chunk.pos.z));
        for chunk in pending {
            state.block_ticks.hydrate_chunk(chunk, state.tick);
        }
        return;
    }
    let mut boundary_updates = Vec::new();
    state.redstone.signal_residents.retain(|cp| {
        if state.world.has_chunk(cp.x, cp.z) {
            true
        } else {
            state.redstone.cables.evict(*cp, &mut boundary_updates);
            state.block_entities.mark_chunk_dirty(*cp);
            false
        }
    });
    let mut pending: Vec<ChunkPos> = state
        .world
        .chunks()
        .filter(|chunk| {
            !chunk.scheduled_block_ticks().is_empty()
                || !(state.redstone.signal_residents.contains(&chunk.pos)
                    && state.redstone.loaded.contains(&chunk.pos))
        })
        .map(|chunk| chunk.pos)
        .collect();
    pending.sort_unstable_by_key(|pos| (pos.x, pos.z));
    if !pending.is_empty() && state.redstone.scan_states.is_empty() {
        state.redstone.scan_states = state
            .registry
            .blocks
            .states()
            .map(|block| {
                let path = block.block.id.path();
                reactive(path)
                    || path == "tnt"
                    || crate::command_blocks::is_block(path)
                    || state.registry.carrier_blocks.redstone_conductor(block.id.0)
            })
            .collect();
    }
    for cp in pending {
        let Some(chunk) = state.world.chunk(cp) else {
            continue;
        };
        state.block_ticks.hydrate_chunk(chunk, state.tick);
        let admitted = state.redstone.signal_residents.insert(cp);
        if admitted {
            state.block_entities.mark_chunk_dirty(cp);
            state.redstone.cables.boundary(cp, &mut boundary_updates);
        }
        let first = state.redstone.loaded.insert(cp);
        let carriers = &state.registry.carrier_blocks;
        if !(first || admitted && carriers.has_redstone_conductors()) {
            continue;
        }
        // One initial scan at residency acquisition; steady-state is event driven.
        //
        // Bottleneck: about 4,000 cells per non-empty section, each resolved to
        // its block path and matched against about forty names, for every chunk
        // that turns resident (tail spikes of up to several ms per tick).
        // Boundary: `scan_states` answers the same predicate per state id, so
        // a section whose palette holds no wanted state cannot match any cell
        // and is skipped, and the cells of the others are tested by table
        // lookup; the visited cells and their order are unchanged. Effect: the
        // scan reads one palette per section instead of every cell. Removal:
        // resolve `by_id(id)` and match its path per cell again.
        let scan = &state.redstone.scan_states;
        // On readmission only rebuild transient cable power, never replay the
        // lifetime reactive scan or the other components' initial ticks.
        let wanted = |id: BlockStateId| {
            if first {
                scan.get(id.0 as usize).copied().unwrap_or(false)
            } else {
                carriers.redstone_conductor(id.0)
            }
        };
        let mut cells = Vec::new();
        for (index, section) in chunk.sections.iter().enumerate() {
            let holds = match section.palette() {
                Some(palette) => palette.iter().copied().any(wanted),
                None => wanted(section.get(0, 0, 0)),
            };
            if section.is_empty() || !holds {
                continue;
            }
            for y in 0..16 {
                for z in 0..16 {
                    for x in 0..16 {
                        if wanted(section.get(x, y, z)) {
                            cells.push(BlockPos {
                                x: cp.x * 16 + i32::from(x),
                                y: chunk.geometry().min_y() + index as i32 * 16 + i32::from(y),
                                z: cp.z * 16 + i32::from(z),
                            });
                        }
                    }
                }
            }
        }
        for cell in cells {
            if first {
                crate::tnt::changed(state, cell);
                crate::command_blocks::changed(state, cell);
                containers::register(state, cell);
            } else {
                // An adjacent consumer may still be lit from before eviction,
                // even when the rebuilt cable stays at zero.
                cables::wake_outputs(state, cell);
            }
            schedule_cell(state, cell, 1, 0);
        }
    }
    boundary_updates.sort_unstable_by_key(|p| (p.x, p.y, p.z));
    boundary_updates.dedup();
    for pos in boundary_updates {
        cables::notify(state, pos);
    }
    state.redstone.hydrated = Some(stamp);
}
fn tick_cell(
    state: &mut TickState,
    writes: &mut Vec<(BlockPos, u32)>,
    spawned: &mut Vec<EntityId>,
    tick: ScheduledBlockTick,
    registry: &crate::registry::CoreRegistry,
    wires: &mut WirePass,
    entity_query: &mut entity_query::EntityQuery,
) {
    let pos = tick.pos;
    rails::reshape(state, writes, pos);
    let Some(id) = state.world.block_at(pos.x, pos.y, pos.z) else {
        return;
    };
    let Some(block) = registry.blocks.by_id(BlockStateId(id)) else {
        return;
    };
    let path = block.block.id.path();
    match path {
        _ if crate::falling::gravity(&registry.blocks, id) => {
            crate::falling::scheduled(state, pos, writes, spawned);
        }
        _ if path.ends_with("lightning_rod") => {
            if tick.priority == 4 {
                change(state, writes, pos, "powered", "false");
            }
        }
        "command_block" | "repeating_command_block" => state.command_blocks_due.push(pos),
        _ if path == "redstone_wire" || registry.carrier_blocks.redstone_conductor(id) => {
            if wires.settled.contains(&pos) {
                return;
            }
            if wires.remaining == 0 {
                schedule_cell(state, pos, 1, 0);
                return;
            }
            let read = Read(state);
            let mut plan = planning::Settle::new(&state.registry.blocks, &read);
            let (frontier, levels) = plan.wire_component(pos, wires);
            let edits = plan.into_edits();
            let changed = !edits.is_empty() || !levels.is_empty();
            for edit in edits {
                set(state, writes, edit.pos, edit.new_state.0);
            }
            cables::publish(state, levels);
            if changed {
                for cell in frontier {
                    schedule_cell(state, cell, 1, 0);
                }
            }
        }
        "repeater" => {
            let Some(d) = prop(block, "facing").and_then(facing_delta) else {
                return;
            };
            let sides = if d.0 == 0 {
                [(-1, 0, 0), (1, 0, 0)]
            } else {
                [(0, 0, -1), (0, 0, 1)]
            };
            let locked = sides
                .into_iter()
                .filter_map(|d| offset(pos, d))
                .any(|side| {
                    at(state, side)
                        .is_some_and(|b| matches!(b.block.id.path(), "repeater" | "comparator"))
                        && output(state, side, pos) > 0
                });
            let powered = prop(block, "powered") == Some("true");
            let input = offset(pos, d).map_or(0, |back| signal::diode_input(state, back, pos)) > 0;
            let delay = prop(block, "delay")
                .and_then(|p| p.parse::<u64>().ok())
                .unwrap_or(1)
                * 2;
            change(
                state,
                writes,
                pos,
                "locked",
                if locked { "true" } else { "false" },
            );
            if !locked {
                if tick.priority == 1 && (!powered || !input) {
                    change(
                        state,
                        writes,
                        pos,
                        "powered",
                        if powered { "false" } else { "true" },
                    );
                    if !powered && !input {
                        schedule_cell(state, pos, delay, 1);
                    }
                } else if tick.priority != 1 && input != powered {
                    schedule_cell(state, pos, delay, 1);
                }
            }
        }
        "redstone_torch" | "redstone_wall_torch" => {
            let support = if let Some(d) = prop(block, "facing").and_then(facing_delta) {
                offset(pos, (-d.0, -d.1, -d.2))
            } else {
                offset(pos, (0, -1, 0))
            };
            let lit = support.is_none_or(|p| {
                NEIGHBOURS
                    .into_iter()
                    .filter_map(|d| offset(p, d))
                    .filter(|p| *p != pos)
                    .all(|source| output(state, source, p) == 0)
            });
            if (prop(block, "lit") == Some("true")) != lit {
                if tick.priority == 1 {
                    change(
                        state,
                        writes,
                        pos,
                        "lit",
                        if lit { "true" } else { "false" },
                    );
                } else {
                    schedule_cell(state, pos, 2, 1);
                }
            }
        }
        "observer" => {
            if tick.priority == 2 {
                change(state, writes, pos, "powered", "true");
                schedule_cell(state, pos, 2, 4);
            } else if tick.priority == 4 {
                change(state, writes, pos, "powered", "false");
            }
        }
        "lectern" => {
            if tick.priority == 4 {
                change(state, writes, pos, "powered", "false");
            }
        }
        "target" => {
            if tick.priority == 4 {
                change(state, writes, pos, "power", "0");
            }
        }
        _ if path.ends_with("lightning_rod") => {
            if tick.priority == 4 {
                change(state, writes, pos, "powered", "false");
            }
        }
        "comparator" => comparator_tick(state, writes, pos, tick.priority),
        "daylight_detector" => {
            let level = signal::daylight(state, pos, prop(block, "inverted") == Some("true"));
            change(state, writes, pos, "power", &level.to_string());
            // Periodic recheck on its own priority: an explicit wake
            // (schedule priority 0) must never be swallowed by the queued
            // 20-tick recheck — weather changes resample promptly.
            schedule_cell(state, pos, 20, 1);
        }
        // PathBlock.tick converts unconditionally, even if the cover was
        // removed. The due queue already checked that the path still exists.
        "dirt_path" => set(state, writes, pos, registry.states.dirt),
        "twisting_vines" | "twisting_vines_plant" => {
            if !registry.plant_rules().can_stand(state, id, pos)
                && !crate::plugin_player::protects_cell(state, pos)
                && state.pop_block_loot(pos, id, spawned)
            {
                set(state, writes, pos, registry.states.air);
            }
        }
        "composter" => {
            crate::composter::mature(state, pos, writes);
        }
        "big_dripleaf" => big_dripleaf::scheduled(state, pos, writes),
        "fire" | "soul_fire" => {
            crate::fire::scheduled_tick(state, pos, writes, spawned);
        }
        "turtle_egg" | "sniffer_egg" | "frogspawn" => {
            crate::eggs::scheduled_tick(state, pos, writes, spawned);
        }
        "frosted_ice" => {
            crate::enchantment_locations::scheduled(state, pos, writes);
        }
        _ if path.ends_with("_leaves") => {
            crate::leaves::scheduled(state, pos, writes);
        }
        "piston" | "sticky_piston" => {
            // The planner validates the entire move before publishing any cell.
            let powered = piston_powered(state, pos, prop(block, "facing").unwrap_or("north"));
            let read = Read(state);
            let mut plan = planning::Settle::new(&state.registry.blocks, &read);
            match piston::plan_move(&mut plan, pos, block, path == "sticky_piston", powered) {
                Ok(motion) => {
                    piston::apply_edits(state, writes, spawned, plan.into_edits(), motion);
                }
                Err(piston::Refusal::Unloaded(_)) => schedule_cell(state, pos, 1, 0),
                Err(_) => {}
            }
        }
        "crafter" => crate::crafter::scheduled(state, pos, tick.priority, writes, spawned),
        _ if crate::shelf::is_shelf(path) => crate::shelf::scheduled(state, pos, writes),
        "dispenser" | "dropper" => {
            let powered = power_at(state, pos) > 0 || quasi_connected(state, pos);
            let triggered = prop(block, "triggered") == Some("true");
            containers::register(state, pos);
            if tick.priority == 5 {
                containers::trigger(state, pos, writes, spawned);
            } else if powered && !triggered {
                change(state, writes, pos, "triggered", "true");
                schedule_cell(state, pos, 4, 5);
            } else if !powered {
                change(state, writes, pos, "triggered", "false");
            }
        }
        "hopper" => {
            containers::register(state, pos);
            let enabled = power_at(state, pos) == 0;
            change(
                state,
                writes,
                pos,
                "enabled",
                if enabled { "true" } else { "false" },
            );
        }
        "redstone_lamp" => {
            let powered = power_at(state, pos) > 0;
            if powered {
                change(state, writes, pos, "lit", "true");
            } else if tick.priority == 6 {
                change(state, writes, pos, "lit", "false");
            } else if prop(block, "lit") == Some("true") {
                schedule_cell(state, pos, 4, 6);
            }
        }
        _ if path.ends_with("copper_bulb") => {
            let powered = power_at(state, pos) > 0;
            if powered && prop(block, "powered") != Some("true") {
                change(
                    state,
                    writes,
                    pos,
                    "lit",
                    if prop(block, "lit") == Some("true") {
                        "false"
                    } else {
                        "true"
                    },
                );
            }
            change(
                state,
                writes,
                pos,
                "powered",
                if powered { "true" } else { "false" },
            );
        }
        _ if path.ends_with("_button") => {
            let wooden = !matches!(path, "stone_button" | "polished_blackstone_button");
            let arrow = wooden
                && entity_query.count(
                    state,
                    [f64::from(pos.x), f64::from(pos.y), f64::from(pos.z)],
                    [
                        f64::from(pos.x) + 1.0,
                        f64::from(pos.y) + 1.0,
                        f64::from(pos.z) + 1.0,
                    ],
                    1,
                    |slot| {
                        let crate::entities::EntityKind::Mob { type_id } =
                            state.entities.body(slot).kind
                        else {
                            return false;
                        };
                        mc_data::entity_types::entity_type_contract_26_1_2_by_protocol_id(type_id)
                            .is_some_and(|entity| {
                                matches!(
                                    entity.name,
                                    "minecraft:arrow" | "minecraft:spectral_arrow"
                                )
                            })
                    },
                ) > 0;
            if arrow {
                change(state, writes, pos, "powered", "true");
                schedule_cell(state, pos, 30, 3);
            } else if tick.priority == 3 {
                change(state, writes, pos, "powered", "false");
            }
            if wooden && !arrow && (prop(block, "powered") != Some("true") || tick.priority == 3) {
                schedule_cell(state, pos, 10, 0);
            }
        }
        _ if path.ends_with("_pressure_plate") || path == "detector_rail" => {
            // An idle poll left over from an earlier wake must not shorten
            // the 20-tick pressed tail.
            if tick.priority == 7
                && (prop(block, "powered") == Some("true")
                    || prop(block, "power").is_some_and(|power| power != "0"))
            {
                return;
            }
            let limit = match path {
                "heavy_weighted_pressure_plate" => 150,
                "light_weighted_pressure_plate" => 15,
                _ => 1,
            };
            let count = entity_query.count(
                state,
                [
                    f64::from(pos.x) + 0.125,
                    f64::from(pos.y),
                    f64::from(pos.z) + 0.125,
                ],
                [
                    f64::from(pos.x) + 0.875,
                    f64::from(pos.y) + if path == "detector_rail" { 0.8 } else { 0.25 },
                    f64::from(pos.z) + 0.875,
                ],
                limit,
                |slot| {
                    let body = state.entities.body(slot);
                    if path == "detector_rail" {
                        let crate::entities::EntityKind::Mob { type_id } = body.kind else {
                            return false;
                        };
                        mc_data::entity_types::entity_type_contract_26_1_2_by_protocol_id(type_id)
                            .is_some_and(|entity| entity.name.ends_with("minecart"))
                    } else {
                        !matches!(
                            path,
                            "stone_pressure_plate" | "polished_blackstone_pressure_plate"
                        ) || matches!(
                            body.kind,
                            crate::entities::EntityKind::Player { .. }
                                | crate::entities::EntityKind::Mob { .. }
                        )
                    }
                },
            );
            let level = if path == "heavy_weighted_pressure_plate" {
                count.div_ceil(10).min(15)
            } else if path == "light_weighted_pressure_plate" {
                count.min(15)
            } else {
                usize::from(count > 0) * 15
            };
            if prop(block, "power").is_some() {
                change(state, writes, pos, "power", &level.to_string());
            } else {
                change(
                    state,
                    writes,
                    pos,
                    "powered",
                    if level > 0 { "true" } else { "false" },
                );
            }
            schedule_cell(
                state,
                pos,
                if level > 0 { 20 } else { 10 },
                if level > 0 { 0 } else { 7 },
            );
        }
        "powered_rail" | "activator_rail" => {
            let powered = rails::powered(state, pos);
            change(
                state,
                writes,
                pos,
                "powered",
                if powered { "true" } else { "false" },
            );
        }
        _ if path.ends_with("_door")
            || path.ends_with("_trapdoor")
            || path.ends_with("_fence_gate") =>
        {
            let mut powered = power_at(state, pos) > 0;
            let pair = if path.ends_with("_door") {
                prop(block, "half")
                    .and_then(|half| {
                        offset(
                            pos,
                            if half == "lower" {
                                (0, 1, 0)
                            } else {
                                (0, -1, 0)
                            },
                        )
                    })
                    .filter(|other| at(state, *other).is_some_and(|b| b.block.id.path() == path))
            } else {
                None
            };
            if let Some(other) = pair {
                powered |= power_at(state, other) > 0;
            }
            if prop(block, "powered") == Some(if powered { "false" } else { "true" }) {
                for cell in std::iter::once(pos).chain(pair) {
                    change(
                        state,
                        writes,
                        cell,
                        "powered",
                        if powered { "true" } else { "false" },
                    );
                    change(
                        state,
                        writes,
                        cell,
                        "open",
                        if powered { "true" } else { "false" },
                    );
                }
            }
        }
        "note_block" => {
            let powered = power_at(state, pos) > 0;
            let rising = powered && prop(block, "powered") != Some("true");
            let above_instrument = offset(pos, (0, 1, 0))
                .and_then(|cell| at(state, cell))
                .map(|block| mc_data::block_facts::note_instrument(&block.block.id));
            let instrument = above_instrument
                .filter(|instrument| works_above(instrument))
                .unwrap_or_else(|| {
                    let below = offset(pos, (0, -1, 0))
                        .and_then(|cell| at(state, cell))
                        .map_or("harp", |block| {
                            mc_data::block_facts::note_instrument(&block.block.id)
                        });
                    if works_above(below) { "harp" } else { below }
                });
            change(state, writes, pos, "instrument", instrument);
            change(
                state,
                writes,
                pos,
                "powered",
                if powered { "true" } else { "false" },
            );
            if rising && let Some(block_state) = state.world.block_at(pos.x, pos.y, pos.z) {
                try_play_note(state, pos, block_state, None);
            }
        }
        _ => {}
    }
}

fn works_above(instrument: &str) -> bool {
    matches!(
        instrument,
        "zombie" | "skeleton" | "creeper" | "dragon" | "wither_skeleton" | "piglin" | "custom_head"
    )
}

/// Handles a note block even when its sound is blocked. Vanilla queues
/// action/parameter 0/0; NoteBlock.triggerEvent reads the note and instrument.
pub(crate) fn try_play_note(
    state: &mut TickState,
    pos: BlockPos,
    block_state: u32,
    source: Option<mc_domain::EntityId>,
) -> bool {
    let Some(block) = state
        .registry
        .blocks
        .by_id(BlockStateId(block_state))
        .filter(|block| block.block.id.path() == "note_block")
    else {
        return false;
    };
    let instrument = prop(block, "instrument").unwrap_or("harp");
    let above = offset(pos, (0, 1, 0)).and_then(|above| at(state, above));
    if !works_above(instrument)
        && above
            .is_none_or(|above| !matches!(above.block.id.path(), "air" | "cave_air" | "void_air"))
    {
        return true;
    }
    let Ok(block_id) = u32::try_from(block.block.raw_id) else {
        return true;
    };
    let mut viewers = std::mem::take(&mut state.redstone.event_viewers);
    viewers.clear();
    viewers.extend(state.players.iter().filter_map(|(id, player)| {
        let slot = state.entities.slot_of(*id)?;
        let p = state.entities.pos(slot);
        let distance = (p[0] - f64::from(pos.x)).powi(2)
            + (p[1] - f64::from(pos.y)).powi(2)
            + (p[2] - f64::from(pos.z)).powi(2);
        (distance < 64.0 * 64.0).then_some(player.connection)
    }));
    for connection in viewers.drain(..) {
        state.push_player(
            connection,
            crate::boundary::PlayerChange::BlockEvent {
                position: pos,
                block: block_id,
                state: block_state,
                action: 0,
                parameter: 0,
            },
        );
    }
    state.redstone.event_viewers = viewers;
    crate::allay::note_played(state, pos);
    crate::vibration::emit(
        state,
        crate::vibration::centre(pos),
        crate::vibration::GameEvent::NoteBlockPlay,
        source,
    );
    true
}

/// Queues the vanilla bell block action and positional sound for nearby players.
pub(crate) fn ring_bell(
    state: &mut TickState,
    position: BlockPos,
    block: u32,
    block_state: u32,
    parameter: u8,
) {
    let mut viewers = std::mem::take(&mut state.redstone.event_viewers);
    viewers.clear();
    viewers.extend(state.players.iter().filter_map(|(id, player)| {
        let slot = state.entities.slot_of(*id)?;
        let player_position = state.entities.pos(slot);
        let distance = (player_position[0] - f64::from(position.x)).powi(2)
            + (player_position[1] - f64::from(position.y)).powi(2)
            + (player_position[2] - f64::from(position.z)).powi(2);
        (distance < 64.0 * 64.0).then_some(player.connection)
    }));
    for connection in viewers.drain(..) {
        state.push_player(
            connection,
            crate::boundary::PlayerChange::BlockEvent {
                position,
                block,
                state: block_state,
                action: 1,
                parameter,
            },
        );
        state.push_player(
            connection,
            crate::boundary::PlayerChange::BellRung { position },
        );
    }
    state.redstone.event_viewers = viewers;
}
fn comparator_output(state: &TickState, pos: BlockPos) -> u8 {
    let Some(chunk) = state.world.chunk(ChunkPos {
        x: pos.x.div_euclid(16),
        z: pos.z.div_euclid(16),
    }) else {
        return 0;
    };
    let Some(bytes) = chunk.block_entities.get(&pos) else {
        return 0;
    };
    let Ok(mc_nbt::Tag::Compound(fields)) = mc_nbt::read_network(&mut bytes.as_slice()) else {
        return 0;
    };
    fields
        .iter()
        .find_map(|(name, tag)| {
            if name == "OutputSignal" {
                if let mc_nbt::Tag::Int(v) = tag {
                    Some((*v).clamp(0, 15) as u8)
                } else {
                    None
                }
            } else {
                None
            }
        })
        .unwrap_or(0)
}
fn comparator_level(state: &TickState, pos: BlockPos) -> Option<(u8, bool)> {
    let block = at(state, pos)?;
    if block.block.id != *COMPARATOR_ID {
        return None;
    }
    let d = prop(block, "facing").and_then(facing_delta)?;
    let mode = prop(block, "mode") == Some("subtract");
    let main = signal::comparator_input(state, pos, d);
    let sides = if d.0 == 0 {
        [(-1, 0, 0), (1, 0, 0)]
    } else {
        [(0, 0, -1), (0, 0, 1)]
    };
    let side = sides
        .into_iter()
        .filter_map(|d| offset(pos, d))
        .map(|p| signal::comparator_side(state, p, pos))
        .max()
        .unwrap_or(0);
    let level = if mode {
        main.saturating_sub(side)
    } else if main >= side {
        main
    } else {
        0
    };
    let changed = level != comparator_output(state, pos)
        || (prop(block, "powered") == Some("true")) != (level > 0);
    Some((level, changed))
}
fn comparator_nbt(pos: BlockPos, level: u8) -> Option<Vec<u8>> {
    let fields = vec![
        (
            "id".into(),
            mc_nbt::Tag::String(COMPARATOR_ID.as_str().into()),
        ),
        ("x".into(), mc_nbt::Tag::Int(pos.x)),
        ("y".into(), mc_nbt::Tag::Int(pos.y)),
        ("z".into(), mc_nbt::Tag::Int(pos.z)),
        ("OutputSignal".into(), mc_nbt::Tag::Int(i32::from(level))),
    ];
    let mut bytes = Vec::new();
    mc_nbt::write_network(&mut bytes, &mc_nbt::Tag::Compound(fields)).ok()?;
    Some(bytes)
}
fn comparator_tick(
    state: &mut TickState,
    writes: &mut Vec<(BlockPos, u32)>,
    pos: BlockPos,
    priority: i32,
) {
    let Some((level, changed)) = comparator_level(state, pos) else {
        return;
    };
    if !changed {
        return;
    }
    if priority != 1 {
        schedule_cell(state, pos, 2, 1);
        return;
    }
    change(
        state,
        writes,
        pos,
        "powered",
        if level > 0 { "true" } else { "false" },
    );
    if let Some(bytes) = comparator_nbt(pos, level) {
        state
            .world
            .set_opaque_block_entity(pos, Some(bytes.clone()));
        state.opaque_changes.push((pos, Some(bytes)));
    }
    neighbours(
        state,
        &[(pos, state.world.block_at(pos.x, pos.y, pos.z).unwrap_or(0))],
    );
}
/// Settle only comparators causally reading a cell changed while its chunk
/// was cold. The caller materialized the radius-three chunk neighbourhood and
/// hydrated block entities. Derived caches that a cold materialized chunk
/// cannot provide are never invented: such a comparator stays untouched and
/// receives a normal scheduled tick instead.
const CHECKPOINT_COMPARATOR_UPDATE_LIMIT: usize = 4096;

pub(crate) fn settle_checkpoint_comparators(state: &mut TickState, sources: &[BlockPos]) -> bool {
    settle_checkpoint_comparators_with_limit(state, sources, CHECKPOINT_COMPARATOR_UPDATE_LIMIT)
}

pub(crate) fn settle_checkpoint_comparators_with_limit(
    state: &mut TickState,
    sources: &[BlockPos],
    update_limit: usize,
) -> bool {
    // A changed cold cell can feed a dust/carrier network whose comparator is
    // outside the local scan box. Wake the adjacent network cells so the next
    // normal tick propagates through the connected component.
    for &source in sources {
        if checkpoint_derived_network_cell(state, source) {
            schedule_cell(state, source, 1, 0);
        }
        for delta in NEIGHBOURS {
            let Some(cell) = offset(source, delta) else {
                continue;
            };
            if checkpoint_derived_network_cell(state, cell) {
                schedule_cell(state, cell, 1, 0);
            }
        }
    }
    let mut changed_cells: BTreeSet<(i32, i32, i32)> =
        sources.iter().map(|pos| (pos.x, pos.y, pos.z)).collect();
    let mut writes = Vec::new();
    let mut opaque_writes: Vec<(BlockPos, Vec<u8>)> = Vec::new();
    let mut applied: Vec<(BlockPos, u32, Option<Vec<u8>>, bool)> = Vec::new();
    let mut updates = 0usize;
    while let Some((cell_x, cell_y, cell_z)) = changed_cells.pop_first() {
        let cell = BlockPos {
            x: cell_x,
            y: cell_y,
            z: cell_z,
        };
        let mut dirty = BTreeSet::new();
        for dy in -1..=1 {
            for dx in -3..=3 {
                for dz in -3..=3 {
                    let (Some(x), Some(y), Some(z)) = (
                        cell.x.checked_add(dx),
                        cell.y.checked_add(dy),
                        cell.z.checked_add(dz),
                    ) else {
                        continue;
                    };
                    let pos = BlockPos { x, y, z };
                    if at(state, pos).is_some_and(|block| block.block.id == *COMPARATOR_ID)
                        && comparator_reads_changed_cell(state, pos, cell)
                    {
                        dirty.insert((pos.x, pos.y, pos.z));
                    }
                }
            }
        }
        for (pos_x, pos_y, pos_z) in dirty {
            let pos = BlockPos {
                x: pos_x,
                y: pos_y,
                z: pos_z,
            };
            // A cold write changed a cell this comparator reads. Schedule it
            // like a normal neighbour update even when the checkpoint settles
            // its immediate persisted value below.
            schedule_cell(state, pos, 1, 0);
            if !checkpoint_comparator_inputs_ready(state, pos) {
                // The cold chunk lacks a derived cache (carrier cable power,
                // active sculk entry, or a trapped-chest viewer count). Do not
                // clear a persisted comparator from absent cache state.
                continue;
            }
            let Some((level, changed)) = comparator_level(state, pos) else {
                continue;
            };
            if !changed {
                continue;
            }
            let powered = if level > 0 { "true" } else { "false" };
            let updated = at(state, pos)
                .and_then(|block| sibling(&state.registry.blocks, block, "powered", powered))
                .map(|block| block.0);
            let Some(updated) = updated else {
                continue;
            };
            let old_block = state.world.block_at(pos.x, pos.y, pos.z).unwrap_or(0);
            let old_opaque = state
                .world
                .chunk(ChunkPos {
                    x: pos.x.div_euclid(16),
                    z: pos.z.div_euclid(16),
                })
                .and_then(|chunk| chunk.block_entities.get(&pos).cloned());
            state.world.set_block_catch_up(pos.x, pos.y, pos.z, updated);
            let mut wrote_nbt = false;
            if let Some(bytes) = comparator_nbt(pos, level) {
                state
                    .world
                    .set_opaque_block_entity(pos, Some(bytes.clone()));
                opaque_writes.push((pos, bytes));
                wrote_nbt = true;
            }
            applied.push((pos, old_block, old_opaque, wrote_nbt));
            writes.push((pos, updated));
            changed_cells.insert((pos.x, pos.y, pos.z));
            updates += 1;
            if updates > update_limit {
                for (cell, old_block, old_opaque, wrote_nbt) in applied.into_iter().rev() {
                    state
                        .world
                        .set_block_catch_up(cell.x, cell.y, cell.z, old_block);
                    if wrote_nbt {
                        state.world.set_opaque_block_entity(cell, old_opaque);
                    }
                }
                return false;
            }
        }
    }
    for (pos, bytes) in opaque_writes {
        state.opaque_changes.push((pos, Some(bytes)));
    }
    if !writes.is_empty() {
        neighbours(state, &writes);
    }
    true
}

fn checkpoint_is_analog_path(path: &str) -> bool {
    matches!(
        path,
        "cauldron"
            | "water_cauldron"
            | "powder_snow_cauldron"
            | "lava_cauldron"
            | "composter"
            | "cake"
            | "beehive"
            | "bee_nest"
            | "sculk_sensor"
            | "calibrated_sculk_sensor"
            | "jukebox"
            | "lectern"
            | "chiseled_bookshelf"
    ) || path.ends_with("copper_bulb")
        || containers::has_analog_output(path)
}

fn checkpoint_analog_ready(state: &TickState, pos: BlockPos) -> bool {
    let Some(block) = at(state, pos) else {
        return true;
    };
    match block.block.id.path() {
        "sculk_sensor" | "calibrated_sculk_sensor" => {
            crate::sculk::checkpoint_comparator_ready(state, pos)
        }
        // Lectern and jukebox caches are decoded by
        // sync_chunk_block_entities before settlement runs.
        _ => true,
    }
}

fn checkpoint_weak_source_ready(state: &TickState, pos: BlockPos) -> bool {
    let Some(block) = at(state, pos) else {
        return true;
    };
    let path = block.block.id.path();
    if path == "trapped_chest" {
        // Viewer counts live in state.open_containers and are not persisted
        // with a cold chunk; menus may remain open across eviction.
        return false;
    }
    if path == "redstone_wire" {
        // Dust power is a propagated intermediate, not a cold-source value.
        return false;
    }
    !state.registry.carrier_blocks.redstone_conductor(block.id.0)
}

fn checkpoint_side_ready(state: &TickState, pos: BlockPos) -> bool {
    let Some(block) = at(state, pos) else {
        return true;
    };
    let path = block.block.id.path();
    if path == "redstone_wire" {
        return false;
    }
    !state.registry.carrier_blocks.redstone_conductor(block.id.0)
}

fn checkpoint_conductor_far_ready(state: &TickState, back: BlockPos, d: (i32, i32, i32)) -> bool {
    let Some(far) = offset(back, d) else {
        return true;
    };
    let Some(block) = at(state, far) else {
        return true;
    };
    let path = block.block.id.path();
    if checkpoint_is_analog_path(path) {
        return checkpoint_analog_ready(state, far);
    }
    // Otherwise comparator_input reads an item frame from state.entities, the
    // recovery-restored entity population, never a chunk-local cache.
    true
}

fn checkpoint_back_ready(state: &TickState, back: BlockPos, d: (i32, i32, i32)) -> bool {
    let Some(block) = at(state, back) else {
        return true;
    };
    let path = block.block.id.path();
    if checkpoint_is_analog_path(path) {
        return checkpoint_analog_ready(state, back);
    }
    if state.registry.carrier_blocks.redstone_conductor(block.id.0) {
        return false;
    }
    if path == "redstone_wire" {
        return false;
    }
    if !checkpoint_weak_source_ready(state, back) {
        return false;
    }
    if !signal::conductor(block) {
        return true;
    }
    for delta in NEIGHBOURS {
        let Some(neighbor) = offset(back, delta) else {
            continue;
        };
        let Some(nblock) = at(state, neighbor) else {
            continue;
        };
        if !signal::strong_directed(nblock, neighbor, back, true) {
            continue;
        }
        if !checkpoint_weak_source_ready(state, neighbor) {
            return false;
        }
    }
    checkpoint_conductor_far_ready(state, back, d)
}

fn checkpoint_comparator_inputs_ready(state: &TickState, pos: BlockPos) -> bool {
    let Some(block) = at(state, pos) else {
        return false;
    };
    if block.block.id != *COMPARATOR_ID {
        return false;
    }
    let Some(d) = prop(block, "facing").and_then(facing_delta) else {
        return false;
    };
    let Some(back) = offset(pos, d) else {
        return true;
    };
    let sides = if d.0 == 0 {
        [(-1, 0, 0), (1, 0, 0)]
    } else {
        [(0, 0, -1), (0, 0, 1)]
    };
    for side in sides {
        let Some(cell) = offset(pos, side) else {
            continue;
        };
        if !checkpoint_side_ready(state, cell) {
            return false;
        }
    }
    checkpoint_back_ready(state, back, d)
}

fn adjacent_container_neighbor(state: &TickState, container: BlockPos, changed: BlockPos) -> bool {
    if container.y != changed.y {
        return false;
    }
    let dx = (container.x - changed.x).abs();
    let dz = (container.z - changed.z).abs();
    if dx + dz != 1 {
        return false;
    }
    at(state, container).is_some_and(|block| containers::has_analog_output(block.block.id.path()))
}

fn checkpoint_derived_network_cell(state: &TickState, cell: BlockPos) -> bool {
    let Some(block) = at(state, cell) else {
        return false;
    };
    block.block.id == *REDSTONE_WIRE_ID
        || state.registry.carrier_blocks.redstone_conductor(block.id.0)
}

fn comparator_reads_changed_cell(state: &TickState, pos: BlockPos, changed: BlockPos) -> bool {
    let Some(block) = at(state, pos) else {
        return false;
    };
    let Some(d) = prop(block, "facing").and_then(facing_delta) else {
        return false;
    };
    let Some(back) = offset(pos, d) else {
        return false;
    };
    if back == changed {
        return true;
    }
    let sides = if d.0 == 0 {
        [(-1, 0, 0), (1, 0, 0)]
    } else {
        [(0, 0, -1), (0, 0, 1)]
    };
    if sides
        .into_iter()
        .filter_map(|delta| offset(pos, delta))
        .any(|cell| cell == changed || checkpoint_derived_network_cell(state, cell))
    {
        return true;
    }
    if adjacent_container_neighbor(state, back, changed) {
        return true;
    }
    let Some(back_block) = at(state, back) else {
        return false;
    };
    // A carrier/dust network can be arbitrarily multi-hop from the cold
    // change. Within the local scan box every such comparator is selected
    // conservatively; readiness below withholds its stale derived cache and
    // the scheduled network tick repairs it.
    if checkpoint_derived_network_cell(state, back) {
        return true;
    }
    let Some(far) = offset(back, d) else {
        return false;
    };
    if far == changed {
        return true;
    }
    if !signal::conductor(back_block) {
        return false;
    }
    if NEIGHBOURS
        .into_iter()
        .filter_map(|delta| offset(back, delta))
        .any(|cell| cell == changed)
    {
        return true;
    }
    adjacent_container_neighbor(state, far, changed)
}
