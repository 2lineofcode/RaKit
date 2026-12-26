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
        .map_err(|_| ERROR)?;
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
    ).await.map_err(|_| ERROR)?;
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
        if value.is_some_and(|text| text.chars().nth(256).is_some()) {
            return None;
        }
        if field.primary_key {
            key.push((field.name.clone(), Value::Text(value?.to_owned())));
        } else {
            values.push((
                field.name.clone(),
                value.map_or(Value::Null, |text| Value::Text(text.to_owned())),
            ));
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
                .batch_execute("BEGIN READ WRITE")
                .await
                .map_err(|_| ERROR)?;
            let table = relation.qualified();
            client
                .batch_execute(&format!("LOCK TABLE ONLY {table} IN ROW EXCLUSIVE MODE"))
                .await
                .map_err(|_| CONFLICT)?;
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
            if committed.as_ref().is_err_and(|error| {
                error
                    .code()
                    .is_none_or(|code| matches!(code.code(), "08007" | "40003"))
            }) {
                return Err(UNKNOWN);
            }
            committing.store(false, Ordering::Relaxed);
            committed.map_err(|_| ERROR)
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
    if !columns
        .iter()
        .filter(|column| column.field.primary_key)
        .map(|column| &column.field.name)
        .eq(row.key.iter().map(|(name, _)| name))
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
                .map_err(|_| ERROR)?;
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
    if client.execute(sql, bindings).await.map_err(|_| ERROR)? != 1 {
        return Err(CONFLICT);
    }
    Ok(())
}
