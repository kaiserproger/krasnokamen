use super::super::CpuCapture;
use super::*;
use std::hint::black_box;
use std::thread;
use std::time::{Duration, Instant};

#[test]
fn no_recognizable_stack_is_not_a_profile() {
    assert!(Samples::default().finish().is_err());
    let mut unresolved = Samples {
        missing_frames: 17,
        ..Samples::default()
    };
    assert!(unresolved.finish().unwrap_err().contains("17"));
}

#[test]
fn labels_do_not_expose_paths_or_pthread_addresses() {
    for name in [
        "140724603453472",
        "0x7fff1234",
        "7fff1234",
        "/home/user",
        "C:\\user",
        "worker\nname",
    ] {
        assert_eq!(&*thread_label(name.as_bytes(), 5), "thread #5");
    }
    let mut resolver = Resolver::default();
    let first = resolver.thread(140724603453472, b"worker").unwrap();
    let second = resolver.thread(140724603453473, b"worker").unwrap();
    assert_ne!(first, second);
    assert_eq!(first, resolver.thread(140724603453472, b"worker").unwrap());
    assert!(!first.contains("140724603453472"));
    let io = std::io::Error::new(std::io::ErrorKind::NotFound, "/local/temporary/file");
    let message = error("read CPU samples", io.into());
    assert!(!message.contains('/'));
    assert!(message.contains("not found"));
}

#[test]
fn long_rust_symbols_with_matching_edges_keep_distinct_rows() {
    let owner = "owner".repeat(40);
    let method = format!("{}work", "suffix".repeat(40));
    let symbol = |middle: &str, hash: &str| {
        format!(
            "_ZN4game{}{owner}{}{middle}{}{method}{}{hash}E",
            owner.len(),
            middle.len(),
            method.len(),
            hash.len()
        )
    };
    let first = symbol("first", "h3333333333333333");
    let second = symbol("second", "h3333333333333333");
    let other_instance = symbol("first", "h5555555555555555");
    let mut labels = Labels::default();
    let thread = thread_label(b"worker", 1);
    let mut samples = Samples::default();
    for (raw, count) in [(&first, 2), (&second, 3), (&other_instance, 5), (&first, 7)] {
        let label = labels
            .resolve(backtrace::SymbolName::new(raw.as_bytes()))
            .unwrap();
        assert!(label.text.starts_with("game::owner"));
        assert!(label.text.ends_with("suffixwork"));
        assert!(label.text.len() <= MAX_NAME);
        let mut stack = Stack::new(1, 1);
        assert!(stack.extend(&[label]));
        samples.record(
            Path {
                thread: thread.clone(),
                stack: stack.names,
            },
            count,
            stack.limits,
        );
    }
    let report = samples.finish().unwrap();
    let weights: Vec<_> = report.rows.iter().map(|row| row.weight).collect();
    assert_eq!(weights, [9, 5, 3]);
    assert_eq!(report.depth_limited, 0);
    assert_eq!(report.shortened_labels, 17);
}

#[test]
fn label_byte_limit_preserves_unicode_and_exact_fit() {
    let mut labels = Labels::default();
    let exact = "é".repeat(MAX_NAME / 2);
    let exact_label = labels
        .resolve(backtrace::SymbolName::new(exact.as_bytes()))
        .unwrap();
    assert_eq!(&*exact_label.text, exact);
    assert!(!exact_label.shortened);

    let long = format!("{exact}界::実行");
    let short = labels
        .resolve(backtrace::SymbolName::new(long.as_bytes()))
        .unwrap();
    assert!(short.shortened);
    assert!(short.text.len() <= MAX_NAME);
    assert!(short.text.starts_with("ééé"));
    assert!(short.text.ends_with("界::実行"));

    // The raw, unshortened name is allowed to look like an assigned label.
    let literal = labels
        .resolve(backtrace::SymbolName::new(short.text.as_bytes()))
        .unwrap();
    assert_ne!(literal.text, short.text);
    assert!(literal.text.len() <= MAX_NAME);
}

