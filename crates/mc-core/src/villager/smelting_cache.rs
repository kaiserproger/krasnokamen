//! Planning follows construction cadence; physical promises refresh each tick.
use super::{Product, SmeltingRecipe, VillagerState, committed, discover_owned_furnaces};
use crate::settlements::{SettlementId, construction};
use crate::tick::TickState;
use std::collections::BTreeMap;

#[derive(Default)]
pub(crate) struct Cache {
    tick: Option<u64>,
    towns: BTreeMap<SettlementId, Slice>,
    /// Raw material a settlement's tender placed into an owned furnace and has
    /// not recovered. Derived, never persisted: a restart cannot return what it
    /// cannot prove the town placed, so no dupe path exists.
    pub(crate) batches: BTreeMap<[i32; 3], Batch>,
    #[cfg(test)]
    pub(crate) snapshots: usize,
    #[cfg(test)]
    pub(crate) demand_scans: usize,
}

/// One settlement-placed furnace batch. `count` never exceeds what the furnace
/// still holds; cooking consumes it first because the town placed it first.
#[derive(Clone, Copy)]
pub(crate) struct Batch {
    pub(crate) settlement: SettlementId,
    pub(crate) product: Product,
    pub(crate) raw: u32,
    pub(crate) count: u32,
}

#[derive(Default)]
pub(super) struct Slice {
    tick: Option<u64>,
    planned_at: Option<u64>,
    pub(super) furnaces: Vec<[i32; 3]>,
    revision: u64,
    building_count: usize,
    container_count: usize,
    recipe_index: Option<std::sync::Arc<crate::settlements::construction_crafting::Index>>,
    products: [Budget; Product::TENDED.len()],
    unreadable_fuel_bill_at: Option<u64>,
}

#[derive(Clone, Copy, Default)]
struct Budget {
    tick: Option<u64>,
    demand_tick: Option<u64>,
    demand: u32,
    committed: u32,
}

pub(super) fn current(state: &TickState, id: SettlementId) -> Option<&Slice> {
    state.smelting_cache.towns.get(&id).filter(|slice| {
        slice.planned_at.is_some_and(|at| {
            state
                .tick
                .checked_sub(at)
                .is_some_and(|age| age < construction::PLAN_CADENCE)
        }) && state.settlements.get(id).is_some_and(|record| {
            record.revision == slice.revision && record.buildings.len() == slice.building_count
        }) && state.block_entities.len() == slice.container_count
            && slice.recipe_index.as_ref().is_some_and(|index| {
                std::sync::Arc::ptr_eq(index, &state.registry.construction_crafting)
            })
    })
}

pub(super) fn prepare(state: &mut TickState, id: SettlementId) {
    if current(state, id).is_some_and(|slice| slice.tick == Some(state.tick)) {
        return;
    }
    if state.smelting_cache.tick != Some(state.tick) {
        state.smelting_cache.tick = Some(state.tick);
        // Keep reusable vectors for live towns, not an ever-growing history of
        // deleted settlements. Each dimension owns its own TickState/cache.
        state
            .smelting_cache
            .towns
            .retain(|id, _| state.settlements.get(*id).is_some());
    }
    let refresh_plan = current(state, id).is_none();
    if refresh_plan {
        let mut furnaces =
            std::mem::take(&mut state.smelting_cache.towns.entry(id).or_default().furnaces);
        furnaces.clear();
        furnaces.extend(discover_owned_furnaces(state, id));
        let slice = state.smelting_cache.towns.get_mut(&id).expect("town slice");
        slice.furnaces = furnaces;
        slice.planned_at = Some(state.tick);
        slice.products = Default::default();
        slice.recipe_index = Some(std::sync::Arc::clone(&state.registry.construction_crafting));
        slice.revision = state.settlements.get(id).expect("bound town").revision;
        // Structural changes invalidate discovery; stack transfers do not.
        slice.building_count = state
            .settlements
            .get(id)
            .expect("bound town")
            .buildings
            .len();
        slice.container_count = state.block_entities.len();
    }
    let slice = state.smelting_cache.towns.get_mut(&id).expect("town slice");
    slice.tick = Some(state.tick);
    #[cfg(test)]
    {
        state.smelting_cache.snapshots += 1;
    }
}

