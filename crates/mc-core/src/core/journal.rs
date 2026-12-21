//! WAL journal entries, native writer and checkpoint commit.
//! Moved verbatim from `core.rs`.

use super::*;

#[cfg(test)]
type CheckpointStageObserver = (std::path::PathBuf, Box<dyn Fn(&'static str) + Send + Sync>);
#[cfg(test)]
pub(super) static CHECKPOINT_STAGE_OBSERVERS: parking_lot::Mutex<Vec<CheckpointStageObserver>> =
    parking_lot::const_mutex(Vec::new());

#[cfg(test)]
fn checkpoint_stage(world_dir: &std::path::Path, stage: &'static str) {
    let observers = CHECKPOINT_STAGE_OBSERVERS.lock();
    for (_, observe) in observers.iter().filter(|(path, _)| path == world_dir) {
        observe(stage);
    }
}

/// Test-only hold on the journal owner's exit path: `(world_dir, entered,
/// release)`. The owner signals `entered` and waits for `release` before it
/// returns, so a test can prove a failed start joined the owner before
/// returning instead of racing its own exit.
#[cfg(test)]
pub(super) type ExitHold = (
    std::path::PathBuf,
    std::sync::mpsc::Sender<()>,
    std::sync::mpsc::Receiver<()>,
);

#[cfg(test)]
pub(super) static JOURNAL_EXIT_HOLD: parking_lot::Mutex<Option<ExitHold>> =
    parking_lot::const_mutex(None);

#[cfg(test)]
fn hold_exit(world_dir: &std::path::Path) {
    // Only this world's exit is held: other tests' owners exit normally, and the
    // lock is released before the wait.
    let taken = {
        let mut hold = JOURNAL_EXIT_HOLD.lock();
        if hold.as_ref().is_some_and(|(dir, _, _)| dir == world_dir) {
            hold.take()
        } else {
            None
        }
    };
    if let Some((_, entered, release)) = taken {
        let _ = entered.send(());
        let _ = release.recv();
    }
}

pub(super) fn retain_projected_blocks(
    skipped: &BTreeSet<[i32; 2]>,
    blocks: &mut crate::block_ticks::BlockTicksImage,
) {
    if !skipped.is_empty() {
        blocks
            .chunks
            .retain(|entry| !skipped.contains(&entry.chunk));
    }
}

/// The ACK proves native projection, not just checkpoint durability.
/// Never filter the authoritative manifest or WAL replay.
fn retain_projected_ticks(
    skipped: &BTreeSet<[i32; 2]>,
    blocks: &mut crate::block_ticks::BlockTicksImage,
    fluids: &mut crate::fluids::FluidTickCapture,
) {
    if skipped.is_empty() {
        return;
    }
    retain_projected_blocks(skipped, blocks);
    fluids.retain_projected(skipped);
}

/// One checkpoint frozen on the tick thread for the journal thread.
pub(super) struct CheckpointJob {
    pub(super) tick: u64,
    pub(super) globals: std::collections::BTreeMap<String, mc_world::native::NativeDomainRecord>,
    pub(super) dimensions: std::collections::BTreeMap<
        crate::dimensions::Dimension,
        crate::dimensions::checkpoint::Capture,
    >,
    pub(super) regions: crate::world::ChunkCapture,
    pub(super) players: Vec<CheckpointPlayerData>,
    /// Entity rows whose stored record may be stale (ADR 0020), not the image.
    pub(super) entities: std::collections::BTreeMap<(i32, i32), mc_world::anvil::EntityChunk>,
    /// Identities removed since the durable checkpoint and live in no dimension.
    pub(super) tombstones: Vec<uuid::Uuid>,
    pub(super) items: std::sync::Arc<mc_data::items::ItemRegistry>,
    pub(super) world_spawn: [i32; 3],
    pub(super) world_spawn_rotation: [f32; 2],
    pub(super) scoreboard: crate::scoreboard::Scoreboard,
    pub(super) command_storage: crate::command_storage::Storage,
    pub(super) saved_maps: std::collections::BTreeMap<i32, Arc<crate::maps::SavedMap>>,
    pub(super) bossbars: crate::bossbar::BossBars,
    pub(super) raids: crate::raids::Raids,
    pub(super) wandering_trader: crate::mob_lanes::TraderSpawner,
    pub(super) scheduled_functions: Vec<(u64, String)>,
    pub(super) datapack_selection: crate::datapacks::Selection,
    pub(super) generated_entity_claims: std::collections::BTreeSet<String>,
    pub(super) tickets: std::collections::BTreeMap<String, ([i32; 2], (u64, i32))>,
    pub(super) block_ticks: crate::block_ticks::BlockTicksImage,
    pub(super) fluid_ticks: crate::fluids::FluidTickCapture,
    hydro: crate::fluids::hydro::Hydrology,
    /// One projection for the root and every parked child at the captured cut.
    fluid_held: u64,
    pub(super) inhabited_time: Vec<crate::journal::InhabitedTimeImage>,
    pub(super) debt: Vec<crate::journal::SimDebtImage>,
    pub(super) climate: crate::weather::ClimateImage,
    pub(super) border: crate::command_border::Border,
    pub(super) difficulty: mc_survival::Difficulty,
    pub(super) default_game_mode: crate::commands::GameMode,
    pub(super) gamerules: std::collections::BTreeMap<String, String>,
    /// Dimension-local native gameplay globals: settlement records/sequence
    /// and battle history, frozen at this job's entity/checkpoint boundary.
    pub(super) gameplay: std::collections::BTreeMap<String, mc_world::native::NativeDomainRecord>,
    /// Block-log deltas since the previous capture and retention floors.
    pub(super) block_log: crate::block_log::Persist,
    /// Chunks written at which revision, or `None` when the checkpoint
    /// failed (no manifest; the journal retains everything).
    pub(super) done: std::sync::mpsc::Sender<CheckpointAck>,
    pub(super) reply: Option<std::sync::mpsc::Sender<bool>>,
}

/// Freeze checkpoint `tick` (dirty chunks by `Arc`, player/block-entity and
/// changed entity records by value) and hand it to the journal thread, which
/// writes it in write-ahead order (see [`write_checkpoint`]). Returns
/// whether a job was sent; queue admission blocks only while the bounded
/// journal queue is full, and never waits for the disk write itself.
pub(super) fn start_checkpoint(
    state: &mut TickState,
    work_tx: &std::sync::mpsc::SyncSender<JournalWork>,
    done: &std::sync::mpsc::Sender<CheckpointAck>,
    tick: u64,
) -> bool {
    start_checkpoint_with_reply(state, work_tx, done, tick, None)
}

/// The WAL can own only one inventory in an otherwise unloaded chunk. Hydrate
/// its neighbours before freezing slots or projecting the opaque container owners.
pub(crate) fn prepare_container_checkpoint(state: &mut TickState) -> bool {
    let pending_blocks = !state.world.overlay_is_empty();
    state.world.fold_checkpoint_blocks();
    if pending_blocks {
        // A signal computed from a cold overlay can lose its source before
        // redstone ever sees the column: capture admits it, ACK allows eviction.
        for chunk in state.world.pending_hydration_chunks() {
            state.block_entities.mark_chunk_dirty(chunk.pos);
        }
    }
    let materialized = state.world.materialize_checkpoint_comparator_chunks();
    if materialized {
        // Vacant-only hydration preserves newer WAL slots, including empty images.
        crate::tick::sync_chunk_block_entities(state);
    }
    let mut refused = std::collections::BTreeMap::new();
    for (x, _, z) in state.block_entities.keys() {
        let chunk = crate::boundary::ChunkPos {
            x: x.div_euclid(16),
            z: z.div_euclid(16),
        };
        if state.world.load_error(chunk).is_some() {
            *refused.entry((chunk.x, chunk.z)).or_insert(0usize) += 1;
        }
    }
    for (&(x, z), &container_records) in &refused {
        let error = state
            .world
            .load_error(crate::boundary::ChunkPos { x, z })
            .expect("counted refused container chunk");
        tracing::error!(
            tick = state.tick,
            %error,
            container_records,
            "checkpoint declined: container chunk cannot be hydrated; the journal is retained"
        );
    }
    if !materialized || !state.world.checkpoint_comparator_chunks_ready() {
        return false;
    }
    if refused.is_empty() {
        let sources = state.world.take_checkpoint_comparator_sources();
        if !sources.is_empty() {
            if !crate::redstone::settle_checkpoint_comparators(state, &sources) {
                for cell in sources {
                    state.world.mark_checkpoint_comparator_source(cell);
                }
                return false;
            }
            state.world.fold_overlay();
        }
    }
    refused.is_empty()
}

pub(super) fn start_checkpoint_with_reply(
    state: &mut TickState,
    work_tx: &std::sync::mpsc::SyncSender<JournalWork>,
    done: &std::sync::mpsc::Sender<CheckpointAck>,
    tick: u64,
    reply: Option<std::sync::mpsc::Sender<bool>>,
) -> bool {
    let capture_start = std::time::Instant::now();
    if !prepare_container_checkpoint(state)
        || !state
            .other_dimensions
            .values_mut()
            .all(|world| prepare_container_checkpoint(world))
    {
        if let Some(reply) = reply {
            let _ = reply.send(false);
        }
        return false;
    }
    // Writes from here on stamp above `tick`, so whatever this capture misses
    // stays dirty after its acknowledgement (ADR 0020).
    state.entities.checkpoint_captured(tick);
    // Compact entity records are deltas of a full image in the same tail; a
    // checkpoint stores neither the WAL's transient appearance nor a replayed
    // projectile, so the next record per body is a full image again.
    crate::journal_touched::clear_field_baselines(state);
    for world in state.other_dimensions.values_mut() {
        world.entities.checkpoint_captured(tick);
        crate::journal_touched::clear_field_baselines(world);
    }
    let (players, entities, block_entities) = changed_checkpoint_data_for(state, tick);
    let data_time = capture_start.elapsed();
    crate::campfire::checkpoint(state);
    crate::bees::checkpoint(state);
    crate::jukebox::checkpoint(state);
    crate::brewing::checkpoint(state);
    crate::sculk::checkpoint(state);
    crate::crafter::checkpoint(state);
    crate::shelf::checkpoint(state);
    crate::shulker::checkpoint(state);
    crate::redstone::containers::checkpoint(state);
    crate::end_portals::checkpoint(state);
    let owners_time = capture_start.elapsed();
    let absent_block_ticks = state.block_ticks.checkpoint(&mut state.world, tick);
    let fluid_held = state.tick_control.held_since_open();
    let scheduler_time = capture_start.elapsed();
    let mut regions = state.world.capture_dirty(&block_entities);
    let chunks_time = capture_start.elapsed();
    state
        .world
        .capture_scheduled_block_ticks(&mut regions, absent_block_ticks);
    state
        .world
        .capture_scheduled_fluid_ticks(&mut regions, &state.fluid_ticks);
    let absent_time = capture_start.elapsed();
    let dimensions = crate::dimensions::checkpoint::capture(state, tick);
    let tombstones = checkpoint_tombstones(state);
    let dimensions_time = capture_start.elapsed();
    let refused: Vec<&crate::world::RefusedChunk> = regions
        .refused()
        .iter()
        .chain(
            dimensions
                .values()
                .flat_map(|capture| capture.regions.refused()),
        )
        .collect();
    let blocked = regions.load_error().or_else(|| {
        dimensions
            .values()
            .find_map(|capture| capture.regions.load_error())
    });
    if let Some(error) = blocked {
        tracing::error!(
            tick,
            %error,
            chunks = %refused.iter().map(|chunk| chunk.to_string()).collect::<Vec<_>>().join("; "),
            "checkpoint declined: a chunk cannot be written and holds unsaved state; the journal is retained"
        );
        if let Some(reply) = reply {
            let _ = reply.send(false);
        }
        return false;
    }
    if !refused.is_empty() {
        // The checkpoint commits without these chunks: their stored records
        // stay byte-identical and they stay refused until repaired.
        tracing::error!(
            tick,
            count = refused.len(),
            chunks = %refused
                .iter()
                .map(|error| error.to_string())
                .collect::<Vec<_>>()
                .join("; "),
            "checkpoint skipped quarantined chunks; repair required"
        );
    }
    let job = CheckpointJob {
        tick,
        globals: state
            .native_globals
            .iter()
            .filter(|(name, _)| {
                name.as_str() != "plugins"
                    && !name.starts_with("hydro/")
                    && !name.starts_with("fluid_ticks/")
            })
            .map(|(name, record)| (name.clone(), record.clone()))
            .collect(),
        dimensions,
        regions,
        players,
        entities,
        tombstones,
        items: std::sync::Arc::clone(&state.registry.items),
        world_spawn: state.world.world_spawn(),
        world_spawn_rotation: state.world.world_spawn_rotation(),
        scoreboard: state.scoreboard.clone(),
        command_storage: state.command_storage.clone(),
        saved_maps: state.maps.records.clone(),
        bossbars: state.bossbars.clone(),
        raids: state.raids.clone(),
        wandering_trader: state.trader_spawner,
        scheduled_functions: state.datapacks.image(),
        datapack_selection: state.datapacks.selection().clone(),
        generated_entity_claims: state.generated_entity_claims.clone(),
        tickets: checkpoint_tickets(state, tick),
        block_ticks: state.block_ticks.image(),
        fluid_ticks: state.fluid_ticks.capture(),
        hydro: state.world.hydro.capture(),
        fluid_held,
        inhabited_time: state.world.inhabited_checkpoint(tick),
        debt: state.world.debt_checkpoint(tick),
        climate: crate::weather::ClimateImage::capture(state),
        border: state.border,
        difficulty: state.difficulty,
        default_game_mode: state.default_game_mode,
        gamerules: state
            .gamerules
            .iter()
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect(),
        gameplay: match crate::settlements::persistence::checkpoint_rows(state, tick) {
            Ok(mut rows) => {
                match crate::battle::persistence::checkpoint_rows(state, tick) {
                    Ok(battle) => rows.extend(battle),
                    Err(error) => {
                        tracing::error!(tick, %error, "battle checkpoint declined; journal retained");
                        if let Some(reply) = reply {
                            let _ = reply.send(false);
                        }
                        return false;
                    }
                }
                rows
            }
            Err(error) => {
                tracing::warn!(tick, %error, "settlement checkpoint skipped; journal retained");
                if let Some(reply) = reply {
                    let _ = reply.send(false);
                }
                return false;
            }
        },
        block_log: crate::block_log::checkpoint(state),
        done: done.clone(),
        reply,
    };
    if std::env::var("MC_CORE_PHASE_LOG").is_ok() {
        eprintln!(
            "checkpoint capture ms: tick={} data={:.2} owners={:.2} scheduler={:.2} chunks={:.2} absent={:.2} dimensions={:.2} job={:.2}",
            tick,
            data_time.as_secs_f64() * 1000.0,
            (owners_time - data_time).as_secs_f64() * 1000.0,
            (scheduler_time - owners_time).as_secs_f64() * 1000.0,
            (chunks_time - scheduler_time).as_secs_f64() * 1000.0,
            (absent_time - chunks_time).as_secs_f64() * 1000.0,
            (dimensions_time - absent_time).as_secs_f64() * 1000.0,
            (capture_start.elapsed() - dimensions_time).as_secs_f64() * 1000.0,
        );
    }
    work_tx.send(JournalWork::Checkpoint(Box::new(job))).is_ok()
}

/// Freeze durable ticket post-images on the same tick thread as all world domains.
pub(crate) fn checkpoint_tickets(
    state: &TickState,
    tick: u64,
) -> std::collections::BTreeMap<String, ([i32; 2], (u64, i32))> {
    state
        .tickets
        .iter()
        .filter(|(owner, _)| !owner.starts_with("krasnokamen:portal:"))
        .map(|(owner, (centre, radius))| (owner.clone(), ([centre.x, centre.z], (tick, *radius))))
        .collect()
}

pub(super) fn player_journal_entry(
    uuid: String,
    record: &crate::journal::ReplayPlayer,
    previous: Option<&crate::journal::ReplayPlayer>,
    tick: u64,
) -> JournalEntry {
    JournalEntry::Player {
        uuid,
        opaque_player_fields: record.opaque_player_fields.clone(),
        statistics: Box::new(record.statistics.clone()),
        advancement_progress: previous
            .is_none_or(|old| !Arc::ptr_eq(&old.advancement_progress, &record.advancement_progress))
            .then(|| Arc::clone(&record.advancement_progress)),
        unlocked_recipes: previous
            .is_none_or(|old| !Arc::ptr_eq(&old.unlocked_recipes, &record.unlocked_recipes))
            .then(|| Arc::clone(&record.unlocked_recipes)),
        dimension: record.dimension,
        pos: record.pos,
        yaw: record.yaw,
        pitch: record.pitch,
        health: record.health,
        food: record.food,
        saturation: record.saturation,
        exhaustion: record.exhaustion,
        air: record.air,
        experience_level: record.experience_level,
        experience_progress: record.experience_progress,
        experience_total: record.experience_total,
        game_mode: record.game_mode,
        selected: record.selected,
        inventory: record.inventory.clone(),
        carried: record.carried.clone(),
        grid: record.grid.clone(),
        respawn: record.respawn,
        respawn_dimension: record.respawn_dimension,
        respawn_forced: record.respawn_forced,
        respawn_yaw: record.respawn_yaw,
        respawn_pitch: record.respawn_pitch,
        active_effects: record.active_effects.clone(),
        current_impulse_impact_pos: record.current_impulse_impact_pos,
        fall_flying: record.fall_flying,
        enchantment_seed: record.enchantment_seed,
        enchantment_offer_seed: record.enchantment_offer_seed,
        warden_warning: record.warden_warning,
        burn_ticks: record.burn_ticks,
        fire_contact_ticks: record.fire_contact_ticks,
        portal: record.portal,
        tick,
    }
}

fn furnace_image_matches(
    live: Option<&mc_inventory::furnace::FurnaceState>,
    baseline: Option<&crate::journal::FurnaceImage>,
) -> bool {
    match (live, baseline) {
        (None, None) => true,
        (
            Some(live),
            Some(crate::journal::FurnaceImage {
                lit_remaining,
                lit_total,
                cook_progress,
                cook_total,
                recipes_used,
            }),
        ) => {
            live.properties() == [*lit_remaining, *lit_total, *cook_progress, *cook_total]
                && &live.recipes_used == recipes_used
        }
        _ => false,
    }
}

/// Build journal entries for one committed tick (absolute post-images).
pub(crate) fn journal_entries_for_tick(
    state: &mut TickState,
    output: &TickOutput,
) -> Result<Vec<JournalEntry>, CoreError> {
    let fluid_held = state.tick_control.held_since_open();
    journal_dimension(
        state,
        output,
        fluid_held,
        state.tick_control.runs_normally(),
    )
}

fn journal_dimension(
    state: &mut TickState,
    output: &TickOutput,
    fluid_held: u64,
    running: bool,
) -> Result<Vec<JournalEntry>, CoreError> {
    let start = std::time::Instant::now();
    // A block write whose chunk's storage admission already failed is never
    // persisted; journaling the tick's write-list entry would let replay apply
    // a block without its owner once the storage is repaired. Fail before any
    // state is mutated; the tick owner turns this into a halt before the send.
    if let Some(change) = output.changes.blocks.iter().find(|change| {
        state
            .world
            .write_refused(change.position.x, change.position.z)
    }) {
        return Err(CoreError::Storage(format!(
            "block write into refused chunk ({}, {}): state {}",
            change.position.x, change.position.z, change.state
        )));
    }
    // Classify item births/crossings before entity_images advances the
    // existing WAL baselines (restored items already have a baseline).
    crate::abstract_sim::cancel_external_writes(state);
    let mut entries = Vec::new();
    crate::plugin::journal(state, &mut entries);
    crate::settlements::starter_chest::journal_entries(state, &mut entries);
    // Native gameplay owners always ride an explicit Dimension envelope,
    // including Overworld. Child ticks extend the raw images and the existing
    // child wrap below supplies their envelope.
    let mut settlement_entries = Vec::new();
    crate::settlements::persistence::journal_entries(state, output.tick, &mut settlement_entries);
    crate::battle::persistence::journal_entries(state, &mut settlement_entries)?;
    if state.dimension == crate::dimensions::Dimension::Overworld {
        if !settlement_entries.is_empty() {
            entries.push(JournalEntry::Dimension {
                dimension: state.dimension,
                entries: settlement_entries,
            });
        }
    } else {
        entries.extend(settlement_entries);
    }
    state.block_ticks.journal_entries(&mut entries);
    state
        .fluid_ticks
        .journal(&mut entries, output.tick, fluid_held)?;
    state.journal_scan.atmosphere.project_clocks(
        u64::from(running),
        state.dimension,
        state.journaled_climate,
    );
    state.world.hydro.journal(
        output.tick,
        &mut state.journal_scan.atmosphere,
        &mut entries,
    )?;
    state.world.journal_inhabited_time(&mut entries);
    state.world.journal_crop_yields(&mut entries);
    crate::end_fight::journal(state, &mut entries);
    crate::raids::journal(state, &mut entries);
    crate::mob_lanes::journal(state, &mut entries);
    state.datapacks.journal(&mut entries);
    if state.dimension == crate::dimensions::Dimension::Overworld
        && std::mem::take(&mut state.gamerules_dirty)
    {
        entries.push(JournalEntry::GameRules {
            values: state
                .gamerules
                .iter()
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect(),
        });
    }
    let climate = crate::weather::ClimateImage::capture(state);
    if state.dimension == crate::dimensions::Dimension::Overworld
        && state.journaled_climate != Some(climate)
    {
        entries.push(JournalEntry::Climate { value: climate });
        state.journaled_climate = Some(climate);
    }
    if state.journaled_border != Some(state.border) {
        entries.push(JournalEntry::Border {
            value: state.border,
        });
        state.journaled_border = Some(state.border);
    }
    if state.dimension == crate::dimensions::Dimension::Overworld
        && state.journaled_difficulty != Some(state.difficulty)
    {
        entries.push(JournalEntry::Difficulty {
            value: state.difficulty,
        });
        state.journaled_difficulty = Some(state.difficulty);
    }
    if state.dimension == crate::dimensions::Dimension::Overworld
        && state.journaled_default_game_mode != Some(state.default_game_mode)
    {
        entries.push(JournalEntry::DefaultGameMode {
            value: state.default_game_mode,
        });
        state.journaled_default_game_mode = Some(state.default_game_mode);
    }
    for claim in std::mem::take(&mut state.new_generated_entity_claims) {
        entries.push(JournalEntry::GeneratedEntityClaim { claim });
    }
    if state.dimension == crate::dimensions::Dimension::Overworld
        && std::mem::take(&mut state.scoreboard_dirty)
    {
        entries.push(JournalEntry::Scoreboard {
            value: state.scoreboard.clone(),
        });
    }
    if state.dimension == crate::dimensions::Dimension::Overworld
        && std::mem::take(&mut state.command_storage_dirty)
    {
        entries.push(JournalEntry::CommandStorage {
            value: crate::command_storage::encode(&state.command_storage),
        });
    }
    if state.dimension == crate::dimensions::Dimension::Overworld
        && std::mem::take(&mut state.bossbars_dirty)
    {
        entries.push(JournalEntry::Bossbars {
            value: state.bossbars.to_bytes(),
        });
    }
    if state.dimension == crate::dimensions::Dimension::Overworld {
        for id in std::mem::take(&mut state.maps.dirty) {
            entries.push(JournalEntry::SavedMap {
                id,
                value: Arc::clone(&state.maps.records[&id]),
            });
        }
    }
    // Removals precede final storage images: a replacement at the same cell
    // must clear its old family without deleting the newly installed entity.
    let mut removed = std::mem::take(&mut state.block_entity_removed);
    removed.extend(
        state
            .world
            .take_block_entity_removals()
            .into_iter()
            .map(|pos| (pos.x, pos.y, pos.z)),
    );
    removed.sort_unstable();
    removed.dedup();
    for (x, y, z) in removed {
        state.journaled_block_entities.remove(&(x, y, z));
        entries.push(JournalEntry::RemoveBlockEntity {
            pos: [x, y, z],
            tick: output.tick,
        });
    }
    // Block-entity post-images (absolute) for containers whose custody was
    // touched since the last batch and whose contents differ from their last
    // journaled image (equality stays the arbiter).
    for cell in state.block_entities.take_journal_touched() {
        let Some(live) = state.block_entities.get(&cell) else {
            state.journaled_block_entities.remove(&cell);
            continue;
        };
        if let Some((slots, furnace)) = state.journaled_block_entities.get(&cell)
            && furnace_image_matches(live.furnace.as_ref(), furnace.as_ref())
            && &live.slots == slots
        {
            continue;
        }
        let image = (live.slots.clone(), live.furnace_image());
        entries.push(JournalEntry::BlockEntity {
            pos: [cell.0, cell.1, cell.2],
            slots: image.0.clone(),
            furnace: image.1.clone(),
            tick: output.tick,
        });
        state.journaled_block_entities.insert(cell, image);
    }
    for change in &output.changes.blocks {
        entries.push(JournalEntry::Block {
            pos: block_pos_array(change.position),
            state: change.state,
        });
    }
    let mut opaque = std::mem::take(&mut state.opaque_changes);
    // Keep the latest owner image for a cell. Timer-only owners deliberately
    // leave the chunk's wire/checkpoint image stale until capture.
    opaque.reverse();
    opaque.sort_by_key(|(pos, _)| (pos.x, pos.y, pos.z));
    opaque.dedup_by_key(|(pos, _)| (pos.x, pos.y, pos.z));
    for (pos, staged) in opaque {
        let live = state
            .world
            .chunk(crate::boundary::ChunkPos {
                x: pos.x.div_euclid(16),
                z: pos.z.div_euclid(16),
            })
            .and_then(|chunk| chunk.block_entities.get(&pos));
        // Presence fences removed storage, not timer values: replacing a live
        // owner image with older cached NBT would roll retained timers back.
        let nbt = match (staged, live) {
            (Some(bytes), Some(_)) => Some(bytes),
            (_, live) => live.cloned(),
        };
        entries.push(JournalEntry::OpaqueBlockEntity {
            pos: block_pos_array(pos),
            nbt,
        });
    }
    crate::block_log::journal(state, output.tick, &mut entries);
    // Player post-images whose durable fields (inventory, selected, vitals
    // incl. xp, game mode, position) differ from the last journaled one.
    // The open menu's grid/cursor fold back via close semantics at journal
    // time: journal the state as if closed.
    state
        .journaled_players
        .retain(|id, _| state.players.contains_key(id));
    let ids: Vec<EntityId> = state.players.keys().copied().collect();
    for id in ids {
        let Some(mut record) = player_record(state, id, 0, false) else {
            continue;
        };
        let statistics = &state.players[&id].statistics;
        if let Some(previous) = state.journaled_players.get_mut(&id)
            && record.eq_except_statistics(previous)
        {
            let changes = statistics.changes_since(&previous.statistics);
            let timers = (statistics.timers() != previous.statistics.timers())
                .then_some(statistics.timers());
            if !changes.is_empty() || timers.is_some() {
                previous.statistics.apply_changes(&changes);
                if let Some(timers) = timers {
                    previous.statistics.apply_timers(timers);
                }
                entries.push(JournalEntry::Statistics {
                    uuid: state
                        .entities
                        .slot_of_any(id)
                        .map(|slot| state.entities.row(slot).uuid.to_string())
                        .unwrap_or_default(),
                    changes,
                    timers,
                    tick: output.tick,
                });
            }
            continue;
        }
        record.statistics = statistics.clone();
        let previous = state.journaled_players.get(&id);
        let uuid = state
            .entities
            .slot_of_any(id)
            .map(|slot| state.entities.row(slot).uuid.to_string())
            .unwrap_or_default();
        entries.push(player_journal_entry(uuid, &record, previous, output.tick));
        state.journaled_players.insert(id, record);
    }
    // Leave freezes timers and closes menu custody before removing the live
    // player. Its final postimage must enter this WAL batch, not wait for a
    // checkpoint while the previous connected anchor keeps accruing time.
    for uuid in std::mem::take(&mut state.left_players) {
        if let Some(record) = state.offline_players.get(&uuid)
            && record.tick == output.tick
        {
            entries.push(player_journal_entry(
                uuid.to_string(),
                record,
                None,
                output.tick,
            ));
        }
    }
    let entities_start = std::time::Instant::now();
    crate::journal_touched::entity_images(state, output, &mut entries);
    let entities_end = std::time::Instant::now();
    for id in &output.changes.entities_removed {
        // Wire removals include intermediate dimension departures. A same-tick
        // return has live custody here again and must keep its final image.
        if state.entities.slot_of(*id).is_some() {
            continue;
        }
        entries.push(JournalEntry::RemoveEntity {
            id: entity_id_int(*id),
            tick: output.tick,
        });
    }
    crate::chunk_tickets::journal(state, output.tick, &mut entries);
    for (dimension, world) in &mut state.other_dimensions {
        let child_output = output
            .snapshot
            .dimensions
            .get(dimension)
            .expect("every resident dimension publishes in the same tick");
        entries.push(JournalEntry::Dimension {
            dimension: *dimension,
            entries: journal_dimension(world, child_output, fluid_held, running)?,
        });
    }
    state.world.journal_debt(&mut entries);
    state.journal_scan.times.before_entities = entities_start - start;
    state.journal_scan.times.after_entities = entities_end.elapsed();
    Ok(entries)
}

/// Work for the native writer thread, the single redb writer. FIFO, so
/// generated baselines stay ordered with checkpoints.
pub(super) enum NativeWork {
    /// Commit a checkpoint whose WAL coverage the journal thread already gated
    /// (`Err`: the gate failed, so nothing is written and the job reports failure).
    /// The plugin mirror is the journal thread's FIFO image frozen at `job.tick`.
    Checkpoint {
        job: Box<CheckpointJob>,
        plugins: Result<Box<crate::plugin::PluginState>, CoreError>,
    },
    /// Commit generated baselines (Immediate). `wake` carries the answer
    /// channel and the queue wake built by the owner: the writer answers through
    /// it, and any drop of this job (refusal, unwind, closed writer queue) also
    /// answers as closed and wakes the owner, which withholds later `Append`s
    /// until that answer arrives.
    RequireGenerated {
        chunks: Box<crate::world::ChunkCapture>,
        wake: BaselineWake,
    },
    /// Copy the last committed checkpoint and the WAL after it (hot backup).
    Backup { job: BackupJob, through: u64 },
    /// Explicit orderly termination, queued after the final journal flush.
    Shutdown,
}

/// One baseline handoff, owned by the owner from the moment it is queued: the
/// answer channel and the wake travel inside the job, so a job that is never
/// executed (the writer stopped or closed its queue) still closes `done` and
/// wakes the owner when it is dropped.
pub(super) struct BaselineWake {
    done: Option<std::sync::mpsc::Sender<Result<(), CoreError>>>,
    signal: Option<std::sync::mpsc::SyncSender<JournalWork>>,
    serial: u64,
}

impl BaselineWake {
    /// Sends the commit result on the job's own channel; the wake follows from
    /// the guard's drop, so the answer is already final when it arrives.
    fn answer(&mut self, result: Result<(), CoreError>) {
        if let Some(done) = self.done.take() {
            let _ = done.send(result);
        }
    }
}

impl Drop for BaselineWake {
    fn drop(&mut self) {
        // Close the answer channel first: a dropped, never-executed job must
        // read as a closed (failed) answer, never as a pending one.
        self.done.take();
        let Some(signal) = self.signal.take() else {
            return;
        };
        // A full queue means the owner is draining it and will see the closed
        // answer on its next receive check; a lost wake is always recovered
        // because `done` is closed before this send is attempted.
        let _ = signal.try_send(JournalWork::BaselineDurable {
            serial: self.serial,
        });
    }
}

/// Longest hold of the owner's tick queue while a generated baseline waits
/// behind an in-flight checkpoint: work received meanwhile keeps its arrival
/// order and is published only after that baseline is durable. Past this many
/// held items the original blocking wait applies, so the hold's memory stays
/// bounded even for payload-free batches.
///
/// Sized from the measured checkpoint window rather than a round number: a
/// redb checkpoint commit that parks a baseline behind it took 10.8-16.6 s on
/// the owner host under load (CheckpointJoinStall DESIGN.md:17 and
/// receipts/Perf1M/LAPTOP-R3k-4-REPORT.md:10; it grows with load), so the wait
/// needs room for a few hundred ticks. 1024 items is ~144 s at the report's
/// ~7.3 TPS and 51 s at a saturated 20 TPS: far beyond the longest measured
/// window, with a hard item bound so the hold can never grow without limit.
/// Payload bytes stay under `JOURNAL_QUEUE_BYTES`; empty batches are priced at
/// the item bound only, i.e. tens of KiB.
pub(super) const JOURNAL_HOLD_LIMIT: usize = 1024;

/// Drain adjacent idle ticks into the current frame. Each empty dimension
/// envelope carries no post-image, so replay only needs the covered interval.
/// Stop at the first different item: checkpoints, generated baselines, backup
/// fences and non-idle appends keep their FIFO position. An idle tick can
/// still carry a plugin clock ACK; keep it until the covering frame publishes.
fn extend_idle_append(
    work_rx: &std::sync::mpsc::Receiver<JournalWork>,
    pending: &mut std::collections::VecDeque<JournalWork>,
    entries: &[JournalEntry],
    mut last: u64,
    mut reserved: usize,
    limit: u64,
    grouped_acks: &mut Vec<(u64, std::sync::mpsc::Sender<u64>)>,
) -> (u64, usize) {
    for _ in 1..limit {
        let Some(work) = pending.pop_front().or_else(|| work_rx.try_recv().ok()) else {
            break;
        };
        match work {
            JournalWork::Append {
                tick_lo,
                tick_hi,
                entries: next,
                plugin_ack,
                reserved: bytes,
            } if tick_lo == tick_hi
                && last.checked_add(1) == Some(tick_lo)
                && entries.len() == next.len()
                && entries.iter().zip(&next).all(|(a, b)| {
                    matches!(
                        (a, b),
                        (
                            JournalEntry::Dimension { dimension: a, .. },
                            JournalEntry::Dimension { dimension: b, entries },
                        ) if a == b && entries.is_empty()
                    )
                }) =>
            {
                last = tick_hi;
                reserved += bytes;
                if let Some(ack) = plugin_ack {
                    grouped_acks.push((tick_hi, ack));
                }
            }
            barrier => {
                pending.push_front(barrier);
                break;
            }
        }
    }
    (last, reserved)
}

/// Journal thread: owns WAL appends and their fsyncs, and gates each
/// checkpoint's WAL coverage. Checkpoint jobs arrive FIFO behind the appends of
/// every tick they cover, so the gate only has to confirm coverage (see
/// [`write_checkpoint`]). The multi-second redb commit runs on a second thread
/// ([`native_writer_loop`]), so `Append`s are not parked behind it unless a
/// generated baseline arrives while it is committing: the owner then keeps
/// draining the tick queue into a bounded hold and publishes nothing from it
/// until the baseline is durable, so crash ordering is unchanged while the tick
/// keeps enqueueing. That wait is the writer's own answer arriving in the same
/// queue, so nothing here polls or sleeps. The function returns only after that
/// thread has drained, so a shutdown still completes the final checkpoint.
pub(super) fn journal_loop(
    world_dir: &std::path::Path,
    store: Arc<mc_world::native::NativeStore>,
    work_rx: std::sync::mpsc::Receiver<JournalWork>,
    mut writer: JournalWriter,
    budget: &JournalBudget,
    initial_manifest: CheckpointManifest,
    mut plugins: crate::plugin::PluginState,
) {
    // Tick of the last committed checkpoint, published by the native writer
    // before it acknowledges. In normal running a gate only follows the previous
    // checkpoint's ACK (`checkpoint_in_flight`), so it reads that tick. A
    // shutdown may start its final checkpoint with one still in flight; the gate
    // then reads an older tick. The writer's verified startup interval and
    // contiguous append coverage keep that gate independent of pruned files.
    let committed_tick = std::sync::atomic::AtomicU64::new(initial_manifest.tick);
    // Constant for the writer's lifetime: every batch this process appends and
    // every batch it verifies is bound to the opened store and palette.
    let wal_identity = writer.identity();
    // Set by the native writer after a panic; the journal side then halts exactly
    // like an append failure.
    let native_failed = std::sync::atomic::AtomicBool::new(false);
    std::thread::scope(|scope| {
        // Owned by this closure: returning drops the receiver at once (before the
        // scope joins the native writer), so the tick's next `send` fails instead of
        // blocking behind an in-flight commit.
        let work_rx = work_rx;
        // Returning on any path closes the budget, waking a tick thread parked
        // in `reserve` so it halts like a failed `send`.
        let _close = crate::journal_budget::CloseOnDrop(budget);
        let (native_tx, native_rx) = std::sync::mpsc::channel::<NativeWork>();
        std::thread::Builder::new()
            .name("mc-core-native".to_owned())
            .spawn_scoped(scope, || {
                native_writer_loop(
                    world_dir,
                    store,
                    native_rx,
                    &committed_tick,
                    &native_failed,
                    initial_manifest,
                    wal_identity,
                );
            })
            .expect("spawn native checkpoint writer");
        // Fail-closed journal: once an append fails, the WAL has a hole no
        // later fsync can fill. Return (dropping our receiver) so the tick
        // loop's next `work_tx.send` fails — the existing channel carries the
        // failure to the tick owner, which halts (no more commits, no more
        // publishes, Disconnect to all). No retry worker: the hole is
        // unfillable.
        let mut pending: std::collections::VecDeque<JournalWork> =
            std::collections::VecDeque::new();
        let mut grouped_acks = Vec::new();
        // Identifies each baseline handoff so its durability wake is matched to
        // the hold that waits for it.
        let mut next_baseline_serial: u64 = 0;
        loop {
            let held = pending.pop_front();
            let draining = held.is_some();
            let work = match held {
                Some(work) => work,
                None => match work_rx.recv() {
                    Ok(work) => work,
                    Err(_) => break,
                },
            };
            if native_failed.load(std::sync::atomic::Ordering::Acquire) {
                tracing::error!("native checkpoint writer died; world halting (fail closed)");
                return;
            }
            match work {
                JournalWork::Append {
                    tick_lo,
                    mut tick_hi,
                    entries,
                    plugin_ack,
                    mut reserved,
                } => {
                    let first_tick_hi = tick_hi;
                    // During shutdown no producer can refill the slots we
                    // take here, so grouping cannot grow the crash-loss tail.
                    // Never wait to fill a group or move the directory fsync.
                    if budget.is_closed()
                        && tick_lo == tick_hi
                        && entries.iter().all(|entry| {
                            matches!(entry, JournalEntry::Dimension { entries, .. } if entries.is_empty())
                        })
                    {
                        (tick_hi, reserved) = extend_idle_append(
                            &work_rx,
                            &mut pending,
                            &entries,
                            tick_hi,
                            reserved,
                            writer.ticks_until_flush(),
                            &mut grouped_acks,
                        );
                    }
                    #[cfg(test)]
                    tracing::trace!(target: "server_wal", tick_hi, held_items = pending.len());
                    if let Err(error) = writer.append(tick_lo, tick_hi, &entries) {
                        tracing::error!(tick_lo, tick_hi, error = %stop::Chain(&error), "journal append failed; world halting (fail closed)");
                        return;
                    }
                    for entry in &entries {
                        if let JournalEntry::Plugins { value } = entry {
                            plugins.apply_delta(value);
                        }
                    }
                    if let Some(ack) = plugin_ack {
                        let _ = ack.send(first_tick_hi);
                    }
                    for (tick, ack) in grouped_acks.drain(..) {
                        let _ = ack.send(tick);
                    }
                    #[cfg(test)]
                    if let Some((root, observer)) = JOURNAL_APPEND_OBSERVER
                        .lock()
                        .expect("journal append observer")
                        .as_ref()
                        && root == world_dir
                    {
                        if let Err(error) = writer.flush() {
                            tracing::error!(tick_hi, error = %stop::Chain(&error), "journal flush failed; world halting (fail closed)");
                            return;
                        }
                        observer(tick_hi, &entries);
                    }
                    budget.release(reserved);
                    // Reuse the slot freed by this held append. Leaving the
                    // received work at the tail keeps later durability fences
                    // in order and gives the producer room while WAL advances.
                    if draining && let Ok(queued) = work_rx.try_recv() {
                        pending.push_back(queued);
                    }
                }
                JournalWork::Checkpoint(job) => {
                    let gate = writer.gate(
                        committed_tick.load(std::sync::atomic::Ordering::Acquire),
                        job.tick,
                    );
                    #[cfg(test)]
                    checkpoint_stage(
                        world_dir,
                        if gate.is_ok() {
                            "wal_gated"
                        } else {
                            "gate_refused"
                        },
                    );
                    let plugins = match gate {
                        Ok(()) => Ok(Box::new(plugins.clone())),
                        // A coverage hole refuses this checkpoint only: the
                        // appended batches stay durable, nothing is pruned and
                        // the world keeps serving (drilled contract). The
                        // native writer logs the refusal and answers with a
                        // negative ACK.
                        Err(crate::journal::GateError::Hole(error)) => Err(error),
                        // A journal fsync/tail failure means durability is no
                        // longer provable. No retry: return, which drops the
                        // queue and halts the tick owner.
                        Err(crate::journal::GateError::Io(error)) => {
                            tracing::error!(
                                tick = job.tick,
                                error = %stop::Chain(&error),
                                "journal gate fsync failed; world halting (fail closed)"
                            );
                            return;
                        }
                    };
                    if native_tx
                        .send(NativeWork::Checkpoint { job, plugins })
                        .is_err()
                    {
                        tracing::error!(
                            cause = "native writer channel closed",
                            "journal checkpoint handoff failed; world halting"
                        );
                        return;
                    }
                }
                JournalWork::Backup(job) => match writer.flush() {
                    // Everything appended so far is durable; the native writer
                    // copies it behind every earlier checkpoint commit.
                    Ok(()) => {
                        let through = writer.covered_through().unwrap_or(0);
                        if native_tx.send(NativeWork::Backup { job, through }).is_err() {
                            tracing::error!(
                                cause = "native writer channel closed",
                                "journal backup handoff failed; world halting"
                            );
                            return;
                        }
                    }
                    // The WAL directory fsync failed, so the backup could copy a
                    // tail that is not durable, and the journal can no longer
                    // promise durability at all. Report to the console command,
                    // then halt instead of retrying the fsync. A COPY error
                    // stays local to its backup job (see `NativeWork::Backup`).
                    Err(error) => {
                        tracing::error!(
                            error = %stop::Chain(&error),
                            "journal flush before backup failed; world halting (fail closed)"
                        );
                        let _ = job.reply.send(Err(error));
                        return;
                    }
                },
                JournalWork::RequireGenerated { capture, wake } => {
                    let (done, durable) = std::sync::mpsc::channel();
                    let serial = next_baseline_serial;
                    next_baseline_serial += 1;
                    // The guard is built here, so a job the writer never runs
                    // (queue closed, writer dead behind a checkpoint) closes
                    // `done` and wakes this queue when it drops instead of
                    // leaving the hold to wait for a tick item that may never
                    // come.
                    if native_tx
                        .send(NativeWork::RequireGenerated {
                            chunks: capture,
                            wake: BaselineWake {
                                done: Some(done),
                                signal: Some(wake),
                                serial,
                            },
                        })
                        .is_err()
                    {
                        tracing::error!("required baseline handoff failed; world halting");
                        return;
                    }
                    // The sole native writer may still be committing an earlier
                    // checkpoint, so this baseline can take seconds. Keep the
                    // tick's queue draining into `pending` instead of parking it:
                    // every held job was queued after the baseline, keeps its
                    // arrival order, and is published only after the baseline is
                    // durable, so the crash ordering (baseline before dependent
                    // WAL) is unchanged. Held appends keep their budget
                    // reservations, and the hold itself is bounded by
                    // JOURNAL_HOLD_LIMIT items; past it the original blocking wait
                    // applies. The wait itself is the writer's own answer: it
                    // lands in this queue as `BaselineDurable`, so there is no
                    // polling interval anywhere.
                    let mut outcome: Option<Result<(), CoreError>> = None;
                    loop {
                        if pending.len() >= JOURNAL_HOLD_LIMIT {
                            outcome = durable.recv().ok();
                            break;
                        }
                        match work_rx.recv() {
                            Ok(JournalWork::BaselineDurable { serial: answer })
                                if answer == serial =>
                            {
                                // The writer sends the result on `done` first, so
                                // this receive cannot block on it.
                                outcome = durable.recv().ok();
                                break;
                            }
                            Ok(work) => {
                                match durable.try_recv() {
                                    // The answer is already in: an earlier hold
                                    // released by the item limit left this wake
                                    // queued. Publish `work` after the baseline.
                                    Ok(result) => {
                                        pending.push_back(work);
                                        outcome = Some(result);
                                        break;
                                    }
                                    Err(std::sync::mpsc::TryRecvError::Empty) => {
                                        if native_failed.load(std::sync::atomic::Ordering::Acquire)
                                        {
                                            tracing::error!(
                                                "native checkpoint writer died; world halting (fail closed)"
                                            );
                                            return;
                                        }
                                        pending.push_back(work);
                                        #[cfg(test)]
                                        tracing::trace!(target: "server_wal", held_before_durability = pending.len());
                                    }
                                    // The writer died without answering: halt with
                                    // the baseline withheld, as before.
                                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                                        pending.push_back(work);
                                        break;
                                    }
                                }
                            }
                            Err(_) => {
                                // The tick's queue closed: finish the original
                                // wait, then report a missing answer as failure.
                                outcome = durable.recv().ok();
                                break;
                            }
                        }
                    }
                    match outcome {
                        Some(Ok(())) => {}
                        outcome => {
                            tracing::error!(
                                ?outcome,
                                "required generated baseline not durable; WAL withheld, world halting"
                            );
                            return;
                        }
                    }
                }
                JournalWork::BaselineDurable { serial } => {
                    // Nothing holds that handoff here: its answer already
                    // travelled on the job's own channel, so the wake is only
                    // useful to the hold that waits for it.
                    tracing::trace!(serial, "baseline durability wake outside its hold");
                }
                JournalWork::Shutdown => {
                    if let Err(error) = writer.flush() {
                        tracing::error!(error = %stop::Chain(&error), "journal final flush failed");
                        return;
                    }
                    if native_tx.send(NativeWork::Shutdown).is_err() {
                        tracing::error!(
                            cause = "native writer channel closed",
                            "journal shutdown handoff failed"
                        );
                        return;
                    }
                    tracing::info!(cause = "shutdown requested", "core journal owner stopped");
                    return;
                }
            }
        }
        tracing::error!(
            cause = "tick work channel closed",
            "core journal owner stopped"
        );
    });
    // Test-only: hold the exit so a failed start's join is measurable.
    #[cfg(test)]
    hold_exit(world_dir);
}

/// Native writer thread: the single redb writer for checkpoints and generated
/// baselines. In normal running at most one checkpoint is outstanding
/// (`checkpoint_in_flight`) and at most one baseline batch, because the journal
/// owner waits for each; shutdown may add a final checkpoint and more baselines,
/// which this FIFO drains before the journal scope exits. Only a successful
/// Immediate commit permits pruning batches wholly covered by that newly
/// durable checkpoint.
///
/// A panic in one job fails closed: the job reports failure on `done`/`reply`,
/// `native_failed` makes the journal side halt, and this thread stops.
pub(super) fn native_writer_loop(
    world_dir: &std::path::Path,
    store: Arc<mc_world::native::NativeStore>,
    work_rx: std::sync::mpsc::Receiver<NativeWork>,
    committed_tick: &std::sync::atomic::AtomicU64,
    native_failed: &std::sync::atomic::AtomicBool,
    initial_manifest: CheckpointManifest,
    wal_identity: crate::journal::WalIdentity,
) {
    // The current complete manifest is the recovery/pruning authority.
    let mut prev_manifest = initial_manifest;
    let mut block_log = crate::block_log::Backlog::default();
    let mut clean_close = false;
    loop {
        let work = match work_rx.recv() {
            Ok(work) => work,
            Err(_) => {
                clean_close = true;
                break;
            }
        };
        let notify = match &work {
            NativeWork::Checkpoint { job, .. } => Some((job.done.clone(), job.reply.clone())),
            NativeWork::RequireGenerated { .. }
            | NativeWork::Backup { .. }
            | NativeWork::Shutdown => None,
        };
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            run_native_work(
                work,
                &NativeWorld {
                    world_dir,
                    store: &store,
                    wal_identity,
                },
                committed_tick,
                native_failed,
                &mut prev_manifest,
                &mut block_log,
            )
        }));
        if let Ok(std::ops::ControlFlow::Break(cause)) = outcome {
            tracing::info!(cause, "native checkpoint writer stopped");
            break;
        }
        if let Err(payload) = outcome {
            tracing::error!(
                panic = stop::panic_message(&*payload),
                "native checkpoint writer panicked; world halting (fail closed)"
            );
            if let Some((done, reply)) = notify {
                let _ = done.send(None);
                if let Some(reply) = reply {
                    let _ = reply.send(false);
                }
            }
            native_failed.store(true, std::sync::atomic::Ordering::Release);
            break;
        }
    }
    // Drop every job this writer will never run. A baseline job's guard closes
    // its answer and wakes the journal owner when it is dropped, so a baseline
    // queued behind a job that stopped the writer fails closed at once instead
    // of leaving the owner's hold waiting for a tick item that may never come.
    while let Ok(work) = work_rx.try_recv() {
        drop(work);
    }
    if clean_close {
        tracing::error!(
            cause = "journal work channel closed",
            "native checkpoint writer stopped"
        );
    }
}

