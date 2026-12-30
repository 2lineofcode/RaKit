//! Draft insertion and history previews with Up, Down and Escape.

use super::*;

impl Pane {
    /// Put a command in the composer without running it.
    pub fn insert_command(&mut self, command: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.nav = None;
        self.composer.update(cx, |editor, cx| {
            editor.replace(command.to_owned(), window, cx)
        });
        self.composer.focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    /// Insert a saved command at the selection. A filled template is a whole
    /// command line, so it needs an empty draft or one that is fully selected.
    pub fn insert_saved(
        &mut self,
        command: &str,
        standalone: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        if !self.composer_ready() || command.len() > 64 * 1024 {
            return Err("Select an idle terminal pane and reopen the palette.");
        }
        let editor = self.composer.read(cx);
        let draft = editor.value().len();
        if standalone && draft > 0 && editor.selected_range() != (0..draft) {
            return Err("Select the whole terminal draft or clear it before inserting a template.");
        }
        self.insert_command(command, window, cx);
        Ok(())
    }

    pub(crate) fn composer_empty(&self, cx: &App) -> bool {
        self.composer.read(cx).value().is_empty()
    }

    pub(crate) fn composer_draft(&self, cx: &App) -> Option<String> {
        // Raw PTY input, agent prompts and SSH answers have separate owners.
        if self.terminal.shell_context().busy
            || self.ssh_prompt.is_some()
            || self.terminal.ssh_prompt().is_some()
            || self.terminal.alternate_screen()
        {
            return None;
        }
        let draft = self.composer.read(cx).value();
        (!draft.is_empty() && draft.len() <= 64 * 1024).then(|| draft.to_string())
    }

    /// Replace the whole draft, keeping it undoable and the caret at its end.
    pub(crate) fn set_draft(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.quiet = Some(text.to_owned());
        self.composer.update(cx, |editor, cx| {
            editor.begin_undo_group();
            editor.set_selected_range(0..editor.value().len(), cx);
            editor.replace(text.to_owned(), window, cx);
            editor.end_undo_group();
        });
        cx.notify();
    }

    /// Editing a previewed command keeps it as the new draft.
    pub(in crate::pane) fn draft_changed(&mut self, cx: &mut Context<Self>) {
        if self
            .nav
            .as_ref()
            .is_some_and(|nav| *self.composer.read(cx).value() != nav.matches[nav.index])
        {
            self.nav = None;
        }
        cx.notify();
    }

    pub(in crate::pane) fn history_up(
        &mut self,
        _: &MoveUp,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let scope = self.history_scope();
        self.sync_history_scope(scope);
        if self.nav.is_some() && self.active_nav(cx).is_none() {
            self.cancel_preview(window, cx);
        }
        let Some(scope) = scope else {
            return;
        };
        if self.composer.read(cx).is_composing() {
            return;
        }
        let next = match &mut self.nav {
            Some(nav) => {
                nav.index = (nav.index + 1).min(nav.matches.len() - 1);
                nav.matches[nav.index].clone()
            }
            None => {
                let editor = self.composer.read(cx);
                let cursor = editor.cursor();
                // Below the first row the arrow still moves the caret.
                let row = |at: usize| editor.range_to_bounds(&(at..at)).map(|bounds| bounds.top());
                if !editor.selected_range().is_empty() || row(cursor) != row(0) {
                    return;
                }
                let draft = editor.value().to_string();
                let mut seen = HashSet::new();
                let matches = self
                    .history_entries(scope, cx)
                    .map(|entry| entry.command.as_str())
                    .filter(|command| command.starts_with(&draft) && *command != draft)
                    .filter(|command| seen.insert(*command))
                    .take(RESULTS)
                    .map(str::to_owned)
                    .collect::<Vec<_>>();
                let Some(first) = matches.first().cloned() else {
                    return;
                };
                self.nav = Some(Nav {
                    scope: Some(scope),
                    draft,
                    matches,
                    index: 0,
                    cursor,
                });
                self.history_scroll.scroll_to_bottom();
                first
            }
        };
        cx.stop_propagation();
        self.close_menu(cx);
        self.reveal_preview();
        self.set_draft(&next, window, cx);
    }

    /// Lists show the newest command at the bottom.
    fn reveal_preview(&self) {
        if let Some(nav) = &self.nav {
            self.history_scroll
                .scroll_to_item(nav.matches.len() - 1 - nav.index);
        }
    }

    pub(in crate::pane) fn history_down(
        &mut self,
        _: &MoveDown,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.active_nav(cx).is_none() {
            self.cancel_preview(window, cx);
            return;
        }
        let nav = self.nav.as_mut().unwrap();
        cx.stop_propagation();
        if nav.index == 0 {
            self.cancel_preview(window, cx);
            return;
        }
        nav.index -= 1;
        let next = nav.matches[nav.index].clone();
        self.reveal_preview();
        self.set_draft(&next, window, cx);
    }

    /// Put back the draft that was there before the preview.
    pub(in crate::pane) fn cancel_preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(nav) = self.nav.take()
            && *self.composer.read(cx).value() == nav.matches[nav.index]
        {
            self.set_draft(&nav.draft, window, cx);
            self.composer.update(cx, |editor, cx| {
                editor.set_selected_range(nav.cursor..nav.cursor, cx)
            });
        }
    }

    pub(in crate::pane) fn history_cancel(
        &mut self,
        _: &Escape,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.nav.is_some() {
            cx.stop_propagation();
            self.cancel_preview(window, cx);
        }
    }

    /// Moving the caret inside a previewed command keeps it.
    pub(in crate::pane) fn keep_preview(&mut self, cx: &mut Context<Self>) {
        let editor = self.composer.read(cx);
        if self.nav.as_ref().is_some_and(|nav| {
            let shown = &nav.matches[nav.index];
            *editor.value() == *shown && editor.cursor() != shown.len()
        }) {
            self.nav = None;
            cx.notify();
        }
    }
}
