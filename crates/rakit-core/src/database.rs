//! Database Vault profiles in the RaKit `database_profiles` table, ported from
//! RaKit's `core/storage/database.rs` and `database/mod.rs` (3cab6227).
//!
//! Connection settings use the legacy vault format.

pub mod export;
pub mod postgres;
pub mod query_files;
pub mod snippets;
pub mod sql;
pub mod sqlite;

use crate::{DataDir, layout};
use rusqlite::{OptionalExtension, TransactionBehavior, params};
use std::path::{Path, PathBuf};

const LIMIT: i64 = 100;
const LOAD: &str = "Unable to load saved database connections.";
const SAVE: &str = "Unable to save the database connection.";
const MISSING: &str = "Database connection not found.";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Profile {
    pub id: i64,
    pub label: String,
    /// The connector ID stored by RaKit, such as `sqlite` or `postgres`.
    pub kind: String,
    /// The database file of a SQLite profile.
    pub path: Option<PathBuf>,
    pub postgres: Option<postgres::Target>,
    pub has_credential: bool,
}

fn profile(row: &rusqlite::Row<'_>) -> rusqlite::Result<Profile> {
    let target: String = row.get(2)?;
    let mut target: serde_json::Value = serde_json::from_str(&target).unwrap_or_default();
    let kind = target["kind"].as_str().unwrap_or_default().to_owned();
    let path = (kind == "sqlite")
        .then(|| target["path"].as_str().map(PathBuf::from))
        .flatten();
    let postgres = if let Some(engine) = postgres::Engine::from_kind(&kind) {
        let mut mongo = None;
        if let Some(object) = target.as_object_mut() {
            object.remove("kind");
            if engine == postgres::Engine::MongoDB {
                let options = [
                    "authSource",
                    "srv",
                    "appName",
                    "replicaSet",
                    "directConnection",
                ]
                .into_iter()
                .filter_map(|key| object.remove(key).map(|value| (key.to_owned(), value)))
                .collect();
                mongo = serde_json::from_value(serde_json::Value::Object(options)).ok();
            }
            if engine == postgres::Engine::OpenSearch
                && let Some(pattern) = object.remove("indexPattern")
            {
                object.insert("database".to_owned(), pattern);
            }
        }
        serde_json::from_value::<postgres::Target>(target)
            .ok()
            .map(|mut target| {
                target.engine = engine;
                target.mongo = mongo;
                target
            })
            .filter(postgres::Target::valid_address)
    } else {
        None
    };
    Ok(Profile {
        id: row.get(0)?,
        label: row.get(1)?,
        kind,
        path,
        postgres,
        has_credential: row.get(3)?,
    })
}

pub fn profiles(data: &DataDir) -> Result<Vec<Profile>, &'static str> {
    let Some(connection) = layout::open_read(data)? else {
        return Ok(Vec::new());
    };
    let mut statement = connection
        .prepare("SELECT id, label, target, credential_ref IS NOT NULL FROM database_profiles ORDER BY id")
        .map_err(|_| LOAD)?;
    let rows = statement.query_map([], profile).map_err(|_| LOAD)?;
    rows.collect::<Result<_, _>>().map_err(|_| LOAD)
}

fn writable(data: &DataDir) -> Result<rusqlite::Connection, &'static str> {
    if !data.is_writable() {
        return Err("This RaKit profile is read-only.");
    }
    layout::open(data)
}

fn name(value: &str) -> Result<&str, &'static str> {
    let value = value.trim();
    if value.is_empty() || value.len() > 255 || value.chars().any(char::is_control) {
        return Err("Enter a valid connection name.");
    }
    Ok(value)
}

