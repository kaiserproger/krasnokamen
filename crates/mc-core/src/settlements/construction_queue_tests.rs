//! D8 queue rules: several owner requests, funded ones lift, the entry order
//! otherwise holds, and the queue is bounded.
use super::tests::{fixture, fund, fund_at, open_plan};
use super::*;
use crate::dimensions::Dimension;
use crate::settlements::allocator::tests::block;
use crate::tick_budget::SITE_SLICES;
use mc_data::ItemStack;
use std::sync::Arc;

/// Owner D8: a request whose materials are in storage moves ahead of unfunded
/// ones, so a funded request queued behind an unfunded head starts first while
/// the head keeps its position.
#[test]
fn a_funded_queued_order_lifts_over_an_unfunded_head() {
    let (mut state, id, _slot) = fixture();
    open_plan(&mut state);
    // The head cannot be funded from this fixture's stock; the house can.
    let head = OwnerOrder {
        seq: 0,
        blueprint: "spanish_plaza".into(),
        level: 1,
        building: None,
    };
    let lifted = OwnerOrder {
        seq: 0,
        blueprint: "house".into(),
        level: 1,
        building: None,
    };
    {
        let record = state.settlements.get_mut(id).unwrap();
        access::push_order(record, head);
        access::push_order(record, lifted);
    }
    fund(&mut state, "house", 1);
    // The site sweep may need several passes before the funded lot is found.
    for _ in 0..64 {
        plan(&mut state, id);
        if !state.settlements.get(id).unwrap().projects.is_empty() {
            break;
        }
    }
    let record = state.settlements.get(id).unwrap();
    assert_eq!(
        access::projects(record)
            .map(|project| project.blueprint.as_str())
            .collect::<Vec<_>>(),
        ["house"],
        "the funded request started while the unfunded head waited"
    );
    assert_eq!(
        access::orders(record)
            .map(|order| order.blueprint.as_str())
            .collect::<Vec<_>>(),
        ["spanish_plaza"],
        "the unfunded head keeps its place"
    );
}

/// The queue is bounded and the refusal names the limit.
#[test]
fn the_queue_refuses_an_order_beyond_its_limit() {
    let (mut state, id, _) = fixture();
    let record = state.settlements.get_mut(id).unwrap();
    for _ in 0..MAX_ORDERS {
        access::push_order(
            record,
            OwnerOrder {
                seq: 0,
                blueprint: "house".into(),
                level: 1,
                building: None,
            },
        );
    }
    let refused = request_build(&mut state, id, "house").unwrap_err();
    assert!(
        refused.contains(&MAX_ORDERS.to_string()),
        "the refusal names the queue limit: {refused}"
    );
}

/// One admission per planning pass, and a settlement may hold several projects
/// once each is funded on top of the others (D8).
#[test]
fn a_pass_admits_one_project_and_a_second_pass_admits_the_next() {
    let (mut state, id, _slot) = fixture();
    open_plan(&mut state);
    for _ in 0..2 {
        access::push_order(
            state.settlements.get_mut(id).unwrap(),
            OwnerOrder {
                seq: 0,
                blueprint: "house".into(),
                level: 1,
                building: None,
            },
        );
    }
    // Two houses' worth: the fixture writes one bill, so double every stack.
    fund(&mut state, "house", 1);
    for stack in state
        .block_entities
        .get_mut(&(1, 201, 1))
        .unwrap()
        .slots
        .iter_mut()
        .filter(|stack| stack.count > 0)
    {
        stack.count *= 2;
    }
    let mut passes = 0;
    while access::projects(state.settlements.get(id).unwrap()).count() == 0 && passes < 64 {
        plan(&mut state, id);
        passes += 1;
    }
    assert_eq!(
        access::projects(state.settlements.get(id).unwrap()).count(),
        1,
        "the first admission"
    );
    let mut passes = 0;
    while access::projects(state.settlements.get(id).unwrap()).count() == 1 && passes < 64 {
        plan(&mut state, id);
        passes += 1;
    }
    let record = state.settlements.get(id).unwrap();
    assert_eq!(
        access::projects(record).count(),
        2,
        "the next pass admits the second funded project"
    );
    let mut handles: Vec<&str> = access::projects(record)
        .map(|project| project.structure.as_str())
        .collect();
    handles.sort_unstable();
    handles.dedup();
    assert_eq!(handles.len(), 2, "each project owns its own structure");
}

/// The joint proof: a second project is not admitted out of the first one's
/// materials, even though it would be fundable on its own.
#[test]
fn the_joint_proof_keeps_a_second_project_out_of_the_first_ones_stock() {
    let (mut state, id, _slot) = fixture();
    open_plan(&mut state);
    for _ in 0..2 {
        access::push_order(
            state.settlements.get_mut(id).unwrap(),
            OwnerOrder {
                seq: 0,
                blueprint: "house".into(),
                level: 1,
                building: None,
            },
        );
    }
    fund(&mut state, "house", 1);
    for _ in 0..64 {
        plan(&mut state, id);
    }
    let record = state.settlements.get(id).unwrap();
    assert_eq!(
        access::projects(record).count(),
        1,
        "the second house is not funded on top of the first"
    );
    assert_eq!(
        access::orders(record)
            .map(|order| order.blueprint.as_str())
            .collect::<Vec<_>>(),
        ["house"],
        "the refused request keeps its place in the queue"
    );
}

