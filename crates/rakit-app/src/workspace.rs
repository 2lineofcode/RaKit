//! Terminal workspace, window commands and coordination between views.

mod docker;
mod external;
mod floating;
mod inbox;
mod lifecycle;
mod navigation;
mod notifications;
mod palette;
mod panels;
mod panes;
mod persistence;
pub(crate) mod projects;
mod render;
mod send;
mod sftp;
mod shortcuts;
mod ssh;
pub(crate) mod state;
mod sync_scroll;
mod tab_actions;
mod tab_card;
mod tabs;
mod tunnels;
mod updates;
mod zen;

#[cfg(test)]
mod recent_tests;
#[cfg(test)]
mod test_support;

use navigation::Page;
pub use shortcuts::bindings;
pub(crate) use shortcuts::{TERMINAL_CONTEXT, unbindings};
pub(crate) use ssh::endpoint as ssh_endpoint;
use tabs::TITLE_HEIGHT;

use crate::ui;
use crate::{
    explorer::Explorer,
    git::GitPanel,
    pane::{BlockCommand, COMPOSER_INPUT_KEYS, ComposerCompletion, ComposerHistorySearch, Pane},
    prefs::{self, Prefs},
    settings::{self, SettingsPanel},
    store::LayoutStore,
};
use gpui::{prelude::*, *};
use gpui_kit::component::input::Escape;
use rakit_core::i18n::{t, tf};
use rakit_core::{
    DataDir,
    keybindings::{self, Scope},
    layout,
};
use rakit_terminal::{Size, Terminal, Worker};
use std::{
    cell::RefCell,
    collections::{BTreeMap, HashMap},
    path::PathBuf,
    rc::Rc,
    time::{Duration, Instant},
};

const MAX_PANES: usize = 16;
const MAX_PER_TAB: usize = 4;
const FIRST_SIZE: Size = Size {
    cols: 100,
    rows: 36,
};

actions!(
    terminal_workspace,
    [
        NewTab,
        ReopenTab,
        ClosePane,
        CloseTab,
        NextTab,
        PreviousTab,
        SplitRight,
        SplitDown,
        NextPane,
        PreviousPane,
        FocusLeft,
        FocusRight,
        FocusUp,
        FocusDown,
        FocusComposer,
        ToggleExplorer,
        ToggleGit,
        OpenSsh,
        OpenNotes,
        OpenDatabase,
        FindTerminal,
        Maximize,
        FontIncrease,
        FontDecrease,
        ClearTerminal,
        OpenPalette,
        OpenSavedCommands,
        OpenFiles,
        ShowFiles,
        GlobalSearch,
        HiddenFiles,
        TogglePreview,
        OpenSettings,
        OpenAiSettings,
        OpenNetwork,
        OpenSystemMonitor,
        OpenAgentInbox,
        OpenDocker,
        StickyAll,
        SaveCommand,
        OpenWorkspaceMenu,
        SyncScroll,
        ToggleZen,
        ToggleFloating,
    ]
);

#[derive(Clone, PartialEq, Action)]
#[action(namespace = terminal_workspace, no_json)]
pub struct SelectTab(pub usize);

#[derive(Clone, PartialEq, Action)]
#[action(namespace = terminal_workspace, no_json)]
pub struct Blocks(pub BlockCommand);

/// From a block's menu: keep its command as a saved command.
#[derive(Clone, PartialEq, Action)]
#[action(namespace = terminal_workspace, no_json)]
pub struct SaveBlockCommand(pub String);

#[derive(Clone, PartialEq, Action)]
#[action(namespace = terminal_workspace, no_json)]
pub struct SaveRunbook(pub Vec<String>);

/// From a path's menu: show the file in the preview.
#[derive(Clone, PartialEq, Action)]
#[action(namespace = terminal_workspace, no_json)]
pub struct PreviewPath(pub String);

#[derive(Clone, Copy, PartialEq)]
enum Axis {
    Horizontal,
    Vertical,
}

