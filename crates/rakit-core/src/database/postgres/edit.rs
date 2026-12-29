//! PostgreSQL grid updates with the tuple version read by the grid.

use super::{Client, Relation, Target, identifier, relation_oid, with_client};
use crate::database::sqlite::edit::{Change, Field, Input, Row, Value};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use tokio_postgres::{Row as PgRow, types::ToSql};

const ERROR: &str = "Unable to change the PostgreSQL row.";
const CONFLICT: &str = "This row changed. Refresh the table before trying again.";
const UNKNOWN: &str = "PostgreSQL did not confirm the change. Refresh the data before retrying.";
const TOO_LONG: &str = "This value is too long to edit here.";
const CELL_CHARS: usize = 256;

/// The reason for a server error, without the server's own message.
fn reason(code: Option<&str>, fallback: &'static str) -> &'static str {
    match code {
        Some("25006" | "42501") => "This PostgreSQL database or column is read-only.",
        Some("55P03" | "40P01") => "This PostgreSQL table is busy. Try again.",
        Some("57014") => "The PostgreSQL edit timed out.",
        Some(code) if code.starts_with("22") || code.starts_with("23") => {
            "A PostgreSQL type or constraint rejected the edit."
        }
        Some("42601") => "PostgreSQL found a SQL syntax error.",
        Some("42P01") => "PostgreSQL could not find a referenced table or view.",
        Some("42703") => "PostgreSQL could not find a referenced column.",
        _ => fallback,
    }
}

fn failed(error: tokio_postgres::Error) -> &'static str {
    if super::disconnected(&error) {
        return super::DISCONNECTED;
    }
    reason(error.code().map(|code| code.code()), ERROR)
}

/// A value the grid cannot show in full is marked like a BLOB: the column is
/// left out of the forms, and a duplicate copies it inside the server.
fn cell(value: Option<&str>) -> Value {
    match value {
        None => Value::Null,
        Some(text) if text.chars().nth(CELL_CHARS).is_some() => Value::Blob(Vec::new()),
        Some(text) => Value::Text(text.to_owned()),
    }
}

fn editable(row: &Row, inputs: &[(String, Input)]) -> Result<(), &'static str> {
    if inputs
        .iter()
        .any(|(name, _)| matches!(row.value(name), Some(Value::Blob(_))))
    {
        return Err(TOO_LONG);
    }
    Ok(())
}

#[derive(Clone)]
pub(in crate::database) struct Stamp {
    oid: u32,
    tuple: String,
    version: String,
}

pub struct Writes {
    pub oid: u32,
    pub revision: Arc<str>,
    pub insert: Option<Vec<Field>>,
    pub add: bool,
    pub delete: bool,
    pub duplicate: bool,
}

struct ColumnAccess {
    field: Field,
    kind: String,
    insert: bool,
    update: bool,
    copy: bool,
    stable_key: bool,
}

