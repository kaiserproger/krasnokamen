use super::*;
use crate::boundary::PlayerInput;
use crate::settlements::allocator::tests::{block, test_state, villager};
use crate::tick::run_tick;
use mc_nbt::Tag;
use std::sync::Arc;

#[path = "management_tests.rs"]
mod management;

const CONN: ConnectionId = ConnectionId(7);
const PLAYER: &str = "00000000-0000-0000-0000-000000000000";

/// `test_state` plus the native work-recipe catalog, with one joined player.
fn joined(permission_level: u8) -> TickState {
    let mut state = test_state();
    let mut registry = (*state.registry).clone();
    crate::plugin_startup::apply(
        &mut registry,
        &mc_plugin_host::DeploymentContribution::default(),
        None,
        &[],
    )
    .unwrap();
    state.registry = Arc::new(registry);
    run_tick(
        &mut state,
        &[PlayerInput::Join {
            connection: CONN,
            uuid: uuid::Uuid::nil(),
            name: "Mayor".into(),
            permission_level,
        }],
    );
    state
}

fn town(state: &mut TickState, owner: &str) -> SettlementId {
    state
        .settlements
        .create(
            &mut state.settlement_sequence,
            "oak".into(),
            owner.into(),
            [8, 201, 8],
            48,
        )
        .unwrap()
}

fn field<'a>(tag: &'a Tag, key: &str) -> Option<&'a Tag> {
    match tag {
        Tag::Compound(entries) => entries.iter().find(|(name, _)| name == key).map(|(_, v)| v),
        _ => None,
    }
}

fn list(tag: Option<&Tag>) -> &[Tag] {
    match tag {
        Some(Tag::List(list)) => &list.elements,
        _ => &[],
    }
}

fn text(tag: &Tag) -> String {
    match tag {
        Tag::String(value) => value.clone(),
        Tag::List(values) => values
            .elements
            .iter()
            .map(text)
            .collect::<Vec<_>>()
            .join("\n"),
        Tag::Compound(_) => {
            let mut value = field(tag, "text")
                .or_else(|| field(tag, "translate"))
                .map(text)
                .unwrap_or_default();
            for extra in list(field(tag, "extra")) {
                value.push_str(&text(extra));
            }
            value
        }
        _ => String::new(),
    }
}

/// The received text components and controls of a dialog or chest image.
pub(super) struct Shown {
    pub(super) title: String,
    pub(super) body: String,
    actions: Vec<(String, String)>,
    inputs: Vec<String>,
    pub(super) icons: Vec<(usize, mc_data::ItemStack)>,
}

fn shown(tag: &Tag) -> Shown {
    let mut actions = Vec::new();
    for button in list(field(tag, "actions")).iter().chain(
        ["action", "yes", "no", "exit_action"]
            .iter()
            .filter_map(|key| field(tag, key)),
    ) {
        let Some(id) = field(button, "action")
            .and_then(|action| field(action, "id"))
            .map(text)
        else {
            continue;
        };
        actions.push((text(field(button, "label").unwrap()), id));
    }
    Shown {
        title: text(field(tag, "title").unwrap()),
        body: list(field(tag, "body"))
            .iter()
            .map(|paragraph| text(field(paragraph, "contents").unwrap()))
            .collect::<Vec<_>>()
            .join("\n"),
        actions,
        inputs: list(field(tag, "inputs"))
            .iter()
            .map(|input| text(field(input, "key").unwrap()))
            .collect(),
        icons: Vec::new(),
    }
}

impl Shown {
    pub(super) fn has(&self, action: &str) -> bool {
        self.actions
            .iter()
            .any(|(_, id)| id == &format!("krasnokamen:settlement/{action}"))
    }
    fn label_of(&self, action: &str) -> &str {
        &self
            .actions
            .iter()
            .find(|(_, id)| id == &format!("krasnokamen:settlement/{action}"))
            .unwrap()
            .0
    }
}

fn run(state: &mut TickState, inputs: &[PlayerInput]) -> Vec<PlayerChange> {
    let (_, outbox, _) = run_tick(state, inputs);
    outbox
        .into_iter()
        .filter(|(connection, _)| *connection == CONN)
        .flat_map(|(_, changes)| changes)
        .collect()
}

pub(super) fn icon_text(stack: &mc_data::ItemStack) -> String {
    let mut lines = Vec::new();
    for component in &stack.extended().preserved_components {
        if matches!(
            component.name.as_str(),
            "minecraft:custom_name" | "minecraft:lore"
        ) {
            let mut bytes = component.value.as_slice();
            let tag = mc_nbt::read_network_value(&mut bytes)
                .expect("icon component must be valid network NBT");
            assert!(bytes.is_empty());
            lines.push(text(&tag));
        }
    }
    lines.join("\n")
}

pub(super) fn last_dialog(changes: &[PlayerChange]) -> Shown {
    for change in changes.iter().rev() {
        match change {
            PlayerChange::ShowDialog { dialog } => return shown(dialog),
            PlayerChange::MenuContents { slots, .. } => {
                let title = changes.iter().rev().find_map(|change| match change {
                    PlayerChange::MenuOpened { title, .. } => Some(
                        serde_json::from_str::<serde_json::Value>(title)
                            .ok()
                            .and_then(|value| value.get("text")?.as_str().map(str::to_owned))
                            .unwrap_or_else(|| title.clone()),
                    ),
                    _ => None,
                });
                let icons = slots
                    .iter()
                    .take(54)
                    .enumerate()
                    .filter_map(|(slot, stack)| stack.clone().map(|stack| (slot, stack)))
                    .collect::<Vec<_>>();
                let lines = icons
                    .iter()
                    .map(|(_, stack)| icon_text(stack))
                    .collect::<Vec<_>>();
                return Shown {
                    title: title.unwrap_or_default(),
                    body: lines.join("\n"),
                    actions: Vec::new(),
                    inputs: Vec::new(),
                    icons,
                };
            }
            _ => {}
        }
    }
    panic!("a dialog or native chest image must be sent");
}

fn confirmation_payload(changes: &[PlayerChange], id: &str) -> Tag {
    let dialog = changes
        .iter()
        .find_map(|change| match change {
            PlayerChange::ShowDialog { dialog } => Some(dialog),
            _ => None,
        })
        .expect("actual native review");
    let action = list(field(dialog, "actions"))
        .iter()
        .chain(
            ["action", "yes", "no", "exit_action"]
                .iter()
                .filter_map(|key| field(dialog, key)),
        )
        .find_map(|button| {
            let action = field(button, "action")?;
            field(action, "id")
                .is_some_and(|value| text(value) == id)
                .then_some(action)
        })
        .expect("actual confirmation control");
    field(action, "additions").unwrap().clone()
}

fn chat(changes: &[PlayerChange]) -> Vec<String> {
    changes
        .iter()
        .filter_map(|change| match change {
            PlayerChange::Chat { message } => Some(message.clone()),
            _ => None,
        })
        .collect()
}

fn command(state: &mut TickState, line: &str) -> Vec<PlayerChange> {
    run(
        state,
        &[PlayerInput::Command {
            connection: CONN,
            command: line.into(),
            permission_level: 0,
        }],
    )
}

fn click(
    state: &mut TickState,
    id: SettlementId,
    action: &str,
    extra: &[(&str, Tag)],
) -> Vec<PlayerChange> {
    let mut entries = vec![("s".to_owned(), Tag::String(id.0.to_string()))];
    entries.extend(extra.iter().map(|(k, v)| ((*k).to_owned(), v.clone())));
    if matches!(action, "project_cancel_review" | "project_cancel_pending")
        && let Some(record) = state.settlements.get(id)
    {
        let index = extra
            .iter()
            .find(|(key, _)| *key == "pending_index")
            .and_then(|(_, value)| text(value).parse::<usize>().ok())
            .unwrap_or(1);
        let pending = index
            .checked_sub(1)
            .and_then(|index| record.orders.get(index));
        if !extra.iter().any(|(key, _)| *key == "pending_index") {
            entries.push(("pending_index".to_owned(), Tag::String(index.to_string())));
        }
        for (key, value) in [
            (
                "pending_seq",
                pending.map_or(0, |order| order.seq).to_string(),
            ),
            (
                "pending_blueprint",
                pending
                    .map_or("", |order| order.blueprint.as_str())
                    .to_owned(),
            ),
            (
                "pending_level",
                pending.map_or(0, |order| order.level).to_string(),
            ),
            (
                "pending_building",
                pending
                    .and_then(|order| order.building)
                    .map_or(0, |id| id.0)
                    .to_string(),
            ),
        ] {
            if !extra.iter().any(|(given, _)| *given == key) {
                entries.push((key.to_owned(), Tag::String(value)));
            }
        }
    }
    if matches!(action, "upgrade" | "project_upgrade")
        && !extra.iter().any(|(key, _)| *key == "level")
    {
        let building = extra
            .iter()
            .find(|(key, _)| *key == "b")
            .and_then(|(_, value)| text(value).parse::<u64>().ok())
            .map(BuildingId);
        let level = building.and_then(|building| {
            if action == "project_upgrade" {
                super::super::construction::owner_upgrade_level(state, id, building)
            } else {
                state
                    .settlements
                    .get(id)
                    .and_then(|record| record.buildings.get(&building))
                    .map(|building| building.level)
            }
        });
        if let Some(level) = level {
            entries.push(("level".to_owned(), Tag::String(level.to_string())));
        }
    }
    run(
        state,
        &[PlayerInput::DialogClick {
            connection: CONN,
            id: format!("krasnokamen:settlement/{action}"),
            payload: Some(Tag::Compound(entries)),
        }],
    )
}

pub(super) fn press(state: &mut TickState, slot: i16) -> Vec<PlayerChange> {
    let entity = state.connections.entity_of(CONN).unwrap();
    let menu = state.players[&entity]
        .open
        .clone()
        .expect("native menu open");
    run(
        state,
        &[PlayerInput::ContainerClick {
            connection: CONN,
            window: menu.window,
            state_id: menu.state_id,
            slot,
            button: 0,
            mode: mc_inventory::ClickMode::Pickup,
        }],
    )
}

fn string(value: &str) -> Tag {
    Tag::String(value.into())
}

fn station(state: &mut TickState, at: [i32; 3], name: &str) {
    let id = block(state, name, &[]);
    state.world.set_block(at[0], at[1], at[2], id);
    state.world.fold_overlay();
}

fn certify_form(kind: &str) -> Vec<(&'static str, Tag)> {
    vec![("kind", string(kind))]
}

fn stand_inside(state: &mut TickState, at: [f64; 3]) {
    let entity = state.connections.entity_of(CONN).unwrap();
    let slot = state.entities.slot_of(entity).unwrap();
    state.entities.set_pos(slot, at);
}

fn workshop_room(state: &mut TickState) {
    super::building_discovery::tests::room(state, [3, 3], [7, 7], true);
    stand_inside(state, [5.5, 201.0, 4.5]);
}

fn use_bell(state: &mut TickState, at: [i32; 3]) -> Vec<PlayerChange> {
    run(
        state,
        &[PlayerInput::UseItemOn {
            connection: CONN,
            hand: mc_domain::Hand::Main,
            position: crate::boundary::BlockPos {
                x: at[0],
                y: at[1],
                z: at[2],
            },
            face: 2,
            cursor: [0.5; 3],
            sequence: 1,
        }],
    )
}

fn assert_bell_rings(changes: &[PlayerChange], at: [i32; 3]) {
    assert!(
        changes.iter().any(|change| matches!(
            change,
            PlayerChange::BlockEvent { position, action: 1, parameter: 2, .. }
                if [position.x, position.y, position.z] == at
        )),
        "bell animation must still be queued"
    );
    assert!(
        changes.iter().any(|change| matches!(
            change,
            PlayerChange::BellRung { position }
                if [position.x, position.y, position.z] == at
        )),
        "bell sound must still be queued"
    );
}

#[test]
fn anchor_bell_opens_its_settlement_for_a_non_owner_and_rings() {
    let mut state = joined(0);
    let id = town(&mut state, "someone-else");
    // Another settlement is closer to the player: select by the clicked anchor,
    // not the command's nearest-settlement lookup.
    state
        .settlements
        .create(
            &mut state.settlement_sequence,
            "closer".into(),
            PLAYER.into(),
            [8, 202, 8],
            48,
        )
        .unwrap();
    station(&mut state, [8, 201, 8], "minecraft:bell");
    let changes = use_bell(&mut state, [8, 201, 8]);
    let dialog = last_dialog(&changes);
    assert_eq!(dialog.title, "Settlement oak");
    assert!(dialog.body.contains("View only"));
    assert_bell_rings(&changes, [8, 201, 8]);
    let denied = last_dialog(&click(
        &mut state,
        id,
        "rename",
        &[("name", string("stolen"))],
    ));
    assert!(
        denied
            .body
            .contains("Only the owner, a manager or an operator")
    );
    assert_eq!(state.settlements.get(id).unwrap().name, "oak");
}

#[test]
fn unrelated_bell_inside_settlement_only_rings() {
    let mut state = joined(0);
    town(&mut state, PLAYER);
    station(&mut state, [9, 201, 8], "minecraft:bell");
    let changes = use_bell(&mut state, [9, 201, 8]);
    assert_bell_rings(&changes, [9, 201, 8]);
    assert!(
        !changes
            .iter()
            .any(|change| matches!(change, PlayerChange::ShowDialog { .. }))
    );
}

#[test]
fn settlement_anchor_without_a_bell_does_not_open_menu() {
    let mut state = joined(0);
    town(&mut state, PLAYER);
    station(&mut state, [8, 201, 8], "minecraft:stone");
    let changes = use_bell(&mut state, [8, 201, 8]);
    assert!(
        !changes
            .iter()
            .any(|change| matches!(change, PlayerChange::ShowDialog { .. }))
    );
}

#[test]
fn settlement_command_opens_a_compact_hub_and_native_building_page() {
    let mut state = joined(0);
    let id = town(&mut state, PLAYER);
    let changes = command(&mut state, "settlement");
    let dialog = last_dialog(&changes);
    assert_eq!(dialog.title, "Settlement oak");
    assert!(dialog.body.contains(PLAYER));
    assert!(dialog.actions.len() <= 5);
    for action in ["next", "dashboard", "army", "help"] {
        assert!(dialog.has(action), "{action}");
    }
    // Pages go straight to a screen.
    let page = last_dialog(&command(&mut state, "settlement menu buildings"));
    assert!(page.title.starts_with("Buildings"));
    assert!(page.body.contains("Certify"));
    assert!(page.icons.iter().any(|(slot, _)| *slot == 52));
    assert_eq!(id, SettlementId(1));
}

