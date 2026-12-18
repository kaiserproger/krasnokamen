use std::num::NonZeroUsize;
use std::sync::Arc;

use super::*;
use mc_script::{
    COMPONENT_PLUGIN_API_VERSION, CommandBatch, HostCommandAdmission, ScriptEventKind,
    ScriptInventoryMenuItem, ScriptInventoryMenuSlot, ScriptInventoryStorageTransaction,
    ScriptPluginManifest, ScriptStorageMutation,
};

fn fixture() -> (TickState, EntityId) {
    let registry = Arc::new(crate::registry::CoreRegistry::load(None).unwrap());
    let terrain = mc_worldgen::TerrainGenerator::new(42, registry.blocks.clone());
    let spawn = terrain.locate_safe_spawn().unwrap();
    let generator: Arc<dyn mc_world::ChunkGenerator> = Arc::new(terrain);
    let world = crate::world::ChunkWorld::new(
        42,
        generator,
        &registry,
        mc_world::BlockStateId(registry.states.air),
        [spawn.block_x, spawn.surface_y + 1, spawn.block_z],
        mc_world::OVERWORLD_GEOMETRY,
    );
    let mut state = TickState::new(registry, world, 2, 512);
    crate::tick::run_tick(
        &mut state,
        &[PlayerInput::Join {
            connection: ConnectionId(1),
            uuid: uuid::Uuid::new_v4(),
            name: "Shopper".into(),
            permission_level: 0,
        }],
    );
    let entity = state.connections.entity_of(ConnectionId(1)).unwrap();
    (state, entity)
}

async fn admit(owner: &str, command: ScriptCommand) -> AdmittedScriptCommand {
    let manifest =
        ScriptPluginManifest::new(owner, "Player test", "0.1.0", COMPONENT_PLUGIN_API_VERSION)
            .declare_inventory_storage_transactions()
            .declare_player_inventory()
            .declare_inventory_menus()
            .declare_zones()
            .declare_auth()
            .validate()
            .unwrap();
    let admission = HostCommandAdmission::from_manifest(&manifest);
    let one = NonZeroUsize::new(1).unwrap();
    let (boundary, endpoint) = mc_script::script_boundary_pair(one, one);
    let mut batch = CommandBatch::new(one);
    batch
        .try_push_authorized(command, &manifest.to_command_capabilities())
        .unwrap();
    endpoint.try_submit_plugin_batch(&admission, batch).unwrap();
    boundary
        .accept_host_command(boundary.recv_command().await.unwrap())
        .unwrap()
}

fn item(state: &TickState, resource: &str, count: i32) -> ItemStack {
    ItemStack::new(
        state
            .registry
            .items
            .id_of(&Identifier::parse(resource).unwrap())
            .unwrap(),
        count,
    )
}

fn purchase(expected_version: Option<u64>, currency: i16, goods: i16) -> ScriptCommand {
    ScriptCommand::InventoryStorageTransaction {
        transaction: ScriptInventoryStorageTransaction::try_new(
            "purchase",
            ScriptPlayerId::new(1),
            vec![
                ScriptInventoryResourceDelta::try_new("minecraft:emerald", currency).unwrap(),
                ScriptInventoryResourceDelta::try_new("minecraft:apple", goods).unwrap(),
            ],
            vec![ScriptStorageMutation::CompareAndSwap {
                key: "shop-ledger".into(),
                expected_version,
                value: "purchased".into(),
            }],
        )
        .unwrap(),
    }
}

#[tokio::test]
async fn native_inventory_and_storage_share_one_replayable_tick_batch() {
    let (mut state, entity) = fixture();
    state.players.get_mut(&entity).unwrap().inventory.slots[0] =
        item(&state, "minecraft:emerald", 8);
    let event = execute(&mut state, admit("shop", purchase(None, -3, 2)).await).unwrap();
    assert!(matches!(
        event.kind(),
        ScriptEventKind::InventoryStorageTransactionResult {
            committed: true,
            ..
        }
    ));
    assert_eq!(event.target_plugin_id(), Some("shop"));
    assert_eq!(state.players[&entity].inventory.slots[0].count, 5);
    assert_eq!(
        state
            .plugins
            .record("shop", "shop-ledger")
            .unwrap()
            .value
            .as_deref(),
        Some("purchased")
    );
    let (output, _, _) = crate::tick::run_tick(&mut state, &[]);
    let entries = crate::core::journal_entries_for_tick(&mut state, &output).unwrap();
    assert!(
        entries
            .iter()
            .any(|entry| matches!(entry, crate::journal::JournalEntry::Plugins { .. }))
    );
    assert!(
        entries
            .iter()
            .any(|entry| matches!(entry, crate::journal::JournalEntry::Player { .. }))
    );
    let batches = [(output.tick, output.tick, entries)];
    let replay = crate::journal::replay_batches(crate::journal::Replay::default(), &batches);
    let replay = crate::journal::replay_batches(replay, &batches);
    let uuid = state
        .connections
        .uuid_of(ConnectionId(1))
        .unwrap()
        .to_string();
    assert_eq!(
        replay.players[&uuid].inventory,
        state.players[&entity].inventory.slots
    );
    assert_eq!(replay.plugins, state.plugins);
    assert_eq!(replay.players[&uuid].inventory[0].count, 5);
}

