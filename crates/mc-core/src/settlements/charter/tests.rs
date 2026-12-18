//! Two ordinary players on a bare, ticketed test floor. The house is built
//! with Survival UseItemOn, not a blueprint, a bounds command or set_block.
use super::*;
use crate::CoreConfig;
use crate::boundary::{ChunkPos, PlayerChange, PlayerInput};
use crate::crafter::tests::stack;
use crate::dimensions::Dimension;
use crate::journal::JournalWriter;
use crate::settlements::autonomy::tests::native_checkpoint;
use mc_domain::{DigAction, Hand};

#[path = "personal_tests.rs"]
mod personal;

const PLAYER: ConnectionId = ConnectionId(1);
const NEIGHBOUR: ConnectionId = ConnectionId(2);
const OWNER: Uuid = Uuid::from_u128(40);
const OTHER: Uuid = Uuid::from_u128(41);
const HOME: [f64; 3] = [8.5, 201.0, 8.5];
const NAME: &str = "Lug";

struct Game {
    state: TickState,
    writer: JournalWriter,
    config: CoreConfig,
    _dir: tempfile::TempDir,
}

fn load(config: &CoreConfig) -> TickState {
    let mut state = crate::core::recover_dimension_state(config, Dimension::Overworld).unwrap();
    for x in 0..3 {
        state
            .tickets
            .insert(format!("floor-{x}"), (ChunkPos { x, z: 0 }, 0));
    }
    state.world.ensure_blocking(&state.desired_chunks());
    state.refresh_active_chunks(state.tick);
    state
}

fn join(connection: ConnectionId, uuid: Uuid) -> PlayerInput {
    PlayerInput::Join {
        connection,
        uuid,
        name: format!("Player{}", connection.0),
        permission_level: 0,
    }
}

