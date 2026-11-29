//! Demand-bounded smelting through owned, physically tended furnaces.
//! The native furnace tick alone cooks; this worker only moves real stacks.
use super::{VillagerState, mining};
use crate::boundary::BlockPos;
use crate::entities::EntitySlot;
use crate::settlements::{SettlementId, construction, inventory};
use crate::tick::TickState;
use mc_data::ItemStack;
use mc_data::recipes::CookingKind;
use mc_inventory::furnace::{FUEL, INPUT, OUTPUT};
use mc_villager::{Activity, VillagerProfession};
use serde::{Deserialize, Serialize};

#[path = "smelting_cache.rs"]
mod cache;
pub(crate) use crate::registry::{Product, SmeltingRecipe};
use cache::Batch;
pub(crate) use cache::Cache;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "SavedTask")]
pub(crate) struct Task {
    pub furnace: [i32; 3],
    pub phase: Phase,
    pub product: Product,
    /// Quantities actually fetched for this task, tied to their carry slots.
    /// This is a receipt, not another physical inventory.
    pub carried: [Taken; 8],
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SavedTask {
    furnace: [i32; 3],
    phase: Phase,
    // Absence alone selects the old iron-only shape; explicit null must fail.
    #[serde(default, deserialize_with = "present_product")]
    product: Option<Product>,
    #[serde(default)]
    carried: [Taken; 8],
}

fn present_product<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Product>, D::Error> {
    Product::deserialize(d).map(Some)
}

impl TryFrom<SavedTask> for Task {
    type Error = &'static str;

