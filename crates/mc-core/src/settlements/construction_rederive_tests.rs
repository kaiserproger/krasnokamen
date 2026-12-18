//! Executor-half regressions for the D27 in-territory re-derivation of
//! preparation cells (PrepRederive). Every case drives the real
//! `settlement_builds::advance` path (stale check, addressed debit, one
//! custody commit, block write, cursor) on a world that carries the real
//! server registry, so loot authority is the vanilla tables, never the
//! lightweight registry. Assertions are exact: chest stock, builder carry,
//! dropped item entities, world blocks and the plugin-domain bytes.

use super::*;
use crate::journal::JournalWriter;
use mc_data::ItemStack;
use mc_script::{ScriptOperationFailure as Failure, ScriptStructureState};
use std::path::Path;
use std::sync::Arc;

const Y: i32 = 201;
const Z: i32 = 4;

/// Planned cell: portion, x (y and z are fixed), target block name, material.
type Spec = (
    executor::PortionKind,
    i32,
    &'static str,
    Option<&'static str>,
);

struct Scene {
    state: TickState,
    id: SettlementId,
    builder: uuid::Uuid,
    handle: String,
}

fn registry() -> Arc<crate::registry::CoreRegistry> {
    Arc::new(
        crate::registry::CoreRegistry::load(Some(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/vanilla"),
        ))
        .unwrap(),
    )
}

/// `name` or `name[key=value,...]`.
fn named(state: &TickState, name: &str) -> u32 {
    let (name, props) = match name.split_once('[') {
        Some((name, rest)) => (name, rest.trim_end_matches(']')),
        None => (name, ""),
    };
    let props: Vec<(&str, &str)> = props
        .split(',')
        .filter(|pair| !pair.is_empty())
        .map(|pair| pair.split_once('=').unwrap())
        .collect();
    crate::settlements::allocator::tests::block(state, name, &props)
}

fn item(state: &TickState, name: &str) -> u32 {
    state
        .registry
        .items
        .id_of(&mc_data::Identifier::parse(name).unwrap())
        .unwrap()
}

/// Planned cell at an arbitrary position: portion, position, target, material.
type SpecAt = (
    executor::PortionKind,
    [i32; 3],
    &'static str,
    Option<&'static str>,
);

/// The settlement on `state` (a native-store world when `dir` is given) with
/// one admitted preparation structure over `specs`. `pre` is the world at
/// admission; `roots` are registered planted-tree roots.
fn scene(dir: Option<&Path>, pre: &[(i32, &str)], roots: &[i32], specs: &[Spec]) -> Scene {
    let pre: Vec<([i32; 3], &str)> = pre.iter().map(|(x, name)| ([*x, Y, Z], *name)).collect();
    let roots: Vec<[i32; 3]> = roots.iter().map(|x| [*x, Y, Z]).collect();
    let specs: Vec<SpecAt> = specs
        .iter()
        .map(|(portion, x, target, resource)| (*portion, [*x, Y, Z], *target, *resource))
        .collect();
    scene_at(dir, &pre, &roots, &specs)
}

fn scene_at(
    dir: Option<&Path>,
    pre: &[([i32; 3], &str)],
    roots: &[[i32; 3]],
    specs: &[SpecAt],
) -> Scene {
    let (mut state, id, slot) = match dir {
        Some(dir) => native_fixture(dir),
        None => crate::settlements::construction::tests::fixture(),
    };
    state.registry = registry();
    state.block_log = crate::block_log::BlockLog::new(crate::config::BlockLogSettings {
        enabled: true,
        retention_secs: 0,
        max_records: 1_000,
    });
    let chest = named(&state, "minecraft:chest");
    state.world.set_block(1, Y, 1, chest);
    if dir.is_some() {
        state
            .world
            .mark_block_entity_dirty(crate::boundary::BlockPos { x: 1, y: Y, z: 1 });
    }
    let uuid = state.entities.row(slot).uuid;
    for (at, name) in pre {
        let block = named(&state, name);
        state.world.set_block(at[0], at[1], at[2], block);
    }
    state
        .settlements
        .get_mut(id)
        .unwrap()
        .planted_trees
        .extend(roots.iter().copied());
    let low = |axis: usize| specs.iter().map(|spec| spec.1[axis]).min().unwrap();
    let high = |axis: usize| specs.iter().map(|spec| spec.1[axis]).max().unwrap();
    let bounds =
        mc_script::ScriptWorldBounds::new([low(0), low(1), low(2)], [high(0), high(1), high(2)])
            .unwrap();
    let cells = specs
        .iter()
        .map(|(portion, at, target, resource)| executor::PlannedCell {
            portion: *portion,
            at: *at,
            state: named(&state, target),
            quantity: u32::from(resource.is_some()),
            resource: resource.map(str::to_owned),
        })
        .collect();
    let handle = executor::prepare(&mut state, id, "house".into(), bounds, bounds, cells).unwrap();
    state.settlements.get_mut(id).unwrap().projects = vec![Project {
        settlement: id,
        blueprint: "house".into(),
        level: 1,
        origin: bounds.min,
        rotation: 0,
        building: None,
        structure: handle.clone(),
        ordered: false,
        builder: Some((uuid, None)),
        order_seq: None,
    }];
    for (index, name) in ["minecraft:dirt", "minecraft:oak_log"]
        .into_iter()
        .enumerate()
    {
        let id = item(&state, name);
        state
            .entities
            .row_mut(slot)
            .villager
            .as_mut()
            .unwrap()
            .inventory[index] = Some(ItemStack::new(id, 16));
    }
    Scene {
        state,
        id,
        builder: uuid,
        handle,
    }
}

fn set(scene: &mut Scene, x: i32, name: &str) {
    let block = named(&scene.state, name);
    scene.state.world.set_block(x, Y, Z, block);
}

fn at(scene: &Scene, x: i32) -> Option<u32> {
    scene.state.world.block_at(x, Y, Z)
}

fn step(scene: &mut Scene) -> Result<bool, Failure> {
    executor::advance(&mut scene.state, scene.id, &scene.handle, scene.builder)
}

fn status(scene: &Scene) -> mc_script::ScriptStructureSnapshot {
    executor::status(&scene.state, scene.id, &scene.handle).unwrap()
}

fn stock(state: &TickState, name: &str) -> i32 {
    let wanted = item(state, name);
    state.block_entities[&(1, Y, 1)]
        .slots
        .iter()
        .filter(|stack| stack.item_id == wanted)
        .map(|stack| stack.count)
        .sum()
}

fn total_stock(state: &TickState) -> i32 {
    state.block_entities[&(1, Y, 1)]
        .slots
        .iter()
        .map(|stack| stack.count)
        .sum()
}

fn carried(scene: &Scene, name: &str) -> i32 {
    let wanted = item(&scene.state, name);
    let slot = scene.state.entities.slot_of_uuid(scene.builder).unwrap();
    scene
        .state
        .entities
        .row(slot)
        .villager
        .as_ref()
        .unwrap()
        .inventory
        .iter()
        .flatten()
        .filter(|stack| stack.item_id == wanted)
        .map(|stack| stack.count)
        .sum()
}

/// Everything a refused cell must leave alone: the whole plugin domain, every
/// chest, every carry, the row of cells, planted roots and dropped entities.
fn image(scene: &Scene) -> serde_json::Value {
    let state = &scene.state;
    let carry: std::collections::BTreeMap<String, serde_json::Value> = state
        .entities
        .slots()
        .filter_map(|slot| {
            let row = state.entities.row(slot);
            let villager = row.villager.as_ref()?;
            Some((
                row.uuid.to_string(),
                serde_json::to_value(&villager.inventory).unwrap(),
            ))
        })
        .collect();
    let chests: std::collections::BTreeMap<String, serde_json::Value> = state
        .block_entities
        .iter()
        .map(|(key, entity)| {
            (
                format!("{key:?}"),
                serde_json::to_value(&entity.slots).unwrap(),
            )
        })
        .collect();
    let blocks: Vec<Option<u32>> = (0..16)
        .map(|x| state.world.block_at(x, Y, Z))
        .chain(
            [
                [0, Y, 1],
                [1, Y, 1],
                [2, Y, 1],
                [1, Y, 0],
                [1, Y, 2],
                [8, Y, 1],
            ]
            .map(|at| state.world.block_at(at[0], at[1], at[2])),
        )
        .collect();
    serde_json::json!({
        "plugins": serde_json::to_value(&state.plugins).unwrap(),
        "chests": chests,
        "carry": carry,
        "blocks": blocks,
        "trees": state.settlements.get(scene.id).unwrap().planted_trees,
        "revision": state.settlements.get(scene.id).unwrap().revision,
        "entities": state.entities.slots().count(),
    })
}

