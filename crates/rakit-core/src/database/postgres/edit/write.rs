//! Bind form values and row identity separately from SQL identifiers.

use super::{
    CONFLICT, Client,
    access::ColumnAccess,
    failed, identifier,
    validation::{assignments, editable, stamp},
};
use crate::database::sqlite::edit::{Input, Row, Value};
use tokio_postgres::types::ToSql;

pub(super) async fn update(
    client: &Client,
    table: &str,
    columns: &[ColumnAccess],
    inputs: &[(String, Input)],
    row: &Row,
    oid: u32,
) -> Result<(), &'static str> {
    editable(row, inputs)?;
    let values = assignments(columns, inputs, |column| column.update)?;
    let mut bindings: Vec<&(dyn ToSql + Sync)> = Vec::new();
    let mut setters = Vec::new();
    for item in &values {
        bindings.push(&item.value);
        setters.push(format!(
            "{} = {}",
            identifier(&item.column.field.name),
            cast(bindings.len(), &item.column.kind)
        ));
    }
    let predicate = matching(row, oid, columns, &mut bindings)?;
    exactly_one(
        client,
        &format!(
            "UPDATE ONLY {table} AS _rakit_source SET {} WHERE {predicate}",
            setters.join(", "),
        ),
        &bindings,
    )
    .await
}

pub(super) async fn delete(
    client: &Client,
    table: &str,
    columns: &[ColumnAccess],
    rows: &[Row],
    oid: u32,
) -> Result<(), &'static str> {
    for row in rows {
        let mut bindings = Vec::new();
        let predicate = matching(row, oid, columns, &mut bindings)?;
        let sql = format!("DELETE FROM ONLY {table} AS _rakit_source WHERE {predicate}");
        exactly_one(client, &sql, &bindings).await?;
    }

    Ok(())
}

fn cast(index: usize, kind: &str) -> String {
    format!("${index}::pg_catalog.text::pg_catalog.{}", identifier(kind))
}

fn matching<'a>(
    row: &'a Row,
    oid: u32,
    columns: &[ColumnAccess],
    bindings: &mut Vec<&'a (dyn ToSql + Sync)>,
) -> Result<String, &'static str> {
    let stamp = stamp(row, oid, columns)?;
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

pub(super) async fn insert(
    client: &Client,
    table: &str,
    columns: &[ColumnAccess],
    inputs: &[(String, Input)],
    source: Option<(&Row, u32)>,
) -> Result<(), &'static str> {
    if let Some((row, _)) = source {
        editable(row, inputs)?;
    }
    let values = assignments(columns, inputs, |column| column.insert)?;
    let mut bindings: Vec<&(dyn ToSql + Sync)> = Vec::new();
    let mut names = Vec::new();
    let mut expressions = Vec::new();
    for item in &values {
        bindings.push(&item.value);
        names.push(identifier(&item.column.field.name));
        expressions.push(cast(bindings.len(), &item.column.kind));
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
