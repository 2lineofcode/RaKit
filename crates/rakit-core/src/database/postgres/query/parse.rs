use super::{INVALID, READ_ONLY};
use crate::database::postgres::Engine;

const EMPTY: &str = "Enter one SQL statement.";
const SINGLE: &str = "Run one SQL statement at a time.";

pub(super) fn pg_ident(byte: u8) -> bool {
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

/// End of a PostgreSQL token whose contents are opaque to an editor.
pub fn quoted_or_comment_end(sql: &str, start: usize) -> Option<usize> {
    let bytes = sql.as_bytes();
    match bytes.get(start)? {
        b'\'' | b'"' => Some(pg_quoted_end(bytes, start)),
        b'$' => pg_dollar_end(sql, start),
        _ => pg_comment_end(bytes, start),
    }
}

pub const PLAN_PREFIX: &str = "EXPLAIN (FORMAT TEXT) ";

pub(super) fn read_query(sql: &str) -> Result<(&str, bool), &'static str> {
    if let Some(body) = sql.strip_prefix(PLAN_PREFIX) {
        // Only the fixed prefix is admitted. User options such as ANALYZE execute SQL.
        pg_query_body(body)?;
        return Ok((single(sql)?.0, true));
    }
    Ok((pg_query_body(sql)?, false))
}

pub(super) fn pg_query_body(sql: &str) -> Result<&str, &'static str> {
    let (sql, keyword) = single(sql)?;
    if !matches!(keyword.as_str(), "select" | "with" | "values" | "table") {
        return Err(READ_ONLY);
    }
    Ok(sql)
}

pub fn is_write(_: Engine, sql: &str) -> Result<bool, &'static str> {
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
pub fn statement_at(_: Engine, sql: &str, cursor: usize) -> &str {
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

#[test]
fn explain_plan_accepts_one_read_and_no_execution_options() {
    assert!(matches!(
        read_query("EXPLAIN (FORMAT TEXT) SELECT 1;"),
        Ok((_, true))
    ));
    for body in [
        "ANALYZE SELECT 1",
        "SELECT 1; SELECT 2",
        "DELETE FROM t",
        "",
    ] {
        assert!(read_query(&format!("{PLAN_PREFIX}{body}")).is_err());
    }
    assert!(read_query("EXPLAIN ANALYZE SELECT 1").is_err());
}
