//! Air-breathing swimming companions, Grace and exact-stack fish feeding.
use crate::effects::{ActiveEffect, EffectId};
use crate::entities::EntitySlot;
use crate::intent::{Footprint, Intent, IntentKind, InvClaim};
use crate::tick::TickState;
use mc_domain::{EntityId, Hand};
use mc_nbt::Tag;
use mc_physics::mth::floor_i32;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DolphinState {
    pub got_fish: bool,
}

static DOLPHIN_TYPE: std::sync::LazyLock<Option<u32>> =
    std::sync::LazyLock::new(|| crate::piglin::type_id_of("minecraft:dolphin"));

pub(crate) fn is_dolphin(type_id: u32) -> bool {
    Some(type_id) == *DOLPHIN_TYPE
}

fn dolphin_slots(state: &TickState) -> impl Iterator<Item = EntitySlot> + '_ {
    DOLPHIN_TYPE
        .iter()
        .flat_map(move |&ty| state.entities.mob_slots(ty))
}

/// Whether the chunk holding `pos` is loaded and active in this world.
fn active(state: &TickState, pos: [f64; 3]) -> bool {
    state.world.is_active(
        floor_i32(pos[0]).div_euclid(16),
        floor_i32(pos[2]).div_euclid(16),
    )
}

/// Squared distance between two positions.
fn distance(pos: [f64; 3], other: [f64; 3]) -> f64 {
    pos.into_iter()
        .zip(other)
        .map(|(a, b)| (a - b).powi(2))
        .sum()
}
pub(crate) fn initialize(state: &mut TickState, slot: EntitySlot, type_id: u32) {
    if is_dolphin(type_id) {
        let (body, row) = state.entities.parts_mut(slot);
        body.air_supply = 4800;
        row.entity_life.dolphin = Some(DolphinState::default());
    }
}

/// A low-air dolphin surfaces before anything else; a fed dolphin follows its
/// treasure water waypoint through the normal entity step, then a wet player
/// (the Grace pass separately requires swimming), or a floating toy.
// Eight plain inputs of distinct kinds: the position, the air gate, the speed,
// the retained lead, two position iterators, the block probe and the registry.
// Same shape as `battle::combat`/`ender_chest` and not worth a struct.
#[allow(clippy::too_many_arguments)]
pub(crate) fn drive(
    pos: [f64; 3],
    air: i32,
    speed: f32,
    treasure: Option<[f64; 3]>,
    players: impl Iterator<Item = [f64; 3]>,
    toys: impl Iterator<Item = [f64; 3]>,
    block_at: &dyn Fn(i32, i32, i32) -> Option<u32>,
    registry: &crate::registry::CoreRegistry,
) -> Option<[f64; 3]> {
    if air < 140 {
        return Some([0.0, f64::from(speed).max(1.0), 0.0]);
    }
    let water = |p: [f64; 3]| {
        block_at(floor_i32(p[0]), floor_i32(p[1]), floor_i32(p[2]))
            .is_some_and(|id| registry.materials.classify(id) == mc_physics::BlockMaterial::Water)
    };
    let distance = |other: [f64; 3]| {
        pos.into_iter()
            .zip(other)
            .map(|(a, b)| (a - b).powi(2))
            .sum::<f64>()
    };
    if let Some(target) = treasure {
        if distance(target) < 2.25 {
            return Some([0.0; 3]);
        }
        return Some(mc_entity_motion::steer(
            mc_blueprint::MovementClass::Swimmer,
            pos,
            target,
            f64::from(speed) * 2.0,
        ));
    }
    let target = players
        .filter(|p| water(*p) && distance(*p) < 100.0)
        .min_by(|a, b| distance(*a).total_cmp(&distance(*b)))
        .or_else(|| {
            toys.filter(|p| water(*p) && distance(*p) < 100.0)
                .min_by(|a, b| distance(*a).total_cmp(&distance(*b)))
        })?;
    if distance(target) < 6.25 {
        return Some([0.0; 3]);
    }
    Some(mc_entity_motion::steer(
        mc_blueprint::MovementClass::Swimmer,
        pos,
        target,
        f64::from(speed) * 2.0,
    ))
}

