//! Exercise player packets, including controls actually issued before revocation.
use super::*;
use crate::core::quirk_parity_restart::OracleWorld;
use crate::settlements::persistence;

const ALICE: ConnectionId = ConnectionId(11);
const BOB: ConnectionId = ConnectionId(12);
const GUEST: ConnectionId = ConnectionId(13);

fn join(connection: ConnectionId, uuid: u128, name: &str) -> PlayerInput {
    PlayerInput::Join {
        connection,
        uuid: Uuid::from_u128(uuid),
        name: name.into(),
        permission_level: 0,
    }
}

fn command_input(connection: ConnectionId, line: &str) -> PlayerInput {
    PlayerInput::Command {
        connection,
        command: format!("settlement {line}"),
        permission_level: 0,
    }
}

fn send(state: &mut TickState, connection: ConnectionId, input: PlayerInput) -> Vec<PlayerChange> {
    let (_, outbox, _) = run_tick(state, &[input]);
    outbox
        .into_iter()
        .filter(|(recipient, _)| *recipient == connection)
        .flat_map(|(_, changes)| changes)
        .collect()
}

fn cmd(state: &mut TickState, connection: ConnectionId, line: &str) -> Vec<PlayerChange> {
    send(state, connection, command_input(connection, line))
}

fn submit(
    state: &mut TickState,
    connection: ConnectionId,
    action: &str,
    mut payload: Tag,
    input: Option<(&str, &str)>,
) -> Vec<PlayerChange> {
    if let Some((key, value)) = input {
        let Tag::Compound(fields) = &mut payload else {
            panic!("missing button additions")
        };
        fields.push((key.into(), string(value)));
    }
    send(
        state,
        connection,
        PlayerInput::DialogClick {
            connection,
            id: format!("krasnokamen:settlement/{action}"),
            payload: Some(payload),
        },
    )
}

fn control(changes: &[PlayerChange], action: &str) -> Tag {
    confirmation_payload(changes, &format!("krasnokamen:settlement/{action}"))
}

#[test]
fn management_buttons_bind_the_invited_uuid_and_only_the_live_grant() {
    let mut state = joined(0);
    let id = town(&mut state, PLAYER);
    run_tick(&mut state, &[join(ALICE, 1, "Alice"), join(BOB, 2, "Bob")]);
    let page = cmd(&mut state, CONN, "menu");
    let roster = submit(
        &mut state,
        CONN,
        "managers",
        control(&page, "managers"),
        None,
    );
    let invite = control(&roster, "invite");
    let invited = submit(
        &mut state,
        CONN,
        "invite",
        invite.clone(),
        Some(("player", "Alice")),
    );
    let pending_revoke = control(&invited, "revoke");
    let old_accept = control(&cmd(&mut state, ALICE, "menu"), "accept");
    submit(&mut state, BOB, "accept", old_accept.clone(), None);
    cmd(&mut state, BOB, "rename oak stolen");
    cmd(&mut state, ALICE, "rename oak premature");
    assert_eq!(state.settlements.get(id).unwrap().name, "oak");

    submit(&mut state, CONN, "revoke", pending_revoke, None);
    submit(&mut state, ALICE, "accept", old_accept.clone(), None);
    assert!(!last_dialog(&cmd(&mut state, ALICE, "menu settings")).has("rename"));
    let reinvited = submit(
        &mut state,
        CONN,
        "invite",
        invite.clone(),
        Some(("player", "Alice")),
    );
    submit(&mut state, ALICE, "accept", old_accept, None);
    cmd(&mut state, ALICE, "rename oak stale");
    assert_eq!(state.settlements.get(id).unwrap().name, "oak");
    let accept = control(&cmd(&mut state, ALICE, "menu"), "accept");
    // Another invitation must not invalidate Alice's acceptance.
    submit(
        &mut state,
        CONN,
        "invite",
        invite.clone(),
        Some(("player", "Bob")),
    );
    let accepted = submit(&mut state, ALICE, "accept", accept, None);
    assert!(!last_dialog(&accepted).has("managers"));
    submit(
        &mut state,
        CONN,
        "revoke",
        control(&reinvited, "revoke"),
        None,
    );
    let settings = cmd(&mut state, ALICE, "menu settings");
    let rename = control(&settings, "rename");
    submit(
        &mut state,
        ALICE,
        "rename",
        rename.clone(),
        Some(("name", "pine")),
    );
    assert_eq!(state.settlements.get(id).unwrap().name, "pine");

    let roster = submit(
        &mut state,
        CONN,
        "managers",
        control(&page, "managers"),
        None,
    );
    let revoke = control(&roster, "revoke");
    submit(&mut state, ALICE, "revoke", revoke.clone(), None);
    cmd(&mut state, ALICE, "rename pine ash");
    assert_eq!(state.settlements.get(id).unwrap().name, "ash");
    submit(&mut state, CONN, "revoke", revoke, None);
    submit(&mut state, ALICE, "rename", rename, Some(("name", "stale")));
    assert_eq!(state.settlements.get(id).unwrap().name, "ash");
    cmd(&mut state, BOB, "accept ash");
    cmd(&mut state, BOB, "rename ash maple");
    assert_eq!(state.settlements.get(id).unwrap().name, "maple");
}

