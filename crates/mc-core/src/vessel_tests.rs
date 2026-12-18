use super::*;
use crate::fluids::BucketRay;

#[path = "hydraulic_tests.rs"]
mod hydraulics;

fn stock(state: &TickState, pos: BlockPos, kind: Fluid) -> u16 {
    hydro::free(state, pos, kind).expect("open endpoint")
}

fn seed(state: &mut TickState, pos: BlockPos, kind: Fluid, q: u16) {
    hydro::write(state, pos, kind, q, &mut Vec::new());
}

// The platform seals the sides; a solid floor isolates the transaction from
// any later scheduled spreading. Every cell is at most one step from floor.
fn channel(state: &mut TickState, centre: BlockPos, kind: Fluid, amounts: &[u16]) -> Vec<BlockPos> {
    let mut cells = Vec::new();
    for (i, &q) in amounts.iter().enumerate() {
        let pos = BlockPos {
            x: centre.x + i as i32,
            y: Y,
            ..centre
        };
        state
            .world
            .set_block(pos.x, Y - 1, pos.z, state.registry.states.stone);
        seed(state, pos, kind, q);
        cells.push(pos);
    }
    state.world.fold_overlay();
    cells
}

#[test]
fn eight_visible_eighths_pay_once_and_a_single_missing_quantum_refuses_both_liquids() {
    for (kind, product) in [(Fluid::Water, "water_bucket"), (Fluid::Lava, "lava_bucket")] {
        for (amounts, admitted) in [
            (&[6_000; 8][..], true),
            (
                &[6_000, 6_000, 6_000, 6_000, 6_000, 6_000, 11_999][..],
                false,
            ),
            (
                &[
                    6_000, 6_000, 6_000, 6_000, 6_000, 6_000, 6_000, 5_999, 48_000,
                ][..],
                false,
            ),
            (&[24_000, 0, 48_000][..], false),
        ] {
            let (mut state, actor, centre) = setup();
            let cells = channel(&mut state, centre, kind, amounts);
            above(&mut state, actor, cells[0]);
            hold(&mut state, actor, "bucket", 2);
            let (out, updates, _) = run_tick(&mut state, &[ray(Hand::Main, 71)]);
            assert_eq!(acknowledgements(&updates), [71]);
            let inventory = &state.players[&actor].inventory.slots;
            assert_eq!(
                inventory[0],
                stack(&state, "bucket", if admitted { 1 } else { 2 })
            );
            assert_eq!(
                inventory
                    .iter()
                    .filter(|s| **s == stack(&state, product, 1))
                    .count(),
                usize::from(admitted)
            );
            assert_eq!(out.changes.blocks.len(), if admitted { 8 } else { 0 });
            for (&pos, &q) in cells.iter().zip(amounts) {
                assert_eq!(stock(&state, pos, kind), if admitted { 0 } else { q });
            }
            assert!(out.changes.entities_spawned.is_empty());
        }
    }
}

#[test]
fn one_cell_pays_three_real_bottles_in_one_tick_and_refuses_a_fourth() {
    let (mut state, actor, centre) = setup();
    let pos = channel(&mut state, centre, Fluid::Water, &[48_000])[0];
    above(&mut state, actor, pos);
    hold(&mut state, actor, "glass_bottle", 4);
    let (out, updates, _) = run_tick(&mut state, &[1, 2, 3, 4].map(|seq| ray(Hand::Main, seq)));
    assert_eq!(acknowledgements(&updates), [1, 2, 3, 4]);
    assert_eq!(stock(&state, pos, Fluid::Water), 0);
    assert_eq!(held_item(&state, actor), stack(&state, "glass_bottle", 1));
    assert_eq!(
        state.players[&actor]
            .inventory
            .slots
            .iter()
            .filter(|s| crate::bottles::water(&state, s))
            .count(),
        3
    );
    assert_eq!(
        out.changes
            .entity_events
            .iter()
            .filter(|e| matches!(e, crate::boundary::EntityEvent::Bottle { .. }))
            .count(),
        3
    );
    assert!(out.changes.entities_spawned.is_empty());
}

