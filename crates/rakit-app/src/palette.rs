//! RaKit's Command Palette: saved commands, pages, appearance and settings.

use crate::motion::Motion;
use crate::prefs::ui_text;
use crate::{
    icons::{icon, icon_button},
    prefs::Prefs,
    settings::SETTINGS,
};
use fuzzy_matcher::{FuzzyMatcher, skim::SkimMatcherV2};
use gpui::{prelude::*, *};
use gpui_kit::component::input::{
    Escape, Input, InputEvent, InputState, MoveDown, MoveUp, Textarea, TextareaState,
};
use rakit_core::i18n::{t, tf};
use rakit_core::{
    DataDir, database,
    keybindings::{self, Overrides},
    saved::{self, SavedCommand},
    ssh,
};
use std::{
    cell::Cell,
    collections::HashMap,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

#[derive(Clone)]
pub enum Choice {
    /// Run a workspace action, named by its palette key.
    Action(&'static str),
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

fn action(key: &'static str, label: &'static str, glyph: &'static str) -> Item {
    named(format!("action:{key}"), label, glyph, Choice::Action(key))
}

fn note_item(path: Vec<String>, title: String) -> Item {
    let detail = path.join(" / ");
    let label = if title.trim().is_empty() {
        t("Untitled note").to_owned()
    } else {
        title.clone()
    };
    Item {
        category: Some(t("Notes")),
        detail: detail.clone(),
        ..item(
            format!("note:{detail}/{title}"),
            label,
            "file-text",
            Target::Choice(Choice::Note(path, title)),
        )
    }
}

fn ssh_item(host: ssh::Host) -> Item {
    let detail = crate::workspace::ssh_endpoint(&host);
    let label = if host.label.is_empty() {
        host.address
    } else {
        host.label
    };
    Item {
        category: Some("SSH"),
        detail,
        ..item(
            format!("ssh:{}", host.id),
            label,
            "server",
            Target::Choice(Choice::Ssh(host.id)),
        )
    }
}

fn database_item(profile: database::Profile) -> Option<Item> {
    let detail = if let Some(path) = &profile.path {
        format!("SQLite · {}", path.display())
    } else {
        let target = profile.postgres.as_ref()?;
        if target.engine.search() {
            format!(
                "{} · {}:{}",
                target.engine.label(),
                target.host,
                target.port
            )
        } else {
            format!(
                "{} · {}@{}:{}/{}",
                target.engine.label(),
                target.username,
                target.host,
                target.port,
                target.database
            )
        }
    };
    Some(Item {
        category: Some(t("Database")),
        detail,
        ..item(
            format!("database:{}", profile.id),
            profile.label,
            "database",
            Target::Choice(Choice::Database(profile.id)),
        )
    })
}

#[derive(Clone)]
enum Target {
    Choice(Choice),
    Saved(SavedCommand),
    NewSaved,
}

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
    /// The saved command whose menu is open, and where.
    menu: Option<(SavedCommand, Point<Pixels>)>,
    /// Where the selected row was last painted, to anchor its menu.
    row: Rc<Cell<Point<Pixels>>>,
    saved: Vec<SavedCommand>,
    hosts: Vec<Item>,
    notes: Vec<Item>,
    databases: Vec<Item>,
    recent: Vec<String>,
    /// The saved commands are still being read.
    loading: bool,
    shortcuts: Overrides,
    data: Option<DataDir>,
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
                Some((entry, _)) => this.edit(entry, window, cx),
                None => this.choose(this.selected, window, cx),
            },
            InputEvent::Change => this.query_changed(window, cx),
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
            row: Rc::default(),
            saved: Vec::new(),
            hosts: Vec::new(),
            notes: Vec::new(),
            databases: Vec::new(),
            recent: Vec::new(),
            loading: false,
            shortcuts: Overrides::new(),
            data: DataDir::from_env().ok(),
            error: None,
            _task: None,
            writing: None,
            cwd,
            remote,
            files: None,
            searching: None,
        };
        palette.reload(cx);
        palette.query_changed(window, cx);
        palette
    }

    fn query_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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

    /// `@query` lists files under the active folder.
    fn search_files(&mut self, cx: &mut Context<Self>) {
        if let Some((stop, _)) = self.searching.take() {
            stop.store(true, Ordering::Release);
        }
        self.files = None;
        let query = self.query.read(cx).value();
        let (Some(query), Some(cwd)) = (query.strip_prefix('@'), self.cwd.clone()) else {
            return;
        };
        let query = query.trim().to_owned();
        if query.is_empty() {
            return;
        }
        if query.len() > 256 || query.chars().any(char::is_control) {
            self.files = Some(Err(t("Invalid Explorer search.").into()));
            return;
        }
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        // Wait for a pause in typing before walking the folder.
        let pause = cx.background_executor().timer(Duration::from_millis(250));
        let remote = self.remote.clone();
        let job = cx.background_spawn(async move {
            pause.await;
            if flag.load(Ordering::Acquire) {
                return Err(String::new());
            }
            let found = match &remote {
                Some(remote) => {
                    rakit_terminal::explorer::palette_search_remote(remote, &query, &flag)
                }
                None => rakit_terminal::explorer::palette_search(&cwd, &query, &flag),
            }?;
            let prefix = format!("{}/", cwd.trim_end_matches('/'));
            let items = found
                .entries
                .into_iter()
                .filter(|entry| !entry.is_dir && !entry.symlink)
                .filter_map(|entry| {
                    let relative = entry.path.strip_prefix(&prefix)?.to_owned();
                    let name = relative.rsplit('/').next()?.to_owned();
                    Some(Item {
                        detail: relative,
                        ..item(
                            format!("file:{}", entry.path),
                            name,
                            "file-text",
                            Target::Choice(Choice::File(entry.path, remote.clone())),
                        )
                    })
                })
                .collect();
            Ok((items, found.limited))
        });
        let cancelled = stop.clone();
        let task = cx.spawn(async move |this, cx| {
            let result = job.await;
            if cancelled.load(Ordering::Acquire) {
                return;
            }
            let _ = this.update(cx, |this, cx| {
                this.files = Some(result);
                cx.notify();
            });
        });
        self.searching = Some((stop, task));
    }

    /// Read saved commands, recents and the other catalogs again.
    fn reload(&mut self, cx: &mut Context<Self>) {
        let Some(data) = self.data.clone() else {
            return;
        };
        self.loading = true;
        let task = cx.background_spawn(async move {
            let shortcuts = keybindings::parse_overrides(keybindings::read(&data).as_deref());
            (
                saved::load(&data),
                saved::recents(&data),
                shortcuts.unwrap_or_default(),
                ssh::hosts(&data).map(|hosts| hosts.into_iter().map(ssh_item).collect()),
                crate::notes::palette_entries(&data)
                    .into_iter()
                    .map(|(path, title)| note_item(path, title))
                    .collect(),
                database::profiles(&data)
                    .map(|profiles| profiles.into_iter().filter_map(database_item).collect()),
            )
        });
        self._task = Some(cx.spawn(async move |this, cx| {
            let (loaded, recent, shortcuts, hosts, notes, databases) = task.await;
            let _ = this.update(cx, |this, cx| {
                this.loading = false;
                this.error = loaded
                    .as_ref()
                    .err()
                    .copied()
                    .or(hosts.as_ref().err().copied())
                    .or(databases.as_ref().err().copied());
                this.saved = loaded.unwrap_or_default();
                this.hosts = hosts.unwrap_or_default();
                this.notes = notes;
                this.databases = databases.unwrap_or_default();
                this.recent = recent;
                this.shortcuts = shortcuts;
                cx.notify();
            });
        }));
    }

    fn writable(&mut self) -> bool {
        let writable = self.data.as_ref().is_some_and(DataDir::is_writable);
        if !writable {
            self.error = Some("The RaKit profile is read-only until the port is validated.");
        }
        writable
    }

    /// What the list shows, group by group.
    fn groups(&self, cx: &App) -> Vec<Group> {
        let raw = self.query.read(cx).value();
        if raw.starts_with('@') {
            let items = match &self.files {
                Some(Ok((items, _))) => items.clone(),
                _ => Vec::new(),
            };
            return vec![Group { label: "", items }];
        }
        let saved_only = raw.starts_with('>');
        let query = raw.strip_prefix('>').unwrap_or(&raw).trim().to_lowercase();
        let terms: Vec<_> = query.split_whitespace().collect();
        let mut commands: Vec<Item> = self
            .saved
            .iter()
            .map(|entry| Item {
                category: Some(t("Saved Commands")),
                detail: entry
                    .command
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ")
                    .chars()
                    .take(100)
                    .collect(),
                ..item(
                    format!("command:{}", entry.id.unwrap_or_default()),
                    entry.name.clone(),
                    "terminal",
                    Target::Saved(entry.clone()),
                )
            })
            .collect();
        if !saved_only {
            commands.push(item(
                "new-saved-command",
                t("New saved command"),
                "plus",
                Target::NewSaved,
            ));
        }
        let mut groups = vec![Group {
            label: t("Saved Commands"),
            items: commands,
        }];
        if !saved_only {
            let mut hosts = self.hosts.clone();
            if self.data.as_ref().is_some_and(DataDir::is_writable) {
                hosts.push(action("new-ssh", "New SSH host", "plus"));
            }
            groups.push(Group {
                label: "SSH",
                items: hosts,
            });
            let mut notes = self.notes.clone();
            if self.data.as_ref().is_some_and(DataDir::is_writable) {
                notes.push(action("new-note", "New note", "plus"));
            }
            groups.push(Group {
                label: t("Notes"),
                items: notes,
            });
            groups.push(Group {
                label: t("Database"),
                items: self.databases.clone(),
            });
            let page =
                |key: &str, label: &'static str, glyph, choice| named(key, label, glyph, choice);
            let settings_chord = keybindings::shortcut_label(&self.shortcuts, "workspace:settings");
            let ssh_chord = keybindings::shortcut_label(&self.shortcuts, "workspace:ssh");
            let notes_chord = keybindings::shortcut_label(&self.shortcuts, "workspace:notes");
            let monitor_chord =
                keybindings::shortcut_label(&self.shortcuts, "workspace:system-monitor");
            let mut go = vec![
                Item {
                    shortcut: (!monitor_chord.is_empty()).then_some(monitor_chord),
                    ..page(
                        "page:system-monitor",
                        "System Monitor",
                        "pulse",
                        Choice::Action("system-monitor"),
                    )
                },
                Item {
                    shortcut: (!notes_chord.is_empty()).then_some(notes_chord),
                    ..page("page:notes", "Notes", "file-text", Choice::Action("notes"))
                },
                page(
                    "page:database",
                    "Database workspace",
                    "database",
                    Choice::Action("database"),
                ),
                page(
                    "page:terminal",
                    "Terminal",
                    "terminal",
                    Choice::Action("terminal"),
                ),
                Item {
                    shortcut: (!ssh_chord.is_empty()).then_some(ssh_chord),
                    ..page("page:ssh", "SSH", "server", Choice::Action("ssh"))
                },
                Item {
                    shortcut: (!settings_chord.is_empty()).then_some(settings_chord),
                    ..page(
                        "page:settings",
                        "Settings",
                        "settings",
                        Choice::Action("settings"),
                    )
                },
            ];
            if self.cwd.is_some() {
                go.push(action("git-changes", "Open Git Changes", "terminal"));
            }
            groups.push(Group {
                label: t("Go to"),
                items: go,
            });
            groups.push(Group {
                label: t("Network Tools"),
                items: [
                    ("ping", "Ping"),
                    ("trace", "Traceroute"),
                    ("scan", "Port Scan"),
                    ("ipscan", "IP Scanner"),
                    ("ports", "Local Ports"),
                ]
                .map(|(key, label)| {
                    page(&format!("page:{key}"), label, "server", Choice::Action(key))
                })
                .into(),
            });
            groups.push(Group {
                label: t("Appearance"),
                items: vec![
                    page("themes", "Change Theme", "settings", Choice::Themes),
                    Item {
                        detail: t("Terminal").into(),
                        ..page(
                            "background-animation",
                            "Terminal Background",
                            "terminal",
                            Choice::Background,
                        )
                    },
                ],
            });
        }
        if query.is_empty() {
            if saved_only {
                return groups;
            }
            let mut recent = Vec::new();
            for key in &self.recent {
                for group in &mut groups {
                    if let Some(at) = group.items.iter().position(|item| item.key == *key) {
                        recent.push(group.items.remove(at));
                    }
                }
            }
            groups.insert(
                0,
                Group {
                    label: t("Recent"),
                    items: recent,
                },
            );
            return groups;
        }
        if !saved_only {
            groups.push(Group {
                label: t("Settings"),
                items: setting_items(&terms),
            });
        }
        let text = |group: &str, item: &Item| {
            format!("{} {} {} {group}", item.label, item.alias, item.detail).to_lowercase()
        };
        // The saved command itself is searched beyond the shortened detail.
        let matched = |group: &str, item: &Item| {
            let mut text = text(group, item);
            if let Target::Saved(entry) = &item.target {
                text.push(' ');
                text.push_str(&entry.command.to_lowercase());
            }
            terms.iter().all(|term| text.contains(term))
        };
        let mut found: Vec<Item> = groups
            .iter()
            .flat_map(|group| group.items.iter().filter(|item| matched(group.label, item)))
            .cloned()
            .collect();
        if found.is_empty() && terms.len() == 1 && query.len() >= 2 {
            found = fuzzy_items(&groups, &query);
        }
        found.sort_by_key(|item| {
            let label = item.label.to_lowercase();
            if label == query {
                0
            } else if label.starts_with(&query) {
                1
            } else if terms.iter().all(|term| label.contains(term)) {
                2
            } else {
                3
            }
        });
        if saved_only {
            found.retain(|item| matches!(item.target, Target::Saved(_)));
            for item in &mut found {
                item.category = None;
            }
            return vec![Group {
                label: t("Saved Commands"),
                items: found,
            }];
        }
        vec![Group {
            label: "",
            items: found,
        }]
    }

    fn entries(&self, cx: &App) -> Vec<Item> {
        self.groups(cx)
            .into_iter()
            .flat_map(|group| group.items)
            .collect()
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
        // Editors and settings results are not remembered, as in RaKit.
        let remember = !matches!(
            item.target,
            Target::NewSaved | Target::Choice(Choice::Settings(..) | Choice::File(..))
        );
        if let Some(data) = self
            .data
            .clone()
            .filter(|data| remember && data.is_writable())
        {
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

    /// Start a new saved command from one already typed.
    pub fn save_command(&mut self, command: String, window: &mut Window, cx: &mut Context<Self>) {
        let entry = SavedCommand {
            id: None,
            name: String::new(),
            command,
            template: false,
            arguments: Vec::new(),
        };
        self.edit(entry, window, cx);
    }

    fn edit(&mut self, entry: SavedCommand, window: &mut Window, cx: &mut Context<Self>) {
        let name = cx.new(|cx| InputState::new(window, cx));
        name.update(cx, |input, cx| input.insert(entry.name, window, cx));
        let command = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(4, 10)
                .placeholder("git switch -- {{branch}}")
        });
        command.update(cx, |input, cx| input.insert(entry.command, window, cx));
        name.focus_handle(cx).focus(window, cx);
        let events = [
            cx.subscribe_in(&name, window, |this, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.save(window, cx);
                }
            }),
            cx.subscribe_in(
                &command,
                window,
                |this, _, event: &InputEvent, window, cx| match event {
                    InputEvent::Change => {
                        this.error = None;
                        this.sync_fields(window, cx);
                    }
                    InputEvent::PressEnter {
                        secondary: true, ..
                    } => this.save(window, cx),
                    _ => {}
                },
            ),
        ];
        self.error = None;
        self.mode = Mode::Edit(Editor {
            id: entry.id,
            name,
            command,
            // A new command takes arguments unless switched off.
            template: entry.template || entry.id.is_none(),
            previous: entry.arguments,
            fields: HashMap::new(),
            deleting: false,
            _events: events,
        });
        self.sync_fields(window, cx);
    }

    /// The arguments the command names, or why they cannot be read.
    fn arguments(&self, cx: &App) -> Result<Vec<saved::Argument>, &'static str> {
        let Mode::Edit(editor) = &self.mode else {
            return Ok(Vec::new());
        };
        if !editor.template {
            return Ok(Vec::new());
        }
        let template = saved::parse_template(&editor.command.read(cx).value())?;
        let mut arguments = saved::template_arguments(&template, &editor.previous);
        for argument in &mut arguments {
            if let Some(field) = editor.fields.get(&argument.name) {
                argument.default_value = field.value.read(cx).value().to_string();
                argument.required = field.required;
            }
        }
        Ok(arguments)
    }

    /// Give every argument its fields; typed values survive edits to the command.
    fn sync_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.notify();
        let Ok(arguments) = self.arguments(cx) else {
            return;
        };
        let Mode::Edit(editor) = &mut self.mode else {
            return;
        };
        for argument in arguments {
            editor.fields.entry(argument.name).or_insert_with(|| {
                let value = cx.new(|cx| InputState::new(window, cx));
                value.update(cx, |input, cx| {
                    input.insert(argument.default_value, window, cx)
                });
                let events = cx.subscribe(&value, |_, _, event: &InputEvent, cx| {
                    if matches!(event, InputEvent::Change) {
                        cx.notify();
                    }
                });
                Field {
                    value,
                    required: argument.required,
                    _events: events,
                }
            });
        }
    }

    /// Insert a placeholder with a free name at the cursor.
    fn add_argument(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let names = self.arguments(cx).unwrap_or_default();
        let Mode::Edit(editor) = &mut self.mode else {
            return;
        };
        let mut name = "arg".to_owned();
        let mut index = 2;
        while names.iter().any(|argument| argument.name == name) {
            name = format!("arg{index}");
            index += 1;
        }
        editor.template = true;
        let command = editor.command.clone();
        command.update(cx, |input, cx| {
            input.insert(format!("{{{{{name}}}}}"), window, cx)
        });
        command.focus_handle(cx).focus(window, cx);
        self.sync_fields(window, cx);
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let arguments = self.arguments(cx);
        if !self.writable() {
            cx.notify();
            return;
        }
        let Mode::Edit(editor) = &self.mode else {
            return;
        };
        if editor.deleting {
            if let Some(id) = editor.id {
                self.write(Write::Delete(id), window, cx);
            }
            return;
        }
        let entry = arguments.and_then(|arguments| {
            let entry = SavedCommand {
                id: editor.id,
                name: editor.name.read(cx).value().to_string(),
                command: editor.command.read(cx).value().to_string(),
                template: editor.template,
                arguments,
            };
            entry.validate().map(|()| entry)
        });
        match entry {
            Ok(entry) => self.write(Write::Save(entry), window, cx),
            Err(error) => self.error = Some(error),
        }
        cx.notify();
    }

    /// A failed write keeps the form and what was typed in it.
    fn write(&mut self, write: Write, window: &mut Window, cx: &mut Context<Self>) {
        let Some(data) = self.data.clone() else {
            return;
        };
        if self.writing.is_some() {
            return;
        }
        let task = cx.background_spawn(async move {
            match write {
                Write::Save(entry) => saved::save(&data, &entry),
                Write::Delete(id) => saved::delete(&data, id),
            }
        });
        self.writing = Some(cx.spawn_in(window, async move |this, cx| {
            let written = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.writing = None;
                match written {
                    Ok(()) => {
                        if matches!(this.mode, Mode::Edit(_)) {
                            this.back(window, cx);
                        }
                        this.reload(cx);
                    }
                    Err(error) => this.error = Some(error),
                }
                cx.notify();
            });
        }));
    }

    fn insert_filled(&mut self, cx: &mut Context<Self>) {
        let Mode::Fill(fill) = &self.mode else {
            return;
        };
        let values = fill_values(fill, cx);
        match saved::expand(&fill.entry.command, &fill.entry.arguments, &values) {
            Ok(command) => cx.emit(Event::Choose(Choice::Insert(command, true))),
            Err(error) => {
                self.error = Some(error);
                cx.notify();
            }
        }
    }

    fn list(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let theme = Prefs::get(cx).theme;
        let raw = self.query.read(cx).value();
        let groups = self.groups(cx);
        let count: usize = groups.iter().map(|group| group.items.len()).sum();
        let selected = self.selected.min(count.saturating_sub(1));
        let current = groups
            .iter()
            .flat_map(|group| &group.items)
            .nth(selected)
            .cloned();
        let status = |text: String| {
            div()
                .flex_none()
                .px(px(9.))
                .py(px(8.))
                .text_size(ui_text(11.))
                .text_color(rgb(theme.muted))
                .child(text)
        };
        let key = |text: SharedString| {
            div()
                .flex_none()
                .text_size(ui_text(10.))
                .text_color(rgb(theme.muted))
                .child(text)
        };
        let row_at = self.row.clone();
        let label_of = |action: &str| keybindings::shortcut_label(&self.shortcuts, action);
        let mut children: Vec<AnyElement> = Vec::new();
        let mut index = 0;
        for group in groups {
            if group.items.is_empty() {
                continue;
            }
            let label = group.label;
            if !label.is_empty() {
                children.push(
                    div()
                        .flex_none()
                        .px(px(9.))
                        .pt(px(if children.is_empty() { 7. } else { 11. }))
                        .pb(px(4.))
                        .text_size(ui_text(10.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(theme.muted))
                        .child(label)
                        .into_any_element(),
                );
            }
            for item in group.items {
                let at = index;
                index += 1;
                let chosen = at == selected;
                let saved = match &item.target {
                    Target::Saved(entry) => Some(entry.clone()),
                    _ => None,
                };
                let category = item
                    .category
                    .filter(|_| label == "Recent" || (label.is_empty() && !raw.starts_with('@')));
                let detail = (!item.detail.is_empty()).then_some(item.detail);
                let trailing = detail.is_none();
                let row_at = row_at.clone();
                children.push(
                    div()
                        .id(("palette-item", at))
                        .flex_none()
                        .relative()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .min_h(px(32.))
                        .px(px(9.))
                        .py(px(6.))
                        .rounded(px(5.))
                        .cursor_pointer()
                        .map(|row| {
                            if chosen {
                                let row_at = row_at.clone();
                                row.bg(rgb(theme.accent_soft))
                                    .text_color(rgb(theme.heading))
                                    .child(
                                        canvas(
                                            move |bounds, _, _| row_at.set(bounds.bottom_left()),
                                            |_, _, _, _| {},
                                        )
                                        .absolute()
                                        .inset_0(),
                                    )
                                    .child(
                                        div()
                                            .absolute()
                                            .left_0()
                                            .top_0()
                                            .bottom_0()
                                            .w(px(2.))
                                            .bg(rgb(theme.accent)),
                                    )
                            } else {
                                row.hover(move |row| row.bg(rgb(theme.raised)))
                            }
                        })
                        .on_click(
                            cx.listener(move |this, _, window, cx| this.choose(at, window, cx)),
                        )
                        .when_some(saved, |row, entry| {
                            row.on_mouse_down(
                                MouseButton::Right,
                                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                                    this.menu = Some((entry.clone(), event.position));
                                    cx.notify();
                                }),
                            )
                        })
                        .child(icon(item.glyph, 16., theme.secondary))
                        .child(
                            div()
                                .flex()
                                .min_w_0()
                                .whitespace_nowrap()
                                .children(category.map(|category| {
                                    div()
                                        .text_color(rgb(theme.muted))
                                        .child(format!("{category} › "))
                                }))
                                .child(div().truncate().child(item.label)),
                        )
                        .child(div().flex_1())
                        .children(detail.map(|detail| {
                            div()
                                .min_w_0()
                                .max_w(relative(0.48))
                                .truncate()
                                .text_size(ui_text(11.))
                                .text_color(rgb(theme.muted))
                                .child(detail)
                        }))
                        .map(|row| match item.shortcut {
                            Some(shortcut) => row.child(key(shortcut.into())),
                            None => row.children((chosen || !trailing).then(|| {
                                icon("arrow-right", 14., theme.muted)
                                    .when(!chosen, |arrow| arrow.invisible())
                            })),
                        })
                        .into_any_element(),
                );
            }
        }
        if let Some(files) = raw.strip_prefix('@') {
            let note = match (&self.cwd, &self.files) {
                (None, _) => Some(t("Explorer is available after the shell is ready.").to_owned()),
                (Some(cwd), _) if files.trim().is_empty() => Some(cwd.clone()),
                (_, None) => Some(t("Searching…").to_owned()),
                (_, Some(Err(error))) => Some(error.clone()),
                (_, Some(Ok(_))) if count == 0 => Some(t("No matching files.").to_owned()),
                (_, Some(Ok((_, limited)))) => {
                    limited.then(|| t("Search results are limited.").to_owned())
                }
            };
            children.extend(note.map(|note| status(note).into_any_element()));
        } else if self.loading && self.saved.is_empty() {
            children.push(status(t("Loading…").into()).into_any_element());
        } else if count == 0 {
            let note = if raw.starts_with('>') && self.saved.is_empty() {
                t("No saved commands.")
            } else {
                t("No results.")
            };
            children.push(status(note.into()).into_any_element());
        }
        let actions_hint = label_of("workspace:palette-actions");
        let files_hint = label_of("workspace:palette-files");
        let saved_hint = label_of("workspace:palette-saved");
        let primary = current.as_ref().map(|item| {
            let verb = match &item.target {
                Target::Saved(entry) if entry.template && !entry.arguments.is_empty() => {
                    "Fill arguments"
                }
                Target::Saved(_) => "Insert",
                Target::Choice(Choice::Ssh(_) | Choice::Database(_)) => "Connect",
                Target::NewSaved | Target::Choice(Choice::Action("new-note" | "new-ssh")) => {
                    "Create"
                }
                Target::Choice(_) => "Open",
            };
            format!("↵ {}", t(verb))
        });
        let saved = current.and_then(|item| match item.target {
            Target::Saved(entry) => Some(entry),
            _ => None,
        });
        let has_saved = saved.is_some();
        let focused = self.query.focus_handle(cx).is_focused(window);
        let actions_chord = self.shortcuts.clone();
        div()
            .flex()
            .flex_col()
            .min_h_0()
            .capture_action(cx.listener(|this, _: &MoveUp, _, cx| this.step(false, cx)))
            .capture_action(cx.listener(|this, _: &MoveDown, _, cx| this.step(true, cx)))
            // ⌘K is bound to Clear in the terminal; here it opens the row's actions.
            .capture_action(
                cx.listener(|this, _: &crate::workspace::ClearTerminal, _, cx| {
                    cx.stop_propagation();
                    this.open_actions(cx);
                }),
            )
            .capture_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                let key = &event.keystroke;
                let defaults = ["cmd+k".to_owned()];
                let bound =
                    keybindings::chords(&actions_chord, "workspace:palette-actions", &defaults);
                if bound.contains(&chord_of(key)) || key.key == "f10" && key.modifiers.shift {
                    cx.stop_propagation();
                    this.open_actions(cx);
                }
            }))
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .px(px(14.))
                    .py(px(10.))
                    .border_b_1()
                    .border_color(rgb(if focused { theme.accent } else { theme.line }))
                    .text_color(rgb(theme.muted))
                    .child(icon("search", 17., theme.muted))
                    .child(
                        div().flex_1().mx(px(-10.)).text_size(ui_text(13.)).child(
                            Input::new(&self.query)
                                .appearance(false)
                                .aria_label(t("Search commands")),
                        ),
                    )
                    .child(
                        div()
                            .id("palette-escape")
                            .px(px(5.))
                            .py(px(1.))
                            .rounded(px(4.))
                            .border_1()
                            .border_color(rgb(theme.control_border))
                            .text_size(ui_text(10.))
                            .cursor_pointer()
                            .child("esc")
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(Event::Close))),
                    ),
            )
            .child(
                div()
                    .id("palette-results")
                    .flex()
                    .flex_col()
                    .min_h_0()
                    .p(px(6.))
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .children(children),
            )
            .child(
                div()
                    .flex_none()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_x(px(14.))
                    .gap_y(px(4.))
                    .px(px(14.))
                    .py(px(7.))
                    .border_t_1()
                    .border_color(rgb(theme.line))
                    .text_size(ui_text(10.))
                    .text_color(rgb(theme.muted))
                    .child("↑ ↓")
                    .children(primary)
                    .children(
                        (has_saved && !actions_hint.is_empty())
                            .then(|| format!("{actions_hint} {}", t("Actions"))),
                    )
                    .child(div().flex_1())
                    .children(
                        (!files_hint.is_empty()).then(|| format!("{files_hint} {}", t("Files"))),
                    )
                    .children(
                        (!saved_hint.is_empty())
                            .then(|| format!("{saved_hint} {}", t("Saved Commands"))),
                    ),
            )
    }

    /// The actions of the selected saved command, below its row.
    fn open_actions(&mut self, cx: &mut Context<Self>) {
        let entry = self
            .entries(cx)
            .into_iter()
            .nth(self.selected)
            .and_then(|item| match item.target {
                Target::Saved(entry) => Some(entry),
                _ => None,
            });
        if let Some(entry) = entry {
            self.menu = Some((entry, self.row.get()));
            cx.notify();
        }
    }

    fn command_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (entry, position) = self.menu.clone()?;
        let theme = Prefs::get(cx).theme;
        let menu = div()
            .occlude()
            .p(px(5.))
            .min_w(px(170.))
            .rounded(px(7.))
            .border_1()
            .border_color(rgb(theme.control_border))
            .bg(rgb(theme.panel))
            .shadow_lg()
            .text_size(ui_text(12.))
            .text_color(rgb(theme.text))
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.menu = None;
                cx.notify();
            }))
            .child(
                div()
                    .id("edit-saved")
                    .px(px(8.))
                    .py(px(5.))
                    .rounded(px(4.))
                    .cursor_pointer()
                    .hover(move |row| row.bg(rgb(theme.accent_soft)))
                    .child(t("Edit saved command"))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.menu = None;
                        this.edit(entry.clone(), window, cx);
                    })),
            );
        Some(
            deferred(
                anchored()
                    .position(position)
                    .child(menu.menu_in("palette-menu")),
            )
            .with_priority(2)
            .into_any_element(),
        )
    }

    /// The save and fill forms, headed like RaKit's dialogs.
    fn form(&self, cx: &mut Context<Self>) -> Option<Div> {
        let theme = Prefs::get(cx).theme;
        let base = |id: &'static str, label: &'static str| {
            div()
                .id(id)
                .h(px(30.))
                .flex()
                .items_center()
                .px(px(11.))
                .rounded(px(4.))
                .border_1()
                .border_color(rgb(theme.control_border))
                .bg(rgb(theme.control))
                .text_color(rgb(theme.secondary))
                .cursor_pointer()
                .child(label)
        };
        // GPUI takes one hover style per element, so each variant sets its own.
        let button = |id: &'static str, label: &'static str| {
            base(id, label).hover(move |button| button.bg(rgb(theme.raised)))
        };
        let primary = |id: &'static str, label: &'static str| {
            base(id, label)
                .border_color(rgb(theme.accent))
                .bg(rgb(theme.accent))
                .text_color(rgb(theme.accent_contrast))
                .hover(move |button| button.bg(rgb(theme.accent)).opacity(0.9))
        };
        let heading = |title: SharedString| {
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .min_w_0()
                        .text_size(ui_text(15.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(theme.heading))
                        .child(title),
                )
                .child(
                    icon_button("form-close", "x", t("Close"), theme)
                        .on_click(cx.listener(|this, _, window, cx| this.back(window, cx))),
                )
        };
        let field = |label: String, control: AnyElement| {
            div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(div().text_color(rgb(theme.secondary)).child(label))
                .child(control)
        };
        let check = |id: SharedString, on: bool, label: &'static str| {
            div()
                .id(id)
                .flex()
                .items_center()
                .gap(px(6.))
                .cursor_pointer()
                .child(
                    div()
                        .size(px(15.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(3.))
                        .border_1()
                        .border_color(rgb(if on {
                            theme.accent
                        } else {
                            theme.control_border
                        }))
                        .when(on, |mark| {
                            mark.bg(rgb(theme.accent)).child(icon(
                                "check",
                                12.,
                                theme.accent_contrast,
                            ))
                        }),
                )
                .child(label)
        };
        let error = |text: &'static str| div().text_color(rgb(theme.error)).child(t(text));
        let actions = || div().flex().justify_end().gap(px(8.)).mt(px(6.));
        let body = div()
            .id("form")
            .flex()
            .flex_col()
            .gap(px(12.))
            .p(px(18.))
            .overflow_y_scroll();
        let body = match &self.mode {
            Mode::List => return None,
            Mode::Edit(editor) if editor.deleting => body
                .child(heading(t("Delete saved command?").into()))
                .child(
                    div()
                        .text_color(rgb(theme.muted))
                        .child(editor.name.read(cx).value()),
                )
                .children(self.error.map(error))
                .child(
                    actions()
                        .child(
                            button("cancel-command", t("Cancel"))
                                .on_click(cx.listener(|this, _, window, cx| this.back(window, cx))),
                        )
                        .child(
                            button("delete-command", t("Delete"))
                                .text_color(rgb(theme.error))
                                .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
                        ),
                ),
            Mode::Edit(editor) => {
                let id = editor.id;
                let parsed = self.arguments(cx);
                let problem = parsed.as_ref().err().copied();
                let arguments = parsed.unwrap_or_default();
                body.child(heading(
                    if id.is_some() {
                        t("Edit saved command")
                    } else {
                        t("Save command")
                    }
                    .into(),
                ))
                .child(field(
                    t("Name").into(),
                    Input::new(&editor.name)
                        .aria_label(t("Name"))
                        .into_any_element(),
                ))
                .child(field(
                    t("Command").into(),
                    Textarea::new(&editor.command)
                        .aria_label(t("Command"))
                        .into_any_element(),
                ))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(12.))
                        .child(
                            check("template".into(), editor.template, t("Template arguments"))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    if let Mode::Edit(editor) = &mut this.mode {
                                        editor.template = !editor.template;
                                    }
                                    this.error = None;
                                    this.sync_fields(window, cx);
                                })),
                        )
                        .child(button("add-argument", t("Add argument")).on_click(
                            cx.listener(|this, _, window, cx| this.add_argument(window, cx)),
                        )),
                )
                .children(problem.map(error))
                .children(arguments.into_iter().filter_map(|argument| {
                    let value = editor.fields.get(&argument.name)?.value.clone();
                    let name = argument.name.clone();
                    Some(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(8.))
                            .p(px(10.))
                            .rounded(px(4.))
                            .border_1()
                            .border_color(rgb(theme.control_border))
                            .child(format!("{{{{{}}}}}", argument.name))
                            .child(field(
                                t("Default value").into(),
                                Input::new(&value)
                                    .aria_label(tf("Default for {0}", &[&argument.name]))
                                    .into_any_element(),
                            ))
                            .child(
                                check(
                                    SharedString::from(format!("required-{}", argument.name)),
                                    argument.required,
                                    t("Required"),
                                )
                                .on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        if let Mode::Edit(editor) = &mut this.mode
                                            && let Some(field) = editor.fields.get_mut(&name)
                                        {
                                            field.required = !field.required;
                                        }
                                        cx.notify();
                                    },
                                )),
                            ),
                    )
                }))
                .children(self.error.map(error))
                .child(
                    actions()
                        .children(id.map(|_| {
                            button("ask-delete", t("Delete")).on_click(cx.listener(
                                |this, _, _, cx| {
                                    if let Mode::Edit(editor) = &mut this.mode {
                                        editor.deleting = true;
                                    }
                                    this.error = None;
                                    cx.notify();
                                },
                            ))
                        }))
                        .child(
                            button("cancel-command", t("Cancel"))
                                .on_click(cx.listener(|this, _, window, cx| this.back(window, cx))),
                        )
                        .child(
                            primary("save-command", t("Save"))
                                .when(problem.is_some(), |save| save.opacity(0.35))
                                .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
                        ),
                )
            }
            Mode::Fill(fill) => {
                let values = fill_values(fill, cx);
                // The preview shows the command even before required values exist.
                let optional: Vec<_> = fill
                    .entry
                    .arguments
                    .iter()
                    .map(|argument| saved::Argument {
                        required: false,
                        ..argument.clone()
                    })
                    .collect();
                let preview = saved::expand(&fill.entry.command, &optional, &values)
                    .unwrap_or_else(|_| fill.entry.command.clone());
                body.child(heading(fill.entry.name.clone().into()))
                    .children(fill.entry.arguments.iter().zip(&fill.values).map(
                        |(argument, input)| {
                            let label = if argument.required {
                                argument.name.clone()
                            } else {
                                format!("{} · {}", argument.name, t("Optional"))
                            };
                            field(
                                label,
                                Input::new(input)
                                    .aria_label(argument.name.clone())
                                    .into_any_element(),
                            )
                        },
                    ))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(6.))
                            .child(
                                div()
                                    .text_color(rgb(theme.secondary))
                                    .child(t("Command preview")),
                            )
                            .child(
                                div()
                                    .id("preview")
                                    .max_h(px(160.))
                                    .overflow_y_scroll()
                                    .p(px(10.))
                                    .rounded(px(4.))
                                    .border_1()
                                    .border_color(rgb(theme.control_border))
                                    .bg(rgb(theme.control))
                                    .font_family("Menlo")
                                    .child(preview),
                            ),
                    )
                    .children(self.error.map(error))
                    .child(
                        actions()
                            .child(
                                button("cancel-fill", t("Cancel")).on_click(
                                    cx.listener(|this, _, window, cx| this.back(window, cx)),
                                ),
                            )
                            .child(
                                primary("insert-command", t("Insert command"))
                                    .on_click(cx.listener(|this, _, _, cx| this.insert_filled(cx))),
                            ),
                    )
            }
        };
        Some(
            div()
                .flex()
                .flex_col()
                .min_h_0()
                .capture_action(cx.listener(
                    |this, _: &crate::workspace::FocusComposer, window, cx| {
                        cx.stop_propagation();
                        match this.mode {
                            Mode::Edit(_) => this.save(window, cx),
                            Mode::Fill(_) => this.insert_filled(cx),
                            Mode::List => {}
                        }
                    },
                ))
                .child(body),
        )
    }

    fn back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.mode = Mode::List;
        self.error = None;
        self.query.focus_handle(cx).focus(window, cx);
        cx.notify();
    }
}

