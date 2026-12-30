//! Dashboard controls and session cards.

use super::{
    Session, Workspace,
    filters::{Listing, Row, STATES},
};
use crate::{
    icons::{icon, short_path},
    palette::Choice,
    pane::agent_icon,
    prefs::{Prefs, ui_text},
    ui,
};
use gpui::{prelude::*, *};
use rakit_core::{
    i18n::{t, tf},
    theme::Theme,
};
use rakit_terminal::{AgentStatus as Status, git};

impl Workspace {
    pub(in crate::workspace) fn dashboard_page(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let d = self.dashboard.as_ref().unwrap();
        let theme = Prefs::get(cx).theme;
        let Listing { counts, rows } = d.listing(self, cx);
        let total: usize = counts.iter().sum();
        let empty = rows.is_empty();
        let cards = rows
            .into_iter()
            .map(|row| self.dashboard_card(row, &d.snapshot, theme, cx));
        let waiting = STATES
            .iter()
            .zip(counts)
            .find(|((status, _), _)| *status == Some(Status::Blocked))
            .map_or(0, |(_, n)| n);
        let unreported = STATES
            .iter()
            .zip(counts)
            .any(|((status, _), n)| status.is_none() && n > 0);
        let header = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .text_size(ui_text(18.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(theme.heading))
                            .child(t("Agent Dashboard")),
                    )
                    .when(total > 0, |title| {
                        title.child(
                            div()
                                .text_size(ui_text(12.))
                                .text_color(rgb(if waiting > 0 {
                                    theme.warning
                                } else {
                                    theme.muted
                                }))
                                .child(if waiting > 0 {
                                    tf("{0} waiting for you", &[&waiting.to_string()])
                                } else {
                                    tf("{0} active", &[&total.to_string()])
                                }),
                        )
                    }),
            )
            .child(
                ui::icon_button("refresh-agents", "refresh", t("Refresh Git"), theme).on_click(
                    cx.listener(|ws, _, _, cx| {
                        if let Some(d) = &mut ws.dashboard {
                            d.paths.clear();
                        }
                        ws.sync_dashboard(cx);
                    }),
                ),
            )
            .child(
                ui::action_button("inbox", "bell", t("Agent Inbox"), theme.secondary, theme)
                    .on_click(
                        cx.listener(|ws, _, window, cx| ws.open_palette("agents:", window, cx)),
                    ),
            );
        // Only states that have agents, so the row never reads as a wall of zeros.
        let chips = std::iter::once((0, "All", total))
            .chain(
                STATES
                    .iter()
                    .zip(counts)
                    .enumerate()
                    .map(|(i, ((_, label), n))| (i + 1, *label, n)),
            )
            .filter(|(i, _, n)| *i == 0 || *n > 0 || *i == d.state)
            .map(|(i, label, n)| {
                ui::chip(
                    ("agent-state", i),
                    format!("{}  {n}", t(label)),
                    d.state == i,
                    true,
                    theme,
                )
                .on_click(cx.listener(move |ws, _, _, cx| {
                    if let Some(d) = &mut ws.dashboard {
                        d.state = i;
                        cx.notify();
                    }
                }))
            })
            .collect::<Vec<_>>();
        let search = div()
            .flex()
            .flex_wrap()
            .gap(px(8.))
            .child(
                ui::text_field(
                    &d.search,
                    t("Search agents or directories"),
                    Some("search"),
                    vec![],
                    window,
                    cx,
                    theme,
                )
                .flex_1()
                .min_w(px(200.)),
            )
            // A filter with a single choice filters nothing.
            .children(
                d.filters
                    .iter()
                    .filter(|f| {
                        let f = f.read(cx);
                        f.items.len() > 2 || f.selected > 0
                    })
                    .cloned(),
            );
        let column = div()
            .size_full()
            .max_w(px(880.))
            .flex()
            .flex_col()
            .gap(px(12.))
            .px(px(20.))
            .child(header)
            .child(search)
            .when(total > 0, |page| {
                page.child(div().flex().flex_wrap().gap(px(6.)).children(chips))
            })
            .when(empty, |page| {
                let state = ui::empty_state(
                    "terminal",
                    if total == 0 {
                        t("No active CLI agents.")
                    } else {
                        t("No matches")
                    },
                    theme,
                );
                page.child(state.when(total == 0, |state| {
                    state.child(div().text_color(rgb(theme.secondary)).child(t(
                        "Run a CLI agent such as claude or codex in a terminal and it shows up here.",
                    )))
                }))
            })
            .when(!empty, |page| {
                page.child(
                    div()
                        .id("agent-rows")
                        .flex_1()
                        .min_h_0()
                        .flex()
                        .flex_col()
                        .gap(px(8.))
                        .overflow_y_scroll()
                        .children(cards)
                        .when(unreported, |list| {
                            list.child(
                                div()
                                    .flex()
                                    .flex_none()
                                    .flex_wrap()
                                    .items_center()
                                    .gap(px(8.))
                                    .text_size(ui_text(12.))
                                    .text_color(rgb(theme.muted))
                                    .child(t(
                                        "Waiting and finished states need the agent's status hooks.",
                                    ))
                                    .child(
                                        ui::button("status-hooks", t("Set up status hooks"), theme)
                                            .on_click(cx.listener(|ws, _, window, cx| {
                                                ws.run_choice(
                                                    Choice::Settings("Terminal", "Agents", None),
                                                    window,
                                                    cx,
                                                )
                                            })),
                                    ),
                            )
                        }),
                )
            });
        div()
            .size_full()
            .flex()
            .justify_center()
            .py(px(16.))
            .text_size(ui_text(13.))
            .text_color(rgb(theme.secondary))
            .child(column)
    }

    fn dashboard_card(
        &self,
        row: Row<'_>,
        snapshot: &super::Snapshot,
        theme: Theme,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let Row {
            id,
            tab_index,
            pane_index,
            session: s,
        } = row;
        let root = snapshot.project(s);
        let local_root = s
            .cwd
            .as_ref()
            .filter(|_| !s.remote)
            .and_then(|p| snapshot.roots.get(p));
        let summary = if s.remote {
            self.views[&id].pane.read(cx).git_summary()
        } else {
            local_root.and_then(|p| snapshot.summaries.get(p)?.as_ref())
        };
        let location = format!(
            "{} {} · {} {}",
            t("Tab"),
            tab_index + 1,
            t("Pane"),
            pane_index + 1,
        );
        let manage = local_root.map(|_| {
            ui::icon_button(("manage", id), "list-tree", t("Worktree Manager"), theme)
                .debug_selector(move || format!("dashboard-manage-{id}"))
                .on_click(cx.listener(move |ws, _, window, cx| {
                    // The card below would only focus the pane.
                    cx.stop_propagation();
                    if !ws.focus_agent(id, window, cx) {
                        return;
                    }
                    ws.toggle_git(window, cx);
                    if let Some(panel) = &ws.git {
                        panel.update(cx, |p, cx| p.manage_worktrees(window, cx));
                    }
                }))
        });
        agent_card(("agent", id), s, root, summary, location, theme)
            .debug_selector(move || format!("dashboard-{tab_index}-{pane_index}"))
            .children(manage)
            .child(icon("chevron-right", 16., theme.muted))
            .on_click(cx.listener(move |ws, _, window, cx| {
                ws.focus_agent(id, window, cx);
            }))
    }
}

