//! The workspace layout around the panels: divider, queue, menu and dialogs.

use super::model;
use super::{Action, LEFT, Modal, RIGHT, SftpView};
use crate::icons::{icon, icon_button};
use crate::motion::Motion;
use crate::prefs::ui_text;
use crate::ui::{CARD_RADIUS, GAP, HandleLine, between_cards, list_row, resize_handle, text_field};
use crate::ui::{Kind, dialog_button, dialog_close};
use crate::workspace::ssh::{
    ConnectInTerminal, actions, backdrop, button, dialog, dialog_heading, endpoint, field,
    host_initial, host_tile,
};
use gpui::{prelude::*, *};
use rakit_core::{
    i18n::{t, tf},
    theme::Theme,
};

/// A compact text button with a per-panel or per-row id.
pub(super) fn small_button(
    id: impl Into<ElementId>,
    label: &'static str,
    theme: Theme,
) -> Stateful<Div> {
    div()
        .id(id)
        .tab_index(0)
        .flex_none()
        .px(px(8.))
        .py(px(3.))
        .rounded(px(4.))
        .border_1()
        .border_color(transparent_black())
        .cursor_pointer()
        .text_size(ui_text(11.))
        .text_color(rgb(theme.text))
        .hover(move |item| item.bg(rgb(theme.raised)))
        .focus_visible(move |item| item.border_color(rgb(theme.accent)))
        .child(label)
}

struct DragDivider;

