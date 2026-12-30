//! The note tree and the pop-up menus, ported from RaKit's `NotesExplorer.tsx`
//! and `editorMenu.ts` (3cab6227).

mod menu;
mod navigation;
mod sidebar;

use super::document::Action;
use super::{Dialog, Expanded, NotesView, SIDEBAR, SIDEBAR_MAX};
use crate::icons::{icon, icon_button};
use crate::prefs::ui_text;
use crate::ui::{HandleLine, resize_handle};
use crate::ui::{list_row, text_field};
use gpui::{prelude::*, *};
use rakit_core::{
    i18n::{t, tf},
    notes::{Folder, Item, Kind, Note},
    theme::Theme,
};
use std::{cell::Cell, collections::HashSet, rc::Rc, time::Duration};

pub(super) struct State {
    pub expanded: Expanded,
    selection: Vec<Item>,
    anchor: Option<Item>,
    /// The row the keyboard is on.
    focused: Option<Item>,
    /// Where that row was last drawn, for the keyboard's context menu.
    focused_at: Rc<Cell<Point<Pixels>>>,
    scroll: ScrollHandle,
    drag_scroll: Option<Task<()>>,
    drag_step: Pixels,
    pub menu: Option<(Point<Pixels>, Menu)>,
    pub(super) focus: FocusHandle,
}

/// Context menu groups shared by the editor and explorer.
pub(super) enum Menu {
    Items(Vec<Item>, Option<i64>),
    MoveTo(Vec<Item>),
    Editor,
    Format,
    Paragraph,
    Insert,
}

impl State {
    pub fn new(cx: &mut Context<NotesView>) -> Self {
        Self {
            expanded: Expanded::new(),
            selection: Vec::new(),
            anchor: None,
            focused: None,
            focused_at: Rc::default(),
            scroll: ScrollHandle::new(),
            drag_scroll: None,
            drag_step: px(0.),
            menu: None,
            focus: cx.focus_handle().tab_stop(true),
        }
    }

    /// Drop vanished items and open the parents of new folders.
    pub fn reconcile(&mut self, notes: &[Note], folders: &[Folder], previous: &[Folder]) {
        self.selection.retain(|item| match item.kind {
            Kind::Note => notes.iter().any(|note| note.id == item.id),
            Kind::Folder => folders.iter().any(|folder| folder.id == item.id),
        });
        if previous.is_empty() {
            return;
        }
        for folder in folders {
            if !previous.iter().any(|old| old.id == folder.id)
                && let Some(parent) = folder.parent_id
            {
                self.expanded.insert(parent);
            }
        }
    }

    pub fn select_note(&mut self, id: i64, notes: &[Note], folders: &[Folder]) {
        let item = Item {
            kind: Kind::Note,
            id,
        };
        self.selection = vec![item];
        self.focused = Some(item);
        self.anchor = Some(item);
        let mut parent = notes
            .iter()
            .find(|note| note.id == id)
            .and_then(|note| note.folder_id);
        while let Some(id) = parent {
            self.expanded.insert(id);
            parent = folders
                .iter()
                .find(|folder| folder.id == id)
                .and_then(|folder| folder.parent_id);
        }
    }
}

pub(super) fn folder_path(mut id: Option<i64>, folders: &[Folder]) -> Vec<String> {
    let mut names = Vec::new();
    let mut seen = HashSet::new();
    while let Some(current) = id
        && seen.insert(current)
        && let Some(folder) = folders.iter().find(|folder| folder.id == current)
    {
        names.insert(0, folder.name.clone());
        id = folder.parent_id;
    }
    names
}

pub(super) fn item_name(item: Item, notes: &[Note], folders: &[Folder]) -> Option<String> {
    match item.kind {
        Kind::Folder => folders
            .iter()
            .find(|folder| folder.id == item.id)
            .map(|folder| folder.name.clone()),
        Kind::Note => notes.iter().find(|note| note.id == item.id).map(|note| {
            if note.title.trim().is_empty() {
                t("Untitled note").to_owned()
            } else {
                note.title.clone()
            }
        }),
    }
}

#[derive(Clone)]
struct Row {
    item: Item,
    name: String,
    parent: Option<i64>,
    depth: usize,
}

