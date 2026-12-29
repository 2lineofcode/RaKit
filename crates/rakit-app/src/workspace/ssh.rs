//! The SSH workspace (Host, SFTP, Port Forwarding) and the OpenSSH terminal tab.
//!
//! The page is created on first use and then kept, so drafts, transfers and
//! tunnels survive closing it.

use super::sftp::SftpView;
use super::tunnels::TunnelsView;
use super::{MAX_PANES, Workspace};
use crate::network::{HostTool, OpenHost};
use crate::prefs::ui_text;
use crate::ui::{
    CARD_RADIUS, CONTROL_RADIUS, Kind, dialog_button, dialog_field, page_tab, page_tabs,
    primary_button, text_field,
};
pub(super) use crate::ui::{
    dialog_close, dialog_footer as actions, dialog_header as dialog_heading, scrim as backdrop,
};
use crate::{
    icons::{icon, icon_button},
    motion::Motion,
    prefs::Prefs,
};
use crate::{pane::Pane, ssh_passwords::PasswordFiles};

type TypedPassword = std::rc::Rc<zeroize::Zeroizing<String>>;
use gpui::{prelude::*, *};
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    input::{Escape, InputEvent, InputState, MoveDown, MoveUp},
    menu::DropdownMenu,
};
use rakit_core::i18n::{t, tf};
use rakit_core::{
    DataDir,
    ssh::{self, Host},
    theme::Theme,
};
use std::collections::HashMap;

/// Sent by the SFTP and Port Forwarding views to open a host in a terminal tab.
pub(super) struct ConnectInTerminal(pub i64);

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Hosts,
    Sftp,
    Tunnels,
}

const TABS: [(Tab, &str); 3] = [
    (Tab::Hosts, "Host"),
    (Tab::Sftp, "SFTP"),
    (Tab::Tunnels, "Port Forwarding"),
];

// Indexes into a host's focus handles.
const GRIP: usize = 0;
const CONNECT: usize = 1;
const EDIT: usize = 2;
const REMOVE: usize = 3;
const TOOLS: usize = 4;

pub(super) struct Vault {
    workspace: WeakEntity<Workspace>,
    data: DataDir,
    tab: Tab,
    tab_focus: [FocusHandle; 3],
    sftp: Entity<SftpView>,
    pub(super) tunnels: Entity<TunnelsView>,
    hosts: Vec<Host>,
    ready: bool,
    status: Option<&'static str>,
    search: Entity<InputState>,
    /// The one host whose controls take part in Tab order.
    current: Option<i64>,
    handles: HashMap<i64, [FocusHandle; 5]>,
    writable: bool,
    pending: bool,
    editor: Option<Editor>,
    removing: Option<Host>,
    create_pending: bool,
    /// A host waiting for the list to load before its form opens.
    draft: Option<(Host, Option<TypedPassword>)>,
    /// An address from a network tool, waiting for the hosts to load.
    offered: Option<String>,
    add_focus: FocusHandle,
    cancel_focus: FocusHandle,
    /// Where the keyboard returns when a dialog closes.
    opener: Option<FocusHandle>,
    /// The page's own focus; holding it means "restore the last control".
    focus: FocusHandle,
    last_focus: Option<FocusHandle>,
    scroll: UniformListScrollHandle,
    _events: [Subscription; 4],
}

struct Editor {
    id: i64,
    fields: [Entity<InputState>; 4],
    password: Option<Entity<InputState>>,
    has_password: bool,
    clear_password: bool,
    _submit: Vec<Subscription>,
}

#[derive(Clone)]
struct DragHost {
    id: i64,
    label: SharedString,
}

impl Render for DragHost {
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
        let pane = view.pane.read(cx);
        let shell_cwd = pane.shell_context().remote_cwd;
        let previous = pane.ssh_identity.as_ref().map(|(_, at)| at.clone());
        view.pane.update(cx, |pane, cx| {
            pane.reconnecting = true;
            cx.notify();
        });
        // A connection that dies before its first prompt reports no folder; the
        // saved one is tried once more, so a removed folder cannot loop.
        let cwd = self.views.get_mut(&id).and_then(|view| match shell_cwd {
            Some(cwd) => {
                view.resume = Some(cwd.into());
                view.resume.clone()
            }
            None => view.resume.take(),
        });
        let data = self.data_dir.clone();
        let lookup = data.clone();
        let task = cx.background_spawn(async move { ssh::host(&lookup, host_id) });
        cx.spawn_in(window, async move |workspace, cx| {
            let host = task.await.and_then(|host| {
                let same = previous.as_deref() == Some(&endpoint(&host));
                let target = crate::ssh_passwords::target(&host, &data)
                    .and_then(|target| target.at(cwd.as_deref().filter(|_| same)))
                    .map_err(|_| "Invalid SSH endpoint.")?;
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
            pane.ssh_identity = Some((host.label.clone(), endpoint(&host)));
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
        cwd: Option<std::path::PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let data = self.data_dir.clone();
        let read = cx.background_spawn(async move { ssh::host(&data, saved.id) });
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
                    .then_some(cwd)
                    .flatten();
                let label = host.label.clone();
                if let Some(pane) = workspace.spawn_session(cwd, Some(host), window, cx) {
                    workspace.show_new_tab(pane, Some(label), window, cx);
                }
            });
        })
        .detach();
    }

    /// What the SSH page was opened over; a change means the user moved on.
    pub(super) fn ssh_anchor(&self) -> Option<(u32, EntityId)> {
        self.tabs
            .get(self.active_tab)
            .map(|tab| (tab.id, tab.active))
    }

    pub(super) fn vault(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Entity<Vault> {
        if let Some(vault) = &self.ssh {
            return vault.clone();
        }
        let workspace = cx.entity().downgrade();
        let focus = self.ssh_focus.clone();
        let (tab, host) = (self.ui_state.ssh_tab, self.ui_state.ssh_host);
        let sftp = self.ui_state.sftp.clone();
        let vault = cx.new(|cx| {
            let mut vault = Vault::new(workspace, self.data_dir.clone(), focus, window, cx);
            vault.tab = TABS.get(tab).map_or(Tab::Hosts, |(tab, _)| *tab);
            vault.current = host;
            if let Some(sftp) = sftp {
                vault.sftp.update(cx, |view, _| view.restore_view(sftp));
            }
            vault
        });
        cx.observe(&vault, |workspace, _, cx| workspace.persist_ui(cx))
            .detach();
        cx.observe(&vault.read(cx).sftp.clone(), |workspace, _, cx| {
            workspace.persist_ui(cx)
        })
        .detach();
        self.ssh = Some(vault.clone());
        vault
    }

    /// Opens a new-host draft for an address found by a network tool.
    pub(super) fn offer_ssh_host(
        &mut self,
        address: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_ssh(window, cx);
        self.vault(window, cx).update(cx, |vault, cx| {
            if vault.tab != Tab::Hosts {
                vault.select_tab(0, window, cx);
            }
            vault.offered = Some(address);
            cx.notify();
        });
    }

    /// Open the host form for where a typed `ssh` command went.
    pub(super) fn save_ssh_host(
        &mut self,
        host: Host,
        password: Option<TypedPassword>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_ssh(window, cx);
        self.vault(window, cx).update(cx, |vault, cx| {
            if vault.tab != Tab::Hosts {
                vault.select_tab(0, window, cx);
            }
            vault.draft = Some((host, password));
            cx.notify();
        });
    }

    pub(super) fn open_ssh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let vault = self.vault(window, cx);
        if self.ssh_page == Some(self.ssh_anchor()) {
            vault.update(cx, |vault, cx| {
                if vault.tab == Tab::Hosts && vault.editor.is_none() && vault.removing.is_none() {
                    vault.focus_home(window, cx);
                }
            });
        } else {
            self.close_dashboard(window, cx);
            self.close_docker(window, cx);
            self.close_monitor(window, cx);
            self.close_network(window, cx);
            self.close_notes(window, cx);
            self.close_database(window, cx);
            self.ssh_page = Some(self.ssh_anchor());
            self.ssh_focus.focus(window, cx);
            vault.update(cx, |vault, cx| vault.set_visible(true, window, cx));
        }
        cx.notify();
    }

    /// Command Palette entry: connect to `host`, or start a new one.
    pub(super) fn choose_ssh_host(
        &mut self,
        host: Option<i64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_ssh(window, cx);
        let vault = self.vault(window, cx);
        vault.update(cx, |vault, cx| {
            if vault.tab != Tab::Hosts {
                vault.select_tab(0, window, cx);
            }
            match host {
                Some(id) => vault.connect(id, window, cx),
                None => {
                    vault.create_pending = true;
                    cx.notify();
                }
            }
        });
    }

    pub(super) fn close_ssh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.hide_ssh(window, cx);
        self.focus_active(window, cx);
        cx.notify();
    }

    pub(super) fn connect_ssh(
        &mut self,
        host: Host,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let label = host.label.clone();
        let Some(pane) = self.spawn_session(None, Some(host), window, cx) else {
            return false;
        };
        self.hide_ssh(window, cx);
        self.show_new_tab(pane, Some(label), window, cx);
        true
    }
}

