use super::*;
use crate::crafter::tests::stack;
use mc_data::ItemStack;
use mc_data::statistics::{CustomStat, StatType};

const CONNECTION: ConnectionId = ConnectionId(1);

#[path = "vessel_tests.rs"]
mod finite;

fn on(position: BlockPos, hand: Hand, sequence: i32) -> PlayerInput {
    PlayerInput::UseItemOn {
        connection: CONNECTION,
        hand,
        position,
        face: 1,
        cursor: [0.5, 1.0, 0.5],
        sequence,
    }
}

fn ray(hand: Hand, sequence: i32) -> PlayerInput {
    PlayerInput::UseItem {
        connection: CONNECTION,
        hand,
        yaw: 0.0,
        pitch: 90.0,
        sequence,
    }
}

fn acknowledgements(outbox: &[(ConnectionId, Vec<PlayerChange>)]) -> Vec<i32> {
    outbox
        .iter()
        .filter(|(id, _)| *id == CONNECTION)
        .flat_map(|(_, changes)| changes)
        .filter_map(|change| match change {
            PlayerChange::BlockActionsAcked { sequence } => Some(*sequence),
            _ => None,
        })
        .collect()
}

fn above(state: &mut TickState, actor: EntityId, pos: BlockPos) {
    let slot = state.entities.slot_of(actor).unwrap();
    state.entities.set_pos(
        slot,
        [pos.x as f64 + 0.5, pos.y as f64 + 1.0, pos.z as f64 + 0.5],
    );
}

// Match both the original tool and the resulting block, through the same
// indexed advancement evaluator that processes data pack criteria at tick end.
fn watch_bucket(state: &mut TickState, actor: EntityId, item: &str, count: i32, block: &str) {
    let conditions = serde_json::json!({"location":[
        {"condition":"minecraft:match_tool","predicate":{"items":format!("minecraft:{item}"),"count":count}},
        {"condition":"minecraft:location_check","predicate":{"block":{"blocks":format!("minecraft:{block}")}}}
    ]});
    let mut tree = mc_data::advancements::AdvancementTree::default();
    tree.definitions.insert(
        "test:bucket".into(),
        serde_json::from_value(serde_json::json!({
            "criteria":{
                "used":{"trigger":"minecraft:item_used_on_block"},
                "used_here":{"trigger":"minecraft:item_used_on_block","conditions":conditions},
                "placed":{"trigger":"minecraft:placed_block"},
                "placed_here":{"trigger":"minecraft:placed_block","conditions":conditions},
                "filled":{"trigger":"minecraft:filled_bucket"},
                "got_water":{"trigger":"minecraft:filled_bucket","conditions":{"item":{"items":"minecraft:water_bucket"}}}
            },
            "requirements":[["used"],["used_here"],["placed"],["placed_here"],["filled"],["got_water"]]
        })).unwrap(),
    );
    tree.rebuild_trigger_index();
    Arc::make_mut(&mut state.registry).advancements = Arc::new(tree);
    let progress = &mut state.players.get_mut(&actor).unwrap().advancement_progress;
    if let Some(entries) = Arc::make_mut(progress).as_object_mut() {
        entries.remove("test:bucket");
    }
}

fn awards(state: &TickState, actor: EntityId, expected: &[&str]) {
    let criteria = state.players[&actor]
        .advancement_progress
        .get("test:bucket")
        .and_then(|progress| progress["criteria"].as_object());
    assert_eq!(
        criteria.map_or(0, |map| map.len()),
        expected.len(),
        "{criteria:?} vs {expected:?}"
    );
    for key in expected {
        assert!(
            criteria.unwrap().contains_key(*key),
            "{criteria:?} vs {expected:?}"
        );
    }
}

#[test]
fn bucket_creative_pickup_keeps_either_hand_and_adds_only_one_matching_result() {
    let (mut state, actor, pos) = setup();
    above(&mut state, actor, pos);
    state.players.get_mut(&actor).unwrap().game_mode = crate::commands::GameMode::Creative;
    let s = state.registry.states;
    let cauldron = block(&state, "cauldron", &[]);
    let snow = block(&state, "powder_snow_cauldron", &[("level", "3")]);
    let empty = stack(&state, "bucket", 7);
    let mut seq = 0;
    for (hand, index, other) in [
        (Hand::Main, 3, mc_inventory::OFF_HAND),
        (Hand::Off, mc_inventory::OFF_HAND, 3),
    ] {
        for (full, drained, item) in [
            (s.water, s.air, "water_bucket"),
            (s.lava_levels[0], s.air, "lava_bucket"),
            (snow, cauldron, "powder_snow_bucket"),
        ] {
            let result = stack(&state, item, 1);
            let inventory = &mut state.players.get_mut(&actor).unwrap().inventory;
            inventory.selected = 3;
            inventory.slots.fill(ItemStack::EMPTY);
            inventory.slots[index] = empty.clone();
            inventory.slots[other] = result.clone().with_custom_name("reserved");
            for already_held in [false, true] {
                if already_held {
                    state
                        .players
                        .get_mut(&actor)
                        .unwrap()
                        .inventory
                        .slots
                        .swap(0, other);
                }
                let mut expected = state.players[&actor].inventory.slots.clone();
                if !already_held {
                    expected[0] = result.clone();
                }
                place(&mut state, pos, full);
                seq += 1;
                let input = if full == snow {
                    on(pos, hand, seq)
                } else {
                    ray(hand, seq)
                };
                let (out, changes, _) = run_tick(&mut state, &[input]);
                assert_eq!(at(&state, pos, 0), drained);
                assert_eq!(
                    state.players[&actor].inventory.slots, expected,
                    "{hand:?} {item}"
                );
                assert!(out.changes.entities_spawned.is_empty());
                assert!(changes.iter().any(|(id, updates)| {
                    *id == CONNECTION
                        && updates.contains(&state.players[&actor].inventory_contents())
                }));
            }
        }
    }
}

