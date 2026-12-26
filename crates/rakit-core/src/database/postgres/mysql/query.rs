//! MySQL SQL validation and value decoding adapted from RaKit's database/mysql/query.rs.

use super::{Engine, Target, connect};
use crate::database::sqlite::{Outcome, Rows};
use mysql_async::{Error, prelude::Queryable};
use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::Instant,
};

const ONLY_SELECT: &str = "Run one MySQL SELECT statement without INTO or executable comments.";
const TIDB_SEQUENCE: &str = "Sequence changes are unavailable in the TiDB read query editor.";
const ONLY_CHANGE: &str = "Run one INSERT, UPDATE, or DELETE statement.";
const FAILED: &str = "MySQL could not run the query. Check the SQL and permissions.";
const CANCELED: &str = "Query canceled.";
const UNKNOWN: &str = "MySQL did not confirm the change. Refresh the data before retrying.";

fn sequence_function(word: &[u8]) -> bool {
    word.eq_ignore_ascii_case(b"NEXTVAL") || word.eq_ignore_ascii_case(b"SETVAL")
}

fn check_statement(
    sql: &str,
    mode: &str,
    write: bool,
    tidb_read: bool,
) -> Result<(), &'static str> {
    let invalid = if write { ONLY_CHANGE } else { ONLY_SELECT };
    let commands: &[&[u8]] = if write {
        &[b"INSERT", b"UPDATE", b"DELETE"]
    } else {
        &[b"SELECT"]
    };
    let no_backslash = mode.split(',').any(|value| value == "NO_BACKSLASH_ESCAPES");
    let ansi_quotes = mode.split(',').any(|value| value == "ANSI_QUOTES");
    let bytes = sql.as_bytes();
    let mut cursor = 0;
    let mut first = true;
    let mut ended = false;
    let mut sequence_prefix = 0;
    while let Some(&byte) = bytes.get(cursor) {
        let tail = &bytes[cursor..];
        if byte.is_ascii_whitespace() {
            cursor += 1;
        } else if byte == b'#'
            || (tail.starts_with(b"--")
                && tail
                    .get(2)
                    .is_some_and(|byte| matches!(byte, b' ' | b'\t' | b'\r' | b'\n')))
        {
            cursor += tail
                .iter()
                .position(|byte| matches!(byte, b'\r' | b'\n'))
                .unwrap_or(tail.len());
        } else if tail.starts_with(b"/*") {
            if tail.starts_with(b"/*!")
                || tail.starts_with(b"/*+")
                || tail.starts_with(b"/*M!")
                || tail.starts_with(b"/*m!")
            {
                return Err(invalid);
            }
            let end = tail[2..]
                .windows(2)
                .position(|pair| pair == b"*/")
                .ok_or(invalid)?;
            cursor += end + 4;
        } else if first {
            let command = commands
                .iter()
                .find(|command| {
                    tail.get(..command.len())
                        .is_some_and(|word| word.eq_ignore_ascii_case(command))
                        && !tail.get(command.len()).is_some_and(|byte| word_byte(*byte))
                })
                .ok_or(invalid)?;
            cursor += command.len();
            first = false;
        } else if ended {
            return Err(invalid);
        } else if byte == b';' {
            ended = true;
            sequence_prefix = 0;
            cursor += 1;
        } else if matches!(byte, b'\'' | b'"' | b'`') {
            let escape = !no_backslash && (byte == b'\'' || (byte == b'"' && !ansi_quotes));
            sequence_prefix = 0;
            cursor += 1;
            let start = cursor;
            loop {
                let next = *bytes.get(cursor).ok_or(invalid)?;
                cursor += 1;
                if next == b'\\' && escape {
                    cursor += 1;
                } else if next == byte {
                    if bytes.get(cursor) != Some(&byte) {
                        break;
                    }
                    cursor += 1;
                }
            }
            if tidb_read
                && (byte == b'`' || byte == b'"' && ansi_quotes)
                && sequence_function(&bytes[start..cursor - 1])
            {
                return Err(TIDB_SEQUENCE);
            }
        } else if word_byte(byte) {
            let end = tail
                .iter()
                .position(|byte| !word_byte(*byte))
                .unwrap_or(tail.len());
            let word = &tail[..end];
            if !write && word.eq_ignore_ascii_case(b"INTO") {
                return Err(invalid);
            }
            if tidb_read {
                if sequence_function(word)
                    || sequence_prefix == 2 && word.eq_ignore_ascii_case(b"FOR")
                {
                    return Err(TIDB_SEQUENCE);
                }
                sequence_prefix = if word.eq_ignore_ascii_case(b"NEXT") {
                    1
                } else if sequence_prefix == 1 && word.eq_ignore_ascii_case(b"VALUE") {
                    2
                } else {
                    0
                };
            }
            cursor += end;
        } else {
            sequence_prefix = 0;
            cursor += 1;
        }
    }
    if first { Err(invalid) } else { Ok(()) }
}

fn word_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'$') || !byte.is_ascii()
}