fn expect_refusal(scene: &mut Scene, failure: Failure, label: &str) {
    let before = image(scene);
    assert_eq!(step(scene), Err(failure), "{label}");
    assert_eq!(image(scene), before, "{label}: a refusal publishes nothing");
    let snapshot = status(scene);
    assert_eq!(snapshot.pause_reason, None, "{label}: no persisted pause");
    assert_ne!(snapshot.state, ScriptStructureState::Paused, "{label}");
}

use executor::PortionKind::{Build, Cut, Fill, Saplings, Trees};

// --- 1. a block changed after admission inside territory -------------------

/// (block that appears after admission, canonical drop, count): hand-droppable.
const CHANGED_HAND: [(&str, Option<&str>, i32); 2] = [
    ("minecraft:oak_planks", Some("minecraft:oak_planks"), 1),
    ("minecraft:glass", None, 0),
];

/// Terrain class (planner ground set): credits 0 under a placement (A3).
const CHANGED_TERRAIN: [(&str, Option<&str>, i32); 3] = [
    ("minecraft:dirt", None, 0),
    ("minecraft:grass_block", None, 0),
    ("minecraft:stone", None, 0),
];

/// The same, for non-terrain blocks whose vanilla loot needs a suitable tool
/// (D27 ruling: settlements roll with their canonical extraction tool, no silk
/// or fortune).
const CHANGED_TOOL: [(&str, Option<&str>, i32); 1] =
    [("minecraft:cobblestone", Some("minecraft:cobblestone"), 1)];

fn changed_cases(table: &[(&str, Option<&str>, i32)]) -> Vec<String> {
    let mut failures = Vec::new();
    for history in [false, true] {
        for (appeared, drop, count) in table {
            let (drop, count) = (*drop, *count);
            let mut s = scene(
                None,
                &[],
                &[],
                &[
                    (Build, 5, "minecraft:oak_log", Some("minecraft:oak_log")),
                    (Build, 6, "minecraft:oak_log", Some("minecraft:oak_log")),
                ],
            );
            set(&mut s, 5, appeared);
            if history {
                // D27: inside the territory the block's history is not consulted.
                s.state.block_log =
                    crate::settlements::forestry::tests::player_history(&s.state, [5, Y, Z], 0);
                assert!(s.state.block_log.player_touched([5, Y, Z]));
            }
            let log = named(&s.state, "minecraft:oak_log");
            let label = format!("{appeared} history={history}");
            let result = (|| -> Result<(), String> {
                step(&mut s).map_err(|e| format!("{label}: first cell {e:?}"))?;
                if at(&s, 5) != Some(log) {
                    return Err(format!("{label}: changed cell not replaced"));
                }
                let credited = drop.map_or(0, |name| stock(&s.state, name));
                if credited != count || total_stock(&s.state) != count {
                    return Err(format!(
                        "{label}: credited {credited} of {drop:?}, total {}",
                        total_stock(&s.state)
                    ));
                }
                step(&mut s).map_err(|e| format!("{label}: second cell {e:?}"))?;
                if total_stock(&s.state) != count {
                    return Err(format!("{label}: the unchanged cell paid"));
                }
                if status(&s).state != ScriptStructureState::Committed
                    || carried(&s, "minecraft:oak_log") != 14
                {
                    return Err(format!("{label}: bill or completion wrong"));
                }
                let finished = image(&s);
                if step(&mut s).is_ok() || image(&s) != finished {
                    return Err(format!("{label}: finished work paid or moved again"));
                }
                Ok(())
            })();
            if let Err(message) = result {
                failures.push(message);
            }
        }
    }
    failures
}

#[test]
fn changed_after_admission_inside_territory_credits_the_canonical_drop_exactly_once() {
    let failures = changed_cases(&CHANGED_HAND);
    assert!(failures.is_empty(), "{failures:#?}");
}

#[test]
fn changed_tool_requiring_blocks_credit_the_drop_of_the_canonical_tool() {
    let failures = changed_cases(&CHANGED_TOOL);
    assert!(failures.is_empty(), "{failures:#?}");
}

/// A3: the planner's terrain class (dirt, grass, stone) under a placement is
/// the village's ground: no drop is credited even when it changed since the
/// survey (no new dirt or stone income per foundation cell).
#[test]
fn changed_terrain_class_under_a_placement_credits_nothing_inside_territory() {
    let failures = changed_cases(&CHANGED_TERRAIN);
    assert!(failures.is_empty(), "{failures:#?}");
}

/// Three cells edited after admission and before the checkpoint; the live
/// run and every WAL restart (before and after each published batch) must end
/// with the same stock: each edit credited once, none lost, none doubled.
fn restart_credits_once(edits: [&str; 3], expect: &[(&str, i32)]) {
    let work = tempfile::tempdir().unwrap();
    let live = work.path().join("live");
    std::fs::create_dir_all(&live).unwrap();
    let config = CoreConfig::new(live.clone(), 42);
    let mut s = scene(
        Some(&live),
        &[],
        &[],
        &[
            (Build, 5, "minecraft:oak_log", Some("minecraft:oak_log")),
            (Build, 6, "minecraft:oak_log", Some("minecraft:oak_log")),
            (Build, 7, "minecraft:oak_log", Some("minecraft:oak_log")),
        ],
    );
    // The world changes after admission, before the durable checkpoint.
    for (x, name) in [5, 6, 7].into_iter().zip(edits) {
        set(&mut s, x, name);
    }
    s.state.tick_control.set_frozen(true);
    let (output, _, _) = crate::tick::run_tick(&mut s.state, &[]);
    crate::core::journal_entries_for_tick(&mut s.state, &output).unwrap();
    checkpoint(&mut s.state, &config);
    let mut writer = JournalWriter::open_test(&live, 1).unwrap();
    let mut copies = Vec::new();
    for index in 0..3 {
        let before = work.path().join(format!("before-{index}"));
        copy_world(&live, &before);
        step(&mut s).unwrap();
        journal(&mut s.state, &mut writer);
        let after = work.path().join(format!("after-{index}"));
        copy_world(&live, &after);
        copies.push((before, after));
    }
    drop(writer);
    let totals = |state: &TickState| -> Vec<i32> {
        let mut all: Vec<i32> = expect.iter().map(|(name, _)| stock(state, name)).collect();
        all.push(total_stock(state));
        all
    };
    let mut wanted: Vec<i32> = expect.iter().map(|(_, count)| *count).collect();
    wanted.push(expect.iter().map(|(_, count)| count).sum());
    assert_eq!(totals(&s.state), wanted, "live run");
    for (index, (before, after)) in copies.iter().enumerate() {
        for (label, dir) in [("unpublished", before), ("published", after)] {
            let mut restored = restore(&s, dir);
            let mut reached = status(&restored).watermark;
            let published = label == "published";
            assert_eq!(
                reached,
                index as u64 + u64::from(published),
                "{label} {index}"
            );
            while status(&restored).state != ScriptStructureState::Committed {
                step(&mut restored).unwrap();
                assert!(status(&restored).watermark > reached);
                reached = status(&restored).watermark;
            }
            assert_eq!(
                totals(&restored.state),
                wanted,
                "{label} {index}: no second credit, none lost"
            );
            assert_eq!(
                carried(&restored, "minecraft:oak_log"),
                13,
                "{label} {index}"
            );
            crate::plugin_structures::validate(&restored.state).unwrap();
        }
    }
}

#[test]
fn an_edited_cell_is_credited_once_across_checkpoint_wal_replay_and_restart() {
    // Terrain-class edits (dirt, grass) under a placement credit nothing (A3).
    restart_credits_once(
        [
            "minecraft:oak_planks",
            "minecraft:dirt",
            "minecraft:grass_block",
        ],
        &[("minecraft:oak_planks", 1)],
    );
}

#[test]
fn an_edited_tool_requiring_cell_is_credited_once_across_checkpoint_wal_replay_and_restart() {
    restart_credits_once(
        [
            "minecraft:stone",
            "minecraft:oak_planks",
            "minecraft:cobblestone",
        ],
        &[("minecraft:cobblestone", 1), ("minecraft:oak_planks", 1)],
    );
}

// --- 2. pre-existing non-terrain block / terrain under a placement ---------