#[test]
fn native_storage_counts_a_double_chest_once() {
    let mut state = joined(0);
    let id = town(&mut state, PLAYER);
    let (left, right) = ([1, 201, 1], [2, 201, 1]);
    let stack = |state: &TickState, name: &str, count: i32| {
        let item = state
            .registry
            .items
            .id_of(&Identifier::parse(name).unwrap())
            .unwrap();
        mc_data::ItemStack::new(item, count)
    };
    let halves = [
        (left, "left", stack(&state, "minecraft:wheat", 3)),
        (right, "right", stack(&state, "minecraft:hay_block", 1)),
    ];
    for (at, kind, stored) in halves {
        let chest = block(
            &state,
            "minecraft:chest",
            &[("facing", "north"), ("type", kind)],
        );
        state.world.set_block(at[0], at[1], at[2], chest);
        let mut slots = vec![mc_data::ItemStack::EMPTY; 27];
        slots[0] = stored;
        state.block_entities.insert(
            (at[0], at[1], at[2]),
            crate::tick::BlockEntityState {
                slots,
                furnace: None,
            },
        );
    }
    state.world.fold_overlay();
    // Both halves are storage points: the founding chest and a storage hut's.
    let record = state.settlements.get_mut(id).unwrap();
    record.bootstrap_storage = Some(left);
    record.building_sequence += 1;
    let hut = BuildingId((id.0 << 32) | record.building_sequence);
    record.buildings.insert(
        hut,
        crate::settlements::buildings::Building {
            id: hut,
            settlement: id,
            kind: BuildingKind::Storage,
            level: 1,
            bounds: mc_script::ScriptWorldBounds::new(right, right).unwrap(),
            work_points: vec![right],
            revision: 1,
            natural_zone: false,
        },
    );
    let page = last_dialog(&click(&mut state, id, "storage", &[]));
    assert!(
        page.body.contains("1 containers, 2 kinds, 4 items"),
        "{}",
        page.body
    );
    for (name, expected) in [("minecraft:wheat", 3), ("minecraft:hay_block", 1)] {
        let item = state
            .registry
            .items
            .id_of(&Identifier::parse(name).unwrap())
            .unwrap();
        let stock: Vec<_> = page
            .icons
            .iter()
            .filter(|(slot, stack)| *slot < 45 && stack.item_id == item)
            .collect();
        assert_eq!(stock.len(), 1);
        assert_eq!(stock[0].1.count, expected);
    }
}

#[test]
fn command_without_any_settlement_explains_how_to_found_one() {
    let mut state = joined(0);
    let changes = command(&mut state, "settlement");
    assert!(chat(&changes)[0].contains("/settlement create"));
    assert!(
        !changes
            .iter()
            .any(|change| matches!(change, PlayerChange::ShowDialog { .. }))
    );
}

#[test]
fn non_owner_sees_the_screens_read_only_and_every_mutating_click_is_refused() {
    let mut state = joined(0);
    let id = town(&mut state, "someone-else");
    let main = last_dialog(&command(&mut state, "settlement"));
    assert!(main.body.contains("View only"));
    let buildings = last_dialog(&click(&mut state, id, "buildings", &[]));
    assert!(!buildings.icons.iter().any(|(slot, _)| *slot == 52));
    let settings = last_dialog(&click(&mut state, id, "settings", &[]));
    assert!(!settings.has("rename") && settings.inputs.is_empty());

    station(&mut state, [4, 201, 4], "minecraft:composter");
    for (action, extra) in [
        ("certify_check", certify_form("farmer")),
        ("certify_do", certify_form("farmer")),
        ("certify", vec![]),
        ("order_start", vec![]),
        ("project_order", vec![("blueprint", string("house"))]),
        ("project_upgrade", vec![("b", string("1"))]),
        ("project_cancel_pending", vec![]),
        ("rename", vec![("name", string("hijacked"))]),
        ("upgrade", vec![("b", string("1"))]),
    ] {
        let refused = last_dialog(&click(&mut state, id, action, &extra));
        assert!(
            refused
                .body
                .contains("Only the owner, a manager or an operator"),
            "{action}"
        );
    }
    let record = state.settlements.get(id).unwrap();
    assert!(record.buildings.is_empty());
    assert!(record.projects.is_empty());
    assert_eq!(record.name, "oak");
}

#[test]
fn operator_manages_a_settlement_it_does_not_own() {
    let mut state = joined(2);
    let id = town(&mut state, "someone-else");
    let buildings = last_dialog(&click(&mut state, id, "buildings", &[]));
    assert!(buildings.icons.iter().any(|(slot, _)| *slot == 52));
    let renamed = last_dialog(&click(&mut state, id, "rename", &[("name", string("elm"))]));
    assert!(renamed.body.contains("Renamed to elm."));
    assert_eq!(state.settlements.get(id).unwrap().name, "elm");
}

#[test]
fn stale_or_foreign_ids_never_panic_or_leak() {
    let mut state = joined(0);
    town(&mut state, PLAYER);
    let changes = click(&mut state, SettlementId(99), "buildings", &[]);
    assert_eq!(chat(&changes), ["That settlement no longer exists."]);
    // Missing/garbled settlement entry and unknown actions are ignored.
    let changes = run(
        &mut state,
        &[
            PlayerInput::DialogClick {
                connection: CONN,
                id: "krasnokamen:settlement/buildings".into(),
                payload: Some(Tag::Compound(vec![("s".into(), string("nope"))])),
            },
            PlayerInput::DialogClick {
                connection: CONN,
                id: "krasnokamen:settlement/ghost".into(),
                payload: None,
            },
        ],
    );
    assert!(chat(&changes).is_empty());
    let changes = click(&mut state, SettlementId(1), "ghost", &[]);
    assert!(changes.is_empty());
}

#[test]
fn certify_reports_missing_requirements_then_certifies_and_lists_with_upgrade_needs() {
    let mut state = joined(0);
    let id = town(&mut state, PLAYER);
    workshop_room(&mut state);
    let failed = last_dialog(&click(
        &mut state,
        id,
        "certify_check",
        &certify_form("farmer"),
    ));
    assert_eq!(failed.title, "Certify building");
    assert!(failed.body.contains(&format!(
        "{} 0/1",
        ui_text::requirement(Lang::En, "workstations").0,
    )));
    assert_eq!(failed.inputs, ["kind"]);
    assert!(state.settlements.get(id).unwrap().buildings.is_empty());

    station(&mut state, [4, 201, 4], "minecraft:composter");
    let done = last_dialog(&click(
        &mut state,
        id,
        "certify_do",
        &certify_form("farmer"),
    ));
    assert!(done.title.starts_with("Buildings"));
    assert!(
        done.body
            .contains("Certified Farmer workshop #1 (level 1).")
    );
    last_dialog(&click(&mut state, id, "buildings", &[]));
    let card = last_dialog(&press(&mut state, 0));
    assert!(card.body.contains("Workers: 0/1"), "{}", card.body);
    assert!(card.body.contains("Level 2 needs:"), "{}", card.body);
    assert!(card.body.contains("workstations 1/2"), "{}", card.body);
    let changes = press(&mut state, 6);
    let cached = confirmation_payload(&changes, "krasnokamen:settlement/upgrade");
    let review = last_dialog(&changes);
    assert!(review.has("upgrade"));
    assert_eq!(state.settlements.get(id).unwrap().buildings.len(), 1);

    // Upgrade refused while the second station is missing, then granted.
    state.settlements.get_mut(id).unwrap().revision += 1;
    let _refused = last_dialog(&run(
        &mut state,
        &[PlayerInput::DialogClick {
            connection: CONN,
            id: "krasnokamen:settlement/upgrade".into(),
            payload: Some(cached.clone()),
        }],
    ));
    assert_eq!(
        state
            .settlements
            .get(id)
            .unwrap()
            .buildings
            .values()
            .next()
            .unwrap()
            .level,
        1
    );
    station(&mut state, [6, 201, 4], "minecraft:composter");
    state.settlements.get_mut(id).unwrap().revision += 1;
    let upgraded = last_dialog(&run(
        &mut state,
        &[PlayerInput::DialogClick {
            connection: CONN,
            id: "krasnokamen:settlement/upgrade".into(),
            payload: Some(cached.clone()),
        }],
    ));
    assert!(upgraded.body.contains("Building #1 upgraded to level 2."));
    let stale = last_dialog(&run(
        &mut state,
        &[PlayerInput::DialogClick {
            connection: CONN,
            id: "krasnokamen:settlement/upgrade".into(),
            payload: Some(cached),
        }],
    ));
    assert!(stale.body.contains("changed"), "{}", stale.body);
    let card = last_dialog(&click(
        &mut state,
        id,
        "buildings",
        &[("b", string(&(id.0 << 32 | 1).to_string()))],
    ));
    assert!(card.title.contains("L2"), "{}", card.title);
    assert!(card.body.contains("Farmer workshop"), "{}", card.body);
    // A building of another settlement id is rejected, not trusted.
    let forged = last_dialog(&click(
        &mut state,
        id,
        "upgrade",
        &[("b", string(&(5u64 << 32 | 1).to_string()))],
    ));
    assert!(forged.body.contains("no longer exists"));
}

#[test]
fn certification_uses_only_type_and_player_position_not_forged_corners() {
    let mut state = joined(0);
    let id = town(&mut state, PLAYER);
    workshop_room(&mut state);
    let reopened = last_dialog(&click(&mut state, id, "certify", &[]));
    assert_eq!(reopened.inputs, ["kind"]);
    assert!(reopened.has("certify_check"));
    assert!(!reopened.has("certify_do"));
    let checked = last_dialog(&click(
        &mut state,
        id,
        "certify_check",
        &[
            ("kind", string("farmer")),
            ("from", string("a b c")),
            ("to", string("1 2 3")),
            ("extra", Tag::Float(999.0)),
        ],
    ));
    let (label, _) = ui_text::requirement(Lang::En, "workstations");
    assert!(checked.body.contains(&format!("{label} 0/1")));
    let unknown = last_dialog(&click(
        &mut state,
        id,
        "certify_check",
        &certify_form("castle"),
    ));
    assert!(
        unknown
            .body
            .contains(ui_text::text(Lang::En, Key::ChooseKind))
    );
}

/// A finished workshop house on the fixture floor: solid floor at y=200, a wall
/// ring at 201..=203, a roof at 204 and one workstation inside. Its own inclusive
/// bounds are `1 200 1` .. `5 204 5`.
fn finished_workshop_house(state: &mut TickState) {
    let stone = state.registry.states.stone;
    for x in 1..=5 {
        for z in 1..=5 {
            for y in 201..=203 {
                if x == 1 || x == 5 || z == 1 || z == 5 {
                    state.world.set_block(x, y, z, stone);
                }
            }
            state.world.set_block(x, 204, z, stone);
        }
    }
    state.world.fold_overlay();
    station(state, [3, 201, 3], "minecraft:composter");
}

#[test]
fn finished_workshop_house_certifies_with_its_inclusive_bounds() {
    let mut state = joined(0);
    let id = town(&mut state, PLAYER);
    finished_workshop_house(&mut state);
    stand_inside(&mut state, [2.5, 201.0, 2.5]);
    click(&mut state, id, "certify_do", &certify_form("farmer"));
    assert_eq!(
        state.settlements.get(id).unwrap().buildings.len(),
        1,
        "the fixture must certify with its own inclusive bounds"
    );
}

#[test]
fn standing_inside_a_finished_house_certifies_its_floor_wall_and_roof_bounds() {
    let mut state = joined(0);
    let id = town(&mut state, PLAYER);
    finished_workshop_house(&mut state);
    stand_inside(&mut state, [2.5, 201.0, 2.5]);
    let checked = last_dialog(&click(
        &mut state,
        id,
        "certify_check",
        &certify_form("farmer"),
    ));
    assert!(checked.has("certify_do"), "{}", checked.body);
    let done = last_dialog(&click(
        &mut state,
        id,
        "certify_do",
        &certify_form("farmer"),
    ));
    let record = state.settlements.get(id).unwrap();
    assert_eq!(record.buildings.len(), 1, "{}", done.body);
    assert_eq!(
        record.buildings.values().next().unwrap().bounds,
        ScriptWorldBounds::new([1, 200, 1], [5, 204, 5]).unwrap()
    );
}

fn bound_resident(state: &mut TickState, id: SettlementId) -> uuid::Uuid {
    // Inside the workshop, not embedded in its south wall at z=7.
    let slot = villager(state, [5.5, 201.0, 6.5]);
    let entity = state.entities.body(slot).id;
    crate::settlements::bind(state, id, entity).unwrap();
    state.entities.row(slot).uuid
}

#[test]
fn census_idle_filter_excludes_nitwits_and_recovery_keeps_the_workers_profession() {
    let mut state = joined(0);
    let id = town(&mut state, PLAYER);
    let farmer = bound_resident(&mut state, id);
    let idle = bound_resident(&mut state, id);
    let nitwit = bound_resident(&mut state, id);
    for (uuid, profession) in [
        (farmer, Profession::Farmer),
        (idle, Profession::None),
        (nitwit, Profession::Nitwit),
    ] {
        let slot = state.entities.slot_of_uuid(uuid).unwrap();
        state
            .entities
            .row_mut(slot)
            .villager
            .as_mut()
            .unwrap()
            .data
            .profession = profession;
    }
    click(&mut state, id, "residents", &[]);
    press(&mut state, 6); // working, then eligible idle
    let idle_page = last_dialog(&press(&mut state, 6));
    assert_eq!(
        idle_page
            .icons
            .iter()
            .filter(|(slot, _)| (9..45).contains(slot))
            .count(),
        2
    );
    assert!(!idle_page.body.contains("Nitwit"));
    // Certifying a matching workshop and claiming its work point recovers the
    // worker; the profession is kept throughout.
    workshop_room(&mut state);
    station(&mut state, [4, 201, 4], "minecraft:composter");
    click(&mut state, id, "certify_do", &certify_form("farmer"));
    let dimension = state.dimension.name().to_owned();
    let slot = state.entities.slot_of_uuid(farmer).unwrap();
    let villager = state.entities.row_mut(slot).villager.as_mut().unwrap();
    villager.job_site = Some(crate::boundary::BlockPos { x: 4, y: 201, z: 4 });
    villager.job_site_dimension = dimension;
    click(&mut state, id, "residents", &[]);
    let working = last_dialog(&press(&mut state, 6));
    assert_eq!(
        working
            .icons
            .iter()
            .filter(|(slot, _)| (9..45).contains(slot))
            .count(),
        1
    );
    assert!(
        working
            .body
            .contains(super::super::presentation::villager_name(farmer))
    );
    let slot = state.entities.slot_of_uuid(farmer).unwrap();
    let villager = state.entities.row(slot).villager.as_ref().unwrap();
    assert_eq!(villager.data.profession, Profession::Farmer);
}

