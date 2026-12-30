//! Settings dialog state, input handling and composition.

mod ai;
mod controls;
mod definitions;
mod hooks;
mod pages;
mod persistence;
mod pickers;
mod search;
mod shortcuts;

use controls::{disabled, field};
pub(crate) use definitions::SETTINGS;
use definitions::*;
pub(crate) use search::visible;

use crate::motion::Motion;
use crate::prefs::ui_text;
use crate::{
    icons::{icon, icon_button},
    prefs::Prefs,
    ui::{Enabled, button, group},
};
use gpui::{prelude::*, *};
use gpui_kit::component::{
    input::{Escape, InputEvent, InputState, MoveDown, MoveUp},
    slider::{Slider, SliderEvent, SliderState},
};
use rakit_core::i18n::{self, t, tf};
use rakit_core::{
    DataDir,
    settings::{self, FONTS, POPUP_SECTIONS, SHOW_TERMINAL_SHORTCUTS, Settings, TerminalInput},
    theme::{ACCENTS, Theme},
};
use serde_json::{Value, json};
use std::{cell::RefCell, collections::HashMap, rc::Rc};

const READ_ONLY: &str = "The RaKit profile is read-only until the port is validated.";

pub enum Event {
    CheckUpdates,
    Changed,
    Close,
}

/// The open list of a select.
struct Menu {
    id: &'static str,
    highlighted: usize,
    scroll: ScrollHandle,
}