#[test]
fn depth_limits_distinguish_exact_fit_and_omitted_inline_labels() {
    let frame = Label {
        text: "frame".into(),
        shortened: false,
    };
    let mut stack = Stack::new(pprof::MAX_DEPTH - 1, 2);
    assert!(stack.extend(&vec![frame.clone(); pprof::MAX_DEPTH]));
    assert!(!stack.limits.depth_limited);
    let shortened = Label {
        text: "shortened".into(),
        shortened: true,
    };
    assert!(!stack.extend(std::slice::from_ref(&shortened)));
    assert!(stack.limits.depth_limited);
    assert!(!stack.limits.shortened_labels);
    assert_eq!(stack.names.len(), pprof::MAX_DEPTH);

    let mut native_limited = Stack::new(pprof::MAX_DEPTH, pprof::MAX_DEPTH - 2);
    assert!(native_limited.extend(&[shortened]));
    assert!(native_limited.limits.depth_limited);
    assert!(native_limited.limits.shortened_labels);
}

#[test]
fn snapshot_local_indices_preserve_recursion_and_named_deltas_when_heat_moves() {
    let path = |thread: &str, names: &[&str]| Path {
        thread: thread.into(),
        stack: names.iter().map(|&s| s.into()).collect(),
    };
    let decode = |report: &CpuReport| {
        report
            .rows
            .iter()
            .map(|r| {
                let thread = report.threads[r.thread as usize].clone();
                let stack: Vec<_> = r
                    .stack
                    .iter()
                    .map(|&i| report.frames[i as usize].clone())
                    .collect();
                ((thread, stack), (r.weight, r.calls))
            })
            .collect::<FxHashMap<_, _>>()
    };
    let first = path("worker #1", &["root", "scan", "scan"]);
    let second = path("worker #2", &["other", "scan", "root"]);
    let mut history = Samples::default();
    let before = history
        .epoch(true, |s| {
            s.record(first.clone(), 8, Limits::default());
            s.record(second.clone(), 3, Limits::default());
        })
        .unwrap();
    let json = serde_json::to_value(&before).unwrap();
    assert_eq!(json["encoding"], "indexed-v1");
    assert_eq!(
        json["threads"],
        serde_json::json!(["worker #1", "worker #2"])
    );
    assert_eq!(json["frames"], serde_json::json!(["root", "scan", "other"]));
    assert_eq!(
        json["rows"],
        serde_json::json!([
            {"thread":0,"stack":[0,1,1],"weight":8,"calls":8},
            {"thread":1,"stack":[2,1,0],"weight":3,"calls":3}
        ])
    );
    let after = history
        .epoch(true, |s| {
            s.record(first.clone(), 1, Limits::default());
            s.record(second.clone(), 10, Limits::default());
        })
        .unwrap();
    assert_eq!(after.threads[0].as_ref(), "worker #2");
    assert_eq!(after.frames[0].as_ref(), "other");
    let a = decode(&before);
    let b = decode(&after);
    for (path, delta) in [(first, 1), (second, 10)] {
        let key = (path.thread, path.stack);
        assert_eq!(b[&key].0 - a[&key].0, delta);
        assert_eq!(b[&key].1 - a[&key].1, delta);
    }
    assert_eq!(after.samples - before.samples, 11);
}

#[test]
fn metadata_reserve_covers_widest_counters() {
    let mut samples = Samples::default();
    samples.record(
        Path {
            thread: thread_label(b"x", 1),
            stack: vec!["frame".into()],
        },
        1,
        Limits::default(),
    );
    let mut metadata = serde_json::to_value(samples.finish().unwrap()).unwrap();
    for value in metadata.as_object_mut().unwrap().values_mut() {
        if value.is_number() {
            *value = u64::MAX.into();
        }
    }
    for key in ["threads", "frames", "rows"] {
        metadata[key] = serde_json::json!([]);
    }
    assert!(serde_json::to_vec(&metadata).unwrap().len() <= METADATA_BYTES);
}

