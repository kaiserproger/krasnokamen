//! Residuals from the late seed-935 run and the slow horse-69 close-up.
use super::*;
use crate::battle::formation::{Order, RegimentSpec};
use crate::battle::steering::{Mover, around_obstacles};

#[derive(serde::Deserialize)]
struct Retreat {
    name: String,
    first_tick: u64,
    last_tick: u64,
    start: [f64; 3],
    velocity: [f64; 3],
    ground: bool,
    yaw: f32,
    escape: serde_json::Value,
    enemy: [f64; 2],
    origin: [i32; 3],
    height: Vec<String>,
    scenery: HashMap<String, Vec<(i32, i32, Vec<i32>)>>,
}

fn world_fixture(x: std::ops::RangeInclusive<i32>, z: std::ops::RangeInclusive<i32>) -> TickState {
    let registry = Arc::new(CoreRegistry::load(None).expect("registry"));
    let world = crate::horde_bench::flat_world(&registry);
    let mut state = TickState::new(registry, world, 2, 512);
    let mut chunks = HashMap::default();
    for x in x.start().div_euclid(16)..=x.end().div_euclid(16) {
        for z in z.start().div_euclid(16)..=z.end().div_euclid(16) {
            chunks.insert(ChunkPos { x, z }, 0);
        }
    }
    state.world.ensure_blocking(&chunks);
    state
        .world
        .set_active_chunks(chunks.into_keys().collect(), state.tick);
    state
}

fn terrain_fixture(replay: &Retreat) -> TickState {
    let [x, y, z] = replay.origin;
    let mut state = world_fixture(
        x..=x + replay.height[0].len() as i32 - 1,
        z..=z + replay.height.len() as i32 - 1,
    );
    for (dz, row) in replay.height.iter().enumerate() {
        for (dx, top) in row.chars().enumerate() {
            let height = top.to_digit(16).unwrap() as i32;
            for dy in -3..height {
                state.world.set_block(
                    x + dx as i32,
                    y + dy,
                    z + dz as i32,
                    state.registry.states.stone,
                );
            }
        }
    }
    for (name, columns) in &replay.scenery {
        let id = mc_data::Identifier::parse(name).unwrap();
        let block = state.registry.blocks.block(&id).unwrap().default.0;
        for (x, z, ys) in columns {
            for &y in ys {
                state.world.set_block(*x, y, *z, block);
            }
        }
    }
    state.world.fold_overlay();
    state
}

fn apply_step(state: &mut TickState, horse: EntitySlot) -> MoveWrite {
    let moved = replay_step(state, horse);
    state.entities.set_pos(horse, moved.pos);
    state.entities.set_vel(horse, moved.vel);
    state.entities.set_ground(horse, moved.ground);
    state.entities.set_facing(horse, moved.rotation);
    crate::mounts::sync_rider(state, horse);
    moved
}

#[expect(
    clippy::disallowed_methods,
    reason = "Match the recorded wire observer's Euclidean angle and distance tests, not the game's math tables"
)]
fn continuing_fast_sway(samples: &[([f64; 3], u8)]) -> usize {
    samples
        .windows(5)
        .filter(|sample| {
            let intervals: [([f64; 2], i8); 4] = std::array::from_fn(|i| {
                let (a, yaw_a) = sample[i];
                let (b, yaw_b) = sample[i + 1];
                ([b[0] - a[0], b[2] - a[2]], yaw_b.wrapping_sub(yaw_a) as i8)
            });
            intervals.iter().all(|([x, z], turn)| {
                x.hypot(*z) >= 0.6 && (32..128).contains(&turn.unsigned_abs())
            }) && intervals.windows(2).all(|pair| {
                let ([x, z], a) = pair[0];
                let ([u, v], b) = pair[1];
                a.signum() != b.signum()
                    && x * u + z * v >= 65_f64.to_radians().cos() * x.hypot(z) * u.hypot(v)
            })
        })
        .count()
}

