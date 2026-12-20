use super::*;

#[test]
fn treasure_uses_current_slot_order_and_spends_a_refused_attempt() {
    use crate::command_locate::{DolphinTreasure, dolphin_treasure};
    use crate::entities::EntityKind;

    let reg = registry();
    let (mut state, hole) = treasure_world(Arc::new(Structured {
        air: reg.states.air,
        water: reg.states.water,
        chunk: (1, 0),
        site: mc_world::BlockPos {
            x: 30,
            y: 200,
            z: 8,
        },
    }));
    let ty = reg.entity_type_id("minecraft:dolphin").unwrap();
    let other = EntityKind::Mob {
        type_id: reg.entity_type_id("minecraft:cod").unwrap(),
    };
    let older = state.spawn_mob(ty, [6.5, 200.0, 8.5], 10.0);
    let newer = state.spawn_mob(ty, [9.5, 200.0, 8.5], 10.0);
    for id in [older, newer] {
        feed_normally(&mut state, id);
    }
    state.remove_entity(state.entities.slot_of(hole).unwrap());
    let first = state.entities.slot_of(newer).unwrap();
    let second = state.entities.slot_of(older).unwrap();
    assert!(first < second && newer.0 > older.0);
    state.entities.set_kind(first, other);
    state
        .entities
        .set_kind(first, EntityKind::Mob { type_id: ty });
    state.tick = 10;
    run(&mut state);
    assert!(matches!(
        dolphin_treasure(&state, newer),
        Some(DolphinTreasure::Pending { .. })
    ));
    assert_eq!(dolphin_treasure(&state, older), None);

    // The worker has not been drained. Surfacing cancels a lead, not its
    // in-flight request. When the first dolphin dives again it is still busy.
    state.entities.body_mut(first).air_supply = 99;
    state.entities.row_mut(second).controls.no_ai = true;
    state.tick = 20;
    run(&mut state);
    assert_eq!(dolphin_treasure(&state, newer), None);
    assert!(got_fish(&state, first) && got_fish(&state, second));
    state.entities.body_mut(first).air_supply = 140;
    state.entities.row_mut(second).controls.no_ai = false;
    state.tick = 30;
    run(&mut state);
    assert_eq!(dolphin_treasure(&state, newer), None);
    assert_eq!(
        dolphin_treasure(&state, older),
        None,
        "busy first owner consumes the only attempt"
    );

    state.entities.set_kind(first, other);
    state.tick = 40;
    run(&mut state);
    assert!(matches!(
        dolphin_treasure(&state, older),
        Some(DolphinTreasure::Pending { .. })
    ));
    state.entities.set_kind(second, other);
    state.tick = 50;
    run(&mut state);
    assert_eq!(
        dolphin_treasure(&state, older),
        None,
        "no dolphins left, but the old lead still needs cleanup"
    );
}

#[test]
fn grace_requires_a_live_swimmer_but_not_an_active_dolphin_column() {
    use crate::commands::GameMode;
    let (mut state, actor, dolphin) = fixture();
    let east = ChunkPos { x: 1, z: 0 };
    state
        .world
        .ensure_blocking(&[(east, 0)].into_iter().collect());
    state
        .world
        .set_active_chunks([ChunkPos { x: 0, z: 0 }].into_iter().collect(), state.tick);
    state
        .world
        .set_block(16, 200, 8, state.registry.states.water);
    state.world.fold_overlay();
    let slot = state.entities.slot_of(dolphin).unwrap();
    state.entities.set_pos(slot, [16.5, 200.0, 8.5]);
    feed_normally(&mut state, dolphin);
    for (tick, mode, health, grace) in [
        (10, GameMode::Spectator, 20.0, false),
        (20, GameMode::Survival, 0.0, false),
        (30, GameMode::Survival, 20.0, true),
    ] {
        state.tick = tick;
        let player = state.players.get_mut(&actor).unwrap();
        player.game_mode = mode;
        player.vitals.health = health;
        run(&mut state);
        assert_eq!(
            state.players[&actor]
                .active_effects
                .has(EffectId::DolphinsGrace),
            grace
        );
        assert_eq!(
            crate::command_locate::dolphin_treasure(&state, dolphin),
            None
        );
        assert!(got_fish(&state, slot));
    }
}

