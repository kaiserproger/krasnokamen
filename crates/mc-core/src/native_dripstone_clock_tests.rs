//! A stationary mined drop has no per-tick motion image. Recovery must age it
//! by exactly the simulated tail and never resurrect a picked-up or expired item.
use super::*;

fn mined_dripstone_drop(
    drill: &mut Drill,
    block_name: &str,
    properties: &[(&str, &str)],
) -> (EntityId, u32) {
    drill.state.block_entities.remove(&(POS.x, POS.y, POS.z));
    let mined = crate::crafter::tests::block(&drill.state, block_name, properties);
    let support = crate::crafter::tests::block(&drill.state, "dripstone_block", &[]);
    drill
        .state
        .world
        .set_block(POS.x, POS.y - 1, POS.z, support);
    drill.state.world.set_block(POS.x, POS.y, POS.z, mined);
    drill.state.world.fold_overlay();
    drill.run(&[]).unwrap();
    assert_eq!(
        drill.state.world.block_at(POS.x, POS.y, POS.z),
        Some(mined),
        "placed {block_name} must survive the placement tick instead of popping"
    );
    let actor = drill.state.connections.entity_of(ConnectionId(1)).unwrap();
    {
        let player = drill.state.players.get_mut(&actor).unwrap();
        player.game_mode = crate::commands::GameMode::Survival;
        player.awaiting_teleport = None;
    }
    drill.run(&[]).unwrap();
    // Load production loot while retaining the drill's checkpoint palettes.
    {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/vanilla/26.3");
        let mut loot =
            mc_data::loot::load_vanilla_subset(root.join("data/minecraft/loot_table")).unwrap();
        loot.fill_missing_from(&drill.state.registry.loot);
        Arc::make_mut(&mut drill.state.registry).loot = loot;
    }
    if drill.state.registry.mining.destroy_speed(mined).is_none() {
        Arc::make_mut(&mut drill.state.registry).mining = mc_data::block_mining::load(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../data/vanilla/reports/block_mining.json"),
        )
        .unwrap();
    }
    if block_name == "dripstone_block" {
        let pickaxe = crate::crafter::tests::stack(&drill.state, "iron_pickaxe", 1);
        let player = drill.state.players.get_mut(&actor).unwrap();
        player.inventory.selected = 0;
        player.inventory.slots[0] = pickaxe;
    }
    drill
        .run(&[PlayerInput::Dig {
            connection: ConnectionId(1),
            position: POS,
            action: DigAction::Start,
            face: 0,
            sequence: 1,
        }])
        .unwrap();
    let finish = PlayerInput::Dig {
        connection: ConnectionId(1),
        position: POS,
        action: DigAction::Finish,
        face: 0,
        sequence: 2,
    };
    for _ in 0..10_000 {
        if crate::tick::plan_client_build(&drill.state, actor, &finish).is_some() {
            break;
        }
        drill.run(&[]).unwrap();
    }
    assert!(
        crate::tick::plan_client_build(&drill.state, actor, &finish).is_some(),
        "fixture mining of {block_name} did not finish"
    );
    drill.run(&[finish]).unwrap();
    assert_ne!(
        drill.state.world.block_at(POS.x, POS.y, POS.z),
        Some(mined),
        "the mined block is gone"
    );
    let item_id = crate::crafter::tests::stack(&drill.state, block_name, 1).item_id;
    let mut drops = drill.state.entities.item_slots().filter_map(|slot| {
        let item = drill.state.entities.row(slot).item.as_ref()?;
        (item.item_id == item_id).then_some((drill.state.entities.body(slot).id, item.count))
    });
    let (id, count) = drops
        .next()
        .unwrap_or_else(|| panic!("mined {block_name} drop"));
    assert_eq!(count, 1);
    assert!(
        drops.next().is_none(),
        "exactly one mined {block_name} drop"
    );
    // Block loot is committed after motion; neither clock has run yet.
    let slot = drill.state.entities.slot_of(id).unwrap();
    assert_eq!(drill.state.entities.row(slot).age, 0);
    assert_eq!(drill.state.entities.body(slot).pickup_delay, 10);
    (id, item_id)
}

