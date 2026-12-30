use super::*;

impl FilePreview {
    fn image(
        &self,
        open: &Open,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (picture, decoded) = match (&open.picture, &open.source) {
            (Some(picture), _) => (
                img(picture.clone()),
                picture.clone().use_render_image(window, cx),
            ),
            (None, Source::Local(_)) => {
                let path = PathBuf::from(&open.path);
                let decoded = window.use_asset::<ImgResourceLoader>(&path.clone().into(), cx);
                if let Some(Err(_)) = decoded {
                    return div()
                        .p(px(12.))
                        .child(t("Unsupported or invalid image."))
                        .into_any_element();
                }
                (img(path), decoded.and_then(Result::ok))
            }
            (None, Source::Remote(_)) => {
                return div()
                    .flex_1()
                    .p(px(12.))
                    .text_color(rgb(theme.muted))
                    .child(t("Loading…"))
                    .into_any_element();
            }
        };
        let view = |id: &'static str, label: &'static str, actual: bool| {
            let on = self.actual_size == actual;
            div()
                .id(id)
                .px(px(9.))
                .py(px(3.))
                .text_size(ui_text(11.))
                .cursor_pointer()
                .text_color(rgb(if on { theme.text } else { theme.muted }))
                .when(on, |button| button.bg(rgb(theme.control)))
                .child(label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.actual_size = actual;
                    cx.notify();
                }))
        };
        let dimensions = decoded.map(|image| image.size(0));
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(6.))
                    .p(px(6.))
                    .child(
                        div()
                            .flex_1()
                            .text_size(ui_text(11.))
                            .text_color(rgb(theme.muted))
                            .children(
                                dimensions
                                    .map(|size| format!("{} × {} px", size.width.0, size.height.0)),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .border_1()
                            .border_color(rgb(theme.control_border))
                            .rounded(px(4.))
                            .overflow_hidden()
                            .child(view("fit-image", t("Fit"), false))
                            .child(view("actual-image", "100%", true)),
                    ),
            )
            .child(
                div()
                    .id("image-body")
                    .flex_1()
                    .min_h_0()
                    .p(px(8.))
                    .map(|body| {
                        if self.actual_size {
                            body.overflow_scroll().child(picture.when_some(
                                dimensions,
                                |image, size| {
                                    image.w(px(size.width.0 as f32)).h(px(size.height.0 as f32))
                                },
                            ))
                        } else {
                            body.child(picture.size_full().object_fit(ObjectFit::ScaleDown))
                        }
                    }),
            )
            .into_any_element()
    }

    fn body(
        &self,
        open: &Open,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if open.image {
            return self.image(open, theme, window, cx);
        }
        let Some(editor) = &self.editor else {
            return div()
                .flex_1()
                .when(self.error.is_none(), |body| {
                    body.p(px(12.))
                        .text_color(rgb(theme.muted))
                        .child(t("Loading…"))
                })
                .into_any_element();
        };
        if open.markdown && self.rendered {
            let text = self.text(cx).unwrap_or_default();
            return div()
                .flex_1()
                .min_h_0()
                .px(px(24.))
                .py(px(18.))
                .text_size(ui_text(13.))
                .line_height(relative(1.6))
                .child(
                    TextView::markdown(("markdown-preview", self.request), text)
                        .markdown_extensions(images::extensions())
                        .selectable(true)
                        .scrollable(true)
                        // As RaKit: only web and mail addresses leave the app.
                        .on_link_click(|url, _, _, cx| {
                            let lower = url.to_ascii_lowercase();
                            if ["https://", "http://", "mailto:"]
                                .iter()
                                .any(|scheme| lower.starts_with(scheme))
                            {
                                cx.open_url(url);
                            }
                        }),
                )
                .into_any_element();
        }
        div()
            .flex_1()
            .min_h_0()
            .font_family(Prefs::get(cx).terminal_font(cx))
            .text_size(Prefs::get(cx).font_size())
            .child(
                Editor::new(editor)
                    .appearance(false)
                    .bordered(false)
                    .readonly(!open.editable)
                    .h(relative(1.))
                    .aria_label(t("File preview")),
            )
            .into_any_element()
    }
}

impl Render for FilePreview {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Prefs::get(cx).theme;
        let Some(open) = &self.open else {
            return div().into_any_element();
        };
        if self.tabs.len() > 1 {
            self.tab_menu.get_or_insert_with(|| {
                let menu =
                    cx.new(|cx| Dropdown::new(vec![], "Open files", 22., cx).icon("chevron-down"));
                cx.subscribe_in(&menu, window, |this, _, picked: &Picked, window, cx| {
                    this.select_tab(picked.0, window, cx);
                })
                .detach();
                menu
            });
        } else {
            self.tab_menu = None;
        }
        let header = self.header(open, theme, cx);
        let body = self.body(open, theme, window, cx);
        div()
            .id("file-preview")
            .relative()
            .flex()
            .flex_col()
            .min_w_0()
            .min_h_0()
            // The workspace's card sets the docked width.
            .flex_1()
            .bg(Prefs::get(cx).surface_fill(theme.terminal.background))
            .border_color(rgb(theme.line))
            .text_color(rgb(theme.text))
            .text_size(ui_text(12.))
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &SaveCommand, window, cx| this.save(window, cx)))
            .on_action(cx.listener(|this, _: &FocusComposer, _, cx| this.toggle_expanded(cx)))
            .on_action(cx.listener(|this, _: &ClosePane, window, cx| this.close(window, cx)))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                let key = &event.keystroke;
                if key.modifiers.platform
                    && key.modifiers.alt
                    && !key.modifiers.shift
                    && !key.modifiers.control
                    && matches!(key.key.as_str(), "[" | "]")
                    && let Some(editor) = &this.editor
                    && editor.focus_handle(cx).is_focused(window)
                    && !editor.read(cx).is_composing()
                {
                    editor.update(cx, |editor, cx| {
                        let line = editor.cursor_position().line as usize;
                        let folded = key.key == "[";
                        if let Some(start) = enclosing_fold(editor.fold_candidates(), line) {
                            editor.set_folded(start, folded, cx);
                        }
                    });
                    cx.stop_propagation();
                    return;
                }
                if event.keystroke.key != "escape" {
                    return;
                }
                cx.stop_propagation();
                if this.expanded {
                    this.toggle_expanded(cx);
                } else {
                    this.close(window, cx);
                }
            }))
            .child(header)
            .children(self.error.clone().map(|error| {
                div()
                    .flex_none()
                    .px(px(12.))
                    .py(px(8.))
                    .text_size(ui_text(11.))
                    .text_color(rgb(theme.warning))
                    .child(error)
            }))
            .child(body)
            .into_any_element()
    }
}
