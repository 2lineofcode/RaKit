//! Modal dialogs, laid out as RaKit's `.database-dialog`: rename and remove a
//! connection, filter a column, copy or export results, and the row dialogs of
//! `GridDialog.tsx`, `CellEditor.tsx`, and `RowChangeDialog.tsx` (3cab6227).

use super::{
    Catalog, Command, DatabaseView, PostgresJob,
    edit::{Form, Kind, value_text},
    menu::Item,
    wizard::Wizard,
};
use crate::icons::icon_button;
use crate::motion::Motion;
use crate::prefs::ui_text;
use crate::ui::{
    self, Enabled as _, Kind as Tone, dialog as dialog_panel, dialog_button, dialog_footer,
    dialog_title,
};
use gpui::{prelude::*, *};
use gpui_kit::component::{
    Sizable,
    input::{Enter, InputEvent, InputState, Textarea, TextareaState},
    label::Label,
};
use rakit_core::{
    database::{
        self, export, postgres,
        sqlite::{self, Filter, Operator, edit},
    },
    i18n::{t, tf},
    theme::Theme,
};
use std::{
    path::PathBuf,
    sync::{Arc, atomic::AtomicBool},
};

pub enum Dialog {
    QueryFile(super::files::Form),
    Snippets(super::snippets::Library),
    PostgresPassword {
        profile: i64,
        label: String,
        target: postgres::Target,
        input: Entity<InputState>,
        _events: Subscription,
        connect: Option<Task<()>>,
        remember: bool,
    },
    Rename {
        profile: i64,
        input: Entity<InputState>,
        _events: Subscription,
    },
    Remove {
        profile: i64,
        label: String,
    },
    Filter {
        tab: u64,
        column: String,
        name: String,
        operator: Operator,
        input: Entity<InputState>,
        applied: bool,
        _events: Subscription,
    },
    Results {
        tab: u64,
        copy: bool,
        format: export::Format,
    },
    Details {
        tab: u64,
        number: usize,
        fields: Vec<(String, Option<String>)>,
    },
    Cell {
        tab: u64,
        target: super::edit::RowTarget,
        name: String,
        number: usize,
        input: Entity<TextareaState>,
        original: Option<String>,
        snapshot: edit::Row,
        nullable: bool,
        null: bool,
        _events: Subscription,
    },
    Row(Form),
    Wizard(Box<Wizard>),
    Schema(Box<super::schema::Schema>),
    SqlAi(Box<super::ai::SqlAi>),
    Write {
        tab: u64,
        path: Option<PathBuf>,
        sql: String,
        label: String,
        flag: Arc<AtomicBool>,
    },
    Delete {
        tab: u64,
        target: super::edit::RowTarget,
        rows: Vec<edit::Row>,
        numbers: Vec<usize>,
    },
}

const OPERATORS: [(Operator, &str); 4] = [
    (Operator::Contains, "Contains"),
    (Operator::Equals, "Equals"),
    (Operator::IsNull, "Is NULL"),
    (Operator::IsNotNull, "Is not NULL"),
];

const FORMATS: [(export::Format, &str); 4] = [
    (export::Format::Csv, "Comma-separated values"),
    (export::Format::Tsv, "Tab-separated values for spreadsheets"),
    (export::Format::Json, "Structured data"),
    (export::Format::Markdown, "Table for docs and notes"),
];

const CELL_TEXT: &str = "Cell text must be at most 16 KiB without NUL characters.";

/// RaKit's `CellEditor` limit.
fn valid_cell(text: &str) -> bool {
    text.len() <= 16 * 1024 && !text.contains('\0')
}

fn note(text: String, theme: Theme) -> Div {
    div()
        .text_size(ui_text(11.))
        .text_color(rgb(theme.muted))
        .child(text)
}

fn field_label(text: &'static str, theme: Theme) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(4.))
        .text_size(ui_text(11.))
        .text_color(rgb(theme.secondary))
        .child(t(text))
}

fn can_generate_uuid(name: &str, data_type: &str) -> bool {
    let data_type = data_type.trim().to_ascii_lowercase();
    if data_type == "uuid" {
        return true;
    }
    if !name.eq_ignore_ascii_case("id") && !name.eq_ignore_ascii_case("uuid") {
        return false;
    }
    if matches!(
        data_type.as_str(),
        "text" | "clob" | "varchar" | "nvarchar" | "character varying"
    ) {
        return true;
    }
    let Some((kind, length)) = data_type
        .strip_suffix(')')
        .and_then(|value| value.split_once('('))
    else {
        return false;
    };
    let length = length.trim();
    matches!(
        kind.trim_end(),
        "varchar" | "nvarchar" | "character varying" | "char" | "character" | "nchar"
    ) && length.bytes().all(|digit| digit.is_ascii_digit())
        && length.parse::<usize>().is_ok_and(|length| length >= 36)
}

impl DatabaseView {
    pub(super) fn show(&mut self, dialog: Dialog, cx: &mut Context<Self>) {
        self.dialog = Some(dialog);
        self.dialog_error = None;
        cx.notify();
    }

    /// For a dialog without a field: take the focus so Escape reaches it.
    fn show_focused(&mut self, dialog: Dialog, window: &mut Window, cx: &mut Context<Self>) {
        self.dialog_focus.focus(window, cx);
        self.show(dialog, cx);
    }

    fn label(&self, profile: i64) -> Option<String> {
        self.profiles
            .iter()
            .find(|entry| entry.id == profile)
            .map(|entry| entry.label.clone())
    }

