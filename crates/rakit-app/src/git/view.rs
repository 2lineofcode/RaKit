//! RaKit's Git dialog.

use super::{Event, GitPanel, Loaded, Source, Tab, diff_rows};
use crate::{
    explorer::view::file_icon,
    icons::{icon, icon_button, short_path},
    prefs::Prefs,
};
use gpui::{prelude::*, *};
use gpui_kit::component::input::{Escape, Input, Textarea};
use rakit_core::theme::Theme;
use rakit_terminal::git::{self, Change, DiscardFile};
use std::ops::Range;

const SIDEBAR: Pixels = px(300.);
const LINE: Pixels = px(18.);
const GROUPS: [(&str, &str); 3] = [
    ("staged", "Staged"),
    ("modified", "Unstaged"),
    ("conflicts", "Conflicts"),
];

fn alpha(color: u32, alpha: u32) -> Rgba {
    rgba((color << 8) | alpha)
}

fn link(id: impl Into<ElementId>, label: impl Into<SharedString>, theme: Theme) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .cursor_pointer()
        .px(px(6.))
        .rounded(px(4.))
        .text_size(px(11.))
        .text_color(rgb(theme.secondary))
        .hover(move |item| item.bg(rgb(theme.raised)).text_color(rgb(theme.text)))
        .child(label.into())
}

fn row(id: impl Into<ElementId>, theme: Theme) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .flex()
        .items_center()
        .gap(px(7.))
        .px(px(10.))
        .py(px(5.))
        .cursor_pointer()
        .hover(move |row| row.bg(rgb(theme.control)))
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

fn badge(status: &str) -> &'static str {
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

/// Folder rows and files of one group, as a tree or a flat list.
enum Entry<'a> {
    Folder(String, usize),
    File(&'a Change, usize),
}

