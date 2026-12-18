use super::*;
use crate::boundary::{PlayerChange, PlayerInput};
use crate::settlements::allocator::tests::test_state;
use crate::settlements::buildings::Building;
use crate::settlements::ui_text::Lang;
use crate::tick::run_tick;
use mc_script::ScriptWorldBounds;

const CONN: ConnectionId = ConnectionId(7);
const ANCHOR: [i32; 3] = [8, 201, 8];
const HOUSE: u32 = 0xE3C08D;

/// One joined player who owns `oak` (radius 48) but stands far outside it.
fn town() -> (TickState, SettlementId) {
    let mut state = test_state();
    run_tick(
        &mut state,
        &[PlayerInput::Join {
            connection: CONN,
            uuid: uuid::Uuid::nil(),
            name: "Mayor".into(),
            permission_level: 0,
        }],
    );
    let id = state
        .settlements
        .create(
            &mut state.settlement_sequence,
            "oak".into(),
            uuid::Uuid::nil().to_string(),
            ANCHOR,
            48,
        )
        .unwrap();
    stand(&mut state, [1000, 201, 1000]);
    (state, id)
}

fn stand(state: &mut TickState, at: [i32; 3]) {
    let entity = state.connections.entity_of(CONN).unwrap();
    let slot = state.entities.slot_of(entity).unwrap();
    state
        .entities
        .set_pos(slot, at.map(|value| f64::from(value) + 0.5));
}

fn ctx(id: SettlementId) -> Ctx {
    Ctx {
        id,
        manage: true,
        lang: Lang::En,
    }
}

fn render(state: &TickState, id: SettlementId) -> Grid {
    let viewer = player_pos(state, CONN);
    grid(&ctx(id), state, state.settlements.get(id).unwrap(), viewer)
}

fn add(
    state: &mut TickState,
    id: SettlementId,
    kind: BuildingKind,
    min: [i32; 3],
    max: [i32; 3],
) -> BuildingId {
    let record = state.settlements.get_mut(id).unwrap();
    record.building_sequence += 1;
    let building = BuildingId((id.0 << 32) | record.building_sequence);
    record.buildings.insert(
        building,
        Building {
            id: building,
            settlement: id,
            kind,
            level: 1,
            bounds: ScriptWorldBounds::new(min, max).unwrap(),
            work_points: Vec::new(),
            revision: 1,
            natural_zone: false,
        },
    );
    building
}

/// The cell holding block column (x, z), per the documented origin.
fn at(grid: &Grid, x: i32, z: i32) -> &Cell {
    let half = (SIZE / 2) as i32;
    let origin = [ANCHOR[0], ANCHOR[2]].map(|centre| centre - half * grid.scale - grid.scale / 2);
    let column = usize::try_from((x - origin[0]).div_euclid(grid.scale)).unwrap();
    let row = usize::try_from((z - origin[1]).div_euclid(grid.scale)).unwrap();
    assert!(column < SIZE && row < SIZE, "({x}, {z}) is off the map");
    &grid.cells[row * SIZE + column]
}

fn field<'a>(tag: &'a Tag, key: &str) -> Option<&'a Tag> {
    match tag {
        Tag::Compound(entries) => entries.iter().find(|(name, _)| name == key).map(|(_, v)| v),
        _ => None,
    }
}

fn elements(tag: Option<&Tag>) -> &[Tag] {
    match tag {
        Some(Tag::List(list)) => &list.elements,
        _ => &[],
    }
}

fn string(tag: Option<&Tag>) -> &str {
    match tag {
        Some(Tag::String(value)) => value,
        _ => "",
    }
}

/// Plain text of a component: its `text` then every `extra` child, in order.
fn plain(tag: &Tag) -> String {
    if let Tag::String(value) = tag {
        return value.clone();
    }
    let mut out = string(field(tag, "text")).to_owned();
    for child in elements(field(tag, "extra")) {
        out.push_str(&plain(child));
    }
    out
}