#[derive(Clone, PartialEq)]
enum Layout {
    Pane(EntityId),
    /// Axis, persisted node id, first child's share, children.
    Split(Axis, u32, f32, Box<Layout>, Box<Layout>),
}

impl Layout {
    fn ids(&self, into: &mut Vec<EntityId>) {
        match self {
            Self::Pane(id) => into.push(*id),
            Self::Split(.., first, second) => {
                first.ids(into);
                second.ids(into);
            }
        }
    }

    fn panes(&self) -> Vec<EntityId> {
        let mut ids = Vec::new();
        self.ids(&mut ids);
        ids
    }

    fn place(
        &mut self,
        target: EntityId,
        id: EntityId,
        before: bool,
        axis: Axis,
        node: u32,
    ) -> bool {
        match self {
            Self::Pane(current) if *current == target => {
                *self = Self::Split(
                    axis,
                    node,
                    0.5,
                    Box::new(Self::Pane(if before { id } else { target })),
                    Box::new(Self::Pane(if before { target } else { id })),
                );
                true
            }
            Self::Pane(_) => false,
            Self::Split(.., first, second) => {
                first.place(target, id, before, axis, node)
                    || second.place(target, id, before, axis, node)
            }
        }
    }

    fn remove(&self, ids: &[EntityId]) -> Option<Self> {
        match self {
            Self::Pane(id) => (!ids.contains(id)).then_some(Self::Pane(*id)),
            Self::Split(axis, node, ratio, first, second) => {
                match (first.remove(ids), second.remove(ids)) {
                    (Some(first), Some(second)) => Some(Self::Split(
                        *axis,
                        *node,
                        *ratio,
                        Box::new(first),
                        Box::new(second),
                    )),
                    (first, second) => first.or(second),
                }
            }
        }
    }
}

struct Tab {
    id: u32,
    name: Option<String>,
    pinned: bool,
    color: Option<String>,
    layout: Layout,
    active: EntityId,
    maximized: bool,
}

struct View {
    agent_session: Option<(&'static str, Option<rakit_terminal::AgentStatus>)>,
    id: u32,
    pane: Entity<Pane>,
    preview: Entity<crate::preview::PreviewGroup>,
    _preview: [Subscription; 2],
    ssh: Option<rakit_core::ssh::Host>,
    /// Runs one program, such as a container shell, instead of a login shell.
    program: bool,
    /// The server folder to return to if a reconnect fails once.
    resume: Option<PathBuf>,
    /// The keyboard focus of the pane's move handle.
    handle: FocusHandle,
    _focus: Subscription,
    _output: Task<()>,
    _reconnect: Subscription,
    _cwd: Subscription,
}

#[derive(Default)]
pub struct Sessions {
    active: HashMap<EntityId, Worker>,
    retired: Vec<(EntityId, Task<()>)>,
    shutting_down: bool,
    store: Option<LayoutStore>,
}

impl Sessions {
    pub fn with_store(store: Option<LayoutStore>) -> Self {
        Self {
            store,
            ..Self::default()
        }
    }

    pub fn shutdown(&mut self, cx: &mut App) -> Task<()> {
        self.shutting_down = true;
        let active = std::mem::take(&mut self.active);
        let retired = std::mem::take(&mut self.retired);
        for worker in active.values() {
            worker.stop();
        }
        let store = self.store.take();
        cx.background_spawn(async move {
            if let Some(store) = store {
                store.finish();
            }
            for (_, worker) in active {
                worker.join();
            }
            for (_, task) in retired {
                task.await;
            }
        })
    }
}

#[cfg(target_os = "linux")]
fn key_is_repeating() -> bool {
    false
}

/// GPUI actions do not say whether the key is auto-repeating; AppKit's current
/// event does. Only key events may be asked.
#[cfg(target_os = "macos")]
fn key_is_repeating() -> bool {
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSApplication, NSEventType};

