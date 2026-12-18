//! Exercise the advertised buttons and the original in-world villager, never a
//! privileged command, server-side click shortcut or scripted arrival.
use super::*;
use crate::entities::EntitySlot;
use mc_nbt::Tag;

#[path = "supply_tests.rs"]
mod supply_tests;

// With seed 42, K independently accepts both players' offers in the first
// decision period. L, closer to the first player, declines that player's offer.
const K: Uuid = Uuid::from_u128(6 << 27);
const L: Uuid = Uuid::from_u128(1 << 27);

fn field<'a>(tag: &'a Tag, name: &str) -> &'a Tag {
    let Tag::Compound(entries) = tag else {
        panic!("missing {name}: {tag:?}")
    };
    &entries.iter().find(|(key, _)| key == name).unwrap().1
}

fn press(connection: ConnectionId, dialog: &Tag, action: &str) -> PlayerInput {
    press_id(connection, dialog, format!("krasnokamen:charter/{action}"))
}

fn press_id(connection: ConnectionId, dialog: &Tag, wanted: String) -> PlayerInput {
    let Tag::List(buttons) = field(dialog, "actions") else {
        panic!()
    };
    for button in buttons.elements.iter().chain(
        wanted
            .ends_with("/cancel")
            .then(|| field(dialog, "exit_action")),
    ) {
        let click = field(button, "action");
        if matches!(field(click, "id"), Tag::String(id) if id == &wanted) {
            return PlayerInput::DialogClick {
                connection,
                id: wanted,
                payload: Some(field(click, "additions").clone()),
            };
        }
    }
    panic!("missing {wanted}: {dialog:?}");
}

impl Game {
    fn village() -> Self {
        let mut game = Self::new();
        let state = &mut game.state;
        // Two members grow Old to radius 8. Its land must remain clear of
        // the new radius-24 plot around x=8, even after the volunteer leaves.
        let old = state
            .settlements
            .create(
                &mut state.settlement_sequence,
                "Old".into(),
                OTHER.to_string(),
                [41, 201, 8],
                4,
            )
            .unwrap();
        for (resident, x) in [(K, 37.5), (L, 39.5)] {
            let slot = crate::settlements::allocator::tests::villager(state, [x, 201.0, 8.5]);
            state.entities.set_uuid(slot, resident);
            let id = state.entities.body(slot).id;
            crate::settlements::bind(state, old, id).unwrap();
        }
        game.stand(PLAYER, [39.0, 201.0, 7.0], 0.0);
        game.stand(NEIGHBOUR, [37.5, 201.0, 10.5], 180.0);
        game
    }

    fn slot(&self, uuid: Uuid) -> EntitySlot {
        self.state.entities.slot_of_uuid(uuid).unwrap()
    }

    fn count_old(&self, count: usize) {
        let old = self.state.settlements.find("Old").unwrap();
        assert_eq!(old.owner, Some(OTHER.to_string()));
        assert!(!old.can_manage(&OWNER.to_string(), false));
        assert_eq!(self.state.settlements.member_count(old.id), count);
        let neighbour = self
            .state
            .entities
            .row(self.slot(L))
            .villager
            .as_ref()
            .unwrap();
        assert_eq!(neighbour.settlement, Some(old.id));
        assert!(neighbour.inventory.iter().all(Option::is_none));
    }

    fn talk(&self, connection: ConnectionId, uuid: Uuid) -> PlayerInput {
        PlayerInput::InteractEntitySecondary {
            connection,
            target: self.state.entities.body(self.slot(uuid)).id,
            hand: Hand::Main,
            location: [0.0; 3],
        }
    }

    fn button(&mut self, connection: ConnectionId, uuid: Uuid, action: &str) -> PlayerInput {
        let out = self.events(&[self.talk(connection, uuid)]);
        for (who, changes) in &out {
            if *who == connection {
                for change in changes {
                    if let PlayerChange::ShowDialog { dialog } = change {
                        let click = press(connection, dialog, action);
                        let PlayerInput::DialogClick {
                            payload: Some(payload),
                            ..
                        } = &click
                        else {
                            panic!()
                        };
                        assert_eq!(field(payload, "resident"), &Tag::String(uuid.to_string()));
                        return click;
                    }
                }
            }
        }
        let chats: Vec<_> = out
            .iter()
            .flat_map(|(_, c)| c)
            .filter_map(|c| match c {
                PlayerChange::Chat { message } => Some(message),
                _ => None,
            })
            .collect();
        panic!("no {action} dialog: {chats:?}");
    }

