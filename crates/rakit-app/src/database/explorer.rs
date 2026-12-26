//! The connection tree, ported from RaKit's `DatabaseExplorer.tsx` and the
//! explorer rules of `database-workspace.css` (3cab6227).

use super::files::FileCommand;
use super::{Catalog, Command, DatabaseView, menu::Item};
use crate::icons::{icon, icon_button};
use crate::prefs::ui_text;
use gpui::{prelude::*, *};
use gpui_kit::component::{
    Sizable,
    input::{Enter, Input, InputEvent, InputState, MoveDown, MoveUp},
};
use rakit_core::{
    database::query_files::Source,
    notes::{Item as FileEntry, Kind as FileKind},
};
use rakit_core::{
    database::{Profile, postgres, sqlite},
    i18n::{t, tf},
    theme::Theme,
};
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    rc::Rc,
    sync::{Arc, LazyLock},
};

/// The tree indent and the column where a row's icon starts.
const STEP: f32 = 12.;
const ICON_START: f32 = 25.;

pub fn sqlite_logo() -> Arc<Image> {
    SQLITE_LOGO.clone()
}

static SQLITE_LOGO: LazyLock<Arc<Image>> = LazyLock::new(|| {
    Arc::new(Image::from_bytes(
        ImageFormat::Svg,
        include_bytes!("../../assets/icons/driver-sqlite.svg").to_vec(),
    ))
});

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Tables,
    Views,
}

type GroupKey = (i64, Option<String>, Kind);

struct Filter {
    input: Entity<InputState>,
    _events: Subscription,
}

