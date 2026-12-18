use super::*;

#[test]
fn abandoned_survey_releases_its_ticket_without_authorizing_unread_starts() {
    let (tx, jobs) = mpsc::sync_channel(JOBS_PER_WORKER);
    let mut loader = ChunkLoader {
        jobs: vec![tx],
        next_worker: 0,
        done: tokio::sync::mpsc::unbounded_channel().1,
        pending: 0,
        workers: Vec::new(),
        native: true,
        survey: None,
    };
    let pos = ChunkPos { x: 2, z: 0 };
    let probe = Arc::new(StartProbe::new(
        ChunkPos { x: 0, z: 0 },
        "minecraft:fortress",
    ));
    for (ticket, blocking) in [(1, false), (2, true)] {
        assert!(loader.try_survey(pos, ticket, 0, vec![Arc::clone(&probe)]));
        let job = jobs.try_recv().unwrap();
        assert_eq!(loader.join_survey(false), None);
        assert!(!loader.try_survey(pos, ticket + 1, 0, vec![]));
        drop(job);
        assert_eq!(loader.join_survey(blocking), Some((pos, ticket)));
        assert_eq!(loader.join_survey(false), None);
        assert!(probe.result().is_none());
    }
    assert!(loader.try_survey(pos, 3, 0, vec![probe]));
    let job = jobs.try_recv().unwrap();
    job.survey
        .unwrap()
        .send(Err(Box::new("worker panic")))
        .unwrap();
    let panic = catch_unwind(AssertUnwindSafe(|| loader.join_survey(false))).unwrap_err();
    assert_eq!(panic.downcast_ref::<&str>(), Some(&"worker panic"));
    assert!(!loader.surveying());
}