fn rows(notes: &[Note], folders: &[Folder], expanded: &Expanded, query: &str) -> Vec<Row> {
    let needle = query.trim().to_lowercase();
    let note_row = |note: &Note, depth| Row {
        item: Item {
            kind: Kind::Note,
            id: note.id,
        },
        name: note.title.clone(),
        parent: note.folder_id,
        depth,
    };
    let folder_row = |folder: &Folder, depth| Row {
        item: Item {
            kind: Kind::Folder,
            id: folder.id,
        },
        name: folder.name.clone(),
        parent: folder.parent_id,
        depth,
    };
    if !needle.is_empty() {
        let mut matching: Vec<&Note> = notes
            .iter()
            .filter(|note| {
                format!("{}\n{}", note.title, note.body)
                    .to_lowercase()
                    .contains(&needle)
            })
            .collect();
        matching.sort_by_key(|note| std::cmp::Reverse((note.updated_at, note.id)));
        return folders
            .iter()
            .filter(|folder| folder.name.to_lowercase().contains(&needle))
            .map(|folder| folder_row(folder, 0))
            .chain(matching.into_iter().map(|note| note_row(note, 0)))
            .collect();
    }
    let mut result = Vec::new();
    let mut pending = vec![(None::<i64>, 0usize, None::<Row>)];
    // Depth first: a folder's subfolders, then its notes.
    while let Some((parent, depth, row)) = pending.pop() {
        if let Some(row) = row {
            let open = row.item.kind == Kind::Folder && expanded.contains(&row.item.id);
            let (id, next) = (row.item.id, row.depth + 1);
            result.push(row);
            if open {
                pending.push((Some(id), next, None));
            }
            continue;
        }
        let mut children: Vec<&Folder> = folders
            .iter()
            .filter(|folder| folder.parent_id == parent)
            .collect();
        children.sort_by_key(|folder| (folder.name.to_lowercase(), folder.id));
        let mut files: Vec<&Note> = notes
            .iter()
            .filter(|note| note.folder_id == parent)
            .collect();
        files.sort_by_key(|note| (note.title.to_lowercase(), note.id));
        let entries: Vec<Row> = children
            .into_iter()
            .map(|folder| folder_row(folder, depth))
            .chain(files.into_iter().map(|note| note_row(note, depth)))
            .collect();
        pending.extend(
            entries
                .into_iter()
                .rev()
                .map(|row| (parent, depth, Some(row))),
        );
    }
    result
}

fn can_move(items: &[Item], target: Option<i64>, folders: &[Folder]) -> bool {
    let moving: HashSet<i64> = items
        .iter()
        .filter(|item| item.kind == Kind::Folder)
        .map(|item| item.id)
        .collect();
    let mut seen = HashSet::new();
    let mut parent = target;
    while let Some(id) = parent {
        if moving.contains(&id) || !seen.insert(id) {
            return false;
        }
        let Some(folder) = folders.iter().find(|folder| folder.id == id) else {
            return false;
        };
        parent = folder.parent_id;
    }
    !items.is_empty()
}

/// The rows being dragged, drawn next to the pointer.
#[derive(Clone)]
struct Dragged(Vec<Item>);

struct Ghost(SharedString, Theme);

impl Render for Ghost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(px(8.))
            .py(px(3.))
            .rounded(px(4.))
            .bg(rgb(self.1.raised))
            .text_color(rgb(self.1.text))
            .child(self.0.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::{Folder, Item, Kind, Note, can_move, rows};

    #[test]
    fn tree_lists_subfolders_before_notes_and_refuses_cycles() {
        let folder = |id, parent_id, name: &str| Folder {
            id,
            parent_id,
            name: name.into(),
        };
        let note = |id, folder_id, title: &str| Note {
            id,
            folder_id,
            title: title.into(),
            body: "needle".into(),
            updated_at: id,
            revision: String::new(),
        };
        let folders = [folder(1, None, "b"), folder(2, Some(1), "a")];
        let notes = [note(3, None, "root"), note(4, Some(1), "inside")];
        let names = |expanded: &[i64], query| {
            rows(&notes, &folders, &expanded.iter().copied().collect(), query)
                .into_iter()
                .map(|row| row.name)
                .collect::<Vec<_>>()
        };
        assert_eq!(names(&[], ""), ["b", "root"]);
        assert_eq!(names(&[1], ""), ["b", "a", "inside", "root"]);
        assert_eq!(names(&[], "needle"), ["inside", "root"]);
        let moving = [Item {
            kind: Kind::Folder,
            id: 1,
        }];
        assert!(!can_move(&moving, Some(2), &folders));
        assert!(can_move(&moving, None, &folders));
    }
}
