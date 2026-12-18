//! A real cut has to create the mixed load. A full inventory and an auditable
//! stack of timber need not coincide when the resident has a personal ration.
use super::*;
use crate::settlements::{allocator, bind, buildings, construction};
use std::sync::{Arc, Mutex};

pub(super) fn capture_audit() -> (Arc<Mutex<Vec<u8>>>, impl Drop) {
    #[derive(Clone)]
    struct Capture(Arc<Mutex<Vec<u8>>>);
    impl std::io::Write for Capture {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            std::io::Write::write(&mut *self.0.lock().unwrap(), bytes)
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let output = Arc::new(Mutex::new(Vec::new()));
    let writer = Capture(output.clone());
    let subscriber = tracing_subscriber::fmt()
        .with_ansi(false)
        .without_time()
        .with_writer(move || writer.clone())
        .finish();
    (output, tracing::subscriber::set_default(subscriber))
}

#[test]
fn a_mixed_haul_crosses_the_stack_mark_by_cutting_and_resumes_the_trunk() {
    harvest(0);
}

#[test]
fn the_ration_fills_the_haul_but_does_not_count_as_timber() {
    harvest(3);
}

fn harvest(ration: i32) {
    let (mut state, id, _) = construction::tests::fixture();
    buildings::certify(
        &mut state,
        id,
        BuildingKind::Storage,
        ScriptWorldBounds::new([0, 200, 0], [2, 203, 2]).unwrap(),
    )
    .unwrap();
    let chest = BlockPos { x: 1, y: 201, z: 1 };
    let bread = mining::item_id(&state, "bread").unwrap();
    let timber = ["oak_log", "birch_log"].map(|name| mining::item_id(&state, name).unwrap());
    let logs = ["oak_log", "birch_log"].map(|name| block(&state, name));
    let leaves = ["minecraft:oak_leaves", "minecraft:birch_leaves"]
        .map(|name| allocator::tests::block(&state, name, &[("distance", "1")]));
    // Eleven six-log trees: either threshold interrupts the last trunk.
    // Neither species can fill a stack. Keep the bank out of harvest reach.
    for i in 1..=11 {
        let kind = (i % 2) as usize;
        tree_with(
            &mut state,
            7 + i % 3 * 3,
            4 + i / 3 * 3,
            6,
            logs[kind],
            leaves[kind],
        );
    }
    state.world.fold_overlay();
    let camp = buildings::certify_zone(
        &mut state,
        id,
        BuildingKind::LumberCamp,
        ScriptWorldBounds::new([7, 200, 4], [13, 207, 13]).unwrap(),
        [7, 201, 4],
    )
    .unwrap();
    let worker = allocator::tests::villager(&mut state, [7.5, 201.0, 4.5]);
    let entity = state.entities.body(worker).id;
    bind(&mut state, id, entity).unwrap();
    let uuid = state.entities.row(worker).uuid;
    if ration != 0 {
        state
            .entities
            .row_mut(worker)
            .villager
            .as_mut()
            .unwrap()
            .inventory[0] = Some(ItemStack::new(bread, ration));
    }
    let bank = |state: &TickState, item| {
        state.block_entities[&(1, 201, 1)]
            .slots
            .iter()
            .filter(|s| s.item_id == item)
            .map(|s| s.count)
            .sum::<i32>()
    };
    let (audit, _trace) = capture_audit();
    let mut cut = [0, 0];
    let mut load = None;
    let mut departure = None;
    let mut delivered = None;
    let mut interrupted = None;
    for _ in 0..6_000 {
        let before = state.entities.row(worker).villager.as_ref().unwrap();
        let progress = &before.lumber_progress;
        let [x, y, z] = progress.base;
        let y = y + i32::from(progress.layer);
        let source = progress
            .has_target
            .then(|| state.world.block_at(x, y, z).unwrap());
        let feet = state.entities.pos(worker);
        let can_deposit = progress.returning && mining::at_container(&state, worker, chest);
        let tick = state.tick;
        let (out, _, _) = crate::tick::run_tick(&mut state, &[]);
        let v = state.entities.row(worker).villager.as_ref().unwrap();
        let held = timber.map(|item| count(v, item));
        let stored = timber.map(|item| bank(&state, item));
        let p = &v.lumber_progress;
        assert_eq!(count(v, bread), ration);
        assert_eq!(bank(&state, bread), 0);
        if let Some(kind) = logs.iter().position(|&log| source == Some(log))
            && state.world.block_at(x, y, z) == Some(state.registry.states.air)
        {
            assert!(out.changes.blocks.iter().any(
                |c| c.position == BlockPos { x, y, z } && c.state == state.registry.states.air
            ));
            assert_eq!(v.data.profession, VillagerProfession::Lumberjack);
            assert_eq!(
                buildings::building_for_job(&state, v).map(|b| b.id),
                Some(camp)
            );
            assert_eq!(v.activity, Activity::Work);
            assert!(
                load.is_none() || delivered.is_some(),
                "cut past the return threshold"
            );
            if delivered.is_some() {
                let ([bx, by, bz], layer) = interrupted.unwrap();
                assert_eq!([x, y, z], [bx, by + i32::from(layer) + held[kind] - 1, bz]);
            }
            cut[kind] += 1;
            if cut.iter().sum::<i32>() + ration == 63 {
                assert!(!p.returning && !mining::heavy_load(v));
                assert!(!construction::candidate_funded_by_delivery(
                    &state,
                    id,
                    &v.inventory
                ));
                eprintln!("BELOW ration={ration} tick={tick} held={held:?} bank={stored:?}");
            }
            if cut.iter().sum::<i32>() + ration == 64 {
                assert!(held.iter().all(|n| (1..64).contains(n)));
                assert!(!mining::needs_deposit(v) && mining::heavy_load(v));
                assert!(!construction::candidate_funded_by_delivery(
                    &state,
                    id,
                    &v.inventory
                ));
                assert!(p.has_target && p.layer < p.height);
                assert_eq!(state.world.block_at(x, y + 1, z), source);
                interrupted = Some((p.base, p.layer));
                load = Some(held);
                eprintln!(
                    "CUT ration={ration} tick={tick} worker={uuid} settlement={} held={held:?} at={x},{y},{z} remaining={}",
                    id.0,
                    p.height - p.layer
                );
            }
        }
        for i in 0..2 {
            assert_eq!(held[i] + stored[i], cut[i], "tick {tick}: species {i}");
        }
        if p.returning {
            assert_eq!(Some(held), load, "premature trip or lost material");
            assert_eq!(stored, [0, 0]);
            assert_eq!(Some((p.base, p.layer)), interrupted);
            if departure.is_none() {
                assert!(!mining::near(&state, worker, chest, 2.5));
                assert_eq!(v.navigation_target, Some(chest));
                assert!(!v.navigation_path.is_empty());
                departure = Some(feet);
                eprintln!("RETURN ration={ration} tick={tick} feet={feet:?} held={held:?}");
            }
        }
        if delivered.is_none() && stored != [0, 0] {
            assert_eq!(Some(stored), load);
            assert_eq!(held, [0, 0]);
            assert!(!p.returning && p.has_target);
            assert_eq!(Some((p.base, p.layer)), interrupted);
            assert_ne!(feet, departure.expect("walk from the grove"));
            assert!(can_deposit, "not in reach before the transfer at {feet:?}");
            assert!((2_000..9_000).contains(&state.day_time));
            delivered = Some(tick);
            eprintln!(
                "BANK ration={ration} tick={tick} feet={feet:?} stored={stored:?} held={held:?}"
            );
        }
        if let Some(committed) = delivered {
            assert_eq!(Some(stored), load);
            if cut == [30, 36] && !p.has_target {
                let bytes = audit.lock().unwrap();
                let text = std::str::from_utf8(&bytes).unwrap();
                let mut hauls = text
                    .lines()
                    .filter(|line| line.contains("settlement_mixed_log_haul_deposited"));
                if ration == 0 {
                    let line = hauls.next().expect("missing full mixed timber deposit");
                    assert!(
                        line.contains(&format!(
                            "settlement={} worker={uuid} logs=64 tick={committed}",
                            id.0
                        )),
                        "{line}"
                    );
                    eprintln!("{line}");
                }
                assert_eq!(hauls.next(), None, "no partial or repeated audit");
                assert_eq!(held.iter().sum::<i32>(), 2 + ration);
                eprintln!(
                    "RESUMED ration={ration} tick={tick} cut={cut:?} stored={stored:?} held={held:?} bread={}",
                    count(v, bread)
                );
                return;
            }
        }
    }
    let v = state.entities.row(worker).villager.as_ref().unwrap();
    panic!(
        "shift expired: ration={ration} cut={cut:?} load={load:?} departure={departure:?} delivered={delivered:?} pos={:?} profession={:?} progress={:?}",
        state.entities.pos(worker),
        v.data.profession,
        v.lumber_progress
    );
}
