//! Pane composition, live grid painting and caret animation.

use super::chrome::split_hint;
use super::*;

impl Pane {
    fn render_flash(&self, theme: Theme) -> Option<AnyElement> {
        let (id, at) = self.flash?;
        (at.elapsed() < FLASH).then(|| {
            div()
                .absolute()
                .left_0()
                .right_0()
                .bottom_0()
                .h(px(3.))
                .bg(rgb(theme.error))
                .with_animation(
                    ("finished-flash", id as usize),
                    Animation::new(FLASH),
                    |line, delta| line.opacity(1. - delta),
                )
                .into_any_element()
        })
    }

    /// Restart the output caret's blink after focus or the caret moved. It ends
    /// after five cycles, so an idle or hidden pane keeps no timer.
    fn arm_blink(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let focused = window.is_window_active()
            && self.focus.is_focused(window)
            && Prefs::get(cx).settings.cursor_blink;
        let key = focused.then_some(self.caret_cell);
        if key == self.blink_at {
            return;
        }
        self.blink_at = key;
        self.blinked = false;
        self._blink = match key {
            Some(_) => Self::blink(window, cx),
            None => Task::ready(()),
        };
    }

    fn blink(window: &mut Window, cx: &mut Context<Self>) -> Task<()> {
        cx.spawn_in(window, async move |this, cx| {
            // An even count, so it ends with the caret shown.
            for _ in 0..10 {
                cx.background_executor()
                    .timer(Duration::from_millis(500))
                    .await;
                let updated = this.update(cx, |pane, cx| {
                    pane.blinked = !pane.blinked;
                    cx.notify();
                });
                if updated.is_err() {
                    return;
                }
            }
        })
    }
}

