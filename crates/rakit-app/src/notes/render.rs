use super::*;

impl NotesView {
    /// The folders of the open note, quiet, then its title.
    fn breadcrumb(&self, theme: Theme) -> Div {
        let row = div()
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .overflow_hidden()
            .gap(px(4.));
        let Some(note) = self.note() else {
            return row.text_color(rgb(theme.muted)).child(t("Notes"));
        };
        let title = if note.title.trim().is_empty() {
            t("Untitled note").to_owned()
        } else {
            note.title.clone()
        };
        row.children(
            explorer::folder_path(note.folder_id, &self.folders)
                .into_iter()
                .flat_map(|name| {
                    [
                        div()
                            .min_w_0()
                            .truncate()
                            .text_color(rgb(theme.muted))
                            .child(name)
                            .into_any_element(),
                        icon("chevron-right", 11., theme.muted).into_any_element(),
                    ]
                }),
        )
        .child(
            div()
                .flex_none()
                .max_w(px(320.))
                .truncate()
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(theme.heading))
                .child(title),
        )
    }

    fn header(&mut self, theme: Theme, window: &Window, cx: &mut Context<Self>) -> Div {
        let failed_load = !self.loaded && self.error.is_some();
        let new_note = self.tooltip("New note", "notes:new");
        let reading_hint = self.tooltip("Reading view", "notes:preview");
        let sidebar_hint = crate::ui::shortcut_hint(
            t("Toggle note explorer"),
            &ToggleSidebar,
            CONTEXT,
            window,
            cx,
        );
        let note = self.note().is_some();
        let settings = &Prefs::get(cx).settings;
        let ai = settings.ai.enabled && settings.ai_features.notes && note && !self.reading;
        let modes = [
            ("notes-mode-preview", "eye", "Preview", false, true),
            ("notes-mode-source", "code", "Source", false, false),
            ("notes-mode-read", "book", "Read", true, self.live),
        ];
        let modes =
            segmented(theme)
                .flex_none()
                .flex_nowrap()
                .children(modes.map(|(id, glyph, label, reading, live)| {
                    let selected = self.reading == reading && (reading || self.live == live);
                    let label = t(label);
                    let hint = if reading {
                        reading_hint.clone().into()
                    } else {
                        SharedString::from(label)
                    };
                    icon_segment(id, glyph, label, hint, selected, theme).on_click(cx.listener(
                        move |view, _, window, cx| view.set_mode(reading, live, window, cx),
                    ))
                }));
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .h(px(44.))
            .px(px(10.))
            .child(
                crate::ui::icon_toggle(
                    "notes-sidebar",
                    if self.sidebar {
                        "panel-left"
                    } else {
                        "panel-left-open"
                    },
                    sidebar_hint,
                    self.sidebar,
                    theme,
                )
                .on_click(cx.listener(|view, _, window, cx| view.toggle_sidebar(window, cx))),
            )
            .when(!self.sidebar, |bar| {
                bar.child(
                    icon_button("notes-new", "plus", new_note, theme).on_click(cx.listener(
                        |view, _, window, cx| {
                            let folder = view.note().and_then(|note| note.folder_id);
                            view.create(folder, window, cx);
                        },
                    )),
                )
            })
            .child(self.breadcrumb(theme).ml(px(4.)))
            .when(self.failed, |bar| {
                bar.child(
                    div()
                        .flex_none()
                        .text_color(rgb(theme.warning))
                        .child(t("Unsaved changes")),
                )
                .child(
                    button("notes-retry", t("Retry"), theme)
                        .on_click(cx.listener(|view, _, window, cx| view.flush(window, cx))),
                )
            })
            .when(failed_load, |bar| {
                bar.child(
                    button("notes-load-retry", t("Retry"), theme)
                        .on_click(cx.listener(|view, _, window, cx| view.load(window, cx))),
                )
            })
            .when(note, |bar| bar.child(modes))
            .when(ai, |bar| {
                bar.child(
                    icon_button("notes-ai", "sparkles", t("Notes AI"), theme)
                        .on_click(cx.listener(|view, _, window, cx| view.open_ai(window, cx))),
                )
            })
            .when(note, |bar| {
                bar.child(
                    icon_button("notes-delete", "trash", t("Delete note"), theme).on_click(
                        cx.listener(|view, _, _, cx| {
                            if let Some(id) = view.selected {
                                view.error = None;
                                view.dialog = Some(Dialog::Delete(vec![Item {
                                    kind: Kind::Note,
                                    id,
                                }]));
                                cx.notify();
                            }
                        }),
                    ),
                )
            })
    }

    fn document(
        &mut self,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(body) = self.note().map(|note| note.body.clone()) else {
            return self.empty(theme, cx).into_any_element();
        };
        let settings = &Prefs::get(cx).settings;
        let size = f32::from(if settings.notes_match_terminal {
            settings.font_size
        } else {
            settings.notes_font_size
        });
        let words = body.unicode_words().count();
        let characters = body.chars().count();
        let disabled = self.busy() || !self.writable;
        let content = if self.reading {
            let body = if body.is_empty() {
                t("This note is empty.").to_owned()
            } else {
                rich::prepare(&body)
            };
            let id = self.selected.unwrap_or_default() as usize;
            let extensions = self.editor.update(cx, |editor, _| editor.extensions());
            let style = TextViewStyle::default().heading_font_size(move |level, _| {
                let heading = match level {
                    1 => 24.,
                    2 => 20.,
                    3 => 16.,
                    _ => 14.,
                };
                px(heading * size / 14.)
            });
            div()
                .id(("note-reading-scroll", id))
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .child(
                    column(window)
                        .child(title_field(&self.title, disabled, theme))
                        .child(
                            div().text_size(px(size)).line_height(relative(1.8)).child(
                                TextView::markdown(("note-reading", id), body)
                                    .style(style)
                                    .markdown_extensions(extensions)
                                    .selectable(true)
                                    .on_link_click(|url, _, _, cx| editor::open_link(url, cx)),
                            ),
                        ),
                )
                .into_any_element()
        } else {
            let title = self.title.clone();
            self.editor
                .update(cx, |editor, _| editor.set_header(title, disabled));
            div()
                .flex_1()
                .min_h_0()
                .child(self.editor.clone())
                .into_any_element()
        };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(content)
            .children(self.links(theme, cx))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_end()
                    .gap(px(6.))
                    .h(px(32.))
                    .px(px(12.))
                    .text_size(ui_text(11.))
                    .text_color(rgb(theme.muted))
                    .child(badge(tf("{0} words", &[&grouped(words)]), None, theme))
                    .child(badge(
                        tf("{0} characters", &[&grouped(characters)]),
                        None,
                        theme,
                    )),
            )
            .into_any_element()
    }

    fn empty(&self, theme: Theme, cx: &mut Context<Self>) -> Div {
        let page = div()
            .flex()
            .flex_col()
            .flex_1()
            .items_center()
            .justify_center()
            .gap(px(8.))
            .text_color(rgb(theme.muted));
        if !self.loaded {
            return page.child(if self.error.is_some() {
                t("Unable to load notes.")
            } else {
                t("Loading notes…")
            });
        }
        page.child(
            div()
                .size(px(56.))
                .mb(px(4.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(14.))
                .bg(rgb(theme.control))
                .child(icon("file-text", 26., theme.secondary)),
        )
        .child(
            div()
                .text_size(ui_text(18.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(theme.heading))
                .child(t("Your space to think")),
        )
        .child(t("Keep ideas, snippets, and everyday notes in Markdown."))
        .child(
            primary_button("notes-first", t("New note"), theme)
                .mt(px(8.))
                .enabled(self.writable)
                .on_click(cx.listener(|view, _, window, cx| {
                    if view.writable {
                        view.create(None, window, cx);
                    }
                })),
        )
        .child(
            div()
                .text_size(ui_text(11.))
                .child(if cfg!(target_os = "linux") {
                    "Super+N"
                } else {
                    "⌘N"
                }),
        )
    }
}

/// Thousands separators of the interface language.
fn grouped(number: usize) -> String {
    let separator = if rakit_core::i18n::translate("Save") == "Save" {
        ','
    } else {
        '.'
    };
    let digits = number.to_string();
    let mut out = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(separator);
        }
        out.push(digit);
    }
    out
}

