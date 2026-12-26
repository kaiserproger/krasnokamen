//! Offline operator commands, dispatched before content startup or world owners.
use std::path::PathBuf;

use clap::{Args, Parser, Subcommand};

mod crash_census_output;
mod plugin_check;

#[derive(Debug, Parser)]
#[command(name = "krasnokamen")]
pub struct Cli {
    /// Server configuration file (TOML).
    #[arg(long, global = true, default_value = "server.toml")]
    pub config: PathBuf,
    /// Disable stdin server commands (useful for services and harnesses).
    #[arg(long)]
    pub no_console: bool,
    /// Diagnostic recovery barrier: freeze autonomous simulation before the first tick.
    /// Joins, commands, plugins, chunk generation, generated-entity admission,
    /// WAL and checkpoints continue; use `tick unfreeze` to resume simulation.
    #[arg(long)]
    pub start_frozen: bool,
    /// Bench only: seed cows before accepting connections.
    #[arg(long)]
    pub bench_seed_cows: Option<usize>,
    #[command(subcommand)]
    pub command: Option<Command>,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Check the configured plugin deployment without opening a world.
    Plugin {
        #[command(subcommand)]
        command: PluginCommand,
    },
    /// Derive or validate the operator's vanilla content cache.
    Content {
        #[command(subcommand)]
        command: ContentCommand,
    },
    /// Convert a stopped world without starting the server.
    World {
        #[command(subcommand)]
        command: WorldCommand,
    },
    /// Back up a stopped native world, with a checksum manifest.
    Backup {
        #[arg(long)]
        world_dir: PathBuf,
        #[arg(long)]
        out: PathBuf,
    },
    /// Verify all backup checksums and restore into an empty world directory.
    Restore {
        #[arg(long)]
        from: PathBuf,
        #[arg(long)]
        world_dir: PathBuf,
    },
    /// Export or retire the stopped operator profiler archive with SHA-256 verification.
    Profiler {
        #[command(subcommand)]
        command: ProfilerCommand,
    },
}

#[derive(Debug, Subcommand)]
pub enum ProfilerCommand {
    /// Copy the bounded archive into a new private directory and write a verification receipt.
    Export(ProfilerExportPaths),
    /// Remove source reports only after verifying the export and explicit consumer release.
    Retire(ProfilerRetirePaths),
}

#[derive(Debug, Args)]
pub struct ProfilerExportPaths {
    /// Stopped profiler archive; defaults to config [dashboard] profiler_dir or world_dir/profiles.
    #[arg(long)]
    profiler_dir: Option<PathBuf>,
    /// New private destination directory outside the archive; must not exist.
    #[arg(long)]
    export: PathBuf,
    /// New JSON verification receipt; stays outside archive and export.
    #[arg(long)]
    receipt: PathBuf,
}

#[derive(Debug, Args)]
pub struct ProfilerRetirePaths {
    /// Stopped profiler archive; defaults to config [dashboard] profiler_dir or world_dir/profiles.
    #[arg(long)]
    profiler_dir: Option<PathBuf>,
    /// Existing private export directory whose bytes match the receipt.
    #[arg(long)]
    export: PathBuf,
    /// Existing JSON verification receipt outside archive and export.
    #[arg(long)]
    receipt: PathBuf,
    /// Confirm all consumers released the archive so its verified source files may be removed.
    #[arg(long)]
    confirm_release: bool,
}

#[derive(Debug, Subcommand)]
pub enum PluginCommand {
    /// Run isolated guest configure and init; print JSON, without applying commands.
    Check,
}

