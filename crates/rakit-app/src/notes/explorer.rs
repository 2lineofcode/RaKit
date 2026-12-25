//! The note tree and the pop-up menus, ported from RaKit's `NotesExplorer.tsx`
//! and `editorMenu.ts` (3cab6227).

use super::document::Action;
use super::{Dialog, Expanded, NotesView, SIDEBAR, SIDEBAR_MAX};
use crate::icons::{icon, icon_button};
use crate::motion::Motion;
use crate::prefs::ui_text;
use gpui::{prelude::*, *};
use gpui_kit::component::input::Input;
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

/// The open pop-up; submenus replace its content.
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

impl NotesView {
    fn rows(&self, cx: &App) -> Vec<Row> {
        rows(
            &self.notes,
            &self.folders,
            &self.explorer.expanded,
            &self.search.read(cx).value(),
        )
    }

    fn toggle_folder(&mut self, id: i64, cx: &mut Context<Self>) {
        if !self.explorer.expanded.remove(&id) {
            self.explorer.expanded.insert(id);
        }
        cx.notify();
    }

    fn choose(
        &mut self,
        item: Item,
        command: bool,
        shift: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let rows = self.rows(cx);
        let index = |item: Item| rows.iter().position(|row| row.item == item);
        let range = shift
            .then(|| self.explorer.anchor.and_then(index).zip(index(item)))
            .flatten();
        if let Some((from, to)) = range {
            let picked = rows[from.min(to)..=from.max(to)].iter().map(|row| row.item);
            if command {
                for item in picked {
                    if !self.explorer.selection.contains(&item) {
                        self.explorer.selection.push(item);
                    }
                }
            } else {
                self.explorer.selection = picked.collect();
            }
        } else if command {
            if let Some(at) = self
                .explorer
                .selection
                .iter()
                .position(|other| *other == item)
            {
                self.explorer.selection.remove(at);
            } else {
                self.explorer.selection.push(item);
            }
            self.explorer.anchor = Some(item);
        } else {
            self.explorer.selection = vec![item];
            self.explorer.anchor = Some(item);
            if item.kind == Kind::Note {
                self.open(Some(item.id), window, cx);
                self.explorer.anchor = Some(item);
            }
        }
        self.explorer.focused = Some(item);
        window.focus(&self.explorer.focus, cx);
        cx.notify();
    }

    pub(super) fn sync_tree_focus(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let rows = self.rows(cx);
        if let Some(item) = self.sync_tree_selection(&rows)
            && !self.explorer.selection.contains(&item)
        {
            self.explorer.selection = vec![item];
            self.explorer.anchor = Some(item);
        }
        cx.notify();
    }

    fn sync_tree_selection(&mut self, rows: &[Row]) -> Option<Item> {
        let state = &mut self.explorer;
        let visible = |item: &Item| rows.iter().any(|row| row.item == *item);
        let focused = state
            .focused
            .filter(visible)
            .or_else(|| rows.first().map(|row| row.item));
        if state.focused != focused {
            state.selection = focused.into_iter().collect();
            state.anchor = focused;
        }
        state.focused = focused;
        state.selection.retain(visible);
        focused
    }

