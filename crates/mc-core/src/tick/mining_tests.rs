use super::*;
use crate::crafter::tests::{block, fixture};

const CONNECTION: ConnectionId = ConnectionId(1);
const POS: BlockPos = BlockPos { x: 8, y: 201, z: 8 };

fn setup(name: &str) -> (TickState, EntityId, u32) {
    let (mut state, actor) = fixture(None);
    state.players.get_mut(&actor).unwrap().game_mode = crate::commands::GameMode::Survival;
    state.players.get_mut(&actor).unwrap().awaiting_teleport = None;
    let current = block(&state, name, &[]);
    // Ice support uses vanilla's block tag; the bootstrap fixture intentionally
    // contains only a small client-required subset of tags.
    let mut registry = if name == "ice" {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/vanilla");
        crate::registry::CoreRegistry::load(Some(&root)).unwrap()
    } else {
        crate::registry::CoreRegistry::load(None).unwrap()
    };
    let mut hardness = Vec::new();
    // Real vanilla hardness, independently supplied rather than bootstrap defaults.
    for (name, speed) in [
        ("stone", 1.5),
        ("grass_block", 0.6),
        ("obsidian", 50.0),
        ("bedrock", -1.0),
        ("torch", 0.0),
        ("ice", 0.5),
    ] {
        let id = block(&state, name, &[]);
        if hardness.len() <= id as usize {
            hardness.resize(id as usize + 1, -1.0);
        }
        hardness[id as usize] = speed;
    }
    let correct_tool = vec![false; hardness.len()];
    registry.mining =
        mc_data::block_mining::BlockMiningTable::from_arrays("fixture", hardness, correct_tool);
    state.registry = std::sync::Arc::new(registry);
    state.world.set_block(POS.x, POS.y, POS.z, current);
    state.world.fold_overlay();
    (state, actor, current)
}

fn input(action: DigAction) -> PlayerInput {
    PlayerInput::Dig {
        connection: CONNECTION,
        position: POS,
        action,
        face: 3,
        sequence: 1,
    }
}

fn direct(state: &mut TickState, action: DigAction) -> (Vec<Intent>, ChangeSet) {
    let mut intents = Vec::new();
    let mut changes = ChangeSet::default();
    input::interact::dig(
        state,
        (&CONNECTION, &POS, &action, &3, &1),
        &mut intents,
        &mut changes,
    );
    (intents, changes)
}

#[test]
fn survival_finish_without_start_never_plans_a_break() {
    for name in ["stone", "obsidian", "bedrock"] {
        let (mut state, actor, _) = setup(name);
        assert!(
            plan_client_build(&state, actor, &input(DigAction::Finish)).is_none(),
            "hook planner accepted {name}"
        );
        assert!(
            direct(&mut state, DigAction::Finish).0.is_empty(),
            "direct accepted {name}"
        );
    }
}

#[test]
fn survival_start_then_immediate_finish_never_plans_a_break() {
    for name in ["stone", "obsidian", "bedrock"] {
        let (mut state, actor, _) = setup(name);
        assert!(direct(&mut state, DigAction::Start).0.is_empty());
        assert!(
            plan_client_build(&state, actor, &input(DigAction::Finish)).is_none(),
            "hook planner accepted early {name}"
        );
        assert!(
            direct(&mut state, DigAction::Finish).0.is_empty(),
            "direct accepted early {name}"
        );
    }
}

/// Other domain tests exercise the finish transaction, not its elapsed input
/// ticks. Prime it through the real mining owner, without running unrelated AI.
pub(crate) fn ready_to_finish(state: &mut TickState, connection: ConnectionId, position: BlockPos) {
    let actor = state.connections.entity_of(connection).unwrap();
    if state.players[&actor].creative() {
        return;
    }
    let current = state
        .world
        .block_at(position.x, position.y, position.z)
        .unwrap();
    if state.registry.mining.destroy_speed(current).is_none() {
        std::sync::Arc::make_mut(&mut state.registry).mining = mc_data::block_mining::load(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../data/vanilla/reports/block_mining.json"),
        )
        .unwrap();
    }
    assert!(
        crate::effects::mining_progress(state, actor, current) > 0.0,
        "fixture must be mineable"
    );
    mining::start(state, actor, position, current, 3);
    for _ in 0..100_000 {
        if mining::allows(state, actor, position, current, DigAction::Finish) {
            return;
        }
        state.tick += 1;
        mining::advance(state, |_| {});
    }
    panic!("fixture mining did not finish");
}

#[test]
fn mining_server_ticks_admit_finish_and_commit_consumes_progress() {
    let (mut state, actor, stone) = setup("stone");
    run_tick(&mut state, &[input(DigAction::Start)]);
    assert_eq!(state.world.block_at(POS.x, POS.y, POS.z), Some(stone));
    for _ in 0..45 {
        run_tick(&mut state, &[]);
    }
    assert!(plan_client_build(&state, actor, &input(DigAction::Finish)).is_some());
    run_tick(&mut state, &[input(DigAction::Finish)]);
    assert_eq!(
        state.world.block_at(POS.x, POS.y, POS.z),
        Some(state.registry.states.air)
    );
    assert!(state.players[&actor].dig_progress.is_none());
}

