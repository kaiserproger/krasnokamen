//! Java 26.3 AvoidEntityGoal owns MOVE (3), never the attack target.
//! Creepers avoid ocelots then cats after Swell (2); AbstractSkeleton
//! avoids wolves before either weapon goal (4).
use super::{CREEPER_WIRE_TYPE, EntityId, EntityKind, EntitySlot, HostileState, TickState, wolves};
use crate::boundary::{BlockPos, ChunkPos};
use crate::tick::navigation::{self, Goal, RouteCtx, RouteScratch, distance as distance_sq};
use crate::tick_budget::Consumer;
use mc_physics::mth;
use std::sync::LazyLock;

static OCELOT: LazyLock<u32> =
    LazyLock::new(|| crate::piglin::type_id_of("minecraft:ocelot").expect("ocelot type"));
// The skeletons tag also contains the horse, which is not an AbstractSkeleton.
pub(super) static SKELETONS: LazyLock<[u32; 5]> = LazyLock::new(|| {
    [
        "minecraft:skeleton",
        "minecraft:stray",
        "minecraft:bogged",
        "minecraft:parched",
        "minecraft:wither_skeleton",
    ]
    .map(|name| crate::piglin::type_id_of(name).expect("skeleton type"))
});
const RANGE: f64 = 6.0;

/// One transient navigation path. The six-block sensor only starts a goal;
/// losing sight or leaving sensor range does not reverse a running escape.
#[derive(Debug)]
pub(super) struct Escape {
    threat: EntityId,
    path: Vec<BlockPos>,
    sprint: bool,
    stalled: u8,
}

impl HostileState {
    pub(crate) fn escaping(&self, actor: EntityId) -> bool {
        self.escapes.contains_key(&actor)
    }

    pub(crate) fn escape_step(&self, actor: EntityId) -> Option<([f64; 3], bool)> {
        let goal = self.escapes.get(&actor)?;
        Some((navigation::centre(*goal.path.last()?), goal.sprint))
    }
}

fn can_move(state: &TickState, slot: EntitySlot) -> bool {
    let body = state.entities.body(slot);
    let EntityKind::Mob { type_id } = body.kind else {
        return false;
    };
    wolves::active(state, slot)
        && if Some(type_id) == *CREEPER_WIRE_TYPE {
            !state.entities.row(slot).controls.ignited && !state.hostile.swelling(body.id)
        } else {
            SKELETONS.contains(&type_id)
        }
}

pub(super) fn prepare(state: &mut TickState, sky_darken: u8) {
    let entities = &state.entities;
    let mut escapes = std::mem::take(&mut state.hostile.escapes);
    escapes.retain(|&actor, goal| {
        entities
            .slot_of(actor)
            .is_some_and(|slot| can_move(state, slot) && goal.advance(state, slot))
    });
    let felines = [*OCELOT, *crate::cat::TYPE];
    let canines = [*wolves::TYPE];
    for (actors, threats) in [
        (CREEPER_WIRE_TYPE.as_slice(), felines.as_slice()),
        (SKELETONS.as_slice(), canines.as_slice()),
    ] {
        if !threats
            .iter()
            .any(|&ty| entities.mob_slots(ty).next().is_some())
        {
            continue;
        }
        for slot in actors.iter().flat_map(|&ty| entities.mob_slots(ty)) {
            let body = entities.body(slot);
            if escapes.contains_key(&body.id) || !can_move(state, slot) {
                continue;
            }
            for &ty in threats {
                let Some(threat) = nearest(state, slot, ty) else {
                    continue;
                };
                let away = entities.pos(threat);
                let Some(target) = destination(state, slot, away, sky_darken) else {
                    continue;
                };
                let mut ctx = RouteCtx {
                    world: &state.world,
                    registry: &state.registry,
                    dimension: state.dimension,
                    consumer: Consumer::Allocator,
                    budget: &mut state.tick_budget,
                };
                if !ctx.admit() {
                    break;
                }
                let Some(path) = escape_path(
                    &mut ctx,
                    &mut state.route_scratch,
                    body,
                    entities.pos(slot),
                    target,
                    away,
                    ty == *wolves::TYPE
                        && sky_darken < 4
                        && entities.row(slot).appearance.equipment[5]
                            .as_ref()
                            .is_none_or(|head| head.is_empty()),
                ) else {
                    continue;
                };
                escapes.insert(
                    body.id,
                    Escape {
                        threat: entities.body(threat).id,
                        path,
                        sprint: true,
                        stalled: 0,
                    },
                );
                break;
            }
        }
    }
    state.hostile.escapes = escapes;
}

fn escape_path(
    ctx: &mut RouteCtx<'_>,
    cache: &mut RouteScratch,
    body: &crate::entities::Body,
    at: [f64; 3],
    target: BlockPos,
    threat: [f64; 3],
    restrict_sun: bool,
) -> Option<Vec<BlockPos>> {
    let mut path = Vec::new();
    navigation::find_path_limited_ctx(
        ctx,
        cache,
        at,
        target,
        body.half_width,
        body.height,
        &mut path,
        Goal::Exact,
        16,
        7,
        false,
        192,
    );
    // RestrictSunGoal + GroundPathNavigation.trimPath: an unprotected
    // skeleton starting in shade stops before the first sunlit node.
    if restrict_sun {
        let exposed = |cell: BlockPos| {
            ctx.world
                .light_at(cell.x, cell.y, cell.z)
                .is_some_and(|(sky, _)| sky == 15)
        };
        if !exposed(navigation::at(at))
            && let Some(i) = path.iter().rposition(|&cell| exposed(cell))
        {
            // Routes are stacks: the next step is last.
            path.drain(..=i);
        }
    }
    // A partial path is useful only if it too leads farther away.
    let end = navigation::centre(*path.first()?);
    (distance_sq(end, threat) > distance_sq(at, threat)).then_some(path)
}

