//! Observe the owner's first menu after each client reset, not just saved custody.
use super::*;
use crate::tick::run_tick;
use mc_data::{Identifier, ItemStack};

const PLAYER: ConnectionId = ConnectionId(1);
type Drains = [(ConnectionId, Vec<PlayerChange>)];

fn own(drains: &Drains, connection: ConnectionId) -> impl Iterator<Item = &PlayerChange> {
    drains
        .iter()
        .filter(move |(id, _)| *id == connection)
        .flat_map(|(_, changes)| changes)
}

pub(super) struct Kit {
    inventory: mc_inventory::PlayerInventory,
    xp: mc_survival::Experience,
}

impl Kit {
    pub(super) fn equip(state: &mut TickState, entity: EntityId) -> Self {
        let p = state.players.get_mut(&entity).unwrap();
        for (index, item, count) in [
            (0, "stone", 3),
            (1, "cooked_beef", 17),
            (4, "arrow", 56),
            (6, "diamond_sword", 1),
            (8, "bow", 1),
            (9, "iron_block", 5),
            (20, "gold_ingot", 13),
            (36, "diamond_boots", 1),
            (37, "diamond_leggings", 1),
            (38, "diamond_chestplate", 1),
            (39, "diamond_helmet", 1),
            (40, "shield", 1),
        ] {
            let name = Identifier::parse(format!("minecraft:{item}")).unwrap();
            p.inventory.slots[index] =
                ItemStack::new(state.registry.items.id_of(&name).unwrap(), count);
        }
        p.vitals.health = 17.0;
        p.vitals.food = 14;
        p.vitals.saturation = 2.5;
        p.vitals.experience.add_levels(57);
        p.vitals.experience.add_points(71);
        let xp = p.vitals.experience;
        let teleport_id = p.awaiting_teleport.unwrap();
        state.sync_living_health(state.entities.slot_of(entity).unwrap(), 17.0);
        run_tick(
            state,
            &[
                PlayerInput::ConfirmTeleport {
                    connection: PLAYER,
                    teleport_id,
                },
                PlayerInput::SelectSlot {
                    connection: PLAYER,
                    slot: 6,
                },
            ],
        );
        let inventory = state.players[&entity].inventory.clone();
        assert_eq!(inventory.selected, 6);
        assert_eq!(
            state.players[&entity].effective_attribute("armor"),
            Some(20.0)
        );
        Self { inventory, xp }
    }

    fn authority(&self, state: &TickState, dimension: Dimension, connection: ConnectionId) -> i32 {
        let world = travel::world(state, dimension).unwrap();
        let p = &world.players[&world.connections.entity_of(connection).unwrap()];
        assert_eq!(p.inventory, self.inventory);
        assert_eq!(p.vitals.experience, self.xp);
        assert_eq!(
            (p.vitals.health, p.vitals.food, p.vitals.saturation),
            (17.0, 14, 2.5)
        );
        p.inventory_menu.state_id
    }

    pub(super) fn assert_unchanged(
        &self,
        state: &TickState,
        dimension: Dimension,
        drains: &Drains,
    ) {
        self.authority(state, dimension, PLAYER);
        assert!(
            !own(drains, PLAYER).any(|change| matches!(
                change,
                PlayerChange::DimensionChanged { .. }
                    | PlayerChange::Respawned { .. }
                    | PlayerChange::HeldSlot { .. }
                    | PlayerChange::MenuContents { window: 0, .. }
                    | PlayerChange::Experience { .. }
                    | PlayerChange::Health { .. }
            )),
            "ordinary ticks and local teleports must not replay a reset image"
        );
    }

    fn assert_image<'a>(&self, changes: impl Iterator<Item = &'a PlayerChange>, death: bool) {
        let mut seen = [false; 4];
        for change in changes {
            match change {
                PlayerChange::MenuContents {
                    window: 0,
                    slots,
                    cursor,
                    ..
                } => {
                    assert!(!seen[0]);
                    seen[0] = true;
                    assert_eq!(slots.len(), 46);
                    assert!(cursor.is_none() && slots[..5].iter().all(Option::is_none));
                    for (index, item) in self.inventory.slots.iter().enumerate() {
                        let wire = match index {
                            0..=8 => 36 + index,
                            9..=35 => index,
                            36..=39 => 44 - index,
                            40 => 45,
                            _ => unreachable!(),
                        };
                        assert_eq!(
                            slots[wire].as_ref(),
                            (!item.is_empty()).then_some(item),
                            "menu slot {wire}"
                        );
                    }
                }
                PlayerChange::Experience {
                    progress,
                    level,
                    total,
                } => {
                    seen[1] = true;
                    assert_eq!((*level, *progress, *total), (57, self.xp.progress, 71));
                }
                PlayerChange::Health {
                    health,
                    food,
                    saturation,
                } => {
                    seen[2] = true;
                    let expected = if death {
                        (20.0, 20, 5.0)
                    } else {
                        (17.0, 14, 2.5)
                    };
                    assert_eq!((*health, *food, *saturation), expected);
                }
                PlayerChange::Attributes { attributes } => {
                    if let Some(armor) = attributes.iter().find(|attr| attr.kind == "armor") {
                        seen[3] = true;
                        assert_eq!(armor.modifiers.iter().map(|m| m.amount).sum::<f64>(), 20.0);
                    }
                }
                PlayerChange::HeldSlot { .. }
                | PlayerChange::DimensionChanged { .. }
                | PlayerChange::Respawned { .. } => {
                    panic!("unexpected second reset/selection: {change:?}")
                }
                _ => {}
            }
        }
        assert_eq!(
            seen, [true; 4],
            "missing window, XP, vitals or armor after reset"
        );
    }

    pub(super) fn check_arrival(
        &self,
        state: &mut TickState,
        dimension: Dimension,
        drains: &Drains,
    ) {
        let revision = self.authority(state, dimension, PLAYER);
        let mut changes = own(drains, PLAYER);
        let teleport_id = changes
            .find_map(|change| match change {
                PlayerChange::DimensionChanged {
                    dimension: to,
                    teleport_id,
                    ..
                } if *to == dimension => Some(*teleport_id),
                _ => None,
            })
            .expect("travel must replace the client player");
        assert_eq!(
            changes.next(),
            Some(&PlayerChange::HeldSlot { slot: 6 }),
            "restore selection before the new menu"
        );
        let menu = changes.next().expect("new menu");
        assert!(matches!(menu, PlayerChange::MenuContents {
            window: 0, state_id, ..
        } if *state_id == revision));
        let xp = changes.next().expect("experience after the new menu");
        assert!(matches!(xp, PlayerChange::Experience { .. }));
        self.assert_image([menu, xp].into_iter().chain(changes), false);
        let (_, later, _) = run_tick(
            state,
            &[
                PlayerInput::ConfirmTeleport {
                    connection: PLAYER,
                    teleport_id,
                },
                PlayerInput::Respawn { connection: PLAYER },
            ],
        );
        self.assert_unchanged(state, dimension, &later);
    }
}