async fn access(
    client: &Client,
    oid: u32,
) -> Result<(Vec<ColumnAccess>, bool, bool), &'static str> {
    let mut columns = Vec::new();
    let mut delete = false;
    let mut insert_defaults = false;
    let rows = client
        .query(
            "SELECT a.attname::pg_catalog.text, pg_catalog.format_type(a.atttypid, a.atttypmod),
                t.typname::pg_catalog.text, a.attnotnull, a.atthasdef OR a.attidentity <> '',
                a.attgenerated <> '' OR a.attidentity = 'a',
                EXISTS (SELECT 1 FROM pg_catalog.pg_constraint k WHERE k.conrelid = c.oid
                        AND k.contype = 'p' AND a.attnum = ANY(k.conkey)),
                t.typnamespace = 'pg_catalog'::pg_catalog.regnamespace,
                pg_catalog.has_column_privilege(c.oid, a.attnum, 'INSERT') AND NOT EXISTS (
                    SELECT 1 FROM pg_catalog.pg_trigger t WHERE t.tgrelid=c.oid
                    AND NOT t.tgisinternal AND t.tgenabled <> 'D' AND (t.tgtype & 4) <> 0
                ) AND NOT EXISTS (
                    SELECT 1 FROM pg_catalog.pg_rewrite r WHERE r.ev_class=c.oid
                    AND r.ev_type='3' AND r.ev_enabled <> 'D'
                ),
                pg_catalog.has_column_privilege(c.oid, a.attnum, 'UPDATE') AND a.attidentity = ''
                AND NOT EXISTS (
                    SELECT 1 FROM pg_catalog.pg_trigger t WHERE t.tgrelid=c.oid
                    AND NOT t.tgisinternal AND t.tgenabled <> 'D' AND (t.tgtype & 16) <> 0
                ) AND NOT EXISTS (
                    SELECT 1 FROM pg_catalog.pg_rewrite r WHERE r.ev_class=c.oid
                    AND r.ev_type='2' AND r.ev_enabled <> 'D'
                ) AND NOT EXISTS (
                    SELECT 1 FROM pg_catalog.pg_constraint k WHERE k.confrelid=c.oid
                    AND k.contype='f' AND k.confupdtype IN ('c','n','d')
                    AND (a.attnum=ANY(k.confkey) OR EXISTS (
                        SELECT 1 FROM pg_catalog.pg_attribute generated
                        WHERE generated.attrelid=c.oid AND generated.attgenerated <> ''
                        AND generated.attnum=ANY(k.confkey)
                    ))
                ),
                pg_catalog.has_column_privilege(c.oid, a.attnum, 'SELECT'),
                pg_catalog.has_table_privilege(c.oid, 'DELETE') AND NOT EXISTS (
                    SELECT 1 FROM pg_catalog.pg_trigger t WHERE t.tgrelid=c.oid
                    AND NOT t.tgisinternal AND t.tgenabled <> 'D' AND (t.tgtype & 8) <> 0
                ) AND NOT EXISTS (
                    SELECT 1 FROM pg_catalog.pg_rewrite r WHERE r.ev_class=c.oid
                    AND r.ev_type='4' AND r.ev_enabled <> 'D'
                ) AND NOT EXISTS (
                    SELECT 1 FROM pg_catalog.pg_constraint k WHERE k.confrelid=c.oid
                    AND k.contype='f' AND k.confdeltype IN ('c','n','d')
                ), pg_catalog.has_table_privilege(c.oid, 'INSERT')
         FROM pg_catalog.pg_attribute a
         JOIN pg_catalog.pg_class c ON c.oid = a.attrelid
         JOIN pg_catalog.pg_type t ON t.oid = a.atttypid
         WHERE a.attrelid = $1 AND c.relkind = 'r' AND a.attnum > 0 AND NOT a.attisdropped
           AND NOT c.relrowsecurity AND NOT pg_catalog.pg_is_in_recovery()
           AND NOT EXISTS (SELECT 1 FROM pg_catalog.pg_inherits i WHERE i.inhparent=c.oid)
         ORDER BY a.attnum LIMIT 129",
            &[&oid],
        )
        .await
        .map_err(failed)?;
    for row in rows {
        let column = (|| {
            let kind: String = row.try_get(2)?;
            let primary_key = row.try_get(6)?;
            let builtin: bool = row.try_get(7)?;
            let generated: bool = row.try_get(5)?;
            let typed = builtin
                && matches!(
                    kind.as_str(),
                    "bool"
                        | "int2"
                        | "int4"
                        | "int8"
                        | "numeric"
                        | "float4"
                        | "float8"
                        | "text"
                        | "varchar"
                        | "bpchar"
                        | "uuid"
                        | "date"
                        | "time"
                        | "timestamp"
                        | "timestamptz"
                        | "timetz"
                        | "interval"
                        | "json"
                        | "jsonb"
                );
            let insert_allowed: bool = row.try_get(8)?;
            insert_defaults |= insert_allowed && row.try_get::<_, bool>(12)?;
            let insert = !generated && insert_allowed;
            delete = row.try_get(11)?;
            Ok::<_, tokio_postgres::Error>(ColumnAccess {
                field: Field {
                    name: row.try_get(0)?,
                    declared: row.try_get(1)?,
                    not_null: row.try_get(3)?,
                    has_default: row.try_get(4)?,
                    primary_key,
                    generated,
                },
                stable_key: builtin
                    && matches!(
                        kind.as_str(),
                        "int2" | "int4" | "int8" | "uuid" | "text" | "varchar" | "numeric" | "date"
                    ),
                kind,
                insert: insert && typed,
                update: typed && !generated && !primary_key && row.try_get::<_, bool>(9)?,
                copy: insert && row.try_get::<_, bool>(10)? && !primary_key,
            })
        })()
        .map_err(|_| ERROR)?;
        columns.push(column);
    }
    if columns.len() > 128 {
        return Err(ERROR);
    }
    Ok((columns, delete, insert_defaults))
}

