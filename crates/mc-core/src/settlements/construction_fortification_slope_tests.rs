//! Paid work on a terraced town. The shared construction driver moves the
//! worker to each stand; the independent walk checks use the actual blocks.
use super::*;
use crate::entities::EntitySlot;
use crate::settlements::allocator::tests::block;
use crate::settlements::construction::tests::attempt;
use preparation::terrain;

const NORTH: i32 = ANCHOR[2] - RING;

#[path = "construction_fortification_builder_tests.rs"]
mod builder;
#[path = "construction_fortification_route_tests.rs"]
mod route;

fn level(direction: i32, x: i32, z: i32) -> i32 {
    let d = ANCHOR[2] - z;
    let rise =
        i32::from(d.abs() >= 11) + i32::from(d.abs() >= 19) + i32::from(d.abs() >= 23 && x >= 14);
    GROUND + direction * d.signum() * rise
}

fn hillside(direction: i32) -> (TickState, SettlementId) {
    let (mut state, id, _) = town(10, true);
    let grass = block(&state, "minecraft:grass_block", &[]);
    let (stone, air) = (state.registry.states.stone, state.registry.states.air);
    for x in -25..=41 {
        for z in -25..=41 {
            let top = level(direction, x, z);
            for y in GROUND - 4..top {
                state.world.set_block(x, y, z, stone);
            }
            state.world.set_block(x, top, z, grass);
            for y in top + 1..=GROUND {
                state.world.set_block(x, y, z, air);
            }
        }
    }
    state.world.fold_overlay();
    (state, id)
}

fn storage(state: &TickState, id: SettlementId) -> (i32, i32, i32) {
    state
        .settlements
        .get(id)
        .unwrap()
        .bootstrap_storage
        .unwrap()
        .into()
}

fn stock(state: &TickState, id: SettlementId, name: &str) -> i32 {
    let item = item(state, name);
    let hands = residents(state, id).flat_map(|slot| {
        state
            .entities
            .row(slot)
            .villager
            .as_ref()
            .unwrap()
            .inventory
            .iter()
            .flatten()
    });
    state.block_entities[&storage(state, id)]
        .slots
        .iter()
        .chain(hands)
        .filter(|s| s.item_id == item)
        .map(|s| s.count)
        .sum()
}

fn staff(state: &mut TickState, id: SettlementId) -> EntitySlot {
    assign_builder(state, id);
    let slot = incumbent_slot(state, id, &state.settlements.get(id).unwrap().projects[0])
        .expect("a real builder with a route to storage");
    state
        .entities
        .row_mut(slot)
        .villager
        .as_mut()
        .unwrap()
        .activity = Activity::Work;
    slot
}

fn finish_site(state: &mut TickState, id: SettlementId) {
    let slot = staff(state, id);
    let handle = state.settlements.get(id).unwrap().projects[0]
        .structure
        .clone();
    let initial = executor::status(state, id, &handle).unwrap();
    let bill = &initial.remaining;
    let balance = |state: &TickState, resource: &str| {
        stock(state, id, resource.strip_prefix("minecraft:").unwrap())
    };
    let before: Vec<_> = bill.iter().map(|m| balance(state, &m.resource)).collect();
    complete(state, id, slot);
    let done = executor::status(state, id, &handle).unwrap();
    assert_eq!(done.state, ScriptStructureState::Committed);
    assert!(done.remaining.is_empty());
    // A repair reuses the original handle. Its ledger is cumulative; only
    // the still-owed quantities may disappear from physical stock this time.
    let mut expected = std::collections::BTreeMap::new();
    for m in initial.consumed.iter().chain(bill) {
        *expected.entry(&m.resource).or_insert(0) += m.quantity;
    }
    for m in &done.consumed {
        assert_eq!(
            expected.remove(&m.resource),
            Some(m.quantity),
            "{handle} {m:?}"
        );
    }
    assert!(expected.is_empty(), "{handle} unpaid: {expected:?}");
    for (m, count) in bill.iter().zip(before) {
        assert_eq!(
            count - balance(state, &m.resource),
            m.quantity as i32,
            "{handle} {m:?}"
        );
    }
    let (x, y, z) = storage(state, id);
    state
        .entities
        .set_pos(slot, [f64::from(x) + 0.5, f64::from(y), f64::from(z) + 1.5]);
}

