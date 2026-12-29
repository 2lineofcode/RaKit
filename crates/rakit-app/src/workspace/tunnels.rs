//! The Port Forwarding tab of the SSH workspace.
//!
//! The view lives as long as the workspace, also while the page is closed.
//! Emit [`ConnectInTerminal`] to open a saved host in a terminal tab.

use super::ssh::{
    ConnectInTerminal, actions, add_button, backdrop, button, count_badge, dialog, dialog_heading,
    field, host_tile, note, search_box, toolbar,
};
use crate::ui::{Kind, dialog_button, dialog_close};
use crate::{
    icons::{icon, icon_button},
    motion::Motion,
    prefs::{Prefs, ui_text},
    ssh_passwords::PasswordFiles,
};
use gpui::{prelude::*, *};
use gpui_kit::component::{
    IndexPath,
    input::{InputEvent, InputState},
    searchable_list::SearchableListItem,
    select::{SearchableVec, Select, SelectState},
};
use rakit_core::{
    DataDir,
    i18n::{t, tf},
    ssh::Host,
    theme::Theme,
};
use rakit_ssh::tunnels::{Snapshot, Status, Tunnel, Tunnels};
use std::{
    sync::{Arc, OnceLock},
    time::Duration,
};

/// Created on first use, off the main thread.
type Backend = Arc<OnceLock<Result<(Tunnels, bool), &'static str>>>;

type HostChoice = SelectState<SearchableVec<HostOption>>;

#[derive(Clone)]
struct HostOption {
    id: i64,
    label: SharedString,
}

impl SearchableListItem for HostOption {
    type Value = i64;

    fn title(&self) -> SharedString {
        self.label.clone()
    }

    fn value(&self) -> &i64 {
        &self.id
    }
}

/// The backend and whether the profile accepts writes.
fn open(backend: &Backend, data: DataDir) -> Result<(&Tunnels, bool), &'static str> {
    backend
        .get_or_init(|| {
            let writable = data.is_writable();
            let passwords = Arc::new(PasswordFiles::new(&data));
            Ok((Tunnels::new(data, passwords), writable))
        })
        .as_ref()
        .map(|(tunnels, writable)| (tunnels, *writable))
        .map_err(|error| *error)
}

struct Editor {
    id: i64,
    /// Name, local port, destination host, destination port.
    fields: [Entity<InputState>; 4],
    host: Entity<HostChoice>,
    _submit: Vec<Subscription>,
}

#[derive(Clone)]
struct DragTunnel {
    id: i64,
    label: SharedString,
}

