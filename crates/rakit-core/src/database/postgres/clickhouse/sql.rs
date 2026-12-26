//! ClickHouse statement validation adapted from RaKit’s ClickHouse SQL adapter.
use std::{borrow::Cow, sync::LazyLock};

pub(in crate::database) fn identifier(name: &str) -> String {
    format!("`{}`", name.replace('\\', "\\\\").replace('`', "\\`"))
}

pub(super) fn read_statement(sql: &str) -> Result<&str, &'static str> {
    let (body, keyword, _) = statement(sql)?;
    if [
        "SELECT", "WITH", "SHOW", "DESCRIBE", "DESC", "EXPLAIN", "EXISTS",
    ]
    .iter()
    .any(|word| keyword.eq_ignore_ascii_case(word))
    {
        Ok(body)
    } else {
        Err("Run a read-only query or one INSERT, UPDATE, or DELETE.")
    }
}

pub(super) fn write_statement(sql: &str) -> Result<(Cow<'_, str>, bool), &'static str> {
    const WRITE_ONLY: &str = "Run one INSERT, UPDATE, or DELETE statement.";
    let (body, keyword, tokens) = statement(sql)?;
    if tokens
        .iter()
        .any(|value| value.eq_ignore_ascii_case("SETTINGS"))
    {
        return Err("Remove SETTINGS before running a ClickHouse write.");
    }
    if keyword.eq_ignore_ascii_case("INSERT") {
        return Ok((Cow::Borrowed(body), true));
    }
    if keyword.eq_ignore_ascii_case("DELETE") {
        return Ok((Cow::Borrowed(body), false));
    }
    const IDENT: &str = r#"(?:`(?:[^`\\]|\\.)+`|"(?:[^"\\]|\\.)+"|[a-z_][a-z_0-9]*)"#;
    static UPDATE: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(&format!(
            r"(?is)^UPDATE\s+(?<target>{IDENT}(?:\s*\.\s*{IDENT})?)\s+SET\s+"
        ))
        .expect("fixed ClickHouse UPDATE grammar")
    });
    static ALTER: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(&format!(
            r"(?is)^ALTER\s+TABLE\s+{IDENT}(?:\s*\.\s*{IDENT})?\s+(?:UPDATE|DELETE)\s+"
        ))
        .expect("fixed ClickHouse mutation grammar")
    });
    let prefix = UPDATE.captures(body);
    if prefix.is_none() && !ALTER.is_match(body) {
        return Err(WRITE_ONLY);
    }
    let where_index = tokens
        .iter()
        .position(|value| value.eq_ignore_ascii_case("WHERE"))
        .ok_or(WRITE_ONLY)?;
    if tokens[where_index + 1..].contains(&",") {
        return Err(WRITE_ONLY);
    }
    if let Some(prefix) = prefix {
        // Traditional mutations also support servers without persisted lightweight-update columns.
        let tail = &body[prefix.get(0).ok_or(WRITE_ONLY)?.end()..];
        return Ok((
            Cow::Owned(format!("ALTER TABLE {} UPDATE {tail}", &prefix["target"])),
            false,
        ));
    }
    Ok((Cow::Borrowed(body), false))
}

pub(in crate::database) fn is_write(sql: &str) -> Result<bool, &'static str> {
    let (_, keyword, _) = statement(sql)?;
    if ["INSERT", "UPDATE", "DELETE", "ALTER"]
        .iter()
        .any(|word| keyword.eq_ignore_ascii_case(word))
    {
        write_statement(sql)?;
        Ok(true)
    } else {
        read_statement(sql)?;
        Ok(false)
    }
}

fn statement(sql: &str) -> Result<(&str, &str, Vec<&str>), &'static str> {
    if sql.len() > 64 * 1024 || sql.contains('\0') {
        return Err("Enter a ClickHouse SQL statement of at most 64 KiB.");
    }
    let bytes = sql.as_bytes();
    let (mut index, mut start, mut end, mut terminated) = (0, None, 0, false);
    let mut tokens = Vec::new();
    let mut depth: usize = 0;
    while let Some(&byte) = bytes.get(index) {
        if byte.is_ascii_whitespace() {
            index += 1;
        } else if bytes[index..].starts_with(b"--") || byte == b'#' {
            index = bytes[index..]
                .iter()
                .position(|&b| b == b'\n' || b == b'\r')
                .map_or(bytes.len(), |i| index + i);
        } else if bytes[index..].starts_with(b"/*") {
            let mut depth = 1;
            index += 2;
            while index < bytes.len() && depth > 0 {
                if bytes[index..].starts_with(b"/*") {
                    depth += 1;
                    index += 2;
                } else if bytes[index..].starts_with(b"*/") {
                    depth -= 1;
                    index += 2;
                } else {
                    index += 1;
                }
            }
            if depth != 0 {
                return Err("Close the SQL comment before running it.");
            }
        } else if terminated {
            return Err("Run one SQL statement at a time.");
        } else if byte == b';' {
            terminated = true;
            index += 1;
        } else {
            start.get_or_insert(index);
            index += 1;
            if byte == b'(' {
                depth += 1;
            } else if byte == b')' {
                depth = depth.saturating_sub(1);
            } else if depth == 0 && byte == b',' {
                tokens.push(&sql[index - 1..index]);
            } else if byte.is_ascii_alphabetic() || byte == b'_' {
                let from = index - 1;
                while bytes
                    .get(index)
                    .is_some_and(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'$'))
                {
                    index += 1;
                }
                if depth == 0 {
                    tokens.push(&sql[from..index]);
                }
            } else if matches!(byte, b'\'' | b'"' | b'`') {
                loop {
                    match bytes.get(index) {
                        None => {
                            return Err("Close the SQL identifier or string before running it.");
                        }
                        Some(b'\\') => index += 2,
                        Some(&ch) if ch == byte => {
                            index += 1;
                            if bytes.get(index) != Some(&byte) {
                                break;
                            }
                            index += 1;
                        }
                        _ => index += 1,
                    }
                }
            }
            end = index;
        }
    }
    let body = &sql[start.ok_or("Enter one SQL statement.")?..end];
    let keyword_end = body.bytes().take_while(u8::is_ascii_alphabetic).count();
    Ok((body, &body[..keyword_end], tokens))
}