    MainThreadMarker::new()
        .and_then(|main| NSApplication::sharedApplication(main).currentEvent())
        .is_some_and(|event| event.r#type() == NSEventType::KeyDown && event.isARepeat())
}

pub struct Workspace {
    #[cfg(target_os = "linux")]
    held_shortcut: Option<String>,
    tabs: Vec<Tab>,
    recently_closed: Vec<projects::Project>,
    active_tab: usize,
    views: HashMap<EntityId, View>,
    sessions: Rc<RefCell<Sessions>>,
    closing: bool,
    layout_write_enabled: bool,
    error: Option<&'static str>,
    explorer: Entity<Explorer>,
    explorer_visible: bool,
    zen: Option<zen::Zen>,
    floating: floating::Floating,
    /// The floating shell while its window is being made.
    pending_floating: Option<EntityId>,
    main_window: Option<AnyWindowHandle>,
    explorer_slot: crate::motion::Reveal,
    /// The tab opened last, and where one was just closed, for their motion.
    born_tab: Option<(u32, std::time::Instant)>,
    closed_tab: Option<(usize, usize, std::time::Instant)>,
    _explorer: Subscription,
    /// Present only while visible; dropping it cancels Git work.
    git: Option<Entity<GitPanel>>,
    /// Unsent review comments outlive the Git dialog.
    git_review: crate::git::SharedReview,
    /// Created on first use and kept, so its transfers and tunnels keep running.
    ssh: Option<Entity<ssh::Vault>>,
    page: Page,
    /// Created on first use and then kept, so drafts and undo survive closing it.
    notes: Option<(Entity<crate::notes::NotesView>, Subscription)>,
    database: Option<Entity<crate::database::DatabaseView>>,
    data_dir: DataDir,
    ssh_focus: FocusHandle,
    next_id: u32,
    saved: String,
    ui_state: state::State,
    /// The tab context menu or the app menu.
    menu: Option<tabs::Menu>,
    pane_drag: Option<panes::PaneDrag>,
    /// The divider being dragged: split node and its share before the drag.
    divider: Option<(panes::DividerId, f32)>,
    file_drag: bool,
    file_zone: Option<(state::Anchor, Option<state::Side>)>,
    tab_scroll: ScrollHandle,
    /// Width of the expanded vertical tab rail.
    rail_width: f32,
    /// The last collapse or expand of the rail, so it can be animated.
    rail_turn: Option<(usize, std::time::Instant)>,
    tab_focus: FocusHandle,
    tab_drag: Option<u32>,
    tab_autoscroll: Option<Task<()>>,
    /// Active tab and tab count last scrolled into view.
    revealed: (usize, usize),
    _activation: Subscription,
    _visibility: Subscription,
    rename: Option<tabs::Rename>,
    external_sessions: Vec<rakit_terminal::agent::external::Session>,
    external: external::Tracking,
    palette: Option<(Entity<crate::palette::Palette>, Subscription)>,
    update_check: Option<tokio::task::AbortHandle>,
    manual_update: bool,
    settings: Option<(Entity<SettingsPanel>, Subscription)>,
    network: (
        Entity<crate::network::NetworkTools>,
        Subscription,
        Subscription,
    ),
    monitor: Option<(Entity<crate::system_monitor::Monitor>, Subscription)>,
    /// Created on first use and kept, so its tab and context survive closing it.
    docker: Option<(Entity<crate::docker::DockerView>, [Subscription; 2])>,
    _appearance: Subscription,
}

impl Workspace {
    pub fn new(
        sessions: Rc<RefCell<Sessions>>,
        data: DataDir,
        (restored, restored_hosts): (Option<layout::Workspace>, Vec<rakit_core::ssh::Host>),
        ui_state: state::State,
        notice: Option<&'static str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let data_dir = data.clone();
        prefs::apply_appearance(window, cx);
        let appearance = cx.observe_window_appearance(window, |workspace, window, cx| {
            prefs::apply_appearance(window, cx);
            for view in workspace.views.values() {
                view.pane.read(cx).configure(cx);
            }
            cx.refresh_windows();
        });
        let explorer = cx.new(|cx| {
            let mut explorer = Explorer::new(window, cx);
            explorer.restore_tree(ui_state.explorer_tree.clone());
            explorer
        });
        let inserted = cx.subscribe_in(&explorer, window, |this, _, event, window, cx| {
            let path = match event {
                crate::explorer::Event::Insert(path, remote) => (path, remote),
                crate::explorer::Event::Cd(path) => {
                    return this.change_directory(path.clone(), window, cx);
                }
                crate::explorer::Event::NewTab(path) => {
                    let Some(view) = this
                        .tabs
                        .get(this.active_tab)
                        .and_then(|tab| this.views.get(&tab.active))
                    else {
                        return;
                    };
                    let ssh = view.ssh.clone();
                    if view.pane.read(cx).in_ssh() {
                        if let Some(host) = ssh {
                            let cwd = Some(PathBuf::from(path));
                            this.open_saved_ssh_at(host, cwd, window, cx);
                        }
                    } else {
                        this.open_tab_at(PathBuf::from(path), window, cx);
                    }
                    return;
                }
                crate::explorer::Event::Close => return this.toggle_explorer(window, cx),
                crate::explorer::Event::Timeline => return this.show_timeline(window, cx),
            };
            if let Some(tab) = this.tabs.get(this.active_tab) {
                this.views[&tab.active].pane.update(cx, |pane, cx| {
                    // A newer prompt or a running command still takes the path.
                    if (path.1.is_none() && !pane.in_ssh())
                        || path.1.as_ref().is_some_and(|remote| {
                            pane.remote_tools()
                                .is_some_and(|now| now.same_connection(remote))
                        })
                    {
                        pane.insert_command(path.0, window, cx);
                    }
                });
            }
        });
        // Closing the last tab hides the app; coming back opens a new one.
        let activation = cx.observe_window_activation(window, |this, window, cx| {
            this.network.0.update(cx, |tools, cx| {
                tools.set_visible(this.page == Page::Network, window, cx);
            });
            this.sync_docker(window, cx);
            if window.is_window_active() && this.tabs.is_empty() {
                this.new_tab(window, cx);
            }
        });
        // Tools pause while nothing of the window is on screen, not when it loses focus.
        let this = cx.entity().downgrade();
        let visibility = window.observe_window_visibility(move |_, window, cx| {
            let _ = this.update(cx, |this, cx| {
                this.network.0.update(cx, |tools, cx| {
                    tools.set_visible(this.page == Page::Network, window, cx);
                });
                this.sync_docker(window, cx);
            });
        });
        crate::recent::load(&data_dir, cx);
        let network = cx.new(|cx| crate::network::NetworkTools::new(data, cx));
        let network_events = cx.subscribe_in(
            &network,
            window,
            |this, _, _: &crate::network::Close, window, cx| {
                this.close_page(Page::Network, window, cx);
            },
        );
        let network_ssh = cx.subscribe_in(
            &network,
            window,
            |this, _, event: &crate::network::ConnectSsh, window, cx| {
                this.close_page(Page::Network, window, cx);
                this.offer_ssh_host(event.0.clone(), window, cx);
            },
        );
        let mut workspace = Self {
            #[cfg(target_os = "linux")]
            held_shortcut: None,
            tabs: Vec::new(),
            recently_closed: Vec::new(),
            active_tab: 0,
            views: HashMap::new(),
            sessions,
            closing: false,
            layout_write_enabled: true,
            error: None,
            explorer,
            _explorer: inserted,
            explorer_visible: ui_state.explorer,
            zen: None,
            floating: Default::default(),
            pending_floating: None,
            main_window: Some(window.window_handle()),
            explorer_slot: Default::default(),
            born_tab: None,
            closed_tab: None,
            git: None,
            git_review: Default::default(),
            ssh: None,
            page: Page::Terminal,
            notes: None,
            database: None,
            data_dir,
            ssh_focus: cx.focus_handle(),
            next_id: 1,
            saved: String::new(),
            ui_state,
            menu: None,
            pane_drag: None,
            divider: None,
            file_drag: false,
            file_zone: None,
            tab_scroll: ScrollHandle::new(),
            rail_width: tabs::RAIL_WIDTH,
            rail_turn: None,
            tab_focus: cx.focus_handle(),
            tab_drag: None,
            tab_autoscroll: None,
            revealed: (0, 0),
            _activation: activation,
            _visibility: visibility,
            rename: None,
            external_sessions: Vec::new(),
            external: Default::default(),
            palette: None,
            update_check: None,
            manual_update: false,
            settings: None,
            network: (network, network_events, network_ssh),
            monitor: None,
            docker: None,
            _appearance: appearance,
        };
        if let Some(restored) = restored {
            workspace.restore(restored, restored_hosts, window, cx);
        }
        if workspace.tabs.is_empty() {
            workspace.new_tab(window, cx);
        }
        if let Some(width) = workspace.ui_state.explorer_width {
            workspace
                .explorer
                .update(cx, |explorer, _| explorer.restore_width(width));
        }
        if let Some(width) = workspace.ui_state.tab_rail_width {
            workspace.rail_width = tabs::rail_width(width);
        }
        workspace.network.0.update(cx, |tools, cx| {
            tools.show_tab(workspace.ui_state.network_tab, window, cx);
        });
        match workspace.ui_state.page {
            state::Page::Terminal => {}
            state::Page::Notes => workspace.open_notes(window, cx),
            state::Page::Database => workspace.open_database(window, cx),
            state::Page::Network => workspace.open_network(window, cx),
            state::Page::Ssh => workspace.open_ssh(window, cx),
            state::Page::Monitor => workspace.open_monitor(window, cx),
        }
        if workspace.ui_state.git.as_ref().is_some_and(|git| git.open)
            && workspace.ui_state.page == state::Page::Terminal
        {
            workspace.toggle_git(window, cx);
        }
        if workspace
            .ui_state
            .settings
            .as_ref()
            .is_some_and(|settings| settings.open)
        {
            workspace.open_settings(window, cx);
        }
        cx.observe(&workspace.network.0, |workspace, _, cx| {
            workspace.persist_ui(cx)
        })
        .detach();
        cx.observe(&workspace.explorer, |workspace, _, cx| {
            workspace.persist_ui(cx)
        })
        .detach();
        cx.observe_global_in::<Prefs>(window, Self::sync_external)
            .detach();
        cx.on_app_quit(|ws, _| ws.external.stop()).detach();
        workspace.sync_external(window, cx);
        workspace.error = workspace.error.or(notice);
        cx.on_release(|workspace, _| {
            if let Some(check) = workspace.update_check.take() {
                check.abort();
            }
        })
        .detach();
        if !cfg!(debug_assertions) && !workspace.data_dir.is_isolated() {
            workspace.check_updates(false, window, cx);
        }
        workspace
    }