/// The fixture town with its owner joined inside it, a house funded after the
/// join tick (whose planning pass then has no sweep to start), and the number
/// of street frontages its site sweep walks.
fn owner_in_open_plan() -> (TickState, SettlementId, usize) {
    const CONN: mc_domain::ConnectionId = mc_domain::ConnectionId(7);
    let (mut state, id, _slot) = fixture();
    open_plan(&mut state);
    crate::tick::run_tick(
        &mut state,
        &[crate::boundary::PlayerInput::Join {
            connection: CONN,
            uuid: uuid::Uuid::nil(),
            name: "Mayor".into(),
            permission_level: 0,
        }],
    );
    state.settlements.get_mut(id).unwrap().owner = Some(uuid::Uuid::nil().to_string());
    let entity = state.connections.entity_of(CONN).unwrap();
    let slot = state.entities.slot_of(entity).unwrap();
    state.entities.set_pos(slot, [8.5, 201.0, 8.5]);
    fund(&mut state, "house", 1);
    assert_eq!(examined(&state, id), None);
    let frontages = layout::Network::for_construction(&state, state.settlements.get(id).unwrap())
        .frontage()
        .len();
    assert!(
        frontages > 2 * SITE_ATTEMPTS as usize,
        "the sweep must outlast two slices: {frontages} frontages"
    );
    (state, id, frontages)
}

fn examined(state: &TickState, id: SettlementId) -> Option<u32> {
    state
        .settlements
        .site_sweep
        .get(&id)
        .and_then(|sweeps| sweeps.examined("house"))
}

/// One whole server tick and the chat lines it sent.
fn tick_chat(state: &mut TickState, inputs: &[crate::boundary::PlayerInput]) -> Vec<String> {
    let (_, outbox, _) = crate::tick::run_tick(state, inputs);
    outbox
        .into_iter()
        .flat_map(|(_, changes)| changes)
        .filter_map(|change| match change {
            crate::boundary::PlayerChange::Chat { message } => Some(message),
            _ => None,
        })
        .collect()
}

/// Lots examined since the last call (site search cost observer).
fn lots_examined() -> u32 {
    site_refusals::EXAMINED.with(|lots| lots.replace(0))
}

/// Owner D42, after pin 7e421d34c060 (one 4.3 s command tick) and 38c3f1cdf
/// (one inline site slice per command): the command queues the order and
/// answers at once; order turns, one per tick from the tick's site budget,
/// take one slice each and start it as soon as its sweep is complete.
#[test]
fn an_owner_order_answers_at_once_and_its_turns_start_it() {
    let (mut state, id, frontages) = owner_in_open_plan();
    let bound = SITE_SLICES * SITE_ATTEMPTS;
    lots_examined();
    let chat = tick_chat(
        &mut state,
        &[crate::boundary::PlayerInput::Command {
            connection: mc_domain::ConnectionId(7),
            command: "settlement build house".into(),
            permission_level: 0,
        }],
    );
    assert_eq!(chat, ["Queued house: waiting for a site"]);
    let lots = lots_examined();
    assert!(lots <= bound, "the command tick examined {lots} lots");
    let record = state.settlements.get(id).unwrap();
    assert!(record.projects.is_empty());
    assert_eq!(
        access::orders(record)
            .map(|order| order.blueprint.as_str())
            .collect::<Vec<_>>(),
        ["house"]
    );
    let slices = frontages.div_ceil(SITE_ATTEMPTS as usize);
    let mut ticks = 0;
    let mut chat = Vec::new();
    while state.settlements.get(id).unwrap().projects.is_empty() {
        chat.extend(tick_chat(&mut state, &[]));
        ticks += 1;
        let lots = lots_examined();
        assert!(
            lots <= SITE_SLICES * SITE_ATTEMPTS,
            "tick {ticks} examined {lots} lots"
        );
        assert!(
            ticks <= slices,
            "{ticks} ticks after the command for a sweep of {slices} slices ({frontages} frontages)"
        );
    }
    assert!(
        chat.iter()
            .any(|line| line == "Started house construction.")
    );
    let record = state.settlements.get(id).unwrap();
    assert_eq!(record.projects[0].blueprint, "house");
    assert!(record.projects[0].ordered);
    assert_eq!(access::orders(record).count(), 0);
}

/// A settlement six chunks east per `index` with the fixture's own layout: its
/// three-by-three chunks loaded flat, its anchor chunk simulated and a chest
/// holding one house bill. Plans of radius 48 then never overlap.
fn crowd_settlement(state: &mut TickState, index: i32, floor: i32) -> SettlementId {
    let (cx, x0) = (6 * index, 96 * index);
    state
        .world
        .ensure_blocking(&rustc_hash::FxHashMap::from_iter(
            (cx - 1..=cx + 1)
                .flat_map(|x| (-1..=1).map(move |z| (crate::boundary::ChunkPos { x, z }, 0))),
        ));
    for x in x0 - 16..x0 + 32 {
        for z in -16i32..32 {
            state
                .world
                .set_block(x, floor, z, state.registry.states.stone);
            for y in floor + 1..floor + 24 {
                state.world.set_block(x, y, z, state.registry.states.air);
            }
        }
    }
    let chest = (x0 + 1, floor + 1, 1);
    state.world.set_block(
        chest.0,
        chest.1,
        chest.2,
        block(state, "minecraft:chest", &[]),
    );
    state.world.fold_overlay();
    state.block_entities.insert(
        chest,
        crate::tick::BlockEntityState {
            slots: vec![ItemStack::EMPTY; 27],
            furnace: None,
        },
    );
    state.tickets.insert(
        format!("crowd{index}"),
        (crate::boundary::ChunkPos { x: cx, z: 0 }, 0),
    );
    state.refresh_active_chunks(0);
    let id = state
        .settlements
        .create(
            &mut state.settlement_sequence,
            format!("crowd{index}"),
            "owner".into(),
            [x0 + 8, floor + 1, 8],
            48,
        )
        .unwrap();
    state.settlements.get_mut(id).unwrap().bootstrap_storage = Some([chest.0, chest.1, chest.2]);
    fund_at(state, chest, "house", 1);
    id
}

