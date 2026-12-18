//! Server ticks in a loaded Nether volume. Only the terrain and player move
//! after summon; the ghast and any fireballs are driven by the live goals.
use super::*;
use crate::boundary::PlayerInput;
use crate::dimensions::Dimension;
use crate::projectiles::ProjectileKind;
use crate::tick::run_tick;
use mc_domain::ConnectionId;
use std::sync::Arc;

const START: [f64; 3] = [8.0, 192.0, 8.0];
const PLAYER: [f64; 3] = [32.0, 192.0, 8.0];

struct Platform(mc_world::Chunk);

impl mc_world::ChunkGenerator for Platform {
    fn generate(&self, pos: mc_world::ChunkPos) -> mc_world::Chunk {
        let mut chunk = self.0.clone();
        chunk.pos = pos;
        chunk
    }
}

fn arena() -> (TickState, EntityId) {
    let registry = Arc::new(crate::registry::CoreRegistry::load(None).unwrap());
    let air = mc_world::BlockStateId(registry.states.air);
    let mut chunk = mc_world::Chunk::empty_with_geometry(
        mc_world::ChunkPos { x: 0, z: 0 },
        air,
        mc_data::Identifier::parse("minecraft:nether_wastes").unwrap(),
        Dimension::Nether.geometry(),
    );
    for x in 0..16 {
        for z in 0..16 {
            chunk.set_block(x, 191, z, mc_world::BlockStateId(registry.states.stone));
        }
    }
    chunk.status = "minecraft:full".into();
    mc_light::bake_missing(&mut chunk, &registry.light);
    let world = crate::world::ChunkWorld::new(
        42,
        Arc::new(Platform(chunk)),
        &registry,
        air,
        [8, 192, 8],
        Dimension::Nether.geometry(),
    );
    let mut state = TickState::new(registry, world, 2, 512);
    state.dimension = Dimension::Nether;
    state.difficulty = mc_survival::Difficulty::Normal;
    state.gamerules.insert("spawn_mobs".into(), "false".into());
    state.mob_griefing.ghast_block_damage = false;
    state.tickets.insert(
        "arena".to_owned(),
        (crate::boundary::ChunkPos { x: 0, z: 0 }, 2),
    );
    state.world.ensure_blocking(&state.desired_chunks());
    let connection = ConnectionId(1);
    run_tick(
        &mut state,
        &[PlayerInput::Join {
            connection,
            uuid: Uuid::from_u128(1),
            name: "target".to_owned(),
            permission_level: 0,
        }],
    );
    let player = state.connections.entity_of(connection).unwrap();
    let slot = state.entities.slot_of(player).unwrap();
    state.entities.set_pos(slot, PLAYER);
    state.entities.row_mut(slot).protected_until = 0;
    (state, player)
}

fn summon(state: &mut TickState, pos: [f64; 3]) -> EntityId {
    let kind = summons::type_id(state, "minecraft:ghast").unwrap();
    let id = state.spawn_mob(kind, pos, 10.0);
    let slot = state.entities.slot_of(id).unwrap();
    state.entities.set_rot(slot, 90.0, 0.0); // faces west; player due east
    state.entities.set_ground(slot, pos[1] == START[1]);
    assert_eq!(state.entities.vel(slot), [0.0; 3]);
    id
}

fn cap(state: &mut TickState, solid: bool) {
    let block = if solid {
        state.registry.states.stone
    } else {
        state.registry.states.air
    };
    for x in 6..10 {
        for z in 6..10 {
            state.world.set_block(x, 196, z, block);
        }
    }
}

fn cover(state: &mut TickState, solid: bool) {
    let block = if solid {
        state.registry.states.stone
    } else {
        state.registry.states.air
    };
    for y in 192..=196 {
        for z in 4..=14 {
            state.world.set_block(24, y, z, block);
        }
    }
}

fn charging(state: &TickState, ghast: EntityId) -> bool {
    let slot = state.entities.slot_of(ghast).unwrap();
    state
        .entities
        .row(slot)
        .appearance
        .extra
        .contains(&(16, EntityDataValue::Boolean(true)))
}

