use super::*;

impl NoteEditor {
    fn line(
        &self,
        range: Range<usize>,
        size: f32,
        theme: Theme,
        number: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let preview = self.live;
        let info = self.document.line(&range);
        let selection = preview.then_some(&self.selection);
        let (runs, cuts) = self.document.runs(&range, selection);
        let font = if info.code || !preview {
            font("Menlo")
        } else {
            font(".SystemUIFont")
        };
        // RaKit's sizes at the default 14px text: size, line, weight and padding.
        let (scale, leading, weight, top, bottom) = match (preview, info.code, info.heading) {
            (true, true, _) => (12. / 14., 1.85, FontWeight::NORMAL, 0., 0.),
            (true, false, 1) => (2., 1.45, FontWeight::BOLD, 12., 6.),
            (true, false, 2) => (23. / 14., 1.5, FontWeight(650.), 10., 4.),
            (true, false, 3) => (19. / 14., 1.5, FontWeight::SEMIBOLD, 8., 3.),
            (true, false, 4..) => (15. / 14., 1.85, FontWeight(650.), 0., 0.),
            // Room between neighbouring lines of text; a blank line needs none.
            (true, false, 0) if !range.is_empty() => (1., 1.85, FontWeight::NORMAL, 4., 4.),
            _ => (1., 1.85, FontWeight::NORMAL, 0., 0.),
        };
        let size = px(size * scale);
        let line_height = (size * leading).round();
        let mut text = String::new();
        let mut segments = Vec::new();
        let mut styled: Vec<TextRun> = Vec::new();
        let run = |len: usize, style: Style, marker: bool| {
            let color = if style.syntax || style.muted || marker {
                theme.muted
            } else if style.link {
                theme.accent
            } else if info.quote {
                theme.secondary
            } else if info.heading > 0 && preview {
                theme.heading
            } else {
                theme.text
            };
            let mut font = font.clone();
            if style.code && !style.syntax {
                font.family = "Menlo".into();
            }
            if info.heading > 0 && preview {
                font.weight = weight;
            }
            if style.bold {
                font.weight = FontWeight::BOLD;
            }
            if style.italic {
                font.style = FontStyle::Italic;
            }
            TextRun {
                len,
                font,
                color: rgb(color).into(),
                background_color: (style.code && !style.syntax).then(|| rgb(theme.control).into()),
                underline: style.link.then_some(UnderlineStyle {
                    thickness: px(1.),
                    ..Default::default()
                }),
                strikethrough: style.strike.then_some(StrikethroughStyle {
                    thickness: px(1.),
                    ..Default::default()
                }),
            }
        };
        let mut at = range.start;
        let push_source = |from: usize,
                           to: usize,
                           text: &mut String,
                           segments: &mut Vec<Segment>,
                           styled: &mut Vec<TextRun>| {
            if from >= to {
                return;
            }
            let start = text.len();
            text.push_str(&self.text[from..to]);
            segments.push(Segment {
                source: from..to,
                display: start..text.len(),
                with: None,
            });
            for (span, style) in &runs {
                let low = span.start.max(from);
                let high = span.end.min(to);
                if low < high {
                    styled.push(run(high - low, *style, false));
                }
            }
        };
        for Cut { range: cut, with } in cuts {
            push_source(at, cut.start, &mut text, &mut segments, &mut styled);
            let shown = match with {
                Replace::Hidden => "",
                Replace::Bullet => "•",
                // Room for the box that `paint` draws, and air before the label.
                Replace::Task(_) => "\u{2003}\u{2005}",
            };
            let start = text.len();
            text.push_str(shown);
            if !shown.is_empty() {
                styled.push(run(shown.len(), Style::default(), true));
            }
            segments.push(Segment {
                source: cut.clone(),
                display: start..text.len(),
                with: Some(with),
            });
            at = cut.end;
        }
        push_source(at, range.end, &mut text, &mut segments, &mut styled);
        if segments.is_empty() {
            segments.push(Segment {
                source: range.clone(),
                display: 0..0,
                with: None,
            });
        }
        let cursor = self.cursor();
        let placeholder = self.text.is_empty();
        if placeholder {
            text = t("Start writing in Markdown…").to_owned();
            styled = vec![run(text.len(), Style::default(), true)];
        }
        let element = LineElement {
            editor: cx.entity(),
            range: range.clone(),
            text: text.into(),
            runs: styled,
            size,
            line_height,
            segments: Rc::new(segments),
            selection: self.selection.clone(),
            caret: (self.selection.is_empty() && range.start <= cursor && cursor <= range.end)
                .then_some(cursor),
            theme,
            blink: self.blink,
        };
        div()
            .relative()
            .w_full()
            .when(info.quote && preview, |line| {
                line.border_l_2()
                    .border_color(rgb(theme.accent))
                    .pl(px(14.))
            })
            .when(info.code && preview, |line| {
                line.bg(rgb(theme.panel)).px(px(12.))
            })
            .pt(px(top))
            .pb(px(bottom))
            // A rule under the two largest headings.
            .when(preview && matches!(info.heading, 1 | 2), |line| {
                line.pb(px(bottom + 4.))
                    .mb(px(6.))
                    .border_b_1()
                    .border_color(rgb(theme.line))
            })
            .when(!range.is_empty(), |line| {
                line.child(line_number(number, px(top), line_height, theme))
            })
            .when(
                info.rule && preview && !text_selected(&self.selection, &range),
                |line| {
                    line.min_h(px(22.)).child(
                        div()
                            .absolute()
                            .top(relative(0.5))
                            .left_0()
                            .w_full()
                            .h(px(1.))
                            .bg(rgb(theme.line)),
                    )
                },
            )
            .child(element)
            .into_any_element()
    }