impl Render for NotesView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Prefs::get(cx).theme;
        let frame = Prefs::get(cx).frame_fill(theme.frame);
        let available = f32::from(window.viewport_size().width);
        let width = self.width.min((available - 325.).min(420.)).max(160.);
        self.sidebar_slot.set(self.sidebar);
        let sidebar = self.sidebar_slot.present().then(|| {
            let sidebar = self.sidebar(width, theme, window, cx);
            let card = card(sidebar, frame);
            self.sidebar_slot.wrap(card, px(width), GAP)
        });
        let handle = self.sidebar.then(|| self.sidebar_handle(theme, cx));
        let header = self.header(theme, window, cx);
        let document = self.document(theme, window, cx);
        let dialog = self.dialog_view(theme, window, cx);
        self.show_context_menu(window, cx);
        let error = self.error.clone().filter(|_| self.dialog.is_none());
        let readonly = !self.writable;
        div()
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .relative()
            .flex()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .gap(px(GAP))
            .text_size(ui_text(13.))
            .text_color(rgb(theme.text))
            .capture_key_down(cx.listener(|view, event: &KeyDownEvent, _, _| {
                view.held = event.is_held;
            }))
            .on_action(cx.listener(|view, _: &NewNote, window, cx| {
                if view.dialog.is_none() && !view.held {
                    let folder = view.note().and_then(|note| note.folder_id);
                    view.create(folder, window, cx);
                }
            }))
            .on_action(cx.listener(|view, _: &ToggleReading, window, cx| {
                if view.dialog.is_none() && !view.held {
                    view.toggle_reading(window, cx);
                }
            }))
            .on_action(cx.listener(|view, _: &ToggleSidebar, window, cx| {
                if view.dialog.is_none() && !view.held {
                    view.toggle_sidebar(window, cx);
                }
            }))
            .on_action(cx.listener(|view, _: &SearchNotes, window, cx| {
                if view.dialog.is_some() {
                    return;
                }
                view.sidebar = true;
                view.search
                    .update(cx, |search, cx| search.focus(window, cx));
                cx.notify();
            }))
            .on_action(cx.listener(|view, _: &SaveNotes, window, cx| {
                if view.dialog.is_some() {
                    return;
                }
                view.commit_title(window, cx);
                view.flush(window, cx);
            }))
            .on_key_down(cx.listener(|view, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key != "escape" {
                    return;
                }
                if view.explorer.menu.take().is_some() {
                    cx.notify();
                } else if view.dialog.is_some() {
                    view.close_dialog(window, cx);
                } else {
                    return;
                }
                cx.stop_propagation();
            }))
            .on_mouse_move(cx.listener(|view, event: &MouseMoveEvent, _, cx| {
                if view.resizing && event.dragging() {
                    view.width = (f32::from(event.position.x) - GAP).clamp(160., SIDEBAR_MAX);
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|view, _, _, cx| {
                    view.resizing = false;
                    cx.notify();
                }),
            )
            .children(sidebar)
            .children(handle.map(between_cards))
            .child(
                card(
                    div()
                        .bg(rgb(theme.terminal.background))
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .min_h_0()
                        .child(header)
                        .children(readonly.then(|| {
                            div()
                                .px(px(12.))
                                .py(px(4.))
                                .text_color(rgb(theme.warning))
                                .child("Read-only: this profile is not writable.")
                        }))
                        .children(error.map(|error| {
                            div()
                                .id("notes-error")
                                .flex()
                                .justify_between()
                                .gap(px(8.))
                                .px(px(12.))
                                .py(px(4.))
                                .text_color(rgb(theme.warning))
                                .cursor_pointer()
                                .on_click(cx.listener(|view, _, _, cx| {
                                    view.error = None;
                                    cx.notify();
                                }))
                                .child(t_owned(&error))
                                .child("×")
                        }))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .flex_1()
                                .min_w_0()
                                .min_h_0()
                                .child(document)
                                .drop_in(ElementId::Name(
                                    format!("note-{:?}-{}", self.selected, self.reading).into(),
                                )),
                        ),
                    frame,
                )
                .flex_1(),
            )
            .children(dialog)
    }
}