pub(crate) fn run(state: &mut TickState) {
    if !state.tick.is_multiple_of(10) {
        return;
    }
    let dolphins: Vec<_> = dolphin_slots(state)
        .filter(|&slot| state.entities.body(slot).alive && !state.entities.row(slot).controls.no_ai)
        .map(|slot| state.entities.pos(slot))
        .filter(|pos| crate::conduit::water(state, *pos))
        .collect();
    if dolphins.is_empty() {
        treasure_search(state);
        return;
    }
    let players: Vec<_> = state.entities.player_slots().collect();
    for slot in players {
        let pos = state.entities.pos(slot);
        if !active(state, pos) {
            continue;
        }
        let body = state.entities.body(slot);
        let row = state.entities.row(slot);
        let entity = body.id;
        let Some(player) = state.players.get(&entity) else {
            continue;
        };
        if !body.alive
            || player.spectator()
            || player.vitals.is_dead()
            || !(player.sprinting || row.appearance.pose == 3)
            || !crate::conduit::water(state, pos)
            || !dolphins.iter().any(|d| distance(pos, *d) < 100.0)
        {
            continue;
        }
        let player = state.players.get_mut(&entity).expect("swimmer");
        let connection = player.connection;
        let changes = player.give_effect(ActiveEffect::new(EffectId::DolphinsGrace, 100, 0));
        for change in changes {
            state.push_player(connection, change);
        }
        crate::effects::sync_appearance(state, entity);
    }
    treasure_search(state);
    if state.tick.is_multiple_of(40) {
        // Play by tossing the existing floating item; no pickup/drop duplication.
        for slot in play_slots(state, &dolphins) {
            let body = state.entities.body(slot);
            let pos = state.entities.pos(slot);
            if active(state, pos)
                && dolphins.iter().any(|d| distance(pos, *d) < 4.0)
                && crate::conduit::water(state, pos)
            {
                let sampler = crate::tick::TickSampler {
                    world: &state.world,
                    registry: &state.registry,
                };
                if let Some(moved) = mc_physics::resolve_collision_displacement(
                    &sampler,
                    mc_physics::Vec3::new(pos[0], pos[1], pos[2]),
                    mc_physics::Aabb {
                        half_width: body.half_width,
                        height: body.height,
                    },
                    mc_physics::Vec3::new(0.15, 0.2, 0.15),
                    false,
                    0.0,
                ) {
                    state.entities.set_pos(
                        slot,
                        [
                            pos[0] + moved.delta.x,
                            pos[1] + moved.delta.y,
                            pos[2] + moved.delta.z,
                        ],
                    );
                }
            }
        }
    }
}

/// A restored projectile can carry `row.item` without being an item entity.
/// Visit the nearby columns, not just item_slots. Finish the snapshot before
/// a toss can change a bucket; stale kind memberships can repeat a slot.
fn play_slots(state: &TickState, dolphins: &[[f64; 3]]) -> Vec<EntitySlot> {
    let columns = |v: f64| floor_i32(v - 2.0).div_euclid(16)..=floor_i32(v + 2.0).div_euclid(16);
    let mut seen = rustc_hash::FxHashSet::default();
    let mut slots = Vec::new();
    for &[x, _, z] in dolphins {
        for cx in columns(x) {
            for cz in columns(z) {
                let chunk = crate::boundary::ChunkPos { x: cx, z: cz };
                if seen.insert(chunk) {
                    state.entities.for_each_slot_in_chunk(chunk, |slot| {
                        let body = state.entities.body(slot);
                        if body.alive
                            && body.pickup_delay == 0
                            && state.entities.row(slot).item.is_some()
                        {
                            slots.push(slot);
                        }
                    });
                }
            }
        }
    }
    slots.sort_unstable();
    slots.dedup();
    slots
}

