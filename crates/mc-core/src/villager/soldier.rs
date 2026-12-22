//! Barracks residents use ordinary villager pathfinding and native melee hits.
//! Sensing is local (16 blocks, bounded candidate budget) and never loads chunks.
use super::VillagerState;
use crate::boundary::{BlockPos, ChangeSet, EntityEvent};
use crate::entities::{EntityKind, EntitySlot};
use crate::intent::{Footprint, Intent, IntentKind};
use crate::settlements::army::Order;
use crate::tick::TickState;
use mc_domain::{Hand, SwingKind};
use mc_villager::Activity;

const GUARD_ENGAGEMENT_RADIUS: f64 = 12.0;
const MELEE_RANGE_SQUARED: f64 = 4.0;

fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter().zip(b).map(|(a, b)| (a - b).powi(2)).sum()
}
fn block(p: [f64; 3]) -> BlockPos {
    BlockPos {
        x: p[0].floor() as i32,
        y: p[1].floor() as i32,
        z: p[2].floor() as i32,
    }
}
fn hostile(state: &TickState, slot: EntitySlot) -> bool {
    let EntityKind::Mob { type_id } = state.entities.body(slot).kind else {
        return false;
    };
    state.entities.body(slot).alive
        && state
            .registry
            .blueprint(type_id)
            .is_some_and(|b| b.capabilities.guard_hostile)
}

/// Order goal is recomputed without random allocation or unbounded scans. A
/// missing/offline follow target falls back to the settlement anchor.
pub(super) fn goal(state: &TickState, slot: EntitySlot, v: &VillagerState) -> Option<[f64; 3]> {
    if crate::settlements::economy::production_reserved(
        state,
        v.settlement,
        state.entities.row(slot).uuid,
    ) || crate::settlements::economy::caravan_reserved(
        state,
        v.settlement,
        state.entities.row(slot).uuid,
    ) {
        return None;
    }
    let military = v.soldier.as_ref()?;
    let record = state.settlements.get(v.settlement?)?;
    let anchor = record.anchor.map(f64::from);
    Some(match &military.order {
        Order::Follow(uuid) => state
            .entities
            .slot_of_uuid(*uuid)
            .filter(|&s| state.players.contains_key(&state.entities.body(s).id))
            .map_or(anchor, |s| state.entities.pos(s)),
        Order::Guard(pos) => [
            f64::from(pos[0]) + 0.5,
            f64::from(pos[1]),
            f64::from(pos[2]) + 0.5,
        ],
        Order::Return => record
            .buildings
            .get(&military.barracks)
            .map_or(anchor, |b| {
                [
                    f64::from(b.bounds.min[0]) + 1.5,
                    f64::from(b.bounds.min[1]) + 1.0,
                    f64::from(b.bounds.min[2]) + 1.5,
                ]
            }),
        Order::Patrol => {
            let radius = f64::from(record.radius.saturating_sub(2).min(10));
            let phase =
                (state.tick / 160 + (state.entities.body(slot).id.0.unsigned_abs() as u64)) % 4;
            let offset = match phase {
                0 => [radius, 0.0],
                1 => [0.0, radius],
                2 => [-radius, 0.0],
                _ => [0.0, -radius],
            };
            [anchor[0] + offset[0], anchor[1], anchor[2] + offset[1]]
        }
    })
}

fn target(
    state: &TickState,
    slot: EntitySlot,
    v: &VillagerState,
    order_goal: [f64; 3],
) -> Option<EntitySlot> {
    let record = state.settlements.get(v.settlement?)?;
    let military = v.soldier.as_ref()?;
    if matches!(military.order, Order::Return) {
        return None;
    }
    let anchor = record.anchor.map(f64::from);
    let radius = f64::from(record.radius);
    let pos = state.entities.pos(slot);
    let tether = match military.order {
        Order::Guard(_) => GUARD_ENGAGEMENT_RADIUS,
        Order::Follow(_) => 8.0,
        _ => radius,
    };
    super::brain::bodies_near(state, pos, 16.0, false)
        .take(256)
        .filter(|&s| hostile(state, s))
        .filter(|&s| {
            let p = state.entities.pos(s);
            distance(p, anchor) <= radius * radius
                && distance(p, order_goal) <= tether * tether
                && distance(p, pos) <= 16.0 * 16.0
        })
        .min_by(|&a, &b| {
            distance(state.entities.pos(a), pos).total_cmp(&distance(state.entities.pos(b), pos))
        })
}

/// A cardinal patrol leg may end outside simulation or over a cliff. Pull
/// its post back toward the bell until there is a supported destination in
/// the usual one-block arrival band. The brain still has to prove the walk.
fn patrol_post(
    state: &TickState,
    slot: EntitySlot,
    post: BlockPos,
    anchor: [i32; 3],
) -> Option<BlockPos> {
    let body = state.entities.body(slot);
    let dx = post.x - anchor[0];
    let dz = post.z - anchor[2];
    for step in (0..=dx.abs().max(dz.abs())).rev() {
        let x = anchor[0] + step * dx.signum();
        let z = anchor[2] + step * dz.signum();
        if !state.world.is_active(x.div_euclid(16), z.div_euclid(16)) {
            continue;
        }
        for y in [post.y, post.y + 1, post.y - 1] {
            let cell = BlockPos { x, y, z };
            if crate::tick::navigation::standing_for_route(
                &state.world,
                &state.registry,
                cell,
                body.half_width,
                body.height,
                true,
            )
            .is_some()
            {
                return Some(cell);
            }
        }
    }
    None
}