fn settle_motionless(drill: &mut Drill, id: EntityId) -> (u32, [f64; 3]) {
    // Ground drag (0.6*0.98 per tick) decays the block-loot scatter velocity;
    // wait until the grounded position is exactly stable across a tick.
    let mut previous: Option<[f64; 3]> = None;
    for _ in 0..300 {
        drill.run(&[]).unwrap();
        let slot = drill
            .state
            .entities
            .slot_of(id)
            .expect("drop despawned early");
        let pos = drill.state.entities.pos(slot);
        if previous.is_none() {
            assert_eq!(drill.state.entities.row(slot).age, 1);
            assert_eq!(drill.state.entities.body(slot).pickup_delay, 9);
        }
        if drill.state.entities.ground(slot) && previous == Some(pos) {
            return (drill.state.entities.row(slot).age, pos);
        }
        previous = Some(pos);
    }
    panic!("mined drop never came to rest on the ground");
}

fn dripstone_count(drill: &Drill, item_id: u32) -> i32 {
    // Recovered states hold the player offline until re-join; count both maps.
    drill
        .state
        .players
        .values()
        .map(|player| {
            player
                .inventory
                .slots
                .iter()
                .filter(|stack| stack.item_id == item_id)
                .map(|stack| stack.count)
                .sum::<i32>()
        })
        .sum::<i32>()
        + drill
            .state
            .offline_players
            .values()
            .map(|player| {
                player
                    .inventory
                    .iter()
                    .filter(|stack| stack.item_id == item_id)
                    .map(|stack| stack.count)
                    .sum::<i32>()
            })
            .sum::<i32>()
}

fn activate_drop_chunk(drill: &mut Drill) {
    // A recovered state has no connection ticket for CHUNK; without an
    // active chunk the live age sweep (and the replay projection) stay at 0.
    drill
        .state
        .tickets
        .insert("mined-dripstone-clock".into(), (CHUNK, 0));
}

fn check_recovered_pickup(mut drill: Drill, id: EntityId, item_id: u32) {
    let (age_settled, _) = settle_motionless(&mut drill, id);
    assert_eq!(dripstone_count(&drill, item_id), 0, "not picked up yet");
    let delay_settled = {
        let slot = drill.state.entities.slot_of(id).unwrap();
        drill.state.entities.body(slot).pickup_delay
    };

    // Clean restart: checkpoint, drop, reopen with no WAL tail.
    drill.checkpoint();
    let config = drill.config.clone();
    drop(drill);
    let mut drill = Drill::open(config);
    drill.hydrate();
    let slot = drill
        .state
        .entities
        .slot_of(id)
        .expect("clean restart keeps the mined drop");
    activate_drop_chunk(&mut drill);
    assert_eq!(drill.state.entities.row(slot).age, age_settled);
    assert_eq!(drill.state.entities.body(slot).pickup_delay, delay_settled);
    assert_eq!(
        drill.state.entities.row(slot).item.as_ref().unwrap().count,
        1
    );
    assert_eq!(dripstone_count(&drill, item_id), 0);

    // Crash checkpoint+WAL: running tail ticks only, no final checkpoint.
    // The drop stays motionless, so replay must project age/delay by the
    // elapsed simulated ticks over its untouched record.
    let pos_before_tail = drill.state.entities.pos(slot);
    for _ in 0..7 {
        drill.run(&[]).unwrap();
    }
    {
        let slot = drill.state.entities.slot_of(id).unwrap();
        assert_eq!(drill.state.entities.pos(slot), pos_before_tail);
        assert!(drill.state.entities.ground(slot));
        assert_eq!(drill.state.entities.row(slot).age, age_settled + 7);
    }
    drill = drill.crash();
    let slot = drill
        .state
        .entities
        .slot_of(id)
        .expect("crash checkpoint+WAL keeps the mined drop");
    assert_eq!(drill.state.entities.row(slot).age, age_settled + 7);
    assert_eq!(
        drill.state.entities.body(slot).pickup_delay,
        delay_settled.saturating_sub(7)
    );
    assert_eq!(drill.state.entities.pos(slot), pos_before_tail);
    assert!(drill.state.entities.ground(slot));
    assert_eq!(dripstone_count(&drill, item_id), 0);

    // Pickup is available exactly once after crash recovery.
    activate_drop_chunk(&mut drill);
    drill.join();
    let actor = drill.state.connections.entity_of(ConnectionId(1)).unwrap();
    let actor_slot = drill.state.entities.slot_of(actor).unwrap();
    drill.state.entities.set_pos(actor_slot, pos_before_tail);
    drill.state.entities.set_ground(actor_slot, true);
    drill.run(&[]).unwrap();
    assert!(drill.state.entities.slot_of(id).is_none(), "picked up");
    assert_eq!(dripstone_count(&drill, item_id), 1, "exactly one picked up");
    drill.run(&[]).unwrap();
    assert!(drill.state.entities.slot_of(id).is_none());
    assert_eq!(dripstone_count(&drill, item_id), 1, "no second pickup");
    // The pickup itself is WAL-durable: crash replay must not resurrect
    // the drop or duplicate the inventory copy.
    drill = drill.crash();
    assert!(drill.state.entities.slot_of(id).is_none());
    assert_eq!(dripstone_count(&drill, item_id), 1);
}

