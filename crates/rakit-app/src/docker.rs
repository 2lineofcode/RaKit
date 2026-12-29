//! The Docker page. All CLI work runs in the background; leaving the page stops it.

mod compose;
mod containers;
mod detail;
mod file;
mod images;
mod logs;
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

struct Loaded {
    docker: Option<Docker>,
    contexts: Vec<docker::Context>,
    context: Option<docker::Context>,
    result: docker::Result<Data>,
}

/// Everything the page shows, read in one background pass.
fn load(
    program: Option<PathBuf>,
    selected: Option<String>,
    tab: Tab,
    // The first read also counts what the other tabs list, for the sidebar.
    first: bool,
    // Volumes already measured.
    measured: HashMap<String, String>,
    cancel: &std::sync::atomic::AtomicBool,
) -> Loaded {
    let mut loaded = Loaded {
        docker: None,
        contexts: vec![],
        context: None,
        result: Ok(Data::default()),
    };
    loaded.result = (|| {
        let base = Docker::new(match program {
            Some(program) => program,
            None => docker::find_executable()?,
        });
        loaded.contexts = base.contexts(cancel)?;
        let context = match &selected {
            Some(name) => loaded.contexts.iter().find(|c| &c.name == name),
            None => loaded.contexts.iter().find(|c| c.current),
        }
        .filter(|context| !context.endpoint.is_empty())
        .cloned()
        .ok_or_else(|| docker::Error::Context(selected.clone().unwrap_or_default()))?;
        let docker = base.with_context(&context.name)?;
        loaded.context = Some(context);
        loaded.docker = Some(docker.clone());
        let mut data = Data {
            version: Some(docker.version(cancel)?),
            containers: docker.containers(cancel)?,
            ..Data::default()
        };
        match tab {
            Tab::Dashboard => data.host = Some(docker.host(cancel)?),
            Tab::Images => data.images = docker.images(cancel)?,
            Tab::Volumes => {
                data.volumes = docker.volumes(cancel)?;
                // Details are extra: the list stands without them.
                let _ = docker.date_volumes(&mut data.volumes, cancel);
                data.volume_sizes = measured;
                if data
                    .volumes
                    .iter()
                    .any(|volume| !data.volume_sizes.contains_key(&volume.name))
                {
                    data.volume_sizes = docker.volume_sizes(cancel).unwrap_or_default();
                }
            }
            Tab::Networks => {
                data.networks = docker.networks(cancel)?;
                let _ = docker.detail_networks(&mut data.networks, cancel);
            }
            Tab::Compose => {}
            Tab::Containers => {}
        }
        // The container tree offers Start and Stop only for projects that can run.
        if matches!(tab, Tab::Dashboard | Tab::Containers | Tab::Compose) {
            for project in data.containers.iter().filter_map(|c| c.project.as_ref()) {
                data.projects
                    .entry(project.name.clone())
                    .or_insert_with(|| project.validate().err().map(|e| e.detail().to_owned()));
            }
        }
        if first {
            // A count that cannot be read must not take the page with it.
            if tab != Tab::Images {
                data.images = docker.images(cancel).unwrap_or_default();
            }
            if tab != Tab::Volumes {
                data.volumes = docker.volumes(cancel).unwrap_or_default();
            }
            if tab != Tab::Networks {
                data.networks = docker.networks(cancel).unwrap_or_default();
            }
        }
        hide_internal(&mut data);
        Ok(data)
    })();
    loaded
}

