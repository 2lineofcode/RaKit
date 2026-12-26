//! SQL documents and their connection targets. Storage matches RaKit's
//! database/query_files.rs and core/storage/database.rs (3cab6227).
use super::writable;
use crate::{
    DataDir, layout,
    notes::{Item, Note, Vault, Workspace},
};
use rusqlite::{Connection, OptionalExtension, params};
use std::{
    collections::HashMap,
    ffi::OsStr,
    os::unix::{ffi::OsStrExt, fs::MetadataExt},
    path::{Path, PathBuf},
};
use uuid::Uuid;

const ACCESS: &str = "Unable to access query files.";
const TARGET: &str = "Unable to save the query connection.";
const MISSING: &str = "Linked query folder not found.";

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Source {
    pub owner: i64,
    pub link: Option<String>,
}

impl Source {
    pub fn local(owner: i64) -> Self {
        Self { owner, link: None }
    }

    fn scope(&self) -> &str {
        self.link.as_deref().unwrap_or_default()
    }
}

pub struct Link {
    pub id: String,
    path: String,
    device: u64,
    inode: u64,
}

impl Link {
    pub fn name(&self) -> &str {
        Path::new(&self.path)
            .file_name()
            .and_then(OsStr::to_str)
            .unwrap_or(&self.path)
    }
}

#[derive(Default)]
pub struct Files {
    vaults: HashMap<Source, Vault>,
}

pub enum Action {
    List,
    Create {
        folder: Option<i64>,
        name: String,
        sql: String,
    },
    Save(Note),
    SetTarget {
        file: i64,
        target: i64,
    },
    Rename {
        note: Note,
        name: String,
    },
    Folder {
        id: Option<i64>,
        name: String,
        parent: Option<i64>,
    },
    Move {
        item: Item,
        folder: Option<i64>,
    },
    Trash(Item),
}

#[derive(Default)]
pub struct Snapshot {
    pub workspace: Option<Workspace>,
    pub file: Option<Note>,
    pub link: Option<Link>,
    pub targets: HashMap<i64, i64>,
}

fn require_query_profile(connection: &Connection, id: i64) -> Result<(), String> {
    let supported: bool = connection
        .query_row(
            "SELECT EXISTS (SELECT 1 FROM database_profiles
         WHERE id=?1 AND json_extract(target, '$.kind') IN ('sqlite', 'postgres'))",
            [id],
            |row| row.get(0),
        )
        .map_err(|_| super::MISSING)?;
    if supported {
        Ok(())
    } else {
        Err(super::MISSING.into())
    }
}

fn link(connection: &Connection, owner: i64) -> Result<Option<Link>, String> {
    connection
        .query_row(
            "SELECT link_id,path,device,inode FROM database_query_links WHERE profile_id=?1",
            [owner],
            |row| {
                Ok(Link {
                    id: row.get(0)?,
                    path: row.get(1)?,
                    device: row.get::<_, i64>(2)? as u64,
                    inode: row.get::<_, i64>(3)? as u64,
                })
            },
        )
        .optional()
        .map_err(|_| "Unable to load the linked query folder.".into())
}

fn targets(connection: &Connection, source: &Source) -> Result<HashMap<Vec<u8>, i64>, String> {
    let mut statement = connection.prepare(
        "SELECT relative_path,target_id FROM database_query_targets WHERE owner_id=?1 AND scope=?2",
    ).map_err(|_| ACCESS)?;
    let rows = statement
        .query_map(params![source.owner, source.scope()], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })
        .map_err(|_| ACCESS)?;
    rows.collect::<Result<_, _>>().map_err(|_| ACCESS.into())
}

fn remap(
    connection: &mut Connection,
    source: &Source,
    moves: &[(PathBuf, PathBuf)],
) -> Result<(), String> {
    if moves.is_empty() {
        return Ok(());
    }
    let transaction = connection.transaction().map_err(|_| TARGET)?;
    let mut moved = Vec::new();
    for (old, target) in targets(&transaction, source)? {
        let relative = Path::new(OsStr::from_bytes(&old));
        let Some((suffix, next)) = moves
            .iter()
            .find_map(|(from, to)| relative.strip_prefix(from).ok().map(|suffix| (suffix, to)))
        else {
            continue;
        };
        transaction.execute(
            "DELETE FROM database_query_targets WHERE owner_id=?1 AND scope=?2 AND relative_path=?3",
            params![source.owner, source.scope(), old],
        ).map_err(|_| TARGET)?;
        if !next.starts_with(".trash") {
            let path = if suffix.as_os_str().is_empty() {
                next.clone()
            } else {
                next.join(suffix)
            };
            moved.push((path, target));
        }
    }
    for (path, target) in moved {
        set_target(
            &transaction,
            source,
            path.as_os_str().as_encoded_bytes(),
            target,
        )?;
    }
    transaction.commit().map_err(|_| TARGET.into())
}

