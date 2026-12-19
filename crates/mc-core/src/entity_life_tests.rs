//! Native lifecycle behavior, transaction footprints and durable recovery.
use crate::boundary::PlayerInput;
use crate::entities::EntityKind;
use crate::entity_life::{self, CHILD_TICKS, EntityLifeState};
use crate::intent::{Footprint, Intent, IntentKind};
use crate::tick::{TickState, run_tick};
use mc_domain::{ConnectionId, EntityId, Hand};
use std::sync::Arc;

#[path = "hoglin_growth_tests.rs"]
mod hoglin_growth;

fn fixture() -> (TickState, EntityId, [f64; 3]) {
    fixture_with_registry(crate::registry::CoreRegistry::load(None).unwrap())
}

fn fixture_with_registry(
    registry: crate::registry::CoreRegistry,
) -> (TickState, EntityId, [f64; 3]) {
    let registry = Arc::new(registry);
    let world = crate::horde_bench::flat_world(&registry);
    let mut state = TickState::new(registry, world, 2, 512);
    run_tick(
        &mut state,
        &[PlayerInput::Join {
            connection: ConnectionId(1),
            uuid: uuid::Uuid::new_v4(),
            name: "farmer".into(),
            permission_level: 0,
        }],
    );
    state.world.ensure_blocking(&state.desired_chunks());
    let actor = state.connections.entity_of(ConnectionId(1)).unwrap();
    let slot = state.entities.slot_of(actor).unwrap();
    let old = state.entities.pos(slot);
    let pos = [old[0].floor() + 0.5, old[1].ceil(), old[2].floor() + 0.5];
    let stone = state
        .registry
        .blocks
        .block(&mc_data::Identifier::parse("minecraft:stone").unwrap())
        .unwrap()
        .default
        .0;
    for x in (pos[0] as i32 - 8)..=(pos[0] as i32 + 8) {
        for z in (pos[2] as i32 - 8)..=(pos[2] as i32 + 8) {
            state.world.set_block(x, pos[1] as i32 - 1, z, stone);
            for y in 0..8 {
                state
                    .world
                    .set_block(x, pos[1] as i32 + y, z, state.registry.states.air);
            }
        }
    }
    state.world.fold_overlay();
    state.entities.set_pos(slot, pos);
    state.entities.set_ground(slot, true);
    (state, actor, pos)
}
fn item(state: &TickState, name: &str) -> u32 {
    state
        .registry
        .items
        .id_of(&mc_data::Identifier::parse(format!("minecraft:{name}")).unwrap())
        .unwrap()
}
fn spawn(state: &mut TickState, name: &str, pos: [f64; 3]) -> EntityId {
    let id = state
        .registry
        .entity_types
        .id_of(&mc_data::Identifier::parse(format!("minecraft:{name}")).unwrap())
        .unwrap();
    let health = state.registry.blueprint(id).unwrap().params.max_health;
    state.spawn_mob(id, pos, health)
}
fn use_animal(target: EntityId) -> PlayerInput {
    PlayerInput::InteractEntity {
        connection: ConnectionId(1),
        target,
        hand: Hand::Main,
        location: [0.0; 3],
    }
}
fn row(state: &TickState, id: EntityId) -> &crate::entities::ColdRow {
    state.entities.row(state.entities.slot_of(id).unwrap())
}
fn body(state: &TickState, id: EntityId) -> &crate::entities::Body {
    state.entities.body(state.entities.slot_of(id).unwrap())
}
fn hold(state: &mut TickState, actor: EntityId, name: &str, count: i32) {
    let id = item(state, name);
    state.players.get_mut(&actor).unwrap().inventory.slots[0] = mc_data::ItemStack::new(id, count);
}

#[test]
fn child_is_visible_half_size_cannot_breed_and_feeding_advances_growth() {
    let (mut state, actor, pos) = fixture();
    let cow = spawn(&mut state, "cow", [pos[0], pos[1], pos[2] + 1.0]);
    let original = (body(&state, cow).half_width, body(&state, cow).height);
    entity_life::make_child(&mut state, cow);
    assert!(row(&state, cow).appearance.baby);
    assert_eq!(
        (body(&state, cow).half_width, body(&state, cow).height),
        (original.0 * 0.5, original.1 * 0.5)
    );
    assert!(!entity_life::breed_ready(
        body(&state, cow),
        row(&state, cow)
    ));
    hold(&mut state, actor, "wheat", 2);
    run_tick(&mut state, &[use_animal(cow)]);
    assert_eq!(state.players[&actor].inventory.slots[0].count, 1);
    assert!(row(&state, cow).entity_life.child_ticks < CHILD_TICKS - 2000);
    assert_eq!(row(&state, cow).love, 0);
    let slot = state.entities.slot_of(cow).unwrap();
    state.entities.row_mut(slot).entity_life.child_ticks = 1;
    entity_life::advance(&mut state);
    assert!(!row(&state, cow).appearance.baby);
    assert_eq!(
        (body(&state, cow).half_width, body(&state, cow).height),
        original
    );
    assert!(entity_life::can_feed(body(&state, cow), row(&state, cow)));
}

#[test]
fn one_pair_claim_wins_even_with_three_partners_and_two_duplicate_intents() {
    let (mut state, player, pos) = fixture();
    let a = spawn(&mut state, "rabbit", pos);
    let b = spawn(&mut state, "rabbit", pos);
    let c = spawn(&mut state, "rabbit", pos);
    for id in [a, b, c] {
        let slot = state.entities.slot_of(id).unwrap();
        state.entities.row_mut(slot).love = 540;
    }
    let uuid = state
        .entities
        .row(state.entities.slot_of(player).unwrap())
        .uuid;
    let slot = state.entities.slot_of(a).unwrap();
    state.entities.row_mut(slot).entity_life.taming.love_cause = Some(uuid);
    let type_id = match body(&state, a).kind {
        EntityKind::Mob { type_id } => type_id,
        _ => unreachable!(),
    };
    let intent = |partner, seq| Intent {
        actor: a,
        seq,
        kind: IntentKind::Breed {
            partner,
            child_pos: pos,
            child_type: type_id,
        },
        footprint: Footprint {
            entity_reads: vec![a, partner],
            entity_writes: vec![a, partner],
            ..Default::default()
        },
    };
    let mut intents = vec![intent(b, 0), intent(b, 1), intent(c, 2)];
    assert_eq!(state.merge(&mut intents), 1);
    let (_, _, born, _) = state.commit_merge_effects();
    let children: Vec<_> = born
        .into_iter()
        .filter(|id| {
            state.entities.slot_of(*id).is_some() && row(&state, *id).entity_life.child_ticks > 0
        })
        .collect();
    assert_eq!(children.len(), 1);
    assert!(row(&state, children[0]).appearance.baby);
    assert_eq!(row(&state, a).breed_cooldown, 6000);
    assert_eq!(row(&state, b).breed_cooldown, 6000);
    assert_eq!(row(&state, c).love, 540);
    assert_eq!(
        state.players[&player]
            .statistics
            .get_custom(mc_data::statistics::CustomStat::AnimalsBred),
        1
    );
}

#[test]
fn broader_food_catalog_feeds_and_breeds_native_species_after_courtship() {
    for (species, food) in [
        ("rabbit", "carrot"),
        ("goat", "wheat"),
        ("fox", "sweet_berries"),
        ("armadillo", "spider_eye"),
        ("hoglin", "crimson_fungus"),
    ] {
        let (mut state, actor, pos) = fixture();
        let a = spawn(&mut state, species, [pos[0], pos[1], pos[2] + 1.0]);
        let b = spawn(&mut state, species, [pos[0] + 1.0, pos[1], pos[2] + 1.0]);
        hold(&mut state, actor, food, 2);
        // Separate actors are unnecessary: inventory claims sequence the same food stack.
        run_tick(&mut state, &[use_animal(a)]);
        run_tick(&mut state, &[use_animal(b)]);
        assert!(
            state.players[&actor].inventory.slots[0].is_empty(),
            "{species}"
        );
        assert_eq!(
            state
                .entities
                .slots()
                .filter(|slot| state.entities.row(*slot).entity_life.child_ticks > 0)
                .count(),
            0,
            "courtship {species}"
        );
        for _ in 0..90 {
            run_tick(&mut state, &[]);
        }
        assert_eq!(
            state
                .entities
                .slots()
                .filter(|slot| state.entities.row(*slot).entity_life.child_ticks > 0)
                .count(),
            1,
            "offspring {species}"
        );
    }
}

#[test]
fn untamed_or_sitting_pets_and_unhealthy_or_mounted_horses_cannot_breed() {
    let (mut state, _, pos) = fixture();
    for species in ["wolf", "cat", "horse", "donkey", "llama"] {
        let id = spawn(&mut state, species, pos);
        assert!(
            !entity_life::can_breed(&state, body(&state, id), row(&state, id)),
            "wild {species}"
        );
        let slot = state.entities.slot_of(id).unwrap();
        state.entities.row_mut(slot).entity_life.tamed = true;
        assert!(
            entity_life::can_breed(&state, body(&state, id), row(&state, id)),
            "tamed {species}"
        );
        if species == "wolf" {
            state.entities.row_mut(slot).entity_life.sitting = true;
            assert!(
                !entity_life::can_breed(&state, body(&state, id), row(&state, id)),
                "unavailable {species}"
            );
        } else if species == "cat" {
            // Vanilla feeds a sitting cat into love; only a both-sitting
            // pair refuses the birth (see breeding::valid).
            state.entities.row_mut(slot).entity_life.sitting = true;
            assert!(
                entity_life::can_breed(&state, body(&state, id), row(&state, id)),
                "sitting cat still feeds {species}"
            );
        } else {
            let passenger = spawn(&mut state, "husk", pos);
            let uuid = state
                .entities
                .row(state.entities.slot_of(passenger).unwrap())
                .uuid;
            state.entities.set_riders(slot, vec![uuid]);
            assert!(
                !entity_life::can_breed(&state, body(&state, id), row(&state, id)),
                "unavailable {species}"
            );
        }
    }
}

#[test]
fn milk_harvest_replaces_one_bucket_and_children_never_supply_milk() {
    for species in ["cow", "goat", "mooshroom"] {
        let (mut state, actor, pos) = fixture();
        let id = spawn(&mut state, species, [pos[0], pos[1], pos[2] + 1.0]);
        hold(&mut state, actor, "bucket", 1);
        run_tick(&mut state, &[use_animal(id), use_animal(id)]);
        assert_eq!(
            state.players[&actor].inventory.slots[0].item_id,
            item(&state, "milk_bucket")
        );
        entity_life::make_child(&mut state, id);
        hold(&mut state, actor, "bucket", 1);
        run_tick(&mut state, &[use_animal(id)]);
        assert_eq!(
            state.players[&actor].inventory.slots[0].item_id,
            item(&state, "bucket")
        );
    }
}

#[test]
fn brown_mooshroom_flower_stew_then_shearing_are_atomic_and_durable() {
    let (mut state, actor, pos) = fixture();
    let id = spawn(&mut state, "mooshroom", [pos[0], pos[1], pos[2] + 1.0]);
    let slot = state.entities.slot_of(id).unwrap();
    state.entities.row_mut(slot).entity_life.brown_mooshroom = true;
    hold(&mut state, actor, "dandelion", 2);
    let (mut output, _, _) = run_tick(&mut state, &[use_animal(id), use_animal(id)]);
    // This test injects the mob directly, outside run_tick's normal spawn path.
    Arc::get_mut(&mut output.changes)
        .unwrap()
        .entities_spawned
        .push(id);
    assert_eq!(state.players[&actor].inventory.slots[0].count, 1);
    assert_eq!(row(&state, id).entity_life.stew_effects.len(), 1);
    let entries = crate::core::journal_entries_for_tick(&mut state, &output).unwrap();
    assert!(entries.iter().any(|entry| matches!(entry,crate::journal::JournalEntry::Entity { id:record,state,.. } if *record==id.0 && state.entity_life.stew_effects.len()==1)));
    let actor_uuid = state
        .connections
        .uuid_of(ConnectionId(1))
        .unwrap()
        .to_string();
    assert!(entries.iter().any(|entry| matches!(entry, crate::journal::JournalEntry::Player { uuid, inventory, .. } if *uuid == actor_uuid && inventory[0].count == 1)));
    hold(&mut state, actor, "bowl", 1);
    run_tick(&mut state, &[use_animal(id)]);
    let soup = &state.players[&actor].inventory.slots[0];
    assert_eq!(soup.item_id, item(&state, "suspicious_stew"));
    assert_eq!(soup.stew_effects[0].id.as_str(), "minecraft:saturation");
    assert!(row(&state, id).entity_life.stew_effects.is_empty());
    hold(&mut state, actor, "shears", 1);
    run_tick(&mut state, &[use_animal(id), use_animal(id)]);
    assert_eq!(state.players[&actor].inventory.slots[0].damage, Some(1));
    let cow = state.registry.cow_type_id;
    assert_eq!(body(&state, id).kind, EntityKind::Mob { type_id: cow });
    let mushroom = item(&state, "brown_mushroom");
    let dropped: i32 = state
        .entities
        .slots()
        .filter_map(|slot| state.entities.row(slot).item.as_ref())
        .filter(|stack| stack.item_id == mushroom)
        .map(|stack| stack.count)
        .sum();
    let held: i32 = state.players[&actor]
        .inventory
        .slots
        .iter()
        .filter(|stack| !stack.is_empty() && stack.item_id == mushroom)
        .map(|stack| stack.count)
        .sum();
    assert_eq!(dropped + held, 5);
}