    fn submit_on_enter(
        input: &Entity<InputState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Subscription {
        cx.subscribe_in(input, window, |view, _, event, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                view.submit_dialog(window, cx);
            }
        })
    }

    pub(super) fn open_postgres_password(
        &mut self,
        profile: i64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy || self.dialog.is_some() {
            return;
        }
        let Some(entry) = self.profiles.iter().find(|entry| entry.id == profile) else {
            return;
        };
        let Some(target) = entry.postgres.clone() else {
            return;
        };
        let label = entry.label.clone();
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t("Enter the database password"))
                .masked(true)
        });
        let events = Self::submit_on_enter(&input, window, cx);
        input.focus_handle(cx).focus(window, cx);
        self.show(
            Dialog::PostgresPassword {
                profile,
                label,
                target,
                input,
                _events: events,
                connect: None,
                remember: true,
            },
            cx,
        );
    }

    pub(super) fn start_rename(
        &mut self,
        profile: i64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(label) = self.label(profile) else {
            return;
        };
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(t("Local shop")));
        input.update(cx, |input, cx| input.insert(label, window, cx));
        let events = Self::submit_on_enter(&input, window, cx);
        input.focus_handle(cx).focus(window, cx);
        self.show(
            Dialog::Rename {
                profile,
                input,
                _events: events,
            },
            cx,
        );
    }

    pub(super) fn confirm_remove(
        &mut self,
        profile: i64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(label) = self.label(profile) {
            self.show_focused(Dialog::Remove { profile, label }, window, cx);
        }
    }

    pub(super) fn confirm_write(
        &mut self,
        tab: u64,
        path: Option<PathBuf>,
        sql: String,
        flag: Arc<AtomicBool>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let label = self
            .tabs
            .iter()
            .find(|entry| entry.id == tab)
            .and_then(|entry| self.label(entry.profile));
        let Some(label) = label else {
            return self.abandon(tab, &flag);
        };
        // Another dialog is open: the run is dropped rather than replacing it.
        if self.dialog.is_some() {
            return self.abandon(tab, &flag);
        }
        let dialog = Dialog::Write {
            tab,
            path,
            sql,
            label,
            flag,
        };
        self.show_focused(dialog, window, cx);
    }

    pub(super) fn open_filter(
        &mut self,
        tab: u64,
        column: String,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.grid_busy(tab) {
            return;
        }
        let Some(grid) = self.grid_mut(tab) else {
            return;
        };
        let applied = grid
            .filters
            .iter()
            .find(|filter| filter.column == column)
            .cloned();
        if applied.is_none() && grid.filters.len() >= sqlite::MAX_FILTERS {
            return;
        }
        let hint = self
            .grid_view(tab, cx)
            .and_then(|view| {
                let index = if view.column_by_index {
                    column.parse().ok()?
                } else {
                    view.data
                        .columns
                        .iter()
                        .position(|label| label == &column)?
                };
                Some(super::edit::value_hint(&view.column_info(index)?.data_type))
            })
            .unwrap_or_else(|| t("e.g. pending"));
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(hint));
        if let Some(filter) = &applied {
            let value = filter.value.clone();
            input.update(cx, |input, cx| input.insert(value, window, cx));
        }
        let events = Self::submit_on_enter(&input, window, cx);
        input.focus_handle(cx).focus(window, cx);
        self.show(
            Dialog::Filter {
                tab,
                column,
                name,
                operator: applied
                    .as_ref()
                    .map_or(Operator::Contains, |filter| filter.operator),
                input,
                applied: applied.is_some(),
                _events: events,
            },
            cx,
        );
    }

    pub(super) fn open_results(
        &mut self,
        tab: u64,
        copy: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.grid_busy(tab) || self.result_count(tab, cx) == 0 {
            return;
        }
        let format = export::Format::Csv;
        self.show_focused(Dialog::Results { tab, copy, format }, window, cx);
    }

    pub(super) fn open_details(
        &mut self,
        tab: u64,
        row: usize,
        number: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(view) = self.grid_view(tab, cx) else {
            return;
        };
        let Some(values) = view.data.rows.get(row) else {
            return;
        };
        let fields = view
            .data
            .columns
            .iter()
            .cloned()
            .zip(values.iter().cloned())
            .collect();
        self.show_focused(
            Dialog::Details {
                tab,
                number,
                fields,
            },
            window,
            cx,
        );
    }

    pub(super) fn open_cell(
        &mut self,
        tab: u64,
        row: usize,
        column: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(view) = self.grid_view(tab, cx) else {
            return;
        };
        if !self.cell_editable(&view, row, column) {
            return;
        }
        let Some(page) = view.page else { return };
        let Some(snapshot) = page.snapshots.get(row).cloned().flatten() else {
            return;
        };
        let Some(target) = self.edit_target(tab) else {
            return;
        };
        let field = &page.fields[column];
        let (name, nullable) = (field.name.clone(), !field.not_null);
        let value = snapshot.value(&name);
        let original = match value {
            Some(edit::Value::Null) | None => None,
            value => Some(value_text(value)),
        };
        let number = view
            .rows
            .iter()
            .find(|entry| entry.0 == row)
            .map_or(row + 1, |entry| entry.1);
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(5, 16)
                .placeholder(super::edit::value_hint(&field.declared))
        });
        let text = original.clone().unwrap_or_default();
        input.update(cx, |input, cx| input.set_value(text, window, cx));
        let events = cx.subscribe(&input, |view, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change)
                && let Some(Dialog::Cell { null, .. }) = &mut view.dialog
            {
                *null = false;
                cx.notify();
            }
        });
        input.focus_handle(cx).focus(window, cx);
        self.show(
            Dialog::Cell {
                tab,
                target,
                name,
                number,
                input,
                null: original.is_none(),
                original,
                snapshot,
                nullable,
                _events: events,
            },
            cx,
        );
    }

    pub(super) fn open_delete(
        &mut self,
        tab: u64,
        chosen: &[(usize, usize)],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(view) = self.grid_view(tab, cx) else {
            return;
        };
        if !chosen
            .iter()
            .all(|&(index, _)| self.can_delete_row(&view, index))
        {
            return;
        }
        let Some(page) = view.page else { return };
        let rows: Option<Vec<_>> = chosen
            .iter()
            .map(|&(index, _)| page.snapshots.get(index).cloned().flatten())
            .collect();
        let Some(rows) = rows.filter(|rows| !rows.is_empty()) else {
            return;
        };
        let Some(target) = self.edit_target(tab) else {
            return;
        };
        let dialog = Dialog::Delete {
            tab,
            target,
            rows,
            numbers: chosen.iter().map(|row| row.1).collect(),
        };
        self.show_focused(dialog, window, cx);
    }

    pub(super) fn close_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Connecting can be cancelled: dropping the dialog drops its task.
        if self.connecting() {
            self.busy = false;
        }
        // A change in flight keeps its dialog until it reports.
        if self.busy || self.documents.busy && matches!(self.dialog, Some(Dialog::QueryFile(_))) {
            return;
        }
        let focus = match self.dialog.take() {
            Some(Dialog::Write { tab, flag, .. }) => {
                self.abandon(tab, &flag);
                self.query(tab).map(|query| query.editor.focus_handle(cx))
            }
            Some(Dialog::SqlAi(dialog)) => self
                .query(dialog.tab)
                .map(|query| query.editor.focus_handle(cx)),
            Some(
                Dialog::Filter { tab, .. }
                | Dialog::Results { tab, .. }
                | Dialog::Details { tab, .. }
                | Dialog::Cell { tab, .. }
                | Dialog::Delete { tab, .. }
                | Dialog::Row(Form { tab, .. }),
            ) if self.active == Some(tab) => self.grid_mut(tab).map(|grid| grid.focus.clone()),
            _ => None,
        };
        self.dialog_error = None;
        focus
            .unwrap_or_else(|| self.focus.clone())
            .focus(window, cx);
        cx.notify();
    }

    fn connecting(&self) -> bool {
        self.busy
            && matches!(
                self.dialog,
                Some(Dialog::PostgresPassword {
                    connect: Some(_),
                    ..
                })
            )
    }

    /// Install a connection the server accepted, closing the previous one.
    /// False while that one is still running something.
    fn accept_login(
        &mut self,
        profile: i64,
        password: Arc<zeroize::Zeroizing<Vec<u8>>>,
        catalog: Catalog,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.close_other_connections(profile, cx) {
            return false;
        }
        self.postgres_passwords.insert(profile, password);
        self.collapsed.retain(|&id| id != profile);
        self.install_catalog(profile, catalog, cx);
        let tables: Vec<_> = self.tabs.iter()
            .filter(|tab| tab.profile == profile
                && matches!(&tab.content, super::Content::Table(table) if !table.show_diagram && table.page.is_none()))
            .map(|tab| tab.id)
            .collect();
        for tab in tables {
            self.reload(tab, cx);
        }
        true
    }

    /// Forget a password the server stopped accepting and ask for it again.
    pub(super) fn reprompt_rejected_password(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy || self.dialog.is_some() {
            return;
        }
        let Some((profile, error, tab)) = self.tabs.iter_mut().find_map(|tab| {
            let error = tab.error.filter(|e| postgres::authentication_failed(e))?;
            Some((tab.profile, error, tab))
        }) else {
            return;
        };
        // Replaced, so this failure is answered only once.
        tab.error = Some("Open the PostgreSQL connection before running a query.");
        self.postgres_passwords.remove(&profile);
        self.remember_password(profile, None, cx);
        self.open_postgres_password(profile, window, cx);
        self.dialog_error = Some(error);
        cx.notify();
    }

    fn submit_postgres_password(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Dialog::PostgresPassword {
            profile,
            target,
            input,
            ..
        }) = &mut self.dialog
        else {
            return;
        };
        if self.busy {
            return;
        }
        let value = input.read(cx).value();
        if !postgres::valid_password(&value) {
            self.dialog_error =
                Some("Password must be at most 1023 bytes without line breaks or NUL characters.");
            cx.notify();
            return;
        }
        let profile = *profile;
        if !self
            .profiles
            .iter()
            .any(|entry| entry.id == profile && entry.postgres.as_ref() == Some(target))
        {
            input.update(cx, |input, cx| input.set_value("", window, cx));
            self.dialog_error =
                Some("The connection changed. Open it again with the latest settings.");
            cx.notify();
            return;
        }
        let target = target.clone();
        // Refused before connecting; checked again once the server answers.
        if !self.can_switch_to(profile) {
            self.dialog_error = Some(super::SWITCH_BLOCKED);
            cx.notify();
            return;
        }
        let Some(Dialog::PostgresPassword {
            input,
            connect,
            remember,
            ..
        }) = &mut self.dialog
        else {
            return;
        };
        let remember = *remember;
        let Some(runtime) = crate::pane::terminal_ai_runtime() else {
            self.dialog_error = Some("Unable to start PostgreSQL connection.");
            cx.notify();
            return;
        };
        let password = Arc::new(zeroize::Zeroizing::new(value.as_bytes().to_vec()));
        let candidate = password.clone();
        input.update(cx, |input, cx| input.set_value("", window, cx));
        let input = input.clone();
        let expected = target.clone();
        let mut job = PostgresJob(runtime.spawn(async move {
            postgres::catalog(
                &target,
                (!candidate.is_empty()).then_some(candidate.as_slice()),
            )
            .await
        }));
        self.busy = true;
        self.dialog_error = None;
        // The disabled input takes no keys; Escape has to reach the dialog.
        self.dialog_focus.focus(window, cx);
        *connect = Some(cx.spawn_in(window, async move |view, cx| {
            let loaded = (&mut job.0)
                .await
                .unwrap_or(Err("Unable to read the PostgreSQL schema."));
            let _ = view.update_in(cx, |view, window, cx| {
                view.busy = false;
                match loaded {
                    Ok(catalog)
                        if view.profiles.iter().any(|entry| {
                            entry.id == profile && entry.postgres.as_ref() == Some(&expected)
                        }) =>
                    {
                        let entry = remember.then(|| (expected.clone(), password.clone()));
                        if view.accept_login(profile, password, Catalog::Postgres(catalog), cx) {
                            view.remember_password(profile, entry, cx);
                            view.close_dialog(window, cx);
                        } else {
                            view.dialog_error = Some(super::SWITCH_BLOCKED);
                            cx.notify();
                        }
                    }
                    Ok(_) => {
                        view.dialog_error =
                            Some("The connection changed. Open it again with the latest settings.");
                        cx.notify();
                    }
                    Err(error) => {
                        view.dialog_error = Some(error);
                        input.focus_handle(cx).focus(window, cx);
                        cx.notify();
                    }
                }
            });
        }));
        cx.notify();
    }

    fn submit_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match &mut self.dialog {
            Some(Dialog::Schema(_)) => self.submit_schema(window, cx),
            Some(Dialog::PostgresPassword { .. }) => self.submit_postgres_password(window, cx),
            Some(Dialog::Rename { profile, input, .. }) => {
                let (profile, label) = (*profile, input.read(cx).value().to_string());
                self.change_profile(move |data| database::rename(data, profile, &label), cx);
                self.close_dialog(window, cx);
            }
            Some(Dialog::Remove { profile, .. }) => {
                let profile = *profile;
                if self.query_files_block_removal(profile, cx) {
                    self.dialog_error =
                        Some("Finish running and saving queries before removing this connection.");
                    cx.notify();
                    return;
                }
                self.remove_profile_and_query_cache(profile, window, cx);
            }
            Some(Dialog::Filter {
                tab,
                column,
                operator,
                input,
                ..
            }) => {
                let filter = Filter {
                    column: column.clone(),
                    operator: *operator,
                    value: if operator.needs_value() {
                        input.read(cx).value().to_string()
                    } else {
                        String::new()
                    },
                };
                let tab = *tab;
                self.close_dialog(window, cx);
                self.browse(tab, cx, |grid| {
                    grid.filters.retain(|entry| entry.column != filter.column);
                    grid.filters.push(filter);
                    grid.offset = 0;
                });
            }
            Some(Dialog::Results { tab, copy, format }) => {
                let (tab, copy, format) = (*tab, *copy, *format);
                self.close_dialog(window, cx);
                if copy {
                    self.copy_results(tab, format, window, cx);
                } else {
                    self.export_results(tab, format, window, cx);
                }
            }
            Some(Dialog::Cell {
                tab,
                target,
                name,
                input,
                original,
                snapshot,
                null,
                ..
            }) => {
                let next = (!*null).then(|| input.read(cx).value().to_string());
                if next == *original {
                    return self.close_dialog(window, cx);
                }
                if next.as_deref().is_some_and(|text| !valid_cell(text)) {
                    self.dialog_error = Some(CELL_TEXT);
                    cx.notify();
                    return;
                }
                let value = next.map_or(edit::Input::Null, edit::Input::Text);
                let (tab, target, change) = (
                    *tab,
                    target.clone(),
                    edit::Change::Update(snapshot.clone(), vec![(name.clone(), value)]),
                );
                self.apply(tab, target, change, window, cx);
            }
            Some(Dialog::Row(form)) => {
                if self.busy || !form.can_submit(cx) {
                    return;
                }
                let (tab, target) = (form.tab, form.target.clone());
                match form.change(cx) {
                    Some(change) => {
                        let values = match &change {
                            edit::Change::Insert(values)
                            | edit::Change::Update(_, values)
                            | edit::Change::Duplicate(_, values) => values.as_slice(),
                            edit::Change::Delete(_) => &[],
                        };
                        if let Some((name, error)) = values.iter().find_map(|(name, value)| {
                            let edit::Input::Text(text) = value else {
                                return None;
                            };
                            if text.contains('\0') {
                                Some((name, CELL_TEXT))
                            } else if text.encode_utf16().take(16_385).count() > 16_384 {
                                Some((name, "Enter a value of at most 16384 UTF-16 units."))
                            } else {
                                None
                            }
                        }) {
                            self.dialog_error = Some(error);
                            if let Some(field) =
                                form.fields.iter().find(|field| field.name == *name)
                            {
                                field.input.focus_handle(cx).focus(window, cx);
                            }
                            cx.notify();
                            return;
                        }
                        self.apply(tab, target, change, window, cx);
                    }
                    None => {
                        self.dialog_error = None;
                        if let Some(field) = form.fields.iter().find(|field| field.missing) {
                            field.input.focus_handle(cx).focus(window, cx);
                        }
                        cx.notify();
                    }
                }
            }
            Some(Dialog::Write { .. }) => {
                if let Some(Dialog::Write {
                    tab,
                    path,
                    sql,
                    flag,
                    ..
                }) = self.dialog.take()
                {
                    if let Some(path) = path {
                        self.execute(tab, path, sql, true, flag, cx);
                    } else {
                        self.execute_postgres(tab, sql, true, None, flag, cx);
                    }
                    self.focus.focus(window, cx);
                }
            }
            Some(Dialog::Delete {
                tab, target, rows, ..
            }) => {
                let (tab, target, change) =
                    (*tab, target.clone(), edit::Change::Delete(rows.clone()));
                self.apply(tab, target, change, window, cx);
            }
            Some(Dialog::Wizard(_)) => self.wizard_next(window, cx),
            Some(Dialog::QueryFile(_)) => self.submit_file_form(window, cx),
            Some(Dialog::Details { .. } | Dialog::Snippets(_) | Dialog::SqlAi(_)) | None => {}
        }
    }

    fn row_fields(
        &self,
        form: &Form,
        theme: Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let mut fields = div()
            .id("database-row-fields")
            .flex()
            .flex_col()
            .gap(px(12.))
            .max_h((window.viewport_size().height - px(230.)).clamp(px(120.), px(460.)))
            .overflow_y_scroll()
            .p(px(2.));
        for (index, field) in form.fields.iter().enumerate() {
            let changed = field.overridden();
            let mut head = div()
                .flex()
                .items_center()
                .gap(px(6.))
                .min_h(px(ui::COMPACT_HEIGHT))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(theme.heading))
                        .child(field.name.clone()),
                )
                .when(field.required, |head| {
                    head.child(div().text_color(rgb(theme.error)).child("*"))
                })
                .child(
                    div()
                        .flex_none()
                        .text_size(ui_text(10.))
                        .text_color(rgb(theme.muted))
                        .child(field.declared.clone()),
                )
                .child(div().flex_1());
            if !field.required && changed {
                head = head.child(
                    icon_button(
                        ("database-revert", index),
                        "discard",
                        t("Reset value"),
                        theme,
                    )
                    .size(px(ui::COMPACT_HEIGHT))
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if let Some(Dialog::Row(form)) = &mut view.dialog {
                            form.reset(index, window, cx);
                            cx.notify();
                        }
                    })),
                );
            }
            if can_generate_uuid(&field.name, &field.declared) {
                head = head.child(
                    icon_button(
                        ("database-uuid", index),
                        "sparkles",
                        tf("Generate UUID for {0}", &[&field.name]),
                        theme,
                    )
                    .size(px(ui::COMPACT_HEIGHT))
                    .when(!self.busy, |button| {
                        button.on_click(cx.listener(move |view, _, window, cx| {
                            if let Some(Dialog::Row(form)) = &mut view.dialog
                                && let Some(field) = form.fields.get_mut(index)
                            {
                                let id = uuid::Uuid::new_v4().to_string();
                                field
                                    .input
                                    .update(cx, |input, cx| input.set_value(id, window, cx));
                                field.input.focus_handle(cx).focus(window, cx);
                                field.touched = true;
                                field.missing = false;
                                field.null = false;
                                cx.notify();
                            }
                        }))
                    }),
                );
            }
            if field.nullable {
                head = head.child(
                    ui::chip(
                        ("database-null", index),
                        "NULL",
                        field.null,
                        !self.busy,
                        theme,
                    )
                    .when(!self.busy, |chip| {
                        chip.on_click(cx.listener(move |view, _, _, cx| {
                            if let Some(Dialog::Row(form)) = &mut view.dialog
                                && let Some(field) = form.fields.get_mut(index)
                            {
                                // The text is kept: turning NULL off restores it.
                                field.null = !field.null;
                                cx.notify();
                            }
                        }))
                    }),
                );
            }
            fields = fields.child(
                div()
                    .flex()
                    .flex_col()
                    .flex_none()
                    .gap(px(4.))
                    .child(head)
                    .child(
                        ui::text_area_control(
                            Textarea::new(&field.input)
                                .aria_label(field.name.clone())
                                .small()
                                .disabled(self.busy),
                            field.input.focus_handle(cx).is_focused(window),
                            theme,
                        )
                        .font_family("Menlo"),
                    )
                    .when(field.missing, |field| {
                        field.child(
                            div()
                                .text_color(rgb(theme.error))
                                .child(t("Enter a value.")),
                        )
                    }),
            );
        }
        fields
    }

    pub(super) fn dialog_layer(
        &self,
        theme: Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let dialog = self.dialog.as_ref()?;
        let button = |id: &'static str, label: &'static str, kind: Tone, enabled: bool| {
            dialog_button(id, t(label), kind, enabled, theme)
        };
        let mut width = 500.;
        let mut heading = div().flex().items_center().justify_between().gap(px(14.));
        let glyph = match dialog {
            Dialog::QueryFile(_) => "save",
            Dialog::Snippets(_) => "bookmark",
            Dialog::PostgresPassword { .. } => "key",
            Dialog::Rename { .. } | Dialog::Cell { .. } => "pencil",
            Dialog::Remove { .. } | Dialog::Delete { .. } => "trash",
            Dialog::Filter { .. } => "filter",
            Dialog::Results { .. } => "cloud-download",
            Dialog::SqlAi(_) => "sparkles",
            Dialog::Write { .. } => "play",
            Dialog::Wizard(_) => "database",
            _ => "table",
        };
        let title = |text: String| dialog_title(glyph, text, theme);
        let cancellable = !self.busy || self.connecting();
        let cancel = button("database-dialog-cancel", "Cancel", Tone::Plain, cancellable).when(
            cancellable,
            |cancel| {
                cancel.on_click(cx.listener(|view, _, window, cx| view.close_dialog(window, cx)))
            },
        );
        let submit = |id: &'static str, label: &'static str, kind: Tone, enabled: bool| {
            button(id, label, kind, enabled).when(enabled, |submit| {
                submit.on_click(cx.listener(|view, _, window, cx| view.submit_dialog(window, cx)))
            })
        };
        let mut actions = dialog_footer(theme);
        let body: AnyElement = match dialog {
            Dialog::QueryFile(form) => {
                width = 440.;
                heading = heading.child(title(t(Self::file_form_title(form)).into()));
                self.file_form_body(form, theme, window, cx)
                    .into_any_element()
            }
            Dialog::Snippets(library) => {
                width = 500.;
                heading = heading
                    .child(title(t("SQL snippets").into()))
                    .child(ui::dialog_close("database-snippets-close", theme).on_click(
                        cx.listener(|view, _, window, cx| view.close_dialog(window, cx)),
                    ));
                self.snippets_body(library, theme, window, cx)
                    .into_any_element()
            }
            Dialog::SqlAi(dialog) => {
                width = f32::from(window.viewport_size().width - px(28.)).clamp(280., 520.);
                let target = self.label(dialog.profile).unwrap_or_default();
                let engine = dialog.engine_label();
                heading = heading.child(title(t("SQL AI").into())).child(
                    div()
                        .min_w_0()
                        .truncate()
                        .rounded(px(ui::CONTROL_RADIUS))
                        .px(px(8.))
                        .py(px(3.))
                        .bg(rgb(theme.control))
                        .text_size(ui_text(11.))
                        .text_color(rgb(theme.muted))
                        .child(format!("{target} · {engine}")),
                );
                actions = self.ai_actions(dialog, theme, cx);
                self.ai_body(
                    dialog,
                    theme,
                    (window.viewport_size().height - px(150.)).max(px(120.)),
                    window,
                    cx,
                )
                .into_any_element()
            }
            Dialog::Schema(form) => {
                heading = heading.child(title(t(form.title()).into()));
                actions = actions.child(cancel);
                if form.reviewing() {
                    actions = actions.child(
                        button("database-schema-back", "Back", Tone::Plain, !self.busy).when(
                            !self.busy,
                            |back| {
                                back.on_click(cx.listener(|view, _, _, cx| view.schema_back(cx)))
                            },
                        ),
                    );
                }
                actions = actions.child(submit(
                    "database-schema-submit",
                    form.submit(self.busy),
                    Tone::Primary,
                    !self.busy && form.ready(cx),
                ));
                div()
                    .id("database-schema-body")
                    .max_h((window.viewport_size().height - px(150.)).max(px(120.)))
                    .overflow_y_scroll()
                    .child(self.schema_body(form, theme, window, cx))
                    .into_any_element()
            }
            Dialog::Wizard(wizard) => {
                heading = heading
                    .child(title(
                        t(if wizard.editing() {
                            "Edit connection"
                        } else {
                            "Add Database Connection"
                        })
                        .into(),
                    ))
                    .child(ui::dialog_close("database-wizard-close", theme).on_click(
                        cx.listener(|view, _, window, cx| view.close_dialog(window, cx)),
                    ));
                self.wizard_body(wizard, theme, window, cx)
                    .into_any_element()
            }
            Dialog::Rename { input, .. } => {
                heading = heading.child(title(t("Rename connection").into()));
                actions = actions.child(cancel).child(submit(
                    "database-dialog-save",
                    "Save",
                    Tone::Primary,
                    !self.busy,
                ));
                ui::form_field("Connection name", input, self.busy, window, cx, theme)
                    .into_any_element()
            }
            Dialog::PostgresPassword {
                label,
                target,
                input,
                remember,
                ..
            } => {
                heading = heading.child(title(tf("Connect to {0}", &[label])));
                actions = actions.child(cancel).child(submit(
                    "database-postgres-connect",
                    "Connect",
                    Tone::Primary,
                    !self.busy,
                ));
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .when(target.engine == postgres::Engine::Postgres, |body| {
                        body.child(note(
                            format!("{} · {}:{}", target.database, target.host, target.port),
                            theme,
                        ))
                    })
                    .child(ui::form_field(
                        "Password", input, self.busy, window, cx, theme,
                    ))
                    .child(ui::toggle_row(
                        t("Remember password"),
                        ui::toggle("database-remember-password", *remember, theme)
                            .tab_index(0)
                            .tab_stop(!self.busy)
                            .enabled(!self.busy)
                            .when(!self.busy, |toggle| {
                                toggle.on_click(cx.listener(|view, _, _, cx| {
                                    if let Some(Dialog::PostgresPassword { remember, .. }) =
                                        &mut view.dialog
                                    {
                                        *remember = !*remember;
                                        cx.notify();
                                    }
                                }))
                            }),
                    ))
                    .into_any_element()
            }
            Dialog::Remove { label, .. } => {
                heading = heading.child(title(t("Remove connection").into()));
                actions = actions.child(cancel).child(submit(
                    "database-dialog-remove",
                    "Remove",
                    Tone::Danger,
                    !self.busy,
                ));
                note(tf("Remove saved connection {0}?", &[label]), theme).into_any_element()
            }
            Dialog::Filter {
                tab,
                column,
                name,
                operator,
                input,
                applied,
                ..
            } => {
                heading = heading.child(title(tf("Filter {0}", &[name])));
                if *applied {
                    let (tab, column) = (*tab, column.clone());
                    actions = actions.child(
                        button(
                            "database-filter-clear",
                            "Clear filter",
                            Tone::Plain,
                            !self.busy,
                        )
                        .on_click(cx.listener(
                            move |view, _, window, cx| {
                                view.close_dialog(window, cx);
                                view.browse(tab, cx, |grid| {
                                    grid.filters.retain(|entry| entry.column != column);
                                    grid.offset = 0;
                                });
                            },
                        )),
                    );
                }
                actions = actions.child(cancel).child(submit(
                    "database-filter-apply",
                    "Apply filter",
                    Tone::Primary,
                    !self.busy,
                ));
                let selected = OPERATORS
                    .iter()
                    .find(|entry| entry.0 == *operator)
                    .map_or("Contains", |entry| entry.1);
                let select = ui::value_button("database-operator", t(selected), false, theme)
                    .w_full()
                    .tab_index(0)
                    .on_click(cx.listener(|view, event: &ClickEvent, window, cx| {
                        let items = OPERATORS
                            .iter()
                            .map(|&(operator, label)| Item::new(label, Command::Operator(operator)))
                            .collect();
                        view.open_menu(event.position(), items, window, cx);
                    }));
                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(field_label("Operator", theme).child(select))
                    .when(operator.needs_value(), |body| {
                        body.child(ui::form_field("Value", input, self.busy, window, cx, theme))
                    })
                    .into_any_element()
            }
            Dialog::Results { tab, copy, format } => {
                width = 440.;
                let count = super::result::format_count(self.result_count(*tab, cx) as u64);
                heading = heading
                    .child(title(
                        t(if *copy {
                            "Copy results"
                        } else {
                            "Export results"
                        })
                        .into(),
                    ))
                    .child(
                        div()
                            .flex()
                            .gap(px(4.))
                            .text_size(ui_text(11.))
                            .text_color(rgb(theme.secondary))
                            .child(t(if *copy {
                                "Rows to copy"
                            } else {
                                "Rows to export"
                            }))
                            .child(div().text_color(rgb(theme.text)).child(count)),
                    );
                actions = actions.child(cancel).child(submit(
                    "database-results-submit",
                    if *copy { "Copy" } else { "Export" },
                    Tone::Primary,
                    !self.busy,
                ));
                let mut cards = div().flex().flex_wrap().gap(px(8.));
                for (index, &(option, description)) in FORMATS.iter().enumerate() {
                    let checked = option == *format;
                    cards = cards.child(
                        ui::choice_card(
                            ("database-format", index),
                            "file",
                            option.label(),
                            t(description),
                            checked,
                            theme,
                        )
                        .w(px(195.))
                        .on_key_down(cx.listener(move |view, event: &KeyDownEvent, window, cx| {
                            let key = &event.keystroke;
                            if key.modifiers.modified() {
                                return;
                            }
                            if matches!(key.key.as_str(), "space" | "enter")
                                && let Some(Dialog::Results { format, .. }) = &mut view.dialog
                            {
                                *format = option;
                                if key.key == "enter" {
                                    view.submit_dialog(window, cx);
                                } else {
                                    cx.notify();
                                }
                                cx.stop_propagation();
                            }
                        }))
                        .on_click(cx.listener(move |view, _, _, cx| {
                            if let Some(Dialog::Results { format, .. }) = &mut view.dialog {
                                *format = option;
                                cx.notify();
                            }
                        })),
                    );
                }
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(note(t("Format").into(), theme))
                    .child(cards)
                    .into_any_element()
            }
            Dialog::Details { number, fields, .. } => {
                heading = heading
                    .child(title(tf(
                        "Row {0}",
                        &[&super::result::format_count(*number as u64)],
                    )))
                    .child(ui::dialog_close("database-details-close", theme).on_click(
                        cx.listener(|view, _, window, cx| view.close_dialog(window, cx)),
                    ));
                let mut list = div()
                    .id("database-details")
                    .flex()
                    .flex_col()
                    .max_h(px(420.))
                    .overflow_y_scroll()
                    .px(px(2.));
                for (index, (name, value)) in fields.iter().enumerate() {
                    list = list.child(
                        div()
                            .flex()
                            .flex_none()
                            .gap(px(10.))
                            .py(px(5.))
                            .when(index > 0, |line| {
                                line.border_t_1().border_color(rgb(theme.line))
                            })
                            .child(
                                div()
                                    .w(relative(0.32))
                                    .flex_none()
                                    .text_color(rgb(theme.secondary))
                                    .child(name.clone()),
                            )
                            .child(div().flex_1().min_w_0().map(|cell| {
                                match value {
                                    Some(value) => cell
                                        .debug_selector(move || {
                                            format!("database-detail-value-{index}")
                                        })
                                        .child(Label::new(value.clone()).selectable(true)),
                                    None => cell
                                        .italic()
                                        .text_color(rgb(theme.muted))
                                        .child(Label::new("NULL").selectable(true)),
                                }
                            })),
                    );
                }
                list.into_any_element()
            }
            Dialog::Cell {
                name,
                number,
                input,
                original,
                nullable,
                null,
                ..
            } => {
                heading = heading.child(title(t("Edit cell").into()));
                let next = (!*null).then(|| input.read(cx).value().to_string());
                actions = actions.child(
                    note(
                        t(if cfg!(target_os = "linux") {
                            "Shift+Enter adds a new line · Enter saves"
                        } else {
                            "⇧↵ adds a new line · ↵ saves"
                        })
                        .into(),
                        theme,
                    )
                    .mr_auto(),
                );
                let set_null = nullable.then(|| {
                    ui::chip("database-cell-null", "NULL", *null, !self.busy, theme)
                        .tooltip(|window, cx| ui::tooltip(t("Set to NULL")).build(window, cx))
                        .on_click(cx.listener(|view, _, _, cx| {
                            if let Some(Dialog::Cell { null, .. }) = &mut view.dialog {
                                *null = !*null;
                                cx.notify();
                            }
                        }))
                });
                actions = actions.child(cancel).child(submit(
                    "database-cell-save",
                    if self.busy { "Saving…" } else { "Save" },
                    Tone::Primary,
                    !self.busy && next != *original,
                ));
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .min_h(px(ui::COMPACT_HEIGHT))
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(name.clone()),
                            )
                            .child(note(tf("Row {0}", &[&number.to_string()]), theme))
                            .child(div().flex_1())
                            .children(set_null),
                    )
                    .child(
                        ui::form_area(input, self.busy, window, cx, theme)
                            .font_family("Menlo")
                            .when(*null, |area| area.opacity(0.55)),
                    )
                    .into_any_element()
            }
            Dialog::Row(form) => {
                width = 540.;
                let label = match form.kind {
                    Kind::Add => "Add row",
                    Kind::Edit(_) => "Edit row",
                    Kind::Duplicate(_) => "Duplicate row",
                };
                let target = if form.number == 0 {
                    form.target.table.clone()
                } else {
                    format!(
                        "{} · {}",
                        form.target.table,
                        tf("Row {0}", &[&form.number.to_string()])
                    )
                };
                heading = heading
                    .justify_start()
                    .child(title(t(label).into()))
                    .child(note(target, theme).min_w_0().truncate());
                actions = actions.child(cancel).child(submit(
                    "database-row-submit",
                    if self.busy {
                        "Working…"
                    } else if matches!(form.kind, Kind::Edit(_)) {
                        "Save changes"
                    } else {
                        label
                    },
                    Tone::Primary,
                    !self.busy && form.can_submit(cx),
                ));
                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .when(matches!(form.kind, Kind::Duplicate(_)), |body| {
                        body.child(note(
                            t("Unchanged fields are copied from the source. Change any values that must be unique.").into(),
                            theme,
                        ))
                    })
                    .child(self.row_fields(form, theme, window, cx))
                    .into_any_element()
            }
            Dialog::Write {
                tab,
                path,
                sql,
                label,
                ..
            } => {
                let location = path
                    .as_ref()
                    .map(|path| path.display().to_string())
                    .or_else(|| {
                        let tab = self.tabs.iter().find(|entry| entry.id == *tab)?;
                        let profile = self.profiles.iter().find(|entry| entry.id == tab.profile)?;
                        let target = profile.postgres.as_ref()?;
                        Some(format!(
                            "{}:{} / {}",
                            target.host, target.port, target.database
                        ))
                    });
                heading = heading.child(title(t("Run data change").into()));
                actions = actions.child(cancel).child(submit(
                    "database-write-submit",
                    "Apply changes",
                    Tone::Primary,
                    !self.busy,
                ));
                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(note(tf("Apply this statement to {0}?", &[label]), theme))
                    .children(location.map(|location| note(location, theme)))
                    .child(
                        div()
                            .id("database-write-preview")
                            .max_h(px(160.))
                            .overflow_y_scroll()
                            .p(px(8.))
                            .border_1()
                            .border_color(rgb(theme.line))
                            .bg(rgb(theme.surface))
                            .font_family("Menlo")
                            .child(sql.clone()),
                    )
                    .into_any_element()
            }
            Dialog::Delete {
                target,
                rows,
                numbers,
                ..
            } => {
                let table = &target.table;
                heading = heading.child(title(t("Delete rows").into()));
                actions = actions.child(cancel).child(submit(
                    "database-delete-submit",
                    if self.busy {
                        "Working…"
                    } else {
                        "Delete rows"
                    },
                    Tone::Danger,
                    !self.busy,
                ));
                let question = if rows.len() == 1 {
                    tf("Delete the selected row from {0}?", &[table])
                } else {
                    tf(
                        "Delete {0} selected rows from {1}?",
                        &[&rows.len().to_string(), table],
                    )
                };
                let numbers: Vec<_> = numbers.iter().map(usize::to_string).collect();
                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(note(question, theme))
                    .child(note(tf("Grid rows: {0}", &[&numbers.join(", ")]), theme))
                    .into_any_element()
            }
        };
        let surface = dialog_panel(theme)
            .debug_selector(|| "database-dialog".into())
            .track_focus(&self.dialog_focus)
            // Taken before the text area, so no newline is typed first: Enter
            // saves a cell (Shift+Enter breaks the line), ⌘↵ submits a row form.
            .capture_action(cx.listener(|view, action: &Enter, window, cx| {
                let submits = match view.dialog {
                    Some(Dialog::Cell { .. }) => !action.shift,
                    Some(Dialog::Row(_)) => action.secondary,
                    _ => false,
                };
                if submits {
                    cx.stop_propagation();
                    view.submit_dialog(window, cx);
                }
            }))
            .on_key_down(cx.listener(|view, event: &KeyDownEvent, window, cx| {
                let keys = &event.keystroke;
                if keys.key != "escape"
                    && !keys.modifiers.modified()
                    && let Some(Dialog::Results { format, .. }) = &mut view.dialog
                {
                    match keys.key.as_str() {
                        "right" | "down" => *format = format.next(),
                        "left" | "up" => *format = format.next().next().next(),
                        "enter" if view.dialog_focus.is_focused(window) => {
                            cx.stop_propagation();
                            view.submit_dialog(window, cx);
                            return;
                        }
                        _ => return,
                    }
                    view.dialog_focus.focus(window, cx);
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                if keys.key == "escape" {
                    cx.stop_propagation();
                    if !view.snippet_cancel(window, cx) {
                        view.close_dialog(window, cx);
                    }
                }
            }))
            .w(px(width))
            .child(heading.when(
                !matches!(
                    dialog,
                    Dialog::Wizard(_) | Dialog::Snippets(_) | Dialog::Details { .. }
                ),
                |heading| {
                    heading.child(ui::dialog_close("database-dialog-close", theme).when(
                        cancellable,
                        |close| {
                            close.on_click(
                                cx.listener(|view, _, window, cx| view.close_dialog(window, cx)),
                            )
                        },
                    ))
                },
            ))
            .children(
                self.dialog_error
                    .filter(|_| !matches!(dialog, Dialog::Wizard(_)))
                    .map(|error| div().text_color(rgb(theme.error)).child(t(error))),
            )
            .child(body)
            .when(
                !matches!(
                    dialog,
                    Dialog::Details { .. }
                        | Dialog::Wizard(_)
                        | Dialog::Snippets(_)
                        | Dialog::QueryFile(_)
                ),
                |surface| surface.child(actions),
            );
        let size = window.viewport_size();
        Some(
            deferred(
                anchored().position(point(px(0.), px(0.))).child(
                    div()
                        .id("database-backdrop")
                        .occlude()
                        .w(size.width)
                        .h(size.height)
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(rgba(0x0000_0080))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|view, _, window, cx| view.close_dialog(window, cx)),
                        )
                        .child(
                            // The panel occludes the backdrop. Stopping the press
                            // here would also keep its text from being selected.
                            surface.dialog_in("database-dialog"),
                        ),
                ),
            )
            .with_priority(1)
            .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::super::SWITCH_BLOCKED;
    use super::{Catalog, DatabaseView, Dialog, valid_cell};
    use crate::prefs::Prefs;
    use gpui::{AppContext, Task, TestAppContext, VisualTestContext};
    use rakit_core::{
        DataDir,
        database::{self, postgres, sqlite},
        settings::Settings,
    };
    use std::sync::{Arc, atomic::AtomicBool};

    fn settle(cx: &mut VisualTestContext) {
        cx.run_until_parked();
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
    }

    fn server(id: i64) -> database::Profile {
        database::Profile {
            id,
            label: format!("server {id}"),
            kind: "postgres".into(),
            path: None,
            postgres: Some(
                postgres::Target::from_url(
                    "postgresql://me@localhost:1/db",
                    postgres::Engine::Postgres,
                )
                .unwrap()
                .0,
            ),
            has_credential: false,
        }
    }

    #[gpui::test]
    fn password_login_keeps_one_connection_and_cancels(cx: &mut TestAppContext) {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("demo.db");
        rusqlite::Connection::open(&path)
            .unwrap()
            .execute_batch("CREATE TABLE items(id INTEGER)")
            .unwrap();
        let data = DataDir::new(root.path(), Some(&root.path().join("profile"))).unwrap();
        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(Prefs::new(Settings::default()));
        });
        let mut view = None;
        let (_, cx) = cx.add_window_view(|window, cx| {
            let database = cx.new(|cx| DatabaseView::new(&data, cx));
            view = Some(database.clone());
            gpui_kit::base::Root::new(database, window, cx)
        });
        let view = view.unwrap();
        cx.executor().allow_parking();
        settle(cx);
        let catalog = || Catalog::Ready(sqlite::catalog(&path).unwrap());
        let password = || Arc::new(zeroize::Zeroizing::new(b"secret".to_vec()));

        cx.update(|window, cx| {
            view.update(cx, |view, cx| {
                view.profiles = vec![server(1), server(2)];
                view.catalogs.insert(1, catalog());
                view.open_query(1, "SELECT 1".into(), window, cx);
                let tab = view.active.unwrap();
                view.query_mut(tab).unwrap().running = Some(Arc::new(AtomicBool::new(false)));

                view.open_postgres_password(2, window, cx);
                view.submit_dialog(window, cx);
                assert_eq!(view.dialog_error, Some(SWITCH_BLOCKED));
                assert!(!view.busy);
                assert!(!view.accept_login(2, password(), catalog(), cx));
                assert!(!view.postgres_passwords.contains_key(&2));

                view.query_mut(tab).unwrap().running = None;
                assert!(view.accept_login(2, password(), catalog(), cx));
                assert!(view.catalogs.keys().eq([&2]));

                let Some(Dialog::PostgresPassword { connect, .. }) = &mut view.dialog else {
                    panic!("the password dialog closed");
                };
                *connect = Some(Task::ready(()));
                view.busy = true;
                view.close_dialog(window, cx);
                assert!(view.dialog.is_none() && !view.busy);

                // A rejected password is dropped and asked for again, once.
                view.tab(tab).unwrap().profile = 2;
                view.tab(tab).unwrap().error =
                    Some("PostgreSQL authentication failed. Check the username and password.");
                view.reprompt_rejected_password(window, cx);
                assert!(view.postgres_passwords.is_empty());
                assert!(matches!(view.dialog, Some(Dialog::PostgresPassword { .. })));
                view.close_dialog(window, cx);
                view.reprompt_rejected_password(window, cx);
                assert!(view.dialog.is_none());
            })
        });
    }

    #[gpui::test]
    fn row_detail_text_can_be_selected(cx: &mut TestAppContext) {
        let root = tempfile::tempdir().unwrap();
        let data = DataDir::new(root.path(), Some(&root.path().join("profile"))).unwrap();
        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(Prefs::new(Settings::default()));
        });
        let mut view = None;
        let (_, cx) = cx.add_window_view(|window, cx| {
            let database = cx.new(|cx| DatabaseView::new(&data, cx));
            view = Some(database.clone());
            gpui_kit::base::Root::new(database, window, cx)
        });
        let view = view.unwrap();
        cx.executor().allow_parking();
        settle(cx);
        cx.update(|_, cx| {
            view.update(cx, |view, cx| {
                view.show(
                    Dialog::Details {
                        tab: 0,
                        number: 1,
                        fields: vec![("name".into(), Some("selectable value".into()))],
                    },
                    cx,
                );
            })
        });
        settle(cx);
        // Let the dialog finish sliding in.
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(500));
        settle(cx);
        let value = cx.debug_bounds("database-detail-value-0").unwrap();
        let y = value.top() + gpui::px(6.);
        let from = gpui::point(value.left() + gpui::px(1.), y);
        let to = gpui::point(value.right() - gpui::px(1.), y);
        cx.simulate_mouse_down(from, gpui::MouseButton::Left, Default::default());
        cx.simulate_mouse_move(to, Some(gpui::MouseButton::Left), Default::default());
        cx.simulate_mouse_up(to, gpui::MouseButton::Left, Default::default());
        settle(cx);
        cx.update(|window, cx| {
            assert!(!gpui_kit::base::TextSelection::selected_text(window, cx).is_empty());
        });
        cx.simulate_keystrokes(if cfg!(target_os = "linux") {
            "ctrl-c"
        } else {
            "cmd-c"
        });
        let copied = cx.update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text()));
        assert!(copied.is_some_and(|text| text.starts_with("selectable")));
        assert!(view.read_with(cx, |view, _| view.dialog.is_some()));
    }

    #[test]
    fn cell_text_limit() {
        assert!(valid_cell(&"a".repeat(16 * 1024)));
        assert!(!valid_cell(&"a".repeat(16 * 1024 + 1)));
        assert!(!valid_cell("a\0b"));
    }
}