#[derive(Debug, Subcommand)]
pub enum ContentCommand {
    /// Install every supported client cache and adjacent step; requires JDK 25.
    Import {
        /// Canonical release; companions in the supported window are also installed.
        #[arg(long, default_value = mc_protocol::TARGET_RELEASE)]
        version: String,
        /// Server bundle of `--version` (protocol identity and reports).
        #[arg(long, conflicts_with = "download")]
        from: Option<PathBuf>,
        /// Server bundle of the gameplay data-pack release (26.1.2).
        #[arg(long, conflicts_with = "download")]
        gameplay_from: Option<PathBuf>,
        /// Download from Mojang (the default for each bundle not supplied).
        #[arg(long)]
        download: bool,
        #[arg(long)]
        cache: Option<PathBuf>,
    },
    /// Validate the same cache used at startup, without downloading anything.
    Verify {
        #[arg(long)]
        cache: Option<PathBuf>,
    },
}

#[derive(Debug, Subcommand)]
pub enum WorldCommand {
    /// Import modern Anvil into a new native world.
    ImportAnvil(ConversionPaths),
    /// Export a native world and journal tail into a new Anvil world.
    ExportAnvil(ConversionPaths),
    /// Count stored entities, villagers, chunks and settlements of a stopped
    /// native world from its checkpoint, read-only and without starting it.
    Census(CensusPaths),
    /// Project checkpoint plus WAL; may repair the store, so use only a disposable copy.
    #[command(hide = true)]
    CrashCensus(CrashCensusPaths),
    /// Where every entity UUID and migration transit member is at the durable
    /// boundary (checkpoint plus WAL, before any entity is restored); may
    /// repair the store, so use only a disposable copy. FAIL exits non-zero.
    #[command(hide = true)]
    CustodyCensus(CrashCensusPaths),
    /// Read exact blocks, typed container contents, stored player inventories and
    /// stored item entities of a stopped native world, read-only and without
    /// starting it. The receipt must lie outside the source.
    Probe(ProbePaths),
    /// Keep a stopped native world across a worldgen revision bump: rewrite its
    /// identity and generation records to the current revision. Existing chunks
    /// stay as generated; only not-yet-generated chunks use the new generator.
    /// Refuses when anything but the revision differs (seed comes from --config).
    UpgradeWorldgen,
    /// Convert legacy frozen clocks offline, only on a disposable stopped copy.
    /// Folds the old WAL, writes one checkpoint and archives the WAL untouched.
    UpgradeGameClock {
        #[arg(long)]
        copy: PathBuf,
    },
    /// Generate missing overworld chunks offline and store them, so joining
    /// players load them instead of waiting for worldgen. Holds the world
    /// lease; rerunning skips chunks already stored.
    Pregenerate {
        /// Radius in blocks around the center (both axes).
        #[arg(long, value_parser = parse_block_radius)]
        radius: u32,
        /// Block center `x,z`; defaults to the world spawn.
        #[arg(long, value_parser = parse_block_center, allow_hyphen_values = true)]
        center: Option<[i32; 2]>,
    },
    /// Forget overworld chunks outside a keep radius that the generator
    /// created and nobody changed, lived in or left entities in, then compact
    /// the file. Anvil-imported chunks are never pruned. A pruned chunk
    /// regenerates with the current generator when next visited. Holds the world lease.
    Prune {
        /// Chunks within this many blocks of the center are never pruned.
        #[arg(long)]
        keep_radius: u32,
        /// Block center `x,z`; defaults to the world spawn.
        #[arg(long, value_parser = parse_block_center, allow_hyphen_values = true)]
        center: Option<[i32; 2]>,
        /// Prune only chunks inhabited for at most this many ticks.
        #[arg(long, default_value_t = 0, value_parser = clap::value_parser!(i64).range(0..))]
        max_inhabited_ticks: i64,
        /// Report what would be pruned and prune nothing. Like starting the
        /// server, it first recovers an uncleanly stopped world, folding the
        /// crash journal tail into the store.
        #[arg(long)]
        dry_run: bool,
    },
    /// Rewrite chunk rows stored before compression and return free pages to
    /// the file system, shrinking `native/state.redb`. Holds the world lease.
    Compact,
}

/// Chunk pregeneration takes a block radius; zero would do nothing.
fn parse_block_radius(text: &str) -> Result<u32, String> {
    text.parse::<u32>()
        .ok()
        .filter(|radius| *radius > 0)
        .ok_or_else(|| format!("radius must be a positive block count, got {text}"))
}

