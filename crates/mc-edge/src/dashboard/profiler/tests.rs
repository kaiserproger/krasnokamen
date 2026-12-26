use super::*;
use crate::dashboard::{DashboardWorld, cpu::CpuReport};
use mc_core::profiling::{WallReport, WallRow};
use std::fs;
use std::path::Path;

fn new_dashboard(root: &Path) -> DashboardState {
    let mut dashboard = DashboardState::new(DashboardWorld {
        name: "test".into(),
        motd: String::new(),
        seed: 0,
        view_distance: 4,
        simulation_distance: 3,
        max_players: 20,
    });
    dashboard.enable_profiler("capture", root.to_path_buf());
    dashboard
}

fn restore(root: &Path) -> Session {
    let archive = archive::Archive::open(root, false).unwrap().unwrap();
    Session::restore(&archive).unwrap()
}

fn publish(
    dashboard: &DashboardState,
    profiler: &Profiler,
    cpu: &CpuReport,
    wall: &WallReport,
    saved: u64,
    complete: bool,
) -> Result<(), String> {
    profiler.publish(Report {
        id: 7,
        options: Options::default(),
        complete,
        saved,
        cpu_gap_us: 123,
        elapsed_ms: 30_000 * saved,
        started_unix_ms: 5,
        health: Health::read(dashboard),
        cpu: Some(cpu),
        wall: Some(wall),
        cpu_error: None,
        wall_error: None,
    })
}

// Exercise exactly the bytes produced by the CPU pressure test. Model the
// wall envelope, not a real workload: all paths at max depth, labels longer
// than the current tick names and counters wider than an archive can reach.
pub(in crate::dashboard) fn archive_at_capacity(cpu: &CpuReport) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("profiles");
    let owner: Arc<str> = "mc-core-tick".into();
    let wall = WallReport {
        unit: "ns",
        rows: (0..2048)
            .map(|_| WallRow {
                thread: owner.clone(),
                stack: vec!["long_phase_label_for_upper_bound"; 12],
                weight: 9_000_000_000_000_000,
                calls: 9_000_000_000_000_000,
            })
            .collect(),
        notes: vec!["synthetic wall envelope"],
        ticks: 20_603,
        observed_ticks: 20_605,
        dropped_ticks: 2,
        first_tick: Some(1),
        last_tick: Some(20_605),
        min_tick_us: 0,
    };
    let first = new_dashboard(&root);
    let profiler = first.profiler.as_ref().unwrap();
    publish(&first, profiler, cpu, &wall, 1, false).unwrap();
    let checkpoint = profiler.session.lock().report.clone().unwrap();
    // A torn staging write is not a newer published report.
    let staging = fs::File::create(root.join(".tmpinterrupted")).unwrap();
    staging.set_len(23).unwrap();
    drop(first);

    let second = new_dashboard(&root);
    {
        let session = second.profiler.as_ref().unwrap().session.lock();
        assert!(matches!(session.state, Phase::Ready));
        assert!(session.error.as_deref().unwrap().contains("interrupted"));
        assert_eq!(session.report.as_ref().unwrap(), &checkpoint);
    }
    publish(
        &second,
        second.profiler.as_ref().unwrap(),
        cpu,
        &wall,
        2,
        true,
    )
    .unwrap();
    let final_bytes = second
        .profiler
        .as_ref()
        .unwrap()
        .session
        .lock()
        .report
        .clone()
        .unwrap();
    drop(second);

    let third = new_dashboard(&root);
    let profiler = third.profiler.as_ref().unwrap();
    {
        let session = profiler.session.lock();
        assert!(session.error.is_none());
        assert_eq!(session.saved, 2);
        assert_eq!(session.report.as_ref().unwrap(), &final_bytes);
    }
    let report: serde_json::Value = serde_json::from_slice(&final_bytes).unwrap();
    assert_eq!(report["complete"], true);
    assert_eq!(report["cpu_gap_us"], 123);
    assert_eq!(report["cpu"], serde_json::to_value(cpu).unwrap());
    assert_eq!(report["wall"], serde_json::to_value(&wall).unwrap());
    let compressed: u64 = fs::read_dir(&root)
        .unwrap()
        .map(|entry| entry.unwrap().metadata().unwrap().len())
        .sum();
    eprintln!(
        "CPU={} wall={} JSON={} checkpoint={} archive(two reports + staging)={compressed}",
        serde_json::to_vec(cpu).unwrap().len(),
        serde_json::to_vec(&wall).unwrap().len(),
        final_bytes.len(),
        checkpoint.len(),
    );
    // Leave a single byte. Publication must fail visibly without replacing
    // the durable report or claiming the unsaved checkpoint was persisted.
    staging.set_len((1 << 30) - compressed + 22).unwrap();
    assert!(
        publish(&third, profiler, cpu, &wall, 3, false)
            .unwrap_err()
            .contains("not saved")
    );
    {
        let session = profiler.session.lock();
        assert!(session.archive_error.as_ref().unwrap().contains("full"));
        let memory: serde_json::Value =
            serde_json::from_slice(session.report.as_ref().unwrap()).unwrap();
        assert_eq!(memory["saved"], 2);
        assert_eq!(memory["elapsed_ms"], 90_000);
        assert_eq!(memory["cpu"], report["cpu"]);
    }
    drop(third);
    assert_eq!(restore(&root).report.unwrap(), final_bytes);
}