/// Owner D42: many owners ordering in one tick share the server's one site
/// budget. No tick examines more than its slices, however many orders wait;
/// the order turns serve the settlements in turn, and every order starts.
#[test]
fn simultaneous_orders_share_one_bounded_site_budget_and_all_start() {
    let (mut state, first, _) = owner_in_open_plan();
    let mut ids = vec![first];
    for index in 1..4 {
        ids.push(crowd_settlement(&mut state, index, 200));
    }
    let bound = SITE_SLICES * SITE_ATTEMPTS;
    lots_examined();
    // Every order arrives in the same tick: the requests and that tick's site
    // work share one budget.
    for &id in &ids {
        assert_eq!(
            request_build(&mut state, id, "house").unwrap(),
            OrderOutcome::Queued {
                reason: site_refusals::WAITING_FOR_SITE.into()
            }
        );
    }
    let mut turns = Vec::new();
    for tick in 0..400 {
        state.tick_budget.reset(state.tick);
        crate::settlements::construction::tick(&mut state);
        let lots = lots_examined();
        assert!(lots <= bound, "tick {tick} examined {lots} lots");
        turns.push(state.settlements.site_turn);
        if ids.iter().all(|&id| {
            access::projects(state.settlements.get(id).unwrap())
                .next()
                .is_some()
        }) {
            break;
        }
        state.tick += 1;
    }
    assert_eq!(
        turns[..ids.len()],
        ids.iter().copied().map(Some).collect::<Vec<_>>(),
        "the first turns serve every settlement once, in id order"
    );
    for id in ids {
        let record = state.settlements.get(id).unwrap();
        assert_eq!(
            access::projects(record)
                .map(|project| project.blueprint.as_str())
                .collect::<Vec<_>>(),
            ["house"],
            "settlement {id:?} started its order: {:?}; refusals {:?}",
            pending_reason_at(&state, id, 0),
            state.settlements.order_refusal
        );
        assert_eq!(access::orders(record).count(), 0);
    }
}

fn quota_world(dimension: Dimension, registry: Arc<crate::registry::CoreRegistry>) -> TickState {
    struct EmptyTerrain {
        air: mc_world::BlockStateId,
        biome: mc_data::Identifier,
        geometry: mc_world::ChunkGeometry,
    }
    impl mc_world::ChunkGenerator for EmptyTerrain {
        fn generate(&self, pos: mc_world::ChunkPos) -> mc_world::Chunk {
            mc_world::Chunk::empty_with_geometry(pos, self.air, self.biome.clone(), self.geometry)
        }
    }
    let geometry = dimension.geometry();
    let air = mc_world::BlockStateId(registry.states.air);
    let world = crate::world::ChunkWorld::in_dimension(
        42,
        dimension,
        Arc::new(EmptyTerrain {
            air,
            biome: mc_data::Identifier::parse("minecraft:plains").unwrap(),
            geometry,
        }),
        &registry,
        air,
        [8, 65, 8],
    );
    let mut state = TickState::new(registry, world, 0, 512);
    state.dimension = dimension;
    state.day_time = 3000;
    state.gamerules.insert("spawn_mobs".into(), "false".into());
    for x in -1..=1 {
        for z in -1..=1 {
            state.tickets.insert(
                format!("quota-{x}-{z}"),
                (crate::boundary::ChunkPos { x, z }, 0),
            );
        }
    }
    state
}

#[test]
fn whole_server_site_tick_bounds_three_worlds_and_each_order_starts() {
    use Dimension::{End, Nether, Overworld};
    let registry = Arc::new(crate::registry::CoreRegistry::load(None).unwrap());
    let mut state = quota_world(Overworld, Arc::clone(&registry));
    let first = crowd_settlement(&mut state, 0, 64);
    request_build(&mut state, first, "house").unwrap();
    let mut children = Vec::new();
    for dimension in [Nether, End] {
        let mut world = quota_world(dimension, Arc::clone(&registry));
        world.settlement_sequence = state.settlement_sequence;
        let id = crowd_settlement(&mut world, 0, 64);
        state.settlement_sequence = world.settlement_sequence;
        request_build(&mut world, id, "house").unwrap();
        state.other_dimensions.insert(dimension, Box::new(world));
        children.push((dimension, id));
    }
    // Off the planner clock: each dimension has exactly one ready order turn.
    state.tick = 1;
    lots_examined();
    crate::tick::run_tick(&mut state, &[]);
    let lots = lots_examined();
    assert!(
        lots <= SITE_SLICES * SITE_ATTEMPTS,
        "one tick examined {lots} lots"
    );
    assert!(examined(&state, first).is_some_and(|lots| lots > 0));
    assert!(examined(&state.other_dimensions[&Nether], children[0].1).is_some_and(|lots| lots > 0));
    assert_eq!(
        examined(&state.other_dimensions[&End], children[1].1),
        None,
        "a third ready sweep must not refill the allowance"
    );
    let all_started = |state: &TickState| {
        [(Overworld, first), children[0], children[1]]
            .into_iter()
            .all(|(dimension, id)| {
                let world = if dimension == Overworld {
                    state
                } else {
                    &state.other_dimensions[&dimension]
                };
                let record = world.settlements.get(id).unwrap();
                access::projects(record)
                    .any(|project| project.ordered && project.blueprint == "house")
                    && access::orders(record).next().is_none()
            })
    };
    for _ in 0..64 {
        if all_started(&state) {
            break;
        }
        crate::tick::run_tick(&mut state, &[]);
        let lots = lots_examined();
        assert!(
            lots <= SITE_SLICES * SITE_ATTEMPTS,
            "tick {} examined {lots} lots",
            state.tick
        );
    }
    assert!(
        all_started(&state),
        "the late dimension must also start its queued house"
    );
}

const QUOTA_STUMP: [i32; 3] = [24, 65, 24];