pub fn save_postgres(
    data: &DataDir,
    previous: Option<&Profile>,
    label: &str,
    target: &postgres::Target,
) -> Result<i64, &'static str> {
    let label = name(label)?;
    if !target.valid_address() {
        return Err("Enter a valid PostgreSQL host, port, database, and username.");
    }
    target.certificate()?;
    let retargeted = previous.is_some_and(|previous| previous.postgres.as_ref() != Some(target));
    let kind = target.engine.kind();
    let engine = target.engine;
    let mongo = target
        .mongo
        .as_ref()
        .map(serde_json::to_value)
        .transpose()
        .map_err(|_| SAVE)?;
    let mut target = serde_json::to_value(target).map_err(|_| SAVE)?;
    let object = target.as_object_mut().ok_or(SAVE)?;
    object.insert("kind".into(), kind.into());
    if let Some(serde_json::Value::Object(options)) = mongo {
        object.extend(options);
    }
    if engine.mysql_protocol() {
        object.remove("tls");
    }
    if engine.search() {
        let pattern = object.remove("database");
        if engine == postgres::Engine::Elasticsearch {
            object.remove("username");
        } else if let Some(pattern) =
            pattern.filter(|value| value.as_str().is_some_and(|pattern| !pattern.is_empty()))
        {
            object.insert("indexPattern".into(), pattern);
        }
    }
    let mut connection = writable(data)?;
    let transaction = connection
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|_| SAVE)?;
    if let Some(previous) = previous {
        let current = transaction
            .query_row(
                "SELECT id, label, target, credential_ref IS NOT NULL FROM database_profiles WHERE id = ?1",
                [previous.id],
                profile,
            )
            .map_err(|_| MISSING)?;
        if current.kind != kind || &current != previous {
            return Err("The PostgreSQL profile changed. Reopen its settings before saving.");
        }
        transaction
            .execute(
                // A password saved by the old app belongs to the target it was
                // saved for. The Keychain item itself is never touched here.
                "UPDATE database_profiles SET label = ?1, target = ?2,
                 credential_ref = CASE WHEN ?4 THEN NULL ELSE credential_ref END
                 WHERE id = ?3",
                params![label, target.to_string(), previous.id, retargeted],
            )
            .map_err(|_| SAVE)?;
        transaction.commit().map_err(|_| SAVE)?;
        return Ok(previous.id);
    }
    let count: i64 = transaction
        .query_row("SELECT count(*) FROM database_profiles", [], |row| {
            row.get(0)
        })
        .map_err(|_| SAVE)?;
    if count >= LIMIT {
        return Err("Too many saved database connections.");
    }
    transaction
        .execute(
            "INSERT INTO database_profiles (label, target) VALUES (?1, ?2)",
            params![label, target.to_string()],
        )
        .map_err(|_| SAVE)?;
    let id = transaction.last_insert_rowid();
    transaction.commit().map_err(|_| SAVE)?;
    Ok(id)
}

fn file_target(path: &Path) -> Result<(String, String), &'static str> {
    let path = path
        .canonicalize()
        .ok()
        .filter(|path| path.is_file())
        .ok_or("Database file is unavailable. Locate it again.")?;
    let path = path
        .into_os_string()
        .into_string()
        .ok()
        .filter(|path| path.len() <= 4096)
        .ok_or("Unsupported database file path.")?;
    let target = serde_json::json!({ "kind": "sqlite", "path": path }).to_string();
    Ok((path, target))
}

/// Save a SQLite file, or return the profile that already owns it. With `id`,
/// replace that profile's file and keep its name. A new profile is called
/// `label`, or after the file.
pub fn save_sqlite(
    data: &DataDir,
    id: Option<i64>,
    file: &Path,
    label: Option<&str>,
) -> Result<i64, &'static str> {
    let (path, target) = file_target(file)?;
    sqlite::catalog(Path::new(&path)).map_err(|_| "Unable to read this SQLite database.")?;
    let label = match label {
        Some(label) => name(label)?,
        None => Path::new(&path)
            .file_stem()
            .and_then(|stem| stem.to_str())
            .and_then(|stem| name(stem).ok())
            .unwrap_or("SQLite"),
    };
    let mut connection = writable(data)?;
    let transaction = connection
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|_| SAVE)?;
    let duplicate: Option<i64> = transaction
        .query_row(
            "SELECT id FROM database_profiles
             WHERE json_extract(target, '$.kind') = 'sqlite'
               AND (sqlite_path = ?1 OR json_extract(target, '$.path') = ?1)
             ORDER BY sqlite_path IS NOT NULL DESC, id",
            [&path],
            |row| row.get(0),
        )
        .optional()
        .map_err(|_| SAVE)?;
    let saved = match (id, duplicate) {
        (None, Some(existing)) => existing,
        (Some(current), Some(existing)) if current != existing => {
            return Err("This database file is already saved.");
        }
        (Some(current), _) => {
            let changed = transaction
                .execute(
                    "UPDATE database_profiles SET target = ?1, sqlite_path = ?2
                     WHERE id = ?3 AND json_extract(target, '$.kind') = 'sqlite'",
                    params![target, path, current],
                )
                .map_err(|_| SAVE)?;
            if changed != 1 {
                return Err(MISSING);
            }
            current
        }
        (None, None) => {
            let count: i64 = transaction
                .query_row("SELECT count(*) FROM database_profiles", [], |row| {
                    row.get(0)
                })
                .map_err(|_| SAVE)?;
            if count >= LIMIT {
                return Err("Database Vault supports up to 100 saved connections.");
            }
            transaction
                .execute(
                    "INSERT INTO database_profiles(label, target, sqlite_path) VALUES (?1, ?2, ?3)",
                    params![label, target, path],
                )
                .map_err(|_| SAVE)?;
            transaction.last_insert_rowid()
        }
    };
    transaction.commit().map_err(|_| SAVE)?;
    Ok(saved)
}

