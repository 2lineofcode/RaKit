use super::{
    port_scan::{ScanJob, field},
    ui::{self, Col, Tone},
};
use crate::prefs::Prefs;
use gpui::{prelude::*, *};
use gpui_kit::component::input::InputState;
use rakit_core::i18n::{t, tf};
use rakit_network::neighbors::{self, Neighbor};
use std::{cell::Cell, sync::atomic::Ordering, time::Duration};

const COLUMNS: [(&str, Col, bool); 5] = [
    ("IP address", Col::Flex(27.), false),
    ("MAC address", Col::Flex(22.), false),
    ("Hostname", Col::Flex(22.), false),
    ("Interface", Col::Flex(14.), false),
    ("Status", Col::Flex(15.), false),
];

pub(super) struct Neighbors {
    toasts: crate::ui::Toasts,
    search: Option<(Entity<InputState>, Subscription)>,
    pending_focus: Cell<bool>,
    active: bool,
    timer: Option<Task<()>>,
    job: Option<ScanJob<()>>,
    _quit: Subscription,
    snapshot: Option<Vec<Neighbor>>,
    error: Option<String>,
}

impl Neighbors {
    pub(super) fn new(cx: &mut Context<Self>) -> Self {
        let quit = cx.on_app_quit(|pane, _| {
            pane.active = false;
            pane.timer = None;
            let finished = pane.job.as_ref().map(ScanJob::finish);
            async move {
                if let Some(finished) = finished {
                    let _ = finished.recv().await;
                }
            }
        });

        Self {
            toasts: Default::default(),
            search: None,
            pending_focus: Cell::new(false),
            active: false,
            timer: None,
            job: None,
            _quit: quit,
            snapshot: None,
            error: None,
        }
    }
    pub(super) fn focus(&self, window: &mut Window, cx: &mut App) {
        if let Some((search, _)) = &self.search {
            search.focus_handle(cx).focus(window, cx);
        } else {
            self.pending_focus.set(true);
        }
    }

