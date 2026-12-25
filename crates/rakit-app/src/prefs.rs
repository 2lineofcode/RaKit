//! Preferences loaded once at startup and shared by every view.

use gpui::{
    App, Global, Hsla, Pixels, Rgba, Window, WindowAppearance, WindowBackgroundAppearance, px,
    rems, rgb, rgba,
};
use gpui_kit::component::theme::{Theme as KitTheme, ThemeMode};
use rakit_core::{
    i18n,
    settings::{Cursor, Settings},
    theme::{self, Theme},
};
use rakit_terminal::{Caret, Colors, Terminal};

pub struct Prefs {
    pub settings: Settings,
    pub theme: Theme,
    pub saving_settings: bool,
    pub codex: std::sync::Arc<rakit_terminal::ai::CodexSession>,
}

impl Global for Prefs {}

impl Prefs {
    pub fn new(settings: Settings) -> Self {
        i18n::set_language(i18n::Language::from_code(&settings.language));
        let theme = theme::resolve(&settings, true);
        Self {
            settings,
            theme,
            saving_settings: false,
            codex: Default::default(),
        }
    }

    pub fn get(cx: &App) -> &Self {
        cx.global::<Self>()
    }

    pub fn font_size(&self) -> Pixels {
        px(f32::from(self.settings.font_size))
    }

    pub fn line_height(&self) -> Pixels {
        px((f32::from(self.settings.font_size) * 1.35 * self.settings.line_height).round())
    }

    /// A background color with the window opacity applied.
    pub fn background(&self, color: u32) -> Rgba {
        rgba((color << 8) | (self.settings.window_opacity * 255 / 100) as u32)
    }

    pub fn configure(&self, terminal: &Terminal) {
        terminal.set_shell_mode(self.settings.shell_input);
        let colors = &self.theme.terminal;
        terminal.configure(
            Colors {
                foreground: colors.foreground,
                background: colors.background,
                selection: self.theme.accent_soft,
                highlight: mix(colors.background, self.theme.warning),
                ansi: colors.ansi,
            },
            self.settings.scrollback,
            match self.settings.cursor {
                Cursor::Bar => Caret::Beam,
                Cursor::Block => Caret::Block,
                Cursor::Underline => Caret::Underline,
            },
            &self.settings.word_chars,
        );
    }
}

fn mix(a: u32, b: u32) -> u32 {
    ((a >> 1) & 0x7f7f7f) + ((b >> 1) & 0x7f7f7f)
}

pub fn ui_text(points: f32) -> gpui::Rems {
    rems(points / 16.)
}

/// Resolve the `system` theme against the window and keep GPUI Kit controls in step.
pub fn apply_appearance(window: &Window, cx: &mut App) {
    let system_dark = matches!(
        window.appearance(),
        WindowAppearance::Dark | WindowAppearance::VibrantDark
    );
    let theme = theme::resolve(&Prefs::get(cx).settings, system_dark);
    cx.global_mut::<Prefs>().theme = theme;
    let settings = &Prefs::get(cx).settings;
    let font_size = px(16. * settings.ui_font_scale as f32 / 100.);
    window.set_background_appearance(if settings.window_opacity >= 100 {
        WindowBackgroundAppearance::Opaque
    } else if settings.window_blur {
        WindowBackgroundAppearance::Blurred
    } else {
        WindowBackgroundAppearance::Transparent
    });
    let mode = if theme.dark {
        ThemeMode::Dark
    } else {
        ThemeMode::Light
    };
    KitTheme::change(mode, None, cx);
    // Kit controls, the code editor and Markdown follow RaKit's colors.
    let kit = KitTheme::global_mut(cx);
    kit.font_size = font_size;
    let style = |color: u32| serde_json::json!({ "color": format!("#{color:06x}") });
    let keyword = style(theme.syntax_keyword);
    let number = style(theme.syntax_number);
    let types = style(theme.syntax_type);
    let string = style(theme.syntax_string);
    let syntax = serde_json::json!({
        "keyword": keyword,
        "string": string,
        "string.regex": string,
        "number": number,
        "constant": number,
        "boolean": number,
        "type": types,
        "constructor": types,
        "tag": types,
        "property": types,
        "attribute": types,
        "function": style(theme.syntax_function),
        "comment": { "color": format!("#{:06x}", theme.muted), "font_style": "italic" },
        "comment_doc": { "color": format!("#{:06x}", theme.muted), "font_style": "italic" },
        "emphasis": { "font_style": "italic" },
        "emphasis.strong": { "font_weight": 700 },
        "title": { "font_weight": 700 },
    });
    if let Ok(syntax) = serde_json::from_value(syntax) {
        std::sync::Arc::make_mut(&mut kit.highlight_theme)
            .style
            .syntax = syntax;
    }
    let colors = &mut kit.colors;
    let color = |value: u32| Hsla::from(rgb(value));
    colors.background = color(theme.terminal.background);
    colors.foreground = color(theme.text);
    colors.muted = color(theme.control);
    colors.muted_foreground = color(theme.muted);
    colors.border = color(theme.line);
    colors.input = color(theme.control_border);
    colors.link = color(theme.accent);
    colors.link_hover = color(theme.accent);
    colors.link_active = color(theme.accent);
    colors.caret = color(theme.accent);
    colors.ring = color(theme.accent);
    colors.selection = color(theme.accent_soft);
    colors.table_head = color(theme.panel);
    colors.table_head_foreground = color(theme.heading);
    // Markdown takes its defaults from the colors above.
    KitTheme::sync_base(cx);
}

/// Change the terminal font size for this run; `settings.json` is left untouched.
pub fn step_font_size(delta: i16, cx: &mut App) {
    let settings = &mut cx.global_mut::<Prefs>().settings;
    settings.font_size = settings
        .font_size
        .saturating_add_signed(delta)
        .clamp(10, 24);
    cx.refresh_windows();
}