pub fn rename(data: &DataDir, id: i64, label: &str) -> Result<(), &'static str> {
    let changed = writable(data)?
        .execute(
            "UPDATE database_profiles SET label = ?1 WHERE id = ?2",
            params![name(label)?, id],
        )
        .map_err(|_| SAVE)?;
    if changed == 1 { Ok(()) } else { Err(MISSING) }
}

/// Forget a profile while leaving the database and any legacy credentials in place.
pub fn remove(data: &DataDir, id: i64) -> Result<(), &'static str> {
    let mut connection = writable(data)?;
    let transaction = connection
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|_| SAVE)?;
    let current = transaction.query_row(
        "SELECT id, label, target, credential_ref IS NOT NULL FROM database_profiles WHERE id = ?1",
        [id],
        profile,
    ).map_err(|_| MISSING)?;
    if current.kind != "sqlite" && current.postgres.is_none() {
        return Err(MISSING);
    }
    transaction
        .execute("DELETE FROM database_profiles WHERE id = ?1", [id])
        .map_err(|_| "Unable to remove the database connection.")?;
    transaction.commit().map_err(|_| SAVE)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saves_each_file_once_and_keeps_foreign_profiles() {
        let home = tempfile::tempdir().unwrap();
        let data = DataDir::new(home.path(), Some(&home.path().join("profile"))).unwrap();
        let file = home.path().join("shop.db");
        rusqlite::Connection::open(&file)
            .unwrap()
            .execute_batch("CREATE TABLE items(id INTEGER PRIMARY KEY)")
            .unwrap();
        let id = save_sqlite(&data, None, &file, None).unwrap();
        assert_eq!(save_sqlite(&data, None, &file, None).unwrap(), id);
        layout::open(&data)
            .unwrap()
            .execute(
                r#"INSERT INTO database_profiles(label, target) VALUES ('pg', '{"kind":"postgres"}')"#,
                [],
            )
            .unwrap();
        rename(&data, id, " Shop ").unwrap();
        let saved = profiles(&data).unwrap();
        assert_eq!(saved.len(), 2);
        assert_eq!(saved[0].label, "Shop");
        assert!(remove(&data, saved[1].id).is_err());
        remove(&data, id).unwrap();
        assert!(file.is_file());
    }

    #[test]
    fn editing_drops_a_saved_password_only_when_the_target_changes() {
        let home = tempfile::tempdir().unwrap();
        let data = DataDir::new(home.path(), Some(&home.path().join("profile"))).unwrap();
        let mut target = postgres::Target {
            engine: Default::default(),
            mongo: None,
            host: "db.test".into(),
            port: 5432,
            database: "shop".into(),
            username: "app".into(),
            tls: true,
            ca_pem: None,
        };
        let id = save_postgres(&data, None, "Shop", &target).unwrap();
        layout::open(&data)
            .unwrap()
            .execute("UPDATE database_profiles SET credential_ref = 'old'", [])
            .unwrap();
        let saved = || profiles(&data).unwrap().remove(0);

        save_postgres(&data, Some(&saved()), "Renamed", &target).unwrap();
        assert!(saved().has_credential);

        let other = save_postgres(&data, None, "Legacy", &target).unwrap();
        layout::open(&data)
            .unwrap()
            .execute(
                "UPDATE database_profiles SET credential_ref = 'kept' WHERE id = ?1",
                [other],
            )
            .unwrap();
        remove(&data, other).unwrap();

        target.host = "other.test".into();
        assert_eq!(
            save_postgres(&data, Some(&saved()), "Renamed", &target),
            Ok(id)
        );
        assert!(!saved().has_credential);
        assert_eq!(saved().postgres, Some(target));
    }
}
