//! One owner, one live resident, one real founding chest. No injected jobs,
//! delivery debts, worker inventory, navigation targets or clock jumps.
use super::*;
use crate::boundary::BlockPos;
use crate::settlements::{economy, inventory, production};
use mc_data::ItemStack;
use mc_script::ScriptInventoryFence;

const TABLE: [i32; 3] = [5, 201, 10];
const POST: [i32; 3] = [5, 201, 9];
const REMOTE: [i32; 3] = [5, 201, 2];
const NEAR_CHEST_Z: i32 = 7;
const FAR_CHEST_Z: i32 = 1;
const TRANSFER_TICKS: u64 = 320;
const RECIPE: &str = "krasnokamen-settlements:stick";

// Each pair is [oak planks, sticks], first the chest, then the worker.
type Stock = ([i32; 2], [i32; 2]);
const FUNDED: Stock = ([4, 0], [0, 0]);
const LOADED: Stock = ([2, 0], [2, 0]);
const CRAFTED: Stock = ([2, 0], [0, 4]);
const SHIPPED: Stock = ([2, 4], [0, 0]);

struct Shop {
    state: TickState,
    town: SettlementId,
    certificate: BuildingId,
    worker: Uuid,
    chest_z: i32,
    planks: u32,
    sticks: u32,
}

fn fund(state: &mut TickState, planks: u32) {
    let player = state.connections.entity_of(CONN).unwrap();
    state.players.get_mut(&player).unwrap().inventory.slots[9] = ItemStack::new(planks, 4);
    command(state, "settlement menu storage");
    let menu = state.players[&player].open.as_ref().unwrap();
    let (window, state_id) = (menu.window, menu.state_id);
    run(
        state,
        &[PlayerInput::ContainerClick {
            connection: CONN,
            window,
            state_id,
            slot: 54, // first main-inventory slot below the six storage rows
            button: 0,
            mode: mc_inventory::ClickMode::QuickMove,
        }],
    );
    assert!(state.players[&player].inventory.slots[9].is_empty());
    run(
        state,
        &[PlayerInput::ContainerClose {
            connection: CONN,
            window,
        }],
    );
}

fn shop(chest_z: i32) -> Shop {
    let mut state = joined(0);
    state.day_time = 2_000;
    stand_inside(&mut state, [4.5, 201.0, f64::from(chest_z) + 0.5]);
    let founded = chat(&command(&mut state, "settlement create oak"));
    let record = state.settlements.find("oak").expect("owner founded oak");
    let town = record.id;
    assert_eq!(
        record.bootstrap_storage,
        Some([5, 201, chest_z]),
        "{founded:?}"
    );
    let item = |name: &str| {
        state
            .registry
            .items
            .id_of(&Identifier::parse(name).unwrap())
            .unwrap()
    };
    let (planks, sticks) = (item("minecraft:oak_planks"), item("minecraft:stick"));
    fund(&mut state, planks);

    // Discover an enclosed room as its owner, without operator-only bounds.
    building_discovery::tests::room(&mut state, [3, 8], [7, 12], true);
    stand_inside(&mut state, [4.5, 201.0, 11.5]);
    station(&mut state, [4, 201, 9], "minecraft:composter");
    station(&mut state, TABLE, "minecraft:crafting_table");
    let certified = chat(&command(&mut state, "settlement building certify farmer"));
    let buildings = &state.settlements.get(town).unwrap().buildings;
    assert_eq!(buildings.len(), 1, "{certified:?}");
    let certificate = *buildings.keys().next().unwrap();
    let listing = chat(&command(&mut state, "settlement building list"));
    assert!(
        listing
            .iter()
            .any(|line| line.contains(&format!("#{} farmer", certificate.0)))
    );

    // The north wall at z=8 is the only entrance to the near chest alcove.
    // Leave air over its lid. The far course instead has a straight runway.
    if chest_z == NEAR_CHEST_Z {
        let stone = state.registry.states.stone;
        for (x, z) in [(4, 7), (6, 7), (5, 6)] {
            for y in 201..=203 {
                state.world.set_block(x, y, z, stone);
            }
        }
        state.world.set_block(5, 203, 7, stone);
        state.world.fold_overlay();
    }
    let slot = villager(&mut state, [6.5, 201.0, 11.5]);
    let worker = state.entities.row(slot).uuid;
    let bound = chat(&command(&mut state, "settlement bind oak"));
    assert!(
        bound.iter().any(|line| line.contains(&worker.to_string())),
        "{bound:?}"
    );
    let shop = Shop {
        state,
        town,
        certificate,
        worker,
        chest_z,
        planks,
        sticks,
    };
    assert_eq!(shop.stock(), FUNDED);
    assert!(shop.usable(POST));
    assert!(!near(shop.position(), [5, 201, chest_z]));
    shop
}

