//! RaKit's Settings dialog. Changes apply at once and are saved in isolated profiles.

use crate::{
    icons::{icon, icon_button},
    prefs::Prefs,
};
use gpui::{prelude::*, *};
use gpui_kit::component::{
    input::{Escape, Input, InputEvent, InputState},
    slider::{Slider, SliderEvent, SliderState},
};
use rakit_core::{
    DataDir,
    settings::{self, FONTS},
    theme::{self, Theme},
};
use serde_json::{Value, json};

/// RaKit's settings that exist here, searched here and in the palette.
pub const SETTINGS: [(&str, &str, &[&str]); 5] = [
    (
        "General",
        "Appearance",
        &[
            "Appearance mode",
            "Color theme",
            "Accent color",
            "Window opacity",
            "Window Blur Radius",
        ],
    ),
    (
        "Terminal",
        "Appearance",
        &[
            "Input type",
            "Terminal tab layout",
            "Terminal Background",
            "Terminal font",
            "Font weight",
            "Font size",
            "Line height",
            "Thin strokes",
            "Show ligatures in terminal",
            "Cursor type",
            "Blinking cursor",
            "Show sticky command headers",
            "Scrollback",
        ],
    ),
    ("Terminal", "Input", &["Option as Meta"]),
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
        "Terminal",
        "Notifications",
        &[
            "Codex notifications",
            "Long command notifications",
            "Minimum command duration",
        ],
    ),
];

pub enum Event {
    Changed,
    Close,
}