fn shot(state: &TickState, ghast: EntityId) -> Option<EntitySlot> {
    state.entities.slots().find(|&slot| {
        state
            .entities
            .row(slot)
            .projectile
            .as_ref()
            .is_some_and(|p| {
                p.kind == ProjectileKind::Fireball
                    && crate::projectiles::owner_id(state, p) == Some(ghast)
            })
    })
}

fn faces(state: &TickState, ghast: EntityId, target: [f64; 3]) {
    let slot = state.entities.slot_of(ghast).unwrap();
    let [x, _, z] = state.entities.pos(slot);
    let [yaw, pitch, head] = state.entities.rot(slot);
    let (dx, dz) = (target[0] - x, target[2] - z);
    let min_projection = 0.999 * mc_physics::mth::length2(dx, dz);
    for angle in [yaw, head] {
        let angle = f64::from(angle).to_radians();
        let sin = f64::from(mc_physics::mth::sin(angle));
        let cos = f64::from(mc_physics::mth::cos(angle));
        assert!(
            cos * dz - sin * dx > min_projection,
            "yaw={yaw}, head={head}, target={target:?}"
        );
    }
    assert_eq!(pitch, 0.0);
}

#[test]
fn ghast_lifts_from_nether_platform_before_its_first_owned_shot() {
    let (mut state, _) = arena();
    let id = summon(&mut state, START);
    let mut lift = 0.0_f64;
    for tick in 1..=60 {
        run_tick(&mut state, &[]);
        let slot = state.entities.slot_of(id).unwrap();
        let pos = state.entities.pos(slot);
        if let Some(fireball) = shot(&state, id) {
            assert!(
                lift > 0.1,
                "no unaided ascent before launch: lift={lift}, pos={pos:?}"
            );
            assert!(!state.entities.ground(slot));
            faces(&state, id, PLAYER);
            let [vx, _, vz] = state.entities.vel(fireball);
            let [x, _, z] = state.entities.pos(fireball);
            assert!(vx * (PLAYER[0] - x) + vz * (PLAYER[2] - z) > 0.0);
            assert!(!charging(&state, id), "the launch ends the charge");
            eprintln!(
                "platform: launch={tick} prior_lift={lift:.3} pos={pos:?} yaw={}",
                state.entities.rot(slot)[0]
            );
            return;
        }
        lift = lift.max(pos[1] - START[1]);
    }
    panic!("no owned launch at the visible player");
}

#[test]
fn ghast_open_volume_has_both_vertical_directions_and_coasts() {
    let (mut state, _) = arena();
    let flights = [-8.0, 0.0, 8.0, 16.0].map(|x| {
        let pos = [x, 220.0, 8.0];
        (summon(&mut state, pos), pos)
    });
    run_tick(&mut state, &[]);
    let first = flights.map(|(id, pos)| {
        let at = state.entities.pos(state.entities.slot_of(id).unwrap());
        let d = distance_sq(at, pos).sqrt();
        assert!((d - 0.1).abs() < 1e-6, "first free-flight step={d}");
        (id, at)
    });
    let ys = first.map(|(_, at)| at[1] - 220.0);
    assert!(
        ys.iter().any(|&y| y > 0.0) && ys.iter().any(|&y| y < 0.0),
        "dy={ys:?}"
    );
    run_tick(&mut state, &[]);
    for (id, at) in first {
        let next = state.entities.pos(state.entities.slot_of(id).unwrap());
        let coast = distance_sq(at, next).sqrt();
        assert!((coast - 0.091).abs() < 1e-6, "second step={coast}");
        faces(
            &state,
            id,
            [2.0 * next[0] - at[0], next[1], 2.0 * next[2] - at[2]],
        );
    }
    eprintln!("open volume: first dy={ys:?}, second steps coast at 0.091");
}

#[test]
fn ghast_rejects_blocked_courses_until_low_ceiling_opens() {
    let (mut state, _) = arena();
    cap(&mut state, true);
    let id = summon(&mut state, START);
    for _ in 0..16 {
        run_tick(&mut state, &[]);
        let pos = state.entities.pos(state.entities.slot_of(id).unwrap());
        assert_eq!(pos, START, "do not slide along a blocked diagonal");
    }
    cap(&mut state, false);
    for _ in 0..30 {
        run_tick(&mut state, &[]);
    }
    let pos = state.entities.pos(state.entities.slot_of(id).unwrap());
    assert!(
        pos[1] > START[1] + 0.1,
        "stuck after ceiling removal: {pos:?}"
    );
    eprintln!("opened ceiling: pos={pos:?}");
}

