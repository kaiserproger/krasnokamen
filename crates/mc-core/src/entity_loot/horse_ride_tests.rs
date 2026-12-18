use super::*;
use crate::boundary::ChunkPos;
use crate::dimensions::Dimension;
use crate::natural_spawn_tests::horse_traits;
use uuid::Uuid;

// Java 26.3 LivingEntity.travelRidden on stone with the paired bases of the
// three adults in creature:42:-30:13:0. Local rider, yaw 0, forward input
// 0.98 for 24 ticks, then a standing onPlayerJump(90) through touchdown.
// The client integrates motion; the server must accept it without a second
// physics step, for the right horse and rider, even on first pairing after load.
#[derive(serde::Deserialize)]
struct Ride {
    health: f32,
    speed: f64,
    jump: f64,
    forward: [f64; 24],
    flight: Vec<f64>,
}

const CONNECTION: ConnectionId = ConnectionId(1);
const RIDER: Uuid = Uuid::from_u128(77);

fn dismount(state: &mut TickState, actor: EntityId) {
    for sneaking in [true, false] {
        run_tick(
            state,
            &[PlayerInput::Sneak {
                connection: CONNECTION,
                sneaking,
            }],
        );
    }
    assert!(crate::mounts::vehicle(state, actor).is_none());
}

fn tame_and_saddle(state: &mut TickState, actor: EntityId, horse: EntityId) {
    let h = slot(state, horse);
    assert!(!state.entities.row(h).entity_life.tamed);
    hold(state, actor, "golden_apple", 10);
    for _ in 0..10 {
        run_tick(state, &[use_entity(horse)]);
    }
    assert!(state.players[&actor].inventory.slots[0].is_empty());
    run_tick(state, &[use_entity(horse)]);
    for _ in 0..300 {
        if state.entities.row(h).entity_life.tamed {
            break;
        }
        run_tick(state, &[]);
    }
    assert_eq!(state.entities.row(h).entity_life.taming.owner, Some(RIDER));
    dismount(state, actor);
    hold(state, actor, "saddle", 1);
    run_tick(state, &[use_entity(horse)]);
    assert!(state.players[&actor].inventory.slots[0].is_empty());
}

fn ride(state: &mut TickState, horse: EntityId, trace: &Ride, wild: bool) {
    let actor = state.connections.entity_of(CONNECTION).unwrap();
    let h = slot(state, horse);
    let player = slot(state, actor);
    let line_up = |state: &mut TickState| {
        for (slot, x) in [(h, 8.5), (player, 7.0)] {
            state.entities.set_pos(slot, [x, 200.0, 2.5]);
            state.entities.set_vel(slot, [0.0; 3]);
            state.entities.set_ground(slot, true);
        }
    };
    line_up(state);
    if wild {
        tame_and_saddle(state, actor, horse);
        line_up(state);
    }
    let (mount, _, _) = run_tick(state, &[use_entity(horse)]);
    let view = mount.snapshot.entities.get(horse).unwrap();
    assert_eq!(view.appearance.passengers, [actor]);
    assert!(view.appearance.saddle.is_some());
    let attributes = view.appearance.synced_attributes.as_ref().unwrap();
    let base = |name| {
        let attr = attributes.iter().find(|attr| attr.kind == name).unwrap();
        assert!(attr.modifiers.is_empty());
        attr.base
    };
    assert_eq!(view.appearance.health, trace.health);
    assert_eq!(base("max_health"), f64::from(trace.health));
    assert!((base("movement_speed") - trace.speed).abs() < 1e-12);
    assert!((base("jump_strength") - trace.jump).abs() < 1e-12);
    let [x, y, z] = view.position;
    let advance = |state: &mut TickState, dz: f64, dy: f64, on_ground| {
        let position = [x, y + dy, z + dz];
        let (output, drains, _) = run_tick(
            state,
            &[PlayerInput::MoveVehicle {
                connection: CONNECTION,
                position,
                yaw: 0.0,
                pitch: 0.0,
                on_ground,
            }],
        );
        assert!(
            !drains
                .iter()
                .flat_map(|(_, changes)| changes)
                .any(|change| matches!(change, PlayerChange::VehicleCorrected { .. }))
        );
        let at = output.snapshot.entities.get(horse).unwrap();
        assert_eq!(at.position, position);
        assert_eq!(at.appearance.passengers, [actor]);
        assert_eq!(state.entities.pos(player)[2], at.position[2]);
        (at.position, at.on_ground)
    };
    let mut last_z = z;
    let mut speed = 0.0;
    for (i, &dz) in trace.forward.iter().enumerate() {
        let (pos, ground) = advance(state, dz, 0.0, i != 0);
        assert_eq!(ground, i != 0);
        speed = 20.0 * (pos[2] - last_z);
        last_z = pos[2];
    }
    run_tick(
        state,
        &[PlayerInput::RidingJump {
            connection: CONNECTION,
            power: 90,
        }],
    );
    let mut apex = 0.0_f64;
    let finish = trace.forward[23];
    for &dy in &trace.flight {
        let (pos, ground) = advance(state, finish, dy, dy == 0.0);
        apex = apex.max(pos[1] - y);
        assert_eq!(ground, dy == 0.0, "Java flight height {dy}");
    }
    eprintln!(
        "{} restart={} hp={} speed={} jump={} blocks/s={speed:.6} apex={apex:.6} landed={}",
        view.uuid,
        !wild,
        trace.health,
        trace.speed,
        trace.jump,
        state.entities.ground(h)
    );
    // A reported landing half a block above the runway is not support.
    assert!(!advance(state, finish, 1.0, false).1);
    assert!(!advance(state, finish, 0.5, true).1);
    assert!(advance(state, finish, 0.0, true).1);
    dismount(state, actor);
}

