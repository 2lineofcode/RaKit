use crate::prefs::Prefs;
use gpui::{prelude::*, *};
use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use rakit_terminal::{Caret, Size, Terminal};
use std::{collections::VecDeque, ops::Range, time::Instant};

const PAD: Pixels = px(8.);
const MAX_BLOCKS: usize = 64;

struct CommandBlock {
    command: SharedString,
    cwd: Option<String>,
    submitted_at: Instant,
    prompt_revision: u64,
    result: Option<(Option<u8>, f64)>,
}

pub struct Pane {
    pub focus: FocusHandle,
    terminal: Terminal,
    size: Size,
    cell: Pixels,
    line: Pixels,
    origin: Point<Pixels>,
    cursor: Option<(usize, usize, Caret)>,
    scroll_remainder: f32,
    marked: String,
    marked_selection: Range<usize>,
    input_busy: bool,
    composer: Entity<TextareaState>,
    _submit: Subscription,
    composer_error: Option<&'static str>,
    blocks: VecDeque<CommandBlock>,
    show_blocks: bool,
    find: Entity<InputState>,
    _find: Subscription,
    find_open: bool,
    finding: bool,
    found: Option<bool>,
}

impl Pane {
    pub fn shell_context(&self) -> rakit_terminal::ShellContext {
        self.terminal.shell_context()
    }

    pub fn composer_focus(&self, cx: &App) -> FocusHandle {
        self.composer.focus_handle(cx)
    }

    pub fn configure(&self, cx: &App) {
        Prefs::get(cx).configure(&self.terminal);
    }

    pub fn clear(&mut self, cx: &mut Context<Self>) {
        if self.terminal.clear() {
            cx.notify();
        }
    }

