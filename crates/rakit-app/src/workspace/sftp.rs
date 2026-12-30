//! The SFTP tab of the SSH workspace: two file panels and a transfer queue,
//! ported from RaKit src/features/ssh/{SftpPane,FilePanel}.tsx.
//!
//! The view lives as long as the workspace, also while the page is closed.
//! Every blocking `rakit_ssh` call runs on the background executor; a panel's
//! `epoch` discards results that arrive after the user moved on.

mod actions;
mod connection;
mod directory;
mod menu;
mod model;
mod navigation;
mod panel;
mod parts;
#[cfg(test)]
mod tests;
mod transfers;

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
