use super::*;

impl NoteEditor {
    /// The single path that changes the text.
    pub fn edit(&mut self, edit: Edit, typed: bool, cx: &mut Context<Self>) -> bool {
        if self.apply_edit(edit, typed, true, cx) {
            self.marked = None;
            true
        } else {
            false
        }
    }

    pub(super) fn apply_edit(
        &mut self,
        edit: Edit,
        typed: bool,
        record_undo: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.read_only {
            return false;
        }
        let size = self.text.len() - edit.range.len() + edit.insert.len();
        if size > LIMIT || edit.insert.contains('\0') {
            cx.emit(Event::TooLarge);
            return false;
        }
        let joins = typed && self.typing == Some(edit.range.start) && edit.range.is_empty();
        if record_undo && !joins {
            self.undo.push((self.text.clone(), self.selection.clone()));
            if self.undo.len() > UNDO_LIMIT {
                self.undo.remove(0);
            }
        }
        self.redo.clear();
        self.typing = (typed && !edit.insert.ends_with([' ', '\n']))
            .then_some(edit.range.start + edit.insert.len());
        self.text.replace_range(edit.range, &edit.insert);
        self.selection = edit.select;
        self.reversed = false;
        self.changed(cx);
        true
    }

    fn changed(&mut self, cx: &mut Context<Self>) {
        self.document = Document::parse(&self.text);
        self.goal = None;
        self.reveal = true;
        self.blink = false;
        cx.emit(Event::Changed(self.text.clone()));
        cx.notify();
    }

    pub(super) fn insert(&mut self, range: Range<usize>, insert: &str, cx: &mut Context<Self>) {
        let cursor = range.start + insert.len();
        self.edit(
            Edit {
                range,
                insert: insert.to_owned(),
                select: cursor..cursor,
            },
            true,
            cx,
        );
    }

    pub(super) fn history(&mut self, redo: bool, cx: &mut Context<Self>) {
        if self.read_only {
            return;
        }
        let (from, to) = if redo {
            (&mut self.redo, &mut self.undo)
        } else {
            (&mut self.undo, &mut self.redo)
        };
        let Some((text, selection)) = from.pop() else {
            return;
        };
        to.push((
            std::mem::replace(&mut self.text, text),
            std::mem::replace(&mut self.selection, selection),
        ));
        self.reversed = false;
        self.typing = None;
        self.marked = None;
        self.table.close();
        self.changed(cx);
    }

    pub fn command(&mut self, action: document::Action, cx: &mut Context<Self>) {
        let edit = document::apply(&self.text, self.selection.clone(), action);
        self.edit(edit, false, cx);
    }

    pub fn cut(&mut self, cx: &mut Context<Self>) {
        self.copy(cx);
        if !self.selection.is_empty() {
            self.insert(self.selection.clone(), "", cx);
        }
    }

    pub fn copy(&mut self, cx: &mut Context<Self>) {
        if !self.selection.is_empty() {
            let text = self.text[self.selection.clone()].to_owned();
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    pub fn paste_clipboard(&mut self, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            self.insert(self.selection.clone(), &text.replace("\r\n", "\n"), cx);
        }
    }

    pub fn select_all(&mut self, cx: &mut Context<Self>) {
        self.selection = 0..self.text.len();
        self.reversed = false;
        cx.notify();
    }
}
