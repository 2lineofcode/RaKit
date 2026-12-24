//! The History, Branches, Stashes and Pull Requests tabs.

use super::{Ask, GitPanel, Loaded, Menu, Picked, Source, Tab, date, diff_rows, graph, view};
use crate::{
    explorer::view::file_icon,
    icons::{icon, icon_button},
};
use gpui::{prelude::*, *};
use rakit_core::theme::Theme;
use rakit_terminal::git::{branches::Branch, history};

const ROW: f32 = 44.;
const LANE: f32 = 12.;
/// The six graph colors of RaKit's history.
const LANES: [u32; 6] = [0x5c92d9, 0x62a971, 0xc29735, 0xa578d7, 0xd46c9a, 0x29a2ad];

fn empty(text: &str, theme: Theme) -> AnyElement {
    div()
        .flex_none()
        .p(px(12.))
        .text_color(rgb(theme.secondary))
        .child(text.to_owned())
        .into_any_element()
}

fn label(text: String, theme: Theme) -> Div {
    div()
        .flex_none()
        .px(px(12.))
        .py(px(6.))
        .text_size(px(11.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(theme.secondary))
        .child(text)
}

fn pill(text: String, theme: Theme) -> Div {
    div()
        .flex_none()
        .px(px(5.))
        .rounded(px(3.))
        .border_1()
        .border_color(rgb(theme.control_border))
        .text_size(px(10.))
        .text_color(rgb(theme.accent))
        .child(text)
}

fn ref_badge(text: &str, kind: &str, theme: Theme) -> Div {
    let (background, foreground) = match kind {
        "tag" => (0xffd34d, 0x302500),
        "remote" => (theme.secondary, theme.surface),
        _ => (theme.accent, theme.accent_contrast),
    };
    div()
        .min_w_0()
        .px(px(5.))
        .rounded(px(4.))
        .bg(rgb(background))
        .text_color(rgb(foreground))
        .text_size(px(10.))
        .line_height(px(14.))
        .font_weight(FontWeight::MEDIUM)
        .truncate()
        .child(text.to_owned())
}

/// One row of the graph: passing lanes, the commit's dot and its parents.
fn lanes(row: graph::Row, width: f32, theme: Theme) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let at =
                |lane: usize, y: f32| bounds.origin + point(px(lane as f32 * LANE + LANE), px(y));
            let middle = ROW / 2.;
            let mut line = |from: Point<Pixels>, to: Point<Pixels>, color: usize| {
                let mut path = PathBuilder::stroke(px(1.5));
                path.move_to(from);
                path.line_to(to);
                if let Ok(path) = path.build() {
                    window.paint_path(path, rgb(LANES[color % 6]));
                }
            };
            for edge in &row.edges {
                let from = if edge.parent { middle } else { 0. };
                line(at(edge.from, from), at(edge.to, ROW), edge.color);
            }
            if row.incoming {
                line(at(row.lane, 0.), at(row.lane, middle), row.color);
            }
            let dot = Bounds::new(
                at(row.lane, middle) - point(px(4.), px(4.)),
                size(px(8.), px(8.)),
            );
            window.paint_quad(quad(
                dot,
                px(4.),
                rgb(theme.surface),
                px(1.8),
                rgb(LANES[row.color % 6]),
                BorderStyle::Solid,
            ));
        },
    )
    .flex_none()
    .w(px(width))
    .h(px(ROW))
}

