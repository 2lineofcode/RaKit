use super::drawer::{choice_list, choice_row, search};
use super::*;

impl SettingsPanel {
    pub(super) fn set_mode(
        &mut self,
        mode: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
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

    pub(super) fn preview_custom_theme(&mut self, cx: &mut Context<Self>) -> bool {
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

    pub(super) fn theme_body(
        &self,
        theme: Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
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

        let modes = [
            ("system", "monitor", "System"),
            ("light", "sun", "Light"),
            ("dark", "moon", "Dark"),
        ]
        .map(|(value, glyph, label)| {
            ui::icon_segment(value, glyph, t(label), t(label), mode == value, theme)
                .on_click(cx.listener(move |this, _, window, cx| this.set_mode(value, window, cx)))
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
                    .child(ui::segmented(theme).children(modes))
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
}