fn last_dialog(changes: &[PlayerChange]) -> Tag {
    changes
        .iter()
        .rev()
        .find_map(|change| match change {
            PlayerChange::ShowDialog { dialog } => Some(dialog.clone()),
            _ => None,
        })
        .expect("a dialog was shown")
}

fn run(state: &mut TickState, input: PlayerInput) -> Tag {
    let (_, outbox, _) = run_tick(state, &[input]);
    let changes: Vec<PlayerChange> = outbox
        .into_iter()
        .filter(|(connection, _)| *connection == CONN)
        .flat_map(|(_, changes)| changes)
        .collect();
    last_dialog(&changes)
}

fn command(state: &mut TickState, line: &str) -> Tag {
    run(
        state,
        PlayerInput::Command {
            connection: CONN,
            command: line.into(),
            permission_level: 0,
        },
    )
}

fn click(state: &mut TickState, id: SettlementId, action: &str) -> Tag {
    run(
        state,
        PlayerInput::DialogClick {
            connection: CONN,
            id: format!("krasnokamen:settlement/{action}"),
            payload: Some(Tag::Compound(vec![(
                "s".to_owned(),
                Tag::String(id.0.to_string()),
            )])),
        },
    )
}

fn actions(dialog: &Tag) -> Vec<String> {
    elements(field(dialog, "actions"))
        .iter()
        .map(|button| string(field(button, "action").and_then(|a| field(a, "id"))).to_owned())
        .collect()
}

/// The map paragraph's runs (one compound per stretch of equal cells).
fn runs(dialog: &Tag) -> &[Tag] {
    let body = elements(field(dialog, "body"));
    elements(field(field(&body[0], "contents").unwrap(), "extra"))
}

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
fn empty_village_shows_the_territory_disk_on_square_cells() {
    let (mut state, id) = town();
    let grid = render(&state, id);
    // 97 blocks across into 13 cells.
    assert_eq!(grid.scale, 8);
    assert_eq!(grid.cells.len(), SIZE * SIZE);
    assert_eq!(at(&grid, 8, 8).color, TERRITORY);
    assert_eq!(at(&grid, 8 + 45, 8).color, TERRITORY);
    for (x, z) in [(-43, -43), (-43, 58), (58, -43), (58, 58)] {
        assert_eq!(at(&grid, x, z).color, OUTSIDE, "corner ({x}, {z})");
    }
    assert!(grid.cells.iter().all(|cell| cell.click.is_empty()));
    assert_eq!(
        grid.legend,
        vec![(TERRITORY, "Territory, radius 48".to_owned())]
    );

    let dialog = command(&mut state, "settlement menu map");
    assert_eq!(string(field(&dialog, "title")), "Map · N↑ · 1:8 · 8,8");
    let body = elements(field(&dialog, "body"));
    let map = plain(field(&body[0], "contents").unwrap());
    let rows: Vec<&str> = map.split('\n').collect();
    assert_eq!(rows.len(), SIZE);
    assert!(
        rows.iter()
            .all(|row| row.chars().count() == SIZE && row.chars().all(|c| c == GLYPH))
    );
    assert_eq!(actions(&dialog).len(), 12);
    assert!(actions(&dialog).contains(&"krasnokamen:settlement/map_legend".to_owned()));
    assert!(actions(&dialog).contains(&"krasnokamen:settlement/back".to_owned()));
    assert!(
        field(&dialog, "exit_action").is_none(),
        "the navigation already contains Back; a second exit row clips it at 720p/scale 3"
    );
    // Bounds make every cell independently clickable, including empty land.
    assert_eq!(runs(&dialog).len(), SIZE * SIZE + SIZE - 1);
    assert!(runs(&dialog).iter().all(|run| plain(run) == "\n"
        || (field(run, "hover_event").is_some() && field(run, "click_event").is_some())));
    let legend = click(&mut state, id, "map_legend");
    let legend = plain(field(&elements(field(&legend, "body"))[0], "contents").unwrap());
    assert!(legend.contains("Territory, radius 48"), "{legend}");
    assert!(legend.contains("1 cell = 8×8 blocks"), "{legend}");
    assert!(legend.contains("No buildings yet."), "{legend}");
    let main = command(&mut state, "settlement menu main");
    assert!(actions(&main).len() <= 5);
    assert!(actions(&main).contains(&"krasnokamen:settlement/dashboard".to_owned()));
    state.settlements.get_mut(id).unwrap().owner = None;
    // Reads stay open on an unclaimed village.
    let map = click(&mut state, id, "map");
    assert_eq!(string(field(&map, "title")), "Map · N↑ · 1:8 · 8,8");
}