#[tokio::test]
async fn stale_storage_fence_does_not_debit_native_inventory() {
    let (mut state, entity) = fixture();
    state.players.get_mut(&entity).unwrap().inventory.slots[0] =
        item(&state, "minecraft:emerald", 8);
    let mutations = [ScriptStorageMutation::CompareAndSwap {
        key: "shop-ledger".into(),
        expected_version: None,
        value: "already-exists".into(),
    }];
    state.plugins.apply_storage("shop", &mutations);
    let inventory = state.players[&entity].inventory.clone();
    let plugins = state.plugins.clone();
    let event = execute(&mut state, admit("shop", purchase(None, -3, 2)).await).unwrap();
    assert!(matches!(
        event.kind(),
        ScriptEventKind::InventoryStorageTransactionResult {
            committed: false,
            ..
        }
    ));
    assert_eq!(state.players[&entity].inventory, inventory);
    assert_eq!(state.plugins, plugins);
}

#[tokio::test]
async fn insufficient_stock_and_capacity_leave_both_authorities_unchanged() {
    for full in [false, true] {
        let (mut state, entity) = fixture();
        let emerald = item(&state, "minecraft:emerald", if full { 64 } else { 1 });
        let stone = item(&state, "minecraft:stone", 64);
        let player = state.players.get_mut(&entity).unwrap();
        player.inventory.slots[0] = emerald;
        if full {
            player.inventory.slots[1..36].fill(stone);
        }
        let inventory = player.inventory.clone();
        let plugins = state.plugins.clone();
        let event = execute(&mut state, admit("shop", purchase(None, -3, 2)).await).unwrap();
        assert!(matches!(
            event.kind(),
            ScriptEventKind::InventoryStorageTransactionResult {
                committed: false,
                ..
            }
        ));
        assert_eq!(state.players[&entity].inventory, inventory);
        assert_eq!(state.plugins, plugins);
    }
}

#[tokio::test]
async fn menu_click_is_targeted_and_display_items_never_enter_custody() {
    let (mut state, entity) = fixture();
    let menu = ScriptInventoryMenu::try_new(
        "shop-menu",
        "Shop",
        vec![ScriptInventoryMenuSlot::new(
            8,
            ScriptInventoryMenuItem::try_new("minecraft:apple", 1, Some("Buy apple".into()))
                .unwrap(),
        )],
    )
    .unwrap();
    execute(
        &mut state,
        admit(
            "shop",
            ScriptCommand::OpenInventoryMenu {
                player_id: ScriptPlayerId::new(1),
                menu,
            },
        )
        .await,
    );
    let native = state.players[&entity].open.as_ref().unwrap();
    let window = native.window;
    let state_id = native.state_id;
    let before = state.players[&entity].inventory.clone();
    let (consumed, event) = menu_input(
        &mut state,
        &PlayerInput::ContainerClick {
            connection: ConnectionId(1),
            window,
            state_id,
            slot: 8,
            button: 0,
            mode: ClickMode::Pickup,
        },
    );
    assert!(consumed);
    let event = event.unwrap();
    assert_eq!(event.target_plugin_id(), Some("shop"));
    assert!(
        matches!(event.kind(), ScriptEventKind::InventoryMenuClicked {
        menu_id, slot: 8, click: ScriptInventoryClick::Primary, .. } if menu_id == "shop-menu")
    );
    assert_eq!(state.players[&entity].inventory, before);
    assert!(
        state.players[&entity]
            .open
            .as_ref()
            .unwrap()
            .carried
            .is_empty()
    );
    let (_, stale) = menu_input(
        &mut state,
        &PlayerInput::ContainerClick {
            connection: ConnectionId(1),
            window,
            state_id: state_id + 1,
            slot: 8,
            button: 0,
            mode: ClickMode::Pickup,
        },
    );
    assert!(stale.is_none());
    execute(
        &mut state,
        admit(
            "foreign",
            ScriptCommand::CloseInventoryMenu {
                player_id: ScriptPlayerId::new(1),
                menu_id: "shop-menu".into(),
            },
        )
        .await,
    );
    assert!(state.players[&entity].open.is_some());
    let (consumed, _) = menu_input(
        &mut state,
        &PlayerInput::ContainerClose {
            connection: ConnectionId(1),
            window,
        },
    );
    assert!(consumed);
    assert!(state.players[&entity].open.is_none());
    assert_eq!(state.players[&entity].inventory, before);
}

