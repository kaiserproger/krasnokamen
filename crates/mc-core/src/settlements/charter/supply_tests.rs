//! A real paid journey, then the army screen. Only the initial civilians,
//! barracks, ground and player supplies are fixtures; both players are non-ops.
use super::*;
use crate::settlements::{army::Order, buildings::BuildingId};

fn cmd(connection: ConnectionId, words: &str) -> PlayerInput {
    PlayerInput::Command {
        connection,
        command: format!("settlement {words}"),
        permission_level: 0,
    }
}

fn freight(state: &TickState) -> mc_data::ItemStack {
    let mut lot = stack(state, "oak_planks", 64);
    lot.custom_name = Some("Company tents".into());
    lot
}

impl Game {
    fn quartermaster() -> Self {
        let mut g = Self::village();
        let actor = g.state.connections.entity_of(PLAYER).unwrap();
        let lot = freight(&g.state);
        g.state.players.get_mut(&actor).unwrap().inventory.slots[0] = lot;
        g.hire("porter");
        assert!(g.choose("load").contains("Loaded"));
        g = g.lead(false);
        let id = g.state.settlements.find("Old").unwrap().id;
        let town = g.state.settlements.get_mut(id).unwrap();
        let barracks = BuildingId((id.0 << 32) | 1);
        town.building_sequence = 1;
        town.buildings.insert(
            barracks,
            buildings::Building {
                id: barracks,
                settlement: id,
                kind: BuildingKind::Barracks,
                level: 1,
                bounds: ScriptWorldBounds::new([39, 200, 6], [43, 203, 10]).unwrap(),
                work_points: vec![],
                revision: 1,
                natural_zone: false,
            },
        );
        g.stand(NEIGHBOUR, [42.5, 201.0, 9.5], 0.0);
        let reply = g.command(NEIGHBOUR, "army recruit");
        assert!(reply.contains(&L.to_string()), "{reply}");
        assert!(
            g.command(NEIGHBOUR, "army order all guard")
                .contains("Ordered 1")
        );
        g.appoint();
        g.custody(K);
        g
    }

    fn appoint(&mut self) {
        self.command(NEIGHBOUR, "invite Old Player1 manager");
        self.command(PLAYER, "accept Old");
        assert!(
            self.state
                .settlements
                .find("Old")
                .unwrap()
                .can_manage(&OWNER.to_string(), false)
        );
    }

    fn soldier_button(&mut self, action: &str) -> PlayerInput {
        let mut input = cmd(PLAYER, "menu army");
        for id in ["settlement/army_soldier", action] {
            let events = self.events(&[input]);
            let dialog = events
                .iter()
                .filter(|(who, _)| *who == PLAYER)
                .flat_map(|(_, changes)| changes)
                .find_map(|change| match change {
                    PlayerChange::ShowDialog { dialog } => Some(dialog),
                    _ => None,
                })
                .expect("army menu for the accepted manager");
            input = press_id(PLAYER, dialog, format!("krasnokamen:{id}"));
        }
        input
    }

    fn send_porter(&mut self) -> PlayerInput {
        let click = self.soldier_button("charter/supply");
        let reply = self.step(std::slice::from_ref(&click));
        assert!(
            reply.contains(&L.to_string()) && reply.contains(&K.to_string()),
            "{reply}"
        );
        self.custody(K);
        click
    }

    fn custody(&self, holder: Uuid) {
        let lot = freight(&self.state);
        for uuid in [K, L] {
            let v = self
                .state
                .entities
                .row(self.slot(uuid))
                .villager
                .as_ref()
                .unwrap();
            assert_eq!(
                v.inventory.iter().flatten().filter(|s| **s == lot).count(),
                usize::from(uuid == holder)
            );
            if uuid == K {
                assert!(v.soldier.is_none());
                self.resident(K, 8, false);
            }
        }
        if let Some(actor) = self.state.connections.entity_of(PLAYER) {
            assert_eq!(self.wallet(PLAYER), 56);
            let bag = &self.state.players[&actor].inventory.slots;
            assert_eq!(
                bag.iter().filter(|s| **s == lot).count(),
                usize::from(holder == OWNER)
            );
        }
    }

