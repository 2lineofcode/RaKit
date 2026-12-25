//! The workspace layout around the panels: divider, queue, menu and dialogs.

use super::model;
use super::{Action, LEFT, MenuCommand, Modal, RIGHT, SftpView};
use crate::icons::{icon, icon_button};
use crate::motion::Motion;
use crate::prefs::ui_text;
use crate::workspace::ssh::{
    ConnectInTerminal, actions, backdrop, button, dialog, dialog_heading, endpoint, field,
};
use gpui::{prelude::*, *};
use gpui_kit::component::{checkbox::Checkbox, input::Input};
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
        let divider = div()
            .id("sftp-divider")
            .track_focus(&self.divider)
            .flex_none()
            .relative()
            .w(px(5.))
            .h_full()
            .flex()
            .items_center()
            .justify_center()
            .cursor_col_resize()
            .child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(px(2.))
                    .w(px(1.))
                    .bg(rgb(theme.line)),
            )
            .child(
                div()
                    .relative()
                    .w(px(5.))
                    .h(px(16.))
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(2.))
                    .rounded(px(3.))
                    .bg(rgb(theme.panel))
                    .children(
                        (0..3).map(|_| div().size(px(2.)).rounded_full().bg(rgb(theme.muted))),
                    ),
            )
            .focus(move |item| item.bg(rgb(theme.accent_soft)))
            .hover(move |item| item.bg(rgb(theme.accent_soft)))
            .aria_label(t("Resize file panels"))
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
            .child(divider)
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
            .children(self.render_menu(theme, cx))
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
            .py(px(4.))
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
                                div().h(px(3.)).w_full().bg(rgb(theme.line)).child(
                                    div()
                                        .h_full()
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
                .border_t_1()
                .border_color(rgb(theme.line))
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

    fn render_menu(&self, theme: Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        let menu = self.menu.as_ref()?;
        let index = menu.panel;
        let panel = &self.panels[index];
        if menu.epoch != panel.epoch {
            return None;
        }
        let transfer = if self.left_remote {
            "Transfer"
        } else if index == LEFT {
            "Upload"
        } else {
            "Download"
        };
        // Label, command, enabled, separator above.
        let mut items = vec![
            (
                t(transfer),
                MenuCommand::Act(Action::Transfer),
                self.connected() && panel.can_transfer(&menu.names),
                false,
            ),
            (t("New folder"), MenuCommand::Act(Action::Mkdir), true, true),
            (
                t("Rename"),
                MenuCommand::Act(Action::Rename),
                menu.names.len() == 1,
                false,
            ),
            (
                t("Delete"),
                MenuCommand::Act(Action::Delete),
                !menu.names.is_empty(),
                false,
            ),
        ];
        if self.is_remote(index) {
            items.push((t("Disconnect"), MenuCommand::Disconnect, true, true));
        }
        items.push((t("Refresh"), MenuCommand::Refresh, true, true));
        let enabled: Vec<bool> = items.iter().map(|item| item.2).collect();
        let highlighted = (0..enabled.len()).filter(|&i| enabled[i]).nth(menu.active);
        let choices = enabled.iter().filter(|enabled| **enabled).count();
        let commands: Vec<Option<Action>> = items
            .iter()
            .map(|item| match item.1 {
                MenuCommand::Act(action) => Some(action),
                _ => None,
            })
            .collect();
        let disconnect = items
            .iter()
            .position(|item| matches!(item.1, MenuCommand::Disconnect));
        let rows =
            items
                .into_iter()
                .enumerate()
                .map(|(row, (label, command, enabled, separated))| {
                    let command = std::cell::Cell::new(Some(command));
                    div()
                        .flex()
                        .flex_col()
                        .when(separated, |group| {
                            group.child(div().h(px(1.)).mx(px(3.)).my(px(4.)).bg(rgb(theme.line)))
                        })
                        .child(
                            div()
                                .id(("sftp-menu", row))
                                .px(px(8.))
                                .py(px(5.))
                                .rounded(px(4.))
                                .when(highlighted == Some(row), |item| {
                                    item.bg(rgb(theme.accent_soft))
                                })
                                .when(!enabled, |item| item.opacity(0.4))
                                .when(enabled, |item| {
                                    item.cursor_pointer()
                                        .hover(move |item| item.bg(rgb(theme.accent_soft)))
                                        .on_click(cx.listener(move |view, _, window, cx| {
                                            if let Some(command) = command.take() {
                                                view.run_menu(command, window, cx);
                                            }
                                        }))
                                })
                                .child(label),
                        )
                });
        let list = div()
            .track_focus(&self.menu_focus)
            .occlude()
            .min_w(px(180.))
            .p(px(4.))
            .rounded(px(8.))
            .border_1()
            .border_color(rgb(theme.control_border))
            .bg(rgb(theme.surface))
            .text_size(ui_text(12.))
            .text_color(rgb(theme.text))
            .children(rows)
            .on_mouse_down_out(cx.listener(|view, _, _, cx| {
                view.menu = None;
                cx.notify();
            }))
            .on_key_down(cx.listener(move |view, event: &KeyDownEvent, window, cx| {
                let Some(menu) = &mut view.menu else { return };
                cx.stop_propagation();
                match event.keystroke.key.as_str() {
                    "up" => menu.active = (menu.active + choices - 1) % choices,
                    "down" => menu.active = (menu.active + 1) % choices,
                    "enter" | "space" => {
                        if let Some(row) = highlighted {
                            let command = match commands[row] {
                                Some(action) => MenuCommand::Act(action),
                                None if disconnect == Some(row) => MenuCommand::Disconnect,
                                None => MenuCommand::Refresh,
                            };
                            view.run_menu(command, window, cx);
                        }
                    }
                    _ => {}
                }
                cx.notify();
            }));
        Some(
            deferred(
                anchored()
                    .position(menu.position)
                    .snap_to_window()
                    .child(list.menu_in("sftp-menu-in")),
            )
            .with_priority(1)
            .into_any_element(),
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
                dialog_heading(t(title), theme).child(
                    icon_button("sftp-dialog-close", "x", t("Close"), theme)
                        .size(px(23.))
                        .tab_index(0)
                        .on_click(cx.listener(|view, _, window, cx| view.close_modal(window, cx))),
                ),
            );
        let mut confirm = None;
        let body = match modal {
            Modal::Hosts { panel, search, .. } => {
                self.render_picker(body, *panel, search, theme, cx)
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
                        Checkbox::new("sftp-replace")
                            .label(t("Replace existing files"))
                            .checked(*replace)
                            .on_click(cx.listener(|view, checked: &bool, _, cx| {
                                if let Some(Modal::Transfer { replace, .. }) = &mut view.modal {
                                    *replace = *checked;
                                    cx.notify();
                                }
                            })),
                    )
                })
                .child(div().text_color(rgb(theme.muted)).child(t(
                    "Cancelled transfers keep completed files; folders merge.",
                )))
            }
            Modal::Name { input, .. } => {
                confirm = Some(("Save", true, false));
                body.child(field(t("Name"), input, theme))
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
            actions()
                .child(
                    button("sftp-cancel", t("Cancel"), false, theme)
                        .track_focus(&self.dialog_focus)
                        .on_click(cx.listener(|view, _, window, cx| view.close_modal(window, cx))),
                )
                .child(
                    button(
                        "sftp-confirm",
                        t(if self.busy { "Working…" } else { label }),
                        !danger,
                        theme,
                    )
                    .when(danger, |button| button.text_color(rgb(theme.error)))
                    .when(!enabled, |button| button.opacity(0.4))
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
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        let query = search.read(cx).value().to_lowercase();
        let row = || {
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap(px(4.))
                .border_b_1()
                .border_color(rgb(theme.line))
        };
        let choice = |id: ElementId| {
            small_button(id, "", theme)
                .flex_1()
                .min_w_0()
                .min_h(px(40.))
                .flex()
                .items_center()
                .gap(px(9.))
        };
        let local = (panel == LEFT).then(|| {
            row()
                .child(
                    choice("sftp-local-home".into())
                        .child(icon("vm", 18., theme.muted))
                        .child(t("Local"))
                        .on_click(cx.listener(|view, _, _, cx| view.open_local(false, cx))),
                )
                .child(
                    icon_button(
                        "sftp-local-folder",
                        "folder",
                        t("Select local folder"),
                        theme,
                    )
                    .tab_index(0)
                    .on_click(cx.listener(|view, _, _, cx| view.open_local(true, cx))),
                )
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
                row()
                    .child(
                        choice(("sftp-host", id as usize).into())
                            .child(icon("server", 18., theme.muted))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .child(div().truncate().child(host.label.clone()))
                                    .child(
                                        div()
                                            .truncate()
                                            .text_color(rgb(theme.muted))
                                            .child(endpoint(host)),
                                    ),
                            )
                            .on_click(
                                cx.listener(move |view, _, _, cx| view.connect(panel, id, cx)),
                            ),
                    )
                    .child(
                        icon_button(
                            ("sftp-terminal", id as usize),
                            "arrow-right",
                            t("Connect in Terminal"),
                            theme,
                        )
                        .tab_index(0)
                        .on_click(cx.listener(
                            move |view, _, window, cx| {
                                view.close_modal(window, cx);
                                cx.emit(ConnectInTerminal(id));
                            },
                        )),
                    )
            });
        body.child(Input::new(search).aria_label(t("Search SSH hosts")))
            .child(
                div()
                    .id("sftp-host-list")
                    .max_h(px(240.))
                    .min_h_0()
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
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