    fn id(&mut self) -> u32 {
        self.next_id += 1;
        self.next_id - 1
    }

    fn current_cwd(&self, cx: &App) -> Option<PathBuf> {
        let tab = self.tabs.get(self.active_tab)?;
        self.views
            .get(&tab.active)?
            .pane
            .read(cx)
            .shell_context()
            .cwd
            .map(PathBuf::from)
    }

    /// As in RaKit: nothing happens for a held key or while a dialog is open.
    fn ignores_shortcut(&self, cx: &App) -> bool {
        key_is_repeating() || self.dialog_open(cx)
    }

    fn dialog_open(&self, cx: &App) -> bool {
        self.settings.is_some()
            || self.palette.is_some()
            || self.git.is_some()
            || self.rename.is_some()
            || (matches!(self.page, Page::Ssh(_))
                && self
                    .ssh
                    .as_ref()
                    .is_some_and(|ssh| ssh.read(cx).dialog_open(cx)))
            || (self.page == Page::Monitor
                && self
                    .monitor
                    .as_ref()
                    .is_some_and(|(monitor, _)| monitor.read(cx).dialog_open()))
            || (self.page == Page::Network && self.network.0.read(cx).dialog_open(cx))
            || (self.page == Page::Database
                && self
                    .database
                    .as_ref()
                    .is_some_and(|database| database.read(cx).dialog_open()))
            || (self.page == Page::Notes
                && self
                    .notes
                    .as_ref()
                    .is_some_and(|(notes, _)| notes.read(cx).dialog_open()))
    }