    fn try_from(saved: SavedTask) -> Result<Self, Self::Error> {
        let product = match saved.product {
            Some(product) => product,
            None => Product::Iron,
        };
        if product == Product::Collection && saved.phase == Phase::Load {
            return Err("furnace collection cannot load supplies");
        }
        Ok(Self {
            furnace: saved.furnace,
            phase: saved.phase,
            product,
            carried: saved.carried,
        })
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Taken {
    item: u32,
    count: u32,
    /// Charcoal logs can share a carry slot with fuel of the same identity.
    #[serde(default, skip_serializing_if = "is_zero")]
    input: u32,
}

fn is_zero(count: &u32) -> bool {
    *count == 0
}

impl Task {
    fn new(furnace: [i32; 3], phase: Phase, product: Product) -> Self {
        Self {
            furnace,
            phase,
            product,
            carried: [Taken::default(); 8],
        }
    }

    fn input_item(&self) -> Option<u32> {
        self.carried
            .iter()
            .find(|receipt| receipt.input > 0)
            .map(|receipt| receipt.item)
    }

    fn record_taken(&mut self, before: [u32; 8], inventory: &[Option<ItemStack>; 8], input: bool) {
        for (index, stack) in inventory.iter().enumerate() {
            let Some(stack) = stack else { continue };
            let added = (stack.count.max(0) as u32).saturating_sub(before[index]);
            if added == 0 {
                continue;
            }
            let receipt = &mut self.carried[index];
            if receipt.item != stack.item_id {
                *receipt = Taken {
                    item: stack.item_id,
                    count: 0,
                    input: 0,
                };
            }
            receipt.count = receipt.count.saturating_add(added);
            if input && self.product == Product::Charcoal {
                receipt.input = receipt.input.saturating_add(added);
            }
        }
    }
}

fn carry_counts(v: &VillagerState) -> [u32; 8] {
    std::array::from_fn(|index| {
        v.inventory[index]
            .as_ref()
            .map_or(0, |stack| stack.count.max(0) as u32)
    })
}

fn owned_amount(v: &VillagerState, index: usize, protected: u32) -> u32 {
    let Some(task) = v.smelting.as_ref() else {
        return 0;
    };
    let Some(stack) = v.inventory[index].as_ref() else {
        return 0;
    };
    let receipt = &task.carried[index];
    if receipt.item != stack.item_id {
        return 0;
    }
    receipt
        .count
        .min((stack.count.max(0) as u32).saturating_sub(protected))
}

fn owned_input(v: &VillagerState, index: usize, available: u32) -> u32 {
    let task = v.smelting.as_ref().expect("input requires an active task");
    if task.product == Product::Charcoal {
        available.min(task.carried[index].input)
    } else {
        available
    }
}

fn owned_raw(v: &VillagerState, product: Product, raw: u32) -> u32 {
    if v.smelting.is_none_or(|task| task.product != product) {
        return 0;
    }
    v.inventory
        .iter()
        .enumerate()
        .filter(|(_, stack)| stack.as_ref().is_some_and(|stack| stack.item_id == raw))
        .map(|(index, _)| owned_input(v, index, owned_amount(v, index, 0)))
        .sum()
}

fn debit_limit(state: &mut TickState, v: &VillagerState, recipe: SmeltingRecipe) -> Option<u32> {
    let product = v.smelting.expect("active load").product;
    let (demand, committed) = cache::for_debit(state, v, product, recipe.output);
    let other = committed.saturating_sub(owned_raw(v, product, recipe.raw));
    // Do not fund an oversized pre-existing batch with town fuel, nor add fuel
    // to a bounded batch after new stock already covers its gap.
    if product != Product::Iron && other > demand {
        return None;
    }
    (demand > 0).then(|| demand.saturating_sub(other))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Phase {
    Load,
    Deliver,
}

fn pos([x, y, z]: [i32; 3]) -> BlockPos {
    BlockPos { x, y, z }
}

fn furnace_point(point: &mc_script::ScriptWorksiteInteractionPoint) -> Option<[i32; 3]> {
    match point {
        mc_script::ScriptWorksiteInteractionPoint::Workstation { at, capability }
            if capability == "minecraft:furnace" =>
        {
            Some(*at)
        }
        _ => None,
    }
}

/// Loaded furnaces in certified buildings or town-registered workstations.
/// Natural mining/lumber zones never confer ownership of somebody's furnace.
pub(crate) fn owned_furnaces(
    state: &TickState,
    id: SettlementId,
) -> impl Iterator<Item = [i32; 3]> + '_ {
    let cached = cache::current(state, id);
    let uncached = cached.is_none().then(|| discover_owned_furnaces(state, id));
    cached
        .into_iter()
        .flat_map(|slice| slice.furnaces.iter().copied())
        .filter(move |&[x, y, z]| {
            state
                .block_entities
                .get(&(x, y, z))
                .is_some_and(|entity| entity.furnace.is_some() && entity.slots.len() == 3)
                && state
                    .world
                    .block_at(x, y, z)
                    .and_then(|block| state.registry.blocks.by_id(mc_world::BlockStateId(block)))
                    .is_some_and(|block| block.block.id.as_str() == "minecraft:furnace")
        })
        .chain(uncached.into_iter().flatten())
}

fn discover_owned_furnaces(
    state: &TickState,
    id: SettlementId,
) -> impl Iterator<Item = [i32; 3]> + '_ {
    let record = state.settlements.get(id);
    // Reuse the native certificate ledger, including its owner and committed-
    // structure checks; a standalone plugin registration grants no town access.
    let registered = record
        .and_then(|record| record.district.as_ref())
        .and_then(|district| {
            crate::plugin_structures::building_facts(
                state,
                &district.owner,
                district
                    .buildings
                    .iter()
                    .map(|building| (building.id.as_str(), building.kind == "worksite")),
            )
            .ok()
        })
        .unwrap_or_default();
    let workstation = record
        .and_then(|record| record.furnace_workstation.as_deref())
        .and_then(|handle| {
            crate::plugin_structures::settlement_builds::furnace_workstation(state, id, handle)
        });
    let (min_x, max_x) = record
        .into_iter()
        .flat_map(|record| record.buildings.values())
        .filter(|building| !building.natural_zone)
        .map(|building| (building.bounds.min[0], building.bounds.max[0]))
        .chain(
            registered
                .iter()
                .filter(|facts| facts.dimension == state.dimension.name())
                .flat_map(|facts| facts.points.iter().filter_map(furnace_point))
                .map(|at| (at[0], at[0])),
        )
        .chain(workstation.map(|at| (at[0], at[0])))
        .fold(None, |range, (left, right)| match range {
            None => Some((left, right)),
            Some((min, max)) => Some((min.min(left), max.max(right))),
        })
        .unwrap_or((0, 0));
    // Native custody is ordered by (x,y,z): range over this settlement, not
    // every loaded world's containers, and never allocate a discovery list.
    state
        .block_entities
        .range((min_x, i32::MIN, i32::MIN)..=(max_x, i32::MAX, i32::MAX))
        .filter_map(move |(&(x, y, z), entity)| {
            let record = record?;
            let at = [x, y, z];
            (entity.furnace.is_some()
                && entity.slots.len() == 3
                && (record.buildings.values().any(|building| {
                    !building.natural_zone
                        && at.into_iter().enumerate().all(|(axis, n)| {
                            n >= building.bounds.min[axis] && n <= building.bounds.max[axis]
                        })
                }) || workstation == Some(at)
                    || registered.iter().any(|facts| {
                        facts.dimension == state.dimension.name()
                            && facts
                                .points
                                .iter()
                                .filter_map(furnace_point)
                                .any(|point| point == at)
                    }))
                && state
                    .world
                    .block_at(x, y, z)
                    .and_then(|block| state.registry.blocks.by_id(mc_world::BlockStateId(block)))
                    .is_some_and(|block| block.block.id.as_str() == "minecraft:furnace"))
            .then_some(at)
        })
}

fn endpoint(state: &TickState, position: [i32; 3]) -> inventory::Endpoint {
    inventory::Endpoint::Container {
        dimension: state.dimension.name().into(),
        position,
    }
}

fn count(v: &VillagerState, item: u32) -> u32 {
    v.inventory
        .iter()
        .flatten()
        .filter(|s| s.item_id == item)
        .map(|s| s.count.max(0) as u32)
        .sum()
}

fn fuel_ticks(state: &TickState, stack: &ItemStack) -> u32 {
    if stack.is_empty() {
        return 0;
    }
    mc_data::recipes::furnace_fuel_ticks(&state.registry.tags, CookingKind::Furnace, stack.item_id)
        .map_or(0, |ticks| ticks.max(0) as u32)
}

/// Stock and pipeline promises for one product, including the detached brain.
fn committed(
    state: &TickState,
    v: &VillagerState,
    product: Product,
    recipe: SmeltingRecipe,
) -> u32 {
    let id = v.settlement.expect("bound worker");
    let SmeltingRecipe { raw, output, .. } = recipe;
    let accepts_output = |stack: &ItemStack| {
        stack.item_id == output && (product != Product::Charcoal || stack.item_model.is_none())
    };
    let carried = |v: &VillagerState| {
        // Stone demand already subtracts the bound Builder's own applicable carry.
        let output =
            if product == Product::Stone && v.data.profession == VillagerProfession::Builder {
                0
            } else {
                v.inventory
                    .iter()
                    .flatten()
                    .filter(|stack| accepts_output(stack))
                    .map(|stack| stack.count.max(0) as u32)
                    .sum()
            };
        let input = if product == Product::Charcoal {
            v.smelting.as_ref().and_then(Task::input_item)
        } else {
            Some(raw)
        };
        output + input.map_or(0, |raw| owned_raw(v, product, raw))
    };
    let mut total = carried(v);
    for (_, image) in inventory::town_storage(state, id) {
        let free = if product == Product::Charcoal {
            inventory::unreserved_plain_stock(state, &image)
        } else {
            let Ok(free) = inventory::unreserved_stock(state, &image) else {
                continue;
            };
            free
        };
        let amount = free.get(&output).copied().unwrap_or(0);
        total = total.saturating_add(u32::try_from(amount).unwrap_or(u32::MAX));
    }
    for slot in construction::residents(state, id) {
        if state.entities.body(slot).alive
            && let Some(other) = &state.entities.row(slot).villager
            && other.settlement == Some(id)
            && !crate::settlements::economy::worker_reserved(
                state,
                Some(id),
                state.entities.row(slot).uuid,
            )
        {
            total = total.saturating_add(carried(other));
        }
    }
    for at in owned_furnaces(state, id) {
        let slots = &state.block_entities[&(at[0], at[1], at[2])].slots;
        let input = &slots[INPUT];
        if !input.is_empty()
            && input.item_model.is_none()
            && (input.item_id == raw
                || (product == Product::Charcoal
                    && product
                        .recipe(&state.registry, Some(input.item_id))
                        .is_some()))
        {
            total = total.saturating_add(input.count as u32);
        }
        if accepts_output(&slots[OUTPUT]) {
            total = total.saturating_add(slots[OUTPUT].count.max(0) as u32);
        }
    }
    total
}

/// Use the shared reservation-floor authority before selecting a source.
fn source(
    state: &TickState,
    image: &inventory::Image,
    plain: bool,
    accepts: impl Fn(usize, &ItemStack) -> bool,
) -> Option<(usize, u32)> {
    let free = if plain {
        inventory::unreserved_plain_stock(state, image)
    } else {
        inventory::unreserved_stock(state, image).ok()?
    };
    image.slots.iter().enumerate().find_map(|(index, stack)| {
        let amount = free
            .get(&stack.item_id)
            .copied()
            .unwrap_or(0)
            .min(u64::from(u32::MAX)) as u32;
        (stack.count > 0 && amount > 0 && accepts(index, stack)).then_some((index, amount))
    })
}

enum FuelBudget {
    Surplus(std::collections::BTreeMap<u32, u64>),
    Unrestricted,
}

impl FuelBudget {
    fn units(&self, item: u32) -> u32 {
        match self {
            Self::Unrestricted => u32::MAX,
            Self::Surplus(stock) => {
                u32::try_from(stock.get(&item).copied().unwrap_or(0)).unwrap_or(u32::MAX)
            }
        }
    }

