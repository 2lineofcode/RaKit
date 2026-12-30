//! RaKit theme catalog mapped to the role names used by the native UI.

use crate::settings::Settings;
use serde_json::Value;

#[derive(Clone, Copy, Debug)]
pub struct Theme {
    pub dark: bool,
    pub frame: u32,
    pub active_tab: u32,
    pub title_bar: Option<u32>,
    pub surface: u32,
    /// Cards, one step above `surface`.
    pub card: u32,
    pub raised: u32,
    pub line: u32,
    pub text: u32,
    pub muted: u32,
    pub accent: u32,
    pub accent_soft: u32,
    pub warning: u32,
    pub cursor: u32,
    /// Sidebars and the composer.
    pub panel: u32,
    /// Chips and input fields.
    pub control: u32,
    pub success: u32,
    pub error: u32,
    /// Sidebar rows and idle tabs; between `muted` and `text`.
    pub secondary: u32,
    pub heading: u32,
    pub control_border: u32,
    pub syntax_keyword: u32,
    pub syntax_type: u32,
    pub syntax_function: u32,
    pub syntax_string: u32,
    pub syntax_number: u32,
    /// Text on an accent background.
    pub accent_contrast: u32,
    pub terminal: TerminalColors,
}

#[derive(Clone, Copy, Debug)]
pub struct TerminalColors {
    /// Background and text overrides for selected cells.
    pub selection: Option<(u32, u32)>,
    pub foreground: u32,
    pub background: u32,
    pub ansi: [u32; 16],
}

fn hex(value: Option<&Value>) -> Option<u32> {
    let text = value?.as_str()?.strip_prefix('#')?;
    (text.len() == 6)
        .then(|| u32::from_str_radix(text, 16).ok())
        .flatten()
}

/// The same arithmetic as RaKit's `mix`, so both round alike.
fn mix(a: u32, b: u32, amount: f64) -> u32 {
    let channel = |shift: u32| {
        let (a, b) = (f64::from((a >> shift) & 255), f64::from((b >> shift) & 255));
        ((a * (1. - amount) + b * amount).round() as u32) << shift
    };
    channel(16) | channel(8) | channel(0)
}

impl Theme {
    /// Keep edits, additions and removals distinct even in monochrome terminal palettes.
    pub fn diff_colors(self) -> (u32, u32, u32) {
        (
            accent("blue", self.dark),
            accent("green", self.dark),
            accent("pink", self.dark),
        )
    }
}

/// Selectable accents: name, label, dark and light (D63).
pub const ACCENTS: [(&str, &str, u32, u32); 6] = [
    ("blue", "Blue", 0x4c8dff, 0x1663e8),
    ("purple", "Purple", 0xa675ff, 0x7c3aed),
    ("pink", "Pink", 0xff5ca8, 0xd01b72),
    ("orange", "Orange", 0xff9633, 0xbc4f08),
    ("green", "Green", 0x2fd67b, 0x0d7d40),
    ("teal", "Teal", 0x14d3c2, 0x087a75),
];

fn accent(name: &str, dark: bool) -> u32 {
    let (.., night, day) = ACCENTS
        .into_iter()
        .find(|(accent, ..)| *accent == name)
        .unwrap_or(ACCENTS[0]);
    if dark { night } else { day }
}

fn ansi(value: Option<&Value>) -> Option<[u32; 16]> {
    let list = value?.as_array()?;
    let mut colors = [0; 16];
    if list.len() != 16 {
        return None;
    }
    for (slot, color) in colors.iter_mut().zip(list) {
        *slot = hex(Some(color))?;
    }
    Some(colors)
}