/// DOLPHIN-TREASURE (`Dolphin$DolphinSwimToTreasureGoal`, 26.1.2): a fed
/// dolphin with air >= 100 locates the nearest `#minecraft:dolphin_located`
/// structure (`findNearestMapStructure(tag, blockPosition, 50, false)`:
/// ocean ruin or shipwreck, never a player's chest or barrel) and swims there;
/// arriving within 4.0 clears GotFish. No located structure is vanilla's
/// `stuck` path: the goal stops and `stop` clears GotFish. The structure search
/// runs on the existing async locate worker; this tick only reads the drained
/// result and steers.
pub(crate) fn treasure_search(state: &mut TickState) {
    use crate::command_locate::{
        DolphinTreasure, clear_dolphin_treasure, dolphin_treasure, dolphin_treasure_entities,
        request_dolphin_treasure,
    };

    // A retained lead belongs to the world, entity and goal run that asked for
    // it. NoAI/inactive goals are cancelled too: they must not keep steering.
    for dolphin in dolphin_treasure_entities(state) {
        let Some(treasure) = dolphin_treasure(state, dolphin) else {
            continue;
        };
        let dimension = match treasure {
            DolphinTreasure::Pending { dimension, .. }
            | DolphinTreasure::Found { dimension, .. }
            | DolphinTreasure::Missing { dimension, .. }
            | DolphinTreasure::Failed { dimension, .. } => dimension,
        };
        let slot = state.entities.slot_of(dolphin);
        let valid = slot.is_some_and(|slot| {
            let body = state.entities.body(slot);
            body.alive
                && is_dolphin(crate::mounts::type_id(body).unwrap_or(u32::MAX))
                && state
                    .entities
                    .row(slot)
                    .entity_life
                    .dolphin
                    .as_ref()
                    .is_some_and(|d| d.got_fish)
        });
        let admitted = slot.is_some_and(|slot| {
            let at = state.entities.pos(slot);
            !state.entities.row(slot).controls.no_ai && active(state, at)
        });
        if !valid || !admitted || dimension != state.dimension {
            clear_dolphin_treasure(state, dolphin);
        }
    }

    // Keep dense slot order, including after swap-removal. An unsuccessful
    // submission still spends the one attempt; existing leads keep ticking.
    let fed: Vec<_> = dolphin_slots(state)
        .filter(|&slot| {
            let row = state.entities.row(slot);
            state.entities.body(slot).alive
                && !row.controls.no_ai
                && row.entity_life.dolphin.as_ref().is_some_and(|d| d.got_fish)
        })
        .collect();
    let mut attempts = 0usize;
    for slot in fed {
        let body = state.entities.body(slot);
        let at = state.entities.pos(slot);
        let (cx, cz) = (
            floor_i32(at[0]).div_euclid(16),
            floor_i32(at[2]).div_euclid(16),
        );
        if !state.world.is_active(cx, cz) || !crate::conduit::water(state, at) {
            continue;
        }
        let dolphin = body.id;
        if body.air_supply < 100 {
            // `canUse`/`canContinueToUse` stop the goal while surfacing; stop
            // only clears GotFish on arrival or stuck, so the fish stays.
            clear_dolphin_treasure(state, dolphin);
            continue;
        }
        let Some(treasure) = dolphin_treasure(state, dolphin) else {
            if attempts < 1 {
                attempts += 1;
                let _ = request_dolphin_treasure(state, dolphin, at);
            }
            continue;
        };
        match treasure {
            DolphinTreasure::Pending { .. } => {}
            DolphinTreasure::Missing { .. } => {
                // Vanilla `stuck`: `stop` clears GotFish.
                stop_treasure(state, slot, dolphin);
            }
            DolphinTreasure::Failed { retry_at, .. } => {
                if state.tick >= retry_at {
                    // Keep GotFish, allow a later fresh search.
                    clear_dolphin_treasure(state, dolphin);
                }
            }
            DolphinTreasure::Found {
                run,
                dimension,
                pos,
            } => {
                if dimension != state.dimension {
                    clear_dolphin_treasure(state, dolphin);
                    continue;
                }
                let dx = f64::from(pos[0]) + 0.5 - at[0];
                let dz = f64::from(pos[2]) + 0.5 - at[2];
                if dx * dx + dz * dz < 16.0 {
                    stop_treasure(state, slot, dolphin);
                    continue;
                }
                // At 100..139 air `drive` surfaces: a pause is not a stuck
                // waypoint, so do not age the route this pass.
                if body.air_supply < 140 {
                    continue;
                }
                if plan_treasure(state, slot, at, pos, run) {
                    stop_treasure(state, slot, dolphin);
                }
            }
        }
    }
}