    fn walk(&mut self, destination: Uuid) {
        let start = self.resident(K, 8, false);
        let mut last = start;
        for _ in 0..400 {
            self.step(&[]);
            let now = self.resident(K, 8, false);
            assert!(
                navigation::distance(now, last) < 1.0,
                "teleport: {last:?} -> {now:?}"
            );
            last = now;
            let goal = self.state.entities.pos(self.slot(destination));
            if navigation::distance(now, goal) <= 4.0 {
                assert!(
                    navigation::distance(now, start) > 9.0,
                    "no journey: {start:?} -> {now:?}"
                );
                return;
            }
        }
        panic!(
            "porter stopped at {last:?}, destination {:?}",
            self.state.entities.pos(self.slot(destination))
        );
    }
}

#[test]
fn army_porter_tracks_a_soldier_after_orders_and_restart_and_delivers_once() {
    let mut g = Game::quartermaster();
    let click = g.send_porter();
    assert!(
        g.step(std::slice::from_ref(&click))
            .contains("no longer current")
    );
    let status = g.command(PLAYER, "charter");
    assert!(
        status.contains("Old") && status.contains(&L.to_string()) && status.contains("oak_planks"),
        "{status}"
    );
    g.step(&[PlayerInput::SetLocale {
        connection: PLAYER,
        locale: "ru_ru".into(),
    }]);
    let status = g.command(PLAYER, "charter");
    assert!(
        status.contains("снабжен") && status.contains(&L.to_string()),
        "{status}"
    );
    // A different commander moves the post; neither order points to the payer.
    g.stand(NEIGHBOUR, [44.5, 201.0, 7.5], 0.0);
    assert!(
        g.command(NEIGHBOUR, "army order all guard")
            .contains("Ordered 1")
    );
    assert!(g.state.entities.pos(g.slot(OWNER))[0] < 21.0);
    g = g.reopen();
    g.custody(K);
    let v = g.state.entities.row(g.slot(L)).villager.as_ref().unwrap();
    assert_eq!(
        v.soldier.as_ref().unwrap().order,
        Order::Guard([44, 201, 7])
    );
    // Fold the active contract, then finish the walk while the employer is offline.
    let tick = g.state.tick;
    native_checkpoint(&mut g.state, &g.config, tick);
    g = g.reopen();
    g.custody(K);
    g.walk(L);
    g.step(&[]);
    g.custody(L);
    g = g.reopen();
    g.rejoin();
    g.custody(L);
    assert!(g.step(&[click]).contains("no longer current"));
    assert!(g.command(PLAYER, "charter").contains("follows you"));
    g.custody(L);
}

#[test]
fn army_porter_rejects_stolen_and_reissued_grants_then_returns_the_same_lot() {
    let mut g = Game::quartermaster();
    let quote = g.soldier_button("charter/supply");
    let mut stolen = quote.clone();
    let PlayerInput::DialogClick { connection, .. } = &mut stolen else {
        panic!()
    };
    *connection = NEIGHBOUR;
    assert!(g.step(&[stolen]).contains("no longer current"));
    g.command(NEIGHBOUR, "revoke Old Player1");
    g.appoint();
    assert!(g.step(&[quote]).contains("no longer current"));
    g.send_porter();
    for _ in 0..55 {
        g.step(&[]);
    }
    g.custody(K);
    let reply = g.command(NEIGHBOUR, "demote Old Player1");
    assert!(reply.contains("returning"), "{reply}");
    g = g.reopen();
    g.rejoin();
    g.walk(OWNER);
    g.custody(K);
    assert!(g.choose("unload").contains("returned"));
    g = g.reopen();
    g.rejoin();
    g.custody(OWNER);
}

