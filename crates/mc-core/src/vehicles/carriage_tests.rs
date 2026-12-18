use super::*;
use crate::core::journal_entries_for_tick;
use crate::journal::{JournalWriter, Replay, replay_batches};
use crate::leash::Holder;
use crate::mounts::tests::{slot, use_entity};
use mc_data::item_components::{CustomItemDefinition, ItemFacts};

#[path = "carriage_claim_tests.rs"]
mod claims;

const CONNECTION: ConnectionId = ConnectionId(1);

fn road() -> TickState {
    let mut state = fixture();
    let registry = Arc::make_mut(&mut state.registry);
    registry.item_facts = std::mem::take(&mut registry.item_facts)
        .with_custom_items(
            [
                ("carriages:harness", "minecraft:stick"),
                ("carriages:wagon", "minecraft:paper"),
            ]
            .map(|(id, carrier)| CustomItemDefinition {
                id: Identifier::parse(id).unwrap(),
                carrier: Identifier::parse(carrier).unwrap(),
                name: id.to_owned(),
                crafting_ingredient: None,
                facts: ItemFacts {
                    max_stack_size: Some(1),
                    ..Default::default()
                },
            }),
            &registry.items,
        )
        .unwrap();
    crate::vehicles::carriage::admit(registry).unwrap();
    let stone = block(&state, "stone", &[]);
    for x in -4..=4 {
        for z in -4..=14 {
            state.world.set_block(x, 64, z, stone);
        }
    }
    state.world.fold_overlay();
    state
}

fn use_slot(index: u8, target: EntityId) -> [PlayerInput; 2] {
    [
        PlayerInput::SelectSlot {
            connection: CONNECTION,
            slot: index,
        },
        use_entity(target),
    ]
}

fn secondary(target: EntityId) -> PlayerInput {
    PlayerInput::InteractEntitySecondary {
        connection: CONNECTION,
        target,
        hand: Hand::Main,
        location: [0.0; 3],
    }
}

fn assert_seated(s: &mut TickState, wagon: EntityId, passenger: EntityId) {
    let vehicle = slot(s, wagon);
    let rider = slot(s, passenger);
    assert_eq!(crate::mounts::vehicle(s, passenger), Some(vehicle));
    assert_eq!(crate::mounts::rider(s, vehicle), Some(rider));
    let views = s.entities.views();
    let body = views.get(wagon).unwrap();
    let animal = views.get(passenger).unwrap();
    assert_eq!(
        s.registry.entity_type_name(body.type_id),
        Some("minecraft:interaction")
    );
    assert!(body.appearance.wagon);
    assert!(animal.appearance.wagon_passenger);
    assert!(
        body.appearance.passengers.is_empty(),
        "Java must not remount the animal on Interaction"
    );
    let [x, y, z] = body.position;
    assert_eq!(animal.position, [x, y + 0.7, z]);
    assert_eq!(animal.uuid, s.entities.row(rider).uuid);
}

fn placement() -> PlayerInput {
    PlayerInput::UseItemOn {
        connection: CONNECTION,
        hand: Hand::Main,
        position: BlockPos { x: 0, y: 64, z: 0 },
        face: 1,
        cursor: [0.5, 1.0, 0.5],
        sequence: 1,
    }
}

fn wagon_item(s: &TickState) -> ItemStack {
    mc_inventory::custom_stack(
        &s.registry.item_facts,
        &s.registry.items,
        &Identifier::parse("carriages:wagon").unwrap(),
    )
    .unwrap()
}

fn place(s: &mut TickState, actor: EntityId) -> EntityId {
    let stack = wagon_item(s);
    s.players.get_mut(&actor).unwrap().inventory.slots[0] = stack;
    let at = slot(s, actor);
    s.entities.set_rot(at, 0.0, 0.0);
    let (output, _, _) = run_tick(s, &[placement()]);
    let [wagon] = output.changes.entities_spawned.as_slice() else {
        panic!("one wagon")
    };
    assert!(s.players[&actor].inventory.slots[0].is_empty());
    *wagon
}

