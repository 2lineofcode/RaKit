use super::*;

const ROW: f32 = 32.;

struct DragPreview {
    label: String,
    theme: Theme,
}

impl Render for DragPreview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(px(10.))
            .py(px(4.))
            .rounded(px(6.))
            .bg(rgb(self.theme.raised))
            .text_color(rgb(self.theme.text))
            .text_size(ui_text(12.))
            .child(self.label.clone())
    }
}

impl SftpView {
    pub(super) fn column_headers(
        &self,
        index: usize,
        modified: bool,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let panel = &self.panels[index];
        let column = |id: &'static str, sort: Sort, label: &'static str, cx: &mut Context<Self>| {
            let mark = match (panel.sort == sort, panel.descending) {
                (false, _) => "",
                (true, false) => " ↑",
                (true, true) => " ↓",
            };
            div()
                .id((id, index))
                .role(Role::ColumnHeader)
                .aria_label(t(label))
                .aria_column_index(match sort {
                    Sort::Name => 0,
                    Sort::Size => 1,
                    Sort::Modified => 2,
                })
                .tab_index(0)
                .px(px(8.))
                .border_1()
                .border_color(transparent_black())
                .focus_visible(move |item| item.border_color(rgb(theme.accent)))
                .cursor_pointer()
                .text_color(rgb(theme.muted))
                .child(format!("{}{mark}", t(label)))
                .on_click(cx.listener(move |view, _, _, cx| view.sort_by(index, sort, cx)))
        };
        div()
            .id(("sftp-file-header", index))
            .role(Role::Row)
            .aria_row_index(0)
            .flex_none()
            .flex()
            .items_center()
            .h(px(28.))
            .px(px(6.))
            .mb(px(4.))
            .font_weight(FontWeight::MEDIUM)
            .border_b_1()
            .border_color(rgb(theme.line))
            .text_size(ui_text(11.))
            .child(column("sftp-sort-name", Sort::Name, "Name", cx).flex_1())
            .child(
                column("sftp-sort-size", Sort::Size, "Size", cx)
                    .w(px(84.))
                    .flex()
                    .justify_end(),
            )
            .when(modified, |header| {
                header
                    .child(column("sftp-sort-modified", Sort::Modified, "Modified", cx).w(px(104.)))
            })
    }

    pub(super) fn render_row(
        &self,
        (index, row): (usize, usize),
        modified: bool,
        active: bool,
        selected_items: Option<&Rc<Vec<String>>>,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let panel = &self.panels[index];
        let entry = panel
            .directory
            .as_ref()
            .zip(panel.rows.get(row))
            .map(|(directory, &i)| &directory.entries[i]);
        let Some(entry) = entry else {
            return div().h(px(ROW)).into_any_element();
        };
        let name = entry.name.clone();
        let selected = panel.selected.contains(&name);
        let cursor = active && panel.cursor.as_ref() == Some(&name);
        let folder = entry.kind == "folder";
        let drag = if self.panel_busy(index)
            || !self.connected()
            || !matches!(entry.kind.as_str(), "file" | "folder")
        {
            None
        } else {
            let names = if selected {
                selected_items.cloned()
            } else {
                Some(Rc::new(vec![name.clone()]))
            };
            names.map(|names| FileDrag {
                panel: index,
                revision: self.gesture_revision,
                names,
            })
        };
        let label = if entry.kind == "link" {
            format!("{name} ↗")
        } else {
            name.clone()
        };
        let view = cx.entity().downgrade();
        let click = name.clone();
        let menu = name.clone();
        let target = name.clone();
        let line = crate::ui::list_row(("sftp-row", row), selected, theme)
            .role(Role::Row)
            .aria_row_index(row + 1)
            .aria_selected(selected)
            .when(cursor, |item| item.aria_active_descendant())
            .w_full()
            .h(px(ROW - 2.))
            .border_1()
            .border_color(transparent_black())
            .text_size(ui_text(12.))
            .text_color(rgb(theme.muted))
            .when(selected, |item| {
                item.bg(rgb(if active {
                    theme.accent_soft
                } else {
                    theme.raised
                }))
            })
            .when(cursor, |item| item.border_color(rgb(theme.accent)))
            .child(
                div()
                    .id("name")
                    .role(Role::GridCell)
                    .aria_column_index(0)
                    .aria_label(label.clone())
                    .flex_1()
                    .min_w_0()
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .text_color(rgb(if name.starts_with('.') {
                        theme.muted
                    } else {
                        theme.text
                    }))
                    .child(if folder {
                        icon("folder", 16., theme.accent)
                    } else {
                        icon("file", 16., theme.secondary)
                    })
                    .child(div().truncate().child(label)),
            )
            .child(
                div()
                    .id("size")
                    .role(Role::GridCell)
                    .aria_column_index(1)
                    .w(px(84.))
                    .flex_none()
                    .px(px(8.))
                    .flex()
                    .justify_end()
                    .child(if folder {
                        "—".into()
                    } else {
                        model::size(entry.size)
                    }),
            )
            .when(modified, |item| {
                item.child(
                    div()
                        .id("modified")
                        .role(Role::GridCell)
                        .aria_column_index(2)
                        .w(px(104.))
                        .flex_none()
                        .px(px(8.))
                        .truncate()
                        .child(model::date(entry.modified)),
                )
            })
            .on_click(cx.listener(move |view, event: &ClickEvent, window, cx| {
                cx.stop_propagation();
                let modifiers = event.modifiers();
                view.panels[index].list.focus(window, cx);
                view.choose(
                    index,
                    &click,
                    modifiers.platform || modifiers.control,
                    modifiers.shift,
                );
                if event.click_count() == 2 {
                    view.open_entry(index, &click, window, cx);
                }
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |view, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    view.open_menu(index, event.position, Some(&menu), false, window, cx)
                }),
            )
            .when_some(drag, |item, drag| {
                item.on_drag(drag, move |drag, _, _, cx| {
                    let _ = view.update(cx, |view, cx| {
                        view.panels[drag.panel].selected = drag.names.iter().cloned().collect();
                        cx.notify();
                    });
                    let label = match drag.names.as_slice() {
                        [name] => name.clone(),
                        names => tf("{0} items", &[&names.len().to_string()]),
                    };
                    cx.new(|_| DragPreview { label, theme })
                })
            })
            .when(folder, |item| {
                item.drag_over::<FileDrag>(move |item, drag, _, _| {
                    if drag.panel != index {
                        item.border_color(rgb(theme.accent))
                            .bg(rgb(theme.accent_soft))
                    } else {
                        item
                    }
                })
                .on_drop(cx.listener(move |view, drag: &FileDrag, window, cx| {
                    view.drop_files(index, drag, Some(&target), window, cx)
                }))
            });
        // The list measures whole rows, so the gap between them is inside.
        div()
            .h(px(ROW))
            .w_full()
            .px(px(6.))
            .py(px(1.))
            .child(line)
            .into_any_element()
    }
}
