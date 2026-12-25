//! Export matched native worlds for the F4/F6 client scenarios. Work before
//! the measured window uses the test driver and canonical material executor.
use super::{capture, config, fixture_store, output, recover_tick_state, registry};
use crate::boundary::BlockPos;
use crate::core::{JournalWriter, journal_entries_for_tick};
use crate::entities::EntitySlot;
use crate::plugin_structures::settlement_builds as executor;
use crate::settlements::{SettlementId, allocator, construction::tests as build};
use crate::tick::TickState;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use uuid::Uuid;

const START: [f64; 3] = [12.5, 201.0, 0.5];
const ROOF: BlockPos = BlockPos {
    x: 12,
    y: 207,
    z: 1,
};
const CHEST: BlockPos = BlockPos { x: 1, y: 201, z: 1 };

fn route(state: &TickState, slot: EntitySlot, goal: BlockPos, exact: bool) -> bool {
    let body = state.entities.body(slot);
    let mut budget = crate::tick_budget::Budget::default();
    let mut ctx = crate::tick::navigation::RouteCtx {
        world: &state.world,
        registry: &state.registry,
        dimension: state.dimension,
        consumer: crate::tick_budget::Consumer::Allocator,
        budget: &mut budget,
    };
    ctx.admit()
        && allocator::find_path_ctx(
            &mut ctx,
            &mut crate::tick::navigation::RouteScratch::default(),
            state.entities.pos(slot),
            goal,
            body.half_width,
            body.height,
            &mut Vec::new(),
            exact,
            64,
            64,
            4096,
        )
}

fn shun(state: &mut TickState, town: SettlementId, builder: EntitySlot) -> Value {
    build::start(state, town, "house", 1, None);
    let project = state.settlements.get(town).unwrap().projects[0].clone();
    build::bind_project(state, town, &project.structure, builder);
    // Freeze work, not the allocator. No one moves or borrows/returns a load,
    // so a route to the shared chest and the resulting binding are separable.
    state
        .gamerules
        .insert("mob_griefing".into(), "false".into());
    let mut residents = Vec::new();
    for (i, (slot, pos)) in [
        (builder, [1.5, 201.0, 2.5]),
        (
            allocator::tests::villager(state, [2.5, 201.0, 1.5]),
            [2.5, 201.0, 1.5],
        ),
        (
            allocator::tests::villager(state, [0.5, 201.0, 1.5]),
            [0.5, 201.0, 1.5],
        ),
    ]
    .into_iter()
    .enumerate()
    {
        state
            .entities
            .set_uuid(slot, Uuid::from_u128((i + 1) as u128));
        let uuid = state.entities.row(slot).uuid;
        if i == 1 {
            crate::settlements::bind(state, town, state.entities.body(slot).id).unwrap();
        }
        state.entities.row_mut(slot).controls.no_ai = true;
        assert!(
            route(state, slot, CHEST, false),
            "{uuid} cannot reach fixture storage"
        );
        residents.push(json!({"uuid": uuid, "pos": pos,
            "label": crate::settlements::presentation::villager_name(uuid)}));
    }
    // Binding compares UI names against received UUIDs; keep collisions from
    // ever making an ambiguous witness, including for a random entity salt.
    for (i, row) in residents.iter().enumerate() {
        assert!(
            residents[..i]
                .iter()
                .all(|other| row["label"] != other["label"])
        );
    }
    json!({"blueprint": project.blueprint, "origin": project.origin, "residents": residents,
           "storage": [CHEST.x, CHEST.y, CHEST.z]})
}

fn stage_roof(state: &mut TickState, town: SettlementId, builder: EntitySlot) -> Value {
    build::start(state, town, "spanish_church", 1, None);
    build::fund(state, "spanish_church", 1);
    let project = state.settlements.get(town).unwrap().projects[0].clone();
    let remaining = |state: &TickState| {
        let status = executor::status(state, town, &project.structure).unwrap();
        assert!(status.pause_reason.is_none());
        (
            status.stages[status.current_stage_index as usize].work_units
                - status.completed_work_units,
            status.consumed,
        )
    };
    for _ in 0..4096 {
        if remaining(state).0 == 4 {
            break;
        }
        build::attempt(state, town, builder);
    }
    let (left, paid) = remaining(state);
    assert_eq!(left, 4, "fixture must stop before the last roof placements");
    assert!(!paid.is_empty(), "the preceding cells were actually paid");
    let next = executor::next_cell(state, town, &project.structure)
        .unwrap()
        .unwrap();
    assert!(next[1] >= project.origin[1] + 10);
    let planned = executor::next_plan_state(state, town, &project.structure)
        .unwrap()
        .unwrap();
    let block = state
        .registry
        .blocks
        .by_id(mc_world::BlockStateId(planned))
        .unwrap()
        .block
        .id
        .to_string();
    assert_eq!(
        state.world.block_at(next[0], next[1], next[2]),
        Some(state.registry.states.air)
    );
    let (item, quantity) = executor::next_material(state, town, &project.structure)
        .unwrap()
        .unwrap();
    let uuid = state.entities.row(builder).uuid;
    let carry = state
        .entities
        .row(builder)
        .villager
        .as_ref()
        .unwrap()
        .carry_slots();
    let carried = carry
        .iter()
        .filter(|stack| stack.item_id == item && stack.count > 0)
        .map(|stack| stack.count as u32)
        .sum::<u32>();
    if carried < quantity {
        let pickup = executor::pickup_point(
            state,
            town,
            uuid,
            &project.structure,
            item,
            state.entities.pos(builder),
            &carry,
        )
        .unwrap();
        assert_eq!(pickup.at, [CHEST.x, CHEST.y, CHEST.z]);
        state.entities.set_pos(builder, [1.5, 201.0, 2.5]);
        crate::villager::building::tick(state, town);
        assert_eq!(
            remaining(state).0,
            4,
            "fetch must not place the watched cell"
        );
    }
    json!({"blueprint": project.blueprint, "origin": project.origin,
           "uuid": uuid, "label": crate::settlements::presentation::villager_name(uuid),
           "remaining": left, "initial_paid": paid, "next": next, "block": block})
}

