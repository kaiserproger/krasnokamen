//! Test-only counters proving the per-column decoration path avoids repeated
//! biome classification and idle surface reads without removing real height
//! reads.

use std::cell::Cell;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct DecorationDiagnostics {
    pub(crate) biome_dispatches: u64,
    pub(crate) column_surface_reads: u64,
    pub(crate) tree_site_checks: u64,
    pub(crate) tree_height_calls: u64,
}

impl DecorationDiagnostics {
    const ZERO: Self = Self {
        biome_dispatches: 0,
        column_surface_reads: 0,
        tree_site_checks: 0,
        tree_height_calls: 0,
    };
}

thread_local! {
    static COUNTERS: Cell<DecorationDiagnostics> =
        const { Cell::new(DecorationDiagnostics::ZERO) };
}

pub(crate) fn reset() {
    COUNTERS.with(|counters| counters.set(DecorationDiagnostics::ZERO));
}

pub(crate) fn snapshot() -> DecorationDiagnostics {
    COUNTERS.with(Cell::get)
}

fn update(change: impl FnOnce(&mut DecorationDiagnostics)) {
    COUNTERS.with(|counters| {
        let mut current = counters.get();
        change(&mut current);
        counters.set(current);
    });
}

pub(super) fn count_biome_dispatch() {
    update(|counters| counters.biome_dispatches += 1);
}

pub(super) fn count_column_surface_read() {
    update(|counters| counters.column_surface_reads += 1);
}

pub(super) fn count_tree_site_check() {
    update(|counters| counters.tree_site_checks += 1);
}

pub(super) fn count_tree_height_call() {
    update(|counters| counters.tree_height_calls += 1);
}
