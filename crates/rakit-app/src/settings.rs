//! RaKit's Settings dialog. Changes apply at once and are saved in isolated profiles.

mod ai;
mod pickers;
mod shortcuts;

use crate::motion::Motion;
use crate::prefs::ui_text;
use crate::{
    icons::{icon, icon_button},
    prefs::Prefs,
    ui::{Enabled, button},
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
use rakit_terminal::agent::hooks;
use serde_json::{Value, json};
use std::{cell::RefCell, collections::HashMap, rc::Rc};

/// RaKit's settings that exist here, searched here and in the palette.
pub const SETTINGS: &[(&str, &str, &[&str])] = &[
    (
        "General",
        "Appearance",
        &[
            "Appearance mode",
            "Color theme",
            "Accent color",
            "Window opacity",
            "Window blur radius",
            "UI font size",
            "Code editor font size",
            "Language",
            "Match terminal font size",
            "Notes font size",
        ],
    ),
    #[cfg(target_os = "linux")]
    (
        "General",
        "System Tray",
        &["Show tray icon", "Close to tray", "Hide from taskbar"],
    ),
    #[cfg(target_os = "macos")]
    (
        "General",
        "Menu Bar",
        &[
            "Close to menu bar",
            "Hide from Dock",
            "Enable menu bar",
            "Menu bar latency",
            "Latency display",
            "Network speed",
            "Network speed update interval",
            "Menu bar font size",
            "Top Processes",
            "Ping Workspaces",
            "SSH Workspaces",
            "Notes Workspaces",
            "Database Workspaces",
        ],
    ),
    (
        "Terminal",
        "Appearance",
        &[
            "Terminal font",
            "Font weight",
            "Font size",
            "Line height",
            "Thin strokes",
            "Show ligatures in terminal",
            "Cursor type",
            "Blinking cursor",
            "Terminal tab layout",
            "Terminal Background",
            "Show sticky command headers",
            "Show the start screen in empty terminals",
            "Scrollback",
        ],
    ),
    (
        "Terminal",
        "Input",
        &[
            "Input type",
            "Pair quotes and brackets",
            if cfg!(target_os = "linux") {
                "Alt as Meta"
            } else {
                "Option as Meta"
            },
            "Autosuggestions",
            "Tab key behavior",
            "Completions while typing",
            "Smart Select",
            "Word characters",
        ],
    ),
    (
        "Terminal",
        "Agents",
        &[
            "Show the agent bar",
            "Extra agent commands",
            "Agent notifications",
            "Status over SSH",
            "Claude Code status hooks",
            "Codex status hooks",
            "Gemini CLI status hooks",
            "Antigravity status hooks",
            "Copilot CLI status hooks",
            "Droid status hooks",
            "Amp status plugin",
        ],
    ),
    (
        "Terminal",
        "Notifications",
        &["Long command notifications", "Minimum command duration"],
    ),
    (
        "Terminal",
        "Quake",
        &[
            "Quake mode",
            "Global hotkey",
            "Quake animation",
            "Quake width",
            "Quake height",
        ],
    ),
    (
        "Network Tools",
        "Ping",
        &[
            "Ping interval",
            "Ping notifications",
            "Notify after missed replies",
            "Resume Ping on startup",
        ],
    ),
    (
        "Network Tools",
        "Traceroute",
        &[
            "Maximum hops",
            "Probe timeout",
            "Save trace history",
            "Trace history",
        ],
    ),
    #[cfg(target_os = "macos")]
    (
        "Network Tools",
        "Port Scan",
        &["Connection timeout", "Concurrent connections"],
    ),
    (
        "AI",
        "",
        &[
            "Enable AI integration",
            "Provider",
            "Preset",
            "Available models",
            "Command suggestions",
            "Ask AI and Explain error",
            "AI commit messages",
            "AI in Notes",
            "AI in the SQL editor",
            "Custom instructions",
            "Server URL",
            "Model",
            "Reasoning effort",
            "API key",
            "Test connection",
        ],
    ),
    ("Keyboard Shortcuts", "", &["Keyboard Shortcuts"]),
];

const READ_ONLY: &str = "The RaKit profile is read-only until the port is validated.";

pub enum Event {
    Changed,
    Close,
}

/// A numeric field: pointer, unit, range and whether it takes tenths.
struct Number {
    pointer: &'static str,
    unit: &'static str,
    min: f64,
    max: f64,
    tenths: bool,
}

const UI_FONT_SCALE: &str = "/general/uiFontScale";

const CODE_EDITOR_FONT_SIZE: &str = "/general/codeEditorFontSize";
const NUMBERS: [Number; 15] = [
    number(CODE_EDITOR_FONT_SIZE, "px", 10., 24.),
    number(UI_FONT_SCALE, "%", 90., 120.),
    number("/terminal/scrollback", "lines", 100., 20_000.),
    number("/terminal/fontSize", "px", 10., 24.),
    number("/terminal/notesFontSize", "px", 10., 24.),
    Number {
        tenths: true,
        ..number("/terminal/lineHeight", "×", 1., 2.)
    },
    number("/terminal/quake/widthPercent", "%", 1., 100.),
    number("/terminal/quake/heightPercent", "%", 1., 100.),
    number(
        "/terminal/notifications/longCommandSeconds",
        "seconds",
        5.,
        3600.,
    ),
    number("/ping/intervalSeconds", "seconds", 1., 60.),
    number("/ping/notificationMisses", "", 1., 300.),
    number("/portScan/timeoutMs", "ms", 100., 5000.),
    number("/portScan/concurrency", "", 1., 128.),
    number("/traceroute/maxHops", "", 1., 30.),
    number("/traceroute/waitSeconds", "seconds", 1., 5.),
];

const fn number(pointer: &'static str, unit: &'static str, min: f64, max: f64) -> Number {
    Number {
        pointer,
        unit,
        min,
        max,
        tenths: false,
    }
}

impl Number {
    fn text(&self, settings: &Settings) -> String {
        match self.pointer {
            CODE_EDITOR_FONT_SIZE => settings.code_editor_font_size.to_string(),
            UI_FONT_SCALE => settings.ui_font_scale.to_string(),
            "/terminal/scrollback" => settings.scrollback.to_string(),
            "/terminal/fontSize" => settings.font_size.to_string(),
            // RaKit shows the terminal size while Notes follows it.
            "/terminal/notesFontSize" if settings.notes_match_terminal => {
                settings.font_size.to_string()
            }
            "/terminal/notesFontSize" => settings.notes_font_size.to_string(),
            "/terminal/lineHeight" => {
                let height = (f64::from(settings.line_height) * 10.).round() / 10.;
                height.to_string()
            }
            "/terminal/quake/widthPercent" => settings.quake_width.to_string(),
            "/terminal/quake/heightPercent" => settings.quake_height.to_string(),
            "/ping/intervalSeconds" => settings.ping_interval_seconds.to_string(),
            "/ping/notificationMisses" => settings.ping_notification_misses.to_string(),
            "/portScan/timeoutMs" => settings.port_scan_timeout_ms.to_string(),
            "/portScan/concurrency" => settings.port_scan_concurrency.to_string(),
            "/traceroute/maxHops" => settings.trace_max_hops.to_string(),
            "/traceroute/waitSeconds" => settings.trace_wait_seconds.to_string(),
            _ => settings.long_command_seconds.to_string(),
        }
    }

    fn parse(&self, text: &str) -> Option<Value> {
        let value: f64 = text.trim().parse().ok()?;
        if !(self.min..=self.max).contains(&value) {
            return None;
        }
        if self.tenths {
            let tenths = value * 10.;
            ((tenths - tenths.round()).abs() < 1e-6).then(|| json!(tenths.round() / 10.))
        } else {
            (value.fract() == 0.).then(|| json!(value as u64))
        }
    }

    fn error(&self) -> String {
        if self.tenths {
            tf(
                "Enter a number from {0} to {1} in increments of 0.1.",
                &[&self.min.to_string(), &self.max.to_string()],
            )
        } else {
            tf(
                "Enter a whole number from {0} to {1}.",
                &[&self.min.to_string(), &self.max.to_string()],
            )
        }
    }
}

/// A setting with its current value and the values it can take.
struct Choice {
    /// Names the control; two controls may share a pointer.
    id: &'static str,
    pointer: &'static str,
    value: Value,
    options: Vec<(Value, String)>,
}

fn choice<const N: usize>(
    pointer: &'static str,
    value: impl Into<Value>,
    options: [(Value, &str); N],
) -> Choice {
    Choice {
        id: pointer,
        pointer,
        value: value.into(),
        options: options
            .into_iter()
            .map(|(value, name)| (value, name.to_owned()))
            .collect(),
    }
}

fn switch(pointer: &'static str, value: bool) -> Choice {
    choice(
        pointer,
        value,
        [(json!(false), t("Off")), (json!(true), "On")],
    )
}

#[cfg(target_os = "linux")]
const MODIFIERS: [(&str, &str); 4] = [
    ("Ctrl+Alt", "Ctrl+Alt"),
    ("Ctrl+Alt+Shift", "Ctrl+Alt+Shift"),
    ("Ctrl+Super", "Ctrl+Super"),
    ("Super+Shift", "Super+Shift"),
];
#[cfg(not(target_os = "linux"))]
const MODIFIERS: [(&str, &str); 4] = [
    ("Ctrl+Alt", "⌃⌥"),
    ("Ctrl+Alt+Shift", "⌃⌥⇧"),
    ("Ctrl+Super", "⌃⌘"),
    ("Super+Shift", "⌘⇧"),
];
const LATENCY_HOST: &str = "/systray/latencyHost";
const HOTKEY: &str = "/terminal/quake/shortcut";

fn quake_keys() -> impl Iterator<Item = String> {
    std::iter::once("Backquote".to_owned())
        .chain(
            "ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789"
                .chars()
                .map(String::from),
        )
        .chain((1..=12).map(|index| format!("F{index}")))
}

fn choices(cx: &App) -> Vec<Choice> {
    let prefs = Prefs::get(cx);
    let s = &prefs.settings;
    let quake = s
        .quake_enabled
        .unwrap_or_else(|| DataDir::from_env().is_ok_and(|data| !data.is_isolated()));
    #[cfg(target_os = "linux")]
    let quake = s.quake_enabled.unwrap_or(quake && crate::quake::x11(cx));
    let (modifier, key) = s
        .quake_shortcut
        .rsplit_once('+')
        .unwrap_or(("Super+Shift", "X"));
    let menu = &s.menu_bar;
    #[cfg(target_os = "linux")]
    let fonts = Prefs::fonts(cx);
    #[cfg(not(target_os = "linux"))]
    let fonts: &[String] = &[];
    let mut choices = vec![
        switch(SHOW_TERMINAL_SHORTCUTS, s.show_terminal_shortcuts),
        switch("/general/closeToTray", menu.close_to_tray),
        switch("/general/hideFromDock", menu.hide_from_dock),
        #[cfg(target_os = "linux")]
        switch("/systray/showIcon", menu.show_icon),
        switch("/systray/enabled", menu.enabled),
        switch("/systray/networkSpeed", menu.network_speed),
        switch("/ping/notifications", s.ping_notifications),
        switch("/ping/resumeOnStartup", s.ping_resume_on_startup),
        switch("/traceroute/saveHistory", s.trace_save_history),
        choice(
            "/general/theme",
            s.theme.clone(),
            [
                (json!("system"), t("System")),
                (json!("dark"), t("Dark")),
                (json!("light"), t("Light")),
            ],
        ),
        choice(
            "/general/accentColor",
            s.accent.clone(),
            [
                (json!("blue"), t("Blue")),
                (json!("purple"), t("Purple")),
                (json!("pink"), t("Pink")),
                (json!("orange"), t("Orange")),
                (json!("green"), t("Green")),
                (json!("teal"), t("Teal")),
            ],
        ),
        choice(
            "/general/language",
            s.language.clone(),
            [
                (json!("en"), "English (EN)"),
                (json!("id"), "Bahasa Indonesia (ID)"),
            ],
        ),
        Choice {
            id: "/terminal/fontFamily",
            pointer: "/terminal/fontFamily",
            value: prefs.terminal_font(cx).into(),
            options: FONTS
                .iter()
                .filter(|name| {
                    !cfg!(target_os = "linux") || fonts.iter().any(|font| font == **name)
                })
                .map(|name| (json!(name), (*name).to_owned()))
                .collect(),
        },
        choice(
            "/terminal/fontWeight",
            u64::from(s.font_weight),
            [
                (json!(400), t("Normal")),
                (json!(500), t("Medium")),
                (json!(700), t("Bold")),
            ],
        ),
        choice(
            "/terminal/thinStrokes",
            s.thin_strokes.clone(),
            [
                (json!("off"), t("Off")),
                (json!("highDpi"), t("On high-DPI displays")),
                (json!("always"), t("Always")),
            ],
        ),
        switch("/terminal/notifications/codex", s.notify_codex),
        switch("/terminal/fontLigatures", s.ligatures),
        switch("/terminal/notesMatchTerminal", s.notes_match_terminal),
        choice(
            "/terminal/cursorStyle",
            match s.cursor {
                settings::Cursor::Bar => "bar",
                settings::Cursor::Block => "block",
                settings::Cursor::Underline => "underline",
            },
            [
                (json!("bar"), t("Bar")),
                (json!("block"), t("Block")),
                (json!("underline"), t("Underline")),
            ],
        ),
        switch("/terminal/cursorBlink", s.cursor_blink),
        choice(
            "/terminal/inputType",
            match s.terminal_input {
                TerminalInput::Rakit => "rakit",
                TerminalInput::Ps1 => "shell",
                TerminalInput::Raw => "raw",
            },
            [
                (json!("rakit"), "RaKit"),
                (json!("shell"), t("Shell (PS1)")),
                (json!("raw"), t("Shell (Raw)")),
            ],
        ),
        choice(
            "/terminal/tabLayout",
            if s.vertical_tabs {
                "vertical"
            } else {
                "horizontal"
            },
            [
                (json!("horizontal"), t("Horizontal")),
                (json!("vertical"), t("Vertical")),
            ],
        ),
        #[cfg(target_os = "linux")]
        if crate::quake::x11(cx) {
            choice(
                "/terminal/optionAsMeta",
                s.option_as_meta_mode.clone(),
                [
                    (json!("none"), t("None")),
                    (json!("left"), t("Left Alt")),
                    (json!("right"), t("Right Alt")),
                    (json!("both"), t("Both Alt keys")),
                ],
            )
        } else {
            choice(
                "/terminal/optionAsMeta",
                if s.option_as_meta_mode == "none" {
                    "none"
                } else {
                    "both"
                }
                .to_string(),
                [
                    (json!("none"), t("None")),
                    (json!("both"), t("Both Alt keys")),
                ],
            )
        },
        #[cfg(not(target_os = "linux"))]
        choice(
            "/terminal/optionAsMeta",
            s.option_as_meta_mode.clone(),
            [
                (json!("none"), t("None")),
                (json!("left"), t("Left Option")),
                (json!("right"), t("Right Option")),
                (json!("both"), t("Both Option keys")),
            ],
        ),
        switch("/terminal/stickyHeaders", s.sticky_headers),
        switch("/terminal/pairBrackets", s.pair_brackets),
        switch("/terminal/agentBar", s.agent_bar),
        switch("/terminal/autosuggestions", s.autosuggestions),
        choice(
            "/terminal/tabBehavior",
            s.tab_behavior.clone(),
            [
                (json!("completions"), t("Open completions menu")),
                (json!("autosuggestions"), t("Accept autosuggestion")),
            ],
        ),
        switch(
            "/terminal/completionsWhileTyping",
            s.completions_while_typing,
        ),
        switch("/terminal/smartSelect", s.smart_select),
        switch(
            "/terminal/notifications/longCommands",
            s.notify_long_commands,
        ),
        switch("/terminal/quake/enabled", quake),
        Choice {
            id: "quake-modifiers",
            pointer: HOTKEY,
            value: s.quake_shortcut.clone().into(),
            options: MODIFIERS
                .iter()
                .map(|(value, name)| (json!(format!("{value}+{key}")), (*name).to_owned()))
                .collect(),
        },
        Choice {
            id: "quake-key",
            pointer: HOTKEY,
            value: s.quake_shortcut.clone().into(),
            options: quake_keys()
                .map(|next| {
                    let name = if next == "Backquote" { "`" } else { &next };
                    (json!(format!("{modifier}+{next}")), name.to_owned())
                })
                .collect(),
        },
        choice(
            "/terminal/quake/animation",
            s.quake_animation.clone(),
            [
                (json!("off"), t("Off")),
                (json!("slide"), t("Slide")),
                (json!("fade"), t("Fade")),
                (json!("genie"), t("Genie")),
            ],
        ),
    ];
    ai::append_choices(&mut choices, &s.ai, &s.ai_features, cx);
    let mut host = choice(
        LATENCY_HOST,
        json!(menu.latency_host),
        [(Value::Null, t("Off"))],
    );
    for address in ["google.com", "1.1.1.1", "facebook.com", "youtube.com"] {
        host.options.push((json!(address), address.into()));
    }
    if let Some(address) = &menu.latency_host
        && !host.options.iter().any(|(value, _)| value == address)
    {
        host.options.push((json!(address), address.clone()));
    }
    host.options.push((Value::Bool(true), t("Custom…").into()));
    choices.push(host);
    choices.push(Choice {
        id: "/systray/networkSpeedUpdateSeconds",
        pointer: "/systray/networkSpeedUpdateSeconds",
        value: json!(menu.speed_seconds),
        options: (1..=5)
            .map(|seconds| (json!(seconds), format!("{seconds} s")))
            .collect(),
    });
    let mut size = choice(
        "/systray/fontSize",
        json!(menu.font_size),
        [(Value::Null, t("Default"))],
    );
    size.options
        .extend((10..=16).map(|size| (json!(size), format!("{size} pt"))));
    choices.push(size);
    choices.extend(
        POPUP_SECTIONS
            .into_iter()
            .zip(menu.sections)
            .map(|((path, _), enabled)| switch(path, enabled)),
    );

    choices
}

/// The settings row of each agent's status hooks, in `hooks::Agent::ALL` order.
const HOOK_ROWS: [(&str, &str); 7] = [
    (
        "Claude Code status hooks",
        "Adds hooks to ~/.claude/settings.json. A backup is kept.",
    ),
    (
        "Codex status hooks",
        "Adds hooks to ~/.codex/hooks.json. Restart Codex, then trust them in /hooks.",
    ),
    (
        "Gemini CLI status hooks",
        "Adds hooks to ~/.gemini/settings.json. Restart Gemini CLI.",
    ),
    (
        "Antigravity status hooks",
        "Adds hooks to ~/.gemini/config/hooks.json. Waiting for approval is not reported.",
    ),
    (
        "Copilot CLI status hooks",
        "Creates ~/.copilot/hooks/rakit.json. Restart Copilot CLI.",
    ),
    (
        "Droid status hooks",
        "Adds hooks to ~/.factory/settings.json, or hooks.json if it exists.",
    ),
    (
        "Amp status plugin",
        "Creates ~/.config/amp/plugins/rakit.ts. Waiting for approval is not reported.",
    ),
];

/// The open list of a select.
struct Menu {
    id: &'static str,
    highlighted: usize,
    scroll: ScrollHandle,
}

pub struct SettingsPanel {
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
        let checked = cx.background_spawn(async move { rakit_terminal::codex::is_configured() });
        cx.spawn(async move |this, cx| {
            let configured = checked.await;
            let _ = this.update(cx, |this, cx| {
                this.codex = Some(configured);
                cx.notify();
            });
        })
        .detach();
        Self::check_hooks(cx);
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
            data: DataDir::from_env().ok(),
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

    fn set(&mut self, pointer: &str, value: Value, cx: &mut Context<Self>) {
        if pointer == ai::PRESET {
            return self.apply_preset(value.as_str().unwrap_or_default(), cx);
        }
        let settings = &Prefs::get(cx).settings;
        let hotkey = match pointer {
            HOTKEY => value.as_str().map(str::to_owned),
            "/terminal/quake/enabled" if value == json!(true) => {
                Some(settings.quake_shortcut.clone())
            }
            _ => None,
        };
        if let Some(hotkey) = hotkey
            && !crate::quake::available(&hotkey, cx)
        {
            self.error =
                Some(t("Quake hotkey is unavailable. Choose a different shortcut.").into());
            // Put the control back on the value that stays in effect.
            cx.update_global::<Prefs, _>(|_, _| {});
            cx.notify();
            return;
        }
        if pointer.starts_with("/ai/") {
            self.write_ai(vec![(pointer.to_owned(), value)], cx);
        } else {
            self.write(vec![(pointer, value)], cx, |_, _| {});
        }
    }

    /// Save changes off the main thread, then apply them. `saved` runs on success.
    fn write(
        &mut self,
        changes: Vec<(&str, Value)>,
        cx: &mut Context<Self>,
        saved: impl FnOnce(&mut Self, &mut Context<Self>) + 'static,
    ) {
        let changes: Vec<_> = changes
            .into_iter()
            .map(|(pointer, value)| (pointer.to_owned(), value))
            .collect();
        self.commit(
            move |data| {
                settings::update_many(
                    data,
                    changes
                        .iter()
                        .map(|(pointer, value)| (pointer.as_str(), value.clone()))
                        .collect(),
                )
            },
            cx,
            saved,
        );
    }

    fn commit(
        &mut self,
        write: impl FnOnce(&DataDir) -> Result<Settings, &'static str> + Send + 'static,
        cx: &mut Context<Self>,
        saved: impl FnOnce(&mut Self, &mut Context<Self>) + 'static,
    ) {
        let Some(data) = self.data.clone().filter(DataDir::is_writable) else {
            self.error = Some(READ_ONLY.into());
            // Put controls back on the value that stays in effect.
            cx.update_global::<Prefs, _>(|_, _| {});
            cx.notify();
            return;
        };
        let panel = cx.entity();
        crate::prefs::write_settings(data, write, cx, move |result, settings, cx| {
            panel.update(cx, |this, cx| {
                this.applied(result, settings, cx);
                if result.is_ok() {
                    saved(this, cx);
                }
            });
        });
    }

    fn applied(
        &mut self,
        result: Result<(), &'static str>,
        settings: Option<Settings>,
        cx: &mut Context<Self>,
    ) {
        cx.notify();
        self.error = result.err().map(Into::into);
        if let Some(updated) = settings {
            let language_changed = Prefs::get(cx).settings.language != updated.language;
            i18n::set_language(i18n::Language::from_code(&updated.language));
            cx.global_mut::<Prefs>().settings = updated;
            if language_changed {
                cx.refresh_windows();
            }
            cx.emit(Event::Changed);
        }
    }

    fn restore(&mut self, cx: &mut Context<Self>) {
        self.confirm_restore = false;
        let photo = Prefs::get(cx).settings.background_image.clone();
        self.commit(settings::restore, cx, move |_, cx| {
            if let Some(photo) = photo {
                crate::background::discard(photo, cx);
            }
        });
    }

    fn clear_trace_history(&mut self, cx: &mut Context<Self>) {
        self.confirm_clear_trace = false;
        cx.notify();
        let Some(data) = self.data.clone() else {
            self.error = Some(READ_ONLY.into());
            return;
        };
        let done =
            cx.background_spawn(
                async move { rakit_network::traceroute::remove_history(&data, None) },
            );
        cx.spawn(async move |this, cx| {
            let done = done.await;
            let _ = this.update(cx, |this, cx| {
                match done {
                    Ok(()) => cx.emit(Event::Changed),
                    Err(error) => this.error = Some(error.into()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn setup_codex(&mut self, cx: &mut Context<Self>) {
        if self.codex != Some(false) {
            return;
        }
        // docs/data.md: a development profile never edits the user's Codex setup.
        if self.data.as_ref().is_none_or(DataDir::is_isolated) {
            self.error = Some("Codex setup is disabled in development profiles.".into());
            cx.notify();
            return;
        }
        let done = cx.background_spawn(async move { rakit_terminal::codex::setup() });
        cx.spawn(async move |this, cx| {
            let done = done.await;
            let _ = this.update(cx, |this, cx| {
                match done {
                    Ok(()) => this.codex = Some(true),
                    Err(_) => {
                        this.error = Some("Unable to update the Codex configuration.".into());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn check_hooks(cx: &mut Context<Self>) {
        let checked =
            cx.background_spawn(async move { hooks::Agent::ALL.map(hooks::is_installed) });
        cx.spawn(async move |this, cx| {
            let installed = checked.await;
            let _ = this.update(cx, |this, cx| {
                this.hooks = Some(installed);
                cx.notify();
            });
        })
        .detach();
    }

    fn change_hooks(&mut self, agent: hooks::Agent, install: bool, cx: &mut Context<Self>) {
        // docs/data.md: a development profile never edits the user's agent setup.
        if self.data.as_ref().is_none_or(DataDir::is_isolated) {
            self.error = Some(t("Hook setup is disabled in development profiles.").into());
            cx.notify();
            return;
        }
        self.error = None;
        let done = cx.background_spawn(async move {
            if install {
                hooks::install(agent)
            } else {
                hooks::remove(agent)
            }
        });
        cx.spawn(async move |this, cx| {
            let done = done.await;
            let _ = this.update(cx, |this, cx| {
                if let Err(error) = done {
                    this.error = Some(t(error).into());
                }
                Self::check_hooks(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// The install and remove buttons for one agent's status hooks.
    fn hook_controls(&self, index: usize, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        let agent = hooks::Agent::ALL[index];
        let installed = self.hooks.map(|hooks| hooks[index]);
        let label = match installed {
            None => t("Checking…"),
            Some(true) => t("Installed"),
            Some(false) => t("Install hooks"),
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .child(
                button(("hooks-install", index), label, theme)
                    .enabled(installed == Some(false))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if installed == Some(false) {
                            this.change_hooks(agent, true, cx);
                        }
                    })),
            )
            // Removal is offered even for a partial install.
            .child(
                button(("hooks-remove", index), t("Remove hooks"), theme).on_click(
                    cx.listener(move |this, _, _, cx| this.change_hooks(agent, false, cx)),
                ),
            )
            .child(
                button(("hooks-copy-ssh", index), t("Copy for SSH"), theme).on_click(
                    move |_, _, cx| {
                        if let Some((_, text)) = hooks::remote_config(agent) {
                            cx.write_to_clipboard(ClipboardItem::new_string(text));
                        }
                    },
                ),
            )
            .into_any_element()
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

    fn save_typed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let changes = self.typed_changes(window, cx);
        if !changes.is_empty() {
            self.write(changes, cx, |_, _| {});
        }
    }

    /// Fields edited but not yet left. An invalid value is put back, as on blur.
    fn typed_changes(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<(&'static str, Value)> {
        let settings = Prefs::get(cx).settings.clone();
        let mut changes = Vec::new();
        for (field, input) in NUMBERS.iter().zip(&self.numbers) {
            let text = input.read(cx).value().to_string();
            let current = field.text(&settings);
            if text == current {
                continue;
            }
            match field.parse(&text) {
                Some(value) => changes.push((field.pointer, value)),
                None => input.update(cx, |input, cx| input.set_value(current, window, cx)),
            }
        }
        let words = self.words.read(cx).value().to_string();
        if words != settings.word_chars
            && words.len() <= 256
            && !words.chars().any(|c| c.is_control() && !c.is_whitespace())
        {
            changes.push(("/terminal/wordCharAllowlist", words.into()));
        }
        let agents = self.agents.read(cx).value().to_string();
        if agents != settings.agent_commands
            && agents.len() <= 256
            && !agents.chars().any(char::is_control)
        {
            changes.push(("/terminal/agentCommands", agents.into()));
        }
        changes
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

/// Destination, tab, and the matching rows with their rank.
type Matches = (&'static str, &'static str, Vec<(&'static str, u8)>);

pub(super) fn visible(label: &str, cx: &App) -> bool {
    if label != "Accent color" {
        return true;
    }
    let prefs = Prefs::get(cx);
    if prefs.theme.dark {
        prefs.settings.appearance_dark == "rakit-dark"
    } else {
        prefs.settings.appearance_light == "rakit-light"
    }
}

/// Settings matching `query`, grouped by tab and ordered by how well they match.
fn matches(query: &str, cx: &App) -> Vec<Matches> {
    let query = query.trim().to_lowercase();
    let terms: Vec<_> = query.split_whitespace().collect();
    let mut groups: Vec<_> = SETTINGS
        .iter()
        .filter_map(|&(destination, tab, labels)| {
            let category = format!("{destination} {tab} {destination} › {tab}").to_lowercase();
            let mut found: Vec<_> = labels
                .iter()
                .filter(|label| visible(label, cx))
                .filter_map(|&label| {
                    let name = label.to_lowercase();
                    // The label as shown is searchable in any language, next to the English one.
                    let shown = t(label).to_lowercase();
                    let named = |term: &&str| name.contains(*term) || shown.contains(*term);
                    let hit = terms
                        .iter()
                        .all(|term| category.contains(term) || named(term));
                    hit.then(|| {
                        let rank = if name == query || shown == query {
                            0
                        } else if name.starts_with(&query) || shown.starts_with(&query) {
                            1
                        } else if terms.iter().any(named) {
                            2
                        } else {
                            3
                        };
                        (label, rank)
                    })
                })
                .collect();
            found.sort_by_key(|(_, rank)| *rank);
            (!found.is_empty()).then_some((destination, tab, found))
        })
        .collect();
    groups.sort_by_key(|(.., found)| found[0].1);
    groups
}

/// A control that has no effect until another setting changes.
fn disabled(control: AnyElement, unused: bool) -> AnyElement {
    if !unused {
        return control;
    }
    div()
        .opacity(0.55)
        .child(div().occlude().child(control))
        .into_any_element()
}

/// The dialog's text field.
fn field(
    input: &Entity<InputState>,
    label: impl Into<SharedString>,
    theme: Theme,
    window: &Window,
    cx: &App,
) -> Div {
    crate::ui::text_field(input, label, None, Vec::new(), window, cx, theme)
}

/// The rows of one dialog group.
fn section(theme: Theme, _glyph: &'static str, title: &'static str, rows: Vec<AnyElement>) -> Div {
    crate::ui::group(title, rows, theme)
}

impl SettingsPanel {
    fn row(
        &mut self,
        theme: Theme,
        label: &'static str,
        note: impl Into<SharedString>,
        control: AnyElement,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let note: SharedString = note.into();
        let label = t(label);
        let revealed = self.reveal.is_some_and(|(name, _)| t(name) == label);
        let pending = self
            .reveal
            .is_some_and(|(name, pending)| pending && t(name) == label);
        let panel = cx.entity().downgrade();
        let scroll = self.scroll.clone();
        div()
            .relative()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(20.))
            .px(px(16.))
            .py(px(10.))
            .rounded(px(crate::ui::CARD_RADIUS))
            .when(revealed, |row| row.bg(rgb(theme.accent_soft)))
            .child(
                div()
                    .min_w_0()
                    .child(div().child(label))
                    .when(!note.is_empty(), |text| {
                        text.child(
                            div()
                                .mt(px(5.))
                                .max_w(px(440.))
                                .text_size(ui_text(11.))
                                .line_height(ui_text(16.))
                                .text_color(rgb(theme.muted))
                                .child(note),
                        )
                    }),
            )
            .child(control)
            .when(pending, |row| {
                // Scroll the row into the middle once its place is known.
                row.child(
                    canvas(
                        move |bounds, window, _| {
                            let view = scroll.bounds();
                            let mut offset = scroll.offset();
                            let below = bounds.bottom() - view.bottom();
                            if below > px(0.) {
                                offset.y -= below + view.size.height / 3.;
                                offset.y = offset.y.max(-scroll.max_offset().y);
                                scroll.set_offset(offset);
                            }
                            window.on_next_frame(move |_, cx| {
                                let _ = panel.update(cx, |this, cx| {
                                    if let Some(reveal) = &mut this.reveal {
                                        reveal.1 = false;
                                    }
                                    cx.notify();
                                });
                            });
                        },
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .inset_0(),
                )
            })
            .into_any_element()
    }

    /// A box showing the current option; clicking lists the others.
    fn select(
        &self,
        choices: &[Choice],
        id: &'static str,
        width: f32,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(choice) = choices.iter().find(|choice| choice.id == id) else {
            return div().into_any_element();
        };
        let name = choice
            .options
            .iter()
            .find(|(option, _)| *option == choice.value)
            .map_or_else(|| choice.value.to_string(), |(_, name)| name.clone());
        let open = self.menu.as_ref().is_some_and(|menu| menu.id == id);
        let bounds = self.bounds.clone();
        let bar = &Prefs::get(cx).settings.menu_bar;
        let inactive = match id {
            LATENCY_HOST => !bar.enabled,
            "/systray/networkSpeedUpdateSeconds" => !bar.enabled || !bar.network_speed,
            "/systray/fontSize" => !bar.has_item(),
            _ => false,
        };
        if inactive {
            return disabled(
                crate::ui::value_button(id, name, false, theme)
                    .w(px(width))
                    .into_any_element(),
                true,
            );
        }
        crate::ui::value_button(id, name, open, theme)
            .w(px(width))
            .child(
                canvas(
                    move |painted, _, _| {
                        bounds.borrow_mut().insert(id, painted);
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0(),
            )
            .on_click(cx.listener(move |this, _, window, cx| this.open_menu(id, window, cx)))
            .into_any_element()
    }

    fn options_menu(
        &self,
        choices: &[Choice],
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let menu = self.menu.as_ref()?;
        let id = menu.id;
        let choice = choices.iter().find(|choice| choice.id == id)?;
        let anchor = *self.bounds.borrow().get(id)?;
        let rows = choice
            .options
            .iter()
            .enumerate()
            .map(|(index, (option, name))| {
                let chosen = *option == choice.value;
                crate::ui::menu_item(
                    ("option", index),
                    name.clone(),
                    chosen,
                    index == menu.highlighted,
                    theme,
                )
                .on_mouse_move(cx.listener(move |this, _, _, cx| {
                    if let Some(menu) = &mut this.menu
                        && menu.highlighted != index
                    {
                        menu.highlighted = index;
                        cx.notify();
                    }
                }))
                .on_click(cx.listener(move |this, _, window, cx| this.pick(id, index, window, cx)))
            });
        let list = crate::ui::menu(theme)
            .min_w(anchor.size.width)
            .track_scroll(&menu.scroll)
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.menu = None;
                cx.notify();
            }))
            .children(rows);
        Some(
            deferred(
                anchored()
                    .position(anchor.bottom_left() + point(px(0.), px(3.)))
                    .snap_to_window_with_margin(px(8.))
                    .child(list.menu_in("settings-options")),
            )
            .with_priority(2)
            .into_any_element(),
        )
    }

    fn number(
        &self,
        pointer: &str,
        label: &'static str,
        theme: Theme,
        window: &Window,
        cx: &App,
    ) -> AnyElement {
        let Some(at) = NUMBERS.iter().position(|field| field.pointer == pointer) else {
            return div().into_any_element();
        };
        div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(6.))
            .child(
                field(&self.numbers[at], label, theme, window, cx)
                    .w(px(76.))
                    .on_mouse_down_out(self.blur_on_press(&self.numbers[at])),
            )
            .child(
                div()
                    .text_size(ui_text(11.))
                    .text_color(rgb(theme.muted))
                    .child(NUMBERS[at].unit),
            )
            .into_any_element()
    }

    /// GPUI keeps a field focused on an outside press; RaKit commits it then.
    fn blur_on_press(
        &self,
        input: &Entity<InputState>,
    ) -> impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static {
        let input = input.clone();
        let focus = self.focus.clone();
        move |_, window, cx| {
            if input.focus_handle(cx).is_focused(window) {
                focus.focus(window, cx);
            }
        }
    }

    fn range(
        &self,
        slider: &Entity<SliderState>,
        unit: &'static str,
        theme: Theme,
        cx: &App,
    ) -> AnyElement {
        let value = slider.read(cx).value().start().round();
        div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(10.))
            .w(px(166.))
            .child(
                div().flex_1().child(
                    Slider::new(slider)
                        .bg(rgb(theme.accent))
                        .text_color(rgb(theme.panel)),
                ),
            )
            .child(
                div()
                    .min_w(px(36.))
                    .flex()
                    .justify_end()
                    .text_size(ui_text(11.))
                    .text_color(rgb(theme.muted))
                    .child(format!("{value}{unit}")),
            )
            .into_any_element()
    }

    fn check(
        &self,
        choices: &[Choice],
        id: &'static str,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(choice) = choices.iter().find(|choice| choice.id == id) else {
            return div().into_any_element();
        };
        let bar = &Prefs::get(cx).settings.menu_bar;
        if cfg!(target_os = "macos")
            && !bar.has_item()
            && matches!(id, "/general/closeToTray" | "/general/hideFromDock")
        {
            return crate::ui::toggle(id, false, theme).into_any_element();
        }
        let on = choice.value == Value::Bool(true);
        if (id == "/systray/networkSpeed" && !bar.enabled)
            || (id.starts_with("/systray/popupSections/") && !bar.has_item())
        {
            return disabled(crate::ui::toggle(id, on, theme).into_any_element(), true);
        }
        crate::ui::toggle(id, on, theme)
            .on_click(cx.listener(move |this, _, _, cx| this.set(id, (!on).into(), cx)))
            .into_any_element()
    }

    fn swatches(&self, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        let current = Prefs::get(cx).settings.accent.clone();
        div()
            .flex()
            .gap(px(6.))
            .children(ACCENTS.into_iter().map(|(name, _, dark, light)| {
                let chosen = current == name;
                div()
                    .id(name)
                    .w(px(25.))
                    .h(px(28.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .child(
                        div()
                            .size(px(26.))
                            .flex()
                            .flex_none()
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .border_2()
                            .border_color(rgba(if chosen { (theme.text << 8) | 0xff } else { 0 }))
                            .child(div().size(px(18.)).rounded_full().bg(rgb(if theme.dark {
                                dark
                            } else {
                                light
                            }))),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.set("/general/accentColor", name.into(), cx)
                    }))
            }))
            .into_any_element()
    }

    fn radios(
        &self,
        choices: &[Choice],
        id: &'static str,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(choice) = choices.iter().find(|choice| choice.id == id) else {
            return div().into_any_element();
        };
        div()
            .flex()
            .gap(px(14.))
            .children(
                choice
                    .options
                    .iter()
                    .enumerate()
                    .map(|(index, (option, name))| {
                        let chosen = *option == choice.value;
                        let option = option.clone();
                        div()
                            .id(("radio", index))
                            .flex()
                            .items_center()
                            .gap(px(5.))
                            .cursor_pointer()
                            .child(
                                div()
                                    .size(px(13.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded_full()
                                    .border_1()
                                    .border_color(rgb(if chosen {
                                        theme.accent
                                    } else {
                                        theme.control_border
                                    }))
                                    .children(chosen.then(|| {
                                        div().size(px(7.)).rounded_full().bg(rgb(theme.accent))
                                    })),
                            )
                            .child(name.clone())
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.set(id, option.clone(), cx)),
                            )
                    }),
            )
            .into_any_element()
    }

    /// RaKit's sample of the composer below the input type.
    fn input_example(&self, theme: Theme, cx: &App) -> Option<AnyElement> {
        let settings = &Prefs::get(cx).settings;
        let chip = |glyph: &'static str, text: &'static str| {
            div()
                .flex()
                .items_center()
                .gap(px(5.))
                .px(px(7.))
                .h(px(22.))
                .rounded(px(4.))
                .border_1()
                .border_color(rgb(theme.control_border))
                .bg(rgb(theme.control))
                .text_size(ui_text(11.))
                .text_color(rgb(theme.secondary))
                .child(icon(glyph, 12., theme.secondary))
                .child(text)
        };
        Some(
            div()
                .px(px(12.))
                .pb(px(12.))
                .pt(px(8.))
                .child(
                    div()
                        .mb(px(5.))
                        .text_size(ui_text(11.))
                        .text_color(rgb(theme.muted))
                        .child(t("Input example")),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .justify_center()
                        .gap(px(9.))
                        .min_h(px(66.))
                        .px(px(14.))
                        .py(px(10.))
                        .rounded(px(5.))
                        .border_1()
                        .border_color(rgb(theme.line))
                        .bg(rgb(theme.panel))
                        .when(settings.terminal_input == TerminalInput::Rakit, |sample| {
                            sample.child(
                                div()
                                    .flex()
                                    .gap(px(6.))
                                    .child(chip("folder", "~/Projects/RaKit"))
                                    .child(chip("git-branch", "main"))
                                    .child(chip("file", "3 · +24 −6")),
                            )
                        })
                        .child(
                            div()
                                .font_family(SharedString::from(Prefs::get(cx).terminal_font(cx)))
                                .text_size(px(f32::from(settings.font_size)))
                                .text_color(rgb(theme.muted))
                                .child(if settings.terminal_input != TerminalInput::Rakit {
                                    self.prompt_preview
                                        .as_ref()
                                        .and_then(|(_, text)| text.clone())
                                        .unwrap_or_else(|| t("Loading…").to_owned())
                                } else {
                                    t("Enter a command…").to_owned()
                                }),
                        ),
                )
                .into_any_element(),
        )
    }

    /// The sections of the selected tab.
    fn page(
        &mut self,
        choices: &[Choice],
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Div> {
        let settings = Prefs::get(cx).settings.clone();
        match (self.destination, self.tab) {
            ("Network Tools", tab) => {
                let fields: &[(&str, &str, bool)] = match tab {
                    "Ping" => &[
                        ("Ping interval", "/ping/intervalSeconds", false),
                        ("Ping notifications", "/ping/notifications", true),
                        (
                            "Notify after missed replies",
                            "/ping/notificationMisses",
                            false,
                        ),
                        ("Resume Ping on startup", "/ping/resumeOnStartup", true),
                    ],
                    "Traceroute" => &[
                        ("Maximum hops", "/traceroute/maxHops", false),
                        ("Probe timeout", "/traceroute/waitSeconds", false),
                        ("Save trace history", "/traceroute/saveHistory", true),
                    ],
                    _ => &[
                        ("Connection timeout", "/portScan/timeoutMs", false),
                        ("Concurrent connections", "/portScan/concurrency", false),
                    ],
                };
                let mut rows: Vec<_> = fields
                    .iter()
                    .map(|&(label, path, is_switch)| {
                        let control = if is_switch {
                            self.check(choices, path, theme, cx)
                        } else {
                            self.number(path, t(label), theme, window, cx)
                        };
                        let control = disabled(
                            control,
                            path == "/ping/notificationMisses" && !settings.ping_notifications,
                        );
                        self.row(theme, t(label), "", control, cx)
                    })
                    .collect();
                if tab == "Traceroute" {
                    let clear = button("clear-trace-history", t("Clear history"), theme)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.confirm_clear_trace = true;
                            cx.notify();
                        }))
                        .into_any_element();
                    rows.push(self.row(theme, t("Trace history"), "", clear, cx));
                }
                vec![section(theme, "server", t(tab), rows)]
            }
            ("AI", _) => self.ai_page(choices, theme, window, cx),
            #[cfg(target_os = "linux")]
            ("General", "System Tray") => {
                let icon = self.check(choices, "/systray/showIcon", theme, cx);
                let close = self.check(choices, "/general/closeToTray", theme, cx);
                let hide = self.check(choices, "/general/hideFromDock", theme, cx);
                vec![section(
                    theme,
                    "dock",
                    t("System Tray"),
                    vec![
                        self.row(
                            theme,
                            t("Show tray icon"),
                            t("Requires a StatusNotifier host."),
                            icon,
                            cx,
                        ),
                        self.row(
                            theme,
                            t("Close to tray"),
                            "",
                            disabled(close, !settings.menu_bar.show_icon),
                            cx,
                        ),
                        self.row(
                            theme,
                            t("Hide from taskbar"),
                            t("Requires X11."),
                            disabled(hide, !settings.menu_bar.show_icon || !crate::quake::x11(cx)),
                            cx,
                        ),
                    ],
                )]
            }
            ("General", "Menu Bar") => {
                let bar = &settings.menu_bar;
                let no_item = !bar.has_item();
                let rows = [
                    ("Enable menu bar", "/systray/enabled", "", true),
                    (
                        "Menu bar latency",
                        LATENCY_HOST,
                        "Check a host independently of Network Tools.",
                        false,
                    ),
                    ("Latency display", "", "", false),
                    (
                        "Network speed",
                        "/systray/networkSpeed",
                        "Show the combined download and upload rate in the macOS menu bar.",
                        true,
                    ),
                    (
                        "Network speed update interval",
                        "/systray/networkSpeedUpdateSeconds",
                        "",
                        false,
                    ),
                    (
                        "Menu bar font size",
                        "/systray/fontSize",
                        "Change the size of the text shown in the macOS menu bar.",
                        false,
                    ),
                ]
                .into_iter()
                .map(|(label, path, description, toggle)| {
                    if path.is_empty() {
                        let dots = [
                            (0x34c759, t("Ping below 100 ms")),
                            (0xff9500, t("Ping at least 100 ms and below 1000 ms")),
                            (0xff3b30, t("Ping at least 1000 ms")),
                            (0x8e8e93, t("Ping reply unavailable")),
                        ];
                        let legend = div().flex().items_center().gap(px(4.)).children(
                            dots.into_iter().enumerate().map(|(index, (color, hint))| {
                                div()
                                    .id(("latency-dot", index))
                                    .aria_label(hint)
                                    .size(px(22.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(div().size(px(11.)).rounded_full().bg(rgb(color)))
                                    .tooltip(move |window, cx| {
                                        crate::ui::tooltip(hint).build(window, cx)
                                    })
                            }),
                        );
                        return self.row(theme, t(label), "", legend.into_any_element(), cx);
                    }
                    let control = if toggle {
                        self.check(choices, path, theme, cx)
                    } else {
                        self.select(choices, path, 166., theme, cx)
                    };
                    self.row(theme, t(label), t(description), control, cx)
                })
                .collect::<Vec<_>>();
                let sections = POPUP_SECTIONS
                    .into_iter()
                    .map(|(path, label)| {
                        let toggle = self.check(choices, path, theme, cx);
                        self.row(theme, t(label), "", toggle, cx)
                    })
                    .collect();
                // Without an item in the menu bar there is nothing to come back from.
                let close = self.check(choices, "/general/closeToTray", theme, cx);
                let close = disabled(close, no_item);
                let dock = self.check(choices, "/general/hideFromDock", theme, cx);
                let dock = disabled(dock, no_item);
                let window_rows = vec![
                    self.row(
                        theme,
                        t("Close to menu bar"),
                        t("Keep running when the window closes."),
                        close,
                        cx,
                    ),
                    self.row(
                        theme,
                        t("Hide from Dock"),
                        t("Open RaKit from the menu bar."),
                        dock,
                        cx,
                    ),
                ];
                #[cfg_attr(target_os = "linux", allow(unused_mut))]
                let mut menu = section(theme, "dock", t("Menu Bar"), rows);
                #[cfg(target_os = "macos")]
                if cx.has_global::<crate::menu_bar::MenuBarState>()
                    && cx.global::<crate::menu_bar::MenuBarState>().failed
                {
                    let retry = button("retry-menu-bar", t("Retry"), theme)
                        .on_click(|_, _, cx| crate::menu_bar::refresh(cx))
                        .into_any_element();
                    menu = menu.child(self.row(
                        theme,
                        t("Settings are saved. Dock or menu bar changes could not be applied."),
                        "",
                        retry,
                        cx,
                    ));
                }
                vec![
                    section(theme, "window", t("Window"), window_rows),
                    menu,
                    section(theme, "list", t("Popup sections"), sections),
                ]
            }
            ("General", _) => {
                let name = self.theme_name(theme.dark, cx);
                let mode = self.select(choices, "/general/theme", 166., theme, cx);
                let picker = crate::ui::value_button("color-theme", name, false, theme)
                    .w(px(166.))
                    .on_click(cx.listener(|this, _, window, cx| this.open_themes(window, cx)))
                    .into_any_element();
                let mut rows = vec![
                    self.row(theme, t("Appearance mode"), "", mode, cx),
                    self.row(theme, t("Color theme"), "", picker, cx),
                ];
                if visible("Accent color", cx) {
                    let swatches = self.swatches(theme, cx);
                    rows.push(self.row(theme, t("Accent color"), "", swatches, cx));
                }
                let opacity = self.range(&self.opacity, "%", theme, cx);
                rows.push(self.row(theme, t("Window opacity"), "", opacity, cx));
                {
                    let blur = self.range(&self.blur, " px", theme, cx);
                    let opaque = settings.window_opacity >= 100;
                    let note = if opaque {
                        "Lower the window opacity to use blur."
                    } else if cfg!(target_os = "linux") {
                        "The compositor controls blur strength. Zero disables blur."
                    } else {
                        ""
                    };
                    let blur = disabled(blur, opaque);
                    rows.push(self.row(theme, t("Window blur radius"), t(note), blur, cx));
                }
                let scale = self.number(UI_FONT_SCALE, t("UI font size"), theme, window, cx);
                rows.push(self.row(theme, t("UI font size"), "", scale, cx));
                let label = t("Code editor font size");
                let size = self.number(CODE_EDITOR_FONT_SIZE, label, theme, window, cx);
                let editor = vec![self.row(theme, label, "", size, cx)];
                let language = self.select(choices, "/general/language", 166., theme, cx);
                rows.push(self.row(theme, t("Language"), "", language, cx));
                let notes_match = self.check(choices, "/terminal/notesMatchTerminal", theme, cx);
                let notes_size = self.number(
                    "/terminal/notesFontSize",
                    t("Notes font size"),
                    theme,
                    window,
                    cx,
                );
                let notes_size = disabled(notes_size, settings.notes_match_terminal);
                let notes = vec![
                    self.row(theme, t("Match terminal font size"), "", notes_match, cx),
                    self.row(theme, t("Notes font size"), "", notes_size, cx),
                ];
                vec![
                    section(theme, "color-mode", t("Appearance"), rows),
                    section(theme, "code", t("Code Editor"), editor),
                    section(theme, "pencil", t("Notes"), notes),
                ]
            }
            ("Terminal", "Appearance") => {
                let layout = self.select(choices, "/terminal/tabLayout", 166., theme, cx);
                let background = button("background", background_name(&settings), theme)
                    .w(px(166.))
                    .on_click(cx.listener(|this, _, window, cx| this.open_background(window, cx)))
                    .into_any_element();
                let sticky = self.check(choices, "/terminal/stickyHeaders", theme, cx);
                let scrollback =
                    self.number("/terminal/scrollback", t("Scrollback"), theme, window, cx);
                let shortcuts = self.check(choices, SHOW_TERMINAL_SHORTCUTS, theme, cx);
                let layout_rows = vec![
                    self.row(theme, t("Terminal tab layout"), "", layout, cx),
                    self.row(theme, t("Terminal Background"), "", background, cx),
                ];
                let output = vec![
                    self.row(theme, t("Show sticky command headers"), "", sticky, cx),
                    self.row(
                        theme,
                        t("Show the start screen in empty terminals"),
                        "",
                        shortcuts,
                        cx,
                    ),
                    self.row(
                        theme,
                        t("Scrollback"),
                        t("Lines of live output. Reducing this discards older lines."),
                        scrollback,
                        cx,
                    ),
                ];
                let font = self.select(choices, "/terminal/fontFamily", 166., theme, cx);
                let weight = self.select(choices, "/terminal/fontWeight", 166., theme, cx);
                let size = self.number("/terminal/fontSize", t("Font size"), theme, window, cx);
                let height =
                    self.number("/terminal/lineHeight", t("Line height"), theme, window, cx);
                let strokes = self.select(choices, "/terminal/thinStrokes", 166., theme, cx);
                let ligatures = self.check(choices, "/terminal/fontLigatures", theme, cx);
                let typography = vec![
                    self.row(
                        theme,
                        t("Terminal font"),
                        t(if cfg!(target_os = "linux") {
                            "Unavailable fonts use an installed monospace fallback."
                        } else {
                            "Fira Code and JetBrains Mono must be installed on this Mac."
                        }),
                        font,
                        cx,
                    ),
                    self.row(theme, t("Font weight"), "", weight, cx),
                    self.row(theme, t("Font size"), "", size, cx),
                    self.row(theme, t("Line height"), "", height, cx),
                    self.row(
                        theme,
                        t("Thin strokes"),
                        t("Uses a lighter font weight when available."),
                        strokes,
                        cx,
                    ),
                    self.row(
                        theme,
                        t("Show ligatures in terminal"),
                        t("Requires a font with ligatures."),
                        ligatures,
                        cx,
                    ),
                ];
                let style = self.radios(choices, "/terminal/cursorStyle", theme, cx);
                let blink = self.check(choices, "/terminal/cursorBlink", theme, cx);
                let cursor = vec![
                    self.row(theme, t("Cursor type"), "", style, cx),
                    self.row(theme, t("Blinking cursor"), "", blink, cx),
                ];
                vec![
                    section(theme, "hierarchy", t("Typography"), typography),
                    section(theme, "cursor", t("Cursor"), cursor),
                    section(theme, "window", t("Window"), layout_rows),
                    section(theme, "terminal", t("Output"), output),
                ]
            }
            ("Terminal", "Input") => {
                let raw = settings.terminal_input == TerminalInput::Raw;
                let kind = self.select(choices, "/terminal/inputType", 166., theme, cx);
                let mut input = vec![self.row(
                    theme,
                    t("Input type"),
                    t("Applies to new terminal tabs and SSH connections."),
                    kind,
                    cx,
                )];
                input.extend(self.input_example(theme, cx));
                let pair = self.check(choices, "/terminal/pairBrackets", theme, cx);
                let pair = disabled(pair, raw);
                let meta = self.select(choices, "/terminal/optionAsMeta", 166., theme, cx);
                let editing = vec![
                    self.row(theme, t("Pair quotes and brackets"), "", pair, cx),
                    self.row(
                        theme,
                        t(if cfg!(target_os = "linux") {
                            "Alt as Meta"
                        } else {
                            "Option as Meta"
                        }),
                        t(if cfg!(target_os = "linux") {
                            "Choose which Alt keys send Meta shortcuts."
                        } else {
                            "Option keys send Meta shortcuts."
                        }),
                        meta,
                        cx,
                    ),
                ];
                let suggestions = self.check(choices, "/terminal/autosuggestions", theme, cx);
                let tab = self.select(choices, "/terminal/tabBehavior", 166., theme, cx);
                let typing = self.check(choices, "/terminal/completionsWhileTyping", theme, cx);
                let completions = self.shortcuts.label("terminal:completions");
                let note = if completions.is_empty() {
                    String::new()
                } else {
                    tf("Open completions with {0}.", &[&completions])
                };
                let (suggestions, tab, typing) = (
                    disabled(suggestions, raw),
                    disabled(tab, raw),
                    disabled(typing, raw),
                );
                let suggestions = vec![
                    self.row(theme, t("Autosuggestions"), "", suggestions, cx),
                    self.row(theme, "Tab key behavior", note, tab, cx),
                    self.row(theme, t("Completions while typing"), "", typing, cx),
                ];
                let smart = self.check(choices, "/terminal/smartSelect", theme, cx);
                let words = field(&self.words, t("Word characters"), theme, window, cx)
                    .flex_none()
                    .w(px(166.))
                    .on_mouse_down_out(self.blur_on_press(&self.words))
                    .into_any_element();
                let selection = vec![
                    self.row(
                        theme,
                        t("Smart Select"),
                        t("Double-click selects whole URLs and paths."),
                        smart,
                        cx,
                    ),
                    self.row(
                        theme,
                        t("Word characters"),
                        t("For double-click in live output, and everywhere when Smart Select is off."),
                        words,
                        cx,
                    ),
                ];
                vec![
                    section(theme, "pencil", t("Input"), input),
                    section(theme, "pencil", t("Editing"), editing),
                    section(theme, "lightbulb", t("Suggestions"), suggestions),
                    section(theme, "case-sensitive", t("Selection"), selection),
                ]
            }
            ("Terminal", "Quake") => {
                let enabled = self.check(choices, "/terminal/quake/enabled", theme, cx);
                let hotkey = div()
                    .flex()
                    .flex_none()
                    .gap(px(6.))
                    .child(self.select(
                        choices,
                        "quake-modifiers",
                        if cfg!(target_os = "linux") { 124. } else { 72. },
                        theme,
                        cx,
                    ))
                    .child(self.select(choices, "quake-key", 66., theme, cx))
                    .into_any_element();
                let animation = self.select(choices, "/terminal/quake/animation", 166., theme, cx);
                let width = self.number(
                    "/terminal/quake/widthPercent",
                    t("Quake width"),
                    theme,
                    window,
                    cx,
                );
                let height = self.number(
                    "/terminal/quake/heightPercent",
                    t("Quake height"),
                    theme,
                    window,
                    cx,
                );
                let off = if cfg!(target_os = "linux") {
                    !settings.quake_enabled.unwrap_or_else(|| {
                        crate::quake::x11(cx) && {
                            DataDir::from_env().is_ok_and(|data| !data.is_isolated())
                        }
                    })
                } else {
                    settings.quake_enabled != Some(true)
                };
                let (hotkey, animation, width, height) = (
                    disabled(hotkey, off),
                    disabled(animation, off),
                    disabled(width, off),
                    disabled(height, off),
                );
                let rows = vec![
                    self.row(theme, t("Quake mode"), "", enabled, cx),
                    self.row(
                        theme,
                        t("Global hotkey"),
                        if cfg!(target_os = "linux") {
                            t("Wayland requires permission from the desktop portal.")
                        } else {
                            ""
                        },
                        hotkey,
                        cx,
                    ),
                    self.row(theme, t("Quake animation"), "", animation, cx),
                    self.row(theme, t("Quake width"), "", width, cx),
                    self.row(theme, t("Quake height"), "", height, cx),
                ];
                vec![section(theme, "dock", "Quake", rows)]
            }
            ("Terminal", "Agents") => {
                let setup = match self.codex {
                    None => t("Checking…"),
                    Some(true) => t("Configured"),
                    Some(false) => t("Set up locally"),
                };
                let codex = div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(8.))
                    .when(settings.notify_codex, |controls| {
                        controls
                            .child(
                                button("codex-setup", setup, theme)
                                    .enabled(self.codex == Some(false))
                                    .on_click(cx.listener(|this, _, _, cx| this.setup_codex(cx))),
                            )
                            .child(button("codex-copy-ssh", t("Copy for SSH"), theme).on_click(
                                |_, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        rakit_terminal::codex::SETUP.to_owned(),
                                    ));
                                },
                            ))
                    })
                    .child(self.check(choices, "/terminal/notifications/codex", theme, cx))
                    .into_any_element();
                let note = if settings.notify_codex && self.codex == Some(true) {
                    t("Restart Codex. Trust the approval hook in /hooks.")
                } else {
                    ""
                };
                let bar = self.check(choices, "/terminal/agentBar", theme, cx);
                let commands = field(&self.agents, t("Extra agent commands"), theme, window, cx)
                    .flex_none()
                    .w(px(166.))
                    .on_mouse_down_out(self.blur_on_press(&self.agents))
                    .into_any_element();
                let agents = vec![
                    self.row(theme, t("Show the agent bar"), "", bar, cx),
                    self.row(
                        theme,
                        t("Extra agent commands"),
                        t("Command names to treat as CLI agents, separated by spaces."),
                        commands,
                        cx,
                    ),
                ];
                let mut rows = vec![
                    self.row(
                        theme,
                        t("Agent notifications"),
                        if note.is_empty() {
                            t("Applies to every CLI agent.")
                        } else {
                            note
                        },
                        codex,
                        cx,
                    ),
                    self.row(
                        theme,
                        t("Status over SSH"),
                        t("Copy for SSH copies the configuration for the same path on the server. Merge it into an existing file. Works in RaKit's SSH shell with Bash 4.4 or zsh."),
                        div().into_any_element(),
                        cx,
                    ),
                ];
                for (index, (label, note)) in HOOK_ROWS.into_iter().enumerate() {
                    let controls = self.hook_controls(index, theme, cx);
                    rows.push(self.row(theme, label, t(note), controls, cx));
                }
                vec![
                    section(theme, "terminal", t("CLI agents"), agents),
                    section(theme, "bell", t("Notifications"), rows),
                ]
            }
            _ => {
                let long = self.check(choices, "/terminal/notifications/longCommands", theme, cx);
                let seconds = self.number(
                    "/terminal/notifications/longCommandSeconds",
                    t("Minimum command duration"),
                    theme,
                    window,
                    cx,
                );
                let seconds = disabled(seconds, !settings.notify_long_commands);
                let rows = vec![
                    self.row(theme, t("Long command notifications"), "", long, cx),
                    self.row(theme, t("Minimum command duration"), "", seconds, cx),
                ];
                vec![section(theme, "bell", t("Notifications"), rows)]
            }
        }
    }

    fn open_result(&mut self, index: usize, cx: &mut Context<Self>) {
        let query = self.search.read(cx).value();
        if query.trim().is_empty() {
            return;
        }
        let found = matches(&query, cx)
            .into_iter()
            .flat_map(|(destination, tab, labels)| {
                labels
                    .into_iter()
                    .map(move |(label, _)| (destination, tab, label))
            })
            .nth(index);
        if let Some((destination, tab, label)) = found {
            // Cleared on the next frame, where a window is at hand.
            self.show(destination, tab, Some(label), cx);
            self.result = usize::MAX;
        }
    }

    /// Settings whose name matches, linking to their tab.
    fn results(&self, query: &str, theme: Theme, cx: &mut Context<Self>) -> Vec<Div> {
        let mut at = 0usize;
        matches(query, cx)
            .into_iter()
            .map(|(destination, tab, found)| {
                let rows: Vec<_> = found
                    .into_iter()
                    .map(|(label, _)| {
                        let index = at;
                        at += 1;
                        div()
                            .id(("setting-result", index))
                            .flex()
                            .items_center()
                            .justify_between()
                            .min_h(px(29.))
                            .px(px(12.))
                            .py(px(5.))
                            .border_t_1()
                            .border_color(rgb(theme.line))
                            .cursor_pointer()
                            .font_weight(FontWeight::MEDIUM)
                            .when(index == self.result, |row| row.bg(rgb(theme.accent_soft)))
                            .hover(move |row| row.bg(rgb(theme.raised)))
                            .child(t(label))
                            .child(icon("chevron-right", 13., theme.muted))
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.open_result(index, cx)),
                            )
                    })
                    .collect();
                div()
                    .flex_none()
                    .overflow_hidden()
                    .rounded(px(6.))
                    .border_1()
                    .border_color(rgb(theme.control_border))
                    .bg(rgb(theme.control))
                    .when(!tab.is_empty(), |group| {
                        group.child(
                            div()
                                .px(px(12.))
                                .py(px(6.))
                                .text_size(ui_text(11.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(theme.heading))
                                .bg(rgba((theme.accent << 8) | 0x14))
                                .child(format!("{} › {}", t(destination), t(tab))),
                        )
                    })
                    .children(rows)
            })
            .collect()
    }

    fn move_result(&mut self, forward: bool, cx: &mut Context<Self>) {
        let query = self.search.read(cx).value();
        let count: usize = matches(&query, cx).iter().map(|group| group.2.len()).sum();
        if query.trim().is_empty() || count == 0 {
            return;
        }
        cx.stop_propagation();
        let at = self.result.min(count - 1);
        self.result = if forward {
            (at + 1).min(count - 1)
        } else {
            at.saturating_sub(1)
        };
        cx.notify();
    }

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

fn background_name(settings: &Settings) -> String {
    let key = crate::background::resolve(&settings.background);
    crate::background::choices()
        .into_iter()
        .find(|(choice, _)| *choice == key)
        .map_or_else(|| t("Off").into(), |(_, name)| t(name).into())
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
