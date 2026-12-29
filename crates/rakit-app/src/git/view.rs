//! RaKit's Git dialog.

use super::{
    Ask, COMMIT_KEY_CONTEXT, CommitChanges, GitPanel, Loaded, Menu, Source, Tab, diff_view,
};
use crate::motion::Motion;
use crate::prefs::ui_text;
use crate::ui::{self, Enabled, HandleLine, resize_handle};
use crate::{
    explorer::view::{file_icon, guides},
    icons::{icon, icon_button, short_path},
    prefs::Prefs,
};
use gpui::{prelude::*, *};
use gpui_kit::component::input::{Escape, Textarea};
use rakit_core::i18n::t;
use rakit_core::theme::Theme;
use rakit_terminal::git::{self, Change, DiscardFile};
use std::ops::Range;

pub(super) const LINE: Pixels = px(18.);
const ENTER: std::time::Duration = std::time::Duration::from_millis(260);
pub(super) const LEAVE: std::time::Duration = std::time::Duration::from_millis(150);
const GROUPS: [(&str, &str); 3] = [
    ("conflicts", "Conflicts"),
    ("staged", "Staged"),
    ("modified", "Unstaged"),
];

fn pane_width(preferred: Option<Pixels>, available: Pixels, reserve: Pixels) -> Pixels {
    let usable = (available - px(5.)).max(px(0.));
    let min = px(160.).min(usable / 2.);
    preferred
        .unwrap_or(available * 0.28)
        .clamp(min, (usable - reserve).max(min))
}

fn changes_width(available: Pixels) -> Pixels {
    (available * 0.28)
        .clamp(px(260.), px(340.))
        .min(available * 0.46)
}

fn alpha(color: u32, alpha: u32) -> Rgba {
    rgba((color << 8) | alpha)
}

fn row(id: impl Into<ElementId>, selected: bool, theme: Theme) -> Stateful<Div> {
    ui::list_row(id, selected, theme)
        .h(px(26.))
        .mx(px(ui::GAP))
        .my(px(1.))
        .gap(px(7.))
        .pr(px(6.))
}

fn grow(text: String) -> Div {
    div().flex_1().min_w_0().truncate().child(text)
}

fn small_button(
    id: impl Into<ElementId>,
    name: &'static str,
    label: &'static str,
    theme: Theme,
) -> Stateful<Div> {
    icon_button(id, name, label, theme).size(px(22.))
}

