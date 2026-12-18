//! B-min: bounded solid terrain, whole-sweep lot ranking, credited cuts.
use super::site_tests::{Site, storage_lots, street_plateau};
use super::tests::{attempt, complete, fixture, fund, open_plan, request_started};
use super::*;
use crate::settlements::allocator::tests::block;

const FLOOR: i32 = 200;

/// A seven-by-seven-chunk plateau with the fixture chest kept: the street plan
/// then has more than one 64-candidate cursor batch of storage lots.
pub(super) fn wide_plan(state: &mut TickState) {
    let chunks = rustc_hash::FxHashMap::from_iter(
        (-3..=3).flat_map(|x| (-3..=3).map(move |z| (crate::boundary::ChunkPos { x, z }, 0))),
    );
    state.world.ensure_blocking(&chunks);
    for x in -48i32..64 {
        for z in -48i32..64 {
            for y in FLOOR - 10..=FLOOR {
                state.world.set_block(x, y, z, state.registry.states.stone);
            }
            for y in FLOOR + 1..224 {
                if (x, y, z) != (1, 201, 1) {
                    state.world.set_block(x, y, z, state.registry.states.air);
                }
            }
        }
    }
}

/// Re-places and registers the fixture's stock container.
pub(super) fn restore_stock(state: &mut TickState) {
    // Loading the extra chunks re-syncs block entities from the fresh chunks,
    // which drops the fixture's container: re-place and register it canonically.
    let chest = block(state, "minecraft:chest", &[]);
    state.world.set_block(1, 201, 1, chest);
    crate::block_entity_defaults::after_blocks(
        state,
        &[(crate::boundary::BlockPos { x: 1, y: 201, z: 1 }, chest)],
    );
    state.block_entities.insert(
        (1, 201, 1),
        crate::tick::BlockEntityState {
            slots: vec![mc_data::ItemStack::EMPTY; 27],
            furnace: None,
        },
    );
    state.world.fold_overlay();
}

fn item(state: &TickState, name: &str) -> u32 {
    state
        .registry
        .items
        .id_of(&mc_data::Identifier::parse(format!("minecraft:{name}")).unwrap())
        .unwrap()
}

fn stock(state: &TickState, item: u32) -> i64 {
    state.block_entities[&(1, 201, 1)]
        .slots
        .iter()
        .filter(|stack| !stack.is_empty() && stack.item_id == item)
        .map(|stack| i64::from(stack.count))
        .sum()
}

/// What the fixture builder still carries of one item.
fn carried(state: &TickState, slot: crate::entities::EntitySlot, item: u32) -> i64 {
    state
        .entities
        .row(slot)
        .villager
        .as_ref()
        .map(|villager| {
            villager
                .inventory
                .iter()
                .flatten()
                .filter(|stack| stack.item_id == item && stack.count > 0)
                .map(|stack| i64::from(stack.count))
                .sum()
        })
        .unwrap_or(0)
}

fn name_of(state: &TickState, at: [i32; 3]) -> &str {
    state
        .world
        .block_at(at[0], at[1], at[2])
        .and_then(|block| state.registry.blocks.by_id(mc_world::BlockStateId(block)))
        .map_or("unloaded", |definition| definition.block.id.path())
}

/// The lot an owner order takes on the flat fixture: the first free one.
fn first_lot(state: &TickState, id: SettlementId) -> Site {
    let sites = storage_lots(state, id);
    let site = sites
        .iter()
        .find(|site| !site.within(1, 1))
        .copied()
        .expect("a free storage lot");
    assert!(site_free(
        state,
        state.settlements.get(id).unwrap(),
        site.lot.origin,
        site.size
    ));
    site
}

/// One lot only: every other lot cell is solid, so the sweep has no choice and
/// the test's own terrain edit is what the plan must handle.
fn only_lot(state: &mut TickState, id: SettlementId) -> Site {
    open_plan(state);
    fund(state, "storage", 1);
    let site = first_lot(state, id);
    street_plateau(state, id, &[site]);
    site
}

/// A column whose authored blueprint leaves `FLOOR + 1 ..= FLOOR + height`
/// empty, so a test pillar there is terrain, not an authored cell. `skip`
/// takes the n-th such column, which lets a test place a pillar and dig a
/// foundation hole in two different columns of the same lot.
fn free_column(state: &TickState, site: &Site, height: i32, skip: usize) -> [i32; 2] {
    let level = blueprints::get(&state.registry, "storage")
        .unwrap()
        .level(1)
        .unwrap()
        .rotated(Rotation::from_quarter_turns(site.lot.rotation));
    let floor = site.lot.origin[1];
    let [ox, _, oz] = site.lot.origin;
    let mut free = Vec::new();
    for x in ox..ox + i32::from(site.size[0]) {
        for z in oz..oz + i32::from(site.size[2]) {
            let authored_above = level.blocks.iter().any(|(offset, _)| {
                let [ax, ay, az] = level.world(site.lot.origin, *offset);
                ax == x && az == z && ay > floor && ay <= floor + height
            });
            if !authored_above {
                free.push([x, z]);
            }
        }
    }
    free.get(skip)
        .copied()
        .unwrap_or_else(|| panic!("no authored-free column {skip} in the storage lot"))
}

/// The refusal survey's own measure of one lot, floor set included.
fn lot_cost(
    state: &TickState,
    record: &SettlementRecord,
    blueprint: &blueprints::Blueprint,
    site: &Site,
) -> Result<site_refusals::Cost, site_refusals::Reason> {
    lot_cost_at(state, record, blueprint, site.lot.origin, site.lot.rotation)
}

/// The same survey for a bare lot origin and rotation.
fn lot_cost_at(
    state: &TickState,
    record: &SettlementRecord,
    blueprint: &blueprints::Blueprint,
    origin: [i32; 3],
    rotation: u8,
) -> Result<site_refusals::Cost, site_refusals::Reason> {
    let floors = site_refusals::floor_columns(blueprint, rotation);
    site_refusals::check(
        state,
        record,
        origin,
        blueprint.footprint(Rotation::from_quarter_turns(rotation)),
        record.founding.as_ref(),
        &mut Default::default(),
        Some(&floors),
    )
}

/// A cut pillar the plan owns, and the item its cuts credit.
struct Pillar {
    cells: Vec<[i32; 3]>,
    item: u32,
}

fn pillar(state: &mut TickState, site: &Site, name: &str, drop: &str, height: i32) -> Pillar {
    let [x, z] = free_column(state, site, height, 0);
    let placed = block(state, &format!("minecraft:{name}"), &[]);
    let cells: Vec<[i32; 3]> = (1..=height)
        .map(|step| [x, site.lot.origin[1] + step, z])
        .collect();
    for at in &cells {
        state.world.set_block(at[0], at[1], at[2], placed);
    }
    state.world.fold_overlay();
    Pillar {
        cells,
        item: item(state, drop),
    }
}

/// Dig one lot column: its support drops `depth` blocks under the floor. The
/// column is a different one from the test pillar's, so the pillar never
/// becomes the column's own surface.
fn dig(state: &mut TickState, site: &Site, depth: i32) {
    let [x, z] = free_column(state, site, 3, 1);
    let floor = site.lot.origin[1];
    state
        .world
        .set_block(x, floor - depth, z, state.registry.states.stone);
    for y in floor - depth + 1..=floor {
        state.world.set_block(x, y, z, state.registry.states.air);
    }
    state.world.fold_overlay();
}

/// The storage lot has both an inaccessible shaft and a recoverable cut.
pub(super) fn sealed_shaft_with_cut(state: &mut TickState, id: SettlementId) -> Site {
    let site = only_lot(state, id);
    dig(state, &site, 30);
    pillar(state, &site, "stone", "cobblestone", 1);
    site
}

fn manifest(
    state: &TickState,
    project: &Project,
) -> (ScriptWorldBounds, Vec<executor::PlannedCell>) {
    preparation::planned_cells(
        state,
        project,
        "oak",
        &mut super::super::forestry::Clearance::default(),
    )
    .expect("the admitted lot still plans")
}

fn project_at(id: SettlementId, site: &Site) -> Project {
    Project {
        settlement: id,
        blueprint: "storage".into(),
        level: 1,
        origin: site.lot.origin,
        rotation: site.lot.rotation,
        building: None,
        structure: String::new(),
        ordered: true,
        builder: None,
        order_seq: None,
    }
}

/// Storage lots in the order the construction planner's cursor walks them.
fn planner_lots(state: &TickState, id: SettlementId) -> Vec<Site> {
    let record = state.settlements.get(id).unwrap();
    let blueprint = blueprints::get(&state.registry, "storage").unwrap();
    let mut network = layout::Network::for_construction(state, record);
    network
        .frontage()
        .into_iter()
        .enumerate()
        .filter_map(|(front, (at, normal))| {
            let lot = network.lot(blueprint, at, normal)?;
            Some(Site {
                front: u32::try_from(front).unwrap(),
                lot,
                size: blueprint.footprint(Rotation::from_quarter_turns(lot.rotation)),
            })
        })
        .collect()
}

/// Main's correction: only a completed sweep may admit, and then the cheapest
/// lot over the whole cursor sweep — never the first legal one in the batch.
#[test]
fn cheapest_lot_beyond_the_first_cursor_batch_wins_the_completed_sweep() {
    let (mut state, id, _) = fixture();
    wide_plan(&mut state);
    restore_stock(&mut state);
    fund(&mut state, "storage", 1);
    let blueprint = blueprints::get(&state.registry, "storage").unwrap();
    let images = executor::source_images(&state, id);
    assert_eq!(images.len(), 1, "the fixture stock is the only source");
    let record = state.settlements.get(id).unwrap().clone();
    // A batch-sized budget cannot finish the sweep: nothing is admitted and the
    // cursor parks inside the remaining candidates.
    let mut batch = site_refusals::Sweeps::default();
    let short = site_project(
        &state,
        &record,
        std::iter::once(blueprint),
        &mut batch,
        0,
        SITE_ATTEMPTS,
        &images,
    );
    assert!(short.site.is_none(), "a partial sweep admits nothing");
    assert!(short.running, "a partial sweep keeps searching");
    assert!(short.cursor > 0, "a partial sweep parks its cursor");
    // Dear the first three legal lots up by digging under their floors, which
    // leaves the walkable surface (the frontage walk) untouched.
    let sites = planner_lots(&state, id);
    assert!(
        sites.len() > SITE_ATTEMPTS as usize,
        "the plan needs lots beyond one batch: {}",
        sites.len()
    );
    // An interior column that is neither an authored floor cell nor authored
    // above the floor, so the dug depth is the lot's own fill.
    let dig = |site: &Site| -> [i32; 2] {
        let floors = site_refusals::floor_columns(blueprint, site.lot.rotation);
        let [ox, _, oz] = site.lot.origin;
        for dx in 1..i32::from(site.size[0]) - 1 {
            for dz in 1..i32::from(site.size[2]) - 1 {
                if !floors.contains(&[dx, dz]) {
                    return [ox + dx, oz + dz];
                }
            }
        }
        panic!("no plain floor cell");
    };
    // Every lot the first cursor batch can reach pays for a dug floor, so the
    // sweep's minimum cannot come from inside that batch.
    let legal: Vec<_> = sites
        .iter()
        .filter(|site| site.front < SITE_ATTEMPTS)
        .filter(|site| lot_cost(&state, &record, blueprint, site).is_ok())
        .map(|site| (site.lot.origin, site.lot.rotation, dig(site)))
        .collect();
    assert!(!legal.is_empty(), "the first batch holds legal lots");
    let air = state.registry.states.air;
    for (origin, _, [x, z]) in &legal {
        for y in origin[1] - 3..=origin[1] {
            state.world.set_block(*x, y, *z, air);
        }
    }
    state.world.fold_overlay();
    // The walkable surface is unchanged, so the planner walks the same lots.
    assert_eq!(planner_lots(&state, id).len(), sites.len());
    let first_legal = sites
        .iter()
        .find(|site| lot_cost(&state, &record, blueprint, site).is_ok())
        .expect("a legal lot");
    assert!(
        lot_cost(&state, &record, blueprint, first_legal)
            .expect("still legal")
            .fill
            > 0,
        "the first legal lot now pays for its dug floor"
    );
    // The completed sweep ranks the whole cursor and admits the cheapest lot.
    let mut sweeps = site_refusals::Sweeps::default();
    let pass = site_project(
        &state,
        &record,
        std::iter::once(blueprint),
        &mut sweeps,
        0,
        u32::MAX,
        &images,
    );
    let site = pass
        .site
        .expect("the completed sweep admits its cheapest lot");
    assert!(!pass.running, "the sweep completed");
    assert_eq!(pass.cursor, 0, "a completed sweep restarts its cursor");
    assert_ne!(
        (site.project.origin, site.project.rotation),
        (first_legal.lot.origin, first_legal.lot.rotation),
        "the cheapest lot wins over the first legal one"
    );
    let winner_front = sites
        .iter()
        .find(|lot| {
            lot.lot.origin == site.project.origin && lot.lot.rotation == site.project.rotation
        })
        .expect("the winner is a planner lot")
        .front;
    assert!(
        winner_front >= SITE_ATTEMPTS,
        "the winner sits beyond the first batch: {winner_front}"
    );
    let winner_cost = lot_cost_at(
        &state,
        &record,
        blueprint,
        site.project.origin,
        site.project.rotation,
    )
    .expect("the winner is legal")
    .total();
    for other in &sites {
        if let Ok(cost) = lot_cost(&state, &record, blueprint, other) {
            assert!(
                winner_cost <= cost.total(),
                "no legal lot beats the winner at {:?}",
                other.lot.origin
            );
        }
    }
    // Admission: the planner runs the same sweep and takes the same winner.
    let mut admitted = None;
    for _ in 0..64 {
        plan(&mut state, id);
        if let Some(project) = state.settlements.get(id).unwrap().projects.first().cloned() {
            admitted = Some(project);
            break;
        }
    }
    let project = admitted.expect("the completed sweep admits its cheapest lot");
    assert_eq!(
        (project.origin, project.rotation),
        (site.project.origin, site.project.rotation)
    );
}

