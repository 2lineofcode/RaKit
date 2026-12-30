//! The connection tree, ported from RaKit's `DatabaseExplorer.tsx` and the
//! explorer rules of `database-workspace.css` (3cab6227).

mod files;
mod navigation;
mod profiles;
mod relations;
mod rows;
#[cfg(test)]
mod tests;

use super::files::FileCommand;
use super::{Catalog, Command, DatabaseView, menu::Item};
use crate::icons::{icon, icon_button};
use crate::prefs::ui_text;
use gpui::{prelude::*, *};
use gpui_kit::component::input::{Enter, InputEvent, InputState, MoveDown, MoveUp};
use rakit_core::{
    database::query_files::Source,
    notes::{Item as FileEntry, Kind as FileKind},
};
use rakit_core::{
    database::{Profile, postgres, sqlite},
    i18n::{t, tf},
    theme::Theme,
};
use rows::*;
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    rc::Rc,
    sync::{Arc, LazyLock},
};

/// The tree indent and the column where a row's icon starts.
const STEP: f32 = 12.;
const ICON_START: f32 = 25.;

static SQLITE_LOGO: LazyLock<Arc<Image>> = LazyLock::new(|| {
    Arc::new(Image::from_bytes(
        ImageFormat::Svg,
        include_bytes!("../../assets/icons/driver-sqlite.svg").to_vec(),
    ))
});

static POSTGRES_LOGO: LazyLock<Arc<Image>> = LazyLock::new(|| {
    Arc::new(Image::from_bytes(
        ImageFormat::Svg,
        include_bytes!("../../assets/icons/driver-postgresql.svg").to_vec(),
    ))
});

/// The mark of a connection: SQLite for a file (`None`) or the PostgreSQL elephant.
pub fn driver_logo(engine: Option<postgres::Engine>, size: f32) -> AnyElement {
    let image = match engine {
        None => SQLITE_LOGO.clone(),
        Some(postgres::Engine::Postgres) => POSTGRES_LOGO.clone(),
    };
    img(image).flex_none().size(px(size)).into_any_element()
}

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
    pub(super) hidden: bool,
    pub(super) slot: crate::motion::Reveal,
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
            hidden: false,
            slot: Default::default(),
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

impl DatabaseView {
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
            .p(px(6.))
            .flex()
            .flex_col()
            .gap(px(1.))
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
                    .child(crate::ui::text_field(
                        &search.input,
                        t("Filter database objects"),
                        Some("search"),
                        Vec::new(),
                        window,
                        cx,
                        theme,
                    ))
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
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(2.))
            .min_h(px(40.))
            .pr(px(6.))
            .border_b_1()
            .border_color(rgb(theme.line))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .pl(px(12.))
                    .text_size(ui_text(13.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(theme.heading))
                    .child(t("Database")),
            )
            .child(
                crate::ui::icon_toggle(
                    "database-filter",
                    "search",
                    t("Filter database objects"),
                    searching,
                    theme,
                )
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
}