fn perimeter(state: &mut TickState, town: SettlementId, builder: EntitySlot) -> Value {
    let mut meta = stage_roof(state, town, builder);
    for x in 2..16 {
        for z in 1..=2 {
            for y in 201..=206 {
                state.world.set_block(x, y, z, state.registry.states.stone);
            }
        }
    }
    state.world.fold_overlay();
    state.entities.set_pos(builder, START);
    state.entities.set_vel(builder, [0.0; 3]);
    let project = &state.settlements.get(town).unwrap().projects[0];
    let next = executor::next_cell(state, town, &project.structure)
        .unwrap()
        .unwrap();
    assert_eq!(
        crate::villager::building::wait_reason(state, builder, project, next),
        "worksite_unreached"
    );
    let footing = |x, z| {
        crate::settlements::forestry::footing_of(state, town, &project.structure, [x, 200, z])
    };
    assert_eq!(footing(ROOF.x, ROOF.z), Some(ROOF));
    assert!(
        !route(state, builder, ROOF, true),
        "neighbour roof became walkable"
    );
    let west = (2..=11)
        .filter_map(|z| footing(1, z))
        .find(|goal| {
            let dx = f64::from(goal.x - next[0]);
            let dy = f64::from(goal.y - next[1]);
            let dz = f64::from(goal.z - next[2]);
            dx * dx + dy * dy + dz * dz < 11.5 * 11.5 && route(state, builder, *goal, true)
        })
        .expect("no walkable west perimeter stand for the pending roof cell");
    meta["start"] = json!(START);
    meta["roof"] = json!([ROOF.x, ROOF.y, ROOF.z]);
    meta["walkable_alternative"] = json!([west.x, west.y, west.z]);
    meta
}

fn export(root: &Path, name: &str, prepare: fn(&mut TickState, SettlementId, EntitySlot) -> Value) {
    let destination = root.join(name);
    std::fs::create_dir(&destination).unwrap();
    let world = destination.join("world");
    let config = config(&world);
    let store = fixture_store(&config).unwrap();
    let (mut state, mut manifest, _) =
        recover_tick_state(&config, &registry(), &store, false, None, None).unwrap();
    build::open_plan(&mut state);
    let (mut state, town, builder) = build::fixture_in(state);
    // Use three distinct generated in-game names without depending on salt.
    let entity = state.entities.body(builder).id;
    state.entities.set_uuid(builder, Uuid::from_u128(1));
    crate::settlements::refresh_counts(&mut state, [entity]);
    state.world.set_world_spawn([10, 201, 0], [0.0, 0.0]);
    state
        .gamerules
        .insert("advance_time".into(), "false".into());
    state.gamerules.insert("spawn_mobs".into(), "false".into());
    state
        .gamerules
        .insert("spawn_wandering_traders".into(), "false".into());
    let mut meta = prepare(&mut state, town, builder);
    meta["town"] = json!(state.settlements.get(town).unwrap().name);
    meta["seed"] = json!(config.seed);
    // Export a stopped native checkpoint through the same writer as Core.
    let tick = state.tick + 1;
    state.tick_control.begin_tick(tick);
    state.world.refresh_active_clock(tick);
    let initial = output(&mut state, tick);
    let entries = journal_entries_for_tick(&mut state, &initial).unwrap();
    let mut writer = JournalWriter::open_test(&world, 1).unwrap();
    writer.append(1, state.tick, &entries).unwrap();
    capture(&mut state, &mut writer, &mut manifest, &world);
    std::fs::write(
        destination.join("fixture.json"),
        serde_json::to_vec_pretty(&meta).unwrap(),
    )
    .unwrap();
}

#[test]
#[ignore = "exports the input checkpoints for civilization-seed-qa; requires SPAIN_CONSTRUCTION_FIXTURE_OUT"]
fn export_spain_construction_control_worlds() {
    let root = PathBuf::from(std::env::var_os("SPAIN_CONSTRUCTION_FIXTURE_OUT").unwrap());
    std::fs::create_dir_all(&root).unwrap();
    export(&root, "shun", shun);
    export(&root, "perimeter", perimeter);
}
