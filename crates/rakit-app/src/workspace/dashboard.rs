use super::Workspace;
use crate::{
    dropdown::{Dropdown, Picked},
    icons::{icon, short_path},
    palette::Choice,
    pane::agent_icon,
    prefs::{Prefs, ui_text},
    ui,
};
use gpui::{prelude::*, *};
use gpui_kit::component::input::{InputEvent, InputState};
use rakit_core::{
    i18n::{t, tf},
    theme::Theme,
};
use rakit_terminal::{AgentStatus as Status, ShellContext, git};
use std::{
    collections::{BTreeSet, HashMap},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

const STATES: [(Option<Status>, &str); 6] = [
    (Some(Status::Working), "Running"),
    (Some(Status::Blocked), "Waiting for you"),
    (Some(Status::Done), "Done"),
    (Some(Status::Failed), "Failed"),
    (Some(Status::Cancelled), "Cancelled"),
    (None, "Active"),
];

pub(super) struct Session {
    name: &'static str,
    since: Instant,
    revision: u64,
    cwd: Option<String>,
    remote: bool,
    status: Option<Status>,
}

impl Session {
    pub(super) fn observe(
        slot: &mut Option<Self>,
        name: Option<&'static str>,
        shell: &ShellContext,
    ) -> bool {
        let Some(name) = name else {
            return slot.take().is_some();
        };
        let cwd = if shell.remote {
            &shell.remote_cwd
        } else {
            &shell.cwd
        };
        let status = shell.agent.status;
        if let Some(old) = slot
            && old.name == name
            && old.revision == shell.prompt_revision
            && old.remote == shell.remote
        {
            if old.status == status && old.cwd == *cwd {
                return false;
            }
            old.status = status;
            old.cwd.clone_from(cwd);
        } else {
            *slot = Some(Self {
                name,
                since: Instant::now(),
                revision: shell.prompt_revision,
                cwd: cwd.clone(),
                remote: shell.remote,
                status,
            });
        }
        true
    }
    fn matches(
        &self,
        query: &str,
        state: usize,
        name: Option<&str>,
        project: Option<&str>,
        root: Option<&str>,
    ) -> bool {
        (state == 0 || STATES[state - 1].0 == self.status)
            && name.is_none_or(|n| n == self.name)
            && project.is_none_or(|p| Some(p) == root)
            && (self.name.to_lowercase().contains(query)
                || self
                    .cwd
                    .as_ref()
                    .is_some_and(|p| p.to_lowercase().contains(query)))
    }
}

#[derive(Default)]
struct Snapshot {
    roots: HashMap<String, String>,
    summaries: HashMap<String, Option<git::Summary>>,
}

impl Snapshot {
    fn read(paths: BTreeSet<String>, stop: &AtomicBool) -> Self {
        let mut snapshot = Self::default();
        for cwd in paths {
            if stop.load(Ordering::Acquire) {
                break;
            }
            if let Ok(root) = git::root(git::Repository::Local(&cwd), stop) {
                snapshot
                    .summaries
                    .entry(root.clone())
                    .or_insert_with(|| git::summary::inspect(&root, stop).ok());
                snapshot.roots.insert(cwd, root);
            }
        }
        snapshot
    }
    fn project<'a>(&'a self, s: &'a Session) -> Option<&'a str> {
        let cwd = s.cwd.as_deref()?;
        Some(if s.remote {
            cwd
        } else {
            self.roots.get(cwd).map_or(cwd, String::as_str)
        })
    }
}

pub(super) struct Dashboard {
    search: Entity<InputState>,
    /// Zero shows every session; otherwise one past the index in `STATES`.
    state: usize,
    /// Agent and project.
    filters: [Entity<Dropdown>; 2],
    _subscriptions: Vec<Subscription>,
    _clock: Task<()>,
    paths: BTreeSet<String>,
    snapshot: Snapshot,
    stop: Arc<AtomicBool>,
    job: Option<Task<()>>,
}

impl Drop for Dashboard {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}

fn selected(filter: &Dropdown) -> Option<&str> {
    if filter.selected == 0 {
        return None;
    }
    filter.items.get(filter.selected).map(|item| item.as_ref())
}

impl Workspace {
    pub(super) fn open_dashboard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_docker(window, cx);
        self.close_monitor(window, cx);
        self.close_database(window, cx);
        self.close_notes(window, cx);
        self.close_network(window, cx);
        self.hide_ssh(window, cx);
        let search = cx.new(|cx| InputState::new(window, cx));
        search.focus_handle(cx).focus(window, cx);
        search.update(cx, |input, cx| {
            input.set_placeholder(t("Search agents or directories"), window, cx)
        });
        let mut subscriptions = vec![cx.subscribe(&search, |_, _, _: &InputEvent, cx| cx.notify())];
        let filters = ["All agents", "All projects"].map(|label| {
            let filter = cx.new(|cx| Dropdown::new(vec![label], label, 168., cx));
            subscriptions.push(cx.subscribe(&filter, |_, _, _: &Picked, cx| cx.notify()));
            filter
        });
        // Only repaint elapsed time. Detection and Git never run on this clock.
        let clock = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                if this
                    .update(cx, |ws, cx| {
                        if ws.views.values().any(|v| v.agent_session.is_some()) {
                            cx.notify()
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        });
        self.dashboard = Some(Dashboard {
            search,
            state: 0,
            filters,
            _subscriptions: subscriptions,
            _clock: clock,
            paths: Default::default(),
            snapshot: Default::default(),
            stop: Default::default(),
            job: None,
        });
        self.sync_dashboard(cx);
    }

    pub(super) fn close_dashboard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.dashboard.take().is_some() {
            self.focus_active(window, cx);
            cx.notify();
        }
    }

    pub(super) fn sync_dashboard(&mut self, cx: &mut Context<Self>) {
        let Some(d) = &mut self.dashboard else { return };
        let sessions = || self.views.values().filter_map(|v| v.agent_session.as_ref());
        let paths = sessions()
            .filter(|s| !s.remote)
            .filter_map(|s| s.cwd.clone())
            .collect::<BTreeSet<_>>();
        if paths != d.paths {
            d.stop.store(true, Ordering::Release);
            d.stop = Arc::default();
            d.paths = paths.clone();
            d.snapshot.roots.retain(|cwd, _| paths.contains(cwd));
            d.snapshot
                .summaries
                .retain(|root, _| d.snapshot.roots.values().any(|p| p == root));
            let stop = d.stop.clone();
            d.job = (!paths.is_empty()).then(|| {
                cx.spawn(async move |this, cx| {
                    let result = cx
                        .background_spawn(async move { Snapshot::read(paths, &stop) })
                        .await;
                    let _ = this.update(cx, |ws, cx| {
                        if let Some(d) = &mut ws.dashboard {
                            d.snapshot = result;
                            ws.sync_dashboard(cx);
                        }
                    });
                })
            });
        }
        let names = sessions().map(|s| s.name).collect::<BTreeSet<_>>();
        let projects = sessions()
            .filter_map(|s| d.snapshot.project(s))
            .collect::<BTreeSet<_>>();
        for (filter, (label, values)) in d.filters.iter().zip([
            ("All agents", names.into_iter().collect::<Vec<_>>()),
            ("All projects", projects.into_iter().collect()),
        ]) {
            filter.update(cx, |f, cx| {
                let items = std::iter::once(t(label))
                    .chain(values)
                    .map(|s| SharedString::from(s.to_owned()))
                    .collect::<Vec<_>>();
                f.selected = selected(f)
                    .and_then(|v| items.iter().position(|i| i.as_ref() == v))
                    .unwrap_or(0);
                f.items = items;
                cx.notify();
            });
        }
        cx.notify();
    }

    pub(super) fn dashboard_page(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let d = self.dashboard.as_ref().unwrap();
        let theme = Prefs::get(cx).theme;
        let query = d.search.read(cx).value().trim().to_lowercase();
        let [name, project] = d.filters.each_ref().map(|f| f.read(cx));
        let mut total = 0;
        let mut counts = [0usize; STATES.len()];
        let mut rows = Vec::new();
        for (tab_index, tab) in self.tabs.iter().enumerate() {
            for (pane_index, id) in tab.layout.panes().into_iter().enumerate() {
                let Some(view) = self.views.get(&id) else {
                    continue;
                };
                let Some(s) = &view.agent_session else {
                    continue;
                };
                total += 1;
                if let Some(i) = STATES.iter().position(|(status, _)| *status == s.status) {
                    counts[i] += 1;
                }
                let root = d.snapshot.project(s);
                if !s.matches(&query, d.state, selected(name), selected(project), root) {
                    continue;
                }
                let local_root = s
                    .cwd
                    .as_ref()
                    .filter(|_| !s.remote)
                    .and_then(|p| d.snapshot.roots.get(p));
                let summary = if s.remote {
                    view.pane.read(cx).git_summary()
                } else {
                    local_root.and_then(|p| d.snapshot.summaries.get(p)?.as_ref())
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
                            if !ws.views.contains_key(&id) {
                                return;
                            }
                            ws.run_choice(Choice::AgentPane(id), window, cx);
                            ws.toggle_git(window, cx);
                            if let Some(panel) = &ws.git {
                                panel.update(cx, |p, cx| p.manage_worktrees(window, cx));
                            }
                        }))
                });
                let card = agent_card(("agent", id), s, root, summary, location, theme)
                    .debug_selector(move || format!("dashboard-{tab_index}-{pane_index}"))
                    .children(manage)
                    .child(icon("chevron-right", 16., theme.muted))
                    .on_click(cx.listener(move |ws, _, window, cx| {
                        ws.run_choice(Choice::AgentPane(id), window, cx)
                    }));
                rows.push((urgency(s.status), card));
            }
        }
        // What needs the user comes first; ties keep tab and pane order.
        rows.sort_by_key(|(urgency, _)| *urgency);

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
        let empty = rows.is_empty();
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
                        .children(rows.into_iter().map(|(_, card)| card))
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
}

