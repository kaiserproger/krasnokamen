use crate::mounts::tests::{fixture, hold, slot, spawn, use_entity};
use crate::tick::run_tick;

fn assert_wolf_maximum(row: &crate::entities::ColdRow, expected: f64) {
    let Some([maximum]) = row.appearance.synced_attributes.as_deref() else {
        panic!("wolf viewer missing its maximum health");
    };
    assert_eq!(maximum.kind, "max_health");
    assert_eq!(maximum.base, expected);
}

#[test]
fn tame_rolls_owner_sit_and_collar_survive_checkpoint_fields_and_replay_image() {
    let (mut state, actor, pos) = fixture();
    let wolf = spawn(&mut state, "wolf", pos);
    let w = slot(&state, wolf);
    hold(&mut state, actor, "bone", 64);
    for _ in 0..32 {
        run_tick(&mut state, &[use_entity(wolf)]);
        if state.entities.row(w).entity_life.tamed {
            break;
        }
    }
    let body = state.entities.body(w);
    let row = state.entities.row(w);
    assert!(row.entity_life.tamed);
    assert!(row.entity_life.sitting);
    assert_eq!(row.health, 40.0);
    assert_wolf_maximum(row, 40.0);
    assert_eq!(
        row.entity_life.taming.owner,
        Some(state.entities.row(slot(&state, actor)).uuid)
    );
    let image = crate::journal::EntityStateImage::from_row(body, row);
    let bytes = serde_json::to_vec(&image).unwrap();
    let recovered: crate::journal::EntityStateImage = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(recovered.entity_life, row.entity_life);
    let record = mc_data::entity_nbt::VanillaEntity {
        id: "minecraft:wolf".into(),
        extra_fields: image.to_fields(&state.registry.blocks),
        ..Default::default()
    };
    let back = crate::journal::EntityStateImage::from_record(&state.registry, &record).unwrap();
    assert_eq!(back.entity_life.taming, row.entity_life.taming);
    assert_eq!(back.entity_life.sitting, row.entity_life.sitting);
    hold(&mut state, actor, "blue_dye", 1);
    run_tick(&mut state, &[use_entity(wolf)]);
    assert_eq!(state.entities.row(w).entity_life.taming.collar, 11);
    state.players.get_mut(&actor).unwrap().inventory.slots[0] = mc_data::ItemStack::EMPTY;
    run_tick(&mut state, &[use_entity(wolf)]);
    assert!(!state.entities.row(w).entity_life.sitting);

    // A later pose update must retain the server's explicit maximum without
    // raising current health to match.
    run_tick(
        &mut state,
        &[crate::boundary::PlayerInput::Command {
            connection: mc_domain::ConnectionId(1),
            command: "attribute @e[type=minecraft:wolf,limit=1] minecraft:max_health base set 46"
                .into(),
            permission_level: 4,
        }],
    );
    run_tick(&mut state, &[use_entity(wolf)]);
    let row = state.entities.row(w);
    assert!(row.entity_life.sitting);
    assert_wolf_maximum(row, 46.0);
    assert_eq!((row.health, row.appearance.health), (40.0, 40.0));
}
#[test]
fn sitting_suppresses_wander_and_panic_without_disabling_gravity() {
    let (mut state, _, pos) = fixture();
    let cat = spawn(&mut state, "cat", pos);
    let c = slot(&state, cat);
    state.entities.row_mut(c).entity_life.sitting = true;
    state.entities.body_mut(c).set_hurt_at(Some(state.tick));
    for _ in 0..10 {
        run_tick(&mut state, &[]);
    }
    let at = state.entities.pos(c);
    assert!((at[0] - pos[0]).abs() < 1e-6);
    assert!((at[2] - pos[2]).abs() < 1e-6);
}
#[test]
fn malformed_present_animal_fields_fail_closed_transactionally() {
    use mc_nbt::Tag;
    let mut life = crate::entity_life::EntityLifeState::default();
    let original = life.clone();
    for (key, tag) in [
        ("Owner", Tag::IntArray(vec![1])),
        ("Temper", Tag::Int(101)),
        ("CollarColor", Tag::Byte(16)),
        ("leash", Tag::Compound(vec![])),
        ("krasnokamen:Riders", Tag::String("broken".into())),
    ] {
        let error = crate::mounts::persistence::from_fields(
            &mut life,
            "minecraft:wolf",
            &[(key.into(), tag)],
        )
        .unwrap_err();
        assert!(error.to_string().contains("invalid animal NBT:"));
        assert_eq!(life, original);
    }
}
#[test]
fn horse_feed_raises_temper_and_mounted_taming_rolls_are_retained() {
    let (mut state, actor, pos) = fixture();
    let horse = spawn(&mut state, "horse", pos);
    let h = slot(&state, horse);
    hold(&mut state, actor, "wheat", 1);
    run_tick(&mut state, &[use_entity(horse)]);
    assert_eq!(state.entities.row(h).entity_life.taming.temper, 3);
    state.players.get_mut(&actor).unwrap().inventory.slots[0] = mc_data::ItemStack::EMPTY;
    state.entities.row_mut(h).entity_life.taming.temper = 100;
    run_tick(&mut state, &[use_entity(horse)]);
    for _ in 0..500 {
        if state.entities.row(h).entity_life.tamed {
            break;
        }
        run_tick(&mut state, &[]);
    }
    assert!(state.entities.row(h).entity_life.tamed);
    assert!(state.entities.row(h).entity_life.taming.rolls > 0);
}