#[test]
fn ghast_faces_player_behind_and_follows_side_step_under_cover() {
    let (mut state, player) = arena();
    cap(&mut state, true);
    let id = summon(&mut state, START);
    for _ in 0..11 {
        run_tick(&mut state, &[]);
    }
    assert!(charging(&state, id));
    faces(&state, id, PLAYER);
    cover(&mut state, true);
    let moved = [PLAYER[0], PLAYER[1], PLAYER[2] + 6.0];
    state
        .entities
        .set_pos(state.entities.slot_of(player).unwrap(), moved);
    for _ in 0..12 {
        run_tick(&mut state, &[]);
        assert!(shot(&state, id).is_none());
        faces(&state, id, moved);
    }
    assert!(!charging(&state, id));
    cover(&mut state, false);
    for _ in 0..20 {
        run_tick(&mut state, &[]);
    }
    let fireball = shot(&state, id).expect("reacquired after cover");
    let [vx, _, vz] = state.entities.vel(fireball);
    assert!(vx > 0.0 && vz > 0.0 && (vz / vx - 0.25).abs() < 0.001);
    faces(&state, id, moved);
}

#[test]
fn ghast_cover_unwinds_partial_charge_and_preserves_post_launch_cooldown() {
    let (mut state, _) = arena();
    cap(&mut state, true);
    let id = summon(&mut state, START);
    for _ in 0..15 {
        run_tick(&mut state, &[]);
    }
    assert!(charging(&state, id));
    cover(&mut state, true);
    for _ in 0..3 {
        run_tick(&mut state, &[]);
    }
    assert!(
        charging(&state, id),
        "three hidden ticks must not erase a 15-tick charge"
    );
    cover(&mut state, false);
    for _ in 0..7 {
        run_tick(&mut state, &[]);
        assert!(shot(&state, id).is_none());
    }
    run_tick(&mut state, &[]);
    let first = shot(&state, id).expect("charge resumed at 12");
    let first_id = state.entities.body(first).id;
    assert!(!charging(&state, id));
    cover(&mut state, true);
    for _ in 0..25 {
        run_tick(&mut state, &[]);
        assert!(shot(&state, id).is_none_or(|slot| state.entities.body(slot).id == first_id));
    }
    cover(&mut state, false);
    for _ in 0..59 {
        run_tick(&mut state, &[]);
        assert!(shot(&state, id).is_none(), "cover must not skip cooldown");
    }
    run_tick(&mut state, &[]);
    let second = shot(&state, id).expect("second launch after 60 clear ticks");
    assert_ne!(state.entities.body(second).id, first_id);
}

#[test]
fn ghast_height_filter_applies_again_after_sight_memory_expires() {
    let (mut state, player) = arena();
    cap(&mut state, true);
    let id = summon(&mut state, START);
    let player = state.entities.slot_of(player).unwrap();
    let ledge = [32.0, 197.0, 8.0];
    state
        .world
        .set_block(32, 196, 8, state.registry.states.stone);
    for _ in 0..10 {
        run_tick(&mut state, &[]);
    }
    // The first sighting is at the same height. Ascending five blocks
    // does not break an established lock, unlike a new search.
    state.entities.set_pos(player, ledge);
    run_tick(&mut state, &[]);
    assert!(charging(&state, id));
    state.entities.set_pos(player, PLAYER);
    cover(&mut state, true);
    for _ in 0..62 {
        run_tick(&mut state, &[]);
        assert!(shot(&state, id).is_none());
    }
    state.entities.set_pos(player, ledge);
    cover(&mut state, false);
    for _ in 0..21 {
        run_tick(&mut state, &[]);
        assert!(!charging(&state, id));
        assert!(shot(&state, id).is_none());
    }
    state.entities.set_pos(player, PLAYER);
    for _ in 0..20 {
        run_tick(&mut state, &[]);
    }
    assert!(shot(&state, id).is_some());
}
