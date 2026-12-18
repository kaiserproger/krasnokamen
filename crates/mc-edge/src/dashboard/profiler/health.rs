//! The operator view shares the existing tick window and host observations.
//! Do not copy the player list or the load ring into a profile.

use super::super::{DashboardState, HostSample, latency};
use serde::Serialize;

#[derive(Serialize)]
pub(super) struct Health {
    pub(super) tps: f64,
    mspt: f64,
    pub(super) mspt_p95: f64,
    mspt_p99: f64,
    tick: u64,
    players: usize,
    chunks: usize,
    entities: usize,
    rss_bytes: Option<u64>,
    cgroup_cpu_percent: Option<f64>,
    skipped_ticks: u64,
    input_drops: u64,
}

impl Health {
    pub(super) fn read(state: &DashboardState) -> Self {
        let (rss_bytes, cgroup_cpu_percent) =
            state.load_metrics.lock().ok().map_or((None, None), |ring| {
                let mut hosts = ring.host_samples.iter().rev().map(|(_, host)| *host);
                let latest = hosts.next();
                let cpu = hosts
                    .next()
                    .zip(latest)
                    .and_then(|(a, b)| cpu_percent(a, b));
                (latest.and_then(|s| s.process_rss_bytes), cpu)
            });
        let input_drops = state.input_source.get().map_or(0, |source| source());
        let inner = state.inner.lock();
        let tick = latency::summarize(&inner.tick_us, inner.simulation_tick);
        Self {
            tps: latency::tps_of(&inner.arrivals),
            mspt: tick.p50_us as f64 / 1000.,
            mspt_p95: tick.p95_us as f64 / 1000.,
            mspt_p99: tick.p99_us as f64 / 1000.,
            tick: inner.simulation_tick,
            players: inner.players.count,
            chunks: inner.chunks.loaded_total,
            entities: inner.entities.total,
            rss_bytes,
            cgroup_cpu_percent,
            skipped_ticks: inner.pump_skipped_ticks,
            input_drops,
        }
    }
}

// One logical CPU = 100%. The cgroup includes descendants; unlike TPS, this
// is the last host interval. A counter reset or unusable clock is not idle.
fn cpu_percent(a: HostSample, b: HostSample) -> Option<f64> {
    let elapsed = b.sampled_unix_ns.checked_sub(a.sampled_unix_ns)?;
    let used = b
        .cgroup_cpu_usage_usec?
        .checked_sub(a.cgroup_cpu_usage_usec?)?;
    (a.sampled_unix_ns != 0 && elapsed > 0).then(|| used as f64 * 100_000. / elapsed as f64)
}
