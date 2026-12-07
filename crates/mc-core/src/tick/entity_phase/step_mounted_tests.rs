//! Mounted motion replays of the seed-935 battle recordings.
use super::*;
use crate::battle::formation::{FormationRuntime, Order, RegimentSpec};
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
    #[serde(flatten)]
    terrain: Terrain,
}

#[derive(serde::Deserialize)]
struct Terrain {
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

fn terrain_fixture(terrain: &Terrain) -> TickState {
    let [x, y, z] = terrain.origin;
    let mut state = world_fixture(
        x..=x + terrain.height[0].len() as i32 - 1,
        z..=z + terrain.height.len() as i32 - 1,
    );
    for (dz, row) in terrain.height.iter().enumerate() {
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
    for (name, columns) in &terrain.scenery {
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

fn apply_projected_mount(
    state: &mut TickState,
    horse: EntitySlot,
    drive: [f64; 3],
    course: Option<[f64; 2]>,
) -> MoveWrite {
    let columns = &mut state.hostile.battle.columns;
    columns.mount_courses.clear();
    if let Some(course) = course {
        columns.mount_courses.insert(horse, course);
    }
    columns.drive_by_slot[horse.0 as usize] = drive;
    apply_step(state, horse)
}

#[expect(
    clippy::disallowed_methods,
    reason = "Match the recorded wire observer's Euclidean angle and distance tests, not the game's math tables"
)]
fn continuing_sway(samples: &[([f64; 3], u8)], min_step: f64) -> usize {
    samples
        .windows(5)
        .filter(|sample| {
            let intervals: [([f64; 2], i8); 4] = std::array::from_fn(|i| {
                let (a, yaw_a) = sample[i];
                let (b, yaw_b) = sample[i + 1];
                ([b[0] - a[0], b[2] - a[2]], yaw_b.wrapping_sub(yaw_a) as i8)
            });
            intervals.iter().all(|([x, z], turn)| {
                x.hypot(*z) >= min_step && (32..128).contains(&turn.unsigned_abs())
            }) && intervals.windows(2).all(|pair| {
                let ([x, z], a) = pair[0];
                let ([u, v], b) = pair[1];
                a.signum() != b.signum()
                    && x * u + z * v >= 65_f64.to_radians().cos() * x.hypot(z) * u.hypot(v)
            })
        })
        .count()
}

type RetreatSample = ([f64; 3], u8);

#[expect(
    clippy::disallowed_methods,
    reason = "Normalize the fixture's input vector at its recorded speed independently of production steering"
)]
fn retreat_samples(replay: &Retreat, battle_start: u64) -> (Vec<RetreatSample>, [f64; 3]) {
    let mut state = terrain_fixture(&replay.terrain);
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
    let mut escape = serde::Deserialize::deserialize(&replay.escape).unwrap();
    let formation = FormationRuntime::default();
    let mut samples = Vec::new();
    for wire_tick in replay.first_tick..=replay.last_tick {
        state.tick = wire_tick;
        let pos = state.entities.pos(horse);
        // The enemy formation faces -Z. Routing reflects an away vector
        // that points back through the enemy line onto that facing.
        let [dx, dz] = [pos[0] - replay.enemy[0], -(pos[2] - replay.enemy[1]).abs()];
        let speed = 5.4 / dx.hypot(dz);
        let mut course = None;
        let velocity = around_obstacles(
            &crate::battle::Frame {
                entities: &state.entities,
                registry: &state.registry,
                world: &state.world,
                tick: wire_tick - battle_start - 1,
            },
            &formation,
            horse,
            [dx * speed, 0.0, dz * speed],
            [dx, dz],
            Mover::Mounted {
                escape: &mut escape,
                course: &mut course,
                keep_bypass: false,
            },
        );
        let moved = apply_projected_mount(&mut state, horse, velocity, course);
        if (wire_tick - replay.first_tick).is_multiple_of(3) {
            samples.push((moved.pos, packet_yaw(moved.rotation[0])));
        }
    }
    (samples, state.entities.pos(horse))
}