    fn choose(&mut self, action: &str) -> String {
        let click = self.button(PLAYER, K, action);
        self.step(&[click])
    }

    fn hire(&mut self, action: &str) {
        let reply = self.choose(action);
        assert!(reply.contains(&K.to_string()), "{reply}");
        assert_eq!(self.wallet(PLAYER), 56);
        self.resident(K, 8, false);
        self.count_old(1);
    }

    fn lead(mut self, checkpoint: bool) -> Self {
        let start = self.resident(K, 8, false);
        let mut previous = start;
        for n in 1..=80 {
            let x = 39.0 - f64::from(n) * 0.25;
            self.step(&[PlayerInput::Move {
                connection: PLAYER,
                position: [x, 201.0, 7.0],
                yaw: 90.0,
                pitch: 0.0,
                on_ground: true,
            }]);
            let now = self.resident(K, 8, false);
            assert!(
                navigation::distance(previous, now) < 1.0,
                "{previous:?} -> {now:?}"
            );
            previous = now;
        }
        assert_eq!(self.state.entities.pos(self.slot(OWNER))[0], 19.0);
        assert!(
            previous[0] < start[0] - 3.0,
            "not following before land: {previous:?}"
        );
        if checkpoint {
            self.writer.flush().unwrap();
            let tick = self.state.tick;
            native_checkpoint(&mut self.state, &self.config, tick);
        }
        for _ in 0..8 {
            self.step(&[]);
        }
        let middle = self.resident(K, 8, false);
        self = self.reopen();
        assert_eq!(self.resident(K, 8, false), middle, "lost physical progress");
        assert_eq!(
            crate::settlements::migration::target(&self.state, K),
            Some(navigation::at(middle)),
            "wait in place while the owner is offline"
        );
        self.rejoin();
        assert_eq!(self.wallet(PLAYER), 56);
        self.count_old(1);
        self
    }
}

#[test]
fn named_volunteer_accepts_before_land_restarts_on_foot_then_founds_once() {
    let mut g = Game::village();
    let first = g.button(PLAYER, K, "cancel");
    assert!(g.step(&[first]).contains("No changes"));
    for role in ["colonist", "porter"] {
        let refused = g.button(PLAYER, L, role);
        assert!(g.step(&[refused]).contains("Declined"));
        g.count_old(2);
        assert_eq!(g.wallet(PLAYER), 64);
    }
    g.hire("colonist");
    g = g.lead(false);
    g.stand(PLAYER, HOME, -90.0);
    for _ in 0..2 {
        let reply = g.command(PLAYER, "charter buy Lug");
        assert_eq!(g.wallet(PLAYER), 40, "{reply}");
    }
    g = g.reopen();
    g.rejoin();
    g.resident(K, 8, false);
    assert!(g.command(PLAYER, "charter").contains("Build a house"));
    g.build_shell();
    g.command(PLAYER, "charter outside");
    g.resident(K, 8, false);
    assert_eq!(g.wallet(PLAYER), 40);
    let reply = g.furnish();
    assert!(reply.contains("No further payment"), "{reply}");
    g.stand(PLAYER, [12.5, 201.0, 6.5], 0.0);
    let mut previous = g.resident(K, 8, false);
    for _ in 0..400 {
        g.step(&[]);
        let arrived = g.state.settlements.find(NAME).is_some();
        let now = g.resident(K, 8, arrived);
        assert!(
            navigation::distance(previous, now) < 1.0,
            "{previous:?} -> {now:?}"
        );
        previous = now;
        if arrived {
            break;
        }
    }
    g.resident(K, 8, true);
    g = g.reopen();
    g.rejoin();
    g.command(PLAYER, "charter buy Lug");
    g.resident(K, 8, true);
    g.count_old(1);
    assert_eq!(g.state.settlements.records().count(), 2);
    assert_eq!(g.villagers(), 2);
    assert_eq!(g.wallet(PLAYER), 40);
}

