//! Battle driver → entity step → sampled body yaw, with real terrain collision.
use super::*;
use mc_target_grid::TargetGrid;

struct Replay {
    first_tick: u64,
    start: [f64; 3],
    initial_y_speed: f64,
    initial_yaw: f32,
    terrain_origin: [i32; 2],
    heights: &'static [[i32; 7]; 7],
    drives: [[f64; 2]; 13],
    clipped: &'static [usize],
    ends: [[f64; 3]; 5],
    expected_wire_yaws: [f32; 5],
}

// Terrain from the stopped natural site-935 world, reduced to the solid
// columns intersecting these sweeps. The high column at (-100, 155) is the
// acacia trunk; the other clips are terrace faces.
const TRUNK: [[i32; 7]; 7] = [
    [110, 110, 110, 110, 110, 110, 110],
    [110, 110, 110, 110, 110, 110, 110],
    [109, 113, 109, 109, 109, 109, 110],
    [109, 109, 109, 109, 109, 109, 109],
    [109, 109, 109, 109, 109, 109, 109],
    [108, 108, 108, 108, 108, 108, 109],
    [108, 108, 108, 108, 108, 108, 108],
];
const TERRACE: [[i32; 7]; 7] = [
    [100, 100, 100, 100, 100, 100, 100],
    [101, 100, 100, 100, 100, 100, 100],
    [102, 101, 101, 100, 100, 100, 100],
    [102, 102, 102, 102, 101, 101, 101],
    [103, 103, 103, 102, 102, 102, 102],
    [103, 103, 103, 103, 103, 103, 102],
    [104, 104, 103, 103, 103, 103, 103],
];
const STAIRS: [[i32; 7]; 7] = [
    [104, 104, 104, 104, 104, 104, 104],
    [104, 104, 104, 104, 104, 105, 105],
    [104, 104, 104, 104, 105, 105, 106],
    [104, 104, 104, 105, 105, 106, 107],
    [104, 104, 104, 105, 106, 107, 107],
    [104, 104, 104, 105, 106, 107, 108],
    [104, 104, 104, 106, 107, 107, 108],
];

fn mount_fixture(replay: &Replay) -> (TickState, EntitySlot) {
    let registry = Arc::new(CoreRegistry::load(None).expect("registry"));
    let world = crate::horde_bench::flat_world(&registry);
    let mut state = TickState::new(registry, world, 2, 512);
    let [x0, z0] = replay.terrain_origin;
    let mut chunks = HashMap::default();
    for x in [x0, x0 + 6] {
        for z in [z0, z0 + 6] {
            chunks.insert(
                ChunkPos {
                    x: x.div_euclid(16),
                    z: z.div_euclid(16),
                },
                0,
            );
        }
    }
    state.world.ensure_blocking(&chunks);
    for (dz, row) in replay.heights.iter().enumerate() {
        for (dx, &height) in row.iter().enumerate() {
            for y in 99..113 {
                let block = if y < height {
                    state.registry.states.stone
                } else {
                    state.registry.states.air
                };
                state
                    .world
                    .set_block(x0 + dx as i32, y, z0 + dz as i32, block);
            }
        }
    }
    state.world.fold_overlay();
    let (_, slot) = spawn_mount(&mut state, replay.start);
    let [vx, vz] = replay.drives[0];
    state
        .entities
        .set_vel(slot, [vx, replay.initial_y_speed, vz]);
    state
        .entities
        .set_ground(slot, replay.initial_y_speed == 0.0);
    state
        .entities
        .set_facing(slot, [replay.initial_yaw, 0.0, replay.initial_yaw]);
    state.entities.prepare_motion_hints(&state.registry);
    // Replay the post-steering battle-column projection: the recorded drive
    // is input, not re-decided by targeting or the detour controller.
    let columns = &mut state.hostile.battle.columns;
    columns.drive_by_slot.resize(state.entities.len(), [0.0; 3]);
    columns.index_by_slot.resize(state.entities.len(), None);
    columns.index_by_slot[slot.0 as usize] = Some(0);
    columns.carried.push(true);
    columns.escape.push(None);
    (state, slot)
}

fn spawn_mount(state: &mut TickState, start: [f64; 3]) -> (EntityId, EntitySlot) {
    let spawn = |state: &mut TickState, name| {
        let type_id = state.registry.entity_type_id(name).expect("entity type");
        state.spawn_mob(type_id, start, 20.0)
    };
    let horse = spawn(state, "minecraft:horse");
    let rider = spawn(state, "minecraft:husk");
    state
        .entities
        .set_faction(state.entities.slot_of(rider).unwrap(), 1);
    crate::battle::cavalry::mount(state, rider, horse).unwrap();
    (rider, state.entities.slot_of(horse).unwrap())
}