/// Lower sorts first.
fn urgency(status: Option<Status>) -> u8 {
    match status {
        Some(Status::Blocked) => 0,
        Some(Status::Failed) => 1,
        Some(Status::Working) | None => 2,
        Some(Status::Done) => 3,
        Some(Status::Cancelled) => 4,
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
        status => super::tab_card::agent_state(status, theme),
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

impl Dashboard {
    pub(super) fn focus(&self, window: &mut Window, cx: &mut App) {
        self.search.focus_handle(cx).focus(window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::{AtomicBool, Session, ShellContext, Snapshot, Status, git};

    #[test]
    fn dashboard_tracks_only_live_sessions_and_filters() {
        let mut shell = ShellContext::default();
        shell.cwd = Some("/Work/RaKit/src".into());
        let mut slot = None;
        assert!(Session::observe(&mut slot, Some("Codex"), &shell));
        let first = slot.as_ref().unwrap();
        let start = first.since;
        assert!(first.matches("cod", 6, None, None, None));
        assert!(!first.matches("", 1, None, None, None));
        shell.agent.status = Some(Status::Blocked);
        assert!(Session::observe(&mut slot, Some("Codex"), &shell));
        let s = slot.as_ref().unwrap();
        assert_eq!(s.since, start);
        assert!(s.matches(
            "rakit",
            2,
            Some("Codex"),
            Some("/Work/RaKit"),
            Some("/Work/RaKit")
        ));
        assert!(!s.matches("", 0, Some("OpenCode"), None, None));
        assert!(!s.matches("", 0, None, Some("/other"), Some("/Work/RaKit")));
        assert!(!Session::observe(&mut slot, Some("Codex"), &shell));
        for (i, (status, _)) in super::STATES.iter().enumerate() {
            shell.agent.status = *status;
            Session::observe(&mut slot, Some("Codex"), &shell);
            assert!(slot.as_ref().unwrap().matches("", i + 1, None, None, None));
        }
        assert!(Session::observe(&mut slot, None, &shell));
        assert!(slot.is_none());
    }

    #[test]
    fn dashboard_shares_one_snapshot_across_nested_directories() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let nested = root.join("nested");
        std::fs::create_dir(&nested).unwrap();
        assert!(
            git::command(root.to_str().unwrap())
                .args(["init", "-q"])
                .status()
                .unwrap()
                .success()
        );
        std::fs::write(nested.join("test"), "test").unwrap();
        let paths = [root, nested].map(|p| p.to_str().unwrap().to_owned());
        let snapshot = Snapshot::read(paths.clone().into(), &AtomicBool::new(false));
        assert_eq!(snapshot.roots[&paths[1]], paths[0]);
        assert_eq!(snapshot.summaries.len(), 1);
        assert_eq!(snapshot.summaries[&paths[0]].as_ref().unwrap().files, 1);
        assert!(
            Snapshot::read(paths.into(), &AtomicBool::new(true))
                .roots
                .is_empty()
        );
    }

    #[gpui::test]
    fn dashboard_panes_and_cleanup(cx: &mut gpui::TestAppContext) {
        use super::Ordering;
        use crate::workspace::{
            Sessions, Workspace,
            projects::tests::{setup, split},
        };
        use std::{
            cell::RefCell,
            os::unix::fs::PermissionsExt,
            rc::Rc,
            time::{Duration, Instant},
        };
        let dir = tempfile::tempdir().unwrap();
        let data = rakit_core::DataDir::new(dir.path(), Some(dir.path())).unwrap();
        setup(cx, &data);
        let script = dir.path().join("codex");
        std::fs::write(
            &script,
            "#!/bin/sh\nwhile [ -f \"$0\" ] && [ ! -e \"$1\" ]; do sleep 0.1; done\n",
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700)).unwrap();
        let sessions = Rc::new(RefCell::new(Sessions::default()));
        cx.executor().allow_parking();
        let (view, cx) = cx.add_window_view(|window, cx| {
            Workspace::new(
                sessions.clone(),
                data,
                (Some(split()), vec![]),
                Default::default(),
                None,
                window,
                cx,
            )
        });
        let deadline = Instant::now() + Duration::from_secs(15);
        let wait = |cx: &mut gpui::VisualTestContext, n: usize| {
            loop {
                cx.run_until_parked();
                if view.read_with(cx, |ws, cx| {
                    ws.views
                        .values()
                        .filter(|v| v.agent_session.is_some())
                        .count()
                        == n
                        && ws.views.values().all(|v| {
                            v.agent_session.is_some()
                                || v.pane.read(cx).broadcast_target().is_some()
                        })
                }) {
                    break;
                }
                assert!(Instant::now() < deadline, "expected {n} active agents");
                std::thread::sleep(Duration::from_millis(10));
            }
        };
        wait(cx, 0);
        view.update_in(cx, |ws, window, cx| {
            ws.open_palette("Agent Dashboard", window, cx)
        });
        cx.run_until_parked();
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        let ids = view.read_with(cx, |ws, _| {
            assert!(ws.dashboard.is_some());
            ws.tabs[0].layout.panes()
        });
        cx.run_until_parked();
        for (i, id) in ids.iter().enumerate() {
            let command = format!("{} {}/stop{i}", script.display(), dir.path().display());
            view.update_in(cx, |ws, window, cx| {
                ws.views[id].pane.update(cx, |pane, cx| {
                    assert!(pane.broadcast_once(
                        &command,
                        pane.broadcast_target().unwrap(),
                        false,
                        window,
                        cx
                    ));
                });
            });
            wait(cx, i + 1);
        }
        let (stop, search) = view.read_with(cx, |ws, cx| {
            let d = ws.dashboard.as_ref().unwrap();
            assert_eq!(d.filters[0].read(cx).items.len(), 2);
            (d.stop.clone(), d.search.downgrade())
        });
        let second = cx.debug_bounds("dashboard-0-1").unwrap();
        cx.simulate_click(second.center(), Default::default());
        cx.run_until_parked();
        view.read_with(cx, |ws, _| {
            assert_eq!(ws.tabs[0].active, ids[1]);
            assert!(ws.dashboard.is_none());
        });
        cx.run_until_parked();
        assert!(stop.load(Ordering::Acquire));
        assert!(search.upgrade().is_none());
        for _ in 0..5 {
            let refs = view.update_in(cx, |ws, window, cx| {
                ws.open_dashboard(window, cx);
                let d = ws.dashboard.as_ref().unwrap();
                (
                    d.search.downgrade(),
                    d.filters[0].downgrade(),
                    d.stop.clone(),
                )
            });
            cx.run_until_parked();
            view.update_in(cx, |ws, window, cx| ws.close_dashboard(window, cx));
            cx.run_until_parked();
            assert!(refs.0.upgrade().is_none() && refs.1.upgrade().is_none());
            assert!(refs.2.load(Ordering::Acquire));
        }
        view.update_in(cx, |ws, window, cx| ws.open_dashboard(window, cx));
        std::fs::write(dir.path().join("stop0"), "").unwrap();
        wait(cx, 1);
        view.update_in(cx, |ws, window, cx| {
            ws.close(&ids[1..], false, window, cx);
            let d = ws.dashboard.as_ref().unwrap();
            assert!(d.paths.is_empty() && d.job.is_none());
            assert_eq!(d.filters[0].read(cx).items.len(), 1);
            ws.close_dashboard(window, cx);
        });
        cx.update(|_, cx| sessions.borrow_mut().shutdown(cx).detach());
    }
}