fn fuzzy_items(groups: &[Group], query: &str) -> Vec<Item> {
    let matcher = SkimMatcherV2::default().element_limit(65_536);
    let mut results: Vec<_> = groups
        .iter()
        .flat_map(|group| &group.items)
        .filter_map(|item| {
            [item.label.as_str(), item.alias]
                .into_iter()
                .filter_map(|label| matcher.fuzzy_match(&label.to_lowercase(), query))
                .max()
                .map(|score| (item, score))
        })
        .collect();
    results.sort_by_key(|(_, score)| std::cmp::Reverse(*score));
    results.into_iter().map(|(item, _)| item.clone()).collect()
}

fn fill_values(fill: &Fill, cx: &App) -> HashMap<String, String> {
    fill.entry
        .arguments
        .iter()
        .zip(&fill.values)
        .map(|(argument, input)| (argument.name.clone(), input.read(cx).value().to_string()))
        .collect()
}

/// A keystroke as `keybindings.json` writes it.
fn chord_of(keystroke: &Keystroke) -> String {
    let modifiers = &keystroke.modifiers;
    let mut parts: Vec<&str> = [
        ("cmd", modifiers.platform),
        ("ctrl", modifiers.control),
        ("alt", modifiers.alt),
        ("shift", modifiers.shift),
    ]
    .into_iter()
    .filter_map(|(name, held)| held.then_some(name))
    .collect();
    parts.push(&keystroke.key);
    parts.join("+")
}