fn set_target(
    connection: &Connection,
    source: &Source,
    path: &[u8],
    target: i64,
) -> Result<(), String> {
    let changed = connection
        .execute(
            "INSERT INTO database_query_targets(owner_id,scope,relative_path,target_id)
         SELECT ?1,?2,?3,?4 WHERE ?2='' OR EXISTS (
           SELECT 1 FROM database_query_links WHERE profile_id=?1 AND link_id=?2)
         ON CONFLICT(owner_id,scope,relative_path) DO UPDATE SET target_id=excluded.target_id",
            params![source.owner, source.scope(), path, target],
        )
        .map_err(|_| TARGET)?;
    if changed == 1 {
        Ok(())
    } else {
        Err(MISSING.into())
    }
}

fn file_name(name: &str) -> Result<&str, String> {
    let name = name.trim();
    let stem = name
        .rsplit_once('.')
        .filter(|(_, suffix)| suffix.eq_ignore_ascii_case("sql"))
        .map_or(name, |(stem, _)| stem);
    if stem.is_empty() || name.len() > 644 {
        Err("Enter a query name.".into())
    } else {
        Ok(stem)
    }
}

fn check_body(body: &str) -> Result<(), String> {
    if body.len() > 65536 || body.contains('\0') {
        return Err("Query files support up to 64 KiB of SQL without null characters.".into());
    }
    Ok(())
}

impl Files {
    pub fn forget(&mut self, owner: i64) {
        self.vaults.retain(|source, _| source.owner != owner);
    }

    pub fn action(
        &mut self,
        data: &DataDir,
        source: &Source,
        action: Action,
    ) -> Result<Snapshot, String> {
        self.perform(data, source, action).map_err(|error| {
            match error.as_str() {
                "Unable to access the Notes folder." if source.link.is_some() => "Unable to access the linked query folder.".into(),
                "Unable to access the Notes folder." => ACCESS.into(),
                "This note changed on disk. Copy your draft before reloading notes." =>
                    "This query file changed on disk. Copy your draft before reopening it.".into(),
                "Note or folder not found. Reload notes." => "Query file or folder not found. Refresh the Query folder.".into(),
                "You can save up to 200 notes." => "You can save up to 200 query files per connection.".into(),
                "Notes files must be UTF-8 Markdown up to 64 KiB, without hard links." | "Notes files must be valid UTF-8." |
                "Notes support up to 64 KiB of Markdown each, without null characters." =>
                    "Query files must be UTF-8 SQL up to 64 KiB, without hard links or null characters.".into(),
                _ => error,
            }
        })
    }

