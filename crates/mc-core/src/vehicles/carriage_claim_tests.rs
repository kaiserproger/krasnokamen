use super::*;

fn command(text: &str) -> PlayerInput {
    PlayerInput::Command {
        connection: CONNECTION,
        command: text.into(),
        permission_level: 4,
    }
}

#[test]
fn frozen_animal_death_releases_only_its_claim_before_wal_recovery() {
    for (action, draft) in [
        ("kill @e[type=minecraft:cow]", false),
        ("kill @e[type=minecraft:donkey]", true),
        (
            "data merge entity @e[type=minecraft:cow,limit=1] {Health:0f}",
            false,
        ),
    ] {
        let (mut s, actor, cart, donkey, cow) = prepared();
        let uuid = s.entities.row(slot(&s, actor)).uuid;
        run_tick(&mut s, &use_slot(2, cart));
        run_tick(&mut s, &use_slot(1, cow));
        run_tick(&mut s, &use_slot(2, cart));
        assert_seated(&mut s, cart, cow);
        run_tick(&mut s, &use_slot(0, cart));
        let load = transfer(&s, actor, 27);
        let (base, _, _) = run_tick(&mut s, &load);
        let directory = tempfile::tempdir().unwrap();
        let checkpoint = disk_checkpoint(&mut s, &base, [cart, donkey, cow], directory.path());
        let victim = if draft { donkey } else { cow };
        let survivor = if draft { cow } else { donkey };
        let mut writer = JournalWriter::open_test(directory.path(), 1).unwrap();
        s.tick_control.set_frozen(true);
        record(&mut writer, &mut s, &[command(action)]);
        assert!(
            s.entities.slot_of(victim).is_none(),
            "{action}: target still alive"
        );
        assert!(s.tick_control.frozen());
        writer.flush().unwrap();
        drop(writer);
        let batches = crate::journal::read_complete_batches_after_test(
            &directory.path().join("journal"),
            base.tick,
        )
        .unwrap();
        assert_eq!(batches.len(), 1);
        let replay = replay_batches(checkpoint, &batches);
        let restored = cold_restore(&replay, uuid);
        let wagon = slot(&restored, cart);
        let animal = slot(&restored, survivor);
        assert!(restored.entities.slot_of_any(victim).is_none());
        let life = &restored.entities.row(wagon).entity_life;
        assert_eq!(
            life.vehicle.as_ref().unwrap().slots[0],
            ItemStack::new(item(&restored, "diamond"), 7)
        );
        assert_eq!(dropped_leads(&restored), if draft { 2 } else { 1 });
        if draft {
            assert!(life.leash.is_none());
            assert_eq!(crate::mounts::rider(&restored, wagon), Some(animal));
        } else {
            assert!(life.mount.riders.is_empty());
            assert_eq!(
                life.leash,
                Some(Holder::Entity(restored.entities.row(animal).uuid))
            );
        }
    }
}

#[test]
fn a_hitched_animal_cannot_be_untamed_by_a_data_edit() {
    let (mut s, actor, cart, donkey, cow) = prepared();
    let uuid = s.entities.row(slot(&s, actor)).uuid;
    run_tick(&mut s, &use_slot(2, cart));
    let (base, replies, _) = run_tick(
        &mut s,
        &[command(
            "data merge entity @e[type=minecraft:donkey,limit=1] {Tame:0b}",
        )],
    );
    assert!(
        replies
            .iter()
            .flat_map(|(_, rows)| rows)
            .any(|change| matches!(change,
        crate::boundary::PlayerChange::Chat { message } if message.contains("unhitch"))),
        "{replies:?}"
    );
    let directory = tempfile::tempdir().unwrap();
    let checkpoint = disk_checkpoint(&mut s, &base, [cart, donkey, cow], directory.path());
    let restored = cold_restore(&checkpoint, uuid);
    let animal = slot(&restored, donkey);
    assert!(restored.entities.row(animal).entity_life.tamed);
    assert_eq!(
        crate::vehicles::carriage::wagon_for(&restored, animal),
        Some(slot(&restored, cart))
    );
    run_tick(&mut s, &[secondary(cart)]);
    run_tick(
        &mut s,
        &[command(
            "data merge entity @e[type=minecraft:donkey,limit=1] {Tame:0b}",
        )],
    );
    assert!(!s.entities.row(slot(&s, donkey)).entity_life.tamed);
}