fn equipped() -> (TickState, EntityId, EntityId, EntityId, EntityId) {
    let mut s = road();
    let actor = player(&mut s, [2.0, 65.0, 1.5]);
    let cart = place(&mut s, actor);
    let donkey = mob(&mut s, "donkey", [0.5, 65.0, 2.5]);
    let cow = mob(&mut s, "cow", [-1.0, 65.0, 1.5]);
    let owner = s.entities.row(slot(&s, actor)).uuid;
    for id in [donkey, cow] {
        let at = slot(&s, id);
        s.entities.row_mut(at).controls.no_ai = true;
        s.entities.set_ground(at, true);
    }
    let d = slot(&s, donkey);
    s.entities.row_mut(d).entity_life.tamed = true;
    s.entities.row_mut(d).entity_life.taming.owner = Some(owner);
    let gear = ItemStack::new(item(&s, "stick"), 1)
        .with_item_model(Identifier::parse("carriages:harness").unwrap());
    for (index, stack) in [
        (0, ItemStack::new(item(&s, "saddle"), 1)),
        (1, ItemStack::new(item(&s, "lead"), 3)),
        (2, gear),
        (3, ItemStack::new(item(&s, "chest"), 1)),
        (4, ItemStack::new(item(&s, "stick"), 1)),
        (9, ItemStack::new(item(&s, "diamond"), 7)),
        (10, ItemStack::new(item(&s, "emerald"), 5)),
    ] {
        s.players.get_mut(&actor).unwrap().inventory.slots[index] = stack;
    }
    run_tick(&mut s, &[use_entity(donkey)]);
    run_tick(&mut s, &use_slot(3, donkey));
    (s, actor, cart, donkey, cow)
}

#[test]
fn paid_wagon_survives_wal_without_a_rail_or_minecart() {
    let mut s = road();
    let actor = player(&mut s, [2.0, 65.0, 1.5]);
    let at = slot(&s, actor);
    let owner = s.entities.row(at).uuid;
    s.entities.set_rot(at, 0.0, 0.0);
    let stack = wagon_item(&s);
    let plain = ItemStack::new(item(&s, "paper"), 1);
    s.players.get_mut(&actor).unwrap().inventory.slots[0] = plain.clone();
    let (out, _, _) = run_tick(&mut s, &[placement()]);
    assert!(out.changes.entities_spawned.is_empty());
    assert_eq!(s.players[&actor].inventory.slots[0], plain);
    s.players.get_mut(&actor).unwrap().inventory.slots[0] = stack.clone();
    let stone = block(&s, "stone", &[]);
    s.world.set_block(-1, 65, 0, stone);
    let (out, _, _) = run_tick(&mut s, &[placement()]);
    assert!(out.changes.entities_spawned.is_empty());
    assert_eq!(s.players[&actor].inventory.slots[0], stack);
    s.world.set_block(-1, 65, 0, s.registry.states.air);
    s.world.set_block(1, 64, 0, s.registry.states.air);
    let (out, _, _) = run_tick(&mut s, &[placement()]);
    assert!(
        out.changes.entities_spawned.is_empty(),
        "right wheel over a hole"
    );
    assert_eq!(s.players[&actor].inventory.slots[0], stack);
    s.world.set_block(1, 64, 0, stone);
    let (base, _, _) = run_tick(&mut s, &[]);
    let entries = journal_entries_for_tick(&mut s, &base).unwrap();
    let checkpoint = replay_batches(Replay::default(), &[(base.tick, base.tick, entries)]);
    assert_eq!(checkpoint.players[&owner.to_string()].inventory[0], stack);
    let directory = tempfile::tempdir().unwrap();
    let mut writer = JournalWriter::open_test(directory.path(), 1).unwrap();
    record(&mut writer, &mut s, &[placement(), placement()]);
    writer.flush().unwrap();
    drop(writer);
    let batches = crate::journal::read_complete_batches_after_test(
        &directory.path().join("journal"),
        base.tick,
    )
    .unwrap();
    let replay = replay_batches(checkpoint, &batches);
    assert!(replay.players[&owner.to_string()].inventory[0].is_empty());
    let mut reopened = cold_restore(&replay, owner);
    let wagons: Vec<_> = reopened
        .entities
        .slots()
        .filter(|&slot| kind(&reopened, slot) == Some(VehicleKind::Wagon))
        .collect();
    let [wagon] = wagons.as_slice() else {
        panic!("one paid wagon, never a minecart or a pair of bodies")
    };
    let id = reopened.entities.body(*wagon).id;
    let uuid = reopened.entities.row(*wagon).uuid;
    assert_eq!(reopened.entities.pos(*wagon), [0.5, 65.0, 0.5]);
    assert_eq!(reopened.entities.body(*wagon).half_width, 1.0);
    let views = reopened.entities.views();
    let hit = views.get(id).unwrap();
    assert_eq!(hit.uuid, uuid);
    assert!(hit.appearance.wagon);
    assert_eq!(
        reopened.registry.entity_type_name(hit.type_id),
        Some("minecraft:interaction")
    );
    assert_eq!(
        hit.appearance.extra,
        [
            (8, EntityDataValue::Float(2.0)),
            (9, EntityDataValue::Float(1.4)),
            (10, EntityDataValue::Boolean(true)),
        ]
    );
    let saved = native(&reopened, id);
    assert_eq!(saved.id, "carriages:wagon");
    assert_eq!(saved.uuid, uuid);
    let mut corrupt = saved;
    corrupt
        .extra_fields
        .retain(|(name, _)| name != "carriages:Owner");
    assert!(EntityStateImage::from_record(&reopened.registry, &corrupt).is_err());
}

