//! RaKit's Git dialog.

use super::{
    Ask, COMMIT_KEY_CONTEXT, CommitChanges, Event, GitPanel, Loaded, Menu, Source, Tab, diff_rows,
};
use crate::motion::Motion;
use crate::prefs::ui_text;
use crate::{
    explorer::view::{file_icon, guides},
    icons::{icon, icon_button, short_path},
    prefs::Prefs,
};
use gpui::{prelude::*, *};
use gpui_kit::component::{
    Sizable,
    input::{Escape, Input, Textarea},
    select::Select,
};
use rakit_core::i18n::t;
use rakit_core::theme::Theme;
use rakit_terminal::git::{self, Change, DiscardFile};
use std::ops::Range;

pub(super) const LINE: Pixels = px(18.);
const GROUPS: [(&str, &str); 3] = [
    ("staged", "Staged"),
    ("modified", "Unstaged"),
    ("conflicts", "Conflicts"),
];

fn pane_width(preferred: Option<Pixels>, available: Pixels, reserve: Pixels) -> Pixels {
    let usable = (available - px(5.)).max(px(0.));
    let min = px(160.).min(usable / 2.);
    preferred
        .unwrap_or(available * 0.28)
        .clamp(min, (usable - reserve).max(min))
}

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
        .text_size(ui_text(11.))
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
        let (folder, name) = path.rsplit_once('/').unwrap_or(("", &path));
        let (glyph, color) = file_icon(name, theme);
        let status = match file.group.as_str() {
            "conflicts" => theme.error,
            "staged" | "untracked" => theme.success,
            _ => theme.secondary,
        };
        let staged = group == "staged";
        let working = matches!(group.as_str(), "modified" | "untracked");
        let ready = self.target.cwd().is_some() && !self.busy;
        let open = (path.clone(), group.clone());
        let menu = open.clone();
        let order = order.clone();
        let stage = (path.clone(), group.clone());
        let discard = (path.clone(), group.clone());
        row(("change", index), theme)
            .group("change")
            .relative()
            .children(guides(depth, theme))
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
                    .child(div().min_w_0().truncate().child(name.to_owned()))
                    .when(!self.tree && !folder.is_empty(), |label| {
                        label.child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_size(ui_text(10.))
                                .text_color(rgb(theme.muted))
                                .child(folder.to_owned()),
                        )
                    }),
            )
            .child(
                div()
                    .text_size(ui_text(11.))
                    .text_color(rgb(status))
                    .child(badge(&file.status)),
            )
            .child(
                div()
                    .flex()
                    .invisible()
                    .group_hover("change", |actions| actions.visible())
                    .when(ready && working, |actions| {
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
                                    panel.discard(vec![DiscardFile { path, group }], window, cx);
                                },
                            )),
                        )
                    })
                    .when(ready && (staged || working), |actions| {
                        actions.child(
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
                        )
                    }),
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
                    .min_h(px(34.))
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .px(px(8.))
                    .border_y_1()
                    .border_color(rgb(theme.line))
                    .bg(rgb(theme.control))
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
                    .child(div().flex_1().child(label))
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
                            .text_size(ui_text(10.))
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
                    Entry::File(file, depth) => {
                        self.file_row(index, file, depth, &order, theme, cx)
                    }
                    Entry::Folder(path, depth) => {
                        let key = format!("{group}/{path}");
                        let closed = self.collapsed.contains(&key);
                        let name = path.rsplit('/').next().unwrap_or(&path).to_owned();
                        row(("folder", index), theme)
                            .relative()
                            .children(guides(depth, theme))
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
                            .child(icon(
                                if closed { "folder" } else { "folder-open" },
                                14.,
                                theme.muted,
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

    /// The commit box over the changes list.
    fn commit_box(&self, theme: Theme, cx: &mut Context<Self>) -> Div {
        let ready = !self.busy
            && !self.loading
            && git::commit::validate_message(&self.message.read(cx).value()).is_ok()
            && matches!(&self.data, Some(Loaded::Changes(changes))
                if changes.iter().any(|c| c.group == "staged")
                    && changes.iter().all(|c| c.group != "conflicts"));
        div()
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(8.))
            .p(px(10.))
            .key_context(COMMIT_KEY_CONTEXT)
            .on_action(cx.listener(move |panel, _: &CommitChanges, window, cx| {
                if ready && !panel.message.read(cx).is_composing() {
                    panel.commit(window, cx);
                }
            }))
            .child(
                Textarea::new(&self.message)
                    .disabled(self.busy)
                    .text_size(ui_text(12.))
                    .aria_label(t("Commit message")),
            )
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
                    .child(t("Commit")),
            )
    }

    /// The right side: the chosen file's header, the files of a commit, and the diff.
    fn editor(&self, theme: Theme, family: String, cx: &mut Context<Self>) -> Div {
        let count = self
            .rows
            .as_ref()
            .as_ref()
            .map_or(self.lines.len(), Vec::len);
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
                    .child(grow(path.clone()))
                    .child(
                        div()
                            .flex_none()
                            .text_size(ui_text(11.))
                            .text_color(rgb(theme.muted))
                            .child(if group == "staged" {
                                t("Index")
                            } else {
                                t("Working tree")
                            }),
                    )
            }
            _ => header.child(if self.marked.len() > 1 {
                t("Multiple files selected")
            } else {
                t("Diff preview")
            }),
        };
        let header = header.children(self.send_actions(theme, cx));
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
                .justify_center()
                .text_color(rgb(theme.secondary))
                .child(note)
                .into_any_element()
        } else {
            let rows = self.rows.clone();
            let lines = self.lines.clone();
            let widest = rows
                .is_none()
                .then(|| {
                    lines
                        .iter()
                        .enumerate()
                        .max_by_key(|(_, line)| line.len())
                        .map(|(index, _)| index)
                })
                .flatten();
            let places = self.hunk_places();
            let panel = cx.entity().downgrade();
            let list = uniform_list("git-diff", count, move |range: Range<usize>, _, _| {
                range
                    .map(|index| match rows.as_ref() {
                        Some(rows) => {
                            match (&rows[index], places.iter().find(|(row, ..)| *row == index)) {
                                (diff_rows::Row::Hunk(text), Some((_, place, commented))) => {
                                    super::send::hunk_row(
                                        index, text, place, *commented, &panel, theme,
                                    )
                                }
                                (row, _) => diff_line(row, theme),
                            }
                        }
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
            .font_family(family);
            match widest {
                Some(index) => list
                    .with_width_from_item(Some(index))
                    .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
                    .into_any_element(),
                None => list.into_any_element(),
            }
        };
        let side_labels = self.rows.is_some().then(|| {
            let label = |text| div().flex_1().w_0().px(px(12.)).py(px(4.)).child(text);
            div()
                .flex_none()
                .flex()
                .border_b_1()
                .border_color(rgb(theme.line))
                .text_size(ui_text(11.))
                .text_color(rgb(theme.secondary))
                .child(
                    label(t("Original"))
                        .border_r_1()
                        .border_color(rgb(theme.line)),
                )
                .child(label(t("Changed")))
        });
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .child(header)
            .children(side_labels)
            .child(body)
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
                .text_size(ui_text(11.))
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
        let cwd = self.target.cwd().unwrap_or_default();
        let location = if remote && cwd.is_empty() {
            "SSH".into()
        } else if remote {
            format!("SSH · {cwd}")
        } else {
            format!("Local · {}", short_path(cwd))
        };
        let width = (viewport.width * 0.9).min(viewport.width - px(24.));
        let left = (viewport.width - width) / 2. + px(1.);
        let branches = self.tab == Tab::Branches;
        let reserve = if branches {
            (width * 0.6).min(px(365.))
        } else {
            px(200.)
        };
        let sidebar_width = pane_width(self.widths[self.tab.index()], width, reserve);
        let history_available = width - sidebar_width - px(5.);
        let branch_width = pane_width(self.branch_commits_width, history_available, px(200.));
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
                    .text_color(rgb(theme.secondary))
                    .child(location),
            )
            .when(!remote || !self.branch.is_empty(), |header| {
                header.child(
                    div()
                        .max_w(width * 0.3)
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(px(5.))
                        .px(px(7.))
                        .py(px(3.))
                        .rounded(px(4.))
                        .bg(rgb(theme.accent))
                        .text_size(ui_text(10.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(theme.accent_contrast))
                        .child(icon("git-branch", 13., theme.accent_contrast))
                        .child(div().min_w_0().truncate().child(self.branch.clone())),
                )
            })
            .child(
                icon_button("git-close", "x", t("Close"), theme)
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(Event::Close))),
            );
        let tab_bar = div()
            .flex_none()
            .relative()
            .flex()
            .gap(px(4.))
            .px(px(12.))
            .pt(px(4.))
            .bg(rgb(theme.frame))
            .child(
                div()
                    .absolute()
                    .bottom_0()
                    .left_0()
                    .right_0()
                    .h(px(1.))
                    .bg(rgb(theme.line)),
            )
            .children(
                Tab::ALL
                    .into_iter()
                    .enumerate()
                    .map(|(index, (tab, label))| {
                        let chosen = self.tab == tab;
                        div()
                            .id(("git-tab", index))
                            .px(px(10.))
                            .py(px(6.))
                            .flex_none()
                            .rounded_t(px(7.))
                            .border_1()
                            .cursor_pointer()
                            .map(|item| {
                                if chosen {
                                    item.border_color(rgb(theme.line))
                                        .border_b_0()
                                        .bg(rgb(theme.surface))
                                        .text_color(rgb(theme.accent))
                                } else {
                                    item.border_color(rgba(0))
                                        .text_color(rgb(theme.muted))
                                        .hover(move |item| item.bg(rgb(theme.raised)))
                                }
                            })
                            .child(label)
                            .on_click(cx.listener(move |panel, _, window, cx| {
                                panel.focus.focus(window, cx);
                                panel.select_tab(tab, window, cx);
                            }))
                    }),
            );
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
        let search_focused = self.search.read(cx).focus_handle(cx).is_focused(window);
        let filter = match self.tab {
            Tab::History => Some((&self.search_field, t("History search field"), 92.)),
            Tab::Pulls => Some((&self.pull_filter, t("Pull request status"), 85.)),
            _ => None,
        };
        let toolbar = div()
            .flex_none()
            .min_h(px(if changes { 34. } else { 38. }))
            .flex()
            .items_center()
            .gap(px(if changes { 2. } else { 8. }))
            .px(px(12.))
            .when(!changes, |bar| bar.py(px(6.)))
            .border_b_1()
            .border_color(rgb(theme.line))
            .when(changes, |bar| {
                bar.child(
                    div()
                        .flex()
                        .gap(px(2.))
                        .mr(px(6.))
                        .child(
                            toggle("view-tree", "list-tree", t("View as tree"), tree).on_click(
                                cx.listener(|panel, _, _, cx| {
                                    panel.tree = true;
                                    cx.notify();
                                }),
                            ),
                        )
                        .child(
                            toggle("view-list", "list", t("View as list"), !tree).on_click(
                                cx.listener(|panel, _, _, cx| {
                                    panel.tree = false;
                                    cx.notify();
                                }),
                            ),
                        ),
                )
            })
            .when_some(filter, |bar, (state, label, width)| {
                bar.child(
                    div().flex_none().w(px(width)).h(px(26.)).child(
                        Select::new(state)
                            .accessibility_label(label)
                            .small()
                            .h(px(26.))
                            .rounded(px(4.))
                            .text_size(ui_text(12.))
                            .text_color(rgb(theme.text))
                            .bg(rgb(theme.control))
                            .border_color(rgb(theme.control_border))
                            .disabled(self.busy),
                    ),
                )
            })
            .when(!changes, |bar| {
                bar.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .h(px(26.))
                        .flex()
                        .items_center()
                        .rounded(px(4.))
                        .border_1()
                        .border_color(rgb(if search_focused {
                            theme.accent
                        } else {
                            theme.control_border
                        }))
                        .bg(rgb(theme.control))
                        .child(
                            Input::new(&self.search)
                                .appearance(false)
                                .small()
                                .h(px(24.))
                                .text_size(ui_text(12.))
                                .aria_label(search_label),
                        ),
                )
            })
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
            )
            .child(
                small_button("git-refresh", "refresh", t("Refresh"), theme)
                    .when(self.busy || self.loading, |button| button.opacity(0.5))
                    .on_click(cx.listener(|panel, _, _, cx| {
                        if !panel.busy && !panel.loading {
                            panel.refresh(cx);
                        }
                    })),
            );
        let (toolbar, branch_toolbar) = if branches {
            (None, Some(toolbar))
        } else {
            (Some(toolbar), None)
        };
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
        // Offered only for the refusal that stashing solves.
        let stash_offer = (self.stash_retry.is_some()
            && self.error.as_deref() == Some("Commit or stash changes before changing revisions."))
        .then(|| {
            let choice = |id: &'static str, label: &'static str, stash: &'static str| {
                div()
                    .id(id)
                    .px(px(8.))
                    .py(px(3.))
                    .rounded(px(5.))
                    .border_1()
                    .border_color(rgb(theme.control_border))
                    .cursor_pointer()
                    .hover(move |item| item.bg(rgb(theme.raised)))
                    .on_click(
                        cx.listener(move |panel, _, _, cx| panel.stash_and_continue(stash, cx)),
                    )
                    .child(t(label))
            };
            div()
                .flex_none()
                .flex()
                .gap(px(6.))
                .px(px(12.))
                .pb(px(7.))
                .child(choice(
                    "stash-apply-back",
                    "Stash, continue and reapply",
                    "apply",
                ))
                .child(choice(
                    "stash-keep",
                    "Stash, continue and keep in Stashes",
                    "keep",
                ))
        });
        let sidebar = div()
            .flex_none()
            .w(sidebar_width)
            .h_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(alpha(theme.secondary, 0x08))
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
                        list.child(self.commit_box(theme, cx))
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
        let divider = |branch: bool, edge: Pixels, cx: &mut Context<Self>| {
            div()
                .id(if branch {
                    "git-branch-resize"
                } else {
                    "git-resize"
                })
                .flex_none()
                .w(px(5.))
                .h_full()
                .border_l_1()
                .border_color(rgb(theme.line))
                .cursor_col_resize()
                .hover(move |line| line.bg(rgb(theme.accent_soft)))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |panel, event: &MouseDownEvent, _, cx| {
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
        let right = if self.tab == Tab::Changes {
            self.editor(theme, family, cx).into_any_element()
        } else {
            self.detail(theme, family, cx)
        };
        let prompt = self.ask.as_ref().map(|(ask, title)| {
            let multiline = matches!(ask, Ask::Rewrite("squash", _));
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap(px(8.))
                .px(px(12.))
                .py(px(8.))
                .border_t_1()
                .border_color(rgb(theme.line))
                .bg(rgb(theme.panel))
                .child(*title)
                .child(div().flex_1().child(if multiline {
                    Textarea::new(&self.rewrite_message)
                        .aria_label(*title)
                        .into_any_element()
                } else {
                    Input::new(&self.answer)
                        .aria_label(*title)
                        .into_any_element()
                }))
                .child(
                    link("ask-ok", if multiline { "Continue" } else { "OK ↵" }, theme)
                        .on_click(cx.listener(|panel, _, window, cx| panel.answer(window, cx))),
                )
                .child(link("ask-cancel", t("Cancel"), theme).on_click(cx.listener(
                    |panel, _, window, cx| {
                        if let Some((ask, _)) = panel.ask.take() {
                            panel.focus_after_ask(&ask, window, cx);
                            cx.notify();
                        }
                    },
                )))
        });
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
                .child(sidebar)
                .child(divider(false, left + sidebar_width, cx))
                .children(commits)
                .children(branch_divider)
                .child(right)
        };
        let dialog = div()
            .w(width)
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
            .text_size(ui_text(12.))
            .line_height(ui_text(17.))
            .text_color(rgb(theme.text))
            .on_mouse_down_out(cx.listener(|panel, _, window, cx| panel.escape(window, cx)))
            .child(header)
            .child(tab_bar)
            .children(toolbar)
            .children(status)
            .children(stash_offer)
            .child(content)
            .children(prompt);
        div()
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .justify_center()
            .items_center()
            .bg(rgba(0x0000_0044))
            .track_focus(&self.focus)
            .on_mouse_move(cx.listener(move |panel, event: &MouseMoveEvent, _, cx| {
                if let Some((branch, offset, _)) = panel.resizing {
                    let size = event.position.x - left - offset;
                    if branch {
                        panel.branch_commits_width = Some(pane_width(
                            Some(size - sidebar_width - px(5.)),
                            history_available,
                            px(200.),
                        ));
                    } else {
                        panel.widths[panel.tab.index()] =
                            Some(pane_width(Some(size), width, reserve));
                    }
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|panel, _, _, cx| {
                    if panel.resizing.take().is_some() {
                        cx.notify();
                    }
                }),
            )
            .capture_action(cx.listener(|panel, _: &Escape, window, cx| {
                cx.stop_propagation();
                panel.escape(window, cx);
            }))
            .on_key_down(cx.listener(|panel, event: &KeyDownEvent, window, cx| {
                let key = &event.keystroke;
                if key.key == "escape" {
                    cx.stop_propagation();
                    panel.escape(window, cx);
                } else if !panel.focus.is_focused(window) {
                    panel.list_key(event, window, cx);
                } else if !key.modifiers.modified() {
                    let total = Tab::ALL.len();
                    let index = panel.tab.index();
                    let next = match key.key.as_str() {
                        "left" => (index + total - 1) % total,
                        "right" => (index + 1) % total,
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
            .child(dialog.dialog_in("git-window"))
            .children(self.context_menu(theme, cx))
    }
}

#[cfg(test)]
mod tests {
    use super::{pane_width, px};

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
