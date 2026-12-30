use super::*;

fn operation_text(sides: &conflict::Sides) -> (&'static str, String, String) {
    let (current, incoming) = (sides.current.as_str(), sides.incoming.as_str());
    match sides.operation {
        Operation::Merge => (
            t("Merge"),
            tf("Current branch: {0}", &[current]),
            tf("Being merged: {0}", &[incoming]),
        ),
        Operation::Rebase => (
            t("Rebase"),
            tf("New base: {0}", &[current]),
            tf("Your commit being replayed: {0}", &[incoming]),
        ),
        Operation::CherryPick => (
            t("Cherry-pick"),
            tf("Current branch: {0}", &[current]),
            tf("Commit being picked: {0}", &[incoming]),
        ),
        Operation::Revert => (
            t("Revert"),
            tf("Current branch: {0}", &[current]),
            tf("Undoing commit: {0}", &[incoming]),
        ),
        Operation::Other => (
            t("Stash or manual merge"),
            tf("Current branch: {0}", &[current]),
            t("Changes being applied").to_owned(),
        ),
    }
}

fn kind_text(kind: Kind) -> &'static str {
    t(match kind {
        Kind::BothModified => "Changed on both sides",
        Kind::BothAdded => "Added on both sides",
        Kind::DeletedByCurrent => "Deleted in Current, changed in Incoming",
        Kind::DeletedByIncoming => "Changed in Current, deleted in Incoming",
        Kind::BothDeleted => "Deleted on both sides",
        Kind::AddedByCurrent => "Added only in Current",
        Kind::AddedByIncoming => "Added only in Incoming",
    })
}