/// A client that repeats a click on a plugin menu sends one durable event per
/// click (the state id of an unchanged menu never advances). While the plugin's
/// callbacks stall, those clicks must be dropped past the backlog limit, not fill
/// the queue and halt the world.
#[tokio::test]
async fn a_stalled_plugin_drops_menu_clicks_instead_of_halting_the_world() {
    use crate::plugin_backlog_tests::{tick_with_inputs, try_recv};
    const CLICKS_PER_TICK: usize = 64;
    const TICKS: usize = 64;
    let (mut state, entity) = fixture();
    let menu = ScriptInventoryMenu::try_new(
        "shop-menu",
        "Shop",
        vec![ScriptInventoryMenuSlot::new(
            8,
            ScriptInventoryMenuItem::try_new("minecraft:apple", 1, Some("Buy apple".into()))
                .unwrap(),
        )],
    )
    .unwrap();
    execute(
        &mut state,
        admit(
            "shop",
            ScriptCommand::OpenInventoryMenu {
                player_id: ScriptPlayerId::new(1),
                menu,
            },
        )
        .await,
    );
    let capacity = NonZeroUsize::new(4).unwrap();
    let (boundary, mut endpoint) = mc_script::script_boundary_pair(capacity, capacity);
    let manifest = ScriptPluginManifest::new("shop", "Shop", "0.1.0", COMPONENT_PLUGIN_API_VERSION)
        .declare_inventory_menus()
        .validate()
        .unwrap();
    endpoint.register_plugin_routes(&manifest).unwrap();
    state.plugin_runtime = Some(crate::plugin::PluginRuntime::with_test_boundary(boundary));
    let clicks = |state: &TickState, count: usize| -> Vec<PlayerInput> {
        let native = state.players[&entity].open.as_ref().unwrap();
        (0..count)
            .map(|_| PlayerInput::ContainerClick {
                connection: ConnectionId(1),
                window: native.window,
                state_id: native.state_id,
                slot: 8,
                button: 0,
                mode: ClickMode::Pickup,
            })
            .collect()
    };
    for tick in 0..TICKS {
        let inputs = clicks(&state, CLICKS_PER_TICK);
        let (sealed, _) = tick_with_inputs(&mut state, &inputs);
        assert_eq!(
            sealed,
            Ok(true),
            "tick {tick}: menu clicks must not halt the world while the plugin stalls"
        );
    }
    assert!(
        state.plugin_runtime.as_ref().unwrap().backlog_len()
            < mc_script::MAX_SCRIPT_EVENT_QUEUE_CAPACITY
    );

    let written = state.tick;
    let mut delivered_clicks = 0;
    loop {
        let before = delivered_clicks;
        crate::plugin::acknowledge_events(&mut state, written);
        while let Some(event) = try_recv(&mut endpoint) {
            delivered_clicks += usize::from(matches!(
                event.kind(),
                ScriptEventKind::InventoryMenuClicked { .. }
            ));
        }
        if delivered_clicks == before {
            break;
        }
    }
    assert!(delivered_clicks > 0, "clicks under the limit are delivered");
    assert!(
        delivered_clicks <= crate::plugin::COMMAND_BACKLOG_LIMIT + capacity.get(),
        "clicks past the backlog limit are dropped, not queued: {delivered_clicks}"
    );

    let inputs = clicks(&state, 1);
    let (sealed, _) = tick_with_inputs(&mut state, &inputs);
    assert_eq!(sealed, Ok(true));
    let mut reached_the_plugin = false;
    while let Some(event) = try_recv(&mut endpoint) {
        reached_the_plugin |= matches!(event.kind(), ScriptEventKind::InventoryMenuClicked { .. });
    }
    assert!(reached_the_plugin, "a drained plugin takes clicks again");
}