fn admit(world: &mut TickState, x: i32, radius: i32) {
    let center = mc_world::ChunkPos { x, z: 0 };
    world
        .tickets
        .insert(format!("test:travel:{x}"), (center, radius));
    let want = crate::world::chunks_in_radius(center, radius)
        .into_iter()
        .map(|pos| (pos, 0))
        .collect();
    world.world.ensure_blocking(&want);
}

fn portal_worlds(destination: Dimension) -> (TickState, EntityId, Kit) {
    let registry = Arc::new(crate::tick_tests::full_registry());
    let mut state = spawn_biome_state(Arc::clone(&registry), "plains", Dimension::Overworld);
    let target = spawn_biome_state(registry, "plains", destination);
    state.other_dimensions.insert(destination, Box::new(target));
    state.gamerules.insert("spawn_mobs".into(), "false".into());
    let id = join_one(&mut state);
    let kit = Kit::equip(&mut state, id);
    (state, id, kit)
}

#[test]
fn natural_end_portals_restore_the_first_view_in_both_directions() {
    let (mut state, id, kit) = portal_worlds(Dimension::End);
    command(&mut state, 1, "spawnpoint Alice 12 101 12");
    admit(&mut state, 0, 1);
    let end = state.other_dimensions.get_mut(&Dimension::End).unwrap();
    admit(end, 6, 1);
    admit(end, 0, 1);
    let portal = block(&state, "end_portal");
    state.world.set_block(8, 101, 8, portal);
    state
        .entities
        .set_pos(state.entities.slot_of(id).unwrap(), [8.5, 101.0, 8.5]);
    let (_, entry, _) = run_tick(&mut state, &[]);
    kit.check_arrival(&mut state, Dimension::End, &entry);
    for _ in 0..10 {
        let (_, later, _) = run_tick(&mut state, &[]);
        kit.assert_unchanged(&state, Dimension::End, &later);
    }
    let end = state.other_dimensions.get_mut(&Dimension::End).unwrap();
    crate::end_portals::set_exit_portal(end, &mut Default::default(), true);
    let [x, y, z] = crate::end_portals::exit_portal_position(end);
    end.entities.set_pos(
        end.entities.slot_of(id).unwrap(),
        [f64::from(x) + 1.5, f64::from(y), f64::from(z) + 0.5],
    );
    let (_, exit, _) = run_tick(&mut state, &[]);
    kit.check_arrival(&mut state, Dimension::Overworld, &exit);
    assert_eq!(
        state.entities.pos(state.entities.slot_of(id).unwrap()),
        [12.5, 101.1, 12.5]
    );
}

#[test]
fn natural_nether_portals_restore_selected_gear_and_allow_slot_zero() {
    let (mut state, id, kit) = portal_worlds(Dimension::Nether);
    command(
        &mut state,
        1,
        "gamerule players_nether_portal_default_delay 2",
    );
    admit(&mut state, 0, 9);
    let portal = |world: &mut TickState, x: f64| {
        crate::portals::nether::create(world, [x, 101.0, x], true, &mut Vec::new());
        world.world.fold_overlay();
    };
    portal(&mut state, 8.0);
    let nether = state.other_dimensions.get_mut(&Dimension::Nether).unwrap();
    admit(nether, 0, 2);
    portal(nether, 1.0);
    state
        .entities
        .set_pos(state.entities.slot_of(id).unwrap(), [8.5, 101.0, 8.5]);
    for destination in [Dimension::Nether, Dimension::Overworld] {
        for _ in 0..2 {
            run_tick(&mut state, &[]);
        }
        let (_, drains, _) = run_tick(&mut state, &[]);
        kit.check_arrival(&mut state, destination, &drains);
        if destination == Dimension::Nether {
            command(&mut state, 1, "tp Alice 5 101 5");
            for _ in 0..10 {
                run_tick(&mut state, &[]);
            }
            let nether = state.other_dimensions.get_mut(&Dimension::Nether).unwrap();
            nether
                .entities
                .set_pos(nether.entities.slot_of(id).unwrap(), [1.5, 101.0, 1.5]);
        }
    }
    run_tick(
        &mut state,
        &[
            PlayerInput::SelectSlot {
                connection: PLAYER,
                slot: 0,
            },
            PlayerInput::SwapHands { connection: PLAYER },
        ],
    );
    let inv = &state.players[&id].inventory;
    assert_eq!(inv.selected, 0);
    assert_eq!(inv.slots[40], kit.inventory.slots[0]);
    assert_eq!(inv.slots[6], kit.inventory.slots[6]);
}