#[test]
fn buildings_sit_on_their_footprint_cells_with_hover_and_click() {
    let (mut state, id) = town();
    let house = add(
        &mut state,
        id,
        BuildingKind::House,
        [20, 201, 20],
        [24, 205, 24],
    );
    let grid = render(&state, id);
    for (x, z) in [(20, 20), (24, 24), (20, 24), (24, 20)] {
        let cell = at(&grid, x, z);
        assert_eq!(cell.color, HOUSE);
        assert_eq!(cell.hover, "House #1 L1\n20 201 20 .. 24 205 24");
        assert_eq!(cell.click, vec![Click::Building(house)]);
    }
    assert_eq!(at(&grid, 14, 14).color, TERRITORY);
    assert_eq!(at(&grid, 30, 20).color, TERRITORY);
    assert!(grid.legend.contains(&(HOUSE, "House 1".to_owned())));
    assert_eq!(grid.buildings, 1);

    // The wire run is clickable: `buildings` with the settlement and building ids.
    let dialog = command(&mut state, "settlement menu map");
    let run = runs(&dialog)
        .iter()
        .find(|run| string(field(run, "color")) == "#E3C08D")
        .expect("a house run");
    let event = field(run, "click_event").unwrap();
    assert_eq!(string(field(event, "action")), "custom");
    assert_eq!(
        string(field(event, "id")),
        "krasnokamen:settlement/map_pick"
    );
    let payload = field(event, "payload").unwrap();
    assert_eq!(string(field(payload, "s")), id.0.to_string());
    assert_eq!(string(field(payload, "bids")), house.0.to_string());
    assert_eq!(string(field(payload, "ms")), "8");
    assert_eq!(string(field(payload, "mx")), "8");
}

/// The breaker saw «Строительство» reduced to a moving substring in a 60-px slot
/// at 1280x720, GUI scale 2: vanilla keeps a 2-pixel margin per side of a button
/// label and scrolls text wider than the slot, so every action slot must fit its
/// own label (see `label_width`).
#[test]
fn every_map_action_slot_fits_its_label() {
    for (locale, projects) in [("en_us", "Construction"), ("ru_ru", "Строительство")] {
        let (mut state, _id) = town();
        set_locale(&mut state, locale);
        let dialog = command(&mut state, "settlement menu map");
        let buttons = elements(field(&dialog, "actions"));
        assert_eq!(buttons.len(), 12, "{locale}");
        let mut construction = None;
        for button in buttons {
            let label = plain(field(button, "label").unwrap());
            let width = match field(button, "width") {
                Some(Tag::Int(width)) => u32::try_from(*width).unwrap(),
                other => panic!("{locale}: {label:?} has no width: {other:?}"),
            };
            assert!(
                label_width(&label) <= width,
                "{locale}: {label:?} is wider than its {width}-px slot"
            );
            if label == projects {
                construction = Some(width);
            }
        }
        assert_eq!(
            construction,
            Some(label_width(projects).max(60)),
            "{locale}"
        );
    }
}

