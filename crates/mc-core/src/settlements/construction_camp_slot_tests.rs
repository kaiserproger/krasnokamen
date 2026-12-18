//! Seed 24: one buildable job at a time, not a one-entry project table.
use super::*;
use crate::boundary::{ChunkPos, PlayerInput};
use crate::command_console::ConsoleCommand;
use crate::tick::navigation;
use carry_release_tests::{accounted, item};

#[path = "construction_funded_day_tests.rs"]
mod funded_day;

fn step(state: &mut TickState, id: SettlementId, inputs: &[PlayerInput]) {
    assert!(
        state.tick < 6_000,
        "one work shift elapsed: {:?}; residents={:?}",
        project_status(state, id),
        residents(state, id)
            .map(|slot| {
                let v = state.entities.row(slot).villager.as_ref().unwrap();
                (
                    state.entities.row(slot).uuid,
                    state.entities.pos(slot),
                    v.navigation_target,
                    v.carry_slots(),
                )
            })
            .collect::<Vec<_>>()
    );
    crate::tick::run_tick(state, inputs);
    let record = state.settlements.get(id).unwrap();
    assert!(
        record.projects.len() <= 1,
        "parallel start at {}: {:?}",
        state.tick,
        record.projects
    );
}

/// Observe the actual write, its receipt and the physical inventory it cost.
fn first_payment(
    state: &mut TickState,
    id: SettlementId,
    handle: &str,
    worker: uuid::Uuid,
    mut advance: impl FnMut(&mut TickState),
) {
    loop {
        let record = state.settlements.get(id).unwrap();
        assert_eq!(
            project_of_builder(record, worker).unwrap().structure,
            handle
        );
        let Some((material, count)) = executor::next_material(state, id, handle).unwrap() else {
            advance(state);
            continue;
        };
        let [x, y, z] = executor::next_cell(state, id, handle).unwrap().unwrap();
        let planned = executor::next_plan_state(state, id, handle)
            .unwrap()
            .unwrap();
        let before = state.world.block_at(x, y, z).unwrap();
        let stock = accounted(state, id, handle);
        while executor::next_cell(state, id, handle).unwrap() == Some([x, y, z]) {
            advance(state);
            assert_eq!(
                project_of_builder(state.settlements.get(id).unwrap(), worker)
                    .unwrap()
                    .structure,
                handle
            );
        }
        assert_ne!(before, planned);
        assert_eq!(state.world.block_at(x, y, z), Some(planned));
        let paid = executor::status(state, id, handle).unwrap().consumed;
        assert_eq!(paid.len(), 1);
        assert_eq!(item(state, &paid[0].resource), material);
        assert_eq!(paid[0].quantity, u64::from(count));
        assert!(count > 0);
        assert_eq!(accounted(state, id, handle), stock);
        eprintln!(
            "PAID tick={} {handle} {worker} at={:?} {before}->{planned} {paid:?}",
            state.tick,
            [x, y, z]
        );
        break;
    }
}