#[test]
fn disconnect_before_end_ack_restores_selection_gear_and_xp_then_death_respawns_once() {
    let (mut state, alice, _) = worlds();
    let kit = Kit::equip(&mut state, alice);
    command(&mut state, 1, "gamerule keep_inventory true");
    command(&mut state, 1, "execute in the_end run tp Alice 8 150 8");
    run_tick(&mut state, &[PlayerInput::Leave { connection: PLAYER }]);
    let connection = ConnectionId(3);
    let (_, joined, _) = run_tick(
        &mut state,
        &[PlayerInput::Join {
            connection,
            uuid: uuid::Uuid::from_u128(1),
            name: "Alice".into(),
            permission_level: 0,
        }],
    );
    kit.authority(&state, Dimension::End, connection);
    let mut changes = own(&joined, connection);
    assert!(matches!(
        changes.next(),
        Some(PlayerChange::Joined {
            selected_slot: 6,
            dimension: Dimension::End,
            ..
        })
    ));
    kit.assert_image(changes, false);
    admit(&mut state, 0, 1);
    command(&mut state, 3, "kill Alice");
    let (_, respawn, _) = run_tick(&mut state, &[PlayerInput::Respawn { connection }]);
    let mut changes = own(&respawn, connection);
    let first_reset = changes.find(|c| {
        matches!(
            c,
            PlayerChange::DimensionChanged { .. }
                | PlayerChange::Respawned { .. }
                | PlayerChange::HeldSlot { .. }
                | PlayerChange::MenuContents { window: 0, .. }
        )
    });
    assert!(matches!(
        first_reset,
        Some(PlayerChange::Respawned {
            dimension: Dimension::Overworld,
            ..
        })
    ));
    assert_eq!(changes.next(), Some(&PlayerChange::HeldSlot { slot: 6 }));
    kit.assert_image(changes, true);
    let player = &state.players[&state.connections.entity_of(connection).unwrap()];
    assert_eq!(player.inventory, kit.inventory);
    assert_eq!(player.vitals.experience, kit.xp);
}

#[test]
fn command_transfer_reimages_returned_cursor_and_crafting_grid_only_to_owner() {
    let (mut state, alice, _) = worlds();
    let mut kit = Kit::equip(&mut state, alice);
    let player = state.players.get_mut(&alice).unwrap();
    let item = |name: &str, count| {
        let name = Identifier::parse(format!("minecraft:{name}")).unwrap();
        ItemStack::new(state.registry.items.id_of(&name).unwrap(), count)
    };
    let mut bundle = item("bundle", 1);
    assert!(mc_inventory::bundle::write(
        &state.registry.item_rules(),
        &mut bundle,
        &[item("apple", 7), item("diamond", 2)]
    ));
    player.inventory_menu.carried = bundle.clone();
    player.inventory_menu.grid[0] = item("dirt", 12);
    kit.inventory.slots[2] = bundle;
    kit.inventory.slots[3] = item("dirt", 12);
    let (_, drains) = command(&mut state, 2, "execute in the_end run tp Alice 8 150 8");
    assert!(!own(&drains, ConnectionId(2)).any(|change| matches!(
        change,
        PlayerChange::HeldSlot { .. }
            | PlayerChange::MenuContents { .. }
            | PlayerChange::Experience { .. }
    )));
    kit.check_arrival(&mut state, Dimension::End, &drains);
    run_tick(&mut state, &[PlayerInput::SwapHands { connection: PLAYER }]);
    let end = &state.other_dimensions[&Dimension::End];
    let after = &end.players[&alice].inventory;
    assert_eq!(after.slots[40], kit.inventory.slots[6]);
    assert_eq!(after.slots[6], kit.inventory.slots[40]);
    assert_eq!(after.slots[0], kit.inventory.slots[0]);
}

#[test]
fn only_the_traveler_rebuilds_attributes_and_preserves_the_real_health_cap() {
    let (mut state, alice, bob) = worlds();
    let kit = Kit::equip(&mut state, alice);
    command(
        &mut state,
        1,
        "attribute @s minecraft:max_health base set 13",
    );
    run_tick(&mut state, &[]);
    let other = &state.other_dimensions[&Dimension::Nether].players[&bob];
    let unchanged = (
        other.vitals.clone(),
        other.inventory.clone(),
        other.sent_attributes.clone(),
    );
    let (_, drains) = command(&mut state, 1, "execute in the_nether run tp Alice 8 150 8");
    let nether = &state.other_dimensions[&Dimension::Nether];
    let traveler = &nether.players[&alice];
    assert_eq!(traveler.inventory, kit.inventory);
    assert_eq!(traveler.vitals.health, 13.0);
    assert_eq!(
        nether
            .entities
            .row(nether.entities.slot_of(alice).unwrap())
            .health,
        13.0
    );
    let mut changes = own(&drains, PLAYER);
    assert!(changes.any(|c| matches!(c, PlayerChange::DimensionChanged { .. })));
    let health: Vec<_> = changes
        .filter_map(|c| match c {
            PlayerChange::Health { health, .. } => Some(*health),
            _ => None,
        })
        .collect();
    assert_eq!(health, [13.0]);
    assert!(!own(&drains, ConnectionId(2)).any(|c| matches!(
        c,
        PlayerChange::Attributes { .. }
            | PlayerChange::Health { .. }
            | PlayerChange::HeldSlot { .. }
            | PlayerChange::MenuContents { .. }
    )));
    let other = &nether.players[&bob];
    assert_eq!(other.vitals, unchanged.0);
    assert_eq!(other.inventory, unchanged.1);
    assert_eq!(other.sent_attributes, unchanged.2);
    let (_, later, _) = run_tick(&mut state, &[]);
    assert!(!own(&later, PLAYER).any(|c| matches!(
        c,
        PlayerChange::Attributes { .. } | PlayerChange::Health { .. }
    )));
}

