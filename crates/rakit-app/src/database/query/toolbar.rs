use super::*;

impl DatabaseView {
    pub(in crate::database) fn query_toolbar(
        &self,
        id: u64,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        let button = |name: &'static str, glyph: &'static str, label: &'static str| {
            icon_button(name, glyph, t(label), theme).size(px(26.))
        };
        let bar = div().flex().flex_none().items_center().gap(px(6.));
        let Some(tab) = self.tabs.iter().find(|tab| tab.id == id) else {
            return bar;
        };
        let embedded = matches!(tab.content, Content::Table(_));
        let query = match &tab.content {
            Content::Table(table) => &table.query,
            Content::Query(query) => query,
            Content::Diagram(_) => return div(),
        };
        let label = self
            .profiles
            .iter()
            .find(|profile| !query.detached && profile.id == tab.profile)
            .map(|profile| profile.label.clone())
            .unwrap_or_else(|| t("Choose a connection").to_owned());
        let running = query.running.clone();
        let target_pending = query.file.as_ref().is_some_and(|file| file.target_pending);
        let run_blocked = self.busy || target_pending || self.query_in_progress();
        let mut bar = bar.when(!embedded, |bar| {
            bar.px(px(8.))
                .py(px(6.))
                .border_b_1()
                .border_color(rgb(theme.line))
        });
        bar = if embedded {
            bar.child(
                div()
                    .flex_1()
                    .text_right()
                    .min_w_0()
                    .truncate()
                    .text_size(ui_text(11.))
                    .text_color(rgb(theme.secondary))
                    .child(label),
            )
        } else {
            let busy = running.is_some() || target_pending || self.busy;
            bar.child(
                crate::ui::value_button(
                    "database-target",
                    if target_pending {
                        t("Saving…").to_owned()
                    } else {
                        label
                    },
                    false,
                    theme,
                )
                .aria_label(t("Choose a connection"))
                .max_w(px(220.))
                .min_w_0()
                .flex_shrink(1.)
                .text_size(ui_text(11.))
                .tab_index(0)
                .when(busy, |select| select.opacity(0.35))
                .on_click(cx.listener(
                    move |view, event: &ClickEvent, window, cx| {
                        if busy {
                            return;
                        }
                        let items = view
                            .profiles
                            .iter()
                            .filter(|profile| {
                                view.supports_query_files(profile.id)
                                    || view.query(id).is_some_and(|query| query.file.is_none())
                                        && view.postgres_query_available(profile.id)
                            })
                            .map(|profile| {
                                Item::text(profile.label.clone(), Command::Target(id, profile.id))
                            })
                            .collect();
                        view.open_menu(event.position(), items, window, cx);
                    },
                )),
            )
        };
        if !embedded
            && self.writable
            && !query.detached
            && query.file.is_none()
            && self.supports_query_files(tab.profile)
        {
            bar =
                bar.child(
                    icon_button(
                        "database-save-query",
                        "save-as",
                        t("Save query as file"),
                        theme,
                    )
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.query_save_shortcut(id, window, cx)
                    })),
                );
        }
        let mut actions = div().flex().flex_none().gap(px(5.)).ml_auto();
        actions = actions.child(match running {
            Some(running) => crate::ui::action_button(
                "database-stop",
                "debug-stop",
                t("Cancel query"),
                theme.error,
                theme,
            )
            .on_click(cx.listener(move |view, _, _, cx| {
                view.cancel_query(id, &running, cx);
            })),
            None => {
                crate::ui::action_button("database-run", "play", t("Run"), theme.success, theme)
                    .bg(rgb(theme.control))
                    .tooltip({
                        let hint = "Run statement or selection";
                        move |window, cx| {
                            crate::ui::tooltip(format!(
                                "{} {}",
                                t(hint),
                                if cfg!(target_os = "linux") {
                                    "Ctrl+Enter"
                                } else {
                                    "⌘↩"
                                }
                            ))
                            .build(window, cx)
                        }
                    })
                    .when(run_blocked, |button| button.opacity(0.35))
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if !run_blocked {
                            view.run(id, window, cx);
                        }
                    }))
            }
        });
        actions = actions.child(
            button("database-plan", "list-tree", "Explain query plan")
                .tab_index(0)
                .when(run_blocked, |button| button.opacity(0.35))
                .on_click(cx.listener(move |view, _, window, cx| {
                    if !run_blocked {
                        view.run_editor(id, true, window, cx);
                    }
                })),
        );
        if self.snippet_dialect(id).is_some() {
            actions = actions.child(
                button("database-snippets", "bookmark", "SQL snippets").on_click(
                    cx.listener(move |view, _, window, cx| view.open_snippets(id, window, cx)),
                ),
            );
        }
        if !embedded
            && !query.detached
            && crate::prefs::Prefs::get(cx).settings.ai.enabled
            && crate::prefs::Prefs::get(cx).settings.ai_features.sql
            && (self.path(tab.profile).is_some()
                || self.server_engine(tab.profile) == Some(postgres::Engine::Postgres))
        {
            let disabled = self.query_in_progress();
            actions = actions.child(
                button("database-sql-ai", "sparkles", "SQL AI")
                    .when(disabled, |button| button.opacity(0.35))
                    .on_click(
                        cx.listener(move |view, _, window, cx| view.open_sql_ai(id, window, cx)),
                    ),
            );
        }
        if embedded
            && !query.postgres_write
            && (query.running.is_none()
                || self.query_engine(id) != Some(postgres::Engine::Postgres))
            && (query.has_result() || query.note.is_some())
        {
            actions = actions.child(
                button("database-show-table", "table", "Show table data").on_click(cx.listener(
                    move |view, _, _, cx| {
                        view.show_table_data(id, cx);
                    },
                )),
            );
        }
        if !embedded
            && matches!(
                self.query_engine(id),
                None | Some(postgres::Engine::Postgres)
            )
        {
            actions = actions.child(
                button("database-format", "list-flat", "Format SQL").on_click(
                    cx.listener(move |view, _, window, cx| view.format_sql(id, window, cx)),
                ),
            );
        }
        bar.child(actions)
    }
}