fn enchanted(state: &TickState, item: &str, enchant: &str, level: i32) -> mc_data::ItemStack {
    let mut stack = crate::crafter::tests::stack(state, item, 1);
    stack.enchantments.push(mc_data::ItemEnchantment {
        id: mc_data::Identifier::parse(format!("minecraft:{enchant}")).unwrap(),
        level,
    });
    stack
}

/// Dig the setup stone through real Start/Finish packets; returns empty
/// ticks between Start and the tick Finish became admissible, and proves the
/// block really changed to air.
fn dig_until_break(state: &mut TickState, actor: EntityId, max_ticks: u64) -> Option<u64> {
    run_tick(state, &[input(DigAction::Start)]);
    for tick in 1..=max_ticks {
        run_tick(state, &[]);
        if plan_client_build(state, actor, &input(DigAction::Finish)).is_some() {
            run_tick(state, &[input(DigAction::Finish)]);
            assert_eq!(
                state.world.block_at(POS.x, POS.y, POS.z),
                Some(state.registry.states.air),
                "Finish at tick {tick} must really break the block"
            );
            return Some(tick);
        }
    }
    None
}

fn set_pose(state: &mut TickState, actor: EntityId, pose: u8) {
    let slot = state.entities.slot_of(actor).unwrap();
    std::sync::Arc::make_mut(&mut state.entities.row_mut(slot).appearance).pose = pose;
}

#[test]
fn mining_efficiency_pickaxe_and_pose_eye_water_aqua_affinity_break_real_block() {
    // Identical diamond pickaxes, dry and standing: Efficiency V must break
    // the same stone in well under half the ticks of the plain pickaxe.
    let (mut state, actor, _) = setup("stone");
    let pick = crate::crafter::tests::stack(&state, "diamond_pickaxe", 1);
    state.players.get_mut(&actor).unwrap().inventory.slots[0] = pick;
    let plain = dig_until_break(&mut state, actor, 200).expect("plain pickaxe breaks stone");

    let (mut state, actor, _) = setup("stone");
    let pick = enchanted(&state, "diamond_pickaxe", "efficiency", 5);
    state.players.get_mut(&actor).unwrap().inventory.slots[0] = pick;
    let efficient =
        dig_until_break(&mut state, actor, 200).expect("Efficiency V pickaxe breaks stone");
    assert!(
        efficient * 2 < plain,
        "Efficiency V ({efficient}) must be far faster than plain ({plain})"
    );

    // Pose eye in water: fall-flying pose (eye 0.4) with feet at y=201 puts
    // the vanilla eye in the water block at y=201, while the standing eye
    // (+1.62) would look at air at y=202. Deep enough only at the feet.
    let leg = |helmet_slot: Option<usize>| -> u64 {
        let (mut state, actor, _) = setup("stone");
        let pick = crate::crafter::tests::stack(&state, "diamond_pickaxe", 1);
        let aqua_item = helmet_slot.map(|slot| {
            // `slot` 39 is the head slot; 38 (chest) is the wrong-slot control.
            let item = if slot == 39 {
                "diamond_helmet"
            } else {
                "diamond_chestplate"
            };
            enchanted(&state, item, "aqua_affinity", 1)
        });
        {
            let player = state.players.get_mut(&actor).unwrap();
            player.inventory.slots[0] = pick;
            if let (Some(slot), Some(item)) = (helmet_slot, aqua_item) {
                player.inventory.slots[slot] = item;
            }
        }
        set_pose(&mut state, actor, 1);
        let slot = state.entities.slot_of(actor).unwrap();
        state.entities.set_ground(slot, true);
        state
            .world
            .set_block(8, 201, 10, state.registry.states.water);
        state.world.fold_overlay();
        dig_until_break(&mut state, actor, 600).expect("pose-eye water dig finishes")
    };
    let submerged = leg(None);
    let aqua = leg(Some(39));
    let wrong_slot = leg(Some(38));
    assert!(
        submerged > plain * 3,
        "eyes in water by pose must slow mining ~5x (submerged {submerged} vs plain {plain})"
    );
    assert!(
        aqua * 2 < submerged && aqua <= plain * 2,
        "Aqua Affinity on the head must cancel the water penalty (aqua {aqua}, submerged {submerged}, plain {plain})"
    );
    assert!(
        wrong_slot > aqua * 3,
        "Aqua Affinity in the wrong (chest) slot must not count (wrong {wrong_slot} vs aqua {aqua})"
    );
}