#[test]
fn natural_horses_accept_individual_java_runs_and_jumps_across_restart() {
    let directory = tempfile::tempdir().unwrap();
    let mut config = CoreConfig::new(directory.path().to_owned(), 42);
    config.vanilla_data_dir =
        Some(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/vanilla"));
    config.view_distance = 0;
    config.simulation_distance = 0;
    let mut state = native_mounts_state(&config);
    let pasture = ChunkPos { x: -30, z: 13 };
    state.tickets.insert("herd".into(), (pasture, 0));
    state
        .tickets
        .insert("course".into(), (ChunkPos { x: 0, z: 0 }, 0));
    state.world.ensure_blocking(&state.desired_chunks());
    let (spawn, _, _) = run_tick(&mut state, &[]);
    let traces: [Ride; 3] = serde_json::from_str(include_str!("horse_ride_26_3.json")).unwrap();
    let herd = [0, 1, 2].map(|member| {
        let uuid = crate::villager::generated_uuid(&format!("creature:42:-30:13:0:{member}"));
        let horse = state
            .entities
            .body(state.entities.slot_of_uuid(uuid).unwrap())
            .id;
        assert!(spawn.changes.entities_spawned.contains(&horse));
        let traits = horse_traits(&state, horse);
        eprintln!("creature:42:-30:13:0:{member} {uuid} {traits:?}");
        assert!(!traits.baby);
        (uuid, traits)
    });
    for x in 0..16 {
        for z in 0..16 {
            state
                .world
                .set_block(x, 199, z, state.registry.states.stone);
        }
    }
    state.world.fold_overlay();
    for wild in [true, false] {
        run_tick(
            &mut state,
            &[PlayerInput::Join {
                connection: CONNECTION,
                uuid: RIDER,
                name: "rider".into(),
                permission_level: 0,
            }],
        );
        state.world.ensure_blocking(&state.desired_chunks());
        for ((uuid, traits), trace) in herd.iter().zip(&traces) {
            let horse = state
                .entities
                .body(state.entities.slot_of_uuid(*uuid).unwrap())
                .id;
            assert_eq!(&horse_traits(&state, horse), traits);
            ride(&mut state, horse, trace, wild);
        }
        if wild {
            save_mounts_checkpoint(&config, &mut state);
            drop(state);
            state = recover_dimension_state(&config, Dimension::Overworld).unwrap();
        }
    }
}
