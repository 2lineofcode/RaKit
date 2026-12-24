//! Saved SSH hosts and the raw OpenSSH terminal tab.

use super::Workspace;
use crate::{
    icons::{icon, icon_button},
    prefs::Prefs,
};
use gpui::{prelude::*, *};
use gpui_kit::component::input::{Escape, Input, InputEvent, InputState, MoveDown, MoveUp};
use rakit_core::{
    DataDir,
    ssh::{self, Host},
};

pub(super) struct Vault {
    workspace: WeakEntity<Workspace>,
    hosts: Vec<Host>,
    status: Option<&'static str>,
    search: Entity<InputState>,
    selected: usize,
    focus: FocusHandle,
    scroll: ScrollHandle,
    _search: Subscription,
}

impl Workspace {
    pub(super) fn open_ssh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(vault) = &self.ssh {
            vault
                .read(cx)
                .search
                .read(cx)
                .focus_handle(cx)
                .focus(window, cx);
            return;
        }
        let workspace = cx.entity().downgrade();
        let vault = cx.new(|cx| Vault::new(workspace, window, cx));
        self.ssh = Some(vault);
        cx.notify();
    }

    fn close_ssh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ssh = None;
        if let Some(tab) = self.tabs.get(self.active_tab) {
            self.focus(tab.active, window, cx);
        }
        cx.notify();
    }

    fn connect_ssh(&mut self, host: Host, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let label = host.label.clone();
        let Some(pane) = self.spawn_session(None, Some(host), window, cx) else {
            return false;
        };
        self.ssh = None;
        self.show_new_tab(pane, Some(label), window, cx);
        true
    }
}

