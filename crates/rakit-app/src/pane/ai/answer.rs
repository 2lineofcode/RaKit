use super::*;

/// One fenced block of an answer.
struct CodeBlock {
    ask: u64,
    at: usize,
    language: String,
    code: String,
    usable: bool,
    font: SharedString,
    size: Pixels,
}

/// Paragraphs sit close, so an answer reads like terminal output rather than a
/// web page.
fn answer_style() -> TextViewStyle {
    TextViewStyle::default().paragraph_gap(rems(0.5))
}

impl Pane {
    /// One question and its answer, as a block of the output.
    pub(in crate::pane) fn ai_card(&self, index: usize, cx: &mut Context<Self>) -> Div {
        let theme = Prefs::get(cx).theme;
        let ask = &self.history.asks[index];
        let id = ask.id;
        let waiting = self
            .ai
            .pending
            .as_ref()
            .is_some_and(|pending| pending.entry == Some(id));
        let current = ask.scope == self.ai.scope;
        let retry = !waiting
            && current
            && ask
                .result
                .as_ref()
                .is_some_and(|result| result.as_ref().map_or(true, |answer| answer.truncated));
        let prefs = Prefs::get(cx);
        let mono = prefs.terminal_font(cx);
        let mono_size = prefs.font_size();
        let answer = ask.result.as_ref().and_then(|result| result.as_ref().ok());
        let mut actions = div().flex().flex_none().items_center();
        if let Some(answer) = answer {
            let text = answer.text.clone();
            actions = actions.child(
                icon_button(("ai-copy", id), "copy", t("Copy response"), theme).on_click(
                    move |_, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                    },
                ),
            );
        }
        if retry {
            let request = ask.request.clone();
            actions = actions.child(
                icon_button(("ai-retry", id), "refresh", t("Retry"), theme).on_click(cx.listener(
                    move |pane, _, window, cx| {
                        pane.send_manual_ai(request.clone(), Some(id), window, cx);
                    },
                )),
            );
        }
        let close = if waiting { t("Cancel") } else { t("Close") };
        actions = actions.child(icon_button(("ai-close", id), "x", close, theme).on_click(
            cx.listener(move |pane, _, window, cx| {
                if waiting {
                    pane.cancel_question();
                }
                pane.history.asks.retain(|ask| ask.id != id);
                pane.history.rebuild();
                pane.composer.focus_handle(cx).focus(window, cx);
                cx.notify();
            }),
        ));
        let tint = |color: u32, alpha: u32| rgba((color << 8) | alpha);
        // Who answered and what was asked; the actions stay on the first line.
        let header = div()
            .flex()
            .items_start()
            .gap(px(10.))
            .child(
                div()
                    .flex_none()
                    .size(px(26.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(8.))
                    .bg(tint(theme.accent, 0x26))
                    .child(icon("sparkles", 14., theme.accent)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .text_size(ui_text(11.))
                            .line_height(ui_text(14.))
                            .text_color(rgb(theme.muted))
                            .child(t("Ask AI")),
                    )
                    .child(
                        div()
                            .whitespace_normal()
                            .text_size(ui_text(13.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(theme.heading))
                            .child(ask.request.question.clone()),
                    ),
            )
            .child(actions);
        let body = div().flex().flex_col().gap(px(10.));
        let body = match &ask.result {
            None => body.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_color(rgb(theme.muted))
                    .child(spinner(theme, cx))
                    .child(t("Waiting for AI…")),
            ),
            Some(Err(error)) => body.child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(div().text_color(rgb(theme.error)).child(t(error)))
                    .child(
                        div()
                            .id(("ai-settings", id))
                            .cursor_pointer()
                            .text_color(rgb(theme.accent))
                            .hover(|link| link.underline())
                            .child(t("Open Settings"))
                            .on_click(|_, window, cx| {
                                window.dispatch_action(Box::new(OpenAiSettings), cx);
                            }),
                    ),
            ),
            Some(Ok(answer)) => {
                // A cut off command must not be offered for use.
                let usable = !answer.truncated;
                let content: Vec<AnyElement> = ai_answer::parts(&answer.text)
                    .into_iter()
                    .enumerate()
                    .map(|(at, part)| match part {
                        ai_answer::Part::Text(text) => {
                            let name = SharedString::from(format!("ai-markdown-{id}-{at}"));
                            div()
                                .w_full()
                                .max_w(px(720.))
                                .whitespace_normal()
                                .child(
                                    TextView::markdown(name, text)
                                        .selectable(true)
                                        .style(answer_style())
                                        .markdown_extensions(
                                            MarkdownExtensions::default().raw_html(false),
                                        )
                                        .link(|_, _| None)
                                        .image_source(|_| {
                                            ImageSource::Custom(std::sync::Arc::new(|_, _| None))
                                        }),
                                )
                                .into_any_element()
                        }
                        ai_answer::Part::Code { language, code } => {
                            let block = CodeBlock {
                                ask: id,
                                at,
                                language,
                                code,
                                usable,
                                font: mono.clone().into(),
                                size: mono_size,
                            };
                            self.ai_code(block, theme, cx)
                        }
                    })
                    .collect();
                body.children(content)
                    .when(answer.truncated, |body| {
                        body.child(
                            div()
                                .text_color(rgb(theme.warning))
                                .child(t("The AI response was cut off.")),
                        )
                    })
                    .when(!ask.sources.is_empty(), |body| {
                        body.child(
                            div()
                                .id(("ai-sources", id))
                                .flex()
                                .items_center()
                                .gap_1()
                                .cursor_pointer()
                                .text_color(rgb(theme.secondary))
                                .child(icon(
                                    if ask.show_sources {
                                        "chevron-down"
                                    } else {
                                        "chevron-right"
                                    },
                                    12.,
                                    theme.secondary,
                                ))
                                .child(t("Sources"))
                                .on_click(cx.listener(move |pane, _, _, cx| {
                                    if let Some(ask) =
                                        pane.history.asks.iter_mut().find(|ask| ask.id == id)
                                    {
                                        ask.show_sources = !ask.show_sources;
                                        cx.notify();
                                    }
                                })),
                        )
                    })
                    .when(ask.show_sources, |body| {
                        body.children(ask.sources.iter().map(|source| {
                            div().text_color(rgb(theme.secondary)).child(format!(
                                "{}:{}–{}",
                                source.path, source.start_line, source.end_line
                            ))
                        }))
                    })
            }
        };
        div()
            .w_full()
            .px(px(18.))
            .py(px(14.))
            .font_family(".SystemUIFont")
            .text_size(ui_text(12.))
            .line_height(relative(1.5))
            .text_color(rgb(theme.text))
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(header)
            .child(div().h(px(1.)).bg(tint(theme.heading, 0x12)))
            .child(div().text_size(ui_text(13.)).child(body))
    }

    /// A code block of an answer. Shell commands get a row each.
    fn ai_code(&self, block: CodeBlock, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        let CodeBlock {
            ask,
            at,
            language,
            code,
            usable,
            font,
            size,
        } = block;
        let tint = |alpha: u32| rgba((theme.heading << 8) | alpha);
        let steps = ai_answer::steps(&language, &code);
        let commands = steps.as_ref().map_or(1, |steps| {
            steps
                .iter()
                .filter(|step| matches!(step, ai_answer::Step::Command(_)))
                .count()
        });
        let copy = |id: SharedString, label: &'static str, text: String| {
            icon_button(id, "copy", t(label), theme)
                .size(px(crate::ui::COMPACT_HEIGHT))
                .on_click(move |_, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                })
        };
        let name = if language.is_empty() {
            "shell".to_owned()
        } else {
            language.clone()
        };
        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .h(px(30.))
            .pl(px(12.))
            .pr(px(4.))
            .border_b_1()
            .border_color(tint(0x12))
            .text_size(ui_text(11.))
            .text_color(rgb(theme.muted))
            .child(name)
            .when(usable, |header| {
                let label = if commands > 1 {
                    "Copy all"
                } else {
                    "Copy command"
                };
                let id = SharedString::from(format!("ai-code-{ask}-{at}"));
                header.child(copy(id, label, code.clone()))
            });
        let text = |code: String| {
            let highlights = ai_answer::highlights(&code, theme);
            div()
                .flex_1()
                .min_w_0()
                .whitespace_normal()
                .font_family(font.clone())
                .text_size(size)
                .text_color(rgb(theme.text))
                .child(StyledText::new(code).with_highlights(highlights))
        };
        let rows: Vec<AnyElement> = match steps {
            None => vec![
                div()
                    .flex()
                    .px(px(12.))
                    .py(px(6.))
                    .child(text(code.clone()))
                    .into_any_element(),
            ],
            Some(steps) => steps
                .into_iter()
                .enumerate()
                .map(|(step, content)| match content {
                    ai_answer::Step::Note(note) => div()
                        .px(px(12.))
                        .pt(px(if step == 0 { 4. } else { 10. }))
                        .pb(px(2.))
                        .text_size(ui_text(11.))
                        .text_color(rgb(theme.muted))
                        .child(note)
                        .into_any_element(),
                    ai_answer::Step::Command(command) => {
                        let id =
                            |kind: &str| SharedString::from(format!("ai-{kind}-{ask}-{at}-{step}"));
                        let insert = command.clone();
                        div()
                            .id(id("row"))
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .min_h(px(30.))
                            .pl(px(12.))
                            .pr(px(4.))
                            .py(px(3.))
                            .hover(move |row| row.bg(tint(0x0c)))
                            .child(
                                div()
                                    .flex_none()
                                    .font_family(font.clone())
                                    .text_size(size)
                                    .text_color(rgb(theme.muted))
                                    .child("❯"),
                            )
                            .child(text(command.clone()))
                            .when(usable, |row| {
                                row.child(
                                    icon_button(
                                        id("insert"),
                                        "terminal",
                                        t("Insert into composer"),
                                        theme,
                                    )
                                    .size(px(crate::ui::COMPACT_HEIGHT))
                                    .on_click(cx.listener(
                                        move |pane, _, window, cx| {
                                            pane.compose(&insert, window, cx);
                                        },
                                    )),
                                )
                                .child(copy(
                                    id("copy"),
                                    "Copy command",
                                    command,
                                ))
                            })
                            .into_any_element()
                    }
                })
                .collect(),
        };
        div()
            .w_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .rounded(px(crate::ui::CARD_RADIUS))
            .border_1()
            .border_color(tint(0x14))
            .bg(rgb(theme.terminal.background))
            .child(header)
            .child(div().flex().flex_col().py(px(4.)).children(rows))
            .into_any_element()
    }
}