fn near([x, y, z]: [f64; 3], [bx, by, bz]: [i32; 3]) -> bool {
    (x - f64::from(bx) - 0.5).powi(2)
        + (y - f64::from(by)).powi(2)
        + (z - f64::from(bz) - 0.5).powi(2)
        <= 2.5 * 2.5
}

impl Shop {
    fn slot(&self) -> crate::entities::EntitySlot {
        self.state.entities.slot_of_uuid(self.worker).unwrap()
    }

    fn position(&self) -> [f64; 3] {
        self.state.entities.pos(self.slot())
    }

    fn usable(&self, [x, y, z]: [i32; 3]) -> bool {
        let body = self.state.entities.body(self.slot());
        crate::tick::navigation::standing(
            &self.state.world,
            &self.state.registry,
            BlockPos { x, y, z },
            body.half_width,
            body.height,
        )
        .is_some()
    }

    fn gate(&mut self, open: bool) {
        let states = &self.state.registry.states;
        let block = if open { states.air } else { states.stone };
        for y in [201, 202] {
            self.state.world.set_block(5, y, 8, block);
        }
        self.state.world.fold_overlay();
        assert_eq!(self.usable([5, 201, 8]), open);
    }

    fn stock(&self) -> Stock {
        let count = |mut pair: [i32; 2], item: &ItemStack| {
            if item.item_id == self.planks {
                pair[0] += item.count;
            } else if item.item_id == self.sticks {
                pair[1] += item.count;
            }
            pair
        };
        let chest = &self.state.block_entities[&(5, 201, self.chest_z)].slots;
        let worker = self
            .state
            .entities
            .row(self.slot())
            .villager
            .as_ref()
            .unwrap();
        (
            chest.iter().fold([0; 2], count),
            worker.inventory.iter().flatten().fold([0; 2], count),
        )
    }

    fn fences(&self) -> [ScriptInventoryFence; 2] {
        let mut stores = inventory::town_storage(&self.state, self.town);
        let (at, chest) = stores.pop().unwrap();
        assert!(stores.is_empty());
        assert_eq!(at, [5, 201, self.chest_z]);
        let carry = inventory::load(
            &self.state,
            &inventory::Endpoint::VillagerCarry { uuid: self.worker },
        )
        .unwrap();
        [chest.fence, carry.fence]
    }

    fn held(&self) -> u32 {
        let v = self
            .state
            .entities
            .row(self.slot())
            .villager
            .as_ref()
            .unwrap();
        economy::protected_carry(&self.state, self.slot(), v)
            .into_iter()
            .sum()
    }

    fn reserved(&self) -> bool {
        economy::production_reserved(&self.state, Some(self.town), self.worker)
    }

    fn production(&self) -> &production::State {
        &self
            .state
            .settlements
            .get(self.town)
            .unwrap()
            .economy
            .production
    }

    fn job(&self) -> &production::Job {
        let jobs = &self.production().jobs;
        assert_eq!(jobs.len(), 1, "{jobs:?}");
        jobs.values().next().unwrap()
    }

    fn submit(&mut self, verb: &str, [x, y, z]: [i32; 3]) -> Vec<String> {
        let line = format!(
            "settlement production oak {verb} bench {} {RECIPE} 1 {} 5,201,10 {x},{y},{z}",
            self.worker, self.certificate.0
        );
        chat(&command(&mut self.state, &line))
    }

    fn start(&mut self, verb: &str) {
        let feedback = self.submit(verb, POST);
        assert!(self.reserved(), "{feedback:?}");
        assert_eq!(self.job().stand_at, POST);
        assert_eq!(self.stock(), FUNDED);
    }

    fn step(&mut self) {
        assert!(self.state.world.is_active(0, 0));
        let _ = run_tick(&mut self.state, &[]);
    }

    fn next_transfer(&mut self, expected: Stock) -> [f64; 3] {
        self.next_transfer_by(expected, self.state.tick + TRANSFER_TICKS)
    }

    // The economy commits before the brain moves its body in the same tick.
    fn next_transfer_by(&mut self, expected: Stock, deadline: u64) -> [f64; 3] {
        let previous = self.stock();
        for _ in self.state.tick..deadline {
            let pos = self.position();
            self.step();
            let stock = self.stock();
            if stock != previous {
                assert_eq!(stock, expected, "at {pos:?}: {:?}", self.job());
                return pos;
            }
        }
        panic!(
            "no transfer from {previous:?} at {:?}: {:?}",
            self.position(),
            self.job()
        );
    }