#[test]
fn harness_never_converts_a_vanilla_cart_or_claims_its_lead() {
    let (mut s, actor, _, donkey, _) = prepared();
    rail(&mut s, 3, 65, 1, "north_south", "rail", false);
    let ordinary = mob(&mut s, "chest_minecart", [3.5, 65.0625, 1.5]);
    run_tick(&mut s, &use_slot(2, ordinary));
    assert!(
        crate::vehicles::is_open(&s, actor),
        "normal chest cart menu"
    );
    let body = s.entities.row(slot(&s, ordinary));
    assert!(body.entity_life.leash.is_none());
    assert!(!body.appearance.wagon);
    assert_eq!(
        s.entities.row(slot(&s, donkey)).entity_life.leash,
        Some(Holder::Entity(s.entities.row(slot(&s, actor)).uuid))
    );
}

#[test]
fn only_the_owner_can_open_break_or_drive_the_wagon() {
    let (mut s, owner, wagon, donkey, _) = prepared();
    let other = ConnectionId(2);
    run_tick(
        &mut s,
        &[PlayerInput::Join {
            connection: other,
            uuid: uuid::Uuid::from_u128(47),
            name: "outsider".into(),
            permission_level: 0,
        }],
    );
    let actor = s.connections.entity_of(other).unwrap();
    let outsider = slot(&s, actor);
    s.entities.set_pos(outsider, [-1.5, 65.0, 0.5]);
    let interact = |target| PlayerInput::InteractEntity {
        connection: other,
        target,
        hand: Hand::Main,
        location: [0.0; 3],
    };
    let before = s.entities.row(slot(&s, wagon)).health;
    run_tick(
        &mut s,
        &[
            interact(wagon),
            PlayerInput::Attack {
                connection: other,
                target: wagon,
            },
        ],
    );
    assert!(s.players[&actor].open.is_none());
    assert_eq!(s.entities.row(slot(&s, wagon)).health, before);
    run_tick(&mut s, &use_slot(2, wagon));
    let held = s.players[&owner].inventory.slots[2].clone();
    s.players.get_mut(&actor).unwrap().inventory.slots[0] = held;
    run_tick(
        &mut s,
        &[PlayerInput::InteractEntitySecondary {
            connection: other,
            target: wagon,
            hand: Hand::Main,
            location: [0.0; 3],
        }],
    );
    assert_eq!(
        s.entities.row(slot(&s, wagon)).appearance.leash_holder,
        Some(donkey)
    );
    s.players.get_mut(&actor).unwrap().inventory.slots[0] = ItemStack::EMPTY;
    run_tick(&mut s, &[interact(donkey)]);
    assert!(crate::mounts::vehicle(&s, actor).is_none());
    run_tick(&mut s, &use_slot(0, wagon));
    assert!(crate::vehicles::is_open(&s, owner));
    let deposit = transfer(&s, owner, 27);
    run_tick(&mut s, &deposit);
    let storage = &s
        .entities
        .row(slot(&s, wagon))
        .entity_life
        .vehicle
        .as_ref()
        .unwrap()
        .slots;
    assert_eq!(storage[0].count, 7);
    let diamond = item(&s, "diamond");
    assert!(
        s.players[&actor]
            .inventory
            .slots
            .iter()
            .all(|stack| stack.item_id != diamond)
    );
}

#[test]
fn turning_is_bounded_and_the_draft_cannot_teleport_a_loaded_wagon() {
    let (mut s, _, wagon, donkey, cow) = prepared();
    run_tick(&mut s, &use_slot(2, wagon));
    run_tick(&mut s, &use_slot(1, cow));
    run_tick(&mut s, &use_slot(2, wagon));
    run_tick(&mut s, &use_slot(0, donkey));
    run_tick(&mut s, &[drive(3.0)]);
    let steer = |x| PlayerInput::MoveVehicle {
        connection: CONNECTION,
        position: [x, 65.0, 3.0],
        yaw: -90.0,
        pitch: 0.0,
        on_ground: true,
    };
    run_tick(&mut s, &[steer(1.3)]);
    let turn = s.entities.rot(slot(&s, wagon))[0];
    assert!(
        (-15.01..-1.0).contains(&turn),
        "wagon follows the arc, not the rider's yaw: {turn}"
    );
    let old = s.entities.pos(slot(&s, donkey));
    assert_eq!(old, [1.3, 65.0, 3.0]);
    run_tick(&mut s, &[steer(8.0)]);
    assert_eq!(s.entities.pos(slot(&s, donkey)), old);
    assert_eq!(
        s.entities.row(slot(&s, wagon)).appearance.leash_holder,
        Some(donkey)
    );
    assert_seated(&mut s, wagon, cow);
}