#[test]
fn bucket_creative_full_inventory_keeps_hand_without_survival_overflow_drop() {
    let (mut state, actor, pos) = setup();
    above(&mut state, actor, pos);
    let stone = stack(&state, "stone", 64);
    let water = state.registry.states.water;
    let filled = stack(&state, "water_bucket", 1);
    for (seq, mode, remaining) in [
        (1, crate::commands::GameMode::Creative, 2),
        (2, crate::commands::GameMode::Survival, 1),
    ] {
        let player = state.players.get_mut(&actor).unwrap();
        player.game_mode = mode;
        player.inventory.slots[..36].fill(stone.clone());
        hold(&mut state, actor, "bucket", 2);
        place(&mut state, pos, water);
        let (out, _, _) = run_tick(&mut state, &[ray(Hand::Main, seq)]);
        assert_eq!(at(&state, pos, 0), state.registry.states.air);
        assert_eq!(held_item(&state, actor), stack(&state, "bucket", remaining));
        let drops = &out.changes.entities_spawned;
        if remaining == 2 {
            assert!(drops.is_empty());
            assert!(!state.players[&actor].inventory.slots.contains(&filled));
        } else {
            assert_eq!(drops.len(), 1);
            let slot = state.entities.slot_of(drops[0]).unwrap();
            assert_eq!(
                state.entities.row(slot).item.as_ref().unwrap().full_stack(),
                filled
            );
        }
    }
}

#[test]
fn bucket_creative_only_cauldron_pours_grant_a_missing_empty_bucket() {
    let (mut state, actor, pos) = setup();
    above(&mut state, actor, pos);
    let full = stack(&state, "water_bucket", 1);
    let empty = stack(&state, "bucket", 1);
    let dry = block(&state, "cauldron", &[]);
    let wet = block(&state, "water_cauldron", &[("level", "3")]);
    let player = state.players.get_mut(&actor).unwrap();
    player.game_mode = crate::commands::GameMode::Creative;
    player.inventory.slots[mc_inventory::OFF_HAND] = full.clone();
    run_tick(&mut state, &[ray(Hand::Off, 1)]);
    assert_eq!(at(&state, pos, 0), state.registry.states.water);
    assert!(!state.players[&actor].inventory.slots.contains(&empty));
    place(&mut state, pos, dry);
    run_tick(&mut state, &[on(pos, Hand::Off, 2)]);
    assert_eq!(at(&state, pos, 0), wet);
    assert_eq!(held_item(&state, actor), empty);
    hold(&mut state, actor, "bucket", 7);
    place(&mut state, pos, dry);
    run_tick(&mut state, &[on(pos, Hand::Off, 3)]);
    let inventory = &state.players[&actor].inventory.slots;
    assert_eq!(inventory[mc_inventory::OFF_HAND], full);
    assert_eq!(inventory[0], stack(&state, "bucket", 7));
    assert!(!inventory.contains(&empty));
    assert_eq!(
        state.players[&actor]
            .statistics
            .get_custom(CustomStat::FillCauldron),
        2
    );
}

#[test]
fn bucket_cauldron_refuses_top_up_replacement_and_repeat_without_payment() {
    let (mut state, actor, pos) = setup();
    above(&mut state, actor, pos);
    for (seq, item, initial) in [
        (
            1,
            "water_bucket",
            block(&state, "water_cauldron", &[("level", "1")]),
        ),
        (
            2,
            "lava_bucket",
            block(&state, "water_cauldron", &[("level", "3")]),
        ),
        (3, "water_bucket", block(&state, "lava_cauldron", &[])),
        (
            4,
            "powder_snow_bucket",
            block(&state, "powder_snow_cauldron", &[("level", "3")]),
        ),
    ] {
        place(&mut state, pos, initial);
        hold(&mut state, actor, item, 1);
        let (out, updates, _) = run_tick(&mut state, &[on(pos, Hand::Main, seq)]);
        assert_eq!(at(&state, pos, 0), initial);
        assert_eq!(held_item(&state, actor), stack(&state, item, 1));
        assert!(out.changes.entities_spawned.is_empty());
        assert!(out.changes.blocks.is_empty());
        assert_eq!(acknowledgements(&updates), [seq]);
        assert!(updates.iter().any(|(_, changes)| changes.contains(
            &PlayerChange::BlockResynced {
                position: pos,
                block: initial
            }
        )
            && changes.contains(&state.players[&actor].inventory_contents())));
    }
    assert_eq!(
        state.players[&actor]
            .statistics
            .get_custom(CustomStat::FillCauldron),
        0
    );
}

