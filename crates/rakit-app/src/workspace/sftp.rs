//! The SFTP tab of the SSH workspace: two file panels and a transfer queue,
//! ported from RaKit src/features/ssh/{SftpPane,FilePanel}.tsx.
//!
//! The view lives as long as the workspace, also while the page is closed.
//! Every blocking `rakit_ssh` call runs on the background executor; a panel's
//! `epoch` discards results that arrive after the user moved on.

mod model;
mod panel;
mod parts;

use super::ssh::ConnectInTerminal;
use crate::{prefs::Prefs, ssh_passwords::PasswordFiles};
use gpui::{prelude::*, *};
use gpui_kit::component::input::{InputEvent, InputState, SelectAll};
use model::Sort;
use rakit_core::{DataDir, i18n::t, ssh::Host};
use rakit_ssh::sftp::{Directory, Preview, Progress, Sftp, Side, TransferInput};
use std::{
    cell::Cell,
    collections::{HashMap, HashSet},
    path::PathBuf,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

const LEFT: usize = 0;
const RIGHT: usize = 1;

struct Panel {
    directory: Option<Rc<Directory>>,
    /// Indexes of the visible entries.
    rows: Rc<Vec<usize>>,
    loading: bool,
    disconnecting: bool,
    epoch: u64,
    query: Entity<InputState>,
    filtering: bool,
    hidden: bool,
    sort: Sort,
    descending: bool,
    selected: HashSet<String>,
    anchor: Option<String>,
    cursor: Option<String>,
    back: Vec<String>,
    forward: Vec<String>,
    focus: FocusHandle,
    list: FocusHandle,
    identity: FocusHandle,
    filter_toggle: FocusHandle,
    scroll: UniformListScrollHandle,
    path_scroll: ScrollHandle,
}

impl Panel {
    fn new(window: &mut Window, cx: &mut Context<SftpView>) -> Self {
        Self {
            directory: None,
            rows: Rc::default(),
            loading: false,
            disconnecting: false,
            epoch: 0,
            query: cx.new(|cx| InputState::new(window, cx).placeholder(t("Filter files"))),
            filtering: false,
            hidden: false,
            sort: Sort::Name,
            descending: false,
            selected: HashSet::new(),
            anchor: None,
            cursor: None,
            back: Vec::new(),
            forward: Vec::new(),
            focus: cx.focus_handle(),
            list: cx.focus_handle().tab_stop(true),
            identity: cx.focus_handle().tab_stop(true),
            filter_toggle: cx.focus_handle().tab_stop(true),
            scroll: UniformListScrollHandle::new(),
            path_scroll: ScrollHandle::new(),
        }
    }

    /// Visible names in row order.
    fn names(&self) -> Vec<&str> {
        self.directory.as_ref().map_or_else(Vec::new, |directory| {
            self.rows
                .iter()
                .map(|&i| directory.entries[i].name.as_str())
                .collect()
        })
    }

    /// The selection in row order; hidden rows never count.
    fn items(&self) -> Vec<String> {
        self.names()
            .into_iter()
            .filter(|name| self.selected.contains(*name))
            .map(str::to_owned)
            .collect()
    }

    fn can_transfer(&self, names: &[String]) -> bool {
        let Some(directory) = &self.directory else {
            return false;
        };
        let wanted: HashSet<&str> = names.iter().map(String::as_str).collect();
        !names.is_empty()
            && directory
                .entries
                .iter()
                .filter(|entry| wanted.contains(entry.name.as_str()))
                .filter(|entry| matches!(entry.kind.as_str(), "file" | "folder"))
                .count()
                == wanted.len()
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Action {
    Transfer,
    Mkdir,
    Rename,
    Delete,
}

enum Modal {
    Hosts {
        panel: usize,
        search: Entity<InputState>,
        _events: Subscription,
    },
    Transfer {
        preview: Preview,
        replace: bool,
    },
    Name {
        action: Action,
        panel: usize,
        directory: Rc<Directory>,
        names: Vec<String>,
        input: Entity<InputState>,
        _events: Subscription,
    },
    Delete {
        panel: usize,
        directory: Rc<Directory>,
        names: Vec<String>,
    },
}

#[derive(Clone, Copy)]
enum MenuCommand {
    Act(Action),
    Disconnect,
    Refresh,
}

pub(super) struct SftpView {
    /// Saved hosts in vault order.
    hosts: Vec<Host>,
    service: Option<Arc<Sftp>>,
    panels: [Panel; 2],
    /// The left panel shows a second server instead of a local folder.
    left_remote: bool,
    initialized: bool,
    saved_local: Option<PathBuf>,
    /// One pick or connect at a time.
    connecting: bool,
    connect_cancel: Option<(usize, Arc<AtomicBool>)>,
    /// A preview, write or queue action is running.
    busy: bool,
    error: Option<String>,
    form_error: Option<String>,
    modal: Option<Modal>,
    /// Changes with every dialog, so a late result cannot close a newer one.
    modal_serial: u64,
    opener: Option<FocusHandle>,
    dialog_focus: FocusHandle,
    visible: bool,
    window_visible: bool,
    gesture_revision: u64,
    jobs: Vec<Progress>,
    statuses: HashMap<String, String>,
    queue_open: bool,
    refresh_pending: bool,
    poll: Option<Task<()>>,
    /// Width of the left panel in percent.
    ratio: f32,
    width: Rc<Cell<Pixels>>,
    divider: FocusHandle,
    _events: [Subscription; 6],
}

impl EventEmitter<ConnectInTerminal> for SftpView {}

impl SftpView {
    pub(super) fn new(data: DataDir, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let panels = [Panel::new(window, cx), Panel::new(window, cx)];
        let [left, right] = [LEFT, RIGHT].map(|index| {
            cx.subscribe(&panels[index].query, move |view, _, event, cx| {
                if matches!(event, InputEvent::Change) {
                    let panel = &mut view.panels[index];
                    panel.selected.clear();
                    panel.anchor = None;
                    view.arrange(index, cx);
                }
            })
        });
        let passwords = Arc::new(PasswordFiles::new(&data));
        let service = Some(Arc::new(Sftp::new(data, passwords)));
        let quit = cx.on_app_quit(Self::shutdown);
        let release = cx.on_release(|view, cx| {
            if let Some(service) = view.service.take() {
                cx.background_spawn(async move { service.close() }).detach();
            }
        });
        let activation = cx.observe_window_activation(window, |view, window, cx| {
            if view.visible && !window.is_window_active() {
                view.gesture_revision += 1;
                cx.stop_active_drag(window);
            }
        });
        let visibility = cx.observe_window_visibility(window, |view, visibility, window, cx| {
            view.window_visible = visibility == WindowVisibility::Visible;
            if view.visible {
                view.update_visibility(window, cx);
            }
        });
        Self {
            hosts: Vec::new(),
            error: service.is_none().then(|| "SFTP unavailable.".into()),
            service,
            panels,
            left_remote: false,
            initialized: false,
            saved_local: None,
            connecting: false,
            connect_cancel: None,
            busy: false,
            form_error: None,
            modal: None,
            modal_serial: 0,
            opener: None,
            dialog_focus: cx.focus_handle().tab_stop(true),
            visible: false,
            window_visible: window.visibility() == WindowVisibility::Visible,
            gesture_revision: 0,
            jobs: Vec::new(),
            statuses: HashMap::new(),
            queue_open: true,
            refresh_pending: false,
            poll: None,
            ratio: 50.,
            width: Rc::default(),
            divider: cx.focus_handle().tab_stop(true),
            _events: [left, right, quit, release, activation, visibility],
        }
    }

    /// Called after the vault loads or changes.
    pub(super) fn saved_view(&self) -> super::state::Sftp {
        super::state::Sftp {
            local: self.panels[LEFT]
                .directory
                .as_ref()
                .filter(|dir| !dir.remote)
                .map(|dir| PathBuf::from(&dir.path))
                .or_else(|| self.saved_local.clone()),
            left_remote: self.left_remote,
            ratio: self.ratio,
            queue_open: self.queue_open,
            hidden: std::array::from_fn(|i| self.panels[i].hidden),
            sort: std::array::from_fn(|i| self.panels[i].sort as u8),
            descending: std::array::from_fn(|i| self.panels[i].descending),
        }
    }

    pub(super) fn restore_view(&mut self, saved: super::state::Sftp) {
        self.saved_local = saved.local.filter(|path| path.is_absolute());
        self.left_remote = saved.left_remote;
        self.ratio = saved.ratio.clamp(30., 70.);
        self.queue_open = saved.queue_open;
        for (i, panel) in self.panels.iter_mut().enumerate() {
            panel.hidden = saved.hidden[i];
            panel.sort = [Sort::Name, Sort::Size, Sort::Modified]
                .get(saved.sort[i] as usize)
                .copied()
                .unwrap_or(Sort::Name);
            panel.descending = saved.descending[i];
        }
    }

    pub(super) fn set_hosts(&mut self, hosts: &[Host], cx: &mut Context<Self>) {
        self.hosts = hosts.to_vec();
        cx.notify();
    }

    /// App quit: stop every transfer and resolve once it is cleaned up.
    pub(super) fn shutdown(&mut self, cx: &mut Context<Self>) -> Task<()> {
        self.poll = None;
        if let Some((_, cancel)) = self.connect_cancel.take() {
            cancel.store(true, Ordering::Release);
        }
        match self.service.take() {
            Some(service) => cx.background_spawn(async move { service.close() }),
            None => Task::ready(()),
        }
    }

    pub(super) fn set_visible(
        &mut self,
        visible: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.visible != visible {
            self.visible = visible;
            self.update_visibility(window, cx);
        }
    }

    fn update_visibility(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.visible && self.window_visible {
            self.start_poll(cx);
        } else {
            self.poll = None;
            self.gesture_revision += 1;
            cx.stop_active_drag(window);
            self.modal_serial += 1;
            self.dismissed_preview(cx);
            if !self.visible {
                self.opener = None;
            }
        }
        cx.notify();
    }

    pub(super) fn dialog_open(&self) -> bool {
        self.modal.is_some()
    }

    pub(super) fn dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.modal.is_some() {
            self.close_modal(window, cx);
        } else if let Some(index) = [LEFT, RIGHT].into_iter().find(|&index| {
            let panel = &self.panels[index];
            panel.filtering && panel.query.focus_handle(cx).is_focused(window)
        }) {
            self.toggle_filter(index, window, cx);
        } else {
            return false;
        }
        cx.notify();
        true
    }

    fn connected(&self) -> bool {
        self.panels
            .iter()
            .all(|panel| panel.directory.is_some() && !panel.loading)
    }

    fn panel_busy(&self, index: usize) -> bool {
        self.busy || self.panels[index].loading || self.panels[index].disconnecting
    }

    fn is_remote(&self, index: usize) -> bool {
        index == RIGHT || self.left_remote
    }

    /// The connection or folder that owns this panel's token.
    fn side(index: usize, remote: bool) -> Side {
        match (index, remote) {
            (RIGHT, _) => Side::Remote,
            (_, true) => Side::Peer,
            _ => Side::Local,
        }
    }

    /// Recompute the visible rows after entries or view options change.
    fn arrange(&mut self, index: usize, cx: &mut Context<Self>) {
        let panel = &mut self.panels[index];
        let query = panel.query.read(cx).value();
        panel.rows = Rc::new(panel.directory.as_ref().map_or_else(Vec::new, |directory| {
            model::sorted(
                &directory.entries,
                &query,
                panel.sort,
                panel.descending,
                panel.hidden,
            )
        }));
        if !panel.hidden {
            panel.selected.retain(|name| !name.starts_with('.'));
            if panel.anchor.as_ref().is_some_and(|n| n.starts_with('.')) {
                panel.anchor = None;
            }
        }
        if let Some(cursor) = &panel.cursor
            && !panel.names().contains(&cursor.as_str())
        {
            panel.cursor = None;
        }
        self.gesture_revision += 1;
        cx.notify();
    }

    fn set_directory(
        &mut self,
        index: usize,
        directory: Option<Directory>,
        cx: &mut Context<Self>,
    ) {
        if index == LEFT
            && let Some(local) = directory.as_ref().filter(|dir| !dir.remote)
        {
            self.saved_local = Some(PathBuf::from(&local.path));
        }
        let panel = &mut self.panels[index];
        let old = panel.directory.as_ref().map(|d| (&d.token, &d.path));
        let new = directory.as_ref().map(|d| (&d.token, &d.path));
        if old.map(|d| d.0) != new.map(|d| d.0) {
            panel.back.clear();
            panel.forward.clear();
        }
        let moved = old != new;
        panel.directory = directory.map(Rc::new);
        if moved {
            panel.selected.clear();
            panel.anchor = None;
            panel.cursor = None;
            panel.scroll.scroll_to_item(0, ScrollStrategy::Top);
        } else if let Some(directory) = &panel.directory {
            let names: HashSet<&str> = directory.entries.iter().map(|e| e.name.as_str()).collect();
            panel.selected.retain(|name| names.contains(name.as_str()));
        }
        self.arrange(index, cx);
        if moved {
            let panel = &self.panels[index];
            let depth = panel
                .directory
                .as_ref()
                .map_or(0, |d| d.path.split('/').filter(|p| !p.is_empty()).count());
            panel.path_scroll.scroll_to_item(depth);
        }
    }

    /// List `path`; `travel` is `Some(true)` for Back and `Some(false)` for Forward.
    fn load(
        &mut self,
        index: usize,
        path: String,
        history: bool,
        travel: Option<bool>,
        cx: &mut Context<Self>,
    ) {
        let Some(service) = self.service.clone() else {
            return;
        };
        let panel = &mut self.panels[index];
        let Some(directory) = panel.directory.clone() else {
            return;
        };
        if panel.loading {
            return;
        }
        panel.epoch += 1;
        panel.loading = true;
        let epoch = panel.epoch;
        self.gesture_revision += 1;
        let side = Self::side(index, directory.remote);
        let token = directory.token.clone();
        let from = directory.path.clone();
        let task = cx.background_spawn(async move { service.list(side, &token, &path) });
        cx.spawn(async move |view, cx| {
            let result = task.await;
            let _ = view.update(cx, |view, cx| {
                if view.panels[index].epoch != epoch {
                    return;
                }
                view.panels[index].loading = false;
                match result {
                    Ok(directory) => {
                        view.set_directory(index, Some(directory), cx);
                        let panel = &mut view.panels[index];
                        match travel {
                            Some(true) => {
                                panel.back.pop();
                                panel.forward.push(from);
                            }
                            Some(false) => {
                                panel.forward.pop();
                                panel.back.push(from);
                            }
                            None if history => {
                                panel.back.push(from);
                                panel.forward.clear();
                                if panel.back.len() > 100 {
                                    panel.back.remove(0);
                                }
                            }
                            None => {}
                        }
                    }
                    Err(error) => view.error = Some(error),
                }
                view.flush_refresh(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn navigate(&mut self, index: usize, path: String, cx: &mut Context<Self>) {
        let same = self.panels[index]
            .directory
            .as_ref()
            .is_some_and(|d| d.path == path);
        if !same && !self.panel_busy(index) {
            self.load(index, path, true, None, cx);
        }
    }

    fn travel(&mut self, index: usize, back: bool, cx: &mut Context<Self>) {
        let panel = &self.panels[index];
        let stack = if back { &panel.back } else { &panel.forward };
        if let Some(path) = stack.last().cloned()
            && !self.panel_busy(index)
        {
            self.load(index, path, true, Some(back), cx);
        }
    }

    fn refresh(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(path) = self.panels[index]
            .directory
            .as_ref()
            .map(|d| d.path.clone())
        {
            self.load(index, path, false, None, cx);
        }
    }

    fn flush_refresh(&mut self, cx: &mut Context<Self>) {
        if self.visible
            && self.window_visible
            && self.refresh_pending
            && !self.busy
            && !self.connecting
            && self.panels.iter().all(|panel| !panel.loading)
        {
            self.refresh_pending = false;
            self.refresh(LEFT, cx);
            self.refresh(RIGHT, cx);
        }
    }

    /// Open the home folder (`None`) or a folder the user picked in the left panel.
    fn open_local(&mut self, pick: bool, cx: &mut Context<Self>) {
        let Some(service) = self.service.clone() else {
            return;
        };
        if self.connecting || self.panel_busy(LEFT) {
            return;
        }
        self.connecting = true;
        self.error = None;
        if self.modal.take().is_some() {
            self.opener = Some(self.panels[LEFT].identity.clone());
        }
        let panel = &mut self.panels[LEFT];
        panel.loading = true;
        panel.epoch += 1;
        let epoch = panel.epoch;
        let saved = self.saved_local.clone();
        let picked = pick.then(|| {
            cx.prompt_for_paths(PathPromptOptions {
                files: false,
                directories: true,
                multiple: false,
                prompt: Some(t("Select local folder").into()),
            })
        });
        cx.spawn(async move |view, cx| {
            let folder = match picked {
                Some(picked) => match picked.await {
                    Ok(Ok(Some(mut paths))) => paths.pop(),
                    _ => None,
                },
                None => std::env::var_os("HOME").map(PathBuf::from),
            };
            let result = match folder {
                Some(folder) => Some(
                    cx.background_spawn(async move {
                        if pick {
                            service.open_local(&folder)
                        } else {
                            saved
                                .as_deref()
                                .and_then(|path| service.open_local(path).ok())
                                .map_or_else(|| service.local_home(&folder), Ok)
                        }
                    })
                    .await,
                ),
                None => None,
            };
            let _ = view.update(cx, |view, cx| {
                view.connecting = false;
                if view.panels[LEFT].epoch == epoch {
                    view.panels[LEFT].loading = false;
                    match result {
                        Some(Ok(directory)) => {
                            view.left_remote = false;
                            view.set_directory(LEFT, Some(directory), cx);
                        }
                        Some(Err(error)) => view.error = Some(error),
                        None => {}
                    }
                }
                view.flush_refresh(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn connect(&mut self, index: usize, host: i64, cx: &mut Context<Self>) {
        let Some(service) = self.service.clone() else {
            return;
        };
        if self.connecting || self.panel_busy(index) {
            return;
        }
        self.connecting = true;
        self.error = None;
        if self.modal.take().is_some() {
            self.opener = Some(self.panels[index].identity.clone());
        }
        let panel = &mut self.panels[index];
        panel.loading = true;
        panel.epoch += 1;
        let epoch = panel.epoch;
        if index == LEFT {
            self.left_remote = true;
        }
        self.set_directory(index, None, cx);
        let side = Self::side(index, true);
        let cancel = Arc::new(AtomicBool::new(false));
        self.connect_cancel = Some((index, cancel.clone()));
        let task = cx.background_spawn(async move { service.connect(side, host, cancel) });
        cx.spawn(async move |view, cx| {
            let result = task.await;
            let _ = view.update(cx, |view, cx| {
                view.connecting = false;
                view.connect_cancel = None;
                if view.panels[index].epoch == epoch {
                    view.panels[index].loading = false;
                    match result {
                        Ok(directory) => view.set_directory(index, Some(directory), cx),
                        Err(error) => view.error = Some(error),
                    }
                }
                view.flush_refresh(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn disconnect(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(service) = self.service.clone() else {
            return;
        };
        let panel = &mut self.panels[index];
        if panel.disconnecting {
            return;
        }
        panel.disconnecting = true;
        panel.epoch += 1;
        panel.loading = false;
        if let Some((connecting, cancel)) = &self.connect_cancel
            && *connecting == index
        {
            cancel.store(true, Ordering::Release);
        }
        self.set_directory(index, None, cx);
        let side = Self::side(index, true);
        let task = cx.background_spawn(async move { service.disconnect(side) });
        cx.spawn(async move |view, cx| {
            let result = task.await;
            let _ = view.update(cx, |view, cx| {
                view.panels[index].disconnecting = false;
                if let Err(error) = result {
                    view.error = Some(error);
                }
                view.flush_refresh(cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn show_modal(&mut self, modal: Modal, window: &mut Window, cx: &mut Context<Self>) {
        if self.modal.is_none() {
            self.opener = window.focused(cx);
        }
        self.gesture_revision += 1;
        self.form_error = None;
        self.modal_serial += 1;
        match &modal {
            Modal::Hosts { search, .. } => search.focus_handle(cx).focus(window, cx),
            Modal::Name { input, .. } => {
                let focus = input.focus_handle(cx);
                focus.focus(window, cx);
                window.defer(cx, move |window, cx| {
                    focus.dispatch_action(&SelectAll, window, cx)
                });
            }
            _ => self.dialog_focus.focus(window, cx),
        }
        self.modal = Some(modal);
        cx.notify();
    }

    fn dismissed_preview(&mut self, cx: &mut Context<Self>) {
        if let Some(Modal::Transfer { preview, .. }) = self.modal.take()
            && !self.busy
        {
            self.discard(preview.id, cx);
        }
        self.form_error = None;
    }

    /// Close the dialog, dropping a staged transfer.
    fn close_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.dismissed_preview(cx);
        if let Some(opener) = self.opener.take() {
            opener.focus(window, cx);
        }
        cx.notify();
    }

    fn discard(&self, id: String, cx: &mut Context<Self>) {
        if let Some(service) = self.service.clone() {
            cx.background_spawn(async move { service.discard(&id) })
                .detach();
        }
    }

    fn choose_host(&mut self, panel: usize, window: &mut Window, cx: &mut Context<Self>) {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(t("Find a host…")));
        let events = cx.subscribe(&search, |_, _, event, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        self.show_modal(
            Modal::Hosts {
                panel,
                search,
                _events: events,
            },
            window,
            cx,
        );
    }

    /// Start a file action on a panel; `destination` overrides the other panel's folder.
    fn act(
        &mut self,
        index: usize,
        action: Action,
        names: Vec<String>,
        destination: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(directory) = self.panels[index].directory.clone() else {
            return;
        };
        if self.panel_busy(index) {
            return;
        }
        self.error = None;
        match action {
            Action::Transfer => {
                if self.connected() && self.panels[index].can_transfer(&names) {
                    self.prepare(index, names, destination, window, cx);
                }
            }
            Action::Delete => {
                if !names.is_empty() {
                    self.show_modal(
                        Modal::Delete {
                            panel: index,
                            directory,
                            names,
                        },
                        window,
                        cx,
                    );
                }
            }
            Action::Mkdir | Action::Rename => {
                if action == Action::Rename && names.len() != 1 {
                    return;
                }
                let value = if action == Action::Rename {
                    names[0].clone()
                } else {
                    String::new()
                };
                let input = cx.new(|cx| InputState::new(window, cx).default_value(value));
                let events = cx.subscribe_in(&input, window, |view, _, event, window, cx| {
                    if matches!(
                        event,
                        InputEvent::PressEnter {
                            secondary: false,
                            shift: false
                        }
                    ) {
                        view.submit(window, cx);
                    }
                });
                self.show_modal(
                    Modal::Name {
                        action,
                        panel: index,
                        directory,
                        names,
                        input,
                        _events: events,
                    },
                    window,
                    cx,
                );
            }
        }
    }

    /// Scan a transfer and ask the user to confirm it.
    fn prepare(
        &mut self,
        index: usize,
        names: Vec<String>,
        destination: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(service), Some(left), Some(right)) = (
            self.service.clone(),
            self.panels[LEFT].directory.clone(),
            self.panels[RIGHT].directory.clone(),
        ) else {
            return;
        };
        let (source, target) = if index == LEFT {
            (&left, &right)
        } else {
            (&right, &left)
        };
        let input = TransferInput {
            direction: if index == LEFT {
                Side::Local
            } else {
                Side::Remote
            },
            peer: left.remote,
            local_token: left.token.clone(),
            remote_token: right.token.clone(),
            source: source.path.clone(),
            destination: destination.unwrap_or_else(|| target.path.clone()),
            names,
        };
        self.stage(window, cx, move || service.preview(input));
    }

    fn stage(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        preview: impl FnOnce() -> Result<Preview, String> + Send + 'static,
    ) {
        if self.busy {
            return;
        }
        self.busy = true;
        let serial = self.modal_serial;
        let task = cx.background_spawn(async move { preview() });
        cx.spawn_in(window, async move |view, cx| {
            let result = task.await;
            let _ = view.update_in(cx, |view, window, cx| {
                view.busy = false;
                let current = view.visible
                    && view.window_visible
                    && view.modal_serial == serial
                    && view.modal.is_none();
                match result {
                    Ok(preview) if current => view.show_modal(
                        Modal::Transfer {
                            preview,
                            replace: false,
                        },
                        window,
                        cx,
                    ),
                    Ok(preview) => view.discard(preview.id, cx),
                    Err(error) if current => view.error = Some(error),
                    Err(_) => {}
                }
                view.flush_refresh(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Confirm the open dialog.
    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(service) = self.service.clone() else {
            return;
        };
        if self.busy {
            return;
        }
        type Write = Box<dyn FnOnce() -> Result<(), String> + Send>;
        let mut written = None;
        let mut staged = None;
        let write: Write = match &self.modal {
            Some(Modal::Transfer { preview, replace }) => {
                if preview.conflicts > 0 && !replace {
                    return;
                }
                let (id, replace) = (preview.id.clone(), *replace);
                staged = Some(id.clone());
                Box::new(move || service.enqueue(&id, replace))
            }
            Some(Modal::Name {
                action,
                panel,
                directory,
                names,
                input,
                ..
            }) => {
                let name = input.read(cx).value().to_string();
                if name.is_empty() {
                    return;
                }
                written = Some((*panel, directory.token.clone()));
                let side = Self::side(*panel, directory.remote);
                let (token, path) = (directory.token.clone(), directory.path.clone());
                if *action == Action::Rename {
                    let old = names[0].clone();
                    Box::new(move || service.rename(side, &token, &path, &old, &name))
                } else {
                    Box::new(move || service.mkdir(side, &token, &path, &name))
                }
            }
            Some(Modal::Delete {
                panel,
                directory,
                names,
            }) => {
                written = Some((*panel, directory.token.clone()));
                let side = Self::side(*panel, directory.remote);
                let (token, path) = (directory.token.clone(), directory.path.clone());
                let names = names.clone();
                Box::new(move || service.delete(side, &token, &path, &names))
            }
            _ => return,
        };
        self.busy = true;
        self.form_error = None;
        let serial = self.modal_serial;
        let task = cx.background_spawn(async move { write() });
        cx.spawn_in(window, async move |view, cx| {
            let result = task.await;
            let _ = view.update_in(cx, |view, window, cx| {
                view.busy = false;
                let open = view.modal.is_some() && view.modal_serial == serial;
                match result {
                    Ok(()) => {
                        if open {
                            view.modal = None;
                            if let Some(opener) = view.opener.take() {
                                opener.focus(window, cx);
                            }
                        }
                        if written.is_none() {
                            view.queue_open = true;
                            view.start_poll(cx);
                        }
                    }
                    Err(error) if open => view.form_error = Some(error),
                    Err(error) => {
                        if let Some(id) = staged {
                            view.discard(id, cx);
                        }
                        view.error = Some(error);
                    }
                }
                // Also after a failure: a recursive delete is not a transaction.
                if let Some((index, token)) = written
                    && view.panels[index]
                        .directory
                        .as_ref()
                        .is_some_and(|d| d.token == token)
                {
                    view.refresh(index, cx);
                }
                view.flush_refresh(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn retry(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(service) = self.service.clone() {
            self.stage(window, cx, move || service.retry(&id));
        }
    }

    /// Cancel one job, or clear every finished one with an empty ID.
    fn job(&mut self, id: String, cancel: bool, cx: &mut Context<Self>) {
        let Some(service) = self.service.clone() else {
            return;
        };
        let task = cx.background_spawn(async move {
            if cancel {
                service.cancel(&id)
            } else {
                service.clear(&id)
            }
        });
        cx.spawn(async move |view, cx| {
            let result = task.await;
            let _ = view.update(cx, |view, cx| {
                match result {
                    Err(error) => view.error = Some(error),
                    Ok(()) if !cancel => view.refresh_pending = true,
                    Ok(()) => {}
                }
                view.start_poll(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Follow the queue until nothing is running. `jobs` and `clear` do no I/O.
    fn start_poll(&mut self, cx: &mut Context<Self>) {
        if !self.visible || !self.window_visible {
            return;
        }
        self.poll = Some(cx.spawn(async move |view, cx| {
            while matches!(view.update(cx, Self::read_jobs), Ok(true)) {
                cx.background_executor()
                    .timer(Duration::from_millis(750))
                    .await;
            }
        }));
    }

    /// True while another read is needed.
    fn read_jobs(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(service) = self.service.clone() else {
            return false;
        };
        let jobs = match service.jobs() {
            Ok(jobs) => jobs,
            Err(error) => {
                self.error = Some(error);
                cx.notify();
                return false;
            }
        };
        let finished = |status: &str| matches!(status, "completed" | "failed" | "cancelled");
        if jobs
            .iter()
            .any(|job| finished(&job.status) && self.statuses.get(&job.id) != Some(&job.status))
        {
            self.refresh_pending = true;
        }
        self.statuses = jobs
            .iter()
            .map(|job| (job.id.clone(), job.status.clone()))
            .collect();
        for job in jobs.iter().filter(|job| job.status == "completed") {
            let _ = service.clear(&job.id);
        }
        let next: Vec<Progress> = jobs
            .into_iter()
            .filter(|job| job.status != "completed")
            .collect();
        let changed = next.len() != self.jobs.len()
            || next
                .iter()
                .zip(&self.jobs)
                .any(|(a, b)| a.id != b.id || a.status != b.status || a.bytes != b.bytes);
        let active = next.iter().any(|job| !finished(&job.status));
        self.jobs = next;
        self.flush_refresh(cx);
        if changed {
            cx.notify();
        }
        active || self.refresh_pending
    }

    fn toggle_filter(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let panel = &mut self.panels[index];
        panel.filtering = !panel.filtering;
        if panel.filtering {
            panel.query.focus_handle(cx).focus(window, cx);
        } else {
            panel
                .query
                .update(cx, |query, cx| query.set_value("", window, cx));
            panel.filter_toggle.focus(window, cx);
        }
        self.arrange(index, cx);
    }

    fn open_filter(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.modal.is_some() {
            return;
        }
        if !self.panels[index].filtering {
            self.toggle_filter(index, window, cx);
        } else {
            self.panels[index].query.focus_handle(cx).focus(window, cx);
        }
    }

    fn toggle_hidden(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.panels[index].directory.is_some() {
            self.panels[index].hidden ^= true;
            self.arrange(index, cx);
        }
    }

    fn sort_by(&mut self, index: usize, sort: Sort, cx: &mut Context<Self>) {
        let panel = &mut self.panels[index];
        if panel.sort == sort {
            panel.descending ^= true;
        } else {
            panel.sort = sort;
            panel.descending = false;
        }
        self.arrange(index, cx);
    }

    /// Apply a click or selection key on `name`.
    fn choose(&mut self, index: usize, name: &str, toggle: bool, range: bool) {
        let panel = &mut self.panels[index];
        let next = model::selection(
            &panel.names(),
            &panel.selected,
            name,
            panel.anchor.as_deref(),
            toggle,
            range,
        );
        panel.selected = next;
        panel.cursor = Some(name.to_owned());
        if !range {
            panel.anchor = Some(name.to_owned());
        }
    }

    /// Enter or double click: open a folder, or prepare a file transfer.
    fn open_entry(
        &mut self,
        index: usize,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let panel = &self.panels[index];
        let Some(directory) = panel.directory.clone() else {
            return;
        };
        let Some(entry) = directory.entries.iter().find(|entry| entry.name == name) else {
            return;
        };
        match entry.kind.as_str() {
            "folder" => self.navigate(index, model::join(&directory.path, name), cx),
            "file" => {
                let names = if panel.selected.contains(name) {
                    panel.items()
                } else {
                    vec![name.to_owned()]
                };
                self.act(index, Action::Transfer, names, None, window, cx);
            }
            _ => {}
        }
    }

    fn list_key(
        &mut self,
        index: usize,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.panel_busy(index) || self.modal.is_some() {
            return;
        }
        let key = event.keystroke.key.as_str();
        let modifiers = event.keystroke.modifiers;
        let command = modifiers.platform || modifiers.control;
        let panel = &self.panels[index];
        let cursor = panel.cursor.clone();
        if command && key == "a" {
            let names: HashSet<String> = panel.names().into_iter().map(str::to_owned).collect();
            self.panels[index].selected = names;
        } else if (!modifiers.modified() && key == "f2")
            || (modifiers.platform
                && !modifiers.alt
                && !modifiers.control
                && !modifiers.shift
                && matches!(key, "backspace" | "delete"))
        {
            let action = if key == "f2" {
                Action::Rename
            } else {
                Action::Delete
            };
            let items = panel.items();
            self.act(index, action, items, None, window, cx);
        } else if key == "enter" && !modifiers.modified() {
            let Some(name) = cursor else { return };
            self.open_entry(index, &name, window, cx);
        } else if key == "space" {
            let Some(name) = cursor else { return };
            self.choose(index, &name, true, false);
        } else {
            let names = panel.names();
            if names.is_empty() {
                return;
            }
            let at = cursor
                .as_ref()
                .and_then(|cursor| names.iter().position(|name| name == cursor));
            let next = match key {
                "up" => at.map_or(0, |at| at.saturating_sub(1)),
                "down" => at.map_or(0, |at| (at + 1).min(names.len() - 1)),
                "home" => 0,
                "end" => names.len() - 1,
                _ => return,
            };
            let name = names[next].to_owned();
            if panel.anchor.is_none() {
                self.panels[index].anchor = Some(cursor.unwrap_or_else(|| name.clone()));
            }
            self.choose(index, &name, command, modifiers.shift);
            self.panels[index]
                .scroll
                .scroll_to_item(next, ScrollStrategy::Nearest);
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// F6 moves the keyboard to the other panel without touching its selection.
    fn switch_panel(&mut self, from: usize, window: &mut Window, cx: &mut Context<Self>) {
        let other = &mut self.panels[1 - from];
        if other.rows.is_empty() || other.loading {
            if other.filtering {
                other.filter_toggle.focus(window, cx);
            } else {
                other.identity.focus(window, cx);
            }
        } else {
            let names = other.names();
            let previous = other
                .cursor
                .as_deref()
                .and_then(|cursor| names.iter().position(|name| *name == cursor));
            let row = previous
                .filter(|&row| other.selected.contains(names[row]))
                .or_else(|| {
                    names
                        .iter()
                        .rposition(|name| other.selected.contains(*name))
                })
                .or(previous)
                .unwrap_or(0);
            other.cursor = Some(names[row].to_owned());
            other.scroll.scroll_to_item(row, ScrollStrategy::Nearest);
            other.list.focus(window, cx);
        }
        cx.notify();
    }

    /// Open the context menu; `name` is the row under the pointer, `blank` the empty area.
    fn open_menu(
        &mut self,
        index: usize,
        position: Point<Pixels>,
        name: Option<&str>,
        blank: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.panel_busy(index) || self.panels[index].directory.is_none() {
            return;
        }
        let panel = &mut self.panels[index];
        if let Some(name) = name {
            if !panel.selected.contains(name) {
                panel.selected = HashSet::from([name.to_owned()]);
                panel.anchor = Some(name.to_owned());
            }
            panel.cursor = Some(name.to_owned());
        } else if blank {
            panel.selected.clear();
            panel.anchor = None;
            panel.cursor = None;
        }
        let epoch = panel.epoch;
        let names = panel.items();
        panel.list.focus(window, cx);
        #[cfg(target_os = "macos")]
        let Some(native_view) = crate::notes::native_menu::view(window) else {
            return;
        };
        let revision = self.gesture_revision;
        let mut commands = Vec::new();
        let mut items = Vec::new();
        let mut add = |label, enabled, command, separate| {
            use crate::notes::native_menu::Item;
            if separate {
                items.push(Item::Separator);
            }
            items.push(Item::Action(
                SharedString::from(label),
                enabled,
                commands.len(),
            ));
            commands.push(command);
        };
        add(
            self.transfer_label(index),
            self.connected() && self.panels[index].can_transfer(&names),
            MenuCommand::Act(Action::Transfer),
            false,
        );
        add(t("New folder"), true, MenuCommand::Act(Action::Mkdir), true);
        add(
            t("Rename"),
            names.len() == 1,
            MenuCommand::Act(Action::Rename),
            false,
        );
        add(
            t("Delete"),
            !names.is_empty(),
            MenuCommand::Act(Action::Delete),
            false,
        );
        if self.is_remote(index) {
            add(t("Disconnect"), true, MenuCommand::Disconnect, true);
        }
        add(t("Refresh"), true, MenuCommand::Refresh, true);

        cx.spawn_in(window, async move |view, cx| {
            #[cfg(target_os = "macos")]
            let selected_item = crate::notes::native_menu::popup(&native_view, position, &items);
            #[cfg(target_os = "linux")]
            let selected_item = crate::notes::native_menu::popup(cx, position, &items).await;
            if let Some(choice) = selected_item {
                let _ = view.update_in(cx, |view, window, cx| {
                    if !view.visible
                        || view.modal.is_some()
                        || view.panel_busy(index)
                        || view.panels[index].epoch != epoch
                        || view.gesture_revision != revision
                    {
                        return;
                    }
                    match commands[choice] {
                        MenuCommand::Act(action) => {
                            view.act(index, action, names, None, window, cx)
                        }
                        MenuCommand::Disconnect => view.disconnect(index, cx),
                        MenuCommand::Refresh => view.refresh(index, cx),
                    }
                });
            }
        })
        .detach();
        cx.notify();
    }
}

impl Render for SftpView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.visible && self.window_visible && !self.initialized {
            self.initialized = true;
            if !self.left_remote {
                cx.defer_in(window, |view, _, cx| view.open_local(false, cx));
            }
        }
        if self.visible
            && self.window_visible
            && self.modal.is_none()
            && let Some(opener) = self.opener.take()
        {
            opener.focus(window, cx);
        }
        let theme = Prefs::get(cx).theme;
        self.render_workspace(theme, window, cx)
    }
}