#[test]
fn refresh_redraws_live_state_and_tracks_the_viewer() {
    let (mut state, id) = town();
    let before = command(&mut state, "settlement menu map");
    assert!(
        runs(&before)
            .iter()
            .all(|run| string(field(run, "color")) != "#E3C08D")
    );
    add(
        &mut state,
        id,
        BuildingKind::House,
        [-20, 200, -20],
        [-16, 204, -16],
    );
    stand(&mut state, ANCHOR);
    let after = click(&mut state, id, "map");
    assert!(
        runs(&after)
            .iter()
            .any(|run| string(field(run, "color")) == "#E3C08D")
    );
    let grid = render(&state, id);
    let you = at(&grid, 8, 8);
    assert_eq!(you.color, YOU);
    assert_eq!(you.hover, "You are here: 8 8\nTerritory, radius 48");
    assert!(grid.legend.contains(&(YOU, "You".to_owned())));
    // Off the map: no marker and no legend entry.
    stand(&mut state, [1000, 201, 1000]);
    let grid = render(&state, id);
    assert!(grid.cells.iter().all(|cell| cell.color != YOU));
    assert!(!grid.legend.iter().any(|(color, _)| *color == YOU));
}

#[test]
fn a_paid_farm_with_a_missing_floor_is_still_a_blocked_site_on_the_map() {
    let (state, id, _, _) = crate::settlements::construction::floor_tests::paid_farm_over_water();
    let map = render(&state, id);
    let site = at(&map, 7, 8);
    assert_eq!(site.color, PAUSED_SITE, "{}", site.hover);
    assert!(
        site.hover.contains("Floor missing: 7 200 8"),
        "{}",
        site.hover
    );
}

/// The site is the box the active project reserved in the structure ledger
/// (buildings, roads and lamp posts alike): here the storage the planner put
/// on the first street lot, turned to face the avenue.
#[test]
fn construction_site_covers_its_reserved_rotated_footprint() {
    use crate::settlements::construction::tests::{fixture, fund, open_plan};
    let (mut state, id, _) = fixture();
    open_plan(&mut state);
    fund(&mut state, "storage", 1);
    crate::settlements::construction::tests::request_started(&mut state, id, "storage");
    let project = state.settlements.get(id).unwrap().projects[0].clone();
    assert_eq!((project.origin, project.rotation), ([11, 200, 13], 1));
    let grid = grid(&ctx(id), &state, state.settlements.get(id).unwrap(), None);
    // Storage is 9 wide and 5 deep; turned once it covers x 11..15, z 13..21.
    for (x, z) in [(11, 13), (15, 21)] {
        let cell = at(&grid, x, z);
        assert_eq!(cell.color, SITE);
        assert!(
            cell.hover.contains("Construction: Storage L1\n11 "),
            "{}",
            cell.hover
        );
        assert!(
            cell.hover.contains(" 13 .. 15 ") && cell.hover.ends_with(" 21"),
            "{}",
            cell.hover
        );
        assert_eq!(cell.click, vec![Click::Site(project.structure.clone())]);
    }
    assert!(
        grid.legend
            .iter()
            .any(|(color, label)| *color == SITE && label.contains("Storage L1"))
    );
    let map = cells_component(&grid, id);
    let site = elements(field(&map, "extra"))
        .iter()
        .find(|run| string(field(run, "color")) == "#FF8800")
        .expect("a site run");
    assert_eq!(
        string(field(field(site, "click_event").unwrap(), "id")),
        "krasnokamen:settlement/map_pick"
    );
}

