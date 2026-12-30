//! PTY input, pointer tracking, keyboard routing and IME composition.

use super::*;

impl Pane {
    /// Send a pointer event to a tracking program unless Shift keeps it local.
    pub(super) fn report(
        &mut self,
        position: Point<Pixels>,
        event: Mouse,
        modifiers: Modifiers,
    ) -> bool {
        if modifiers.shift || modifiers.platform {
            return false;
        }
        let (row, x) = self.cell_at(position);
        let cell = (row, x as usize);
        if matches!(event, Mouse::Move | Mouse::Drag(_)) && cell == self.pointer_cell {
            return true;
        }
        self.pointer_cell = cell;
        self.terminal
            .mouse(cell.0, cell.1, event, modifiers.alt, modifiers.control)
    }

    /// Wheel and trackpad. Agents over SSH scroll RaKit's history first, as in RaKit.
    pub(super) fn scroll_wheel(&mut self, event: &ScrollEvent, cx: &mut Context<Self>) {
        let mut moved = event.delta.pixel_delta(self.line).y / self.line;
        let agent = self.detected_agent().is_some();
        if agent && event.delta.precise() {
            moved *= 0.5;
        }
        self.report_scroll(moved, cx);
        self.scroll_remainder += moved;
        let lines = self.scroll_remainder.trunc() as i32;
        if lines == 0 {
            return;
        }
        self.scroll_remainder -= lines as f32;
        let (row, x) = self.cell_at(event.position);
        let local = event.modifiers.shift
            || agent
                && self.in_ssh()
                && !self.terminal.alternate_screen()
                && (self.terminal.is_scrolled() || lines > 0 && self.terminal.has_history());
        self.terminal.wheel(row, x as usize, lines, local);
        cx.notify();
    }

    pub(super) fn typed(&mut self, cx: &mut Context<Self>) {
        if !self.raw && !self.terminal.shell_context().busy {
            self.raw = true;
            cx.notify();
        }
    }

    pub(super) fn input(&mut self, bytes: &[u8], cx: &mut Context<Self>) {
        self.typed(cx);
        // Some agents report nothing when interrupted.
        if bytes == b"\x03"
            && let Some(token) = self.terminal.interrupt_agent()
        {
            cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(rakit_terminal::CANCEL_WINDOW)
                    .await;
                let _ = this.update(cx, |this, cx| {
                    if this.terminal.settle_agent_interrupt(token) {
                        cx.notify();
                    }
                });
            })
            .detach();
        }
        let scrolled = self.terminal.is_scrolled();
        let busy = !self.terminal.send(bytes);
        // Over a slow connection, typing is drawn before the server echoes it.
        if scrolled
            || busy != self.input_busy
            || self.in_ssh()
            || self.terminal.shell_context().busy
        {
            self.input_busy = busy;
            cx.notify();
        }
    }

    pub(super) fn cell_at(&self, position: Point<Pixels>) -> (usize, f32) {
        let x = ((position.x - self.origin.x) / self.cell).max(0.);
        let row = ((position.y - self.origin.y) / self.line).max(0.) as usize;
        (row, x)
    }

    pub(super) fn click(&mut self, event: &MouseDownEvent, cx: &mut Context<Self>) {
        let (row, x) = self.cell_at(event.position);
        if event.click_count > 1 {
            self.terminal
                .select_unit(row, x as usize, event.click_count > 2);
        } else {
            self.select(event.position, event.modifiers.shift);
        }
        cx.notify();
    }

    pub(super) fn select(&self, position: Point<Pixels>, extend: bool) {
        let (row, x) = self.cell_at(position);
        self.terminal
            .select(row, x as usize, x.fract() >= 0.5, extend);
    }

    pub(super) fn key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Keys typed in the composer or find field also bubble here; they are not the shell's.
        if !self.focus.is_focused(window) {
            return;
        }
        if self.block_key(event, window, cx) {
            cx.stop_propagation();
            return;
        }
        let key = &event.keystroke;
        // Enter on the output goes back to the composer without running anything.
        if key.key == "enter"
            && !key.modifiers.modified()
            && self.marked.is_empty()
            && self.composer_ready()
        {
            self.composer.focus_handle(cx).focus(window, cx);
            cx.stop_propagation();
            return;
        }
        if self.marked.is_empty() && self.agent_edit_key(key, cx) {
            cx.stop_propagation();
            return;
        }
        if key.modifiers.platform
            || (cfg!(target_os = "linux")
                && key.modifiers.control
                && key.modifiers.shift
                && !key.modifiers.alt
                && matches!(key.key.as_str(), "c" | "v"))
        {
            match key.key.as_str() {
                "a" if self.showing_blocks() => self.select_all(cx),
                "c" => {
                    if !(self.showing_blocks() && self.copy_selection(cx))
                        && let Some(text) = self.terminal.copy()
                    {
                        cx.write_to_clipboard(ClipboardItem::new_string(text));
                    }
                }
                "v" if self.pastes_files(cx) => self.paste_clipboard(cx),
                "v" => match cx.read_from_clipboard().and_then(|item| item.text()) {
                    Some(text) if self.composer_ready() => self.compose(&text, window, cx),
                    _ => self.paste_clipboard(cx),
                },
                _ => return,
            }
        } else if !self.marked.is_empty() {
            return;
        } else if key.modifiers.shift
            && !key.modifiers.alt
            && !key.modifiers.control
            && matches!(key.key.as_str(), "pageup" | "pagedown")
        {
            let page = i32::from(self.size.rows);
            self.terminal
                .scroll_lines(if key.key == "pageup" { page } else { -page });
            cx.notify();
        } else {
            let meta =
                key.modifiers.alt && option_as_meta(&Prefs::get(cx).settings.option_as_meta_mode);
            let application = self.terminal.application_cursor();
            let Some(bytes) = keys::encode(key, application, meta, self.shell_mode()) else {
                return;
            };
            self.input(&bytes, cx);
        }
        cx.stop_propagation();
    }
}

impl EntityInputHandler for Pane {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        adjusted: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let units: Vec<_> = self.marked.encode_utf16().collect();
        let text = String::from_utf16(units.get(range.clone())?).ok()?;
        *adjusted = Some(range);
        Some(text)
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.marked_selection.clone(),
            reversed: false,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        (!self.marked.is_empty()).then(|| 0..self.marked.encode_utf16().count())
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.marked.clear();
        self.marked_selection = 0..0;
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.marked.is_empty() {
            self.marked.clear();
            self.marked_selection = 0..0;
            cx.notify();
        }
        if self.composer_ready() {
            self.compose(text, window, cx);
            return;
        }
        // Typing over a selection in an agent's input replaces it.
        self.delete_agent_selection(cx);
        self.input(text.as_bytes(), cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        selection: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.marked.clear();
        self.marked.push_str(text);
        let end = text.encode_utf16().count();
        self.marked_selection =
            selection.map_or(end..end, |range| range.start.min(end)..range.end.min(end));
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        _: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let (row, col) = self.caret_cell;
        Some(Bounds::new(
            self.origin + point(self.cell * col as f32, self.line * row as f32),
            size(self.cell, self.line),
        ))
    }

    fn character_index_for_point(
        &mut self,
        _: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
}
