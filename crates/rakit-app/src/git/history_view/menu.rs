use super::*;

impl GitPanel {
    /// The right-click menu of files, commits and branches.
    pub(in crate::git) fn context_menu(
        &self,
        theme: Theme,
        height: Pixels,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        type Run = Box<dyn Fn(&mut GitPanel, &mut Window, &mut Context<GitPanel>)>;
        let mut items: Vec<(&'static str, bool, bool, Run)> = Vec::new();
        let mut item = |label, enabled, separated, run: Run| {
            items.push((label, enabled, separated, run));
        };
        let copy = |text: String| -> Run {
            Box::new(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(text.clone())))
        };
        let position = match self.menu.as_ref()? {
            Menu::Files(position) => {
                let staged = self.marked.iter().all(|(_, group)| group == "staged");
                let working = self
                    .marked
                    .iter()
                    .all(|(_, group)| group == "modified" || group == "untracked");
                if staged || working {
                    let action = if staged {
                        "unstage-selected"
                    } else {
                        "stage-selected"
                    };
                    item(
                        if staged {
                            t("Unstage changes")
                        } else {
                            t("Stage changes")
                        },
                        true,
                        false,
                        Box::new(move |panel, _, cx| panel.update_marked(action, cx)),
                    );
                }
                if working {
                    item(
                        t("Stash changes…"),
                        true,
                        false,
                        Box::new(|panel, window, cx| {
                            panel.confirm(
                                "Stash changes?",
                                "The chosen files move to a new stash.",
                                window,
                                cx,
                                |panel, cx| panel.update_marked("stash", cx),
                            )
                        }),
                    );
                    let files: Vec<_> = self.marked.clone();
                    item(
                        t("Discard changes"),
                        true,
                        false,
                        Box::new(move |panel, window, cx| {
                            let files = files
                                .iter()
                                .map(|(path, group)| rakit_terminal::git::DiscardFile {
                                    path: path.clone(),
                                    group: group.clone(),
                                })
                                .collect();
                            panel.discard(files, window, cx);
                        }),
                    );
                }
                let mut paths: Vec<&str> =
                    self.marked.iter().map(|(path, _)| path.as_str()).collect();
                paths.dedup();
                item(
                    if paths.len() == 1 {
                        t("Copy file path")
                    } else {
                        t("Copy file paths")
                    },
                    true,
                    staged || working,
                    copy(paths.join("\n")),
                );
                *position
            }
            Menu::Commit(position, commit) => {
                let commits: Vec<_> = self
                    .selected_rows(false, cx)
                    .into_iter()
                    .filter_map(|row| match row {
                        Row::Commit(commit) => Some(commit),
                        _ => None,
                    })
                    .collect();
                let hashes = commits
                    .iter()
                    .map(|commit| commit.hash.as_str())
                    .collect::<Vec<_>>()
                    .join(",");
                let count = commits.len();
                let bounded = (1..=10).contains(&count);
                let single = count == 1;
                item(
                    if single {
                        t("Copy commit hash")
                    } else {
                        t("Copy commit hashes")
                    },
                    count > 0,
                    false,
                    copy(hashes.replace(',', "\n")),
                );
                let info_hashes = hashes.clone();
                item(
                    t("Copy commit info"),
                    bounded,
                    false,
                    Box::new(move |panel, _, cx| {
                        let hashes = info_hashes.clone();
                        panel.read(
                            cx,
                            move |repo, stop| repo.commit_action("info", &hashes, "", "", "", stop),
                            |_, info, cx| cx.write_to_clipboard(ClipboardItem::new_string(info)),
                        );
                    }),
                );
                let act = |action, mode| -> Run {
                    let hashes = hashes.clone();
                    Box::new(move |panel, window, cx| {
                        panel.prepare_commit_action(action, hashes.clone(), mode, window, cx)
                    })
                };
                if commit.stash {
                    item(t("Apply Stash"), true, true, act("stash-apply", ""));
                    item(t("Delete Stash"), true, false, act("stash-delete", ""));
                } else {
                    item(t("Check Out Revision…"), single, true, act("checkout", ""));
                    item("Reset HEAD (Soft)…", single, true, act("reset", "soft"));
                    item("Reset HEAD (Mixed)…", single, false, act("reset", "mixed"));
                    item("Reset HEAD (Hard)…", single, false, act("reset", "hard"));
                    item("Revert Revision…", bounded, false, act("revert", ""));
                    item("Rebase Onto…", bounded, false, act("rebase", ""));
                    item(t("Edit Commit Message…"), single, true, act("reword", ""));
                    item("Delete Revision…", bounded, false, act("delete", ""));
                    item(
                        "Squash Commits…",
                        bounded && !single,
                        false,
                        act("squash", ""),
                    );
                    item(
                        "Fixup Commits…",
                        bounded && !single,
                        false,
                        act("fixup", ""),
                    );
                    item(t("Create New Branch…"), single, true, act("branch", ""));
                    item(t("Create New Tag…"), single, false, act("tag", ""));
                    item(
                        t("Save Patch…"),
                        bounded,
                        true,
                        Box::new(move |panel, _, cx| panel.save_patch(hashes.clone(), cx)),
                    );
                    item(
                        t("Compare Revisions…"),
                        count == 2,
                        true,
                        Box::new(move |panel, _, cx| {
                            if let [newer, older] = commits.as_slice() {
                                panel.compare(newer.hash.clone(), older.hash.clone(), cx);
                            }
                        }),
                    );
                }
                *position
            }
            Menu::Branch(position, branch) => {
                let branches: Vec<_> = self
                    .selected_rows(true, cx)
                    .into_iter()
                    .filter_map(|row| match row {
                        Row::Branch(branch) => Some(branch),
                        _ => None,
                    })
                    .collect();
                if branches.len() == 1 {
                    let run = |action: &'static str| -> Run {
                        let branch = branch.clone();
                        Box::new(move |panel, _, cx| {
                            panel.branch_action(action, branch.clone(), String::new(), cx)
                        })
                    };
                    let confirmed = |title: &'static str, action: &'static str| -> Run {
                        let branch = branch.clone();
                        Box::new(move |panel, window, cx| {
                            let branch = branch.clone();
                            let name = branch.name.clone();
                            panel.confirm(title, &name, window, cx, move |panel, cx| {
                                panel.branch_action(action, branch, String::new(), cx)
                            });
                        })
                    };
                    let ask = |title: &'static str, action: &'static str, value: String| -> Run {
                        let branch = branch.clone();
                        Box::new(move |panel, window, cx| {
                            panel.prompt_for(
                                Ask::Branch(action, branch.clone()),
                                title,
                                &value,
                                window,
                                cx,
                            )
                        })
                    };
                    if branch.current {
                        item("Pull", true, false, run("pull"));
                        item("Push", true, false, run("push"));
                        item(
                            t("Rename…"),
                            true,
                            true,
                            ask(t("New branch name"), "rename", branch.name.clone()),
                        );
                    } else if !branch.remote {
                        item("Check Out", true, false, run("checkout"));
                    }
                    item(
                        "New Branch from Here…",
                        true,
                        false,
                        ask(t("New branch name"), "create", String::new()),
                    );
                    if !branch.current {
                        item(
                            "Merge into Current…",
                            true,
                            true,
                            confirmed("Merge into the current branch?", "merge"),
                        );
                    }
                    if !branch.current && !branch.remote {
                        item(
                            t("Delete…"),
                            true,
                            false,
                            confirmed("Delete branch?", "delete"),
                        );
                    }
                }
                item(
                    if branches.len() == 1 {
                        "Copy Branch Name"
                    } else {
                        "Copy Branch Names"
                    },
                    !branches.is_empty(),
                    true,
                    copy(
                        branches
                            .iter()
                            .map(|branch| branch.name.as_str())
                            .collect::<Vec<_>>()
                            .join("\n"),
                    ),
                );
                if let [newer, older] = branches.as_slice() {
                    let (newer, older) = (newer.hash.clone(), older.hash.clone());
                    item(
                        "Compare Branches",
                        true,
                        false,
                        Box::new(move |panel, _, cx| {
                            panel.compare(newer.clone(), older.clone(), cx);
                        }),
                    );
                }
                *position
            }
        };
        let rows =
            items
                .into_iter()
                .enumerate()
                .map(|(index, (label, enabled, separated, run))| {
                    div()
                        .flex_none()
                        .flex()
                        .flex_col()
                        .when(separated, |group| {
                            group.child(div().h(px(1.)).mx(px(4.)).my(px(4.)).bg(rgb(theme.line)))
                        })
                        .child(
                            crate::ui::menu_item(("git-menu", index), label, false, false, theme)
                                .when(!enabled, |row| row.opacity(0.45).cursor_default())
                                .when(enabled, |row| {
                                    row.hover(move |row| row.bg(rgb(theme.raised))).on_click(
                                        cx.listener(move |panel, _, window, cx| {
                                            cx.stop_propagation();
                                            panel.menu = None;
                                            run(panel, window, cx);
                                            cx.notify();
                                        }),
                                    )
                                }),
                        )
                });
        let menu = crate::ui::menu(theme)
            .min_w(px(220.))
            .max_h((height - px(24.)).min(px(420.)))
            .on_mouse_down_out(cx.listener(|panel, _, _, cx| {
                panel.menu = None;
                cx.notify();
            }))
            .children(rows);
        Some(
            deferred(
                anchored()
                    .position(position)
                    .snap_to_window_with_margin(px(6.))
                    .child(menu.pop_in("history-menu")),
            )
            .with_priority(2)
            .into_any_element(),
        )
    }
}