/// (block present at admission and unchanged, canonical credit).
fn unchanged_under_placement(table: &[(&str, Option<&str>)]) -> Vec<String> {
    let mut failures = Vec::new();
    for (present, drop) in table {
        let (present, drop) = (*present, *drop);
        // The tested block is the second cell of the portion, so its evidence
        // is read at the right offset behind the cursor.
        let mut s = scene(
            None,
            &[(6, present)],
            &[],
            &[
                (Build, 5, "minecraft:oak_log", Some("minecraft:oak_log")),
                (Build, 6, "minecraft:oak_log", Some("minecraft:oak_log")),
                (Build, 7, "minecraft:oak_log", Some("minecraft:oak_log")),
            ],
        );
        let log = named(&s.state, "minecraft:oak_log");
        let label = format!("{present} under a placement");
        let result = (|| -> Result<(), String> {
            step(&mut s).map_err(|e| format!("{label}: first {e:?}"))?;
            if total_stock(&s.state) != 0 {
                return Err(format!("{label}: an air placement paid"));
            }
            step(&mut s).map_err(|e| format!("{label}: {e:?}"))?;
            if at(&s, 6) != Some(log) {
                return Err(format!("{label}: not replaced"));
            }
            let want = i32::from(drop.is_some());
            if drop.map_or(0, |name| stock(&s.state, name)) != want || total_stock(&s.state) != want
            {
                return Err(format!(
                    "{label}: expected {drop:?} x{want}, total stock {}",
                    total_stock(&s.state)
                ));
            }
            step(&mut s).map_err(|e| format!("{label}: third {e:?}"))?;
            if total_stock(&s.state) != want {
                return Err(format!("{label}: third cell paid"));
            }
            let done = image(&s);
            if step(&mut s).is_ok() || image(&s) != done {
                return Err(format!("{label}: paid twice"));
            }
            Ok(())
        })();
        if let Err(message) = result {
            failures.push(message);
        }
    }
    failures
}

#[test]
fn placement_over_a_preexisting_non_terrain_block_credits_one_drop() {
    let failures = unchanged_under_placement(&[
        ("minecraft:oak_planks", Some("minecraft:oak_planks")),
        ("minecraft:cobblestone", Some("minecraft:cobblestone")),
    ]);
    assert!(failures.is_empty(), "{failures:#?}");
}

#[test]
fn placement_over_preexisting_terrain_credits_nothing() {
    let failures =
        unchanged_under_placement(&[("minecraft:dirt", None), ("minecraft:grass_block", None)]);
    assert!(failures.is_empty(), "{failures:#?}");
}

// --- 3. air pays zero, finished work never twice, a refusal publishes nothing

#[test]
fn already_air_cells_pay_zero_and_a_cleared_cell_is_never_recredited() {
    // Cut cell 5 is air at admission; cut cell 6 was stone and is mined away
    // by someone else before the builder arrives; cell 7 is stone and pays.
    let mut s = scene(
        None,
        &[(6, "minecraft:stone"), (7, "minecraft:stone")],
        &[],
        &[
            (Cut, 5, "minecraft:air", None),
            (Cut, 6, "minecraft:air", None),
            (Cut, 7, "minecraft:air", None),
            (Build, 8, "minecraft:oak_log", Some("minecraft:oak_log")),
        ],
    );
    set(&mut s, 6, "minecraft:air");
    let air = s.state.registry.states.air;
    use crate::fluids::{Fluid, hydro};
    let pos = crate::boundary::BlockPos { x: 5, y: Y, z: Z };
    hydro::write(&mut s.state, pos, Fluid::Water, 3100, &mut Vec::new());
    step(&mut s).unwrap();
    assert_eq!(total_stock(&s.state), 0, "an air cell pays zero");
    assert_eq!(hydro::free(&s.state, pos, Fluid::Water), Some(3100));
    assert_eq!(
        hydro::free(
            &s.state,
            crate::boundary::BlockPos { z: Z - 1, ..pos },
            Fluid::Water
        ),
        Some(0),
        "a clear that leaves the film in place cannot also displace a copy"
    );
    step(&mut s).unwrap();
    assert_eq!(
        total_stock(&s.state),
        0,
        "a cell emptied after admission pays zero"
    );
    assert_eq!(at(&s, 6), Some(air));
    step(&mut s).unwrap();
    assert_eq!(stock(&s.state, "minecraft:cobblestone"), 1);
    assert_eq!(total_stock(&s.state), 1);
    // A player places stone back into the finished cut cells: the cursor is
    // past them, so neither payment nor rewrite happens again.
    set(&mut s, 5, "minecraft:stone");
    set(&mut s, 7, "minecraft:stone");
    let stone = named(&s.state, "minecraft:stone");
    step(&mut s).unwrap();
    assert_eq!(total_stock(&s.state), 1, "finished work is not paid twice");
    assert_eq!(at(&s, 5), Some(stone));
    assert_eq!(at(&s, 7), Some(stone));
    assert_eq!(status(&s).state, ScriptStructureState::Committed);
    let done = image(&s);
    assert!(step(&mut s).is_err());
    assert_eq!(image(&s), done);
}

fn one_log_cell() -> Scene {
    scene(
        None,
        &[],
        &[],
        &[(Build, 5, "minecraft:oak_log", Some("minecraft:oak_log"))],
    )
}

#[test]
fn a_refused_cell_publishes_nothing_when_storage_is_full() {
    // The live drop (planks) has nowhere to go: the block is not destroyed.
    let mut s = one_log_cell();
    set(&mut s, 5, "minecraft:oak_planks");
    let sticks = ItemStack::new(item(&s.state, "minecraft:stick"), 64);
    s.state
        .block_entities
        .get_mut(&(1, Y, 1))
        .unwrap()
        .slots
        .fill(sticks);
    expect_refusal(&mut s, Failure::InsufficientItems, "full storage");
    assert_eq!(at(&s, 5), Some(named(&s.state, "minecraft:oak_planks")));
    // Room again: the very same cell then proceeds with exactly one credit.
    s.state
        .block_entities
        .get_mut(&(1, Y, 1))
        .unwrap()
        .slots
        .fill(ItemStack::EMPTY);
    step(&mut s).unwrap();
    assert_eq!(stock(&s.state, "minecraft:oak_planks"), 1);
    assert_eq!(total_stock(&s.state), 1);
}

#[test]
fn a_refused_cell_publishes_nothing_when_the_material_is_missing() {
    // The credit must not be published without the debit.
    let mut s = one_log_cell();
    set(&mut s, 5, "minecraft:oak_planks");
    let slot = s.state.entities.slot_of_uuid(s.builder).unwrap();
    s.state
        .entities
        .row_mut(slot)
        .villager
        .as_mut()
        .unwrap()
        .inventory[1] = None;
    expect_refusal(&mut s, Failure::InsufficientItems, "missing material");
    assert_eq!(total_stock(&s.state), 0);
}

#[test]
fn a_refused_cell_publishes_nothing_when_water_appeared_in_an_air_target() {
    let mut s = scene(
        None,
        &[],
        &[],
        &[
            (Cut, 5, "minecraft:air", None),
            (Build, 6, "minecraft:oak_log", Some("minecraft:oak_log")),
        ],
    );
    set(&mut s, 5, "minecraft:water");
    expect_refusal(&mut s, Failure::Blocked, "fluid in an air target");
    assert_eq!(total_stock(&s.state), 0);
}

// --- 4. portion order through a restart in the middle of a portion ---------

const ORDER: [(&str, i32); 9] = [
    ("saplings", 4),
    ("trees", 5),
    ("trees", 6),
    ("cut", 7),
    ("cut", 8),
    ("fill", 9),
    ("fill", 10),
    ("build", 11),
    ("build", 12),
];

fn ordered_scene(dir: Option<&Path>) -> Scene {
    scene(
        dir,
        &[
            (4, "minecraft:oak_sapling"),
            (5, "minecraft:oak_log"),
            (6, "minecraft:oak_log"),
            (7, "minecraft:stone"),
            (8, "minecraft:stone"),
        ],
        &[4, 5],
        &[
            (Saplings, 4, "minecraft:air", None),
            (Trees, 5, "minecraft:air", None),
            (Trees, 6, "minecraft:air", None),
            (Cut, 7, "minecraft:air", None),
            (Cut, 8, "minecraft:air", None),
            (Fill, 9, "minecraft:dirt", Some("minecraft:dirt")),
            (Fill, 10, "minecraft:dirt", Some("minecraft:dirt")),
            (Build, 11, "minecraft:oak_log", Some("minecraft:oak_log")),
            (Build, 12, "minecraft:oak_log", Some("minecraft:oak_log")),
        ],
    )
}