#[path = "step_mounted_tests.rs"]
mod mounted;

fn replay_step(state: &TickState, slot: EntitySlot) -> MoveWrite {
    let no_targets = || TargetGrid::linear(&[]);
    let world = &state.world;
    let ctx = StepCtx {
        rows: &[],
        entities: &state.entities,
        battle: &state.hostile.battle,
        retained_targets: &state.hostile.targets,
        players: no_targets(),
        passive: passive_follow::Context {
            players: no_targets(),
            states: &state.players,
            locked: None,
        },
        dolphin_toys: &[],
        dolphin_targets: &Default::default(),
        villagers: no_targets(),
        golem_targets: no_targets(),
        piglin_targets: no_targets(),
        zoglin_targets: no_targets(),
        cow_cells: &Default::default(),
        world,
        chunk_loaded: &|x: i32, z: i32| world.has_chunk(x.div_euclid(16), z.div_euclid(16)),
        registry: &state.registry,
        tick: state.tick,
        chunk_revision: &|_, _| 0,
        unchanged_since: 0,
        difficulty: state.difficulty,
        sky_darken: 15,
    };
    let (row, _) = read_row(
        &PrepView::of(state),
        slot,
        state.entities.motion_flags(slot),
        1,
        &RarePrep::default(),
    );
    step_entity(&row, &ctx, &state.world.physics_reader()).0
}

fn packet_yaw(yaw: f32) -> u8 {
    // The packet cadence and Mth.packDegrees used by the retained native take.
    (yaw * 256.0 / 360.0).floor() as i32 as u8
}

fn replay_window(replay: Replay) {
    let (mut state, slot) = mount_fixture(&replay);
    let mut packet_yaws = [0; 5];
    for (i, [vx, vz]) in replay.drives.into_iter().enumerate() {
        state.tick = replay.first_tick + i as u64;
        state.hostile.battle.columns.drive_by_slot[slot.0 as usize] = [vx, 0.0, vz];
        let moved = replay_step(&state, slot);
        let clipped = (vx != 0.0 && moved.vel[0] == 0.0) || (vz != 0.0 && moved.vel[2] == 0.0);
        assert_eq!(
            clipped,
            replay.clipped.contains(&i),
            "clipping at tick {}",
            state.tick
        );
        if i % 3 == 0 {
            let end = replay.ends[i / 3];
            assert!(
                moved
                    .pos
                    .iter()
                    .zip(end)
                    .all(|(actual, expected)| (actual - expected).abs() < 1.0e-5),
                "tick {}: {:?} != {end:?}",
                state.tick,
                moved.pos
            );
            packet_yaws[i / 3] = packet_yaw(moved.rotation[0]);
        }
        state.entities.set_pos(slot, moved.pos);
        state.entities.set_vel(slot, moved.vel);
        state.entities.set_ground(slot, moved.ground);
        state.entities.set_facing(slot, moved.rotation);
    }
    let turns: [i8; 4] =
        std::array::from_fn(|i| packet_yaws[i + 1].wrapping_sub(packet_yaws[i]) as i8);
    let alternates = turns
        .windows(2)
        .all(|pair| pair[0].signum() != pair[1].signum());
    assert!(
        !alternates || turns.iter().any(|turn| turn.unsigned_abs() < 32),
        "alternating packet turns of at least 45° (wire units): {turns:?}"
    );
    // Match the intended headings, including the real turns, rather than
    // passing with a rate limit or with the body pinned to an arbitrary yaw.
    assert_eq!(packet_yaws, replay.expected_wire_yaws.map(packet_yaw));
}

// Independent windows from receipts/CavalrySwayPromote/residual-wire-motion.json
// and trace-935/server.log. Motion ticks precede instrumented wire ticks by one.
const FAST: f64 = 4.525_483_399_593_781_5;
const TIE: f64 = 4.525_483_399_594_066;
const DIAG: [f64; 2] = [FAST, -FAST];
const AXIAL: [f64; 2] = [FAST, 0.0];