pub struct SettingsPanel {
    pub(crate) checking_updates: bool,
    data: Option<DataDir>,
    error: Option<SharedString>,
    /// Whether Codex already has the relay; unknown until checked.
    codex: Option<bool>,
    /// Which agents have the status hooks; unknown until checked.
    hooks: Option<[bool; 7]>,
    ai: ai::Panel,
    prompt_preview: Option<(
        std::sync::Arc<std::sync::atomic::AtomicBool>,
        Option<String>,
    )>,
    focus: FocusHandle,
    destination: &'static str,
    tab: &'static str,
    search: Entity<InputState>,
    /// The highlighted search result.
    result: usize,
    /// The row a search result points at, and whether it still has to scroll there.
    reveal: Option<(&'static str, bool)>,
    scroll: ScrollHandle,
    opacity: Entity<SliderState>,
    blur: Entity<SliderState>,
    numbers: Vec<Entity<InputState>>,
    words: Entity<InputState>,
    agents: Entity<InputState>,
    menu: Option<Menu>,
    /// Where each select was last painted, to anchor its list.
    bounds: Rc<RefCell<HashMap<&'static str, Bounds<Pixels>>>>,
    latency_input: Option<(Entity<InputState>, Subscription)>,
    confirm_restore: bool,
    confirm_clear_trace: bool,
    background_aspect: Option<f32>,
    picker: Option<pickers::Picker>,
    /// Opened from the palette for a picker alone.
    picker_only: bool,
    shortcuts: shortcuts::Shortcuts,
    _events: Vec<Subscription>,
}

impl Drop for SettingsPanel {
    fn drop(&mut self) {
        if let Some((stop, _)) = &self.prompt_preview {
            stop.store(true, std::sync::atomic::Ordering::Release);
        }
    }
}

impl EventEmitter<Event> for SettingsPanel {}

impl SettingsPanel {
    pub fn new(
        window: &mut Window,
        background_aspect: Option<f32>,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let data = DataDir::from_env().ok();
        if data.as_ref().is_some_and(|d| !d.is_isolated()) {
            let checked =
                cx.background_spawn(async move { rakit_terminal::codex::is_configured() });
            cx.spawn(async move |this, cx| {
                let configured = checked.await;
                let _ = this.update(cx, |this, cx| {
                    this.codex = Some(configured);
                    cx.notify();
                });
            })
            .detach();
            Self::check_hooks(cx);
        }
        let settings = Prefs::get(cx).settings.clone();
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(t("Search settings")));
        let slider = |min: f32, max: f32, value: f32, cx: &mut Context<Self>| {
            cx.new(|_| {
                SliderState::new()
                    .min(min)
                    .max(max)
                    .step(1.)
                    .default_value(value)
            })
        };
        let opacity = slider(70., 100., settings.window_opacity as f32, cx);
        let blur = slider(0., 100., settings.window_blur_radius as f32, cx);
        let numbers: Vec<_> = NUMBERS
            .iter()
            .map(|field| {
                let input = cx.new(|cx| InputState::new(window, cx));
                let text = field.text(&settings);
                input.update(cx, |input, cx| input.set_value(text, window, cx));
                input
            })
            .collect();
        let words = cx.new(|cx| InputState::new(window, cx));
        words.update(cx, |input, cx| {
            input.set_value(settings.word_chars.clone(), window, cx)
        });
        let agents = cx.new(|cx| InputState::new(window, cx).placeholder("aider my-agent"));
        agents.update(cx, |input, cx| {
            input.set_value(settings.agent_commands.clone(), window, cx)
        });
        // A panel replaced while a drawer previews must not keep the preview.
        cx.on_release(|this, cx| this.drop_preview(cx)).detach();
        let mut events = vec![
            cx.subscribe(&search, |this, _, event: &InputEvent, cx| match event {
                InputEvent::Change => {
                    this.result = 0;
                    this.scroll.set_offset(Point::default());
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => this.open_result(this.result, cx),
                _ => {}
            }),
            cx.subscribe(&opacity, |this, _, event: &SliderEvent, cx| match event {
                SliderEvent::Change(_) => cx.notify(),
                SliderEvent::Release(value) => {
                    this.set("/general/windowOpacity", (value.start() as u64).into(), cx);
                }
            }),
            cx.subscribe(&blur, |this, _, event: &SliderEvent, cx| match event {
                SliderEvent::Change(_) => cx.notify(),
                SliderEvent::Release(value) => {
                    this.set(
                        "/general/windowBlurRadius",
                        (value.start() as u64).into(),
                        cx,
                    );
                }
            }),
            cx.subscribe_in(&words, window, |this, input, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Blur | InputEvent::PressEnter { .. }) {
                    let text = input.read(cx).value().to_string();
                    if text == Prefs::get(cx).settings.word_chars {
                        return;
                    }
                    let valid = text.len() <= 256
                        && !text.chars().any(|c| c.is_control() && !c.is_whitespace());
                    if valid {
                        this.set("/terminal/wordCharAllowlist", text.into(), cx);
                    } else {
                        this.error = Some(t("Invalid terminal word characters.").into());
                        cx.notify();
                    }
                }
            }),
            cx.subscribe_in(&agents, window, |this, input, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Blur | InputEvent::PressEnter { .. }) {
                    let text = input.read(cx).value().to_string();
                    if text == Prefs::get(cx).settings.agent_commands {
                        return;
                    }
                    if text.len() <= 256 && !text.chars().any(char::is_control) {
                        this.set("/terminal/agentCommands", text.into(), cx);
                    }
                }
            }),
            cx.observe_global_in::<Prefs>(window, |this, window, cx| this.sync(window, cx)),
        ];
        for (at, input) in numbers.iter().enumerate() {
            events.push(cx.subscribe_in(
                input,
                window,
                move |this, input, event: &InputEvent, window, cx| {
                    if !matches!(event, InputEvent::Blur | InputEvent::PressEnter { .. }) {
                        return;
                    }
                    let field = &NUMBERS[at];
                    let text = input.read(cx).value().to_string();
                    let current = field.text(&Prefs::get(cx).settings);
                    if text == current {
                        return;
                    }
                    match field.parse(&text) {
                        Some(value) => this.set(field.pointer, value, cx),
                        None => {
                            input.update(cx, |input, cx| input.set_value(current, window, cx));
                            this.error = Some(field.error().into());
                            cx.notify();
                        }
                    }
                },
            ));
        }
        Self {
            data,
            checking_updates: false,
            error: None,
            codex: None,
            hooks: None,
            ai: ai::Panel::new(&settings.ai, window, cx),
            prompt_preview: None,
            focus,
            destination: "General",
            tab: "Appearance",
            search,
            result: 0,
            reveal: None,
            scroll: ScrollHandle::new(),
            opacity,
            blur,
            numbers,
            words,
            agents,
            menu: None,
            bounds: Rc::default(),
            latency_input: None,
            confirm_restore: false,
            confirm_clear_trace: false,
            background_aspect,
            picker: None,
            picker_only: false,
            shortcuts: shortcuts::Shortcuts::new(window, cx),
            _events: events,
        }
    }

    /// Bring the fields back in step with preferences changed elsewhere.
    fn sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let settings = Prefs::get(cx).settings.clone();
        let fields = NUMBERS
            .iter()
            .zip(&self.numbers)
            .map(|(field, input)| (input, field.text(&settings)))
            .chain([
                (&self.words, settings.word_chars.clone()),
                (&self.agents, settings.agent_commands.clone()),
            ]);
        for (input, text) in fields.collect::<Vec<_>>() {
            if input.read(cx).value() != text.as_str() && !input.focus_handle(cx).is_focused(window)
            {
                input.update(cx, |input, cx| input.set_value(text, window, cx));
            }
        }
        self.sync_ai(window, cx);
        cx.notify();
    }

    pub(crate) fn saved_view(&self) -> crate::workspace::state::Settings {
        crate::workspace::state::Settings {
            open: !self.picker_only,
            destination: self.destination.into(),
            tab: self.tab.into(),
        }
    }

    /// Go to one destination and tab, and to a row when one is named.
    pub fn show(
        &mut self,
        destination: &str,
        tab: &str,
        label: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        let Some(&(destination, tab, labels)) = SETTINGS
            .iter()
            .find(|(known, name, _)| *known == destination && *name == tab)
        else {
            return;
        };
        (self.destination, self.tab) = (destination, tab);
        self.reveal = labels
            .iter()
            .find(|known| Some(**known) == label)
            .map(|label| (*label, true));
        self.menu = None;
        self.shortcuts.stop_key_search();
        if destination == "Keyboard Shortcuts" {
            self.shortcuts.reload(cx);
        }
        self.scroll.set_offset(Point::default());
        cx.notify();
    }

    /// Close whatever is on top; the dialog itself last.
    fn dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.notify();
        if self.menu.take().is_some() || self.latency_input.take().is_some() {
        } else if self.confirm_restore {
            self.confirm_restore = false;
        } else if self.confirm_clear_trace {
            self.confirm_clear_trace = false;
        } else if self.shortcuts.editing() {
            self.shortcuts.stop_editing();
        } else if self.picker.is_some() {
            self.cancel_picker(window, cx);
            return;
        } else if !self.search.read(cx).value().is_empty() {
            self.search
                .update(cx, |search, cx| search.set_value("", window, cx));
            self.search.focus_handle(cx).focus(window, cx);
            return;
        } else {
            let changes = self.typed_changes(window, cx);
            if changes.is_empty() || !self.data.as_ref().is_some_and(DataDir::is_writable) {
                cx.emit(Event::Close);
            } else {
                self.write(changes, cx, |_, cx| cx.emit(Event::Close));
            }
        }
        self.focus.focus(window, cx);
    }

    fn open_menu(&mut self, id: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        let choices = choices(cx);
        let Some(choice) = choices.iter().find(|choice| choice.id == id) else {
            return;
        };
        let highlighted = choice
            .options
            .iter()
            .position(|(value, _)| *value == choice.value)
            .unwrap_or(0);
        let scroll = ScrollHandle::new();
        scroll.scroll_to_item(highlighted);
        self.menu = Some(Menu {
            id,
            highlighted,
            scroll,
        });
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn pick(
        &mut self,
        id: &'static str,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.menu = None;
        cx.notify();
        let choices = choices(cx);
        if let Some(choice) = choices.iter().find(|choice| choice.id == id)
            && let Some((value, _)) = choice.options.get(index)
            && *value != choice.value
        {
            if id == LATENCY_HOST && value == &Value::Bool(true) {
                let current = choice.value.as_str().unwrap_or_default().to_owned();
                let input = cx.new(|cx| InputState::new(window, cx).default_value(current));
                let events =
                    cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| {
                        if matches!(event, InputEvent::PressEnter { .. }) {
                            this.save_latency_host(window, cx);
                        }
                        cx.notify();
                    });
                input.focus_handle(cx).focus(window, cx);
                self.latency_input = Some((input, events));
            } else {
                self.set(choice.pointer, value.clone(), cx);
            }
        }
    }

    fn save_latency_host(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((input, _)) = &self.latency_input
            && let Ok(host) = settings::validate_host(&input.read(cx).value())
        {
            self.dismiss(window, cx);
            self.set(LATENCY_HOST, host.into(), cx);
        }
    }

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        if key == "escape" {
            self.dismiss(window, cx);
            return;
        }
        if self.latency_input.is_some() {
            return;
        }
        if let Some(menu) = &mut self.menu {
            let (id, at) = (menu.id, menu.highlighted);
            let count = choices(cx)
                .iter()
                .find(|choice| choice.id == id)
                .map_or(0, |choice| choice.options.len());
            match key {
                "up" => menu.highlighted = at.saturating_sub(1),
                "down" => menu.highlighted = (at + 1).min(count.saturating_sub(1)),
                "home" => menu.highlighted = 0,
                "end" => menu.highlighted = count.saturating_sub(1),
                "enter" | "space" => return self.pick(id, at, window, cx),
                _ => return,
            }
            menu.scroll.scroll_to_item(menu.highlighted);
            cx.notify();
            return;
        }
        // The arrows move through the sidebar and tabs while no field has focus.
        if !self.focus.is_focused(window) || self.picker.is_some() {
            return;
        }
        let mut destinations: Vec<&'static str> = SETTINGS.iter().map(|entry| entry.0).collect();
        destinations.dedup();
        let tabs: Vec<&'static str> = SETTINGS
            .iter()
            .filter(|entry| entry.0 == self.destination && !entry.1.is_empty())
            .map(|entry| entry.1)
            .collect();
        let step = |list: &[&'static str], current: &str, key: &str| {
            let at = list.iter().position(|item| *item == current)?;
            let next = match key {
                "up" | "left" => (at + list.len() - 1) % list.len(),
                "down" | "right" => (at + 1) % list.len(),
                "home" => 0,
                "end" => list.len() - 1,
                _ => return None,
            };
            list.get(next).copied()
        };
        match key {
            "up" | "down" | "home" | "end" => {
                self.save_typed(window, cx);
                if let Some(next) = step(&destinations, self.destination, key) {
                    let tab = first_tab(next);
                    self.show(next, tab, None, cx);
                }
            }
            "left" | "right" => {
                self.save_typed(window, cx);
                if let Some(next) = step(&tabs, self.tab, key) {
                    self.show(self.destination, next, None, cx);
                }
            }
            _ => {}
        }
    }
}