/// Advance one cell and prove it was the next one in portion order: exactly
/// that cell changed, every later portion's cell is untouched, and the stage
/// reported by the ledger is the stage the cell belongs to.
fn advance_in_order(s: &mut Scene, index: usize) {
    let (stage, x) = ORDER[index];
    let snapshot = status(s);
    assert_eq!(
        snapshot.stages[snapshot.current_stage_index as usize].stage, stage,
        "step {index}"
    );
    assert_eq!(
        executor::next_cell(&s.state, s.id, &s.handle).unwrap(),
        Some([x, Y, Z])
    );
    let before: Vec<_> = (4..=12).map(|x| at(s, x)).collect();
    step(s).unwrap();
    for (other, was) in (4..=12).zip(before) {
        assert_eq!(
            at(s, other) != was,
            other == x,
            "step {index} touched x={other}"
        );
    }
}

fn outcome(s: &Scene) -> serde_json::Value {
    let snapshot = status(s);
    serde_json::json!({
        "blocks": (4..=12).map(|x| at(s, x)).collect::<Vec<_>>(),
        "log": stock(&s.state, "minecraft:oak_log"),
        "cobblestone": stock(&s.state, "minecraft:cobblestone"),
        "total": total_stock(&s.state),
        "trees": s.state.settlements.get(s.id).unwrap().planted_trees,
        "consumed": snapshot.consumed.iter()
            .map(|m| (m.resource.clone(), m.quantity)).collect::<Vec<_>>(),
        "watermark": snapshot.watermark,
    })
}

#[test]
fn preparation_portions_hold_their_order_through_restarts_mid_portion_and_repair() {
    // The planner hands cells in portion order; a misordered plan is refused.
    {
        let mut s = ordered_scene(None);
        let bounds = mc_script::ScriptWorldBounds::new([14, Y, Z], [15, Y, Z]).unwrap();
        let cell = |portion, x| executor::PlannedCell {
            portion,
            at: [x, Y, Z],
            state: s.state.registry.states.air,
            quantity: 0,
            resource: None,
        };
        let id = s.id;
        let cells = vec![cell(Cut, 14), cell(Saplings, 15)];
        assert_eq!(
            executor::prepare(&mut s.state, id, "house".into(), bounds, bounds, cells).err(),
            Some(Failure::InvalidRequest)
        );
    }
    let work = tempfile::tempdir().unwrap();
    let live = work.path().join("live");
    std::fs::create_dir_all(&live).unwrap();
    let config = CoreConfig::new(live.clone(), 42);
    let mut s = ordered_scene(Some(&live));
    assert_eq!(
        status(&s)
            .stages
            .iter()
            .map(|stage| stage.stage.as_str())
            .collect::<Vec<_>>(),
        ["saplings", "trees", "cut", "fill", "build"]
    );
    s.state.tick_control.set_frozen(true);
    let (output, _, _) = crate::tick::run_tick(&mut s.state, &[]);
    crate::core::journal_entries_for_tick(&mut s.state, &output).unwrap();
    checkpoint(&mut s.state, &config);
    let mut writer = JournalWriter::open_test(&live, 1).unwrap();
    // Restart points: after step 4 (cut, one cell done), after step 6 (fill,
    // one cell done).
    let mut saved = Vec::new();
    for index in 0..ORDER.len() {
        advance_in_order(&mut s, index);
        journal(&mut s.state, &mut writer);
        if index == 3 || index == 5 {
            let copy = work.path().join(format!("restart-{index}"));
            copy_world(&live, &copy);
            saved.push((index, copy));
        }
    }
    assert_eq!(status(&s).state, ScriptStructureState::Committed);
    let finished = outcome(&s);
    // A cleared root retires on the ordinary retire pass once its trunk column
    // is empty, never cell by cell inside the debit (D18/N6). Journaled ticks
    // reach the pass's cadence so the WAL stays contiguous.
    while !s.state.tick.is_multiple_of(20) {
        journal(&mut s.state, &mut writer);
    }
    crate::settlements::forestry::retire_missing(&mut s.state);
    assert!(
        s.state
            .settlements
            .get(s.id)
            .unwrap()
            .planted_trees
            .is_empty()
    );
    assert_eq!(stock(&s.state, "minecraft:cobblestone"), 2);
    for (index, copy) in &saved {
        let mut restored = restore(&s, copy);
        let snapshot = status(&restored);
        let (stage, _) = ORDER[index + 1];
        assert_eq!(
            snapshot.stages[snapshot.current_stage_index as usize].stage, stage,
            "the cursor survives a restart in the middle of a portion"
        );
        crate::plugin_structures::validate(&restored.state).unwrap();
        for next in index + 1..ORDER.len() {
            advance_in_order(&mut restored, next);
        }
        assert_eq!(outcome(&restored), finished, "restart after step {index}");
    }

    // Repair is derived last: break a filled and a built cell, recover, and
    // restart with the repair stage half done.
    set(&mut s, 10, "minecraft:air");
    set(&mut s, 12, "minecraft:air");
    assert!(executor::recover(&mut s.state, s.id, &s.handle).unwrap());
    journal(&mut s.state, &mut writer);
    let names: Vec<_> = status(&s)
        .stages
        .iter()
        .map(|stage| stage.stage.clone())
        .collect();
    assert_eq!(
        names,
        ["saplings", "trees", "cut", "fill", "build", "repair"]
    );
    step(&mut s).unwrap();
    journal(&mut s.state, &mut writer);
    drop(writer);
    let copy = work.path().join("repair");
    copy_world(&live, &copy);
    let mut restored = restore(&s, &copy);
    let names: Vec<_> = status(&restored)
        .stages
        .iter()
        .map(|stage| stage.stage.clone())
        .collect();
    assert_eq!(
        names,
        ["saplings", "trees", "cut", "fill", "build", "repair"]
    );
    assert_eq!(status(&restored).current_stage_index, 5);
    crate::plugin_structures::validate(&restored.state).unwrap();
    step(&mut restored).unwrap();
    assert_eq!(status(&restored).state, ScriptStructureState::Committed);
    let dirt = named(&restored.state, "minecraft:dirt");
    let log = named(&restored.state, "minecraft:oak_log");
    assert_eq!(
        (at(&restored, 10), at(&restored, 12)),
        (Some(dirt), Some(log))
    );
}

#[test]
fn a_ledger_record_with_misordered_portions_is_refused_at_startup() {
    let s = ordered_scene(None);
    let key = format!("structure/{}", s.handle);
    let valid = s.state.plugins.get_domain(OWNER, &key).unwrap().clone();
    crate::plugin_structures::validate(&s.state).unwrap();
    let mut bad = valid.clone();
    // Swap fill and build in stages, cells and portions together: every
    // alignment still holds, only the portion order is wrong.
    bad["snapshot"]["stages"].as_array_mut().unwrap().swap(3, 4);
    bad["cells"].as_array_mut().unwrap().swap(3, 4);
    bad["portions"].as_array_mut().unwrap().swap(3, 4);
    let mut s = s;
    s.state.plugins.set_domain(OWNER, &key, bad);
    assert!(matches!(
        crate::plugin_structures::validate(&s.state),
        Err(crate::CoreError::Recovery(_))
    ));
    s.state.plugins.set_domain(OWNER, &key, valid);
    crate::plugin_structures::validate(&s.state).unwrap();
}

// --- 5. outside territory ---------------------------------------------------

#[test]
fn outside_territory_natural_drift_proceeds_but_player_history_blocks_without_a_pause() {
    let build = [
        (Build, 5, "minecraft:oak_log", Some("minecraft:oak_log")),
        (Build, 6, "minecraft:oak_log", Some("minecraft:oak_log")),
    ];
    // A founding site lies outside the parent's territory.
    let mut s = scene(None, &[], &[], &build);
    s.state.settlements.get_mut(s.id).unwrap().radius = 1;
    assert!(!s.state.settlements.get(s.id).unwrap().contains([5, Y, Z]));
    set(&mut s, 5, "minecraft:grass_block");
    let log = named(&s.state, "minecraft:oak_log");
    step(&mut s).unwrap();
    assert_eq!(at(&s, 5), Some(log));
    assert_eq!(
        stock(&s.state, "minecraft:dirt"),
        0,
        "natural foundation drift is permitted without mining the ground"
    );
    assert_eq!(total_stock(&s.state), 0);

    let mut s = scene(None, &[], &[], &build);
    s.state.settlements.get_mut(s.id).unwrap().radius = 1;
    set(&mut s, 5, "minecraft:grass_block");
    let history = crate::settlements::forestry::tests::player_history(&s.state, [5, Y, Z], 0);
    let clean = std::mem::replace(&mut s.state.block_log, history);
    assert!(s.state.block_log.player_touched([5, Y, Z]));
    let grass = named(&s.state, "minecraft:grass_block");
    for attempt in 0..3 {
        expect_refusal(
            &mut s,
            Failure::Blocked,
            &format!("player history, retry {attempt}"),
        );
        assert_eq!(at(&s, 5), Some(grass));
    }
    // Nothing was stored, so lifting the veto resumes with no recovery step.
    s.state.block_log = clean;
    step(&mut s).unwrap();
    assert_eq!(at(&s, 5), Some(log));
    assert_eq!(stock(&s.state, "minecraft:dirt"), 0);

    // The same history block inside the territory is the village's property.
    let mut s = scene(None, &[], &[], &build);
    set(&mut s, 5, "minecraft:grass_block");
    s.state.block_log = crate::settlements::forestry::tests::player_history(&s.state, [5, Y, Z], 0);
    step(&mut s).unwrap();
    assert_eq!(at(&s, 5), Some(log));
    assert_eq!(stock(&s.state, "minecraft:dirt"), 0);
}

