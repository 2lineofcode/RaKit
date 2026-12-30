//! The Docker page. All CLI work runs in the background; hiding stops reads and closing also cancels changes.

mod actions;
mod compose;
mod containers;
mod detail;
mod file;
mod images;
mod lifecycle;
mod logs;
mod pull;
mod refresh;
mod render;
mod resources;
mod structure;
#[cfg(test)]
pub(crate) mod tests;

use crate::{
    dropdown::{Dropdown, Picked},
    network::port_scan::ScanJob,
    workspace::ClosePane,
};
use gpui::{prelude::*, *};
use gpui_kit::component::input::{Escape, InputEvent, InputState};
// Named, so gpui's `Context` and `Image` stay unambiguous.
use rakit_core::{
    docker::{
        self, Action, ComposeVerb, Container, Docker, Network, Port, Project, State, Stats, Verb,
        Version, Volume,
    },
    i18n::{t, tf, translate},
};
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::{Arc, Mutex, atomic::Ordering},
    time::Duration,
};

pub(crate) const CONTEXT: &str = "Docker";
actions!(docker, [ToggleSidebar]);

/// How long rows that just appeared keep their staggered entrance.
const ENTRANCE: Duration = Duration::from_millis(520);
const REFRESH: Duration = Duration::from_secs(5);
const LOG_TAIL: usize = 500;

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Tab {
    Dashboard,
    Containers,
    Compose,
    Images,
    Volumes,
    Networks,
}

const TABS: [(Tab, &str, &str); 6] = [
    (Tab::Dashboard, "docker-overview", "Dashboard"),
    (Tab::Containers, "docker-container", "Containers"),
    (Tab::Compose, "docker-compose", "Compose"),
    (Tab::Images, "docker-layers", "Images"),
    (Tab::Volumes, "docker-volume", "Volumes"),
    (Tab::Networks, "docker-network", "Networks"),
];

/// A shell to open in a terminal tab.
pub(crate) struct OpenShell {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub title: String,
}
impl EventEmitter<OpenShell> for DockerView {}

pub(crate) struct Close;
impl EventEmitter<Close> for DockerView {}

#[derive(Default)]
struct Data {
    version: Option<Version>,
    host: Option<(u32, u64)>,
    containers: Vec<Container>,
    images: Vec<docker::Image>,
    volumes: Vec<Volume>,
    /// Measured once a visit, as the daemon walks the disk for them.
    volume_sizes: HashMap<String, String>,
    networks: Vec<Network>,
    /// Why a Compose project cannot be run, by name.
    projects: HashMap<String, Option<String>>,
}

/// The pull's job, its latest line, and the repaint ticker.
type Pull = (ScanJob<()>, Arc<Mutex<String>>, Task<()>);

#[derive(Clone, Copy, PartialEq)]
enum Sort {
    Name,
    Status,
    Cpu,
    Memory,
    Newest,
}
const SORTS: [(Sort, &str); 5] = [
    (Sort::Name, "Name"),
    (Sort::Status, "Status"),
    (Sort::Cpu, "CPU"),
    (Sort::Memory, "Memory"),
    (Sort::Newest, "Newest"),
];
const FILTERS: [&str; 4] = ["All states", "Running", "Paused", "Stopped"];

struct Inspect {
    title: String,
    lines: Arc<Vec<SharedString>>,
    scroll: UniformListScrollHandle,
}

enum Overlay {
    None,
    Logs(Box<logs::Logs>),
    Inspect(Inspect),
}

pub(crate) struct DockerView {
    /// Replaces the CLI that would be found, for tests.
    program: Option<PathBuf>,
    pub(crate) tab: Tab,
    /// The page is open. Changes and pulls live this long.
    open: bool,
    /// Open and on screen. Polling and log following live this long.
    active: bool,
    focus: FocusHandle,
    docker: Option<Docker>,
    contexts: Vec<docker::Context>,
    context: Option<docker::Context>,
    selected_context: Option<String>,
    data: Option<Data>,
    problem: Option<docker::Error>,
    stats: HashMap<String, Stats>,
    refresh: Option<ScanJob<()>>,
    refresh_timer: Option<Task<()>>,
    refresh_again: bool,
    sampling: Option<ScanJob<()>>,
    stats_timer: Option<Task<()>>,
    /// The change in progress and what it is called.
    action: Option<(ScanJob<()>, String)>,
    pull: Option<Pull>,
    pull_status: Option<String>,
    inspecting: Option<ScanJob<()>>,
    /// Bumped with the page or context, so late results of changes are dropped.
    generation: u64,
    /// The same for reads, which also stop while the window is hidden.
    reads: u64,
    notice: Option<String>,
    search: Option<(Entity<InputState>, Subscription)>,
    reference: Option<(Entity<InputState>, Subscription)>,
    contexts_menu: Entity<Dropdown>,
    filter: Entity<Dropdown>,
    sort: Entity<Dropdown>,
    expanded_projects: HashSet<String>,
    toasts: crate::ui::Toasts,
    /// The section list on the left shows icons only.
    mini: bool,
    daemon_folded: bool,
    daemon_slot: crate::motion::Slot,
    sidebar_width: crate::motion::Widen,
    project_tabs: crate::ui::Slide,
    container_tabs: crate::ui::Slide,
    /// What is on screen, and since when, for the staggered entrance.
    entered: (String, std::time::Instant, usize),
    /// The project or repository just unfolded.
    unfolded: Option<(String, std::time::Instant)>,
    /// The container whose page is open.
    selected: Option<String>,
    /// All, running or stopped on the Compose page.
    compose_filter: usize,
    /// The state the Dashboard list is narrowed to.
    dashboard_filter: usize,
    menu: Option<compose::RowMenu>,
    /// Images selected for removal, by reference.
    picked: HashSet<String>,
    /// All, in use or unused on the Images page.
    image_filter: usize,
    folded_repositories: HashSet<String>,
    /// The reference field on the Images page shows.
    pull_open: bool,
    overlay: Overlay,
    page: detail::Page,
    _subscriptions: Vec<Subscription>,
}

