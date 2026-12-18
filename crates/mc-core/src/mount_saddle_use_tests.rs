use super::{menus, vehicle};
use crate::boundary::{PlayerInput, TickOutput};
use crate::journal::{JournalWriter, Replay, read_complete_batches_after_test, replay_batches};
use crate::mounts::tests::{fixture, hold, slot};
use crate::tick::{TickState, run_tick};
use mc_data::ItemStack;
use mc_domain::{ConnectionId, EntityId, Hand};
use mc_inventory::{ClickMode, OFF_HAND};

const RIDER: ConnectionId = ConnectionId(1);

fn summon(state: &mut TickState, pos: [f64; 3], kind: &str, data: &str) -> EntityId {
    let (output, _, _) = run_tick(
        state,
        &[PlayerInput::Command {
            connection: RIDER,
            permission_level: 4,
            command: format!(
                "summon {kind} {} {} {} {data}",
                pos[0] + 1.5,
                pos[1],
                pos[2]
            ),
        }],
    );
    let [target] = output.changes.entities_spawned.as_slice() else {
        panic!("summon {kind} {data} did not create one mount");
    };
    *target
}

fn use_mount(target: EntityId, hand: Hand, secondary: bool) -> PlayerInput {
    let location = [-0.4, 0.65, 0.0];
    if secondary {
        PlayerInput::InteractEntitySecondary {
            connection: RIDER,
            target,
            hand,
            location,
        }
    } else {
        PlayerInput::InteractEntity {
            connection: RIDER,
            target,
            hand,
            location,
        }
    }
}

fn assert_published_saddle(output: &TickOutput, target: EntityId, saddle: &ItemStack) {
    let appearance = &output.snapshot.entities.get(target).unwrap().appearance;
    assert_eq!(appearance.saddle.as_ref(), Some(saddle));
    assert!(appearance.passengers.is_empty(), "equipping is not riding");
}

#[test]
fn wild_horse_and_young_mounts_refuse_saddles_without_taking_a_seat() {
    let (mut state, actor, pos) = fixture();
    let wild = summon(&mut state, pos, "horse", "{NoAI:1b}");
    let foal = summon(&mut state, pos, "horse", "{NoAI:1b,Tame:1b,Age:-24000}");
    let piglet = summon(&mut state, pos, "pig", "{NoAI:1b,Age:-24000}");
    assert!(!state.entities.row(slot(&state, wild)).entity_life.tamed);
    assert!(state.entities.row(slot(&state, foal)).entity_life.tamed);
    assert!(crate::entity_life::adult(
        state.entities.row(slot(&state, wild))
    ));
    for target in [foal, piglet] {
        assert!(!crate::entity_life::adult(
            state.entities.row(slot(&state, target))
        ));
    }
    hold(&mut state, actor, "saddle", 1);
    let saddle = state.players[&actor].inventory.slots[0].clone();
    state.players.get_mut(&actor).unwrap().inventory.slots[OFF_HAND] = saddle;
    let inventory = state.players[&actor].inventory.slots.clone();
    for target in [wild, foal, piglet] {
        for hand in [Hand::Main, Hand::Off] {
            for secondary in [false, true] {
                let (output, _, _) = run_tick(&mut state, &[use_mount(target, hand, secondary)]);
                assert_eq!(
                    vehicle(&state, actor),
                    None,
                    "{target:?} {hand:?} {secondary}"
                );
                assert_eq!(menus::target(&state, actor), None);
                assert_eq!(state.players[&actor].inventory.slots, inventory);
                assert!(
                    output
                        .snapshot
                        .entities
                        .get(target)
                        .unwrap()
                        .appearance
                        .saddle
                        .is_none()
                );
            }
        }
    }

    state.players.get_mut(&actor).unwrap().inventory.slots[0] = ItemStack::EMPTY;
    run_tick(&mut state, &[use_mount(wild, Hand::Main, false)]);
    assert_eq!(
        vehicle(&state, actor),
        Some(slot(&state, wild)),
        "empty hand still starts taming"
    );
}

#[test]
fn tame_horse_menu_equips_from_hotbar_and_reopens_while_ridden() {
    let (mut state, actor, pos) = fixture();
    let horse = summon(&mut state, pos, "horse", "{NoAI:1b,Tame:1b}");
    hold(&mut state, actor, "saddle", 1);
    let saddle = state.players[&actor].inventory.slots[0].clone();
    state.players.get_mut(&actor).unwrap().inventory.slots[OFF_HAND] = saddle.clone();
    let mut expected = state.players[&actor].inventory.slots.clone();
    run_tick(&mut state, &[use_mount(horse, Hand::Main, true)]);
    assert_eq!(menus::target(&state, actor), Some(horse));
    assert_eq!(vehicle(&state, actor), None);
    assert_eq!(state.players[&actor].inventory.slots, expected);
    let menu = state.players[&actor].open.as_ref().unwrap();
    let window = menu.window;
    let click = PlayerInput::ContainerClick {
        connection: RIDER,
        window,
        state_id: menu.state_id,
        slot: 29, // two mount slots, then 27 player storage slots
        button: 0,
        mode: ClickMode::QuickMove,
    };
    let (equipped, _, _) = run_tick(&mut state, &[click]);
    assert_published_saddle(&equipped, horse, &saddle);
    expected[0] = ItemStack::EMPTY;
    assert_eq!(state.players[&actor].inventory.slots, expected);
    run_tick(
        &mut state,
        &[PlayerInput::ContainerClose {
            connection: RIDER,
            window,
        }],
    );
    run_tick(&mut state, &[use_mount(horse, Hand::Main, false)]);
    assert_eq!(vehicle(&state, actor), Some(slot(&state, horse)));
    run_tick(
        &mut state,
        &[PlayerInput::OpenMountInventory { connection: RIDER }],
    );
    assert_eq!(menus::target(&state, actor), Some(horse));
    let image = crate::tick::debug_menu_snapshot(&state, actor).unwrap();
    assert_eq!(image["slots"][0]["item"], "minecraft:saddle");
    assert_eq!(image["slots"][0]["count"], 1);
    assert_eq!(state.players[&actor].inventory.slots, expected);
}