#[tokio::test]
async fn protected_zones_restore_and_enforce_owner_operator_and_dimension() {
    let (mut state, actor) = fixture();
    let allowed = uuid::Uuid::new_v4().to_string();
    let zone = ScriptAxisAlignedZone::try_new_with_protection(
        "claim",
        "minecraft:overworld",
        ScriptPosition::try_new(0.0, 0.0, 0.0).unwrap(),
        ScriptPosition::try_new(9.0, 100.0, 9.0).unwrap(),
        Some(ScriptZoneProtection::try_new([&allowed], false).unwrap()),
    )
    .unwrap();
    let event = execute(
        &mut state,
        admit("towns", ScriptCommand::UpsertZone { zone }).await,
    )
    .unwrap();
    assert!(matches!(
        event.kind(),
        ScriptEventKind::ZoneCommandResult { accepted: true, .. }
    ));
    let at = BlockPos { x: 4, y: 64, z: 4 };
    assert!(!allows_block(&state, actor, at));
    state.plugin_players = PlayerAuthority::default();
    let encoded = serde_json::to_vec(&state.plugins).unwrap();
    state.plugins = serde_json::from_slice(&encoded).unwrap();
    restore(&mut state).unwrap();
    assert!(!allows_block(&state, actor, at));
    assert!(!allows_plugin_bounds(
        &state,
        "builder",
        "minecraft:overworld",
        [9, 64, 9],
        [12, 80, 12]
    ));
    assert!(allows_plugin_bounds(
        &state,
        "towns",
        "minecraft:overworld",
        [9, 64, 9],
        [12, 80, 12]
    ));
    assert!(allows_plugin_bounds(
        &state,
        "builder",
        "minecraft:overworld",
        [10, 64, 10],
        [12, 80, 12]
    ));
    assert!(allows_plugin_bounds(
        &state,
        "builder",
        "minecraft:the_nether",
        [4, 64, 4],
        [5, 80, 5]
    ));
    state.plugin_players.observe_permission(ConnectionId(1), 2);
    assert!(allows_block(&state, actor, at));
    state.plugin_players.observe_permission(ConnectionId(1), 0);
    assert!(allows_block(&state, actor, BlockPos { x: 10, ..at }));
    state.dimension = crate::dimensions::Dimension::Nether;
    assert!(allows_block(&state, actor, at));
    state.dimension = crate::dimensions::Dimension::Overworld;
    execute(
        &mut state,
        admit(
            "towns",
            ScriptCommand::RemoveZone {
                zone_id: "claim".into(),
            },
        )
        .await,
    );
    assert!(allows_block(&state, actor, at));
    assert!(state.plugins.get_domain("towns", ZONES).is_none());
    let zone = ScriptAxisAlignedZone::try_new(
        "event-only",
        "minecraft:overworld",
        ScriptPosition::try_new(0.0, 0.0, 0.0).unwrap(),
        ScriptPosition::try_new(9.0, 100.0, 9.0).unwrap(),
    )
    .unwrap();
    execute(
        &mut state,
        admit("towns", ScriptCommand::UpsertZone { zone }).await,
    );
    assert!(allows_plugin_bounds(
        &state,
        "builder",
        "minecraft:overworld",
        [4, 64, 4],
        [5, 80, 5]
    ));
}

#[tokio::test]
async fn player_inventory_answers_unknown_resource_without_partial_mutation() {
    let (mut state, entity) = fixture();
    let before = state.players[&entity].inventory.clone();
    let command = ScriptCommand::PlayerInventoryTransaction {
        transaction: mc_script::ScriptPlayerInventoryTransaction::try_new(
            "unknown",
            ScriptPlayerId::new(1),
            vec![
                ScriptInventoryResourceDelta::try_new("minecraft:apple", 2).unwrap(),
                ScriptInventoryResourceDelta::try_new("example:missing", 1).unwrap(),
            ],
        )
        .unwrap(),
    };
    let event = execute(&mut state, admit("shop", command).await).unwrap();
    assert!(matches!(
        event.kind(),
        ScriptEventKind::PlayerInventoryTransactionResult {
            failure: Some(ScriptPlayerInventoryFailure::UnknownResource),
            ..
        }
    ));
    assert_eq!(event.target_plugin_id(), Some("shop"));
    assert_eq!(state.players[&entity].inventory, before);
}

#[test]
fn loader_ready_requires_live_session_and_is_discarded_on_leave() {
    let (mut state, _) = fixture();
    note_loader_ready(&mut state, ConnectionId(999));
    assert!(
        !state
            .plugin_players
            .loader_ready
            .contains(&ConnectionId(999))
    );
    note_loader_ready(&mut state, ConnectionId(1));
    assert!(state.plugin_players.loader_ready.contains(&ConnectionId(1)));
    menu_input(
        &mut state,
        &PlayerInput::Leave {
            connection: ConnectionId(1),
        },
    );
    assert!(!state.plugin_players.loader_ready.contains(&ConnectionId(1)));
}

#[tokio::test]
async fn loader_ready_plugin_open_assigns_an_instance_and_emits_open_view() {
    let (mut state, _) = fixture();
    let one = NonZeroUsize::new(1).unwrap();
    let (boundary, _endpoint) = mc_script::script_boundary_pair(one, one);
    state.plugin_runtime = Some(crate::plugin::PluginRuntime::with_test_boundary(boundary));
    note_loader_ready(&mut state, ConnectionId(1));
    let request = mc_script::ScriptClientViewOpen::try_new(
        "open",
        ScriptPlayerId::new(1),
        "shop:overview",
        mc_script::ScriptClientViewModel::try_new(
            0,
            1,
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            None,
        )
        .unwrap(),
    )
    .unwrap();

    let event = execute(
        &mut state,
        admit("shop", ScriptCommand::OpenClientView { request }).await,
    )
    .expect("open produces an owner outcome");

    assert!(matches!(
        event.kind(),
        ScriptEventKind::ClientViewOpened {
            view_instance_id: Some(instance),
            revision: Some(1),
            failure: None,
            ..
        } if instance.starts_with("shop:overview/")
    ));
    let PlayerChange::PluginClientView { payload } = state.outbox[&ConnectionId(1)]
        .iter()
        .find(|change| matches!(change, PlayerChange::PluginClientView { .. }))
        .expect("open view is queued for the negotiated session")
    else {
        unreachable!();
    };
    let message: serde_json::Value = serde_json::from_slice(payload).unwrap();
    assert_eq!(message["message"], "open_view");
    assert_eq!(message["view_id"], "shop:overview");
    assert_eq!(message["revision"], 1);
}