#[test]
fn escaped_rows_fit_and_counts_survive_aggregation_and_exclusion() {
    let mut samples = Samples::default();
    // Shared names cost one dictionary slot, so vary every frame to
    // actually reach the byte ceiling before hitting the node ceiling.
    let suffix = "\"".repeat(MAX_NAME - 6);
    let path = |i| Path {
        thread: thread_label(b"worker", i),
        stack: (0..pprof::MAX_DEPTH)
            .map(|d| format!("{i:03}{d:03}{suffix}").into())
            .collect(),
    };
    samples.record(
        path(1),
        47,
        Limits {
            depth_limited: true,
            shortened_labels: false,
        },
    );
    samples.record(
        path(1),
        3,
        Limits {
            depth_limited: false,
            shortened_labels: true,
        },
    );
    samples.record(
        path(1),
        7,
        Limits {
            depth_limited: true,
            shortened_labels: true,
        },
    );
    // Cold paths cannot freeze admission. The late path below displaces
    // one of them, and only the retained rows contribute to either subset.
    for i in 2..=100 {
        samples.record(path(i), 1, Limits::default());
    }
    let first = samples.finish().unwrap();
    assert_eq!(first.depth_limited, 54);
    assert_eq!(first.shortened_labels, 10);
    assert!(first.excluded > 0);
    assert_eq!(first.excluded_bytes, first.excluded);
    assert_eq!(first.frames.len(), first.rows.len() * pprof::MAX_DEPTH);
    assert_eq!(first.threads.len(), first.rows.len());
    samples.record(
        path(101),
        13,
        Limits {
            depth_limited: true,
            shortened_labels: true,
        },
    );
    let report = samples.finish().unwrap();
    assert_eq!(report.excluded, first.excluded + 1);
    assert_eq!(
        report.threads[report.rows[1].thread as usize],
        path(101).thread
    );
    assert_eq!(report.rows[1].weight, 13);
    assert_eq!(report.samples + report.excluded, 169);
    assert_eq!(report.rows[0].weight, 57);
    assert_eq!(report.rows[0].calls, 57);
    let json = serde_json::to_vec(&report).unwrap();
    assert!(json.len() <= CPU_BYTES);
    let json: serde_json::Value = serde_json::from_slice(&json).unwrap();
    assert_eq!(json["depth_limited"], 67);
    assert_eq!(json["shortened_labels"], 23);
    assert!(json.get("truncated").is_none());
    crate::dashboard::profiler::tests::archive_at_capacity(&report);
}

#[test]
fn previews_never_commit_and_sealed_epochs_keep_late_heat_and_account_for_evictions() {
    let mut sealed = Samples::default();
    let frame: Arc<str> = "leaf".into();
    let path = |id| Path {
        thread: thread_label(b"worker", id),
        stack: vec![frame.clone()],
    };
    let full = CPU_THREADS + 1;
    let initial = sealed
        .epoch(true, |s| {
            for id in 1..=full {
                s.record(
                    path(id),
                    1,
                    Limits {
                        depth_limited: true,
                        shortened_labels: true,
                    },
                );
            }
        })
        .unwrap();
    assert_eq!(initial.excluded_threads, 1);
    let tied = sealed
        .epoch(false, |s| s.record(path(full + 1), 1, Limits::default()))
        .unwrap();
    assert_eq!(tied.excluded_threads, 2);
    assert!(!tied.threads.contains(&path(full + 1).thread));
    assert_eq!(tied.depth_limited, initial.samples);
    let preview = |s: &mut Samples| {
        s.record(path(full + 1), 400, Limits::default());
        s.missing_frames += 7;
        s.excluded_resolution += 3;
    };
    for _ in 0..2 {
        let report = sealed.epoch(false, preview).unwrap();
        assert_eq!(report.rows[0].weight, 400);
        assert_eq!(report.missing_frames, 7);
        assert_eq!(report.excluded_resolution, 3);
        assert_eq!(report.excluded_budget, initial.excluded + 1);
        assert_eq!(report.depth_limited, initial.samples - 1);
        assert_eq!(report.shortened_labels, initial.samples - 1);
    }
    let started = Instant::now();
    let epochs = 512;
    for epoch in 1..=epochs {
        let report = sealed
            .epoch(true, |s| {
                s.record(path(full + 1), 400, Limits::default());
                s.record(
                    path(full + 1),
                    1,
                    Limits {
                        depth_limited: true,
                        shortened_labels: false,
                    },
                );
                s.missing_frames += 7;
                s.excluded_resolution += 3;
            })
            .unwrap();
        assert_eq!(
            report.samples + report.excluded + report.missing_frames,
            full as u64 + epoch * 411
        );
        assert_eq!(report.rows[0].weight, epoch * 401);
        assert_eq!(report.depth_limited, initial.samples - 1 + epoch);
        assert_eq!(report.shortened_labels, initial.samples - 1);
        assert_eq!(report.excluded_budget, initial.excluded + 1);
        assert_eq!(report.excluded_resolution, epoch * 3);
    }
    let final_report = sealed
        .epoch(false, |s| s.record(path(full + 2), 700, Limits::default()))
        .unwrap();
    assert_eq!(final_report.rows[0].weight, epochs * 401);
    assert_eq!(final_report.rows[1].weight, 700);
    assert_eq!(final_report.excluded_budget, initial.excluded + 2);
    assert_eq!(final_report.missing_frames, epochs * 7);
    assert_eq!(final_report.lost, None);
    eprintln!(
        "sealed epochs={epochs} + final in {:?}: retained={} excluded={} missing={}",
        started.elapsed(),
        final_report.samples,
        final_report.excluded,
        final_report.missing_frames
    );
}