#[test]
fn competing_roles_same_tick_only_one_wins_in_either_order() {
    for reverse in [false, true] {
        let mut g = Game::village();
        let mut offers = [
            g.button(PLAYER, K, "colonist"),
            g.button(NEIGHBOUR, K, "porter"),
        ];
        let (winner, loser, role) = if reverse {
            offers.reverse();
            (NEIGHBOUR, PLAYER, "porter")
        } else {
            (PLAYER, NEIGHBOUR, "colonist")
        };
        let events = g.events(&offers);
        assert!(
            events.iter().any(|(who, changes)| *who == loser
                && changes.iter().any(|c| {
                    matches!(c, PlayerChange::Chat {message} if message.contains("unavailable"))
                })),
            "second customer deserves an explicit refusal"
        );
        assert!(g.step(&offers).contains("no longer current"));
        g = g.reopen();
        g.rejoin();
        let status = g.command(winner, "charter");
        assert!(
            status.contains(role) && status.contains(&K.to_string()),
            "{status}"
        );
        assert_eq!(g.wallet(winner), 56);
        assert_eq!(g.wallet(loser), 64);
        g.resident(K, 8, false);
        g.count_old(1);
        assert_eq!(g.villagers(), 2);
    }
}

#[test]
fn porter_delivers_selected_lot_once_after_restart_and_keeps_own_goods() {
    let mut g = Game::village();
    let slot = g.slot(K);
    let own = stack(&g.state, "oak_planks", 3);
    g.state
        .entities
        .row_mut(slot)
        .villager
        .as_mut()
        .unwrap()
        .inventory[2] = Some(own.clone());
    g.hire("porter");
    let stale = g.button(PLAYER, K, "load");
    let select = |slot| PlayerInput::SelectSlot {
        connection: PLAYER,
        slot,
    };
    assert!(g.step(&[select(1), stale]).contains("no longer current"));
    g.step(&[select(0)]);
    let lot = stack(&g.state, "oak_planks", 64);
    let carried = |g: &Game| {
        let bag = &g
            .state
            .entities
            .row(g.slot(K))
            .villager
            .as_ref()
            .unwrap()
            .inventory;
        assert_eq!(bag[2], Some(own.clone()));
        let player = &g.state.players[&g.state.connections.entity_of(PLAYER).unwrap()];
        assert_eq!(player.inventory.slots[1], stack(&g.state, "oak_door", 1));
        (
            bag.iter().flatten().filter(|s| **s == lot).count(),
            player.inventory.slots.iter().filter(|s| **s == lot).count(),
        )
    };
    assert!(g.choose("load").contains("Loaded"));
    assert_eq!(carried(&g), (1, 0));
    assert!(
        g.command(PLAYER, "charter cancel")
            .contains("before dismissal")
    );
    assert!(
        g.command(PLAYER, "charter buy Lug")
            .contains("already have")
    );
    g = g.lead(true);
    assert_eq!(carried(&g), (1, 0));
    for _ in 0..180 {
        if navigation::distance(g.resident(K, 8, false), g.state.entities.pos(g.slot(OWNER))) < 5.0
        {
            break;
        }
        g.step(&[]);
    }
    let mut forged = g.button(PLAYER, K, "unload");
    let PlayerInput::DialogClick { id, .. } = &mut forged else {
        panic!()
    };
    *id = "krasnokamen:charter/dismiss".into();
    assert!(g.step(&[forged]).contains("before dismissal"));
    let collect = g.button(PLAYER, K, "unload");
    assert!(g.step(std::slice::from_ref(&collect)).contains("returned"));
    assert!(
        g.step(std::slice::from_ref(&collect))
            .contains("no longer current")
    );
    assert_eq!(carried(&g), (0, 1));
    g = g.reopen();
    g.rejoin();
    assert!(g.step(&[collect]).contains("no longer current"));
    assert_eq!(carried(&g), (0, 1));
    assert!(g.choose("dismiss").contains("Contract ended"));
    g = g.reopen();
    g.rejoin();
    g.resident(K, 8, false);
    assert_eq!(g.wallet(PLAYER), 56);
    assert_eq!(carried(&g), (0, 1));
    assert!(g.command(PLAYER, "charter").contains("Sneak"));
}

