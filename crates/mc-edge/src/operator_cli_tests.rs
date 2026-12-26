use super::*;

#[test]
fn game_clock_upgrade_requires_explicit_disposable_copy() {
    assert!(Cli::try_parse_from(["krasnokamen", "world", "upgrade-game-clock"]).is_err());
    let cli = Cli::try_parse_from([
        "krasnokamen",
        "world",
        "upgrade-game-clock",
        "--copy",
        "disposable",
    ])
    .unwrap();
    assert!(
        matches!(cli.command, Some(Command::World { command: WorldCommand::UpgradeGameClock { copy } }) if copy == *"disposable")
    );
}
#[test]
fn content_import_accepts_licensed_jar_or_download_and_pinned_default() {
    for source in [vec![], vec!["--download"], vec!["--from", "server.jar"]] {
        let mut args = vec!["krasnokamen", "content", "import", "--cache", "cache"];
        args.extend(source);
        let cli = Cli::try_parse_from(args).unwrap();
        let Some(Command::Content {
            command: ContentCommand::Import { version, cache, .. },
        }) = cli.command
        else {
            panic!("content import")
        };
        assert_eq!(version, mc_protocol::TARGET_RELEASE);
        assert_eq!(cache.unwrap(), PathBuf::from("cache"));
    }
    assert!(
        Cli::try_parse_from([
            "krasnokamen",
            "content",
            "import",
            "--from",
            "server.jar",
            "--download"
        ])
        .is_err()
    );
    assert!(Cli::try_parse_from(["krasnokamen", "content", "verify", "--download"]).is_err());
}

#[test]
fn offline_commands_require_exact_paths_and_global_config() {
    for name in ["import-anvil", "export-anvil"] {
        let cli = Cli::try_parse_from([
            "krasnokamen",
            "world",
            name,
            "--source",
            "source",
            "--destination",
            "destination",
            "--receipt",
            "receipt.json",
            "--config",
            "conversion.toml",
        ])
        .unwrap();
        assert_eq!(cli.config, PathBuf::from("conversion.toml"));
        let Some(Command::World { command }) = cli.command else {
            panic!("world")
        };
        let paths = match command {
            WorldCommand::ImportAnvil(paths) | WorldCommand::ExportAnvil(paths) => paths,
            WorldCommand::Census(_)
            | WorldCommand::CrashCensus(_)
            | WorldCommand::CustodyCensus(_)
            | WorldCommand::Probe(_)
            | WorldCommand::UpgradeWorldgen
            | WorldCommand::UpgradeGameClock { .. }
            | WorldCommand::Pregenerate { .. }
            | WorldCommand::Prune { .. }
            | WorldCommand::Compact => unreachable!("conversion names only"),
        };
        assert_eq!(paths.source, PathBuf::from("source"));
        assert_eq!(paths.destination, PathBuf::from("destination"));
        assert_eq!(paths.receipt, PathBuf::from("receipt.json"));
        assert!(
            Cli::try_parse_from([
                "krasnokamen",
                "world",
                name,
                "--source",
                "source",
                "--destination",
                "destination"
            ])
            .is_err()
        );
    }
    for command in ["backup", "restore"] {
        assert!(Cli::try_parse_from(["krasnokamen", command, "--world-dir", "world"]).is_err());
        let option = if command == "backup" {
            "--out"
        } else {
            "--from"
        };
        assert!(
            Cli::try_parse_from([
                "krasnokamen",
                command,
                option,
                "backup",
                "--world-dir",
                "world"
            ])
            .is_ok()
        );
    }
}

#[tokio::test]
async fn crash_census_refuses_receipt_inside_world_before_database_open() {
    let dir = tempfile::tempdir().unwrap();
    let world = dir.path().join("world");
    let native = world.join("native");
    std::fs::create_dir_all(&native).unwrap();
    let database = native.join("state.redb");
    std::fs::write(&database, b"not a redb, must remain untouched").unwrap();
    let cli = Cli::try_parse_from([
        "krasnokamen",
        "world",
        "crash-census",
        "--copy",
        world.to_str().unwrap(),
        "--receipt",
        database.to_str().unwrap(),
    ])
    .unwrap();
    let mut cfg = crate::config::EdgeConfig::default();
    cfg.data.vanilla_data_dir =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/vanilla");
    let error = format!("{:#}", run_offline(&cli, &mut cfg).await.unwrap_err());
    assert!(error.contains("receipt must be outside"), "{error}");
    assert_eq!(
        std::fs::read(database).unwrap(),
        b"not a redb, must remain untouched"
    );
}