#[test]
fn management_native_restart_reconnects_managers_by_uuid_and_replays_targeted_wal_revoke() {
    let dir = tempfile::tempdir().unwrap();
    let mut config = crate::CoreConfig::new(dir.path().to_owned(), 42);
    config.view_distance = 2;
    config.simulation_distance = 2;
    let (mut world, mut state) = OracleWorld::create(config.clone()).unwrap();
    run_tick(
        &mut state,
        &[
            join(CONN, 9, "Mayor"),
            join(ALICE, 1, "Alice"),
            join(BOB, 2, "Bob"),
            join(GUEST, 3, "Guest"),
        ],
    );
    cmd(&mut state, CONN, "create oak");
    cmd(&mut state, CONN, "create birch");
    let id = state.settlements.find("oak").unwrap().id;
    let other = state.settlements.find("birch").unwrap().id;
    cmd(&mut state, CONN, "invite oak Alice");
    cmd(&mut state, CONN, "invite oak Bob");
    cmd(&mut state, CONN, "invite oak Guest");
    cmd(&mut state, CONN, "revoke oak Guest");
    cmd(&mut state, ALICE, "accept oak");
    cmd(&mut state, ALICE, "rename oak forest");
    assert_eq!(state.settlements.get(id).unwrap().name, "forest");
    cmd(&mut state, CONN, "rename forest hill");
    assert_eq!(state.settlements.get(id).unwrap().name, "hill");

    // Native checkpoint, marker and full reopen. Rotate connection IDs; the
    // old name is now held by another UUID, Bob's invitation is still pending.
    let mut state = world.restart(state, |_| {}).unwrap();
    run_tick(
        &mut state,
        &[
            join(BOB, 9, "Mayor"),
            join(GUEST, 1, "Ivy"),
            join(CONN, 2, "Bob"),
            join(ALICE, 3, "Alice"),
        ],
    );
    cmd(&mut state, ALICE, "accept hill");
    cmd(&mut state, ALICE, "rename hill stolen");
    cmd(&mut state, CONN, "rename hill premature");
    assert_eq!(state.settlements.get(id).unwrap().name, "hill");
    cmd(&mut state, GUEST, "rename hill field");
    assert_eq!(state.settlements.get(id).unwrap().name, "field");
    cmd(&mut state, CONN, "accept field");
    cmd(&mut state, CONN, "rename field grove");
    assert_eq!(state.settlements.get(id).unwrap().name, "grove");
    cmd(&mut state, CONN, "rename birch forbidden");
    cmd(&mut state, GUEST, "remove grove");
    cmd(&mut state, GUEST, "invite grove Alice");
    cmd(&mut state, ALICE, "accept grove");
    cmd(&mut state, ALICE, "rename grove forbidden");
    cmd(&mut state, GUEST, "revoke grove Bob");
    cmd(&mut state, CONN, "rename grove orchard");
    assert_eq!(state.settlements.get(other).unwrap().name, "birch");
    let owned = state.settlements.get(id).unwrap();
    assert_eq!(owned.name, "orchard");
    assert_eq!(
        owned.owner.as_deref(),
        Some(Uuid::from_u128(9).to_string().as_str())
    );
    assert!(!state.plugin_players.is_operator(CONN));
    assert!(!state.plugin_players.is_operator(GUEST));

    // Both accepted grants are in this checkpoint. The owner returns alone
    // and withdraws one offline grant; only the WAL can carry that removal.
    let mut state = world.restart(state, |_| {}).unwrap();
    let checkpoint = state.tick;
    let mut writer = crate::journal::JournalWriter::open_test(dir.path(), 1).unwrap();
    let revoke = format!("revoke orchard {}", Uuid::from_u128(1));
    for input in [join(CONN, 9, "Mayor"), command_input(CONN, &revoke)] {
        let (output, ..) = run_tick(&mut state, &[input]);
        let entries = crate::core::journal_entries_for_tick(&mut state, &output).unwrap();
        writer.append(output.tick, output.tick, &entries).unwrap();
    }
    writer.flush().unwrap();
    drop(writer);
    drop(state);
    assert_eq!(
        crate::native_checkpoint::tests::fixture_store(&config)
            .unwrap()
            .read_checkpoint()
            .unwrap()
            .tick,
        checkpoint
    );
    let mut state =
        crate::core::recover_dimension_state(&config, crate::dimensions::Dimension::Overworld)
            .unwrap();
    run_tick(
        &mut state,
        &[
            join(CONN, 9, "Mayor"),
            join(ALICE, 1, "Ivy"),
            join(BOB, 2, "Bob"),
        ],
    );
    cmd(&mut state, ALICE, "accept orchard");
    cmd(&mut state, ALICE, "rename orchard resurrected");
    assert_eq!(state.settlements.get(id).unwrap().name, "orchard");
    cmd(&mut state, BOB, "rename orchard cedar");
    assert_eq!(state.settlements.get(id).unwrap().name, "cedar");
    cmd(&mut state, CONN, "rename cedar oak");
    assert_eq!(state.settlements.get(id).unwrap().name, "oak");
}