#[test]
fn cat_and_parrot_food_rolls_set_owner_and_ocelot_trust_persists() {
    let (mut state, actor, pos) = fixture();
    let uuid = state.entities.row(slot(&state, actor)).uuid;
    for (kind, item) in [
        ("cat", "cod"),
        ("parrot", "wheat_seeds"),
        ("ocelot", "salmon"),
    ] {
        let animal = spawn(&mut state, kind, pos);
        let s = slot(&state, animal);
        hold(&mut state, actor, item, 64);
        for _ in 0..64 {
            // Exercise the same exact-stack intent/merge path without unrelated AI.
            let mut intents = Vec::new();
            assert!(
                crate::mounts::interact(
                    &mut state,
                    actor,
                    animal,
                    mc_domain::Hand::Main,
                    false,
                    &mut intents
                ),
                "tame interaction rejected for {kind} holding {item}"
            );
            state.merge(&mut intents);
            let row = state.entities.row(s);
            if row.entity_life.tamed || row.entity_life.taming.trusting {
                break;
            }
        }
        let row = state.entities.row(s);
        if kind == "ocelot" {
            assert!(row.entity_life.taming.trusting);
            assert!(row.entity_life.taming.owner.is_none());
        } else {
            assert!(row.entity_life.tamed);
            assert_eq!(row.entity_life.taming.owner, Some(uuid));
            assert!(row.entity_life.sitting);
        }
        let record = mc_data::entity_nbt::VanillaEntity {
            id: format!("minecraft:{kind}"),
            extra_fields: crate::entity_life::to_fields(&row.entity_life, 0),
            ..Default::default()
        };
        let recovered =
            crate::journal::EntityStateImage::from_record(&state.registry, &record).unwrap();
        assert_eq!(recovered.entity_life.taming, row.entity_life.taming);
    }
}

#[test]
fn fox_birth_inherits_distinct_feeding_players_as_trusted_uuids() {
    let (mut state, actor, pos) = fixture();
    let first = spawn(&mut state, "fox", pos);
    let second = spawn(&mut state, "fox", pos);
    hold(&mut state, actor, "sweet_berries", 1);
    run_tick(&mut state, &[use_entity(first)]);
    let owner = state.entities.row(slot(&state, actor)).uuid;
    assert_eq!(
        state
            .entities
            .row(slot(&state, first))
            .entity_life
            .taming
            .love_cause,
        Some(owner)
    );
    let other = uuid::Uuid::new_v4();
    let second_slot = slot(&state, second);
    state
        .entities
        .row_mut(second_slot)
        .entity_life
        .taming
        .love_cause = Some(other);
    let first_slot = slot(&state, first);
    let kind = crate::mounts::type_id(state.entities.body(first_slot)).unwrap();
    crate::entity_life::breed(&mut state, first, second, pos, kind);
    state.commit_merge_effects();
    let child = state
        .entities
        .slots()
        .find(|s| {
            state.entities.row(*s).appearance.baby
                && crate::mounts::name(&state, *s) == "minecraft:fox"
        })
        .unwrap();
    assert_eq!(
        state.entities.row(child).entity_life.taming.trusted,
        vec![owner, other]
    );
    assert!(state.entities.row(child).entity_life.taming.trusting);
}

