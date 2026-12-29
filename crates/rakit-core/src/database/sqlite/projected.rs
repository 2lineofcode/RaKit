//! The direct SELECT grammar and bounded result window from RaKit browse.rs.

use super::{
    CANCELED, DEADLINE, Filter, MAX_SQL_BYTES, Page, Sort, authorize, edit, open, read_page, single,
};
use regex::Regex;
use rusqlite::{Connection, OpenFlags, OptionalExtension, config::DbConfig, hooks::AuthContext};
use std::{
    path::Path,
    sync::{
        Arc, LazyLock,
        atomic::{AtomicBool, Ordering},
    },
    time::Instant,
};

const IDENT: &str = r#"(?:"(?:[^"]|"")*"|[A-Za-z_][A-Za-z_0-9]*)"#;

static SELECT: LazyLock<Regex> = LazyLock::new(|| {
    let literal = r"(?:'(?:[^'\\]|'')*'|[+-]?[0-9]+(?:\.[0-9]+)?|TRUE|FALSE|NULL)";
    let predicate = format!(
        r"{IDENT}\s*(?:(?:<>|!=|<=|>=|=|<|>)\s*{literal}|\s+(?:NOT\s+)?LIKE\s+{literal}|\s+IS\s+(?:NOT\s+)?NULL)"
    );
    let order = format!(r"{IDENT}(?:\s+(?:ASC|DESC))?");
    let column = format!(r"{IDENT}(?:\s+(?:AS\s+)?{IDENT})?");
    Regex::new(&format!(
        r"(?i)^\s*SELECT\s+(?:\*|{column}(?:\s*,\s*{column})*)(?<from>\s+FROM\s+)(?:(?<schema>{IDENT})\s*\.\s*)?(?<name>{IDENT})(?:\s+WHERE\s+(?<predicate>{predicate}(?:\s+AND\s+{predicate})*))?(?<ordering>\s+ORDER\s+BY\s+(?<order>{order}(?:\s*,\s*{order})*))?(?<paging>\s+LIMIT\s+(?<limit>[0-9]+)(?:\s+OFFSET\s+(?<offset>[0-9]+))?)?\s*;?\s*\z"
    )).expect("fixed direct SELECT grammar")
});
static SORT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(r"(?i)({IDENT})(?:\s+(ASC|DESC))?")).expect("fixed ORDER BY grammar")
});

pub(in crate::database) struct PostgresSource {
    pub projection_end: usize,
    pub paging_start: usize,
    pub order_start: usize,
    pub table: String,
    pub order: Vec<(String, bool)>,
    pub limit: Option<u64>,
    pub offset: u32,
}

pub(in crate::database) fn postgres_source(sql: &str) -> Option<PostgresSource> {
    let parsed = SELECT.captures(sql)?;
    let table = match parsed.name("schema") {
        Some(schema) => format!("{}.{}", schema.as_str(), &parsed["name"]),
        None => parsed["name"].to_owned(),
    };
    let order = parsed.name("order").map_or_else(Vec::new, |order| {
        SORT.captures_iter(order.as_str())
            .map(|term| {
                let name = if term[1].starts_with('"') {
                    identifier(&term[1])
                } else {
                    term[1].to_ascii_lowercase()
                };
                (
                    name,
                    term.get(2)
                        .is_some_and(|direction| direction.as_str().eq_ignore_ascii_case("DESC")),
                )
            })
            .collect()
    });
    let limit = parsed
        .name("limit")
        .map(|value| value.as_str().parse())
        .transpose()
        .ok()?;
    let offset = parsed
        .name("offset")
        .map(|value| value.as_str().parse())
        .transpose()
        .ok()?
        .unwrap_or(0);
    let paging_start = parsed
        .name("paging")
        .map_or(sql.len(), |paging| paging.start());
    let order_start = parsed
        .name("ordering")
        .map_or(paging_start, |ordering| ordering.start());
    Some(PostgresSource {
        projection_end: parsed.name("from")?.start(),
        paging_start,
        order_start,
        table,
        order,
        limit,
        offset,
    })
}