/// Street work the planner owes on the walk to a standing building is drawn
/// under the buildings, with a hover and no click; none without a building.
/// A lamp post wins the road cell it stands in (a point beside the road would
/// vanish into it).
#[test]
fn street_plan_work_is_drawn_under_buildings_without_clicks() {
    use crate::settlements::construction::tests::{fixture, open_plan};
    let (mut state, id, _) = fixture();
    open_plan(&mut state);
    let grass = crate::settlements::allocator::tests::block(&state, "minecraft:grass_block", &[]);
    for x in 7..=9 {
        for z in 13..=23 {
            state.world.set_block(x, 200, z, grass);
        }
    }
    state.world.fold_overlay();
    let view = |state: &TickState| grid(&ctx(id), state, state.settlements.get(id).unwrap(), None);
    let empty = view(&state);
    assert!(
        empty
            .cells
            .iter()
            .all(|cell| cell.color != PLANNED_ROAD && cell.color != PLANNED_LAMP)
    );
    add(
        &mut state,
        id,
        BuildingKind::House,
        [11, 200, 25],
        [15, 204, 30],
    );
    let grid = view(&state);
    // The road and its nearby lamp share this 8×8 cell; both appear in the hover.
    let road = at(&grid, 8, 13);
    assert_eq!(road.color, PLANNED_LAMP);
    assert!(
        road.hover
            .contains("Street plan: unpaved road\n7 200 13 .. 9 200 23"),
        "{}",
        road.hover
    );
    assert!(road.click.is_empty());
    let post = at(&grid, 10, 19);
    assert_eq!(post.color, PLANNED_LAMP, "{}", post.hover);
    assert!(post.click.is_empty());
    let lamp = at(&grid, 10, 28);
    assert!(
        lamp.hover
            .contains("Street plan: lamp post site\n10 201 28"),
        "{}",
        lamp.hover
    );
    assert_eq!(at(&grid, 13, 27).color, HOUSE, "the house wins its cells");
    assert!(
        grid.legend
            .contains(&(PLANNED_ROAD, "Road (planned)".to_owned()))
    );
    assert!(
        grid.legend
            .contains(&(PLANNED_LAMP, "Lamp (planned)".to_owned()))
    );
}

/// A finished road (dirt path columns on the street plan) is drawn with its own
/// colour, hover and legend entry, with or without buildings, and is no click target.
#[test]
fn paved_road_is_drawn_and_named_in_the_legend() {
    use crate::settlements::construction::tests::{fixture, open_plan};
    let (mut state, id, _) = fixture();
    open_plan(&mut state);
    let path = crate::settlements::allocator::tests::block(&state, "minecraft:dirt_path", &[]);
    for x in 7..=9 {
        for z in 13..=23 {
            state.world.set_block(x, 200, z, path);
        }
    }
    state.world.fold_overlay();
    let grid = grid(&ctx(id), &state, state.settlements.get(id).unwrap(), None);
    let road = at(&grid, 8, 15);
    assert_eq!(road.color, PAVED_ROAD);
    assert_eq!(road.hover, "Paved road\n7 200 13 .. 9 200 23");
    assert!(road.click.is_empty());
    assert!(
        grid.legend
            .contains(&(PAVED_ROAD, "Road (paved)".to_owned()))
    );
    assert!(grid.legend.iter().all(|(color, _)| *color != PLANNED_ROAD));
}

/// Every stable palette swatch remains distinguishable, including a paused site.
/// The separate legend names all native building kinds in English and Russian.
#[test]
fn legend_names_every_colour_in_the_lines_that_fit_under_the_map() {
    let mut colours = vec![
        OUTSIDE,
        TERRITORY,
        SITE,
        PAUSED_SITE,
        YOU,
        PAVED_ROAD,
        PLANNED_ROAD,
        PLANNED_LAMP,
    ];
    let names = [
        "house",
        "storage",
        "armorer",
        "mason",
        "mine",
        "lumber_camp",
        "barracks",
        "wall",
        "tower",
        "gate",
    ];
    for name in names {
        colours.push(style(BuildingKind::parse(name).unwrap()).0);
    }
    colours.sort_unstable();
    colours.dedup();
    assert_eq!(
        colours.len(),
        8 + 9,
        "one colour per kind (workshops share one)"
    );
    for (index, a) in colours.iter().enumerate() {
        for b in &colours[index + 1..] {
            let distance: u32 = [16, 8, 0]
                .into_iter()
                .map(|shift| ((a >> shift) & 0xFF).abs_diff((b >> shift) & 0xFF))
                .sum();
            assert!(distance >= 80, "{a:06X} and {b:06X} are too close");
        }
    }

    let (mut state, id) = town();
    for (index, name) in names.into_iter().enumerate() {
        let at = -20 + 4 * index as i32;
        add(
            &mut state,
            id,
            BuildingKind::parse(name).unwrap(),
            [at, 201, 0],
            [at + 3, 205, 3],
        );
    }
    stand(&mut state, ANCHOR);
    for lang in [Lang::En, Lang::Ru] {
        let ctx = Ctx {
            id,
            manage: true,
            lang,
        };
        let record = state.settlements.get(id).unwrap();
        let mut grid = grid(&ctx, &state, record, player_pos(&state, CONN));
        for (colour, key) in [
            (SITE, Key::Projects),
            (PAVED_ROAD, Key::MapPavedRoads),
            (PLANNED_ROAD, Key::MapUnpavedRoads),
            (PLANNED_LAMP, Key::MapLampSites),
        ] {
            if !grid.legend.iter().any(|(existing, _)| *existing == colour) {
                grid.legend.push((colour, ctx.t(key).to_owned()));
            }
        }
        assert_eq!(grid.legend.len(), 15, "{:?}", grid.legend);
        let text = plain(&legend_component(&ctx, &grid));
        let lines: Vec<&str> = text.split('\n').collect();
        assert!(lines.len() < grid.legend.len(), "{lang:?}: {text}");
        let (scale, entries) = lines.split_last().unwrap();
        assert!(scale.contains("8×8"), "{text}");
        for line in entries {
            assert!(
                line.starts_with(GLYPH) && !line.ends_with(GLYPH),
                "{line:?}"
            );
            assert!(!line.ends_with(' '), "{line:?}");
        }
        assert_eq!(text.matches(GLYPH).count(), 15);
    }
}