#[test]
fn bred_wolf_pup_starts_at_full_tamed_health_not_the_wild_maximum() {
    let (mut state, actor, pos) = fixture();
    let owner = state.entities.row(slot(&state, actor)).uuid;
    let first = spawn(&mut state, "wolf", pos);
    let second = spawn(&mut state, "wolf", [pos[0] + 1.0, pos[1], pos[2]]);
    // Wild wolves start at the blueprint (wild) maximum; taming raises it.
    for wolf in [first, second] {
        assert_eq!(state.entities.row(slot(&state, wolf)).health, 8.0);
    }
    for wolf in [first, second] {
        hold(&mut state, actor, "bone", 64);
        for _ in 0..64 {
            run_tick(&mut state, &[use_entity(wolf)]);
            if state.entities.row(slot(&state, wolf)).entity_life.tamed {
                break;
            }
        }
        let row = state.entities.row(slot(&state, wolf));
        assert!(row.entity_life.tamed, "wolf tame failed");
        assert_eq!(row.entity_life.taming.owner, Some(owner));
        assert_eq!(row.health, 40.0, "tamed wolf health");
    }
    // Taming leaves wolves sitting; stand them up, then feed both into love
    // and let courtship produce the pup through the ordinary breed path.
    state.players.get_mut(&actor).unwrap().inventory.slots[0] = mc_data::ItemStack::EMPTY;
    for wolf in [first, second] {
        run_tick(&mut state, &[use_entity(wolf)]);
        assert!(
            !state.entities.row(slot(&state, wolf)).entity_life.sitting,
            "wolf should stand after taming"
        );
    }
    hold(&mut state, actor, "beef", 2);
    for wolf in [first, second] {
        run_tick(&mut state, &[use_entity(wolf)]);
        assert!(
            state.entities.row(slot(&state, wolf)).love > 0,
            "feeding a tamed wolf beef should put it in love"
        );
    }
    let mut pup = None;
    for _ in 0..180 {
        run_tick(&mut state, &[]);
        pup = state.entities.slots().find(|s| {
            state.entities.row(*s).appearance.baby
                && crate::mounts::name(&state, *s) == "minecraft:wolf"
        });
        if pup.is_some() {
            break;
        }
    }
    let pup = pup.expect("tamed wolves in love should breed a pup");
    let row = state.entities.row(pup);
    assert!(row.entity_life.tamed);
    assert_eq!(row.entity_life.taming.owner, Some(owner));
    assert!(row.entity_life.child_ticks > 0);
    // Stock newborn: 40/40. The inherited tamed maximum is 40, so the pup
    // is born full-health at that maximum, in both the gameplay row and the
    // appearance that becomes its initial postimage.
    assert_eq!(row.health, 40.0, "bred pup health");
    assert_eq!(row.appearance.health, 40.0, "bred pup appearance health");
    assert_wolf_maximum(row, 40.0);
    assert_eq!(
        row.loot
            .attributes
            .iter()
            .find(|a| a.id == "minecraft:max_health")
            .map(|a| a.base),
        Some(40.0),
        "bred pup max health"
    );
    // Real gameplay damage: `/damage <pup uuid> 3` through tick command
    // admission and the native damage merge, exactly 3 points off 40.
    let pup_id = state.entities.body(pup).id;
    let pup_uuid = state.entities.row(pup).uuid;
    run_tick(
        &mut state,
        &[crate::boundary::PlayerInput::Command {
            connection: mc_domain::ConnectionId(1),
            command: format!("damage {pup_uuid} 3"),
            permission_level: 4,
        }],
    );
    let row = state.entities.row(pup);
    assert_eq!(row.health, 37.0, "pup health after 3 damage");
    assert_eq!(
        row.appearance.health, 37.0,
        "pup appearance health after 3 damage"
    );
    let pup_attributes = row.loot.attributes.clone();
    // Native checkpoint: write the entity checkpoint regions to disk, read
    // them back, and reopen the pup into a fresh world through the ordinary
    // recovery path (`restore_entity`, which rebuilds appearance on the way).
    let (_, regions, _) = crate::core::checkpoint_data_for(&state, state.tick);
    let dir = tempfile::tempdir().unwrap();
    mc_world::anvil::entity_regions::write_entity_regions(
        dir.path(),
        &state.registry.items,
        &regions,
        state.tick as u32,
    )
    .unwrap();
    let read =
        mc_world::anvil::entity_regions::read_entity_regions(dir.path(), &state.registry.items)
            .unwrap();
    let native = read
        .values()
        .flat_map(|chunk| &chunk.entities)
        .find(|e| e.uuid == pup_uuid)
        .expect("pup in native checkpoint");
    assert_eq!(native.health, 37.0, "checkpointed pup health");
    let image = crate::journal::EntityStateImage::from_record(&state.registry, native).unwrap();
    assert_eq!(
        image.entity_life.taming.owner,
        Some(owner),
        "checkpointed pup owner"
    );
    assert_eq!(
        image.entity_life.taming,
        state.entities.row(pup).entity_life.taming,
        "checkpointed pup taming state"
    );
    let mut checkpoint = crate::journal::Replay::default();
    checkpoint.entities.insert(
        pup_id.0,
        crate::journal::ReplayEntity {
            uuid: native.uuid.to_string(),
            type_id: crate::mounts::type_id(state.entities.body(pup)).unwrap(),
            pos: native.pos,
            vel: crate::core::velocity_from_vanilla_motion(native.motion),
            yaw: native.yaw,
            pitch: native.pitch,
            ground: native.on_ground,
            health: native.health,
            alive: true,
            age: image.age,
            breed_cooldown: image.breed_cooldown,
            pickup_delay: 0,
            item: None,
            appearance: crate::core::appearance_from_vanilla_entity(native),
            active_effects: Default::default(),
            villager: None,
            projectile: None,
            state: image,
            tick: state.tick,
        },
    );
    let (mut restored, _, _) = fixture();
    crate::core::restore_entity(&mut restored, pup_id.0, &checkpoint.entities[&pup_id.0]).unwrap();
    let recovered = restored.entities.row(slot(&restored, pup_id));
    assert_eq!(recovered.health, 37.0, "reopened pup health");
    assert_wolf_maximum(recovered, 40.0);
    assert_eq!(
        recovered.appearance.health, 37.0,
        "reopened pup appearance health"
    );
    assert_eq!(
        recovered.loot.attributes, pup_attributes,
        "reopened pup attributes"
    );
    assert_eq!(
        recovered
            .loot
            .attributes
            .iter()
            .find(|a| a.id == "minecraft:max_health")
            .map(|a| a.base),
        Some(40.0),
        "reopened pup max health"
    );
    assert!(recovered.entity_life.tamed);
    assert_eq!(recovered.entity_life.taming.owner, Some(owner));
    assert!(recovered.appearance.baby);
    assert!(recovered.entity_life.child_ticks > 0);
}