#[test]
fn replacement_finishes_the_paid_pit_camp_before_starting_the_funded_house() {
    let (mut state, id, first) = fixture();
    open_plan(&mut state);
    for x in -1..=1 {
        for z in -1..=1 {
            state
                .tickets
                .insert(format!("camp-{x}-{z}"), (ChunkPos { x, z }, 0));
        }
    }
    state.refresh_active_chunks(0);
    buildings::certify(
        &mut state,
        id,
        BuildingKind::Storage,
        ScriptWorldBounds::new([0, 200, 0], [2, 203, 2]).unwrap(),
    )
    .unwrap();
    growth_tests::stock_buildings(&mut state, &[("lumber_camp", 1), ("house", 1)]);
    for x in 5..=7 {
        for z in 4..=6 {
            for y in 201..=203 {
                state.world.set_block(x, y, z, state.registry.states.dirt);
            }
        }
    }
    let log = block(&state, "minecraft:birch_log", &[]);
    state.world.set_block(6, 204, 8, log);
    state.world.fold_overlay();
    state.entities.set_pos(first, [6.5, 204.0, 5.5]);
    let old = state.entities.row(first).uuid;
    let visitor = villager(&mut state, [2.5, 201.0, 1.5]);
    let new = state.entities.row(visitor).uuid;
    let camp = begin_at(&mut state, id, [3, 200, 3], "lumber_camp");
    let bill = executor::status(&state, id, &camp).unwrap().remaining;
    let next = executor::next_cell(&state, id, &camp).unwrap().unwrap();
    assert_eq!(next, [6, 204, 8]);
    let base = crate::settlements::forestry::footing_of(&state, id, &camp, next).unwrap();
    assert_eq!(base, BlockPos { x: 6, y: 201, z: 8 });
    let footing = navigation::centre(base);
    assert!(navigation::distance(state.entities.pos(first), footing) > 4.0_f64.powi(2));
    // Construction precedes brain movement; measure the feet entering the cut tick.
    loop {
        let feet = state.entities.pos(first);
        step(&mut state, id, &[]);
        if state.world.block_at(6, 204, 8) != Some(log) {
            assert_eq!(
                state.world.block_at(6, 204, 8),
                Some(state.registry.states.air)
            );
            assert!(
                navigation::distance(feet, footing) <= 4.0_f64.powi(2),
                "cut from {feet:?}"
            );
            eprintln!(
                "PIT tick={} {camp} {old} feet={feet:?} footing={footing:?}",
                state.tick
            );
            break;
        }
    }
    first_payment(&mut state, id, &camp, old, |s| step(s, id, &[]));
    let partial = executor::status(&state, id, &camp).unwrap();
    assert!(!partial.remaining.is_empty());
    let stock = accounted(&state, id, &camp);
    let record = state.settlements.get(id).unwrap();
    assert_eq!(
        priority_house(&state, record, &executor::source_images(&state, id))
            .unwrap()
            .id,
        "house"
    );
    assert!(!builder_free(&state, id));
    let bounds = certificate_bounds(&state, &record.projects[0]).unwrap().1;

    // Change membership, not the project or either resident's job. The ordinary
    // planner has to recover the old load and hire the newcomer itself.
    let commands = [
        format!("settlement bind builders {new}"),
        format!("settlement unbind {old}"),
    ]
    .map(|text| PlayerInput::ConsoleCommand(ConsoleCommand::new(text).0));
    step(&mut state, id, &commands);
    assert_eq!(
        state
            .entities
            .row(first)
            .villager
            .as_ref()
            .unwrap()
            .settlement,
        None
    );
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
    while !access::bound_builder(&state.settlements, new) {
        assert_eq!(handle_of(&state, id, 0), camp);
        step(&mut state, id, &[]);
    }
    assert_eq!(
        executor::status(&state, id, &camp).unwrap().consumed,
        partial.consumed
    );
    assert_eq!(accounted(&state, id, &camp), stock);
    assert!(!access::bound_builder(&state.settlements, old));
    eprintln!(
        "HANDOVER tick={} {camp} {old}->{new} paid={:?} remaining={:?}",
        state.tick, partial.consumed, partial.remaining
    );
    while let Some(project) = state.settlements.get(id).unwrap().projects.first() {
        assert_eq!(project.structure, camp);
        assert_eq!(project.builder.map(|b| b.0), Some(new));
        step(&mut state, id, &[]);
    }
    let done = executor::status(&state, id, &camp).unwrap();
    assert_eq!(done.state, ScriptStructureState::Committed);
    assert!(done.remaining.is_empty());
    assert_eq!(done.consumed, bill);
    assert_eq!(accounted(&state, id, &camp), stock);
    let record = state.settlements.get(id).unwrap();
    let certificate = record
        .buildings
        .values()
        .find(|b| b.kind == BuildingKind::LumberCamp && !b.natural_zone && b.bounds == bounds)
        .unwrap();
    assert_eq!(certificate.level, 1);
    assert!(buildings::inspect(&state, BuildingKind::LumberCamp, 1, bounds).is_ok());
    assert!(!access::bound_builder(&state.settlements, new));
    assert!(builder_free(&state, id));
    eprintln!(
        "CERTIFIED tick={} {camp} certificate={:?} bounds={bounds:?} paid={:?}",
        state.tick, certificate.id, done.consumed
    );
    while state.settlements.get(id).unwrap().projects.is_empty() {
        step(&mut state, id, &[]);
    }
    let house = &state.settlements.get(id).unwrap().projects[0];
    assert_eq!(house.blueprint, "house");
    assert!(!house.ordered);
    assert_ne!(house.structure, camp);
    let handle = house.structure.clone();
    eprintln!(
        "HOUSE tick={} {handle} origin={:?} builder={:?}",
        state.tick, house.origin, house.builder
    );
    first_payment(&mut state, id, &handle, new, |s| step(s, id, &[]));
}
