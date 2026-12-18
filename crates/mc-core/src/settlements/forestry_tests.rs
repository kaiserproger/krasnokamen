use super::*;
use crate::settlements::allocator::tests::block;
use crate::settlements::construction::tests::{attempt, complete, fixture, fund, open_plan};
use crate::settlements::{SettlementId, blueprints, construction, layout};
use std::sync::Arc;

fn clearable_on_lot(
    state: &TickState,
    at: [i32; 3],
    lot: Option<mc_script::ScriptWorldBounds>,
) -> bool {
    Clearance::default().clearable(state, at, lot)
}

/// Off-lot permission outside every village territory: all protections apply.
fn clearable(state: &TickState, at: [i32; 3]) -> bool {
    super::clearable(state, at, false)
}

fn drops(
    state: &TickState,
    at: [i32; 3],
    block: u32,
    lot: Option<mc_script::ScriptWorldBounds>,
) -> Result<Vec<mc_data::ItemStack>, mc_script::ScriptOperationFailure> {
    super::drops(state, at, block, lot, &mut Clearance::default())
}

struct ForestGenerator {
    air: u32,
    stone: u32,
    chest: u32,
    log: u32,
    leaves: u32,
    roots: Vec<[i32; 3]>,
}

impl mc_world::ChunkGenerator for ForestGenerator {
    fn generate(&self, pos: ChunkPos) -> Chunk {
        let mut chunk = Chunk::empty_with_geometry(
            pos,
            BlockStateId(self.air),
            mc_data::Identifier::parse("minecraft:plains").unwrap(),
            mc_world::OVERWORLD_GEOMETRY,
        );
        for x in 0..16 {
            for z in 0..16 {
                chunk.set_block(x, 200, z, BlockStateId(self.stone));
            }
        }
        let mut set = |at: [i32; 3], block| {
            if at[0].div_euclid(16) == pos.x && at[2].div_euclid(16) == pos.z {
                chunk.set_block(
                    at[0].rem_euclid(16) as u8,
                    at[1],
                    at[2].rem_euclid(16) as u8,
                    BlockStateId(block),
                );
            }
        };
        set([1, 201, 1], self.chest);
        for &[x, y, z] in &self.roots {
            for above in y..y + 4 {
                set([x, above, z], self.log);
            }
            for dx in -1..=1 {
                for dz in -1..=1 {
                    set([x + dx, y + 4, z + dz], self.leaves);
                }
            }
        }
        chunk
    }
}

pub(crate) fn forest() -> (
    TickState,
    SettlementId,
    crate::entities::EntitySlot,
    construction::Project,
    [i32; 3],
    [i32; 3],
) {
    let (mut state, id, builder) = fixture();
    open_plan(&mut state);
    let mut network = layout::Network::walk(&state, state.settlements.get(id).unwrap());
    let (project, _, _) = first_lot(&state, id, &mut network, "storage");
    let root = [project.origin[0] + 2, 201, project.origin[2] + 2];
    let corridor = network.construction_access(&project).unwrap();
    let size = blueprints::get(&state.registry, "storage")
        .unwrap()
        .footprint(blueprints::Rotation::from_quarter_turns(project.rotation));
    let access = corridor
        .into_iter()
        .rev()
        .find(|at| {
            (!(project.origin[0]..project.origin[0] + i32::from(size[0])).contains(&at[0])
                || !(project.origin[2]..project.origin[2] + i32::from(size[2])).contains(&at[2]))
                && (at[0], at[2]) != (1, 1)
        })
        .map(|[x, y, z]| [x, y + 1, z])
        .unwrap();
    grown_world(&mut state, vec![root, access], "birch");
    (state, id, builder, project, root, access)
}

fn first_lot(
    state: &TickState,
    id: SettlementId,
    network: &mut layout::Network<'_>,
    kind: &str,
) -> (construction::Project, [i32; 3], [i32; 3]) {
    let blueprint = blueprints::get(&state.registry, kind).unwrap();
    let (lot, [x, y, z], [dx, dz]) = network
        .frontage()
        .into_iter()
        .find_map(|(at, normal)| {
            let lot = network.lot(blueprint, at, normal)?;
            let size = blueprint.footprint(blueprints::Rotation::from_quarter_turns(lot.rotation));
            construction::site_free(state, network.record(), lot.origin, size)
                .then_some((lot, at, normal))
        })
        .unwrap();
    let project = construction::Project {
        settlement: id,
        blueprint: kind.into(),
        level: 1,
        origin: lot.origin,
        rotation: lot.rotation,
        building: None,
        structure: String::new(),
        ordered: true,
        builder: None,
        order_seq: None,
    };
    (project, [x, y + 1, z], [x + dx, y + 1, z + dz])
}

/// A grown-tree image whose own deterministic generator agrees with it, so
/// the planted-root veto (not a generator mismatch) must provide protection.
pub(crate) fn grown_world(state: &mut TickState, roots: Vec<[i32; 3]>, stem: &str) {
    // The lightweight registry intentionally contains client tags only. These
    // tests exercise the real server log/soil tags used by whole-tree proof.
    static SERVER: std::sync::LazyLock<crate::registry::CoreRegistry> =
        std::sync::LazyLock::new(|| {
            crate::registry::CoreRegistry::load(Some(
                &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/vanilla"),
            ))
            .expect("vanilla server registry")
        });
    let registry = Arc::make_mut(&mut state.registry);
    registry.tags = Arc::clone(&SERVER.tags);
    registry.tree_logs = Arc::clone(&SERVER.tree_logs);
    registry.tree_soil = Arc::clone(&SERVER.tree_soil);
    let generator = Arc::new(ForestGenerator {
        air: state.registry.states.air,
        stone: state.registry.states.stone,
        chest: block(state, "minecraft:chest", &[]),
        log: block(state, &format!("minecraft:{stem}_log"), &[]),
        leaves: block(state, &format!("minecraft:{stem}_leaves"), &[]),
        roots,
    });
    state.world = crate::world::ChunkWorld::new(
        42,
        generator,
        &state.registry,
        BlockStateId(state.registry.states.air),
        [8, 201, 8],
        mc_world::OVERWORLD_GEOMETRY,
    );
    state
        .world
        .ensure_blocking(&rustc_hash::FxHashMap::from_iter(
            (-1..=1).flat_map(|x| (-1..=1).map(move |z| (ChunkPos { x, z }, 0))),
        ));
    state.settlements.forest = Default::default();
    for x in -1..=1 {
        for z in -1..=1 {
            warm(state, [x * 16, 201, z * 16]);
        }
    }
}

// Wait on the actual regeneration result, never wall-clock sleeps or polling.
pub(crate) fn warm(state: &TickState, at: [i32; 3]) {
    let mut cache = state.settlements.forest.lock().unwrap();
    let started = std::time::Instant::now();
    while cache.block(state, at).is_none() {
        let (pos, chunk, micros) = cache.worker.as_ref().unwrap().1.recv().unwrap();
        cache.pending.remove(&pos);
        let evidence = chunk.expect("trusted forest fixture");
        cache.bytes += evidence.bytes();
        cache.ready.insert(pos, evidence);
        cache.order.push_back(pos);
        eprintln!("forest evidence chunk ({}, {}): {micros} us", pos.x, pos.z);
    }
    eprintln!(
        "forest lot evidence wait: {} us",
        started.elapsed().as_micros()
    );
}

fn count(state: &TickState, name: &str) -> i32 {
    let item = state
        .registry
        .items
        .id_of(&mc_data::Identifier::parse(name).unwrap())
        .unwrap();
    state.block_entities[&(1, 201, 1)]
        .slots
        .iter()
        .filter(|stack| stack.item_id == item)
        .map(|stack| stack.count)
        .sum()
}

#[test]
fn a_funded_house_clears_its_forest_lot_and_walk_and_becomes_habitable() {
    house_in_forest(false);
}

#[test]
fn a_tree_on_the_verge_of_an_inset_house_is_felled_into_storage() {
    house_in_forest(true);
}