#[test]
fn native_mined_motionless_dripstone_clock_clean_restart_and_crash_tail_pickup_once() {
    let directory = tempfile::tempdir().unwrap();
    let mut drill = fixture(directory.path());
    let (id, item_id) = mined_dripstone_drop(
        &mut drill,
        "pointed_dripstone",
        &[("vertical_direction", "up"), ("thickness", "base")],
    );
    check_recovered_pickup(drill, id, item_id);
}

#[test]
fn native_mined_motionless_dripstone_block_clock_clean_restart_and_crash_tail_pickup_once() {
    let directory = tempfile::tempdir().unwrap();
    let mut drill = fixture(directory.path());
    let (id, item_id) = mined_dripstone_drop(&mut drill, "dripstone_block", &[]);
    check_recovered_pickup(drill, id, item_id);
}

#[test]
fn native_mined_motionless_dripstone_replay_despawn_boundary_5999_alive_6000_gone() {
    let directory = tempfile::tempdir().unwrap();
    let mut drill = fixture(directory.path());
    let (id, item_id) = mined_dripstone_drop(
        &mut drill,
        "pointed_dripstone",
        &[("vertical_direction", "up"), ("thickness", "base")],
    );
    settle_motionless(&mut drill, id);
    assert_eq!(dripstone_count(&drill, item_id), 0);
    // Existing item-clock drills hand-set the pre-boundary age on the real
    // mined entity; everything after this is live ticks, WAL and replay.
    {
        let slot = drill.state.entities.slot_of(id).unwrap();
        drill.state.entities.row_mut(slot).age = 5998;
        drill.state.entities.body_mut(slot).pickup_delay = 0;
    }
    drill.checkpoint();
    let config = drill.config.clone();
    drop(drill);
    let mut drill = Drill::open(config);
    drill.hydrate();
    let slot = drill
        .state
        .entities
        .slot_of(id)
        .expect("age 5998 survives clean restart");
    assert_eq!(drill.state.entities.row(slot).age, 5998);

    // One live running tick: 5999, still alive on both sides of the boundary.
    activate_drop_chunk(&mut drill);
    drill.run(&[]).unwrap();
    let slot = drill.state.entities.slot_of(id).unwrap();
    assert_eq!(drill.state.entities.row(slot).age, 5999);
    assert_eq!(
        drill.state.entities.row(slot).item.as_ref().unwrap().count,
        1
    );

    // Crash checkpoint+WAL: replay projects the same 5999, not 6000, not 5998.
    drill = drill.crash();
    let slot = drill
        .state
        .entities
        .slot_of(id)
        .expect("age 5999 survives crash checkpoint+WAL replay");
    assert_eq!(drill.state.entities.row(slot).age, 5999);
    assert_eq!(
        drill.state.entities.row(slot).item.as_ref().unwrap().count,
        1
    );
    assert_eq!(dripstone_count(&drill, item_id), 0);

    // The next live tick crosses the boundary: despawned, never pickable,
    // and crash replay does not resurrect it.
    activate_drop_chunk(&mut drill);
    drill.run(&[]).unwrap();
    assert!(
        drill.state.entities.slot_of(id).is_none(),
        "age 6000 despawns the drop"
    );
    assert_eq!(dripstone_count(&drill, item_id), 0);
    drill = drill.crash();
    assert!(drill.state.entities.slot_of(id).is_none());
    assert_eq!(dripstone_count(&drill, item_id), 0);
}