impl DockerView {
    pub(crate) fn new(program: Option<PathBuf>, cx: &mut Context<Self>) -> Self {
        let contexts_menu = cx.new(|cx| Dropdown::new(vec!["Context"], "Docker context", 180., cx));
        let filter = cx.new(|cx| Dropdown::new(FILTERS.to_vec(), "Status", 130., cx));
        let sort = cx.new(|cx| Dropdown::new(SORTS.map(|s| s.1).to_vec(), "Sort", 120., cx));
        let subscriptions = vec![
            cx.subscribe(&contexts_menu, |view, _, picked: &Picked, cx| {
                if let Some(context) = view.contexts.get(picked.0) {
                    view.choose_context(context.name.clone(), cx);
                }
            }),
            cx.subscribe(&filter, |_, _, _: &Picked, cx| cx.notify()),
            cx.subscribe(&sort, |_, _, _: &Picked, cx| cx.notify()),
            cx.on_app_quit(|view, _| {
                let waiting = view.stop_work();
                async move {
                    for finished in waiting {
                        let _ = finished.recv().await;
                    }
                }
            }),
        ];
        Self {
            program,
            tab: Tab::Dashboard,
            open: false,
            active: false,
            focus: cx.focus_handle(),
            docker: None,
            contexts: vec![],
            context: None,
            selected_context: None,
            data: None,
            problem: None,
            stats: HashMap::new(),
            refresh: None,
            refresh_timer: None,
            refresh_again: false,
            sampling: None,
            stats_timer: None,
            action: None,
            pull: None,
            pull_status: None,
            inspecting: None,
            generation: 0,
            reads: 0,
            notice: None,
            search: None,
            reference: None,
            contexts_menu,
            filter,
            sort,
            expanded_projects: HashSet::new(),
            toasts: Default::default(),
            mini: false,
            daemon_folded: false,
            daemon_slot: Default::default(),
            sidebar_width: Default::default(),
            project_tabs: Default::default(),
            container_tabs: Default::default(),
            entered: (String::new(), std::time::Instant::now(), 0),
            unfolded: None,
            selected: None,
            compose_filter: 0,
            dashboard_filter: 0,
            menu: None,
            picked: HashSet::new(),
            image_filter: 0,
            folded_repositories: HashSet::new(),
            pull_open: false,
            overlay: Overlay::None,
            page: Default::default(),
            _subscriptions: subscriptions,
        }
    }

    pub(crate) fn focus_handle(&self) -> FocusHandle {
        self.focus.clone()
    }

    fn show_tab(&mut self, tab: Tab, window: &mut Window, cx: &mut Context<Self>) {
        self.leave_page();
        self.menu = None;
        self.picked.clear();
        if self.tab != tab {
            self.tab = tab;
            if let Some((search, _)) = &self.search {
                search.update(cx, |search, cx| search.set_value("", window, cx));
            }
            self.refresh(cx);
        }
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn remote(&self) -> bool {
        self.context
            .as_ref()
            .is_some_and(|context| !docker::local_endpoint(&context.endpoint))
    }

    /// "name (endpoint)", shown before every change.
    fn destination(&self) -> String {
        self.context.as_ref().map_or_else(String::new, |context| {
            format!("{} ({})", context.name, context.endpoint)
        })
    }

    fn busy(&self) -> bool {
        self.action.is_some()
    }

    fn context_name(&self) -> &str {
        self.context.as_ref().map_or("", |c| c.name.as_str())
    }

    fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let paged = self.opened().is_some() || self.opened_project().is_some();
        if self.menu.take().is_some() {
            cx.notify();
        } else if paged && !matches!(self.overlay, Overlay::Inspect(_)) {
            // One level up: a container returns to its project.
            if self.opened().is_some() && self.opened_project().is_some() {
                self.close_container(window, cx);
            } else {
                self.leave_page();
                self.focus.focus(window, cx);
                cx.notify();
            }
        } else if matches!(self.overlay, Overlay::None) {
            cx.emit(Close);
        } else {
            self.back(window, cx);
        }
    }

    fn clear_overlay(&mut self) {
        self.inspecting = None;
        self.overlay = Overlay::None;
    }

