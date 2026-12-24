//! Read-only view of the RaKit `settings.json`. The Settings UI is not ported yet,
//! so this crate never writes the file. Invalid fields fall back to RaKit defaults.

use crate::DataDir;
use serde_json::Value;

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
pub enum Cursor {
    Bar,
    Block,
    Underline,
}

#[derive(Clone, Debug)]
pub struct Settings {
    pub theme: String,
    pub accent: String,
    pub appearance_dark: String,
    pub appearance_light: String,
    pub custom_dark: Option<Value>,
    pub custom_light: Option<Value>,
    pub font_family: String,
    pub font_weight: u16,
    pub font_size: u16,
    pub line_height: f32,
    pub cursor: Cursor,
    pub scrollback: usize,
    pub option_as_meta: bool,
    pub word_chars: String,
    pub sticky_headers: bool,
    pub vertical_tabs: bool,
    pub explorer_show_hidden: bool,
    /// Type straight into the shell's own prompt instead of the composer.
    pub shell_input: bool,
    pub notify_long_commands: bool,
    pub window_opacity: u64,
    pub window_blur: bool,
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
    pub quake_animate: bool,
    pub long_command_seconds: u64,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: "system".into(),
            accent: "orange".into(),
            appearance_dark: "aura".into(),
            appearance_light: "alabaster".into(),
            custom_dark: None,
            custom_light: None,
            font_family: "Fira Code".into(),
            font_weight: 400,
            font_size: 12,
            line_height: 1.0,
            cursor: Cursor::Block,
            scrollback: 20_000,
            option_as_meta: false,
            word_chars: "-.~/\\".into(),
            sticky_headers: true,
            vertical_tabs: false,
            explorer_show_hidden: false,
            shell_input: false,
            notify_long_commands: true,
            window_opacity: 100,
            window_blur: false,
            ligatures: true,
            notify_codex: true,
            thin_strokes: "off".into(),
            background: "tunnel".into(),
            background_opacity: 9,
            background_image: None,
            cursor_blink: true,
            quake_enabled: None,
            quake_shortcut: "Super+Shift+X".into(),
            quake_width: 60,
            quake_height: 60,
            quake_animate: true,
            long_command_seconds: 10,
        }
    }
}

impl Settings {
    pub fn load(data: &DataDir) -> Self {
        data.read_small("settings.json", 8192)
            .map_or_else(Self::default, |text| Self::parse(&text))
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
        if let Some(height) = value
            .pointer("/terminal/lineHeight")
            .and_then(Value::as_f64)
            .filter(|h| (1.0..=2.0).contains(h))
        {
            settings.line_height = height as f32;
        }
        settings.cursor = match string("/terminal/cursorStyle") {
            Some("bar") => Cursor::Bar,
            Some("underline") => Cursor::Underline,
            _ => Cursor::Block,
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
        if let Some(sticky) = value
            .pointer("/terminal/stickyHeaders")
            .and_then(Value::as_bool)
        {
            settings.sticky_headers = sticky;
        }
        settings.vertical_tabs = string("/terminal/tabLayout") == Some("vertical");
        if let Some(shown) = value
            .pointer("/terminal/explorerShowHidden")
            .and_then(Value::as_bool)
        {
            settings.explorer_show_hidden = shown;
        }
        if let Some(opacity @ 70..=100) = number("/general/windowOpacity") {
            settings.window_opacity = opacity;
        }
        settings.window_blur = number("/general/windowBlurRadius").is_some_and(|radius| radius > 0);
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
        if let Some(width @ 25..=100) = number("/terminal/quake/widthPercent") {
            settings.quake_width = width;
        }
        if let Some(height @ 25..=100) = number("/terminal/quake/heightPercent") {
            settings.quake_height = height;
        }
        settings.quake_animate = value
            .pointer("/terminal/quake/animation")
            .and_then(Value::as_str)
            != Some("off");
        settings.shell_input = string("/terminal/inputType") == Some("shell");
        if let Some(enabled) = value
            .pointer("/terminal/notifications/longCommands")
            .and_then(Value::as_bool)
        {
            settings.notify_long_commands = enabled;
        }
        if let Some(seconds @ 1..=86_400) = number("/terminal/notifications/longCommandSeconds") {
            settings.long_command_seconds = seconds;
        }
        settings
    }
}

/// Change one value of `settings.json`, keeping every other key, then return the
/// parsed result. Only for profiles the caller is allowed to write.
pub fn update(data: &DataDir, pointer: &str, value: Value) -> Result<Settings, &'static str> {
    const FAILED: &str = "Unable to save settings.";
    let path = data.root().join("settings.json");
    let mut root: Value = match data.read_small("settings.json", 8192) {
        Some(text) => {
            serde_json::from_str(&text).map_err(|_| "settings.json is not valid JSON.")?
        }
        None if path.exists() => return Err("settings.json could not be read."),
        None => Value::Object(Default::default()),
    };
    let mut target = &mut root;
    for key in pointer.split('/').skip(1) {
        if !target.is_object() {
            *target = Value::Object(Default::default());
        }
        target = target
            .as_object_mut()
            .ok_or(FAILED)?
            .entry(key)
            .or_insert(Value::Null);
    }
    *target = value;
    let text = serde_json::to_string_pretty(&root).map_err(|_| FAILED)?;
    if text.len() > 8192 {
        return Err(FAILED);
    }
    std::fs::create_dir_all(data.root()).map_err(|_| FAILED)?;
    let temporary = data.root().join(".settings.json.tmp");
    std::fs::write(&temporary, &text).map_err(|_| FAILED)?;
    std::fs::rename(&temporary, path).map_err(|_| FAILED)?;
    Ok(Settings::parse(&text))
}
