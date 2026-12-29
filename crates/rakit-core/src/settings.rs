//! RaKit's `settings.json`. Invalid fields fall back to RaKit defaults. Callers
//! write only for profiles they are allowed to change, and only fields RaKit knows.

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
const NATIVE_KEYS: [&str; 9] = [
    "/terminal/agentBar",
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
            latency_host: None,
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
            theme: "system".into(),
            accent: "blue".into(),
            appearance_dark: "rose-pine".into(),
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

impl Settings {
    pub fn load(data: &DataDir) -> Self {
        let shared = data.read_small("settings.json", 8192);
        let Some(native) = data
            .read_small(NATIVE_FILE, 8192)
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        else {
            return shared.map_or_else(Self::default, |text| Self::parse(&text));
        };
        let mut root: Value =
            serde_json::from_str(shared.as_deref().unwrap_or(DEFAULTS)).unwrap_or_default();
        for pointer in NATIVE_KEYS {
            if let Some(value) = native.pointer(pointer) {
                put(&mut root, pointer, value.clone());
            }
        }
        Self::parse(&root.to_string())
    }

    pub fn parse(text: &str) -> Self {
        let mut settings = Self::default();
        let Ok(value) = serde_json::from_str::<Value>(text) else {
            return settings;
        };
        let string = |path: &str| value.pointer(path).and_then(Value::as_str);
        let number = |path: &str| value.pointer(path).and_then(Value::as_u64);
        if let Some(theme @ ("system" | "dark" | "light")) = string("/general/theme") {
            settings.theme = theme.into();
        }
        if let Some(accent) = string("/general/accentColor") {
            settings.accent = accent.into();
        }
        // A file without `appearance` predates themes and uses the RaKit palettes.
        let appearance = value.pointer("/general/appearance");
        settings.appearance_dark = string("/general/appearance/dark")
            .unwrap_or("rakit-dark")
            .into();
        settings.appearance_light = string("/general/appearance/light")
            .unwrap_or("rakit-light")
            .into();
        settings.custom_dark = appearance.and_then(|a| a.get("customDark")).cloned();
        settings.custom_light = appearance.and_then(|a| a.get("customLight")).cloned();
        if let Some(family) = string("/terminal/fontFamily").filter(|f| FONTS.contains(f)) {
            settings.font_family = family.into();
        }
        if let Some(weight @ (400 | 500 | 700)) = number("/terminal/fontWeight") {
            settings.font_weight = weight as u16;
        }
        if let Some(size @ 10..=24) = number("/terminal/fontSize") {
            settings.font_size = size as u16;
        }
        if let Some(size @ 10..=24) = number("/terminal/notesFontSize") {
            settings.notes_font_size = size as u16;
        }
        if let Some(matching) = value
            .pointer("/terminal/notesMatchTerminal")
            .and_then(Value::as_bool)
        {
            settings.notes_match_terminal = matching;
        }
        if let Some(height) = value
            .pointer("/terminal/lineHeight")
            .and_then(Value::as_f64)
            .filter(|h| (1.0..=2.0).contains(h))
        {
            settings.line_height = height as f32;
        }
        settings.cursor = match string("/terminal/cursorStyle") {
            Some("block") => Cursor::Block,
            Some("underline") => Cursor::Underline,
            _ => settings.cursor,
        };
        if let Some(lines @ 100..=20_000) = number("/terminal/scrollback") {
            settings.scrollback = lines as usize;
        }
        settings.option_as_meta = matches!(
            string("/terminal/optionAsMeta"),
            Some("left" | "right" | "both")
        );
        if let Some(chars) = string("/terminal/wordCharAllowlist")
            .filter(|c| c.len() <= 256 && !c.chars().any(|c| c.is_control() && !c.is_whitespace()))
        {
            settings.word_chars = chars.into();
        }
        if let Some(commands) = string("/terminal/agentCommands")
            .filter(|c| c.len() <= 256 && !c.chars().any(char::is_control))
        {
            settings.agent_commands = commands.into();
        }
        if let Some(sticky) = value
            .pointer("/terminal/stickyHeaders")
            .and_then(Value::as_bool)
        {
            settings.sticky_headers = sticky;
        }
        settings.vertical_tabs = string("/terminal/tabLayout") == Some("vertical");
        settings.vertical_tabs_collapsed = value
            .pointer("/terminal/verticalTabsCollapsed")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if let Some(shown) = value
            .pointer("/terminal/explorerShowHidden")
            .and_then(Value::as_bool)
        {
            settings.explorer_show_hidden = shown;
        }
        if let Some(opacity @ 70..=100) = number("/general/windowOpacity") {
            settings.window_opacity = opacity;
        }
        if let Some(language @ ("en" | "id")) = string("/general/language") {
            settings.language = language.into();
        }
        if let Some(size @ 10..=24) = number("/general/codeEditorFontSize") {
            settings.code_editor_font_size = size as u16;
        }
        if let Some(scale @ 90..=120) = number("/general/uiFontScale") {
            settings.ui_font_scale = scale;
        }
        if let Some(radius @ 0..=100) = number("/general/windowBlurRadius") {
            settings.window_blur_radius = radius;
        }
        settings.window_blur = settings.window_blur_radius > 0;
        if let Some(ligatures) = value
            .pointer("/terminal/fontLigatures")
            .and_then(Value::as_bool)
        {
            settings.ligatures = ligatures;
        }
        if let Some(blink) = value
            .pointer("/terminal/cursorBlink")
            .and_then(Value::as_bool)
        {
            settings.cursor_blink = blink;
        }
        let string = |pointer: &str| value.pointer(pointer).and_then(Value::as_str);
        if let Some(name) = string("/terminal/backgroundAnimation").filter(|name| name.len() <= 40)
        {
            settings.background = name.into();
        }
        if let Some(opacity @ 0..=100) = number("/terminal/backgroundOpacity") {
            settings.background_opacity = opacity;
        }
        settings.background_image = string("/terminal/backgroundImageId").map(str::to_owned);
        if let Some(codex) = value
            .pointer("/terminal/notifications/codex")
            .and_then(Value::as_bool)
        {
            settings.notify_codex = codex;
        }
        if let Some(mode @ ("off" | "highDpi" | "always")) = string("/terminal/thinStrokes") {
            settings.thin_strokes = mode.into();
        }
        settings.quake_enabled = value
            .pointer("/terminal/quake/enabled")
            .and_then(Value::as_bool);
        if let Some(shortcut) = value
            .pointer("/terminal/quake/shortcut")
            .and_then(Value::as_str)
            .filter(|value| value.len() <= 32)
        {
            settings.quake_shortcut = shortcut.into();
        }
        if let Some(width @ 1..=100) = number("/terminal/quake/widthPercent") {
            settings.quake_width = width;
        }
        if let Some(height @ 1..=100) = number("/terminal/quake/heightPercent") {
            settings.quake_height = height;
        }
        settings.terminal_input = match string("/terminal/inputType") {
            Some("shell") => TerminalInput::Ps1,
            Some("raw") => TerminalInput::Raw,
            _ => TerminalInput::Rakit,
        };
        if let Some(enabled) = value
            .pointer("/terminal/notifications/longCommands")
            .and_then(Value::as_bool)
        {
            settings.notify_long_commands = enabled;
        }
        if let Some(seconds @ 1..=86_400) = number("/terminal/notifications/longCommandSeconds") {
            settings.long_command_seconds = seconds;
        }
        let flag = |pointer: &str| value.pointer(pointer).and_then(Value::as_bool);
        let menu = &mut settings.menu_bar;
        // The Linux system tray still supports an application icon.
        menu.enabled = flag("/systray/enabled").unwrap_or(true);
        menu.show_icon = cfg!(target_os = "linux") && flag("/systray/showIcon").unwrap_or(false);
        menu.latency_host =
            string("/systray/latencyHost").and_then(|host| validate_host(host).ok());
        if value.pointer("/systray").is_some_and(Value::is_object) {
            // Older RaKit files use the serde defaults for omitted optional fields.
            menu.network_speed = flag("/systray/networkSpeed").unwrap_or(false);
            menu.sections = [true; 5];
        }
        menu.speed_seconds = number("/systray/networkSpeedUpdateSeconds")
            .filter(|n| (1..=5).contains(n))
            .unwrap_or(menu.speed_seconds);
        menu.font_size = number("/systray/fontSize").filter(|n| (10..=16).contains(n));
        menu.close_to_tray = flag("/general/closeToTray").unwrap_or(menu.close_to_tray);
        menu.hide_from_dock = flag("/general/hideFromDock").unwrap_or(menu.hide_from_dock);
        for ((path, _), enabled) in POPUP_SECTIONS.into_iter().zip(&mut menu.sections) {
            *enabled = flag(path).unwrap_or(*enabled);
        }

        for (path, field, range) in [
            (
                "/ping/intervalSeconds",
                &mut settings.ping_interval_seconds,
                1..=60,
            ),
            (
                "/ping/notificationMisses",
                &mut settings.ping_notification_misses,
                1..=300,
            ),
            (
                "/portScan/timeoutMs",
                &mut settings.port_scan_timeout_ms,
                100..=5000,
            ),
            (
                "/portScan/concurrency",
                &mut settings.port_scan_concurrency,
                1..=128,
            ),
            ("/traceroute/maxHops", &mut settings.trace_max_hops, 1..=30),
            (
                "/traceroute/waitSeconds",
                &mut settings.trace_wait_seconds,
                1..=5,
            ),
        ] {
            if let Some(value) = number(path).filter(|value| range.contains(value)) {
                *field = value;
            }
        }
        if let Some(mode @ ("none" | "left" | "right" | "both")) = string("/terminal/optionAsMeta")
        {
            settings.option_as_meta_mode = mode.into();
        }
        for (pointer, field) in [
            (
                SHOW_TERMINAL_SHORTCUTS,
                &mut settings.show_terminal_shortcuts,
            ),
            ("/ping/notifications", &mut settings.ping_notifications),
            (
                "/ping/resumeOnStartup",
                &mut settings.ping_resume_on_startup,
            ),
            ("/traceroute/saveHistory", &mut settings.trace_save_history),
            ("/terminal/pairBrackets", &mut settings.pair_brackets),
            ("/terminal/agentBar", &mut settings.agent_bar),
            ("/terminal/smartSelect", &mut settings.smart_select),
            ("/terminal/autosuggestions", &mut settings.autosuggestions),
            (
                "/terminal/completionsWhileTyping",
                &mut settings.completions_while_typing,
            ),
        ] {
            if let Some(on) = flag(pointer) {
                *field = on;
            }
        }
        if let Some(behavior @ ("completions" | "autosuggestions")) =
            string("/terminal/tabBehavior")
        {
            settings.tab_behavior = behavior.into();
        }
        if let Some(animation @ ("off" | "slide" | "fade" | "genie")) =
            string("/terminal/quake/animation")
        {
            settings.quake_animation = animation.into();
        }
        let features = &mut settings.ai_features;
        for (pointer, field) in [
            (AI_SUGGESTIONS, &mut features.suggestions),
            (AI_ASK, &mut features.ask),
            (AI_NOTES, &mut features.notes),
            (AI_SQL, &mut features.sql),
            (AI_COMMIT, &mut features.commit),
        ] {
            if let Some(on) = flag(pointer) {
                *field = on;
            }
        }
        if let Some(text) = string(AI_INSTRUCTIONS).filter(|text| {
            text.len() <= AI_INSTRUCTIONS_LIMIT && !text.chars().any(char::is_control)
        }) {
            features.instructions = text.into();
        }
        let ai_text = |key, max| {
            string(key)
                .filter(|text| text.len() <= max && !text.chars().any(char::is_control))
                .unwrap_or_default()
                .to_owned()
        };
        // A file from before the AI group keeps the defaults.
        let parsed = AiSettings {
            enabled: value
                .pointer("/ai/enabled")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            codex: string("/ai/provider") == Some("codexCli"),
            name: ai_text("/ai/name", 128),
            url: ai_text("/ai/serverUrl", 512),
            model: ai_text("/ai/model", 256),
            codex_model: ai_text("/ai/codexModel", 256),
            effort: match string("/ai/codexReasoningEffort") {
                Some(effort @ ("medium" | "high" | "xhigh" | "max")) => effort.into(),
                _ => "low".into(),
            },
        };
        if value.pointer("/ai").is_some() {
            settings.ai = parsed;
            if settings.ai.codex && value.pointer("/ai/codexModel").is_none() {
                settings.ai.codex_model = settings.ai.model.clone();
            }
        }
        settings
    }
}

/// Change one value of `settings.json`, keeping every other key, then return the
/// parsed result. Only for profiles the caller is allowed to write.
pub fn update(data: &DataDir, pointer: &str, value: Value) -> Result<Settings, &'static str> {
    update_many(data, vec![(pointer, value)])
}

