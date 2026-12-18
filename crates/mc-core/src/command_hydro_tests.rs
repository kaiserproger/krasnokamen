use super::*;
use crate::boundary::{PlayerChange, PlayerInput};
use crate::command_console::{CONNECTION, ConsoleCommand};
use crate::tick::run_tick;
use mc_domain::ConnectionId;
use serde_json::Value;

fn command(state: &mut TickState, level: Option<u8>, text: &str) -> String {
    let connection = ConnectionId(1);
    let (source, input) = match level {
        Some(permission_level) => (
            connection,
            PlayerInput::Command {
                connection,
                command: text.into(),
                permission_level,
            },
        ),
        None => (
            CONNECTION,
            PlayerInput::ConsoleCommand(ConsoleCommand::new(text.into()).0),
        ),
    };
    let game_time = state.tick_control.game_ticks(state.tick);
    let (output, deliveries, _) = run_tick(state, &[input]);
    assert_eq!(state.tick_control.game_ticks(state.tick), game_time);
    assert!(output.changes.blocks.is_empty(), "{text} wrote blocks");
    assert!(
        output.changes.chunks_loaded.is_empty(),
        "{text} admitted chunks"
    );
    let mut replies = deliveries
        .into_iter()
        .filter(|(id, _)| *id == source)
        .flat_map(|(_, changes)| changes)
        .filter_map(|change| match change {
            PlayerChange::Chat { message } => Some(message),
            _ => None,
        });
    let reply = replies.next().expect("source receives feedback");
    assert_eq!(replies.next(), None, "unexpected second command reply");
    println!("{source:?} /{text} -> {reply}");
    reply
}

fn read(state: &mut TickState, text: &str) -> Value {
    serde_json::from_str(&command(state, None, text)).unwrap()
}

#[test]
fn hydro_frozen_player_and_console_see_fraction_changes_without_waking_or_paying() {
    let (mut state, _, _) = crate::hostile_tests::setup(0.0);
    state.tick_control.set_frozen(true);
    let pos = BlockPos {
        x: -3,
        y: 201,
        z: -2,
    };
    let stone = state.registry.states.stone;
    for (x, z) in [(-4, -2), (-2, -2), (-3, -3), (-3, -1)] {
        state.world.set_block(x, pos.y, z, stone);
    }
    let mut writes = Vec::new();
    hydro::write(&mut state, pos, Fluid::Water, 6_001, &mut writes);
    state.world.fold_overlay();
    fluids::schedule(&mut state, &writes);
    let queue = state.fluid_ticks.image();
    assert!(!queue.due.is_empty());
    let reply = command(&mut state, Some(2), "hydro -3 201 -2");
    let first: Value = serde_json::from_str(&reply).expect("operator receives JSON");
    assert_eq!(first["water_q"], 6_001);
    assert_eq!(first["level"], 7);
    assert_eq!(first["flow_queued"], queue.due.len());
    assert_eq!(first["carrier"], "free");
    assert_eq!(first["active"], true);
    assert_eq!(first["resident"], true);
    assert_eq!(state.fluid_ticks.image(), queue);

    writes.clear();
    hydro::write(&mut state, pos, Fluid::Water, 11_999, &mut writes);
    assert!(writes.is_empty(), "no projection change");
    let queue = state.fluid_ticks.image();
    let atmosphere = state.world.hydro.atmosphere;
    let second = read(&mut state, "hydro -3 201 -2");
    assert_eq!(second["state"], first["state"]);
    assert_eq!(second["water_q"], 11_999);
    assert_eq!(hydro::free(&state, pos, Fluid::Water), Some(11_999));
    assert_eq!(state.world.hydro.atmosphere, atmosphere);
    assert_eq!(state.fluid_ticks.image(), queue);
    assert_eq!(
        command(&mut state, Some(0), "hydro -3 201 -2"),
        CommandError::Unknown.message()
    );
    assert_eq!(
        command(&mut state, Some(1), "hydro"),
        CommandError::Unknown.message()
    );
    hydro::write(&mut state, pos, Fluid::Water, 47, &mut writes);
    state.world.fold_overlay();
    let film = read(&mut state, "hydro -3 201 -2");
    assert_eq!(film["block"], "minecraft:air");
    assert_eq!(film["carrier"], "free");
    assert_eq!(film["water_q"], 47);
}