#[test]
fn pour_then_bottle_in_another_hand_publishes_the_last_fraction_not_the_first_id() {
    let (mut state, actor, centre) = setup();
    let pos = channel(&mut state, centre, Fluid::Water, &[0])[0];
    above(&mut state, actor, pos);
    hold(&mut state, actor, "water_bucket", 1);
    let glass = stack(&state, "glass_bottle", 1);
    state.players.get_mut(&actor).unwrap().inventory.slots[mc_inventory::OFF_HAND] = glass;
    let (out, updates, _) = run_tick(&mut state, &[ray(Hand::Main, 1), ray(Hand::Off, 2)]);
    assert_eq!(acknowledgements(&updates), [1, 2]);
    assert_eq!(stock(&state, pos, Fluid::Water), 32_000);
    assert_eq!(held_item(&state, actor), stack(&state, "bucket", 1));
    assert!(crate::bottles::water(
        &state,
        &state.players[&actor].inventory.slots[mc_inventory::OFF_HAND]
    ));
    let final_id = hydro::projection(&state, Fluid::Water, 32_000);
    assert_eq!(
        out.changes
            .blocks
            .iter()
            .filter(|change| change.position == pos)
            .map(|change| change.state)
            .collect::<Vec<_>>(),
        [final_id]
    );
}

#[test]
fn stale_fraction_with_the_same_wire_id_cannot_pay_an_approved_hand() {
    let (mut state, actor, centre) = setup();
    let pos = channel(&mut state, centre, Fluid::Water, &[16_000])[0];
    above(&mut state, actor, pos);
    hold(&mut state, actor, "glass_bottle", 1);
    let eye = [
        f64::from(pos.x) + 0.5,
        f64::from(pos.y) + 2.62,
        f64::from(pos.z) + 0.5,
    ];
    let plan = BucketRay::cast(&state, actor, Hand::Main, eye, 0.0, 90.0)
        .unwrap()
        .plan(&state)
        .unwrap();
    let id = at(&state, pos, 0);
    seed(&mut state, pos, Fluid::Water, 15_999);
    assert_eq!(at(&state, pos, 0), id);
    assert_eq!(state.merge(&mut vec![plan]), 0);
    assert_eq!(stock(&state, pos, Fluid::Water), 15_999);
    assert_eq!(held_item(&state, actor), stack(&state, "glass_bottle", 1));
    let (_, updates, _) = run_tick(&mut state, &[ray(Hand::Main, 1)]);
    assert_eq!(acknowledgements(&updates), [1]);
    assert_eq!(stock(&state, pos, Fluid::Water), 15_999);
    seed(&mut state, pos, Fluid::Water, 16_001);
    run_tick(&mut state, &[ray(Hand::Main, 2)]);
    assert_eq!(stock(&state, pos, Fluid::Water), 1);
    assert_eq!(at(&state, pos, 0), state.registry.states.air);
    assert!(crate::bottles::water(&state, &held_item(&state, actor)));
}

#[test]
fn a_dry_wall_or_a_wet_carrier_cannot_bridge_an_unpaid_pool() {
    for divider in ["stone", "oak_slab", "lava"] {
        let (mut state, actor, centre) = setup();
        let cells = channel(&mut state, centre, Fluid::Water, &[24_000, 0, 48_000]);
        let middle = match divider {
            "stone" => state.registry.states.stone,
            "oak_slab" => block(
                &state,
                divider,
                &[("type", "bottom"), ("waterlogged", "true")],
            ),
            _ => state.registry.states.lava_levels[0],
        };
        place(&mut state, cells[1], middle);
        above(&mut state, actor, cells[0]);
        hold(&mut state, actor, "bucket", 1);
        let eye = [
            f64::from(cells[0].x) + 0.5,
            f64::from(Y) + 2.62,
            f64::from(cells[0].z) + 0.5,
        ];
        // Check exactly at admission, before the separate hardening phase.
        assert!(
            BucketRay::cast(&state, actor, Hand::Main, eye, 0.0, 90.0)
                .unwrap()
                .plan(&state)
                .is_none()
        );
        assert_eq!(stock(&state, cells[0], Fluid::Water), 24_000);
        assert_eq!(stock(&state, cells[2], Fluid::Water), 48_000);
        assert_eq!(at(&state, cells[1], 0), middle);
    }
}