#[test]
fn resolver_capacity_rejects_only_unknown_identities() {
    let mut resolver = Resolver::default();
    for id in 0..MAX_THREADS as u64 {
        resolver.thread(id, b"worker").unwrap();
    }
    assert!(matches!(
        resolver.thread(u64::MAX, b"new"),
        Err(Omission::Capacity)
    ));
    assert_eq!(&*resolver.thread(0, b"worker").unwrap(), "worker #1");

    let labels = &mut resolver.labels;
    for id in 0..MAX_LABELS {
        let name = format!("symbol{id}");
        labels
            .resolve(backtrace::SymbolName::new(name.as_bytes()))
            .unwrap();
    }
    assert!(matches!(
        labels.resolve(backtrace::SymbolName::new(b"new")),
        Err(Omission::Capacity)
    ));
    let known = labels
        .resolve(backtrace::SymbolName::new(b"symbol0"))
        .unwrap();
    assert_eq!(&*known.text, "symbol0");
}

#[test]
fn shared_labels_reach_both_viewer_limits_and_charge_the_first_rejection_once() {
    let mut samples = Samples::default();
    let frame: Arc<str> = "界".repeat(MAX_NAME / 3).into();
    for id in 0..CPU_THREADS {
        let nodes = CPU_FRAMES / CPU_THREADS + usize::from(id < CPU_FRAMES % CPU_THREADS);
        samples.record(
            Path {
                thread: thread_label(b"pool", id + 1),
                stack: vec![frame.clone(); nodes - 1],
            },
            2,
            Limits::default(),
        );
    }
    samples.record(
        Path {
            thread: thread_label(b"pool", CPU_THREADS + 1),
            stack: vec!["late".into()],
        },
        1,
        Limits::default(),
    );
    let report = samples.finish().unwrap();
    assert_eq!(report.frames, [frame]);
    assert_eq!(report.threads.len(), CPU_THREADS);
    assert_eq!(report.samples, 2 * CPU_THREADS as u64);
    let nodes: usize = report.rows.iter().map(|r| 1 + r.stack.len()).sum();
    assert_eq!(nodes, CPU_FRAMES);
    assert_eq!(report.excluded_frames, 1);
    assert_eq!(report.excluded_threads, 0);
    assert_eq!(report.excluded_bytes, 0);
    assert_eq!(report.excluded_budget, 1);
    assert!(serde_json::to_vec(&report).unwrap().len() <= CPU_BYTES);
}

#[test]
fn archived_stacks_fit_offline_frame_and_thread_limits_even_with_tiny_labels() {
    for depth in [1, pprof::MAX_DEPTH] {
        let mut samples = Samples::default();
        for id in 1..=5000 {
            samples.record(
                Path {
                    thread: thread_label(b"x", id),
                    stack: vec!["x".into(); depth],
                },
                1,
                Limits::default(),
            );
        }
        let report = samples.finish().unwrap();
        assert_eq!(report.samples + report.excluded_budget, 5000);
        assert_eq!(report.excluded_resolution, 0);
        assert!(report.rows.len() < 4096);
        assert!(report.rows.len() * (1 + depth) + 2048 * 13 <= 100_000);
        assert_eq!(report.rows.len(), CPU_THREADS.min(CPU_FRAMES / (1 + depth)));
        assert_eq!(report.excluded_bytes, 0);
        if depth == 1 {
            assert_eq!(report.excluded_threads, report.excluded);
        } else {
            assert_eq!(report.excluded_frames, report.excluded);
        }
    }
}