fn parse_block_center(text: &str) -> Result<[i32; 2], String> {
    let (x, z) = text
        .split_once(',')
        .ok_or_else(|| format!("center must be `x,z` block coordinates, got {text}"))?;
    let parse = |value: &str, axis: char| {
        value
            .trim()
            .parse::<i32>()
            .map_err(|_| format!("center {axis} must be an integer block coordinate, got {value}"))
    };
    Ok([parse(x, 'x')?, parse(z, 'z')?])
}

fn parse_probe_block(text: &str) -> Result<[i32; 3], String> {
    let mut parts = text.split(',');
    let mut next = |axis: char| -> Result<i32, String> {
        parts
            .next()
            .ok_or_else(|| format!("block must be `x,y,z` coordinates, got {text}"))?
            .trim()
            .parse::<i32>()
            .map_err(|_| format!("block {axis} must be an integer block coordinate, got {text}"))
    };
    let x = next('x')?;
    let y = next('y')?;
    let z = next('z')?;
    if parts.next().is_some() {
        return Err(format!("block must be `x,y,z` coordinates, got {text}"));
    }
    Ok([x, y, z])
}

#[derive(Debug, Args)]
pub struct ProbePaths {
    /// Existing stopped native world, never modified.
    #[arg(long)]
    source: PathBuf,
    /// JSON receipt; must lie outside the source.
    #[arg(long)]
    receipt: PathBuf,
    /// Block to read as `x,y,z` (overworld). Repeatable.
    #[arg(
        long = "block",
        value_parser = parse_probe_block,
        required = true,
        allow_hyphen_values = true
    )]
    blocks: Vec<[i32; 3]>,
    /// Optional UUID of a stored entity to read (any dimension).
    #[arg(long)]
    entity: Option<uuid::Uuid>,
}

#[derive(Debug, Args)]
pub struct ConversionPaths {
    /// Existing stopped source, never modified.
    #[arg(long)]
    source: PathBuf,
    /// New destination; must not exist.
    #[arg(long)]
    destination: PathBuf,
    #[arg(long)]
    receipt: PathBuf,
}

#[derive(Debug, Args)]
pub struct CensusPaths {
    /// Existing stopped native world, never modified.
    #[arg(long)]
    source: PathBuf,
    /// JSON receipt; must lie outside the source.
    #[arg(long)]
    receipt: PathBuf,
}

#[derive(Debug, Args)]
pub struct CrashCensusPaths {
    /// Disposable stopped world copy; redb may repair its metadata in place.
    #[arg(long)]
    copy: PathBuf,
    /// New JSON receipt outside the copied world; existing files are never replaced.
    #[arg(long)]
    receipt: PathBuf,
}

/// The operator's configuration, or defaults when the host has none yet.
///
/// A present `--config` is never ignored: `backup` and `restore` verify a copy
/// under the plugins and content cache the file names, so dropping it would
/// judge every world saved with a deployment against an empty one. Only a
/// configuration that does not exist falls back to defaults, and only for the
/// commands that can run before an operator has created one.
pub fn load_config(cli: &Cli) -> anyhow::Result<crate::config::EdgeConfig> {
    let profiler_with_dir = matches!(
        &cli.command,
        Some(Command::Profiler {
            command: ProfilerCommand::Export(ProfilerExportPaths {
                profiler_dir: Some(_),
                ..
            })
        }) | Some(Command::Profiler {
            command: ProfilerCommand::Retire(ProfilerRetirePaths {
                profiler_dir: Some(_),
                ..
            })
        })
    );
    let result = match std::fs::read_to_string(&cli.config) {
        Ok(text) => crate::server_properties::load(&text, &cli.config),
        Err(error)
            if error.kind() == std::io::ErrorKind::NotFound
                && (matches!(
                    cli.command,
                    Some(
                        Command::Content { .. } | Command::Backup { .. } | Command::Restore { .. }
                    )
                ) || profiler_with_dir) =>
        {
            Ok(crate::config::EdgeConfig::default())
        }
        Err(error) => Err(error.into()),
    };
    if matches!(cli.command, Some(Command::Plugin { .. })) {
        result.map_err(|error| plugin_check::config_error(&cli.config, error))
    } else {
        result
    }
}