fn house_in_forest(on_verge: bool) {
    let (mut state, id, builder) = fixture();
    open_plan(&mut state);
    let mut network = layout::Network::walk(&state, state.settlements.get(id).unwrap());
    let (expected, road, verge) = first_lot(&state, id, &mut network, "house");
    let access = if on_verge { verge } else { road };
    let root = [expected.origin[0] + 2, 201, expected.origin[2] + 2];
    grown_world(&mut state, vec![root, access], "birch");
    let log = block(&state, "minecraft:birch_log", &[]);
    for [x, y, z] in [root, access] {
        assert_eq!(state.world.block_at(x, y, z), Some(log));
    }
    fund(&mut state, "house", 1);
    let before = count(&state, "minecraft:birch_log");
    construction::tests::request_started(&mut state, id, "house");
    let project = &state.settlements.get(id).unwrap().projects[0];
    assert_eq!(
        project.origin, expected.origin,
        "the planner skipped the forest lot"
    );
    complete(&mut state, id, builder);
    assert_eq!(
        count(&state, "minecraft:birch_log") - before,
        8,
        "both trunks, including {access:?}, must reach storage"
    );
    let town = state.settlements.get(id).unwrap();
    let house = town
        .buildings
        .values()
        .find(|b| b.kind == crate::settlements::buildings::BuildingKind::House)
        .unwrap();
    let (blueprint, origin, rotation) = construction::placement(&state, id, house).unwrap();
    assert_eq!((origin, rotation), (expected.origin, expected.rotation));
    let level = blueprint
        .level(1)
        .unwrap()
        .rotated(blueprints::Rotation::from_quarter_turns(rotation));
    assert!(
        level.blocks.iter().any(|(offset, _)| {
            let [x, y, z] = level.world(expected.origin, *offset);
            let pos = crate::boundary::BlockPos { x, y, z };
            crate::settlements::allocator::bed_pair(&state.world, &state.registry, pos).is_some()
                && crate::settlements::allocator::roofed(&state.world, &state.registry, pos)
        }),
        "no intact roofed bed in the completed house"
    );
    assert!(
        layout::Network::walk(&state, town)
            .access_column(house)
            .is_some()
    );
}

#[test]
fn natural_forest_lot_and_access_are_felled_into_storage_before_construction() {
    let (mut state, id, builder, expected, root, access) = forest();
    assert!(clearable(&state, root));
    fund(&mut state, "storage", 1);
    let before = state.block_entities[&(1, 201, 1)].slots.clone();
    let log = state.world.block_at(root[0], root[1], root[2]).unwrap();
    construction::tests::request_started(&mut state, id, "storage");
    let project = &state.settlements.get(id).unwrap().projects[0];
    assert_eq!(project.origin, expected.origin);
    assert_eq!(
        state.block_entities[&(1, 201, 1)].slots,
        before,
        "admission does not debit"
    );
    assert_eq!(
        state.world.block_at(root[0], root[1], root[2]),
        Some(log),
        "admission never clears"
    );
    let old = count(&state, "minecraft:birch_log");
    for _ in 0..4096 {
        let project = &state.settlements.get(id).unwrap().projects[0];
        if crate::plugin_structures::settlement_builds::next_material(
            &state,
            id,
            &project.structure,
        )
        .unwrap()
        .is_some()
        {
            break;
        }
        let next =
            crate::plugin_structures::settlement_builds::next_cell(&state, id, &project.structure)
                .unwrap()
                .unwrap();
        let previous = state.world.block_at(next[0], next[1], next[2]).unwrap();
        let mut expected_stock: std::collections::BTreeMap<u32, i32> =
            std::collections::BTreeMap::new();
        for stack in state.block_entities[&(1, 201, 1)]
            .slots
            .iter()
            .filter(|stack| !stack.is_empty())
        {
            *expected_stock.entry(stack.item_id).or_default() += stack.count;
        }
        if tree(&state, previous) {
            state.tick += 20;
            for stack in drops(&state, next, previous, None).unwrap() {
                *expected_stock.entry(stack.item_id).or_default() += stack.count;
            }
            state.tick -= 20;
        }
        attempt(&mut state, id, builder);
        let mut actual_stock: std::collections::BTreeMap<u32, i32> =
            std::collections::BTreeMap::new();
        for stack in state.block_entities[&(1, 201, 1)]
            .slots
            .iter()
            .filter(|stack| !stack.is_empty())
        {
            *actual_stock.entry(stack.item_id).or_default() += stack.count;
        }
        assert_eq!(
            actual_stock, expected_stock,
            "every vanilla drop conserved at {next:?}"
        );
    }
    assert_eq!(
        count(&state, "minecraft:birch_log") - old,
        8,
        "both four-log trunks enter real storage"
    );
    for [x, y, z] in [root, access] {
        for above in y..y + 4 {
            assert_eq!(
                state.world.block_at(x, above, z),
                Some(state.registry.states.air)
            );
        }
    }
    complete(&mut state, id, builder);
    assert!(state.settlements.get(id).unwrap().projects.is_empty());
    let building = state
        .settlements
        .get(id)
        .unwrap()
        .buildings
        .values()
        .find(|building| building.kind == crate::settlements::buildings::BuildingKind::Storage)
        .unwrap();
    assert!(
        construction::upgrade_available(&state, id, building.id),
        "the authored lot survives a larger preparation fence"
    );
    assert!(
        !crate::plugin_structures::settlement_builds::area_reserved(
            &state,
            mc_script::ScriptWorldBounds::new(access, access).unwrap()
        ),
        "finished clearing does not permanently reserve the corridor"
    );
}

/// Owner D7 (2026-11-17): a lumberjack's planted tree on the walking corridor
/// of a needed lot is felled whole like a tree on the lot, its logs entering
/// real storage, instead of cutting the street (seed 100: two planted roots on
/// the avenue left the Spanish church no site).
#[test]
fn planted_tree_on_the_access_corridor_is_felled_whole_into_storage() {
    let (mut state, id, builder, expected, root, access) = forest();
    state
        .settlements
        .get_mut(id)
        .unwrap()
        .planted_trees
        .insert(access);
    fund(&mut state, "storage", 1);
    construction::tests::request_started(&mut state, id, "storage");
    let project = &state.settlements.get(id).unwrap().projects[0];
    assert_eq!(
        project.origin, expected.origin,
        "the street through the planted tree still reaches the lot"
    );
    let old = count(&state, "minecraft:birch_log");
    let structure = project.structure.clone();
    for _ in 0..4096 {
        if crate::plugin_structures::settlement_builds::next_material(&state, id, &structure)
            .unwrap()
            .is_some()
        {
            break;
        }
        attempt(&mut state, id, builder);
    }
    assert_eq!(
        count(&state, "minecraft:birch_log") - old,
        8,
        "both four-log trunks, the planted one included, enter real storage"
    );
    for [x, y, z] in [root, access] {
        for above in y..y + 4 {
            assert_eq!(
                state.world.block_at(x, above, z),
                Some(state.registry.states.air)
            );
        }
    }
    complete(&mut state, id, builder);
    assert!(state.settlements.get(id).unwrap().projects.is_empty());
}

/// Review of a77b63253: a planted corridor tree whose whole component cannot
/// be proven (a log's neighbour chunk is unloaded) is never certified for
/// felling in part. `cells()` refuses the plan on a refused certificate, so the
/// lot waits; once the chunk is back the whole tree is planned.
#[test]
fn a_planted_corridor_tree_is_certified_only_with_its_whole_component_proven() {
    let (mut state, id, _) = fixture();
    // A trunk on the chunk's east edge: its logs' neighbours lie in chunk (1, 0).
    let root = [15, 201, 5];
    grown_world(&mut state, vec![root], "birch");
    state
        .settlements
        .get_mut(id)
        .unwrap()
        .planted_trees
        .insert(root);
    let cell = |at: [i32; 3]| mc_script::ScriptWorldBounds::new(at, at).unwrap();
    let certify = |state: &TickState, at: [i32; 3]| {
        let record = state.settlements.get(id).unwrap();
        let mut clearance = Clearance::default();
        clearance.within(record);
        assert!(clearance.clearable(state, at, Some(cell(at))), "{at:?}");
        clearance.mark_owner(state, at)
    };
    for y in 201..205 {
        assert!(certify(&state, [15, y, 5]), "proven trunk cell y={y}");
    }
    let east = ChunkPos { x: 1, z: 0 };
    let revision = state.world.chunk_revision(east.x, east.z);
    state.world.mark_flushed(&[(east, revision)]);
    let wanted = rustc_hash::FxHashMap::from_iter(
        (-1..=1)
            .flat_map(|x| (-1..=1).map(move |z| ChunkPos { x, z }))
            .filter(|pos| *pos != east)
            .map(|pos| (pos, 0)),
    );
    assert!(state.world.evict_outside(&wanted).contains(&east));
    for y in 201..205 {
        assert!(
            !certify(&state, [15, y, 5]),
            "an unproven component certifies no cell, y={y}"
        );
    }
    state
        .world
        .ensure_blocking(&rustc_hash::FxHashMap::from_iter(
            (-1..=1).flat_map(|x| (-1..=1).map(move |z| (ChunkPos { x, z }, 0))),
        ));
    warm(&state, [16, 201, 5]);
    assert!(certify(&state, [15, 202, 5]), "loaded again, proven again");
}

