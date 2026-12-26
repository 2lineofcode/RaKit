//! PostgreSQL query parsing and result wrapping adapted from RaKit's database/query_engine.rs.

use super::{Target, with_client, with_client_for};
use crate::database::sqlite::{
    Column, Filter, Operator, Outcome, Page, Rows, Sort,
    projected::{self, ResultPage},
};
use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

const EMPTY: &str = "Enter one SQL statement.";
const READ_ONLY: &str = "Run a read-only PostgreSQL query.";
const SINGLE: &str = "Run one SQL statement at a time.";
const INVALID: &str = "PostgreSQL could not run the query. Check the SQL and names.";
const PARAMS: &str = "Replace query parameters with SQL values before running.";
const BUSY: &str = "This PostgreSQL table is busy. Try again.";
/// Index builds and table rewrites outlast the 5 s limit of a query.
const DDL_BEGIN: &str = "BEGIN READ WRITE; SET LOCAL standard_conforming_strings = on;
     SET LOCAL statement_timeout = '60s'; SET LOCAL lock_timeout = '3s'";
const DDL_LIMIT: Duration = Duration::from_secs(75);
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

/// End of a PostgreSQL token whose contents are opaque to an editor.
pub fn quoted_or_comment_end(sql: &str, start: usize) -> Option<usize> {
    let bytes = sql.as_bytes();
    match bytes.get(start)? {
        b'\'' | b'"' => Some(pg_quoted_end(bytes, start)),
        b'$' => pg_dollar_end(sql, start),
        _ => pg_comment_end(bytes, start),
    }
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
    reason(error.code().map(|code| code.code()))
}

/// The reason for a server error, without the server's own message.
fn reason(code: Option<&str>) -> &'static str {
    match code {
        Some("25006" | "0A000") => READ_ONLY,
        Some("42601") => "PostgreSQL found a SQL syntax error.",
        Some("42P01") => "PostgreSQL could not find a referenced table or view.",
        Some("42703") => "PostgreSQL could not find a referenced column.",
        Some("42501") => "The PostgreSQL user does not have permission to run this query.",
        Some("42P02" | "42P18") => PARAMS,
        Some("55P03" | "40P01") => BUSY,
        Some("57014") => "PostgreSQL query timed out.",
        Some(code) if code.starts_with("23") => {
            "PostgreSQL rejected the change because it violates a constraint."
        }
        Some(code) if code.starts_with("22") => "PostgreSQL rejected a value for its type.",
        _ => INVALID,
    }
}

pub enum ReadResult {
    Raw(Rows),
    Projected(ResultPage),
}

pub struct PageRequest {
    pub size: u32,
    pub offset: u32,
    pub sort: Option<Sort>,
    pub filters: Vec<Filter>,
}

struct Projection {
    sql: String,
    table: String,
    fields: Vec<crate::database::sqlite::edit::Field>,
    writes: Option<super::edit::Writes>,
    order: Vec<(usize, bool)>,
    hidden_order_columns: usize,
    size: u32,
    offset: u32,
}