#[test]
fn follower_and_target_get_only_their_own_inventory_after_each_reset() {
    let (mut state, alice, _) = worlds();
    let kit = Kit::equip(&mut state, alice);
    command(&mut state, 1, "gamemode spectator Alice");
    let (_, camera) = command(&mut state, 1, "spectate Bob");
    kit.check_arrival(&mut state, Dimension::Nether, &camera);
    let (_, moved) = command(&mut state, 2, "execute in the_end run tp Bob 8 150 8");
    kit.check_arrival(&mut state, Dimension::End, &moved);
    let mut bob = own(&moved, ConnectionId(2));
    assert!(bob.any(|c| matches!(c, PlayerChange::DimensionChanged { .. })));
    assert_eq!(bob.next(), Some(&PlayerChange::HeldSlot { slot: 0 }));
    assert!(matches!(bob.next(), Some(PlayerChange::MenuContents {
        window: 0, slots, cursor: None, ..
    }) if slots.len() == 46 && slots.iter().all(Option::is_none)));
    assert_eq!(
        bob.next(),
        Some(&PlayerChange::Experience {
            level: 0,
            progress: 0.0,
            total: 0
        })
    );
}

#[test]
fn rejected_and_locked_transfers_never_send_a_private_image() {
    let (mut state, alice, _) = worlds();
    let kit = Kit::equip(&mut state, alice);
    let mut changes = Default::default();
    assert!(
        travel::change_dimension(
            &mut state,
            alice,
            Dimension::End,
            [30_000_000.0, 150.0, 0.0],
            crate::boundary::TravelRotation::Absolute([0.0; 2]),
            &mut changes
        )
        .is_err()
    );
    assert!(changes.is_empty());
    assert!(state.outbox.get(&PLAYER).is_none_or(Vec::is_empty));
    state.require_plugin_login = true;
    state.locked_sessions.insert(PLAYER);
    let before = state.entities.pos(state.entities.slot_of(alice).unwrap());
    for dimension in [Dimension::Overworld, Dimension::End] {
        let result = travel::change_dimension(
            &mut state,
            alice,
            dimension,
            [11.0, 150.0, 11.0],
            crate::boundary::TravelRotation::Absolute([0.0; 2]),
            &mut changes,
        );
        assert!(result.is_err(), "locked transfer must be refused");
        assert!(changes.is_empty());
        assert_eq!(
            state.entities.pos(state.entities.slot_of(alice).unwrap()),
            before
        );
    }
    let (output, rejected) = command(&mut state, 2, "execute in the_end run tp Alice 8 150 8");
    assert!(
        !output
            .in_dimension(Dimension::End)
            .unwrap()
            .changes
            .entities_spawned
            .contains(&alice)
    );
    assert!(
        own(&rejected, ConnectionId(2)).any(|c| translation(c, "argument.entity.notfound.entity"))
    );
    assert!(
        !own(&rejected, ConnectionId(2))
            .any(|c| translation(c, "commands.teleport.success.location.single"))
    );
    kit.assert_unchanged(&state, Dimension::Overworld, &rejected);
    assert!(
        !own(&rejected, ConnectionId(2)).any(|c| matches!(c, PlayerChange::MenuContents { .. }))
    );
}

fn console(text: &str) -> PlayerInput {
    PlayerInput::ConsoleCommand(crate::command_console::ConsoleCommand::new(text.into()).0)
}

#[test]
fn capped_cross_world_death_has_one_health_and_no_previous_life_equipment() {
    let (mut state, alice, _) = worlds();
    Kit::equip(&mut state, alice);
    command(
        &mut state,
        1,
        "attribute @s minecraft:max_health base set 13",
    );
    command(&mut state, 1, "execute in the_end run tp Alice 8 150 8");
    command(&mut state, 1, "kill Alice");
    admit(&mut state, 0, 1);
    let (out, drains, _) = run_tick(&mut state, &[PlayerInput::Respawn { connection: PLAYER }]);
    let mut owner = own(&drains, PLAYER);
    assert!(owner.any(|change| matches!(
        change,
        PlayerChange::Respawned {
            dimension: Dimension::Overworld,
            ..
        }
    )));
    let mut maximum = None;
    let mut health = Vec::new();
    for change in owner {
        match change {
            PlayerChange::Attributes { attributes } => {
                if let Some(limit) = attributes.iter().find(|a| a.kind == "max_health") {
                    maximum = Some(limit.base);
                }
            }
            PlayerChange::Health { health: value, .. } => health.push((maximum, *value)),
            _ => {}
        }
    }
    assert_eq!(health, [(Some(13.0), 13.0)]);
    let image = &out.snapshot.entities.get(alice).unwrap().appearance;
    assert_eq!(image.health, 13.0);
    assert!(
        image.equipment.iter().all(Option::is_none),
        "death must not re-equip last life's armor on the destination"
    );
    assert!(
        state.players[&alice]
            .inventory
            .slots
            .iter()
            .all(ItemStack::is_empty)
    );
}