    fn focus(&self, id: EntityId, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_explorer(window, cx);
        // Closing an overlay above the SSH page gives the keyboard back to it.
        if self.page == Page::Ssh(self.ssh_anchor()) {
            self.ssh_focus.focus(window, cx);
        } else if let Some(view) = self.views.get(&id) {
            let preview = view.preview.read(cx);
            let focus = preview
                .covers_terminal(cx)
                .then(|| preview.input_focus(cx))
                .flatten()
                .unwrap_or_else(|| view.pane.read(cx).input_focus(cx));
            focus.focus(window, cx);
        }
        cx.notify();
    }

    fn focus_active(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(tab) = self.tabs.get(self.active_tab) {
            self.focus(tab.active, window, cx);
        }
    }

    fn change_directory(&mut self, path: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(view) = self
            .tabs
            .get(self.active_tab)
            .and_then(|tab| self.views.get(&tab.active))
        else {
            return;
        };
        view.pane
            .clone()
            .update(cx, |pane, cx| pane.change_directory(&path, window, cx));
    }
}

/// Whether a floating terminal is open, for code that would hide the app.
#[cfg(target_os = "macos")]
pub fn floating_is_open(cx: &mut App) -> bool {
    floating::is_open(cx)
}

#[cfg(test)]
mod corner_tests {
    use super::test_support;

