// Ported from RaKit `src-tauri/src/notes/model.rs` (3cab6227).

#[derive(Clone, Debug)]
pub struct Folder {
    pub id: i64,
    pub parent_id: Option<i64>,
    pub name: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Note,
    Folder,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Item {
    pub kind: Kind,
    pub id: i64,
}

#[derive(Clone, Debug)]
pub struct Workspace {
    pub revision: String,
    pub notes: Vec<Note>,
    pub folders: Vec<Folder>,
}

#[derive(Clone, Debug)]
pub struct Note {
    pub id: i64,
    pub title: String,
    pub body: String,
    pub updated_at: i64,
    pub folder_id: Option<i64>,
    pub revision: String,
}

#[derive(Clone, Debug)]
pub struct Skipped {
    pub name: String,
    pub reason: &'static str,
}