fn stop_treasure(state: &mut TickState, slot: EntitySlot, dolphin: EntityId) {
    if let Some(d) = state.entities.row_mut(slot).entity_life.dolphin.as_mut() {
        d.got_fish = false;
    }
    crate::command_locate::clear_dolphin_treasure(state, dolphin);
}

/// Plan the next water waypoint in runtime-only navigation state; true means
/// vanilla `stuck` (three failed/blocked waypoints) and the caller clears the
/// fish. No entity-row field changes, so this cannot mark a WAL row.
fn plan_treasure(
    state: &mut TickState,
    slot: EntitySlot,
    at: [f64; 3],
    treasure: [i32; 3],
    run: u64,
) -> bool {
    use crate::command_locate::{DolphinNav, dolphin_navigation, set_dolphin_navigation};
    let dolphin = state.entities.body(slot).id;
    let mut nav = dolphin_navigation(state, dolphin).unwrap_or(DolphinNav {
        target: None,
        run,
        tries: 0,
        last: None,
        dimension: state.dimension,
    });
    if nav.run != run || nav.dimension != state.dimension {
        nav = DolphinNav {
            target: None,
            run,
            tries: 0,
            last: None,
            dimension: state.dimension,
        };
    }
    let moved = nav.last.is_some_and(|last| {
        let dx = at[0] - last[0];
        let dz = at[2] - last[2];
        dx * dx + dz * dz > 0.0025
    });
    if nav.last.is_some() {
        if moved {
            nav.tries = 0;
        } else if nav.target.is_some() {
            nav.tries = nav.tries.saturating_add(1);
            nav.target = None;
        }
    }
    nav.last = Some(at);
    let reached = nav.target.is_none_or(|target| {
        let dx = target[0] - at[0];
        let dy = target[1] - at[1];
        let dz = target[2] - at[2];
        dx * dx + dy * dy + dz * dz < 2.25
    });
    if reached {
        let candidates = water_waypoints(state, at, treasure);
        if candidates.is_empty() {
            nav.tries = nav.tries.saturating_add(1);
            nav.target = None;
        } else {
            nav.target = Some(candidates[(nav.tries as usize) % candidates.len()]);
        }
    }
    let stuck = nav.tries >= 3;
    if stuck {
        nav.target = None;
    }
    set_dolphin_navigation(state, dolphin, nav);
    stuck
}

/// Bounded deterministic water waypoints toward the treasure; the caller walks
/// them in order so a blocked first choice does not freeze the route.
fn water_waypoints(state: &TickState, at: [f64; 3], treasure: [i32; 3]) -> Vec<[f64; 3]> {
    let target = [
        f64::from(treasure[0]) + 0.5,
        f64::from(treasure[1]) + 0.5,
        f64::from(treasure[2]) + 0.5,
    ];
    let dx = target[0] - at[0];
    let dz = target[2] - at[2];
    let len = (dx * dx + dz * dz).sqrt();
    if len < 1.0e-6 {
        return Vec::new();
    }
    let (ux, uz) = (dx / len, dz / len);
    let (px, pz) = (-uz, ux);
    let dy = (target[1] - at[1]).clamp(-4.0, 4.0);
    let mut out = Vec::new();
    for advance in [len.min(12.0), len.min(6.0), len.min(3.0)] {
        for lateral in [0.0, 4.0, -4.0, 8.0, -8.0] {
            let candidate = [
                at[0] + ux * advance + px * lateral,
                at[1] + dy,
                at[2] + uz * advance + pz * lateral,
            ];
            if crate::conduit::water(state, candidate)
                && crate::conduit::water(state, [candidate[0], candidate[1] + 0.6, candidate[2]])
            {
                out.push(candidate);
            }
        }
    }
    out
}