#[test]
fn management_commands_control_village_work_not_personal_stock_or_global_privileges() {
    let mut state = joined(0);
    let id = town(&mut state, PLAYER);
    run_tick(&mut state, &[join(ALICE, 1, "Alice"), join(BOB, 2, "Bob")]);
    state.plugin_players.observe_permission(BOB, 2);
    let owner_page = cmd(&mut state, CONN, "menu");
    let roster = submit(
        &mut state,
        CONN,
        "managers",
        control(&owner_page, "managers"),
        None,
    );
    submit(
        &mut state,
        BOB,
        "invite",
        control(&roster, "invite"),
        Some(("player", "Alice")),
    );
    cmd(&mut state, ALICE, "accept oak");
    cmd(&mut state, ALICE, "build house");
    assert!(state.settlements.get(id).unwrap().orders.is_empty());
    cmd(&mut state, CONN, "invite oak Alice");
    cmd(&mut state, ALICE, "accept oak");
    cmd(&mut state, ALICE, "build house");
    assert_eq!(
        state.settlements.get(id).unwrap().orders[0].blueprint,
        "house"
    );
    cmd(&mut state, CONN, "build cancel");
    assert!(state.settlements.get(id).unwrap().orders.is_empty());

    let worker = villager(&mut state, [4.5, 201.0, 4.5]);
    let treasury = villager(&mut state, [5.5, 201.0, 5.5]);
    let worker_uuid = state.entities.row(worker).uuid;
    let treasury_uuid = state.entities.row(treasury).uuid;
    for uuid in [worker_uuid, treasury_uuid] {
        cmd(&mut state, ALICE, &format!("bind oak {uuid}"));
    }
    assert_eq!(
        state
            .entities
            .row(worker)
            .villager
            .as_ref()
            .unwrap()
            .settlement,
        Some(id)
    );
    let emerald = state
        .registry
        .items
        .id_of(&Identifier::parse("minecraft:emerald").unwrap())
        .unwrap();
    state
        .entities
        .row_mut(treasury)
        .villager
        .as_mut()
        .unwrap()
        .inventory[0] = Some(mc_data::ItemStack::new(emerald, 8));
    cmd(
        &mut state,
        ALICE,
        &format!("payroll oak employ 1 {worker_uuid} carry:{treasury_uuid} 3 1 3"),
    );
    run_tick(&mut state, &[]);
    let funds = |state: &TickState, slot| {
        state
            .entities
            .row(slot)
            .villager
            .as_ref()
            .unwrap()
            .inventory
            .iter()
            .flatten()
            .filter(|item| item.item_id == emerald)
            .map(|item| item.count)
            .sum::<i32>()
    };
    assert_eq!((funds(&state, treasury), funds(&state, worker)), (5, 3));
    let personal = format!("payroll oak employ 2 {worker_uuid} player:{PLAYER} 1 100 5");
    cmd(&mut state, ALICE, &personal);
    assert!(
        !state
            .settlements
            .get(id)
            .unwrap()
            .economy
            .commerce
            .employments
            .contains_key("2")
    );
    cmd(&mut state, CONN, &personal);
    cmd(&mut state, ALICE, "payroll oak stop 2");
    assert!(
        state
            .settlements
            .get(id)
            .unwrap()
            .economy
            .commerce
            .employments["2"]
            .active
    );
    cmd(&mut state, CONN, "revoke oak Alice");
    cmd(&mut state, ALICE, "payroll oak stop 1");
    cmd(&mut state, ALICE, &format!("unbind {worker_uuid}"));
    cmd(&mut state, ALICE, "build house");
    let record = state.settlements.get(id).unwrap();
    assert!(record.economy.commerce.employments["1"].active);
    assert!(record.orders.is_empty());
    assert_eq!(
        state
            .entities
            .row(worker)
            .villager
            .as_ref()
            .unwrap()
            .settlement,
        Some(id)
    );
}

