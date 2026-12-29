//! Preferences loaded once at startup and shared by every view.

use gpui::{
    App, Global, Hsla, Pixels, Rgba, Window, WindowAppearance, WindowBackgroundAppearance, px,
    rems, rgb, rgba,
};
use gpui_kit::component::{
    input::CursorBlink,
    theme::{Theme as KitTheme, ThemeMode},
};
use rakit_core::{
    DataDir, i18n,
    settings::{Cursor, Settings},
    theme::{self, Theme},
};
use rakit_terminal::{Caret, Colors, Terminal};

pub struct Prefs {
    pub settings: Settings,
    pub theme: Theme,
    pub codex: std::sync::Arc<rakit_terminal::ai::CodexSession>,
}

impl Global for Prefs {}

#[cfg(target_os = "linux")]
fn linux_font<'a>(requested: &'a str, installed: &[String]) -> &'a str {
    [
        requested,
        "DejaVu Sans Mono",
        "Liberation Mono",
        "Noto Sans Mono",
        "Ubuntu Mono",
        "JetBrains Mono",
        "Fira Code",
    ]
    .into_iter()
    .find(|name| installed.iter().any(|family| family == name))
    .unwrap_or(requested)
}

#[cfg(all(test, target_os = "linux"))]
#[test]
fn terminal_keeps_installed_fonts_and_replaces_missing_ones() {
    let fonts = ["DejaVu Sans Mono".into(), "JetBrains Mono".into()];
    assert_eq!(linux_font("Fira Code", &fonts), "DejaVu Sans Mono");
    assert_eq!(linux_font("JetBrains Mono", &fonts), "JetBrains Mono");
}

impl Prefs {
    pub fn new(settings: Settings) -> Self {
        i18n::set_language(i18n::Language::from_code(&settings.language));
        let theme = theme::resolve(&settings, true);
        Self {
            settings,
            theme,
            codex: Default::default(),
        }
    }

    pub fn get(cx: &App) -> &Self {
        cx.global::<Self>()
    }

