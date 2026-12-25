//! Saved SSH hosts and the raw OpenSSH terminal tab.

use super::{MAX_PANES, Workspace};
use crate::prefs::ui_text;
use crate::{
    icons::{icon, icon_button},
    prefs::Prefs,
};
use crate::{pane::Pane, ssh_keychain::Keychain};
use gpui::{prelude::*, *};
use gpui_kit::component::{
    checkbox::Checkbox,
    input::{Escape, Input, InputEvent, InputState, MoveDown, MoveUp},
};
use rakit_core::i18n::t;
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
    writable: bool,
    pending: bool,
    editor: Option<Editor>,
    focus: FocusHandle,
    scroll: ScrollHandle,
    _search: Subscription,
}

struct Editor {
    id: i64,
    fields: [Entity<InputState>; 4],
    password: Option<Entity<InputState>>,
    has_password: bool,
    clear_password: bool,
    _submit: Vec<Subscription>,
}

impl Workspace {
    pub(super) fn watch_output(
        pane: &Entity<Pane>,
        changes: async_channel::Receiver<()>,
        cx: &mut Context<Self>,
    ) -> Task<()> {
        pane.update(cx, |_, cx| {
            cx.spawn(async move |pane, cx| {
                while changes.recv().await.is_ok() {
                    if pane
                        .update(cx, |pane, cx| {
                            pane.copy_for_program(cx);
                            pane.finish_command(cx);
                            pane.refresh_live_find(cx);
                            cx.notify();
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            })
        })
    }

    pub(super) fn reconnect_ssh(
        &mut self,
        id: EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(view) = self.views.get(&id) else {
            return;
        };
        let Some(host_id) = view.ssh.as_ref().map(|host| host.id) else {
            return;
        };
        if view.pane.read(cx).reconnecting {
            return;
        }
        view.pane.update(cx, |pane, cx| {
            pane.reconnecting = true;
            cx.notify();
        });
        let task = cx.background_spawn(async move { read_host(host_id) });
        cx.spawn_in(window, async move |workspace, cx| {
            let host = task.await.and_then(|host| {
                let target =
                    crate::ssh_keychain::target(&host).map_err(|_| "Invalid SSH endpoint.")?;
                Ok((host, target))
            });
            let joined = workspace.update_in(cx, |workspace, _, cx| {
                if !workspace.views.contains_key(&id) {
                    return None;
                }
                let mut sessions = workspace.sessions.borrow_mut();
                let (done, joined) = async_channel::bounded(1);
                if host.is_ok()
                    && let Some(worker) = sessions.active.remove(&id)
                {
                    worker.stop();
                    sessions.retired.push((
                        id,
                        cx.background_spawn(async move {
                            worker.join();
                            let _ = done.try_send(());
                        }),
                    ));
                }
                Some(joined)
            });
            let Ok(Some(joined)) = joined else { return };
            let _ = joined.recv().await;
            let _ = workspace.update_in(cx, |workspace, window, cx| {
                workspace.finish_reconnect_ssh(id, host, window, cx);
            });
        })
        .detach();
    }

    fn finish_reconnect_ssh(
        &mut self,
        id: EntityId,
        host: Result<(Host, rakit_terminal::ssh::Target), &'static str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(view) = self.views.get_mut(&id) else {
            return;
        };
        let result = view.pane.update(cx, |pane, cx| {
            pane.reconnecting = false;
            cx.notify();
            let (host, target) = host?;
            let mut sessions = self.sessions.borrow_mut();
            sessions
                .retired
                .retain(|(owner, task)| *owner != id && !task.is_ready());
            if sessions.shutting_down {
                return Err("RaKit is closing.");
            }
            if sessions.active.len() + sessions.retired.len() >= MAX_PANES {
                return Err("Close a terminal pane before reconnecting.");
            }
            let (changes, worker) = pane
                .replace_ssh(target, window, cx)
                .map_err(|_| "Unable to restart SSH.")?;
            sessions.active.insert(id, worker);
            Ok((host, changes))
        });
        match result {
            Ok((host, changes)) => {
                if let Some(tab) = self
                    .tabs
                    .iter_mut()
                    .find(|tab| tab.layout.panes().contains(&id))
                    && tab.name.as_deref() == view.ssh.as_ref().map(|old| old.label.as_str())
                {
                    tab.name = Some(host.label.clone());
                }
                view.ssh = Some(host);
                view._output = Self::watch_output(&view.pane, changes, cx);
                self.error = None;
                self.sync_explorer(window, cx);
            }
            Err(error) => self.error = Some(error),
        }
        cx.notify();
    }

    pub(super) fn open_saved_ssh_at(
        &mut self,
        saved: Host,
        cwd: std::path::PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let read = cx.background_spawn(async move { read_host(saved.id) });
        cx.spawn_in(window, async move |workspace, cx| {
            let host = read.await;
            let _ = workspace.update_in(cx, |workspace, window, cx| {
                let host = match host {
                    Ok(host) => host,
                    Err(error) => {
                        workspace.error = Some(error);
                        cx.notify();
                        return;
                    }
                };
                let cwd = (host.address == saved.address
                    && host.username == saved.username
                    && host.port == saved.port)
                    .then_some(cwd);
                let label = host.label.clone();
                if let Some(pane) = workspace.spawn_session(cwd, Some(host), window, cx) {
                    workspace.show_new_tab(pane, Some(label), window, cx);
                }
            });
        })
        .detach();
    }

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

    pub(super) fn choose_ssh_host(
        &mut self,
        host: Option<i64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_ssh(window, cx);
        if let Some(vault) = &self.ssh {
            vault.update(cx, |vault, cx| match host {
                Some(id) => vault.connect(id, window, cx),
                None => vault.start_edit(None, window, cx),
            });
        }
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
                        vault.connect(host.id, window, cx);
                    }
                }
                _ => {}
            },
        );
        let task = cx.background_spawn(async {
            let data = DataDir::from_env().map_err(|_| "The SSH vault is unavailable.")?;
            let writable = data.is_isolated();
            Ok((ssh::hosts(&data)?, writable))
        });
        cx.spawn(async move |vault, cx| {
            let result = task.await;
            let _ = vault.update(cx, |vault, cx| {
                match result {
                    Ok((hosts, writable)) => {
                        vault.writable = writable;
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
            status: Some(t("Loading SSH hosts…")),
            search,
            selected: 0,
            writable: false,
            pending: false,
            editor: None,
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            _search: events,
            workspace,
        }
    }

    fn start_edit(&mut self, host: Option<&Host>, window: &mut Window, cx: &mut Context<Self>) {
        if !self.writable || self.pending {
            return;
        }
        let empty = Host::default();
        let host = host.unwrap_or(&empty);
        let fields = [
            (t("Name"), host.label.clone()),
            (t("Host"), host.address.clone()),
            (t("Username"), host.username.clone()),
            (
                t("Port"),
                host.port.map(|port| port.to_string()).unwrap_or_default(),
            ),
        ]
        .map(|(label, value)| {
            cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(label)
                    .default_value(value)
            })
        });
        let password = (host.credential_ref.is_none() || host.has_native_password()).then(|| {
            let placeholder = if host.has_native_password() {
                "Leave blank to keep saved password"
            } else {
                "Optional"
            };
            cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(placeholder)
                    .masked(true)
            })
        });
        let submit = fields
            .iter()
            .chain(password.iter())
            .map(|input| {
                cx.subscribe_in(input, window, |vault, _, event, window, cx| {
                    if matches!(
                        event,
                        InputEvent::PressEnter {
                            secondary: false,
                            shift: false
                        }
                    ) {
                        vault.save(window, cx);
                    }
                })
            })
            .collect();
        fields[0].focus_handle(cx).focus(window, cx);
        self.status = None;
        self.editor = Some(Editor {
            id: host.id,
            fields,
            password,
            has_password: host.has_native_password(),
            clear_password: false,
            _submit: submit,
        });
        cx.notify();
    }

    fn close_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.editor = None;
        self.status = None;
        self.search.focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = &self.editor else { return };
        let [label, address, username, port] = editor
            .fields
            .each_ref()
            .map(|input| input.read(cx).value().trim().to_string());
        let port = if port.is_empty() {
            None
        } else if let Ok(port @ 1..) = port.parse::<u16>() {
            Some(port)
        } else {
            self.status = Some(t("SSH port must be between 1 and 65535."));
            cx.notify();
            return;
        };
        let mut password = zeroize::Zeroizing::new(Vec::new());
        if let Some(input) = &editor.password {
            let value = input.read(cx).value();
            password.extend_from_slice(value.as_bytes());
        }
        let clear = editor.clear_password;
        let host = Host {
            id: editor.id,
            label,
            address,
            username,
            port,
            credential_ref: None,
        };
        self.write(window, cx, move |data| {
            ssh::save(data, host, &password, clear, &Keychain)
        });
    }

    fn remove(&mut self, host: Host, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending {
            return;
        }
        let answer = window.prompt(
            PromptLevel::Warning,
            "Remove SSH host?",
            Some(&host.label),
            &[t("Cancel"), t("Remove")],
            cx,
        );
        cx.spawn_in(window, async move |vault, cx| {
            if answer.await == Ok(1) {
                let _ = vault.update_in(cx, |vault, window, cx| {
                    vault.write(window, cx, move |data| {
                        ssh::remove(data, host.id, &Keychain)
                    });
                });
            }
        })
        .detach();
    }

    fn reorder_host(
        &mut self,
        index: usize,
        id: i64,
        down: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.selected = index;
        self.write(window, cx, move |data| ssh::move_host(data, id, down));
    }

    fn write(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        write: impl FnOnce(&DataDir) -> Result<Vec<Host>, &'static str> + Send + 'static,
    ) {
        if self.pending || !self.writable {
            return;
        }
        let selected_id = self.visible(cx).nth(self.selected).map(|host| host.id);
        self.pending = true;
        self.status = None;
        let task = cx.background_spawn(async move {
            write(&DataDir::from_env().map_err(|_| "The SSH vault is unavailable.")?)
        });
        cx.spawn_in(window, async move |vault, cx| {
            let result = task.await;
            let _ = vault.update_in(cx, |vault, window, cx| {
                vault.pending = false;
                match result {
                    Ok(hosts) => {
                        if vault.editor.is_some() {
                            vault.close_editor(window, cx);
                        }
                        vault.hosts = hosts;
                        let selected = selected_id
                            .and_then(|id| vault.visible(cx).position(|host| host.id == id));
                        vault.selected = selected.unwrap_or_else(|| {
                            vault
                                .selected
                                .min(vault.visible(cx).count().saturating_sub(1))
                        });
                        if selected.is_some() {
                            vault.scroll.scroll_to_item(vault.selected);
                        }
                    }
                    Err(error) => vault.status = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn render_editor(&self, cx: &mut Context<Self>) -> Option<Div> {
        let editor = self.editor.as_ref()?;
        let theme = Prefs::get(cx).theme;
        let form = div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .p(px(12.))
            .child(if editor.id == 0 {
                t("New SSH host")
            } else {
                "Edit SSH host"
            })
            .children(
                [t("Name"), t("Host"), t("Username"), t("Port")]
                    .into_iter()
                    .zip(&editor.fields)
                    .map(|(label, input)| {
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(div().w(px(72.)).child(label))
                            .child(div().flex_1().child(Input::new(input).aria_label(label)))
                    }),
            )
            .children(editor.password.as_ref().map(|input| {
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(div().w(px(72.)).child(t("Password")))
                    .child(
                        div()
                            .flex_1()
                            .child(Input::new(input).aria_label(t("Password"))),
                    )
            }))
            .children(editor.has_password.then(|| {
                Checkbox::new("clear-ssh-password")
                    .label(t("Remove saved password"))
                    .checked(editor.clear_password)
                    .on_click(cx.listener(|vault, checked: &bool, _, cx| {
                        if let Some(editor) = &mut vault.editor {
                            editor.clear_password = *checked;
                            cx.notify();
                        }
                    }))
            }))
            .children(
                self.status
                    .map(|status| div().text_color(rgb(theme.secondary)).child(status)),
            )
            .child(
                div()
                    .flex()
                    .gap(px(8.))
                    .child(
                        icon_button("save-host", "check", t("Save host"), theme)
                            .on_click(cx.listener(|vault, _, window, cx| vault.save(window, cx))),
                    )
                    .child(
                        icon_button("cancel-host", "x", t("Cancel"), theme).on_click(cx.listener(
                            |vault, _, window, cx| {
                                if !vault.pending {
                                    vault.close_editor(window, cx);
                                }
                            },
                        )),
                    ),
            );
        Some(form)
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

    fn connect(&mut self, id: i64, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending || self.editor.is_some() {
            return;
        }
        self.pending = true;
        let task = cx.background_spawn(async move { read_host(id) });
        cx.spawn_in(window, async move |vault, cx| {
            let host = task.await;
            let _ = vault.update_in(cx, |vault, window, cx| {
                vault.pending = false;
                vault.status = match host {
                    Ok(host) => match vault
                        .workspace
                        .update(cx, |workspace, cx| workspace.connect_ssh(host, window, cx))
                    {
                        Ok(true) => None,
                        _ => Some(
                            "Unable to open an SSH pane. Check the host or close a terminal pane.",
                        ),
                    },
                    Err(error) => Some(error),
                };
                cx.notify();
            });
        })
        .detach();
    }
}

pub(super) fn read_host(id: i64) -> Result<Host, &'static str> {
    let data = DataDir::from_env().map_err(|_| "The SSH vault is unavailable.")?;
    ssh::host(&data, id)
}

pub(crate) fn endpoint(host: &Host) -> String {
    let mut title = String::new();
    if !host.username.is_empty() {
        title.push_str(&host.username);
        title.push('@');
    }
    title.push_str(&host.address);
    if let Some(port) = host.port.filter(|port| *port != 22) {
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
            .capture_key_down(cx.listener(|vault, event: &KeyDownEvent, window, cx| {
                if !vault.writable
                    || vault.editor.is_some()
                    || !event.keystroke.modifiers.alt
                    || !matches!(event.keystroke.key.as_str(), "up" | "down")
                {
                    return;
                }
                let id = vault.visible(cx).nth(vault.selected).map(|host| host.id);
                if let Some(id) = id {
                    cx.stop_propagation();
                    vault.reorder_host(
                        vault.selected,
                        id,
                        event.keystroke.key == "down",
                        window,
                        cx,
                    );
                }
            }))
            .capture_action(cx.listener(|vault, _: &Escape, window, cx| {
                cx.stop_propagation();
                if vault.editor.is_some() {
                    if !vault.pending {
                        vault.close_editor(window, cx);
                    }
                    return;
                }
                let _ = vault
                    .workspace
                    .update(cx, |workspace, cx| workspace.close_ssh(window, cx));
            }))
            .capture_action(cx.listener(|vault, _: &MoveUp, _, cx| {
                if vault.editor.is_some() {
                    return;
                }
                cx.stop_propagation();
                vault.step(false, cx);
            }))
            .capture_action(cx.listener(|vault, _: &MoveDown, _, cx| {
                if vault.editor.is_some() {
                    return;
                }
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
                    .text_size(ui_text(12.))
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
                                    .text_size(ui_text(14.))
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
                            .when(self.writable && self.editor.is_none(), |bar| {
                                bar.child(
                                    icon_button("new-ssh-host", "plus", t("New SSH host"), theme)
                                        .on_click(cx.listener(|vault, _, window, cx| {
                                            vault.start_edit(None, window, cx)
                                        })),
                                )
                            })
                            .child(
                                icon_button("close-ssh", "x", t("Close"), theme).on_click(close),
                            ),
                    )
                    .children(self.render_editor(cx))
                    .when(self.editor.is_none(), |panel| {
                        panel.child(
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
                                    let edit = host.clone();
                                    let remove = host.clone();
                                    let id = host.id;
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
                                                        .text_size(ui_text(11.))
                                                        .text_color(rgb(theme.muted))
                                                        .child(address),
                                                ),
                                        )
                                        .when(self.writable, |row| {
                                            row.children(
                                                [
                                                    (false, "chevron-up", "Move host up"),
                                                    (true, "chevron-down", "Move host down"),
                                                ]
                                                .into_iter()
                                                .map(|(down, glyph, label)| {
                                                    icon_button(label, glyph, label, theme)
                                                        .on_click(cx.listener(
                                                            move |vault, _, window, cx| {
                                                                cx.stop_propagation();
                                                                vault.reorder_host(
                                                                    index, id, down, window, cx,
                                                                );
                                                            },
                                                        ))
                                                }),
                                            )
                                            .child(
                                                icon_button(
                                                    "edit-ssh-host",
                                                    "pencil",
                                                    t("Edit host"),
                                                    theme,
                                                )
                                                .on_click(cx.listener(
                                                    move |vault, _, window, cx| {
                                                        cx.stop_propagation();
                                                        vault.start_edit(Some(&edit), window, cx);
                                                    },
                                                )),
                                            )
                                            .child(
                                                icon_button(
                                                    "remove-ssh-host",
                                                    "trash",
                                                    t("Remove host"),
                                                    theme,
                                                )
                                                .on_click(cx.listener(
                                                    move |vault, _, window, cx| {
                                                        cx.stop_propagation();
                                                        vault.remove(remove.clone(), window, cx);
                                                    },
                                                )),
                                            )
                                        })
                                        .child(icon("chevron-right", 14., theme.secondary))
                                        .on_click(cx.listener(move |vault, _, window, cx| {
                                            vault.connect(host.id, window, cx);
                                        }))
                                })),
                        )
                    }),
            )
    }
}
