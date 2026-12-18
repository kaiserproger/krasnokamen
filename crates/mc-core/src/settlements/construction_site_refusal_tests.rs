use super::*;
use crate::settlements::construction::tests::{fixture, fund, open_plan};
use std::io::Write;

#[derive(Clone, Default)]
struct Log(std::sync::Arc<parking_lot::Mutex<Vec<u8>>>);
impl Write for Log {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn batch(reason: Reason, frontages: u32) -> Report {
    let mut report = Report {
        frontages,
        examined: 64,
        ..Default::default()
    };
    report.reject(reason, [10, 200, 20]);
    report
}

fn reported(watch: &mut Watch, reason: Reason, frontages: u32) -> bool {
    watch.record("storage", batch(reason, frontages)).is_some()
}

#[test]
fn complete_sweeps_report_reason_changes_not_cursor_batches() {
    let mut watch = Watch::default();
    assert!(!reported(&mut watch, Reason::BuildingBuffer, 128));
    let first = watch
        .record("storage", batch(Reason::ProtectedObstruction, 128))
        .unwrap();
    assert_eq!(first.examined, 128);
    assert_eq!(first.counts[Reason::BuildingBuffer as usize], 1);
    assert_eq!(
        first.examples[Reason::ProtectedObstruction as usize],
        Some([10, 200, 20])
    );
    assert!(!reported(&mut watch, Reason::ProtectedObstruction, 128));
    assert!(!reported(&mut watch, Reason::BuildingBuffer, 128));
    assert!(!reported(&mut watch, Reason::SurfaceUnavailable, 128));
    assert!(reported(&mut watch, Reason::SurfaceUnavailable, 128));
    assert!(!reported(&mut watch, Reason::ProtectedObstruction, 128));
    assert!(
        reported(&mut watch, Reason::BuildingBuffer, 128),
        "a previous reason returning is another change"
    );
    assert!(!reported(&mut watch, Reason::SurfaceUnavailable, 128));
    assert!(!reported(&mut watch, Reason::SurfaceUnavailable, 192));
    assert!(!reported(&mut watch, Reason::SurfaceUnavailable, 192));
    assert!(
        reported(&mut watch, Reason::SurfaceUnavailable, 192),
        "a changed network starts a complete new sweep"
    );
}

#[test]
fn pending_site_refusal_logs_once_and_keeps_fifo_and_real_stock() {
    let (mut state, id, _) = fixture();
    open_plan(&mut state);
    fund(&mut state, "storage", 1);
    let record = state.settlements.get(id).unwrap();
    let blueprint = blueprints::get(&state.registry, "storage").unwrap();
    let mut network = layout::Network::for_construction(&state, record);
    let fronts = network.frontage();
    let lots = fronts
        .iter()
        .filter(|&&(at, normal)| network.lot(blueprint, at, normal).is_some())
        .count();
    assert!(lots > 0);
    // A registered sapling beside every door: its future crown reserves each lot
    // (owner D7 fells a planted tree on the street, never one's crown over a lot).
    let sapling = crate::settlements::allocator::tests::block(
        &state,
        "minecraft:oak_sapling",
        &[("stage", "1")],
    );
    let roots: std::collections::BTreeSet<[i32; 3]> = fronts
        .iter()
        .map(|&(at, _)| [at[0], at[1] + 1, at[2]])
        .collect();
    for root in &roots {
        state.world.set_block(root[0], root[1], root[2], sapling);
    }
    let passes = fronts.len().div_ceil(SITE_ATTEMPTS as usize) * 3;
    let record = state.settlements.get_mut(id).unwrap();
    record.planted_trees = roots.clone();
    record.orders = vec![OwnerOrder {
        seq: 0,
        blueprint: "storage".into(),
        level: 1,
        building: None,
    }];
    let stock = state.block_entities[&(1, 201, 1)].slots.clone();
    let log = Log::default();
    let writer = log.clone();
    let subscriber = tracing_subscriber::fmt()
        .without_time()
        .with_ansi(false)
        .with_writer(move || writer.clone())
        .finish();
    tracing::subscriber::with_default(subscriber, || {
        for _ in 0..passes {
            plan(&mut state, id);
        }
        let record = state.settlements.get(id).unwrap();
        assert!(
            record.projects.is_empty(),
            "protected lots do not admit autonomous work"
        );
        assert_eq!(record.orders[0].blueprint, "storage");
        assert_eq!(state.block_entities[&(1, 201, 1)].slots, stock);
        assert!(state.settlements.site_watch.contains_key(&id));
        let text = String::from_utf8(log.0.lock().clone()).unwrap();
        assert_eq!(
            text.matches("settlement_construction_site_refused").count(),
            1,
            "{text}"
        );
        assert!(text.contains("PlantingProvenance"), "{text}");
        assert!(text.contains("storage"), "{text}");
        cancel_pending(&mut state, id).unwrap();
        assert!(!state.settlements.site_watch.contains_key(&id));
        state.settlements.get_mut(id).unwrap().orders = vec![OwnerOrder {
            seq: 0,
            blueprint: "storage".into(),
            level: 1,
            building: None,
        }];
        for _ in 0..passes {
            plan(&mut state, id);
        }
        let text = String::from_utf8(log.0.lock().clone()).unwrap();
        assert_eq!(
            text.matches("settlement_construction_site_refused").count(),
            2,
            "a new order is a new episode: {text}"
        );
        state.settlements.get_mut(id).unwrap().planted_trees.clear();
        for root in &roots {
            state
                .world
                .set_block(root[0], root[1], root[2], state.registry.states.air);
        }
        for _ in 0..256 {
            plan(&mut state, id);
            if !state.settlements.get(id).unwrap().projects.is_empty() {
                break;
            }
        }
        let record = state.settlements.get(id).unwrap();
        assert_eq!(record.projects[0].blueprint, "storage");
        assert!(record.orders.is_empty());
        assert!(!state.settlements.site_watch.contains_key(&id));
        assert_eq!(
            state.block_entities[&(1, 201, 1)].slots,
            stock,
            "site admission never debits materials"
        );
    });
}

#[test]
fn native_grown_planted_cells_are_clearable_by_the_owner_whole_tree_rule() {
    let (mut state, id, _, project, root, _) = super::super::super::forestry::tests::forest();
    super::super::super::forestry::tests::grown_world(&mut state, Vec::new(), "birch");
    state
        .settlements
        .get_mut(id)
        .unwrap()
        .planted_trees
        .insert(root);
    let sapling = crate::settlements::allocator::tests::block(
        &state,
        "minecraft:birch_sapling",
        &[("stage", "1")],
    );
    let dirt = crate::settlements::allocator::tests::block(&state, "minecraft:dirt", &[]);
    state.world.set_block(root[0], root[1] - 1, root[2], dirt);
    state.world.set_block(root[0], root[1], root[2], sapling);
    let at = crate::boundary::BlockPos {
        x: root[0],
        y: root[1],
        z: root[2],
    };
    let growth = (0..64)
        .find_map(|seed| state.registry.plant_rules().bonemeal(&state, at, seed))
        .expect("native birch growth on its supported registered sapling");
    assert!(
        growth
            .writes
            .iter()
            .any(|(_, block)| { super::super::super::forestry::tree(&state, *block) })
    );
    for (at, block) in growth.writes {
        state.world.set_block(at.x, at.y, at.z, block);
    }
    let lot = super::super::super::forestry::lot_bounds(&state, &project).unwrap();
    assert!(super::super::super::forestry::Clearance::default().clearable(&state, root, Some(lot)));
}

#[test]
fn off_lot_registered_sapling_reserves_its_crown_until_it_actually_grows() {
    let (mut state, id, _, _, root, _) = super::super::super::forestry::tests::forest();
    super::super::super::forestry::tests::grown_world(&mut state, Vec::new(), "birch");
    state
        .settlements
        .get_mut(id)
        .unwrap()
        .planted_trees
        .insert(root);
    let sapling = crate::settlements::allocator::tests::block(
        &state,
        "minecraft:birch_sapling",
        &[("stage", "1")],
    );
    state.world.set_block(root[0], root[1], root[2], sapling);
    let origin = [root[0] + 2, 200, root[2] + 2];
    assert_eq!(
        check(
            &state,
            state.settlements.get(id).unwrap(),
            origin,
            [1, 12, 1],
            None,
            &mut Default::default(),
            None,
        ),
        Err(Reason::PlantingProvenance)
    );
    super::super::super::forestry::native_tree_tests::grow(&mut state, root, 5);
    assert!(
        check(
            &state,
            state.settlements.get(id).unwrap(),
            origin,
            [1, 12, 1],
            None,
            &mut Default::default(),
            None,
        )
        .is_ok(),
        "an actually grown registered tree is clearable by its owner lot"
    );
}

/// The same survey as a founding site of a settlement whose territory lies far
/// away: a founding site is outside the territory (owner D27.4). The state's
/// own record moves, since the clearance reads the territory from it.
fn outside_territory(
    state: &mut TickState,
    id: SettlementId,
    origin: [i32; 3],
    size: [u8; 3],
) -> Result<Cost, Reason> {
    let original = state.settlements.get(id).unwrap().clone();
    let record = state.settlements.get_mut(id).unwrap();
    record.anchor = [origin[0] + 1_000, origin[1], origin[2]];
    record.radius = 8;
    let expedition = FoundingExpedition {
        destination: [
            origin[0] - 1,
            origin[1] + i32::from(size[1]) - 6,
            origin[2] - 1,
        ],
        household: String::new(),
    };
    let result = check(
        state,
        state.settlements.get(id).unwrap(),
        origin,
        size,
        Some(&expedition),
        &mut Default::default(),
        None,
    );
    *state.settlements.get_mut(id).unwrap() = original;
    result
}

#[test]
fn capacity_rejects_a_low_corner_and_a_shallow_fill_even_with_the_roof_inside() {
    let (mut state, id, _) = fixture();
    open_plan(&mut state);
    state.settlements.get_mut(id).unwrap().radius = 16;
    for y in 198..=200 {
        state.world.set_block(24, y, 8, state.registry.states.air);
    }
    state
        .world
        .set_block(24, 197, 8, state.registry.states.stone);
    state.world.fold_overlay();
    let town = state.settlements.get(id).unwrap();
    for (origin, size, roof, outside) in [
        ([21, 195, 8], [3, 6, 1], [23, 200, 8], [23, 195, 8]),
        ([24, 201, 8], [1, 1, 1], [24, 201, 8], [24, 200, 8]),
    ] {
        assert!(town.contains(origin) && town.contains(roof) && !town.contains(outside));
        assert_eq!(
            check(
                &state,
                town,
                origin,
                size,
                None,
                &mut Survey::default(),
                None
            ),
            Err(Reason::Territory)
        );
    }
}

/// The deep-fill allowance needs every fill cell inside the territory sphere: a
/// column whose floor is inside but whose lower fill cells are outside keeps the
/// four-block limit (review of a77b63253: radius 16, column 15 blocks out).
#[test]
fn a_deep_fill_crossing_the_territory_sphere_keeps_the_depth_limit() {
    let (mut state, id, _) = fixture();
    open_plan(&mut state);
    state.settlements.get_mut(id).unwrap().radius = 16;
    let anchor = state.settlements.get(id).unwrap().anchor;
    let (x, z) = (anchor[0] + 15, anchor[2]);
    let origin = [x, 200, z];
    let size = [1, 4, 1];
    let air = state.registry.states.air;
    let stone = state.registry.states.stone;
    for (depth, expected) in [(5, Ok(5)), (8, Err(Reason::HeightVariance))] {
        for y in 190..=200 {
            state.world.set_block(x, y, z, air);
        }
        state.world.set_block(x, 200 - depth, z, stone);
        state.world.fold_overlay();
        let record = state.settlements.get(id).unwrap();
        assert!(record.contains([x, 200, z]) && record.contains([x, 196, z]));
        assert!(!record.contains([x, 193, z]));
        assert_eq!(
            check(
                &state,
                record,
                origin,
                size,
                None,
                &mut Default::default(),
                None,
            )
            .map(|cost| cost.fill),
            expected,
            "a {depth}-block fill column at the sphere's edge"
        );
    }
}

/// Owner 2026-11-17: terrain shape is no reason to refuse a lot inside the
/// settlement; a founding site outside the territory keeps the fill-depth
/// retaining-wall limit and the bell-elevation band.
#[test]
fn terrain_shape_limits_hold_outside_the_territory_only() {
    let (mut state, id, _) = fixture();
    open_plan(&mut state);
    let origin = [6, 200, 6];
    let size = [1, 12, 1];
    let air = state.registry.states.air;
    let stone = state.registry.states.stone;
    // Inside the territory terrain is no refusal reason (owner D7/D45): the
    // builder fills as deep as its stands reach, and a shaft one column wide that
    // no ramp fits in is the one named refusal (`TerrainNoAccess`). Outside the
    // territory (a founding site) the band and the four-block foundation limit
    // hold.
    for (depth, inside, outside) in [
        (5, Ok(5), Reason::HeightVariance),
        (8, Ok(8), Reason::HeightVariance),
        (12, Ok(12), Reason::SurfaceUnavailable),
        (30, Err(Reason::TerrainNoAccess), Reason::SurfaceUnavailable),
        // Past the discovery window: inside it a pit with no end is no access.
        (
            130,
            Err(Reason::TerrainNoAccess),
            Reason::SurfaceUnavailable,
        ),
    ] {
        for y in 60..=200 {
            state.world.set_block(6, y, 6, air);
        }
        state.world.set_block(6, 200 - depth, 6, stone);
        state.world.fold_overlay();
        assert_eq!(
            check(
                &state,
                state.settlements.get(id).unwrap(),
                origin,
                size,
                None,
                &mut Default::default(),
                None,
            )
            .map(|cost| cost.fill),
            inside,
            "inside, a {depth}-block fill column"
        );
        assert_eq!(
            outside_territory(&mut state, id, origin, size),
            Err(outside),
            "outside, a {depth}-block fill column keeps its refusal"
        );
    }
}

/// Overlapping crowns are ambiguous only outside the territory: inside it the
/// foreign (player) tree is the village's property too (owner D27.4).
#[test]
fn native_overlapping_crowns_report_ambiguous_foliage_outside_the_territory() {
    for connected in [false, true] {
        let (mut state, id, _, witness) =
            super::super::super::forestry::native_tree_tests::overlapping(connected);
        let origin = [witness[0], 200, witness[2]];
        assert!(
            check(
                &state,
                state.settlements.get(id).unwrap(),
                origin,
                [1, 12, 1],
                None,
                &mut Default::default(),
                None,
            )
            .is_ok(),
            "inside, touching trunks: {connected}"
        );
        assert_eq!(
            outside_territory(&mut state, id, origin, [1, 12, 1]),
            Err(Reason::AmbiguousFoliage),
            "outside, touching trunks: {connected}"
        );
    }
}

#[test]
fn persistent_and_retained_player_foliage_report_protected_obstruction_outside_the_territory() {
    let (mut state, id, _, _, root, _) = super::super::super::forestry::tests::forest();
    state
        .settlements
        .get_mut(id)
        .unwrap()
        .planted_trees
        .insert(root);
    let at = [root[0] + 1, root[1] + 4, root[2]];
    let origin = [at[0], 200, at[2]];
    for retained in [false, true] {
        let leaf = crate::settlements::allocator::tests::block(
            &state,
            "minecraft:birch_leaves",
            &[("persistent", if retained { "false" } else { "true" })],
        );
        state.world.set_block(at[0], at[1], at[2], leaf);
        state.block_log = if retained {
            super::super::super::forestry::tests::player_history(&state, at, 0)
        } else {
            Default::default()
        };
        assert!(
            check(
                &state,
                state.settlements.get(id).unwrap(),
                origin,
                [1, 12, 1],
                None,
                &mut Default::default(),
                None,
            )
            .is_ok(),
            "inside, retained edit: {retained}"
        );
        assert_eq!(
            outside_territory(&mut state, id, origin, [1, 12, 1]),
            Err(Reason::ProtectedObstruction),
            "outside, retained edit: {retained}"
        );
    }
}

/// Owner D27.4: inside the territory a refused tree cell is never named after
/// player history or the persistent-leaf mark; a cell of the settlement's own
/// planted crown still names the planting. Outside, the history names it.
#[test]
fn a_refused_tree_cell_is_named_without_player_history_inside_the_territory() {
    let (mut state, id, _, _, root, _) = super::super::super::forestry::tests::forest();
    state
        .settlements
        .get_mut(id)
        .unwrap()
        .planted_trees
        .insert(root);
    let at = [root[0] + 1, root[1] + 4, root[2]];
    let leaf = crate::settlements::allocator::tests::block(
        &state,
        "minecraft:birch_leaves",
        &[("persistent", "true")],
    );
    state.world.set_block(at[0], at[1], at[2], leaf);
    state.block_log = super::super::super::forestry::tests::player_history(&state, at, 0);
    assert_eq!(
        tree_refusal(&state, at, false),
        Reason::ProtectedObstruction,
        "outside the territory the player's edit names the refusal"
    );
    assert_eq!(
        tree_refusal(&state, at, true),
        Reason::AmbiguousFoliage,
        "inside the territory the planted crown names it"
    );
}

#[test]
fn natural_zone_terrain_keeps_its_shape_without_a_building_setback() {
    use crate::settlements::buildings::{Building, BuildingId, BuildingKind};
    let (mut state, id, _) = fixture();
    open_plan(&mut state);
    let size = [3, 4, 3];
    let zone = |state: &mut TickState, kind, bounds: ScriptWorldBounds| {
        let zone_id = BuildingId((id.0 << 32) | 700);
        state.settlements.get_mut(id).unwrap().buildings.insert(
            zone_id,
            Building {
                id: zone_id,
                settlement: id,
                kind,
                level: 1,
                bounds,
                work_points: vec![[bounds.min[0], bounds.min[1] + 1, bounds.min[2]]],
                revision: 1,
                natural_zone: true,
            },
        );
    };
    let check_at = |state: &TickState, origin: [i32; 3], size: [u8; 3]| {
        check(
            state,
            state.settlements.get(id).unwrap(),
            origin,
            size,
            None,
            &mut Default::default(),
            None,
        )
        .map(|_| ())
    };
    let origin = [10, 201, 10];
    assert_eq!(
        check_at(&state, origin, size),
        Ok(()),
        "bare terrain admits the lot"
    );
    // A certified terrain zone one column away keeps only its own columns: its
    // one-block building setback is not a terrain rule.
    zone(
        &mut state,
        BuildingKind::LumberCamp,
        ScriptWorldBounds::new([6, 200, 8], [9, 206, 14]).unwrap(),
    );
    assert_eq!(
        check_at(&state, origin, size),
        Ok(()),
        "a natural zone does not reserve the neighbouring lot"
    );
    // A zone the house would stand in is still an overlap.
    state.settlements.get_mut(id).unwrap().buildings.clear();
    zone(
        &mut state,
        BuildingKind::Mine,
        ScriptWorldBounds::new([11, 200, 11], [12, 206, 12]).unwrap(),
    );
    assert_eq!(
        check_at(&state, origin, size),
        Err(Reason::BuildingBuffer),
        "a zone the house would stand in still refuses"
    );
    // A zone below the floor that the fill would cross still refuses: the
    // preparation volume reaches down to the discovered ground, not only the
    // authored footprint (review 1.1). The lot is raised, so two fill rows exist
    // below its floor, and the zone's top sits between the ground and the floor.
    state.settlements.get_mut(id).unwrap().buildings.clear();
    zone(
        &mut state,
        BuildingKind::Mine,
        ScriptWorldBounds::new([11, 195, 11], [12, 201, 12]).unwrap(),
    );
    assert_eq!(
        check_at(&state, [10, 203, 10], size),
        Err(Reason::BuildingBuffer),
        "the fill below the floor may not cross a mine's zone"
    );
}

/// Review wave2-8 minor 2: a grove-sized natural zone at the bell must not
/// starve the lot search. A natural zone keeps only its own columns, so the
/// planner still has a legal lot beside it; `villager::lumber::base_protected`
/// keeps shielding the grove from every camp but its own (decision: a natural
/// zone is a certified worksite, not terrain, so the owner's "terrain inside
/// the settlement never refuses a lot" rule does not turn its columns into
/// buildable ground).
#[test]
fn a_grove_sized_natural_zone_keeps_a_lot_beside_it() {
    use crate::settlements::buildings::{Building, BuildingId, BuildingKind};
    let (mut state, id, _) = fixture();
    open_plan(&mut state);
    let size = [3, 4, 3];
    // The gate's own certified grove shape, 12x7x13, beside the bell.
    let grove = ScriptWorldBounds::new([4, 200, 3], [15, 206, 15]).unwrap();
    let zone_id = BuildingId((id.0 << 32) | 702);
    state.settlements.get_mut(id).unwrap().buildings.insert(
        zone_id,
        Building {
            id: zone_id,
            settlement: id,
            kind: BuildingKind::LumberCamp,
            level: 1,
            bounds: grove,
            work_points: vec![[grove.min[0], grove.min[1] + 1, grove.min[2]]],
            revision: 1,
            natural_zone: true,
        },
    );
    let check_at = |state: &TickState, origin: [i32; 3]| {
        check(
            state,
            state.settlements.get(id).unwrap(),
            origin,
            size,
            None,
            &mut Default::default(),
            None,
        )
        .map(|_| ())
    };
    assert_eq!(
        check_at(&state, [10, 201, 10]),
        Err(Reason::BuildingBuffer),
        "a lot inside the grove is still a zone overlap"
    );
    assert_eq!(
        check_at(&state, [0, 201, 10]),
        Ok(()),
        "a lot beside the grove is admitted: a grove at the bell does not starve the lot search"
    );
}