    pub(super) fn set_active(&mut self, active: bool, cx: &mut Context<Self>) {
        if self.active == active {
            return;
        }
        self.active = active;
        if active {
            self.refresh(cx);
        } else {
            self.timer = None;
            if let Some(job) = &self.job {
                job.stop();
            }
        }
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        if !self.active || self.job.is_some() {
            return;
        }
        self.timer = None;
        let (job, finished) = ScanJob::new(());
        let cancel = job.cancel.clone();
        self.job = Some(job);
        let task = {
            let cancel = cancel.clone();
            cx.background_spawn(async move {
                let _finished = finished;
                neighbors::inspect(&cancel)
            })
        };
        cx.spawn(async move |pane, cx| {
            let result = task.await;
            let _ = pane.update(cx, |pane, cx| {
                let cancelled = cancel.load(Ordering::Acquire);
                pane.job = None;
                if !pane.active {
                    return;
                }
                if cancelled {
                    pane.refresh(cx);
                    return;
                }
                match result {
                    Ok(snapshot) => {
                        pane.snapshot = Some(snapshot);
                        pane.error = None;
                    }
                    Err(error) => pane.error = Some(error),
                }
                pane.timer = Some(cx.spawn(async move |pane, cx| {
                    cx.background_executor().timer(Duration::from_secs(5)).await;
                    let _ = pane.update(cx, |pane, cx| pane.refresh(cx));
                }));
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

impl Render for Neighbors {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.toasts
            .show(self.error.clone().into_iter().collect(), window, cx);
        let theme = Prefs::get(cx).theme;
        let search = self
            .search
            .get_or_insert_with(|| field("IP, MAC, hostname…", "", window, cx))
            .0
            .clone();
        if self.pending_focus.replace(false) {
            self.focus(window, cx);
        }
        let query = search.read(cx).value().trim().to_lowercase();
        let rows: Vec<_> = self
            .snapshot
            .iter()
            .flatten()
            .filter(|r| {
                query.is_empty()
                    || r.address.to_string().contains(&query)
                    || [&r.dev, &r.mac, &r.hostname]
                        .iter()
                        .any(|s| s.to_lowercase().contains(&query))
            })
            .cloned()
            .collect();
        let toolbar = ui::toolbar(theme)
            .child(
                ui::search_box(&search, "Search local devices", theme, window, cx)
                    .w_auto()
                    .flex_1()
                    .min_w(px(160.)),
            )
            .child(ui::badge(
                tf("{0} neighbors", &[&ui::grouped(rows.len())]),
                Tone::Accent,
                theme,
            ))
            .child(ui::filled_button(
                "neighbors-refresh",
                "refresh",
                t("Refresh"),
                self.job.is_none(),
                theme,
                cx.listener(|pane, _, _, cx| pane.refresh(cx)),
            ));
        let body = if !rows.is_empty() {
            uniform_list("local-neighbors", rows.len(), move |range, _, _| {
                range
                    .map(|i| {
                        let r = &rows[i];
                        let cells = [
                            r.address.to_string(),
                            r.mac.clone(),
                            r.hostname.clone(),
                            r.dev.clone(),
                            t(r.status()).to_owned(),
                        ];
                        ui::table_row(("neighbor", i), theme).children(
                            cells.into_iter().enumerate().map(|(j, value)| {
                                let value = if value.is_empty() {
                                    "—".to_string()
                                } else {
                                    value
                                };
                                ui::cell(COLUMNS[j].1)
                                    .id(("neighbor-cell", i * 5 + j))
                                    .truncate()
                                    .child(value.clone())
                                    .tooltip(move |window, cx| {
                                        crate::ui::tooltip(value.clone()).build(window, cx)
                                    })
                            }),
                        )
                    })
                    .collect()
            })
            .flex_1()
            .min_h_0()
            .into_any_element()
        } else if self.snapshot.is_none() && self.error.is_none() {
            ui::loading(t("Loading…"), theme).into_any_element()
        } else {
            ui::empty(
                "search",
                t(if self.error.is_some() {
                    "Data unavailable"
                } else if query.is_empty() {
                    "No cached neighbors"
                } else {
                    "No matches"
                }),
                None,
                theme,
            )
            .into_any_element()
        };
        ui::page(theme)
            .child(toolbar)
            .child(
                ui::table(ui::table_head(&COLUMNS, theme), body, theme)
                    .when(self.error.is_some(), |table| table.opacity(0.55)),
            )
            .child(ui::note(
                t("Refreshes every 5 seconds. Names come from local hosts and the mDNS cache.")
                    .into(),
                theme,
            ))
    }
}

#[cfg(test)]
mod tests {
    use crate::{network::NetworkTools, prefs::Prefs};
    use gpui::TestAppContext;
    use rakit_core::DataDir;

    #[gpui::test]
    fn devices_refresh_only_while_visible(cx: &mut TestAppContext) {
        let root = tempfile::tempdir().unwrap();
        let data = DataDir::new(root.path(), Some(root.path())).unwrap();
        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(Prefs::new(Default::default()));
        });
        let (view, cx) = cx.add_window_view(|_, cx| NetworkTools::new(data, cx));
        cx.executor().allow_parking();
        cx.update(|window, cx| {
            view.update(cx, |tools, cx| {
                tools.show_tab(3, window, cx);
                tools.set_visible(true, window, cx);
                tools.focus(window, cx);
                assert_eq!(tools.saved_tab(), 3);
            })
        });
        cx.run_until_parked();
        cx.update(|window, cx| {
            view.update(cx, |tools, cx| {
                let pane = tools.neighbors.clone().unwrap();
                assert!(pane.read(cx).active);
                assert!(pane.read(cx).search.is_some());
                tools.show_tab(4, window, cx);
                assert!(!pane.read(cx).active);
                assert!(pane.read(cx).timer.is_none());
                tools.set_visible(false, window, cx);
            })
        });
    }
}
