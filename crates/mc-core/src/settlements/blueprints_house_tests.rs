//! Compatibility fixtures are authored cell images, not current JSON with its
//! diffs reversed. The old levels used the same geometry for both cultures.
use super::*;
use crate::boundary::BlockPos;
use crate::plugin_structures::settlement_builds as executor;
use crate::settlements::construction::tests::{
    attempt, complete, fixture, fund_at, upgrade_started,
};
use crate::settlements::{SettlementId, allocator, buildings, construction, persistence};
use crate::tick::{TickState, navigation};

const OLD_LEVELS: [&str; 3] = [
    "ccccccc cpppppc cpppppc cpppppc cpppppc cpppppc ccccccc
LcccccL cBC..Fc cb...Tc c.wfe.c c.....c c.....c LccDccL
LpfpfpL p.....p p.....p f..P..f p.....p p.....p LfpdpfL
LpppppL p..S..p p.....p p.....p p.....p p..N..p LpppppL
LXXXXXL ZpppppZ ZpppppZ ZpppppZ ZpppppZ ZpppppZ LXXXXXL
sssssss p.....p p.....p p..t..p p.....p p.....p nnnnnnn
....... sssssss p.....p f.....f p.....p nnnnnnn .......
....... ....... sssssss p.....p nnnnnnn ....... .......
....... ....... ....... ppppppp ....... ....... .......",
    "ccccccccccc cpppppcpppc cpppppcpppc cpppppcpppc cpppppcpppc cpppppcpppc ccccccccccc
LcccccLcccL cBC..Fc.CBc cb...Tc..bc c.wfe....Kc c.....c...c c.....c...c LccDccLcccL
LpfpfcLpfpL p.....p...p p.....p...p f..P......f p.....p...p p.....p...p LfpdpfLpfpL
LppppcLpppL p..S..p...p p.....p...p p.....p...p p.....p...p p..N..p.N.p LpppppLpppL
LXXXXcLXXXL ZpppppZpppZ ZpppppZpppZ ZpppppZpppZ ZpppppZpppZ ZpppppZpppZ LXXXXXLXXXL
ssssscsssss p.........p p.........p p..t......p p.........p p.........p nnnnnnnnnnn
.....c..... sssssssssss p.........p f.........f p.........p nnnnnnnnnnn ...........
.....c..... ........... sssssssssss p.........p nnnnnnnnnnn ........... ...........
.....k..... ........... ........... ppppppppppp ........... ........... ...........",
    "ccccccccccc cpppppcpppc cpppppcpppc cpppppcpppc cpppppcpppc cpppppcpppc ccccccccccc ...c.......
LcccccLcccL cBC..Fc.CBc cb...Tc..bc c.wfe....Kc c.....cl.Bc c.....c..bc LccDccLcccL ........nn.
LpfpfcLpfpL p.....p...p p.....p...p f..P......f p.....pl..p p.....p...p LfpdpfLpfpL h.h.h.hh.h.
LppppcLpppL p..S..p...p p.....p...p p.....p...p p.....pl..p p..N..p.N.p LpppppLpppL q.S.S.q...q
LXXXXcLXXXL ZpppppZpppZ ZpppppZpppZ ZpppppZpppZ ZpppppZlppZ ZpppppZpppZ LXXXXXLXXXL XXXXXXXXXXX
ssssscsssss pKK......Cp L.........L f..t......f f.........f L.........L p.........p nnLfLnnnnnn
.....c..... sssssssssss L.........L f.........f f.........f L.........L nne.wnnnnnn ..efw......
.....c..... ........... sssssssssss Z.........Z Z.........Z nnnpnnnnnnn ...p....... ...p.......
.....k..... ........... ........... sssssssssss nnnnnnnnnnn ........... ........... ...........",
];