    fn craft(&mut self) {
        let pickup = self.next_transfer(LOADED);
        assert!(near(pickup, [5, 201, self.chest_z]), "pickup at {pickup:?}");
        self.craft_loaded();
    }

    fn craft_loaded(&mut self) {
        assert_eq!(self.held(), 2);
        assert!(self.job().receipts.is_empty());
        let work = self.next_transfer(CRAFTED);
        assert!(near(work, self.job().stand_at), "craft at {work:?}");
        let job = self.job();
        assert_eq!(job.worker, self.worker);
        assert_eq!(job.station, TABLE);
        assert_eq!(job.recipe, RECIPE);
        assert_eq!(job.receipts.len(), 1);
        assert_eq!(job.receipts[0].inputs, [ItemStack::new(self.planks, 2)]);
        assert_eq!(job.receipts[0].outputs, [ItemStack::new(self.sticks, 4)]);
        self.assert_owed();
    }

    fn assert_owed(&self) {
        let job = self.job();
        assert_eq!(job.done, 1);
        assert!(self.reserved() && !job.delivery_complete());
        let debt = job.delivery.as_ref().unwrap();
        assert!(!debt.invalidated);
        assert_eq!(debt.sequence, 0);
        assert_eq!(debt.lots.len(), 1);
        assert_eq!(debt.lots[0].stack, ItemStack::new(self.sticks, 4));
        assert_eq!(self.held(), 4);
    }

    fn ship(&mut self) {
        let drop = self.next_transfer(SHIPPED);
        assert!(near(drop, [5, 201, self.chest_z]), "delivery at {drop:?}");
        assert!(self.job().delivery_complete());
        assert_eq!(self.job().delivery.as_ref().unwrap().sequence, 1);
        assert_eq!(self.job().receipts.len(), 1);
        assert!(!self.reserved());
        assert_eq!(self.held(), 0);
        let list = last_dialog(&command(&mut self.state, "settlement menu production"));
        assert!(
            list.body.contains("1/1") && list.body.contains("done"),
            "{}",
            list.body
        );
        assert_eq!(self.stock(), SHIPPED);
    }

    fn sealed(&mut self, expected: Stock) {
        let pos = self.position();
        assert!(
            pos[2] >= 9.0 && near(pos, [5, 201, NEAR_CHEST_Z]),
            "{pos:?}"
        );
        for y in [201, 202] {
            assert_eq!(
                self.state.world.block_at(5, y, 8),
                Some(self.state.registry.states.stone)
            );
        }
        let fences = self.fences();
        // Include the due tick and two subsequent 20-tick retry opportunities.
        for _ in 0..41 {
            self.step();
            assert_eq!(
                self.stock(),
                expected,
                "through stone at {pos:?}: {:?}",
                self.job()
            );
        }
        assert_eq!(self.fences(), fences);
        assert!(self.reserved() && self.job().paused.is_some());
    }
}

#[test]
fn sealed_chest_keeps_inputs_until_the_worker_has_access() {
    let mut shop = shop(NEAR_CHEST_Z);
    shop.start("start");
    let now = shop.state.tick_control.game_ticks(shop.state.tick);
    for _ in now..shop.job().next_due {
        shop.step();
    }
    shop.sealed(FUNDED);
    assert_eq!(shop.job().done, 0);
    assert!(shop.job().receipts.is_empty());
    assert_eq!(shop.held(), 0);
    shop.gate(true);
    shop.craft();
    shop.ship();
}

#[test]
fn sealing_after_craft_keeps_output_in_worker_custody_until_reopened() {
    let mut shop = shop(NEAR_CHEST_Z);
    shop.gate(true);
    shop.start("start");
    shop.craft();
    shop.gate(false);
    shop.sealed(CRAFTED);
    shop.assert_owed();
    shop.gate(true);
    shop.ship();
}

#[test]
fn open_chest_accepts_one_portion_in_both_directions() {
    let mut shop = shop(NEAR_CHEST_Z);
    shop.gate(true);
    shop.start("start");
    shop.craft();
    shop.ship();
}

#[test]
fn adjacent_command_post_walks_to_storage_back_to_work_and_out_to_deliver() {
    for verb in ["start", "order"] {
        let mut shop = shop(FAR_CHEST_Z);
        shop.gate(true);
        shop.start(verb);
        shop.craft();
        shop.ship();
    }
}

