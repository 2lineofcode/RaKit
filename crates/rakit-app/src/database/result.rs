//! The result toolbar, status bar, and paging around the grid, ported from
//! RaKit's `DataGrid.tsx` (3cab6227), and what a grid shows of its data.

mod browse;
mod order;
mod status;
mod toolbar;

use super::{Command, Content, DatabaseView, menu::Item};
use crate::dropdown::{Dropdown, Picked};
use crate::icons::icon_button;
use crate::prefs::ui_text;
use crate::ui::badge;
use gpui::{prelude::*, *};
use gpui_kit::component::input::{Input, InputEvent, InputState, MoveDown};
use order::local_order;
use rakit_core::{
    database::sqlite::{self, Filter, Operator},
    i18n::{Language, language, t, tf},
    theme::Theme,
};
use std::{
    cell::{Cell, OnceCell, RefCell},
    collections::BTreeSet,
    mem::{Discriminant, discriminant},
    rc::Rc,
};

pub const PAGE_SIZES: [u32; 4] = [10, 25, 50, 100];

pub(super) fn format_count(count: impl Into<u64>) -> String {
    let digits = count.into().to_string();
    let separator = match language() {
        Language::English => ',',
        Language::Indonesian => '.',
    };
    let mut grouped = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, digit) in digits.chars().enumerate() {
        if index != 0 && (digits.len() - index).is_multiple_of(3) {
            grouped.push(separator);
        }
        grouped.push(digit);
    }
    grouped
}

/// Characters of a value that a cell and its tooltip show.
const PREVIEW: usize = 500;

/// A cell's one-line text and its tooltip, or `None` for NULL.
pub(super) type Preview = Option<(SharedString, SharedString)>;
/// (index, row number, cells) of a shown row.
pub(super) type PreviewRow = (usize, usize, Vec<Preview>);

fn preview(value: &str) -> (SharedString, SharedString) {
    let full: SharedString = match value.char_indices().nth(PREVIEW) {
        Some((end, _)) => format!("{}…", &value[..end]).into(),
        None => value.to_owned().into(),
    };
    let line = if full.contains(['\n', '\r']) {
        full.replace(['\n', '\r'], " ").into()
    } else {
        full.clone()
    };
    (line, full)
}

/// Everything the shown rows depend on.
#[derive(PartialEq)]
struct ShownKey {
    /// Where the loaded rows are, and how many.
    data: (usize, usize),
    needle: String,
    sort: Option<(String, bool)>,
    filters: Vec<(String, Discriminant<Operator>, String)>,
    offset: u32,
    size: u32,
    language: Language,
}

/// The filtered, sorted, and searched rows, kept between frames.
struct Shown {
    key: ShownKey,
    rows: Rc<Vec<(usize, usize)>>,
    offset: u32,
    total: Option<u64>,
    has_next: bool,
    preview: OnceCell<Rc<Vec<PreviewRow>>>,
}

/// What a grid keeps besides its data.
pub struct Grid {
    pub search: Entity<InputState>,
    _search: Subscription,
    page_sizes: Entity<Dropdown>,
    _page_sizes: Subscription,
    /// Indices into the loaded rows.
    pub selected: BTreeSet<usize>,
    /// (row, column) of the focused cell.
    pub active: Option<(usize, usize)>,
    pub filters: Vec<Filter>,
    pub sort: Option<sqlite::Sort>,
    pub offset: u32,
    pub size: u32,
    /// Widths of the columns named here.
    widths: (Vec<String>, Vec<f32>),
    pub focus: FocusHandle,
    pub scroll: UniformListScrollHandle,
    pub across: ScrollHandle,
    pub resizing: Cell<Option<(usize, f32)>>,
    /// The statement whose result was last scrolled to.
    statement: String,
    shown: RefCell<Option<Rc<Shown>>>,
}

pub const COLUMN: f32 = 180.;

impl Grid {
    pub(super) fn page_request(&self) -> rakit_core::database::PageRequest {
        rakit_core::database::PageRequest {
            offset: self.offset,
            size: self.size,
            sort: self.sort.clone(),
            filters: self.filters.clone(),
        }
    }

