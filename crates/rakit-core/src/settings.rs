//! RaKit's `settings.json`. Invalid fields fall back to RaKit defaults. Callers
//! write only for profiles they are allowed to change, and only fields RaKit knows.

mod parse;
mod persistence;
mod recovery;
#[cfg(test)]
mod tests;

pub use persistence::{update, update_many};
pub use recovery::{recover, restore};

use crate::DataDir;
use serde_json::Value;
use std::sync::Mutex;

/// RaKit's own defaults; a new file starts from these so RaKit can still read it.
const DEFAULTS: &str = include_str!("../assets/settings-defaults.json");
/// Preferences RaKit does not have; it would reset a `settings.json` holding them.
const NATIVE_FILE: &str = "native-settings.json";
pub const SHOW_TERMINAL_SHORTCUTS: &str = "/general/showTerminalShortcuts";
/// Which features may call the AI provider.
pub const AI_SUGGESTIONS: &str = "/nativeAi/suggestions";
pub const AI_ASK: &str = "/nativeAi/ask";
pub const AI_NOTES: &str = "/nativeAi/notes";
pub const AI_SQL: &str = "/nativeAi/sql";
pub const AI_COMMIT: &str = "/nativeAi/commit";
pub const AI_INSTRUCTIONS: &str = "/nativeAi/instructions";
/// Longest custom instruction, in bytes.
pub const AI_INSTRUCTIONS_LIMIT: usize = 500;
const NATIVE_KEYS: [&str; 12] = [
    "/terminal/lazyNvm",
    "/terminal/agentBar",
    "/terminal/externalAgents",
    "/terminal/notifyExternalAgents",
    "/terminal/agentCommands",
    SHOW_TERMINAL_SHORTCUTS,
    AI_SUGGESTIONS,
    AI_ASK,
    AI_NOTES,
    AI_SQL,
    AI_COMMIT,
    AI_INSTRUCTIONS,
];
static SETTINGS_WRITE: Mutex<()> = Mutex::new(());
#[cfg(test)]
pub(crate) static SETTINGS_WRITE_TEST: Mutex<()> = Mutex::new(());