/// Inside the territory the fill below the floor is levelled as deep as a stand
/// reaches, and a hillside above the authored roof is a cut (owner D7/D45); what
/// the excavation path cannot credit still refuses.
#[test]
fn the_fill_below_the_floor_and_the_roof_block_are_levelled_within_reach() {
    let (mut state, id, _) = fixture();
    state.settlements.get_mut(id).unwrap().radius = 200;
    let record = state.settlements.get(id).unwrap().clone();
    let origin = [5, FLOOR, 5];
    let size = [3, 5, 3];
    let column = |state: &TickState| {
        site_refusals::check(
            state,
            &record,
            origin,
            size,
            None,
            &mut Default::default(),
            None,
        )
    };
    let (air, stone) = (state.registry.states.air, state.registry.states.stone);
    assert_eq!(column(&state).map(|cost| cost.total()), Ok(0));
    for (depth, filled) in [(4, 4), (5, 5), (8, 8), (12, 12)] {
        for y in FLOOR - 40..=FLOOR {
            state.world.set_block(6, y, 6, air);
        }
        state.world.set_block(6, FLOOR - depth, 6, stone);
        state.world.fold_overlay();
        assert_eq!(
            column(&state).map(|cost| cost.fill),
            Ok(filled),
            "a fill column {depth} blocks deep is levelled inside the territory"
        );
    }
    // A shaft no ramp fits in, deeper than any stand's reach: a named refusal,
    // never a shaft the builder stalls on.
    for y in FLOOR - 40..=FLOOR {
        state.world.set_block(6, y, 6, air);
    }
    state.world.set_block(6, FLOOR - 30, 6, stone);
    state.world.fold_overlay();
    assert_eq!(
        column(&state).err(),
        Some(site_refusals::Reason::TerrainNoAccess)
    );
    // Restore the flat lot; the cut inside the authored top, then above it.
    for y in FLOOR - 80..=FLOOR {
        state.world.set_block(6, y, 6, air);
    }
    state.world.set_block(6, FLOOR, 6, stone);
    state.world.set_block(6, FLOOR + 4, 6, stone);
    state.world.fold_overlay();
    assert_eq!(column(&state).map(|cost| cost.cut), Ok(1));
    state.world.set_block(6, FLOOR + 4, 6, air);
    state.world.set_block(6, FLOOR + 5, 6, stone);
    state.world.fold_overlay();
    assert_eq!(
        column(&state).map(|cost| cost.cut),
        Ok(1),
        "a roof block above the authored top is cut inside the territory"
    );
    state
        .world
        .set_block(6, FLOOR + 5, 6, block(&state, "minecraft:iron_ore", &[]));
    state.world.fold_overlay();
    assert_eq!(
        column(&state).err(),
        Some(site_refusals::Reason::CutBeyondEnvelope),
        "ore is not excavatable: refused, not silently destroyed"
    );
}

/// Liquid in the work volume and lava in the one-cell shell are named refusals.
#[test]
fn liquid_in_the_volume_and_lava_in_the_shell_refuse_the_site() {
    let (mut state, id, _) = fixture();
    let record = state.settlements.get(id).unwrap().clone();
    let origin = [5, FLOOR, 5];
    let size = [3, 5, 3];
    let refuse = |state: &TickState| {
        site_refusals::check(
            state,
            &record,
            origin,
            size,
            None,
            &mut Default::default(),
            None,
        )
        .err()
    };
    assert_eq!(refuse(&state), None);
    let water = state.registry.states.water;
    state.world.set_block(6, FLOOR + 2, 6, water);
    state.world.fold_overlay();
    assert_eq!(refuse(&state), Some(site_refusals::Reason::LiquidInWork));
    state
        .world
        .set_block(6, FLOOR + 2, 6, state.registry.states.air);
    // The shell is one cell wide, outside the lot's own footprint.
    let lava = state.registry.states.lava_levels[0];
    state.world.set_block(4, FLOOR + 1, 6, lava);
    state.world.fold_overlay();
    assert_eq!(refuse(&state), Some(site_refusals::Reason::LavaShell));
    state
        .world
        .set_block(4, FLOOR + 1, 6, state.registry.states.air);
    state.world.fold_overlay();
    assert_eq!(refuse(&state), None);
}

/// One and the same column needs a cut above the floor and fill below it.
#[test]
fn a_cut_overhang_cannot_hide_an_unreachable_or_unpaid_foundation() {
    let (mut state, id, builder) = fixture();
    let site = only_lot(&mut state, id);
    let blueprint = blueprints::get(&state.registry, "storage").unwrap();
    let door = door_column(&state, &site);
    let level = blueprint
        .level(1)
        .unwrap()
        .rotated(Rotation::from_quarter_turns(site.lot.rotation));
    let [x, floor, z] = level
        .blocks
        .iter()
        .map(|(offset, _)| level.world(site.lot.origin, *offset))
        .find(|&[x, y, z]| y == FLOOR && [x, z] != door)
        .unwrap();
    let (air, stone) = (state.registry.states.air, state.registry.states.stone);
    state.world.set_block(x, floor + 3, z, stone);
    state.world.set_block(x, floor - 30, z, stone);
    for y in floor - 29..=floor {
        state.world.set_block(x, y, z, air);
    }
    state.world.fold_overlay();
    let record = state.settlements.get(id).unwrap().clone();
    assert_eq!(
        lot_cost(&state, &record, blueprint, &site).err(),
        Some(site_refusals::Reason::TerrainNoAccess),
        "the ledge is removed, not a stand or a foundation over the shaft"
    );
    state.world.set_block(x, floor - 4, z, stone);
    state.world.fold_overlay();
    let cost = lot_cost(&state, &record, blueprint, &site).unwrap();
    assert_eq!(
        (cost.cut, cost.fill),
        (1, 3),
        "the authored floor pays for its own row"
    );
    let before = stock_dirt(&mut state, 1);
    let dirt = item(&state, "dirt");
    request_started(&mut state, id, "storage");
    assert_eq!(
        state.settlements.get(id).unwrap().projects[0].origin,
        site.lot.origin
    );
    complete(&mut state, id, builder);
    assert_eq!(
        stock(&state, dirt) + carried(&state, builder, dirt),
        before - 3
    );
    for y in floor - 3..floor {
        assert_eq!(name_of(&state, [x, y, z]), "dirt");
    }
    assert_eq!(name_of(&state, [x, floor, z]), "cobblestone");
    assert_ne!(name_of(&state, [x, floor + 3, z]), "stone");
}

#[test]
fn survey_checks_the_top_edge_and_overlay_across_section_boundaries() {
    let (mut state, _, _) = fixture();
    open_plan(&mut state);
    let (stone, air) = (state.registry.states.stone, state.registry.states.air);
    state.world.set_block(-1, 207, 0, stone);
    state.world.set_block(-1, 208, 0, stone);
    state.world.fold_overlay();
    let surface = |s: &TickState, top, bottom| {
        surface_y_between(s, bottom..=top, -1, 0, None, &mut Default::default())
    };
    assert_eq!(surface(&state, 207, 201), None, "roof just above window");
    assert_eq!(surface(&state, 208, 201), Some(208));
    state.world.set_block(-1, 208, 0, air);
    assert_eq!(surface(&state, 207, 207), Some(207));
    assert_eq!(surface(&state, 209, 207), Some(207));
    state.world.set_block(-1, 207, 0, air);
    assert_eq!(surface(&state, 209, 200), Some(200));
    assert_eq!(surface(&state, 209, 201), None);
}

/// A cut's solid is credited once, and the plan's own foundation is bought
/// from real stock in the same bill.
#[test]
fn excavated_solids_are_credited_once_and_the_fill_is_debited() {
    let (mut state, id, builder) = fixture();
    let site = only_lot(&mut state, id);
    let pillar = pillar(&mut state, &site, "sand", "sand", 2);
    dig(&mut state, &site, 2);
    let project = project_at(id, &site);
    let (_, cells) = manifest(&state, &project);
    let [dx, dz] = free_column(&state, &site, 3, 1);
    assert_eq!(
        super::surface_y_for_lot(
            &state,
            site.lot.origin[1],
            dx,
            dz,
            None,
            &mut Default::default()
        ),
        Some(site.lot.origin[1] - 2),
        "the dug column's own support is the premise of this test"
    );
    let cuts = cells
        .iter()
        .filter(|cell| pillar.cells.contains(&cell.at))
        .count();
    assert_eq!(cuts, pillar.cells.len(), "every pillar cell is a cut");
    let fills = cells
        .iter()
        .filter(|cell| cell.resource.as_deref() == Some("minecraft:dirt"))
        .count();
    assert!(fills > 0, "the dug column needs foundation dirt");
    let dirt_item = item(&state, "dirt");
    let (sand, dirt) = (stock(&state, pillar.item), stock(&state, dirt_item));
    // The foundation is bought from real stock: deliver it before admission.
    {
        let slots = &mut state.block_entities.get_mut(&(1, 201, 1)).unwrap().slots;
        let free = slots
            .iter()
            .position(|stack| stack.is_empty())
            .expect("the bill leaves a free slot");
        slots[free] = mc_data::ItemStack::new(dirt_item, 8);
    }
    let dirt = dirt + 8;
    request_started(&mut state, id, "storage");
    let project = state
        .settlements
        .get(id)
        .unwrap()
        .projects
        .first()
        .cloned()
        .unwrap();
    assert_eq!(project.origin, site.lot.origin);
    complete(&mut state, id, builder);
    assert_eq!(
        stock(&state, pillar.item),
        sand + cuts as i64,
        "excavated solids credited exactly once"
    );
    // Conservation: what storage and the builder's hands hold together equals
    // the stock after delivery minus what the plan placed.
    assert_eq!(
        stock(&state, dirt_item) + carried(&state, builder, dirt_item),
        dirt - fills as i64,
        "the fill is bought from storage, never conjured"
    );
    for at in &pillar.cells {
        assert_ne!(name_of(&state, *at), "sand", "no sand survives at {at:?}");
    }
}

/// Full storage and carry wait: the cut and its material stay until space exists.
#[test]
fn a_full_store_and_carry_wait_without_editing_or_losing_the_excavated_block() {
    let (mut state, id, builder) = fixture();
    let site = only_lot(&mut state, id);
    let pillar = pillar(&mut state, &site, "sand", "sand", 1);
    let sticks = item(&state, "stick");
    {
        let slots = &mut state.block_entities.get_mut(&(1, 201, 1)).unwrap().slots;
        let free = slots
            .iter()
            .position(|stack| stack.is_empty())
            .expect("the bill leaves room");
        for slot in &mut slots[free..] {
            *slot = mc_data::ItemStack::new(sticks, 64);
        }
    }
    request_started(&mut state, id, "storage");
    for slot in &mut state
        .entities
        .row_mut(builder)
        .villager
        .as_mut()
        .unwrap()
        .inventory
    {
        *slot = Some(mc_data::ItemStack::new(sticks, 64));
    }
    for _ in 0..3 {
        attempt(&mut state, id, builder);
    }
    assert_eq!(
        name_of(&state, pillar.cells[0]),
        "sand",
        "full storage and carry must not edit the cell"
    );
    assert_eq!(stock(&state, pillar.item), 0, "nothing may be lost either");
    // One free slot is enough for the credit.
    let slots = &mut state.block_entities.get_mut(&(1, 201, 1)).unwrap().slots;
    let filled = slots
        .iter()
        .rposition(|stack| !stack.is_empty())
        .expect("filled store");
    slots[filled] = mc_data::ItemStack::EMPTY;
    for _ in 0..3 {
        attempt(&mut state, id, builder);
    }
    assert_eq!(stock(&state, pillar.item), pillar.cells.len() as i64);
    for at in &pillar.cells {
        assert_ne!(
            name_of(&state, *at),
            "sand",
            "the cut applies once space exists"
        );
    }
}

