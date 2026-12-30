//! RaKit's Command Palette: saved commands, pages, appearance and settings.

mod forms;
mod menu;
mod render;
mod saved_commands;
mod search;
mod sources;
#[cfg(test)]
mod tests;

use crate::motion::Motion;
use crate::prefs::ui_text;
use crate::{icons::icon, prefs::Prefs, settings::SETTINGS, ui};
use fuzzy_matcher::{FuzzyMatcher, skim::SkimMatcherV2};
use gpui::{prelude::*, *};
use gpui_kit::component::input::{
    Escape, Input, InputEvent, InputState, MoveDown, MoveUp, Textarea, TextareaState,
};
use rakit_core::i18n::{t, tf};
use rakit_core::{
    DataDir, database,
    keybindings::{self, Overrides},
    projects::Project,
    saved::{self, SavedCommand},
    ssh,
};
use std::{
    cell::Cell,
    collections::HashMap,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

#[derive(Clone, Copy, Debug)]
pub enum AgentTarget {
    Pane(EntityId),
    External(rakit_terminal::agent::external::Id),
}

#[derive(Clone)]
pub enum Choice {
    Agent(AgentTarget),
    SaveProject(String),
    OpenProject(String),
    StartProject(String),
    /// Open a new tab in a recent project's folder.
    ProjectFolder(PathBuf),
    /// Choose where a moved project is now.
    LocateProject(PathBuf),
    NameProject,
    ReopenTab,
    AgentInbox,
    Broadcast,
    Terminal,
    NewTab,
    SplitRight,
    SplitDown,
    MaximizePane,
    ClosePane,
    SyncScroll,
    Zen,
    Floating,
    Notes,
    OpenDatabase,
    NewNote,
    SystemMonitor,
    Docker,
    Network(usize),
    OpenSettings,
    GitChanges,
    OpenSsh,
    NewSsh,
    /// A saved command, and whether it was filled from a template.
    Insert(String, bool),
    Ssh(i64),
    Database(i64),
    /// A note by its folder path and title.
    Note(Vec<String>, String),
    /// Preview a file in the Explorer.
    File(String, Option<rakit_terminal::RemoteTarget>),
    /// Open Settings at a destination, tab and row.
    Settings(&'static str, &'static str, Option<&'static str>),
    Themes,
    Background,
}

pub enum Event {
    Choose(Choice),
    Close,
}

impl EventEmitter<Event> for Palette {}

#[derive(Clone)]
struct Item {
    key: String,
    label: String,
    /// The English label, searchable in any UI language.
    alias: &'static str,
    /// Shown before the label among recents and results.
    category: Option<&'static str>,
    detail: String,
    glyph: &'static str,
    shortcut: Option<String>,
    target: Target,
}

struct Group {
    label: &'static str,
    items: Vec<Item>,
}

fn item(
    key: impl Into<String>,
    label: impl Into<String>,
    glyph: &'static str,
    target: Target,
) -> Item {
    Item {
        key: key.into(),
        label: label.into(),
        alias: "",
        category: None,
        detail: String::new(),
        glyph,
        shortcut: None,
        target,
    }
}

/// An entry whose `label` is translated here and also searched in English.
fn named(key: impl Into<String>, label: &'static str, glyph: &'static str, choice: Choice) -> Item {
    Item {
        alias: label,
        ..item(key, t(label), glyph, Target::Choice(choice))
    }
}

#[derive(Clone)]
enum Target {
    Choice(Choice),
    Saved(SavedCommand),
    /// A recent project, which has its own actions menu.
    Project(Project),
    NewSaved,
}

/// What the actions menu is about.
#[derive(Clone)]
enum Menu {
    Saved(SavedCommand),
    Project(Project),
}

#[derive(Clone, Copy)]
enum ProjectAction {
    Open,
    Workspace,
    Start,
    Pin,
    Locate,
    Remove,
}

/// Recent projects listed before anything is typed.
const RECENT_PROJECTS: usize = 5;

struct Field {
    value: Entity<InputState>,
    required: bool,
    _events: Subscription,
}

struct Editor {
    id: Option<i64>,
    name: Entity<InputState>,
    command: Entity<TextareaState>,
    template: bool,
    previous: Vec<saved::Argument>,
    /// Default value and Required of each argument, by name.
    fields: HashMap<String, Field>,
    /// Asking before the command is deleted.
    deleting: bool,
    _events: [Subscription; 2],
}

struct Fill {
    entry: SavedCommand,
    values: Vec<Entity<InputState>>,
    _events: Vec<Subscription>,
}

enum Mode {
    List,
    Edit(Editor),
    Fill(Fill),
}

pub struct Palette {
    query: Entity<InputState>,
    _query: Subscription,
    selected: usize,
    mode: Mode,
    scroll: ScrollHandle,
    /// The saved command or project whose menu is open, and where.
    menu: Option<(Menu, Point<Pixels>)>,
    /// The query the list was last built for.
    queried: SharedString,
    /// The highlighted row of a project's menu.
    menu_row: usize,
    _recent: Subscription,
    /// Where the selected row was last painted, to anchor its menu.
    row: Rc<Cell<Point<Pixels>>>,
    projects: Vec<String>,
    tasks: Vec<String>,
    saved: Vec<SavedCommand>,
    pub(crate) inbox_anchor: Option<Point<Pixels>>,
    agents: Vec<Item>,
    hosts: Vec<Item>,
    notes: Vec<Item>,
    databases: Vec<Item>,
    recent: Vec<String>,
    /// The saved commands are still being read.
    loading: bool,
    shortcuts: Overrides,
    data: DataDir,
    error: Option<&'static str>,
    _task: Option<Task<()>>,
    /// A save or delete in progress; repeats are ignored until it ends.
    writing: Option<Task<()>>,
    cwd: Option<String>,
    remote: Option<rakit_terminal::RemoteTarget>,
    /// Files found for the current `@query`; `None` while searching.
    files: Option<Result<(Vec<Item>, bool), String>>,
    /// Cancels the running file search.
    searching: Option<(Arc<AtomicBool>, Task<()>)>,
}

impl Palette {
    pub fn new(
        data: DataDir,
        prefix: &str,
        cwd: Option<String>,
        remote: Option<rakit_terminal::RemoteTarget>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let query = cx.new(|cx| InputState::new(window, cx));
        query.update(cx, |query, cx| query.insert(prefix.to_owned(), window, cx));
        let events = cx.subscribe_in(&query, window, |this, _, event, window, cx| match event {
            InputEvent::PressEnter {
                secondary: false,
                shift: false,
            } => match this.menu.take() {
                Some((Menu::Saved(entry), _)) => this.edit(entry, window, cx),
                Some((Menu::Project(project), position)) => {
                    this.menu = Some((Menu::Project(project.clone()), position));
                    if let Some(action) = this.project_actions(&project, cx).get(this.menu_row) {
                        let action = action.1;
                        this.run_project_action(project, action, cx);
                    }
                }
                None => this.choose(this.selected, window, cx),
            },
            // Text put in by the palette itself is reported later, by which
            // time the list it belongs to may have a menu open.
            InputEvent::Change if this.query.read(cx).value() != this.queried => {
                this.query_changed(window, cx)
            }
            _ => {}
        });
        query.focus_handle(cx).focus(window, cx);
        let mut palette = Self {
            query,
            _query: events,
            selected: 0,
            mode: Mode::List,
            scroll: ScrollHandle::new(),
            menu: None,
            menu_row: 0,
            queried: SharedString::default(),
            _recent: cx.observe_global::<crate::recent::Recent>(|_, cx| cx.notify()),
            row: Rc::default(),
            projects: Vec::new(),
            tasks: Vec::new(),
            saved: Vec::new(),
            inbox_anchor: None,
            agents: Vec::new(),
            hosts: Vec::new(),
            notes: Vec::new(),
            databases: Vec::new(),
            recent: Vec::new(),
            loading: false,
            shortcuts: Overrides::new(),
            data,
            error: None,
            _task: None,
            writing: None,
            cwd,
            remote,
            files: None,
            searching: None,
        };
        crate::recent::check(cx);
        palette.reload(cx);
        palette.query_changed(window, cx);
        palette
    }

    fn query_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.queried = self.query.read(cx).value();
        self.selected = 0;
        self.menu = None;
        self.scroll.scroll_to_item(0);
        let query = self.query.read(cx).value();
        let placeholder = if query.starts_with('@') {
            t("Search files…")
        } else if query.starts_with('>') {
            t("Search saved commands…")
        } else if self.cwd.is_some() {
            t("Search… · @ Files · > Saved Commands")
        } else {
            t("Search… · > Saved Commands")
        };
        self.query.update(cx, |query, cx| {
            query.set_placeholder(placeholder, window, cx)
        });
        self.search_files(cx);
        cx.notify();
    }

    /// Switch to a mode's prefix, or close when already in it.
    fn toggle_prefix(&mut self, prefix: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
        let in_mode = !prefix.is_empty() && self.query.read(cx).value().starts_with(prefix);
        if prefix.is_empty() || in_mode || !matches!(self.mode, Mode::List) {
            cx.emit(Event::Close);
            return;
        }
        self.query.update(cx, |query, cx| {
            query.set_value("", window, cx);
            query.insert(prefix, window, cx);
        });
        self.query.focus_handle(cx).focus(window, cx);
        self.query_changed(window, cx);
    }

    fn writable(&mut self) -> bool {
        let writable = self.data.is_writable();
        if !writable {
            self.error = Some("The RaKit profile is read-only until the port is validated.");
        }
        writable
    }

    pub fn set_agents(
        &mut self,
        agents: impl Iterator<Item = (AgentTarget, String, &'static str)>,
        cx: &mut Context<Self>,
    ) {
        self.agents = agents
            .map(|(id, label, glyph)| {
                item(
                    format!("agent:{id:?}"),
                    label,
                    glyph,
                    Target::Choice(Choice::Agent(id)),
                )
            })
            .collect();
        cx.notify();
    }

    fn step(&mut self, forward: bool, cx: &mut Context<Self>) {
        cx.stop_propagation();
        let groups = self.groups(cx);
        let count: usize = groups.iter().map(|group| group.items.len()).sum();
        if count == 0 {
            return;
        }
        self.selected =
            (self.selected.min(count - 1) + if forward { 1 } else { count - 1 }) % count;
        // Group labels are children of the list too.
        let mut before = 0;
        let mut child = 0;
        for group in groups.iter().filter(|group| !group.items.is_empty()) {
            child += usize::from(!group.label.is_empty());
            if self.selected < before + group.items.len() {
                child += self.selected - before;
                break;
            }
            before += group.items.len();
            child += group.items.len();
        }
        if self.selected == 0 {
            child = 0;
        }
        self.scroll.scroll_to_item(child);
        cx.notify();
    }

    fn choose(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = self.entries(cx).into_iter().nth(index) else {
            return;
        };
        if let Target::Choice(Choice::SaveProject(name)) = &item.target
            && !crate::workspace::projects::valid_name(name)
        {
            self.error = Some("Enter a workspace name up to 80 bytes without slashes.");
            cx.notify();
            return;
        }
        // Editors and settings results are not remembered, as in RaKit.
        let remember = !matches!(
            item.target,
            Target::NewSaved
                | Target::Choice(Choice::Settings(..) | Choice::File(..) | Choice::Agent(_))
        );
        if remember && self.data.is_writable() {
            let data = self.data.clone();
            let key = item.key.clone();
            cx.background_spawn(async move {
                if let Err(error) = saved::record_recent(&data, &key) {
                    eprintln!("{error}");
                }
            })
            .detach();
        }
        match item.target {
            Target::Choice(choice) => cx.emit(Event::Choose(choice)),
            // A folder that is gone offers to be located or forgotten.
            Target::Project(project) if crate::recent::is_missing(&project.path, cx) => {
                self.open_menu(Menu::Project(project), self.row.get(), cx)
            }
            Target::Project(project) => cx.emit(Event::Choose(Choice::ProjectFolder(project.path))),
            Target::NewSaved => self.edit(SavedCommand::default(), window, cx),
            Target::Saved(entry) if entry.template && !entry.arguments.is_empty() => {
                let mut events = Vec::new();
                let values: Vec<_> = entry
                    .arguments
                    .iter()
                    .map(|argument| {
                        let input = cx.new(|cx| InputState::new(window, cx));
                        input.update(cx, |input, cx| {
                            input.insert(argument.default_value.clone(), window, cx)
                        });
                        events.push(cx.subscribe(&input, |this, _, event: &InputEvent, cx| {
                            match event {
                                InputEvent::Change => {
                                    this.error = None;
                                    cx.notify();
                                }
                                InputEvent::PressEnter { .. } => this.insert_filled(cx),
                                _ => {}
                            }
                        }));
                        input
                    })
                    .collect();
                if let Some(first) = values.first() {
                    first.focus_handle(cx).focus(window, cx);
                }
                self.error = None;
                self.mode = Mode::Fill(Fill {
                    entry,
                    values,
                    _events: events,
                });
                cx.notify();
            }
            Target::Saved(entry) => cx.emit(Event::Choose(Choice::Insert(entry.command, false))),
        }
    }
}