impl Vault {
    fn new(workspace: WeakEntity<Workspace>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search hosts"));
        search.read(cx).focus_handle(cx).focus(window, cx);
        let selected_workspace = workspace.clone();
        let events = cx.subscribe_in(
            &search,
            window,
            move |vault, _, event, window, cx| match event {
                InputEvent::Change => {
                    vault.selected = 0;
                    vault.scroll.set_offset(point(px(0.), px(0.)));
                    cx.notify();
                }
                InputEvent::PressEnter {
                    secondary: false,
                    shift: false,
                } => {
                    let host = vault.visible(cx).nth(vault.selected).cloned();
                    if let Some(host) = host {
                        vault.connect(host, &selected_workspace, window, cx);
                    }
                }
                _ => {}
            },
        );
        let task = cx.background_spawn(async {
            let data = DataDir::from_env().map_err(|_| "The SSH vault is unavailable.")?;
            ssh::hosts(&data)
        });
        cx.spawn(async move |vault, cx| {
            let result = task.await;
            let _ = vault.update(cx, |vault, cx| {
                match result {
                    Ok(hosts) => {
                        vault.hosts = hosts;
                        vault.status = None;
                    }
                    Err(error) => vault.status = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
        Self {
            hosts: Vec::new(),
            status: Some("Loading SSH hosts…"),
            search,
            selected: 0,
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            _search: events,
            workspace,
        }
    }

    fn visible(&self, cx: &App) -> impl Iterator<Item = &Host> {
        let query = self.search.read(cx).value().trim().to_lowercase();
        self.hosts.iter().filter(move |host| {
            host.label.to_lowercase().contains(&query)
                || endpoint(host).to_lowercase().contains(&query)
        })
    }

    fn step(&mut self, down: bool, cx: &mut Context<Self>) {
        let count = self.visible(cx).count();
        if count > 0 {
            self.selected = if down {
                (self.selected + 1).min(count - 1)
            } else {
                self.selected.saturating_sub(1)
            };
            self.scroll.scroll_to_item(self.selected);
            cx.notify();
        }
    }

    fn connect(
        &mut self,
        host: Host,
        workspace: &WeakEntity<Workspace>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Ok(false) =
            workspace.update(cx, |workspace, cx| workspace.connect_ssh(host, window, cx))
        {
            self.status =
                Some("Unable to open an SSH pane. Check the host or close a terminal pane.");
            cx.notify();
        }
    }
}

fn endpoint(host: &Host) -> String {
    let mut title = String::new();
    if !host.username.is_empty() {
        title.push_str(&host.username);
        title.push('@');
    }
    title.push_str(&host.address);
    if let Some(port) = host.port {
        title.push_str(&format!(":{port}"));
    }
    title
}

impl Render for Vault {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Prefs::get(cx).theme;
        let viewport = window.viewport_size();
        let rows: Vec<_> = self.visible(cx).cloned().collect();
        let note = self.status.or_else(|| {
            rows.is_empty().then_some(if self.hosts.is_empty() {
                "No saved SSH hosts."
            } else {
                "No matching SSH hosts."
            })
        });
        let workspace = self.workspace.clone();
        let close = cx.listener(move |_, _: &ClickEvent, window, cx| {
            let _ = workspace.update(cx, |workspace, cx| workspace.close_ssh(window, cx));
        });
        div()
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgba(0x00000044))
            .track_focus(&self.focus)
            .capture_action(cx.listener(|vault, _: &Escape, window, cx| {
                cx.stop_propagation();
                let _ = vault
                    .workspace
                    .update(cx, |workspace, cx| workspace.close_ssh(window, cx));
            }))
            .capture_action(cx.listener(|vault, _: &MoveUp, _, cx| {
                cx.stop_propagation();
                vault.step(false, cx);
            }))
            .capture_action(cx.listener(|vault, _: &MoveDown, _, cx| {
                cx.stop_propagation();
                vault.step(true, cx);
            }))
            .child(
                div()
                    .w(px(720.).min(viewport.width - px(48.)))
                    .h(px(480.).min(viewport.height - px(72.)))
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .rounded(px(10.))
                    .border_1()
                    .border_color(rgb(theme.control_border))
                    .bg(rgb(theme.surface))
                    .text_color(rgb(theme.text))
                    .text_size(px(12.))
                    .on_mouse_down_out(cx.listener(|vault, _, window, cx| {
                        let _ = vault
                            .workspace
                            .update(cx, |workspace, cx| workspace.close_ssh(window, cx));
                    }))
                    .child(
                        div()
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .px(px(12.))
                            .py(px(6.))
                            .border_b_1()
                            .border_color(rgb(theme.line))
                            .child(
                                div()
                                    .flex_1()
                                    .text_size(px(14.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child("SSH"),
                            )
                            .child(
                                div()
                                    .w(px(210.))
                                    .h(px(28.))
                                    .flex()
                                    .items_center()
                                    .rounded(px(4.))
                                    .border_1()
                                    .border_color(rgb(theme.control_border))
                                    .bg(rgb(theme.control))
                                    .child(
                                        Input::new(&self.search)
                                            .appearance(false)
                                            .aria_label("Search hosts"),
                                    ),
                            )
                            .child(icon_button("close-ssh", "x", "Close", theme).on_click(close)),
                    )
                    .child(
                        div()
                            .id("ssh-host-list")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .track_scroll(&self.scroll)
                            .children(note.map(|note| {
                                div()
                                    .p(px(12.))
                                    .text_color(rgb(theme.secondary))
                                    .child(note)
                            }))
                            .children(rows.into_iter().enumerate().map(|(index, host)| {
                                let address = endpoint(&host);
                                let label = host.label.clone();
                                div()
                                    .id(("ssh-host", host.id as usize))
                                    .min_h(px(44.))
                                    .flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .px(px(12.))
                                    .py(px(4.))
                                    .border_b_1()
                                    .border_color(rgb(theme.line))
                                    .cursor_pointer()
                                    .hover(move |row| row.bg(rgb(theme.raised)))
                                    .when(index == self.selected, |row| {
                                        row.bg(rgb(theme.accent_soft))
                                    })
                                    .child(icon("server", 16., theme.muted))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .flex()
                                            .flex_col()
                                            .gap(px(3.))
                                            .child(
                                                div()
                                                    .truncate()
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .child(label),
                                            )
                                            .child(
                                                div()
                                                    .truncate()
                                                    .text_size(px(11.))
                                                    .text_color(rgb(theme.muted))
                                                    .child(address),
                                            ),
                                    )
                                    .child(icon("chevron-right", 14., theme.secondary))
                                    .on_click(cx.listener(move |vault, _, window, cx| {
                                        let workspace = vault.workspace.clone();
                                        vault.connect(host.clone(), &workspace, window, cx);
                                    }))
                            })),
                    ),
            )
    }
}
