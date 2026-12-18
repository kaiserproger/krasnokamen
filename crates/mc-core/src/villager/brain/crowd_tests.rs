use super::*;
use crate::settlements::{SettlementId, buildings::BuildingKind};
use crate::villager::mining_tests::{fixture, storage};

const DOOR: BlockPos = BlockPos { x: 8, y: 201, z: 8 };

// One narrow entrance with an overhanging roof. The two sides are otherwise
// disconnected, even for a villager able to climb a block.
fn house(state: &mut TickState) {
    for x in 5..=11 {
        for z in 7..=14 {
            state
                .world
                .set_block(x, 204, z, state.registry.states.stone);
            if z >= 8 && (x == 5 || x == 11 || z == 8 || z == 14) {
                for y in 201..204 {
                    state.world.set_block(x, y, z, state.registry.states.stone);
                }
            }
        }
    }
    for (y, half) in [(201, "lower"), (202, "upper")] {
        let id = block(
            state,
            "minecraft:birch_door",
            &[("half", half), ("facing", "north"), ("open", "false")],
        );
        state.world.set_block(DOOR.x, y, DOOR.z, id);
    }
    state.world.fold_overlay();
}

fn helper(state: &mut TickState, town: SettlementId, x: f64, z: f64) -> EntitySlot {
    let slot = villager(state, [x, 201.0, z]);
    state
        .entities
        .row_mut(slot)
        .villager
        .as_mut()
        .unwrap()
        .settlement = Some(town);
    slot
}

fn published_walk<const N: usize>(
    state: &mut TickState,
    residents: [EntitySlot; N],
) -> [[f64; 3]; N] {
    let before = residents.map(|slot| state.entities.pos(slot));
    let (output, _, _) = crate::tick::run_tick(state, &[]);
    std::array::from_fn(|i| {
        let id = state.entities.body(residents[i]).id;
        let pos = output
            .snapshot
            .entities
            .iter()
            .find(|view| view.id == id)
            .unwrap()
            .position;
        // A route can jump onto a chest, but that adds no horizontal speed.
        let [x, y, z] = before[i];
        assert!(
            (x - pos[0]).powi(2) + (z - pos[2]).powi(2) <= 0.16 * 0.16 && (y - pos[1]).abs() <= 0.6,
            "non-walk step {:?} -> {pos:?}",
            before[i]
        );
        if at(pos) == DOOR {
            let door = state.world.block_at(DOOR.x, DOOR.y, DOOR.z).unwrap();
            assert!(
                state
                    .registry
                    .blocks
                    .by_id(mc_world::BlockStateId(door))
                    .unwrap()
                    .properties
                    .iter()
                    .any(|(k, v)| k == "open" && v == "true")
            );
        }
        pos
    })
}

#[test]
fn unassigned_day_strolls_clear_the_entrance_and_leave_the_house_without_reentry() {
    let mut state = control_state();
    state.day_time = 3000;
    let town = state
        .settlements
        .create(
            &mut state.settlement_sequence,
            "town".into(),
            "owner".into(),
            [8, 201, 8],
            16,
        )
        .unwrap();
    house(&mut state);
    let residents = [
        (6.5, 10.5),
        (10.5, 10.5),
        (7.5, 7.5),
        (8.5, 7.5),
        (9.5, 7.5),
    ]
    .map(|(x, z)| helper(&mut state, town, x, z));
    let mut crossed = [false; 2];
    let mut outside = [false, false, true, true, true];
    let mut dispersed = [false; 5];
    for tick in 0..200 {
        let positions = published_walk(&mut state, residents);
        for (i, pos) in positions.into_iter().enumerate() {
            let v = state.entities.row(residents[i]).villager.as_ref().unwrap();
            assert_eq!((v.data.profession, v.job_site), (Profession::None, None));
            if i < 2 {
                crossed[i] |= at(pos) == DOOR;
            }
            assert!(
                !outside[i] || pos[2] < 9.0,
                "day stroll walked back into the house: {positions:?}"
            );
            outside[i] |= pos[2] < 8.0;
            dispersed[i] |= pos[2] < 8.0 && distance(pos, centre(DOOR)) >= 4.0;
        }
        if tick >= 120 {
            assert!(
                positions
                    .iter()
                    .filter(|&&p| distance(p, centre(DOOR)) < 4.0)
                    .count()
                    <= 1,
                "entrance still crowded at tick {tick}: {positions:?}"
            );
        }
    }
    assert_eq!(crossed, [true; 2]);
    assert_eq!(dispersed, [true; 5]);
}

