//! Settings catalog, numeric validation and choices shared by the dialog and palette.

use super::*;

/// RaKit's settings that exist here, searched here and in the palette.
pub(crate) const SETTINGS: &[(&str, &str, &[&str])] = &[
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
            "Lazy load NVM",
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
            "Track agents outside RaKit",
            "External agent notifications",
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
    ("Network Tools", "Ping", &labels(PING)),
    ("Network Tools", "Traceroute", &labels(TRACEROUTE)),
    #[cfg(target_os = "macos")]
    ("Network Tools", "Port Scan", &labels(PORT_SCAN)),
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

#[derive(Clone, Copy)]
pub(super) enum NetworkControl {
    Numeric(&'static str),
    Toggle(&'static str),
    ClearHistory,
}

use NetworkControl::{ClearHistory, Numeric, Toggle};
type NetworkRow = (&'static str, NetworkControl);

pub(super) const PING: [NetworkRow; 4] = [
    ("Ping interval", Numeric("/ping/intervalSeconds")),
    ("Ping notifications", Toggle("/ping/notifications")),
    (
        "Notify after missed replies",
        Numeric("/ping/notificationMisses"),
    ),
    ("Resume Ping on startup", Toggle("/ping/resumeOnStartup")),
];
pub(super) const TRACEROUTE: [NetworkRow; 4] = [
    ("Maximum hops", Numeric("/traceroute/maxHops")),
    ("Probe timeout", Numeric("/traceroute/waitSeconds")),
    ("Save trace history", Toggle("/traceroute/saveHistory")),
    ("Trace history", ClearHistory),
];
pub(super) const PORT_SCAN: [NetworkRow; 2] = [
    ("Connection timeout", Numeric("/portScan/timeoutMs")),
    ("Concurrent connections", Numeric("/portScan/concurrency")),
];

// The palette and settings search use the same labels and order as the rendered fields.
const fn labels<const N: usize>(rows: [NetworkRow; N]) -> [&'static str; N] {
    let mut result = [""; N];
    let mut index = 0;
    while index < N {
        result[index] = rows[index].0;
        index += 1;
    }
    result
}

/// A numeric field: pointer, unit, range and whether it takes tenths.
pub(super) struct Number {
    pub(super) pointer: &'static str,
    pub(super) unit: &'static str,
    min: f64,
    max: f64,
    tenths: bool,
}

pub(super) const UI_FONT_SCALE: &str = "/general/uiFontScale";

pub(super) const CODE_EDITOR_FONT_SIZE: &str = "/general/codeEditorFontSize";
pub(super) const NUMBERS: [Number; 15] = [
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
    pub(super) fn text(&self, settings: &Settings) -> String {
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

    pub(super) fn parse(&self, text: &str) -> Option<Value> {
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

    pub(super) fn error(&self) -> String {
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
pub(super) struct Choice {
    /// Names the control; two controls may share a pointer.
    pub(super) id: &'static str,
    pub(super) pointer: &'static str,
    pub(super) value: Value,
    pub(super) options: Vec<(Value, String)>,
}

pub(super) fn choice<const N: usize>(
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

pub(super) fn switch(pointer: &'static str, value: bool) -> Choice {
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
pub(super) const LATENCY_HOST: &str = "/systray/latencyHost";
pub(super) const HOTKEY: &str = "/terminal/quake/shortcut";

fn quake_keys() -> impl Iterator<Item = String> {
    std::iter::once("Backquote".to_owned())
        .chain(
            "ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789"
                .chars()
                .map(String::from),
        )
        .chain((1..=12).map(|index| format!("F{index}")))
}

pub(super) fn choices(cx: &App) -> Vec<Choice> {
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
        switch("/terminal/lazyNvm", s.lazy_nvm),
        switch("/terminal/pairBrackets", s.pair_brackets),
        switch("/terminal/agentBar", s.agent_bar),
        switch("/terminal/externalAgents", s.external_agents),
        switch("/terminal/notifyExternalAgents", s.notify_external_agents),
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