#[test]
fn world_census_takes_source_and_receipt_only() {
    let cli = Cli::try_parse_from([
        "krasnokamen",
        "--config",
        "census.toml",
        "world",
        "census",
        "--source",
        "world",
        "--receipt",
        "census.json",
    ])
    .unwrap();
    assert_eq!(cli.config, PathBuf::from("census.toml"));
    let Some(Command::World {
        command: WorldCommand::Census(paths),
    }) = cli.command
    else {
        panic!("world census")
    };
    assert_eq!(paths.source, PathBuf::from("world"));
    assert_eq!(paths.receipt, PathBuf::from("census.json"));
    for missing in [
        vec!["--source", "world"],
        vec!["--receipt", "census.json"],
        vec![
            "--source",
            "world",
            "--receipt",
            "census.json",
            "--destination",
            "out",
        ],
    ] {
        let mut args = vec!["krasnokamen", "world", "census"];
        args.extend(missing);
        assert!(Cli::try_parse_from(args).is_err());
    }
}

#[test]
fn world_probe_takes_source_receipt_blocks_and_optional_entity() {
    let cli = Cli::try_parse_from([
        "krasnokamen",
        "--config",
        "probe.toml",
        "world",
        "probe",
        "--source",
        "world",
        "--receipt",
        "probe.json",
        "--block",
        "-574,71,320",
        "--block",
        "8,-60,8",
        "--entity",
        "00000000-0000-0000-0000-000000000040",
    ])
    .unwrap();
    assert_eq!(cli.config, PathBuf::from("probe.toml"));
    let Some(Command::World {
        command: WorldCommand::Probe(paths),
    }) = cli.command
    else {
        panic!("world probe")
    };
    assert_eq!(paths.source, PathBuf::from("world"));
    assert_eq!(paths.receipt, PathBuf::from("probe.json"));
    assert_eq!(paths.blocks, vec![[-574, 71, 320], [8, -60, 8]]);
    assert_eq!(paths.entity, Some(uuid::Uuid::from_u128(0x40)));
    for invalid in [
        vec!["--source", "world", "--receipt", "probe.json"],
        vec![
            "--source",
            "world",
            "--receipt",
            "probe.json",
            "--block",
            "1,2",
        ],
        vec![
            "--source",
            "world",
            "--receipt",
            "probe.json",
            "--block",
            "1,2,3,4",
        ],
        vec![
            "--source",
            "world",
            "--receipt",
            "probe.json",
            "--block",
            "1,two,3",
        ],
        vec![
            "--source",
            "world",
            "--receipt",
            "probe.json",
            "--block",
            "1,2,3",
            "--entity",
            "not-a-uuid",
        ],
    ] {
        let mut args = vec!["krasnokamen", "world", "probe"];
        args.extend(invalid);
        assert!(Cli::try_parse_from(args).is_err());
    }
}

#[test]
fn world_upgrade_worldgen_takes_only_the_config() {
    let cli = Cli::try_parse_from([
        "krasnokamen",
        "world",
        "upgrade-worldgen",
        "--config",
        "live.toml",
    ])
    .unwrap();
    assert_eq!(cli.config, PathBuf::from("live.toml"));
    assert!(matches!(
        cli.command,
        Some(Command::World {
            command: WorldCommand::UpgradeWorldgen
        })
    ));
    assert!(
        Cli::try_parse_from(["krasnokamen", "world", "upgrade-worldgen", "--source", "w"]).is_err()
    );
}