#[cfg(target_os = "linux")]
pub const FONTS: [&str; 11] = [
    "DejaVu Sans Mono",
    "Liberation Mono",
    "Ubuntu Mono",
    "Noto Sans Mono",
    "Fira Code",
    "JetBrains Mono",
    "Menlo",
    "Monaco",
    "SF Mono",
    "Andale Mono",
    "Courier New",
];
#[cfg(not(target_os = "linux"))]
pub const FONTS: [&str; 7] = [
    "Menlo",
    "Monaco",
    "SF Mono",
    "Andale Mono",
    "Courier New",
    "Fira Code",
    "JetBrains Mono",
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TerminalInput {
    Rakit,
    Ps1,
    Raw,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Cursor {
    Bar,
    Block,
    Underline,
}

pub const POPUP_SECTIONS: [(&str, &str); 5] = [
    ("/systray/popupSections/processes", "Top Processes"),
    ("/systray/popupSections/ping", "Ping Workspaces"),
    ("/systray/popupSections/ssh", "SSH Workspaces"),
    ("/systray/popupSections/notes", "Notes Workspaces"),
    ("/systray/popupSections/database", "Database Workspaces"),
];

pub fn validate_host(input: &str) -> Result<String, String> {
    let host = input.trim();
    if input.len() > 253 || host.is_empty() || !host.is_ascii() || host.contains(':') {
        return Err("Enter a hostname or IPv4 address (IPv6 is not supported yet).".into());
    }
    let name = host.strip_suffix('.').unwrap_or(host);
    if name.split('.').any(|label| {
        label.is_empty()
            || label.len() > 63
            || !label.as_bytes()[0].is_ascii_alphanumeric()
            || !label.as_bytes()[label.len() - 1].is_ascii_alphanumeric()
            || !label
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
    }) {
        return Err("Enter a hostname or IPv4 address without a URL, port, or options.".into());
    }
    Ok(host.into())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MenuBar {
    pub enabled: bool,
    pub show_icon: bool,
    pub latency_host: Option<String>,
    pub network_speed: bool,
    pub speed_seconds: u64,
    pub font_size: Option<u64>,
    pub sections: [bool; 5],
    pub close_to_tray: bool,
    pub hide_from_dock: bool,
}

impl MenuBar {
    pub fn has_item(&self) -> bool {
        self.enabled && (self.latency_host.is_some() || self.network_speed)
    }
}

impl Default for MenuBar {
    fn default() -> Self {
        Self {
            enabled: true,
            show_icon: false,
            latency_host: Some("1.1.1.1".into()),
            network_speed: true,
            speed_seconds: 2,
            font_size: None,
            sections: [true, false, false, false, false],
            close_to_tray: true,
            hide_from_dock: false,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Settings {
    pub menu_bar: MenuBar,
    pub theme: String,
    pub accent: String,
    /// `en` or `id`, as in RaKit's Settings → General → App.
    pub language: String,
    pub show_terminal_shortcuts: bool,
    pub appearance_dark: String,
    pub appearance_light: String,
    pub custom_dark: Option<Value>,
    pub custom_light: Option<Value>,
    pub font_family: String,
    pub font_weight: u16,
    pub font_size: u16,
    pub line_height: f32,
    pub notes_font_size: u16,
    pub notes_match_terminal: bool,
    pub cursor: Cursor,
    pub scrollback: usize,
    pub option_as_meta: bool,
    pub word_chars: String,
    /// Names of the user's own commands to treat as CLI agents, separated by spaces.
    pub agent_commands: String,
    /// The bar under a running CLI agent.
    pub agent_bar: bool,
    pub external_agents: bool,
    pub notify_external_agents: bool,
    pub sticky_headers: bool,
    pub vertical_tabs: bool,
    pub vertical_tabs_collapsed: bool,
    pub explorer_show_hidden: bool,
    pub terminal_input: TerminalInput,
    pub notify_long_commands: bool,
    pub window_opacity: u64,
    pub code_editor_font_size: u16,
    pub ui_font_scale: u64,
    pub window_blur: bool,
    pub window_blur_radius: u64,
    pub ligatures: bool,
    pub notify_codex: bool,
    pub thin_strokes: String,
    pub background: String,
    pub background_opacity: u64,
    pub background_image: Option<String>,
    pub cursor_blink: bool,
    /// Unset means the profile's default.
    pub quake_enabled: Option<bool>,
    pub quake_shortcut: String,
    pub quake_width: u64,
    pub quake_height: u64,
    pub long_command_seconds: u64,
    /// `none`, `left`, `right` or `both`; `option_as_meta` is true unless `none`.
    pub option_as_meta_mode: String,
    pub lazy_nvm: bool,
    pub pair_brackets: bool,
    pub smart_select: bool,
    pub autosuggestions: bool,
    pub completions_while_typing: bool,
    /// `completions` or `autosuggestions`.
    pub tab_behavior: String,
    /// `off`, `slide`, `fade` or `genie`.
    pub quake_animation: String,
    pub ai: AiSettings,
    pub ai_features: AiFeatures,
    pub ping_interval_seconds: u64,
    pub ping_notifications: bool,
    pub ping_notification_misses: u64,
    pub ping_resume_on_startup: bool,
    pub port_scan_timeout_ms: u64,
    pub port_scan_concurrency: u64,
    pub trace_max_hops: u64,
    pub trace_wait_seconds: u64,
    pub trace_save_history: bool,
}

/// Preferences of the AI features that RaKit does not have.
#[derive(Clone, Debug)]
pub struct AiFeatures {
    pub suggestions: bool,
    pub ask: bool,
    pub notes: bool,
    pub sql: bool,
    pub commit: bool,
    /// Added to the instructions of questions, Notes and SQL requests.
    pub instructions: String,
}

impl Default for AiFeatures {
    fn default() -> Self {
        Self {
            suggestions: true,
            ask: true,
            notes: true,
            sql: true,
            commit: true,
            instructions: String::new(),
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct AiSettings {
    pub enabled: bool,
    pub codex: bool,
    pub name: String,
    pub url: String,
    pub model: String,
    pub codex_model: String,
    pub effort: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            menu_bar: MenuBar::default(),
            ping_interval_seconds: 1,
            ping_notifications: true,
            ping_notification_misses: 10,
            ping_resume_on_startup: true,
            port_scan_timeout_ms: 500,
            port_scan_concurrency: 128,
            trace_max_hops: 30,
            trace_wait_seconds: 1,
            trace_save_history: true,
            theme: "dark".into(),
            accent: "blue".into(),
            appearance_dark: "catppuccin-macchiato".into(),
            appearance_light: "alabaster".into(),
            custom_dark: None,
            custom_light: None,
            font_family: "Fira Code".into(),
            font_weight: 400,
            font_size: 12,
            line_height: 1.1,
            notes_font_size: 14,
            notes_match_terminal: false,
            cursor: Cursor::Bar,
            scrollback: 10_000,
            option_as_meta: false,
            word_chars: "-.~/\\".into(),
            agent_commands: String::new(),
            agent_bar: true,
            external_agents: false,
            notify_external_agents: false,
            sticky_headers: true,
            vertical_tabs: false,
            vertical_tabs_collapsed: false,
            explorer_show_hidden: false,
            terminal_input: TerminalInput::Rakit,
            notify_long_commands: true,
            window_opacity: 100,
            language: "en".into(),
            show_terminal_shortcuts: true,
            code_editor_font_size: 13,
            ui_font_scale: 100,
            window_blur: false,
            window_blur_radius: 0,
            ligatures: true,
            notify_codex: true,
            thin_strokes: "highDpi".into(),
            background: "off".into(),
            background_opacity: 31,
            background_image: None,
            cursor_blink: true,
            quake_enabled: None,
            quake_shortcut: "Super+Shift+X".into(),
            quake_width: 65,
            quake_height: 65,
            long_command_seconds: 10,
            option_as_meta_mode: "none".into(),
            lazy_nvm: true,
            pair_brackets: true,
            smart_select: true,
            autosuggestions: true,
            completions_while_typing: false,
            tab_behavior: "completions".into(),
            quake_animation: "slide".into(),
            ai_features: AiFeatures::default(),
            // RaKit's defaults, as in `assets/settings-defaults.json`.
            ai: AiSettings {
                enabled: false,
                codex: false,
                name: "AgnesAI".into(),
                url: "https://apihub.agnes-ai.com/v1/chat/completions".into(),
                model: "agnes-3.0-flash".into(),
                codex_model: "gpt-6-luna".into(),
                effort: "low".into(),
            },
        }
    }
}