impl Game {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let mut config = CoreConfig::new(dir.path().into(), 42);
        config.view_distance = 0;
        config.simulation_distance = 0;
        config.spawn_protection = 0;
        let mut state = load(&config);
        state.world.set_world_spawn([8, 201, 8], [0.0; 2]);
        for x in 0..48 {
            for z in 0..16 {
                state
                    .world
                    .set_block(x, 200, z, state.registry.states.stone);
                for y in 201..=205 {
                    state.world.set_block(x, y, z, state.registry.states.air);
                }
            }
        }
        state.world.fold_overlay();
        crate::tick::run_tick(&mut state, &[join(PLAYER, OWNER), join(NEIGHBOUR, OTHER)]);
        for connection in [PLAYER, NEIGHBOUR] {
            let actor = state.connections.entity_of(connection).unwrap();
            assert_eq!(
                state.players[&actor].game_mode,
                crate::commands::GameMode::Survival
            );
            let slots = [
                stack(&state, "oak_planks", 64),
                stack(&state, "oak_door", 1),
                stack(&state, "red_bed", 1),
                stack(&state, "emerald", 64),
            ];
            state.players.get_mut(&actor).unwrap().inventory.slots[..4].clone_from_slice(&slots);
            let slot = state.entities.slot_of(actor).unwrap();
            state.entities.set_pos(slot, HOME);
            state.entities.set_ground(slot, true);
            let teleport_id = state.players[&actor].awaiting_teleport.unwrap();
            crate::tick::run_tick(
                &mut state,
                &[PlayerInput::ConfirmTeleport {
                    connection,
                    teleport_id,
                }],
            );
        }
        let tick = state.tick;
        native_checkpoint(&mut state, &config, tick);
        let writer = JournalWriter::open_test(dir.path(), 1).unwrap();
        Self {
            state,
            writer,
            config,
            _dir: dir,
        }
    }

    fn events(&mut self, inputs: &[PlayerInput]) -> Vec<(ConnectionId, Vec<PlayerChange>)> {
        let (out, drains, _) = crate::tick::run_tick(&mut self.state, inputs);
        let entries = crate::core::journal_entries_for_tick(&mut self.state, &out).unwrap();
        self.writer.append(out.tick, out.tick, &entries).unwrap();
        drains
    }

    fn step(&mut self, inputs: &[PlayerInput]) -> String {
        self.events(inputs)
            .into_iter()
            .flat_map(|(_, changes)| changes)
            .filter_map(|change| {
                if let PlayerChange::Chat { message } = change {
                    Some(message)
                } else {
                    None
                }
            })
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn command(&mut self, connection: ConnectionId, words: &str) -> String {
        self.step(&[PlayerInput::Command {
            connection,
            command: format!("settlement {words}"),
            permission_level: 0,
        }])
    }

    fn wallet(&self, connection: ConnectionId) -> i32 {
        let actor = self.state.connections.entity_of(connection).unwrap();
        let emerald = stack(&self.state, "emerald", 1).item_id;
        self.state.players[&actor]
            .inventory
            .slots
            .iter()
            .filter(|s| s.item_id == emerald)
            .map(|s| s.count)
            .sum()
    }

    fn stand(&mut self, connection: ConnectionId, pos: [f64; 3], yaw: f32) {
        let actor = self.state.connections.entity_of(connection).unwrap();
        let slot = self.state.entities.slot_of(actor).unwrap();
        self.state.entities.set_pos(slot, pos);
        self.state.entities.set_rot(slot, yaw, 0.0);
        self.state.entities.set_ground(slot, true);
    }

    fn place(&mut self, x: i32, y: i32, z: i32, face: u8) {
        self.step(&[PlayerInput::UseItemOn {
            connection: PLAYER,
            hand: Hand::Main,
            position: BlockPos { x, y, z },
            face,
            cursor: [0.5; 3],
            sequence: self.state.tick as i32,
        }]);
    }

    fn build_shell(&mut self) {
        self.stand(NEIGHBOUR, [3.5, 201.0, 8.5], 0.0);
        self.stand(PLAYER, HOME, -90.0);
        for x in 6..=10 {
            for z in 6..=10 {
                if (x == 6 || x == 10 || z == 6 || z == 10) && (x, z) != (10, 8) {
                    for y in 200..203 {
                        self.place(x, y, z, 1);
                    }
                }
            }
        }
        for z in 7..=9 {
            for x in 6..9 {
                self.place(x, 203, z, 5);
            }
        }
        self.place(9, 203, 8, 5);
        self.step(&[PlayerInput::SelectSlot {
            connection: PLAYER,
            slot: 1,
        }]);
        self.place(10, 200, 8, 1);
        let actor = self.state.connections.entity_of(PLAYER).unwrap();
        assert_eq!(self.state.players[&actor].inventory.slots[0].count, 9);
        assert!(
            self.state.players[&actor].inventory.slots[1].is_empty(),
            "door blocked; travellers: {:?}",
            travellers(&self.state.settlements)
                .filter_map(|id| self.state.entities.slot_of_uuid(id))
                .map(|slot| self.state.entities.pos(slot))
                .collect::<Vec<_>>()
        );
        let reason = self.command(PLAYER, "charter house");
        assert!(reason.contains("beds"), "missing bed: {reason}");
    }

    fn furnish(&mut self) -> String {
        let actor = self.state.connections.entity_of(PLAYER).unwrap();
        self.stand(PLAYER, HOME, 0.0);
        self.step(&[PlayerInput::SelectSlot {
            connection: PLAYER,
            slot: 2,
        }]);
        self.place(7, 200, 7, 1);
        assert!(self.state.players[&actor].inventory.slots[2].is_empty());
        self.command(PLAYER, "charter house")
    }

    fn build(&mut self) {
        self.build_shell();
        self.command(PLAYER, "charter outside");
        assert_eq!(self.wallet(PLAYER), 48);
        assert_eq!(self.villagers(), 0, "no arrival without a bed");
        let reply = self.furnish();
        assert!(reply.contains("hire"), "house: {reply}");
        assert!(self.state.settlements.records().next().is_none());
    }

    fn villagers(&self) -> usize {
        self.state
            .entities
            .slots()
            .filter(|&s| self.state.entities.row(s).villager.is_some())
            .count()
    }

    fn resident(&self, resident: Uuid, paid: i32, member: bool) -> [f64; 3] {
        let state = &self.state;
        let slot = state
            .entities
            .slot_of_uuid(resident)
            .expect("same native colonist");
        let v = state.entities.row(slot).villager.as_ref().unwrap();
        let emerald = stack(state, "emerald", 1).item_id;
        let money = v
            .inventory
            .iter()
            .flatten()
            .filter(|s| s.item_id == emerald)
            .map(|s| s.count)
            .sum::<i32>();
        assert_eq!(money, paid, "real pay on the same body");
        if member {
            let town = state.settlements.find(NAME).unwrap();
            assert_eq!(v.settlement, Some(town.id));
            assert_eq!(town.owner, Some(OWNER.to_string()));
            assert_eq!(town.anchor, [8, 201, 8]);
            assert_eq!(state.settlements.member_count(town.id), 1);
            let building = town.buildings.values().next().unwrap();
            assert_eq!(building.kind, BuildingKind::House);
            assert_eq!(building.bounds.min, [6, 200, 6]);
            assert_eq!(building.bounds.max, [10, 203, 10]);
            assert_eq!(town.buildings.len(), 1);
            assert!(buildings::inside(
                building.bounds,
                state.entities.pos(slot).map(|v| v.floor() as i32)
            ));
        } else {
            assert_eq!(v.settlement, None);
            assert!(
                state.settlements.find(NAME).is_none(),
                "registered before arrival"
            );
        }
        state.entities.pos(slot)
    }

    fn reopen(self) -> Self {
        let Self {
            state,
            mut writer,
            config,
            _dir,
        } = self;
        writer.flush().unwrap();
        drop(writer);
        drop(state);
        let state = load(&config);
        let writer = JournalWriter::open_test(&config.world_dir, 1).unwrap();
        Self {
            state,
            writer,
            config,
            _dir,
        }
    }

    fn rejoin(&mut self) {
        self.step(&[join(PLAYER, OWNER), join(NEIGHBOUR, OTHER)]);
        for connection in [PLAYER, NEIGHBOUR] {
            let actor = self.state.connections.entity_of(connection).unwrap();
            let teleport_id = self.state.players[&actor].awaiting_teleport.unwrap();
            self.step(&[PlayerInput::ConfirmTeleport {
                connection,
                teleport_id,
            }]);
        }
    }

    fn buy_and_build(mut self) -> Self {
        assert!(self.state.settlements.records().next().is_none());
        let reply = self.command(PLAYER, "charter buy Lug");
        assert_eq!(self.wallet(PLAYER), 48, "land: {reply}");
        self.command(PLAYER, "charter buy Lug");
        assert_eq!(self.wallet(PLAYER), 48);
        self = self.reopen();
        self.rejoin();
        self.stand(NEIGHBOUR, HOME, 0.0);
        self.command(NEIGHBOUR, "charter buy Intruder");
        self.command(NEIGHBOUR, "create Intruder 4");
        assert_eq!(self.wallet(NEIGHBOUR), 64, "occupied site never charged");
        assert_eq!(self.wallet(PLAYER), 48);
        self.build();
        self
    }

    fn escort(mut self, resident: Uuid, paid: i32, people: usize) {
        // Both local and outside hires must remain legible to the original
        // strict plot reader. Use an actual native checkpoint row.
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct LegacyContract {
            resident: Uuid,
            paid: u32,
        }
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct LegacyPlot {
            owner: Uuid,
            name: String,
            anchor: [i32; 3],
            house: House,
            contract: LegacyContract,
        }
        let mut rows = BTreeMap::new();
        store::checkpoint_rows(&self.state, self.state.tick, &mut rows).unwrap();
        let row = &rows[&format!("{}{OWNER}", store::PREFIX)];
        let old: LegacyPlot = serde_json::from_slice(&row.payload).unwrap();
        assert_eq!(old.owner, OWNER);
        assert_eq!(old.name, NAME);
        assert_eq!(old.anchor, [8, 201, 8]);
        assert_eq!(old.house.goal, navigation::at(HOME));
        assert_eq!(old.contract.resident, resident);
        assert_eq!(old.contract.paid, paid as u32);
        let refused = self.command(PLAYER, "charter cancel");
        assert!(refused.contains("already on the way"), "{refused}");
        let start = self.resident(resident, paid, false);
        assert!(start[0] > 24.0, "starts outside the house: {start:?}");
        assert_eq!(self.wallet(PLAYER), 48 - paid);
        self.stand(PLAYER, [12.5, 201.0, 6.5], 0.0);
        let mut previous = start;
        for _ in 0..180 {
            self.step(&[]);
            let pos = self.resident(resident, paid, false);
            assert!(
                navigation::distance(previous, pos) < 1.0,
                "teleport {previous:?} -> {pos:?}"
            );
            previous = pos;
            if pos[0] < start[0] - 3.0 {
                break;
            }
        }
        assert!(
            previous[0] < start[0] - 3.0,
            "no physical departure: {previous:?}"
        );
        // Local: replay the entire payroll / departure from WAL. Outside:
        // checkpoint an active journey, then recover its intra-chunk WAL step.
        if people == 1 {
            self.writer.flush().unwrap();
            let tick = self.state.tick;
            native_checkpoint(&mut self.state, &self.config, tick);
        }
        for _ in 0..12 {
            self.step(&[]);
        }
        let middle = self.resident(resident, paid, false);
        assert!(middle[0] < previous[0] && middle[0] > 12.0, "{middle:?}");
        self = self.reopen();
        assert_eq!(
            self.resident(resident, paid, false),
            middle,
            "WAL must not rewind the walk"
        );
        self.rejoin();
        self.command(PLAYER, "charter outside");
        self.command(PLAYER, "charter hire");
        let refused = self.command(PLAYER, "charter cancel");
        assert!(refused.contains("already on the way"), "{refused}");
        self.command(NEIGHBOUR, "create Intruder 4");
        assert!(self.state.settlements.find("Intruder").is_none());
        assert_eq!(self.wallet(PLAYER), 48 - paid);
        assert_eq!(self.villagers(), people);
        previous = self.resident(resident, paid, false);
        for _ in 0..600 {
            self.step(&[]);
            let arrived = self.state.settlements.find(NAME).is_some();
            let pos = self.resident(resident, paid, arrived);
            assert!(
                navigation::distance(previous, pos) < 1.0,
                "teleport {previous:?} -> {pos:?}"
            );
            previous = pos;
            if arrived {
                break;
            }
        }
        assert!(
            self.state.settlements.find(NAME).is_some(),
            "stopped at {previous:?}"
        );
        self = self.reopen();
        self.resident(resident, paid, true);
        self.rejoin();
        self.command(PLAYER, "charter outside");
        self.command(PLAYER, "charter buy Lug");
        assert_eq!(self.wallet(PLAYER), 48 - paid);
        assert_eq!(self.villagers(), people);
        assert_eq!(
            self.state
                .settlements
                .records()
                .filter(|t| t.name == NAME)
                .count(),
            1
        );
    }
}