#[test]
fn army_porter_recall_return_and_dismissal_end_the_trip_not_the_hire() {
    let mut g = Game::quartermaster();
    g.send_porter();
    let recall = g.soldier_button("charter/recall");
    assert!(g.step(std::slice::from_ref(&recall)).contains("returning"));
    g.send_porter();
    assert!(g.step(&[recall]).contains("no longer current"));
    // Both inputs in one tick: returning and immediately going on duty again
    // must not revive the cancelled shipment.
    for command in [
        "army order all return".to_owned(),
        format!("army dismiss {L}"),
    ] {
        let next = if command.ends_with("return") {
            "army order all guard"
        } else {
            "army recruit"
        };
        g.step(&[cmd(NEIGHBOUR, &command), cmd(NEIGHBOUR, next)]);
        let status = g.command(PLAYER, "charter");
        assert!(!status.contains(&L.to_string()), "{status}");
        g.custody(K);
        if next.ends_with("guard") {
            g.send_porter();
        }
    }
    g = g.reopen();
    g.rejoin();
    g.custody(K);
    assert!(
        g.command(PLAYER, "charter cancel")
            .contains("before dismissal")
    );
}

#[test]
fn old_supply_button_cannot_address_a_dismissed_and_recruited_again_soldier() {
    let mut g = Game::quartermaster();
    let old = g.soldier_button("charter/supply");
    let reply = g.step(&[
        cmd(NEIGHBOUR, &format!("army dismiss {L}")),
        cmd(NEIGHBOUR, "army recruit"),
        old,
    ]);
    assert!(
        reply.contains("Dismissed") && reply.contains("Recruited"),
        "{reply}"
    );
    assert!(reply.contains("no longer current"), "{reply}");
    g.custody(K);
    assert!(!g.command(PLAYER, "charter").contains(&L.to_string()));
}

#[test]
fn army_porter_keeps_the_whole_lot_when_the_bag_fills_or_the_town_dissolves() {
    let mut g = Game::quartermaster();
    g.send_porter();
    let soldier = g.slot(L);
    let stone = stack(&g.state, "stone", 64);
    let bag = &mut g
        .state
        .entities
        .row_mut(soldier)
        .villager
        .as_mut()
        .unwrap()
        .inventory;
    bag.fill(Some(stone));
    let mut matching = freight(&g.state);
    matching.count = 60;
    g.state
        .entities
        .row_mut(soldier)
        .villager
        .as_mut()
        .unwrap()
        .inventory[3] = Some(matching.clone());
    g.walk(L);
    g.step(&[]);
    g.custody(K);
    assert_eq!(
        g.state
            .entities
            .row(g.slot(L))
            .villager
            .as_ref()
            .unwrap()
            .inventory[3],
        Some(matching)
    );
    g.walk(OWNER);
    g.send_porter();
    let reply = g.command(NEIGHBOUR, "remove Old");
    assert!(
        reply.contains("Removed Old") && reply.contains("returning"),
        "{reply}"
    );
    assert!(g.choose("unload").contains("returned"));
    g = g.reopen();
    g.rejoin();
    g.custody(OWNER);
}

#[test]
fn only_the_live_recipient_can_take_a_shipment_and_a_dead_porter_drops_it_once() {
    let mut g = Game::quartermaster();
    g.send_porter();
    kill(&mut g, L);
    assert!(g.step(&[]).contains("returning"));
    assert!(!g.command(PLAYER, "charter").contains(&L.to_string()));
    assert!(g.choose("unload").contains("returned"));

    let mut g = Game::quartermaster();
    g.send_porter();
    let drops = kill(&mut g, K);
    let lot = freight(&g.state);
    assert_eq!(
        drops
            .iter()
            .filter_map(|&id| g.state.entities.slot_of(id))
            .filter_map(|s| g.state.entities.row(s).item.as_ref())
            .filter(|s| s.full_stack() == lot)
            .count(),
        1
    );
    assert!(g.command(PLAYER, "charter").contains("contract has ended"));
    assert!(g.command(PLAYER, "charter").contains("Sneak"));
    let v = g.state.entities.row(g.slot(L)).villager.as_ref().unwrap();
    assert!(v.inventory.iter().all(Option::is_none));
}
