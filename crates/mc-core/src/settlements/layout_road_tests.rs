use super::*;
use crate::settlements::construction::preparation::terrain;
use crate::settlements::forestry::tests::player_history;

fn approach(state: &TickState, id: SettlementId) -> Option<Work> {
    Network::walk(state, state.settlements.get(id).unwrap()).graded_work(false, |_| true)
}

fn step(state: &mut TickState, height: i32) {
    let (air, stone) = (state.registry.states.air, state.registry.states.stone);
    for x in 6..=10 {
        for z in 17..32 {
            for y in height.min(200)..=height.max(200) {
                state
                    .world
                    .set_block(x, y, z, if y <= height { stone } else { air });
            }
        }
    }
    state.world.fold_overlay();
}

#[test]
fn paid_stairs_face_uphill_and_the_loaded_street_walks_both_ways() {
    for (height, facing) in [(202, "south"), (198, "north")] {
        let (mut state, id, _) = fixture();
        open_plan(&mut state);
        step(&mut state, height);
        certified_house(&mut state, id);
        let before = Network::walk(&state, state.settlements.get(id).unwrap());
        assert!(!before.index.contains_key(&(8, 25)));
        let work = approach(&state, id).expect("a two-block ledge has a local grade");
        let mut stairs = HashSet::new();
        for cell in &work.cells {
            let [x, y, z] = cell.at;
            assert!(
                (7..=9).contains(&x) && (15..=18).contains(&z),
                "{:?}",
                cell.at
            );
            assert_eq!(
                state.world.block_at(x, y, z),
                Some(state.registry.states.air)
            );
            assert_eq!(cell.quantity, 1);
            let definition = state
                .registry
                .blocks
                .by_id(mc_world::BlockStateId(cell.state))
                .unwrap();
            assert_eq!(cell.resource.as_deref(), Some(definition.block.id.as_str()));
            if definition.block.id.path() == "cobblestone_stairs" {
                assert!(
                    definition
                        .properties
                        .iter()
                        .any(|(k, v)| k == "facing" && v == facing)
                );
                stairs.insert((x, z));
            } else {
                assert_eq!(definition.block.id.path(), "cobblestone");
            }
            state.world.set_block(x, y, z, cell.state);
        }
        state.world.fold_overlay();
        assert_eq!(stairs.len(), 6, "two steps across a three-wide road");
        let paved = runs(&state, id, PAVED);
        for &(x, z) in &stairs {
            assert!(covers(&paved, x, z), "completed stair at {x},{z} not shown");
        }
        let after = Network::walk(&state, state.settlements.get(id).unwrap());
        for x in 7..=9 {
            let mut previous = [x, 200, 13];
            for z in 14..=25 {
                let at = after.cells[after.index[&(x, z)]];
                assert!(previous[1].abs_diff(at[1]) <= 1);
                assert!(
                    perimeter::step(&state, previous, at),
                    "{previous:?} -> {at:?}"
                );
                previous = at;
            }
            assert_eq!(previous[1], height);
        }
        assert!(
            approach(&state, id).is_none(),
            "a finished flight is not billed again"
        );
    }
}

#[test]
fn a_cliff_or_a_flood_across_both_shoulders_creates_no_road_island() {
    let (mut state, id, _) = fixture();
    open_plan(&mut state);
    certified_house(&mut state, id);
    step(&mut state, 206);
    assert!(approach(&state, id).is_none());
    assert!(runs(&state, id, ROAD).is_empty());
    let (mut state, id, _) = fixture();
    open_plan(&mut state);
    certified_house(&mut state, id);
    let water = block(&state, "minecraft:water", &[]);
    for x in 6..=10 {
        state.world.set_block(x, 200, 17, water);
    }
    state.world.fold_overlay();
    assert!(approach(&state, id).is_none());
    assert!(runs(&state, id, ROAD).is_empty());
    // Only the west shoulder reopens. The detour must surface that actual
    // shoulder instead of paving two unrelated stretches beside the water.
    state
        .world
        .set_block(6, 200, 17, state.registry.states.dirt);
    state.world.fold_overlay();
    let detour = approach(&state, id).expect("dry bypass");
    assert_eq!(detour.cells.len(), 1);
    assert_eq!(detour.cells[0].at, [6, 200, 17]);
    assert_eq!(Some(detour.cells[0].state), paved_state(&state));
    assert_eq!(detour.cells[0].quantity, 0);
}

#[test]
fn isolated_plaza_ledge_is_not_an_independent_source_of_access() {
    let (mut state, id, _) = fixture();
    open_plan(&mut state);
    let stone = state.registry.states.stone;
    for y in 201..=204 {
        state.world.set_block(8, y, 11, stone);
    }
    state.world.fold_overlay();
    let record = state.settlements.get(id).unwrap();
    let network = Network::walk(&state, record);
    assert!(!network.index.contains_key(&(8, 11)));
    assert!(
        network.index.contains_key(&(8, 12)),
        "the shoulder still leads around it"
    );
}

