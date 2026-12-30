use super::{
    COLUMNS, Filter, MAX_FILTERS, Operator, Page, Rows, Sort,
    catalog::{read_columns, require_relation},
    cell, edit, projected, quote, read_only,
};
use rusqlite::{Connection, types::ValueRef};
use std::{
    path::Path,
    time::{Duration, Instant},
};

const COUNT_DEADLINE: Duration = Duration::from_millis(300);
const UNREADABLE_DATA: &str = "Unable to read table data.";

/// Columns that give a table a stable page order: its primary key, else rowid.
fn page_keys(connection: &Connection, name: &str) -> rusqlite::Result<Vec<String>> {
    let table: Option<bool> = connection.query_row(
        &format!("PRAGMA main.table_list({})", quote(name)),
        [],
        |row| Ok((row.get::<_, String>("type")? == "table").then_some(row.get::<_, bool>("wr")?)),
    )?;
    let Some(without_rowid) = table else {
        return Ok(Vec::new());
    };
    let columns = connection
        .prepare(&format!("PRAGMA main.table_xinfo({})", quote(name)))?
        .query_map([], |row| {
            Ok((
                row.get::<_, u32>("pk")?,
                row.get::<_, String>("name")?,
                row.get::<_, bool>("notnull")?,
                row.get::<_, String>("type")?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut keys: Vec<_> = columns.iter().filter(|column| column.0 > 0).collect();
    keys.sort_by_key(|column| column.0);
    // SQLite permits NULL in ordinary composite primary keys. An INTEGER key
    // is a non-null rowid alias only when SQLite did not build a separate index.
    let integer_alias =
        if keys.len() == 1 && keys[0].3.eq_ignore_ascii_case("integer") && !keys[0].2 {
            !connection.query_row(
                "SELECT EXISTS(SELECT 1 FROM pragma_index_list(?1, 'main') WHERE origin = 'pk')",
                [name],
                |row| row.get::<_, bool>(0),
            )?
        } else {
            false
        };
    if !keys.is_empty() && (without_rowid || integer_alias || keys.iter().all(|column| column.2)) {
        return Ok(keys.iter().map(|column| column.1.clone()).collect());
    }
    Ok(["rowid", "_rowid_", "oid"]
        .into_iter()
        .find(|alias| {
            !without_rowid
                && !columns
                    .iter()
                    .any(|column| column.1.eq_ignore_ascii_case(alias))
        })
        .map(str::to_owned)
        .into_iter()
        .collect())
}

/// One page of a table or view, sorted and filtered inside SQLite. "Contains"
/// ignores ASCII case; "equals" compares bytes.
pub fn preview(
    path: &Path,
    name: &str,
    offset: u32,
    size: u32,
    sort: Option<&Sort>,
    filters: &[Filter],
) -> Result<Page, &'static str> {
    let start = Instant::now();
    let mut connection = read_only(path)?;
    require_relation(&connection, name)?;
    read_page(
        &mut connection,
        name,
        offset,
        size,
        sort,
        filters,
        None,
        start,
    )
    .map(|(page, _)| page)
}

fn selected_columns(
    columns: &[String],
    plan: &projected::Plan<'_>,
) -> Result<Vec<usize>, &'static str> {
    let mut selected = Vec::new();
    for (label, source) in &plan.projection {
        let index = columns
            .iter()
            .position(|name| name == source)
            .ok_or(UNREADABLE_DATA)?;
        if selected.contains(&index)
            || plan
                .projection
                .iter()
                .any(|(other, name)| name != source && other.eq_ignore_ascii_case(label))
        {
            return Err(UNREADABLE_DATA);
        }
        selected.push(index);
    }
    Ok(selected)
}

fn filter_clause(
    filters: &[Filter],
    known: impl Fn(&str) -> Result<String, &'static str>,
) -> Result<(String, Vec<&str>), &'static str> {
    if filters.len() > MAX_FILTERS {
        return Err("Use at most eight column filters.");
    }
    let mut conditions = Vec::new();
    let mut parameters = Vec::new();
    for filter in filters {
        let field = known(&filter.column)?;
        filter.validate_value()?;
        conditions.push(match filter.operator {
            Operator::IsNull => format!("{field} IS NULL"),
            Operator::IsNotNull => format!("{field} IS NOT NULL"),
            operator => {
                parameters.push(filter.value.as_str());
                let index = parameters.len();
                if operator == Operator::Equals {
                    format!("CAST({field} AS TEXT) COLLATE BINARY = ?{index}")
                } else {
                    format!("instr(lower(CAST({field} AS TEXT)), lower(?{index})) > 0")
                }
            }
        });
    }
    let predicate = if conditions.is_empty() {
        String::new()
    } else {
        format!(" WHERE {}", conditions.join(" AND "))
    };
    Ok((predicate, parameters))
}

#[allow(clippy::too_many_arguments)]
pub(super) fn read_page(
    connection: &mut Connection,
    name: &str,
    offset: u32,
    size: u32,
    sort: Option<&Sort>,
    filters: &[Filter],
    plan: Option<&projected::Plan<'_>>,
    start: Instant,
) -> Result<(Page, Vec<edit::Field>), &'static str> {
    let size = size.clamp(1, 100) as usize;
    let error = |_| UNREADABLE_DATA;
    let source = format!("main.{}", quote(name));
    let mut columns: Vec<String> = connection
        .prepare(&format!("SELECT * FROM {source} LIMIT 0"))
        .map_err(error)?
        .column_names()
        .map(str::to_owned)
        .collect();
    let more_columns = columns.len() > COLUMNS;
    columns.truncate(COLUMNS);
    let selected = plan
        .map(|plan| selected_columns(&columns, plan))
        .transpose()?;
    let browse_field = |column: &str| -> Option<&str> {
        if let Some(plan) = plan {
            plan.projection
                .iter()
                .find(|(label, _)| label == column)
                .map(|(_, name)| name.as_str())
        } else {
            columns
                .iter()
                .find(|name| *name == column)
                .map(String::as_str)
        }
    };
    let known = |column: &str| {
        browse_field(column)
            .map(quote)
            .ok_or("A browse column is no longer available.")
    };
    let (predicate, parameters) = filter_clause(filters, known)?;
    let mut order = Vec::new();
    if let Some(plan) = plan {
        for (label, descending) in &plan.order {
            let column = plan
                .projection
                .iter()
                .find(|(alias, _)| alias.eq_ignore_ascii_case(label))
                .map(|(_, name)| name)
                .or_else(|| columns.iter().find(|name| name.eq_ignore_ascii_case(label)))
                .ok_or(UNREADABLE_DATA)?;
            let direction = if *descending { "DESC" } else { "ASC" };
            order.push(format!("{} {direction}", quote(column)));
        }
    }
    // A view has no key, so its pages follow whatever order SQLite returns.
    let keys = page_keys(connection, name).unwrap_or_default();
    if let Some(selected) = &selected
        && (keys.is_empty()
            || keys.iter().any(|key| {
                columns.contains(key) && !selected.iter().any(|index| &columns[*index] == key)
            }))
    {
        return Err(UNREADABLE_DATA);
    }
    // Rows are editable when they can be found again and read in full.
    let fields = if keys.is_empty() || more_columns {
        Vec::new()
    } else {
        edit::fields(connection, name).map_err(error)?
    };
    let fields = if fields.iter().map(|field| &field.name).eq(columns.iter()) {
        fields
    } else {
        Vec::new()
    };
    let selected_keys: String = if fields.is_empty() {
        String::new()
    } else {
        keys.iter().map(|key| format!(", {}", quote(key))).collect()
    };
    order.extend(
        keys.iter()
            .map(|key| format!("{} COLLATE BINARY", quote(key))),
    );
    let mut source = format!("SELECT *{selected_keys} FROM {source}");
    if let Some(predicate) = plan.and_then(|plan| plan.predicate) {
        source.push_str(&format!(" WHERE ({predicate})"));
    }
    // Freeze the SQL window before applying grid controls, including the hidden rowid.
    if let Some(plan) = plan
        && let Some(limit) = plan.window_limit
    {
        source.push_str(&format!(
            " ORDER BY {} LIMIT {limit} OFFSET {}",
            order.join(", "),
            plan.window_offset
        ));
    }
    if let Some(sort) = sort {
        let direction = if sort.descending { "DESC" } else { "ASC" };
        order.insert(
            0,
            format!("{} {direction} NULLS LAST", known(&sort.column)?),
        );
    }
    let order = if order.is_empty() {
        String::new()
    } else {
        format!(" ORDER BY {}", order.join(", "))
    };
    let query = format!(
        "SELECT * FROM ({source}){predicate}{order} LIMIT {} OFFSET {offset}",
        size + 1
    );
    let mut statement = connection.prepare(&query).map_err(error)?;
    let mut remaining = statement
        .query(rusqlite::params_from_iter(&parameters))
        .map_err(error)?;
    let chars = Rows::cell_chars(selected.as_ref().map_or(columns.len(), Vec::len));
    let mut rows = Vec::new();
    let mut snapshots = Vec::new();
    while let Some(row) = remaining.next().map_err(error)? {
        snapshots.push(snapshot(row, &columns, &keys, !fields.is_empty()));
        let value = |index| row.get_ref(index).map(|value| cell(value, chars));
        rows.push(
            match &selected {
                Some(indices) => indices
                    .iter()
                    .copied()
                    .map(value)
                    .collect::<rusqlite::Result<Vec<_>>>(),
                None => (0..columns.len())
                    .map(value)
                    .collect::<rusqlite::Result<Vec<_>>>(),
            }
            .map_err(error)?,
        );
    }
    drop(remaining);
    drop(statement);
    let more = rows.len() > size;
    rows.truncate(size);
    snapshots.truncate(size);
    let total = if more {
        let end = Instant::now() + COUNT_DEADLINE;
        connection
            .progress_handler(1000, Some(move || Instant::now() >= end))
            .map_err(error)?;
        connection
            .query_row(
                &format!("SELECT count(*) FROM ({source}){predicate}"),
                rusqlite::params_from_iter(&parameters),
                |row| row.get::<_, i64>(0),
            )
            .ok()
            .and_then(|count| u64::try_from(count).ok())
    } else {
        (offset == 0 || !rows.is_empty()).then_some(u64::from(offset) + rows.len() as u64)
    };
    let mut info = read_columns(connection, name, 512).map_err(error)?;
    info.truncate(columns.len());
    let full_fields = if let (Some(plan), Some(selected)) = (plan, selected) {
        if !info.iter().map(|column| &column.name).eq(columns.iter()) {
            return Err(UNREADABLE_DATA);
        }
        info = selected.iter().map(|&index| info[index].clone()).collect();
        columns = plan
            .projection
            .iter()
            .map(|(label, _)| label.clone())
            .collect();
        let projected_fields = if fields.is_empty() {
            Vec::new()
        } else {
            selected
                .iter()
                .map(|&index| fields[index].clone())
                .collect()
        };
        (projected_fields, fields)
    } else {
        (fields, Vec::new())
    };
    let mut rows = Rows {
        columns,
        rows,
        truncated: more_columns,
        more_columns,
        elapsed_ms: start.elapsed().as_millis() as u64,
        ..Rows::default()
    };
    // SQLite snapshots already hold the complete row within a separate 16 KiB limit.
    rows.limit_values(&mut []);
    Ok((
        Page {
            info,
            rows,
            more,
            total,
            fields: full_fields.0,
            postgres_writes: None,
            snapshots,
        },
        full_fields.1,
    ))
}

/// The raw values of a row, unless it is too large to compare later.
fn snapshot(
    row: &rusqlite::Row<'_>,
    columns: &[String],
    keys: &[String],
    editable: bool,
) -> Option<edit::Row> {
    if !editable {
        return None;
    }
    let size: usize = (0..columns.len())
        .map(|index| match row.get_ref(index) {
            Ok(ValueRef::Text(bytes) | ValueRef::Blob(bytes)) => bytes.len(),
            _ => 8,
        })
        .sum();
    if size > edit::SNAPSHOT_BYTES {
        return None;
    }
    let read = |names: &[String], start: usize| {
        names
            .iter()
            .enumerate()
            .map(|(index, name)| Some((name.clone(), row.get(start + index).ok()?)))
            .collect::<Option<Vec<_>>>()
    };
    Some(edit::Row {
        key: read(keys, columns.len())?,
        postgres: None,
        values: read(columns, 0)?,
    })
}
