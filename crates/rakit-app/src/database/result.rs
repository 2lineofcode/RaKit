//! The result toolbar, status bar, and paging around the grid, ported from
//! RaKit's `DataGrid.tsx` (3cab6227), and what a grid shows of its data.

use super::{Command, Content, DatabaseView, menu::Item};
use crate::icons::icon_button;
use crate::prefs::ui_text;
use crate::ui::badge;
use gpui::{prelude::*, *};
use gpui_kit::component::{
    Icon, IndexPath, Sizable, WindowExt,
    input::{Input, InputEvent, InputState, MoveDown},
    notification::Notification,
    select::{SearchableVec, Select, SelectEvent, SelectState},
};
use num_bigint::BigInt;
#[cfg(target_os = "macos")]
use objc2_foundation::{NSLocale, NSRange, NSString, NSStringCompareOptions};
use rakit_core::{
    database::sqlite::{self, Filter, Operator},
    i18n::{Language, language, t, tf},
    theme::Theme,
};
use std::{
    cell::{Cell, OnceCell, RefCell},
    cmp::Ordering,
    collections::BTreeSet,
    mem::{Discriminant, discriminant},
    rc::Rc,
};

pub const PAGE_SIZES: [u32; 4] = [10, 25, 50, 100];
pub(super) type PageSizes = SearchableVec<SharedString>;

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
    pub(super) page_sizes: Entity<SelectState<PageSizes>>,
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
    pub fn new(window: &mut Window, cx: &mut Context<DatabaseView>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(t("Search this page")));
        let events = cx.subscribe(&search, |_, _, event, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        let page_sizes = cx.new(|cx| {
            SelectState::new(
                SearchableVec::new(PAGE_SIZES.map(|size| size.to_string().into()).to_vec()),
                Some(IndexPath::new(PAGE_SIZES.len() - 1)),
                window,
                cx,
            )
        });
        let page_events = cx.subscribe_in(
            &page_sizes,
            window,
            |view, source, event: &SelectEvent<PageSizes>, window, cx| {
                if let SelectEvent::Confirm(Some(value)) = event
                    && let Ok(size) = value.parse::<u32>()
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

struct Decimal {
    sign: i8,
    order: BigInt,
    digits: String,
}

impl Decimal {
    fn parse(value: &str) -> Option<Self> {
        let (mantissa, exponent) = value.split_once(['e', 'E']).unwrap_or((value, "0"));
        let exponent_digits = exponent.strip_prefix(['+', '-']).unwrap_or(exponent);
        if exponent_digits.is_empty() || !exponent_digits.bytes().all(|byte| byte.is_ascii_digit())
        {
            return None;
        }
        let exponent = exponent.parse::<BigInt>().ok()?;
        let unsigned = mantissa.strip_prefix(['+', '-']).unwrap_or(mantissa);
        let (whole, fraction) = unsigned.split_once('.').unwrap_or((unsigned, ""));
        if whole.is_empty() && fraction.is_empty()
            || !whole
                .bytes()
                .chain(fraction.bytes())
                .all(|byte| byte.is_ascii_digit())
        {
            return None;
        }
        let digits = format!("{whole}{fraction}");
        let digits = digits.trim_start_matches('0');
        let sign = if digits.is_empty() {
            0
        } else if mantissa.starts_with('-') {
            -1
        } else {
            1
        };
        Some(Self {
            sign,
            order: exponent + BigInt::from(digits.len()) - BigInt::from(fraction.len()),
            digits: digits.trim_end_matches('0').to_owned(),
        })
    }

    fn compare(&self, other: &Self) -> Ordering {
        self.sign.cmp(&other.sign).then_with(|| {
            let magnitude = self
                .order
                .cmp(&other.order)
                .then_with(|| self.digits.cmp(&other.digits));
            match self.sign {
                -1 => magnitude.reverse(),
                1 => magnitude,
                _ => Ordering::Equal,
            }
        })
    }
}

fn matches(value: &Option<String>, filter: &Filter) -> bool {
    match (filter.operator, value) {
        (Operator::IsNull, value) => value.is_none(),
        (Operator::IsNotNull, value) => value.is_some(),
        (_, None) => false,
        (Operator::Equals, Some(value)) => *value == filter.value,
        (Operator::Contains, Some(value)) => {
            value.to_lowercase().contains(&filter.value.to_lowercase())
        }
    }
}

/// A query result is already in memory, so it is filtered and sorted here.
/// Its filters and sort name columns by position, as names may repeat.
fn local_order(data: &sqlite::Rows, grid: &Grid) -> Vec<usize> {
    let cell = |row: usize, column: &str| {
        let column: usize = column.parse().ok()?;
        data.rows[row].get(column)
    };
    let mut order: Vec<_> = (0..data.rows.len())
        .filter(|&row| {
            grid.filters
                .iter()
                .all(|filter| cell(row, &filter.column).is_some_and(|value| matches(value, filter)))
        })
        .collect();
    if let Some(sort) = &grid.sort {
        let numeric: Option<Vec<_>> = (0..data.rows.len())
            .map(
                |row| match cell(row, &sort.column).and_then(Option::as_deref) {
                    Some(value) => Decimal::parse(value).map(Some),
                    None => Some(None),
                },
            )
            .collect();
        #[cfg(target_os = "macos")]
        let collator = numeric.is_none().then(|| {
            let code = match language() {
                Language::English => "en",
                Language::Indonesian => "id",
            };
            let locale = NSLocale::localeWithLocaleIdentifier(&NSString::from_str(code));
            let values: Vec<_> = (0..data.rows.len())
                .map(|row| {
                    cell(row, &sort.column)
                        .and_then(Option::as_deref)
                        .map(NSString::from_str)
                })
                .collect();
            (locale, values)
        });
        #[cfg(target_os = "linux")]
        let collator = numeric
            .is_none()
            .then(|| {
                let locale = match rakit_core::i18n::language() {
                    rakit_core::i18n::Language::English => icu_locale::locale!("en"),
                    rakit_core::i18n::Language::Indonesian => icu_locale::locale!("id"),
                };
                icu_collator::Collator::try_new(locale.into(), Default::default()).ok()
            })
            .flatten();
        order.sort_by(|&a, &b| {
            let left = cell(a, &sort.column).and_then(Option::as_deref);
            let right = cell(b, &sort.column).and_then(Option::as_deref);
            match (left, right) {
                (Some(_), Some(_)) => {
                    let order = if let Some(values) = &numeric {
                        values[a]
                            .as_ref()
                            .unwrap()
                            .compare(values[b].as_ref().unwrap())
                    } else {
                        #[cfg(target_os = "linux")]
                        {
                            collator.as_ref().map_or_else(
                                || left.cmp(&right),
                                |c| c.compare(left.unwrap(), right.unwrap()),
                            )
                        }
                        #[cfg(target_os = "macos")]
                        {
                            let (locale, values) = collator.as_ref().unwrap();
                            let left = values[a].as_ref().unwrap();
                            let right = values[b].as_ref().unwrap();
                            // The Objective-C API accepts any object, but this call always supplies an NSLocale.
                            Ordering::from(unsafe {
                                left.compare_options_range_locale(
                                    right,
                                    NSStringCompareOptions::empty(),
                                    NSRange::new(0, left.length()),
                                    Some(locale.as_ref()),
                                )
                            })
                        }
                    };
                    if sort.descending {
                        order.reverse()
                    } else {
                        order
                    }
                }
                (None, None) => Ordering::Equal,
                (None, Some(_)) => Ordering::Greater,
                (Some(_), None) => Ordering::Less,
            }
        });
    }
    order
}

impl DatabaseView {
    pub(super) fn sync_page_size(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(grid) = self.active.and_then(|id| self.grid_mut(id)) else {
            return;
        };
        let size = grid.size;
        let selector = &grid.page_sizes;
        let index = PAGE_SIZES
            .iter()
            .position(|&option| option == size)
            .map(IndexPath::new);
        let selected = selector
            .read(cx)
            .selected_value()
            .and_then(|value| value.parse::<u32>().ok());
        if selected != index.map(|_| size) {
            selector.update(cx, |select, cx| {
                select.set_selected_index(index, window, cx)
            });
        }
    }

    pub(super) fn grid_busy(&self, id: u64) -> bool {
        self.busy
            || self.tab_running(id)
            || self
                .query(id)
                .and_then(|query| query.file.as_ref())
                .is_some_and(|file| file.target_pending)
            || self
                .query_engine(id)
                .is_none_or(|engine| engine == rakit_core::database::postgres::Engine::Postgres)
                && self.tabs.iter().any(|tab| {
                    tab.id == id && tab.load.is_some() && matches!(tab.content, Content::Table(_))
                })
    }

    pub(super) fn grid_view(&self, id: u64, cx: &App) -> Option<View<'_>> {
        let tab = self.tabs.iter().find(|tab| tab.id == id)?;
        // A source that pages for itself has its offset, total, and next page.
        let (grid, data, page, paged) = match &tab.content {
            Content::Table(table) if !table.query.has_result() => {
                let page = table.page.as_ref()?;
                let paged = (table.page_offset, page.total, page.more);
                (&table.grid, &page.rows, Some(page), Some(paged))
            }
            _ if let Some(query) = self.query(id)
                && let Some(result) = &query.projected =>
            {
                let page = &result.page;
                let paged = (result.offset, page.total, page.more);
                (&query.grid, &page.rows, Some(page), Some(paged))
            }
            _ => {
                let query = self.query(id)?;
                (&query.grid, query.rows.as_ref()?, None, None)
            }
        };
        let needle = grid.search.read(cx).value().trim().to_lowercase();
        let key = ShownKey {
            data: (data.rows.as_ptr() as usize, data.rows.len()),
            needle: needle.clone(),
            sort: grid
                .sort
                .as_ref()
                .map(|sort| (sort.column.clone(), sort.descending)),
            filters: grid
                .filters
                .iter()
                .map(|filter| {
                    (
                        filter.column.clone(),
                        discriminant(&filter.operator),
                        filter.value.clone(),
                    )
                })
                .collect(),
            offset: paged.map_or(grid.offset, |paged| paged.0),
            size: grid.size,
            language: language(),
        };
        let cached = grid
            .shown
            .borrow()
            .as_ref()
            .filter(|shown| shown.key == key)
            .cloned();
        let shown = cached.unwrap_or_else(|| {
            let (order, offset, total, has_next): (Vec<usize>, _, _, _) = match paged {
                Some((offset, total, more)) => {
                    ((0..data.rows.len()).collect(), offset, total, more)
                }
                None => {
                    let order = local_order(data, grid);
                    let total = order.len() as u64;
                    let offset = grid.offset.min(total.saturating_sub(1) as u32);
                    let offset = offset - offset % grid.size;
                    let has_next = u64::from(offset + grid.size) < total;
                    let order = order
                        .into_iter()
                        .skip(offset as usize)
                        .take(grid.size as usize)
                        .collect();
                    (order, offset, Some(total), has_next)
                }
            };
            let rows = order
                .into_iter()
                .enumerate()
                .filter(|(_, index)| {
                    needle.is_empty()
                        || data.rows[*index].iter().any(|value| {
                            value
                                .as_ref()
                                .is_some_and(|value| value.to_lowercase().contains(&needle))
                        })
                })
                .map(|(position, index)| (index, offset as usize + position + 1))
                .collect();
            let shown = Rc::new(Shown {
                key,
                rows: Rc::new(rows),
                offset,
                total,
                has_next,
                preview: OnceCell::new(),
            });
            grid.shown.replace(Some(shown.clone()));
            shown
        });
        Some(View {
            grid,
            data,
            page,
            writable: self.writable && !self.grid_busy(id) && !self.internal_profile(tab.profile),
            column_by_index: self.query(id).is_some_and(|query| {
                query.rows.is_some()
                    || query
                        .projected
                        .as_ref()
                        .is_some_and(|result| result.postgres)
            }),
            rows: shown.rows.clone(),
            offset: shown.offset,
            total: shown.total,
            has_next: shown.has_next,
            needle,
            shown,
        })
    }

    pub(super) fn grid_mut(&mut self, id: u64) -> Option<&mut Grid> {
        Some(match &mut self.tab(id)?.content {
            Content::Table(table) => {
                if !table.query.has_result() {
                    &mut table.grid
                } else {
                    &mut table.query.grid
                }
            }
            Content::Query(query) => &mut query.grid,
            Content::Diagram(_) => return None,
        })
    }

    /// Change the filters, sort, or page of a grid, reading a table again.
    pub(super) fn browse(
        &mut self,
        id: u64,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut Grid),
    ) {
        if self.grid_busy(id) {
            return;
        }
        let Some(grid) = self.grid_mut(id) else {
            return;
        };
        change(grid);
        grid.reset_rows();
        grid.scroll.scroll_to_item(0, ScrollStrategy::Top);
        // A query result is already in memory.
        if self.query(id).is_some_and(|query| query.rows.is_none()) {
            self.reload(id, cx);
        }
        cx.notify();
    }

    pub(super) fn result_source(&self, id: u64) -> Option<&str> {
        let tab = self.tabs.iter().find(|tab| tab.id == id)?;
        if let Some(result) = self.query(id)?.projected.as_ref() {
            return Some(&result.table);
        }
        match &tab.content {
            Content::Table(table) => Some(&table.name),
            _ => None,
        }
    }

    pub(super) fn editable(&self, view: &View<'_>) -> bool {
        view.writable && view.page.is_some_and(|page| !page.fields.is_empty())
    }

    pub(super) fn can_add_row(&self, view: &View<'_>) -> bool {
        view.writable
            && view.page.is_some_and(|page| {
                page.postgres_writes
                    .as_ref()
                    .map_or(!page.fields.is_empty(), |writes| writes.add)
            })
    }

    pub(super) fn can_delete_row(&self, view: &View<'_>, index: usize) -> bool {
        view.writable
            && view.page.is_some_and(|page| {
                page.postgres_writes
                    .as_ref()
                    .map_or(!page.fields.is_empty(), |writes| writes.delete)
                    && page.snapshots.get(index).is_some_and(Option::is_some)
            })
    }

    pub(super) fn can_duplicate_row(&self, view: &View<'_>, index: usize) -> bool {
        view.writable
            && view.page.is_some_and(|page| {
                page.postgres_writes
                    .as_ref()
                    .map_or(!page.fields.is_empty(), |writes| writes.duplicate)
                    && page.snapshots.get(index).is_some_and(Option::is_some)
            })
    }

    fn internal(&self, id: u64) -> bool {
        self.tabs
            .iter()
            .find(|tab| tab.id == id)
            .is_some_and(|tab| self.internal_profile(tab.profile))
    }

    /// Whether the row at `index` can be changed.
    pub(super) fn row_editable(&self, view: &View<'_>, index: usize) -> bool {
        self.editable(view)
            && view
                .page
                .is_some_and(|page| page.snapshots.get(index).is_some_and(Option::is_some))
    }

    pub(super) fn toast(&self, message: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        window.push_notification(Notification::success(t(message)), cx);
    }

    pub(super) fn result_toolbar(
        &self,
        id: u64,
        view: &View<'_>,
        theme: Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let button = |name: &'static str, glyph: &'static str, label: &'static str| {
            icon_button(name, glyph, t(label), theme).size(px(26.))
        };
        let action = |name: &'static str, glyph: &'static str, label: &'static str, color| {
            crate::ui::action_button(name, glyph, t(label), color, theme)
        };
        let chosen = view.chosen();
        let edit_row = match chosen.as_slice() {
            [(index, _)] => Some(*index),
            // Not a row that the page search hides.
            [] => view
                .grid
                .active
                .map(|(row, _)| row)
                .filter(|row| view.rows.iter().any(|shown| shown.0 == *row)),
            _ => None,
        }
        .filter(|&index| self.row_editable(view, index));
        let deletable = !chosen.is_empty()
            && chosen
                .iter()
                .all(|&(index, _)| self.can_delete_row(view, index));
        let mut bar = div()
            .flex()
            .flex_none()
            .flex_wrap()
            .items_center()
            .gap(px(4.))
            .px(px(8.))
            .py(px(6.))
            .border_b_1()
            .border_color(rgb(theme.line))
            .text_size(ui_text(11.))
            .text_color(rgb(theme.muted))
            .child(
                div()
                    .w(px(220.))
                    .mr(px(4.))
                    .capture_action(cx.listener(move |this, _: &MoveDown, window, cx| {
                        if this.enter_grid(id, window, cx) {
                            cx.stop_propagation();
                        }
                    }))
                    .child(crate::ui::text_field_control(
                        Input::new(&view.grid.search).cleanable(true),
                        view.grid.search.focus_handle(cx).is_focused(window),
                        Some("search"),
                        Vec::new(),
                        theme,
                    )),
            )
            .child(
                button("database-reload", "refresh", "Reload")
                    .when(self.grid_busy(id), |button| button.opacity(0.35))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if !this.grid_busy(id) {
                            this.command(Command::Reload(id), window, cx);
                        }
                    })),
            );
        if self.can_add_row(view) {
            bar = bar.child(
                action("database-add-row", "plus", "Add row", theme.text).on_click(cx.listener(
                    move |this, _, window, cx| this.command(Command::AddRow(id), window, cx),
                )),
            );
        }
        if let Some(index) = edit_row {
            bar = bar.child(
                action("database-edit-row", "pencil", "Edit row", theme.text).on_click(
                    cx.listener(move |this, _, window, cx| {
                        this.command(Command::EditRow(id, index), window, cx)
                    }),
                ),
            );
        }
        if deletable {
            let rows: Vec<_> = chosen.clone();
            bar = bar.child(
                action("database-delete-rows", "trash", "Delete rows", theme.error).on_click(
                    cx.listener(move |this, _, window, cx| {
                        this.command(Command::DeleteRows(id, rows.clone()), window, cx)
                    }),
                ),
            );
        }
        let empty = view.rows.is_empty() || self.grid_busy(id);
        bar = bar.child(
            action(
                "database-result-actions",
                "cloud-download",
                "Export",
                theme.secondary,
            )
            .when(empty, |button| button.opacity(0.35))
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                let items = vec![
                    Item::new("Copy results", Command::CopyResults(id)).disabled(empty),
                    Item::new("Export results", Command::ExportResults(id))
                        .disabled(empty || this.result_export.is_some()),
                ];
                this.open_menu(event.position(), items, window, cx);
            })),
        );
        if view.grid.filtered() {
            bar = bar.child(
                action(
                    "database-reset",
                    "discard",
                    "Reset filters and sort",
                    theme.warning,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.browse(id, cx, |grid| {
                        grid.filters.clear();
                        grid.sort = None;
                        grid.offset = 0;
                    })
                })),
            );
        }
        if !chosen.is_empty() {
            let text = if chosen.len() == 1 {
                "{0} row selected"
            } else {
                "{0} rows selected"
            };
            bar = bar.child(
                badge(tf(text, &[&format_count(chosen.len() as u64)]), None, theme).ml(px(6.)),
            );
        }
        if self.internal(id) {
            bar = bar.child(
                div()
                    .id("database-read-only")
                    .tab_index(0)
                    .aria_label(t("RaKit's internal database is read-only here."))
                    .tooltip(|window, cx| {
                        crate::ui::tooltip(t("RaKit's internal database is read-only here."))
                            .build(window, cx)
                    })
                    .child(badge(t("Read-only").to_owned(), Some(theme.warning), theme)),
            );
        }
        bar
    }

    pub(super) fn result_status(
        &self,
        id: u64,
        view: &View<'_>,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        let count = view.rows.len();
        let offset = view.offset as usize;
        let range = if !view.needle.is_empty() {
            tf(
                "{0} matching rows on this page",
                &[&format_count(count as u64)],
            )
        } else if (offset > 0 || view.has_next) && count > 0 {
            tf(
                "Rows {0}–{1}",
                &[
                    &format_count((offset + 1) as u64),
                    &format_count((offset + count) as u64),
                ],
            )
        } else {
            tf("Rows shown: {0}", &[&format_count(count as u64)])
        };
        let elapsed = view.data.elapsed_ms;
        let tone = match elapsed {
            0..100 => theme.success,
            100..=1000 => theme.warning,
            _ => theme.error,
        };
        let mut status = div()
            .flex()
            .flex_none()
            .flex_wrap()
            .items_center()
            .gap(px(6.))
            .min_h(px(32.))
            .px(px(12.))
            .border_t_1()
            .border_color(rgb(theme.line))
            .text_size(ui_text(11.))
            .text_color(rgb(theme.muted))
            .child(badge(range, None, theme))
            .children(
                view.total
                    .map(|total| badge(tf("Total {0}", &[&format_count(total)]), None, theme)),
            )
            .child(badge(
                format!("{} ms", format_count(elapsed)),
                Some(tone),
                theme,
            ));
        if view.data.truncated {
            status = status.child(badge(
                t("Result truncated").to_owned(),
                Some(theme.warning),
                theme,
            ));
        }
        if view.data.more_columns {
            status = status.child(badge(
                t("Showing the first 128 columns").to_owned(),
                Some(theme.warning),
                theme,
            ));
        }
        let size = view.grid.size;
        let embedded = self
            .tabs
            .iter()
            .any(|tab| tab.id == id && matches!(tab.content, Content::Table(_)));
        let busy = self.grid_busy(id);
        let mut actions = div()
            .ml_auto()
            .flex()
            .flex_wrap()
            .justify_end()
            .items_center()
            .gap(px(6.));
        if !embedded || view.page.is_some() {
            actions = actions.child(
                div()
                    .debug_selector(|| "database-page-size-group".into())
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        div().flex_none().w(px(56.)).child(
                            Select::new(&view.grid.page_sizes)
                                .small()
                                .accessibility_label(t("Rows per page"))
                                .icon(Icon::empty().path("chevron-down"))
                                .placeholder(size.to_string())
                                .menu_width(px(64.))
                                .h(px(22.))
                                .text_size(ui_text(11.))
                                .disabled(busy),
                        ),
                    ),
            );
        }
        let pages = view.page_count();
        if pages > 1 || offset > 0 || view.has_next || (view.page.is_some() && pages == 1) {
            let current = view.page_number();
            let go =
                |name: &'static str, glyph: &'static str, label: &'static str, to: Option<u32>| {
                    icon_button(name, glyph, t(label), theme)
                        .size(px(23.))
                        .map(|button| match to {
                            Some(to) => button.on_click(cx.listener(move |this, _, _, cx| {
                                this.browse(id, cx, |grid| grid.offset = to)
                            })),
                            None => button.opacity(0.35),
                        })
                };
            let previous = go(
                "database-previous",
                "chevron-left",
                "Previous page",
                (!busy && view.offset > 0).then(|| view.offset.saturating_sub(size)),
            );
            let next = go(
                "database-next",
                "chevron-right",
                "Next page",
                (!busy && view.has_next).then(|| view.offset.saturating_add(size)),
            );
            let mut paging = div()
                .debug_selector(|| "database-page-navigation".into())
                .flex()
                .items_center()
                .gap(px(2.))
                .child(previous);
            if pages > 0 {
                let numbers = page_numbers(current, pages);
                for (index, &target) in numbers.iter().enumerate() {
                    if index > 0 && target > numbers[index - 1] + 1 {
                        paging = paging.child("…");
                    }
                    paging = paging.child(
                        div()
                            .id(("database-page", target as usize))
                            .flex()
                            .items_center()
                            .justify_center()
                            .min_w(px(24.))
                            .h(px(23.))
                            .px(px(4.))
                            .rounded(px(4.))
                            .cursor_pointer()
                            .tab_index(0)
                            .text_size(ui_text(12.))
                            .map(|link| {
                                if target == current {
                                    link.bg(rgb(theme.accent_soft))
                                        .text_color(rgb(theme.accent))
                                } else {
                                    link.text_color(rgb(theme.secondary))
                                        .hover(|link| link.bg(rgb(theme.raised)))
                                }
                            })
                            .child(format_count(target))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if !busy && target != current {
                                    this.browse(id, cx, |grid| grid.offset = (target - 1) * size)
                                }
                            })),
                    );
                }
            } else {
                paging = paging.child(tf("Page {0}", &[&format_count(current)]));
            }
            actions = actions.child(paging.child(next));
        }
        status.child(actions)
    }
}

/// All pages up to seven; otherwise the ends and three around the current one.
fn page_numbers(current: u32, count: u32) -> Vec<u32> {
    if count <= 7 {
        return (1..=count).collect();
    }
    let middle = current.min(count - 1).max(2);
    let mut numbers = vec![1, middle - 1, middle, middle + 1, count];
    numbers.dedup();
    numbers
}

#[cfg(test)]
mod tests {
    use super::page_numbers;

    #[test]
    fn page_numbers_keep_the_ends() {
        assert_eq!(page_numbers(1, 3), [1, 2, 3]);
        assert_eq!(page_numbers(1, 20), [1, 2, 3, 20]);
        assert_eq!(page_numbers(10, 20), [1, 9, 10, 11, 20]);
        assert_eq!(page_numbers(20, 20), [1, 18, 19, 20]);
    }
}