fn cell(value: &mysql_async::Value, column: &mysql_async::Column) -> Option<String> {
    use mysql_async::{Value, consts::ColumnType::*};
    use std::fmt::Write as _;
    Some(match value {
        Value::NULL => return None,
        Value::Bytes(bytes) => {
            let binary = matches!(
                column.column_type(),
                MYSQL_TYPE_BIT | MYSQL_TYPE_GEOMETRY | MYSQL_TYPE_VECTOR
            ) || (column.character_set() == 63
                && matches!(
                    column.column_type(),
                    MYSQL_TYPE_VARCHAR
                        | MYSQL_TYPE_VAR_STRING
                        | MYSQL_TYPE_STRING
                        | MYSQL_TYPE_TINY_BLOB
                        | MYSQL_TYPE_MEDIUM_BLOB
                        | MYSQL_TYPE_LONG_BLOB
                        | MYSQL_TYPE_BLOB
                ));
            if !binary {
                if let Ok(text) = std::str::from_utf8(bytes) {
                    // Keep one extra character so both grids can report truncation.
                    return Some(text.chars().take(257).collect());
                }
            }
            let mut text = String::from("0x");
            for byte in bytes.iter().take(128) {
                let _ = write!(text, "{byte:02x}");
            }
            text
        }
        Value::Int(value) => value.to_string(),
        Value::UInt(value) => value.to_string(),
        Value::Float(value) => value.to_string(),
        Value::Double(value) => value.to_string(),
        Value::Date(y, m, d, hh, mm, ss, micros) => {
            if matches!(column.column_type(), MYSQL_TYPE_DATE | MYSQL_TYPE_NEWDATE) {
                format!("{y:04}-{m:02}-{d:02}")
            } else if *micros == 0 {
                format!("{y:04}-{m:02}-{d:02} {hh:02}:{mm:02}:{ss:02}")
            } else {
                format!("{y:04}-{m:02}-{d:02} {hh:02}:{mm:02}:{ss:02}.{micros:06}")
            }
        }
        Value::Time(negative, days, hours, mm, ss, micros) => {
            let sign = if *negative { "-" } else { "" };
            let hours = u64::from(*days) * 24 + u64::from(*hours);
            if *micros == 0 {
                format!("{sign}{hours:02}:{mm:02}:{ss:02}")
            } else {
                format!("{sign}{hours:02}:{mm:02}:{ss:02}.{micros:06}")
            }
        }
    })
}

pub(in crate::database) fn statement_at(sql: &str, cursor: usize) -> &str {
    let bytes = sql.as_bytes();
    let mut offset = 0;
    let mut start = 0;
    let mut previous = "";
    while let Some(&byte) = bytes.get(offset) {
        let tail = &bytes[offset..];
        if byte == b'#'
            || tail.starts_with(b"--") && tail.get(2).is_some_and(u8::is_ascii_whitespace)
        {
            offset += tail
                .iter()
                .position(|byte| matches!(byte, b'\r' | b'\n'))
                .unwrap_or(tail.len());
        } else if let Some(comment) = tail.strip_prefix(b"/*") {
            offset += comment
                .windows(2)
                .position(|pair| pair == b"*/")
                .map_or(tail.len(), |end| end + 4);
        } else if matches!(byte, b'\'' | b'"' | b'`') {
            offset += 1;
            while let Some(&next) = bytes.get(offset) {
                offset += 1;
                if next == b'\\' && byte != b'`' {
                    offset = (offset + 1).min(bytes.len());
                } else if next == byte {
                    if bytes.get(offset) != Some(&byte) {
                        break;
                    }
                    offset += 1;
                }
            }
        } else if byte == b';' {
            let statement = sql[start..=offset].trim();
            if statement != ";" {
                if cursor <= offset + 1 {
                    return statement;
                }
                previous = statement;
            }
            offset += 1;
            start = offset;
        } else {
            offset += 1;
        }
    }
    let tail = sql[start..].trim();
    if tail.is_empty() { previous } else { tail }
}

pub(in crate::database) fn is_write(sql: &str) -> Result<bool, &'static str> {
    if sql.len() > 64 * 1024 || sql.contains('\0') {
        return Err(FAILED);
    }
    let mut text = sql.as_bytes().trim_ascii_start();
    loop {
        if text.starts_with(b"#")
            || text.starts_with(b"--") && text.get(2).is_some_and(u8::is_ascii_whitespace)
        {
            let end = text
                .iter()
                .position(|byte| matches!(byte, b'\n' | b'\r'))
                .ok_or(ONLY_SELECT)?;
            text = text[end..].trim_ascii_start();
        } else if let Some(comment) = text.strip_prefix(b"/*") {
            if matches!(comment.first(), Some(b'!' | b'+'))
                || comment.starts_with(b"M!")
                || comment.starts_with(b"m!")
            {
                return Err(ONLY_SELECT);
            }
            let end = comment
                .windows(2)
                .position(|bytes| bytes == b"*/")
                .ok_or(ONLY_SELECT)?;
            text = comment[end + 2..].trim_ascii_start();
        } else {
            let end = text
                .iter()
                .position(|byte| !word_byte(*byte))
                .unwrap_or(text.len());
            let word = &text[..end];
            return Ok([b"INSERT".as_slice(), b"UPDATE", b"DELETE"]
                .iter()
                .any(|command| word.eq_ignore_ascii_case(command)));
        }
    }
}

