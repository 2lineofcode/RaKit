//! Inline command suggestions and last argument cycling.

use super::*;

pub(super) fn prefix_hint<'a>(
    entries: impl Iterator<Item = &'a Entry>,
    draft: &str,
    cwd: Option<&str>,
) -> Option<&'a str> {
    let mut anywhere = None;
    let mut failed = HashSet::new();
    for entry in entries.filter(|entry| entry.command.starts_with(draft)) {
        let command = entry.command.as_str();
        // Imported shell history can contain the same typo without its exit status.
        if entry.exit_code.is_some_and(|code| code != 0) {
            failed.insert(command);
            continue;
        }
        if entry.exit_code.is_none() && failed.contains(command) {
            continue;
        }
        if command == draft {
            return None;
        }
        if entry.cwd.as_deref() == cwd {
            return Some(command);
        }
        anywhere.get_or_insert(command);
    }
    anywhere
}

pub(super) fn last_argument(command: &str) -> Option<&str> {
    use rakit_terminal::completion::{TokenKind, tokens};

    let tokens = tokens(command);
    let mut words = tokens
        .iter()
        .rev()
        .skip_while(|token| matches!(token.kind, TokenKind::Comment | TokenKind::Operator));
    let mut word = words.next()?.range.clone();
    // The lexer splits expansions and quotes inside one shell word into styled spans.
    for token in words.take_while(|token| !matches!(token.kind, TokenKind::Operator)) {
        if token.range.end != word.start {
            break;
        }
        word.start = token.range.start;
    }
    command.get(word)
}

impl Pane {
    /// The command offered after the caret, when it may be shown and taken.
    pub(in crate::pane) fn ghost(&self, cx: &App) -> Option<String> {
        let editor = self.composer.read(cx);
        let settings = &Prefs::get(cx).settings;
        if !settings.autosuggestions
            || self.dismissed
            || editor.is_composing()
            || !editor.selected_range().is_empty()
            || editor.cursor() != editor.value().len()
            || self.menu_open() && !settings.completions_while_typing
        {
            return None;
        }
        self.suggestion(cx)
    }

    fn suggestion(&self, cx: &App) -> Option<String> {
        if self.nav.is_some() || self.search_open {
            return None;
        }
        let shell = self.terminal.shell_context();
        if shell.busy {
            return None;
        }
        let draft = self.composer.read(cx).value();
        let scope = Scope::at(&shell, self.terminal.is_ssh())?;
        if draft.is_empty() {
            return self.ai_suggestion();
        }
        if draft.trim().is_empty() {
            return None;
        }
        let cwd = shell.remote_cwd.as_deref().or(shell.cwd.as_deref());
        prefix_hint(self.history_entries(scope, cx), &draft, cwd).map(str::to_owned)
    }

    /// → at the end of the draft takes the suggestion, or keeps a preview.
    pub(in crate::pane) fn accept_suggestion(
        &mut self,
        _: &MoveRight,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.active_nav(cx).is_some() {
            self.nav = None;
            cx.stop_propagation();
            cx.notify();
        } else if self.nav.is_some() {
            self.cancel_preview(window, cx);
        } else if let Some(command) = self.ghost(cx) {
            cx.stop_propagation();
            self.set_draft(&command, window, cx);
        }
    }

    /// ⌘→ and Ctrl+E take it as well.
    pub(in crate::pane) fn accept_at_end(
        &mut self,
        _: &MoveEnd,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(command) = self.ghost(cx) {
            cx.stop_propagation();
            self.set_draft(&command, window, cx);
        }
    }

    /// ⌥→ takes the suggestion's next word.
    pub(in crate::pane) fn accept_word(
        &mut self,
        _: &MoveToNextWord,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(command) = self.ghost(cx) else {
            return;
        };
        let typed = self.composer.read(cx).value().len();
        let end = crate::pane::composer::word_end(&command, typed);
        cx.stop_propagation();
        self.set_draft(&command[..end], window, cx);
    }

    pub(in crate::pane) fn end_last_argument(&mut self, cx: &mut Context<Self>) {
        if self.last_argument.take().is_some() {
            self.composer
                .update(cx, |editor, _| editor.end_undo_group());
        }
    }

    pub(in crate::pane) fn check_last_argument(&mut self, cx: &mut Context<Self>) {
        let editor = self.composer.read(cx);
        if self.last_argument.as_ref().is_some_and(|cycle| {
            editor.selected_range() != cycle.range || *editor.value() != cycle.draft
        }) {
            self.end_last_argument(cx);
        }
    }

    pub(in crate::pane) fn yank_last_argument(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(scope) = self.history_scope() else {
            return;
        };
        self.check_last_argument(cx);
        if self
            .last_argument
            .as_ref()
            .is_some_and(|cycle| cycle.scope != scope)
        {
            self.end_last_argument(cx);
        }
        self.close_menu(cx);
        if self.last_argument.is_none() {
            self.cancel_preview(window, cx);
            let arguments: Vec<_> = self
                .history_entries(scope, cx)
                .filter_map(|entry| last_argument(&entry.command).map(str::to_owned))
                .collect();
            if arguments.is_empty() {
                return;
            }
            // Finish the undo group before an editor action handles the next keystroke.
            let listener = cx.listener(|pane, event: &KeystrokeEvent, window, cx| {
                if pane.composer.focus_handle(cx).is_focused(window)
                    && !crate::pane::composer::last_argument_key(&event.keystroke)
                {
                    pane.end_last_argument(cx);
                }
            });
            let keys = cx.intercept_keystrokes(listener);
            let editor = self.composer.read(cx);
            self.last_argument = Some(LastArgument {
                scope,
                arguments,
                next: 0,
                _keys: keys,
                draft: editor.value().to_string(),
                range: editor.selected_range(),
            });
            self.composer
                .update(cx, |editor, _| editor.begin_undo_group());
        }
        let mut cycle = self.last_argument.take().unwrap();
        if let Some(argument) = cycle.arguments.get(cycle.next) {
            let range = cycle.range.start..cycle.range.start + argument.len();
            cycle.draft = self.replace_range(cycle.range, argument, window, cx);
            cycle.range = range.clone();
            cycle.next += 1;
            self.composer
                .update(cx, |editor, cx| editor.set_selected_range(range, cx));
        }
        self.last_argument = Some(cycle);
    }
}