#[test]
fn retained_tame_roll_counter_and_invalid_images_do_not_reset_or_silently_pass() {
    let (mut state, _, pos) = fixture();
    let wolf = spawn(&mut state, "wolf", pos);
    let slot = slot(&state, wolf);
    let row = state.entities.row_mut(slot);
    super::roll(row, 3);
    let mut recovered = row.clone();
    let json = serde_json::to_vec(&row.entity_life.taming).unwrap();
    recovered.entity_life.taming = serde_json::from_slice(&json).unwrap();
    assert_eq!(super::roll(row, 3), super::roll(&mut recovered, 3));
    for (field, value, message) in [("temper", 101, "Temper"), ("collar", 16, "CollarColor")] {
        let mut image = serde_json::to_value(&recovered.entity_life.taming).unwrap();
        image[field] = serde_json::json!(value);
        let error = serde_json::from_value::<super::TamingState>(image).unwrap_err();
        assert!(error.to_string().contains(message));
    }
}

#[test]
fn failed_tame_roll_spends_one_food_without_granting_ownership() {
    let (mut state, actor, pos) = fixture();
    let wolf = spawn(&mut state, "wolf", pos);
    let slot = slot(&state, wolf);
    let mut probe = state.entities.row(slot).clone();
    let before = (0..16)
        .find_map(|_| {
            let before = probe.entity_life.taming.rolls;
            (super::roll(&mut probe, 3) != 0).then_some(before)
        })
        .expect("fixed fixture includes a failed tame roll");
    state.entities.row_mut(slot).entity_life.taming.rolls = before;
    hold(&mut state, actor, "bone", 1);
    let (_, drains, _) = run_tick(&mut state, &[use_entity(wolf)]);
    assert!(state.players[&actor].inventory.slots[0].is_empty());
    assert!(state.entities.row(slot).entity_life.taming.owner.is_none());
    assert!(!state.entities.row(slot).entity_life.tamed);
    assert!(drains.iter().filter(|(connection,_)|*connection==mc_domain::ConnectionId(1))
        .flat_map(|(_,changes)|changes).any(|change|
        matches!(change,crate::boundary::PlayerChange::EntityStatus { entity,event:6,.. } if *entity==wolf)));
}