fn stable_key(columns: &[ColumnAccess]) -> bool {
    let mut keys = columns
        .iter()
        .filter(|column| column.field.primary_key)
        .peekable();
    keys.peek().is_some() && keys.all(|column| column.stable_key)
}

fn can_insert(columns: &[ColumnAccess], insert_defaults: bool) -> bool {
    (insert_defaults || columns.iter().any(|column| column.insert))
        && columns.iter().all(|column| {
            column.insert
                || column.field.generated
                || column.field.has_default
                || !column.field.not_null
        })
}

async fn revision(client: &Client, oid: u32) -> Result<Arc<str>, &'static str> {
    let row = client.query_one(
        "SELECT pg_catalog.concat_ws('|', c.oid,
            (SELECT pg_catalog.string_agg(pg_catalog.concat_ws(':', a.attnum, a.xmin::pg_catalog.text), ',' ORDER BY a.attnum)
             FROM pg_catalog.pg_attribute a WHERE a.attrelid=c.oid AND a.attnum>0),
            (SELECT pg_catalog.string_agg(pg_catalog.concat_ws(':', d.oid, d.xmin::pg_catalog.text), ',' ORDER BY d.oid)
             FROM pg_catalog.pg_attrdef d WHERE d.adrelid=c.oid))
         FROM pg_catalog.pg_class c WHERE c.oid=$1",
        &[&oid],
    ).await.map_err(failed)?;
    row.try_get::<_, &str>(0).map(Arc::from).map_err(|_| ERROR)
}

pub(super) async fn fields(
    client: &Client,
    oid: u32,
) -> Result<(Vec<Field>, Option<Writes>, bool), &'static str> {
    let (columns, delete, insert_defaults) = access(client, oid).await?;
    let stable = stable_key(&columns);
    let insert = can_insert(&columns, insert_defaults).then(|| {
        columns
            .iter()
            .filter(|column| column.insert)
            .map(|column| column.field.clone())
            .collect()
    });
    let delete = stable && delete;
    let duplicate = stable
        && insert.is_some()
        && (columns.iter().any(|column| column.copy)
            || columns
                .iter()
                .all(|column| column.field.primary_key || column.field.generated));
    let update = stable && columns.iter().any(|column| column.update);
    let fields = if stable && (update || delete || duplicate) {
        columns
            .iter()
            .map(|column| {
                let mut field = column.field.clone();
                field.generated = !column.update;
                field
            })
            .collect()
    } else {
        Vec::new()
    };
    let writes = if insert.is_some() || delete || duplicate || update {
        Some(Writes {
            oid,
            revision: revision(client, oid).await?,
            add: insert.is_some(),
            insert,
            delete,
            duplicate,
        })
    } else {
        None
    };
    Ok((fields, writes, update))
}

pub(super) fn snapshot(row: &PgRow, oid: u32, fields: &[Field], writes: &Writes) -> Option<Row> {
    let end = fields.len();
    if row.try_get::<_, u32>(end).ok()? != oid {
        return None;
    }
    let mut values = Vec::new();
    let mut key = Vec::new();
    for (index, field) in fields.iter().enumerate().filter(|(_, field)| {
        !field.generated
            || field.primary_key
            || writes.duplicate
                && writes
                    .insert
                    .as_ref()
                    .is_some_and(|insert| insert.iter().any(|column| column.name == field.name))
    }) {
        let value: Option<&str> = row.try_get(index).ok()?;
        if field.primary_key {
            // A cut key cannot identify the row.
            let Value::Text(text) = cell(value) else {
                return None;
            };
            key.push((field.name.clone(), Value::Text(text)));
        } else {
            values.push((field.name.clone(), cell(value)));
        }
    }
    Some(Row {
        key,
        values,
        postgres: Some(Stamp {
            oid,
            tuple: row.try_get(end + 1).ok()?,
            version: row.try_get(end + 2).ok()?,
        }),
    })
}

