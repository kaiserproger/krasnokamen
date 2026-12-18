//! One adult builder, a stocked courtyard and ten residents. The planner opens
//! the sites. After the first tick only the two foreign blocks change by hand.
use super::*;
use crate::boundary::{BlockPos, ChunkPos};
use crate::tick::navigation;
use crate::villager::building;

const EXIT: [i32; 3] = [4, 202, 1];
const CHEST: BlockPos = BlockPos { x: 1, y: 201, z: 1 };

struct Town {
    state: TickState,
    id: SettlementId,
    slot: EntitySlot,
    worker: uuid::Uuid,
    sign: i32,
    items: [u32; 2],
}

impl Town {
    fn new(sign: i32) -> Self {
        let (mut state, id) = hillside(sign);
        let slots: Vec<_> = residents(&state, id).collect();
        assert_eq!(slots.len(), 10);
        let mut adult = None;
        for s in slots {
            let v = state.entities.row_mut(s).villager.as_mut().unwrap();
            if v.data.profession == Profession::Builder {
                adult = Some(s);
            } else {
                v.age = -24000;
            }
        }
        let slot = adult.unwrap();
        let worker = state.entities.row(slot).uuid;
        let items = [item(&state, "cobblestone"), item(&state, "oak_door")];
        let seeds = item(&state, "wheat_seeds");
        let store = storage(&state, id);
        assert_eq!(store, (1, 201, 1));
        let slots = &mut state.block_entities.get_mut(&store).unwrap().slots;
        slots.fill(ItemStack::EMPTY);
        // Well (8), gate with two two-deep landings (30), first joined wall (34).
        slots[0] = ItemStack::new(items[0], 64);
        slots[1] = ItemStack::new(items[0], 8);
        slots[2] = ItemStack::new(items[1], 1);
        slots[3] = ItemStack::new(seeds, 64);
        let sill = level(sign, 8, NORTH);
        for z in [NORTH, NORTH - 1] {
            for y in sill - 1..=sill {
                state.world.set_block(8, y, z, state.registry.states.air);
            }
        }
        // A single two-high exit. Closing its headroom keeps the loaded
        // resident out of reach but leaves the chosen site and stand intact.
        for x in -2..=4 {
            for z in -2..=3 {
                if x == -2 || x == 4 || z == -2 || z == 3 {
                    for y in 201..=204 {
                        if (x, z) != (4, 1) || y > 202 {
                            state.world.set_block(x, y, z, state.registry.states.stone);
                        }
                    }
                }
            }
        }
        state.world.fold_overlay();
        for x in -2..=2 {
            for z in -2..=2 {
                state
                    .tickets
                    .insert(format!("town-{x}-{z}"), (ChunkPos { x, z }, 0));
            }
        }
        state.world.ensure_blocking(&state.desired_chunks());
        state.refresh_active_chunks(state.tick);
        assert!(state.settlements.get(id).unwrap().projects.is_empty());
        Self {
            state,
            id,
            slot,
            worker,
            sign,
            items,
        }
    }

    fn project(&self) -> Option<&Project> {
        project_of_builder(self.state.settlements.get(self.id).unwrap(), self.worker)
    }

    fn hand(&self) -> [i32; 2] {
        let v = self
            .state
            .entities
            .row(self.slot)
            .villager
            .as_ref()
            .unwrap();
        self.items.map(|item| {
            v.inventory
                .iter()
                .flatten()
                .filter(|s| s.item_id == item)
                .map(|s| s.count)
                .sum()
        })
    }

    fn bank(&self) -> [i32; 2] {
        let slots = &self.state.block_entities[&storage(&self.state, self.id)].slots;
        self.items.map(|item| {
            slots
                .iter()
                .filter(|s| s.item_id == item)
                .map(|s| s.count)
                .sum()
        })
    }

