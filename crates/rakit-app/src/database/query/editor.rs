use super::*;

fn selected_lines(sql: &str, selection: &Range<usize>) -> Range<usize> {
    let start = sql[..selection.start].rfind('\n').map_or(0, |at| at + 1);
    // A selection ending at the start of a line does not include that line.
    let last = if selection.is_empty() {
        selection.end
    } else {
        sql.floor_char_boundary(selection.end - 1)
    };
    let end = sql[last..].find('\n').map_or(sql.len(), |at| last + at + 1);
    start..end
}

fn split_line_end(text: &str) -> (&str, &str) {
    if let Some(body) = text.strip_suffix("\r\n") {
        (body, "\r\n")
    } else if let Some(body) = text.strip_suffix('\n') {
        (body, "\n")
    } else {
        (text, "")
    }
}

fn line_comments(
    sql: &str,
    selections: &[(Range<usize>, bool)],
) -> Vec<(Range<usize>, &'static str)> {
    let lines: BTreeSet<_> = selections
        .iter()
        .flat_map(|(selection, _)| {
            let range = selected_lines(sql, selection);
            let mut start = range.start;
            sql[range].split_inclusive('\n').filter_map(move |line| {
                let at = start;
                start += line.len();
                let trimmed = line.trim_start_matches([' ', '\t']);
                (!trimmed.trim().is_empty()).then_some((at, line.len() - trimmed.len()))
            })
        })
        .collect();
    let remove = lines
        .iter()
        .all(|(start, indent)| sql[start + indent..].starts_with("--"));
    let common = lines.iter().map(|(_, indent)| *indent).min().unwrap_or(0);
    lines
        .into_iter()
        .map(|(start, indent)| {
            if remove {
                let at = start + indent;
                let len = if sql[at..].starts_with("-- ") { 3 } else { 2 };
                (at..at + len, "")
            } else {
                let at = start + common;
                (at..at, "-- ")
            }
        })
        .collect()
}

impl DatabaseView {
    pub(in crate::database) fn find_in_sql_editor(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(id) = self.active else {
            return false;
        };
        let Some(query) = self.query(id) else {
            return false;
        };
        if !query.editor.focus_handle(cx).contains_focused(window, cx) {
            return false;
        }
        query
            .editor
            .update(cx, |editor, cx| editor.open_search(false, cx));
        true
    }

    pub(in crate::database) fn format_sql(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let format = match self.query_engine(id) {
            None => sql::format,
            Some(postgres::Engine::Postgres) => sql::format_postgres,
        };
        let Some(editor) = self.query(id).map(|query| query.editor.clone()) else {
            return;
        };
        let text = editor.read(cx).value();
        editor.focus_handle(cx).focus(window, cx);
        if text.trim().is_empty() {
            return;
        }
        if text.len() > MAX_QUERY_BYTES {
            return self.fail(id, "Unable to format SQL.", cx);
        }
        let Some(formatted) = format(&text) else {
            return self.fail(id, "Unable to format SQL.", cx);
        };
        if formatted.len() > MAX_QUERY_BYTES {
            return self.fail(id, "Unable to format SQL.", cx);
        }
        if formatted != text.as_ref() {
            let end = text.encode_utf16().count();
            editor.update(cx, |editor, cx| {
                let mut position = editor.text().offset_to_position(editor.cursor());
                editor.replace_text_in_range(Some(0..end), &formatted, window, cx);
                position.line = position
                    .line
                    .min(editor.text().lines_len().saturating_sub(1) as u32);
                let offset = editor.text().position_to_offset(&position);
                editor.set_selected_range(offset..offset, cx);
            });
        }
    }

    pub(super) fn delete_sql_to_line_edge(
        &self,
        id: u64,
        end: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(query) = self.query(id) else {
            return false;
        };
        let editor = query.editor.read(cx);
        if !editor.focus_handle(cx).is_focused(window)
            || editor.is_composing()
            || !editor.is_editable()
        {
            return false;
        }
        let text = editor.value();
        let selections: Vec<_> = editor
            .selections()
            .into_iter()
            .map(|(range, reversed)| {
                if !range.is_empty() {
                    return (range, reversed);
                }
                let cursor = range.start;
                if end {
                    let tail = &text[cursor..];
                    let length = tail.find('\n').unwrap_or(tail.len());
                    let line = &tail[..length];
                    let end = line.strip_suffix('\r').unwrap_or(line).len();
                    (cursor..cursor + end, false)
                } else {
                    let start = text[..cursor].rfind('\n').map_or(0, |newline| newline + 1);
                    (start..cursor, true)
                }
            })
            .collect();
        if selections.iter().any(|(range, _)| !range.is_empty()) {
            query.editor.clone().update(cx, |editor, cx| {
                editor.begin_undo_group();
                editor.set_selections(selections, cx);
                editor.replace("", window, cx);
                editor.end_undo_group();
            });
        }
        true
    }

