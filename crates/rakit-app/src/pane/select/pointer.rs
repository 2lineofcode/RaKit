use super::*;
use crate::prefs::Prefs;

impl Pane {
    /// A press on a line's text: place the caret, or take the word or the line.
    pub(in crate::pane) fn press_text(
        &mut self,
        at: Pos,
        event: &MouseDownEvent,
        cx: &mut Context<Self>,
    ) {
        let Some(block) = self.history.blocks.iter().find(|b| b.id == at.block) else {
            return;
        };
        let text = line_text(block, at.part, at.line);
        let span = match event.click_count {
            2 => {
                let settings = &Prefs::get(cx).settings;
                Some(double_click(
                    text,
                    at.byte,
                    settings.smart_select,
                    &settings.word_chars,
                ))
            }
            3.. => Some(0..text.len()),
            _ => None,
        };
        let held = self.history.selection.filter(|_| event.modifiers.shift);
        self.history.selection = Some(match (span, held) {
            (Some(span), _) => Selection {
                anchor: Pos {
                    byte: span.start,
                    ..at
                },
                head: Pos {
                    byte: span.end,
                    ..at
                },
                dragging: false,
            },
            (None, Some(selection)) => Selection {
                head: at,
                dragging: true,
                ..selection
            },
            (None, None) => Selection {
                anchor: at,
                head: at,
                dragging: true,
            },
        });
        cx.notify();
    }

    pub(in crate::pane) fn drag_text(&mut self, to: Pos, cx: &mut Context<Self>) {
        if let Some(selection) = &mut self.history.selection
            && selection.dragging
            && selection.head != to
        {
            selection.head = to;
            cx.notify();
        }
    }

    /// The end of a press: a click that never moved follows the link under it.
    pub(in crate::pane) fn release_text(
        &mut self,
        at: Pos,
        anchor: Option<Point<Pixels>>,
        event: &MouseUpEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(selection) = &mut self.history.selection else {
            return;
        };
        selection.dragging = false;
        if !selection.is_empty() || event.click_count != 1 {
            return;
        }
        let Some(block) = self.history.blocks.iter().find(|b| b.id == at.block) else {
            return;
        };
        let text = line_text(block, at.part, at.line);
        if at.part == 1
            && let Some(link) = links(text).into_iter().find(|link| link.contains(&at.byte))
        {
            cx.open_url(&text[link]);
        } else if anchor.is_none() {
            // Blank space beside a name is not the name.
        } else if event.modifiers.platform {
            let window = window.window_handle();
            self.with_path(at, Default::default(), cx, move |pane, found, cx| {
                if found.session == 0 {
                    return cx.open_with_system(&found.path);
                }
                // The connection may have ended while the server was asked.
                if pane.terminal.shell_context().remote_session != found.session {
                    return;
                }
                let Some(path) = found.path.to_str().map(str::to_owned) else {
                    return;
                };
                let pane = cx.entity();
                cx.defer(move |cx| {
                    let _ = window.update(cx, |_, window, cx| {
                        if found.folder {
                            pane.update(cx, |pane, cx| pane.change_directory(&path, window, cx));
                        } else {
                            window
                                .dispatch_action(Box::new(crate::workspace::PreviewPath(path)), cx);
                        }
                    });
                });
            });
        } else if at.part == 1
            && !event.modifiers.modified()
            && let Some(position) = anchor
        {
            // A plain click on a path offers what to do with it.
            let window = window.window_handle();
            self.with_path(at, Default::default(), cx, move |_, path, cx| {
                let pane = cx.entity();
                cx.defer(move |cx| {
                    let _ = window.update(cx, |_, window, cx| {
                        pane.update(cx, |pane, cx| {
                            pane.open_path_menu(at.block, position, path, window, cx)
                        });
                    });
                });
            });
        }
    }
}