async fn projected_query(
    client: &super::Client,
    sql: &str,
    original: &tokio_postgres::Statement,
    embedded: Option<&str>,
) -> Result<Option<Projection>, tokio_postgres::Error> {
    let projection = sql.trim_start().get(6..).unwrap_or_default().trim_start();
    let keyword = projection
        .as_bytes()
        .iter()
        .take_while(|&&byte| pg_ident(byte))
        .count();
    if projection
        .get(..keyword)
        .is_some_and(|word| word.eq_ignore_ascii_case("DISTINCT"))
    {
        return Ok(None);
    }
    let Some(source) = projected::postgres_source(sql) else {
        return Ok(None);
    };
    let Some(oid) = original
        .columns()
        .first()
        .and_then(|column| column.table_oid())
    else {
        return Ok(None);
    };
    let indices = original
        .columns()
        .iter()
        .map(|column| {
            (column.table_oid() == Some(oid))
                .then(|| column.column_id())
                .flatten()
                .filter(|id| *id > 0)
        })
        .collect::<Option<Vec<_>>>();
    let Some(indices) = indices else {
        return Ok(None);
    };
    let Some(row) = client.query_opt(
        "SELECT n.nspname::pg_catalog.text, c.relname::pg_catalog.text,
            ARRAY(SELECT a.attname::pg_catalog.text FROM pg_catalog.unnest($3::pg_catalog.int2[]) WITH ORDINALITY AS p(attnum, pos)
                JOIN pg_catalog.pg_attribute a ON a.attrelid=c.oid AND a.attnum=p.attnum
                WHERE NOT a.attisdropped ORDER BY p.pos)
         FROM pg_catalog.pg_class c JOIN pg_catalog.pg_namespace n ON n.oid=c.relnamespace
         WHERE c.oid=$1 AND c.relkind='r' AND c.oid=pg_catalog.to_regclass($2)
            AND NOT EXISTS (SELECT 1 FROM pg_catalog.pg_inherits i WHERE i.inhparent=c.oid)",
        &[&oid, &source.table, &indices],
    ).await? else { return Ok(None); };
    let relation = super::Relation {
        schema: row.try_get(0)?,
        name: row.try_get(1)?,
        view: false,
    };
    let name = relation.qualified();
    if embedded.is_some_and(|current| current != name || source.limit == Some(0)) {
        return Ok(None);
    }
    let names: Vec<String> = row.try_get(2)?;
    let distinct: std::collections::HashSet<_> = names.iter().collect();
    if names.len() != indices.len() || distinct.len() != names.len() {
        return Ok(None);
    }
    let Ok(info) = super::columns(client, oid).await else {
        return Ok(None);
    };
    let keys: Vec<_> = info.iter().filter(|column| column.primary_key).collect();
    if info.len() > MAX_COLUMNS
        || keys.is_empty()
        || keys.iter().any(|column| !distinct.contains(&column.name))
    {
        return Ok(None);
    }
    let (fields, writes, _) = super::edit::fields(client, oid).await.unwrap_or_default();
    let mapped: Option<Vec<_>> = names
        .iter()
        .map(|name| fields.iter().find(|field| &field.name == name).cloned())
        .collect();
    let mut writes = writes.filter(|writes| {
        mapped.as_ref().is_some_and(|fields| {
            writes.delete || writes.duplicate || fields.iter().any(|field| !field.generated)
        })
    });
    if let Some(writes) = &mut writes {
        writes.add &= fields.len() == names.len();
    }
    let mut hidden = Vec::new();
    let mut order = Vec::new();
    for (column, descending) in &source.order {
        let index = if let Some(index) = original
            .columns()
            .iter()
            .position(|output| output.name() == column)
            .or_else(|| names.iter().position(|name| name == column))
        {
            index
        } else if let Some(index) = hidden.iter().position(|name| name == column) {
            names.len() + index
        } else if info.iter().any(|source| &source.name == column) {
            hidden.push(column.clone());
            names.len() + hidden.len() - 1
        } else {
            return Ok(None);
        };
        order.push((index, *descending));
    }
    for (index, name) in names.iter().enumerate() {
        if keys.iter().any(|key| &key.name == name)
            && !order.iter().any(|(position, _)| *position == index)
        {
            order.push((index, false));
        }
    }
    let mut augmented = sql[..source.projection_end].to_owned();
    if writes.is_some() {
        augmented.push_str(", tableoid, ctid::pg_catalog.text, xmin::pg_catalog.text");
    }
    for column in &hidden {
        augmented.push_str(&format!(", {}", super::identifier(column)));
    }
    augmented.push_str(&sql[source.projection_end..source.order_start]);
    let inner_order = order
        .iter()
        .map(|(index, descending)| {
            let ordinal = index
                + 1
                + if *index >= names.len() && writes.is_some() {
                    3
                } else {
                    0
                };
            let direction = if *descending { "DESC" } else { "ASC" };
            format!("{ordinal} {direction}")
        })
        .collect::<Vec<_>>()
        .join(", ");
    augmented.push_str(&format!(" ORDER BY {inner_order}"));
    let (size, offset) = if embedded.is_some() {
        (source.limit.unwrap_or(100).min(100) as u32, source.offset)
    } else {
        augmented.push_str(&sql[source.paging_start..]);
        (100, 0)
    };
    Ok(Some(Projection {
        sql: augmented,
        table: name,
        fields: mapped.unwrap_or_default(),
        writes,
        order,
        hidden_order_columns: hidden.len(),
        size,
        offset,
    }))
}

