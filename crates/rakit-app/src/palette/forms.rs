//! Saved command editor, deletion prompt and argument form.

use super::*;

use super::saved_commands::fill_values;

impl Palette {
    /// The save and fill forms, headed like RaKit's dialogs.
    pub(super) fn form(&self, window: &Window, cx: &mut Context<Self>) -> Option<Div> {
        let theme = Prefs::get(cx).theme;
        let action = |id: &'static str, label: &'static str, kind: ui::Kind, enabled: bool| {
            ui::dialog_button(id, t(label), kind, enabled, theme)
        };
        let heading = |glyph: &'static str, title: SharedString| {
            ui::dialog_header(glyph, title, theme).child(
                ui::dialog_close("form-close", theme)
                    .on_click(cx.listener(|this, _, window, cx| this.back(window, cx))),
            )
        };
        let field = |label: String, control: AnyElement| ui::dialog_field(label, control, theme);
        let error = |text: &'static str| div().text_color(rgb(theme.error)).child(t(text));
        let actions = ui::dialog_footer;
        let body = div()
            .id("form")
            .flex()
            .flex_col()
            .gap(px(12.))
            .p(px(18.))
            .overflow_y_scroll();
        let body = match &self.mode {
            Mode::List => return None,
            Mode::Edit(editor) if editor.deleting => body
                .child(heading("trash", t("Delete saved command?").into()))
                .child(
                    div()
                        .text_color(rgb(theme.muted))
                        .child(editor.name.read(cx).value()),
                )
                .children(self.error.map(error))
                .child(
                    actions(theme)
                        .child(
                            action("cancel-command", "Cancel", ui::Kind::Plain, true)
                                .on_click(cx.listener(|this, _, window, cx| this.back(window, cx))),
                        )
                        .child(
                            action("delete-command", "Delete", ui::Kind::Danger, true)
                                .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
                        ),
                ),
            Mode::Edit(editor) => {
                let id = editor.id;
                let parsed = self.arguments(cx);
                let problem = parsed.as_ref().err().copied();
                let arguments = parsed.unwrap_or_default();
                body.child(heading(
                    "bookmark",
                    if id.is_some() {
                        t("Edit saved command")
                    } else {
                        t("Save command")
                    }
                    .into(),
                ))
                .child(field(
                    t("Name").into(),
                    ui::text_field(&editor.name, t("Name"), None, Vec::new(), window, cx, theme)
                        .into_any_element(),
                ))
                .child(field(
                    t("Command").into(),
                    ui::text_area_control(
                        Textarea::new(&editor.command).aria_label(t("Command")),
                        editor.command.focus_handle(cx).is_focused(window),
                        theme,
                    )
                    .into_any_element(),
                ))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(12.))
                        .child(
                            ui::checkbox(
                                "template",
                                t("Template arguments"),
                                editor.template,
                                theme,
                            )
                            .on_click(cx.listener(
                                |this, checked: &bool, window, cx| {
                                    if let Mode::Edit(editor) = &mut this.mode {
                                        editor.template = *checked;
                                    }
                                    this.error = None;
                                    this.sync_fields(window, cx);
                                },
                            )),
                        )
                        .child(
                            action("add-argument", "Add argument", ui::Kind::Plain, true).on_click(
                                cx.listener(|this, _, window, cx| this.add_argument(window, cx)),
                            ),
                        ),
                )
                .children(problem.map(error))
                .children(arguments.into_iter().filter_map(|argument| {
                    let value = editor.fields.get(&argument.name)?.value.clone();
                    let name = argument.name.clone();
                    Some(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(8.))
                            .p(px(10.))
                            .rounded(px(4.))
                            .border_1()
                            .border_color(rgb(theme.control_border))
                            .child(format!("{{{{{}}}}}", argument.name))
                            .child(field(
                                t("Default value").into(),
                                ui::text_field(
                                    &value,
                                    tf("Default for {0}", &[&argument.name]),
                                    None,
                                    Vec::new(),
                                    window,
                                    cx,
                                    theme,
                                )
                                .into_any_element(),
                            ))
                            .child(
                                ui::checkbox(
                                    SharedString::from(format!("required-{}", argument.name)),
                                    t("Required"),
                                    argument.required,
                                    theme,
                                )
                                .on_click(cx.listener(
                                    move |this, checked: &bool, _, cx| {
                                        if let Mode::Edit(editor) = &mut this.mode
                                            && let Some(field) = editor.fields.get_mut(&name)
                                        {
                                            field.required = *checked;
                                        }
                                        cx.notify();
                                    },
                                )),
                            ),
                    )
                }))
                .children(self.error.map(error))
                .child(
                    actions(theme)
                        .children(id.map(|_| {
                            action("ask-delete", "Delete", ui::Kind::Danger, true).on_click(
                                cx.listener(|this, _, _, cx| {
                                    if let Mode::Edit(editor) = &mut this.mode {
                                        editor.deleting = true;
                                    }
                                    this.error = None;
                                    cx.notify();
                                }),
                            )
                        }))
                        .child(
                            action("cancel-command", "Cancel", ui::Kind::Plain, true)
                                .on_click(cx.listener(|this, _, window, cx| this.back(window, cx))),
                        )
                        .child(
                            action("save-command", "Save", ui::Kind::Primary, problem.is_none())
                                .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
                        ),
                )
            }
            Mode::Fill(fill) => {
                let values = fill_values(fill, cx);
                // The preview shows the command even before required values exist.
                let optional: Vec<_> = fill
                    .entry
                    .arguments
                    .iter()
                    .map(|argument| saved::Argument {
                        required: false,
                        ..argument.clone()
                    })
                    .collect();
                let preview = saved::expand(&fill.entry.command, &optional, &values)
                    .unwrap_or_else(|_| fill.entry.command.clone());
                body.child(heading("terminal", fill.entry.name.clone().into()))
                    .children(fill.entry.arguments.iter().zip(&fill.values).map(
                        |(argument, input)| {
                            let label = if argument.required {
                                argument.name.clone()
                            } else {
                                format!("{} · {}", argument.name, t("Optional"))
                            };
                            field(
                                label,
                                ui::text_field(
                                    input,
                                    argument.name.clone(),
                                    None,
                                    Vec::new(),
                                    window,
                                    cx,
                                    theme,
                                )
                                .into_any_element(),
                            )
                        },
                    ))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(6.))
                            .child(
                                div()
                                    .text_color(rgb(theme.secondary))
                                    .child(t("Command preview")),
                            )
                            .child(
                                div()
                                    .id("preview")
                                    .max_h(px(160.))
                                    .overflow_y_scroll()
                                    .p(px(10.))
                                    .rounded(px(4.))
                                    .border_1()
                                    .border_color(rgb(theme.control_border))
                                    .bg(rgb(theme.control))
                                    .font_family("Menlo")
                                    .child(preview),
                            ),
                    )
                    .children(self.error.map(error))
                    .child(
                        actions(theme)
                            .child(
                                action("cancel-fill", "Cancel", ui::Kind::Plain, true).on_click(
                                    cx.listener(|this, _, window, cx| this.back(window, cx)),
                                ),
                            )
                            .child(
                                action("insert-command", "Insert command", ui::Kind::Primary, true)
                                    .on_click(cx.listener(|this, _, _, cx| this.insert_filled(cx))),
                            ),
                    )
            }
        };
        Some(
            div()
                .flex()
                .flex_col()
                .min_h_0()
                .capture_action(cx.listener(
                    |this, _: &crate::workspace::FocusComposer, window, cx| {
                        cx.stop_propagation();
                        match this.mode {
                            Mode::Edit(_) => this.save(window, cx),
                            Mode::Fill(_) => this.insert_filled(cx),
                            Mode::List => {}
                        }
                    },
                ))
                .child(body),
        )
    }

    pub(super) fn back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.mode = Mode::List;
        self.error = None;
        self.query.focus_handle(cx).focus(window, cx);
        cx.notify();
    }
}
