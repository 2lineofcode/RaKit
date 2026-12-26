//! Modal dialogs, laid out as RaKit's `.database-dialog`: rename and remove a
//! connection, filter a column, copy or export results, and the row dialogs of
//! `GridDialog.tsx`, `CellEditor.tsx`, and `RowChangeDialog.tsx` (3cab6227).

use super::{
    Command, DatabaseView,
    edit::{Form, Kind, value_text},
    menu::Item,
    wizard::Wizard,
};
use crate::icons::{icon, icon_button};
use crate::prefs::ui_text;
use gpui::{prelude::*, *};
use gpui_kit::component::{
    Disableable, Sizable,
    button::{Button, ButtonVariants},
    input::{Enter, Input, InputEvent, InputState, Textarea, TextareaState},
};
use rakit_core::{
    database::{
        self, export,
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
        input: Entity<InputState>,
        _events: Subscription,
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
    SearchDocument(super::search_documents::Form),
    Wizard(Wizard),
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
        let Some(label) = self.label(profile) else {
            return;
        };
        let input = cx.new(|cx| InputState::new(window, cx).masked(true));
        let events = Self::submit_on_enter(&input, window, cx);
        input.focus_handle(cx).focus(window, cx);
        self.show(
            Dialog::PostgresPassword {
                profile,
                label,
                input,
                _events: events,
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
        let input = cx.new(|cx| InputState::new(window, cx));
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
        let input = cx.new(|cx| InputState::new(window, cx));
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
        self.show_focused(Dialog::Details { number, fields }, window, cx);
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
        let input = cx.new(|cx| TextareaState::new(window, cx).auto_grow(5, 16));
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
        // A change in flight keeps its dialog until it reports.
        if self.busy || self.documents.busy && matches!(self.dialog, Some(Dialog::QueryFile(_))) {
            return;
        }
        let focus = match self.dialog.take() {
            Some(Dialog::Write { tab, flag, .. }) => {
                self.abandon(tab, &flag);
                None
            }
            Some(Dialog::SqlAi(dialog)) => self
                .query(dialog.tab)
                .map(|query| query.editor.focus_handle(cx)),
            _ => None,
        };
        self.dialog_error = None;
        focus
            .unwrap_or_else(|| self.focus.clone())
            .focus(window, cx);
        cx.notify();
    }

    fn submit_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match &mut self.dialog {
            Some(Dialog::Schema(_)) => self.submit_schema(window, cx),
            Some(Dialog::PostgresPassword { profile, input, .. }) => {
                let profile = *profile;
                let value = input.read(cx).value();
                if value.len() > 1023 || value.contains(['\n', '\r', '\0']) {
                    self.dialog_error = Some(
                        "Password must be at most 1023 bytes without line breaks or NUL characters.",
                    );
                    cx.notify();
                    return;
                }
                self.postgres_passwords.insert(
                    profile,
                    Arc::new(zeroize::Zeroizing::new(value.as_bytes().to_vec())),
                );
                input.update(cx, |input, cx| input.set_value("", window, cx));
                self.close_dialog(window, cx);
                self.open_catalog(profile, cx);
            }
            Some(Dialog::Rename { profile, input, .. }) => {
                let (profile, label) = (*profile, input.read(cx).value().to_string());
                self.change_profile(move |data| database::rename(data, profile, &label), cx);
                self.close_dialog(window, cx);
            }
            Some(Dialog::Remove { profile, .. }) => {
                let profile = *profile;
                if self.query_files_block_removal(profile) {
                    self.dialog_error =
                        Some("Finish running and saving queries before removing this connection.");
                    cx.notify();
                    return;
                }
                self.close_connection(profile, cx);
                self.forget_postgres_query_cache(profile);
                self.remove_profile_and_query_cache(profile, cx);
                self.close_dialog(window, cx);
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
                let value = next.map_or(edit::Input::Null, edit::Input::Text);
                let (tab, target, change) = (
                    *tab,
                    target.clone(),
                    edit::Change::Update(snapshot.clone(), vec![(name.clone(), value)]),
                );
                self.apply(tab, target, change, window, cx);
            }
            Some(Dialog::Row(form)) => {
                if !form.can_submit(cx) {
                    return;
                }
                let (tab, target) = (form.tab, form.target.clone());
                match form.change(cx) {
                    Some(change) => self.apply(tab, target, change, window, cx),
                    None => cx.notify(),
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
                        self.execute_postgres(tab, sql, true, flag, cx);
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
            Some(Dialog::SearchDocument(_)) => self.submit_document(window, cx),
            Some(Dialog::Wizard(_)) => self.wizard_next(window, cx),
            Some(Dialog::QueryFile(_)) => self.submit_file_form(window, cx),
            Some(Dialog::Details { .. } | Dialog::Snippets(_) | Dialog::SqlAi(_)) | None => {}
        }
    }

    fn row_fields(&self, form: &Form, theme: Theme, cx: &mut Context<Self>) -> Stateful<Div> {
        let mut fields = div()
            .id("database-row-fields")
            .flex()
            .flex_col()
            .max_h(px(400.))
            .overflow_y_scroll()
            .p(px(2.));
        for (index, field) in form.fields.iter().enumerate() {
            let changed = field.touched || field.null;
            let mut value = div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_wrap()
                .items_start()
                .gap(px(4.))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(70.))
                        .font_family("Menlo")
                        .child(Textarea::new(&field.input).small().disabled(self.busy)),
                );
            let lower = field.name.to_ascii_lowercase();
            if field.declared.eq_ignore_ascii_case("uuid")
                || ((lower == "id" || lower == "uuid")
                    && field.declared.eq_ignore_ascii_case("text"))
            {
                value = value.child(
                    Button::new(("database-uuid", index))
                        .small()
                        .label("UUID")
                        .tooltip(t("Generate UUID"))
                        .on_click(cx.listener(move |view, _, window, cx| {
                            if let Some(Dialog::Row(form)) = &mut view.dialog
                                && let Some(field) = form.fields.get_mut(index)
                            {
                                let id = uuid::Uuid::new_v4().to_string();
                                field
                                    .input
                                    .update(cx, |input, cx| input.set_value(id, window, cx));
                                field.touched = true;
                                field.missing = false;
                                field.null = false;
                                cx.notify();
                            }
                        })),
                );
            }
            if field.nullable {
                value = value.child(
                    div()
                        .id(("database-null", index))
                        .flex()
                        .items_center()
                        .h(px(28.))
                        .px(px(6.))
                        .rounded(px(5.))
                        .border_1()
                        .border_color(rgb(if field.null {
                            theme.accent
                        } else {
                            theme.control_border
                        }))
                        .bg(rgb(theme.control))
                        .text_size(ui_text(10.))
                        .text_color(rgb(if field.null {
                            theme.accent
                        } else {
                            theme.secondary
                        }))
                        .cursor_pointer()
                        .tab_index(0)
                        .child("NULL")
                        .on_click(cx.listener(move |view, _, window, cx| {
                            if let Some(Dialog::Row(form)) = &mut view.dialog
                                && let Some(field) = form.fields.get_mut(index)
                            {
                                let null = !field.null;
                                if null {
                                    field
                                        .input
                                        .update(cx, |input, cx| input.set_value("", window, cx));
                                }
                                field.null = null;
                                cx.notify();
                            }
                        })),
                );
            }
            if !field.required {
                value = value.child(
                    icon_button(
                        ("database-revert", index),
                        "discard",
                        t("Reset value"),
                        theme,
                    )
                    .border_1()
                    .border_color(rgb(theme.control_border))
                    .bg(rgb(theme.control))
                    .when(!changed, |button| button.opacity(0.35))
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if let Some(Dialog::Row(form)) = &mut view.dialog {
                            form.reset(index, window, cx);
                            cx.notify();
                        }
                    })),
                );
            }
            if field.missing {
                value = value.child(
                    div()
                        .w_full()
                        .text_color(rgb(theme.error))
                        .child(t("Enter a value.")),
                );
            }
            fields =
                fields.child(
                    div()
                        .flex()
                        .flex_none()
                        .items_start()
                        .gap(px(10.))
                        .py(px(5.))
                        .when(index > 0, |line| {
                            line.border_t_1().border_color(rgb(theme.line))
                        })
                        .child(
                            div()
                                .w(relative(0.32))
                                .flex_none()
                                .flex()
                                .flex_col()
                                .gap(px(1.))
                                .child(div().flex().gap(px(3.)).child(field.name.clone()).when(
                                    field.required,
                                    |name| {
                                        name.child(div().text_color(rgb(theme.error)).child("*"))
                                    },
                                ))
                                .child(
                                    div()
                                        .text_size(ui_text(11.))
                                        .text_color(rgb(theme.muted))
                                        .child(field.declared.clone()),
                                ),
                        )
                        .child(value),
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
        let button = |id: &'static str, label: &'static str| {
            Button::new(id).small().label(t(label)).disabled(self.busy)
        };
        let mut width = 500.;
        let mut heading = div().flex().items_center().justify_between().gap(px(14.));
        let title = |text: String| {
            div()
                .text_size(ui_text(18.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(theme.heading))
                .child(text)
        };
        let cancel = button("database-dialog-cancel", "Cancel")
            .on_click(cx.listener(|view, _, window, cx| view.close_dialog(window, cx)));
        let submit = |id: &'static str, label: &'static str| {
            button(id, label)
                .on_click(cx.listener(|view, _, window, cx| view.submit_dialog(window, cx)))
        };
        let mut actions = div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_end()
            .gap(px(8.));
        let body: AnyElement = match dialog {
            Dialog::QueryFile(form) => {
                width = 440.;
                heading = heading.child(title(t(Self::file_form_title(form)).into()));
                self.file_form_body(form, theme, cx).into_any_element()
            }
            Dialog::Snippets(library) => {
                width = 430.;
                heading = heading.child(title(t("SQL snippets").into())).child(
                    icon_button("database-snippets-close", "x", t("Close snippets"), theme)
                        .on_click(cx.listener(|view, _, window, cx| view.close_dialog(window, cx))),
                );
                self.snippets_body(library, theme, cx).into_any_element()
            }
            Dialog::SqlAi(dialog) => {
                width = f32::from(window.viewport_size().width - px(28.)).clamp(280., 520.);
                let target = self.label(dialog.profile).unwrap_or_default();
                heading = heading
                    .child(
                        div()
                            .text_size(ui_text(15.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(theme.heading))
                            .child(t("SQL AI")),
                    )
                    .child(
                        div()
                            .ml_auto()
                            .min_w_0()
                            .truncate()
                            .rounded(px(4.))
                            .px(px(5.))
                            .py(px(2.))
                            .bg(rgb(theme.control))
                            .text_size(ui_text(11.))
                            .text_color(rgb(theme.muted))
                            .child(format!("{target} · SQLite")),
                    )
                    .child(
                        icon_button("database-sql-ai-close", "x", t("Close"), theme).on_click(
                            cx.listener(|view, _, window, cx| view.close_dialog(window, cx)),
                        ),
                    );
                actions = actions.child(self.ai_actions(dialog, cx));
                self.ai_body(
                    dialog,
                    theme,
                    (window.viewport_size().height - px(150.)).max(px(120.)),
                    cx,
                )
                .into_any_element()
            }
            Dialog::Schema(form) => {
                heading = heading.child(title(t(form.title()).into()));
                actions = actions.child(cancel);
                if form.reviewing() {
                    actions = actions.child(
                        button("database-schema-back", "Back")
                            .on_click(cx.listener(|view, _, _, cx| view.schema_back(cx))),
                    );
                }
                actions = actions.child(
                    submit("database-schema-submit", form.submit(self.busy))
                        .primary()
                        .disabled(self.busy || !form.ready(cx)),
                );
                div()
                    .id("database-schema-body")
                    .max_h((window.viewport_size().height - px(150.)).max(px(120.)))
                    .overflow_y_scroll()
                    .child(self.schema_body(form, theme, cx))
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
                    .child(
                        icon_button("database-wizard-close", "x", t("Close"), theme)
                            .role(Role::Button)
                            .aria_label(t("Close"))
                            .tab_index(0)
                            .on_click(
                                cx.listener(|view, _, window, cx| view.close_dialog(window, cx)),
                            ),
                    );
                self.wizard_body(wizard, theme, window, cx)
                    .into_any_element()
            }
            Dialog::Rename { input, .. } => {
                heading = heading.child(title(t("Rename connection").into()));
                actions = actions
                    .child(cancel)
                    .child(submit("database-dialog-save", "Save").primary());
                field_label("Connection name", theme)
                    .child(Input::new(input))
                    .into_any_element()
            }
            Dialog::PostgresPassword { label, input, .. } => {
                heading = heading.child(title(tf("Connect to {0}", &[label]).into()));
                actions = actions
                    .child(cancel)
                    .child(submit("database-postgres-connect", "Connect").primary());
                field_label("Password", theme)
                    .child(Input::new(input))
                    .into_any_element()
            }
            Dialog::Remove { label, .. } => {
                heading = heading.child(title(t("Remove connection").into()));
                actions = actions
                    .child(cancel)
                    .child(submit("database-dialog-remove", "Remove"));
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
                    actions =
                        actions.child(button("database-filter-clear", "Clear filter").on_click(
                            cx.listener(move |view, _, window, cx| {
                                view.close_dialog(window, cx);
                                view.browse(tab, cx, |grid| {
                                    grid.filters.retain(|entry| entry.column != column);
                                    grid.offset = 0;
                                });
                            }),
                        ));
                }
                actions = actions
                    .child(cancel)
                    .child(submit("database-filter-apply", "Apply filter").primary());
                let selected = OPERATORS
                    .iter()
                    .find(|entry| entry.0 == *operator)
                    .map_or("Contains", |entry| entry.1);
                let select = div()
                    .id("database-operator")
                    .flex()
                    .items_center()
                    .justify_between()
                    .h(px(32.))
                    .px(px(9.))
                    .rounded(px(4.))
                    .border_1()
                    .border_color(rgb(theme.control_border))
                    .bg(rgb(theme.control))
                    .text_size(ui_text(12.))
                    .text_color(rgb(theme.text))
                    .cursor_pointer()
                    .tab_index(0)
                    .child(t(selected))
                    .child(icon("chevron-down", 12., theme.muted))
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
                        body.child(field_label("Value", theme).child(Input::new(input)))
                    })
                    .into_any_element()
            }
            Dialog::Results { tab, copy, format } => {
                width = 440.;
                let count = self.result_count(*tab, cx).to_string();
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
                actions = actions.child(cancel).child(
                    submit(
                        "database-results-submit",
                        if *copy { "Copy" } else { "Export" },
                    )
                    .primary(),
                );
                let mut cards = div().flex().flex_wrap().gap(px(8.));
                for (index, &(option, description)) in FORMATS.iter().enumerate() {
                    let checked = option == *format;
                    cards = cards.child(
                        div()
                            .id(("database-format", index))
                            .flex()
                            .items_start()
                            .gap(px(8.))
                            .w(px(195.))
                            .p(px(10.))
                            .rounded(px(6.))
                            .border_1()
                            .border_color(rgb(if checked {
                                theme.accent
                            } else {
                                theme.control_border
                            }))
                            .bg(rgb(if checked {
                                theme.accent_soft
                            } else {
                                theme.control
                            }))
                            .cursor_pointer()
                            .tab_index(0)
                            .child(
                                div()
                                    .flex_none()
                                    .mt(px(1.))
                                    .size(px(14.))
                                    .rounded_full()
                                    .border_1()
                                    .border_color(rgb(if checked {
                                        theme.accent
                                    } else {
                                        theme.control_border
                                    }))
                                    .when(checked, |radio| radio.border_4()),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap(px(3.))
                                    .child(
                                        div()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(option.label()),
                                    )
                                    .child(note(t(description).into(), theme)),
                            )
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
                    .gap(px(7.))
                    .child(note(t("Format").into(), theme))
                    .child(cards)
                    .into_any_element()
            }
            Dialog::Details { number, fields } => {
                heading = heading
                    .child(title(tf("Row {0}", &[&number.to_string()])))
                    .child(
                        icon_button("database-details-close", "x", t("Close"), theme).on_click(
                            cx.listener(|view, _, window, cx| view.close_dialog(window, cx)),
                        ),
                    );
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
                            .child(div().flex_1().min_w_0().map(|cell| match value {
                                Some(value) => cell.child(value.clone()),
                                None => cell.italic().text_color(rgb(theme.muted)).child("NULL"),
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
                if *nullable {
                    let null = *null;
                    actions = actions.child(
                        div()
                            .id("database-cell-null")
                            .mr_auto()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .cursor_pointer()
                            .tab_index(0)
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .size(px(13.))
                                    .rounded(px(3.))
                                    .border_1()
                                    .border_color(rgb(theme.control_border))
                                    .when(null, |check| {
                                        check.child(icon("check", 11., theme.accent))
                                    }),
                            )
                            .child(t("Set to NULL"))
                            .on_click(cx.listener(|view, _, _, cx| {
                                if let Some(Dialog::Cell { null, .. }) = &mut view.dialog {
                                    *null = !*null;
                                    cx.notify();
                                }
                            })),
                    );
                }
                actions = actions.child(cancel).child(
                    submit(
                        "database-cell-save",
                        if self.busy { "Saving…" } else { "Save" },
                    )
                    .primary()
                    .disabled(self.busy || next == *original),
                );
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(
                        div()
                            .flex()
                            .justify_between()
                            .gap(px(12.))
                            .child(div().font_weight(FontWeight::SEMIBOLD).child(name.clone()))
                            .child(note(tf("Row {0}", &[&number.to_string()]), theme)),
                    )
                    .child(
                        div()
                            .font_family("Menlo")
                            .child(Textarea::new(input).disabled(self.busy)),
                    )
                    .child(note(t("Shift+Enter adds a new line.").into(), theme))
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
                actions = actions.child(cancel).child(
                    submit(
                        "database-row-submit",
                        if self.busy {
                            "Working…"
                        } else if matches!(form.kind, Kind::Edit(_)) {
                            "Save changes"
                        } else {
                            label
                        },
                    )
                    .primary()
                    .disabled(self.busy || !form.can_submit(cx)),
                );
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
                    .child(self.row_fields(form, theme, cx))
                    .into_any_element()
            }
            Dialog::SearchDocument(form) => {
                heading = heading.child(title(t(form.title()).into()));
                let submit = submit(
                    "search-document-submit",
                    if form.deleting() {
                        "Delete document"
                    } else {
                        "Save"
                    },
                )
                .disabled(self.busy);
                actions = actions.child(cancel).child(if form.deleting() {
                    submit.danger()
                } else {
                    submit.primary()
                });
                form.body(self.busy).into_any_element()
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
                actions = actions
                    .child(cancel)
                    .child(submit("database-write-submit", "Apply changes").primary());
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
                actions = actions.child(cancel).child(
                    submit(
                        "database-delete-submit",
                        if self.busy {
                            "Working…"
                        } else {
                            "Delete rows"
                        },
                    )
                    .danger(),
                );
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
        let surface = div()
            .track_focus(&self.dialog_focus)
            .occlude()
            // Taken before the text area, so no newline is typed first: Enter
            // saves a cell (Shift+Enter breaks the line), ⌘↵ submits a row form.
            .capture_action(cx.listener(|view, action: &Enter, window, cx| {
                let submits = match view.dialog {
                    Some(Dialog::Cell { .. }) => !action.shift,
                    Some(Dialog::Row(_) | Dialog::SearchDocument(_)) => action.secondary,
                    _ => false,
                };
                if submits {
                    cx.stop_propagation();
                    view.submit_dialog(window, cx);
                }
            }))
            .on_key_down(cx.listener(|view, event: &KeyDownEvent, window, cx| {
                let keys = &event.keystroke;
                if keys.key == "escape" {
                    cx.stop_propagation();
                    if !view.snippet_cancel(window, cx) {
                        view.close_dialog(window, cx);
                    }
                }
            }))
            .flex()
            .flex_col()
            .gap(px(16.))
            .w(px(width))
            .p(px(16.))
            .rounded(px(9.))
            .border_1()
            .border_color(rgb(theme.control_border))
            .bg(rgb(theme.frame))
            .shadow_lg()
            .text_size(ui_text(12.))
            .text_color(rgb(theme.text))
            .child(heading)
            .child(body)
            .children(
                self.dialog_error
                    .filter(|_| !matches!(dialog, Dialog::Wizard(_)))
                    .map(|error| div().text_color(rgb(theme.error)).child(t(error))),
            )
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
                        .bg(rgba(0x0000_0066))
                        .on_mouse_down(
                            MouseButton::Left,
                            // A draft is not lost to a stray click.
                            cx.listener(|view, _, window, cx| {
                                if !matches!(
                                    view.dialog,
                                    Some(Dialog::Cell { .. } | Dialog::Row(_))
                                ) {
                                    view.close_dialog(window, cx)
                                }
                            }),
                        )
                        .child(
                            surface
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()),
                        ),
                ),
            )
            .with_priority(1)
            .into_any_element(),
        )
    }
}
