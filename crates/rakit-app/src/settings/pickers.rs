//! The theme and Terminal Background drawers: a live preview with Apply and Cancel.

use super::{Event, SettingsPanel, button, field, heading};
use crate::motion::Motion;
use crate::prefs::ui_text;
use crate::ui::{self, primary_button};
use crate::{
    icons::{icon, icon_button},
    prefs::Prefs,
};
use gpui::{prelude::*, *};
use gpui_kit::component::{
    input::{InputEvent, InputState, MoveDown, MoveUp},
    slider::{Slider, SliderEvent, SliderState},
};
use rakit_core::i18n::t;
use rakit_core::{
    settings::Settings,
    theme::{self, Preset, Theme},
};
use serde_json::{Value, json};

enum Kind {
    Themes {
        dark: bool,
        presets: Vec<Preset>,
    },
    Background {
        opacity: Entity<SliderState>,
        _opacity: Subscription,
    },
}

/// The open drawer. The draft lives in `Prefs`, so the whole app previews it.
pub(super) struct Picker {
    /// The preferences to return to on Cancel.
    saved: Settings,
    query: Entity<InputState>,
    scroll: ScrollHandle,
    kind: Kind,
    _query: Subscription,
    custom: Option<CustomTheme>,
    crop: Option<CropDialog>,
}

struct CropDialog {
    photo: crate::background::Photo,
    controls: [(Entity<SliderState>, Subscription); 3],
    saving: bool,
}

struct CustomTheme {
    value: Value,
    fields: Vec<(String, String, Entity<InputState>, Subscription)>,
}

fn system_dark(window: &Window) -> bool {
    matches!(
        window.appearance(),
        WindowAppearance::Dark | WindowAppearance::VibrantDark
    )
}

fn resolve_dark(mode: &str, window: &Window) -> bool {
    match mode {
        "dark" => true,
        "light" => false,
        _ => system_dark(window),
    }
}

impl SettingsPanel {
    /// The name shown on the Color theme button.
    pub(super) fn theme_name(&self, dark: bool, cx: &App) -> String {
        let settings = &Prefs::get(cx).settings;
        let (id, custom) = if dark {
            (&settings.appearance_dark, &settings.custom_dark)
        } else {
            (&settings.appearance_light, &settings.custom_light)
        };
        if id == "custom" {
            let name = custom.as_ref().and_then(|theme| theme.get("name"));
            return name
                .and_then(Value::as_str)
                .unwrap_or(t("Custom"))
                .to_owned();
        }
        theme::presets(dark)
            .into_iter()
            .find(|(preset, _)| preset == id)
            .map_or_else(|| id.clone(), |(_, name)| name)
    }