/// Sync pagination on a table's direct SELECT without rewriting the projection
/// or predicates, including source text containing literal semicolons.
pub fn page_sql(sql: &str, size: u32, offset: u32) -> Option<String> {
    let parsed = SELECT.captures(sql)?;
    let bound = |name| parsed.name(name)?.as_str().parse::<u32>().ok();
    if (bound("limit").unwrap_or(100), bound("offset").unwrap_or(0)) == (size, offset) {
        return None;
    }
    let body = if let Some(paging) = parsed.name("paging") {
        &sql[..paging.start()]
    } else {
        sql.trim_end().trim_end_matches(';').trim_end()
    };
    let offset = if offset == 0 {
        String::new()
    } else {
        format!(" OFFSET {offset}")
    };
    Some(format!("{body} LIMIT {size}{offset};"))
}

fn identifier(input: &str) -> String {
    input
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .map_or_else(|| input.to_owned(), |s| s.replace("\"\"", "\""))
}

pub(super) struct Plan<'a> {
    /// Display labels and actual column names, in SELECT order.
    pub projection: Vec<(String, String)>,
    pub predicate: Option<&'a str>,
    pub order: Vec<(String, bool)>,
    pub window_offset: u64,
    pub window_limit: Option<u64>,
}

pub struct ResultPage {
    pub postgres: bool,
    pub table: String,
    pub page: Page,
    pub fields: Vec<edit::Field>,
    pub size: u32,
    pub offset: u32,
}

fn resolve_table(conn: &Connection, name: &str) -> Option<String> {
    conn.query_row(
        "SELECT name FROM pragma_table_list WHERE schema = 'main' AND name = ?1 COLLATE NOCASE
           AND type = 'table' AND name NOT GLOB 'sqlite_*'",
        [name],
        |row| row.get(0),
    )
    .optional()
    .ok()
    .flatten()
}

