//! History popup, filter chips, result rows and matching text.

use super::*;

impl Pane {
    fn history_rows(
        &self,
        commands: Vec<String>,
        found: &[Found],
        selected: usize,
        query: &str,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let scope = self.history_scope();
        let current = scope.and_then(|scope| self.current_host(scope));
        let by_duration = self.search_open && self.command_history.filter.sort == Sort::Duration;
        let details = if found.is_empty() {
            scope
                .map(|scope| History::details(self.history_entries(scope, cx), &commands))
                .unwrap_or_else(|| vec![Entry::default(); commands.len()])
        } else {
            found.iter().map(|found| found.latest.clone()).collect()
        };
        let count = commands.len();
        let now = now_ms();
        let home = self.terminal.shell_context().catalog.home.clone();
        let font = Prefs::get(cx).terminal_font(cx);
        let rows = commands
            .into_iter()
            .zip(details)
            .enumerate()
            .rev()
            .map(|(index, (command, entry))| {
                let chosen = index == selected;
                let line = command.replace('\n', " ⏎ ");
                let marked = matched(&line, query);
                let failed = entry.exit_code.filter(|code| *code != 0);
                let when = entry
                    .started_at
                    .map(|started| ago(now.saturating_sub(started)));
                let folder =
                    entry
                        .cwd
                        .as_deref()
                        .map(|cwd| match cwd.strip_prefix(home.as_str()) {
                            Some(rest)
                                if !home.is_empty()
                                    && (rest.is_empty() || rest.starts_with('/')) =>
                            {
                                format!("~{rest}")
                            }
                            _ => cwd.to_owned(),
                        });
                let stats = found.get(index);
                let uses = stats
                    .filter(|found| found.uses > 1)
                    .map(|found| format!("×{}", found.uses));
                let longest = stats
                    .filter(|_| by_duration)
                    .and_then(|found| found.longest_ms)
                    .map(milliseconds);
                // Another computer's command is named, and can't be forgotten here.
                let elsewhere = stats
                    .filter(|found| {
                        !scope.is_some_and(|scope| runs_on(scope, &found.host, &current))
                    })
                    .map(|found| {
                        found
                            .host
                            .as_ref()
                            .map_or_else(|| t("Local").to_owned(), HistoryHost::label)
                    });
                // The row stays quiet; everything recorded is in its tooltip.
                let details = [
                    elsewhere.clone(),
                    entry.cwd.clone(),
                    entry.exit_code.map(|code| format!("Exit {code}")),
                    entry.duration_ms.map(milliseconds),
                    stats.map(|found| tf("Used {0} times", &[&found.uses.to_string()])),
                    when.clone(),
                ]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(" · ");
                let forgotten = command.clone();
                let saved = command.clone();
                // The newest command sits at the bottom even in a short list.
                let top = index + 1 == count;
                let meta =
                    div()
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap(px(10.))
                        .text_size(ui_text(11.))
                        .text_color(rgb(theme.muted))
                        .group_hover("history-row", |meta| meta.invisible())
                        .children(elsewhere.clone().map(|host| {
                            div().flex_none().text_color(rgb(theme.accent)).child(host)
                        }))
                        .children(uses.map(|uses| div().flex_none().child(uses)))
                        .children(longest.map(|longest| div().flex_none().child(longest)))
                        .children(folder.map(|folder| div().min_w_0().truncate().child(folder)))
                        .children(failed.map(|code| {
                            div()
                                .flex_none()
                                .text_color(rgb(theme.error))
                                .child(format!("Exit {code}"))
                        }))
                        .children(when.map(|when| div().flex_none().child(when)));
                // The actions take the details' place while the row is hovered.
                let actions = div()
                    .absolute()
                    .right_0()
                    .flex()
                    .invisible()
                    .group_hover("history-row", |actions| actions.visible())
                    .child(
                        icon_button(("history-save", index), "save", t("Save command"), theme)
                            .size(px(24.))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                if this.search_open {
                                    if this.result_command(index, cx) != Some(saved.as_str()) {
                                        return;
                                    }
                                    this.search_index = index;
                                } else if let Some(nav) = &mut this.nav {
                                    nav.index = index.min(nav.matches.len() - 1);
                                }
                                window.dispatch_action(Box::new(crate::workspace::SaveCommand), cx);
                            })),
                    )
                    .children(elsewhere.is_none().then(|| {
                        icon_button(
                            ("history-forget", index),
                            "x",
                            t("Remove from history"),
                            theme,
                        )
                        .size(px(24.))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.forget(forgotten.clone(), cx)
                        }))
                    }));
                crate::ui::list_row(("history-row", index), chosen, theme)
                    .group("history-row")
                    .relative()
                    .h(px(30.))
                    .gap(px(16.))
                    .px(px(10.))
                    .when(top, |row| row.mt_auto())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if this.search_open {
                            if this.result_command(index, cx) == Some(command.as_str()) {
                                this.choose(index, window, cx);
                            }
                        } else if let Some(mut nav) = this.nav.take() {
                            nav.index = index.min(nav.matches.len() - 1);
                            let command = nav.matches[nav.index].clone();
                            this.set_draft(&command, window, cx);
                        }
                    }))
                    .when(!details.is_empty(), |row| {
                        row.tooltip(move |window, cx| {
                            crate::ui::tooltip(details.clone()).build(window, cx)
                        })
                    })
                    .children(chosen.then(|| {
                        div()
                            .absolute()
                            .left_0()
                            .top(px(8.))
                            .bottom(px(8.))
                            .w(px(2.))
                            .rounded_full()
                            .bg(rgb(theme.accent))
                    }))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_family(font.clone())
                            .when(chosen, |text| text.text_color(rgb(theme.heading)))
                            .child(StyledText::new(line).with_highlights(marked)),
                    )
                    .child(
                        div()
                            .flex_none()
                            .max_w(relative(0.5))
                            .min_w(px(52.))
                            .child(meta),
                    )
                    .child(div().absolute().right(px(6.)).top(px(3.)).child(actions))
            })
            .collect::<Vec<_>>();
        div()
            .id("history-list")
            .flex()
            .flex_col()
            .gap(px(1.))
            .flex_1()
            .min_h_0()
            .p(px(4.))
            .overflow_y_scroll()
            .track_scroll(&self.history_scroll)
            .children(rows)
    }

    /// The filters of the search, each a button that steps to its next value.
    fn filter_row(&self, theme: Theme, cx: &mut Context<Self>) -> Div {
        let history = &self.command_history;
        let filter = &history.filter;
        let hosts = match &filter.hosts {
            Hosts::Current => t("This host").to_owned(),
            Hosts::Every => t("All hosts").to_owned(),
            Hosts::Local => t("Local").to_owned(),
            Hosts::Server(host) => host.label(),
        };
        let outcome = match filter.outcome {
            Outcome::Any => t("Any status"),
            Outcome::Succeeded => t("Succeeded"),
            Outcome::Failed => t("Failed"),
        };
        let period = match filter.period {
            Period::Any => t("Any time"),
            Period::Hour => t("Last hour"),
            Period::Day => t("Last 24 hours"),
            Period::Week => t("Last 7 days"),
            Period::Month => t("Last 30 days"),
        };
        let sort = match filter.sort {
            Sort::Match => t("Best match"),
            Sort::Recent => t("Recent"),
            Sort::MostUsed => t("Most used"),
            Sort::Duration => t("Longest"),
        };
        let chips = Chip::EVERY
            .into_iter()
            .filter(|chip| *chip != Chip::Clear || filter.active())
            .map(|chip| {
                let (id, label, on, enabled, hint) = match chip {
                    Chip::Directory => (
                        "filter-directory",
                        t("This folder").to_owned(),
                        filter.directory,
                        true,
                        t("Only commands run in the current folder"),
                    ),
                    Chip::Project => (
                        "filter-project",
                        t("This project").to_owned(),
                        filter.project,
                        history.project_root.is_some(),
                        t("Only commands run in the current Git repository"),
                    ),
                    Chip::Hosts => (
                        "filter-hosts",
                        hosts.clone(),
                        filter.hosts != Hosts::Current,
                        true,
                        t("Choose the host"),
                    ),
                    Chip::Outcome => (
                        "filter-outcome",
                        outcome.to_owned(),
                        filter.outcome != Outcome::Any,
                        true,
                        t("Filter by exit status"),
                    ),
                    Chip::Period => (
                        "filter-period",
                        period.to_owned(),
                        filter.period != Period::Any,
                        true,
                        t("Filter by time"),
                    ),
                    Chip::Sort => (
                        "filter-sort",
                        format!("↕ {sort}"),
                        filter.sort != Sort::Match,
                        true,
                        t("Sort order"),
                    ),
                    Chip::Clear => (
                        "filter-clear",
                        t("Clear filters").to_owned(),
                        false,
                        true,
                        t("Show all history again"),
                    ),
                };
                let tooltip = format!("{hint} (Alt+{})", chip.key().to_uppercase());
                crate::ui::chip(id, label, on, enabled, theme)
                    .debug_selector(move || id.into())
                    .tooltip(move |window, cx| {
                        crate::ui::tooltip(tooltip.clone()).build(window, cx)
                    })
                    .when(enabled, |button| {
                        button.on_click(cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.step_filter(chip, cx);
                            this.search.focus_handle(cx).focus(window, cx);
                        }))
                    })
            });
        div()
            .flex_none()
            .flex()
            .flex_wrap()
            .gap(px(4.))
            .px(px(8.))
            .py(px(5.))
            .border_t_1()
            .border_color(rgb(theme.line))
            .children(chips)
    }

    /// RaKit's history panels: by prefix on ↑, searchable on Ctrl+R.
    pub(in crate::pane) fn render_history(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let height = window.viewport_size().height;
        let theme = Prefs::get(cx).theme;
        let panel = crate::ui::popup(theme).absolute().bottom_0();
        let footer = || {
            div()
                .flex_none()
                .flex()
                .items_center()
                .px(px(10.))
                .border_t_1()
                .border_color(rgb(theme.line))
        };
        let hint = |key: &'static str, label: &'static str| {
            div()
                .flex()
                .items_center()
                .gap(px(5.))
                .child(crate::ui::keycap(key, theme).text_size(ui_text(10.)))
                .child(label)
        };
        let panel = if let Some(nav) = self.nav.as_ref() {
            panel
                .left_0()
                .right_0()
                .max_h(px(260.).min(height * 0.35))
                .child(self.history_rows(
                    nav.matches.clone(),
                    &[],
                    nav.index,
                    &nav.draft,
                    theme,
                    cx,
                ))
                .child(
                    footer()
                        .gap(px(12.))
                        .py(px(5.))
                        .text_size(ui_text(11.))
                        .text_color(rgb(theme.muted))
                        .child(div().flex_1().child(t("History")))
                        .child(hint("↑↓", t("Navigate")))
                        .child(hint("Esc", t("Close")))
                        .child(
                            icon_button("history-dismiss", "x", t("Dismiss suggestions"), theme)
                                .size(px(20.))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.history_cancel(&Escape, window, cx)
                                })),
                        ),
                )
        } else if self.search_open {
            let results = self.results(cx).to_vec();
            let filtered = self.command_history.filter.active();
            let chips = self.filter_row(theme, cx);
            let count = results.len();
            let selected = self.search_index.min(count.saturating_sub(1));
            let query = self.search.read(cx).value();
            let step = move |this: &mut Self, index: usize, cx: &mut Context<Self>| {
                this.search_index = index;
                this.history_scroll
                    .scroll_to_item(count.saturating_sub(index + 1));
                cx.stop_propagation();
                cx.notify();
            };
            panel
                .left_0()
                .w(self.history_width)
                .max_w_full()
                .max_h(px(340.).min(height * 0.6))
                // Older results sit higher up.
                .key_context("TerminalComposer HistorySearch")
                .capture_action(cx.listener(Self::search_shortcut))
                .capture_action(cx.listener(move |this, _: &MoveUp, _, cx| {
                    step(this, (selected + 1).min(count.saturating_sub(1)), cx)
                }))
                .capture_action(cx.listener(move |this, _: &MoveDown, _, cx| {
                    step(this, selected.saturating_sub(1), cx)
                }))
                .capture_action(cx.listener(|this, _: &Escape, window, cx| {
                    cx.stop_propagation();
                    this.close_search(window, cx);
                }))
                // Tab stays in the field.
                .capture_action(|_: &IndentInline, _, cx| cx.stop_propagation())
                .capture_action(|_: &OutdentInline, _, cx| cx.stop_propagation())
                .capture_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                    let key = &event.keystroke;
                    if key.modifiers.alt
                        && !key.modifiers.control
                        && !key.modifiers.platform
                        && !this.search.read(cx).is_composing()
                        && let Some(chip) =
                            Chip::EVERY.into_iter().find(|chip| chip.key() == key.key)
                    {
                        cx.stop_propagation();
                        this.step_filter(chip, cx);
                        return;
                    }
                    if !key.modifiers.control
                        || key.modifiers.platform
                        || key.modifiers.alt
                        || this.search.read(cx).is_composing()
                    {
                        return;
                    }
                    match key.key.as_str() {
                        "p" => step(this, (selected + 1).min(count.saturating_sub(1)), cx),
                        "n" => step(this, selected.saturating_sub(1), cx),
                        "c" => {
                            cx.stop_propagation();
                            this.close_search(window, cx);
                        }
                        _ => {}
                    }
                }))
                .on_mouse_down_out(cx.listener(|this, _, _, cx| this.dismiss_search(cx)))
                // Its right edge resizes the panel.
                .child(
                    resize_handle(
                        "history-resize",
                        Axis::Horizontal,
                        HandleLine::End,
                        false,
                        theme,
                    )
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .right_0()
                    .on_drag(HistoryResize(cx.entity_id()), |_, _, _, cx| {
                        cx.new(|_| gpui::Empty)
                    }),
                )
                .child(if results.is_empty() {
                    div()
                        .p(px(10.))
                        .text_size(ui_text(11.))
                        .text_color(rgb(theme.muted))
                        .child(
                            if self
                                .command_history
                                .search
                                .as_ref()
                                .is_some_and(|search| search.results.is_none())
                            {
                                t("Searching command history…")
                            } else if filtered {
                                t("No command matches these filters.")
                            } else {
                                t("No matching command history.")
                            },
                        )
                        .into_any_element()
                } else {
                    let commands = results.iter().map(|found| found.command.clone()).collect();
                    self.history_rows(commands, &results, selected, &query, theme, cx)
                        .into_any_element()
                })
                .child(chips)
                .child(
                    footer()
                        .gap(px(8.))
                        .py(px(6.))
                        .child(icon("search", 14., theme.muted))
                        .child(
                            div()
                                .flex_1()
                                .mx(px(-10.))
                                .font_family(Prefs::get(cx).terminal_font(cx))
                                .child(
                                    Input::new(&self.search)
                                        .appearance(false)
                                        .aria_label(t("Search command history")),
                                ),
                        )
                        .child(
                            icon_button("history-close", "x", t("Dismiss suggestions"), theme)
                                .size(px(24.))
                                .on_click(
                                    cx.listener(|this, _, window, cx| {
                                        this.close_search(window, cx)
                                    }),
                                ),
                        ),
                )
        } else {
            return None;
        };
        // A zero-height anchor above the composer; the panel grows upwards over the output.
        // Keep history above a prompt near the bottom, or below one near the top.
        let bottom = if self.shell_mode() && self.caret_cell.0 >= usize::from(self.size.rows) / 2 {
            self.inline_height + crate::pane::PAD
        } else {
            px(2.)
        };
        let inset = px(crate::ui::COMPOSER_MARGIN);
        let anchor = div()
            .absolute()
            .bottom(bottom)
            .left(inset)
            .right(inset)
            .h_0()
            .on_drag_move(
                cx.listener(|this, event: &DragMoveEvent<HistoryResize>, _, cx| {
                    if event.drag(cx).0 == cx.entity_id() {
                        this.history_width =
                            (event.event.position.x - event.bounds.left()).max(px(280.));
                        cx.notify();
                    }
                }),
            )
            .child(panel.rise_in("history-panel"));
        Some(
            div()
                .relative()
                .flex_none()
                .h_0()
                .child(anchor)
                .into_any_element(),
        )
    }
}

/// Dragging the search panel's edge, for the pane that owns it.
struct HistoryResize(EntityId);

/// Mark fuzzy hits by character index, then convert to GPUI's byte ranges.
fn matched(line: &str, query: &str) -> Vec<(std::ops::Range<usize>, HighlightStyle)> {
    let terms = query.split_whitespace().collect::<Vec<_>>();
    let Some((_, indices)) = crate::history::fuzzy(line, &terms) else {
        return Vec::new();
    };
    let bold = HighlightStyle {
        font_weight: Some(FontWeight::BOLD),
        ..Default::default()
    };
    line.char_indices()
        .enumerate()
        .filter(|(index, _)| indices.binary_search(index).is_ok())
        .map(|(_, (byte, c))| (byte..byte + c.len_utf8(), bold))
        .collect()
}