/// The world the native writer works on: the directory and store it writes,
/// and the WAL identity this writer's frames carry.
#[derive(Clone, Copy)]
pub(super) struct NativeWorld<'a> {
    pub world_dir: &'a std::path::Path,
    pub store: &'a mc_world::native::NativeStore,
    pub wal_identity: crate::journal::WalIdentity,
}

pub(super) fn run_native_work(
    work: NativeWork,
    world: &NativeWorld<'_>,
    committed_tick: &std::sync::atomic::AtomicU64,
    native_failed: &std::sync::atomic::AtomicBool,
    prev_manifest: &mut CheckpointManifest,
    block_log: &mut crate::block_log::Backlog,
) -> std::ops::ControlFlow<&'static str> {
    let NativeWorld {
        world_dir,
        store,
        wal_identity,
    } = *world;
    match work {
        NativeWork::Shutdown => return std::ops::ControlFlow::Break("shutdown requested"),
        NativeWork::Checkpoint { mut job, plugins } => {
            let started = std::time::Instant::now();
            // Block-log rows join the table before the commit that may prune
            // their WAL; a failed write keeps them queued for the next job.
            block_log.absorb(std::mem::take(&mut job.block_log));
            let written = plugins.and_then(|plugins| {
                let store = job
                    .regions
                    .store()
                    .ok_or_else(|| CoreError::Storage("checkpoint has no native store".into()))?;
                block_log.write(store, job.regions.registry(), &job.items)?;
                commit_checkpoint(world_dir, &job, &plugins, prev_manifest)
            });
            let committed = written.is_ok();
            match &written {
                Ok((_, _, io)) => {
                    tracing::info!(
                        tick = job.tick,
                        total_ms = started.elapsed().as_millis() as u64,
                        chunk_ms = io.chunk_micros / 1000,
                        entity_ms = io.entity_micros / 1000,
                        db_commit_ms = io.commit_micros / 1000,
                        entities_visited = io.entities_visited,
                        rewritten_entities = io.rewritten_entities,
                        entity_payload_bytes = io.entity_payload_bytes,
                        rewritten_chunks = io.rewritten_chunks,
                        chunk_payload_bytes = io.chunk_payload_bytes,
                        sections_encoded = io.sections_encoded,
                        section_records_written = io.section_records_written,
                        "checkpoint committed"
                    );
                }
                Err(error) => {
                    tracing::warn!(tick = job.tick, %error, "checkpoint skipped; journal retained");
                }
            }
            // Books R4-P1: the marker must be durable before the ACK and before
            // any covered WAL batch is pruned. A marker failure is a durability
            // failure: report the checkpoint as failed and halt the writer.
            let mut durable = committed;
            if durable {
                match write_checkpoint_marker(
                    world_dir,
                    store,
                    wal_identity.branch,
                    prev_manifest.tick,
                ) {
                    Ok(()) => {
                        committed_tick
                            .store(prev_manifest.tick, std::sync::atomic::Ordering::Release);
                    }
                    Err(error) => {
                        tracing::error!(
                            tick = prev_manifest.tick,
                            error = %stop::Chain(&error),
                            "checkpoint marker write failed; no ACK, no WAL prune, world halting (fail closed)"
                        );
                        durable = false;
                        native_failed.store(true, std::sync::atomic::Ordering::Release);
                    }
                }
            }
            let CheckpointJob {
                tick,
                mut block_ticks,
                mut fluid_ticks,
                dimensions,
                done,
                reply,
                ..
            } = *job;
            let ack = (if durable { written.ok() } else { None }).map(
                |(written, mut child_written, _)| {
                    retain_projected_ticks(
                        &prev_manifest.unprojected_tick_chunks,
                        &mut block_ticks,
                        &mut fluid_ticks,
                    );
                    let dimensions = dimensions
                        .into_iter()
                        .map(|(dimension, mut capture)| {
                            retain_projected_ticks(
                                &prev_manifest.dimensions[&dimension].unprojected_tick_chunks,
                                &mut capture.block_ticks,
                                &mut capture.fluid_ticks,
                            );
                            (
                                dimension,
                                crate::dimensions::checkpoint::Ack {
                                    written: child_written
                                        .remove(&dimension)
                                        .expect("completed dimension write"),
                                    block_ticks: capture.block_ticks,
                                    fluid_ticks: capture.fluid_ticks,
                                },
                            )
                        })
                        .collect();
                    (tick, written, block_ticks, fluid_ticks, dimensions)
                },
            );
            #[cfg(test)]
            let positive_ack = ack.is_some();
            #[cfg(test)]
            checkpoint_stage(world_dir, "before_ack");
            #[cfg(test)]
            let ack_sent = done.send(ack).is_ok();
            #[cfg(not(test))]
            let _ = done.send(ack);
            #[cfg(test)]
            checkpoint_stage(
                world_dir,
                if !ack_sent {
                    "ack_receiver_closed"
                } else if positive_ack {
                    "ack_some_sent"
                } else {
                    "ack_none_sent"
                },
            );
            if let Some(reply) = reply {
                let _ = reply.send(durable);
            }
            if durable {
                prune_batches_through(&world_dir.join("journal"), prev_manifest.tick);
                #[cfg(test)]
                checkpoint_stage(world_dir, "pruned");
            } else if committed {
                // A committed checkpoint whose marker is not durable cannot be
                // acknowledged or pruned; stop the writer (fail closed).
                return std::ops::ControlFlow::Break("checkpoint marker not durable");
            }
        }
        NativeWork::RequireGenerated { chunks, mut wake } => {
            // The same sole native writer performs an Immediate baseline
            // commit before the journal owner can append its dependent edits.
            // `answer` sends the result on the owner's channel and the guard's
            // drop then wakes the owner's queue, so a refusal and an unwind
            // both release the hold and the answer is final when it arrives.
            let result = chunks.fill_generated();
            wake.answer(result);
        }
        NativeWork::Backup { job, through } => {
            let started = std::time::Instant::now();
            let result = crate::hot_backup::copy_world(
                world_dir,
                &job.out,
                &mut store.snapshot_reader(),
                prev_manifest.tick,
                through,
                wal_identity,
            );
            match &result {
                Ok(backup) => tracing::info!(
                    checkpoint_tick = backup.checkpoint_tick,
                    wal_tick = backup.wal_tick,
                    files = backup.files.len(),
                    total_ms = started.elapsed().as_millis() as u64,
                    "hot backup copied"
                ),
                Err(error) => tracing::warn!(%error, "hot backup failed"),
            }
            let _ = job.reply.send(result);
        }
    }
    std::ops::ControlFlow::Continue(())
}