    fn withhold(&mut self, item: u32, count: u32) {
        if let Self::Surplus(stock) = self
            && let Some(available) = stock.get_mut(&item)
        {
            *available = available.saturating_sub(u64::from(count));
        }
    }
}

fn fuel_budget(
    state: &mut TickState,
    id: SettlementId,
    product: Product,
    carry: impl Iterator<Item = (u32, u32)>,
) -> Option<FuelBudget> {
    if let Some(stock) = construction::furnace_fuel_surplus(state, id, product, carry) {
        return Some(FuelBudget::Surplus(stock));
    }
    cache::warn_unreadable_fuel_bill(state, id);
    (product == Product::Iron).then_some(FuelBudget::Unrestricted)
}

type RawDebit = (usize, u32, u32);

/// One fuel slot can only receive mutually stackable fuel. Look across the
/// reachable banks if a single stack cannot finish the first cook.
fn has_compatible_fuel(
    state: &TickState,
    stock: &[([i32; 3], inventory::Image)],
    fuel: &ItemStack,
    debit: Option<RawDebit>,
    mut remaining: u64,
) -> bool {
    for (image, (_, before)) in stock.iter().enumerate() {
        let units: u64 = before
            .slots
            .iter()
            .filter(|stack| {
                !stack.is_empty() && mc_data::inventory_semantics_26_1_2::can_stack(fuel, stack)
            })
            .map(|stack| stack.count as u64)
            .sum();
        if units == 0 {
            continue;
        }
        let pending = debit
            .filter(|&(at, item, _)| at == image && item == fuel.item_id)
            .map_or(0, |(_, _, amount)| u64::from(amount));
        let free = inventory::unreserved_plain_stock(state, before);
        let available = units
            .min(free.get(&fuel.item_id).copied().unwrap_or(0))
            .saturating_sub(pending);
        remaining = remaining.saturating_sub(available);
        if remaining == 0 {
            return true;
        }
    }
    false
}

/// Keep the storage route preference within each fuel class, but prefer coal
/// or charcoal across the whole bank before considering another fuel.
fn fuel_source(
    state: &TickState,
    stock: &[([i32; 3], inventory::Image)],
    budget: &FuelBudget,
    compatible: Option<&ItemStack>,
    held: u32,
    debit: Option<RawDebit>,
    minimum_ticks: u32,
) -> Option<(usize, usize, u32)> {
    let mut fallback = None;
    for (image, (_, before)) in stock.iter().enumerate() {
        let free = inventory::unreserved_plain_stock(state, before);
        for (index, stack) in before.slots.iter().enumerate() {
            if stack.item_model.is_some() {
                continue;
            }
            let ticks = fuel_ticks(state, stack);
            if ticks == 0
                || compatible.is_some_and(|other| {
                    !mc_data::inventory_semantics_26_1_2::can_stack(other, stack)
                })
            {
                continue;
            }
            let pending = debit.filter(|&(_, item, _)| item == stack.item_id);
            let room = budget
                .units(stack.item_id)
                .saturating_sub(held)
                .saturating_sub(pending.map_or(0, |(_, _, amount)| amount));
            let taken_here = pending
                .filter(|&(source, _, _)| source == image)
                .map_or(0, |(_, _, amount)| u64::from(amount));
            let amount = free
                .get(&stack.item_id)
                .copied()
                .unwrap_or(0)
                .saturating_sub(taken_here)
                .min(u64::from(room));
            if amount == 0 {
                continue;
            }
            if minimum_ticks > 0 {
                let required = minimum_ticks.div_ceil(ticks);
                if required > room
                    || (u64::from(required) > amount.min(stack.count as u64)
                        && !has_compatible_fuel(state, stock, stack, debit, u64::from(required)))
                {
                    continue;
                }
            }
            let source = (image, index, u32::try_from(amount).unwrap_or(u32::MAX));
            if state
                .registry
                .preferred_furnace_fuel
                .contains(&Some(stack.item_id))
            {
                return Some(source);
            }
            fallback.get_or_insert(source);
        }
    }
    fallback
}

fn may_fuel(
    state: &mut TickState,
    id: SettlementId,
    product: Product,
    stock: &[([i32; 3], inventory::Image)],
    minimum_ticks: u32,
) -> bool {
    fuel_budget(state, id, product, std::iter::empty()).is_some_and(|budget| {
        fuel_source(state, stock, &budget, None, 0, None, minimum_ticks).is_some()
    })
}

fn failed(v: &VillagerState, at: [i32; 3]) -> bool {
    v.navigation_search_failed && v.navigation_target == Some(pos(at))
}

/// Keep an approach stable, but do not monopolize a known failed source.
fn storage(
    state: &TickState,
    slot: EntitySlot,
    v: &VillagerState,
) -> Vec<([i32; 3], inventory::Image)> {
    let mut stock = inventory::town_storage(state, v.settlement.expect("bound worker"));
    stock.retain(|(at, _)| !failed(v, *at));
    stock.sort_by_key(|(at, _)| {
        (
            !mining::near(state, slot, pos(*at), 2.5),
            v.navigation_target != Some(pos(*at)),
        )
    });
    stock
}

/// A successful fenced source mutation and detached carry update share one tick.
fn take(
    state: &mut TickState,
    slot: EntitySlot,
    v: &mut VillagerState,
    before: inventory::Image,
    index: usize,
    maximum: u32,
) -> Option<BlockPos> {
    let inventory::Endpoint::Container { position, .. } = before.endpoint else {
        unreachable!("container source")
    };
    let source = &before.slots[index];
    let amount = (source.count.max(0) as u32)
        .min(maximum)
        .min(mining::room(state, v, source).max(0) as u32);
    if amount == 0 {
        return None;
    }
    if !mining::near(state, slot, pos(position), 2.5) {
        return Some(pos(position));
    }
    let mut moving = source.clone();
    moving.count = amount as i32;
    let mut after = before.slots.clone();
    after[index].count -= amount as i32;
    if after[index].count == 0 {
        after[index] = ItemStack::EMPTY;
    }
    let maximum = state.registry.item_rules().max_stack(&moving);
    if inventory::commit(state, vec![inventory::Change { before, after }]).is_ok() {
        super::brain::add_inventory(v, &mut moving, maximum);
    }
    None
}

fn deliver(state: &mut TickState, slot: EntitySlot, v: &mut VillagerState) -> Option<BlockPos> {
    let product = v.smelting.expect("active delivery").product;
    let shears = mining::item_id(state, "shears");
    let raw = if product == Product::Charcoal {
        v.smelting.as_ref().and_then(Task::input_item)
    } else {
        product
            .recipe(&state.registry, None)
            .map(|recipe| recipe.raw)
    };
    let promised = raw.map_or(0, |raw| owned_raw(v, product, raw));
    let mut protected = crate::settlements::economy::protected_carry(state, slot, v);
    for (index, stack) in v.inventory.iter().enumerate() {
        if let Some(stack) = stack
            && Some(stack.item_id) == shears
        {
            protected[index] = stack.count.max(0) as u32;
        }
    }
    let target = mining::deposit_with_protected(state, slot, v, protected);
    if let (Some(id), Some(raw)) = (v.settlement, raw) {
        cache::returned_raw(
            state,
            id,
            product,
            promised.saturating_sub(owned_raw(v, product, raw)),
        );
    }
    if !v
        .inventory
        .iter()
        .zip(protected)
        .any(|(stack, held)| stack.as_ref().is_some_and(|s| s.count > held as i32))
    {
        v.smelting = None;
    }
    target
}

#[allow(clippy::too_many_arguments)]
fn insert(
    state: &mut TickState,
    slot: EntitySlot,
    v: &mut VillagerState,
    at: [i32; 3],
    raw: u32,
    mut remaining: u32,
    fuel: Option<&ItemStack>,
    mut fuel_remaining: u32,
) -> Option<BlockPos> {
    if !mining::near(state, slot, pos(at), 2.5) {
        return Some(pos(at));
    }
    let Ok(before) = inventory::load(state, &endpoint(state, at)) else {
        return None;
    };
    let mut after = before.slots.clone();
    let mut carry = v.inventory.clone();
    let protected = crate::settlements::economy::protected_carry(state, slot, v);
    let mut task = v.smelting.expect("active load");
    let rules = state.registry.item_rules();
    let mut moved = false;
    let mut inserted_raw = 0_u32;
    for (carry_index, stack) in carry.iter_mut().enumerate() {
        let Some(moving) = stack else {
            continue;
        };
        let available = owned_amount(v, carry_index, protected[carry_index]);
        let input = if moving.item_id == raw {
            owned_input(v, carry_index, available)
        } else {
            0
        };
        let fuel = if fuel
            .is_some_and(|fuel| mc_data::inventory_semantics_26_1_2::can_stack(fuel, moving))
        {
            available - input
        } else {
            0
        };
        for (index, available, limit) in [
            (INPUT, input, &mut remaining),
            (FUEL, fuel, &mut fuel_remaining),
        ] {
            let stored = &mut after[index];
            if available == 0
                || (!stored.is_empty()
                    && !mc_data::inventory_semantics_26_1_2::can_stack(stored, moving))
            {
                continue;
            }
            let amount = moving
                .count
                .min(available.min(i32::MAX as u32) as i32)
                .min(
                    rules.max_stack(moving).min(99)
                        - if stored.is_empty() { 0 } else { stored.count },
                )
                .min((*limit).min(i32::MAX as u32) as i32);
            if amount <= 0 {
                continue;
            }
            if stored.is_empty() {
                *stored = moving.clone();
                stored.count = 0;
            }
            stored.count += amount;
            moving.count -= amount;
            let amount = amount as u32;
            let receipt = &mut task.carried[carry_index];
            receipt.count -= amount;
            *limit -= amount;
            if index == INPUT {
                receipt.input = receipt.input.saturating_sub(amount);
                inserted_raw += amount;
            }
            moved = true;
        }
        if moving.count == 0 {
            *stack = None;
        }
    }
    if moved && inventory::commit(state, vec![inventory::Change { before, after }]).is_ok() {
        v.inventory = carry;
        task.phase = Phase::Deliver;
        if inserted_raw > 0 {
            let settlement = v.settlement.expect("bound worker");
            let record = state.smelting_cache.batches.entry(at).or_insert(Batch {
                settlement,
                product: task.product,
                raw,
                count: 0,
            });
            if record.settlement == settlement
                && record.product == task.product
                && record.raw == raw
            {
                record.count = record.count.saturating_add(inserted_raw);
            } else {
                *record = Batch {
                    settlement,
                    product: task.product,
                    raw,
                    count: inserted_raw,
                };
            }
        }
        v.smelting = Some(task);
    }
    None
}

fn load(
    state: &mut TickState,
    slot: EntitySlot,
    v: &mut VillagerState,
    at: [i32; 3],
    recipe: SmeltingRecipe,
    mut maximum: u32,
) -> Option<BlockPos> {
    let task = v.smelting.expect("active load");
    let SmeltingRecipe {
        raw,
        output,
        cook_ticks: cook,
    } = recipe;
    // A pre-receipt persisted task may own no carried material. Return legacy
    // raw/fuel carry instead of adopting unrelated stacks as furnace supplies.
    if task.carried.iter().all(|receipt| receipt.count == 0)
        && v.inventory
            .iter()
            .flatten()
            .any(|stack| stack.item_id == raw || fuel_ticks(state, stack) > 0)
    {
        v.smelting.as_mut().expect("active load").phase = Phase::Deliver;
        return deliver(state, slot, v);
    }
    if mining::near(state, slot, pos(at), 2.5) {
        let Some(limit) = debit_limit(state, v, recipe) else {
            v.smelting.as_mut().expect("active load").phase = Phase::Deliver;
            return deliver(state, slot, v);
        };
        if limit == 0 && owned_raw(v, task.product, raw) > 0 {
            v.smelting.as_mut().expect("active load").phase = Phase::Deliver;
            return deliver(state, slot, v);
        }
        maximum = limit;
    }
    let furnace = &state.block_entities[&(at[0], at[1], at[2])];
    let input = &furnace.slots[INPUT];
    if (!input.is_empty() && input.item_id != raw)
        || (!furnace.slots[OUTPUT].is_empty()
            && (furnace.slots[OUTPUT].item_id != output
                || (task.product == Product::Charcoal
                    && furnace.slots[OUTPUT].item_model.is_some())))
    {
        v.smelting.as_mut().expect("active load").phase = Phase::Deliver;
        return deliver(state, slot, v);
    }
    let protected = crate::settlements::economy::protected_carry(state, slot, v);
    let id = v.settlement.expect("bound worker");
    let mut carried_raw = 0;
    let held_fuel: [Option<(u32, u32)>; 8] = std::array::from_fn(|index| {
        let stack = v.inventory[index].as_ref()?;
        let available = owned_amount(v, index, protected[index]);
        let input = if stack.item_id == raw {
            owned_input(v, index, available)
        } else {
            0
        };
        carried_raw += input;
        let count = available - input;
        (count > 0 && stack.item_model.is_none() && fuel_ticks(state, stack) > 0)
            .then_some((stack.item_id, count))
    });
    let held_supplies = held_fuel.iter().flatten().copied().chain(
        (task.product == Product::Charcoal && carried_raw > 0).then_some((raw, carried_raw)),
    );
    let Some(mut budget) = fuel_budget(state, id, task.product, held_supplies) else {
        return return_supplies(state, slot, v);
    };
    let admitted_maximum = maximum;
    if task.product == Product::Charcoal {
        maximum = maximum.min(budget.units(raw));
        if maximum == 0 && carried_raw > 0 {
            return return_supplies(state, slot, v);
        }
        budget.withhold(raw, carried_raw.min(maximum));
    }
    let furnace = &state.block_entities[&(at[0], at[1], at[2])];
    let input = &furnace.slots[INPUT];
    let progress = furnace.furnace.as_ref().expect("owned furnace");
    let fuel = &furnace.slots[FUEL];
    let compatible = (!fuel.is_empty()).then_some(fuel).or_else(|| {
        held_fuel
            .iter()
            .zip(&v.inventory)
            .find_map(|(held, stack)| {
                let (item, _) = (*held)?;
                (budget.units(item) > 0).then_some(stack.as_ref().expect("held fuel"))
            })
    });
    let loaded = if input.item_id == raw {
        input.count.max(0) as u32
    } else {
        0
    };
    let started = progress.cook_progress.max(0) as u32;
    let needed = (carried_raw.min(maximum) + loaded)
        .saturating_mul(cook)
        .saturating_sub(started);
    let held = compatible.map_or(0, |fuel| {
        held_fuel
            .iter()
            .zip(&v.inventory)
            .filter_map(|(held, stack)| {
                let (_, count) = (*held)?;
                mc_data::inventory_semantics_26_1_2::can_stack(fuel, stack.as_ref()?)
                    .then_some(count)
            })
            .sum::<u32>()
    });
    let carry_fuel = compatible.map_or(0, |fuel| {
        let available = held.min(budget.units(fuel.item_id));
        if task.product == Product::Charcoal {
            let room = state.registry.item_rules().max_stack(fuel).min(99)
                - furnace.slots[FUEL].count.max(0);
            available.min(room.max(0) as u32)
        } else {
            available
        }
    });
    // An already burning furnace decrements before cooking; its last tick
    // needs a queued fuel item or it cannot finish the recipe.
    let lit = progress.lit_remaining.max(0) as u32;
    let lit = if task.product == Product::Charcoal {
        lit.saturating_sub(1)
    } else {
        lit
    };
    let supplied = lit
        + fuel_ticks(state, &furnace.slots[FUEL])
            .saturating_mul(furnace.slots[FUEL].count.max(0) as u32)
        + compatible.map_or(0, |fuel| fuel_ticks(state, fuel).saturating_mul(carry_fuel));
    if supplied < needed {
        let mut stock = storage(state, slot, v);
        let minimum_ticks = if task.product == Product::Charcoal {
            loaded
                .max(1)
                .saturating_mul(cook)
                .saturating_sub(started)
                .saturating_sub(supplied)
        } else {
            0
        };
        if let Some((image, index, free)) = fuel_source(
            state,
            &stock,
            &budget,
            compatible,
            held,
            None,
            minimum_ticks,
        ) {
            let (source_at, before) = stock.swap_remove(image);
            let stack = &before.slots[index];
            if mining::room(state, v, stack) == 0 {
                v.smelting.as_mut().expect("active load").phase = Phase::Deliver;
                return deliver(state, slot, v);
            }
            if mining::near(state, slot, pos(source_at), 2.5) {
                let Some(limit) = debit_limit(state, v, recipe) else {
                    v.smelting.as_mut().expect("active load").phase = Phase::Deliver;
                    return deliver(state, slot, v);
                };
                if limit == 0 && owned_raw(v, task.product, raw) > 0 {
                    v.smelting.as_mut().expect("active load").phase = Phase::Deliver;
                    return deliver(state, slot, v);
                }
                if limit != admitted_maximum {
                    // Demand is refreshed at most once this tick: recomputing
                    // the fuel budget cannot recurse a second time.
                    return load(state, slot, v, at, recipe, limit);
                }
            }
            let amount = (needed - supplied)
                .div_ceil(fuel_ticks(state, stack))
                .min(free);
            let prior = carry_counts(v);
            let target = take(state, slot, v, before, index, amount);
            if prior != carry_counts(v) {
                v.smelting
                    .as_mut()
                    .expect("active load")
                    .record_taken(prior, &v.inventory, false);
                return target;
            }
            if target.is_some() {
                return target;
            }
            v.smelting.as_mut().expect("active load").phase = Phase::Deliver;
            return deliver(state, slot, v);
        }
        if supplied == 0 {
            return return_supplies(state, slot, v);
        }
        if task.product == Product::Charcoal {
            // There is no durable proof that a later worker may remove raw
            // input after a restart. Insert only the portion that can finish
            // with the burn time physically in this furnace transaction.
            let existing = loaded.saturating_mul(cook).saturating_sub(started);
            if supplied < existing {
                return return_supplies(state, slot, v);
            }
            maximum = maximum.min((supplied - existing) / cook);
            if maximum == 0 && carried_raw > 0 {
                return return_supplies(state, slot, v);
            }
        }
    }
    let fuel_template = compatible.cloned();
    let target = insert(
        state,
        slot,
        v,
        at,
        raw,
        maximum,
        fuel_template.as_ref(),
        carry_fuel,
    );
    if target.is_none() && v.smelting.is_some_and(|task| task.phase == Phase::Load) {
        // No insertion and no route means this load cannot make progress.
        // Release the durable task rather than monopolizing every work turn.
        v.smelting.as_mut().expect("active load").phase = Phase::Deliver;
        return deliver(state, slot, v);
    }
    target
}

/// `Some` owns this work turn, even when the transfer completes without walking.
/// This prevents the shepherd consuming freshly extracted ingots before deposit.
pub(super) fn work(
    state: &mut TickState,
    slot: EntitySlot,
    v: &mut VillagerState,
) -> Option<Option<BlockPos>> {
    if v.age < 0
        || v.sleeping
        || v.conversion_time.is_some()
        || v.activity == Activity::Panic
        || crate::settlements::economy::worker_reserved(
            state,
            v.settlement,
            state.entities.row(slot).uuid,
        )
    {
        return None;
    }
    // Miners already handle ore, so a town whose adults all hold jobs still
    // smelts its construction iron; forestry and workshop staff only empty output.
    let tender = matches!(
        v.data.profession,
        VillagerProfession::None | VillagerProfession::Shepherd | VillagerProfession::Miner
    );
    if v.smelting.is_none()
        && matches!(
            v.data.profession,
            VillagerProfession::Builder | VillagerProfession::Soldier | VillagerProfession::Nitwit
        )
    {
        return None;
    }
    let id = v.settlement?;
    if v.smelting.is_some_and(|task| task.phase == Phase::Deliver) {
        return Some(deliver(state, slot, v));
    }
    if v.activity != Activity::Work
        || !(2_000..9_000).contains(&state.day_time.rem_euclid(24_000))
        || !crate::command_rules::boolean(state, crate::command_rules::BoolRule::MOB_GRIEFING)
    {
        return None;
    }
    state.settlements.get(id)?;
    cache::prepare(state, id);
    if let Some(mut task) = v.smelting {
        let raw = if task.product == Product::Charcoal {
            task.input_item().or_else(|| {
                let [x, y, z] = task.furnace;
                let input = state.block_entities.get(&(x, y, z))?.slots.get(INPUT)?;
                (!input.is_empty()).then_some(input.item_id)
            })
        } else {
            None
        };
        let Some(recipe) = task.product.recipe(&state.registry, raw) else {
            return Some(return_supplies(state, slot, v));
        };
        let (demand, committed) = cache::budget(state, v, task.product, recipe);
        if demand == 0 || !owned_furnaces(state, id).any(|at| at == task.furnace) {
            return Some(return_supplies(state, slot, v));
        }
        let raw_owned = owned_raw(v, task.product, recipe.raw);
        let maximum = demand.saturating_sub(committed.saturating_sub(raw_owned));
        if maximum == 0 && raw_owned > 0 {
            return Some(return_supplies(state, slot, v));
        }
        if failed(v, task.furnace) {
            let alternate = owned_furnaces(state, id)
                .find(|at| *at != task.furnace && accepts_batch(state, *at, recipe));
            if let Some(at) = alternate {
                task.furnace = at;
                v.smelting = Some(task);
            } else {
                return Some(return_supplies(state, slot, v));
            }
        }
        return Some(load(state, slot, v, task.furnace, recipe, maximum));
    }
    let output = owned_furnaces(state, id)
        .filter(|at| !failed(v, *at))
        .filter_map(|at| {
            let entity = &state.block_entities[&(at[0], at[1], at[2])];
            if entity.slots[OUTPUT].is_empty()
                && (!tender
                    || entity.slots[FUEL].is_empty()
                    || fuel_ticks(state, &entity.slots[FUEL]) > 0)
            {
                return None;
            }
            let before = inventory::load(state, &endpoint(state, at)).ok()?;
            let (index, free) = source(state, &before, false, |index, s| {
                index == OUTPUT || (tender && index == FUEL && fuel_ticks(state, s) == 0)
            })?;
            (mining::room(state, v, &before.slots[index]) > 0).then_some((at, before, index, free))
        })
        .min_by_key(|(at, _, _, _)| {
            (
                !mining::near(state, slot, pos(*at), 2.5),
                v.navigation_target != Some(pos(*at)),
            )
        });
    if let Some((at, before, index, free)) = output {
        let prior: i32 = v.inventory.iter().flatten().map(|s| s.count).sum();
        let target = take(state, slot, v, before, index, free);
        if v.inventory.iter().flatten().map(|s| s.count).sum::<i32>() > prior {
            v.smelting = Some(Task::new(at, Phase::Deliver, Product::Collection));
        }
        return Some(target);
    }
    if !tender {
        return None;
    }
    if let Some(recovered) = recover_batches(state, slot, v, id) {
        return Some(recovered);
    }
    Product::TENDED.into_iter().find_map(|product| {
        let recipe = product.recipe(&state.registry, None)?;
        supply(state, slot, v, id, product, recipe)
    })
}

fn return_supplies(
    state: &mut TickState,
    slot: EntitySlot,
    v: &mut VillagerState,
) -> Option<BlockPos> {
    v.smelting.as_mut().expect("active task").phase = Phase::Deliver;
    deliver(state, slot, v)
}

/// Return a settlement-placed raw remainder that can no longer be cooked: the
/// bill that needed it is gone or already over-committed, or the furnace has
/// neither fuel nor a fundable surplus to finish it. The in-memory insertion
/// receipt bounds the count; it does not detect swaps of matching raw IDs.
fn recover_batches(
    state: &mut TickState,
    slot: EntitySlot,
    v: &mut VillagerState,
    id: SettlementId,
) -> Option<Option<BlockPos>> {
    let furnaces: Vec<[i32; 3]> = owned_furnaces(state, id)
        .filter(|at| state.smelting_cache.batches.contains_key(at))
        .collect();
    for at in furnaces {
        let batch = *state.smelting_cache.batches.get(&at)?;
        if batch.settlement != id {
            continue;
        }
        let (present, lit, fueled) = {
            let entity = &state.block_entities[&(at[0], at[1], at[2])];
            let input = &entity.slots[INPUT];
            (
                if input.item_id == batch.raw {
                    input.count.max(0) as u32
                } else {
                    0
                },
                entity.furnace.as_ref().is_some_and(|f| f.is_lit()),
                !entity.slots[FUEL].is_empty(),
            )
        };
        if present == 0 {
            state.smelting_cache.batches.remove(&at);
            continue;
        }
        // Cooking consumes the material this town placed first; never claim
        // more than the furnace still holds of it.
        let owned = batch.count.min(present);
        state
            .smelting_cache
            .batches
            .get_mut(&at)
            .expect("tracked batch")
            .count = owned;
        let Some(recipe) = batch.product.recipe(&state.registry, Some(batch.raw)) else {
            state.smelting_cache.batches.remove(&at);
            continue;
        };
        let (demand, committed) = cache::budget(state, v, batch.product, recipe);
        let abandoned = demand == 0 || (batch.product != Product::Iron && committed > demand);
        let stalled = !lit && !fueled && {
            let stock = storage(state, slot, v);
            !may_fuel(state, id, batch.product, &stock, 0)
        };
        if !abandoned && !stalled {
            continue;
        }
        let before = inventory::load(state, &endpoint(state, at)).ok()?;
        let prior = count(v, batch.raw);
        let target = take(state, slot, v, before, INPUT, owned);
        let moved = count(v, batch.raw).saturating_sub(prior);
        if moved > 0 {
            let record = state
                .smelting_cache
                .batches
                .get_mut(&at)
                .expect("tracked batch");
            record.count = record.count.saturating_sub(moved);
            if record.count == 0 {
                state.smelting_cache.batches.remove(&at);
            }
            v.smelting = Some(Task::new(at, Phase::Deliver, batch.product));
        }
        return Some(target);
    }
    None
}

fn accepts_batch(state: &TickState, at: [i32; 3], recipe: SmeltingRecipe) -> bool {
    let slots = &state.block_entities[&(at[0], at[1], at[2])].slots;
    slots[INPUT].is_empty()
        && (slots[OUTPUT].is_empty() || slots[OUTPUT].item_id == recipe.output)
        && (slots[FUEL].is_empty() || fuel_ticks(state, &slots[FUEL]) > 0)
}

fn supply(
    state: &mut TickState,
    slot: EntitySlot,
    v: &mut VillagerState,
    id: SettlementId,
    product: Product,
    recipe: SmeltingRecipe,
) -> Option<Option<BlockPos>> {
    let (demand, committed) = cache::budget(state, v, product, recipe);
    if demand == 0 || (product != Product::Iron && committed > demand) {
        return None;
    }
    let accepts_input = |state: &TickState, raw| {
        raw == recipe.raw
            || (product == Product::Charcoal
                && product.recipe(&state.registry, Some(raw)).is_some())
    };
    // Finish fuel for an already committed batch before loading any new input.
    let unfueled = owned_furnaces(state, id)
        .filter(|at| !failed(v, *at))
        .find(|at| {
            let entity = &state.block_entities[&(at[0], at[1], at[2])];
            !entity.slots[INPUT].is_empty()
                && entity.slots[INPUT].item_model.is_none()
                && accepts_input(state, entity.slots[INPUT].item_id)
                && entity.slots[FUEL].is_empty()
                && !entity.furnace.as_ref().expect("furnace").is_lit()
        });
    if let Some(at @ [x, y, z]) = unfueled {
        let raw = state.block_entities[&(x, y, z)].slots[INPUT].item_id;
        let recipe = product.recipe(&state.registry, Some(raw))?;
        if v.inventory
            .iter()
            .flatten()
            .any(|stack| stack.item_id == recipe.raw || fuel_ticks(state, stack) > 0)
        {
            v.smelting = Some(Task::new(at, Phase::Deliver, product));
            return Some(deliver(state, slot, v));
        }
        let stock = storage(state, slot, v);
        let minimum_ticks = if product == Product::Charcoal {
            let count = state.block_entities[&(x, y, z)].slots[INPUT].count as u32;
            count.saturating_mul(recipe.cook_ticks)
        } else {
            0
        };
        if !may_fuel(state, id, product, &stock, minimum_ticks) {
            return None;
        }
        v.smelting = Some(Task::new(at, Phase::Load, product));
        return Some(load(state, slot, v, at, recipe, 0));
    }
    let missing = demand.saturating_sub(committed);
    if missing == 0 {
        return None;
    }
    if v.inventory
        .iter()
        .flatten()
        .any(|s| accepts_input(state, s.item_id) || fuel_ticks(state, s) > 0)
    {
        v.smelting = Some(Task::new(
            owned_furnaces(state, id).next()?,
            Phase::Deliver,
            product,
        ));
        return Some(deliver(state, slot, v));
    }
    let at = owned_furnaces(state, id)
        .filter(|at| !failed(v, *at))
        .find(|at| accepts_batch(state, *at, recipe))?;
    let stock = storage(state, slot, v);
    let furnace = &state.block_entities[&(at[0], at[1], at[2])];
    let needs_fuel =
        !furnace.furnace.as_ref().expect("furnace").is_lit() && furnace.slots[FUEL].is_empty();
    let input_budget = if product == Product::Charcoal {
        Some(fuel_budget(state, id, product, std::iter::empty())?)
    } else {
        if needs_fuel && !may_fuel(state, id, product, &stock, 0) {
            return None;
        }
        None
    };
    let charcoal_heat = input_budget.as_ref().map(|_| {
        let furnace = &state.block_entities[&(at[0], at[1], at[2])];
        let fuel = &furnace.slots[FUEL];
        // Current fire is spendable only when already in loading range.
        // Queued fuel stays put while an empty furnace waits for its input.
        let lit = if mining::near(state, slot, pos(at), 2.5) {
            let progress = furnace.furnace.as_ref().expect("owned furnace");
            (progress.lit_remaining.max(0) as u32).saturating_sub(1)
        } else {
            0
        };
        let ticks = lit + fuel_ticks(state, fuel).saturating_mul(fuel.count.max(0) as u32);
        (ticks, (!fuel.is_empty()).then_some(fuel))
    });
    for (image, (source_at, before)) in stock.iter().enumerate() {
        if let Some((index, free)) = source(state, before, true, |_, s| {
            s.item_model.is_none()
                && accepts_input(state, s.item_id)
                && input_budget
                    .as_ref()
                    .is_none_or(|budget| budget.units(s.item_id) > 0)
        }) {
            let raw = before.slots[index].item_id;
            let prior = count(v, raw);
            let prior_slots = carry_counts(v);
            let mut amount = missing.min(free);
            if let Some(budget) = input_budget.as_ref() {
                amount = amount
                    .min(budget.units(raw))
                    .min(before.slots[index].count as u32);
                let (heat, compatible) = charcoal_heat.expect("charcoal fuel budget");
                let minimum = product
                    .recipe(&state.registry, Some(raw))?
                    .cook_ticks
                    .saturating_sub(heat);
                let can_finish = |amount| {
                    minimum == 0
                        || fuel_source(
                            state,
                            &stock,
                            budget,
                            compatible,
                            0,
                            Some((image, raw, amount)),
                            minimum,
                        )
                        .is_some()
                };
                if !can_finish(amount) {
                    // Try fewer logs so some same-species fuel remains.
                    if amount <= 1 || !can_finish(1) {
                        continue;
                    }
                    amount = 1;
                }
            }
            if mining::near(state, slot, pos(*source_at), 2.5) {
                let (demand, committed) = cache::for_debit(state, v, product, recipe.output);
                amount = amount.min(demand.saturating_sub(committed));
                if amount == 0 {
                    return None;
                }
            }
            let before = stock.into_iter().nth(image).expect("selected source").1;
            let target = take(state, slot, v, before, index, amount);
            if count(v, raw) > prior {
                let mut task = Task::new(at, Phase::Load, product);
                task.record_taken(prior_slots, &v.inventory, true);
                v.smelting = Some(task);
                cache::taken_raw(state, id, product, count(v, raw) - prior);
            }
            return Some(target);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn charcoal_review_custom_carrier_is_not_a_torch_commitment() {
        use mc_data::item_components::{CustomItemDefinition, ItemFacts};
        let (mut state, worker, _) = super::super::smelting_tests::setup();
        let mut registry = (*state.registry).clone();
        let custom = mc_data::Identifier::parse("test:charcoal_carrier").unwrap();
        registry.item_facts = registry
            .item_facts
            .clone()
            .with_custom_items(
                [CustomItemDefinition {
                    id: custom.clone(),
                    carrier: mc_data::Identifier::parse("charcoal").unwrap(),
                    name: "Charcoal carrier".into(),
                    crafting_ingredient: None,
                    facts: ItemFacts {
                        max_stack_size: Some(64),
                        ..Default::default()
                    },
                }],
                &registry.items,
            )
            .unwrap();
        state.registry = std::sync::Arc::new(registry);
        let recipe = Product::Charcoal.recipe(&state.registry, None).unwrap();
        let mut carrier = ItemStack::new(recipe.output, 1);
        carrier.item_model = Some(custom.into());
        assert!(
            state
                .registry
                .item_facts
                .custom_for_stack(&carrier, &state.registry.items)
                .is_some()
        );
        let slot = state.entities.slot_of(worker).unwrap();
        let mut worker = state.entities.row_mut(slot).villager.take().unwrap();
        worker.inventory[0] = Some(carrier.clone());
        let furnace = super::super::smelting_tests::FURNACE;
        state.block_entities.get_mut(&furnace).unwrap().slots[OUTPUT] = carrier;
        assert_eq!(
            committed(&state, &worker, Product::Charcoal, recipe),
            0,
            "registered charcoal carriers in hand and furnace output cannot fund torch crafting"
        );
    }
}
