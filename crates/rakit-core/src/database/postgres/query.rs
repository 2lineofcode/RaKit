//! PostgreSQL query parsing and result wrapping adapted from RaKit's database/query_engine.rs.

mod ddl;
mod errors;
mod paging;
mod parse;
mod projection;
mod read;

pub use ddl::{COLUMN_TYPES, SchemaPreview, alter_relation, create_relation};
pub use parse::{PLAN_PREFIX, is_write, quoted_or_comment_end, statement_at};
pub use read::run;

use super::{Target, with_client};
pub use crate::database::PageRequest;
use crate::database::sqlite::{Outcome, Rows, projected::ResultPage};
use errors::{failed, write_failed};
use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

const READ_ONLY: &str = "Run a read-only PostgreSQL query.";
const INVALID: &str = "PostgreSQL could not run the query. Check the SQL and names.";
const PARAMS: &str = "Replace query parameters with SQL values before running.";

pub enum ReadResult {
    Raw(Rows),
    Projected(Box<ResultPage>),
}

pub(super) async fn count_rows(
    client: &super::Client,
    select: &str,
    args: &[&(dyn tokio_postgres::types::ToSql + Sync)],
) -> Result<Option<u64>, &'static str> {
    client
        .batch_execute("SAVEPOINT rakit_count; SET LOCAL statement_timeout = '300ms'")
        .await
        .map_err(failed)?;
    let sql = format!("SELECT pg_catalog.count(*) FROM (\n{select}\n) AS _rakit_count");
    let total = client
        .query_one(&sql, args)
        .await
        .ok()
        .and_then(|row| row.try_get::<_, i64>(0).ok())
        .and_then(|count| u64::try_from(count).ok());
    client
        .batch_execute("ROLLBACK TO SAVEPOINT rakit_count")
        .await
        .map_err(failed)?;
    Ok(total)
}

pub async fn write(
    target: &Target,
    password: &[u8],
    sql: &str,
    canceled: &AtomicBool,
) -> Result<Outcome, &'static str> {
    const CANCELED: &str = "Query canceled.";
    const UNKNOWN: &str =
        "PostgreSQL did not confirm the change. Refresh the data before retrying.";
    if !is_write(target.engine, sql)? {
        return Err("Run one INSERT, UPDATE, or DELETE statement.");
    }
    if canceled.load(Ordering::Acquire) {
        return Err(CANCELED);
    }
    let committing = AtomicBool::new(false);
    let result = with_client(target, Some(password), async |client| {
        let start = Instant::now();
        let begin = "BEGIN READ WRITE; SET LOCAL standard_conforming_strings = on";
        client.batch_execute(begin).await.map_err(write_failed)?;
        let statement = client.prepare(sql).await.map_err(write_failed)?;
        if !statement.columns().is_empty() {
            return Err("Remove RETURNING before running a write statement.");
        }
        if !statement.params().is_empty() {
            return Err(PARAMS);
        }
        if canceled.load(Ordering::Acquire) {
            return Err(CANCELED);
        }
        // Canceling here closes the connection before COMMIT.
        let rows = tokio::select! {
            result = client.execute(&statement, &[]) => result.map_err(write_failed)?,
            () = requested(canceled) => return Err(cancel_statement(client, target).await),
        };
        if canceled.load(Ordering::Acquire) {
            return Err(CANCELED);
        }
        committing.store(true, Ordering::Relaxed);
        let result = client.batch_execute("COMMIT").await;
        if result.as_ref().is_err_and(super::commit_uncertain) {
            return Err(UNKNOWN);
        }
        committing.store(false, Ordering::Relaxed);
        result.map_err(write_failed)?;
        Ok(Outcome::Changed {
            rows: usize::try_from(rows).unwrap_or(usize::MAX),
            elapsed_ms: start.elapsed().as_millis() as u64,
        })
    })
    .await;
    if result.is_err() && committing.load(Ordering::Relaxed) {
        return Err(UNKNOWN);
    }
    result
}

/// Resolves once the user asks to cancel.
async fn requested(canceled: &AtomicBool) {
    let mut poll = tokio::time::interval(Duration::from_millis(25));
    while !canceled.load(Ordering::Acquire) {
        poll.tick().await;
    }
}

/// Ask the server to stop the running statement.
async fn cancel_statement(client: &super::Client, target: &Target) -> &'static str {
    let token = client.cancel_token();
    let Ok(tls) = super::tls_connector(target) else {
        return "Unable to send the PostgreSQL cancel request.";
    };
    let sent = tokio::time::timeout(Duration::from_millis(750), token.cancel_query(tls)).await;
    if matches!(sent, Ok(Ok(()))) {
        "Query canceled."
    } else {
        "Unable to send the PostgreSQL cancel request."
    }
}