/// Content inputs for trial-restoring a backup, or the reason they are missing
/// (a host without a content cache can still copy a world; it cannot replay it).
fn verify_content(
    cfg: &mut crate::config::EdgeConfig,
) -> anyhow::Result<mc_core::config::CoreConfig> {
    crate::server::resolve_content_config(cfg)?;
    Ok(crate::server::core_config(cfg))
}

/// Returns true for a completed offline command, false for normal serving.
pub async fn run_offline(cli: &Cli, cfg: &mut crate::config::EdgeConfig) -> anyhow::Result<bool> {
    let Some(command) = &cli.command else {
        return Ok(false);
    };
    match command {
        Command::Plugin {
            command: PluginCommand::Check,
        } => plugin_check::run(cfg).await?,
        Command::Content { command } => {
            let cache = match command {
                ContentCommand::Import { cache, .. } | ContentCommand::Verify { cache } => cache,
            };
            if let Some(cache) = cache {
                cfg.data.vanilla_data_dir = cache.clone();
            }
            let search = crate::content_cache::ContentSearch::for_config(cfg)?;
            match command {
                ContentCommand::Import {
                    version,
                    from,
                    gameplay_from,
                    ..
                } => {
                    let source = |jar: &Option<PathBuf>| {
                        jar.clone().map_or(
                            crate::content_import::ContentSource::Download,
                            crate::content_import::ContentSource::LocalJar,
                        )
                    };
                    let reports = crate::content_import::import_window(
                        &crate::content_import::ImportRequest {
                            version: version.clone(),
                            source: source(from),
                            gameplay_source: source(gameplay_from),
                            cache: search.import_target(),
                        },
                    )
                    .await?;
                    for report in reports {
                        println!(
                            "content import complete: {} ({} registries, {} entries)",
                            report.cache.display(),
                            report.registries,
                            report.entries
                        );
                    }
                }
                ContentCommand::Verify { .. } => {
                    let cache = crate::content_cache::discover_content_cache(&search)?;
                    println!("content cache verified: {}", cache.root().display());
                }
            }
        }
        Command::Backup { world_dir, out } => {
            let files = crate::backup::run_backup(world_dir, out)?;
            // Books R5 G3: a backup is reported successful only after it
            // restores, so the final status is printed here, after the check.
            // Without a content cache there is nothing to replay the copy
            // against; the status then says unverified instead of implying a
            // check that did not run.
            match verify_content(cfg) {
                Ok(content) => {
                    crate::backup::verify_written_backup(out, &content)?;
                    println!(
                        "backup of {} into {} complete and verified: {files} files",
                        world_dir.display(),
                        out.display(),
                    );
                }
                Err(error) => println!(
                    "backup of {} into {} complete but NOT verified: {files} files; no content \
                     cache for recovery: {error}",
                    world_dir.display(),
                    out.display(),
                ),
            }
        }
        Command::Restore { from, world_dir } => {
            // Refuse a backup that cannot replay before copying it into place.
            match verify_content(cfg) {
                Ok(content) => crate::backup::verify_backup(from, &content)?,
                Err(error) => {
                    eprintln!("restore proceeds unverified: no content cache for recovery: {error}")
                }
            }
            crate::backup::run_restore(from, world_dir)?;
        }
        Command::World { command } => run_world(cfg, command).await?,
        Command::Profiler { command } => run_profiler(cfg, command)?,
    }
    Ok(true)
}

fn profiler_archive_root(cfg: &crate::config::EdgeConfig, flag: &Option<PathBuf>) -> PathBuf {
    flag.clone()
        .or_else(|| cfg.dashboard.profiler_dir.clone())
        .unwrap_or_else(|| cfg.data.world_dir.join("profiles"))
}