#[test]
fn bucket_submerged_cauldron_rejects_lava_and_powder_snow_but_not_water() {
    let (mut state, actor, pos, sensor) = listening_scene();
    let dry = block(&state, "cauldron", &[]);
    let water = state.registry.states.water;
    place(&mut state, pos, dry);
    let above = BlockPos {
        y: pos.y + 1,
        ..pos
    };
    place(&mut state, above, water);
    for (seq, item) in [(1, "lava_bucket"), (2, "powder_snow_bucket")] {
        hold(&mut state, actor, item, 1);
        watch_bucket(&mut state, actor, item, 1, "cauldron");
        let (out, changes, _) = run_tick(&mut state, &[on(pos, Hand::Main, seq)]);
        assert_eq!(at(&state, pos, 0), dry);
        assert_eq!(held_item(&state, actor), stack(&state, item, 1));
        assert_eq!(acknowledgements(&changes), [seq]);
        assert!(out.changes.blocks.is_empty());
        assert!(!changes.iter().flat_map(|(_, updates)| updates).any(|update| {
            matches!(update, PlayerChange::CommandSound { sound, .. } if sound.path().starts_with("item.bucket."))
        }));
        assert!(crate::vibration::pending(&state, sensor).is_none());
        let stats = &state.players[&actor].statistics;
        assert_eq!(stats.get_custom(CustomStat::FillCauldron), 0);
        assert_eq!(
            stats.get(StatType::Used, held_item(&state, actor).item_id),
            0
        );
        awards(&state, actor, &["used", "used_here"]);
    }
    hold(&mut state, actor, "water_bucket", 1);
    run_tick(&mut state, &[on(pos, Hand::Main, 3)]);
    assert!(crate::vibration::pending(&state, sensor).is_some());
    assert_eq!(
        at(&state, pos, 0),
        block(&state, "water_cauldron", &[("level", "3")])
    );
    assert_eq!(held_item(&state, actor), stack(&state, "bucket", 1));
}

const WITNESS: ConnectionId = ConnectionId(2);

fn listening_scene() -> (TickState, EntityId, BlockPos, BlockPos) {
    let (mut state, actor, pos) = setup();
    run_tick(
        &mut state,
        &[PlayerInput::Join {
            connection: WITNESS,
            uuid: uuid::Uuid::from_u128(2),
            name: "witness".into(),
            permission_level: 0,
        }],
    );
    let witness = state.connections.entity_of(WITNESS).unwrap();
    above(&mut state, actor, pos);
    let mut nearby = pos;
    nearby.z += 4;
    above(&mut state, witness, nearby);
    let sensor = BlockPos {
        x: pos.x + 2,
        ..pos
    };
    let id = state
        .registry
        .blocks
        .block(&mc_data::Identifier::parse("minecraft:sculk_sensor").unwrap())
        .unwrap()
        .default
        .0;
    place(&mut state, sensor, id);
    crate::sculk::changed(&mut state, sensor);
    (state, actor, pos, sensor)
}

#[test]
fn bucket_cauldron_checks_water_after_earlier_actor_even_if_the_click_arrived_first() {
    let (mut state, first, pos, _) = listening_scene();
    let second = state.connections.entity_of(WITNESS).unwrap();
    let top = BlockPos {
        y: pos.y + 1,
        ..pos
    };
    above(&mut state, first, top);
    above(
        &mut state,
        second,
        BlockPos {
            x: pos.x - 2,
            ..pos
        },
    );
    let dry = block(&state, "cauldron", &[]);
    let s = state.registry.states;
    let mut sequence = 0;
    for (item, filled, name) in [
        (
            "lava_bucket",
            block(&state, "lava_cauldron", &[]),
            "lava_cauldron",
        ),
        (
            "powder_snow_bucket",
            block(&state, "powder_snow_cauldron", &[("level", "3")]),
            "powder_snow_cauldron",
        ),
    ] {
        for (before, after, tool) in [
            (s.stone, s.air, None),
            (block(&state, "ice", &[]), s.water, None),
            (s.air, s.water, Some("water_bucket")),
            (s.water, s.air, Some("bucket")),
        ] {
            sequence += 1;
            place(&mut state, pos, dry);
            place(&mut state, top, before);
            hold(&mut state, second, item, 1);
            let blocked = after == s.water;
            watch_bucket(
                &mut state,
                second,
                item,
                1,
                if blocked { "cauldron" } else { name },
            );
            let pour = PlayerInput::UseItemOn {
                connection: WITNESS,
                hand: Hand::Main,
                position: pos,
                face: 4,
                cursor: [0.0, 0.5, 0.5],
                sequence,
            };
            let earlier = if let Some(tool) = tool {
                state.players.get_mut(&first).unwrap().game_mode =
                    crate::commands::GameMode::Survival;
                hold(&mut state, first, tool, 1);
                ray(Hand::Main, sequence)
            } else if before != s.stone {
                // Survival ice above a cauldron melts into water. Unlike an
                // earlier bucket, the dig's write is still pending at merge.
                state.players.get_mut(&first).unwrap().game_mode =
                    crate::commands::GameMode::Survival;
                hold(&mut state, first, "stone_pickaxe", 1);
                crate::tick::mining_tests::ready_to_finish(&mut state, CONNECTION, top);
                PlayerInput::Dig {
                    connection: CONNECTION,
                    position: top,
                    action: mc_domain::DigAction::Finish,
                    face: 1,
                    sequence,
                }
            } else {
                state.players.get_mut(&first).unwrap().game_mode =
                    crate::commands::GameMode::Creative;
                PlayerInput::Dig {
                    connection: CONNECTION,
                    position: top,
                    action: mc_domain::DigAction::Start,
                    face: 1,
                    sequence,
                }
            };
            let (_, changes, _) = run_tick(&mut state, &[pour, earlier]);
            assert_eq!(at(&state, top, 0), after, "earlier click #{sequence}");
            assert_eq!(
                at(&state, pos, 0),
                if blocked { dry } else { filled },
                "{item} #{sequence}"
            );
            assert_eq!(
                held_item(&state, second),
                stack(&state, if blocked { item } else { "bucket" }, 1)
            );
            assert!(changes.iter().any(|(id, updates)| *id == WITNESS
                && updates.contains(&PlayerChange::BlockActionsAcked { sequence })));
            awards(&state, second, &["used", "used_here"]);
        }
    }
    assert_eq!(
        state.players[&second]
            .statistics
            .get_custom(CustomStat::FillCauldron),
        4
    );
}

