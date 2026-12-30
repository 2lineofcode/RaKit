use super::*;

const LINE: f32 = 17.;
const PADDING: f32 = 12.;
/// What the editor leaves for the result below it.
const RESULT: f32 = 230.;

/// The drag payload of the editor's resize handle.
struct EditorDivider {
    tab: u64,
}

impl DatabaseView {
    /// Toolbar, editor, resize handle, and whatever the last run left.
    pub(in crate::database) fn query_pane(
        &self,
        id: u64,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        let pane = div()
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .min_w_0();
        let Some(query) = self.query(id) else {
            return pane;
        };
        let embedded = matches!(
            self.tabs.iter().find(|tab| tab.id == id),
            Some(Tab {
                content: Content::Table(_),
                ..
            })
        );
        let editor = query.editor.clone();
        let state = editor.read(cx);
        let lines = state.value().split('\n').count().clamp(1, 10);
        let line = state.line_height().map_or(LINE, f32::from);
        let min = if embedded { line + PADDING } else { 64. };
        let room = query.pane_height.get();
        // Below the 39px toolbar, keep the result's header and some rows.
        let max = (room - RESULT - 39.).max(min);
        let max = if embedded {
            max.min(line * 10. + PADDING)
        } else {
            max
        };
        let automatic = if embedded {
            (state.content_height_f64() as f32).max(lines as f32 * line + PADDING)
        } else {
            room * 0.32
        };
        let preferred = query.height.unwrap_or(automatic).clamp(min, max);
        let pane_height = query.pane_height.clone();
        let measure = canvas(
            move |bounds, window, _| {
                let height = f32::from(bounds.size.height);
                if pane_height.replace(height) != height {
                    window.request_animation_frame();
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .inset_0();
        let pane = pane.child(measure);
        let measure_editor = editor.clone();
        let input = div()
            .flex_none()
            .min_h(px(min.min(64.)))
            .font_family("Menlo")
            .text_size(ui_text(12.))
            .h(px(preferred))
            .child(crate::ui::scale_rem(
                // GPUI Kit uses 0.875 rem for its completion rows.
                12. / 14.,
                Editor::new(&editor)
                    .appearance(false)
                    .bordered(false)
                    .h(relative(1.)),
            ))
            .when(embedded && query.height.is_none(), |input| {
                input.on_children_prepainted(move |_, window, cx| {
                    let measured = measure_editor.read(cx).content_height_f64() as f32;
                    let next = measured.max(lines as f32 * line + PADDING).clamp(min, max);
                    if (next - preferred).abs() > 0.5 {
                        window.request_animation_frame();
                    }
                })
            });
        let divider = resize_handle(
            "database-editor-divider",
            Axis::Vertical,
            HandleLine::Middle,
            false,
            theme,
        )
        .track_focus(&query.divider_focus)
        .tab_index(0)
        .aria_label(t("Resize SQL editor"))
        .on_click(cx.listener(move |view, event: &ClickEvent, window, cx| {
            if let Some(query) = view.query_mut(id) {
                query.divider_focus.focus(window, cx);
                if event.click_count() == 2 {
                    query.height = None;
                    cx.notify();
                }
            }
        }))
        .on_key_down(cx.listener(move |view, event: &KeyDownEvent, _, cx| {
            let key = &event.keystroke;
            if key.modifiers.platform || key.modifiers.alt || key.modifiers.control {
                return;
            }
            let height = match key.key.as_str() {
                "up" => preferred - 10.,
                "down" => preferred + 10.,
                "home" => min,
                "end" => max,
                _ => return,
            };
            if let Some(query) = view.query_mut(id) {
                query.height = Some(height.clamp(min, max));
                cx.stop_propagation();
                cx.notify();
            }
        }))
        .w_full()
        .on_drag(EditorDivider { tab: id }, |_, _, _, cx| cx.new(|_| Empty));
        let status = |text: String| {
            div()
                .mx(px(12.))
                .my(px(8.))
                .text_size(ui_text(11.))
                .text_color(rgb(theme.muted))
                .child(text)
        };
        let error = self
            .tabs
            .iter()
            .find(|tab| tab.id == id)
            .and_then(|tab| tab.error);
        pane.on_drag_move(
            cx.listener(move |view, event: &DragMoveEvent<EditorDivider>, _, cx| {
                if event.drag(cx).tab != id {
                    return;
                }
                // Below the 39px toolbar, leaving room for the results.
                let y = f32::from(event.event.position.y - event.bounds.top()) - 39.;
                if let Some(query) = view.query_mut(id) {
                    query.height = Some(y.clamp(min, max));
                    cx.notify();
                }
            }),
        )
        .capture_action(cx.listener(move |view, _: &Paste, window, cx| {
            let Some(query) = view.query(id) else {
                return;
            };
            let editor = query.editor.read(cx);
            if !query.editor.focus_handle(cx).is_focused(window) {
                return;
            }
            let Some(text) = cx
                .read_from_clipboard()
                .and_then(|clipboard| clipboard.text())
            else {
                return;
            };
            let selections = editor.selections();
            let removed: usize = selections.iter().map(|(range, _)| range.len()).sum();
            let lines = text.split_terminator('\n');
            let inserted = if selections.len() > 1 && lines.clone().count() == selections.len() {
                lines
                    .map(|line| line.strip_suffix('\r').unwrap_or(line).len())
                    .sum()
            } else {
                text.len().saturating_mul(selections.len())
            };
            if inserted >= removed
                && editor.text().len().saturating_add(inserted - removed) > MAX_QUERY_BYTES
            {
                cx.stop_propagation();
            }
        }))
        // Taken before the editor, so no newline is typed first.
        .capture_action(cx.listener(move |view, action: &Enter, window, cx| {
            if action.secondary
                && !action.shift
                && view
                    .query(id)
                    .is_some_and(|query| query.editor.focus_handle(cx).is_focused(window))
            {
                cx.stop_propagation();
                view.run_shortcut(id, window, cx);
            }
        }))
        .capture_action(
            cx.listener(move |view, _: &DeleteToBeginningOfLine, window, cx| {
                if view.delete_sql_to_line_edge(id, false, window, cx) {
                    cx.stop_propagation();
                }
            }),
        )
        .capture_action(cx.listener(move |view, _: &DeleteToEndOfLine, window, cx| {
            if view.delete_sql_to_line_edge(id, true, window, cx) {
                cx.stop_propagation();
            }
        }))
        .capture_action(cx.listener(move |view, _: &IndentInline, window, cx| {
            view.template_tab(id, false, window, cx);
        }))
        .capture_action(cx.listener(move |view, _: &OutdentInline, window, cx| {
            view.template_tab(id, true, window, cx);
        }))
        .capture_key_down(cx.listener(move |view, event: &KeyDownEvent, window, cx| {
            let key = &event.keystroke;
            if key.key.eq_ignore_ascii_case("m")
                && key.modifiers.control
                && key.modifiers.shift
                && !key.modifiers.alt
                && !key.modifiers.platform
                && !event.is_held
                && view.toggle_sql_tab_focus(id, window, cx)
            {
                cx.stop_propagation();
                return;
            }
            if key.modifiers.alt
                && !key.modifiers.platform
                && !key.modifiers.control
                && matches!(key.key.as_str(), "up" | "down")
                && view.rearrange_sql_lines(id, key.key == "down", key.modifiers.shift, window, cx)
            {
                cx.stop_propagation();
                return;
            }
            if key.modifiers.platform && !key.modifiers.alt && !key.modifiers.control {
                let comment = key.key == "/" && !key.modifiers.shift;
                let delete_line = key.key == "k" && key.modifiers.shift;
                if (comment || delete_line) && view.edit_sql_lines(id, comment, window, cx) {
                    cx.stop_propagation();
                    return;
                }
            }
            if key.key == "escape"
                && let Some(query) = view.query(id)
            {
                query.completion.templates.clear();
            }
            if key.key == "space"
                && key.modifiers.control
                && !key.modifiers.platform
                && !key.modifiers.shift
                && !key.modifiers.alt
                && let Some(query) = view.query(id)
                && query.editor.focus_handle(cx).is_focused(window)
            {
                let editor = query.editor.clone();
                cx.stop_propagation();
                editor.update(cx, |editor, cx| editor.show_completions(window, cx));
                return;
            }
            if !embedded
                && key.key == "s"
                && key.modifiers.platform
                && !key.modifiers.shift
                && !key.modifiers.alt
                && !key.modifiers.control
            {
                cx.stop_propagation();
                view.query_save_shortcut(id, window, cx);
            }
        }))
        // A table tab shows these actions in its header row.
        .children((!embedded).then(|| self.query_toolbar(id, theme, cx)))
        .child(input)
        .child(divider)
        .children(query.running.as_ref().map(|flag| {
            status(
                t(if flag.load(Ordering::Relaxed) {
                    "Canceling query…"
                } else {
                    "Running query…"
                })
                .to_owned(),
            )
        }))
        .children(
            error.map(|error| {
                status(rakit_core::i18n::translate(error)).text_color(rgb(theme.error))
            }),
        )
        .children(
            query
                .file
                .as_ref()
                .and_then(|file| file.error.as_ref())
                .map(|error| {
                    status(rakit_core::i18n::translate(error)).text_color(rgb(theme.error))
                }),
        )
        .children(query.note.clone().map(status))
    }
}
