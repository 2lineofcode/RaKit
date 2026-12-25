use super::*;
#[test]
fn threshold_tracks_first_miss_and_recovers_once_with_monotonic_duration() {
    let mut streak = Streak::default();
    let now = Instant::now();
    assert_eq!(streak.probe(false, 1000, now), None);
    assert_eq!(
        streak.probe(false, 2000, now + Duration::from_secs(1)),
        None
    );
    assert_eq!(
        streak.probe(false, 3000, now + Duration::from_secs(2)),
        Some(Event::Begin(1000))
    );
    assert_eq!(
        streak.probe(false, 4000, now + Duration::from_secs(3)),
        None
    );
    // Wall-clock adjustments must not make the measured duration negative.
    assert_eq!(
        streak.probe(true, 900, now + Duration::from_secs(4)),
        Some(Event::End {
            at: 900,
            duration_ms: 4000,
            recovered: true
        })
    );
    assert_eq!(streak.probe(true, 1000, now + Duration::from_secs(5)), None);
    assert_eq!(streak.finish(), None);
    assert_eq!(
        streak.probe(false, 2000, now + Duration::from_secs(6)),
        None
    );
}
#[test]
fn short_streaks_are_ignored_and_finish_does_not_invent_recovery() {
    let now = Instant::now();
    let mut streak = Streak::default();
    streak.probe(false, 1000, now);
    streak.probe(false, 2000, now + Duration::from_secs(1));
    assert_eq!(streak.finish(), None);
    assert_eq!(streak.probe(true, 3000, now + Duration::from_secs(2)), None);
    for i in 0..3 {
        streak.probe(false, 4000 + i * 1000, now + Duration::from_secs(3 + i));
    }
    assert_eq!(
        streak.finish(),
        Some(Event::End {
            at: 6000,
            duration_ms: 2000,
            recovered: false
        })
    );
}
#[test]
fn recording_is_independent_of_notifications_and_clear_does_not_resurrect_event() {
    let directory = tempfile::tempdir().unwrap();
    let data = rakit_core::DataDir::new(directory.path(), Some(directory.path())).unwrap();
    let path = data.root().join("rakit.sqlite3");
    let mut store = Storage::open(&data, true).unwrap();
    let host = store.add("example.test").unwrap();
    let mut recorder = Recorder::new(host, path.clone());
    recorder.probe(false, 1000).unwrap();
    recorder.probe(false, 2000).unwrap();
    recorder.probe(false, 3000).unwrap();
    assert_eq!(store.ping_incidents(host).unwrap()[0].started_at, 1000);
    store.clear_ping_incidents(host).unwrap();
    recorder.probe(false, 4000).unwrap();
    recorder.probe(true, 5000).unwrap();
    assert!(store.ping_incidents(host).unwrap().is_empty());
    for at in [6000, 7000, 8000] {
        recorder.probe(false, at).unwrap();
    }
    recorder.finish().unwrap();
    let rows = store.ping_incidents(host).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].outcome, "interrupted");
    assert_eq!(rows[0].ended_at, Some(8000));
    drop(store);
}

#[test]
fn operational_gap_interrupts_history_without_false_recovery_or_joined_streaks() {
    let directory = tempfile::tempdir().unwrap();
    let data = rakit_core::DataDir::new(directory.path(), Some(directory.path())).unwrap();
    let path = data.root().join("rakit.sqlite3");
    let mut store = Storage::open(&data, true).unwrap();
    let host = store.add("example.test").unwrap();
    let mut recorder = Recorder::new(host, path.clone());
    for at in [1000, 2000, 3000] {
        recorder.probe(false, at).unwrap();
    }
    recorder.interrupt().unwrap();
    recorder.probe(true, 4000).unwrap();
    let rows = store.ping_incidents(host).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].outcome, "interrupted");
    for at in [5000, 6000] {
        recorder.probe(false, at).unwrap();
    }
    recorder.interrupt().unwrap();
    recorder.probe(false, 7000).unwrap();
    assert_eq!(store.ping_incidents(host).unwrap().len(), 1);
    drop(store);
}
