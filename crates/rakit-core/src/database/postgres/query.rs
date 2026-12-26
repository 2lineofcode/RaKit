//! PostgreSQL query parsing and result wrapping adapted from RaKit's database/query_engine.rs.

use super::{Target, with_client};
use crate::database::sqlite::{Outcome, Rows};
use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::Instant,
};

const EMPTY: &str = "Enter one SQL statement.";
const READ_ONLY: &str = "Run a read-only PostgreSQL query.";
const SINGLE: &str = "Run one SQL statement at a time.";
const INVALID: &str = "PostgreSQL could not run the query. Check the SQL and names.";
const PARAMS: &str = "Replace query parameters with SQL values before running.";
const MAX_COLUMNS: usize = 128;
const MAX_ROWS: usize = 200;
const MAX_BYTES: usize = 512 * 1024;

fn pg_ident(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'$' || !byte.is_ascii()
}

fn pg_comment_end(bytes: &[u8], start: usize) -> Option<usize> {
    match bytes.get(start..start + 2)? {
        b"--" => Some(
            bytes[start + 2..]
                .iter()
                .position(|b| matches!(b, b'\r' | b'\n'))
                .map_or(bytes.len(), |n| start + 2 + n),
        ),
        b"/*" => {
            let mut depth = 1;
            let mut offset = start + 2;
            while offset < bytes.len() {
                match bytes.get(offset..offset + 2) {
                    Some(b"/*") => {
                        depth += 1;
                        offset += 2;
                    }
                    Some(b"*/") => {
                        depth -= 1;
                        offset += 2;
                        if depth == 0 {
                            return Some(offset);
                        }
                    }
                    _ => offset += 1,
                }
            }
            Some(bytes.len())
        }
        _ => None,
    }
}

fn pg_skip_trivia(bytes: &[u8], mut start: usize) -> usize {
    while let Some(byte) = bytes.get(start) {
        if byte.is_ascii_whitespace() {
            start += 1;
        } else if let Some(end) = pg_comment_end(bytes, start) {
            start = end;
        } else {
            break;
        }
    }
    start
}

fn pg_quoted_end(bytes: &[u8], start: usize) -> usize {
    let quote = bytes[start];
    let escape = quote == b'\''
        && start > 0
        && matches!(bytes[start - 1], b'e' | b'E')
        && (start == 1 || !pg_ident(bytes[start - 2]));
    let mut offset = start + 1;
    while let Some(&byte) = bytes.get(offset) {
        if (escape && byte == b'\\') || (byte == quote && bytes.get(offset + 1) == Some(&quote)) {
            offset += 2;
        } else if byte == quote {
            return offset + 1;
        } else {
            offset += 1;
        }
    }
    bytes.len()
}

fn pg_dollar_end(sql: &str, start: usize) -> Option<usize> {
    let bytes = sql.as_bytes();
    if start > 0 && pg_ident(bytes[start - 1]) {
        return None;
    }
    let next = *bytes.get(start + 1)?;
    if !(next == b'$' || next == b'_' || next.is_ascii_alphabetic() || !next.is_ascii()) {
        return None;
    }
    let end = start
        + 1
        + bytes[start + 1..]
            .iter()
            .take_while(|&&byte| byte != b'$' && pg_ident(byte))
            .count();
    if bytes.get(end) != Some(&b'$') {
        return None;
    }
    let tag = &sql[start..=end];
    Some(
        sql[end + 1..]
            .find(tag)
            .map_or(sql.len(), |offset| end + 1 + offset + tag.len()),
    )
}

fn pg_query_body(sql: &str) -> Result<&str, &'static str> {
    let (sql, keyword) = single(sql)?;
    if !matches!(keyword.as_str(), "select" | "with" | "values" | "table") {
        return Err(READ_ONLY);
    }
    Ok(sql)
}

pub fn is_write(engine: super::Engine, sql: &str) -> Result<bool, &'static str> {
    if engine == super::Engine::ClickHouse {
        return super::clickhouse::is_write(sql);
    }
    if engine.mysql_protocol() {
        return super::mysql::query::is_write(sql);
    }
    let (_, keyword) = single(sql)?;
    Ok(matches!(keyword.as_str(), "insert" | "update" | "delete"))
}

