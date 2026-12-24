//! RaKit's Command Palette: saved commands, pages, appearance and settings.

use crate::{
    icons::{icon, icon_button},
    prefs::Prefs,
    settings::SETTINGS,
};
use gpui::{prelude::*, *};
use gpui_kit::component::input::{
    Escape, Input, InputEvent, InputState, MoveDown, MoveUp, Textarea, TextareaState,
};
use rakit_core::{
    DataDir,
    saved::{self, SavedCommand},
};
use std::{
    collections::HashMap,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

#[derive(Clone)]
pub enum Choice {
    /// Run a workspace action, named by its palette key.
    Action(&'static str),
    Tab(u32),
    Insert(String),
    /// Preview a file in the Explorer.
    File(String),
    /// Open Settings at a destination and tab.
    Settings(&'static str, &'static str),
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
    /// Shown before the label among recents and results.
    category: Option<&'static str>,
    detail: String,
    glyph: &'static str,
    shortcut: Option<&'static str>,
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
        category: None,
        detail: String::new(),
        glyph,
        shortcut: None,
        target,
    }
}

fn action(key: &'static str, label: &str, glyph: &'static str) -> Item {
    item(
        format!("action:{key}"),
        label,
        glyph,
        Target::Choice(Choice::Action(key)),
    )
}

/// Each letter of `query` appears in `label`, in order.
fn loosely(label: &str, query: &str) -> bool {
    let mut letters = label.chars();
    query.chars().all(|c| letters.any(|found| found == c))
}

#[derive(Clone)]
enum Target {
    Choice(Choice),
    Saved(SavedCommand),
    NewSaved,
}

struct Editor {
    id: Option<i64>,
    name: Entity<InputState>,
    command: Entity<TextareaState>,
    template: bool,
    previous: Vec<saved::Argument>,
}

struct Fill {
    entry: SavedCommand,
    values: Vec<Entity<InputState>>,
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
    /// Actions of this app, found by searching.
    actions: Vec<Item>,
    scroll: ScrollHandle,
    /// The saved command whose menu is open, and where.
    menu: Option<(SavedCommand, Point<Pixels>)>,
    saved: Vec<SavedCommand>,
    recent: Vec<String>,
    data: Option<DataDir>,
    error: Option<&'static str>,
    _task: Option<Task<()>>,
    cwd: Option<String>,
    files: Vec<Item>,
    /// Cancels the running file search.
    searching: Option<(Arc<AtomicBool>, Task<()>)>,
}

impl Palette {
    pub fn new(
        prefix: &str,
        tabs: Vec<(u32, String)>,
        cwd: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let query = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Search… · @ Files · > Saved Commands")
        });
        query.update(cx, |query, cx| query.insert(prefix.to_owned(), window, cx));
        let events = cx.subscribe_in(&query, window, |this, _, event, window, cx| match event {
            InputEvent::PressEnter { .. } => this.choose(this.selected, window, cx),
            InputEvent::Change => {
                this.selected = 0;
                this.scroll.scroll_to_item(0);
                this.search_files(cx);
                cx.notify();
            }
            _ => {}
        });
        query.focus_handle(cx).focus(window, cx);
        let mut actions: Vec<_> = [
            ("new-tab", "New terminal tab", "plus"),
            ("split-right", "Split right", "terminal"),
            ("split-down", "Split down", "terminal"),
            ("maximize", "Toggle pane maximization", "terminal"),
            ("explorer", "Toggle Explorer", "files"),
            ("find", "Find in terminal", "search"),
            ("clear", "Clear terminal output", "trash"),
        ]
        .into_iter()
        .map(|(key, label, glyph)| action(key, label, glyph))
        .collect();
        actions.extend(tabs.into_iter().map(|(id, title)| Item {
            detail: "Tab".into(),
            ..item(
                format!("tab:{id}"),
                title,
                "terminal",
                Target::Choice(Choice::Tab(id)),
            )
        }));
        let mut palette = Self {
            query,
            _query: events,
            selected: 0,
            mode: Mode::List,
            actions,
            scroll: ScrollHandle::new(),
            menu: None,
            saved: Vec::new(),
            recent: Vec::new(),
            data: DataDir::from_env().ok(),
            error: None,
            _task: None,
            cwd,
            files: Vec::new(),
            searching: None,
        };
        palette.reload(None, cx);
        palette.search_files(cx);
        palette
    }

    /// `@query` lists files under the active folder.
    fn search_files(&mut self, cx: &mut Context<Self>) {
        if let Some((stop, _)) = self.searching.take() {
            stop.store(true, Ordering::Release);
        }
        self.files.clear();
        let query = self.query.read(cx).value();
        let (Some(query), Some(cwd)) = (query.strip_prefix('@'), self.cwd.clone()) else {
            return;
        };
        let query = query.trim().to_owned();
        if query.is_empty() {
            return;
        }
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let job = cx.background_spawn(async move {
            rakit_terminal::explorer::search(&cwd, &query, false, &flag)
        });
        let task = cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                let Ok(found) = result else {
                    return;
                };
                this.files = found
                    .entries
                    .into_iter()
                    .map(|entry| Item {
                        detail: entry.path.clone(),
                        ..item(
                            format!("file:{}", entry.path),
                            entry.name,
                            "file-text",
                            Target::Choice(Choice::File(entry.path)),
                        )
                    })
                    .collect();
                cx.notify();
            });
        });
        self.searching = Some((stop, task));
    }

    /// Run an optional write, then read saved commands and recents again.
    fn reload(&mut self, write: Option<Write>, cx: &mut Context<Self>) {
        let Some(data) = self.data.clone() else {
            return;
        };
        let task = cx.background_spawn(async move {
            let written = write.map_or(Ok(()), |write| match write {
                Write::Save(entry) => saved::save(&data, &entry),
                Write::Delete(id) => saved::delete(&data, id),
            });
            (written, saved::load(&data), saved::recents(&data))
        });
        self._task = Some(cx.spawn(async move |this, cx| {
            let (written, loaded, recent) = task.await;
            let _ = this.update(cx, |this, cx| {
                this.error = written.err().or(loaded.as_ref().err().copied());
                this.saved = loaded.unwrap_or_default();
                this.recent = recent;
                cx.notify();
            });
        }));
    }

    fn writable(&mut self) -> bool {
        let writable = self.data.as_ref().is_some_and(DataDir::is_isolated);
        if !writable {
            self.error = Some("The RaKit profile is read-only until the port is validated.");
        }
        writable
    }

    /// What the list shows, group by group.
    fn groups(&self, cx: &App) -> Vec<Group> {
        let raw = self.query.read(cx).value();
        if raw.starts_with('@') {
            return vec![Group {
                label: "Files",
                items: self.files.clone(),
            }];
        }
        let saved_only = raw.starts_with('>');
        let query = raw.trim_start_matches('>').trim().to_lowercase();
        let mut commands: Vec<Item> = self
            .saved
            .iter()
            .map(|entry| Item {
                category: Some("Saved Commands"),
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
                "New saved command",
                "plus",
                Target::NewSaved,
            ));
        }
        let mut groups = vec![Group {
            label: "Saved Commands",
            items: commands,
        }];
        if !saved_only {
            let page = |key: &str, label: &str, glyph, choice| {
                item(key, label, glyph, Target::Choice(choice))
            };
            groups.push(Group {
                label: "Go to",
                items: vec![
                    page(
                        "page:terminal",
                        "Terminal",
                        "terminal",
                        Choice::Action("terminal"),
                    ),
                    Item {
                        shortcut: Some("⌘,"),
                        ..page(
                            "page:settings",
                            "Settings",
                            "settings",
                            Choice::Action("settings"),
                        )
                    },
                    Item {
                        shortcut: Some("⌥3"),
                        ..page("page:ssh", "SSH", "server", Choice::Action("ssh"))
                    },
                    action("git-changes", "Open Git Changes", "terminal"),
                ],
            });
            groups.push(Group {
                label: "Appearance",
                items: vec![
                    page(
                        "themes",
                        "Change Theme",
                        "settings",
                        Choice::Settings("General", "Appearance"),
                    ),
                    Item {
                        detail: "Terminal".into(),
                        ..page(
                            "background-animation",
                            "Terminal Background",
                            "terminal",
                            Choice::Settings("Terminal", "Appearance"),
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
                    label: "Recent",
                    items: recent,
                },
            );
            return groups;
        }
        let terms: Vec<_> = query.split_whitespace().collect();
        if !saved_only {
            groups.push(Group {
                label: "Actions",
                items: self.actions.clone(),
            });
            let mut settings = Vec::new();
            for (destination, tab, labels) in SETTINGS {
                let path = format!("Settings › {destination} › {tab}");
                let target = Target::Choice(Choice::Settings(destination, tab));
                for label in [None].into_iter().chain(labels.iter().map(Some)) {
                    let name = label.map_or_else(
                        || format!("{destination} › {tab}"),
                        |label| (*label).to_owned(),
                    );
                    let matched = name.to_lowercase();
                    if !terms.iter().any(|term| matched.contains(term)) {
                        continue;
                    }
                    settings.push(Item {
                        detail: if label.is_some() {
                            path.clone()
                        } else {
                            "Settings".into()
                        },
                        ..item(
                            format!("setting:{destination}/{tab}/{name}"),
                            name,
                            "settings",
                            target.clone(),
                        )
                    });
                }
            }
            groups.push(Group {
                label: "Settings",
                items: settings,
            });
        }
        let text = |group: &str, item: &Item| {
            format!("{} {} {group}", item.label, item.detail).to_lowercase()
        };
        let mut found: Vec<Item> = groups
            .iter()
            .flat_map(|group| {
                group.items.iter().filter(|item| {
                    let text = text(group.label, item);
                    terms.iter().all(|term| text.contains(term))
                })
            })
            .cloned()
            .collect();
        if found.is_empty() && terms.len() == 1 && query.len() >= 2 {
            found = groups
                .iter()
                .flat_map(|group| &group.items)
                .filter(|item| loosely(&item.label.to_lowercase(), &query))
                .cloned()
                .collect();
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
        vec![Group {
            label: "Results",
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
            child += usize::from(group.label != "Results");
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
        if let Some(data) = self.data.clone().filter(DataDir::is_isolated) {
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
                let values: Vec<_> = entry
                    .arguments
                    .iter()
                    .map(|argument| {
                        let input = cx.new(|cx| InputState::new(window, cx));
                        input.update(cx, |input, cx| {
                            input.insert(argument.default_value.clone(), window, cx)
                        });
                        input
                    })
                    .collect();
                if let Some(first) = values.first() {
                    first.focus_handle(cx).focus(window, cx);
                }
                self.mode = Mode::Fill(Fill { entry, values });
                cx.notify();
            }
            Target::Saved(entry) => cx.emit(Event::Choose(Choice::Insert(entry.command))),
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
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("Name"));
        name.update(cx, |input, cx| input.insert(entry.name, window, cx));
        let command = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(3, 10)
                .placeholder("Command, e.g. git switch {{branch}}")
        });
        command.update(cx, |input, cx| input.insert(entry.command, window, cx));
        name.focus_handle(cx).focus(window, cx);
        self.error = None;
        self.mode = Mode::Edit(Editor {
            id: entry.id,
            name,
            command,
            template: entry.template,
            previous: entry.arguments,
        });
        cx.notify();
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.writable() {
            cx.notify();
            return;
        }
        let Mode::Edit(editor) = &self.mode else {
            return;
        };
        let command = editor.command.read(cx).value().to_string();
        let arguments = if editor.template {
            match saved::parse_template(&command) {
                Ok(template) => saved::template_arguments(&template, &editor.previous),
                Err(error) => {
                    self.error = Some(error);
                    cx.notify();
                    return;
                }
            }
        } else {
            Vec::new()
        };
        let entry = SavedCommand {
            id: editor.id,
            name: editor.name.read(cx).value().to_string(),
            command,
            template: editor.template,
            arguments,
        };
        if let Err(error) = entry.validate() {
            self.error = Some(error);
        } else {
            self.mode = Mode::List;
            self.query.focus_handle(cx).focus(window, cx);
            self.reload(Some(Write::Save(entry)), cx);
        }
        cx.notify();
    }

    fn insert_filled(&mut self, cx: &mut Context<Self>) {
        let Mode::Fill(fill) = &self.mode else {
            return;
        };
        let values: HashMap<_, _> = fill
            .entry
            .arguments
            .iter()
            .zip(&fill.values)
            .map(|(argument, input)| (argument.name.clone(), input.read(cx).value().to_string()))
            .collect();
        match saved::expand(&fill.entry.command, &fill.entry.arguments, &values) {
            Ok(command) => cx.emit(Event::Choose(Choice::Insert(command))),
            Err(error) => {
                self.error = Some(error);
                cx.notify();
            }
        }
    }

    fn list(&self, cx: &mut Context<Self>) -> Div {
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
                .text_size(px(11.))
                .text_color(rgb(theme.muted))
                .child(text)
        };
        let key = |text: &'static str| {
            div()
                .flex_none()
                .text_size(px(10.))
                .text_color(rgb(theme.muted))
                .child(text)
        };
        let mut children: Vec<AnyElement> = Vec::new();
        let mut index = 0;
        for group in groups {
            if group.items.is_empty() {
                continue;
            }
            let label = group.label;
            if label != "Results" {
                children.push(
                    div()
                        .flex_none()
                        .px(px(9.))
                        .pt(px(7.))
                        .pb(px(4.))
                        .text_size(px(10.))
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
                    .filter(|_| matches!(label, "Recent" | "Results"));
                let detail = (!item.detail.is_empty()).then_some(item.detail);
                let trailing = detail.is_none();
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
                                row.bg(rgb(theme.accent_soft))
                                    .text_color(rgb(theme.heading))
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
                                .text_size(px(11.))
                                .text_color(rgb(theme.muted))
                                .child(detail)
                        }))
                        .map(|row| match item.shortcut {
                            Some(shortcut) => row.child(key(shortcut)),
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
            let note = match &self.cwd {
                None => Some("Explorer is available after the shell is ready.".to_owned()),
                Some(cwd) if files.trim().is_empty() => Some(cwd.clone()),
                Some(_) if count == 0 => Some("No matching files.".to_owned()),
                Some(_) => None,
            };
            children.extend(note.map(|note| status(note).into_any_element()));
        } else if count == 0 {
            let note = if raw.starts_with('>') && self.saved.is_empty() {
                "No saved commands."
            } else {
                "No results."
            };
            children.push(status(note.into()).into_any_element());
        }
        let primary = current.as_ref().map(|item| match &item.target {
            Target::Saved(entry) if entry.template && !entry.arguments.is_empty() => {
                "↵ Fill arguments"
            }
            Target::Saved(_) => "↵ Insert",
            Target::NewSaved => "↵ Create",
            Target::Choice(_) => "↵ Open",
        });
        let saved = current.and_then(|item| match item.target {
            Target::Saved(entry) => Some(entry),
            _ => None,
        });
        let has_saved = saved.is_some();
        div()
            .flex()
            .flex_col()
            .min_h_0()
            .capture_action(cx.listener(|this, _: &MoveUp, _, cx| this.step(false, cx)))
            .capture_action(cx.listener(|this, _: &MoveDown, _, cx| this.step(true, cx)))
            .capture_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                let key = &event.keystroke;
                if key.modifiers.platform
                    && key.key == "k"
                    && let Some(entry) = saved.clone()
                {
                    cx.stop_propagation();
                    this.edit(entry, window, cx);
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
                    .border_color(rgb(theme.line))
                    .child(icon("search", 17., theme.muted))
                    .child(
                        div().flex_1().mx(px(-10.)).text_size(px(13.)).child(
                            Input::new(&self.query)
                                .appearance(false)
                                .aria_label("Search commands"),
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
                            .text_size(px(10.))
                            .text_color(rgb(theme.muted))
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
                    .items_center()
                    .gap(px(14.))
                    .px(px(14.))
                    .py(px(7.))
                    .border_t_1()
                    .border_color(rgb(theme.line))
                    .text_size(px(10.))
                    .text_color(rgb(theme.muted))
                    .child("↑ ↓")
                    .children(primary)
                    .children(has_saved.then_some("⌘K Actions"))
                    .child(div().flex_1())
                    .child("⌥⌘P Files")
                    .child("> Saved Commands"),
            )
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
            .text_size(px(12.))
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
                    .child("Edit saved command")
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.menu = None;
                        this.edit(entry.clone(), window, cx);
                    })),
            );
        Some(
            deferred(anchored().position(position).child(menu))
                .with_priority(2)
                .into_any_element(),
        )
    }

    /// The save and fill forms, headed like RaKit's dialogs.
    fn form(&self, cx: &mut Context<Self>) -> Option<Div> {
        let theme = Prefs::get(cx).theme;
        let button = |id: &'static str, label: &'static str, primary: bool| {
            div()
                .id(id)
                .px(px(12.))
                .py(px(5.))
                .rounded(px(5.))
                .border_1()
                .border_color(rgb(if primary {
                    theme.accent
                } else {
                    theme.control_border
                }))
                .cursor_pointer()
                .when(primary, |button| {
                    button
                        .bg(rgb(theme.accent))
                        .text_color(rgb(theme.accent_contrast))
                })
                .child(label)
        };
        let heading = |title: &'static str| {
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(px(14.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(title),
                )
                .child(
                    icon_button("form-close", "x", "Close", theme)
                        .on_click(cx.listener(|this, _, window, cx| this.back(window, cx))),
                )
        };
        let field = |label: String, control: AnyElement| {
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(div().text_color(rgb(theme.secondary)).child(label))
                .child(control)
        };
        let actions = || div().flex().justify_end().gap(px(8.));
        let body = div().flex().flex_col().gap(px(10.)).p(px(16.));
        match &self.mode {
            Mode::List => None,
            Mode::Edit(editor) => {
                let id = editor.id;
                let template = editor.template;
                Some(
                    body.child(heading(if id.is_some() {
                        "Edit saved command"
                    } else {
                        "Save command"
                    }))
                    .child(field(
                        "Name".into(),
                        Input::new(&editor.name)
                            .aria_label("Saved command name")
                            .into_any_element(),
                    ))
                    .child(field(
                        "Command".into(),
                        Textarea::new(&editor.command)
                            .aria_label("Saved command")
                            .into_any_element(),
                    ))
                    .child(
                        div()
                            .id("template")
                            .cursor_pointer()
                            .child(format!(
                                "{} Template arguments, like {{{{name}}}}",
                                if template { "☑" } else { "☐" }
                            ))
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Mode::Edit(editor) = &mut this.mode {
                                    editor.template = !editor.template;
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        actions()
                            .children(id.map(|id| {
                                button("delete-command", "Delete", false)
                                    .text_color(rgb(theme.error))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        if this.writable() {
                                            this.back(window, cx);
                                            this.reload(Some(Write::Delete(id)), cx);
                                        }
                                        cx.notify();
                                    }))
                            }))
                            .child(div().flex_1())
                            .child(
                                button("cancel-command", "Cancel", false).on_click(
                                    cx.listener(|this, _, window, cx| this.back(window, cx)),
                                ),
                            )
                            .child(button("save-command", "Save", true).on_click(
                                cx.listener(|this, _, window, cx| this.save(window, cx)),
                            )),
                    ),
                )
            }
            Mode::Fill(fill) => {
                Some(
                    body.child(heading("Fill arguments"))
                        .child(fill.entry.name.clone())
                        .children(fill.entry.arguments.iter().zip(&fill.values).map(
                            |(argument, input)| {
                                field(
                                    argument.name.clone(),
                                    Input::new(input)
                                        .aria_label(argument.name.clone())
                                        .into_any_element(),
                                )
                            },
                        ))
                        .child(
                            actions()
                                .child(button("cancel-fill", "Cancel", false).on_click(
                                    cx.listener(|this, _, window, cx| this.back(window, cx)),
                                ))
                                .child(button("insert-command", "Insert", true).on_click(
                                    cx.listener(|this, _, _, cx| this.insert_filled(cx)),
                                )),
                        ),
                )
            }
        }
    }

    fn back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.mode = Mode::List;
        self.error = None;
        self.query.focus_handle(cx).focus(window, cx);
        cx.notify();
    }
}