fn nether_stump(
    registry: Arc<crate::registry::CoreRegistry>,
    settlement_sequence: u64,
) -> (TickState, SettlementId, mc_domain::EntityId, u32) {
    let mut nether = quota_world(Dimension::Nether, registry);
    nether.settlement_sequence = settlement_sequence;
    let id = crowd_settlement(&mut nether, 0, 64);
    let base = QUOTA_STUMP;
    let job = [26, 65, 24];
    let camp = BuildingId((id.0 << 32) | 1);
    let dirt = block(&nether, "minecraft:dirt", &[]);
    let sapling = block(&nether, "minecraft:oak_sapling", &[]);
    nether.world.set_block(base[0], base[1] - 1, base[2], dirt);
    nether.world.fold_overlay();
    let record = nether.settlements.get_mut(id).unwrap();
    record.building_sequence = 1;
    record.buildings.insert(
        camp,
        buildings::Building {
            id: camp,
            settlement: id,
            kind: BuildingKind::LumberCamp,
            level: 1,
            bounds: ScriptWorldBounds::new([26, 64, 24], [27, 66, 25]).unwrap(),
            work_points: vec![job],
            revision: 1,
            natural_zone: true,
        },
    );
    let slot = crate::settlements::allocator::tests::villager(&mut nether, [25.5, 65.0, 24.5]);
    let actor = nether.entities.body(slot).id;
    crate::settlements::bind(&mut nether, id, actor).unwrap();
    let worker = nether.entities.row_mut(slot).villager.as_mut().unwrap();
    worker.data.profession = Profession::Lumberjack;
    worker.activity = mc_villager::Activity::Work;
    worker.job_site = Some(crate::boundary::BlockPos {
        x: job[0],
        y: job[1],
        z: job[2],
    });
    worker.job_site_dimension = Dimension::Nether.name().into();
    worker.lumber_progress = crate::villager::lumber::Progress {
        building: camp.0,
        revision: 1,
        base,
        sapling,
        height: 4,
        layer: 4,
        has_target: true,
        ..Default::default()
    };
    (nether, id, actor, sapling)
}

#[test]
fn nether_stump_waits_when_overworld_site_work_spent_both_slices() {
    use Dimension::{Nether, Overworld};
    let registry = Arc::new(crate::registry::CoreRegistry::load(None).unwrap());
    let mut state = quota_world(Overworld, Arc::clone(&registry));
    let first = crowd_settlement(&mut state, 0, 64);
    request_build(&mut state, first, "house").unwrap();
    assert!(
        layout::Network::for_construction(&state, state.settlements.get(first).unwrap())
            .frontage()
            .len()
            > (SITE_SLICES * SITE_ATTEMPTS) as usize
    );
    let planted = |state: &TickState, id| {
        state
            .settlements
            .get(id)
            .unwrap()
            .planted_trees
            .contains(&QUOTA_STUMP)
    };
    let [x, y, z] = QUOTA_STUMP;
    let (mut solo, solo_id, _, sapling) =
        nether_stump(Arc::clone(&registry), state.settlement_sequence);
    crate::tick::run_tick(&mut solo, &[]);
    assert_eq!(solo.world.block_at(x, y, z), Some(sapling));
    assert!(
        planted(&solo, solo_id),
        "the same unopposed proof plants on its first tick"
    );

    let (nether, id, actor, _) = nether_stump(registry, state.settlement_sequence);
    state.settlement_sequence = nether.settlement_sequence;
    state.other_dimensions.insert(Nether, Box::new(nether));

    // At tick zero the planner and the order turn both search the queued town.
    crate::tick::run_tick(&mut state, &[]);
    let nether = &state.other_dimensions[&Nether];
    let worker = nether
        .entities
        .row(nether.entities.slot_of(actor).unwrap())
        .villager
        .as_ref()
        .unwrap();
    assert!(
        worker.lumber_progress.has_target && worker.harvest_at == 1,
        "the lumberjack must reach the proof and keep its stump when denied"
    );
    assert_eq!(
        nether.world.block_at(x, y, z),
        Some(nether.registry.states.air)
    );
    assert!(!planted(nether, id));

    for _ in 0..32 {
        crate::tick::run_tick(&mut state, &[]);
        if planted(&state.other_dimensions[&Nether], id) {
            break;
        }
    }
    let nether = &state.other_dimensions[&Nether];
    assert_eq!(nether.world.block_at(x, y, z), Some(sapling));
    assert!(planted(nether, id));
}

const SHARED_ROOT: [i32; 3] = [16, 201, 16];

/// Three distinct legal territories with streets fronting the same clearing.
/// The eastern town can reach its storage only via the threatened landing.
fn shared_stump(
    door: bool,
    east_first: bool,
) -> (TickState, [SettlementId; 3], mc_domain::EntityId) {
    let registry = Arc::new(crate::registry::CoreRegistry::load(None).unwrap());
    let mut state = quota_world(Dimension::Overworld, registry);
    open_plan(&mut state);
    let connection = mc_domain::ConnectionId(7);
    crate::tick::run_tick(
        &mut state,
        &[crate::boundary::PlayerInput::Join {
            connection,
            uuid: uuid::Uuid::nil(),
            name: "Mayor".into(),
            permission_level: 0,
        }],
    );
    let player = state.connections.entity_of(connection).unwrap();
    let slot = state.entities.slot_of(player).unwrap();
    state.entities.set_pos(slot, [8.5, 201.0, 8.5]);
    let mut anchors = [[8, 201, 8], [8, 201, 24], [18, 201, 8]];
    if east_first {
        anchors.swap(0, 2);
    }
    let ids = anchors.map(|anchor| {
        let id = state
            .settlements
            .create(
                &mut state.settlement_sequence,
                format!("town_{}_{}", anchor[0], anchor[2]),
                "owner".into(),
                anchor,
                24,
            )
            .unwrap();
        assert!(state.settlements.get(id).unwrap().contains(SHARED_ROOT));
        id
    });
    let path = relayout::dirt_path(&state).unwrap();
    for x in 8..=23 {
        state.world.set_block(x, 200, 14, path);
    }
    let job = [15, 201, 16];
    let log = block(&state, "minecraft:oak_log", &[]);
    let sapling = block(&state, "minecraft:oak_sapling", &[]);
    state
        .world
        .set_block(16, 200, 16, state.registry.states.dirt);
    for y in 201..=204 {
        state.world.set_block(16, y, 16, log);
    }
    let camp = buildings::certify_zone(
        &mut state,
        ids[0],
        BuildingKind::LumberCamp,
        ScriptWorldBounds::new(job, [16, 204, 16]).unwrap(),
        job,
    )
    .unwrap();
    // Start at the ordinary post-harvest boundary, as for QUOTA_STUMP.
    for y in 201..=204 {
        state.world.set_block(16, y, 16, state.registry.states.air);
    }
    if door {
        let bounds = east_door(&mut state);
        let town = if east_first { ids[0] } else { ids[2] };
        buildings::certify(&mut state, town, BuildingKind::Storage, bounds).unwrap();
        if east_first {
            state
                .world
                .set_block(20, 202, 16, state.registry.states.stone);
        }
    }
    state.world.fold_overlay();
    for record in state.settlements.records() {
        crate::settlements::registry::validate_record(record).unwrap();
    }
    let slot = crate::settlements::allocator::tests::villager(&mut state, [15.5, 201.0, 16.5]);
    let actor = state.entities.body(slot).id;
    crate::settlements::bind(&mut state, ids[0], actor).unwrap();
    let worker = state.entities.row_mut(slot).villager.as_mut().unwrap();
    worker.data.profession = Profession::Lumberjack;
    worker.activity = mc_villager::Activity::Work;
    worker.job_site = Some(crate::boundary::BlockPos {
        x: job[0],
        y: job[1],
        z: job[2],
    });
    worker.job_site_dimension = Dimension::Overworld.name().into();
    worker.lumber_progress = crate::villager::lumber::Progress {
        building: camp.0,
        revision: 1,
        base: SHARED_ROOT,
        sapling,
        height: 4,
        layer: 4,
        has_target: true,
        ..Default::default()
    };
    (state, ids, actor)
}