/// A row of the tree.
#[derive(Clone, PartialEq, Eq)]
pub enum Node {
    Profile(i64),
    Group(GroupKey),
    Schema(i64, String),
    Relation(i64, String),
    Sub(i64, String, &'static str),
    Entry(i64, String, &'static str, usize),
    Queries(Source, Option<i64>),
    SqlFile(Source, i64),
}

struct Visible {
    node: Node,
    depth: usize,
    /// `None` for a row without children.
    expanded: Option<bool>,
    /// Kept open by a search.
    forced: bool,
}

enum Details {
    Loading,
    Ready(sqlite::Structure),
    Failed(&'static str),
}

pub struct Explorer {
    /// The tree takes the focus; `cursor` marks the row the keys act on.
    pub(super) focus: FocusHandle,
    cursor: Option<Node>,
    /// The rows as last drawn.
    rows: RefCell<Vec<Visible>>,
    cursor_bounds: Rc<Cell<Bounds<Pixels>>>,
    /// Scroll the cursor into view on the next frame.
    reveal: Rc<Cell<bool>>,
    scroll: ScrollHandle,
    /// `None` keeps the default 26% of the page.
    pub width: Option<f32>,
    pub(super) divider_focus: FocusHandle,
    pub(super) measured_width: Rc<Cell<(f32, f32)>>,
    search: Option<Filter>,
    filters: HashMap<GroupKey, Filter>,
    /// Groups flipped from their initial state: Tables open, Views closed.
    flipped: HashSet<GroupKey>,
    expanded: HashMap<(i64, String), Details>,
    completion_columns: Vec<((i64, String), Vec<sqlite::Column>)>,
    pub(super) completion_revision: u64,
    relation_loads: HashMap<(i64, String), Task<()>>,
    collapsed_schemas: HashSet<(i64, String)>,
    /// Flipped subgroups of an expanded relation: Columns starts open.
    subgroups: HashSet<(i64, String, &'static str)>,
}

impl Explorer {
    pub fn new(cx: &mut App) -> Self {
        Self {
            focus: cx.focus_handle(),
            cursor: None,
            rows: Default::default(),
            cursor_bounds: Default::default(),
            reveal: Default::default(),
            scroll: Default::default(),
            width: None,
            divider_focus: cx.focus_handle(),
            measured_width: Rc::default(),
            search: None,
            filters: Default::default(),
            flipped: Default::default(),
            expanded: Default::default(),
            completion_columns: Vec::new(),
            completion_revision: 0,
            relation_loads: Default::default(),
            collapsed_schemas: Default::default(),
            subgroups: Default::default(),
        }
    }

    pub(super) fn loaded_structure(&self, profile: i64, name: &str) -> Option<&sqlite::Structure> {
        match self.expanded.get(&(profile, name.to_owned())) {
            Some(Details::Ready(structure)) => Some(structure),
            _ => None,
        }
    }

    pub(super) fn completion_columns(&self, profile: i64, name: &str) -> Option<&[sqlite::Column]> {
        self.completion_columns
            .iter()
            .find(|((id, relation), _)| *id == profile && relation == name)
            .map(|(_, columns)| columns.as_slice())
    }

    pub(super) fn remember_completion_columns(
        &mut self,
        revision: u64,
        profile: i64,
        name: String,
        columns: Vec<sqlite::Column>,
    ) {
        if revision != self.completion_revision {
            return;
        }
        self.completion_columns
            .retain(|((id, relation), _)| *id != profile || relation != &name);
        if self.completion_columns.len() >= 24 {
            self.completion_columns.remove(0);
        }
        self.completion_columns.push(((profile, name), columns));
    }

    pub(super) fn expanded_relations(&self, profile: i64) -> impl Iterator<Item = &str> {
        self.expanded
            .keys()
            .filter_map(move |(id, name)| (*id == profile).then_some(name.as_str()))
    }

    /// Forget what belonged to a connection's previous catalog.
    pub fn forget(&mut self, profile: i64) {
        self.expanded.retain(|(id, _), _| *id != profile);
        self.completion_columns
            .retain(|((id, _), _)| *id != profile);
        self.completion_revision = self.completion_revision.wrapping_add(1);
        self.relation_loads.retain(|(id, _), _| *id != profile);
    }
}

fn mix(color: u32, base: u32, amount: f32) -> u32 {
    [16, 8, 0].into_iter().fold(0, |mixed, shift| {
        let channel = |value: u32| ((value >> shift) & 0xff) as f32;
        let value = channel(color) * amount + channel(base) * (1. - amount);
        mixed | (value.round() as u32) << shift
    })
}

fn empty(text: &str, theme: Theme) -> Div {
    div()
        .mx(px(12.))
        .my(px(8.))
        .text_size(ui_text(11.))
        .text_color(rgb(theme.muted))
        .child(text.to_owned())
}

/// Indented children with the guide line.
fn branch(theme: Theme) -> Div {
    div()
        .flex()
        .flex_col()
        .ml(px(STEP))
        .border_l_1()
        .border_color(rgba((theme.muted << 8) | 0x66))
}

fn label(text: impl Into<SharedString>) -> Div {
    div().min_w_0().truncate().child(text.into())
}

fn chevron(open: bool, theme: Theme) -> Svg {
    icon(
        if open {
            "chevron-down"
        } else {
            "chevron-right"
        },
        15.,
        theme.muted,
    )
}

fn meta(text: String, theme: Theme) -> Div {
    div()
        .flex_none()
        .text_size(ui_text(11.8))
        .text_color(rgb(theme.muted))
        .child(text)
}

/// A 22px action shown while its row is hovered.
fn action(
    id: impl Into<ElementId>,
    glyph: &'static str,
    hint: String,
    theme: Theme,
) -> Stateful<Div> {
    icon_button(id, glyph, hint, theme).size(px(21.))
}

fn hover_actions(group: SharedString, pinned: bool) -> Div {
    div()
        .absolute()
        .right(px(1.))
        .top_0()
        .bottom_0()
        .flex()
        .items_center()
        .when(!pinned, |actions| {
            actions
                .invisible()
                .group_hover(group, |actions| actions.visible())
        })
}

impl DatabaseView {
    /// A tree row, remembered so the arrow keys can walk the tree.
    #[allow(clippy::too_many_arguments)]
    fn tree_row(
        &self,
        id: impl Into<ElementId>,
        node: Node,
        depth: usize,
        expanded: Option<bool>,
        theme: Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let cursor = self.explorer.cursor.as_ref() == Some(&node);
        let focused = cursor && self.explorer.focus.is_focused(window);
        self.explorer.rows.borrow_mut().push(Visible {
            node: node.clone(),
            depth,
            expanded,
            forced: self.explorer.search.is_some()
                && !matches!(node, Node::Relation(..) | Node::Queries(..))
                && expanded == Some(true),
        });
        let (bounds, reveal, scroll) = (
            self.explorer.cursor_bounds.clone(),
            self.explorer.reveal.clone(),
            self.explorer.scroll.clone(),
        );
        div()
            .id(id)
            .relative()
            .flex()
            .items_center()
            .gap(px(5.))
            .w_full()
            .min_w_0()
            .min_h(px(22.))
            .px(px(5.))
            .py(px(2.))
            .rounded(px(4.))
            .text_size(ui_text(13.))
            .text_color(rgb(theme.secondary))
            .cursor_pointer()
            .hover(move |row| row.bg(rgb(theme.raised)).text_color(rgb(theme.text)))
            .when(focused, |row| {
                row.bg(rgb(mix(theme.accent, theme.panel, 0.2)))
                    .text_color(rgb(theme.text))
            })
            .when(cursor, |row| {
                row.child(
                    canvas(
                        move |drawn, window, _| {
                            bounds.set(drawn);
                            if !reveal.replace(false) {
                                return;
                            }
                            let view = scroll.bounds();
                            let shift = if drawn.top() < view.top() {
                                view.top() - drawn.top()
                            } else if drawn.bottom() > view.bottom() {
                                view.bottom() - drawn.bottom()
                            } else {
                                return;
                            };
                            let offset = scroll.offset();
                            scroll.set_offset(point(offset.x, offset.y + shift));
                            window.refresh();
                        },
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .inset_0(),
                )
            })
            .capture_any_mouse_down(cx.listener(move |view, _, window, cx| {
                view.explorer.cursor = Some(node.clone());
                view.explorer.focus.focus(window, cx);
                cx.notify();
            }))
    }

    fn move_cursor(&mut self, node: Node, cx: &mut Context<Self>) {
        self.explorer.cursor = Some(node);
        self.explorer.reveal.set(true);
        cx.notify();
    }

    pub(super) fn focus_first_connection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let profile = self
            .explorer
            .rows
            .borrow()
            .iter()
            .find_map(|row| match row.node {
                Node::Profile(id)
                    if self.profiles.iter().any(|profile| {
                        profile.id == id && (profile.path.is_some() || profile.postgres.is_some())
                    }) =>
                {
                    Some(id)
                }
                _ => None,
            });
        if let Some(profile) = profile {
            self.explorer.focus.focus(window, cx);
            self.move_cursor(Node::Profile(profile), cx);
        } else {
            self.filter_objects(window, cx);
        }
    }

    /// From the filter box into the tree, preferring a matching relation.
    fn enter_tree(&mut self, last: bool, window: &mut Window, cx: &mut Context<Self>) {
        let node = {
            let rows = self.explorer.rows.borrow();
            let searching = self
                .explorer
                .search
                .as_ref()
                .is_some_and(|search| !search.input.read(cx).value().trim().is_empty());
            let matches: Vec<_> = rows
                .iter()
                .filter(|row| !searching || matches!(row.node, Node::Relation(..)))
                .collect();
            let row = match (last, matches.is_empty()) {
                (false, false) => matches.first().copied(),
                (true, false) => matches.last().copied(),
                (false, true) => rows.first(),
                (true, true) => rows.last(),
            };
            row.map(|row| row.node.clone())
        };
        if let Some(node) = node {
            self.explorer.focus.focus(window, cx);
            self.move_cursor(node, cx);
        }
    }

    fn toggle_node(&mut self, node: &Node, window: &mut Window, cx: &mut Context<Self>) {
        match node {
            Node::Profile(id) => {
                if self.profiles.iter().any(|entry| {
                    entry.id == *id && (entry.path.is_some() || entry.postgres.is_some())
                }) {
                    self.toggle_profile(*id, window, cx);
                }
            }
            Node::Group(key) => {
                if !self.explorer.flipped.remove(key) {
                    self.explorer.flipped.insert(key.clone());
                }
            }
            Node::Schema(profile, name) => {
                let key = (*profile, name.clone());
                if !self.explorer.collapsed_schemas.remove(&key) {
                    self.explorer.collapsed_schemas.insert(key);
                }
            }
            Node::Relation(profile, name) => self.toggle_relation(*profile, name.clone(), cx),
            Node::Sub(profile, name, title) => {
                let key = (*profile, name.clone(), *title);
                if !self.explorer.subgroups.remove(&key) {
                    self.explorer.subgroups.insert(key);
                }
            }
            Node::Entry(..) | Node::Queries(..) | Node::SqlFile(..) => {}
        }
        cx.notify();
    }

    fn activate_tree_branch(&mut self, node: &Node, window: &mut Window, cx: &mut Context<Self>) {
        if let Node::Queries(source, folder) = node {
            self.file_command(FileCommand::Toggle(source.clone(), *folder), window, cx);
        } else {
            self.toggle_node(node, window, cx);
        }
    }

    fn tree_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let keys = &event.keystroke;
        let menu = (keys.key == "f10" && keys.modifiers.shift)
            || (keys.key == "." && keys.modifiers.platform);
        if !menu && keys.modifiers.modified() {
            return;
        }
        // What the drawn rows say about the cursor, read before acting.
        let found = {
            let rows = self.explorer.rows.borrow();
            let node = |index: usize| rows.get(index).map(|row| row.node.clone());
            rows.iter()
                .position(|row| Some(&row.node) == self.explorer.cursor.as_ref())
                .map(|at| {
                    let row = &rows[at];
                    let parent = rows[..at]
                        .iter()
                        .rev()
                        .find(|above| above.depth < row.depth)
                        .map(|above| above.node.clone());
                    let child = rows
                        .get(at + 1)
                        .filter(|below| below.depth > row.depth)
                        .map(|below| below.node.clone());
                    let previous = at.checked_sub(1).and_then(node);
                    let ends = (node(0), rows.len().checked_sub(1).and_then(node));
                    let near = (previous, node(at + 1), parent, child);
                    (row.node.clone(), row.expanded, row.forced, near, ends)
                })
        };
        let Some((current, expanded, forced, near, (first, last))) = found else {
            if matches!(keys.key.as_str(), "up" | "down" | "home" | "end") {
                self.enter_tree(matches!(keys.key.as_str(), "up" | "end"), window, cx);
                cx.stop_propagation();
            }
            return;
        };
        let (previous, next, parent, child) = near;
        if menu {
            let items = match &current {
                Node::Profile(id) => self.profile_items(*id),
                Node::Relation(profile, name) => self.relation_items(*profile, name),
                Node::Queries(source, folder) => self.file_items(
                    source,
                    folder.map(|id| FileEntry {
                        id,
                        kind: FileKind::Folder,
                    }),
                ),
                Node::SqlFile(source, id) => self.file_items(
                    source,
                    Some(FileEntry {
                        id: *id,
                        kind: FileKind::Note,
                    }),
                ),
                _ => return,
            };
            let bounds = self.explorer.cursor_bounds.get();
            let position = point(bounds.left(), bounds.bottom() + px(3.));
            cx.stop_propagation();
            return self.open_menu(position, items, window, cx);
        }
        let target = match keys.key.as_str() {
            "up" => previous,
            "down" => next,
            "home" => first,
            "end" => last,
            "right" if expanded == Some(false) => {
                self.activate_tree_branch(&current, window, cx);
                None
            }
            "right" => child,
            "left" if expanded == Some(true) && !forced => {
                self.activate_tree_branch(&current, window, cx);
                None
            }
            "left" => parent,
            "enter" | "space" => {
                match &current {
                    Node::Relation(profile, name) => {
                        self.open_table(*profile, name.clone(), window, cx)
                    }
                    Node::Entry(profile, name, ..) => {
                        self.command(Command::Structure(*profile, name.clone()), window, cx)
                    }
                    Node::SqlFile(source, id) => {
                        self.file_command(FileCommand::Open(source.clone(), *id), window, cx)
                    }
                    node => self.activate_tree_branch(node, window, cx),
                }
                None
            }
            "f2" => {
                let entry = match &current {
                    Node::Queries(source, Some(id)) => Some((
                        source,
                        FileEntry {
                            id: *id,
                            kind: FileKind::Folder,
                        },
                    )),
                    Node::SqlFile(source, id) => Some((
                        source,
                        FileEntry {
                            id: *id,
                            kind: FileKind::Note,
                        },
                    )),
                    _ => None,
                };
                if let Some((source, entry)) = entry {
                    self.file_command(FileCommand::Rename(source.clone(), entry), window, cx);
                }
                None
            }
            _ => return,
        };
        cx.stop_propagation();
        if let Some(target) = target {
            self.move_cursor(target, cx);
        }
    }

    fn filter(
        &mut self,
        placeholder: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Filter {
        let placeholder = t(placeholder).to_owned();
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
        let events = cx.subscribe(&input, |_, _, event, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        input.focus_handle(cx).focus(window, cx);
        Filter {
            input,
            _events: events,
        }
    }

    pub fn filter_objects(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.profiles.is_empty() {
            return;
        }
        match &self.explorer.search {
            Some(search) => search.input.focus_handle(cx).focus(window, cx),
            None => {
                self.explorer.search = Some(self.filter("Filter database objects", window, cx));
            }
        }
        cx.notify();
    }

    pub(super) fn close_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.explorer.search = None;
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn toggle_group_filter(&mut self, key: GroupKey, window: &mut Window, cx: &mut Context<Self>) {
        if self.explorer.filters.remove(&key).is_none() {
            let text = match key.2 {
                Kind::Tables => "Filter tables",
                Kind::Views => "Filter views",
            };
            let filter = self.filter(text, window, cx);
            self.explorer.filters.insert(key.clone(), filter);
            // Opening the filter opens its group.
            if key.2 == Kind::Views {
                self.explorer.flipped.insert(key);
            } else {
                self.explorer.flipped.remove(&key);
            }
        }
        cx.notify();
    }

    pub(super) fn toggle_relation(&mut self, profile: i64, name: String, cx: &mut Context<Self>) {
        let key = (profile, name);
        if self.explorer.expanded.remove(&key).is_some() {
            self.explorer.relation_loads.remove(&key);
            cx.notify();
            return;
        }
        let path = self.path(profile);
        let mut postgres_job = None;
        if path.is_none() {
            let Some(Catalog::Postgres(catalog)) = self.catalogs.get(&profile) else {
                return;
            };
            let Some(relation) = catalog
                .relations
                .iter()
                .find(|relation| relation.qualified() == key.1)
                .cloned()
            else {
                return;
            };
            let target = self
                .profiles
                .iter()
                .find(|entry| entry.id == profile)
                .and_then(|entry| entry.postgres.clone());
            let (Some(target), Some(password), Some(runtime)) = (
                target,
                self.postgres_passwords.get(&profile).cloned(),
                crate::pane::terminal_ai_runtime(),
            ) else {
                return;
            };
            postgres_job = Some(super::PostgresJob(runtime.spawn(async move {
                postgres::structure(&target, &password, &relation).await
            })));
        }

        self.explorer.expanded.insert(key.clone(), Details::Loading);
        let loading = key.clone();
        let task = cx.spawn(async move |view, cx| {
            let loaded = if let Some(mut job) = postgres_job {
                (&mut job.0)
                    .await
                    .unwrap_or(Err("Unable to read PostgreSQL table structure."))
            } else if let Some(path) = path {
                let name = loading.1.clone();
                cx.background_spawn(async move { sqlite::structure(&path, &name) })
                    .await
            } else {
                return;
            };
            let _ = view.update(cx, |view, cx| {
                if let Some(details) = view.explorer.expanded.get_mut(&loading) {
                    *details = match loaded {
                        Ok(structure) => Details::Ready(structure),
                        Err(error) => Details::Failed(error),
                    };
                    view.explorer.relation_loads.remove(&loading);
                    cx.notify();
                }
            });
        });
        self.explorer.relation_loads.insert(key, task);
        cx.notify();
    }

    fn profile_items(&self, profile: i64) -> Vec<Item> {
        let Some(entry) = self.profiles.iter().find(|entry| entry.id == profile) else {
            return Vec::new();
        };
        let remove = Item::new("Remove connection", Command::Remove(profile)).separated();
        let rename = Item::new("Rename", Command::Rename(profile)).disabled(!self.writable);
        if let Some(target) = &entry.postgres {
            let open = self.catalogs.get(&profile).is_some_and(Catalog::is_open);
            let mut items = vec![Item::new(
                if open { "Refresh" } else { "Open connection" },
                Command::Open(profile),
            )];
            if open {
                items.push(
                    Item::new("Close connection", Command::Close(profile))
                        .disabled(!self.can_close_connection(profile)),
                );
                if matches!(self.catalogs.get(&profile), Some(Catalog::Postgres(_))) {
                    if !target.engine.key_value()
                        && !target.engine.search()
                        && target.engine != postgres::Engine::MongoDB
                    {
                        items.push(Item::new("New query", Command::Query(profile)));
                    }
                    if target.engine == postgres::Engine::Postgres {
                        items.push(Item::new("ER Diagram", Command::Diagram(profile, None)));
                    }
                }
            }
            if !entry.has_credential {
                items.push(
                    Item::new("Edit connection", Command::EditConnection(profile))
                        .disabled(!self.writable),
                );
            }
            items.push(rename);
            if !entry.has_credential {
                items.push(remove.disabled(!self.writable));
            }
            return items;
        }
        if entry.path.is_none() {
            return vec![rename, remove.disabled(!self.writable)];
        }
        let open = self.catalogs.get(&profile).is_some_and(Catalog::is_open);
        let mut items = vec![if open {
            Item::new("Refresh", Command::Open(profile))
        } else {
            Item::text(tf("Open {0}", &["SQLite"]), Command::Open(profile))
        }];
        if open {
            items.push(
                Item::new("Close connection", Command::Close(profile))
                    .disabled(!self.can_close_connection(profile)),
            );
        }
        items.push(Item::new("New query", Command::Query(profile)));
        if matches!(self.catalogs.get(&profile), Some(Catalog::Ready(_))) {
            items.push(Item::new("ER Diagram", Command::Diagram(profile, None)));
        }
        items.push(rename);
        items.push(
            Item::new("Locate File…", Command::Locate(profile))
                .disabled(!self.writable || self.busy || self.query_in_progress()),
        );
        items.push(remove.disabled(!self.writable));
        items
    }

    fn relation_items(&self, profile: i64, name: &str) -> Vec<Item> {
        if self
            .server_engine(profile)
            .is_some_and(postgres::Engine::key_value)
        {
            return vec![Item::new(
                "Open Keys",
                Command::Data(profile, name.to_owned()),
            )];
        }
        if self.server_engine(profile) == Some(postgres::Engine::MongoDB) {
            return vec![Item::new(
                "Open documents",
                Command::Data(profile, name.to_owned()),
            )];
        }
        let name = name.to_owned();
        let mut items = vec![
            Item::new("Open data", Command::Data(profile, name.clone())),
            Item::new("View structure", Command::Structure(profile, name.clone())),
        ];
        if self.has_table_diagram(profile, &name) {
            items.push(Item::new(
                "ER Diagram",
                Command::Diagram(profile, Some(name.clone())),
            ));
        }
        if self.can_edit_schema(profile, &name) {
            items.push(Item::new(
                "Edit table…",
                Command::EditTable(profile, name.clone()),
            ));
        }
        if self
            .server_engine(profile)
            .is_none_or(|engine| !engine.search())
        {
            items.push(Item::new("Open in SQL editor", Command::Select(profile, name)).separated());
        }
        items
    }

    pub(super) fn explorer_panel(
        &self,
        theme: Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        self.explorer.rows.borrow_mut().clear();
        let needle = self
            .explorer
            .search
            .as_ref()
            .map(|search| search.input.read(cx).value().trim().to_lowercase())
            .unwrap_or_default();
        let mut tree = div()
            .id("database-tree")
            .track_focus(&self.explorer.focus)
            .tab_index(0)
            .track_scroll(&self.explorer.scroll)
            .on_key_down(cx.listener(Self::tree_key))
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .p(px(4.))
            .flex()
            .flex_col()
            .gap(px(3.))
            .children(self.error.map(|error| {
                div()
                    .mx(px(12.))
                    .my(px(8.))
                    .text_color(rgb(theme.error))
                    .child(t(error))
            }));
        let matching: Vec<_> = self
            .profiles
            .iter()
            .filter(|profile| self.profile_matches(profile, &needle))
            .collect();
        if matching.is_empty() {
            tree = tree.child(empty(
                t(if !needle.is_empty() {
                    "No matching objects"
                } else {
                    "No saved connections"
                }),
                theme,
            ));
        }
        for profile in matching {
            tree = tree.child(self.profile_branch(profile, &needle, theme, window, cx));
        }
        div()
            .flex()
            .flex_col()
            .size_full()
            .min_w_0()
            .bg(rgb(theme.panel))
            .on_key_down(cx.listener(|view, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" && view.explorer.search.is_some() {
                    cx.stop_propagation();
                    view.close_search(window, cx);
                }
            }))
            .child(self.explorer_header(theme, cx))
            .children(self.explorer.search.as_ref().map(|search| {
                div()
                    .flex_none()
                    .mx(px(6.))
                    .mt(px(5.))
                    .mb(px(2.))
                    .child(Input::new(&search.input).small().prefix(icon(
                        "search",
                        13.,
                        theme.secondary,
                    )))
                    .capture_action(cx.listener(|view, _: &MoveDown, window, cx| {
                        cx.stop_propagation();
                        view.enter_tree(false, window, cx);
                    }))
                    .capture_action(cx.listener(|view, _: &MoveUp, window, cx| {
                        cx.stop_propagation();
                        view.enter_tree(true, window, cx);
                    }))
                    .capture_action(cx.listener(|view, _: &Enter, window, cx| {
                        cx.stop_propagation();
                        view.enter_tree(false, window, cx);
                    }))
            }))
            .child(tree)
    }

    fn explorer_header(&self, theme: Theme, cx: &mut Context<Self>) -> Div {
        let searching = self.explorer.search.is_some();
        let has_profiles = !self.profiles.is_empty();
        let open = self.catalogs.values().any(Catalog::is_open);
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(2.))
            .min_h(px(34.))
            .pr(px(6.))
            .border_b_1()
            .border_color(rgb(theme.line))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .pl(px(9.))
                    .text_size(ui_text(12.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(theme.heading))
                    .child(t("Database")),
            )
            .child(
                icon_button(
                    "database-filter",
                    "search",
                    t("Filter database objects"),
                    theme,
                )
                .when(searching, |button| button.bg(rgb(theme.accent_soft)))
                .when(!has_profiles, |button| button.opacity(0.35))
                .on_click(cx.listener(|view, _, window, cx| {
                    if view.explorer.search.is_some() {
                        view.close_search(window, cx);
                    } else {
                        view.filter_objects(window, cx);
                    }
                })),
            )
            .child(
                icon_button("database-refresh", "refresh", t("Refresh all"), theme)
                    .when(!open, |button| button.opacity(0.35))
                    .on_click(cx.listener(|view, _, _, cx| view.refresh_all(cx))),
            )
            .child(
                icon_button("database-actions", "ellipsis", t("Database actions"), theme).on_click(
                    cx.listener(|view, event: &ClickEvent, window, cx| {
                        let open = !view.catalogs.is_empty();
                        let items = vec![
                            Item::new("Collapse all", Command::CollapseAll).disabled(!open),
                            Item::new("Close all connections", Command::CloseAll)
                                .disabled(!open || view.busy || view.query_in_progress()),
                        ];
                        view.open_menu(event.position(), items, window, cx);
                    }),
                ),
            )
            .child(
                icon_button("database-add", "plus", t("Add Database Connection"), theme)
                    .when(!self.writable, |button| button.opacity(0.35))
                    .on_click(cx.listener(|view, _, window, cx| view.open_wizard(window, cx))),
            )
    }

    fn profile_matches(&self, profile: &Profile, needle: &str) -> bool {
        needle.is_empty()
            || profile.label.to_lowercase().contains(needle)
            || matches!(self.catalogs.get(&profile.id), Some(Catalog::Ready(catalog))
                if catalog.relations.iter().any(|relation| relation.name.to_lowercase().contains(needle)))
            || matches!(self.catalogs.get(&profile.id), Some(Catalog::Postgres(catalog))
                if catalog.relations.iter().any(|relation| format!("{}.{}", relation.schema, relation.name).to_lowercase().contains(needle)))
    }

    fn profile_branch(
        &self,
        profile: &Profile,
        needle: &str,
        theme: Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let id = profile.id;
        let available = profile.path.is_some() || profile.postgres.is_some();
        let catalog = self.catalogs.get(&id);
        let open = catalog.is_some() && (!needle.is_empty() || !self.collapsed.contains(&id));
        let group = SharedString::from(format!("database-profile-{id}"));
        let logo = div()
            .relative()
            .flex_none()
            .when(profile.postgres.is_some(), |logo| {
                logo.child(icon("server", 15., theme.secondary))
            })
            .when(profile.postgres.is_none(), |logo| {
                logo.child(img(SQLITE_LOGO.clone()).size(px(15.)))
            })
            .when(catalog.is_some_and(Catalog::is_open), |logo| {
                logo.child(
                    div()
                        .absolute()
                        .right(px(-2.))
                        .bottom(px(-1.))
                        .size(px(7.))
                        .rounded_full()
                        .border_1()
                        .border_color(rgb(theme.panel))
                        .bg(rgb(theme.success)),
                )
            });
        let line = self
            .tree_row(
                group.clone(),
                Node::Profile(id),
                0,
                available.then_some(open),
                theme,
                window,
                cx,
            )
            .pr(px(27.))
            .when(available, |line| line.child(chevron(open, theme)))
            .when(!available, |line| line.pl(px(ICON_START)))
            .child(logo)
            .child(
                label(profile.label.clone())
                    .text_size(ui_text(12.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(theme.heading)),
            )
            .when(!available, |line| {
                line.child(meta(t("Unavailable").to_owned(), theme))
            })
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |view, event: &MouseDownEvent, window, cx| {
                    let items = view.profile_items(id);
                    view.open_menu(event.position, items, window, cx);
                }),
            )
            .on_click(cx.listener(move |view, _, window, cx| {
                if available {
                    view.toggle_profile(id, window, cx);
                }
            }));
        let mut node = div().flex().flex_col().child(
            div().relative().group(group.clone()).child(line).child(
                hover_actions(group.clone(), false).child(
                    action(
                        ("database-profile-menu", id as usize),
                        "ellipsis",
                        tf("Actions for {0}", &[&profile.label]),
                        theme,
                    )
                    .on_click(cx.listener(
                        move |view, event: &ClickEvent, window, cx| {
                            cx.stop_propagation();
                            let items = view.profile_items(id);
                            view.open_menu(event.position(), items, window, cx);
                        },
                    )),
                ),
            ),
        );
        if let Some(error) = self.catalog_refresh_errors.get(&id) {
            node = node
                .child(branch(theme).child(empty(t(error), theme).text_color(rgb(theme.error))));
        }
        if !open {
            return node;
        }
        match catalog {
            None => {}
            Some(Catalog::Loading) => {
                node = node.child(branch(theme).child(empty(t("Loading…"), theme)));
            }
            Some(Catalog::Failed(error)) => {
                node = node.child(
                    branch(theme).child(empty(t(error), theme).text_color(rgb(theme.error))),
                );
            }
            Some(Catalog::Ready(catalog)) => {
                let needle = if profile.label.to_lowercase().contains(needle) {
                    ""
                } else {
                    needle
                };
                let mut children = branch(theme);
                for kind in [Kind::Tables, Kind::Views] {
                    children = children.children(self.group(
                        (id, None, kind),
                        catalog.relations.iter().map(|relation| {
                            (relation.name.clone(), relation.name.as_str(), relation.view)
                        }),
                        needle,
                        theme,
                        window,
                        cx,
                    ));
                }
                if catalog.truncated {
                    children =
                        children.child(empty(t("Showing the first 500 tables and views."), theme));
                }
                if needle.is_empty() {
                    children = children.child(self.query_branch(
                        &Source::local(id),
                        None,
                        t("Query"),
                        1,
                        theme,
                        window,
                        cx,
                    ));
                }
                node = node.child(children);
            }
            Some(Catalog::Postgres(catalog)) => {
                let needle = if profile.label.to_lowercase().contains(needle) {
                    ""
                } else {
                    needle
                };
                let mut children = branch(theme);
                if profile
                    .postgres
                    .as_ref()
                    .is_some_and(|target| target.engine == postgres::Engine::MongoDB)
                {
                    for (title, views) in [("Collections", false), ("Views", true)] {
                        let schema = Node::Schema(id, title.to_owned());
                        let toggle = schema.clone();
                        let open = !needle.is_empty()
                            || views
                                == self
                                    .explorer
                                    .collapsed_schemas
                                    .contains(&(id, title.to_owned()));
                        children = children.child(
                            self.tree_row(
                                SharedString::from(format!("database-mongo-group-{id}-{title}")),
                                schema,
                                1,
                                Some(open),
                                theme,
                                window,
                                cx,
                            )
                            .child(chevron(open, theme))
                            .child(label(t(title).to_owned()))
                            .on_click(cx.listener(
                                move |view, _, window, cx| view.toggle_node(&toggle, window, cx),
                            )),
                        );
                        if open {
                            let mut rows = branch(theme);
                            for relation in catalog.relations.iter().filter(|relation| {
                                relation.view == views
                                    && relation.name.to_lowercase().contains(needle)
                            }) {
                                rows = rows.child(self.relation(
                                    id,
                                    (relation.qualified(), &relation.name, relation.view),
                                    theme,
                                    window,
                                    cx,
                                ));
                            }
                            children = children.child(rows);
                        }
                    }
                } else {
                    for group in catalog
                        .relations
                        .chunk_by(|left, right| left.schema == right.schema)
                    {
                        let relations = group.iter().filter(|relation| {
                            needle.is_empty()
                                || format!("{}.{}", relation.schema, relation.name)
                                    .to_lowercase()
                                    .contains(needle)
                        });
                        let mut relations = relations.peekable();
                        if relations.peek().is_none() {
                            continue;
                        }
                        if profile
                            .postgres
                            .as_ref()
                            .is_some_and(|target| target.engine.key_value())
                        {
                            for relation in relations {
                                let name = relation.qualified();
                                let open = name.clone();
                                children = children.child(
                                    self.tree_row(
                                        SharedString::from(format!("database-keys-{id}")),
                                        Node::Relation(id, name),
                                        1,
                                        None,
                                        theme,
                                        window,
                                        cx,
                                    )
                                    .child(icon("key", 15., theme.muted))
                                    .child(t("Keys"))
                                    .on_click(cx.listener(
                                        move |view, _, window, cx| {
                                            view.open_table(id, open.clone(), window, cx);
                                        },
                                    )),
                                );
                            }
                            continue;
                        }
                        let schema_name = &group[0].schema;
                        let schema = if schema_name.is_empty() {
                            "Indexes".to_owned()
                        } else {
                            schema_name.clone()
                        };
                        let schema_node = Node::Schema(id, schema.clone());
                        let toggle = schema_node.clone();
                        let open = !needle.is_empty()
                            || !self
                                .explorer
                                .collapsed_schemas
                                .contains(&(id, schema.clone()));
                        children = children.child(
                            self.tree_row(
                                SharedString::from(format!("database-schema-{id}-{schema}")),
                                schema_node,
                                1,
                                Some(open),
                                theme,
                                window,
                                cx,
                            )
                            .child(chevron(open, theme))
                            .child(icon("folder", 15., theme.muted))
                            .child(label(schema.clone()))
                            .on_click(cx.listener(
                                move |view, _, window, cx| {
                                    view.toggle_node(&toggle, window, cx);
                                },
                            )),
                        );
                        if open {
                            let mut rows = branch(theme);
                            if self.server_engine(id) == Some(postgres::Engine::Postgres) {
                                for kind in [Kind::Tables, Kind::Views] {
                                    rows = rows.children(self.group(
                                        (id, Some(schema.clone()), kind),
                                        group.iter().map(|relation| {
                                            (
                                                relation.qualified(),
                                                relation.name.as_str(),
                                                relation.view,
                                            )
                                        }),
                                        needle,
                                        theme,
                                        window,
                                        cx,
                                    ));
                                }
                            } else {
                                for relation in relations {
                                    rows = rows.child(self.relation(
                                        id,
                                        (relation.qualified(), &relation.name, relation.view),
                                        theme,
                                        window,
                                        cx,
                                    ));
                                }
                            }
                            children = children.child(rows);
                        }
                    }
                }
                if needle.is_empty() && self.server_engine(id) == Some(postgres::Engine::Postgres) {
                    children = children.child(self.query_branch(
                        &Source::local(id),
                        None,
                        t("Query"),
                        1,
                        theme,
                        window,
                        cx,
                    ));
                }
                if catalog.truncated {
                    children =
                        children.child(empty(t("Showing the first 500 tables and views."), theme));
                }
                node = node.child(children);
            }
        }
        node
    }

    #[allow(clippy::too_many_arguments)]
    fn query_branch(
        &self,
        source: &Source,
        folder: Option<i64>,
        title: &str,
        depth: usize,
        theme: Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let open = self.documents.open.contains(&(source.clone(), folder));
        let branch_id = SharedString::from(format!(
            "database-query-{}-{:?}-{folder:?}",
            source.owner, source.link
        ));
        let toggle = source.clone();
        let menu = source.clone();
        let create = source.clone();
        let new_folder = source.clone();
        let owner = source.owner;
        let can_link = self.writable
            && source.link.is_none()
            && folder.is_none()
            && !self.documents.links.contains_key(&owner);
        let file_icon = mix(0xffc21a, theme.warning, 0.58);
        let entry = folder.map(|id| FileEntry {
            id,
            kind: FileKind::Folder,
        });
        let line = self
            .tree_row(
                branch_id.clone(),
                Node::Queries(source.clone(), folder),
                depth,
                Some(open),
                theme,
                window,
                cx,
            )
            .pr(px(if can_link {
                73.
            } else if folder.is_none() {
                50.
            } else {
                27.
            }))
            .child(chevron(open, theme))
            .child(icon(
                if folder.is_some() {
                    "folder"
                } else if source.link.is_some() {
                    "link-external"
                } else {
                    "database"
                },
                14.,
                if folder.is_none() && source.link.is_none() {
                    file_icon
                } else {
                    theme.secondary
                },
            ))
            .child(label(title.to_owned()))
            .on_click(cx.listener(move |view, _, window, cx| {
                view.file_command(FileCommand::Toggle(toggle.clone(), folder), window, cx);
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |view, event: &MouseDownEvent, window, cx| {
                    let items = view.file_items(&menu, entry);
                    view.open_menu(event.position, items, window, cx);
                }),
            );
        let menu = source.clone();
        let action_id = |action: &str| SharedString::from(format!("{branch_id}-{action}"));
        let mut actions = hover_actions(branch_id.clone(), false);
        if can_link {
            actions = actions.child(
                action(
                    action_id("link"),
                    "link-external",
                    t("Link folder…").into(),
                    theme,
                )
                .on_click(cx.listener(move |view, _, window, cx| {
                    cx.stop_propagation();
                    view.file_command(FileCommand::Link(owner), window, cx);
                })),
            );
        }
        if self.writable && folder.is_none() {
            actions = actions
                .child(
                    action(
                        action_id("new-folder"),
                        "new-folder",
                        t("New folder").into(),
                        theme,
                    )
                    .on_click(cx.listener(move |view, _, window, cx| {
                        cx.stop_propagation();
                        view.file_command(
                            FileCommand::NewFolder(new_folder.clone(), folder),
                            window,
                            cx,
                        );
                    })),
                )
                .child(
                    action(action_id("add"), "plus", t("New query").into(), theme).on_click(
                        cx.listener(move |view, _, window, cx| {
                            cx.stop_propagation();
                            view.file_command(
                                FileCommand::Create(create.clone(), folder, None),
                                window,
                                cx,
                            );
                        }),
                    ),
                );
        } else {
            actions = actions.child(
                action(
                    action_id("menu"),
                    "ellipsis",
                    tf("Actions for {0}", &[title]),
                    theme,
                )
                .on_click(cx.listener(
                    move |view, event: &ClickEvent, window, cx| {
                        cx.stop_propagation();
                        let items = view.file_items(&menu, entry);
                        view.open_menu(event.position(), items, window, cx);
                    },
                )),
            );
        }
        let row = div().relative().group(branch_id).child(line).child(actions);
        let mut node = div().flex().flex_col().child(row);
        if !open {
            return node;
        }
        let mut children = branch(theme);
        if let Some(workspace) = self.documents.snapshots.get(source) {
            for child in workspace
                .folders
                .iter()
                .filter(|child| child.parent_id == folder)
            {
                children = children.child(self.query_branch(
                    source,
                    Some(child.id),
                    &child.name,
                    depth + 1,
                    theme,
                    window,
                    cx,
                ));
            }
            for file in workspace
                .notes
                .iter()
                .filter(|file| file.folder_id == folder)
            {
                let id = file.id;
                let open_file = source.clone();
                let menu = source.clone();
                let entry = Some(FileEntry {
                    id,
                    kind: FileKind::Note,
                });
                let row = SharedString::from(format!(
                    "database-file-{}-{:?}-{id}",
                    source.owner, source.link
                ));
                let extra = source.clone();
                let selected = self
                    .active
                    .and_then(|tab| self.query(tab))
                    .and_then(|query| query.file.as_ref())
                    .is_some_and(|file| file.source == *source && file.note.id == id);
                let line = self
                    .tree_row(
                        row.clone(),
                        Node::SqlFile(source.clone(), id),
                        depth + 1,
                        None,
                        theme,
                        window,
                        cx,
                    )
                    .pl(px(ICON_START))
                    .pr(px(27.))
                    .when(selected, |line| {
                        line.bg(rgb(theme.accent_soft))
                            .text_color(rgb(theme.accent))
                    })
                    .child(icon("database", 14., file_icon))
                    .child(label(file.title.clone()))
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.file_command(FileCommand::Open(open_file.clone(), id), window, cx);
                    }))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |view, event: &MouseDownEvent, window, cx| {
                            let items = view.file_items(&menu, entry);
                            view.open_menu(event.position, items, window, cx);
                        }),
                    );
                let actions = hover_actions(row.clone(), false).child(
                    action(
                        SharedString::from(format!("{row}-actions")),
                        "ellipsis",
                        tf("Actions for {0}", &[&file.title]),
                        theme,
                    )
                    .on_click(cx.listener(
                        move |view, event: &ClickEvent, window, cx| {
                            cx.stop_propagation();
                            let items = view.file_items(&extra, entry);
                            view.open_menu(event.position(), items, window, cx);
                        },
                    )),
                );
                children = children.child(div().relative().group(row).child(line).child(actions));
            }
        }
        if source.link.is_none() && folder.is_none() {
            if let Some(link) = self.documents.links.get(&source.owner) {
                let source = Source {
                    owner: source.owner,
                    link: Some(link.id.clone()),
                };
                children = children.child(self.query_branch(
                    &source,
                    None,
                    link.name(),
                    depth + 1,
                    theme,
                    window,
                    cx,
                ));
            }
            if let Some(error) = &self.documents.error {
                node = node.child(
                    empty(&rakit_core::i18n::translate(error), theme).text_color(rgb(theme.error)),
                );
            }
        }
        if folder.is_none() && self.documents.error.is_none() {
            if self.documents.busy && !self.documents.snapshots.contains_key(source) {
                children = children.child(empty(t("Loading…"), theme));
            } else if self
                .documents
                .snapshots
                .get(source)
                .is_some_and(|workspace| workspace.notes.is_empty() && workspace.folders.is_empty())
                && (source.link.is_some() || !self.documents.links.contains_key(&source.owner))
            {
                children = children.child(empty(t("No query files"), theme));
            }
        }
        node.child(children)
    }

    /// The Tables or Views group; `None` while a search leaves it empty.
    fn group<'a>(
        &self,
        scope_key: GroupKey,
        relations: impl Iterator<Item = (String, &'a str, bool)>,
        needle: &str,
        theme: Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let (profile, schema, kind) = &scope_key;
        let (profile, kind) = (*profile, *kind);
        let depth = if schema.is_some() { 2 } else { 1 };
        let can_create = self.writable
            && !self.internal_profile(profile)
            && (schema.is_none() || self.postgres_passwords.contains_key(&profile));
        let view_kind = kind == Kind::Views;
        let [title, refresh, filtering, none, no_match] = match kind {
            Kind::Tables => [
                "Tables",
                "Refresh tables",
                "Filter tables",
                "No tables",
                "No matching tables",
            ],
            Kind::Views => [
                "Views",
                "Refresh views",
                "Filter views",
                "No views",
                "No matching views",
            ],
        };
        let scope: Vec<_> = relations
            .filter(|(_, name, view)| {
                *view == view_kind
                    && (needle.is_empty()
                        || match schema {
                            Some(schema) => {
                                format!("{schema}.{name}").to_lowercase().contains(needle)
                            }
                            None => name.to_lowercase().contains(needle),
                        })
            })
            .collect();
        if !needle.is_empty() && scope.is_empty() {
            return None;
        }
        let filter = self.explorer.filters.get(&scope_key);
        let typed = filter
            .map(|filter| filter.input.read(cx).value().trim().to_lowercase())
            .unwrap_or_default();
        let matches: Vec<_> = scope
            .into_iter()
            .filter(|relation| relation.1.to_lowercase().contains(&typed))
            .collect();
        let searching = self.explorer.search.is_some() && !needle.is_empty();
        let open = searching || (view_kind == self.explorer.flipped.contains(&scope_key));
        let key = match schema {
            Some(schema) => format!("database-group-{profile}-{schema:?}-{view_kind}"),
            None => format!("database-group-{profile}-{view_kind}"),
        };
        let group = SharedString::from(key.clone());
        let toggle = Node::Group(scope_key.clone());
        let line = self
            .tree_row(
                group.clone(),
                toggle.clone(),
                depth,
                Some(open),
                theme,
                window,
                cx,
            )
            .pr(px(if can_create { 95. } else { 73. }))
            .child(chevron(open, theme))
            .child(icon("list-flat", 15., theme.muted))
            .child(label(t(title)))
            .child(meta(format!("({})", matches.len()), theme))
            .on_click(cx.listener(move |view, _, window, cx| {
                view.toggle_node(&toggle, window, cx);
            }));
        let filter_key = scope_key.clone();
        let actions = hover_actions(group.clone(), filter.is_some())
            .child(
                action(
                    SharedString::from(format!("{key}-refresh")),
                    "refresh",
                    t(refresh).to_owned(),
                    theme,
                )
                .on_click(cx.listener(move |view, _, _, cx| view.open_catalog(profile, cx))),
            )
            .child(
                action(
                    SharedString::from(format!("{key}-filter")),
                    "list-filter",
                    t(filtering).to_owned(),
                    theme,
                )
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.toggle_group_filter(filter_key.clone(), window, cx)
                })),
            );
        let actions = actions.when(can_create, |actions| {
            actions.child(
                action(
                    SharedString::from(format!("{key}-create")),
                    "plus",
                    t(if view_kind {
                        "Create view"
                    } else {
                        "Create table"
                    })
                    .to_owned(),
                    theme,
                )
                .on_click(cx.listener(move |view, _, window, cx| {
                    if view_kind {
                        view.explorer.flipped.insert(scope_key.clone());
                    } else {
                        view.explorer.flipped.remove(&scope_key);
                    }
                    view.create_relation(profile, scope_key.1.as_deref(), view_kind, window, cx);
                })),
            )
        });
        let mut node = div()
            .flex()
            .flex_col()
            .child(div().relative().group(group).child(line).child(actions));
        if !open {
            return Some(node);
        }
        let mut children = branch(theme);
        if let Some(filter) = filter {
            children =
                children.child(div().mx(px(6.)).mt(px(5.)).mb(px(2.)).child(
                    Input::new(&filter.input).small().prefix(icon(
                        "list-filter",
                        13.,
                        theme.secondary,
                    )),
                ));
        }
        if matches.is_empty() {
            children = children.child(empty(
                t(if typed.is_empty() { none } else { no_match }),
                theme,
            ));
        }
        for relation in matches {
            children = children.child(self.relation(profile, relation, theme, window, cx));
        }
        node = node.child(children);
        Some(node)
    }

    fn relation(
        &self,
        profile: i64,
        (name, title, is_view): (String, &str, bool),
        theme: Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        if self.server_engine(profile) == Some(postgres::Engine::MongoDB) {
            let open = name.clone();
            return div().child(
                self.tree_row(
                    SharedString::from(format!("database-mongo-{profile}-{name}")),
                    Node::Relation(profile, name),
                    2,
                    None,
                    theme,
                    window,
                    cx,
                )
                .child(icon(
                    if is_view { "eye" } else { "table" },
                    15.,
                    theme.muted,
                ))
                .child(label(title.to_owned()))
                .on_click(cx.listener(
                    move |view, event: &ClickEvent, window, cx| {
                        if event.click_count() == 2 {
                            view.open_table(profile, open.clone(), window, cx);
                        }
                    },
                )),
            );
        }
        let key = format!("database-relation-{profile}-{name}");
        let group = SharedString::from(key.clone());
        let depth = if self.server_engine(profile) == Some(postgres::Engine::Postgres) {
            3
        } else {
            2
        };
        let details = self.explorer.expanded.get(&(profile, name.clone()));
        let current = self.relation_at(self.last_relation_tab) == Some((profile, name.as_str()));
        let node = Node::Relation(profile, name.clone());
        let focused =
            self.explorer.cursor.as_ref() == Some(&node) && self.explorer.focus.is_focused(window);
        let (open_name, menu_name, expand_name, structure_name, data_name, sql_name) = (
            name.clone(),
            name.clone(),
            name.clone(),
            name.clone(),
            name.clone(),
            name.clone(),
        );
        let line = self
            .tree_row(
                group.clone(),
                node,
                depth,
                Some(details.is_some()),
                theme,
                window,
                cx,
            )
            .pl(px(ICON_START))
            .when(focused, |line| line.pr(px(73.)))
            .group_hover(group.clone(), |line| line.pr(px(73.)))
            .when(current, |line| {
                line.bg(rgb(theme.accent_soft)).text_color(rgb(theme.text))
            })
            .child(icon(
                if is_view { "eye" } else { "table" },
                15.,
                theme.muted,
            ))
            .child(label(title.to_owned()))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |view, event: &MouseDownEvent, window, cx| {
                    let items = view.relation_items(profile, &menu_name);
                    view.open_menu(event.position, items, window, cx);
                }),
            )
            // A single click only focuses; a double click or Enter opens.
            .on_click(cx.listener(move |view, event: &ClickEvent, window, cx| {
                if event.click_count() == 2 {
                    view.open_table(profile, open_name.clone(), window, cx);
                }
            }));
        let expand = div()
            .id(SharedString::from(format!("{key}-expand")))
            .absolute()
            .left_0()
            .top_0()
            .bottom_0()
            .w(px(ICON_START))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .tooltip({
                let hint = SharedString::from(tf(
                    if details.is_some() {
                        "Collapse {0}"
                    } else {
                        "Expand {0}"
                    },
                    &[title],
                ));
                move |window, cx| {
                    gpui_kit::component::tooltip::Tooltip::new(hint.clone()).build(window, cx)
                }
            })
            .child(chevron(details.is_some(), theme))
            .on_click(cx.listener(move |view, _, _, cx| {
                cx.stop_propagation();
                view.toggle_relation(profile, expand_name.clone(), cx);
            }));
        let editable = self.can_edit_schema(profile, &name);
        let actions = hover_actions(group.clone(), focused)
            .child(
                action(
                    SharedString::from(format!("{key}-structure")),
                    if editable { "pencil" } else { "symbol-field" },
                    t(if editable {
                        "Edit table…"
                    } else {
                        "View structure"
                    })
                    .to_owned(),
                    theme,
                )
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.command(
                        if editable {
                            Command::EditTable(profile, structure_name.clone())
                        } else {
                            Command::Structure(profile, structure_name.clone())
                        },
                        window,
                        cx,
                    )
                })),
            )
            .child(
                action(
                    SharedString::from(format!("{key}-data")),
                    "list-flat",
                    t("Open data").to_owned(),
                    theme,
                )
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.command(Command::Data(profile, data_name.clone()), window, cx)
                })),
            )
            .when(
                self.server_engine(profile)
                    .is_none_or(|engine| !engine.search()),
                |actions| {
                    actions.child(
                        action(
                            SharedString::from(format!("{key}-sql")),
                            "file-code",
                            t("Open in SQL editor").to_owned(),
                            theme,
                        )
                        .on_click(cx.listener(
                            move |view, _, window, cx| {
                                view.command(Command::Select(profile, sql_name.clone()), window, cx)
                            },
                        )),
                    )
                },
            );
        let mut node = div().flex().flex_col().child(
            div()
                .relative()
                .group(group)
                .child(line)
                .child(expand)
                .child(actions),
        );
        if let Some(details) = details {
            node = node.child(match details {
                Details::Loading => {
                    branch(theme).child(empty(t("Loading table structure…"), theme))
                }
                Details::Failed(error) => branch(theme).child(
                    empty(&rakit_core::i18n::translate(error), theme).text_color(rgb(theme.error)),
                ),
                Details::Ready(structure) => {
                    self.relation_details(profile, &name, structure, depth, theme, window, cx)
                }
            });
        }
        node
    }

    fn relation_details(
        &self,
        profile: i64,
        relation: &str,
        structure: &sqlite::Structure,
        depth: usize,
        theme: Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        // (glyph, name, type, primary key)
        type Entry = (&'static str, String, Option<String>, bool);
        let columns: Vec<Entry> = structure
            .columns
            .iter()
            .map(|column| {
                let declared = if column.data_type.is_empty() {
                    t("Not declared").to_owned()
                } else {
                    column.data_type.clone()
                };
                let glyph = if column.primary_key {
                    "key"
                } else {
                    "symbol-field"
                };
                (
                    glyph,
                    column.name.clone(),
                    Some(declared),
                    column.primary_key,
                )
            })
            .collect();
        let named = |names: Vec<&String>, glyph: &'static str| -> Vec<Entry> {
            names
                .into_iter()
                .map(|name| (glyph, name.clone(), None, false))
                .collect()
        };
        let indexes = structure.indexes.iter().map(|index| &index.name).collect();
        let triggers = structure
            .triggers
            .iter()
            .map(|trigger| &trigger.name)
            .collect();
        let mut node = branch(theme);
        for (title, glyph, entries, none, initially_open) in [
            ("Columns", "table", columns, "No columns", true),
            ("Indexes", "key", named(indexes, "key"), "No indexes", false),
            (
                "Triggers",
                "symbol-event",
                named(triggers, "symbol-event"),
                "No triggers",
                false,
            ),
        ] {
            let key = (profile, relation.to_owned(), title);
            let open = initially_open != self.explorer.subgroups.contains(&key);
            let id = format!("database-sub-{profile}-{relation}-{title}");
            node = node.child(
                self.tree_row(
                    SharedString::from(id.clone()),
                    Node::Sub(profile, relation.to_owned(), title),
                    depth + 1,
                    Some(open),
                    theme,
                    window,
                    cx,
                )
                .child(chevron(open, theme))
                .child(icon(glyph, 15., theme.muted))
                .child(label(t(title)))
                .on_click(cx.listener(move |view, _, _, cx| {
                    if !view.explorer.subgroups.remove(&key) {
                        view.explorer.subgroups.insert(key.clone());
                    }
                    cx.notify();
                })),
            );
            if !open {
                continue;
            }
            let mut children = branch(theme);
            if entries.is_empty() {
                children = children.child(empty(t(none), theme));
            }
            for (index, (glyph, name, declared, primary)) in entries.into_iter().enumerate() {
                let relation = relation.to_owned();
                children = children.child(
                    self.tree_row(
                        SharedString::from(format!("{id}-{index}")),
                        Node::Entry(profile, relation.clone(), title, index),
                        depth + 2,
                        None,
                        theme,
                        window,
                        cx,
                    )
                    .pl(px(ICON_START))
                    .child(icon(
                        glyph,
                        15.,
                        if primary { theme.success } else { theme.muted },
                    ))
                    .child(label(name))
                    .children(declared.map(|declared| meta(declared, theme).min_w_0().truncate()))
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.command(Command::Structure(profile, relation.clone()), window, cx)
                    })),
                );
            }
            node = node.child(children);
        }
        node
    }
}