#[test]
fn world_pregenerate_takes_a_block_radius_and_optional_center() {
    let cli = Cli::try_parse_from([
        "krasnokamen",
        "world",
        "pregenerate",
        "--radius",
        "512",
        "--center",
        "-1024,2048",
        "--config",
        "server.toml",
    ])
    .unwrap();
    assert_eq!(cli.config, PathBuf::from("server.toml"));
    let Some(Command::World {
        command: WorldCommand::Pregenerate { radius, center },
    }) = cli.command
    else {
        panic!("world pregenerate")
    };
    assert_eq!(radius, 512);
    assert_eq!(center, Some([-1024, 2048]));

    let cli =
        Cli::try_parse_from(["krasnokamen", "world", "pregenerate", "--radius", "16"]).unwrap();
    assert!(matches!(
        cli.command,
        Some(Command::World {
            command: WorldCommand::Pregenerate {
                radius: 16,
                center: None
            }
        })
    ));

    for broken in [
        vec!["world", "pregenerate"],
        vec!["world", "pregenerate", "--radius", "0"],
        vec!["world", "pregenerate", "--radius", "16", "--center", "1"],
        vec!["world", "pregenerate", "--radius", "16", "--center", "1,"],
        vec!["world", "pregenerate", "--radius", "16", "--center", "a,b"],
        vec!["world", "pregenerate", "--radius", "16", "--source", "w"],
    ] {
        let mut args = vec!["krasnokamen"];
        args.extend(broken);
        assert!(Cli::try_parse_from(args).is_err());
    }
}

#[test]
fn world_prune_needs_a_keep_radius_and_defaults_to_never_inhabited_chunks() {
    let cli = Cli::try_parse_from([
        "krasnokamen",
        "world",
        "prune",
        "--keep-radius",
        "1024",
        "--center",
        "-64,32",
        "--dry-run",
    ])
    .unwrap();
    assert!(matches!(
        cli.command,
        Some(Command::World {
            command: WorldCommand::Prune {
                keep_radius: 1024,
                center: Some([-64, 32]),
                max_inhabited_ticks: 0,
                dry_run: true,
            }
        })
    ));
    let cli = Cli::try_parse_from([
        "krasnokamen",
        "world",
        "prune",
        "--keep-radius",
        "0",
        "--max-inhabited-ticks",
        "20",
    ])
    .unwrap();
    assert!(matches!(
        cli.command,
        Some(Command::World {
            command: WorldCommand::Prune {
                keep_radius: 0,
                center: None,
                max_inhabited_ticks: 20,
                dry_run: false,
            }
        })
    ));
    for broken in [
        vec!["world", "prune"],
        vec!["world", "prune", "--keep-radius", "-1"],
        vec![
            "world",
            "prune",
            "--keep-radius",
            "16",
            "--max-inhabited-ticks",
            "-1",
        ],
        vec!["world", "prune", "--keep-radius", "16", "--center", "1"],
    ] {
        let mut args = vec!["krasnokamen"];
        args.extend(broken);
        assert!(Cli::try_parse_from(args.clone()).is_err(), "{args:?}");
    }
    assert!(matches!(
        Cli::try_parse_from(["krasnokamen", "world", "compact"])
            .unwrap()
            .command,
        Some(Command::World {
            command: WorldCommand::Compact
        })
    ));
}

#[test]
fn serving_syntax_keeps_no_console_flag() {
    let cli =
        Cli::try_parse_from(["krasnokamen", "--config", "serve.toml", "--no-console"]).unwrap();
    assert_eq!(cli.config, PathBuf::from("serve.toml"));
    assert!(cli.no_console);
    assert!(cli.command.is_none());
    let cli = Cli::try_parse_from(["krasnokamen"]).unwrap();
    assert!(!cli.no_console);
    assert_eq!(cli.config, PathBuf::from("server.toml"));
}

#[tokio::test]
async fn offline_verify_missing_cache_reports_import_instruction_without_opening_world() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("missing-cache");
    let cli = Cli::try_parse_from([
        "krasnokamen",
        "content",
        "verify",
        "--cache",
        missing.to_str().unwrap(),
    ])
    .unwrap();
    let mut cfg = crate::config::EdgeConfig::default();
    cfg.data.world_dir = dir.path().join("world");
    let error = format!("{:#}", run_offline(&cli, &mut cfg).await.unwrap_err());
    assert!(error.contains("content import"), "{error}");
    assert!(!cfg.data.world_dir.exists());
}