impl Render for DragDivider {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

impl SftpView {
    pub(super) fn render_workspace(
        &self,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let width = match self.width.get() {
            width if width > px(0.) => width,
            _ => window.viewport_size().width,
        };
        let measure = self.width.clone();
        let left = self.ratio / 100.;
        let divider = resize_handle(
            "sftp-divider",
            Axis::Horizontal,
            HandleLine::Gap,
            false,
            theme,
        )
        .track_focus(&self.divider)
        .h_full()
        .aria_orientation(Orientation::Vertical)
        .aria_label(t("Resize file panels"))
        .aria_keyshortcuts("ArrowLeft ArrowRight")
        .on_drag(DragDivider, |_, _, _, cx| cx.new(|_| DragDivider))
        .on_key_down(cx.listener(|view, event: &KeyDownEvent, _, cx| {
            let step = match event.keystroke.key.as_str() {
                "left" => -5.,
                "right" => 5.,
                _ => return,
            };
            cx.stop_propagation();
            view.ratio = (view.ratio + step).clamp(30., 70.);
            cx.notify();
        }));
        let panels = div()
            .flex_1()
            .min_h_0()
            .relative()
            .flex()
            .gap(px(GAP))
            .p(px(12.))
            .child(
                canvas(
                    move |bounds, _, _| measure.set(bounds.size.width),
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0(),
            )
            .child(
                div()
                    .w(relative(left))
                    .h_full()
                    .min_w_0()
                    .child(self.render_panel(LEFT, width * left, theme, window, cx)),
            )
            .child(between_cards(divider))
            .child(div().flex_1().h_full().min_w_0().child(self.render_panel(
                RIGHT,
                width * (1. - left),
                theme,
                window,
                cx,
            )))
            .on_drag_move(
                cx.listener(|view, event: &DragMoveEvent<DragDivider>, _, cx| {
                    let ratio = (event.event.position.x - event.bounds.left())
                        / event.bounds.size.width
                        * 100.;
                    view.ratio = ratio.clamp(30., 70.);
                    cx.notify();
                }),
            );
        let error = self.error.as_deref().map(|error| {
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap(px(8.))
                .px(px(12.))
                .py(px(2.))
                .text_color(rgb(theme.warning))
                .child(div().flex_1().child(model::message(error)))
                .child(
                    icon_button("sftp-dismiss-error", "x", t("Close"), theme)
                        .tab_index(0)
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.error = None;
                            cx.notify();
                        })),
                )
        });
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_col()
            .children(error)
            .child(panels)
            .children(self.render_queue(theme, cx))
            .children(self.render_dialog(theme, window, cx))
    }

    fn render_queue(&self, theme: Theme, cx: &mut Context<Self>) -> Option<Div> {
        if self.jobs.is_empty() {
            return None;
        }
        let active = |status: &str| matches!(status, "queued" | "running");
        let running = self.jobs.iter().filter(|job| active(&job.status)).count();
        let mut title = t("Transfers").to_owned();
        if running > 0 {
            title.push_str(&format!(" · {running}"));
        }
        title.push_str(if self.queue_open { " ⌄" } else { " ⌃" });
        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .px(px(10.))
            .py(px(8.))
            .font_weight(FontWeight::MEDIUM)
            .child(
                div()
                    .id("sftp-queue-toggle")
                    .tab_index(0)
                    .cursor_pointer()
                    .px(px(6.))
                    .rounded(px(4.))
                    .border_1()
                    .border_color(transparent_black())
                    .focus_visible(move |item| item.border_color(rgb(theme.accent)))
                    .child(title)
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.queue_open ^= true;
                        cx.notify();
                    })),
            )
            .when(running < self.jobs.len(), |header| {
                header.child(
                    small_button("sftp-clear", t("Clear finished"), theme)
                        .on_click(cx.listener(|view, _, _, cx| view.job(String::new(), false, cx))),
                )
            });
        let rows = self.jobs.iter().enumerate().map(|(index, job)| {
            let mut detail = format!(
                "{} · {}",
                job.host,
                t(match job.status.as_str() {
                    "completed" => "Completed",
                    "failed" => "Failed",
                    "cancelled" => "Cancelled",
                    "running" => "Transferring…",
                    _ => "Queued",
                })
            );
            let running = job.status == "running";
            if running {
                detail.push_str(&format!(
                    " · {} / {}",
                    model::size(Some(job.bytes)),
                    model::size(Some(job.total))
                ));
            }
            let done = job.bytes as f32 / job.total.max(1) as f32;
            let id = job.id.clone();
            let action = if active(&job.status) {
                small_button(("sftp-job", index), t("Cancel"), theme)
                    .aria_label(t("Cancel transfer"))
                    .on_click(cx.listener(move |view, _, _, cx| view.job(id.clone(), true, cx)))
            } else {
                small_button(("sftp-job", index), t("Retry"), theme).on_click(
                    cx.listener(move |view, _, window, cx| view.retry(id.clone(), window, cx)),
                )
            };
            div()
                .flex()
                .items_center()
                .gap(px(9.))
                .py(px(6.))
                .border_t_1()
                .border_color(rgb(theme.line))
                .child(icon(
                    if job.relay {
                        "server"
                    } else if job.upload {
                        "arrow-up"
                    } else {
                        "chevron-down"
                    },
                    16.,
                    theme.accent,
                ))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(3.))
                        .child(div().truncate().child(job.name.clone()))
                        .child(
                            div()
                                .text_size(ui_text(10.))
                                .text_color(rgb(theme.muted))
                                .child(detail),
                        )
                        .when(running, |main| {
                            main.child(
                                div()
                                    .h(px(4.))
                                    .w_full()
                                    .rounded_full()
                                    .bg(rgb(theme.line))
                                    .child(
                                        div()
                                            .h_full()
                                            .rounded_full()
                                            .w(relative(done.min(1.)))
                                            .bg(rgb(theme.accent)),
                                    ),
                            )
                        })
                        .children(job.error.as_deref().map(|error| {
                            div()
                                .text_size(ui_text(10.))
                                .text_color(rgb(theme.error))
                                .child(model::message(error))
                        })),
                )
                .child(action)
        });
        Some(
            div()
                .flex_none()
                .mx(px(12.))
                .mb(px(12.))
                .rounded(px(CARD_RADIUS))
                .border_1()
                .border_color(rgb(theme.line))
                .bg(rgb(theme.panel))
                .text_size(ui_text(11.))
                .child(header)
                .when(self.queue_open, |queue| {
                    queue.child(
                        div()
                            .id("sftp-queue")
                            .max_h(px(160.))
                            .overflow_y_scroll()
                            .px(px(10.))
                            .children(rows),
                    )
                }),
        )
    }

    fn render_dialog(
        &self,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let modal = self.modal.as_ref()?;
        let title = match modal {
            Modal::Hosts { panel, .. } if *panel == LEFT => "Select location",
            Modal::Hosts { .. } => "Select host",
            Modal::Name {
                action: Action::Rename,
                ..
            } => "Rename",
            Modal::Name { .. } => "New folder",
            Modal::Delete { .. } => "Delete selected items?",
            Modal::Transfer { preview, .. } if preview.relay => "Transfer",
            Modal::Transfer { preview, .. } if preview.upload => "Upload",
            Modal::Transfer { .. } => "Download",
        };
        let body = dialog(window, theme)
            .max_h(window.viewport_size().height - px(96.))
            .child(
                dialog_heading("folder", t(title), theme).child(
                    dialog_close("sftp-dialog-close", theme)
                        .on_click(cx.listener(|view, _, window, cx| view.close_modal(window, cx))),
                ),
            );
        let mut confirm = None;
        let body = match modal {
            Modal::Hosts { panel, search, .. } => {
                self.render_picker(body, *panel, search, window, theme, cx)
            }
            Modal::Transfer { preview, replace } => {
                let allowed = preview.conflicts == 0 || *replace;
                confirm = Some(("Start transfer", allowed, false));
                body.child(format!(
                    "{} · {}",
                    tf("{0} items", &[&preview.items.to_string()]),
                    model::size(Some(preview.bytes))
                ))
                .when(preview.conflicts > 0, |body| {
                    body.child(
                        crate::ui::checkbox(
                            "sftp-replace",
                            t("Replace existing files"),
                            *replace,
                            theme,
                        )
                        .on_click(cx.listener(
                            |view, checked: &bool, _, cx| {
                                if let Some(Modal::Transfer { replace, .. }) = &mut view.modal {
                                    *replace = *checked;
                                    cx.notify();
                                }
                            },
                        )),
                    )
                })
                .child(div().text_color(rgb(theme.muted)).child(t(
                    "Cancelled transfers keep completed files; folders merge.",
                )))
            }
            Modal::Name { input, .. } => {
                confirm = Some(("Save", true, false));
                body.child(field(t("Name"), input, window, cx, theme))
            }
            Modal::Delete { names, .. } => {
                confirm = Some(("Delete", true, true));
                body.child(t(
                    "Permanently delete these items, including folder contents?",
                ))
                .child(
                    div().flex().flex_col().children(
                        names
                            .iter()
                            .take(10)
                            .map(|name| div().truncate().child(format!("• {name}"))),
                    ),
                )
                .when(names.len() > 10, |body| {
                    body.child(tf("{0} items", &[&names.len().to_string()]))
                })
            }
        };
        let body = body.children(self.form_error.as_deref().map(|error| {
            div()
                .text_color(rgb(theme.warning))
                .child(model::message(error))
        }));
        let body = body.children(confirm.map(|(label, allowed, danger)| {
            let enabled = allowed && !self.busy;
            actions(theme)
                .child(
                    button("sftp-cancel", t("Cancel"), false, theme)
                        .track_focus(&self.dialog_focus)
                        .on_click(cx.listener(|view, _, window, cx| view.close_modal(window, cx))),
                )
                .child(
                    dialog_button(
                        "sftp-confirm",
                        t(if self.busy { "Working…" } else { label }),
                        if danger { Kind::Danger } else { Kind::Primary },
                        enabled,
                        theme,
                    )
                    .on_click(cx.listener(|view, _, window, cx| view.submit(window, cx))),
                )
        }));
        Some(
            backdrop().child(
                body.on_mouse_down_out(
                    cx.listener(|view, _, window, cx| view.close_modal(window, cx)),
                )
                .dialog_in("sftp-dialog"),
            ),
        )
    }

    fn render_picker(
        &self,
        body: Div,
        panel: usize,
        search: &Entity<gpui_kit::component::input::InputState>,
        window: &Window,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        let query = search.read(cx).value().to_lowercase();
        // The same rows as the Host page, without their card borders.
        let row = |id: ElementId, mark: AnyElement, name: String, detail: String| {
            list_row(id, false, theme)
                .tab_index(0)
                .focus_visible(move |row| row.bg(rgb(theme.raised)))
                .h(px(52.))
                .gap(px(12.))
                .px(px(8.))
                .child(host_tile(mark, theme))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .truncate()
                                .text_size(ui_text(13.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(theme.heading))
                                .child(name),
                        )
                        .child(
                            div()
                                .truncate()
                                .text_size(ui_text(11.))
                                .font_family("Menlo")
                                .text_color(rgb(theme.muted))
                                .child(detail),
                        ),
                )
        };
        // A second way in, shown while its row is hovered.
        let other = |group: SharedString, button: Stateful<Div>| {
            button
                .tab_index(0)
                .invisible()
                .group_hover(group, |button| button.visible())
                .focus_visible(|button| button.visible())
        };
        let local = (panel == LEFT).then(|| {
            let group = SharedString::from("sftp-local");
            row(
                "sftp-local-home".into(),
                icon("vm", 18., theme.accent).into_any_element(),
                t("Local").to_owned(),
                "~".to_owned(),
            )
            .group(group.clone())
            .child(other(
                group,
                icon_button(
                    "sftp-local-folder",
                    "folder-open",
                    t("Select local folder"),
                    theme,
                )
                .on_click(cx.listener(|view, _, _, cx| {
                    cx.stop_propagation();
                    view.open_local(true, cx);
                })),
            ))
            .on_click(cx.listener(|view, _, _, cx| view.open_local(false, cx)))
        });
        let hosts = self
            .hosts
            .iter()
            .filter(|host| {
                let port = host.port.map(|port| port.to_string()).unwrap_or_default();
                format!("{} {} {} {port}", host.label, host.address, host.username)
                    .to_lowercase()
                    .contains(&query)
            })
            .map(|host| {
                let id = host.id;
                let group = SharedString::from(format!("sftp-host-{id}"));
                row(
                    ("sftp-host", id as usize).into(),
                    host_initial(host).into_any_element(),
                    host.label.clone(),
                    endpoint(host),
                )
                .group(group.clone())
                .child(other(
                    group,
                    icon_button(
                        ("sftp-terminal", id as usize),
                        "terminal",
                        t("Connect in Terminal"),
                        theme,
                    )
                    .on_click(cx.listener(move |view, _, window, cx| {
                        cx.stop_propagation();
                        view.close_modal(window, cx);
                        cx.emit(ConnectInTerminal(id));
                    })),
                ))
                .on_click(cx.listener(move |view, _, _, cx| view.connect(panel, id, cx)))
            });
        body.child(text_field(
            search,
            t("Search SSH hosts"),
            Some("search"),
            Vec::new(),
            window,
            cx,
            theme,
        ))
        .child(
            div()
                .id("sftp-host-list")
                .max_h(px(280.))
                .min_h_0()
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .gap(px(2.))
                .children(local)
                .children(hosts)
                .when(self.hosts.is_empty(), |list| {
                    list.child(
                        div()
                            .p(px(8.))
                            .text_color(rgb(theme.muted))
                            .child(t("Add an SSH host first")),
                    )
                }),
        )
        .child(
            div()
                .text_size(ui_text(11.))
                .text_color(rgb(theme.muted))
                .child(t(
                    "Use Terminal for host verification and interactive sign-in.",
                )),
        )
    }
}