/// Settings rows and tabs that name one of the terms.
fn setting_items(terms: &[&str]) -> Vec<Item> {
    let mut items = Vec::new();
    for (destination, tab, labels) in SETTINGS {
        let section = if tab.is_empty() {
            destination.to_owned()
        } else {
            format!("{destination} › {tab}")
        };
        let path = format!("Settings › {section}");
        let entry = |label: Option<&'static str>| {
            let name = label.map_or_else(|| section.clone(), str::to_owned);
            Item {
                detail: if label.is_some() {
                    path.clone()
                } else {
                    t("Settings").into()
                },
                ..item(
                    format!("setting:{destination}/{tab}/{}", label.unwrap_or_default()),
                    name,
                    "settings",
                    Target::Choice(Choice::Settings(destination, tab, label)),
                )
            }
        };
        if !tab.is_empty() {
            items.push(entry(None));
        }
        for &label in labels {
            let name = label.to_lowercase();
            if terms.iter().any(|term| name.contains(term)) {
                items.push(entry(Some(label)));
            }
        }
    }
    items
}

enum Write {
    Save(SavedCommand),
    Delete(i64),
}

impl Render for Palette {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Prefs::get(cx).theme;
        let viewport = window.viewport_size();
        let form = self.form(cx);
        let editing = form.is_some();
        let body = form.unwrap_or_else(|| self.list(window, cx));
        let (width, height) = if editing {
            (px(410.), viewport.height - px(48.))
        } else {
            (px(560.), px(360.).min(viewport.height - px(56.)))
        };
        div()
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .justify_center()
            .items_center()
            .bg(rgba(if editing { 0x0000_0066 } else { 0x0000_0044 }))
            .capture_action(cx.listener(|this, _: &Escape, window, cx| {
                cx.stop_propagation();
                if this.menu.take().is_some() {
                    cx.notify();
                } else if matches!(this.mode, Mode::List) {
                    cx.emit(Event::Close);
                } else {
                    this.back(window, cx);
                }
            }))
            .capture_action(
                cx.listener(|this, _: &crate::workspace::OpenPalette, window, cx| {
                    this.toggle_prefix("", window, cx)
                }),
            )
            .capture_action(
                cx.listener(|this, _: &crate::workspace::OpenFiles, window, cx| {
                    this.toggle_prefix("@", window, cx)
                }),
            )
            .capture_action(cx.listener(
                |this, _: &crate::workspace::OpenSavedCommands, window, cx| {
                    this.toggle_prefix(">", window, cx)
                },
            ))
            .child(
                div()
                    .w(width.min(viewport.width - px(32.)))
                    .max_h(height)
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .rounded(px(if editing { 9. } else { 10. }))
                    .border_1()
                    .border_color(rgb(theme.control_border))
                    .bg(rgb(theme.frame))
                    .shadow_lg()
                    .font_family(".SystemUIFont")
                    .text_size(ui_text(12.))
                    .line_height(ui_text(17.))
                    .text_color(rgb(theme.text))
                    .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                        if this.menu.is_none() {
                            cx.emit(Event::Close);
                        }
                    }))
                    .child(body)
                    .children(self.error.filter(|_| !editing).map(|error| {
                        div()
                            .px(px(14.))
                            .py(px(6.))
                            .text_color(rgb(theme.warning))
                            .child(t(error))
                    }))
                    .dialog_in("palette-window"),
            )
            .children(self.command_menu(cx))
    }
}

#[cfg(test)]
mod search_tests {
    use super::{Choice, Group, Target, action, fuzzy_items, ssh_item};
    use rakit_core::ssh::Host;

    #[test]
    fn ssh_items_keep_the_vault_id_and_search_relevance() {
        let host = ssh_item(Host {
            id: 42,
            label: "Git Checkout".into(),
            address: "git.example.test".into(),
            username: "dev".into(),
            port: Some(2222),
            ..Host::default()
        });
        assert_eq!(host.detail, "dev@git.example.test:2222");
        assert_eq!(host.category, Some("SSH"));
        assert!(matches!(host.target, Target::Choice(Choice::Ssh(42))));

        let groups = [Group {
            label: "SSH",
            items: vec![
                action("other", "Gather archived network logs", "terminal"),
                host,
            ],
        }];
        let matches = fuzzy_items(&groups, "gco");
        assert_eq!(matches.len(), 2);
        assert_eq!(matches[0].key, "ssh:42");
    }
}
