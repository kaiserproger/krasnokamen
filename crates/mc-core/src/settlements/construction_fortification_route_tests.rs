//! The construction driver finishes before the worker is spawned. From the
//! production command onwards, only the ordinary game tick moves items or bodies.
use super::*;
use crate::fluids;
use crate::settlements::{commands::EconomyDomain, economy_commands};
use crate::tick::navigation;
use mc_script::ScriptOperationFailure;

const SOUTH: i32 = ANCHOR[2] + RING;
const ORDER: &str = "hillside-sticks";

#[path = "construction_fortification_resume_tests.rs"]
mod resume;

fn workshop(state: &mut TickState, id: SettlementId, bank: i32) -> BuildingId {
    // The stream widens east of the workshop. Its ford is two columns
    // across, with a stone bed one block below the dry banks.
    let grass = block(state, "minecraft:grass_block", &[]);
    let (stone, air) = (state.registry.states.stone, state.registry.states.air);
    // The forced workshop also ticks blocks in the next chunk. Continue the
    // terrain through the far bank: otherwise the last wet row at z=47
    // drains into the empty space under the fixture's flat grass sheet.
    for x in 0..32 {
        for z in 40..=48 {
            for y in GROUND - 4..bank {
                state.world.set_block(x, y, z, stone);
            }
            let surface = if z <= 41 || (x >= 11 && z < 48) {
                state.registry.states.water
            } else {
                grass
            };
            state.world.set_block(x, bank, z, surface);
            for y in bank + 1..=GROUND {
                state.world.set_block(x, y, z, air);
            }
        }
    }
    let table = block(state, "minecraft:crafting_table", &[]);
    state.world.set_block(8, bank + 1, 45, table);
    state.world.fold_overlay();
    let bounds = ScriptWorldBounds::new([7, bank, 44], [9, bank + 3, 46]).unwrap();
    buildings::certify(
        state,
        id,
        BuildingKind::Workshop(Profession::Builder),
        bounds,
    )
    .unwrap()
}

// The east plot is in use: on empty land the return route cuts across it.
// Both cross streets and the west half of town stay open.
fn paddock(state: &mut TickState) -> u32 {
    let along_x = block(
        state,
        "minecraft:oak_fence",
        &[("east", "true"), ("west", "true")],
    );
    let along_z = block(
        state,
        "minecraft:oak_fence",
        &[("north", "true"), ("south", "true")],
    );
    for x in 11..31 {
        for z in [11, 17] {
            state.world.set_block(x, GROUND + 1, z, along_x);
        }
    }
    for (x, across) in [(10, "east"), (31, "west")] {
        for (z, along) in [(11, "south"), (17, "north")] {
            let corner = block(
                state,
                "minecraft:oak_fence",
                &[(across, "true"), (along, "true")],
            );
            state.world.set_block(x, GROUND + 1, z, corner);
        }
        for z in 12..17 {
            state.world.set_block(x, GROUND + 1, z, along_z);
        }
    }
    let gate = block(
        state,
        "minecraft:oak_fence_gate",
        &[("facing", "west"), ("open", "false")],
    );
    state.world.set_block(10, GROUND + 1, 16, gate);
    gate
}

// The plaza well buys only its rim. On this dry pad the intact grass floor
// must not be replaced by a free source, nor may a delivery plug the basin.
fn check_well(state: &TickState) {
    assert_eq!(block_name(state, BASIN.x, GROUND, BASIN.z), "grass_block");
    assert_eq!(hydro::free(state, BASIN, Fluid::Water), Some(0));
    for x in BASIN.x - 1..=BASIN.x + 1 {
        for z in BASIN.z - 1..=BASIN.z + 1 {
            if (x, z) != (BASIN.x, BASIN.z) {
                assert_eq!(
                    state.world.block_at(x, BASIN.y, z),
                    Some(state.registry.states.cobblestone)
                );
            }
        }
    }
}