fn east_door(state: &mut TickState) -> ScriptWorldBounds {
    let chest = block(state, "minecraft:chest", &[]);
    state.world.set_block(23, 201, 16, chest);
    for (y, half) in [(201, "lower"), (202, "upper")] {
        let door = block(
            state,
            "minecraft:oak_door",
            &[("half", half), ("facing", "west")],
        );
        state.world.set_block(21, y, 16, door);
    }
    ScriptWorldBounds::new([21, 200, 15], [23, 203, 17]).unwrap()
}

fn shared_stump_proof(state: &TickState, id: SettlementId) -> Replant {
    let crown = ScriptWorldBounds::new([12, 201, 12], [20, 265, 20]).unwrap();
    layout::planting_verdict(
        state,
        state.settlements.get(id).unwrap(),
        crown,
        &mut site_turn::SiteBudget::default(),
    )
}

fn stump_worker(state: &TickState, actor: mc_domain::EntityId) -> (bool, u64) {
    let slot = state.entities.slot_of(actor).unwrap();
    let worker = state.entities.row(slot).villager.as_ref().unwrap();
    (worker.lumber_progress.has_target, worker.harvest_at)
}

fn stump_registered(state: &TickState, id: SettlementId) -> bool {
    state
        .settlements
        .get(id)
        .unwrap()
        .planted_trees
        .contains(&SHARED_ROOT)
}

fn shared_stump_outcome(door: bool) {
    let (mut state, ids, actor) = shared_stump(door, false);
    let expected = if door {
        Replant::Refused
    } else {
        Replant::Plant
    };
    for id in [ids[0], ids[1]] {
        lots_examined();
        assert_eq!(shared_stump_proof(&state, id), Replant::Plant);
        assert!(lots_examined() > 0, "the crown threatens lots in {id:?}");
    }
    assert_eq!(shared_stump_proof(&state, ids[2]), expected);
    lots_examined();

    let [x, y, z] = SHARED_ROOT;
    let tick = state.tick;
    crate::tick::run_tick(&mut state, &[]);
    assert!((1..=SITE_SLICES * SITE_ATTEMPTS).contains(&lots_examined()));
    assert_eq!(stump_worker(&state, actor), (true, tick + 1));
    assert_eq!(
        state.world.block_at(x, y, z),
        Some(state.registry.states.air)
    );
    assert!(!stump_registered(&state, ids[0]));

    crate::tick::run_tick(&mut state, &[]);
    assert!(lots_examined() <= SITE_SLICES * SITE_ATTEMPTS);
    assert!(!stump_worker(&state, actor).0, "the third town must decide");
    assert_eq!(stump_registered(&state, ids[0]), !door);
    let after = if door {
        state.registry.states.air
    } else {
        block(&state, "minecraft:oak_sapling", &[])
    };
    assert_eq!(state.world.block_at(x, y, z), Some(after));
}

#[test]
fn shared_stump_plants_after_all_three_towns_allow() {
    shared_stump_outcome(false);
}

#[test]
fn shared_stump_keeps_the_third_towns_door_open() {
    shared_stump_outcome(true);
}

#[test]
fn shared_stump_rechecks_a_reopened_door_before_planting() {
    let (mut state, [first, ..], actor) = shared_stump(true, true);
    assert_eq!(shared_stump_proof(&state, first), Replant::Plant);
    crate::tick::run_tick(&mut state, &[]);
    assert!(stump_worker(&state, actor).0);
    let air = state.registry.states.air;
    state.world.set_block(20, 202, 16, air);
    state.world.fold_overlay();
    assert_eq!(shared_stump_proof(&state, first), Replant::Refused);
    crate::tick::run_tick(&mut state, &[]);
    assert!(!stump_worker(&state, actor).0);
    assert_eq!(state.world.block_at(16, 201, 16), Some(air));
    assert!(!stump_registered(&state, first));
}

#[test]
fn shared_stump_rechecks_the_first_door_before_overlay_fold() {
    let (mut state, [first, ..], _) = shared_stump(true, true);
    let mut budget = site_turn::SiteBudget::default();
    assert_eq!(
        replant_check(&state, SHARED_ROOT, &mut budget),
        Replant::NotYet
    );
    budget.refill();
    let revision = state.world.chunk_revision(1, 1);
    state
        .world
        .set_block(20, 202, 16, state.registry.states.air);
    assert_eq!(state.world.chunk_revision(1, 1), revision);
    assert_eq!(shared_stump_proof(&state, first), Replant::Refused);
    assert_eq!(
        replant_check(&state, SHARED_ROOT, &mut budget),
        Replant::Refused
    );
}

