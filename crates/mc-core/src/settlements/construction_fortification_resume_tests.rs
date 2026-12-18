//! Interrupt an actual return crossing, not a job before its first portion.
use super::*;
use crate::boundary::PlayerInput;
use crate::command_console::ConsoleCommand;
use crate::settlements::economy;
use crate::tick::run_tick;

fn console(line: &str) -> PlayerInput {
    PlayerInput::ConsoleCommand(ConsoleCommand::new(line.into()).0)
}

// Shipment::cargo counts the home chest and this worker. No other resident,
// container or loose stack may acquire a copy, even during the cold interval.
fn check_custody(state: &TickState, shipment: &Shipment) {
    let stores = state
        .block_entities
        .iter()
        .filter(|(at, _)| **at != shipment.store)
        .flat_map(|(_, container)| &container.slots);
    let hands = state
        .entities
        .slots()
        .filter(|&slot| slot != shipment.slot)
        .filter_map(|slot| state.entities.row(slot).villager.as_ref())
        .flat_map(|v| v.inventory.iter().flatten());
    let stored = stores.chain(hands).map(|s| (s.item_id, s.count));
    let drops = state
        .entities
        .item_slots()
        .filter_map(|slot| state.entities.row(slot).item.as_ref())
        .map(|s| (s.item_id, s.count));
    for (item, count) in stored.chain(drops) {
        assert!(
            count <= 0 || ![shipment.planks, shipment.sticks].contains(&item),
            "stray cargo at {}: {count} of {item}",
            state.tick
        );
    }
}