#[test]
fn management_roleless_save_keeps_accepted_and_pending_managers_not_co_owners() {
    let mut state = joined(0);
    let id = town(&mut state, PLAYER);
    run_tick(&mut state, &[join(ALICE, 1, "Alice"), join(BOB, 2, "Bob")]);
    cmd(&mut state, CONN, "invite oak Alice");
    cmd(&mut state, ALICE, "accept oak");
    cmd(&mut state, CONN, "invite oak Bob");
    let mut rows = persistence::checkpoint_rows(&state, state.tick).unwrap();
    let row = rows.get_mut(&persistence::row_key(id)).unwrap();
    let mut data: serde_json::Value = serde_json::from_slice(&row.payload).unwrap();
    for entry in data["value"]["managers"].as_array_mut().unwrap() {
        entry.as_object_mut().unwrap().remove("role");
    }
    row.payload = serde_json::to_vec(&data).unwrap();
    let mut state = joined(0);
    persistence::hydrate_dimension(&mut state, &rows, &crate::journal::Replay::default(), id.0)
        .unwrap();
    run_tick(
        &mut state,
        &[
            join(ALICE, 1, "Ivy"),
            join(BOB, 2, "Bob"),
            join(GUEST, 3, "Guest"),
        ],
    );
    cmd(&mut state, BOB, "rename oak early");
    cmd(&mut state, ALICE, "rename oak elm");
    assert_eq!(state.settlements.get(id).unwrap().name, "elm");
    cmd(&mut state, ALICE, "revoke elm Bob");
    cmd(&mut state, BOB, "accept elm");
    cmd(&mut state, BOB, "rename elm ash");
    for actor in [ALICE, BOB] {
        cmd(&mut state, actor, "invite ash Guest member");
        cmd(&mut state, actor, "remove ash");
        assert!(!last_dialog(&cmd(&mut state, actor, "menu")).has("managers"));
    }
    assert_eq!(state.settlements.get(id).unwrap().name, "ash");
    assert!(!last_dialog(&cmd(&mut state, GUEST, "menu")).has("accept"));
}