#[derive(Debug, Clone, PartialEq)]
pub struct FeedPlan {
    pub target: EntityId,
    pub slot: usize,
    pub held: mc_data::ItemStack,
}
fn fish(state: &TickState, held: &mc_data::ItemStack) -> bool {
    !held.is_empty()
        && state
            .registry
            .items
            .name_of(held.item_id)
            .is_some_and(|name| {
                matches!(
                    name.path(),
                    "cod"
                        | "salmon"
                        | "tropical_fish"
                        | "pufferfish"
                        | "cooked_cod"
                        | "cooked_salmon"
                )
            })
}
pub(crate) fn valid(state: &TickState, actor: EntityId, plan: &FeedPlan) -> bool {
    state.players.get(&actor).is_some_and(|p| {
        !p.spectator()
            && !p.vitals.is_dead()
            && p.inventory.slots.get(plan.slot) == Some(&plan.held)
    }) && fish(state, &plan.held)
        && state.entities.slot_of(plan.target).is_some_and(|slot| {
            let body = state.entities.body(slot);
            body.alive && is_dolphin(crate::mounts::type_id(body).unwrap_or(u32::MAX))
        })
}
pub(crate) fn interact(
    state: &mut TickState,
    actor: EntityId,
    target: EntityId,
    hand: Hand,
    intents: &mut Vec<Intent>,
) -> bool {
    let Some(player) = state.players.get(&actor) else {
        return false;
    };
    let slot = match hand {
        Hand::Main => usize::from(player.inventory.selected.min(8)),
        Hand::Off => mc_inventory::OFF_HAND,
    };
    let plan = FeedPlan {
        target,
        slot,
        held: player.inventory.slots[slot].clone(),
    };
    if !valid(state, actor, &plan) {
        return false;
    }
    let take = i32::from(!player.creative());
    let footprint = Footprint {
        entity_reads: vec![actor],
        entity_writes: vec![target],
        inv: vec![InvClaim {
            owner: actor,
            slot: slot as u16,
            expect_item: plan.held.item_id,
            expect_count: plan.held.count,
            take,
            put_item: None,
            put_count: 0,
        }],
        ..Default::default()
    };
    let seq = state.next_seq(actor);
    intents.push(Intent {
        actor,
        seq,
        kind: IntentKind::DolphinFeed { plan },
        footprint,
    });
    true
}
pub(crate) fn feed(state: &mut TickState, plan: &FeedPlan) {
    let slot = state
        .entities
        .slot_of(plan.target)
        .expect("validated dolphin");
    if state.entities.row(slot).entity_life.child_ticks > 0 {
        crate::entity_life::feed(state, plan.target);
    } else {
        state
            .entities
            .row_mut(slot)
            .entity_life
            .dolphin
            .get_or_insert_with(DolphinState::default)
            .got_fish = true;
    }
    crate::tick::queue_entity_sound(
        state,
        slot,
        mc_data::builtin_sounds_26_3::ENTITY_DOLPHIN_EAT,
        1.0,
        1.0,
    );
    crate::mounts::status(state, plan.target, 38);
}

pub(crate) fn from_record(
    record: &mc_data::entity_nbt::VanillaEntity,
) -> Result<Option<DolphinState>, crate::CoreError> {
    if record.id != "minecraft:dolphin" {
        return Ok(None);
    }
    let mut dolphin = DolphinState::default();
    let mut found = false;
    for (key, tag) in &record.extra_fields {
        if key == "GotFish" {
            if found {
                return Err(crate::CoreError::Storage(
                    "dolphin GotFish: duplicate field".into(),
                ));
            }
            found = true;
            match tag {
                Tag::Byte(value) if matches!(*value, 0 | 1) => dolphin.got_fish = *value != 0,
                _ => {
                    return Err(crate::CoreError::Storage(
                        "dolphin GotFish: expected TAG_Byte boolean".into(),
                    ));
                }
            }
        }
    }
    Ok(Some(dolphin))
}
pub(crate) fn to_fields(dolphin: &DolphinState) -> Vec<(String, Tag)> {
    vec![("GotFish".into(), Tag::Byte(i8::from(dolphin.got_fish)))]
}

#[cfg(test)]
#[path = "dolphin_tests.rs"]
mod tests;
