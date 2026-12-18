use super::*;

// W10 vertical samples translated into the fixture's portal cells. The body
// straddles adjacent Z columns; only the upper slice is dry over lava.
const START: [f64; 3] = [8.5, 71.30544, 8.86189];
const INSIDE: [f64; 3] = [8.5, 70.65373, 8.89507];
const LOWER: [f64; 3] = [8.5, 69.93665, 8.92526];
const OWNER: ConnectionId = ConnectionId(1);

fn chamber(warm: bool, floor: &str) -> (TickState, EntityId) {
    let (mut state, id) = entry(START, warm);
    for z in [8, 9] {
        block(&mut state, [8, 70, z], "minecraft:end_portal");
        block(&mut state, [8, 69, z], floor);
        block(&mut state, [8, 68, z], "minecraft:stone");
    }
    state.world.fold_overlay();
    (state, id)
}

fn sources(drains: &[(ConnectionId, Vec<PlayerChange>)]) -> Vec<([f64; 3], i32)> {
    drains
        .iter()
        .flat_map(|(_, queue)| queue)
        .filter_map(|change| match change {
            PlayerChange::PositionCorrected {
                position,
                teleport_id,
                ..
            } => Some((*position, *teleport_id)),
            _ => None,
        })
        .collect()
}

fn destination(state: &TickState, id: EntityId, drains: &[(ConnectionId, Vec<PlayerChange>)]) {
    assert_eq!(sources(drains), []);
    let end = arrived(state, id);
    let mut changes =
        drains
            .iter()
            .flat_map(|(_, queue)| queue)
            .filter_map(|change| match change {
                PlayerChange::DimensionChanged {
                    teleport_id,
                    dimension,
                    position,
                    ..
                } => Some((*dimension, *position, *teleport_id)),
                _ => None,
            });
    let ack = end.players[&id].awaiting_teleport.unwrap();
    assert_eq!(
        changes.next(),
        Some((Dimension::End, [100.5, 49.0, 0.5], ack))
    );
    assert_eq!(changes.next(), None);
}

#[test]
fn first_safe_end_descent_needs_only_destination_sync() {
    for floor in ["minecraft:stone", "minecraft:lava"] {
        let (mut state, id) = chamber(true, floor);
        let (_, drains, _) = run_tick(&mut state, &[movement(INSIDE)]);
        destination(&state, id, &drains);
        assert_eq!(health_and_fire(arrived(&state, id), id), (20.0, 0, 0));
        let ack = confirm(arrived(&state, id), id);
        run_tick(&mut state, &[ack]);
        assert_eq!(arrived(&state, id).players[&id].awaiting_teleport, None);
    }
}

#[test]
fn cold_gate_anchors_wal_above_lava_while_predicted_steps_wait_for_admission() {
    for same_batch in [false, true] {
        let (mut state, id) = chamber(false, "minecraft:lava");
        let slot = state.entities.slot_of(id).unwrap();
        state.players.get_mut(&id).unwrap().fall_distance = 15.0;
        let inputs = [movement(INSIDE), movement(LOWER)];
        let (output, drains, _) = run_tick(&mut state, &inputs[..if same_batch { 2 } else { 1 }]);
        assert_eq!(sources(&drains), []);
        assert_eq!(state.entities.pos(slot), INSIDE);
        assert_eq!(state.players[&id].awaiting_teleport, None);
        let entries = crate::core::journal_entries_for_tick(&mut state, &output).unwrap();
        let replay = crate::journal::replay_batches(
            Default::default(),
            &[(output.tick, output.tick, entries)],
        );
        let record = &replay.players[&uuid::Uuid::from_u128(1).to_string()];
        assert_eq!(
            (
                record.dimension,
                record.pos,
                record.health,
                record.burn_ticks
            ),
            (Dimension::Overworld, INSIDE, 20.0, 0)
        );
        for pos in [LOWER, [8.5, 69.0, 8.96]] {
            let (_, drains, _) = run_tick(&mut state, &[movement(pos)]);
            assert_eq!(sources(&drains), []);
            assert_eq!(state.entities.pos(slot), INSIDE);
            assert_eq!(health_and_fire(&state, id), (20.0, 0, 0));
        }
        let end = state.other_dimensions.get_mut(&Dimension::End).unwrap();
        end.world.ensure_blocking(&end.desired_chunks());
        let (_, drains, _) = run_tick(&mut state, &[]);
        destination(&state, id, &drains);
        assert_eq!(health_and_fire(arrived(&state, id), id), (20.0, 0, 0));
    }
}