#[test]
fn shared_stump_rechecks_a_new_certificate_without_a_terrain_edit() {
    let (mut state, [first, ..], _) = shared_stump(false, true);
    // Put the physical door in place before the town certifies its use.
    let bounds = east_door(&mut state);
    state.world.fold_overlay();
    assert_eq!(shared_stump_proof(&state, first), Replant::Plant);
    let mut budget = site_turn::SiteBudget::default();
    assert_eq!(
        replant_check(&state, SHARED_ROOT, &mut budget),
        Replant::NotYet
    );
    budget.refill();
    buildings::certify(&mut state, first, BuildingKind::Storage, bounds).unwrap();
    assert_eq!(shared_stump_proof(&state, first), Replant::Refused);
    assert_eq!(
        replant_check(&state, SHARED_ROOT, &mut budget),
        Replant::Refused
    );
}

#[test]
fn shared_stump_progress_survives_a_single_spare_slice_and_far_brain_gaps() {
    let (mut state, _, _) = shared_stump(false, false);
    for result in [Replant::NotYet, Replant::NotYet, Replant::Plant] {
        state.tick += 32;
        state.tick_budget.reset(state.tick);
        site_turn::tick(&mut state);
        site_turn::SiteBudget::with_state(&mut state, |_, budget| {
            assert_eq!(budget.take(), SITE_ATTEMPTS);
        });
        lots_examined();
        let verdict = replant_verdict(&mut state, SHARED_ROOT);
        let lots = lots_examined();
        assert_eq!(verdict, result);
        assert!((1..=SITE_ATTEMPTS).contains(&lots));
        if verdict == Replant::NotYet {
            assert_eq!(replant_verdict(&mut state, SHARED_ROOT), Replant::NotYet);
            assert_eq!(lots_examined(), 0);
        }
    }
}

#[test]
fn two_towns_do_not_delay_a_stump_that_fits_in_this_tick() {
    let (mut state, ids, actor) = shared_stump(false, false);
    state.settlements.remove(ids[2]);
    crate::tick::run_tick(&mut state, &[]);
    assert!(!stump_worker(&state, actor).0);
    assert!(stump_registered(&state, ids[0]));
}

/// Owner D42, upgrades too: a funded upgrade's command checks and queues it
/// and admits nothing, so no project exists before its order turn; the turn,
/// with a slice of the shared budget, starts it without any debit.
#[test]
fn a_funded_upgrade_is_queued_and_starts_on_its_order_turn() {
    let (mut state, id, slot) = super::tests::fixture();
    super::tests::start(&mut state, id, "house", 1, None);
    fund(&mut state, "house", 1);
    super::tests::complete(&mut state, id, slot);
    let building = *state
        .settlements
        .get(id)
        .unwrap()
        .buildings
        .keys()
        .next()
        .unwrap();
    state.tickets.insert(
        "upgrade".into(),
        (crate::boundary::ChunkPos { x: 0, z: 0 }, 0),
    );
    state.refresh_active_chunks(0);
    fund(&mut state, "house", 2);
    let stock = state.block_entities[&(1, 201, 1)].slots.clone();
    assert_eq!(
        request_upgrade(&mut state, id, building).unwrap(),
        OrderOutcome::Queued {
            reason: READY.into()
        }
    );
    let record = state.settlements.get(id).unwrap();
    assert!(record.projects.is_empty(), "the command admits nothing");
    assert_eq!(
        access::orders(record)
            .map(|order| (order.level, order.building))
            .collect::<Vec<_>>(),
        [(2, Some(building))]
    );
    assert_eq!(state.block_entities[&(1, 201, 1)].slots, stock);
    // Only the order turn runs this tick, not the four-tick planner pass.
    state.tick = state.tick / 4 * 4 + 1;
    state.tick_budget.reset(state.tick);
    crate::settlements::construction::tick(&mut state);
    let record = state.settlements.get(id).unwrap();
    assert_eq!(
        access::projects(record)
            .map(|project| (project.level, project.building, project.ordered))
            .collect::<Vec<_>>(),
        [(2, Some(building), true)]
    );
    assert_eq!(access::orders(record).count(), 0);
    assert_eq!(state.block_entities[&(1, 201, 1)].slots, stock);
}

/// A crown deep inside the lot block north-east of the fixture's bell: on
/// the fixture's loaded ground it takes no lot, road, verge or access.
const BLOCK_ROOT: [i32; 3] = [24, 201, 24];

/// The fixture town in its open plan with more street frontages than one
/// tick's site budget.
fn town_with_long_walk() -> (TickState, SettlementId) {
    let (mut state, id, _slot) = fixture();
    open_plan(&mut state);
    let frontages = layout::Network::for_construction(&state, state.settlements.get(id).unwrap())
        .frontage()
        .len();
    assert!(
        frontages > (SITE_SLICES * SITE_ATTEMPTS) as usize,
        "{frontages} frontages"
    );
    (state, id)
}

/// Whether house blueprint `blueprint` has a free lot anywhere on the
/// settlement's walk: one whole scan.
fn free_lot_anywhere(
    state: &TickState,
    id: SettlementId,
    blueprint: &blueprints::Blueprint,
) -> bool {
    let mut network = layout::Network::for_construction(state, state.settlements.get(id).unwrap());
    let fronts = network.frontage();
    matches!(
        crowned_house_lot(
            state,
            &mut network,
            &fronts,
            blueprint,
            &mut CrownScan::default(),
            &mut LotChecks::new(u32::MAX)
        ),
        Some(HouseLot::Free(_))
    )
}

fn houses(state: &TickState) -> impl Iterator<Item = &'static blueprints::Blueprint> {
    blueprints::all(&state.registry)
        .iter()
        .filter(|blueprint| blueprint.kind == BuildingKind::House)
}

