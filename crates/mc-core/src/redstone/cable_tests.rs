use super::*;
use crate::boundary::PlayerInput;
use crate::carrier_blocks_tests::use_on;
use crate::tick::run_tick;
use mc_data::item_components::{CustomItemDefinition, ItemFacts};
use mc_data::{Identifier, ItemStack};
use mc_domain::{ConnectionId, DigAction};
use mc_script::{ClientBundle, ClientContentKind, ClientLoader, ClientPermission};
use sha2::{Digest, Sha256};
use std::io::Write;

const BLUE: &str = "blue_glazed_terracotta";
const CABLE: &str = "industry:cable";

// Use the immutable, hash-verified schema-2 artifact, not a test-only wire id.
fn install(s: &mut TickState, item: &str, carrier: &str, enabled: Option<bool>) {
    let owner = item.split_once(':').unwrap().0;
    let carrier = format!("minecraft:{carrier}");
    let mut index = serde_json::json!({
        "schema": 2,
        "blocks": [{"id": item, "name": "Cable", "model": item, "carrier": carrier, "drop_item": item}],
        "items": [{"id": item, "name": "Cable", "base_item": carrier}],
    });
    if let Some(enabled) = enabled {
        index["blocks"][0]["redstone_conductor"] = enabled.into();
    }
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    zip.start_file(
        "krasnokamen-client.json",
        zip::write::SimpleFileOptions::default(),
    )
    .unwrap();
    zip.write_all(index.to_string().as_bytes()).unwrap();
    let bytes = zip.finish().unwrap().into_inner();
    let bundle = ClientBundle::new(
        owner,
        "client",
        "1",
        "client.zip",
        format!("{:x}", Sha256::digest(&bytes)),
        bytes.len() as u64,
        "client.zip".into(),
        Arc::from(bytes),
        vec![ClientLoader::Native],
        vec![ClientContentKind::Blocks, ClientContentKind::Items],
        vec![
            ClientPermission::RegisterBlocks,
            ClientPermission::RegisterItems,
        ],
    );
    let definition = CustomItemDefinition {
        id: Identifier::parse(item).unwrap(),
        carrier: Identifier::parse(carrier).unwrap(),
        name: "Cable".into(),
        crafting_ingredient: None,
        facts: ItemFacts {
            max_stack_size: Some(64),
            ..ItemFacts::default()
        },
    };
    mc_loader::LoaderManifest::from_script_bundles(std::slice::from_ref(&bundle))
        .unwrap()
        .validate_custom_items([&definition], |_| false)
        .unwrap();
    let registry = Arc::make_mut(&mut s.registry);
    registry.item_facts = std::mem::take(&mut registry.item_facts)
        .with_custom_items([definition], &registry.items)
        .unwrap();
    let declaration = mc_loader::declared_carrier_block(&bundle).unwrap().unwrap();
    registry.carrier_blocks = mc_carrier_blocks::CarrierBlocks::admit(
        &[declaration],
        &registry.blocks,
        &registry.item_facts,
    )
    .unwrap();
}

fn change_source(s: &mut TickState, pos: BlockPos, on: bool) {
    let block = if on { "redstone_block" } else { "air" };
    let write = pending_write(s, pos.x, pos.y, pos.z, block, &[]);
    run(s, &mut vec![write], &mut Vec::new());
    s.world.fold_overlay();
    s.tick += 1;
}

#[test]
fn survival_places_switches_and_breaks_the_middle_cable_through_player_input() {
    use crate::farming_tests::{Y, setup};

    let (mut s, player) = setup();
    install(&mut s, CABLE, BLUE, Some(true));
    run_tick(&mut s, &[]);
    let y = Y + 1;
    let lever = place(&mut s, 1, y, 0, "lever", &[("face", "floor")]);
    let lamp = place(&mut s, 4, y, 1, "redstone_lamp", &[]);
    let item = Identifier::parse(CABLE).unwrap();
    let mut stack =
        mc_inventory::custom_stack(&s.registry.item_facts, &s.registry.items, &item).unwrap();
    stack.count = 3;
    s.players.get_mut(&player).unwrap().inventory.slots[0] = stack;
    for x in 1..=3 {
        use_on(&mut s, x, Y, 1, 1);
        let placed = s.world.block_at(x, y, 1).unwrap();
        assert_eq!(s.registry.carrier_block_id(placed), Some(&item), "x={x}");
    }
    assert!(s.players[&player].inventory.slots[0].is_empty());
    assert_eq!(value(&s, lamp, "lit"), "false");
    for switched in ["true", "false", "true"] {
        use_on(&mut s, lever.x, lever.y, lever.z, 1);
        for _ in 0..8 {
            run_tick(&mut s, &[]);
        }
        assert_eq!(value(&s, lever, "powered"), switched);
        assert_eq!(value(&s, lamp, "lit"), switched);
    }
    let middle = BlockPos { x: 2, y, z: 1 };
    let tool = s
        .registry
        .items
        .id_of(&Identifier::parse("minecraft:iron_pickaxe").unwrap())
        .unwrap();
    s.players.get_mut(&player).unwrap().inventory.slots[0] = ItemStack::new(tool, 1);
    let dig = |action| PlayerInput::Dig {
        connection: ConnectionId(1),
        position: middle,
        action,
        face: 1,
        sequence: 2,
    };
    run_tick(&mut s, &[dig(DigAction::Start)]);
    for _ in 0..30 {
        run_tick(&mut s, &[]);
    }
    run_tick(&mut s, &[dig(DigAction::Finish)]);
    assert_eq!(s.world.block_at(2, y, 1), Some(s.registry.states.air));
    for _ in 0..8 {
        run_tick(&mut s, &[]);
    }
    assert_eq!(value(&s, lever, "powered"), "true");
    assert_eq!(value(&s, lamp, "lit"), "false");
}