fn elapsed(secs: u64) -> String {
    match (secs / 3600, secs / 60 % 60, secs % 60) {
        (0, 0, s) => format!("{s}s"),
        (0, m, s) => format!("{m}m {s:02}s"),
        (h, m, _) => format!("{h}h {m:02}m"),
    }
}

/// One session: its logo, state, project and worktree, then where it runs. The
/// caller adds the actions and the click.
fn agent_card(
    id: impl Into<ElementId>,
    s: &Session,
    root: Option<&str>,
    summary: Option<&git::Summary>,
    location: String,
    theme: Theme,
) -> Stateful<Div> {
    let (label, color) = match s.status {
        None => (t("Active"), theme.accent),
        Some(Status::Working) => (t("Running"), theme.accent),
        status => crate::workspace::tab_card::agent_state(status, theme),
    };
    let line = || div().flex().items_center().gap(px(6.)).min_w_0();
    let project = root
        .and_then(|root| root.trim_end_matches('/').rsplit('/').next())
        .filter(|name| !name.is_empty());
    let path = s.cwd.as_deref().map_or_else(
        || "—".into(),
        |cwd| {
            if s.remote {
                cwd.to_owned()
            } else {
                short_path(cwd)
            }
        },
    );
    let git = summary.map(|g| {
        line()
            .text_size(ui_text(12.))
            .child(icon("git-branch", 13., theme.muted))
            .child(div().truncate().child(g.branch.clone()))
            .child(
                div()
                    .flex_none()
                    .text_color(rgb(theme.muted))
                    .child(format!(
                        "· {}: {} {}",
                        t("Worktree total"),
                        g.files,
                        t("files")
                    )),
            )
            .children(g.lines.as_ref().map(|n| {
                line()
                    .flex_none()
                    .child(
                        div()
                            .text_color(rgb(theme.success))
                            .child(format!("+{}", n.added)),
                    )
                    .child(
                        div()
                            .text_color(rgb(theme.error))
                            .child(format!("−{}", n.removed)),
                    )
            }))
    });
    let info = div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(4.))
        .child(
            line()
                .flex_wrap()
                .child(
                    div()
                        .text_color(rgb(theme.heading))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(s.name),
                )
                .child(ui::badge(label.into(), Some(color), theme).text_size(ui_text(11.)))
                .when(s.remote, |row| {
                    row.child(ui::badge("SSH".into(), None, theme).text_size(ui_text(11.)))
                }),
        )
        .child(
            line()
                .children(project.map(|name| {
                    div()
                        .flex_none()
                        .text_color(rgb(theme.text))
                        .child(name.to_owned())
                }))
                .child(div().truncate().text_color(rgb(theme.muted)).child(path)),
        )
        .children(git);
    ui::grid_card(id, theme)
        .flex_row()
        .flex_none()
        .items_center()
        .gap(px(12.))
        .cursor_pointer()
        .when(s.status == Some(Status::Blocked), |card| {
            card.border_color(rgb(theme.warning))
        })
        .child(
            div()
                .flex_none()
                .size(px(36.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(ui::CARD_RADIUS))
                .bg(rgb(theme.control))
                .child(icon(agent_icon(s.name), 18., theme.heading)),
        )
        .child(info)
        .child(
            div()
                .flex_none()
                .flex()
                .flex_col()
                .items_end()
                .gap(px(4.))
                .text_size(ui_text(12.))
                .child(
                    line()
                        .child(icon("clock", 13., theme.muted))
                        .child(elapsed(s.since.elapsed().as_secs())),
                )
                .child(div().text_color(rgb(theme.muted)).child(location)),
        )
}