#[test]
fn charterless_checkpoint_refuses_unknown_domains_and_bad_owners_before_first_purchase() {
    use crate::native_checkpoint::{record, tests::fixture_store};
    use mc_world::native::{NativeCheckpoint, NativeError};

    let mut game = Game::new().reopen();
    game.rejoin();
    assert_eq!(game.wallet(PLAYER), 64);
    {
        let store = fixture_store(&game.config).unwrap();
        let mut image = store.read_checkpoint().unwrap();
        assert!(!image.globals.keys().any(|k| k.starts_with(store::PREFIX)));
        let claim = Claim {
            owner: OWNER,
            name: NAME.into(),
            anchor: [8, 201, 8],
            house: None,
            contract: None,
            recheck_at: 0,
        };
        let row = record(image.tick, serde_json::to_vec(&claim).unwrap());
        let attempt = |globals: &BTreeMap<_, _>| {
            store.commit_checkpoint(
                NativeCheckpoint {
                    previous_tick: image.tick,
                    tick: image.tick,
                    chunks: &[],
                    entities: &[],
                    players: &[],
                    globals,
                },
                &game.state.registry.blocks,
                &game.state.registry.items,
            )
        };
        for key in [
            "unknown-domain".to_string(),
            format!("settlement_charter_extra/{OWNER}"),
            format!("settlement_charter/{}", OWNER.simple()),
            format!("settlement_charter/{OWNER}/extra"),
            format!("settlement_charter/{OTHER}"),
        ] {
            image.globals.insert(key.clone(), row.clone());
            let error = attempt(&image.globals).unwrap_err();
            if !key.starts_with(store::PREFIX) {
                assert!(
                    matches!(error, NativeError::GlobalDomains),
                    "{key}: {error}"
                );
            }
            image.globals.remove(&key);
        }
        let key = format!("settlement_charter/{OWNER}");
        let mut stale = row;
        stale.captured_tick -= 1;
        image.globals.insert(key.clone(), stale);
        assert!(attempt(&image.globals).is_err());
        image.globals.remove(&key);
        assert_eq!(store.read_checkpoint().unwrap().globals, image.globals);
    }
    game.command(PLAYER, "charter buy Lug");
    game = game.reopen();
    game.rejoin();
    assert_eq!(game.wallet(PLAYER), 48);
    game.command(PLAYER, "charter cancel");
    game = game.reopen();
    game.rejoin();
    game.stand(NEIGHBOUR, HOME, 0.0);
    game.command(NEIGHBOUR, "charter buy Lug");
    assert_eq!(game.wallet(NEIGHBOUR), 48, "land and name released");
    assert_eq!(
        game.wallet(PLAYER),
        48,
        "the original levy is non-refundable"
    );
    assert!(game.state.settlements.records().next().is_none());
}