#[test]
fn unsafe_exit_keeps_the_same_living_passenger_and_lead_budget() {
    let (mut s, _, wagon, donkey, cow) = prepared();
    run_tick(&mut s, &use_slot(2, wagon));
    run_tick(&mut s, &use_slot(1, cow));
    run_tick(&mut s, &use_slot(2, wagon));
    let before = s.entities.row(slot(&s, cow)).uuid;
    let magma = block(&s, "magma_block", &[]);
    // The fourth direction is occupied by the actual donkey, not an empty cell.
    for (x, z) in [(2, 0), (-2, 0), (0, -2)] {
        s.world.set_block(x, 64, z, magma);
    }
    run_tick(&mut s, &[secondary(wagon)]);
    assert_seated(&mut s, wagon, cow);
    assert_eq!(dropped_leads(&s), 1);
    let stone = block(&s, "stone", &[]);
    s.world.set_block(-2, 64, 0, stone);
    run_tick(&mut s, &[secondary(wagon)]);
    assert!(crate::mounts::vehicle(&s, cow).is_none());
    assert_eq!(s.entities.row(slot(&s, cow)).uuid, before);
    assert!(s.entities.pos(slot(&s, cow))[0] < -1.0);
    assert_eq!(
        s.entities.row(slot(&s, wagon)).appearance.leash_holder,
        Some(donkey)
    );
    run_tick(&mut s, &[secondary(wagon)]);
    assert_eq!(dropped_leads(&s), 2);
    assert!(s.entities.row(slot(&s, wagon)).entity_life.leash.is_none());
}

fn prepared() -> (TickState, EntityId, EntityId, EntityId, EntityId) {
    let (mut s, actor, cart, donkey, cow) = equipped();
    run_tick(&mut s, &use_slot(1, donkey));
    let owner = s.entities.row(slot(&s, actor)).uuid;
    assert_eq!(
        s.entities.row(slot(&s, donkey)).entity_life.leash,
        Some(Holder::Entity(owner))
    );
    (s, actor, cart, donkey, cow)
}

fn transfer(state: &TickState, actor: EntityId, index: i16) -> [PlayerInput; 2] {
    let menu = state.players[&actor].open.as_ref().unwrap();
    [
        PlayerInput::ContainerClick {
            connection: CONNECTION,
            window: menu.window,
            state_id: menu.state_id,
            slot: index,
            button: 0,
            mode: ClickMode::QuickMove,
        },
        PlayerInput::ContainerClose {
            connection: CONNECTION,
            window: menu.window,
        },
    ]
}

fn drive(z: f64) -> PlayerInput {
    PlayerInput::MoveVehicle {
        connection: CONNECTION,
        position: [0.5, 65.0, z],
        yaw: 0.0,
        pitch: 0.0,
        on_ground: true,
    }
}

#[test]
fn recovery_rejects_a_missing_living_seat_and_claiming_the_same_draft_twice() {
    let (mut s, _, wagon, donkey, cow) = prepared();
    run_tick(&mut s, &use_slot(2, wagon));
    run_tick(&mut s, &use_slot(1, cow));
    let (out, _, _) = run_tick(&mut s, &use_slot(2, wagon));
    let directory = tempfile::tempdir().unwrap();
    let mut checkpoint = disk_checkpoint(&mut s, &out, [wagon, donkey, cow], directory.path());
    crate::vehicles::validate_wagons(&s.registry, &checkpoint).unwrap();
    let animal = checkpoint.entities.remove(&cow.0).unwrap();
    assert!(
        crate::vehicles::validate_wagons(&s.registry, &checkpoint)
            .unwrap_err()
            .to_string()
            .contains("missing animal")
    );
    checkpoint.entities.insert(cow.0, animal);
    let mut duplicate = checkpoint.entities[&wagon.0].clone();
    duplicate.uuid = uuid::Uuid::from_u128(81).to_string();
    duplicate.state.entity_life.mount.riders.clear();
    checkpoint.entities.insert(8123, duplicate);
    assert!(
        crate::vehicles::validate_wagons(&s.registry, &checkpoint)
            .unwrap_err()
            .to_string()
            .contains("duplicate draft claim")
    );
}

