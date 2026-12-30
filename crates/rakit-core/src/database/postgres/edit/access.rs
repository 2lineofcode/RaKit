//! Table privileges, supported column types and the schema revision.

use super::{Client, ERROR, Field, Writes, failed};
use std::sync::Arc;

pub(super) struct ColumnAccess {
    pub(super) field: Field,
    pub(super) kind: String,
    pub(super) insert: bool,
    pub(super) update: bool,
    pub(super) copy: bool,
    stable_key: bool,
}

pub(super) async fn access(
    client: &Client,
    oid: u32,
) -> Result<(Vec<ColumnAccess>, bool, bool), &'static str> {
    let mut columns = Vec::new();
    let mut delete = false;
    let mut insert_defaults = false;
    let rows = client
        .query(
            "SELECT a.attname::pg_catalog.text, pg_catalog.format_type(a.atttypid, a.atttypmod),
                t.typname::pg_catalog.text, a.attnotnull, a.atthasdef OR a.attidentity <> '',
                a.attgenerated <> '' OR a.attidentity = 'a',
                EXISTS (SELECT 1 FROM pg_catalog.pg_constraint k WHERE k.conrelid = c.oid
                        AND k.contype = 'p' AND a.attnum = ANY(k.conkey)),
                t.typnamespace = 'pg_catalog'::pg_catalog.regnamespace,
                pg_catalog.has_column_privilege(c.oid, a.attnum, 'INSERT') AND NOT EXISTS (
                    SELECT 1 FROM pg_catalog.pg_trigger t WHERE t.tgrelid=c.oid
                    AND NOT t.tgisinternal AND t.tgenabled <> 'D' AND (t.tgtype & 4) <> 0
                ) AND NOT EXISTS (
                    SELECT 1 FROM pg_catalog.pg_rewrite r WHERE r.ev_class=c.oid
                    AND r.ev_type='3' AND r.ev_enabled <> 'D'
                ),
                pg_catalog.has_column_privilege(c.oid, a.attnum, 'UPDATE') AND a.attidentity = ''
                AND NOT EXISTS (
                    SELECT 1 FROM pg_catalog.pg_trigger t WHERE t.tgrelid=c.oid
                    AND NOT t.tgisinternal AND t.tgenabled <> 'D' AND (t.tgtype & 16) <> 0
                ) AND NOT EXISTS (
                    SELECT 1 FROM pg_catalog.pg_rewrite r WHERE r.ev_class=c.oid
                    AND r.ev_type='2' AND r.ev_enabled <> 'D'
                ) AND NOT EXISTS (
                    SELECT 1 FROM pg_catalog.pg_constraint k WHERE k.confrelid=c.oid
                    AND k.contype='f' AND k.confupdtype IN ('c','n','d')
                    AND (a.attnum=ANY(k.confkey) OR EXISTS (
                        SELECT 1 FROM pg_catalog.pg_attribute generated
                        WHERE generated.attrelid=c.oid AND generated.attgenerated <> ''
                        AND generated.attnum=ANY(k.confkey)
                    ))
                ),
                pg_catalog.has_column_privilege(c.oid, a.attnum, 'SELECT'),
                pg_catalog.has_table_privilege(c.oid, 'DELETE') AND NOT EXISTS (
                    SELECT 1 FROM pg_catalog.pg_trigger t WHERE t.tgrelid=c.oid
                    AND NOT t.tgisinternal AND t.tgenabled <> 'D' AND (t.tgtype & 8) <> 0
                ) AND NOT EXISTS (
                    SELECT 1 FROM pg_catalog.pg_rewrite r WHERE r.ev_class=c.oid
                    AND r.ev_type='4' AND r.ev_enabled <> 'D'
                ) AND NOT EXISTS (
                    SELECT 1 FROM pg_catalog.pg_constraint k WHERE k.confrelid=c.oid
                    AND k.contype='f' AND k.confdeltype IN ('c','n','d')
                ), pg_catalog.has_table_privilege(c.oid, 'INSERT')
         FROM pg_catalog.pg_attribute a
         JOIN pg_catalog.pg_class c ON c.oid = a.attrelid
         JOIN pg_catalog.pg_type t ON t.oid = a.atttypid
         WHERE a.attrelid = $1 AND c.relkind = 'r' AND a.attnum > 0 AND NOT a.attisdropped
           AND NOT c.relrowsecurity AND NOT pg_catalog.pg_is_in_recovery()
           AND NOT EXISTS (SELECT 1 FROM pg_catalog.pg_inherits i WHERE i.inhparent=c.oid)
         ORDER BY a.attnum LIMIT 129",
            &[&oid],
        )
        .await
        .map_err(failed)?;
    for row in rows {
        let column = (|| {
            let kind: String = row.try_get(2)?;
            let primary_key = row.try_get(6)?;
            let builtin: bool = row.try_get(7)?;
            let generated: bool = row.try_get(5)?;
            let typed = builtin
                && matches!(
                    kind.as_str(),
                    "bool"
                        | "int2"
                        | "int4"
                        | "int8"
                        | "numeric"
                        | "float4"
                        | "float8"
                        | "text"
                        | "varchar"
                        | "bpchar"
                        | "uuid"
                        | "date"
                        | "time"
                        | "timestamp"
                        | "timestamptz"
                        | "timetz"
                        | "interval"
                        | "json"
                        | "jsonb"
                );
            let insert_allowed: bool = row.try_get(8)?;
            insert_defaults |= insert_allowed && row.try_get::<_, bool>(12)?;
            let insert = !generated && insert_allowed;
            delete = row.try_get(11)?;
            Ok::<_, tokio_postgres::Error>(ColumnAccess {
                field: Field {
                    name: row.try_get(0)?,
                    declared: row.try_get(1)?,
                    not_null: row.try_get(3)?,
                    has_default: row.try_get(4)?,
                    primary_key,
                    generated,
                },
                stable_key: builtin
                    && matches!(
                        kind.as_str(),
                        "int2" | "int4" | "int8" | "uuid" | "text" | "varchar" | "numeric" | "date"
                    ),
                kind,
                insert: insert && typed,
                update: typed && !generated && !primary_key && row.try_get::<_, bool>(9)?,
                copy: insert && row.try_get::<_, bool>(10)? && !primary_key,
            })
        })()
        .map_err(|_| ERROR)?;
        columns.push(column);
    }
    if columns.len() > 128 {
        return Err(ERROR);
    }
    Ok((columns, delete, insert_defaults))
}

