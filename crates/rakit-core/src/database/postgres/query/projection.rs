use super::parse::pg_ident;
use crate::database::{
    postgres,
    sqlite::{COLUMNS as MAX_COLUMNS, projected},
};

pub(super) struct Projection {
    pub(super) sql: String,
    pub(super) table: String,
    pub(super) fields: Vec<crate::database::sqlite::edit::Field>,
    pub(super) writes: Option<postgres::edit::Writes>,
    pub(super) order: Vec<(usize, bool)>,
    pub(super) hidden_order_columns: usize,
    pub(super) size: u32,
    pub(super) offset: u32,
}

pub(super) async fn projected_query(
    client: &postgres::Client,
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
    let relation = postgres::Relation {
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
    let Ok(info) = postgres::columns(client, oid).await else {
        return Ok(None);
    };
    let keys: Vec<_> = info.iter().filter(|column| column.primary_key).collect();
    if info.len() > MAX_COLUMNS
        || keys.is_empty()
        || keys.iter().any(|column| !distinct.contains(&column.name))
    {
        return Ok(None);
    }
    let (fields, writes, _) = postgres::edit::fields(client, oid)
        .await
        .unwrap_or_default();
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
        augmented.push_str(&format!(", {}", postgres::identifier(column)));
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