impl GitPanel {
    fn entries<'a>(&self, group: &str, members: &[&'a Change]) -> Vec<Entry<'a>> {
        if !self.tree {
            return members.iter().map(|file| Entry::File(file, 0)).collect();
        }
        let mut sorted = members.to_vec();
        sorted.sort_by(|a, b| a.path.cmp(&b.path));
        let mut rows = Vec::new();
        let mut open: Vec<&str> = Vec::new();
        for file in sorted {
            let mut parts: Vec<&str> = file.path.split('/').collect();
            parts.pop();
            let shared = open.iter().zip(&parts).take_while(|(a, b)| a == b).count();
            open.truncate(shared);
            let hidden = |folders: &[&str]| {
                (1..=folders.len()).any(|depth| {
                    self.collapsed
                        .contains(&format!("{group}/{}", folders[..depth].join("/")))
                })
            };
            for part in parts.iter().skip(shared) {
                if !hidden(&open) {
                    let path = open
                        .iter()
                        .chain([part])
                        .copied()
                        .collect::<Vec<_>>()
                        .join("/");
                    rows.push(Entry::Folder(path, open.len()));
                }
                open.push(part);
            }
            if !hidden(&open) {
                rows.push(Entry::File(file, open.len()));
            }
        }
        rows
    }

    fn toggle_group(&mut self, key: String, cx: &mut Context<Self>) {
        if !self.collapsed.remove(&key) {
            self.collapsed.insert(key);
        }
        cx.notify();
    }

    fn discard(&mut self, files: Vec<DiscardFile>, window: &mut Window, cx: &mut Context<Self>) {
        let detail = match files.as_slice() {
            [file] => format!("{} cannot be recovered.", file.path),
            files => format!("Changes in {} files cannot be recovered.", files.len()),
        };
        self.confirm("Discard changes?", &detail, window, cx, move |panel, cx| {
            panel.write(cx, move |cwd, stop| {
                git::discard::discard(cwd, &files, stop)
            });
        });
    }

    fn file_row(
        &self,
        index: usize,
        file: &Change,
        depth: usize,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (path, group) = (file.path.clone(), file.group.clone());
        let selected = matches!(&self.opened, Some(opened) if opened.source == Source::Change {
            path: path.clone(), group: group.clone() });
        let (folder, name) = path.rsplit_once('/').unwrap_or(("", &path));
        let (glyph, color) = file_icon(name, theme);
        let status = match file.group.as_str() {
            "conflicts" => theme.error,
            "staged" | "untracked" => theme.success,
            _ => theme.secondary,
        };
        let staged = group == "staged";
        let conflict = group == "conflicts";
        let open = (path.clone(), group.clone());
        let stage = (path.clone(), group.clone());
        let discard = (path.clone(), group.clone());
        row(("change", index), theme)
            .group("change")
            .pl(px(if self.tree {
                20. + depth as f32 * 12.
            } else {
                20.
            }))
            .pr(px(4.))
            .when(selected, |row| row.bg(rgb(theme.accent_soft)))
            .child(icon(glyph, 14., color))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .gap(px(7.))
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .child(name.to_owned())
                    .when(!self.tree && !folder.is_empty(), |label| {
                        label.child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_size(px(10.))
                                .text_color(rgb(theme.muted))
                                .child(folder.to_owned()),
                        )
                    }),
            )
            .child(
                div()
                    .text_size(px(11.))
                    .text_color(rgb(status))
                    .child(badge(&file.status)),
            )
            .child(
                div()
                    .flex()
                    .invisible()
                    .group_hover("change", |actions| actions.visible())
                    .when(!staged && !conflict, |actions| {
                        actions.child(
                            small_button(("discard", index), "discard", "Discard changes", theme)
                                .on_click(cx.listener(move |panel, _, window, cx| {
                                    cx.stop_propagation();
                                    let (path, group) = discard.clone();
                                    panel.discard(vec![DiscardFile { path, group }], window, cx);
                                })),
                        )
                    })
                    .child(
                        small_button(
                            ("stage", index),
                            if staged { "minus" } else { "plus" },
                            if staged { "Unstage file" } else { "Stage file" },
                            theme,
                        )
                        .on_click(cx.listener(move |panel, _, _, cx| {
                            cx.stop_propagation();
                            let (path, group) = stage.clone();
                            panel.write(cx, move |cwd, stop| {
                                git::staging::change(cwd, &path, &group, stop)
                            });
                        })),
                    ),
            )
            .on_click(cx.listener(move |panel, _, _, cx| {
                panel.open_change(open.0.clone(), open.1.clone(), cx)
            }))
            .into_any_element()
    }

    fn changes(&self, theme: Theme, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(Loaded::Changes(changes)) = &self.data else {
            return Vec::new();
        };
        let mut rows = Vec::new();
        let mut index = 0;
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
                    .min_h(px(34.))
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .px(px(8.))
                    .border_y_1()
                    .border_color(rgb(theme.line))
                    .bg(rgb(theme.control))
                    .cursor_pointer()
                    .text_size(px(11.))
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
                    .child(div().flex_1().child(label))
                    .when(group == "modified", |header| {
                        header.child(
                            small_button("discard-all", "discard", "Discard all changes", theme)
                                .on_click(cx.listener(move |panel, _, window, cx| {
                                    cx.stop_propagation();
                                    panel.discard(working.clone(), window, cx);
                                })),
                        )
                    })
                    .when(group != "conflicts", |header| {
                        let staged = group == "staged";
                        header.child(
                            small_button(
                                ("stage-all", number),
                                if staged { "minus" } else { "plus" },
                                if staged {
                                    "Unstage all changes"
                                } else {
                                    "Stage all changes"
                                },
                                theme,
                            )
                            .on_click(cx.listener(
                                move |panel, _, _, cx| {
                                    cx.stop_propagation();
                                    if staged {
                                        panel.write(cx, git::staging::unstage_all);
                                    } else {
                                        panel.write(cx, git::staging::all);
                                    }
                                },
                            )),
                        )
                    })
                    .child(
                        div()
                            .min_w(px(18.))
                            .h(px(16.))
                            .px(px(5.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(8.))
                            .bg(rgb(theme.accent))
                            .text_size(px(10.))
                            .text_color(rgb(theme.accent_contrast))
                            .child(members.len().to_string()),
                    )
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
                    Entry::File(file, depth) => self.file_row(index, file, depth, theme, cx),
                    Entry::Folder(path, depth) => {
                        let key = format!("{group}/{path}");
                        let closed = self.collapsed.contains(&key);
                        let name = path.rsplit('/').next().unwrap_or(&path).to_owned();
                        row(("folder", index), theme)
                            .gap(px(5.))
                            .pl(px(8. + depth as f32 * 12.))
                            .text_color(rgb(theme.secondary))
                            .child(icon(
                                if closed {
                                    "chevron-right"
                                } else {
                                    "chevron-down"
                                },
                                12.,
                                theme.secondary,
                            ))
                            .child(grow(name))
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

    fn commits(&self, theme: Theme, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let (page, stash) = match &self.data {
            Some(Loaded::History(page)) => (page, false),
            Some(Loaded::Stashes(page)) => (page, true),
            _ => return Vec::new(),
        };
        let mut rows = Vec::new();
        for (index, commit) in page.commits.iter().enumerate() {
            let hash = commit.hash.clone();
            let source = if stash {
                Source::Stash(hash.clone())
            } else {
                Source::Commit(hash.clone())
            };
            let selected = self.opened.as_ref().is_some_and(|o| o.source == source);
            let short = hash.chars().take(7).collect::<String>();
            let heading = format!("{short} {}", commit.subject);
            let refs = commit.refs.iter().map(|reference| {
                div()
                    .flex_none()
                    .px(px(4.))
                    .rounded(px(3.))
                    .border_1()
                    .border_color(rgb(theme.control_border))
                    .text_size(px(10.))
                    .text_color(rgb(theme.accent))
                    .child(reference.name.clone())
            });
            rows.push(
                row(("commit", index), theme)
                    .h(px(44.))
                    .when(selected, |row| row.bg(rgb(theme.accent_soft)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(
                                div()
                                    .flex()
                                    .gap(px(4.))
                                    .overflow_hidden()
                                    .children(refs)
                                    .child(
                                        div()
                                            .min_w_0()
                                            .truncate()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(commit.subject.clone()),
                                    ),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(11.))
                                    .text_color(rgb(theme.secondary))
                                    .child(format!("{} · {short}", commit.author)),
                            ),
                    )
                    .on_click(cx.listener(move |panel, _, _, cx| {
                        panel.open_commit(source.clone(), heading.clone(), cx)
                    }))
                    .into_any_element(),
            );
            if !selected {
                continue;
            }
            let actions: &[(&'static str, &'static str, &'static str, bool)] = if stash {
                &[
                    ("Apply", "stash-apply", "", false),
                    ("Delete", "stash-delete", "", true),
                ]
            } else {
                &[
                    ("Checkout", "checkout", "", false),
                    ("Branch", "branch", "", false),
                    ("Tag", "tag", "", false),
                    ("Copy patch", "patch", "", false),
                    ("Revert", "revert", "", true),
                    ("Reword", "reword", "", true),
                    ("Drop", "delete", "", true),
                    ("Soft reset", "reset", "soft", true),
                    ("Mixed reset", "reset", "mixed", true),
                    ("Hard reset", "reset", "hard", true),
                ]
            };
            rows.push(
                div()
                    .flex_none()
                    .flex()
                    .flex_wrap()
                    .gap(px(2.))
                    .px(px(6.))
                    .py(px(4.))
                    .children(actions.iter().enumerate().map(
                        |(number, &(label, action, mode, dangerous))| {
                            let hash = hash.clone();
                            link(("commit-action", number), label, theme).on_click(cx.listener(
                                move |panel, _, window, cx| {
                                    let hash = hash.clone();
                                    if dangerous {
                                        panel.confirm(
                                            label,
                                            "This rewrites or removes repository state.",
                                            window,
                                            cx,
                                            move |panel, cx| {
                                                panel.commit_action(action, hash, mode, cx)
                                            },
                                        );
                                    } else {
                                        panel.commit_action(action, hash, mode, cx);
                                    }
                                },
                            ))
                        },
                    ))
                    .into_any_element(),
            );
        }
        rows
    }

    fn branches(&self, theme: Theme, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(Loaded::Branches(branches)) = &self.data else {
            return Vec::new();
        };
        branches
            .iter()
            .enumerate()
            .map(|(index, branch)| {
                let actions: &[(&'static str, &'static str, bool)] = if branch.current {
                    &[
                        ("Pull", "pull", false),
                        ("Push", "push", false),
                        ("Rename", "rename", false),
                        ("New", "create", false),
                    ]
                } else if branch.remote {
                    &[("New", "create", false), ("Merge", "merge", true)]
                } else {
                    &[
                        ("Switch", "checkout", false),
                        ("Merge", "merge", true),
                        ("Delete", "delete", true),
                    ]
                };
                let glyph = if branch.current {
                    "check"
                } else {
                    "git-branch"
                };
                row(("branch", index), theme)
                    .child(icon(glyph, 14., theme.secondary))
                    .child(grow(branch.name.clone()))
                    .children(actions.iter().enumerate().map(
                        |(number, &(label, action, dangerous))| {
                            let branch = branch.clone();
                            link(("branch-action", index * 8 + number), label, theme).on_click(
                                cx.listener(move |panel, _, window, cx| {
                                    let branch = branch.clone();
                                    if dangerous {
                                        panel.confirm(
                                            label,
                                            &branch.name.clone(),
                                            window,
                                            cx,
                                            move |panel, cx| {
                                                panel.branch_action(action, branch, cx)
                                            },
                                        );
                                    } else {
                                        panel.branch_action(action, branch, cx);
                                    }
                                }),
                            )
                        },
                    ))
                    .into_any_element()
            })
            .collect()
    }

    fn pulls(&self, theme: Theme, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(Loaded::Pulls(_, pulls)) = &self.data else {
            return Vec::new();
        };
        pulls
            .iter()
            .enumerate()
            .map(|(index, pull)| {
                let number = pull.number;
                let author = pull
                    .author
                    .as_ref()
                    .map_or("", |author| author.login.as_str())
                    .to_owned();
                let draft = if pull.is_draft { "Draft · " } else { "" };
                row(("pull", index), theme)
                    .when(
                        self.opened
                            .as_ref()
                            .is_some_and(|o| o.source == Source::Pull(number)),
                        |row| row.bg(rgb(theme.accent_soft)),
                    )
                    .child(grow(format!("#{number} {draft}{}", pull.title)))
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(rgb(theme.secondary))
                            .child(author),
                    )
                    .on_click(cx.listener(move |panel, _, _, cx| panel.open_pull(number, cx)))
                    .into_any_element()
            })
            .collect()
    }

    /// The commit box over the changes list.
    fn commit_box(&self, theme: Theme, cx: &mut Context<Self>) -> Div {
        let ready = !self.busy
            && !self.message.read(cx).value().trim().is_empty()
            && matches!(&self.data, Some(Loaded::Changes(changes))
                if changes.iter().any(|c| c.group == "staged")
                    && changes.iter().all(|c| c.group != "conflicts"));
        div()
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(8.))
            .p(px(10.))
            .capture_key_down(cx.listener(|panel, event: &KeyDownEvent, window, cx| {
                let key = &event.keystroke;
                if key.modifiers.platform && key.key == "enter" {
                    cx.stop_propagation();
                    panel.commit(window, cx);
                }
            }))
            .child(Textarea::new(&self.message).aria_label("Commit message"))
            .child(
                div()
                    .id("commit")
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(6.))
                    .h(px(30.))
                    .rounded(px(5.))
                    .bg(rgb(theme.accent))
                    .text_color(rgb(theme.accent_contrast))
                    .font_weight(FontWeight::MEDIUM)
                    .map(|button| {
                        if ready {
                            button.cursor_pointer().on_click(
                                cx.listener(|panel, _, window, cx| panel.commit(window, cx)),
                            )
                        } else {
                            button.opacity(0.5)
                        }
                    })
                    .child(icon("check", 14., theme.accent_contrast))
                    .child("Commit"),
            )
    }

    /// The right side: the chosen file's header, the files of a commit, and the diff.
    fn editor(&self, theme: Theme, family: String, cx: &mut Context<Self>) -> Div {
        let count = self
            .rows
            .as_ref()
            .as_ref()
            .map_or(self.lines.len(), Vec::len);
        let files = self.opened.as_ref().filter(|o| !o.files.is_empty());
        let header = div()
            .flex_none()
            .min_h(px(34.))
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
                header
                    .child(icon(glyph, 14., color))
                    .child(div().min_w_0().truncate().child(path.clone()))
                    .child(div().flex_1())
                    .child(
                        div()
                            .flex_none()
                            .text_size(px(11.))
                            .text_color(rgb(theme.muted))
                            .child(if group == "staged" {
                                "Index"
                            } else {
                                "Working tree"
                            }),
                    )
            }
            Some(opened) => header.child(div().min_w_0().truncate().child(opened.title.clone())),
            None => header.child("Diff preview"),
        };
        let body = if count == 0 {
            let note = if self.loading {
                "Loading Git changes…"
            } else if self.opened.is_some() {
                "No text changes to display."
            } else {
                "Select a file to preview."
            };
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_color(rgb(theme.secondary))
                .child(note)
                .into_any_element()
        } else {
            let rows = self.rows.clone();
            let lines = self.lines.clone();
            uniform_list("git-diff", count, move |range: Range<usize>, _, _| {
                range
                    .map(|index| match rows.as_ref() {
                        Some(rows) => diff_line(&rows[index], theme),
                        // A plain file, numbered.
                        None => div()
                            .h(LINE)
                            .flex()
                            .whitespace_nowrap()
                            .child(number(Some(index as u32 + 1), theme))
                            .child(div().px(px(6.)).child(lines[index].clone())),
                    })
                    .collect::<Vec<_>>()
            })
            .flex_1()
            .min_h_0()
            .font_family(family)
            .into_any_element()
        };
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .child(header)
            .children(files.map(|opened| {
                div()
                    .id("git-files")
                    .flex_none()
                    .max_h(relative(0.3))
                    .overflow_y_scroll()
                    .border_b_1()
                    .border_color(rgb(theme.line))
                    .children(
                        opened
                            .files
                            .iter()
                            .enumerate()
                            .map(|(index, (status, path))| {
                                let (glyph, color) =
                                    file_icon(path.rsplit('/').next().unwrap_or(path), theme);
                                row(("git-file", index), theme)
                                    .px(px(12.))
                                    .child(icon(glyph, 14., color))
                                    .child(grow(path.clone()))
                                    .child(
                                        div()
                                            .text_size(px(11.))
                                            .text_color(rgb(theme.secondary))
                                            .child(badge(status)),
                                    )
                                    .on_click(cx.listener(move |panel, _, _, cx| {
                                        panel.open_file(index, cx)
                                    }))
                            }),
                    )
            }))
            .child(body)
    }
}