#[test]
fn owner_dismantling_recovers_the_registered_item_and_all_freight_once() {
    let (mut s, actor, wagon, _, _) = equipped();
    run_tick(&mut s, &use_slot(0, wagon));
    let deposit = transfer(&s, actor, 27);
    run_tick(&mut s, &deposit);
    let at = slot(&s, wagon);
    s.entities.row_mut(at).health = 0.1;
    run_tick(
        &mut s,
        &[PlayerInput::Attack {
            connection: CONNECTION,
            target: wagon,
        }],
    );
    assert!(s.entities.slot_of(wagon).is_none());
    let mut items = s
        .entities
        .item_slots()
        .filter_map(|slot| {
            s.entities
                .row(slot)
                .item
                .as_ref()
                .map(|stack| stack.full_stack())
        })
        .collect::<Vec<_>>();
    items.sort_unstable_by_key(|stack| stack.item_id);
    let mut expected = [wagon_item(&s), ItemStack::new(item(&s, "diamond"), 7)];
    expected.sort_unstable_by_key(|stack| stack.item_id);
    assert_eq!(items, expected);
}

fn dropped_leads(s: &TickState) -> i32 {
    let lead = item(s, "lead");
    s.entities
        .slots()
        .filter_map(|at| s.entities.row(at).item.as_ref())
        .filter(|stack| stack.item_id == lead)
        .map(|stack| stack.count)
        .sum()
}

#[test]
fn lead_and_harness_follow_input_order_in_one_tick_or_two() {
    for together in [false, true] {
        for initially_led in [false, true] {
            for lead_first in [false, true] {
                let (mut s, actor, cart, donkey, _) = if initially_led {
                    prepared()
                } else {
                    equipped()
                };
                let leash = if initially_led {
                    // Empty-hand secondary use releases a lead, never attaches one.
                    [
                        PlayerInput::SelectSlot {
                            connection: CONNECTION,
                            slot: 0,
                        },
                        secondary(donkey),
                    ]
                } else {
                    use_slot(1, donkey)
                };
                let harness = use_slot(2, cart);
                let [[a, b], [c, d]] = if lead_first {
                    [leash, harness]
                } else {
                    [harness, leash]
                };
                if together {
                    run_tick(&mut s, &[a, b, c, d]);
                } else {
                    run_tick(&mut s, &[a, b]);
                    run_tick(&mut s, &[c, d]);
                }
                let owner = s.entities.row(slot(&s, actor)).uuid;
                let animal = s.entities.row(slot(&s, donkey));
                let trailer = s.entities.row(slot(&s, cart));
                let hitched = initially_led != lead_first;
                assert_eq!(
                    trailer.entity_life.leash,
                    hitched.then_some(Holder::Entity(animal.uuid)),
                    "together={together}, initially_led={initially_led}, lead_first={lead_first}"
                );
                assert_eq!(
                    animal.entity_life.leash,
                    (!initially_led && !lead_first).then_some(Holder::Entity(owner))
                );
                assert_eq!(s.players[&actor].inventory.slots[1].count, 2);
                assert_eq!(dropped_leads(&s), i32::from(initially_led && lead_first));
            }
        }
    }
}

#[test]
fn registered_harness_requires_one_owned_draft_and_clear_passenger_space() {
    let (mut s, actor, cart, donkey, cow) = prepared();
    let cart_slot = slot(&s, cart);
    let d = slot(&s, donkey);
    let c = slot(&s, cow);
    let owner = s.entities.row(slot(&s, actor)).uuid;
    run_tick(&mut s, &use_slot(4, cart));
    let window = s.players[&actor].open.as_ref().unwrap().window;
    run_tick(
        &mut s,
        &[PlayerInput::ContainerClose {
            connection: CONNECTION,
            window,
        }],
    );
    assert!(s.entities.row(cart_slot).entity_life.leash.is_none());
    s.entities.row_mut(d).entity_life.taming.owner = Some(uuid::Uuid::nil());
    run_tick(&mut s, &use_slot(2, cart));
    assert_eq!(
        s.entities.row(d).entity_life.leash,
        Some(Holder::Entity(owner))
    );
    s.entities.row_mut(d).entity_life.taming.owner = Some(owner);
    let swap = PlayerInput::SwapHands {
        connection: CONNECTION,
    };
    run_tick(&mut s, &[use_entity(cart), swap.clone()]);
    assert!(s.players[&actor].inventory.slots[2].is_empty());
    assert_eq!(
        s.entities.row(d).entity_life.leash,
        Some(Holder::Entity(owner))
    );
    assert!(s.entities.row(cart_slot).entity_life.leash.is_none());
    run_tick(&mut s, &[swap]);
    run_tick(&mut s, &use_slot(1, cow));
    run_tick(&mut s, &use_slot(2, cart));
    assert!(s.entities.row(cart_slot).entity_life.leash.is_none());
    run_tick(&mut s, &[use_entity(cow)]);
    run_tick(&mut s, &[use_entity(cart)]);
    assert_eq!(
        s.entities.row(cart_slot).appearance.leash_holder,
        Some(donkey)
    );
    assert!(s.entities.row(d).entity_life.leash.is_none());
    // Reattach an ordinary lead and try a roof that clears the cart but not its seat.
    run_tick(&mut s, &use_slot(1, cow));
    let roof = block(&s, "stone", &[]);
    s.world.set_block(0, 67, 0, roof);
    run_tick(&mut s, &use_slot(2, cart));
    assert_eq!(
        s.entities.row(c).entity_life.leash,
        Some(Holder::Entity(owner))
    );
    assert!(crate::mounts::rider(&s, cart_slot).is_none());
    s.world.set_block(0, 67, 0, s.registry.states.air);
    run_tick(&mut s, &[use_entity(cart)]);
    assert_eq!(crate::mounts::rider(&s, cart_slot), Some(c));
    assert!(s.entities.row(c).entity_life.leash.is_none());
    run_tick(&mut s, &use_slot(0, donkey));
    for z in [3.0, 3.5, 4.0, 4.5, 5.0] {
        run_tick(&mut s, &[drive(z)]);
    }
    assert!(s.entities.pos(cart_slot)[2] > 2.5);
    // The 1.4-high wagon clears this; the seated cow does not. A blocked
    // wagon also limits the next draft step instead of stretching the rope.
    s.world.set_block(0, 67, 4, roof);
    for z in [5.5, 6.0, 6.5] {
        run_tick(&mut s, &[drive(z)]);
    }
    assert!(s.entities.pos(cart_slot)[2] + s.entities.body(cart_slot).half_width <= 4.0);
    assert!(s.entities.pos(d)[2] < 6.5);
    assert_eq!(s.entities.pos(c)[2], s.entities.pos(cart_slot)[2]);
    assert_eq!(
        s.entities.row(cart_slot).appearance.leash_holder,
        Some(donkey)
    );
}

