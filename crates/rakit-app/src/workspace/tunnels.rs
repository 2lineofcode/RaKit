//! The Port Forwarding tab of the SSH workspace.
//!
//! The view lives as long as the workspace, also while the page is closed.
//! Emit [`ConnectInTerminal`] to open a saved host in a terminal tab.

mod actions;
mod card;
mod editor;
mod runtime;
#[cfg(test)]
mod tests;

use super::ssh::{
    ConnectInTerminal, actions as dialog_actions, add_button, backdrop, button, count_badge,
    dialog, dialog_heading, field, host_tile, note, search_box, toolbar,
};
use crate::ui::dialog_close;
use crate::{
    icons::{icon, icon_button},
    motion::Motion,
    prefs::{Prefs, ui_text},
    ssh_passwords::PasswordFiles,
};
use editor::Editor;
use gpui::{prelude::*, *};
use gpui_kit::component::input::{InputEvent, InputState};
use rakit_core::{
    DataDir,
    i18n::{t, tf},
    ssh::Host,
    theme::Theme,
};
use rakit_ssh::tunnels::{Snapshot, Status, Tunnel, Tunnels};
use runtime::Backend;

pub(super) struct TunnelsView {
    backend: Backend,
    data: DataDir,
    /// Saved hosts in vault order.
    hosts: Vec<Host>,
    rows: Vec<Snapshot>,
    ready: bool,
    writable: bool,
    load_error: Option<&'static str>,
    action_error: Option<&'static str>,
    form_error: Option<&'static str>,
    /// One write or Start/Stop at a time.
    busy: bool,
    /// Bumped by every action so that older snapshots are dropped.
    epoch: u64,
    /// The snapshot may change without another action from this view.
    stale: bool,
    visible: bool,
    polling: Option<Task<()>>,
    search: Entity<InputState>,
    editor: Option<Editor>,
    opener: Option<FocusHandle>,
    add_focus: FocusHandle,
    focus: FocusHandle,
    _searched: Subscription,
    _visibility: Subscription,
    _quit: Subscription,
}

impl EventEmitter<ConnectInTerminal> for TunnelsView {}

impl TunnelsView {
    pub(super) fn new(data: DataDir, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(t("Find a tunnel…")));
        let searched = cx.subscribe_in(&search, window, |_, _, event, window, cx| {
            if matches!(event, InputEvent::Change) {
                cx.stop_active_drag(window);
                cx.notify();
            }
        });
        Self {
            backend: Backend::default(),
            data,
            hosts: Vec::new(),
            rows: Vec::new(),
            ready: false,
            writable: false,
            load_error: None,
            action_error: None,
            form_error: None,
            busy: false,
            epoch: 0,
            stale: true,
            visible: false,
            polling: None,
            search,
            editor: None,
            opener: None,
            add_focus: cx.focus_handle(),
            focus: cx.focus_handle(),
            _searched: searched,
            _visibility: cx.observe_window_visibility(window, |view, _, window, cx| {
                view.update_polling(window, cx);
            }),
            _quit: cx.on_app_quit(Self::shutdown),
        }
    }

    /// Called after the vault loads or changes.
    pub(super) fn set_hosts(&mut self, hosts: &[Host], cx: &mut Context<Self>) {
        self.hosts = hosts.to_vec();
        cx.notify();
    }

    pub(super) fn set_visible(
        &mut self,
        visible: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.visible = visible;
        self.update_polling(window, cx);
    }

    pub(super) fn dialog_open(&self) -> bool {
        self.editor.is_some()
    }

    pub(super) fn dialog_focus(&self, cx: &App) -> FocusHandle {
        self.editor.as_ref().map_or_else(
            || self.search.focus_handle(cx),
            |editor| editor.name_focus(cx),
        )
    }

    /// Escape closes the editor when it is open.
    pub(super) fn dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.dialog_open() {
            return false;
        }
        self.close_dialog(window, cx);
        true
    }

    fn focus_list(&self, window: &mut Window, cx: &mut App) {
        if self.rows.is_empty() && self.editable() && !self.hosts.is_empty() {
            self.add_focus.focus(window, cx);
        } else {
            self.search.focus_handle(cx).focus(window, cx);
        }
    }

    fn editable(&self) -> bool {
        self.ready && self.writable && !self.busy && self.load_error.is_none()
    }
}

