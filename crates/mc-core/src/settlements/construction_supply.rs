//! Construction demand and the shared reservation for tended furnaces.
use super::{BuildingKind, access, catalog, needed_kinds};
use crate::plugin_structures::settlement_builds as executor;
use crate::registry::Product;
use crate::settlements::SettlementId;
use crate::settlements::inventory;
use crate::tick::TickState;
use mc_data::recipes::{CookingKind, furnace_fuel_ticks};

fn units(bill: &[(u32, u32)], item: u32) -> u32 {
    bill.iter()
        .find(|&&(id, _)| id == item)
        .map_or(0, |&(_, count)| count)
}

/// A House cannot declare an active bill until it is funded, so its lamps
/// need a prospective supply target. An owner order still owns that lane.
fn house_torches(state: &TickState, id: SettlementId, torch: u32) -> u32 {
    let Some(record) = state.settlements.get(id) else {
        return 0;
    };
    if access::head_order(record).is_some()
        || !needed_kinds(record, state.settlements.member_count(id))
            .any(|kind| kind == BuildingKind::House)
        || access::projects(record).any(|project| {
            super::blueprints::get(&state.registry, &project.blueprint)
                .is_some_and(|blueprint| blueprint.kind == BuildingKind::House)
        })
    {
        return 0;
    }
    catalog(state, record)
        .find(|blueprint| blueprint.kind == BuildingKind::House)
        .and_then(|blueprint| blueprint.level(1))
        .map_or(0, |level| units(&level.materials, torch))
}

/// Target before subtracting charcoal in storage, carry and the furnace.
/// Existing torches and coal count first; this is not a standing fuel quota.
pub(crate) fn charcoal_demand(state: &TickState, id: SettlementId) -> u32 {
    let Some(fuel) = state.registry.construction_crafting.torch_fuel else {
        return 0;
    };
    let Some(bill) = super::joint_active_bill(state, id) else {
        return 0;
    };
    let torches = units(&bill, fuel.torch).max(house_torches(state, id, fuel.torch));
    if torches == 0 {
        return 0;
    }
    let stock = free_build_stock(state, id);
    let banked = |item| u32::try_from(stock.get(&item).copied().unwrap_or(0)).unwrap_or(u32::MAX);
    torches
        .saturating_sub(banked(fuel.torch))
        .div_ceil(fuel.yield_count)
        .saturating_sub(banked(fuel.coal).saturating_sub(units(&bill, fuel.coal)))
        .saturating_add(units(&bill, fuel.charcoal))
}

/// Stone units for active work only, before subtracting banked stone and
/// furnace/carry commitments. A builder's own carry is netted in its bill;
/// stocked derivatives cover their own cells before grid inputs are counted.
pub(crate) fn stone_demand(state: &TickState, id: SettlementId, stone: u32) -> Option<u32> {
    let bill = super::joint_active_bill(state, id)?;
    if bill.is_empty() {
        return Some(0);
    }
    Some(
        state
            .registry
            .construction_crafting
            .stone_demand(stone, &bill, || free_build_stock(state, id)),
    )
}

fn free_build_stock(state: &TickState, id: SettlementId) -> std::collections::BTreeMap<u32, u64> {
    let mut stock = std::collections::BTreeMap::new();
    for image in executor::source_images(state, id) {
        // The smelter only moves plain stacks, so the pool it may not spend
        // past the bill must count the same identity; merging modelled stacks
        // by base item id invents surplus fuel that crafting would keep.
        for (item, count) in inventory::unreserved_plain_stock(state, &image) {
            *stock.entry(item).or_insert(0) += count;
        }
    }
    stock
}

/// Stock beyond the active bill, with the acting tender's fetched fuel
/// included so a project change can reclaim it before furnace insertion.
pub(crate) fn furnace_fuel_surplus(
    state: &TickState,
    id: SettlementId,
    product: Product,
    carried_fuel: impl Iterator<Item = (u32, u32)>,
) -> Option<std::collections::BTreeMap<u32, u64>> {
    let mut bill = super::joint_active_bill(state, id)?;
    let mut stock = free_build_stock(state, id);
    let mut masonry_burn = if product == Product::Charcoal && !bill.is_empty() {
        Product::Stone
            .recipe(&state.registry, None)
            .map_or(0, |stone| {
                let demand =
                    state
                        .registry
                        .construction_crafting
                        .stone_demand(stone.output, &bill, || &stock);
                let banked = stock.get(&stone.output).copied().unwrap_or(0);
                u64::from(demand).saturating_sub(banked) * u64::from(stone.cook_ticks)
            })
    } else {
        0
    };
    if let Some(fuel) = state.registry.construction_crafting.torch_fuel {
        let need = house_torches(state, id, fuel.torch);
        if let Some((_, active)) = bill.iter_mut().find(|(item, _)| *item == fuel.torch) {
            *active = (*active).max(need);
        } else if need > 0 {
            bill.push((fuel.torch, need));
        }
    }
    for (item, count) in carried_fuel {
        *stock.entry(item).or_default() += u64::from(count);
    }
    state
        .registry
        .construction_crafting
        .reserve_fuel_inputs(&bill, &mut stock);
    // Charcoal spends the same stock twice, as input and as fuel. Keep enough
    // whole fuel items in the bank for active masonry before either debit.
    // Do not credit heat already burning: it decays while the tender walks.
    for (&item, units) in &mut stock {
        if masonry_burn == 0 {
            break;
        }
        if *units == 0 {
            continue;
        }
        let Some(ticks) = furnace_fuel_ticks(&state.registry.tags, CookingKind::Furnace, item)
            .filter(|&ticks| ticks > 0)
        else {
            continue;
        };
        let ticks = ticks as u64;
        let reserved = (*units).min(masonry_burn.div_ceil(ticks));
        *units -= reserved;
        masonry_burn = masonry_burn.saturating_sub(reserved * ticks);
    }
    Some(stock)
}