    fn tree_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy() || self.dialog.is_some() {
            return;
        }
        let key = &event.keystroke;
        let rows = self.rows(cx);
        let current = self.sync_tree_selection(&rows);
        let index = current.and_then(|item| rows.iter().position(|row| row.item == item));
        let row = index.map(|index| rows[index].clone());
        let go = |view: &mut Self, at: usize, window: &mut Window, cx: &mut Context<Self>| {
            let at = at.min(rows.len().saturating_sub(1));
            if let Some(row) = rows.get(at) {
                view.explorer.scroll.scroll_to_item(at);
                view.choose(row.item, false, key.modifiers.shift, window, cx);
            }
        };
        let menu_key = key.key == "menu" || key.key == "f10" && key.modifiers.shift;
        match key.key.as_str() {
            _ if menu_key => {
                let Some(row) = row else { return };
                if !self.explorer.selection.contains(&row.item) {
                    self.explorer.selection = vec![row.item];
                }
                let parent = if row.item.kind == Kind::Folder {
                    Some(row.item.id)
                } else {
                    row.parent
                };
                self.explorer.menu = Some((
                    self.explorer.focused_at.get(),
                    Menu::Items(self.explorer.selection.clone(), parent),
                ));
            }
            "escape" => {
                if self.explorer.menu.take().is_none() {
                    cx.stop_active_drag(window);
                    self.explorer.selection = current.into_iter().collect();
                }
            }
            "space" => {
                let Some(row) = row else { return };
                self.choose(
                    row.item,
                    key.modifiers.platform,
                    key.modifiers.shift,
                    window,
                    cx,
                );
            }
            "a" if key.modifiers.platform => {
                self.explorer.selection = rows.iter().map(|row| row.item).collect();
            }
            "down" => go(self, index.map_or(0, |index| index + 1), window, cx),
            "up" => go(self, index.unwrap_or(0).saturating_sub(1), window, cx),
            "home" => go(self, 0, window, cx),
            "end" => go(self, rows.len(), window, cx),
            "right" | "left" => {
                let Some(row) = row else { return };
                let open = self.explorer.expanded.contains(&row.item.id);
                let folder = row.item.kind == Kind::Folder;
                if key.key == "right" {
                    if folder && !open {
                        self.toggle_folder(row.item.id, cx);
                    } else if folder
                        && let Some(at) = index.map(|index| index + 1)
                        && rows.get(at).is_some_and(|child| child.depth > row.depth)
                    {
                        go(self, at, window, cx);
                    }
                } else if folder && open {
                    self.toggle_folder(row.item.id, cx);
                } else if let Some(at) = row.parent.and_then(|parent| {
                    rows.iter().position(|other| {
                        other.item.kind == Kind::Folder && other.item.id == parent
                    })
                }) {
                    go(self, at, window, cx);
                }
            }
            "enter" => {
                let Some(row) = row else { return };
                if row.item.kind == Kind::Folder {
                    self.toggle_folder(row.item.id, cx);
                } else {
                    self.open(Some(row.item.id), window, cx);
                }
            }
            "f2" if self.explorer.selection.len() == 1 => {
                self.name_dialog(self.explorer.selection.first().copied(), None, window, cx)
            }
            // As in RaKit, Command+Delete moves to the trash without asking.
            "backspace" | "delete"
                if key.modifiers.platform
                    && !key.modifiers.control
                    && !key.modifiers.alt
                    && !key.modifiers.shift
                    && !event.is_held =>
            {
                if !self.explorer.selection.is_empty() {
                    let items = self.explorer.selection.clone();
                    self.delete(items, window, cx);
                }
            }
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn scroll_drag(
        &mut self,
        event: &DragMoveEvent<Dragged>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pointer = event.event.position;
        let bounds = event.bounds;
        self.explorer.drag_step = if !bounds.contains(&pointer) {
            px(0.)
        } else if pointer.y < bounds.top() + px(24.) {
            px(10.)
        } else if pointer.y > bounds.bottom() - px(24.) {
            px(-10.)
        } else {
            px(0.)
        };
        if self.explorer.drag_step == px(0.) {
            self.explorer.drag_scroll = None;
        } else if self.explorer.drag_scroll.is_none() {
            self.explorer.drag_scroll = Some(cx.spawn_in(window, async move |view, cx| {
                loop {
                    cx.background_executor()
                        .timer(Duration::from_millis(16))
                        .await;
                    let keep_scrolling = view.update_in(cx, |view, window, cx| {
                        if !cx.has_active_drag()
                            || !window.is_window_active()
                            || !view.visible
                            || !view.sidebar
                            || view.busy()
                            || !view.search.read(cx).value().trim().is_empty()
                        {
                            view.explorer.drag_scroll = None;
                            return false;
                        }
                        let scroll = &view.explorer.scroll;
                        let mut offset = scroll.offset();
                        let next = (offset.y + view.explorer.drag_step)
                            .clamp(-scroll.max_offset().y, px(0.));
                        if next != offset.y {
                            offset.y = next;
                            scroll.set_offset(offset);
                            cx.notify();
                        }
                        true
                    });
                    if !matches!(keep_scrolling, Ok(true)) {
                        break;
                    }
                }
            }));
        }
    }

    pub(super) fn sidebar(
        &mut self,
        width: f32,
        theme: Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let rows = self.rows(cx);
        let searching = !self.search.read(cx).value().trim().is_empty();
        let target = match self.explorer.selection.as_slice() {
            [item] if item.kind == Kind::Folder => Some(item.id),
            [item] => self
                .notes
                .iter()
                .find(|note| note.id == item.id)
                .and_then(|note| note.folder_id),
            _ => None,
        };
        let writable = self.loaded && self.writable && !self.busy();
        let new_note = self.tooltip("New note", "notes:new");
        let heading = div()
            .id("notes-heading")
            .flex()
            .items_center()
            .gap(px(2.))
            .h(px(36.))
            .px(px(8.))
            .child(div().flex_1().font_weight(FontWeight::BOLD).child(format!(
                "{}  {}",
                t("Notes"),
                self.notes.len()
            )))
            .child(
                icon_button("notes-import", "cloud-download", t("Import folder"), theme)
                    .on_click(cx.listener(|view, _, window, cx| view.import_folder(window, cx))),
            )
            .child(
                icon_button("notes-add", "plus", new_note, theme)
                    .when(!writable || self.notes.len() >= 200, |button| {
                        button.opacity(0.4)
                    })
                    .on_click(
                        cx.listener(move |view, _, window, cx| view.create(target, window, cx)),
                    ),
            )
            .child(
                icon_button("notes-add-folder", "folder", t("New folder"), theme)
                    .when(!writable || self.folders.len() >= 100, |button| {
                        button.opacity(0.4)
                    })
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if view.folders.len() < 100 {
                            view.name_dialog(None, target, window, cx)
                        }
                    })),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|view, event: &MouseDownEvent, _, cx| {
                    view.explorer.menu = Some((event.position, Menu::Items(Vec::new(), None)));
                    cx.notify();
                }),
            )
            .on_drop(cx.listener(|view, dragged: &Dragged, window, cx| {
                view.drop_items(dragged.0.clone(), None, window, cx)
            }));
        let focused = self
            .explorer
            .focused
            .filter(|_| self.explorer.focus.is_focused(window));
        let open_note = self.selected;
        let focused_at = self.explorer.focused_at.clone();
        let selection = self.explorer.selection.clone();
        let list = div()
            .id("notes-tree")
            .track_focus(&self.explorer.focus)
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.explorer.scroll)
            .on_drag_move(cx.listener(Self::scroll_drag))
            .px(px(4.))
            .on_key_down(cx.listener(Self::tree_key))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|view, event: &MouseDownEvent, _, cx| {
                    view.explorer.menu = Some((event.position, Menu::Items(Vec::new(), None)));
                    cx.notify();
                }),
            )
            .on_drop(cx.listener(|view, dragged: &Dragged, window, cx| {
                view.drop_items(dragged.0.clone(), None, window, cx)
            }))
            .children(rows.iter().enumerate().map(|(index, row)| {
                let item = row.item;
                let folder = item.kind == Kind::Folder;
                let selected = selection.contains(&item);
                let open = self.explorer.expanded.contains(&item.id);
                let name: SharedString = if row.name.is_empty() {
                    t("Untitled note").into()
                } else {
                    row.name.clone().into()
                };
                let moving = if selected {
                    selection.clone()
                } else {
                    vec![item]
                };
                let target = if folder { Some(item.id) } else { row.parent };
                let parent = target;
                let ghost = name.clone();
                div()
                    .id(("note-row", index))
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .h(px(26.))
                    .pl(px(6. + 14. * row.depth as f32))
                    .rounded(px(4.))
                    .cursor_pointer()
                    .relative()
                    .border_1()
                    .border_color(transparent_black())
                    .when(focused == Some(item), |row| {
                        let focused_at = focused_at.clone();
                        row.border_color(rgb(theme.accent)).child(
                            canvas(
                                move |bounds, _, _| focused_at.set(bounds.bottom_left()),
                                |_, _, _, _| {},
                            )
                            .absolute()
                            .inset_0(),
                        )
                    })
                    .children((0..row.depth).map(|level| {
                        div()
                            .absolute()
                            .top_0()
                            .bottom_0()
                            .left(px(11. + 14. * level as f32))
                            .w(px(1.))
                            .bg(rgb(theme.line))
                    }))
                    .when(selected, |row| row.bg(rgb(theme.accent_soft)))
                    .when(!selected, |row| {
                        row.hover(move |row| row.bg(rgb(theme.raised)))
                    })
                    .child(
                        div()
                            .id(("note-icon", index))
                            .flex()
                            .flex_none()
                            .items_center()
                            .gap(px(5.))
                            .child(if folder {
                                icon(
                                    if open {
                                        "chevron-down"
                                    } else {
                                        "chevron-right"
                                    },
                                    11.,
                                    theme.muted,
                                )
                                .into_any_element()
                            } else {
                                div().w(px(11.)).into_any_element()
                            })
                            .child(icon(
                                if folder { "folder" } else { "file-text" },
                                13.,
                                theme.secondary,
                            ))
                            .on_click(cx.listener(move |view, _, window, cx| {
                                cx.stop_propagation();
                                view.choose(item, false, false, window, cx);
                                if folder {
                                    view.toggle_folder(item.id, cx);
                                }
                            })),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .when(!folder && open_note == Some(item.id), |name| {
                                name.text_color(rgb(theme.accent))
                            })
                            .child(name),
                    )
                    .on_click(cx.listener(move |view, event: &ClickEvent, window, cx| {
                        let modifiers = event.modifiers();
                        let plain = !modifiers.platform && !modifiers.shift;
                        view.choose(item, modifiers.platform, modifiers.shift, window, cx);
                        if folder && plain {
                            view.toggle_folder(item.id, cx);
                        } else if !folder && plain && event.click_count() == 2 {
                            view.name_dialog(Some(item), None, window, cx);
                        }
                    }))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |view, event: &MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            view.explorer.focused = Some(item);
                            window.focus(&view.explorer.focus, cx);
                            if !view.explorer.selection.contains(&item) {
                                view.explorer.selection = vec![item];
                            }
                            view.explorer.menu = Some((
                                event.position,
                                Menu::Items(view.explorer.selection.clone(), parent),
                            ));
                            cx.notify();
                        }),
                    )
                    .when(!searching && writable, |row| {
                        row.on_drag(Dragged(moving), move |_, _, _, cx| {
                            cx.new(|_| Ghost(ghost.clone(), theme))
                        })
                    })
                    .drag_over::<Dragged>(move |style, _, _, _| style.bg(rgb(theme.accent_soft)))
                    .on_drop(cx.listener(move |view, dragged: &Dragged, window, cx| {
                        cx.stop_propagation();
                        view.drop_items(dragged.0.clone(), target, window, cx)
                    }))
            }))
            .when(self.loaded && rows.is_empty(), |list| {
                list.child(
                    div()
                        .p(px(8.))
                        .text_color(rgb(theme.muted))
                        .child(if searching {
                            t("No matching notes")
                        } else {
                            t("No notes yet")
                        }),
                )
            });
        let count = self.explorer.selection.len();
        div()
            .relative()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(width))
            .min_h_0()
            .border_r_1()
            .border_color(rgb(theme.line))
            .bg(rgb(theme.panel))
            .child(heading)
            .child(
                div()
                    .px(px(8.))
                    .pb(px(6.))
                    .child(Input::new(&self.search).prefix(icon("search", 13., theme.muted))),
            )
            .child(list)
            .when(count > 1, |side| {
                side.child(
                    div()
                        .px(px(10.))
                        .py(px(4.))
                        .text_size(ui_text(11.))
                        .text_color(rgb(theme.muted))
                        .child(tf("{0} selected", &[&count.to_string()])),
                )
            })
            .child(
                div()
                    .id("notes-resize")
                    .track_focus(&self.resize_focus)
                    .focus(|divider| divider.bg(rgb(theme.accent)))
                    .on_key_down(cx.listener(|view, event: &KeyDownEvent, _, cx| {
                        view.width = match event.keystroke.key.as_str() {
                            "left" => view.width - 10.,
                            "right" => view.width + 10.,
                            "home" => 160.,
                            "end" => SIDEBAR_MAX,
                            _ => return,
                        }
                        .clamp(160., SIDEBAR_MAX);
                        cx.stop_propagation();
                        cx.notify();
                    }))
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .right(px(-3.))
                    .w(px(6.))
                    .cursor_col_resize()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|view, event: &MouseDownEvent, _, cx| {
                            view.resizing = event.click_count < 2;
                            if event.click_count == 2 {
                                view.width = SIDEBAR;
                                cx.notify();
                            }
                        }),
                    ),
            )
    }

    fn drop_items(
        &mut self,
        items: Vec<Item>,
        target: Option<i64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.explorer.drag_scroll = None;
        if self.visible
            && !self.busy()
            && self.dialog.is_none()
            && self.search.read(cx).value().trim().is_empty()
            && can_move(&items, target, &self.folders)
        {
            self.move_items(items, target, window, cx);
        }
    }

    pub(super) fn editor_menu(
        &mut self,
        position: Point<Pixels>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.writable {
            self.explorer.menu = Some((position, Menu::Editor));
            cx.notify();
        }
    }

    /// The open context menu, above everything on the page.
    pub(super) fn menu(&mut self, theme: Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (position, menu) = self.explorer.menu.as_ref()?;
        let position = *position;
        type Run = Box<dyn Fn(&mut NotesView, &mut Window, &mut Context<NotesView>)>;
        let mut entries: Vec<(SharedString, bool, Option<Run>)> = Vec::new();
        let line = || ("".into(), false, None);
        let submenu = |to: fn() -> Menu| -> Option<Run> {
            Some(Box::new(move |view, _, cx| {
                if let Some((_, menu)) = &mut view.explorer.menu {
                    *menu = to();
                }
                cx.notify();
            }))
        };
        let command = |action: Action| -> Option<Run> {
            Some(Box::new(move |view, _, cx| {
                view.explorer.menu = None;
                view.editor
                    .update(cx, |editor, cx| editor.command(action, cx));
                cx.notify();
            }))
        };
        let run =
            |action: fn(&mut NotesView, &mut Window, &mut Context<NotesView>)| -> Option<Run> {
                Some(Box::new(move |view, window, cx| {
                    view.explorer.menu = None;
                    action(view, window, cx);
                    cx.notify();
                }))
            };
        match menu {
            Menu::Items(items, parent) => {
                let parent = *parent;
                let writable = self.writable && !self.busy();
                entries.push((
                    t("New note").into(),
                    writable && self.notes.len() < 200,
                    Some(Box::new(move |view, window, cx| {
                        view.explorer.menu = None;
                        view.create(parent, window, cx);
                    })),
                ));
                entries.push((
                    t("New folder").into(),
                    writable && self.folders.len() < 100,
                    Some(Box::new(move |view, window, cx| {
                        view.explorer.menu = None;
                        view.name_dialog(None, parent, window, cx);
                    })),
                ));
                if !items.is_empty() {
                    entries.push(line());
                    let single = (items.len() == 1).then(|| items[0]);
                    entries.push((
                        t("Rename").into(),
                        writable && single.is_some(),
                        Some(Box::new(move |view, window, cx| {
                            view.explorer.menu = None;
                            view.name_dialog(single, None, window, cx);
                        })),
                    ));
                    let moving = items.clone();
                    entries.push((
                        t("Move to…").into(),
                        writable,
                        Some(Box::new(move |view, _, cx| {
                            if let Some((_, menu)) = &mut view.explorer.menu {
                                *menu = Menu::MoveTo(moving.clone());
                            }
                            cx.notify();
                        })),
                    ));
                    let removing = items.clone();
                    entries.push((
                        t("Delete selected items").into(),
                        writable,
                        Some(Box::new(move |view, _, cx| {
                            view.explorer.menu = None;
                            view.error = None;
                            view.dialog = Some(Dialog::Delete(removing.clone()));
                            cx.notify();
                        })),
                    ));
                }
            }
            Menu::MoveTo(items) => {
                let targets = std::iter::once((None, t("Notes root").to_owned())).chain(
                    self.folders.iter().map(|folder| {
                        (
                            Some(folder.id),
                            folder_path(Some(folder.id), &self.folders).join(" / "),
                        )
                    }),
                );
                for (target, label) in targets {
                    let moving = items.clone();
                    entries.push((
                        label.into(),
                        can_move(items, target, &self.folders),
                        Some(Box::new(move |view, window, cx| {
                            view.explorer.menu = None;
                            view.move_items(moving.clone(), target, window, cx);
                        })),
                    ));
                }
            }
            Menu::Editor => {
                entries.push((t("Add external link").into(), true, command(Action::Link)));
                entries.push(line());
                entries.push((t("Format").into(), true, submenu(|| Menu::Format)));
                entries.push((t("Paragraph").into(), true, submenu(|| Menu::Paragraph)));
                entries.push((t("Insert").into(), true, submenu(|| Menu::Insert)));
                entries.push(line());
                entries.push((
                    t("Cut").into(),
                    true,
                    run(|view, _, cx| view.editor.update(cx, |editor, cx| editor.cut(cx))),
                ));
                entries.push((
                    t("Copy").into(),
                    true,
                    run(|view, _, cx| view.editor.update(cx, |editor, cx| editor.copy(cx))),
                ));
                entries.push((
                    t("Paste").into(),
                    true,
                    run(|view, _, cx| {
                        view.editor
                            .update(cx, |editor, cx| editor.paste_clipboard(cx))
                    }),
                ));
                entries.push((
                    t("Select all").into(),
                    true,
                    run(|view, _, cx| view.editor.update(cx, |editor, cx| editor.select_all(cx))),
                ));
            }
            Menu::Format => {
                for (label, action) in [
                    (t("Bold"), Action::Bold),
                    (t("Italic"), Action::Italic),
                    (t("Strikethrough"), Action::Strike),
                    (t("Inline code"), Action::Code),
                ] {
                    entries.push((label.into(), true, command(action)));
                }
            }
            Menu::Paragraph => {
                for (label, action) in [
                    (t("Normal text"), Action::Paragraph),
                    (t("Heading 1"), Action::H1),
                    (t("Heading 2"), Action::H2),
                    (t("Heading 3"), Action::H3),
                    (t("Bulleted list"), Action::Bullet),
                    (t("Numbered list"), Action::Numbered),
                    (t("Task list"), Action::Task),
                    (t("Quote"), Action::Quote),
                ] {
                    entries.push((label.into(), true, command(action)));
                }
            }
            Menu::Insert => {
                for (label, action) in [
                    (t("Table"), Action::Table),
                    (t("Horizontal rule"), Action::Rule),
                    (t("Code block"), Action::CodeBlock),
                ] {
                    entries.push((label.into(), true, command(action)));
                }
            }
        }
        let rows = entries
            .into_iter()
            .enumerate()
            .map(|(index, (label, enabled, run))| {
                let Some(run) = run else {
                    return div()
                        .h(px(1.))
                        .mx(px(3.))
                        .my(px(4.))
                        .bg(rgb(theme.line))
                        .into_any_element();
                };
                div()
                    .id(("notes-menu", index))
                    .px(px(8.))
                    .py(px(5.))
                    .rounded(px(4.))
                    .when(!enabled, |row| row.opacity(0.4))
                    .when(enabled, |row| {
                        row.cursor_pointer()
                            .hover(move |row| row.bg(rgb(theme.accent_soft)))
                            .on_click(cx.listener(move |view, _, window, cx| run(view, window, cx)))
                    })
                    .child(label)
                    .into_any_element()
            })
            .collect::<Vec<_>>();
        Some(
            anchored()
                .position(position)
                .snap_to_window()
                .child(
                    div()
                        .id("notes-context-menu")
                        .occlude()
                        .w(px(190.))
                        .max_h(px(320.))
                        .overflow_y_scroll()
                        .p(px(4.))
                        .rounded(px(8.))
                        .border_1()
                        .border_color(rgb(theme.control_border))
                        .bg(rgb(theme.panel))
                        .text_size(ui_text(13.))
                        .on_mouse_down_out(cx.listener(|view, _, _, cx| {
                            view.explorer.menu = None;
                            cx.notify();
                        }))
                        .children(rows)
                        .menu_in("notes-menu-slide"),
                )
                .into_any_element(),
        )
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