fn first_tab(destination: &str) -> &'static str {
    SETTINGS
        .iter()
        .find(|entry| entry.0 == destination)
        .map_or("", |entry| entry.1)
}

impl SettingsPanel {
    /// Modal dialogs above the settings panel.
    fn confirm(&self, theme: Theme, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if let Some((input, _)) = &self.latency_input {
            let value = input.read(cx).value();
            let valid = settings::validate_host(&value).is_ok();
            let label = t("Hostname or IPv4 address");
            let dialog = modal(theme)
                .child(heading("globe", t("Menu bar latency"), theme))
                .child(crate::ui::dialog_field(
                    label,
                    field(input, label, theme, window, cx),
                    theme,
                ))
                .when(!valid && !value.is_empty(), |d| {
                    d.child(div().text_color(rgb(theme.error)).child(t(
                        "Enter a hostname or IPv4 address without a URL, port, or options.",
                    )))
                })
                .child(
                    crate::ui::dialog_footer(theme)
                        .child(
                            crate::ui::dialog_button(
                                "latency-cancel",
                                t("Cancel"),
                                crate::ui::Kind::Plain,
                                true,
                                theme,
                            )
                            .on_click(cx.listener(|this, _, window, cx| this.dismiss(window, cx))),
                        )
                        .child(
                            crate::ui::dialog_button(
                                "latency-save",
                                t("Save"),
                                crate::ui::Kind::Primary,
                                valid,
                                theme,
                            )
                            .when(valid, |b| {
                                b.on_click(cx.listener(|this, _, window, cx| {
                                    this.save_latency_host(window, cx)
                                }))
                            }),
                        ),
                );
            return Some(overlay("latency-backdrop", dialog, cx));
        }
        if self.confirm_clear_trace {
            let dialog = modal(theme)
                .child(heading("trash", t("Clear trace history?"), theme))
                .child(div().text_color(rgb(theme.secondary)).child(t(
                    "Saved traceroute results are removed. Settings and hosts are kept.",
                )))
                .child(
                    crate::ui::dialog_footer(theme)
                        .child(
                            crate::ui::dialog_button(
                                "clear-trace-cancel",
                                t("Cancel"),
                                crate::ui::Kind::Plain,
                                true,
                                theme,
                            )
                            .on_click(cx.listener(|this, _, window, cx| this.dismiss(window, cx))),
                        )
                        .child(
                            crate::ui::dialog_button(
                                "clear-trace-confirm",
                                t("Clear history"),
                                crate::ui::Kind::Danger,
                                true,
                                theme,
                            )
                            .on_click(cx.listener(|this, _, _, cx| this.clear_trace_history(cx))),
                        ),
                );
            return Some(overlay("clear-trace-backdrop", dialog, cx));
        }
        if !self.confirm_restore {
            return None;
        }
        let dialog = modal(theme)
            .child(heading("discard", t("Restore default settings?"), theme))
            .child(div().text_color(rgb(theme.secondary)).child(t(
                "Resets all app preferences. Keeps custom shortcuts, hosts, and history.",
            )))
            .child(
                crate::ui::dialog_footer(theme)
                    .child(
                        crate::ui::dialog_button(
                            "restore-cancel",
                            t("Cancel"),
                            crate::ui::Kind::Plain,
                            true,
                            theme,
                        )
                        .on_click(cx.listener(|this, _, window, cx| this.dismiss(window, cx))),
                    )
                    .child(
                        crate::ui::dialog_button(
                            "restore-confirm",
                            t("Restore defaults"),
                            crate::ui::Kind::Primary,
                            true,
                            theme,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.restore(cx))),
                    ),
            );
        Some(overlay("restore-backdrop", dialog, cx))
    }
}

