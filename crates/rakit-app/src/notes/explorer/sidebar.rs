use super::*;

impl NotesView {
    fn scroll_drag(
        &mut self,
        event: &DragMoveEvent<Dragged>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pointer = event.event.position;
        let bounds = event.bounds;
        self.explorer.drag_step = if !bounds.contains(&pointer) {
            px(0.)
        } else if pointer.y < bounds.top() + px(24.) {
            px(10.)
        } else if pointer.y > bounds.bottom() - px(24.) {
            px(-10.)
        } else {
            px(0.)
        };
        if self.explorer.drag_step == px(0.) {
            self.explorer.drag_scroll = None;
        } else if self.explorer.drag_scroll.is_none() {
            self.explorer.drag_scroll = Some(cx.spawn_in(window, async move |view, cx| {
                loop {
                    cx.background_executor()
                        .timer(Duration::from_millis(16))
                        .await;
                    let keep_scrolling = view.update_in(cx, |view, window, cx| {
                        if !cx.has_active_drag()
                            || !window.is_window_active()
                            || !view.visible
                            || !view.sidebar
                            || view.busy()
                            || !view.search.read(cx).value().trim().is_empty()
                        {
                            view.explorer.drag_scroll = None;
                            return false;
                        }
                        let scroll = &view.explorer.scroll;
                        let mut offset = scroll.offset();
                        let next = (offset.y + view.explorer.drag_step)
                            .clamp(-scroll.max_offset().y, px(0.));
                        if next != offset.y {
                            offset.y = next;
                            scroll.set_offset(offset);
                            cx.notify();
                        }
                        true
                    });
                    if !matches!(keep_scrolling, Ok(true)) {
                        break;
                    }
                }
            }));
        }
    }

