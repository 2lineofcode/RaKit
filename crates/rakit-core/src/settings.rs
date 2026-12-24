//! Read-only view of the RaKit `settings.json`. The Settings UI is not ported yet,
//! so this crate never writes the file. Invalid fields fall back to RaKit defaults.

use crate::DataDir;
use serde_json::Value;

const FONTS: [&str; 7] = [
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
        settings
    }
}