    pub fn toggle_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.find_open = !self.find_open;
        self.found = None;
        if self.find_open {
            self.find.focus_handle(cx).focus(window, cx);
        } else {
            self.terminal.clear_search();
            self.focus.focus(window, cx);
        }
        cx.notify();
    }

    fn run_find(&mut self, backwards: bool, cx: &mut Context<Self>) {
        let query = self.find.read(cx).value();
        if self.finding || query.is_empty() {
            return;
        }
        self.finding = true;
        self.found = None;
        let terminal = self.terminal.clone();
        let searched =
            cx.background_spawn(async move { (terminal.find(&query, backwards), query) });
        cx.spawn(async move |pane, cx| {
            let (found, query) = searched.await;
            let _ = pane.update(cx, |pane, cx| {
                pane.finding = false;
                if pane.find_open && pane.find.read(cx).value() == query {
                    pane.found = Some(found);
                } else {
                    pane.terminal.clear_search();
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn new(
        terminal: Terminal,
        size: Size,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let composer = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, 5)
                .submit_on_enter(true)
                .placeholder("Enter a command")
        });
        let submit = cx.subscribe_in(
            &composer,
            window,
            |this, composer, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter { shift: false, .. } => {
                    let draft = composer.read(cx).value();
                    if draft.trim().is_empty() {
                        return;
                    }
                    let shell = this.terminal.shell_context();
                    match this.terminal.submit(&draft) {
                        Ok(()) => {
                            composer.update(cx, |editor, cx| editor.set_value("", window, cx));
                            this.composer_error = None;
                            if this.blocks.len() == MAX_BLOCKS {
                                this.blocks.pop_front();
                            }
                            this.blocks.push_back(CommandBlock {
                                command: draft,
                                cwd: shell.cwd,
                                submitted_at: Instant::now(),
                                prompt_revision: shell.prompt_revision,
                                result: None,
                            });
                            this.focus.focus(window, cx);
                        }
                        Err(error) => this.composer_error = Some(error),
                    }
                    cx.notify();
                }
                InputEvent::Change if this.composer_error.is_some() => {
                    this.composer_error = None;
                    cx.notify();
                }
                _ => {}
            },
        );
        let find = cx.new(|cx| InputState::new(window, cx).placeholder("Find in terminal"));
        let find_events = cx.subscribe(&find, |this, _, event: &InputEvent, cx| match event {
            InputEvent::PressEnter { shift, .. } => this.run_find(*shift, cx),
            InputEvent::Change => {
                this.found = None;
                this.terminal.clear_search();
                cx.notify();
            }
            _ => {}
        });
        Self {
            focus: cx.focus_handle(),
            terminal,
            size,
            cell: px(8.),
            line: Prefs::get(cx).line_height(),
            origin: point(px(0.), px(0.)),
            cursor: None,
            scroll_remainder: 0.,
            marked: String::new(),
            marked_selection: 0..0,
            input_busy: false,
            composer,
            _submit: submit,
            composer_error: None,
            blocks: VecDeque::new(),
            show_blocks: false,
            find,
            _find: find_events,
            find_open: false,
            finding: false,
            found: None,
        }
    }

    fn input(&mut self, bytes: &[u8], cx: &mut Context<Self>) {
        let scrolled = self.terminal.is_scrolled();
        let busy = !self.terminal.send(bytes);
        if scrolled || busy != self.input_busy {
            self.input_busy = busy;
            cx.notify();
        }
    }

    fn cell_at(&self, position: Point<Pixels>) -> (usize, f32) {
        let x = ((position.x - self.origin.x) / self.cell).max(0.);
        let row = ((position.y - self.origin.y) / self.line).max(0.) as usize;
        (row, x)
    }

    fn click(&mut self, event: &MouseDownEvent, cx: &mut Context<Self>) {
        let (row, x) = self.cell_at(event.position);
        if event.modifiers.platform
            && let Some(url) = self.terminal.url_at(row, x as usize)
        {
            cx.open_url(&url);
        } else if event.click_count > 1 {
            self.terminal
                .select_unit(row, x as usize, event.click_count > 2);
        } else {
            self.select(event.position, event.modifiers.shift);
        }
        cx.notify();
    }

    fn select(&self, position: Point<Pixels>, extend: bool) {
        let (row, x) = self.cell_at(position);
        self.terminal
            .select(row, x as usize, x.fract() >= 0.5, extend);
    }

    fn key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let key = &event.keystroke;
        // shortcut: GPUI does not report which Option key is held, so left/right act as both.
        if Prefs::get(cx).settings.option_as_meta
            && key.modifiers.alt
            && !key.modifiers.platform
            && !key.modifiers.control
            && key.key.chars().count() == 1
            && self.marked.is_empty()
        {
            let mut bytes = vec![0x1b];
            if key.modifiers.shift {
                bytes.extend(key.key.to_uppercase().as_bytes());
            } else {
                bytes.extend(key.key.as_bytes());
            }
            self.input(&bytes, cx);
            cx.stop_propagation();
            return;
        }
        if key.modifiers.platform {
            match key.key.as_str() {
                "c" => {
                    if let Some(text) = self.terminal.copy() {
                        cx.write_to_clipboard(ClipboardItem::new_string(text));
                    }
                }
                "v" => {
                    if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                        self.input_busy = !self.terminal.paste(&text);
                        cx.notify();
                    }
                }
                _ => return,
            }
        } else if !self.marked.is_empty() {
            return;
        } else {
            let application = self.terminal.application_cursor();
            let sequence = match key.key.as_str() {
                "enter" => "\r",
                "backspace" => "\x7f",
                "tab" if key.modifiers.shift => "\x1b[Z",
                "tab" => "\t",
                "escape" => "\x1b",
                "up" if application => "\x1bOA",
                "down" if application => "\x1bOB",
                "right" if application => "\x1bOC",
                "left" if application => "\x1bOD",
                "up" => "\x1b[A",
                "down" => "\x1b[B",
                "right" => "\x1b[C",
                "left" => "\x1b[D",
                "home" => "\x1b[H",
                "end" => "\x1b[F",
                "pageup" => "\x1b[5~",
                "pagedown" => "\x1b[6~",
                "delete" => "\x1b[3~",
                key_name if key.modifiers.control && key_name.len() == 1 => {
                    let byte = key_name.as_bytes()[0];
                    if byte.is_ascii_lowercase() || (b'@'..=b'_').contains(&byte) {
                        self.input(&[byte & 0x1f], cx);
                        cx.stop_propagation();
                    }
                    return;
                }
                _ => return,
            };
            self.input(sequence.as_bytes(), cx);
        }
        cx.stop_propagation();
    }
}

