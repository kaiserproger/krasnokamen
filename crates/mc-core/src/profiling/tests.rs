use super::*;
use crate::registry::CoreRegistry;
use crate::tick::{TickState, run_tick};

fn state() -> TickState {
    let registry = Arc::new(CoreRegistry::load(None).unwrap());
    let world = crate::horde_bench::flat_world(&registry);
    TickState::new(registry, world, 2, 512)
}

fn iterate(control: &Controller, state: &mut TickState) -> u64 {
    let (start, tick) = control.begin();
    let run = Scope::new("run_tick");
    let (output, _, _) = run_tick(state, &[]);
    drop(run);
    let wall = start.elapsed();
    tick.finish(output.tick, wall);
    wall.as_nanos() as u64
}

fn sum(report: &WallReport) -> u64 {
    report.rows.iter().map(|row| row.weight).sum()
}

#[test]
fn real_tick_conserves_wall_and_counts_only_running_systems() {
    static CAPTURE: Controller = Controller::new();
    let mut state = state();
    let capture = CAPTURE.start(0).unwrap();
    let running = iterate(&CAPTURE, &mut state);
    state.tick_control.set_frozen(true);
    let frozen = iterate(&CAPTURE, &mut state);
    let report = capture.finish().unwrap();
    assert_eq!(report.ticks, 2);
    assert_eq!(sum(&report), running + frozen);
    let mut path = vec!["tick", "run_tick", "dimensions", "minecraft:overworld"];
    let mut calls = |tail: &[&'static str]| {
        path.truncate(4);
        path.extend_from_slice(tail);
        report
            .rows
            .iter()
            .find(|row| row.stack == path)
            .unwrap()
            .calls
    };
    assert_eq!(calls(&["input", "inputs"]), 2);
    assert_eq!(calls(&["chunks", "ensure"]), 2);
    assert_eq!(calls(&["block", "farming"]), 1);
    assert_eq!(calls(&["commit", "settlements"]), 1);
    assert_eq!(calls(&["commit", "settlements", "allocator"]), 1);
    assert_eq!(calls(&["commit", "villager_brain"]), 1);
}

#[test]
fn exact_threshold_and_exclusive_weight_with_repeated_siblings() {
    static CAPTURE: Controller = Controller::new();
    let capture = CAPTURE.start(50_000).unwrap();
    for (id, ns) in [(7, 49_999_999), (8, 50_000_000), (9, 1), (10, 130_000_000)] {
        let (start, tick) = CAPTURE.begin();
        let mut parent = Scope::at("parent", start);
        if id == 8 || id == 10 {
            parent.leaf("child", Duration::from_nanos(15));
            parent.leaf("child", Duration::from_nanos(20));
        }
        parent.end(start + Duration::from_nanos(ns / 2));
        tick.finish(id, Duration::from_nanos(ns));
    }
    let report = capture.finish().unwrap();
    assert_eq!(
        (report.observed_ticks, report.ticks, report.dropped_ticks),
        (4, 2, 0)
    );
    assert_eq!((report.first_tick, report.last_tick), (Some(8), Some(10)));
    let totals = |path: &[&str]| {
        let row = report.rows.iter().find(|row| row.stack == path).unwrap();
        (row.weight, row.calls)
    };
    assert_eq!(totals(&["tick"]), (90_000_000, 2));
    assert_eq!(totals(&["tick", "parent"]), (89_999_930, 2));
    assert_eq!(totals(&["tick", "parent", "child"]), (70, 4));
    assert_eq!(sum(&report), 180_000_000);
}

#[test]
fn preview_preserves_inflight_tick_and_does_not_recount_previous_work() {
    static CAPTURE: Controller = Controller::new();
    let capture = CAPTURE.start(0).unwrap();
    let (_, first) = CAPTURE.begin();
    first.finish(7, Duration::from_millis(11));
    let (_, second) = CAPTURE.begin();
    let preview = capture.snapshot();
    assert_eq!(
        (preview.ticks, preview.last_tick, sum(&preview)),
        (1, Some(7), 11_000_000)
    );
    second.finish(8, Duration::from_millis(13));
    let final_report = capture.finish().unwrap();
    assert_eq!(
        (final_report.first_tick, final_report.last_tick),
        (Some(7), Some(8))
    );
    assert_eq!((final_report.ticks, sum(&final_report)), (2, 24_000_000));
}