fn record(writer: &mut JournalWriter, state: &mut TickState, inputs: &[PlayerInput]) {
    let (out, _, _) = run_tick(state, inputs);
    let entries = journal_entries_for_tick(state, &out).unwrap();
    writer.append(out.tick, out.tick, &entries).unwrap();
}

fn disk_checkpoint(
    s: &mut TickState,
    base: &crate::boundary::TickOutput,
    ids: [EntityId; 3],
    directory: &std::path::Path,
) -> Replay {
    let initial = journal_entries_for_tick(s, base).unwrap();
    let mut checkpoint = replay_batches(Replay::default(), &[(base.tick, base.tick, initial)]);
    let regions = directory.join("entities");
    let (_, chunks, _) = crate::core::checkpoint_data_for(s, base.tick);
    mc_world::anvil::write_entity_regions(&regions, &s.registry.items, &chunks, base.tick as u32)
        .unwrap();
    let read = mc_world::anvil::read_entity_regions(&regions, &s.registry.items).unwrap();
    for id in ids {
        let disk = read
            .values()
            .flat_map(|chunk| &chunk.entities)
            .find(|record| record.wire_id == id.0)
            .unwrap();
        let fields = mc_data::entity_nbt::entity_to_fields(&s.registry.items, disk).unwrap();
        checkpoint.entities.remove(&id.0);
        crate::native_checkpoint::hydrate_entity(
            &s.registry,
            &mut checkpoint,
            &mc_nbt::Tag::Compound(fields),
            base.tick,
        )
        .unwrap();
    }
    crate::journal_touched::clear_field_baselines(s);
    checkpoint
}

fn cold_restore(replay: &Replay, uuid: uuid::Uuid) -> TickState {
    crate::journal::validate_replay(replay).unwrap();
    crate::mounts::persistence::validate_replay(replay).unwrap();
    let mut state = road();
    crate::vehicles::validate_wagons(&state.registry, replay).unwrap();
    state.tick = replay.tick;
    // The next join hydrates new view chunks. Keep the replayed coverage so
    // their first admission does not publish a second claim in the WAL tail.
    state.fluid_ticks = crate::fluids::FluidTicks::from_replay(
        replay.fluid_ticks.clone(),
        &replay.fluid_tail,
        &Default::default(),
    );
    for (&id, entity) in &replay.entities {
        crate::core::restore_entity(&mut state, id, entity).unwrap();
    }
    crate::vehicles::carriage::restore_seats(&mut state);
    state
        .offline_players
        .insert(uuid, replay.players[&uuid.to_string()].clone());
    state
}

fn rejoin(uuid: uuid::Uuid) -> PlayerInput {
    PlayerInput::Join {
        connection: CONNECTION,
        uuid,
        name: "vehicle-test".into(),
        permission_level: 0,
    }
}

