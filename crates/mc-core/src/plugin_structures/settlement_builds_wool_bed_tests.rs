use super::{counts, ledger};
use crate::boundary::{BlockPos, ChunkPos};
use crate::entities::EntitySlot;
use crate::settlements::{self, SettlementId, allocator, buildings::BuildingKind, construction};
use crate::tick::{TickState, run_tick, wool_of};
use construction::carry_release_tests::{accounted, item};
use construction::tests::{fixture, fund, open_plan};
use mc_data::ItemStack;
use mc_script::ScriptStructureState;

const CHEST: (i32, i32, i32) = (1, 201, 1);
const BED: &str = "minecraft:red_bed";

fn carried(state: &TickState, actor: EntitySlot, item: u32) -> i32 {
    state
        .entities
        .row(actor)
        .villager
        .as_ref()
        .unwrap()
        .inventory
        .iter()
        .flatten()
        .filter(|s| s.item_id == item)
        .map(|s| s.count)
        .sum()
}

fn only_bed(state: &TickState, town: SettlementId, paid_foot: [i32; 3]) -> BlockPos {
    let mut houses = state
        .settlements
        .get(town)
        .unwrap()
        .buildings
        .values()
        .filter(|b| b.kind == BuildingKind::House);
    let house = houses.next().unwrap();
    assert!(houses.next().is_none());
    assert_eq!(house.level, 1);
    let bounds = house.bounds;
    let mut halves = 0;
    let mut head = None;
    for x in bounds.min[0]..=bounds.max[0] {
        for y in bounds.min[1]..=bounds.max[1] {
            for z in bounds.min[2]..=bounds.max[2] {
                let block = state.world.block_at(x, y, z).unwrap();
                let name = &state
                    .registry
                    .blocks
                    .by_id(mc_world::BlockStateId(block))
                    .unwrap()
                    .block
                    .id;
                if !name.path().ends_with("_bed") {
                    continue;
                }
                assert_eq!(name.as_str(), BED);
                halves += 1;
                let pos = BlockPos { x, y, z };
                if let Some(foot) = allocator::bed_pair(&state.world, &state.registry, pos) {
                    assert_eq!([foot.x, foot.y, foot.z], paid_foot);
                    assert!(allocator::roofed(&state.world, &state.registry, pos));
                    head = Some(pos);
                }
            }
        }
    }
    assert_eq!(halves, 2);
    eprintln!(
        "HOUSE tick={} certificate={} bounds={bounds:?} foot={paid_foot:?} head={head:?}",
        state.tick, house.id.0
    );
    head.expect("one real roofed pair in the certified house")
}

