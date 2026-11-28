//! Settlement furnace supply: the stone units an active construction bill
//! still needs and the fuel its reservation leaves. The smelting worker reads
//! these through the construction module's re-exports; the bodies live here so
//! `construction.rs` keeps its code-health size ceiling.
use crate::plugin_structures::settlement_builds as executor;
use crate::settlements::SettlementId;
use crate::settlements::inventory;
use crate::tick::TickState;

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
    carried_fuel: impl Iterator<Item = (u32, u32)>,
) -> Option<std::collections::BTreeMap<u32, u64>> {
    let bill = super::joint_active_bill(state, id)?;
    let mut stock = free_build_stock(state, id);
    for (item, count) in carried_fuel {
        *stock.entry(item).or_default() += u64::from(count);
    }
    state
        .registry
        .construction_crafting
        .reserve_fuel_inputs(&bill, &mut stock);
    Some(stock)
}
