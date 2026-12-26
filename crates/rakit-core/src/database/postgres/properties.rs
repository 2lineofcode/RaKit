//! Catalog queries adapted from RaKit's database/properties.rs.

use super::{Client, columns};
use crate::database::sqlite::{ForeignKey, Index, Object, Structure};
use tokio_postgres::{Error, Row};

const ERROR: &str = "Unable to read PostgreSQL table structure.";

async fn read_rows<T>(
    client: &Client,
    oid: u32,
    sql: &str,
    map: impl Fn(&Row) -> Result<T, Error>,
) -> Result<Vec<T>, &'static str> {
    client
        .query(sql, &[&oid])
        .await
        .map_err(|_| ERROR)?
        .iter()
        .map(map)
        .collect::<Result<_, _>>()
        .map_err(|_| ERROR)
}

fn rule(code: i8) -> String {
    match code as u8 {
        b'a' => "NO ACTION",
        b'r' => "RESTRICT",
        b'c' => "CASCADE",
        b'n' => "SET NULL",
        b'd' => "SET DEFAULT",
        _ => "—",
    }
    .to_owned()
}

pub(super) async fn read(client: &Client, oid: u32) -> Result<Structure, &'static str> {
    let row = client.query_one(
        "SELECT pg_catalog.left(pg_catalog.obj_description(oid, 'pg_class'), 2048),
                pg_catalog.left(definition, 32768), coalesce(pg_catalog.length(definition) > 32768, false)
         FROM pg_catalog.pg_class
         CROSS JOIN LATERAL (SELECT CASE WHEN relkind IN ('v', 'm')
             THEN pg_catalog.pg_get_viewdef(oid, false) END AS definition) AS ddl
         WHERE oid = $1",
        &[&oid],
    ).await.map_err(|_| ERROR)?;
    let comment = row.try_get(0).map_err(|_| ERROR)?;
    let definition = row
        .try_get::<_, Option<String>>(1)
        .map_err(|_| ERROR)?
        .unwrap_or_default();
    let columns = columns(client, oid).await.map_err(|_| ERROR)?;
    let foreign_keys = read_rows(
        client,
        oid,
        "SELECT a.attname::pg_catalog.text, pg_catalog.format('%I.%I', n.nspname, c.relname),
                b.attname::pg_catalog.text, k.confupdtype, k.confdeltype,
                CASE WHEN k.conparentid=0 THEN k.conname::pg_catalog.text END, k.conname::pg_catalog.text
         FROM pg_catalog.pg_constraint k
         CROSS JOIN LATERAL pg_catalog.generate_subscripts(k.conkey, 1) pos(i)
         JOIN pg_catalog.pg_attribute a ON a.attrelid = k.conrelid AND a.attnum = k.conkey[pos.i]
         JOIN pg_catalog.pg_attribute b ON b.attrelid = k.confrelid AND b.attnum = k.confkey[pos.i]
         JOIN pg_catalog.pg_class c ON c.oid = k.confrelid
         JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace
         WHERE k.conrelid = $1 AND k.contype = 'f' ORDER BY k.conname, k.oid, pos.i LIMIT 129",
        |row| {
            Ok(ForeignKey {
                name: row.try_get(6)?,
                editable_name: row.try_get(5)?,
                column: row.try_get(0)?,
                target_table: row.try_get(1)?,
                target_column: row.try_get(2)?,
                update_rule: rule(row.try_get(3)?),
                delete_rule: rule(row.try_get(4)?),
            })
        },
    )
    .await?;
    let indexes = read_rows(
        client,
        oid,
        "SELECT c.relname::pg_catalog.text,
                coalesce((SELECT pg_catalog.left(pg_catalog.string_agg(
                    pg_catalog.pg_get_indexdef(i.indexrelid, k, false), ', ' ORDER BY k), 1024)
                    FROM pg_catalog.generate_series(1, i.indnkeyatts::pg_catalog.int4) AS parts(k)), ''),
                i.indisunique, am.amname::pg_catalog.text,
                pg_catalog.left(pg_catalog.pg_get_indexdef(i.indexrelid), 2048),
                CASE WHEN i.indisprimary THEN 'pk'
                     WHEN EXISTS (SELECT 1 FROM pg_catalog.pg_constraint k
                         WHERE k.conindid=i.indexrelid AND k.contype IN ('u','x')) THEN 'u'
                     ELSE 'c' END
         FROM pg_catalog.pg_index i
         JOIN pg_catalog.pg_class c ON c.oid = i.indexrelid
         JOIN pg_catalog.pg_am am ON am.oid = c.relam
         WHERE i.indrelid = $1 ORDER BY c.relname LIMIT 129",
        |row| Ok(Index {
            name: row.try_get(0)?,
            columns: row.try_get(1)?,
            unique: row.try_get(2)?,
            method: row.try_get(3)?,
            definition: row.try_get(4)?,
            origin: row.try_get(5)?,
        }),
    ).await?;
    let triggers = read_rows(
        client,
        oid,
        "SELECT tgname::pg_catalog.text, pg_catalog.left(pg_catalog.pg_get_triggerdef(oid), 2048)
         FROM pg_catalog.pg_trigger WHERE tgrelid = $1 AND NOT tgisinternal ORDER BY tgname LIMIT 129",
        |row| Ok(Object {
            name: row.try_get(0)?,
            definition: row.try_get(1)?,
        }),
    ).await?;
    Ok(Structure {
        truncated: Default::default(),
        definition_truncated: row.try_get(2).map_err(|_| ERROR)?,
        comment,
        definition,
        columns,
        foreign_keys,
        indexes,
        triggers,
    }
    .limit_metadata(128))
}