#[test]
fn one_high_soil_ridge_is_cut_only_on_safe_ground() {
    let (mut state, id, _) = fixture();
    open_plan(&mut state);
    certified_house(&mut state, id);
    for x in 6..=10 {
        state
            .world
            .set_block(x, 201, 17, state.registry.states.dirt);
    }
    state.world.fold_overlay();
    state.block_log = player_history(&state, [9, 201, 17], 0);
    let work = approach(&state, id).expect("a one-row soil cut, not an artificial hill");
    assert!(work.cells.iter().any(|cell| cell.at == [8, 201, 17]));
    for cell in &work.cells {
        assert_ne!(
            cell.at,
            [9, 201, 17],
            "the player's shoulder is left intact"
        );
        assert_eq!(cell.state, state.registry.states.air);
        assert_eq!(cell.portion, executor::PortionKind::Terrain);
        assert_eq!(cell.quantity, 0);
    }
}

#[test]
fn paving_leaves_certified_foreign_columns_chests_and_player_soil_alone() {
    let (mut state, id, _) = fixture();
    open_plan(&mut state);
    let other = state
        .settlements
        .create(
            &mut state.settlement_sequence,
            "neighbour".into(),
            "neighbour".into(),
            [200, 201, 8],
            48,
        )
        .unwrap();
    certified_house(&mut state, other);
    let house = state
        .settlements
        .get_mut(other)
        .unwrap()
        .buildings
        .values_mut()
        .next()
        .unwrap();
    house.bounds = ScriptWorldBounds::new([7, 200, 14], [7, 204, 15]).unwrap();
    let chest = block(&state, "minecraft:chest", &[]);
    for x in 7..=9 {
        for z in 14..=16 {
            state.world.set_block(x, 200, z, state.registry.states.dirt);
        }
    }
    state.world.set_block(8, 201, 15, chest);
    state.block_entities.insert(
        (8, 201, 15),
        crate::tick::BlockEntityState {
            slots: vec![mc_data::ItemStack::EMPTY; 27],
            furnace: None,
        },
    );
    state.world.fold_overlay();
    state.block_log = player_history(&state, [9, 200, 15], 0);
    let record = state.settlements.get(id).unwrap();
    let mut network = Network::walk(&state, record);
    let work = network
        .road_work(&tile(ANCHOR, 8, 15).unwrap())
        .expect("the rest stays usable");
    let paid: HashSet<_> = work.cells.iter().map(|c| c.at).collect();
    assert!(paid.contains(&[8, 200, 16]));
    for protected in [
        [7, 200, 14],
        [7, 200, 15],
        [8, 200, 15],
        [8, 201, 15],
        [9, 200, 15],
    ] {
        assert!(!paid.contains(&protected), "{protected:?}");
    }
}

#[test]
fn gate_road_stops_on_a_level_paid_landing_before_the_wall_line() {
    let (mut state, id, _) = fixture();
    open_plan(&mut state);
    // Move the anchor to bring the entire east approach into the fixture.
    let anchor = [-1, 201, 8];
    state.settlements.get_mut(id).unwrap().anchor = anchor;
    let x = anchor[0] + RING;
    for y in 201..=202 {
        state
            .world
            .set_block(x + 1, y, 8, state.registry.states.stone);
    }
    state.world.fold_overlay();
    let record = state.settlements.get(id).unwrap();
    let mut network = Network::walk(&state, record);
    assert!(network.graded_work(false, |_| true).is_none());
    let work = network
        .graded_work(true, |_| true)
        .expect("approach to an elevated outer bank");
    assert!(
        work.cells
            .iter()
            .all(|c| c.at[0] < x && c.resource.is_some())
    );
    assert!(
        work.cells
            .iter()
            .any(|c| c.at == [x - 1, 202, 8] && c.state == state.registry.states.cobblestone)
    );
    for cell in work.cells {
        state
            .world
            .set_block(cell.at[0], cell.at[1], cell.at[2], cell.state);
    }
    state.world.fold_overlay();
    let record = state.settlements.get(id).unwrap();
    let network = Network::build(&state, record, Walk::Interior, None);
    let landing = network.cells[network.index[&(x - 1, 8)]];
    assert_eq!(landing[1], 202);
    assert!(terrain::standing(&state, [x - 1, 203, 8]).is_some());
    assert_eq!(
        state.world.block_at(x, 201, 8),
        Some(state.registry.states.air)
    );
}