#[test]
fn native_settlements_overview_request_opens_the_settlement_dialog() {
    let (mut state, entity) = fixture();
    state.outbox.clear();
    note_loader_ready(&mut state, ConnectionId(1));
    let slot = state.entities.slot_of(entity).unwrap();
    let position = state.entities.pos(slot);
    state
        .settlements
        .create(
            &mut state.settlement_sequence,
            "oak".into(),
            state
                .connections
                .uuid_of(ConnectionId(1))
                .unwrap()
                .to_string(),
            [
                position[0].floor() as i32,
                position[1].floor() as i32,
                position[2].floor() as i32,
            ],
            48,
        )
        .unwrap();

    loader_view_request(
        &mut state,
        ConnectionId(1),
        NATIVE_SETTLEMENTS_OWNER,
        mc_script::ScriptClientViewKey::try_new(NATIVE_SETTLEMENTS_OVERVIEW).unwrap(),
    );

    assert!(
        state.outbox[&ConnectionId(1)]
            .iter()
            .any(|change| matches!(change, PlayerChange::ShowDialog { .. }))
    );
}

#[test]
fn foreign_owner_cannot_open_the_native_settlements_overview() {
    let (mut state, _) = fixture();
    state.outbox.clear();
    note_loader_ready(&mut state, ConnectionId(1));

    loader_view_request(
        &mut state,
        ConnectionId(1),
        "shop",
        mc_script::ScriptClientViewKey::try_new(NATIVE_SETTLEMENTS_OVERVIEW).unwrap(),
    );

    assert!(state.outbox.get(&ConnectionId(1)).is_none_or(Vec::is_empty));
}

#[test]
fn zone_bounds_are_inclusive_and_dimension_exact() {
    let zone = ScriptAxisAlignedZone::try_new(
        "bounds",
        "minecraft:overworld",
        ScriptPosition::try_new(-1.0, 0.0, -1.0).unwrap(),
        ScriptPosition::try_new(1.0, 2.0, 1.0).unwrap(),
    )
    .unwrap();
    assert!(contains(&zone, "minecraft:overworld", [-1.0, 0.0, -1.0]));
    assert!(contains(&zone, "minecraft:overworld", [1.0, 2.0, 1.0]));
    assert!(!contains(&zone, "minecraft:overworld", [1.001, 2.0, 1.0]));
    assert!(!contains(&zone, "minecraft:the_nether", [0.0, 1.0, 0.0]));
}

#[tokio::test]
async fn player_effects_route_to_child_world_with_one_global_plugin_authority() {
    let (mut root, _) = fixture();
    crate::tick::run_tick(
        &mut root,
        &[PlayerInput::Leave {
            connection: ConnectionId(1),
        }],
    );
    let (mut child, actor) = fixture();
    child.dimension = crate::dimensions::Dimension::Nether;
    child.players.get_mut(&actor).unwrap().inventory.slots[0] =
        item(&child, "minecraft:emerald", 8);
    root.other_dimensions
        .insert(crate::dimensions::Dimension::Nether, Box::new(child));
    let event = execute(&mut root, admit("shop", purchase(None, -3, 2)).await).unwrap();
    assert!(matches!(
        event.kind(),
        ScriptEventKind::InventoryStorageTransactionResult {
            committed: true,
            ..
        }
    ));
    assert_eq!(
        root.plugins
            .record("shop", "shop-ledger")
            .unwrap()
            .value
            .as_deref(),
        Some("purchased")
    );
    let child = &root.other_dimensions[&crate::dimensions::Dimension::Nether];
    assert_eq!(child.players[&actor].inventory.slots[0].count, 5);
    assert!(child.plugins.record("shop", "shop-ledger").is_none());
    let menu = ScriptInventoryMenu::try_new("child-shop", "Shop", vec![]).unwrap();
    execute(
        &mut root,
        admit(
            "shop",
            ScriptCommand::OpenInventoryMenu {
                player_id: ScriptPlayerId::new(1),
                menu,
            },
        )
        .await,
    );
    assert!(root.plugin_players.menus.contains_key(&ConnectionId(1)));
    assert!(
        root.other_dimensions[&crate::dimensions::Dimension::Nether].players[&actor]
            .open
            .is_some()
    );
    execute(
        &mut root,
        admit(
            "shop",
            ScriptCommand::CloseInventoryMenu {
                player_id: ScriptPlayerId::new(1),
                menu_id: "child-shop".into(),
            },
        )
        .await,
    );
    assert!(!root.plugin_players.menus.contains_key(&ConnectionId(1)));
    assert!(
        root.other_dimensions[&crate::dimensions::Dimension::Nether].players[&actor]
            .open
            .is_none()
    );
}