#[test]
fn reverse_arrival_competing_actors_only_one_gets_the_connected_bucket() {
    let (mut state, first, centre, _) = listening_scene();
    let other = state.connections.entity_of(WITNESS).unwrap();
    let cells = channel(&mut state, centre, Fluid::Water, &[24_000, 24_000]);
    for (actor, pos) in [(first, cells[0]), (other, cells[1])] {
        above(&mut state, actor, pos);
        hold(&mut state, actor, "bucket", 1);
    }
    let second = PlayerInput::UseItem {
        connection: WITNESS,
        hand: Hand::Main,
        yaw: 0.0,
        pitch: 90.0,
        sequence: 11,
    };
    let (out, updates, _) = run_tick(&mut state, &[second, ray(Hand::Main, 22)]);
    assert_eq!(held_item(&state, first), stack(&state, "water_bucket", 1));
    assert_eq!(held_item(&state, other), stack(&state, "bucket", 1));
    assert_eq!(acknowledgements(&updates), [22]);
    assert!(updates.iter().any(|(id, changes)| *id == WITNESS
        && changes.contains(&PlayerChange::BlockActionsAcked { sequence: 11 })
        && changes.contains(&state.players[&other].inventory_contents())));
    assert_eq!(out.changes.blocks.len(), 2);
    for pos in cells {
        assert_eq!(stock(&state, pos, Fluid::Water), 0);
    }
}

#[test]
fn block_log_seals_a_single_attributed_preimage_before_the_fractional_debit() {
    let (mut state, actor, centre) = setup();
    let pos = channel(&mut state, centre, Fluid::Water, &[48_000])[0];
    state.block_log = crate::block_log::BlockLog::new(crate::config::BlockLogSettings::default());
    above(&mut state, actor, pos);
    hold(&mut state, actor, "glass_bottle", 2);
    let (out, _, _) = run_tick(&mut state, &[ray(Hand::Main, 1), ray(Hand::Main, 2)]);
    let journal = crate::core::journal_entries_for_tick(&mut state, &out).unwrap();
    let mut records = journal
        .iter()
        .filter_map(|entry| match entry {
            crate::journal::JournalEntry::BlockLog { value } => Some(&value.records),
            _ => None,
        })
        .flatten()
        .filter(|record| record.pos == [pos.x, pos.y, pos.z]);
    let record = records.next().unwrap();
    assert_eq!(record.actor.as_ref(), "fluids");
    assert_eq!(
        record.change,
        crate::block_log::Change::Block {
            before: state.registry.states.water,
            after: hydro::projection(&state, Fluid::Water, 16_000),
            entity: None,
        }
    );
    assert!(records.next().is_none());
    assert_eq!(stock(&state, pos, Fluid::Water), 16_000);
}

#[test]
fn cauldron_packet_pair_only_spends_or_grants_one_bucket() {
    let (mut state, actor, pos) = setup();
    above(&mut state, actor, pos);
    let full = block(&state, "water_cauldron", &[("level", "3")]);
    place(&mut state, pos, full);
    hold(&mut state, actor, "bucket", 1);
    let (out, updates, _) = run_tick(&mut state, &[on(pos, Hand::Main, 5), ray(Hand::Main, 6)]);
    assert_eq!(acknowledgements(&updates), [5, 6]);
    assert_eq!(out.changes.blocks.len(), 1);
    assert_eq!(held_item(&state, actor), stack(&state, "water_bucket", 1));
    assert_eq!(at(&state, pos, 0), block(&state, "cauldron", &[]));
    assert_eq!(
        stock(
            &state,
            BlockPos {
                y: pos.y + 1,
                ..pos
            },
            Fluid::Water
        ),
        0
    );
}

