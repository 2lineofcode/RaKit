//! RaKit theme catalog mapped to the role names used by the native UI.

use crate::settings::Settings;
use serde_json::Value;

#[derive(Clone, Copy, Debug)]
pub struct Theme {
    pub dark: bool,
    pub frame: u32,
    pub surface: u32,
    pub raised: u32,
    pub line: u32,
    pub text: u32,
    pub muted: u32,
    pub accent: u32,
    pub accent_soft: u32,
    pub warning: u32,
    pub cursor: u32,
    pub terminal: TerminalColors,
}

#[derive(Clone, Copy, Debug)]
pub struct TerminalColors {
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

fn mix(a: u32, b: u32, amount: f32) -> u32 {
    let channel = |shift: u32| {
        let (a, b) = (((a >> shift) & 255) as f32, ((b >> shift) & 255) as f32);
        ((a + (b - a) * amount).round() as u32) << shift
    };
    channel(16) | channel(8) | channel(0)
}

fn accent(name: &str, dark: bool) -> u32 {
    let (night, day) = match name {
        "blue" => (0x79a9ff, 0x315caa),
        "purple" => (0xbd96ff, 0x7546ac),
        "pink" => (0xff8cbd, 0xa83970),
        "green" => (0x78d99a, 0x456d30),
        "teal" => (0x59d6cb, 0x21736d),
        _ => (0xffb066, 0x9b4f16),
    };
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
        surface: background,
        raised: color("hover")?,
        line: color("line")?,
        text,
        muted: color("muted")?,
        accent: color("accent")?,
        accent_soft: color("selection")?,
        warning: color("warning")?,
        cursor: color("cursor")?,
        terminal: TerminalColors {
            foreground: text,
            background,
            ansi: ansi(entry.get("ansi"))?,
        },
    })
}

/// A compact community theme: background, foreground, accent and ANSI only.
fn compact(entry: &Value, dark: bool) -> Option<Theme> {
    let background = hex(entry.get("background"))?;
    let text = hex(entry.get("foreground"))?;
    let accent = hex(entry.get("accent"))?;
    let ansi = ansi(entry.get("ansi"))?;
    Some(Theme {
        dark,
        frame: mix(background, text, 0.07),
        surface: background,
        raised: mix(background, text, 0.12),
        line: mix(background, text, 0.16),
        text,
        muted: mix(background, text, 0.66),
        accent,
        accent_soft: mix(background, accent, if dark { 0.15 } else { 0.09 }),
        warning: ansi[3],
        cursor: accent,
        terminal: TerminalColors {
            foreground: text,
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
    selected
        .or_else(|| base.get(usize::from(!dark)).and_then(|e| full(e, dark)))
        .expect("bundled RaKit palettes are valid")
}