#[test]
fn updated_leaf_distance_remains_clearable_without_ignoring_other_properties() {
    let (mut state, id, builder, _, root, _) = forest();
    let at = [root[0], root[1] + 4, root[2]];
    let original = state.world.block_at(at[0], at[1], at[2]).unwrap();
    let pos = crate::boundary::BlockPos {
        x: at[0],
        y: at[1],
        z: at[2],
    };
    crate::leaves::schedule(&mut state, pos, original);
    let active = state.world.chunks().map(|chunk| chunk.pos).collect();
    state.world.set_active_chunks(active, state.tick);
    for _ in 0..4 {
        crate::tick::run_tick(&mut state, &[]);
    }
    let updated = state.world.block_at(at[0], at[1], at[2]).unwrap();
    assert_ne!(
        original, updated,
        "the real scheduled leaf tick changed distance"
    );
    assert!(clearable(&state, at));
    let persistent =
        mc_plants::properties::with_prop(&state.registry.blocks, updated, "persistent", "true")
            .unwrap();
    state.world.set_block(at[0], at[1], at[2], persistent);
    assert!(
        !clearable(&state, at),
        "persistent player leaves are not natural"
    );
    state.world.set_block(at[0], at[1], at[2], updated);
    fund(&mut state, "storage", 1);
    construction::request_build(&mut state, id, "storage").unwrap();
    complete(&mut state, id, builder);
    assert!(state.settlements.get(id).unwrap().projects.is_empty());
}

#[test]
fn planted_halo_covers_both_x_edges_and_checks_z_height_and_other_towns() {
    let (mut state, _, _) = fixture();
    open_plan(&mut state);
    let root = [-8, 201, 0];
    let other = state
        .settlements
        .create(
            &mut state.settlement_sequence,
            "neighbor".into(),
            "owner".into(),
            root,
            48,
        )
        .unwrap();
    state
        .settlements
        .get_mut(other)
        .unwrap()
        .planted_trees
        .insert(root);
    let log = block(&state, "minecraft:oak_log", &[]);
    state.world.set_block(-8, 201, 0, log);
    for x in [-12, -4] {
        assert!(planted(&state, [x, 201, 4]));
        assert!(!planted(&state, [x, 201, 5]));
        assert!(!planted(&state, [x, 200, 0]));
    }
    assert!(!planted(&state, [-13, 201, 0]));
    assert!(!planted(&state, [-3, 201, 0]));
    state.world.set_block(-8, 265, 0, log);
    assert!(planted(&state, [-4, 265, -4]));
    assert!(!planted(&state, [-4, 266, -4]));
}

#[test]
fn street_forecast_clears_a_registered_sapling_but_not_stripped_timber() {
    let (mut state, id, _) = fixture();
    let root = [8, 201, 8];
    let town = state.settlements.get_mut(id).unwrap();
    town.planted_trees.insert(root);
    let mut street = Clearance::street(town, true);
    for (name, expected) in [
        ("minecraft:oak_sapling", true),
        ("minecraft:oak_log", true),
        ("minecraft:stripped_oak_log", false),
        ("minecraft:stone", false),
    ] {
        let id = block(&state, name, &[]);
        state.world.set_block(8, 201, 8, id);
        assert_eq!(street.clearable(&state, root, None), expected, "{name}");
    }
}

#[test]
fn vanished_planted_tree_releases_old_crown_after_replant_elsewhere() {
    let (mut state, id, _, _, root, _) = forest();
    let log = state.world.block_at(root[0], root[1], root[2]).unwrap();
    for y in root[1]..root[1] + 4 {
        state
            .world
            .set_block(root[0], y, root[2], state.registry.states.air);
    }
    let sapling = block(&state, "minecraft:birch_sapling", &[]);
    state.world.set_block(root[0], root[1], root[2], sapling);
    state
        .settlements
        .get_mut(id)
        .unwrap()
        .planted_trees
        .insert(root);
    assert!(planted(&state, root), "the recorded sapling is protected");
    for y in root[1]..root[1] + 4 {
        state.world.set_block(root[0], y, root[2], log);
    }
    let crown = [root[0] + 1, root[1] + 4, root[2]];
    assert!(!clearable(&state, crown));
    for y in root[1]..root[1] + 4 {
        state
            .world
            .set_block(root[0], y, root[2], state.registry.states.air);
    }
    state.tick = 20;
    retire_missing(&mut state);
    assert!(
        !state
            .settlements
            .get(id)
            .unwrap()
            .planted_trees
            .contains(&root)
    );
    let new_root = [30, 201, 30];
    let sapling = block(&state, "minecraft:birch_sapling", &[]);
    state
        .world
        .set_block(new_root[0], new_root[1], new_root[2], sapling);
    state
        .settlements
        .get_mut(id)
        .unwrap()
        .planted_trees
        .insert(new_root);
    assert!(planted(&state, new_root));
    assert!(clearable(&state, crown));
}

#[test]
fn planted_tree_does_not_reserve_a_separate_nearby_natural_trunk() {
    let (mut state, id, _, _, _, _) = forest();
    let root = [0, 201, 0];
    let neighbor = [6, 201, 0];
    let high_neighbor = [1, 251, 0];
    grown_world(&mut state, vec![root, neighbor, high_neighbor], "birch");
    state
        .settlements
        .get_mut(id)
        .unwrap()
        .planted_trees
        .insert(root);
    assert!(!clearable(&state, root));
    assert!(clearable(&state, neighbor));
    assert!(clearable(&state, high_neighbor));
}

#[test]
fn forest_evidence_evicts_before_exceeding_payload_budget() {
    let (state, _, _, _, _, _) = forest();
    let (requests, _queued) = mpsc::sync_channel(2);
    let (results, received) = mpsc::sync_channel(2);
    let first = ChunkPos { x: 0, z: 0 };
    let second = ChunkPos { x: 1, z: 0 };
    let evidence = || Evidence {
        min_y: -64,
        max_y: 320,
        cells: Vec::with_capacity(CACHE_BYTES / 16 + 16),
    };
    results.send((first, Some(evidence()), 0)).unwrap();
    results.send((second, Some(evidence()), 0)).unwrap();
    let mut cache = Cache::default();
    cache.worker = Some((requests, received));
    cache.trusted = Some(true);
    assert_eq!(
        cache.block(&state, [16, 80, 0]),
        Some(state.registry.states.air)
    );
    assert!(!cache.ready.contains_key(&first));
    assert!(cache.ready.contains_key(&second));
    assert!(cache.bytes <= CACHE_BYTES);
}