    // Count physical masonry independently of receipts. Both door panels cost one item.
    fn built(&self) -> [i32; 2] {
        let state = &self.state;
        let sill = level(self.sign, 8, NORTH);
        let stone = |x, y, z| {
            i32::from(state.world.block_at(x, y, z) == Some(state.registry.states.cobblestone))
        };
        let mut count = 0;
        for x in 4..=6 {
            for z in 4..=6 {
                count += stone(x, GROUND + 1, z);
            }
        }
        for z in [NORTH, NORTH - 1] {
            count += stone(8, sill - 1, z) + stone(8, sill, z);
        }
        for x in 5..=22 {
            for h in 1..=4 {
                count += stone(x, level(self.sign, x, NORTH) + h, NORTH);
            }
        }
        let lower = state.world.block_at(8, sill + 1, NORTH).unwrap();
        [
            count,
            i32::from(navigation::interactable_door(&state.registry, lower)),
        ]
    }

    fn step(&mut self) {
        let p = self.state.entities.pos(self.slot);
        let before = self.bank();
        crate::tick::run_tick(&mut self.state, &[]);
        let state = &self.state;
        assert_eq!(state.entities.slot_of_uuid(self.worker), Some(self.slot));
        assert!(state.entities.body(self.slot).alive);
        let q = state.entities.pos(self.slot);
        assert!(
            mc_physics::mth::length_squared2(p[0] - q[0], p[2] - q[2]) < 0.6 * 0.6
                && (p[1] - q[1]).abs() <= 1.0,
            "jump {p:?} -> {q:?}"
        );
        let at = navigation::at(q);
        assert!(
            state
                .world
                .is_active(at.x.div_euclid(16), at.z.div_euclid(16))
        );
        assert!(state.world.is_active(0, 0) && state.world.is_active(0, -2));
        let placed = self.built();
        let bank = self.bank();
        let hand = self.hand();
        if before != bank {
            // Settlement admission precedes the brain's movement in this tick.
            let distance = navigation::distance(p, navigation::centre(CHEST)).sqrt();
            eprintln!(
                "pickup: t={} from={p:?} to={q:?} distance={distance} hand={hand:?}",
                state.tick
            );
            assert!(distance <= 2.5, "remote pickup from {p:?}");
            assert_eq!([before[0] - bank[0], before[1] - bank[1]], hand);
        }
        for i in 0..2 {
            assert_eq!(
                bank[i] + hand[i] + placed[i],
                [72, 1][i],
                "{} {bank:?} + {hand:?} + {placed:?}",
                state.tick
            );
        }
    }

    fn until(&mut self, label: &str, reached: impl Fn(&Self) -> bool) {
        for _ in 0..800 {
            if reached(self) {
                let bank = self.bank();
                let hand = self.hand();
                for (i, name) in ["cobblestone", "oak_door"].into_iter().enumerate() {
                    assert_eq!(
                        bank[i] + hand[i],
                        stock(&self.state, self.id, name),
                        "{name} in another resident's hands"
                    );
                }
                eprintln!(
                    "{label}: t={} feet={:?} bank={:?} hand={:?} built={:?}",
                    self.state.tick,
                    self.state.entities.pos(self.slot),
                    bank,
                    hand,
                    self.built()
                );
                return;
            }
            self.step();
        }
        let v = self
            .state
            .entities
            .row(self.slot)
            .villager
            .as_ref()
            .unwrap();
        panic!(
            "{label} at {}: feet={:?} job={:?} hand={:?} target={:?} path={} failed={} status={:?}",
            self.state.tick,
            self.state.entities.pos(self.slot),
            self.project(),
            self.hand(),
            v.navigation_target,
            v.navigation_path.len(),
            v.navigation_search_failed,
            project_status(&self.state, self.id)
        );
    }

    fn route(&self, kind: &str, target: BlockPos, blocked: bool) -> bool {
        let Some(project) = self.project() else {
            return false;
        };
        let v = self
            .state
            .entities
            .row(self.slot)
            .villager
            .as_ref()
            .unwrap();
        project.blueprint == kind
            && building::project_route(&self.state, self.slot, project, v)
            && v.navigation_target == Some(target)
            && v.navigation_search_failed == blocked
            && v.navigation_path.is_empty() == blocked
    }

