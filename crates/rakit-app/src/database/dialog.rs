//! Modal dialogs, laid out as RaKit's `.database-dialog`: rename and remove a
//! connection, filter a column, copy or export results, and the row dialogs of
//! `GridDialog.tsx`, `CellEditor.tsx`, and `RowChangeDialog.tsx` (3cab6227).

mod confirmation;
mod connection;
mod render;
mod results;
mod rows;
#[cfg(test)]
mod tests;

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
}