    pub(in crate::notes) fn sidebar(
        &mut self,
        width: f32,
        theme: Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let rows = self.rows(cx);
        let searching = !self.search.read(cx).value().trim().is_empty();
        let target = match self.explorer.selection.as_slice() {
            [item] if item.kind == Kind::Folder => Some(item.id),
            [item] => self
                .notes
                .iter()
                .find(|note| note.id == item.id)
                .and_then(|note| note.folder_id),
            _ => None,
        };
        let writable = self.loaded && self.writable && !self.busy();
        let new_note = self.tooltip("New note", "notes:new");
        let heading = div()
            .id("notes-heading")
            .flex()
            .flex_none()
            .items_center()
            .gap(px(2.))
            .h(px(44.))
            .pl(px(14.))
            .pr(px(8.))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .text_size(ui_text(14.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(theme.heading))
                            .child(t("Notes")),
                    )
                    .child(
                        div()
                            .px(px(7.))
                            .rounded_full()
                            .bg(rgb(theme.control))
                            .text_size(ui_text(11.))
                            .text_color(rgb(theme.muted))
                            .child(self.notes.len().to_string()),
                    ),
            )
            .child(
                icon_button("notes-import", "cloud-download", t("Import folder"), theme)
                    .on_click(cx.listener(|view, _, window, cx| view.import_folder(window, cx))),
            )
            .child(
                icon_button("notes-add-folder", "folder", t("New folder"), theme)
                    .when(!writable || self.folders.len() >= 100, |button| {
                        button.opacity(0.4)
                    })
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if view.folders.len() < 100 {
                            view.name_dialog(None, target, window, cx)
                        }
                    })),
            )
            .child(
                icon_button("notes-add", "plus", new_note, theme)
                    .when(!writable || self.notes.len() >= 200, |button| {
                        button.opacity(0.4)
                    })
                    .on_click(
                        cx.listener(move |view, _, window, cx| view.create(target, window, cx)),
                    ),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|view, event: &MouseDownEvent, _, cx| {
                    view.explorer.menu = Some((event.position, Menu::Items(Vec::new(), None)));
                    cx.notify();
                }),
            )
            .on_drop(cx.listener(|view, dragged: &Dragged, window, cx| {
                view.drop_items(dragged.0.clone(), None, window, cx)
            }));
        let focused = self
            .explorer
            .focused
            .filter(|_| self.explorer.focus.is_focused(window));
        let open_note = self.selected;
        let focused_at = self.explorer.focused_at.clone();
        let selection = self.explorer.selection.clone();
        let list = div()
            .id("notes-tree")
            .track_focus(&self.explorer.focus)
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.explorer.scroll)
            .on_drag_move(cx.listener(Self::scroll_drag))
            .px(px(8.))
            .pb(px(8.))
            .on_key_down(cx.listener(Self::tree_key))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|view, event: &MouseDownEvent, _, cx| {
                    view.explorer.menu = Some((event.position, Menu::Items(Vec::new(), None)));
                    cx.notify();
                }),
            )
            .on_drop(cx.listener(|view, dragged: &Dragged, window, cx| {
                view.drop_items(dragged.0.clone(), None, window, cx)
            }))
            .children(rows.iter().enumerate().map(|(index, row)| {
                let item = row.item;
                let folder = item.kind == Kind::Folder;
                let selected = selection.contains(&item);
                let open = self.explorer.expanded.contains(&item.id);
                let name: SharedString = if row.name.is_empty() {
                    t("Untitled note").into()
                } else {
                    row.name.clone().into()
                };
                let moving = if selected {
                    selection.clone()
                } else {
                    vec![item]
                };
                let target = if folder { Some(item.id) } else { row.parent };
                let parent = target;
                let ghost = name.clone();
                let current = !folder && open_note == Some(item.id);
                let count = if folder {
                    self.notes
                        .iter()
                        .filter(|note| note.folder_id == Some(item.id))
                        .count()
                } else {
                    0
                };
                list_row(("note-row", index), selected || current, theme)
                    .gap(px(6.))
                    .h(px(28.))
                    .mb(px(1.))
                    .pl(px(6. + 16. * row.depth as f32))
                    .pr(px(8.))
                    .relative()
                    .border_1()
                    .border_color(transparent_black())
                    .when(current, |row| {
                        row.font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(theme.heading))
                    })
                    .when(focused == Some(item), |row| {
                        let focused_at = focused_at.clone();
                        row.border_color(rgb(theme.accent)).child(
                            canvas(
                                move |bounds, _, _| focused_at.set(bounds.bottom_left()),
                                |_, _, _, _| {},
                            )
                            .absolute()
                            .inset_0(),
                        )
                    })
                    .child(
                        div()
                            .id(("note-icon", index))
                            .flex()
                            .flex_none()
                            .items_center()
                            .gap(px(6.))
                            .child(if folder {
                                icon(
                                    if open {
                                        "chevron-down"
                                    } else {
                                        "chevron-right"
                                    },
                                    11.,
                                    theme.muted,
                                )
                                .into_any_element()
                            } else {
                                div().w(px(11.)).into_any_element()
                            })
                            .child(icon(
                                if folder { "folder" } else { "file-text" },
                                14.,
                                if current { theme.accent } else { theme.muted },
                            ))
                            .on_click(cx.listener(move |view, _, window, cx| {
                                cx.stop_propagation();
                                view.choose(item, false, false, window, cx);
                                if folder {
                                    view.toggle_folder(item.id, cx);
                                }
                            })),
                    )
                    .child(div().flex_1().min_w_0().truncate().child(name))
                    .children((count > 0).then(|| {
                        div()
                            .flex_none()
                            .text_size(ui_text(11.))
                            .text_color(rgb(theme.muted))
                            .child(count.to_string())
                    }))
                    .on_click(cx.listener(move |view, event: &ClickEvent, window, cx| {
                        let modifiers = event.modifiers();
                        let plain = !modifiers.platform && !modifiers.shift;
                        view.choose(item, modifiers.platform, modifiers.shift, window, cx);
                        if folder && plain {
                            view.toggle_folder(item.id, cx);
                        } else if !folder && plain && event.click_count() == 2 {
                            view.name_dialog(Some(item), None, window, cx);
                        }
                    }))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |view, event: &MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            view.explorer.focused = Some(item);
                            window.focus(&view.explorer.focus, cx);
                            if !view.explorer.selection.contains(&item) {
                                view.explorer.selection = vec![item];
                            }
                            view.explorer.menu = Some((
                                event.position,
                                Menu::Items(view.explorer.selection.clone(), parent),
                            ));
                            cx.notify();
                        }),
                    )
                    .when(!searching && writable, |row| {
                        row.on_drag(Dragged(moving), move |_, _, _, cx| {
                            cx.new(|_| Ghost(ghost.clone(), theme))
                        })
                    })
                    .drag_over::<Dragged>(move |style, _, _, _| style.bg(rgb(theme.accent_soft)))
                    .on_drop(cx.listener(move |view, dragged: &Dragged, window, cx| {
                        cx.stop_propagation();
                        view.drop_items(dragged.0.clone(), target, window, cx)
                    }))
            }))
            .when(self.loaded && rows.is_empty(), |list| {
                list.child(
                    div()
                        .p(px(8.))
                        .text_color(rgb(theme.muted))
                        .child(if searching {
                            t("No matching notes")
                        } else {
                            t("No notes yet")
                        }),
                )
            });
        let count = self.explorer.selection.len();
        div()
            .relative()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(width))
            .min_h_0()
            .bg(rgb(theme.panel))
            .child(heading)
            .child(div().flex_none().px(px(8.)).pb(px(8.)).child(text_field(
                &self.search,
                t("Search notes"),
                Some("search"),
                Vec::new(),
                window,
                cx,
                theme,
            )))
            .child(list)
            .when(count > 1, |side| {
                side.child(
                    div()
                        .px(px(10.))
                        .py(px(4.))
                        .text_size(ui_text(11.))
                        .text_color(rgb(theme.muted))
                        .child(tf("{0} selected", &[&count.to_string()])),
                )
            })
    }

    pub(in crate::notes) fn sidebar_handle(
        &self,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        resize_handle(
            "notes-resize",
            Axis::Horizontal,
            HandleLine::Gap,
            self.resizing,
            theme,
        )
        .track_focus(&self.resize_focus)
        .on_key_down(cx.listener(|view, event: &KeyDownEvent, _, cx| {
            view.width = match event.keystroke.key.as_str() {
                "left" => view.width - 10.,
                "right" => view.width + 10.,
                "home" => 160.,
                "end" => SIDEBAR_MAX,
                _ => return,
            }
            .clamp(160., SIDEBAR_MAX);
            cx.stop_propagation();
            cx.notify();
        }))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|view, event: &MouseDownEvent, _, cx| {
                view.resizing = event.click_count < 2;
                if event.click_count == 2 {
                    view.width = SIDEBAR;
                }
                cx.notify();
            }),
        )
    }

    fn drop_items(
        &mut self,
        items: Vec<Item>,
        target: Option<i64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.explorer.drag_scroll = None;
        if self.visible
            && !self.busy()
            && self.dialog.is_none()
            && self.search.read(cx).value().trim().is_empty()
            && can_move(&items, target, &self.folders)
        {
            self.move_items(items, target, window, cx);
        }
    }
}