fn run_profiler(cfg: &crate::config::EdgeConfig, command: &ProfilerCommand) -> anyhow::Result<()> {
    match command {
        ProfilerCommand::Export(paths) => {
            let root = profiler_archive_root(cfg, &paths.profiler_dir);
            let receipt: crate::dashboard::profiler::archive::ExportReceipt =
                crate::dashboard::profiler::archive::export(&root, &paths.export, &paths.receipt)
                    .map_err(anyhow::Error::msg)?;
            println!(
                "profile archive exported: {} files, {} bytes; receipt {}",
                receipt.files,
                receipt.bytes,
                paths.receipt.display()
            );
        }
        ProfilerCommand::Retire(paths) => {
            let root = profiler_archive_root(cfg, &paths.profiler_dir);
            let retired: crate::dashboard::profiler::archive::RetireOutcome =
                crate::dashboard::profiler::archive::retire(
                    &root,
                    &paths.export,
                    &paths.receipt,
                    paths.confirm_release,
                )
                .map_err(anyhow::Error::msg)?;
            println!(
                "profile archive retired after verified export: {} files, {} bytes; export {}",
                retired.files,
                retired.bytes,
                paths.export.display()
            );
        }
    }
    Ok(())
}

/// Convert or maintain a stopped world. Generation, prune and compaction are
/// synchronous and their worker pools block for results, so each runs on the
/// blocking pool, never on an async worker.
async fn run_world(
    cfg: &mut crate::config::EdgeConfig,
    command: &WorldCommand,
) -> anyhow::Result<()> {
    crate::server::resolve_content_config(cfg)?;
    let config = crate::server::core_config(cfg);
    match command {
        WorldCommand::ImportAnvil(paths) => {
            mc_world_conversion::import_anvil(
                &config,
                &paths.source,
                &paths.destination,
                &paths.receipt,
            )?;
        }
        WorldCommand::ExportAnvil(paths) => {
            mc_world_conversion::export_anvil(
                &config,
                &paths.source,
                &paths.destination,
                &paths.receipt,
            )?;
        }
        WorldCommand::Census(paths) => {
            mc_world_conversion::census_native(&config, &paths.source, &paths.receipt)?;
        }
        WorldCommand::CrashCensus(paths) => {
            let output = crash_census_output::create(&paths.copy, &paths.receipt)?;
            let mut config = config.clone();
            config.world_dir = paths.copy.clone();
            let census = mc_world_conversion::crash_census(&config)?;
            serde_json::to_writer_pretty(output, &census)?;
        }
        WorldCommand::CustodyCensus(paths) => {
            let output = crash_census_output::create(&paths.copy, &paths.receipt)?;
            let mut config = config.clone();
            config.world_dir = paths.copy.clone();
            let receipt = mc_world_conversion::custody_census(&config);
            serde_json::to_writer_pretty(output, &receipt)?;
            if let Some(error) = receipt.error {
                anyhow::bail!("custody census FAIL: {error}");
            }
        }
        WorldCommand::Probe(paths) => {
            mc_world_conversion::probe_native(
                &config,
                &paths.source,
                &paths.blocks,
                paths.entity,
                &paths.receipt,
            )?;
        }
        WorldCommand::UpgradeGameClock { copy } => {
            let report = mc_world_tools::game_clock_upgrade::upgrade_game_clock(&config, copy)?;
            let archive = copy.join(format!(
                "journal-before-game-clock-{}",
                report.checkpoint_tick
            ));
            println!(
                "game-clock conversion: copy={} checkpoint={} tick={} tail_held_ticks={} H={} held_since={:?} active={} inactive={} dropped_debt={} work_normalized={} work_raw={} sleep_normalized={} sleep_raw={} archive={}",
                copy.display(),
                report.checkpoint_tick,
                report.tick,
                report.tail_held_ticks,
                report.held_ticks,
                report.held_since,
                report.active_debts,
                report.inactive_debts,
                report.dropped_debt,
                report.work_normalized,
                report.work_raw,
                report.sleep_normalized,
                report.sleep_raw,
                archive.display()
            );
        }
        WorldCommand::UpgradeWorldgen => {
            let report = mc_world_tools::worldgen_upgrade::upgrade_worldgen_revision(&config)?;
            if report.rewritten {
                println!(
                    "worldgen revision upgraded: {} -> {} (existing chunks unchanged)",
                    report.from_revision, report.to_revision
                );
            } else {
                println!(
                    "worldgen revision already current: {}; nothing changed",
                    report.to_revision
                );
            }
        }
        WorldCommand::Pregenerate { radius, center } => {
            let request = mc_world_tools::pregenerate::PregenerateRequest {
                radius: *radius,
                center: *center,
            };
            // Generation is synchronous and its worker pool blocks for
            // results, so it runs on the blocking pool, never on an
            // async worker.
            let report = tokio::task::spawn_blocking(move || {
                mc_world_tools::pregenerate::pregenerate(&config, &request, &mut |progress| {
                    let done = progress.already_stored + progress.generated;
                    let percent = if progress.chunks == 0 {
                        100.0
                    } else {
                        done as f64 * 100.0 / progress.chunks as f64
                    };
                    println!(
                        "pregenerate: {done}/{} chunks ({percent:.1}%), {} generated, \
                                 {} already stored, {:.1}s",
                        progress.chunks,
                        progress.generated,
                        progress.already_stored,
                        progress.elapsed_ms as f64 / 1000.0,
                    );
                })
            })
            .await
            .map_err(|error| anyhow::anyhow!("pregenerate task failed: {error}"))??;
            println!(
                "pregenerate complete: chunks [{},{}]..[{},{}] around block ({},{}), \
                         {} chunks, {} generated, {} already stored, {:.1}s",
                report.chunk_min[0],
                report.chunk_min[1],
                report.chunk_max[0],
                report.chunk_max[1],
                report.center[0],
                report.center[1],
                report.chunks,
                report.generated,
                report.already_stored,
                report.elapsed_ms as f64 / 1000.0,
            );
        }
        WorldCommand::Prune {
            keep_radius,
            center,
            max_inhabited_ticks,
            dry_run,
        } => {
            let request = mc_world_tools::world_maintenance::PruneRequest {
                keep_radius: *keep_radius,
                center: *center,
                max_inhabited_ticks: *max_inhabited_ticks,
                dry_run: *dry_run,
            };
            // Opening the world recovers a crash journal tail, and that
            // replay blocks on the chunk loader, which panics on an
            // async worker; run it on the blocking pool like pregenerate.
            let report = tokio::task::spawn_blocking(move || {
                mc_world_tools::world_maintenance::prune_world(&config, &request)
            })
            .await
            .map_err(|error| anyhow::anyhow!("prune task failed: {error}"))??;
            let chunks = report.chunks;
            println!(
                "prune{}: kept chunks [{},{}]..[{},{}] around block ({},{}); \
                         {} stored, {} pruned, {} kept inside the radius, {} kept inhabited, \
                         {} kept changed, {} kept not generator-made (imported or pre-provenance); \
                         file {} -> {} bytes",
                if *dry_run { " (dry run)" } else { "" },
                report.keep_chunk_min[0],
                report.keep_chunk_min[1],
                report.keep_chunk_max[0],
                report.keep_chunk_max[1],
                report.center[0],
                report.center[1],
                chunks.examined,
                chunks.pruned,
                chunks.kept_inside_rectangle,
                chunks.kept_inhabited,
                chunks.kept_changed,
                chunks.kept_not_generated,
                report.bytes_before,
                report.bytes_after,
            );
        }
        WorldCommand::Compact => {
            let report = mc_world_tools::world_maintenance::compact_world(&config)?;
            println!(
                "compact complete: {} rows repacked; file {} -> {} bytes",
                report.rewritten_rows, report.bytes_before, report.bytes_after,
            );
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "operator_cli_tests.rs"]
mod tests;