#[test]
fn owner_order_waits_for_delayed_forest_evidence_then_starts() {
    let (mut state, id, _, project, _, _) = forest();
    let blueprint = blueprints::get(&state.registry, "storage").unwrap();
    let size = blueprint.footprint(blueprints::Rotation::from_quarter_turns(project.rotation));
    let anchor = state.settlements.get(id).unwrap().anchor;
    for x in -16..32 {
        for z in -16..32 {
            let selected = (project.origin[0]..project.origin[0] + i32::from(size[0])).contains(&x)
                && (project.origin[2]..project.origin[2] + i32::from(size[2])).contains(&z);
            if !selected && layout::cell(anchor, x, z) == layout::Cell::Lot && (x, z) != (1, 1) {
                for y in 201..=250 {
                    state.world.set_block(x, y, z, state.registry.states.stone);
                }
            }
        }
    }
    fund(&mut state, "storage", 1);
    let (requests, queued) = mpsc::sync_channel(QUEUED_CHUNKS);
    let (results, received) = mpsc::sync_channel(QUEUED_CHUNKS);
    state.settlements.forest = Default::default();
    state.settlements.forest.lock().unwrap().worker = Some((requests, received));
    assert!(matches!(
        construction::request_build(&mut state, id, "storage").unwrap(),
        construction::OrderOutcome::Queued { .. }
    ));
    assert!(!state.settlements.get(id).unwrap().orders.is_empty());
    let active = state.world.chunks().map(|chunk| chunk.pos).collect();
    state.world.set_active_chunks(active, state.tick);
    let generator = state.world.generator();
    for _ in 0..512 {
        while let Ok(pos) = queued.try_recv() {
            let evidence = Evidence::from_chunk(
                &generator.generate(pos),
                &tree_states(&state.registry.blocks),
            );
            results.send((pos, Some(evidence), 0)).unwrap();
        }
        state.tick += 4;
        state.tick_budget.reset(state.tick);
        construction::tick(&mut state);
        if !state.settlements.get(id).unwrap().projects.is_empty() {
            break;
        }
    }
    let record = state.settlements.get(id).unwrap();
    assert!(record.orders.is_empty());
    assert_eq!(record.projects[0].origin, project.origin);
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "manual cold/warm worldgen cache measurement"]
fn measure_seed24_forest_cache() {
    let directory = tempfile::tempdir().unwrap();
    let config = crate::CoreConfig::new(directory.path().to_path_buf(), 24);
    crate::Core::open(config.clone()).unwrap().shutdown();
    let state =
        crate::core::recover_dimension_state(&config, crate::dimensions::Dimension::Overworld)
            .unwrap();
    let rss = || -> u64 {
        std::fs::read_to_string("/proc/self/status")
            .unwrap()
            .lines()
            .find_map(|line| {
                line.strip_prefix("VmRSS:")?
                    .split_whitespace()
                    .next()?
                    .parse::<u64>()
                    .ok()
            })
            .unwrap()
            * 1024
    };
    let before = rss();
    let started = std::time::Instant::now();
    for x in 7..11 {
        for z in -15..-11 {
            warm(&state, [x * 16, 80, z * 16]);
        }
    }
    let cold = started.elapsed();
    let after = rss();
    let started = std::time::Instant::now();
    for x in 7..11 {
        for z in -15..-11 {
            warm(&state, [x * 16, 80, z * 16]);
        }
    }
    let cache_bytes = state.settlements.forest.lock().unwrap().bytes;
    eprintln!(
        "seed24 16 chunks: cold={cold:?} warm={:?} rss_delta={} bytes evidence={cache_bytes} bytes",
        started.elapsed(),
        after.saturating_sub(before)
    );
}

#[test]
fn real_core_reopen_trusts_native_contract_and_rejects_imported_chunk() {
    let directory = tempfile::tempdir().unwrap();
    let config = crate::CoreConfig::new(directory.path().to_path_buf(), 24);
    crate::Core::open(config.clone()).unwrap().shutdown();
    crate::Core::open(config.clone()).unwrap().shutdown();
    let state =
        crate::core::recover_dimension_state(&config, crate::dimensions::Dimension::Overworld)
            .unwrap();
    assert!(
        generator_known(&state),
        "native level.dat epoch must not disable clearing"
    );
    let source = state.world.chunk_source();
    let kinds = tree_states(&state.registry.blocks);
    let mut sites = Vec::new();
    for x in 7..11 {
        for z in -15..-11 {
            let pos = ChunkPos { x, z };
            let chunk = source.generator.generate(pos);
            let evidence = Evidence::from_chunk(&chunk, &kinds);
            if let Some(&(index, _)) = evidence.cells.first() {
                let at = [
                    x * 16 + ((index % 256) / 16) as i32,
                    evidence.min_y + (index / 256) as i32,
                    z * 16 + (index % 16) as i32,
                ];
                sites.push((pos, chunk, at));
                if sites.len() == 2 {
                    break;
                }
            }
        }
        if sites.len() == 2 {
            break;
        }
    }
    let (native_pos, _, native_at) = sites.pop().expect("second natural tree chunk");
    let (pos, imported, imported_at) = sites.pop().expect("imported natural tree chunk");
    source
        .native
        .as_ref()
        .unwrap()
        .import_chunk(0, &imported, &state.registry.blocks, &state.registry.items)
        .unwrap();
    assert!(
        !source
            .native
            .as_ref()
            .unwrap()
            .generator_owns_baseline(0, pos)
            .unwrap()
    );
    drop(source);
    drop(state);
    crate::Core::open(config.clone()).unwrap().shutdown();
    let mut state =
        crate::core::recover_dimension_state(&config, crate::dimensions::Dimension::Overworld)
            .unwrap();
    assert!(
        !state
            .world
            .chunk_source()
            .native
            .as_ref()
            .unwrap()
            .generator_owns_baseline(0, pos)
            .unwrap()
    );
    state
        .world
        .ensure_blocking(&[(pos, 0), (native_pos, 0)].into_iter().collect());
    assert!(!clearable(&state, imported_at));
    {
        let mut cache = state.settlements.forest.lock().unwrap();
        let (received, evidence, _) = cache.worker.as_ref().unwrap().1.recv().unwrap();
        assert_eq!(received, pos);
        assert!(
            evidence.is_none(),
            "imported baseline cannot authorize clearing"
        );
        cache.pending.remove(&received);
        cache.denied.insert(received);
    }
    warm(&state, native_at);
    assert!(
        clearable(&state, native_at),
        "real native world tree is clearable after reopen"
    );
    let record = state.native_globals.get_mut("generation").unwrap();
    let mut contract: serde_json::Value = serde_json::from_slice(&record.payload).unwrap();
    contract["base"]["revision"] = serde_json::json!(mc_worldgen::WORLDGEN_REVISION + 1);
    record.payload = serde_json::to_vec(&contract).unwrap();
    assert!(
        !generator_known(&state),
        "mismatched generation contract fails closed"
    );
}

/// SETTLEMENT-FOREST-WORKER-DETACHED-HOLDS-STORE: the evidence worker owns a
/// clone of the world's chunk source. Detached, it kept the native store open
/// after its TickState dropped until it had generated every queued chunk, so a
/// reopen in the same process right after a stop could find it still open.
#[test]
fn dropping_the_world_joins_the_forest_worker_and_releases_the_native_store() {
    let directory = tempfile::tempdir().unwrap();
    let config = crate::CoreConfig::new(directory.path().to_path_buf(), 24);
    crate::Core::open(config.clone()).unwrap().shutdown();
    let state =
        crate::core::recover_dimension_state(&config, crate::dimensions::Dimension::Overworld)
            .unwrap();
    let store = Arc::downgrade(state.world.chunk_source().native.as_ref().unwrap());
    {
        let mut cache = state.settlements.forest.lock().unwrap();
        for x in 7..11 {
            for z in -15..-11 {
                assert_eq!(cache.block(&state, [x * 16, 80, z * 16]), None);
            }
        }
        assert_eq!(cache.pending.len(), 16, "real regenerations are queued");
    }
    drop(state);
    assert!(
        store.upgrade().is_none(),
        "the forest worker still holds the native store after its world dropped"
    );
    crate::Core::open(config).unwrap().shutdown();
}

#[test]
fn player_log_under_natural_canopy_is_protected_with_empty_or_expired_history() {
    let (mut state, _, _, _, root, _) = forest();
    let at = [root[0] + 1, root[1] + 3, root[2]];
    let log = block(&state, "minecraft:birch_log", &[]);
    state.world.set_block(at[0], at[1], at[2], log);
    assert!(
        !clearable(&state, at),
        "worldgen had air beneath this canopy"
    );
    state.block_log.evict(u64::MAX);
    assert!(
        !clearable(&state, at),
        "pruning cannot turn a nonmatching player block natural"
    );
    assert_eq!(state.world.block_at(at[0], at[1], at[2]), Some(log));
}

/// Owner D27.4: inside the working settlement's territory a retained player
/// placement, a player log without generator evidence and a persistent leaf
/// are the village's property, on the lot and off it. The same cells outside
/// the territory (or with no territory) keep every protection.
#[test]
fn village_property_inside_the_territory_ignores_history_and_provenance() {
    let (mut state, id, _, project, root, _) = forest();
    state.block_log = player_history(&state, root, 0);
    let player_log = [root[0] + 1, root[1] + 3, root[2]];
    let log = block(&state, "minecraft:birch_log", &[]);
    state
        .world
        .set_block(player_log[0], player_log[1], player_log[2], log);
    let leaf = [root[0], root[1] + 12, root[2]];
    let placed = block(&state, "minecraft:birch_leaves", &[("persistent", "true")]);
    state.world.set_block(leaf[0], leaf[1], leaf[2], placed);
    let lot = lot_bounds(&state, &project);
    let within = |state: &TickState| {
        let mut clearance = Clearance::default();
        clearance.within(state.settlements.get(id).unwrap());
        clearance
    };
    for at in [root, player_log, leaf] {
        assert!(state.settlements.get(id).unwrap().contains(at));
        assert!(within(&state).clearable(&state, at, None), "inside: {at:?}");
        assert!(
            within(&state).clearable(&state, at, lot),
            "inside, lot: {at:?}"
        );
        assert!(!clearable_on_lot(&state, at, None), "no territory: {at:?}");
        assert!(
            !clearable_on_lot(&state, at, lot),
            "no territory, lot: {at:?}"
        );
    }
    let record = state.settlements.get_mut(id).unwrap();
    record.anchor = [root[0] + 1_000, root[1], root[2]];
    record.radius = 8;
    for at in [root, player_log, leaf] {
        assert!(
            !within(&state).clearable(&state, at, None),
            "outside: {at:?}"
        );
        assert!(
            !within(&state).clearable(&state, at, lot),
            "outside, lot: {at:?}"
        );
    }
}