#[test]
fn mob_capture_and_release_transfers_one_named_living_mob_and_exactly_one_water_bucket() {
    for mob in [
        "cod",
        "salmon",
        "pufferfish",
        "tropical_fish",
        "axolotl",
        "tadpole",
    ] {
        let (mut state, actor, centre) = setup();
        let pos = channel(&mut state, centre, Fluid::Water, &[0])[0];
        above(&mut state, actor, pos);
        let type_id = state
            .registry
            .entity_types
            .id_of(&mc_data::Identifier::parse(format!("minecraft:{mob}")).unwrap())
            .unwrap();
        let captured = state.spawn_mob(
            type_id,
            [
                f64::from(pos.x) + 1.5,
                f64::from(Y + 1),
                f64::from(pos.z) + 0.5,
            ],
            1.5,
        );
        let slot = state.entities.slot_of(captured).unwrap();
        let water = stack(&state, "water_bucket", 1);
        let name = water.clone().with_custom_name("River").custom_name_value();
        std::sync::Arc::make_mut(&mut state.entities.row_mut(slot).appearance).custom_name =
            name.clone();
        state.players.get_mut(&actor).unwrap().inventory.slots[mc_inventory::OFF_HAND] = water;
        let (out, _, _) = run_tick(
            &mut state,
            &[PlayerInput::InteractEntity {
                connection: CONNECTION,
                target: captured,
                hand: Hand::Off,
                location: [0.0; 3],
            }],
        );
        assert!(out.changes.entities_removed.contains(&captured));
        assert!(state.entities.slot_of(captured).is_none());
        assert_eq!(stock(&state, pos, Fluid::Water), 0);
        let filled = &state.players[&actor].inventory.slots[mc_inventory::OFF_HAND];
        assert_eq!(
            filled.item_id,
            stack(&state, &format!("{mob}_bucket"), 1).item_id
        );
        assert_eq!(filled.custom_name_value(), name);
        let uuid = state.connections.uuid_of(CONNECTION).unwrap().to_string();
        let capture = crate::core::journal_entries_for_tick(&mut state, &out).unwrap();
        let saved = crate::journal::replay_batches(
            crate::journal::Replay::default(),
            &[(out.tick, out.tick, capture)],
        );
        crate::journal::validate_replay(&saved).unwrap();
        let entry = &saved.players[&uuid].inventory[mc_inventory::OFF_HAND];
        assert_eq!(
            entry,
            &state.players[&actor].inventory.slots[mc_inventory::OFF_HAND]
        );
        assert!(!saved.entities.contains_key(&captured.0));
        let (out, updates, _) = run_tick(&mut state, &[ray(Hand::Off, 9)]);
        assert_eq!(acknowledgements(&updates), [9]);
        assert_eq!(stock(&state, pos, Fluid::Water), 48_000);
        assert_eq!(
            state.players[&actor].inventory.slots[mc_inventory::OFF_HAND],
            stack(&state, "bucket", 1)
        );
        assert_eq!(out.changes.entities_spawned.len(), 1);
        let slot = state
            .entities
            .slot_of(out.changes.entities_spawned[0])
            .unwrap();
        assert_eq!(
            state.entities.body(slot).kind,
            crate::entities::EntityKind::Mob { type_id }
        );
        let row = state.entities.row(slot);
        assert_eq!(row.health, 1.5);
        assert_eq!(row.appearance.custom_name, name);
        assert!(row.persistent);
    }
}

#[test]
fn survival_drinking_matures_a_paid_third_but_creative_drinking_does_not() {
    for creative in [false, true] {
        let (mut state, actor, centre) = setup();
        above(&mut state, actor, centre);
        let water = crate::bottles::product(&state, true).unwrap();
        let player = state.players.get_mut(&actor).unwrap();
        if creative {
            player.game_mode = crate::commands::GameMode::Creative;
        }
        player.inventory.slots[0] = water.clone();
        run_tick(&mut state, &[ray(Hand::Main, 1)]);
        let mut paid = 0;
        for _ in 0..36 {
            let due = state.world.hydro.atmosphere.step + 1_200;
            let before = state.world.hydro.vapour.get(due).unwrap_or_default();
            run_tick(&mut state, &[]);
            paid += state.world.hydro.vapour.get(due).unwrap_or_default() - before;
        }
        assert_eq!(paid, if creative { 0 } else { 16_000 });
        assert_eq!(
            held_item(&state, actor),
            if creative {
                water
            } else {
                stack(&state, "glass_bottle", 1)
            }
        );
    }
}

#[test]
fn creative_evaporation_is_not_rain_credit() {
    let (mut state, actor, pos) = setup();
    above(&mut state, actor, pos);
    state.dimension = crate::dimensions::Dimension::Nether;
    state.players.get_mut(&actor).unwrap().game_mode = crate::commands::GameMode::Creative;
    hold(&mut state, actor, "water_bucket", 1);
    let due = state.world.hydro.atmosphere.step + 1_200;
    let (out, _, _) = run_tick(&mut state, &[ray(Hand::Main, 1)]);
    assert_eq!(state.world.hydro.vapour.get(due), None);
    assert_eq!(stock(&state, pos, Fluid::Water), 0);
    assert_eq!(held_item(&state, actor), stack(&state, "water_bucket", 1));
    assert_eq!(
        state.players[&actor]
            .statistics
            .get(StatType::Used, held_item(&state, actor).item_id),
        1
    );
    assert!(out.changes.blocks.is_empty());
}