#[test]
fn porter_refuses_65_without_a_debit_and_returns_64_after_recovery() {
    let mut g = Game::village();
    g.hire("porter");
    let actor = g.state.connections.entity_of(PLAYER).unwrap();
    let too_many = stack(&g.state, "oak_planks", 65);
    g.state.players.get_mut(&actor).unwrap().inventory.slots[0] = too_many.clone();
    let reply = g.choose("load");
    assert!(reply.contains("up to 64"), "{reply}");
    assert_eq!(g.state.players[&actor].inventory.slots[0], too_many);
    assert_eq!(g.wallet(PLAYER), 56);
    let v = g.state.entities.row(g.slot(K)).villager.as_ref().unwrap();
    assert!(
        v.inventory
            .iter()
            .flatten()
            .all(|s| s.item_id != too_many.item_id)
    );
    g.resident(K, 8, false);

    // Split the same goods and hand over the largest persistable stack.
    let one = stack(&g.state, "oak_planks", 1);
    let lot = stack(&g.state, "oak_planks", 64);
    let bag = &mut g.state.players.get_mut(&actor).unwrap().inventory.slots;
    bag[0] = lot.clone();
    bag[4] = one.clone();
    assert!(g.choose("load").contains("Loaded"));
    assert!(g.state.players[&actor].inventory.slots[0].is_empty());
    g.writer.flush().unwrap();
    let tick = g.state.tick;
    native_checkpoint(&mut g.state, &g.config, tick);
    g = g.reopen();
    g.rejoin();
    let v = g.state.entities.row(g.slot(K)).villager.as_ref().unwrap();
    assert_eq!(
        v.inventory.iter().flatten().filter(|s| **s == lot).count(),
        1
    );
    let actor = g.state.connections.entity_of(PLAYER).unwrap();
    assert_eq!(g.state.players[&actor].inventory.slots[4], one);
    let reply = g.choose("unload");
    assert!(reply.contains("returned"), "{reply}");
    let planks = |s: &mc_data::ItemStack| s.item_id == lot.item_id;
    assert_eq!(
        g.state.players[&actor]
            .inventory
            .slots
            .iter()
            .filter(|s| planks(s))
            .map(|s| s.count)
            .sum::<i32>(),
        65
    );
    let v = g.state.entities.row(g.slot(K)).villager.as_ref().unwrap();
    assert!(!v.inventory.iter().flatten().any(planks));
    g.resident(K, 8, false);
}

#[test]
fn full_inventory_and_social_sharing_do_not_consume_the_named_food_shipment() {
    let mut g = Game::village();
    let actor = g.state.connections.entity_of(PLAYER).unwrap();
    let mut bread = stack(&g.state, "bread", 48);
    bread.custom_name = Some("Expedition rations".into());
    g.state.players.get_mut(&actor).unwrap().inventory.slots[0] = bread.clone();
    g.hire("porter");
    assert!(g.choose("load").contains("Loaded"));
    let filler = stack(&g.state, "stone", 64);
    let bag = &mut g.state.players.get_mut(&actor).unwrap().inventory.slots[..36];
    for slot in bag.iter_mut().filter(|s| s.is_empty()) {
        *slot = filler.clone();
    }
    for _ in 0..25 {
        g.step(&[]);
    }
    let reply = g.choose("unload");
    assert!(reply.contains("Not enough room"), "{reply}");
    assert!(
        g.state
            .entities
            .row(g.slot(K))
            .villager
            .as_ref()
            .unwrap()
            .inventory
            .iter()
            .flatten()
            .any(|s| s == &bread)
    );
    g.writer.flush().unwrap();
    let tick = g.state.tick;
    native_checkpoint(&mut g.state, &g.config, tick);
    g = g.reopen();
    g.rejoin();
    let actor = g.state.connections.entity_of(PLAYER).unwrap();
    g.state.players.get_mut(&actor).unwrap().inventory.slots[7] = mc_data::ItemStack::EMPTY;
    let reply = g.choose("unload");
    assert!(reply.contains("returned"), "{reply}");
    assert_eq!(g.state.players[&actor].inventory.slots[7], bread);
    g.resident(K, 8, false);
}

