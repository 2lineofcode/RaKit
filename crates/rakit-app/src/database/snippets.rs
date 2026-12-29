//! Saved snippets dialog, following RaKit's DatabaseSnippets.tsx.
use super::{DatabaseView, dialog::Dialog};
use crate::icons::icon;
use crate::prefs::ui_text;
use crate::ui::{self, Kind};
use gpui::{prelude::*, *};
use gpui_kit::component::input::{InputEvent, InputState, TextareaState};
use rakit_core::{
    database::snippets::{self, Dialect, Snippet},
    i18n::{t, tf},
    theme::Theme,
};

pub struct Library {
    tab: u64,
    dialect: Dialect,
    search: Entity<InputState>,
    items: Vec<(Snippet, FocusHandle)>,
    form: Option<Form>,
    loading: bool,
    _search: Subscription,
    scroll: ScrollHandle,
}

enum Form {
    Save {
        id: Option<i64>,
        name: Entity<InputState>,
        sql: Entity<TextareaState>,
        _submit: Subscription,
    },
    Remove(Snippet),
}

enum Update {
    Load,
    Save {
        id: Option<i64>,
        name: SharedString,
        sql: SharedString,
    },
    Remove(i64),
}

enum Updated {
    Loaded(Vec<Snippet>),
    Saved(Snippet),
    Removed(i64),
}

impl DatabaseView {
    pub(super) fn snippet_dialect(&self, id: u64) -> Option<Dialect> {
        if self.query(id)?.detached {
            return None;
        }
        let profile = self.tabs.iter().find(|tab| tab.id == id)?.profile;
        if self.path(profile).is_some() {
            Some(Dialect::Sqlite)
        } else if self.server_engine(profile) == Some(super::postgres::Engine::Postgres) {
            Some(Dialect::Postgres)
        } else {
            None
        }
    }