#[test]
fn remote_anchor_waits_without_publishing_a_dead_player_to_the_destination() {
    let (mut state, alice, bob) = worlds();
    let kit = Kit::equip(&mut state, alice);
    let nether = state.other_dimensions.get_mut(&Dimension::Nether).unwrap();
    // Bob holds the anchor's 3x3. The second 3x3 required for respawn is cold.
    nether.world.set_world_spawn([3208, 150, 8], [0.0; 2]);
    admit(nether, 40, 1);
    let anchor = block(nether, "respawn_anchor");
    let charged = rules::anchor_state(nether, anchor, 2).unwrap();
    nether.world.set_block(644, 150, 4, charged);
    nether
        .world
        .set_block(645, 149, 4, nether.registry.states.stone);
    nether
        .world
        .set_block(648, 149, 4, nether.registry.states.stone);
    nether.world.fold_overlay();
    command(&mut state, 2, "tp Bob 648.5 150 4.5");
    let p = state.players.get_mut(&alice).unwrap();
    p.respawn_point = Some([644, 150, 4]);
    p.respawn_dimension = Dimension::Nether;
    command(&mut state, 1, "execute in the_end run tp Alice 8 150 8");
    let (death, owner) = command(&mut state, 1, "kill Alice");
    let end = death.in_dimension(Dimension::End).unwrap();
    assert!(end.changes.entity_events.iter().any(|event| matches!(event,
        crate::boundary::EntityEvent::Death { entity } if *entity == alice)));
    assert!(own(&owner, PLAYER).any(|change| matches!(change, PlayerChange::Died { .. })));
    let corpse = end.snapshot.entities.get(alice).unwrap();
    assert_eq!(corpse.appearance.health, 0.0);
    assert_eq!(
        corpse.appearance.equipment[4].as_ref(),
        Some(&kit.inventory.slots[38])
    );
    assert!(
        state.other_dimensions[&Dimension::End].players[&alice]
            .inventory
            .slots
            .iter()
            .all(ItemStack::is_empty)
    );
    let nether = &state.other_dimensions[&Dimension::Nether];
    assert!(!nether.world.has_chunk(200, 0));
    assert!(nether.world.has_chunk(40, 0));
    let (pending, owner, _) = run_tick(&mut state, &[PlayerInput::Respawn { connection: PLAYER }]);
    let target = pending.in_dimension(Dimension::Nether).unwrap();
    let nether = &state.other_dimensions[&Dimension::Nether];
    let observer = target.snapshot.entities.get(bob).unwrap();
    assert_eq!(observer.position, [648.5, 150.0, 4.5]);
    assert!(
        target
            .snapshot
            .player_roster
            .iter()
            .any(|p| p.entity == alice)
    );
    assert!(!own(&owner, PLAYER).any(|c| matches!(
        c,
        PlayerChange::Respawned { .. } | PlayerChange::DimensionChanged { .. }
    )));
    let row = nether.entities.slot_of_any(alice);
    let view = target.snapshot.entities.get(alice);
    assert!(
        row.is_none() && view.is_none() && !target.changes.entities_spawned.contains(&alice),
        "tick={} tracker={:?} target slot={row:?} live={:?} spawn={} view(pos,hp,chest)={:?}",
        pending.tick,
        observer.position,
        nether.entities.slot_of(alice),
        target.changes.entities_spawned.contains(&alice),
        view.map(|v| (v.position, v.appearance.health, &v.appearance.equipment[4]))
    );
    let source = &state.other_dimensions[&Dimension::End];
    assert!(
        source.entities.slot_of_any(alice).is_some() && source.entities.slot_of(alice).is_none()
    );
    let record = crate::core::player_record_for(source, alice, pending.tick).unwrap();
    assert_eq!((record.dimension, record.health), (Dimension::End, 0.0));
    assert_eq!(nether.world.block_at(644, 150, 4), Some(charged));
    let nether = state.other_dimensions.get_mut(&Dimension::Nether).unwrap();
    let want = nether.desired_chunks();
    for x in 199..=201 {
        for z in -1..=1 {
            assert!(want.contains_key(&mc_world::ChunkPos { x, z }));
        }
    }
    nether.world.ensure_blocking(&want);
    let (arrived, owner, _) = run_tick(&mut state, &[]);
    let target = arrived.in_dimension(Dimension::Nether).unwrap();
    let live = target.snapshot.entities.get(alice).unwrap();
    assert_eq!(live.position, [645.5, 150.0, 4.5]);
    assert_eq!(live.appearance.health, 20.0);
    assert!(live.appearance.equipment.iter().all(Option::is_none));
    assert_eq!(
        own(&owner, PLAYER)
            .filter(|c| matches!(
                c,
                PlayerChange::Respawned {
                    dimension: Dimension::Nether,
                    ..
                }
            ))
            .count(),
        1
    );
    assert!(
        !arrived
            .in_dimension(Dimension::End)
            .unwrap()
            .snapshot
            .entities
            .iter()
            .any(|v| v.id == alice)
    );
    let nether = &state.other_dimensions[&Dimension::Nether];
    assert_eq!(
        rules::anchor_charge(nether, nether.world.block_at(644, 150, 4).unwrap()),
        Some(1)
    );
    assert_respawn_area_released(
        state.other_dimensions.get_mut(&Dimension::Nether).unwrap(),
        200,
    );
}