#[test]
fn porter_keeps_the_route_past_an_unclaimed_job_until_dismissed() {
    use crate::settlements::allocator::tests::block;
    let mut g = Game::village();
    let other = g.slot(L);
    g.state
        .entities
        .row_mut(other)
        .villager
        .as_mut()
        .unwrap()
        .data
        .profession = mc_villager::VillagerProfession::Nitwit;
    g.hire("porter");
    let site = block(&g.state, "minecraft:composter", &[]);
    g.state.world.set_block(36, 201, 8, site);
    g.state.world.fold_overlay();
    for _ in 0..60 {
        g.step(&[]);
    }
    let k = g.state.entities.row(g.slot(K)).villager.as_ref().unwrap();
    assert!(k.job_site.is_none());
    assert_eq!(k.data.profession, mc_villager::VillagerProfession::None);
    assert!(g.choose("dismiss").contains("Contract ended"));
    for _ in 0..60 {
        g.step(&[]);
    }
    let k = g.state.entities.row(g.slot(K)).villager.as_ref().unwrap();
    assert_eq!(
        k.job_site,
        Some(BlockPos {
            x: 36,
            y: 201,
            z: 8
        })
    );
    assert_eq!(k.data.profession, mc_villager::VillagerProfession::Farmer);
}

#[test]
fn waiting_porter_never_seeks_a_seat_or_a_dead_spectating_or_cold_leader() {
    use crate::commands::GameMode;
    use crate::settlements::{allocator::tests::block, migration::target};

    let mut g = Game::village();
    g.hire("porter");
    let actor = g.state.connections.entity_of(PLAYER).unwrap();
    let wait = navigation::at(g.state.entities.pos(g.slot(K)));
    let leader = [43.5, 201.0, 7.5];
    g.stand(PLAYER, leader, 0.0);
    assert_eq!(target(&g.state, K), Some(navigation::at(leader)));
    g.state.players.get_mut(&actor).unwrap().game_mode = GameMode::Spectator;
    assert_eq!(target(&g.state, K), Some(wait));
    let player = g.state.players.get_mut(&actor).unwrap();
    player.game_mode = GameMode::Survival;
    player.vitals.health = 0.0;
    assert_eq!(target(&g.state, K), Some(wait));
    g.state.players.get_mut(&actor).unwrap().vitals.health = 20.0;
    g.stand(PLAYER, [512.5, 201.0, 7.5], 0.0);
    assert!(!g.state.world.is_active(32, 0));
    assert_eq!(target(&g.state, K), Some(wait));
    g.stand(PLAYER, [38.5, 201.0, 7.5], 0.0);
    assert_eq!(target(&g.state, K), Some(wait));

    let stair = block(&g.state, "minecraft:oak_stairs", &[("half", "bottom")]);
    g.state.world.set_block(36, 201, 8, stair);
    g.state
        .world
        .set_block(36, 204, 8, g.state.registry.states.stone);
    g.state.world.fold_overlay();
    g.state.day_time = 18000;
    for _ in 0..8 {
        g.step(&[]);
        let slot = g.slot(K);
        let v = g.state.entities.row(slot).villager.as_ref().unwrap();
        assert!(v.seat.is_none());
        assert_eq!(navigation::at(g.state.entities.pos(slot)), wait);
    }
    assert!(g.choose("dismiss").contains("Contract ended"));
    for _ in 0..8 {
        let v = g.state.entities.row(g.slot(K)).villager.as_ref().unwrap();
        if let Some(seat) = v.seat {
            assert_eq!([seat.x, seat.y, seat.z], [36, 201, 8]);
            return;
        }
        g.step(&[]);
    }
    panic!("released porter did not resume native resting");
}