fn old_house(registry: &CoreRegistry, name: &str) -> Blueprint {
    let choose = |oak, spanish| if name == "house" { oak } else { spanish };
    let palette = [
        ('B', "white_bed[facing=north,part=head]"),
        ('C', "chest[facing=south]"),
        ('D', "oak_door[facing=north,half=lower]"),
        ('F', "furnace[facing=south]"),
        ('K', "barrel[facing=up]"),
        ('L', choose("oak_log[axis=y]", "calcite")),
        ('N', "wall_torch[facing=north]"),
        ('P', "oak_pressure_plate"),
        ('S', "wall_torch[facing=south]"),
        ('T', "crafting_table"),
        ('X', choose("oak_log[axis=x]", "calcite")),
        ('Z', choose("oak_log[axis=z]", "calcite")),
        ('b', "white_bed[facing=north,part=foot]"),
        ('c', choose("cobblestone", "calcite")),
        ('d', "oak_door[facing=north,half=upper]"),
        ('e', "oak_stairs[facing=east,half=bottom]"),
        ('f', "oak_fence"),
        ('h', "oak_trapdoor[facing=south,half=bottom,open=true]"),
        ('k', choose("cobblestone_wall", "stone_brick_wall")),
        ('l', "ladder[facing=east]"),
        (
            'n',
            choose(
                "oak_stairs[facing=north,half=bottom]",
                "red_sandstone_stairs[facing=north,half=bottom]",
            ),
        ),
        ('p', choose("oak_planks", "terracotta")),
        (
            'q',
            choose(
                "oak_stairs[facing=north,half=top]",
                "red_sandstone_stairs[facing=north,half=top]",
            ),
        ),
        (
            's',
            choose(
                "oak_stairs[facing=south,half=bottom]",
                "red_sandstone_stairs[facing=south,half=bottom]",
            ),
        ),
        ('t', "torch"),
        ('w', "oak_stairs[facing=west,half=bottom]"),
    ]
    .into_iter()
    .map(|(key, state)| (key, state.to_owned()))
    .collect();
    let levels = OLD_LEVELS
        .iter()
        .zip([7, 11, 11])
        .map(|(image, width)| RawLevel {
            cert: [width, 5, 7],
            entrance: [3, 1, 6],
            layers: image
                .lines()
                .map(|layer| layer.split_ascii_whitespace().map(str::to_owned).collect())
                .collect(),
        })
        .collect();
    load_blueprint(
        registry,
        RawBlueprint {
            id: name.into(),
            kind: "house".into(),
            palette,
            levels,
        },
    )
    .unwrap()
}

// An order funded before the redesign must still be fundable. An upgrade
// must not start clearing a new part of an occupied lot, or skip an old
// roof cell just because the new starter already has its own dormer there.
#[test]
fn existing_house_orders_keep_their_bills_and_upgrade_work_sites() {
    let state = allocator::tests::test_state();
    for name in ["house", "spanish_house"] {
        let old = old_house(&state.registry, name);
        let new = get(&state.registry, name).unwrap();
        for (index, previous) in old.levels.iter().enumerate() {
            let current = &new.levels[index];
            assert_eq!(
                current.materials, previous.materials,
                "{name} index {index}"
            );
            for turn in Rotation::ALL {
                assert_eq!(new.footprint(turn), old.footprint(turn));
                let (a, b) = (previous.rotated(turn), current.rotated(turn));
                assert_eq!(a.bounds([0; 3]), b.bounds([0; 3]));
                assert_eq!(a.entrance, b.entrance);
                if index != 0 {
                    assert_eq!(a.removals, b.removals);
                    let sites = |r: &RotatedLevel| {
                        r.blocks
                            .iter()
                            .map(|cell| cell.0)
                            .collect::<std::collections::BTreeSet<_>>()
                    };
                    assert_eq!(sites(a), sites(b), "{name} index {index} {turn:?}");
                }
            }
        }
    }
}

const ORIGIN: [i32; 3] = [3, 200, 3];