#[test]
fn a_founding_build_cannot_move_a_players_film_or_use_their_cell_as_a_receiver() {
    use crate::boundary::BlockPos;
    use crate::fluids::{Fluid, hydro};
    let mut s = scene(
        None,
        &[],
        &[],
        &[
            (Build, 5, "minecraft:oak_log", Some("minecraft:oak_log")),
            (Build, 7, "minecraft:oak_log", Some("minecraft:oak_log")),
        ],
    );
    s.state.settlements.get_mut(s.id).unwrap().radius = 1;
    let from = BlockPos { x: 5, y: Y, z: Z };
    let to = BlockPos { x: 6, ..from };
    hydro::write(&mut s.state, from, Fluid::Water, 123, &mut Vec::new());
    for x in [5, 6] {
        let history = crate::settlements::forestry::tests::player_history(&s.state, [x, Y, Z], 0);
        let clean = std::mem::replace(&mut s.state.block_log, history);
        expect_refusal(&mut s, Failure::Blocked, "protected liquid transfer");
        assert_eq!(hydro::free(&s.state, from, Fluid::Water), Some(123));
        assert_eq!(hydro::free(&s.state, to, Fluid::Water), Some(0));
        s.state.block_log = clean;
    }
    step(&mut s).unwrap();
    assert_eq!(at(&s, 5), Some(named(&s.state, "minecraft:oak_log")));
    assert_eq!(hydro::free(&s.state, to, Fluid::Water), Some(123));
    assert_eq!(carried(&s, "minecraft:oak_log"), 15);
}

// --- 6. a non-empty container in a placement cell ---------------------------

fn put_chest(s: &mut Scene, x: i32, contents: Option<&str>) {
    set(s, x, "minecraft:chest");
    let mut slots = vec![ItemStack::EMPTY; 27];
    if let Some(name) = contents {
        slots[0] = ItemStack::new(item(&s.state, name), 5);
    }
    s.state.block_entities.insert(
        (x, Y, Z),
        crate::tick::BlockEntityState {
            slots,
            furnace: None,
        },
    );
}

#[test]
fn a_non_empty_container_in_a_placement_cell_still_refuses() {
    let build = [
        (Build, 5, "minecraft:oak_log", Some("minecraft:oak_log")),
        (Build, 6, "minecraft:oak_log", Some("minecraft:oak_log")),
    ];
    // The chest block is already there at admission (unchanged), or appears
    // after admission (changed).
    for after_admission in [false, true] {
        let pre: &[(i32, &str)] = if after_admission {
            &[]
        } else {
            &[(5, "minecraft:chest")]
        };
        let mut s = scene(None, pre, &[], &build);
        put_chest(&mut s, 5, Some("minecraft:diamond"));
        let chest = named(&s.state, "minecraft:chest");
        let label = format!("after_admission={after_admission}");
        expect_refusal(&mut s, Failure::Blocked, &label);
        assert_eq!(at(&s, 5), Some(chest), "{label}");
        assert_eq!(
            s.state.block_entities[&(5, Y, Z)].slots[0].count,
            5,
            "{label}: the contents stay"
        );
        // Emptied, the cell is the village's and the placement proceeds.
        s.state.block_entities.get_mut(&(5, Y, Z)).unwrap().slots[0] = ItemStack::EMPTY;
        step(&mut s).unwrap();
        assert_eq!(
            at(&s, 5),
            Some(named(&s.state, "minecraft:oak_log")),
            "{label}"
        );
        assert_eq!(stock(&s.state, "minecraft:diamond"), 0, "{label}");
        // Changed and unchanged empty containers both yield their canonical
        // block drop exactly once under the placement.
        assert_eq!(stock(&s.state, "minecraft:chest"), 1);
        assert_eq!(total_stock(&s.state), 1);
    }
}

// --- A3: terrain class under a placement, unchanged or changed -------------

#[test]
fn unchanged_stone_under_a_placement_credits_nothing_inside_territory() {
    let failures = unchanged_under_placement(&[("minecraft:stone", None)]);
    assert!(failures.is_empty(), "{failures:#?}");
}

/// The terrain exclusion is for placements only: cutting the same terrain to
/// air still credits its drop, changed since the survey or not.
#[test]
fn terrain_under_a_cut_cell_still_credits_its_drop() {
    for (block, drop) in [
        ("minecraft:dirt", "minecraft:dirt"),
        ("minecraft:stone", "minecraft:cobblestone"),
    ] {
        for changed in [false, true] {
            let pre: &[(i32, &str)] = if changed { &[] } else { &[(5, block)] };
            let mut s = scene(
                None,
                pre,
                &[],
                &[
                    (Cut, 5, "minecraft:air", None),
                    (Build, 6, "minecraft:oak_log", Some("minecraft:oak_log")),
                ],
            );
            if changed {
                set(&mut s, 5, block);
            }
            step(&mut s).unwrap();
            assert_eq!(
                (stock(&s.state, drop), total_stock(&s.state)),
                (1, 1),
                "{block} changed={changed}"
            );
            assert_eq!(at(&s, 5), Some(s.state.registry.states.air));
        }
    }
}

// --- A2: waterlogged is not a fluid block ------------------------------------

fn put_entity(s: &mut Scene, at: [i32; 3]) {
    s.state.block_entities.insert(
        (at[0], at[1], at[2]),
        crate::tick::BlockEntityState {
            slots: vec![ItemStack::EMPTY; 27],
            furnace: None,
        },
    );
}

#[test]
fn a_paid_placement_releases_exact_kelp_stock_and_credits_only_one_drop() {
    use crate::boundary::BlockPos;
    use crate::fluids::{Fluid, hydro};
    let mut s = scene(
        None,
        &[],
        &[],
        &[
            (Build, 5, "minecraft:oak_log", Some("minecraft:oak_log")),
            (Build, 7, "minecraft:oak_log", Some("minecraft:oak_log")),
        ],
    );
    // The only authorized receiver lacks one unit. Refusal must precede
    // both the material debit and the income from clearing the plant.
    s.state.settlements.get_mut(s.id).unwrap().radius = 1;
    let from = BlockPos { x: 5, y: Y, z: Z };
    let to = BlockPos { x: 6, ..from };
    hydro::write(&mut s.state, from, Fluid::Water, 47_999, &mut Vec::new());
    set(&mut s, 5, "minecraft:kelp");
    hydro::write(&mut s.state, to, Fluid::Water, 2, &mut Vec::new());
    expect_refusal(
        &mut s,
        Failure::Blocked,
        "not enough space for the kelp stock",
    );
    assert_eq!(
        hydro::carried_water(&s.state, from, at(&s, 5).unwrap()),
        Some(47_999)
    );
    assert_eq!(hydro::free(&s.state, to, Fluid::Water), Some(2));
    assert_eq!(total_stock(&s.state), 0);
    hydro::write(&mut s.state, to, Fluid::Water, 1, &mut Vec::new());
    step(&mut s).unwrap();
    assert_eq!(at(&s, 5), Some(named(&s.state, "minecraft:oak_log")));
    assert_eq!(carried(&s, "minecraft:oak_log"), 15);
    assert_eq!(s.state.world.hydro.cells.get(from), None);
    assert_eq!(hydro::free(&s.state, to, Fluid::Water), Some(hydro::BUCKET));
    step(&mut s).unwrap();
    assert_eq!(
        (stock(&s.state, "minecraft:kelp"), total_stock(&s.state)),
        (1, 1)
    );
    assert_eq!(carried(&s, "minecraft:oak_log"), 14);
    assert_eq!(hydro::free(&s.state, to, Fluid::Water), Some(hydro::BUCKET));
}