    pub(super) fn rearrange_sql_lines(
        &self,
        id: u64,
        down: bool,
        duplicate: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(query) = self.query(id) else {
            return false;
        };
        let editor = query.editor.read(cx);
        if !editor.focus_handle(cx).is_focused(window)
            || editor.is_composing()
            || !editor.is_editable()
        {
            return false;
        }
        let selections = editor.selections();
        let [(selection, reversed)] = selections.as_slice() else {
            return false;
        };
        let sql = editor.value();
        let lines = selected_lines(&sql, selection);
        let (before, after, move_to) = if duplicate {
            let (body, ending) = split_line_end(&sql[lines.clone()]);
            let separator = if ending.is_empty() {
                if sql[..lines.start].ends_with("\r\n") {
                    "\r\n"
                } else {
                    "\n"
                }
            } else {
                ending
            };
            let replacement = format!("{body}{separator}{body}{ending}");
            let move_to = if down {
                lines.start + body.len() + separator.len()
            } else {
                lines.start
            };
            (lines.clone(), replacement, move_to)
        } else {
            let (left, right) = if down {
                if lines.end == sql.len() {
                    return true;
                }
                let next = selected_lines(&sql, &(lines.end..lines.end));
                (lines.clone(), next)
            } else {
                if lines.start == 0 {
                    return true;
                }
                let previous = sql[..lines.start].rfind('\n').unwrap_or(0);
                let previous = selected_lines(&sql, &(previous..previous));
                (previous, lines.clone())
            };
            let (left_body, separator) = split_line_end(&sql[left.clone()]);
            let (right_body, ending) = split_line_end(&sql[right.clone()]);
            let replacement = format!("{right_body}{separator}{left_body}{ending}");
            let move_to = if down {
                left.start + right_body.len() + separator.len()
            } else {
                left.start
            };
            (left.start..right.end, replacement, move_to)
        };
        if duplicate && sql.len() - before.len() + after.len() > MAX_QUERY_BYTES {
            return true;
        }
        let range =
            sql[..before.start].encode_utf16().count()..sql[..before.end].encode_utf16().count();
        let limit = before.start + after.len();
        let span = (move_to + selection.start - lines.start).min(limit)
            ..(move_to + selection.end - lines.start).min(limit);
        query.editor.clone().update(cx, |editor, cx| {
            editor.begin_undo_group();
            editor.replace_text_in_range(Some(range), &after, window, cx);
            editor.set_selected_range_with_direction(span, *reversed, cx);
            editor.end_undo_group();
        });
        true
    }

    pub(super) fn edit_sql_lines(
        &self,
        id: u64,
        comment: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(query) = self.query(id) else {
            return false;
        };
        let editor = query.editor.read(cx);
        if !editor.focus_handle(cx).is_focused(window)
            || editor.is_composing()
            || !editor.is_editable()
        {
            return false;
        }
        let sql = editor.value();
        let mut selections = editor.selections();
        if !comment {
            for (selection, _) in &mut selections {
                let mut range = selected_lines(&sql, selection);
                if range.end == sql.len() && !sql[range.clone()].ends_with('\n') && range.start > 0
                {
                    range.start -= if sql[..range.start].ends_with("\r\n") {
                        2
                    } else {
                        1
                    };
                }
                *selection = range;
            }
            if selections.iter().any(|(range, _)| !range.is_empty()) {
                query.editor.clone().update(cx, |editor, cx| {
                    editor.begin_undo_group();
                    editor.set_selections(selections, cx);
                    editor.replace("", window, cx);
                    editor.end_undo_group();
                });
            }
            return true;
        }
        let edits = line_comments(&sql, &selections);
        if edits.is_empty() {
            return true;
        }
        let mut changed = String::new();
        let mut copied = 0;
        for (range, replacement) in &edits {
            changed.push_str(&sql[copied..range.start]);
            changed.push_str(replacement);
            copied = range.end;
        }
        changed.push_str(&sql[copied..]);
        if changed.len() > MAX_QUERY_BYTES && changed.len() > sql.len() {
            return true;
        }
        let translate = |offset: usize| {
            let mut updated = offset;
            for (range, replacement) in edits.iter().take_while(|(range, _)| range.start <= offset)
            {
                updated += replacement.len();
                updated -= offset.min(range.end) - range.start;
            }
            updated
        };
        for (selection, _) in &mut selections {
            *selection = translate(selection.start)..translate(selection.end);
        }
        query.editor.clone().update(cx, |editor, cx| {
            editor.begin_undo_group();
            editor.replace_text_in_range(Some(0..sql.encode_utf16().count()), &changed, window, cx);
            editor.set_selections(selections, cx);
            editor.end_undo_group();
        });
        true
    }

    pub(super) fn toggle_sql_tab_focus(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(query) = self.query_mut(id) else {
            return false;
        };
        if !query.editor.focus_handle(cx).is_focused(window) || query.editor.read(cx).is_composing()
        {
            return false;
        }
        query.tab_moves_focus = !query.tab_moves_focus;
        query.completion.templates.clear();
        query
            .editor
            .update(cx, |editor, cx| editor.dismiss_lsp_overlays(cx));
        let message = if query.tab_moves_focus {
            "Tab moves focus"
        } else {
            "Tab indents SQL"
        };
        self.toast(message, window, cx);
        true
    }

    pub(super) fn template_tab(
        &self,
        id: u64,
        backwards: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(query) = self.query(id) else { return };
        if query.tab_moves_focus
            && query.editor.focus_handle(cx).is_focused(window)
            && !query.editor.read(cx).is_composing()
        {
            cx.stop_propagation();
            if backwards {
                window.focus_prev(cx);
            } else {
                window.focus_next(cx);
            }
            return;
        }
        let handled = query.editor.update(cx, |editor, cx| {
            if !editor.focus_handle(cx).is_focused(window) {
                return false;
            }
            if !backwards && editor.completion_menu_state().open {
                return editor.route_overlay_action(
                    Box::new(Enter {
                        secondary: false,
                        shift: false,
                    }),
                    window,
                    cx,
                );
            }
            query.completion.templates.step(editor, backwards, cx)
        });
        if handled {
            cx.stop_propagation();
        }
    }
}