#[test]
fn observer_sees_cracks_stop_on_abort_and_finish_with_their_own_effects() {
    let (mut state, actor, stone) = setup("stone");
    let connection = ConnectionId(2);
    run_tick(
        &mut state,
        &[PlayerInput::Join {
            connection,
            uuid: uuid::Uuid::new_v4(),
            name: "witness".into(),
            permission_level: 0,
        }],
    );
    let observer = state.connections.entity_of(connection).unwrap();
    let slot = state.entities.slot_of(observer).unwrap();
    state.entities.set_pos(slot, [10.5, 201.0, 9.5]);
    let collect = |state: &mut TickState,
                   inputs: &[PlayerInput],
                   traffic: &mut Vec<_>,
                   effects: &mut Vec<_>| {
        let (output, delivered, _) = run_tick(state, inputs);
        for (recipient, changes) in delivered {
            traffic.extend(changes.into_iter().map(|change| (recipient, change)));
        }
        effects.extend_from_slice(&output.changes.mining_effects);
    };
    fn delivered(
        traffic: &[(ConnectionId, PlayerChange)],
        recipient: ConnectionId,
    ) -> impl Iterator<Item = &PlayerChange> {
        traffic
            .iter()
            .filter_map(move |(id, change)| (*id == recipient).then_some(change))
    }
    let mut traffic = Vec::new();
    let mut effects = Vec::new();
    collect(
        &mut state,
        &[input(DigAction::Start)],
        &mut traffic,
        &mut effects,
    );
    for _ in 0..9 {
        collect(&mut state, &[], &mut traffic, &mut effects);
    }
    collect(
        &mut state,
        &[PlayerInput::ChangeDigFace {
            connection: CONNECTION,
            position: POS,
            face: 4,
        }],
        &mut traffic,
        &mut effects,
    );
    for _ in 0..4 {
        collect(&mut state, &[], &mut traffic, &mut effects);
    }
    collect(
        &mut state,
        &[input(DigAction::Cancel)],
        &mut traffic,
        &mut effects,
    );
    assert_eq!(state.world.block_at(POS.x, POS.y, POS.z), Some(stone));
    let stages: Vec<_> = delivered(&traffic, connection)
        .filter_map(|change| match change {
            PlayerChange::DigCrack {
                breaker,
                position,
                stage,
            } if *breaker == actor && *position == POS => Some(*stage),
            _ => None,
        })
        .collect();
    assert!(matches!(stages.as_slice(), [0, 1, .., 255]), "{stages:?}");
    let impacts: Vec<_> = effects
        .iter()
        .filter(|effect| effect.position == POS && effect.except.is_none())
        .map(|effect| (effect.event, effect.data))
        .collect();
    assert!(impacts.contains(&(2019, 3)), "{effects:?}");
    assert!(impacts.contains(&(2020, 4)), "{effects:?}");
    assert!(effects.iter().all(|effect| effect.event != 2001));
    assert!(
        !delivered(&traffic, CONNECTION)
            .any(|event| matches!(event, PlayerChange::DigCrack { .. }))
    );

    traffic.clear();
    effects.clear();
    collect(
        &mut state,
        &[input(DigAction::Start)],
        &mut traffic,
        &mut effects,
    );
    for _ in 0..45 {
        collect(&mut state, &[], &mut traffic, &mut effects);
    }
    collect(
        &mut state,
        &[input(DigAction::Finish)],
        &mut traffic,
        &mut effects,
    );
    assert_eq!(
        state.world.block_at(POS.x, POS.y, POS.z),
        Some(state.registry.states.air)
    );
    assert!(delivered(&traffic, connection).any(|event| matches!(
        event, PlayerChange::DigCrack { position, stage: 255, .. } if *position == POS
    )));
    let breaks: Vec<_> = effects
        .iter()
        .filter(|effect| effect.event == 2001)
        .collect();
    assert_eq!(breaks.len(), 1);
    assert_eq!(breaks[0].position, POS);
    assert_eq!(breaks[0].data, stone as i32);
    assert_eq!(breaks[0].except, Some(actor));
    assert!(!traffic.iter().any(|(_, change)| matches!(
        change, PlayerChange::LocalLevelEvent { position, event: 2001 | 2019 | 2020, .. }
        if *position == POS
    )));
}

