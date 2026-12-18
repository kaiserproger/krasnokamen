use super::*;

// Keep the first auto-save in flight until the owner stops. In the 198 arm
// this lets the second frame run continuously, with no second Join or clock edit.
fn drive(
    state: TickState,
    config: &CoreConfig,
    budget: Arc<JournalBudget>,
    arena: &Arena,
) -> Vec<JournalWork> {
    let start = state.tick;
    let game = state.tick_control.game_ticks(start);
    let death = state.other_dimensions[&End].end_fight.death_ticks;
    let frames = u64::from(200 - death);
    let (input, input_rx) = mpsc_channel(1);
    let (tick_broadcast, mut published) = broadcast::channel(2);
    let (outbox_tx, outbox) = mpsc::channel();
    let (shutdown, shutdown_rx) = mpsc::channel();
    let (work_tx, work) = mpsc::sync_channel(0);
    let publication: KnockbackPublication = Arc::new(parking_lot::RwLock::new(Arc::default()));
    let terrain = Dimension::ALL.map(|dim| {
        let world = if dim == Overworld {
            &state.world
        } else {
            &state.other_dimensions[&dim].world
        };
        Arc::new(crate::terrain::TerrainSource::new(
            world.chunk_source(),
            String::new(),
        ))
    });
    let halt = Arc::new(std::sync::OnceLock::new());
    let channels = TickChannels {
        checkpoint_every: config.checkpoint_every_ticks,
        pause_when_empty_seconds: config.pause_when_empty_seconds,
        input_rx,
        spawn_rx: mpsc_channel(1).1,
        ticket_rx: mpsc_channel(1).1,
        moderation_selector_rx: mpsc_channel(1).1,
        outbox: OutboxSender::new(
            outbox_tx,
            Arc::new(OutboxBudget::new(config.outbox_queue_bytes)),
        ),
        outbox_stall: StallWatch::new(crate::config::OUTBOX_STALL_LIMIT),
        tick_broadcast,
        knockback_publication: Arc::clone(&publication),
        timing_broadcast: broadcast::channel(1).0,
        #[cfg(unix)]
        tick_health: None,
        pause_state: tokio::sync::watch::channel(None).0,
        work_tx,
        journal_budget: budget,
        unlocked_sessions: Arc::new(session_mirror::SessionMirror::new()),
        halt_reason: Arc::clone(&halt),
        shutdown_rx,
        checkpoint_rx: mpsc::channel().1,
        backup_rx: mpsc::channel().1,
        terrain,
        input_log: None,
    };
    input.try_send(join(RETURN)).unwrap();
    if frames == 1 {
        shutdown.send(()).unwrap();
    }
    let owner = std::thread::spawn(move || tick_loop(state, channels));
    let mut fifo = Vec::new();
    let mut gate = None;
    let mut appends = 0;
    let mut captures = 0;
    loop {
        let item = work
            .recv_timeout(LIMIT)
            .expect("owner failed before shutdown");
        match &item {
            JournalWork::Append {
                tick_lo,
                tick_hi,
                entries,
                ..
            } => {
                appends += 1;
                assert!(appends <= frames);
                assert_eq!((*tick_lo, *tick_hi), (start + appends, start + appends));
                if appends == 2 {
                    assert!(gate.is_some());
                    shutdown.send(()).unwrap();
                    drop(gate.take());
                }
                let wal = entries
                    .iter()
                    .find_map(|e| match e {
                        JournalEntry::Dimension {
                            dimension: End,
                            entries,
                        } => Some(entries),
                        _ => None,
                    })
                    .expect("End WAL");
                let active = appends == frames;
                assert!(wal.iter().any(|e| matches!(e,JournalEntry::EndFight {value} if value.death_ticks == death + appends as u16 && value.dragon_killed == active)));
                let BlockPos { x, y, z } = arena.chest;
                assert!(!wal.iter().any(|e| matches!(e, JournalEntry::Block {pos,..} | JournalEntry::RemoveBlockEntity {pos,..} if *pos == [x,y,z])));
                for p in &arena.basin {
                    assert_eq!(wal.iter().any(|e| matches!(e, JournalEntry::Block {pos,state} if *pos == [p.x,p.y,p.z] && *state == arena.portal)),active,"basin WAL {p:?}");
                }
            }
            JournalWork::Checkpoint(job) => {
                captures += 1;
                assert!(job.reply.is_none());
                assert_eq!(job.tick, start + if captures == 1 { 1 } else { frames });
                if captures == 1 && frames == 2 {
                    // Publication T is done. The zero-depth FIFO blocks T+1 on
                    // Append before its publication write lock; arm Stop there.
                    gate = Some(publication.try_read_for(LIMIT).unwrap());
                }
            }
            JournalWork::RequireGenerated { .. } => {}
            JournalWork::Shutdown => {
                fifo.push(item);
                break;
            }
            _ => panic!("unexpected journal item from tick owner"),
        }
        fifo.push(item);
    }
    owner.join().unwrap();
    assert_eq!(halt.get(), None);
    assert_eq!((appends, captures), (frames, 2), "automatic then shutdown");
    for ordinal in 1..=frames {
        let output = published.try_recv().unwrap();
        let end = output.in_dimension(End).unwrap();
        assert_eq!(end.tick, start + ordinal);
        assert_eq!(output.snapshot.game_time, game + ordinal);
        assert_eq!(end.snapshot.game_time, game + ordinal);
        let visitor = end
            .snapshot
            .player_roster
            .iter()
            .find(|p| p.uuid == PLAYER)
            .unwrap();
        assert_eq!((visitor.connection, visitor.game_mode), (RETURN, 0));
        assert_eq!(
            end.snapshot.entities.get(visitor.entity).unwrap().uuid,
            PLAYER
        );
        if ordinal == 1 {
            assert!(!end.snapshot.chunks.iter().any(|c| c.pos == CENTER));
            assert!(!end.changes.chunks_loaded.contains(&CENTER));
            let (tick, _, messages) = outbox.try_recv().unwrap();
            assert_eq!(tick, output.tick);
            assert!(messages.iter().any(|(c,events)| *c == RETURN && events.iter().any(|e| matches!(e,
                PlayerChange::Joined {entity,dimension:End,position,game_mode:0,..} if *entity == visitor.entity && *position == arena.arrival))));
        }
        assert!(!end.changes.blocks.iter().any(|b| b.position == arena.chest));
        for &p in &arena.basin {
            assert_eq!(
                end.changes
                    .blocks
                    .iter()
                    .any(|b| b.position == p && b.state == arena.portal),
                ordinal == frames,
                "portal update {p:?}"
            );
        }
        eprintln!(
            "frame={} tick={} game={} center_resident={} changes={} basin={} opened={}",
            death + ordinal as u16,
            end.tick,
            output.snapshot.game_time,
            end.snapshot.chunks.iter().any(|chunk| chunk.pos == CENTER),
            end.changes.blocks.len(),
            arena.basin.len(),
            ordinal == frames
        );
    }
    assert!(matches!(
        published.try_recv(),
        Err(broadcast::error::TryRecvError::Closed)
    ));
    fifo
}

