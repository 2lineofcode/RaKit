// Ported from RaKit `src-tauri/src/notes/files.rs` (3cab6227).
use super::{Folder, Item, Kind, Note, Workspace};
use std::{
    collections::{HashMap, HashSet},
    fs::File,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
mod io;
use io::*;

#[derive(Clone)]
struct Entry {
    path: PathBuf,
    identity: (u64, u64),
    kind: Kind,
}
struct Scan {
    seen: HashSet<i64>,
    count: usize,
    deadline: Instant,
    include_body: bool,
}
pub struct Vault {
    pub(super) path: PathBuf,
    entries: HashMap<i64, Entry>,
    next_id: i64,
    extension: &'static str,
    untitled: &'static str,
    root_identity: Option<(u64, u64)>,
    sql_base: Option<PathBuf>,
}
impl Vault {
    pub fn new(path: PathBuf) -> Self {
        Self::documents(path, "md", "Untitled note")
    }
    fn documents(path: PathBuf, extension: &'static str, untitled: &'static str) -> Self {
        Self {
            path,
            entries: HashMap::new(),
            next_id: 1,
            extension,
            untitled,
            root_identity: None,
            sql_base: None,
        }
    }
    pub(crate) fn sql(base: &Path, owner: i64) -> Self {
        Self {
            sql_base: Some(base.to_owned()),
            ..Self::documents(
                base.join("queries").join(owner.to_string()),
                "sql",
                "Untitled query",
            )
        }
    }
    pub(crate) fn linked_sql(path: PathBuf, identity: (u64, u64)) -> Self {
        Self {
            root_identity: Some(identity),
            ..Self::documents(path, "sql", "Untitled query")
        }
    }
    pub(crate) fn sql_exists(&self) -> Result<bool, String> {
        let Some(base) = &self.sql_base else {
            return Ok(true);
        };
        let base = root(base)?;
        let queries = Path::new("queries");
        if !exists(&base, queries)? {
            return Ok(false);
        }
        let queries = directory(&base, queries)?;
        exists(&queries, Path::new(self.path.file_name().ok_or(IO_ERROR)?))
    }
    fn open_root(&self) -> Result<File, String> {
        let dir = if let Some(base) = &self.sql_base {
            directory(
                &root(base)?,
                self.path.strip_prefix(base).map_err(|_| IO_ERROR)?,
            )?
        } else {
            root(&self.path)?
        };
        if let Some(identity) = self.root_identity {
            let meta = dir.metadata().map_err(|_| IO_ERROR)?;
            if (meta.dev(), meta.ino()) != identity {
                return Err("The linked query folder changed on disk. Link it again.".into());
            }
        }
        Ok(dir)
    }
    /// Creates the Notes folder on first use.
    pub fn initialize(&self) -> Result<(), String> {
        if self.root_identity.is_some() {
            return self.open_root().map(|_| ());
        }
        if let Some(base) = &self.sql_base {
            let base = root(base)?;
            let queries = Path::new("queries");
            if !exists(&base, queries)? {
                mkdir(&base, queries)?;
            }
            let queries = directory(&base, queries)?;
            let owner = Path::new(self.path.file_name().ok_or(IO_ERROR)?);
            if !exists(&queries, owner)? {
                mkdir(&queries, owner)?;
            }
            return directory(&queries, owner).map(|_| ());
        }
        let app = self.path.parent().ok_or(IO_ERROR)?;
        std::fs::create_dir_all(app).map_err(|_| IO_ERROR)?;
        let app = root(app)?;
        let name = self.path.file_name().ok_or(IO_ERROR)?;
        if !exists(&app, Path::new(name))? {
            mkdir(&app, Path::new(name))?;
        }
        self.open_root()?;
        Ok(())
    }
    fn entry(&self, id: i64, kind: Kind) -> Result<&Entry, String> {
        self.entries
            .get(&id)
            .filter(|e| e.kind == kind)
            .ok_or_else(|| "Note or folder not found. Reload notes.".into())
    }
    pub(crate) fn document_paths(&self) -> impl Iterator<Item = (i64, &[u8])> {
        self.entries.iter().filter_map(|(&id, entry)| {
            (entry.kind == Kind::Note).then_some((id, entry.path.as_os_str().as_encoded_bytes()))
        })
    }

    pub(crate) fn verified_document_path(&self, id: i64) -> Result<&[u8], String> {
        let entry = self.entry(id, Kind::Note)?;
        self.verified_parent(&self.open_root()?, entry)?;
        Ok(entry.path.as_os_str().as_encoded_bytes())
    }
    fn folder(&self, id: Option<i64>) -> Result<PathBuf, String> {
        id.map(|id| self.entry(id, Kind::Folder).map(|e| e.path.clone()))
            .unwrap_or_else(|| Ok(PathBuf::new()))
    }
    fn identify(
        &mut self,
        path: PathBuf,
        meta: &std::fs::Metadata,
        kind: Kind,
        seen: &mut HashSet<i64>,
    ) -> i64 {
        let identity = (meta.dev(), meta.ino());
        let id = self
            .entries
            .iter()
            .find(|(id, e)| !seen.contains(id) && e.identity == identity && e.kind == kind)
            .or_else(|| {
                self.entries.iter().find(|(id, e)| {
                    !seen.contains(id) && kind == Kind::Note && e.path == path && e.kind == kind
                })
            })
            .map(|(id, _)| *id)
            .unwrap_or_else(|| {
                let id = self.next_id;
                self.next_id += 1;
                id
            });
        self.entries.insert(
            id,
            Entry {
                path,
                identity,
                kind,
            },
        );
        seen.insert(id);
        id
    }
    fn walk(
        &mut self,
        dir: &File,
        path: &Path,
        parent_id: Option<i64>,
        workspace: &mut Workspace,
        scan: &mut Scan,
    ) -> Result<(), String> {
        if path.components().count() > 32 || Instant::now() > scan.deadline {
            return Err("The Notes folder is too large to scan.".into());
        }
        for name in super::import::names(dir)? {
            scan.count += 1;
            if scan.count > 10000 || Instant::now() > scan.deadline {
                return Err("The Notes folder is too large to scan.".into());
            }
            let mode = mode(dir, Path::new(&name))?;
            let document = Path::new(&name)
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case(self.extension));
            if mode != libc::S_IFDIR && (mode != libc::S_IFREG || !document) {
                continue;
            }
            let file = open(dir, Path::new(&name), libc::O_RDONLY)?;
            let meta = file.metadata().map_err(|_| IO_ERROR)?;
            let relative = path.join(&name);
            if meta.is_dir() {
                if workspace.folders.len() >= 100 {
                    return Err("You can save up to 100 folders.".into());
                }
                let name = name.to_str().ok_or("Unsupported Notes filename.")?;
                super::validate_folder(name)?;
                let id = self.identify(relative.clone(), &meta, Kind::Folder, &mut scan.seen);
                workspace.folders.push(Folder {
                    id,
                    parent_id,
                    name: name.into(),
                });
                self.walk(&file, &relative, Some(id), workspace, scan)?;
            } else if meta.is_file() && document {
                if workspace.notes.len() >= 200 {
                    return Err("You can save up to 200 notes.".into());
                }
                let title = relative
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .ok_or("Unsupported Notes filename.")?
                    .to_string();
                let (body, revision, meta) = if scan.include_body {
                    read(dir, Path::new(&name))?
                } else {
                    validate_document_metadata(&meta)?;
                    (String::new(), String::new(), meta)
                };
                let id = self.identify(relative, &meta, Kind::Note, &mut scan.seen);
                workspace.notes.push(Note {
                    id,
                    title,
                    body,
                    revision,
                    folder_id: parent_id,
                    updated_at: meta.mtime().saturating_mul(1000) + meta.mtime_nsec() / 1000000,
                });
            }
        }
        Ok(())
    }
    pub fn workspace(&mut self) -> Result<Workspace, String> {
        self.scan_workspace(true)
    }
    pub fn tray_folders(&mut self) -> Result<Vec<(Option<String>, usize)>, String> {
        let workspace = self.scan_workspace(false)?;
        let mut counts = HashMap::<Option<i64>, usize>::new();
        for note in workspace.notes {
            *counts.entry(note.folder_id).or_default() += 1;
        }
        let mut rows = Vec::new();
        if let Some(count) = counts.get(&None) {
            rows.push((None, *count));
        }
        rows.extend(workspace.folders.into_iter().map(|folder| {
            (
                Some(folder.name),
                counts.get(&Some(folder.id)).copied().unwrap_or(0),
            )
        }));
        Ok(rows)
    }
    fn scan_workspace(&mut self, include_body: bool) -> Result<Workspace, String> {
        let dir = self.open_root()?;
        let revision = if include_body {
            format!("{:016x}", self.fingerprint()?)
        } else {
            String::new()
        };
        let mut scan = Scan {
            seen: HashSet::new(),
            count: 0,
            deadline: Instant::now() + Duration::from_secs(10),
            include_body,
        };
        let mut workspace = Workspace {
            revision,
            notes: vec![],
            folders: vec![],
        };
        self.walk(&dir, Path::new(""), None, &mut workspace, &mut scan)?;
        self.entries.retain(|id, _| scan.seen.contains(id));
        workspace
            .notes
            .sort_by_key(|n| std::cmp::Reverse((n.updated_at, n.id)));
        Ok(workspace)
    }
    fn fingerprint(&self) -> Result<u64, String> {
        use std::hash::{Hash, Hasher};
        fn walk(
            dir: &File,
            extension: &str,
            depth: usize,
            count: &mut usize,
            hash: &mut std::collections::hash_map::DefaultHasher,
            deadline: Instant,
        ) -> Result<(), String> {
            if depth > 32 || Instant::now() > deadline {
                return Err("The Notes folder is too large to scan.".into());
            }
            for name in super::import::names(dir)? {
                *count += 1;
                if *count > 10000 || Instant::now() > deadline {
                    return Err("The Notes folder is too large to scan.".into());
                }
                let mode = mode(dir, Path::new(&name))?;
                if mode != libc::S_IFDIR
                    && (mode != libc::S_IFREG
                        || !Path::new(&name)
                            .extension()
                            .is_some_and(|e| e.eq_ignore_ascii_case(extension)))
                {
                    continue;
                }
                let file = open(dir, Path::new(&name), libc::O_RDONLY)?;
                let meta = file.metadata().map_err(|_| IO_ERROR)?;
                (
                    depth,
                    &name,
                    meta.dev(),
                    meta.ino(),
                    meta.len(),
                    meta.mtime(),
                    meta.mtime_nsec(),
                )
                    .hash(hash);
                if meta.is_dir() {
                    walk(&file, extension, depth + 1, count, hash, deadline)?;
                }
            }
            Ok(())
        }
        let mut hash = std::collections::hash_map::DefaultHasher::new();
        walk(
            &self.open_root()?,
            self.extension,
            0,
            &mut 0,
            &mut hash,
            Instant::now() + Duration::from_secs(10),
        )?;
        Ok(hash.finish())
    }
    pub fn refresh(&mut self, revision: Option<&str>) -> Result<Option<Workspace>, String> {
        if revision == Some(format!("{:016x}", self.fingerprint()?).as_str()) {
            Ok(None)
        } else {
            self.workspace().map(Some)
        }
    }
    fn verified_parent(&self, root: &File, entry: &Entry) -> Result<(File, PathBuf), String> {
        let (dir, name) = parent(root, &entry.path)?;
        let meta = open(&dir, &name, libc::O_RDONLY)?
            .metadata()
            .map_err(|_| IO_ERROR)?;
        if (meta.dev(), meta.ino()) != entry.identity {
            return Err(CONFLICT.into());
        }
        Ok((dir, name))
    }
    pub fn create(&mut self, folder_id: Option<i64>) -> Result<Note, String> {
        self.create_document(folder_id, None, "")
            .map(|(note, _)| note)
    }
    pub fn create_document(
        &mut self,
        folder_id: Option<i64>,
        title: Option<&str>,
        body: &str,
    ) -> Result<(Note, Workspace), String> {
        if self.workspace()?.notes.len() >= 200 {
            return Err("You can save up to 200 notes.".into());
        }
        let root = self.open_root()?;
        let path = self.folder(folder_id)?;
        let dir = directory(&root, &path)?;
        let name = match title {
            Some(title) => {
                let name = filename(title, self.extension)?;
                if exists(&dir, Path::new(&name))? {
                    return Err("A query file with this name already exists.".into());
                }
                name
            }
            None => unique(&dir, self.untitled, Some(self.extension))?,
        };
        create(&dir, Path::new(&name), body)?;
        let workspace = self.workspace()?;
        let id = self
            .entries
            .iter()
            .find(|(_, e)| e.path == path.join(&name))
            .map(|(id, _)| *id)
            .ok_or(IO_ERROR)?;
        let note = workspace
            .notes
            .iter()
            .find(|n| n.id == id)
            .cloned()
            .ok_or(IO_ERROR)?;
        Ok((note, workspace))
    }
    pub fn save(&mut self, note: &Note) -> Result<Note, String> {
        super::validate(note)?;
        let entry = self.entry(note.id, Kind::Note)?.clone();
        let root = self.open_root()?;
        let (dir, name) = self.verified_parent(&root, &entry)?;
        if read(&dir, &name)?.1 != note.revision {
            return Err(CONFLICT.into());
        }
        let title = if note.title.is_empty() {
            self.untitled
        } else {
            &note.title
        };
        let target = if entry.path.file_stem().and_then(|n| n.to_str()) == Some(title) {
            name.clone()
        } else {
            PathBuf::from(filename(title, self.extension)?)
        };
        // Preserve content if a rename fails, including case-insensitive filename collisions.
        if target != name {
            rename(&dir, &name, &dir, &target, true)?;
        }
        if let Err(error) = write(&dir, &target, &note.body, &note.revision) {
            if target != name && rename(&dir, &target, &dir, &name, true).is_err() {
                return Err("Notes rollback failed. Reload notes to inspect the files.".into());
            }
            return Err(error);
        }
        let (body, revision, meta) = read(&dir, &target)?;
        self.entries.insert(
            note.id,
            Entry {
                path: entry.path.with_file_name(&target),
                identity: (meta.dev(), meta.ino()),
                kind: Kind::Note,
            },
        );
        Ok(Note {
            id: note.id,
            title: title.into(),
            body,
            revision,
            updated_at: meta.mtime() * 1000 + meta.mtime_nsec() / 1000000,
            folder_id: self
                .entries
                .iter()
                .find(|(_, e)| {
                    e.kind == Kind::Folder && Some(e.path.as_path()) == entry.path.parent()
                })
                .map(|(id, _)| *id),
        })
    }
    pub(crate) fn rename_document(
        &mut self,
        id: i64,
        title: &str,
        revision: &str,
        commit: impl FnOnce(&[(PathBuf, PathBuf)]) -> Result<(), String>,
    ) -> Result<Note, String> {
        if title.is_empty() || revision.len() != 16 {
            return Err("Invalid file name or revision.".into());
        }
        let source = self.entry(id, Kind::Note)?.clone();
        let root = self.open_root()?;
        let (dir, name) = self.verified_parent(&root, &source)?;
        let (body, current_revision, meta) = read(&dir, &name)?;
        if current_revision != revision {
            return Err(CONFLICT.into());
        }
        let target = source.path.with_file_name(filename(title, self.extension)?);
        if source.path != target {
            self.move_paths(&root, &[(source.path.clone(), target)], commit)?;
        }
        Ok(Note {
            id,
            title: title.into(),
            body,
            revision: current_revision,
            updated_at: meta.mtime() * 1000 + meta.mtime_nsec() / 1000000,
            folder_id: self.entries.iter().find_map(|(&id, entry)| {
                (entry.kind == Kind::Folder && Some(entry.path.as_path()) == source.path.parent())
                    .then_some(id)
            }),
        })
    }

    pub(crate) fn save_document_body(&mut self, note: &Note) -> Result<Note, String> {
        let mut note = note.clone();
        note.title = self
            .entry(note.id, Kind::Note)?
            .path
            .file_stem()
            .and_then(|name| name.to_str())
            .ok_or(IO_ERROR)?
            .into();
        self.save(&note)
    }

    pub fn folder_save(
        &mut self,
        id: Option<i64>,
        name: &str,
        parent_id: Option<i64>,
    ) -> Result<Folder, String> {
        self.folder_save_with(id, name, parent_id, |_| Ok(()))
    }
    pub(crate) fn folder_save_with(
        &mut self,
        id: Option<i64>,
        name: &str,
        parent_id: Option<i64>,
        commit: impl FnOnce(&[(PathBuf, PathBuf)]) -> Result<(), String>,
    ) -> Result<Folder, String> {
        super::validate_folder(name)?;
        if name.starts_with('.') || name.trim() != name || name.contains(':') || name.len() > 255 {
            return Err(
                "Use a visible folder name without colons or leading/trailing spaces.".into(),
            );
        }
        let count = if id.is_none() {
            self.workspace()?.folders.len()
        } else {
            0
        };
        let destination = self.folder(parent_id)?.join(name);
        if destination.components().count() > 32 {
            return Err("The Notes folder is too large to scan.".into());
        }
        let root = self.open_root()?;
        if let Some(id) = id {
            let source = self.entry(id, Kind::Folder)?.path.clone();
            if source != destination {
                self.move_paths(&root, &[(source, destination)], commit)?;
            }
        } else {
            if count >= 100 {
                return Err("You can save up to 100 folders.".into());
            }
            let (dir, name) = parent(&root, &destination)?;
            mkdir(&dir, &name)?;
        }
        self.workspace()?
            .folders
            .into_iter()
            .find(|f| f.parent_id == parent_id && f.name == name)
            .ok_or_else(|| IO_ERROR.into())
    }
    fn selected(&self, items: &[Item]) -> Result<Vec<PathBuf>, String> {
        if items.is_empty()
            || items.len() > 300
            || items.iter().collect::<HashSet<_>>().len() != items.len()
        {
            return Err("Invalid Notes selection.".into());
        }
        let paths = items
            .iter()
            .map(|i| self.entry(i.id, i.kind).map(|e| e.path.clone()))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(paths
            .iter()
            .filter(|path| {
                !paths
                    .iter()
                    .any(|ancestor| ancestor != *path && path.starts_with(ancestor))
            })
            .cloned()
            .collect())
    }
    fn move_paths(
        &mut self,
        root: &File,
        moves: &[(PathBuf, PathBuf)],
        commit: impl FnOnce(&[(PathBuf, PathBuf)]) -> Result<(), String>,
    ) -> Result<(), String> {
        let mut targets = HashSet::new();
        for (source, target) in moves {
            if target.starts_with(source) || target.components().count() > 33 {
                return Err("A folder cannot contain itself.".into());
            }
            if self.entries.values().any(|entry| {
                entry.path.strip_prefix(source).is_ok_and(|rest| {
                    target.join(rest).components().count()
                        > if entry.kind == Kind::Folder { 32 } else { 33 }
                })
            }) {
                return Err("The Notes folder is too large to scan.".into());
            }
            if !targets.insert(target) {
                return Err("A file or folder with this name already exists here.".into());
            }
            let (dir, name) = parent(root, target)?;
            let (from, source_name) = parent(root, source)?;
            if exists(&dir, &name)? && !same_entry(&from, &source_name, &dir, &name) {
                return Err("A file or folder with this name already exists here.".into());
            }
            if let Some(entry) = self.entries.values().find(|e| &e.path == source) {
                self.verified_parent(root, entry)?;
            }
        }
        let rename_path = |source: &Path, target: &Path| {
            let (from, source_name) = parent(root, source)?;
            let (to, target_name) = parent(root, target)?;
            rename(&from, &source_name, &to, &target_name, true)
        };
        let mut done = 0;
        let result = (|| {
            for (source, target) in moves {
                rename_path(source, target)?;
                done += 1;
            }
            commit(moves)
        })();
        if let Err(error) = result {
            let mut rollback_failed = false;
            for (source, target) in moves[..done].iter().rev() {
                rollback_failed |= rename_path(target, source).is_err();
            }
            if rollback_failed {
                return Err(
                    "File rollback failed. Reload to inspect the files before retrying.".into(),
                );
            }
            return Err(error);
        }
        for entry in self.entries.values_mut() {
            for (source, target) in moves {
                if let Ok(rest) = entry.path.strip_prefix(source) {
                    entry.path = if rest.as_os_str().is_empty() {
                        target.clone()
                    } else {
                        target.join(rest)
                    };
                    break;
                }
            }
        }
        Ok(())
    }
    pub fn move_items(
        &mut self,
        items: &[Item],
        folder_id: Option<i64>,
    ) -> Result<Workspace, String> {
        self.move_items_with(items, folder_id, |_| Ok(()))
    }
    pub(crate) fn move_items_with(
        &mut self,
        items: &[Item],
        folder_id: Option<i64>,
        commit: impl FnOnce(&[(PathBuf, PathBuf)]) -> Result<(), String>,
    ) -> Result<Workspace, String> {
        // Do not rescan before validating IDs: external replacements must not inherit stale ownership.
        let destination = self.folder(folder_id)?;
        let moves = self
            .selected(items)?
            .into_iter()
            .filter(|p| p.parent() != Some(destination.as_path()))
            .map(|source| {
                let target = destination.join(source.file_name().unwrap());
                (source, target)
            })
            .collect::<Vec<_>>();
        self.move_paths(&self.open_root()?, &moves, commit)?;
        self.workspace()
    }
    pub fn delete(&mut self, items: &[Item]) -> Result<Workspace, String> {
        self.delete_with(items, |_| Ok(()))
    }
    pub(crate) fn delete_with(
        &mut self,
        items: &[Item],
        commit: impl FnOnce(&[(PathBuf, PathBuf)]) -> Result<(), String>,
    ) -> Result<Workspace, String> {
        let selected = self.selected(items)?;
        let root = self.open_root()?;
        if !exists(&root, Path::new(".trash"))? {
            mkdir(&root, Path::new(".trash"))?;
        }
        let trash = directory(&root, Path::new(".trash"))?;
        let batch = uuid::Uuid::new_v4().to_string();
        mkdir(&trash, Path::new(&batch))?;
        let destination = PathBuf::from(".trash").join(batch);
        let batch_dir = directory(&root, &destination)?;
        let mut moves = Vec::new();
        for (index, source) in selected.into_iter().enumerate() {
            mkdir(&batch_dir, Path::new(&index.to_string()))?;
            let target = destination
                .join(index.to_string())
                .join(source.file_name().ok_or(IO_ERROR)?);
            moves.push((source, target));
        }
        self.move_paths(&root, &moves, commit)?;
        self.workspace()
    }
    pub fn check_import(&mut self, data: &super::Data) -> Result<(), String> {
        let workspace = self.workspace()?;
        if data.notes.is_empty() {
            return Err("No Markdown files to import.".into());
        }
        if workspace.notes.len() + data.notes.len() > 200 {
            return Err("You can save up to 200 notes.".into());
        }
        if data.folders.is_empty() || workspace.folders.len() + data.folders.len() > 100 {
            return Err("You can save up to 100 folders.".into());
        }
        let mut depths = Vec::with_capacity(data.folders.len());
        for (index, folder) in data.folders.iter().enumerate() {
            super::validate_folder(&folder.name)?;
            if folder.name.starts_with('.')
                || folder.name.contains(':')
                || folder.name.len() > 255
                || (index == 0 && folder.parent.is_some())
                || (index > 0 && !folder.parent.is_some_and(|p| p < index))
            {
                return Err("Invalid Notes import.".into());
            }
            let depth = folder.parent.map_or(1, |parent| depths[parent] + 1);
            if depth > 32 {
                return Err("The Notes folder is too large to scan.".into());
            }
            depths.push(depth);
        }
        for note in &data.notes {
            filename(&note.title, "md")?;
            if note.folder >= data.folders.len() {
                return Err("Invalid Notes import.".into());
            }
        }
        Ok(())
    }
    pub fn import(&mut self, data: &super::Data) -> Result<Workspace, String> {
        self.check_import(data)?;
        let root = self.open_root()?;
        let target = unique(&root, &data.folders[0].name, None)?;
        let staging = format!(".rakit-import-{}", uuid::Uuid::new_v4());
        mkdir(&root, Path::new(&staging))?;
        // The hidden staging tree remains recoverable on I/O failure; only a complete tree is published.
        let stage = directory(&root, Path::new(&staging))?;
        let mut paths = vec![PathBuf::new()];
        for folder in data.folders.iter().skip(1) {
            let path = paths[folder.parent.ok_or("Invalid Notes import.")?].join(&folder.name);
            let (dir, name) = parent(&stage, &path)?;
            mkdir(&dir, &name)?;
            paths.push(path);
        }
        for note in &data.notes {
            let dir = directory(&stage, &paths[note.folder])?;
            let name = unique(&dir, &note.title, Some("md"))?;
            create(&dir, Path::new(&name), &note.body)?;
        }
        Vault::new(self.path.join(&staging)).workspace()?;
        rename(&root, Path::new(&staging), &root, Path::new(&target), true)?;
        self.workspace()
    }
}
#[cfg(test)]
mod tests;