impl Render for Pane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let pane = cx.entity();
        let prefs = Prefs::get(cx);
        let theme = prefs.theme;
        let line_height = prefs.line_height();
        let font_size = prefs.font_size();
        let base_font = Font {
            weight: FontWeight(f32::from(prefs.settings.font_weight)),
            ..font(prefs.settings.font_family.clone())
        };
        let background = theme.terminal.background;
        let foreground = theme.terminal.foreground;
        self.line = line_height;
        let border = if self.focus.is_focused(window) {
            theme.accent
        } else {
            theme.line
        };
        let message = self
            .terminal
            .status()
            .or(self.composer_error)
            .or(self.input_busy.then_some("Input buffer is full."));
        let shell = self.terminal.shell_context();
        if let Some(block) = self.blocks.back_mut()
            && block.result.is_none()
            && (shell.prompt_revision > block.prompt_revision || self.terminal.status().is_some())
        {
            let status = (shell.prompt_revision > block.prompt_revision)
                .then_some(shell.exit_status)
                .flatten();
            block.result = Some((status, block.submitted_at.elapsed().as_secs_f64()));
        }
        let blocks = self.show_blocks.then(|| {
            div()
                .id("command-blocks")
                .max_h(px(152.))
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .children(self.blocks.iter().enumerate().rev().map(|(index, block)| {
                    let command = block.command.clone();
                    let status = match block.result {
                        Some((Some(code), seconds)) => format!("Exit {code} · {seconds:.2}s"),
                        Some((None, seconds)) => format!("Ended · {seconds:.2}s"),
                        None => "Running".into(),
                    };
                    div()
                        .id(("command-block", index))
                        .cursor_pointer()
                        .rounded(px(6.))
                        .px(px(8.))
                        .py(px(4.))
                        .text_sm()
                        .text_color(rgb(theme.text))
                        .hover(move |row| row.bg(rgb(theme.raised)))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.composer.update(cx, |editor, cx| {
                                editor.replace_all(command.clone(), window, cx)
                            });
                            this.composer_focus(cx).focus(window, cx);
                        }))
                        .child(div().truncate().child(block.command.clone()))
                        .child(
                            div()
                                .truncate()
                                .text_xs()
                                .text_color(rgb(theme.muted))
                                .child(block.cwd.as_ref().map_or_else(
                                    || status.clone(),
                                    |cwd| format!("{cwd} · {status}"),
                                )),
                        )
                }))
        });
        div()
            .size_full()
            .bg(rgb(theme.frame))
            .p(px(3.))
            .flex()
            .flex_col()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .when(self.find_open, |pane| {
                pane.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(5.))
                        .px(px(3.))
                        .pb(px(4.))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(Input::new(&self.find).aria_label("Find in Terminal")),
                        )
                        .children(self.found.filter(|found| !found).map(|_| {
                            div()
                                .text_sm()
                                .text_color(rgb(theme.warning))
                                .child("No match")
                        }))
                        .child(
                            div()
                                .id("find-previous")
                                .cursor_pointer()
                                .px_1()
                                .text_color(rgb(theme.text))
                                .on_click(cx.listener(|this, _, _, cx| this.run_find(true, cx)))
                                .child("↑"),
                        )
                        .child(
                            div()
                                .id("find-next")
                                .cursor_pointer()
                                .px_1()
                                .text_color(rgb(theme.text))
                                .on_click(cx.listener(|this, _, _, cx| this.run_find(false, cx)))
                                .child("↓"),
                        )
                        .child(
                            div()
                                .id("close-find")
                                .cursor_pointer()
                                .px_1()
                                .text_color(rgb(theme.text))
                                .on_click(
                                    cx.listener(|this, _, window, cx| this.toggle_find(window, cx)),
                                )
                                .child("×"),
                        ),
                )
            })
            .child(
                div()
                    .flex_1()
                    .min_h(px(0.))
                    .relative()
                    .rounded(px(10.))
                    .border_1()
                    .border_color(rgb(border))
                    .overflow_hidden()
                    .bg(rgb(background))
                    .on_scroll(cx.listener(|this, event: &ScrollEvent, _, cx| {
                        this.scroll_remainder += event.delta.pixel_delta(this.line).y / this.line;
                        let lines = this.scroll_remainder.trunc() as i32;
                        if lines != 0 {
                            this.scroll_remainder -= lines as f32;
                            this.terminal.scroll_lines(lines);
                            cx.notify();
                        }
                    }))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, event: &MouseDownEvent, window, cx| {
                            this.focus.focus(window, cx);
                            this.click(event, cx);
                        }),
                    )
                    .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                        if event.pressed_button == Some(MouseButton::Left) {
                            this.select(event.position, true);
                            cx.notify();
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
                                let origin = bounds.origin + point(PAD, PAD);
                                let available = bounds.size - size(PAD * 2., PAD * 2.);
                                let size = Size {
                                    cols: (available.width / cell).clamp(2., 500.) as u16,
                                    rows: (available.height / line_height).clamp(2., 300.) as u16,
                                };
                                let (frame, marked, focus) = pane.update(cx, |pane, _| {
                                    pane.origin = origin;
                                    pane.cell = cell;
                                    if size != pane.size {
                                        pane.size = size;
                                        pane.terminal.resize(size);
                                    }
                                    let frame = pane.terminal.frame();
                                    pane.cursor = frame.cursor;
                                    (frame, pane.marked.clone(), pane.focus.clone())
                                });
                                window.handle_input(
                                    &focus,
                                    ElementInputHandler::new(bounds, pane.clone()),
                                    cx,
                                );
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
                                    let cell = run.text.is_ascii().then_some(cell);
                                    let metrics = (font_size, line_height);
                                    paint_text(
                                        run.text, font, run.fg, cell, metrics, start, window, cx,
                                    );
                                }
                                if let Some((row, col, caret)) = frame.cursor {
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
                                    if !marked.is_empty() {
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
                                        let _ = line.paint(
                                            start,
                                            line_height,
                                            TextAlign::Left,
                                            None,
                                            window,
                                            cx,
                                        );
                                    }
                                }
                            },
                        )
                        .size_full(),
                    ),
            )
            .children(blocks)
            .child(
                Textarea::new(&self.composer)
                    .disabled(shell.busy)
                    .aria_label("Terminal command"),
            )
            .child(
                div()
                    .h(px(26.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .min_w_0()
                    .px_2()
                    .text_sm()
                    .text_color(rgb(if message.is_some() {
                        theme.warning
                    } else {
                        theme.muted
                    }))
                    .truncate()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(message.map(str::to_owned).or(shell.cwd).unwrap_or_default()),
                    )
                    .when(!self.blocks.is_empty(), |row| {
                        row.child(
                            div()
                                .id("toggle-command-blocks")
                                .cursor_pointer()
                                .ml(px(6.))
                                .child("Commands")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.show_blocks = !this.show_blocks;
                                    cx.notify();
                                })),
                        )
                    }),
            )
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
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.marked.is_empty() {
            self.marked.clear();
            self.marked_selection = 0..0;
            cx.notify();
        }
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
        let (row, col, _) = self.cursor?;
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