    fn back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.clear_overlay();
        self.focus.focus(window, cx);
        self.sample(cx);
        cx.notify();
    }

    fn input(
        slot: &mut Option<(Entity<InputState>, Subscription)>,
        placeholder: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        slot.get_or_insert_with(|| {
            let input = cx.new(|cx| InputState::new(window, cx).placeholder(t(placeholder)));
            let changed = cx.subscribe(&input, |_, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            });
            (input, changed)
        })
        .0
        .clone()
    }

    fn query(&self, cx: &App) -> String {
        self.search.as_ref().map_or_else(String::new, |(input, _)| {
            input.read(cx).value().trim().to_lowercase()
        })
    }

    /// The containers the list shows, filtered and sorted.
    fn visible_containers(&self, cx: &App) -> Vec<&Container> {
        let query = self.query(cx);
        let filter = self.filter.read(cx).selected;
        let sort = SORTS[self.sort.read(cx).selected.min(SORTS.len() - 1)].0;
        let mut rows: Vec<&Container> = self
            .data
            .iter()
            .flat_map(|data| &data.containers)
            .filter(|c| state_matches(filter, c.state))
            .filter(|c| {
                query.is_empty()
                    || [c.name.as_str(), &c.image, &c.id, &c.service]
                        .iter()
                        .any(|text| text.to_lowercase().contains(&query))
            })
            .collect();
        let stat = |c: &Container| self.stats.get(&c.id);
        rows.sort_by(|a, b| {
            match sort {
                Sort::Name => std::cmp::Ordering::Equal,
                Sort::Status => (a.state as u8).cmp(&(b.state as u8)),
                Sort::Cpu => stat(b)
                    .map_or(-1., |s| s.cpu)
                    .total_cmp(&stat(a).map_or(-1., |s| s.cpu)),
                Sort::Memory => stat(b).map(|s| s.memory).cmp(&stat(a).map(|s| s.memory)),
                Sort::Newest => b.created.cmp(&a.created),
            }
            .then_with(|| a.name.cmp(&b.name))
        });
        rows
    }
}

/// Whether a state passes the filter at this position in `FILTERS`.
fn state_matches(filter: usize, state: State) -> bool {
    match filter {
        1 => matches!(state, State::Running | State::Restarting),
        2 => state == State::Paused,
        3 => state == State::Stopped,
        _ => true,
    }
}

/// What went wrong, in the user's language where RaKit wrote the words.
fn describe(error: &docker::Error) -> String {
    let kind = match error {
        docker::Error::NotInstalled => "Docker is not installed.",
        docker::Error::DaemonDown(_) => "The Docker daemon is not running.",
        docker::Error::PermissionDenied(_) => "Permission to use Docker was denied.",
        docker::Error::Context(_) => "This Docker context is not available.",
        docker::Error::Cancelled => "Command cancelled.",
        docker::Error::Timeout => "Docker did not answer in time.",
        docker::Error::TooLarge => "Docker output exceeded the size limit.",
        docker::Error::Malformed => "Docker returned data RaKit cannot read.",
        docker::Error::Failed(_) => "Docker reported an error.",
    };
    match error.detail() {
        "" => t(kind).into(),
        detail if matches!(error, docker::Error::Failed(_)) => translate(detail),
        detail => format!("{} {}", t(kind), translate(detail)),
    }
}

impl DockerView {
    fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        self.mini = !self.mini;
        cx.notify();
    }

    /// Notes what is on screen, so that rows of something new arrive in turn.
    fn enter(&mut self, shown: String) {
        if self.entered.0 != shown {
            self.entered = (shown, std::time::Instant::now(), self.entered.2 + 1);
        }
    }

    /// Set while the rows of the page are still arriving.
    fn arriving(&self) -> Option<usize> {
        (self.entered.1.elapsed() < ENTRANCE).then_some(self.entered.2)
    }

    /// The same for the rows under something just unfolded.
    fn unfolding(&self) -> Option<String> {
        self.unfolded
            .as_ref()
            .filter(|(_, since)| since.elapsed() < ENTRANCE)
            .map(|(key, _)| key.clone())
    }
}

/// A row that fades up after the ones above it, while `turn` says it is new.
/// Lists drop rows that scroll away, so the entrance has to end.
fn arrive<E: Styled + IntoElement + 'static>(
    row: E,
    turn: Option<usize>,
    index: usize,
) -> AnyElement {
    use crate::motion::Motion as _;
    match turn {
        Some(turn) => row
            .row_in(("docker-row", turn * 10_000 + index), index)
            .into_any_element(),
        None => row.into_any_element(),
    }
}

impl Render for DockerView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = self.page(window, cx);
        div()
            .id("docker")
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .on_action(cx.listener(|view, _: &ToggleSidebar, _, cx| view.toggle_sidebar(cx)))
            .on_action(cx.listener(|view, _: &Escape, window, cx| view.escape(window, cx)))
            .on_action(cx.listener(|view, _: &ClosePane, window, cx| view.escape(window, cx)))
            .on_key_down(cx.listener(|view, event: &KeyDownEvent, _, cx| {
                view.key(event, cx);
            }))
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .child(body)
    }
}
