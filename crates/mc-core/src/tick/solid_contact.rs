//! Player ↔ living body contact. Inputs run in connection intake order,
//! against the current store. Worker writes follow against the accepted player
//! poses. Only the mover is clipped; there is no second pair or impulse pass.

use super::{ChunkPos, EntityKind, EntitySlot, TickSampler, TickState};
use mc_physics::entity_collision_26_1_2::{
    TeamCollisionRule, TeamRelationship, vanilla_pushable_by,
};
use mc_physics::{Aabb, BlockSampler, CollisionResolvedDisplacement, body_contact::Contacts, mth};
use mc_target_grid::TargetGrid;

fn solid(state: &TickState, slot: EntitySlot) -> bool {
    let body = state.entities.body(slot);
    if !body.alive || crate::battle::battle_row(body.faction) {
        return false;
    }
    match body.kind {
        EntityKind::Player { connection } => {
            if !state.players.get(&body.id).is_some_and(|player| {
                !player.spectator() && !player.vitals.is_dead() && !state.session_locked(connection)
            }) || state.cameras.contains_key(&body.id)
                || state.sleepers.contains_key(&body.id)
                || state.connections.name_of(body.id).is_some_and(|name| {
                    crate::battle::live_players::held_side(state, name).is_some()
                })
            {
                return false;
            }
        }
        EntityKind::Mob { type_id } => {
            let living = mc_data::entity_types::entity_type_contract_26_1_2_by_protocol_id(
                mc_blueprint::wire_type_id(type_id),
            )
            .is_some_and(|kind| {
                kind.behavior.archetype == mc_data::entity_types::EntityArchetype::Living
            });
            if !living || crate::armor_stand::is_stand(state, slot) {
                return false;
            }
            let row = state.entities.row(slot);
            if row.health <= 0.0 || row.entity_life.vehicle.is_some() {
                return false;
            }
        }
        EntityKind::Item { .. } | EntityKind::ExperienceOrb { .. } => return false,
    }
    crate::mounts::vehicle(state, body.id).is_none() && crate::mounts::rider(state, slot).is_none()
}

pub(super) fn teams_allow(state: &TickState, mover: EntitySlot, other: EntitySlot) -> bool {
    if state.scoreboard.teams.is_empty() {
        return true;
    }
    let a = crate::hostile::wolves::team(state, mover);
    let b = crate::hostile::wolves::team(state, other);
    let rule = |team: Option<&crate::scoreboard::Team>| match team.map(|t| t.collision_rule) {
        Some(1) => TeamCollisionRule::Never,
        Some(2) => TeamCollisionRule::PushOtherTeams,
        Some(3) => TeamCollisionRule::PushOwnTeam,
        _ => TeamCollisionRule::Always,
    };
    let relation = if a.zip(b).is_some_and(|(a, b)| std::ptr::eq(a, b)) {
        TeamRelationship::Allied
    } else {
        TeamRelationship::NotAllied
    };
    vanilla_pushable_by(rule(a), rule(b), relation, true, false)
}

/// Fill the next search's obstacle list. A cached miss still requires **no**
/// solid player anywhere, even if none can intersect this particular route.
pub(crate) fn prepare_route_players(
    state: &mut TickState,
    mover: EntitySlot,
    start: [f64; 3],
    width: f64,
    horizontal: u32,
) -> bool {
    state.route_scratch.avoid_bodies.clear();
    if state.players.is_empty() {
        return false;
    }
    // Grounding changes only Y. All edge endpoints lie in the start cell or
    // a cell within `horizontal`, including the fractional first departure.
    let radius = f64::from(horizontal) + 1.0;
    let x = start[0].floor();
    let z = start[2].floor();
    let (min_x, max_x) = (x - radius - width, x + radius + width);
    let (min_z, max_z) = (z - radius - width, z + radius + width);
    let mut obstacles = std::mem::take(&mut state.route_scratch.avoid_bodies);
    let mut any_solid = false;
    for other in state.entities.player_slots() {
        if other == mover {
            continue;
        }
        let body = state.entities.body(other);
        let pos = state.entities.pos(other);
        let w = body.half_width;
        let outside = pos[0] + w <= min_x
            || pos[0] - w >= max_x
            || pos[2] + w <= min_z
            || pos[2] - w >= max_z;
        // Until the first eligible player, even a distant body rules out
        // miss replay. After that, only local eligibility affects this search.
        if (any_solid && outside) || !solid(state, other) || !teams_allow(state, mover, other) {
            continue;
        }
        any_solid = true;
        if !outside {
            obstacles.push((pos, w, body.height));
        }
    }
    state.route_scratch.avoid_bodies = obstacles;
    any_solid
}

pub(crate) fn flight_step(
    state: &TickState,
    slot: EntitySlot,
    to: [f64; 3],
    sampler: &impl BlockSampler,
) -> [f64; 3] {
    resolve(state, slot, to, Motion::Flight, sampler, None)
}

pub(crate) fn limit(
    state: &TickState,
    slot: EntitySlot,
    to: [f64; 3],
    grounded: bool,
    sampler: &impl BlockSampler,
    players: Option<&TargetGrid<'_>>,
) -> [f64; 3] {
    resolve(
        state,
        slot,
        to,
        Motion::Terrain { grounded },
        sampler,
        players,
    )
}

enum Motion {
    Terrain { grounded: bool },
    Flight,
}