#[test]
fn manual_and_timer_stop_fail_visibly_when_the_final_report_is_unsaved() {
    for (label, options, pre_stop) in [
        ("manual stop", Options::default(), true),
        (
            "timer expiry",
            Options {
                seconds: Some(1),
                min_tick_ms: 0,
            },
            false,
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("profiles");
        let mut dashboard = DashboardState::new(DashboardWorld {
            name: "test".into(),
            motd: String::new(),
            seed: 0,
            view_distance: 4,
            simulation_distance: 3,
            max_players: 20,
        });
        dashboard.enable_profiler("capture", root.clone());
        let dashboard = Arc::new(dashboard);
        let profiler = dashboard.profiler.as_ref().unwrap();
        let wall = WallReport {
            unit: "ns",
            rows: Vec::new(),
            notes: Vec::new(),
            ticks: 0,
            observed_ticks: 0,
            dropped_ticks: 0,
            first_tick: None,
            last_tick: None,
            min_tick_us: 0,
        };
        profiler
            .publish(Report {
                id: 1,
                options: Options::default(),
                complete: false,
                saved: 1,
                cpu_gap_us: 0,
                elapsed_ms: 1,
                started_unix_ms: 1,
                health: Health::read(&dashboard),
                cpu: None,
                wall: Some(&wall),
                cpu_error: None,
                wall_error: None,
            })
            .unwrap();
        let archived = profiler.session.lock().report.clone().unwrap();
        let staging = fs::File::create(root.join(".tmpcapacity")).unwrap();
        staging.set_len(23).unwrap();
        let used: u64 = fs::read_dir(&root)
            .unwrap()
            .map(|entry| entry.unwrap().metadata().unwrap().len())
            .sum();
        staging.set_len((1 << 30) - used + 22).unwrap();
        let (stop, receiver) = mpsc::sync_channel(1);
        if pre_stop {
            stop.send(()).unwrap();
        }
        capture(Arc::downgrade(&dashboard), receiver, options, 2);
        let session = profiler.session.lock();
        assert!(matches!(session.state, Phase::Failed), "{label}");
        assert!(
            session
                .error
                .as_deref()
                .is_some_and(|error| error.contains("Report not saved")),
            "{label}: {:?}",
            session.error
        );
        assert!(
            session
                .archive_error
                .as_deref()
                .is_some_and(|error| error.contains("full")),
            "{label}: {:?}",
            session.archive_error
        );
        let report: serde_json::Value =
            serde_json::from_slice(session.report.as_ref().unwrap()).unwrap();
        assert_eq!(report["complete"], true, "{label}");
        assert_eq!(report["saved"], 0, "{label}");
        drop(session);
        drop(stop);
        drop(dashboard);
        assert_eq!(restore(&root).report.unwrap(), archived, "{label}");
    }
}

#[cfg(unix)]
#[test]
fn full_archive_exports_retires_and_restarts_with_a_new_saved_report() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("profiles");
    drop(archive::Archive::open(&root, true).unwrap().unwrap());
    for index in 0..archive::MAX_FILES {
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(root.join(format!(".unrelated-{index:05}")))
            .unwrap();
    }
    let wall = WallReport {
        unit: "ns",
        rows: Vec::new(),
        notes: Vec::new(),
        ticks: 0,
        observed_ticks: 0,
        dropped_ticks: 0,
        first_tick: None,
        last_tick: None,
        min_tick_us: 0,
    };
    let first = new_dashboard(&root);
    let profiler = first.profiler.as_ref().unwrap();
    assert!(matches!(
        profiler.publish(Report {
            id: 1,
            options: Options::default(),
            complete: true,
            saved: 1,
            cpu_gap_us: 0,
            elapsed_ms: 30,
            started_unix_ms: 5,
            health: Health::read(&first),
            cpu: None,
            wall: Some(&wall),
            cpu_error: None,
            wall_error: None,
        }),
        Err(error) if error.contains("not saved")
    ));
    {
        let session = profiler.session.lock();
        assert!(session.archive_error.as_deref().unwrap().contains("full"));
        assert_eq!(session.saved, 0);
    }
    drop(first);
    assert_eq!(fs::read_dir(&root).unwrap().count(), archive::MAX_FILES);

    let export = dir.path().join("export");
    let receipt = dir.path().join("receipt.json");
    let copied = archive::export(&root, &export, &receipt).unwrap();
    assert_eq!(copied.files, archive::MAX_FILES);
    assert_eq!(copied.bytes, 0);
    assert_eq!(fs::read_dir(&export).unwrap().count(), archive::MAX_FILES);
    assert_eq!(fs::read_dir(&root).unwrap().count(), archive::MAX_FILES);
    assert!(
        archive::retire(&root, &export, &receipt, false)
            .unwrap_err()
            .contains("release")
    );
    assert_eq!(fs::read_dir(&root).unwrap().count(), archive::MAX_FILES);
    let retired = archive::retire(&root, &export, &receipt, true).unwrap();
    assert_eq!(retired.files, archive::MAX_FILES);
    assert_eq!(retired.bytes, 0);
    assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
    assert_eq!(fs::read_dir(&export).unwrap().count(), archive::MAX_FILES);

    let restarted = new_dashboard(&root);
    {
        let session = restarted.profiler.as_ref().unwrap().session.lock();
        assert!(matches!(session.state, Phase::Idle));
        assert!(session.archive_error.is_none());
    }
    let restarted = Arc::new(restarted);
    let (stop, receiver) = mpsc::sync_channel(1);
    stop.send(()).unwrap();
    capture(Arc::downgrade(&restarted), receiver, Options::default(), 1);
    {
        let profiler = restarted.profiler.as_ref().unwrap();
        let session = profiler.session.lock();
        assert!(matches!(session.state, Phase::Ready));
        assert!(session.error.is_none());
        assert!(session.archive_error.is_none());
        assert_eq!(session.saved, 1);
    }
    assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
    assert!(root.join("profile-00000000000000000001.json.zst").is_file());
    drop(restarted);

    let after_restart = new_dashboard(&root);
    {
        let session = after_restart.profiler.as_ref().unwrap().session.lock();
        assert!(matches!(session.state, Phase::Ready));
        assert!(session.error.is_none());
        assert_eq!(session.saved, 1);
        let saved: serde_json::Value =
            serde_json::from_slice(session.report.as_ref().unwrap()).unwrap();
        assert_eq!(saved["complete"], true);
    }
}