fn assert_respawn_area_released(world: &mut TickState, cx: i32) {
    // A newly loaded chunk can still be pinned for checkpointing. Until
    // its ACK, only that independent, lowest-priority demand is legitimate.
    let area =
        || (cx - 1..=cx + 1).flat_map(|x| (-1..=1).map(move |z| mc_world::ChunkPos { x, z }));
    let want = world.desired_chunks();
    for pos in area() {
        assert!(!world.world.is_active(pos.x, pos.z));
        let pinned = world.world.dirty_pins().any(|pin| pin == pos);
        assert_eq!(
            want.get(&pos).copied(),
            pinned.then_some(i32::MAX),
            "{pos:?}"
        );
    }
    // Memory-only worlds have no checkpoint writer. Exercise its ACK
    // boundary on the actual resident revisions, then run normal eviction.
    for pos in area() {
        if world.world.has_chunk(pos.x, pos.z) {
            world
                .world
                .mark_flushed(&[(pos, world.world.storage_revision(pos))]);
        }
    }
    let after = world.desired_chunks();
    world.world.evict_outside(&after);
    for pos in area() {
        assert!(
            !after.contains_key(&pos),
            "retained respawn load at {pos:?}"
        );
        assert!(!world.world.has_chunk(pos.x, pos.z), "pinned {pos:?}");
    }
}

fn request(connection: ConnectionId) -> PlayerInput {
    PlayerInput::Respawn { connection }
}

#[test]
fn interrupted_remote_respawn_releases_only_load_demand_and_keeps_source_custody() {
    let (mut state, alice, _) = worlds();
    let p = state.players.get_mut(&alice).unwrap();
    p.respawn_point = Some([-161, 150, 4]);
    p.respawn_dimension = Dimension::Nether;
    command(&mut state, 1, "kill Alice");
    let (_, drains, _) = run_tick(&mut state, &[request(PLAYER), request(PLAYER)]);
    assert!(!own(&drains, PLAYER).any(|c| matches!(
        c,
        PlayerChange::Chat { .. } | PlayerChange::Respawned { .. }
    )));
    assert_eq!(
        state
            .deferred_uses
            .iter()
            .filter(|input| matches!(input, PlayerInput::Respawn { connection: PLAYER }))
            .count(),
        1
    );
    let nether = &state.other_dimensions[&Dimension::Nether];
    let center = mc_world::ChunkPos { x: -11, z: 0 };
    assert!(!state.desired_chunks().contains_key(&center));
    let demand = nether.desired_chunks();
    for x in -12..=-10 {
        for z in -1..=1 {
            assert!(demand.contains_key(&mc_world::ChunkPos { x, z }));
            assert!(!nether.world.is_active(x, z));
        }
    }
    assert!(!demand.contains_key(&mc_world::ChunkPos { x: -13, z: 0 }));
    assert!(!nether.tickets.values().any(|(pos, _)| *pos == center));
    let (leave, drains, _) = run_tick(&mut state, &[PlayerInput::Leave { connection: PLAYER }]);
    assert!(travel::locate(&state, alice).is_none());
    assert!(!own(&drains, PLAYER).any(|c| matches!(c, PlayerChange::Respawned { .. })));
    let saved = &state.offline_players[&uuid::Uuid::from_u128(1)];
    assert_eq!((saved.dimension, saved.health), (Dimension::Overworld, 0.0));
    assert_eq!(saved.respawn, Some([-161, 150, 4]));
    let entries = crate::core::journal_entries_for_tick(&mut state, &leave).unwrap();
    let replay = crate::journal::replay_batches(
        Default::default(),
        &journal_for_dimension(&[(leave.tick, leave.tick, entries)], Dimension::Overworld),
    );
    let record = &replay.players[&uuid::Uuid::from_u128(1).to_string()];
    assert_eq!(
        (record.dimension, record.respawn_dimension, record.respawn),
        (
            Dimension::Overworld,
            Dimension::Nether,
            Some([-161, 150, 4])
        )
    );
    assert_respawn_area_released(
        state.other_dimensions.get_mut(&Dimension::Nether).unwrap(),
        center.x,
    );
}