pub(super) fn warn_unreadable_fuel_bill(state: &mut TickState, id: SettlementId) {
    let tick = state.tick;
    let slice = state
        .smelting_cache
        .towns
        .get_mut(&id)
        .expect("prepared town slice");
    if slice
        .unreadable_fuel_bill_at
        .is_none_or(|last| tick.saturating_sub(last) >= 1200)
    {
        slice.unreadable_fuel_bill_at = Some(tick);
        tracing::warn!(
            settlement = id.0,
            "furnace fuel reservation: active bill unreadable; iron uses ordinary storage reservations, stone and charcoal wait"
        );
    }
}

pub(super) fn budget(
    state: &mut TickState,
    v: &VillagerState,
    product: Product,
    recipe: SmeltingRecipe,
) -> (u32, u32) {
    let id = v.settlement.expect("bound worker");
    let slice = current(state, id).expect("prepared town slice");
    if slice.furnaces.is_empty() {
        return (0, 0);
    }
    let budget = slice.products[product as usize];
    if budget.tick == Some(state.tick) {
        return (budget.demand, budget.committed);
    }
    // Publish ownership before planning so availability reuses the same list.
    if budget.demand_tick.is_none() {
        refresh_demand(state, v, product, recipe.output);
    }
    let demand = state.smelting_cache.towns[&id].products[product as usize].demand;
    let promised = if demand == 0 {
        0
    } else {
        committed(state, v, product, recipe)
    };
    let tick = state.tick;
    let budget = budget_mut(state, id, product).expect("prepared product budget");
    budget.tick = Some(tick);
    budget.committed = promised;
    (demand, promised)
}

fn budget_mut(state: &mut TickState, id: SettlementId, product: Product) -> Option<&mut Budget> {
    state
        .smelting_cache
        .towns
        .get_mut(&id)?
        .products
        .get_mut(product as usize)
}

fn refresh_demand(state: &mut TickState, v: &VillagerState, product: Product, output: u32) {
    let id = v.settlement.expect("bound worker");
    if state.smelting_cache.towns[&id].products[product as usize].demand_tick == Some(state.tick) {
        return;
    }
    let demand = match product {
        Product::Iron => construction::iron_demand(state, id, Some(v)),
        Product::Charcoal => construction::charcoal_demand(state, id),
        Product::Stone => construction::stone_demand(state, id, output).unwrap_or_else(|| {
            warn_unreadable_fuel_bill(state, id);
            0
        }),
        Product::Collection => unreachable!("collection has no production budget"),
    };
    let tick = state.tick;
    let budget = budget_mut(state, id, product).expect("prepared product budget");
    budget.demand = demand;
    budget.demand_tick = Some(tick);
    #[cfg(test)]
    if product == Product::Iron {
        state.smelting_cache.demand_scans += 1;
    }
}

/// Revalidate the target before a real debit, not during every idle/navigation
/// decision. Withdrawals must not use a stale planning-cadence target.
pub(super) fn for_debit(
    state: &mut TickState,
    v: &VillagerState,
    product: Product,
    output: u32,
) -> (u32, u32) {
    refresh_demand(state, v, product, output);
    let budget = &state.smelting_cache.towns[&v.settlement.expect("bound worker")].products
        [product as usize];
    (budget.demand, budget.committed)
}

/// A successful input withdrawal commits it immediately, so a later worker
/// in this same tick cannot overbook the product's budget.
pub(super) fn taken_raw(state: &mut TickState, id: SettlementId, product: Product, amount: u32) {
    let tick = state.tick;
    if let Some(budget) = budget_mut(state, id, product)
        && budget.tick == Some(tick)
    {
        budget.committed = budget.committed.saturating_add(amount);
    }
}

/// Returning input to storage releases its promise. Output transfers between
/// counted endpoints do not change the committed sum.
pub(super) fn returned_raw(state: &mut TickState, id: SettlementId, product: Product, amount: u32) {
    let tick = state.tick;
    if let Some(budget) = budget_mut(state, id, product)
        && budget.tick == Some(tick)
    {
        budget.committed = budget.committed.saturating_sub(amount);
    }
}
