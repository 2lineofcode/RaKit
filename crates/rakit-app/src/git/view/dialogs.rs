use super::*;

impl GitPanel {
    pub(super) fn action_dialog(
        &self,
        theme: Theme,
        height: Pixels,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (ask, title) = self.ask.as_ref()?;
        let manager = matches!(ask, Ask::Worktrees(_));
        let stash = !manager && self.offers_stash();
        let (action, selection, mode) = match ask {
            Ask::Commit(action, selection, mode) => (*action, selection.as_str(), *mode),
            _ => ("", "", ""),
        };
        let (field, multiline) = if manager {
            ("", false)
        } else if stash {
            (t("Optional stash message"), false)
        } else {
            match action {
                "squash" | "reword" => (t("Commit message"), true),
                "rebase" => (t("Destination revision"), false),
                "branch" => (t("New branch name"), false),
                "tag" => (t("New tag name"), false),
                "" => (*title, false),
                _ => ("", false),
            }
        };
        let (title, submit, detail, kind) = if manager {
            (*title, t("New agent worktree (W)"), "", ui::Kind::Primary)
        } else if stash {
            (
                t("Stash Current Local Changes"),
                t("Stash and continue"),
                t("Commit or stash changes before changing revisions."),
                ui::Kind::Primary,
            )
        } else if action.is_empty() {
            (*title, t("Continue"), "", ui::Kind::Primary)
        } else {
            commit_action_labels(action, mode)
        };
        let input = if stash {
            &self.stash_message
        } else {
            &self.answer
        };
        let ready = !self.busy
            && if manager {
                !self.loading
            } else if stash {
                self.stash_message_valid(cx)
            } else if action.is_empty() {
                !input.read(cx).value().trim().is_empty()
            } else {
                self.action_ready(action, cx)
            };
        let error = if stash {
            (!self.stash_message_valid(cx)).then_some(t(
                "Enter an optional stash message up to 128 UTF-8 bytes without control characters.",
            ))
        } else if multiline
            && !super::super::commit_message_valid(&self.rewrite_message.read(cx).value())
        {
            Some(t(
                "Enter a commit message up to 8 KiB without control characters.",
            ))
        } else {
            self.error.as_deref()
        };
        let context =
            selection
                .split_once(':')
                .and_then(|(_, target)| target.split_once(':'))
                .map(|(branch, hashes)| {
                    let branch = if branch == "-" {
                        t("Detached HEAD")
                    } else {
                        branch.trim_start_matches("refs/heads/")
                    };
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(6.))
                        .child(icon("git-branch", 14., theme.muted))
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_color(rgb(theme.secondary))
                                .child(branch.to_owned()),
                        )
                        .children(hashes.split(',').map(|hash| {
                            ui::keycap(hash.get(..8).unwrap_or(hash).to_owned(), theme)
                        }))
                });
        let body = div()
            .id("git-action-body")
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(12.))
            .map(|mut body| {
                if let Ask::Worktrees(rows) = ask {
                    if self.loading {
                        body = body.child(t("Loading…"));
                    }
                    for (index, row) in rows.iter().enumerate() {
                        body = body.child(self.worktree_row(index, row, theme, cx));
                    }
                }
                body
            })
            .children(context)
            .when(!detail.is_empty(), |body| {
                body.child(div().text_color(rgb(theme.secondary)).child(detail))
            })
            .when(!field.is_empty(), |body| {
                let control = if multiline {
                    ui::text_area_control(
                        Textarea::new(&self.rewrite_message)
                            .h((height * 0.3).clamp(px(112.), px(260.)))
                            .text_size(ui_text(12.))
                            .aria_label(field)
                            .readonly(self.busy),
                        self.rewrite_message.focus_handle(cx).is_focused(window),
                        theme,
                    )
                    .into_any_element()
                } else {
                    ui::text_field(input, field, None, Vec::new(), window, cx, theme)
                        .into_any_element()
                };
                if action.is_empty() {
                    body.child(control)
                } else {
                    body.child(ui::dialog_field(field, control, theme))
                }
            })
            .when(stash, |body| {
                body.child(
                    ui::checkbox(
                        "stash-reapply",
                        t("Reapply changes after the operation"),
                        self.stash_reapply,
                        theme,
                    )
                    .on_click(cx.listener(|panel, checked: &bool, _, cx| {
                        panel.stash_reapply = *checked;
                        cx.notify();
                    })),
                )
                .child(
                    div()
                        .text_color(rgb(theme.muted))
                        .child(t("Backup kept in Stashes.")),
                )
            });
        let dialog = ui::dialog(theme)
            .id("git-action-dialog")
            .w(px(if multiline || manager { 560. } else { 420. }))
            .max_h(height - px(32.))
            .track_focus(&self.action_focus)
            .tab_group()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .when(multiline, |dialog| {
                dialog
                    .key_context(COMMIT_KEY_CONTEXT)
                    .on_action(cx.listener(|panel, _: &CommitChanges, window, cx| {
                        cx.stop_propagation();
                        if !panel.rewrite_message.read(cx).is_composing() {
                            panel.answer(window, cx);
                        }
                    }))
            })
            .child(
                ui::dialog_header("git-branch", title, theme)
                    .flex_none()
                    .when(manager && !self.busy && !self.loading, |header| {
                        header.child(
                            small_button("refresh-worktrees", "refresh", t("Refresh"), theme)
                                .debug_selector(|| "refresh-worktrees".into())
                                .on_click(cx.listener(|panel, _, window, cx| {
                                    panel.manage_worktrees(window, cx)
                                })),
                        )
                    })
                    .when(!self.busy, |header| {
                        header.child(ui::dialog_close("git-action-close", theme).on_click(
                            cx.listener(|panel, _, window, cx| panel.dismiss_action(window, cx)),
                        ))
                    }),
            )
            .child(body)
            .children(error.map(|error| {
                div()
                    .flex_none()
                    .text_color(rgb(theme.error))
                    .child(rakit_core::i18n::translate(error))
            }))
            .child(
                ui::dialog_footer(theme)
                    .flex_none()
                    .child(
                        ui::dialog_button(
                            "ask-cancel",
                            if manager { t("Close") } else { t("Cancel") },
                            ui::Kind::Plain,
                            !self.busy,
                            theme,
                        )
                        .on_click(
                            cx.listener(|panel, _, window, cx| panel.dismiss_action(window, cx)),
                        ),
                    )
                    .child(
                        ui::dialog_button(
                            "ask-ok",
                            if self.busy { t("Working…") } else { submit },
                            if ready { kind } else { ui::Kind::Plain },
                            ready,
                            theme,
                        )
                        .when(ready, |button| {
                            button.on_click(cx.listener(move |panel, _, window, cx| {
                                if manager {
                                    panel.ask_worktree(window, cx);
                                } else if stash {
                                    panel.stash_and_continue(cx);
                                } else {
                                    panel.answer(window, cx);
                                }
                            }))
                        }),
                    ),
            );
        Some(
            ui::scrim()
                .id("git-action-scrim")
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|panel, _, window, cx| {
                        cx.stop_propagation();
                        panel.dismiss_action(window, cx);
                    }),
                )
                .child(dialog.pop_in("git-action"))
                .into_any_element(),
        )
    }
}
