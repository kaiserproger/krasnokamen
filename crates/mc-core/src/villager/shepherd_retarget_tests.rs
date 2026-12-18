use super::{BuildingKind, ItemStack, TickState, VillagerProfession, carried, mining, sheep};
use crate::boundary::{BlockPos, PlayerInput};
use crate::command_console::ConsoleCommand;
use crate::settlements::{
    self,
    allocator::tests::{block, test_state, villager},
    buildings, construction,
};
use crate::tick::{navigation::distance, run_tick, wool_of};
use crate::villager::RouteOwner;
use mc_script::ScriptWorldBounds;

fn command(text: &str) -> PlayerInput {
    PlayerInput::ConsoleCommand(ConsoleCommand::new(text.into()).0)
}

const CHEST: (i32, i32, i32) = (14, 201, 6);

fn work_site() -> TickState {
    let mut state = test_state();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/vanilla");
    state.registry = std::sync::Arc::new(crate::registry::CoreRegistry::load(Some(&root)).unwrap());
    for _ in 0..2_000 {
        run_tick(&mut state, &[]);
    }
    // The centre ticket keeps the eastern neighbour loaded and block-ticking
    // even after the neighbour loses its own entity-ticking ticket.
    run_tick(&mut state, &[command("forceload add 0 0 16 0")]);
    let want = state.desired_chunks();
    state.world.ensure_blocking(&want);
    for x in 16..=21 {
        for z in 6..=11 {
            state
                .world
                .set_block(x, 200, z, state.registry.states.stone);
            for y in 201..=204 {
                state.world.set_block(x, y, z, state.registry.states.air);
            }
        }
    }
    for x in 10..=15 {
        for z in 9..=13 {
            for y in 190..200 {
                state.world.set_block(x, y, z, state.registry.states.stone);
            }
        }
    }
    let station = block(&state, "minecraft:smithing_table", &[]);
    let chest = block(&state, "minecraft:chest", &[]);
    state.world.set_block(13, 201, 10, station);
    state.world.set_block(CHEST.0, CHEST.1, CHEST.2, chest);
    state.world.fold_overlay();
    state
}

