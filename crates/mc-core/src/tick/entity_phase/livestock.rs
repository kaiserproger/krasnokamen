//! Independent LOOK and travel admission for livestock. A path can finish
//! before a glance does; FloatGoal owns its jump independently of both.

use super::{
    ChunkWorld, CoreRegistry, EntityId, EntitySlot, EntityStore, MoveWrite, PrepView, ReadRow,
    StepCtx,
    passive_follow::{Context, Focus},
};
use mc_data::entity_types::{ENTITY_TYPE_COUNT, HORSE, entity_type_contract_26_1_2_by_name};
use mc_entity_motion::{Facing, Gaze, unit};
use mc_physics::{Vec3, mth};
use std::sync::LazyLock;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Animal {
    Horse,
    Chicken,
    Herd,
}

// 26.3 AbstractHorse, AbstractCow (including MushroomCow), Sheep, Pig and
// Chicken register the same six-block player glance and random LOOK goals.
// Resolve native keys once; a custom blueprint's wire disguise is not its AI.
static ANIMALS: LazyLock<[Option<Animal>; ENTITY_TYPE_COUNT]> = LazyLock::new(|| {
    let mut table = [None; ENTITY_TYPE_COUNT];
    for (name, kind) in [
        (HORSE, Animal::Horse),
        (mc_blueprint::VARIANT_CHICKEN, Animal::Chicken),
        (mc_blueprint::VARIANT_COW, Animal::Herd),
        (mc_blueprint::VARIANT_PIG, Animal::Herd),
        ("minecraft:mooshroom", Animal::Herd),
        ("minecraft:sheep", Animal::Herd),
    ] {
        let id = entity_type_contract_26_1_2_by_name(name)
            .expect("livestock type")
            .protocol_id;
        table[id as usize] = Some(kind);
    }
    table
});

pub(super) fn animal(type_id: u32) -> Option<Animal> {
    ANIMALS.get(type_id as usize).copied().flatten()
}

pub(super) fn autonomous(row: &ReadRow, ctx: &StepCtx) -> Option<Animal> {
    if row.battle {
        return None;
    }
    let kind = animal(row.type_id)?;
    if row.standing
        && crate::mounts::occupied(ctx.entities, &ctx.entities.row(row.slot).entity_life.mount)
    {
        return None;
    }
    Some(kind)
}

/// Like wander, use an ID-staggered episode rather than allocating per-mob
/// goal clocks. Approximate the 2% chance per alternate tick with a mean
/// wait of 100 ticks plus a 60-tick player glance. Random horizontal looks
/// are half as long (LookAtPlayerGoal and RandomLookAroundGoal, 26.3).
fn glance(id: EntityId, tick: u64) -> Option<(u64, bool)> {
    const EPISODE: u64 = 160;
    let phase = tick.wrapping_add((unit(id.0, 0) * EPISODE as f64) as u64);
    let age = phase % EPISODE;
    if age >= 80 {
        return None;
    }
    let epoch = phase / EPISODE;
    let duration = 40 + (unit(id.0, epoch * 2 + 1) * 40.0) as u64;
    (age < duration).then_some((epoch, age < duration / 2))
}

/// Both admission shortcuts must let the controller acquire and release a
/// look even with a stationary body and unchanged support.
pub(super) fn awake(id: EntityId, tick: u64, rotation: [f32; 3]) -> bool {
    rotation[1] != 0.0 || rotation[2] != rotation[0] || glance(id, tick).is_some()
}

/// LivingEntity.aiStep (26.3) only calls travel for effective AI or a
/// controlled ride. NoAI isn't NoGravity: don't integrate even in water,
/// and don't undo a teleport, a piston move or an incoming impulse.
pub(super) fn without_travel(kind: Animal, row: &ReadRow, ctx: &StepCtx) -> (MoveWrite, bool) {
    let mut vel = row.vel.map(|v| {
        if v.abs() < 0.003 / mc_physics::TICK_SECONDS {
            0.0
        } else {
            v
        }
    });
    // Chicken.aiStep damps a fall *after* the superclass, even without travel.
    if kind == Animal::Chicken && !row.ground && vel[1] < 0.0 {
        vel[1] *= 0.6;
    }
    let (air_supply, drowning) = breathe(row, ctx);
    (
        MoveWrite {
            slot: row.slot,
            chase_target: None,
            pos: row.pos,
            vel,
            ground: row.ground,
            wall_climbing: false,
            snapped: false,
            horizontal_impulse: row.horizontal_impulse,
            spider_leap: None,
            land_step: None,
            rotation: row.rotation,
            air_supply,
        },
        drowning,
    )
}