#[test]
fn residents_screen_lists_jobs_and_free_slots() {
    let mut state = joined(0);
    let id = town(&mut state, PLAYER);
    workshop_room(&mut state);
    station(&mut state, [4, 201, 4], "minecraft:composter");
    click(&mut state, id, "certify_do", &certify_form("farmer"));
    let uuid = bound_resident(&mut state, id);
    let screen = last_dialog(&click(&mut state, id, "residents", &[]));
    let name = super::super::presentation::villager_name(uuid);
    assert!(screen.body.contains(name));
    assert!(screen.body.contains("No workplace"));
    assert_eq!(
        screen
            .icons
            .iter()
            .filter(|(slot, _)| (9..45).contains(slot))
            .count(),
        1
    );
    let building = BuildingId(id.0 << 32 | 1);
    let workshop = last_dialog(&click(
        &mut state,
        id,
        "buildings",
        &[("b", string(&building.0.to_string()))],
    ));
    assert!(workshop.body.contains("Workers: 0/1"), "{}", workshop.body);
    assert!(workshop.body.contains("Free work place"));
}

#[test]
fn production_order_flow_creates_pauses_and_cancels_a_real_job() {
    let mut state = joined(0);
    let id = town(&mut state, PLAYER);
    workshop_room(&mut state);
    station(&mut state, [4, 201, 4], "minecraft:composter");
    station(&mut state, [5, 201, 5], "minecraft:crafting_table");
    click(&mut state, id, "certify_do", &certify_form("farmer"));
    let building = BuildingId(id.0 << 32 | 1);

    // No resident yet: the flow explains it instead of opening an empty form.
    click(&mut state, id, "order_start", &[]);
    let none = last_dialog(&press(&mut state, 0));
    assert!(none.body.contains("No free resident"));

    let worker = bound_resident(&mut state, id);
    let catalogue = last_dialog(&click(&mut state, id, "order_start", &[]));
    assert!(catalogue.icons.iter().any(|(slot, _)| *slot < 45));
    let form = last_dialog(&press(&mut state, 0));
    assert_eq!(form.title, "New production order");
    assert_eq!(form.inputs, ["count", "worker", "auto"]);
    assert!(form.has("order_create"));

    let recipe = state
        .registry
        .item_facts
        .work_recipes()
        .find(|recipe| recipe.station.as_str() == "minecraft:crafting_table")
        .unwrap()
        .id
        .as_str()
        .to_owned();
    assert!(form.body.contains(&recipe));
    assert!(form.body.contains("Per craft"));
    assert!(form.body.contains("5 201 5"));
    let create = |recipe: &str, at: &str| {
        vec![
            ("b", string(&building.0.to_string())),
            ("p", string(at)),
            ("r", string(recipe)),
            ("worker", string(&worker.to_string())),
            ("count", Tag::Float(3.0)),
        ]
    };
    // A station position that is not a crafting table is refused.
    let wrong = last_dialog(&click(
        &mut state,
        id,
        "order_create",
        &create(&recipe, "4 201 4"),
    ));
    assert!(wrong.body.contains("needs a different workstation"));
    assert!(
        state
            .settlements
            .get(id)
            .unwrap()
            .economy
            .production
            .jobs
            .is_empty()
    );

    let ok = last_dialog(&click(
        &mut state,
        id,
        "order_create",
        &create(&recipe, "5 201 5"),
    ));
    assert!(ok.body.contains("Order ui-1 started"), "{}", ok.body);
    let job = state.settlements.get(id).unwrap().economy.production.jobs["ui-1"].clone();
    assert_eq!(
        (job.worker, job.count, job.station),
        (worker, 3, [5, 201, 5])
    );
    assert_eq!(job.building.kind, "building");
    assert_eq!(job.building.id, building.0.to_string());
    assert!((0..3).all(|i| (job.stand_at[i] - job.station[i]).abs() <= 1));
    assert_ne!(job.stand_at, job.station);

    // The same worker cannot take a second order.
    let busy = last_dialog(&click(
        &mut state,
        id,
        "order_create",
        &create(&recipe, "5 201 5"),
    ));
    assert!(busy.body.contains("already has an active order"));
    click(&mut state, id, "order_start", &[]);
    let none = last_dialog(&press(&mut state, 0));
    assert!(none.body.contains("No free resident"));

    let catalogue = last_dialog(&click(&mut state, id, "orders", &[]));
    assert!(catalogue.body.contains("ui-1"));
    let listing = last_dialog(&press(&mut state, 0));
    assert!(listing.body.contains("ui-1:"));
    assert!(listing.has("order_pause") && listing.has("order_cancel"));
    assert_eq!(listing.label_of("order_pause"), "Pause ui-1");

    let paused = last_dialog(&click(
        &mut state,
        id,
        "order_pause",
        &[("j", string("ui-1"))],
    ));
    assert!(paused.body.contains("paused"));
    assert!(paused.has("order_resume"));
    let resumed = last_dialog(&click(
        &mut state,
        id,
        "order_resume",
        &[("j", string("ui-1"))],
    ));
    assert!(resumed.has("order_pause"));
    let cancelled = last_dialog(&click(
        &mut state,
        id,
        "order_cancel",
        &[("j", string("ui-1"))],
    ));
    assert!(cancelled.body.contains("cancelled"));
    assert!(state.settlements.get(id).unwrap().economy.production.jobs["ui-1"].cancelled);
    let gone = last_dialog(&click(
        &mut state,
        id,
        "order_cancel",
        &[("j", string("nope"))],
    ));
    assert!(gone.body.contains("no longer exists"));
}

#[test]
fn production_autocraft_order_plans_missing_ingredients_or_says_why_not() {
    let mut state = joined(0);
    let id = town(&mut state, PLAYER);
    workshop_room(&mut state);
    station(&mut state, [4, 201, 4], "minecraft:composter");
    station(&mut state, [5, 201, 5], "minecraft:crafting_table");
    click(&mut state, id, "certify_do", &certify_form("farmer"));
    let building = BuildingId(id.0 << 32 | 1);
    let worker = bound_resident(&mut state, id);
    let chest = [10, 201, 12];
    station(&mut state, chest, "minecraft:chest");
    let hay = state
        .registry
        .items
        .id_of(&Identifier::parse("minecraft:hay_block").unwrap())
        .unwrap();
    let mut slots = vec![mc_data::ItemStack::EMPTY; 27];
    slots[0] = mc_data::ItemStack::new(hay, 1);
    state.block_entities.insert(
        (chest[0], chest[1], chest[2]),
        crate::tick::BlockEntityState {
            slots,
            furnace: None,
        },
    );
    state.settlements.get_mut(id).unwrap().bootstrap_storage = Some(chest);
    let create = |recipe: &str| {
        vec![
            ("b", string(&building.0.to_string())),
            ("p", string("5 201 5")),
            ("r", string(recipe)),
            ("worker", string(&worker.to_string())),
            ("count", Tag::Float(3.0)),
            ("auto", Tag::Byte(1)),
        ]
    };
    let jobs = |state: &TickState| {
        state
            .settlements
            .get(id)
            .unwrap()
            .economy
            .production
            .jobs
            .len()
    };

    let missing = last_dialog(&click(
        &mut state,
        id,
        "order_create",
        &create("krasnokamen-settlements:sugar"),
    ));
    assert!(
        missing.body.contains(
            "Refused: missing 3 minecraft:sugar_cane: not in storage and no recipe makes it."
        ),
        "{}",
        missing.body
    );
    let cycle = last_dialog(&click(
        &mut state,
        id,
        "order_create",
        &create("krasnokamen-settlements:hay_block"),
    ));
    assert!(
        cycle
            .body
            .contains("its recipes form a cycle (hay_block -> open_hay -> hay_block)"),
        "{}",
        cycle.body
    );
    assert_eq!(jobs(&state), 0);

    let planned = last_dialog(&click(
        &mut state,
        id,
        "order_create",
        &create("krasnokamen-settlements:bread"),
    ));
    assert!(
        planned
            .body
            .contains("Order ui-1 planned: open_hay x1 -> bread x3."),
        "{}",
        planned.body
    );
    assert_eq!(jobs(&state), 2);
    let listing = last_dialog(&click(&mut state, id, "orders", &[]));
    assert!(
        listing.body.contains("waiting for ui-1-1"),
        "{}",
        listing.body
    );
}

#[test]
fn production_without_a_crafting_table_says_what_to_place() {
    let mut state = joined(0);
    let id = town(&mut state, PLAYER);
    workshop_room(&mut state);
    station(&mut state, [4, 201, 4], "minecraft:composter");
    click(&mut state, id, "certify_do", &certify_form("farmer"));
    let note = last_dialog(&click(&mut state, id, "order_start", &[]));
    assert!(
        note.body
            .contains("No crafting table inside a certified workshop")
    );
}

#[test]
fn rename_validates_and_updates_the_record() {
    let mut state = joined(0);
    let id = town(&mut state, PLAYER);
    let bad = last_dialog(&click(
        &mut state,
        id,
        "rename",
        &[("name", string("bad name!"))],
    ));
    assert!(bad.body.contains("invalid settlement name"));
    assert_eq!(state.settlements.get(id).unwrap().name, "oak");
    let good = last_dialog(&click(
        &mut state,
        id,
        "rename",
        &[("name", string("birch"))],
    ));
    assert!(good.body.contains("Renamed to birch."));
    assert_eq!(state.settlements.get(id).unwrap().name, "birch");
    assert_eq!(good.inputs, ["name"]);
}

#[test]
fn autonomous_main_page_keeps_claim_first_and_fits_a_small_window() {
    let mut state = joined(0);
    let at = player_pos(&state, CONN).unwrap();
    let id = state
        .settlements
        .adopt_village(
            &mut state.settlement_sequence,
            "minecraft:overworld:compact-village",
            at,
        )
        .unwrap();
    for index in 0..8 {
        let slot = villager(
            &mut state,
            [at[0] as f64 + index as f64, at[1] as f64, at[2] as f64],
        );
        let entity = state.entities.body(slot).id;
        crate::settlements::bind(&mut state, id, entity).unwrap();
    }
    let page = last_dialog(&command(&mut state, "settlement"));
    assert_eq!(
        page.actions.first().map(|(_, action)| action.as_str()),
        Some("krasnokamen:settlement/next"),
        "the primary action must not be placed below the other navigation buttons"
    );
    assert!(
        page.actions.len() <= 5,
        "unclaimed navigation must stay compact"
    );
    assert!(
        page.body.lines().count() <= 3,
        "move detailed statistics off the claim page"
    );
    assert!(
        page.body.len() <= 240,
        "the claim page must not need body scrolling"
    );
    assert!(page.has("dashboard") && page.has("army") && page.has("help"));
    let review = last_dialog(&click(&mut state, id, "next", &[]));
    assert!(review.has("claim") && review.has("back"));
}

#[test]
fn autonomous_dialog_claim_requires_live_presence_and_refreshes_management() {
    let mut state = joined(2);
    let at = player_pos(&state, CONN).unwrap();
    let id = state
        .settlements
        .adopt_village(
            &mut state.settlement_sequence,
            "minecraft:overworld:ui-village",
            at,
        )
        .unwrap();
    let resident = villager(&mut state, at.map(f64::from));
    let resident_uuid = state.entities.row(resident).uuid;
    let changes = command(&mut state, "settlement");
    assert!(last_dialog(&changes).has("next"));
    assert!(last_dialog(&click(&mut state, id, "next", &[])).has("claim"));
    let original = state.settlements.get(id).unwrap().name.clone();
    click(&mut state, id, "rename", &[("name", string("stolen"))]);
    assert_eq!(state.settlements.get(id).unwrap().name, original);
    let projects = last_dialog(&click(&mut state, id, "projects", &[]));
    assert!(!projects.has("project_order"));
    for (action, extra) in [
        ("project_order", vec![("blueprint", string("house"))]),
        ("project_upgrade", vec![("b", string("1"))]),
    ] {
        click(&mut state, id, action, &extra);
    }
    assert!(
        state.settlements.get(id).unwrap().projects.is_empty(),
        "even an operator must claim before ordering construction"
    );
    let entity = state.connections.entity_of(CONN).unwrap();
    let slot = state.entities.slot_of(entity).unwrap();
    state.entities.set_pos(slot, [1000.0, 201.0, 1000.0]);
    click(&mut state, id, "claim", &[]);
    assert_eq!(state.settlements.get(id).unwrap().owner, None);
    assert_eq!(
        state
            .entities
            .row(resident)
            .villager
            .as_ref()
            .unwrap()
            .settlement,
        None,
        "a rejected remote claim must not acquire residents"
    );
    state.entities.set_pos(slot, at.map(f64::from));
    let changes = click(&mut state, id, "claim", &[]);
    assert_eq!(
        state.settlements.get(id).unwrap().owner.as_deref(),
        Some(PLAYER)
    );
    assert!(!last_dialog(&changes).has("claim"));
    assert_eq!(
        state
            .entities
            .row(resident)
            .villager
            .as_ref()
            .unwrap()
            .settlement,
        Some(id)
    );
    assert_eq!(state.entities.row(resident).uuid, resident_uuid);
}