#[test]
fn two_dolphins_toss_a_restored_stack_once_across_the_negative_seam() {
    use crate::projectiles::{ProjectileKind, ProjectileState};
    let (mut source, _, _) = fixture();
    let snowball = source
        .registry
        .items
        .id_of(&mc_data::Identifier::parse("minecraft:snowball").unwrap())
        .unwrap();
    let start = [-0.5, 200.0, 8.5];
    let id = crate::projectiles::launch(
        &mut source,
        ProjectileState::new(
            ProjectileKind::Snowball,
            None,
            mc_data::ItemStack::new(snowball, 1),
        ),
        start,
        [0.0; 3],
    )
    .unwrap();
    let saved =
        crate::core::entity_data_record(&source, source.entities.slot_of(id).unwrap()).unwrap();
    let nbt = Tag::Compound(
        mc_data::entity_nbt::entity_to_fields(&source.registry.items, &saved).unwrap(),
    );
    let mut base = crate::journal::Replay::default();
    crate::native_checkpoint::hydrate_entity(&source.registry, &mut base, &nbt, source.tick)
        .unwrap();
    let (mut state, _, dolphin) = fixture();
    let west = ChunkPos { x: -1, z: 0 };
    state
        .world
        .ensure_blocking(&[(west, 0)].into_iter().collect());
    state.world.set_active_chunks(
        [west, ChunkPos { x: 0, z: 0 }].into_iter().collect(),
        state.tick,
    );
    for x in -2..=1 {
        state
            .world
            .set_block(x, 200, 8, state.registry.states.water);
    }
    state.world.fold_overlay();
    crate::core::restore_entity(&mut state, id.0, &base.entities[&id.0]).unwrap();
    let shot = state.entities.slot_of(id).unwrap();
    let kind = state.entities.body(shot).kind;
    assert!(matches!(kind, crate::entities::EntityKind::Mob { .. }));
    assert_eq!(
        state.entities.row(shot).item.as_ref().unwrap().item_id,
        snowball
    );
    // Leave the old resident bucket populated as well as the current one.
    state.entities.set_kind(
        shot,
        crate::entities::EntityKind::Mob {
            type_id: state.registry.entity_type_id("minecraft:villager").unwrap(),
        },
    );
    state.entities.set_pos(shot, [0.5, 200.0, 8.5]);
    state.entities.set_kind(shot, kind);
    state.entities.set_pos(shot, start);
    let slot = state.entities.slot_of(dolphin).unwrap();
    state.entities.set_pos(slot, [0.5, 200.0, 8.5]);
    state.spawn_mob(
        state.registry.entity_type_id("minecraft:dolphin").unwrap(),
        [1.25, 200.0, 8.5],
        10.0,
    );
    let edge = crate::tick::spawn_item_entity(
        &mut state,
        [-1.5, 200.0, 8.5],
        mc_data::ItemStack::new(snowball, 2),
    );
    let edge = state.entities.slot_of(edge).unwrap();
    state.entities.body_mut(edge).pickup_delay = 0;
    state.tick = 40;
    run(&mut state);
    assert_eq!(state.entities.pos(shot), [-0.35, 200.2, 8.65]);
    assert_eq!(
        state.entities.pos(edge),
        [-1.5, 200.0, 8.5],
        "exactly two blocks is outside play"
    );
    assert_eq!(state.entities.row(edge).item.as_ref().unwrap().count, 2);
}

#[test]
fn grace_reward_drops_once_and_waits_for_its_pickup_delay() {
    use mc_data::advancements::{AdvancementDefinition, AdvancementTree, Criterion};
    let (mut state, actor, dolphin) = fixture();
    let mut reg = CoreRegistry::load(None).unwrap();
    let mut definition = AdvancementDefinition {
        criteria: [(
            "grace".into(),
            Criterion {
                trigger: "minecraft:effects_changed".into(),
                conditions: serde_json::json!({}),
            },
        )]
        .into_iter()
        .collect(),
        requirements: vec![vec!["grace".into()]],
        ..Default::default()
    };
    definition.rewards.loot = vec!["test:reward".into()];
    let mut tree = AdvancementTree::default();
    tree.definitions.insert("test:grace".into(), definition);
    tree.rebuild_trigger_index();
    reg.advancements = Arc::new(tree);
    let table = mc_data::loot::chest_26_1_2::ChestLootTable::compile_advancement_reward(
        mc_data::Identifier::parse("test:reward").unwrap(),
        r#"{"type":"minecraft:advancement_reward","pools":[{"rolls":1,"entries":[{"type":"minecraft:item","name":"minecraft:diamond"}]}]}"#,
    ).unwrap();
    reg.advancement_reward_loot
        .insert("test:reward".into(), table);
    state.registry = Arc::new(reg);
    let stone = state
        .registry
        .items
        .id_of(&mc_data::Identifier::parse("minecraft:stone").unwrap())
        .unwrap();
    state
        .players
        .get_mut(&actor)
        .unwrap()
        .inventory
        .slots
        .fill(mc_data::ItemStack::new(stone, 64));
    let slot = state.entities.slot_of(dolphin).unwrap();
    state.entities.set_pos(slot, [9.5, 200.0, 8.5]);
    state.tick = 40;
    run(&mut state);
    assert!(
        state.players[&actor]
            .active_effects
            .has(EffectId::DolphinsGrace)
    );
    let mut changes = crate::boundary::ChangeSet::default();
    crate::advancements::run(&mut state, &mut changes);
    let [reward] = changes.entities_spawned.as_slice() else {
        panic!("expected one reward drop")
    };
    let reward = state.entities.slot_of(*reward).unwrap();
    let start = state.entities.pos(reward);
    assert_eq!(start, [8.5, 200.0, 8.5]);
    assert!(state.entities.body(reward).pickup_delay > 0);
    state.tick = 80;
    run(&mut state);
    assert_eq!(state.entities.pos(reward), start);
    state.entities.body_mut(reward).pickup_delay = 0;
    state.tick = 120;
    run(&mut state);
    let item = state.entities.row(reward).item.as_ref().unwrap();
    assert_eq!(item.count, 1);
    assert_eq!(
        state.registry.items.name_of(item.item_id).unwrap().path(),
        "diamond"
    );
    assert_eq!(state.entities.pos(reward), [8.65, 200.2, 8.65]);
}