fn prepare(direction: i32) -> (TickState, SettlementId, BuildingId, u32) {
    let (mut state, id, bounds, _) = hillside_house(direction);
    let floor = bounds.min[1];
    let bank = level(direction, 8, SOUTH);
    load_loot(&mut state);
    crate::plugin_startup::apply(
        std::sync::Arc::make_mut(&mut state.registry),
        &mc_plugin_host::DeploymentContribution::default(),
        None,
        &[],
    )
    .unwrap();
    // One existing town store, in the occupied house from the start. Move
    // the fixture's entire container, never copy stock or change it mid-trip.
    let (x, y, z) = storage(&state, id);
    let chest = state.block_entities.remove(&(x, y, z)).unwrap();
    let chest_block = state.world.block_at(x, y, z).unwrap();
    state.world.set_block(x, y, z, state.registry.states.air);
    state.world.set_block(19, floor + 1, -23, chest_block);
    state.block_entities.insert((19, floor + 1, -23), chest);
    state.settlements.get_mut(id).unwrap().bootstrap_storage = Some([19, floor + 1, -23]);
    let private = block(&state, "minecraft:oak_fence_gate", &[("open", "false")]);
    for x in [15, 21] {
        state.world.set_block(x, floor + 1, NORTH, private);
    }
    let paddock_gate = paddock(&mut state);
    let grass = block(&state, "minecraft:short_grass", &[]);
    state.world.set_block(8, GROUND + 1, 8, grass);
    state.world.fold_overlay();
    for z in -2..=2 {
        for x in 0..=1 {
            state.tickets.insert(
                format!("freight-{x}-{z}"),
                (crate::boundary::ChunkPos { x, z }, 0),
            );
        }
    }
    state.world.ensure_blocking(&state.desired_chunks());
    state.refresh_active_chunks(state.tick);
    assert!(state.world.is_active(1, -2) && state.world.is_active(0, 2));
    let stone = stock(&state, id, "cobblestone");
    let doors = stock(&state, id, "oak_door");
    build_forts(&mut state, id);
    let spent = stone - stock(&state, id, "cobblestone");
    assert_eq!(doors - stock(&state, id, "oak_door"), 4);
    assert_eq!(state.world.block_at(8, GROUND + 1, 8), Some(grass));
    let posts = build_streets(&mut state, id);
    assert!(posts.contains(&[10, GROUND + 1, 10]), "{posts:?}");
    assert_eq!(block_name(&state, 10, GROUND + 3, 10), "torch");
    assert_eq!(
        state.world.block_at(8, GROUND + 1, 8),
        Some(state.registry.states.air)
    );
    assert_eq!(block_name(&state, 8, GROUND, 8), "dirt_path");
    assert_eq!(block_name(&state, 8, bank + 1, SOUTH), "oak_door");
    eprintln!(
        "home={floor} south={bank} stone={spent} doors=4 posts={} fences={} torches={} cleared plaza 8,201,8",
        posts.len(),
        64 - stock(&state, id, "oak_fence"),
        64 - stock(&state, id, "torch")
    );
    check_well(&state);
    let shop = workshop(&mut state, id, bank);
    buildings::inspect(&state, BuildingKind::House, 1, bounds).unwrap();
    crate::settlements::validate_record(state.settlements.get(id).unwrap()).unwrap();
    (state, id, shop, paddock_gate)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Passage {
    House,
    Plaza,
    Avenue,
    Gate,
    Ford,
    Bank,
}

// Free volume can drop below a full bucket before the worker gets here.
// Motion uses the projected level, not the fractional stock or a source height.
fn wading(state: &TickState, feet: [f64; 3], bank: i32) -> bool {
    let BlockPos { x, z, .. } = navigation::at(feet);
    let cell = BlockPos { x, y: bank, z };
    let block = state.world.block_at(x, bank, z).unwrap();
    let Some((Fluid::Water, level)) = fluids::fluid_at(&state.registry.states, block) else {
        return false;
    };
    let q = hydro::free(state, cell, Fluid::Water).unwrap();
    if q < hydro::LAYER || state.world.block_at(x, bank - 1, z) != Some(state.registry.states.stone)
    {
        return false;
    }
    assert_eq!(hydro::projection(state, Fluid::Water, q), block);
    let above = state.world.block_at(x, bank + 1, z).unwrap();
    let surface =
        f64::from(bank) + fluids::surface_height(level, fluids::contains_water(state, above));
    if !(f64::from(bank)..surface).contains(&feet[1]) {
        return false;
    }
    assert!(fluids::water_at_point(state, feet));
    eprintln!(
        "ford tick={} feet={feet:?} bed={} water={block} level={level} q={q} above={above} surface={surface}",
        state.tick,
        bank - 1
    );
    true
}

#[test]
fn ford_requires_feet_inside_visible_water_not_a_film_or_a_nearby_stream() {
    // Isolated observer control, no worker or order. One unit below a bucket
    // already lowers the exposed surface from 8/9 to 7/9.
    let mut state = test_state();
    let cell = BlockPos { x: 8, y: 201, z: 8 };
    let mut writes = Vec::new();
    hydro::write(
        &mut state,
        cell,
        Fluid::Water,
        hydro::BUCKET - 1,
        &mut writes,
    );
    let feet = [8.5, 201.75, 8.5];
    assert!(wading(&state, feet, cell.y));
    assert!(!wading(&state, [8.5, 201.8, 8.5], cell.y));
    assert!(!wading(&state, [8.5, 200.99, 8.5], cell.y));
    assert!(!wading(&state, [9.01, 201.05, 8.5], cell.y));
    for q in [hydro::LAYER - 1, 0] {
        hydro::write(&mut state, cell, Fluid::Water, q, &mut writes);
        assert_eq!(hydro::free(&state, cell, Fluid::Water), Some(q));
        assert!(!wading(&state, [8.5, 201.01, 8.5], cell.y));
    }
}

// Observe the centre of the living body, never the route or its next waypoint.
fn passage(state: &TickState, slot: EntitySlot, floor: i32, bank: i32) -> Option<Passage> {
    let pos = state.entities.pos(slot);
    let cell = navigation::at(pos);
    let (x, z) = (cell.x, cell.z);
    match (x, z) {
        (18, -20) | (8, SOUTH) => {
            let y = if z == SOUTH { bank } else { floor };
            assert!(
                (pos[1] - f64::from(y + 1)).abs() < 0.1,
                "doorway at {pos:?}"
            );
            for dy in [1, 2] {
                let id = state.world.block_at(x, y + dy, z).unwrap();
                let panel = state
                    .registry
                    .blocks
                    .by_id(mc_world::BlockStateId(id))
                    .unwrap();
                assert_eq!(panel.block.id.path(), "oak_door");
                assert!(
                    panel
                        .properties
                        .iter()
                        .any(|(k, v)| k == "open" && v == "true"),
                    "closed panel at {pos:?}"
                );
            }
            let body = state.entities.body(slot);
            assert!(navigation::clear_body(
                &state.world,
                &state.registry,
                pos,
                body.half_width,
                body.height
            ));
            Some(if z == SOUTH {
                Passage::Gate
            } else {
                Passage::House
            })
        }
        (7..=9, 7..=9 | 16) if state.entities.ground(slot) => {
            assert_eq!(block_name(state, x, GROUND, z), "dirt_path");
            assert!(state.world.light_at(x, GROUND + 1, z).unwrap().1 > 0);
            Some(if z == 16 {
                Passage::Avenue
            } else {
                Passage::Plaza
            })
        }
        (0..=10, 40..=41) if wading(state, pos, bank) => Some(Passage::Ford),
        (_, 42..=44)
            if pos[2] > 42.3 && pos[1] >= f64::from(bank + 1) && state.entities.ground(slot) =>
        {
            Some(Passage::Bank)
        }
        _ => None,
    }
}

// (home chest, resident hands), each [oak planks, sticks].
type Cargo = ([i32; 2], [i32; 2]);
const CARGO: [Cargo; 4] = [
    ([2, 0], [0, 0]),
    ([0, 0], [2, 0]),
    ([0, 0], [0, 4]),
    ([0, 4], [0, 0]),
];

struct Shipment {
    slot: EntitySlot,
    store: (i32, i32, i32),
    planks: u32,
    sticks: u32,
}

impl Shipment {
    fn cargo(&self, state: &TickState) -> Cargo {
        let resident = state.entities.row(self.slot).villager.as_ref().unwrap();
        let count = |mut pair: [i32; 2], stack: &ItemStack| {
            if stack.item_id == self.planks {
                pair[0] += stack.count;
            }
            if stack.item_id == self.sticks {
                pair[1] += stack.count;
            }
            pair
        };
        (
            state.block_entities[&self.store]
                .slots
                .iter()
                .fold([0; 2], count),
            resident.inventory.iter().flatten().fold([0; 2], count),
        )
    }
}

fn start(
    state: &mut TickState,
    id: SettlementId,
    shop: BuildingId,
    floor: i32,
    bank: i32,
) -> Shipment {
    let store = storage(state, id);
    let planks = item(state, "oak_planks");
    let sticks = item(state, "stick");
    let stock = &mut state.block_entities.get_mut(&store).unwrap().slots;
    *stock.iter_mut().find(|s| s.is_empty()).unwrap() = ItemStack::new(planks, 2);
    let slot = villager(state, [18.5, f64::from(floor + 1), -21.5]);
    let entity = state.entities.body(slot).id;
    crate::settlements::bind(state, id, entity).unwrap();
    let worker = state.entities.row(slot).uuid;
    let shipment = Shipment {
        slot,
        store,
        planks,
        sticks,
    };
    let args = [
        "start".to_owned(),
        ORDER.to_owned(),
        worker.to_string(),
        "krasnokamen-settlements:stick".to_owned(),
        "1".to_owned(),
        shop.0.to_string(),
        format!("8,{},45", bank + 1),
        format!("8,{},44", bank + 1),
    ];
    let submit = |state: &mut TickState| {
        economy_commands::execute(state, id, EconomyDomain::Production, &args)
    };
    // Negative control: block only the inside headroom at the single exit.
    // The identical command must not reserve work or debit through stone.
    state
        .world
        .set_block(18, floor + 2, -21, state.registry.states.stone);
    state.world.fold_overlay();
    assert_eq!(submit(state), Err(ScriptOperationFailure::Blocked));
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
    assert_eq!(shipment.cargo(state), CARGO[0]);
    state
        .world
        .set_block(18, floor + 2, -21, state.registry.states.air);
    state.world.fold_overlay();
    submit(state).expect("open headroom must admit the same trip");
    assert_eq!(shipment.cargo(state), CARGO[0]);
    eprintln!(
        "worker={worker} control=blocked stock={:?} admitted={}",
        shipment.cargo(state),
        state.tick
    );
    shipment
}

fn freight(direction: i32) {
    use Passage::*;
    let (mut state, id, shop, paddock_gate) = prepare(direction);
    let floor = level(direction, 18, NORTH);
    let bank = level(direction, 8, SOUTH);
    let private = block(&state, "minecraft:oak_fence_gate", &[("open", "false")]);
    let shipment = start(&mut state, id, shop, floor, bank);
    let slot = shipment.slot;
    let worker = state.entities.row(slot).uuid;
    let started = state.tick;
    let mut legs = [Vec::new(), Vec::new()];
    let mut stage = 0;
    for _ in 0..2400 {
        // Economic transfers precede the brain's movement within a tick.
        let p = state.entities.pos(slot);
        crate::tick::run_tick(&mut state, &[]);
        assert_eq!(state.entities.slot_of_uuid(worker), Some(slot));
        assert!(state.entities.body(slot).alive);
        let v = state.entities.row(slot).villager.as_ref().unwrap();
        assert_eq!(v.settlement, Some(id));
        let q = state.entities.pos(slot);
        let at = navigation::at(q);
        assert!(
            state
                .world
                .is_active(at.x.div_euclid(16), at.z.div_euclid(16))
        );
        assert!(state.world.is_active(0, 2) && state.world.is_active(1, -2));
        assert!(
            mc_physics::mth::length_squared2(q[0] - p[0], q[2] - p[2]) < 0.5 * 0.5,
            "jump {p:?} -> {q:?}"
        );
        for x in [15, 21] {
            assert_eq!(state.world.block_at(x, floor + 1, NORTH), Some(private));
        }
        assert_eq!(state.world.block_at(10, GROUND + 1, 16), Some(paddock_gate));
        let items = shipment.cargo(&state);
        let tick = state.tick - started;
        if items != CARGO[stage] {
            stage += 1;
            eprintln!("t={tick} transfer={items:?} at={p:?}");
            assert_eq!(items, CARGO[stage]);
            if stage == 2 {
                assert!(
                    p[2] > 42.3
                        && mc_physics::mth::length_squared2(p[0] - 8.5, p[2] - 45.5) <= 2.5 * 2.5,
                    "craft {p:?}"
                );
            } else {
                assert!(
                    (17.0..20.0).contains(&p[0]) && (-23.0..-20.0).contains(&p[2]),
                    "store {p:?}"
                );
            }
            if stage == 3 {
                break;
            }
        }
        if stage > 0
            && let Some(mark) = passage(&state, slot, floor, bank)
        {
            let leg = &mut legs[stage - 1];
            if leg.last() != Some(&mark) {
                eprintln!("t={tick} {mark:?} {q:?} stock={items:?}");
                leg.push(mark);
            }
        }
    }
    let v = state.entities.row(slot).villager.as_ref().unwrap();
    let job = &state.settlements.get(id).unwrap().economy.production.jobs[ORDER];
    assert_eq!(
        stage,
        3,
        "{legs:?} stopped at {:?} target={:?} path={} job={job:?}",
        state.entities.pos(slot),
        v.navigation_target,
        v.navigation_path.len()
    );
    assert_eq!(legs[0], [House, Plaza, Avenue, Gate, Ford, Bank]);
    assert_eq!(legs[1], [Bank, Ford, Gate, Avenue, Plaza, House]);
    assert_eq!(job.worker, worker);
    assert!(job.delivery_complete());
    assert_eq!(job.delivery.as_ref().unwrap().sequence, 1);
    assert_eq!(job.receipts.len(), 1);
    assert_eq!(job.receipts[0].inputs, [ItemStack::new(shipment.planks, 2)]);
    assert_eq!(
        job.receipts[0].outputs,
        [ItemStack::new(shipment.sticks, 4)]
    );
    assert_eq!(stock(&state, id, "oak_planks"), 0);
    assert_eq!(stock(&state, id, "stick"), 4);
    assert_eq!(block_name(&state, 18, floor, -19), "dirt_path");
    assert_eq!(block_name(&state, 24, floor + 1, NORTH), "poppy");
    assert_eq!(block_name(&state, 25, floor, NORTH), "water");
    check_well(&state);
}

#[test]
fn freight_from_low_house_to_high_bank_and_back() {
    freight(-1);
}

#[test]
fn freight_from_high_house_to_low_bank_and_back() {
    freight(1);
}