/// The builder starts on the avenue beside the bell, and a player ticket keeps
/// the loaded plan simulated: the builder reaches the lot through real ticks,
/// never by teleport.
fn real_start(state: &mut TickState, builder: crate::entities::EntitySlot) {
    state.entities.set_pos(builder, [8.5, 201.0, 8.5]);
    for x in -1..=1 {
        for z in -1..=1 {
            state.tickets.insert(
                format!("terrain-real-{x}-{z}"),
                (crate::boundary::ChunkPos { x, z }, 0),
            );
        }
    }
    state.refresh_active_chunks(0);
}

/// Runs the real server tick (brain, navigator, planner, executor) until the
/// project's current stage index reaches `stage`, with no teleport and no
/// hand-bound builder. The fixture's storage chest lies behind the plateau walls
/// `only_lot` raises, opened by `open_storage_path`.
fn walk_through_stage(
    state: &mut TickState,
    id: SettlementId,
    builder: crate::entities::EntitySlot,
    stage: u32,
    limit: u32,
) -> Result<u32, String> {
    let structure = state.settlements.get(id).unwrap().projects[0]
        .structure
        .clone();
    for tick in 0..limit {
        state.day_time = 4000;
        crate::tick::run_tick(state, &[]);
        let status = executor::status(state, id, &structure).unwrap();
        if status.current_stage_index >= stage {
            return Ok(tick);
        }
    }
    Err(format!(
        "stalled: pos={:?} next={:?}",
        state.entities.pos(builder),
        executor::next_cell(state, id, &structure).ok().flatten(),
    ))
}

/// A one-block corridor from the fixture chest to the avenue where the builder
/// starts (`only_lot` walls every other lot column), so the builder walks to its
/// storage like any resident.
fn open_storage_path(state: &mut TickState) {
    let air = state.registry.states.air;
    for z in 2..=8 {
        for y in 201..=206 {
            state.world.set_block(1, y, z, air);
        }
    }
    for x in 1..=8 {
        for y in 201..=206 {
            state.world.set_block(x, y, 8, air);
        }
    }
    state.world.fold_overlay();
}

/// Real dirt for the fill: sixty-three per free chest slot (a full stack of
/// sixty-four sends a builder to deposit it, which is not what these tests walk).
fn stock_dirt(state: &mut TickState, stacks: usize) -> i64 {
    let dirt_item = item(state, "dirt");
    let slots = &mut state.block_entities.get_mut(&(1, 201, 1)).unwrap().slots;
    let mut placed = 0;
    for slot in slots
        .iter_mut()
        .filter(|stack| stack.is_empty())
        .take(stacks)
    {
        *slot = mc_data::ItemStack::new(dirt_item, 63);
        placed += 1;
    }
    assert!(placed > 0, "the bill leaves a free slot");
    stock(state, dirt_item)
}

/// The footprint column the lot's door opens from: the lot's floor is the ground
/// there, so a test terrain edit leaves it level.
fn door_column(state: &TickState, site: &Site) -> [i32; 2] {
    let [ex, _, ez] = blueprints::get(&state.registry, "storage")
        .unwrap()
        .level(1)
        .unwrap()
        .rotated(Rotation::from_quarter_turns(site.lot.rotation))
        .entrance
        .map(i32::from);
    [site.lot.origin[0] + ex, site.lot.origin[2] + ez]
}

/// The footprint columns of the lot's two west rows but the door's drop `depth`
/// under the floor: a trench whose rim is the ring around the lot. Returns the
/// trench's fill cells under the floor.
fn dig_pit(state: &mut TickState, site: &Site, depth: i32) -> Vec<[i32; 3]> {
    let floor = site.lot.origin[1];
    let [ox, _, oz] = site.lot.origin;
    let door = door_column(state, site);
    let mut cells = Vec::new();
    for x in ox..ox + 2 {
        for z in oz..oz + i32::from(site.size[2]) {
            if [x, z] == door {
                continue;
            }
            state
                .world
                .set_block(x, floor - depth, z, state.registry.states.stone);
            for y in floor - depth + 1..=floor {
                state.world.set_block(x, y, z, state.registry.states.air);
                if y < floor {
                    cells.push([x, y, z]);
                }
            }
        }
    }
    state.world.fold_overlay();
    cells
}

/// Owner D7/D45: a trench far deeper than any stand outside it reaches is
/// filled by a builder that walks down a ramp of its own fill blocks, then
/// climbs it back filling, with every block paid from real carry exactly once.
#[test]
fn a_pit_deeper_than_the_reach_is_ramped_and_filled_by_a_walking_builder() {
    let (mut state, id, builder) = fixture();
    let site = only_lot(&mut state, id);
    real_start(&mut state, builder);
    open_storage_path(&mut state);
    let pit = dig_pit(&mut state, &site, 20);
    stock_dirt(&mut state, 12);
    let dirt_item = item(&state, "dirt");
    let before = stock(&state, dirt_item) + carried(&state, builder, dirt_item);
    let record = state.settlements.get(id).unwrap().clone();
    let blueprint = blueprints::get(&state.registry, "storage").unwrap();
    let cost = lot_cost(&state, &record, blueprint, &site).expect("the pit lot is accepted");
    assert!(cost.units > 0, "the terrain plan reports what it cost");
    request_started(&mut state, id, "storage");
    walk_through_stage(&mut state, id, builder, 1, 40_000).expect("the pit is filled");
    for at in &pit {
        assert_ne!(name_of(&state, *at), "air", "the pit is filled at {at:?}");
    }
    // The Build stage starts as the fill ends: its first floor-row blocks are
    // real dirt too, but they are no pit cell.
    let floor = site.lot.origin[1];
    let mut built = 0;
    let [ox, _, oz] = site.lot.origin;
    for x in ox..ox + i32::from(site.size[0]) {
        for z in oz..oz + i32::from(site.size[2]) {
            if name_of(&state, [x, floor, z]) == "dirt" {
                built += 1;
            }
        }
    }
    assert_eq!(
        stock(&state, dirt_item) + carried(&state, builder, dirt_item),
        before - pit.len() as i64 - built,
        "one real dirt block per pit cell, none twice"
    );
}

#[test]
fn trench_fill_leaves_the_return_step_open_until_the_end() {
    let (mut state, id, _) = fixture();
    let site = only_lot(&mut state, id);
    let floor = site.lot.origin[1];
    dig_pit(&mut state, &site, 20);
    let plan = plan_pit(&state, id, &site, 20).expect("the dry trench has a ramp");

    // The first fill supports the step out to the rim. Keep the whole
    // column above that support open until the deeper work is done.
    let order = plan.order.fill;
    let [x, support_y, z] = order[0];
    let rim_cap = [x, floor, z];
    let cap = order.iter().position(|&cell| cell == rim_cap);
    let last_below_rim = order.iter().rposition(|cell| cell[1] < floor);
    assert!(
        matches!((cap, last_below_rim), (Some(cap), Some(last)) if cap > last),
        "the fill must close the return column {rim_cap:?} after filling below the rim (support at {support_y})"
    );
}

/// Owner D7/D45 review [P1]: admission and execution share one reach rule.
/// The shipped `farm` ground layer leaves open floor cells (`...p...`,
/// `.ffpff.`), so on flat ground those columns want a fill at `floor` itself.
/// With a deep pocket elsewhere the stage is planned (the pocket is ramped),
/// and the open floor cells must still be placed by the perimeter rule the
/// admission gave them, not by the strict fill-from-above rule that never
/// served a stand with feet at `floor`. Runs the fill stage to completion and
/// checks both the pocket and every open floor cell, once paid.
#[test]
fn a_deep_pocket_and_open_floor_gaps_complete_on_the_farm() {
    let (mut state, id, builder) = fixture();
    let site = only_lot_for(&mut state, id, "farm");
    real_start(&mut state, builder);
    open_storage_path(&mut state);
    // The review's counterexample: the lot's floor is the row above the ground,
    // and the ground all around it, the door column and the nearest perimeter
    // stands included, lies one row lower, so a stand there has its feet at
    // `floor` and the open (unauthored) floor cells are real fills at `floor`.
    let floor = site.lot.origin[1];
    let [ox, _, oz] = site.lot.origin;
    let blueprint = blueprints::get(&state.registry, "farm").unwrap();
    let air = state.registry.states.air;
    let stone = state.registry.states.stone;
    let margin = 9;
    for x in ox - margin..ox + i32::from(site.size[0]) + margin {
        for z in oz - margin..oz + i32::from(site.size[2]) + margin {
            state.world.set_block(x, floor - 1, z, stone);
            state.world.set_block(x, floor, z, air);
        }
    }
    state.world.fold_overlay();
    let pit = dig_blueprint_pit(&mut state, &site, "farm", 12, 4);
    stock_dirt(&mut state, 12);
    let dirt_item = item(&state, "dirt");
    let before = stock(&state, dirt_item) + carried(&state, builder, dirt_item);
    let record = state.settlements.get(id).unwrap().clone();
    lot_cost(&state, &record, blueprint, &site)
        .unwrap_or_else(|reason| panic!("the farm pit lot is accepted: {reason:?}"));
    assert!(
        begin(
            &mut state,
            Project {
                settlement: id,
                blueprint: "farm".into(),
                level: 1,
                origin: site.lot.origin,
                rotation: site.lot.rotation,
                building: None,
                structure: String::new(),
                ordered: true,
                builder: None,
                order_seq: None,
            },
            "oak",
            0,
        ),
        "the admitted farm pit plans"
    );
    let handle = state.settlements.get(id).unwrap().projects[0]
        .structure
        .clone();
    super::tests::bind_project(&mut state, id, &handle, builder);
    let fill = executor::status(&state, id, &handle)
        .expect("the farm record")
        .stages
        .iter()
        .position(|stage| stage.stage == "fill")
        .expect("a fill stage");
    let fills = executor::status(&state, id, &handle).unwrap().stages[fill].block_count;
    walk_through_stage(&mut state, id, builder, fill as u32 + 1, 80_000)
        .expect("the farm pocket and its open floor are filled");
    let air: Vec<[i32; 3]> = pit
        .iter()
        .copied()
        .filter(|at| name_of(&state, *at) == "air")
        .collect();
    assert!(
        air.is_empty(),
        "the pocket is filled everywhere: {} cells still air: {air:?}",
        air.len()
    );
    // Every footprint column the authored floor does not cover is a fill at
    // `floor` on ground at `floor - 1`: the cells the review's counterexample
    // left unserved.
    let floor = site.lot.origin[1];
    let authored = site_refusals::floor_columns(blueprint, site.lot.rotation);
    let [ox, _, oz] = site.lot.origin;
    let mut gaps = 0;
    let mut wrong = Vec::new();
    for x in ox..ox + i32::from(site.size[0]) {
        for z in oz..oz + i32::from(site.size[2]) {
            if authored.contains(&[x - ox, z - oz]) {
                continue;
            }
            let name = name_of(&state, [x, floor, z]).to_string();
            if name != "dirt" {
                wrong.push(([x, floor, z], name));
            }
            gaps += 1;
        }
    }
    assert!(
        wrong.is_empty(),
        "the open floor cells are filled with dirt, found: {wrong:?}"
    );
    assert!(gaps > 0, "the shipped farm really has open floor cells");
    assert_eq!(
        stock(&state, dirt_item) + carried(&state, builder, dirt_item),
        before - fills as i64,
        "one real dirt block per fill cell, open floor included"
    );
}