#[test]
fn bucket_cauldron_advances_only_paid_fill_and_stacked_drain_but_not_repeat_pass_or_sneak() {
    let (mut state, actor, pos) = setup();
    above(&mut state, actor, pos);
    let partial = block(&state, "water_cauldron", &[("level", "1")]);
    let full = block(&state, "water_cauldron", &[("level", "3")]);
    place(&mut state, pos, partial);
    hold(&mut state, actor, "bucket", 2);
    watch_bucket(&mut state, actor, "bucket", 2, "water_cauldron");
    run_tick(&mut state, &[on(pos, Hand::Main, 1)]);
    awards(&state, actor, &[]);
    let empty = block(&state, "cauldron", &[]);
    place(&mut state, pos, empty);
    for seq in [2, 3] {
        let water = stack(&state, "water_bucket", 1);
        state.players.get_mut(&actor).unwrap().inventory.slots[mc_inventory::OFF_HAND] = water;
        watch_bucket(&mut state, actor, "water_bucket", 1, "water_cauldron");
        let (out, _, _) = run_tick(&mut state, &[on(pos, Hand::Off, seq)]);
        assert_eq!(at(&state, pos, 0), full);
        assert_eq!(out.changes.blocks.len(), usize::from(seq == 2));
        awards(
            &state,
            actor,
            if seq == 2 {
                &["used", "used_here"]
            } else {
                &[]
            },
        );
    }
    watch_bucket(&mut state, actor, "bucket", 2, "cauldron");
    run_tick(&mut state, &[on(pos, Hand::Main, 4)]);
    assert_eq!(held_item(&state, actor), stack(&state, "bucket", 1));
    awards(&state, actor, &["used", "used_here"]);
    hold(&mut state, actor, "lava_bucket", 1);
    watch_bucket(&mut state, actor, "lava_bucket", 1, "cauldron");
    run_tick(
        &mut state,
        &[
            PlayerInput::Sneak {
                connection: CONNECTION,
                sneaking: true,
            },
            on(pos, Hand::Main, 5),
        ],
    );
    assert_eq!(at(&state, pos, 0), block(&state, "cauldron", &[]));
    assert_eq!(held_item(&state, actor), stack(&state, "lava_bucket", 1));
    awards(&state, actor, &[]);
}

#[test]
fn bucket_ray_awards_placed_for_pours_and_evaporation_and_filled_only_for_pickup() {
    let (mut state, actor, pos) = setup();
    above(&mut state, actor, pos);
    let s = state.registry.states;
    for (seq, item, result, block_name) in [
        (1, "water_bucket", s.water, "water"),
        (2, "water_bucket", s.water, "water"),
        (3, "bucket", s.air, "air"),
        (4, "lava_bucket", s.lava_levels[0], "lava"),
        (5, "water_bucket", s.air, "air"),
    ] {
        if seq == 5 {
            place(&mut state, pos, s.air);
            state.dimension = crate::dimensions::Dimension::Nether;
        }
        if seq == 4 {
            // The second paid bucket is still real water. Recover it before
            // the lava assertion so this test does not exercise hardening.
            let spill = BlockPos {
                x: pos.x + 1,
                ..pos
            };
            above(&mut state, actor, spill);
            hold(&mut state, actor, "bucket", 1);
            run_tick(&mut state, &[ray(Hand::Main, 30)]);
            assert_eq!(held_item(&state, actor), stack(&state, "water_bucket", 1));
            assert_eq!(at(&state, spill, 0), s.air);
            above(&mut state, actor, pos);
            state.players.get_mut(&actor).unwrap().game_mode = crate::commands::GameMode::Creative;
        }
        let tool = stack(&state, item, 1);
        state.players.get_mut(&actor).unwrap().inventory.slots[mc_inventory::OFF_HAND] =
            tool.clone();
        watch_bucket(&mut state, actor, item, 1, block_name);
        let (out, _, _) = run_tick(&mut state, &[ray(Hand::Off, seq)]);
        assert_eq!(at(&state, pos, 0), result);
        if seq == 2 {
            assert_eq!(out.changes.blocks.len(), 1);
            assert_eq!(at(&state, pos, 1), s.water);
            assert_eq!(
                state.players[&actor].inventory.slots[mc_inventory::OFF_HAND],
                stack(&state, "bucket", 1)
            );
        }
        if seq >= 4 {
            assert_eq!(
                state.players[&actor].inventory.slots[mc_inventory::OFF_HAND],
                tool
            );
        }
        if seq == 3 {
            awards(&state, actor, &["filled", "got_water"]);
        } else {
            awards(&state, actor, &["placed", "placed_here"]);
        }
    }
}