#[test]
fn only_opted_in_states_conduct_and_passive_world_identity_is_unchanged() {
    let mut original = None;
    for policy in [None, Some(None), Some(Some(false)), Some(Some(true))] {
        let mut s = unscanned_state_in(None);
        if let Some(enabled) = policy {
            install(&mut s, CABLE, BLUE, enabled);
            let identity = crate::plugin_startup::world_identity(&s.registry).unwrap();
            match enabled {
                None => {
                    assert_eq!(
                        s.registry.carrier_blocks.identity(),
                        ["industry:cable|Cable|minecraft:blue_glazed_terracotta|industry:cable"]
                    );
                    original = Some(identity);
                }
                Some(false) => assert_eq!(Some(identity), original),
                Some(true) => assert_ne!(Some(identity), original),
            }
        }
        place(&mut s, 1, 200, 2, "redstone_block", &[]);
        for (x, facing) in (2..).zip(["west", "south", "east", "north"]) {
            place(&mut s, x, 200, 2, BLUE, &[("facing", facing)]);
        }
        let lamp = place(&mut s, 6, 200, 2, "redstone_lamp", &[]);
        advance(&mut s, 5);
        assert_eq!(value(&s, lamp, "lit") == "true", policy == Some(Some(true)));
    }
}

#[test]
fn six_faces_and_full_strength_range_use_the_declaration_not_a_block_name() {
    let mut s = unscanned_state_in(None);
    let other = "pink_glazed_terracotta";
    install(&mut s, "example:line", other, Some(true));
    let center = place(&mut s, 6, 200, 6, other, &[]);
    for (dx, dy, dz) in NEIGHBOURS {
        let source = offset(center, (dx, dy, dz)).unwrap();
        let lamp = place(&mut s, 6 - dx, 200 - dy, 6 - dz, "redstone_lamp", &[]);
        change_source(&mut s, source, true);
        advance(&mut s, 4);
        assert_eq!(value(&s, lamp, "lit"), "true", "source {source:?}");
        change_source(&mut s, source, false);
        advance(&mut s, 8);
        assert_eq!(value(&s, lamp, "lit"), "false");
        place(&mut s, lamp.x, lamp.y, lamp.z, "air", &[]);
    }
    for y in 201..216 {
        place(&mut s, 6, y, 6, other, &[]);
    }
    let source = BlockPos { y: 199, ..center };
    change_source(&mut s, source, true);
    advance(&mut s, 4);
    for y in 200..216 {
        let position = BlockPos { y, ..center };
        assert_eq!(power_at(&s, BlockPos { x: 7, ..position }), (215 - y) as u8);
    }
}

#[test]
fn mixed_dust_vertical_loop_and_repeater_turn_off_without_feedback() {
    let mut s = unscanned_state_in(None);
    install(&mut s, CABLE, BLUE, Some(true));
    let source = place(&mut s, 2, 200, 3, "redstone_block", &[]);
    let input = place(&mut s, 3, 200, 3, "redstone_wire", &[]);
    for y in [200, 201] {
        for z in [3, 4] {
            place(&mut s, 4, y, z, BLUE, &[]);
        }
    }
    let weak = place(&mut s, 4, 202, 4, "target", &[("power", "4")]);
    let output = place(&mut s, 4, 201, 5, "redstone_wire", &[]);
    let diode = place(&mut s, 5, 201, 4, "repeater", &[("facing", "west")]);
    let lamp = place(&mut s, 6, 201, 4, "redstone_lamp", &[]);
    advance(&mut s, 10);
    assert_eq!(value(&s, input, "power"), "15");
    assert_eq!(value(&s, output, "power"), "11");
    assert_eq!(value(&s, output, "north"), "side");
    assert_eq!(value(&s, diode, "powered"), "true");
    assert_eq!(value(&s, lamp, "lit"), "true");
    change_source(&mut s, source, false);
    advance(&mut s, 5);
    assert_eq!(value(&s, output, "power"), "3");
    assert_eq!(value(&s, input, "power"), "1");
    assert_eq!(value(&s, lamp, "lit"), "true");
    change_source(&mut s, weak, false);
    advance(&mut s, 12);
    assert_eq!(value(&s, input, "power"), "0");
    assert_eq!(value(&s, output, "power"), "0");
    assert_eq!(value(&s, diode, "powered"), "false");
    assert_eq!(value(&s, lamp, "lit"), "false");
}