#[test]
fn local_volunteer_leaves_another_town_with_pay_walks_and_founds_only_on_arrival() {
    let mut game = Game::new().buy_and_build();
    let old = game
        .state
        .settlements
        .create(
            &mut game.state.settlement_sequence,
            "Old".into(),
            OTHER.to_string(),
            [38, 201, 8],
            4,
        )
        .unwrap();
    // Existing independent adults. Stable identities give one declining and
    // one willing volunteer; no decision, journey or account is injected.
    let unwilling = Uuid::from_u128(1 << 27);
    let willing = Uuid::from_u128((1 << 99) + (1 << 27));
    for (resident, x) in [(unwilling, 39.5), (willing, 37.5)] {
        let slot = crate::settlements::allocator::tests::villager(&mut game.state, [x, 201.0, 8.5]);
        game.state.entities.set_uuid(slot, resident);
        let id = game.state.entities.body(slot).id;
        crate::settlements::bind(&mut game.state, old, id).unwrap();
    }
    game.stand(PLAYER, [38.5, 201.0, 6.5], 0.0);
    for _ in 0..2 {
        let reply = game.command(PLAYER, &format!("charter hire {unwilling}"));
        assert!(reply.contains("Declined"), "{reply}");
        assert_eq!(game.wallet(PLAYER), 48);
        assert_eq!(game.state.settlements.member_count(old), 2);
    }
    let reply = game.command(PLAYER, &format!("charter hire {willing}"));
    assert_eq!(game.state.settlements.member_count(old), 1, "{reply}");
    assert_eq!(
        game.state.settlements.get(old).unwrap().owner,
        Some(OTHER.to_string())
    );
    game.escort(willing, 8, 2);
}