#[test]
fn resident_wool_pays_for_one_matching_house_bed_that_a_resident_sleeps_in() {
    let (mut state, town, builder) = fixture();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/vanilla");
    state.registry = std::sync::Arc::new(crate::registry::CoreRegistry::load(Some(&root)).unwrap());
    open_plan(&mut state);
    state
        .tickets
        .insert("house".into(), (ChunkPos { x: 0, z: 0 }, 1));
    state.refresh_active_chunks(0);
    let [white, bed, red, blue, wood, shears] = [
        "minecraft:white_bed",
        BED,
        "minecraft:red_wool",
        "minecraft:blue_wool",
        "minecraft:oak_planks",
        "minecraft:shears",
    ]
    .map(|name| item(&state, name));
    // Set up the other House materials before placing the order. The actual
    // chest starts with no bed, no red wool and a wrong-colour control.
    fund(&mut state, "house", 1);
    let slots = &mut state.block_entities.get_mut(&CHEST).unwrap().slots;
    *slots.iter_mut().find(|s| s.item_id == white).unwrap() = ItemStack::new(shears, 1);
    for stack in [ItemStack::new(wood, 3), ItemStack::new(blue, 1)] {
        *slots.iter_mut().find(|s| s.is_empty()).unwrap() = stack;
    }
    let starting = counts(&state);
    assert!(
        [white, bed, red]
            .iter()
            .all(|id| !starting.contains_key(id))
    );
    let shearer = allocator::tests::villager(&mut state, [2.5, 201.0, 1.5]);
    let entity = state.entities.body(shearer).id;
    settlements::bind(&mut state, town, entity).unwrap();
    let worker = state.entities.row(shearer).uuid;
    let payer = state.entities.row(builder).uuid;
    let kind = state
        .registry
        .entity_types
        .id_of(&mc_data::Identifier::parse("minecraft:sheep").unwrap())
        .unwrap();
    let flock = [3.5, 6.5, 9.5].map(|z| {
        let id = state.spawn_mob(kind, [8.5, 201.0, z], 8.0);
        let slot = state.entities.slot_of(id).unwrap();
        let row = state.entities.row_mut(slot);
        row.controls.no_ai = true;
        crate::tick::set_wool(std::sync::Arc::make_mut(&mut row.appearance), 14);
        slot
    });
    construction::request_build(&mut state, town, "house").unwrap();
    let order = construction::head_order(state.settlements.get(town).unwrap())
        .unwrap()
        .seq;
    assert_eq!(
        construction::wool_demand(&state, town).unwrap().color,
        Some(14)
    );
    eprintln!(
        "ORDER tick={} seq={order} shearer={worker} builder={payer} red=0 blue=1 bed=0",
        state.tick
    );

    let mut shorn = 0;
    let mut harvested = 0;
    let mut previous_bank = 0;
    let mut last_load = 0;
    let mut project = None;
    let mut crafted = false;
    let mut paid = false;
    let (handle, foot) = loop {
        assert!(
            state.tick < 24_000,
            "harvested={harvested} bank={previous_bank} crafted={crafted} paid={paid} project={project:?} status={:?} builder={:?} shearer={:?}",
            construction::project_status(&state, town),
            state.entities.pos(builder),
            state.entities.pos(shearer)
        );
        run_tick(&mut state, &[]);
        let now = state.tick;
        let load = carried(&state, shearer, red);
        let cut = flock
            .iter()
            .filter(|&&slot| wool_of(&state.entities.row(slot).appearance) == 0x1e)
            .count();
        if cut != shorn {
            assert_eq!(state.entities.row(shearer).uuid, worker);
            assert_eq!(cut, shorn + 1);
            assert_eq!(last_load, 0);
            assert!((1..=3).contains(&load));
            assert_eq!(carried(&state, shearer, shears), 1);
            harvested += load;
            shorn = cut;
            eprintln!("SHEAR tick={now} worker={worker} cut={cut} load={load} total={harvested}");
        }
        let stored = |id| {
            state.block_entities[&CHEST]
                .slots
                .iter()
                .filter(|s| s.item_id == id)
                .map(|s| s.count)
                .sum::<i32>()
        };
        let bank = stored(red);
        assert_eq!((stored(blue), stored(white), stored(bed)), (1, 0, 0));
        if last_load > 0 && load == 0 {
            assert_eq!(bank, previous_bank + last_load);
            eprintln!(
                "BANK tick={now} worker={worker} load={last_load} red={previous_bank}->{bank} blue=1"
            );
        }
        last_load = load;
        let town_row = state.settlements.get(town).unwrap();
        if project.is_none()
            && let Some(p) = town_row
                .projects
                .iter()
                .find(|p| p.order_seq == Some(order))
        {
            assert_eq!(p.blueprint, "house");
            assert!(previous_bank >= 3);
            let view = ledger(&state).unwrap();
            let record = &view.structures()[&p.structure];
            let mut cells = record
                .cells
                .iter()
                .flatten()
                .filter(|c| c.resource.as_deref().is_some_and(|r| r.ends_with("_bed")));
            let cell = cells.next().unwrap();
            assert!(cells.next().is_none());
            assert_eq!((cell.resource.as_deref(), cell.quantity), (Some(BED), 1));
            assert_ne!(
                state.world.block_at(cell.at[0], cell.at[1], cell.at[2]),
                Some(cell.state)
            );
            eprintln!(
                "ADMIT tick={now} seq={order} handle={} foot={:?} red={bank}",
                p.structure, cell.at
            );
            project = Some((p.structure.clone(), cell.at, cell.state));
        }
        let cargo = carried(&state, builder, bed);
        if let Some((handle, [x, y, z], placed)) = &project {
            let view = ledger(&state).unwrap();
            let record = &view.structures()[handle];
            let delta = |id| record.crafting_delta.get(&id).copied().unwrap_or(0);
            if !crafted && delta(bed) != 0 {
                let p = construction::project_for_structure(town_row, handle).unwrap();
                assert_eq!(p.builder.unwrap().0, payer);
                assert_eq!(bank, previous_bank - 3);
                assert_eq!(cargo, 1);
                assert_eq!(delta(wood), -3);
                crafted = true;
                eprintln!(
                    "CRAFT tick={now} handle={handle} builder={payer} red={previous_bank}->{bank} planks=-3 cargo={cargo} recipe={:?}",
                    record.crafting_delta
                );
            }
            let made = i64::from(crafted);
            assert_eq!((delta(red), delta(blue), delta(bed)), (-3 * made, 0, made));
            let receipt = &record.snapshot;
            let spent: u64 = receipt
                .consumed
                .iter()
                .filter(|m| m.resource == BED)
                .map(|m| m.quantity)
                .sum();
            if !paid && spent > 0 {
                assert!(crafted && cargo == 0);
                assert_eq!(state.world.block_at(*x, *y, *z), Some(*placed));
                paid = true;
                eprintln!(
                    "PAY tick={now} handle={handle} builder={payer} foot={:?} block={placed} cargo={cargo} consumed={spent}",
                    [x, y, z]
                );
            }
            assert_eq!(spent, u64::from(paid));
            if !paid {
                assert_ne!(
                    state.world.block_at(*x, *y, *z),
                    Some(*placed),
                    "bed appeared before payment at {now}"
                );
            }
            if construction::project_for_structure(town_row, handle).is_none() {
                assert_eq!(receipt.state, ScriptStructureState::Committed);
                assert!(receipt.remaining.is_empty() && paid);
                break (handle.clone(), [*x, *y, *z]);
            }
        }
        assert_eq!(cargo, i32::from(crafted && !paid));
        assert_eq!(load + bank + 3 * i32::from(crafted), harvested);
        previous_bank = bank;
    };
    let balance = accounted(&state, town, &handle);
    let total = |id| balance.get(&id).copied().unwrap_or(0);
    assert_eq!(
        (total(red), total(blue), total(wood)),
        (i64::from(harvested - 3), 1, i64::from(starting[&wood] - 3))
    );
    assert_eq!((total(bed), total(white), total(shears)), (1, 0, 1));
    eprintln!(
        "COMMIT tick={} handle={handle} harvested={harvested} red={} blue={} bed={} shears={}",
        state.tick,
        total(red),
        total(blue),
        total(bed),
        total(shears)
    );
    let head = only_bed(&state, town, foot);
    let deadline = state.tick + 24_000;
    loop {
        assert!(
            state.tick < deadline,
            "no resident slept in the paid bed {head:?} over a full day"
        );
        run_tick(&mut state, &[]);
        for slot in [builder, shearer] {
            let row = state.entities.row(slot);
            let v = row.villager.as_ref().unwrap();
            if v.sleeping && v.home == Some(head) {
                assert_eq!(v.settlement, Some(town));
                assert!(v.last_slept.is_some());
                assert_eq!(
                    allocator::bed_pair(&state.world, &state.registry, head)
                        .map(|p| [p.x, p.y, p.z]),
                    Some(foot)
                );
                eprintln!(
                    "SLEEP tick={} resident={} head={head:?} last={:?}",
                    state.tick, row.uuid, v.last_slept
                );
                return;
            }
        }
    }
}