fn active(status: Status) -> bool {
    matches!(status, Status::Starting | Status::Running)
}

impl Render for TunnelsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.visible && window.is_visible() {
            self.poll(cx);
        }
        let theme = Prefs::get(cx).theme;
        let modal = self.dialog_open();
        let query = self.search.read(cx).value().trim().to_lowercase();
        let shown: Vec<&Snapshot> = self
            .rows
            .iter()
            .filter(|row| {
                let tunnel = &row.tunnel;
                let host = self.hosts.iter().find(|host| host.id == tunnel.host_id);
                query.is_empty()
                    || [
                        tunnel.label.clone(),
                        host.map_or_else(String::new, |host| host.label.clone()),
                        host.map_or_else(String::new, |host| host.address.clone()),
                        format!("127.0.0.1:{}", tunnel.local_port),
                        format!("{}:{}", tunnel.remote_host, tunnel.remote_port),
                    ]
                    .iter()
                    .any(|value| value.to_lowercase().contains(&query))
            })
            .collect();
        let count = shown.len();
        let columns = crate::ui::card_grid_columns(window);
        let cards: Vec<AnyElement> = shown
            .into_iter()
            .enumerate()
            .map(|(index, row)| self.render_card(row, index, columns, theme, cx))
            .collect();
        let can_add = self.editable() && !self.hosts.is_empty() && !modal;

        let add = add_button("new-tunnel", t("New tunnel"), theme)
            .track_focus(&self.add_focus.clone().tab_stop(can_add))
            .when(!can_add, |button| button.opacity(0.35).cursor_default())
            .when(can_add, |button| {
                button
                    .on_click(cx.listener(|view, _, window, cx| view.start_edit(None, window, cx)))
            });
        let empty = self.rows.is_empty() && self.ready && self.load_error.is_none();
        let (toolbar, empty_action) = if empty {
            (None, can_add.then_some(add))
        } else {
            let controls = toolbar()
                .child(search_box(
                    &self.search,
                    t("Search tunnels"),
                    window,
                    cx,
                    theme,
                ))
                .when(self.ready && self.load_error.is_none(), |bar| {
                    bar.child(count_badge(tf("{0} tunnels", &[&count.to_string()]), theme))
                })
                .child(div().flex_1())
                .child(add);
            (Some(controls), None)
        };

        let notice = |message: &'static str| {
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap(px(8.))
                .px(px(16.))
                .py(px(4.))
                .text_color(rgb(theme.warning))
                .child(t(message))
        };
        let load_error = self.load_error.map(|error| {
            notice(error).child(button("retry-tunnels", t("Retry"), false, theme).on_click(
                cx.listener(|view, _, _, cx| {
                    view.stale = true;
                    cx.notify();
                }),
            ))
        });
        let read_only = (self.ready && !self.writable)
            .then(|| notice("The RaKit profile is read-only until the port is validated."));

        let has_rows = !cards.is_empty();
        let body = if has_rows {
            crate::ui::card_grid("ssh-tunnel-grid", columns)
                .children(
                    cards
                        .into_iter()
                        .map(|card| div().min_w_0().flex().child(card)),
                )
                .into_any_element()
        } else if self.load_error.is_some() {
            div().flex_1().into_any_element()
        } else {
            let title = if !self.ready {
                "Loading…"
            } else if !self.rows.is_empty() {
                "No matching tunnels"
            } else if self.hosts.is_empty() {
                "Add an SSH host first"
            } else {
                "No saved tunnels"
            };
            crate::ui::empty_state("plug", t(title), theme)
                .children(empty_action)
                .into_any_element()
        };
        let dialog = self.render_dialog(theme, window, cx);

        div()
            .relative()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .track_focus(&self.focus)
            .children(toolbar)
            .children(load_error)
            .children(self.action_error.map(notice))
            .children(read_only)
            .child(body)
            .children(dialog)
    }
}