#[test]
fn management_decline_leave_and_reissued_roles_require_the_displayed_grant() {
    let mut state = joined(0);
    let id = town(&mut state, PLAYER);
    run_tick(&mut state, &[join(ALICE, 1, "Alice"), join(BOB, 2, "Bob")]);
    set_locale(&mut state, "ru_ru");
    let hub = cmd(&mut state, CONN, "menu");
    let roster = submit(
        &mut state,
        CONN,
        "managers",
        control(&hub, "managers"),
        None,
    );
    let labels = last_dialog(&roster);
    assert!(labels.label_of("invite_co_owner").contains("Совладелец"));
    assert!(labels.label_of("invite_member").contains("Участник"));
    let invite = |state: &mut TickState, action: &str, player: &str| {
        submit(
            state,
            CONN,
            action,
            control(&roster, action),
            Some(("player", player)),
        )
    };
    invite(&mut state, "invite_member", "Alice");
    let pending = cmd(&mut state, ALICE, "menu");
    assert!(last_dialog(&pending).body.contains("Member"));
    cmd(&mut state, ALICE, "leave oak");
    submit(
        &mut state,
        ALICE,
        "decline",
        control(&pending, "decline"),
        None,
    );
    assert!(!last_dialog(&cmd(&mut state, ALICE, "menu")).has("accept"));

    invite(&mut state, "invite_co_owner", "Alice");
    submit(
        &mut state,
        ALICE,
        "accept",
        control(&pending, "accept"),
        None,
    );
    cmd(&mut state, ALICE, "rename oak stale");
    assert_eq!(state.settlements.get(id).unwrap().name, "oak");
    let current = cmd(&mut state, ALICE, "menu");
    assert!(last_dialog(&current).body.contains("Co-owner"));
    let joined = submit(
        &mut state,
        ALICE,
        "accept",
        control(&current, "accept"),
        None,
    );
    let delegated = submit(
        &mut state,
        ALICE,
        "managers",
        control(&joined, "managers"),
        None,
    );
    assert!(!last_dialog(&delegated).has("invite_co_owner"));
    submit(
        &mut state,
        ALICE,
        "invite_co_owner",
        control(&roster, "invite_co_owner"),
        Some(("player", "Bob")),
    );
    assert!(!last_dialog(&cmd(&mut state, BOB, "menu")).has("accept"));
    invite(&mut state, "invite_co_owner", "Bob");
    cmd(&mut state, ALICE, "revoke oak Bob");
    cmd(&mut state, BOB, "accept oak");
    cmd(&mut state, ALICE, "revoke oak Bob");
    cmd(&mut state, ALICE, "demote oak Bob");
    cmd(&mut state, ALICE, "decline oak");
    cmd(&mut state, ALICE, "remove oak");
    assert!(last_dialog(&cmd(&mut state, BOB, "menu")).has("managers"));
    assert!(last_dialog(&cmd(&mut state, ALICE, "menu")).has("managers"));
    cmd(&mut state, CONN, "revoke oak Bob");
    assert!(!last_dialog(&cmd(&mut state, BOB, "menu")).has("managers"));
    cmd(&mut state, ALICE, "invite oak Bob member");
    cmd(&mut state, BOB, "decline oak");
    assert!(!last_dialog(&cmd(&mut state, BOB, "menu")).has("accept"));
    cmd(&mut state, ALICE, "invite oak Bob member");
    cmd(&mut state, BOB, "accept oak");
    assert!(last_dialog(&cmd(&mut state, BOB, "menu")).has("storage"));
    cmd(&mut state, ALICE, "revoke oak Bob");
    assert!(!last_dialog(&cmd(&mut state, BOB, "menu")).has("storage"));
    submit(&mut state, ALICE, "leave", control(&joined, "leave"), None);
    cmd(&mut state, ALICE, "rename oak left");
    assert_eq!(state.settlements.get(id).unwrap().name, "oak");
    assert!(!last_dialog(&cmd(&mut state, ALICE, "menu")).has("leave"));
}

fn admit_anchor(state: &mut TickState) {
    state.tickets.insert(
        "role-village".into(),
        (crate::boundary::ChunkPos { x: 0, z: 0 }, 0),
    );
    state.world.ensure_blocking(&state.desired_chunks());
    state.refresh_active_chunks(state.tick);
}

fn shift(state: &mut TickState, connection: ConnectionId, slot: i16) -> Vec<PlayerChange> {
    let entity = state.connections.entity_of(connection).unwrap();
    let menu = state.players[&entity].open.as_ref().unwrap();
    let input = PlayerInput::ContainerClick {
        connection,
        window: menu.window,
        state_id: menu.state_id,
        slot,
        button: 0,
        mode: mc_inventory::ClickMode::QuickMove,
    };
    send(state, connection, input)
}