/// The lots one blueprint's sweep could rank on this plan: the same street walk
/// `storage_lots` takes, for a blueprint other than storage, on the same
/// forecast walk the sweep uses.
fn lots_for(state: &TickState, id: SettlementId, blueprint_name: &str) -> Vec<Site> {
    let record = state.settlements.get(id).unwrap();
    let blueprint = blueprints::get(&state.registry, blueprint_name).unwrap();
    let mut network = layout::Network::for_construction(state, record);
    network
        .frontage()
        .into_iter()
        .enumerate()
        .filter_map(|(front, (at, normal))| {
            let lot = network.lot(blueprint, at, normal)?;
            Some(Site {
                front: u32::try_from(front).unwrap(),
                lot,
                size: blueprint.footprint(Rotation::from_quarter_turns(lot.rotation)),
            })
        })
        .collect()
}

/// One candidate lot of `blueprint_name` on the open plan: the admission check
/// the sweep runs is asserted separately (`lot_cost`), and the test then starts
/// the plan directly so no walled neighbour is needed to force the choice. A
/// walled ring would remove the perimeter stands the terrain plan walks from,
/// which is the thing under test, not the sweep's ranking. The farthest lot from
/// the fixture chest keeps the chest, its corridor and the builder's start out
/// of the lot's stand ring: no raised block there may serve a floor-row fill.
fn only_lot_for(state: &mut TickState, id: SettlementId, blueprint_name: &str) -> Site {
    open_plan(state);
    fund(state, blueprint_name, 1);
    let sites = lots_for(state, id, blueprint_name);
    sites
        .into_iter()
        .filter(|site| !site.within(1, 1) && !site.within(8, 8))
        .filter(|site| {
            let [x, _, z] = site.lot.origin;
            (-6..=15).contains(&x) && (-6..=12).contains(&z)
        })
        .max_by_key(|site| {
            let [x, _, z] = site.lot.origin;
            (x - 1).abs() + (z - 1).abs()
        })
        .unwrap_or_else(|| panic!("a free {blueprint_name} lot"))
}

/// A trench `span` columns long along the lot's first two x columns, `depth`
/// under the floor, skipping the blueprint's own door column: an open pocket
/// wide enough for a ramp.
fn dig_blueprint_pit(
    state: &mut TickState,
    site: &Site,
    blueprint_name: &str,
    depth: i32,
    span: i32,
) -> Vec<[i32; 3]> {
    let floor = site.lot.origin[1];
    let [ox, _, oz] = site.lot.origin;
    let blueprint = blueprints::get(&state.registry, blueprint_name).unwrap();
    let entrance = blueprint
        .level(1)
        .unwrap()
        .rotated(Rotation::from_quarter_turns(site.lot.rotation))
        .entrance;
    let door = [ox + i32::from(entrance[0]), oz + i32::from(entrance[2])];
    let mut cells = Vec::new();
    for x in ox..ox + 2 {
        for z in oz + 1..oz + 1 + span {
            if [x, z] == door {
                continue;
            }
            state
                .world
                .set_block(x, floor - depth, z, state.registry.states.stone);
            for y in floor - depth + 1..=floor {
                state.world.set_block(x, y, z, state.registry.states.air);
                if y < floor {
                    cells.push([x, y, z]);
                }
            }
        }
    }
    state.world.fold_overlay();
    cells
}

/// A hillside engulfing the whole footprint far above the roof is cut up by a
/// stair the builder climbs, then down by the builder retreating, into real
/// storage.
#[test]
fn a_hillside_far_above_the_roof_is_cut_by_a_stair_the_builder_climbs() {
    let (mut state, id, builder) = fixture();
    let site = only_lot(&mut state, id);
    real_start(&mut state, builder);
    open_storage_path(&mut state);
    let floor = site.lot.origin[1];
    let top = floor + i32::from(site.size[1]) + 13;
    let soil = state.registry.states.dirt;
    let [ox, _, oz] = site.lot.origin;
    let door = door_column(&state, &site);
    let mut hill = Vec::new();
    for x in ox..ox + i32::from(site.size[0]) {
        for z in oz..oz + i32::from(site.size[2]) {
            if [x, z] == door {
                continue;
            }
            for y in floor + 1..=top {
                state.world.set_block(x, y, z, soil);
                hill.push([x, y, z]);
            }
        }
    }
    state.world.fold_overlay();
    let dirt_item = item(&state, "dirt");
    let before = stock(&state, dirt_item);
    let record = state.settlements.get(id).unwrap().clone();
    let blueprint = blueprints::get(&state.registry, "storage").unwrap();
    lot_cost(&state, &record, blueprint, &site).expect("the hillside lot is accepted");
    request_started(&mut state, id, "storage");
    walk_through_stage(&mut state, id, builder, 1, 40_000).expect("the hillside is cut");
    for at in &hill {
        assert_eq!(
            name_of(&state, *at),
            "air",
            "the hillside is gone at {at:?}"
        );
    }
    assert_eq!(
        stock(&state, dirt_item) + carried(&state, builder, dirt_item),
        before + hill.len() as i64,
        "every hillside block is credited exactly once"
    );
}

/// A shaft too narrow to hold the ramp its depth needs is a named refusal at
/// admission, never a lot whose builder stands at the rim and stalls.
#[test]
fn a_sealed_shaft_deeper_than_the_reach_is_a_named_refusal() {
    let (mut state, id, _) = fixture();
    let site = only_lot(&mut state, id);
    dig(&mut state, &site, 30);
    let record = state.settlements.get(id).unwrap().clone();
    let blueprint = blueprints::get(&state.registry, "storage").unwrap();
    assert_eq!(
        lot_cost(&state, &record, blueprint, &site).err(),
        Some(site_refusals::Reason::TerrainNoAccess)
    );
}

/// A lot whose ground stays inside the old limits costs the terrain plan
/// nothing and keeps the perimeter rule: its order is untouched.
#[test]
fn a_lot_within_the_old_limits_costs_the_terrain_plan_nothing() {
    let (mut state, id, _) = fixture();
    let site = only_lot(&mut state, id);
    dig(&mut state, &site, 5);
    pillar(&mut state, &site, "stone", "cobblestone", 3);
    let record = state.settlements.get(id).unwrap().clone();
    let blueprint = blueprints::get(&state.registry, "storage").unwrap();
    let cost = lot_cost(&state, &record, blueprint, &site).expect("the lot is accepted");
    assert_eq!(cost.units, 0, "within the old limits the plan is not run");
}

/// The route to a ramp's root is the navigator's own: a street the body does
/// not fit under (one block of clearance, a 1.95-high body) has no stand, so a
/// pit that needs a ramp is a named refusal, not a lot the builder cannot enter.
#[test]
fn a_lot_whose_only_approach_runs_under_a_low_ceiling_is_refused() {
    let (mut state, id, _) = fixture();
    let site = only_lot(&mut state, id);
    dig_pit(&mut state, &site, 20);
    let record = state.settlements.get(id).unwrap().clone();
    let blueprint = blueprints::get(&state.registry, "storage").unwrap();
    lot_cost(&state, &record, blueprint, &site).expect("the pit lot is accepted in the open");
    let [ox, floor, oz] = site.lot.origin;
    let stone = state.registry.states.stone;
    for x in ox - 9..ox + i32::from(site.size[0]) + 9 {
        for z in oz - 9..oz + i32::from(site.size[2]) + 9 {
            if !(ox..ox + i32::from(site.size[0])).contains(&x)
                || !(oz..oz + i32::from(site.size[2])).contains(&z)
            {
                // A solid slab, not a plate: a body could walk on a thin one.
                for y in floor + 2..=floor + 12 {
                    state.world.set_block(x, y, z, stone);
                }
            }
        }
    }
    state.world.fold_overlay();
    assert_eq!(
        lot_cost(&state, &record, blueprint, &site).err(),
        Some(site_refusals::Reason::TerrainNoAccess),
        "no body fits under the ceiling, so no stand starts the walk"
    );
}

/// A stand beside lava is no stand: the builder's own stand is re-proven every
/// tick, so lava that appears beside it ends the terrain work from there.
#[test]
fn lava_that_appears_beside_a_stand_ends_it() {
    let (mut state, id, builder) = fixture();
    let site = only_lot(&mut state, id);
    real_start(&mut state, builder);
    open_storage_path(&mut state);
    dig_pit(&mut state, &site, 20);
    request_started(&mut state, id, "storage");
    let project = state.settlements.get(id).unwrap().projects[0].clone();
    let blueprint = blueprints::get(&state.registry, "storage").unwrap();
    let door = layout::door_outside(blueprint, project.origin, project.rotation);
    let lot = preparation::terrain::Lot {
        origin: project.origin,
        size: site.size,
    };
    let here = state.entities.pos(builder);
    let stands = preparation::terrain::reachable(&state, id, &project.structure, &lot, door, here);
    let stand = *stands
        .first()
        .expect("the builder stands somewhere it can work from");
    let at = preparation::terrain::current(&state, id, &project.structure, &lot, stand.point);
    assert!(at.is_some(), "the stand is usable while it is dry and safe");
    let lava = block(&state, "minecraft:lava", &[("level", "0")]);
    let [x, y, z] = stand.cell;
    state.world.set_block(x + 1, y, z, lava);
    state.world.fold_overlay();
    assert!(
        preparation::terrain::current(&state, id, &project.structure, &lot, stand.point).is_none(),
        "lava beside the stand makes it unusable"
    );
    let after = preparation::terrain::reachable(&state, id, &project.structure, &lot, door, here);
    assert!(
        after.iter().all(|other| other.cell != stand.cell),
        "the walk no longer offers the stand"
    );
}

/// A foundation shortfall belongs to the active bill: the project waits as
/// `collecting_material` and finishes after a later delivery.
#[test]
fn a_foundation_shortfall_waits_as_collecting_material_then_finishes() {
    let (mut state, id, builder) = fixture();
    let site = only_lot(&mut state, id);
    dig(&mut state, &site, 2);
    // Admission is decided on the authored bill, not the foundation.
    request_started(&mut state, id, "storage");
    let project = state
        .settlements
        .get(id)
        .unwrap()
        .projects
        .first()
        .cloned()
        .unwrap();
    let next = executor::next_cell(&state, id, &project.structure)
        .unwrap()
        .expect("a planned cell");
    for _ in 0..4 {
        attempt(&mut state, id, builder);
    }
    let (dirt, _) = executor::next_material(&state, id, &project.structure)
        .unwrap()
        .expect("the missing foundation is the bill's head");
    assert_eq!(
        state.registry.items.name_of(dirt).unwrap().as_str(),
        "minecraft:dirt"
    );
    assert_eq!(
        crate::villager::building::wait_reason(&state, builder, &project, next),
        "collecting_material"
    );
    assert!(!state.settlements.get(id).unwrap().projects.is_empty());
    // Deliver the missing foundation; the same order completes.
    let slots = &mut state.block_entities.get_mut(&(1, 201, 1)).unwrap().slots;
    let free = slots.iter().position(|stack| stack.is_empty()).unwrap();
    slots[free] = mc_data::ItemStack::new(dirt, 8);
    complete(&mut state, id, builder);
    assert!(state.settlements.get(id).unwrap().projects.is_empty());
    let [x, z] = free_column(&state, &site, 3, 1);
    assert_eq!(
        name_of(&state, [x, FLOOR - 1, z]),
        "dirt",
        "the foundation hole is levelled with real blocks"
    );
}

/// Move the settlement's territory far away and survey the same lot as a
/// founding site: a founding site is outside the parent's territory (owner
/// D27.4). The state's own record moves, since the clearance reads it.
fn outside_territory(
    state: &mut TickState,
    id: SettlementId,
    cell: [i32; 3],
) -> FoundingExpedition {
    let record = state.settlements.get_mut(id).unwrap();
    assert!(record.contains(cell));
    record.anchor = [1_000, FLOOR, 1_000];
    record.radius = 8;
    assert!(!record.contains(cell));
    FoundingExpedition {
        destination: [0, FLOOR - 2, 0],
        household: String::new(),
    }
}

fn survey(
    state: &TickState,
    id: SettlementId,
    expedition: Option<&FoundingExpedition>,
) -> Option<site_refusals::Reason> {
    site_refusals::check(
        state,
        state.settlements.get(id).unwrap(),
        [5, FLOOR, 5],
        [3, 5, 3],
        expedition,
        &mut Default::default(),
        None,
    )
    .err()
}

