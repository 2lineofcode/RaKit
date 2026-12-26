//! SQLite relationship metadata, adapted from RaKit database/diagram.rs (3cab6227).

use super::read_only;
use std::{collections::BTreeMap, path::Path};

pub(in crate::database) const ERROR: &str = "Unable to read table relationships.";
pub(in crate::database) const TABLE_LIMIT: i64 = 120;
pub(in crate::database) const PAIR_LIMIT: i64 = 512;
pub(in crate::database) const COLUMN_LIMIT: i64 = 32;

pub struct Diagram {
    pub tables: Vec<Table>,
    pub keys: Vec<ForeignKey>,
    pub truncated: bool,
}

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct TableId {
    pub name: String,
}

impl TableId {
    fn sqlite(name: String) -> Self {
        Self { name }
    }
}

pub struct Column {
    pub name: String,
    pub data_type: String,
    pub primary_key: bool,
}

pub struct Table {
    pub id: TableId,
    pub available: bool,
    pub columns: Vec<Column>,
}

pub struct ForeignKey {
    pub from: TableId,
    pub to: TableId,
    pub columns: Vec<(String, Option<String>)>,
}

pub(in crate::database) struct Pair {
    pub(in crate::database) id: i64,
    pub(in crate::database) from: TableId,
    pub(in crate::database) to: TableId,
    pub(in crate::database) available: bool,
    pub(in crate::database) source: String,
    pub(in crate::database) target: Option<String>,
}

pub(in crate::database) fn diagram(initial: Vec<TableId>, mut pairs: Vec<Pair>) -> Diagram {
    let mut truncated = initial.len() > TABLE_LIMIT as usize || pairs.len() > PAIR_LIMIT as usize;
    if pairs.len() > PAIR_LIMIT as usize {
        if let Some(extra) = pairs.pop() {
            // Never present part of a composite foreign key as the complete constraint.
            while pairs
                .last()
                .is_some_and(|pair| pair.id == extra.id && pair.from == extra.from)
            {
                pairs.pop();
            }
        }
    }
    let mut tables: BTreeMap<_, _> = initial
        .into_iter()
        .take(TABLE_LIMIT as usize)
        .map(|id| (id, true))
        .collect();
    let mut keys: Vec<ForeignKey> = Vec::new();
    let mut previous_id = None;
    for pair in pairs {
        let additional = usize::from(!tables.contains_key(&pair.from))
            + usize::from(pair.from != pair.to && !tables.contains_key(&pair.to));
        if tables.len() + additional > TABLE_LIMIT as usize {
            truncated = true;
            continue;
        }
        tables.entry(pair.from.clone()).or_insert(true);
        tables.entry(pair.to.clone()).or_insert(pair.available);
        let columns = (pair.source, pair.target);
        if let Some(key) = keys
            .last_mut()
            .filter(|key| previous_id == Some(pair.id) && key.from == pair.from)
        {
            key.columns.push(columns);
        } else {
            keys.push(ForeignKey {
                from: pair.from,
                to: pair.to,
                columns: vec![columns],
            });
        }
        previous_id = Some(pair.id);
    }
    Diagram {
        tables: tables
            .into_iter()
            .map(|(id, available)| Table {
                id,
                available,
                columns: Vec::new(),
            })
            .collect(),
        keys,
        truncated,
    }
}

pub(in crate::database) fn add_columns(
    diagram: &mut Diagram,
    rows: impl IntoIterator<Item = (TableId, Column)>,
) {
    for (id, column) in rows {
        if let Ok(index) = diagram.tables.binary_search_by(|table| table.id.cmp(&id)) {
            diagram.tables[index].columns.push(column);
        }
    }
}

fn sqlite_names<'a>(names: impl IntoIterator<Item = &'a TableId>) -> Result<String, &'static str> {
    serde_json::to_string(&names.into_iter().map(|id| &id.name).collect::<Vec<_>>())
        .map_err(|_| ERROR)
}