pub(in crate::database) async fn run(
    target: &Target,
    password: &[u8],
    sql: &str,
) -> Result<Rows, &'static str> {
    is_write(sql)?;
    connect(target, Some(password), async |client| {
        let start = Instant::now();
        let mode: String = client
            .query_first("SELECT @@session.sql_mode")
            .await
            .map_err(query_error)?
            .ok_or(FAILED)?;
        check_statement(sql, &mode, false, target.engine == Engine::Tidb)?;
        let begin = if target.engine == Engine::Tidb {
            "START TRANSACTION READ ONLY AS OF TIMESTAMP NOW(6)"
        } else {
            "START TRANSACTION READ ONLY"
        };
        client.query_drop(begin).await.map_err(query_error)?;
        let statement = client.prep(sql).await.map_err(query_error)?;
        if !statement.params().is_empty() {
            return Err("Replace SQL parameters with values before running the query.");
        }
        let mut result = client.exec_iter(statement, ()).await.map_err(query_error)?;
        let columns = result.columns_ref();
        let count = columns.len();
        let columns: Vec<_> = columns.iter().take(128).cloned().collect();
        let mut output = Rows {
            columns: columns
                .iter()
                .map(|column| column.name_str().into_owned())
                .collect(),
            truncated: count > columns.len(),
            ..Rows::default()
        };
        let mut remaining = 512 * 1024;
        while let Some(row) = result.next().await.map_err(query_error)? {
            let values: Vec<_> = columns
                .iter()
                .enumerate()
                .map(|(index, column)| {
                    row.as_ref(index)
                        .and_then(|value| cell(value, column))
                        .map(|text| match text.char_indices().nth(256) {
                            Some((end, _)) => {
                                output.truncated = true;
                                format!("{}…", &text[..end])
                            }
                            None => text,
                        })
                })
                .collect();
            let bytes = values.len() + values.iter().flatten().map(String::len).sum::<usize>();
            if output.rows.len() == 200 || bytes > remaining {
                output.truncated = true;
                break;
            }
            output.rows.push(values);
            remaining -= bytes;
        }
        output.elapsed_ms = start.elapsed().as_millis() as u64;
        Ok(output)
    })
    .await
}

pub(in crate::database) async fn write(
    target: &Target,
    password: &[u8],
    sql: &str,
    canceled: &AtomicBool,
) -> Result<Outcome, &'static str> {
    if !is_write(sql)? {
        return Err(ONLY_CHANGE);
    }
    let uncertain = AtomicBool::new(false);
    let result = connect(target, Some(password), async |client| {
        let start = Instant::now();
        let mode: String = client
            .query_first("SELECT @@session.sql_mode")
            .await
            .map_err(query_error)?
            .ok_or(FAILED)?;
        check_statement(sql, &mode, true, false)?;
        let begin = if target.engine == Engine::Tidb {
            "BEGIN PESSIMISTIC"
        } else {
            "START TRANSACTION READ WRITE"
        };
        client
            .query_drop("SET SESSION innodb_lock_wait_timeout = 3")
            .await
            .map_err(query_error)?;
        client.query_drop(begin).await.map_err(query_error)?;
        let statement = client.prep(sql).await.map_err(query_error)?;
        if !statement.columns().is_empty() {
            return Err("Remove RETURNING before running a write statement.");
        }
        if !statement.params().is_empty() {
            return Err("Replace SQL parameters with values before running the query.");
        }
        if canceled.load(Ordering::Acquire) {
            return Err(CANCELED);
        }
        // A nontransactional table can apply the statement before COMMIT.
        uncertain.store(true, Ordering::Relaxed);
        client.exec_drop(statement, ()).await.map_err(query_error)?;
        let rows = client.affected_rows();
        if canceled.load(Ordering::Acquire) {
            let _ = client.query_drop("ROLLBACK").await;
            return Err(UNKNOWN);
        }
        client.query_drop("COMMIT").await.map_err(query_error)?;
        uncertain.store(false, Ordering::Relaxed);
        Ok(Outcome::Changed {
            rows: usize::try_from(rows).unwrap_or(usize::MAX),
            elapsed_ms: start.elapsed().as_millis() as u64,
        })
    })
    .await;
    if result.is_err() && uncertain.load(Ordering::Relaxed) {
        return Err(UNKNOWN);
    }
    result
}

fn query_error(error: Error) -> &'static str {
    match error {
        Error::Server(error) if matches!(error.code, 1969 | 3024) => "Query timed out.",
        _ => FAILED,
    }
}