    fn perform(
        &mut self,
        data: &DataDir,
        source: &Source,
        action: Action,
    ) -> Result<Snapshot, String> {
        let mut connection = if matches!(action, Action::List) {
            layout::open_read(data)?.ok_or(super::MISSING)?
        } else {
            writable(data)?
        };
        require_query_profile(&connection, source.owner)?;
        let linked = link(&connection, source.owner)?;
        let vault = match &source.link {
            Some(id) => {
                let linked = linked
                    .as_ref()
                    .filter(|link| &link.id == id)
                    .ok_or(MISSING)?;
                self.vaults.entry(source.clone()).or_insert_with(|| {
                    Vault::linked_sql(linked.path.clone().into(), (linked.device, linked.inode))
                })
            }
            None => {
                let vault = self
                    .vaults
                    .entry(source.clone())
                    .or_insert_with(|| Vault::sql(data.root(), source.owner));
                if matches!(action, Action::List) && !vault.sql_exists().map_err(|_| ACCESS)? {
                    return Ok(Snapshot {
                        workspace: Some(Workspace {
                            notes: Vec::new(),
                            folders: Vec::new(),
                            revision: String::new(),
                        }),
                        link: linked,
                        ..Snapshot::default()
                    });
                }
                vault
            }
        };
        if !matches!(action, Action::List) {
            vault.initialize()?;
        }
        let mut snapshot = Snapshot::default();
        let remap = |moves: &[(PathBuf, PathBuf)]| remap(&mut connection, source, moves);
        match action {
            Action::List => snapshot.workspace = Some(vault.workspace()?),
            Action::Create { folder, name, sql } => {
                check_body(&sql)?;
                let (file, workspace) =
                    vault.create_document(folder, Some(file_name(&name)?), &sql)?;
                snapshot.file = Some(file);
                snapshot.workspace = Some(workspace);
            }
            Action::Save(note) => {
                check_body(&note.body)?;
                snapshot.file = Some(vault.save_document_body(&note)?);
            }
            Action::SetTarget { file, target } => {
                require_query_profile(&connection, target)?;
                set_target(
                    &connection,
                    source,
                    vault.verified_document_path(file)?,
                    target,
                )?;
            }
            Action::Rename { note, name } => {
                snapshot.file = Some(vault.rename_document(
                    note.id,
                    file_name(&name)?,
                    &note.revision,
                    remap,
                )?);
                snapshot.workspace = Some(vault.workspace()?);
            }
            Action::Folder { id, name, parent } => {
                vault.folder_save_with(id, &name, parent, remap)?;
                snapshot.workspace = Some(vault.workspace()?);
            }
            Action::Move { item, folder } => {
                snapshot.workspace = Some(vault.move_items_with(&[item], folder, remap)?)
            }
            Action::Trash(item) => snapshot.workspace = Some(vault.delete_with(&[item], remap)?),
        }
        if snapshot.workspace.is_some() {
            let stored = targets(&connection, source)?;
            snapshot.targets = vault
                .document_paths()
                .filter_map(|(id, path)| stored.get(path).map(|&target| (id, target)))
                .collect();
        }
        snapshot.link = linked;
        Ok(snapshot)
    }

    pub fn link_folder(
        &mut self,
        data: &DataDir,
        owner: i64,
        folder: &Path,
    ) -> Result<Link, String> {
        let connection = writable(data)?;
        require_query_profile(&connection, owner)?;
        if link(&connection, owner)?.is_some() {
            return Err("Unlink the current query folder before linking another.".into());
        }
        let folder = folder.canonicalize().map_err(|_| ACCESS)?;
        let app = data.root().canonicalize().map_err(|_| ACCESS)?;
        if folder.starts_with(&app) || app.starts_with(&folder) {
            return Err("Choose a query folder outside the RaKit storage directory.".into());
        }
        let path = folder
            .to_str()
            .ok_or("Choose a named local folder.")?
            .to_owned();
        let meta = folder.metadata().map_err(|_| ACCESS)?;
        let link = Link {
            id: Uuid::new_v4().to_string(),
            path,
            device: meta.dev(),
            inode: meta.ino(),
        };
        Vault::linked_sql(folder, (link.device, link.inode)).initialize()?;
        connection.execute(
            "INSERT INTO database_query_links(profile_id,link_id,path,device,inode) VALUES (?1,?2,?3,?4,?5)",
            params![owner, link.id, link.path, link.device as i64, link.inode as i64],
        ).map_err(|_| "Unable to link the query folder.")?;
        Ok(link)
    }