/// Owner D27.4: inside the settlement's territory a player's terrain edit is
/// the village's property and no longer refuses the lot; the same edit on a
/// founding site outside the territory still does.
#[test]
fn player_terrain_is_village_property_inside_the_territory_only() {
    let (mut state, id, _) = fixture();
    let cell = [6, FLOOR + 2, 6];
    let stone = state.registry.states.stone;
    state.world.set_block(cell[0], cell[1], cell[2], stone);
    state.world.fold_overlay();
    assert_eq!(survey(&state, id, None), None);
    state.block_log = super::super::forestry::tests::player_history(&state, cell, 0);
    assert!(state.block_log.player_touched(cell));
    assert_eq!(survey(&state, id, None), None, "inside: village property");
    let expedition = outside_territory(&mut state, id, cell);
    assert_eq!(
        survey(&state, id, Some(&expedition)),
        Some(site_refusals::Reason::ProtectedObstruction),
        "outside: the player's edit stays protected"
    );
    state.block_log = Default::default();
    assert_eq!(
        survey(&state, id, Some(&expedition)),
        None,
        "the founding site itself is admissible"
    );
}

/// Outside the territory a cut cell a player edited after admission stops the
/// debit (owner D27.4 keeps the veto there).
#[test]
fn player_terrain_edited_after_admission_outside_the_territory_stops_the_debit() {
    let (mut state, id, builder) = fixture();
    let site = only_lot(&mut state, id);
    let pillar = pillar(&mut state, &site, "stone", "cobblestone", 1);
    request_started(&mut state, id, "storage");
    let project = state.settlements.get(id).unwrap().projects[0].clone();
    let next = executor::next_cell(&state, id, &project.structure)
        .unwrap()
        .unwrap();
    assert_eq!(next, pillar.cells[0], "the pillar is the only clear cell");
    state.block_log = super::super::forestry::tests::player_history(&state, next, 0);
    let record = state.settlements.get_mut(id).unwrap();
    record.anchor = [next[0] + 1_000, next[1], next[2]];
    record.radius = 8;
    let before = stock(&state, pillar.item);
    super::tests::bind_project(&mut state, id, &project.structure, builder);
    let uuid = state.entities.row(builder).uuid;
    assert_eq!(
        executor::advance(&mut state, id, &project.structure, uuid),
        Err(mc_script::ScriptOperationFailure::Blocked)
    );
    assert_eq!(name_of(&state, next), "stone");
    assert_eq!(stock(&state, pillar.item), before);
}

#[test]
fn player_terrain_edits_inside_the_territory_are_cut_and_credited_at_debit() {
    // Inside village property, a history-only edit after admission is cleared
    // and credits the certified stone once.
    let (mut state, id, builder) = fixture();
    let site = only_lot(&mut state, id);
    let pillar = pillar(&mut state, &site, "stone", "cobblestone", 1);
    request_started(&mut state, id, "storage");
    state.block_log = super::super::forestry::tests::player_history(&state, pillar.cells[0], 0);
    let before = stock(&state, pillar.item);
    let uuid = state.entities.row(builder).uuid;
    let handle = state.settlements.get(id).unwrap().projects[0]
        .structure
        .clone();
    bind_builder(
        state.settlements.get_mut(id).unwrap(),
        &handle,
        Some((uuid, None)),
    );
    executor::advance(&mut state, id, &handle, uuid).unwrap();
    assert_eq!(name_of(&state, pillar.cells[0]), "air");
    assert_eq!(stock(&state, pillar.item), before + 1);
}

/// Lava arriving beside a planned cut blocks the write in the same preflight.
#[test]
fn lava_arriving_before_the_cut_blocks_the_write() {
    let (mut state, id, builder) = fixture();
    let site = only_lot(&mut state, id);
    let pillar = pillar(&mut state, &site, "sand", "sand", 1);
    request_build(&mut state, id, "storage").unwrap();
    let below = [
        pillar.cells[0][0],
        pillar.cells[0][1] - 1,
        pillar.cells[0][2],
    ];
    let lava = state.registry.states.lava_levels[0];
    state.world.set_block(below[0], below[1], below[2], lava);
    state.world.fold_overlay();
    for _ in 0..3 {
        attempt(&mut state, id, builder);
    }
    assert_eq!(name_of(&state, pillar.cells[0]), "sand");
    assert_eq!(stock(&state, pillar.item), 0);
}

/// Cuts run top-down, so no surviving terrain loses its support and the
/// builder never drops more than one block per work unit.
#[test]
fn terrain_is_cut_top_down_and_no_step_drops_more_than_one_block() {
    let (mut state, id, builder) = fixture();
    let site = only_lot(&mut state, id);
    let pillar = pillar(&mut state, &site, "stone", "cobblestone", 3);
    request_started(&mut state, id, "storage");
    let project = state
        .settlements
        .get(id)
        .unwrap()
        .projects
        .first()
        .cloned()
        .unwrap();
    let (_, cells) = manifest(&state, &project);
    let [x, z] = [pillar.cells[0][0], pillar.cells[0][2]];
    let ordered: Vec<i32> = cells
        .iter()
        .filter(|cell| {
            cell.at[0] == x && cell.at[2] == z && cell.state == state.registry.states.air
        })
        .map(|cell| cell.at[1])
        .collect();
    assert_eq!(
        ordered,
        vec![FLOOR + 3, FLOOR + 2, FLOOR + 1],
        "the clear manifest cuts this column from the top"
    );
    let mut previous = state.entities.pos(builder)[1];
    for _ in 0..8 {
        if !executor::clearing(&state, id, &project.structure) {
            break;
        }
        attempt(&mut state, id, builder);
        let y = state.entities.pos(builder)[1];
        assert!(
            previous - y <= 1.000_001,
            "a cut step drops the builder {} blocks: {previous} -> {y}",
            previous - y
        );
        previous = y;
        for at in &pillar.cells {
            if name_of(&state, *at) == "stone" {
                continue;
            }
            for above in at[1] + 1..=FLOOR + 3 {
                assert_ne!(
                    name_of(&state, [x, above, z]),
                    "stone",
                    "terrain above the removed cell {at:?} lost its support"
                );
            }
        }
    }
    assert!(!executor::clearing(&state, id, &project.structure));
    for at in &pillar.cells {
        assert_ne!(name_of(&state, *at), "stone", "{at:?} stays cut");
    }
}

/// Committee ruling: the authored-floor exemption waives only the fill price.
/// A fluid on the written floor cell is still refused, overhang or not.
#[test]
fn an_authored_floor_still_refuses_fluid_on_its_own_cell() {
    let (mut state, id, _) = fixture();
    let site = only_lot(&mut state, id);
    let blueprint = blueprints::get(&state.registry, "storage").unwrap();
    let record = state.settlements.get(id).unwrap().clone();
    let floors = site_refusals::floor_columns(blueprint, site.lot.rotation);
    let [ox, oy, oz] = site.lot.origin;
    let relative = *floors.iter().next().expect("authored floor column");
    let (x, z) = (ox + relative[0], oz + relative[1]);
    assert!(
        lot_cost(&state, &record, blueprint, &site).is_ok(),
        "clean lot"
    );
    // A stone overhang above the floor plus water in the written floor cell.
    state
        .world
        .set_block(x, oy + 2, z, state.registry.states.stone);
    let water = block(&state, "minecraft:water", &[("level", "0")]);
    state.world.set_block(x, oy, z, water);
    state.world.fold_overlay();
    assert_eq!(
        lot_cost(&state, &record, blueprint, &site).err(),
        Some(site_refusals::Reason::LiquidInWork),
        "the floor cell the plan rewrites must not hold fluid"
    );
}

/// Committee ruling: a ranking measured before the world moved is stale. Lot A
/// leads the sweep after the first pass; between passes its foundation is dug
/// out, so lot B, examined later in the same sweep, is now cheaper. The sweep
/// must admit B, never the stale A.
#[test]
fn a_stale_ranking_restarts_instead_of_admitting_the_old_winner() {
    let (mut state, id, _) = fixture();
    wide_plan(&mut state);
    restore_stock(&mut state);
    fund(&mut state, "storage", 1);
    let blueprint = blueprints::get(&state.registry, "storage").unwrap();
    let record = state.settlements.get(id).unwrap().clone();
    let floors: [std::collections::BTreeSet<[i32; 2]>; 4] = std::array::from_fn(|turns| {
        site_refusals::floor_columns(blueprint, u8::try_from(turns).unwrap())
    });
    let mut sweeps = site_refusals::Sweeps::default();
    let mut report = site_refusals::Report::default();
    // A: the flat plan's winner. The first pass examines A alone.
    let a = super::site_tests::ranking_lot(&state, id, "storage");
    assert_eq!(
        lot_cost(&state, &record, blueprint, &a).map(|cost| cost.total()),
        Ok(0)
    );
    let mut network = layout::Network::for_construction(&state, &record);
    let mut budget = 1;
    let first = site_refusals::advance(
        &state,
        &record,
        &mut network,
        blueprint,
        &floors,
        &mut site_refusals::Survey::default(),
        &mut sweeps,
        a.front,
        &mut budget,
        &mut report,
        false,
    );
    assert!(
        matches!(first, site_refusals::Advance::Incomplete(_)),
        "one candidate cannot finish the sweep: {first:?}"
    );
    // Between passes the world moves: one plain interior column of A loses
    // three blocks of its support, so A now pays for foundation fill.
    let plain = site_refusals::floor_columns(blueprint, a.lot.rotation);
    let [x, z] = (1..i32::from(a.size[0]) - 1)
        .flat_map(|dx| (1..i32::from(a.size[2]) - 1).map(move |dz| [dx, dz]))
        .find(|column| !plain.contains(column))
        .map(|[dx, dz]| [a.lot.origin[0] + dx, a.lot.origin[2] + dz])
        .expect("a plain interior floor column");
    for y in a.lot.origin[1] - 2..=a.lot.origin[1] {
        state.world.set_block(x, y, z, state.registry.states.air);
    }
    state.world.fold_overlay();
    let stale = lot_cost(&state, &record, blueprint, &a)
        .expect("A stays legal")
        .total();
    assert!(stale > 0, "A now costs foundation fill");
    let b = super::site_tests::ranking_lot(&state, id, "storage");
    assert_ne!(
        (b.lot.origin, b.lot.rotation),
        (a.lot.origin, a.lot.rotation)
    );
    assert!(
        lot_cost(&state, &record, blueprint, &b).unwrap().total() < stale,
        "B is cheaper than A on the current world"
    );
    // The remaining passes finish the sweep over the moved world.
    let mut winner = None;
    for _ in 0..64 {
        let mut network = layout::Network::for_construction(&state, &record);
        let mut budget = SITE_ATTEMPTS;
        match site_refusals::advance(
            &state,
            &record,
            &mut network,
            blueprint,
            &floors,
            &mut site_refusals::Survey::default(),
            &mut sweeps,
            0,
            &mut budget,
            &mut report,
            false,
        ) {
            site_refusals::Advance::Incomplete(_) => {}
            site_refusals::Advance::Empty => panic!("the plan keeps legal lots"),
            site_refusals::Advance::Cheapest(origin, rotation) => {
                winner = Some((origin, rotation));
                break;
            }
        }
    }
    assert_eq!(
        winner,
        Some((b.lot.origin, b.lot.rotation)),
        "the stale ranking of A is not admitted; the cheaper B wins"
    );
}

