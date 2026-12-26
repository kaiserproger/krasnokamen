//! One operator capture per dashboard. Sampling, symbol resolution and encoding
//! stay off the runtime workers and off the simulation thread.

use super::{DashboardState, cpu::CpuCapture, latency::unix_ns};
use mc_core::profiling::WallCapture;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::{Arc, Weak, mpsc};
use std::time::{Duration, Instant};

pub(crate) mod archive;
mod health;
mod routes;
#[cfg(all(test, target_os = "linux", target_arch = "x86_64", target_env = "gnu"))]
pub(super) mod tests;
use health::Health;
pub(super) use routes::serve;
const CHECKPOINT: Duration = Duration::from_secs(30);

pub(super) struct Profiler {
    token: String,
    archive: ArchiveStore,
    session: Mutex<Session>,
}

enum ArchiveStore {
    Ready(archive::Archive),
    Unavailable(String),
}

impl ArchiveStore {
    fn save(&self, started_unix_ms: u64, elapsed_ms: u64, json: &[u8]) -> Result<(), String> {
        match self {
            Self::Ready(archive) => archive.save(started_unix_ms, elapsed_ms, json),
            Self::Unavailable(error) => Err(error.clone()),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Serialize)]
#[serde(rename_all = "lowercase")]
enum Phase {
    #[default]
    Idle,
    Starting,
    Recording,
    Stopping,
    Ready,
    Failed,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
struct Options {
    seconds: Option<u64>,
    min_tick_ms: u64,
}

impl Options {
    fn parse(seconds: Option<&str>, minimum: Option<&str>) -> Result<Self, Failure> {
        let seconds = seconds
            .map(|value| {
                value
                    .parse()
                    .ok()
                    .filter(|s| (1..=60).contains(s))
                    .ok_or(Failure::Invalid(
                        "seconds must be 1..60 or omitted for manual stop",
                    ))
            })
            .transpose()?;
        let min_tick_ms = minimum
            .unwrap_or("0")
            .parse::<u64>()
            .ok()
            .filter(|n| *n <= 60_000)
            .ok_or(Failure::Invalid("min_tick_ms must be 0..60000"))?;
        Ok(Self {
            seconds,
            min_tick_ms,
        })
    }
}

#[derive(Default)]
struct Session {
    id: u64,
    state: Phase,
    options: Options,
    started: Option<Instant>,
    elapsed_ms: u64,
    stop: Option<mpsc::SyncSender<()>>,
    report: Option<bytes::Bytes>,
    report_ms: Option<u64>,
    saved: u64,
    archive_error: Option<String>,
    error: Option<String>,
}

impl Session {
    // Called once at dashboard construction, before accepting connections.
    fn restore(archive: &archive::Archive) -> Result<Self, String> {
        let Some((saved, bytes)) = archive.latest()? else {
            return Ok(Self::default());
        };
        Ok(Self {
            id: saved.id,
            state: Phase::Ready,
            options: saved.options,
            elapsed_ms: saved.elapsed_ms,
            report: Some(bytes),
            report_ms: Some(saved.elapsed_ms),
            saved: saved.saved,
            error: (!saved.complete)
                .then(|| "Recovered the last checkpoint; recording was interrupted.".into()),
            ..Self::default()
        })
    }
}

#[derive(Serialize)]
struct Status {
    id: u64,
    state: Phase,
    #[serde(flatten)]
    options: Options,
    elapsed_ms: u64,
    report_ms: Option<u64>,
    saved: u64,
    archive_error: Option<String>,
    error: Option<String>,
    health: Health,
}

enum Action {
    Start(Options),
    Stop,
    Status,
}

enum Failure {
    Invalid(&'static str),
    Conflict(&'static str),
    Unavailable(String),
}

impl Failure {
    fn message(&self) -> &str {
        match self {
            Self::Invalid(text) | Self::Conflict(text) => text,
            Self::Unavailable(message) => message,
        }
    }
}

impl DashboardState {
    pub(crate) fn enable_profiler(&mut self, token: &str, root: PathBuf) {
        if token.is_empty()
            || !token.bytes().all(|c| c.is_ascii_graphic())
            || self
                .metrics_bearer_token
                .get()
                .is_some_and(|scrape| scrape == token)
        {
            tracing::warn!(
                "profiler disabled: use a separate, nonempty dashboard.profiler_token with printable ASCII and no whitespace"
            );
            return;
        }
        let (archive, session) = match archive::Archive::open(&root, true) {
            Ok(Some(archive)) => {
                let session = Session::restore(&archive).unwrap_or_else(|error| {
                    tracing::error!(%error, "could not restore operator profile");
                    Session {
                        archive_error: Some(error),
                        ..Session::default()
                    }
                });
                (ArchiveStore::Ready(archive), session)
            }
            Ok(None) => {
                let error = "profile archive unavailable".to_owned();
                tracing::error!(%error, "could not restore operator profile");
                (
                    ArchiveStore::Unavailable(error.clone()),
                    Session {
                        archive_error: Some(error),
                        ..Session::default()
                    },
                )
            }
            Err(error) => {
                tracing::error!(%error, "could not restore operator profile");
                (
                    ArchiveStore::Unavailable(error.clone()),
                    Session {
                        archive_error: Some(error),
                        ..Session::default()
                    },
                )
            }
        };
        self.profiler = Some(Profiler {
            token: token.into(),
            archive,
            session: Mutex::new(session),
        });
    }

    /// Console and in-game controls share the HTTP session. Never put a
    /// credential, stack or a player's identity in command feedback.
    pub(crate) fn profiler_command(self: &Arc<Self>, args: &[&str]) -> String {
        let Some(profiler) = &self.profiler else {
            return "Profiler disabled: enable the loopback dashboard and set dashboard.profiler_token".into();
        };
        let request = match args {
            [] | ["status"] => Ok(Action::Status),
            ["start", tail @ ..] if tail.len() <= 2 => {
                Options::parse(tail.first().copied(), tail.get(1).copied()).map(Action::Start)
            }
            ["stop"] => Ok(Action::Stop),
            _ => Err(Failure::Invalid(
                "Usage: /tps profiler start [seconds] [min_tick_ms] | status | stop",
            )),
        };
        match request.and_then(|action| profiler.control(self, action)) {
            Ok(s) => format!(
                "Profiler #{} {:?} ({} ms); TPS {:.2}, p95 {:.2} ms. Dashboard: /profiler; saved {}{}",
                s.id,
                s.state,
                s.elapsed_ms,
                s.health.tps,
                s.health.mspt_p95,
                s.saved,
                s.error
                    .or(s.archive_error)
                    .map(|e| format!("; {e}"))
                    .unwrap_or_default()
            ),
            Err(e) => e.message().to_owned(),
        }
    }
}

impl Profiler {
    fn control(&self, dashboard: &Arc<DashboardState>, action: Action) -> Result<Status, Failure> {
        let health = Health::read(dashboard);
        let mut session = self.session.lock();
        match action {
            Action::Status => {}
            Action::Start(options) => {
                if matches!(
                    session.state,
                    Phase::Starting | Phase::Recording | Phase::Stopping
                ) {
                    return Err(Failure::Conflict("profile already running or finalizing"));
                }
                let (stop, receiver) = mpsc::sync_channel(1);
                let id = session
                    .id
                    .checked_add(1)
                    .ok_or_else(|| Failure::Unavailable("profile id exhausted".into()))?;
                let weak = Arc::downgrade(dashboard);
                // The new owner takes this same lock before publishing anything.
                std::thread::Builder::new()
                    .name("profile-capture".into())
                    .spawn(move || capture(weak, receiver, options, id))
                    .map_err(|e| Failure::Unavailable(format!("start profiler thread: {e}")))?;
                *session = Session {
                    id,
                    state: Phase::Starting,
                    options,
                    stop: Some(stop),
                    ..Session::default()
                };
            }
            Action::Stop => {
                let stop = session
                    .stop
                    .take()
                    .ok_or(Failure::Conflict("no running profile"))?;
                session.state = Phase::Stopping;
                let _ = stop.try_send(());
            }
        }
        Ok(Status {
            id: session.id,
            state: session.state,
            options: session.options,
            elapsed_ms: session
                .started
                .map_or(session.elapsed_ms, |t| t.elapsed().as_millis() as u64),
            report_ms: session.report_ms,
            saved: session.saved,
            archive_error: session.archive_error.clone(),
            error: session.error.clone(),
            health,
        })
    }
}

// A dropped capture thread must not leave the operator stuck in Starting
// or Stopping. Never change a newer capture that already owns this dashboard.
struct CaptureOwner(Weak<DashboardState>, u64);

impl Drop for CaptureOwner {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            return;
        }
        if let Some(owner) = self.0.upgrade() {
            let mut session = owner.profiler.as_ref().unwrap().session.lock();
            if session.id == self.1 {
                session.state = Phase::Failed;
                session.stop = None;
                session.elapsed_ms = session
                    .started
                    .take()
                    .map_or(session.elapsed_ms, |t| t.elapsed().as_millis() as u64);
                session.error = Some("profiler thread aborted during capture".into());
            }
        }
    }
}

fn capture(owner: Weak<DashboardState>, stop: mpsc::Receiver<()>, options: Options, id: u64) {
    let _capture = CaptureOwner(owner.clone(), id);
    let cpu = CpuCapture::start();
    let wall = WallCapture::start(options.min_tick_ms * 1000);
    let started_unix_ms = unix_ns() / 1_000_000;
    let start = Instant::now();
    {
        let Some(dashboard) = owner.upgrade() else {
            return;
        };
        let mut session = dashboard.profiler.as_ref().unwrap().session.lock();
        if let (Err(c), Err(w)) = (&cpu, &wall) {
            session.state = Phase::Failed;
            session.error = Some(format!("CPU: {c}; tick scopes: {w}"));
            session.stop = None;
            return;
        }
        // A stop requested during sampler startup is already in the channel.
        if session.stop.is_some() {
            session.state = Phase::Recording;
        }
        session.started = Some(start);
    }
    let mut samplers = Some((wall, cpu));
    let mut gap_us = 0;
    let mut saved = 0;
    // Short, explicit timers need no intermediate report. A manual session
    // is never assigned a deadline. Snapshotting leaves both clocks active.
    let mut next = start + options.seconds.map_or(CHECKPOINT, Duration::from_secs);
    loop {
        let complete = match stop.recv_timeout(next.saturating_duration_since(Instant::now())) {
            Ok(()) => true,
            Err(mpsc::RecvTimeoutError::Disconnected) => return,
            Err(mpsc::RecvTimeoutError::Timeout) => options.seconds.is_some(),
        };
        let elapsed_ms = start.elapsed().as_millis() as u64;
        let Some(dashboard) = owner.upgrade() else {
            return;
        };
        let profiler = dashboard.profiler.as_ref().unwrap();
        if complete {
            let mut session = profiler.session.lock();
            session.stop = None;
            session.state = Phase::Stopping;
            session.started = None;
            session.elapsed_ms = elapsed_ms;
        }
        let (wall_report, cpu_report) = if complete {
            let (wall, cpu) = samplers.take().unwrap();
            (
                wall.and_then(WallCapture::finish),
                cpu.and_then(CpuCapture::finish),
            )
        } else {
            let (wall, cpu) = samplers.as_mut().unwrap();
            (
                wall.as_ref()
                    .map(WallCapture::snapshot)
                    .map_err(Clone::clone),
                cpu.as_mut()
                    .map_err(|e| e.clone())
                    .and_then(|c| c.snapshot(&mut gap_us)),
            )
        };
        let result = Report {
            id,
            options,
            complete,
            saved: saved + 1,
            cpu_gap_us: gap_us,
            elapsed_ms,
            started_unix_ms,
            health: Health::read(&dashboard),
            cpu: cpu_report.as_ref().ok(),
            wall: wall_report.as_ref().ok(),
            cpu_error: cpu_report.as_ref().err(),
            wall_error: wall_report.as_ref().err(),
        };
        if let Err(error) = profiler.publish(result) {
            drop(samplers);
            let mut session = profiler.session.lock();
            session.stop = None;
            session.state = Phase::Failed;
            session.started = None;
            session.elapsed_ms = elapsed_ms;
            session.error = Some(error);
            return;
        }
        if complete {
            return;
        }
        saved += 1;
        next += CHECKPOINT;
        if next <= Instant::now() {
            // Don't spin or queue requests behind an unusually slow write.
            next = Instant::now() + CHECKPOINT;
        }
    }
}

impl Profiler {
    fn publish(&self, mut report: Report<'_>) -> Result<(), String> {
        if let (Some(cpu), Some(wall)) = (report.cpu_error, report.wall_error) {
            return Err(format!("CPU: {cpu}; tick scopes: {wall}"));
        }
        let mut bytes = serde_json::to_vec(&report).map_err(|e| format!("encode profile: {e}"))?;
        if bytes.len() > 8 * 1024 * 1024 {
            return Err("combined profile exceeds 8 MiB".into());
        }
        let stored = self
            .archive
            .save(report.started_unix_ms, report.elapsed_ms, &bytes);
        if stored.is_err() {
            report.saved -= 1;
            bytes = serde_json::to_vec(&report).map_err(|e| format!("encode profile: {e}"))?;
        }
        let mut session = self.session.lock();
        session.report = Some(bytes.into());
        session.report_ms = Some(report.elapsed_ms);
        if let Err(error) = stored {
            tracing::error!(%error, "profiler archive stopped; latest report in memory only");
            session.archive_error = Some(error);
            return Err(
                "Report not saved. Retrieve it before restarting or starting another capture."
                    .into(),
            );
        }
        session.saved = report.saved;
        if report.complete {
            session.state = Phase::Ready;
        }
        Ok(())
    }
}

#[derive(Serialize)]
struct Report<'a> {
    id: u64,
    options: Options,
    complete: bool,
    saved: u64,
    cpu_gap_us: u64,
    elapsed_ms: u64,
    started_unix_ms: u64,
    health: Health,
    cpu: Option<&'a super::cpu::CpuReport>,
    wall: Option<&'a mc_core::profiling::WallReport>,
    cpu_error: Option<&'a String>,
    wall_error: Option<&'a String>,
}