#[test]
fn empty_wallet_and_declined_outside_offer_leave_no_phantom_resident_or_land() {
    let mut game = Game::new().buy_and_build();
    for balance in [32, 16, 0] {
        game.command(PLAYER, "charter cancel");
        game.command(PLAYER, "charter buy Lug");
        assert_eq!(game.wallet(PLAYER), balance);
    }
    let ready = game.command(PLAYER, "charter house");
    assert!(ready.contains("hire"), "{ready}");
    let refused = game.command(PLAYER, "charter outside");
    assert!(refused.contains("emerald"), "{refused}");
    assert_eq!(game.villagers(), 0);
    game.command(PLAYER, "charter cancel");
    game.command(PLAYER, "charter buy Lug");

    // The neighbour must be able to buy the same plot: failing to pay the
    // land fee must not leave a reservation. This player's first offer loses.
    game.stand(PLAYER, [3.5, 201.0, 8.5], 0.0);
    game.stand(NEIGHBOUR, HOME, 0.0);
    game.command(NEIGHBOUR, "charter buy Lug");
    assert_eq!(game.wallet(NEIGHBOUR), 48);
    game.command(NEIGHBOUR, "charter house");
    game.step(&[PlayerInput::SetLocale {
        connection: NEIGHBOUR,
        locale: "ru_ru".into(),
    }]);
    let refusal = game.command(NEIGHBOUR, "charter outside");
    assert!(refusal.contains("Отказ"), "{refusal}");
    game = game.reopen();
    game.rejoin();
    let again = game.command(NEIGHBOUR, "charter outside");
    assert!(again.contains("Declined"), "{again}");
    assert_eq!(game.wallet(PLAYER), 0);
    assert_eq!(game.wallet(NEIGHBOUR), 48);
    assert_eq!(game.villagers(), 0);
    assert!(game.state.settlements.records().next().is_none());
}