#[test]
fn observer_cracks_only_show_the_published_target() {
    let (mut state, actor, stone) = setup("stone");
    let other = BlockPos {
        x: POS.x + 1,
        ..POS
    };
    state.world.set_block(other.x, other.y, other.z, stone);
    state.world.fold_overlay();
    let observer = ConnectionId(2);
    run_tick(
        &mut state,
        &[PlayerInput::Join {
            connection: observer,
            uuid: uuid::Uuid::new_v4(),
            name: "witness".into(),
            permission_level: 0,
        }],
    );
    let witness = state.connections.entity_of(observer).unwrap();
    let slot = state.entities.slot_of(witness).unwrap();
    state.entities.set_pos(slot, [10.5, 201.0, 9.5]);
    let start = |position, sequence| PlayerInput::Dig {
        connection: CONNECTION,
        position,
        action: DigAction::Start,
        face: 3,
        sequence,
    };
    let mut observe = |inputs: &[PlayerInput]| {
        run_tick(&mut state, inputs)
            .1
            .into_iter()
            .filter(|(connection, _)| *connection == observer)
            .flat_map(|(_, changes)| changes)
            .filter_map(|change| match change {
                PlayerChange::DigCrack {
                    breaker,
                    position,
                    stage,
                } if breaker == actor => Some((position, stage)),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(observe(&[start(POS, 1)]), [(POS, 0)]);
    assert!(observe(&[start(other, 2), start(POS, 3)]).is_empty());
    assert_eq!(observe(&[start(other, 4)]), [(POS, 255), (other, 0)]);
    assert_eq!(
        observe(&[PlayerInput::Leave {
            connection: CONNECTION
        }]),
        [(other, 255)]
    );
}

#[test]
fn legacy_swing_keeps_attack_charge_while_punch_still_resets_it() {
    use crate::boundary::EntityEvent;
    use mc_domain::{Hand, SwingKind};

    let (mut state, actor, _) = setup("stone");
    let spear = crate::crafter::tests::stack(&state, "wooden_spear", 1);
    state.players.get_mut(&actor).unwrap().inventory.slots[0] = spear;
    state.tick = 20;
    state.last_swing.insert(actor, 7);

    let (output, _, _) = run_tick(
        &mut state,
        &[Hand::Main, Hand::Off].map(|hand| PlayerInput::LegacySwing {
            connection: CONNECTION,
            hand,
        }),
    );
    let swings: Vec<_> = output
        .changes
        .entity_events
        .iter()
        .filter_map(|event| match *event {
            EntityEvent::PredictedSwing {
                entity,
                hand,
                animation,
                duration_ticks,
            } if entity == actor => Some((hand, animation, duration_ticks)),
            _ => None,
        })
        .collect();
    assert_eq!(
        swings,
        [
            (Hand::Main, SwingKind::Stab, 13),
            (Hand::Off, SwingKind::Whack, 6)
        ]
    );
    assert_eq!(
        state.last_swing[&actor], 7,
        "a legacy swing reset attack charge"
    );

    // Punch resets charge even while the preceding visual is still playing.
    let (output, _, _) = run_tick(
        &mut state,
        &[PlayerInput::Punch {
            connection: CONNECTION,
        }],
    );
    assert!(
        state.last_swing[&actor] >= 20,
        "canonical Punch did not reset attack charge"
    );
    assert!(!output.changes.entity_events.iter().any(|event| {
        matches!(event, EntityEvent::PredictedSwing { entity, .. } if *entity == actor)
    }));
}

#[test]
fn canonical_punch_uses_the_equipped_animation_and_stack_patch() {
    use mc_domain::SwingKind::{None as NoAnimation, Stab, Whack};
    use mc_nbt::Tag;

    let (mut state, actor, _) = setup("stone");
    let spear = crate::crafter::tests::stack(&state, "wooden_spear", 1);
    let mut custom = spear.clone();
    let mut bytes = Vec::new();
    mc_nbt::write_network_value(
        &mut bytes,
        &Tag::Compound(vec![
            ("type".into(), Tag::String("none".into())),
            ("duration".into(), Tag::Int(9)),
        ]),
    )
    .unwrap();
    custom
        .extended_mut()
        .preserved_components
        .push(mc_data::item_stack::PreservedItemComponent {
            name: "minecraft:attack_animation".into(),
            value: bytes,
            baseline: None,
        });
    let mut removed = spear.clone();
    removed
        .extended_mut()
        .preserved_components
        .push(mc_data::item_stack::PreservedItemComponent {
            name: "!minecraft:attack_animation".into(),
            value: Vec::new(),
            baseline: None,
        });
    for (held, expected) in [
        (spear, (Stab, 13)),
        (custom, (NoAnimation, 9)),
        (removed, (Whack, 6)),
    ] {
        state.players.get_mut(&actor).unwrap().inventory.slots[0] = held;
        let (output, _, _) = run_tick(
            &mut state,
            &[PlayerInput::Punch {
                connection: CONNECTION,
            }],
        );
        assert!(output.changes.entity_events.contains(
            &crate::boundary::EntityEvent::PredictedSwing {
                entity: actor,
                hand: mc_domain::Hand::Main,
                animation: expected.0,
                duration_ticks: expected.1,
            }
        ));
        for _ in 0..7 {
            run_tick(&mut state, &[]);
        }
    }
}

#[test]
fn mining_bedrock_and_missing_hardness_stay_unbreakable_after_server_ticks() {
    for name in ["bedrock", "chest"] {
        let (mut state, actor, current) = setup(name);
        if name == "chest" {
            std::sync::Arc::make_mut(&mut state.registry).mining = Default::default();
        }
        direct(&mut state, DigAction::Start);
        for _ in 0..200 {
            state.tick += 1;
            mining::advance(&mut state, |_| {});
        }
        assert!(plan_client_build(&state, actor, &input(DigAction::Finish)).is_none());
        let (intents, correction) = direct(&mut state, DigAction::Finish);
        assert!(intents.is_empty());
        assert_eq!(
            correction.blocks,
            vec![crate::boundary::BlockChange {
                position: POS,
                state: current
            }]
        );
    }
}

#[test]
fn mining_cancel_replacement_reach_teleport_and_packet_spam_invalidate_credit() {
    for invalidation in ["cancel", "replacement", "reach", "teleport", "spam"] {
        let (mut state, actor, _) = setup("stone");
        direct(&mut state, DigAction::Start);
        for _ in 0..50 {
            if invalidation == "spam" {
                direct(&mut state, DigAction::Start);
            } else {
                state.tick += 1;
                mining::advance(&mut state, |_| {});
            }
        }
        match invalidation {
            "cancel" => {
                direct(&mut state, DigAction::Cancel);
            }
            "replacement" => {
                let obsidian = block(&state, "obsidian", &[]);
                state.world.set_block(POS.x, POS.y, POS.z, obsidian);
            }
            "reach" => {
                let slot = state.entities.slot_of(actor).unwrap();
                state.entities.set_pos(slot, [100.0, 201.0, 100.0]);
                mining::advance(&mut state, |_| {});
                state.entities.set_pos(slot, [8.5, 201.0, 10.5]);
            }
            "teleport" => {
                let player = state.players.get_mut(&actor).unwrap();
                player.begin_teleport();
                player.awaiting_teleport = None;
            }
            "spam" => {}
            _ => unreachable!(),
        }
        if invalidation != "spam" {
            assert!(
                client_build_refused(&state, actor, &input(DigAction::Finish)),
                "{invalidation}"
            );
        }
        assert!(!mining::allows(
            &state,
            actor,
            POS,
            state.world.block_at(POS.x, POS.y, POS.z).unwrap(),
            DigAction::Finish
        ));
        assert!(
            direct(&mut state, DigAction::Finish).0.is_empty(),
            "{invalidation}"
        );
    }
}

#[test]
fn mining_creative_and_zero_hardness_start_remain_instant() {
    let (mut state, actor, _) = setup("bedrock");
    state.players.get_mut(&actor).unwrap().game_mode = crate::commands::GameMode::Creative;
    assert!(plan_client_build(&state, actor, &input(DigAction::Start)).is_some());
    assert_eq!(direct(&mut state, DigAction::Start).0.len(), 1);
    let (mut state, actor, _) = setup("torch");
    assert!(plan_client_build(&state, actor, &input(DigAction::Start)).is_some());
    assert_eq!(direct(&mut state, DigAction::Start).0.len(), 1);
}

#[test]
fn mining_finish_packet_burst_and_tool_switch_do_not_credit_unelapsed_ticks() {
    let (mut state, actor, stone) = setup("stone");
    direct(&mut state, DigAction::Start);
    let mut pick = crate::crafter::tests::stack(&state, "diamond_pickaxe", 1);
    pick.enchantments.push(mc_data::ItemEnchantment {
        id: mc_data::Identifier::parse("minecraft:efficiency").unwrap(),
        level: 5,
    });
    state.players.get_mut(&actor).unwrap().inventory.slots[0] = pick;
    for _ in 0..100 {
        assert!(direct(&mut state, DigAction::Finish).0.is_empty());
        mining::advance(&mut state, |_| {});
    }
    assert!(!mining::allows(
        &state,
        actor,
        POS,
        stone,
        DigAction::Finish
    ));
    let other = BlockPos {
        x: POS.x + 1,
        ..POS
    };
    ready_to_finish(&mut state, CONNECTION, POS);
    state.world.set_block(other.x, other.y, other.z, stone);
    assert!(!mining::allows(
        &state,
        actor,
        other,
        stone,
        DigAction::Finish
    ));
}

#[test]
fn mining_early_finish_completes_without_another_packet() {
    let (mut state, _, stone) = setup("stone");
    run_tick(
        &mut state,
        &[input(DigAction::Start), input(DigAction::Finish)],
    );
    assert_eq!(state.world.block_at(POS.x, POS.y, POS.z), Some(stone));
    for _ in 0..45 {
        run_tick(&mut state, &[]);
    }
    assert_eq!(
        state.world.block_at(POS.x, POS.y, POS.z),
        Some(state.registry.states.air),
        "an early Finish must remain pending until server progress catches up"
    );
}

#[test]
fn mining_committed_break_preserves_newer_target_in_same_batch() {
    let (mut state, actor, stone) = setup("stone");
    let other = BlockPos {
        x: POS.x + 1,
        ..POS
    };
    state.world.set_block(other.x, other.y, other.z, stone);
    state.world.fold_overlay();
    ready_to_finish(&mut state, CONNECTION, POS);
    run_tick(
        &mut state,
        &[
            input(DigAction::Finish),
            PlayerInput::Dig {
                connection: CONNECTION,
                position: other,
                action: DigAction::Start,
                face: 3,
                sequence: 2,
            },
        ],
    );
    assert_eq!(
        state.world.block_at(POS.x, POS.y, POS.z),
        Some(state.registry.states.air)
    );
    assert!(
        state.players[&actor].dig_progress.is_some(),
        "break A consumed Start B"
    );
    for _ in 0..45 {
        run_tick(&mut state, &[]);
    }
    run_tick(
        &mut state,
        &[PlayerInput::Dig {
            connection: CONNECTION,
            position: other,
            action: DigAction::Finish,
            face: 3,
            sequence: 3,
        }],
    );
    assert_eq!(
        state.world.block_at(other.x, other.y, other.z),
        Some(state.registry.states.air)
    );
}

#[test]
fn mining_delayed_finish_survives_new_start_and_waits_for_full_progress() {
    let (mut state, actor, stone) = setup("stone");
    let other = BlockPos {
        x: POS.x + 1,
        ..POS
    };
    state.world.set_block(other.x, other.y, other.z, stone);
    state.world.fold_overlay();
    run_tick(
        &mut state,
        &[
            input(DigAction::Start),
            input(DigAction::Finish),
            PlayerInput::Dig {
                connection: CONNECTION,
                position: other,
                action: DigAction::Start,
                face: 3,
                sequence: 2,
            },
        ],
    );
    for _ in 0..32 {
        run_tick(&mut state, &[]);
    }
    assert!(mining::allows(&state, actor, POS, stone, DigAction::Finish));
    assert_eq!(
        state.world.block_at(POS.x, POS.y, POS.z),
        Some(stone),
        "delayed destruction must wait beyond the immediate 70% threshold"
    );
    for _ in 0..15 {
        run_tick(&mut state, &[]);
    }
    assert_eq!(
        state.world.block_at(POS.x, POS.y, POS.z),
        Some(state.registry.states.air)
    );
    assert!(
        state.players[&actor].dig_progress.is_some(),
        "delayed A consumed Start B"
    );
    run_tick(
        &mut state,
        &[PlayerInput::Dig {
            connection: CONNECTION,
            position: other,
            action: DigAction::Finish,
            face: 3,
            sequence: 3,
        }],
    );
    assert_eq!(
        state.world.block_at(other.x, other.y, other.z),
        Some(state.registry.states.air)
    );
    assert!(state.players[&actor].delayed_dig.is_none());
}

#[test]
fn mining_delayed_finish_aborts_on_cancel_replacement_reach_and_teleport() {
    for invalidation in ["cancel", "replacement", "reach", "teleport"] {
        let (mut state, actor, stone) = setup("stone");
        run_tick(
            &mut state,
            &[input(DigAction::Start), input(DigAction::Finish)],
        );
        assert!(state.players[&actor].delayed_dig.is_some());
        match invalidation {
            "cancel" => {
                run_tick(&mut state, &[input(DigAction::Cancel)]);
            }
            "replacement" => {
                let obsidian = block(&state, "obsidian", &[]);
                state.world.set_block(POS.x, POS.y, POS.z, obsidian);
                mining::advance(&mut state, |_| {});
                state.world.set_block(POS.x, POS.y, POS.z, stone);
            }
            "reach" => {
                let slot = state.entities.slot_of(actor).unwrap();
                state.entities.set_pos(slot, [100.0, 201.0, 100.0]);
                mining::advance(&mut state, |_| {});
                state.entities.set_pos(slot, [8.5, 201.0, 10.5]);
            }
            "teleport" => {
                state.players.get_mut(&actor).unwrap().begin_teleport();
            }
            _ => unreachable!(),
        }
        for _ in 0..50 {
            run_tick(&mut state, &[]);
        }
        assert_eq!(
            state.world.block_at(POS.x, POS.y, POS.z),
            Some(stone),
            "{invalidation}"
        );
        assert!(state.players[&actor].delayed_dig.is_none());
    }
}

#[test]
fn mining_grounded_rotation_status_and_level_move_keep_vanilla_hand_rate() {
    for packet in ["rotation", "status", "position"] {
        let (mut state, actor, grass) = setup("grass_block");
        let stone = block(&state, "stone", &[]);
        let slot = state.entities.slot_of(actor).unwrap();
        state.entities.set_pos(slot, [8.5, 201.0, 10.5]);
        state.entities.set_ground(slot, false);
        state.world.set_block(8, 200, 10, stone);
        state.world.fold_overlay();
        let movement = match packet {
            "rotation" => PlayerInput::MoveRotation {
                connection: CONNECTION,
                yaw: 10.0,
                pitch: 20.0,
                on_ground: true,
            },
            "status" => PlayerInput::MoveStatus {
                connection: CONNECTION,
                on_ground: true,
            },
            "position" => PlayerInput::Move {
                connection: CONNECTION,
                position: [8.75, 201.0, 10.5],
                yaw: 10.0,
                pitch: 20.0,
                on_ground: true,
            },
            _ => unreachable!(),
        };
        run_tick(&mut state, &[movement, input(DigAction::Start)]);
        let rate = crate::effects::mining_progress(&state, actor, grass);
        assert!(
            state.entities.ground(slot),
            "{packet}: on_ground=false, rate={rate}"
        );
        assert!(
            (rate - 1.0 / 18.0).abs() < 0.000001,
            "{packet}: rate={rate}"
        );
        for _ in 0..17 {
            run_tick(&mut state, &[]);
        }
        run_tick(&mut state, &[input(DigAction::Finish)]);
        assert_eq!(
            state.world.block_at(POS.x, POS.y, POS.z),
            Some(state.registry.states.air)
        );
    }
}

#[test]
fn mining_airborne_ground_claim_does_not_remove_hand_rate_penalty() {
    let (mut state, actor, grass) = setup("grass_block");
    let slot = state.entities.slot_of(actor).unwrap();
    state.entities.set_pos(slot, [8.5, 203.0, 10.5]);
    state.entities.set_ground(slot, false);
    run_tick(
        &mut state,
        &[PlayerInput::MoveStatus {
            connection: CONNECTION,
            on_ground: true,
        }],
    );
    assert!(!state.entities.ground(slot));
    assert!((crate::effects::mining_progress(&state, actor, grass) - 1.0 / 90.0).abs() < 0.000001);
}

#[test]
fn zero_hardness_break_does_not_damage_tool() {
    let (mut state, actor, _) = setup("torch");
    let pickaxe = state
        .registry
        .items
        .id_of(&mc_data::Identifier::parse("minecraft:stone_pickaxe").unwrap())
        .unwrap();
    state.players.get_mut(&actor).unwrap().inventory.slots[0] = mc_data::ItemStack::new(pickaxe, 1);
    run_tick(&mut state, &[input(DigAction::Start)]);
    assert_eq!(
        state.world.block_at(POS.x, POS.y, POS.z),
        Some(state.registry.states.air)
    );
    assert_eq!(state.players[&actor].inventory.slots[0].damage, None);
}

#[test]
fn breaking_supported_ice_leaves_water() {
    let (mut state, _, _) = setup("ice");
    state
        .world
        .set_block(POS.x, POS.y - 1, POS.z, state.registry.states.stone);
    state.world.fold_overlay();
    ready_to_finish(&mut state, CONNECTION, POS);
    run_tick(&mut state, &[input(DigAction::Finish)]);
    assert_eq!(
        state.world.block_at(POS.x, POS.y, POS.z),
        Some(state.registry.states.water)
    );
}

#[test]
fn ice_break_conserves_one_bucket_in_silk_drop_or_nether_vapour() {
    for silk in [false, true] {
        let (mut state, actor, _) = setup("ice");
        state.dimension = crate::dimensions::Dimension::Nether;
        if silk {
            let tool = enchanted(&state, "diamond_pickaxe", "silk_touch", 1);
            state.players.get_mut(&actor).unwrap().inventory.slots[0] = tool;
        }
        ready_to_finish(&mut state, CONNECTION, POS);
        run_tick(&mut state, &[input(DigAction::Finish)]);
        assert_eq!(
            state.world.block_at(POS.x, POS.y, POS.z),
            Some(state.registry.states.air)
        );
        let dropped: i32 = state
            .entities
            .slots()
            .filter_map(|slot| state.entities.row(slot).item.as_ref())
            .filter(|stack| state.registry.items.name_of(stack.item_id).unwrap().path() == "ice")
            .map(|stack| stack.count)
            .sum();
        assert_eq!(dropped, i32::from(silk));
        assert_eq!(
            state.world.hydro.vapour.rows.values().sum::<u64>(),
            if silk { 0 } else { 48_000 }
        );
    }
}

#[test]
fn ice_break_respects_support_silk_touch_creative_and_nether() {
    let (mut state, actor, ice) = setup("ice");
    let below = BlockPos {
        y: POS.y - 1,
        ..POS
    };
    let air = state.registry.states.air;
    let water = state.registry.states.water;
    state.world.set_block(below.x, below.y, below.z, air);
    assert_eq!(
        build::plan_break(&state, actor, POS, ice)
            .footprint
            .block_write[0]
            .1,
        air
    );
    state.world.set_block(below.x, below.y, below.z, water);
    assert_eq!(
        build::plan_break(&state, actor, POS, ice)
            .footprint
            .block_write[0]
            .1,
        water
    );
    let stone = state.registry.states.stone;
    state.world.set_block(below.x, below.y, below.z, stone);
    let tool = &mut state.players.get_mut(&actor).unwrap().inventory.slots[0];
    tool.enchantments.push(mc_data::ItemEnchantment {
        id: mc_data::Identifier::parse("minecraft:silk_touch").unwrap(),
        level: 1,
    });
    assert_eq!(
        build::plan_break(&state, actor, POS, ice)
            .footprint
            .block_write[0]
            .1,
        air
    );
    state.players.get_mut(&actor).unwrap().inventory.slots[0]
        .enchantments
        .clear();
    state.players.get_mut(&actor).unwrap().game_mode = crate::commands::GameMode::Creative;
    assert_eq!(
        build::plan_break(&state, actor, POS, ice)
            .footprint
            .block_write[0]
            .1,
        air
    );
    state.players.get_mut(&actor).unwrap().game_mode = crate::commands::GameMode::Survival;
    state.dimension = crate::dimensions::Dimension::Nether;
    assert_eq!(
        build::plan_break(&state, actor, POS, ice)
            .footprint
            .block_write[0]
            .1,
        air
    );
}

#[test]
fn mining_progress_and_a_queued_finish_pause_while_the_target_chunk_is_cold() {
    let (mut state, actor, current) = setup("stone");
    mining::start(&mut state, actor, POS, current, 3);
    for _ in 0..3 {
        state.tick += 1;
        mining::advance(&mut state, |_| {});
    }
    assert!(mining::delay(&mut state, actor, POS, current, || {
        mining::PendingFinish::Native { sequence: 7 }
    }));
    assert!(state.players[&actor].delayed_dig.is_some());
    let chunk = crate::boundary::ChunkPos {
        x: POS.x.div_euclid(16),
        z: POS.z.div_euclid(16),
    };
    state.world.finish_inhabited_tick(state.tick + 1);
    state
        .world
        .set_active_chunks(Default::default(), state.tick + 1);
    state.world.capture_dirty(&Default::default());
    state
        .world
        .mark_flushed(&[(chunk, state.world.storage_revision(chunk))]);
    assert!(
        state
            .world
            .evict_outside(&Default::default())
            .contains(&chunk)
    );
    assert!(!state.world.has_chunk(chunk.x, chunk.z));
    // A cold stone image is still answered by `block_at`; progress must not
    // accrue from it and the queued finish must not be extracted.
    state.world.set_block(POS.x, POS.y, POS.z, current);
    for _ in 0..200 {
        state.tick += 1;
        mining::advance(&mut state, |_| {});
        let mut inputs = Vec::new();
        mining::take_finished(&mut state, &mut inputs);
        assert!(
            inputs.is_empty(),
            "a queued finish waits for its target chunk"
        );
        assert!(
            !mining::allows(&state, actor, POS, current, DigAction::Finish),
            "a cold target pauses mining progress instead of finishing"
        );
    }
    assert!(state.players[&actor].delayed_dig.is_some());
    assert_eq!(state.world.block_at(POS.x, POS.y, POS.z), Some(current));
}

#[test]
fn a_queued_finish_waits_while_a_neighbour_inside_the_delivery_frame_is_cold() {
    let (mut state, actor, current) = setup("stone");
    // The target sits at a chunk edge, so only its +-2 delivery frame's +2
    // column is cold while the target itself stays resident.
    let pos = BlockPos {
        x: 15,
        y: 201,
        z: 8,
    };
    state.world.set_block(pos.x, pos.y, pos.z, current);
    state.world.fold_overlay();
    let slot = state.entities.slot_of(actor).unwrap();
    let body = state.entities.pos(slot);
    state.entities.set_pos(
        slot,
        [f64::from(pos.x) + 0.5, body[1], f64::from(pos.z) + 0.5],
    );
    mining::start(&mut state, actor, pos, current, 3);
    for _ in 0..3 {
        state.tick += 1;
        mining::advance(&mut state, |_| {});
    }
    assert!(mining::delay(&mut state, actor, pos, current, || {
        mining::PendingFinish::Native { sequence: 9 }
    }));
    state.world.finish_inhabited_tick(state.tick + 1);
    state
        .world
        .set_active_chunks(Default::default(), state.tick + 1);
    state.world.capture_dirty(&Default::default());
    let near = crate::boundary::ChunkPos { x: 0, z: 0 };
    if state.world.has_chunk(near.x, near.z) {
        state
            .world
            .mark_flushed(&[(near, state.world.storage_revision(near))]);
    }
    state
        .world
        .evict_outside(&[(near, 0)].into_iter().collect());
    assert!(
        state.world.has_chunk(near.x, near.z),
        "the target column stays resident"
    );
    assert!(
        !state.world.has_chunk(1, 0),
        "the +2 neighbour column is cold"
    );
    for _ in 0..400 {
        state.tick += 1;
        mining::advance(&mut state, |_| {});
        let mut inputs = Vec::new();
        mining::take_finished(&mut state, &mut inputs);
        assert!(
            inputs.is_empty(),
            "a cold +-2 neighbour holds the queued finish"
        );
    }
    assert_eq!(state.world.block_at(pos.x, pos.y, pos.z), Some(current));
    // Admitting the cold neighbour delivers the queued finish exactly once; a
    // delivery here also proves the queue reached 100% (`take_finished` only
    // extracts a full dig).
    state.world.ensure_blocking(&state.desired_chunks());
    assert!(state.world.has_chunk(1, 0));
    state.tick += 1;
    let mut inputs = Vec::new();
    mining::take_finished(&mut state, &mut inputs);
    assert_eq!(
        inputs.len(),
        1,
        "the admitted delivery frame releases the queued finish"
    );
    assert!(matches!(
        inputs[0],
        PlayerInput::Dig {
            action: DigAction::Finish,
            sequence: 9,
            ..
        }
    ));
    // The finish is consumed by the delivered input, not by take_finished: the
    // slot stays (the input path drops it) but a second pass delivers nothing.
    let mut again = Vec::new();
    state.tick += 1;
    mining::take_finished(&mut state, &mut again);
    assert!(
        again.is_empty(),
        "a queued finish is delivered exactly once"
    );
}