#[test]
fn bootstrap_food_tags_cover_every_animal_interaction_species() {
    let (state, _, _) = fixture();
    for (species, food) in [
        ("wolf", "beef"),
        ("cat", "cod"),
        ("parrot", "wheat_seeds"),
        ("horse", "wheat"),
        ("llama", "wheat"),
        ("pig", "carrot"),
        ("strider", "warped_fungus"),
        ("camel", "cactus"),
    ] {
        let item = state
            .registry
            .items
            .id_of(&mc_data::Identifier::parse(format!("minecraft:{food}")).unwrap())
            .unwrap();
        let key = state
            .registry
            .entity_type_id(&format!("minecraft:{species}"))
            .unwrap();
        let profile = state.registry.blueprint(key).unwrap().capabilities.food;
        assert!(
            super::food(&state, profile, item),
            "bootstrap registry lacks canonical {species} food {food}"
        );
    }
}

fn sounds_for(
    events: &[crate::boundary::EntityEvent],
    entity: mc_domain::EntityId,
) -> Vec<(&'static str, i32, f32, f32)> {
    events
        .iter()
        .filter_map(|event| match event {
            crate::boundary::EntityEvent::Sound {
                entity: owner,
                sound,
                source,
                volume,
                pitch,
                ..
            } if *owner == entity && (*sound).ends_with(".eat") => {
                Some((*sound, *source, *volume, *pitch))
            }
            _ => None,
        })
        .collect()
}

fn has_status(
    drains: &[(mc_domain::ConnectionId, Vec<crate::boundary::PlayerChange>)],
    entity: mc_domain::EntityId,
    event: i8,
) -> bool {
    drains.iter().any(|(connection, changes)| {
        *connection == mc_domain::ConnectionId(1)
            && changes.iter().any(|change| {
                matches!(
                    change,
                    crate::boundary::PlayerChange::EntityStatus {
                        entity: target,
                        event: code
                    } if *target == entity && *code == event
                )
            })
    })
}