#[test]
fn waterlogged_blocks_under_a_placement_credit_their_normal_drop() {
    let mut failures = Vec::new();
    for (block, drop) in [
        ("minecraft:chest[waterlogged=true]", "minecraft:chest"),
        ("minecraft:oak_slab[waterlogged=true]", "minecraft:oak_slab"),
    ] {
        for changed in [false, true] {
            let pre: &[(i32, &str)] = if changed { &[] } else { &[(6, block)] };
            let mut s = scene(
                None,
                pre,
                &[],
                &[
                    (Build, 5, "minecraft:oak_log", Some("minecraft:oak_log")),
                    (Build, 6, "minecraft:oak_log", Some("minecraft:oak_log")),
                    (Build, 7, "minecraft:oak_log", Some("minecraft:oak_log")),
                ],
            );
            if changed {
                set(&mut s, 6, block);
            }
            if block.contains("chest") {
                put_entity(&mut s, [6, Y, Z]);
            }
            let log = named(&s.state, "minecraft:oak_log");
            let label = format!("{block} changed={changed}");
            let outcome = (|| -> Result<(), String> {
                step(&mut s).map_err(|e| format!("{label}: first {e:?}"))?;
                step(&mut s).map_err(|e| format!("{label}: waterlogged cell {e:?}"))?;
                if at(&s, 6) != Some(log) {
                    return Err(format!("{label}: not replaced"));
                }
                let water = crate::boundary::BlockPos {
                    x: 6,
                    y: Y,
                    z: Z - 1,
                };
                if crate::fluids::hydro::free(&s.state, water, crate::fluids::Fluid::Water)
                    != Some(crate::fluids::hydro::BUCKET)
                {
                    return Err(format!("{label}: missing released bucket"));
                }
                if (stock(&s.state, drop), total_stock(&s.state)) != (1, 1) {
                    return Err(format!(
                        "{label}: wanted one {drop}, got {} of it and {} in total",
                        stock(&s.state, drop),
                        total_stock(&s.state)
                    ));
                }
                Ok(())
            })();
            if let Err(message) = outcome {
                failures.push(message);
            }
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

// --- A4: the receiving storage must survive the block write -----------------

/// Chests of `s` outside `modified`: what a completed step can still hold.
fn surviving_chests(s: &Scene, modified: &[[i32; 3]]) -> i32 {
    let wanted = item(&s.state, "minecraft:chest");
    s.state
        .block_entities
        .iter()
        .filter(|(key, _)| !modified.contains(&[key.0, key.1, key.2]))
        .flat_map(|(_, entity)| entity.slots.iter())
        .filter(|stack| stack.item_id == wanted)
        .map(|stack| stack.count)
        .sum()
}

/// A second physical storage the settlement can credit into.
fn add_storage(s: &mut Scene, at: [i32; 3]) {
    use crate::settlements::buildings::{Building, BuildingId, BuildingKind};
    let chest = named(&s.state, "minecraft:chest");
    s.state.world.set_block(at[0], at[1], at[2], chest);
    put_entity(s, at);
    let id = s.id;
    let record = s.state.settlements.get_mut(id).unwrap();
    record.building_sequence += 1;
    let hut = BuildingId((id.0 << 32) | record.building_sequence);
    record.buildings.insert(
        hut,
        Building {
            id: hut,
            settlement: id,
            kind: BuildingKind::Storage,
            level: 1,
            bounds: mc_script::ScriptWorldBounds::new(at, at).unwrap(),
            work_points: vec![at],
            revision: 1,
            natural_zone: false,
        },
    );
}

/// Either the step refuses and nothing at all changed, or the chest item that
/// the overwritten chest drops sits in a storage that survives the write.
fn assert_refused_or_conserved(s: &mut Scene, modified: &[[i32; 3]], label: &str) -> bool {
    let before = image(s);
    let log = named(&s.state, "minecraft:oak_log");
    match step(s) {
        Err(failure) => {
            assert_eq!(
                image(s),
                before,
                "{label}: refused ({failure:?}) but changed state"
            );
            assert_eq!(status(s).pause_reason, None, "{label}: no persisted pause");
            false
        }
        Ok(_) => {
            for at in modified {
                assert_eq!(
                    s.state.world.block_at(at[0], at[1], at[2]),
                    Some(log),
                    "{label}: placed"
                );
            }
            assert_eq!(
                surviving_chests(s, modified),
                1,
                "{label}: the credited chest item was lost with the overwritten storage"
            );
            true
        }
    }
}

#[test]
fn a_placement_over_the_only_storage_chest_refuses_before_any_commit() {
    let mut s = scene_at(
        None,
        &[],
        &[],
        &[(
            Build,
            [1, Y, 1],
            "minecraft:oak_log",
            Some("minecraft:oak_log"),
        )],
    );
    let chest = named(&s.state, "minecraft:chest");
    assert_eq!(s.state.world.block_at(1, Y, 1), Some(chest));
    let carried_before = carried(&s, "minecraft:oak_log");
    let committed = assert_refused_or_conserved(&mut s, &[[1, Y, 1]], "bootstrap chest");
    assert!(
        !committed,
        "no other storage exists: the step must refuse, not drop the chest item"
    );
    assert_eq!(carried(&s, "minecraft:oak_log"), carried_before);
}

#[test]
fn a_placement_over_the_storage_chest_credits_into_another_storage() {
    let mut s = scene_at(
        None,
        &[],
        &[],
        &[(
            Build,
            [1, Y, 1],
            "minecraft:oak_log",
            Some("minecraft:oak_log"),
        )],
    );
    add_storage(&mut s, [8, Y, 1]);
    let committed = assert_refused_or_conserved(&mut s, &[[1, Y, 1]], "bootstrap chest");
    assert!(committed, "another storage fits: it receives the credit");
    assert_eq!(
        s.state.block_entities[&(8, Y, 1)]
            .slots
            .iter()
            .filter(|stack| stack.item_id == item(&s.state, "minecraft:chest"))
            .map(|stack| stack.count)
            .sum::<i32>(),
        1
    );
    assert_eq!(carried(&s, "minecraft:oak_log"), 15);
}

/// The partner cell of a left chest at (1, Y, 1): the neighbour the registry's
/// pairing rule accepts for a right chest with the same facing.
fn double_chest_partner() -> [i32; 3] {
    let (mut state, _, _) = crate::settlements::construction::tests::fixture();
    state.registry = registry();
    let left = named(&state, "minecraft:chest[type=left,facing=north]");
    let right = named(&state, "minecraft:chest[type=right,facing=north]");
    state.world.set_block(1, Y, 1, left);
    for partner in [[0, Y, 1], [2, Y, 1], [1, Y, 0], [1, Y, 2]] {
        state
            .world
            .set_block(partner[0], partner[1], partner[2], right);
        let paired = mc_placement::chests::storage_partner(
            &state.registry.blocks,
            crate::boundary::BlockPos { x: 1, y: Y, z: 1 },
            &|p| state.world.block_at(p.x, p.y, p.z),
        );
        if paired.is_some_and(|(_, at)| [at.x, at.y, at.z] == partner) {
            return partner;
        }
        state.world.set_block(
            partner[0],
            partner[1],
            partner[2],
            state.registry.states.air,
        );
    }
    panic!("no neighbour pairs with the left chest");
}

fn double_chest_scene(extra_storage: bool) -> (Scene, [i32; 3]) {
    let partner = double_chest_partner();
    let mut s = scene_at(
        None,
        &[
            ([1, Y, 1], "minecraft:chest[type=left,facing=north]"),
            (partner, "minecraft:chest[type=right,facing=north]"),
        ],
        &[],
        &[(
            Build,
            partner,
            "minecraft:oak_log",
            Some("minecraft:oak_log"),
        )],
    );
    put_entity(&mut s, partner);
    if extra_storage {
        add_storage(&mut s, [8, Y, 1]);
    }
    (s, partner)
}

#[test]
fn a_placement_over_one_half_of_the_only_double_chest_refuses_before_any_commit() {
    let (mut s, partner) = double_chest_scene(false);
    let committed = assert_refused_or_conserved(&mut s, &[partner], "double chest half");
    assert!(
        !committed,
        "the damaged double chest is the only storage: refuse, do not credit into it"
    );
}

#[test]
fn a_placement_over_one_half_of_a_double_chest_credits_into_another_storage() {
    let (mut s, partner) = double_chest_scene(true);
    let committed = assert_refused_or_conserved(&mut s, &[partner], "double chest half");
    assert!(committed, "another storage fits: it receives the credit");
    assert_eq!(
        s.state.block_entities[&(8, Y, 1)]
            .slots
            .iter()
            .filter(|stack| stack.item_id == item(&s.state, "minecraft:chest"))
            .map(|stack| stack.count)
            .sum::<i32>(),
        1,
        "credited to the second storage, not the damaged pair"
    );
}

#[test]
fn repeated_repair_replaces_its_certificate() {
    repair_certificate_after_replacing_the_old_tail(false);
}

#[test]
fn repeated_recovery_truncates_the_old_certificate() {
    repair_certificate_after_replacing_the_old_tail(true);
}

fn repair_certificate_after_replacing_the_old_tail(recover: bool) {
    let mut s = scene(
        None,
        &[],
        &[],
        &[
            (Fill, 5, "minecraft:dirt", Some("minecraft:dirt")),
            (Build, 6, "minecraft:oak_log", Some("minecraft:oak_log")),
        ],
    );
    assert!(!step(&mut s).unwrap());
    assert!(step(&mut s).unwrap());
    set(&mut s, 5, "minecraft:air");
    set(&mut s, 6, "minecraft:air");
    let repair = |s: &mut Scene| {
        if recover {
            executor::recover(&mut s.state, s.id, &s.handle)
        } else {
            executor::reopen_emptied(&mut s.state, s.id, &s.handle)
        }
    };
    assert_eq!(repair(&mut s), Ok(true));
    crate::plugin_structures::validate(&s.state).unwrap();
    assert!(!step(&mut s).unwrap());
    assert!(step(&mut s).unwrap());
    set(&mut s, 5, "minecraft:air");
    // Both real completion paths replace a committed two-cell repair with a
    // one-cell repair, rather than retaining its old certificate shape.
    assert_eq!(repair(&mut s), Ok(true));
    crate::plugin_structures::validate(&s.state).unwrap();
    assert!(step(&mut s).unwrap());
    assert_eq!(at(&s, 5), Some(named(&s.state, "minecraft:dirt")));
    assert_eq!(at(&s, 6), Some(named(&s.state, "minecraft:oak_log")));
    assert_eq!(carried(&s, "minecraft:dirt"), 13);
    assert_eq!(carried(&s, "minecraft:oak_log"), 14);
    crate::plugin_structures::validate(&s.state).unwrap();
}

fn lapse(s: &mut Scene) {
    s.state.block_log = crate::block_log::BlockLog::restore(
        crate::config::BlockLogSettings {
            enabled: true,
            retention_secs: 0,
            max_records: 1_000,
        },
        vec![crate::block_log::Delta {
            coverage: 1,
            ..Default::default()
        }],
    );
    assert!(!s.state.block_log.covers(0));
}

#[test]
fn lapsed_coverage_refuses_a_changed_first_occurrence_anywhere_in_the_outside_tail() {
    for changed in [5, 6] {
        let mut s = scene(
            None,
            &[(5, "minecraft:stone"), (6, "minecraft:dirt")],
            &[],
            &[
                (Cut, 5, "minecraft:air", None),
                (Build, 6, "minecraft:oak_log", Some("minecraft:oak_log")),
            ],
        );
        s.state.settlements.get_mut(s.id).unwrap().radius = 1;
        let changed_at = [changed, Y, Z];
        set(&mut s, changed, "minecraft:oak_planks");
        s.state.block_log =
            crate::settlements::forestry::tests::player_history(&s.state, changed_at, 0);
        assert!(s.state.block_log.player_touched(changed_at));
        lapse(&mut s);
        assert!(!s.state.block_log.player_touched(changed_at));
        assert_eq!(
            executor::provenance_refusal(&s.state, s.id, &s.handle),
            Some(changed_at)
        );
        for _ in 0..3 {
            expect_refusal(&mut s, Failure::Blocked, "lapsed outside divergence");
        }
    }
}

#[test]
fn lapsed_coverage_simulates_the_outside_cut_then_fill_chain() {
    let mut s = scene(
        None,
        &[(5, "minecraft:stone")],
        &[],
        &[
            (Cut, 5, "minecraft:air", None),
            (Fill, 5, "minecraft:dirt", Some("minecraft:dirt")),
        ],
    );
    s.state.settlements.get_mut(s.id).unwrap().radius = 1;
    lapse(&mut s);
    assert_eq!(
        executor::provenance_refusal(&s.state, s.id, &s.handle),
        None
    );
    assert!(!step(&mut s).unwrap());
    assert!(step(&mut s).unwrap());
    assert_eq!(at(&s, 5), Some(named(&s.state, "minecraft:dirt")));
    assert_eq!(stock(&s.state, "minecraft:cobblestone"), 1);
    assert_eq!(stock(&s.state, "minecraft:dirt"), 0);
    assert_eq!(carried(&s, "minecraft:dirt"), 15);
    assert_eq!(status(&s).consumed[0].quantity, 1);
    crate::plugin_structures::validate(&s.state).unwrap();
}

#[test]
fn lapsed_coverage_does_not_recheck_completed_cells_of_the_current_portion() {
    let mut s = scene(
        None,
        &[(5, "minecraft:stone"), (6, "minecraft:dirt")],
        &[],
        &[
            (Build, 5, "minecraft:oak_log", Some("minecraft:oak_log")),
            (Build, 6, "minecraft:oak_log", Some("minecraft:oak_log")),
        ],
    );
    s.state.settlements.get_mut(s.id).unwrap().radius = 1;
    assert!(!step(&mut s).unwrap());
    set(&mut s, 5, "minecraft:oak_planks");
    lapse(&mut s);
    assert!(step(&mut s).unwrap());
    assert_eq!(at(&s, 5), Some(named(&s.state, "minecraft:oak_planks")));
    assert_eq!(at(&s, 6), Some(named(&s.state, "minecraft:oak_log")));
    assert_eq!(carried(&s, "minecraft:oak_log"), 14);
    assert_eq!(total_stock(&s.state), 0);
}

// --- shared native helpers ---------------------------------------------------

fn journal(state: &mut TickState, writer: &mut JournalWriter) {
    let (output, _, _) = crate::tick::run_tick(state, &[]);
    let entries = crate::core::journal_entries_for_tick(state, &output).unwrap();
    writer.append(output.tick, output.tick, &entries).unwrap();
    writer.flush().unwrap();
}

/// The world recovered from a copy of the native store in `dir`, carrying the
/// real server registry like production does.
fn restore(like: &Scene, dir: &Path) -> Scene {
    let mut state = reopen(dir).unwrap();
    state.registry = registry();
    Scene {
        state,
        id: like.id,
        builder: like.builder,
        handle: like.handle.clone(),
    }
}

/// Owner D27-4 across a real restart: the terrain portion clears the planner's
/// own ground and pays nothing for it, while a player's plank on the cell next
/// to it pays its own drop once. The world is checkpointed after the terrain
/// stage publishes and reopened from disk before the build stage runs.
#[test]
fn a_terrain_stage_restart_pays_planks_once_and_dirt_nothing() {
    let work = tempfile::tempdir().unwrap();
    let live = work.path().join("live");
    std::fs::create_dir_all(&live).unwrap();
    let config = CoreConfig::new(live.clone(), 42);
    let mut s = scene(
        Some(&live),
        &[(5, "minecraft:oak_planks"), (6, "minecraft:dirt")],
        &[],
        &[
            (executor::PortionKind::Terrain, 5, "minecraft:air", None),
            (executor::PortionKind::Terrain, 6, "minecraft:air", None),
            (
                executor::PortionKind::Build,
                7,
                "minecraft:oak_log",
                Some("minecraft:oak_log"),
            ),
        ],
    );
    assert_eq!(
        status(&s)
            .stages
            .iter()
            .map(|stage| stage.stage.as_str())
            .collect::<Vec<_>>(),
        ["terrain", "build"],
        "the plan carries the terrain marker as its own persisted stage"
    );
    s.state.tick_control.set_frozen(true);
    let (output, _, _) = crate::tick::run_tick(&mut s.state, &[]);
    crate::core::journal_entries_for_tick(&mut s.state, &output).unwrap();
    checkpoint(&mut s.state, &config);
    let mut writer = JournalWriter::open_test(&live, 1).unwrap();
    // Run the terrain stage out, journaling every step to the WAL, and stop
    // before the build stage publishes.
    while status(&s).current_stage_index == 0 && status(&s).state != ScriptStructureState::Committed
    {
        step(&mut s).unwrap();
        journal(&mut s.state, &mut writer);
    }
    drop(writer);
    assert_eq!(
        status(&s).current_stage_index,
        1,
        "the terrain stage is done and the build stage has not started"
    );
    let stopped = work.path().join("stopped");
    copy_world(&live, &stopped);
    let mut restored = restore(&s, &stopped);
    drop(s);
    // The terrain stage's progress and its credit are durable: the restart
    // resumes at the build stage, not before the terrain stage.
    assert_eq!(
        status(&restored).current_stage_index,
        1,
        "the restart resumes at the build stage"
    );
    assert_eq!(
        stock(&restored.state, "minecraft:oak_planks"),
        1,
        "the terrain stage's plank credit survived the restart"
    );
    assert_eq!(
        stock(&restored.state, "minecraft:dirt"),
        0,
        "the terrain stage paid nothing for the planner's ground"
    );
    while status(&restored).state != ScriptStructureState::Committed {
        step(&mut restored).unwrap();
    }
    // The player's planks paid once, the planner's ground paid nothing, and the
    // build stage still placed its log.
    assert_eq!(
        stock(&restored.state, "minecraft:oak_planks"),
        1,
        "the player's plank pays its own drop exactly once across the restart"
    );
    assert_eq!(
        stock(&restored.state, "minecraft:dirt"),
        0,
        "the planner's own ground pays nothing"
    );
    assert_eq!(
        restored.state.world.block_at(7, Y, Z),
        Some(named(&restored.state, "minecraft:oak_log")),
        "the build stage still places its block after the restart"
    );
    crate::plugin_structures::validate(&restored.state).unwrap();
}

#[test]
fn planned_upgrade_cut_and_terrain_credits_survive_a_native_restart_before_build() {
    use crate::settlements::construction::tests::{complete, fund, start};

    let work = tempfile::tempdir().unwrap();
    let names = [
        "minecraft:spruce_planks",
        "minecraft:cobblestone",
        "minecraft:glass",
        "minecraft:dirt",
    ];
    let balances = |s: &Scene| names.map(|name| stock(&s.state, name) + carried(s, name));
    let mut control: Option<([i32; 4], [i32; 4])> = None;
    for player_blocks in [false, true] {
        let live = work
            .path()
            .join(if player_blocks { "player" } else { "control" });
        std::fs::create_dir_all(&live).unwrap();
        let (mut state, id, builder) = native_fixture(&live);
        state.registry = registry();
        start(&mut state, id, "house", 1, None);
        let origin = state.settlements.get(id).unwrap().projects[0].origin;
        fund(&mut state, "house", 1);
        complete(&mut state, id, builder);
        assert!(state.settlements.get(id).unwrap().projects.is_empty());
        let building = *state
            .settlements
            .get(id)
            .unwrap()
            .buildings
            .keys()
            .next()
            .unwrap();
        let project = Project {
            settlement: id,
            blueprint: "house".into(),
            level: 2,
            origin,
            rotation: 0,
            building: Some(building),
            structure: String::new(),
            ordered: true,
            builder: None,
            order_seq: None,
        };
        let mut placed = Vec::new();
        if player_blocks {
            let (_, plan) = crate::settlements::construction::preparation::planned_cells(
                &state,
                &project,
                "oak",
                &mut Default::default(),
            )
            .unwrap();
            let mut records = Vec::new();
            for (index, name) in names.iter().enumerate() {
                let foreign = named(&state, name);
                let at = plan
                    .iter()
                    .find(|cell| {
                        cell.portion == Build
                            && cell.at[1] > origin[1]
                            && !placed.contains(&cell.at)
                            && state
                                .registry
                                .blocks
                                .by_id(mc_world::BlockStateId(cell.state))
                                .unwrap()
                                .block
                                .raw_id
                                != state
                                    .registry
                                    .blocks
                                    .by_id(mc_world::BlockStateId(foreign))
                                    .unwrap()
                                    .block
                                    .raw_id
                    })
                    .unwrap_or_else(|| panic!("a distinct placement cell for {name}"))
                    .at;
                assert!(state.settlements.get(id).unwrap().contains(at));
                let before = state.world.block_at(at[0], at[1], at[2]).unwrap();
                state.world.set_block(at[0], at[1], at[2], foreign);
                records.push(crate::block_log::Record {
                    seq: index as u64 + 1,
                    tick: Some(1),
                    time: 0,
                    actor: Arc::from("player"),
                    pos: at,
                    change: crate::block_log::Change::Block {
                        before,
                        after: foreign,
                        entity: None,
                    },
                    rolled_back: false,
                });
                placed.push(at);
            }
            state.block_log = crate::block_log::BlockLog::restore(
                crate::config::BlockLogSettings {
                    enabled: true,
                    retention_secs: 0,
                    max_records: 1_000,
                },
                vec![crate::block_log::Delta {
                    records,
                    marks: Vec::new(),
                    coverage: 0,
                }],
            );
            let (_, plan) = crate::settlements::construction::preparation::planned_cells(
                &state,
                &project,
                "oak",
                &mut Default::default(),
            )
            .unwrap();
            for (index, at) in placed.iter().enumerate() {
                assert!(state.block_log.player_touched(*at));
                let kind = if index == 3 {
                    executor::PortionKind::Terrain
                } else {
                    Cut
                };
                assert!(
                    plan.iter()
                        .any(|cell| cell.at == *at && cell.portion == kind),
                    "{} belongs to the real planner's {kind:?} portion",
                    names[index]
                );
            }
        }
        fund(&mut state, "house", 2);
        start(&mut state, id, "house", 2, Some(building));
        let handle = state.settlements.get(id).unwrap().projects[0]
            .structure
            .clone();
        let mut s = Scene {
            builder: state.entities.row(builder).uuid,
            state,
            id,
            handle,
        };
        let build = status(&s)
            .stages
            .iter()
            .position(|stage| stage.stage == "build")
            .unwrap();
        if player_blocks {
            for stage in ["cut", "terrain"] {
                assert!(
                    status(&s)
                        .stages
                        .iter()
                        .position(|plan| plan.stage == stage)
                        .unwrap()
                        < build
                );
            }
        }
        s.state.tick_control.set_frozen(true);
        let (output, _, _) = crate::tick::run_tick(&mut s.state, &[]);
        crate::core::journal_entries_for_tick(&mut s.state, &output).unwrap();
        s.state
            .world
            .mark_block_entity_dirty(crate::boundary::BlockPos { x: 1, y: Y, z: 1 });
        checkpoint(&mut s.state, &CoreConfig::new(live.clone(), 42));
        let mut writer = JournalWriter::open_test(&live, 1).unwrap();
        for _ in 0..4096 {
            if status(&s).current_stage_index as usize >= build {
                break;
            }
            journaled_attempt(&mut s.state, id, builder, &mut writer);
        }
        let stopped = status(&s);
        assert_eq!(
            (
                stopped.current_stage_index as usize,
                stopped.completed_work_units
            ),
            (build, 0)
        );
        let before_restart = balances(&s);
        if let Some((before, _)) = control {
            // Ordinary extraction has no Silk Touch: glass has no item drop.
            assert_eq!(
                std::array::from_fn::<_, 4, _>(|i| before_restart[i] - before[i]),
                [1, 1, 0, 0],
                "Cut pays each ordinary drop once; Terrain pays no dirt"
            );
            for at in &placed {
                assert_eq!(
                    s.state.world.block_at(at[0], at[1], at[2]),
                    Some(s.state.registry.states.air)
                );
            }
        }
        drop(writer);
        let saved = live.with_extension("restart");
        copy_world(&live, &saved);
        let mut restored = restore(&s, &saved);
        assert_eq!(
            balances(&restored),
            before_restart,
            "storage plus carry survives native replay"
        );
        let reopened = status(&restored);
        assert_eq!(
            (reopened.current_stage_index, reopened.completed_work_units),
            (stopped.current_stage_index, 0),
            "replay resumes before the first Build publication"
        );
        crate::plugin_structures::validate(&restored.state).unwrap();
        let builder = restored
            .state
            .entities
            .slot_of_uuid(restored.builder)
            .unwrap();
        let mut writer = JournalWriter::open_test(&saved, 1).unwrap();
        for _ in 0..4096 {
            if restored
                .state
                .settlements
                .get(id)
                .unwrap()
                .projects
                .is_empty()
            {
                break;
            }
            journaled_attempt(&mut restored.state, id, builder, &mut writer);
        }
        assert!(
            restored
                .state
                .settlements
                .get(id)
                .unwrap()
                .projects
                .is_empty(),
            "upgrade certifies"
        );
        assert_eq!(status(&restored).state, ScriptStructureState::Committed);
        let after = balances(&restored);
        if let Some((_, completed)) = control {
            assert_eq!(
                std::array::from_fn::<_, 4, _>(|i| after[i] - completed[i]),
                [1, 1, 0, 0],
                "Build neither loses nor recredits the player's drops; dirt pays nothing"
            );
        } else {
            control = Some((before_restart, after));
        }
        assert!(!executor::reopen_emptied(&mut restored.state, id, &restored.handle).unwrap());
        assert_eq!(
            balances(&restored),
            after,
            "completion retry has no second credit"
        );
        crate::plugin_structures::validate(&restored.state).unwrap();
    }
}