fn fort(state: &mut TickState, id: SettlementId) -> Option<Project> {
    let site = fortification_site(
        state,
        state.settlements.get(id).unwrap(),
        state.settlements.member_count(id),
        &executor::source_images(state, id),
    )?;
    fortification::start(state, site);
    Some(state.settlements.get(id).unwrap().projects[0].clone())
}

fn build_forts(state: &mut TickState, id: SettlementId) {
    for _ in 0..40 {
        if fort(state, id).is_none() {
            state.world.fold_overlay();
            return;
        }
        finish_site(state, id);
    }
    panic!("the paid perimeter never settled");
}

fn load_loot(state: &mut TickState) {
    let data = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/vanilla");
    std::sync::Arc::make_mut(&mut state.registry).loot =
        crate::registry::CoreRegistry::load(Some(&data))
            .unwrap()
            .loot;
}

fn interruption(cut: bool) {
    let (mut state, id) = hillside(1);
    load_loot(&mut state);
    assert_eq!(fort(&mut state, id).unwrap().blueprint, WELL);
    finish_site(&mut state, id);
    let x = if cut { 5 } else { 13 };
    let y = level(1, x, NORTH) + 1;
    if cut {
        let grass = block(&state, "minecraft:short_grass", &[]);
        state.world.set_block(x, y, NORTH, grass);
        state.world.set_block(x + 1, y, NORTH, grass);
        state.world.fold_overlay();
    } else {
        assert_eq!(fort(&mut state, id).unwrap().blueprint, GATE);
        finish_site(&mut state, id);
    }
    let before = stock(&state, id, "cobblestone");
    let job = fort(&mut state, id).unwrap();
    assert_eq!(job.blueprint, if cut { GATE } else { PERIMETER });
    let slot = staff(&mut state, id);
    let handle = &job.structure;
    let at = [x, y, NORTH];
    for _ in 0..8 {
        if executor::next_cell(&state, id, handle).unwrap() == Some(at) {
            break;
        }
        attempt(&mut state, id, slot);
    }
    assert_eq!(executor::next_cell(&state, id, handle).unwrap(), Some(at));
    let partial = executor::status(&state, id, handle).unwrap();
    let paid = before - stock(&state, id, "cobblestone");
    if cut {
        assert_eq!(partial.stages[0].stage, "cut");
        assert_eq!(paid, 0);
    } else {
        assert_eq!(partial.state, ScriptStructureState::Running);
        assert_eq!((partial.watermark, paid), (3, 3));
        assert_eq!(block_name(&state, x - 1, y, NORTH), "cobblestone");
    }
    for name in [
        "minecraft:poppy",
        "minecraft:bricks",
        "minecraft:water",
        "minecraft:dirt_path",
    ] {
        let obstruction = block(&state, name, &[]);
        state.world.set_block(x, y, NORTH, obstruction);
        state.world.fold_overlay();
        let writes = state.plugin_block_writes.len();
        attempt(&mut state, id, slot);
        let held = executor::status(&state, id, handle).unwrap();
        assert_eq!(
            state.world.block_at(x, y, NORTH),
            Some(obstruction),
            "{} replaced {name} at {at:?}, watermark {} -> {}",
            job.blueprint,
            partial.watermark,
            held.watermark
        );
        assert_eq!(held.watermark, partial.watermark);
        assert_eq!(held.consumed, partial.consumed);
        assert_eq!(state.plugin_block_writes.len(), writes);
        assert_eq!(before - stock(&state, id, "cobblestone"), paid);
        eprintln!(
            "{} held {name} at {at:?}, paid={paid}, watermark={}",
            job.blueprint, held.watermark
        );
    }
    // The owner clears the first spot. The same gate must also be able to
    // cut the original grass beside it, without a second admission.
    state
        .world
        .set_block(x, y, NORTH, state.registry.states.air);
    state.world.fold_overlay();
    if cut {
        attempt(&mut state, id, slot);
        assert_eq!(
            executor::next_cell(&state, id, handle).unwrap(),
            Some([x + 1, y, NORTH])
        );
        assert_eq!(stock(&state, id, "cobblestone"), before);
    }
    complete(&mut state, id, slot);
    let done = executor::status(&state, id, handle).unwrap();
    assert_eq!(done.state, ScriptStructureState::Committed);
    assert_eq!(block_name(&state, x, y, NORTH), "cobblestone");
    // Six gate pillars and lintel, or eleven wall stacks plus the uphill joint.
    let total = if cut { 26 } else { 34 };
    assert_eq!(before - stock(&state, id, "cobblestone"), total);
    assert_eq!(
        done.consumed
            .iter()
            .find(|m| m.resource == "minecraft:cobblestone")
            .unwrap()
            .quantity,
        total as u64
    );
    assert_eq!(stock(&state, id, "oak_door"), 3);
    eprintln!(
        "{} at {at:?}: paid={paid}->{total} watermark={}->{}",
        job.blueprint, partial.watermark, done.watermark
    );
    if !cut {
        state.entities.set_pos(slot, [1.5, 201.0, 2.5]);
        state
            .world
            .set_block(x, y, NORTH, state.registry.states.air);
        state.world.fold_overlay();
        assert_eq!(fort(&mut state, id).unwrap().structure, *handle);
        finish_site(&mut state, id);
        assert_eq!(
            executor::status(&state, id, handle).unwrap().watermark,
            done.watermark + 1
        );
        assert_eq!(before - stock(&state, id, "cobblestone"), total + 1);
        assert_eq!(block_name(&state, x, y, NORTH), "cobblestone");
        eprintln!(
            "restored {at:?} on {handle}: paid={total}->{}",
            before - stock(&state, id, "cobblestone")
        );
    }
}