/// Only the main motion phase has a player grid. Other commits and player
/// input use live chunk membership (including updated same-tick positions).
fn resolve(
    state: &TickState,
    slot: EntitySlot,
    to: [f64; 3],
    motion: Motion,
    sampler: &impl BlockSampler,
    players: Option<&TargetGrid<'_>>,
) -> [f64; 3] {
    let entities = &state.entities;
    let from = entities.pos(slot);
    let flight = matches!(motion, Motion::Flight);
    if state.players.is_empty() || (!flight && from[0] == to[0] && from[2] == to[2]) {
        return to;
    }
    let body = entities.body(slot);
    let player = matches!(body.kind, EntityKind::Player { .. });
    let min_x = from[0].min(to[0]) - body.half_width;
    let max_x = from[0].max(to[0]) + body.half_width;
    let min_z = from[2].min(to[2]) - body.half_width;
    let max_z = from[2].max(to[2]) + body.half_width;
    let margin = entities.max_half_width();
    let outside = |pos: [f64; 3], w: f64| {
        pos[0] + w <= min_x || pos[0] - w >= max_x || pos[2] + w <= min_z || pos[2] - w >= max_z
    };
    let mut contacts = None;
    let mut enabled = None;
    let mut blocked_vertical = false;
    let mut visit = |other| {
        if other == slot {
            return;
        }
        let candidate = entities.body(other);
        if !player && !matches!(candidate.kind, EntityKind::Player { .. }) {
            return;
        }
        let pos = entities.pos(other);
        let w = candidate.half_width;
        if outside(pos, w)
            || pos[1] >= to[1] + body.height
            || pos[1] + candidate.height <= to[1]
            || !*enabled.get_or_insert_with(|| solid(state, slot))
            || !solid(state, other)
            || !teams_allow(state, slot, other)
        {
            return;
        }
        // The horizontal solver tests at the new height and permits egress
        // from an existing overlap. A flyer crossing the top or bottom face
        // from outside is entering instead. Let it choose a level route.
        if flight
            && (from[1] >= pos[1] + candidate.height || from[1] + body.height <= pos[1])
            && (from[0] - pos[0]).abs() < w + body.half_width
            && (from[2] - pos[2]).abs() < w + body.half_width
        {
            blocked_vertical = true;
            return;
        }
        // Old type-transition memberships can repeat an id. The minimum
        // time of impact is idempotent, unlike an additive pair impulse.
        contacts.get_or_insert_with(Contacts::default).add(
            pos,
            Aabb {
                half_width: w,
                height: candidate.height,
            },
        );
    };
    if let Some(grid) = players {
        let reach = (to[0] - from[0]).abs().max((to[2] - from[2]).abs()) + body.half_width + margin;
        grid.any(from, reach, |&(id, [x, _, z])| {
            if x + margin > min_x
                && x - margin < max_x
                && z + margin > min_z
                && z - margin < max_z
                && let Some(other) = entities.slot_of(id)
            {
                visit(other);
            }
            false
        });
    } else if !player && state.players.len() < mc_target_grid::MIN_CONSUMERS {
        entities.player_slots().for_each(visit);
    } else {
        let chunk = |n| mth::floor_i32(n).div_euclid(16);
        let (x0, x1) = (chunk(min_x - margin), chunk(max_x + margin));
        let (z0, z1) = (chunk(min_z - margin), chunk(max_z + margin));
        // A nonplayer can hit only players. Reject the entire sweep or keep
        // the original visit order, including repeated type-transition IDs.
        if !player
            && !flight
            && (z0..=z1).all(|z| {
                (x0..=x1).all(|x| entities.player_chunk_is_clear(ChunkPos { x, z }, outside))
            })
        {
            return to;
        }
        for z in z0..=z1 {
            for x in x0..=x1 {
                entities.for_each_slot_in_chunk(ChunkPos { x, z }, &mut visit);
            }
        }
    }
    if blocked_vertical {
        return from;
    }
    let Some(contacts) = contacts else { return to };
    contacts.limit(
        sampler,
        from,
        to,
        Aabb {
            half_width: body.half_width,
            height: body.height,
        },
        matches!(motion, Motion::Terrain { grounded: true }),
    )
}

/// A blocked component must not survive as carried drive or knockback.
pub(crate) fn limit_mob(
    state: &TickState,
    slot: EntitySlot,
    players: Option<&TargetGrid<'_>>,
    grounded: bool,
    pos: &mut [f64; 3],
    vel: &mut [f64; 3],
    impulse: &mut [f64; 2],
) {
    let sampler = TickSampler {
        world: &state.world,
        registry: &state.registry,
    };
    let clipped = limit(state, slot, *pos, grounded, &sampler, players);
    if clipped == *pos {
        return;
    }
    for axis in [0, 2] {
        if (clipped[axis] - pos[axis]).abs() > 1e-12 {
            vel[axis] = 0.0;
            impulse[axis / 2] = 0.0;
        }
    }
    *pos = clipped;
}

pub(crate) fn limit_delta(
    state: &TickState,
    slot: EntitySlot,
    sampler: &impl BlockSampler,
    fixed: &mut CollisionResolvedDisplacement,
) {
    let [x, y, z] = state.entities.pos(slot);
    let delta = &mut fixed.delta;
    let to = [x + delta.x, y + delta.y, z + delta.z];
    let clipped = limit(state, slot, to, fixed.grounded, sampler, None);
    if clipped != to {
        delta.x = clipped[0] - x;
        delta.y = clipped[1] - y;
        delta.z = clipped[2] - z;
    }
}
