use super::*;

impl NoteEditor {
    fn offset_to_utf16(&self, at: usize) -> usize {
        self.text[..at].encode_utf16().count()
    }

    fn offset_from_utf16(&self, at: usize) -> usize {
        let mut units = 0;
        for (index, character) in self.text.char_indices() {
            if units >= at {
                return index;
            }
            units += character.len_utf16();
        }
        self.text.len()
    }

    fn range_from_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_from_utf16(range.start)..self.offset_from_utf16(range.end)
    }

    fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_to_utf16(range.start)..self.offset_to_utf16(range.end)
    }
}

impl EntityInputHandler for NoteEditor {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        adjusted: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.range_from_utf16(&range);
        *adjusted = Some(self.range_to_utf16(&range));
        Some(self.text[range].to_owned())
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.range_to_utf16(&self.selection),
            reversed: self.reversed,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked.as_ref().map(|range| self.range_to_utf16(range))
    }

    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {
        self.marked = None;
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range
            .map(|range| self.range_from_utf16(&range))
            .or_else(|| self.marked.clone())
            .unwrap_or_else(|| self.selection.clone());
        let composing = self.marked.is_some();
        let cursor = range.start + text.len();
        if self.apply_edit(
            Edit {
                range,
                insert: text.to_owned(),
                select: cursor..cursor,
            },
            !composing,
            !composing,
            cx,
        ) {
            self.marked = None;
        }
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selected: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range
            .map(|range| self.range_from_utf16(&range))
            .or_else(|| self.marked.clone())
            .unwrap_or_else(|| self.selection.clone());
        let start = range.start;
        let inner = selected.map_or(text.len()..text.len(), |selected| {
            let byte = |units: usize| {
                let mut count = 0;
                for (index, character) in text.char_indices() {
                    if count >= units {
                        return index;
                    }
                    count += character.len_utf16();
                }
                text.len()
            };
            byte(selected.start)..byte(selected.end)
        });
        let composing = self.marked.is_some();
        let edit = Edit {
            range,
            insert: text.to_owned(),
            select: start + inner.start..start + inner.end,
        };
        // Only the first marked edit records the state before the composition.
        if self.apply_edit(edit, false, !composing, cx) {
            self.marked = (!text.is_empty()).then_some(start..start + text.len());
        }
    }

    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        element: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let at = self.offset_from_utf16(range.start);
        let rows = self.rows.borrow();
        let Some(row) = rows
            .iter()
            .find(|row| row.range.start <= at && at <= row.range.end)
        else {
            return Some(element);
        };
        let position = row
            .line
            .position_for_index(to_display(&row.segments, at), row.line_height)
            .unwrap_or_default();
        Some(Bounds::new(
            row.bounds.origin + position,
            size(px(1.), row.line_height),
        ))
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        self.hit(point).map(|at| self.offset_to_utf16(at))
    }
}