    fn change(&mut self, [x, y, z]: [i32; 3], old: u32, new: u32) {
        assert_eq!(self.state.world.block_at(x, y, z), Some(old));
        self.state.world.set_block(x, y, z, new);
        self.state.world.fold_overlay();
    }

    // Keep the obstruction through two more genuine construction turns. A
    // single failed path search could otherwise precede even the first turn.
    fn hold(&mut self, handle: &str, at: [i32; 3], obstruction: u32) {
        let admissions = || building::ADMISSIONS.with(std::cell::Cell::get);
        let start = admissions();
        let snapshot = executor::status(&self.state, self.id, handle).unwrap();
        let load = self.hand();
        let [x, y, z] = at;
        self.until("two admissions held", |t| {
            assert_eq!(t.state.world.block_at(x, y, z), Some(obstruction));
            assert_eq!(t.project().unwrap().structure, handle);
            assert_eq!(t.hand(), load);
            assert_eq!(executor::status(&t.state, t.id, handle).unwrap(), snapshot);
            admissions() - start >= 2
        });
    }

    fn finish(&mut self, handle: &str, count: u64, door: bool) {
        self.until(handle, |t| executor::committed(&t.state, t.id, handle));
        let done = executor::status(&self.state, self.id, handle).unwrap();
        assert!(
            project_for_structure(self.state.settlements.get(self.id).unwrap(), handle).is_none()
        );
        assert_eq!(done.state, ScriptStructureState::Committed);
        assert!(done.remaining.is_empty());
        assert_eq!(done.watermark, count + 2 * u64::from(door));
        assert_eq!(done.consumed.len(), 1 + usize::from(door));
        assert!(
            done.consumed
                .iter()
                .any(|m| m.resource == "minecraft:cobblestone" && m.quantity == count)
        );
        if door {
            assert!(
                done.consumed
                    .iter()
                    .any(|m| m.resource == "minecraft:oak_door" && m.quantity == 1)
            );
        }
        eprintln!(
            "retired {handle} watermark={} paid={:?}",
            done.watermark, done.consumed
        );
        assert_eq!(self.hand(), [0, 0]);
    }
}

