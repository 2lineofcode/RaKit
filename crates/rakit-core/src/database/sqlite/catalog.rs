use super::{
    Catalog, Column, ForeignKey, Index, OBJECTS, Object, Relation, Structure, UNREADABLE, quote,
    read_only, same_file,
};
use rusqlite::Connection;
use std::path::Path;

const DDL_LIMIT: i64 = 32_768;
const UNREADABLE_STRUCTURE: &str = "Unable to read table structure.";

pub fn catalog(path: &Path) -> Result<Catalog, &'static str> {
    let connection = read_only(path)?;
    let mut statement = connection
        .prepare(
            "SELECT name, type FROM sqlite_schema WHERE type IN ('table', 'view')
             AND name NOT GLOB 'sqlite_*' AND length(CAST(name AS BLOB)) <= 4096
             ORDER BY name LIMIT 501",
        )
        .map_err(|_| UNREADABLE)?;
    let mut relations = statement
        .query_map([], |row| {
            Ok(Relation {
                name: row.get(0)?,
                view: row.get::<_, String>(1)? == "view",
            })
        })
        .and_then(Iterator::collect::<rusqlite::Result<Vec<_>>>)
        .map_err(|_| UNREADABLE)?;
    let truncated = relations.len() > 500;
    relations.truncate(500);
    Ok(Catalog {
        internal: false,
        relations,
        truncated,
    })
}

pub fn catalog_with_store(path: &Path, own_store: &Path) -> Result<Catalog, &'static str> {
    let mut catalog = catalog(path)?;
    catalog.internal = same_file(path, own_store);
    Ok(catalog)
}

pub(super) fn require_relation(connection: &Connection, name: &str) -> Result<(), &'static str> {
    let exists: bool = connection
        .query_row(
            "SELECT EXISTS (SELECT 1 FROM main.sqlite_schema WHERE name = ?1
             AND type IN ('table', 'view') AND name NOT GLOB 'sqlite_*')",
            [name],
            |row| row.get(0),
        )
        .map_err(|_| UNREADABLE)?;
    exists
        .then_some(())
        .ok_or("Table or view is no longer available.")
}

pub fn structure(path: &Path, name: &str) -> Result<Structure, &'static str> {
    let connection = read_only(path)?;
    require_relation(&connection, name)?;
    read_structure(&connection, name).map_err(|_| UNREADABLE_STRUCTURE)
}

pub(super) fn read_columns(
    connection: &Connection,
    name: &str,
    limit: usize,
) -> rusqlite::Result<Vec<Column>> {
    connection
        .prepare(&format!("PRAGMA main.table_xinfo({})", quote(name)))?
        .query_map([], |row| {
            Ok(Column {
                name: row.get("name")?,
                data_type: row.get("type")?,
                primary_key: row.get::<_, i64>("pk")? > 0,
                not_null: row.get("notnull")?,
                default_value: row.get("dflt_value")?,
                comment: None,
            })
        })?
        .take(limit)
        .collect()
}

fn read_structure(connection: &Connection, name: &str) -> rusqlite::Result<Structure> {
    let (definition, definition_truncated) = connection.query_row(
        "SELECT coalesce(substr(sql, 1, ?2), ''), coalesce(length(sql) > ?2, 0) FROM main.sqlite_schema
         WHERE name = ?1 AND type IN ('table', 'view')",
        rusqlite::params![name, DDL_LIMIT],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let columns = read_columns(connection, name, 513)?;
    let foreign_keys = connection
        .prepare(
            "SELECT [from], [table], [to], on_update, on_delete
             FROM pragma_foreign_key_list(?1, 'main') ORDER BY id, seq LIMIT ?2",
        )?
        .query_map(rusqlite::params![name, OBJECTS + 1], |row| {
            Ok(ForeignKey {
                name: None,
                editable_name: None,
                column: row.get(0)?,
                target_table: row.get(1)?,
                target_column: row.get(2)?,
                update_rule: row.get(3)?,
                delete_rule: row.get(4)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    let objects = |sql: &str| -> rusqlite::Result<Vec<Object>> {
        connection
            .prepare(sql)?
            .query_map(rusqlite::params![name, OBJECTS + 1], |row| {
                Ok(Object {
                    name: row.get(0)?,
                    definition: row.get(1)?,
                })
            })?
            .collect()
    };
    let indexes = connection
        .prepare(
            "SELECT i.name, coalesce((SELECT group_concat(coalesce(c.name, '…'), ', ')
                 FROM (SELECT name FROM pragma_index_info(i.name, 'main') ORDER BY seqno) c), ''),
                 i.[unique], i.origin, substr(s.sql, 1, 2048)
             FROM pragma_index_list(?1, 'main') i
             LEFT JOIN main.sqlite_schema s ON s.name = i.name AND s.type = 'index'
             ORDER BY i.name LIMIT ?2",
        )?
        .query_map(rusqlite::params![name, OBJECTS + 1], |row| {
            Ok(Index {
                name: row.get(0)?,
                columns: row.get(1)?,
                unique: row.get(2)?,
                origin: row.get(3)?,
                method: None,
                definition: row.get(4)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    Ok(Structure {
        truncated: Default::default(),
        definition_truncated,
        comment: None,
        definition,
        columns,
        foreign_keys,
        indexes,
        triggers: objects(
            "SELECT name, substr(sql, 1, 2048) FROM main.sqlite_schema
             WHERE tbl_name = ?1 AND type = 'trigger' ORDER BY name LIMIT ?2",
        )?,
    }
    .limit_metadata(512))
}