fn blueprint_build(state: &mut TickState, id: SettlementId, blueprint: &str) -> BuildingId {
    use crate::settlements::construction::tests::{complete, fund, start};
    for x in 0..16 {
        for z in 0..16 {
            for y in 201..224 {
                state.world.set_block(x, y, z, state.registry.states.air);
            }
        }
    }
    let slot = villager(state, [1.5, 201.0, 1.5]);
    let entity = state.entities.body(slot).id;
    crate::settlements::bind(state, id, entity).unwrap();
    let chest = block(state, "minecraft:chest", &[]);
    state.world.set_block(1, 201, 1, chest);
    state.block_entities.insert(
        (1, 201, 1),
        crate::tick::BlockEntityState {
            slots: vec![mc_data::ItemStack::EMPTY; 27],
            furnace: None,
        },
    );
    state.settlements.get_mut(id).unwrap().bootstrap_storage = Some([1, 201, 1]);
    {
        let villager = state.entities.row_mut(slot).villager.as_mut().unwrap();
        villager.data.profession = mc_villager::VillagerProfession::Builder;
        villager.activity = mc_villager::Activity::Work;
    }
    state.day_time = 3000;
    state.world.fold_overlay();
    start(state, id, blueprint, 1, None);
    fund(state, blueprint, 1);
    complete(state, id, slot);
    assert!(state.settlements.get(id).unwrap().projects.is_empty());
    *state
        .settlements
        .get(id)
        .unwrap()
        .buildings
        .keys()
        .next()
        .unwrap()
}
/// The flat street-plan area of the construction tests plus an empty
/// bootstrap chest and a bound resident, so an owner click runs the same
/// admission shape as the planner RED fixture. Funding stays explicit at the
/// call site: only the click may start the single project, and the click
/// itself must debit nothing.
fn prep_projects_site(state: &mut TickState, id: SettlementId) {
    crate::settlements::construction::tests::open_plan(state);
    if !state.block_entities.contains_key(&(1, 201, 1)) {
        state.block_entities.insert(
            (1, 201, 1),
            crate::tick::BlockEntityState {
                slots: vec![mc_data::ItemStack::EMPTY; 27],
                furnace: None,
            },
        );
        let chest = block(state, "minecraft:chest", &[]);
        state.world.set_block(1, 201, 1, chest);
        state.settlements.get_mut(id).unwrap().bootstrap_storage = Some([1, 201, 1]);
    }
    if crate::settlements::member_count(state, id) == 0 {
        let slot = villager(state, [1.5, 201.0, 1.5]);
        let entity = state.entities.body(slot).id;
        crate::settlements::bind(state, id, entity).unwrap();
    }
    state.day_time = 3000;
    state.world.fold_overlay();
}

#[test]
fn projects_screen_offers_every_blueprint_order_to_the_owner() {
    let mut state = joined(0);
    let id = town(&mut state, PLAYER);
    let page = last_dialog(&click(&mut state, id, "projects", &[]));
    let expected = crate::settlements::blueprints::all(&state.registry);
    assert!(!expected.is_empty());
    assert_eq!(
        page.icons.iter().filter(|(slot, _)| *slot < 45).count(),
        expected.len()
    );
    for blueprint in expected {
        assert!(page.body.contains(blueprint_label(
            &ctx(&state, CONN, id).unwrap(),
            &blueprint.id
        )));
    }
    assert!(!page.body.contains("View only"));

    // An unfunded owner order is kept without editing blocks or debiting stock.
    prep_projects_site(&mut state, id);
    let before_block = state.world.block_at(8, 201, 8);
    let stock = state.block_entities[&(1, 201, 1)].slots.clone();
    let poor = last_dialog(&click(
        &mut state,
        id,
        "project_order",
        &[("blueprint", string("watch_tower"))],
    ));
    assert!(poor.has("project_status_details"));
    let details = last_dialog(&click(&mut state, id, "project_status_details", &[]));
    assert!(details.has("project_cancel_review"));
    assert_eq!(
        state
            .settlements
            .get(id)
            .unwrap()
            .orders
            .first()
            .unwrap()
            .blueprint,
        "watch_tower"
    );
    assert!(state.settlements.get(id).unwrap().projects.is_empty());
    let status = last_dialog(&click(&mut state, id, "project_status", &[]));
    assert!(status.body.contains("Watchtower"), "{}", status.body);
    let cancelled = last_dialog(&click(&mut state, id, "project_cancel_pending", &[]));
    assert!(cancelled.body.contains("Pending order cancelled."));
    assert!(state.settlements.get(id).unwrap().orders.is_empty());
    assert_eq!(state.block_entities[&(1, 201, 1)].slots, stock);
    assert_eq!(state.world.block_at(8, 201, 8), before_block);
    assert_eq!(poor.title, page.title);

    // Funded stock queues the order while its bounded site sweep runs; planning
    // passes start the single project, with no debit or edit.
    crate::settlements::construction::tests::fund(&mut state, "watch_tower", 1);
    let before = state.block_entities[&(1, 201, 1)].slots.clone();
    let ordered = last_dialog(&click(
        &mut state,
        id,
        "project_order",
        &[("blueprint", string("watch_tower"))],
    ));
    crate::settlements::construction::tests::finish_sweep(&mut state, id);
    let project = state
        .settlements
        .get(id)
        .unwrap()
        .projects
        .first()
        .cloned()
        .expect("funded order starts");
    assert_eq!(project.blueprint, "watch_tower");
    assert_eq!(project.level, 1);
    assert!(!project.structure.is_empty());
    assert_eq!(state.block_entities[&(1, 201, 1)].slots, before);
    assert_eq!(state.world.block_at(8, 201, 8), before_block);
    assert_eq!(ordered.title, page.title);

    // A second order queues for materials the joint proof leaves over (D8).
    let busy = last_dialog(&click(
        &mut state,
        id,
        "project_order",
        &[("blueprint", string("house"))],
    ));
    assert!(busy.body.contains("House"), "{}", busy.body);
    assert!(busy.has("project_status_details"));
    let missing = super::super::construction::pending_missing(&state, id, 0);
    assert!(!missing.is_empty());
    for (_, count) in missing.iter().take(3) {
        assert!(busy.body.contains(&format!("×{count}")), "{}", busy.body);
    }
    let status = last_dialog(&click(&mut state, id, "project_status", &[]));
    assert!(
        status.body.contains("Pending #1: House L1"),
        "{}",
        status.body
    );
    assert!(status.body.contains("not enough:"), "{}", status.body);
    assert_eq!(
        state
            .settlements
            .get(id)
            .unwrap()
            .orders
            .first()
            .unwrap()
            .blueprint,
        "house"
    );
    assert_eq!(
        state.settlements.get(id).unwrap().projects[0].blueprint,
        "watch_tower"
    );
    assert_eq!(state.block_entities[&(1, 201, 1)].slots, before);
    assert_eq!(busy.title, page.title);
}

#[test]
fn cultural_project_status_names_active_and_pending_blueprints_in_both_locales() {
    // Each locale shows localized cultural names in the full queue view.
    for (locale, level) in [("en_us", "L1"), ("ru_ru", "ур. 1")] {
        let lang = Lang::of(Some(locale));
        for pending in ["spanish_house", "spanish_church", "spanish_fortress"] {
            let mut state = joined(0);
            let id = town(&mut state, PLAYER);
            let ctx = Ctx {
                id,
                manage: true,
                lang,
            };
            set_locale(&mut state, locale);
            prep_projects_site(&mut state, id);
            crate::settlements::construction::tests::fund(&mut state, "spanish_plaza", 1);
            click(
                &mut state,
                id,
                "project_order",
                &[("blueprint", string("spanish_plaza"))],
            );
            crate::settlements::construction::tests::finish_sweep(&mut state, id);
            let project = &state.settlements.get(id).unwrap().projects[0];
            assert_eq!(project.blueprint, "spanish_plaza");
            let snapshot =
                crate::plugin_structures::settlement_builds::status(&state, id, &project.structure)
                    .unwrap();
            let work: u64 = snapshot.stages.iter().map(|stage| stage.work_units).sum();
            click(
                &mut state,
                id,
                "project_order",
                &[("blueprint", string(pending))],
            );
            assert_eq!(
                state
                    .settlements
                    .get(id)
                    .unwrap()
                    .orders
                    .first()
                    .unwrap()
                    .blueprint,
                pending
            );
            let status = last_dialog(&click(&mut state, id, "project_status_details", &[]));
            assert!(
                status
                    .body
                    .contains(&format!("{} L1", blueprint_label(&ctx, "spanish_plaza"))),
                "{}",
                status.body
            );
            assert!(
                status
                    .body
                    .contains(&format!("{} {level}", blueprint_label(&ctx, pending))),
                "{}",
                status.body
            );
            assert!(
                status.body.contains(&format!("0/{work}")),
                "{}",
                status.body
            );
        }
    }
}

#[test]
fn building_card_offers_construction_upgrade_only_for_blueprint_built_buildings() {
    let mut state = joined(0);
    let id = town(&mut state, PLAYER);
    let building = blueprint_build(&mut state, id, "house");
    assert!(crate::settlements::construction::upgrade_available(
        &state, id, building
    ));
    let page = last_dialog(&click(
        &mut state,
        id,
        "buildings",
        &[("b", string(&building.0.to_string()))],
    ));
    assert!(page.body.contains("Order construction L2"), "{}", page.body);
    assert!(
        page.body.contains("Recheck certificate L2"),
        "{}",
        page.body
    );
    let changes = press(&mut state, 52);
    let cached = confirmation_payload(&changes, "krasnokamen:settlement/project_upgrade");
    let review = last_dialog(&changes);
    assert!(review.has("project_upgrade") && review.has("project_estimate"));

    // An unfunded upgrade is queued without debiting stock.
    for slot in state
        .block_entities
        .get_mut(&(1, 201, 1))
        .unwrap()
        .slots
        .iter_mut()
    {
        *slot = mc_data::ItemStack::EMPTY;
    }
    let stock = state.block_entities[&(1, 201, 1)].slots.clone();
    state
        .settlements
        .get_mut(id)
        .unwrap()
        .buildings
        .get_mut(&building)
        .unwrap()
        .level = 2;
    let stale = last_dialog(&run(
        &mut state,
        &[PlayerInput::DialogClick {
            connection: CONN,
            id: "krasnokamen:settlement/project_upgrade".into(),
            payload: Some(cached.clone()),
        }],
    ));
    assert!(stale.body.contains("changed"), "{}", stale.body);
    assert!(state.settlements.get(id).unwrap().orders.is_empty());
    assert_eq!(state.block_entities[&(1, 201, 1)].slots, stock);
    let record = state.settlements.get_mut(id).unwrap();
    record.buildings.get_mut(&building).unwrap().level = 1;
    record.revision += 1;
    let poor = last_dialog(&run(
        &mut state,
        &[PlayerInput::DialogClick {
            connection: CONN,
            id: "krasnokamen:settlement/project_upgrade".into(),
            payload: Some(cached),
        }],
    ));
    assert!(poor.has("project_status_details"));
    assert_eq!(
        state
            .settlements
            .get(id)
            .unwrap()
            .orders
            .first()
            .unwrap()
            .building,
        Some(building)
    );
    assert!(state.settlements.get(id).unwrap().projects.is_empty());
    assert_eq!(state.block_entities[&(1, 201, 1)].slots, stock);
    click(&mut state, id, "project_cancel_pending", &[]);

    // Funded L2 stock queues the upgrade at once, with no debit; its order
    // turn admits it (owner D42).
    // The fixture captures block history (the production default), so the
    // building's own authored beams pass the upgrade fence as authored state
    // instead of tripping the disabled-history live-player veto.
    state.block_log = crate::block_log::BlockLog::new(crate::config::BlockLogSettings::default());
    crate::settlements::construction::tests::fund(&mut state, "house", 2);
    let before = state.block_entities[&(1, 201, 1)].slots.clone();
    let _ordered = last_dialog(&click(
        &mut state,
        id,
        "project_upgrade",
        &[("b", string(&building.0.to_string()))],
    ));
    crate::settlements::construction::tests::plan_until_project(&mut state, id);
    let project = state
        .settlements
        .get(id)
        .unwrap()
        .projects
        .first()
        .cloned()
        .expect("the order turn admits the funded upgrade");
    assert_eq!(project.building, Some(building));
    assert_eq!(project.level, 2);
    assert!(!project.structure.is_empty());
    assert_eq!(state.block_entities[&(1, 201, 1)].slots, before);

    // While the ordered L2 upgrade is active, the next order targets L3.
    let page = last_dialog(&click(
        &mut state,
        id,
        "buildings",
        &[("b", string(&building.0.to_string()))],
    ));
    assert!(page.body.contains("Order construction L3"), "{}", page.body);
    let _queued = last_dialog(&click(
        &mut state,
        id,
        "project_upgrade",
        &[("b", string(&building.0.to_string()))],
    ));

    // A player-certified building of the same kind is never offered an upgrade.
    let mut state = joined(0);
    let id = town(&mut state, PLAYER);
    workshop_room(&mut state);
    station(&mut state, [4, 201, 4], "minecraft:composter");
    click(&mut state, id, "certify_do", &certify_form("farmer"));
    let building = BuildingId(id.0 << 32 | 1);
    let page = last_dialog(&click(
        &mut state,
        id,
        "buildings",
        &[("b", string(&building.0.to_string()))],
    ));
    assert!(page.body.contains("No blueprint upgrade"), "{}", page.body);
}

#[test]
fn catalog_and_project_status_are_native_graphical_screens() {
    let mut state = joined(0);
    let id = town(&mut state, PLAYER);
    blueprint_build(&mut state, id, "house");
    let changes = click(&mut state, id, "projects", &[]);
    assert!(
        changes
            .iter()
            .any(|change| matches!(change, PlayerChange::MenuContents { .. }))
    );
    let page = last_dialog(&changes);
    assert_eq!(
        page.icons.iter().filter(|(slot, _)| *slot < 45).count(),
        crate::settlements::blueprints::all(&state.registry).len()
    );
    assert!(page.icons.iter().any(|(slot, _)| *slot == 49));
    assert!(page.icons.iter().any(|(slot, _)| *slot == 52));
    let status = last_dialog(&click(&mut state, id, "project_status", &[]));
    assert!(
        status.body.contains("No active project; no queued order"),
        "{}",
        status.body
    );
    assert!(!status.icons.iter().any(|(slot, _)| (18..45).contains(slot)));
}

#[test]
fn projects_show_localized_missing_owned_furnace_for_house_wool() {
    let mut state = joined(0);
    let id = town(&mut state, PLAYER);
    prep_projects_site(&mut state, id);
    let worker = villager(&mut state, [8.5, 201.0, 8.5]);
    let entity = state.entities.body(worker).id;
    crate::settlements::bind(&mut state, id, entity).unwrap();
    let sheep = state
        .registry
        .entity_types
        .id_of(&mc_data::Identifier::parse("minecraft:sheep").unwrap())
        .unwrap();
    state.spawn_mob(sheep, [8.5, 201.0, 8.5], 8.0);
    let item = |name: &str| {
        state
            .registry
            .items
            .id_of(&mc_data::Identifier::parse(name).unwrap())
            .unwrap()
    };
    let raw = item("minecraft:raw_iron");
    let coal = item("minecraft:coal");
    let logs = item("minecraft:oak_log");
    let chest = state.block_entities.get_mut(&(1, 201, 1)).unwrap();
    chest.slots[0] = mc_data::ItemStack::new(raw, 2);
    chest.slots[1] = mc_data::ItemStack::new(coal, 1);
    chest.slots[2] = mc_data::ItemStack::new(logs, 64);
    state.settlements.get_mut(id).unwrap().orders =
        vec![crate::settlements::construction::OwnerOrder {
            seq: 0,
            blueprint: "house".into(),
            level: 1,
            building: None,
        }];
    let english = last_dialog(&click(&mut state, id, "project_status", &[]));
    assert!(
        english.body.contains("needs a settlement-owned furnace"),
        "{}",
        english.body
    );
    set_locale(&mut state, "ru_ru");
    let russian = last_dialog(&click(&mut state, id, "project_status", &[]));
    assert!(
        russian.body.contains("нужна печь поселения"),
        "{}",
        russian.body
    );
}

