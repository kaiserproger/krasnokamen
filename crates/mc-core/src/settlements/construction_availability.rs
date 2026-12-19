//! Construction material source classifier.
//!
//! Explains shortages using the settlement's current workers and buildings.
//! This is a capability classifier, not a funding guarantee: exact stock
//! proof stays upstream with `executor::missing_stock` / `can_fund`.
//!
//! [`Sources::missing_explanation`] expands an unmet bill line through bounded
//! vanilla grid recipes (shaped/shapeless only, no smelting) and reports the
//! first unproducible raw ingredient. Stock already counted against the bill
//! cannot supply the remainder, but stocked ingredients still satisfy leaves.
//!
//! Raw sources reuse the actual worker output rules:
//!
//! * mine drops (the miner's natural-block drop images) need a bound adult
//!   Miner plus a certified Mine;
//! * `<stem>_log` needs a bound adult Lumberjack plus a certified LumberCamp;
//! * crops/seeds need a bound adult Farmer plus a certified Farmer workshop,
//!   except for the first Farm's own seed-gathering project;
//! * `<color>_wool` needs an eligible adult resident, real shears, two ingots,
//!   or raw iron and fuel with an owned live furnace,
//!   and a loaded adult sheep of that color. A sheared sheep still counts:
//!   native grazing regrows its wool.
//!
//! One resident pass via [`residents`](super::residents) and one bounded
//! chunk-index walk for sheep serve all lines of the same stock snapshot.
//! Recipe paths use the registry's grid index and a fixed cycle stack.

use super::residents;
use crate::boundary::ChunkPos;
use crate::entities::EntityKind;
use crate::settlements::buildings::BuildingKind;
use crate::settlements::inventory::Image;
use crate::settlements::{SettlementId, SettlementRecord};
use crate::tick::TickState;
use mc_blueprint::DYE_COLORS;
use mc_data::recipes::Ingredient;
use mc_villager::VillagerProfession;
use std::cell::OnceCell;

/// Deepest allowed recipe chain, mirroring the crafting planner.
const MAX_DEPTH: usize = 8;
/// Fixed cycle-detection path: one slot per chain level, no heap allocation.
const VISIT_LEN: usize = MAX_DEPTH + 1;
/// Total recipe/ingredient operations per requested item.
const MAX_WORK: usize = 512;
/// Sheep chunk-index entries examined per call; the shepherd uses 256.
const MAX_SHEEP_EXAMINED: usize = 1024;

/// Precomputed per-call source facts: bound adult workers, certified
/// buildings and loaded in-radius sheep colors.
struct Caps {
    miner: bool,
    lumberjack: bool,
    farmer: bool,
    shearer: bool,
    shears: bool,
    furnace: bool,
    smeltable_iron: i64,
    fuel: bool,
    iron: i64,
    mine: bool,
    camp: bool,
    farm: bool,
    /// Bit `i` set when an adult living sheep of [`DYE_COLORS`] color `i`
    /// stands inside the settlement radius.
    sheep_colors: u16,
}

/// Borrow one waiting report's live inputs. The stock-only phase log and
/// fully stocked requests never need a worker, furnace or sheep census.
pub(super) struct Sources<'a> {
    state: &'a TickState,
    pub(super) record: &'a SettlementRecord,
    images: &'a [Image],
    caps: OnceCell<Caps>,
}

impl<'a> Sources<'a> {
    pub(super) fn new(
        state: &'a TickState,
        record: &'a SettlementRecord,
        images: &'a [Image],
    ) -> Self {
        Self {
            state,
            record,
            images,
            caps: OnceCell::new(),
        }
    }