pub fn read(path: &Path, focus: Option<&str>) -> Result<Diagram, &'static str> {
    if focus.is_some_and(|name| name.is_empty() || name.len() > 4096 || name.contains('\0')) {
        return Err("Invalid table or view.");
    }
    let mut conn = read_only(path)?;
    let conn = conn.transaction().map_err(|_| ERROR)?;
    let tables = conn
        .prepare(
            "SELECT name FROM main.sqlite_schema WHERE type = 'table' AND name NOT GLOB 'sqlite_*'
            AND length(CAST(name AS BLOB)) <= 4096 AND (?1 IS NULL OR name = ?1)
         ORDER BY name LIMIT ?2",
        )
        .map_err(|_| ERROR)?
        .query_map(rusqlite::params![focus, TABLE_LIMIT + 1], |row| {
            Ok(TableId::sqlite(row.get(0)?))
        })
        .map_err(|_| ERROR)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(|_| ERROR)?;
    if focus.is_some() && tables.is_empty() {
        return Err("Table or view is no longer available.");
    }
    let names = sqlite_names(tables.iter().take(TABLE_LIMIT as usize))?;
    let rows = conn.prepare(
        "SELECT fk.id, child.name, coalesce(parent.name, substr(fk.[table], 1, 256)),
                parent.name IS NOT NULL, substr(fk.[from], 1, 256),
                substr(coalesce(fk.[to], (SELECT pk.name FROM pragma_table_info(parent.name, 'main') AS pk
                    WHERE pk.pk = fk.seq + 1)), 1, 256)
         FROM main.sqlite_schema AS child
         CROSS JOIN pragma_foreign_key_list(child.name, 'main') AS fk
         LEFT JOIN main.sqlite_schema AS parent ON parent.type = 'table'
            AND parent.name = fk.[table] COLLATE NOCASE AND parent.name NOT GLOB 'sqlite_*'
            AND length(CAST(parent.name AS BLOB)) <= 4096
         WHERE child.type = 'table' AND child.name NOT GLOB 'sqlite_*'
            AND length(CAST(child.name AS BLOB)) <= 4096
            AND (child.name = ?1 OR parent.name = ?1 OR (?1 IS NULL
                AND child.name IN (SELECT value FROM json_each(?2))
                AND parent.name IN (SELECT value FROM json_each(?2))))
         ORDER BY child.name, fk.id, fk.seq LIMIT ?3",
    ).map_err(|_| ERROR)?.query_map(rusqlite::params![focus, names, PAIR_LIMIT + 1], |row| {
        Ok(Pair {
            id: row.get(0)?,
            from: TableId::sqlite(row.get(1)?),
            to: TableId::sqlite(row.get(2)?),
            available: row.get(3)?,
            source: row.get(4)?,
            target: row.get(5)?,
        })
    }).map_err(|_| ERROR)?.collect::<rusqlite::Result<Vec<_>>>().map_err(|_| ERROR)?;
    let mut data = diagram(tables, rows);
    let names = sqlite_names(
        data.tables
            .iter()
            .filter(|table| table.available)
            .map(|table| &table.id),
    )?;
    let columns = conn.prepare(
        "SELECT table_name, column_name, data_type, primary_key FROM (
            SELECT t.value AS table_name, substr(c.name, 1, 256) AS column_name,
                substr(c.type, 1, 80) AS data_type, c.pk > 0 AS primary_key,
                row_number() OVER (PARTITION BY t.value ORDER BY c.pk > 0 DESC, c.cid) AS rank
            FROM json_each(?1) t CROSS JOIN pragma_table_xinfo(t.value, 'main') c WHERE c.hidden <> 1
        ) WHERE rank <= ?2 ORDER BY table_name, rank",
    ).map_err(|_| ERROR)?.query_map(rusqlite::params![names, COLUMN_LIMIT], |row| {
        Ok((TableId::sqlite(row.get(0)?), Column { name: row.get(1)?, data_type: row.get(2)?, primary_key: row.get(3)? }))
    }).map_err(|_| ERROR)?.collect::<rusqlite::Result<Vec<_>>>().map_err(|_| ERROR)?;
    add_columns(&mut data, columns);
    Ok(data)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sqlite_diagrams_bound_the_number_of_tables() {
        let file = tempfile::NamedTempFile::new().unwrap();
        let conn = rusqlite::Connection::open(file.path()).unwrap();
        conn.execute_batch("CREATE TABLE parent (a INT, b INT, PRIMARY KEY (a, b));")
            .unwrap();
        for index in 0..257 {
            conn.execute_batch(&format!(
                "CREATE TABLE c{index:03} (x INT, y INT, FOREIGN KEY (x, y) REFERENCES parent);"
            ))
            .unwrap();
        }
        conn.execute_batch("CREATE TABLE a0 (x INT REFERENCES parent(a));")
            .unwrap();
        let overview = read(file.path(), None).unwrap();
        assert_eq!(overview.tables.len(), TABLE_LIMIT as usize);
        assert!(overview.truncated);
        let data = read(file.path(), Some("parent")).unwrap();
        assert!(data.truncated);
        assert_eq!(data.tables.len(), TABLE_LIMIT as usize);
        assert_eq!(data.keys.len(), TABLE_LIMIT as usize - 1);
        assert_eq!(data.keys.last().unwrap().from.name, "c117");
        assert_eq!(data.keys.last().unwrap().columns.len(), 2);
    }

    #[test]
    fn diagram_drops_a_composite_key_that_crosses_the_pair_limit() {
        let parent = TableId::sqlite("parent".into());
        let child = TableId::sqlite("child".into());
        let pairs = (0..=PAIR_LIMIT)
            .map(|index| Pair {
                id: index / 3,
                from: child.clone(),
                to: parent.clone(),
                available: true,
                source: index.to_string(),
                target: Some("id".into()),
            })
            .collect();
        let data = diagram(vec![parent, child], pairs);
        assert!(data.truncated);
        assert_eq!(
            data.keys.iter().map(|key| key.columns.len()).sum::<usize>(),
            510
        );
    }

    #[test]
    fn resolves_composite_keys_in_primary_key_order_and_keeps_missing_targets() {
        let file = tempfile::NamedTempFile::new().unwrap();
        let connection = rusqlite::Connection::open(file.path()).unwrap();
        connection
            .execute_batch(
                r#"CREATE TABLE "A.Parent" (a INT, b INT, self_b INT, self_a INT,
                PRIMARY KEY (b, a), FOREIGN KEY (self_b, self_a) REFERENCES "a.parent");
               CREATE TABLE child (x INT, y INT, FOREIGN KEY (x, y) REFERENCES "a.parent");
               CREATE TABLE orphan (x INT REFERENCES missing);
               CREATE TABLE standalone (id INT PRIMARY KEY);
               CREATE VIEW ignored_view AS SELECT 1;"#,
            )
            .unwrap();
        let local = read(file.path(), Some("A.Parent")).unwrap();
        assert_eq!(local.tables.len(), 2);
        assert!(local.keys[0].from == local.keys[0].to);
        assert_eq!(
            local.keys[1].columns,
            [
                ("x".into(), Some("b".into())),
                ("y".into(), Some("a".into())),
            ]
        );
        assert_eq!(read(file.path(), None).unwrap().tables.len(), 4);
        let broken = read(file.path(), Some("orphan")).unwrap();
        assert!(!broken.tables[0].available);
        assert_eq!(broken.keys[0].columns, [("x".into(), None)]);
    }
}