#[tokio::test]
async fn returning_from_child_closes_the_global_plugin_menu_before_transfer() {
    use crate::dimensions::Dimension;
    let (mut root, _) = fixture();
    let connection = ConnectionId(1);
    crate::tick::run_tick(&mut root, &[PlayerInput::Leave { connection }]);
    let (mut child, actor) = fixture();
    child.dimension = Dimension::Nether;
    root.other_dimensions
        .insert(Dimension::Nether, Box::new(child));
    let menu = ScriptInventoryMenu::try_new("child-shop", "Shop", vec![]).unwrap();
    execute(
        &mut root,
        admit(
            "shop",
            ScriptCommand::OpenInventoryMenu {
                player_id: ScriptPlayerId::new(1),
                menu,
            },
        )
        .await,
    );
    let window = root.other_dimensions[&Dimension::Nether].players[&actor]
        .open
        .as_ref()
        .unwrap()
        .window;
    crate::dimensions::travel::change_dimension(
        &mut root,
        actor,
        Dimension::Overworld,
        [8.0, 150.0, 8.0],
        crate::boundary::TravelRotation::Absolute([0.0; 2]),
        &mut Default::default(),
    )
    .unwrap();
    assert!(!root.plugin_players.menus.contains_key(&connection));
    assert!(root.players[&actor].open.is_none());
    let mut closes = root.outbox[&connection].iter().filter(|c| {
        matches!(
            c,
            PlayerChange::MenuClosed { .. } | PlayerChange::DimensionChanged { .. }
        )
    });
    assert_eq!(closes.next(), Some(&PlayerChange::MenuClosed { window }));
    assert!(matches!(
        closes.next(),
        Some(PlayerChange::DimensionChanged { .. })
    ));
    assert_eq!(closes.next(), None);
}

#[tokio::test]
async fn unlock_session_removes_the_lock_only_when_the_fence_is_enabled() {
    for required in [false, true] {
        let (mut state, _) = fixture();
        state.require_plugin_login = required;
        state.locked_sessions.insert(ConnectionId(1));
        // Journaled plugin command path: admitted through the boundary, then
        // applied by the native owner.
        let admitted = admit(
            "auth",
            ScriptCommand::UnlockSession {
                player_id: ScriptPlayerId::new(1),
            },
        )
        .await;
        assert!(crate::plugin_player::execute(&mut state, admitted).is_none());
        assert_eq!(
            state.locked_sessions.contains(&ConnectionId(1)),
            !required,
            "config off is a no-op; config on removes the exact session"
        );
    }
}