#[test]
fn bucket_repeat_on_wet_slab_keeps_the_bucket_only_sneak_pours_above() {
    let (mut state, actor, pos) = setup();
    above(&mut state, actor, pos);
    let wet = block(
        &state,
        "oak_slab",
        &[("type", "bottom"), ("waterlogged", "true")],
    );
    let top = BlockPos {
        y: pos.y + 1,
        ..pos
    };
    place(&mut state, pos, wet);
    let s = state.registry.states;
    for (seq, sneak) in [(1, false), (3, true)] {
        hold(&mut state, actor, "water_bucket", 1);
        watch_bucket(&mut state, actor, "water_bucket", 1, "oak_slab");
        let (out, changes, _) = run_tick(
            &mut state,
            &[
                PlayerInput::Sneak {
                    connection: CONNECTION,
                    sneaking: sneak,
                },
                on(pos, Hand::Main, seq),
                ray(Hand::Main, seq + 1),
            ],
        );
        assert_eq!(acknowledgements(&changes), [seq, seq + 1]);
        assert_eq!(at(&state, pos, 0), wet);
        assert_eq!(at(&state, top, 0), if sneak { s.water } else { s.air });
        assert_eq!(out.changes.blocks.len(), usize::from(sneak));
        assert_eq!(
            held_item(&state, actor),
            stack(&state, if sneak { "bucket" } else { "water_bucket" }, 1)
        );
        assert!(out.changes.entities_spawned.is_empty());
        awards(
            &state,
            actor,
            if sneak {
                &["placed", "placed_here"]
            } else {
                &[]
            },
        );
    }
}

#[test]
fn bucket_pickup_and_pour_reach_active_sculk_and_correct_sound_listeners() {
    let (mut state, actor, pos, sensor) = listening_scene();
    let lava = state.registry.states.lava_levels[0];
    let air = state.registry.states.air;
    let snow = block(&state, "powder_snow_cauldron", &[("level", "3")]);
    let dry = block(&state, "cauldron", &[]);
    for (seq, before, after, item, sound, frequency) in [
        (1, lava, air, "bucket", "item.bucket.fill_lava", 12),
        (2, air, lava, "lava_bucket", "item.bucket.empty_lava", 13),
        (3, snow, dry, "bucket", "item.bucket.fill_powder_snow", 12),
        (
            4,
            dry,
            snow,
            "powder_snow_bucket",
            "item.bucket.empty_powder_snow",
            13,
        ),
    ] {
        place(&mut state, pos, before);
        hold(&mut state, actor, item, 1);
        let cauldron = before == dry || before == snow;
        let player_pos = state.entities.pos(state.entities.slot_of(actor).unwrap());
        let input = if cauldron {
            on(pos, Hand::Main, seq)
        } else {
            ray(Hand::Main, seq)
        };
        let (_, changes, _) = run_tick(&mut state, &[input]);
        assert_eq!(at(&state, pos, 0), after);
        let pending = crate::vibration::pending(&state, sensor).unwrap();
        assert_eq!(pending.vibration.source, (!cauldron).then_some(actor));
        run(&mut state, 3);
        assert_eq!(
            crate::sculk::comparator(&state, sensor),
            Some(frequency),
            "{sound}"
        );
        let (origin, category) = if !cauldron && frequency == 12 {
            (player_pos, 7)
        } else {
            (crate::vibration::centre(pos), 4)
        };
        for id in [CONNECTION, WITNESS] {
            let mut sounds = changes
                .iter()
                .filter(|(conn, _)| *conn == id)
                .flat_map(|(_, changes)| changes)
                .filter_map(|change| match change {
                    PlayerChange::CommandSound {
                        sound,
                        source,
                        position,
                        volume,
                        pitch,
                        ..
                    } if sound.path().starts_with("item.bucket.") => {
                        Some((sound.path(), *source, *position, *volume, *pitch))
                    }
                    _ => None,
                });
            let expected = (sound, category, origin.map(|v| (v * 8.0) as i32), 1.0, 1.0);
            assert_eq!(
                sounds.next(),
                (cauldron || id == WITNESS).then_some(expected)
            );
            assert_eq!(sounds.next(), None);
        }
        // Do not let lava spread during cooldown.
        place(&mut state, pos, air);
        run(&mut state, 40);
    }
    assert_eq!(
        state.players[&actor]
            .statistics
            .get_custom(CustomStat::UseCauldron),
        1
    );
}

#[test]
fn bucket_nether_evaporation_hisses_and_smokes_without_triggering_sculk() {
    let (mut state, actor, pos, sensor) = listening_scene();
    state.dimension = crate::dimensions::Dimension::Nether;
    hold(&mut state, actor, "water_bucket", 1);
    let due = state.world.hydro.atmosphere.step + 1_200;
    let (out, changes, _) = run_tick(&mut state, &[ray(Hand::Main, 1)]);
    assert_eq!(state.world.hydro.vapour.get(due), Some(48_000));
    assert_eq!(held_item(&state, actor), stack(&state, "bucket", 1));
    assert_eq!(at(&state, pos, 0), state.registry.states.air);
    assert!(out.changes.blocks.is_empty());
    run(&mut state, 3);
    assert_eq!(crate::sculk::comparator(&state, sensor), Some(0));
    for id in [CONNECTION, WITNESS] {
        let updates = &changes.iter().find(|(conn, _)| *conn == id).unwrap().1;
        let smoke = PlayerChange::CommandParticle {
            particle_id: 65,
            position: [pos.x as f64, pos.y as f64, pos.z as f64],
            delta: [1.0; 3],
            speed: 0.0,
            count: 8,
            force: false,
            alternative: true,
        };
        assert_eq!(updates.iter().filter(|c| **c == smoke).count(), 1);
        let hiss = updates.iter().filter(|change| {
            matches!(change,
                PlayerChange::CommandSound { sound, source: 4, volume: 0.5, pitch, .. }
                if sound.path() == "block.fire.extinguish" && (1.8..=3.4).contains(pitch)
            )
        });
        assert_eq!(hiss.count(), usize::from(id == WITNESS));
        assert!(!updates.iter().any(|change| {
            matches!(change,
                PlayerChange::CommandSound { sound, .. } if sound.path() == "item.bucket.empty"
            )
        }));
    }
    let dry = block(&state, "cauldron", &[]);
    place(&mut state, pos, dry);
    hold(&mut state, actor, "water_bucket", 1);
    let (_, changes, _) = run_tick(&mut state, &[on(pos, Hand::Main, 2)]);
    run(&mut state, 3);
    assert_eq!(crate::sculk::comparator(&state, sensor), Some(13));
    assert!(
        changes
            .iter()
            .flat_map(|(_, v)| v)
            .all(|change| !matches!(change, PlayerChange::CommandParticle { .. }))
    );
}