#[test]
fn shepherd_and_unemployed_helper_use_both_sources_through_one_door() {
    let (mut state, shepherd, mut worker) = fixture(BuildingKind::Workshop(Profession::Shepherd));
    state.gamerules.insert("spawn_mobs".into(), "false".into());
    state
        .gamerules
        .insert("advance_time".into(), "false".into());
    let town = worker.settlement.unwrap();
    worker.data.profession = Profession::Shepherd;
    worker.job_site_dimension = state.dimension.name().into();
    let job = worker.job_site.unwrap();
    state
        .world
        .set_block(job.x, job.y, job.z, block(&state, "minecraft:loom", &[]));
    state.entities.set_pos(shepherd, [3.5, 201.0, 4.5]);
    let sources = [6, 10].map(|x| BlockPos { x, y: 201, z: 11 });
    let shears = item(&state, "minecraft:shears");
    for source in sources {
        storage(&mut state, &worker, [source.x, source.y, source.z]);
        state
            .block_entities
            .get_mut(&(source.x, source.y, source.z))
            .unwrap()
            .slots[0] = ItemStack::new(shears, 1);
    }
    state.settlements.get_mut(town).unwrap().bootstrap_storage = Some([6, 201, 11]);
    state.entities.row_mut(shepherd).villager = Some(worker);
    let residents = [shepherd, helper(&mut state, town, 9.5, 4.5)];
    let sheep = state
        .registry
        .entity_types
        .id_of(&mc_data::Identifier::parse("minecraft:sheep").unwrap())
        .unwrap();
    let flock = [6.5, 10.5].map(|x| state.spawn_mob(sheep, [x, 201.0, 13.5], 8.0));
    house(&mut state);
    let mut crossed = [false; 2];
    let mut fetching = [false; 2];
    let mut parallel = false;
    for _ in 0..240 {
        let positions = published_walk(&mut state, residents);
        let mut targets = [None; 2];
        for (i, slot) in residents.into_iter().enumerate() {
            let v = state.entities.row(slot).villager.as_ref().unwrap();
            if i == 0 {
                assert_eq!(
                    (v.data.profession, v.job_site),
                    (Profession::Shepherd, Some(job))
                );
            } else {
                assert_eq!((v.data.profession, v.job_site), (Profession::None, None));
            }
            crossed[i] |= at(positions[i]) == DOOR;
            if !v.navigation_path.is_empty() && v.route_owner == RouteOwner::Errand {
                targets[i] = v.navigation_target.filter(|p| sources.contains(p));
            }
            if v.inventory.iter().flatten().any(|s| s.item_id == shears) {
                assert!(crossed[i], "tool taken from beyond the wall");
                fetching[i] = true;
            }
        }
        if targets.iter().all(Option::is_some) {
            assert_ne!(targets[0], targets[1], "workers converged on one source");
            parallel = true;
        }
    }
    assert!(
        parallel,
        "the second stocked source went unused while the first was claimed"
    );
    assert_eq!(fetching, [true; 2]);
    for id in flock {
        let row = state.entities.row(state.entities.slot_of(id).unwrap());
        assert_ne!(
            crate::tick::wool_of(&row.appearance) & 0x10,
            0,
            "sheep not sheared"
        );
    }
}

#[test]
fn one_chest_with_two_shears_serves_two_sequential_workers_without_backoff() {
    let mut state = control_state();
    state.day_time = 3000;
    let town = state
        .settlements
        .create(
            &mut state.settlement_sequence,
            "town".into(),
            "owner".into(),
            [8, 201, 8],
            16,
        )
        .unwrap();
    let first = helper(&mut state, town, 9.5, 6.5);
    let second = helper(&mut state, town, 10.5, 7.5);
    let chest = BlockPos {
        x: 10,
        y: 201,
        z: 6,
    };
    let mut worker = state.entities.row_mut(first).villager.take().unwrap();
    storage(&mut state, &worker, [chest.x, chest.y, chest.z]);
    worker.navigation_target = Some(chest);
    worker.navigation_path = vec![chest];
    worker.route_owner = RouteOwner::Errand;
    state.entities.row_mut(first).villager = Some(worker);
    let shears = item(&state, "minecraft:shears");
    let key = (chest.x, chest.y, chest.z);
    for stack in &mut state.block_entities.get_mut(&key).unwrap().slots[..2] {
        *stack = ItemStack::new(shears, 1);
    }
    let sheep = state.registry.entity_type_id("minecraft:sheep").unwrap();
    state.spawn_mob(sheep, [6.5, 201.0, 10.5], 8.0);
    state.world.fold_overlay();
    step(&mut state);
    for slot in [first, second] {
        let v = state.entities.row(slot).villager.as_ref().unwrap();
        assert!(
            v.inventory
                .iter()
                .flatten()
                .any(|s| s.item_id == shears && s.count == 1),
            "{slot:?} missed the available shears, backoff {} at {}",
            v.shepherd_at,
            state.tick
        );
    }
    assert!(
        state.block_entities[&key]
            .slots
            .iter()
            .all(ItemStack::is_empty)
    );
}