/// Gate the WAL, commit every dimension/domain in one Immediate native txn,
/// without acknowledging or pruning the captured revisions here.
pub(super) fn write_checkpoint(
    world_dir: &std::path::Path,
    job: &CheckpointJob,
    plugins: &crate::plugin::PluginState,
    writer: &mut JournalWriter,
    prev_manifest: &mut CheckpointManifest,
) -> Result<CheckpointWrite, CoreError> {
    writer.gate(prev_manifest.tick, job.tick)?;
    let written = commit_checkpoint(world_dir, job, plugins, prev_manifest)?;
    let store = job
        .regions
        .store()
        .ok_or_else(|| CoreError::Storage("checkpoint has no native store".into()))?;
    write_checkpoint_marker(
        world_dir,
        store,
        writer.identity().branch,
        prev_manifest.tick,
    )?;
    Ok(written)
}

/// Durably publish `(store id, branch, checkpoint tick)` after the native
/// commit and before the checkpoint is acknowledged or its WAL is pruned (Books
/// R4-P1). `branch` is the writer's own, so a restored copy stays on the branch
/// its restore minted. A failure here is reported as a failed checkpoint by
/// every caller.
pub(super) fn write_checkpoint_marker(
    world_dir: &std::path::Path,
    store: &mc_world::native::NativeStore,
    branch: [u8; 8],
    tick: u64,
) -> Result<(), CoreError> {
    #[cfg(test)]
    if FAIL_CHECKPOINT_MARKER.lock().is_ok_and(|mut armed| {
        armed
            .iter()
            .position(|dir| dir == world_dir)
            .map(|index| armed.remove(index))
            .is_some()
    }) {
        return Err(CoreError::Storage(
            "injected checkpoint marker failure".to_owned(),
        ));
    }
    mc_world::store_marker::write(world_dir, store.store_uuid(), branch, tick)
        .map_err(|error| CoreError::Storage(format!("checkpoint marker: {error}")))
}