impl GitPanel {
    /// The right side of Changes while a conflicted file is open.
    pub(in crate::git) fn conflict_view(
        &mut self,
        width: Pixels,
        theme: Theme,
        family: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let column = div().flex_1().min_w_0().min_h_0().flex().flex_col();
        let compare = self.resolver().is_some_and(|resolver| resolver.compare);
        let diff = compare.then(|| self.diff_body(width, theme, family.clone(), window, cx));
        let Some(resolver) = self.resolver() else {
            let waiting = if self.loading {
                t("Loading…")
            } else {
                t("This conflict cannot be shown.")
            };
            return column.child(note(waiting, theme.muted));
        };
        let conflict = resolver.conflict.clone();
        let sides = operation_text(&conflict.sides);
        let total = resolver.document.regions.len();
        let left = resolver.document.unresolved();
        let text = conflict.form == Form::Text;
        let ready = !self.busy && !resolver.stale;
        let editing = ready && text && resolver.editors[RESULT].is_some();
        let detached = resolver
            .document
            .regions
            .get(resolver.current)
            .is_some_and(|region| region.detached);
        let choosing = editing && total > 0 && !detached;
        let available = size(width, window.viewport_size().height);
        let compact = compact_layout(available);
        let current = resolver.current;

        let unreadable = total == 0
            && resolver.editors[RESULT]
                .as_ref()
                .is_some_and(|editor| has_markers(&editor.read(cx).value()));
        let counter = if unreadable {
            t("The result still has lines that look like conflict markers.").to_owned()
        } else if total == 0 {
            t("No marked conflicts").to_owned()
        } else {
            tf(
                "Conflict {0} of {1} · {2} unresolved",
                &[
                    &(current + 1).to_string(),
                    &total.to_string(),
                    &left.to_string(),
                ],
            )
        };
        let small = |id: &'static str, glyph, label: &'static str| {
            icon_button(id, glyph, label, theme)
                .size(px(ui::COMPACT_HEIGHT))
                .debug_selector(move || id.to_owned())
        };
        let context = format!(
            "{} · {} · {} · {}",
            sides.0,
            kind_text(conflict.kind),
            sides.1,
            sides.2
        );
        // The shortest windows have no line to spare: the path carries it.
        let tight = available.height < TIGHT;
        let about = context.clone();
        let mut header = bar().border_b_1().border_color(rgb(theme.line)).child(
            div()
                .id("conflict-path")
                .flex_1()
                .min_w(px(60.))
                .truncate()
                .text_color(rgb(theme.heading))
                .when(tight, |path| {
                    path.tooltip(move |window, cx| ui::tooltip(about.clone()).build(window, cx))
                })
                .child(conflict.path.clone()),
        );
        if text {
            header = header
                .child(
                    div()
                        .flex_none()
                        .text_size(ui_text(11.))
                        .text_color(rgb(if left > 0 {
                            theme.warning
                        } else {
                            theme.success
                        }))
                        .child(counter),
                )
                .child(
                    small(
                        "conflict-previous",
                        "chevron-up",
                        t("Previous conflict (Alt+Up)"),
                    )
                    .enabled(total > 1)
                    .on_click(
                        cx.listener(|panel, _, window, cx| panel.step_conflict(false, window, cx)),
                    ),
                )
                .child(
                    small(
                        "conflict-next",
                        "chevron-down",
                        t("Next conflict (Alt+Down)"),
                    )
                    .enabled(total > 1)
                    .on_click(
                        cx.listener(|panel, _, window, cx| panel.step_conflict(true, window, cx)),
                    ),
                );
            let modes = [t("Resolve"), t("Compare")];
            header = header.child(ui::segmented(theme).flex_none().children(
                modes.into_iter().enumerate().map(|(index, label)| {
                    let on = (index == 1) == compare;
                    ui::segment(("conflict-mode", index), label, on, theme)
                        .debug_selector(move || format!("conflict-mode-{index}"))
                        .on_click(cx.listener(move |panel, _, _, cx| {
                            if let Some(resolver) = panel.resolver_mut() {
                                resolver.compare = index == 1;
                            }
                            panel.show_compare(cx);
                        }))
                }),
            ));
        }

        let hint = context.clone();
        let mut column = column.child(header).when(!tight, |column| {
            column.child(
                note("", theme.secondary)
                    .id("conflict-context")
                    .truncate()
                    .tooltip(move |window, cx| ui::tooltip(hint.clone()).build(window, cx))
                    .child(context),
            )
        });
        if resolver.stale {
            column = column.child(note(t(conflict::STALE), theme.error));
        } else if let Some(failure) = &resolver.failure {
            column = column.child(note(rakit_core::i18n::translate(failure), theme.error));
        }
        if conflict.driver {
            column = column.child(note(
                t("This path has a custom merge driver. RaKit does not run it."),
                theme.warning,
            ));
        }
        if let Some(diff) = diff {
            return column.child(div().flex_1().min_h_0().flex().flex_col().child(diff));
        }

        let pick_label = |pick| match pick {
            Pick::Working => ("pick-working", "Stage the file as it is"),
            Pick::Current => ("pick-current", "Use Current"),
            Pick::Incoming => ("pick-incoming", "Use Incoming"),
            Pick::Delete => ("pick-delete", "Delete file"),
        };

        if !text {
            let explanation = match conflict.form {
                Form::Unsupported(Why::Submodule) => {
                    "Submodule conflicts are not supported. Resolve this one in the terminal."
                }
                Form::Unsupported(Why::Link) => {
                    "Symbolic link conflicts are not supported. Resolve this one in the terminal."
                }
                Form::Unsupported(Why::NotAFile) => {
                    "The path is a folder, a link or goes through one. Resolve this one in the terminal."
                }
                Form::Unsupported(Why::TooLarge) => {
                    "The file is too large to resolve here. Resolve this one in the terminal."
                }
                _ => "This conflict cannot be merged line by line. Choose what to keep.",
            };
            column = column.child(note(t(explanation), theme.text));
            let mut actions = bar();
            for pick in conflict.picks() {
                let (id, label) = pick_label(pick);
                actions = actions.child(self.action_button(
                    id,
                    label,
                    label,
                    ready,
                    cx,
                    move |panel, window, cx| panel.ask_take(pick, window, cx),
                ));
            }
            column = column.child(actions);
            let shown = if matches!(conflict.form, Form::Unsupported(_)) {
                None
            } else {
                Some(
                    div()
                        .flex_1()
                        .min_h_0()
                        .flex()
                        .when(compact, |panes| panes.flex_col())
                        .child(self.version_pane(resolver, 1, &sides, theme))
                        .child(self.version_pane(resolver, 2, &sides, theme)),
                )
            };
            return column
                .font_family(".SystemUIFont")
                .children(shown.map(|panes| panes.font_family(family)))
                .child(self.reload_bar(theme, cx));
        }

        let actions = self.resolution_actions(resolver, compact, choosing, editing, theme, cx);
        column = column.child(actions);
        if detached {
            column = column.child(note(
                t("Your edit reaches beyond this conflict. Edit it by hand, or use Undo."),
                theme.warning,
            ));
        }
        if conflict.rebuilt.is_some() {
            column = column.child(
                bar()
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(160.))
                            .text_size(ui_text(11.))
                            .text_color(rgb(theme.warning))
                            .child(t(
                                "The file differs from Git's merge. The result starts from your file.",
                            )),
                    )
                    .child(self.action_button(
                        "start-over",
                        "Start from versions",
                        "Merge the versions again. Undo brings your file back.",
                        editing,
                        cx,
                        |panel, window, cx| panel.start_over(window, cx),
                    )),
            );
        }

        let panes = self.editor_panes(resolver, &sides, family, theme, available, cx);
        let unresolved = left > 0;
        column.child(panes.text_size(ui_text(12.))).child(
            self.reload_bar(theme, cx)
                .child(self.action_button(
                    "save-result",
                    "Save Result",
                    "Write the result without staging it (Ctrl/Cmd+S)",
                    editing,
                    cx,
                    |panel, _, cx| panel.write_result(false, cx),
                ))
                .child({
                    let enabled = editing && !unresolved;
                    ui::primary_button("mark-resolved", t("Mark as Resolved"), theme)
                        .debug_selector(|| "mark-resolved".into())
                        .tab_index(0)
                        .enabled(enabled)
                        .when(enabled, |button| {
                            button.on_click(
                                cx.listener(|panel, _, window, cx| panel.ask_resolve(window, cx)),
                            )
                        })
                }),
        )
    }

    fn resolution_actions(
        &self,
        resolver: &Resolver,
        compact: bool,
        choosing: bool,
        editing: bool,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        // A small window wraps the row, so that no action ends up out of sight.
        let mut actions = bar()
            .child(self.action_button(
                "accept-current",
                "Accept Current",
                "Accept Current",
                choosing,
                cx,
                |panel, window, cx| panel.change_region(Some(Choice::Ours), window, cx),
            ))
            .child(self.action_button(
                "accept-incoming",
                "Accept Incoming",
                "Accept Incoming",
                choosing,
                cx,
                |panel, window, cx| panel.change_region(Some(Choice::Theirs), window, cx),
            ))
            .child(self.action_button(
                "accept-both",
                "Accept Both",
                "Current, then Incoming",
                choosing,
                cx,
                |panel, window, cx| panel.change_region(Some(Choice::Both), window, cx),
            ))
            .child(self.action_button(
                "accept-reversed",
                "Incoming First",
                "Incoming, then Current",
                choosing,
                cx,
                |panel, window, cx| panel.change_region(Some(Choice::Reversed), window, cx),
            ))
            .child(self.edit_button(
                compact,
                "reset-conflict",
                "debug-restart",
                "Reset",
                "Reset this conflict",
                choosing,
                cx,
                |panel, window, cx| panel.change_region(None, window, cx),
            ))
            .child(self.edit_button(
                compact,
                "conflict-undo",
                "discard",
                "Undo",
                "Undo the last change to the result",
                editing,
                cx,
                |panel, window, cx| panel.history(true, window, cx),
            ))
            .child(self.edit_button(
                compact,
                "conflict-redo",
                "redo",
                "Redo",
                "Redo the last undone change",
                editing,
                cx,
                |panel, window, cx| panel.history(false, window, cx),
            ));
        if !compact && resolver.conflict.versions[0] != Version::Missing {
            actions = actions.child(
                ui::checkbox(
                    "conflict-show-base",
                    t("Show Base"),
                    resolver.show_base,
                    theme,
                )
                .on_click(cx.listener(|panel, checked: &bool, _, cx| {
                    if let Some(resolver) = panel.resolver_mut() {
                        resolver.show_base = *checked;
                        cx.notify();
                    }
                })),
            );
        }
        actions
    }
}