fn single(sql: &str) -> Result<(&str, String), &'static str> {
    if sql.len() > 64 * 1024 || sql.contains('\0') {
        return Err(INVALID);
    }
    let bytes = sql.as_bytes();
    let start = pg_skip_trivia(bytes, 0);
    let mut keyword = start;
    while bytes.get(keyword) == Some(&b'(') {
        keyword = pg_skip_trivia(bytes, keyword + 1);
    }
    let end = keyword
        + bytes[keyword..]
            .iter()
            .take_while(|&&byte| pg_ident(byte))
            .count();
    let word = sql[keyword..end].to_ascii_lowercase();
    if word.is_empty() {
        return Err(if start == bytes.len() {
            EMPTY
        } else {
            READ_ONLY
        });
    }
    let mut offset = start;
    while offset < bytes.len() {
        if let Some(end) = pg_comment_end(bytes, offset) {
            offset = end;
            continue;
        }
        match bytes[offset] {
            b';' => {
                if pg_skip_trivia(bytes, offset + 1) != bytes.len() {
                    return Err(SINGLE);
                }
                return Ok((&sql[..offset], word));
            }
            b'\'' | b'"' => offset = pg_quoted_end(bytes, offset),
            b'$' => offset = pg_dollar_end(sql, offset).unwrap_or(offset + 1),
            _ => offset += 1,
        }
    }
    Ok((sql, word))
}

/// Pick the previous statement when the cursor sits between statements.
pub fn statement_at(engine: super::Engine, sql: &str, cursor: usize) -> &str {
    if engine.mysql_protocol() || engine == super::Engine::ClickHouse {
        return super::mysql::query::statement_at(sql, cursor);
    }
    let bytes = sql.as_bytes();
    let mut start = pg_skip_trivia(bytes, 0);
    let mut previous = "";
    let mut offset = start;
    while offset < bytes.len() {
        if let Some(end) = pg_comment_end(bytes, offset) {
            offset = end;
            continue;
        }
        match bytes[offset] {
            b';' => {
                let statement = &sql[start..=offset];
                if offset > start {
                    if cursor <= offset + 1 || previous.is_empty() && cursor <= start {
                        return statement;
                    }
                    previous = statement;
                }
                start = pg_skip_trivia(bytes, offset + 1);
                if cursor < start {
                    return previous;
                }
                offset = start;
            }
            b'\'' | b'"' => offset = pg_quoted_end(bytes, offset),
            b'$' => offset = pg_dollar_end(sql, offset).unwrap_or(offset + 1),
            _ => offset += 1,
        }
    }
    if start < bytes.len() {
        &sql[start..]
    } else {
        previous
    }
}

fn failed(error: tokio_postgres::Error) -> &'static str {
    match error.code().map(|code| code.code()) {
        Some("25006") => READ_ONLY,
        Some("42P02" | "42P18") => PARAMS,
        Some("57014") => "PostgreSQL query timed out.",
        _ => INVALID,
    }
}

pub async fn run(target: &Target, password: &[u8], sql: &str) -> Result<Rows, &'static str> {
    if target.engine == super::Engine::ClickHouse {
        return super::clickhouse::run(target, password, sql).await;
    }
    if target.engine.mysql_protocol() {
        return super::mysql::query::run(target, password, sql).await;
    }
    if target.engine == super::Engine::Redshift {
        let (sql, _) = single(sql)?;
        let sql = super::redshift::statement(sql, false)?;
        let start = Instant::now();
        return with_client(target, Some(password), async |client| {
            super::redshift::query(client, &sql, start).await
        })
        .await;
    }
    let sql = pg_query_body(sql)?;
    with_client(target, Some(password), async |client| {
        let start = Instant::now();
        client
            .batch_execute("BEGIN READ ONLY; SET LOCAL standard_conforming_strings = on")
            .await
            .map_err(failed)?;
        let original = client.prepare(sql).await.map_err(failed)?;
        if !original.params().is_empty() {
            return Err(PARAMS);
        }
        let count = original.columns().len();
        if count == 0 {
            return Err(READ_ONLY);
        }

        let aliases: Vec<_> = (0..count).map(|index| format!("_rakit_{index}")).collect();
        let projection = aliases
            .iter()
            .take(MAX_COLUMNS)
            .map(|name| format!("pg_catalog.left(_rakit.{name}::pg_catalog.text, 257)"))
            .collect::<Vec<_>>()
            .join(", ");
        let wrapped = format!(
            "SELECT {projection} FROM (\n{sql}\n) AS _rakit ({}) LIMIT {}",
            aliases.join(", "),
            MAX_ROWS + 1,
        );
        let data = client.query(&wrapped, &[]).await.map_err(failed)?;
        client.batch_execute("ROLLBACK").await.map_err(failed)?;
        let mut result = Rows {
            columns: original
                .columns()
                .iter()
                .take(MAX_COLUMNS)
                .map(|column| column.name().to_owned())
                .collect(),
            truncated: count > MAX_COLUMNS || data.len() > MAX_ROWS,
            elapsed_ms: start.elapsed().as_millis() as u64,
            ..Rows::default()
        };
        let mut remaining = MAX_BYTES;
        for row in data.iter().take(MAX_ROWS) {
            let mut values = Vec::with_capacity(result.columns.len());
            let mut bytes = result.columns.len();
            for index in 0..result.columns.len() {
                let value: Option<&str> = row.try_get(index).map_err(failed)?;
                values.push(value.map(|value| {
                    let text = match value.char_indices().nth(256) {
                        Some((end, _)) => {
                            result.truncated = true;
                            format!("{}…", &value[..end])
                        }
                        None => value.to_owned(),
                    };
                    bytes += text.len();
                    text
                }));
            }
            if bytes > remaining {
                result.truncated = true;
                break;
            }
            remaining -= bytes;
            result.rows.push(values);
        }
        Ok(result)
    })
    .await
}