#[test]
fn management_offline_founder_delegation_demotion_and_contributions_survive_restart() {
    let dir = tempfile::tempdir().unwrap();
    let mut config = crate::CoreConfig::new(dir.path().to_owned(), 42);
    config.view_distance = 0;
    config.simulation_distance = 0;
    config.spawn_protection = 0;
    let (mut world, mut state) = OracleWorld::create(config).unwrap();
    admit_anchor(&mut state);
    state.world.set_world_spawn([8, 201, 8], [0.0; 2]);
    for x in 6..=10 {
        for z in 6..=10 {
            state
                .world
                .set_block(x, 200, z, state.registry.states.stone);
            for y in 201..=203 {
                state.world.set_block(x, y, z, state.registry.states.air);
            }
        }
    }
    state.world.fold_overlay();
    run_tick(
        &mut state,
        &[
            join(CONN, 9, "Founder"),
            join(ALICE, 1, "Alice"),
            join(GUEST, 3, "Greg"),
        ],
    );
    let founder = state.connections.entity_of(CONN).unwrap();
    let slot = state.entities.slot_of(founder).unwrap();
    state.entities.set_pos(slot, [8.5, 201.0, 8.5]);
    state.entities.set_ground(slot, true);
    cmd(&mut state, CONN, "create Bereg");
    cmd(&mut state, CONN, "create Bor");
    let shore = state.settlements.find("Bereg").unwrap();
    let id = shore.id;
    let [x, y, z] = shore.bootstrap_storage.expect("real starter chest");
    let other = state.settlements.find("Bor").unwrap().id;
    let stone = state
        .registry
        .items
        .id_of(&Identifier::parse("minecraft:cobblestone").unwrap())
        .unwrap();
    let stock = |state: &TickState| {
        state.block_entities[&(x, y, z)]
            .slots
            .iter()
            .filter(|s| s.item_id == stone)
            .map(|s| s.count)
            .sum::<i32>()
    };
    cmd(&mut state, CONN, "invite Bereg Alice co-owner");
    cmd(&mut state, ALICE, "invite Bereg Greg member");
    cmd(&mut state, ALICE, "rename Bereg early");
    assert_eq!(state.settlements.get(id).unwrap().name, "Bereg");
    cmd(&mut state, CONN, "invite Bereg Greg");
    cmd(&mut state, GUEST, "accept Bereg");
    cmd(&mut state, ALICE, "accept Bereg");

    // The founder is offline. A new connection and name retain the UUID;
    // a different player using the old name has no privileges.
    let mut state = world.restart(state, |_| {}).unwrap();
    admit_anchor(&mut state);
    let deputy = ConnectionId(24);
    let stranger = ConnectionId(25);
    run_tick(
        &mut state,
        &[
            join(deputy, 1, "Ivy"),
            join(BOB, 2, "Bob"),
            join(GUEST, 3, "Greg"),
            join(stranger, 4, "Alice"),
        ],
    );
    assert!(!state.plugin_players.is_operator(deputy));
    cmd(&mut state, stranger, "rename Bereg stolen");
    cmd(&mut state, deputy, "rename Bereg Shore");
    assert_eq!(state.settlements.get(id).unwrap().name, "Shore");
    cmd(&mut state, deputy, "rename Shore Bereg");
    cmd(&mut state, deputy, "remove Bereg");
    cmd(&mut state, deputy, "invite Bor Bob member");
    cmd(&mut state, deputy, "invite Bereg Alice manager");
    cmd(&mut state, stranger, "accept Bereg");
    cmd(&mut state, stranger, "rename Bereg Coast");
    assert_eq!(state.settlements.get(id).unwrap().name, "Coast");
    // The name Alice still labels the deputy's old grant. A UUID selects
    // just the intended manager, not the old name holder.
    cmd(
        &mut state,
        deputy,
        &format!("revoke Coast {}", Uuid::from_u128(4)),
    );
    cmd(&mut state, stranger, "rename Coast forbidden");
    cmd(&mut state, deputy, "rename Coast Bereg");
    let hub = cmd(&mut state, deputy, "menu");
    let roster = submit(
        &mut state,
        deputy,
        "managers",
        control(&hub, "managers"),
        None,
    );
    let invite = control(&roster, "invite_member");
    submit(
        &mut state,
        deputy,
        "invite_member",
        invite.clone(),
        Some(("player", "Bob")),
    );
    let mine = cmd(&mut state, BOB, "menu mine");
    assert_eq!(last_dialog(&mine).label_of("main"), "Bereg · Invitation");
    cmd(&mut state, BOB, "accept Bereg");
    let mine = cmd(&mut state, BOB, "menu mine");
    let villages = last_dialog(&mine);
    assert_eq!(villages.label_of("main"), "Bereg · Member");
    assert!(
        !villages
            .actions
            .iter()
            .any(|(label, _)| label.contains("Bor"))
    );
    let home = submit(&mut state, BOB, "main", control(&mine, "main"), None);
    assert!(last_dialog(&home).body.contains("Deposit only"));
    assert!(!last_dialog(&home).has("managers"));
    cmd(&mut state, BOB, "rename Bereg notmine");
    cmd(&mut state, BOB, "build house");
    cmd(&mut state, BOB, "remove Bereg");
    assert!(state.settlements.get(id).unwrap().orders.is_empty());
    cmd(&mut state, BOB, "invite Bereg Alice manager");
    assert!(!last_dialog(&cmd(&mut state, stranger, "menu")).has("accept"));
    run_tick(&mut state, &[join(CONN, 9, "Founder")]);
    let owner_hub = cmd(&mut state, CONN, "menu");
    let owner_roster = submit(
        &mut state,
        CONN,
        "managers",
        control(&owner_hub, "managers"),
        None,
    );
    submit(
        &mut state,
        CONN,
        "demote",
        control(&owner_roster, "demote"),
        None,
    );
    submit(
        &mut state,
        CONN,
        "revoke",
        control(&owner_roster, "revoke"),
        None,
    );
    submit(
        &mut state,
        deputy,
        "invite_member",
        invite,
        Some(("player", "Alice")),
    );
    cmd(&mut state, deputy, "invite Bereg Alice manager");
    cmd(&mut state, deputy, "revoke Bereg Greg");
    cmd(&mut state, deputy, "revoke Bereg Bob");
    cmd(&mut state, deputy, "rename Bereg stale");
    assert!(!last_dialog(&cmd(&mut state, stranger, "menu")).has("accept"));
    assert_eq!(state.settlements.get(id).unwrap().name, "Bereg");
    assert_eq!(state.settlements.get(other).unwrap().name, "Bor");
    assert_eq!(
        state.settlements.get(id).unwrap().owner,
        Some(Uuid::from_u128(9).to_string())
    );

    // Both members fund the same store, using the actual player-slot offset
    // of a six-row chest. The returned image must show both sides of the move.
    let mut total = 0;
    for (connection, amount) in [(BOB, 7), (deputy, 5)] {
        assert!(!state.plugin_players.is_operator(connection));
        let player = state.connections.entity_of(connection).unwrap();
        state.players.get_mut(&player).unwrap().inventory.slots[9] =
            mc_data::ItemStack::new(stone, amount);
        cmd(&mut state, connection, "menu storage");
        let image = shift(&mut state, connection, 54);
        total += amount;
        assert!(image.iter().any(|change| matches!(change,
            PlayerChange::MenuContents { slots, .. } if slots.len() > 54 && slots[54].is_none()
            && slots[0].as_ref().is_some_and(|s| s.item_id == stone && s.count == total)
        )));
        assert_eq!(stock(&state), total);
        shift(&mut state, connection, 0);
        assert_eq!(stock(&state), total);
    }
    cmd(&mut state, CONN, "revoke Bereg Bob");
    let mut state = world.restart(state, |_| {}).unwrap();
    admit_anchor(&mut state);
    run_tick(
        &mut state,
        &[
            join(ALICE, 1, "Ivy"),
            join(BOB, 2, "Bob"),
            join(GUEST, 3, "Greg"),
        ],
    );
    assert_eq!(stock(&state), 12);
    let member = last_dialog(&cmd(&mut state, ALICE, "menu"));
    assert!(member.has("storage") && member.has("leave") && !member.has("managers"));
    // Outside both villages there is no local menu fallback. The old My
    // villages button still names Bereg, but now opens a visitor view.
    let former = state.connections.entity_of(BOB).unwrap();
    let slot = state.entities.slot_of(former).unwrap();
    state.entities.set_pos(slot, [8.5, 270.0, 8.5]);
    let outside = cmd(&mut state, BOB, "menu mine");
    assert!(
        chat(&outside)
            .iter()
            .any(|line| line.contains("No memberships"))
    );
    let former = last_dialog(&submit(
        &mut state,
        BOB,
        "main",
        control(&mine, "main"),
        None,
    ));
    assert!(former.body.contains("View only"));
    assert!(!former.has("storage") && !former.has("leave") && !former.has("accept"));
    submit(&mut state, BOB, "storage", control(&home, "storage"), None);
    shift(&mut state, BOB, 0);
    assert_eq!(stock(&state), 12);
    cmd(&mut state, ALICE, "rename Bereg forbidden");
    cmd(&mut state, GUEST, "rename Bereg Bay");
    assert_eq!(state.settlements.get(id).unwrap().name, "Bay");
    assert!(!last_dialog(&cmd(&mut state, GUEST, "menu")).has("managers"));
}

