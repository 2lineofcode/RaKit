//! Palette list, keyboard shortcuts and dialog composition.

use super::*;

impl Palette {
    fn list(&self, cx: &mut Context<Self>) -> Div {
        let theme = Prefs::get(cx).theme;
        let raw = self.query.read(cx).value();
        let groups = self.groups(cx);
        let count: usize = groups.iter().map(|group| group.items.len()).sum();
        let selected = self.selected.min(count.saturating_sub(1));
        let current = groups
            .iter()
            .flat_map(|group| &group.items)
            .nth(selected)
            .cloned();
        let status = |text: String| {
            div()
                .flex_none()
                .px(px(9.))
                .py(px(8.))
                .text_size(ui_text(11.))
                .text_color(rgb(theme.muted))
                .child(text)
        };
        let key = |text: SharedString| ui::keycap(text, theme);
        let hint = |keys: String, label: &'static str| {
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .child(key(keys.into()))
                .child(t(label))
        };
        let row_at = self.row.clone();
        let label_of = |action: &str| keybindings::shortcut_label(&self.shortcuts, action);
        let mut children: Vec<AnyElement> = Vec::new();
        let mut index = 0;
        for group in groups {
            if group.items.is_empty() {
                continue;
            }
            let label = group.label;
            if !label.is_empty() {
                children.push(
                    div()
                        .flex_none()
                        .px(px(10.))
                        .pt(px(if children.is_empty() { 4. } else { 12. }))
                        .pb(px(6.))
                        .text_size(ui_text(10.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(theme.muted))
                        .child(label)
                        .into_any_element(),
                );
            }
            for item in group.items {
                let at = index;
                index += 1;
                let chosen = at == selected;
                let saved = match &item.target {
                    Target::Saved(entry) => Some(Menu::Saved(entry.clone())),
                    Target::Project(project) => Some(Menu::Project(project.clone())),
                    _ => None,
                };
                let category = item
                    .category
                    .filter(|_| label == "Recent" || (label.is_empty() && !raw.starts_with('@')));
                let detail = (!item.detail.is_empty()).then_some(item.detail);
                let row_at = row_at.clone();
                children.push(
                    ui::list_row(("palette-item", at), chosen, theme)
                        .relative()
                        .gap(px(10.))
                        .h(px(36.))
                        .px(px(8.))
                        .rounded(px(8.))
                        // One highlight: the mouse moves the selection.
                        .on_mouse_move(cx.listener(move |this, _, _, cx| {
                            if this.selected != at && this.menu.is_none() {
                                this.selected = at;
                                cx.notify();
                            }
                        }))
                        .when(chosen, |row| {
                            let row_at = row_at.clone();
                            row.text_color(rgb(theme.heading)).child(
                                canvas(
                                    move |bounds, _, _| row_at.set(bounds.bottom_left()),
                                    |_, _, _, _| {},
                                )
                                .absolute()
                                .inset_0(),
                            )
                        })
                        .on_click(
                            cx.listener(move |this, _, window, cx| this.choose(at, window, cx)),
                        )
                        .when_some(saved, |row, menu| {
                            row.on_mouse_down(
                                MouseButton::Right,
                                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                                    this.open_menu(menu.clone(), event.position, cx);
                                }),
                            )
                        })
                        .child(
                            div()
                                .flex_none()
                                .size(px(24.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(px(6.))
                                .bg(rgba((theme.heading << 8) | 0x0c))
                                .child(icon(
                                    item.glyph,
                                    14.,
                                    if chosen {
                                        theme.accent
                                    } else {
                                        theme.secondary
                                    },
                                )),
                        )
                        .child(
                            div()
                                .flex()
                                .min_w_0()
                                .whitespace_nowrap()
                                .children(category.map(|category| {
                                    div()
                                        .text_color(rgb(theme.muted))
                                        .child(format!("{category} › "))
                                }))
                                .child(div().truncate().child(item.label)),
                        )
                        .child(div().flex_1())
                        .children(detail.map(|detail| {
                            div()
                                .min_w_0()
                                .max_w(relative(0.48))
                                .truncate()
                                .text_size(ui_text(11.))
                                .text_color(rgb(theme.muted))
                                .child(detail)
                        }))
                        .map(|row| match item.shortcut {
                            Some(shortcut) => row.child(key(shortcut.into())),
                            // Every row keeps the arrow's place, so details line up.
                            None => row.child(
                                icon("arrow-right", 14., theme.secondary)
                                    .when(!chosen, |arrow| arrow.invisible()),
                            ),
                        })
                        .into_any_element(),
                );
            }
        }
        if let Some(files) = raw.strip_prefix('@') {
            let note = match (&self.cwd, &self.files) {
                (None, _) => Some(t("Explorer is available after the shell is ready.").to_owned()),
                (Some(cwd), _) if files.trim().is_empty() => Some(cwd.clone()),
                (_, None) => Some(t("Searching…").to_owned()),
                (_, Some(Err(error))) => Some(error.clone()),
                (_, Some(Ok(_))) if count == 0 => Some(t("No matching files.").to_owned()),
                (_, Some(Ok((_, limited)))) => {
                    limited.then(|| t("Search results are limited.").to_owned())
                }
            };
            children.extend(note.map(|note| status(note).into_any_element()));
        } else if self.loading && self.saved.is_empty() {
            children.push(status(t("Loading…").into()).into_any_element());
        } else if count == 0 {
            let note = if raw == "agents:" {
                t("No active CLI agents.")
            } else if raw.starts_with('>') && self.saved.is_empty() {
                t("No saved commands.")
            } else {
                t("No results.")
            };
            children.push(status(note.into()).into_any_element());
        }
        let actions_hint = label_of("workspace:palette-actions");
        let inbox = raw.starts_with("agents:");
        let primary = current.as_ref().map(|item| match &item.target {
            Target::Saved(entry) if entry.template && !entry.arguments.is_empty() => {
                "Fill arguments"
            }
            Target::Saved(_) => "Insert",
            Target::Choice(Choice::Ssh(_) | Choice::Database(_)) => "Connect",
            Target::NewSaved | Target::Choice(Choice::NewNote | Choice::NewSsh) => "Create",
            Target::Choice(Choice::SaveProject(_)) => "Save",
            Target::Choice(_) | Target::Project(_) => "Open",
        });
        let has_actions = current
            .is_some_and(|item| matches!(item.target, Target::Saved(_) | Target::Project(_)));
        let actions_chord = self.shortcuts.clone();
        div()
            .flex()
            .flex_col()
            .min_h_0()
            .capture_action(cx.listener(|this, _: &MoveUp, _, cx| this.arrow(false, cx)))
            .capture_action(cx.listener(|this, _: &MoveDown, _, cx| this.arrow(true, cx)))
            .capture_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                let key = &event.keystroke;
                let defaults = ["cmd+k".to_owned()];
                let bound =
                    keybindings::chords(&actions_chord, "workspace:palette-actions", &defaults);
                if bound.contains(&ui::chord_of(key)) || key.key == "f10" && key.modifiers.shift {
                    cx.stop_propagation();
                    this.open_actions(cx);
                }
            }))
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .h(px(52.))
                    .px(px(16.))
                    .border_b_1()
                    .border_color(rgba((theme.heading << 8) | 0x14))
                    .text_color(rgb(theme.muted))
                    .child(icon("search", 17., theme.muted))
                    .child(
                        div().flex_1().mx(px(-10.)).text_size(ui_text(13.)).child(
                            Input::new(&self.query)
                                .appearance(false)
                                .aria_label(t("Search commands")),
                        ),
                    )
                    .child(
                        key("esc".into())
                            .id("palette-escape")
                            .cursor_pointer()
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(Event::Close))),
                    ),
            )
            .child(
                div()
                    .id("palette-results")
                    .flex()
                    .flex_col()
                    .min_h_0()
                    .p(px(8.))
                    .gap(px(2.))
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .children(children),
            )
            .when(!inbox || count > 0, |list| {
                list.child(
                    div()
                        .id("palette-footer")
                        .debug_selector(|| "palette-footer".into())
                        .flex_none()
                        .flex()
                        .when(!inbox, |bar| bar.flex_wrap())
                        .when(inbox, |bar| bar.justify_between())
                        .items_center()
                        .gap_x(px(14.))
                        .gap_y(px(4.))
                        .px(px(16.))
                        .py(px(9.))
                        .border_t_1()
                        .border_color(rgba((theme.heading << 8) | 0x14))
                        .text_size(ui_text(11.))
                        .text_color(rgb(theme.muted))
                        .child(hint("↑↓".into(), "Select"))
                        .children(primary.map(|verb| hint("↵".into(), verb)))
                        .children(
                            (has_actions && !actions_hint.is_empty())
                                .then(|| hint(actions_hint, "Actions")),
                        )
                        .when(!inbox, |bar| {
                            let files_hint = label_of("workspace:palette-files");
                            let saved_hint = label_of("workspace:palette-saved");
                            bar.child(div().flex_1())
                                .children(
                                    (!files_hint.is_empty()).then(|| hint(files_hint, "Files")),
                                )
                                .children(
                                    (!saved_hint.is_empty())
                                        .then(|| hint(saved_hint, "Saved Commands")),
                                )
                        }),
                )
            })
    }
}