#[test]
fn first_tick_unload_and_reboard_keep_same_chunk_poses_across_wal_recovery() {
    let (mut s, actor, cart, donkey, cow) = prepared();
    let ids = [cart, donkey, cow];
    let uuid = s.entities.row(slot(&s, actor)).uuid;
    run_tick(&mut s, &use_slot(2, cart));
    let [select_lead, lead] = use_slot(1, cow);
    let [select_gear, board] = use_slot(2, cart);
    let (base, _, _) = run_tick(&mut s, &[select_lead, lead, select_gear, board]);
    assert_seated(&mut s, cart, cow);
    assert_eq!(dropped_leads(&s), 1);
    let directory = tempfile::tempdir().unwrap();
    let checkpoint = disk_checkpoint(&mut s, &base, ids, directory.path());
    let seated = checkpoint.entities[&cow.0].pos;
    let mut cold = cold_restore(&checkpoint, uuid);
    let mut writer = JournalWriter::open_test(directory.path(), 1).unwrap();
    // No warm-up, no driver movement, no intermediate checkpoint.
    record(&mut writer, &mut cold, &[rejoin(uuid), secondary(cart)]);
    let unloaded = cold.entities.pos(slot(&cold, cow));
    assert!(
        !cold
            .entities
            .views()
            .get(cow)
            .unwrap()
            .appearance
            .wagon_passenger
    );
    assert_ne!(unloaded[0], seated[0]);
    for p in [seated, unloaded] {
        assert!((0.0..16.0).contains(&p[0]) && (0.0..16.0).contains(&p[2]));
    }
    assert!(
        cold.entities
            .row(slot(&cold, cart))
            .entity_life
            .mount
            .riders
            .is_empty()
    );
    let [select_lead, lead] = use_slot(1, cow);
    let [select_gear, board] = use_slot(2, cart);
    record(
        &mut writer,
        &mut cold,
        &[select_lead, lead, select_gear, board],
    );
    let boarded = cold.entities.pos(slot(&cold, cow));
    assert_ne!(boarded[0], unloaded[0]);
    assert_seated(&mut cold, cart, cow);
    writer.flush().unwrap();
    drop(writer);
    let batches = crate::journal::read_complete_batches_after_test(
        &directory.path().join("journal"),
        base.tick,
    )
    .unwrap();
    let after_exit = replay_batches(checkpoint, &batches[..1]);
    let restored = cold_restore(&after_exit, uuid);
    let passenger = slot(&restored, cow);
    assert_eq!(restored.entities.pos(passenger), unloaded);
    assert!(restored.entities.ground(passenger));
    assert!(
        restored
            .entities
            .row(slot(&restored, cart))
            .entity_life
            .mount
            .riders
            .is_empty()
    );
    let after_board = replay_batches(after_exit, &batches[1..]);
    let restored = cold_restore(&after_board, uuid);
    assert_eq!(restored.entities.pos(slot(&restored, cow)), boarded);
    assert_eq!(
        crate::mounts::rider(&restored, slot(&restored, cart)),
        Some(slot(&restored, cow))
    );
}