/// A full `{colors, ansi}` theme, as stored for base and custom themes.
fn full(entry: &Value, dark: bool) -> Option<Theme> {
    let color = |name: &str| hex(entry.pointer("/colors")?.get(name));
    let background = color("canvas")?;
    let text = color("text")?;
    Some(Theme {
        dark,
        frame: color("toolbar")?,
        title_bar: color("title-bar"),
        active_tab: color("active-tab").unwrap_or(background),
        surface: background,
        card: color("card")?,
        raised: color("hover")?,
        line: color("line")?,
        text,
        muted: color("muted")?,
        accent: color("accent")?,
        accent_soft: color("selection")?,
        warning: color("warning")?,
        cursor: color("cursor")?,
        panel: color("panel")?,
        control: color("control")?,
        success: color("success")?,
        error: color("error")?,
        secondary: color("secondary")?,
        heading: color("heading")?,
        control_border: color("control-border")?,
        syntax_keyword: color("syntax-keyword")?,
        syntax_type: color("syntax-type")?,
        syntax_function: color("syntax-function")?,
        syntax_string: color("syntax-string")?,
        syntax_number: color("syntax-number")?,
        accent_contrast: 0,
        terminal: TerminalColors {
            selection: color("terminal-selection").zip(color("selection-text")),
            foreground: color("terminal-foreground").unwrap_or(text),
            background,
            ansi: ansi(entry.get("ansi"))?,
        },
    })
}

/// Keep terminal colors intact and apply contrast adjustments only to UI roles.
fn compact(entry: &Value, dark: bool) -> Option<Theme> {
    let background = hex(entry.get("background"))?;
    let foreground = hex(entry.get("foreground"))?;
    let ansi = ansi(entry.get("ansi"))?;
    let tone = |amount| mix(background, foreground, amount);
    let layer = |name: &str, amount| hex(entry.get(name)).unwrap_or_else(|| tone(amount));
    let accent = readable(hex(entry.get("accent"))?, background);
    let selection = mix(background, accent, 0.22);
    // Text also has to stay readable on the selection color.
    let legible = |color| readable(readable(color, background), selection);
    let status = |normal: usize, bright: usize| {
        readable(ansi[if dark { bright } else { normal }], background)
    };
    let text = legible(foreground);
    Some(Theme {
        dark,
        frame: layer("toolbar", 0.045),
        title_bar: hex(entry.get("title-bar")),
        active_tab: background,
        surface: background,
        card: layer("card", 0.035),
        raised: layer("hover", 0.1),
        line: tone(0.13),
        text,
        muted: legible(tone(0.66)),
        accent,
        accent_soft: selection,
        warning: status(3, 11),
        cursor: hex(entry.get("cursor")).unwrap_or(accent),
        panel: layer("panel", 0.025),
        control: layer("control", 0.065),
        success: status(2, 10),
        error: status(1, 9),
        secondary: legible(tone(0.8)),
        heading: text,
        control_border: tone(0.25),
        syntax_keyword: readable(ansi[5], background),
        syntax_type: readable(ansi[6], background),
        syntax_function: readable(ansi[4], background),
        syntax_string: readable(ansi[2], background),
        syntax_number: readable(ansi[3], background),
        accent_contrast: 0,
        terminal: TerminalColors {
            selection: hex(entry.get("terminal-selection")).zip(hex(entry.get("selection-text"))),
            foreground,
            background,
            ansi,
        },
    })
}

pub fn resolve(settings: &Settings, system_dark: bool) -> Theme {
    let dark = match settings.theme.as_str() {
        "dark" => true,
        "light" => false,
        _ => system_dark,
    };
    let mode = if dark { "dark" } else { "light" };
    let (id, custom) = if dark {
        (&settings.appearance_dark, &settings.custom_dark)
    } else {
        (&settings.appearance_light, &settings.custom_light)
    };
    let base: Vec<Value> =
        serde_json::from_str(include_str!("../assets/base.json")).unwrap_or_default();
    let community: Vec<Value> =
        serde_json::from_str(include_str!("../assets/community.json")).unwrap_or_default();
    let matches = |entry: &&Value| {
        entry.get("id").and_then(Value::as_str) == Some(id.as_str())
            && entry.get("mode").and_then(Value::as_str) == Some(mode)
    };
    let selected = if id == "custom" {
        custom.as_ref().and_then(|theme| full(theme, dark))
    } else if let Some(entry) = base.iter().find(matches) {
        full(entry, dark).map(|mut theme| {
            theme.accent = accent(&settings.accent, dark);
            theme.cursor = theme.accent;
            theme.accent_soft = mix(theme.surface, theme.accent, if dark { 0.15 } else { 0.09 });
            theme
        })
    } else {
        community
            .iter()
            .find(matches)
            .and_then(|e| compact(e, dark))
    };
    let mut theme = selected
        .or_else(|| base.get(usize::from(!dark)).and_then(|e| full(e, dark)))
        .expect("bundled RaKit palettes are valid");
    theme.accent_contrast = contrast(theme.accent);
    theme
}

