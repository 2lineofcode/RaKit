use super::*;

/// The `Position` of a byte offset, for moving the cursor there.
fn position(text: &str, offset: usize) -> Position {
    let before = text.get(..offset).unwrap_or(text);
    Position::new(before.matches('\n').count() as u32, 0)
}

impl GitPanel {
    pub(super) fn build_editors(
        &mut self,
        key: &(String, String),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(index) = self.resolvers.iter().position(|r| r.key == *key) else {
            return;
        };
        let name = key.1.rsplit('/').next().unwrap_or(&key.1);
        let language = crate::preview::language(name);
        let conflict = self.resolvers[index].conflict.clone();
        let mut editor = |text: &str, cx: &mut Context<Self>| {
            let editor = cx.new(|cx| {
                EditorState::new(window, cx)
                    .language(language)
                    .line_number(true)
                    .soft_wrap(false)
                    .cursor_surrounding_lines(Some(4))
                    .searchable(true)
            });
            editor.update(cx, |editor, cx| {
                editor.set_value(text.to_owned(), window, cx)
            });
            let marks = editor.update(cx, |editor, cx| {
                editor.create_range_decorations_collection(Vec::new(), cx)
            });
            (editor, marks)
        };
        let mut editors: [Option<Entity<EditorState>>; 4] = Default::default();
        let mut marks: [Option<RangeDecorationCollection>; 4] = Default::default();
        for side in 0..3 {
            if let Version::Text(text) = &conflict.versions[side] {
                let (state, collection) = editor(text, cx);
                (editors[side], marks[side]) = (Some(state), Some(collection));
            }
        }
        let mut edits = None;
        if conflict.form == Form::Text {
            let (state, collection) = editor(&self.resolvers[index].document.text, cx);
            let owner = key.clone();
            edits = Some(cx.subscribe(&state, move |panel, editor, event, cx| {
                panel.result_edited(&owner, &editor, event, cx)
            }));
            (editors[RESULT], marks[RESULT]) = (Some(state), Some(collection));
        }
        let resolver = &mut self.resolvers[index];
        resolver.editors = editors;
        resolver.marks = marks;
        resolver._edits = edits;
        self.show_compare(cx);
        self.go_to_conflict(0, window, cx);
    }

    /// Keep the conflicts in step with typing, undo and redo.
    fn result_edited(
        &mut self,
        key: &(String, String),
        editor: &Entity<EditorState>,
        event: &InputEditsEvent,
        cx: &mut Context<Self>,
    ) {
        let theme = Prefs::get(cx).theme;
        let value = editor.read(cx).value();
        let Some(resolver) = self.resolvers.iter_mut().find(|r| r.key == *key) else {
            return;
        };
        let document = &mut resolver.document;
        // Accept and Reset already changed the document.
        if document.text != *value {
            for (edit, after) in event.edits() {
                let new = after.slice(edit.start_byte..edit.new_end_byte).to_string();
                if !document.edit(edit.start_byte, edit.old_end_byte, &new) {
                    break;
                }
            }
            if document.text != *value {
                let regions = git::conflict_text::marked(&value).unwrap_or_default();
                document.load(&Document::new(value.to_string(), regions));
            }
        }
        resolver.mark(theme, cx);
        cx.notify();
    }

    /// Show current against incoming in the diff viewer, when that tab is open.
    pub(super) fn show_compare(&mut self, cx: &mut Context<Self>) {
        let Some(resolver) = self.resolver() else {
            return;
        };
        if !resolver.compare {
            cx.notify();
            return;
        }
        let conflict = resolver.conflict.clone();
        self.read(
            cx,
            move |_, stop| conflict::compare(&conflict, stop),
            |panel, text: String, cx| {
                panel.show_diff(&text, cx);
                // The comparison already holds both files whole.
                panel.whole = true;
                let rows = panel.rows.as_ref().as_deref().unwrap_or_default();
                panel.diff = Arc::new(crate::git::diff_view::Doc::new(rows, true));
            },
        );
    }