pub(super) fn stable_key(columns: &[ColumnAccess]) -> bool {
    let mut keys = columns
        .iter()
        .filter(|column| column.field.primary_key)
        .peekable();
    keys.peek().is_some() && keys.all(|column| column.stable_key)
}

pub(super) fn can_insert(columns: &[ColumnAccess], insert_defaults: bool) -> bool {
    (insert_defaults || columns.iter().any(|column| column.insert))
        && columns.iter().all(|column| {
            column.insert
                || column.field.generated
                || column.field.has_default
                || !column.field.not_null
        })
}

pub(super) async fn revision(client: &Client, oid: u32) -> Result<Arc<str>, &'static str> {
    let row = client.query_one(
        "SELECT pg_catalog.concat_ws('|', c.oid,
            (SELECT pg_catalog.string_agg(pg_catalog.concat_ws(':', a.attnum, a.xmin::pg_catalog.text), ',' ORDER BY a.attnum)
             FROM pg_catalog.pg_attribute a WHERE a.attrelid=c.oid AND a.attnum>0),
            (SELECT pg_catalog.string_agg(pg_catalog.concat_ws(':', d.oid, d.xmin::pg_catalog.text), ',' ORDER BY d.oid)
             FROM pg_catalog.pg_attrdef d WHERE d.adrelid=c.oid))
         FROM pg_catalog.pg_class c WHERE c.oid=$1",
        &[&oid],
    ).await.map_err(failed)?;
    row.try_get::<_, &str>(0).map(Arc::from).map_err(|_| ERROR)
}

pub(in crate::database::postgres) async fn fields(
    client: &Client,
    oid: u32,
) -> Result<(Vec<Field>, Option<Writes>, bool), &'static str> {
    let (columns, delete, insert_defaults) = access(client, oid).await?;
    let stable = stable_key(&columns);
    let insert = can_insert(&columns, insert_defaults).then(|| {
        columns
            .iter()
            .filter(|column| column.insert)
            .map(|column| column.field.clone())
            .collect()
    });
    let delete = stable && delete;
    let duplicate = stable
        && insert.is_some()
        && (columns.iter().any(|column| column.copy)
            || columns
                .iter()
                .all(|column| column.field.primary_key || column.field.generated));
    let update = stable && columns.iter().any(|column| column.update);
    let fields = if stable && (update || delete || duplicate) {
        columns
            .iter()
            .map(|column| {
                let mut field = column.field.clone();
                field.generated = !column.update;
                field
            })
            .collect()
    } else {
        Vec::new()
    };
    let writes = if insert.is_some() || delete || duplicate || update {
        Some(Writes {
            oid,
            revision: revision(client, oid).await?,
            add: insert.is_some(),
            insert,
            delete,
            duplicate,
        })
    } else {
        None
    };
    Ok((fields, writes, update))
}