#[test]
fn bucket_pair_pours_and_scoops_once_across_tick_boundaries_in_either_hand() {
    let (mut state, actor, pos) = setup();
    let s = state.registry.states;
    let slab = block(
        &state,
        "oak_slab",
        &[("type", "bottom"), ("waterlogged", "false")],
    );
    let wet = block(
        &state,
        "oak_slab",
        &[("type", "bottom"), ("waterlogged", "true")],
    );
    for (dx, dz) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
        state
            .world
            .set_block(pos.x + dx, pos.y, pos.z + dz, s.stone);
    }
    let slot = state.entities.slot_of(actor).unwrap();
    state.entities.set_pos(
        slot,
        [pos.x as f64 + 0.5, pos.y as f64 + 1.0, pos.z as f64 + 0.5],
    );
    let mut sequence = 1;
    for (hand, index) in [(Hand::Main, 3), (Hand::Off, mc_inventory::OFF_HAND)] {
        for (dry, full, item) in [
            (s.air, s.water, "water_bucket"),
            (s.air, s.lava_levels[0], "lava_bucket"),
            (slab, wet, "water_bucket"),
        ] {
            let support = if dry == slab {
                pos
            } else {
                BlockPos { y: Y, ..pos }
            };
            for gap in [0, 1, 3] {
                place(&mut state, pos, dry);
                let filled = crate::crafter::tests::stack(&state, item, 1);
                let empty = crate::crafter::tests::stack(&state, "bucket", 1);
                let inventory = &mut state.players.get_mut(&actor).unwrap().inventory;
                inventory.selected = 3;
                inventory.slots[3] = ItemStack::EMPTY;
                inventory.slots[mc_inventory::OFF_HAND] = ItemStack::EMPTY;
                inventory.slots[index] = filled.clone();
                for (before, after, used, received) in
                    [(dry, full, &filled, &empty), (full, dry, &empty, &filled)]
                {
                    let inventory = state.players[&actor].inventory.slots.clone();
                    let count = |state: &TickState| {
                        state.players[&actor]
                            .statistics
                            .get(StatType::Used, used.item_id)
                    };
                    let prior = count(&state);
                    let inverse = state.players[&actor]
                        .statistics
                        .get(StatType::Used, received.item_id);
                    let inputs = [on(support, hand, sequence), ray(hand, sequence + 1)];
                    if gap > 0 {
                        let (out, changes, _) = run_tick(&mut state, &inputs[..1]);
                        assert_eq!(acknowledgements(&changes), [sequence]);
                        assert!(
                            out.changes.blocks.is_empty(),
                            "UseItemOn alone must not exchange {item}"
                        );
                        assert_eq!(state.players[&actor].inventory.slots, inventory);
                        assert_eq!(count(&state), prior);
                        run(&mut state, gap - 1);
                        assert_eq!(at(&state, pos, 0), before);
                    }
                    let start = usize::from(gap != 0);
                    let (out, changes, _) = run_tick(&mut state, &inputs[start..]);
                    assert_eq!(
                        acknowledgements(&changes),
                        [sequence, sequence + 1][start..]
                    );
                    assert_eq!(out.changes.blocks.len(), 1, "{item}, {hand:?}, +{gap}");
                    assert_eq!(out.changes.blocks[0].position, pos);
                    assert_eq!(out.changes.blocks[0].state, after);
                    assert_eq!(at(&state, pos, 0), after);
                    assert_eq!(count(&state), prior + 1);
                    assert_eq!(
                        state.players[&actor]
                            .statistics
                            .get(StatType::Used, received.item_id),
                        inverse,
                        "the received bucket was not used by the same click"
                    );
                    let mut expected = inventory;
                    expected[index] = received.clone();
                    assert_eq!(state.players[&actor].inventory.slots, expected);
                    sequence += 2;
                }
            }
        }
    }
}

#[test]
fn bucket_pov_owns_the_face_and_a_second_click_can_scoop_in_the_same_batch() {
    let (mut state, actor, pos) = setup();
    let s = state.registry.states;
    let wrong = BlockPos {
        x: pos.x + 1,
        y: Y,
        ..pos
    };
    let slot = state.entities.slot_of(actor).unwrap();
    state
        .entities
        .set_pos(slot, [pos.x as f64 + 0.5, pos.y as f64, pos.z as f64 + 0.5]);
    hold(&mut state, actor, "water_bucket", 1);
    let full = held_item(&state, actor);
    let (_, outbox, _) = run_tick(
        &mut state,
        &[
            on(wrong, Hand::Main, 1),
            ray(Hand::Main, 2),
            on(BlockPos { y: Y, ..pos }, Hand::Main, 3),
            ray(Hand::Main, 4),
        ],
    );
    assert_eq!(acknowledgements(&outbox), [1, 2, 3, 4]);
    let visible: Vec<_> = outbox
        .iter()
        .flat_map(|(_, changes)| changes)
        .filter_map(|change| match change {
            PlayerChange::BlockResynced { position, block } => Some((*position, *block)),
            _ => None,
        })
        .collect();
    assert_eq!(visible, [(pos, s.water), (pos, s.air)]);
    assert_eq!(at(&state, pos, 0), s.air);
    assert_eq!(at(&state, pos, 1), s.air);
    assert_eq!(held_item(&state, actor), full);
}