/// Committee ruling: the sweep scratch is bound to the ordered frontage list,
/// not to its length. A plaza hole reorders the walk under a running sweep
/// without changing its length; the sweep restarts, so the winner the old
/// cursor would now skip is still found.
#[test]
fn a_reordered_walk_of_the_same_length_restarts_the_sweep() {
    let (mut state, id, _) = fixture();
    wide_plan(&mut state);
    restore_stock(&mut state);
    fund(&mut state, "storage", 1);
    // The winner must lie late in the walk, where a plaza hole can move its
    // frontage earlier: keep the westmost legal lot, the one this walk was
    // authored around, and refuse every other lot.
    let target = {
        let record = state.settlements.get(id).unwrap();
        let blueprint = blueprints::get(&state.registry, "storage").unwrap();
        planner_lots(&state, id)
            .into_iter()
            .filter(|site| lot_cost(&state, record, blueprint, site).is_ok())
            .min_by_key(|site| (site.lot.origin, site.lot.rotation))
            .expect("a legal storage lot")
    };
    super::site_tests::pin_lot(&mut state, id, "storage", &target);
    let blueprint = blueprints::get(&state.registry, "storage").unwrap();
    let record = state.settlements.get(id).unwrap().clone();
    let floors: [std::collections::BTreeSet<[i32; 2]>; 4] = std::array::from_fn(|turns| {
        site_refusals::floor_columns(blueprint, u8::try_from(turns).unwrap())
    });
    let winner = super::site_tests::ranking_lot(&state, id, "storage");
    let fronts = |state: &TickState| layout::Network::for_construction(state, &record).frontage();
    let before = fronts(&state);
    let front = before[winner.front as usize];
    // A hole below the walkable band takes one plaza column out of the walk.
    let (air, stone) = (state.registry.states.air, state.registry.states.stone);
    let hole = |world: &mut crate::world::ChunkWorld, [x, z]: [i32; 2], block: u32| {
        for y in FLOOR - 9..=FLOOR {
            world.set_block(x, y, z, block);
        }
        world.fold_overlay();
    };
    let anchor = record.anchor;
    let mut reorder = None;
    'search: for dx in -8..=8 {
        for dz in -8..=8 {
            let column = [anchor[0] + dx, anchor[2] + dz];
            if layout::cell(anchor, column[0], column[1]) != layout::Cell::Plaza {
                continue;
            }
            hole(&mut state.world, column, air);
            let after = fronts(&state);
            hole(&mut state.world, column, stone);
            if after.len() == before.len()
                && after
                    .iter()
                    .position(|candidate| *candidate == front)
                    .is_some_and(|index| index < winner.front as usize)
            {
                reorder = Some(column);
                break 'search;
            }
        }
    }
    let column = reorder.expect("a plaza hole moves the winner's frontage earlier");
    assert_eq!(fronts(&state), before, "the plaza is whole again");
    // The first pass examines every frontage before the winner's.
    let mut sweeps = site_refusals::Sweeps::default();
    let mut report = site_refusals::Report::default();
    let mut network = layout::Network::for_construction(&state, &record);
    let mut budget = winner.front;
    let first = site_refusals::advance(
        &state,
        &record,
        &mut network,
        blueprint,
        &floors,
        &mut site_refusals::Survey::default(),
        &mut sweeps,
        0,
        &mut budget,
        &mut report,
        false,
    );
    assert!(matches!(first, site_refusals::Advance::Incomplete(_)));
    // The walk is reordered, same length; the old cursor would skip the winner.
    hole(&mut state.world, column, air);
    let mut admitted = None;
    for _ in 0..64 {
        let mut network = layout::Network::for_construction(&state, &record);
        let mut budget = u32::MAX;
        match site_refusals::advance(
            &state,
            &record,
            &mut network,
            blueprint,
            &floors,
            &mut site_refusals::Survey::default(),
            &mut sweeps,
            0,
            &mut budget,
            &mut report,
            false,
        ) {
            site_refusals::Advance::Incomplete(_) => {}
            site_refusals::Advance::Empty => panic!("the plan keeps legal lots"),
            site_refusals::Advance::Cheapest(origin, rotation) => {
                admitted = Some((origin, rotation));
                break;
            }
        }
    }
    assert_eq!(
        admitted,
        Some((winner.lot.origin, winner.lot.rotation)),
        "the reordered walk restarted the sweep and still found the winner"
    );
}

/// Committee ruling: ties break on the lot alone (its distance to the anchor,
/// then its block position), so a restart in the middle of the sweep cannot
/// change the winner.
#[test]
fn a_restart_keeps_the_tie_winner() {
    let (mut state, id, _) = fixture();
    wide_plan(&mut state);
    restore_stock(&mut state);
    fund(&mut state, "storage", 1);
    let blueprint = blueprints::get(&state.registry, "storage").unwrap();
    let record = state.settlements.get(id).unwrap().clone();
    let floors: [std::collections::BTreeSet<[i32; 2]>; 4] = std::array::from_fn(|turns| {
        site_refusals::floor_columns(blueprint, u8::try_from(turns).unwrap())
    });
    let mut report = site_refusals::Report::default();
    let mut winner = |start: u32, sweeps: &mut site_refusals::Sweeps| {
        let mut network = layout::Network::for_construction(&state, &record);
        let mut budget = u32::MAX;
        match site_refusals::advance(
            &state,
            &record,
            &mut network,
            blueprint,
            &floors,
            &mut site_refusals::Survey::default(),
            sweeps,
            start,
            &mut budget,
            &mut report,
            false,
        ) {
            site_refusals::Advance::Cheapest(origin, rotation) => (origin, rotation),
            other => panic!("a complete sweep ranks the lots: {other:?}"),
        }
    };
    // Every legal lot of the flat plan costs the same. A restart resumes from
    // the persisted cursor, here just past the first legal lot in walking
    // order: cursor order alone would then crown a different tie.
    let legal: Vec<_> = planner_lots(&state, id)
        .into_iter()
        .filter_map(|site| {
            let cost = lot_cost(&state, &record, blueprint, &site).ok()?.total();
            Some((site.front, cost))
        })
        .take(2)
        .collect();
    assert!(
        legal.len() == 2 && legal[0].1 == legal[1].1,
        "two equal-cost lots: {legal:?}"
    );
    let mut straight = site_refusals::Sweeps::default();
    let direct = winner(0, &mut straight);
    let mut restarted = site_refusals::Sweeps::default();
    let after = winner(legal[0].0 + 1, &mut restarted);
    assert_eq!(
        direct, after,
        "the tie winner does not depend on the cursor"
    );
}

/// Main's ruling (2026-11-18): on flat ground every legal lot costs the same,
/// and the tie goes to the lot nearest the settlement's anchor. Block position
/// alone would site the first storage at the west edge of the loaded plan.
#[test]
fn a_flat_tie_goes_to_the_lot_nearest_the_anchor() {
    let (mut state, id, _) = fixture();
    open_plan(&mut state);
    fund(&mut state, "storage", 1);
    let record = state.settlements.get(id).unwrap().clone();
    let blueprint = blueprints::get(&state.registry, "storage").unwrap();
    let near = |origin: [i32; 3]| -> i64 {
        (0..3)
            .map(|axis| (i64::from(origin[axis]) - i64::from(record.anchor[axis])).pow(2))
            .sum()
    };
    let legal: Vec<(u32, [i32; 3], u8)> = planner_lots(&state, id)
        .into_iter()
        .filter_map(|site| {
            let cost = lot_cost(&state, &record, blueprint, &site).ok()?.total();
            Some((cost, site.lot.origin, site.lot.rotation))
        })
        .collect();
    assert!(
        legal.len() > 1 && legal.iter().all(|(cost, ..)| *cost == legal[0].0),
        "flat ground: every legal lot costs the same: {legal:?}"
    );
    let westmost = legal
        .iter()
        .map(|&(_, origin, rotation)| (origin, rotation))
        .min()
        .unwrap();
    let (distance, origin, rotation) = legal
        .iter()
        .map(|&(_, origin, rotation)| (near(origin), origin, rotation))
        .min()
        .unwrap();
    assert!(
        distance < near(westmost.0),
        "premise: the westmost tie {westmost:?} is not the nearest {origin:?}"
    );
    request_started(&mut state, id, "storage");
    let project = state.settlements.get(id).unwrap().projects.first().unwrap();
    assert_eq!(
        (project.origin, project.rotation),
        (origin, rotation),
        "the tie goes to the lot nearest the anchor {:?}, not to {westmost:?}",
        record.anchor
    );
}

/// The credited cut survives the persistence boundary: the storage stack, the
/// changed block and the construction cursor all come back through the
/// settlement record images the journal writes.
#[test]
fn a_cut_credit_block_and_cursor_survive_the_record_round_trip() {
    let (mut state, id, builder) = fixture();
    let site = only_lot(&mut state, id);
    let pillar = pillar(&mut state, &site, "sand", "sand", 1);
    let cuts = pillar.cells.len();
    let sand = stock(&state, pillar.item);
    request_started(&mut state, id, "storage");
    complete(&mut state, id, builder);
    assert_eq!(stock(&state, pillar.item), sand + cuts as i64);
    let credited = stock(&state, pillar.item);
    let cursor = state.settlements.get(id).unwrap().construction_cursor;
    let cut_at = pillar.cells[0];
    let after_cut = name_of(&state, cut_at).to_string();
    assert_ne!(after_cut, "sand", "the column is really cut");
    let slots = state.block_entities[&(1, 201, 1)].slots.clone();
    // Every settlement row the journal writes goes out and comes back.
    let images = state.settlements.take_images();
    assert!(!images.is_empty(), "the settlement row is imaged");
    for image in images {
        state.settlements.apply_image(image);
    }
    assert_eq!(
        state.settlements.get(id).unwrap().construction_cursor,
        cursor,
        "the cursor survives the record round trip"
    );
    assert_eq!(stock(&state, pillar.item), credited, "the credit survives");
    assert_eq!(
        &state.block_entities[&(1, 201, 1)].slots,
        &slots,
        "the storage slots survive"
    );
    assert_eq!(name_of(&state, cut_at), after_cut, "the cut block survives");
}

/// Committee item 6: one credited cut survives a real journal reopen. The
/// native checkpoint holds the admitted project before the cut; only the
/// published WAL frames of the following real ticks carry the cut, and
/// production recovery must replay the storage credit, the cleared cell and
/// the executor's cursor together.
fn credited_cut_survives_reopen(height: i32, late_edit: bool) {
    use crate::dimensions::Dimension;
    use crate::journal::JournalEntry;
    let (mut state, id, builder) = fixture();
    let site = only_lot(&mut state, id);
    // `only_lot` walls every other lot column, the fixture's spawn included:
    // the builder starts on the avenue beside the bell instead. A player near
    // the bell keeps the loaded plan simulated, so the builder walks to the
    // lot through real ticks, never by teleport.
    state.entities.set_pos(builder, [8.5, 201.0, 8.5]);
    for x in -1..=1 {
        for z in -1..=1 {
            state.tickets.insert(
                format!("terrain-wal-{x}-{z}"),
                (crate::boundary::ChunkPos { x, z }, 0),
            );
        }
    }
    state.refresh_active_chunks(0);
    open_storage_path(&mut state);
    if late_edit {
        // The cell lies inside the village's territory, where a player's edit
        // is village property (owner D27).
        state.settlements.get_mut(id).unwrap().radius = 200;
    }
    let (name, dropped) = if late_edit {
        ("stone", "cobblestone")
    } else {
        ("sand", "sand")
    };
    let pillar = pillar(&mut state, &site, name, dropped, height);
    // The top-down order cuts the highest cell first.
    let cut_at = *pillar.cells.last().unwrap();
    request_started(&mut state, id, "storage");
    // Owner D7/D45: a player's edit of the cell after admission leaves it a
    // village cell inside the territory: cut and credited at its own height.
    let credit = pillar.item;
    if late_edit {
        state.block_log = super::super::forestry::tests::player_history(&state, cut_at, 0);
    }
    let structure = state
        .settlements
        .get(id)
        .unwrap()
        .projects
        .first()
        .unwrap()
        .structure
        .clone();
    state.tick_control.set_frozen(true);
    let (baseline, _, _) = crate::tick::run_tick(&mut state, &[]);
    crate::core::journal_entries_for_tick(&mut state, &baseline).unwrap();
    let directory = tempfile::tempdir().unwrap();
    let config = crate::CoreConfig::new(directory.path().to_path_buf(), 42);
    super::founding::tests::checkpoint(&mut state, &config);
    state.tick_control.set_frozen(false);
    let checkpointed = state.tick;
    let sand = stock(&state, pillar.item);
    assert_eq!(name_of(&state, cut_at), name);
    let mut writer = crate::journal::JournalWriter::open_test(directory.path(), 1).unwrap();
    let mut cut_frame = None;
    for _ in 0..6000 {
        let (output, _, _) = crate::tick::run_tick(&mut state, &[]);
        let entries = crate::core::journal_entries_for_tick(&mut state, &output).unwrap();
        writer.append(output.tick, output.tick, &entries).unwrap();
        if name_of(&state, cut_at) == "air" {
            cut_frame = Some(entries);
            break;
        }
    }
    writer.flush().unwrap();
    drop(writer);
    let cut_frame = cut_frame.expect("the builder cuts the pillar through real ticks");
    assert!(
        state.tick > checkpointed,
        "the cut lies after the checkpoint"
    );
    assert_eq!(
        stock(&state, credit),
        sand + 1,
        "the cut credits its own drop"
    );
    let cleared = state
        .world
        .block_at(cut_at[0], cut_at[1], cut_at[2])
        .unwrap();
    assert!(
        cut_frame.iter().any(|entry| matches!(
            entry,
            JournalEntry::Block { pos, state } if *pos == cut_at && *state == cleared
        )),
        "the cleared cell rides the published cut frame"
    );
    assert!(
        cut_frame.iter().any(|entry| matches!(
            entry,
            JournalEntry::BlockEntity { pos, .. } if *pos == [1, 201, 1]
        )),
        "the credited storage rides the same frame"
    );
    let ledger = |state: &TickState| {
        state
            .plugins
            .get_domain("@native-structures", "ledger")
            .unwrap()["structures"][&structure]
            .clone()
    };
    let live_ledger = ledger(&state);
    let live_next = executor::next_cell(&state, id, &structure).unwrap();
    let live_cursor = state.settlements.get(id).unwrap().construction_cursor;
    let live_slots = state.block_entities[&(1, 201, 1)].slots.clone();
    drop(state);

    let mut restored = crate::core::recover_dimension_state(&config, Dimension::Overworld).unwrap();
    let wanted = [[1, 1], [cut_at[0], cut_at[2]]]
        .into_iter()
        .map(|[x, z]| {
            (
                crate::boundary::ChunkPos {
                    x: x.div_euclid(16),
                    z: z.div_euclid(16),
                },
                0,
            )
        })
        .collect();
    restored.world.ensure_blocking(&wanted);
    restored.world.fold_overlay();
    assert_eq!(
        restored.world.block_at(cut_at[0], cut_at[1], cut_at[2]),
        Some(cleared),
        "the cut cell stays cleared after the reopen"
    );
    assert_eq!(
        stock(&restored, credit),
        sand + 1,
        "the storage credit survives the reopen"
    );
    assert_eq!(restored.block_entities[&(1, 201, 1)].slots, live_slots);
    assert_eq!(
        ledger(&restored),
        live_ledger,
        "the executor's cursor and receipts survive the reopen"
    );
    assert_eq!(
        executor::next_cell(&restored, id, &structure).unwrap(),
        live_next,
        "the reopened build resumes after the cut, not at it"
    );
    assert_eq!(
        restored.settlements.get(id).unwrap().construction_cursor,
        live_cursor
    );
    crate::plugin_structures::validate(&restored).expect("the reopened ledger validates");
}

