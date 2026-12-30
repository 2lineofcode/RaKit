//! PostgreSQL grid updates with the tuple version read by the grid.

mod access;
#[cfg(test)]
mod tests;
mod validation;
mod write;

use super::{Client, Relation, Target, identifier, relation_oid, with_client};
use crate::database::sqlite::edit::{Change, Field, Row, Value};
pub(super) use access::fields;
use access::{access, can_insert, revision, stable_key};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use tokio_postgres::Row as PgRow;

const ERROR: &str = "Unable to change the PostgreSQL row.";
const CONFLICT: &str = "This row changed. Refresh the table before trying again.";
const UNKNOWN: &str = "PostgreSQL did not confirm the change. Refresh the data before retrying.";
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
    let result = with_client(target, Some(password), async |client| {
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
                write::insert(client, &table, &columns, &inputs, None).await?;
            }
            Change::Duplicate(row, inputs)
                if stable_key(&columns) && can_insert(&columns, insert_defaults) =>
            {
                write::insert(client, &table, &columns, &inputs, Some((&row, oid))).await?;
            }
            Change::Update(row, inputs) if stable_key(&columns) && !inputs.is_empty() => {
                write::update(client, &table, &columns, &inputs, &row, oid).await?;
            }
            Change::Delete(rows)
                if delete && stable_key(&columns) && (1..=200).contains(&rows.len()) =>
            {
                write::delete(client, &table, &columns, &rows, oid).await?;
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