#[test]
fn restart_rebuilds_power_and_clears_persisted_consumers_after_a_cut() {
    let directory = tempfile::tempdir().unwrap();
    let open = || {
        let mut s = unscanned_state_in(Some(directory.path().to_owned()));
        install(&mut s, CABLE, BLUE, Some(true));
        s
    };
    let save = |mut s: TickState| {
        let absent = s.block_ticks.checkpoint(&mut s.world, s.tick);
        let mut capture = s.world.capture_dirty(&Default::default());
        s.world.capture_scheduled_block_ticks(&mut capture, absent);
        capture.write().unwrap();
    };
    let mut s = open();
    let source = place(&mut s, 4, 200, 3, "redstone_block", &[]);
    place(&mut s, 4, 201, 3, BLUE, &[]);
    place(&mut s, 4, 202, 3, BLUE, &[]);
    let dust = place(&mut s, 5, 202, 3, "redstone_wire", &[]);
    let lamp = place(&mut s, 6, 202, 3, "redstone_lamp", &[]);
    advance(&mut s, 8);
    assert_eq!(value(&s, lamp, "lit"), "true");
    save(s);
    let mut s = open();
    advance(&mut s, 8);
    assert_eq!(value(&s, dust, "power"), "13");
    assert_eq!(value(&s, lamp, "lit"), "true");
    change_source(&mut s, source, false);
    save(s);
    let mut s = open();
    assert_eq!(value(&s, lamp, "lit"), "true");
    advance(&mut s, 10);
    assert_eq!(value(&s, dust, "power"), "0");
    assert_eq!(value(&s, lamp, "lit"), "false");
}

#[test]
fn resident_cable_reacts_when_a_neighbouring_source_column_leaves_and_returns() {
    let mut s = unscanned_state_in(None);
    install(&mut s, CABLE, BLUE, Some(true));
    let left = ChunkPos { x: 0, z: 0 };
    let right = ChunkPos { x: 1, z: 0 };
    let both = [(left, 0), (right, 0)].into_iter().collect();
    let admit = |s: &mut TickState| {
        s.tickets.insert("cable-right".into(), (right, 0));
        s.world.ensure_blocking(&both);
        s.refresh_active_chunks(s.tick);
        assert!(s.world.is_block_active(right.x, right.z));
    };
    admit(&mut s);
    let lamp = place(&mut s, 14, 200, 3, "redstone_lamp", &[]);
    place(&mut s, 15, 200, 3, BLUE, &[]);
    place(&mut s, 16, 200, 3, "redstone_block", &[]);
    let source = place(&mut s, 15, 200, 9, "redstone_block", &[]);
    place(&mut s, 16, 200, 9, BLUE, &[]);
    let departing = place(&mut s, 17, 200, 9, "redstone_lamp", &[]);
    advance(&mut s, 8);
    assert_eq!(value(&s, lamp, "lit"), "true");
    assert_eq!(value(&s, departing, "lit"), "true");
    s.tickets.remove("cable-right");
    s.refresh_active_chunks(s.tick);
    s.world
        .mark_flushed(&[(right, s.world.storage_revision(right))]);
    let keep = [(left, 0)].into_iter().collect();
    assert_eq!(s.world.evict_outside(&keep), [right]);
    change_source(&mut s, source, false);
    advance(&mut s, 9);
    assert_eq!(value(&s, lamp, "lit"), "false");
    admit(&mut s);
    advance(&mut s, 9);
    assert_eq!(value(&s, lamp, "lit"), "true");
    assert_eq!(value(&s, departing, "lit"), "false");
}

#[test]
fn dense_three_dimensional_circuit_shares_the_wire_budget_and_goes_idle() {
    let mut s = state();
    install(&mut s, CABLE, BLUE, Some(true));
    let cable = block(&s, BLUE, &[]);
    for x in 1..=11 {
        for y in 200..211 {
            for z in 1..=11 {
                s.world.set_block(x, y, z, cable);
            }
        }
    }
    s.world.fold_overlay();
    let source = place(&mut s, 0, 200, 1, "redstone_block", &[]);
    let lamp = place(&mut s, 12, 200, 1, "redstone_lamp", &[]);
    wake(&mut s, BlockPos { x: 1, ..source });
    advance(&mut s, 1);
    assert_eq!(s.redstone.settled_wires.len(), 1024);
    advance(&mut s, 6);
    assert_eq!(value(&s, lamp, "lit"), "true");
    change_source(&mut s, source, false);
    advance(&mut s, 12);
    assert_eq!(value(&s, lamp, "lit"), "false");
    assert!(s.redstone.settled_wires.is_empty());
}