#[test]
fn gate_clearance_does_not_uproot_a_later_flower() {
    interruption(true);
}

#[test]
fn a_paid_uphill_front_waits_for_a_foreign_block_then_repairs_its_footing_once() {
    interruption(false);
}

fn walk(state: &TickState, route: impl IntoIterator<Item = [i32; 3]>) {
    let mut previous = None;
    for [x, y, z] in route {
        let point = terrain::standing(state, [x, y + 1, z])
            .unwrap_or_else(|| panic!("no footing at {x} {y} {z}"));
        if let Some(last) = previous {
            for (a, b) in [(last, point), (point, last)] {
                assert!(
                    crate::tick::navigation::walk_edge(
                        &state.world,
                        &state.registry,
                        a,
                        b,
                        terrain::BODY.0,
                        terrain::BODY.1,
                        true
                    ),
                    "blocked walk {a:?} -> {b:?}"
                );
            }
        }
        previous = Some(point);
    }
}

fn hillside_house(direction: i32) -> (TickState, SettlementId, ScriptWorldBounds, BuildingId) {
    let (mut state, id) = hillside(direction);
    let floor = level(direction, 18, NORTH);
    let stone = state.registry.states.stone;
    let grass = block(&state, "minecraft:grass_block", &[]);
    // Keep the hillside running past the outward detour around the house;
    // flat ground beyond the fixture edge would leave a floating cliff.
    for x in 10..=26 {
        for z in -29..=-26 {
            let top = level(direction, x, z);
            for y in GROUND - 4..top {
                state.world.set_block(x, y, z, stone);
            }
            state.world.set_block(x, top, z, grass);
            for y in top + 1..=GROUND {
                state.world.set_block(x, y, z, state.registry.states.air);
            }
        }
    }
    let bounds = ScriptWorldBounds::new([16, floor, -24], [20, floor + 4, -20]).unwrap();
    for x in 16..=20 {
        for z in -24..=-20 {
            state.world.set_block(x, floor, z, stone);
            state.world.set_block(x, floor + 4, z, stone);
            if matches!(x, 16 | 20) || matches!(z, -24 | -20) {
                for y in floor + 1..floor + 4 {
                    state.world.set_block(x, y, z, stone);
                }
            }
        }
    }
    for (dy, half) in [(1, "lower"), (2, "upper")] {
        let door = block(
            &state,
            "minecraft:oak_door",
            &[("half", half), ("facing", "south")],
        );
        state.world.set_block(18, floor + dy, -20, door);
    }
    for (x, part) in [(17, "foot"), (18, "head")] {
        let bed = block(
            &state,
            "minecraft:red_bed",
            &[("part", part), ("facing", "east")],
        );
        state.world.set_block(x, floor + 1, -23, bed);
    }
    let path = block(&state, "minecraft:dirt_path", &[]);
    let flower = block(&state, "minecraft:poppy", &[]);
    let water = block(&state, "minecraft:water", &[]);
    state.world.set_block(18, floor, -19, path);
    state.world.set_block(24, floor + 1, NORTH, flower);
    state.world.set_block(25, floor, NORTH, water);
    state.world.fold_overlay();
    let house = buildings::certify(&mut state, id, BuildingKind::House, bounds).unwrap();
    (state, id, bounds, house)
}