#[expect(
    clippy::disallowed_methods,
    reason = "Normalize the fixture's input vector at its recorded speed independently of production steering"
)]
fn replay_retreat(case: &str) {
    // Positions and retained escape come from the late take's WAL; solid
    // column heights and scenery come from the stopped seed-935 world.
    let cases: Vec<Retreat> =
        serde_json::from_str(include_str!("step_mounted_terrain.json")).unwrap();
    let replay = cases.into_iter().find(|r| r.name == case).unwrap();
    let mut state = terrain_fixture(&replay);
    let (_, horse) = spawn_mount(&mut state, replay.start);
    state.entities.set_vel(horse, replay.velocity);
    state.entities.set_ground(horse, replay.ground);
    state
        .entities
        .set_facing(horse, [replay.yaw, 0.0, replay.yaw]);
    state.entities.prepare_motion_hints(&state.registry);
    let columns = &mut state.hostile.battle.columns;
    columns.drive_by_slot.resize(state.entities.len(), [0.0; 3]);
    columns.index_by_slot.resize(state.entities.len(), None);
    columns.index_by_slot[horse.0 as usize] = Some(0);
    columns.carried.push(true);
    let mut escape = serde_json::from_value(replay.escape).unwrap();
    let formation = crate::battle::formation::FormationRuntime::default();
    let mut samples = Vec::new();
    for wire_tick in replay.first_tick..=replay.last_tick {
        state.tick = wire_tick;
        let pos = state.entities.pos(horse);
        // The enemy formation faces -Z. Routing reflects an away vector
        // that points back through the enemy line onto that facing.
        let [dx, dz] = [pos[0] - replay.enemy[0], -(pos[2] - replay.enemy[1]).abs()];
        let speed = 5.4 / dx.hypot(dz);
        let velocity = around_obstacles(
            &crate::battle::Frame {
                entities: &state.entities,
                registry: &state.registry,
                world: &state.world,
                tick: wire_tick - 2486,
            },
            &formation,
            horse,
            [dx * speed, 0.0, dz * speed],
            [dx, dz],
            Mover::Mounted {
                escape: &mut escape,
                keep_bypass: false,
            },
        );
        state.hostile.battle.columns.drive_by_slot[horse.0 as usize] = velocity;
        let moved = apply_step(&mut state, horse);
        if (wire_tick - replay.first_tick).is_multiple_of(3) {
            samples.push((moved.pos, packet_yaw(moved.rotation[0])));
        }
    }
    let end = state.entities.pos(horse);
    assert_eq!(continuing_fast_sway(&samples), 0, "{case}: {samples:?}");
    // 1021 traverses a terrace toward +X/-Z; 1099 follows a shelf toward
    // +Z. A stall or a retreat in the opposite direction cannot pass.
    let [dx, dz] = [end[0] - replay.start[0], end[2] - replay.start[2]];
    let advance = if case == "1021" {
        (dx - dz) * std::f64::consts::FRAC_1_SQRT_2
    } else {
        dz
    };
    let ticks = replay.last_tick - replay.first_tick + 1;
    assert!(
        advance >= ticks as f64 * 0.14,
        "{case}: retreat stalled instead of getting around terrain: {end:?}"
    );
}

#[test]
fn battle_mount_wire_replay_rout_1021() {
    replay_retreat("1021");
}

#[test]
fn battle_mount_wire_replay_rout_1099_early() {
    replay_retreat("1099-a");
}

#[test]
fn battle_mount_wire_replay_rout_1099_late() {
    replay_retreat("1099-b");
}

#[test]
fn battle_mount_wire_replay_slow_slot_69() {
    // Horse 69 at elapsed 49, translated onto an unobstructed flat fixture.
    // The rank-two slot advances at 0.066/tick and is 0.03388 ahead on the
    // first step; the horse starts 0.01366 to its left.
    let mut state = world_fixture(0..=15, 0..=63);
    let start = [8.286_340_943, 64.0, 8.766_120_383];
    let (rider, horse) = spawn_mount(&mut state, start);
    state.entities.set_vel(horse, [-0.559_422, 0.0, 1.315_777]);
    state.entities.set_ground(horse, true);
    state
        .entities
        .set_facing(horse, [23.033_554, 0.0, 23.033_554]);
    let enemy = state.spawn_mob(
        state.registry.entity_type_id("minecraft:husk").unwrap(),
        [8.3, 64.0, 55.0],
        20.0,
    );
    state
        .entities
        .set_faction(state.entities.slot_of(enemy).unwrap(), 2);
    state.entities.prepare_motion_hints(&state.registry);
    let battle = &mut state.hostile.battle;
    for (faction, id, z, dir, order) in [
        (1, rider, 8.734, 1.0, Order::Advance),
        (2, enemy, 55.0, -1.0, Order::Hold),
    ] {
        battle
            .formation
            .add_regiment(
                RegimentSpec {
                    id: u32::from(faction),
                    faction,
                    origin: [8.3, 64.0, z],
                    facing: [0.0, dir],
                    files: 1,
                    frontage: 2.0,
                    order,
                },
                &[id],
            )
            .unwrap();
    }
    battle.running = true;
    // Discover the enemy front without consuming motion from the captured
    // horse pose. The next projection has the retained 0.066 leader pace.
    crate::battle::step(&mut state);
    let mut samples = Vec::new();
    for _ in 0..11 {
        state.tick += 1;
        crate::battle::step(&mut state);
        let moved = apply_step(&mut state, horse);
        samples.push((moved.pos, packet_yaw(moved.rotation[0])));
    }
    assert!(
        samples.iter().all(|(p, _)| p[0] <= 8.3 + 1.0e-9),
        "dressing sprint overshot its moving slot: {samples:?}"
    );
    let (last, yaw) = samples.last().unwrap();
    assert!(
        (last[0] - 8.3).abs() < 1.0e-9 && (last[2] - 9.46).abs() < 1.0e-9 && *yaw == 0,
        "horse must settle on the file and keep its leader's walking pace: {samples:?}"
    );
}