fn checkpoint(state: &TickState, player: EntityId) -> Replay {
    let tick = state.tick;
    let (_, chunks, _) = crate::core::checkpoint_data_for(state, tick);
    let mut base = Replay {
        tick,
        ..Default::default()
    };
    for entity in chunks.values().flat_map(|chunk| &chunk.entities) {
        let nbt = mc_nbt::Tag::Compound(
            mc_data::entity_nbt::entity_to_fields(&state.registry.items, entity).unwrap(),
        );
        crate::native_checkpoint::hydrate_entity(&state.registry, &mut base, &nbt, tick).unwrap();
    }
    let uuid = state.entities.row(slot(state, player)).uuid;
    let record = crate::core::player_record_for(state, player, tick).unwrap();
    let nbt = crate::journal::player_to_tag(&record, &state.registry.items).unwrap();
    base.players.insert(
        uuid.to_string(),
        crate::journal::player_from_tag(&nbt, &state.registry.items).unwrap(),
    );
    base
}

#[test]
fn hand_saddles_and_survival_debits_survive_a_checkpoint_and_wal_replay() {
    let (mut state, actor, pos) = fixture();
    let horse = summon(&mut state, pos, "horse", "{NoAI:1b,Tame:1b}");
    let pig = summon(&mut state, pos, "pig", "{NoAI:1b}");
    let player_uuid = state.entities.row(slot(&state, actor)).uuid;
    let player_key = player_uuid.to_string();
    hold(&mut state, actor, "saddle", 1);
    let saddle = state.players[&actor].inventory.slots[0].clone();
    let slots = &mut state.players.get_mut(&actor).unwrap().inventory.slots;
    slots[OFF_HAND] = saddle.clone();
    slots[8] = saddle.clone(); // spare saddle must survive both debits
    let mut expected = slots.clone();

    let (baseline, _, _) = run_tick(&mut state, &[]);
    let checkpoint_tick = baseline.tick;
    crate::core::journal_entries_for_tick(&mut state, &baseline).unwrap();
    let base = checkpoint(&state, actor);
    for target in [horse, pig] {
        assert!(base.entities[&target.0].state.loot.saddle.is_none());
    }
    assert_eq!(base.players[&player_key].inventory, expected);

    let root = tempfile::tempdir().unwrap();
    let mut writer = JournalWriter::open_test(root.path(), 1).unwrap();
    for (target, hand, debited) in [(horse, Hand::Main, 0), (pig, Hand::Off, OFF_HAND)] {
        let (output, _, _) = run_tick(&mut state, &[use_mount(target, hand, false)]);
        assert_published_saddle(&output, target, &saddle);
        expected[debited] = ItemStack::EMPTY;
        assert_eq!(state.players[&actor].inventory.slots, expected);
        let entries = crate::core::journal_entries_for_tick(&mut state, &output).unwrap();
        writer.append(output.tick, output.tick, &entries).unwrap();
    }
    writer.flush().unwrap();
    drop(writer);
    let batches =
        read_complete_batches_after_test(&root.path().join("journal"), checkpoint_tick).unwrap();
    let mut replay = replay_batches(base, &batches);
    super::persistence::validate_replay(&replay).unwrap();
    let clean = checkpoint(&state, actor);
    assert_eq!(clean.players[&player_key].inventory, expected);

    let (mut restarted, _, _) = fixture();
    run_tick(&mut restarted, &[PlayerInput::Leave { connection: RIDER }]);
    restarted.tick = replay.tick;
    for target in [horse, pig] {
        assert_eq!(
            clean.entities[&target.0].state.loot.saddle.as_deref(),
            Some(&saddle)
        );
        let record = &replay.entities[&target.0];
        assert_eq!(record.state.loot.saddle.as_deref(), Some(&saddle));
        crate::core::restore_entity(&mut restarted, target.0, record).unwrap();
    }
    let player_record = replay.players.remove(&player_key).unwrap();
    assert_eq!(player_record.inventory, expected);
    restarted.offline_players.insert(player_uuid, player_record);
    run_tick(
        &mut restarted,
        &[PlayerInput::Join {
            connection: RIDER,
            uuid: player_uuid,
            name: "rider".into(),
            permission_level: 0,
        }],
    );
    let actor = restarted.connections.entity_of(RIDER).unwrap();
    assert_eq!(restarted.players[&actor].inventory.slots, expected);
    for target in [horse, pig] {
        let (output, _, _) = run_tick(&mut restarted, &[use_mount(target, Hand::Main, false)]);
        assert_eq!(vehicle(&restarted, actor), Some(slot(&restarted, target)));
        let appearance = &output.snapshot.entities.get(target).unwrap().appearance;
        assert_eq!(appearance.saddle.as_ref(), Some(&saddle));
        assert_eq!(appearance.passengers, [actor]);
        assert_eq!(restarted.players[&actor].inventory.slots, expected);
        super::dismount(&mut restarted, actor);
    }
}