// LivingEntity.baseTick runs even if aiStep will skip travel. Use the ordinary
// retained air writeback and damage intent, not a separate NoAI timer.
fn breathe(row: &ReadRow, ctx: &StepCtx) -> (i32, bool) {
    use crate::effects::EffectId;
    let Vec3 { x, y, z } = eyes(ctx.entities, row.slot);
    let air = row.air_supply;
    if crate::fluids::water_at_point_in(ctx.world, ctx.registry, [x, y, z])
        && !ctx
            .world
            .block_at(mth::floor_i32(x), mth::floor_i32(y), mth::floor_i32(z))
            .and_then(|id| ctx.registry.blocks.by_id(mc_world::BlockStateId(id)))
            .is_some_and(crate::fluids::is_bubble_column)
    {
        let effects = &ctx.entities.row(row.slot).active_effects;
        if !effects.has(EffectId::WaterBreathing) && !effects.has(EffectId::ConduitPower) {
            if effects.has(EffectId::BreathOfTheNautilus) {
                return (air, false);
            }
            return if air <= -19 {
                (0, true)
            } else {
                (air - 1, false)
            };
        }
    }
    if air < mc_survival::MAX_AIR {
        ((air + 4).min(mc_survival::MAX_AIR), false)
    } else {
        (air, false)
    }
}

fn eyes(entities: &EntityStore, slot: EntitySlot) -> Vec3 {
    let body = entities.body(slot);
    let [x, y, z] = entities.pos(slot);
    let pose = entities.row(slot).appearance.pose;
    let height = crate::contact_hazards::eye_height(body.kind, pose, body.height);
    Vec3::new(x, y + height, z)
}

fn direction(entities: &EntityStore, observer: EntitySlot, target: EntitySlot) -> Vec3 {
    let from = eyes(entities, observer);
    let to = eyes(entities, target);
    Vec3::new(to.x - from.x, to.y - from.y, to.z - from.z)
}

fn idle(
    slot: EntitySlot,
    tick: u64,
    entities: &EntityStore,
    world: &ChunkWorld,
    registry: &CoreRegistry,
    passive: &Context,
) -> Gaze {
    let id = entities.body(slot).id;
    let Some((epoch, look_around)) = glance(id, tick) else {
        return Gaze::Idle;
    };
    // LookAtPlayerGoal precedes RandomLookAroundGoal. Unlike temptation,
    // this requires line of sight.
    let players = passive.players;
    if let Some((index, _)) = players.nearest_within(entities.pos(slot), 6.0, |(id, _)| {
        passive.available(*id).is_some()
            && entities
                .slot_of(*id)
                .is_some_and(|target| crate::hostile::sees(world, registry, entities, slot, target))
    }) {
        let target = entities
            .slot_of(players.table()[index].0)
            .expect("live player");
        return Gaze::Watch(direction(entities, slot, target));
    }
    if look_around {
        let angle = unit(id.0, epoch * 2 + 2) * std::f64::consts::TAU;
        return Gaze::Watch(Vec3::new(
            f64::from(mth::cos(angle)),
            0.0,
            f64::from(mth::sin(angle)),
        ));
    }
    Gaze::Idle
}

/// Re-evaluate LOOK on the live snapshot, even on a terrain memo hit.
pub(super) fn rests(view: &PrepView, slot: EntitySlot, rotation: [f32; 3]) -> bool {
    if let Some(passive) = view.passive {
        idle(
            slot,
            view.tick,
            view.entities,
            view.world,
            view.registry,
            passive,
        )
        .facing(rotation, [0.0; 3])
        .rests(rotation)
    } else {
        !awake(view.entities.body(slot).id, view.tick, rotation)
    }
}

pub(super) fn facing(
    row: &ReadRow,
    ctx: &StepCtx,
    drive: [f64; 3],
    focus: Option<Focus>,
) -> Facing {
    if row.standing {
        // A leash can supply a drive, but it doesn't give us a LOOK goal.
        return Gaze::Idle.facing(row.rotation, drive);
    }
    // Hold the previous look between distant breeding decisions.
    if !row.think && row.breed_ready {
        return Facing::Set {
            rotation: row.rotation,
            body: row.rotation[0],
        };
    }
    let gaze = match focus {
        Some(Focus::Food(id)) => {
            let slot = ctx.entities.slot_of(id).expect("live tempting player");
            Gaze::Tempt(direction(ctx.entities, row.slot, slot))
        }
        Some(Focus::Mate(slot)) => Gaze::Watch(direction(ctx.entities, row.slot, slot)),
        Some(Focus::Parent) | None => idle(
            row.slot,
            ctx.tick,
            ctx.entities,
            ctx.world,
            ctx.registry,
            &ctx.passive,
        ),
    };
    gaze.facing(row.rotation, drive)
}