#[test]
fn path_only_offline_commands_do_not_require_a_serving_config() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("missing.toml");
    for command in [
        vec!["backup", "--world-dir", "world", "--out", "backup"],
        vec!["restore", "--from", "backup", "--world-dir", "world"],
        vec!["content", "verify", "--cache", "cache"],
        vec![
            "content",
            "import",
            "--from",
            "server.jar",
            "--cache",
            "cache",
        ],
        vec![
            "profiler",
            "export",
            "--profiler-dir",
            "profiles",
            "--export",
            "export",
            "--receipt",
            "receipt.json",
        ],
        vec![
            "profiler",
            "retire",
            "--profiler-dir",
            "profiles",
            "--export",
            "export",
            "--receipt",
            "receipt.json",
            "--confirm-release",
        ],
    ] {
        let mut args = vec!["krasnokamen", "--config", missing.to_str().unwrap()];
        args.extend(command);
        assert!(load_config(&Cli::try_parse_from(args).unwrap()).is_ok());
    }
    assert!(
        load_config(
            &Cli::try_parse_from(["krasnokamen", "--config", missing.to_str().unwrap(),]).unwrap()
        )
        .is_err()
    );
    let invalid = dir.path().join("invalid.toml");
    std::fs::write(&invalid, "not toml = [").unwrap();
    let cli = Cli::try_parse_from([
        "krasnokamen",
        "--config",
        invalid.to_str().unwrap(),
        "backup",
        "--world-dir",
        "world",
        "--out",
        "backup",
    ])
    .unwrap();
    // Backup uses an existing config to verify the content and plugin identity.
    assert!(load_config(&cli).is_err());
    let cli = Cli::try_parse_from([
        "krasnokamen",
        "--config",
        invalid.to_str().unwrap(),
        "content",
        "verify",
    ])
    .unwrap();
    assert!(load_config(&cli).is_err());
    let cli = Cli::try_parse_from([
        "krasnokamen",
        "--config",
        missing.to_str().unwrap(),
        "profiler",
        "export",
        "--export",
        "export",
        "--receipt",
        "receipt.json",
    ])
    .unwrap();
    assert!(
        load_config(&cli).is_err(),
        "profiler defaults need the config that names them"
    );
    let cli = Cli::try_parse_from([
        "krasnokamen",
        "--config",
        invalid.to_str().unwrap(),
        "profiler",
        "export",
        "--profiler-dir",
        "profiles",
        "--export",
        "export",
        "--receipt",
        "receipt.json",
    ])
    .unwrap();
    assert!(load_config(&cli).is_err());
}

#[test]
fn profiler_commands_require_exact_paths_and_explicit_retirement_confirmation() {
    let cli = Cli::try_parse_from([
        "krasnokamen",
        "profiler",
        "export",
        "--export",
        "export",
        "--receipt",
        "receipt.json",
    ])
    .unwrap();
    let Some(Command::Profiler {
        command: ProfilerCommand::Export(paths),
    }) = cli.command
    else {
        panic!("profiler export")
    };
    assert!(paths.profiler_dir.is_none());
    assert_eq!(paths.export, PathBuf::from("export"));
    assert_eq!(paths.receipt, PathBuf::from("receipt.json"));
    assert!(
        Cli::try_parse_from(["krasnokamen", "profiler", "export", "--export", "export"]).is_err()
    );

    let cli = Cli::try_parse_from([
        "krasnokamen",
        "profiler",
        "retire",
        "--profiler-dir",
        "profiles",
        "--export",
        "export",
        "--receipt",
        "receipt.json",
    ])
    .unwrap();
    let Some(Command::Profiler {
        command: ProfilerCommand::Retire(paths),
    }) = cli.command
    else {
        panic!("profiler retire")
    };
    assert_eq!(paths.profiler_dir, Some(PathBuf::from("profiles")));
    assert!(!paths.confirm_release);
    assert!(
        Cli::try_parse_from([
            "krasnokamen",
            "profiler",
            "retire",
            "--export",
            "export",
            "--receipt",
            "receipt.json",
        ])
        .is_ok()
    );
}