    /// Open the drawer alone, as the Command Palette does.
    pub fn show_themes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.picker_only = true;
        self.open_themes(window, cx);
    }

    pub fn show_background(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.picker_only = true;
        self.open_background(window, cx);
    }

    fn drawer_query(
        placeholder: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Entity<InputState>, Subscription) {
        let query = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
        let events =
            cx.subscribe_in(
                &query,
                window,
                |this, _, event: &InputEvent, window, cx| match event {
                    InputEvent::Change => cx.notify(),
                    InputEvent::PressEnter { .. } => this.apply_picker(window, cx),
                    _ => {}
                },
            );
        (query, events)
    }

    pub(super) fn open_themes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (query, events) = Self::drawer_query(t("Search themes"), window, cx);
        let settings = Prefs::get(cx).settings.clone();
        let dark = resolve_dark(&settings.theme, window);
        query.focus_handle(cx).focus(window, cx);
        self.picker = Some(Picker {
            query,
            _query: events,
            scroll: ScrollHandle::new(),
            kind: Kind::Themes {
                dark,
                presets: theme::previews(&settings, dark),
            },
            saved: settings,
            custom: None,
            crop: None,
        });
        self.reveal_choice(cx);
        cx.notify();
    }

    pub(super) fn open_background(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (query, events) = Self::drawer_query(t("Search backgrounds"), window, cx);
        let settings = Prefs::get(cx).settings.clone();
        let value = settings.background_opacity as f32;
        let opacity = cx.new(|_| {
            SliderState::new()
                .min(0.)
                .max(100.)
                .step(1.)
                .default_value(value)
        });
        let slid = cx.subscribe(&opacity, |this, _, event: &SliderEvent, cx| {
            let (SliderEvent::Change(value) | SliderEvent::Release(value)) = event;
            cx.global_mut::<Prefs>().settings.background_opacity = value.start().round() as u64;
            this.preview(cx);
        });
        query.focus_handle(cx).focus(window, cx);
        self.picker = Some(Picker {
            query,
            _query: events,
            scroll: ScrollHandle::new(),
            kind: Kind::Background {
                opacity,
                _opacity: slid,
            },
            saved: settings,
            custom: None,
            crop: None,
        });
        self.reveal_choice(cx);
        cx.notify();
    }

    fn preview(&mut self, cx: &mut Context<Self>) {
        cx.emit(Event::Changed);
        cx.notify();
    }

    fn close_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.picker = None;
        if self.picker_only {
            cx.emit(Event::Close);
        } else {
            self.focus.focus(window, cx);
        }
        cx.notify();
    }

    /// Return the preferences to what they were before the drawer's preview.
    pub(super) fn drop_preview(&mut self, cx: &mut App) {
        if let Some(picker) = self.picker.take() {
            discard_preview_photo(&picker.saved, cx);
            cx.global_mut::<Prefs>().settings = picker.saved;
        }
    }

    pub(super) fn cancel_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.picker.as_mut().and_then(|p| p.crop.take()).is_some() {
            self.error = None;
            cx.notify();
            return;
        }
        if let Some(picker) = self.picker.take() {
            discard_preview_photo(&picker.saved, cx);
            cx.global_mut::<Prefs>().settings = picker.saved;
            self.error = None;
            self.preview(cx);
        }
        self.close_picker(window, cx);
    }

    fn apply_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.picker.as_ref().is_some_and(|p| p.crop.is_some()) {
            self.save_crop(cx);
            return;
        }
        if self
            .picker
            .as_ref()
            .is_some_and(|picker| picker.custom.is_some())
            && !self.preview_custom_theme(cx)
        {
            cx.notify();
            return;
        }
        let Some(picker) = &self.picker else {
            return;
        };
        let settings = &Prefs::get(cx).settings;
        let changes = match picker.kind {
            Kind::Themes { .. } => vec![
                ("/general/theme", Value::from(settings.theme.clone())),
                (
                    "/general/appearance",
                    json!({
                        "dark": settings.appearance_dark,
                        "light": settings.appearance_light,
                        "customDark": settings.custom_dark,
                        "customLight": settings.custom_light,
                    }),
                ),
            ],
            Kind::Background { .. } => {
                let mut changes = vec![
                    (
                        "/terminal/backgroundAnimation",
                        Value::from(settings.background.clone()),
                    ),
                    (
                        "/terminal/backgroundOpacity",
                        settings.background_opacity.into(),
                    ),
                ];
                if let Some(image) = &settings.background_image {
                    changes.push(("/terminal/backgroundImageId", image.clone().into()));
                }
                changes
            }
        };
        let previous = picker.saved.background_image.clone();
        let handle = window.window_handle();
        self.write(changes, cx, move |_, cx| {
            // One photo slot: the replaced file is no longer referenced.
            if let Some(previous) = previous
                && Prefs::get(cx).settings.background_image.as_ref() != Some(&previous)
            {
                crate::background::discard(previous, cx);
            }
            let panel = cx.entity();
            cx.defer(move |cx| {
                let _ = handle.update(cx, |_, window, cx| {
                    panel.update(cx, |this, cx| this.close_picker(window, cx));
                });
            });
        });
    }

    /// Choices left by the search, as ids in list order.
    fn filtered(&self, cx: &App) -> Vec<(String, String)> {
        let Some(picker) = &self.picker else {
            return Vec::new();
        };
        let query = picker.query.read(cx).value().trim().to_lowercase();
        let mut all: Vec<(String, String)> = match &picker.kind {
            Kind::Themes { presets, .. } => presets
                .iter()
                .map(|preset| (preset.id.clone(), preset.name.clone()))
                .collect(),
            Kind::Background { .. } => crate::background::choices()
                .into_iter()
                .map(|(key, name)| (key.into(), t(name).into()))
                .collect(),
        };
        // A to Z, with RaKit's own theme and the photo first, and Off last.
        all.sort_by_cached_key(|(id, name)| {
            let rank = match id.as_str() {
                "custom" => 0,
                "off" => 2,
                _ if name.starts_with("RaKit") => 0,
                _ => 1,
            };
            (rank, name.to_lowercase())
        });
        all.into_iter()
            .filter(|(_, name)| name.to_lowercase().contains(&query))
            .collect()
    }

    fn selected(&self, cx: &App) -> String {
        let settings = &Prefs::get(cx).settings;
        match self.picker.as_ref().map(|picker| &picker.kind) {
            Some(Kind::Themes { dark: true, .. }) => settings.appearance_dark.clone(),
            Some(Kind::Themes { .. }) => settings.appearance_light.clone(),
            _ => crate::background::resolve(&settings.background).into(),
        }
    }

    fn reveal_choice(&mut self, cx: &App) {
        let selected = self.selected(cx);
        let at = self.filtered(cx).iter().position(|(id, _)| *id == selected);
        if let (Some(picker), Some(at)) = (&self.picker, at) {
            picker.scroll.scroll_to_item(at);
        }
    }

    fn choose(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(picker) = &self.picker else {
            return;
        };
        let settings = &mut cx.global_mut::<Prefs>().settings;
        match picker.kind {
            Kind::Themes { dark: true, .. } => settings.appearance_dark = id,
            Kind::Themes { .. } => settings.appearance_light = id,
            Kind::Background { .. } => settings.background = id,
        }
        self.preview(cx);
    }

    fn step_choice(&mut self, forward: bool, cx: &mut Context<Self>) {
        if self
            .picker
            .as_ref()
            .is_some_and(|picker| picker.custom.is_some())
        {
            return;
        }
        cx.stop_propagation();
        let list = self.filtered(cx);
        if list.is_empty() {
            return;
        }
        let selected = self.selected(cx);
        let count = list.len();
        let next = match list.iter().position(|(id, _)| *id == selected) {
            Some(at) => (at + if forward { 1 } else { count - 1 }) % count,
            None if forward => 0,
            None => count - 1,
        };
        if let Some(picker) = &self.picker {
            picker.scroll.scroll_to_item(next);
        }
        self.choose(list[next].0.clone(), cx);
    }

    fn set_mode(&mut self, mode: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        let dark = resolve_dark(mode, window);
        cx.global_mut::<Prefs>().settings.theme = mode.into();
        let settings = Prefs::get(cx).settings.clone();
        if let Some(Picker {
            kind:
                Kind::Themes {
                    dark: current,
                    presets,
                },
            ..
        }) = &mut self.picker
        {
            *current = dark;
            *presets = theme::previews(&settings, dark);
        }
        self.reveal_choice(cx);
        self.preview(cx);
    }

    fn customize_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let settings = &Prefs::get(cx).settings;
        let dark = resolve_dark(&settings.theme, window);
        let mut value = theme::export(settings, dark);
        if self.selected(cx) != "custom"
            && let Some(name) = value["name"].as_str()
        {
            value["name"] = format!("{name} Custom")
                .chars()
                .take(60)
                .collect::<String>()
                .into();
        }
        let mut labels = vec![("/name".to_owned(), t("Name").to_owned())];
        if let Some(colors) = value["colors"].as_object() {
            labels.extend(
                colors
                    .keys()
                    .map(|key| (format!("/colors/{key}"), key.replace('-', " "))),
            );
        }
        labels.extend((0..16).map(|index| (format!("/ansi/{index}"), format!("ANSI {index}"))));
        let fields = labels
            .into_iter()
            .filter_map(|(path, label)| {
                let initial = value.pointer(&path)?.as_str()?.to_owned();
                let input = cx.new(|cx| InputState::new(window, cx).default_value(initial));
                let sub =
                    cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| {
                        match event {
                            InputEvent::Change => {
                                this.preview_custom_theme(cx);
                                cx.notify();
                            }
                            InputEvent::PressEnter { .. } => this.apply_picker(window, cx),
                            _ => {}
                        }
                    });
                Some((path, label, input, sub))
            })
            .collect::<Vec<_>>();
        if let Some((_, _, input, _)) = fields.first() {
            input.focus_handle(cx).focus(window, cx);
        }
        if let Some(picker) = &mut self.picker {
            picker.custom = Some(CustomTheme { value, fields });
        }
        self.preview_custom_theme(cx);
        cx.notify();
    }

    fn preview_custom_theme(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(custom) = self
            .picker
            .as_ref()
            .and_then(|picker| picker.custom.as_ref())
        else {
            return false;
        };
        let mut value = custom.value.clone();
        for (path, _, input, _) in &custom.fields {
            if let Some(entry) = value.pointer_mut(path) {
                *entry = input.read(cx).value().trim().into();
            }
        }
        let Ok((value, dark)) = theme::parse_file(&value.to_string()) else {
            self.error = Some("Enter a theme name and use #RRGGBB for each color.".into());
            return false;
        };
        let settings = &mut cx.global_mut::<Prefs>().settings;
        if dark {
            settings.custom_dark = Some(value);
            settings.appearance_dark = "custom".into();
        } else {
            settings.custom_light = Some(value);
            settings.appearance_light = "custom".into();
        }
        self.error = None;
        self.preview(cx);
        true
    }

    fn back_to_presets(&mut self, cx: &mut Context<Self>) {
        if !self.preview_custom_theme(cx) {
            cx.notify();
            return;
        }
        if let Some(Picker {
            custom,
            kind: Kind::Themes { dark, presets },
            ..
        }) = &mut self.picker
        {
            *custom = None;
            *presets = theme::previews(&Prefs::get(cx).settings, *dark);
        }
        self.reveal_choice(cx);
        cx.notify();
    }

    /// Put an imported theme in its mode's custom slot and select it.
    fn import_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(t("Import theme").into()),
        });
        cx.spawn_in(window, async move |this, cx| {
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
                    theme::parse_file(&text.ok_or(t("Unable to read theme file."))?)
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| match read {
                Ok((value, dark)) => {
                    // The drawer may have closed while the dialog was open.
                    if this.picker.is_none() {
                        return;
                    }
                    let settings = &mut cx.global_mut::<Prefs>().settings;
                    if dark {
                        settings.custom_dark = Some(value);
                        settings.appearance_dark = "custom".into();
                    } else {
                        settings.custom_light = Some(value);
                        settings.appearance_light = "custom".into();
                    }
                    let mode = if resolve_dark(&settings.theme, window) == dark {
                        None
                    } else {
                        Some(if dark { "dark" } else { "light" })
                    };
                    let current = if settings.theme == "system" {
                        "system"
                    } else if settings.theme == "dark" {
                        "dark"
                    } else {
                        "light"
                    };
                    this.set_mode(mode.unwrap_or(current), window, cx);
                }
                Err(error) => {
                    this.error = Some(error.into());
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn export_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let prefs = Prefs::get(cx);
        let value = theme::export(&prefs.settings, system_dark(window));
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
                    this.error = Some("Unable to export the theme.".into());
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn pick_photo(&mut self, cx: &mut Context<Self>) {
        let Some(query) = self.picker.as_ref().map(|p| p.query.entity_id()) else {
            return;
        };
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(t("Use as background").into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(mut paths))) = picked.await else {
                return;
            };
            let Some(path) = paths.pop() else {
                return;
            };
            let prepared = cx
                .background_spawn(async move { crate::background::prepare(path) })
                .await;
            let _ = this.update(cx, |this, cx| {
                let Some(picker) = this
                    .picker
                    .as_mut()
                    .filter(|p| p.query.entity_id() == query)
                else {
                    return;
                };
                match prepared {
                    Ok(photo) => {
                        let controls = [(10., 300., 100.), (0., 100., 50.), (0., 100., 50.)].map(
                            |(min, max, value)| {
                                let slider = cx.new(|_| {
                                    SliderState::new()
                                        .min(min)
                                        .max(max)
                                        .step(1.)
                                        .default_value(value)
                                });
                                let sub =
                                    cx.subscribe(&slider, |_, _, _: &SliderEvent, cx| cx.notify());
                                (slider, sub)
                            },
                        );
                        picker.crop = Some(CropDialog {
                            photo,
                            controls,
                            saving: false,
                        });
                        this.error = None;
                    }
                    Err(error) => this.error = Some(error.into()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn crop_rect(aspect: Option<f32>, dialog: &CropDialog, cx: &App) -> crate::background::Crop {
        dialog.photo.crop(
            aspect.unwrap_or(1.6),
            dialog
                .controls
                .each_ref()
                .map(|(slider, _)| slider.read(cx).value().start()),
        )
    }

    fn save_crop(&mut self, cx: &mut Context<Self>) {
        let Some(dialog) = self.picker.as_mut().and_then(|p| p.crop.as_mut()) else {
            return;
        };
        if dialog.saving {
            return;
        }
        let crop = Self::crop_rect(self.background_aspect, dialog, cx);
        let image = dialog.photo.image.clone();
        let image_id = image.id;
        let background = Prefs::get(cx).theme.terminal.background;
        dialog.saving = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let mut result = cx
                .background_spawn(
                    async move { crate::background::save_crop(image, crop, background) },
                )
                .await;
            let _ = this.update(cx, |this, cx| {
                let Some(picker) = &mut this.picker else {
                    return;
                };
                let Some(dialog) = picker
                    .crop
                    .as_mut()
                    .filter(|d| d.photo.image.id == image_id)
                else {
                    return;
                };
                match &mut result {
                    Ok(id) => {
                        discard_preview_photo(&picker.saved, cx);
                        let settings = &mut cx.global_mut::<Prefs>().settings;
                        settings.background_image = Some(std::mem::take(id));
                        settings.background = "custom".into();
                        picker.crop = None;
                        this.error = None;
                        this.preview(cx);
                    }
                    Err(error) => {
                        dialog.saving = false;
                        this.error = Some((*error).into());
                        cx.notify();
                    }
                }
            });
            if let Ok(id) = result
                && !id.is_empty()
            {
                cx.background_spawn(async move { crate::background::remove(&id) })
                    .await;
            }
        })
        .detach();
    }

    fn crop_dialog(
        &self,
        dialog: &CropDialog,
        theme: Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let crop = Self::crop_rect(self.background_aspect, dialog, cx);
        let size = window.viewport_size();
        let scale = ((f32::from(size.width) - 80.).min(520.) / crop.width as f32)
            .min((f32::from(size.height) - 300.).clamp(40., 360.) / crop.height as f32);
        let preview = div()
            .relative()
            .overflow_hidden()
            .bg(rgb(theme.terminal.background))
            .w(px(crop.width as f32 * scale))
            .h(px(crop.height as f32 * scale))
            .child(
                img(dialog.photo.image.clone())
                    .absolute()
                    .left(px(-(crop.x as f32) * scale))
                    .top(px(-(crop.y as f32) * scale))
                    .w(px(dialog.photo.width as f32 * scale))
                    .h(px(dialog.photo.height as f32 * scale)),
            );
        let rows = dialog
            .controls
            .iter()
            .zip([t("Zoom"), t("Horizontal"), t("Vertical")])
            .map(|((slider, _), label)| {
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(div().w(px(90.)).child(label))
                    .child(
                        div().flex_1().child(
                            Slider::new(slider)
                                .bg(rgb(theme.accent))
                                .text_color(rgb(theme.panel)),
                        ),
                    )
                    .child(
                        div()
                            .w(px(42.))
                            .child(format!("{:.0}%", slider.read(cx).value().start())),
                    )
            });
        ui::scrim()
            .child(
                ui::dialog(theme)
                    .w(px(562.))
                    .child(ui::dialog_header("file-image", t("Crop background"), theme))
                    .child(div().flex().justify_center().child(preview))
                    .children(rows)
                    .children(self.error.clone().map(|error| {
                        div()
                            .text_color(rgb(theme.warning))
                            .child(rakit_core::i18n::translate(&error))
                    }))
                    .child(
                        ui::dialog_footer(theme)
                            .child(
                                ui::dialog_button(
                                    "crop-cancel",
                                    t("Cancel"),
                                    ui::Kind::Plain,
                                    true,
                                    theme,
                                )
                                .on_click(
                                    cx.listener(|this, _, window, cx| {
                                        this.cancel_picker(window, cx)
                                    }),
                                ),
                            )
                            .child(
                                ui::dialog_button(
                                    "crop-save",
                                    t("Use as background"),
                                    ui::Kind::Primary,
                                    !dialog.saving,
                                    theme,
                                )
                                .on_click(cx.listener(|this, _, _, cx| this.save_crop(cx))),
                            ),
                    ),
            )
            .into_any_element()
    }

    fn theme_body(&self, theme: Theme, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(picker) = &self.picker else {
            return div().into_any_element();
        };
        if let Some(custom) = &picker.custom {
            return div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .child(
                    div().flex_none().pb(px(8.)).child(
                        button("theme-presets", "Presets", theme)
                            .on_click(cx.listener(|this, _, _, cx| this.back_to_presets(cx))),
                    ),
                )
                .child(
                    div()
                        .id("theme-custom-fields")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .children(custom.fields.iter().map(|(_, label, input, _)| {
                            div()
                                .flex_none()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(8.))
                                .child(label.clone())
                                .child(field(input, label.clone(), theme, window, cx).w(px(120.)))
                        })),
                )
                .into_any_element();
        }
        let Kind::Themes { presets, .. } = &picker.kind else {
            return div().into_any_element();
        };
        let mode = Prefs::get(cx).settings.theme.clone();
        let modes =
            [("system", "monitor"), ("light", "sun"), ("dark", "moon")].map(|(value, glyph)| {
                let chosen = mode == value;
                div()
                    .id(value)
                    .size(px(28.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(4.))
                    .border_1()
                    .border_color(rgb(if chosen {
                        theme.accent
                    } else {
                        theme.control_border
                    }))
                    .when(chosen, |item| item.bg(rgb(theme.accent_soft)))
                    .cursor_pointer()
                    .child(icon(glyph, 16., theme.secondary))
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.set_mode(value, window, cx)),
                    )
            });
        let selected = self.selected(cx);
        let list = self.filtered(cx);
        let rows: Vec<_> = list
            .iter()
            .enumerate()
            .filter_map(|(index, (id, name))| {
                let preset = presets.iter().find(|preset| preset.id == *id)?;
                let swatches = preset.ansi.as_chunks::<8>().0.iter().map(|row| {
                    div().flex().gap(px(2.)).children(
                        row.iter()
                            .map(|&color| div().size(px(7.)).rounded(px(1.)).bg(rgb(color))),
                    )
                });
                Some(
                    choice_row(index, id.clone(), name.clone(), *id == selected, theme, cx).child(
                        div()
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap(px(7.))
                            .px(px(6.))
                            .py(px(3.))
                            .rounded(px(3.))
                            .bg(rgb(preset.background))
                            .text_color(rgb(preset.foreground))
                            .font_family("Menlo")
                            .text_size(ui_text(10.))
                            .child("Aa")
                            .child(div().size(px(12.)).rounded_full().bg(rgb(preset.accent)))
                            .child(div().flex().flex_col().gap(px(2.)).children(swatches)),
                    ),
                )
            })
            .collect();
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex_none()
                    .flex()
                    .justify_between()
                    .gap(px(6.))
                    .mb(px(10.))
                    .child(div().flex().gap(px(6.)).children(modes))
                    .child(div().w(px(150.)).child(search(
                        &picker.query,
                        t("Search themes"),
                        theme,
                        window,
                        cx,
                    ))),
            )
            .child(choice_list(&picker.scroll, rows))
            .when(list.is_empty(), |body| {
                body.child(
                    div()
                        .text_color(rgb(theme.muted))
                        .child(t("No themes found.")),
                )
            })
            .child(
                div()
                    .flex_none()
                    .flex()
                    .gap(px(6.))
                    .my(px(10.))
                    .child(button("theme-customize", t("Customize"), theme).on_click(
                        cx.listener(|this, _, window, cx| this.customize_theme(window, cx)),
                    ))
                    .child(
                        button("theme-import", t("Import"), theme).on_click(
                            cx.listener(|this, _, window, cx| this.import_theme(window, cx)),
                        ),
                    )
                    .child(button("theme-export", t("Export"), theme).on_click(
                        cx.listener(|this, _, window, cx| this.export_theme(window, cx)),
                    )),
            )
            .into_any_element()
    }

    fn background_body(&self, theme: Theme, window: &Window, cx: &mut Context<Self>) -> Div {
        let Some(picker) = &self.picker else {
            return div();
        };
        let Kind::Background { opacity, .. } = &picker.kind else {
            return div();
        };
        let settings = Prefs::get(cx).settings.clone();
        let photo = settings.background == "custom";
        let art = crate::background::layer(photo, cx);
        let selected = self.selected(cx);
        let list = self.filtered(cx);
        let current = crate::background::resolve(&picker.saved.background).to_owned();
        let label = if settings.background_image.is_some() {
            t("Replace")
        } else {
            t("Choose")
        };
        let rows: Vec<_> =
            list.iter()
                .enumerate()
                .map(|(index, (id, name))| {
                    let chosen = *id == selected;
                    choice_row(index, id.clone(), name.clone(), chosen, theme, cx)
                        .when(chosen && id == "custom", |row| {
                            row.child(button("background-photo", label, theme).on_click(
                                cx.listener(|this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.pick_photo(cx);
                                }),
                            ))
                        })
                        .when(*id == current, |row| {
                            row.child(icon("check", 14., theme.accent))
                        })
                })
                .collect();
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .relative()
                    .flex_none()
                    .h(px(120.))
                    .overflow_hidden()
                    .mb(px(8.))
                    .rounded(px(ui::CARD_RADIUS))
                    .bg(rgb(theme.panel))
                    .children(art)
                    .when(photo, |preview| {
                        preview.child(
                            div()
                                .absolute()
                                .inset_0()
                                .flex()
                                .flex_col()
                                .items_center()
                                .justify_center()
                                .font_family(SharedString::from(settings.font_family.clone()))
                                .text_color(rgb(theme.terminal.foreground))
                                .child("~ $ pwd")
                                .child("/Users/demo"),
                        )
                    }),
            )
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .mb(px(12.))
                    .child(div().text_color(rgb(theme.muted)).child(t("Opacity")))
                    .child(
                        div().flex_1().child(
                            Slider::new(opacity)
                                .bg(rgb(theme.accent))
                                .text_color(rgb(theme.panel)),
                        ),
                    )
                    .child(
                        div()
                            .min_w(px(36.))
                            .flex()
                            .justify_end()
                            .child(format!("{}%", settings.background_opacity)),
                    ),
            )
            .child(div().flex_none().mb(px(8.)).child(search(
                &picker.query,
                t("Search backgrounds"),
                theme,
                window,
                cx,
            )))
            .child(choice_list(&picker.scroll, rows))
            .when(list.is_empty(), |body| {
                body.child(
                    div()
                        .text_color(rgb(theme.muted))
                        .child(t("No backgrounds found.")),
                )
            })
    }

    /// The drawer over the right edge of the window.
    pub(super) fn picker(
        &mut self,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if let Some(dialog) = &self.picker.as_ref()?.crop {
            return Some(self.crop_dialog(dialog, theme, window, cx));
        }
        let themes = matches!(self.picker.as_ref()?.kind, Kind::Themes { .. });
        let (title, body) = if themes {
            (t("Themes"), self.theme_body(theme, window, cx))
        } else {
            (
                t("Terminal Background"),
                self.background_body(theme, window, cx).into_any_element(),
            )
        };
        let width = px(300.).min(window.viewport_size().width - px(56.));
        let drawer = div()
            .id("picker")
            .occlude()
            .w(width)
            .h_full()
            .flex()
            .flex_col()
            .p(px(14.))
            .rounded(px(ui::CARD_RADIUS))
            .bg(rgb(theme.terminal.background))
            .shadow_lg()
            .font_family(".SystemUIFont")
            .text_size(ui_text(12.))
            .line_height(ui_text(17.))
            .text_color(rgb(theme.text))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .capture_action(cx.listener(|this, _: &MoveUp, _, cx| this.step_choice(false, cx)))
            .capture_action(cx.listener(|this, _: &MoveDown, _, cx| this.step_choice(true, cx)))
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_between()
                    .mb(px(10.))
                    .child(heading("color-mode", title, theme))
                    .child(
                        icon_button("picker-close", "x", t("Close"), theme).on_click(
                            cx.listener(|this, _, window, cx| this.cancel_picker(window, cx)),
                        ),
                    ),
            )
            .children(self.error.clone().map(|error| {
                div()
                    .mb(px(8.))
                    .text_color(rgb(theme.warning))
                    .child(rakit_core::i18n::translate(&error))
            }))
            .child(body)
            .child(
                div()
                    .flex_none()
                    .flex()
                    .justify_end()
                    .gap(px(8.))
                    .pt(px(12.))
                    .child(button("picker-cancel", t("Cancel"), theme).on_click(
                        cx.listener(|this, _, window, cx| this.cancel_picker(window, cx)),
                    ))
                    .child(primary_button("picker-apply", t("Apply"), theme).on_click(
                        cx.listener(|this, _, window, cx| this.apply_picker(window, cx)),
                    )),
            );
        Some(
            div()
                .id("picker-backdrop")
                .absolute()
                .inset_0()
                .occlude()
                .flex()
                .justify_end()
                .p(px(ui::GAP))
                .bg(rgba(0x0000_0022))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| this.cancel_picker(window, cx)),
                )
                .child(drawer.drawer_in("picker-drawer"))
                .into_any_element(),
        )
    }
}