fn refuse_remote_post(verb: &str) {
    let mut shop = shop(FAR_CHEST_Z);
    shop.gate(true);
    assert!(shop.usable(REMOTE));
    let fences = shop.fences();
    let feedback = shop.submit(verb, REMOTE);
    // Do not stop at the acknowledgement. Capture actual work and delivery
    // even on the broken side, including where the body was at material debit.
    let mut crafted_at = None;
    for _ in 0..320 {
        if shop.production().jobs.is_empty() || shop.job().delivery_complete() {
            break;
        }
        let pos = shop.position();
        shop.step();
        if shop.job().done != 0 {
            crafted_at.get_or_insert(pos);
        }
    }
    assert_eq!(
        shop.stock(),
        FUNDED,
        "{verb} at {REMOTE:?}, table {TABLE:?}: {feedback:?}, craft at {crafted_at:?}, {:?}",
        shop.production().jobs
    );
    assert_eq!(shop.fences(), fences);
    assert!(
        shop.production().jobs.is_empty() && !shop.reserved(),
        "{feedback:?}"
    );
    assert!(
        feedback
            .iter()
            .any(|line| line.contains("Native settlement action refused")),
        "{feedback:?}"
    );
}

#[test]
fn start_eight_blocks_from_table_cannot_spend_stock() {
    refuse_remote_post("start");
}

#[test]
fn autocraft_eight_blocks_from_table_cannot_spend_stock() {
    refuse_remote_post("order");
}

fn menu_order(shop: &mut Shop) {
    let orders = last_dialog(&command(&mut shop.state, "settlement menu production"));
    let slot = |view: &Shown, name: &str| {
        view.icons
            .iter()
            .find(|(_, icon)| icon_text(icon).lines().any(|line| line == name))
            .unwrap_or_else(|| panic!("missing {name}: {}", view.body))
            .0 as i16
    };
    let recipes = last_dialog(&press(&mut shop.state, slot(&orders, "New order")));
    let review = press(&mut shop.state, slot(&recipes, "stick"));
    let form = review
        .iter()
        .find_map(|change| match change {
            PlayerChange::ShowDialog { dialog } => Some(dialog),
            _ => None,
        })
        .expect("recipe review");
    let workers = list(field(form, "inputs"))
        .iter()
        .find(|input| field(input, "key").is_some_and(|key| text(key) == "worker"))
        .unwrap();
    let options = list(field(workers, "options"));
    let worker = field(&options[0], "id").unwrap();
    assert_eq!(text(worker), shop.worker.to_string());
    let action = "krasnokamen:settlement/order_create";
    let Tag::Compound(mut entries) = confirmation_payload(&review, action) else {
        panic!("recipe confirmation additions");
    };
    entries.extend([
        ("worker".to_owned(), worker.clone()),
        ("count".to_owned(), Tag::Float(1.0)),
        ("auto".to_owned(), Tag::Byte(0)),
    ]);
    let accepted = last_dialog(&run(
        &mut shop.state,
        &[PlayerInput::DialogClick {
            connection: CONN,
            id: action.to_owned(),
            payload: Some(Tag::Compound(entries)),
        }],
    ));
    assert!(shop.reserved(), "{}", accepted.body);
    let post = shop.job().stand_at;
    assert!(shop.usable(post) && post != TABLE && post[1] == TABLE[1]);
    assert!(post[0].abs_diff(TABLE[0]) <= 1 && post[2].abs_diff(TABLE[2]) <= 1);
}

#[test]
fn menu_supplies_a_usable_adjacent_post_and_the_worker_returns_to_craft() {
    let mut shop = shop(FAR_CHEST_Z);
    shop.gate(true);
    menu_order(&mut shop);
    shop.craft();
    shop.ship();
}

// The mayor stands in the only aisle between the bench and the south wall.
// Walk out through the actual door and turn south, clear of the storage run.
fn walk_owner_out(state: &mut TickState, owner: crate::entities::EntitySlot) {
    // Acknowledge the initial join before sending the first movement packet.
    let teleport_id = state.players[&state.entities.body(owner).id]
        .awaiting_teleport
        .unwrap();
    run_tick(
        state,
        &[PlayerInput::ConfirmTeleport {
            connection: CONN,
            teleport_id,
        }],
    );
    let walk = |state: &mut TickState, dx: f64, dz: f64, steps: i32| {
        for _ in 0..steps {
            let [x, y, z] = state.entities.pos(owner);
            let position = [x + dx, y, z + dz];
            run_tick(
                state,
                &[PlayerInput::Move {
                    connection: CONN,
                    position,
                    yaw: 90.0,
                    pitch: 0.0,
                    on_ground: true,
                }],
            );
            assert_eq!(state.entities.pos(owner), position);
        }
    };
    walk(state, 0.0, -0.25, 4);
    run_tick(
        state,
        &[PlayerInput::UseItemOn {
            connection: CONN,
            hand: mc_domain::Hand::Main,
            position: BlockPos {
                x: 3,
                y: 201,
                z: 10,
            },
            face: 5,
            cursor: [1.0, 0.5, 0.5],
            sequence: 1,
        }],
    );
    walk(state, -0.25, 0.0, 8);
    walk(state, 0.0, 0.25, 4);
}