#[test]
fn stop_and_immediate_restart_cannot_adopt_an_inflight_tick() {
    static CAPTURE: Controller = Controller::new();
    let (_, before) = CAPTURE.begin();
    let first = CAPTURE.start(0).unwrap();
    before.finish(1, Duration::from_millis(100));
    assert!(CAPTURE.start(0).is_err());
    let (ready, entered) = std::sync::mpsc::channel();
    let (resume, resumed) = std::sync::mpsc::channel();
    let worker = std::thread::spawn(move || {
        let (start, prior) = CAPTURE.begin();
        let scope = Scope::new("old");
        ready.send(()).unwrap();
        resumed.recv().unwrap();
        drop(scope);
        prior.finish(2, start.elapsed());
        let (_, abandoned) = CAPTURE.begin();
        drop(Scope::new("abandoned"));
        drop(abandoned);
        let (start, next) = CAPTURE.begin();
        drop(Scope::new("current"));
        next.finish(3, start.elapsed());
    });
    entered.recv().unwrap();
    let empty = first.finish().unwrap();
    assert_eq!(empty.observed_ticks, 0);
    assert!(empty.rows.is_empty());
    drop(CAPTURE.start(0).unwrap());
    let second = CAPTURE.start(0).unwrap();
    resume.send(()).unwrap();
    worker.join().unwrap();
    let report = second.finish().unwrap();
    assert_eq!(report.observed_ticks, 1);
    assert_eq!(report.first_tick, Some(3));
    assert_eq!(report.rows.len(), 2);
    assert_eq!(report.rows[1].stack, ["tick", "current"]);
}

#[test]
fn overflow_drops_the_whole_tick_and_recovers_at_the_next_boundary() {
    static CAPTURE: Controller = Controller::new();
    let capture = CAPTURE.start(0).unwrap();
    let (start, too_many) = CAPTURE.begin();
    for _ in 0..MAX_SPANS {
        drop(Scope::new("lost"));
    }
    too_many.finish(10, start.elapsed());
    let (_, good) = CAPTURE.begin();
    good.finish(11, Duration::from_nanos(70));
    let report = capture.finish().unwrap();
    assert_eq!((report.observed_ticks, report.dropped_ticks), (2, 1));
    assert_eq!((report.ticks, report.first_tick), (1, Some(11)));
    assert_eq!(sum(&report), 70);
    assert_eq!(report.rows.len(), 1);
}

#[test]
#[ignore = "requires process-exclusive capture: run alone with --ignored"]
fn live_wall_matches_published_tick_times() {
    let dir = tempfile::tempdir().unwrap();
    let core = crate::Core::open(crate::CoreConfig::new(dir.path().to_owned(), 42)).unwrap();
    let mut times = core.subscribe_tick_times();
    let capture = WallCapture::start(0).unwrap();
    let mut published = Vec::new();
    for _ in 0..22 {
        published.push(times.blocking_recv().unwrap());
    }
    core.shutdown();
    while let Ok(pair) = times.try_recv() {
        published.push(pair);
    }
    let report = capture.finish().unwrap();
    let first = report.first_tick.unwrap();
    let last = report.last_tick.unwrap();
    assert!(report.ticks >= 20);
    assert_eq!(report.ticks, last - first + 1);
    assert_eq!(report.ticks, report.observed_ticks);
    assert_eq!(report.dropped_ticks, 0);
    let published_us: u64 = published
        .iter()
        .filter(|(id, _)| (first..=last).contains(id))
        .map(|(_, times)| times.wall_us)
        .sum();
    let ns = sum(&report);
    assert!((published_us * 1000..(published_us + report.ticks) * 1000).contains(&ns));
    assert!(report.rows.iter().all(|row| &*row.thread == "mc-core-tick"));
    let encoded = serde_json::to_string(&report).unwrap();
    assert!(encoded.len() < 3_932_160);
    eprintln!(
        "live_wall published_us={published_us} profile_ns={ns} bytes={}",
        encoded.len()
    );
    eprintln!("{encoded}");
}

#[test]
#[ignore = "manual micro-measurement, no timing assertion"]
fn wall_cost_per_idle_run_tick() {
    static CAPTURE: Controller = Controller::new();
    let mut state = state();
    const TICKS: u64 = 128;
    for _ in 0..8 {
        iterate(&CAPTURE, &mut state);
    }
    for enabled in [false, true, true, false, true, false, false, true] {
        let capture = enabled.then(|| CAPTURE.start(0).unwrap());
        let start = Instant::now();
        let mut ns = 0;
        for _ in 0..TICKS {
            ns += iterate(&CAPTURE, &mut state);
        }
        let cost = start.elapsed().as_nanos() / u128::from(TICKS);
        if let Some(capture) = capture {
            let report = capture.finish().unwrap();
            assert_eq!(report.ticks, TICKS);
            assert_eq!(sum(&report), ns);
        }
        eprintln!("wall_cost enabled={enabled} ticks={TICKS} ns_per_tick={cost}");
    }
}