#[test]
fn last_anchor_charge_has_one_winner_and_cold_fallback_never_visits_the_nether() {
    let (mut state, alice, bob) = worlds();
    for name in ["Alice", "Bob"] {
        command(
            &mut state,
            1,
            &format!("execute in the_end run tp {name} 8 150 8"),
        );
    }
    let end = state.other_dimensions.get_mut(&Dimension::End).unwrap();
    for id in [alice, bob] {
        let p = end.players.get_mut(&id).unwrap();
        p.respawn_point = Some([4, 150, 4]);
        p.respawn_dimension = Dimension::Nether;
    }
    run_tick(&mut state, &[console("kill Alice"), console("kill Bob")]);
    state.world.set_world_spawn([3208, 150, 8], [0.0; 2]);
    assert!(!state.world.has_chunk(200, 0));
    let nether = state.other_dimensions.get_mut(&Dimension::Nether).unwrap();
    admit(nether, 0, 1);
    let anchor = block(nether, "respawn_anchor");
    let charged = rules::anchor_state(nether, anchor, 1).unwrap();
    nether.world.set_block(4, 150, 4, charged);
    nether.world.fold_overlay();
    let second = ConnectionId(2);
    let (first, notifications, _) = run_tick(
        &mut state,
        &[
            request(second),
            request(PLAYER),
            request(second),
            request(PLAYER),
        ],
    );
    let destination = first.in_dimension(Dimension::Nether).unwrap();
    let nether = &state.other_dimensions[&Dimension::Nether];
    assert_eq!(
        destination
            .changes
            .blocks
            .iter()
            .filter(|b| b.position == crate::boundary::BlockPos { x: 4, y: 150, z: 4 })
            .count(),
        1
    );
    assert_eq!(
        rules::anchor_charge(nether, nether.world.block_at(4, 150, 4).unwrap()),
        Some(0)
    );
    assert!(nether.entities.slot_of(alice).is_some());
    assert!(!destination.changes.entities_spawned.contains(&bob));
    assert!(destination.snapshot.entities.get(bob).is_none());
    assert!(
        nether.entities.slot_of_any(bob).is_none() && state.entities.slot_of_any(bob).is_none()
    );
    assert_eq!(
        own(&notifications, PLAYER)
            .filter(|c| matches!(
                c,
                PlayerChange::Respawned {
                    dimension: Dimension::Nether,
                    ..
                }
            ))
            .count(),
        1
    );
    assert!(!own(&notifications, second).any(|c| matches!(
        c,
        PlayerChange::Respawned { .. } | PlayerChange::DimensionChanged { .. }
    )));
    assert_eq!(own(&notifications, second).filter(|c| matches!(c, PlayerChange::Chat { message } if message.contains("respawn anchor"))).count(), 1);
    let end = &state.other_dimensions[&Dimension::End];
    assert!(end.entities.slot_of_any(bob).is_some());
    assert_eq!(end.players[&bob].respawn_point, None);
    assert_eq!(end.deferred_uses.iter().filter(|input|
        matches!(input, PlayerInput::Respawn { connection } if *connection == second)).count(), 1);
    let want = state.desired_chunks();
    assert!(want.contains_key(&mc_world::ChunkPos { x: 200, z: 0 }));
    state.world.ensure_blocking(&want);
    let (_, home, _) = run_tick(&mut state, &[request(second)]);
    assert!(state.entities.slot_of(bob).is_some());
    assert_eq!(
        own(&home, second)
            .filter(|c| matches!(
                c,
                PlayerChange::Respawned {
                    dimension: Dimension::Overworld,
                    ..
                }
            ))
            .count(),
        1
    );
    assert!(!own(&home, second).any(
        |c| matches!(c, PlayerChange::Chat { message } if message.contains("respawn anchor"))
    ));
    assert!(!own(&home, PLAYER).any(|c| matches!(c, PlayerChange::Respawned { .. })));
}

#[test]
fn invalid_remote_anchor_falls_back_in_place_without_ghost_armor() {
    let (mut state, alice, _) = worlds();
    Kit::equip(&mut state, alice);
    admit(&mut state, 0, 1);
    let nether = state.other_dimensions.get_mut(&Dimension::Nether).unwrap();
    admit(nether, 0, 1);
    let player = state.players.get_mut(&alice).unwrap();
    player.respawn_point = Some([4, 150, 4]);
    player.respawn_dimension = Dimension::Nether;
    command(&mut state, 1, "kill Alice");
    let (out, changes, _) = run_tick(&mut state, &[request(PLAYER)]);
    assert!(
        !out.in_dimension(Dimension::Nether)
            .unwrap()
            .changes
            .entities_spawned
            .contains(&alice)
    );
    let after = out.snapshot.entities.get(alice).unwrap();
    assert_eq!(after.appearance.health, 20.0);
    assert!(after.appearance.equipment.iter().all(Option::is_none));
    assert_eq!(
        own(&changes, PLAYER)
            .filter(|c| matches!(
                c,
                PlayerChange::Respawned {
                    dimension: Dimension::Overworld,
                    ..
                }
            ))
            .count(),
        1
    );
}