fn luminance(color: u32) -> f32 {
    let linear = |shift: u32| {
        let value = ((color >> shift) & 255) as f32 / 255.;
        if value <= 0.04045 {
            value / 12.92
        } else {
            ((value + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * linear(16) + 0.7152 * linear(8) + 0.0722 * linear(0)
}

/// Black or white, whichever reads better on `color`.
fn contrast(color: u32) -> u32 {
    if luminance(color) > 0.179 {
        0x000000
    } else {
        0xffffff
    }
}

fn readable(color: u32, background: u32) -> u32 {
    let target = contrast(background);
    let background_luminance = luminance(background);
    (0..=100)
        .map(|step| mix(color, target, f64::from(step) / 100.))
        .find(|&candidate| {
            let value = luminance(candidate);
            (value.max(background_luminance) + 0.05) / (value.min(background_luminance) + 0.05)
                >= 4.5
        })
        .unwrap_or(target)
}

/// Theme ids and names available for one mode, in catalog order.
pub fn presets(dark: bool) -> Vec<(String, String)> {
    let mode = if dark { "dark" } else { "light" };
    [
        include_str!("../assets/base.json"),
        include_str!("../assets/community.json"),
    ]
    .iter()
    .flat_map(|text| serde_json::from_str::<Vec<Value>>(text).unwrap_or_default())
    .filter(|entry| entry.get("mode").and_then(Value::as_str) == Some(mode))
    .filter_map(|entry| {
        let field = |name: &str| entry.get(name).and_then(Value::as_str).map(str::to_owned);
        Some((field("id")?, field("name")?))
    })
    .collect()
}

/// One row of the theme picker: the colors its small preview shows.
#[derive(Clone, Debug)]
pub struct Preset {
    pub id: String,
    pub name: String,
    pub background: u32,
    pub foreground: u32,
    pub accent: u32,
    pub ansi: [u32; 16],
}

/// Presets of one mode followed by its custom theme, in picker order.
pub fn previews(settings: &Settings, dark: bool) -> Vec<Preset> {
    let mode = if dark { "dark" } else { "light" };
    let preset = |id: &str, name: &str, theme: Theme| Preset {
        id: id.to_owned(),
        name: name.to_owned(),
        background: theme.terminal.background,
        foreground: theme.terminal.foreground,
        accent: if id == "rakit-dark" || id == "rakit-light" {
            accent(&settings.accent, dark)
        } else {
            theme.accent
        },
        ansi: theme.terminal.ansi,
    };
    let mut list: Vec<Preset> = [
        (include_str!("../assets/base.json"), true),
        (include_str!("../assets/community.json"), false),
    ]
    .iter()
    .flat_map(|(text, base)| {
        serde_json::from_str::<Vec<Value>>(text)
            .unwrap_or_default()
            .into_iter()
            .filter(|entry| entry.get("mode").and_then(Value::as_str) == Some(mode))
            .filter_map(|entry| {
                let theme = if *base {
                    full(&entry, dark)
                } else {
                    compact(&entry, dark)
                }?;
                Some(preset(
                    entry.get("id")?.as_str()?,
                    entry.get("name")?.as_str()?,
                    theme,
                ))
            })
            .collect::<Vec<_>>()
    })
    .collect();
    let custom = if dark {
        &settings.custom_dark
    } else {
        &settings.custom_light
    };
    if let Some(custom) = custom {
        let name = custom.get("name").and_then(Value::as_str);
        list.extend(
            full(custom, dark).map(|theme| preset("custom", name.unwrap_or("Custom"), theme)),
        );
    }
    list
}

/// Color roles of a RaKit theme file.
const ROLES: [&str; 31] = [
    "canvas",
    "panel",
    "toolbar",
    "border",
    "card",
    "control",
    "hover",
    "line",
    "control-border",
    "muted",
    "secondary",
    "text",
    "heading",
    "accent",
    "success",
    "action-pause",
    "error",
    "warning",
    "warning-bg",
    "warning-border",
    "selection",
    "success-border",
    "danger-bg",
    "danger-hover",
    "danger-border",
    "cursor",
    "syntax-keyword",
    "syntax-string",
    "syntax-number",
    "syntax-type",
    "syntax-function",
];

/// Validate a theme file the way RaKit does; returns it with its `mode`.
pub fn parse_file(text: &str) -> Result<(Value, bool), &'static str> {
    const INVALID: &str = "Invalid theme file.";
    if text.len() > 8192 {
        return Err("Theme file exceeds 8 KiB.");
    }
    let value: Value = serde_json::from_str(text).map_err(|_| INVALID)?;
    let color = |entry: &Value| {
        entry.as_str().is_some_and(|text| {
            text.len() == 7
                && text.starts_with('#')
                && text[1..].bytes().all(|byte| byte.is_ascii_hexdigit())
        })
    };
    let dark = match value.get("mode").and_then(Value::as_str) {
        Some("dark") => true,
        Some("light") => false,
        _ => return Err(INVALID),
    };
    let name = value.get("name").and_then(Value::as_str).ok_or(INVALID)?;
    let colors = value
        .get("colors")
        .and_then(Value::as_object)
        .ok_or(INVALID)?;
    let ansi = value.get("ansi").and_then(Value::as_array).ok_or(INVALID)?;
    let valid = value.as_object().is_some_and(|object| object.len() == 4)
        && !name.trim().is_empty()
        && name.chars().count() <= 60
        && !name.chars().any(char::is_control)
        && ROLES.iter().all(|role| colors.contains_key(*role))
        && colors.contains_key("terminal-selection") == colors.contains_key("selection-text")
        && colors.iter().all(|(role, value)| {
            color(value)
                && (ROLES.contains(&role.as_str())
                    || matches!(
                        role.as_str(),
                        "title-bar"
                            | "active-tab"
                            | "terminal-foreground"
                            | "terminal-selection"
                            | "selection-text"
                    ))
        })
        && ansi.len() == 16
        && ansi.iter().all(color);
    valid.then_some((value, dark)).ok_or(INVALID)
}

/// The active theme as a theme file. Stored full themes are written as they
/// are; compact ones are filled in from the colors the native UI derives.
pub fn export(settings: &Settings, system_dark: bool) -> Value {
    let theme = resolve(settings, system_dark);
    let (id, custom) = if theme.dark {
        (&settings.appearance_dark, &settings.custom_dark)
    } else {
        (&settings.appearance_light, &settings.custom_light)
    };
    if let Some((value, _)) = custom
        .as_ref()
        .filter(|_| id == "custom")
        .and_then(|custom| parse_file(&custom.to_string()).ok())
    {
        return value;
    }
    let hex = |color: u32| Value::from(format!("#{color:06x}"));
    let ansi = theme.terminal.ansi;
    let mut colors: serde_json::Map<String, Value> = ROLES
        .iter()
        .map(|&role| {
            let color = match role {
                "canvas" => theme.terminal.background,
                "panel" => theme.panel,
                "card" => theme.card,
                "toolbar" => theme.frame,
                "control" => theme.control,
                "hover" => theme.raised,
                "border" | "line" => theme.line,
                "control-border" => theme.control_border,
                "muted" => theme.muted,
                "secondary" => theme.secondary,
                "text" => theme.text,
                "heading" => theme.heading,
                "accent" => theme.accent,
                "syntax-keyword" => theme.syntax_keyword,
                "selection" => theme.accent_soft,
                "cursor" => theme.cursor,
                "success" | "success-border" => theme.success,
                "syntax-string" => theme.syntax_string,
                "error" | "danger-hover" | "danger-border" => theme.error,
                "danger-bg" | "warning-bg" => theme.raised,
                "syntax-number" => theme.syntax_number,
                "syntax-type" => theme.syntax_type,
                "syntax-function" => theme.syntax_function,
                _ => theme.warning,
            };
            (role.to_owned(), hex(color))
        })
        .collect();
    if let Some(color) = theme.title_bar {
        colors.insert("title-bar".into(), hex(color));
    }
    if theme.active_tab != theme.surface {
        colors.insert("active-tab".into(), hex(theme.active_tab));
    }
    if theme.terminal.foreground != theme.text {
        colors.insert("terminal-foreground".into(), hex(theme.terminal.foreground));
    }
    if let Some((background, text)) = theme.terminal.selection {
        colors.insert("terminal-selection".into(), hex(background));
        colors.insert("selection-text".into(), hex(text));
    }
    let name = presets(theme.dark)
        .into_iter()
        .find(|(preset, _)| preset == id)
        .map_or_else(|| "RaKit theme".to_owned(), |(_, name)| name);
    serde_json::json!({
        "name": name,
        "mode": if theme.dark { "dark" } else { "light" },
        "colors": colors,
        "ansi": ansi.map(hex),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exported_presets_are_valid_custom_themes_with_the_same_ui_colors() {
        let mut settings = Settings {
            theme: "system".into(),
            ..Settings::default()
        };
        for dark in [false, true] {
            let original = resolve(&settings, dark);
            let (value, mode) = parse_file(&export(&settings, dark).to_string()).unwrap();
            assert_eq!(mode, dark);
            if dark {
                settings.appearance_dark = "custom".into();
                settings.custom_dark = Some(value);
            } else {
                settings.appearance_light = "custom".into();
                settings.custom_light = Some(value);
            }
            let custom = resolve(&settings, dark);
            assert_eq!(format!("{original:?}"), format!("{custom:?}"));
        }
    }

    fn ratio(a: u32, b: u32) -> f32 {
        let (a, b) = (luminance(a), luminance(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn catalog_keeps_at_least_50_distinct_readable_themes_per_mode() {
        let mut ids = std::collections::HashSet::new();
        for dark in [true, false] {
            let presets = presets(dark);
            assert!(presets.len() >= 50, "dark={dark}");
            let mut palettes = std::collections::HashSet::new();
            for (id, name) in presets {
                assert!(ids.insert(id.clone()), "duplicate id {id}");
                let settings = Settings {
                    theme: if dark { "dark" } else { "light" }.into(),
                    appearance_dark: id.clone(),
                    appearance_light: id,
                    ..Settings::default()
                };
                let theme = resolve(&settings, dark);
                assert!(palettes.insert((theme.surface, theme.text, theme.terminal.ansi)));
                for color in [theme.text, theme.muted, theme.secondary] {
                    for background in [theme.surface, theme.accent_soft] {
                        assert!(ratio(color, background) >= 4.5, "{name}");
                    }
                }
                assert!(ratio(theme.accent_contrast, theme.accent) >= 4.5, "{name}");
            }
        }
    }

    #[test]
    fn community_palettes_survive_resolution_preview_and_export() {
        let entries: Vec<Value> =
            serde_json::from_str(include_str!("../assets/community.json")).unwrap();
        let mut settings = Settings {
            theme: "system".into(),
            ..Settings::default()
        };
        for dark in [false, true] {
            let list = previews(&settings, dark);
            for entry in entries
                .iter()
                .filter(|e| e["mode"] == if dark { "dark" } else { "light" })
            {
                let id = entry["id"].as_str().unwrap();
                settings.appearance_dark = id.into();
                settings.appearance_light = id.into();
                let theme = resolve(&settings, dark);
                let preview = list.iter().find(|p| p.id == id).unwrap();
                assert_eq!(
                    theme.terminal.ansi,
                    ansi(entry.get("ansi")).unwrap(),
                    "{id}"
                );
                assert_eq!(
                    theme.terminal.foreground,
                    hex(entry.get("foreground")).unwrap()
                );
                assert_eq!(
                    theme.terminal.background,
                    hex(entry.get("background")).unwrap()
                );
                assert_eq!(preview.ansi, theme.terminal.ansi);
                assert_eq!(preview.foreground, theme.terminal.foreground);
                assert_eq!(preview.accent, theme.accent);
                let (value, _) = parse_file(&export(&settings, dark).to_string()).unwrap();
                let custom = full(&value, dark).unwrap();
                assert_eq!(custom.terminal.foreground, theme.terminal.foreground);
                assert_eq!(custom.terminal.selection, theme.terminal.selection);
                assert_eq!(custom.cursor, theme.cursor);
                assert_eq!(custom.active_tab, theme.active_tab);
                if matches!(id, "rose-pine" | "rose-pine-moon") {
                    assert_eq!(custom.title_bar, theme.title_bar);
                    assert_eq!(theme.active_tab, theme.surface);
                    assert_eq!(theme.title_bar, Some(theme.frame));
                    assert!(luminance(theme.frame) < luminance(theme.surface));
                    assert!(ratio(theme.accent, theme.active_tab) >= 3.0);
                    assert!(ratio(theme.text, theme.active_tab) >= 4.5);
                }
                assert_eq!(custom.text, theme.text);
                assert_eq!(custom.terminal.ansi, theme.terminal.ansi);
            }
        }
    }

    #[test]
    fn rakit_light_keeps_colored_terminal_text_visible() {
        let settings = Settings {
            theme: "light".into(),
            appearance_light: "rakit-light".into(),
            ..Settings::default()
        };
        let terminal = resolve(&settings, false).terminal;
        for slot in (1..7).chain(8..15) {
            assert!(ratio(terminal.ansi[slot], terminal.background) >= 4.5);
        }
    }

    #[test]
    fn legacy_theme_files_still_use_ui_text_and_selection() {
        let base: Vec<Value> = serde_json::from_str(include_str!("../assets/base.json")).unwrap();
        for mut entry in base {
            entry.as_object_mut().unwrap().remove("id");
            let (value, dark) = parse_file(&entry.to_string()).unwrap();
            let theme = full(&value, dark).unwrap();
            assert_eq!(theme.terminal.foreground, theme.text);
            assert_eq!(theme.terminal.selection, None);
        }
    }

    #[test]
    fn custom_theme_files_are_bounded_and_strict() {
        let valid = export(&Settings::default(), true);
        assert!(parse_file(&valid.to_string()).is_ok());
        let mutations: [fn(&mut Value); 11] = [
            |v| {
                v["colors"]
                    .as_object_mut()
                    .unwrap()
                    .remove("selection-text");
                v["colors"]["terminal-selection"] = "#abcdef".into();
            },
            |v| v["colors"]["terminal-foreground"] = "#abc".into(),
            |v| v["colors"]["canvas"] = "url(secret)".into(),
            |v| {
                v["colors"].as_object_mut().unwrap().remove("text");
            },
            |v| v["colors"]["unknown"] = "#ffffff".into(),
            |v| {
                v["ansi"].as_array_mut().unwrap().pop();
            },
            |v| v["ansi"][0] = "#fff".into(),
            |v| v["extra"] = true.into(),
            |v| v["name"] = "x".repeat(61).into(),
            |v| v["name"] = "bad\u{85}".into(),
            |v| v["mode"] = "system".into(),
        ];
        for mutate in mutations {
            let mut value = valid.clone();
            mutate(&mut value);
            assert_eq!(parse_file(&value.to_string()), Err("Invalid theme file."));
        }
        for text in ["null", "[]", "true", "\"foo\"", "{"] {
            assert_eq!(parse_file(text), Err("Invalid theme file."));
        }
        assert_eq!(
            parse_file(&" ".repeat(8193)),
            Err("Theme file exceeds 8 KiB.")
        );
    }
}