fn replay_retreat(case: &str) {
    // Positions and retained escape come from the late take's WAL; solid
    // column heights and scenery come from the stopped seed-935 world.
    let cases: Vec<Retreat> =
        serde_json::from_str(include_str!("step_mounted_terrain.json")).unwrap();
    let replay = cases.into_iter().find(|r| r.name == case).unwrap();
    let (samples, end) = retreat_samples(&replay, 2485);
    assert_eq!(continuing_sway(&samples, 0.6), 0, "{case}: {samples:?}");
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

fn replay_terrace_1069(battle_start: u64, start: [f64; 3], velocity: [f64; 3], wire_yaws: [u8; 5]) {
    // Round-five extended natural takes: WAL pose at 9544, the southwest
    // escape installed at elapsed tick 7025, then wire samples 9545..9557.
    let replay = Retreat {
        name: "1069".to_owned(),
        first_tick: 9545,
        last_tick: 9557,
        start,
        velocity,
        ground: false,
        yaw: 765.0,
        escape: serde_json::json!({
            "way": [-std::f64::consts::FRAC_1_SQRT_2, std::f64::consts::FRAC_1_SQRT_2],
            "until": 7085
        }),
        enemy: [-101.1, 143.526_000_000_001_52],
        terrain: serde_json::from_str(include_str!("step_mounted_terrace_1069.json")).unwrap(),
    };
    let (samples, end) = retreat_samples(&replay, battle_start);
    assert_eq!(
        continuing_sway(&samples, 0.60),
        0,
        "horse 1069 at ticks 9545..9557: {samples:?}; recorded yaw bytes: {wire_yaws:?}"
    );
    assert!(
        end[2] - samples[0].0[2] >= 2.4,
        "horse 1069 stalled or doubled back on the terrace: {samples:?}"
    );
}

#[test]
fn battle_mount_wire_replay_rout_1069_extended() {
    replay_terrace_1069(
        2498,
        [
            -246.444_398_340_152_05,
            101.419_999_986_886_98,
            182.301_757_812_5,
        ],
        [-3.818_376_618_407_342, 8.399_999_737_739_563, 0.0],
        [32, 224, 0, 224, 0],
    );
}

#[test]
fn battle_mount_wire_replay_rout_1069_confirmation() {
    replay_terrace_1069(
        2497,
        [
            -246.635_317_171_072_42,
            101.753_199_974_036_22,
            182.301_757_812_5,
        ],
        [-3.818_376_618_407_342, 6.663_999_742_984_772, 0.0],
        [32, 0, 32, 224, 0],
    );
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

#[derive(serde::Deserialize)]
struct CapturedDetour {
    terrain: Terrain,
    pos: [f64; 3],
    vel: [f64; 3],
    yaw: f32,
    ground: bool,
    escape: serde_json::Value,
    first_elapsed: u64,
    positions: [[f64; 3]; 5],
    neighbours: Vec<Vec<[f64; 3]>>,
    pursuit: Vec<[f64; 2]>,
}

fn detour_neighbours() -> FormationRuntime {
    let mut formation = FormationRuntime::default();
    formation
        .add_regiment(
            RegimentSpec {
                id: 1,
                faction: 1,
                origin: [0.0; 3],
                facing: [0.0, 1.0],
                files: 4,
                frontage: 2.0,
                order: Order::Advance,
            },
            &[EntityId(12), EntityId(16), EntityId(52), EntityId(54)],
        )
        .unwrap();
    formation
}

fn detour_sample(
    replay: &CapturedDetour,
    state: &mut TickState,
    formation: &mut FormationRuntime,
    slots: (EntitySlot, EntitySlot),
    offset: usize,
    escape: &mut Option<crate::battle::steering::Escape>,
) -> MoveWrite {
    let (rider, horse) = slots;
    let elapsed = replay.first_elapsed + offset as u64;
    state.tick = elapsed;
    let speed = if replay.pursuit.is_empty() { 4.6 } else { 6.4 };
    // During the retained leg only the requested speed matters. After expiry,
    // replay the actual approach to the two successive combat targets.
    let [x, z] = replay
        .pursuit
        .get(offset.saturating_sub(9))
        .copied()
        .unwrap_or([0.0, speed]);
    let mut course = None;
    let drive = around_obstacles(
        &crate::battle::Frame {
            entities: &state.entities,
            registry: &state.registry,
            world: &state.world,
            tick: elapsed - 1, // WAL elapsed is the post-step clock.
        },
        formation,
        horse,
        [x, 0.0, z],
        [x, z],
        Mover::Mounted {
            escape,
            course: &mut course,
            keep_bypass: true,
        },
    );
    let drive = if let Some(neighbours) = replay.neighbours.get(offset) {
        formation.members[0].pos = state.entities.pos(rider);
        for (i, member) in formation.members.iter_mut().skip(1).enumerate() {
            member.alive = neighbours.get(i).is_some_and(|&pos| {
                member.pos = pos;
                true
            });
        }
        formation.neighbours.rebuild(&formation.members);
        crate::battle::cavalry::replay_horse_gap(formation, state.entities.pos(horse), drive)
    } else {
        drive
    };
    apply_projected_mount(state, horse, drive, course)
}

fn replay_detour(case: &str, min_step: f64, expected_yaws: [u8; 5]) {
    let mut cases: HashMap<String, CapturedDetour> =
        serde_json::from_str(include_str!("step_mounted_detours.json")).unwrap();
    let replay = cases.remove(case).unwrap();
    let mut state = terrain_fixture(&replay.terrain);
    let (rider, horse) = spawn_mount(&mut state, replay.pos);
    let rider = state.entities.slot_of(rider).unwrap();
    state.entities.set_ground(horse, replay.ground);
    state.entities.set_vel(horse, replay.vel);
    state
        .entities
        .set_facing(horse, [replay.yaw, 0.0, replay.yaw]);
    state.entities.prepare_motion_hints(&state.registry);
    let columns = &mut state.hostile.battle.columns;
    columns.drive_by_slot.resize(state.entities.len(), [0.0; 3]);
    columns.index_by_slot.resize(state.entities.len(), None);
    columns.index_by_slot[horse.0 as usize] = Some(0);
    columns.carried.push(true);
    let mut escape = serde::Deserialize::deserialize(&replay.escape).unwrap();
    let mut formation = detour_neighbours();
    formation.members[0].alive = true;
    let mut samples = [([0.0; 3], 0); 5];
    for i in 0..13 {
        let moved = detour_sample(
            &replay,
            &mut state,
            &mut formation,
            (rider, horse),
            i,
            &mut escape,
        );
        if i % 3 == 0 {
            samples[i / 3] = (moved.pos, packet_yaw(moved.rotation[0]));
        }
    }
    for ((pos, _), recorded) in samples.iter().zip(replay.positions) {
        assert!(
            pos.iter()
                .zip(recorded)
                .all(|(a, b)| (a - b).abs() < 1.0e-5),
            "horse {case} did not follow the recorded course: {samples:?}"
        );
    }
    let yaw = samples.map(|(_, yaw)| yaw);
    assert_eq!(
        continuing_sway(&samples, min_step),
        0,
        "horse {case}: alternating packet turns in recorded continuing motion: {yaw:?}"
    );
    assert_eq!(
        yaw, expected_yaws,
        "horse {case} must face its selected leg"
    );
}

#[test]
fn battle_mount_wire_replay_detour_slow_13() {
    // Original wire ticks 2792..2804. Matching recapture WAL ticks 2858..2870:
    // the same SE detour climbs two steps while the spacing projection bends it.
    replay_detour("13", 0.15, [160; 5]);
}

#[test]
fn battle_mount_wire_replay_detour_fast_1107() {
    // Wire and WAL ticks 4143..4155: brush a trunk during the NW detour,
    // then keep the genuine turns onto the post-detour pursuit legs.
    replay_detour("1107", 0.60, [96, 96, 96, 155, 115]);
}

#[derive(serde::Deserialize)]
struct PursuitReplay {
    terrain: Terrain,
    pos: [f64; 3],
    vel: [f64; 3],
    yaw: f32,
    ground: bool,
    wire_tick: u64,
    index: usize,
    enemy: i32,
    neighbour_ids: Vec<i32>,
    inputs: [PursuitInput; 12],
    positions: [[f64; 3]; 5],
    wire_yaws: [u8; 5],
}

#[derive(serde::Deserialize)]
struct PursuitInput([f64; 3], Vec<[f64; 3]>);

fn pursuit_formation(replay: &PursuitReplay, rider: EntityId) -> FormationRuntime {
    let mut formation = FormationRuntime::default();
    // Empty roster entries preserve the real battle index, which determines
    // the rider's individual pursuit point around the opponent.
    let mut ids: Vec<_> = (0..replay.index)
        .map(|i| EntityId(100_000 + i as i32))
        .collect();
    ids.push(rider);
    ids.extend(replay.neighbour_ids.iter().copied().map(EntityId));
    for (i, regiment) in ids.chunks(1000).enumerate() {
        formation
            .add_regiment(
                RegimentSpec {
                    id: i as u32 + 1,
                    faction: 1,
                    origin: replay.pos,
                    facing: [0.0, -1.0],
                    files: 1,
                    frontage: 2.0,
                    order: Order::Hold,
                },
                regiment,
            )
            .unwrap();
    }
    formation
}

fn pursuit_samples(replay: &PursuitReplay, tail_churn: bool) -> [RetreatSample; 5] {
    let mut state = terrain_fixture(&replay.terrain);
    // At tick 3573 the live horse's derived battle column rose from 2169
    // to 2170 while its accepted terrain bypass still had 59 ticks left.
    let newcomer = tail_churn.then(|| {
        let kind = state.registry.entity_type_id("minecraft:husk").unwrap();
        let id = state.spawn_mob(kind, replay.pos, 20.0);
        state.entities.slot_of(id).unwrap()
    });
    let (rider, horse) = spawn_mount(&mut state, replay.pos);
    state.entities.set_ground(horse, replay.ground);
    state.entities.set_vel(horse, replay.vel);
    state
        .entities
        .set_facing(horse, [replay.yaw, 0.0, replay.yaw]);
    state.entities.prepare_motion_hints(&state.registry);
    state.hostile.battle.formation = pursuit_formation(replay, rider);
    let mut samples = [(replay.pos, packet_yaw(replay.yaw)); 5];
    for (offset, PursuitInput(pos, neighbours)) in replay.inputs.iter().enumerate() {
        state.tick = replay.wire_tick + offset as u64 + 1;
        if state.tick == 3573
            && let Some(slot) = newcomer
        {
            state.entities.set_faction(slot, 1);
        }
        let target = crate::battle::EnemyTarget {
            id: EntityId(replay.enemy),
            pos: *pos,
            distance: 0.0, // Only the captured position feeds the cavalry pass.
        };
        crate::battle::cavalry::replay_pursuit(
            &mut state,
            replay.index,
            target,
            neighbours,
            replay.wire_tick - 2485 + offset as u64,
        );
        let moved = apply_step(&mut state, horse);
        if (offset + 1).is_multiple_of(3) {
            samples[(offset + 1) / 3] = (moved.pos, packet_yaw(moved.rotation[0]));
        }
    }
    samples
}

fn replay_crowded_pursuit(case: &str) {
    let mut cases: HashMap<String, PursuitReplay> =
        serde_json::from_str(include_str!("step_mounted_pursuit.json")).unwrap();
    let replay = cases.remove(case).unwrap();
    let tail_churn = case == "2125";
    let samples = pursuit_samples(&replay, tail_churn);
    let yaws = samples.map(|(_, yaw)| yaw);
    let exact_samples = if tail_churn { 3 } else { samples.len() };
    for ((pos, _), recorded) in samples[..exact_samples].iter().zip(replay.positions) {
        assert!(
            pos.iter()
                .zip(recorded)
                .all(|(a, b)| (a - b).abs() < 1.0e-5),
            "horse {case} did not follow the recorded course: {samples:?}"
        );
    }
    assert_eq!(
        continuing_sway(&samples, 0.15),
        0,
        "horse {case} at tick {}: {yaws:?}; recorded wire: {:?}; samples: {samples:?}",
        replay.wire_tick,
        replay.wire_yaws,
    );
    if tail_churn {
        assert_eq!(
            &yaws[2..],
            &[96; 3],
            "horse must keep its northwest bypass across tail churn"
        );
        let ([x0, _, z0], _) = samples[2];
        let ([x1, _, z1], _) = samples[4];
        assert!(
            x0 - x1 > 1.0 && z0 - z1 > 1.0,
            "horse stalled on its northwest bypass after tail churn: {samples:?}"
        );
    } else {
        assert!(
            yaws[1..].iter().all(|yaw| (145..=148).contains(yaw)),
            "horse must face its northeast pursuit, not either crowd correction: {yaws:?}"
        );
    }
}

#[test]
fn battle_mount_wire_replay_crowded_pursuit_2125() {
    // All three round-four baselines: wire ticks 3566..3578. Target 1036
    // stays selected across the terrace jump, bypass, and crowded landing.
    replay_crowded_pursuit("2125");
}

#[test]
fn battle_mount_wire_replay_crowded_pursuit_1133() {
    // Extended round-four take: first window at wire ticks 7945..7957.
    // Horse 1133 keeps pursuing target 26 in a moving pocket of neighbours.
    replay_crowded_pursuit("1133");
}

fn attack_place_samples(case: &str) -> [RetreatSample; 5] {
    let mut cases: HashMap<String, PursuitReplay> =
        serde_json::from_str(include_str!("step_mounted_attack_place.json")).unwrap();
    let replay = cases.remove(case).unwrap();
    let samples = pursuit_samples(&replay, false);
    for ((actual, _), recorded) in samples.iter().zip(replay.positions) {
        assert!(
            actual
                .iter()
                .zip(recorded)
                .all(|(a, b)| (a - b).abs() < 1.0e-5),
            "horse {case} lost its recorded progress: {samples:?}"
        );
    }
    assert_eq!(
        continuing_sway(&samples, 0.15),
        0,
        "horse {case} at tick {} still sways; recorded yaws {:?}; now {samples:?}",
        replay.wire_tick,
        replay.wire_yaws,
    );
    samples
}

#[test]
fn battle_mount_wire_replay_attack_place_2131() {
    // R7: the attack place moves on the terrace. Keep the horse's progress
    // and genuine southeast bypass, not the alternating dressing turns.
    let samples = attack_place_samples("2131");
    assert_eq!(samples[4].1, 160, "lost the real southeast detour");
}

#[test]
fn battle_mount_wire_replay_attack_place_39() {
    // R8: the flat fixture isolates the half-block course boundary from the
    // small step down. The horse must keep the southwest gallop facing.
    let samples = attack_place_samples("39");
    assert!(
        samples[1..].iter().all(|&(_, yaw)| yaw == 98),
        "{samples:?}"
    );
}