#[test]
fn an_offer_is_neither_a_remote_nor_a_transferable_power_to_hire() {
    let mut g = Game::village();
    let mut stolen = g.button(PLAYER, K, "porter");
    let PlayerInput::DialogClick { connection, .. } = &mut stolen else {
        panic!()
    };
    *connection = NEIGHBOUR;
    assert!(g.step(&[stolen]).contains("no longer current"));
    let previous = g.button(PLAYER, K, "porter");
    let current = g.button(PLAYER, K, "colonist");
    assert!(g.step(&[previous]).contains("no longer current"));
    g.stand(PLAYER, HOME, 0.0);
    assert!(g.step(&[current]).contains("Come closer"));
    g.count_old(2);
    assert_eq!(g.wallet(PLAYER), 64);
    assert_eq!(g.wallet(NEIGHBOUR), 64);
}

#[test]
fn protection_added_after_the_offer_prevents_hire_without_charging() {
    let mut g = Game::village();
    let confirm = g.button(PLAYER, K, "colonist");
    g.state.plugins.set_domain(
        "towns",
        "player-zones",
        serde_json::json!({
            "residents": {
                "dimension": "minecraft:overworld",
                "minimum": [36.0, 200.0, 7.0],
                "maximum": [38.0, 204.0, 9.0],
                "allowed_actors": [OTHER.to_string()],
                "public_use": false
            }
        }),
    );
    crate::plugin_player::restore(&mut g.state).unwrap();
    let reply = g.step(&[confirm]);
    assert!(reply.contains("protected area"), "{reply}");
    g.count_old(2);
    assert_eq!(g.wallet(PLAYER), 64);
    let click = g.button(NEIGHBOUR, K, "porter");
    let reply = g.step(&[click]);
    assert!(reply.contains(&K.to_string()), "{reply}");
    g.count_old(1);
    assert_eq!(g.wallet(NEIGHBOUR), 56);
    g.resident(K, 8, false);
}

#[test]
fn family_and_payment_are_rechecked_after_the_offer() {
    let mut g = Game::village();
    let offer = g.button(PLAYER, K, "colonist");
    let partner = g.state.entities.body(g.slot(L)).id;
    let slot = g.slot(K);
    g.state
        .entities
        .row_mut(slot)
        .villager
        .as_mut()
        .unwrap()
        .partner = Some(partner);
    assert!(g.step(&[offer]).contains("unavailable"));
    g.count_old(2);
    assert_eq!(g.wallet(PLAYER), 64);
    g.state
        .entities
        .row_mut(slot)
        .villager
        .as_mut()
        .unwrap()
        .partner = None;
    let offer = g.button(PLAYER, K, "porter");
    let actor = g.state.connections.entity_of(PLAYER).unwrap();
    g.state.players.get_mut(&actor).unwrap().inventory.slots[3].count = 7;
    assert!(g.step(&[offer]).contains("need 8"));
    assert_eq!(g.wallet(PLAYER), 7);
    g.count_old(2);
}

#[test]
fn dismissing_after_land_keeps_the_plot_but_no_longer_sends_the_colonist() {
    let mut g = Game::village();
    g.hire("colonist");
    g.stand(PLAYER, HOME, 0.0);
    let reply = g.command(PLAYER, "charter buy Lug");
    assert_eq!(g.wallet(PLAYER), 40, "{reply}");
    g.stand(PLAYER, [39.0, 201.0, 7.0], 0.0);
    assert!(g.choose("dismiss").contains("Contract ended"));
    g = g.reopen();
    g.rejoin();
    assert!(g.command(PLAYER, "charter").contains("Lug"));
    g.resident(K, 8, false);
    g.stand(NEIGHBOUR, HOME, 0.0);
    g.command(NEIGHBOUR, "charter buy Intruder");
    assert_eq!(g.wallet(NEIGHBOUR), 64);
    assert_eq!(g.wallet(PLAYER), 40);
}