fn check_pending_dialogs(state: &mut TickState, id: SettlementId, reason: &str, shortage: bool) {
    let orders = state.settlements.get(id).unwrap().orders.clone();
    let details = press(state, 10);
    let action = "krasnokamen:settlement/project_cancel_review";
    let review = run(
        state,
        &[PlayerInput::DialogClick {
            connection: CONN,
            id: action.into(),
            payload: Some(confirmation_payload(&details, action)),
        }],
    );
    assert!(last_dialog(&review).has("project_cancel_pending"));
    for changes in [&details, &review] {
        let body = last_dialog(changes).body;
        assert!(body.contains(reason), "{body}");
        assert_eq!(body.contains("Не хватает:\n"), shortage, "{body}");
        assert_eq!(body.contains(" ×"), shortage, "{body}");
        for change in changes {
            if let PlayerChange::ShowDialog { dialog } = change {
                for paragraph in list(field(dialog, "body")) {
                    let contents = field(paragraph, "contents").unwrap();
                    if let Some(extra) = field(contents, "extra") {
                        assert!(!list(Some(extra)).is_empty(), "{contents:?}");
                    }
                }
            }
        }
    }
    let back = last_dialog(&click(state, id, "back", &[]));
    assert!(back.has("project_cancel_review"));
    assert_eq!(state.settlements.get(id).unwrap().orders, orders);
}

#[test]
fn pending_order_has_exact_native_material_icons_and_owner_only_cancel_review() {
    let mut state = joined(0);
    let id = town(&mut state, PLAYER);
    prep_projects_site(&mut state, id);
    let receipt = last_dialog(&click(
        &mut state,
        id,
        "project_order",
        &[("blueprint", string("watch_tower"))],
    ));
    assert!(receipt.has("project_status_details"));
    let needs = super::super::construction::waiting(&state, id)
        .into_iter()
        .find(|kind| kind.blueprint == "watch_tower")
        .expect("pending materials")
        .needs;
    assert!(!needs.is_empty());
    let mut page = last_dialog(&click(&mut state, id, "project_status", &[]));
    assert!(
        page.body.contains("Pending #1: Watchtower L1"),
        "{}",
        page.body
    );
    assert!(page.body.contains("not enough:"), "{}", page.body);
    assert!(!page.body.contains("House L1"));
    let pages = needs.len().div_ceil(18).max(1);
    let mut material_icons = Vec::new();
    for index in 0..pages {
        if index > 0 {
            page = last_dialog(&press(&mut state, 50));
        }
        assert_eq!(
            page.icons.iter().any(|(slot, _)| *slot == 50),
            index + 1 < pages
        );
        material_icons.extend(
            page.icons
                .drain(..)
                .filter(|(slot, _)| (27..45).contains(slot)),
        );
    }
    assert_eq!(material_icons.len(), needs.len());
    for need in &needs {
        let item = state
            .registry
            .items
            .id_of(&Identifier::parse(&need.item).unwrap())
            .unwrap();
        let (_, icon) = material_icons
            .iter()
            .find(|(_, icon)| icon.item_id == item)
            .expect("every native bill entry remains reachable");
        let missing = need.total.saturating_sub(need.have);
        assert_eq!(icon.count, missing.min(99) as i32);
        assert!(
            icon_text(icon).contains(&format!(" ×{missing}")),
            "{icon:?}"
        );
        let label = material_text(&state, &need.item, String::new());
        assert!(icon_text(icon).contains(&text(field(&label, "translate").unwrap())));
    }
    let details = last_dialog(&click(&mut state, id, "project_status_details", &[]));
    assert!(details.has("project_cancel_review"));
    state.settlements.get_mut(id).unwrap().owner = Some("someone-else".into());
    let visitor = last_dialog(&click(&mut state, id, "project_status", &[]));
    assert!(visitor.body.contains("Pending #1: Watchtower L1"));
    let details = last_dialog(&click(&mut state, id, "project_status_details", &[]));
    assert!(!details.has("project_cancel_review"));
    let denied = last_dialog(&click(&mut state, id, "project_cancel_pending", &[]));
    assert!(
        denied
            .body
            .contains("Only the owner, a manager or an operator")
    );
    assert!(!state.settlements.get(id).unwrap().orders.is_empty());
    state.settlements.get_mut(id).unwrap().owner = Some(PLAYER.into());
    set_locale(&mut state, "ru_ru");
    let status = last_dialog(&click(&mut state, id, "project_status", &[]));
    assert!(status.body.contains("В очереди #1: Сторожевая башня ур. 1"));
    assert!(
        status.body.contains("не хватает материалов"),
        "{}",
        status.body
    );
    check_pending_dialogs(&mut state, id, "не хватает материалов", true);
    let review = last_dialog(&click(&mut state, id, "project_cancel_review", &[]));
    assert!(review.has("project_cancel_pending"));
    let cancelled = last_dialog(&click(&mut state, id, "project_cancel_pending", &[]));
    assert!(cancelled.body.contains("Заказ в очереди отменён."));
    assert!(state.settlements.get(id).unwrap().orders.is_empty());
}

#[test]
fn capacity_owner_can_approve_once_from_settings_after_a_funded_search() {
    use crate::settlements::{construction, layout};
    let mut state = joined(0);
    let id = town(&mut state, PLAYER);
    prep_projects_site(&mut state, id);
    state.settlements.get_mut(id).unwrap().radius = 10;
    stand_inside(&mut state, [8.5, 201.0, 8.5]);
    let settings = last_dialog(&command(&mut state, "settlement menu settings"));
    assert!(!settings.has("expand"));
    construction::tests::fund(&mut state, "watch_tower", 1);
    let stock = state.block_entities[&(1, 201, 1)].slots.clone();
    click(
        &mut state,
        id,
        "project_order",
        &[("blueprint", string("watch_tower"))],
    );
    // A world change while joining postpones the proof to the next normal
    // planning turn. Drive the live tick, not an uninterrupted survey.
    for _ in 0..3 * construction::PLAN_CADENCE {
        if capacity::status(&state, state.settlements.get(id).unwrap())
            .is_some_and(|(_, notice)| notice.phase == capacity::Phase::Offer)
        {
            break;
        }
        run_tick(&mut state, &[]);
    }
    let target = 10 + layout::PERIOD as u32;
    let settings = last_dialog(&click(&mut state, id, "settings", &[]));
    assert!(
        settings.has("expand") && settings.body.contains("No room inside"),
        "{}",
        settings.body
    );
    set_locale(&mut state, "ru_ru");
    let page = command(&mut state, "settlement menu settings");
    let russian = last_dialog(&page);
    assert!(
        russian
            .body
            .contains(&format!("Найден участок в радиусе {target}"))
    );
    let action = "krasnokamen:settlement/expand";
    let payload = confirmation_payload(&page, action);
    let accept = PlayerInput::DialogClick {
        connection: CONN,
        id: action.into(),
        payload: Some(payload),
    };
    let town = state.settlements.get(id).unwrap();
    assert_eq!(town.radius, 10);
    assert!(town.projects.is_empty());
    assert_eq!(state.block_entities[&(1, 201, 1)].slots, stock);
    state.settlements.get_mut(id).unwrap().owner = Some("someone-else".into());
    let denied = last_dialog(&run(&mut state, std::slice::from_ref(&accept)));
    assert!(!denied.has("expand"));
    assert_eq!(state.settlements.get(id).unwrap().radius, 10);
    state.settlements.get_mut(id).unwrap().owner = Some(PLAYER.into());
    let checking = last_dialog(&run(&mut state, std::slice::from_ref(&accept)));
    assert!(
        checking.body.contains("Повторно проверяем"),
        "{}",
        checking.body
    );
    assert!(!checking.has("expand"));
    for _ in 0..2 * construction::PLAN_CADENCE {
        if !state.settlements.get(id).unwrap().projects.is_empty() {
            break;
        }
        run_tick(&mut state, &[]);
    }
    let town = state.settlements.get(id).unwrap();
    assert_eq!(town.radius, target, "{:?}", capacity::status(&state, town));
    assert!(town.orders.is_empty());
    assert!(town.projects[0].ordered && town.projects[0].blueprint == "watch_tower");
    let replay = last_dialog(&run(&mut state, &[accept]));
    assert!(!replay.has("expand"));
    assert_eq!(state.settlements.get(id).unwrap().radius, target);
}

#[test]
fn pending_funded_order_shows_localized_waiting_for_site() {
    let mut state = joined(0);
    let id = town(&mut state, PLAYER);
    prep_projects_site(&mut state, id);
    for x in 0..16 {
        for z in 0..16 {
            if (x, z) != (1, 1) {
                for y in 201..=216 {
                    state.world.set_block(x, y, z, state.registry.states.stone);
                }
            }
        }
    }
    state.world.fold_overlay();
    let _queued = last_dialog(&click(
        &mut state,
        id,
        "project_order",
        &[("blueprint", string("watch_tower"))],
    ));
    crate::settlements::construction::tests::fund(&mut state, "watch_tower", 1);
    let projects = last_dialog(&click(&mut state, id, "project_status", &[]));
    assert!(
        projects.body.contains("waiting for a site"),
        "{}",
        projects.body
    );
    let status = last_dialog(&click(&mut state, id, "project_status", &[]));
    assert!(
        status.body.contains("waiting for a site"),
        "{}",
        status.body
    );
    set_locale(&mut state, "ru_ru");
    let projects = last_dialog(&click(&mut state, id, "project_status", &[]));
    assert!(
        projects.body.contains("ожидание места для стройки"),
        "{}",
        projects.body
    );
    check_pending_dialogs(&mut state, id, "ожидание места для стройки", false);
}

#[test]
fn construction_clock_separates_title_and_lore_in_both_locales() {
    for (active, queued) in [(0, false), (1, false), (0, true)] {
        let (mut state, id) = parallel_ui_fixture(active);
        if queued {
            click(
                &mut state,
                id,
                "project_order",
                &[("blueprint", string("house"))],
            );
        }
        for (locale, title, queue, head, empty) in [
            (
                "en_us",
                "Active projects",
                "Pending orders",
                if queued {
                    "Head: House L1"
                } else {
                    "Head: none"
                },
                "No active project; no queued order",
            ),
            (
                "ru_ru",
                "Активные стройки",
                "Заказы в очереди",
                if queued {
                    "Первый заказ: Дом L1"
                } else {
                    "Первый заказ: нет"
                },
                "Нет активной стройки и заказа в очереди",
            ),
        ] {
            set_locale(&mut state, locale);
            let page = last_dialog(&click(&mut state, id, "project_status", &[]));
            let (_, clock) = page.icons.iter().find(|(slot, _)| *slot == 10).unwrap();
            let stack = Tag::Compound(
                mc_data::item_nbt::stack_to_fields(&state.registry.items, clock).unwrap(),
            );
            let components = field(&stack, "components").unwrap();
            let name = text(field(components, "minecraft:custom_name").unwrap());
            assert_eq!(name, format!("{title}: {active}/8"));
            let lore = list(field(components, "minecraft:lore"));
            let mut expected = vec![format!("{queue}: {}/8", usize::from(queued)), head.into()];
            if active == 0 && !queued {
                expected.push(empty.into());
            }
            assert_eq!(lore.iter().map(text).collect::<Vec<_>>(), expected);
        }
    }
}

#[test]
fn first_farm_seed_reason_belongs_to_the_pending_material_card() {
    // Eight active sites put the Farm's missing seeds on the next page.
    let (mut state, id) = parallel_ui_fixture(8);
    let seeds = state
        .registry
        .items
        .id_of(&Identifier::parse("minecraft:wheat_seeds").unwrap())
        .unwrap();
    let before = last_dialog(&click(&mut state, id, "project_status", &[]));
    assert!(
        before
            .body
            .contains("Active projects: 8/8\nPending orders: 0/8\nHead: none")
    );
    assert!(!before.icons.iter().any(|(slot, stack)| *slot == 18 || ((27..45).contains(slot) && stack.item_id == seeds)));

    click(
        &mut state,
        id,
        "project_order",
        &[("blueprint", string("farm"))],
    );
    click(&mut state, id, "project_status", &[]);
    let status = last_dialog(&press(&mut state, 10));
    assert!(
        status.body.lines().any(|line| line == "Head: Farm L1"),
        "{}",
        status.body
    );
    assert!(!status.body.contains("needs a farm"));

    let first = last_dialog(&click(&mut state, id, "project_status", &[]));
    let second = last_dialog(&press(&mut state, 50));
    for page in [&first, &second] {
        let icon = |at| {
            &page
                .icons
                .iter()
                .find(|(slot, _)| *slot == at)
                .expect("order and summary on each page")
                .1
        };
        assert!(
            icon_text(icon(10))
                .lines()
                .any(|line| line == "Head: Farm L1")
        );
        assert!(icon_text(icon(18)).starts_with("Pending #1: Farm L1 · "));
    }
    let (slot, stack) = second
        .icons
        .iter()
        .find(|(slot, stack)| (27..45).contains(slot) && stack.item_id == seeds)
        .expect("pending Farm must expose its seed shortage");
    assert_eq!(stack.count, 12);
    let detail = last_dialog(&press(&mut state, *slot as i16));
    assert_eq!(detail.title, "waiting for materials");
    assert!(
        detail
            .body
            .contains("item.minecraft.wheat_seeds ×12\nmeadow clearing needs a free project slot"),
        "{}",
        detail.body
    );

    // Preserve separate custom names for replay through the native slot reader.
    let slots = |page: &Shown| {
        page.icons
            .iter()
            .map(|(slot, stack)| {
                let tag = Tag::Compound(
                    mc_data::item_nbt::stack_to_fields(&state.registry.items, stack).unwrap(),
                );
                let name = field(&tag, "components")
                    .and_then(|c| field(c, "minecraft:custom_name"))
                    .map(text);
                serde_json::json!({
                    "slot": slot, "name": name,
                    "item_id": state.registry.items.name_of(stack.item_id).unwrap().as_str(),
                    "count": stack.count
                })
            })
            .collect::<Vec<_>>()
    };
    eprintln!(
        "FARM-UI {}",
        serde_json::json!({
            "before": slots(&before), "pages": [slots(&first), slots(&second)],
            "status": status.body, "pressed": slot, "title": detail.title, "body": detail.body
        })
    );

    set_locale(&mut state, "ru_ru");
    click(&mut state, id, "project_status", &[]);
    let second = last_dialog(&press(&mut state, 50));
    let (slot, icon) = second
        .icons
        .iter()
        .find(|(slot, stack)| (27..45).contains(slot) && stack.item_id == seeds)
        .unwrap();
    let reason = "для расчистки луга нужно место в списке строек";
    assert!(icon_text(icon).contains(reason));
    assert!(
        last_dialog(&press(&mut state, *slot as i16))
            .body
            .contains(reason)
    );
}