/// A crown over the south lot row of that block, clear of its door row: it
/// takes the row's lots but no road, verge or building access.
const EDGE_ROOT: [i32; 3] = [24, 201, 16];

/// Owner D42: a replanting proof is site search under the tick's shared
/// budget. In the open plan every lot is free: the first proof takes a slice,
/// finds that its crown takes a free lot and scans its crowned walk to
/// another, which becomes the village's hint; the next proof re-checks only
/// the hint (house blueprints of one footprint share the check); a tick's
/// third proof finds no slice left and waits ("not yet").
#[test]
fn replanting_proofs_with_a_free_lot_plant_within_the_tick_budget() {
    let (mut state, _) = town_with_long_walk();
    super::tests::fresh_site_budget(&mut state);
    lots_examined();
    assert_eq!(
        replant_verdict(&mut state, EDGE_ROOT),
        Replant::Plant,
        "a free house lot remains, so the crown is planted"
    );
    let first = lots_examined();
    assert!((1..=SITE_ATTEMPTS).contains(&first), "{first} lots");
    assert_eq!(replant_verdict(&mut state, EDGE_ROOT), Replant::Plant);
    let second = lots_examined();
    assert!(
        (1..=2).contains(&second),
        "one crowned check of the hint lot per house blueprint: {second}"
    );
    assert_eq!(
        replant_verdict(&mut state, EDGE_ROOT),
        Replant::NotYet,
        "the tick's two slices are spent"
    );
    assert_eq!(lots_examined(), 0);
    super::tests::fresh_site_budget(&mut state);
    assert_eq!(
        replant_verdict(&mut state, EDGE_ROOT),
        Replant::Plant,
        "the next tick plants"
    );
}

/// Owner D42: with no free house lot anywhere (every lot block holds a
/// building) nothing can be lost. A proof checks only the lots its crown
/// takes, all in this proof and within one slice, and plants; it never scans
/// the walk. A crown that takes no lot needs no check at all.
#[test]
fn replanting_without_a_free_lot_checks_only_the_lots_its_crown_takes() {
    let (mut state, id) = town_with_long_walk();
    build_over_lot_blocks(&mut state, id, None);
    for blueprint in houses(&state) {
        assert!(
            !free_lot_anywhere(&state, id, blueprint),
            "{}",
            blueprint.id
        );
    }
    super::tests::fresh_site_budget(&mut state);
    lots_examined();
    assert_eq!(replant_verdict(&mut state, EDGE_ROOT), Replant::Plant);
    let lots = lots_examined();
    assert!((1..=SITE_ATTEMPTS).contains(&lots), "{lots} lots");
    assert_eq!(replant_verdict(&mut state, BLOCK_ROOT), Replant::Plant);
    assert_eq!(lots_examined(), 0, "the deeper crown takes no lot");
}

/// Every lot row deeper than the door row of the fixture's 4 x 4 lot blocks
/// (but `spare`) is built over, so every lot of every house blueprint there
/// meets a building; roads, verges and door rows stay free and the walk keeps
/// every frontage.
fn build_over_lot_blocks(state: &mut TickState, id: SettlementId, spare: Option<[i32; 2]>) {
    let record = state.settlements.get_mut(id).unwrap();
    let anchor = record.anchor;
    for (index, [i, j]) in (-2..2)
        .flat_map(|i| (-2..2).map(move |j| [i, j]))
        .enumerate()
        .filter(|(_, block)| Some(*block) != spare)
    {
        let min = [
            anchor[0] + i * layout::PERIOD + 5,
            anchor[2] + j * layout::PERIOD + 5,
        ];
        let max = [min[0] + layout::PERIOD - 10, min[1] + layout::PERIOD - 10];
        let building = BuildingId((id.0 << 32) | (index as u64 + 1));
        record.buildings.insert(
            building,
            buildings::Building {
                id: building,
                settlement: id,
                kind: BuildingKind::House,
                level: 1,
                bounds: ScriptWorldBounds::new([min[0], 200, min[1]], [max[0], 204, max[1]])
                    .unwrap(),
                work_points: Vec::new(),
                revision: 1,
                natural_zone: false,
            },
        );
    }
}

/// One proof of `crown` for settlement `id` with the tick's shared budget.
fn crown_proof(state: &mut TickState, id: SettlementId, crown: ScriptWorldBounds) -> Replant {
    site_turn::SiteBudget::with_state(state, |state, budget| {
        layout::planting_verdict(state, state.settlements.get(id).unwrap(), crown, budget)
    })
}