#[test]
fn untamed_pet_feeding_emits_eating_sound_even_on_failed_tame_roll() {
    let (mut state, actor, pos) = fixture();
    let cat = spawn(&mut state, "cat", pos);
    let owner = state.entities.row(slot(&state, actor)).uuid;
    hold(&mut state, actor, "cod", 1);
    let (out, drains, _) = run_tick(&mut state, &[use_entity(cat)]);
    assert!(has_status(&drains, cat, 7));
    assert!(state.players[&actor].inventory.slots[0].is_empty());
    assert!(state.entities.row(slot(&state, cat)).entity_life.tamed);
    assert_eq!(
        state
            .entities
            .row(slot(&state, cat))
            .entity_life
            .taming
            .owner,
        Some(owner)
    );
    assert_eq!(
        sounds_for(&out.changes.entity_events, cat),
        vec![("minecraft:entity.cat.eat", 6, 1.0, 1.0)]
    );

    let (mut state, actor, pos) = fixture();
    let cat = spawn(&mut state, "cat", pos);
    let cat_slot = slot(&state, cat);
    let mut probe = state.entities.row(cat_slot).clone();
    let before = (0..16)
        .find_map(|_| {
            let before = probe.entity_life.taming.rolls;
            (super::roll(&mut probe, 3) != 0).then_some(before)
        })
        .expect("fixed fixture includes a failed cat tame roll");
    state.entities.row_mut(cat_slot).entity_life.taming.rolls = before;
    hold(&mut state, actor, "cod", 1);
    let (out, drains, _) = run_tick(&mut state, &[use_entity(cat)]);
    assert!(has_status(&drains, cat, 6));
    assert!(!state.entities.row(cat_slot).entity_life.tamed);
    assert!(state.players[&actor].inventory.slots[0].is_empty());
    assert_eq!(
        sounds_for(&out.changes.entity_events, cat),
        vec![("minecraft:entity.cat.eat", 6, 1.0, 1.0)]
    );

    let (mut state, actor, pos) = fixture();
    let parrot = spawn(&mut state, "parrot", pos);
    hold(&mut state, actor, "wheat_seeds", 1);
    let (out, drains, _) = run_tick(&mut state, &[use_entity(parrot)]);
    assert!(has_status(&drains, parrot, 7));
    assert!(state.entities.row(slot(&state, parrot)).entity_life.tamed);
    assert_eq!(
        sounds_for(&out.changes.entity_events, parrot),
        vec![("minecraft:entity.parrot.eat", 6, 1.0, 1.0)]
    );

    let (mut state, actor, pos) = fixture();
    let cat = spawn(&mut state, "cat", pos);
    crate::entity_life::make_child(&mut state, cat);
    hold(&mut state, actor, "cod", 1);
    let (out, drains, _) = run_tick(&mut state, &[use_entity(cat)]);
    assert!(has_status(&drains, cat, 7));
    assert_eq!(
        sounds_for(&out.changes.entity_events, cat),
        vec![("minecraft:entity.baby_cat.eat", 6, 1.0, 1.0)]
    );

    let (mut state, actor, pos) = fixture();
    let wolf = spawn(&mut state, "wolf", pos);
    hold(&mut state, actor, "bone", 1);
    let (out, drains, _) = run_tick(&mut state, &[use_entity(wolf)]);
    assert!(has_status(&drains, wolf, 7));
    assert!(state.entities.row(slot(&state, wolf)).entity_life.tamed);
    assert!(
        sounds_for(&out.changes.entity_events, wolf)
            .iter()
            .all(|(sound, ..)| !sound.ends_with(".eat"))
    );
}

#[test]
fn hurt_tamed_cat_heal_plays_cat_eat_and_wolf_heal_stays_silent() {
    let (mut state, actor, pos) = fixture();
    let owner = state.entities.row(slot(&state, actor)).uuid;
    let cat = spawn(&mut state, "cat", pos);
    let cat_slot = slot(&state, cat);
    {
        let row = state.entities.row_mut(cat_slot);
        row.entity_life.tamed = true;
        row.entity_life.taming.owner = Some(owner);
        row.health = 2.0;
    }
    hold(&mut state, actor, "cod", 1);
    let (out, drains, _) = run_tick(&mut state, &[use_entity(cat)]);
    assert!(state.entities.row(cat_slot).health > 2.0);
    assert!(state.players[&actor].inventory.slots[0].is_empty());
    assert_eq!(
        sounds_for(&out.changes.entity_events, cat),
        vec![("minecraft:entity.cat.eat", 6, 1.0, 1.0)]
    );
    assert!(!has_status(&drains, cat, 18));

    let (mut state, actor, pos) = fixture();
    let owner = state.entities.row(slot(&state, actor)).uuid;
    let wolf = spawn(&mut state, "wolf", pos);
    let wolf_slot = slot(&state, wolf);
    {
        let row = state.entities.row_mut(wolf_slot);
        row.entity_life.tamed = true;
        row.entity_life.taming.owner = Some(owner);
        row.health = 2.0;
    }
    hold(&mut state, actor, "beef", 1);
    let (out, drains, _) = run_tick(&mut state, &[use_entity(wolf)]);
    assert!(state.entities.row(wolf_slot).health > 2.0);
    assert!(state.players[&actor].inventory.slots[0].is_empty());
    assert!(
        sounds_for(&out.changes.entity_events, wolf)
            .iter()
            .all(|(sound, ..)| !sound.ends_with(".eat"))
    );
    assert!(!has_status(&drains, wolf, 18));
}