#[test]
fn every_radius_fits_the_grid_around_the_anchor() {
    let (mut state, id) = town();
    for radius in 0..=MAX_RADIUS {
        state.settlements.get_mut(id).unwrap().radius = radius;
        let grid = render(&state, id);
        let r = radius as i32;
        // Smallest scale whose SIZE cells span the whole 2r+1 diameter.
        assert!(grid.scale * SIZE as i32 > 2 * r, "radius {radius}");
        assert!(grid.scale == 1 || (grid.scale - 1) * (SIZE as i32) < 2 * r + 1);
        for x in [ANCHOR[0] - r, ANCHOR[0] + r] {
            at(&grid, x, ANCHOR[2]);
            at(&grid, ANCHOR[0], x - ANCHOR[0] + ANCHOR[2]);
        }
        assert_eq!(at(&grid, ANCHOR[0], ANCHOR[2]).color, TERRITORY);
    }
}

#[test]
fn russian_client_gets_russian_map_text() {
    let (state, id) = town();
    let record = state.settlements.get(id).unwrap();
    let ru = Ctx {
        id,
        manage: true,
        lang: Lang::Ru,
    };
    let grid = grid(&ru, &state, record, None);
    assert_eq!(grid.legend[0].1, "Территория, радиус 48");
    assert_eq!(ru.t(Key::Map), "Карта");
}

fn pick_payload(state: &mut TickState, payload: Tag) -> Tag {
    run(
        state,
        PlayerInput::DialogClick {
            connection: CONN,
            id: "krasnokamen:settlement/map_pick".to_owned(),
            payload: Some(payload),
        },
    )
}