    fn widget(
        &mut self,
        block: document::Block,
        index: usize,
        size: f32,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if block.kind == BlockKind::Table {
            return table::render(self, block.range, size, theme, window, cx);
        }
        let source = rich::prepare(&self.text[block.range.clone()]);
        let start = block.range.start;
        div()
            .id(("note-block", index))
            .w_full()
            .py(px(4.))
            .cursor_text()
            .child(
                TextView::markdown(("note-widget", index), source)
                    .markdown_extensions(self.extensions())
                    .on_link_click(|url, _, _, cx| open_link(url, cx)),
            )
            .children(
                self.document
                    .shells
                    .binary_search_by_key(&start, |(at, _)| *at)
                    .ok()
                    .map(|index| {
                        let command = self.document.shells[index].1.clone();
                        crate::ui::button(("note-runbook", index), t("Send to terminal"), theme)
                            .tab_index(0)
                            .on_click(cx.listener(move |_, _, _, cx| {
                                cx.emit(Event::Command(command.clone()))
                            }))
                    }),
            )
            // A double click opens the source, so links stay clickable.
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |editor, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    if event.click_count == 2 {
                        window.focus(&editor.focus, cx);
                        editor.move_to(start, cx);
                    }
                }),
            )
            .into_any_element()
    }

    pub fn render_body(
        &mut self,
        size: f32,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let blocks: Vec<document::Block> = if self.live {
            self.document.widgets(&self.selection).cloned().collect()
        } else {
            Vec::new()
        };
        self.rows.borrow_mut().clear();
        let mut body = div().flex().flex_col().w_full();
        let mut blocks = blocks.into_iter().peekable();
        let mut at = 0;
        let mut index = 0;
        let mut number = 1;
        let mut counted = 0;
        loop {
            let start = at.min(self.text.len());
            number += self.text.as_bytes()[counted..start]
                .iter()
                .filter(|byte| **byte == b'\n')
                .count();
            counted = start;
            if let Some(block) = blocks.peek()
                && block.range.start <= at
            {
                let block = blocks.next().unwrap_or_else(|| unreachable!());
                let end = block.range.end;
                body = body.child(self.widget(block, index, size, theme, window, cx));
                index += 1;
                if end >= self.text.len() {
                    break;
                }
                at = end + 1;
                continue;
            }
            let end = document::line_end(&self.text, at);
            body = body.child(self.line(at..end, size, theme, number, cx));
            if end >= self.text.len() {
                break;
            }
            at = end + 1;
        }
        body
    }
}

/// The source line number in the left margin of the text column.
fn line_number(number: usize, top: Pixels, height: Pixels, theme: Theme) -> Div {
    div()
        .absolute()
        .top(top)
        .left(px(-44.))
        .w(px(32.))
        .h(height)
        .flex()
        .items_center()
        .justify_end()
        .font_family("Menlo")
        .text_size(crate::prefs::ui_text(11.))
        .text_color(rgba((theme.muted << 8) | 0x99))
        .child(number.to_string())
}

fn text_selected(selection: &Range<usize>, line: &Range<usize>) -> bool {
    selection.start <= line.end && selection.end >= line.start
}

