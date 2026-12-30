use super::{INVALID, PageRequest, projection::Projection};
use crate::database::sqlite::{COLUMNS as MAX_COLUMNS, MAX_FILTERS, Operator, Rows};
use tokio_postgres::types::ToSql;

pub(super) fn wrapped(sql: &str, count: usize, stamped: bool, hidden: usize) -> String {
    let fetch = Rows::cell_chars(count.min(MAX_COLUMNS)) + 1;
    let aliases: Vec<_> = (0..count).map(|index| format!("_rakit_{index}")).collect();
    let mut projection = aliases
        .iter()
        .take(MAX_COLUMNS)
        .map(|name| format!("pg_catalog.left(_rakit.{name}::pg_catalog.text, {fetch})"))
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
    format!("SELECT {projection} FROM (\n{sql}\n) AS _rakit ({aliases})")
}

pub(super) struct PageSql<'a> {
    pub(super) paged: String,
    pub(super) ordering: String,
    pub(super) args: Vec<&'a (dyn ToSql + Sync)>,
}

pub(super) fn page_sql<'a>(
    projection: &Projection,
    count: usize,
    page: Option<&'a PageRequest>,
) -> Result<PageSql<'a>, &'static str> {
    let mut paged = wrapped(
        &projection.sql,
        count,
        projection.writes.is_some(),
        projection.hidden_order_columns,
    );
    let column = |value: &str| value.parse::<usize>().ok().filter(|index| *index < count);
    let mut filters = Vec::new();
    let mut args: Vec<&(dyn ToSql + Sync)> = Vec::new();
    let mut ordering = Vec::new();
    if let Some(page) = page {
        if page.filters.len() > MAX_FILTERS {
            return Err(INVALID);
        }
        for filter in &page.filters {
            let index = column(&filter.column).ok_or(INVALID)?;
            let value = format!("_rakit._rakit_{index}");
            let param = args.len() + 1;
            if filter.operator.needs_value() {
                filter.validate_value()?;
                args.push(&filter.value);
            }
            filters.push(match filter.operator {
                Operator::Contains => format!(
                    "pg_catalog.strpos(pg_catalog.lower({value}::pg_catalog.text), pg_catalog.lower(${param}::pg_catalog.text)) > 0"
                ),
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
    let sorted = ordering.first().map(|&(index, _)| index);
    ordering.extend(
        projection
            .order
            .iter()
            .filter(|(index, _)| Some(*index) != sorted)
            .copied(),
    );
    let ordering = ordering
        .iter()
        .map(|(index, descending)| {
            let direction = if *descending { "DESC" } else { "ASC" };
            format!("_rakit._rakit_{index} {direction}")
        })
        .collect::<Vec<_>>()
        .join(", ");
    Ok(PageSql {
        paged,
        ordering,
        args,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::database::sqlite::{Filter, Sort};

    #[test]
    fn filters_bind_only_values_and_grid_sort_keeps_the_tie_breaker() {
        let projection = Projection {
            sql: "SELECT id, name FROM items".into(),
            table: "items".into(),
            fields: vec![],
            writes: None,
            order: vec![(1, false), (0, false)],
            hidden_order_columns: 0,
            size: 25,
            offset: 0,
        };
        let mut page = PageRequest {
            size: 25,
            offset: 0,
            sort: Some(Sort {
                column: "1".into(),
                descending: true,
            }),
            filters: vec![
                Filter {
                    column: "0".into(),
                    operator: Operator::IsNotNull,
                    value: String::new(),
                },
                Filter {
                    column: "1".into(),
                    operator: Operator::Equals,
                    value: "O'Brien".into(),
                },
            ],
        };
        let result = page_sql(&projection, 2, Some(&page)).unwrap();
        assert_eq!(result.args.len(), 1);
        assert!(result.paged.ends_with("WHERE _rakit._rakit_0 IS NOT NULL AND _rakit._rakit_1::pg_catalog.text = $1::pg_catalog.text"));
        assert_eq!(result.ordering, "_rakit._rakit_1 DESC, _rakit._rakit_0 ASC");
        page.filters[1].column = "2".into();
        assert!(page_sql(&projection, 2, Some(&page)).is_err());
    }
}