#[test]
fn both_exits_end_an_inspected_personal_journey_before_and_after_recovery() {
    use crate::settlements::migration::target;

    for (restart, dialog) in [(false, false), (false, true), (true, false), (true, true)] {
        let mut g = Game::village();
        g.hire("colonist");
        g.stand(PLAYER, HOME, -90.0);
        let purchase = g.command(PLAYER, "charter buy Lug");
        assert!(
            purchase.contains("/settlement charter cancel"),
            "{purchase}"
        );
        g.build_shell();
        let checked = g.furnish();
        assert!(
            checked.contains("House checked") && checked.contains("/settlement charter cancel"),
            "{checked}"
        );
        let goal = navigation::at(HOME);
        assert_eq!(target(&g.state, K), Some(goal));
        if restart {
            g.writer.flush().unwrap();
            let tick = g.state.tick;
            native_checkpoint(&mut g.state, &g.config, tick);
            g = g.reopen();
            g.rejoin();
        }
        let [x, y, z] = g.resident(K, 8, false);
        g.stand(PLAYER, [x, y, z - 1.5], 0.0);
        let status = g.command(PLAYER, "charter");
        assert!(status.contains("/settlement charter cancel"), "{status}");
        assert_eq!(target(&g.state, K), Some(goal));
        let dismiss = g.button(PLAYER, K, "dismiss");
        let result = if dialog {
            g.step(std::slice::from_ref(&dismiss))
        } else {
            g.command(PLAYER, "charter cancel")
        };
        assert!(
            result.contains("Contract ended"),
            "restart={restart} dialog={dialog}: {result}"
        );
        assert_eq!(target(&g.state, K), None);
        // An already open dialog cannot revoke the plot after dismissal.
        g.step(&[dismiss]);
        g = g.reopen();
        g.rejoin();
        assert_eq!(target(&g.state, K), None);
        let plot = g.state.settlements.charters.plot(OWNER).unwrap();
        assert!(plot.contract.is_none());
        assert_eq!(plot.name, NAME);
        let house = plot.house.unwrap();
        assert_eq!(house.goal, goal);
        assert_eq!(house.bounds.min, [6, 200, 6]);
        assert_eq!(house.bounds.max, [10, 203, 10]);
        let status = g.command(PLAYER, "charter");
        assert!(status.contains("charter hire"), "{status}");
        g.stand(NEIGHBOUR, HOME, 0.0);
        g.command(NEIGHBOUR, "charter buy Intruder");
        assert_eq!(g.wallet(NEIGHBOUR), 64);
        assert_eq!(g.wallet(PLAYER), 40);
        g.resident(K, 8, false);
        g.count_old(1);
    }
}

#[test]
fn employed_adult_refuses_personal_contract_but_normal_use_still_trades() {
    let mut g = Game::village();
    let slot = g.slot(K);
    let target = g.state.entities.body(slot).id;
    let v = g.state.entities.row_mut(slot).villager.as_mut().unwrap();
    v.data.profession = mc_villager::VillagerProfession::Farmer;
    v.xp = 2;
    assert!(g.step(&[g.talk(PLAYER, K)]).contains("unavailable"));
    let events = g.events(&[PlayerInput::InteractEntity {
        connection: PLAYER,
        target,
        hand: Hand::Main,
        location: [0.0; 3],
    }]);
    assert!(events.iter().any(|(who, changes)| {
        *who == PLAYER
            && changes
                .iter()
                .any(|c| matches!(c, PlayerChange::MerchantOffers { .. }))
    }));
    g.count_old(2);
    assert_eq!(g.wallet(PLAYER), 64);
}