/// Owner D27.4: the stall watch names a protected tree only when the clear
/// stage really may not cut it; inside the territory a player's log is the
/// village's and stalls nothing.
#[test]
fn a_player_log_stalls_clearing_outside_the_territory_only() {
    let (mut state, id, _, project, root, _) = forest();
    let player_log = [root[0] + 1, root[1] + 3, root[2]];
    let log = block(&state, "minecraft:birch_log", &[]);
    state
        .world
        .set_block(player_log[0], player_log[1], player_log[2], log);
    state.block_log = player_history(&state, player_log, 0);
    let lot = lot_bounds(&state, &project);
    let record = state.settlements.get(id).unwrap();
    assert!(record.contains(player_log));
    assert!(
        !stalls_clearing(&state, record, player_log, lot),
        "inside the territory the player's log is the village's"
    );
    let record = state.settlements.get_mut(id).unwrap();
    record.anchor = [root[0] + 1_000, root[1], root[2]];
    record.radius = 8;
    assert!(
        stalls_clearing(&state, state.settlements.get(id).unwrap(), player_log, lot),
        "outside the territory the player's log stalls the clear stage"
    );
}

#[test]
fn identical_replacement_after_history_expiry_is_felled_and_conserved() {
    let (mut state, id, builder, _, root, _) = forest();
    let log = state.world.block_at(root[0], root[1], root[2]).unwrap();
    state
        .world
        .set_block(root[0], root[1], root[2], state.registry.states.air);
    state.world.set_block(root[0], root[1], root[2], log);
    state.block_log = crate::block_log::BlockLog::restore(
        crate::config::BlockLogSettings {
            retention_secs: 1,
            ..Default::default()
        },
        vec![crate::block_log::Delta {
            records: vec![crate::block_log::Record {
                seq: 0,
                tick: Some(1),
                time: 0,
                actor: Arc::from("player"),
                pos: root,
                change: crate::block_log::Change::Block {
                    before: state.registry.states.air,
                    after: log,
                    entity: None,
                },
                rolled_back: false,
            }],
            marks: Vec::new(),
            coverage: 0,
        }],
    );
    assert!(!state.block_log.player_touched(root));
    assert!(
        clearable(&state, root),
        "owner-approved indistinguishable historical replacement"
    );
    fund(&mut state, "storage", 1);
    construction::tests::request_started(&mut state, id, "storage");
    let before = count(&state, "minecraft:birch_log");
    for _ in 0..100 {
        if count(&state, "minecraft:birch_log") - before == 8 {
            break;
        }
        attempt(&mut state, id, builder);
    }
    assert_eq!(count(&state, "minecraft:birch_log") - before, 8);
    assert_eq!(
        state.world.block_at(root[0], root[1], root[2]),
        Some(state.registry.states.air)
    );
}

#[test]
fn retained_player_placement_vetoes_an_identical_worldgen_log() {
    let (mut state, _, _, _, root, _) = forest();
    let log = state.world.block_at(root[0], root[1], root[2]).unwrap();
    state.block_log = crate::block_log::BlockLog::restore(
        crate::config::BlockLogSettings {
            retention_secs: 0,
            ..Default::default()
        },
        vec![crate::block_log::Delta {
            records: vec![crate::block_log::Record {
                seq: 0,
                tick: Some(1),
                time: 0,
                actor: Arc::from("player"),
                pos: root,
                change: crate::block_log::Change::Block {
                    before: state.registry.states.air,
                    after: log,
                    entity: None,
                },
                rolled_back: false,
            }],
            marks: Vec::new(),
            coverage: 0,
        }],
    );
    assert!(!clearable(&state, root));
}

#[test]
fn grown_lumberjack_tree_stays_protected_after_settlement_checkpoint_recovery() {
    let (mut state, id, _, _, root, _) = forest();
    state
        .settlements
        .get_mut(id)
        .unwrap()
        .planted_trees
        .insert(root);
    let rows = crate::settlements::persistence::checkpoint_rows(&state, 1).unwrap();
    let (mut restored, _, _, _, grown, _) = forest();
    restored.settlements = Default::default();
    crate::settlements::persistence::hydrate_dimension(
        &mut restored,
        &rows,
        &Default::default(),
        id.0,
    )
    .unwrap();
    assert_eq!(root, grown);
    warm(&restored, grown);
    assert!(!clearable(&restored, grown));
    assert!(!clearable(
        &restored,
        [grown[0] + 1, grown[1] + 4, grown[2]]
    ));
}

#[test]
fn imported_world_without_matching_generator_identity_clears_nothing() {
    let (mut state, _, _, _, root, _) = forest();
    let templates =
        mc_nbt::Tag::Compound(vec![("level.dat".into(), mc_nbt::Tag::Compound(vec![]))]);
    state.native_globals.insert(
        "level_metadata".into(),
        crate::native_checkpoint::tag_record(0, &templates).unwrap(),
    );
    state.settlements.forest = Default::default();
    assert!(!generator_known(&state));
    assert!(!clearable(&state, root));
    assert!(
        state.settlements.forest.lock().unwrap().worker.is_none(),
        "unknown generator never regenerates as evidence"
    );
}

#[test]
fn full_storage_refuses_felling_without_losing_or_duplicating_the_log() {
    let (mut state, id, builder, _, _, _) = forest();
    fund(&mut state, "storage", 1);
    construction::tests::request_started(&mut state, id, "storage");
    let handle = state.settlements.get(id).unwrap().projects[0]
        .structure
        .clone();
    let (next, previous) = (0..64)
        .find_map(|_| {
            let next = crate::plugin_structures::settlement_builds::next_cell(&state, id, &handle)
                .unwrap()
                .unwrap();
            let previous = state.world.block_at(next[0], next[1], next[2]).unwrap();
            if state
                .registry
                .blocks
                .by_id(BlockStateId(previous))
                .unwrap()
                .block
                .id
                .path()
                .ends_with("_log")
            {
                Some((next, previous))
            } else {
                attempt(&mut state, id, builder);
                None
            }
        })
        .expect("the clearance contains a log with guaranteed vanilla loot");
    state
        .settlements
        .get_mut(id)
        .unwrap()
        .planted_trees
        .insert(next);
    let root_revision = state.settlements.get(id).unwrap().revision;
    let stone = state
        .registry
        .items
        .id_of(&mc_data::Identifier::parse("minecraft:stone").unwrap())
        .unwrap();
    state
        .block_entities
        .get_mut(&(1, 201, 1))
        .unwrap()
        .slots
        .fill(mc_data::ItemStack::new(stone, 64));
    let before = state.block_entities[&(1, 201, 1)].slots.clone();
    let uuid = state.entities.row(builder).uuid;
    assert_eq!(
        crate::plugin_structures::settlement_builds::advance(&mut state, id, &handle, uuid),
        Err(mc_script::ScriptOperationFailure::InsufficientItems)
    );
    assert_eq!(state.block_entities[&(1, 201, 1)].slots, before);
    assert!(
        state
            .settlements
            .get(id)
            .unwrap()
            .planted_trees
            .contains(&next)
    );
    assert_eq!(state.settlements.get(id).unwrap().revision, root_revision);
    assert_eq!(
        state.world.block_at(next[0], next[1], next[2]),
        Some(previous)
    );
    state.block_entities.get_mut(&(1, 201, 1)).unwrap().slots[26] = mc_data::ItemStack::EMPTY;
    crate::plugin_structures::settlement_builds::advance(&mut state, id, &handle, uuid).unwrap();
    assert_eq!(
        state.world.block_at(next[0], next[1], next[2]),
        Some(state.registry.states.air)
    );
    assert_eq!(count(&state, "minecraft:birch_log"), 1);
    // The debit credited the log; the registered root stays while its own trunk
    // column still holds logs and retires only once that column is empty.
    state.tick = 20;
    crate::settlements::forestry::retire_missing(&mut state);
    assert!(
        state
            .settlements
            .get(id)
            .unwrap()
            .planted_trees
            .contains(&next),
        "a root whose column still holds logs stays registered"
    );
    assert_eq!(state.settlements.get(id).unwrap().revision, root_revision);
}