async fn output_info(client: &super::Client, columns: &[tokio_postgres::Column]) -> Vec<Column> {
    let tables: Vec<_> = columns
        .iter()
        .map(|column| column.table_oid().unwrap_or(0))
        .collect();
    let attributes: Vec<_> = columns
        .iter()
        .map(|column| column.column_id().unwrap_or(0))
        .collect();
    let origins = client
        .query(
            "SELECT a.attnotnull,
             EXISTS (SELECT 1 FROM pg_catalog.pg_constraint k
                 WHERE k.conrelid=a.attrelid AND k.contype='p' AND a.attnum=ANY(k.conkey))
         FROM pg_catalog.unnest($1::pg_catalog.oid[]) WITH ORDINALITY AS t(oid, pos)
         JOIN pg_catalog.unnest($2::pg_catalog.int2[]) WITH ORDINALITY AS c(attnum, pos) USING (pos)
         LEFT JOIN pg_catalog.pg_attribute a ON a.attrelid=t.oid AND a.attnum=c.attnum
         ORDER BY t.pos",
            &[&tables, &attributes],
        )
        .await
        .unwrap_or_default();
    columns
        .iter()
        .enumerate()
        .map(|(index, column)| {
            let origin = origins.get(index);
            Column {
                name: column.name().to_owned(),
                data_type: column.type_().name().to_owned(),
                not_null: origin
                    .and_then(|row| row.try_get::<_, Option<bool>>(0).ok().flatten())
                    .unwrap_or(false),
                primary_key: origin.and_then(|row| row.try_get(1).ok()).unwrap_or(false),
                default_value: None,
                comment: None,
            }
        })
        .collect()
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

pub async fn run(
    target: &Target,
    password: &[u8],
    sql: &str,
    embedded: Option<&str>,
    page: Option<PageRequest>,
    canceled: &AtomicBool,
) -> Result<ReadResult, &'static str> {
    if target.engine == super::Engine::ClickHouse {
        return super::clickhouse::run(target, password, sql)
            .await
            .map(ReadResult::Raw);
    }
    if target.engine.mysql_protocol() {
        return super::mysql::query::run(target, password, sql)
            .await
            .map(ReadResult::Raw);
    }
    if target.engine == super::Engine::Redshift {
        let (sql, _) = single(sql)?;
        let sql = super::redshift::statement(sql, false)?;
        let start = Instant::now();
        return with_client(target, Some(password), async |client| {
            super::redshift::query(client, &sql, start)
                .await
                .map(ReadResult::Raw)
        })
        .await;
    }
    let sql = pg_query_body(sql)?;
    if canceled.load(Ordering::Acquire) {
        return Err("Query canceled.");
    }
    with_client(target, Some(password), async |client| {
        let read = async {
        let start = Instant::now();
        let begin = if target.engine == super::Engine::Postgres {
            "BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY; SET LOCAL standard_conforming_strings = on"
        } else {
            "BEGIN READ ONLY; SET LOCAL standard_conforming_strings = on"
        };
        client
            .batch_execute(begin)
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

        let mut projected = None;
        if target.engine == super::Engine::Postgres && count <= MAX_COLUMNS {
            client
                .batch_execute("SAVEPOINT rakit_projection")
                .await
                .map_err(failed)?;
            projected = projected_query(client, sql, &original, embedded)
                .await
                .ok()
                .flatten();
            client
                .batch_execute("ROLLBACK TO SAVEPOINT rakit_projection")
                .await
                .map_err(failed)?;
        }
        let size = page.as_ref().map_or_else(
            || projected.as_ref().map_or(100, |projection| projection.size),
            |page| page.size.clamp(1, 100),
        );
        let mut offset = page.as_ref().map_or_else(
            || projected.as_ref().map_or(0, |projection| projection.offset),
            |page| page.offset,
        );
        let wrapped = |sql: &str, stamped: bool, hidden: usize| {
            let aliases: Vec<_> = (0..count).map(|index| format!("_rakit_{index}")).collect();
            let mut projection = aliases
                .iter()
                .take(MAX_COLUMNS)
                .map(|name| format!("pg_catalog.left(_rakit.{name}::pg_catalog.text, 257)"))
                .collect::<Vec<_>>()
                .join(", ");
            let mut aliases = aliases.join(", ");
            if stamped {
                aliases.push_str(", _rakit_oid, _rakit_tuple, _rakit_version");
                projection.push_str(", _rakit_oid, _rakit_tuple, _rakit_version");
            }
            for index in count..count + hidden {
                aliases.push_str(&format!(", _rakit_{index}"));
            }
            format!(
                "SELECT {projection} FROM (\n{sql}\n) AS _rakit ({aliases})"
            )
        };
        let mut total = None;
        let data = if let Some(projection) = &projected {
            let mut paged = wrapped(&projection.sql, projection.writes.is_some(), projection.hidden_order_columns);
            let column = |value: &str| value.parse::<usize>().ok().filter(|index| *index < count);
            let mut filters = Vec::new();
            let mut args: Vec<&(dyn tokio_postgres::types::ToSql + Sync)> = Vec::new();
            let mut ordering = Vec::new();
            if let Some(page) = &page {
                if page.filters.len() > crate::database::sqlite::MAX_FILTERS {
                    return Err(INVALID);
                }
                for filter in &page.filters {
                    let index = column(&filter.column).ok_or(INVALID)?;
                    let value = format!("_rakit._rakit_{index}");
                    let param = args.len() + 1;
                    if filter.operator.needs_value() {
                        if filter.value.len() > 2048 || filter.value.contains('\0') {
                            return Err("A filter value must be at most 2 KiB and contain no NUL characters.");
                        }
                        args.push(&filter.value);
                    }
                    filters.push(match filter.operator {
                        Operator::Contains => format!("pg_catalog.strpos(pg_catalog.lower({value}::pg_catalog.text), pg_catalog.lower(${param}::pg_catalog.text)) > 0"),
                        Operator::Equals => format!("{value}::pg_catalog.text = ${param}::pg_catalog.text"),
                        Operator::IsNull => format!("{value} IS NULL"),
                        Operator::IsNotNull => format!("{value} IS NOT NULL"),
                    });
                }
                if let Some(sort) = &page.sort {
                    ordering.push((column(&sort.column).ok_or(INVALID)?, sort.descending));
                }
            }
            if !filters.is_empty() {
                paged.push_str(&format!(" WHERE {}", filters.join(" AND ")));
            }
            ordering.extend(projection.order.iter().filter(|(index, _)| {
                page.as_ref().and_then(|page| page.sort.as_ref()).and_then(|sort| column(&sort.column)) != Some(*index)
            }).copied());
            let ordering = ordering.iter().map(|(index, descending)| {
                let direction = if *descending { "DESC" } else { "ASC" };
                format!("_rakit._rakit_{index} {direction}")
            }).collect::<Vec<_>>().join(", ");
            let at = |offset| format!("{paged} ORDER BY {ordering} LIMIT {} OFFSET {offset}", size + 1);
            client.batch_execute("SAVEPOINT rakit_stamped").await.map_err(failed)?;
            let data = match client.query(&at(offset), &args).await {
                Ok(data) if data.is_empty() && offset > 0 => {
                    offset = 0;
                    client.query(&at(0), &args).await.map_err(failed)?
                }
                Ok(data) => data,
                Err(error) if page.is_some() => return Err(failed(error)),
                Err(_) => {
                    projected = None;
                    client.batch_execute("ROLLBACK TO SAVEPOINT rakit_stamped").await.map_err(failed)?;
                    client.query(&format!("{} LIMIT {}", wrapped(sql, false, 0), MAX_ROWS + 1), &[])
                        .await.map_err(failed)?
                }
            };
            if projected.is_some() && data.len() > size as usize {
                total = count_rows(client, &paged, &args).await?;
            }
            data
        } else {
            if page.is_some() {
                return Err("Unable to read table data.");
            }
            client.query(&format!("{} LIMIT {}", wrapped(sql, false, 0), MAX_ROWS + 1), &[])
                .await.map_err(failed)?
        };
        let info = if target.engine == super::Engine::Postgres {
            client.batch_execute("SAVEPOINT rakit_output_info").await.map_err(failed)?;
            let info = output_info(client, &original.columns()[..count.min(MAX_COLUMNS)]).await;
            client.batch_execute("ROLLBACK TO SAVEPOINT rakit_output_info").await.map_err(failed)?;
            info
        } else {
            Vec::new()
        };
        client.batch_execute("ROLLBACK").await.map_err(failed)?;
        let mut result = Rows {
            info,
            columns: original
                .columns()
                .iter()
                .take(MAX_COLUMNS)
                .map(|column| column.name().to_owned())
                .collect(),
            truncated: count > MAX_COLUMNS || data.len() > MAX_ROWS,
            more_columns: count > MAX_COLUMNS,
            elapsed_ms: start.elapsed().as_millis() as u64,
            ..Rows::default()
        };
        let page_size = if projected.is_some() { size as usize } else { MAX_ROWS };
        let mut remaining = if projected.is_some() { usize::MAX } else { MAX_BYTES };
        for row in data.iter().take(page_size) {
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
        let Some(Projection { table, fields, writes, .. }) = projected else {
            return Ok(ReadResult::Raw(result));
        };
        let mut snapshots: Vec<_> = writes.as_ref().map_or_else(Vec::new, |writes| {
            data.iter().take(result.rows.len())
                .map(|row| super::edit::snapshot(row, writes.oid, &fields, writes)).collect()
        });
        let fields = if writes.is_some() && fields.iter().any(|field| !field.generated) { fields } else { Vec::new() };
        result.truncated |= super::clip_page(&mut result.rows, &mut snapshots);
        let more = data.len() > page_size;
        // Rows are bounded by the outer projection and page size.
        Ok(ReadResult::Projected(ResultPage {
            postgres: true,
            table,
            size,
            offset,
            fields: fields.clone(),
            page: Page {
                total: total.or_else(|| (!more).then_some(u64::from(offset) + result.rows.len() as u64)),
                rows: result,
                more,
                info: Vec::new(),
                fields,
                postgres_writes: writes,
                search_documents: None,
                mongo_fingerprints: Vec::new(),
                mongo_collection: None,
                snapshots,
            },
        }))
        };
        if target.engine != super::Engine::Postgres {
            return read.await;
        }
        tokio::select! {
            result = read => result,
            () = requested(canceled) => Err(cancel_statement(client, target).await),
        }
    })
    .await
}

/// A dedicated connection rolls back if it closes before COMMIT.
pub const COLUMN_TYPES: [&str; 5] = ["BIGINT", "TEXT", "DOUBLE PRECISION", "BOOLEAN", "BYTEA"];

pub async fn create_relation(
    target: &Target,
    password: &[u8],
    schema: &str,
    change: &crate::database::sqlite::schema::Change,
) -> Result<(), &'static str> {
    use super::{Engine, identifier};
    use crate::database::sqlite::schema::Change;

    const FAILED: &str = "Unable to create the PostgreSQL relation. Check permissions and SQL.";
    const UNKNOWN: &str =
        "PostgreSQL did not confirm the change. Refresh the catalog before retrying.";
    fn name(value: &str) -> bool {
        !value.is_empty()
            && value.len() <= 63
            && value.trim() == value
            && !value.chars().any(char::is_control)
    }
    if target.engine != Engine::Postgres
        || !name(schema)
        || schema.starts_with("pg_")
        || schema == "information_schema"
    {
        return Err("Choose a valid database schema.");
    }
    let sql = match change {
        Change::CreateTable {
            name: table,
            columns,
        } => {
            if !name(table) {
                return Err("Enter a valid table name.");
            }
            if !(1..=64).contains(&columns.len()) {
                return Err("A table needs between 1 and 64 columns.");
            }
            let mut names = std::collections::HashSet::new();
            let mut primary = Vec::new();
            let mut definitions = Vec::new();
            for column in columns {
                if !name(&column.name) {
                    return Err("Enter a valid column name.");
                }
                if !names.insert(&column.name) {
                    return Err("Column names must be unique.");
                }
                let kind = COLUMN_TYPES
                    .get(column.kind)
                    .ok_or("Choose a valid column type.")?;
                let column_name = identifier(&column.name);
                let required = if column.required || column.primary {
                    " NOT NULL"
                } else {
                    ""
                };
                definitions.push(format!("{column_name} {kind}{required}"));
                if column.primary {
                    primary.push(column_name);
                }
            }
            if !primary.is_empty() {
                definitions.push(format!("PRIMARY KEY ({})", primary.join(", ")));
            }
            format!(
                "CREATE TABLE {}.{} ({})",
                identifier(schema),
                identifier(table),
                definitions.join(", ")
            )
        }
        Change::CreateView { name: view, query } => {
            if !name(view) {
                return Err("Enter a valid view name.");
            }
            let query = pg_query_body(query)?;
            format!(
                "CREATE VIEW {}.{} AS {query}",
                identifier(schema),
                identifier(view)
            )
        }
        _ => return Err(FAILED),
    };
    let committing = AtomicBool::new(false);
    let result = with_client_for(target, Some(password), DDL_LIMIT, async |client| {
        let failed = |error| ddl_failed(error, FAILED);
        client.batch_execute(DDL_BEGIN).await.map_err(failed)?;
        let statement = client.prepare(&sql).await.map_err(failed)?;
        client.execute(&statement, &[]).await.map_err(failed)?;
        committing.store(true, Ordering::Relaxed);
        client.batch_execute("COMMIT").await.map_err(|_| UNKNOWN)
    })
    .await;
    if result.is_err() && committing.load(Ordering::Relaxed) {
        return Err(UNKNOWN);
    }
    result
}