impl Render for DragTunnel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Prefs::get(cx).theme;
        div()
            .px(px(10.))
            .py(px(4.))
            .rounded(px(6.))
            .bg(rgb(theme.raised))
            .text_color(rgb(theme.text))
            .text_size(ui_text(12.))
            .child(self.label.clone())
    }
}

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
    removing: Option<Tunnel>,
    opener: Option<FocusHandle>,
    cancel_focus: FocusHandle,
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
            removing: None,
            opener: None,
            cancel_focus: cx.focus_handle(),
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

    fn update_polling(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.visible && window.is_visible() {
            self.poll(cx);
        } else {
            self.polling = None;
            self.stale = true;
            if self.visible {
                cx.stop_active_drag(window);
            }
        }
    }

    /// Escape: close the open dialog. False when there is none.
    pub(super) fn dialog_open(&self) -> bool {
        self.editor.is_some() || self.removing.is_some()
    }

    pub(super) fn dialog_focus(&self, cx: &App) -> FocusHandle {
        self.editor.as_ref().map_or_else(
            || self.cancel_focus.clone(),
            |editor| editor.fields[0].focus_handle(cx),
        )
    }

    pub(super) fn dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.editor.is_none() && self.removing.is_none() {
            return false;
        }
        self.close_dialog(window, cx);
        true
    }

    /// App quit: stop every tunnel and resolve once it is cleaned up.
    pub(super) fn shutdown(&mut self, cx: &mut Context<Self>) -> Task<()> {
        self.visible = false;
        self.polling = None;
        let backend = self.backend.clone();
        cx.background_spawn(async move {
            if let Ok((tunnels, _)) = backend.get_or_init(|| Err("SSH tunnels are shutting down."))
            {
                tunnels.close();
            }
        })
    }

    /// Read the state every second while it can change and the view is on screen.
    fn poll(&mut self, cx: &mut Context<Self>) {
        if self.polling.is_some() || !self.stale {
            return;
        }
        self.polling = Some(cx.spawn(async move |view, cx| {
            loop {
                let Ok((busy, epoch, backend, data)) = view.read_with(cx, |view, _| {
                    (
                        view.busy,
                        view.epoch,
                        view.backend.clone(),
                        view.data.clone(),
                    )
                }) else {
                    return;
                };
                if busy {
                    cx.background_executor()
                        .timer(Duration::from_millis(100))
                        .await;
                    continue;
                }
                let result = cx
                    .background_spawn(async move {
                        let (tunnels, writable) = open(&backend, data)?;
                        Ok::<_, &'static str>((tunnels.snapshot()?, writable))
                    })
                    .await;
                let applied = view.update(cx, |view, cx| {
                    if view.epoch == epoch {
                        match result {
                            Ok((rows, writable)) => {
                                view.stale = rows.iter().any(|row| active(row.status));
                                view.rows = rows;
                                view.writable = writable;
                                view.ready = true;
                                view.load_error = None;
                            }
                            Err(error) => view.load_error = Some(error),
                        }
                    }
                    cx.notify();
                    if !view.stale {
                        view.polling = None;
                    }
                    view.stale
                });
                if !matches!(applied, Ok(true)) {
                    return;
                }
                cx.background_executor().timer(Duration::from_secs(1)).await;
            }
        }));
    }

    /// Run one backend call off the main thread, then refresh.
    fn run(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        work: impl FnOnce(&Tunnels) -> Result<(), &'static str> + Send + 'static,
        done: impl FnOnce(&mut Self, Result<(), &'static str>, &mut Window, &mut Context<Self>)
        + 'static,
    ) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.epoch += 1;
        self.action_error = None;
        self.form_error = None;
        let backend = self.backend.clone();
        let data = self.data.clone();
        let task = cx.background_spawn(async move { work(open(&backend, data)?.0) });
        cx.spawn_in(window, async move |view, cx| {
            let result = task.await;
            let _ = view.update_in(cx, |view, window, cx| {
                view.busy = false;
                view.epoch += 1;
                view.stale = true;
                done(view, result, window, cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn running_ids(&self) -> Vec<i64> {
        self.rows
            .iter()
            .filter(|row| active(row.status))
            .map(|row| row.tunnel.id)
            .collect()
    }

    pub(super) fn start_project(
        &mut self,
        ids: Vec<i64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.run(
            window,
            cx,
            move |tunnels| {
                let rows = tunnels.snapshot()?;
                for id in ids {
                    if !rows
                        .iter()
                        .any(|row| row.tunnel.id == id && active(row.status))
                    {
                        tunnels.start(id)?;
                    }
                }
                Ok(())
            },
            |view, result, _, _| view.action_error = result.err(),
        );
    }

    fn set_running(&mut self, id: i64, start: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.run(
            window,
            cx,
            move |tunnels| {
                if start {
                    tunnels.start(id)
                } else {
                    tunnels.stop(id)
                }
            },
            move |view, result, _, _| match result {
                Ok(()) => {
                    if let Some(row) = view.rows.iter_mut().find(|row| row.tunnel.id == id) {
                        row.status = if start {
                            Status::Starting
                        } else {
                            Status::Stopped
                        };
                        row.error = None;
                    }
                }
                Err(error) => view.action_error = Some(error),
            },
        );
    }

    fn can_reorder(&self, cx: &App) -> bool {
        self.ready
            && self.writable
            && self.load_error.is_none()
            && self.search.read(cx).value().trim().is_empty()
            && self.rows.len() > 1
    }

    /// Move `id` to where `target` is now; the list changes once it is saved.
    fn reorder(&mut self, id: i64, target: i64, window: &mut Window, cx: &mut Context<Self>) {
        if id == target || !self.can_reorder(cx) {
            return;
        }
        let mut ids: Vec<i64> = self.rows.iter().map(|row| row.tunnel.id).collect();
        let (Some(from), Some(to)) = (
            ids.iter().position(|other| *other == id),
            ids.iter().position(|other| *other == target),
        ) else {
            return;
        };
        let moved = ids.remove(from);
        ids.insert(to, moved);
        let order = ids.clone();
        self.run(
            window,
            cx,
            move |tunnels| tunnels.reorder(&ids),
            move |view, result, _, _| match result {
                Ok(()) => view
                    .rows
                    .sort_by_key(|row| order.iter().position(|id| *id == row.tunnel.id)),
                Err(error) => view.action_error = Some(error),
            },
        );
    }

    fn editable(&self) -> bool {
        self.ready && self.writable && !self.busy && self.load_error.is_none()
    }

    fn start_edit(&mut self, tunnel: Option<Tunnel>, window: &mut Window, cx: &mut Context<Self>) {
        if !self.editable() || self.editor.is_some() || self.removing.is_some() {
            return;
        }
        let Some(first) = self.hosts.first() else {
            return;
        };
        let tunnel = tunnel.unwrap_or_else(|| Tunnel {
            id: 0,
            host_id: first.id,
            label: String::new(),
            local_port: 15432,
            remote_host: "localhost".into(),
            remote_port: 5432,
        });
        cx.stop_active_drag(window);
        self.opener = window.focused(cx);
        self.form_error = None;
        let fields = [
            tunnel.label,
            tunnel.local_port.to_string(),
            tunnel.remote_host,
            tunnel.remote_port.to_string(),
        ]
        .map(|value| cx.new(|cx| InputState::new(window, cx).default_value(value)));
        let submit = fields
            .iter()
            .map(|input| {
                cx.subscribe_in(input, window, |view, _, event, window, cx| {
                    if matches!(
                        event,
                        InputEvent::PressEnter {
                            secondary: false,
                            shift: false
                        }
                    ) {
                        view.save(window, cx);
                    }
                })
            })
            .collect();
        let choices: Vec<HostOption> = self
            .hosts
            .iter()
            .map(|host| HostOption {
                id: host.id,
                label: format!("{} · {}", host.label, super::ssh::endpoint(host)).into(),
            })
            .collect();
        let selected = choices.iter().position(|host| host.id == tunnel.host_id);
        let host = cx.new(|cx| {
            SelectState::new(
                SearchableVec::new(choices),
                selected.map(IndexPath::new),
                window,
                cx,
            )
        });
        fields[0].focus_handle(cx).focus(window, cx);
        self.editor = Some(Editor {
            id: tunnel.id,
            fields,
            host,
            _submit: submit,
        });
        cx.notify();
    }

    fn ask_remove(&mut self, tunnel: Tunnel, window: &mut Window, cx: &mut Context<Self>) {
        if !self.editable() || self.editor.is_some() {
            return;
        }
        cx.stop_active_drag(window);
        self.opener = window.focused(cx);
        self.form_error = None;
        self.removing = Some(tunnel);
        self.cancel_focus.focus(window, cx);
        cx.notify();
    }

    fn close_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.editor = None;
        self.removing = None;
        self.form_error = None;
        match self.opener.take() {
            Some(opener) => opener.focus(window, cx),
            None if self.rows.is_empty() && self.editable() && !self.hosts.is_empty() => {
                self.add_focus.focus(window, cx);
            }
            None => self.search.focus_handle(cx).focus(window, cx),
        }
        cx.notify();
    }

    /// Close after a successful write, leaving the keyboard alone if it is elsewhere.
    fn finish_dialog(
        &mut self,
        result: Result<(), &'static str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match result {
            Ok(()) if self.focus.contains_focused(window, cx) => {
                // A removed row takes its buttons with it.
                if self.removing.take().is_some() {
                    self.opener = None;
                }
                self.close_dialog(window, cx);
            }
            Ok(()) => {
                self.editor = None;
                self.removing = None;
                self.opener = None;
            }
            Err(error) => self.form_error = Some(error),
        }
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = &self.editor else { return };
        let [label, local, remote_host, remote] = editor
            .fields
            .each_ref()
            .map(|input| input.read(cx).value().trim().to_string());
        // Zero fails the backend's validation with the matching message.
        let tunnel = Tunnel {
            id: editor.id,
            host_id: editor.host.read(cx).selected_value().copied().unwrap_or(0),
            label,
            local_port: local.parse().unwrap_or(0),
            remote_host,
            remote_port: remote.parse().unwrap_or(0),
        };
        self.run(
            window,
            cx,
            move |tunnels| tunnels.save(tunnel).map(drop),
            Self::finish_dialog,
        );
    }

    fn remove(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.removing.as_ref().map(|tunnel| tunnel.id) else {
            return;
        };
        self.run(
            window,
            cx,
            move |tunnels| tunnels.remove(id),
            move |view, result, window, cx| {
                if result.is_ok() {
                    view.rows.retain(|row| row.tunnel.id != id);
                }
                view.finish_dialog(result, window, cx);
            },
        );
    }

    fn render_card(
        &self,
        row: &Snapshot,
        columns: u16,
        modal: bool,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let tunnel = &row.tunnel;
        let id = tunnel.id;
        let key = id as usize;
        let running = active(row.status);
        let host = self.hosts.iter().find(|host| host.id == tunnel.host_id);
        let destination = format!("{}:{}", tunnel.remote_host, tunnel.remote_port);
        let port = tunnel.local_port;
        let link = row.status == Status::Running && self.load_error.is_none() && !self.busy;
        let sortable = !modal && !self.busy && self.can_reorder(cx);
        let can_toggle =
            !self.busy && (running || (self.ready && self.load_error.is_none())) && !modal;
        let can_change = self.editable() && !running && !modal;
        let ring = move |item: StyleRefinement| item.border_color(rgb(theme.accent));
        let (status, color) = match row.status {
            Status::Running => ("Running", theme.success),
            Status::Starting => ("Connecting…", theme.accent),
            Status::Failed => ("Failed", theme.error),
            Status::Stopped => ("Stopped", theme.secondary),
        };
        let drag = DragTunnel {
            id,
            label: tunnel.label.clone().into(),
        };
        let order: Vec<i64> = self.rows.iter().map(|row| row.tunnel.id).collect();
        let from = order.iter().position(|other| *other == id);
        let edit = tunnel.clone();
        let remove = tunnel.clone();
        let action = |element: Stateful<Div>, enabled: bool| {
            element
                .size(px(26.))
                .border_1()
                .border_color(transparent_black())
                .focus_visible(ring)
                .tab_index(0)
                .tab_stop(!modal && enabled)
                .when(!enabled, |button| button.opacity(0.4).cursor_default())
        };

        let address = |label: &'static str, value: AnyElement| {
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .text_size(ui_text(11.))
                .child(
                    div()
                        .w(px(80.))
                        .flex_none()
                        .text_color(rgb(theme.muted))
                        .child(t(label)),
                )
                .child(div().min_w_0().flex_1().child(value))
        };

        crate::ui::grid_card(("ssh-tunnel", key), theme)
            .flex_1()
            .debug_selector(move || format!("ssh-tunnel-{key}"))
            .when(sortable, |row| {
                row.drag_over::<DragTunnel>(move |row, drag, _, _| {
                    let source = order.iter().position(|other| *other == drag.id);
                    let row = row.border_color(rgb(theme.accent));
                    match (columns > 1, source < from) {
                        (true, true) => row.border_r_2(),
                        (true, false) => row.border_l_2(),
                        (false, true) => row.border_b_2(),
                        (false, false) => row.border_t_2(),
                    }
                })
                .on_drop(cx.listener(
                    move |view, drag: &DragTunnel, window, cx| {
                        view.reorder(drag.id, id, window, cx)
                    },
                ))
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(host_tile(icon("plug", 16., theme.accent), theme))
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
                                    .text_size(ui_text(13.))
                                    .text_color(rgb(theme.heading))
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(tunnel.label.clone()),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(ui_text(11.))
                                    .text_color(rgb(theme.muted))
                                    .child(host.map_or("—".into(), |host| host.label.clone())),
                            ),
                    ),
            )
            .child(address(
                "Local address",
                div()
                    .truncate()
                    .text_color(rgb(theme.secondary))
                    .child(format!("127.0.0.1:{port}"))
                    .into_any_element(),
            ))
            .child(address(
                "Destination",
                if link {
                    let tooltip = tf("Open {0} in web browser", &[&format!("localhost:{port}")]);
                    div()
                        .id(("ssh-tunnel-link", key))
                        .truncate()
                        .border_1()
                        .border_color(transparent_black())
                        .focus_visible(ring)
                        .tab_index(0)
                        .tab_stop(!modal)
                        .cursor_pointer()
                        .text_color(rgb(theme.accent))
                        .hover(|link| link.underline())
                        .tooltip(move |window, cx| {
                            crate::ui::tooltip(tooltip.clone()).build(window, cx)
                        })
                        .child(destination)
                        .on_click(move |_, _, cx| cx.open_url(&format!("http://localhost:{port}/")))
                        .into_any_element()
                } else {
                    div()
                        .truncate()
                        .text_color(rgb(theme.secondary))
                        .child(destination)
                        .into_any_element()
                },
            ))
            .child(
                div()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .items_start()
                    .gap(px(3.))
                    .text_size(ui_text(11.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .text_color(rgb(color))
                            .child(div().size(px(5.)).rounded_full().bg(rgb(color)))
                            .child(t(status)),
                    )
                    .children(
                        row.error
                            .map(|error| div().text_color(rgb(theme.error)).child(t(error))),
                    )
                    .when(row.error.is_some() && host.is_some(), |cell| {
                        let host_id = tunnel.host_id;
                        cell.child(
                            div()
                                .id(("ssh-tunnel-connect", key))
                                .border_1()
                                .border_color(transparent_black())
                                .focus_visible(ring)
                                .tab_index(0)
                                .tab_stop(!modal)
                                .cursor_pointer()
                                .text_color(rgb(theme.accent))
                                .child(t("Connect in Terminal"))
                                .on_click(cx.listener(move |_, _, _, cx| {
                                    cx.emit(ConnectInTerminal(host_id))
                                })),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .mt_auto()
                    .when(self.writable, |cell| {
                        cell.child(
                            icon_button(
                                ("ssh-tunnel-grip", key),
                                "gripper",
                                t("Drag to reorder · Alt+↑/↓"),
                                theme,
                            )
                            .size(px(26.))
                            .border_1()
                            .border_color(transparent_black())
                            .focus_visible(ring)
                            .tab_index(0)
                            .tab_stop(!modal)
                            .on_key_down(cx.listener(
                                move |view, event: &KeyDownEvent, window, cx| {
                                    let key = event.keystroke.key.as_str();
                                    if !event.keystroke.modifiers.alt
                                        || !matches!(key, "up" | "down")
                                    {
                                        return;
                                    }
                                    cx.stop_propagation();
                                    let index =
                                        view.rows.iter().position(|row| row.tunnel.id == id);
                                    let other = index.and_then(|index| {
                                        if key == "up" {
                                            index.checked_sub(1)
                                        } else {
                                            Some(index + 1)
                                        }
                                    });
                                    if let Some(row) = other.and_then(|other| view.rows.get(other))
                                        && !event.is_held
                                    {
                                        view.reorder(id, row.tunnel.id, window, cx);
                                    }
                                },
                            ))
                            .when(!sortable, |grip| grip.opacity(0.4).cursor_default())
                            .when(sortable, |grip| {
                                grip.cursor_grab()
                                    .on_drag(drag, |drag, _, _, cx| cx.new(|_| drag.clone()))
                            }),
                        )
                    })
                    .child(div().flex_1())
                    .child(
                        action(
                            icon_button(
                                ("ssh-tunnel-toggle", key),
                                if running { "debug-stop" } else { "play" },
                                t(if running { "Stop" } else { "Start" }),
                                theme,
                            ),
                            can_toggle,
                        )
                        .when(can_toggle, |button| {
                            button.on_click(cx.listener(move |view, _, window, cx| {
                                view.set_running(id, !running, window, cx)
                            }))
                        }),
                    )
                    .when(self.writable, |actions| {
                        actions
                            .child(
                                action(
                                    icon_button(
                                        ("ssh-tunnel-edit", key),
                                        "pencil",
                                        t("Edit tunnel"),
                                        theme,
                                    ),
                                    can_change,
                                )
                                .when(can_change, |button| {
                                    button.on_click(cx.listener(move |view, _, window, cx| {
                                        view.start_edit(Some(edit.clone()), window, cx)
                                    }))
                                }),
                            )
                            .child(
                                action(
                                    icon_button(
                                        ("ssh-tunnel-remove", key),
                                        "trash",
                                        t("Remove tunnel"),
                                        theme,
                                    ),
                                    can_change,
                                )
                                .when(can_change, |button| {
                                    button.on_click(cx.listener(move |view, _, window, cx| {
                                        view.ask_remove(remove.clone(), window, cx)
                                    }))
                                }),
                            )
                    }),
            )
            .into_any_element()
    }

    fn render_dialog(
        &self,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let error = self
            .form_error
            .map(|error| div().text_color(rgb(theme.warning)).child(t(error)));
        let cancel = button("cancel-tunnel-dialog", t("Cancel"), false, theme)
            .on_click(cx.listener(|view, _, window, cx| view.close_dialog(window, cx)));
        let panel = if let Some(editor) = &self.editor {
            let [name, local, remote_host, remote] = &editor.fields;
            dialog(window, theme)
                .child(
                    dialog_heading(
                        "plug",
                        t(if editor.id == 0 {
                            "New tunnel"
                        } else {
                            "Edit tunnel"
                        }),
                        theme,
                    )
                    .child(
                        dialog_close("close-tunnel-dialog", theme).on_click(
                            cx.listener(|view, _, window, cx| view.close_dialog(window, cx)),
                        ),
                    ),
                )
                .child(field(t("Name"), name, window, cx, theme))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .child(
                            div()
                                .text_size(ui_text(11.))
                                .text_color(rgb(theme.secondary))
                                .child(t("SSH host")),
                        )
                        .child(
                            Select::new(&editor.host)
                                .accessibility_label(t("SSH host"))
                                .disabled(self.busy),
                        ),
                )
                .child(field(t("Local port"), local, window, cx, theme))
                .child(
                    div()
                        .flex()
                        .gap(px(12.))
                        .child(
                            field(t("Destination host"), remote_host, window, cx, theme)
                                .flex_1()
                                .min_w_0(),
                        )
                        .child(field(t("Port"), remote, window, cx, theme).w(px(110.))),
                )
                .child(note(
                    t("Destination is reached from the SSH server."),
                    theme,
                ))
                .children(error)
                .child(
                    actions(theme).child(cancel).child(
                        button(
                            "save-tunnel",
                            t(if self.busy {
                                "Saving…"
                            } else {
                                "Save tunnel"
                            }),
                            true,
                            theme,
                        )
                        .on_click(cx.listener(|view, _, window, cx| view.save(window, cx))),
                    ),
                )
        } else {
            let tunnel = self.removing.as_ref()?;
            dialog(window, theme)
                .child(dialog_heading("trash", t("Remove tunnel?"), theme))
                .child(tunnel.label.clone())
                .children(error)
                .child(
                    actions(theme)
                        .child(cancel.track_focus(&self.cancel_focus.clone().tab_stop(true)))
                        .child(
                            dialog_button(
                                "confirm-tunnel-remove",
                                t("Remove tunnel"),
                                Kind::Danger,
                                true,
                                theme,
                            )
                            .on_click(cx.listener(|view, _, window, cx| view.remove(window, cx))),
                        ),
                )
        };
        // Not `on_mouse_down_out`: the host list opens outside the panel.
        Some(
            backdrop()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|view, _, window, cx| view.close_dialog(window, cx)),
                )
                .child(panel.occlude().dialog_in("ssh-tunnel-dialog")),
        )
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
        let modal = self.editor.is_some() || self.removing.is_some();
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
            .map(|row| self.render_card(row, columns, modal, theme, cx))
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

#[cfg(test)]
mod tests {
    use super::{DataDir, Prefs, Snapshot, Status, Tunnel, TunnelsView};
    use gpui::{AppContext, TestAppContext, px, size};

    #[gpui::test]
    fn tunnel_cards_wrap_when_the_window_narrows(cx: &mut TestAppContext) {
        let root = tempfile::tempdir().unwrap();
        let data = DataDir::new(root.path(), Some(root.path())).unwrap();
        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(Prefs::new(rakit_core::settings::Settings::default()));
        });
        let (_, cx) = cx.add_window_view(|window, cx| {
            let view = cx.new(|cx| {
                let mut view = TunnelsView::new(data, window, cx);
                view.ready = true;
                view.rows = (1..=3)
                    .map(|id| Snapshot {
                        tunnel: Tunnel {
                            id,
                            ..Tunnel::default()
                        },
                        status: Status::Stopped,
                        error: None,
                    })
                    .collect();
                view
            });
            gpui_kit::base::Root::new(view, window, cx)
        });
        for (width, same_row) in [(825., true), (490., false)] {
            cx.simulate_resize(size(px(width), px(640.)));
            cx.update(|window, cx| window.draw(cx).clear(cx));
            let first = cx.debug_bounds("ssh-tunnel-1").unwrap();
            let second = cx.debug_bounds("ssh-tunnel-2").unwrap();
            if same_row {
                assert_eq!(first.top(), second.top());
                assert!(first.left() < second.left());
            } else {
                assert_eq!(first.left(), second.left());
                assert!(first.top() < second.top());
            }
        }
    }
}
