// Keep the historical test namespace used by ledger regression references.
pub(crate) use mc_item_perf::{Part, enabled, finish, start, take_for_test as take};

#[cfg(test)]
#[path = "item_perf_tests.rs"]
mod tests;