#[test]
fn last_shears_durability_is_spent_once_across_two_animals() {
    let (mut state, actor, pos) = fixture();
    let a = spawn(&mut state, "sheep", [pos[0], pos[1], pos[2] + 1.0]);
    let b = spawn(&mut state, "sheep", [pos[0] + 1.0, pos[1], pos[2] + 1.0]);
    hold(&mut state, actor, "shears", 1);
    let max = state
        .registry
        .item_rules()
        .facts
        .facts_for_stack(
            &state.players[&actor].inventory.slots[0],
            &state.registry.items,
        )
        .unwrap()
        .max_damage
        .unwrap();
    state.players.get_mut(&actor).unwrap().inventory.slots[0].damage = Some(max as i32 - 1);
    run_tick(&mut state, &[use_animal(a), use_animal(b)]);
    assert!(state.players[&actor].inventory.slots[0].is_empty());
    let sheared = [a, b]
        .into_iter()
        .filter(|id| crate::tick::wool_of(&row(&state, *id).appearance) & 0x10 != 0)
        .count();
    assert_eq!(sheared, 1);
}

#[test]
fn chicken_egg_countdown_lays_once_is_journaled_and_pauses_while_child() {
    let (mut state, _, pos) = fixture();
    let id = spawn(&mut state, "chicken", pos);
    let slot = state.entities.slot_of(id).unwrap();
    state.entities.row_mut(slot).entity_life.harvest_ticks = 1;
    let (output, _, _) = run_tick(&mut state, &[]);
    let egg = item(&state, "egg");
    let eggs: Vec<_> = state
        .entities
        .slots()
        .filter(|slot| {
            state
                .entities
                .row(*slot)
                .item
                .as_ref()
                .is_some_and(|stack| stack.item_id == egg)
        })
        .map(|slot| state.entities.body(slot).id)
        .collect();
    assert_eq!(eggs.len(), 1);
    assert!((6000..=12000).contains(&row(&state, id).entity_life.harvest_ticks));
    let entries = crate::core::journal_entries_for_tick(&mut state, &output).unwrap();
    assert!(entries.iter().any(|entry|matches!(entry,crate::journal::JournalEntry::Entity { id:record,item:Some(stack),.. } if *record==eggs[0].0&&stack.item_id==egg)));
    let timer = row(&state, id).entity_life.harvest_ticks;
    entity_life::make_child(&mut state, id);
    entity_life::advance(&mut state);
    assert_eq!(row(&state, id).entity_life.harvest_ticks, timer);
    // Growth happens before harvest in the same tick.
    state.entities.row_mut(slot).entity_life.child_ticks = 1;
    state.entities.row_mut(slot).entity_life.harvest_ticks = 1;
    entity_life::advance(&mut state);
    assert!(!row(&state, id).appearance.baby);
    assert!((6000..=12000).contains(&row(&state, id).entity_life.harvest_ticks));
    assert_eq!(state.merge_life_drops.len(), 1);
}

#[test]
fn harvest_only_clocks_leave_motion_hints_clean_until_the_egg_event() {
    let (mut state, _, pos) = fixture();
    // Refresh activation after the fixture's blocking chunk loads.
    run_tick(&mut state, &[]);
    let mut chickens = Vec::new();
    for index in 0..32 {
        let id = spawn(&mut state, "chicken", pos);
        let slot = state.entities.slot_of(id).unwrap();
        let row = state.entities.row_mut(slot);
        row.controls.no_ai = index % 2 == 0;
        row.entity_life.harvest_ticks = 3;
        chickens.push(slot);
    }
    state.entities.prepare_motion_hints(&state.registry);
    let baseline = state.entities.views();
    state.entities.take_touched();
    for expected in [2, 1] {
        entity_life::advance(&mut state);
        assert_eq!(state.entities.dirty_ids_len_for_test(), 0);
        assert!(state.entities.touched_ids().is_empty());
        assert_eq!(state.entities.views().revision(), baseline.revision());
        assert!(state.merge_life_drops.is_empty());
        for &slot in &chickens {
            assert_eq!(state.entities.row(slot).entity_life.harvest_ticks, expected);
        }
    }
    entity_life::advance(&mut state);
    assert_eq!(state.merge_life_drops.len(), chickens.len());
    assert_eq!(state.entities.dirty_ids_len_for_test(), chickens.len());
    assert_eq!(state.entities.touched_ids().len(), chickens.len());
    for &slot in &chickens {
        assert!((6000..=12000).contains(&state.entities.row(slot).entity_life.harvest_ticks));
    }
}