#[test]
fn battle_mount_wire_replay_2171() {
    replay_window(Replay {
        first_tick: 4044,
        start: [-99.19569649882618, 109.0, 157.08025919014628],
        initial_y_speed: 0.0,
        initial_yaw: -1215.0,
        terrain_origin: [-101, 153],
        heights: &TRUNK,
        drives: [
            DIAG,
            [TIE, -FAST],
            AXIAL,
            AXIAL,
            DIAG,
            DIAG,
            [TIE, -FAST],
            DIAG,
            DIAG,
            DIAG,
            [TIE, -FAST],
            DIAG,
            DIAG,
        ],
        clipped: &[1, 8, 9],
        ends: [
            [-98.969422, 109.0, 156.853985],
            [-98.290600, 109.0, 156.698242],
            [-97.611777, 109.0, 156.019420],
            [-96.932955, 109.753200, 155.698242],
            [-96.254132, 110.249187, 155.019420],
        ],
        expected_wire_yaws: [-135.0, -90.0, -135.0, -135.0, -135.0],
    });
}

#[test]
fn battle_mount_wire_replay_2173() {
    let slow = 3.252_691_193_458_190_4;
    let close = 3.252_691_193_457_906;
    replay_window(Replay {
        first_tick: 4234,
        start: [-98.64444584381987, 109.02442400190516, 157.39513366299119],
        initial_y_speed: -3.0467039418596866,
        initial_yaw: -1639.1342,
        terrain_origin: [-101, 153],
        heights: &TRUNK,
        drives: [
            [-4.072140467895906, -4.937375012061125],
            [TIE, -FAST],
            DIAG,
            AXIAL,
            DIAG,
            DIAG,
            DIAG,
            [TIE, -FAST],
            DIAG,
            DIAG,
            [close, -slow],
            [slow, -slow],
            [close, -slow],
        ],
        clipped: &[2, 8, 9],
        ends: [
            [-98.848053, 109.0, 157.148265],
            [-98.169230, 109.0, 156.698242],
            [-97.490408, 109.0, 156.019420],
            [-96.811585, 109.753200, 155.698242],
            [-96.323682, 110.249187, 155.210339],
        ],
        expected_wire_yaws: [139.21875, -90.0, -135.0, -135.0, -135.0],
    });
}

#[test]
fn battle_mount_wire_replay_1139() {
    let mut drives = [[FAST, FAST]; 13];
    drives[0] = [6.4, 0.0];
    drives[12] = drives[0];
    replay_window(Replay {
        first_tick: 6300,
        start: [-221.3449175125474, 102.0, 176.1219693797937],
        initial_y_speed: 0.0,
        initial_yaw: 3870.0,
        terrain_origin: [-223, 174],
        heights: &TERRACE,
        drives,
        clipped: &[6, 7],
        ends: [
            [-221.024918, 102.0, 176.121969],
            [-220.346095, 102.0, 176.800792],
            [-219.667272, 102.420000, 177.301758],
            [-218.988450, 103.166109, 177.754306],
            [-218.215902, 103.176759, 178.206854],
        ],
        expected_wire_yaws: [-90.0, -45.0, -45.0, -45.0, -90.0],
    });
}

#[test]
fn battle_mount_wire_replay_63() {
    // Every drive is within 0.21° of the others; the -180° packet samples
    // came from surviving z velocity, never a steering decision.
    replay_window(Replay {
        first_tick: 6566,
        start: [-235.6982421875, 104.41999998688698, 193.18481636995804],
        initial_y_speed: 8.399999737739563,
        initial_yaw: 180.0,
        terrain_origin: [-238, 189],
        heights: &STAIRS,
        drives: [
            [3.704075584401494, -2.7276040887636555],
            [3.7075554471749683, -2.7228721244529197],
            [3.7064544512344355, -2.7243706430891734],
            [3.7053436181219013, -2.725881265140515],
            [3.7041747051182483, -2.727469478098783],
            [3.70302368530929, -2.729031986994528],
            [3.7018046544517347, -2.7306853169636724],
            [3.703355218058846, -2.728582072959398],
            [3.7020988914014197, -2.730286394919972],
            [3.700875469233438, -2.7319445018565602],
            [3.6996729613389334, -2.7335727499263385],
            [3.6986277654017385, -2.7349867738251987],
            [3.697614411761947, -2.7363566401203343],
        ],
        clipped: &[0, 6, 12],
        ends: [
            [-235.698242, 104.753200, 193.048436],
            [-235.142275, 105.249187, 192.639780],
            [-234.698242, 105.024424, 192.230421],
            [-234.142926, 105.000000, 191.820880],
            [-233.698242, 105.420000, 191.410634],
        ],
        expected_wire_yaws: [-126.5625; 5],
    });
}
