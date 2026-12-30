use super::*;

#[derive(Default)]
struct Folder<'a> {
    folders: std::collections::BTreeMap<&'a str, Folder<'a>>,
    files: Vec<&'a Change>,
}

/// Folder rows and files of one group, as a tree or a flat list.
enum Entry<'a> {
    /// The folder's path, its depth, and the name it is shown with, which
    /// joins a chain of folders that hold nothing but the next one.
    Folder(String, usize, String),
    File(&'a Change, usize),
}

impl GitPanel {
    fn entries<'a>(&self, group: &str, members: &[&'a Change]) -> Vec<Entry<'a>> {
        if !self.tree {
            return members.iter().map(|file| Entry::File(file, 0)).collect();
        }
        let mut root = Folder::default();
        for &file in members {
            let mut folder = &mut root;
            let mut parts: Vec<&str> = file.path.split('/').collect();
            parts.pop();
            for part in parts {
                folder = folder.folders.entry(part).or_default();
            }
            folder.files.push(file);
        }
        let mut rows = Vec::new();
        self.list_folder(group, "", 0, root, &mut rows);
        rows
    }

    /// The rows of one folder: its folders, then its files.
    fn list_folder<'a>(
        &self,
        group: &str,
        path: &str,
        depth: usize,
        mut folder: Folder<'a>,
        rows: &mut Vec<Entry<'a>>,
    ) {
        for (name, mut child) in std::mem::take(&mut folder.folders) {
            let mut label = name.to_owned();
            while child.files.is_empty() && child.folders.len() == 1 {
                let Some((next, only)) = child.folders.pop_first() else {
                    break;
                };
                label = format!("{label}/{next}");
                child = only;
            }
            let path = if path.is_empty() {
                label.clone()
            } else {
                format!("{path}/{label}")
            };
            let closed = self.collapsed.contains(&format!("{group}/{path}"));
            rows.push(Entry::Folder(path.clone(), depth, label));
            if !closed {
                self.list_folder(group, &path, depth + 1, child, rows);
            }
        }
        folder.files.sort_by(|a, b| a.path.cmp(&b.path));
        rows.extend(
            folder
                .files
                .into_iter()
                .map(|file| Entry::File(file, depth)),
        );
    }

    fn toggle_group(&mut self, key: String, cx: &mut Context<Self>) {
        if !self.collapsed.remove(&key) {
            self.collapsed.insert(key);
        }
        cx.notify();
    }

    pub(in crate::git) fn discard(
        &mut self,
        files: Vec<DiscardFile>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let detail = match files.as_slice() {
            [file] => format!("{} cannot be recovered.", file.path),
            files => format!("Changes in {} files cannot be recovered.", files.len()),
        };
        self.confirm(
            t("Discard changes?"),
            &detail,
            window,
            cx,
            move |panel, cx| {
                panel.change_files("discard", files, cx);
            },
        );
    }

    fn file_row(
        &self,
        index: usize,
        file: &Change,
        depth: usize,
        order: &std::rc::Rc<Vec<(String, String)>>,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (path, group) = (file.path.clone(), file.group.clone());
        let selected = self.marked.contains(&(path.clone(), group.clone()));
        let name = path.rsplit('/').next().unwrap_or(&path);
        let (glyph, color) = file_icon(name, theme);
        let status = match badge(&file.status) {
            _ if file.group == "conflicts" => theme.error,
            "D" | "!" => theme.error,
            "A" | "U" => theme.success,
            _ => theme.warning,
        };
        let staged = group == "staged";
        let working = matches!(group.as_str(), "modified" | "untracked");
        let ready = self.target.cwd().is_some() && !self.busy;
        let open = (path.clone(), group.clone());
        let menu = open.clone();
        let order = order.clone();
        let stage = (path.clone(), group.clone());
        let discard = (path.clone(), group.clone());
        let depth = depth.min(5);
        let hover = open.clone();
        let actions = ready && (working || staged) && self.hovered_change.as_ref() == Some(&hover);
        row(("change", index), selected, theme)
            .on_hover(cx.listener(move |panel, inside: &bool, _, cx| {
                if *inside {
                    panel.hovered_change = Some(hover.clone());
                } else if panel.hovered_change.as_ref() == Some(&hover) {
                    panel.hovered_change = None;
                }
                cx.notify();
            }))
            .h(px(28.))
            .relative()
            .children(guides(depth, theme))
            .pl(px(10. + depth as f32 * 14.))
            .child(icon(glyph, 14., color).flex_none())
            .child(
                grow(name.to_owned())
                    .id(("change-name", index))
                    .debug_selector(move || format!("change-name-{index}"))
                    .tooltip(move |window, cx| ui::tooltip(path.clone()).build(window, cx)),
            )
            .when(actions, |row| {
                row.child(
                    div()
                        .flex()
                        .flex_none()
                        .when(working, |actions| {
                            actions.child(
                                small_button(
                                    ("discard", index),
                                    "discard",
                                    t("Discard changes"),
                                    theme,
                                )
                                .on_click(cx.listener(
                                    move |panel, _, window, cx| {
                                        cx.stop_propagation();
                                        let (path, group) = discard.clone();
                                        panel.discard(
                                            vec![DiscardFile { path, group }],
                                            window,
                                            cx,
                                        );
                                    },
                                )),
                            )
                        })
                        .child(
                            small_button(
                                ("stage", index),
                                if staged { "minus" } else { "plus" },
                                if staged {
                                    t("Unstage file")
                                } else {
                                    t("Stage file")
                                },
                                theme,
                            )
                            .on_click(cx.listener(
                                move |panel, _, _, cx| {
                                    cx.stop_propagation();
                                    let (path, group) = stage.clone();
                                    panel.change_files(
                                        "stage",
                                        vec![DiscardFile { path, group }],
                                        cx,
                                    );
                                },
                            )),
                        ),
                )
            })
            .child(
                div()
                    .flex_none()
                    .size(px(16.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(4.))
                    .bg(alpha(status, 0x1f))
                    .text_size(ui_text(10.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(status))
                    .child(badge(&file.status)),
            )
            .on_click(cx.listener(move |panel, event: &ClickEvent, _, cx| {
                let keys = event.modifiers();
                panel.choose(open.clone(), &order, keys.shift, keys.platform, cx);
            }))
            .when(ready, |row| {
                row.on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |panel, event: &MouseDownEvent, _, cx| {
                        if !panel.marked.contains(&menu) {
                            panel.choose(menu.clone(), &[], false, false, cx);
                        }
                        panel.menu = Some(Menu::Files(event.position));
                        cx.notify();
                    }),
                )
            })
            .into_any_element()
    }

    pub(super) fn changes(&self, theme: Theme, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(Loaded::Changes(changes)) = &self.data else {
            return Vec::new();
        };
        let ready = self.target.cwd().is_some() && !self.busy;
        let mut rows = Vec::new();
        let mut index = 0;
        let order = std::rc::Rc::new(
            GROUPS
                .iter()
                .filter(|(group, _)| !self.collapsed.contains(*group))
                .flat_map(|&(group, _)| {
                    let members: Vec<&Change> = changes
                        .iter()
                        .filter(|change| {
                            change.group == group
                                || group == "modified" && change.group == "untracked"
                        })
                        .collect();
                    self.entries(group, &members)
                })
                .filter_map(|entry| match entry {
                    Entry::File(file, _) => Some((file.path.clone(), file.group.clone())),
                    Entry::Folder(..) => None,
                })
                .collect::<Vec<_>>(),
        );
        for (number, (group, label)) in GROUPS.into_iter().enumerate() {
            let members: Vec<&Change> = changes
                .iter()
                .filter(|change| {
                    change.group == group || group == "modified" && change.group == "untracked"
                })
                .collect();
            if members.is_empty() {
                continue;
            }
            let collapsed = self.collapsed.contains(group);
            let working: Vec<DiscardFile> = members
                .iter()
                .map(|change| DiscardFile {
                    path: change.path.clone(),
                    group: change.group.clone(),
                })
                .collect();
            rows.push(
                div()
                    .id(("group", number))
                    .flex_none()
                    .h(px(28.))
                    .mt(px(6.))
                    .mb(px(2.))
                    .mx(px(ui::GAP))
                    .rounded(px(ui::CONTROL_RADIUS))
                    .bg(alpha(theme.heading, 0x0a))
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .pl(px(8.))
                    .pr(px(4.))
                    .cursor_pointer()
                    .text_size(ui_text(11.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(theme.secondary))
                    .child(icon(
                        if collapsed {
                            "chevron-right"
                        } else {
                            "chevron-down"
                        },
                        12.,
                        theme.secondary,
                    ))
                    .child(t(label))
                    .child(
                        div()
                            .min_w(px(18.))
                            .h(px(16.))
                            .px(px(5.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .bg(rgb(theme.control))
                            .text_size(ui_text(10.))
                            .child(members.len().to_string()),
                    )
                    .child(div().flex_1())
                    .when(ready && group == "modified", |header| {
                        header.child(
                            small_button("discard-all", "discard", t("Discard all changes"), theme)
                                .on_click(cx.listener(move |panel, _, window, cx| {
                                    cx.stop_propagation();
                                    panel.discard(working.clone(), window, cx);
                                })),
                        )
                    })
                    .when(ready && matches!(group, "staged" | "modified"), |header| {
                        let staged = group == "staged";
                        header.child(
                            small_button(
                                ("stage-all", number),
                                if staged { "minus" } else { "plus" },
                                if staged {
                                    t("Unstage all changes")
                                } else {
                                    t("Stage all changes")
                                },
                                theme,
                            )
                            .on_click(cx.listener(
                                move |panel, _, _, cx| {
                                    cx.stop_propagation();
                                    panel.change_files(
                                        if staged { "unstage-all" } else { "stage-all" },
                                        Vec::new(),
                                        cx,
                                    );
                                },
                            )),
                        )
                    })
                    .on_click(
                        cx.listener(move |panel, _, _, cx| {
                            panel.toggle_group(group.to_owned(), cx)
                        }),
                    )
                    .into_any_element(),
            );
            if collapsed {
                continue;
            }
            for entry in self.entries(group, &members) {
                index += 1;
                rows.push(match entry {
                    Entry::File(file, depth) => {
                        self.file_row(index, file, depth, &order, theme, cx)
                    }
                    Entry::Folder(path, depth, name) => {
                        let key = format!("{group}/{path}");
                        let closed = self.collapsed.contains(&key);
                        let depth = depth.min(5);
                        row(("folder", index), false, theme)
                            .h(px(28.))
                            .relative()
                            .children(guides(depth, theme))
                            .gap(px(4.))
                            .pl(px(8. + depth as f32 * 14.))
                            .text_color(rgb(theme.secondary))
                            .child(icon(
                                if closed {
                                    "chevron-right"
                                } else {
                                    "chevron-down"
                                },
                                12.,
                                theme.muted,
                            ))
                            .child(icon(
                                if closed { "folder" } else { "folder-open" },
                                14.,
                                theme.secondary,
                            ))
                            .child(grow(name).id(("folder-name", index)).tooltip(
                                move |window, cx| ui::tooltip(path.clone()).build(window, cx),
                            ))
                            .on_click(cx.listener(move |panel, _, _, cx| {
                                panel.toggle_group(key.clone(), cx)
                            }))
                            .into_any_element()
                    }
                });
            }
        }
        rows
    }

    /// The commit box over the changes list.
    pub(super) fn commit_box(&self, theme: Theme, window: &Window, cx: &mut Context<Self>) -> Div {
        let focused = self.message.read(cx).focus_handle(cx).is_focused(window);
        let ready = !self.busy
            && !self.loading
            && git::commit::validate_message(&self.message.read(cx).value()).is_ok()
            && matches!(&self.data, Some(Loaded::Changes(changes))
                if changes.iter().any(|c| c.group == "staged")
                    && changes.iter().all(|c| c.group != "conflicts"));
        let generating = self.commit_ai.is_some();
        let can_generate = generating || self.can_draft_commit(cx);
        let settings = &Prefs::get(cx).settings;
        let ai = settings.ai.enabled && settings.ai_features.commit;
        div()
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(8.))
            .p(px(8.))
            .key_context(COMMIT_KEY_CONTEXT)
            .on_action(cx.listener(move |panel, _: &CommitChanges, window, cx| {
                if ready && !panel.message.read(cx).is_composing() {
                    panel.commit(window, cx);
                }
            }))
            .child(
                ui::text_area_control(
                    Textarea::new(&self.message)
                        .disabled(self.busy)
                        .text_size(ui_text(12.))
                        .aria_label(t("Commit message")),
                    focused,
                    theme,
                )
                .when(ai, |field| {
                    field.child(
                        div().flex().justify_end().px(px(4.)).child(
                            icon_button(
                                "commit-message-ai",
                                if generating { "x" } else { "sparkles" },
                                t(if generating {
                                    "Cancel AI commit message"
                                } else {
                                    "Draft commit message with AI using changed file names"
                                }),
                                theme,
                            )
                            .size(px(ui::COMPACT_HEIGHT))
                            .tab_index(0)
                            .tab_stop(can_generate)
                            .enabled(can_generate)
                            .when(can_generate, |button| {
                                button.on_click(cx.listener(|panel, _, window, cx| {
                                    panel.draft_commit(window, cx)
                                }))
                            }),
                        ),
                    )
                }),
            )
            .child(if ready {
                ui::primary_button("commit", t("Commit"), theme)
                    .w_full()
                    .on_click(cx.listener(|panel, _, window, cx| panel.commit(window, cx)))
            } else {
                ui::button("commit", t("Commit"), theme)
                    .w_full()
                    .enabled(false)
            })
    }
}
