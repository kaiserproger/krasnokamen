//! CIVILIZATION-FUNDED-PLANNER-IDLE: distinguish missing stock and no spare
//! worker from an idle planner with a fully payable, accessible workshop.
use super::*;
use crate::settlements;
use crate::tick::run_tick;

fn game_time(state: &TickState) -> u64 {
    state.tick_control.game_ticks(state.tick)
}

fn progress(state: &TickState, id: SettlementId, handle: &str) -> (u64, u64) {
    let record = state.settlements.get(id).unwrap();
    let project = project_for_structure(record, handle).unwrap();
    let snapshot = executor::status(state, id, handle).unwrap();
    let total: u64 = snapshot.stages.iter().map(|stage| stage.work_units).sum();
    let done = work_done(state, id, handle);
    eprintln!(
        "PROGRESS game={} revision={} {handle} {} L{} origin={:?} {:?} {done}/{total} consumed={:?}",
        game_time(state),
        record.revision,
        project.blueprint,
        project.level,
        project.origin,
        snapshot.state,
        snapshot.consumed
    );
    (done, total)
}

#[test]
fn autonomous_mason_advances_within_a_day_without_taking_the_priority_lumberjack() {
    let (mut state, id, visitor) = fixture();
    open_plan(&mut state);
    state
        .tickets
        .insert("day".into(), (ChunkPos { x: 0, z: 0 }, 1));
    state.refresh_active_chunks(0);
    let entity = state.entities.body(visitor).id;
    settlements::unbind(&mut state, entity).unwrap();
    let builder = state.entities.row(visitor).uuid;
    buildings::certify(
        &mut state,
        id,
        BuildingKind::Storage,
        ScriptWorldBounds::new([0, 200, 0], [2, 203, 2]).unwrap(),
    )
    .unwrap();
    let oak = item(&state, "minecraft:oak_log");
    let trunk = block(&state, "minecraft:oak_log", &[]);
    let leaves = block(&state, "minecraft:oak_leaves", &[]);
    state
        .world
        .set_block(10, 200, 8, state.registry.states.dirt);
    for y in 201..205 {
        state.world.set_block(10, y, 8, trunk);
    }
    state.world.set_block(10, 205, 8, leaves);
    state.world.fold_overlay();
    let camp = buildings::certify_zone(
        &mut state,
        id,
        BuildingKind::LumberCamp,
        ScriptWorldBounds::new([9, 200, 8], [10, 205, 8]).unwrap(),
        [9, 201, 8],
    )
    .unwrap();
    let worker = villager(&mut state, [8.5, 201.0, 8.5]);
    let entity = state.entities.body(worker).id;
    settlements::bind(&mut state, id, entity).unwrap();
    let logger = state.entities.row(worker).uuid;

    // Only the four standing logs are missing. Nothing is stocked after this.
    let bill = fund(&mut state, "mason", 1);
    let logs = chest_slots(&mut state)
        .iter_mut()
        .find(|s| s.item_id == oak)
        .unwrap();
    logs.count -= 4;
    let initial = logs.count;
    let stored = |state: &TickState| {
        state.block_entities[&CHEST]
            .slots
            .iter()
            .filter(|s| s.item_id == oak)
            .map(|s| s.count)
            .sum::<i32>()
    };
    let funded = |state: &TickState| {
        funded_variant(state, id, &bill, &executor::source_images(state, id)).is_some()
    };
    assert!(!funded(&state) && !has_funded_candidate(&state, id));
    assert_eq!(needed_gatherer(&state, id), Some(Profession::Lumberjack));
    eprintln!(
        "SHORT game={} oak={initial} worker={logger} camp={}",
        game_time(&state),
        camp.0
    );
    let still_logging = |state: &TickState| {
        let row = state.entities.row(worker);
        let v = row.villager.as_ref().unwrap();
        assert_eq!(row.uuid, logger);
        assert_eq!(v.data.profession, Profession::Lumberjack);
        assert_eq!(
            buildings::building_for_job(state, v).map(|b| b.id),
            Some(camp)
        );
        assert!(!bound_builder(&state.settlements, logger));
    };
    let mut carrying = false;
    while stored(&state) == initial {
        step(&mut state, id, &[]);
        assert!(state.settlements.get(id).unwrap().projects.is_empty());
        let v = state.entities.row(worker).villager.as_ref().unwrap();
        if !carrying
            && v.inventory
                .iter()
                .flatten()
                .any(|s| s.item_id == oak && s.count == 4)
        {
            still_logging(&state);
            assert_ne!(state.world.block_at(10, 204, 8), Some(trunk));
            assert!(!funded(&state));
            assert!(candidate_funded_by_delivery(&state, id, &v.inventory));
            eprintln!(
                "HAUL game={} worker={logger} oak=4 bank={initial}",
                game_time(&state)
            );
            carrying = true;
        }
    }
    assert!(carrying && funded(&state));
    assert_eq!(stored(&state), initial + 4);
    let banked = game_time(&state);
    // One whole planning period with a fully funded candidate but nobody
    // except the demanded lumberjack. This is not a planner stall.
    for _ in 0..PLAN_CADENCE {
        still_logging(&state);
        assert!(!builder_free(&state, id));
        step(&mut state, id, &[]);
        assert!(state.settlements.get(id).unwrap().projects.is_empty());
    }
    assert_eq!(needed_gatherer(&state, id), Some(Profession::Lumberjack));
    assert!(has_staffed_gatherer(&state, id, Profession::Lumberjack));
    assert!(funded(&state) && has_funded_candidate(&state, id));
    assert!(reaches_storage(
        &state,
        id,
        visitor,
        &mut navigation::RouteScratch::default(),
        &mut Vec::new()
    ));
    eprintln!(
        "BANK game={banked} oak={} protected={logger} no_spare_until={} visitor={builder} from={:?}",
        stored(&state),
        game_time(&state),
        state.entities.pos(visitor)
    );

    // Membership only: no order, assigned profession, artificial clock or
    // planner call. The settlement must select and staff the site itself.
    let join = ConsoleCommand::new(format!("settlement bind builders {builder}")).0;
    run_tick(&mut state, &[PlayerInput::ConsoleCommand(join)]);
    still_logging(&state);
    let ready = game_time(&state);
    assert_eq!(
        state
            .entities
            .row(visitor)
            .villager
            .as_ref()
            .unwrap()
            .settlement,
        Some(id)
    );
    assert!(builder_free(&state, id));
    let advance = |state: &mut TickState| {
        assert!(
            game_time(state) - ready < 24_000,
            "funded at {banked}, ready at {ready}, tick={} free={} reachable={} demand={:?} status={:?}",
            state.tick,
            builder_free(state, id),
            reaches_storage(
                state,
                id,
                visitor,
                &mut navigation::RouteScratch::default(),
                &mut Vec::new()
            ),
            needed_gatherer(state, id),
            project_status(state, id)
        );
        run_tick(state, &[]);
        still_logging(state);
        assert!(state.settlements.get(id).unwrap().orders.is_empty());
    };
    while state.settlements.get(id).unwrap().projects.is_empty() {
        advance(&mut state);
    }
    let project = &state.settlements.get(id).unwrap().projects[0];
    assert_eq!(project.blueprint, "mason");
    assert_eq!(project.level, 1);
    assert!(!project.ordered && project.order_seq.is_none());
    assert_eq!(project.builder, Some((builder, None)));
    let handle = project.structure.clone();
    assert!(executor::missing(&state, id, &handle).unwrap().is_empty());
    let (before, total) = progress(&state, id, &handle);
    assert_eq!(before, 0);
    let start = state.entities.pos(visitor);
    first_payment(&mut state, id, &handle, builder, advance);
    let (done, after_total) = progress(&state, id, &handle);
    assert_eq!(total, after_total);
    assert!(done > 0 && done <= total);
    assert_ne!(state.entities.pos(visitor), start);
    let elapsed = game_time(&state) - ready;
    assert!((1..=24_000).contains(&elapsed));
    eprintln!(
        "ADVANCED ready={ready} elapsed={elapsed} {handle} builder={builder} from={start:?} to={:?} protected={logger}",
        state.entities.pos(visitor)
    );
}