    /// `waiting_with` has already subtracted the requested item's stock.
    pub(super) fn missing_explanation(&self, item: u32) -> Option<(u32, SourceReason)> {
        let caps = self
            .caps
            .get_or_init(|| caps(self.state, self.record.id, self.record, self.images));
        // A complex line must not spend the next line's search budget.
        let mut work = 0;
        let mut visiting = [0; VISIT_LEN];
        let leaf = resolve(
            self.state,
            caps,
            item,
            self.images,
            0,
            &mut work,
            &mut visiting,
        )?;
        Some((leaf, source_reason(self.state, caps, leaf)))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SourceReason {
    Mine,
    Miner,
    LumberCamp,
    Lumberjack,
    Farm,
    Farmer,
    MeadowPending,
    Meadow,
    MeadowBuilder,
    MeadowSlot,
    NoMeadow,
    Shearer,
    Furnace,
    Shears,
    Sheep,
    Unknown,
}

fn source_reason(state: &TickState, caps: &Caps, leaf: u32) -> SourceReason {
    state
        .registry
        .items
        .name_of(leaf)
        .map(|name| {
            let path = name.path();
            if name.namespace() != "minecraft" {
                SourceReason::Unknown
            } else if mine_raw(path) && !caps.mine {
                SourceReason::Mine
            } else if mine_raw(path) && !caps.miner {
                SourceReason::Miner
            } else if log_raw(path) && !caps.camp {
                SourceReason::LumberCamp
            } else if log_raw(path) && !caps.lumberjack {
                SourceReason::Lumberjack
            } else if farmer_raw(path) && !caps.farm {
                SourceReason::Farm
            } else if farmer_raw(path) && !caps.farmer {
                SourceReason::Farmer
            } else if path.ends_with("_wool") && !caps.shearer {
                SourceReason::Shearer
            } else if path.ends_with("_wool")
                && !caps.shears
                && caps.iron < 2
                && caps.iron + caps.smeltable_iron >= 2
                && caps.fuel
                && !caps.furnace
            {
                SourceReason::Furnace
            } else if path.ends_with("_wool") && !caps.shears && caps.iron < 2 {
                SourceReason::Shears
            } else if path.ends_with("_wool") {
                SourceReason::Sheep
            } else {
                SourceReason::Unknown
            }
        })
        .unwrap_or(SourceReason::Unknown)
}

/// Shared physical stock/carry capability proof for furnace provisioning.
pub(super) fn needs_furnace(
    state: &TickState,
    id: SettlementId,
    demand: u32,
    images: &[Image],
) -> bool {
    let Some(record) = state.settlements.get(id) else {
        return false;
    };
    let caps = caps(state, id, record, images);
    !caps.furnace && caps.iron < i64::from(demand) && caps.smeltable_iron > 0 && caps.fuel
}

fn caps(state: &TickState, id: SettlementId, record: &SettlementRecord, images: &[Image]) -> Caps {
    let mut caps = Caps {
        miner: false,
        lumberjack: false,
        farmer: false,
        shearer: false,
        shears: false,
        iron: 0,
        furnace: false,
        smeltable_iron: 0,
        fuel: false,
        mine: false,
        camp: false,
        farm: false,
        sheep_colors: 0,
    };
    let shears = state
        .registry
        .items
        .id_of(&mc_data::Identifier::parse("minecraft:shears").expect("identifier"));
    let iron = state
        .registry
        .items
        .id_of(&mc_data::Identifier::parse("minecraft:iron_ingot").expect("identifier"));
    let raw_iron = state
        .registry
        .items
        .id_of(&mc_data::Identifier::parse("minecraft:raw_iron").expect("identifier"));
    let is_fuel = |stack: &mc_data::ItemStack| {
        mc_inventory::furnace::is_fuel(
            &state.registry.item_rules(),
            mc_data::recipes::CookingKind::Furnace,
            stack,
        )
    };
    for stack in images.iter().flat_map(|image| &image.slots) {
        if Some(stack.item_id) == shears && stack.count > 0 {
            caps.shears = true;
        }
        if Some(stack.item_id) == iron {
            caps.iron += i64::from(stack.count.max(0));
        }
        if Some(stack.item_id) == raw_iron {
            caps.smeltable_iron += i64::from(stack.count.max(0));
        }
        caps.fuel |= is_fuel(stack);
    }
    let mut max_carried_iron = 0;
    for slot in residents(state, id) {
        let body = state.entities.body(slot);
        let Some(v) = state.entities.row(slot).villager.as_ref() else {
            continue;
        };
        if !body.alive || v.settlement != Some(id) || v.age < 0 || v.conversion_time.is_some() {
            continue;
        }
        if v.smelting.is_some() {
            for stack in v.inventory.iter().flatten() {
                if Some(stack.item_id) == raw_iron {
                    caps.smeltable_iron += i64::from(stack.count.max(0));
                }
                if Some(stack.item_id) == iron {
                    caps.iron += i64::from(stack.count.max(0));
                }
                caps.fuel |= is_fuel(stack);
            }
        }
        match v.data.profession {
            VillagerProfession::Miner => caps.miner = true,
            VillagerProfession::Lumberjack => caps.lumberjack = true,
            VillagerProfession::Farmer => caps.farmer = true,
            _ => {}
        }
        if crate::villager::shepherd::eligible(state, slot, v) {
            caps.shearer = true;
            let mut carried_iron = 0;
            for stack in v.inventory.iter().flatten() {
                if Some(stack.item_id) == shears && stack.count > 0 {
                    caps.shears = true;
                }
                if Some(stack.item_id) == iron && v.smelting.is_none() {
                    carried_iron += i64::from(stack.count.max(0));
                }
            }
            max_carried_iron = max_carried_iron.max(carried_iron);
        }
    }
    caps.iron += max_carried_iron;
    let mut furnaces = crate::villager::smelting::owned_furnaces(state, id).peekable();
    caps.furnace = furnaces.peek().is_some();
    for [x, y, z] in furnaces {
        let Some(entity) = state.block_entities.get(&(x, y, z)) else {
            continue;
        };
        if let Some(stack) = entity.slots.first()
            && Some(stack.item_id) == raw_iron
        {
            caps.smeltable_iron += i64::from(stack.count.max(0));
        }
        if let Some(stack) = entity.slots.get(1) {
            caps.fuel |= is_fuel(stack);
        }
        caps.fuel |= entity.furnace.as_ref().is_some_and(|f| f.lit_remaining > 0);
        if let Some(stack) = entity.slots.get(2)
            && Some(stack.item_id) == iron
        {
            caps.iron += i64::from(stack.count.max(0));
        }
    }
    for building in record.buildings.values() {
        match building.kind {
            BuildingKind::Mine => caps.mine = true,
            BuildingKind::LumberCamp => caps.camp = true,
            BuildingKind::Workshop(VillagerProfession::Farmer) => caps.farm = true,
            _ => {}
        }
    }
    caps.sheep_colors = sheep_colors(state, record.anchor, record.radius.min(256));
    caps
}

/// Colors of adult living sheep inside the settlement sphere, read through
/// the entity chunk index over the settlement-bounded chunk range only. The
/// sheared bit is ignored: grazed regrowth keeps a sheared sheep a source.
pub(super) fn sheep_colors(state: &TickState, anchor: [i32; 3], radius: u32) -> u16 {
    let Ok(sheep_name) = mc_data::Identifier::parse("minecraft:sheep") else {
        return 0;
    };
    let Some(sheep) = state.registry.entity_types.id_of(&sheep_name) else {
        return 0;
    };
    let span = radius as i32;
    let limit = f64::from(radius) * f64::from(radius);
    let (min_cx, max_cx) = (
        anchor[0].saturating_sub(span).div_euclid(16),
        anchor[0].saturating_add(span).div_euclid(16),
    );
    let (min_cz, max_cz) = (
        anchor[2].saturating_sub(span).div_euclid(16),
        anchor[2].saturating_add(span).div_euclid(16),
    );
    let mut colors = 0u16;
    let mut examined = 0usize;
    'outer: for cx in min_cx..=max_cx {
        for cz in min_cz..=max_cz {
            if !state.world.is_active(cx, cz) {
                continue;
            }
            let Some(ids) = state
                .entities
                .brain_sensor_chunks()
                .get(&ChunkPos { x: cx, z: cz })
            else {
                continue;
            };
            for id in ids {
                if examined == MAX_SHEEP_EXAMINED {
                    break 'outer;
                }
                examined += 1;
                let Some(slot) = state.entities.slot_of(*id) else {
                    continue;
                };
                if !matches!(state.entities.body(slot).kind, EntityKind::Mob { type_id } if type_id == sheep)
                {
                    continue;
                }
                let row = state.entities.row(slot);
                if !state.entities.body(slot).alive || !crate::entity_life::adult(row) {
                    continue;
                }
                let p = state.entities.pos(slot);
                let inside = (p[0] - f64::from(anchor[0])).powi(2)
                    + (p[1] - f64::from(anchor[1])).powi(2)
                    + (p[2] - f64::from(anchor[2])).powi(2);
                if inside > limit {
                    continue;
                }
                colors |= 1u16 << (crate::tick::wool_of(&row.appearance) & 15);
            }
        }
    }
    colors
}

/// Miner drop images of the natural blocks miners excavate. No silk touch:
/// stone itself is never a raw yield.
fn mine_raw(path: &str) -> bool {
    matches!(
        path,
        "cobblestone"
            | "cobbled_deepslate"
            | "dirt"
            | "coarse_dirt"
            | "rooted_dirt"
            | "gravel"
            | "sand"
            | "red_sand"
            | "sandstone"
            | "red_sandstone"
            | "granite"
            | "diorite"
            | "andesite"
            | "tuff"
            | "calcite"
            | "clay_ball"
            | "mud"
            | "moss_block"
            | "pale_moss_block"
            | "dripstone_block"
            | "snowball"
            | "netherrack"
            | "basalt"
            | "smooth_basalt"
            | "blackstone"
            | "soul_sand"
            | "soul_soil"
            | "nether_wart_block"
            | "warped_wart_block"
            | "magma_block"
            | "ancient_debris"
            | "end_stone"
            | "coal"
            | "raw_iron"
            | "raw_copper"
            | "raw_gold"
            | "diamond"
            | "emerald"
            | "redstone"
            | "lapis_lazuli"
    ) || crate::villager::mining::terracotta(path)
}

/// Lumberjack trunk rule: unstripped logs only; nether stems never match.
fn log_raw(path: &str) -> bool {
    path.ends_with("_log") && !path.starts_with("stripped_")
}

/// The existing physical extraction source rules, shared with funding demand.
pub(crate) fn gatherer_for_item(state: &TickState, item: u32) -> Option<VillagerProfession> {
    let name = state.registry.items.name_of(item)?;
    if name.namespace() != "minecraft" {
        return None;
    }
    if mine_raw(name.path()) {
        Some(VillagerProfession::Miner)
    } else if log_raw(name.path()) {
        Some(VillagerProfession::Lumberjack)
    } else {
        None
    }
}

/// Farmer crop table, mirroring the harvest worker's mature-crop yields.
fn farmer_raw(path: &str) -> bool {
    matches!(
        path,
        "wheat" | "carrot" | "potato" | "beetroot" | "wheat_seeds" | "beetroot_seeds"
    )
}

/// Material selection can recolor even a white bed without a canonical
/// recipe of its own. All other lines already have their final item id.
pub(super) fn wool_relevant(state: &TickState, materials: &[(u32, u32)]) -> bool {
    let index = &state.registry.construction_crafting;
    materials.iter().any(|&(item, _)| {
        index.wool_inputs.contains_key(&item)
            || state.registry.items.name_of(item).is_some_and(|name| {
                name.as_str() == "minecraft:white_bed"
                    || (name.namespace() == "minecraft" && name.path().ends_with("_wool"))
            })
    })
}

/// Provisioning needs a tool, not the furnace, fuel, terrain or flock census
/// used to explain a missing source. A detached worker is absent from its row.
pub(super) fn has_shears(
    state: &TickState,
    id: SettlementId,
    detached: Option<&crate::villager::VillagerState>,
    images: &[Image],
) -> bool {
    let Some(item) = state
        .registry
        .items
        .id_of(&mc_data::Identifier::parse("minecraft:shears").expect("identifier"))
    else {
        return false;
    };
    let tool = |stack: &mc_data::ItemStack| stack.item_id == item && stack.count > 0;
    detached.is_some_and(|v| v.inventory.iter().flatten().any(tool))
        || images.iter().flat_map(|image| &image.slots).any(tool)
        || residents(state, id).any(|slot| {
            state.entities.row(slot).villager.as_ref().is_some_and(|v| {
                v.settlement == Some(id)
                    && v.inventory.iter().flatten().any(tool)
                    && state.entities.body(slot).alive
                    && crate::villager::shepherd::eligible(state, slot, v)
            })
        })
}

/// Reject irrelevant or stocked lines before simulating any craft. A raw
/// deficit is only a candidate: e.g. string can pay for wool, and a whole
/// bill can use surplus or room not available to an isolated line.
pub(super) fn needs_wool(state: &TickState, bill: &[(u32, u32)], images: &[Image]) -> bool {
    use super::super::construction_crafting::can_fund;
    let have = |id| -> u64 {
        images
            .iter()
            .flat_map(|image| &image.slots)
            .filter(|stack| stack.item_id == id)
            .map(|stack| stack.count.max(0) as u64)
            .sum()
    };
    let shortage = bill.iter().any(|&(item, count)| {
        let ingredients = state.registry.construction_crafting.wool_inputs.get(&item);
        let direct =
            state.registry.items.name_of(item).is_some_and(|name| {
                name.namespace() == "minecraft" && name.path().ends_with("_wool")
            });
        if !direct && ingredients.is_none() {
            return false;
        }
        let missing = u64::from(count).saturating_sub(have(item));
        let short = missing > 0
            && (direct
                || ingredients.is_some_and(|inputs| {
                    inputs.iter().any(|input| {
                        let batches = missing.div_ceil(u64::from(input.output));
                        have(input.item) < batches * u64::from(input.per_batch)
                    })
                }));
        short && (bill.len() == 1 || !can_fund(state, &[(item, count)], images))
    });
    shortage && !can_fund(state, bill, images)
}

fn raw_producible(state: &TickState, caps: &Caps, item: u32) -> Option<bool> {
    let name = state.registry.items.name_of(item)?;
    if !name.as_str().starts_with("minecraft:") {
        return None;
    }
    let path = name.path();
    if mine_raw(path) {
        return Some(caps.miner && caps.mine);
    }
    if log_raw(path) {
        return Some(caps.lumberjack && caps.camp);
    }
    if farmer_raw(path) {
        return Some(caps.farmer && caps.farm);
    }
    let color = path.strip_suffix("_wool")?;
    let index = DYE_COLORS.iter().position(|dyed| *dyed == color)?;
    Some(
        caps.shearer
            && (caps.shears
                || caps.iron >= 2
                || (caps.furnace && caps.fuel && caps.iron + caps.smeltable_iron >= 2))
            && caps.sheep_colors & (1u16 << index) != 0,
    )
}

fn stocked(images: &[Image], item: u32) -> bool {
    images
        .iter()
        .flat_map(|image| &image.slots)
        .any(|stack| !stack.is_empty() && stack.item_id == item && stack.count > 0)
}

fn stocked_ingredient(state: &TickState, images: &[Image], ingredient: &Ingredient) -> bool {
    images.iter().flat_map(|image| &image.slots).any(|stack| {
        !stack.is_empty()
            && mc_data::recipes::ingredient_accepts_stack(
                &state.registry.items,
                &state.registry.item_facts,
                &state.registry.tags,
                stack,
                ingredient,
            )
    })
}

/// Unproducible raw ingredient behind `item`, or `None` when stocked,
/// raw-producible, or craftable through any supported recipe path whose
/// every ingredient is in turn stocked or producible.
fn resolve(
    state: &TickState,
    caps: &Caps,
    item: u32,
    images: &[Image],
    depth: usize,
    work: &mut usize,
    visiting: &mut [u32; VISIT_LEN],
) -> Option<u32> {
    if depth > MAX_DEPTH || *work > MAX_WORK {
        return Some(item);
    }
    if depth != 0 && stocked(images, item) {
        return None;
    }
    let raw_source = raw_producible(state, caps, item);
    if raw_source == Some(true) {
        return None;
    }
    if visiting[..depth].contains(&item) {
        return Some(item);
    }
    visiting[depth] = item;
    let mut failure = None;
    let index = &state.registry.construction_crafting;
    for ingredients in index.source_recipes(item, &state.registry.recipes) {
        *work = work.saturating_add(1);
        match resolve_ingredients(
            state,
            caps,
            item,
            ingredients,
            images,
            depth,
            work,
            visiting,
        ) {
            Ok(()) => return None,
            Err(leaf) => {
                failure.get_or_insert(leaf);
                if *work > MAX_WORK {
                    break;
                }
            }
        }
    }
    // A supported raw resource remains the useful waiting reason even when
    // its alternate crafting route also lacks a source (wool from string).
    if raw_source.is_some() {
        Some(item)
    } else {
        Some(failure.unwrap_or(item))
    }
}

/// `Ok(())` when every ingredient is stocked or producible through some
/// supported path; otherwise the first unproducible raw leaf.
#[allow(clippy::too_many_arguments)]
fn resolve_ingredients(
    state: &TickState,
    caps: &Caps,
    parent: u32,
    ingredients: &[usize],
    images: &[Image],
    depth: usize,
    work: &mut usize,
    visiting: &mut [u32; VISIT_LEN],
) -> Result<(), u32> {
    let index = &state.registry.construction_crafting;
    for &cell in ingredients {
        *work = work.saturating_add(1);
        if *work > MAX_WORK {
            return Err(parent);
        }
        let (ingredient, candidates) = index.source_ingredient(cell);
        if stocked_ingredient(state, images, ingredient) {
            continue;
        }
        let mut satisfied = false;
        let mut failure = parent;
        let mut supported_failure = None;
        for &candidate in candidates {
            *work = work.saturating_add(1);
            match resolve(state, caps, candidate, images, depth + 1, work, visiting) {
                None => {
                    satisfied = true;
                    break;
                }
                Some(leaf) => {
                    if raw_producible(state, caps, leaf).is_some() {
                        supported_failure.get_or_insert(leaf);
                    }
                    failure = leaf;
                    if *work > MAX_WORK {
                        break;
                    }
                }
            }
        }
        if !satisfied {
            return Err(supported_failure.unwrap_or(failure));
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "construction_availability_tests.rs"]
mod tests;