#[test]
fn missing_remote_anchor_never_publishes_an_intermediate_life() {
    for (keep, cold) in [(false, false), (true, false), (true, true)] {
        let (mut state, alice, _) = worlds();
        let kit = Kit::equip(&mut state, alice);
        command(&mut state, 1, &format!("gamerule keep_inventory {keep}"));
        command(&mut state, 1, "execute in the_end run tp Alice 8 150 8");
        let p = state
            .other_dimensions
            .get_mut(&Dimension::End)
            .unwrap()
            .players
            .get_mut(&alice)
            .unwrap();
        let x = if cold { 644 } else { 4 };
        p.respawn_point = Some([x, 150, 4]);
        p.respawn_dimension = Dimension::Nether;
        p.respawn_forced = false;
        command(&mut state, 1, "kill Alice");
        let request = [PlayerInput::Respawn { connection: PLAYER }];
        admit(&mut state, 0, 1);
        if cold {
            let (out, pending, _) = run_tick(&mut state, &request);
            let end = &state.other_dimensions[&Dimension::End];
            assert_eq!(end.players[&alice].respawn_point, Some([x, 150, 4]));
            assert!(
                end.entities.slot_of_any(alice).is_some() && end.entities.slot_of(alice).is_none()
            );
            assert!(
                !end.desired_chunks()
                    .contains_key(&mc_world::ChunkPos { x: x / 16, z: 0 })
            );
            let nether = state.other_dimensions.get_mut(&Dimension::Nether).unwrap();
            assert!(nether.entities.slot_of_any(alice).is_none());
            assert!(
                out.in_dimension(Dimension::Nether)
                    .unwrap()
                    .snapshot
                    .entities
                    .get(alice)
                    .is_none()
            );
            assert!(
                nether
                    .desired_chunks()
                    .contains_key(&mc_world::ChunkPos { x: x / 16, z: 0 })
            );
            assert!(!own(&pending, PLAYER).any(|change| matches!(
                change,
                PlayerChange::DimensionChanged { .. }
                    | PlayerChange::Respawned { .. }
                    | PlayerChange::Attributes { .. }
                    | PlayerChange::Health { .. }
                    | PlayerChange::MenuContents { .. }
                    | PlayerChange::HeldSlot { .. }
                    | PlayerChange::Experience { .. }
                    | PlayerChange::Chat { .. }
            )));
            nether.world.ensure_blocking(&nether.desired_chunks());
        }
        let nether = state.other_dimensions.get_mut(&Dimension::Nether).unwrap();
        admit(nether, 0, 1);
        let depleted = block(nether, "respawn_anchor");
        nether.world.set_block(x, 150, 4, depleted);
        nether.world.fold_overlay();
        let (out, drains, _) = run_tick(&mut state, if cold { &[] } else { &request });
        let mut resets = 0;
        for change in own(&drains, PLAYER) {
            match change {
                PlayerChange::Respawned { dimension, .. } => {
                    assert_eq!(*dimension, Dimension::Overworld);
                    resets += 1;
                }
                PlayerChange::DimensionChanged { .. } => {
                    panic!("dead transfer produced a live arrival")
                }
                PlayerChange::Attributes { .. }
                | PlayerChange::Health { .. }
                | PlayerChange::HeldSlot { .. }
                | PlayerChange::MenuContents { .. } => {
                    assert_eq!(resets, 1, "premature player image: {change:?}")
                }
                _ => {}
            }
        }
        assert_eq!(resets, 1);
        assert_eq!(own(&drains, PLAYER).filter(|c| matches!(c, PlayerChange::Chat { message } if message.contains("respawn anchor"))).count(), 1);
        assert!(
            out.in_dimension(Dimension::Nether)
                .unwrap()
                .snapshot
                .entities
                .get(alice)
                .is_none()
        );
        let p = &state.players[&alice];
        assert_eq!(p.respawn_point, None);
        assert_eq!(p.vitals.health, 20.0);
        if keep {
            assert_eq!(p.inventory, kit.inventory);
            assert_eq!(p.vitals.experience, kit.xp);
        } else {
            assert!(p.inventory.slots.iter().all(ItemStack::is_empty));
        }
    }
}

#[test]
fn late_remote_equipment_edit_is_in_the_arrival_snapshot_and_final_attributes() {
    let (mut state, alice, _) = worlds();
    let kit = Kit::equip(&mut state, alice);
    let (out, drains, _) = run_tick(
        &mut state,
        &[
            console("execute in the_end run tp Alice 8 150 8"),
            console("item replace entity Alice armor.chest with minecraft:iron_chestplate"),
        ],
    );
    let end = &state.other_dimensions[&Dimension::End];
    let p = &end.players[&alice];
    let chest = &p.inventory.slots[38];
    assert_eq!(
        state.registry.items.name_of(chest.item_id).unwrap().path(),
        "iron_chestplate"
    );
    let image = &out
        .in_dimension(Dimension::End)
        .unwrap()
        .snapshot
        .entities
        .get(alice)
        .unwrap()
        .appearance;
    assert_eq!(image.equipment[4].as_ref(), Some(chest));
    assert_eq!(image.equipment[0].as_ref(), Some(&kit.inventory.slots[6]));
    assert_eq!(p.effective_attribute("armor"), Some(18.0));
    let mut armor = None;
    let mut resets = 0;
    for change in own(&drains, PLAYER) {
        match change {
            PlayerChange::DimensionChanged { .. } => resets += 1,
            PlayerChange::Attributes { attributes } => {
                if let Some(attr) = attributes.iter().find(|attr| attr.kind == "armor") {
                    armor = Some(attr.modifiers.iter().map(|m| m.amount).sum::<f64>());
                }
            }
            _ => {}
        }
    }
    assert_eq!(resets, 1);
    assert_eq!(armor, Some(18.0));
    let (_, later, _) = run_tick(&mut state, &[]);
    assert!(!own(&later, PLAYER).any(|c| matches!(c, PlayerChange::Attributes { .. })));
}

#[test]
fn second_transfer_preserves_the_terminal_seal_and_does_not_silence_a_peer() {
    let (mut state, alice, _) = worlds();
    let kit = Kit::equip(&mut state, alice);
    for world in state.other_dimensions.values_mut() {
        world.outbox_cap = 4;
    }
    let (_, drains, _) = run_tick(
        &mut state,
        &[
            console("execute in the_end run tp Alice 8 150 8"),
            console("execute in the_nether run tp Alice 8 150 8"),
            console("experience add Bob 2 points"),
        ],
    );
    kit.authority(&state, Dimension::Nether, PLAYER);
    let mut owner = own(&drains, PLAYER);
    assert!(owner.any(|c| matches!(c, PlayerChange::Disconnect { .. })));
    assert_eq!(
        owner.next(),
        None,
        "nothing may follow the first terminal frame"
    );
    assert_eq!(state.disconnects, [(PLAYER, state.tick)]);
    assert!(
        own(&drains, ConnectionId(2))
            .any(|c| matches!(c, PlayerChange::Experience { total: 2, .. }))
    );
    let (_, later, _) = run_tick(&mut state, &[console("experience add Alice 1 points")]);
    assert_eq!(
        own(&later, PLAYER).next(),
        None,
        "seal survives to scheduled Leave"
    );
}