impl GitPanel {
    /// Commits or stashes, grouped by month, with the graph when nothing filters them.
    pub(super) fn commit_rows(
        &self,
        page: &history::Page,
        stash: bool,
        graphed: bool,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut graph = if graphed {
            graph::rows(
                &page
                    .commits
                    .iter()
                    .map(|commit| (commit.hash.as_str(), commit.parents.as_slice()))
                    .collect::<Vec<_>>(),
            )
        } else {
            Vec::new()
        }
        .into_iter();
        let widest = if graphed { page.commits.len() } else { 0 };
        let mut lanes_width: f32 = 0.;
        let graph_rows: Vec<_> = graph.by_ref().take(widest).collect();
        for row in &graph_rows {
            lanes_width = lanes_width.max((row.width as f32 * LANE + LANE).min(120.));
        }
        let mut graph_rows = graph_rows.into_iter();
        let mut rows = Vec::new();
        let mut month = String::new();
        for (index, commit) in page.commits.iter().enumerate() {
            let heading = date::heading(commit.timestamp);
            let starts_month = heading != month;
            if starts_month {
                month = heading.clone();
                rows.push(
                    label(heading, theme)
                        .h(px(24.))
                        .py(px(4.))
                        .text_size(px(10.))
                        .text_color(rgb(theme.muted))
                        .font_weight(FontWeight::MEDIUM)
                        .when(graphed, |label| label.pl(px(lanes_width + 8.)))
                        .into_any_element(),
                );
            }
            let picked = Picked {
                hash: commit.hash.clone(),
                subject: commit.subject.clone(),
                author: commit.author.clone(),
                timestamp: commit.timestamp,
                refs: commit.refs.iter().map(|r| r.name.clone()).collect(),
                stash,
            };
            let selected = self
                .picked
                .as_ref()
                .is_some_and(|chosen| chosen.hash == commit.hash);
            // "On main: message" names the branch a stash came from.
            let base = stash
                .then(|| {
                    let rest = commit
                        .subject
                        .strip_prefix("WIP on ")
                        .or_else(|| commit.subject.strip_prefix("On "))?;
                    rest.split_once(':')
                })
                .flatten();
            let author = if base.is_some() {
                "Based on".to_owned()
            } else {
                commit.author.clone()
            };
            let subject = base.map_or(commit.subject.as_str(), |(_, rest)| rest.trim_start());
            let subject = if subject.is_empty() {
                "No commit message".to_owned()
            } else {
                subject.to_owned()
            };
            let menu = picked.clone();
            rows.push(
                div()
                    .id(("commit", index))
                    .flex_none()
                    .h(px(ROW))
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .pr(px(10.))
                    .cursor_pointer()
                    .map(|row| {
                        if selected {
                            row.bg(rgb(theme.accent_soft))
                        } else {
                            row.hover(move |row| row.bg(rgb(theme.control)))
                        }
                    })
                    .map(|row| match graph_rows.next() {
                        Some(graph) => row.child(lanes(graph, lanes_width, theme)),
                        None => row.pl(px(12.)),
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .flex()
                            .flex_col()
                            .justify_center()
                            .gap(px(2.))
                            .when(!starts_month, |entry| {
                                entry.border_t_1().border_color(rgb(theme.line))
                            })
                            .child(
                                div()
                                    .truncate()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(subject),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_size(px(11.))
                                    .text_color(rgb(theme.secondary))
                                    .child(div().min_w_0().truncate().child(author))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .flex()
                                            .items_center()
                                            .gap(px(4.))
                                            .overflow_hidden()
                                            .children(base.map(|(branch, _)| {
                                                ref_badge(branch, "branch", theme)
                                            }))
                                            .children(commit.refs.iter().take(2).map(|reference| {
                                                ref_badge(&reference.name, &reference.kind, theme)
                                            }))
                                            .when(commit.refs.len() > 2, |refs| {
                                                refs.child(
                                                    div().flex_none().child(format!(
                                                        "+{}",
                                                        commit.refs.len() - 2
                                                    )),
                                                )
                                            }),
                                    )
                                    .child(div().flex_none().child(date::short(commit.timestamp))),
                            ),
                    )
                    .on_click(
                        cx.listener(move |panel, _, _, cx| panel.pick_commit(picked.clone(), cx)),
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |panel, event: &MouseDownEvent, _, cx| {
                            panel.pick_commit(menu.clone(), cx);
                            panel.menu = Some(Menu::Commit(event.position, menu.clone()));
                            cx.notify();
                        }),
                    )
                    .into_any_element(),
            );
        }
        if rows.is_empty() {
            rows.push(empty(
                if stash {
                    "No stashes yet."
                } else {
                    "No commits yet."
                },
                theme,
            ));
        }
        rows
    }

    pub(super) fn branch_rows(&self, theme: Theme, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(Loaded::Branches(branches)) = &self.data else {
            return Vec::new();
        };
        let query = self.typed(cx).to_lowercase();
        let mut shown: Vec<&Branch> = branches
            .iter()
            .filter(|branch| branch.name.to_lowercase().contains(&query))
            .collect();
        shown.sort_by_key(|branch| branch.remote);
        let mut rows = Vec::new();
        let mut remote = None;
        for (index, branch) in shown.into_iter().enumerate() {
            if remote != Some(branch.remote) {
                remote = Some(branch.remote);
                let title = if branch.remote {
                    "Remotes"
                } else {
                    "Local branches"
                };
                rows.push(label(title.to_owned(), theme).into_any_element());
            }
            let selected = self
                .tip
                .as_ref()
                .is_some_and(|tip| tip.reference == branch.reference);
            let (open, menu) = (branch.clone(), branch.clone());
            rows.push(
                div()
                    .id(("branch", index))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .px(px(12.))
                    .py(px(5.))
                    .min_h(px(32.))
                    .cursor_pointer()
                    .map(|row| {
                        if selected {
                            row.bg(rgb(theme.accent_soft))
                        } else {
                            row.hover(move |row| row.bg(rgb(theme.control)))
                        }
                    })
                    .child(icon("git-branch", 14., theme.secondary))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(branch.name.clone()),
                    )
                    .when(branch.current, |row| {
                        row.child(ref_badge("HEAD", "head", theme).flex_none())
                    })
                    .on_click(
                        cx.listener(move |panel, _, _, cx| panel.open_branch(open.clone(), cx)),
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |panel, event: &MouseDownEvent, _, cx| {
                            panel.menu = Some(Menu::Branch(event.position, menu.clone()));
                            cx.notify();
                        }),
                    )
                    .into_any_element(),
            );
        }
        if rows.is_empty() {
            rows.push(empty("No matching branches", theme));
        }
        rows
    }

    pub(super) fn pull_rows(&self, theme: Theme, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(Loaded::Pulls(_, pulls)) = &self.data else {
            return Vec::new();
        };
        let query = self.typed(cx).to_lowercase();
        pulls
            .iter()
            .filter(|pull| {
                format!("#{} {}", pull.number, pull.title)
                    .to_lowercase()
                    .contains(&query)
            })
            .enumerate()
            .map(|(index, pull)| {
                let number = pull.number;
                let author = pull
                    .author
                    .as_ref()
                    .map_or("—", |author| author.login.as_str());
                let state = if pull.is_draft {
                    "Draft"
                } else {
                    match pull.state.as_str() {
                        "OPEN" => "Open",
                        "MERGED" => "Merged",
                        _ => "Closed",
                    }
                };
                let selected = self
                    .opened
                    .as_ref()
                    .is_some_and(|o| o.source == Source::Pull(number));
                div()
                    .id(("pull", index))
                    .flex_none()
                    .h(px(ROW))
                    .flex()
                    .flex_col()
                    .justify_center()
                    .gap(px(2.))
                    .px(px(12.))
                    .cursor_pointer()
                    .map(|row| {
                        if selected {
                            row.bg(rgb(theme.accent_soft))
                        } else {
                            row.hover(move |row| row.bg(rgb(theme.control)))
                        }
                    })
                    .child(
                        div()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(format!("#{number} {}", pull.title)),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(px(11.))
                            .text_color(rgb(theme.secondary))
                            .child(format!("{author} · {state}")),
                    )
                    .on_click(cx.listener(move |panel, _, _, cx| panel.open_pull(number, cx)))
                    .into_any_element()
            })
            .collect()
    }

    /// The chosen file's diff in one column.
    fn inline_diff(&self, theme: Theme, family: String) -> AnyElement {
        let lines: Vec<(Option<u32>, Option<u32>, String, u8)> = match self.rows.as_ref() {
            Some(rows) => unified(rows),
            None => self
                .lines
                .iter()
                .map(|line| (None, None, line.to_string(), 0))
                .collect(),
        };
        let count = lines.len();
        uniform_list("git-inline-diff", count, move |range, _, _| {
            range
                .map(|index| {
                    let (old, new, text, kind) = &lines[index];
                    let tint = match kind {
                        1 => rgba((theme.error << 8) | 0x24),
                        2 => rgba((theme.success << 8) | 0x24),
                        3 => rgb(theme.accent_soft),
                        _ => rgba(0),
                    };
                    div()
                        .h(view::LINE)
                        .w_full()
                        .flex()
                        .whitespace_nowrap()
                        .overflow_hidden()
                        .bg(tint)
                        .child(view::number(*old, theme))
                        .child(view::number(*new, theme))
                        .child(div().px(px(6.)).child(text.clone()))
                })
                .collect::<Vec<_>>()
        })
        .h(view::LINE * count.min(18) as f32)
        .flex_none()
        .font_family(family)
        .into_any_element()
    }

    /// Changed files; the chosen one shows its diff right under its name.
    fn detail_files(&self, theme: Theme, family: &str, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(opened) = &self.opened else {
            return Vec::new();
        };
        let mut rows = Vec::new();
        for (index, (status, path)) in opened.files.iter().enumerate() {
            let (glyph, color) = file_icon(path.rsplit('/').next().unwrap_or(path), theme);
            let shown = self.file == Some(index);
            rows.push(
                div()
                    .id(("git-file", index))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .px(px(12.))
                    .py(px(5.))
                    .cursor_pointer()
                    .map(|row| {
                        if shown {
                            row.bg(rgb(theme.accent_soft))
                        } else {
                            row.hover(move |row| row.bg(rgb(theme.control)))
                        }
                    })
                    .child(icon(glyph, 14., color))
                    .child(div().flex_1().min_w_0().truncate().child(path.clone()))
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(rgb(theme.secondary))
                            .child(view::badge(status)),
                    )
                    .on_click(cx.listener(move |panel, _, _, cx| {
                        if panel.file == Some(index) {
                            panel.file = None;
                            cx.notify();
                        } else {
                            panel.open_file(index, cx);
                        }
                    }))
                    .into_any_element(),
            );
            if shown {
                rows.push(if !self.lines.is_empty() {
                    self.inline_diff(theme, family.to_owned())
                } else if self.loading {
                    empty("Loading Git diff…", theme)
                } else {
                    empty("No text changes to display.", theme)
                });
            }
        }
        rows
    }

    /// The right side of every tab but Changes.
    pub(super) fn detail(
        &self,
        theme: Theme,
        family: String,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let placeholder = |text: &str| {
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_color(rgb(theme.secondary))
                .child(text.to_owned())
                .into_any_element()
        };
        let body = |children: Vec<AnyElement>| {
            div()
                .id("git-detail")
                .flex_1()
                .min_w_0()
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .children(children)
                .into_any_element()
        };
        let heading = || {
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap(px(8.))
                .px(px(8.))
                .py(px(3.))
                .border_b_1()
                .border_color(rgb(theme.line))
                .text_size(px(11.))
        };
        let message = |text: String| {
            div()
                .flex_none()
                .mx(px(12.))
                .my(px(8.))
                .px(px(12.))
                .py(px(6.))
                .rounded(px(6.))
                .bg(rgb(theme.panel))
                .child(text)
        };
        if self.tab == Tab::Pulls {
            let Some(pull) = &self.pull else {
                return placeholder(if self.loading && self.data.is_some() {
                    "Loading pull request…"
                } else {
                    "Select a pull request to view its changes."
                });
            };
            let state = if pull.is_draft {
                "Draft"
            } else {
                match pull.state.as_str() {
                    "OPEN" => "Open",
                    "MERGED" => "Merged",
                    _ => "Closed",
                }
            };
            let mut children = vec![
                heading()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(format!("#{} {}", pull.number, pull.title)),
                    )
                    .child(pill(state.to_owned(), theme))
                    .into_any_element(),
                label(
                    format!("{} → {}", pull.head_ref_name, pull.base_ref_name),
                    theme,
                )
                .into_any_element(),
            ];
            if !pull.body.trim().is_empty() {
                children.push(message(pull.body.trim_end().to_owned()).into_any_element());
            }
            children.extend(self.detail_files(theme, &family, cx));
            return body(children);
        }
        let Some(commit) = &self.picked else {
            return placeholder(match self.tab {
                Tab::Stashes => "Select a stash to view its changes.",
                Tab::Branches if self.tip.is_none() => "Select a branch to view its history.",
                _ => "Select a commit to view its changes.",
            });
        };
        let short: String = commit.hash.chars().take(8).collect();
        let hash = commit.hash.clone();
        let meta = |name: &str, value: String| {
            div()
                .flex()
                .gap(px(8.))
                .child(
                    div()
                        .w(px(80.))
                        .flex_none()
                        .text_color(rgb(theme.muted))
                        .child(name.to_owned()),
                )
                .child(div().min_w_0().truncate().child(value))
        };
        let initial = commit
            .author
            .trim()
            .chars()
            .next()
            .map_or_else(|| "?".to_owned(), |c| c.to_uppercase().collect());
        let mut children = vec![
            heading()
                .child(div().font_family(family.clone()).child(short))
                .child(
                    icon_button("copy-hash", "copy", "Copy commit hash", theme)
                        .size(px(22.))
                        .on_click(move |_, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(hash.clone()))
                        }),
                )
                .into_any_element(),
            div()
                .flex_none()
                .flex()
                .gap(px(10.))
                .px(px(12.))
                .py(px(8.))
                .text_size(px(11.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(3.))
                        .child(meta("Author", commit.author.clone()))
                        .child(meta("Author date", date::long(commit.timestamp)))
                        .when(!commit.refs.is_empty(), |list| {
                            list.child(meta("Refs", commit.refs.join(", ")))
                        }),
                )
                .child(
                    div()
                        .flex_none()
                        .size(px(32.))
                        .rounded_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(rgb(theme.accent_soft))
                        .text_color(rgb(theme.accent))
                        .text_size(px(14.))
                        .child(initial),
                )
                .into_any_element(),
        ];
        if !self.message_text.is_empty() {
            children.push(message(self.message_text.clone()).into_any_element());
        }
        if let Some(opened) = &self.opened {
            children.push(
                label(format!("{} Changed files", opened.files.len()), theme)
                    .border_t_1()
                    .border_color(rgb(theme.line))
                    .into_any_element(),
            );
        } else if self.loading {
            children.push(empty("Loading commit details…", theme));
        }
        children.extend(self.detail_files(theme, &family, cx));
        body(children)
    }

    /// The right-click menu of files, commits and branches.
    pub(super) fn context_menu(&self, theme: Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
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
                            "Unstage changes"
                        } else {
                            "Stage changes"
                        },
                        true,
                        false,
                        Box::new(move |panel, _, cx| panel.update_marked(action, cx)),
                    );
                }
                if working {
                    item(
                        "Stash changes…",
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
                        "Discard changes",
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
                        "Copy file path"
                    } else {
                        "Copy file paths"
                    },
                    true,
                    staged || working,
                    copy(paths.join("\n")),
                );
                *position
            }
            Menu::Commit(position, commit) => {
                let hash = commit.hash.clone();
                item("Copy commit hash", true, false, copy(hash.clone()));
                item(
                    "Copy commit info",
                    true,
                    false,
                    copy(format!(
                        "{}\n{} · {}\n{}",
                        commit.hash,
                        commit.author,
                        date::long(commit.timestamp),
                        commit.subject
                    )),
                );
                let act = |title: &'static str, action: &'static str, mode: &'static str| -> Run {
                    let hash = hash.clone();
                    Box::new(move |panel, window, cx| {
                        let hash = hash.clone();
                        panel.confirm(
                            title,
                            "This changes repository state.",
                            window,
                            cx,
                            move |panel, cx| {
                                panel.commit_action(action, hash, mode, String::new(), cx)
                            },
                        );
                    })
                };
                let ask = |title: &'static str, action: &'static str, value: String| -> Run {
                    let hash = hash.clone();
                    Box::new(move |panel, window, cx| {
                        panel.prompt_for(
                            Ask::Commit(action, hash.clone()),
                            title,
                            &value,
                            window,
                            cx,
                        )
                    })
                };
                if commit.stash {
                    item(
                        "Apply Stash",
                        true,
                        true,
                        act("Apply stash?", "stash-apply", ""),
                    );
                    item(
                        "Delete Stash",
                        true,
                        false,
                        act("Delete stash?", "stash-delete", ""),
                    );
                } else {
                    item(
                        "Check Out Revision…",
                        true,
                        true,
                        act("Check out revision?", "checkout", ""),
                    );
                    item(
                        "Reset HEAD (Soft)…",
                        true,
                        true,
                        act("Soft reset?", "reset", "soft"),
                    );
                    item(
                        "Reset HEAD (Mixed)…",
                        true,
                        false,
                        act("Mixed reset?", "reset", "mixed"),
                    );
                    item(
                        "Reset HEAD (Hard)…",
                        true,
                        false,
                        act("Hard reset?", "reset", "hard"),
                    );
                    item(
                        "Revert Revision…",
                        true,
                        false,
                        act("Revert revision?", "revert", ""),
                    );
                    item(
                        "Edit Commit Message…",
                        true,
                        true,
                        ask("New commit message", "reword", self.message_text.clone()),
                    );
                    item(
                        "Delete Revision…",
                        true,
                        false,
                        act("Delete revision?", "delete", ""),
                    );
                    item(
                        "Create New Branch…",
                        true,
                        true,
                        ask("New branch name", "branch", String::new()),
                    );
                    item(
                        "Create New Tag…",
                        true,
                        false,
                        ask("New tag name", "tag", String::new()),
                    );
                    let patch = hash.clone();
                    item(
                        "Copy Patch",
                        true,
                        true,
                        Box::new(move |panel, _, cx| {
                            panel.commit_action("patch", patch.clone(), "", String::new(), cx)
                        }),
                    );
                }
                *position
            }
            Menu::Branch(position, branch) => {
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
                        "Rename…",
                        true,
                        true,
                        ask("New branch name", "rename", branch.name.clone()),
                    );
                } else if !branch.remote {
                    item("Check Out", true, false, run("checkout"));
                }
                item(
                    "New Branch from Here…",
                    true,
                    false,
                    ask("New branch name", "create", String::new()),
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
                        "Delete…",
                        true,
                        false,
                        confirmed("Delete branch?", "delete"),
                    );
                }
                item("Copy Branch Name", true, true, copy(branch.name.clone()));
                *position
            }
        };
        let rows = items
            .into_iter()
            .enumerate()
            .map(|(index, (label, enabled, separated, run))| {
                div()
                    .flex()
                    .flex_col()
                    .when(separated, |group| {
                        group.child(div().h(px(1.)).mx(px(3.)).my(px(4.)).bg(rgb(theme.line)))
                    })
                    .child(
                        div()
                            .id(("git-menu", index))
                            .px(px(8.))
                            .py(px(5.))
                            .rounded(px(4.))
                            .when(!enabled, |row| row.opacity(0.4))
                            .when(enabled, |row| {
                                row.cursor_pointer()
                                    .hover(move |row| row.bg(rgb(theme.accent_soft)))
                                    .on_click(cx.listener(move |panel, _, window, cx| {
                                        cx.stop_propagation();
                                        panel.menu = None;
                                        run(panel, window, cx);
                                        cx.notify();
                                    }))
                            })
                            .child(label),
                    )
            })
            .collect::<Vec<_>>();
        let menu = div()
            .occlude()
            .flex()
            .flex_col()
            .min_w(px(190.))
            .p(px(5.))
            .rounded(px(7.))
            .border_1()
            .border_color(rgb(theme.control_border))
            .bg(rgb(theme.panel))
            .shadow_lg()
            .text_size(px(12.))
            .line_height(px(17.))
            .text_color(rgb(theme.text))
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
                    .child(menu),
            )
            .with_priority(2)
            .into_any_element(),
        )
    }
}

/// `(old number, new number, text, kind)`: 1 removed, 2 added, 3 hunk heading.
fn unified(rows: &[diff_rows::Row]) -> Vec<(Option<u32>, Option<u32>, String, u8)> {
    let mut lines = Vec::new();
    let mut added = Vec::new();
    for row in rows {
        match row {
            diff_rows::Row::Hunk(text) => {
                lines.append(&mut added);
                lines.push((None, None, text.clone(), 3));
            }
            diff_rows::Row::Lines(Some(old), Some(new)) if !old.changed => {
                lines.append(&mut added);
                lines.push((Some(old.line), Some(new.line), new.text.clone(), 0));
            }
            diff_rows::Row::Lines(old, new) => {
                if let Some(old) = old {
                    lines.push((Some(old.line), None, old.text.clone(), 1));
                }
                if let Some(new) = new {
                    added.push((None, Some(new.line), new.text.clone(), 2));
                }
            }
        }
    }
    lines.append(&mut added);
    lines
}