#[tokio::test]
async fn loader_block_grants_use_owned_carrier_items_atomically() {
    use mc_data::item_components::{CustomItemDefinition, ItemFacts};
    use mc_script::ScriptLoaderItemGrantFailure as Failure;

    let (mut state, actor) = fixture();
    let owners = [
        (
            "ruby-live:block",
            "ruby-live:item",
            "minecraft:pink_glazed_terracotta",
        ),
        (
            "sapphire-live:block",
            "sapphire-live:item",
            "minecraft:blue_glazed_terracotta",
        ),
    ];
    let registry = Arc::make_mut(&mut state.registry);
    registry.item_facts = std::mem::take(&mut registry.item_facts)
        .with_custom_items(
            owners.map(|(_, item, carrier)| CustomItemDefinition {
                id: Identifier::parse(item).unwrap(),
                carrier: Identifier::parse(carrier).unwrap(),
                name: item.into(),
                crafting_ingredient: None,
                facts: ItemFacts {
                    max_stack_size: Some(16),
                    ..ItemFacts::default()
                },
            }),
            &registry.items,
        )
        .unwrap();
    let declarations = owners.map(
        |(block, item, carrier)| mc_loader::CarrierBlockDeclaration {
            id: block.into(),
            name: block.into(),
            model: block.into(),
            carrier: carrier.into(),
            drop_item: item.into(),
            redstone_conductor: false,
        },
    );
    registry.carrier_blocks = mc_carrier_blocks::CarrierBlocks::admit(
        &declarations,
        &registry.blocks,
        &registry.item_facts,
    )
    .unwrap();

    for (owner, block, item) in [
        ("ruby-live", "ruby-live:block", "ruby-live:item"),
        ("sapphire-live", "sapphire-live:block", "sapphire-live:item"),
    ] {
        let request = mc_script::ScriptLoaderItemGrantRequest::try_new(
            "item-grant",
            ScriptPlayerId::new(1),
            block,
            20,
        )
        .unwrap();
        let event = execute(
            &mut state,
            admit(owner, ScriptCommand::GrantLoaderBlockItem { request }).await,
        )
        .unwrap();
        assert_eq!(event.target_plugin_id(), Some(owner));
        assert!(
            matches!(event.kind(), ScriptEventKind::LoaderItemGrantResult {
            request_id, failure: None, ..
        } if request_id == "item-grant")
        );
        let expected = mc_inventory::custom_stack(
            &state.registry.item_facts,
            &state.registry.items,
            &Identifier::parse(item).unwrap(),
        )
        .unwrap();
        let stacks: Vec<_> = state.players[&actor]
            .inventory
            .slots
            .iter()
            .filter(|stack| {
                let mut one = (*stack).clone();
                one.count = 1;
                one == expected
            })
            .collect();
        assert_eq!(stacks.iter().map(|stack| stack.count).sum::<i32>(), 20);
        assert!(stacks.iter().all(|stack| stack.count <= 16));
    }

    for (owner, block, player, expected) in [
        ("ruby-live", "sapphire-live:block", 1, Failure::NotOwned),
        ("ruby-live", "ruby-live:unknown", 1, Failure::NotOwned),
        (
            "ruby-live",
            "ruby-live:block",
            999,
            Failure::PlayerUnavailable,
        ),
    ] {
        let before = state.players[&actor].inventory.clone();
        let request = mc_script::ScriptLoaderItemGrantRequest::try_new(
            "refused",
            ScriptPlayerId::new(player),
            block,
            1,
        )
        .unwrap();
        let event = execute(
            &mut state,
            admit(owner, ScriptCommand::GrantLoaderBlockItem { request }).await,
        )
        .unwrap();
        assert!(
            matches!(event.kind(), ScriptEventKind::LoaderItemGrantResult {
            failure: Some(failure), ..
        } if *failure == expected)
        );
        assert_eq!(state.players[&actor].inventory, before);
    }

    let stone = item(&state, "minecraft:stone", 64);
    state.players.get_mut(&actor).unwrap().inventory.slots[..36].fill(stone);
    state.players.get_mut(&actor).unwrap().inventory.slots[35] = ItemStack::EMPTY;
    let before = state.players[&actor].inventory.clone();
    let request = mc_script::ScriptLoaderItemGrantRequest::try_new(
        "full",
        ScriptPlayerId::new(1),
        "ruby-live:block",
        20,
    )
    .unwrap();
    let event = execute(
        &mut state,
        admit("ruby-live", ScriptCommand::GrantLoaderBlockItem { request }).await,
    )
    .unwrap();
    assert!(matches!(
        event.kind(),
        ScriptEventKind::LoaderItemGrantResult {
            failure: Some(Failure::InventoryFull),
            ..
        }
    ));
    assert_eq!(state.players[&actor].inventory, before);

    crate::tick::run_tick(
        &mut state,
        &[PlayerInput::Leave {
            connection: ConnectionId(1),
        }],
    );
    let (mut child, child_actor) = fixture();
    child.dimension = crate::dimensions::Dimension::Nether;
    child.registry = Arc::clone(&state.registry);
    state
        .other_dimensions
        .insert(crate::dimensions::Dimension::Nether, Box::new(child));
    let request = mc_script::ScriptLoaderItemGrantRequest::try_new(
        "child",
        ScriptPlayerId::new(1),
        "ruby-live:block",
        1,
    )
    .unwrap();
    let event = execute(
        &mut state,
        admit("ruby-live", ScriptCommand::GrantLoaderBlockItem { request }).await,
    )
    .unwrap();
    assert!(matches!(
        event.kind(),
        ScriptEventKind::LoaderItemGrantResult { failure: None, .. }
    ));
    let child = &state.other_dimensions[&crate::dimensions::Dimension::Nether];
    let expected = mc_inventory::custom_stack(
        &child.registry.item_facts,
        &child.registry.items,
        &Identifier::parse("ruby-live:item").unwrap(),
    )
    .unwrap();
    assert!(
        child.players[&child_actor]
            .inventory
            .slots
            .contains(&expected)
    );
}