#[test]
fn local_supersedes_outside_and_waits_for_survival_roof_repair_without_another_wage() {
    let mut game = Game::new().buy_and_build();
    let willing = Uuid::from_u128((1 << 99) + (1 << 27));
    let slot = crate::settlements::allocator::tests::villager(&mut game.state, [31.5, 201.0, 8.5]);
    game.state.entities.set_uuid(slot, willing);
    let refused = game.command(PLAYER, "charter outside");
    assert_eq!(game.villagers(), 1, "{refused}");
    assert_eq!(game.wallet(PLAYER), 48);
    game.stand(PLAYER, [31.5, 201.0, 6.5], 0.0);
    let accepted = game.command(PLAYER, "charter hire");
    assert_eq!(game.wallet(PLAYER), 40, "{accepted}");

    // Remove a roof plank after consent, while the colonist is on the road.
    game.stand(PLAYER, HOME, 0.0);
    let roof = BlockPos { x: 8, y: 203, z: 8 };
    let plank = game.state.world.block_at(roof.x, roof.y, roof.z).unwrap();
    if game.state.registry.mining.destroy_speed(plank).is_none() {
        std::sync::Arc::make_mut(&mut game.state.registry).mining = mc_data::block_mining::load(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../data/vanilla/reports/block_mining.json"),
        )
        .unwrap();
    }
    let dig = |action, sequence| PlayerInput::Dig {
        connection: PLAYER,
        position: roof,
        action,
        face: 0,
        sequence,
    };
    game.step(&[dig(DigAction::Start, 100)]);
    let finish = dig(DigAction::Finish, 101);
    let actor = game.state.connections.entity_of(PLAYER).unwrap();
    for _ in 0..100 {
        if crate::tick::plan_client_build(&game.state, actor, &finish).is_some() {
            break;
        }
        game.step(&[]);
    }
    game.step(&[finish]);
    assert_eq!(
        game.state.world.block_at(roof.x, roof.y, roof.z),
        Some(game.state.registry.states.air)
    );
    game.stand(PLAYER, [12.5, 201.0, 6.5], 0.0);
    let goal = navigation::at(HOME);
    for _ in 0..500 {
        game.step(&[]);
        if navigation::at(game.resident(willing, 8, false)) == goal {
            break;
        }
    }
    assert_eq!(navigation::at(game.resident(willing, 8, false)), goal);
    for _ in 0..25 {
        game.step(&[]);
    }
    game.resident(willing, 8, false);

    game.stand(PLAYER, [8.5, 201.0, 9.5], 0.0);
    game.step(&[PlayerInput::SelectSlot {
        connection: PLAYER,
        slot: 0,
    }]);
    game.place(7, 203, 8, 5);
    assert_eq!(
        game.state.world.block_at(roof.x, roof.y, roof.z),
        Some(plank)
    );
    for _ in 0..100 {
        if game.state.settlements.find(NAME).is_some() {
            break;
        }
        game.step(&[]);
    }
    game.resident(willing, 8, true);
    assert_eq!(game.villagers(), 1);
    assert_eq!(game.wallet(PLAYER), 40);
}

#[test]
fn outside_hire_from_empty_land_survives_checkpoint_and_walk_wal_without_cloning() {
    let mut game = Game::new().buy_and_build();
    assert_eq!(game.villagers(), 0);
    let reply = game.command(PLAYER, "charter outside");
    assert_eq!(game.villagers(), 1, "{reply}");
    let slot = game
        .state
        .entities
        .slots()
        .find(|&s| game.state.entities.row(s).villager.is_some())
        .unwrap();
    let uuid = game.state.entities.row(slot).uuid;
    game.escort(uuid, 16, 1);
}
