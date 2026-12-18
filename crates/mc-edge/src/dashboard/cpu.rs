//! Process CPU samples, owned by the dashboard's dedicated profiling thread.
//! The server reserves SIGPROF and ITIMER_PROF for this single capture: pprof
//! disarms the timer on drop and leaves SIGPROF ignored, not restored.

use serde::Serialize;
use std::sync::Arc;

// Reserve the rest of the 8 MiB envelope and the viewer's combined 100,000
// nodes / 4,096 threads for metadata and 2,048 wall paths of depth <= 12.
pub(super) const CPU_BYTES: usize = 4 * 1024 * 1024;
pub(super) const CPU_FRAMES: usize = 100_000 - 2048 * 13;
pub(super) const CPU_THREADS: usize = 4096 - 1;

#[derive(Debug, Serialize)]
pub(super) struct CpuReport {
    unit: &'static str,
    encoding: &'static str,
    threads: Vec<Arc<str>>,
    frames: Vec<Arc<str>>,
    rows: Vec<Row>,
    notes: Vec<&'static str>,
    frequency_hz: u32,
    /// Sum of emitted weights, including both (possibly overlapping) subsets below.
    samples: u64,
    missing_frames: u64,
    excluded: u64,
    excluded_budget: u64,
    excluded_frames: u64,
    excluded_threads: u64,
    excluded_bytes: u64,
    excluded_resolution: u64,
    /// Emitted weight at the native capture depth cap or beyond the expanded frame cap.
    depth_limited: u64,
    /// Emitted weight with one or more shortened frame labels; may overlap depth_limited.
    shortened_labels: u64,
    lost: Option<u64>,
}

#[derive(Debug, Serialize)]
struct Row {
    thread: u32,
    stack: Vec<u32>,
    weight: u64,
    calls: u64,
}

#[cfg(all(target_os = "linux", target_arch = "x86_64", target_env = "gnu"))]
mod linux;

#[cfg(all(target_os = "linux", target_arch = "x86_64", target_env = "gnu"))]
pub(super) struct CpuCapture {
    guard: Option<pprof::ProfilerGuard<'static>>,
    history: linux::History,
    // On cancellation Rust drops the guard first, then the symbol mappings.
    _symbols: linux::SymbolCache,
}

#[cfg(all(target_os = "linux", target_arch = "x86_64", target_env = "gnu"))]
impl CpuCapture {
    pub(super) fn start() -> Result<Self, String> {
        // Use the stock DWARF unwinder. Optimized Rust, including std, need
        // not preserve frame pointers; pprof 0.15's framehop backend lazily
        // maps modules inside its first signal handler. Avoid interrupting
        // the allocator, loader, unwinder and vDSO with the native unwinder.
        let symbols = linux::SymbolCache;
        Ok(Self {
            guard: Some(Self::arm()?),
            history: linux::History::default(),
            _symbols: symbols,
        })
    }

    fn arm() -> Result<pprof::ProfilerGuard<'static>, String> {
        pprof::ProfilerGuardBuilder::default()
            .frequency(linux::FREQUENCY_HZ as i32)
            .blocklist(&["libc", "libgcc", "pthread", "vdso", "ld-linux", "libunwind"])
            .build()
            .map_err(|e| linux::error("start CPU sampling", e))
    }

    pub(super) fn snapshot(&mut self, gap_us: &mut u64) -> Result<CpuReport, String> {
        // A normal snapshot is cumulative. Keep the timer running, even
        // during symbol resolution and compression. pprof's native collector
        // spills evictions to a tempfile and has a signed sample counter.
        // Seal it under pressure, never once per UI request or by elapsed time.
        let before = std::time::Instant::now();
        let guard = self.guard.take().ok_or("CPU sampler stopped")?;
        let raw = guard
            .report()
            .build_unresolved()
            .map_err(|e| linux::error("read CPU samples", e))?;
        let rotate = raw.data.len() >= 4096 || raw.data.values().sum::<isize>() >= 16_384;
        if rotate {
            drop(guard);
            self.guard = Some(Self::arm()?);
            // Conservative upper bound: includes the final collector read.
            *gap_us += before.elapsed().as_micros().max(1) as u64;
        } else {
            self.guard = Some(guard);
        }
        self.history.report(raw, rotate)
    }

    pub(super) fn finish(mut self) -> Result<CpuReport, String> {
        let guard = self.guard.take().ok_or("CPU sampler stopped")?;
        let raw = guard.report().build_unresolved();
        drop(guard);
        self.history
            .report(raw.map_err(|e| linux::error("read CPU samples", e))?, false)
    }
}

#[cfg(not(all(target_os = "linux", target_arch = "x86_64", target_env = "gnu")))]
pub(super) enum CpuCapture {}

#[cfg(not(all(target_os = "linux", target_arch = "x86_64", target_env = "gnu")))]
impl CpuCapture {
    pub(super) fn start() -> Result<Self, String> {
        Err("CPU sampling requires Linux x86_64 GNU".into())
    }

    pub(super) fn snapshot(&mut self, _: &mut u64) -> Result<CpuReport, String> {
        match *self {}
    }

    pub(super) fn finish(self) -> Result<CpuReport, String> {
        match self {}
    }
}
