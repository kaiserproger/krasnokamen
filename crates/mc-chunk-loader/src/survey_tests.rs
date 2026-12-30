use super::*;

#[test]
fn abandoned_survey_releases_its_ticket_without_authorizing_unread_starts() {
    let mut loader = ChunkLoader {
        jobs: Arc::new(Work::new(1)),
        worker: Weak::new(),
        next_worker: 0,
        done: tokio::sync::mpsc::unbounded_channel().1,
        pending: Vec::new(),
        occupied: 0,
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
        let job = loader.jobs.survey.steal().success().unwrap();
        assert_eq!(loader.join_survey(false), None);
        assert!(!loader.try_survey(pos, ticket + 1, 0, vec![]));
        drop(job);
        assert_eq!(loader.join_survey(blocking), Some((pos, ticket)));
        assert_eq!(loader.join_survey(false), None);
        assert!(probe.result().is_none());
    }
    assert!(loader.try_survey(pos, 3, 0, vec![probe]));
    let job = loader.jobs.survey.steal().success().unwrap();
    job.survey
        .unwrap()
        .send(Err(Box::new("worker panic")))
        .unwrap();
    let panic = catch_unwind(AssertUnwindSafe(|| loader.join_survey(false))).unwrap_err();
    assert_eq!(panic.downcast_ref::<&str>(), Some(&"worker panic"));
    assert!(!loader.surveying());
}

#[test]
fn reroute_releases_only_unclaimed_tickets_and_keeps_survey_priority() {
    let mut loader = ChunkLoader {
        jobs: Arc::new(Work::new(1)),
        worker: Weak::new(),
        next_worker: 0,
        done: tokio::sync::mpsc::unbounded_channel().1,
        pending: Vec::new(),
        occupied: 0,
        workers: Vec::new(),
        native: true,
        survey: None,
    };
    let pos = ChunkPos { x: -3, z: 8 };
    for ticket in 1..=30 {
        assert!(loader.try_submit(pos, ticket, 1));
    }
    let claimed = loader.jobs.loads.steal().success().unwrap();
    assert!(loader.try_survey(pos, 31, 1, Vec::new()));
    assert!(!loader.try_submit(pos, 32, 1));
    let probe = loader.jobs.next(0).unwrap();
    assert_eq!(probe.flight.ticket, 31);
    probe.survey.unwrap().send(Ok(())).unwrap();
    let mut released = Vec::new();
    loader.recall_queued(|_, ticket, _| released.push(ticket));
    assert_eq!(released, (2..=30).collect::<Vec<_>>());
    assert_eq!(claimed.flight.ticket, 1);
    assert_eq!(loader.pending(), 1);
    assert_eq!(loader.join_survey(false), Some((pos, 31)));
    assert!(loader.try_submit(pos, 32, 1));
    assert_eq!(
        loader.jobs.loads.steal().success().unwrap().flight.ticket,
        32
    );
}