#[tokio::test]
async fn reserved_source_floor_refusal_preserves_inventory_kv_and_versions_atomically() {
    let (mut state, actor) = fixture();
    state.players.get_mut(&actor).unwrap().inventory.slots[0] =
        item(&state, "minecraft:emerald", 8);
    state.plugins.apply_storage(
        "shop",
        &[ScriptStorageMutation::CompareAndSwap {
            key: "shop-ledger".into(),
            expected_version: None,
            value: "before".into(),
        }],
    );
    let version = state.plugins.version("shop", "shop-ledger").unwrap();
    let endpoint = ScriptInventoryEndpoint::PlayerInventory { player_id: 1 };
    let fence = crate::plugin_inventories::load(&state, "shop", &endpoint)
        .unwrap()
        .fence;
    let request = mc_script::ScriptOperationRequest::try_new(
        "reserve-stock",
        mc_script::ScriptOperation::Inventory {
            operation: mc_script::ScriptOwnedInventoryOperation::Reserve {
                operation_id: "held-stock".into(),
                endpoint,
                resource_plan: mc_script::ScriptInventoryResourcePlan::new(vec![
                    mc_script::ScriptInventoryWorkPortion::new(
                        1,
                        vec![mc_script::ScriptInventoryMaterial::new(
                            "minecraft:emerald".into(),
                            6,
                        )],
                    ),
                ]),
                expected_revision: fence,
            },
        },
    )
    .unwrap();
    let reserved = crate::plugin_inventories::execute(&mut state, "shop", &request);
    assert_eq!(reserved.state(), mc_script::ScriptOperationState::Committed);
    let inventory = state.players[&actor].inventory.clone();
    let plugins = state.plugins.clone();

    let event = execute(
        &mut state,
        admit("shop", purchase(Some(version), -3, 2)).await,
    )
    .unwrap();
    assert_eq!(event.target_plugin_id(), Some("shop"));
    assert!(
        matches!(event.kind(), ScriptEventKind::InventoryStorageTransactionResult {
        request_id, committed: false } if request_id == "purchase")
    );
    assert_eq!(state.players[&actor].inventory, inventory);
    assert_eq!(state.plugins, plugins);
    assert_eq!(state.plugins.version("shop", "shop-ledger"), Some(version));

    let transaction = mc_script::ScriptPlayerInventoryTransaction::try_new(
        "held-debit",
        ScriptPlayerId::new(1),
        vec![ScriptInventoryResourceDelta::try_new("minecraft:emerald", -3).unwrap()],
    )
    .unwrap();
    let event = execute(
        &mut state,
        admit(
            "shop",
            ScriptCommand::PlayerInventoryTransaction { transaction },
        )
        .await,
    )
    .unwrap();
    assert_eq!(event.target_plugin_id(), Some("shop"));
    assert!(
        matches!(event.kind(), ScriptEventKind::PlayerInventoryTransactionResult {
        request_id, failure: Some(ScriptPlayerInventoryFailure::InsufficientResource),
        .. } if request_id == "held-debit")
    );
    assert_eq!(state.players[&actor].inventory, inventory);
    assert_eq!(state.plugins, plugins);
    assert_eq!(state.plugins.version("shop", "shop-ledger"), Some(version));

    // Only the held floor is protected: spending the two free units succeeds.
    let event = execute(
        &mut state,
        admit("shop", purchase(Some(version), -2, 2)).await,
    )
    .unwrap();
    assert!(matches!(
        event.kind(),
        ScriptEventKind::InventoryStorageTransactionResult {
            committed: true,
            ..
        }
    ));
    assert_eq!(state.players[&actor].inventory.slots[0].count, 6);
    assert_eq!(
        state
            .plugins
            .record("shop", "shop-ledger")
            .unwrap()
            .value
            .as_deref(),
        Some("purchased")
    );
    assert!(state.plugins.version("shop", "shop-ledger").unwrap() > version);
}

#[tokio::test]
async fn founding_chest_checks_protection_at_the_actual_candidate_cell() {
    let (mut state, actor) = fixture();
    let slot = state.entities.slot_of(actor).unwrap();
    let anchor = state.entities.pos(slot).map(|value| value.floor() as i32);
    for x in anchor[0] - 1..=anchor[0] + 1 {
        for z in anchor[2] - 1..=anchor[2] + 1 {
            if (x, z) == (anchor[0], anchor[2]) {
                continue;
            }
            for y in anchor[1] - 4..=anchor[1] + 4 {
                state.world.set_block(x, y, z, state.registry.states.stone);
                state.block_entities.remove(&(x, y, z));
            }
        }
    }
    let at = [anchor[0] + 1, anchor[1], anchor[2]];
    state
        .world
        .set_block(at[0], at[1], at[2], state.registry.states.air);
    state
        .world
        .set_block(at[0], at[1] + 1, at[2], state.registry.states.air);
    let other = uuid::Uuid::new_v4().to_string();
    let zone = ScriptAxisAlignedZone::try_new_with_protection(
        "starter",
        "minecraft:overworld",
        ScriptPosition::try_new(
            f64::from(at[0]) - 0.1,
            f64::from(at[1]) - 0.1,
            f64::from(at[2]) - 0.1,
        )
        .unwrap(),
        ScriptPosition::try_new(
            f64::from(at[0]) + 0.9,
            f64::from(at[1]) + 0.9,
            f64::from(at[2]) + 0.9,
        )
        .unwrap(),
        Some(ScriptZoneProtection::try_new([&other], false).unwrap()),
    )
    .unwrap();
    let event = execute(
        &mut state,
        admit("towns", ScriptCommand::UpsertZone { zone }).await,
    )
    .unwrap();
    assert!(matches!(
        event.kind(),
        ScriptEventKind::ZoneCommandResult { accepted: true, .. }
    ));
    assert!(crate::settlements::autonomy::storage_chest_site(&state, actor, anchor).is_none());
    assert!(
        crate::settlements::autonomy::storage_chest_site(
            &state,
            crate::command_console::EXECUTOR,
            anchor
        )
        .is_some()
    );
    let mut changes = crate::boundary::ChangeSet::default();
    crate::command_execution::execute(
        &mut state,
        ConnectionId(1),
        actor,
        &crate::commands::Command::Settlement(
            crate::settlements::commands::SettlementCommand::Create {
                name: "protected".into(),
                radius: 48,
            },
        ),
        &mut changes,
    );
    assert!(changes.blocks.is_empty());
    assert!(
        state
            .settlements
            .find("protected")
            .unwrap()
            .bootstrap_storage
            .is_none()
    );
    assert_eq!(
        crate::settlements::starter_chest::granted(
            &state,
            state.connections.uuid_of(ConnectionId(1)).unwrap()
        ),
        0
    );
}