#[inline(never)]
fn profile_hot_leaf(duration: Duration) -> u64 {
    let start = Instant::now();
    let mut value = black_box(71_u64);
    while start.elapsed() < duration {
        for _ in 0..32_768 {
            value = black_box(value.rotate_left(13).wrapping_mul(1_000_003));
        }
    }
    value
}

// Keep both callers live in optimized code (no inlining or tail calls).
#[inline(never)]
fn profile_caller(duration: Duration) -> u64 {
    black_box(profile_hot_leaf(duration)).wrapping_add(1)
}

#[inline(never)]
fn profile_root(millis: u64) {
    black_box(profile_caller(Duration::from_millis(millis)));
}

fn memory(phase: &str) {
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    for line in status
        .lines()
        .filter(|s| s.starts_with("VmRSS:") || s.starts_with("VmHWM:"))
    {
        eprintln!("cpu smoke {phase}: {line}");
    }
}

#[test]
#[ignore = "owns process-wide SIGPROF; run this module alone with --include-ignored --test-threads=1"]
fn real_cpu_stacks_on_small_threads_after_cancel() {
    thread::Builder::new()
        .name("capture".into())
        .stack_size(1024 * 1024)
        .spawn(|| {
            memory("before");
            let cold = Instant::now();
            let cancelled = CpuCapture::start().unwrap();
            eprintln!("cpu smoke cold start={:?}", cold.elapsed());
            memory("capturing");
            profile_root(100);
            drop(cancelled);
            memory("cancelled");
            let capture = CpuCapture::start().unwrap();
            let start = Instant::now();
            // Both pthreads must coexist so their IDs cannot be recycled.
            // Separate CPU windows avoid depending on fair signal delivery.
            let worker = || {
                thread::Builder::new()
                    .name("twin".into())
                    .stack_size(256 * 1024)
            };
            let (tx, rx) = std::sync::mpsc::sync_channel(0);
            let second = worker()
                .spawn(move || {
                    rx.recv().unwrap();
                    profile_root(750);
                })
                .unwrap();
            let first = worker()
                .spawn(move || {
                    profile_root(400);
                    tx.send(()).unwrap();
                })
                .unwrap();
            first.join().unwrap();
            second.join().unwrap();
            let elapsed = start.elapsed();
            let report = capture.finish().unwrap();
            eprintln!(
                "cpu smoke window={elapsed:?} finish={:?}",
                start.elapsed() - elapsed
            );
            memory("finished");
            let json = serde_json::to_string(&report).unwrap();
            eprintln!("{json}");
            assert!(!json.contains(['/', '\\']));
            assert!(!json.contains("0x"));
            assert!(!json.contains("perf_signal_handler"));
            assert!(!json.contains("trace_unsynchronized"));
            assert!(serde_json::from_str::<serde_json::Value>(&json).unwrap()["lost"].is_null());
            // DWARF can provide a bare function name instead of a Rust linkage name.
            let is_function = |label: &str, name: &str| {
                label == name || label.strip_prefix(concat!(module_path!(), "::")) == Some(name)
            };
            let mut by_thread = FxHashMap::default();
            for row in &report.rows {
                assert_eq!(row.weight, row.calls);
                let thread = &report.threads[row.thread as usize];
                let frame = |id: u32| &report.frames[id as usize];
                if thread.starts_with("capture #") {
                    let hot = |&s| is_function(frame(s), "profile_hot_leaf");
                    assert!(!row.stack.iter().any(hot));
                }
                if thread.starts_with("twin #")
                    && row.stack.windows(3).any(|s| {
                        is_function(frame(s[0]), "profile_root")
                            && is_function(frame(s[1]), "profile_caller")
                            && is_function(frame(s[2]), "profile_hot_leaf")
                    })
                {
                    *by_thread.entry(thread).or_insert(0_u64) += row.weight;
                }
            }
            eprintln!("cpu smoke nested samples by thread: {by_thread:?}");
            assert_eq!(by_thread.len(), 2);
            assert!(by_thread.values().all(|&weight| weight > 0));
            assert_eq!(
                report.samples,
                report.rows.iter().map(|r| r.weight).sum::<u64>()
            );
            drop(CpuCapture::start().unwrap());
            memory("cancelled again");
        })
        .unwrap()
        .join()
        .unwrap();
}
