use super::*;
use crate::dashboard::{DashboardWorld, cpu::CpuReport};
use mc_core::profiling::{WallReport, WallRow};
use std::fs;

// Exercise exactly the bytes produced by the CPU pressure test. Model the
// wall envelope, not a real workload: all paths at max depth, labels longer
// than the current tick names and counters wider than an archive can reach.
pub(in crate::dashboard) fn archive_at_capacity(cpu: &CpuReport) {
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
    let profiler = dashboard.profiler.as_ref().unwrap();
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
    let publish = |saved, complete| {
        profiler.publish(Report {
            id: 7,
            options: Options::default(),
            complete,
            saved,
            cpu_gap_us: 123,
            elapsed_ms: 30_000 * saved,
            started_unix_ms: 5,
            health: Health::read(&dashboard),
            cpu: Some(cpu),
            wall: Some(&wall),
            cpu_error: None,
            wall_error: None,
        })
    };
    publish(1, false).unwrap();
    let checkpoint = profiler.session.lock().report.clone().unwrap();
    // A torn staging write is not a newer published report.
    let staging = fs::File::create(root.join(".tmpinterrupted")).unwrap();
    staging.set_len(23).unwrap();
    let recovered = Session::restore(&root).unwrap();
    assert!(matches!(recovered.state, Phase::Ready));
    assert!(recovered.error.unwrap().contains("interrupted"));
    assert_eq!(recovered.report.unwrap(), checkpoint);
    publish(2, true).unwrap();
    let ready = Session::restore(&root).unwrap();
    assert!(ready.error.is_none());
    assert_eq!(ready.saved, 2);
    let final_bytes = ready.report.unwrap();
    assert_eq!(
        profiler.session.lock().report.as_ref().unwrap(),
        &final_bytes
    );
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
    assert!(publish(3, false).unwrap_err().contains("not saved"));
    let session = profiler.session.lock();
    assert!(session.archive_error.as_ref().unwrap().contains("full"));
    let memory: serde_json::Value =
        serde_json::from_slice(session.report.as_ref().unwrap()).unwrap();
    assert_eq!(memory["saved"], 2);
    assert_eq!(memory["elapsed_ms"], 90_000);
    assert_eq!(memory["cpu"], report["cpu"]);
    assert_eq!(
        Session::restore(&root).unwrap().report.unwrap(),
        final_bytes
    );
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
        let archived = Session::restore(&root).unwrap().report.unwrap();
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
        assert_eq!(
            Session::restore(&root).unwrap().report.unwrap(),
            archived,
            "{label}"
        );
        drop(session);
        drop(stop);
    }
}
