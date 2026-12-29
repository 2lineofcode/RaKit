mod dashboard;
mod docker;
mod floating;
mod palette;
mod panes;
pub(crate) mod projects;
mod send;
mod sftp;
mod ssh;
pub(crate) mod state;
mod sync_scroll;
mod tab_card;
mod tabs;
mod zen;
use tabs::TITLE_HEIGHT;
#[cfg(test)]
mod recent_tests;
#[cfg(test)]
mod test_support;
mod tunnels;

pub(crate) use ssh::endpoint as ssh_endpoint;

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
        OpenAgentDashboard,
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

/// Tell the user about a long command that finished while RaKit was in the background.
fn notify_finished(duration: Duration, exit: u8, cx: &App) {
    let settings = &Prefs::get(cx).settings;
    if let Some(title) = finished_title(
        settings.notify_long_commands,
        settings.long_command_seconds,
        duration,
        exit,
    ) {
        notify("long-command", t(title), cx);
    }
}

/// The command text is left out: it may hold secrets.
fn finished_title(
    enabled: bool,
    threshold: u64,
    duration: Duration,
    exit: u8,
) -> Option<&'static str> {
    (enabled && duration >= Duration::from_secs(threshold)).then_some(if exit == 0 {
        "Command completed"
    } else {
        "Command failed"
    })
}

fn notify(tag: &'static str, title: &'static str, cx: &App) {
    cx.show_system_notification(SystemNotification {
        tag: tag.into(),
        title: title.into(),
        body: "RaKit Terminal".into(),
        actions: Vec::new(),
    });
}

/// Announce what an agent asked for since the last look, at most once a second each.
fn notify_agent(
    seen: &mut AgentSeen,
    shell: &rakit_terminal::ShellContext,
    agent: Option<&str>,
    hidden_tab: bool,
    window: &mut Window,
    cx: &mut App,
) {
    let counts = [shell.agent.blocked, shell.agent.done, shell.agent.failed];
    let tags = ["agent-blocked", "agent-done", "agent-failed"];
    for (index, tag) in tags.into_iter().enumerate() {
        let previous = std::mem::replace(&mut seen.counts[index], counts[index]);
        if counts[index] <= previous || !Prefs::get(cx).settings.notify_codex {
            continue;
        }
        if seen.at[index].is_some_and(|at| at.elapsed() < Duration::from_secs(1)) {
            continue;
        }
        seen.at[index] = Some(Instant::now());
        let title = agent_title(agent, index);
        if hidden_tab && window.is_window_active() {
            ui::Toast::info(title).show(window, cx);
        }
        if !window.is_window_active() {
            notify(tag, title, cx);
        }
    }
}

/// The notification for a waiting (0), finished (1) or failed (2) agent.
fn agent_title(agent: Option<&str>, kind: usize) -> &'static str {
    match (agent, kind) {
        (Some("Claude Code"), 0) => t("Claude Code needs your input"),
        (Some("Claude Code"), 1) => t("Claude Code finished"),
        (Some("Claude Code"), _) => t("Claude Code stopped with an error"),
        (Some("Codex"), 0) => t("Codex approval needed"),
        (Some("Codex"), 1) => t("Codex turn completed"),
        (_, 0) => t("Agent needs your input"),
        (_, 1) => t("Agent finished"),
        _ => t("Agent stopped with an error"),
    }
}

#[derive(Default)]
struct AgentSeen {
    counts: [u64; 3],
    at_prompt: [u64; 3],
    at: [Option<Instant>; 3],
}

pub(crate) fn composer_shortcut(action: &str) -> Option<Box<dyn Action>> {
    match action {
        "terminal:history" => Some(Box::new(ComposerHistorySearch)),
        "terminal:completions" => Some(Box::new(ComposerCompletion)),
        _ => None,
    }
}

pub(crate) const TERMINAL_CONTEXT: &str = "TerminalWorkspace";

/// Key bindings for the ported actions, from the RaKit catalog plus user overrides.
pub fn bindings(map: &BTreeMap<String, Vec<String>>, cx: &App) -> Vec<KeyBinding> {
    shortcut_bindings(map, false, cx)
}

pub(crate) fn unbindings(map: &BTreeMap<String, Vec<String>>, cx: &App) -> Vec<KeyBinding> {
    shortcut_bindings(map, true, cx)
}