/// Like [`update`], with every change written together.
pub fn update_many(data: &DataDir, changes: Vec<(&str, Value)>) -> Result<Settings, &'static str> {
    const FAILED: &str = "Unable to save settings.";
    let _write = SETTINGS_WRITE
        .try_lock()
        .map_err(|_| "Settings are already being saved.")?;
    let (native, shared): (Vec<_>, Vec<_>) = changes
        .into_iter()
        .partition(|(pointer, _)| NATIVE_KEYS.contains(pointer));
    if !native.is_empty() {
        let mut root = data
            .read_small(NATIVE_FILE, 8192)
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_else(|| Value::Object(Default::default()));
        for (pointer, value) in native {
            put(&mut root, pointer, value);
        }
        write(data, NATIVE_FILE, &root)?;
    }
    if shared.is_empty() {
        return Ok(Settings::load(data));
    }
    let path = data.root().join("settings.json");
    let mut root: Value = match data.read_small("settings.json", 8192) {
        Some(text) => {
            serde_json::from_str(&text).map_err(|_| "settings.json is not valid JSON.")?
        }
        None if path.exists() => return Err("settings.json could not be read."),
        None => serde_json::from_str(DEFAULTS).map_err(|_| FAILED)?,
    };
    let defaults: Value = serde_json::from_str(DEFAULTS).map_err(|_| FAILED)?;
    for (pointer, value) in shared {
        // RaKit rejects a group that lacks fields, so a missing one starts whole.
        for (end, _) in pointer.match_indices('/').skip(1) {
            let group = &pointer[..end];
            if root.pointer(group).is_none()
                && let Some(default) = defaults.pointer(group)
            {
                put(&mut root, group, default.clone());
            }
        }
        put(&mut root, pointer, value);
    }
    write(data, "settings.json", &root)?;
    Ok(Settings::load(data))
}

