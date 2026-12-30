//! The theme and Terminal Background drawers: a live preview with Apply and Cancel.

mod background;
mod drawer;
#[cfg(test)]
mod tests;
mod theme_files;
mod themes;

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
        if self.picker.is_some() {
            self.drop_preview(cx);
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