/// A player's crown above the access headroom stays out of the clearance work
/// outside the territory; inside it the crown is the village's property and
/// becomes clearance work (owner D27.4).
#[test]
fn protected_crown_above_access_headroom_stays_outside_the_territory() {
    let (mut state, id, _, project, _, access) = forest();
    let at = [access[0], access[1] + 4, access[2]];
    state.block_log = player_history(&state, at, 0);
    assert!(!clearable(&state, at));
    let size = blueprints::get(&state.registry, "storage")
        .unwrap()
        .footprint(blueprints::Rotation::from_quarter_turns(project.rotation));
    let planned = |clearance: &mut Clearance| {
        super::cells(&state, &project, size, clearance)
            .expect("the lot and its access plan")
            .cells
            .iter()
            .any(|cell| cell.at == at)
    };
    assert!(
        !planned(&mut Clearance::default()),
        "outside the territory the protected crown stays"
    );
    let mut inside = Clearance::default();
    inside.within(state.settlements.get(id).unwrap());
    assert!(
        planned(&mut inside),
        "inside the territory it is clearance work"
    );
}

#[test]
fn disabled_block_history_protects_natural_forest_near_a_live_player() {
    let (mut state, _, slot, _, root, _) = forest();
    let entity = state.entities.body(slot).id;
    let connection = mc_domain::ConnectionId(999);
    state
        .entities
        .set_kind(slot, crate::entities::EntityKind::Player { connection });
    state.entities.row_mut(slot).villager = None;
    state.players.insert(
        entity,
        crate::player::PlayerState::new(connection, crate::commands::GameMode::Survival),
    );
    state.entities.set_pos(slot, root.map(f64::from));
    assert!(!state.block_log.enabled());
    assert!(!clearable(&state, root));
    state.entities.set_pos(
        slot,
        [
            f64::from(root[0]) + 33.0,
            f64::from(root[1]),
            f64::from(root[2]),
        ],
    );
    assert!(clearable(&state, root));
}

pub(super) fn lot_around(root: [i32; 3]) -> mc_script::ScriptWorldBounds {
    mc_script::ScriptWorldBounds::new(
        [root[0] - 4, root[1] - 1, root[2] - 4],
        [root[0] + 4, root[1] + 64, root[2] + 4],
    )
    .unwrap()
}

pub(crate) fn player_history(
    state: &TickState,
    at: [i32; 3],
    retention_secs: u64,
) -> crate::block_log::BlockLog {
    crate::block_log::BlockLog::restore(
        crate::config::BlockLogSettings {
            retention_secs,
            ..Default::default()
        },
        vec![crate::block_log::Delta {
            records: vec![crate::block_log::Record {
                seq: 0,
                tick: Some(1),
                time: 0,
                actor: Arc::from("player"),
                pos: at,
                change: crate::block_log::Change::Block {
                    before: state.registry.states.air,
                    after: state.world.block_at(at[0], at[1], at[2]).unwrap(),
                    entity: None,
                },
                rolled_back: false,
            }],
            marks: Vec::new(),
            coverage: 0,
        }],
    )
}

#[test]
fn lateral_log_at_the_same_height_keeps_its_registered_tree() {
    let (mut state, id, _, _, root, _) = forest();
    state
        .settlements
        .get_mut(id)
        .unwrap()
        .planted_trees
        .insert(root);
    let lot = Some(lot_around(root));
    let log = block(&state, "minecraft:birch_log", &[]);
    // A log one cell aside at the same height is a player structure attached to
    // the trunk, not a limb: no tree of this server grows a level lateral step.
    // Selection refuses the whole component, so the executor can never be handed
    // a cell it would refuse (the treehouse livelock). It is refused with empty,
    // expired and retained history alike.
    for dx in [3, 1] {
        let at = [root[0] + dx, root[1] + 3, root[2]];
        state.world.set_block(at[0], at[1], at[2], log);
        state.block_log = Default::default();
        assert!(!clearable_on_lot(&state, at, lot), "empty history: {at:?}");
        state.block_log = player_history(&state, at, 1);
        state.block_log.evict(u64::MAX);
        assert!(!state.block_log.player_touched(at));
        assert!(
            !clearable_on_lot(&state, at, lot),
            "expired history: {at:?}"
        );
        assert!(drops(&state, at, log, lot).is_err());
        assert_eq!(state.world.block_at(at[0], at[1], at[2]), Some(log));
    }
}

#[test]
fn retained_player_log_touching_registered_trunk_is_kept() {
    let (mut state, id, _, _, root, _) = forest();
    state
        .settlements
        .get_mut(id)
        .unwrap()
        .planted_trees
        .insert(root);
    let at = [root[0], root[1] + 1, root[2]];
    let lot = Some(lot_around(root));
    assert!(clearable_on_lot(&state, at, lot));
    state.block_log = player_history(&state, at, 0);
    assert!(state.block_log.player_touched(at));
    assert!(!clearable_on_lot(&state, at, lot));
    let log = state.world.block_at(at[0], at[1], at[2]).unwrap();
    assert!(drops(&state, at, log, lot).is_err());
}

#[test]
fn persistent_player_leaves_in_planted_halo_are_kept() {
    let (mut state, id, _, _, root, _) = forest();
    state
        .settlements
        .get_mut(id)
        .unwrap()
        .planted_trees
        .insert(root);
    let at = [root[0] + 1, root[1] + 4, root[2]];
    let lot = Some(lot_around(root));
    assert!(clearable_on_lot(&state, at, lot));
    let leaves = block(&state, "minecraft:birch_leaves", &[("persistent", "true")]);
    state.world.set_block(at[0], at[1], at[2], leaves);
    assert_eq!(
        mc_plants::properties::prop(&state.registry.blocks, leaves, "persistent"),
        Some("true")
    );
    assert!(!clearable_on_lot(&state, at, lot));
    assert!(drops(&state, at, leaves, lot).is_err());
    assert_eq!(state.world.block_at(at[0], at[1], at[2]), Some(leaves));
}

#[test]
fn nonpersistent_nonbaseline_leaf_is_cleared_only_on_the_needed_lot() {
    let (mut state, id, _, _, root, _) = forest();
    state
        .settlements
        .get_mut(id)
        .unwrap()
        .planted_trees
        .insert(root);
    let at = [root[0] + 3, root[1] + 3, root[2]];
    let leaf = block(&state, "minecraft:birch_leaves", &[("persistent", "false")]);
    state.world.set_block(at[0], at[1], at[2], leaf);
    assert!(!clearable_on_lot(&state, at, None));
    let lot = Some(lot_around(root));
    assert!(clearable_on_lot(&state, at, lot));
    assert!(drops(&state, at, leaf, lot).is_ok());
    state.block_log = player_history(&state, at, 0);
    assert!(!clearable_on_lot(&state, at, lot));
    assert!(drops(&state, at, leaf, lot).is_err());
}

#[test]
fn player_leaf_placement_is_persistent_and_protected_without_history() {
    let (mut state, id, _, _, root, _) = forest();
    state
        .settlements
        .get_mut(id)
        .unwrap()
        .planted_trees
        .insert(root);
    let at = [root[0], root[1] + 4, root[2]];
    state
        .world
        .set_block(at[0], at[1], at[2], state.registry.states.air);
    let click = mc_placement::Click {
        clicked: crate::boundary::BlockPos {
            x: root[0],
            y: root[1] + 3,
            z: root[2],
        },
        face: mc_placement::Face::Up,
        cursor: [0.5, 1.0, 0.5],
        yaw: 0.0,
        pitch: 0.0,
        sneaking: false,
    };
    let placed = {
        let read = |pos: crate::boundary::BlockPos| state.world.block_at(pos.x, pos.y, pos.z);
        let replaceable = |block| block == state.registry.states.air;
        let reads = mc_placement::Reads {
            block_at: &read,
            replaceable: &replaceable,
            water_source: state.registry.states.water,
        };
        let block = state
            .registry
            .blocks
            .block(&mc_data::Identifier::parse("minecraft:birch_leaves").unwrap())
            .unwrap();
        mc_placement::place(&state.registry.blocks, block, &click, &reads).unwrap()
    };
    assert_eq!(placed.len(), 1);
    for (pos, leaf) in placed {
        assert_eq!([pos.x, pos.y, pos.z], at);
        assert_eq!(
            mc_plants::properties::prop(&state.registry.blocks, leaf, "persistent"),
            Some("true")
        );
        state.world.set_block(pos.x, pos.y, pos.z, leaf);
    }
    assert!(
        !state.block_log.player_touched(at),
        "the state bit protects even without attribution"
    );
    assert!(!clearable_on_lot(&state, at, Some(lot_around(root))));
}