#[test]
fn overlapping_cell_keeps_all_seventy_two_ids_and_refuses_replaced_features() {
    let (mut state, id) = town();
    let expected = (0..72)
        .map(|_| {
            add(
                &mut state,
                id,
                BuildingKind::House,
                [9, 201, 9],
                [10, 204, 10],
            )
        })
        .collect::<Vec<_>>();
    let map = render(&state, id);
    let cell = at(&map, 9, 9);
    assert_eq!(
        cell.click.len(),
        expected.len(),
        "hover limits never truncate authority"
    );
    let wire = cells_component(&map, id);
    let payload = elements(field(&wire, "extra"))
        .iter()
        .find_map(|run| {
            let payload = field(field(run, "click_event")?, "payload")?;
            (string(field(payload, "bids")).split(',').count() == expected.len())
                .then(|| payload.clone())
        })
        .expect("the actual rendered cell carries every stable building ID");
    assert_eq!(string(field(&payload, "bids")).split(',').count(), 72);
    let mut current = payload.clone();
    let mut seen = Vec::new();
    for index in 0..18 {
        let dialog = pick_payload(&mut state, current);
        assert_eq!(
            plain(field(&dialog, "title").unwrap()),
            format!("Map {}/18", index + 1)
        );
        let buttons = elements(field(&dialog, "actions"));
        let choices = buttons
            .iter()
            .filter_map(|button| {
                let action = field(button, "action")?;
                (string(field(action, "id")) == "krasnokamen:settlement/buildings").then(|| {
                    string(field(field(action, "additions").unwrap(), "b"))
                        .parse::<u64>()
                        .unwrap()
                })
            })
            .collect::<Vec<_>>();
        assert_eq!(choices.len(), 4);
        seen.extend(choices);
        // Selection body has only the world cell range; candidates live in the controls.
        assert!(elements(field(&dialog, "body")).len() <= 1);
        let next = buttons
            .iter()
            .find(|button| plain(field(button, "label").unwrap()) == "→");
        assert_eq!(next.is_some(), index + 1 < 18);
        current = next
            .map(|button| {
                field(field(button, "action").unwrap(), "additions")
                    .unwrap()
                    .clone()
            })
            .unwrap_or_else(|| payload.clone());
    }
    assert_eq!(seen, expected.iter().map(|id| id.0).collect::<Vec<_>>());
    for building in &expected {
        state
            .settlements
            .get_mut(id)
            .unwrap()
            .buildings
            .remove(building);
    }
    let replacement = add(
        &mut state,
        id,
        BuildingKind::House,
        [9, 201, 9],
        [10, 204, 10],
    );
    let stale = pick_payload(&mut state, payload);
    assert!(
        actions(&stale)
            .iter()
            .all(|action| action != "krasnokamen:settlement/buildings")
    );
    assert!(!format!("{stale:?}").contains(&format!("String(\"{}\")", replacement.0)));
    assert!(format!("{stale:?}").contains("no longer exists"));
}

#[test]
fn viewer_marker_does_not_hide_selection_and_radius_256_edges_survive_overview_and_zoom() {
    let (mut state, id) = town();
    state.settlements.get_mut(id).unwrap().radius = 256;
    let centre_building = add(
        &mut state,
        id,
        BuildingKind::House,
        [8, 201, 8],
        [10, 204, 10],
    );
    let west = add(
        &mut state,
        id,
        BuildingKind::Tower,
        [-247, 201, 8],
        [-242, 207, 10],
    );
    let east = add(
        &mut state,
        id,
        BuildingKind::Tower,
        [258, 201, 8],
        [263, 207, 10],
    );
    let record = state.settlements.get(id).unwrap();
    let overview = grid(&ctx(id), &state, record, Some(ANCHOR));
    assert_eq!(overview.scale, 40);
    let marker = overview
        .cells
        .iter()
        .find(|cell| cell.color == YOU)
        .unwrap();
    assert!(marker.click.contains(&Click::Building(centre_building)));
    for building in [west, east] {
        assert!(
            overview
                .cells
                .iter()
                .any(|cell| cell.click.contains(&Click::Building(building)))
        );
    }
    let zoomed = grid_at(&ctx(id), &state, record, Some(ANCHOR), [8, 8], 1);
    assert!(
        !zoomed
            .cells
            .iter()
            .any(|cell| cell.click.contains(&Click::Building(west)))
    );
    let panned = grid_at(&ctx(id), &state, record, None, [-245, 8], 1);
    assert!(
        panned
            .cells
            .iter()
            .any(|cell| cell.click.contains(&Click::Building(west)))
    );
    assert!(
        !panned
            .cells
            .iter()
            .any(|cell| cell.click.contains(&Click::Building(east)))
    );
    let wire = cells_component(&panned, id);
    for run in elements(field(&wire, "extra"))
        .iter()
        .filter(|run| field(run, "click_event").is_some())
    {
        let payload = field(field(run, "click_event").unwrap(), "payload").unwrap();
        assert_eq!(string(field(payload, "mx")), "-245");
        assert_eq!(string(field(payload, "mz")), "8");
        assert_eq!(string(field(payload, "ms")), "1");
        assert!(string(field(payload, "cell")).starts_with("X "));
    }
}