/// Native commit of a checkpoint whose WAL coverage is already gated durable.
pub(super) fn commit_checkpoint(
    _world_dir: &std::path::Path,
    job: &CheckpointJob,
    plugins: &crate::plugin::PluginState,
    prev_manifest: &mut CheckpointManifest,
) -> Result<CheckpointWrite, CoreError> {
    let written = job.regions.written();
    #[cfg(test)]
    {
        let delay = DELAY_CHECKPOINT_COMMIT
            .lock()
            .as_ref()
            .filter(|(dir, _)| *dir == _world_dir)
            .map(|(_, delay)| *delay);
        if let Some(delay) = delay {
            std::thread::sleep(delay);
        }
    }
    #[cfg(test)]
    if PANIC_CHECKPOINT_COMMIT
        .lock()
        .take_if(|dir| dir.as_path() == _world_dir)
        .is_some()
    {
        panic!("injected native writer panic");
    }
    #[cfg(test)]
    checkpoint_stage(_world_dir, "before_native_commit");
    #[cfg(test)]
    if FAIL_CHECKPOINT_AFTER_REGIONS.lock().is_ok_and(|mut armed| {
        armed
            .iter()
            .position(|dir| dir == _world_dir)
            .map(|index| armed.remove(index))
            .is_some()
    }) {
        return Err(CoreError::Storage("injected checkpoint failure".to_owned()));
    }
    let mut globals = job.globals.clone();
    let dimensions = crate::dimensions::checkpoint::images(
        &job.dimensions,
        job.tick,
        job.fluid_held,
        &mut globals,
    )?;
    let dimension_written = job
        .dimensions
        .iter()
        .map(|(&dimension, capture)| (dimension, capture.regions.written()))
        .collect();
    let mut merged = prev_manifest.players.clone();
    for player in job
        .players
        .iter()
        .chain(job.dimensions.values().flat_map(|world| &world.players))
    {
        merged.insert(player.uuid.clone(), job.tick);
    }
    let manifest = CheckpointManifest {
        tick: job.tick,
        domain_versions: crate::native_checkpoint::domain_versions(),
        dimensions,
        players: merged,
        world_spawn: Some(job.world_spawn),
        world_spawn_rotation: job.world_spawn_rotation,
        generated_entity_claims: job.generated_entity_claims.clone(),
        tickets: job.tickets.clone(),
        block_ticks: job.block_ticks.clone(),
        fluid_ticks: job.fluid_ticks.image().store(
            crate::dimensions::Dimension::Overworld,
            job.tick,
            job.fluid_held,
            &mut globals,
        )?,
        hydro: job.hydro.store(
            crate::dimensions::Dimension::Overworld,
            job.tick,
            &mut globals,
        )?,
        unprojected_tick_chunks: job.regions.unprojected_tick_chunks(),
        inhabited_time: job.inhabited_time.clone(),
        debt: job.debt.clone(),
        climate: Some(job.climate),
        border: job.border,
        difficulty: job.difficulty,
        default_game_mode: job.default_game_mode,
        gamerules: job.gamerules.clone(),
        end_fight: None,
        raids: Some(job.raids.clone()),
        wandering_trader: Some(job.wandering_trader),
        scheduled_functions: job.scheduled_functions.clone(),
        datapack_selection: Some(job.datapack_selection.clone()),
    };
    crate::native_checkpoint::validate_manifest(&manifest)?;
    // Per-record settlement rows ride the same atomic native transaction.
    // Tombstones are row deletions: drop checkpoint rows the WAL removed.
    for (key, row) in &job.gameplay {
        globals.insert(key.clone(), row.clone());
    }
    for key in crate::settlements::persistence::stale_rows(&globals, &job.gameplay) {
        globals.remove(&key);
    }
    // This runs only on the journal thread (or startup before tick ownership).
    // FIFO processing freezes the mirror at exactly job.tick: later appends
    // cannot be applied until this complete native transaction returns.
    globals.insert(
        "plugins".into(),
        crate::native_checkpoint::record(
            job.tick,
            serde_json::to_vec(plugins).map_err(|e| CoreError::Storage(e.to_string()))?,
        ),
    );
    globals.insert(
        "checkpoint".into(),
        crate::native_checkpoint::record(
            job.tick,
            serde_json::to_vec(&manifest).map_err(|e| CoreError::Storage(e.to_string()))?,
        ),
    );
    globals.insert(
        "scoreboard".into(),
        crate::native_checkpoint::tag_record(job.tick, &job.scoreboard.to_nbt())?,
    );
    globals.insert(
        "command_storage".into(),
        crate::native_checkpoint::tag_record(
            job.tick,
            &crate::command_storage::to_tag(&job.command_storage),
        )?,
    );
    globals.insert(
        "bossbars".into(),
        crate::native_checkpoint::tag_record(job.tick, &job.bossbars.to_nbt())?,
    );
    crate::maps::checkpoint(&job.saved_maps, job.tick, &mut globals)?;
    crate::native_checkpoint::refresh_metadata(&mut globals, &manifest)?;
    let extras = globals
        .get("conversion_extras")
        .ok_or_else(|| CoreError::Storage("missing native conversion extras".into()))?;
    crate::native_checkpoint::decode_tag(extras, "conversion_extras")?;
    for record in globals.values_mut() {
        record.captured_tick = job.tick;
    }
    let players = crate::native_checkpoint::encode_players(
        job.players
            .iter()
            .chain(job.dimensions.values().flat_map(|capture| &capture.players)),
        &job.items,
        job.tick,
    )?;
    let entities = std::iter::once((crate::dimensions::Dimension::Overworld, &job.entities))
        .chain(
            job.dimensions
                .iter()
                .map(|(&dimension, capture)| (dimension, &capture.entities)),
        )
        .flat_map(|(dimension, chunks)| {
            crate::native_checkpoint::entity_snapshots(dimension, chunks, &job.items, job.tick)
        })
        .chain(
            job.tombstones
                .iter()
                .map(|&uuid| Ok(crate::native_checkpoint::entity_tombstone(uuid, job.tick))),
        )
        .map(|entity| entity.map_err(|e| mc_world::native::NativeError::Source(e.to_string())));
    let store = job
        .regions
        .store()
        .ok_or_else(|| CoreError::Storage("checkpoint has no native store".into()))?;
    let io = store
        .commit_checkpoint_stream(
            mc_world::native::NativeCheckpoint {
                tick: job.tick,
                previous_tick: prev_manifest.tick,
                chunks: &[],
                entities: &[],
                players: &players,
                globals: &globals,
            },
            |write| {
                for capture in std::iter::once(&job.regions)
                    .chain(job.dimensions.values().map(|capture| &capture.regions))
                {
                    capture
                        .visit_native(|snapshot| {
                            write(snapshot).map_err(|error| CoreError::Storage(error.to_string()))
                        })
                        .map_err(|error| {
                            mc_world::native::NativeError::Source(error.to_string())
                        })?;
                }
                Ok(())
            },
            entities,
            job.regions.registry(),
            &job.items,
        )
        .map_err(|e| CoreError::Storage(e.to_string()))?;
    #[cfg(test)]
    checkpoint_stage(_world_dir, "native_committed");
    #[cfg(test)]
    if FAIL_CHECKPOINT_AFTER_NATIVE_COMMIT
        .lock()
        .ok()
        .and_then(|mut armed| armed.take_if(|dir| *dir == _world_dir))
        .is_some()
    {
        return Err(CoreError::Storage(
            "injected crash after native commit before acknowledgement".into(),
        ));
    }
    *prev_manifest = manifest;
    Ok((written, dimension_written, io))
}