/// The post-commit brain owns navigation only, never raw-slot damage.
pub(crate) fn work(
    state: &mut TickState,
    slot: EntitySlot,
    v: &mut VillagerState,
) -> Option<(BlockPos, bool)> {
    if crate::battle::battle_row(state.entities.body(slot).faction) {
        return None;
    }
    let order_goal = goal(state, slot, v)?;
    v.activity = Activity::Work;
    v.sleeping = false;
    v.panic_until = 0;
    let pos = state.entities.pos(slot);
    if let Some(target) = target(state, slot, v, order_goal) {
        let p = state.entities.pos(target);
        return (distance(pos, p) > MELEE_RANGE_SQUARED)
            .then(|| (block(p), !crate::special_mobs::visible(state, slot, p)));
    }
    if matches!(v.soldier.as_ref()?.order, Order::Patrol) {
        let anchor = state.settlements.get(v.settlement?)?.anchor;
        let post = patrol_post(state, slot, block(order_goal), anchor)?;
        return (distance(pos, crate::tick::navigation::centre(post)) > 1.0)
            .then_some((post, false));
    }
    let stop = if matches!(v.soldier.as_ref()?.order, Order::Follow(_)) {
        2.5
    } else {
        1.0
    };
    (distance(pos, order_goal) > stop * stop).then(|| (block(order_goal), false))
}

/// Produce normal identity-based combat intents before this tick's merge and
/// sole damage commit. No dense target slot survives into another tick.
pub(crate) fn attacks(state: &mut TickState, intents: &mut Vec<Intent>, changes: &mut ChangeSet) {
    if state.entities.villager_chunks().is_empty() {
        return;
    }
    // Reuse the existing serial-admission scratch, visiting only resident
    // indexes rather than unrelated mobs. These slots cannot compact in this
    // pass: attack only stages intents and advances the resident's cooldown.
    let mut slots = std::mem::take(&mut state.serial_entity_slots);
    slots.clear();
    slots.extend(
        state
            .entities
            .villager_chunks()
            .values()
            .flat_map(|ids| ids.iter())
            .filter_map(|id| state.entities.slot_of(*id))
            .filter(|&slot| {
                let row = state.entities.row(slot);
                let Some(villager) = row.villager.as_ref() else {
                    return false;
                };
                villager.data.profession == mc_villager::VillagerProfession::Soldier
                    && villager
                        .soldier
                        .as_ref()
                        .is_some_and(|soldier| state.tick >= soldier.next_attack)
                    && !crate::battle::battle_row(state.entities.body(slot).faction)
                    && crate::settlements::allocator::active(state, slot)
            }),
    );
    slots.sort_unstable_by_key(|&slot| state.entities.body(slot).id);
    for &slot in &slots {
        attack(state, slot, intents, changes);
    }
    state.serial_entity_slots = slots;
}

fn attack(
    state: &mut TickState,
    slot: EntitySlot,
    intents: &mut Vec<Intent>,
    changes: &mut ChangeSet,
) {
    let v = state
        .entities
        .row(slot)
        .villager
        .as_ref()
        .expect("admitted soldier");
    let Some(order_goal) = goal(state, slot, v) else {
        return;
    };
    let Some(target) = target(state, slot, v, order_goal) else {
        return;
    };
    let pos = state.entities.pos(slot);
    let target_pos = state.entities.pos(target);
    if distance(pos, target_pos) > MELEE_RANGE_SQUARED
        || !crate::special_mobs::visible(state, slot, target_pos)
    {
        return;
    }
    let empty = mc_data::ItemStack::EMPTY;
    let held = state.entities.row(slot).appearance.equipment[0]
        .as_ref()
        .unwrap_or(&empty);
    let hit = mc_survival::combat::melee_hit(
        &state.registry.item_rules(),
        held,
        mc_survival::combat::Swing {
            ticks_since_reset: 100,
            falling: false,
            on_ground: true,
            sprinting: false,
            crit_blocked: false,
            melee_bonus: 0.0,
            attack_speed_multiplier: 1.0,
        },
    );
    let target_id = state.entities.body(target).id;
    let damage = hit.damage + crate::enchantments::target_damage(state, target_id, held);
    let fire_ticks = mc_survival::combat::fire_aspect_ticks(held);
    let attacker = state.entities.body(slot).id;
    let seq = state.next_seq(attacker);
    intents.push(Intent {
        actor: attacker,
        seq,
        kind: IntentKind::DamageEntity {
            target: target_id,
            amount: damage,
            kind: mc_survival::DamageKind::Melee,
            source: Some(crate::intent::DamageSource::Melee {
                attacker,
                position: pos,
                yaw: state.entities.rot(slot)[0],
                bonus_knockback: hit.bonus_knockback,
                sweep: false,
                fire_ticks,
                bane_ticks: 0,
            }),
        },
        footprint: Footprint {
            entity_reads: vec![attacker, target_id],
            entity_writes: vec![target_id],
            ..Default::default()
        },
    });
    state
        .entities
        .row_mut(slot)
        .villager
        .as_mut()
        .unwrap()
        .soldier
        .as_mut()
        .unwrap()
        .next_attack = state.tick.saturating_add(20);
    changes.entity_events.push(EntityEvent::Swing {
        entity: attacker,
        hand: Hand::Main,
        animation: SwingKind::Whack,
        duration_ticks: 6,
    });
}

#[cfg(test)]
#[path = "soldier_tests.rs"]
mod tests;