#[test]
fn first_farm_card_follows_the_actual_meadow_pass_in_both_locales() {
    use crate::settlements::construction::{self, tests};
    for (locale, pending, unavailable, clearing) in [
        (
            "en_us",
            "waiting for a meadow search",
            "no suitable meadow found; bring seeds to storage",
            "collecting seeds by clearing grass",
        ),
        (
            "ru_ru",
            "ожидается поиск луга",
            "подходящий луг не найден; принесите семена на склад",
            "сбор семян при расчистке луга",
        ),
    ] {
        let (mut state, id, builder) = tests::fixture_in(joined(0));
        state.settlements.get_mut(id).unwrap().owner = Some(PLAYER.to_owned());
        state.tickets.insert(
            "meadow".into(),
            (crate::boundary::ChunkPos { x: 0, z: 0 }, 1),
        );
        state.refresh_active_chunks(state.tick);
        tests::open_plan(&mut state);
        set_locale(&mut state, locale);
        let seed = state
            .registry
            .items
            .id_of(&Identifier::parse("minecraft:wheat_seeds").unwrap())
            .unwrap();
        tests::fund(&mut state, "farm", 1);
        let slots = &mut state.block_entities.get_mut(&(1, 201, 1)).unwrap().slots;
        slots.iter_mut().find(|s| s.item_id == seed).unwrap().count = 3;
        click(
            &mut state,
            id,
            "project_order",
            &[("blueprint", string("farm"))],
        );
        let order = construction::head_order(state.settlements.get(id).unwrap())
            .unwrap()
            .clone();
        let card = |state: &mut TickState, reason: &str| {
            let page = last_dialog(&click(state, id, "project_status", &[]));
            let (slot, icon) = page
                .icons
                .iter()
                .find(|(slot, stack)| (27..45).contains(slot) && stack.item_id == seed)
                .expect("pending Farm seed icon");
            let line = icon_text(icon);
            let detail = last_dialog(&press(state, *slot as i16));
            eprintln!(
                "{locale} tick={} icon={line:?} detail={:?}",
                state.tick, detail.body
            );
            assert_eq!(icon.count, 9);
            assert!(line.contains(reason), "{line}");
            assert!(
                detail
                    .body
                    .contains(&format!("item.minecraft.wheat_seeds ×9\n{reason}")),
                "{}",
                detail.body
            );
            assert_eq!(
                construction::head_order(state.settlements.get(id).unwrap()),
                Some(&order)
            );
        };
        card(&mut state, pending);
        for _ in 0..construction::PLAN_CADENCE {
            run_tick(&mut state, &[]);
        }
        card(&mut state, unavailable);
        let grass = block(&state, "minecraft:grass_block", &[]);
        let plant = block(&state, "minecraft:short_grass", &[]);
        for x in 2..8 {
            for z in 3..8 {
                state.world.set_block(x, 200, z, grass);
                state.world.set_block(x, 201, z, plant);
            }
        }
        state.world.fold_overlay();
        // Opening the card is not a planner pass. New grass matters on the next one.
        card(&mut state, unavailable);
        for _ in 0..construction::PLAN_CADENCE {
            run_tick(&mut state, &[]);
        }
        let work = construction::projects_of(&state.settlements, id)
            .next()
            .unwrap();
        assert_eq!(work.blueprint, crate::settlements::layout::MEADOW);
        assert_eq!(
            work.builder.map(|b| b.0),
            Some(state.entities.row(builder).uuid)
        );
        card(&mut state, clearing);
    }
}

#[test]
fn selected_shortage_preserves_native_translatable_production_input_hint() {
    let mut state = joined(0);
    let id = town(&mut state, PLAYER);
    prep_projects_site(&mut state, id);
    click(
        &mut state,
        id,
        "project_order",
        &[("blueprint", string("house"))],
    );
    let need = super::super::construction::waiting(&state, id)
        .into_iter()
        .find(|kind| kind.blueprint == "house")
        .unwrap()
        .needs
        .into_iter()
        .find(|need| need.item == "minecraft:oak_planks")
        .unwrap();
    let source = need.source_item.as_ref().expect("native production input");
    let item = state
        .registry
        .items
        .id_of(&Identifier::parse(&need.item).unwrap())
        .unwrap();
    let page = last_dialog(&click(&mut state, id, "project_status", &[]));
    let slot = page
        .icons
        .iter()
        .find(|(slot, stack)| (27..45).contains(slot) && stack.item_id == item)
        .expect("native planks shortage icon")
        .0;
    let detail = last_dialog(&press(&mut state, slot as i16));
    assert!(
        detail.body.contains("block.minecraft.oak_planks"),
        "{}",
        detail.body
    );
    let source_label = material_text(&state, source, String::new());
    assert!(
        detail.body.contains(&text(&source_label)),
        "{}",
        detail.body
    );
    assert!(
        detail
            .body
            .contains("Native production input, for example:")
    );
    assert!(!detail.body.contains("minecraft:oak_log"));
    assert!(detail.has("storage") && detail.has("orders") && detail.has("back"));
}

#[test]
fn project_status_does_not_claim_all_candidates_lack_materials_when_one_is_funded() {
    let mut state = joined(0);
    let id = town(&mut state, PLAYER);
    prep_projects_site(&mut state, id);
    assert!(!super::super::construction::has_funded_candidate(
        &state, id
    ));
    crate::settlements::construction::tests::fund(&mut state, "storage", 1);
    assert!(super::super::construction::has_funded_candidate(&state, id));
}

#[test]
fn project_status_active_shows_readable_progress() {
    let mut state = joined(0);
    let id = town(&mut state, PLAYER);
    prep_projects_site(&mut state, id);
    crate::settlements::construction::tests::fund(&mut state, "watch_tower", 1);
    click(
        &mut state,
        id,
        "project_order",
        &[("blueprint", string("watch_tower"))],
    );
    crate::settlements::construction::tests::finish_sweep(&mut state, id);
    let project = state
        .settlements
        .get(id)
        .unwrap()
        .projects
        .first()
        .cloned()
        .expect("native admitted project");
    let snapshot =
        crate::plugin_structures::settlement_builds::status(&state, id, &project.structure)
            .unwrap();
    let total: u64 = snapshot.stages.iter().map(|stage| stage.work_units).sum();
    let done = snapshot
        .stages
        .iter()
        .take(snapshot.current_stage_index as usize)
        .map(|stage| stage.work_units)
        .sum::<u64>()
        + snapshot.completed_work_units;
    let status = last_dialog(&click(&mut state, id, "project_status", &[]));
    assert!(
        status.body.contains(&format!("{done}/{total}")),
        "{}",
        status.body
    );
    let site = &status
        .icons
        .iter()
        .find(|(slot, _)| *slot == 0)
        .expect("one independently listed project")
        .1;
    let facts = icon_text(site);
    assert!(facts.contains("Watchtower L1 ·"), "{facts}");
    assert!(facts.contains(&format!("{done}/{total}")), "{facts}");
    assert!(facts.contains(&corner_text(project.origin)), "{facts}");
    let builder = project
        .builder
        .map_or_else(|| "unbound".to_owned(), |(uuid, _)| uuid.to_string());
    assert!(facts.contains(&format!("Builder: {builder}")), "{facts}");
    let map = &status
        .icons
        .iter()
        .find(|(slot, _)| *slot == 14)
        .expect("whole-set map action")
        .1;
    assert!(icon_text(map).contains("Map"));
}

#[test]
fn projects_clicks_are_read_only_for_visitors_and_forged_payloads_start_nothing() {
    let mut state = joined(0);
    let id = town(&mut state, "someone-else");
    let page = last_dialog(&click(&mut state, id, "projects", &[]));
    assert!(page.body.contains("View only"));
    let preview = last_dialog(&press(&mut state, 0));
    assert!(!preview.has("project_order"));
    assert!(
        preview.has("project_estimate"),
        "visitors retain the real quote, not mutation"
    );

    for (action, extra) in [
        ("project_order", vec![("blueprint", string("house"))]),
        ("project_upgrade", vec![("b", string("1"))]),
    ] {
        let refused = last_dialog(&click(&mut state, id, action, &extra));
        assert!(
            refused
                .body
                .contains("Only the owner, a manager or an operator"),
            "{action}"
        );
    }
    assert!(state.settlements.get(id).unwrap().projects.is_empty());

    // Owner clicks with forged or stale payloads start nothing and stay on page.
    let mut state = joined(0);
    let id = town(&mut state, PLAYER);
    let forged_blueprint = last_dialog(&click(
        &mut state,
        id,
        "project_order",
        &[("blueprint", string("castle"))],
    ));
    assert!(forged_blueprint.body.contains("Unknown blueprint"));
    let stale_building = last_dialog(&click(
        &mut state,
        id,
        "project_upgrade",
        &[("b", string("999"))],
    ));
    assert!(stale_building.body.contains("no longer exists"));
    let foreign = last_dialog(&click(
        &mut state,
        id,
        "project_upgrade",
        &[("b", string(&(5u64 << 32 | 1).to_string()))],
    ));
    assert!(foreign.body.contains("no longer exists"));
    assert!(state.settlements.get(id).unwrap().projects.is_empty());
}

// ------------------------------------------------------------------ localisation

/// Play `ClientInformation` locale updates arrive as `PlayerInput::SetLocale`.
fn set_locale(state: &mut TickState, locale: &str) {
    run_tick(
        state,
        &[PlayerInput::SetLocale {
            connection: CONN,
            locale: locale.into(),
        }],
    );
}

#[test]
fn russian_locale_localizes_the_main_menu_and_army_page() {
    let mut state = joined(0);
    let id = town(&mut state, PLAYER);
    set_locale(&mut state, "ru_ru");

    let main = last_dialog(&command(&mut state, "settlement"));
    assert_eq!(main.title, "Поселение oak");
    assert!(main.actions.len() <= 5);
    assert_eq!(main.label_of("army"), "Армия");
    assert_eq!(main.label_of("help"), "Помощь");
    assert!(main.body.contains("Mayor"), "{}", main.body);
    let dashboard = last_dialog(&click(&mut state, id, "dashboard", &[]));
    for label in ["Постройки", "Жители и работа", "Склад", "Помощь"]
    {
        assert!(
            dashboard.body.contains(label),
            "{label}: {}",
            dashboard.body
        );
    }

    let army = last_dialog(&click(&mut state, id, "army", &[]));
    assert_eq!(army.title, "Армия — oak");
    assert_eq!(army.label_of("army_recruit"), "Нанять солдата");
    assert!(army.body.contains("Солдат нет"), "{}", army.body);
}

#[test]
fn en_us_locale_keeps_the_settlement_dialogs_english() {
    let mut state = joined(0);
    let id = town(&mut state, PLAYER);
    set_locale(&mut state, "en_us");

    let main = last_dialog(&command(&mut state, "settlement"));
    assert_eq!(main.title, "Settlement oak");
    assert_eq!(main.label_of("army"), "Army");
    assert!(main.body.contains("Mayor"), "{}", main.body);
    assert!(main.actions.len() <= 5);
    assert_eq!(main.label_of("help"), "Help");

    let army = last_dialog(&click(&mut state, id, "army", &[]));
    assert_eq!(army.title, "Army - oak");
    assert_eq!(army.label_of("army_recruit"), "Recruit soldier");
}

#[test]
fn play_locale_update_applies_to_the_next_open() {
    let mut state = joined(0);
    town(&mut state, PLAYER);
    let first = last_dialog(&command(&mut state, "settlement"));
    assert_eq!(first.title, "Settlement oak", "no locale yet reads English");

    set_locale(&mut state, "ru_ru");
    let second = last_dialog(&command(&mut state, "settlement"));
    assert_eq!(second.title, "Поселение oak");

    set_locale(&mut state, "en_gb");
    let third = last_dialog(&command(&mut state, "settlement"));
    assert_eq!(third.title, "Settlement oak");
}

#[test]
fn locale_is_recorded_before_join_and_cleared_on_leave() {
    let mut state = test_state();
    run_tick(
        &mut state,
        &[PlayerInput::SetLocale {
            connection: CONN,
            locale: "ru_ru".into(),
        }],
    );
    assert_eq!(state.connections.locale_of(CONN), Some("ru_ru"));

    run_tick(&mut state, &[PlayerInput::Leave { connection: CONN }]);
    assert_eq!(state.connections.locale_of(CONN), None);
}