#[test]
fn the_wall_keeps_the_occupied_hillside_house_and_its_walk_to_the_gate() {
    for direction in [-1, 1] {
        let (mut state, id, bounds, house) = hillside_house(direction);
        let floor = bounds.min[1];
        let path = block(&state, "minecraft:dirt_path", &[]);
        let flower = block(&state, "minecraft:poppy", &[]);
        let water = block(&state, "minecraft:water", &[]);
        let access = |state: &TickState| {
            let town = state.settlements.get(id).unwrap();
            let building = &town.buildings[&house];
            assert_eq!(building.bounds, bounds);
            buildings::inspect(state, BuildingKind::House, 1, bounds).unwrap();
            assert_eq!(
                layout::Network::walk(state, town).access_column(building),
                Some([18, floor, -19])
            );
            walk(
                state,
                (-21..=-19)
                    .map(|z| [18, floor, z])
                    .chain((8..18).rev().map(|x| [x, level(direction, x, -19), -19]))
                    .chain((-24..-19).rev().map(|z| [8, level(direction, 8, z), z])),
            );
        };
        access(&state);
        let before = stock(&state, id, "cobblestone");
        build_forts(&mut state, id);
        access(&state);
        assert_eq!(state.world.block_at(18, floor, -19), Some(path));
        assert_eq!(state.world.block_at(24, floor + 1, NORTH), Some(flower));
        assert_eq!(state.world.block_at(25, floor, NORTH), Some(water));
        assert!(!executor::area_held(
            &state,
            ScriptWorldBounds::new([15, floor, NORTH], [21, floor + 4, NORTH]).unwrap()
        ));
        let mut masonry = 8; // Well rim. Count the actual courses, not the bill.
        for (x, z, across) in ring_columns()
            .into_iter()
            .chain((23..=26).map(|x| (x, NORTH - 1, x - 8)))
            .chain((14..=22).map(|x| (x, NORTH - 4, 99)))
            .chain(
                [14, 22]
                    .into_iter()
                    .flat_map(|x| (NORTH - 3..=NORTH - 1).map(move |z| (x, z, 99))),
            )
        {
            let base = level(direction, x, z);
            if z == NORTH && matches!(x, 15..=21 | 24 | 25) {
                assert_ne!(block_name(&state, x, base + 1, z), "cobblestone");
                continue;
            }
            let mut top = base + if across.abs() <= 3 { 4 } else { 3 };
            if z == NORTH || z == 38 {
                top = top
                    .max(level(direction, x - 1, z) + 3)
                    .max(level(direction, x + 1, z) + 3);
            } else {
                top = top
                    .max(level(direction, x, z - 1) + 3)
                    .max(level(direction, x, z + 1) + 3);
            }
            for y in base + 1..=top {
                let door = across == 0 && y <= base + 2;
                let expected = if door { "oak_door" } else { "cobblestone" };
                assert_eq!(
                    block_name(&state, x, y, z),
                    expected,
                    "{direction}: {x} {y} {z}"
                );
                masonry += i32::from(!door);
            }
        }
        assert_eq!(before - stock(&state, id, "cobblestone"), masonry);
        assert_eq!(stock(&state, id, "oak_door"), 0);
        eprintln!(
            "house floor={floor}, gate={}, stone={masonry}, doors=4",
            level(direction, 8, NORTH)
        );
    }
}