/// Re-page a direct SELECT of one ordinary table. Complex or ambiguous SQL is
/// left to the unchanged read-only query executor.
pub fn read(
    path: &Path,
    sql: &str,
    embedded: Option<&str>,
    page: Option<(u32, u32)>,
    sort: Option<&Sort>,
    filters: &[Filter],
    canceled: Arc<AtomicBool>,
) -> Result<Option<ResultPage>, &'static str> {
    if sql.len() > MAX_SQL_BYTES || sql.contains('\0') {
        return Ok(None);
    }
    let Some(input) = SELECT.captures(sql) else {
        return Ok(None);
    };
    // DISTINCT can look like a column with an implicit alias in the direct SELECT grammar.
    if sql
        .split_whitespace()
        .nth(1)
        .is_some_and(|word| word.eq_ignore_ascii_case("DISTINCT"))
    {
        return Ok(None);
    }
    if input
        .name("schema")
        .is_some_and(|schema| !identifier(schema.as_str()).eq_ignore_ascii_case("main"))
    {
        return Ok(None);
    }
    let start = Instant::now();
    let mut connection = open(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let cancel = canceled.clone();
    connection
        .progress_handler(
            1000,
            Some(move || cancel.load(Ordering::Relaxed) || start.elapsed() >= DEADLINE),
        )
        .map_err(|_| "Unable to read table data.")?;
    connection
        .execute_batch("BEGIN")
        .map_err(|_| "Unable to read table data.")?;
    let fallback = || {
        if canceled.load(Ordering::Relaxed) {
            Err(CANCELED)
        } else {
            Ok(None)
        }
    };
    let Some(table) = resolve_table(&connection, &identifier(&input["name"])) else {
        return fallback();
    };
    if embedded.is_some_and(|name| !name.eq_ignore_ascii_case(&table)) {
        return Ok(None);
    }
    let limit = match input
        .name("limit")
        .map(|value| value.as_str().parse::<u64>())
        .transpose()
    {
        Ok(limit) => limit,
        Err(_) => return Ok(None),
    };
    let start_offset = match input
        .name("offset")
        .map(|value| value.as_str().parse::<u32>())
        .transpose()
    {
        Ok(value) => value.unwrap_or(0),
        Err(_) => return Ok(None),
    };
    let (size, offset, window_offset, window_limit) = match embedded {
        Some(_) if limit == Some(0) => return Ok(None),
        Some(_) => {
            let (size, offset) =
                page.unwrap_or((limit.unwrap_or(100).min(100) as u32, start_offset));
            (size, offset, 0, None)
        }
        None => {
            let (size, offset) = page.unwrap_or((100, 0));
            (size, offset, u64::from(start_offset), limit)
        }
    };
    let projection = {
        if connection
            .set_db_config(DbConfig::SQLITE_DBCONFIG_DQS_DML, false)
            .is_err()
            || connection
                .authorizer(Some(|context: AuthContext<'_>| authorize(context, false)))
                .is_err()
        {
            return fallback();
        }
        let Ok(statement) = single(&connection, sql) else {
            return fallback();
        };
        if !statement.readonly() || statement.column_count() > super::COLUMNS {
            return Ok(None);
        }
        let fields = statement
            .column_names()
            .enumerate()
            .map(|(index, label)| {
                let (db, source, column, ..) = statement.column_metadata(index).ok()??;
                if db.to_bytes() != b"main" || source.to_bytes() != table.as_bytes() {
                    return None;
                }
                Some((label.to_owned(), column.to_str().ok()?.to_owned()))
            })
            .collect::<Option<Vec<_>>>();
        let Some(fields) = fields else {
            return fallback();
        };
        fields
    };
    // Page helpers also read table and key metadata before preparing the SELECT.
    connection
        .authorizer(None::<fn(AuthContext<'_>) -> _>)
        .map_err(|_| "Unable to read table data.")?;
    let order = input.name("order").map_or_else(Vec::new, |order| {
        SORT.captures_iter(order.as_str())
            .map(|term| {
                (
                    identifier(&term[1]),
                    term.get(2)
                        .is_some_and(|direction| direction.as_str().eq_ignore_ascii_case("DESC")),
                )
            })
            .collect()
    });
    let plan = Plan {
        projection,
        predicate: input.name("predicate").map(|predicate| predicate.as_str()),
        order,
        window_offset,
        window_limit,
    };
    let result = read_page(
        &mut connection,
        &table,
        offset,
        size,
        sort,
        filters,
        Some(&plan),
        start,
    );
    let Ok((page, fields)) = result else {
        return fallback();
    };
    if canceled.load(Ordering::Relaxed) {
        return Err(CANCELED);
    }
    Ok(Some(ResultPage {
        postgres: false,
        table,
        page,
        fields,
        size: size.clamp(1, 100),
        offset,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::database::sqlite::Operator;

    #[test]
    fn pages_an_aliased_select_and_keeps_unprojected_values_for_conflict_checks() {
        let file = tempfile::NamedTempFile::new().unwrap();
        let path = file.path();
        let db = Connection::open(path).unwrap();
        db.execute_batch(
            "CREATE TABLE items(id INTEGER PRIMARY KEY, label TEXT, other TEXT);
             INSERT INTO items VALUES (1,'show','a'),(2,'hide','b'),(3,'show','c'),
                                      (4,'show','d'),(5,'show','e'),(6,'show','f');",
        )
        .unwrap();
        let sql = r#"SELECT label AS "Title", id FROM items WHERE id >= 2 ORDER BY "Title" DESC, id LIMIT 3 OFFSET 1;"#;
        let filter = Filter {
            column: "Title".into(),
            operator: Operator::Equals,
            value: "show".into(),
        };
        let run = |pos| {
            read(
                path,
                sql,
                None,
                Some((2, pos)),
                None,
                std::slice::from_ref(&filter),
                Arc::default(),
            )
            .unwrap()
            .unwrap()
        };
        let first = run(0);
        assert_eq!(first.page.rows.columns, ["Title", "id"]);
        assert_eq!(first.page.rows.rows[0][1].as_deref(), Some("4"));
        assert_eq!(first.page.rows.rows[1][1].as_deref(), Some("5"));
        assert_eq!(first.page.total, Some(3));
        assert!(first.page.more);
        assert_eq!(first.page.fields[0].name, "label");
        assert_eq!(first.fields[2].name, "other");
        let second = run(2);
        assert_eq!(second.page.rows.rows[0][1].as_deref(), Some("6"));
        assert!(!second.page.more);
        let snapshot = first.page.snapshots[0].clone().unwrap();
        db.execute("UPDATE items SET other='different' WHERE id=4", [])
            .unwrap();
        assert!(
            edit::change(
                path,
                &first.table,
                Path::new("/unused"),
                edit::Change::Update(
                    snapshot,
                    vec![("label".into(), edit::Input::Text("updated".into()))]
                ),
            )
            .is_err()
        );
    }

    #[test]
    fn grid_controls_stay_inside_the_query_window() {
        let file = tempfile::NamedTempFile::new().unwrap();
        Connection::open(file.path())
            .unwrap()
            .execute_batch(
                "CREATE TABLE tags(label TEXT);
             INSERT INTO tags VALUES ('a'), ('b'), ('c'), ('d'), ('z');",
            )
            .unwrap();
        let sql = "SELECT label FROM tags ORDER BY label LIMIT 2 OFFSET 1";
        let sorted = Sort {
            column: "label".into(),
            descending: true,
        };
        let run = |filters: &[Filter]| {
            read(
                file.path(),
                sql,
                None,
                Some((1, 0)),
                Some(&sorted),
                filters,
                Arc::default(),
            )
            .unwrap()
            .unwrap()
            .page
        };
        let page = run(&[]);
        assert_eq!(page.rows.rows[0][0].as_deref(), Some("c"));
        assert_eq!(page.total, Some(2));
        assert!(page.snapshots[0].is_some());
        let filter = |value: &str| {
            run(&[Filter {
                column: "label".into(),
                operator: Operator::Equals,
                value: value.into(),
            }])
        };
        assert_eq!(filter("b").total, Some(1));
        assert_eq!(filter("z").total, Some(0));
    }

    #[test]
    fn syncs_only_a_direct_select_pager() {
        let sql = "SELECT * FROM items WHERE label = 'semi;colon' LIMIT 100;";
        assert_eq!(page_sql(sql, 100, 0), None);
        assert_eq!(
            page_sql(sql, 10, 20).as_deref(),
            Some("SELECT * FROM items WHERE label = 'semi;colon' LIMIT 10 OFFSET 20;")
        );
        assert_eq!(page_sql("SELECT * FROM items; SELECT 1", 10, 0), None);
    }

    #[test]
    fn ambiguous_or_non_table_queries_use_the_read_only_fallback() {
        let file = tempfile::NamedTempFile::new().unwrap();
        let path = file.path();
        Connection::open(path)
            .unwrap()
            .execute_batch(
                "CREATE TABLE items(k TEXT PRIMARY KEY NOT NULL, label TEXT);
             CREATE VIEW listing AS SELECT * FROM items;
             CREATE TABLE tags(label TEXT);
             INSERT INTO tags VALUES ('a'), ('a'), ('z');",
            )
            .unwrap();
        for sql in [
            "SELECT DISTINCT label FROM tags",
            "SELECT k || 'x' FROM items",
            "SELECT k, label FROM listing",
            "SELECT label FROM items",
            "SELECT k AS caption, label AS caption FROM items",
            "SELECT k, k FROM items",
            "SELECT k FROM items; DELETE FROM items",
        ] {
            assert!(
                read(path, sql, None, None, None, &[], Arc::default())
                    .unwrap()
                    .is_none(),
                "{sql}"
            );
        }
        assert!(
            read(
                path,
                "SELECT * FROM items WHERE label IS NULL",
                Some("items"),
                None,
                None,
                &[],
                Arc::default()
            )
            .unwrap()
            .is_some()
        );
    }
}