#[test]
fn reviews_append_orders_but_cancel_requires_the_same_indexed_intent() {
    let mut state = joined(0);
    let id = town(&mut state, PLAYER);
    prep_projects_site(&mut state, id);
    let changes = click(
        &mut state,
        id,
        "project_order_review",
        &[("blueprint", string("house"))],
    );
    let cached = confirmation_payload(&changes, "krasnokamen:settlement/project_order");
    assert!(
        field(&cached, "pending_blueprint").is_none(),
        "adding does not replace the head"
    );
    state.settlements.get_mut(id).unwrap().revision += 1;
    let _queued = last_dialog(&run(
        &mut state,
        &[PlayerInput::DialogClick {
            connection: CONN,
            id: "krasnokamen:settlement/project_order".into(),
            payload: Some(cached.clone()),
        }],
    ));
    let _again = last_dialog(&run(
        &mut state,
        &[PlayerInput::DialogClick {
            connection: CONN,
            id: "krasnokamen:settlement/project_order".into(),
            payload: Some(cached),
        }],
    ));
    click(
        &mut state,
        id,
        "project_order",
        &[("blueprint", string("farm"))],
    );
    let orders = &state.settlements.get(id).unwrap().orders;
    assert_eq!(
        orders
            .iter()
            .map(|order| order.blueprint.as_str())
            .collect::<Vec<_>>(),
        ["house", "house", "farm"]
    );
    let review = click(
        &mut state,
        id,
        "project_cancel_review",
        &[("pending_index", string("3"))],
    );
    let cached = confirmation_payload(&review, "krasnokamen:settlement/project_cancel_pending");
    assert_eq!(text(field(&cached, "pending_index").unwrap()), "3");
    state.settlements.get_mut(id).unwrap().revision += 1;
    let cancelled = last_dialog(&run(
        &mut state,
        &[PlayerInput::DialogClick {
            connection: CONN,
            id: "krasnokamen:settlement/project_cancel_pending".into(),
            payload: Some(cached.clone()),
        }],
    ));
    assert!(cancelled.body.contains("Pending order cancelled."));
    click(
        &mut state,
        id,
        "project_order",
        &[("blueprint", string("mine"))],
    );
    let refused = last_dialog(&run(
        &mut state,
        &[PlayerInput::DialogClick {
            connection: CONN,
            id: "krasnokamen:settlement/project_cancel_pending".into(),
            payload: Some(cached),
        }],
    ));
    assert!(refused.body.contains("changed"), "{}", refused.body);
    assert_eq!(
        state.settlements.get(id).unwrap().orders[2].blueprint,
        "mine"
    );
    let entity = state.connections.entity_of(CONN).unwrap();
    state.players.get_mut(&entity).unwrap().game_mode = crate::commands::GameMode::Spectator;
    let refused = last_dialog(&click(&mut state, id, "project_cancel_pending", &[]));
    assert!(
        refused
            .body
            .contains("Only the owner, a manager or an operator")
    );
    assert_eq!(state.settlements.get(id).unwrap().orders.len(), 3);
}

/// Small real structure-ledger plans isolate presentation from planner admission.
pub(super) fn parallel_ui_fixture(count: usize) -> (TickState, SettlementId) {
    use crate::plugin_structures::settlement_builds::{PlannedCell, prepare};
    let mut state = joined(0);
    let id = town(&mut state, PLAYER);
    crate::settlements::construction::tests::open_plan(&mut state);
    state.day_time = 18000;
    for index in 0..count {
        let origin = [12 + index as i32, 201, 13];
        let bounds = ScriptWorldBounds::new(origin, [origin[0], 202, origin[2]]).unwrap();
        let stone = state.registry.states.stone;
        let structure = prepare(
            &mut state,
            id,
            "storage".into(),
            bounds,
            bounds,
            vec![
                PlannedCell {
                    portion: crate::plugin_structures::settlement_builds::PortionKind::Build,
                    at: origin,
                    state: stone,
                    resource: Some("minecraft:cobblestone".into()),
                    quantity: 1,
                },
                PlannedCell {
                    portion: crate::plugin_structures::settlement_builds::PortionKind::Build,
                    at: [origin[0], 202, origin[2]],
                    state: stone,
                    resource: Some("minecraft:cobblestone".into()),
                    quantity: 1,
                },
            ],
        )
        .unwrap();
        let slot = villager(&mut state, [1.5, 201.0, 2.5 + index as f64]);
        let entity = state.entities.body(slot).id;
        crate::settlements::bind(&mut state, id, entity).unwrap();
        state
            .entities
            .row_mut(slot)
            .villager
            .as_mut()
            .unwrap()
            .data
            .profession = Profession::Builder;
        let uuid = state.entities.row(slot).uuid;
        state
            .settlements
            .get_mut(id)
            .unwrap()
            .projects
            .push(super::super::construction::Project {
                settlement: id,
                blueprint: "storage".into(),
                level: 1,
                origin,
                rotation: 0,
                building: None,
                structure,
                ordered: true,
                builder: Some((uuid, None)),
                order_seq: None,
            });
    }
    (state, id)
}

#[test]
fn d8_status_lists_every_project_binding_corner_and_pending_reason() {
    let (mut state, id) = parallel_ui_fixture(8);
    for blueprint in ["house", "farm"] {
        click(
            &mut state,
            id,
            "project_order",
            &[("blueprint", string(blueprint))],
        );
    }
    let status = last_dialog(&click(&mut state, id, "project_status_details", &[]));
    assert!(
        status.body.contains("Active projects: 8/8"),
        "{}",
        status.body
    );
    assert!(
        status.body.contains("Pending orders: 2/8\nHead: House L1"),
        "{}",
        status.body
    );
    assert!(
        status.body.contains("Pending #1: House L1 · not enough:"),
        "{}",
        status.body
    );
    assert!(
        status.body.contains("Pending #2: Farm L1 · not enough:"),
        "{}",
        status.body
    );
    assert_eq!(status.body.matches("Builder: ").count(), 8);
    for project in &state.settlements.get(id).unwrap().projects {
        assert!(
            status
                .body
                .contains(&format!("0/2\n{}", corner_text(project.origin))),
            "{}",
            status.body
        );
    }
    let details = click(&mut state, id, "project_status_details", &[]);
    let payload = confirmation_payload(&details, "krasnokamen:settlement/project_cancel_review");
    assert_eq!(text(field(&payload, "pending_index").unwrap()), "1");
}

#[test]
fn d8_chat_queue_limit_indexed_cancel_default_and_permission_fence() {
    let mut state = joined(0);
    let id = town(&mut state, PLAYER);
    prep_projects_site(&mut state, id);
    state.day_time = 18000;
    let entity = state.connections.entity_of(CONN).unwrap();
    let slot = state.entities.slot_of(entity).unwrap();
    state.entities.set_pos(slot, [8.5, 201.0, 8.5]);
    assert!(chat(&command(&mut state, "settlement build house"))[0].starts_with("Queued house: "));
    assert!(chat(&command(&mut state, "settlement build farm"))[0].starts_with("Queued farm: "));
    let cancelled = command(&mut state, "settlement build cancel 2");
    assert_eq!(chat(&cancelled), ["Cancelled pending construction order."]);
    assert_eq!(
        state.settlements.get(id).unwrap().orders[0].blueprint,
        "house"
    );
    assert_eq!(state.settlements.get(id).unwrap().orders.len(), 1);
    assert_eq!(
        chat(&command(&mut state, "settlement build cancel 8")),
        ["No pending construction order #8."]
    );
    for _ in 1..8 {
        command(&mut state, "settlement build house");
    }
    assert_eq!(state.settlements.get(id).unwrap().orders.len(), 8);
    assert_eq!(
        chat(&command(&mut state, "settlement build farm")),
        ["Construction queue is full: MAX_ORDERS=8."]
    );
    state.settlements.get_mut(id).unwrap().owner = Some("another-owner".into());
    assert_eq!(
        chat(&command(&mut state, "settlement build cancel 2")),
        ["Only the owner, a manager or an operator can order construction."]
    );
    assert_eq!(state.settlements.get(id).unwrap().orders.len(), 8);
    state.settlements.get_mut(id).unwrap().owner = Some(PLAYER.into());
    for _ in 0..8 {
        assert_eq!(
            chat(&command(&mut state, "settlement build cancel")),
            ["Cancelled pending construction order."]
        );
    }
    assert_eq!(
        chat(&command(&mut state, "settlement build cancel")),
        ["No pending construction order."]
    );
    assert!(state.settlements.get(id).unwrap().projects.is_empty());
}

#[test]
fn d8_shared_material_detail_names_each_sites_own_shortage() {
    let (mut state, id) = parallel_ui_fixture(2);
    let menu = last_dialog(&click(&mut state, id, "project_status", &[]));
    assert_eq!(
        menu.icons
            .iter()
            .filter(|(slot, _)| (27..45).contains(slot))
            .count(),
        2
    );
    let detail = last_dialog(&press(&mut state, 28));
    assert_eq!(detail.body.matches(" ×2").count(), 2, "{}", detail.body);
    for project in &state.settlements.get(id).unwrap().projects {
        assert!(
            detail.body.contains(&corner_text(project.origin)),
            "{}",
            detail.body
        );
    }
}

#[test]
fn d8_upgrade_confirmations_keep_levels_and_cancelled_predecessors_pending() {
    use crate::settlements::construction;
    let mut state = joined(0);
    let id = town(&mut state, PLAYER);
    let building = blueprint_build(&mut state, id, "house");
    state.day_time = 18000;
    state
        .block_entities
        .get_mut(&(1, 201, 1))
        .unwrap()
        .slots
        .fill(mc_data::ItemStack::EMPTY);
    click(
        &mut state,
        id,
        "buildings",
        &[("b", string(&building.0.to_string()))],
    );
    let review = press(&mut state, 52);
    let cached = confirmation_payload(&review, "krasnokamen:settlement/project_upgrade");
    let confirm = |state: &mut TickState| {
        last_dialog(&run(
            state,
            &[PlayerInput::DialogClick {
                connection: CONN,
                id: "krasnokamen:settlement/project_upgrade".into(),
                payload: Some(cached.clone()),
            }],
        ))
    };
    confirm(&mut state);
    let stale = confirm(&mut state);
    assert!(stale.body.contains("changed"), "{}", stale.body);
    assert_eq!(state.settlements.get(id).unwrap().orders.len(), 1);
    let _queued = last_dialog(&click(
        &mut state,
        id,
        "project_upgrade",
        &[("b", string(&building.0.to_string()))],
    ));
    assert_eq!(
        state
            .settlements
            .get(id)
            .unwrap()
            .orders
            .iter()
            .map(|order| order.level)
            .collect::<Vec<_>>(),
        [2, 3]
    );
    let retained = state.settlements.get(id).unwrap().orders[1].clone();
    construction::cancel_pending(&mut state, id).unwrap();
    // Both bills are fundable: without the guard, L3 would start cancelled L2.
    let mut materials = construction::tests::fund(&mut state, "house", 3);
    materials.extend(construction::tests::fund(&mut state, "house", 2));
    let slots = &mut state.block_entities.get_mut(&(1, 201, 1)).unwrap().slots;
    slots.fill(mc_data::ItemStack::EMPTY);
    let mut index = 0;
    for (item, mut quantity) in materials {
        while quantity > 0 {
            let count = quantity.min(64);
            slots[index] = mc_data::ItemStack::new(item, count as i32);
            quantity -= count;
            index += 1;
        }
    }
    let stock = state.block_entities[&(1, 201, 1)].slots.clone();
    state.block_log = crate::block_log::BlockLog::new(crate::config::BlockLogSettings::default());
    state.tick = state.tick.next_multiple_of(construction::PLAN_CADENCE);
    state.tick_budget.reset(state.tick);
    construction::tick(&mut state);
    let record = state.settlements.get(id).unwrap();
    assert!(
        record.projects.is_empty(),
        "a cancelled L2 must not start on L3's behalf"
    );
    assert_eq!(record.orders, [retained]);
    assert_eq!(state.block_entities[&(1, 201, 1)].slots, stock);
    let reason = construction::pending_reason_at(&state, id, 0).unwrap();
    assert!(
        reason.contains("Upgrade L3") && reason.contains("needs L2 next"),
        "{reason}"
    );
}

#[test]
fn d8_upgrade_pending_bill_and_started_level_match_the_confirmed_level() {
    use crate::settlements::construction;
    let mut state = joined(0);
    let id = town(&mut state, PLAYER);
    let building = blueprint_build(&mut state, id, "house");
    state.day_time = 18000;
    state
        .block_entities
        .get_mut(&(1, 201, 1))
        .unwrap()
        .slots
        .fill(mc_data::ItemStack::EMPTY);
    construction::request_upgrade(&mut state, id, building).unwrap();
    construction::request_upgrade(&mut state, id, building).unwrap();
    let level_three = state.settlements.get(id).unwrap().orders[1].clone();
    construction::tests::fund(&mut state, "house", 2);
    state.block_log = crate::block_log::BlockLog::new(crate::config::BlockLogSettings::default());
    construction::tests::plan_until_project(&mut state, id);
    assert_eq!(state.settlements.get(id).unwrap().projects[0].level, 2);
    let slot = villager(&mut state, [1.5, 201.0, 1.5]);
    let entity = state.entities.body(slot).id;
    crate::settlements::bind(&mut state, id, entity).unwrap();
    let actor = state.entities.row_mut(slot).villager.as_mut().unwrap();
    actor.data.profession = Profession::Builder;
    actor.activity = mc_villager::Activity::Work;
    state.day_time = 3000;
    construction::tests::complete(&mut state, id, slot);
    assert_eq!(
        state.settlements.get(id).unwrap().buildings[&building].level,
        2
    );
    state
        .block_entities
        .get_mut(&(1, 201, 1))
        .unwrap()
        .slots
        .fill(mc_data::ItemStack::EMPTY);
    let reason = construction::pending_reason_at(&state, id, 0).unwrap();
    let bill = super::super::blueprints::get(&state.registry, "house")
        .unwrap()
        .level(3)
        .unwrap()
        .materials
        .clone();
    assert!(
        bill.iter().any(|(item, quantity)| {
            let name = state.registry.items.name_of(*item).unwrap().to_string();
            reason.contains(&format!("{name} x{quantity}"))
        }),
        "{reason}"
    );
    construction::tests::fund(&mut state, "house", 3);
    construction::tests::plan_until_project(&mut state, id);
    let project = &state.settlements.get(id).unwrap().projects[0];
    assert_eq!(project.level, level_three.level);
    assert_eq!(project.order_seq, Some(level_three.seq));
    assert_eq!(project.building, Some(building));
}

#[test]
fn d8_cached_cancel_refuses_an_identical_order_that_shifted_into_its_index() {
    let mut state = joined(0);
    let id = town(&mut state, PLAYER);
    prep_projects_site(&mut state, id);
    state.day_time = 18000;
    for blueprint in ["house", "house", "farm", "house", "farm"] {
        click(
            &mut state,
            id,
            "project_order",
            &[("blueprint", string(blueprint))],
        );
    }
    let review = click(
        &mut state,
        id,
        "project_cancel_review",
        &[("pending_index", string("3"))],
    );
    let cached = confirmation_payload(&review, "krasnokamen:settlement/project_cancel_pending");
    let first_seq = state.settlements.get(id).unwrap().orders[2].seq;
    assert_eq!(
        text(field(&cached, "pending_seq").unwrap()),
        first_seq.to_string()
    );
    for _ in 0..2 {
        super::super::construction::cancel_pending(&mut state, id).unwrap();
    }
    let orders = state.settlements.get(id).unwrap().orders.clone();
    assert_eq!(orders[2].blueprint, "farm");
    assert_ne!(orders[2].seq, first_seq);
    let refused = last_dialog(&run(
        &mut state,
        &[PlayerInput::DialogClick {
            connection: CONN,
            id: "krasnokamen:settlement/project_cancel_pending".into(),
            payload: Some(cached),
        }],
    ));
    assert!(refused.body.contains("changed"), "{}", refused.body);
    assert_eq!(state.settlements.get(id).unwrap().orders, orders);
}