#[test]
fn a_credited_cut_survives_a_journal_reopen() {
    credited_cut_survives_reopen(1, false);
}

/// Owner D7/D45: a cut above the authored roof that a player edited after
/// admission is cut and credited at its own height and survives a real journal
/// reopen with its cursor.
#[test]
fn a_late_edited_cut_above_the_roof_survives_a_journal_reopen() {
    credited_cut_survives_reopen(10, true);
}

/// Owner D7/D45: a prepared volume seventy rows tall (a hillside cut far above
/// a low roof) is admitted, and the checkpointed record reopens with its
/// reservation and a valid ledger.
#[test]
fn a_seventy_high_reservation_survives_a_restart() {
    use crate::dimensions::Dimension;
    let (mut state, id, _) = fixture();
    let site = only_lot(&mut state, id);
    state.settlements.get_mut(id).unwrap().radius = 256;
    let floor = site.lot.origin[1];
    let soil = state.registry.states.dirt;
    let [ox, _, oz] = site.lot.origin;
    let door = door_column(&state, &site);
    for x in ox..ox + i32::from(site.size[0]) {
        for z in oz..oz + i32::from(site.size[2]) {
            if [x, z] != door {
                for y in floor + 1..=floor + 70 {
                    state.world.set_block(x, y, z, soil);
                }
            }
        }
    }
    state.world.fold_overlay();
    {
        let record = state.settlements.get(id).unwrap().clone();
        let blueprint = blueprints::get(&state.registry, "storage").unwrap();
        let cost = lot_cost(&state, &record, blueprint, &site);
        assert!(
            cost.is_ok(),
            "the tall hill lot is accepted: {:?}",
            cost.err()
        );
    }
    request_started(&mut state, id, "storage");
    // The prepared volume is a reservation: a cell far above the authored roof
    // is held by this structure, and a cell beyond the top of the hill is not.
    let probe = |state: &TickState, y: i32| {
        let at = [ox + 1, y, oz + 1];
        executor::area_reserved(state, mc_script::ScriptWorldBounds::new(at, at).unwrap())
    };
    assert!(
        probe(&state, floor + 60),
        "the volume holds the hill's upper rows"
    );
    assert!(
        probe(&state, floor + 70),
        "the volume reaches the hill's top"
    );
    assert!(!probe(&state, floor + 90), "and no further");
    state.tick_control.set_frozen(true);
    let (baseline, _, _) = crate::tick::run_tick(&mut state, &[]);
    crate::core::journal_entries_for_tick(&mut state, &baseline).unwrap();
    let directory = tempfile::tempdir().unwrap();
    let config = crate::CoreConfig::new(directory.path().to_path_buf(), 42);
    super::founding::tests::checkpoint(&mut state, &config);
    drop(state);
    let restored = crate::core::recover_dimension_state(&config, Dimension::Overworld).unwrap();
    assert!(
        probe(&restored, floor + 60),
        "the reopened record keeps its volume"
    );
    assert!(probe(&restored, floor + 70), "up to the hill's top");
    assert!(!probe(&restored, floor + 90), "and no further");
    crate::plugin_structures::validate(&restored).expect("the reopened ledger validates");
}

/// Owner D7/D45 review of the persistence claim: the snapshot's
/// `reserved_footprint` spans from the **deepest fill** to the authored roof, and
/// the working `settlement_preparation` box additionally reaches the **highest
/// cut** above it. A deep fill therefore makes the snapshot taller than the old
/// 64-row bound (up to 256); a tall hill grows only the working box (covered by
/// `a_seventy_high_reservation_survives_a_restart`). Both are recorded and the
/// record validates.
#[test]
fn a_deep_fill_snapshot_is_taller_than_64_and_survives() {
    let (mut state, id, _) = fixture();
    let site = only_lot(&mut state, id);
    state.settlements.get_mut(id).unwrap().radius = 256;
    let depth = 70;
    dig_pit(&mut state, &site, depth);
    request_started(&mut state, id, "storage");
    let handle = state.settlements.get(id).unwrap().projects[0]
        .structure
        .clone();
    let key = format!("structure/{handle}");
    let record = state
        .plugins
        .get_domain("@native-structures", &key)
        .unwrap_or_else(|| panic!("the ledger holds {key}"));
    let footprint: [i32; 3] =
        serde_json::from_value(record["snapshot"]["reserved_footprint"].clone())
            .expect("the snapshot's reserved footprint");
    let blueprint = blueprints::get(&state.registry, "storage").unwrap();
    let authored = blueprint.footprint(Rotation::from_quarter_turns(site.lot.rotation));
    let floor = site.lot.origin[1];
    let origin: [i32; 3] = serde_json::from_value(record["snapshot"]["origin"].clone()).unwrap();
    assert_eq!(
        (origin[0], origin[2]),
        (site.lot.origin[0], site.lot.origin[2]),
        "the snapshot keeps the authored footprint's columns"
    );
    assert_eq!(
        origin[1],
        floor - depth + 1,
        "its bottom is the deepest fill"
    );
    assert_eq!(
        origin[1] + footprint[1] - 1,
        floor + i32::from(authored[1]) - 1,
        "its top is the authored roof, not the highest cut"
    );
    assert!(
        footprint[1] > 64,
        "the deep-fill snapshot is taller than the old 64-row bound: {}",
        footprint[1]
    );
    assert!(footprint[1] <= 256, "and inside the ledger's 256-row bound");
    let preparation = &record["settlement_preparation"];
    assert!(
        !preparation.is_null(),
        "a deep fill carries the working box"
    );
    let min: [i32; 3] = serde_json::from_value(preparation["min"].clone()).unwrap();
    let max: [i32; 3] = serde_json::from_value(preparation["max"].clone()).unwrap();
    assert_eq!(
        min[1],
        floor - depth + 1,
        "the box reaches the deepest fill"
    );
    assert_eq!(
        max[1],
        floor + i32::from(authored[1]) - 1,
        "a fill has no cut above the roof, so the box ends there too"
    );
    crate::plugin_structures::validate(&state).expect("the deep-fill record validates");
}

/// The terrain plan of the pit lot `dig_pit` leaves, asked directly: columns of
/// the two west rows have their ground `depth` under the floor, the rest at it.
fn plan_pit(
    state: &TickState,
    id: SettlementId,
    site: &Site,
    depth: i32,
) -> Result<preparation::terrain::Verdict, preparation::terrain::Denied> {
    let floor = site.lot.origin[1];
    let [ox, _, oz] = site.lot.origin;
    let door = door_column(state, site);
    let mut ground = Vec::new();
    for x in ox..ox + i32::from(site.size[0]) {
        for z in oz..oz + i32::from(site.size[2]) {
            let deep = x < ox + 2 && [x, z] != door;
            ground.push(([x, z], if deep { floor - depth } else { floor }));
        }
    }
    let blueprint = blueprints::get(&state.registry, "storage").unwrap();
    preparation::terrain::plan(
        state,
        id,
        "",
        preparation::terrain::Lot {
            origin: site.lot.origin,
            size: site.size,
        },
        layout::door_outside(blueprint, site.lot.origin, site.lot.rotation),
        &ground,
        &[],
    )
}

/// Owner D7/D45: fluid sources fill before any dry fill, so one that needs a
/// ramp support or a stand not yet built could never be reached in order: the
/// lot is refused by name before it is reserved.
#[test]
fn a_fluid_source_that_needs_the_ramp_is_a_named_refusal() {
    let (mut state, id, _) = fixture();
    let site = only_lot(&mut state, id);
    dig_pit(&mut state, &site, 20);
    let floor = site.lot.origin[1];
    let plan = plan_pit(&state, id, &site, 20).expect("the dry pit has a ramp");
    assert!(!plan.order.fill.is_empty(), "the pit needs its ramp");
    let [ox, _, oz] = site.lot.origin;
    let water = block(&state, "minecraft:water", &[("level", "0")]);
    state.world.set_block(ox, floor - 19, oz + 1, water);
    state.world.fold_overlay();
    assert_eq!(
        plan_pit(&state, id, &site, 20)
            .err()
            .map(|denied| denied.why),
        Some(preparation::terrain::Why::NoAccess),
        "a source at the bottom would fill first, out of reach"
    );
}

/// Owner D7/D45: every step the builder stands on and every cell it edits lies
/// inside the territory, not only the columns deeper than four blocks.
#[test]
fn a_ramp_step_outside_the_territory_is_refused() {
    let (mut state, id, _) = fixture();
    let site = only_lot(&mut state, id);
    dig_pit(&mut state, &site, 20);
    let floor = site.lot.origin[1];
    let [ox, _, oz] = site.lot.origin;
    plan_pit(&state, id, &site, 20).expect("inside the territory the pit has a ramp");
    // The floor row of the lot's far corner is the farthest cell the sphere keeps;
    // the pit's bottom, nineteen rows lower, then lies outside it.
    let record = state.settlements.get_mut(id).unwrap();
    let far = [
        ox + i32::from(site.size[0]),
        floor,
        oz + i32::from(site.size[2]),
    ];
    let reach = (0..3)
        .map(|axis| (i64::from(far[axis]) - i64::from(record.anchor[axis])).pow(2))
        .sum::<i64>();
    record.radius = (reach as f64).sqrt().ceil() as u32;
    assert_eq!(
        plan_pit(&state, id, &site, 20)
            .err()
            .map(|denied| denied.why),
        Some(preparation::terrain::Why::FillBeyondTerritory)
    );
}

/// Owner D7/D45: the site search is debited for the plan's work, refusals
/// included, not only one unit per lot.
#[test]
fn the_terrain_plan_reports_its_work_even_when_it_refuses() {
    let (mut state, id, _) = fixture();
    let site = only_lot(&mut state, id);
    let record = state.settlements.get(id).unwrap().clone();
    let blueprint = blueprints::get(&state.registry, "storage").unwrap();
    let floors = site_refusals::floor_columns(blueprint, site.lot.rotation);
    let survey_of = |state: &TickState| {
        let mut survey = site_refusals::Survey::default();
        survey.door = layout::door_outside(blueprint, site.lot.origin, site.lot.rotation);
        let checked = site_refusals::check(
            state,
            &record,
            site.lot.origin,
            blueprint.footprint(Rotation::from_quarter_turns(site.lot.rotation)),
            record.founding.as_ref(),
            &mut survey,
            Some(&floors),
        );
        (checked.err(), survey.spent)
    };
    assert_eq!(
        survey_of(&state),
        (None, 0),
        "a lot within the old limits costs the plan nothing"
    );
    dig_pit(&mut state, &site, 20);
    let (accepted, spent) = survey_of(&state);
    assert_eq!(accepted, None);
    assert!(
        spent > 0,
        "the accepted plan's work reaches the sweep's budget"
    );
    // A sealed shaft refuses as TerrainNoAccess; its search work is spent all the same.
    let (mut state, id2, _) = fixture();
    let site = only_lot(&mut state, id2);
    dig(&mut state, &site, 30);
    let (refused, spent) = survey_of(&state);
    assert_eq!(refused, Some(site_refusals::Reason::TerrainNoAccess));
    assert!(spent > 0, "the refusal carries its work too");
}