#[derive(Clone, PartialEq, Eq)]
pub struct SchemaPreview {
    pub sql: String,
    revision: String,
}

pub async fn alter_relation(
    target: &Target,
    password: &[u8],
    relation: &super::Relation,
    change: &crate::database::sqlite::schema::Change,
    confirmation: Option<&SchemaPreview>,
) -> Result<Option<SchemaPreview>, &'static str> {
    use super::{Engine, identifier};
    use crate::database::sqlite::schema::{Change, EVENTS, RULES, TIMINGS, default_value};
    const INVALID: &str = "Check the schema change fields.";
    const READ: &str = "Unable to read the current schema.";
    const WRITE: &str =
        "Unable to apply the schema change. Check permissions, dependencies, and existing data.";
    const UNKNOWN: &str =
        "PostgreSQL did not confirm the change. Refresh the catalog before retrying.";
    if target.engine != Engine::Postgres
        || relation.view
        || relation.schema.starts_with("pg_")
        || relation.schema == "information_schema"
    {
        return Err(INVALID);
    }
    let checked = |name: &str| {
        (!name.is_empty()
            && name.len() <= 63
            && name.trim() == name
            && !name.chars().any(char::is_control))
        .then(|| identifier(name))
        .ok_or(INVALID)
    };
    checked(&relation.schema)?;
    checked(&relation.name)?;
    let table = relation.qualified();
    let existing_index = match change {
        Change::SaveIndex { existing, .. } => existing.as_deref(),
        Change::DropIndex(name) => Some(name.as_str()),
        _ => None,
    };
    let existing_trigger = match change {
        Change::SavePostgresTrigger { existing, .. } => existing.as_deref(),
        Change::DropTrigger(name) => Some(name.as_str()),
        _ => None,
    };
    let existing_key = match change {
        Change::SaveForeignKey { existing, .. } => existing.as_deref(),
        Change::DropForeignKey(name) => Some(name.as_str()),
        _ => None,
    };
    let mut statements = Vec::new();
    if let Some(name) = existing_key {
        statements.push(format!(
            "ALTER TABLE {table} DROP CONSTRAINT {}",
            checked(name)?
        ));
    }
    if let Some(name) = existing_trigger {
        statements.push(format!("DROP TRIGGER {} ON {table}", checked(name)?));
    }
    if let Some(name) = existing_index {
        statements.push(format!(
            "DROP INDEX {}.{}",
            checked(&relation.schema)?,
            checked(name)?
        ));
    }
    let sql = match change {
        Change::SaveIndex {
            name,
            columns,
            unique,
            ..
        } => {
            if !(1..=32).contains(&columns.len()) {
                return Err(INVALID);
            }
            let columns = columns
                .iter()
                .map(|column| checked(column))
                .collect::<Result<Vec<_>, _>>()?
                .join(", ");
            let unique = if *unique { "UNIQUE " } else { "" };
            Some(format!(
                "CREATE {unique}INDEX {} ON {table} ({columns})",
                checked(name)?
            ))
        }
        Change::SavePostgresTrigger {
            name,
            timing,
            event,
            function_schema,
            function_name,
            ..
        } => {
            let timing = TIMINGS.get(*timing).ok_or(INVALID)?;
            let event = EVENTS.get(*event).ok_or(INVALID)?;
            Some(format!(
                "CREATE TRIGGER {} {timing} {event} ON {table} FOR EACH ROW EXECUTE FUNCTION {}.{}()",
                checked(name)?,
                checked(function_schema)?,
                checked(function_name)?
            ))
        }
        Change::SaveForeignKey {
            name,
            columns,
            target_schema,
            target_table,
            target_columns,
            update,
            delete,
            ..
        } => {
            if columns.len() != target_columns.len() {
                return Err("Select the same number of source and referenced columns.");
            }
            if !(1..=32).contains(&columns.len())
                || target_schema.starts_with("pg_")
                || target_schema == "information_schema"
            {
                return Err(INVALID);
            }
            let names = |columns: &[String]| {
                columns
                    .iter()
                    .map(|name| checked(name))
                    .collect::<Result<Vec<_>, _>>()
                    .map(|names| names.join(", "))
            };
            let update = RULES.get(*update).ok_or(INVALID)?;
            let delete = RULES.get(*delete).ok_or(INVALID)?;
            Some(format!(
                "ALTER TABLE {table} ADD CONSTRAINT {} FOREIGN KEY ({}) REFERENCES {}.{} ({}) ON UPDATE {update} ON DELETE {delete}",
                checked(name)?,
                names(columns)?,
                checked(target_schema)?,
                checked(target_table)?,
                names(target_columns)?
            ))
        }
        Change::DropIndex(_) | Change::DropTrigger(_) | Change::DropForeignKey(_) => None,
        change => Some(match change {
            Change::RenameTable(name) => {
                format!("ALTER TABLE {table} RENAME TO {}", checked(name)?)
            }
            Change::RenameColumn { column, name } => {
                format!(
                    "ALTER TABLE {table} RENAME COLUMN {} TO {}",
                    checked(column)?,
                    checked(name)?
                )
            }
            Change::DropColumn(column) => {
                format!("ALTER TABLE {table} DROP COLUMN {}", checked(column)?)
            }
            Change::AddColumn { column, default } => {
                let name = checked(&column.name)?;
                let kind = COLUMN_TYPES.get(column.kind).ok_or(INVALID)?;
                let required = if column.required { " NOT NULL" } else { "" };
                let default = if default.trim().is_empty() {
                    String::new()
                } else {
                    format!(" DEFAULT {}", default_value(default)?)
                };
                format!("ALTER TABLE {table} ADD COLUMN {name} {kind}{required}{default}")
            }
            Change::ColumnType { column, kind } => {
                let kind = COLUMN_TYPES.get(*kind).ok_or(INVALID)?;
                format!(
                    "ALTER TABLE {table} ALTER COLUMN {} TYPE {kind}",
                    checked(column)?
                )
            }
            Change::ColumnDefault { column, value } => {
                let action = if value.trim().is_empty() {
                    "DROP DEFAULT".to_owned()
                } else {
                    format!("SET DEFAULT {}", default_value(value)?)
                };
                format!(
                    "ALTER TABLE {table} ALTER COLUMN {} {action}",
                    checked(column)?
                )
            }
            Change::ColumnRequired { column, required } => {
                let action = if *required { "SET" } else { "DROP" };
                format!(
                    "ALTER TABLE {table} ALTER COLUMN {} {action} NOT NULL",
                    checked(column)?
                )
            }
            Change::Comment { column, text } => {
                if text.len() > 4096 || text.contains('\0') {
                    return Err(INVALID);
                }
                let literal = format!("E'{}'", text.replace('\\', "\\\\").replace('\'', "''"));
                match column {
                    Some(column) => format!(
                        "COMMENT ON COLUMN {table}.{} IS {literal}",
                        checked(column)?
                    ),
                    None => format!("COMMENT ON TABLE {table} IS {literal}"),
                }
            }
            _ => return Err(INVALID),
        }),
    };
    statements.extend(sql);
    let sql = statements.join(";\n");
    let committing = AtomicBool::new(false);
    let limit = if confirmation.is_some() {
        DDL_LIMIT
    } else {
        super::READ_LIMIT
    };
    let result = with_client_for(target, Some(password), limit, async |client| {
        let failed = |error| ddl_failed(error, WRITE);
        let begin = if confirmation.is_some() {
            DDL_BEGIN
        } else {
            "BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY"
        };
        client.batch_execute(begin).await.map_err(failed)?;
        if confirmation.is_some() {
            client.batch_execute(&format!("LOCK TABLE {table} IN ACCESS EXCLUSIVE MODE"))
                .await.map_err(failed)?;
        }
        let row = client.query_opt(
            "SELECT pg_catalog.concat_ws('|', c.oid, c.xmin::pg_catalog.text,
                (SELECT pg_catalog.string_agg(pg_catalog.concat_ws(':', i.indexrelid, pg_catalog.pg_get_indexdef(i.indexrelid)), ',' ORDER BY i.indexrelid)
                 FROM pg_catalog.pg_index i WHERE i.indrelid=c.oid),
                (SELECT pg_catalog.string_agg(a.xmin::pg_catalog.text, ',' ORDER BY a.attnum) FROM pg_catalog.pg_attribute a WHERE a.attrelid=c.oid),
                (SELECT pg_catalog.string_agg(d.xmin::pg_catalog.text, ',' ORDER BY d.oid) FROM pg_catalog.pg_attrdef d WHERE d.adrelid=c.oid),
                (SELECT pg_catalog.string_agg(pg_catalog.concat_ws(':', t.oid, t.xmin::pg_catalog.text), ',' ORDER BY t.oid)
                 FROM pg_catalog.pg_trigger t WHERE t.tgrelid=c.oid),
                (SELECT pg_catalog.string_agg(k.xmin::pg_catalog.text, ',' ORDER BY k.oid) FROM pg_catalog.pg_constraint k WHERE k.conrelid=c.oid),
                (SELECT pg_catalog.string_agg(d.xmin::pg_catalog.text, ',' ORDER BY d.objsubid) FROM pg_catalog.pg_description d
                 WHERE d.objoid=c.oid AND d.classoid='pg_catalog.pg_class'::pg_catalog.regclass)), c.oid
             FROM pg_catalog.pg_class c JOIN pg_catalog.pg_namespace n ON n.oid=c.relnamespace
             WHERE n.nspname::pg_catalog.text=$1 AND c.relname::pg_catalog.text=$2 AND c.relkind IN ('r','p')",
            &[&relation.schema, &relation.name],
        ).await.map_err(|_| READ)?.ok_or("This table is unavailable for schema editing.")?;
        let oid: u32 = row.try_get(1).map_err(|_| READ)?;
        if let Some(name) = existing_key {
            client.query_opt(
                "SELECT oid FROM pg_catalog.pg_constraint
                 WHERE conrelid=$1 AND conname::pg_catalog.text=$2 AND contype='f' AND conparentid=0",
                &[&oid, &name],
            ).await.map_err(|_| READ)?.ok_or("This foreign key is unavailable for schema editing.")?;
        }
        if let Some(name) = existing_trigger {
            client.query_opt(
                "SELECT oid FROM pg_catalog.pg_trigger
                 WHERE tgrelid=$1 AND tgname::pg_catalog.text=$2 AND NOT tgisinternal AND tgparentid=0",
                &[&oid, &name],
            ).await.map_err(|_| READ)?.ok_or("This trigger is unavailable for schema editing.")?;
        }
        let index_oid = if let Some(name) = existing_index {
            let index = client.query_opt(
                "SELECT i.indexrelid FROM pg_catalog.pg_index i
                 JOIN pg_catalog.pg_class c ON c.oid=i.indexrelid
                 WHERE i.indrelid=$1 AND c.relname::pg_catalog.text=$2
                 AND NOT EXISTS (SELECT 1 FROM pg_catalog.pg_constraint k
                     WHERE k.conindid=i.indexrelid AND k.contype IN ('p','u','x'))",
                &[&oid, &name],
            ).await.map_err(|_| READ)?.ok_or("This index is unavailable for schema editing.")?;
            Some(index.try_get::<_, u32>(0).map_err(|_| READ)?)
        } else {
            None
        };
        let mut revision: String = row.try_get(0).map_err(|_| READ)?;
        if let Change::SavePostgresTrigger { function_schema, function_name, .. } = change {
            let function = client.query_opt(
                "SELECT pg_catalog.concat_ws(':', p.oid, p.xmin::pg_catalog.text)
                 FROM pg_catalog.pg_proc p JOIN pg_catalog.pg_namespace n ON n.oid=p.pronamespace
                 WHERE n.nspname::pg_catalog.text=$1 AND p.proname::pg_catalog.text=$2
                    AND p.pronargs=0 AND p.prorettype='pg_catalog.trigger'::pg_catalog.regtype",
                &[function_schema, function_name],
            ).await.map_err(|_| READ)?.ok_or("Choose an existing PostgreSQL trigger function.")?;
            revision.push('|');
            revision.push_str(function.try_get::<_, &str>(0).map_err(|_| READ)?);
        }
        let preview = SchemaPreview { sql, revision };
        let Some(confirmation) = confirmation else { return Ok(Some(preview)); };
        if confirmation != &preview {
            return Err("The schema changed. Generate a new preview before applying.");
        }
        for sql in &statements {
            let statement = client.prepare(sql).await.map_err(failed)?;
            client.execute(&statement, &[]).await.map_err(failed)?;
        }
        if let Some(oid) = index_oid
            && client.query_opt("SELECT oid FROM pg_catalog.pg_class WHERE oid=$1", &[&oid])
                .await.map_err(|_| READ)?.is_some()
        {
            return Err("The schema changed. Generate a new preview before applying.");
        }
        committing.store(true, Ordering::Relaxed);
        let result = client.batch_execute("COMMIT").await;
        if result.as_ref().is_err_and(|error| error.code().is_none()) {
            return Err(UNKNOWN);
        }
        committing.store(false, Ordering::Relaxed);
        result.map_err(failed)?;
        Ok(None)
    }).await;
    if result.is_err() && committing.load(Ordering::Relaxed) {
        Err(UNKNOWN)
    } else {
        result
    }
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
    match error.code().map(|code| code.code()) {
        Some("25006") => "This PostgreSQL database or column is read-only.",
        code => reason(code),
    }
}

fn ddl_failed(error: tokio_postgres::Error, fallback: &'static str) -> &'static str {
    ddl_reason(error.code().map(|code| code.code()), fallback)
}

fn ddl_reason(code: Option<&str>, fallback: &'static str) -> &'static str {
    match code {
        Some("57014") => "The schema change took too long and was rolled back.",
        Some("55P03" | "40P01") => BUSY,
        Some("42601") => "PostgreSQL found a SQL syntax error.",
        Some("42501") => "The PostgreSQL user does not have permission to run this query.",
        _ => fallback,
    }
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

#[cfg(test)]
mod error_tests {
    use super::*;

    #[test]
    fn keeps_the_reason_of_a_server_error() {
        assert_eq!(
            reason(Some("42601")),
            "PostgreSQL found a SQL syntax error."
        );
        assert_eq!(reason(Some("40P01")), BUSY);
        assert_eq!(reason(None), INVALID);
        assert_eq!(
            ddl_reason(Some("57014"), INVALID),
            "The schema change took too long and was rolled back."
        );
    }
}