#[test]
fn unloaded_registered_root_cannot_authorize_loaded_natural_crown() {
    let (mut state, id, _) = fixture();
    let root = [15, 201, 5];
    grown_world(&mut state, vec![root], "birch");
    state
        .settlements
        .get_mut(id)
        .unwrap()
        .planted_trees
        .insert(root);
    let at = [16, 205, 5];
    let lot = Some(lot_around(root));
    assert!(clearable_on_lot(&state, at, lot));
    // The fixture is an unedited generator image, so it can be evicted cleanly.
    let revision = state.world.chunk_revision(0, 0);
    state
        .world
        .mark_flushed(&[(ChunkPos { x: 0, z: 0 }, revision)]);
    let wanted = rustc_hash::FxHashMap::from_iter([(ChunkPos { x: 1, z: 0 }, 0)]);
    assert!(
        state
            .world
            .evict_outside(&wanted)
            .contains(&ChunkPos { x: 0, z: 0 })
    );
    assert!(
        state
            .world
            .physics_block_at(root[0], root[1], root[2])
            .is_none()
    );
    let leaves = state.world.block_at(at[0], at[1], at[2]).unwrap();
    assert!(planted(&state, at));
    assert!(!clearable_on_lot(&state, at, lot));
    assert!(drops(&state, at, leaves, lot).is_err());
}

#[test]
fn disabled_history_near_player_vetoes_registered_sapling_and_natural_halo() {
    let (mut state, id, slot, _, root, _) = forest();
    state
        .settlements
        .get_mut(id)
        .unwrap()
        .planted_trees
        .insert(root);
    let at = [root[0] + 1, root[1] + 4, root[2]];
    let lot = Some(lot_around(root));
    let sapling = block(&state, "minecraft:birch_sapling", &[]);
    state.world.set_block(root[0], root[1], root[2], sapling);
    let entity = state.entities.body(slot).id;
    let connection = mc_domain::ConnectionId(999);
    state
        .entities
        .set_kind(slot, crate::entities::EntityKind::Player { connection });
    state.entities.row_mut(slot).villager = None;
    state.players.insert(
        entity,
        crate::player::PlayerState::new(connection, crate::commands::GameMode::Survival),
    );
    state.entities.set_pos(slot, root.map(f64::from));
    assert!(!state.block_log.enabled());
    assert!(!clearable_on_lot(&state, root, lot));
    assert!(!clearable_on_lot(&state, at, lot));
    state.entities.set_pos(
        slot,
        [
            f64::from(root[0]) + 34.0,
            f64::from(root[1]),
            f64::from(root[2]),
        ],
    );
    assert!(clearable_on_lot(&state, root, lot));
    assert!(clearable_on_lot(&state, at, lot));
}

fn checkpoint_forest(state: &mut TickState, config: &crate::CoreConfig) {
    use crate::native_checkpoint::{encode_entities, encode_players, record, refresh_metadata};
    use mc_world::native::NativeCheckpoint;
    let store = crate::native_checkpoint::tests::fixture_store(config).unwrap();
    let tick = state.tick;
    let (players, captured, block_entities) = crate::core::checkpoint_data_for(state, tick);
    let entities = encode_entities(
        crate::dimensions::Dimension::Overworld,
        &captured,
        &state.registry.items,
        tick,
    )
    .unwrap();
    let players = encode_players(players.iter(), &state.registry.items, tick).unwrap();
    let capture = state.world.capture_dirty(&block_entities);
    let written = capture.written();
    let mut image = store.read_checkpoint().unwrap();
    let mut manifest: crate::journal::CheckpointManifest =
        serde_json::from_slice(&image.globals["checkpoint"].payload).unwrap();
    manifest.tick = tick;
    for child in manifest.dimensions.values_mut() {
        child.tick = tick;
    }
    image
        .globals
        .extend(crate::settlements::persistence::checkpoint_rows(state, tick).unwrap());
    image.globals.insert(
        "plugins".into(),
        record(tick, serde_json::to_vec(&state.plugins).unwrap()),
    );
    image.globals.insert(
        "checkpoint".into(),
        record(tick, serde_json::to_vec(&manifest).unwrap()),
    );
    refresh_metadata(&mut image.globals, &manifest).unwrap();
    for global in image.globals.values_mut() {
        global.captured_tick = tick;
    }
    store
        .commit_checkpoint_stream(
            NativeCheckpoint {
                tick,
                previous_tick: image.tick,
                chunks: &[],
                entities: &[],
                players: &players,
                globals: &image.globals,
            },
            |write| {
                capture
                    .visit_native(|snapshot| {
                        write(snapshot)
                            .map_err(|error| crate::config::CoreError::Storage(error.to_string()))
                    })
                    .map_err(|error| mc_world::native::NativeError::Source(error.to_string()))
            },
            entities.iter().map(Ok),
            &state.registry.blocks,
            &state.registry.items,
        )
        .unwrap();
    state.world.mark_flushed(&written);
}

// Drive only navigation; construction itself advances in run_tick.
fn guide_builder(state: &mut TickState, slot: crate::entities::EntitySlot) {
    let mut villager = state.entities.row_mut(slot).villager.take().unwrap();
    let pickup = villager
        .settlement
        .and_then(|id| {
            state
                .settlements
                .get(id)
                .and_then(|record| record.projects.first().map(|project| (id, project)))
        })
        .and_then(|(id, project)| {
            crate::plugin_structures::settlement_builds::next_material(
                state,
                id,
                &project.structure,
            )
            .ok()
            .flatten()
        })
        .is_some_and(|(item, count)| {
            villager
                .inventory
                .iter()
                .flatten()
                .filter(|stack| stack.item_id == item && stack.count > 0)
                .map(|stack| stack.count as u32)
                .sum::<u32>()
                < count
        });
    let target =
        crate::villager::building::work(state, slot, &mut villager, &mut Default::default());
    state.entities.row_mut(slot).villager = Some(villager);
    if let Some(target) = target.filter(|target| pickup || target.exact) {
        let pos = target.pos;
        let z = if pickup { pos.z + 1 } else { pos.z };
        let y = if state
            .world
            .block_at(pos.x, pos.y, z)
            .is_some_and(|id| id != state.registry.states.air)
        {
            pos.y + 1
        } else {
            pos.y
        };
        state.entities.set_pos(
            slot,
            [f64::from(pos.x) + 0.5, f64::from(y), f64::from(z) + 0.5],
        );
    }
}