/// Owner D42 and the stale-proof review: a proof never plants on an earlier
/// answer. With every lot built over a proof plants (nothing to lose); then
/// the north-east block is cleared down to its south row, and a crown over
/// that row would take the village's only free lots. Its lumberjack, far
/// from every player, asks once per brain run (32 ticks apart, with the
/// server's site work between): the first proof finds the taken free lots,
/// the crowned walk's scan for another needs more than that proof's lots and
/// continues over the next runs, each proof within its slice; no proof
/// plants, and the walk scanned whole refuses. Negative controls: a stale
/// "no free lot" plants at once; a scan that restarts every proof, or is
/// pruned between brain runs, never refuses.
#[test]
fn a_crown_over_the_last_free_lots_is_refused_within_the_tick_budget() {
    let (mut state, id) = town_with_long_walk();
    build_over_lot_blocks(&mut state, id, None);
    super::tests::fresh_site_budget(&mut state);
    assert_eq!(
        replant_verdict(&mut state, BLOCK_ROOT),
        Replant::Plant,
        "no free lot, nothing to lose"
    );
    let anchor = state.settlements.get(id).unwrap().anchor;
    // The block's first lot column, and the last column a lot of its south
    // row reaches (a lot is at most `LOT_DEPTH` deep): the block's building
    // now starts beyond that and the one-block building buffer.
    let first = [anchor[0] + 3, anchor[2] + 3];
    let row = {
        let record = state.settlements.get_mut(id).unwrap();
        let building = record
            .buildings
            .values_mut()
            .find(|building| {
                let bounds = building.bounds;
                [0, 2]
                    .into_iter()
                    .all(|axis| (bounds.min[axis]..=bounds.max[axis]).contains(&BLOCK_ROOT[axis]))
            })
            .unwrap();
        let [x, y, z] = building.bounds.min;
        let deeper = first[1] + layout::LOT_DEPTH + 1;
        assert!(deeper > z && deeper <= building.bounds.max[2]);
        building.bounds = ScriptWorldBounds::new([x, y, deeper], building.bounds.max).unwrap();
        deeper - 2
    };
    assert!(
        houses(&state).any(|blueprint| free_lot_anywhere(&state, id, blueprint)),
        "the south row is free again"
    );
    let crown = ScriptWorldBounds::new(
        [first[0], 201, first[1]],
        [anchor[0] + layout::PERIOD - 3, 265, row],
    )
    .unwrap();
    state.tick = 1;
    let mut verdicts = Vec::new();
    for run in 0..64 {
        // Never a planner tick: the proof has the tick's whole budget.
        state.tick += 32;
        state.tick_budget.reset(state.tick);
        crate::settlements::construction::tick(&mut state);
        lots_examined();
        let verdict = crown_proof(&mut state, id, crown);
        let lots = lots_examined();
        assert!(
            lots <= SITE_ATTEMPTS,
            "run {run}: the proof examined {lots} lots"
        );
        assert_ne!(verdict, Replant::Plant, "run {run}");
        verdicts.push(verdict);
        if verdict == Replant::Refused {
            break;
        }
    }
    assert_eq!(
        verdicts.first(),
        Some(&Replant::NotYet),
        "the crowned walk takes more than one proof"
    );
    assert_eq!(
        verdicts.last(),
        Some(&Replant::Refused),
        "the crowned walk was scanned whole: {verdicts:?}"
    );
}

/// The sweep is runtime scratch: a restart mid-sweep keeps only the saved
/// order, whose next planning pass re-derives the sweep from its first slice
/// and still starts it.
#[test]
fn a_restart_mid_sweep_rederives_the_search_and_starts_the_order() {
    let (mut state, id, frontages) = owner_in_open_plan();
    assert_eq!(
        request_build(&mut state, id, "house").unwrap(),
        OrderOutcome::Queued {
            reason: site_refusals::WAITING_FOR_SITE.into()
        }
    );
    assert_eq!(examined(&state, id), None, "the command examines no lot");
    plan(&mut state, id);
    plan(&mut state, id);
    assert_eq!(examined(&state, id), Some(2 * SITE_ATTEMPTS));
    let restored: crate::settlements::SettlementRecord =
        serde_json::from_slice(&serde_json::to_vec(state.settlements.get(id).unwrap()).unwrap())
            .unwrap();
    crate::settlements::validate_record(&restored).unwrap();
    state.settlements.site_sweep.clear();
    state.settlements.site_watch.clear();
    state.settlements.order_refusal.clear();
    state.settlements.site_orders.clear();
    state
        .settlements
        .apply_image(crate::settlements::RecordImage {
            id,
            value: Some(restored),
        });
    plan(&mut state, id);
    assert_eq!(examined(&state, id), Some(SITE_ATTEMPTS));
    for _ in 0..frontages {
        if !state.settlements.get(id).unwrap().projects.is_empty() {
            break;
        }
        plan(&mut state, id);
    }
    let record = state.settlements.get(id).unwrap();
    assert_eq!(record.projects[0].blueprint, "house");
    assert_eq!(access::orders(record).count(), 0);
}

/// The house lots the order's first sweep slice examines, in sweep order.
fn first_slice_lots(state: &TickState, id: SettlementId) -> Vec<layout::Lot> {
    let blueprint = blueprints::get(&state.registry, "house").unwrap();
    let mut network = layout::Network::for_construction(state, state.settlements.get(id).unwrap());
    network
        .frontage()
        .into_iter()
        .take(SITE_ATTEMPTS as usize)
        .filter_map(|(front, normal)| network.lot(blueprint, front, normal))
        .collect()
}

/// Pin 38c3f1cdf: a lot that covers a village path proves the walk around it,
/// and every such candidate rescanned the whole territory's walk from the
/// world (70% of the probe's 0.93 s order tick). The walk does not depend on
/// the lot, so one site pass scans it once however many of its lots cut a
/// path; a lone check of each lot still scans it for that lot.
#[test]
fn a_site_pass_scans_the_village_walk_once() {
    let (mut state, id, _) = owner_in_open_plan();
    let path = relayout::dirt_path(&state).expect("dirt path state");
    for lot in first_slice_lots(&state, id) {
        state
            .world
            .set_block(lot.origin[0] + 1, lot.origin[1], lot.origin[2] + 1, path);
    }
    state.world.fold_overlay();
    assert_eq!(
        request_build(&mut state, id, "house").unwrap(),
        OrderOutcome::Queued {
            reason: site_refusals::WAITING_FOR_SITE.into()
        }
    );
    relayout::WALKS.with(|walks| walks.set(0));
    plan(&mut state, id);
    assert_eq!(examined(&state, id), Some(SITE_ATTEMPTS));
    assert_eq!(
        relayout::WALKS.with(std::cell::Cell::get),
        1,
        "the order's site pass scans the village walk once"
    );
    relayout::WALKS.with(|walks| walks.set(0));
    let blueprint = blueprints::get(&state.registry, "house").unwrap();
    let record = state.settlements.get(id).unwrap();
    for lot in first_slice_lots(&state, id) {
        let _ = site_refusals::check(
            &state,
            record,
            lot.origin,
            blueprint.footprint(Rotation::from_quarter_turns(lot.rotation)),
            record.founding.as_ref(),
            &mut Default::default(),
            Some(&site_refusals::floor_columns(blueprint, lot.rotation)),
        );
    }
    let alone = relayout::WALKS.with(std::cell::Cell::get);
    assert!(
        alone > 1,
        "the slice holds several path-cutting lots, each proved alone: {alone}"
    );
}