#[test]
fn employed_miner_abandons_a_newly_inactive_sheep_and_banks_one_live_yield() {
    let mut state = work_site();
    let town = state
        .settlements
        .create(
            &mut state.settlement_sequence,
            "workers".into(),
            "owner".into(),
            [8, 201, 8],
            16,
        )
        .unwrap();
    let mine = buildings::certify(
        &mut state,
        town,
        BuildingKind::Mine,
        ScriptWorldBounds::new([10, 199, 9], [15, 204, 13]).unwrap(),
    )
    .unwrap();
    buildings::certify(
        &mut state,
        town,
        BuildingKind::Storage,
        ScriptWorldBounds::new([11, 200, 4], [15, 204, 8]).unwrap(),
    )
    .unwrap();
    let wool = mining::item_id(&state, "white_wool").unwrap();
    let shears = mining::item_id(&state, "shears").unwrap();
    let planks = mining::item_id(&state, "oak_planks").unwrap();
    let mut slots = vec![ItemStack::EMPTY; 27];
    slots[0] = ItemStack::new(shears, 1);
    slots[1] = ItemStack::new(wool, 2);
    slots[2] = ItemStack::new(planks, 3);
    state.block_entities.insert(
        CHEST,
        crate::tick::BlockEntityState {
            slots,
            furnace: None,
        },
    );
    let miner = villager(&mut state, [13.5, 201.0, 8.5]);
    let id = state.entities.body(miner).id;
    settlements::bind(&mut state, town, id).unwrap();
    let worker = state.entities.row(miner).uuid;
    let job = BlockPos {
        x: 13,
        y: 201,
        z: 10,
    };
    for _ in 0..400 {
        run_tick(&mut state, &[]);
        let v = state.entities.row(miner).villager.as_ref().unwrap();
        if v.mining_progress.building == mine.0 {
            break;
        }
    }
    let v = state.entities.row(miner).villager.as_ref().unwrap();
    assert_eq!(
        v.mining_progress.building,
        mine.0,
        "worker={worker} job={:?} profession={:?} feet={:?}",
        v.job_site,
        v.data.profession,
        state.entities.pos(miner)
    );
    let east = BlockPos {
        x: 19,
        y: 201,
        z: 8,
    };
    let west = BlockPos { x: 4, y: 201, z: 8 };
    let first = sheep(&mut state, [19.5, 201.0, 8.5], 0);
    let other = sheep(&mut state, [4.5, 201.0, 8.5], 0);
    for animal in [first, other] {
        state.entities.row_mut(animal).controls.no_ai = true;
    }
    construction::request_build(&mut state, town, "house").unwrap();
    let demand = |s: &TickState| construction::wool_demand(s, town).unwrap().color;
    assert_eq!(demand(&state), Some(0));
    eprintln!(
        "ORDER tick={} worker={worker} mine={} feet={:?} sheep={}/{} white=2",
        state.tick,
        mine.0,
        state.entities.pos(miner),
        state.entities.row(first).uuid,
        state.entities.row(other).uuid
    );

    let chest = BlockPos {
        x: CHEST.0,
        y: CHEST.1,
        z: CHEST.2,
    };
    let deadline = state.tick + 2_000;
    let mut chosen = false;
    let mut redirected = false;
    let mut returning = false;
    let mut load = 0;
    let mut delivered = None;
    loop {
        let before = state.entities.pos(miner);
        assert!(
            state.tick < deadline,
            "worker={worker} feet={before:?} chosen={chosen} redirected={redirected} load={load} returning={returning} delivery={delivered:?}"
        );
        // Work and container commits precede this tick's movement. On the
        // shear tick the miner can already be walking away from the sheep.
        let range_sq = distance(before, state.entities.pos(other));
        let at_chest =
            load > 0 && delivered.is_none() && mining::at_container(&state, miner, chest);
        if chosen && state.world.is_active(1, 0) {
            run_tick(&mut state, &[command("forceload remove 16 0")]);
            assert_eq!(demand(&state), Some(0));
            eprintln!(
                "REMOVE tick={} loaded={} block={} active={} feet={:?}",
                state.tick,
                state.world.has_chunk(1, 0),
                state.world.is_block_active(1, 0),
                state.world.is_active(1, 0),
                state.entities.pos(miner)
            );
        } else {
            run_tick(&mut state, &[]);
        }
        let feet = state.entities.pos(miner);
        let row = state.entities.row(miner);
        let v = row.villager.as_ref().unwrap();
        assert_eq!(row.uuid, worker);
        assert_eq!(v.settlement, Some(town));
        assert_eq!(v.data.profession, VillagerProfession::Miner);
        assert_eq!(v.job_site, Some(job));
        assert_eq!(v.mining_progress.building, mine.0);
        assert!(state.world.has_chunk(1, 0) && state.world.is_block_active(1, 0));
        assert_eq!(state.world.is_active(1, 0), !chosen);
        assert!(state.world.is_active(0, 0));
        assert!(
            (0.0..16.0).contains(&feet[0]) && (0.0..16.0).contains(&feet[2]),
            "left simulation at tick={} {before:?}->{feet:?} {:?} goal={:?} next={:?} remaining={}",
            state.tick,
            v.route_owner,
            v.navigation_target,
            v.navigation_path.last(),
            v.navigation_path.len()
        );
        assert!(state.entities.body(first).alive && state.entities.body(other).alive);
        assert_eq!(state.entities.pos(first), [19.5, 201.0, 8.5]);
        assert_eq!(wool_of(&state.entities.row(first).appearance), 0);
        let route = |goal| {
            v.route_owner == RouteOwner::Errand
                && v.navigation_target == Some(goal)
                && !v.navigation_path.is_empty()
        };
        let stored = &state.block_entities[&CHEST].slots;
        let bank: i32 = stored
            .iter()
            .filter(|s| s.item_id == wool)
            .map(|s| s.count)
            .sum();
        let carry = carried(v, wool);
        let cut = wool_of(&state.entities.row(other).appearance);
        let mut tools = v
            .inventory
            .iter()
            .flatten()
            .chain(stored)
            .filter(|s| s.item_id == shears);
        let tool = tools.next().unwrap();
        assert_eq!(tool.count, 1);
        assert!(tools.next().is_none());
        assert_eq!(tool.damage.unwrap_or(0), if cut == 0 { 0 } else { 1 });
        if chosen {
            assert!(
                !route(east),
                "still pursuing the inactive sheep at {}",
                state.tick
            );
        } else if route(east) && feet[0] > before[0] && feet[0] >= 15.7 {
            assert_eq!(carried(v, shears), 1);
            assert_eq!(demand(&state), Some(0));
            assert!(v.navigation_path.iter().any(|cell| cell.x >= 16));
            eprintln!(
                "EAST tick={} {before:?}->{feet:?} goal={east:?} next={:?} path={} wear={:?}",
                state.tick,
                v.navigation_path.last(),
                v.navigation_path.len(),
                tool.damage
            );
            chosen = true;
        }
        if chosen && !redirected && route(west) && feet[0] < before[0] {
            assert_eq!(cut, 0);
            eprintln!(
                "WEST tick={} {before:?}->{feet:?} goal={west:?} path={}",
                state.tick,
                v.navigation_path.len()
            );
            redirected = true;
        }
        if load == 0 && cut != 0 {
            assert!(
                redirected && range_sq <= 9.0,
                "shear at {}: {before:?}->{feet:?} distance²={range_sq}",
                state.tick
            );
            assert!((1..=3).contains(&carry));
            load = carry;
            eprintln!(
                "SHEAR tick={} {before:?}->{feet:?} distance²={range_sq} load={load} bank={bank} wear={:?}",
                state.tick, tool.damage
            );
        }
        assert_eq!(cut, if load == 0 { 0 } else { 0x10 });
        if !returning && carry > 0 && route(chest) && feet[0] > before[0] {
            returning = true;
            eprintln!(
                "RETURN tick={} {before:?}->{feet:?} goal={chest:?} carry={carry}",
                state.tick
            );
        }
        if delivered.is_none() && bank > 2 {
            assert!(
                returning && at_chest,
                "deposit at {}: {before:?}->{feet:?}",
                state.tick
            );
            assert!(construction::wool_demand(&state, town).is_none());
            delivered = Some(state.tick);
            eprintln!(
                "BANK tick={} {before:?}->{feet:?} load={load} carry={carry} bank={bank}",
                state.tick
            );
        }
        if let Some(at) = delivered {
            assert_eq!((carry, bank), (0, 2 + load));
            if state.tick >= at + 120 {
                eprintln!(
                    "SETTLED tick={} worker={worker} carry={carry} bank={bank} wear={:?}",
                    state.tick, tool.damage
                );
                break;
            }
        } else {
            assert_eq!((carry, bank), (load, 2));
        }
    }
}