#[cfg(unix)]
#[tokio::test]
async fn profiler_export_runs_offline_and_retirement_needs_confirmation() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("profiles");
    std::fs::create_dir(&root).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    let missing = dir.path().join("missing.toml");
    let export = dir.path().join("export");
    let receipt = dir.path().join("receipt.json");
    let export_cli = Cli::try_parse_from([
        "krasnokamen",
        "--config",
        missing.to_str().unwrap(),
        "profiler",
        "export",
        "--profiler-dir",
        root.to_str().unwrap(),
        "--export",
        export.to_str().unwrap(),
        "--receipt",
        receipt.to_str().unwrap(),
    ])
    .unwrap();
    let mut cfg = load_config(&export_cli).unwrap();
    assert!(run_offline(&export_cli, &mut cfg).await.unwrap());
    assert!(export.is_dir());
    let receipt_json: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&receipt).unwrap()).unwrap();
    assert_eq!(receipt_json["files"], 0);
    assert_eq!(receipt_json["bytes"], 0);

    let retire_cli = Cli::try_parse_from([
        "krasnokamen",
        "--config",
        missing.to_str().unwrap(),
        "profiler",
        "retire",
        "--profiler-dir",
        root.to_str().unwrap(),
        "--export",
        export.to_str().unwrap(),
        "--receipt",
        receipt.to_str().unwrap(),
    ])
    .unwrap();
    let mut cfg = load_config(&retire_cli).unwrap();
    let error = run_offline(&retire_cli, &mut cfg).await.unwrap_err();
    assert!(format!("{error:#}").contains("release"), "{error:#}");

    let confirm_cli = Cli::try_parse_from([
        "krasnokamen",
        "--config",
        missing.to_str().unwrap(),
        "profiler",
        "retire",
        "--profiler-dir",
        root.to_str().unwrap(),
        "--export",
        export.to_str().unwrap(),
        "--receipt",
        receipt.to_str().unwrap(),
        "--confirm-release",
    ])
    .unwrap();
    let mut cfg = load_config(&confirm_cli).unwrap();
    assert!(run_offline(&confirm_cli, &mut cfg).await.unwrap());
}

/// A world whose journal tail holds a block write past its durable checkpoint,
/// as left by a SIGKILL. Recovering it replays the write through the chunk
/// loader, which blocks and so must not run on an async worker.
fn world_with_unrecovered_block_write(world_dir: &std::path::Path) -> crate::config::EdgeConfig {
    let mut cfg = crate::config::EdgeConfig::default();
    cfg.data.world_dir = world_dir.to_path_buf();
    cfg.data.seed = 42;
    cfg.data.checkpoint_every_ticks = u64::MAX;
    cfg.data.vanilla_data_dir =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/vanilla");
    let config = crate::server::core_config(&cfg);
    mc_core::Core::open(config.clone())
        .expect("create world")
        .shutdown();
    let recovered =
        mc_core::native_checkpoint::recover_offline(&config).expect("recover clean world");
    let durable = recovered.manifest.tick;
    let store_uuid = recovered.reader.store_uuid();
    let registry = mc_core::registry::CoreRegistry::load(Some(&cfg.data.vanilla_data_dir))
        .expect("content registry");
    let mut journal = mc_core::journal::JournalWriter::open(
        world_dir,
        1,
        mc_core::journal::WalIdentity::new(
            store_uuid,
            mc_world::store_marker::ROOT_BRANCH,
            &registry.blocks,
        ),
    )
    .unwrap();
    journal
        .append(
            durable + 1,
            durable + 1,
            &[mc_core::journal::JournalEntry::Block {
                pos: [0, 64, 0],
                state: 1,
            }],
        )
        .expect("append journal tail");
    drop(journal);
    cfg
}

#[tokio::test(flavor = "multi_thread")]
async fn world_prune_dry_run_recovers_a_crash_journal_tail_off_the_async_worker() {
    let dir = tempfile::tempdir().unwrap();
    let world_dir = dir.path().join("world");
    let mut cfg =
        tokio::task::spawn_blocking(move || world_with_unrecovered_block_write(&world_dir))
            .await
            .unwrap();
    let cli = Cli::try_parse_from([
        "krasnokamen",
        "world",
        "prune",
        "--keep-radius",
        "16",
        "--dry-run",
    ])
    .unwrap();
    assert!(run_offline(&cli, &mut cfg).await.expect("prune dry run"));
}
