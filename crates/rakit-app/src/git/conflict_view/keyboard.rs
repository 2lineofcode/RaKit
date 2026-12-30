use super::*;

impl GitPanel {
    /// Keys of the resolver. Returns whether it took the key.
    pub(in crate::git) fn resolver_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.ask.is_some() || self.tab != crate::git::Tab::Changes {
            return false;
        }
        // Not while typing a commit message or in another field of the dialog.
        let typing = self.message.focus_handle(cx).is_focused(window)
            || self.search.focus_handle(cx).is_focused(window);
        if self.resolver().is_none() || typing {
            return false;
        }
        let key = &event.keystroke;
        let alt = key.modifiers.alt && !key.modifiers.control && !key.modifiers.platform;
        let secondary = key.modifiers.secondary(cx) && !key.modifiers.alt && !key.modifiers.shift;
        let choose = key.modifiers.secondary(cx) && key.modifiers.alt && !key.modifiers.shift;
        match key.key.as_str() {
            "up" if alt => self.step_conflict(false, window, cx),
            "down" if alt => self.step_conflict(true, window, cx),
            "1" if choose => self.change_region(Some(Choice::Ours), window, cx),
            "2" if choose => self.change_region(Some(Choice::Theirs), window, cx),
            "3" if choose => self.change_region(Some(Choice::Both), window, cx),
            "0" if choose => self.change_region(None, window, cx),
            "s" if secondary => self.write_result(false, cx),
            "enter" if secondary => self.ask_resolve(window, cx),
            _ => return false,
        }
        true
    }

    fn editor_focused(&self, window: &Window, cx: &App) -> bool {
        self.resolver().is_some_and(|resolver| {
            resolver
                .editors
                .iter()
                .flatten()
                .any(|editor| editor.focus_handle(cx).is_focused(window))
        })
    }

    /// Whether Escape should only leave the editor, not close the dialog.
    pub(in crate::git) fn leave_editor(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let inside = self.editor_focused(window, cx);
        if inside {
            self.focus.focus(window, cx);
            cx.notify();
        }
        inside
    }
}