#[test]
fn checking_here_keeps_the_dialog_open_without_corner_marking_chat() {
    let mut state = joined(0);
    let id = town(&mut state, PLAYER);
    workshop_room(&mut state);
    for y in [201.0, 201.5, 201.5625] {
        stand_inside(&mut state, [5.5, y, 4.5]);
        let changes = click(&mut state, id, "certify_check", &certify_form("farmer"));
        assert!(chat(&changes).is_empty());
        assert_eq!(last_dialog(&changes).inputs, ["kind"]);
    }
}

#[test]
fn recipe_funded_pending_order_has_no_physical_shortage_to_present() {
    let mut state = joined(0);
    let id = town(&mut state, PLAYER);
    prep_projects_site(&mut state, id);
    let raw = [
        ("minecraft:oak_log", 64),
        ("minecraft:oak_log", 64),
        ("minecraft:oak_log", 64),
        ("minecraft:oak_log", 43),
        ("minecraft:coal", 24),
        ("minecraft:cobblestone", 64),
        ("minecraft:cobblestone", 38),
    ]
    .map(|(name, count)| {
        mc_data::ItemStack::new(
            state
                .registry
                .items
                .id_of(&Identifier::parse(name).unwrap())
                .unwrap(),
            count,
        )
    });
    let chest = &mut state.block_entities.get_mut(&(1, 201, 1)).unwrap().slots;
    chest.fill(mc_data::ItemStack::EMPTY);
    chest[..raw.len()].clone_from_slice(&raw);
    super::super::construction::request_build(&mut state, id, "storage").unwrap();
    assert!(super::super::construction::pending_missing(&state, id, 0).is_empty());
    assert!(super::super::construction::waiting(&state, id).is_empty());
    assert_eq!(&state.block_entities[&(1, 201, 1)].slots[..raw.len()], &raw);
}

#[test]
fn new_blueprint_review_does_not_include_another_pending_orders_bill() {
    let mut state = joined(0);
    let id = town(&mut state, PLAYER);
    prep_projects_site(&mut state, id);
    super::super::construction::request_build(&mut state, id, "house").unwrap();
    assert!(!super::super::construction::pending_missing(&state, id, 0).is_empty());
    let changes = click(
        &mut state,
        id,
        "project_order_review",
        &[("blueprint", string("farm"))],
    );
    let dialog = changes
        .iter()
        .find_map(|change| match change {
            PlayerChange::ShowDialog { dialog } => Some(dialog),
            _ => None,
        })
        .unwrap();
    assert!(list(field(dialog, "body")).len() <= 2);
    assert!(last_dialog(&changes).has("project_order"));
    assert_eq!(
        super::super::construction::orders(state.settlements.get(id).unwrap()).count(),
        1
    );
}

#[test]
fn accepted_order_keeps_actions_above_the_long_material_bill() {
    let mut state = joined(0);
    let id = town(&mut state, PLAYER);
    prep_projects_site(&mut state, id);
    set_locale(&mut state, "ru_ru");
    let changes = click(
        &mut state,
        id,
        "project_order",
        &[("blueprint", string("house"))],
    );
    let dialog = changes
        .iter()
        .find_map(|change| match change {
            PlayerChange::ShowDialog { dialog } => Some(dialog),
            _ => None,
        })
        .unwrap();
    assert!(list(field(dialog, "body")).len() <= 3);
    let receipt = last_dialog(&changes);
    assert!(receipt.has("storage") && receipt.has("project_status_details") && receipt.has("back"));
    let missing = super::super::construction::pending_missing(&state, id, 0);
    assert!(!missing.is_empty());
    assert_eq!(field(dialog, "columns"), Some(&Tag::Int(3)));
    let body = list(field(dialog, "body"));
    assert_eq!(field(&body[1], "width"), Some(&Tag::Int(408)));
    let summary = field(&body[1], "contents").unwrap();
    let items = list(field(summary, "extra"));
    for ((_, count), item) in missing.iter().take(3).zip(items) {
        assert!(field(item, "translate").is_some());
        assert!(text(item).contains(&format!("×{count}")));
    }
    let worst = [
        (
            "minecraft:waxed_oxidized_cut_copper_stairs".to_owned(),
            1234,
        ),
        ("minecraft:waxed_weathered_cut_copper_slab".to_owned(), 2345),
        ("minecraft:waxed_exposed_cut_copper_stairs".to_owned(), 3456),
        ("minecraft:stone".to_owned(), 4567),
    ];
    let ctx = Ctx {
        id,
        manage: true,
        lang: Lang::Ru,
    };
    let summary = compact_material_text(&state, &ctx, &worst);
    let items = list(field(&summary, "extra"));
    assert_eq!(items.len(), 4);
    for ((name, count), item) in worst.iter().take(3).zip(items) {
        assert_eq!(
            field(item, "translate"),
            Some(&string(&format!("block.{}", name.replace(':', "."))))
        );
        assert!(text(item).contains(&format!("×{count}")));
    }
    assert_eq!(text(&items[3]), "и ещё 1 вид");
    assert_eq!(text(&summary).lines().count(), 5);
}

#[test]
fn certification_checklist_shows_passes_failures_counts_and_repairs_in_russian() {
    let mut state = joined(0);
    let id = town(&mut state, PLAYER);
    set_locale(&mut state, "ru_ru");
    super::building_discovery::tests::room(&mut state, [3, 3], [7, 7], false);
    stand_inside(&mut state, [4.5, 201.0, 4.5]);
    let bounds = building_discovery::find(&state, [4, 201, 4]).unwrap();
    let requirements = buildings::assess(&state, BuildingKind::House, 1, bounds)
        .unwrap()
        .requirements;
    let changes = click(&mut state, id, "certify_check", &certify_form("house"));
    let dialog = changes
        .iter()
        .find_map(|change| match change {
            PlayerChange::ShowDialog { dialog } => Some(dialog),
            _ => None,
        })
        .unwrap();
    let body = list(field(dialog, "body"));
    assert_eq!(body.len(), 1);
    assert_eq!(field(&body[0], "width"), Some(&Tag::Int(408)));
    let shown = shown(dialog);
    for requirement in &requirements {
        let (label, instruction) = ui_text::requirement(Lang::Ru, &requirement.description);
        let complete = requirement.found >= requirement.required;
        let line = format!(
            "{} {label} {}/{}",
            if complete { "✔" } else { "✘" },
            requirement.found,
            requirement.required
        );
        assert!(shown.body.contains(&line), "{}", shown.body);
        assert_eq!(
            shown.body.contains(instruction),
            !complete,
            "{}",
            shown.body
        );
    }
    assert_eq!(shown.inputs, ["kind"]);
    assert!(shown.has("certify_check") && shown.has("back"));
    assert!(!shown.has("certify_do"));
    assert!(state.settlements.get(id).unwrap().buildings.is_empty());
}

#[test]
fn certification_all_eight_requirements_and_repairs_fit_the_dialog_budget() {
    let mut state = joined(0);
    let id = town(&mut state, PLAYER);
    set_locale(&mut state, "ru_ru");
    let ctx = Ctx {
        id,
        manage: true,
        lang: Lang::Ru,
    };
    let requirements = [
        "footprint",
        "height",
        "beds",
        "roof",
        "enclosure",
        "entrance",
        "workstations",
        "containers",
    ]
    .into_iter()
    .map(|code| buildings::Requirement {
        description: code.to_owned(),
        found: 0,
        required: 9,
    })
    .collect::<Vec<_>>();
    certify_screen(
        &mut state,
        CONN,
        &ctx,
        BuildingKind::House,
        "",
        &requirements,
    );
    let changes = run(&mut state, &[]);
    let dialog = changes
        .iter()
        .find_map(|change| match change {
            PlayerChange::ShowDialog { dialog } => Some(dialog),
            _ => None,
        })
        .unwrap();
    let body = list(field(dialog, "body"));
    assert_eq!(body.len(), 1);
    assert_eq!(field(&body[0], "width"), Some(&Tag::Int(408)));
    let shown = shown(dialog);
    for requirement in &requirements {
        let (label, instruction) = ui_text::requirement(Lang::Ru, &requirement.description);
        assert!(
            shown
                .body
                .contains(&format!("✘ {label} 0/9 — {instruction}"))
        );
    }
    // Default-font conservative bound, preserving explicit checklist newlines.
    let lines: usize = shown
        .body
        .lines()
        .map(|line| {
            let mut lines = 1;
            let mut used = 0;
            for word in line.split_whitespace() {
                let width = word.chars().count() * 8;
                assert!(width <= 408);
                if used != 0 && used + 8 + width > 408 {
                    lines += 1;
                    used = width;
                } else {
                    used += usize::from(used != 0) * 8 + width;
                }
            }
            lines
        })
        .sum();
    // 9 px per line, 40 input + 20 actions + 28 title/margins, in ~240 GUI px.
    assert!(lines * 9 + 88 <= 240, "{lines} lines: {}", shown.body);
    assert_eq!(shown.inputs, ["kind"]);
    assert_eq!(field(dialog, "columns"), Some(&Tag::Int(2)));
    assert!(shown.has("certify_check") && shown.has("back"));
    assert!(!shown.has("certify_do"));
}

#[test]
fn stage_two_certification_dialog_rows_fit_720p_at_gui_scale_three() {
    fn assert_row_fits(changes: &[PlayerChange], screen: &str) {
        let dialog = changes
            .iter()
            .find_map(|change| match change {
                PlayerChange::ShowDialog { dialog } => Some(dialog),
                _ => None,
            })
            .expect("stage-two dialog was presented");
        let buttons = list(field(dialog, "actions"))
            .iter()
            .chain(
                ["yes", "no", "action"]
                    .into_iter()
                    .filter_map(|key| field(dialog, key)),
            )
            .collect::<Vec<_>>();
        assert!(!buttons.is_empty(), "{screen}");
        let columns = match field(dialog, "columns") {
            Some(Tag::Int(columns)) => usize::try_from(*columns).unwrap(),
            None => buttons.len(),
            other => panic!("{screen}: invalid columns {other:?}"),
        }
        .min(buttons.len());
        assert!(columns > 0, "{screen}");
        let width = buttons
            .iter()
            .map(|button| match field(button, "width") {
                Some(Tag::Int(width)) => usize::try_from(*width).unwrap(),
                other => panic!("{screen}: missing button width {other:?}"),
            })
            .max()
            .unwrap();
        // Reserve a conservative 16 GUI px per inter-column gap.
        let row_width = columns * width + (columns - 1) * 16;
        assert!(
            row_width <= 427,
            "{screen}: {columns} columns × {width} + gaps = {row_width} > 427"
        );
    }

    let mut state = joined(0);
    let id = town(&mut state, PLAYER);
    set_locale(&mut state, "ru_ru");
    assert_row_fits(&click(&mut state, id, "certify", &[]), "initial");
    assert_row_fits(
        &click(&mut state, id, "certify_check", &certify_form("castle")),
        "invalid type",
    );
    stand_inside(&mut state, [9.5, 201.0, 9.5]);
    assert_row_fits(
        &click(&mut state, id, "certify_check", &certify_form("house")),
        "discovery refusal",
    );
    super::building_discovery::tests::room(&mut state, [3, 3], [7, 7], true);
    stand_inside(&mut state, [4.5, 201.0, 4.5]);
    let missing = click(&mut state, id, "certify_check", &certify_form("house"));
    assert!(!last_dialog(&missing).has("certify_do"));
    assert_row_fits(&missing, "missing requirements");
    crate::settlements::allocator::tests::bed(&mut state, 5, 5);
    state.world.fold_overlay();
    let ready = click(&mut state, id, "certify_check", &certify_form("house"));
    let shown = last_dialog(&ready);
    assert!(shown.has("certify_do") && shown.has("certify_check") && shown.has("back"));
    assert_eq!(shown.actions.len(), 3);
    assert_row_fits(&ready, "all requirements passed");
    let certified = click(&mut state, id, "certify_do", &certify_form("house"));
    assert_eq!(last_dialog(&certified).actions.len(), 3);
    assert_row_fits(&certified, "certified next steps");
    let building = *state
        .settlements
        .get(id)
        .unwrap()
        .buildings
        .keys()
        .next()
        .unwrap();
    assert_row_fits(
        &click(&mut state, id, "certify_check", &certify_form("house")),
        "existing certificate recheck",
    );
    assert_row_fits(
        &click(
            &mut state,
            id,
            "certificate_review",
            &[("b", string(&building.0.to_string()))],
        ),
        "certificate level review",
    );
    assert_row_fits(
        &click(
            &mut state,
            id,
            "upgrade",
            &[
                ("b", string(&building.0.to_string())),
                ("level", string("1")),
            ],
        ),
        "certificate upgrade result",
    );
}

#[test]
fn every_registered_blueprint_has_explicit_russian_and_english_names() {
    let state = test_state();
    let blueprints = super::super::blueprints::all(&state.registry);
    assert!(!blueprints.is_empty());
    for lang in [Lang::Ru, Lang::En] {
        let ctx = Ctx {
            id: SettlementId(0),
            manage: false,
            lang,
        };
        let unknown = blueprint_label(&ctx, "unregistered_blueprint");
        for blueprint in blueprints {
            let label = blueprint_label(&ctx, &blueprint.id);
            assert!(!label.trim().is_empty(), "{lang:?}: {}", blueprint.id);
            assert_ne!(label, blueprint.id, "{lang:?}: raw blueprint id");
            assert_ne!(
                label, unknown,
                "{lang:?}: {} has no explicit display name",
                blueprint.id
            );
        }
    }
}

#[test]
fn unknown_blueprint_names_never_expose_raw_identifiers() {
    for lang in [Lang::Ru, Lang::En] {
        let ctx = Ctx {
            id: SettlementId(0),
            manage: false,
            lang,
        };
        let first = blueprint_label(&ctx, "unregistered_blueprint_one");
        let second = blueprint_label(&ctx, "unregistered_blueprint_two");
        assert!(!first.trim().is_empty());
        assert_eq!(first, second, "{lang:?}: one localized unknown-name policy");
        assert!(!first.contains("unregistered_blueprint_one"));
        assert!(!second.contains("unregistered_blueprint_two"));
    }
}

#[path = "ui_project_selection_tests.rs"]
mod project_selection;

#[path = "production_reach_tests.rs"]
mod shop_reach;

#[path = "autocraft_order_tests.rs"]
mod autocraft_order;