#[test]
fn journal_file_replay_restores_child_cooldown_love_and_harvest_exactly() {
    let (mut state, _, pos) = fixture();
    let id = spawn(&mut state, "chicken", pos);
    entity_life::make_child(&mut state, id);
    let slot = state.entities.slot_of(id).unwrap();
    state.entities.row_mut(slot).entity_life.harvest_ticks = 77;
    let parent = spawn(&mut state, "cow", pos);
    let parent_slot = state.entities.slot_of(parent).unwrap();
    state.entities.row_mut(parent_slot).breed_cooldown = 321;
    state.entities.row_mut(parent_slot).love = 123;
    let (mut output, _, _) = run_tick(&mut state, &[]);
    Arc::get_mut(&mut output.changes)
        .unwrap()
        .entities_spawned
        .extend([id, parent]);
    let first = crate::core::journal_entries_for_tick(&mut state, &output).unwrap();
    let dir = std::env::temp_dir().join(format!("krasnokamen-life-{}", uuid::Uuid::new_v4()));
    let mut writer = crate::journal::JournalWriter::open_test(&dir, 1).unwrap();
    writer.append(1, output.tick, &first).unwrap();
    let (second_output, _, _) = run_tick(&mut state, &[]);
    let expected = row(&state, id).entity_life.clone();
    let second = crate::core::journal_entries_for_tick(&mut state, &second_output).unwrap();
    assert!(!second.iter().any(|entry| matches!(entry, crate::journal::JournalEntry::EntityState { id: record, .. } if *record == parent.0)), "ordinary love and cooldown decrements are derived from the batch clock");
    writer
        .append(second_output.tick, second_output.tick, &second)
        .unwrap();
    writer.flush().unwrap();
    drop(writer);
    let batches =
        crate::journal::read_complete_batches_after_test(&dir.join("journal"), 0).unwrap();
    let replay = crate::journal::replay_batches(crate::journal::Replay::default(), &batches);
    let record = &replay.entities[&id.0];
    assert_eq!(record.state.entity_life, expected);
    let (mut restarted, _, _) = fixture();
    crate::core::restore_entity(&mut restarted, id.0, record).unwrap();
    assert_eq!(row(&restarted, id).entity_life, expected);
    assert!(row(&restarted, id).appearance.baby);
    assert!(!entity_life::breed_ready(
        body(&restarted, id),
        row(&restarted, id)
    ));
    assert_eq!(body(&restarted, id).height, body(&state, id).height);
    let parent_image = &replay.entities[&parent.0];
    crate::core::restore_entity(&mut restarted, parent.0, parent_image).unwrap();
    assert_eq!(row(&restarted, parent).breed_cooldown, 319);
    assert_eq!(row(&restarted, parent).love, 121);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn vanilla_nbt_preserves_signed_age_stew_and_retained_prerequisites() {
    let registry = crate::registry::CoreRegistry::load(None).unwrap();
    let effect = mc_data::item_stack::StewEffect {
        id: mc_data::Identifier::parse("minecraft:regeneration").unwrap(),
        duration: 140,
    };
    let life = EntityLifeState {
        child_ticks: 1234,
        harvest_ticks: 789,
        brown_mooshroom: true,
        tamed: true,
        sitting: true,
        stew_effects: vec![effect],
        ..Default::default()
    };
    let native = mc_data::entity_nbt::VanillaEntity {
        id: "minecraft:mooshroom".into(),
        age: -1234,
        extra_fields: entity_life::to_fields(&life, 321),
        ..Default::default()
    };
    let fields = mc_data::entity_nbt::entity_to_fields(&registry.items, &native).unwrap();
    let decoded =
        mc_data::entity_nbt::entity_from_fields(&registry.items, Default::default(), &fields)
            .unwrap();
    assert_eq!(decoded.age, -1234);
    assert_eq!(
        entity_life::from_record(&decoded, true),
        (life.clone(), 321)
    );
    let dir =
        std::env::temp_dir().join(format!("krasnokamen-life-region-{}", uuid::Uuid::new_v4()));
    let chunks = std::collections::BTreeMap::from([(
        (0, 0),
        mc_world::anvil::EntityChunk {
            x: 0,
            z: 0,
            entities: vec![native],
        },
    )]);
    mc_world::anvil::entity_regions::write_entity_regions(&dir, &registry.items, &chunks, 1)
        .unwrap();
    let restored =
        mc_world::anvil::entity_regions::read_entity_regions(&dir, &registry.items).unwrap();
    let restored = &restored[&(0, 0)].entities[0];
    assert_eq!(restored.age, -1234);
    let retained = crate::journal::EntityStateImage::from_record(&registry, restored).unwrap();
    assert_eq!(retained.entity_life, life);
    assert_eq!(retained.love, 321);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn sheep_offspring_inherits_recipe_mixed_wool_without_sheared_bit() {
    let (mut state, _, pos) = fixture();
    let a = spawn(&mut state, "sheep", pos);
    let b = spawn(&mut state, "sheep", pos);
    for (id, color) in [(a, 14), (b, 4)] {
        let slot = state.entities.slot_of(id).unwrap();
        state.entities.row_mut(slot).love = 540;
        crate::tick::set_wool(
            Arc::make_mut(&mut state.entities.row_mut(slot).appearance),
            color | 0x10,
        );
    }
    let type_id = match body(&state, a).kind {
        EntityKind::Mob { type_id } => type_id,
        _ => unreachable!(),
    };
    let mut intents = vec![Intent {
        actor: a,
        seq: 0,
        kind: IntentKind::Breed {
            partner: b,
            child_pos: pos,
            child_type: type_id,
        },
        footprint: Footprint {
            entity_reads: vec![a, b],
            entity_writes: vec![a, b],
            ..Default::default()
        },
    }];
    assert_eq!(state.merge(&mut intents), 1);
    let (_, _, born, _) = state.commit_merge_effects();
    let child = born
        .into_iter()
        .find(|id| row(&state, *id).entity_life.child_ticks > 0)
        .unwrap();
    assert_eq!(crate::tick::wool_of(&row(&state, child).appearance), 1);
}

#[test]
fn bred_calf_takes_one_parents_variant_by_coin_like_vanilla() {
    // Cow/Pig/Chicken.getBreedOffspring (javap, receipts/Q04CoreFix/javap):
    // the calf copies this parent's or the partner's variant by nextBoolean.
    for (kind, variant) in [("cow", "cold"), ("pig", "warm"), ("chicken", "cold")] {
        let (mut state, _, pos) = fixture();
        let name = format!("minecraft:{kind}");
        let id = mc_data::required_registry_entry_id(
            &format!("{kind}_variant"),
            &mc_data::Identifier::parse(format!("minecraft:{variant}")).unwrap(),
        )
        .unwrap();
        let (index, value) = mc_blueprint::variant_data(&name, id).unwrap();
        let mut seen = [false; 2];
        for tick in 0..64u64 {
            state.tick = tick;
            let a = spawn(&mut state, kind, pos);
            let b = spawn(&mut state, kind, pos);
            let slot = state.entities.slot_of(a).unwrap();
            Arc::make_mut(&mut state.entities.row_mut(slot).appearance)
                .extra
                .push((index, value.clone()));
            let type_id = match body(&state, a).kind {
                EntityKind::Mob { type_id } => type_id,
                _ => unreachable!(),
            };
            entity_life::breed(&mut state, a, b, pos, type_id);
            let (_, _, born, _) = state.commit_merge_effects();
            let child = born
                .into_iter()
                .find(|id| row(&state, *id).entity_life.child_ticks > 0)
                .unwrap();
            let inherited: Vec<_> = row(&state, child)
                .appearance
                .extra
                .iter()
                .filter(|(at, _)| *at == index)
                .collect();
            match inherited.as_slice() {
                [] => seen[0] = true,
                [(_, got)] if *got == value => seen[1] = true,
                other => panic!("{kind}: unexpected child variant {other:?}"),
            }
        }
        assert_eq!(seen, [true, true], "{kind}: both coin outcomes occur");
    }
}

#[test]
fn breeding_without_a_love_cause_does_not_credit_nearby_player() {
    let (mut state, player, pos) = fixture();
    let a = spawn(&mut state, "rabbit", pos);
    let b = spawn(&mut state, "rabbit", pos);
    let type_id = match body(&state, a).kind {
        EntityKind::Mob { type_id } => type_id,
        _ => unreachable!(),
    };
    entity_life::breed(&mut state, a, b, pos, type_id);
    assert_eq!(
        state.players[&player]
            .statistics
            .get_custom(mc_data::statistics::CustomStat::AnimalsBred),
        0
    );
}

#[test]
fn passive_gap_held_food_lures_without_feeding_in_both_hands() {
    for hand in [Hand::Main, Hand::Off] {
        let (mut state, actor, pos) = fixture();
        let cow = spawn(&mut state, "cow", [pos[0] + 6.0, pos[1], pos[2]]);
        let wheat = item(&state, "wheat");
        let player = state.players.get_mut(&actor).unwrap();
        let index = crate::tick::held_slot_index(player, hand);
        player.inventory.slots[index] = mc_data::ItemStack::new(wheat, 1);
        for _ in 0..30 {
            run_tick(&mut state, &[]);
        }
        let slot = state.entities.slot_of(cow).unwrap();
        assert!(state.entities.pos(slot)[0] < pos[0] + 4.5, "{hand:?}");
        assert_eq!(state.players[&actor].inventory.slots[index].count, 1);
        assert_eq!(row(&state, cow).love, 0);
    }
}

#[derive(Clone, Copy, Debug)]
enum BankLane {
    Open,
    Occluded,
    Pier,
}

#[derive(Clone, Copy, Debug)]
enum BankStimulus {
    Food,
    WrongFood,
    NoAi,
}

#[derive(Debug)]
struct BankRun {
    arrival: Option<usize>,
    max_x: f64,
}

fn bank_run(
    species: &str,
    food: &str,
    depth: i32,
    lane: BankLane,
    stimulus: BankStimulus,
) -> BankRun {
    let (mut state, actor, pos) = fixture_with_registry(crate::tick_tests::full_registry());
    state.gamerules.insert("spawn_mobs".into(), "false".into());
    let [x, y, z] = pos.map(mc_physics::mth::floor_i32);
    let stone = state.registry.states.stone;
    let water = state
        .registry
        .blocks
        .block(&mc_data::Identifier::parse("minecraft:water").unwrap())
        .unwrap()
        .default
        .0;
    let bank_x = f64::from(x + 4);
    for bx in x - 2..x + 4 {
        for bz in z - 2..=z + 2 {
            state.world.set_block(bx, y - depth - 1, bz, stone);
            for by in y - depth..y {
                state.world.set_block(bx, by, bz, water);
            }
        }
    }
    match lane {
        BankLane::Open => {}
        // Behind the intended arrival, so LOS is genuinely blocked without
        // walling off the bank where the animal can stop.
        BankLane::Occluded => {
            for by in y..y + 3 {
                state.world.set_block(x + 6, by, z, stone);
            }
        }
        // A solid pier on the direct line, with a navigable gap on each side.
        BankLane::Pier => {
            for by in y - depth..y + 3 {
                state.world.set_block(x + 3, by, z, stone);
            }
        }
    }
    state.world.fold_overlay();
    let player_slot = state.entities.slot_of(actor).unwrap();
    state
        .entities
        .set_pos(player_slot, [pos[0] + 7.0, pos[1], pos[2]]);
    let immersion = if matches!(lane, BankLane::Pier) {
        f64::from(depth)
    } else {
        0.3_f64.min(f64::from(depth))
    };
    let start = [pos[0], pos[1] - immersion, pos[2]];
    let mob = spawn(&mut state, species, start);
    let slot = state.entities.slot_of(mob).unwrap();
    let half_width = body(&state, mob).half_width;
    let height = body(&state, mob).height;
    match stimulus {
        BankStimulus::Food => hold(&mut state, actor, food, 1),
        BankStimulus::WrongFood => hold(&mut state, actor, "stick", 1),
        BankStimulus::NoAi => {
            hold(&mut state, actor, food, 1);
            state.entities.row_mut(slot).controls.no_ai = true;
        }
    }
    let sees = |state: &TickState| {
        crate::hostile::sees(
            &state.world,
            &state.registry,
            &state.entities,
            slot,
            player_slot,
        )
    };
    let wet = |state: &TickState| {
        let p = state.entities.pos(slot);
        mc_physics::body_overlaps_fluid(
            mc_physics::EntityBody {
                position: mc_physics::Vec3::new(p[0], p[1], p[2]),
                velocity: mc_physics::Vec3::ZERO,
                aabb: mc_physics::Aabb { half_width, height },
                on_ground: state.entities.ground(slot),
            },
            &crate::tick::TickSampler {
                world: &state.world,
                registry: &state.registry,
            },
        )
    };
    assert_eq!(wet(&state), depth > 0, "{species}: starting immersion");
    assert_eq!(
        sees(&state),
        matches!(lane, BankLane::Open),
        "{species}: line of sight at start in {lane:?}, depth={depth}"
    );
    let mut result = BankRun {
        arrival: None,
        max_x: start[0],
    };
    let mut max_y = start[1];
    for tick in 1..=120 {
        run_tick(&mut state, &[]);
        let p = state.entities.pos(slot);
        result.max_x = result.max_x.max(p[0]);
        max_y = max_y.max(p[1]);
        if matches!(tick, 1 | 10 | 30 | 60 | 120) {
            eprintln!(
                "{species} {depth} {lane:?} {stimulus:?} t={tick}: pos={p:?} vel={:?} rot={:?} wet={} sees={} ground={}",
                state.entities.vel(slot),
                state.entities.rot(slot),
                wet(&state),
                sees(&state),
                state.entities.ground(slot),
            );
        }
        if p[0] - half_width >= bank_x
            && p[1] >= f64::from(y)
            && state.entities.ground(slot)
            && !wet(&state)
        {
            result.arrival = Some(tick);
            break;
        }
    }
    eprintln!(
        "{species} {depth} {lane:?} {stimulus:?}: {result:?}; gain_x={:.3} rise={:.3} final_pos={:?}",
        result.max_x - start[0],
        max_y - start[1],
        state.entities.pos(slot),
    );
    result.max_x -= start[0];
    result
}

#[test]
fn passive_bank_food_leads_land_animals_out_of_water() {
    let mut missing = Vec::new();
    for (species, food) in [
        ("cow", "wheat"),
        ("sheep", "wheat"),
        ("chicken", "wheat_seeds"),
    ] {
        for (depth, lane) in [
            (0, BankLane::Open),
            (1, BankLane::Open),
            (4, BankLane::Open),
            (4, BankLane::Occluded),
        ] {
            let result = bank_run(species, food, depth, lane, BankStimulus::Food);
            if result.arrival.is_none() {
                missing.push((species, depth, lane, result));
            }
        }
        for (lane, stimulus) in [
            (BankLane::Open, BankStimulus::WrongFood),
            (BankLane::Occluded, BankStimulus::WrongFood),
            (BankLane::Open, BankStimulus::NoAi),
        ] {
            let result = bank_run(species, food, 4, lane, stimulus);
            assert!(
                result.arrival.is_none() && result.max_x < 3.0,
                "{species}: {lane:?} {stimulus:?} {result:?}"
            );
        }
    }
    assert!(missing.is_empty(), "did not reach dry bank: {missing:?}");
}

#[test]
fn passive_bank_food_leads_land_animals_around_a_pier() {
    let mut missing = Vec::new();
    for (species, food) in [
        ("cow", "wheat"),
        ("sheep", "wheat"),
        ("chicken", "wheat_seeds"),
    ] {
        let result = bank_run(species, food, 4, BankLane::Pier, BankStimulus::Food);
        if result.arrival.is_none() {
            missing.push((species, result));
        }
    }
    assert!(
        missing.is_empty(),
        "did not round pier and reach dry bank: {missing:?}"
    );
}

#[test]
fn passive_gap_baby_follows_adult_without_food() {
    let (mut state, _, pos) = fixture();
    let adult = spawn(&mut state, "cow", pos);
    let slot = state.entities.slot_of(adult).unwrap();
    state.entities.row_mut(slot).controls.no_ai = true;
    let calf = spawn(&mut state, "cow", [pos[0] + 6.0, pos[1], pos[2]]);
    entity_life::make_child(&mut state, calf);
    for _ in 0..30 {
        run_tick(&mut state, &[]);
    }
    let slot = state.entities.slot_of(calf).unwrap();
    assert!(state.entities.pos(slot)[0] < pos[0] + 4.5);
}

#[test]
fn passive_gap_horse_donkey_courtship_produces_sterile_mule() {
    for reverse in [false, true] {
        let (mut state, actor, pos) = fixture();
        let species = if reverse {
            ["donkey", "horse"]
        } else {
            ["horse", "donkey"]
        };
        let a = spawn(&mut state, species[0], [pos[0], pos[1], pos[2] + 1.0]);
        let b = spawn(&mut state, species[1], [pos[0] + 1.0, pos[1], pos[2] + 1.0]);
        for id in [a, b] {
            let slot = state.entities.slot_of(id).unwrap();
            state.entities.row_mut(slot).entity_life.tamed = true;
        }
        hold(&mut state, actor, "golden_carrot", 2);
        run_tick(&mut state, &[use_animal(a)]);
        run_tick(&mut state, &[use_animal(b)]);
        for _ in 0..90 {
            run_tick(&mut state, &[]);
        }
        let children: Vec<_> = state
            .entities
            .slots()
            .filter(|slot| state.entities.row(*slot).entity_life.child_ticks > 0)
            .collect();
        assert_eq!(children.len(), 1);
        let slot = children[0];
        let EntityKind::Mob { type_id } = state.entities.body(slot).kind else {
            panic!("mob child")
        };
        assert_eq!(
            state.registry.blueprint(type_id).unwrap().name,
            "minecraft:mule"
        );
        assert!(!entity_life::can_breed(
            &state,
            state.entities.body(slot),
            state.entities.row(slot)
        ));
        assert!(row(&state, a).breed_cooldown > 0);
        assert!(row(&state, b).breed_cooldown > 0);
    }
}

#[test]
fn passive_gap_breeding_merge_rejects_wrong_child_and_different_species() {
    let (mut state, _, pos) = fixture();
    let a = spawn(&mut state, "cow", pos);
    let b = spawn(&mut state, "sheep", pos);
    for id in [a, b] {
        let slot = state.entities.slot_of(id).unwrap();
        state.entities.row_mut(slot).love = 540;
    }
    let cow = state.registry.cow_type_id;
    assert!(!entity_life::breeding::valid(&state, a, b, cow));
    assert!(!entity_life::breeding::valid(&state, a, a, cow));
    let c = spawn(&mut state, "cow", pos);
    let slot = state.entities.slot_of(c).unwrap();
    state.entities.row_mut(slot).love = 540;
    assert!(!entity_life::breeding::valid(
        &state,
        a,
        c,
        state.registry.zombie_type_id
    ));
    assert!(entity_life::breeding::valid(&state, a, c, cow));
    state.entities.set_pos(slot, [pos[0] + 4.0, pos[1], pos[2]]);
    assert!(!entity_life::breeding::valid(&state, a, c, cow));
}

#[test]
fn passive_gap_temptation_respects_sitting_no_ai_and_spectator() {
    for mode in 0..3 {
        let (mut state, actor, pos) = fixture();
        let cow = spawn(&mut state, "cow", [pos[0] + 6.0, pos[1], pos[2]]);
        let slot = state.entities.slot_of(cow).unwrap();
        hold(&mut state, actor, "wheat", 1);
        match mode {
            0 => state.entities.row_mut(slot).controls.no_ai = true,
            1 => state.entities.row_mut(slot).entity_life.sitting = true,
            _ => {
                state.players.get_mut(&actor).unwrap().game_mode =
                    crate::commands::GameMode::Spectator
            }
        }
        for _ in 0..30 {
            run_tick(&mut state, &[]);
        }
        assert!(state.entities.pos(slot)[0] > pos[0] + 4.5, "mode={mode}");
    }
}

#[test]
fn live_birth_rewards_once_with_or_without_mob_drops() {
    use mc_data::statistics::CustomStat::AnimalsBred;

    for value in ["false", "true"] {
        let (mut state, player, pos) = fixture_with_registry(crate::tick_tests::full_registry());
        state.gamerules.insert("mob_drops".into(), value.into());
        state.gamerules.insert("spawn_mobs".into(), "false".into());
        let first = spawn(&mut state, "cow", [pos[0], pos[1], pos[2] + 1.0]);
        let second = spawn(&mut state, "cow", [pos[0] + 1.0, pos[1], pos[2] + 1.0]);
        let cow_type = body(&state, first).kind;
        let find_calves = |state: &TickState| {
            state
                .entities
                .slots()
                .filter(|&slot| {
                    state.entities.body(slot).kind == cow_type
                        && state.entities.row(slot).appearance.baby
                })
                .count()
        };
        let orb = |state: &TickState, id| {
            let slot = state.entities.slot_of(id)?;
            let (xp, count) = state.entities.row(slot).appearance.experience_orb?;
            Some((state.entities.pos(slot), xp, count))
        };
        let stat = |state: &TickState| state.players[&player].statistics.get_custom(AnimalsBred);
        hold(&mut state, player, "wheat", 2);
        run_tick(&mut state, &[use_animal(first)]);
        run_tick(&mut state, &[use_animal(second)]);
        assert!(state.players[&player].inventory.slots[0].is_empty());
        assert_eq!(stat(&state), 0, "feeding must not award breeding credit");

        let (mut birth_count, mut birth_tick) = (0, None);
        for _ in 0..90 {
            let (out, _, _) = run_tick(&mut state, &[]);
            birth_count = find_calves(&state);
            if birth_count != 0 {
                birth_tick = Some(out.changes);
                break;
            }
            assert!(
                !out.changes
                    .entities_spawned
                    .iter()
                    .any(|&id| orb(&state, id).is_some())
            );
        }
        let birth = birth_tick.expect("the fed cows must produce a live calf");
        assert_eq!(birth_count, 1, "mob_drops={value}: exactly one calf");
        let xp: Vec<_> = birth
            .entities_spawned
            .iter()
            .filter_map(|&id| orb(&state, id))
            .collect();
        assert_eq!(
            xp.len(),
            usize::from(value == "true"),
            "mob_drops={value}: {xp:?}"
        );
        if let [(origin, amount, count)] = xp.as_slice() {
            assert!(
                (1..=7).contains(amount) && *count == 1,
                "single breeding orb: {xp:?}"
            );
            assert!(
                [first, second].into_iter().any(|id| {
                    state.entities.pos(state.entities.slot_of(id).unwrap()) == *origin
                }),
                "orb must spawn at a parent, not between the cows: {origin:?}"
            );
        }
        assert_eq!(stat(&state), 1);
        let first_breed = "minecraft:husbandry/breed_an_animal";
        let all_breeds = "minecraft:husbandry/bred_all_animals";
        let progress = Arc::clone(&state.players[&player].advancement_progress);
        assert_eq!(progress[first_breed]["done"], true);
        assert!(
            progress[all_breeds]["criteria"]["minecraft:cow"].is_string(),
            "the vanilla cow criterion requires the actual live child"
        );

        for _ in 0..12 {
            let (out, _, _) = run_tick(&mut state, &[]);
            assert!(
                !out.changes
                    .entities_spawned
                    .iter()
                    .any(|&id| orb(&state, id).is_some()),
                "no repeated breeding orb"
            );
            assert_eq!(find_calves(&state), 1, "no second calf");
            assert_eq!(stat(&state), 1, "no second breeding credit");
            for id in [first_breed, all_breeds] {
                assert_eq!(
                    state.players[&player].advancement_progress[id],
                    progress[id]
                );
            }
        }
    }
}

#[test]
fn nest_rewards_sniffer_once_from_food_through_hatch() {
    nest_rewards("sniffer", "torchflower_seeds", "sniffer_egg", true, 6);
}

#[test]
fn nest_rewards_turtle_once_from_food_through_hatch() {
    nest_rewards("turtle", "seagrass", "turtle_egg", true, 0);
}

#[test]
fn nest_rewards_frog_once_from_food_through_hatch() {
    nest_rewards("frog", "slime_ball", "frogspawn", true, 1);
}

#[test]
fn nest_rewards_mob_drops_off_still_credits_the_breeder() {
    for (species, food, egg, offset) in [
        ("sniffer", "torchflower_seeds", "sniffer_egg", 6),
        ("turtle", "seagrass", "turtle_egg", 0),
        ("frog", "slime_ball", "frogspawn", 1),
    ] {
        nest_rewards(species, food, egg, false, offset);
    }
}

fn nest_rewards(species: &str, food: &str, egg: &str, mob_drops: bool, offset: i32) {
    use crate::boundary::BlockPos;
    use mc_data::statistics::CustomStat::AnimalsBred;

    let (mut state, player, start) = fixture_with_registry(crate::tick_tests::full_registry());
    for (rule, value) in [
        ("mob_drops", if mob_drops { "true" } else { "false" }),
        ("spawn_mobs", "false"),
        ("random_tick_speed", "0"),
    ] {
        state.gamerules.insert(rule.into(), value.into());
    }
    let home = [start[0], start[1], start[2] + 1.0];
    let [x, y, z] = home.map(|v| v.floor() as i32);
    let nest = BlockPos {
        x: x + offset,
        y,
        z,
    };
    let support = match species {
        "turtle" => {
            state
                .registry
                .blocks
                .block(&mc_data::Identifier::parse("minecraft:sand").unwrap())
                .unwrap()
                .default
                .0
        }
        "frog" => state.registry.states.water_levels[0],
        _ => state.registry.states.stone,
    };
    state
        .world
        .set_block(nest.x, y - 2, z, state.registry.states.stone);
    state.world.set_block(nest.x, y - 1, z, support);
    state.world.fold_overlay();

    let a = spawn(&mut state, species, home);
    let b = spawn(&mut state, species, [home[0], home[1], home[2] + 0.5]);
    let stat = |state: &TickState| state.players[&player].statistics.get_custom(AnimalsBred);
    let criterion = format!("minecraft:{species}");
    let all_animals = "minecraft:husbandry/bred_all_animals";
    let first_animal = "minecraft:husbandry/breed_an_animal";
    let baby_species = if species == "frog" {
        "tadpole"
    } else {
        species
    };
    let babies = |state: &TickState| {
        state
            .entities
            .slots()
            .filter(|&slot| {
                matches!(state.entities.body(slot).kind, EntityKind::Mob { type_id }
                    if state.registry.blueprint(type_id).is_some_and(|bp| bp.name.strip_prefix("minecraft:") == Some(baby_species)))
                    && (species == "frog" || state.entities.row(slot).appearance.baby)
            })
            .count()
    };
    let orb_value = |state: &TickState, id: EntityId| {
        state
            .entities
            .slot_of(id)
            .and_then(|slot| state.entities.row(slot).appearance.experience_orb)
    };
    let nest_state = |state: &TickState| {
        state
            .world
            .block_at(nest.x, y, z)
            .map(mc_world::BlockStateId)
            .filter(|&id| {
                state
                    .registry
                    .blocks
                    .by_id(id)
                    .is_some_and(|block| block.block.id.path() == egg)
            })
    };
    hold(&mut state, player, food, 2);
    run_tick(&mut state, &[use_animal(a)]);
    assert_eq!(stat(&state), 0, "feeding one parent is not courtship");
    run_tick(&mut state, &[use_animal(b)]);
    assert!(
        state.players[&player].inventory.slots[0].is_empty(),
        "{species} must eat both foods"
    );
    assert_eq!(stat(&state), 0, "feeding two parents is not breeding yet");

    let mut bred = None;
    for _ in 0..90 {
        let (out, _, _) = run_tick(&mut state, &[]);
        if row(&state, a).breed_cooldown > 0 {
            bred = Some(out.changes);
            break;
        }
    }
    let born = bred.expect("the fed pair must complete courtship");
    let xp: Vec<_> = born
        .entities_spawned
        .iter()
        .filter_map(|&id| orb_value(&state, id))
        .collect();
    let progress = &state.players[&player].advancement_progress;
    assert_eq!(
        (
            stat(&state),
            progress[first_animal]["done"].as_bool(),
            progress[all_animals]["criteria"][&criterion].is_string(),
            xp.len(),
        ),
        (1, Some(true), true, usize::from(mob_drops)),
        "{species}: courtship must grant credit and XP immediately (or only credit with mob_drops off)",
    );
    if let [(value, count)] = xp.as_slice() {
        assert!((1..=7).contains(value), "{species} breeding XP: {value}");
        assert_eq!(*count, 1);
    }
    assert_eq!(babies(&state), 0, "courtship must not spawn a live child");
    if !mob_drops {
        return;
    }
    let credited = Arc::clone(progress);
    let step = |state: &mut TickState, inputs: &[PlayerInput]| {
        let (out, _, _) = run_tick(state, inputs);
        assert!(
            !out.changes
                .entities_spawned
                .iter()
                .any(|&id| orb_value(state, id).is_some()),
            "{species}: breeding XP must not recur at laying or hatching",
        );
        assert_eq!(stat(state), 1, "{species}: repeated breeding credit");
        for id in [first_animal, all_animals] {
            assert_eq!(
                state.players[&player].advancement_progress[id],
                credited[id]
            );
        }
    };

    if species == "sniffer" {
        let egg_id = item(&state, egg);
        let drops: Vec<_> = born
            .entities_spawned
            .iter()
            .filter_map(|&id| {
                row(&state, id)
                    .item
                    .as_ref()
                    .filter(|stack| stack.item_id == egg_id)
                    .map(|stack| (id, stack.count))
            })
            .collect();
        let [(drop, 1)] = drops.as_slice() else {
            panic!("the pair must drop exactly one sniffer egg: {drops:?}");
        };
        let player_slot = state.entities.slot_of(player).unwrap();
        for _ in 0..30 {
            let Some(slot) = state.entities.slot_of(*drop) else {
                break;
            };
            state
                .entities
                .set_pos(player_slot, state.entities.pos(slot));
            step(&mut state, &[]);
        }
        assert_eq!(
            state.players[&player].inventory.slots[0].item_id, egg_id,
            "the breeder picked up the actual egg"
        );
        assert_eq!(
            state.players[&player].advancement_progress["minecraft:husbandry/obtain_sniffer_egg"]["done"],
            true,
            "picking up the egg has its own advancement, independent of breeding"
        );
        // Place away from the adult sniffers' wide collision boxes.
        state.entities.set_pos(
            player_slot,
            [f64::from(nest.x) + 0.5, f64::from(y), f64::from(z) - 0.5],
        );
        step(
            &mut state,
            &[PlayerInput::UseItemOn {
                connection: ConnectionId(1),
                hand: Hand::Main,
                position: BlockPos { y: y - 1, ..nest },
                face: 1,
                cursor: [0.5, 1.0, 0.5],
                sequence: 1,
            }],
        );
        assert!(
            state.players[&player].inventory.slots[0].is_empty(),
            "placing the actual egg consumes it"
        );
    } else {
        for _ in 0..400 {
            if nest_state(&state).is_some() {
                break;
            }
            step(&mut state, &[]);
        }
    }
    let laid = nest_state(&state).expect("the breeding result must become an egg block");
    assert_eq!(babies(&state), 0, "laying still has no live child");
    let count = match species {
        "turtle" => {
            let eggs = state
                .registry
                .blocks
                .by_id(laid)
                .unwrap()
                .properties
                .iter()
                .find(|(key, _)| key == "eggs")
                .unwrap()
                .1
                .parse::<usize>()
                .unwrap();
            state
                .gamerules
                .insert("random_tick_speed".into(), "4096".into());
            state.day_time = 15_000;
            for _ in 0..1_500 {
                step(&mut state, &[]);
                if nest_state(&state).is_none() {
                    break;
                }
            }
            eggs..=eggs
        }
        _ => {
            let phases = if species == "sniffer" { 3 } else { 1 };
            for _ in 0..phases {
                crate::tick_tests::warp_to_block_tick(&mut state, nest);
                step(&mut state, &[]);
            }
            if species == "sniffer" { 1..=1 } else { 2..=5 }
        }
    };
    assert_eq!(
        state.world.block_at(nest.x, y, z),
        Some(state.registry.states.air)
    );
    let hatched = babies(&state);
    assert!(
        count.contains(&hatched),
        "{species}: {hatched} babies from one egg block, expected {count:?}"
    );
    for _ in 0..12 {
        step(&mut state, &[]);
    }
    assert_eq!(
        babies(&state),
        hatched,
        "{species}: removed nest cannot hatch again"
    );
}

#[test]
fn sniffer_pair_drops_egg_through_gameplay() {
    let (mut state, actor, pos) = fixture();
    let a = spawn(&mut state, "sniffer", [pos[0], pos[1], pos[2] + 1.0]);
    let b = spawn(&mut state, "sniffer", [pos[0] + 1.0, pos[1], pos[2] + 1.0]);
    hold(&mut state, actor, "torchflower_seeds", 2);
    run_tick(&mut state, &[use_animal(a)]);
    run_tick(&mut state, &[use_animal(b)]);
    let player_slot = state.entities.slot_of(actor).unwrap();
    state
        .entities
        .set_pos(player_slot, [pos[0] + 20.0, pos[1], pos[2]]);
    for _ in 0..90 {
        run_tick(&mut state, &[]);
    }
    let egg = item(&state, "sniffer_egg");
    let eggs: i32 = state
        .entities
        .slots()
        .filter_map(|slot| state.entities.row(slot).item.as_ref())
        .filter(|stack| stack.item_id == egg)
        .map(|stack| stack.count)
        .sum();
    assert_eq!(eggs, 1, "breeding drops one sniffer egg item");
    assert!(
        !state
            .entities
            .slots()
            .any(|slot| state.entities.row(slot).entity_life.child_ticks > 0)
    );
}

#[test]
fn sniffer_breeding_stages_an_egg_item_instead_of_a_live_child() {
    let (mut state, _, pos) = fixture();
    let a = spawn(&mut state, "sniffer", pos);
    let b = spawn(&mut state, "sniffer", pos);
    for id in [a, b] {
        let slot = state.entities.slot_of(id).unwrap();
        state.entities.row_mut(slot).love = 540;
    }
    let type_id = match body(&state, a).kind {
        EntityKind::Mob { type_id } => type_id,
        _ => unreachable!(),
    };
    entity_life::breed(&mut state, a, b, pos, type_id);
    assert_eq!(row(&state, a).breed_cooldown, 6000);
    assert_eq!(row(&state, b).breed_cooldown, 6000);
    assert!(
        state
            .entities
            .slots()
            .filter(|slot| state.entities.row(*slot).entity_life.child_ticks > 0)
            .count()
            == 0,
        "sniffer birth lays an egg, not a live child"
    );
    let egg = item(&state, "sniffer_egg");
    assert_eq!(
        state
            .merge_life_drops
            .iter()
            .filter(|(_, stack)| stack.item_id == egg)
            .map(|(_, stack)| stack.count)
            .sum::<i32>(),
        1
    );
    assert!(state.merge_block_writes.is_empty());
}

#[test]
fn sniffer_breeding_accepts_a_carpet_in_the_midpoint_cell() {
    let (mut state, _, pos) = fixture();
    let a = spawn(&mut state, "sniffer", pos);
    let b = spawn(&mut state, "sniffer", pos);
    for id in [a, b] {
        let slot = state.entities.slot_of(id).unwrap();
        state.entities.row_mut(slot).love = 540;
    }
    let carpet = state
        .registry
        .blocks
        .block(&mc_data::Identifier::parse("minecraft:white_carpet").unwrap())
        .unwrap()
        .default
        .0;
    let cell = (
        pos[0].floor() as i32,
        pos[1].floor() as i32,
        pos[2].floor() as i32,
    );
    state.world.set_block(cell.0, cell.1, cell.2, carpet);
    state.world.fold_overlay();
    let type_id = match body(&state, a).kind {
        EntityKind::Mob { type_id } => type_id,
        _ => unreachable!(),
    };
    let mut intents = vec![Intent {
        actor: a,
        seq: 0,
        kind: IntentKind::Breed {
            partner: b,
            child_pos: pos,
            child_type: type_id,
        },
        footprint: Footprint {
            entity_reads: vec![a, b],
            entity_writes: vec![a, b],
            ..Default::default()
        },
    }];
    assert_eq!(state.merge(&mut intents), 1);
    assert_eq!(state.world.block_at(cell.0, cell.1, cell.2), Some(carpet));
    let egg = item(&state, "sniffer_egg");
    assert_eq!(
        state
            .merge_life_drops
            .iter()
            .filter(|(_, stack)| stack.item_id == egg)
            .map(|(_, stack)| stack.count)
            .sum::<i32>(),
        1
    );
}

#[test]
fn turtle_carries_eggs_home_before_laying_on_sand() {
    let (mut state, _, home) = fixture();
    let sand = state
        .registry
        .blocks
        .block(&mc_data::Identifier::parse("minecraft:sand").unwrap())
        .unwrap()
        .default
        .0;
    state
        .world
        .set_block(home[0] as i32, home[1] as i32 - 1, home[2] as i32, sand);
    state.world.fold_overlay();
    let first = spawn(&mut state, "turtle", home);
    let second = spawn(&mut state, "turtle", home);
    let away = [home[0] + 6.0, home[1], home[2]];
    for id in [first, second] {
        let slot = state.entities.slot_of(id).unwrap();
        state.entities.set_pos(slot, away);
        state.entities.row_mut(slot).love = 540;
    }
    let type_id = match body(&state, first).kind {
        EntityKind::Mob { type_id } => type_id,
        _ => unreachable!(),
    };
    let mut intents = vec![Intent {
        actor: first,
        seq: 0,
        kind: IntentKind::Breed {
            partner: second,
            child_pos: away,
            child_type: type_id,
        },
        footprint: Footprint {
            entity_reads: vec![first, second],
            entity_writes: vec![first, second],
            ..Default::default()
        },
    }];
    assert_eq!(state.merge(&mut intents), 1);
    let egg = item(&state, "turtle_egg");
    assert!(
        !state
            .merge_life_drops
            .iter()
            .any(|(_, stack)| stack.item_id == egg),
        "egg must remain with the turtle, not drop away from home"
    );
    for _ in 0..1_000 {
        run_tick(&mut state, &[]);
        let cell = state
            .world
            .block_at(home[0] as i32, home[1] as i32, home[2] as i32);
        if cell
            .and_then(|id| state.registry.blocks.by_id(mc_world::BlockStateId(id)))
            .is_some_and(|block| block.block.id.path() == "turtle_egg")
        {
            return;
        }
    }
    panic!("turtle did not return home and lay eggs");
}

#[test]
fn turtle_breeding_lays_egg_blocks_on_home_sand() {
    let (mut state, _, pos) = fixture();
    let cell = [
        pos[0].floor() as i32,
        pos[1].floor() as i32 - 1,
        pos[2].floor() as i32,
    ];
    let sand = state
        .registry
        .blocks
        .block(&mc_data::Identifier::parse("minecraft:sand").unwrap())
        .unwrap()
        .default
        .0;
    state.world.set_block(cell[0], cell[1], cell[2], sand);
    state.world.fold_overlay();
    let a = spawn(&mut state, "turtle", pos);
    let b = spawn(&mut state, "turtle", pos);
    for id in [a, b] {
        let slot = state.entities.slot_of(id).unwrap();
        state.entities.row_mut(slot).love = 540;
    }
    let type_id = match body(&state, a).kind {
        EntityKind::Mob { type_id } => type_id,
        _ => unreachable!(),
    };
    entity_life::breed(&mut state, a, b, pos, type_id);
    for _ in 0..400 {
        run_tick(&mut state, &[]);
    }
    assert!(
        state
            .world
            .block_at(cell[0], cell[1] + 1, cell[2])
            .and_then(|id| state.registry.blocks.by_id(mc_world::BlockStateId(id)))
            .is_some_and(|block| block.block.id.path() == "turtle_egg"),
        "turtle lays egg blocks on sand after nesting"
    );
    assert_eq!(
        state
            .entities
            .slots()
            .filter(|slot| state.entities.row(*slot).entity_life.child_ticks > 0)
            .count(),
        0
    );
}

#[test]
fn turtle_at_home_keeps_level_pitch_while_laying() {
    let (mut state, _, pos) = fixture();
    let cell = [
        pos[0].floor() as i32,
        pos[1].floor() as i32 - 1,
        pos[2].floor() as i32,
    ];
    let sand = state
        .registry
        .blocks
        .block(&mc_data::Identifier::parse("minecraft:sand").unwrap())
        .unwrap()
        .default
        .0;
    state.world.set_block(cell[0], cell[1], cell[2], sand);
    state.world.fold_overlay();
    let a = spawn(&mut state, "turtle", pos);
    let b = spawn(&mut state, "turtle", pos);
    for id in [a, b] {
        let slot = state.entities.slot_of(id).unwrap();
        state.entities.row_mut(slot).love = 540;
    }
    let type_id = match body(&state, a).kind {
        EntityKind::Mob { type_id } => type_id,
        _ => unreachable!(),
    };
    entity_life::breed(&mut state, a, b, pos, type_id);
    let slot = state.entities.slot_of(a).unwrap();
    state.entities.set_rot(slot, 0.0, 0.0);
    let mut laid = false;
    for tick in 0..400 {
        run_tick(&mut state, &[]);
        let [yaw, pitch, head] = state.entities.rot(slot);
        assert!(
            pitch.abs() < 0.01,
            "turtle at home keeps level pitch on tick {tick}: yaw={yaw}, pitch={pitch}, head={head}"
        );
        if state
            .world
            .block_at(cell[0], cell[1] + 1, cell[2])
            .and_then(|id| state.registry.blocks.by_id(mc_world::BlockStateId(id)))
            .is_some_and(|block| block.block.id.path() == "turtle_egg")
        {
            laid = true;
            break;
        }
    }
    assert!(laid, "turtle did not lay at home");
    for tick in 0..5 {
        run_tick(&mut state, &[]);
        let [yaw, pitch, head] = state.entities.rot(slot);
        assert!(
            pitch.abs() < 0.01,
            "turtle at rest keeps level pitch after laying on tick {tick}: yaw={yaw}, pitch={pitch}, head={head}"
        );
    }
    let views = state.entities.views();
    let view = views.get(a).expect("turtle remains in the published view");
    assert!(
        view.pitch.abs() < 0.01,
        "published turtle pitch stays level after laying: {}",
        view.pitch
    );
}

#[test]
fn frog_pair_breeds_then_lays_frogspawn_at_water() {
    let (mut state, _, pos) = fixture();
    let water_pos = [pos[0] as i32 + 2, pos[1] as i32 - 1, pos[2] as i32];
    state.world.set_block(
        water_pos[0],
        water_pos[1],
        water_pos[2],
        state.registry.states.water_levels[0],
    );
    state.world.fold_overlay();
    let first = spawn(&mut state, "frog", pos);
    let second = spawn(&mut state, "frog", pos);
    for id in [first, second] {
        let slot = state.entities.slot_of(id).unwrap();
        state.entities.row_mut(slot).love = 540;
    }
    let type_id = match body(&state, first).kind {
        EntityKind::Mob { type_id } => type_id,
        _ => unreachable!(),
    };
    let mut intents = vec![Intent {
        actor: first,
        seq: 0,
        kind: IntentKind::Breed {
            partner: second,
            child_pos: pos,
            child_type: type_id,
        },
        footprint: Footprint {
            entity_reads: vec![first, second],
            entity_writes: vec![first, second],
            ..Default::default()
        },
    }];
    assert_eq!(
        state.merge(&mut intents),
        1,
        "frog courtship must be admitted"
    );
    for _ in 0..600 {
        run_tick(&mut state, &[]);
        let cell = state
            .world
            .block_at(water_pos[0], water_pos[1] + 1, water_pos[2]);
        if cell
            .and_then(|id| state.registry.blocks.by_id(mc_world::BlockStateId(id)))
            .is_some_and(|block| block.block.id.path() == "frogspawn")
        {
            return;
        }
    }
    panic!("frog did not lay frogspawn on water");
}

#[test]
fn frog_breeding_places_frogspawn_on_nearby_water() {
    let (mut state, _, pos) = fixture();
    let water = state.registry.states.water_levels[0];
    let cell = [
        pos[0].floor() as i32 + 1,
        pos[1].floor() as i32 - 1,
        pos[2].floor() as i32,
    ];
    state.world.set_block(cell[0], cell[1], cell[2], water);
    state.world.fold_overlay();
    let a = spawn(&mut state, "frog", pos);
    let b = spawn(&mut state, "frog", pos);
    for id in [a, b] {
        let slot = state.entities.slot_of(id).unwrap();
        state.entities.row_mut(slot).love = 540;
    }
    let type_id = match body(&state, a).kind {
        EntityKind::Mob { type_id } => type_id,
        _ => unreachable!(),
    };
    entity_life::breed(&mut state, a, b, pos, type_id);
    for _ in 0..100 {
        run_tick(&mut state, &[]);
    }
    assert!(
        state
            .world
            .block_at(cell[0], cell[1] + 1, cell[2])
            .and_then(|id| state.registry.blocks.by_id(mc_world::BlockStateId(id)))
            .is_some_and(|block| block.block.id.path() == "frogspawn"),
        "pregnant frog places frogspawn beside land"
    );
    assert_eq!(
        state
            .entities
            .slots()
            .filter(|slot| state.entities.row(*slot).entity_life.child_ticks > 0)
            .count(),
        0
    );
}

#[test]
fn axolotl_tropical_fish_bucket_returns_a_water_bucket() {
    let (mut state, actor, pos) = fixture();
    let id = spawn(&mut state, "axolotl", [pos[0], pos[1], pos[2] + 1.0]);
    hold(&mut state, actor, "tropical_fish_bucket", 1);
    run_tick(&mut state, &[use_animal(id)]);
    assert!(row(&state, id).love > 0, "fed axolotl is in love");
    assert_eq!(
        state.players[&actor].inventory.slots[0].item_id,
        item(&state, "water_bucket")
    );
}

#[test]
fn axolotl_creative_feeding_keeps_the_fish_and_water_in_hand() {
    let (mut state, actor, pos) = fixture();
    let id = spawn(&mut state, "axolotl", [pos[0], pos[1], pos[2] + 1.0]);
    state.players.get_mut(&actor).unwrap().game_mode = crate::commands::GameMode::Creative;
    hold(&mut state, actor, "tropical_fish_bucket", 1);
    let before = state.players[&actor].inventory.slots.clone();
    run_tick(&mut state, &[use_animal(id)]);
    assert!(row(&state, id).love > 0);
    assert_eq!(state.players[&actor].inventory.slots, before);
}

#[test]
fn axolotl_stacked_fish_buckets_keep_a_water_bucket_remainder() {
    let (mut state, actor, pos) = fixture();
    let id = spawn(&mut state, "axolotl", [pos[0], pos[1], pos[2] + 1.0]);
    hold(&mut state, actor, "tropical_fish_bucket", 2);
    run_tick(&mut state, &[use_animal(id)]);
    let fish = item(&state, "tropical_fish_bucket");
    let water = item(&state, "water_bucket");
    let (fish_total, water_total): (i32, i32) =
        state.players[&actor]
            .inventory
            .slots
            .iter()
            .fold((0, 0), |(f, w), stack| {
                (
                    f + (stack.item_id == fish) as i32 * stack.count,
                    w + (stack.item_id == water) as i32 * stack.count,
                )
            });
    assert_eq!((fish_total, water_total), (1, 1));
}

#[test]
fn pandas_without_any_bamboo_cannot_breed() {
    // Separate negative control: without a single bamboo block the pair
    // cannot breed (the fixture clears the area to air).
    let (mut state, _, pos) = fixture();
    let a = spawn(&mut state, "panda", pos);
    let b = spawn(&mut state, "panda", [pos[0] + 1.0, pos[1], pos[2]]);
    for id in [a, b] {
        let slot = state.entities.slot_of(id).unwrap();
        let row = state.entities.row_mut(slot);
        row.love = 540;
    }
    // Species prerequisites pass: feeding into love is not bamboo-gated in
    // Java. The birth gate is what fails without a plant, in both
    // orientations.
    assert!(entity_life::can_breed(
        &state,
        body(&state, a),
        row(&state, a)
    ));
    let type_id = match body(&state, a).kind {
        EntityKind::Mob { type_id } => type_id,
        _ => unreachable!(),
    };
    assert!(!entity_life::breeding::valid(&state, a, b, type_id));
    assert!(!entity_life::breeding::valid(&state, b, a, type_id));
}

#[test]
fn pandas_need_one_bamboo_within_seven_blocks_to_breed() {
    // Java 26.3 stock (`Panda.PandaBreedGoal.canFindBamboo` in server-26.3.jar):
    // the first bamboo block at dx,dz in [-7, 7] and dy in [0, 2] from the
    // panda's block position makes the goal usable — there is no count of
    // eight (that is the Bedrock rule: eight plants within five blocks).
    let (mut state, _, pos) = fixture();
    let a = spawn(&mut state, "panda", pos);
    let b = spawn(&mut state, "panda", [pos[0] + 1.0, pos[1], pos[2]]);
    for id in [a, b] {
        let slot = state.entities.slot_of(id).unwrap();
        let row = state.entities.row_mut(slot);
        row.love = 540;
    }
    let bamboo = state
        .registry
        .blocks
        .block(&mc_data::Identifier::parse("minecraft:bamboo").unwrap())
        .unwrap()
        .default
        .0;
    let air = state.registry.states.air;
    let cell = [
        pos[0].floor() as i32,
        pos[1].floor() as i32,
        pos[2].floor() as i32,
    ];
    let place = |state: &mut TickState, offsets: &[[i32; 3]]| {
        for offset in offsets {
            state.world.set_block(
                cell[0] + offset[0],
                cell[1] + offset[1],
                cell[2] + offset[2],
                bamboo,
            );
        }
        state.world.fold_overlay();
    };
    let clear = |state: &mut TickState, offsets: &[[i32; 3]]| {
        for offset in offsets {
            state.world.set_block(
                cell[0] + offset[0],
                cell[1] + offset[1],
                cell[2] + offset[2],
                air,
            );
        }
        state.world.fold_overlay();
    };
    let type_id = match body(&state, a).kind {
        EntityKind::Mob { type_id } => type_id,
        _ => unreachable!(),
    };
    // Java asks the breeding goal's own panda (`PandaBreedGoal.canUse`):
    // only the actor's surroundings gate the birth, in either orientation.
    let valid_ab = |state: &TickState| entity_life::breeding::valid(state, a, b, type_id);
    let valid_ba = |state: &TickState| entity_life::breeding::valid(state, b, a, type_id);

    // 0 blocks: no bamboo anywhere near — neither orientation breeds.
    assert!(!valid_ab(&state) && !valid_ba(&state));
    // 1 block at the first panda's own cell: the stock minimum suffices.
    place(&mut state, &[[0, 0, 0]]);
    assert!(valid_ab(&state));
    clear(&mut state, &[[0, 0, 0]]);
    // 7 blocks (the original test's arrangement): still suffices in Java.
    let seven: [[i32; 3]; 7] = [
        [-3, 0, 2],
        [-2, 0, 2],
        [-1, 0, 2],
        [0, 0, 2],
        [1, 0, 2],
        [2, 0, 2],
        [3, 0, 2],
    ];
    place(&mut state, &seven);
    assert!(valid_ab(&state));
    // 8 blocks: original quantity, kept as a control — still breeds.
    place(&mut state, &[[4, 0, 2]]);
    assert!(valid_ab(&state));
    clear(&mut state, &seven);
    clear(&mut state, &[[4, 0, 2]]);
    // Boundary corner dx=7, dy=2, dz=7 for the actor: inside, breeds.
    place(&mut state, &[[7, 2, 7]]);
    assert!(valid_ab(&state));
    clear(&mut state, &[[7, 2, 7]]);
    // Bamboo only within the actor's scan (dx=-7 for a is -8 for b): the
    // a-actor birth succeeds, the b-actor birth does not.
    place(&mut state, &[[-7, 0, -7]]);
    assert!(valid_ab(&state));
    assert!(!valid_ba(&state));
    clear(&mut state, &[[-7, 0, -7]]);
    // Mirror orientation: bamboo only within b's scan (dx=8 for a).
    place(&mut state, &[[8, 0, 0]]);
    assert!(!valid_ab(&state));
    assert!(valid_ba(&state));
    clear(&mut state, &[[8, 0, 0]]);
    // One block further out on z: outside both scans.
    place(&mut state, &[[0, 0, 8]]);
    assert!(!valid_ab(&state) && !valid_ba(&state));
    clear(&mut state, &[[0, 0, 8]]);
    // Below feet (dy=-1): the stock scan only looks at dy 0..=2.
    place(&mut state, &[[0, -1, 0]]);
    assert!(!valid_ab(&state) && !valid_ba(&state));
    clear(&mut state, &[[0, -1, 0]]);
    // Three above (dy=3): outside the stock scan.
    place(&mut state, &[[0, 3, 0]]);
    assert!(!valid_ab(&state) && !valid_ba(&state));
    clear(&mut state, &[[0, 3, 0]]);
    // The bamboo gate must not bypass the other breeding conditions: with
    // a valid plant for the actor, each broken condition still refuses.
    place(&mut state, &[[0, 0, 0]]);
    assert!(valid_ab(&state));
    let b_slot = state.entities.slot_of(b).unwrap();
    state.entities.row_mut(b_slot).love = 0;
    assert!(!valid_ab(&state));
    state.entities.row_mut(b_slot).love = 540;
    let a_slot = state.entities.slot_of(a).unwrap();
    state.entities.row_mut(a_slot).breed_cooldown = 1;
    assert!(!valid_ab(&state));
    state.entities.row_mut(a_slot).breed_cooldown = 0;
    state
        .entities
        .set_pos(b_slot, [pos[0] + 3.0, pos[1], pos[2]]);
    assert!(!valid_ab(&state));
    state
        .entities
        .set_pos(b_slot, [pos[0] + 1.0, pos[1], pos[2]]);
    assert!(valid_ab(&state));
}

/// Fed-panda scenario shared by the 0/1/8-block tests: settle the pair for
/// 90 ticks, place bamboo at the given offsets from the first panda's
/// actual cell, bring the partner and the player next to it, and feed both
/// pandas — asserting the held bamboo is spent and love starts (Java
/// feeding is not bamboo-gated) — then run 90 more ticks. Returns whether
/// a cub was produced.
fn fed_pandas_cub_with_bamboo_at(offsets: &[[i32; 3]]) -> bool {
    let (mut state, actor, pos) = fixture();
    let a = spawn(&mut state, "panda", [pos[0], pos[1], pos[2] + 1.0]);
    let b = spawn(&mut state, "panda", [pos[0] + 1.0, pos[1], pos[2] + 1.0]);
    for _ in 0..90 {
        run_tick(&mut state, &[]);
    }
    let bamboo = state
        .registry
        .blocks
        .block(&mc_data::Identifier::parse("minecraft:bamboo").unwrap())
        .unwrap()
        .default
        .0;
    let p = state.entities.pos(state.entities.slot_of(a).unwrap());
    let cell = [
        p[0].floor() as i32,
        p[1].floor() as i32,
        p[2].floor() as i32,
    ];
    for offset in offsets {
        state.world.set_block(
            cell[0] + offset[0],
            cell[1] + offset[1],
            cell[2] + offset[2],
            bamboo,
        );
    }
    state.world.fold_overlay();
    let b_slot = state.entities.slot_of(b).unwrap();
    state.entities.set_pos(b_slot, [p[0] + 0.5, p[1], p[2]]);
    let player_slot = state.entities.slot_of(actor).unwrap();
    state.entities.set_pos(player_slot, p);
    hold(&mut state, actor, "bamboo", 2);
    run_tick(&mut state, &[use_animal(a)]);
    run_tick(&mut state, &[use_animal(b)]);
    assert_eq!(state.players[&actor].inventory.slots[0].count, 0);
    assert!(row(&state, a).love > 0 && row(&state, b).love > 0);
    for _ in 0..90 {
        run_tick(&mut state, &[]);
    }
    state
        .entities
        .slots()
        .any(|slot| state.entities.row(slot).entity_life.child_ticks > 0)
}

#[test]
fn fed_pandas_without_bamboo_enter_love_but_produce_no_cub() {
    // Java: bamboo is spent and both pandas enter love, but with no plant
    // in the breeding panda's scan no cub is born.
    assert!(!fed_pandas_cub_with_bamboo_at(&[]));
}

#[test]
fn fed_pandas_with_one_bamboo_block_produce_a_cub() {
    // Stock minimum end to end.
    assert!(fed_pandas_cub_with_bamboo_at(&[[1, 0, 1]]));
}

#[test]
fn fed_pandas_with_eight_bamboo_blocks_produce_a_cub() {
    // Original quantity and arrangement, kept as a control.
    let eight: [[i32; 3]; 8] = [
        [1, 0, 1],
        [1, 1, 1],
        [1, 2, 1],
        [1, 3, 1],
        [2, 0, 1],
        [2, 1, 1],
        [2, 2, 1],
        [2, 3, 1],
    ];
    assert!(fed_pandas_cub_with_bamboo_at(&eight));
}

#[test]
fn trader_llamas_breed_hay_with_llamas_into_llamas() {
    let (mut state, actor, pos) = fixture();
    let trader = spawn(&mut state, "trader_llama", pos);
    let llama = spawn(&mut state, "llama", [pos[0] + 1.0, pos[1], pos[2]]);
    for id in [trader, llama] {
        let max = state
            .registry
            .blueprint(match body(&state, id).kind {
                EntityKind::Mob { type_id } => type_id,
                _ => unreachable!(),
            })
            .unwrap()
            .params
            .max_health;
        let slot = state.entities.slot_of(id).unwrap();
        let row = state.entities.row_mut(slot);
        row.entity_life.tamed = true;
        row.health = max;
    }
    hold(&mut state, actor, "hay_block", 2);
    run_tick(&mut state, &[use_animal(trader)]);
    run_tick(&mut state, &[use_animal(llama)]);
    assert!(row(&state, trader).love > 0, "fed trader llama is in love");
    assert!(row(&state, llama).love > 0, "fed llama is in love");
    let trader_type = match body(&state, trader).kind {
        EntityKind::Mob { type_id } => type_id,
        _ => unreachable!(),
    };
    let llama_type = match body(&state, llama).kind {
        EntityKind::Mob { type_id } => type_id,
        _ => unreachable!(),
    };
    let child = entity_life::breeding::offspring(&state.registry, trader_type, llama_type);
    assert_eq!(child, Some(llama_type));
    assert!(entity_life::breeding::offspring(&state.registry, trader_type, trader_type).is_some());
    for _ in 0..90 {
        run_tick(&mut state, &[]);
    }
    assert!(
        state.entities.slots().any(|slot| {
            state.entities.body(slot).kind
                == EntityKind::Mob {
                    type_id: llama_type,
                }
                && state.entities.row(slot).entity_life.child_ticks > 0
        }),
        "trader and ordinary llama produce a llama"
    );
}

#[test]
fn sitting_cat_breeds_with_a_standing_partner_but_not_two_sitting() {
    let (mut state, actor, pos) = fixture();
    let a = spawn(&mut state, "cat", pos);
    let b = spawn(&mut state, "cat", [pos[0] + 1.0, pos[1], pos[2]]);
    let owner = state
        .entities
        .row(state.entities.slot_of(actor).unwrap())
        .uuid;
    for id in [a, b] {
        let slot = state.entities.slot_of(id).unwrap();
        let row = state.entities.row_mut(slot);
        row.entity_life.tamed = true;
        row.entity_life.taming.owner = Some(owner);
    }
    let slot = state.entities.slot_of(a).unwrap();
    state.entities.row_mut(slot).entity_life.sitting = true;
    // A sitting cat still accepts breeding fish into love.
    hold(&mut state, actor, "cod", 2);
    run_tick(&mut state, &[use_animal(a)]);
    run_tick(&mut state, &[use_animal(b)]);
    assert!(row(&state, a).love > 0, "sitting cat enters love");
    assert!(row(&state, b).love > 0, "standing cat enters love");
    let type_id = match body(&state, a).kind {
        EntityKind::Mob { type_id } => type_id,
        _ => unreachable!(),
    };
    let slot = state.entities.slot_of(b).unwrap();
    state.entities.row_mut(slot).entity_life.sitting = true;
    for _ in 0..65 {
        run_tick(&mut state, &[]);
    }
    assert!(!entity_life::breeding::valid(&state, a, b, type_id));
    state.entities.row_mut(slot).entity_life.sitting = false;
    for _ in 0..90 {
        run_tick(&mut state, &[]);
    }
    assert!(
        state.entities.slots().any(|slot| {
            state.entities.body(slot).kind == EntityKind::Mob { type_id }
                && state.entities.row(slot).entity_life.child_ticks > 0
        }),
        "a sitting cat and standing partner produce a kitten"
    );
}

#[test]
fn ordered_cat_sits_again_after_water_clears_without_losing_its_order() {
    use mc_data::entity_data_value::EntityDataValue;

    let (mut state, actor, [x, y, z]) = fixture();
    let owner = row(&state, actor).uuid;
    // A cat straddles the east cell, but its centre remains dry.
    let cat_pos = [x + 0.45, y, z];
    let ordered = spawn(&mut state, "cat", cat_pos);
    let standing = spawn(&mut state, "cat", [x + 1.0, y, z + 1.0]);
    for (entity, sitting) in [(ordered, true), (standing, false)] {
        let slot = state.entities.slot_of(entity).unwrap();
        let life = &mut state.entities.row_mut(slot).entity_life;
        life.tamed = true;
        life.taming.owner = Some(owner);
        life.sitting = sitting;
        crate::taming::sync(&mut state, slot);
    }
    state.tick_control.set_frozen(true);
    run_tick(&mut state, &[]);
    let air = state.registry.states.air;
    let water = state.registry.states.water;
    let lava = state
        .registry
        .blocks
        .block(&mc_data::Identifier::parse("minecraft:lava").unwrap())
        .unwrap()
        .default
        .0;
    let [bx, by, bz] = [x.floor() as i32 + 1, y as i32, z.floor() as i32];
    for (block, expected, changed) in [
        (air, 5, Some(false)),
        (water, 4, Some(true)),
        (water, 4, Some(false)),
        (air, 5, Some(true)),
        (lava, 5, None),
    ] {
        state.world.set_block(bx, by, bz, block);
        state.world.set_block(bx, by, bz + 1, block);
        let (out, _, _) = run_tick(&mut state, &[]);
        for (id, flags) in [(ordered, expected), (standing, 4)] {
            let view = out.snapshot.entities.get(id).unwrap();
            assert_eq!(
                view.appearance.extra.iter().find(|(index, _)| *index == 18),
                Some(&(18, EntityDataValue::Byte(flags))),
                "wrong visible pose for {id:?} at block state {block}"
            );
        }
        // Lava can publish independent fire metadata; only its sitting bit
        // is a control here. Water entry/exit must publish exactly the pose
        // changes, and a steady water tick must not publish another one.
        if let Some(changed) = changed {
            let deltas = &out.changes.entities_appearance_changed;
            assert_eq!(
                deltas.contains(&ordered),
                changed,
                "unexpected appearance delta at block {block} with sit byte {expected}"
            );
            assert!(!deltas.contains(&standing));
        }
        assert!(row(&state, ordered).entity_life.sitting);
        assert_eq!(
            state.entities.pos(state.entities.slot_of(ordered).unwrap()),
            cat_pos,
            "reconciling the pose does not move an entity during freeze"
        );
    }
}

/// Resident-inactive simulation columns must not pay cold-row admission work
/// in the entity-life passes, while active controls keep their clocks and
/// selection work.
#[test]
fn inactive_entity_life_admission_skips_cold_rows_for_resident_inactive_mobs() {
    use crate::boundary::ChunkPos;

    let (mut state, _actor, pos) = fixture();
    state.gamerules.insert("spawn_mobs".into(), "false".into());
    state.config_view_distance = 3;
    let chunk_at = |p: [f64; 3]| ChunkPos {
        x: (p[0].floor() as i32).div_euclid(16),
        z: (p[2].floor() as i32).div_euclid(16),
    };
    let player_chunk = chunk_at(pos);
    let far_chunk = ChunkPos {
        x: player_chunk.x + 4,
        z: player_chunk.z,
    };
    let owner = crate::forceload::owner(far_chunk);
    state.tickets.insert(owner.clone(), (far_chunk, 0));
    state.world.ensure_blocking(&state.desired_chunks());
    assert!(
        state.world.has_chunk(far_chunk.x, far_chunk.z),
        "ticket must make the far column resident before spawning"
    );
    let clocked_cow = |state: &mut TickState, at: [f64; 3]| -> EntityId {
        let id = spawn(state, "cow", at);
        let slot = state.entities.slot_of(id).unwrap();
        state.entities.set_ground(slot, true);
        let row = state.entities.row_mut(slot);
        row.controls.no_ai = true;
        row.love = 500;
        row.breed_cooldown = 200;
        id
    };
    let inert_zombie = |state: &mut TickState, at: [f64; 3]| -> EntityId {
        let id = spawn(state, "zombie", at);
        let slot = state.entities.slot_of(id).unwrap();
        state.entities.set_ground(slot, true);
        let row = state.entities.row_mut(slot);
        row.controls.no_ai = true;
        row.persistent = true;
        id
    };
    let control = clocked_cow(&mut state, [pos[0] + 2.0, pos[1], pos[2] + 2.0]);
    let control_zombie = inert_zombie(&mut state, [pos[0] - 2.0, pos[1], pos[2] - 2.0]);
    let control_chunk = chunk_at(state.entities.pos(state.entities.slot_of(control).unwrap()));
    let mut far = Vec::new();
    for i in 0..64_u32 {
        let x = f64::from(far_chunk.x) * 16.0 + 2.0 + f64::from(i % 8) * 1.5;
        let z = f64::from(far_chunk.z) * 16.0 + 2.0 + f64::from(i / 8) * 1.5;
        far.push(clocked_cow(&mut state, [x, pos[1], z]));
    }
    let mut far_zombies = Vec::new();
    for i in 0..16_u32 {
        let x = f64::from(far_chunk.x) * 16.0 + 2.0 + f64::from(i % 4) * 3.0;
        let z = f64::from(far_chunk.z) * 16.0 + 2.0 + f64::from(i / 4) * 3.0;
        far_zombies.push(inert_zombie(&mut state, [x, pos[1], z]));
    }
    let active_before = (
        row(&state, control).love,
        row(&state, control).breed_cooldown,
    );
    let far_before: Vec<_> = far
        .iter()
        .map(|&id| (row(&state, id).love, row(&state, id).breed_cooldown))
        .collect();
    run_tick(&mut state, &[]);
    assert!(
        state.world.is_active(far_chunk.x, far_chunk.z),
        "ticketed far column must be active before the transition"
    );
    assert!(
        state.world.has_chunk(far_chunk.x, far_chunk.z),
        "ticketed far column stays resident"
    );
    assert_eq!(
        (
            row(&state, control).love,
            row(&state, control).breed_cooldown
        ),
        (active_before.0 - 1, active_before.1 - 1),
        "local active control must advance while the far cohort is active"
    );
    for (index, &id) in far.iter().enumerate() {
        assert_eq!(
            (row(&state, id).love, row(&state, id).breed_cooldown),
            (far_before[index].0 - 1, far_before[index].1 - 1),
            "far cohort {index} must advance while its chunk is ticketed active"
        );
    }
    assert!(
        state.entities.slot_of(control_zombie).is_some()
            && far_zombies
                .iter()
                .all(|&id| state.entities.slot_of(id).is_some()),
        "local and far zombies must remain after the active tick"
    );
    let far_active_state: Vec<_> = far
        .iter()
        .map(|&id| (row(&state, id).love, row(&state, id).breed_cooldown))
        .collect();
    let far_pos: Vec<_> = far
        .iter()
        .map(|&id| {
            let slot = state
                .entities
                .slot_of(id)
                .expect("far mob retains identity");
            state.entities.pos(slot)
        })
        .collect();
    let control_active_state = (
        row(&state, control).love,
        row(&state, control).breed_cooldown,
    );
    state.tickets.remove(&owner);
    run_tick(&mut state, &[]);
    assert!(
        state.world.has_chunk(far_chunk.x, far_chunk.z),
        "removing the ticket must leave the far column resident in view demand"
    );
    assert!(
        !state.world.is_active(far_chunk.x, far_chunk.z),
        "removing the ticket must move the resident far column out of simulation"
    );
    assert!(
        state.world.is_active(control_chunk.x, control_chunk.z),
        "local control stays in the active simulation radius"
    );
    assert!(
        state.entities.slot_of(control_zombie).is_some()
            && far_zombies
                .iter()
                .all(|&id| state.entities.slot_of(id).is_some()),
        "local and far zombies must remain resident after the transition"
    );
    assert_eq!(
        (
            row(&state, control).love,
            row(&state, control).breed_cooldown
        ),
        (control_active_state.0 - 1, control_active_state.1 - 1),
        "local active control must keep advancing on the transition tick"
    );
    for (index, &id) in far.iter().enumerate() {
        let slot = state
            .entities
            .slot_of(id)
            .expect("far mob remains resident-inactive");
        assert_eq!(
            (row(&state, id).love, row(&state, id).breed_cooldown),
            far_active_state[index],
            "resident-inactive far mob {index} must freeze its clocks on transition"
        );
        assert_eq!(
            state.entities.pos(slot),
            far_pos[index],
            "resident-inactive far mob {index} must freeze its position on transition"
        );
    }
    let control_before_measure = (
        row(&state, control).love,
        row(&state, control).breed_cooldown,
    );
    // Pre-drain motion hints so the measured advance counts its admission loop only.
    state.entities.prepare_motion_hints(&state.registry);
    let _ = crate::entities::take_cold_row_reads();
    entity_life::advance(&mut state);
    let reads_with_far = crate::entities::take_cold_row_reads();
    assert_eq!(
        (
            row(&state, control).love,
            row(&state, control).breed_cooldown
        ),
        (control_before_measure.0 - 1, control_before_measure.1 - 1),
        "local positive control must advance during the measured advance"
    );
    for (index, &id) in far.iter().enumerate() {
        let slot = state
            .entities
            .slot_of(id)
            .expect("far mob remains resident-inactive");
        assert_eq!(
            (row(&state, id).love, row(&state, id).breed_cooldown),
            far_active_state[index],
            "resident-inactive far mob {index} must keep frozen clocks"
        );
        assert_eq!(
            state.entities.pos(slot),
            far_pos[index],
            "resident-inactive far mob {index} must keep its frozen position"
        );
    }
    let _ = crate::entities::take_cold_row_reads();
    crate::entity_life::drowning::tick(&mut state, &mut crate::boundary::ChangeSet::default());
    let drowning_with_far = crate::entities::take_cold_row_reads();
    assert!(
        state.entities.slot_of(control_zombie).is_some()
            && far_zombies
                .iter()
                .all(|&id| state.entities.slot_of(id).is_some()),
        "drowning pass must retain local and resident-inactive zombies"
    );
    for &id in far.iter().chain(far_zombies.iter()) {
        let slot = state.entities.slot_of(id).unwrap();
        state.remove_entity(slot);
    }
    assert!(
        far.iter()
            .chain(far_zombies.iter())
            .all(|&id| state.entities.slot_of(id).is_none()),
        "far cohorts removed for the control-only work baseline"
    );
    let control_before_control_only = (
        row(&state, control).love,
        row(&state, control).breed_cooldown,
    );
    state.entities.prepare_motion_hints(&state.registry);
    let _ = crate::entities::take_cold_row_reads();
    entity_life::advance(&mut state);
    let reads_control_only = crate::entities::take_cold_row_reads();
    assert_eq!(
        (
            row(&state, control).love,
            row(&state, control).breed_cooldown
        ),
        (
            control_before_control_only.0 - 1,
            control_before_control_only.1 - 1
        ),
        "local positive control must advance on the control-only baseline"
    );
    assert!(
        reads_control_only > 0,
        "local active control must produce observable cold-row admission work"
    );
    assert_eq!(
        reads_with_far, reads_control_only,
        "resident-inactive MOTION_LIFE rows must not add cold-row admission reads \
         (with far: {reads_with_far}, control only: {reads_control_only})"
    );
    let _ = crate::entities::take_cold_row_reads();
    crate::entity_life::drowning::tick(&mut state, &mut crate::boundary::ChangeSet::default());
    let drowning_control_only = crate::entities::take_cold_row_reads();
    assert!(
        drowning_control_only > 0,
        "local active zombie must produce observable cold-row drowning work"
    );
    assert_eq!(
        drowning_with_far, drowning_control_only,
        "resident-inactive zombie rows must not add cold-row drowning-admission reads \
         (with far: {drowning_with_far}, control only: {drowning_control_only})"
    );
}

fn sound_event(
    events: &[crate::boundary::EntityEvent],
    entity: EntityId,
    sound: &'static str,
) -> Option<(i32, f32, f32, [f64; 3])> {
    events.iter().find_map(|event| match event {
        crate::boundary::EntityEvent::Sound {
            entity: owner,
            sound: played,
            position,
            source,
            volume,
            pitch,
            ..
        } if *owner == entity && *played == sound => Some((*source, *volume, *pitch, *position)),
        _ => None,
    })
}

fn heart_event(events: &[crate::boundary::EntityEvent], entity: EntityId) -> bool {
    events.iter().any(|event| {
        matches!(
            event,
            crate::boundary::EntityEvent::Status {
                entity: owner,
                event: 18
            } if *owner == entity
        )
    })
}

fn eating_sound(
    events: &[crate::boundary::EntityEvent],
    entity: EntityId,
) -> Option<(&'static str, i32, f32, f32, [f64; 3])> {
    events.iter().find_map(|event| match event {
        crate::boundary::EntityEvent::Sound {
            entity: owner,
            sound,
            position,
            source,
            volume,
            pitch,
            ..
        } if *owner == entity && (*sound).ends_with(".eat") => {
            Some((*sound, *source, *volume, *pitch, *position))
        }
        _ => None,
    })
}

#[test]
fn adult_feeding_broadcasts_hearts_and_eating_sound_once_and_babies_only_eat() {
    let (mut state, actor, pos) = fixture();
    let pig = spawn(&mut state, "pig", [pos[0], pos[1], pos[2] + 1.0]);
    let actor_uuid = state
        .entities
        .row(state.entities.slot_of(actor).unwrap())
        .uuid;
    hold(&mut state, actor, "carrot", 1);
    let (out, _, _) = run_tick(&mut state, &[use_animal(pig)]);
    assert!(heart_event(&out.changes.entity_events, pig));
    assert_eq!(
        eating_sound(&out.changes.entity_events, pig)
            .map(|(sound, source, volume, pitch, _)| { (sound, source, volume, pitch) }),
        Some(("minecraft:entity.pig.eat", 6, 1.0, 1.0))
    );
    assert!(state.players[&actor].inventory.slots[0].is_empty());
    assert!(row(&state, pig).love > 0 && row(&state, pig).love <= entity_life::LOVE_TICKS);
    assert_eq!(
        row(&state, pig).entity_life.taming.love_cause,
        Some(actor_uuid)
    );

    // Vanilla's heart particles are client-side; no periodic 18 event follows.
    let (out, _, _) = run_tick(&mut state, &[]);
    assert!(!heart_event(&out.changes.entity_events, pig));

    let (mut state, actor, pos) = fixture();
    let pig = spawn(&mut state, "pig", [pos[0], pos[1], pos[2] + 1.0]);
    entity_life::make_child(&mut state, pig);
    let child_before = row(&state, pig).entity_life.child_ticks;
    hold(&mut state, actor, "carrot", 1);
    let (out, _, _) = run_tick(&mut state, &[use_animal(pig)]);
    assert!(!heart_event(&out.changes.entity_events, pig));
    assert_eq!(
        eating_sound(&out.changes.entity_events, pig)
            .map(|(sound, source, volume, pitch, _)| { (sound, source, volume, pitch) }),
        Some(("minecraft:entity.baby_pig.eat", 6, 1.0, 1.0))
    );
    assert!(state.players[&actor].inventory.slots[0].is_empty());
    assert!(row(&state, pig).entity_life.child_ticks < child_before);
    assert_eq!(row(&state, pig).love, 0);
}

#[test]
fn ineligible_feeding_is_silent_and_silent_entities_suppress_only_sounds() {
    for (name, setup) in [("in love", 0_u8), ("cooldown", 1_u8), ("wrong food", 2_u8)] {
        let (mut state, actor, pos) = fixture();
        let pig = spawn(&mut state, "pig", [pos[0], pos[1], pos[2] + 1.0]);
        let pig_slot = state.entities.slot_of(pig).unwrap();
        match setup {
            0 => state.entities.row_mut(pig_slot).love = 300,
            1 => state.entities.row_mut(pig_slot).breed_cooldown = 6000,
            _ => {}
        }
        hold(
            &mut state,
            actor,
            if setup == 2 { "wheat" } else { "carrot" },
            1,
        );
        let (out, _, _) = run_tick(&mut state, &[use_animal(pig)]);
        assert!(
            !heart_event(&out.changes.entity_events, pig),
            "{name} must not broadcast hearts"
        );
        assert!(
            eating_sound(&out.changes.entity_events, pig).is_none(),
            "{name} must not play an eating sound"
        );
        assert_eq!(
            state.players[&actor].inventory.slots[0].count, 1,
            "{name} must not consume food"
        );
    }

    let (mut state, actor, pos) = fixture();
    let pig = spawn(&mut state, "pig", [pos[0], pos[1], pos[2] + 1.0]);
    let pig_slot = state.entities.slot_of(pig).unwrap();
    mc_nbt::write_named(
        &mut state.entities.row_mut(pig_slot).opaque_entity_fields,
        "",
        &mc_nbt::Tag::Compound(vec![("Silent".into(), mc_nbt::Tag::Byte(1))]),
    )
    .unwrap();
    hold(&mut state, actor, "carrot", 1);
    let (out, _, _) = run_tick(&mut state, &[use_animal(pig)]);
    assert!(heart_event(&out.changes.entity_events, pig));
    assert!(eating_sound(&out.changes.entity_events, pig).is_none());
    assert!(state.players[&actor].inventory.slots[0].is_empty());
    assert!(row(&state, pig).love > 0);
}

#[test]
fn feeding_species_tables_emit_vanilla_eating_sounds() {
    type FeedingCase = (&'static str, bool, bool, Option<(&'static str, f32)>);
    let cases: &[FeedingCase] = &[
        ("pig", false, false, Some(("minecraft:entity.pig.eat", 1.0))),
        (
            "pig",
            true,
            false,
            Some(("minecraft:entity.baby_pig.eat", 1.0)),
        ),
        ("cat", false, false, Some(("minecraft:entity.cat.eat", 1.0))),
        (
            "cat",
            true,
            false,
            Some(("minecraft:entity.baby_cat.eat", 1.0)),
        ),
        ("fox", false, false, Some(("minecraft:entity.fox.eat", 1.0))),
        (
            "frog",
            false,
            false,
            Some(("minecraft:entity.frog.eat", 2.0)),
        ),
        (
            "goat",
            false,
            false,
            Some(("minecraft:entity.goat.eat", 1.0)),
        ),
        (
            "goat",
            false,
            true,
            Some(("minecraft:entity.goat.screaming.eat", 1.0)),
        ),
        (
            "armadillo",
            false,
            false,
            Some(("minecraft:entity.armadillo.eat", 1.0)),
        ),
        (
            "sniffer",
            false,
            false,
            Some(("minecraft:entity.sniffer.eat", 1.0)),
        ),
        (
            "nautilus",
            false,
            false,
            Some(("minecraft:entity.nautilus.eat", 1.0)),
        ),
        (
            "nautilus",
            true,
            false,
            Some(("minecraft:entity.baby_nautilus.eat", 1.0)),
        ),
        (
            "zombie_nautilus",
            false,
            false,
            Some(("minecraft:entity.zombie_nautilus.eat", 1.0)),
        ),
        (
            "camel",
            false,
            false,
            Some(("minecraft:entity.camel.eat", 1.0)),
        ),
        (
            "camel_husk",
            false,
            false,
            Some(("minecraft:entity.camel_husk.eat", 1.0)),
        ),
        (
            "strider",
            false,
            false,
            Some(("minecraft:entity.strider.eat", 1.0)),
        ),
        ("cow", false, false, None),
        ("sheep", false, false, None),
        ("chicken", true, false, None),
    ];
    let (mut state, _, pos) = fixture();
    for &(species, baby, screaming, expected) in cases {
        let id = spawn(&mut state, species, pos);
        let slot = state.entities.slot_of(id).unwrap();
        if baby {
            entity_life::make_child(&mut state, id);
        }
        if screaming {
            state.entities.row_mut(slot).special_mob = Some(Box::new(
                crate::special_mobs::Retained::Goat(crate::goat::Goat {
                    phase: crate::goat::Phase::Idle(0),
                    screaming: true,
                    left: true,
                    right: true,
                }),
            ));
        }
        let at = state.entities.pos(slot);
        state.hostile.events.clear();
        entity_life::feed(&mut state, id);
        let events = std::mem::take(&mut state.hostile.events);
        let got = eating_sound(&events, id);
        match expected {
            Some((sound, volume)) => {
                let (got_sound, source, got_volume, pitch, position) =
                    got.unwrap_or_else(|| panic!("{species} must play {sound}"));
                assert_eq!(got_sound, sound, "{species}");
                assert_eq!(source, 6, "{species}");
                assert_eq!(got_volume, volume, "{species}");
                assert_eq!(pitch, 1.0, "{species}");
                assert_eq!(position, at, "{species}");
            }
            None => assert!(got.is_none(), "{species} must stay silent: {got:?}"),
        }
        if baby {
            assert!(!heart_event(&events, id), "{species} baby");
            assert_eq!(row(&state, id).love, 0, "{species} baby");
        } else {
            assert!(heart_event(&events, id), "{species} adult hearts");
            assert_eq!(
                row(&state, id).love,
                entity_life::LOVE_TICKS,
                "{species} adult love"
            );
        }
    }
}

#[test]
fn breeding_broadcasts_actor_only_hearts_for_live_and_egg_births() {
    for species in ["cow", "frog", "turtle"] {
        let (mut state, _, pos) = fixture();
        let a = spawn(&mut state, species, pos);
        let b = spawn(&mut state, species, [pos[0] + 1.0, pos[1], pos[2]]);
        for id in [a, b] {
            let slot = state.entities.slot_of(id).unwrap();
            let row = state.entities.row_mut(slot);
            row.love = 540;
            row.breed_cooldown = 0;
            row.entity_life.child_ticks = 0;
        }
        let kind = crate::mounts::type_id(body(&state, a)).unwrap();
        entity_life::breed(&mut state, a, b, pos, kind);
        let events = std::mem::take(&mut state.hostile.events);
        assert!(heart_event(&events, a), "{species} actor");
        assert!(!heart_event(&events, b), "{species} partner");
        assert_eq!(
            events
                .iter()
                .filter(|event| matches!(
                    event,
                    crate::boundary::EntityEvent::Status {
                        entity,
                        event: 18
                    } if *entity == a
                ))
                .count(),
            1,
            "{species} actor event count"
        );
        assert_eq!(row(&state, a).love, 0);
        assert_eq!(row(&state, b).love, 0);
        assert_eq!(row(&state, a).breed_cooldown, 6000);
        assert_eq!(row(&state, b).breed_cooldown, 6000);
        if species == "cow" {
            let (_, _, born, _) = state.commit_merge_effects();
            assert!(born.iter().any(|id| {
                state
                    .entities
                    .slot_of(*id)
                    .is_some_and(|slot| state.entities.row(slot).entity_life.child_ticks > 0)
            }));
        }
    }
}

#[test]
fn sniffer_egg_laying_emits_actor_heart_and_egg_plop_sound() {
    let (mut state, _, pos) = fixture();
    let a = spawn(&mut state, "sniffer", pos);
    let b = spawn(&mut state, "sniffer", [pos[0] + 1.0, pos[1], pos[2]]);
    for id in [a, b] {
        let slot = state.entities.slot_of(id).unwrap();
        let row = state.entities.row_mut(slot);
        row.love = 540;
        row.breed_cooldown = 0;
    }
    let at = state.entities.pos(state.entities.slot_of(a).unwrap());
    let kind = crate::mounts::type_id(body(&state, a)).unwrap();
    entity_life::breed(&mut state, a, b, pos, kind);
    let events = std::mem::take(&mut state.hostile.events);
    assert!(heart_event(&events, a));
    assert!(!heart_event(&events, b));
    assert_eq!(
        sound_event(&events, a, "minecraft:block.sniffer_egg.plop"),
        Some((6, 1.0, 0.5, at))
    );
    assert_eq!(state.merge_life_drops.len(), 1);
    assert_eq!(state.merge_life_drops[0].0, pos);
    assert_eq!(
        (
            state.merge_life_drops[0].1.item_id,
            state.merge_life_drops[0].1.count
        ),
        (item(&state, "sniffer_egg"), 1)
    );

    let (mut state, _, pos) = fixture();
    let a = spawn(&mut state, "sniffer", pos);
    let b = spawn(&mut state, "sniffer", [pos[0] + 1.0, pos[1], pos[2]]);
    let a_slot = state.entities.slot_of(a).unwrap();
    mc_nbt::write_named(
        &mut state.entities.row_mut(a_slot).opaque_entity_fields,
        "",
        &mc_nbt::Tag::Compound(vec![("Silent".into(), mc_nbt::Tag::Byte(1))]),
    )
    .unwrap();
    for id in [a, b] {
        let slot = state.entities.slot_of(id).unwrap();
        let row = state.entities.row_mut(slot);
        row.love = 540;
        row.breed_cooldown = 0;
    }
    entity_life::breed(&mut state, a, b, pos, kind);
    let events = std::mem::take(&mut state.hostile.events);
    assert!(heart_event(&events, a));
    assert!(sound_event(&events, a, "minecraft:block.sniffer_egg.plop").is_none());
}