fn shortcut_bindings(
    map: &BTreeMap<String, Vec<String>>,
    remove: bool,
    cx: &App,
) -> Vec<KeyBinding> {
    let mut bindings = Vec::new();
    for (action, chords) in map {
        let context = match keybindings::scope(action) {
            Scope::Workspace | Scope::Palette => None,
            Scope::Terminal
                if matches!(action.as_str(), "terminal:history" | "terminal:completions") =>
            {
                Some(COMPOSER_INPUT_KEYS)
            }
            Scope::Terminal => Some(TERMINAL_CONTEXT),
            Scope::Notes => Some(crate::notes::CONTEXT),
            Scope::Database => Some(crate::database::CONTEXT),
            Scope::Monitor => Some(crate::system_monitor::CONTEXT),
            Scope::Docker => Some(crate::docker::CONTEXT),
        };
        for chord in chords {
            // History search reserves Option+S for its outcome filter.
            let context = if action == "workspace:system-monitor" && chord == "alt-s" {
                Some("!HistorySearch")
            } else {
                context
            }
            .map(|context| {
                Rc::new(KeyBindingContextPredicate::parse(context).expect("shortcut context"))
            });
            let mut bind = |action: Box<dyn Action>| {
                let action = if remove {
                    Box::new(Unbind(action.name().into()))
                } else {
                    action
                };
                bindings.extend(KeyBinding::load(
                    chord,
                    action,
                    context.clone(),
                    false,
                    None,
                    cx,
                ));
            };
            macro_rules! bind {
                ($action:expr) => {
                    bind(Box::new($action))
                };
            }
            match action.as_str() {
                "workspace:menu" => bind!(OpenWorkspaceMenu),
                "workspace:ssh" => bind!(OpenSsh),
                "workspace:notes" => bind!(OpenNotes),
                "workspace:database" => bind!(OpenDatabase),
                "database:add-connection" => {
                    bind!(crate::database::AddConnection)
                }
                "database:format-sql" => {
                    bind!(crate::database::FormatSql)
                }
                "database:refresh-all" => {
                    bind!(crate::database::RefreshAll)
                }
                "notes:sidebar" => bind!(crate::notes::ToggleSidebar),
                "monitor:sidebar" => bind!(crate::system_monitor::ToggleSidebar),
                "docker:sidebar" => bind!(crate::docker::ToggleSidebar),
                "database:sidebar" => bind!(crate::database::ToggleSidebar),
                "monitor:find" => bind!(crate::system_monitor::FindProcesses),
                "database:find" => bind!(crate::database::FilterObjects),
                "notes:new" => bind!(crate::notes::NewNote),
                "notes:preview" => bind!(crate::notes::ToggleReading),
                "notes:search" => bind!(crate::notes::SearchNotes),
                "notes:save" => bind!(crate::notes::SaveNotes),
                "workspace:palette" => bind!(OpenPalette),
                "workspace:palette-saved" => bind!(OpenSavedCommands),
                "workspace:palette-files" => bind!(OpenFiles),
                "terminal:previous-block" => bind!(Blocks(BlockCommand::Previous)),
                "terminal:block-start" => bind!(Blocks(BlockCommand::Start)),
                "terminal:block-end" => bind!(Blocks(BlockCommand::End)),
                "terminal:bookmark-up" => bind!(Blocks(BlockCommand::BookmarkUp)),
                "terminal:bookmark-down" => bind!(Blocks(BlockCommand::BookmarkDown)),
                "terminal:filter" => bind!(Blocks(BlockCommand::Filter)),
                "terminal:timeline" => bind!(Blocks(BlockCommand::Timeline)),
                "terminal:sticky-pane" => bind!(Blocks(BlockCommand::Sticky)),
                "terminal:new-tab" => bind!(NewTab),
                "terminal:reopen-tab" => bind!(ReopenTab),
                "workspace:close" => bind!(ClosePane),
                "terminal:close-tab" => bind!(CloseTab),
                "terminal:next-tab" => bind!(NextTab),
                "terminal:previous-tab" => bind!(PreviousTab),
                "terminal:split-right" => bind!(SplitRight),
                "terminal:split-down" => bind!(SplitDown),
                "terminal:next-pane" => bind!(NextPane),
                "terminal:previous-pane" => bind!(PreviousPane),
                "terminal:pane-left" => bind!(FocusLeft),
                "terminal:pane-right" => bind!(FocusRight),
                "terminal:pane-up" => bind!(FocusUp),
                "terminal:pane-down" => bind!(FocusDown),
                "terminal:maximize" => bind!(Maximize),
                "terminal:sync-scroll" => bind!(SyncScroll),
                "workspace:zen" => bind!(ToggleZen),
                "workspace:floating-terminal" => bind!(ToggleFloating),
                "terminal:focus" | "terminal:focus-pane" => bind!(FocusComposer),
                "terminal:save" => bind!(SaveCommand),
                "terminal:explorer" => bind!(ToggleExplorer),
                "terminal:files" => bind!(ShowFiles),
                "workspace:settings" => bind!(OpenSettings),
                "workspace:network" => bind!(OpenNetwork),
                "workspace:system-monitor" => bind!(OpenSystemMonitor),
                "workspace:agent-dashboard" => bind!(OpenAgentDashboard),
                "workspace:docker" => bind!(OpenDocker),
                "terminal:sticky-all" => bind!(StickyAll),
                "terminal:search" => bind!(GlobalSearch),
                "terminal:hidden-files" => bind!(HiddenFiles),
                "terminal:preview" => bind!(TogglePreview),
                "terminal:git" => bind!(ToggleGit),
                "terminal:find" => bind!(FindTerminal),
                "terminal:history" | "terminal:completions" => {
                    if let Some(action) = composer_shortcut(action) {
                        bind(action);
                    }
                }
                "terminal:clear" => bind!(ClearTerminal),
                "terminal:font-increase" => bind!(FontIncrease),
                "terminal:font-decrease" => bind!(FontDecrease),
                name => {
                    if let Some(number) = name
                        .strip_prefix("terminal:tab-")
                        .and_then(|number| number.parse::<usize>().ok())
                        .filter(|number| (1..=10).contains(number))
                    {
                        bind!(SelectTab(number - 1));
                    }
                }
            }
        }
    }
    bindings
}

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
    agent_session: Option<dashboard::Session>,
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
    /// Set while the SSH page is open: the tab and pane it covers.
    ssh_page: Option<Option<(u32, EntityId)>>,
    /// Created on first use and then kept, so drafts and undo survive closing it.
    notes: Option<(Entity<crate::notes::NotesView>, Subscription)>,
    notes_visible: bool,
    database: Option<Entity<crate::database::DatabaseView>>,
    database_visible: bool,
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
    dashboard: Option<dashboard::Dashboard>,
    palette: Option<(Entity<crate::palette::Palette>, Subscription)>,
    settings: Option<(Entity<SettingsPanel>, Subscription)>,
    network: (
        Entity<crate::network::NetworkTools>,
        Subscription,
        Subscription,
    ),
    network_visible: bool,
    monitor: Option<(Entity<crate::system_monitor::Monitor>, Subscription)>,
    monitor_visible: bool,
    /// Created on first use and kept, so its tab and context survive closing it.
    docker: Option<(Entity<crate::docker::DockerView>, [Subscription; 2])>,
    docker_visible: bool,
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
                tools.set_visible(this.network_visible, window, cx);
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
                    tools.set_visible(this.network_visible, window, cx);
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
                this.close_network(window, cx);
            },
        );
        let network_ssh = cx.subscribe_in(
            &network,
            window,
            |this, _, event: &crate::network::ConnectSsh, window, cx| {
                this.close_network(window, cx);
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
            ssh_page: None,
            notes: None,
            notes_visible: false,
            database: None,
            database_visible: false,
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
            dashboard: None,
            palette: None,
            settings: None,
            network: (network, network_events, network_ssh),
            network_visible: false,
            monitor: None,
            monitor_visible: false,
            docker: None,
            docker_visible: false,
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
        workspace.error = workspace.error.or(notice);
        workspace
    }

    fn id(&mut self) -> u32 {
        self.next_id += 1;
        self.next_id - 1
    }

    fn restore(
        &mut self,
        saved: layout::Workspace,
        hosts: Vec<rakit_core::ssh::Host>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let hosts = saved
            .ssh_hosts
            .into_iter()
            .map(|(pane, id)| {
                let host = hosts
                    .iter()
                    .find(|host| host.id == id)
                    .cloned()
                    .unwrap_or_else(|| rakit_core::ssh::Host {
                        id,
                        ..Default::default()
                    });
                (pane, host)
            })
            .collect();
        for tab in saved.tabs {
            let mut panes = HashMap::new();
            let Some(layout) = self.restore_node(&tab.layout, &hosts, None, &mut panes, window, cx)
            else {
                continue;
            };
            let active = panes
                .get(&tab.active_pane)
                .copied()
                .unwrap_or_else(|| layout.panes()[0]);
            if saved.active_tab == Some(tab.id) {
                self.active_tab = self.tabs.len();
            }
            self.next_id = self.next_id.max(tab.id + 1);
            self.tabs.push(Tab {
                id: tab.id,
                name: tab.name,
                pinned: tab.pinned,
                color: tab.color,
                layout,
                active,
                maximized: tab.zoomed,
            });
        }
        if let Some(tab) = self.tabs.get(self.active_tab) {
            self.focus(tab.active, window, cx);
        }
        if !self.layout_write_enabled {
            self.error = Some(t(
                "Terminal layout could not be fully restored. Changes will not be saved.",
            ));
        }
    }

    fn restore_node(
        &mut self,
        node: &layout::Node,
        ssh_hosts: &BTreeMap<u32, rakit_core::ssh::Host>,
        copy: Option<&projects::Project>,
        panes: &mut HashMap<u32, EntityId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Layout> {
        match node {
            layout::Node::Pane { id } => {
                let pane = if let Some(host) = ssh_hosts.get(id) {
                    self.spawn_session_inner(None, Some(host.clone()), true, None, window, cx)
                } else {
                    let cwd = copy
                        .map_or(&self.ui_state.directories, |p| &p.directories)
                        .get(id)
                        .cloned();
                    self.spawn_pane(cwd.clone(), window, cx)
                        .or_else(|| cwd.and_then(|_| self.spawn_pane(None, window, cx)))
                };
                let Some(pane) = pane else {
                    if copy.is_none() {
                        self.layout_write_enabled = false;
                    }
                    return None;
                };
                let view = self.views.get_mut(&pane)?;
                if let Some(host) = view.ssh.as_ref() {
                    view.resume = copy
                        .map_or(&self.ui_state.remote_directories, |p| &p.remote_directories)
                        .get(id)
                        .filter(|(endpoint, path)| {
                            *endpoint == ssh::endpoint(host)
                                && rakit_terminal::ssh::remote_directory(path).is_some()
                        })
                        .map(|(_, path)| path.clone());
                }
                if copy.is_none() {
                    view.id = *id;
                    self.next_id = self.next_id.max(*id + 1);
                }
                if copy.is_none()
                    && let Some(preview) = self.ui_state.previews.get(id).cloned()
                {
                    view.preview.update(cx, |preview_view, cx| {
                        preview_view.restore_view(preview, window, cx)
                    });
                }
                panes.insert(*id, pane);
                Some(Layout::Pane(pane))
            }
            layout::Node::Split {
                id,
                axis,
                ratio,
                first,
                second,
            } => {
                let split_id = if copy.is_some() {
                    self.id()
                } else {
                    self.next_id = self.next_id.max(*id + 1);
                    *id
                };
                let first = self.restore_node(first, ssh_hosts, copy, panes, window, cx);
                let second = self.restore_node(second, ssh_hosts, copy, panes, window, cx);
                match (first, second) {
                    (Some(first), Some(second)) => Some(Layout::Split(
                        if axis == "x" {
                            Axis::Horizontal
                        } else {
                            Axis::Vertical
                        },
                        split_id,
                        *ratio as f32,
                        Box::new(first),
                        Box::new(second),
                    )),
                    _ if copy.is_some() => None,
                    (first, second) => first.or(second),
                }
            }
        }
    }

    fn node(&self, layout: &Layout) -> layout::Node {
        match layout {
            Layout::Pane(id) => layout::Node::Pane {
                id: self.views[id].id,
            },
            Layout::Split(axis, id, ratio, first, second) => layout::Node::Split {
                id: *id,
                axis: match axis {
                    Axis::Horizontal => "x",
                    Axis::Vertical => "y",
                }
                .into(),
                ratio: f64::from(*ratio).clamp(0.2, 0.8),
                first: Box::new(self.node(first)),
                second: Box::new(self.node(second)),
            },
        }
    }

    fn tab_snapshot(&self, tab: &Tab) -> layout::Tab {
        layout::Tab {
            id: tab.id,
            layout: self.node(&tab.layout),
            active_pane: self.views[&tab.active].id,
            // A program is not started again: its pane comes back as an ordinary
            // shell on this computer, which must not keep the program's name.
            name: tab.name.clone().filter(|_| {
                !tab.layout
                    .panes()
                    .iter()
                    .any(|id| self.views.get(id).is_some_and(|view| view.program))
            }),
            pinned: tab.pinned,
            color: tab.color.clone(),
            zoomed: tab.maximized,
        }
    }

    /// Queue the layout for writing when it differs from the last queued one.
    fn persist(&mut self) {
        if !self.layout_write_enabled {
            return;
        }
        let sessions = self.sessions.borrow();
        let Some(store) = &sessions.store else {
            return;
        };
        let snapshot = layout::Workspace {
            tabs: self.tabs.iter().map(|tab| self.tab_snapshot(tab)).collect(),
            active_tab: self.tabs.get(self.active_tab).map(|tab| tab.id),
            ssh_hosts: self
                .views
                .values()
                .filter_map(|view| view.ssh.as_ref().map(|host| (view.id, host.id)))
                .collect(),
        };
        let key = format!("{snapshot:?}");
        if key != self.saved {
            self.saved = key;
            store.save(snapshot);
        }
    }

    fn persist_ui(&mut self, cx: &App) {
        if !self.layout_write_enabled || self.sessions.borrow().store.is_none() {
            return;
        }
        let mut next = self.ui_state.clone();
        next.page = if self.notes_visible {
            state::Page::Notes
        } else if self.database_visible {
            state::Page::Database
        } else if self.network_visible {
            state::Page::Network
        } else if self.monitor_visible {
            state::Page::Monitor
        } else if self.ssh_page.is_some() {
            state::Page::Ssh
        } else {
            state::Page::Terminal
        };
        next.explorer = self.explorer_visible;
        next.explorer_width = Some(f32::from(self.explorer.read(cx).width()));
        next.tab_rail_width = Some(self.rail_width);
        if let Some(tree) = self.explorer.read(cx).saved_tree() {
            next.explorer_tree = Some(tree);
        }
        if let Some((monitor, _)) = &self.monitor {
            next.monitor_sort = Some(monitor.read(cx).saved_sort());
        }
        next.network_tab = self.network.0.read(cx).saved_tab();
        if let Some(ssh) = &self.ssh {
            (next.ssh_tab, next.ssh_host) = ssh.read(cx).saved_view();
            next.sftp = Some(ssh.read(cx).saved_sftp(cx));
        }
        if let Some((notes, _)) = &self.notes {
            next.notes = Some(notes.read(cx).saved_view(cx));
        }
        if let Some(database) = &self.database
            && let Some(saved) = database.read(cx).saved_view(cx)
        {
            next.database = Some(saved);
        }
        if let Some(git) = &self.git {
            next.git = Some(git.read(cx).saved_view());
        } else if let Some(git) = &mut next.git {
            git.open = false;
        }
        if let Some((settings, _)) = &self.settings {
            next.settings = Some(settings.read(cx).saved_view());
        } else if let Some(settings) = &mut next.settings {
            settings.open = false;
        }
        next.previews = self
            .views
            .values()
            .filter_map(|view| {
                view.preview
                    .read(cx)
                    .saved_view(cx)
                    .map(|preview| (view.id, preview))
            })
            .collect();
        next.remote_directories = self
            .views
            .values()
            .filter_map(|view| Some((view.id, view.remote_directory(cx)?)))
            .collect();
        next.directories
            .retain(|id, _| self.views.values().any(|view| view.id == *id));
        let floating = self.floating_pane();
        for view in self
            .views
            .iter()
            .filter_map(|(id, view)| (Some(*id) != floating).then_some(view))
            .filter(|view| view.ssh.is_none())
        {
            if let Some(cwd) = view.local_directory(cx) {
                next.directories.insert(view.id, cwd);
            }
        }
        if self.ui_state != next {
            self.ui_state = next.clone();
            if let Some(store) = &self.sessions.borrow().store {
                store.save_ui(next);
            }
        }
    }

    fn spawn_pane(
        &mut self,
        cwd: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<EntityId> {
        self.spawn_session(cwd, None, window, cx)
    }

    fn spawn_session(
        &mut self,
        cwd: Option<PathBuf>,
        ssh: Option<rakit_core::ssh::Host>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<EntityId> {
        self.spawn_session_inner(cwd, ssh, false, None, window, cx)
    }

    fn spawn_session_inner(
        &mut self,
        cwd: Option<PathBuf>,
        ssh: Option<rakit_core::ssh::Host>,
        disconnected: bool,
        program: Option<(PathBuf, Vec<String>)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<EntityId> {
        let mut sessions = self.sessions.borrow_mut();
        sessions.retired.retain(|(_, task)| !task.is_ready());
        if sessions.shutting_down || sessions.active.len() + sessions.retired.len() >= MAX_PANES {
            return None;
        }
        let runs_program = program.is_some();
        let session = match &ssh {
            Some(_) if disconnected => Terminal::disconnected_ssh(FIRST_SIZE),
            Some(host) => crate::ssh_passwords::target(host, &self.data_dir)
                .and_then(|target| target.at(cwd.as_deref()))
                .and_then(|target| Terminal::start_ssh(FIRST_SIZE, target)),
            None => match program {
                Some((program, args)) => Terminal::start_program(FIRST_SIZE, program, args),
                None => Terminal::start(FIRST_SIZE, cwd, || DataDir::from_env().map(|_| ())),
            },
        };
        let Ok((terminal, changes, worker)) = session else {
            self.error = Some(if ssh.is_some() {
                "Unable to start SSH. Check the saved host."
            } else {
                "Unable to start a terminal."
            });
            cx.notify();
            return None;
        };
        self.error = None;
        Prefs::get(cx).configure(&terminal);
        let pane = cx.new(|cx| {
            let mut pane = Pane::new(terminal, FIRST_SIZE, window, cx);
            pane.ssh_identity = ssh
                .as_ref()
                .map(|host| (host.label.clone(), ssh::endpoint(host)));
            pane
        });
        let id = pane.entity_id();
        let focus = pane.read(cx).focus.clone();
        let focus = cx.on_focus_in(&focus, window, move |workspace, window, cx| {
            if let Some(tab) = workspace.tabs.get_mut(workspace.active_tab)
                && tab.active != id
                && tab.layout.panes().contains(&id)
            {
                tab.active = id;
                workspace.sync_explorer(window, cx);
                cx.notify();
            }
        });
        let mut seen = AgentSeen::default();
        let mut folder = None;
        let mut prompt_revision = 0;
        let cwd = cx.observe_in(&pane, window, move |workspace, pane, window, cx| {
            let hidden_tab = !pane.read(cx).floating
                && workspace
                    .tabs
                    .get(workspace.active_tab)
                    .is_some_and(|tab| !tab.layout.panes().contains(&id));
            let shell = pane.read(cx).shell_context();
            let previous = std::mem::replace(&mut prompt_revision, shell.prompt_revision);
            if previous != shell.prompt_revision {
                if pane.read(cx).worktree_agent.is_some() {
                    pane.update(cx, |pane, cx| pane.launch_worktree_agent(window, cx));
                }
                workspace.persist_ui(cx);
                // Again after each command, for a branch switched in place.
                let local = workspace
                    .views
                    .get(&id)
                    .is_some_and(|view| view.ssh.is_none());
                if local && !shell.remote {
                    let moved = folder != shell.cwd;
                    folder = shell.cwd.clone();
                    if let Some(folder) = &folder {
                        crate::recent::visit(&workspace.data_dir, folder.into(), None, moved, cx);
                    }
                }
            }
            // An agent that reported during the command already announced its own end.
            let reported = previous != shell.prompt_revision && {
                let counts = [shell.agent.blocked, shell.agent.done, shell.agent.failed];
                std::mem::replace(&mut seen.at_prompt, counts) != counts
            };
            if previous != shell.prompt_revision
                && !reported
                && !window.is_window_active()
                && let (Some(duration), Some(exit)) = (shell.command_duration, shell.exit_status)
            {
                notify_finished(duration, exit, cx);
            }
            let agent = pane.read(cx).detected_agent();
            notify_agent(&mut seen, &shell, agent, hidden_tab, window, cx);
            let changed = workspace.views.get_mut(&id).is_some_and(|view| {
                dashboard::Session::observe(&mut view.agent_session, agent, &shell)
            });
            if changed {
                workspace.sync_dashboard(cx);
                workspace.refresh_agents(cx);
                cx.notify();
            }
            if pane.read(cx).local_restart_needed() {
                workspace.restart_local(id, window, cx);
            }

            let forgotten = pane.update(cx, |pane, _| pane.take_forgotten());
            if let Some(store) = &workspace.sessions.borrow().store {
                forgotten
                    .into_iter()
                    .for_each(|(command, host)| store.forget(command, host));
            }
            if let Some(record) = pane.update(cx, |pane, _| pane.take_record())
                && let Some(store) = &workspace.sessions.borrow().store
            {
                store.record(record);
            }
            if workspace
                .tabs
                .get(workspace.active_tab)
                .is_some_and(|tab| tab.active == id)
            {
                workspace.sync_explorer(window, cx);
            }
        });
        let reconnect = cx.subscribe_in(
            &pane,
            window,
            move |workspace, _, _: &crate::pane::ReconnectSsh, window, cx| {
                workspace.reconnect_ssh(id, window, cx);
            },
        );
        cx.subscribe_in(
            &pane,
            window,
            |workspace, _, event: &crate::pane::OpenHost, window, cx| {
                workspace.connect_ssh(event.0.clone(), window, cx);
            },
        )
        .detach();
        cx.subscribe_in(
            &pane,
            window,
            |workspace, _, event: &crate::pane::ChooseProject, window, cx| {
                if event.menu || crate::recent::is_missing(&event.path, cx) {
                    workspace.open_project_actions(event.path.clone(), window, cx);
                } else {
                    workspace.open_project_folder(event.path.clone(), window, cx);
                }
            },
        )
        .detach();
        cx.subscribe_in(
            &pane,
            window,
            |workspace, _, event: &crate::pane::SaveHost, window, cx| {
                workspace.save_ssh_host(event.0.clone(), event.1.clone(), window, cx);
            },
        )
        .detach();
        cx.subscribe(
            &pane,
            move |workspace, _, event: &crate::pane::Scrolled, cx| {
                workspace.forward_scroll(id, event.0, cx);
            },
        )
        .detach();
        let output = Self::watch_output(&pane, changes, cx);
        sessions.active.insert(id, worker);
        let node = self.next_id;
        self.next_id += 1;
        let preview = cx.new(crate::preview::PreviewGroup::new);
        let preview_changed = cx.observe(&preview, |this, preview, cx| {
            this.persist_ui(cx);
            if this.explorer.read(cx).preview == preview {
                this.explorer.update(cx, |_, cx| cx.notify());
                cx.notify();
            }
        });
        let preview_saved = cx.subscribe_in(
            &preview,
            window,
            |this, preview, event: &crate::preview::Event, window, cx| match event {
                crate::preview::Event::TabSelected(path) => {
                    if this.explorer.read(cx).preview == *preview {
                        this.explorer
                            .update(cx, |explorer, cx| explorer.select_file(path, cx));
                    }
                }
                crate::preview::Event::Saved => {
                    if this.explorer.read(cx).preview == *preview {
                        this.explorer
                            .update(cx, |explorer, cx| explorer.refresh_marks(cx));
                    }
                }
                crate::preview::Event::SendToAgent(host, text) => {
                    if let Err(error) = this.send_to_agent(host, text, window, cx) {
                        preview.update(cx, |preview, cx| preview.send_failed(error, cx));
                    }
                }
            },
        );
        self.views.insert(
            id,
            View {
                agent_session: None,
                id: node,
                pane,
                preview,
                _preview: [preview_changed, preview_saved],
                ssh,
                program: runs_program,
                resume: None,
                handle: cx.focus_handle(),
                _focus: focus,
                _output: output,
                _reconnect: reconnect,
                _cwd: cwd,
            },
        );
        Some(id)
    }

    fn restart_local(&mut self, id: EntityId, window: &mut Window, cx: &mut Context<Self>) {
        let mut sessions = self.sessions.borrow_mut();
        if sessions.shutting_down {
            return;
        }
        let Some(worker) = sessions.active.remove(&id) else {
            return;
        };
        self.views[&id]
            .pane
            .update(cx, |pane, _| pane.reconnecting = true);
        let (done, joined) = async_channel::bounded(1);
        sessions.retired.push((
            id,
            cx.background_spawn(async move {
                worker.join();
                let _ = done.try_send(());
            }),
        ));
        cx.spawn_in(window, async move |workspace, cx| {
            if joined.recv().await.is_err() {
                return;
            }
            let _ = workspace.update_in(cx, |workspace, window, cx| {
                let Some(view) = workspace.views.get_mut(&id) else {
                    return;
                };
                let mut sessions = workspace.sessions.borrow_mut();
                sessions.retired.retain(|(owner, _)| *owner != id);
                if sessions.shutting_down {
                    return;
                }
                match view.pane.update(cx, |pane, cx| {
                    pane.reconnecting = false;
                    let result = pane.restart_local(window, cx);
                    cx.notify();
                    result
                }) {
                    Ok((changes, worker)) => {
                        sessions.active.insert(id, worker);
                        view._output = Self::watch_output(&view.pane, changes, cx);
                    }
                    Err(_) => workspace.error = Some("Unable to restart the local shell."),
                }
                cx.notify();
            });
        })
        .detach();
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

    fn toggle_git(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.git = match self.git.clone() {
            // The dialog leaves by itself and then reports that it closed.
            Some(panel) if !panel.read(cx).is_closing() => {
                panel.update(cx, |panel, cx| panel.close(cx));
                return;
            }
            Some(_) => None,
            None => {
                let panel = cx.new(|cx| GitPanel::new(window, cx));
                let review = self.git_review.clone();
                panel.update(cx, |panel, _| {
                    panel.review = review;
                    if let Some(saved) = &self.ui_state.git {
                        panel.restore_view(saved);
                    }
                });
                cx.observe(&panel, |workspace, _, cx| workspace.persist_ui(cx))
                    .detach();
                cx.subscribe_in(
                    &panel,
                    window,
                    |this, panel, event, window, cx| match event {
                        crate::git::Event::SendToAgent { host, text, review } => {
                            match this.send_to_agent(host, text, window, cx) {
                                Ok(()) => {
                                    if *review {
                                        panel.update(cx, |panel, _| panel.review_sent());
                                    }
                                    // An unsaved conflict result keeps the dialog.
                                    if !panel.read(cx).has_unsaved_resolution() {
                                        this.git = None;
                                    }
                                    cx.notify();
                                }
                                Err(error) => {
                                    panel.update(cx, |panel, cx| panel.send_failed(error, cx));
                                }
                            }
                        }
                        crate::git::Event::RemoveWorktree(row) => {
                            let panes = this.views.values().filter_map(|view| {
                                let shell = view.pane.read(cx).shell_context();
                                shell.cwd.or(shell.local_cwd)
                            }).collect();
                            panel.update(cx, |panel, cx| panel.remove_worktree(row.clone(), panes, cx));
                        }
                        crate::git::Event::Worktree(path, agent) => {
                            if let Some(id) = this.spawn_pane(Some(path.clone()), window, cx) {
                                this.views[&id].pane.update(cx, |pane, cx| {
                                    pane.worktree_agent = agent.clone().map(|agent| (path.clone(), agent));
                                    cx.notify();
                                });
                                if !panel.read(cx).has_unsaved_resolution() {
                                    this.git = None;
                                }
                                this.show_new_tab(id, None, window, cx);
                            } else {
                                panel.update(cx, |panel, cx| panel.send_failed(
                                    if agent.is_some() {t("Worktree created. No tab available. See git worktree list.")} else {t("No tab available.")}, cx));
                            }
                        }
                        crate::git::Event::Close => {
                            this.git = None;
                            if let Some(tab) = this.tabs.get(this.active_tab) {
                                this.focus(tab.active, window, cx);
                            }
                            cx.notify();
                        }
                        crate::git::Event::Updated => {
                            this.explorer
                                .update(cx, |explorer, cx| explorer.refresh_marks(cx));
                            if let Some(pane) = this
                                .tabs
                                .get(this.active_tab)
                                .and_then(|tab| this.views.get(&tab.active))
                                .map(|view| &view.pane)
                            {
                                pane.update(cx, |pane, cx| {
                                    pane.refresh_git(pane.shell_context().cwd, cx)
                                });
                            }
                        }
                    },
                )
                .detach();
                Some(panel)
            }
        };
        self.sync_git(cx);
        cx.notify();
    }

    fn sync_git(&self, cx: &mut Context<Self>) {
        let Some(panel) = &self.git else {
            return;
        };
        let pane = self
            .tabs
            .get(self.active_tab)
            .and_then(|tab| self.views.get(&tab.active))
            .map(|view| view.pane.read(cx));
        if let Some(pane) = pane.filter(|pane| pane.in_ssh()) {
            let target = pane.remote_tools();
            panel.update(cx, |panel, cx| panel.set_remote_target(target, cx));
            return;
        }
        let target = pane.and_then(|pane| {
            let shell = pane.shell_context();
            Some((shell.cwd?, shell.prompt_revision))
        });
        panel.update(cx, |panel, cx| panel.set_target(target, cx));
    }

    fn sync_explorer(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_git(cx);
        let view = self
            .tabs
            .get(self.active_tab)
            .and_then(|tab| self.views.get(&tab.active));
        self.explorer.update(cx, |explorer, cx| {
            explorer.timeline_pane = view.map(|view| view.pane.clone());
            if let Some(view) = view.filter(|view| view.preview != explorer.preview) {
                explorer
                    .preview
                    .update(cx, |preview, cx| preview.set_active(false, cx));
                explorer.preview = view.preview.clone();
                explorer
                    .preview
                    .update(cx, |preview, cx| preview.set_active(true, cx));
            }
            if explorer.timeline {
                cx.notify();
            }
        });
        let pane = view.map(|view| view.pane.read(cx));
        let show =
            self.explorer_visible || self.explorer.read(cx).preview.read(cx).path(cx).is_some();
        if let Some(pane) = pane.filter(|pane| pane.in_ssh()) {
            let target = if show { pane.remote_tools() } else { None };
            let saved = self
                .tabs
                .get(self.active_tab)
                .and_then(|tab| self.views.get(&tab.active))
                .is_some_and(|view| view.ssh.is_some());
            self.explorer.update(cx, |explorer, cx| {
                explorer.set_remote_root(target, saved, window, cx)
            });
            return;
        }
        let (path, revision) = if show {
            pane.map(|pane| {
                let shell = pane.shell_context();
                (shell.cwd, shell.prompt_revision)
            })
            .unwrap_or_default()
        } else {
            (None, 0)
        };
        self.explorer.update(cx, |explorer, cx| {
            explorer.set_root(path, window, cx);
            if self.explorer_visible {
                explorer.refresh_after(revision, window, cx);
            }
        });
    }

    fn show_timeline(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.leave_zen(window, cx);
        self.explorer_visible = true;
        self.explorer.update(cx, |explorer, cx| {
            explorer.timeline = true;
            cx.notify();
        });
        self.sync_explorer(window, cx);
        if let Some(tab) = self.tabs.get(self.active_tab) {
            self.views[&tab.active].pane.update(cx, |pane, cx| {
                pane.block_command(BlockCommand::Timeline, window, cx);
            });
        }
        cx.notify();
    }

    fn toggle_explorer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Zen Mode hides the panel, so asking for it leaves and shows it.
        let hidden = self.zen.is_some();
        self.leave_zen(window, cx);
        self.explorer_visible = hidden || !self.explorer_visible;
        self.sync_explorer(window, cx);
        if !self.explorer_visible {
            self.focus_active(window, cx);
        }
        cx.notify();
    }

    fn toggle_maximize(&mut self, cx: &mut Context<Self>) {
        if let Some(tab) = self.tabs.get_mut(self.active_tab)
            && tab.layout.panes().len() > 1
        {
            tab.maximized = !tab.maximized;
            cx.notify();
        }
    }

    fn show_explorer(&mut self, searching: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.explorer_visible || self.zen.is_some() {
            self.toggle_explorer(window, cx);
        }
        self.explorer.update(cx, |explorer, cx| {
            explorer.show_search(searching, window, cx)
        });
    }

    fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let aspect = self
            .tabs
            .get(self.active_tab)
            .and_then(|tab| self.views.get(&tab.active))
            .and_then(|view| view.pane.read(cx).background_aspect());
        let panel = cx.new(|cx| SettingsPanel::new(window, aspect, cx));
        if let Some(saved) = &self.ui_state.settings {
            panel.update(cx, |panel, cx| {
                panel.show(&saved.destination, &saved.tab, None, cx)
            });
        }
        cx.observe(&panel, |workspace, _, cx| workspace.persist_ui(cx))
            .detach();
        let events = cx.subscribe_in(&panel, window, |this, _, event, window, cx| match event {
            settings::Event::Changed => this.apply_settings(window, cx),
            settings::Event::Close => {
                this.settings = None;
                if let Some(tab) = this.tabs.get(this.active_tab) {
                    this.focus(tab.active, window, cx);
                }
            }
        });
        self.settings = Some((panel, events));
        cx.notify();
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
            || (self.ssh_page.is_some()
                && self
                    .ssh
                    .as_ref()
                    .is_some_and(|ssh| ssh.read(cx).dialog_open(cx)))
            || (self.monitor_visible
                && self
                    .monitor
                    .as_ref()
                    .is_some_and(|(monitor, _)| monitor.read(cx).dialog_open()))
            || (self.network_visible && self.network.0.read(cx).dialog_open(cx))
            || (self.database_visible
                && self
                    .database
                    .as_ref()
                    .is_some_and(|database| database.read(cx).dialog_open()))
            || (self.notes_visible
                && self
                    .notes
                    .as_ref()
                    .is_some_and(|(notes, _)| notes.read(cx).dialog_open()))
    }

    fn hide_ssh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.ssh_page.take().is_some()
            && let Some(vault) = &self.ssh
        {
            vault.update(cx, |vault, cx| vault.set_visible(false, window, cx));
        }
    }

    fn open_network(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_dashboard(window, cx);
        self.close_docker(window, cx);
        self.close_monitor(window, cx);
        // One page at a time, as in RaKit.
        self.hide_ssh(window, cx);
        self.close_notes(window, cx);
        self.close_database(window, cx);
        self.network_visible = true;
        self.network.0.update(cx, |tools, cx| {
            tools.set_visible(true, window, cx);
            tools.focus(window, cx);
        });
        cx.notify();
    }

    pub(super) fn close_network(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.network_visible {
            self.network_visible = false;
            self.network
                .0
                .update(cx, |tools, cx| tools.set_visible(false, window, cx));
            self.focus_active(window, cx);
        }
    }

    fn open_database(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_dashboard(window, cx);
        self.close_docker(window, cx);
        self.close_monitor(window, cx);
        self.close_notes(window, cx);
        self.close_network(window, cx);
        self.hide_ssh(window, cx);
        let data = &self.data_dir;
        let database = self.database.get_or_insert_with(|| {
            let saved = self.ui_state.database.clone();
            let database = cx.new(|cx| {
                let mut view = crate::database::DatabaseView::new(data, cx);
                view.restore_view(saved);
                view
            });
            cx.observe(&database, |workspace, _, cx| workspace.persist_ui(cx))
                .detach();
            database
        });
        database.read(cx).focus_handle().clone().focus(window, cx);
        self.database_visible = true;
        cx.notify();
    }

    /// ⌘W and ⇧⌘W over a page act on that page, never on the terminal it
    /// covers. False when the terminal is what's showing.
    fn close_in_page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.dashboard.is_some() {
            self.close_dashboard(window, cx);
        } else if self.docker_visible {
            self.close_docker(window, cx);
        } else if self.monitor_visible {
            self.close_monitor(window, cx);
        } else if self.database_visible {
            self.close_database_tab(window, cx);
        } else if self.notes_visible {
            // An open Notes dialog keeps the page, as in Database.
            if !self
                .notes
                .as_ref()
                .is_some_and(|(notes, _)| notes.read(cx).dialog_open())
            {
                self.close_notes(window, cx);
            }
        } else if self.network_visible {
            self.close_network(window, cx);
        } else {
            return false;
        }
        true
    }

    /// ⌘W closes the active database tab, then leaves the empty page.
    fn close_database_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self
            .database
            .as_ref()
            .is_some_and(|database| database.read(cx).dialog_open())
        {
            return;
        }
        let closed = self
            .database
            .as_ref()
            .is_some_and(|database| database.update(cx, |database, cx| database.close_active(cx)));
        if !closed {
            self.close_database(window, cx);
        }
    }

    pub(super) fn close_database(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.database_visible {
            self.database_visible = false;
            if let Some(database) = &self.database {
                database.update(cx, |database, cx| database.dismiss_sql_ai(cx));
            }
            self.focus_active(window, cx);
            cx.notify();
        }
    }

    fn open_notes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_dashboard(window, cx);
        self.close_docker(window, cx);
        self.close_monitor(window, cx);
        self.close_database(window, cx);
        let notes = match &self.notes {
            Some((notes, _)) => notes.clone(),
            None => {
                let data = self.data_dir.clone();
                let saved = self.ui_state.notes.clone();
                let notes = cx.new(|cx| {
                    let mut view = crate::notes::NotesView::new(&data, window, cx);
                    if let Some(saved) = saved {
                        view.restore_view(saved, cx);
                    }
                    view
                });
                cx.observe(&notes, |workspace, _, cx| workspace.persist_ui(cx))
                    .detach();
                let events =
                    cx.subscribe_in(&notes, window, |this, _, event, window, cx| match event {
                        crate::notes::Event::Saved => {
                            this.closing = false;
                            this.request_quit(window, cx);
                        }
                        crate::notes::Event::Command(command) => {
                            let inserted = this
                                .tabs
                                .get(this.active_tab)
                                .and_then(|tab| this.views.get(&tab.active))
                                .is_some_and(|view| {
                                    view.pane.update(cx, |pane, cx| {
                                        pane.composer_empty(cx)
                                            && pane.insert_saved(command, true, window, cx).is_ok()
                                    })
                                });
                            if inserted {
                                this.close_notes(window, cx);
                            } else if let Some((notes, _)) = &this.notes {
                                notes.update(cx, |notes, cx| notes.command_unavailable(cx));
                            }
                        }
                        crate::notes::Event::SaveFailed => this.confirm_quit_unsaved(window, cx),
                    });
                self.notes = Some((notes.clone(), events));
                notes
            }
        };
        self.close_network(window, cx);
        self.hide_ssh(window, cx);
        self.notes_visible = true;
        notes.update(cx, |notes, cx| {
            notes.set_visible(true, window, cx);
            notes.focus(window, cx);
        });
        cx.notify();
    }

    pub(super) fn new_note(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_notes(window, cx);
        if let Some((notes, _)) = &self.notes {
            notes.update(cx, |notes, cx| notes.new_note(window, cx));
        }
    }

    pub(super) fn open_note(
        &mut self,
        path: Vec<String>,
        title: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_notes(window, cx);
        if let Some((notes, _)) = &self.notes {
            notes.update(cx, |notes, cx| notes.open_note(path, title, window, cx));
        }
    }

    pub(super) fn close_notes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.notes_visible {
            self.notes_visible = false;
            if let Some((notes, _)) = &self.notes {
                notes.update(cx, |notes, cx| notes.set_visible(false, window, cx));
            }
            self.focus_active(window, cx);
        }
    }

    fn confirm_quit_unsaved(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.closing = true;
        self.open_notes(window, cx);
        let answer = window.prompt(
            PromptLevel::Warning,
            "Unable to save notes.",
            Some("Your draft is kept open."),
            &["Keep editing", "Retry", "Quit without saving"],
            cx,
        );
        cx.spawn_in(window, async move |workspace, cx| {
            let answer = answer.await;
            let _ = workspace.update_in(cx, |workspace, window, cx| {
                workspace.closing = false;
                match answer {
                    Ok(1) => workspace.request_quit(window, cx),
                    Ok(2) => workspace.finish_quit(cx),
                    _ => {}
                }
            });
        })
        .detach();
    }

    #[cfg(target_os = "macos")]
    pub fn menu_bar_data(&self) -> DataDir {
        self.data_dir.clone()
    }

    #[cfg(target_os = "macos")]
    pub fn menu_bar_ping(&self, cx: &App) -> std::sync::Arc<rakit_network::ping::Ping> {
        self.network.0.read(cx).ping(cx)
    }

    #[cfg(target_os = "macos")]
    pub fn open_menu_bar_workspace(
        &mut self,
        index: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if index.is_some() {
            self.settings = None;
            self.palette = None;
        }
        match index {
            Some(1) => {
                self.open_network(window, cx);
                self.network
                    .0
                    .update(cx, |tools, cx| tools.show_tab(0, window, cx));
            }
            Some(2) => self.open_ssh(window, cx),
            Some(3) => self.open_notes(window, cx),
            _ => {}
        }
    }

    fn apply_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        #[cfg(target_os = "macos")]
        crate::menu_bar::refresh(cx);
        prefs::apply_appearance(window, cx);
        self.sync_dashboard(cx);
        if let Some(error) = crate::quake::apply(cx) {
            self.error = Some(error);
        }
        for view in self.views.values() {
            view.pane.read(cx).configure(cx);
        }
        self.network
            .0
            .clone()
            .update(cx, |tools, cx| tools.apply_settings(cx));
        cx.refresh_windows();
    }

    fn focus(&self, id: EntityId, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_explorer(window, cx);
        // Closing an overlay above the SSH page gives the keyboard back to it.
        if let Some(dashboard) = &self.dashboard {
            dashboard.focus(window, cx);
        } else if self.ssh_page == Some(self.ssh_anchor()) {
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

    fn new_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // From a saved host's pane: the same host in the same folder.
        let ssh = self
            .tabs
            .get(self.active_tab)
            .and_then(|tab| self.views.get(&tab.active))
            .and_then(|view| Some((view.ssh.clone()?, view.pane.read(cx))));
        if let Some((saved, pane)) = ssh {
            let cwd = pane.shell_context().remote_cwd.map(PathBuf::from);
            return self.open_saved_ssh_at(saved, cwd, window, cx);
        }
        let cwd = self.inherited_cwd(cx);
        self.open_tab(cwd, window, cx);
    }

    /// Where a new local shell starts: the pane's folder, or the one it had
    /// before `ssh` was typed in it.
    fn inherited_cwd(&self, cx: &App) -> Option<PathBuf> {
        let tab = self.tabs.get(self.active_tab)?;
        let shell = self.views.get(&tab.active)?.pane.read(cx).shell_context();
        shell.cwd.or(shell.local_cwd).map(PathBuf::from)
    }

    fn open_tab_at(&mut self, cwd: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.open_tab(Some(cwd), window, cx);
    }

    fn open_monitor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_dashboard(window, cx);
        self.close_docker(window, cx);
        self.close_network(window, cx);
        self.close_notes(window, cx);
        self.close_database(window, cx);
        self.hide_ssh(window, cx);
        if self.monitor.is_none() {
            let data = self.data_dir.clone();
            let sort = self.ui_state.monitor_sort;
            let monitor = cx.new(|cx| {
                let mut view = crate::system_monitor::Monitor::new(data, window, cx);
                view.restore_sort(sort);
                view
            });
            cx.observe(&monitor, |workspace, _, cx| workspace.persist_ui(cx))
                .detach();
            let events = cx.subscribe_in(
                &monitor,
                window,
                |this, _, _: &crate::system_monitor::Close, window, cx| {
                    this.close_monitor(window, cx);
                },
            );
            self.monitor = Some((monitor, events));
        }
        self.monitor_visible = true;
        if let Some((monitor, _)) = &self.monitor {
            monitor.update(cx, |monitor, cx| {
                monitor.set_visible(true, window, cx);
                monitor.focus_page(window, cx);
            });
        }
        cx.notify();
    }

    fn close_monitor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.monitor_visible {
            self.monitor_visible = false;
            if let Some((monitor, _)) = &self.monitor {
                monitor.update(cx, |monitor, cx| monitor.set_visible(false, window, cx));
            }
            self.focus_active(window, cx);
            cx.notify();
        }
    }

    fn open_tab(&mut self, cwd: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.spawn_pane(cwd, window, cx) {
            self.show_new_tab(id, None, window, cx);
        }
    }

    fn show_new_tab(
        &mut self,
        id: EntityId,
        name: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_dashboard(window, cx);
        self.close_network(window, cx);
        self.close_notes(window, cx);
        self.close_database(window, cx);
        self.close_monitor(window, cx);
        self.close_docker(window, cx);
        let tab = self.id();
        self.tabs.push(Tab {
            id: tab,
            name,
            pinned: false,
            color: None,
            layout: Layout::Pane(id),
            active: id,
            maximized: false,
        });
        self.active_tab = self.tabs.len() - 1;
        self.born_tab = Some((tab, std::time::Instant::now()));
        self.focus(id, window, cx);
    }

    fn select_tab(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.close_dashboard(window, cx);
        self.close_docker(window, cx);
        self.close_monitor(window, cx);
        self.close_network(window, cx);
        self.close_notes(window, cx);
        self.close_database(window, cx);
        if let Some(tab) = self.tabs.get(index) {
            self.active_tab = index;
            for id in tab.layout.panes() {
                if let Some(view) = self.views.get(&id) {
                    view.pane.read(cx).acknowledge_agent();
                }
            }
            self.focus(tab.active, window, cx);
        }
    }

    fn cycle_tab(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        if !self.tabs.is_empty() {
            self.select_tab(
                (self.active_tab as isize + delta).rem_euclid(self.tabs.len() as isize) as usize,
                window,
                cx,
            );
        }
    }

    fn split(&mut self, axis: Axis, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(self.active_tab) else {
            return;
        };
        if tab.layout.panes().len() >= MAX_PER_TAB {
            return;
        }
        let source = tab.active;
        let Some(saved) = self.views[&source].ssh.clone() else {
            self.finish_split(axis, self.inherited_cwd(cx), None, window, cx);
            return;
        };
        let data = self.data_dir.clone();
        let read = cx.background_spawn(async move { rakit_core::ssh::host(&data, saved.id) });
        cx.spawn_in(window, async move |workspace, cx| {
            let host = read.await;
            let _ = workspace.update_in(cx, |workspace, window, cx| {
                let Some(tab) = workspace.tabs.get(workspace.active_tab) else {
                    return;
                };
                if tab.active != source || tab.layout.panes().len() >= MAX_PER_TAB {
                    return;
                }
                match host {
                    Ok(host) => {
                        let cwd = (host.address == saved.address
                            && host.username == saved.username
                            && host.port == saved.port)
                            .then(|| {
                                workspace.views[&source]
                                    .pane
                                    .read(cx)
                                    .shell_context()
                                    .remote_cwd
                            })
                            .flatten()
                            .map(PathBuf::from);
                        workspace.finish_split(axis, cwd, Some(host), window, cx);
                    }
                    Err(error) => {
                        workspace.error = Some(error);
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    fn finish_split(
        &mut self,
        axis: Axis,
        cwd: Option<PathBuf>,
        ssh: Option<rakit_core::ssh::Host>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(id) = self.spawn_session(cwd, ssh, window, cx) {
            let node = self.id();
            let tab = &mut self.tabs[self.active_tab];
            tab.layout.place(tab.active, id, false, axis, node);
            tab.active = id;
            tab.maximized = false;
            self.focus(id, window, cx);
        }
    }

    fn cycle_pane(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get_mut(self.active_tab) else {
            return;
        };
        let ids = tab.layout.panes();
        let Some(index) = ids.iter().position(|id| *id == tab.active) else {
            return;
        };
        let target = ids[(index as isize + delta).rem_euclid(ids.len() as isize) as usize];
        tab.active = target;
        self.focus(target, window, cx);
    }

    fn directional(
        &mut self,
        horizontal: bool,
        forward: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tabs.get_mut(self.active_tab) else {
            return;
        };
        if let Some(id) = tab.layout.adjacent(tab.active, horizontal, forward) {
            tab.active = id;
            self.focus(id, window, cx);
        }
    }

    pub fn request_quit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.closing {
            return;
        }
        // Note drafts are written before anything else is asked.
        if let Some((notes, _)) = &self.notes
            && !notes.update(cx, |notes, cx| notes.ready_to_quit(window, cx))
        {
            return;
        }
        if let Some(wait) = self.database.as_ref().and_then(|database| {
            database.update(cx, |database, cx| database.prepare_query_quit(cx))
        }) {
            self.closing = true;
            cx.spawn_in(window, async move |workspace, cx| {
                let _ = wait.recv().await;
                let _ = workspace.update_in(cx, |workspace, window, cx| {
                    workspace.closing = false;
                    workspace.request_quit(window, cx);
                });
            })
            .detach();
            return;
        }
        let has_query_drafts = self
            .database
            .as_ref()
            .is_some_and(|database| database.read(cx).has_query_drafts(cx));
        let has_resolutions = self
            .git
            .as_ref()
            .is_some_and(|git| git.read(cx).has_unsaved_resolution());
        if !has_query_drafts
            && !has_resolutions
            && !self
                .views
                .values()
                .any(|view| view.preview.read(cx).has_drafts(cx))
        {
            self.finish_quit(cx);
            return;
        }
        self.closing = true;
        let answer = crate::ui::confirm_destructive(
            window,
            "Quit with unsaved file changes?",
            "Unsaved file edits will be discarded.",
            "Discard edits and quit",
            cx,
        );
        cx.spawn(async move |workspace, cx| {
            let confirm = answer.await;
            let _ = workspace.update(cx, |workspace, cx| {
                if confirm {
                    workspace.finish_quit(cx);
                } else {
                    workspace.closing = false;
                }
            });
        })
        .detach();
    }

    fn finish_quit(&mut self, cx: &mut Context<Self>) {
        self.persist();
        self.persist_ui(cx);
        self.closing = true;
        let sessions = self.sessions.borrow_mut().shutdown(cx);
        let ssh = self
            .ssh
            .as_ref()
            .map(|vault| vault.update(cx, ssh::Vault::shutdown));
        // Start cleanup before GPUI applies its short application-quit deadline.
        let settings = crate::settings_writer::flush();
        cx.spawn(async move |_, cx| {
            settings.await;
            sessions.await;
            if let Some(ssh) = ssh {
                ssh.await;
            }
            cx.update(|cx| cx.quit());
        })
        .detach();
    }

    /// Ask before closing sessions with running commands or unsaved file edits.
    fn request_close(&mut self, whole_tab: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(self.active_tab) else {
            window.remove_window();
            return;
        };
        let pane = (!whole_tab).then_some(tab.active);
        self.request_close_in(tab.id, pane, window, cx);
    }

    /// Close one pane of a tab, or all of it, without selecting it first.
    fn request_close_in(
        &mut self,
        tab: u32,
        pane: Option<EntityId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.closing || self.rename.is_some() {
            return;
        }
        let Some(index) = self.index_of(tab) else {
            return;
        };
        let whole_tab = pane.is_none();
        let ids = pane.map_or_else(|| self.tabs[index].layout.panes(), |id| vec![id]);
        let busy = ids
            .iter()
            .any(|id| self.views[id].pane.read(cx).session_busy());
        let drafts = ids
            .iter()
            .any(|id| self.views[id].preview.read(cx).has_drafts(cx));
        if !busy && !drafts {
            self.close(&ids, whole_tab, window, cx);
            return;
        }
        self.closing = true;
        let (title, detail, action) = if drafts {
            (
                "Close with unsaved file changes?",
                if busy {
                    "Unsaved edits will be discarded and running sessions will stop."
                } else {
                    "Unsaved file edits will be discarded."
                }
                .to_owned(),
                "Discard edits and close",
            )
        } else if whole_tab {
            (
                t("Close tab with running sessions?"),
                tf(
                    "Stops {0} sessions, including commands and SSH.",
                    &[&ids.len().to_string()],
                ),
                t("Stop processes and close tab"),
            )
        } else {
            (
                t("Close running terminal session?"),
                t("Stops the running command or SSH connection.").to_owned(),
                t("Stop processes and close session"),
            )
        };
        let answer = crate::ui::confirm_destructive(window, title, &detail, action, cx);
        cx.spawn_in(window, async move |this, cx| {
            let confirmed = answer.await;
            let _ = this.update_in(cx, |workspace, window, cx| {
                workspace.closing = false;
                if !confirmed {
                    return;
                }
                // A pane added while asking is asked about again.
                let changed = whole_tab
                    && workspace
                        .index_of(tab)
                        .is_some_and(|index| workspace.tabs[index].layout.panes() != ids);
                if changed {
                    workspace.request_close_in(tab, None, window, cx);
                } else {
                    workspace.close(&ids, whole_tab, window, cx);
                }
            });
        })
        .detach();
    }

    fn retire_panes(&mut self, ids: &[EntityId], cx: &mut Context<Self>) {
        for id in ids {
            self.views.remove(id);
        }
        self.sync_dashboard(cx);
        let mut sessions = self.sessions.borrow_mut();
        for id in ids {
            // A closed pane's grid and blocks are large.
            crate::memory::release_after(std::time::Duration::from_secs(1), cx);
            if let Some(worker) = sessions.active.remove(id) {
                worker.stop();
                sessions
                    .retired
                    .push((*id, cx.background_spawn(async move { worker.join() })));
            }
        }
    }

    fn close(
        &mut self,
        ids: &[EntityId],
        whole_tab: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(index) = self.tabs.iter().position(|tab| {
            let panes = tab.layout.panes();
            ids.iter().all(|id| panes.contains(id)) && (!whole_tab || panes.len() == ids.len())
        }) else {
            return;
        };
        if ids.len() == self.tabs[index].layout.panes().len() {
            let snapshot = self.tab_project(index, cx);
            if self.recently_closed.len() == 16 {
                self.recently_closed.remove(0);
            }
            self.recently_closed.push(snapshot);
        }
        self.retire_panes(ids, cx);
        let tab = &mut self.tabs[index];
        if let Some(layout) = tab.layout.remove(ids) {
            if ids.contains(&tab.active) {
                tab.active = layout.panes()[0];
            }
            tab.layout = layout;
            tab.maximized = false;
            let remaining = tab.layout.panes();
            if let [only] = remaining[..] {
                self.set_scroll_linked(only, false, cx);
            }
        } else {
            self.tabs.remove(index);
            let turn = self.closed_tab.map_or(0, |(_, turn, _)| turn + 1);
            self.closed_tab = Some((index, turn, std::time::Instant::now()));
            if self.active_tab > index {
                self.active_tab -= 1;
            }
            self.active_tab = self.active_tab.min(self.tabs.len().saturating_sub(1));
        }
        self.refresh_agents(cx);
        if let Some(tab) = self.tabs.get(self.active_tab) {
            self.focus(tab.active, window, cx);
        } else {
            self.explorer.update(cx, |explorer, cx| {
                explorer.timeline_pane = None;
                explorer.preview = cx.new(crate::preview::PreviewGroup::new);
            });
            self.persist();
            cx.notify();
            // Hiding the application would hide the floating terminal too.
            if self.floating_pane().is_some() {
                window.minimize_window();
            } else {
                cx.hide();
            }
        }
    }
}

/// Whether a floating terminal is open, for code that would hide the app.
#[cfg(target_os = "macos")]
pub fn floating_is_open(cx: &mut App) -> bool {
    floating::is_open(cx)
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !cx.has_active_drag() {
            self.pane_drag = None;
            self.divider = None;
            self.file_drag = false;
            self.file_zone = None;
            self.tab_drag = None;
            self.tab_autoscroll = None;
        }
        // A dragged divider is written once, when it is released.
        if self.divider.is_none() {
            self.persist();
            self.persist_ui(cx);
        }
        let revealed = (self.active_tab, self.tabs.len());
        if self.revealed != revealed {
            self.revealed = revealed;
            self.tab_scroll.scroll_to_item(self.active_tab);
        }
        if self.ssh_page.is_some_and(|over| over != self.ssh_anchor()) {
            self.hide_ssh(window, cx);
        }
        let theme = Prefs::get(cx).theme;
        let vertical = Prefs::get(cx).settings.vertical_tabs;
        let preview = self.explorer.read(cx).preview.clone();
        // The preview and Git Changes offer "Send to agent" only while one can take it.
        let agent = self.agent_host(cx);
        if let Some(git) = &self.git {
            git.update(cx, |git, _| git.agent = agent.clone());
        }
        preview.update(cx, |preview, cx| preview.set_agent(agent, cx));
        let panel = self.panel(cx).unwrap_or_else(|| {
            div()
                .flex_1()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(12.))
                .text_color(rgb(theme.text))
                .child(crate::icons::icon("terminal", 30., theme.muted))
                .child(t("Your terminal is ready."))
                .child(
                    div()
                        .id("empty-new-tab")
                        .px(px(12.))
                        .py(px(7.))
                        .rounded(px(5.))
                        .cursor_pointer()
                        .bg(rgb(theme.accent))
                        .text_color(rgb(theme.terminal.background))
                        .child(t("New terminal tab"))
                        .on_click(cx.listener(|this, _, window, cx| this.new_tab(window, cx))),
                )
                .into_any_element()
        });
        let terminals = self.dashboard.is_none()
            && !self.network_visible
            && !self.notes_visible
            && !self.database_visible
            && !self.monitor_visible
            && !self.docker_visible
            && self.ssh_page.is_none();
        // Opening another page ends Zen Mode.
        if !terminals {
            self.zen = None;
        }
        let zen = self.zen.is_some();
        let terminal_shortcuts = terminals
            && self.settings.is_none()
            && self.palette.is_none()
            && self.git.is_none()
            && self.rename.is_none();
        let shield = self.drag_shield(cx);
        self.explorer_slot.set(self.explorer_visible);
        div()
            .when(terminal_shortcuts, |workspace| {
                workspace.key_context(TERMINAL_CONTEXT)
            })
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .bg(Prefs::get(cx).frame_fill(theme.frame))
            .on_drag_move(cx.listener(
                |this, _: &DragMoveEvent<crate::preview::DraggedFileTab>, _, cx| {
                    this.file_drag = true;
                    this.file_zone = None;
                    cx.notify();
                },
            ))
            // Before the panes and tabs report where a dragged pane is.
            .on_drag_move(
                cx.listener(|this, event: &DragMoveEvent<panes::DragPane>, _, cx| {
                    let source = event.drag(cx).0;
                    this.pane_dragged(source);
                    cx.notify();
                }),
            )
            .on_drop(cx.listener(|this, _: &panes::DragPane, window, cx| {
                this.pane_over_tab_strip(
                    window.mouse_position(),
                    Prefs::get(cx).settings.vertical_tabs,
                );
                this.finish_pane_drag(window, cx)
            }))
            .map(|root| {
                #[cfg(target_os = "linux")]
                let root = root
                    .on_modifiers_changed(crate::quake::modifiers)
                    .capture_key_up(cx.listener(|this, event: &KeyUpEvent, _, _| {
                        if !event.keystroke.modifiers.platform
                            || this.held_shortcut.as_ref() == Some(&event.keystroke.key)
                        {
                            this.held_shortcut = None;
                        }
                    }));
                root
            })
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                #[cfg(target_os = "linux")]
                {
                    if crate::notes::native_menu::key(&event.keystroke.key, cx) {
                        cx.stop_propagation();
                        return;
                    }
                    let key = &event.keystroke;
                    let previous = this.held_shortcut.take();
                    if key.modifiers.platform {
                        this.held_shortcut = Some(key.key.clone());
                    }
                    if key.modifiers.platform
                        && (event.is_held || previous.as_ref() == Some(&key.key))
                    {
                        cx.stop_propagation();
                        return;
                    }
                }
                if event.keystroke.key == "escape" && this.cancel_drag(window, cx) {
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|this, _: &Escape, window, cx| {
                if this.cancel_drag(window, cx) {
                    cx.stop_propagation();
                }
            }))
            .on_action(cx.listener(|this, _: &OpenWorkspaceMenu, window, cx| {
                if !this.ignores_shortcut(cx) {
                    this.leave_zen(window, cx);
                    this.toggle_app_menu(window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &ReopenTab, window, cx| this.reopen_tab(window, cx)))
            .on_action(cx.listener(|this, _: &NewTab, window, cx| this.new_tab(window, cx)))
            .on_action(
                cx.listener(|this, _: &ToggleExplorer, window, cx| {
                    this.toggle_explorer(window, cx)
                }),
            )
            .on_action(cx.listener(|this, _: &OpenAiSettings, window, cx| {
                this.open_settings(window, cx);
                if let Some((panel, _)) = &this.settings {
                    panel.update(cx, |panel, cx| panel.show("AI", "", None, cx));
                }
            }))
            .on_action(cx.listener(|this, _: &OpenSettings, window, cx| {
                if !this.ignores_shortcut(cx) {
                    this.open_settings(window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &OpenSystemMonitor, window, cx| {
                if !this.ignores_shortcut(cx) {
                    if this.monitor_visible {
                        this.close_monitor(window, cx);
                    } else {
                        this.open_monitor(window, cx);
                    }
                }
            }))
            .on_action(cx.listener(|this, _: &OpenAgentDashboard, window, cx| {
                if !this.ignores_shortcut(cx) {
                    if this.dashboard.is_some() {
                        this.close_dashboard(window, cx);
                    } else {
                        this.open_dashboard(window, cx);
                    }
                }
            }))
            .on_action(cx.listener(|this, _: &OpenNetwork, window, cx| {
                if this.ignores_shortcut(cx) {
                } else if this.network_visible {
                    this.close_network(window, cx);
                } else {
                    this.open_network(window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &OpenDocker, window, cx| {
                if this.ignores_shortcut(cx) {
                } else if this.docker_visible {
                    this.close_docker(window, cx);
                } else {
                    this.open_docker(window, cx);
                }
            }))
            // Host actions from outside Network Tools, such as the SSH host list.
            .on_action(
                cx.listener(|this, action: &crate::network::OpenHost, window, cx| {
                    this.open_network(window, cx);
                    this.network
                        .0
                        .clone()
                        .update(cx, |tools, cx| tools.open_host(action, window, cx));
                }),
            )
            .on_action(cx.listener(|this, _: &OpenSsh, window, cx| {
                // ⌥3 toggles, as in RaKit.
                if this.ignores_shortcut(cx) {
                } else if this.ssh_page.is_some() {
                    this.close_ssh(window, cx)
                } else {
                    this.open_ssh(window, cx)
                }
            }))
            .on_action(cx.listener(|this, _: &OpenDatabase, window, cx| {
                // ⌥4 toggles, as in RaKit.
                if this.ignores_shortcut(cx) {
                } else if this.database_visible {
                    this.close_database(window, cx)
                } else {
                    this.open_database(window, cx)
                }
            }))
            .on_action(cx.listener(|this, _: &OpenNotes, window, cx| {
                // ⌥2 toggles, as in RaKit.
                if this.ignores_shortcut(cx) {
                } else if this.notes_visible {
                    this.close_notes(window, cx)
                } else {
                    this.open_notes(window, cx)
                }
            }))
            .on_action(cx.listener(|this, _: &SaveCommand, window, cx| {
                let command = this
                    .tabs
                    .get(this.active_tab)
                    .and_then(|tab| this.views[&tab.active].pane.read(cx).search_selection(cx));
                let Some(command) = command else {
                    // The file preview saves on the same keys.
                    cx.propagate();
                    return;
                };
                this.open_palette(">", window, cx);
                if let Some((palette, _)) = &this.palette {
                    palette.update(cx, |palette, cx| palette.save_command(command, window, cx));
                }
            }))
            .on_action(cx.listener(|_, _: &StickyAll, _, cx| prefs::toggle_sticky_headers(cx)))
            .on_action(
                cx.listener(|this, _: &ShowFiles, window, cx| {
                    this.show_explorer(false, window, cx)
                }),
            )
            .on_action(cx.listener(|this, _: &GlobalSearch, window, cx| {
                this.show_explorer(true, window, cx)
            }))
            .on_action(cx.listener(|this, _: &HiddenFiles, _, cx| {
                this.explorer
                    .update(cx, |explorer, cx| explorer.toggle_hidden(cx))
            }))
            .on_action(cx.listener(|this, _: &TogglePreview, window, cx| {
                let preview = this.explorer.read(cx).preview.clone();
                if !preview.update(cx, |preview, cx| preview.toggle_visible(window, cx)) {
                    this.focus_active(window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &ToggleGit, window, cx| this.toggle_git(window, cx)))
            .on_action(cx.listener(|this, _: &ClosePane, window, cx| {
                if !this.close_in_page(window, cx) {
                    this.request_close(false, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &CloseTab, window, cx| {
                if !this.close_in_page(window, cx) {
                    this.request_close(true, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &NextTab, window, cx| this.cycle_tab(1, window, cx)))
            .on_action(
                cx.listener(|this, _: &PreviousTab, window, cx| this.cycle_tab(-1, window, cx)),
            )
            .on_action(cx.listener(|this, _: &SplitRight, window, cx| {
                this.split(Axis::Horizontal, window, cx)
            }))
            .on_action(
                cx.listener(|this, _: &SplitDown, window, cx| {
                    this.split(Axis::Vertical, window, cx)
                }),
            )
            .on_action(cx.listener(|this, _: &NextPane, window, cx| this.cycle_pane(1, window, cx)))
            .on_action(
                cx.listener(|this, _: &PreviousPane, window, cx| this.cycle_pane(-1, window, cx)),
            )
            .on_action(cx.listener(|this, _: &FocusLeft, window, cx| {
                this.directional(true, false, window, cx)
            }))
            .on_action(cx.listener(|this, _: &FocusRight, window, cx| {
                this.directional(true, true, window, cx)
            }))
            .on_action(cx.listener(|this, _: &FocusUp, window, cx| {
                this.directional(false, false, window, cx)
            }))
            .on_action(cx.listener(|this, _: &FocusDown, window, cx| {
                this.directional(false, true, window, cx)
            }))
            .on_action(cx.listener(|this, action: &SaveRunbook, window, cx| {
                this.open_notes(window, cx);
                if let Some((notes, _)) = &this.notes {
                    notes.update(cx, |notes, cx| notes.review_runbook(&action.0, window, cx));
                }
            }))
            .on_action(cx.listener(|this, action: &SaveBlockCommand, window, cx| {
                this.open_palette(">", window, cx);
                if let Some((palette, _)) = &this.palette {
                    let command = action.0.clone();
                    palette.update(cx, |palette, cx| palette.save_command(command, window, cx));
                }
            }))
            .on_action(cx.listener(|this, action: &PreviewPath, window, cx| {
                if let Some(pane) = this
                    .tabs
                    .get(this.active_tab)
                    .and_then(|tab| this.views.get(&tab.active))
                    .map(|view| view.pane.read(cx))
                    .filter(|pane| pane.in_ssh())
                {
                    if let Some(target) = pane.remote_tools() {
                        let saved = this
                            .tabs
                            .get(this.active_tab)
                            .and_then(|tab| this.views.get(&tab.active))
                            .is_some_and(|view| view.ssh.is_some());
                        this.explorer.update(cx, |explorer, cx| {
                            explorer.set_remote_root(Some(target), saved, window, cx);
                            explorer.open_file(action.0.clone(), window, cx);
                        });
                    }
                    return;
                }
                let root = this
                    .current_cwd(cx)
                    .and_then(|cwd| cwd.into_os_string().into_string().ok());
                if let Some(root) = root {
                    let path = action.0.clone();
                    let preview = this.explorer.read(cx).preview.clone();
                    preview.update(cx, |preview, cx| preview.open(root, path, window, cx));
                }
            }))
            .on_action(cx.listener(|this, action: &SelectTab, window, cx| {
                this.select_tab(action.0, window, cx)
            }))
            .on_action(cx.listener(|_, _: &FontIncrease, _, cx| prefs::step_font_size(1, cx)))
            .on_action(cx.listener(|_, _: &FontDecrease, _, cx| prefs::step_font_size(-1, cx)))
            .on_action(cx.listener(|this, _: &ClearTerminal, _, cx| {
                if let Some(tab) = this.tabs.get(this.active_tab) {
                    this.views[&tab.active]
                        .pane
                        .update(cx, |pane, cx| pane.clear(cx));
                }
            }))
            .on_action(cx.listener(|this, action: &Blocks, window, cx| {
                if action.0 == BlockCommand::Timeline {
                    return this.show_timeline(window, cx);
                }
                if let Some(tab) = this.tabs.get(this.active_tab) {
                    this.views[&tab.active]
                        .pane
                        .update(cx, |pane, cx| pane.block_command(action.0, window, cx));
                }
            }))
            .on_action(cx.listener(|this, _: &FindTerminal, window, cx| {
                if let Some(tab) = this.tabs.get(this.active_tab) {
                    this.views[&tab.active]
                        .pane
                        .update(cx, |pane, cx| pane.toggle_find(window, cx));
                }
            }))
            .on_action(cx.listener(|this, _: &FocusComposer, window, cx| {
                if let Some(tab) = this.tabs.get(this.active_tab) {
                    this.views[&tab.active]
                        .pane
                        .read(cx)
                        .composer_focus(cx)
                        .focus(window, cx);
                } else {
                    this.new_tab(window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &Maximize, _, cx| this.toggle_maximize(cx)))
            .on_action(cx.listener(|this, _: &SyncScroll, _, cx| this.toggle_scroll_sync(cx)))
            .on_action(cx.listener(|this, _: &ToggleFloating, window, cx| {
                if !this.ignores_shortcut(cx) {
                    this.toggle_floating(window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &ToggleZen, window, cx| {
                if !this.ignores_shortcut(cx) {
                    this.toggle_zen(window, cx);
                }
            }))
            .on_action(
                cx.listener(|this, _: &OpenPalette, window, cx| this.open_palette("", window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &OpenFiles, window, cx| this.open_palette("@", window, cx)),
            )
            .on_action(cx.listener(|this, _: &OpenSavedCommands, window, cx| {
                this.open_palette(">", window, cx)
            }))
            .child(if zen {
                self.zen_bar(window, cx)
            } else {
                self.title_bar(vertical, window, cx)
            })
            .child({
                let frame = Prefs::get(cx).frame_fill(theme.frame);
                // Everything under the title bar sits in cards on the frame.
                let content = div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .gap(px(ui::GAP))
                    .px(px(ui::GAP))
                    .pb(px(ui::GAP));
                if self.dashboard.is_some() {
                    content.child(ui::card(self.dashboard_page(window, cx), frame).flex_1())
                } else if terminals {
                    let explorer_handle = self
                        .explorer_visible
                        .then(|| self.explorer.read(cx).handle(theme))
                        .filter(|_| !zen);

                    let vertical = vertical && !zen;
                    content
                        .children(vertical.then(|| ui::card(self.tab_rail(cx), frame).flex_none()))
                        .children(
                            (vertical && !Prefs::get(cx).settings.vertical_tabs_collapsed)
                                .then(|| self.rail_handle(theme)),
                        )
                        .children((!zen && self.explorer_slot.present()).then(|| {
                            let width = self.explorer.read(cx).width();
                            let card = ui::card(self.explorer.clone(), frame)
                                .debug_selector(|| "explorer-card".into());
                            self.explorer_slot.wrap(card, width, ui::GAP)
                        }))
                        .children(explorer_handle)
                        .child(
                            div()
                                .relative()
                                .flex()
                                .flex_1()
                                .min_w_0()
                                .min_h_0()
                                .child(panel)
                                .children(shield),
                        )
                } else {
                    let page = div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .min_h_0()
                        .children(self.network_visible.then(|| self.network.0.clone()))
                        .children(
                            self.monitor
                                .as_ref()
                                .filter(|_| self.monitor_visible)
                                .map(|(monitor, _)| monitor.clone()),
                        )
                        .children(self.ssh_page.and(self.ssh.clone()));
                    // Notes, Database and Docker draw their own cards.
                    match self.notes.as_ref().filter(|_| self.notes_visible) {
                        Some((notes, _)) => content.child(notes.clone()),
                        None => match self.database.as_ref().filter(|_| self.database_visible) {
                            Some(database) => content.child(database.clone()),
                            None => match self.docker.as_ref().filter(|_| self.docker_visible) {
                                Some((docker, _)) => content.child(docker.clone()),
                                None => content.child(ui::card(page, frame).flex_1()),
                            },
                        },
                    }
                }
            })
            .children(self.popup_menu(window, cx))
            .children(self.git.clone())
            .children(self.palette.as_ref().map(|(palette, _)| palette.clone()))
            .children(self.settings.as_ref().map(|(panel, _)| panel.clone()))
            .children(self.rename_dialog(window, cx))
            .map(|root| {
                #[cfg(target_os = "linux")]
                let root = root.children(crate::notes::native_menu::render(cx));
                root
            })
            .children(self.error.map(|error| {
                div()
                    .px_2()
                    .text_sm()
                    .text_color(rgb(theme.warning))
                    .child(t(error))
            }))
    }
}

#[cfg(test)]
mod notification_tests {
    use super::finished_title;
    use std::time::Duration;

    #[test]
    fn long_command_notices_require_the_setting_and_duration() {
        let long = Duration::from_secs(30);
        let short = Duration::from_millis(29_999);
        assert_eq!(finished_title(false, 30, long, 0), None);
        assert_eq!(finished_title(true, 30, short, 1), None);
        assert_eq!(finished_title(true, 30, long, 0), Some("Command completed"));
        assert_eq!(finished_title(true, 30, long, 1), Some("Command failed"));
    }
}