#[test]
fn bucket_protected_ray_repairs_inventory_and_world_then_accepts_next_click() {
    let (mut state, actor, pos) = setup();
    let slot = state.entities.slot_of(actor).unwrap();
    state
        .entities
        .set_pos(slot, [pos.x as f64 + 0.5, pos.y as f64, pos.z as f64 + 0.5]);
    hold(&mut state, actor, "water_bucket", 1);
    let full = held_item(&state, actor);
    let support = BlockPos { y: Y, ..pos };
    watch_bucket(&mut state, actor, "water_bucket", 1, "water");
    state.spawn_protection = 256;
    state.spawn_operators.insert(uuid::Uuid::nil());
    let (out, changes, _) = run_tick(
        &mut state,
        &[on(support, Hand::Main, 1), ray(Hand::Main, 2)],
    );
    assert!(out.changes.blocks.is_empty());
    assert_eq!(acknowledgements(&changes), [1, 2]);
    let changes = &changes.iter().find(|(id, _)| *id == CONNECTION).unwrap().1;
    let ack = |seq| {
        changes
            .iter()
            .position(|change| {
                matches!(change, PlayerChange::BlockActionsAcked { sequence } if *sequence == seq)
            })
            .unwrap()
    };
    let repair = &changes[ack(1) + 1..ack(2)];
    assert!(repair.contains(&state.players[&actor].inventory_contents()));
    assert!(repair.contains(&PlayerChange::BlockResynced {
        position: pos,
        block: state.registry.states.air
    }));
    assert_eq!(held_item(&state, actor), full);
    assert_eq!(at(&state, pos, 0), state.registry.states.air);
    awards(&state, actor, &[]);
    state.spawn_operators.clear();
    let (_, changes, _) = run_tick(
        &mut state,
        &[on(support, Hand::Main, 3), ray(Hand::Main, 4)],
    );
    assert_eq!(acknowledgements(&changes), [3, 4]);
    assert_eq!(at(&state, pos, 0), state.registry.states.water);
    assert_eq!(
        state
            .registry
            .items
            .name_of(held_item(&state, actor).item_id)
            .unwrap()
            .path(),
        "bucket"
    );
}

#[test]
fn bucket_sneak_pours_above_the_slab_without_waterlogging_it() {
    let (mut state, actor, pos) = setup();
    let slab = block(
        &state,
        "oak_slab",
        &[("type", "bottom"), ("waterlogged", "false")],
    );
    place(&mut state, pos, slab);
    let slot = state.entities.slot_of(actor).unwrap();
    state.entities.set_pos(
        slot,
        [pos.x as f64 + 0.5, pos.y as f64 + 0.5, pos.z as f64 + 0.5],
    );
    hold(&mut state, actor, "water_bucket", 1);
    let (out, changes, _) = run_tick(
        &mut state,
        &[
            PlayerInput::Sneak {
                connection: CONNECTION,
                sneaking: true,
            },
            on(pos, Hand::Main, 1),
            ray(Hand::Main, 2),
        ],
    );
    assert_eq!(acknowledgements(&changes), [1, 2]);
    assert_eq!(at(&state, pos, 0), slab);
    assert_eq!(out.changes.blocks.len(), 1);
    assert_eq!(
        state.world.block_at(pos.x, pos.y + 1, pos.z),
        Some(state.registry.states.water)
    );
    assert_eq!(
        held_item(&state, actor),
        crate::crafter::tests::stack(&state, "bucket", 1)
    );
}