#[test]
fn forest_work_recovers_checkpoint_and_sealed_wal_without_duplicate_drops() {
    let directory = tempfile::tempdir().unwrap();
    let config = crate::CoreConfig::new(directory.path().to_path_buf(), 42);
    let (mut state, id, builder, _, _, access) = forest();
    let generator = state.world.generator();
    let store = crate::native_checkpoint::tests::fixture_store(&config).unwrap();
    state.world = crate::world::ChunkWorld::new_native(
        42,
        store,
        0,
        Arc::clone(&generator),
        &state.registry,
        BlockStateId(state.registry.states.air),
        [8, 201, 8],
        mc_world::OVERWORLD_GEOMETRY,
    );
    let wanted = rustc_hash::FxHashMap::from_iter(
        (-1..=1).flat_map(|x| (-1..=1).map(move |z| (ChunkPos { x, z }, 0))),
    );
    state.world.ensure_blocking(&wanted);
    fund(&mut state, "storage", 1);
    construction::request_build(&mut state, id, "storage").unwrap();
    let builder_uuid = state.entities.row(builder).uuid;
    state.entities.row_mut(builder).controls.no_ai = true;
    let baseline = count(&state, "minecraft:birch_log");
    let chest = state.world.block_at(1, 201, 1).unwrap();
    state.world.set_block(1, 201, 1, state.registry.states.air);
    state.world.set_block(1, 201, 1, chest);
    state
        .world
        .mark_block_entity_dirty(crate::boundary::BlockPos { x: 1, y: 201, z: 1 });
    for pos in wanted.keys().copied() {
        state
            .tickets
            .insert(format!("forest-{}-{}", pos.x, pos.z), (pos, 0));
    }
    state.refresh_active_chunks(state.tick);
    let (output, _, _) = crate::tick::run_tick(&mut state, &[]);
    let _ = crate::core::journal_entries_for_tick(&mut state, &output).unwrap();
    checkpoint_forest(&mut state, &config);
    let mut writer = crate::journal::JournalWriter::open_test(directory.path(), 1).unwrap();
    let mut previous_tick = state.tick;
    for _ in 0..2000 {
        if count(&state, "minecraft:birch_log") >= baseline + 2 {
            break;
        }
        guide_builder(&mut state, builder);
        let (output, _, _) = crate::tick::run_tick(&mut state, &[]);
        let entries = crate::core::journal_entries_for_tick(&mut state, &output).unwrap();
        writer
            .append(previous_tick + 1, output.tick, &entries)
            .unwrap();
        previous_tick = output.tick;
    }
    let checkpoint_stock = count(&state, "minecraft:birch_log");
    assert!(checkpoint_stock >= baseline + 2 && checkpoint_stock < baseline + 8);
    writer.flush().unwrap();
    checkpoint_forest(&mut state, &config);
    let checkpoint_tick = state.tick;
    let checkpoint_cursor = crate::plugin_structures::settlement_builds::status(
        &state,
        id,
        &state.settlements.get(id).unwrap().projects[0].structure,
    )
    .unwrap()
    .completed_work_units;
    let mut unsealed = None;
    for _ in 0..2000 {
        guide_builder(&mut state, builder);
        let (output, _, _) = crate::tick::run_tick(&mut state, &[]);
        let entries = crate::core::journal_entries_for_tick(&mut state, &output).unwrap();
        if count(&state, "minecraft:birch_log") > checkpoint_stock {
            unsealed = Some((output.tick, entries));
            break;
        }
        writer
            .append(previous_tick + 1, output.tick, &entries)
            .unwrap();
        previous_tick = output.tick;
    }
    let (tail_tick, entries) = unsealed.expect("another physical log was felled");
    let mut before =
        crate::core::recover_dimension_state(&config, crate::dimensions::Dimension::Overworld)
            .unwrap();
    let wanted = rustc_hash::FxHashMap::from_iter(
        (-1..=1).flat_map(|x| (-1..=1).map(move |z| (ChunkPos { x, z }, 0))),
    );
    before.world.ensure_blocking(&wanted);
    crate::tick::sync_chunk_block_entities(&mut before);
    assert!(
        before.block_entities.contains_key(&(1, 201, 1)),
        "chest block={:?} loaded={}",
        before.world.block_at(1, 201, 1),
        before.world.has_chunk(0, 0)
    );
    assert_eq!(
        count(&before, "minecraft:birch_log"),
        checkpoint_stock,
        "unsealed cut cannot credit storage"
    );
    assert!(before.tick >= checkpoint_tick && before.tick < tail_tick);
    let felled: Vec<_> = entries
        .iter()
        .filter_map(|entry| match entry {
            crate::journal::JournalEntry::Block { pos, state }
                if *state == before.registry.states.air
                    && before
                        .world
                        .block_at(pos[0], pos[1], pos[2])
                        .is_some_and(|id| tree(&before, id)) =>
            {
                Some(*pos)
            }
            _ => None,
        })
        .collect();
    assert!(
        !felled.is_empty(),
        "the unsealed batch contains the physical tree cut"
    );
    let before_project = &before.settlements.get(id).unwrap().projects[0];
    let before_cursor =
        crate::plugin_structures::settlement_builds::status(&before, id, &before_project.structure)
            .unwrap()
            .completed_work_units;
    drop(before);
    writer
        .append(previous_tick + 1, tail_tick, &entries)
        .unwrap();
    writer.flush().unwrap();
    let expected_stock = count(&state, "minecraft:birch_log");
    let expected_cursor = crate::plugin_structures::settlement_builds::status(
        &state,
        id,
        &state.settlements.get(id).unwrap().projects[0].structure,
    )
    .unwrap()
    .completed_work_units;
    assert!(expected_cursor > checkpoint_cursor);
    assert!(
        before_cursor < expected_cursor,
        "the unsealed cut cannot advance the cursor"
    );
    drop(writer);
    drop(state);
    let mut restored =
        crate::core::recover_dimension_state(&config, crate::dimensions::Dimension::Overworld)
            .unwrap();
    let wanted = rustc_hash::FxHashMap::from_iter(
        (-1..=1).flat_map(|x| (-1..=1).map(move |z| (ChunkPos { x, z }, 0))),
    );
    restored.world.ensure_blocking(&wanted);
    crate::tick::sync_chunk_block_entities(&mut restored);
    for pos in wanted.keys().copied() {
        restored
            .tickets
            .insert(format!("forest-{}-{}", pos.x, pos.z), (pos, 0));
    }
    restored.refresh_active_chunks(restored.tick);
    // The disk fixture uses the synthetic generator above; production recovery
    // recreates the configured real generator. Supply that fixture's exact
    // evidence while exercising the real checkpoint and WAL owners.
    let mut cache = restored.settlements.forest.lock().unwrap();
    cache.trusted = Some(true);
    let kinds = tree_states(&restored.registry.blocks);
    for pos in wanted.keys().copied() {
        let evidence = Evidence::from_chunk(&generator.generate(pos), &kinds);
        cache.bytes += evidence.bytes();
        cache.ready.insert(pos, evidence);
        cache.order.push_back(pos);
    }
    drop(cache);
    assert_eq!(count(&restored, "minecraft:birch_log"), expected_stock);
    for pos in felled {
        assert_eq!(
            restored.world.block_at(pos[0], pos[1], pos[2]),
            Some(restored.registry.states.air)
        );
    }
    let project = &restored.settlements.get(id).unwrap().projects[0];
    assert_eq!(
        crate::plugin_structures::settlement_builds::status(&restored, id, &project.structure)
            .unwrap()
            .completed_work_units,
        expected_cursor
    );
    let builder = restored.entities.slot_of_uuid(builder_uuid).unwrap();
    // Unpaid interference recovery may requeue; keep native ticks running
    // until that order is re-admitted rather than ending at cancellation.
    for _ in 0..10_000 {
        if restored.settlements.get(id).unwrap().projects.is_empty()
            && restored.settlements.get(id).unwrap().orders.is_empty()
        {
            break;
        }
        if count(&restored, "minecraft:birch_log") == baseline + 8 {
            break;
        }
        guide_builder(&mut restored, builder);
        crate::tick::run_tick(&mut restored, &[]);
    }
    assert_eq!(count(&restored, "minecraft:birch_log"), baseline + 8);
    for _ in 0..36_000 {
        if restored.settlements.get(id).unwrap().projects.is_empty()
            && restored.settlements.get(id).unwrap().orders.is_empty()
        {
            break;
        }
        guide_builder(&mut restored, builder);
        crate::tick::run_tick(&mut restored, &[]);
    }
    assert!(
        restored.settlements.get(id).unwrap().projects.is_empty(),
        "status={:?} day={} builder={:?}",
        construction::project_status(&restored, id),
        restored.day_time,
        restored.entities.row(builder).villager
    );
    assert_eq!(
        restored.world.block_at(access[0], access[1], access[2]),
        Some(restored.registry.states.air)
    );
}

#[test]
fn nonpersistent_leaf_without_registered_halo_needs_ready_natural_evidence() {
    let (mut state, id, _, _, root, _) = forest();
    let at = [root[0] + 3, root[1] + 3, root[2]];
    let leaf = block(&state, "minecraft:birch_leaves", &[("persistent", "false")]);
    state.world.set_block(at[0], at[1], at[2], leaf);
    let lot = Some(lot_around(root));
    state.settlements.forest = Default::default();
    assert!(
        !clearable_on_lot(&state, at, lot),
        "cold evidence cannot grant permission"
    );
    warm(&state, at);
    assert!(
        !clearable_on_lot(&state, at, lot),
        "generation had air, not this leaf"
    );
    assert!(drops(&state, at, leaf, lot).is_err());
    state
        .settlements
        .get_mut(id)
        .unwrap()
        .planted_trees
        .insert(root);
    assert!(
        clearable_on_lot(&state, at, lot),
        "a registered halo scopes the leaf-state permission"
    );
}
