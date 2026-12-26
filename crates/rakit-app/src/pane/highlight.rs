//! Command coloring in the composer, with RaKit's token colors.

use super::Pane;
use crate::prefs::Prefs;
use gpui::{prelude::*, *};
use gpui_kit::component::input::TextDecoration;
use rakit_terminal::completion::{self, ShellCatalog, Token, TokenKind};
use std::{collections::HashMap, sync::Arc, time::Duration};

/// How many distinct command names one draft may have looked up.
const NAMES: usize = 16;

#[derive(Default)]
pub(super) struct Highlight {
    draft: String,
    catalog: Arc<ShellCatalog>,
    known: HashMap<String, Option<bool>>,
    lookup: Option<Task<()>>,
}

impl Pane {
    /// Recolor the composer after an edit or a new prompt.
    pub(super) fn highlight(&mut self, cx: &mut Context<Self>) {
        let draft = self.composer.read(cx).value().to_string();
        let shell = self.terminal.shell_context();
        let remote = shell.remote;
        let catalog = if remote {
            shell.remote_catalog
        } else {
            shell.catalog
        };
        let fresh = Arc::ptr_eq(&catalog, &self.highlight.catalog);
        if fresh && draft == self.highlight.draft {
            return;
        }
        if !fresh {
            self.highlight.known.clear();
        }
        self.highlight.draft = draft;
        self.highlight.catalog = catalog.clone();
        let tokens = completion::tokens(&self.highlight.draft);
        self.decorate(&tokens, cx);

        let mut names: Vec<String> = Vec::new();
        for name in tokens.iter().filter_map(|token| token.command.as_ref()) {
            if !self.highlight.known.contains_key(name) && !names.contains(name) {
                names.push(name.clone());
            }
        }
        names.truncate(NAMES);
        self.highlight.lookup = (!names.is_empty()).then(|| {
            cx.spawn(async move |pane, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(120))
                    .await;
                let found = cx
                    .background_spawn(async move {
                        names
                            .into_iter()
                            .map(|name| {
                                let known = if remote {
                                    completion::remote_command_status(&catalog, &name)
                                } else {
                                    completion::command_status(&catalog, &name)
                                };
                                (name, known)
                            })
                            .collect::<Vec<_>>()
                    })
                    .await;
                let _ = pane.update(cx, |pane, cx| {
                    pane.highlight.known.extend(found);
                    let tokens = completion::tokens(&pane.highlight.draft);
                    pane.decorate(&tokens, cx);
                });
            })
        });
    }

    fn decorate(&mut self, tokens: &[Token], cx: &mut Context<Self>) {
        let theme = Prefs::get(cx).theme;
        let color = |color: u32| HighlightStyle {
            color: Some(rgb(color).into()),
            ..Default::default()
        };
        // `??` is the Ask AI prefix, not an unknown command.
        if self.highlight.draft.starts_with("?? ") {
            let prefix = TextDecoration::new(0..2, color(theme.accent));
            self.composer
                .update(cx, |editor, cx| editor.set_decorations(vec![prefix], cx));
            return;
        }
        let decorations = tokens
            .iter()
            .filter_map(|token| {
                let style = match token.kind {
                    TokenKind::Text => return None,
                    TokenKind::Command => {
                        match token
                            .command
                            .as_ref()
                            .and_then(|name| self.highlight.known.get(name).copied().flatten())
                        {
                            Some(true) => color(theme.success),
                            Some(false) => HighlightStyle {
                                underline: Some(UnderlineStyle {
                                    thickness: px(1.),
                                    color: Some(rgb(theme.error).into()),
                                    wavy: false,
                                }),
                                ..Default::default()
                            },
                            None => return None,
                        }
                    }
                    TokenKind::String => color(theme.syntax_string),
                    TokenKind::Variable => color(theme.accent),
                    TokenKind::Operator => color(theme.secondary),
                    TokenKind::Flag => color(theme.terminal.ansi[6]),
                    TokenKind::Number => color(theme.syntax_number),
                    TokenKind::Comment => HighlightStyle {
                        font_style: Some(FontStyle::Italic),
                        ..color(theme.muted)
                    },
                };
                Some(TextDecoration::new(token.range.clone(), style))
            })
            .collect();
        self.composer
            .update(cx, |editor, cx| editor.set_decorations(decorations, cx));
    }
}