#[test]
fn mounted_delivery_survives_region_checkpoint_and_moving_wal_tail() {
    let (mut s, actor, cart, donkey, cow) = prepared();
    let uuid = s.entities.row(slot(&s, actor)).uuid;
    run_tick(&mut s, &use_slot(2, cart));
    run_tick(&mut s, &use_slot(1, cow));
    run_tick(&mut s, &use_slot(2, cart));
    assert_seated(&mut s, cart, cow);
    run_tick(&mut s, &[secondary(donkey)]);
    // Two equipment slots, fifteen pannier slots, second main inventory slot.
    let load = transfer(&s, actor, 18);
    let (base, _, _) = run_tick(&mut s, &load);
    let directory = tempfile::tempdir().unwrap();
    let checkpoint = disk_checkpoint(&mut s, &base, [cart, donkey, cow], directory.path());
    let hitch = &checkpoint.entities[&cart.0].state.entity_life;
    assert_eq!(hitch.vehicle.as_ref().unwrap().wagon_owner, Some(uuid));
    assert_eq!(
        s.registry
            .entity_type_name(checkpoint.entities[&cart.0].type_id),
        Some("carriages:wagon")
    );
    assert_eq!(
        hitch.leash,
        Some(Holder::Entity(s.entities.row(slot(&s, donkey)).uuid))
    );
    assert_eq!(hitch.mount.riders, [s.entities.row(slot(&s, cow)).uuid]);
    assert_eq!(
        checkpoint.entities[&donkey.0].state.entity_life.mount.cargo[0].count,
        5
    );
    let mut writer = JournalWriter::open_test(directory.path(), 1).unwrap();
    record(&mut writer, &mut s, &use_slot(0, cart));
    let load = transfer(&s, actor, 27);
    record(&mut writer, &mut s, &load);
    let target = crate::commands::target_of("@e[type=carriages:wagon,limit=1]").unwrap();
    assert_eq!(
        crate::command_execution::resolve_target(&s, actor, &target).unwrap(),
        [cart]
    );
    let mc_nbt::Tag::Compound(fields) = crate::command_data::entity(&s, cart).unwrap() else {
        unreachable!()
    };
    let mc_nbt::Tag::List(items) = mc_data::item_nbt::field(&fields, "Items").unwrap() else {
        unreachable!()
    };
    let [mc_nbt::Tag::Compound(entry)] = items.elements.as_slice() else {
        panic!("one live freight stack")
    };
    let stack = mc_data::item_nbt::stack_from_fields(&s.registry.items, entry)
        .unwrap()
        .unwrap();
    assert_eq!(stack, ItemStack::new(item(&s, "diamond"), 7));
    record(&mut writer, &mut s, &[use_entity(donkey)]);
    assert_eq!(crate::mounts::vehicle(&s, actor), Some(slot(&s, donkey)));
    for step in 1..=12 {
        record(&mut writer, &mut s, &[drive(2.5 + f64::from(step) * 0.5)]);
    }
    let cart_position = s.entities.pos(slot(&s, cart));
    assert!(
        cart_position[2] > 6.0,
        "the loaded wagon must travel on the ordinary stone road"
    );
    assert_eq!(s.entities.pos(slot(&s, cow))[2], cart_position[2]);
    writer.flush().unwrap();
    drop(writer);
    let batches = crate::journal::read_complete_batches_after_test(
        &directory.path().join("journal"),
        base.tick,
    )
    .unwrap();
    let replay = replay_batches(checkpoint, &batches);
    let mut reopened = cold_restore(&replay, uuid);
    for id in [cart, donkey, cow] {
        assert_eq!(
            reopened.entities.pos(slot(&reopened, id)),
            s.entities.pos(slot(&s, id))
        );
    }
    let player = &replay.players[&uuid.to_string()];
    assert!(player.inventory[9].is_empty() && player.inventory[10].is_empty());
    let s = &mut reopened;
    let delivery = tempfile::tempdir().unwrap();
    let mut writer = JournalWriter::open_test(delivery.path(), 1).unwrap();
    record(&mut writer, s, &[rejoin(uuid)]);
    let driver = s.connections.entity_of(CONNECTION).unwrap();
    let d = slot(s, donkey);
    let t = slot(s, cart);
    assert_eq!(crate::mounts::vehicle(s, driver), Some(d));
    assert_eq!(s.entities.row(t).appearance.leash_holder, Some(donkey));
    assert_seated(s, cart, cow);
    record(&mut writer, s, &[drive(9.0)]);
    assert!(s.entities.pos(t)[2] > cart_position[2]);
    record(
        &mut writer,
        s,
        &[PlayerInput::Sneak {
            connection: CONNECTION,
            sneaking: true,
        }],
    );
    record(
        &mut writer,
        s,
        &[
            PlayerInput::SelectSlot {
                connection: CONNECTION,
                slot: 2,
            },
            secondary(cart),
        ],
    );
    assert!(crate::mounts::vehicle(s, cow).is_none());
    assert!(s.entities.pos(slot(s, cow))[2] > 6.0);
    record(&mut writer, s, &[secondary(cart)]);
    assert!(s.entities.row(t).entity_life.leash.is_none());
    record(&mut writer, s, &use_slot(0, cart));
    let take = transfer(s, driver, 0);
    record(&mut writer, s, &take);
    record(&mut writer, s, &[secondary(donkey)]);
    let take = transfer(s, driver, 2);
    record(&mut writer, s, &take);
    writer.flush().unwrap();
    drop(writer);
    let receipts = crate::journal::read_complete_batches_after_test(
        &delivery.path().join("journal"),
        replay.tick,
    )
    .unwrap();
    let replay = replay_batches(replay, &receipts);
    crate::journal::validate_replay(&replay).unwrap();
    crate::mounts::persistence::validate_replay(&replay).unwrap();
    let received = &replay.players[&uuid.to_string()].inventory;
    for (name, expected) in [("diamond", 7), ("emerald", 5)] {
        let id = item(s, name);
        assert_eq!(
            received
                .iter()
                .filter(|stack| stack.item_id == id)
                .map(|stack| stack.count)
                .sum::<i32>(),
            expected
        );
    }
    let cart = &replay.entities[&cart.0].state.entity_life;
    assert!(cart.leash.is_none() && cart.mount.riders.is_empty());
    assert!(
        cart.vehicle
            .as_ref()
            .unwrap()
            .slots
            .iter()
            .all(ItemStack::is_empty)
    );
    assert!(
        replay.entities[&donkey.0]
            .state
            .entity_life
            .mount
            .cargo
            .iter()
            .all(ItemStack::is_empty)
    );
    assert_eq!(replay.entities[&cow.0].pos, s.entities.pos(slot(s, cow)));
}