/// Set the value at `pointer`, creating the objects on the way.
fn put(root: &mut Value, pointer: &str, value: Value) {
    let mut target = root;
    for key in pointer.split('/').skip(1) {
        if !target.is_object() {
            *target = Value::Object(Default::default());
        }
        let Some(object) = target.as_object_mut() else {
            return;
        };
        target = object.entry(key).or_insert(Value::Null);
    }
    *target = value;
}

/// Set an invalid `settings.json` aside as `settings.invalid-<id>.json` and
/// start from the defaults. Without this every later save would fail.
/// Returns whether that happened.
pub fn recover(data: &DataDir) -> Result<bool, &'static str> {
    const FAILED: &str = "Unable to recover settings.json.";
    if !data.is_writable() {
        return Ok(false);
    }
    let _write = SETTINGS_WRITE.try_lock().map_err(|_| FAILED)?;
    let path = data.root().join("settings.json");
    let Ok(metadata) = std::fs::metadata(&path) else {
        return Ok(false);
    };
    if !metadata.is_file() {
        return Ok(false);
    }
    // A file that cannot be opened is left alone and reported.
    let bytes = std::fs::read(&path).map_err(|_| FAILED)?;
    let valid = bytes.len() <= 8192
        && serde_json::from_slice::<Value>(&bytes).is_ok_and(|value| value.is_object());
    if valid {
        return Ok(false);
    }
    let id = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |time| time.as_nanos());
    std::fs::rename(
        &path,
        data.root().join(format!("settings.invalid-{id}.json")),
    )
    .map_err(|_| FAILED)?;
    let root = serde_json::from_str(DEFAULTS).map_err(|_| FAILED)?;
    write(data, "settings.json", &root)?;
    Ok(true)
}