/// Owner D7/D45 review: the sweep's shared budget bills the terrain plan's real
/// work, refusals included. One sealed shaft on an otherwise walled plan costs
/// its whole search, not one candidate unit: disabling the debit leaves the
/// budget short by exactly the examined candidates and this goes red.
#[test]
fn an_expensive_refusal_is_debited_from_the_shared_site_budget() {
    let (mut state, id, _) = fixture();
    let site = only_lot(&mut state, id);
    dig(&mut state, &site, 30);
    let record = state.settlements.get(id).unwrap().clone();
    let blueprint = blueprints::get(&state.registry, "storage").unwrap();
    let floors: [std::collections::BTreeSet<[i32; 2]>; 4] = std::array::from_fn(|turns| {
        site_refusals::floor_columns(blueprint, u8::try_from(turns).unwrap())
    });
    let mut sweeps = site_refusals::Sweeps::default();
    let mut report = site_refusals::Report::default();
    let fronts = layout::Network::for_construction(&state, &record)
        .frontage()
        .len() as u32;
    assert!(fronts > 0, "the street has frontages");
    let start = fronts + 64;
    let mut budget = start;
    let mut network = layout::Network::for_construction(&state, &record);
    let outcome = site_refusals::advance(
        &state,
        &record,
        &mut network,
        blueprint,
        &floors,
        &mut site_refusals::Survey::default(),
        &mut sweeps,
        site.front,
        &mut budget,
        &mut report,
        false,
    );
    assert!(
        matches!(outcome, site_refusals::Advance::Empty),
        "the walled plan holds no legal lot: {outcome:?}"
    );
    assert!(
        start - budget > fronts,
        "the refusal's work is debited beside the {} examined candidates: spent {}",
        fronts,
        start - budget
    );
}

/// Owner D7/D45 review: a parked winner is re-proved on the next pass, and that
/// re-check plans the lot again. It pays the shared budget even on a pass that
/// examines no candidate at all; disabling the re-check debit leaves the budget
/// untouched and this goes red.
#[test]
fn the_winner_recheck_is_debited_from_the_shared_site_budget() {
    let (mut state, id, _) = fixture();
    let site = only_lot(&mut state, id);
    dig_pit(&mut state, &site, 20);
    let record = state.settlements.get(id).unwrap().clone();
    let blueprint = blueprints::get(&state.registry, "storage").unwrap();
    let floors: [std::collections::BTreeSet<[i32; 2]>; 4] = std::array::from_fn(|turns| {
        site_refusals::floor_columns(blueprint, u8::try_from(turns).unwrap())
    });
    let mut sweeps = site_refusals::Sweeps::default();
    let mut report = site_refusals::Report::default();
    let fronts = layout::Network::for_construction(&state, &record)
        .frontage()
        .len() as u32;
    // One budget unit per candidate plus the terrain plans each examined lot
    // charges; the pit's own plan is the expensive one.
    let mut budget = fronts + 1_000_000;
    let mut network = layout::Network::for_construction(&state, &record);
    let first = site_refusals::advance(
        &state,
        &record,
        &mut network,
        blueprint,
        &floors,
        &mut site_refusals::Survey::default(),
        &mut sweeps,
        site.front,
        &mut budget,
        &mut report,
        true,
    );
    assert!(
        matches!(first, site_refusals::Advance::Cheapest(..)),
        "the pit lot wins the finished sweep: {first:?}"
    );
    // The parked sweep's cursor is spent: this pass examines no candidate and
    // only re-proves the winner.
    let mut recheck = 8;
    let mut network = layout::Network::for_construction(&state, &record);
    let second = site_refusals::advance(
        &state,
        &record,
        &mut network,
        blueprint,
        &floors,
        &mut site_refusals::Survey::default(),
        &mut sweeps,
        site.front,
        &mut recheck,
        &mut report,
        true,
    );
    assert!(
        matches!(second, site_refusals::Advance::Cheapest(..)),
        "the parked winner is re-proved: {second:?}"
    );
    assert!(
        recheck < 8,
        "the winner re-pass plans the lot and pays for it: spent {}",
        8 - recheck
    );
}

/// Owner D7/D45 review: the terrain rule follows the cell, not a memo keyed by
/// the stage's index and length. Recovery may substitute another same-size set
/// at the same index, so a stage-wide answer would keep a rule the replaced
/// cells never had. A deep fill is terrain; a fill at the floor row, which
/// admission left to the perimeter rule, is not, even when the very same stage
/// holds the deep cell.
#[test]
fn the_terrain_rule_follows_the_cell_not_the_stage() {
    let (mut state, id, _) = fixture();
    let site = only_lot(&mut state, id);
    dig_pit(&mut state, &site, 12);
    request_started(&mut state, id, "storage");
    let project = state.settlements.get(id).unwrap().projects[0].clone();
    let handle = project.structure.clone();
    // Point the record at its fill stage: the one that holds the pit's cells.
    let key = format!("structure/{handle}");
    let mut record = state
        .plugins
        .get_domain("@native-structures", &key)
        .unwrap_or_else(|| panic!("the ledger holds {key}"))
        .clone();
    let stages = record["snapshot"]["stages"]
        .as_array()
        .expect("the snapshot's stages")
        .clone();
    let fill = stages
        .iter()
        .position(|stage| stage["stage"] == "fill")
        .expect("the pit lot has a fill stage");
    record["snapshot"]["current_stage_index"] = serde_json::json!(fill);
    state.plugins.set_domain("@native-structures", &key, record);
    let floor = site.lot.origin[1];
    let [x, _, z] = site.lot.origin;
    let deep = [x + 1, floor - 12, z + 1];
    let floor_row = [x + 1, floor, z + 1];
    assert!(
        crate::villager::building::terrain_lot(&state, &project, deep).is_some(),
        "a fill below the perimeter band is terrain work"
    );
    assert!(
        crate::villager::building::terrain_lot(&state, &project, floor_row).is_none(),
        "a floor-row fill keeps the perimeter rule admission gave it"
    );
}

/// An admitted storage project with its builder bound, a pillar of `name` as its
/// cut, and the handle: the executor is driven step by step from here.
fn bound_pillar(
    name: &str,
    dropped: &str,
) -> (
    TickState,
    SettlementId,
    crate::entities::EntitySlot,
    Site,
    Pillar,
    String,
) {
    let (mut state, id, builder) = fixture();
    let site = only_lot(&mut state, id);
    state.settlements.get_mut(id).unwrap().radius = 200;
    let pillar = pillar(&mut state, &site, name, dropped, 1);
    request_started(&mut state, id, "storage");
    let handle = state.settlements.get(id).unwrap().projects[0]
        .structure
        .clone();
    super::tests::bind_project(&mut state, id, &handle, builder);
    // Beside the first cut cell, on its level: the builder stands on no cell it
    // is about to remove.
    let cut = pillar.cells[0];
    state.entities.set_pos(
        builder,
        [
            f64::from(cut[0]) + 4.5,
            f64::from(cut[1]),
            f64::from(cut[2]) + 0.5,
        ],
    );
    (state, id, builder, site, pillar, handle)
}

/// The builder's own feet rest on the cell the next cut removes: nothing is
/// written or credited, and the builder is not dropped.
#[test]
fn a_cut_under_the_builders_feet_is_refused_without_debit() {
    let (mut state, id, builder, _, pillar, handle) = bound_pillar("stone", "cobblestone");
    let cut = pillar.cells[0];
    state.entities.set_pos(
        builder,
        [
            f64::from(cut[0]) + 0.5,
            f64::from(cut[1] + 1),
            f64::from(cut[2]) + 0.5,
        ],
    );
    let before = stock(&state, pillar.item);
    let uuid = state.entities.row(builder).uuid;
    assert_eq!(
        executor::advance(&mut state, id, &handle, uuid),
        Err(mc_script::ScriptOperationFailure::Blocked)
    );
    assert_eq!(name_of(&state, cut), "stone", "the support stays");
    assert_eq!(stock(&state, pillar.item), before, "nothing was credited");
    state.entities.set_pos(
        builder,
        [
            f64::from(cut[0]) + 4.5,
            f64::from(cut[1]),
            f64::from(cut[2]) + 0.5,
        ],
    );
    executor::advance(&mut state, id, &handle, uuid).expect("from beside it the cut goes through");
}

/// A falling block that arrived above the cut after admission would drop into the
/// cleared cell: the cut waits, with no debit.
#[test]
fn a_cut_under_a_late_falling_block_is_refused_without_debit() {
    let (mut state, id, builder, _, pillar, handle) = bound_pillar("stone", "cobblestone");
    let cut = pillar.cells[0];
    let sand = block(&state, "minecraft:sand", &[]);
    state.world.set_block(cut[0], cut[1] + 1, cut[2], sand);
    state.world.fold_overlay();
    let before = stock(&state, pillar.item);
    let uuid = state.entities.row(builder).uuid;
    assert_eq!(
        executor::advance(&mut state, id, &handle, uuid),
        Err(mc_script::ScriptOperationFailure::Blocked)
    );
    assert_eq!(name_of(&state, cut), "stone");
    assert_eq!(stock(&state, pillar.item), before);
}

/// Lava that flowed into a dry fill cell after admission is no cell the proof
/// covered: the fill is refused, nothing is debited and the lava stays. The
/// material is in real storage, so the refusal is about the lava, not an
/// `InsufficientItems` bill: a paid placement is stopped, not merely an
/// unfunded one.
#[test]
fn late_lava_in_a_dry_fill_cell_is_refused_without_debit() {
    let (mut state, id, builder) = fixture();
    let site = only_lot(&mut state, id);
    state.settlements.get_mut(id).unwrap().radius = 200;
    dig(&mut state, &site, 3);
    stock_dirt(&mut state, 1);
    request_started(&mut state, id, "storage");
    let handle = state.settlements.get(id).unwrap().projects[0]
        .structure
        .clone();
    super::tests::bind_project(&mut state, id, &handle, builder);
    let uuid = state.entities.row(builder).uuid;
    let next = executor::next_cell(&state, id, &handle)
        .unwrap()
        .expect("a first cell");
    let lava = state.registry.states.lava_levels[0];
    state.world.set_block(next[0], next[1], next[2], lava);
    state.world.fold_overlay();
    let dirt = item(&state, "dirt");
    let before = stock(&state, dirt) + carried(&state, builder, dirt);
    assert!(
        stock(&state, dirt) > 0,
        "the fill is funded: its refusal cannot be an item bill"
    );
    assert_eq!(
        executor::advance(&mut state, id, &handle, uuid),
        Err(mc_script::ScriptOperationFailure::Blocked)
    );
    assert_eq!(
        stock(&state, dirt) + carried(&state, builder, dirt),
        before,
        "no dirt was paid"
    );
    assert_ne!(name_of(&state, next), "dirt");
}

/// A block swapped into an accepted cut cell after admission, inside the
/// territory, is village property: it is cut and credited by its own drop.
fn swapped_block_is_cut_and_credited(swapped: &str, dropped: &str) {
    let (mut state, id, builder, _, pillar, handle) = bound_pillar("stone", "cobblestone");
    // The canonical loot tables pay the swapped block's own drop.
    state.registry = std::sync::Arc::new(
        crate::registry::CoreRegistry::load(Some(
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/vanilla"),
        ))
        .unwrap(),
    );
    let cut = pillar.cells[0];
    let swap = block(&state, &format!("minecraft:{swapped}"), &[]);
    state.world.set_block(cut[0], cut[1], cut[2], swap);
    state.world.fold_overlay();
    let credit = item(&state, dropped);
    let before = stock(&state, credit);
    let uuid = state.entities.row(builder).uuid;
    let advanced = executor::advance(&mut state, id, &handle, uuid);
    assert_eq!(advanced, Ok(false), "the swapped {swapped} is cut");
    assert_eq!(name_of(&state, cut), "air");
    assert_eq!(
        stock(&state, credit),
        before + 1,
        "the swapped block pays its own drop"
    );
}

#[test]
fn a_swapped_cobblestone_in_a_cut_cell_is_cut_and_credited() {
    swapped_block_is_cut_and_credited("cobblestone", "cobblestone");
}

#[test]
fn a_swapped_dirt_in_a_cut_cell_is_cut_and_credited() {
    swapped_block_is_cut_and_credited("dirt", "dirt");
}
