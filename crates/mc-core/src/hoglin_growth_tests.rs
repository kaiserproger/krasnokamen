use super::*;
use crate::boundary::{ChangeSet, ChunkPos};
use crate::command_console::{CONNECTION, execute};
use crate::core::quirk_parity_restart::OracleWorld;

#[test]
fn baby_reaches_with_its_own_width_and_height() {
    // 26.3 Hoglin.BABY_DIMENSIONS: 0.75F x 0.85F, not half the adult body.
    // Against a standing player each horizontal axis cuts off at 1.503285…
    for (dx, dy, hit) in [(1.49, 0.8, true), (1.51, 0.0, false), (1.2, 0.9, false)] {
        let (mut state, player) = crate::crafter::tests::fixture(None);
        state.dimension = crate::dimensions::Dimension::Nether;
        let target = state.entities.slot_of(player).unwrap();
        state.entities.row_mut(target).protected_until = 0;
        state.entities.set_pos(target, [8.5, 201.0 + dy, 10.5]);
        let mob = spawn(&mut state, "hoglin", [8.5 - dx, 201.0, 10.5]);
        entity_life::make_child(&mut state, mob);
        let before = state.players[&player].vitals.health;
        run_tick(&mut state, &[]);
        assert_eq!(
            state.players[&player].vitals.health < before,
            hit,
            "{dx} {dy}"
        );
    }
}

#[test]
fn baby_sight_clears_the_ledge_only_at_the_correct_angle() {
    let (mut state, player) = crate::crafter::tests::fixture(None);
    let target = state.entities.slot_of(player).unwrap();
    state.entities.set_pos(target, [6.35, 201.0, 8.5]);
    state
        .world
        .set_block(5, 201, 8, state.registry.states.stone);
    let mob = spawn(&mut state, "hoglin", [4.35, 201.0, 8.5]);
    entity_life::make_child(&mut state, mob);
    let slot = state.entities.slot_of(mob).unwrap();
    // From 0.625 to the player's 1.62, the eye ray at x=5 rises from
    // 0.948 to 1.012 as the baby backs up. Proportional eyes miss this edge.
    for (x, visible) in [(4.35, false), (4.14, true)] {
        state.entities.set_pos(slot, [x, 201.0, 8.5]);
        assert_eq!(
            crate::hostile::sees(&state.world, &state.registry, &state.entities, slot, target),
            visible,
            "observer x={x}"
        );
    }
}

fn shape(state: &TickState, id: EntityId) -> (f64, f64, f64) {
    let body = body(state, id);
    let eye =
        crate::contact_hazards::eye_height(body.kind, row(state, id).appearance.pose, body.height);
    (2.0 * body.half_width, body.height, eye)
}

#[test]
fn summoned_baby_keeps_its_box_across_native_restart_then_grows_to_adult() {
    let dir = tempfile::tempdir().unwrap();
    let mut config = crate::CoreConfig::new(dir.path().to_path_buf(), 42);
    config.view_distance = 2;
    config.simulation_distance = 2;
    let (mut world, mut state) = OracleWorld::create(config).unwrap();
    let chunk = ChunkPos { x: 0, z: 0 };
    state.tickets.insert("hoglin".into(), (chunk, 0));
    state.refresh_active_chunks(state.tick);
    state
        .world
        .ensure_blocking(&[(chunk, 0)].into_iter().collect());
    state
        .world
        .set_block(8, 200, 8, state.registry.states.stone);
    state.world.fold_overlay();
    let mut changes = ChangeSet::default();
    execute(
        &mut state,
        CONNECTION,
        "summon hoglin 8.5 201 8.5 {Age:-2,NoAI:1b,PersistenceRequired:1b}",
        4,
        &mut changes,
    );
    let id = changes.entities_spawned[0];
    let uuid = row(&state, id).uuid;
    let baby = (0.75, f64::from(0.85_f32), 0.625);
    assert_eq!(shape(&state, id), baby);
    run_tick(&mut state, &[]);
    assert_eq!(row(&state, id).entity_life.child_ticks, 1);
    let mut state = world.restart(state, |_| {}).unwrap();
    let slot = state.entities.slot_of_uuid(uuid).unwrap();
    let id = state.entities.body(slot).id;
    assert_eq!(shape(&state, id), baby);
    assert_eq!(row(&state, id).entity_life.child_ticks, 1);
    state
        .world
        .ensure_blocking(&[(chunk, 0)].into_iter().collect());
    run_tick(&mut state, &[]);
    assert!(!row(&state, id).appearance.baby);
    let adult = spawn(&mut state, "hoglin", [5.5, 201.0, 8.5]);
    assert_eq!(shape(&state, id), shape(&state, adult));
}
