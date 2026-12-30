use super::validation::editable;
use super::*;
use crate::database::sqlite::edit::Input;

#[test]
fn a_long_value_locks_only_its_column() {
    let long = "é".repeat(CELL_CHARS + 1);
    let row = Row {
        key: vec![("id".into(), Value::Text("1".into()))],
        values: vec![
            ("body".into(), cell(Some(&long))),
            ("title".into(), cell(Some(&long[2..]))),
        ],
        postgres: None,
    };
    let input = |name: &str| vec![(name.to_owned(), Input::Text("x".into()))];
    assert_eq!(
        editable(&row, &input("body")),
        Err("This value is too long to edit here.")
    );
    assert_eq!(editable(&row, &input("title")), Ok(()));
}

#[test]
fn invalid_values_are_rejected_before_binding() {
    let check = |inputs: &[(String, Input)]| validation::assignments(&[], inputs, |_| true).err();
    let input = |value: String| ("column".to_string(), Input::Text(value));
    for value in ["a\0b".to_owned(), "é".repeat(32 * 1024 + 1)] {
        assert_eq!(
            check(&[input(value)]),
            Some("Enter a value of at most 64 KiB without NUL characters.")
        );
    }
    assert_eq!(check(&vec![input(String::new()); 129]), Some(ERROR));
    assert_eq!(
        check(&[input("é".repeat(32 * 1024))]),
        Some("This column can no longer be edited.")
    );
}

#[test]
fn maps_server_codes_to_reasons() {
    assert_eq!(
        reason(Some("23505"), ERROR),
        "A PostgreSQL type or constraint rejected the edit."
    );
    assert_eq!(
        reason(Some("55P03"), CONFLICT),
        "This PostgreSQL table is busy. Try again."
    );
    assert_eq!(reason(None, ERROR), ERROR);
}