/// A setting's value, its options, and its pointer.
type Found = (Value, Vec<(Value, String)>, &'static str);

pub struct SettingsPanel {
    data: Option<DataDir>,
    error: Option<&'static str>,
    /// Whether Codex already has the relay; unknown until checked.
    codex: Option<bool>,
    focus: FocusHandle,
    destination: &'static str,
    tab: &'static str,
    search: Entity<InputState>,
    opacity: Entity<SliderState>,
    /// The open select and where it was opened.
    open: Option<(&'static str, Point<Pixels>)>,
    _events: [Subscription; 2],
}

impl EventEmitter<Event> for SettingsPanel {}

/// A setting with its current value and the values the arrows step through.
struct Choice {
    pointer: &'static str,
    value: Value,
    options: Vec<(Value, String)>,
}

fn options<const N: usize>(values: [(Value, &str); N]) -> Vec<(Value, String)> {
    values
        .into_iter()
        .map(|(value, name)| (value, name.to_owned()))
        .collect()
}

fn switch(pointer: &'static str, value: bool) -> Choice {
    Choice {
        pointer,
        value: value.into(),
        options: options([(json!(false), "Off"), (json!(true), "On")]),
    }
}

fn numbers(pointer: &'static str, value: u64, steps: impl IntoIterator<Item = u64>) -> Choice {
    Choice {
        pointer,
        value: value.into(),
        options: steps
            .into_iter()
            .map(|step| (step.into(), step.to_string()))
            .collect(),
    }
}

fn choices(cx: &App) -> Vec<Choice> {
    let prefs = Prefs::get(cx);
    let s = &prefs.settings;
    let presets = |dark: bool| {
        let custom = if dark {
            &s.custom_dark
        } else {
            &s.custom_light
        };
        let custom = custom.as_ref().map(|theme| {
            let name = theme.get("name").and_then(Value::as_str);
            ("custom".to_owned(), name.unwrap_or("Custom").to_owned())
        });
        theme::presets(dark)
            .into_iter()
            .chain(custom)
            .map(|(id, name)| (Value::from(id), name))
            .collect::<Vec<_>>()
    };
    let mut list = vec![
        Choice {
            pointer: "/general/theme",
            value: s.theme.clone().into(),
            options: options([
                (json!("system"), "System"),
                (json!("dark"), "Dark"),
                (json!("light"), "Light"),
            ]),
        },
        Choice {
            pointer: "/general/appearance/dark",
            value: s.appearance_dark.clone().into(),
            options: presets(true),
        },
        Choice {
            pointer: "/general/appearance/light",
            value: s.appearance_light.clone().into(),
            options: presets(false),
        },
        Choice {
            pointer: "/general/accentColor",
            value: s.accent.clone().into(),
            options: ["orange", "blue", "purple", "pink", "green", "teal"]
                .iter()
                .map(|name| (json!(name), (*name).to_owned()))
                .collect(),
        },
        numbers(
            "/general/windowOpacity",
            s.window_opacity,
            (70..=100).step_by(5),
        ),
        switch("/general/windowBlurRadius", s.window_blur),
        Choice {
            pointer: "/terminal/fontFamily",
            value: s.font_family.clone().into(),
            options: FONTS
                .iter()
                .map(|name| (json!(name), (*name).to_owned()))
                .collect(),
        },
        numbers("/terminal/fontSize", u64::from(s.font_size), 10..=24),
        Choice {
            pointer: "/terminal/fontWeight",
            value: u64::from(s.font_weight).into(),
            options: options([
                (json!(400), "Normal"),
                (json!(500), "Medium"),
                (json!(700), "Bold"),
            ]),
        },
        Choice {
            pointer: "/terminal/lineHeight",
            value: json!((f64::from(s.line_height) * 10.).round() / 10.),
            options: (10..=20)
                .map(|tenth| {
                    let height = f64::from(tenth) / 10.;
                    (json!(height), format!("{height:.1}"))
                })
                .collect(),
        },
        Choice {
            pointer: "/terminal/thinStrokes",
            value: s.thin_strokes.clone().into(),
            options: options([
                (json!("off"), "Off"),
                (json!("highDpi"), "High-DPI"),
                (json!("always"), "Always"),
            ]),
        },
        switch("/terminal/notifications/codex", s.notify_codex),
        switch("/terminal/fontLigatures", s.ligatures),
        Choice {
            pointer: "/terminal/cursorStyle",
            value: json!(match s.cursor {
                settings::Cursor::Bar => "bar",
                settings::Cursor::Block => "block",
                settings::Cursor::Underline => "underline",
            }),
            options: options([
                (json!("block"), "Block"),
                (json!("bar"), "Bar"),
                (json!("underline"), "Underline"),
            ]),
        },
        switch("/terminal/cursorBlink", s.cursor_blink),
        numbers(
            "/terminal/scrollback",
            s.scrollback as u64,
            [1_000, 5_000, 10_000, 20_000],
        ),
        Choice {
            pointer: "/terminal/inputType",
            value: json!(if s.shell_input { "shell" } else { "rakit" }),
            options: options([(json!("rakit"), "RaKit"), (json!("shell"), "Shell (PS1)")]),
        },
        Choice {
            pointer: "/terminal/tabLayout",
            value: json!(if s.vertical_tabs {
                "vertical"
            } else {
                "horizontal"
            }),
            options: options([
                (json!("horizontal"), "Horizontal"),
                (json!("vertical"), "Vertical"),
            ]),
        },
        Choice {
            pointer: "/terminal/optionAsMeta",
            value: json!(if s.option_as_meta { "both" } else { "none" }),
            options: options([(json!("none"), "Off"), (json!("both"), "On")]),
        },
        switch("/terminal/stickyHeaders", s.sticky_headers),
        switch(
            "/terminal/notifications/longCommands",
            s.notify_long_commands,
        ),
        numbers(
            "/terminal/notifications/longCommandSeconds",
            s.long_command_seconds,
            [5, 10, 30, 60, 300],
        ),
    ];
    list.extend([
        switch(
            "/terminal/quake/enabled",
            s.quake_enabled
                .unwrap_or_else(|| DataDir::from_env().is_ok_and(|data| !data.is_isolated())),
        ),
        Choice {
            pointer: "/terminal/quake/shortcut",
            value: s.quake_shortcut.clone().into(),
            options: [
                "Super+Shift+X",
                "Ctrl+Alt+Backquote",
                "Ctrl+Super+Backquote",
                "Ctrl+Alt+F12",
            ]
            .iter()
            .map(|name| (json!(name), (*name).to_owned()))
            .collect(),
        },
        numbers(
            "/terminal/quake/widthPercent",
            s.quake_width,
            (40..=100).step_by(10),
        ),
        numbers(
            "/terminal/quake/heightPercent",
            s.quake_height,
            (40..=100).step_by(10),
        ),
        Choice {
            pointer: "/terminal/quake/animation",
            value: json!(if s.quake_animate { "slide" } else { "off" }),
            options: options([(json!("off"), "Off"), (json!("slide"), "Slide")]),
        },
    ]);
    list.extend([
        Choice {
            pointer: "/terminal/backgroundAnimation",
            value: s.background.clone().into(),
            options: crate::background::choices()
                .into_iter()
                .map(|(key, name)| (Value::from(key), name))
                .collect(),
        },
        numbers(
            "/terminal/backgroundOpacity",
            s.background_opacity,
            [0, 5, 9, 15, 25, 45, 70, 100],
        ),
    ]);
    // Blur is stored as a radius; the switch writes a representative one.
    if let Some(blur) = list
        .iter_mut()
        .find(|c| c.pointer == "/general/windowBlurRadius")
    {
        blur.value = json!(if s.window_blur { 20 } else { 0 });
        blur.options = options([(json!(0), "Off"), (json!(20), "On")]);
    }
    list
}

impl SettingsPanel {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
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
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search settings"));
        let current = Prefs::get(cx).settings.window_opacity as f32;
        let opacity = cx.new(|_| {
            SliderState::new()
                .min(70.)
                .max(100.)
                .step(1.)
                .default_value(current)
        });
        let events = [
            cx.subscribe(&search, |_, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            }),
            cx.subscribe(&opacity, |this, _, event: &SliderEvent, cx| {
                if let SliderEvent::Release(value) = event {
                    this.set("/general/windowOpacity", (value.start() as u64).into(), cx);
                }
            }),
        ];
        Self {
            data: DataDir::from_env().ok(),
            error: None,
            codex: None,
            focus,
            destination: "General",
            tab: "Appearance",
            search,
            opacity,
            open: None,
            _events: events,
        }
    }

    /// Go to one destination and tab, as the palette does.
    pub fn show(&mut self, destination: &str, tab: &str, cx: &mut Context<Self>) {
        if let Some((destination, tab, _)) = SETTINGS
            .iter()
            .find(|(known, name, _)| *known == destination && *name == tab)
        {
            (self.destination, self.tab) = (destination, tab);
            cx.notify();
        }
    }

    fn setup_codex(&mut self, cx: &mut Context<Self>) {
        if self.codex == Some(true) {
            return;
        }
        // docs/data.md: a development profile never edits the user's Codex setup.
        if self.data.as_ref().is_none_or(DataDir::is_isolated) {
            self.error = Some("Codex setup is disabled in development profiles.");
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
                        this.error = Some("Unable to update the Codex configuration.");
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn import_theme(&mut self, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Import theme".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(mut paths))) = picked.await else {
                return;
            };
            let Some(path) = paths.pop() else {
                return;
            };
            let read = cx
                .background_spawn(async move {
                    // A FIFO or a large file is refused before reading.
                    let small = std::fs::metadata(&path)
                        .is_ok_and(|file| file.is_file() && file.len() <= 8192);
                    let text = small.then(|| std::fs::read_to_string(path).ok()).flatten();
                    theme::parse_file(&text.ok_or("Unable to read theme file.")?)
                })
                .await;
            let _ = this.update(cx, |this, cx| match read {
                Ok((value, dark)) => {
                    let (custom, selected) = if dark {
                        ("/general/appearance/customDark", "/general/appearance/dark")
                    } else {
                        (
                            "/general/appearance/customLight",
                            "/general/appearance/light",
                        )
                    };
                    this.set(custom, value, cx);
                    if this.error.is_none() {
                        this.set(selected, "custom".into(), cx);
                    }
                }
                Err(error) => {
                    this.error = Some(error);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn export_theme(&mut self, cx: &mut Context<Self>) {
        let prefs = Prefs::get(cx);
        let value = theme::export(&prefs.settings, prefs.theme.dark);
        let home = std::env::var_os("HOME").map_or_else(|| "/".into(), std::path::PathBuf::from);
        let picked = cx.prompt_for_new_path(&home, Some("rakit-theme.json"));
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(path))) = picked.await else {
                return;
            };
            let written = cx
                .background_spawn(async move {
                    let text = serde_json::to_string_pretty(&value).ok()?;
                    std::fs::write(path, text).ok()
                })
                .await;
            if written.is_none() {
                let _ = this.update(cx, |this, cx| {
                    this.error = Some("Unable to export the theme.");
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn pick_photo(&mut self, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Use as background".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(mut paths))) = picked.await else {
                return;
            };
            let Some(path) = paths.pop() else {
                return;
            };
            let imported = cx
                .background_spawn(async move { crate::background::import(path) })
                .await;
            let _ = this.update(cx, |this, cx| match imported {
                Ok(id) => {
                    this.set("/terminal/backgroundImageId", id.into(), cx);
                    this.set("/terminal/backgroundAnimation", "custom".into(), cx);
                }
                Err(error) => {
                    this.error = Some(error);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn set(&mut self, pointer: &'static str, value: Value, cx: &mut Context<Self>) {
        let Some(data) = &self.data else {
            return;
        };
        if !data.is_isolated() {
            self.error = Some("The RaKit profile is read-only until the port is validated.");
            cx.notify();
            return;
        }
        // shortcut: one small file written on the main thread on each click; move it
        // to the store thread if settings grow continuous controls.
        match settings::update(data, pointer, value) {
            Ok(updated) => {
                self.error = None;
                cx.global_mut::<Prefs>().settings = updated;
                cx.emit(Event::Changed);
            }
            Err(error) => self.error = Some(error),
        }
        cx.notify();
    }
}

impl SettingsPanel {
    fn choice(choices: &[Choice], pointer: &str) -> Option<Found> {
        choices
            .iter()
            .find(|choice| choice.pointer == pointer)
            .map(|choice| (choice.value.clone(), choice.options.clone(), choice.pointer))
    }

    fn row(
        theme: Theme,
        label: &'static str,
        note: &'static str,
        control: AnyElement,
    ) -> AnyElement {
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(20.))
            .px(px(12.))
            .py(px(8.))
            .border_t_1()
            .border_color(rgb(theme.line))
            .child(
                div()
                    .min_w_0()
                    .child(div().font_weight(FontWeight::MEDIUM).child(label))
                    .when(!note.is_empty(), |text| {
                        text.child(
                            div()
                                .mt(px(3.))
                                .text_size(px(11.))
                                .text_color(rgb(theme.muted))
                                .child(note),
                        )
                    }),
            )
            .child(control)
            .into_any_element()
    }

    fn section(
        theme: Theme,
        glyph: &'static str,
        title: &'static str,
        rows: Vec<AnyElement>,
    ) -> Div {
        let tint = rgba((theme.accent << 8) | 0x14);
        div()
            .flex_none()
            .overflow_hidden()
            .rounded(px(6.))
            .border_1()
            .border_color(rgb(theme.control_border))
            .bg(rgb(theme.control))
            .child(
                div().bg(tint).child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(7.))
                        .px(px(12.))
                        .py(px(8.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(theme.heading))
                        .child(icon(glyph, 15., theme.accent))
                        .child(title),
                ),
            )
            .children(rows)
    }

    /// A box showing the current option; clicking lists the others.
    fn select(
        &self,
        choices: &[Choice],
        pointer: &str,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some((value, options, pointer)) = Self::choice(choices, pointer) else {
            return div().into_any_element();
        };
        let name = options
            .iter()
            .find(|(option, _)| *option == value)
            .map_or_else(|| value.to_string(), |(_, name)| name.clone());
        div()
            .id(pointer)
            .flex_none()
            .w(px(166.))
            .h(px(30.))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(6.))
            .px(px(7.))
            .rounded(px(4.))
            .border_1()
            .border_color(rgb(theme.control_border))
            .bg(rgb(theme.panel))
            .cursor_pointer()
            .child(div().min_w_0().truncate().child(name))
            .child(icon("chevron-down", 12., theme.muted))
            .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                this.open = Some((pointer, event.position()));
                cx.notify();
            }))
            .into_any_element()
    }

    fn options_menu(
        &self,
        choices: &[Choice],
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (pointer, position) = self.open?;
        let (value, options, pointer) = Self::choice(choices, pointer)?;
        let rows = options
            .into_iter()
            .enumerate()
            .map(|(index, (option, name))| {
                let chosen = option == value;
                div()
                    .id(("option", index))
                    .flex_none()
                    .px(px(8.))
                    .py(px(5.))
                    .rounded(px(4.))
                    .cursor_pointer()
                    .when(chosen, |row| row.bg(rgb(theme.accent_soft)))
                    .hover(move |row| row.bg(rgb(theme.raised)))
                    .child(name)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.open = None;
                        this.set(pointer, option.clone(), cx);
                    }))
            });
        let menu = div()
            .id("options")
            .occlude()
            .flex()
            .flex_col()
            .w(px(200.))
            .max_h(px(280.))
            .overflow_y_scroll()
            .p(px(5.))
            .rounded(px(7.))
            .border_1()
            .border_color(rgb(theme.control_border))
            .bg(rgb(theme.panel))
            .shadow_lg()
            .text_size(px(12.))
            .text_color(rgb(theme.text))
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.open = None;
                cx.notify();
            }))
            .children(rows);
        Some(
            deferred(
                anchored()
                    .position(position)
                    .snap_to_window_with_margin(px(8.))
                    .child(menu),
            )
            .with_priority(2)
            .into_any_element(),
        )
    }

    /// Step through a numeric setting.
    fn stepper(
        &self,
        choices: &[Choice],
        pointer: &str,
        unit: &'static str,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some((value, options, pointer)) = Self::choice(choices, pointer) else {
            return div().into_any_element();
        };
        let at = options.iter().position(|(option, _)| *option == value);
        let name = at.map_or_else(|| value.to_string(), |at| options[at].1.clone());
        let side =
            |id: &'static str, label: &'static str, next: Option<Value>, cx: &mut Context<Self>| {
                div()
                    .id((
                        id,
                        pointer.len() * 31 + pointer.bytes().map(usize::from).sum::<usize>(),
                    ))
                    .w(px(22.))
                    .h_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(rgb(theme.secondary))
                    .when(next.is_none(), |button| button.opacity(0.4))
                    .when_some(next, |button, next| {
                        button
                            .cursor_pointer()
                            .hover(move |button| button.bg(rgb(theme.raised)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.set(pointer, next.clone(), cx)
                            }))
                    })
                    .child(label)
            };
        let step = |offset: isize| {
            at.and_then(|at| at.checked_add_signed(offset))
                .and_then(|at| options.get(at))
                .map(|(value, _)| value.clone())
        };
        let down = side("down", "−", step(-1), cx);
        let up = side("up", "+", step(1), cx);
        div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(6.))
            .child(
                div()
                    .h(px(30.))
                    .flex()
                    .items_center()
                    .overflow_hidden()
                    .rounded(px(4.))
                    .border_1()
                    .border_color(rgb(theme.control_border))
                    .bg(rgb(theme.panel))
                    .child(down)
                    .child(div().w(px(56.)).flex().justify_center().child(name))
                    .child(up),
            )
            .child(
                div()
                    .text_size(px(11.))
                    .text_color(rgb(theme.muted))
                    .child(unit),
            )
            .into_any_element()
    }

    fn check(
        &self,
        choices: &[Choice],
        pointer: &str,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some((value, options, pointer)) = Self::choice(choices, pointer) else {
            return div().into_any_element();
        };
        // Both switches and the "Off/On" choices list off first.
        let on = options.first().is_some_and(|(off, _)| *off != value);
        let next = options
            .get(usize::from(!on))
            .map(|(value, _)| value.clone());
        div()
            .id(pointer)
            .flex_none()
            .size(px(15.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(3.))
            .border_1()
            .border_color(rgb(if on {
                theme.accent
            } else {
                theme.control_border
            }))
            .bg(rgb(if on { theme.accent } else { theme.panel }))
            .cursor_pointer()
            .children(on.then(|| icon("check", 12., theme.accent_contrast)))
            .on_click(cx.listener(move |this, _, _, cx| {
                if let Some(next) = next.clone() {
                    this.set(pointer, next, cx);
                }
            }))
            .into_any_element()
    }

    fn swatches(&self, choices: &[Choice], theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        let current = Self::choice(choices, "/general/accentColor").map(|(value, ..)| value);
        let colors: [(&'static str, u32, u32); 6] = [
            ("blue", 0x79a9ff, 0x315caa),
            ("purple", 0xbd96ff, 0x7546ac),
            ("pink", 0xff8cbd, 0xa83970),
            ("orange", 0xffb066, 0x9b4f16),
            ("green", 0x78d99a, 0x456d30),
            ("teal", 0x59d6cb, 0x21736d),
        ];
        div()
            .flex()
            .gap(px(8.))
            .children(colors.into_iter().map(|(name, dark, light)| {
                let chosen = current.as_ref().and_then(Value::as_str) == Some(name);
                div()
                    .id(name)
                    .size(px(24.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .border_2()
                    .border_color(rgba(if chosen { (theme.text << 8) | 0xff } else { 0 }))
                    .cursor_pointer()
                    .child(
                        div()
                            .size(px(18.))
                            .rounded_full()
                            .border_1()
                            .border_color(rgb(theme.control_border))
                            .bg(rgb(if theme.dark { dark } else { light })),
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
        pointer: &str,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some((value, options, pointer)) = Self::choice(choices, pointer) else {
            return div().into_any_element();
        };
        div()
            .flex()
            .gap(px(14.))
            .children(
                options
                    .into_iter()
                    .enumerate()
                    .map(|(index, (option, name))| {
                        let chosen = option == value;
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
                            .child(name)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.set(pointer, option.clone(), cx)
                            }))
                    }),
            )
            .into_any_element()
    }

    fn link(id: &'static str, label: &'static str, theme: Theme) -> Stateful<Div> {
        div()
            .id(id)
            .flex_none()
            .h(px(28.))
            .flex()
            .items_center()
            .px(px(10.))
            .rounded(px(4.))
            .border_1()
            .border_color(rgb(theme.control_border))
            .bg(rgb(theme.panel))
            .cursor_pointer()
            .hover(move |button| button.bg(rgb(theme.raised)))
            .child(label)
    }

    /// The sections of the selected tab.
    fn page(&self, choices: &[Choice], theme: Theme, cx: &mut Context<Self>) -> Vec<Div> {
        let row = |label, note, control| Self::row(theme, label, note, control);
        match (self.destination, self.tab) {
            ("General", _) => {
                let palette = if theme.dark {
                    "/general/appearance/dark"
                } else {
                    "/general/appearance/light"
                };
                let preset = Self::choice(choices, palette).map(|(value, ..)| value);
                let accent = preset
                    .as_ref()
                    .and_then(Value::as_str)
                    .is_some_and(|id| id.starts_with("rakit-"));
                let mut rows = vec![
                    row(
                        "Appearance mode",
                        "",
                        self.select(choices, "/general/theme", theme, cx),
                    ),
                    row("Color theme", "", self.select(choices, palette, theme, cx)),
                ];
                if accent {
                    rows.push(row("Accent color", "", self.swatches(choices, theme, cx)));
                }
                let opacity = Self::choice(choices, "/general/windowOpacity")
                    .map(|(value, ..)| format!("{value}%"))
                    .unwrap_or_default();
                rows.push(row(
                    "Window opacity",
                    "",
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .w(px(166.))
                        .child(
                            div().flex_1().child(
                                Slider::new(&self.opacity)
                                    .bg(rgb(theme.accent))
                                    .text_color(rgb(theme.panel)),
                            ),
                        )
                        .child(
                            div()
                                .text_size(px(11.))
                                .text_color(rgb(theme.muted))
                                .child(opacity),
                        )
                        .into_any_element(),
                ));
                rows.push(row(
                    "Window blur",
                    "",
                    self.check(choices, "/general/windowBlurRadius", theme, cx),
                ));
                rows.push(row(
                    "Theme file",
                    "",
                    div()
                        .flex()
                        .gap(px(6.))
                        .child(
                            Self::link("theme-import", "Import…", theme)
                                .on_click(cx.listener(|this, _, _, cx| this.import_theme(cx))),
                        )
                        .child(
                            Self::link("theme-export", "Export…", theme)
                                .on_click(cx.listener(|this, _, _, cx| this.export_theme(cx))),
                        )
                        .into_any_element(),
                ));
                vec![Self::section(theme, "color-mode", "Appearance", rows)]
            }
            (_, "Appearance") => {
                let appearance = vec![
                    row(
                        "Terminal tab layout",
                        "",
                        self.select(choices, "/terminal/tabLayout", theme, cx),
                    ),
                    row(
                        "Terminal Background",
                        "",
                        self.select(choices, "/terminal/backgroundAnimation", theme, cx),
                    ),
                    row(
                        "Background opacity",
                        "",
                        self.stepper(choices, "/terminal/backgroundOpacity", "%", theme, cx),
                    ),
                    row(
                        "Background image",
                        "",
                        Self::link("background-photo", "Choose…", theme)
                            .on_click(cx.listener(|this, _, _, cx| this.pick_photo(cx)))
                            .into_any_element(),
                    ),
                    row(
                        "Show sticky command headers",
                        "",
                        self.check(choices, "/terminal/stickyHeaders", theme, cx),
                    ),
                    row(
                        "Scrollback",
                        "Reducing this discards older lines.",
                        self.stepper(choices, "/terminal/scrollback", "lines", theme, cx),
                    ),
                ];
                let typography = vec![
                    row(
                        "Terminal font",
                        "Fira Code and JetBrains Mono must be installed on this Mac.",
                        self.select(choices, "/terminal/fontFamily", theme, cx),
                    ),
                    row(
                        "Font weight",
                        "",
                        self.select(choices, "/terminal/fontWeight", theme, cx),
                    ),
                    row(
                        "Font size",
                        "",
                        self.stepper(choices, "/terminal/fontSize", "px", theme, cx),
                    ),
                    row(
                        "Line height",
                        "",
                        self.stepper(choices, "/terminal/lineHeight", "×", theme, cx),
                    ),
                    row(
                        "Thin strokes",
                        "Uses a lighter font weight when available.",
                        self.select(choices, "/terminal/thinStrokes", theme, cx),
                    ),
                    row(
                        "Show ligatures in terminal",
                        "Requires a font with ligatures.",
                        self.check(choices, "/terminal/fontLigatures", theme, cx),
                    ),
                ];
                let cursor = vec![
                    row(
                        "Cursor type",
                        "",
                        self.radios(choices, "/terminal/cursorStyle", theme, cx),
                    ),
                    row(
                        "Blinking cursor",
                        "",
                        self.check(choices, "/terminal/cursorBlink", theme, cx),
                    ),
                ];
                let input = vec![row(
                    "Input type",
                    "Applies to new terminal tabs.",
                    self.select(choices, "/terminal/inputType", theme, cx),
                )];
                vec![
                    Self::section(theme, "color-mode", "Appearance", appearance),
                    Self::section(theme, "hierarchy", "Typography", typography),
                    Self::section(theme, "cursor", "Cursor", cursor),
                    Self::section(theme, "pencil", "Input", input),
                ]
            }
            (_, "Input") => vec![Self::section(
                theme,
                "pencil",
                "Editing",
                vec![row(
                    "Option as Meta",
                    "Option keys send Meta shortcuts.",
                    self.select(choices, "/terminal/optionAsMeta", theme, cx),
                )],
            )],
            (_, "Quake") => vec![Self::section(
                theme,
                "dock",
                "Quake",
                vec![
                    row(
                        "Quake mode",
                        "",
                        self.check(choices, "/terminal/quake/enabled", theme, cx),
                    ),
                    row(
                        "Global hotkey",
                        "",
                        self.select(choices, "/terminal/quake/shortcut", theme, cx),
                    ),
                    row(
                        "Quake animation",
                        "",
                        self.select(choices, "/terminal/quake/animation", theme, cx),
                    ),
                    row(
                        "Quake width",
                        "",
                        self.stepper(choices, "/terminal/quake/widthPercent", "%", theme, cx),
                    ),
                    row(
                        "Quake height",
                        "",
                        self.stepper(choices, "/terminal/quake/heightPercent", "%", theme, cx),
                    ),
                ],
            )],
            _ => {
                let setup = match self.codex {
                    None => "Checking…",
                    Some(true) => "Configured",
                    Some(false) => "Set up locally",
                };
                vec![Self::section(
                    theme,
                    "bell",
                    "Notifications",
                    vec![
                        row(
                            "Codex notifications",
                            if self.codex == Some(true) {
                                "Restart Codex. Trust the approval hook in /hooks."
                            } else {
                                ""
                            },
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .child(
                                    Self::link("codex-setup", setup, theme).on_click(
                                        cx.listener(|this, _, _, cx| this.setup_codex(cx)),
                                    ),
                                )
                                .child(self.check(
                                    choices,
                                    "/terminal/notifications/codex",
                                    theme,
                                    cx,
                                ))
                                .into_any_element(),
                        ),
                        row(
                            "Long command notifications",
                            "",
                            self.check(choices, "/terminal/notifications/longCommands", theme, cx),
                        ),
                        row(
                            "Minimum command duration",
                            "",
                            self.stepper(
                                choices,
                                "/terminal/notifications/longCommandSeconds",
                                "seconds",
                                theme,
                                cx,
                            ),
                        ),
                    ],
                )]
            }
        }
    }

    /// Settings whose name matches, linking to their tab.
    fn results(&self, query: &str, theme: Theme, cx: &mut Context<Self>) -> Vec<Div> {
        let terms: Vec<_> = query.split_whitespace().collect();
        let mut at = 0usize;
        SETTINGS
            .iter()
            .filter_map(|&(destination, tab, labels)| {
                let category = format!("{destination} › {tab}");
                let lower = category.to_lowercase();
                let rows: Vec<_> = labels
                    .iter()
                    .filter(|label| {
                        let name = label.to_lowercase();
                        terms
                            .iter()
                            .all(|term| lower.contains(term) || name.contains(term))
                    })
                    .map(|&label| {
                        at += 1;
                        div()
                            .id(("setting-result", at))
                            .flex()
                            .items_center()
                            .justify_between()
                            .min_h(px(29.))
                            .px(px(12.))
                            .border_t_1()
                            .border_color(rgb(theme.line))
                            .cursor_pointer()
                            .hover(move |row| row.bg(rgb(theme.raised)))
                            .child(label)
                            .child(icon("chevron-right", 13., theme.muted))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.search
                                    .update(cx, |search, cx| search.set_value("", window, cx));
                                this.show(destination, tab, cx);
                            }))
                            .into_any_element()
                    })
                    .collect();
                (!rows.is_empty()).then(|| {
                    div()
                        .flex_none()
                        .rounded(px(6.))
                        .border_1()
                        .border_color(rgb(theme.control_border))
                        .bg(rgb(theme.control))
                        .child(
                            div()
                                .px(px(12.))
                                .py(px(6.))
                                .text_size(px(11.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(category),
                        )
                        .children(rows)
                })
            })
            .collect()
    }
}

impl Render for SettingsPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Prefs::get(cx).theme;
        let viewport = window.viewport_size();
        let choices = choices(cx);
        let query = self.search.read(cx).value().trim().to_lowercase();
        let segment = |name: &'static str, cx: &mut Context<Self>| {
            let chosen = self.destination == name;
            div()
                .id(name)
                .p(px(8.))
                .rounded(px(4.))
                .cursor_pointer()
                .map(|item| {
                    if chosen {
                        item.bg(rgb(theme.accent_soft))
                            .text_color(rgb(theme.accent))
                    } else {
                        item.text_color(rgb(theme.secondary))
                            .hover(move |item| item.bg(rgb(theme.raised)))
                    }
                })
                .child(name)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.search
                        .update(cx, |search, cx| search.set_value("", window, cx));
                    this.show(name, "Appearance", cx);
                }))
        };
        let segments = [segment("General", cx), segment("Terminal", cx)];
        let tabs: Vec<_> = SETTINGS
            .iter()
            .filter(|(destination, ..)| *destination == self.destination)
            .map(|&(destination, tab, _)| {
                let chosen = self.tab == tab;
                div()
                    .id(tab)
                    .px(px(13.))
                    .py(px(8.))
                    .rounded_t(px(7.))
                    .border_1()
                    .border_b_0()
                    .cursor_pointer()
                    .map(|item| {
                        if chosen {
                            item.border_color(rgb(theme.line))
                                .bg(rgb(theme.panel))
                                .text_color(rgb(theme.accent))
                        } else {
                            item.border_color(rgba(0))
                                .text_color(rgb(theme.muted))
                                .hover(move |item| item.bg(rgb(theme.raised)))
                        }
                    })
                    .child(tab)
                    .on_click(cx.listener(move |this, _, _, cx| this.show(destination, tab, cx)))
            })
            .collect();
        let body = if query.is_empty() {
            self.page(&choices, theme, cx)
        } else {
            self.results(&query, theme, cx)
        };
        let empty = body.is_empty();
        let menu = self.options_menu(&choices, theme, cx);
        let dialog = div()
            .w(px(960.).min(viewport.width - px(48.)))
            .h(px(760.).min(viewport.height - px(96.)))
            .flex()
            .flex_col()
            .overflow_hidden()
            .rounded(px(10.))
            .border_1()
            .border_color(rgb(theme.control_border))
            .bg(rgb(theme.panel))
            .shadow_lg()
            .font_family(".SystemUIFont")
            .text_size(px(12.))
            .line_height(px(17.))
            .text_color(rgb(theme.text))
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                if this.open.is_none() {
                    cx.emit(Event::Close);
                }
            }))
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .p(px(12.))
                    .border_b_1()
                    .border_color(rgb(theme.line))
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(15.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(theme.heading))
                            .child("Settings"),
                    )
                    .child(
                        div()
                            .w(px(264.))
                            .h(px(30.))
                            .flex()
                            .items_center()
                            .pl(px(8.))
                            .rounded(px(4.))
                            .border_1()
                            .border_color(rgb(theme.control_border))
                            .child(icon("search", 13., theme.secondary))
                            .child(
                                div().flex_1().child(
                                    Input::new(&self.search)
                                        .appearance(false)
                                        .aria_label("Search settings"),
                                ),
                            ),
                    )
                    .child(
                        icon_button("settings-close", "x", "Close", theme)
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(Event::Close))),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .child(
                        div()
                            .flex_none()
                            .w(px(156.))
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .px(px(8.))
                            .py(px(12.))
                            .border_r_1()
                            .border_color(rgb(theme.line))
                            .children(segments)
                            .child(div().flex_1())
                            .child(
                                div()
                                    .px(px(9.))
                                    .text_size(px(11.))
                                    .text_color(rgb(theme.muted))
                                    .child(concat!("Version ", env!("CARGO_PKG_VERSION"))),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .when(query.is_empty(), |content| {
                                content.child(
                                    div()
                                        .flex_none()
                                        .flex()
                                        .gap(px(4.))
                                        .px(px(12.))
                                        .pt(px(7.))
                                        .border_b_1()
                                        .border_color(rgb(theme.line))
                                        .bg(rgb(theme.frame))
                                        .children(tabs),
                                )
                            })
                            .child(
                                div()
                                    .id("settings-scroll")
                                    .flex_1()
                                    .min_h_0()
                                    .overflow_y_scroll()
                                    .flex()
                                    .flex_col()
                                    .gap(px(16.))
                                    .px(px(12.))
                                    .pt(px(16.))
                                    .pb(px(20.))
                                    .children(body)
                                    .when(empty, |list| {
                                        list.child(
                                            div().text_color(rgb(theme.muted)).child("No results."),
                                        )
                                    })
                                    .children(self.error.map(|error| {
                                        div().text_color(rgb(theme.warning)).child(error)
                                    })),
                            ),
                    ),
            );
        div()
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .justify_center()
            .items_center()
            .bg(rgba(0x0000_0044))
            .track_focus(&self.focus)
            .capture_action(cx.listener(|_, _: &Escape, _, cx| {
                cx.stop_propagation();
                cx.emit(Event::Close);
            }))
            .on_key_down(cx.listener(|_, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    cx.emit(Event::Close);
                }
            }))
            .child(dialog)
            .children(menu)
    }
}
