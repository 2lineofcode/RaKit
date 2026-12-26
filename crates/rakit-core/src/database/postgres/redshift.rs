//! Amazon Redshift catalog and query protocol adapted from RaKit's warehouse adapter.

use super::{Catalog, Client, Relation};
use crate::database::sqlite::{Column, Rows};
use futures_util::TryStreamExt;
use sqlparser::{
    ast::{Query, SetExpr, Statement},
    dialect::RedshiftSqlDialect,
    parser::Parser,
};
use std::time::Instant;
use tokio_postgres::SimpleQueryMessage;

const READ: &str = "Amazon Redshift could not run the query. Check the SQL and permissions.";

pub(super) async fn verify(client: &Client) -> Result<(), &'static str> {
    let rows = client
        .simple_query("SELECT version()")
        .await
        .map_err(|_| READ)?;
    rows.iter().any(|message| {
        matches!(message, SimpleQueryMessage::Row(row) if row.get(0).is_some_and(|text| text.contains("Redshift")))
    }).then_some(()).ok_or("This endpoint is not Amazon Redshift.")
}

pub(super) async fn catalog(client: &Client) -> Result<Catalog, &'static str> {
    let rows = client
        .simple_query(
            "SELECT schema_name, table_name, table_type FROM svv_redshift_tables
         WHERE database_name=current_database() AND LEFT(schema_name, 3) <> 'pg_'
           AND schema_name <> 'information_schema' ORDER BY 1, 2 LIMIT 501",
        )
        .await
        .map_err(|_| READ)?;
    let mut relations: Vec<_> = rows
        .iter()
        .filter_map(|message| {
            let SimpleQueryMessage::Row(row) = message else {
                return None;
            };
            Some(Relation {
                schema: row.get(0)?.to_owned(),
                name: row.get(1)?.to_owned(),
                view: row.get(2)?.contains("VIEW"),
            })
        })
        .collect();
    let truncated = relations.len() > 500;
    relations.truncate(500);
    Ok(Catalog {
        search_path: Vec::new(),
        relations,
        truncated,
    })
}

pub(super) async fn columns(
    client: &Client,
    relation: &Relation,
) -> Result<Vec<Column>, &'static str> {
    let rows = client.query(
        "SELECT column_name, data_type, is_nullable, LEFT(column_default, 257), LEFT(remarks, 257)
         FROM svv_redshift_columns WHERE database_name=current_database()
           AND schema_name=$1 AND table_name=$2 ORDER BY ordinal_position LIMIT 129",
        &[&relation.schema, &relation.name],
    ).await.map_err(|_| READ)?;
    if rows.is_empty() {
        return Err(READ);
    }
    rows.iter()
        .map(|row| {
            Ok(Column {
                name: row.try_get(0)?,
                data_type: row.try_get(1)?,
                primary_key: false,
                not_null: row.try_get::<_, &str>(2)?.eq_ignore_ascii_case("no"),
                default_value: row.try_get(3)?,
                comment: row.try_get(4)?,
            })
        })
        .collect::<Result<_, tokio_postgres::Error>>()
        .map_err(|_| READ)
}

fn read_query(query: &Query) -> bool {
    query.locks.is_empty()
        && query
            .with
            .as_ref()
            .is_none_or(|with| with.cte_tables.iter().all(|cte| read_query(&cte.query)))
        && read_body(&query.body)
}

fn read_body(body: &SetExpr) -> bool {
    match body {
        SetExpr::Select(select) => select.into.is_none(),
        SetExpr::Query(query) => read_query(query),
        SetExpr::SetOperation { left, right, .. } => read_body(left) && read_body(right),
        SetExpr::Values(_) | SetExpr::Table(_) => true,
        _ => false,
    }
}

pub(super) fn statement(sql: &str, writing: bool) -> Result<String, &'static str> {
    let parsed =
        Parser::parse_sql(&RedshiftSqlDialect {}, sql).map_err(|_| "Check the SQL syntax.")?;
    match parsed.as_slice() {
        [Statement::Query(query)] if !writing && read_query(query) => Ok(parsed[0].to_string()),
        [Statement::Insert(_) | Statement::Update(_) | Statement::Delete(_)] if writing => {
            Ok(parsed[0].to_string())
        }
        _ if writing => Err("Run one INSERT, UPDATE, or DELETE statement."),
        _ => Err("Run one SELECT statement."),
    }
}

pub(super) async fn query(
    client: &Client,
    sql: &str,
    start: Instant,
) -> Result<Rows, &'static str> {
    let sql = format!("SELECT * FROM (\n{sql}\n) AS _rakit_result LIMIT 201");
    let stream = client.simple_query_raw(&sql).await.map_err(|_| READ)?;
    tokio::pin!(stream);
    let mut result = Rows::default();
    let mut remaining = 512 * 1024;
    while let Some(message) = stream.try_next().await.map_err(|_| READ)? {
        match message {
            SimpleQueryMessage::RowDescription(columns) => {
                result.truncated = columns.len() > 128;
                result.columns = columns
                    .iter()
                    .take(128)
                    .map(|column| column.name().to_owned())
                    .collect();
            }
            SimpleQueryMessage::Row(row) => {
                let values: Vec<_> = (0..row.len().min(128))
                    .map(|index| {
                        row.get(index)
                            .map(|text| match text.char_indices().nth(256) {
                                Some((end, _)) => {
                                    result.truncated = true;
                                    format!("{}…", &text[..end])
                                }
                                None => text.to_owned(),
                            })
                    })
                    .collect();
                let cost = values.len() + values.iter().flatten().map(String::len).sum::<usize>();
                if result.rows.len() == 200 || cost > remaining {
                    result.truncated = true;
                    break;
                }
                remaining -= cost;
                result.rows.push(values);
            }
            _ => {}
        }
    }
    result.elapsed_ms = start.elapsed().as_millis() as u64;
    Ok(result)
}