    #[cfg(target_os = "linux")]
    pub fn fonts(cx: &App) -> &'static [String] {
        static FONTS: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
        FONTS.get_or_init(|| cx.text_system().all_font_names())
    }

    pub fn terminal_font(&self, _cx: &App) -> String {
        let family = &self.settings.font_family;
        #[cfg(target_os = "linux")]
        {
            let fonts = Self::fonts(_cx);
            linux_font(family, fonts).to_owned()
        }
        #[cfg(not(target_os = "linux"))]
        family.clone()
    }

    pub fn font_size(&self) -> Pixels {
        px(f32::from(self.settings.font_size))
    }

    pub fn line_height(&self) -> Pixels {
        px((f32::from(self.settings.font_size) * 1.35 * self.settings.line_height).round())
    }

    /// The window frame, painted once under everything else. It lets more
    /// through than the surfaces so the cards stay apart.
    pub fn frame_fill(&self, color: u32) -> Rgba {
        let opacity = self.opacity();
        with_alpha(color, opacity * opacity)
    }

    /// A card's surface over `frame_fill`: the two layers together come to the
    /// window opacity, instead of stacking into a nearly solid window.
    pub fn surface_fill(&self, color: u32) -> Rgba {
        let opacity = self.opacity();
        let frame = opacity * opacity;
        let alpha = if opacity >= 1. {
            1.
        } else {
            (opacity - frame) / (1. - frame)
        };
        with_alpha(color, alpha)
    }

    fn opacity(&self) -> f32 {
        self.settings.window_opacity.min(100) as f32 / 100.
    }

    pub fn configure(&self, terminal: &Terminal) {
        let colors = &self.theme.terminal;
        terminal.configure(
            Colors {
                foreground: colors.foreground,
                background: colors.background,
                selection: colors
                    .selection
                    .map_or(self.theme.accent_soft, |(bg, _)| bg),
                selection_text: colors.selection.map(|(_, fg)| fg),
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

fn with_alpha(color: u32, alpha: f32) -> Rgba {
    rgba((color << 8) | (alpha * 255.).round() as u32)
}

fn mix(a: u32, b: u32) -> u32 {
    ((a >> 1) & 0x7f7f7f) + ((b >> 1) & 0x7f7f7f)
}

pub fn ui_text(points: f32) -> gpui::Rems {
    rems(points / 16.)
}

/// Blur what is behind the window by `radius` points, as RaKit does. AppKit has
/// no numeric backdrop radius, so the WindowServer call is found at runtime.
#[cfg(target_os = "macos")]
fn set_background_blur(window: &Window, radius: i32) {
    type Connection = unsafe extern "C" fn() -> i32;
    type SetBlur = unsafe extern "C" fn(i32, i32, i32) -> i32;
    static FUNCTIONS: std::sync::OnceLock<Option<(Connection, SetBlur)>> =
        std::sync::OnceLock::new();
    let Some(number) = crate::quake::native_window(window)
        .and_then(|window| i32::try_from(window.windowNumber()).ok())
        .filter(|number| *number > 0)
    else {
        return;
    };
    // SAFETY: the symbols are looked up by name and have these C signatures.
    let functions = FUNCTIONS.get_or_init(|| unsafe {
        let connection = libc::dlsym(libc::RTLD_DEFAULT, c"CGSMainConnectionID".as_ptr());
        let blur = libc::dlsym(
            libc::RTLD_DEFAULT,
            c"CGSSetWindowBackgroundBlurRadius".as_ptr(),
        );
        if connection.is_null() || blur.is_null() {
            return None;
        }
        Some((
            std::mem::transmute::<*mut libc::c_void, Connection>(connection),
            std::mem::transmute::<*mut libc::c_void, SetBlur>(blur),
        ))
    });
    if let Some((connection, blur)) = functions {
        // SAFETY: the window is this app's own, on the main thread.
        unsafe { blur(connection(), number, radius) };
    }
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
    } else if cfg!(target_os = "linux") && settings.window_blur_radius > 0 {
        WindowBackgroundAppearance::Blurred
    } else {
        // GPUI's blurred backdrop has one fixed strength; the radius is set below.
        WindowBackgroundAppearance::Transparent
    });
    #[cfg(target_os = "macos")]
    let radius = if settings.window_opacity >= 100 {
        0
    } else {
        settings.window_blur_radius
    };
    #[cfg(target_os = "macos")]
    set_background_blur(window, radius as i32);
    let editor_size = px(f32::from(settings.code_editor_font_size));
    let blink = settings.cursor_blink;
    let mode = if theme.dark {
        ThemeMode::Dark
    } else {
        ThemeMode::Light
    };
    KitTheme::change(mode, None, cx);
    // Kit controls, the code editor and Markdown follow RaKit's colors.
    let kit = KitTheme::global_mut(cx);
    kit.font_size = font_size;
    kit.mono_font_size = editor_size;
    // RaKit's caret stops blinking after five one-second cycles.
    kit.cursor_blink = if blink {
        CursorBlink::default().with_idle_timeout(std::time::Duration::from_secs(5))
    } else {
        CursorBlink::steady()
    };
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
    let color = |value: u32| Hsla::from(rgb(value));
    // The code editor sits on a card, so it takes the card's colors.
    let editor = &mut std::sync::Arc::make_mut(&mut kit.highlight_theme).style;
    editor.editor_background = Some(color(theme.surface));
    editor.editor_foreground = Some(color(theme.text));
    editor.editor_gutter_background = Some(color(theme.surface));
    editor.editor_active_line = Some(color(theme.raised));
    editor.editor_line_number = Some(color(theme.muted));
    editor.editor_active_line_number = Some(color(theme.secondary));
    let colors = &mut kit.colors;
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
    colors.primary = color(theme.accent);
    colors.primary_hover = color(theme.accent);
    colors.primary_active = color(theme.accent);
    colors.primary_foreground = color(theme.accent_contrast);
    colors.table_head = color(theme.panel);
    colors.table_head_foreground = color(theme.heading);
    // Checkboxes and primary buttons paint from the tokens.
    kit.tokens.primary = color(theme.accent).into();
    kit.tokens.primary_hover = color(theme.accent).into();
    kit.tokens.primary_active = color(theme.accent).into();
    // Markdown takes its defaults from the colors above.
    KitTheme::sync_base(cx);
}

/// ⌘= and ⌘-: change the terminal font size and keep it, as RaKit does.
pub fn step_font_size(delta: i16, cx: &mut App) {
    let settings = &mut cx.global_mut::<Prefs>().settings;
    let size = settings
        .font_size
        .saturating_add_signed(delta)
        .clamp(10, 24);
    if size == settings.font_size {
        return;
    }
    settings.font_size = size;
    cx.refresh_windows();
    remember("/terminal/fontSize", size.into(), cx);
}

pub fn toggle_sticky_headers(cx: &mut App) {
    let settings = &mut cx.global_mut::<Prefs>().settings;
    settings.sticky_headers = !settings.sticky_headers;
    let sticky = settings.sticky_headers;
    cx.refresh_windows();
    remember("/terminal/stickyHeaders", sticky.into(), cx);
}

/// Write one preference changed outside Settings. The caller has already applied
/// it, and a read-only profile keeps it for this run only.
pub fn remember(pointer: &'static str, value: serde_json::Value, _: &mut App) {
    let written = crate::settings_writer::submit(Some(pointer), move || {
        let Ok(data) = DataDir::from_env() else {
            return;
        };
        if !data.is_writable() {
            return;
        }
        if let Err(error) = rakit_core::settings::update(&data, pointer, value) {
            eprintln!("{error}");
        }
    });
    if written.is_none() {
        eprintln!("Settings are already being saved.");
    }
}

/// Settings panel writes asked for so far; only the newest one reloads `Prefs`.
#[derive(Default)]
struct Writes(u64);

impl Global for Writes {}

/// Run one settings write on the writer thread. `done` gets its result, and
/// what is on disk when no newer write is waiting to replace it.
pub fn write_settings(
    data: DataDir,
    write: impl FnOnce(&DataDir) -> Result<Settings, &'static str> + Send + 'static,
    cx: &mut App,
    done: impl FnOnce(Result<(), &'static str>, Option<Settings>, &mut App) + 'static,
) {
    let writes = cx.default_global::<Writes>();
    writes.0 += 1;
    let ticket = writes.0;
    let written = crate::settings_writer::submit(None, move || match write(&data) {
        Ok(settings) => (Ok(()), settings),
        Err(error) => (Err(error), Settings::load(&data)),
    });
    let Some(written) = written else {
        done(Err("Settings are already being saved."), None, cx);
        return;
    };
    cx.spawn(async move |cx| {
        if let Ok((result, settings)) = written.recv().await {
            cx.update(|cx| {
                let latest = cx.global::<Writes>().0 == ticket;
                done(result, latest.then_some(settings), cx);
            });
        }
    })
    .detach();
}