    fn go_to_conflict(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let theme = Prefs::get(cx).theme;
        let focus = self.focus.clone();
        let Some(resolver) = self.resolver_mut() else {
            return;
        };
        let count = resolver.document.regions.len();
        resolver.current = index.min(count.saturating_sub(1));
        let current = resolver.current;
        resolver.mark(theme, cx);
        for side in 0..3 {
            if let (Some(editor), Some(Some(place)), Version::Text(text)) = (
                &resolver.editors[side],
                resolver.places[side].get(current),
                &resolver.conflict.versions[side],
            ) {
                let at = position(text, place.start);
                editor.update(cx, |editor, cx| editor.set_cursor_position(at, window, cx));
            }
        }
        // The result goes last, so it keeps the focus.
        match (
            &resolver.editors[RESULT],
            resolver.document.regions.get(current),
        ) {
            (Some(editor), Some(region)) => {
                let at = position(&resolver.document.text, region.range.start);
                editor.update(cx, |editor, cx| editor.set_cursor_position(at, window, cx));
            }
            _ => focus.focus(window, cx),
        }
        cx.notify();
    }

    pub(super) fn step_conflict(
        &mut self,
        forward: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(resolver) = self.resolver() else {
            return;
        };
        let count = resolver.document.regions.len();
        if count == 0 {
            return;
        }
        let step = if forward { 1 } else { count - 1 };
        self.go_to_conflict((resolver.current + step) % count, window, cx);
    }

    /// Put `new` in place of the current conflict, as one undo step.
    pub(super) fn change_region(
        &mut self,
        new: Option<Choice>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let theme = Prefs::get(cx).theme;
        let busy = self.busy;
        let Some(resolver) = self.resolver_mut() else {
            return;
        };
        let current = resolver.current;
        let (Some(editor), Some(region), false) = (
            resolver.editors[RESULT].clone(),
            resolver.document.regions.get(current),
            busy,
        ) else {
            return;
        };
        let new = match new {
            Some(choice) => region.block.replacement(choice),
            None => region.block.text.clone(),
        };
        let Some(old) = resolver.document.replace(current, &new) else {
            return;
        };
        editor.update(cx, |editor, cx| {
            editor.set_selections(vec![(old, false)], cx);
            editor.replace(new, window, cx);
            editor.focus(window, cx);
        });
        resolver.mark(theme, cx);
        cx.notify();
    }

    /// Replace the edited file's text with the merge of the three versions.
    pub(super) fn start_over(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(resolver) = self.resolver_mut() else {
            return;
        };
        let (Some(editor), Some(rebuilt)) = (
            resolver.editors[RESULT].clone(),
            resolver.conflict.rebuilt.clone(),
        ) else {
            return;
        };
        let length = resolver.document.text.len();
        resolver.document.load(&rebuilt);
        editor.update(cx, |editor, cx| {
            editor.set_selections(vec![(0..length, false)], cx);
            editor.replace(rebuilt.text.clone(), window, cx);
        });
        self.go_to_conflict(0, window, cx);
    }

    pub(super) fn history(&mut self, undo: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.resolver().and_then(|r| r.editors[RESULT].clone()) else {
            return;
        };
        editor.focus_handle(cx).focus(window, cx);
        let action: Box<dyn Action> = if undo { Box::new(Undo) } else { Box::new(Redo) };
        // The editor takes the action once it holds the focus.
        window.defer(cx, move |window, cx| window.dispatch_action(action, cx));
    }
}

impl Resolver {
    /// Color every conflict, the current one stronger.
    fn mark(&self, theme: Theme, cx: &mut App) {
        let fill = |range: Range<usize>, color: u32, current: bool| {
            let alpha = if current { 0x40 } else { 0x1c };
            RangeDecoration::new(range)
                .with_style(RangeDecorationStyle::Fill)
                .with_color(rgba((color << 8) | alpha).into())
        };
        for side in 0..3 {
            let color = [theme.muted, theme.accent, theme.success][side];
            if let Some(marks) = &self.marks[side] {
                let ranges = self.places[side]
                    .iter()
                    .enumerate()
                    .filter_map(|(index, place)| {
                        Some(fill(place.clone()?, color, index == self.current))
                    })
                    .collect();
                marks.set(ranges, cx);
            }
        }
        if let Some(marks) = &self.marks[RESULT] {
            let ranges = self
                .document
                .regions
                .iter()
                .enumerate()
                .map(|(index, region)| {
                    let color = match self.document.status(index) {
                        Some(Status::Unresolved) => theme.warning,
                        _ => theme.success,
                    };
                    fill(region.range.clone(), color, index == self.current)
                })
                .collect();
            marks.set(ranges, cx);
        }
    }
}