pub async fn change(
    target: &Target,
    password: &[u8],
    relation: &Relation,
    oid: u32,
    expected_revision: &str,
    change: Change,
) -> Result<(), &'static str> {
    if target.engine != super::Engine::Postgres {
        return Err(ERROR);
    }
    let committing = AtomicBool::new(false);
    let result =
        with_client(target, Some(password), async |client| {
            client
                .batch_execute(
                    "BEGIN READ WRITE; SET LOCAL search_path = pg_catalog;
                     SET LOCAL lock_timeout = '3s'",
                )
                .await
                .map_err(failed)?;
            let table = relation.qualified();
            client
                .batch_execute(&format!("LOCK TABLE ONLY {table} IN ROW EXCLUSIVE MODE"))
                .await
                .map_err(|error| reason(error.code().map(|code| code.code()), CONFLICT))?;
            if relation_oid(client, relation).await? != oid {
                return Err(CONFLICT);
            }
            if revision(client, oid).await?.as_ref() != expected_revision {
                return Err("The table schema changed. Refresh the table before trying again.");
            }
            let (columns, delete, insert_defaults) = access(client, oid).await?;
            match change {
                Change::Insert(inputs) if can_insert(&columns, insert_defaults) => {
                    insert(client, &table, &columns, &inputs, None).await?;
                }
                Change::Duplicate(row, inputs)
                    if stable_key(&columns) && can_insert(&columns, insert_defaults) =>
                {
                    insert(client, &table, &columns, &inputs, Some((&row, oid))).await?;
                }
                Change::Update(row, inputs) if stable_key(&columns) && !inputs.is_empty() => {
                    editable(&row, &inputs)?;
                    let values = input_values(&inputs)?;
                    let mut bindings = Vec::new();
                    let assignments = inputs
                        .iter()
                        .zip(&values)
                        .map(|((name, _), value)| {
                            let kind = columns
                                .iter()
                                .find(|column| column.update && column.field.name == *name)
                                .ok_or("This column can no longer be edited.")?;
                            bindings.push(value as &(dyn ToSql + Sync));
                            Ok(format!(
                                "{} = {}",
                                identifier(name),
                                cast(bindings.len(), &kind.kind)
                            ))
                        })
                        .collect::<Result<Vec<_>, &'static str>>()?;
                    let predicate = matching(&row, oid, &columns, &mut bindings)?;
                    exactly_one(
                        client,
                        &format!(
                            "UPDATE ONLY {table} AS _rakit_source SET {} WHERE {predicate}",
                            assignments.join(", "),
                        ),
                        &bindings,
                    )
                    .await?;
                }
                Change::Delete(rows)
                    if delete && stable_key(&columns) && (1..=200).contains(&rows.len()) =>
                {
                    for row in &rows {
                        let mut bindings = Vec::new();
                        let predicate = matching(row, oid, &columns, &mut bindings)?;
                        exactly_one(client, &format!(
                        "DELETE FROM ONLY {table} AS _rakit_source WHERE {predicate}",
                    ), &bindings).await?;
                    }
                }
                _ => return Err(ERROR),
            }
            committing.store(true, Ordering::Relaxed);
            let committed = client.batch_execute("COMMIT").await;
            if committed.as_ref().is_err_and(super::commit_uncertain) {
                return Err(UNKNOWN);
            }
            committing.store(false, Ordering::Relaxed);
            committed.map_err(failed)
        })
        .await;
    if result.is_err() && committing.load(Ordering::Relaxed) {
        return Err(UNKNOWN);
    }
    result
}

fn cast(index: usize, kind: &str) -> String {
    format!("${index}::pg_catalog.text::pg_catalog.{}", identifier(kind))
}

fn input_values(inputs: &[(String, Input)]) -> Result<Vec<Option<&str>>, &'static str> {
    if inputs.len() > 128 {
        return Err(ERROR);
    }
    inputs
        .iter()
        .map(|(_, value)| match value {
            Input::Null => Ok(None),
            Input::Text(text) if text.len() <= 64 * 1024 && !text.contains('\0') => {
                Ok(Some(text.as_str()))
            }
            Input::Text(_) => Err("Enter a value of at most 64 KiB without NUL characters."),
        })
        .collect()
}

