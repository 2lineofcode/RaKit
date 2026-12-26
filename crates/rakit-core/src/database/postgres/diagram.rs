//! PostgreSQL ER catalog queries adapted from RaKit's database/diagram.rs.

use super::{Relation, Target, identifier, with_client};
use crate::database::sqlite::diagram::{
    COLUMN_LIMIT, Column, Diagram, ERROR, PAIR_LIMIT, Pair, TABLE_LIMIT, TableId, add_columns,
    diagram,
};

fn id(schema: &str, name: &str) -> TableId {
    TableId {
        name: format!("{}.{}", identifier(schema), identifier(name)),
    }
}

pub async fn read(
    target: &Target,
    password: &[u8],
    focus: Option<&str>,
) -> Result<Diagram, &'static str> {
    let relation = focus
        .map(|focus| Relation::from_qualified(focus).ok_or(ERROR))
        .transpose()?;
    with_client(target, Some(password), async |client| {
        client
            .batch_execute("BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY")
            .await
            .map_err(|_| ERROR)?;
        postgres_diagram(
            client,
            relation
                .as_ref()
                .map(|relation| (relation.schema.as_str(), relation.name.as_str())),
        )
        .await
    })
    .await
}

async fn postgres_diagram(
    client: &tokio_postgres::Client,
    focus: Option<(&str, &str)>,
) -> Result<Diagram, &'static str> {
    let tables = client
        .query(
            "SELECT c.oid, n.nspname::pg_catalog.text, c.relname::pg_catalog.text
         FROM pg_catalog.pg_class c JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace
         WHERE c.relkind IN ('r', 'p') AND n.nspname NOT IN ('pg_catalog', 'information_schema')
           AND n.nspname NOT LIKE 'pg_toast%' AND n.nspname NOT LIKE 'pg_temp_%'
           AND ($1::pg_catalog.text IS NULL OR (n.nspname = $1 AND c.relname = $2))
         ORDER BY n.nspname, c.relname LIMIT $3",
            &[
                &focus.map(|pair| pair.0),
                &focus.map(|pair| pair.1),
                &(TABLE_LIMIT + 1),
            ],
        )
        .await
        .map_err(|_| ERROR)?
        .iter()
        .map(|row| {
            Ok((
                row.try_get::<_, u32>(0)?,
                id(row.try_get(1)?, row.try_get(2)?),
            ))
        })
        .collect::<Result<Vec<_>, tokio_postgres::Error>>()
        .map_err(|_| ERROR)?;
    let oid = if focus.is_some() {
        Some(
            tables
                .first()
                .ok_or("Table or view is no longer available.")?
                .0,
        )
    } else {
        None
    };
    let ids = tables
        .iter()
        .take(TABLE_LIMIT as usize)
        .map(|(oid, _)| *oid)
        .collect::<Vec<_>>();
    let pairs = client.query(
        "SELECT k.oid::pg_catalog.int8, ns.nspname::pg_catalog.text, src.relname::pg_catalog.text,
                nt.nspname::pg_catalog.text, dst.relname::pg_catalog.text,
                dst.relkind IN ('r', 'p') AND nt.nspname NOT IN ('pg_catalog', 'information_schema')
                    AND nt.nspname NOT LIKE 'pg_toast%' AND nt.nspname NOT LIKE 'pg_temp_%',
                a.attname::pg_catalog.text, b.attname::pg_catalog.text
         FROM pg_catalog.pg_constraint k
         CROSS JOIN LATERAL pg_catalog.generate_subscripts(k.conkey, 1) pos(i)
         JOIN pg_catalog.pg_attribute a ON a.attrelid = k.conrelid AND a.attnum = k.conkey[pos.i]
         JOIN pg_catalog.pg_attribute b ON b.attrelid = k.confrelid AND b.attnum = k.confkey[pos.i]
         JOIN pg_catalog.pg_class src ON src.oid = k.conrelid
         JOIN pg_catalog.pg_namespace ns ON ns.oid = src.relnamespace
         JOIN pg_catalog.pg_class dst ON dst.oid = k.confrelid
         JOIN pg_catalog.pg_namespace nt ON nt.oid = dst.relnamespace
         WHERE k.contype = 'f' AND (k.conrelid = $1 OR k.confrelid = $1 OR
                ($1 IS NULL AND k.conrelid = ANY($2) AND k.confrelid = ANY($2)))
           AND ns.nspname NOT IN ('pg_catalog', 'information_schema')
           AND ns.nspname NOT LIKE 'pg_toast%' AND ns.nspname NOT LIKE 'pg_temp_%'
           AND (k.conparentid = 0 OR k.conrelid = $1 AND k.confrelid = (
                SELECT parent.confrelid FROM pg_catalog.pg_constraint parent WHERE parent.oid = k.conparentid))
         ORDER BY k.oid, pos.i LIMIT $3",
        &[&oid, &ids, &(PAIR_LIMIT + 1)],
    ).await.map_err(|_| ERROR)?.iter().map(|row| Ok(Pair {
        id: row.try_get(0)?,
        from: id(row.try_get(1)?, row.try_get(2)?),
        to: id(row.try_get(3)?, row.try_get(4)?),
        available: row.try_get(5)?,
        source: row.try_get(6)?, target: row.try_get(7)?,
    })).collect::<Result<Vec<_>, tokio_postgres::Error>>().map_err(|_| ERROR)?;
    let mut data = diagram(tables.into_iter().map(|(_, id)| id).collect(), pairs);
    let (schemas, names): (Vec<_>, Vec<_>) = data
        .tables
        .iter()
        .filter(|table| table.available)
        .filter_map(|table| Relation::from_qualified(&table.id.name))
        .map(|relation| (relation.schema, relation.name))
        .unzip();
    let columns = client.query(
        "SELECT id.schema, id.name, a.name, a.data_type, a.primary_key
         FROM ROWS FROM (pg_catalog.unnest($1::pg_catalog.text[]), pg_catalog.unnest($2::pg_catalog.text[])) id(schema, name)
         JOIN pg_catalog.pg_namespace n ON n.nspname::pg_catalog.text = id.schema
         JOIN pg_catalog.pg_class c ON c.relnamespace = n.oid AND c.relname::pg_catalog.text = id.name
         CROSS JOIN LATERAL (
             SELECT attname::pg_catalog.text AS name,
                pg_catalog.left(pg_catalog.format_type(atttypid, atttypmod), 80) AS data_type,
                EXISTS (SELECT 1 FROM pg_catalog.pg_constraint k WHERE k.conrelid = c.oid
                    AND k.contype = 'p' AND attnum = ANY(k.conkey)) AS primary_key
             FROM pg_catalog.pg_attribute WHERE attrelid = c.oid AND attnum > 0 AND NOT attisdropped
             ORDER BY primary_key DESC, attnum LIMIT $3
         ) a",
        &[&schemas, &names, &COLUMN_LIMIT],
    ).await.map_err(|_| ERROR)?.iter().map(|row| Ok((
        id(row.try_get(0)?, row.try_get(1)?),
        Column { name: row.try_get(2)?, data_type: row.try_get(3)?, primary_key: row.try_get(4)? },
    ))).collect::<Result<Vec<_>, tokio_postgres::Error>>().map_err(|_| ERROR)?;
    add_columns(&mut data, columns);
    Ok(data)
}