    pub fn new(window: &mut Window, cx: &mut Context<DatabaseView>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(t("Search this page")));
        let events = cx.subscribe(&search, |_, _, event, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        let page_sizes = cx.new(|cx| {
            let mut picker = Dropdown::new(Vec::new(), "Rows per page", 84., cx);
            picker.items = PAGE_SIZES.map(|size| size.to_string().into()).to_vec();
            picker
        });
        let page_events = cx.subscribe_in(
            &page_sizes,
            window,
            |view, source, &Picked(index), window, cx| {
                if let Some(&size) = PAGE_SIZES.get(index)
                    && let Some(id) = view.active
                    && view.grid_view(id, cx).is_some_and(|grid| {
                        grid.grid.page_sizes == *source && grid.grid.size != size
                    })
                {
                    view.command(Command::PageSize(id, size), window, cx);
                }
            },
        );
        Self {
            search,
            _search: events,
            page_sizes,
            _page_sizes: page_events,
            selected: BTreeSet::new(),
            active: None,
            filters: Vec::new(),
            sort: None,
            offset: 0,
            size: 100,
            widths: Default::default(),
            focus: cx.focus_handle(),
            scroll: Default::default(),
            across: Default::default(),
            resizing: Default::default(),
            statement: String::new(),
            shown: Default::default(),
        }
    }

    pub fn width(&self, columns: &[String], index: usize) -> f32 {
        if self.widths.0 == columns {
            self.widths.1.get(index).copied().unwrap_or(COLUMN)
        } else {
            COLUMN
        }
    }

    pub fn set_width(&mut self, columns: &[String], index: usize, width: f32) {
        if self.widths.0 != columns {
            self.widths = (columns.to_vec(), vec![COLUMN; columns.len()]);
        }
        if let Some(entry) = self.widths.1.get_mut(index) {
            *entry = width.clamp(100., 1200.).round();
        }
    }

    /// The loaded rows changed, so indices into them mean nothing now.
    pub fn reset_rows(&mut self) {
        self.selected.clear();
        self.active = None;
        self.shown.take();
    }

    /// Start at the top left again when a different statement's result arrives.
    pub(super) fn show_statement(&mut self, statement: &str) {
        if self.statement != statement {
            self.statement = statement.to_owned();
            self.across.set_offset(Point::default());
            self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        }
    }

    pub fn filtered(&self) -> bool {
        self.sort.is_some() || !self.filters.is_empty()
    }
}

/// What the grid of one tab currently shows.
pub struct View<'a> {
    pub grid: &'a Grid,
    pub data: &'a sqlite::Rows,
    /// Metadata and row snapshots when the result has a source table.
    pub page: Option<&'a sqlite::Page>,
    pub column_by_index: bool,
    writable: bool,
    /// Shown rows as (index into `data.rows`, row number).
    pub rows: Rc<Vec<(usize, usize)>>,
    shown: Rc<Shown>,
    pub offset: u32,
    pub total: Option<u64>,
    pub has_next: bool,
    pub needle: String,
}

impl View<'_> {
    /// The text of the shown cells, built once for the shown rows.
    pub(super) fn previews(&self) -> Rc<Vec<PreviewRow>> {
        self.shown
            .preview
            .get_or_init(|| {
                Rc::new(
                    self.rows
                        .iter()
                        .map(|&(index, number)| {
                            let values = self.data.rows[index]
                                .iter()
                                .map(|value| value.as_deref().map(preview))
                                .collect();
                            (index, number, values)
                        })
                        .collect(),
                )
            })
            .clone()
    }

    pub fn column_info(&self, column: usize) -> Option<&sqlite::Column> {
        self.page
            .and_then(|page| page.info.get(column))
            .or_else(|| self.data.info.get(column))
    }

    pub(super) fn export_indices(&self) -> Vec<usize> {
        let chosen = self.chosen();
        if !chosen.is_empty() {
            return chosen.into_iter().map(|(index, _)| index).collect();
        }
        if self.page.is_none() && self.needle.is_empty() {
            return local_order(self.data, self.grid);
        }
        self.rows.iter().map(|&(index, _)| index).collect()
    }

    pub fn page_number(&self) -> u32 {
        self.offset / self.grid.size + 1
    }

    /// Zero when the total is unknown.
    pub fn page_count(&self) -> u32 {
        self.total
            .map_or(0, |total| total.div_ceil(u64::from(self.grid.size)) as u32)
    }

    /// Selected and shown, in shown order.
    pub fn chosen(&self) -> Vec<(usize, usize)> {
        self.rows
            .iter()
            .copied()
            .filter(|(index, _)| self.grid.selected.contains(index))
            .collect()
    }
}