impl Render for Palette {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Prefs::get(cx).theme;
        let viewport = window.viewport_size();
        let form = self.form(window, cx);
        let editing = form.is_some();
        let body = form.unwrap_or_else(|| self.list(cx));
        let anchor = self
            .inbox_anchor
            .filter(|_| !editing && self.queried.starts_with("agents:"));
        let (width, height) = if anchor.is_some() {
            (px(340.), px(320.).min(viewport.height - px(32.)))
        } else if editing {
            (px(440.), viewport.height - px(48.))
        } else {
            (px(600.), px(420.).min(viewport.height - px(56.)))
        };
        div()
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .justify_center()
            .items_center()
            .when(anchor.is_none(), |overlay| {
                overlay.bg(rgba(if editing { 0x0000_0080 } else { 0x0000_0066 }))
            })
            .capture_action(cx.listener(|this, _: &Escape, window, cx| {
                cx.stop_propagation();
                if this.menu.take().is_some() {
                    cx.notify();
                } else if matches!(this.mode, Mode::List) {
                    cx.emit(Event::Close);
                } else {
                    this.back(window, cx);
                }
            }))
            .capture_action(
                cx.listener(|this, _: &crate::workspace::OpenPalette, window, cx| {
                    this.toggle_prefix("", window, cx)
                }),
            )
            .capture_action(cx.listener(
                |this, _: &crate::workspace::OpenAgentInbox, window, cx| {
                    this.toggle_prefix("agents:", window, cx)
                },
            ))
            .capture_action(
                cx.listener(|this, _: &crate::workspace::OpenFiles, window, cx| {
                    this.toggle_prefix("@", window, cx)
                }),
            )
            .capture_action(cx.listener(
                |this, _: &crate::workspace::OpenSavedCommands, window, cx| {
                    this.toggle_prefix(">", window, cx)
                },
            ))
            .child({
                let dialog = ui::dialog(theme)
                    .debug_selector(|| "palette-dialog".into())
                    .w(width.min(viewport.width - px(32.)))
                    .max_h(height)
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .p_0()
                    .gap_0()
                    .font_family(".SystemUIFont")
                    .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                        if this.menu.is_none() {
                            cx.emit(Event::Close);
                        }
                    }))
                    .child(body)
                    .children(self.error.filter(|_| !editing).map(|error| {
                        div()
                            .px(px(14.))
                            .py(px(6.))
                            .text_color(rgb(theme.warning))
                            .child(t(error))
                    }));
                match anchor {
                    Some(position) => anchored()
                        .anchor(Anchor::BottomRight)
                        .position(position)
                        .snap_to_window_with_margin(px(8.))
                        .child(dialog.menu_in("composer-inbox-popup"))
                        .into_any_element(),
                    None => dialog.dialog_in("palette-window").into_any_element(),
                }
            })
            .children(self.command_menu(cx))
    }
}