fn choice_row(
    index: usize,
    id: String,
    name: String,
    chosen: bool,
    theme: Theme,
    cx: &mut Context<SettingsPanel>,
) -> Stateful<Div> {
    ui::list_row(("choice", index), chosen, theme)
        .justify_between()
        .gap(px(10.))
        .min_h(px(36.))
        .px(px(10.))
        .py(px(6.))
        .child(div().flex_1().min_w_0().truncate().child(name))
        .on_click(cx.listener(move |this, _, _, cx| this.choose(id.clone(), cx)))
}

/// The drawer's search box.
fn search(
    input: &Entity<InputState>,
    label: &'static str,
    theme: Theme,
    window: &Window,
    cx: &App,
) -> Div {
    ui::text_field(input, label, Some("search"), Vec::new(), window, cx, theme)
}

fn choice_list(scroll: &ScrollHandle, rows: Vec<Stateful<Div>>) -> impl IntoElement {
    div()
        .id("choice-list")
        .flex_1()
        .min_h_0()
        .flex()
        .flex_col()
        .gap(px(4.))
        .overflow_y_scroll()
        .track_scroll(scroll)
        .children(rows)
}

/// Delete a photo imported for a preview that will not be applied.
fn discard_preview_photo(saved: &rakit_core::settings::Settings, cx: &App) {
    let current = &Prefs::get(cx).settings.background_image;
    if let Some(current) = current
        && saved.background_image.as_ref() != Some(current)
    {
        crate::background::discard(current.clone(), cx);
    }
}