    pub(super) fn open_snippets(&mut self, tab: u64, window: &mut Window, cx: &mut Context<Self>) {
        if self.dialog.is_some() {
            return;
        }
        let Some(dialect) = self.snippet_dialect(tab) else {
            return;
        };
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(t("Search snippets")));
        let subscription = cx.observe(&search, |_, _, cx| cx.notify());
        self.show(
            Dialog::Snippets(Library {
                tab,
                dialect,
                search: search.clone(),
                items: Vec::new(),
                form: None,
                loading: true,
                _search: subscription,
                scroll: ScrollHandle::new(),
            }),
            cx,
        );
        search.focus_handle(cx).focus(window, cx);
        self.update_snippets(Update::Load, window, cx);
    }

    fn update_snippets(&mut self, update: Update, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(Dialog::Snippets(library)) = &mut self.dialog else {
            return;
        };
        let search = library.search.clone();
        let dialect = library.dialect;
        let write = !matches!(update, Update::Load);
        self.busy = write;
        self.dialog_error = None;
        library.loading = true;
        let data = self.data.clone();
        cx.spawn_in(window, async move |view, cx| {
            let result = cx
                .background_spawn(async move {
                    match update {
                        Update::Load => snippets::list(&data, dialect).map(Updated::Loaded),
                        Update::Save { id, name, sql } => {
                            snippets::save(&data, dialect, id, &name, &sql).map(Updated::Saved)
                        }
                        Update::Remove(id) => {
                            snippets::remove(&data, dialect, id).map(|()| Updated::Removed(id))
                        }
                    }
                })
                .await;
            let _ = view.update_in(cx, |view, window, cx| {
                if write {
                    view.busy = false;
                }
                let Some(Dialog::Snippets(library)) = &mut view.dialog else {
                    return;
                };
                if library.search != search {
                    return;
                }
                library.loading = false;
                match result {
                    Ok(updated) => {
                        let focus = match updated {
                            Updated::Loaded(items) => {
                                library.items = items
                                    .into_iter()
                                    .map(|item| (item, cx.focus_handle()))
                                    .collect();
                                None
                            }
                            Updated::Saved(saved) => {
                                library.items.retain(|(item, _)| item.id != saved.id);
                                let focus = cx.focus_handle();
                                library.items.push((saved, focus.clone()));
                                library.items.sort_by(|(left, _), (right, _)| {
                                    left.name
                                        .to_lowercase()
                                        .cmp(&right.name.to_lowercase())
                                        .then(left.id.cmp(&right.id))
                                });
                                Some(focus)
                            }
                            Updated::Removed(id) => {
                                library.items.retain(|(item, _)| item.id != id);
                                None
                            }
                        };
                        library.form = None;
                        if write {
                            focus
                                .unwrap_or_else(|| search.focus_handle(cx))
                                .focus(window, cx);
                        }
                    }
                    Err(error) => view.dialog_error = Some(error),
                }
                view.settle_query_quit(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn snippet_edit(&mut self, item: Option<Snippet>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Dialog::Snippets(library)) = &self.dialog else {
            return;
        };
        let id = item.as_ref().map(|item| item.id);
        let text = item
            .as_ref()
            .map(|item| item.sql.clone())
            .unwrap_or_else(|| {
                self.query(library.tab).map_or_else(String::new, |query| {
                    let editor = query.editor.read(cx);
                    let selection = editor.selected_value();
                    if selection.is_empty() {
                        editor.value().to_string()
                    } else {
                        selection.to_string()
                    }
                })
            });
        let name = cx.new(|cx| InputState::new(window, cx).placeholder(t("Recent orders")));
        let sql = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(5, 12)
                .placeholder("SELECT * FROM orders ORDER BY id DESC LIMIT 10;")
        });
        name.update(cx, |input, cx| {
            input.set_value(item.map_or_else(String::new, |item| item.name), window, cx)
        });
        sql.update(cx, |input, cx| input.set_value(text, window, cx));
        let submit = cx.subscribe_in(&name, window, |view, _, event: &InputEvent, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                view.save_snippet_form(window, cx);
            }
        });
        if let Some(Dialog::Snippets(library)) = &mut self.dialog {
            library.form = Some(Form::Save {
                id,
                name: name.clone(),
                sql,
                _submit: submit,
            });
        }
        self.dialog_error = None;
        name.focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    fn save_snippet_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Dialog::Snippets(Library {
            form: Some(Form::Save { id, name, sql, .. }),
            ..
        })) = &self.dialog
        else {
            return;
        };
        let (id, name, sql) = (*id, name.read(cx).value(), sql.read(cx).value());
        if name.trim().is_empty() || sql.trim().is_empty() {
            return;
        }
        self.update_snippets(Update::Save { id, name, sql }, window, cx);
    }

    fn snippet_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Dialog::Snippets(library)) = &self.dialog else {
            return;
        };
        let key = &event.keystroke;
        if key.modifiers.modified()
            || library.form.is_some()
            || !matches!(
                key.key.as_str(),
                "down" | "up" | "home" | "end" | "enter" | "space"
            )
        {
            return;
        }
        let search = library.search.read(cx).value().trim().to_lowercase();
        let matches: Vec<_> = library
            .items
            .iter()
            .filter(|(item, _)| item.name.to_lowercase().contains(&search))
            .collect();
        let current = matches
            .iter()
            .position(|(_, focus)| focus.is_focused(window));
        if matches!(key.key.as_str(), "enter" | "space") {
            if let Some((item, _)) = current.and_then(|index| matches.get(index)) {
                let (tab, sql) = (library.tab, item.sql.clone());
                cx.stop_propagation();
                self.insert_snippet(tab, &sql, window, cx);
            }
            return;
        }
        let next = match key.key.as_str() {
            "down" => matches.get(current.map_or(0, |index| index + 1)).copied(),
            "up" => current
                .and_then(|index| index.checked_sub(1))
                .and_then(|index| matches.get(index))
                .copied(),
            "home" if current.is_some() => matches.first().copied(),
            "end" if current.is_some() => matches.last().copied(),
            _ => None,
        };
        if let Some((item, focus)) = next {
            cx.stop_propagation();
            if let Some(index) = matches
                .iter()
                .position(|(candidate, _)| candidate.id == item.id)
            {
                library.scroll.scroll_to_item(index);
            }
            focus.focus(window, cx);
        } else if current == Some(0) && key.key == "up" {
            cx.stop_propagation();
            library.search.focus_handle(cx).focus(window, cx);
        }
    }

    pub(super) fn snippet_cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.busy {
            return false;
        }
        let Some(Dialog::Snippets(library)) = &mut self.dialog else {
            return false;
        };
        let Some(form) = library.form.take() else {
            return false;
        };
        let previous = match form {
            Form::Save { id, .. } => id,
            Form::Remove(item) => Some(item.id),
        };
        self.dialog_error = None;
        library
            .items
            .iter()
            .find(|(item, _)| Some(item.id) == previous)
            .map_or_else(
                || library.search.focus_handle(cx),
                |(_, focus)| focus.clone(),
            )
            .focus(window, cx);
        cx.notify();
        true
    }

    fn insert_snippet(&mut self, tab: u64, sql: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.close_dialog(window, cx);
        let Some(query) = self.query(tab) else { return };
        let editor = query.editor.read(cx);
        let selection = editor.selected_range();
        let draft = editor.value();
        let sql = sql.replace("\r\n", "\n").replace('\r', "\n");
        if sql.len() >= selection.len()
            && draft.len() - selection.len() + sql.len() > super::query::MAX_QUERY_BYTES
        {
            self.fail(tab, "SQL exceeds the 64 KiB limit.", cx);
            return;
        }
        let start = draft[..selection.start].encode_utf16().count();
        let end = start + draft[selection].encode_utf16().count();
        query.editor.focus_handle(cx).focus(window, cx);
        query.editor.update(cx, |editor, cx| {
            editor.replace_text_in_range(Some(start..end), &sql, window, cx)
        });
    }

    pub(super) fn snippets_body(
        &self,
        library: &Library,
        theme: Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let tab = library.tab;
        let search = library.search.read(cx).value().trim().to_lowercase();
        let button = |id: &'static str, label: &'static str, kind: Kind| {
            ui::dialog_button(id, t(label), kind, !self.busy, theme)
        };
        let can_add = self.writable && !library.loading && library.form.is_none();
        let new_snippet = |id: &'static str, cx: &mut Context<Self>| {
            ui::dialog_button(id, t("New snippet"), Kind::Primary, can_add, theme)
                .flex_none()
                .when(can_add, |add| {
                    add.on_click(
                        cx.listener(|view, _, window, cx| view.snippet_edit(None, window, cx)),
                    )
                })
        };
        let mut body = div()
            .capture_key_down(cx.listener(|view, event, window, cx| {
                view.snippet_key(event, window, cx);
            }))
            .flex()
            .flex_col()
            .gap(px(10.));
        // The form has the panel to itself.
        if library.form.is_none() {
            body = body.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(div().flex_1().min_w_0().child(ui::text_field(
                        &library.search,
                        t("Search snippets"),
                        Some("search"),
                        Vec::new(),
                        window,
                        cx,
                        theme,
                    )))
                    .when(self.writable, |row| {
                        row.child(new_snippet("database-new-snippet", cx))
                    }),
            );
        }
        let cancel = button("database-snippets-cancel", "Cancel", Kind::Plain).on_click(
            cx.listener(|view, _, window, cx| {
                view.snippet_cancel(window, cx);
            }),
        );
        match &library.form {
            Some(Form::Save { name, sql, .. }) => {
                return body
                    .child(ui::form_field(
                        "Snippet name",
                        name,
                        self.busy,
                        window,
                        cx,
                        theme,
                    ))
                    .child(ui::dialog_field(
                        t("SQL"),
                        ui::form_area(sql, self.busy, window, cx, theme).font_family("Menlo"),
                        theme,
                    ))
                    .child(ui::dialog_footer(theme).child(cancel).child(
                        button("database-save-snippet", "Save", Kind::Primary).on_click(
                            cx.listener(|view, _, window, cx| view.save_snippet_form(window, cx)),
                        ),
                    ));
            }
            Some(Form::Remove(item)) => {
                let id = item.id;
                return body
                    .child(tf("Remove snippet “{0}”?", &[&item.name]))
                    .child(ui::dialog_footer(theme).child(cancel).child(
                        button("database-remove-snippet", "Remove", Kind::Danger).on_click(
                            cx.listener(move |view, _, window, cx| {
                                view.update_snippets(Update::Remove(id), window, cx);
                            }),
                        ),
                    ));
            }
            None => {}
        }
        if library.loading {
            return body.child(
                div()
                    .py(px(24.))
                    .text_center()
                    .text_color(rgb(theme.muted))
                    .child(t("Loading…")),
            );
        }
        let mut list = div()
            .id("database-snippet-list")
            .flex()
            .flex_col()
            .max_h(px(300.))
            .overflow_y_scroll()
            .track_scroll(&library.scroll);
        let mut matches = library
            .items
            .iter()
            .filter(|(item, _)| item.name.to_lowercase().contains(&search))
            .peekable();
        if matches.peek().is_none() {
            if self.dialog_error.is_some() && library.items.is_empty() {
                return body.child(
                    button("database-snippets-retry", "Retry", Kind::Plain).on_click(cx.listener(
                        |view, _, window, cx| {
                            view.update_snippets(Update::Load, window, cx);
                        },
                    )),
                );
            }
            let (title, hint) = if search.is_empty() {
                (
                    "No saved snippets",
                    "Save the selected SQL, or the whole query, to reuse it here.",
                )
            } else {
                ("No matching snippets", "Try another name.")
            };
            return body.child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(6.))
                    .py(px(28.))
                    .rounded(px(ui::CARD_RADIUS))
                    .bg(rgb(theme.panel))
                    .child(icon("bookmark", 22., theme.muted))
                    .child(div().font_weight(FontWeight::MEDIUM).child(t(title)))
                    .child(
                        div()
                            .px(px(16.))
                            .text_center()
                            .text_color(rgb(theme.muted))
                            .child(t(hint)),
                    ),
            );
        }
        for (item, focus) in matches {
            let (sql, edit, remove) = (item.sql.clone(), item.clone(), item.clone());
            // One line of the statement is enough to tell snippets apart.
            let preview = item
                .sql
                .split_whitespace()
                .take(40)
                .collect::<Vec<_>>()
                .join(" ");
            list = list.child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(2.))
                    .child(
                        div().flex_1().min_w_0().child(
                            ui::list_row(("database-snippet", item.id as u64), false, theme)
                                .flex()
                                .flex_col()
                                .px(px(10.))
                                .py(px(6.))
                                .tab_index(0)
                                .track_focus(focus)
                                .child(
                                    div()
                                        .truncate()
                                        .font_weight(FontWeight::MEDIUM)
                                        .child(item.name.clone()),
                                )
                                .child(
                                    div()
                                        .truncate()
                                        .font_family("Menlo")
                                        .text_size(ui_text(11.))
                                        .text_color(rgb(theme.muted))
                                        .child(preview),
                                )
                                .on_click(cx.listener(move |view, _, window, cx| {
                                    view.insert_snippet(tab, &sql, window, cx)
                                })),
                        ),
                    )
                    .when(self.writable, |row| {
                        row.child(
                            ui::icon_button(
                                ("database-edit-snippet", edit.id as u64),
                                "pencil",
                                t("Edit snippet"),
                                theme,
                            )
                            .tab_index(0)
                            .on_click(cx.listener(
                                move |view, _, window, cx| {
                                    view.snippet_edit(Some(edit.clone()), window, cx)
                                },
                            )),
                        )
                        .child(
                            ui::icon_button(
                                ("database-delete-snippet", remove.id as u64),
                                "trash",
                                t("Remove snippet"),
                                theme,
                            )
                            .tab_index(0)
                            .on_click(cx.listener(
                                move |view, _, window, cx| {
                                    if let Some(Dialog::Snippets(library)) = &mut view.dialog {
                                        library.form = Some(Form::Remove(remove.clone()));
                                    }
                                    view.dialog_focus.focus(window, cx);
                                    cx.notify();
                                },
                            )),
                        )
                    }),
            );
        }
        body = body.child(list);
        body
    }
}