/// A small dialog box above the settings dialog.
fn modal(theme: Theme) -> Div {
    crate::ui::dialog(theme)
        .w(px(420.))
        .font_family(".SystemUIFont")
}

fn heading(glyph: &'static str, title: impl Into<SharedString>, theme: Theme) -> Div {
    crate::ui::dialog_title(glyph, title, theme)
}

/// Dim everything behind `dialog`; a click outside dismisses it.
fn overlay(id: &'static str, dialog: Div, cx: &mut Context<SettingsPanel>) -> AnyElement {
    crate::ui::scrim()
        .id(id)
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, window, cx| this.dismiss(window, cx)),
        )
        .child(
            dialog
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .dialog_in("overlay-dialog"),
        )
        .into_any_element()
}

impl Render for SettingsPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Prefs::get(cx).theme;
        let needs_preview = self.destination == "Terminal"
            && self.tab == "Input"
            && Prefs::get(cx).settings.terminal_input != TerminalInput::Rakit
            && self.search.read(cx).value().is_empty();
        if needs_preview && self.prompt_preview.is_none() {
            let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            self.prompt_preview = Some((stop.clone(), None));
            let task = cx.background_spawn(async move { rakit_terminal::preview_prompt(&stop) });
            cx.spawn(async move |panel, cx| {
                let preview = task.await;
                let _ = panel.update(cx, |panel, cx| {
                    if let Some((_, text)) = panel.prompt_preview.as_mut() {
                        *text = Some(preview.unwrap_or_else(|| {
                            t("Unable to preview the shell prompt.").to_owned()
                        }));
                    }
                    cx.notify();
                });
            })
            .detach();
        }
        let viewport = window.viewport_size();
        let choices = choices(cx);
        // A chosen search result clears the search once a window is at hand.
        if self.result == usize::MAX {
            self.result = 0;
            self.search
                .update(cx, |search, cx| search.set_value("", window, cx));
            self.focus.focus(window, cx);
        }
        let root = div()
            .absolute()
            .inset_0()
            .track_focus(&self.focus)
            .capture_action(cx.listener(|this, _: &Escape, window, cx| {
                cx.stop_propagation();
                this.dismiss(window, cx);
            }))
            .capture_action(cx.listener(|this, _: &MoveUp, _, cx| this.move_result(false, cx)))
            .capture_action(cx.listener(|this, _: &MoveDown, _, cx| this.move_result(true, cx)))
            .capture_action(
                cx.listener(|this, _: &crate::workspace::FindTerminal, window, cx| {
                    cx.stop_propagation();
                    let input = if this.destination == "Keyboard Shortcuts" {
                        this.shortcuts.search()
                    } else {
                        this.search.clone()
                    };
                    input.focus_handle(cx).focus(window, cx);
                }),
            )
            .on_key_down(cx.listener(Self::key_down));
        if self.picker_only {
            return root.children(self.picker(theme, window, cx));
        }
        let shortcuts = self.destination == "Keyboard Shortcuts";
        let query = self.search.read(cx).value().trim().to_lowercase();
        let searching = !query.is_empty() && !shortcuts;
        let segment = |name: &'static str, glyph: &'static str, cx: &mut Context<Self>| {
            let chosen = self.destination == name;
            crate::ui::list_row(name, chosen, theme)
                .h(px(crate::ui::CONTROL_HEIGHT))
                .gap(px(9.))
                // Lines the icon up with the one in the search field above.
                .px(px(10.))
                .text_color(rgb(if chosen {
                    theme.heading
                } else {
                    theme.secondary
                }))
                .when(chosen, |row| row.font_weight(FontWeight::MEDIUM))
                .child(icon(
                    glyph,
                    15.,
                    if chosen {
                        theme.accent
                    } else {
                        theme.secondary
                    },
                ))
                .child(t(name))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.search
                        .update(cx, |search, cx| search.set_value("", window, cx));
                    this.show(name, first_tab(name), None, cx);
                    this.focus.focus(window, cx);
                }))
        };
        let general = segment("General", "settings", cx);
        let terminal = segment("Terminal", "terminal", cx);
        let network = segment("Network Tools", "globe", cx);
        let ai = segment("AI", "sparkles", cx);
        let keyboard = segment("Keyboard Shortcuts", "text-cursor-input", cx);
        let tabs: Vec<_> = SETTINGS
            .iter()
            .filter(|(destination, tab, _)| *destination == self.destination && !tab.is_empty())
            .map(|&(destination, tab, _)| {
                let chosen = self.tab == tab;
                crate::ui::segment(tab, t(tab), chosen, theme)
                    .tab_index(0)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.show(destination, tab, None, cx);
                        this.focus.focus(window, cx);
                    }))
            })
            .collect();
        let has_tabs = !tabs.is_empty() && !searching;
        let body: Vec<AnyElement> = if searching {
            let results = self.results(&query, theme, cx);
            results
                .into_iter()
                .map(IntoElement::into_any_element)
                .collect()
        } else if shortcuts {
            vec![self.shortcuts_page(theme, cx)]
        } else {
            let page = self.page(&choices, theme, window, cx);
            page.into_iter()
                .map(IntoElement::into_any_element)
                .collect()
        };
        let empty = body.is_empty();
        let menu = self.options_menu(&choices, theme, cx);
        let header = div()
            .flex_none()
            .h(px(48.))
            .flex()
            .items_center()
            .gap(px(6.))
            .pl(px(20.))
            .pr(px(10.))
            .text_size(ui_text(13.))
            .child(div().text_color(rgb(theme.muted)).child(t("Settings")))
            .child(icon("chevron-right", 12., theme.muted))
            .child(
                div()
                    .flex_1()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(theme.heading))
                    .child(t(self.destination)),
            )
            .when(!shortcuts, |header| {
                header.child(
                    icon_button("settings-restore", "discard", t("Restore defaults"), theme)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.confirm_restore = true;
                            this.focus.focus(window, cx);
                            cx.notify();
                        })),
                )
            })
            .child(
                icon_button("settings-close", "x", t("Close"), theme)
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(Event::Close))),
            );
        // Sets the groups of categories apart.
        let divider = || {
            div()
                .flex_none()
                .h(px(1.))
                .mx(px(10.))
                .my(px(4.))
                .bg(rgb(theme.line))
        };
        let sidebar = div()
            .flex_none()
            .w(px(200.))
            .flex()
            .flex_col()
            .bg(rgb(theme.panel))
            // The dialog does not clip to its corners: each side rounds its own.
            .rounded_l(px(crate::ui::CARD_RADIUS - 1.))
            .child(
                div()
                    .h(px(48.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .px(px(8.))
                    // The shortcuts page has its own search.
                    .when(!shortcuts, |top| {
                        top.child(crate::ui::text_field(
                            &self.search,
                            t("Search settings"),
                            Some("search"),
                            Vec::new(),
                            window,
                            cx,
                            theme,
                        ))
                    }),
            )
            .child(
                div()
                    .id("settings-categories")
                    .min_h_0()
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .px(px(8.))
                    .pt(px(4.))
                    .pb(px(8.))
                    .child(general)
                    .child(divider())
                    .child(terminal)
                    .child(network)
                    .child(divider())
                    .child(ai)
                    .child(divider())
                    .child(keyboard),
            )
            .child(div().flex_1())
            .child(
                div().px(px(8.)).child(
                    button(
                        "check-updates",
                        if self.checking_updates {
                            t("Checking…")
                        } else {
                            t("Check for Updates")
                        },
                        theme,
                    )
                    .w_full()
                    .debug_selector(|| "check-updates".into())
                    .when(!self.checking_updates, |button| {
                        button.on_click(cx.listener(|_, _, _, cx| cx.emit(Event::CheckUpdates)))
                    }),
                ),
            )
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_between()
                    .pl(px(17.))
                    .pr(px(8.))
                    .py(px(6.))
                    .text_size(ui_text(11.))
                    .text_color(rgb(theme.muted))
                    .child(concat!("Version ", env!("CARGO_PKG_VERSION")))
                    .when_some(self.data.as_ref(), |row, data| {
                        let path = data.root().to_owned();
                        row.child(
                            icon_button(
                                "settings-folder",
                                "folder-open",
                                t("Open settings folder"),
                                theme,
                            )
                            .on_click(move |_, _, cx| cx.open_with_system(&path)),
                        )
                    }),
            );
        let content = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .bg(rgb(theme.terminal.background))
            .rounded_r(px(crate::ui::CARD_RADIUS - 1.))
            .child(header)
            .children(shortcuts.then(|| self.shortcuts_toolbar(theme, window, cx)))
            .when(has_tabs, |content| {
                content.child(
                    div()
                        .flex_none()
                        .flex()
                        .px(px(20.))
                        .child(crate::ui::segmented(theme).children(tabs)),
                )
            })
            .child(
                div()
                    .id("settings-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .flex()
                    .flex_col()
                    .gap(px(24.))
                    .px(px(20.))
                    .pt(px(16.))
                    .pb(px(20.))
                    .children(self.error.clone().map(|error| {
                        div()
                            .flex_none()
                            .px(px(10.))
                            .py(px(7.))
                            .rounded(px(5.))
                            .border_1()
                            .border_color(rgb(theme.warning))
                            .text_color(rgb(theme.warning))
                            .child(i18n::translate(&error))
                    }))
                    .child(
                        div()
                            .flex_none()
                            .flex()
                            .flex_col()
                            .gap(px(24.))
                            .children(body)
                            .drop_in(ElementId::Name(
                                format!("settings-{}-{}", self.destination, self.tab).into(),
                            )),
                    )
                    .when(empty, |list| {
                        list.child(div().text_color(rgb(theme.muted)).child(t("No results.")))
                    }),
            );
        let dialog = div()
            .occlude()
            .w(px(960.).min(viewport.width - px(48.)))
            .h(px(760.).min(viewport.height - px(96.)))
            .flex()
            .overflow_hidden()
            .rounded(px(crate::ui::CARD_RADIUS))
            .border_1()
            .border_color(rgb(theme.line))
            .bg(rgb(theme.terminal.background))
            .shadow_lg()
            .font_family(".SystemUIFont")
            .text_size(ui_text(12.))
            .line_height(ui_text(17.))
            .text_color(rgb(theme.text))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .flex()
            .child(sidebar)
            .child(content);
        root.child(
            div()
                .id("settings-backdrop")
                .absolute()
                .inset_0()
                .occlude()
                .flex()
                .justify_center()
                .items_center()
                .bg(rgba(0x0000_0066))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|_, _, _, cx| cx.emit(Event::Close)),
                )
                .child(dialog.dialog_in("settings-window")),
        )
        .children(menu)
        .children(self.confirm(theme, window, cx))
        .children(self.picker(theme, window, cx))
        .children(self.shortcut_editor(theme, cx))
    }
}