/// Leaves out Kiri's own builder with its state volume and image, as Kiri does,
/// so both apps count the same things.
fn hide_internal(data: &mut Data) {
    let (internal, containers): (Vec<Container>, _) = std::mem::take(&mut data.containers)
        .into_iter()
        .partition(|c| c.internal);
    data.containers = containers;
    for builder in internal {
        let state = format!("{}_state", builder.name);
        data.volumes.retain(|volume| volume.name != state);
        // Kept when something of the user's runs the same image.
        if !data
            .containers
            .iter()
            .any(|c| c.image_id == builder.image_id)
        {
            data.images.retain(|image| image.id != builder.image_id);
        }
    }
}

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
    collapsed_projects: HashSet<String>,
    toasts: crate::ui::Toasts,
    /// The section list on the left shows icons only.
    mini: bool,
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
            collapsed_projects: HashSet::new(),
            toasts: Default::default(),
            mini: false,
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

    pub(crate) fn set_state(&mut self, open: bool, visible: bool, cx: &mut Context<Self>) {
        let was_open = std::mem::replace(&mut self.open, open);
        let active = open && visible;
        if was_open && !open {
            self.active = false;
            self.stop_work();
        } else if self.active != active {
            self.active = active;
            if active {
                self.refresh(cx);
                if matches!(self.overlay, Overlay::Logs(_)) {
                    self.restart_logs(cx);
                }
            } else {
                self.stop_reads();
            }
        } else {
            return;
        }
        cx.notify();
    }

    /// Ends polling and log following.
    fn stop_reads(&mut self) -> Vec<async_channel::Receiver<()>> {
        self.reads += 1;
        let jobs = [
            self.refresh.take(),
            self.sampling.take(),
            self.inspecting.take(),
            self.page.job.take(),
        ];
        let mut waiting: Vec<_> = jobs.iter().flatten().map(ScanJob::finish).collect();
        self.refresh_timer = None;
        self.stats_timer = None;
        self.refresh_again = false;
        if let Overlay::Logs(logs) = &mut self.overlay {
            waiting.extend(logs.stop());
        }
        waiting
    }

    /// Cancels every child process and returns what signals that each is gone.
    fn stop_work(&mut self) -> Vec<async_channel::Receiver<()>> {
        self.generation += 1;
        let mut waiting = self.stop_reads();
        let jobs = [
            self.action.take().map(|(job, _)| job),
            self.pull.take().map(|(job, ..)| job),
        ];
        waiting.extend(jobs.iter().flatten().map(ScanJob::finish));
        self.pull_status = None;
        waiting
    }

    fn choose_context(&mut self, name: String, cx: &mut Context<Self>) {
        if self.context.as_ref().is_some_and(|c| c.name == name) && self.data.is_some() {
            return;
        }
        self.stop_work();
        self.collapsed_projects.clear();
        self.compose_filter = 0;
        self.dashboard_filter = 0;
        self.menu = None;
        self.picked.clear();
        self.image_filter = 0;
        self.folded_repositories.clear();
        self.selected_context = Some(name);
        self.docker = None;
        self.context = None;
        self.data = None;
        self.problem = None;
        self.notice = None;
        self.stats.clear();
        self.leave_page();
        self.refresh(cx);
        cx.notify();
    }

    fn show_tab(&mut self, tab: Tab, window: &mut Window, cx: &mut Context<Self>) {
        self.inspecting = None;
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

    pub(crate) fn refresh(&mut self, cx: &mut Context<Self>) {
        if !self.active {
            return;
        }
        if let Some(job) = &self.refresh {
            // Whatever is in flight may predate a change or show another tab.
            job.stop();
            self.refresh_again = true;
            return;
        }
        self.refresh_timer = None;
        let (job, finished) = ScanJob::new(());
        let cancel = job.cancel.clone();
        self.refresh = Some(job);
        let (program, selected, tab) = (
            self.program.clone(),
            self.selected_context.clone(),
            self.tab,
        );
        let reads = self.reads;
        let first = self.data.is_none();
        let measured = self
            .data
            .as_ref()
            .map(|data| data.volume_sizes.clone())
            .unwrap_or_default();
        let task = cx.background_spawn({
            let cancel = cancel.clone();
            async move {
                let _finished = finished;
                load(program, selected, tab, first, measured, &cancel)
            }
        });
        cx.spawn(async move |view, cx| {
            let loaded = task.await;
            let _ = view.update(cx, |view, cx| {
                if view.reads != reads || !view.active {
                    return;
                }
                // Read before the job goes: dropping it raises the flag.
                let cancelled = cancel.load(Ordering::Acquire);
                view.refresh = None;
                if std::mem::take(&mut view.refresh_again) || cancelled {
                    view.refresh(cx);
                    return;
                }
                view.apply(loaded, tab, cx);
                view.refresh_timer = Some(cx.spawn(async move |view, cx| {
                    cx.background_executor().timer(REFRESH).await;
                    let _ = view.update(cx, |view, cx| view.refresh(cx));
                }));
                view.sample(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn apply(&mut self, loaded: Loaded, tab: Tab, cx: &mut Context<Self>) {
        // A slow CLI reports no contexts at all. Keep the ones on screen.
        if matches!(loaded.result, Err(docker::Error::Timeout)) && self.data.is_some() {
            self.notice = Some(t("Docker did not answer in time.").into());
            return;
        }
        self.contexts = loaded.contexts;
        let names: Vec<SharedString> = self
            .contexts
            .iter()
            .map(|c| c.name.clone().into())
            .collect();
        let chosen = loaded
            .context
            .as_ref()
            .map(|c| c.name.clone())
            .or_else(|| self.selected_context.clone());
        let index = chosen
            .and_then(|name| self.contexts.iter().position(|c| c.name == name))
            .unwrap_or(0);
        self.contexts_menu.update(cx, |menu, cx| {
            menu.items = names;
            menu.selected = index;
            cx.notify();
        });
        self.context = loaded.context;
        self.docker = loaded.docker;
        match loaded.result {
            Ok(mut data) => {
                // Keep what other tabs read, so switching back is not empty.
                if let Some(old) = self.data.take() {
                    if tab != Tab::Dashboard {
                        data.host = old.host;
                    }
                    if tab != Tab::Images {
                        data.images = old.images;
                    }
                    if tab != Tab::Volumes {
                        data.volumes = old.volumes;
                        data.volume_sizes = old.volume_sizes;
                    }
                    if tab != Tab::Networks {
                        data.networks = old.networks;
                    }
                    if !matches!(tab, Tab::Dashboard | Tab::Containers | Tab::Compose) {
                        data.projects = old.projects;
                    }
                }
                let ids: HashSet<&str> = data.containers.iter().map(|c| c.id.as_str()).collect();
                self.stats.retain(|id, _| ids.contains(id.as_str()));
                if self.selected.as_deref().is_some_and(|id| !ids.contains(id)) {
                    self.selected = None;
                }
                self.collapsed_projects
                    .retain(|name| data.projects.contains_key(name));
                let references: HashSet<String> = data
                    .images
                    .iter()
                    .map(|image| image.reference())
                    .chain(data.volumes.iter().map(|volume| volume.name.clone()))
                    .chain(data.networks.iter().map(|network| network.id.clone()))
                    .collect();
                self.picked.retain(|picked| references.contains(picked));
                self.data = Some(data);
                self.problem = None;
            }
            // A slow daemon keeps the last list; anything else means it is gone.
            Err(docker::Error::Timeout) if self.data.is_some() => {
                self.notice = Some(t("Docker did not answer in time.").into());
            }
            Err(error) => {
                self.data = None;
                self.stats.clear();
                self.overlay = Overlay::None;
                self.problem = Some(error);
            }
        }
    }

    /// CPU and memory, on the tabs that show them, one sample at a time.
    fn sample(&mut self, cx: &mut Context<Self>) {
        let wanted = matches!(self.tab, Tab::Dashboard | Tab::Containers | Tab::Compose)
            && matches!(self.overlay, Overlay::None);
        let running = self
            .data
            .as_ref()
            .is_some_and(|data| data.containers.iter().any(|c| c.state != State::Stopped));
        if !self.active || self.sampling.is_some() || self.stats_timer.is_some() || !wanted {
            return;
        }
        if !running {
            self.stats.clear();
            return;
        }
        let Some(docker) = self.docker.clone() else {
            return;
        };
        let (job, finished) = ScanJob::new(());
        let cancel = job.cancel.clone();
        self.sampling = Some(job);
        let reads = self.reads;
        let task = cx.background_spawn(async move {
            let _finished = finished;
            docker.stats(&cancel)
        });
        cx.spawn(async move |view, cx| {
            let result = task.await;
            let _ = view.update(cx, |view, cx| {
                if view.reads != reads || !view.active {
                    return;
                }
                view.sampling = None;
                // Only what is listed, so totals leave out what is hidden.
                let listed: HashSet<&str> = view
                    .data
                    .iter()
                    .flat_map(|data| &data.containers)
                    .map(|c| c.id.as_str())
                    .collect();
                view.stats = result
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|stats| listed.contains(stats.id.as_str()))
                    .map(|stats| (stats.id.clone(), stats))
                    .collect();
                view.stats_timer = Some(cx.spawn(async move |view, cx| {
                    cx.background_executor().timer(REFRESH).await;
                    let _ = view.update(cx, |view, cx| {
                        view.stats_timer = None;
                        view.sample(cx);
                    });
                }));
                cx.notify();
            });
        })
        .detach();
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

    /// Asks first when the change destroys something or leaves this computer.
    fn request(
        &mut self,
        action: Action,
        title: String,
        verb: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy() || self.context.is_none() {
            return;
        }
        let requires_confirmation = matches!(
            action,
            Action::Container(Verb::Remove, _)
                | Action::RemoveImages(_)
                | Action::RunImage(_)
                | Action::RemoveVolumes(_)
                | Action::RemoveNetworks(_)
                | Action::Compose(..)
        );
        if !requires_confirmation && !self.remote() {
            self.perform(action, title, cx);
            return;
        }
        let mut detail = format!("{}: {}", t("Docker context"), self.destination());
        match &action {
            Action::Compose(_, project, _) => {
                detail.push_str(&format!("\n{}", project.directory));
                for file in &project.files {
                    detail.push_str(&format!("\n{file}"));
                }
            }
            Action::RemoveImages(references) => {
                for reference in references.iter().take(20) {
                    detail.push_str(&format!("\n{reference}"));
                }
            }
            Action::RunImage(_) => {
                detail.push_str(&format!(
                    "\n{}",
                    t("Starts a container with no ports, volumes or variables set.")
                ));
            }
            Action::RemoveVolumes(names) => {
                for name in names.iter().take(20) {
                    detail.push_str(&format!("\n{name}"));
                }
                detail.push_str(&format!("\n{}", t("The data in this volume is deleted.")));
            }
            _ => {}
        }
        let destructive_label = match &action {
            Action::Container(Verb::Stop, _) => Some("Stop Container"),
            Action::Container(Verb::Restart, _) => Some("Restart Container"),
            Action::Container(Verb::Remove, _) => Some("Remove Container"),
            Action::Compose(ComposeVerb::Stop, ..) => Some("Stop Compose Project"),
            Action::Compose(ComposeVerb::Restart, ..) => Some("Restart Compose Project"),
            Action::RemoveImages(ids) => Some(if ids.len() == 1 {
                "Remove Image"
            } else {
                "Remove Images"
            }),
            Action::RemoveVolumes(ids) => Some(if ids.len() == 1 {
                "Remove Volume"
            } else {
                "Remove Volumes"
            }),
            Action::RemoveNetworks(ids) => Some(if ids.len() == 1 {
                "Remove Network"
            } else {
                "Remove Networks"
            }),
            _ => None,
        };
        let answer = if let Some(label) = destructive_label {
            crate::ui::confirm_destructive(window, &title, &detail, t(label), cx)
        } else {
            let answer = window.prompt(
                PromptLevel::Warning,
                &title,
                Some(&detail),
                &[t("Cancel"), t(verb)],
                cx,
            );
            cx.spawn(async move |_, _| answer.await == Ok(1))
        };
        let generation = self.generation;
        cx.spawn(async move |view, cx| {
            if !answer.await {
                return;
            }
            let _ = view.update(cx, |view, cx| {
                // The answer is only good for the context it was asked about.
                if view.generation == generation && view.open {
                    view.perform(action, title, cx);
                }
            });
        })
        .detach();
    }

    fn perform(&mut self, action: Action, title: String, cx: &mut Context<Self>) {
        let (Some(docker), Some(context)) = (self.docker.clone(), self.context.clone()) else {
            return;
        };
        if self.busy() {
            return;
        }
        self.notice = None;
        let (job, finished) = ScanJob::new(());
        let cancel = job.cancel.clone();
        self.action = Some((job, title.clone()));
        let generation = self.generation;
        let task = cx.background_spawn(async move {
            let _finished = finished;
            docker.act(&context.endpoint, &action, &cancel)
        });
        cx.spawn(async move |view, cx| {
            let result = task.await;
            let _ = view.update(cx, |view, cx| {
                if view.generation != generation {
                    return;
                }
                view.action = None;
                if let Err(error) = result {
                    // The title was also the question asked before.
                    let title = title.trim_end_matches('?');
                    view.notice = Some(format!("{title}: {}", describe(&error)));
                }
                view.refresh(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn pull(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((job, ..)) = &self.pull {
            job.stop();
            return;
        }
        let Some((input, _)) = &self.reference else {
            return;
        };
        let reference = input.read(cx).value().trim().to_owned();
        if !docker::valid_reference(&reference) {
            self.notice = Some(t("Enter an image reference, such as nginx:latest.").into());
            cx.notify();
            return;
        }
        self.request_pull(reference, window, cx);
    }

    /// Pulls a reference that is already known to be valid, asking first when remote.
    fn request_pull(&mut self, reference: String, window: &mut Window, cx: &mut Context<Self>) {
        if !self.remote() {
            self.start_pull(reference, cx);
            return;
        }
        let answer = window.prompt(
            PromptLevel::Info,
            &tf("Pull {0}?", &[&reference]),
            Some(&format!("{}: {}", t("Docker context"), self.destination())),
            &[t("Cancel"), t("Pull")],
            cx,
        );
        let generation = self.generation;
        cx.spawn(async move |view, cx| {
            if answer.await == Ok(1) {
                let _ = view.update(cx, |view, cx| {
                    if view.generation == generation && view.open {
                        view.start_pull(reference, cx);
                    }
                });
            }
        })
        .detach();
    }

    fn start_pull(&mut self, reference: String, cx: &mut Context<Self>) {
        let (Some(docker), Some(context)) = (self.docker.clone(), self.context.clone()) else {
            return;
        };
        if self.pull.is_some() {
            return;
        }
        self.notice = None;
        let (job, finished) = ScanJob::new(());
        let cancel = job.cancel.clone();
        let progress = Arc::new(Mutex::new(String::new()));
        let shared = progress.clone();
        let ticker = cx.spawn(async move |view, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(250))
                    .await;
                if view.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        });
        self.pull = Some((job, progress, ticker));
        self.pull_status = None;
        let generation = self.generation;
        let name = reference.clone();
        let task = cx.background_spawn(async move {
            let _finished = finished;
            docker.pull(&context.endpoint, &reference, &cancel, &move |line| {
                *shared.lock().unwrap() = line;
            })
        });
        cx.spawn(async move |view, cx| {
            let result = task.await;
            let _ = view.update(cx, |view, cx| {
                if view.generation != generation {
                    return;
                }
                view.pull = None;
                view.pull_status = Some(match result {
                    Ok(()) => tf("Pulled {0}.", &[&name]),
                    Err(docker::Error::Cancelled) => tf("Pull of {0} cancelled.", &[&name]),
                    Err(error) => format!("{name}: {}", describe(&error)),
                });
                view.refresh(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn inspect(&mut self, id: String, name: String, cx: &mut Context<Self>) {
        let Some(docker) = self.docker.clone() else {
            return;
        };
        let (job, finished) = ScanJob::new(());
        let cancel = job.cancel.clone();
        self.inspecting = Some(job);
        let reads = self.reads;
        let task = cx.background_spawn({
            let cancel = cancel.clone();
            async move {
                let _finished = finished;
                docker.inspect(&id, &cancel)
            }
        });
        cx.spawn(async move |view, cx| {
            let result = task.await;
            let _ = view.update(cx, |view, cx| {
                // Leaving the tab drops the job, and with it the answer.
                if view.reads != reads || !view.active || cancel.load(Ordering::Acquire) {
                    return;
                }
                view.inspecting = None;
                match result {
                    Ok(text) => {
                        view.overlay = Overlay::Inspect(Inspect {
                            scroll: UniformListScrollHandle::new(),
                            title: name,
                            lines: Arc::new(
                                text.lines().map(|line| line.to_owned().into()).collect(),
                            ),
                        });
                    }
                    Err(error) => view.notice = Some(describe(&error)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn open_shell(&mut self, id: &str, name: &str, cx: &mut Context<Self>) {
        let Some(docker) = &self.docker else {
            return;
        };
        if !docker::valid_id(id) {
            return;
        }
        // The script is fixed and runs inside the container; no input reaches it.
        let args = docker.argv(&[
            "exec",
            "--interactive",
            "--tty",
            id,
            "sh",
            "-c",
            "if command -v bash >/dev/null 2>&1; then exec bash; else exec sh; fi",
        ]);
        cx.emit(OpenShell {
            program: docker.program().to_owned(),
            args,
            title: format!("{name} · {}", self.context_name()),
        });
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

    /// The container whose page shows, while it still exists.
    fn opened(&self) -> Option<&Container> {
        let id = self.selected.as_ref()?;
        self.data.as_ref()?.containers.iter().find(|c| &c.id == id)
    }

    fn open_container(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        self.selected = Some(id.clone());
        self.overlay = Overlay::None;
        self.read_detail(id, cx);
        self.focus.focus(window, cx);
        self.sample(cx);
        cx.notify();
    }

    fn close_container(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.selected = None;
        self.overlay = Overlay::None;
        self.page.detail = None;
        self.sample(cx);
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.overlay = Overlay::None;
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