fn number(line: Option<u32>, theme: Theme) -> Div {
    div()
        .flex_none()
        .w(px(42.))
        .h_full()
        .px(px(6.))
        .flex()
        .justify_end()
        .text_size(px(11.))
        .text_color(rgb(theme.muted))
        .children(line.map(|line| line.to_string()))
}

fn diff_line(row: &diff_rows::Row, theme: Theme) -> Div {
    let (old, new) = match row {
        diff_rows::Row::Hunk(text) => {
            return div()
                .h(LINE)
                .w_full()
                .px(px(6.))
                .flex()
                .items_center()
                .whitespace_nowrap()
                .overflow_hidden()
                .bg(rgb(theme.accent_soft))
                .text_size(px(11.))
                .text_color(rgb(theme.secondary))
                .child(text.clone());
        }
        diff_rows::Row::Lines(old, new) => (old, new),
    };
    let side = |cell: &Option<diff_rows::Cell>, color: u32| {
        let changed = cell.as_ref().is_some_and(|cell| cell.changed);
        let text = cell.as_ref().map(|cell| {
            StyledText::new(cell.text.clone()).with_highlights(cell.words.iter().map(|range| {
                (
                    range.clone(),
                    HighlightStyle {
                        background_color: Some(alpha(color, 0x4d).into()),
                        ..Default::default()
                    },
                )
            }))
        });
        div()
            .flex_1()
            .w_0()
            .h_full()
            .flex()
            .overflow_hidden()
            .when(changed, |half| half.bg(alpha(color, 0x24)))
            .when(cell.is_none(), |half| half.bg(alpha(theme.line, 0x80)))
            .child(number(cell.as_ref().map(|cell| cell.line), theme))
            .child(div().px(px(6.)).whitespace_nowrap().children(text))
    };
    div()
        .h(LINE)
        .w_full()
        .flex()
        .child(
            side(old, theme.error)
                .border_r_1()
                .border_color(rgb(theme.line)),
        )
        .child(side(new, theme.success))
}