#[test]
fn hydro_cold_columns_keep_paid_debt_and_runoff_without_loading_or_settling() {
    let registry = std::sync::Arc::new(crate::registry::CoreRegistry::load(None).unwrap());
    let world = crate::horde_bench::flat_world(&registry);
    let mut state = TickState::new(registry, world, 0, 512);
    state.tick_control.set_frozen(true);
    let h = &mut state.world.hydro;
    h.catchments.put(
        [-257, -3],
        Some(hydro::Catchment {
            first: 0,
            anchor: 17,
        }),
    );
    let column = hydro::Column {
        anchor: 19,
        runoff_q: 38_507,
        y: 89,
    };
    h.columns.put([-4097, -34], Some(column));
    let held = BlockPos {
        x: -4097,
        y: 91,
        z: -34,
    };
    h.held.put(held, Some(7_003));
    h.evaporate(1_111);
    h.atmosphere.step = 31;
    h.evaporate(2_222);
    h.atmosphere.cloud_q = 92_000;
    h.atmosphere.rain_prefix = 20;
    h.atmosphere.cursor = 240;
    h.atmosphere.owed_q = 1_006;
    h.atmosphere.rate = 35;
    h.atmosphere.fraction = 4_107;
    let atmosphere = h.atmosphere;
    let resident = state.world.resident_count();
    let global = read(&mut state, "hydro");
    assert_eq!(global["registered"], 256);
    assert_eq!(global["vapour_q"], 3_333);
    assert_eq!(global["cloud_q"], 92_000);
    assert_eq!(global["clock"], 31);
    assert_eq!(global["rate"], 35);
    assert_eq!(global["fraction"], 4_107);
    assert!(global.get("x").is_none());
    let cold = read(&mut state, "hydro -4097 91 -34");
    assert_eq!(cold["active"], false);
    assert_eq!(cold["resident"], false);
    for key in ["water_q", "lava_q", "soil_q", "state", "block", "carrier"] {
        assert_eq!(cold.get(key), Some(&Value::Null), "{key}");
    }
    assert_eq!(cold["ordinal"], 239);
    assert_eq!(cold["anchor"], 19);
    assert_eq!(cold["column_owed_q"], 2);
    assert_eq!(cold["owed_q"], 1_006);
    assert_eq!(cold["runoff_q"], 38_507);
    assert_eq!(cold["runoff_y"], 89);
    assert_eq!(cold["held_q"], 7_003);
    let below = read(&mut state, "hydro -4097 90 -34");
    assert_eq!(below["held_q"], 0);
    assert_eq!(below["runoff_q"], 38_507);
    assert_eq!(below["column_owed_q"], 2);
    let edge = read(&mut state, "hydro -4112 89 -33");
    assert_eq!(edge["ordinal"], 240);
    assert_eq!(edge["anchor"], 17);
    assert_eq!(edge["column_owed_q"], 3);
    assert_eq!(edge["runoff_q"], 0);
    assert_eq!(state.world.resident_count(), resident);
    assert!(!state.world.has_chunk(-257, -3));
    assert_eq!(state.world.hydro.atmosphere, atmosphere);
    assert_eq!(state.world.hydro.held.get(held), Some(7_003));
    assert_eq!(state.world.hydro.columns.get([-4097, -34]), Some(column));
    assert_eq!(state.world.hydro.columns.get([-4112, -33]), None);
    assert_eq!(state.world.hydro.vapour.get(1_200), Some(1_111));
    assert_eq!(state.world.hydro.vapour.get(1_231), Some(2_222));
}

#[test]
fn hydro_reports_short_kelp_as_a_plant_not_a_bucket_or_free_water() {
    let (mut state, _, _) = crate::hostile_tests::setup(0.0);
    state.tick_control.set_frozen(true);
    let pos = BlockPos { x: 3, y: 201, z: 2 };
    hydro::write(&mut state, pos, Fluid::Water, 41_999, &mut Vec::new());
    for name in ["minecraft:kelp", "minecraft:kelp_plant"] {
        let id = crate::portals::state_id(&state, name, &[]);
        state.world.set_block(pos.x, pos.y, pos.z, id);
        state.world.fold_overlay();
        let report = read(&mut state, "hydro 3 201 2");
        assert_eq!(report["block"], name);
        assert_eq!(report["carrier"], "plant");
        assert_eq!(report["water_q"], 41_999);
        assert_eq!(report["lava_q"], 0);
    }
}

#[test]
fn hydro_reads_local_carriers_and_roots_once_and_preserves_errors() {
    let (mut state, _, _) = crate::hostile_tests::setup(0.0);
    state.tick_control.set_frozen(true);
    let level = &[("level", "2")][..];
    for (name, properties, carrier, water, lava) in [
        ("minecraft:water_cauldron", level, "cauldron", 32_000, 0),
        ("minecraft:lava_cauldron", &[], "cauldron", 0, 48_000),
        ("minecraft:ice", &[], "ice", 48_000, 0),
        ("minecraft:seagrass", &[], "plant", 48_000, 0),
        ("minecraft:wet_sponge", &[], "sponge", 48_000, 0),
        ("minecraft:bubble_column", &[], "bubble_column", 48_000, 0),
        (
            "minecraft:oak_slab",
            &[("waterlogged", "true")],
            "waterlogged",
            48_000,
            0,
        ),
        ("minecraft:lava", level, "free", 0, 36_000),
    ] {
        let block = crate::portals::state_id(&state, name, properties);
        state.world.set_block(3, 201, 2, block);
        state.world.fold_overlay();
        let report = read(&mut state, "hydro 3 201 2");
        assert_eq!(report["block"], name);
        assert_eq!(report["carrier"], carrier);
        assert_eq!(report["water_q"], water);
        assert_eq!(report["lava_q"], lava);
    }
    let soil = BlockPos { x: 3, y: 200, z: 2 };
    state.world.set_block(3, 200, 2, state.registry.states.dirt);
    state.world.fold_overlay();
    state.world.hydro.soil.put(soil, Some(456));
    let report = read(&mut state, "hydro 3 200 2");
    assert_eq!(report["soil_q"], 456);
    assert_eq!(report["water_q"], 0);
    assert_eq!(state.world.hydro.soil.get(soil), Some(456));
    assert_eq!(
        command(&mut state, None, "hydro 3 1024 2"),
        "Position is outside the world"
    );
    assert_eq!(
        command(&mut state, None, "hydro 3 2"),
        CommandError::Unknown.message()
    );
    let bad = mc_world::ChunkPos { x: -257, z: -3 };
    state.world.reject_resident(bad, "unreadable column".into());
    assert!(command(&mut state, None, "hydro -4097 91 -34").contains("unreadable column"));
}