impl Vault {
    pub(super) fn saved_sftp(&self, cx: &App) -> super::state::Sftp {
        self.sftp.read(cx).saved_view()
    }

    pub(super) fn saved_view(&self) -> (usize, Option<i64>) {
        (
            TABS.iter()
                .position(|(tab, _)| *tab == self.tab)
                .unwrap_or_default(),
            self.current,
        )
    }

    pub(super) fn shutdown(&mut self, cx: &mut Context<Self>) -> Task<()> {
        let sftp = self.sftp.update(cx, SftpView::shutdown);
        let tunnels = self.tunnels.update(cx, TunnelsView::shutdown);
        cx.spawn(async move |_, _| {
            futures_lite::future::zip(sftp, tunnels).await;
        })
    }

    fn new(
        workspace: WeakEntity<Workspace>,
        data: DataDir,
        focus: FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(t("Find a host…")));
        let searched =
            cx.subscribe_in(
                &search,
                window,
                move |vault, _, event, window, cx| match event {
                    InputEvent::Change => {
                        cx.stop_active_drag(window);
                        vault.current = None;
                        vault.scroll.scroll_to_item_strict(0, ScrollStrategy::Top);
                        cx.notify();
                    }
                    InputEvent::PressEnter {
                        secondary: false,
                        shift: false,
                    } if !super::key_is_repeating() => {
                        if let Some(id) = vault.current_host(cx) {
                            vault.connect(id, window, cx);
                        }
                    }
                    _ => {}
                },
            );
        let sftp = cx.new(|cx| SftpView::new(data.clone(), window, cx));
        let tunnels = cx.new(|cx| TunnelsView::new(data.clone(), window, cx));
        let from_sftp = cx.subscribe_in(&sftp, window, |vault, _, event, window, cx| {
            let ConnectInTerminal(id) = event;
            vault.connect(*id, window, cx);
        });
        let from_tunnels = cx.subscribe_in(&tunnels, window, |vault, _, event, window, cx| {
            let ConnectInTerminal(id) = event;
            vault.connect(*id, window, cx);
        });
        let visibility = cx.observe_window_visibility(window, |vault, visibility, window, cx| {
            if !visibility.is_visible() && vault.focus.is_rendered(window) {
                cx.stop_active_drag(window);
            }
        });
        let mut vault = Self {
            workspace,
            data,
            tab: Tab::Hosts,
            tab_focus: std::array::from_fn(|_| cx.focus_handle()),
            sftp,
            tunnels,
            hosts: Vec::new(),
            ready: false,
            status: None,
            search,
            current: None,
            handles: HashMap::new(),
            writable: false,
            pending: false,
            editor: None,
            removing: None,
            create_pending: false,
            draft: None,
            offered: None,
            add_focus: cx.focus_handle(),
            cancel_focus: cx.focus_handle(),
            opener: None,
            focus,
            last_focus: None,
            scroll: UniformListScrollHandle::new(),
            _events: [searched, from_sftp, from_tunnels, visibility],
        };
        vault.load(cx);
        vault
    }

    pub(super) fn dialog_open(&self, cx: &App) -> bool {
        match self.tab {
            Tab::Hosts => self.editor.is_some() || self.removing.is_some(),
            Tab::Sftp => self.sftp.read(cx).dialog_open(),
            Tab::Tunnels => self.tunnels.read(cx).dialog_open(),
        }
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        self.ready = false;
        self.status = None;
        let data = self.data.clone();
        let task = cx.background_spawn(async move {
            let writable = data.is_writable();
            Ok((ssh::hosts(&data)?, writable))
        });
        cx.spawn(async move |vault, cx| {
            let result = task.await;
            let _ = vault.update(cx, |vault, cx| {
                match result {
                    Ok((hosts, writable)) => {
                        vault.ready = true;
                        vault.writable = writable;
                        vault.create_pending &= writable;
                        vault.draft = vault.draft.take().filter(|_| writable);
                        vault.set_hosts(hosts, cx);
                    }
                    Err(error) => {
                        vault.create_pending = false;
                        vault.draft = None;
                        vault.status = Some(error);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn set_hosts(&mut self, hosts: Vec<Host>, cx: &mut Context<Self>) {
        self.handles
            .retain(|id, _| hosts.iter().any(|host| host.id == *id));
        for host in &hosts {
            self.handles
                .entry(host.id)
                .or_insert_with(|| std::array::from_fn(|_| cx.focus_handle()));
        }
        self.sftp.update(cx, |view, cx| view.set_hosts(&hosts, cx));
        self.tunnels
            .update(cx, |view, cx| view.set_hosts(&hosts, cx));
        self.hosts = hosts;
    }

    fn start_edit(&mut self, host: Option<&Host>, window: &mut Window, cx: &mut Context<Self>) {
        if !self.writable || self.pending || self.editor.is_some() || self.removing.is_some() {
            return;
        }
        cx.stop_active_drag(window);
        self.opener = window.focused(cx);
        let empty = Host::default();
        let host = host.unwrap_or(&empty);
        let fields = [
            (t("Optional display name"), host.label.clone()),
            ("server.example.com", host.address.clone()),
            (t("Username"), host.username.clone()),
            (
                "22",
                host.port.map(|port| port.to_string()).unwrap_or_default(),
            ),
        ]
        .map(|(placeholder, value)| {
            cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(placeholder)
                    .default_value(value)
            })
        });
        let has_password = host.has_native_password() || host.has_old_native_password();
        let password = (host.credential_ref.is_none() || has_password).then(|| {
            let placeholder = if host.has_old_native_password() {
                t("Re-enter the SSH password to save it locally")
            } else if host.has_native_password() {
                t("Leave blank to keep the saved password")
            } else {
                t("Enter SSH password")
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
            has_password,
            clear_password: false,
            _submit: submit,
        });
        cx.notify();
    }

    fn ask_remove(&mut self, host: Host, window: &mut Window, cx: &mut Context<Self>) {
        if !self.writable || self.pending || self.editor.is_some() || self.removing.is_some() {
            return;
        }
        cx.stop_active_drag(window);
        self.opener = window.focused(cx);
        self.status = None;
        self.removing = Some(host);
        self.cancel_focus.focus(window, cx);
        cx.notify();
    }

    /// Discard the open dialog, including any unsaved password input.
    fn close_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending {
            return;
        }
        self.editor = None;
        self.removing = None;
        self.status = None;
        match self.opener.take() {
            Some(opener) if opener != self.focus => opener.focus(window, cx),
            _ => self.focus_home(window, cx),
        }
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
            self.status = Some("SSH port must be between 1 and 65535.");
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
            ssh::save(data, host, &password, clear, &PasswordFiles::new(data))
        });
    }

    fn remove(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.removing.as_ref().map(|host| host.id) else {
            return;
        };
        self.write(window, cx, move |data| {
            ssh::remove(data, id, &PasswordFiles::new(data))
        });
    }

    /// Move `id` to where `target` is now.
    fn place_host(&mut self, id: i64, target: i64, window: &mut Window, cx: &mut Context<Self>) {
        if id != target {
            self.current = Some(id);
            self.write(window, cx, move |data| ssh::place_host(data, id, target));
        }
    }

    fn import_config(
        &mut self,
        home: Option<std::path::PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.writable || self.pending {
            return;
        }
        self.pending = true;
        self.status = None;
        let known: std::collections::HashSet<_> = self
            .hosts
            .iter()
            .map(|host| host.address.to_ascii_lowercase())
            .collect();
        let read = cx.background_spawn(async move {
            let home = home
                .or_else(std::env::home_dir)
                .ok_or("Cannot find the home directory.")?;
            let (mut aliases, options) =
                rakit_terminal::completion::ssh_import(&home.join(".ssh/config"))?;
            aliases.retain(|alias| !known.contains(&alias.to_ascii_lowercase()));
            if aliases.is_empty() {
                return Err("No new literal SSH aliases found.");
            }
            Ok((aliases, options))
        });
        cx.spawn_in(window, async move |vault, cx| {
            let result = read.await;
            let Ok(Some((aliases, answer))) = vault.update_in(cx, |vault, window, cx| {
                vault.pending = false;
                cx.notify();
                let (aliases, options) = result.map_err(|error| vault.status = Some(error)).ok()?;
                let mut preview = aliases.iter().take(12).cloned().collect::<Vec<_>>().join(", ");
                if aliases.len() > 12 { preview.push_str(" …"); }
                let detail = format!("{}\n\n{} {}", preview,
                    t("Only aliases are saved. Host patterns and included files are skipped. OpenSSH still handles these options when connecting:"),
                    options.join(", "));
                let answer = window.prompt(PromptLevel::Info,
                    &tf("Import {0} SSH aliases?", &[&aliases.len().to_string()]),
                    Some(&detail), &[t("Cancel"), t("Import")], cx);
                Some((aliases, answer))
            }) else { return };
            if answer.await == Ok(1) {
                let _ = vault.update_in(cx, |vault, window, cx| {
                    vault.write(window, cx, move |data| ssh::import_aliases(data, &aliases));
                });
            }
        }).detach();
        cx.notify();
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
        self.pending = true;
        self.status = None;
        let data = self.data.clone();
        let task = cx.background_spawn(async move { write(&data) });
        cx.spawn_in(window, async move |vault, cx| {
            let result = task.await;
            let _ = vault.update_in(cx, |vault, window, cx| {
                vault.pending = false;
                match result {
                    Ok(hosts) => {
                        vault.set_hosts(hosts, cx);
                        if vault.editor.is_some() || vault.removing.is_some() {
                            if vault.removing.is_some() {
                                vault.opener = None;
                            }
                            // Leave the keyboard alone if the page is closed or elsewhere.
                            if vault.focus.contains_focused(window, cx) {
                                vault.close_dialog(window, cx);
                            } else {
                                vault.editor = None;
                                vault.removing = None;
                                vault.opener = None;
                                vault.last_focus = None;
                            }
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

    fn visible(&self, cx: &App) -> impl Iterator<Item = &Host> {
        let query = self.search.read(cx).value().trim().to_lowercase();
        self.hosts.iter().filter(move |host| {
            if query.is_empty() {
                return true;
            }
            let port = host.port.map(|port| port.to_string()).unwrap_or_default();
            format!("{} {} {} {port}", host.label, host.address, host.username)
                .to_lowercase()
                .contains(&query)
        })
    }

    fn current_host(&self, cx: &App) -> Option<i64> {
        self.visible(cx)
            .find(|host| Some(host.id) == self.current)
            .or_else(|| self.visible(cx).next())
            .map(|host| host.id)
    }

    fn focus_row(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.visible(cx).nth(index).map(|host| host.id) else {
            return;
        };
        self.current = Some(id);
        if let Some(handles) = self.handles.get(&id) {
            handles[CONNECT].focus(window, cx);
        }
        self.scroll.scroll_to_item(
            index / usize::from(crate::ui::card_grid_columns(window)),
            ScrollStrategy::Center,
        );
        cx.notify();
    }

    /// Keys on a focused host control: move between hosts, or reorder on the handle.
    fn host_grid_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let rows: Vec<i64> = self.visible(cx).map(|host| host.id).collect();
        let focused = rows.iter().enumerate().find_map(|(index, id)| {
            let handles = self.handles.get(id)?;
            let control = handles
                .iter()
                .position(|handle| handle.is_focused(window))?;
            Some((index, control))
        });
        let Some((index, control)) = focused else {
            return;
        };
        let key = event.keystroke.key.as_str();
        let modifiers = event.keystroke.modifiers;
        if modifiers.alt && control == GRIP && matches!(key, "up" | "down") {
            cx.stop_propagation();
            let other = if key == "up" {
                index.checked_sub(1)
            } else {
                Some(index + 1)
            };
            if let Some(&target) = other.and_then(|other| rows.get(other))
                && !event.is_held
            {
                self.place_host(rows[index], target, window, cx);
            }
            return;
        }
        if modifiers.modified() {
            return;
        }
        let columns = usize::from(crate::ui::card_grid_columns(window));
        let row = index / columns;
        let next = match key {
            "up" if row > 0 => index - columns,
            "down" if row < (rows.len() - 1) / columns => (index + columns).min(rows.len() - 1),
            "left" if index % columns > 0 => index - 1,
            "right" if index % columns + 1 < columns && index + 1 < rows.len() => index + 1,
            "up" | "down" | "left" | "right" => index,
            "home" => 0,
            "end" => rows.len() - 1,
            _ => return,
        };
        cx.stop_propagation();
        self.focus_row(next, window, cx);
    }

    pub(super) fn set_visible(
        &mut self,
        visible: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !visible {
            cx.stop_active_drag(window);
        }
        if !visible && self.tab == Tab::Sftp && self.sftp.read(cx).dialog_open() {
            self.last_focus = None;
        }
        self.sftp.update(cx, |view, cx| {
            view.set_visible(visible && self.tab == Tab::Sftp, window, cx);
        });
        self.tunnels.update(cx, |view, cx| {
            view.set_visible(visible && self.tab == Tab::Tunnels, window, cx);
        });
        cx.notify();
    }

    fn select_tab(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        cx.stop_active_drag(window);
        self.tab = TABS[index].0;
        self.set_visible(true, window, cx);
        self.tab_focus[index].focus(window, cx);
        cx.notify();
    }

    /// The search box exists only once a host is saved. Focusing it while it is
    /// hidden would leave shortcuts such as ⌥3 with nowhere to go.
    fn focus_home(&self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.hosts.is_empty() {
            self.search.focus_handle(cx).focus(window, cx);
        } else if self.writable && !self.pending {
            self.add_focus.focus(window, cx);
        } else if self.ready {
            self.tab_focus[0].focus(window, cx);
        } else {
            // Still loading: the page keeps the keyboard until the list arrives.
            self.focus.focus(window, cx);
        }
    }

    fn close_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.stop_active_drag(window);
        let workspace = self.workspace.clone();
        // Closing the page updates this vault's visibility.
        window.defer(cx, move |window, cx| {
            let _ = workspace.update(cx, |workspace, cx| workspace.close_ssh(window, cx));
        });
    }

    /// Escape: a drag first, then the dialog, then the page.
    fn dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if cx.stop_active_drag(window) {
            return;
        }
        if self.tab == Tab::Tunnels && self.tunnels.update(cx, |view, cx| view.dismiss(window, cx))
        {
            return;
        }
        if self.tab == Tab::Sftp && self.sftp.update(cx, |view, cx| view.dismiss(window, cx)) {
            return;
        }
        if self.tab == Tab::Hosts && (self.editor.is_some() || self.removing.is_some()) {
            self.close_dialog(window, cx);
        } else {
            self.close_page(window, cx);
        }
    }

    fn connect(&mut self, id: i64, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending {
            return;
        }
        self.pending = true;
        self.status = None;
        let requested_tab = self.tab;
        let data = self.data.clone();
        let task = cx.background_spawn(async move { ssh::host(&data, id) });
        cx.spawn_in(window, async move |vault, cx| {
            let host = task.await;
            let completion = vault.clone();
            let _ = vault.update_in(cx, |view, window, cx| {
                if view.tab != requested_tab {
                    view.pending = false;
                    cx.notify();
                    return;
                }
                let workspace = view.workspace.clone();
                // A successful handoff changes the visibility of this entity.
                window.defer(cx, move |window, cx| {
                    let result = workspace.update(cx, |workspace, cx| {
                        if workspace.closing || workspace.ssh_page != Some(workspace.ssh_anchor()) {
                            return None;
                        }
                        match host {
                            Ok(host) => (!workspace.connect_ssh(host, window, cx)).then_some(
                                "Unable to open an SSH pane. Check the host or close a terminal pane.",
                            ),
                            Err(error) => Some(error),
                        }
                    });
                    let _ = completion.update(cx, |view, cx| {
                        view.pending = false;
                        view.status = result.ok().flatten();
                        cx.notify();
                    });
                });
            });
        })
        .detach();
    }

    fn render_tabs(&self, theme: Theme, cx: &mut Context<Self>) -> Div {
        let tabs = TABS.iter().enumerate().map(|(index, &(tab, label))| {
            let selected = tab == self.tab;
            let glyph = match tab {
                Tab::Hosts => "server",
                Tab::Sftp => "files",
                Tab::Tunnels => "plug",
            };
            page_tab(("ssh-tab", index), glyph, t(label), selected, theme)
                .track_focus(&self.tab_focus[index].clone().tab_stop(selected))
                .on_click(
                    cx.listener(move |vault, _, window, cx| vault.select_tab(index, window, cx)),
                )
                .on_key_down(cx.listener(move |vault, event: &KeyDownEvent, window, cx| {
                    if event.keystroke.modifiers.modified() {
                        return;
                    }
                    let count = TABS.len();
                    let next = match event.keystroke.key.as_str() {
                        "left" => (index + count - 1) % count,
                        "right" => (index + 1) % count,
                        "home" => 0,
                        "end" => count - 1,
                        _ => return,
                    };
                    cx.stop_propagation();
                    vault.select_tab(next, window, cx);
                }))
        });
        page_tabs(tabs, theme)
    }

    fn render_hosts(
        &mut self,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let rows: Vec<Host> = self.visible(cx).cloned().collect();
        for host in &rows {
            if self.handles[&host.id]
                .iter()
                .any(|handle| handle.is_focused(window))
            {
                self.current = Some(host.id);
            }
        }
        let current = self.current_host(cx);
        let modal = self.editor.is_some() || self.removing.is_some();
        let can_add = self.writable && self.ready && !self.pending;
        let mut parts = Vec::new();
        let import = can_add.then(|| {
            button("import-ssh", t("Import ~/.ssh/config"), false, theme)
                .on_click(cx.listener(|vault, _, window, cx| vault.import_config(None, window, cx)))
        });
        if !self.hosts.is_empty() {
            parts.push(
                toolbar()
                    .child(search_box(
                        &self.search,
                        t("Search SSH hosts"),
                        window,
                        cx,
                        theme,
                    ))
                    .child(count_badge(
                        tf("{0} hosts", &[&rows.len().to_string()]),
                        theme,
                    ))
                    .child(div().flex_1())
                    .children(import)
                    .when(can_add, |bar| {
                        bar.child(add_button("new-ssh-host", t("New host"), theme).on_click(
                            cx.listener(|vault, _, window, cx| vault.start_edit(None, window, cx)),
                        ))
                    })
                    .into_any_element(),
            );
        } else if let Some(import) = import {
            parts.push(
                toolbar()
                    .child(div().flex_1())
                    .child(import)
                    .into_any_element(),
            );
        }
        if rows.is_empty() {
            let title = if !self.ready {
                t(if self.status.is_some() {
                    "The SSH vault is unavailable."
                } else {
                    "Loading SSH hosts…"
                })
            } else if self.hosts.is_empty() {
                t("No saved hosts.")
            } else {
                t("No matching hosts")
            };
            let action = if !self.ready {
                self.status.is_some().then(|| {
                    button("retry-ssh-hosts", t("Retry"), false, theme)
                        .on_click(cx.listener(|vault, _, _, cx| vault.load(cx)))
                })
            } else if !self.hosts.is_empty() {
                Some(
                    button("clear-ssh-search", t("Clear search"), false, theme).on_click(
                        cx.listener(|vault, _, window, cx| {
                            vault
                                .search
                                .update(cx, |search, cx| search.set_value("", window, cx));
                            vault.search.focus_handle(cx).focus(window, cx);
                            cx.notify();
                        }),
                    ),
                )
            } else {
                can_add.then(|| {
                    add_button("first-ssh-host", t("New host"), theme)
                        .track_focus(&self.add_focus.clone().tab_stop(true))
                        .on_click(
                            cx.listener(|vault, _, window, cx| vault.start_edit(None, window, cx)),
                        )
                })
            };
            parts.push(
                crate::ui::empty_state("server", title, theme)
                    .children(action)
                    .into_any_element(),
            );
            return parts;
        }
        let order: Vec<i64> = self.hosts.iter().map(|host| host.id).collect();
        let sortable = self.writable && !self.pending && !modal && self.hosts.len() > 1;
        let columns = crate::ui::card_grid_columns(window);
        let count = rows.len();
        let order = std::rc::Rc::new(order);
        let card = cx.processor(move |vault, index: usize, window, cx| {
            let host = &rows[index];
            let id = host.id;
            let handles = &vault.handles[&id];
            let tab_stop = !modal && current == Some(id);
            let handle = |control: usize| handles[control].clone().tab_stop(tab_stop);
            let focused = handles.iter().any(|handle| handle.is_focused(window));
            let mut address = endpoint(host);
            // The card shows an explicit port even when it is the default.
            if host.port == Some(22) {
                address.push_str(":22");
            }
            let drag = DragHost {
                id,
                label: host.label.clone().into(),
            };
            let from = order.iter().position(|other| *other == id);
            let positions = order.clone();
            let edit = host.clone();
            let remove = host.clone();
            let ring = move |item: StyleRefinement| item.border_color(rgb(theme.accent));
            let group = SharedString::from(format!("ssh-host-{id}"));
            // Show the connect arrow on hover or keyboard focus.
            let quiet = |actions: Div| {
                let group = group.clone();
                actions.when(!focused, |actions| {
                    actions
                        .invisible()
                        .group_hover(group, |actions| actions.visible())
                })
            };
            let initial = host_initial(host);
            crate::ui::grid_card(("ssh-host", id as usize), theme)
                .debug_selector(move || format!("ssh-host-{id}"))
                .group(group.clone())
                .when(focused, |row| row.bg(rgb(theme.raised)))
                .when(sortable, |row| {
                    row.drag_over::<DragHost>(move |row, drag, _, _| {
                        let source = positions.iter().position(|other| *other == drag.id);
                        let row = row.border_color(rgb(theme.accent));
                        match (columns > 1, source < from) {
                            (true, true) => row.border_r_2(),
                            (true, false) => row.border_l_2(),
                            (false, true) => row.border_b_2(),
                            (false, false) => row.border_t_2(),
                        }
                    })
                    .on_drop(cx.listener(
                        move |vault, drag: &DragHost, window, cx| {
                            vault.place_host(drag.id, id, window, cx)
                        },
                    ))
                })
                .child(
                    div()
                        .id(("ssh-connect", id as usize))
                        .track_focus(&handle(CONNECT))
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(px(12.))
                        .rounded(px(CONTROL_RADIUS))
                        .border_1()
                        .border_color(transparent_black())
                        .focus_visible(ring)
                        .cursor_pointer()
                        .child(host_tile(initial, theme))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .line_height(ui_text(17.))
                                .gap(px(2.))
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(ui_text(13.))
                                        .text_color(rgb(theme.heading))
                                        .font_weight(FontWeight::MEDIUM)
                                        .child(host.label.clone()),
                                )
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(ui_text(11.))
                                        .font_family("Menlo")
                                        .text_color(rgb(theme.muted))
                                        .child(address),
                                ),
                        )
                        .child(quiet(div()).child(icon("arrow-right", 14., theme.accent)))
                        .on_click(
                            cx.listener(move |vault, _, window, cx| vault.connect(id, window, cx)),
                        ),
                )
                .child(div().flex().items_center().gap(px(2.)).map(|actions| {
                    actions
                        .when(vault.writable, |actions| {
                            actions.child(
                                icon_button(
                                    ("ssh-grip", id as usize),
                                    "gripper",
                                    t("Drag to reorder · Alt+↑/↓"),
                                    theme,
                                )
                                .size(px(26.))
                                .border_1()
                                .border_color(transparent_black())
                                .focus_visible(ring)
                                .track_focus(&handle(GRIP))
                                .when(sortable, |grip| {
                                    grip.cursor_grab()
                                        .on_drag(drag, |drag, _, _, cx| cx.new(|_| drag.clone()))
                                }),
                            )
                        })
                        .child(div().flex_1())
                        .child({
                            let address = host.address.clone();
                            Button::new(("ssh-host-tools", id as usize))
                                .ghost()
                                .w(px(26.))
                                .h(px(26.))
                                .p_0()
                                .child(icon("ellipsis", 15., theme.secondary))
                                .track_focus(&handle(TOOLS))
                                .tab_stop(tab_stop)
                                .accessibility_label(t("Open in another tool"))
                                .tooltip(t("Open in another tool"))
                                .dropdown_menu(move |menu, _, _| {
                                    [
                                        (HostTool::Ping, "Ping"),
                                        (HostTool::Traceroute, "Traceroute"),
                                        #[cfg(target_os = "macos")]
                                        (HostTool::PortScan, "Port Scan"),
                                    ]
                                    .into_iter()
                                    .fold(
                                        menu,
                                        |menu, (tool, label)| {
                                            menu.menu(
                                                t(label),
                                                Box::new(OpenHost(tool, address.clone())),
                                            )
                                        },
                                    )
                                })
                        })
                        .when(vault.writable, |row| {
                            row.child(
                                icon_button(
                                    ("ssh-edit", id as usize),
                                    "pencil",
                                    t("Edit host"),
                                    theme,
                                )
                                .size(px(26.))
                                .border_1()
                                .border_color(transparent_black())
                                .focus_visible(ring)
                                .track_focus(&handle(EDIT))
                                .on_click(cx.listener(
                                    move |vault, _, window, cx| {
                                        vault.start_edit(Some(&edit), window, cx)
                                    },
                                )),
                            )
                            .child(
                                icon_button(
                                    ("ssh-remove", id as usize),
                                    "trash",
                                    t("Remove host"),
                                    theme,
                                )
                                .size(px(26.))
                                .border_1()
                                .border_color(transparent_black())
                                .focus_visible(ring)
                                .track_focus(&handle(REMOVE))
                                .on_click(cx.listener(
                                    move |vault, _, window, cx| {
                                        vault.ask_remove(remove.clone(), window, cx)
                                    },
                                )),
                            )
                        })
                }))
        });
        parts.push(
            crate::ui::virtual_card_grid("ssh-host-grid", columns, count, card)
                .track_scroll(&self.scroll)
                .on_key_down(cx.listener(Self::host_grid_key))
                .into_any_element(),
        );
        parts
    }

    fn render_dialog(
        &self,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let status = self
            .status
            .map(|status| div().text_color(rgb(theme.warning)).child(t(status)));
        let cancel = button("cancel-ssh-dialog", t("Cancel"), false, theme)
            .on_click(cx.listener(|vault, _, window, cx| vault.close_dialog(window, cx)));
        let panel = if let Some(editor) = &self.editor {
            let [name, host, username, port] = &editor.fields;
            let title = t(if editor.id == 0 {
                "New host"
            } else {
                "Edit host"
            });
            dialog(window, theme)
                .child(dialog_heading("server", title, theme).child(
                    dialog_close("close-ssh-dialog", theme).on_click(
                        cx.listener(|vault, _, window, cx| vault.close_dialog(window, cx)),
                    ),
                ))
                .child(field(t("Name"), name, window, cx, theme))
                .child(field(t("Host"), host, window, cx, theme))
                .child(
                    div()
                        .flex()
                        .gap(px(12.))
                        .child(
                            field(t("Username"), username, window, cx, theme)
                                .flex_1()
                                .min_w_0(),
                        )
                        .child(field(t("Port"), port, window, cx, theme).w(px(110.))),
                )
                .children(
                    editor
                        .password
                        .as_ref()
                        .map(|input| field(t("Password"), input, window, cx, theme)),
                )
                .children(editor.has_password.then(|| {
                    crate::ui::checkbox(
                        "clear-ssh-password",
                        t("Remove saved password"),
                        editor.clear_password,
                        theme,
                    )
                    .on_click(cx.listener(|vault, checked: &bool, _, cx| {
                        if let Some(editor) = &mut vault.editor {
                            editor.clear_password = *checked;
                            cx.notify();
                        }
                    }))
                }))
                .when(editor.password.is_some(), |form| {
                    form.child(note(
                        t("Saved in a local file readable only by your account."),
                        theme,
                    ))
                })
                .children(status)
                .child(
                    actions(theme).child(cancel).child(
                        button(
                            "save-ssh-host",
                            t(if self.pending {
                                "Saving…"
                            } else {
                                "Save host"
                            }),
                            true,
                            theme,
                        )
                        .on_click(cx.listener(|vault, _, window, cx| vault.save(window, cx))),
                    ),
                )
        } else {
            let host = self.removing.as_ref()?;
            dialog(window, theme)
                .child(dialog_heading("trash", t("Remove host?"), theme))
                .child(host.label.clone())
                .child(note(t("Also removes the saved password."), theme))
                .children(status)
                .child(
                    actions(theme)
                        .child(cancel.track_focus(&self.cancel_focus.clone().tab_stop(true)))
                        .child(
                            dialog_button(
                                "confirm-ssh-remove",
                                t("Remove host"),
                                Kind::Danger,
                                true,
                                theme,
                            )
                            .on_click(cx.listener(|vault, _, window, cx| vault.remove(window, cx))),
                        ),
                )
        };
        Some(
            backdrop().child(
                panel
                    .on_mouse_down_out(
                        cx.listener(|vault, _, window, cx| vault.close_dialog(window, cx)),
                    )
                    .dialog_in("ssh-dialog"),
            ),
        )
    }
}

/// A focusable text button; Enter and Space click it.
pub(super) fn button(
    id: &'static str,
    label: &'static str,
    primary: bool,
    theme: Theme,
) -> Stateful<Div> {
    let kind = if primary { Kind::Primary } else { Kind::Plain };
    dialog_button(id, label, kind, true, theme)
}

/// The toolbar above a list: search, a count, and the add button on the right.
pub(super) fn toolbar() -> Div {
    div()
        .flex_none()
        .w_full()
        .flex()
        .items_center()
        .gap(px(8.))
        .px(px(16.))
        .py(px(12.))
}

pub(super) fn search_box(
    input: &Entity<InputState>,
    label: &'static str,
    window: &Window,
    cx: &App,
    theme: Theme,
) -> Div {
    div().flex_1().max_w(px(340.)).child(text_field(
        input,
        label,
        Some("search"),
        Vec::new(),
        window,
        cx,
        theme,
    ))
}

pub(super) fn add_button(id: &'static str, label: &'static str, theme: Theme) -> Stateful<Div> {
    primary_button(id, label, theme)
        .tab_index(0)
        .flex_row_reverse()
        .gap(px(6.))
        .child(icon("plus", 14., theme.accent_contrast))
}

pub(super) fn count_badge(text: impl Into<SharedString>, theme: Theme) -> Div {
    div()
        .flex_none()
        .px(px(8.))
        .py(px(2.))
        .rounded_full()
        .bg(rgb(theme.control))
        .text_size(ui_text(11.))
        .text_color(rgb(theme.muted))
        .child(text.into())
}

/// A dialog panel to put inside [`scrim`].
pub(super) fn dialog(window: &Window, theme: Theme) -> Div {
    crate::ui::dialog(theme).w(px(420.).min(window.viewport_size().width - px(32.)))
}

pub(super) fn note(text: &'static str, theme: Theme) -> Div {
    div()
        .text_size(ui_text(11.))
        .text_color(rgb(theme.muted))
        .child(text)
}

/// A labelled input inside a dialog.
pub(super) fn field(
    label: &'static str,
    input: &Entity<InputState>,
    window: &Window,
    cx: &App,
    theme: Theme,
) -> Div {
    let control = text_field(input, label, None, Vec::new(), window, cx, theme).h(px(32.));
    dialog_field(label, control, theme)
}

/// The square before a host's name: its initial, or an icon for the local side.
pub(super) fn host_tile(mark: impl IntoElement, theme: Theme) -> Div {
    div()
        .size(px(36.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(CARD_RADIUS))
        .bg(rgba((theme.accent << 8) | 0x1f))
        .text_size(ui_text(14.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(theme.accent))
        .child(mark)
}

pub(super) fn host_initial(host: &Host) -> String {
    host.label
        .chars()
        .find(|character| character.is_alphanumeric())
        .map_or_else(|| "?".into(), |first| first.to_uppercase().collect())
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
        if self.ready
            && !self.pending
            && self.editor.is_none()
            && self.removing.is_none()
            && let Some(address) = self.offered.take()
        {
            cx.defer_in(window, |vault, window, cx| {
                let saved = vault
                    .hosts
                    .iter()
                    .any(|host| host.address.eq_ignore_ascii_case(&address));
                if saved {
                    vault
                        .search
                        .update(cx, |search, cx| search.set_value(address, window, cx));
                    vault.search.focus_handle(cx).focus(window, cx);
                } else {
                    let host = Host {
                        label: address.clone(),
                        address,
                        ..Host::default()
                    };
                    vault.start_edit(Some(&host), window, cx);
                }
            });
        }
        if self.draft.is_some()
            && self.ready
            && !self.pending
            && self.editor.is_none()
            && self.removing.is_none()
            && let Some((host, password)) = self.draft.take()
        {
            cx.defer_in(window, move |vault, window, cx| {
                vault.start_edit(Some(&host), window, cx);
                // Still masked, and saved only if the form is.
                if let Some(password) = password
                    && let Some(field) = vault
                        .editor
                        .as_ref()
                        .and_then(|editor| editor.password.clone())
                {
                    field.update(cx, |field, cx| {
                        field.set_value(password.to_string(), window, cx);
                    });
                }
            });
        }
        if self.create_pending
            && self.ready
            && !self.pending
            && self.editor.is_none()
            && self.removing.is_none()
        {
            self.create_pending = false;
            cx.defer_in(window, |vault, window, cx| {
                vault.start_edit(None, window, cx);
            });
        }
        if self.focus.is_focused(window) {
            // Just opened, or returning from an overlay: restore the last control.
            let restore = self.last_focus.clone();
            cx.defer_in(window, move |vault, window, cx| {
                if !vault.focus.is_focused(window) {
                    return;
                }
                match restore.filter(|handle| vault.focus.contains(handle, window)) {
                    Some(handle) => handle.focus(window, cx),
                    None if vault.tab == Tab::Hosts && vault.editor.is_some() => {
                        if let Some(editor) = &vault.editor {
                            editor.fields[0].focus_handle(cx).focus(window, cx);
                        }
                    }
                    None if vault.tab == Tab::Hosts && vault.removing.is_some() => {
                        vault.cancel_focus.focus(window, cx);
                    }
                    None if vault.tab == Tab::Tunnels && vault.tunnels.read(cx).dialog_open() => {
                        vault.tunnels.read(cx).dialog_focus(cx).focus(window, cx);
                    }
                    None if vault.tab == Tab::Hosts => vault.focus_home(window, cx),
                    None => {
                        let index = TABS.iter().position(|(tab, _)| *tab == vault.tab);
                        vault.tab_focus[index.unwrap_or(0)].focus(window, cx);
                    }
                }
            });
        } else if self.focus.contains_focused(window, cx) {
            self.last_focus = window.focused(cx);
        }
        let body = match self.tab {
            Tab::Hosts => self.render_hosts(theme, window, cx),
            Tab::Sftp => vec![self.sftp.clone().into_any_element()],
            Tab::Tunnels => vec![self.tunnels.clone().into_any_element()],
        };
        let dialog = (self.tab == Tab::Hosts)
            .then(|| self.render_dialog(theme, window, cx))
            .flatten();
        // Load errors have their own empty state; dialogs show their own status.
        let status = self.status.filter(|_| self.ready && dialog.is_none());
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .bg(rgb(theme.terminal.background))
            .text_color(rgb(theme.text))
            .text_size(ui_text(12.))
            .track_focus(&self.focus)
            .on_action(
                cx.listener(|vault, _: &super::ClosePane, window, cx| vault.close_page(window, cx)),
            )
            .on_action(
                cx.listener(|vault, _: &super::CloseTab, window, cx| vault.close_page(window, cx)),
            )
            .on_key_down(cx.listener(|vault, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" && !event.keystroke.modifiers.modified() {
                    cx.stop_propagation();
                    if !event.is_held {
                        vault.dismiss(window, cx);
                    }
                }
            }))
            .on_action(cx.listener(|vault, _: &Escape, window, cx| {
                cx.stop_propagation();
                if !super::key_is_repeating() {
                    vault.dismiss(window, cx);
                }
            }))
            // Only Search moves into the list; other inputs keep their arrows.
            .capture_action(cx.listener(|vault, _: &MoveUp, window, cx| {
                if vault.search.focus_handle(cx).is_focused(window) {
                    cx.stop_propagation();
                    let last = vault.visible(cx).count().saturating_sub(1);
                    vault.focus_row(last, window, cx);
                }
            }))
            .capture_action(cx.listener(|vault, _: &MoveDown, window, cx| {
                if vault.search.focus_handle(cx).is_focused(window) {
                    cx.stop_propagation();
                    vault.focus_row(0, window, cx);
                }
            }))
            .child(self.render_tabs(theme, cx))
            .children(status.map(|status| {
                div()
                    .flex_none()
                    .px(px(12.))
                    .py(px(4.))
                    .text_color(rgb(theme.warning))
                    .child(t(status))
            }))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .children(body)
                    .drop_in((
                        "ssh-page",
                        TABS.iter()
                            .position(|(tab, _)| *tab == self.tab)
                            .unwrap_or(0),
                    )),
            )
            .children(dialog)
    }
}

#[cfg(test)]
mod phase3_headless {
    use super::{DataDir, Host, Prefs, Tab, Workspace};
    use crate::{history::History, workspace::Sessions};
    use gpui::{TestAppContext, VisualTestContext, px, size};
    use rakit_core::settings::Settings;
    use std::{cell::RefCell, rc::Rc, time::Duration};

    fn settle(cx: &mut VisualTestContext) {
        cx.executor().advance_clock(Duration::from_millis(50));
        cx.run_until_parked();
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
    }

    #[gpui::test]
    fn startup_opens_the_saved_page_and_tab(cx: &mut TestAppContext) {
        use crate::workspace::state::{self, Page, State};
        let root = tempfile::tempdir().unwrap();
        let data = DataDir::new(root.path(), Some(root.path())).unwrap();
        state::save(
            &data,
            &State {
                page: Page::Ssh,
                ssh_tab: 2,
                explorer: true,
                ..State::default()
            },
        )
        .unwrap();
        let saved = state::load(&data);
        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(Prefs::new(Settings::default()));
            cx.set_global(History::default());
        });
        cx.executor().allow_parking();
        let (view, cx) = cx.add_window_view(|window, cx| {
            Workspace::new(
                Rc::new(RefCell::new(Sessions::default())),
                data,
                (None, Vec::new()),
                saved,
                None,
                window,
                cx,
            )
        });
        settle(cx);
        view.read_with(cx, |view, cx| {
            assert!(view.ssh_page.is_some());
            assert!(view.explorer_visible);
            assert!(view.ssh.as_ref().unwrap().read(cx).tab == Tab::Tunnels);
        });
    }

    #[gpui::test]
    fn ssh_workspace_shortcut_and_tab_navigation(cx: &mut TestAppContext) {
        let root = tempfile::tempdir().unwrap();
        let data = DataDir::new(root.path(), Some(root.path())).unwrap();
        let keys = rakit_core::keybindings::load(&data);
        cx.update(|cx| {
            gpui_kit::init(cx);
            crate::pane::bind_composer(cx);
            crate::notes::bind(cx);
            cx.set_global(Prefs::new(Settings::default()));
            cx.set_global(History::default());
            cx.bind_keys(crate::workspace::bindings(&keys, cx));
        });
        let sessions = Rc::new(RefCell::new(Sessions::default()));
        cx.executor().allow_parking();
        let (view, cx) = cx.add_window_view(|window, cx| {
            Workspace::new(
                sessions.clone(),
                data,
                (None, Vec::new()),
                Default::default(),
                None,
                window,
                cx,
            )
        });
        settle(cx);
        cx.simulate_keystrokes("alt-3");
        settle(cx);
        let vault = view.read_with(cx, |view, _| {
            assert!(view.ssh_page.is_some());
            view.ssh.clone().unwrap()
        });
        assert!(vault.read_with(cx, |vault, _| vault.ready));
        std::fs::create_dir(root.path().join(".ssh")).unwrap();
        std::fs::write(
            root.path().join(".ssh/config"),
            "Host demo DEMO *.test\n  ProxyJump example.test\n",
        )
        .unwrap();
        for answer in ["Cancel", "Import"] {
            vault.update_in(cx, |vault, window, cx| {
                vault.import_config(Some(root.path().to_owned()), window, cx)
            });
            settle(cx);
            let (_, detail) = cx.pending_prompt().unwrap();
            assert!(detail.contains("proxyjump") && !detail.contains("example.test"));
            cx.simulate_prompt_answer(answer);
            settle(cx);
            vault.read_with(cx, |vault, _| {
                let hosts = rakit_core::ssh::hosts(&vault.data).unwrap();
                assert_eq!(hosts.len(), usize::from(answer == "Import"));
                assert_eq!(hosts.len(), vault.hosts.len());
            });
        }
        cx.simulate_resize(size(px(980.), px(640.)));
        cx.update(|window, cx| {
            vault.update(cx, |vault, cx| {
                vault.set_hosts(
                    (1..=500)
                        .map(|id| Host {
                            id,
                            label: format!("Host {id}"),
                            address: "localhost".into(),
                            ..Host::default()
                        })
                        .collect(),
                    cx,
                );
                vault.focus_row(0, window, cx);
            });
        });
        settle(cx);
        let bounds = ["ssh-host-1", "ssh-host-2", "ssh-host-3", "ssh-host-4"]
            .map(|id| cx.debug_bounds(id).unwrap());
        assert!(bounds[1].left() > bounds[0].left());
        assert!(bounds[2].right() > px(900.));
        assert_eq!(bounds[0].size.width, bounds[3].size.width);
        assert_eq!(bounds[0].top(), bounds[2].top());
        assert!(bounds[3].top() > bounds[0].top());
        cx.simulate_keystrokes("right down");
        settle(cx);
        assert_eq!(vault.read_with(cx, |vault, _| vault.current), Some(5));
        assert!(cx.debug_bounds("ssh-host-500").is_none());
        cx.simulate_keystrokes("end");
        settle(cx);
        assert!(cx.debug_bounds("ssh-host-500").is_some());
        cx.simulate_keystrokes("home");
        settle(cx);
        cx.simulate_resize(size(px(490.), px(640.)));
        settle(cx);
        let first = cx.debug_bounds("ssh-host-1").unwrap();
        let second = cx.debug_bounds("ssh-host-2").unwrap();
        assert!(first.left() == second.left() && first.top() < second.top());
        cx.update(|window, cx| {
            vault.update(cx, |vault, cx| {
                vault.tab_focus[0].focus(window, cx);
            });
        });
        cx.simulate_keystrokes("right");
        settle(cx);
        assert!(vault.read_with(cx, |vault, _| vault.tab == Tab::Sftp));
        cx.simulate_keystrokes("right");
        settle(cx);
        assert!(vault.read_with(cx, |vault, _| vault.tab == Tab::Tunnels));
        cx.simulate_keystrokes("escape");
        settle(cx);
        assert!(view.read_with(cx, |view, _| view.ssh_page.is_none()));
        cx.simulate_keystrokes("alt-3");
        settle(cx);
        assert!(view.read_with(cx, |view, _| view.ssh_page.is_some()));
        cx.update(|window, cx| {
            view.update(cx, |view, cx| view.request_quit(window, cx));
        });
        settle(cx);
        assert!(sessions.borrow().shutting_down);
        assert!(sessions.borrow().active.is_empty());
    }

    #[gpui::test]
    fn close_shortcuts_leave_the_terminal_under_a_page_alone(cx: &mut TestAppContext) {
        let root = tempfile::tempdir().unwrap();
        let data = DataDir::new(root.path(), Some(root.path())).unwrap();
        let keys = rakit_core::keybindings::load(&data);
        cx.update(|cx| {
            gpui_kit::init(cx);
            crate::pane::bind_composer(cx);
            crate::notes::bind(cx);
            cx.set_global(Prefs::new(Settings::default()));
            cx.set_global(History::default());
            cx.bind_keys(crate::workspace::bindings(&keys, cx));
        });
        let sessions = Rc::new(RefCell::new(Sessions::default()));
        cx.executor().allow_parking();
        let (view, cx) = cx.add_window_view(|window, cx| {
            Workspace::new(
                sessions.clone(),
                data,
                (None, Vec::new()),
                Default::default(),
                None,
                window,
                cx,
            )
        });
        settle(cx);
        cx.simulate_keystrokes("ctrl-r");
        settle(cx);
        cx.simulate_keystrokes("alt-s");
        settle(cx);
        assert!(!view.read_with(cx, |ws, _| ws.monitor_visible));
        cx.simulate_keystrokes("escape");
        settle(cx);
        for key in ["alt-a", "alt-s"] {
            for visible in [true, false] {
                cx.simulate_keystrokes(key);
                settle(cx);
                view.read_with(cx, |ws, _| {
                    assert_eq!(ws.dashboard.is_some(), visible && key == "alt-a");
                    assert_eq!(ws.monitor_visible, visible && key == "alt-s");
                });
            }
        }
        // ⌘W closes Notes and Network Tools. ⇧⌘W is bound to the terminal only.
        // Neither may close the tab underneath.
        for open in ["alt-2", "alt-1"] {
            cx.simulate_keystrokes(open);
            settle(cx);
            assert!(view.read_with(cx, |view, _| view.notes_visible || view.network_visible));
            cx.simulate_keystrokes("cmd-shift-w");
            settle(cx);
            assert_eq!(view.read_with(cx, |view, _| view.tabs.len()), 1, "{open}");
            cx.simulate_keystrokes("cmd-w");
            settle(cx);
            view.read_with(cx, |view, _| {
                assert!(!view.notes_visible && !view.network_visible, "{open}");
                assert_eq!(view.tabs.len(), 1);
            });
        }
        cx.update(|window, cx| {
            view.update(cx, |view, cx| view.request_quit(window, cx));
        });
        settle(cx);
    }
}