#[cfg(test)]
mod tests {
    use super::{DatabaseView, Dialect};
    use crate::prefs::Prefs;
    use gpui::{AppContext, TestAppContext};
    use rakit_core::{DataDir, database, settings::Settings};

    #[gpui::test]
    fn keyboard_inserts_saved_sql_into_the_editor_selection(cx: &mut TestAppContext) {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("demo.db");
        rusqlite::Connection::open(&path)
            .unwrap()
            .execute_batch("CREATE TABLE reports(id INTEGER);")
            .unwrap();
        let data = DataDir::new(root.path(), Some(&root.path().join("profile"))).unwrap();
        let profile = database::save_sqlite(&data, None, &path, Some("Demo")).unwrap();
        database::snippets::save(
            &data,
            Dialect::Sqlite,
            None,
            "Reports",
            "SELECT * FROM reports;",
        )
        .unwrap();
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
        cx.run_until_parked();
        cx.update(|window, cx| {
            view.update(cx, |view, cx| {
                view.open_query(profile, "SELECT 1".into(), window, cx);
            })
        });
        cx.run_until_parked();
        cx.simulate_keystrokes(if cfg!(target_os = "linux") {
            "ctrl-a"
        } else {
            "cmd-a"
        });
        cx.update(|window, cx| {
            view.update(cx, |view, cx| {
                view.open_snippets(view.active.unwrap(), window, cx);
            })
        });
        cx.run_until_parked();
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
        cx.simulate_keystrokes("down");
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        assert_eq!(
            view.read_with(cx, |view, cx| {
                assert!(view.dialog.is_none());
                view.query(view.active.unwrap())
                    .unwrap()
                    .editor
                    .read(cx)
                    .value()
                    .to_string()
            }),
            "SELECT * FROM reports;"
        );
    }
}