/// A dedicated connection rolls back if it closes before COMMIT.
pub async fn write(
    target: &Target,
    password: &[u8],
    sql: &str,
    canceled: &AtomicBool,
) -> Result<Outcome, &'static str> {
    const CANCELED: &str = "Query canceled.";
    const UNKNOWN: &str =
        "PostgreSQL did not confirm the change. Refresh the data before retrying.";
    if target.engine == super::Engine::ClickHouse {
        return super::clickhouse::write(target, password, sql, canceled).await;
    }
    if target.engine.mysql_protocol() {
        return super::mysql::query::write(target, password, sql, canceled).await;
    }
    if !is_write(target.engine, sql)? {
        return Err("Run one INSERT, UPDATE, or DELETE statement.");
    }
    if canceled.load(Ordering::Acquire) {
        return Err(CANCELED);
    }
    let redshift_sql = (target.engine == super::Engine::Redshift)
        .then(|| super::redshift::statement(sql, true))
        .transpose()?;
    let committing = AtomicBool::new(false);
    let result = with_client(target, Some(password), async |client| {
        let start = Instant::now();
        if let Some(sql) = &redshift_sql {
            let statement = client.prepare(sql).await.map_err(write_failed)?;
            if !statement.params().is_empty() {
                return Err(PARAMS);
            }
            if !statement.columns().is_empty() {
                return Err("Remove RETURNING before running a write statement.");
            }
            if canceled.load(Ordering::Acquire) {
                return Err(CANCELED);
            }
            committing.store(true, Ordering::Relaxed);
            let result = client.execute(&statement, &[]).await;
            if result.as_ref().is_err_and(|error| error.code().is_none_or(|code| matches!(code.code(), "08007" | "40003"))) {
                return Err(UNKNOWN);
            }
            committing.store(false, Ordering::Relaxed);
            return result.map(|rows| Outcome::Changed {
                rows: usize::try_from(rows).unwrap_or(usize::MAX),
                elapsed_ms: start.elapsed().as_millis() as u64,
            }).map_err(write_failed);
        }
        let begin = match target.engine {
            super::Engine::Cockroach | super::Engine::Yugabyte =>
                "BEGIN ISOLATION LEVEL SERIALIZABLE READ WRITE; SET LOCAL standard_conforming_strings = on",
            _ => "BEGIN READ WRITE; SET LOCAL standard_conforming_strings = on",
        };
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
        let rows = client
            .execute(&statement, &[])
            .await
            .map_err(write_failed)?;
        if canceled.load(Ordering::Acquire) {
            return Err(CANCELED);
        }
        committing.store(true, Ordering::Relaxed);
        let result = client.batch_execute("COMMIT").await;
        if result.as_ref().is_err_and(|error| {
            error
                .code()
                .is_none_or(|code| matches!(code.code(), "08007" | "40003"))
        }) {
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

fn write_failed(error: tokio_postgres::Error) -> &'static str {
    if error
        .code()
        .is_some_and(|code| code.code().starts_with("23"))
    {
        return "PostgreSQL rejected the change because it violates a constraint.";
    }
    failed(error)
}