    pub fn unlink_folder(&mut self, data: &DataDir, source: &Source) -> Result<(), String> {
        let connection = writable(data)?;
        require_query_profile(&connection, source.owner)?;
        let changed = connection
            .execute(
                "DELETE FROM database_query_links WHERE profile_id=?1 AND link_id=?2",
                params![source.owner, source.link.as_deref().ok_or(MISSING)?],
            )
            .map_err(|_| "Unable to unlink the query folder.")?;
        if changed != 1 {
            return Err(MISSING.into());
        }
        self.vaults.remove(source);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile(connection: &Connection, label: &str) -> i64 {
        connection.execute(
            "INSERT INTO database_profiles(label,target) VALUES (?1,json_object('kind','sqlite','path',?1))",
            [label],
        ).unwrap();
        connection.last_insert_rowid()
    }

    #[test]
    fn legacy_files_preserve_conflicts_and_remap_targets_atomically() {
        let home = tempfile::tempdir().unwrap();
        let data = DataDir::new(home.path(), Some(&home.path().join("profile"))).unwrap();
        let connection = layout::open(&data).unwrap();
        let owner = profile(&connection, "Owner");
        let target = profile(&connection, "Target");
        let source = Source::local(owner);
        let folder = data.root().join("queries").join(owner.to_string());
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("old.SQL"), "SELECT 1").unwrap();
        connection.execute(
            "INSERT INTO database_query_targets(owner_id,scope,relative_path,target_id) VALUES (?1,'',?2,?3)",
            params![owner, b"old.SQL".as_slice(), target],
        ).unwrap();
        let mut files = Files::default();
        let listed = files.action(&data, &source, Action::List).unwrap();
        let note = listed.workspace.unwrap().notes.remove(0);
        assert_eq!(listed.targets[&note.id], target);
        connection
            .execute_batch(
                "CREATE TRIGGER fail_binding BEFORE INSERT ON database_query_targets
             BEGIN SELECT RAISE(ABORT, 'fixture'); END;",
            )
            .unwrap();
        let rename = || Action::Rename {
            note: note.clone(),
            name: "new".into(),
        };
        assert!(files.action(&data, &source, rename()).is_err());
        assert!(!folder.join("new.sql").exists());
        assert_eq!(
            std::fs::read_to_string(folder.join("old.SQL")).unwrap(),
            note.body
        );
        connection
            .execute_batch("DROP TRIGGER fail_binding")
            .unwrap();
        let renamed = files
            .action(&data, &source, rename())
            .unwrap()
            .file
            .unwrap();
        assert_eq!(renamed.id, note.id);
        assert_eq!(
            targets(&connection, &source).unwrap(),
            HashMap::from([(b"new.sql".to_vec(), target)])
        );

        std::fs::write(folder.join("new.sql"), "SELECT 2").unwrap();
        let mut draft = renamed;
        draft.body = "SELECT 3".into();
        assert!(files.action(&data, &source, Action::Save(draft)).is_err());
        assert_eq!(
            std::fs::read_to_string(folder.join("new.sql")).unwrap(),
            "SELECT 2"
        );
    }

    #[test]
    fn linked_folder_roundtrips_without_following_replacements() {
        let home = tempfile::tempdir().unwrap();
        let data = DataDir::new(home.path(), Some(&home.path().join("profile"))).unwrap();
        let connection = layout::open(&data).unwrap();
        let owner = profile(&connection, "Owner");
        let folder = home.path().join("work");
        std::fs::create_dir(&folder).unwrap();
        let mut files = Files::default();
        assert!(files.link_folder(&data, owner, data.root()).is_err());
        let link = files.link_folder(&data, owner, &folder).unwrap();
        let source = Source {
            owner,
            link: Some(link.id),
        };
        let file = Files::default()
            .action(
                &data,
                &source,
                Action::Create {
                    folder: None,
                    name: "Report.sql".into(),
                    sql: "SELECT 1".into(),
                },
            )
            .unwrap()
            .file
            .unwrap();
        files.action(&data, &source, Action::List).unwrap();
        let old = home.path().join("original");
        std::fs::rename(&folder, &old).unwrap();
        std::fs::create_dir(&folder).unwrap();
        assert!(files.action(&data, &source, Action::Save(file)).is_err());
        files.unlink_folder(&data, &source).unwrap();
        assert_eq!(
            std::fs::read_to_string(old.join("Report.sql")).unwrap(),
            "SELECT 1"
        );
    }

    #[test]
    fn workspace_query_parent_cannot_be_a_symlink() {
        let home = tempfile::tempdir().unwrap();
        let data = DataDir::new(home.path(), Some(&home.path().join("profile"))).unwrap();
        let connection = layout::open(&data).unwrap();
        let owner = profile(&connection, "Owner");
        std::os::unix::fs::symlink(home.path(), data.root().join("queries")).unwrap();
        let result = Files::default().action(
            &data,
            &Source::local(owner),
            Action::Create {
                folder: None,
                name: "escaped".into(),
                sql: "SELECT 1".into(),
            },
        );
        assert!(result.is_err());
        assert!(!home.path().join(owner.to_string()).exists());
    }
}