fn check_rooms(state: &TickState, turn: Rotation, level: u8, spanish: bool, fresh: bool) {
    let pos = |[x, y, z]: [i32; 3]| {
        let (x, z) = rotate_xz(turn.index(), x, z, 11, 8);
        BlockPos {
            x: ORIGIN[0] + x,
            y: ORIGIN[1] + y,
            z: ORIGIN[2] + z,
        }
    };
    let block = |at| {
        let BlockPos { x, y, z } = pos(at);
        BlockStateId(state.world.block_at(x, y, z).unwrap())
    };
    let path = |at| path_of(&state.registry, block(at));
    let walk = |at| {
        assert!(
            navigation::standing_for_route(&state.world, &state.registry, pos(at), 0.3, 1.95, true)
                .is_some(),
            "L{level} {turn:?} blocked at {at:?}"
        );
    };
    // From the street through the door, around the table to bed, chest and stove.
    for cell in [
        [3, 1, 7],
        [3, 1, 6],
        [3, 1, 5],
        [2, 1, 5],
        [1, 1, 5],
        [1, 1, 4],
        [2, 1, 2],
        [3, 1, 2],
        [4, 1, 2],
        [4, 1, 1],
        [4, 1, 5],
        [5, 1, 5],
        [5, 1, 4],
        [5, 1, 3],
    ] {
        walk(cell);
    }
    // The new table and seats occupy x=1..3. Old orders retain x=2..4.
    // Check the actual aisle between the entry and the kitchen in both layouts.
    if fresh {
        walk([4, 1, 4]);
        walk([4, 1, 3]);
    } else {
        walk([1, 1, 3]);
    }
    assert_eq!(path([1, 1, 2]), "white_bed");
    let table = if fresh { 2 } else { 3 };
    for at in [[table - 1, 1, 3], [table + 1, 1, 3]] {
        assert_eq!(path(at), "oak_stairs", "roof tiles must not replace seats");
    }
    assert_eq!(path([table, 2, 3]), "oak_pressure_plate");
    assert_eq!(path([5, 1, 2]), "crafting_table");
    assert_eq!(path([5, 1, 1]), "furnace");
    let chest = |[x, y, z]: [i32; 3]| {
        assert_eq!(path([x, y, z]), "chest");
        let above = state.registry.blocks.by_id(block([x, y + 1, z])).unwrap();
        assert!(
            !crate::redstone::conducts(above),
            "blocked lid at {x},{y},{z}"
        );
    };
    chest([2, 1, 1]);
    let tile = if spanish {
        "red_sandstone_stairs"
    } else {
        "oak_stairs"
    };
    if fresh {
        // Street-facing grille, lit from the attic, one block further out at L3.
        let z = if level < 3 { 6 } else { 7 };
        assert_eq!(path([3, 5, 5]), "torch");
        assert_eq!(path([3, 5, z]), "oak_fence");
        for x in [2, 4] {
            assert_eq!(path([x, 6, z]), tile);
        }
    }
    if !fresh {
        assert_eq!(
            path([3, 5, 3]),
            "torch",
            "an old attic must retain its lamp"
        );
    }
    if level >= 2 {
        for at in [
            [6, 1, 3],
            [7, 1, 3],
            [8, 1, 3],
            [8, 1, 2],
            [8, 1, 4],
            [8, 1, 5],
        ] {
            walk(at);
        }
        chest([8, 1, 1]);
        assert_eq!(path([9, 1, 3]), "barrel");
    }
    if level == 3 {
        for y in 1..=4 {
            assert_eq!(path([7, y, 4]), "ladder");
            assert!(full_block(&state.registry, block([6, y, 4])));
        }
        for y in 5..=6 {
            assert_eq!(path([7, y, 4]), "air");
        }
        for x in 1..=9 {
            walk([x, 5, 3]);
        }
        for at in [[8, 5, 4], [1, 5, 2], [2, 5, 2], [9, 5, 2]] {
            walk(at);
        }
        chest([9, 5, 1]);
        for x in [2, 4] {
            assert_eq!(path([x, 3, 7]), "wall_torch");
            assert_eq!(path([x, 6, 6]), tile);
            assert_eq!(path([x, 6, 7]), tile);
        }
    }
}

#[test]
fn street_gable_and_loft_work_in_all_turns_including_old_house_extensions() {
    let mut state = allocator::tests::test_state();
    for name in ["house", "spanish_house"] {
        let old = old_house(&state.registry, name);
        let new = get(&state.registry, name).unwrap();
        for turn in Rotation::ALL {
            for previous_levels in 0..=2 {
                tests::clear_site(&mut state);
                for n in 1..=3 {
                    let house = if n <= previous_levels { &old } else { new };
                    let level = house.level(n).unwrap().rotated(turn);
                    for &offset in &level.removals {
                        let [x, y, z] = level.world(ORIGIN, offset);
                        state.world.set_block(x, y, z, state.registry.states.air);
                    }
                    for &(offset, block) in &level.blocks {
                        let [x, y, z] = level.world(ORIGIN, offset);
                        state.world.set_block(x, y, z, block.0);
                    }
                    state.world.fold_overlay();
                    buildings::inspect(&state, BuildingKind::House, n, level.bounds(ORIGIN))
                        .unwrap();
                    check_rooms(
                        &state,
                        turn,
                        n,
                        name == "spanish_house",
                        previous_levels == 0,
                    );
                }
            }
        }
    }
}

