use super::drawer::{choice_list, choice_row, search};
use super::*;

impl SettingsPanel {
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

    pub(super) fn save_crop(&mut self, cx: &mut Context<Self>) {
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

    pub(super) fn crop_dialog(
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

    pub(super) fn background_body(
        &self,
        theme: Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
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
}