enum Write {
    Save(SavedCommand),
    Delete(i64),
}

impl Render for Palette {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Prefs::get(cx).theme;
        let viewport = window.viewport_size();
        let body = self.form(cx).unwrap_or_else(|| self.list(cx));
        div()
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .justify_center()
            .items_center()
            .bg(rgba(0x0000_0044))
            .capture_action(cx.listener(|this, _: &Escape, window, cx| {
                cx.stop_propagation();
                if matches!(this.mode, Mode::List) {
                    cx.emit(Event::Close);
                } else {
                    this.back(window, cx);
                }
            }))
            .child(
                div()
                    .w(px(560.).min(viewport.width - px(32.)))
                    .max_h(px(360.).min(viewport.height - px(56.)))
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .rounded(px(10.))
                    .border_1()
                    .border_color(rgb(theme.control_border))
                    .bg(rgb(theme.frame))
                    .shadow_lg()
                    .font_family(".SystemUIFont")
                    .text_size(px(12.))
                    .line_height(px(17.))
                    .text_color(rgb(theme.text))
                    .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                        if this.menu.is_none() {
                            cx.emit(Event::Close);
                        }
                    }))
                    .child(body)
                    .children(self.error.map(|error| {
                        div()
                            .px(px(14.))
                            .py(px(6.))
                            .text_color(rgb(theme.warning))
                            .child(error)
                    })),
            )
            .children(self.command_menu(cx))
    }
}