#[test]
fn frozen_wagon_keeps_gravity_for_step_ticks_only() {
    let mut s = road();
    let actor = player(&mut s, [2.0, 65.0, 1.5]);
    let wagon = place(&mut s, actor);
    let at = slot(&s, wagon);
    let start = s.entities.pos(at);
    s.tick_control.set_frozen(true);
    for x in -1..=1 {
        for z in -1..=1 {
            s.world.set_block(x, 64, z, s.registry.states.air);
        }
    }
    s.world.fold_overlay();
    for _ in 0..3 {
        run_tick(&mut s, &[]);
        assert_eq!(s.entities.pos(at), start);
    }
    assert!(s.tick_control.step(1));
    run_tick(&mut s, &[]);
    let stepped = s.entities.pos(at);
    assert!(
        (start[1] - stepped[1] - 0.04).abs() < 1e-9,
        "{start:?} -> {stepped:?}"
    );
    let falling = s.entities.vel(at);
    assert!(falling[1] < 0.0);
    for _ in 0..3 {
        run_tick(&mut s, &[]);
        assert_eq!(s.entities.pos(at), stepped);
        assert_eq!(s.entities.vel(at), falling);
    }
}

#[test]
fn a_seated_animal_keeps_its_live_clock_but_not_an_independent_hitbox() {
    let (mut s, actor, cart, donkey, cow) = prepared();
    let owner = s.entities.row(slot(&s, actor)).uuid;
    run_tick(&mut s, &use_slot(2, cart));
    run_tick(&mut s, &use_slot(1, cow));
    let c = slot(&s, cow);
    s.entities.row_mut(c).controls.no_ai = false;
    let (base, _, _) = run_tick(&mut s, &use_slot(2, cart));
    assert_seated(&mut s, cart, cow);
    let dir = tempfile::tempdir().unwrap();
    let checkpoint = disk_checkpoint(&mut s, &base, [cart, donkey, cow], dir.path());
    s.entities.set_pos(slot(&s, actor), [0.5, 65.0, 4.5]);
    let wheat = ItemStack::new(item(&s, "wheat"), 1);
    s.players.get_mut(&actor).unwrap().inventory.slots[0] = wheat;
    let select = PlayerInput::SelectSlot {
        connection: CONNECTION,
        slot: 0,
    };
    run_tick(&mut s, std::slice::from_ref(&select));
    let seat = s.entities.pos(c);
    let wagon = slot(&s, cart);
    let top = s.entities.pos(wagon)[1] + s.entities.body(wagon).height;
    let body = s.entities.body(c);
    let y = (top + seat[1] + body.height) * 0.5 + 0.3;
    // Clip the padded seat by 1 mm, above the padded wagon. Even a small
    // independent AI step toward the wheat would take the cow out of the ray.
    let edge = body.half_width + 0.3;
    let origin = [seat[0] - edge - 0.05, y, seat[2] - edge + 0.001];
    s.entities.row_mut(c).breed_cooldown = 5;
    let health = s.entities.row(c).health;
    let arrow = crate::projectiles::ProjectileState::new(
        crate::projectiles::ProjectileKind::Arrow,
        Some(owner),
        ItemStack::EMPTY,
    );
    crate::projectiles::launch(&mut s, arrow, origin, [0.4, 0.0, 0.0]).unwrap();
    run_tick(&mut s, &[]);
    assert_eq!(s.entities.row(c).breed_cooldown, 4);
    assert!(s.entities.row(c).health < health, "shot missed the seat");
    assert_seated(&mut s, cart, cow);
    let mut cold = cold_restore(&checkpoint, owner);
    assert_seated(&mut cold, cart, cow);
    s.entities.set_pos(slot(&s, actor), [2.0, 65.0, 1.5]);
    run_tick(
        &mut s,
        &[
            PlayerInput::SelectSlot {
                connection: CONNECTION,
                slot: 2,
            },
            secondary(cart),
        ],
    );
    assert!(crate::mounts::vehicle(&s, cow).is_none());
    let released = s.entities.pos(c);
    run_tick(&mut s, &[select]);
    for _ in 0..4 {
        run_tick(&mut s, &[]);
    }
    let after = s.entities.pos(c);
    assert!(
        (after[0] - released[0]).powi(2) + (after[2] - released[2]).powi(2) > 0.01 * 0.01,
        "{released:?} -> {after:?}"
    );
}