// Feed the executor an already-admitted, flat-site manifest from the old
// catalog. Only new work after the restart goes through the current planner.
fn begin_old_level(state: &mut TickState, id: SettlementId, old: &Blueprint, n: u8) -> String {
    let level = old.level(n).unwrap().rotated(Rotation(0));
    let mut cells = Vec::with_capacity(level.removals.len() + level.blocks.len());
    for &offset in &level.removals {
        cells.push(executor::PlannedCell {
            portion: executor::PortionKind::Cut,
            at: level.world(ORIGIN, offset),
            state: state.registry.states.air,
            resource: None,
            quantity: 0,
        });
    }
    for &(offset, block) in &level.blocks {
        let (resource, quantity) = material_for(&state.registry, block)
            .map(|(item, count)| {
                (
                    Some(state.registry.items.name_of(item).unwrap().to_string()),
                    count,
                )
            })
            .unwrap_or_default();
        cells.push(executor::PlannedCell {
            portion: executor::PortionKind::Build,
            at: level.world(ORIGIN, offset),
            state: block.0,
            resource,
            quantity,
        });
    }
    let project = construction::Project {
        settlement: id,
        blueprint: old.id.clone(),
        level: n,
        origin: ORIGIN,
        rotation: 0,
        building: state
            .settlements
            .get(id)
            .unwrap()
            .buildings
            .keys()
            .next()
            .copied(),
        structure: String::new(),
        ordered: true,
        builder: None,
        order_seq: None,
    };
    let bounds = ScriptWorldBounds::new(ORIGIN, [13, 208, 10]).unwrap();
    assert!(construction::begin_cells(state, project, bounds, cells));
    state.settlements.get(id).unwrap().projects[0]
        .structure
        .clone()
}

fn check_debits(state: &TickState, id: SettlementId, handle: &str, planned: &BlueprintLevel) {
    let receipt = executor::status(state, id, handle).unwrap();
    assert_eq!(receipt.state, mc_script::ScriptStructureState::Committed);
    assert!(receipt.remaining.is_empty());
    assert_eq!(receipt.consumed.len(), planned.materials.len());
    for &(item, count) in &planned.materials {
        let name = state.registry.items.name_of(item).unwrap().as_str();
        let debit = receipt
            .consumed
            .iter()
            .find(|line| line.resource == name)
            .unwrap();
        assert_eq!(debit.quantity, u64::from(count), "{name} on {handle}");
    }
}

fn restore_house(
    state: &TickState,
    id: SettlementId,
    builder: crate::entities::EntitySlot,
) -> (TickState, crate::entities::EntitySlot) {
    let rows = persistence::checkpoint_rows(state, state.tick).unwrap();
    let (mut resumed, restored_id, worker) = fixture();
    assert_eq!(restored_id, id);
    resumed.registry = state.registry.clone();
    resumed.settlements = crate::settlements::Registry::default();
    persistence::hydrate_checkpoint_dimension(
        &mut resumed,
        &rows,
        &crate::journal::Replay::default(),
        state.tick,
    )
    .unwrap();
    for (key, value) in state.plugins.domain_entries("@native-structures") {
        resumed
            .plugins
            .set_domain("@native-structures", key, value.clone());
    }
    resumed.entities.row_mut(worker).villager = state.entities.row(builder).villager.clone();
    crate::settlements::rebuild_counts(&mut resumed);
    for (pos, block) in &state.plugin_block_writes {
        resumed.world.set_block(pos.x, pos.y, pos.z, *block);
    }
    resumed.world.fold_overlay();
    for (&at, entity) in state.block_entities.iter() {
        resumed.block_entities.insert(at, entity.clone());
    }
    (resumed, worker)
}

