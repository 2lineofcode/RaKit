//! Mac editing keys and click-to-place for the input a CLI agent draws itself.

use super::Pane;
use gpui::{ClipboardItem, Keystroke, MouseUpEvent};
use rakit_terminal::Mouse;

/// The bytes a line editor understands for a Mac editing key.
fn edit_bytes(key: &Keystroke) -> Option<&'static [u8]> {
    let mods = key.modifiers;
    if mods.control || mods.function {
        return None;
    }
    Some(
        match (mods.platform, mods.alt, mods.shift, key.key.as_str()) {
            (true, false, false, "left") => b"\x01",
            (true, false, false, "right") => b"\x05",
            (true, false, false, "backspace") => b"\x15",
            (true, false, false, "delete") => b"\x0b",
            (false, true, false, "left") => b"\x1bb",
            (false, true, false, "right") => b"\x1bf",
            (false, true, false, "backspace") => b"\x1b\x7f",
            (false, true, false, "delete") => b"\x1bd",
            // A new line instead of sending the prompt.
            (false, false, true, "enter") => b"\x1b\r",
            _ => return None,
        },
    )
}

impl Pane {
    pub(super) fn agent_edit_key(&mut self, key: &Keystroke, cx: &mut gpui::Context<Self>) -> bool {
        if self.detected_agent().is_none() {
            return false;
        }
        let mods = key.modifiers;
        // Deleting or cutting with text selected in the input removes just that text.
        if matches!(key.key.as_str(), "backspace" | "delete") && !mods.control {
            if self.delete_agent_selection(cx) {
                return true;
            }
        } else if key.key == "x" && mods.platform && !mods.control && !mods.alt {
            let text = self.terminal.copy();
            if self.delete_agent_selection(cx) {
                if let Some(text) = text {
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                }
                return true;
            }
        }
        let Some(bytes) = edit_bytes(key) else {
            return false;
        };
        self.input(bytes, cx);
        true
    }

    /// Remove the selection on the agent's input row: walk to its end, then backspace it.
    pub(super) fn delete_agent_selection(&mut self, cx: &mut gpui::Context<Self>) -> bool {
        if self.detected_agent().is_none() {
            return false;
        }
        let Some((row, col, _)) = self.cursor else {
            return false;
        };
        let Some((start, length)) = self.terminal.take_row_selection(row) else {
            return false;
        };
        let mut bytes = self.arrows(col, start + length);
        bytes.push_str(&"\x7f".repeat(length));
        self.input(bytes.as_bytes(), cx);
        true
    }

    fn arrows(&self, from: usize, to: usize) -> String {
        let arrow = match (to > from, self.terminal.application_cursor()) {
            (true, true) => "\x1bOC",
            (true, false) => "\x1b[C",
            (false, true) => "\x1bOD",
            (false, false) => "\x1b[D",
        };
        arrow.repeat(to.abs_diff(from))
    }

    /// Put what the program asked to copy on the clipboard.
    pub(crate) fn copy_for_program(&mut self, cx: &mut gpui::Context<Self>) {
        if let Some(text) = self.terminal.take_clipboard() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    /// An agent that tracks the mouse gets a plain click; a drag stays a RaKit selection, so
    /// Cmd+C and editing work on it.
    pub(super) fn agent_release(&mut self, event: &MouseUpEvent, cx: &mut gpui::Context<Self>) {
        if self.terminal.copy().is_some_and(|text| !text.is_empty()) {
            return;
        }
        let (row, x) = self.cell_at(event.position);
        let report = |button| {
            self.terminal
                .mouse(row, x as usize, button, event.modifiers.alt, false)
        };
        if report(Mouse::Press(0)) {
            report(Mouse::Release(0));
        } else {
            self.agent_click(event, cx);
        }
    }

    /// A plain click on the cursor's row walks the cursor there with arrow keys.
    fn agent_click(&mut self, event: &MouseUpEvent, cx: &mut gpui::Context<Self>) {
        if event.click_count != 1 || event.modifiers.modified() || self.terminal.copy().is_some() {
            return;
        }
        let Some((row, col, _)) = self.cursor else {
            return;
        };
        let (at_row, x) = self.cell_at(event.position);
        if at_row != row || self.detected_agent().is_none() {
            return;
        }
        let bytes = self.arrows(col, x.round() as usize);
        if !bytes.is_empty() {
            self.input(bytes.as_bytes(), cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::edit_bytes;
    use gpui::Keystroke;

    #[test]
    fn mac_editing_keys_reach_the_agent() {
        let bytes = |key| edit_bytes(&Keystroke::parse(key).unwrap());
        assert_eq!(bytes("cmd-left"), Some(&b"\x01"[..]));
        assert_eq!(bytes("alt-backspace"), Some(&b"\x1b\x7f"[..]));
        assert_eq!(bytes("shift-enter"), Some(&b"\x1b\r"[..]));
        assert_eq!(bytes("enter"), None);
        assert_eq!(bytes("cmd-alt-left"), None);
        assert_eq!(bytes("cmd-v"), None);
    }
}