#[test]
fn finished_cargo_resumes_from_a_cold_ford_through_the_gate_and_ships_once() {
    use Passage::*;
    // Four delivery retry periods with the town live, then four more after
    // the store commit to catch an obligation incorrectly re-entering the queue.
    const WINDOW: u64 = 80;
    let (mut state, id, shop, _) = prepare(1);
    let floor = level(1, 18, NORTH);
    let bank = level(1, 8, SOUTH);
    // Replace the fixture ticket before admitting the job. The plaza's
    // level-31 ticket keeps the ford resident at distance two, not simulated.
    assert!(state.tickets.remove("freight-0-2").is_some());
    run_tick(
        &mut state,
        &[console("forceload add 8 8"), console("forceload add 8 45")],
    );
    assert!(state.world.is_active(0, 2));
    assert!(state.world.is_block_active(0, 3));
    let shipment = start(&mut state, id, shop, floor, bank);
    let slot = shipment.slot;
    let worker = state.entities.row(slot).uuid;
    let started = state.tick;
    let mut stage = 0;
    let mut outbound_ford = false;
    let mut crossing = Vec::new();
    let mut stop = None;
    let mut delivered = None;
    let input = [ItemStack::new(shipment.planks, 2)];
    let output = [ItemStack::new(shipment.sticks, 4)];
    for _ in 0..2400 {
        let p = state.entities.pos(slot);
        let elapsed = stop.map(|(tick, _, _)| state.tick - tick);
        match elapsed {
            Some(0) => {
                run_tick(&mut state, &[console("forceload remove 8 45")]);
            }
            Some(WINDOW) => {
                run_tick(&mut state, &[console("forceload add 8 45")]);
            }
            _ => {
                run_tick(&mut state, &[]);
            }
        }
        let t = state.tick - started;
        assert!(state.tick_control.runs_normally());
        assert_eq!(state.entities.slot_of_uuid(worker), Some(slot));
        assert!(state.entities.body(slot).alive);
        let v = state.entities.row(slot).villager.as_ref().unwrap();
        assert_eq!(v.settlement, Some(id));
        let q = state.entities.pos(slot);
        assert!(
            mc_physics::mth::length_squared2(q[0] - p[0], q[2] - p[2]) < 0.5 * 0.5,
            "jump {p:?} -> {q:?}"
        );
        let cold = elapsed.is_some_and(|n| n < WINDOW);
        assert!(
            state.world.has_chunk(0, 2)
                && state.world.is_active(0, 0)
                && state.world.is_active(1, -2)
        );
        assert_eq!(state.world.is_active(0, 2), !cold);
        assert_eq!(state.world.is_block_active(0, 2), !cold);
        let cargo = shipment.cargo(&state);
        check_custody(&state, &shipment);
        let production = &state.settlements.get(id).unwrap().economy.production;
        let job = &production.jobs[ORDER];
        assert_eq!(job.worker, worker);
        if cargo != CARGO[stage] {
            stage += 1;
            assert_eq!(CARGO.get(stage), Some(&cargo), "unexpected transfer at {t}");
            eprintln!("t={t} transfer={cargo:?} feet={p:?}");
            if stage == 2 {
                assert!(outbound_ford, "reached the workshop without a wet crossing");
                assert!(
                    p[2] > 42.3
                        && mc_physics::mth::length_squared2(p[0] - 8.5, p[2] - 45.5) <= 2.5 * 2.5
                );
            } else if stage == 3 {
                assert!(stop.is_some() && !cold);
                assert_eq!(crossing, [Bank, Ford, Gate, Avenue, Plaza, House]);
                assert!((17.0..20.0).contains(&p[0]) && (-23.0..-20.0).contains(&p[2]));
                delivered = Some(state.tick);
            }
        }
        if stage < 2 {
            if stage == 1 && !outbound_ford && passage(&state, slot, floor, bank) == Some(Ford) {
                eprintln!("t={t} outbound Ford feet={q:?} cargo={cargo:?}");
                outbound_ford = true;
            }
            continue;
        }
        assert_eq!((production.completed, job.done, job.deferred), (1, 1, 0));
        assert_eq!(job.receipts.len(), 1);
        let receipt = &job.receipts[0];
        assert_eq!(receipt.inputs, input);
        assert_eq!(receipt.outputs, output);
        let debt = job.delivery.as_ref().unwrap();
        assert!(!debt.invalidated && !job.cancelled);
        assert_eq!(
            economy::production_reserved(&state, Some(id), worker),
            stage == 2
        );
        if let Some(when) = delivered {
            assert!(job.delivery_complete() && debt.lots.is_empty());
            assert_eq!(debt.sequence, 1);
            if state.tick - when == WINDOW {
                assert_eq!(stock(&state, id, "oak_planks"), 0);
                assert_eq!(stock(&state, id, "stick"), 4);
                check_well(&state);
                assert_eq!(block_name(&state, 8, bank, SOUTH + 2), "water");
                assert_eq!(block_name(&state, 8, bank + 1, 45), "crafting_table");
                assert_eq!(block_name(&state, 18, floor, -19), "dirt_path");
                eprintln!(
                    "t={t} delivered once sequence={} cargo={cargo:?} path={crossing:?}",
                    debt.sequence
                );
                return;
            }
            continue;
        }
        assert_eq!(debt.sequence, 0);
        assert_eq!(debt.lots.len(), 1);
        assert_eq!(debt.lots[0].stack, receipt.outputs[0]);
        if cold {
            assert_eq!(q, stop.unwrap().1, "moved outside simulation at {t}");
            assert_eq!(cargo, CARGO[2]);
            if matches!(elapsed,Some(n) if n==0 || n+1==WINDOW) {
                assert!(wading(&state, q, bank));
                eprintln!(
                    "t={t} resident inactive feet={q:?} cargo={cargo:?} sequence={}",
                    debt.sequence
                );
            }
            continue;
        }
        if elapsed == Some(WINDOW) {
            eprintln!("t={t} active feet={q:?} cargo={cargo:?}");
        }
        if let Some(mark) = passage(&state, slot, floor, bank)
            && crossing.last() != Some(&mark)
        {
            if mark == Ford {
                assert!(stop.is_none());
                let target = economy::target(&state, Some(id), worker).unwrap();
                assert_eq!(v.navigation_target, Some(target));
                assert!(target.z < -20 && !v.navigation_path.is_empty());
                assert_eq!(navigation::at(q).x.div_euclid(16), 0);
                assert_eq!(navigation::at(q).z.div_euclid(16), 2);
                stop = Some((state.tick, q, target));
                eprintln!(
                    "interrupt worker={worker} target={target:?} steps={}",
                    v.navigation_path.len()
                );
            }
            if mark == Gate {
                let (tick, _, target) = stop.expect("gate reached without the cold crossing");
                assert!(state.tick > tick + WINDOW);
                assert_eq!(economy::target(&state, Some(id), worker), Some(target));
            }
            eprintln!("t={t} {mark:?} feet={q:?} cargo={cargo:?}");
            crossing.push(mark);
        }
    }
    panic!(
        "stage={stage} cold={stop:?} route={crossing:?} feet={:?} job={:?}",
        state.entities.pos(slot),
        state.settlements.get(id).unwrap().economy.production.jobs[ORDER]
    );
}