impl Render for GitPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Prefs::get(cx).theme;
        let family = Prefs::get(cx).settings.font_family.clone();
        let viewport = window.viewport_size();
        let rows = match self.tab {
            Tab::Changes => self.changes(theme, cx),
            Tab::History | Tab::Stashes => self.commits(theme, cx),
            Tab::Branches => self.branches(theme, cx),
            Tab::Pulls => self.pulls(theme, cx),
        };
        let status = self.error.clone().or_else(|| {
            if self.target.is_none() {
                Some("Waiting for the shell directory.".into())
            } else if self.busy {
                Some("Updating Git changes…".into())
            } else if self.loading && rows.is_empty() {
                Some("Loading…".into())
            } else if self.data.is_some() && rows.is_empty() {
                Some("No reported changes".into())
            } else {
                None
            }
        });
        let cwd = self
            .target
            .as_ref()
            .map(|(cwd, _)| short_path(cwd))
            .unwrap_or_default();
        let tabs = [
            (Tab::Changes, "Changes"),
            (Tab::History, "History"),
            (Tab::Branches, "Branches"),
            (Tab::Stashes, "Stashes"),
            (Tab::Pulls, "Pull Requests"),
        ];
        let header = div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(10.))
            .px(px(12.))
            .py(px(6.))
            .border_b_1()
            .border_color(rgb(theme.line))
            .child(
                div()
                    .text_size(px(14.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(theme.heading))
                    .child("Git"),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(11.))
                    .text_color(rgb(theme.secondary))
                    .child(format!("Local · {cwd}")),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .text_size(px(11.))
                    .text_color(rgb(theme.success))
                    .child(icon("git-branch", 12., theme.success))
                    .child(self.branch.clone()),
            )
            .child(
                icon_button("git-close", "x", "Close", theme)
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(Event::Close))),
            );
        let tab_bar = div()
            .flex_none()
            .flex()
            .gap(px(4.))
            .px(px(12.))
            .pt(px(4.))
            .border_b_1()
            .border_color(rgb(theme.line))
            .bg(rgb(theme.frame))
            .children(tabs.into_iter().enumerate().map(|(index, (tab, label))| {
                let chosen = self.tab == tab;
                div()
                    .id(("git-tab", index))
                    .px(px(10.))
                    .py(px(6.))
                    .rounded_t(px(7.))
                    .border_1()
                    .border_b_0()
                    .cursor_pointer()
                    .map(|item| {
                        if chosen {
                            item.border_color(rgb(theme.line))
                                .bg(rgb(theme.surface))
                                .text_color(rgb(theme.accent))
                        } else {
                            item.border_color(rgba(0))
                                .text_color(rgb(theme.muted))
                                .hover(move |item| item.bg(rgb(theme.raised)))
                        }
                    })
                    .child(label)
                    .on_click(cx.listener(move |panel, _, _, cx| panel.select_tab(tab, cx)))
            }));
        let tree = self.tree;
        let toggle = |id: &'static str, glyph, label, on: bool| {
            small_button(id, glyph, label, theme)
                .when(on, |button| button.bg(rgb(theme.accent_soft)))
        };
        let toolbar = div()
            .flex_none()
            .min_h(px(34.))
            .flex()
            .items_center()
            .gap(px(2.))
            .pl(px(12.))
            .pr(px(8.))
            .border_b_1()
            .border_color(rgb(theme.line))
            .when(self.tab == Tab::Changes, |toolbar| {
                toolbar
                    .child(
                        toggle("view-tree", "list-tree", "View as tree", tree).on_click(
                            cx.listener(|panel, _, _, cx| {
                                panel.tree = true;
                                cx.notify();
                            }),
                        ),
                    )
                    .child(toggle("view-list", "list", "View as list", !tree).on_click(
                        cx.listener(|panel, _, _, cx| {
                            panel.tree = false;
                            cx.notify();
                        }),
                    ))
            })
            .child(
                small_button("git-refresh", "refresh", "Refresh Git changes", theme)
                    .on_click(cx.listener(|panel, _, _, cx| panel.refresh(cx))),
            )
            .when(
                matches!(self.tab, Tab::History | Tab::Stashes | Tab::Branches),
                |toolbar| {
                    toolbar.child(
                        div()
                            .flex_1()
                            .ml(px(6.))
                            .child(Input::new(&self.search).aria_label("Search or name")),
                    )
                },
            );
        let sidebar = div()
            .flex_none()
            .w(SIDEBAR)
            .h_full()
            .flex()
            .flex_col()
            .bg(alpha(theme.secondary, 0x08))
            .border_r_1()
            .border_color(rgb(theme.line))
            .when(self.tab == Tab::Changes, |sidebar| {
                sidebar.child(self.commit_box(theme, cx))
            })
            .children(status.map(|status| {
                div()
                    .flex_none()
                    .p(px(12.))
                    .text_color(rgb(theme.secondary))
                    .child(status)
            }))
            .child(
                div()
                    .id("git-rows")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .children(rows),
            )
            .when(self.tab == Tab::History, |sidebar| {
                sidebar.child(
                    div()
                        .flex_none()
                        .p(px(8.))
                        .child(Textarea::new(&self.message).aria_label("New commit message")),
                )
            });
        let editor = self.editor(theme, family, cx);
        let dialog = div()
            .w((viewport.width * 0.9).min(viewport.width - px(24.)))
            .h(viewport.height * 0.8)
            .flex()
            .flex_col()
            .overflow_hidden()
            .rounded(px(10.))
            .border_1()
            .border_color(rgb(theme.control_border))
            .bg(rgb(theme.surface))
            .shadow_lg()
            .font_family(".SystemUIFont")
            .text_size(px(12.))
            .line_height(px(17.))
            .text_color(rgb(theme.text))
            .on_mouse_down_out(cx.listener(|_, _, _, cx| cx.emit(Event::Close)))
            .child(header)
            .child(tab_bar)
            .child(toolbar)
            .child(div().flex_1().min_h_0().flex().child(sidebar).child(editor));
        div()
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .justify_center()
            .items_center()
            .bg(rgba(0x0000_0044))
            .track_focus(&self.focus)
            .capture_action(cx.listener(|_, _: &Escape, _, cx| {
                cx.stop_propagation();
                cx.emit(Event::Close);
            }))
            .on_key_down(cx.listener(|_, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    cx.emit(Event::Close);
                }
            }))
            .child(dialog)
    }
}
