use super::*;
use rusqlite::Connection;
use std::{
    path::Path,
    sync::{Arc, atomic::AtomicBool},
};

fn fixture() -> (tempfile::TempDir, std::path::PathBuf) {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("a.db");
    let connection = Connection::open(&path).unwrap();
    connection
        .execute_batch("CREATE TABLE items(id INTEGER PRIMARY KEY, label TEXT)")
        .unwrap();
    for id in 1..=30 {
        connection
            .execute("INSERT INTO items VALUES (?1, 'x' || ?1)", [id])
            .unwrap();
    }
    (directory, path)
}

#[test]
fn oversized_pages_never_export_shortened_text_as_complete() {
    let (_directory, path) = fixture();
    Connection::open(&path)
        .unwrap()
        .execute("UPDATE items SET label = ?1", ["界".repeat(10000)])
        .unwrap();
    let page = preview(&path, "items", 0, 30, None, &[]).unwrap();
    assert_eq!(page.rows.rows.len(), 30);
    assert!(page.rows.truncated);
    assert!(page.rows.complete(0, Some(0)));
    assert!(!page.rows.complete(0, Some(1)));
    assert!(!page.rows.complete(0, None));
    assert!(page.snapshots[0].is_none());
    let small = preview(&path, "items", 0, 10, None, &[]).unwrap();
    assert!(small.rows.complete(0, None));
    assert_eq!(small.rows.rows[0][1], Some("界".repeat(10000)));
}

#[test]
fn filters_and_sorts_before_paging() {
    let (_directory, path) = fixture();
    let sort = Sort {
        column: "id".into(),
        descending: true,
    };
    let filter = Filter {
        column: "label".into(),
        operator: Operator::Contains,
        value: "x2".into(),
    };
    let page = preview(&path, "items", 0, 10, Some(&sort), &[filter]).unwrap();
    assert_eq!(page.total, Some(11));
    assert!(page.more);
    assert_eq!(page.rows.rows[0][0].as_deref(), Some("29"));
}

#[test]
fn writes_need_permission_and_spare_the_own_store() {
    let (_directory, path) = fixture();
    let flag = Arc::new(AtomicBool::new(false));
    let none = Path::new("/nonexistent");
    let sql = "DELETE FROM items WHERE id > 28";
    assert!(writes(&path, sql).unwrap());
    assert!(run(&path, sql, false, none, flag.clone()).is_err());
    assert!(run(&path, sql, true, &path, flag.clone()).is_err());
    assert!(run(&path, "DROP TABLE items", true, none, flag.clone()).is_err());
    let canceled = Arc::new(AtomicBool::new(true));
    assert!(matches!(
        run(&path, sql, true, none, canceled),
        Err(CANCELED)
    ));
    let done = run(&path, sql, true, none, flag).unwrap();
    assert!(matches!(done, Outcome::Changed { rows: 2, .. }));
}

#[test]
fn filter_limit_counts_bytes_and_rejects_nul() {
    let mut filter = Filter {
        column: "label".into(),
        operator: Operator::Equals,
        value: "é".repeat(1024),
    };
    assert!(filter.validate_value().is_ok());
    filter.value.push('x');
    assert!(filter.validate_value().is_err());
    filter.value = "a\0b".into();
    assert!(filter.validate_value().is_err());
}