#[test]
fn management_legacy_rows_deny_strangers_and_ambiguous_grants_refuse_recovery() {
    use crate::journal::Replay;
    let mut state = joined(0);
    let id = town(&mut state, PLAYER);
    run_tick(&mut state, &[join(ALICE, 1, "Alice")]);
    cmd(&mut state, CONN, "invite oak Alice");
    cmd(&mut state, ALICE, "accept oak");
    let mut rows = persistence::checkpoint_rows(&state, state.tick).unwrap();
    let key = persistence::row_key(id);
    let mut row: serde_json::Value = serde_json::from_slice(&rows[&key].payload).unwrap();
    let grants = row["value"]["managers"].as_array_mut().unwrap();
    grants.push(grants[0].clone());
    rows.get_mut(&key).unwrap().payload = serde_json::to_vec(&row).unwrap();
    let mut fresh = joined(0);
    assert!(persistence::hydrate_dimension(&mut fresh, &rows, &Replay::default(), id.0).is_err());
    row["value"].as_object_mut().unwrap().remove("managers");
    rows.get_mut(&key).unwrap().payload = serde_json::to_vec(&row).unwrap();
    persistence::hydrate_dimension(&mut fresh, &rows, &Replay::default(), id.0).unwrap();
    run_tick(&mut fresh, &[join(ALICE, 1, "Alice")]);
    cmd(&mut fresh, ALICE, "rename oak stolen");
    assert_eq!(fresh.settlements.get(id).unwrap().name, "oak");
    cmd(&mut fresh, CONN, "rename oak preserved");
    assert_eq!(fresh.settlements.get(id).unwrap().name, "preserved");
}

#[test]
fn management_last_page_revoked_before_click_shows_remaining_villages() {
    let mut state = joined(0);
    run_tick(&mut state, &[join(BOB, 2, "Bob")]);
    for name in ["Alder", "Birch", "Cedar", "Dale", "Elm"] {
        cmd(&mut state, CONN, &format!("create {name}"));
        cmd(&mut state, CONN, &format!("invite {name} Bob member"));
    }
    let first = cmd(&mut state, BOB, "menu mine");
    let next = control(&first, "mine");
    let second = submit(&mut state, BOB, "mine", next.clone(), None);
    assert_eq!(last_dialog(&second).label_of("main"), "Elm · Invitation");
    cmd(&mut state, CONN, "revoke Elm Bob");
    let stale = submit(&mut state, BOB, "mine", next, None);
    let remaining = last_dialog(&stale);
    for name in ["Alder", "Birch", "Cedar", "Dale"] {
        assert!(
            remaining
                .actions
                .iter()
                .any(|(label, _)| label == &format!("{name} · Invitation"))
        );
    }
    assert!(!remaining.has("mine"));
    assert!(
        !remaining
            .actions
            .iter()
            .any(|(label, _)| label.contains("Elm"))
    );
}