/// Needs a throwaway server:
/// Set RAKIT_TEST_PG to its port. For TLS, RAKIT_TEST_PG_CA points to the
/// private test CA for a certificate valid for 127.0.0.1 but not localhost.
#[test]
#[ignore = "needs a local PostgreSQL"]
fn works_against_a_local_server() {
    use crate::database::postgres::{self, Relation, Target, query};
    use std::sync::atomic::AtomicBool;

    let port = std::env::var("RAKIT_TEST_PG").unwrap().parse().unwrap();
    let ca_pem =
        std::env::var_os("RAKIT_TEST_PG_CA").map(|path| std::fs::read_to_string(path).unwrap());
    let target = Target {
        engine: Default::default(),
        host: "127.0.0.1".into(),
        port,
        database: "postgres".into(),
        username: "postgres".into(),
        tls: ca_pem.is_some(),
        ca_pem,
    };
    let password = std::env::var("RAKIT_TEST_PG_PASSWORD").unwrap_or_else(|_| "rakit-test".into());
    let pw = password.as_bytes();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let off = AtomicBool::new(false);
        if target.tls {
            let mut invalid = target.clone();
            invalid.ca_pem = Some("invalid PEM".into());
            assert!(postgres::catalog(&invalid, Some(pw)).await.is_err());
            let mut untrusted = target.clone();
            untrusted.ca_pem = None;
            assert!(postgres::catalog(&untrusted, Some(pw)).await.is_err());
            let mut mismatch = target.clone();
            mismatch.host = "localhost".into();
            assert!(postgres::catalog(&mismatch, Some(pw)).await.is_err());
            let query::ReadResult::Raw(rows) = query::run(
                &target,
                pw,
                "SELECT ssl FROM pg_stat_ssl WHERE pid=pg_backend_pid()",
                None,
                None,
                &off,
            )
            .await
            .unwrap() else {
                panic!("expected TLS status");
            };
            assert_eq!(rows.rows[0][0].as_deref(), Some("true"));
        }
        let ddl = |sql: &'static str| {
            let target = target.clone();
            async move {
                let (client, connection) = tokio_postgres::Config::new()
                    .host(&target.host)
                    .port(port)
                    .user(&target.username)
                    .password(pw)
                    .dbname(&target.database)
                    .ssl_mode(if target.tls {
                        tokio_postgres::config::SslMode::Require
                    } else {
                        tokio_postgres::config::SslMode::Disable
                    })
                    .connect(postgres::tls_connector(&target).unwrap())
                    .await
                    .unwrap();
                tokio::spawn(connection);
                client.batch_execute(sql).await.unwrap();
            }
        };
        ddl("DROP TABLE IF EXISTS items;
             CREATE TABLE items(id serial PRIMARY KEY, code text NOT NULL, body text,
                 price numeric, at timestamptz DEFAULT now());
             INSERT INTO items(code, body, price) VALUES ('007', repeat('x', 300), 10.5)")
        .await;
        assert_eq!(
            postgres::catalog(&target, Some(b"wrong")).await.err(),
            Some(super::super::AUTHENTICATION_FAILED)
        );
        let relation = Relation {
            schema: "public".into(),
            name: "items".into(),
            view: false,
        };
        let read = || postgres::preview(&target, pw, &relation, 0, 50, None, &[]);
        let send = |page: &crate::database::sqlite::Page, change: Change| {
            let writes = page.postgres_writes.as_ref().unwrap();
            let (oid, revision) = (writes.oid, writes.revision.clone());
            let (target, relation) = (&target, &relation);
            async move { super::change(target, pw, relation, oid, &revision, change).await }
        };
        let text = |name: &str, value: &str| (name.to_owned(), Input::Text(value.into()));

        let page = read().await.unwrap();
        assert_eq!(page.rows.rows[0][2], Some("x".repeat(300)));
        let row = page.snapshots[0].clone().unwrap();
        assert_eq!(
            send(&page, Change::Update(row.clone(), vec![text("id", "2")])).await,
            Err("This column can no longer be edited.")
        );
        assert_eq!(
            send(
                &page,
                Change::Update(row.clone(), vec![text("body", "short")])
            )
            .await,
            Err("This value is too long to edit here.")
        );
        send(
            &page,
            Change::Update(row.clone(), vec![text("code", "008")]),
        )
        .await
        .unwrap();
        // The old snapshot no longer matches.
        assert!(
            send(&page, Change::Update(row, vec![text("code", "009")]))
                .await
                .is_err()
        );

        let page = read().await.unwrap();
        let row = page.snapshots[0].clone().unwrap();
        send(&page, Change::Duplicate(row, vec![])).await.unwrap();
        send(&page, Change::Insert(vec![text("code", "new")]))
            .await
            .unwrap();
        assert_eq!(
            send(
                &page,
                Change::Insert(vec![text("code", "bad"), text("price", "abc")])
            )
            .await,
            Err("A PostgreSQL type or constraint rejected the edit.")
        );

        let page = read().await.unwrap();
        assert_eq!(page.rows.rows.len(), 3);
        assert_eq!(page.rows.rows[0][1].as_deref(), Some("008"));
        let plan_sql = format!("{}SELECT * FROM items", query::PLAN_PREFIX);
        let query::ReadResult::Raw(plan) = query::run(&target, pw, &plan_sql, None, None, &off)
            .await
            .unwrap()
        else {
            panic!("expected query plan");
        };
        assert!(
            plan.rows[0][0]
                .as_deref()
                .unwrap()
                .contains("Seq Scan on items")
        );
        let copied = query::run(
            &target,
            pw,
            "SELECT count(*) FROM items WHERE length(body) = 300",
            None,
            None,
            &off,
        )
        .await
        .unwrap();
        let query::ReadResult::Raw(rows) = copied else {
            panic!("expected raw rows");
        };
        assert_eq!(rows.rows[0][0].as_deref(), Some("2"));

        // The second delete misses and the first must roll back with it.
        let same = page.snapshots[0].clone().unwrap();
        assert_eq!(
            send(&page, Change::Delete(vec![same.clone(), same])).await,
            Err(CONFLICT)
        );
        assert_eq!(read().await.unwrap().rows.rows.len(), 3);
        let doomed = page.snapshots.iter().flatten().cloned().collect();
        send(&page, Change::Delete(doomed)).await.unwrap();
        assert!(read().await.unwrap().rows.rows.is_empty());

        query::write(&target, pw, "INSERT INTO items(code) VALUES ('w')", &off)
            .await
            .unwrap();
        assert_eq!(read().await.unwrap().rows.rows.len(), 1);

        let canceled = AtomicBool::new(true);
        assert!(
            query::write(&target, pw, "DELETE FROM items", &canceled)
                .await
                .is_err()
        );
        assert_eq!(read().await.unwrap().rows.rows.len(), 1);
        ddl("DROP TABLE items;
             CREATE TABLE items(a int, b int, code text, PRIMARY KEY(a,b));
             INSERT INTO items VALUES (1,2,'before'),(2,1,'other')")
        .await;
        let query::ReadResult::Projected(result) = query::run(
            &target,
            pw,
            "SELECT b AS second, a, code FROM items ORDER BY a",
            None,
            None,
            &off,
        )
        .await
        .unwrap() else {
            panic!("expected editable composite key");
        };
        let row = result.page.snapshots[0].clone().unwrap();
        send(
            &result.page,
            Change::Update(row.clone(), vec![text("code", "after")]),
        )
        .await
        .unwrap();
        assert!(send(&result.page, Change::Delete(vec![row])).await.is_err());
        let refreshed = read().await.unwrap();
        assert_eq!(refreshed.rows.rows[0][2].as_deref(), Some("after"));
        assert_eq!(refreshed.rows.rows[1][2].as_deref(), Some("other"));
        // A deferred violation is a known failure even though COMMIT was sent.
        ddl("ALTER TABLE items ADD UNIQUE (code) DEFERRABLE INITIALLY DEFERRED").await;
        let page = read().await.unwrap();
        let collision = Change::Insert(vec![text("a", "6"), text("b", "1"), text("code", "after")]);
        assert_eq!(
            send(&page, collision).await,
            Err("A PostgreSQL type or constraint rejected the edit.")
        );
        assert_eq!(read().await.unwrap().rows.rows.len(), 2);
        // Disconnect after the row was written, either before COMMIT or in a deferred trigger.
        ddl(
            "CREATE FUNCTION cut_connection() RETURNS trigger LANGUAGE plpgsql AS $$
                BEGIN PERFORM pg_terminate_backend(pg_backend_pid()); RETURN NEW; END $$;
             CREATE TRIGGER cut_before_commit AFTER INSERT ON items FOR EACH ROW
                WHEN (NEW.a = 3) EXECUTE FUNCTION cut_connection();
             CREATE CONSTRAINT TRIGGER cut_during_commit AFTER INSERT ON items
                DEFERRABLE INITIALLY DEFERRED FOR EACH ROW
                WHEN (NEW.a = 4) EXECUTE FUNCTION cut_connection()",
        )
        .await;
        let insert = |sql| query::write(&target, pw, sql, &off);
        let before = insert("INSERT INTO items VALUES (3,1,'rollback')")
            .await
            .err()
            .unwrap();
        assert_eq!(before, "The PostgreSQL connection was lost.");
        assert_eq!(read().await.unwrap().rows.rows.len(), 2);
        assert_eq!(
            insert("INSERT INTO items VALUES (4,1,'uncertain')")
                .await
                .err(),
            Some(UNKNOWN)
        );
        assert_eq!(read().await.unwrap().rows.rows.len(), 2);
        insert("INSERT INTO items VALUES (5,1,'reconnected')")
            .await
            .unwrap();
        assert_eq!(read().await.unwrap().rows.rows.len(), 3);
        ddl("DROP TABLE items; DROP FUNCTION cut_connection()").await;
    });
}