pub(super) fn badge(status: &str) -> &'static str {
    match status {
        "Modified" | "M" => "M",
        "Added" | "A" | "added" => "A",
        "Deleted" | "D" | "removed" => "D",
        "Renamed" | "renamed" => "R",
        "Copied" => "C",
        "Type changed" => "T",
        "Untracked" => "U",
        "Unmerged" => "!",
        "modified" => "M",
        _ => "·",
    }
}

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
    pub(crate) fn manage_worktrees(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.target.is_remote() || self.target.cwd().is_none() {
            return;
        }
        self.action_focus.focus(window, cx);
        self.ask = Some((Ask::Worktrees(Vec::new()), t("Worktree Manager")));
        self.read(
            cx,
            |repo, stop| {
                let git::Repository::Local(cwd) = repo else {
                    return Err("Select a local repository.".into());
                };
                git::branches::worktrees(cwd, stop)
            },
            |panel, rows, _| {
                if let Some((Ask::Worktrees(list), _)) = &mut panel.ask {
                    *list = rows;
                }
            },
        );
    }

    fn worktree_row(
        &self,
        index: usize,
        row: &git::branches::Worktree,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let label = row
            .branch
            .as_deref()
            .unwrap_or_else(|| if row.bare { "Bare" } else { t("Detached HEAD") });
        let path = row.path.clone();
        let mut item = ui::list_row(("worktree", index), row.current, theme)
            .tooltip(move |window, cx| ui::tooltip(path.clone()).build(window, cx))
            .cursor_default()
            .p(px(8.))
            .gap(px(8.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(div().truncate().child(label.to_owned()))
                    .child(
                        div()
                            .text_color(rgb(theme.secondary))
                            .truncate()
                            .child(row.path.clone()),
                    ),
            );
        for (show, label) in [
            (row.main, t("Main")),
            (row.current, t("Current")),
            (row.locked, t("Locked")),
            (row.missing, t("Missing")),
        ] {
            if show {
                item = item.child(ui::badge(label.into(), None, theme));
            }
        }
        if !row.current && !row.missing && !row.bare {
            let open = row.clone();
            item = item.child(
                ui::dialog_button(
                    ("open-worktree", index),
                    t("Open"),
                    ui::Kind::Plain,
                    !self.loading && !self.busy,
                    theme,
                )
                .debug_selector(move || format!("open-worktree-{index}"))
                .when(!self.loading && !self.busy, |button| {
                    button.on_click(cx.listener(move |panel, _, _, cx| {
                        let open = open.clone();
                        panel.read(
                            cx,
                            move |repo, stop| {
                                let git::Repository::Local(cwd) = repo else {
                                    return Err("Select a local repository.".into());
                                };
                                open.checked_path(cwd, stop)
                            },
                            |panel, path, cx| {
                                if matches!(panel.ask, Some((Ask::Worktrees(_), _))) {
                                    cx.emit(super::Event::Worktree(path, None));
                                }
                            },
                        );
                    }))
                }),
            );
        }
        if row.removable() {
            let remove = row.clone();
            item = item.child(
                ui::dialog_button(
                    ("remove-worktree", index),
                    t("Remove"),
                    ui::Kind::Danger,
                    !self.loading && !self.busy,
                    theme,
                )
                .debug_selector(move || format!("remove-worktree-{index}"))
                .when(!self.loading && !self.busy, |button| {
                    button.on_click(cx.listener(move |panel, _, window, cx| {
                        let remove = remove.clone();
                        let detail = format!(
                            "{}\n\n{}",
                            remove.path,
                            t("The checkout directory will be deleted. The branch will be kept.")
                        );
                        panel.confirm(t("Remove worktree?"), &detail, window, cx, move |_, cx| {
                            cx.emit(super::Event::RemoveWorktree(remove))
                        });
                    }))
                }),
            );
        }
        item
    }

    fn ask_worktree(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.busy && self.target.cwd().is_some() && !self.target.is_remote() {
            self.error = None;
            self.prompt_for(
                Ask::Worktree,
                t("New worktree branch from HEAD"),
                "",
                window,
                cx,
            );
        }
    }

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

    pub(super) fn discard(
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

    fn changes(&self, theme: Theme, cx: &mut Context<Self>) -> Vec<AnyElement> {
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
    fn commit_box(&self, theme: Theme, window: &Window, cx: &mut Context<Self>) -> Div {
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

    /// The right side: the chosen file's header, the files of a commit, and the diff.
    fn editor(
        &mut self,
        width: Pixels,
        theme: Theme,
        family: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let count = self
            .rows
            .as_ref()
            .as_ref()
            .map_or(self.lines.len(), Vec::len);
        let header = div()
            .flex_none()
            .min_h(px(36.))
            .flex()
            .items_center()
            .gap(px(7.))
            .px(px(12.))
            .border_b_1()
            .border_color(rgb(theme.line));
        let header = match &self.opened {
            Some(super::Opened {
                source: Source::Change { path, group },
                ..
            }) => {
                let (glyph, color) = file_icon(path.rsplit('/').next().unwrap_or(path), theme);
                let (before, after) = if group == "staged" {
                    ("HEAD", t("Index"))
                } else {
                    (t("Index"), t("Working tree"))
                };
                let side = |label: &str| {
                    div()
                        .flex_none()
                        .text_color(rgb(theme.heading))
                        .font_weight(FontWeight::MEDIUM)
                        .child(label.to_owned())
                };
                // A file shown whole has one side only.
                let compared = self.rows.is_some();
                header
                    .child(
                        div()
                            .flex_1()
                            .w_0()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap(px(7.))
                            .when(compared, |half| half.child(side(before)))
                            .child(icon(glyph, 14., color))
                            .child(
                                grow(path.clone())
                                    .text_size(ui_text(11.))
                                    .text_color(rgb(theme.muted)),
                            ),
                    )
                    .child(
                        div()
                            .flex_none()
                            .when(compared, |half| half.flex_1().w_0())
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .child(side(after))
                            .child(div().flex_1())
                            .children(compared.then(|| self.change_nav(theme, cx)))
                            .children(self.send_actions(theme, cx)),
                    )
            }
            _ => header
                .child(if self.marked.len() > 1 {
                    t("Multiple files selected")
                } else {
                    t("Diff preview")
                })
                .children(self.send_actions(theme, cx)),
        };
        let body = if count == 0 {
            let note = if self.loading {
                t("Loading Git changes…")
            } else if self.opened.is_some() {
                t("No text changes to display.")
            } else if self.marked.len() == 1 {
                "Preview unavailable for this change."
            } else {
                "Select a file to preview."
            };
            div()
                .flex_1()
                .flex()
                .items_center()
                .flex_col()
                .justify_center()
                .gap(px(8.))
                .text_color(rgb(theme.muted))
                .child(icon("git-branch", 28., theme.muted))
                .child(note)
                .into_any_element()
        } else if self.rows.is_some() {
            let path = match &self.opened {
                Some(super::Opened {
                    source: Source::Change { path, group },
                    ..
                }) => format!("diff-{group}-{path}"),
                _ => "diff".into(),
            };
            let body = self.diff_body(width, theme, family, window, cx);
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .child(body)
                .with_animation(
                    ElementId::Name(path.into()),
                    crate::motion::timing(200),
                    |diff, delta| diff.opacity(delta),
                )
                .into_any_element()
        } else {
            let lines = self.lines.clone();
            let widest = lines
                .iter()
                .enumerate()
                .max_by_key(|(_, line)| line.len())
                .map(|(index, _)| index);
            let syntax = self.syntax.clone();
            let list = uniform_list("git-diff", count, move |range: Range<usize>, _, cx| {
                range
                    .map(|index| {
                        let names = syntax.get(index).map(|sides| sides[1].as_slice());
                        let text = StyledText::new(lines[index].clone())
                            .with_highlights(diff_view::styles(names, cx));
                        div()
                            .h(diff_view::LINE)
                            .flex()
                            .items_center()
                            .whitespace_nowrap()
                            .child(number(Some(index as u32 + 1), theme))
                            .child(div().px(px(10.)).child(text))
                    })
                    .collect::<Vec<_>>()
            })
            .size_full()
            .with_width_from_item(widest)
            .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained);
            // The list draws its rows outside its own text style.
            div()
                .flex_1()
                .min_h_0()
                .font_family(family)
                .text_size(ui_text(12.))
                .line_height(diff_view::LINE)
                .child(list)
                .into_any_element()
        };
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .child(header)
            .child(body)
    }
}

/// The position among the changes, the line counts and the arrows between them.
impl GitPanel {
    fn change_nav(&self, theme: Theme, cx: &mut Context<Self>) -> Div {
        let (changes, added, removed) = self.diff_counts();
        let (_, addition, removal) = theme.diff_colors();
        let at = if changes == 0 {
            0
        } else {
            self.diff_position() + 1
        };
        let count = |text: String, color: u32| div().flex_none().text_color(rgb(color)).child(text);
        let arrow = |id, glyph, label, forward| {
            icon_button(id, glyph, label, theme)
                .size(px(22.))
                .on_click(cx.listener(move |panel, _, _, cx| panel.step_change(forward, cx)))
        };
        div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(6.))
            .text_size(ui_text(11.))
            .child(count(format!("{at} / {changes}"), theme.muted))
            .child(count(format!("+{added}"), addition))
            .child(count(format!("−{removed}"), removal))
            .child(arrow(
                "diff-previous",
                "chevron-up",
                t("Previous change"),
                false,
            ))
            .child(arrow("diff-next", "chevron-down", t("Next change"), true))
    }
}

pub(super) fn number(line: Option<u32>, theme: Theme) -> Div {
    div()
        .flex_none()
        .w(px(42.))
        .h_full()
        .px(px(6.))
        .flex()
        .justify_end()
        .text_size(ui_text(11.))
        .text_color(rgb(theme.muted))
        .children(line.map(|line| line.to_string()))
}

pub(super) fn commit_action_labels(
    action: &str,
    mode: &str,
) -> (&'static str, &'static str, &'static str, ui::Kind) {
    let (title, submit, detail, kind) = match action {
        "checkout" => (
            "Check out revision",
            "Check Out",
            "This checks out the selected commit in detached HEAD.",
            ui::Kind::Primary,
        ),
        "reset" => {
            let detail = match mode {
                "soft" => "Move HEAD and keep the index and working tree.",
                "mixed" => "Move HEAD and reset the index while keeping working files.",
                _ => "Move HEAD and reset the index and working tree to the selected commit.",
            };
            let title = match mode {
                "soft" => "Reset HEAD (Soft)",
                "mixed" => "Reset HEAD (Mixed)",
                _ => "Reset HEAD (Hard)",
            };
            (title, "Reset HEAD", detail, ui::Kind::Danger)
        }
        "stash-apply" => ("Apply Stash", "Apply", "Stash is kept.", ui::Kind::Primary),
        "stash-delete" => (
            "Delete Stash",
            "Delete",
            "Remove this stash permanently.",
            ui::Kind::Danger,
        ),
        "reword" => (
            "Edit commit message",
            "Save message",
            "Rewrite this commit and its descendants.",
            ui::Kind::Danger,
        ),
        "rebase" => (
            "Rebase Onto",
            "Rebase",
            "Replay the selected commits onto the destination revision.",
            ui::Kind::Danger,
        ),
        "revert" => (
            "Revert revisions",
            "Revert",
            "Create commits that revert the selected revisions.",
            ui::Kind::Primary,
        ),
        "squash" => (
            "Squash commits",
            "Squash commits",
            "Combine the selected commits into one and rewrite their descendants.",
            ui::Kind::Danger,
        ),
        "fixup" => (
            "Fixup commits",
            "Fixup commits",
            "Combine the selected commits and keep the oldest commit message.",
            ui::Kind::Danger,
        ),
        "delete" => (
            "Delete revisions",
            "Delete",
            "Remove these commits from this branch.",
            ui::Kind::Danger,
        ),
        "branch" => ("Create New Branch", "Create Branch", "", ui::Kind::Primary),
        _ => ("Create New Tag", "Create Tag", "", ui::Kind::Primary),
    };
    (t(title), t(submit), t(detail), kind)
}

impl GitPanel {
    fn action_dialog(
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
        } else if multiline && !super::commit_message_valid(&self.rewrite_message.read(cx).value())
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

impl Render for GitPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Prefs::get(cx).theme;
        let family = Prefs::get(cx).terminal_font(cx);
        let viewport = window.viewport_size();
        let remote = self.target.is_remote();
        let rows = match self.tab {
            Tab::Changes => self.changes(theme, cx),
            Tab::History | Tab::Stashes => match &self.data {
                Some(Loaded::History(page)) => {
                    let graphed = self.typed(cx).is_empty();
                    self.commit_rows(page, false, graphed, theme, cx)
                }
                Some(Loaded::Stashes(page)) => self.commit_rows(page, true, false, theme, cx),
                _ => Vec::new(),
            },
            Tab::Branches => self.branch_rows(theme, cx),
            Tab::Pulls => self.pull_rows(theme, cx),
        };
        let empty_pulls = self.tab == Tab::Pulls && rows.is_empty();
        let status = (!empty_pulls)
            .then(|| {
                self.error.clone().or_else(|| {
                    if remote && self.target.cwd().is_none() {
                        Some("Waiting for SSH Git access.".into())
                    } else if self.target.cwd().is_none() {
                        Some("Waiting for the shell directory.".into())
                    } else if self.busy {
                        Some(t("Updating Git changes…").into())
                    } else if let Some(notice) = self.notice.clone() {
                        Some(notice)
                    } else if self.loading && rows.is_empty() {
                        Some(t("Loading…").into())
                    } else if self.data.is_some() && rows.is_empty() {
                        Some(t("No reported changes").into())
                    } else {
                        None
                    }
                })
            })
            .flatten();
        let loading = status.as_deref() == Some(t("Loading…"));
        let status = status.filter(|_| !loading);
        let waiting = loading.then(|| {
            // Quick reads finish before this shows.
            let animation = Animation::new(std::time::Duration::from_millis(500));
            div()
                .absolute()
                .top(px(14.))
                .left(px(14.))
                .text_color(rgb(theme.muted))
                .child(t("Loading…"))
                .with_animation("git-loading", animation, |note, delta| {
                    note.opacity(((delta - 0.4) / 0.6).max(0.))
                })
        });
        let cwd = self.target.cwd().unwrap_or_default();
        let location = if remote && cwd.is_empty() {
            "SSH".into()
        } else if remote {
            format!("SSH · {cwd}")
        } else {
            format!("Local · {}", short_path(cwd))
        };
        let width = (viewport.width * 0.9).min(viewport.width - px(24.));
        let left = (viewport.width - width) / 2. + px(1. + ui::GAP);
        // The columns sit inside the dialog's border and padding.
        let inner = width - px(2. + 2. * ui::GAP);
        let branches = self.tab == Tab::Branches;
        let reserve = if branches {
            (inner * 0.6).min(px(365.))
        } else {
            px(200.)
        };
        let conflicted = self.tab == Tab::Changes
            && matches!(&self.opened, Some(super::Opened { source: Source::Change { group, .. }, .. }) if group == "conflicts");
        let preferred = self.widths[self.tab.index()]
            // A conflict needs the room more than the file list does.
            .or_else(|| (conflicted && inner < px(720.)).then_some(px(180.)))
            .or_else(|| (self.tab == Tab::Changes).then(|| changes_width(inner)))
            .or_else(|| (self.tab == Tab::History).then(|| (inner * 0.34).min(px(440.))));
        let sidebar_width = pane_width(preferred, inner, reserve);
        let history_available = inner - sidebar_width - px(5.);
        let branch_width = pane_width(self.branch_commits_width, history_available, px(200.));
        let header = div()
            .flex_none()
            .h(px(44.))
            .flex()
            .items_center()
            .gap(px(10.))
            .pl(px(14.))
            .pr(px(8.))
            .child(
                div()
                    .text_size(ui_text(14.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(theme.heading))
                    .child(t("Git")),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(ui_text(11.))
                    .text_color(rgb(theme.muted))
                    .child(location),
            )
            .when(!remote || !self.branch.is_empty(), |header| {
                header.child(
                    div()
                        .max_w(width * 0.3)
                        .min_w_0()
                        .h(px(ui::COMPACT_HEIGHT))
                        .flex()
                        .items_center()
                        .gap(px(5.))
                        .px(px(9.))
                        .rounded_full()
                        .bg(rgb(theme.accent_soft))
                        .text_size(ui_text(11.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(theme.heading))
                        .child(icon("git-branch", 13., theme.accent))
                        .child(div().min_w_0().truncate().child(self.branch.clone())),
                )
            })
            .child(
                icon_button("git-close", "x", t("Close"), theme)
                    .on_click(cx.listener(|panel, _, _, cx| panel.close(cx))),
            );
        let segments = Tab::ALL
            .into_iter()
            .enumerate()
            .map(|(index, (tab, label))| {
                ui::segment(("git-tab", index), t(label), self.tab == tab, theme).on_click(
                    cx.listener(move |panel, _, window, cx| {
                        panel.focus.focus(window, cx);
                        panel.select_tab(tab, window, cx);
                    }),
                )
            })
            .collect();
        let selected = self.tab.index();
        let tabs = ui::sliding_segments(&mut self.tab_slide, selected, segments, theme);
        let tree = self.tree;
        let toggle = |id: &'static str, glyph, label, on: bool| {
            small_button(id, glyph, label, theme)
                .when(on, |button| button.bg(rgb(theme.accent_soft)))
        };
        let changes = self.tab == Tab::Changes;
        let search_label = match self.tab {
            Tab::Stashes => "Search stashes",
            Tab::Branches => t("Search branches"),
            Tab::Pulls => t("Search pull requests"),
            _ => t("Search Git history"),
        };
        let filter = match self.tab {
            Tab::Pulls => Some(&self.pull_filter),
            _ => None,
        };
        let refresh = small_button("git-refresh", "refresh", t("Refresh"), theme)
            .when(self.busy || self.loading, |button| button.opacity(0.5))
            .on_click(cx.listener(|panel, _, _, cx| {
                if !panel.busy && !panel.loading {
                    panel.refresh(cx);
                }
            }));
        let views = changes.then(|| {
            div()
                .flex()
                .gap(px(6.))
                .child(
                    toggle("view-tree", "list-tree", t("View as tree"), tree).on_click(
                        cx.listener(|panel, _, _, cx| {
                            panel.tree = true;
                            cx.notify();
                        }),
                    ),
                )
                .child(
                    toggle("view-list", "list", t("View as list"), !tree).on_click(cx.listener(
                        |panel, _, _, cx| {
                            panel.tree = false;
                            cx.notify();
                        },
                    )),
                )
        });
        let toolbar = div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(6.))
            .p(px(8.))
            .children(filter.map(|filter| {
                filter.update(cx, |filter, _| filter.disabled = self.busy);
                filter.clone()
            }))
            .child(div().flex_1().min_w_0().child(ui::text_field(
                &self.search,
                search_label,
                Some("search"),
                Vec::new(),
                window,
                cx,
                theme,
            )))
            .when(
                matches!(self.tab, Tab::History | Tab::Stashes) && !self.typed(cx).is_empty(),
                |bar| {
                    bar.child(
                        small_button("git-clear-search", "x", t("Clear history search"), theme)
                            .on_click(cx.listener(|panel, _, window, cx| {
                                panel.search.update(cx, |input, cx| {
                                    input.set_value("", window, cx);
                                    input.focus(window, cx);
                                });
                                panel.search_now(cx);
                            })),
                    )
                },
            );
        let (toolbar, branch_toolbar, refresh) = if changes {
            (None, None, Some(refresh))
        } else if branches {
            (None, Some(toolbar.child(refresh)), None)
        } else {
            (Some(toolbar.child(refresh)), None, None)
        };
        let tab_bar = div()
            .flex_none()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .px(px(ui::GAP))
            .pb(px(ui::GAP))
            .child(tabs)
            .child(
                div()
                    .flex()
                    .gap(px(6.))
                    .children(views)
                    .when(!self.target.is_remote(), |bar| {
                        bar.child(
                            small_button(
                                "agent-worktree",
                                "git-branch",
                                t("Worktree Manager"),
                                theme,
                            )
                            .debug_selector(|| "worktree-manager".into())
                            .on_click(cx.listener(
                                |panel, _, window, cx| panel.manage_worktrees(window, cx),
                            )),
                        )
                    })
                    .children(refresh),
            );
        let status = status.map(|status| {
            div()
                .flex_none()
                .px(px(12.))
                .py(px(7.))
                .text_color(rgb(if self.error.is_some() {
                    theme.error
                } else {
                    theme.secondary
                }))
                .child(status)
        });
        let sidebar = div()
            .flex_none()
            .w(sidebar_width)
            .h_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(rgb(theme.terminal.background))
            .children(branch_toolbar)
            .child(
                div()
                    .id(("git-rows", self.tab.index()))
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.list_scroll)
                    .when(matches!(self.tab, Tab::History | Tab::Stashes), |list| {
                        list.track_focus(&self.commits_focus)
                    })
                    .when(branches, |list| list.track_focus(&self.catalog_focus))
                    .when(matches!(self.tab, Tab::History | Tab::Stashes), |list| {
                        list.on_scroll(cx.listener(|panel, event, window, cx| {
                            panel.scroll_history(false, event, window, cx);
                        }))
                    })
                    .flex()
                    .flex_col()
                    .when(self.tab == Tab::Changes, |list| {
                        list.child(self.commit_box(theme, window, cx))
                    })
                    .when(matches!(self.tab, Tab::History | Tab::Stashes), |list| {
                        list.child(
                            div()
                                .flex_none()
                                .px(px(12.))
                                .py(px(6.))
                                .text_size(ui_text(11.))
                                .text_color(rgb(theme.secondary))
                                .border_b_1()
                                .border_color(rgb(theme.line))
                                .child(if self.tab == Tab::Stashes {
                                    "Stashes"
                                } else {
                                    "All branches, remotes and tags"
                                }),
                        )
                    })
                    .children(rows),
            );
        let resizing = self.resizing;
        let divider = |branch: bool, edge: Pixels, cx: &mut Context<Self>| {
            resize_handle(
                if branch {
                    "git-branch-resize"
                } else {
                    "git-resize"
                },
                Axis::Horizontal,
                HandleLine::Gap,
                resizing.is_some_and(|(active, _, _)| active == branch),
                theme,
            )
            .h_full()
            .debug_selector(move || format!("git-divider-{branch}"))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |panel, event: &MouseDownEvent, _, cx| {
                    if event.click_count == 2 && panel.tab == Tab::Changes {
                        panel.widths[panel.tab.index()] = None;
                        panel.resizing = None;
                        cx.notify();
                        return;
                    }
                    let before = if branch {
                        panel.branch_commits_width
                    } else {
                        panel.widths[panel.tab.index()]
                    };
                    panel.resizing = Some((branch, event.position.x - edge, before));
                    cx.notify();
                }),
            )
        };
        // Branches keep their own column beside the chosen branch's commits.
        let commits = (branches && self.tip.is_some()).then(|| {
            let rows = self
                .tip_history
                .as_ref()
                .map(|page| self.commit_rows(page, false, true, theme, cx));
            div()
                .id("branch-commits")
                .flex_none()
                .w(branch_width)
                .h_full()
                .flex()
                .flex_col()
                .overflow_y_scroll()
                .track_scroll(&self.branch_scroll)
                .track_focus(&self.commits_focus)
                .bg(rgb(theme.terminal.background))
                .on_scroll(cx.listener(|panel, event, window, cx| {
                    panel.scroll_history(true, event, window, cx);
                }))
                .children(self.tip.as_ref().map(|tip| {
                    div()
                        .flex_none()
                        .px(px(12.))
                        .py(px(6.))
                        .text_size(ui_text(11.))
                        .text_color(rgb(theme.secondary))
                        .child(tip.name.clone())
                }))
                .children(rows.into_iter().flatten())
        });
        let right = if conflicted {
            self.conflict_view(history_available, theme, family, window, cx)
                .into_any_element()
        } else if self.tab == Tab::Changes {
            self.editor(history_available, theme, family, window, cx)
                .into_any_element()
        } else {
            self.detail(theme, family, cx)
        };
        let prompt = self.action_dialog(theme, viewport.height, window, cx);
        let branch_divider = (branches && self.tip.is_some())
            .then(|| divider(true, left + sidebar_width + px(5.) + branch_width, cx));
        let content = if empty_pulls {
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(10.))
                .p(px(32.))
                .text_center()
                .child(icon("git-pull-request", 34., theme.muted))
                .child(
                    div()
                        .text_size(ui_text(14.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(if self.loading {
                            t("Loading pull requests…")
                        } else if self.data.is_some() {
                            t("No matching pull requests.")
                        } else {
                            t("Pull requests unavailable.")
                        }),
                )
                .children((!self.loading).then(|| {
                    div()
                        .max_w(px(400.))
                        .text_color(rgb(theme.secondary))
                        .child(self.error.clone().unwrap_or_else(|| {
                            if self.typed(cx).is_empty() {
                                "There are no pull requests for this status.".to_owned()
                            } else {
                                "Try a different search.".to_owned()
                            }
                        }))
                }))
        } else {
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .px(px(ui::GAP))
                .pb(px(ui::GAP))
                .child(ui::card(sidebar, rgb(theme.frame)).flex_none())
                .child(divider(false, left + sidebar_width, cx))
                .children(commits.map(|list| ui::card(list, rgb(theme.frame)).flex_none()))
                .children(branch_divider)
                .child(
                    ui::card(
                        div()
                            .flex_1()
                            .min_w_0()
                            .min_h_0()
                            .flex()
                            .flex_col()
                            .bg(rgb(theme.terminal.background))
                            .child(right),
                        rgb(theme.frame),
                    )
                    .flex_1(),
                )
        };
        // Driven by the clock: an animation element would restart what is inside.
        let now = cx.background_executor().now();
        let progress = |since: std::time::Instant, length: std::time::Duration| {
            (now.saturating_duration_since(since).as_secs_f32() / length.as_secs_f32()).min(1.)
        };
        let (shown, rise, moving) = match self.closing_at {
            _ if cx.reduce_motion() => (1., 0., false),
            Some(since) => {
                let gone = progress(since, LEAVE);
                (1. - gone * gone, 10. * gone * gone, gone < 1.)
            }
            None => {
                let came = progress(self.opened_at, ENTER);
                let shown = ease_out_quint()(came);
                (shown, 18. * (1. - shown), came < 1.)
            }
        };
        if moving {
            window.request_animation_frame();
        }
        let dialog = div()
            .opacity(shown)
            .mt(px(rise))
            .w(width)
            // Short windows give the resolver nearly all of their height.
            .h(if conflicted && viewport.height < px(700.) {
                viewport.height - px(24.)
            } else {
                viewport.height * 0.8
            })
            .flex()
            .flex_col()
            .overflow_hidden()
            .rounded(px(ui::CARD_RADIUS + ui::GAP))
            .border_1()
            .border_color(rgb(theme.line))
            .bg(rgb(theme.frame))
            .shadow_lg()
            .font_family(".SystemUIFont")
            .text_size(ui_text(12.))
            .line_height(ui_text(17.))
            .text_color(rgb(theme.text))
            .on_mouse_down_out(cx.listener(|panel, _, window, cx| {
                if panel.ask.is_none() {
                    panel.escape(window, cx);
                }
            }))
            .child(header)
            .child(tab_bar)
            .children(toolbar)
            .when(prompt.is_none(), |dialog| dialog.children(status))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .relative()
                    .flex()
                    .flex_col()
                    .child(content.fade_up(("git-page", self.tab.index())))
                    .children(waiting),
            );
        div()
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .justify_center()
            .items_center()
            .bg(rgba((0x44 as f32 * shown) as u32))
            .track_focus(&self.focus)
            .on_mouse_move(cx.listener(move |panel, event: &MouseMoveEvent, _, cx| {
                // A release outside the panel never arrives as a mouse up here.
                if event.dragging() {
                    panel.resize_conflict(event.position.y, cx);
                } else if panel.conflict_resizing.take().is_some() {
                    cx.notify();
                }
                if !event.dragging() {
                    if panel.resizing.take().is_some() {
                        cx.notify();
                    }
                } else if let Some((branch, offset, _)) = panel.resizing {
                    let size = event.position.x - left - offset;
                    if branch {
                        panel.branch_commits_width = Some(pane_width(
                            Some(size - sidebar_width - px(5.)),
                            history_available,
                            px(200.),
                        ));
                    } else {
                        panel.widths[panel.tab.index()] =
                            Some(pane_width(Some(size), inner, reserve));
                    }
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|panel, _, _, cx| {
                    if panel.resizing.take().is_some() | panel.conflict_resizing.take().is_some() {
                        cx.notify();
                    }
                }),
            )
            .capture_key_down(cx.listener(|panel, event: &KeyDownEvent, window, cx| {
                if panel.resolver_key_down(event, window, cx) {
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|panel, _: &Escape, window, cx| {
                cx.stop_propagation();
                panel.escape(window, cx);
            }))
            .on_key_down(cx.listener(|panel, event: &KeyDownEvent, window, cx| {
                let key = &event.keystroke;
                if key.key == "escape" {
                    cx.stop_propagation();
                    panel.escape(window, cx);
                } else if matches!(panel.ask, Some((Ask::Worktrees(_), _)))
                    && key.key == "w"
                    && !key.modifiers.modified()
                    && !panel.loading
                {
                    cx.stop_propagation();
                    panel.ask_worktree(window, cx);
                } else if panel.ask.is_some() {
                } else if !panel.focus.is_focused(window) {
                    panel.list_key(event, window, cx);
                } else if !key.modifiers.modified() {
                    let total = Tab::ALL.len();
                    let index = panel.tab.index();
                    let next = match key.key.as_str() {
                        "left" => (index + total - 1) % total,
                        "right" => (index + 1) % total,
                        "w" if !panel.target.is_remote() => {
                            cx.stop_propagation();
                            panel.ask_worktree(window, cx);
                            return;
                        }
                        "home" => 0,
                        "end" => total - 1,
                        "down"
                            if matches!(panel.tab, Tab::Branches | Tab::History | Tab::Stashes) =>
                        {
                            if panel.tab == Tab::Branches {
                                &panel.catalog_focus
                            } else {
                                &panel.commits_focus
                            }
                            .focus(window, cx);
                            panel.list_key(event, window, cx);
                            return;
                        }
                        _ => return,
                    };
                    cx.stop_propagation();
                    panel.select_tab(Tab::ALL[next].0, window, cx);
                }
            }))
            .child(dialog)
            .children(self.context_menu(theme, viewport.height, cx))
            .children(prompt)
    }
}

#[cfg(test)]
mod tests {
    use super::{changes_width, pane_width, px};
    use crate::{
        git::{GitPanel, Loaded, SessionTarget},
        prefs::Prefs,
    };
    use gpui::{Modifiers, TestAppContext, size};
    use rakit_terminal::git::Change;

    #[gpui::test]
    fn worktree_manager_opens_existing_checkout_without_an_agent(cx: &mut TestAppContext) {
        use std::sync::atomic::AtomicBool;
        let temp = tempfile::tempdir().unwrap();
        let repo = temp.path().join("project");
        std::fs::create_dir(&repo).unwrap();
        let cwd = repo.to_str().unwrap();
        for args in [
            vec!["init", "-q"],
            vec![
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.invalid",
                "-c",
                "core.hooksPath=/dev/null",
                "-c",
                "commit.gpgsign=false",
                "commit",
                "--allow-empty",
                "-m",
                "test",
            ],
        ] {
            assert!(
                rakit_terminal::git::command(cwd)
                    .args(args)
                    .output()
                    .unwrap()
                    .status
                    .success()
            );
        }
        let path =
            rakit_terminal::git::branches::agent_worktree(cwd, "task", &AtomicBool::new(false))
                .unwrap();
        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(Prefs::new(Default::default()));
        });
        let (panel, cx) = cx.add_window_view(|window, cx| {
            let mut panel = GitPanel::new(window, cx);
            panel.target = SessionTarget::Local(Some((cwd.to_owned(), 1)));
            panel.focus.focus(window, cx);
            panel
        });
        let opened = std::rc::Rc::new(std::cell::Cell::new(false));
        let observed = opened.clone();
        panel.update(cx, |_, cx| {
            cx.subscribe(&cx.entity(), move |_, _, event: &crate::git::Event, _| {
                if let crate::git::Event::Worktree(folder, None) = event {
                    assert_eq!(folder, &path);
                    observed.set(true);
                }
            })
            .detach();
        });
        cx.run_until_parked();
        cx.simulate_resize(size(px(640.), px(420.)));
        cx.run_until_parked();
        let button = cx.debug_bounds("worktree-manager").unwrap();
        cx.simulate_click(button.center(), Modifiers::default());
        cx.run_until_parked();
        panel.read_with(cx, |panel, _| {
            assert!(
                matches!(&panel.ask, Some((super::Ask::Worktrees(rows), _)) if rows.len() == 2),
                "{:?}",
                panel.error
            );
        });
        assert!(cx.debug_bounds("remove-worktree-0").is_none());
        let remove = cx.debug_bounds("remove-worktree-1").unwrap();
        let open = cx.debug_bounds("open-worktree-1").unwrap();
        assert!(open.right() + px(6.) <= remove.left() && remove.right() <= px(640.));
        cx.simulate_click(remove.center(), Modifiers::default());
        cx.run_until_parked();
        cx.simulate_prompt_answer("Cancel");
        cx.run_until_parked();
        let refresh = cx.debug_bounds("refresh-worktrees").unwrap();
        cx.simulate_click(refresh.center(), Modifiers::default());
        cx.run_until_parked();
        let open = cx.debug_bounds("open-worktree-1").unwrap();
        cx.simulate_click(open.center(), Modifiers::default());
        cx.run_until_parked();
        assert!(opened.get());
    }

    #[gpui::test]
    fn worktree_shortcut_asks_for_branch_then_agent(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(Prefs::new(Default::default()));
        });
        let (panel, cx) = cx.add_window_view(|window, cx| {
            let mut panel = GitPanel::new(window, cx);
            panel.target = SessionTarget::Local(Some(("/tmp".into(), 1)));
            panel.focus.focus(window, cx);
            panel
        });
        cx.run_until_parked();
        cx.simulate_keystrokes("w");
        cx.run_until_parked();
        panel.read_with(cx, |panel, _| {
            assert!(matches!(panel.ask, Some((super::Ask::Worktree, _))))
        });
        cx.simulate_input("task-a");
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        panel.read_with(cx, |panel, cx| {
            assert!(
                matches!(&panel.ask, Some((super::Ask::LaunchAgent(name), _)) if name == "task-a")
            );
            assert_eq!(panel.answer.read(cx).value(), "codex");
        });
    }

    #[gpui::test]
    fn diff_scrolls_code_without_wrapping(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(Prefs::new(Default::default()));
        });
        let (panel, cx) = cx.add_window_view(|window, cx| {
            let mut panel = GitPanel::new(window, cx);
            panel.target = SessionTarget::Local(Some(("/tmp".into(), 1)));
            panel.data = Some(Loaded::Changes(vec![]));
            panel.show_diff(
                &format!("@@ -1 +1 @@\n-short\n+{}\n", "café_".repeat(30)),
                cx,
            );
            panel
        });
        cx.simulate_resize(size(px(810.), px(540.)));
        cx.run_until_parked();
        let selectors = ["diff-old", "diff-new"];
        let before = selectors.map(|s| cx.debug_bounds(s).unwrap());
        let scroll = |dx| gpui::ScrollEvent {
            position: before[1].origin + gpui::point(px(4.), px(4.)),
            delta: gpui::ScrollDelta::Pixels(gpui::point(px(dx), px(0.))),
            ..Default::default()
        };
        cx.simulate_event(scroll(-80.));
        cx.run_until_parked();
        assert_eq!(panel.update(cx, |p, _| p.diff_x), px(80.));
        for (selector, before) in selectors.into_iter().zip(before) {
            let after = cx.debug_bounds(selector).unwrap();
            assert_eq!(after.left(), before.left() - px(80.));
            assert_eq!(after.top(), before.top());
        }
        cx.simulate_event(scroll(100.));
        cx.run_until_parked();
        assert_eq!(panel.update(cx, |p, _| p.diff_x), px(0.));
    }

    #[gpui::test]
    fn changes_reclaim_action_space_until_hover(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(Prefs::new(Default::default()));
        });
        let (panel, cx) = cx.add_window_view(|window, cx| {
            let mut panel = GitPanel::new(window, cx);
            panel.target = SessionTarget::Local(Some(("/tmp".into(), 1)));
            panel.data = Some(Loaded::Changes(
                [
                    "crates/rakit-app/src/preview/group.rs",
                    "crates/rakit-app/src/workspace/panes.rs",
                    "crates/rakit-core/lib.rs",
                ]
                .into_iter()
                .map(|path| Change {
                    path: path.into(),
                    group: "modified".into(),
                    status: "M".into(),
                    original: None,
                })
                .collect(),
            ));
            panel
        });
        cx.simulate_resize(size(px(810.), px(540.)));
        cx.run_until_parked();
        let name = cx.debug_bounds("change-name-4").unwrap();
        assert!(name.size.width >= px(140.), "{name:?}");
        cx.simulate_mouse_move(name.center(), None, Modifiers::default());
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
        let hovered = cx.debug_bounds("change-name-4").unwrap();
        assert!(
            hovered.size.width <= name.size.width - px(40.) && hovered.size.width >= px(90.),
            "{hovered:?}"
        );
        cx.simulate_mouse_move(gpui::point(px(500.), px(310.)), None, Modifiers::default());
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
        assert_eq!(
            cx.debug_bounds("change-name-4").unwrap().size.width,
            name.size.width
        );
        panel.update(cx, |panel, cx| {
            panel.widths[panel.tab.index()] = Some(px(200.));
            cx.notify();
        });
        cx.run_until_parked();
        assert!(cx.debug_bounds("change-name-4").unwrap().size.width < name.size.width);
        let position = cx.debug_bounds("git-divider-false").unwrap().center();
        cx.simulate_event(gpui::MouseDownEvent {
            position,
            button: gpui::MouseButton::Left,
            click_count: 2,
            ..Default::default()
        });
        cx.simulate_event(gpui::MouseUpEvent {
            position,
            button: gpui::MouseButton::Left,
            click_count: 2,
            ..Default::default()
        });
        cx.run_until_parked();
        assert_eq!(
            cx.debug_bounds("change-name-4").unwrap().size.width,
            name.size.width
        );
    }

    #[gpui::test]
    fn closing_waits_for_the_dialog_to_leave(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(Prefs::new(Default::default()));
        });
        let (panel, cx) = cx.add_window_view(GitPanel::new);
        let closed = std::rc::Rc::new(std::cell::Cell::new(0));
        let seen = closed.clone();
        cx.update(|_, cx| {
            cx.subscribe(&panel, move |_, event, _| {
                if matches!(event, crate::git::Event::Close) {
                    seen.set(seen.get() + 1);
                }
            })
            .detach();
        });
        panel.update(cx, |panel, cx| {
            panel.close(cx);
            panel.close(cx);
        });
        cx.run_until_parked();
        assert_eq!(closed.get(), 0);
        cx.executor().advance_clock(super::LEAVE);
        cx.run_until_parked();
        assert_eq!(closed.get(), 1);
    }

    #[test]
    fn changes_leave_room_for_the_diff() {
        assert_eq!(changes_width(px(715.)), px(260.));
        assert!(changes_width(px(500.)) <= px(231.));
        assert_eq!(changes_width(px(1600.)), px(340.));
    }

    #[test]
    fn branch_columns_leave_room_for_details() {
        let dialog = px(600.);
        let catalog = pane_width(Some(px(900.)), dialog, px(365.));
        let remaining = dialog - catalog - px(5.);
        let history = pane_width(Some(px(900.)), remaining, px(200.));

        assert!(catalog >= px(160.));
        assert!(history >= px(160.));
        assert!(remaining - history - px(5.) >= px(200.));
        assert_eq!(pane_width(None, px(1_000.), px(200.)), px(280.));
    }
}