    #[gpui::test]
    fn terminal_corner_hints_are_read_only(cx: &mut gpui::TestAppContext) {
        let (harness, view, cx) = test_support::open(cx);
        test_support::idle(&view, cx);
        let hints = [
            cx.debug_bounds("terminal-hint-Split Right").unwrap(),
            cx.debug_bounds("terminal-hint-Split Down").unwrap(),
            cx.debug_bounds("terminal-hint-Toggle Explorer").unwrap(),
            cx.debug_bounds("terminal-hint-Ask AI").unwrap(),
            cx.debug_bounds("terminal-hint-Quake mode").unwrap(),
            cx.debug_bounds("terminal-hint-Command Palette").unwrap(),
        ];
        let greeting = cx.debug_bounds("terminal-greeting").unwrap();
        let joke = cx.debug_bounds("terminal-joke").unwrap();
        assert_eq!(joke.left(), greeting.left());
        assert!(joke.top() > greeting.bottom());
        assert!(joke.right() <= hints[0].left());
        let dismiss = cx.debug_bounds("terminal-dismiss").unwrap();
        assert!(greeting.right() <= hints[0].left());
        assert!(dismiss.top() >= hints[5].bottom());
        assert!(dismiss.right() > greeting.right());
        for (index, pair) in hints.windows(2).enumerate() {
            assert!(pair[0].bottom() <= pair[1].top());
            assert_eq!(pair[0].bottom() < pair[1].top(), index == 1 || index == 3);
        }
        for hint in hints {
            cx.simulate_click(hint.center(), Default::default());
            cx.run_until_parked();
            view.read_with(cx, |ws, _| {
                assert_eq!(ws.active_panes().len(), 1);
                assert!(ws.settings.is_none());
            });
            assert!(cx.debug_bounds("palette-dialog").is_none());
        }
        cx.update(|window, cx| {
            cx.global_mut::<crate::prefs::Prefs>()
                .settings
                .show_terminal_shortcuts = false;
            window.refresh();
        });
        cx.run_until_parked();
        assert!(cx.debug_bounds("terminal-hint-Split Right").is_none());
        assert!(cx.debug_bounds("terminal-greeting").is_none());
        assert!(cx.debug_bounds("terminal-joke").is_none());
        assert!(cx.debug_bounds("terminal-dismiss").is_none());
        harness.close(cx);
    }
}