pub(super) fn check(death: u16) {
    let directory = tempfile::tempdir().unwrap();
    let mut config = CoreConfig::new(directory.path().to_owned(), 42);
    config.vanilla_data_dir = Some(
        std::env::var_os("KRASNOKAMEN_CONTENT_CACHE")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../data/vanilla")
            }),
    );
    config.view_distance = 2;
    config.simulation_distance = 2;
    config.checkpoint_every_ticks = 1;
    let registry = Arc::new(recovery_registry(&config).unwrap());
    let arena = prepare(&config, &registry, death);
    let drill = open(&config, &registry);
    let start = drill.state.tick;
    let end = &drill.state.other_dimensions[&End];
    let fight = &end.end_fight;
    assert_eq!(
        (fight.phase, fight.death_ticks, fight.exit_portal),
        (crate::end_fight::Phase::Dying, death, arena.center)
    );
    assert!(fight.initialized && !fight.dragon_killed);
    let dragon = end
        .entities
        .slot_of_uuid(fight.dragon_uuid.unwrap())
        .unwrap();
    assert!(end.entities.body(dragon).alive && crate::end_fight::is_dragon(end, dragon));
    let saved = &end.offline_players[&PLAYER];
    assert_eq!(
        (saved.dimension, saved.game_mode, saved.pos),
        (End, 0, arena.arrival)
    );
    assert!(saved.health > 0.0 && end.players.is_empty() && end.tickets.is_empty());
    assert!(
        end.desired_chunks().is_empty()
            && end.world.resident_count() == 0
            && end.world.overlay_is_empty()
    );
    assert!(!end.require_plugin_login && end.block_entities.is_empty());
    let store = fixture_store(&config).unwrap();
    assert!(
        arena.disk(
            &store.checkpoint_reader().unwrap(),
            &drill.state.registry,
            false
        ),
        "named inventory missing before Join"
    );
    eprintln!(
        "schema={} revision={} pre={start} dying={death} podium={:?} chest={:?} cold=true",
        mc_world::native::NATIVE_PROTOTYPE_SCHEMA,
        mc_worldgen::WORLDGEN_REVISION,
        arena.center,
        arena.chest
    );
    let plugins = drill.state.plugins.clone();
    let budget = Arc::new(JournalBudget::new(JOURNAL_QUEUE_BYTES));
    let selected = Arc::clone(&drill.state.registry);
    let fifo = drive(drill.state, &config, Arc::clone(&budget), &arena);
    let writer = drill.writer.unwrap();
    let (tx, rx) = journal_work_channel();
    let mut n = 0;
    let mut images = Vec::new();
    std::thread::scope(|scope| {
        let root = directory.path();
        let store = &store;
        scope.spawn(move || {
            journal_loop(
                root,
                Arc::clone(store),
                rx,
                writer,
                &budget,
                drill.manifest,
                plugins,
            )
        });
        for mut item in fifo {
            match &mut item {
                JournalWork::RequireGenerated { wake, .. } => *wake = tx.clone(),
                JournalWork::Checkpoint(job) => {
                    n += 1;
                    let tick = job.tick;
                    let capture = &job.dimensions[&End];
                    let fight = capture.end_fight.as_ref().unwrap();
                    let active = n == 2 || death == 199;
                    assert_eq!(
                        (fight.death_ticks, fight.dragon_killed, fight.exit_portal),
                        (if active { 200 } else { 199 }, active, arena.center)
                    );
                    let written = capture.regions.written();
                    let mut frozen = None;
                    capture
                        .regions
                        .visit_native(|image| {
                            if image.effective.pos == CENTER {
                                frozen = Some(arena.intact(image.effective));
                            }
                            Ok(())
                        })
                        .unwrap();
                    if active {
                        assert!(frozen.is_some(), "activation missing from frozen image");
                    }
                    // The owner has exited. Observe its actual writer ACK, not
                    // queue admission, before passing even one later FIFO item.
                    let (done, ack) = mpsc::channel();
                    job.done = done;
                    tx.send(item).unwrap();
                    let committed = ack
                        .recv_timeout(LIMIT)
                        .unwrap()
                        .expect("native checkpoint refused");
                    assert_eq!(committed.0, tick);
                    assert_eq!(committed.4[&End].written, written);
                    assert_eq!(store.checkpoint_tick().unwrap(), Some(tick));
                    assert_eq!(
                        mc_world::store_marker::read(root)
                            .unwrap()
                            .unwrap()
                            .checkpoint_tick,
                        tick
                    );
                    let intact = arena.disk(&store.checkpoint_reader().unwrap(), &selected, active);
                    eprintln!(
                        "ack={n} tick={tick} frozen_center={frozen:?} complete_chest={intact} active={active} written={written:?}"
                    );
                    images.push((frozen, intact));
                    continue;
                }
                _ => {}
            }
            tx.send(item).unwrap();
        }
        drop(tx);
    });
    let last = start + u64::from(200 - death);
    assert_eq!(n, 2);
    assert_pruned(&config, last);
    drop(store);
    assert!(!crate::native_checkpoint::tests::store_open(&config));
    let restored = open(&config, &registry);
    assert_eq!(restored.state.tick, last);
    let end = &restored.state.other_dimensions[&End];
    assert!(end.end_fight.dragon_killed && end.end_fight.dragon_uuid.is_none());
    assert_eq!(end.end_fight.exit_portal, arena.center);
    let reader = fixture_store(&config).unwrap().checkpoint_reader().unwrap();
    let intact = arena.disk(&reader, &restored.state.registry, true);
    eprintln!("reopened={last} portal_active=true all_27_slots_equal={intact}");
    assert!(
        images[0].1,
        "first periodic ACK lost unrelated chest contents"
    );
    assert!(intact, "named inventory different on second reopen");
    assert!(
        images
            .iter()
            .all(|&(frozen, raw)| frozen != Some(false) && raw),
        "frozen/raw mismatch: {images:?}"
    );
}