#[test]
fn cancelled_prediction_requires_the_exact_source_ack_before_movement() {
    for remove_world in [false, true] {
        let (mut state, id) = chamber(false, "minecraft:lava");
        let slot = state.entities.slot_of(id).unwrap();
        let (_, drains, _) = run_tick(&mut state, &[movement(INSIDE), movement(LOWER)]);
        assert_eq!(sources(&drains), []);
        if remove_world {
            state.other_dimensions.remove(&Dimension::End);
        } else {
            for z in [8, 9] {
                block(&mut state, [8, 70, z], "minecraft:air");
            }
        }
        let (_, drains, _) = run_tick(&mut state, &[movement(LOWER)]);
        let ack = state.players[&id].awaiting_teleport.unwrap();
        assert_eq!(sources(&drains), [(INSIDE, ack)]);
        assert_eq!(health_and_fire(&state, id), (20.0, 0, 0));
        let confirm = |teleport_id| PlayerInput::ConfirmTeleport {
            connection: OWNER,
            teleport_id,
        };
        run_tick(&mut state, &[confirm(ack + 1), movement(LOWER)]);
        assert_eq!(state.entities.pos(slot), INSIDE);
        assert_eq!(state.players[&id].awaiting_teleport, Some(ack));
        run_tick(&mut state, &[confirm(ack), movement(LOWER)]);
        assert_eq!(state.entities.pos(slot), LOWER);
        assert_eq!(health_and_fire(&state, id), (16.0, 300, 1));
    }
}

#[test]
fn crossing_a_foreign_hazard_or_landing_below_the_gate_still_clips() {
    for (pos, side) in [
        ([8.95, 70.5, 8.5], "minecraft:lava"),
        ([8.95, 70.5, 8.5], "minecraft:stone"),
        ([8.5, 67.0, 8.5], "minecraft:air"),
        (LOWER, "minecraft:air"),
    ] {
        let (mut state, id) = chamber(false, "minecraft:lava");
        block(&mut state, [9, 70, 8], side);
        let (_, drains, _) = run_tick(&mut state, &[movement(pos)]);
        let anchored = state.entities.pos(state.entities.slot_of(id).unwrap());
        assert!(anchored[1] > 70.74 && anchored[1] < 70.75, "{anchored:?}");
        assert_eq!(
            sources(&drains),
            [(anchored, state.players[&id].awaiting_teleport.unwrap())]
        );
        assert_eq!(health_and_fire(&state, id), (20.0, 0, 0));
    }
}

#[test]
fn neighbouring_portal_or_large_exit_cannot_extend_an_interior_prediction() {
    for exit in [[8.5, 70.6, 9.65], [8.5, 67.0, 8.9]] {
        let (mut state, id) = chamber(false, "minecraft:lava");
        let (_, drains, _) = run_tick(
            &mut state,
            &[movement(INSIDE), movement(LOWER), movement(exit)],
        );
        let ack = state.players[&id].awaiting_teleport.unwrap();
        assert_eq!(sources(&drains), [(INSIDE, ack)]);
        assert_eq!(
            state.entities.pos(state.entities.slot_of(id).unwrap()),
            INSIDE
        );
        assert_eq!(health_and_fire(&state, id), (20.0, 0, 0));
    }
}