#[test]
fn integrated_three_diagonal_pours_ten_ticks_apart_leave_three_buckets_in_the_basin() {
    let (mut state, actor, centre) = setup();
    let s = state.registry.states;
    for dx in -1..=1 {
        for dz in -1..=1 {
            state
                .world
                .set_block(centre.x + dx, Y, centre.z + dz, s.air);
            state
                .world
                .set_block(centre.x + dx, Y - 1, centre.z + dz, s.stone);
        }
    }
    state.world.fold_overlay();
    let slot = state.entities.slot_of(actor).unwrap();
    state.entities.set_pos(
        slot,
        [centre.x as f64 + 0.5, (Y + 1) as f64, centre.z as f64 - 1.5],
    );
    let empty = crate::crafter::tests::stack(&state, "bucket", 1);
    let filled = crate::crafter::tests::stack(&state, "water_bucket", 1);
    state.players.get_mut(&actor).unwrap().inventory.slots[..3].fill(filled.clone());
    for (index, d) in [1, 0, -1].into_iter().enumerate() {
        let floor = BlockPos {
            x: centre.x + d,
            y: Y - 1,
            z: centre.z + d,
        };
        let (dx, dz) = (f64::from(d), f64::from(d + 2));
        let seq = 1 + index as i32 * 2;
        run_tick(
            &mut state,
            &[
                PlayerInput::SelectSlot {
                    connection: CONNECTION,
                    slot: index as u8,
                },
                on(floor, Hand::Main, seq),
            ],
        );
        let (out, _, _) = run_tick(
            &mut state,
            &[PlayerInput::UseItem {
                connection: CONNECTION,
                hand: Hand::Main,
                yaw: mc_physics::mth::atan2(-dx, dz).to_degrees() as f32,
                pitch: mc_physics::mth::atan2(2.62, (dx * dx + dz * dz).sqrt()).to_degrees() as f32,
                sequence: seq + 1,
            }],
        );
        let mut stock = 0;
        for dx in -1..=1 {
            for dz in -1..=1 {
                let cell = BlockPos {
                    x: centre.x + dx,
                    y: Y,
                    z: centre.z + dz,
                };
                stock += u32::from(
                    crate::fluids::hydro::free(&state, cell, crate::fluids::Fluid::Water).unwrap(),
                );
            }
        }
        assert_eq!(
            stock,
            48_000 * (index as u32 + 1),
            "after pour {}",
            index + 1
        );
        assert!(out.changes.blocks.iter().any(|edit| {
            (edit.position.x - centre.x).abs() <= 1
                && (edit.position.z - centre.z).abs() <= 1
                && edit.position.y == Y
                && s.water_levels.contains(&edit.state)
        }));
        for (i, held) in state.players[&actor].inventory.slots[..3]
            .iter()
            .enumerate()
        {
            assert_eq!(held, if i <= index { &empty } else { &filled });
        }
        run(&mut state, 8);
    }
    run(&mut state, 2);
    let mut total = 0;
    for dx in -1..=1 {
        for dz in -1..=1 {
            let pos = BlockPos {
                x: centre.x + dx,
                y: Y,
                z: centre.z + dz,
            };
            total += u32::from(
                crate::fluids::hydro::free(&state, pos, crate::fluids::Fluid::Water).unwrap(),
            );
        }
    }
    assert_eq!(total, 144_000);
}

#[test]
fn equipped_named_cod_capture_refuses_without_exchange_or_removal() {
    let (mut state, actor, pos) = setup();
    above(&mut state, actor, pos);
    let type_id = state
        .registry
        .entity_types
        .id_of(&mc_data::Identifier::parse("minecraft:cod").unwrap())
        .unwrap();
    let cod = state.spawn_mob(
        type_id,
        [
            f64::from(pos.x) + 1.5,
            f64::from(pos.y) + 1.0,
            f64::from(pos.z) + 0.5,
        ],
        1.5,
    );
    let slot = state.entities.slot_of(cod).unwrap();
    let name = stack(&state, "water_bucket", 1)
        .with_custom_name("River")
        .custom_name_value();
    std::sync::Arc::make_mut(&mut state.entities.row_mut(slot).appearance).custom_name =
        name.clone();
    let mut changes = crate::boundary::ChangeSet::default();
    crate::command_console::execute(
        &mut state,
        crate::command_console::CONNECTION,
        "item replace entity @e[type=minecraft:cod] weapon.mainhand with minecraft:stone 3",
        4,
        &mut changes,
    );
    let equipped = stack(&state, "stone", 3);
    assert_eq!(
        state.entities.row(slot).appearance.equipment[0],
        Some(equipped.clone())
    );
    hold(&mut state, actor, "water_bucket", 1);
    let inventory_before = state.players[&actor].inventory.slots.clone();
    let (out, _, _) = run_tick(
        &mut state,
        &[PlayerInput::InteractEntity {
            connection: CONNECTION,
            target: cod,
            hand: Hand::Main,
            location: [0.0; 3],
        }],
    );
    assert!(!out.changes.entities_removed.contains(&cod));
    let row = state
        .entities
        .row(state.entities.slot_of(cod).expect("equipped cod survived"));
    assert_eq!(row.appearance.equipment[0], Some(equipped));
    assert_eq!(row.appearance.custom_name, name);
    assert_eq!(row.health, 1.5);
    assert_eq!(state.players[&actor].inventory.slots, inventory_before);
    assert_eq!(held_item(&state, actor), stack(&state, "water_bucket", 1));
}

#[test]
fn bucket_keeps_the_bucket_when_a_container_cannot_accept_water() {
    let (mut state, actor, pos) = setup();
    above(&mut state, actor, pos);
    let s = state.registry.states;
    let double = block(
        &state,
        "oak_slab",
        &[("type", "double"), ("waterlogged", "false")],
    );
    let top = BlockPos {
        y: pos.y + 1,
        ..pos
    };
    place(&mut state, pos, double);
    hold(&mut state, actor, "water_bucket", 1);
    let (out, changes, _) = run_tick(&mut state, &[ray(Hand::Main, 1)]);
    assert!(out.changes.blocks.is_empty());
    assert_eq!(at(&state, pos, 0), double);
    assert_eq!(at(&state, top, 0), s.air);
    assert_eq!(held_item(&state, actor), stack(&state, "water_bucket", 1));
    assert_eq!(acknowledgements(&changes), [1]);
    assert!(changes.iter().any(|(id, updates)| {
        *id == CONNECTION && updates.contains(&state.players[&actor].inventory_contents())
    }));
    hold(&mut state, actor, "water_bucket", 1);
    let (out, changes, _) = run_tick(
        &mut state,
        &[
            PlayerInput::Sneak {
                connection: CONNECTION,
                sneaking: true,
            },
            ray(Hand::Main, 3),
        ],
    );
    assert_eq!(out.changes.blocks.len(), 1);
    assert_eq!(at(&state, pos, 0), double);
    assert_eq!(at(&state, top, 0), s.water);
    assert_eq!(held_item(&state, actor), stack(&state, "bucket", 1));
    assert_eq!(acknowledgements(&changes), [3]);
}