#[test]
fn horse_family_feeding_emits_species_eating_sounds_and_love_hearts() {
    let (mut state, actor, pos) = fixture();
    let horse = spawn(&mut state, "horse", pos);
    let horse_slot = slot(&state, horse);
    hold(&mut state, actor, "wheat", 1);
    let (out, drains, _) = run_tick(&mut state, &[use_entity(horse)]);
    assert_eq!(
        sounds_for(&out.changes.entity_events, horse),
        vec![("minecraft:entity.horse.eat", 6, 1.0, 1.0)]
    );
    assert_eq!(state.entities.row(horse_slot).entity_life.taming.temper, 3);
    assert!(!has_status(&drains, horse, 18));
    assert!(state.players[&actor].inventory.slots[0].is_empty());

    let (mut state, actor, pos) = fixture();
    let horse = spawn(&mut state, "horse", pos);
    let horse_slot = slot(&state, horse);
    crate::entity_life::make_child(&mut state, horse);
    hold(&mut state, actor, "wheat", 1);
    let (out, _, _) = run_tick(&mut state, &[use_entity(horse)]);
    assert_eq!(
        sounds_for(&out.changes.entity_events, horse),
        vec![("minecraft:entity.baby_horse.eat", 6, 1.0, 1.0)]
    );
    assert!(state.entities.row(horse_slot).appearance.baby);

    let (mut state, actor, pos) = fixture();
    let owner = state.entities.row(slot(&state, actor)).uuid;
    let horse = spawn(&mut state, "horse", pos);
    let horse_slot = slot(&state, horse);
    {
        let row = state.entities.row_mut(horse_slot);
        row.entity_life.tamed = true;
        row.entity_life.taming.owner = Some(owner);
        row.love = 0;
        row.breed_cooldown = 0;
    }
    hold(&mut state, actor, "golden_carrot", 1);
    let (out, drains, _) = run_tick(&mut state, &[use_entity(horse)]);
    assert_eq!(
        sounds_for(&out.changes.entity_events, horse),
        vec![("minecraft:entity.horse.eat", 6, 1.0, 1.0)]
    );
    assert!(has_status(&drains, horse, 18));
    let row = state.entities.row(horse_slot);
    assert!(row.love > 0 && row.love <= crate::entity_life::LOVE_TICKS);
    assert_eq!(row.entity_life.taming.love_cause, Some(owner));
    assert!(state.players[&actor].inventory.slots[0].is_empty());

    for (species, food, expected) in [
        ("donkey", "wheat", "minecraft:entity.donkey.eat"),
        ("mule", "wheat", "minecraft:entity.mule.eat"),
        ("llama", "wheat", "minecraft:entity.llama.eat"),
        ("trader_llama", "hay_block", "minecraft:entity.llama.eat"),
    ] {
        let (mut state, actor, pos) = fixture();
        let animal = spawn(&mut state, species, pos);
        hold(&mut state, actor, food, 1);
        let (out, _, _) = run_tick(&mut state, &[use_entity(animal)]);
        assert_eq!(
            sounds_for(&out.changes.entity_events, animal),
            vec![(expected, 6, 1.0, 1.0)],
            "{species}"
        );
        assert!(state.players[&actor].inventory.slots[0].is_empty());
    }
}