#[test]
fn empty_wrong_cell_does_not_open_a_nearby_building_or_start_work() {
    let (mut state, id) = town();
    add(
        &mut state,
        id,
        BuildingKind::House,
        [9, 201, 9],
        [10, 204, 10],
    );
    let map = render(&state, id);
    let wire = cells_component(&map, id);
    let payload = elements(field(&wire, "extra"))
        .iter()
        .find_map(|run| {
            let payload = field(field(run, "click_event")?, "payload")?;
            (string(field(payload, "bids")).is_empty()
                && string(field(payload, "sites")).is_empty()
                && string(field(payload, "streets")).is_empty())
            .then(|| payload.clone())
        })
        .expect("a genuinely empty rendered cell");
    let selected = pick_payload(&mut state, payload);
    assert!(actions(&selected).iter().all(|action| matches!(
        action.as_str(),
        "krasnokamen:settlement/map" | "krasnokamen:settlement/back"
    )));
    assert!(state.settlements.get(id).unwrap().projects.is_empty());
    assert!(state.settlements.get(id).unwrap().orders.is_empty());
}

#[test]
fn d8_every_site_survives_a_shared_map_cell_hover_legend_and_click_payload() {
    let (mut state, id) = crate::settlements::ui::tests::parallel_ui_fixture(8);
    let record = state.settlements.get(id).unwrap();
    let grid = grid(&ctx(id), &state, record, None);
    let cell = at(&grid, 12, 13);
    assert_eq!(cell.color, SITE);
    assert_eq!(cell.click.len(), 8);
    for project in &record.projects {
        assert!(cell.click.contains(&Click::Site(project.structure.clone())));
        assert!(
            cell.hover.contains(&corner_text(project.origin)),
            "{}",
            cell.hover
        );
        assert!(
            grid.legend
                .iter()
                .any(|(_, text)| text.contains(&corner_text(project.origin)))
        );
    }
    let wire = cells_component(&grid, id);
    let payload = elements(field(&wire, "extra"))
        .iter()
        .find_map(|run| {
            let payload = field(field(run, "click_event")?, "payload")?;
            (string(field(payload, "sites")).lines().count() == 8).then(|| payload.clone())
        })
        .expect("all stable structure handles are sent, not only the first site");
    let picked = pick_payload(&mut state, payload.clone());
    assert!(
        actions(&picked)
            .iter()
            .filter(|action| *action == "krasnokamen:settlement/project_selected")
            .count()
            >= 4
    );
    state.settlements.get_mut(id).unwrap().projects.remove(0);
    let stale = pick_payload(&mut state, payload);
    let text = format!("{stale:?}");
    assert!(text.contains("changed"), "{text}");
    assert!(
        actions(&stale)
            .iter()
            .any(|action| action == "krasnokamen:settlement/project_selected")
    );
}

#[test]
fn d8_map_keeps_navigation_compact_and_every_active_site_in_the_legend() {
    let (mut state, id) = crate::settlements::ui::tests::parallel_ui_fixture(8);
    let map = command(&mut state, "settlement menu map");
    let body = elements(field(&map, "body"));
    assert_eq!(body.len(), 1);
    assert_eq!(
        plain(field(&body[0], "contents").unwrap()).lines().count(),
        SIZE
    );
    assert!(
        actions(&map)
            .iter()
            .any(|action| action == "krasnokamen:settlement/back")
    );
    assert_eq!(field(&map, "columns"), Some(&Tag::Int(6)));
    assert_eq!(actions(&map).len(), 12);
    let legend = click(&mut state, id, "map_legend");
    let details = elements(field(&legend, "body"))
        .iter()
        .map(|paragraph| plain(field(paragraph, "contents").unwrap()))
        .collect::<Vec<_>>()
        .join("\n");
    for project in &state.settlements.get(id).unwrap().projects {
        assert!(details.contains(&corner_text(project.origin)), "{details}");
    }
}
