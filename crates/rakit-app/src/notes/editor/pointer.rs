use super::*;

impl NoteEditor {
    /// The source offset under a window position.
    pub(super) fn hit(&self, position: Point<Pixels>) -> Option<usize> {
        let rows = self.rows.borrow();
        let row = rows
            .iter()
            .find(|row| position.y < row.bounds.bottom())
            .or_else(|| rows.last())?;
        Some(index_at(row, position - row.bounds.origin))
    }

    /// A click on a task's box toggles it without opening the line.
    fn toggle_task(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) -> bool {
        let range = {
            let rows = self.rows.borrow();
            let found = rows.iter().find_map(|row| {
                if !row.bounds.contains(&position) {
                    return None;
                }
                let local = position - row.bounds.origin;
                row.segments
                    .iter()
                    .find(|segment| {
                        matches!(segment.with, Some(Replace::Task(_)))
                            && row
                                .line
                                .position_for_index(segment.display.end, row.line_height)
                                .is_some_and(|end| {
                                    local.x <= end.x && local.y <= end.y + row.line_height
                                })
                    })
                    .map(|segment| segment.source.clone())
            });
            match found {
                Some(range) => range,
                None => return false,
            }
        };
        let Some(open) = self.text[range.clone()].find('[') else {
            return false;
        };
        let at = range.start + open + 1;
        let done = !self.text[at..].starts_with(' ');
        let select = self.selection.clone();
        self.edit(
            Edit {
                range: at..at + 1,
                insert: if done { " " } else { "x" }.into(),
                select,
            },
            false,
            cx,
        );
        true
    }

    pub(super) fn mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus, cx);
        self.table.close();
        self.goal = None;
        let right = event.button == MouseButton::Right;
        if !right && self.live && self.toggle_task(event.position, cx) {
            return;
        }
        let Some(at) = self.hit(event.position) else {
            return;
        };
        if right {
            // A click inside the selection keeps it.
            if self.selection.is_empty() || at < self.selection.start || at > self.selection.end {
                self.move_to(at, cx);
            }
            cx.emit(Event::Menu(event.position));
            return;
        }
        if self.live
            && !event.modifiers.shift
            && event.click_count == 1
            && let Some(link) = self.document.wiki.iter().find(|link| link.contains(&at))
        {
            cx.emit(Event::Follow(
                self.text[link.start + 2..link.end - 2].trim().to_owned(),
            ));
            return;
        }
        match event.click_count {
            1 => {
                if event.modifiers.shift {
                    self.select_to(at, cx);
                } else {
                    self.move_to(at, cx);
                }
                self.selecting = true;
            }
            2 => {
                let word = |c: char| c.is_alphanumeric() || c == '_';
                let start = self.text[..at].trim_end_matches(word).len();
                let end = self.text.len() - self.text[at..].trim_start_matches(word).len();
                self.selection = start..end;
                self.reversed = false;
                cx.notify();
            }
            _ => {
                self.selection =
                    document::line_start(&self.text, at)..document::line_end(&self.text, at);
                self.reversed = false;
                cx.notify();
            }
        }
    }
}