/// AvoidEntityGoal uses a vertically inflated body box followed by the
/// inclusive 3-D TargetingConditions range and an eye-to-eye sight test.
fn nearest(state: &TickState, actor: EntitySlot, ty: u32) -> Option<EntitySlot> {
    let entities = &state.entities;
    let at = entities.pos(actor);
    let mut best = None;
    let mut limit = RANGE * RANGE;
    let mut visit = |slot| {
        let body = entities.body(slot);
        if body.kind != (EntityKind::Mob { type_id: ty }) || !body.alive {
            return;
        }
        let pos = entities.pos(slot);
        let d = distance_sq(at, pos);
        if d > limit
            || (d == limit && best.is_some_and(|old| old <= slot))
            || pos[1] >= at[1] + entities.body(actor).height + 3.0
            || pos[1] + body.height <= at[1] - 3.0
        {
            return;
        }
        let row = entities.row(slot);
        if row.health <= 0.0
            || row.controls.invulnerable
            || d > detection_range(row).powi(2)
            || wolves::friendly(state, actor, slot)
            || !super::sees(&state.world, &state.registry, entities, actor, slot)
        {
            return;
        }
        best = Some(slot);
        limit = d;
    };
    // At most four indexed columns, not every wolf or cat in the level.
    let chunk = |v| mc_physics::mth::floor_i32(v).div_euclid(16);
    for z in chunk(at[2] - RANGE)..=chunk(at[2] + RANGE) {
        for x in chunk(at[0] - RANGE)..=chunk(at[0] + RANGE) {
            entities.for_each_slot_in_chunk(ChunkPos { x, z }, &mut visit);
        }
    }
    best
}

fn detection_range(row: &crate::entities::ColdRow) -> f64 {
    let mut range: f64 = if row.appearance.shared_flags & 2 != 0 {
        RANGE * 0.8
    } else {
        RANGE
    };
    if row
        .active_effects
        .has(crate::effects::EffectId::Invisibility)
    {
        let armor = row.appearance.equipment[2..].iter().flatten().count();
        range *= 0.7 * (armor as f64 / 4.0).max(0.1);
    }
    range.max(2.0)
}

/// Sample the away half-plane within DefaultRandomPos's 16 x 7 limits.
/// Resolve each column to a walkable floor; monsters prefer darker cells.
fn destination(
    state: &TickState,
    actor: EntitySlot,
    threat: [f64; 3],
    sky_darken: u8,
) -> Option<BlockPos> {
    let body = state.entities.body(actor);
    let at = state.entities.pos(actor);
    let start = navigation::at(at);
    let mut rng = super::rng_for(state, body.id);
    let heading = mth::atan2(at[2] - threat[2], at[0] - threat[0]);
    (0..10)
        .filter_map(|_| {
            let angle = heading + (rng.unit() - 0.5) * std::f64::consts::PI;
            let radius = 16.0 * (2.0 * rng.unit()).sqrt();
            let dx = mth::floor_i32(f64::from(mth::cos(angle)) * radius);
            let dz = mth::floor_i32(f64::from(mth::sin(angle)) * radius);
            if dx.abs() > 16 || dz.abs() > 16 || (dx == 0 && dz == 0) {
                return None;
            }
            let x = start.x + dx;
            let z = start.z + dz;
            let cell = std::iter::once(0)
                .chain((1..=7).flat_map(|dy| [dy, -dy]))
                .map(|dy| BlockPos {
                    x,
                    y: start.y + dy,
                    z,
                })
                .find(|&cell| {
                    navigation::standing(
                        &state.world,
                        &state.registry,
                        cell,
                        body.half_width,
                        body.height,
                    )
                    .is_some()
                })?;
            if distance_sq(navigation::centre(cell), threat) <= distance_sq(at, threat) {
                return None;
            }
            let (sky, block) = state.world.light_at(x, cell.y, z)?;
            // On equally lit ground prefer progress away from the threat:
            // a purely lateral route can first steer back to the cell centre.
            let progress =
                f64::from(dx) * (at[0] - threat[0]) + f64::from(dz) * (at[2] - threat[2]);
            Some((block.max(sky.saturating_sub(sky_darken)), progress, cell))
        })
        .min_by(|a, b| a.0.cmp(&b.0).then_with(|| b.1.total_cmp(&a.1)))
        .map(|(_, _, cell)| cell)
}

impl Escape {
    fn advance(&mut self, state: &TickState, actor: EntitySlot) -> bool {
        let at = state.entities.pos(actor);
        let body = state.entities.body(actor);
        let tolerance = 0.75 - body.half_width;
        while let Some(&cell) = self.path.last() {
            let Some(next) = navigation::standing(
                &state.world,
                &state.registry,
                cell,
                body.half_width,
                body.height,
            ) else {
                return false;
            };
            if (at[0] - next[0]).abs() < tolerance
                && (at[2] - next[2]).abs() < tolerance
                && (at[1] - next[1]).abs() < 1.0
            {
                self.path.pop();
                self.stalled = 0;
                continue;
            }
            self.sprint = state
                .entities
                .slot_of(self.threat)
                .is_some_and(|slot| distance_sq(at, state.entities.pos(slot)) < 49.0);
            self.stalled += 1;
            return self.stalled <= 100;
        }
        false
    }
}