#[test]
fn boxed_in_post_is_refused_and_menu_selects_a_reachable_alternative() {
    let mut shop = shop(FAR_CHEST_Z);
    // This course needs the west exit. The room helper's default north-facing
    // door would swing across that passage instead of along the wall.
    for (y, half) in [(201, "lower"), (202, "upper")] {
        let door = block(
            &shop.state,
            "minecraft:oak_door",
            &[("half", half), ("facing", "west")],
        );
        shop.state.world.set_block(3, y, 10, door);
    }
    shop.state.world.fold_overlay();
    // The north post faces the bench but is cut off by the wall, composter,
    // east partition and low ceiling over the bench. Its own body space is free.
    for at in [[4, 202, 9], [6, 201, 9], [6, 202, 9], [5, 203, 10]] {
        station(&mut shop.state, at, "minecraft:stone");
    }
    assert!(shop.usable(POST));
    let before = shop.fences();
    for verb in ["start", "order"] {
        let reply = shop.submit(verb, POST);
        assert!(
            shop.production().jobs.is_empty() && !shop.reserved(),
            "{reply:?}"
        );
        assert!(
            reply
                .iter()
                .any(|line| line.contains("Native settlement action refused"))
        );
        assert_eq!(shop.stock(), FUNDED);
        assert_eq!(shop.fences(), before);
    }
    menu_order(&mut shop);
    assert_ne!(shop.job().stand_at, POST);
    let deadline = shop.job().accepted_tick + TRANSFER_TICKS;
    let player = shop.state.connections.entity_of(CONN).unwrap();
    let owner = shop.state.entities.slot_of(player).unwrap();
    let start = shop.state.entities.pos(owner);
    let gap = shop.state.entities.body(owner).half_width
        + shop.state.entities.body(shop.slot()).half_width;
    let closed = shop.state.world.block_at(3, 201, 10);
    // Hold through the first input attempt. A valid terrain path must not
    // let the worker cross the player, move them aside or debit remote stock.
    assert!(shop.job().next_due < deadline);
    for _ in shop.state.tick..=shop.job().next_due {
        shop.step();
        assert_eq!(shop.state.entities.pos(owner), start);
        assert!(shop.position()[0] - start[0] >= gap - 1e-7);
        assert_eq!(shop.stock(), FUNDED);
    }
    let [x, y, z] = shop.position();
    assert!(
        (x - start[0] - gap).abs() < 1e-7 && y == start[1] && (z - start[2]).abs() < gap,
        "no contact: owner at {start:?}, worker at {:?}",
        shop.position()
    );
    assert_eq!(shop.fences(), before);
    assert!(shop.reserved() && shop.job().paused.is_some());

    walk_owner_out(&mut shop.state, owner);
    assert_eq!(shop.fences(), before);
    let pickup = shop.next_transfer_by(LOADED, deadline);
    assert!(near(pickup, [5, 201, FAR_CHEST_Z]), "pickup at {pickup:?}");
    // The return to the bench must still negotiate the closed west door.
    assert_eq!(shop.state.world.block_at(3, 201, 10), closed);
    shop.craft_loaded();
    shop.ship();
}

#[test]
fn closing_the_post_after_pickup_preserves_paid_inputs_until_it_reopens() {
    let mut shop = shop(FAR_CHEST_Z);
    shop.gate(true);
    shop.start("start");
    let pickup = shop.next_transfer(LOADED);
    assert!(near(pickup, [5, 201, FAR_CHEST_Z]));
    station(&mut shop.state, [5, 202, 9], "minecraft:stone");
    assert!(!shop.usable(POST));
    let before = shop.fences();
    for _ in 0..100 {
        shop.step();
        assert_eq!(shop.stock(), LOADED);
    }
    assert_eq!(shop.fences(), before);
    assert!(shop.reserved() && shop.job().paused.is_some());
    station(&mut shop.state, [5, 202, 9], "minecraft:air");
    shop.craft_loaded();
    shop.ship();
}
