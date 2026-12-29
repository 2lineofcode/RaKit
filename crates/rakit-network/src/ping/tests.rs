use super::*;
use rusqlite::Connection;
use std::{
    thread,
    time::{Duration, Instant},
};

#[test]
fn round_trips_legacy_schema_and_locks_only_the_isolated_profile() {
    let root = tempfile::tempdir().unwrap();
    let profile = root.path().join("profile");
    let data = DataDir::new(root.path(), Some(&profile)).unwrap();
    std::fs::create_dir_all(&profile).unwrap();
    let db = Connection::open(profile.join("rakit.sqlite3")).unwrap();
    db.execute_batch(include_str!(
        "../../../rakit-core/assets/001-initial-schema.sql"
    ))
    .unwrap();
    db.pragma_update(None, "application_id", 0x5261_4b74)
        .unwrap();
    db.pragma_update(None, "user_version", 1).unwrap();
    db.execute("INSERT INTO ping_hosts (address, alias, resume_on_startup) VALUES ('localhost', 'legacy', 1)", []).unwrap();
    db.execute(
        "INSERT INTO ping_incidents (host_id, started_at, outcome) VALUES (1, 123, 'noReply')",
        [],
    )
    .unwrap();

    let ping = Ping::new(data.clone());
    let another = Ping::new(data.clone());
    let rows = ping.snapshot().unwrap();
    assert_eq!(rows[0].alias, "legacy");
    assert_eq!(rows[0].snapshot.completed, 0);
    assert!(
        another
            .snapshot()
            .err()
            .unwrap()
            .contains("another RaKit instance")
    );
    let rows = ping.history(1).unwrap();
    assert_eq!(rows[0].outcome, "interrupted");
    assert_eq!(rows[0].ended_at, None);
    assert_eq!(rows[0].duration_ms, None);
    ping.set_alias(1, "native").unwrap();
    ping.add("127.0.0.1").unwrap();
    let loopback = ping.snapshot().unwrap()[1].id;
    ping.reorder(&[loopback, 1]).unwrap();
    ping.remove(1).unwrap();
    let count: i64 = db
        .query_row("SELECT COUNT(*) FROM ping_incidents", [], |row| row.get(0))
        .unwrap();
    assert_eq!(count, 0);
    assert_eq!(ping.suggestions().unwrap(), ["127.0.0.1"]);
    ping.close();
    assert_eq!(another.snapshot().unwrap()[0].id, loopback);
}

#[test]
fn runs_and_stops_on_loopback_with_saved_run_intent() {
    let root = tempfile::tempdir().unwrap();
    let data = DataDir::new(root.path(), Some(root.path())).unwrap();
    let ping = Ping::new(data.clone());
    let initial = ping.snapshot().unwrap();
    assert_eq!(initial[0].snapshot.host, "google.com");
    ping.remove(initial[0].id).unwrap();
    ping.add("127.0.0.1").unwrap();
    let id = ping.snapshot().unwrap()[0].id;
    ping.start(Some(id)).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if ping.snapshot().unwrap()[0].snapshot.received > 0 {
            break;
        }
        assert!(Instant::now() < deadline, "loopback did not respond");
        thread::sleep(Duration::from_millis(20));
    }
    let (latency, rows) = ping.tray_status(Some(id), true).unwrap();
    assert!(latency.is_some());
    assert_eq!(rows[0].status, "Reply received");
    assert_eq!(rows[0].latency, latency);
    assert_eq!(ping.tray_status(None, false).unwrap().0, latency);
    assert!(ping.tray_status(Some(i64::MAX), false).unwrap().0.is_none());

    ping.close();
    let db = rakit_core::layout::open_read(&data).unwrap().unwrap();
    let resume = || {
        db.query_row(
            "SELECT resume_on_startup FROM ping_hosts WHERE id=?1",
            [id],
            |row| row.get::<_, bool>(0),
        )
        .unwrap()
    };
    assert!(resume());

    let reopened = Ping::new(data);
    assert_eq!(reopened.snapshot().unwrap().len(), 1);
    reopened.stop_requested(Some(id)).unwrap();
    assert!(!resume());
}

#[test]
fn standalone_probe_needs_no_profile_or_session() {
    let cancel = std::sync::atomic::AtomicBool::new(false);
    assert!(super::probe_once("127.0.0.1", &cancel).is_some());
    assert_eq!(super::probe_once("-n", &cancel), None);
    cancel.store(true, std::sync::atomic::Ordering::Release);
    assert_eq!(super::probe_once("127.0.0.1", &cancel), None);
}