fn matching<'a>(
    row: &'a Row,
    oid: u32,
    columns: &[ColumnAccess],
    bindings: &mut Vec<&'a (dyn ToSql + Sync)>,
) -> Result<String, &'static str> {
    let stamp = row
        .postgres
        .as_ref()
        .filter(|stamp| stamp.oid == oid)
        .ok_or(CONFLICT)?;
    // SELECT order can differ from the table's column order.
    let mut keys = columns.iter().filter(|column| column.field.primary_key);
    if keys.clone().count() != row.key.len()
        || !keys.all(|column| row.key.iter().any(|(name, _)| *name == column.field.name))
    {
        return Err(CONFLICT);
    }
    bindings.push(&stamp.tuple);
    let tuple = cast(bindings.len(), "tid");
    bindings.push(&stamp.version);
    let version = cast(bindings.len(), "xid");
    let mut conditions = vec![
        format!("_rakit_source.ctid = {tuple}"),
        format!("_rakit_source.xmin = {version}"),
    ];
    for (name, value) in &row.key {
        let Value::Text(text) = value else {
            return Err(CONFLICT);
        };
        bindings.push(text);
        conditions.push(format!(
            r#"_rakit_source.{}::pg_catalog.text COLLATE pg_catalog."C" = ${}"#,
            identifier(name),
            bindings.len(),
        ));
    }
    Ok(conditions.join(" AND "))
}

async fn insert(
    client: &Client,
    table: &str,
    columns: &[ColumnAccess],
    inputs: &[(String, Input)],
    source: Option<(&Row, u32)>,
) -> Result<(), &'static str> {
    if let Some((row, _)) = source {
        editable(row, inputs)?;
    }
    let values = input_values(inputs)?;
    let mut bindings: Vec<&(dyn ToSql + Sync)> = Vec::new();
    let mut names = Vec::new();
    let mut expressions = Vec::new();
    for ((name, _), value) in inputs.iter().zip(&values) {
        let column = columns
            .iter()
            .find(|column| column.insert && column.field.name == *name)
            .ok_or("This column can no longer be edited.")?;
        bindings.push(value);
        names.push(identifier(name));
        expressions.push(cast(bindings.len(), &column.kind));
    }
    if source.is_some() {
        for column in columns.iter().filter(|column| column.copy) {
            let name = identifier(&column.field.name);
            if !names.contains(&name) {
                expressions.push(format!("_rakit_source.{name}"));
                names.push(name);
            }
        }
    }
    let sql = match source {
        Some((row, oid)) if !names.is_empty() => {
            let predicate = matching(row, oid, columns, &mut bindings)?;
            format!(
                "INSERT INTO {table} ({}) SELECT {} FROM ONLY {table} AS _rakit_source
                     WHERE {predicate} FOR SHARE",
                names.join(", "),
                expressions.join(", ")
            )
        }
        Some((row, oid)) => {
            let predicate = matching(row, oid, columns, &mut bindings)?;
            let matched = client
                .query_opt(
                    &format!(
                        "SELECT 1 FROM ONLY {table} AS _rakit_source WHERE {predicate} FOR SHARE"
                    ),
                    &bindings,
                )
                .await
                .map_err(failed)?;
            if matched.is_none() {
                return Err(CONFLICT);
            }
            bindings.clear();
            format!("INSERT INTO {table} DEFAULT VALUES")
        }
        None if names.is_empty() => format!("INSERT INTO {table} DEFAULT VALUES"),
        None => format!(
            "INSERT INTO {table} ({}) VALUES ({})",
            names.join(", "),
            expressions.join(", ")
        ),
    };
    exactly_one(client, &sql, &bindings).await
}

async fn exactly_one(
    client: &Client,
    sql: &str,
    bindings: &[&(dyn ToSql + Sync)],
) -> Result<(), &'static str> {
    if client.execute(sql, bindings).await.map_err(failed)? != 1 {
        return Err(CONFLICT);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert_eq!(editable(&row, &input("body")), Err(TOO_LONG));
        assert_eq!(editable(&row, &input("title")), Ok(()));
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
        let password =
            std::env::var("RAKIT_TEST_PG_PASSWORD").unwrap_or_else(|_| "rakit-test".into());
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
}