fn build_streets(state: &mut TickState, id: SettlementId) -> Vec<[i32; 3]> {
    let chest = storage(state, id);
    let street = |state: &TickState| {
        street_site(
            state,
            state.settlements.get(id).unwrap(),
            &executor::source_images(state, id),
        )
    };
    for (n, name) in ["cobblestone_stairs", "oak_fence", "torch"]
        .into_iter()
        .enumerate()
    {
        let supply = ItemStack::new(item(state, name), 64);
        state.block_entities.get_mut(&chest).unwrap().slots[15 + n] = supply;
    }
    let mut posts = Vec::new();
    for _ in 0..48 {
        let Some(site) = street(state) else { break };
        if site.project.blueprint == layout::LAMP {
            posts.push(site.bounds.min);
        }
        assert!(begin_cells(state, site.project, site.bounds, site.cells));
        finish_site(state, id);
    }
    assert!(street(state).is_none(), "completed roads must settle");
    state.world.fold_overlay();
    assert_eq!(64 - stock(state, id, "oak_fence"), 2 * posts.len() as i32);
    assert_eq!(64 - stock(state, id, "torch"), posts.len() as i32);
    posts
}

#[test]
fn paid_lamps_light_the_paved_gate_routes_without_a_house() {
    let (mut state, id) = hillside(1);
    build_forts(&mut state, id);
    assert_eq!(stock(&state, id, "oak_door"), 0);
    let posts = build_streets(&mut state, id);
    state.day_time = 18_000;
    for &[x, y, z] in &posts {
        assert_eq!(block_name(&state, x, y, z), "oak_fence");
        assert_eq!(block_name(&state, x, y + 1, z), "oak_fence");
        assert_eq!(block_name(&state, x, y + 2, z), "torch");
    }
    let mut dark = Vec::new();
    for [dx, dz] in [[0, -1], [0, 1], [1, 0], [-1, 0]] {
        let mut route = Vec::new();
        let mut min = 15;
        for d in 0..=RING + 2 {
            let width = i32::from(d < RING);
            for side in -width..=width {
                let x = ANCHOR[0] + d * dx + side * dz;
                let z = ANCHOR[2] + d * dz + side * dx;
                // Look up from below: the gate lintel is not the sill.
                let y = (GROUND - 3..=GROUND + 3)
                    .find(|&y| terrain::standing(&state, [x, y + 1, z]).is_some())
                    .unwrap_or_else(|| panic!("no walkable surface at {x} {z}"));
                if d == RING {
                    assert_eq!(block_name(&state, x, y + 1, z), "oak_door");
                }
                if side == 0 {
                    route.push([x, y, z]);
                }
                if (2..RING).contains(&d) {
                    assert_ne!(
                        block_name(&state, x, y, z),
                        "grass_block",
                        "unpaved {x} {y} {z}"
                    );
                }
                if d <= RING {
                    let light = state.world.light_at(x, y + 1, z).unwrap().1;
                    min = min.min(light);
                    if light == 0 {
                        dark.push([x, y + 1, z]);
                    }
                }
            }
        }
        walk(&state, route);
        eprintln!("gate {dx},{dz} min_block_light={min}");
    }
    eprintln!("posts={posts:?}, dark={}", dark.len());
    assert!(
        dark.is_empty(),
        "dark cells: {:?}",
        &dark[..dark.len().min(16)]
    );
}