fn build(sign: i32) {
    let mut town = Town::new(sign);
    let id = town.id;
    let sill = level(sign, 8, NORTH);
    let air = town.state.registry.states.air;
    let stone = town.state.registry.states.stone;
    let bricks = block(&town.state, "minecraft:bricks", &[]);
    let stand = BlockPos {
        x: 5,
        y: sill + 1,
        z: NORTH + 1,
    };
    eprintln!("builder={} sill={sill} target={stand:?}", town.worker);
    assert_eq!(town.bank(), [72, 1]);
    assert_eq!(town.hand(), [0, 0]);
    assert_eq!(town.built(), [0, 0]);
    town.until("gate load", |t| t.hand() == [30, 1]);
    let gate = town.project().unwrap().clone();
    assert_eq!(gate.blueprint, GATE);
    assert_eq!(gate.origin, [5, sill - 1, NORTH - 1]);
    let handle = &gate.structure;
    let first = [5, sill + 1, NORTH];
    assert_eq!(
        executor::next_cell(&town.state, id, handle).unwrap(),
        Some(first)
    );
    assert_eq!(town.bank(), [34, 0]);
    let unbuilt = executor::status(&town.state, id, handle).unwrap();
    assert!(unbuilt.consumed.is_empty());
    town.change(EXIT, air, stone);
    town.until("route blocked", |t| t.route(GATE, stand, true));
    assert_eq!(
        town.state.world.block_at(first[0], first[1], first[2]),
        Some(air)
    );
    assert_eq!(
        building::wait_reason(&town.state, town.slot, &gate, first),
        "worksite_unreached"
    );
    assert_eq!(executor::status(&town.state, id, handle).unwrap(), unbuilt);
    assert_eq!(town.hand(), [30, 1]);
    town.hold(handle, EXIT, stone);
    town.change(EXIT, stone, air);
    town.until("same stand reachable", |t| t.route(GATE, stand, false));
    assert_eq!(town.project().unwrap().structure, *handle);
    town.until("loaded terrace", |t| {
        let p = t.state.entities.pos(t.slot);
        p[2] < -4.0
            && (p[1] - f64::from(201 + sign)).abs() < 0.1
            && t.state.entities.ground(t.slot)
            && t.hand() == [30, 1]
    });
    // Deny the first outside support after the three west columns are paid.
    let landing = [8, sill - 1, NORTH - 1];
    town.until("west jamb", |t| {
        executor::next_cell(&t.state, id, handle).unwrap() == Some(landing)
    });
    let partial = executor::status(&town.state, id, handle).unwrap();
    assert_eq!(partial.watermark, 12);
    assert_eq!(partial.consumed.len(), 1);
    assert_eq!(partial.consumed[0].resource, "minecraft:cobblestone");
    assert_eq!(partial.consumed[0].quantity, 12);
    assert_eq!(town.hand(), [18, 1]);
    let key = (id, handle.clone());
    assert_eq!(town.state.settlements.builder_watch[&key].refusal, None);
    town.change(landing, air, bricks);
    town.until("placement refused", |t| {
        t.state.settlements.builder_watch[&key].refusal == Some("executor_refused")
    });
    assert_eq!(
        building::wait_reason(&town.state, town.slot, &gate, landing),
        "placement_not_advancing"
    );
    assert_eq!(town.project().unwrap().structure, *handle);
    assert_eq!(executor::status(&town.state, id, handle).unwrap(), partial);
    assert_eq!(town.hand(), [18, 1]);
    let feet = town.state.entities.pos(town.slot);
    assert_eq!(feet[1], f64::from(sill + 1));
    assert!(town.state.entities.ground(town.slot));
    town.hold(handle, landing, bricks);
    town.change(landing, bricks, air);
    town.until("landing resumed", |t| {
        t.state.world.block_at(8, sill - 1, NORTH - 1) == Some(t.state.registry.states.cobblestone)
    });
    assert_eq!(town.hand(), [17, 1]);
    let resumed = executor::status(&town.state, id, handle).unwrap();
    assert_eq!(resumed.watermark, 13);
    assert_eq!(resumed.consumed.len(), 1);
    assert_eq!(resumed.consumed[0].resource, "minecraft:cobblestone");
    assert_eq!(resumed.consumed[0].quantity, 13);
    town.finish(handle, 30, true);
    for x in 5..=11 {
        for h in 1..=4 {
            if x != 8 || h > 2 {
                assert_eq!(block_name(&town.state, x, sill + h, NORTH), "cobblestone");
            }
        }
    }
    for z in [NORTH - 1, NORTH] {
        for y in sill - 1..=sill {
            assert_eq!(block_name(&town.state, 8, y, z), "cobblestone");
        }
    }
    for y in [sill + 1, sill + 2] {
        assert_eq!(block_name(&town.state, 8, y, NORTH), "oak_door");
    }
    // The next joined run needs fresh masonry. A released slot or a debt
    // cleared remotely is not a physical return to the original container.
    town.until("return for wall", |t| t.route(PERIMETER, CHEST, false));
    let wall = town.project().unwrap().structure.clone();
    assert_ne!(wall, *handle);
    town.until("back at store", |t| t.hand() == [34, 0]);
    assert_eq!(town.project().unwrap().structure, wall);
    assert_eq!(town.bank(), [0, 0]);
    assert_eq!(town.built(), [38, 1]);
    town.finish(&wall, 34, false);
    for x in 12..=22 {
        let floor = level(sign, x, NORTH);
        let top = floor
            .max(level(sign, x - 1, NORTH))
            .max(level(sign, x + 1, NORTH))
            + 3;
        for y in floor + 1..=top {
            assert_eq!(
                block_name(&town.state, x, y, NORTH),
                "cobblestone",
                "{x} {y}"
            );
        }
    }
    assert_eq!(town.built(), [72, 1]);
    assert!(!carry_debtor(&town.state, id, town.worker));
}

#[test]
fn builder_hauls_uphill_resumes_the_gate_and_returns_for_the_joined_wall() {
    build(1);
}

#[test]
fn builder_hauls_downhill_resumes_the_gate_and_returns_for_the_joined_wall() {
    build(-1);
}