#[test]
fn funded_new_house_keeps_its_chest_through_both_upgrades() {
    use crate::settlements::construction::tests::start;

    let (mut state, id, builder) = fixture();
    state.registry = std::sync::Arc::new(crate::tick_tests::full_registry());
    let name = "house";
    let stock = (1, 201, 1);
    start(&mut state, id, name, 1, None);
    let first = state.settlements.get(id).unwrap().projects[0]
        .structure
        .clone();
    fund_at(&mut state, stock, name, 1);
    complete(&mut state, id, builder);
    let house = get(&state.registry, name).unwrap();
    check_debits(&state, id, &first, &house.levels[0]);
    let lot = *state
        .settlements
        .get(id)
        .unwrap()
        .buildings
        .keys()
        .next()
        .unwrap();
    let chest = (5, 201, 4);
    let cargo = mc_data::ItemStack::new(
        state
            .registry
            .items
            .id_of(&Identifier::parse("minecraft:potato").unwrap())
            .unwrap(),
        7,
    );
    state.block_entities.get_mut(&chest).unwrap().slots[0] = cargo.clone();
    for level in [2, 3] {
        fund_at(&mut state, stock, name, level);
        upgrade_started(&mut state, id, lot);
        let order = state.settlements.get(id).unwrap().projects[0]
            .structure
            .clone();
        complete(&mut state, id, builder);
        check_debits(&state, id, &order, house.level(level).unwrap());
        assert_eq!(
            state.settlements.get(id).unwrap().buildings[&lot].level,
            level
        );
        assert_eq!(state.block_entities[&chest].slots[0], cargo);
        check_rooms(&state, Rotation(0), level, false, true);
    }
}

#[test]
fn paid_old_extension_resumes_then_upgrades_around_filled_storage() {
    let registry = std::sync::Arc::new(
        CoreRegistry::load(Some(
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/vanilla"),
        ))
        .unwrap(),
    );
    let potato = registry
        .items
        .id_of(&Identifier::parse("minecraft:potato").unwrap())
        .unwrap();
    let stock = (1, 201, 1);
    let chest = (5, 201, 4);
    let furnace = (8, 201, 4);
    let second_chest = (11, 201, 4);
    let barrel = (12, 201, 6);
    for name in ["house", "spanish_house"] {
        let (mut state, id, builder) = fixture();
        state.registry = registry.clone();
        let old = old_house(&registry, name);
        fund_at(&mut state, stock, name, 1);
        let first = begin_old_level(&mut state, id, &old, 1);
        complete(&mut state, id, builder);
        check_debits(&state, id, &first, &old.levels[0]);
        let building = *state
            .settlements
            .get(id)
            .unwrap()
            .buildings
            .keys()
            .next()
            .unwrap();
        for at in [chest, furnace] {
            state.block_entities.get_mut(&at).unwrap().slots[0] =
                mc_data::ItemStack::new(potato, 7);
        }
        fund_at(&mut state, stock, name, 2);
        let second = begin_old_level(&mut state, id, &old, 2);
        for _ in 0..128 {
            attempt(&mut state, id, builder);
            if !executor::status(&state, id, &second)
                .unwrap()
                .consumed
                .is_empty()
            {
                break;
            }
        }
        let paid = executor::status(&state, id, &second).unwrap();
        assert!(!paid.consumed.is_empty() && !paid.remaining.is_empty());
        let (mut resumed, worker) = restore_house(&state, id, builder);
        assert_eq!(executor::status(&resumed, id, &second).unwrap(), paid);
        complete(&mut resumed, id, worker);
        check_debits(&resumed, id, &second, &old.levels[1]);
        for at in [second_chest, barrel] {
            resumed.block_entities.get_mut(&at).unwrap().slots[0] =
                mc_data::ItemStack::new(potato, 7);
        }
        fund_at(&mut resumed, stock, name, 3);
        upgrade_started(&mut resumed, id, building);
        let third = resumed.settlements.get(id).unwrap().projects[0]
            .structure
            .clone();
        complete(&mut resumed, id, worker);
        check_debits(&resumed, id, &third, &old.levels[2]);
        assert_eq!(
            resumed.settlements.get(id).unwrap().buildings[&building].level,
            3
        );
        for at in [chest, furnace, second_chest, barrel] {
            assert_eq!(
                resumed.block_entities[&at].slots[0],
                mc_data::ItemStack::new(potato, 7),
                "{name} {at:?}"
            );
        }
        // The old lamp and dining table are still the ones the owner paid for.
        check_rooms(&resumed, Rotation(0), 3, name == "spanish_house", false);
        crate::plugin_structures::validate(&resumed).unwrap();
    }
}