/// A settled street crossing a natural one-block-per-column hillside is
/// regraded into a continuous, three-wide staircase. No reached soil column
/// is left as an unsupported grass step, every stair is paid for, and the
/// finished walk passes in both directions.
#[test]
fn a_hillside_street_is_regraded_into_a_walkable_stair_flight() {
    let (mut state, id, _) = fixture();
    open_plan(&mut state);
    let grass = block(&state, "minecraft:grass_block", &[]);
    let dirt = block(&state, "minecraft:dirt", &[]);
    for x in 7..=9 {
        for z in 10..=25 {
            let top = if z < 13 { 200 } else { 200 + (z - 12) };
            for y in 200..=top {
                state
                    .world
                    .set_block(x, y, z, if y == top { grass } else { dirt });
            }
        }
    }
    state.world.fold_overlay();
    certified_house(&mut state, id);
    let before = Network::walk(&state, state.settlements.get(id).unwrap());
    assert!(
        before.index.contains_key(&(8, 25)),
        "the natural slope is reachable before grading"
    );
    let mut paid_stairs = 0;
    for _ in 0..32 {
        let Some(work) = approach(&state, id) else {
            break;
        };
        assert!(!work.cells.is_empty());
        for cell in &work.cells {
            let name = state
                .registry
                .blocks
                .by_id(mc_world::BlockStateId(cell.state))
                .unwrap()
                .block
                .id
                .path()
                .to_owned();
            if name == "cobblestone_stairs" {
                paid_stairs += 1;
                assert_eq!(cell.quantity, 1);
                assert_eq!(
                    cell.resource.as_deref(),
                    Some("minecraft:cobblestone_stairs")
                );
            }
        }
        for cell in &work.cells {
            state
                .world
                .set_block(cell.at[0], cell.at[1], cell.at[2], cell.state);
        }
        state.world.fold_overlay();
    }
    assert!(paid_stairs > 0, "the slope owes paid stairs");
    let after = Network::walk(&state, state.settlements.get(id).unwrap());
    for x in 7..=9 {
        for z in 10..=25 {
            assert!(
                after.index.contains_key(&(x, z)),
                "graded street column ({x}, {z}) is reached"
            );
        }
    }
    for x in 7..=9 {
        for z in 13..=24 {
            let at = after.cells[after.index[&(x, z)]];
            let block = state.world.block_at(at[0], at[1], at[2]).unwrap();
            let name = state
                .registry
                .blocks
                .by_id(mc_world::BlockStateId(block))
                .unwrap()
                .block
                .id
                .path();
            assert_eq!(
                name, "cobblestone_stairs",
                "the rising column ({x}, {z}) carries a paid stair"
            );
        }
        for z in 10..25 {
            let a = after.cells[after.index[&(x, z)]];
            let b = after.cells[after.index[&(x, z + 1)]];
            assert!(
                perimeter::step(&state, a, b) && perimeter::step(&state, b, a),
                "street ({x}, {z}) <-> ({x}, {}) walks both ways",
                z + 1
            );
        }
    }
    assert!(
        approach(&state, id).is_none(),
        "the finished stair flight is not billed again"
    );
}

#[test]
fn a_terraced_hillside_street_replaces_soil_rises_with_paid_stairs() {
    let (mut state, id, _) = fixture();
    open_plan(&mut state);
    let grass = block(&state, "minecraft:grass_block", &[]);
    let dirt = block(&state, "minecraft:dirt", &[]);
    for x in 7..=9 {
        for z in 10..=25 {
            let top = if z < 13 { 200 } else { 200 + (z - 11) / 2 };
            for y in 200..=top {
                state
                    .world
                    .set_block(x, y, z, if y == top { grass } else { dirt });
            }
        }
    }
    state.world.fold_overlay();
    certified_house(&mut state, id);
    let mut paid_stairs = 0;
    let mut soil_replaced = 0;
    for _ in 0..32 {
        let Some(work) = approach(&state, id) else {
            break;
        };
        assert!(!work.cells.is_empty());
        for cell in &work.cells {
            let old = state.world.block_at(cell.at[0], cell.at[1], cell.at[2]);
            let name = state
                .registry
                .blocks
                .by_id(mc_world::BlockStateId(cell.state))
                .unwrap()
                .block
                .id
                .path()
                .to_owned();
            if name == "cobblestone_stairs" {
                paid_stairs += 1;
                assert_eq!(cell.quantity, 1);
                assert_eq!(
                    cell.resource.as_deref(),
                    Some("minecraft:cobblestone_stairs")
                );
                if old == Some(grass) || old == Some(dirt) {
                    soil_replaced += 1;
                }
            }
        }
        for cell in &work.cells {
            state
                .world
                .set_block(cell.at[0], cell.at[1], cell.at[2], cell.state);
        }
        state.world.fold_overlay();
    }
    assert!(paid_stairs > 0, "the terraced hill owes paid stairs");
    assert!(
        soil_replaced > 0,
        "a natural soil rise is stepped rather than left as a raw block"
    );
    let after = Network::walk(&state, state.settlements.get(id).unwrap());
    for x in 7..=9 {
        for z in 10..=25 {
            assert!(
                after.index.contains_key(&(x, z)),
                "graded terraced street column ({x}, {z}) is reached"
            );
        }
        for z in 10..25 {
            let a = after.cells[after.index[&(x, z)]];
            let b = after.cells[after.index[&(x, z + 1)]];
            assert!(
                perimeter::step(&state, a, b) && perimeter::step(&state, b, a),
                "terraced street ({x}, {z}) <-> ({x}, {}) walks both ways",
                z + 1
            );
        }
    }
    assert!(
        approach(&state, id).is_none(),
        "the finished terraced flight is not billed again"
    );
}