/// Replace every preference with RaKit's defaults.
pub fn restore(data: &DataDir) -> Result<Settings, &'static str> {
    let _write = SETTINGS_WRITE
        .try_lock()
        .map_err(|_| "Settings are already being saved.")?;
    let root = serde_json::from_str(DEFAULTS).map_err(|_| "Unable to save settings.")?;
    write_defaults(data, &root)
}

fn write_defaults(data: &DataDir, root: &Value) -> Result<Settings, &'static str> {
    match std::fs::remove_file(data.root().join(NATIVE_FILE)) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => return Err("Unable to save settings."),
    }
    write(data, "settings.json", root)?;
    Ok(Settings::load(data))
}

fn write(data: &DataDir, name: &str, root: &Value) -> Result<(), &'static str> {
    const FAILED: &str = "Unable to save settings.";
    let text = serde_json::to_string_pretty(root).map_err(|_| FAILED)?;
    if text.len() > 8192 {
        return Err(FAILED);
    }
    std::fs::create_dir_all(data.root()).map_err(|_| FAILED)?;
    let temporary = data.root().join(format!(".{name}.tmp"));
    std::fs::write(&temporary, &text).map_err(|_| FAILED)?;
    std::fs::rename(&temporary, data.root().join(name)).map_err(|_| FAILED)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn shell_profiles_keep_ps1_and_raw_is_opt_in() {
        for (kind, expected) in [
            ("rakit", TerminalInput::Rakit),
            ("shell", TerminalInput::Ps1),
            ("raw", TerminalInput::Raw),
        ] {
            let settings = Settings::parse(&json!({"terminal":{"inputType":kind}}).to_string());
            assert_eq!(settings.terminal_input, expected);
        }
    }

    /// Every preference the Settings dialog writes must be read back.
    #[test]
    fn every_written_preference_is_loaded_again() {
        let _test = SETTINGS_WRITE_TEST.lock().unwrap();
        let changes = [
            ("/general/theme", json!("dark")),
            ("/general/accentColor", json!("teal")),
            ("/general/language", json!("id")),
            (SHOW_TERMINAL_SHORTCUTS, json!(false)),
            ("/general/closeToTray", json!(false)),
            ("/general/hideFromDock", json!(true)),
            ("/general/windowOpacity", json!(80)),
            ("/general/windowBlurRadius", json!(22)),
            ("/general/codeEditorFontSize", json!(17)),
            ("/general/uiFontScale", json!(110)),
            #[cfg(target_os = "linux")]
            ("/systray/showIcon", json!(true)),
            ("/systray/latencyHost", json!("youtube.com")),
            ("/systray/enabled", json!(false)),
            ("/systray/networkSpeed", json!(false)),
            ("/systray/networkSpeedUpdateSeconds", json!(4)),
            ("/systray/fontSize", json!(14)),
            ("/systray/popupSections/processes", json!(false)),
            ("/systray/popupSections/ping", json!(true)),
            ("/systray/popupSections/ssh", json!(true)),
            ("/systray/popupSections/notes", json!(true)),
            ("/systray/popupSections/database", json!(true)),
            ("/terminal/inputType", json!("shell")),
            ("/terminal/tabLayout", json!("vertical")),
            ("/terminal/stickyHeaders", json!(false)),
            ("/terminal/scrollback", json!(500)),
            ("/terminal/fontFamily", json!("Monaco")),
            ("/terminal/fontWeight", json!(700)),
            ("/terminal/fontSize", json!(18)),
            ("/terminal/lineHeight", json!(1.5)),
            ("/terminal/notesMatchTerminal", json!(true)),
            ("/terminal/notesFontSize", json!(20)),
            ("/terminal/thinStrokes", json!("always")),
            ("/terminal/fontLigatures", json!(false)),
            ("/terminal/cursorStyle", json!("underline")),
            ("/terminal/cursorBlink", json!(false)),
            ("/terminal/pairBrackets", json!(false)),
            ("/terminal/optionAsMeta", json!("both")),
            ("/terminal/autosuggestions", json!(false)),
            ("/terminal/tabBehavior", json!("autosuggestions")),
            ("/terminal/completionsWhileTyping", json!(true)),
            ("/terminal/smartSelect", json!(false)),
            ("/terminal/wordCharAllowlist", json!("_")),
            ("/terminal/agentBar", json!(false)),
            ("/terminal/agentCommands", json!("aider")),
            ("/terminal/quake/enabled", json!(false)),
            ("/terminal/quake/shortcut", json!("Ctrl+Alt+F1")),
            ("/terminal/quake/animation", json!("fade")),
            ("/terminal/quake/widthPercent", json!(30)),
            ("/terminal/quake/heightPercent", json!(40)),
            ("/terminal/notifications/codex", json!(false)),
            ("/terminal/notifications/longCommands", json!(false)),
            ("/terminal/notifications/longCommandSeconds", json!(30)),
            ("/ping/intervalSeconds", json!(5)),
            ("/ping/notifications", json!(false)),
            ("/ping/notificationMisses", json!(3)),
            ("/ping/resumeOnStartup", json!(false)),
            ("/portScan/timeoutMs", json!(900)),
            ("/portScan/concurrency", json!(8)),
            ("/traceroute/maxHops", json!(12)),
            ("/traceroute/waitSeconds", json!(3)),
            ("/traceroute/saveHistory", json!(false)),
            (AI_SUGGESTIONS, json!(false)),
            (AI_ASK, json!(false)),
            (AI_NOTES, json!(false)),
            (AI_SQL, json!(false)),
            (AI_COMMIT, json!(false)),
            (AI_INSTRUCTIONS, json!("Jawab dalam Bahasa Indonesia.")),
        ];
        let profile = tempfile::tempdir().unwrap();
        let data = DataDir::new(profile.path(), Some(profile.path())).unwrap();
        std::fs::write(profile.path().join("settings.json"), DEFAULTS).unwrap();
        let mut before = format!("{:?}", Settings::load(&data));
        for (pointer, value) in changes {
            let after = format!("{:?}", update(&data, pointer, value).unwrap());
            assert_ne!(before, after, "{pointer} is saved but not loaded");
            before = after;
        }
    }

    #[test]
    fn invalid_settings_are_set_aside_and_saving_works_again() {
        let _test = SETTINGS_WRITE_TEST.lock().unwrap();
        let profile = tempfile::tempdir().unwrap();
        let data = DataDir::new(profile.path(), Some(profile.path())).unwrap();
        assert!(!recover(&data).unwrap());
        std::fs::write(profile.path().join("settings.json"), "{broken").unwrap();
        assert!(update(&data, "/terminal/fontSize", json!(18)).is_err());
        assert!(recover(&data).unwrap());
        assert!(!recover(&data).unwrap());
        let saved = update(&data, "/terminal/fontSize", json!(18)).unwrap();
        assert_eq!(saved.font_size, 18);
        let kept = std::fs::read_dir(profile.path())
            .unwrap()
            .filter_map(Result::ok)
            .find(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with("settings.invalid-")
            })
            .unwrap();
        assert_eq!(std::fs::read_to_string(kept.path()).unwrap(), "{broken");
    }

    #[test]
    fn menu_bar_visibility_is_independent_of_close_behavior() {
        let mut menu =
            Settings::parse(r#"{"general":{"closeToTray":false},"systray":{"networkSpeed":true}}"#)
                .menu_bar;
        assert!(!menu.close_to_tray && menu.has_item());
        menu.network_speed = false;
        assert!(!menu.has_item());
        menu.latency_host = Some("localhost".into());
        assert!(menu.has_item());
        menu.enabled = false;
        assert!(!menu.has_item());
        menu.enabled = true;
        assert!(menu.has_item());
    }

    #[test]
    fn menu_bar_reads_and_preserves_legacy_settings() {
        let _test = SETTINGS_WRITE_TEST.lock().unwrap();
        assert_eq!(Settings::parse(DEFAULTS).menu_bar, MenuBar::default());
        let old =
            Settings::parse(r#"{"systray":{"showIcon":true,"latencyHostId":5,"fontSize":null}}"#)
                .menu_bar;
        assert_eq!(old.latency_host, None);
        assert_eq!(old.show_icon, cfg!(target_os = "linux"));
        for invalid in ["-c", "https://example.org", "a b", ""] {
            let value = json!({"systray":{"latencyHost":invalid}});
            assert!(
                Settings::parse(&value.to_string())
                    .menu_bar
                    .latency_host
                    .is_none()
            );
        }
        assert!(!old.network_speed);
        assert_eq!(old.sections, [true; 5]);

        let profile = tempfile::tempdir().unwrap();
        let data = DataDir::new(profile.path(), Some(profile.path())).unwrap();
        let path = profile.path().join("settings.json");
        std::fs::write(&path, DEFAULTS).unwrap();
        update_many(
            &data,
            vec![
                ("/systray/latencyHost", Value::from("example.org")),
                ("/systray/networkSpeedUpdateSeconds", Value::from(5)),
                ("/systray/fontSize", Value::from(16)),
                ("/systray/popupSections/notes", Value::from(true)),
            ],
        )
        .unwrap();
        let saved = Settings::load(&data).menu_bar;
        assert_eq!(saved.latency_host.as_deref(), Some("example.org"));
        assert_eq!(saved.speed_seconds, 5);
        assert_eq!(saved.font_size, Some(16));
        assert_eq!(saved.sections, [true, false, false, true, false]);
        let json: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        let defaults: Value = serde_json::from_str(DEFAULTS).unwrap();
        assert_eq!(json["terminal"], defaults["terminal"]);
        assert_eq!(json["systray"]["latencyHost"], "example.org");
    }

    #[test]
    fn ui_font_scale_round_trips_with_legacy_settings() {
        let _test = SETTINGS_WRITE_TEST.lock().unwrap();
        let profile = tempfile::tempdir().unwrap();
        let data = DataDir::new(profile.path(), Some(profile.path())).unwrap();
        let path = profile.path().join("settings.json");
        std::fs::write(
            &path,
            r#"{"general":{"uiFontScale":90,"language":"id"},"terminal":{"fontSize":18}}"#,
        )
        .unwrap();

        assert_eq!(Settings::load(&data).ui_font_scale, 90);
        assert_eq!(Settings::load(&data).language, "id");
        update(&data, "/general/uiFontScale", Value::from(120)).unwrap();

        let saved = Settings::load(&data);
        assert_eq!(saved.ui_font_scale, 120);
        assert_eq!(saved.code_editor_font_size, 13);
        assert_eq!(saved.font_size, 18);
        let json: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        assert_eq!(json["general"]["language"], "id");
        for invalid in [89, 121] {
            assert_eq!(
                Settings::parse(&format!(r#"{{"general":{{"uiFontScale":{invalid}}}}}"#))
                    .ui_font_scale,
                100
            );
        }
    }

    #[test]
    fn fresh_and_reset_appearance_match() {
        let fresh = Settings::default();
        let reset = Settings::parse(DEFAULTS);
        assert_eq!(fresh.accent, reset.accent);
        assert_eq!(fresh.appearance_dark, reset.appearance_dark);
        assert_eq!(fresh.appearance_light, reset.appearance_light);
        assert_eq!(fresh.code_editor_font_size, reset.code_editor_font_size);
        assert_eq!(fresh.line_height, reset.line_height);
        assert_eq!(fresh.thin_strokes, reset.thin_strokes);
        assert_eq!(fresh.cursor, reset.cursor);
        assert_eq!(fresh.scrollback, reset.scrollback);
        assert_eq!(fresh.background, reset.background);
        assert_eq!(fresh.background_opacity, reset.background_opacity);
        assert_eq!(fresh.quake_width, reset.quake_width);
        assert_eq!(fresh.quake_height, reset.quake_height);
    }

    #[test]
    fn invalid_values_fall_back_to_the_defaults() {
        let defaults = Settings::parse(DEFAULTS);
        for (pointer, value) in [
            ("/general/theme", Value::from("other")),
            ("/general/windowOpacity", 69.into()),
            ("/general/windowBlurRadius", 101.into()),
            ("/general/codeEditorFontSize", 9.into()),
            ("/general/codeEditorFontSize", 25.into()),
            ("/general/uiFontScale", 121.into()),
            ("/terminal/fontSize", 25.into()),
            ("/terminal/scrollback", 99.into()),
            ("/terminal/thinStrokes", "auto".into()),
            ("/terminal/fontLigatures", 1.into()),
            ("/terminal/smartSelect", "true".into()),
            ("/terminal/wordCharAllowlist", "😀".repeat(65).into()),
            ("/terminal/wordCharAllowlist", "\u{1b}".into()),
            ("/terminal/quake/widthPercent", 0.into()),
        ] {
            let mut root: Value = serde_json::from_str(DEFAULTS).unwrap();
            put(&mut root, pointer, value);
            let parsed = Settings::parse(&root.to_string());
            assert_eq!(format!("{parsed:?}"), format!("{defaults:?}"), "{pointer}");
        }
    }

    #[test]
    fn choices_round_trip_through_settings_json() {
        let _test = SETTINGS_WRITE_TEST.lock().unwrap();
        let profile = tempfile::tempdir().unwrap();
        let data = DataDir::new(profile.path(), Some(profile.path())).unwrap();
        let saved = update_many(
            &data,
            vec![
                ("/general/language", "id".into()),
                ("/general/windowOpacity", 90.into()),
                ("/terminal/fontSize", 18.into()),
                ("/terminal/thinStrokes", "always".into()),
                ("/terminal/wordCharAllowlist", ".-/日本 \t".into()),
                ("/terminal/quake/widthPercent", 90.into()),
                ("/terminal/quake/animation", "genie".into()),
                ("/terminal/notifications/longCommandSeconds", 30.into()),
            ],
        )
        .unwrap();
        for settings in [saved, Settings::load(&data)] {
            assert_eq!(settings.language, "id");
            assert_eq!(settings.window_opacity, 90);
            assert_eq!(settings.font_size, 18);
            assert_eq!(settings.thin_strokes, "always");
            assert_eq!(settings.word_chars, ".-/日本 \t");
            assert_eq!(settings.quake_width, 90);
            assert_eq!(settings.quake_animation, "genie");
            assert_eq!(settings.long_command_seconds, 30);
        }
    }
}
