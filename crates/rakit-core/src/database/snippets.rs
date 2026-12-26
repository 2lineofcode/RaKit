//! SQLite snippets in the common RaKit library (core/storage/snippets.rs).
use super::writable;
use crate::{DataDir, layout};
use rusqlite::{TransactionBehavior, params};

const LIMIT: i64 = 100;
const LOAD: &str = "Unable to load SQL snippets.";
const SAVE: &str = "Unable to save the SQL snippet.";
const REMOVE: &str = "Unable to remove the SQL snippet.";
const MISSING: &str = "SQL snippet not found.";

#[derive(Clone)]
pub struct Snippet {
    pub id: i64,
    pub name: String,
    pub sql: String,
}

pub fn list(data: &DataDir) -> Result<Vec<Snippet>, &'static str> {
    let Some(connection) = layout::open_read(data)? else {
        return Ok(Vec::new());
    };
    let mut statement = connection
        .prepare(
            "SELECT id,name,sql FROM database_snippets WHERE dialect='sqlite'
         ORDER BY name COLLATE NOCASE,id LIMIT ?1",
        )
        .map_err(|_| LOAD)?;
    let rows = statement
        .query_map([LIMIT], |row| {
            Ok(Snippet {
                id: row.get(0)?,
                name: row.get(1)?,
                sql: row.get(2)?,
            })
        })
        .map_err(|_| LOAD)?;
    rows.collect::<Result<_, _>>().map_err(|_| LOAD)
}

pub fn save(
    data: &DataDir,
    id: Option<i64>,
    name: &str,
    sql: &str,
) -> Result<Snippet, &'static str> {
    let name = name.trim();
    if name.is_empty() || name.len() > 128 || name.chars().any(char::is_control) {
        return Err("Enter a SQL snippet name up to 128 bytes.");
    }
    if sql.trim().is_empty() || sql.len() > 16 * 1024 || sql.contains('\0') {
        return Err("Enter SQL up to 16 KiB without NUL characters.");
    }
    let mut connection = writable(data)?;
    let tx = connection
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|_| SAVE)?;
    let id = if let Some(id) = id {
        let changed = tx
            .execute(
                "UPDATE database_snippets SET name=?1,sql=?2 WHERE id=?3 AND dialect='sqlite'",
                params![name, sql, id],
            )
            .map_err(|_| SAVE)?;
        if changed != 1 {
            return Err(MISSING);
        }
        id
    } else {
        let count: i64 = tx
            .query_row("SELECT count(*) FROM database_snippets", [], |row| {
                row.get(0)
            })
            .map_err(|_| SAVE)?;
        if count >= LIMIT {
            return Err("You can save up to 100 SQL snippets.");
        }
        tx.execute(
            "INSERT INTO database_snippets(name,sql,dialect) VALUES (?1,?2,'sqlite')",
            params![name, sql],
        )
        .map_err(|_| SAVE)?;
        tx.last_insert_rowid()
    };
    tx.commit().map_err(|_| SAVE)?;
    Ok(Snippet {
        id,
        name: name.to_owned(),
        sql: sql.to_owned(),
    })
}

pub fn remove(data: &DataDir, id: i64) -> Result<(), &'static str> {
    let changed = writable(data)?
        .execute(
            "DELETE FROM database_snippets WHERE id=?1 AND dialect='sqlite'",
            [id],
        )
        .map_err(|_| REMOVE)?;
    if changed == 1 { Ok(()) } else { Err(MISSING) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snippets_roundtrip_with_the_legacy_table() {
        let home = tempfile::tempdir().unwrap();
        let data = DataDir::new(home.path(), Some(&home.path().join("profile"))).unwrap();
        let connection = layout::open(&data).unwrap();
        connection
            .execute(
                "INSERT INTO database_snippets(name,sql,dialect) VALUES
             ('Legacy', 'SELECT 1', 'sqlite'), ('Other', 'SELECT 2', 'postgres')",
                [],
            )
            .unwrap();
        assert!(save(&data, Some(2), "Wrong dialect", "SELECT 3").is_err());
        assert!(remove(&data, 2).is_err());
        save(&data, Some(1), " Edited ", " SELECT 4;\r\n").unwrap();
        let items = list(&data).unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].name, "Edited");
        assert_eq!(items[0].sql, " SELECT 4;\r\n");
        remove(&data, 1).unwrap();
        assert!(list(&data).unwrap().is_empty());
        assert_eq!(
            connection
                .query_row("SELECT name FROM database_snippets", [], |row| row
                    .get::<_, String>(0))
                .unwrap(),
            "Other"
        );
    }
}