impl Render for Pane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.arm_blink(window, cx);
        let pane = cx.entity();
        let prefs = Prefs::get(cx);
        let theme = prefs.theme;
        let line_height = prefs.line_height();
        let font_size = prefs.font_size();
        let base_font = Font {
            weight: FontWeight(f32::from(
                // Thin strokes are one weight step lighter, as in RaKit.
                if prefs.settings.thin_strokes == "always"
                    || prefs.settings.thin_strokes == "highDpi" && window.scale_factor() >= 2.
                {
                    prefs.settings.font_weight - 100
                } else {
                    prefs.settings.font_weight
                },
            )),
            features: if prefs.settings.ligatures {
                FontFeatures::default()
            } else {
                FontFeatures::disable_ligatures()
            },
            ..font(prefs.terminal_font(cx))
        };
        let background = theme.terminal.background;
        let foreground = theme.terminal.foreground;
        self.line = line_height;
        let surface = prefs.surface_fill(background);
        // The composer types in the output's font, ligatures and weight included.
        let composer_font = base_font.clone();
        let ghost_font = composer_font.family.clone();
        // RaKit's editor rows are looser than the terminal grid.
        let composer_line = if self.shell_mode() {
            line_height
        } else {
            px((f32::from(prefs.settings.font_size) * 1.4 * prefs.settings.line_height).round())
        };
        let border = if self.focus.is_focused(window) {
            rgba((theme.accent << 8) | 0x20)
        } else {
            rgba(0)
        };
        let shell = self.terminal.shell_context();
        if let Some((id, received)) = shell.ssh_submission
            && self
                .composer_receipt
                .as_ref()
                .is_some_and(|(pending, _)| *pending == id)
            && let Some((_, draft)) = self.composer_receipt.take()
        {
            if received {
                if self.composer.read(cx).value() == draft {
                    self.composer
                        .update(cx, |editor, cx| editor.set_value("", window, cx));
                }
            } else {
                self.composer_error = Some("SSH did not confirm receipt of the command.");
            }
        }
        let attachment_error = self.attachment_error.clone();
        let composer_error = self.composer_error.map(t);
        let status = self.terminal.status();
        let ssh_failure = status.filter(|_| self.terminal.is_ssh());
        let kube = self
            .terminal
            .kube_context(&self.composer.read(cx).value())
            .map(|state| match state {
                rakit_terminal::KubeContext::Loading => t("Loading Kubernetes context…").to_owned(),
                rakit_terminal::KubeContext::Ready(label) => {
                    format!("{} · {label}", t("Default Kubernetes context"))
                }
                rakit_terminal::KubeContext::Unavailable => {
                    t("Kubernetes context unavailable").to_owned()
                }
            });
        let message = status
            .map(t)
            .or(composer_error)
            .or(attachment_error.as_deref())
            .or(self
                .attachment_upload
                .is_some()
                .then_some(t("Uploading files…")))
            .or(self.input_busy.then_some(t("Input buffer is full.")))
            .or(kube.as_deref());
        let (ssh_overlay, ssh_status) = self.render_ssh_startup(shell.ssh_startup, theme, cx);
        if shell.prompt_revision != self.prompt_revision {
            self.prompt_revision = shell.prompt_revision;
            self.refresh_git(shell.cwd.clone(), cx);
            self.start.load = None;
            self.raw = false;
            if std::mem::take(&mut self.return_to_composer)
                && !self.shell_mode()
                && self.focus.is_focused(window)
            {
                self.composer.focus_handle(cx).focus(window, cx);
            }
        }
        self.history
            .note_home(shell.remote_session, &shell.remote_catalog.home);
        let terminal = &self.terminal;
        if self
            .history
            .update(terminal.blocks_revision(), || terminal.blocks())
            && self.find_open
        {
            self.search_blocks(false, cx);
        }
        self.note_finished();
        // Only a pane with nothing to keep gets the full recovery screen.
        let ssh_empty =
            ssh_failure == Some(Terminal::SSH_DISCONNECTED) && self.history.blocks.is_empty();
        self.update_ssh_offer(&shell, cx);
        self.update_ssh_prompt(window, cx);
        self.update_ai(&shell, window, cx);
        self.watch_foreground(cx);
        let composer_hidden = self.update_live(window, cx);
        let live_rows = (self.live() && self.live_rows > 0).then_some(self.live_rows);
        let below = live_rows.map(|rows| line_height * rows as f32 + LIVE_BOTTOM);
        // A full-screen program takes the space at once, as in RaKit.
        let composer_visible = !self.shell_mode() && !composer_hidden && ssh_failure.is_none();
        let inline = self.shell_mode() && self.composer_ready();
        if inline && self.focus.is_focused(window) && self.marked.is_empty() {
            self.composer.focus_handle(cx).focus(window, cx);
        }
        if (ssh_failure.is_some() || self.shell_mode() && !inline)
            && self.composer.focus_handle(cx).is_focused(window)
        {
            self.focus.focus(window, cx);
        }
        self.composer_slot.set(
            composer_visible,
            !self.shell_mode() && !self.terminal.alternate_screen() && ssh_failure.is_none(),
        );
        // As in RaKit, a suggestion for an empty draft takes the placeholder's place.
        let hidden = self.shell_mode()
            || self.composer.read(cx).value().is_empty()
                && self.composer.focus_handle(cx).is_focused(window)
                && self.ghost(cx).is_some();
        if hidden != self.placeholder_hidden {
            self.placeholder_hidden = hidden;
            let text = if hidden { "" } else { t("Enter a command…") };
            self.composer
                .update(cx, |editor, cx| editor.set_placeholder(text, window, cx));
        }
        let blocks = self
            .showing_blocks()
            .then(|| self.render_blocks(line_height, below, base_font.clone(), window, cx));
        // With no live grid under it, the block list takes the whole area. The
        // grid is left unpainted then, so the list needs no opaque backdrop.
        let covered = blocks.is_some() && below.is_none();
        let show_background = !self.terminal.alternate_screen() && self.detected_agent().is_none();
        // Nothing typed or printed yet, so the pane has room for help.
        let blank = !inline
            && show_background
            && status.is_none()
            && message.is_none()
            && shell.ssh_startup.is_none()
            && !shell.busy
            && !self.find_open
            && self.history.blocks.is_empty()
            && self.history.asks.is_empty()
            && (covered || self.terminal.screen_is_blank());
        let show_shortcuts = blank && Prefs::get(cx).settings.show_terminal_shortcuts;
        let mut field = (inline || self.composer_slot.present()).then(|| {
            // Hint lines after the caret take room below the field, as RaKit's do.
            let hint_rows = self
                .ghost(cx)
                .zip(Some(self.composer.read(cx).value().to_string()))
                .and_then(|(command, draft)| {
                    command
                        .strip_prefix(draft.as_str())
                        .map(|rest| rest.split('\n').count().saturating_sub(1))
                })
                .unwrap_or(0)
                .min(composer::MAX_HINT_LINES);
            div()
                .relative()
                // Line the text up with the chips despite the input's own padding.
                .when(!inline, |field| field.mx(px(-4.)).py(px(3.)).min_h(px(30.)))
                .font(composer_font)
                .text_size(font_size)
                .line_height(composer_line)
                .key_context(COMPOSER_KEYS)
                .capture_action(cx.listener(Self::search_shortcut))
                .capture_action(cx.listener(Self::completion_shortcut))
                .on_mouse_up(MouseButton::Left, cx.listener(Self::composer_double_click))
                .capture_action(cx.listener(Self::composer_up))
                .capture_action(cx.listener(Self::composer_down))
                .capture_action(cx.listener(Self::composer_escape))
                .capture_action(cx.listener(Self::completion_tab))
                .capture_action(cx.listener(Self::completion_back_tab))
                .capture_action(cx.listener(Self::completion_enter))
                .capture_action(cx.listener(Self::accept_suggestion))
                .capture_action(cx.listener(Self::accept_at_end))
                .capture_action(cx.listener(Self::accept_word))
                .capture_action(cx.listener(Self::composer_line))
                .capture_action(cx.listener(Self::composer_paste))
                .capture_action(cx.listener(Self::composer_top))
                // After ⌥→ has had the chance to take a suggested word.
                .map(|field| self.with_word_actions(field, cx))
                .capture_key_down(cx.listener(Self::composer_key))
                .child(
                    Textarea::new(&self.composer)
                        .xsmall()
                        .text_size(font_size)
                        .line_height(composer_line)
                        .appearance(false)
                        .disabled(shell.busy)
                        .aria_label(t("Terminal command")),
                )
                .when(hint_rows > 0, |composer| {
                    composer.child(div().h(composer_line * hint_rows as f32))
                })
                .child(self.render_overlay(ghost_font, cx))
        });
        // Leave room to type even when the prompt ends at the right edge.
        let (row, col) = self.caret_cell;
        let mut x = self.cell * col as f32;
        let mut y = line_height * row as f32;
        if x + self.cell * 8. > self.area.width - PAD * 2. {
            x = px(0.);
            y += line_height;
        }
        let scrolled = inline && self.terminal.is_scrolled();
        let lift = if inline && !scrolled {
            // Move the grid and editor together without resizing the PTY.
            (PAD * 2. + y + self.inline_height - self.area.height).max(px(0.))
        } else {
            px(0.)
        };
        let inline_field = inline.then(|| {
            let pane = cx.entity();
            div()
                .absolute()
                .left(PAD + x - px(4.))
                .right(PAD)
                .top(if scrolled {
                    self.area.height
                } else {
                    PAD + y - lift
                })
                .on_children_prepainted(move |bounds, _, cx| {
                    if let Some(bounds) = bounds.first() {
                        pane.update(cx, |pane, cx| {
                            if pane.inline_height != bounds.size.height {
                                pane.inline_height = bounds.size.height;
                                cx.notify();
                            }
                        });
                    }
                })
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_move(|event, _, cx| {
                    if event.pressed_button.is_some() {
                        cx.stop_propagation();
                    }
                })
                .children(field.take())
        });
        let split_hint = (blank && self.alone).then(|| split_hint(theme, window, cx));
        if show_shortcuts {
            self.load_start(cx);
        }
        div()
            .size_full()
            .flex()
            .flex_col()
            .relative()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .on_drop(cx.listener(Self::drop_external))
            .on_drop(cx.listener(Self::drop_explorer))
            // Cmd+C in the composer copies the output selection when the draft has none.
            .capture_action(cx.listener(|this, _: &Copy, window, cx| {
                if this.composer.read(cx).selected_range().is_empty() {
                    if this.copy_selection(cx) {
                        cx.stop_propagation();
                    } else if this.shell_mode()
                        && this.composer.focus_handle(cx).is_focused(window)
                        && let Some(text) = this.terminal.copy()
                    {
                        cx.write_to_clipboard(ClipboardItem::new_string(text));
                        cx.stop_propagation();
                    }
                }
            }))
            .children(self.render_find(cx))
            .child(
                div()
                    .flex_1()
                    .min_h(px(0.))
                    .relative()
                    .border_1()
                    .border_color(border)
                    .overflow_hidden()
                    .bg(surface)
                    // Full-screen programs and CLI agents draw their own screen; keep it clean.
                    .children(
                        (show_background && !ssh_empty)
                            .then(|| {
                                crate::background::layer(
                                    show_shortcuts
                                        || self.terminal.is_program()
                                        || !self.history.blocks.is_empty(),
                                    cx,
                                )
                            })
                            .flatten()
                            .map(|layer| {
                                let layer = div().absolute().inset_0().child(layer);
                                if show_shortcuts {
                                    layer
                                        .with_animation(
                                            "motif-in",
                                            motion::timing(900),
                                            |layer, delta| layer.opacity(delta),
                                        )
                                        .into_any_element()
                                } else {
                                    layer.into_any_element()
                                }
                            }),
                    )
                    .on_scroll(cx.listener(|this, event, _, cx| this.scroll_wheel(event, cx)))
                    .on_mouse_down(
                        MouseButton::Middle,
                        cx.listener(|this, event: &MouseDownEvent, window, cx| {
                            this.focus.focus(window, cx);
                            this.report(event.position, Mouse::Press(1), event.modifiers);
                        }),
                    )
                    .on_mouse_up(
                        MouseButton::Middle,
                        cx.listener(|this, event: &MouseUpEvent, _, _| {
                            this.report(event.position, Mouse::Release(1), event.modifiers);
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(|this, event: &MouseDownEvent, window, cx| {
                            let (row, col) = this.cell_at(event.position);
                            let url = this.terminal.url_at(row, col as usize);
                            this.right_menu = this.open_live_menu(url, event.position, window, cx);
                            if !this.right_menu {
                                this.report(event.position, Mouse::Press(2), event.modifiers);
                            }
                        }),
                    )
                    .on_mouse_up(
                        MouseButton::Right,
                        cx.listener(|this, event: &MouseUpEvent, _, _| {
                            if !std::mem::take(&mut this.right_menu) {
                                this.report(event.position, Mouse::Release(2), event.modifiers);
                            }
                        }),
                    )
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, event: &MouseUpEvent, _, cx| {
                            if let Some((url, origin)) = this.link_press.take() {
                                if (event.position.x - origin.x).abs() <= px(3.)
                                    && (event.position.y - origin.y).abs() <= px(3.)
                                {
                                    cx.open_url(&url);
                                }
                            } else if this.detected_agent().is_some() && !event.modifiers.shift {
                                this.agent_release(event, cx);
                            } else {
                                this.report(event.position, Mouse::Release(0), event.modifiers);
                            }
                        }),
                    )
                    .on_mouse_up_out(
                        MouseButton::Left,
                        cx.listener(|this, _: &MouseUpEvent, _, _| {
                            this.link_press = None;
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, event: &MouseDownEvent, window, cx| {
                            this.focus.focus(window, cx);
                            // The live grid takes the arrows back from the blocks.
                            this.history.clear_selection();
                            let (row, col) = this.cell_at(event.position);
                            this.link_press = (event.click_count == 1
                                && !event.modifiers.shift
                                && !event.modifiers.alt
                                && !event.modifiers.control)
                                .then(|| this.terminal.url_at(row, col as usize))
                                .flatten()
                                .map(|url| (url, event.position));
                            if this.link_press.is_some()
                                || this.detected_agent().is_some()
                                || !this.report(event.position, Mouse::Press(0), event.modifiers)
                            {
                                this.click(event, cx);
                            }
                        }),
                    )
                    .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                        match event.pressed_button {
                            Some(MouseButton::Left) => {
                                if this.link_press.is_some()
                                    || this.detected_agent().is_some()
                                    || !this.report(event.position, Mouse::Drag(0), event.modifiers)
                                {
                                    this.select(event.position, true);
                                    cx.notify();
                                }
                            }
                            Some(MouseButton::Middle) => {
                                this.report(event.position, Mouse::Drag(1), event.modifiers);
                            }
                            Some(MouseButton::Right) if !this.right_menu => {
                                this.report(event.position, Mouse::Drag(2), event.modifiers);
                            }
                            None if this.terminal.mouse_motion() => {
                                this.report(event.position, Mouse::Move, event.modifiers);
                            }
                            _ => {}
                        }
                    }))
                    .child(
                        canvas(
                            |_, _, _| (),
                            move |bounds, _, window, cx| {
                                let font = base_font.clone();
                                let probe = TextRun {
                                    len: 1,
                                    font: font.clone(),
                                    color: rgb(foreground).into(),
                                    background_color: None,
                                    underline: None,
                                    strikethrough: None,
                                };
                                let cell = window
                                    .text_system()
                                    .shape_line("M".into(), font_size, &[probe], None)
                                    .width();
                                let available = bounds.size - size(PAD * 2., PAD * 2.);
                                // A block leaves room for its heading above the output.
                                let heading = if pane.read(cx).heads_blocks() { 3. } else { 0. };
                                let size = Size {
                                    cols: (available.width / cell).clamp(2., 500.) as u16,
                                    rows: (available.height / line_height - heading).clamp(2., 300.)
                                        as u16,
                                };
                                // A running command grows upward from the bottom.
                                let origin = match live_rows {
                                    Some(rows) => point(
                                        bounds.left() + PAD,
                                        bounds.bottom()
                                            - LIVE_BOTTOM
                                            - line_height * rows.min(size.rows as usize) as f32,
                                    ),
                                    None => bounds.origin + point(PAD, PAD - lift),
                                };
                                let (frame, marked, focus) = pane.update(cx, |pane, cx| {
                                    if pane.area != bounds.size {
                                        pane.area = bounds.size;
                                        cx.notify();
                                    }
                                    // Finished blocks wrap at the same width as the grid.
                                    if pane.history.wrap(size.cols.into()) {
                                        cx.notify();
                                    }
                                    pane.origin = origin;
                                    if inline && pane.cell != cell {
                                        cx.notify();
                                    }
                                    pane.cell = cell;
                                    if size != pane.size {
                                        pane.size = size;
                                        pane.terminal.resize(size);
                                    }
                                    let frame = pane.terminal.frame();
                                    pane.cursor = frame.cursor;
                                    if inline && pane.caret_cell != frame.caret_cell {
                                        cx.notify();
                                    }
                                    pane.caret_cell = frame.caret_cell;
                                    (frame, pane.marked.clone(), pane.focus.clone())
                                });
                                window.handle_input(
                                    &focus,
                                    ElementInputHandler::new(bounds, pane.clone()),
                                    cx,
                                );
                                if covered {
                                    return;
                                }
                                for run in frame.runs {
                                    let start = origin
                                        + point(
                                            cell * run.col as f32,
                                            line_height * run.row as f32,
                                        );
                                    if run.bg != background {
                                        window.paint_quad(fill(
                                            Bounds::new(
                                                start,
                                                gpui::size(cell * run.width as f32, line_height),
                                            ),
                                            rgb(run.bg),
                                        ));
                                    }
                                    let mut font = font.clone();
                                    if run.bold {
                                        font.weight = FontWeight::BOLD;
                                    }
                                    if run.italic {
                                        font.style = FontStyle::Italic;
                                    }
                                    let metrics_cell = cell;
                                    let cell = run.text.is_ascii().then_some(cell);
                                    let metrics = (font_size, line_height);
                                    paint_text(
                                        run.text, font, run.fg, cell, metrics, start, window, cx,
                                    );
                                    for (shown, y) in [
                                        (run.underline, line_height - px(2.)),
                                        (run.strikeout, line_height / 2.),
                                    ] {
                                        if shown {
                                            window.paint_quad(fill(
                                                Bounds::new(
                                                    start + point(px(0.), y),
                                                    gpui::size(
                                                        metrics_cell * run.width as f32,
                                                        px(1.),
                                                    ),
                                                ),
                                                rgb(run.fg),
                                            ));
                                        }
                                    }
                                }
                                let blinked = pane.read(cx).blinked;
                                let cursor = frame.cursor.filter(|_| !blinked && !inline);
                                if !marked.is_empty() {
                                    let (row, col) = frame.caret_cell;
                                    let start =
                                        origin + point(cell * col as f32, line_height * row as f32);
                                    let run = TextRun {
                                        len: marked.len(),
                                        font,
                                        color: rgb(foreground).into(),
                                        background_color: Some(rgb(theme.accent_soft).into()),
                                        underline: Some(UnderlineStyle {
                                            thickness: px(1.),
                                            ..Default::default()
                                        }),
                                        strikethrough: None,
                                    };
                                    let line = window.text_system().shape_line(
                                        marked.into(),
                                        font_size,
                                        &[run],
                                        None,
                                    );
                                    window.paint_quad(fill(
                                        Bounds::new(start, gpui::size(line.width(), line_height)),
                                        rgb(background),
                                    ));
                                    let _ = line.paint(
                                        start,
                                        line_height,
                                        TextAlign::Left,
                                        None,
                                        window,
                                        cx,
                                    );
                                } else if let Some((row, col, caret)) = cursor {
                                    let start =
                                        origin + point(cell * col as f32, line_height * row as f32);
                                    let (offset, dimensions) = match caret {
                                        Caret::Block => {
                                            (point(px(0.), px(0.)), gpui::size(cell, line_height))
                                        }
                                        Caret::Beam => {
                                            (point(px(0.), px(0.)), gpui::size(px(2.), line_height))
                                        }
                                        Caret::Underline => (
                                            point(px(0.), line_height - px(2.)),
                                            gpui::size(cell, px(2.)),
                                        ),
                                    };
                                    window.paint_quad(fill(
                                        Bounds::new(start + offset, dimensions),
                                        rgba((theme.cursor << 8) | 0x70),
                                    ));
                                }
                            },
                        )
                        .size_full(),
                    )
                    .children(inline_field)
                    .children(blocks)
                    .children(show_shortcuts.then(|| self.empty_shortcuts(theme, window, cx)))
                    .children(split_hint)
                    .children(ssh_overlay)
                    .children(self.render_flash(theme))
                    .children(
                        ssh_failure
                            .filter(|_| ssh_empty)
                            .map(|status| self.render_ssh_recovery(status, true, theme, cx)),
                    ),
            )
            .children(ssh_status)
            .children(
                ssh_failure
                    .filter(|_| !ssh_empty)
                    .map(|status| self.render_ssh_recovery(status, false, theme, cx)),
            )
            .children(self.render_history(window, cx))
            .children(self.render_picker(window, cx))
            .children(self.render_ssh_offer(theme, cx))
            .children(self.render_menu(cx))
            .children(self.composer_slot.present().then(|| {
                let focused = self.composer.focus_handle(cx).is_focused(window);
                let composer = crate::ui::composer_card(focused, theme)
                    .child(self.context_row(&shell, message, theme, cx))
                    .children(field.take());
                // The margin keeps the card's glow inside the slot's clip.
                let composer = div()
                    .px(px(crate::ui::COMPOSER_MARGIN))
                    .pt(px(4.))
                    .pb(px(crate::ui::COMPOSER_MARGIN))
                    .bg(surface)
                    .child(composer);
                self.composer_slot.wrap(composer)
            }))
            .children(self.block_menu(cx))
            .children(self.render_ai(theme, window, cx))
            .children(self.render_agent_bar(self.live_place(&shell), theme, cx))
            .children(self.render_ssh_prompt(theme, window, cx))
            .children(message.filter(|_| self.shell_mode()).map(|message| {
                div()
                    .px(px(14.))
                    .py(px(4.))
                    .text_size(ui_text(12.))
                    .text_color(rgb(theme.warning))
                    .child(message.to_owned())
            }))
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_text(
    text: String,
    font: Font,
    color: u32,
    cell: Option<Pixels>,
    (font_size, line_height): (Pixels, Pixels),
    start: Point<Pixels>,
    window: &mut Window,
    cx: &mut App,
) {
    let run = TextRun {
        len: text.len(),
        font,
        color: rgb(color).into(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let line = window
        .text_system()
        .shape_line(text.into(), font_size, &[run], cell);
    let _ = line.paint(start, line_height, TextAlign::Left, None, window, cx);
}