/// The checkbox of a task, centered on its line.
fn task_box(
    origin: Point<Pixels>,
    line_height: Pixels,
    size_px: Pixels,
    done: bool,
    theme: Theme,
    window: &mut Window,
) {
    let side = (size_px * 1.05).round();
    let at = origin + point(px(0.), ((line_height - side) / 2.).round());
    window.paint_quad(quad(
        Bounds::new(at, size(side, side)),
        px(4.),
        rgb(if done {
            theme.accent
        } else {
            theme.terminal.background
        }),
        px(1.5),
        rgb(if done {
            theme.accent
        } else {
            theme.control_border
        }),
        BorderStyle::Solid,
    ));
    if done {
        let mut check = PathBuilder::stroke(px(1.8));
        check.move_to(at + point(side * 0.24, side * 0.52));
        check.line_to(at + point(side * 0.43, side * 0.70));
        check.line_to(at + point(side * 0.77, side * 0.32));
        if let Ok(path) = check.build() {
            window.paint_path(path, rgb(theme.accent_contrast));
        }
    }
}

struct LineElement {
    editor: Entity<NoteEditor>,
    range: Range<usize>,
    text: SharedString,
    runs: Vec<TextRun>,
    size: Pixels,
    line_height: Pixels,
    segments: Rc<Vec<Segment>>,
    selection: Range<usize>,
    caret: Option<usize>,
    theme: Theme,
    blink: bool,
}

impl Element for LineElement {
    type RequestLayoutState = Rc<RefCell<Option<Rc<WrappedLine>>>>;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        _: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let shaped: Self::RequestLayoutState = Rc::default();
        let measured = shaped.clone();
        let text = self.text.clone();
        let runs = self.runs.clone();
        let (size_px, line_height) = (self.size, self.line_height);
        let mut style = Style_::default();
        style.size.width = relative(1.).into();
        let id = window.request_measured_layout(style, move |known, available, window, _| {
            let width = known.width.or(match available.width {
                AvailableSpace::Definite(width) => Some(width),
                _ => None,
            });
            let line = window
                .text_system()
                .shape_text(text.clone(), size_px, &runs, width, None)
                .ok()
                .and_then(|mut lines| (!lines.is_empty()).then(|| lines.remove(0)));
            let measured_size = line
                .as_ref()
                .map_or(size(px(0.), line_height), |line| line.size(line_height));
            *measured.borrow_mut() = line.map(Rc::new);
            size(width.unwrap_or(measured_size.width), measured_size.height)
        });
        (id, shaped)
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        shaped: &mut Self::RequestLayoutState,
        _: &mut Window,
        cx: &mut App,
    ) {
        if let Some(line) = shaped.borrow().clone() {
            self.editor.read(cx).rows.borrow_mut().push(Row {
                range: self.range.clone(),
                bounds,
                line,
                line_height: self.line_height,
                segments: self.segments.clone(),
            });
        }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        shaped: &mut Self::RequestLayoutState,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(line) = shaped.borrow().clone() else {
            return;
        };
        let height = self.line_height;
        for segment in self.segments.iter() {
            if let Some(Replace::Task(done)) = segment.with {
                let at = line
                    .position_for_index(segment.display.start, height)
                    .unwrap_or_default();
                task_box(
                    bounds.origin + at,
                    height,
                    self.size,
                    done,
                    self.theme,
                    window,
                );
            }
        }
        let position = |at: usize| {
            line.position_for_index(to_display(&self.segments, at), height)
                .unwrap_or_default()
        };
        let from = self.selection.start.max(self.range.start);
        let to = self.selection.end.min(self.range.end);
        let newline = self.selection.end > self.range.end && self.selection.start <= self.range.end;
        if !self.selection.is_empty() && (from < to || newline) {
            let start = position(from.min(self.range.end));
            let mut end = position(to.max(from.min(self.range.end)));
            if newline {
                end.x += px(6.);
            }
            let color = rgb(self.theme.accent_soft);
            let mut y = start.y;
            while y <= end.y {
                let left = if y == start.y { start.x } else { px(0.) };
                let right = if y == end.y { end.x } else { bounds.size.width };
                window.paint_quad(fill(
                    Bounds::new(
                        bounds.origin + point(left, y),
                        size((right - left).max(px(0.)), height),
                    ),
                    color,
                ));
                y += height;
            }
        }
        let _ = line.paint_background(bounds.origin, height, TextAlign::Left, None, window, cx);
        let _ = line.paint(bounds.origin, height, TextAlign::Left, None, window, cx);
        if let Some(caret) = self.caret
            && !self.blink
            && self.editor.read(cx).focus.is_focused(window)
        {
            window.paint_quad(fill(
                Bounds::new(bounds.origin + position(caret), size(px(1.5), height)),
                rgb(self.theme.cursor),
            ));
        }
    }
}

type Style_ = gpui::Style;