#[test]
fn cancelled_trip_releases_both_parent_orders_and_the_same_uuid_on_restart() {
    let mut g = Game::village();
    g.hire("colonist");
    let id = g.state.entities.body(g.slot(K)).id;
    let slot = crate::settlements::allocator::tests::villager(&mut g.state, [36.5, 201.0, 7.5]);
    let other = g.state.entities.body(slot).id;
    for parents in [[id, other], [other, id]] {
        assert!(!crate::settlements::households::can_breed(
            &g.state, parents
        ));
    }
    assert!(
        g.command(PLAYER, "charter cancel")
            .contains("Contract ended")
    );
    for parents in [[id, other], [other, id]] {
        assert!(crate::settlements::households::can_breed(&g.state, parents));
    }
    g = g.reopen();
    g.rejoin();
    assert!(g.command(PLAYER, "charter").contains("Sneak"));
    assert_eq!(g.wallet(PLAYER), 56);
    g.resident(K, 8, false);
}

#[test]
fn infection_keeps_freight_and_pay_on_the_converted_body_not_in_a_contract_copy() {
    let mut g = Game::village();
    g.hire("porter");
    assert!(g.choose("load").contains("Loaded"));
    let collect = g.button(PLAYER, K, "unload");
    g.state.difficulty = mc_survival::Difficulty::Hard;
    let kind = g.state.registry.entity_type_id("minecraft:zombie").unwrap();
    let zombie = g.state.spawn_mob(kind, [36.5, 201.0, 8.5], 20.0);
    let slot = g.slot(K);
    assert!(crate::villager::conversion::infect(
        &mut g.state,
        slot,
        Some(zombie)
    ));
    let reply = g.step(&[collect]);
    assert!(!reply.contains("returned"));
    assert!(g.command(PLAYER, "charter").contains("Sneak"));
    g = g.reopen();
    g.rejoin();
    let v = g.state.entities.row(g.slot(K)).villager.as_ref().unwrap();
    assert!(v.conversion_time.is_some());
    let lot = stack(&g.state, "oak_planks", 64);
    assert_eq!(
        v.inventory.iter().flatten().filter(|s| **s == lot).count(),
        1
    );
    g.resident(K, 8, false);
    assert_eq!(g.wallet(PLAYER), 56);
}

#[test]
fn recovery_refuses_two_employers_for_one_resident() {
    let mut g = Game::new();
    let rows = [OWNER, OTHER]
        .into_iter()
        .map(|owner| {
            let entry = Entry::Party {
                owner,
                contract: Contract {
                    resident: K,
                    paid: LOCAL,
                    personal: true,
                },
                duty: if owner == OWNER {
                    Duty::Colonist
                } else {
                    Duty::Porter { cargo: None }
                },
            };
            let record =
                crate::native_checkpoint::record(g.state.tick, serde_json::to_vec(&entry).unwrap());
            (format!("{}{owner}", store::PREFIX), record)
        })
        .collect();
    let error =
        store::hydrate(&mut g.state, &rows, &crate::journal::Replay::default()).unwrap_err();
    assert!(error.to_string().contains("hired twice"), "{error}");
}

fn kill(g: &mut Game, resident: Uuid) -> Vec<EntityId> {
    let slot = g.slot(resident);
    g.state.merge_damage.push((
        slot,
        crate::tick::DamagePiece {
            physical: None,
            custom_armor: false,
            amount: 100.0,
            kind: mc_survival::DamageKind::GenericKill,
            source: None,
        },
    ));
    g.state.commit_merge_effects().2
}

#[test]
fn killed_porter_drops_the_real_shipment_once_without_replacement() {
    let mut g = Game::village();
    g.hire("porter");
    assert!(g.choose("load").contains("Loaded"));
    let collect = g.button(PLAYER, K, "unload");
    let drops = kill(&mut g, K);
    let lot = stack(&g.state, "oak_planks", 64);
    let wages = stack(&g.state, "emerald", 8);
    let goods: Vec<_> = drops
        .iter()
        .filter_map(|id| g.state.entities.slot_of(*id))
        .filter_map(|slot| g.state.entities.row(slot).item.as_ref())
        .collect();
    for stack in [&lot, &wages] {
        assert_eq!(goods.iter().filter(|s| s.full_stack() == *stack).count(), 1);
    }
    let reply = g.step(&[collect]);
    assert!(!reply.contains("returned"));
    assert!(g.command(PLAYER, "charter").contains("Sneak"));
    assert_eq!(g.wallet(PLAYER), 56);
    g.count_old(1);
}
