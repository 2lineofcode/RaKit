//! The History, Branches, Stashes and Pull Requests tabs.

use super::selection::Row;
use super::{Ask, GitPanel, Loaded, Menu, Picked, Source, Tab, date, diff_rows, graph, view};
use crate::motion::{self, Motion};
use crate::prefs::ui_text;
use crate::ui;
use crate::{explorer::view::file_icon, icons::icon};
use gpui::{prelude::*, *};
use rakit_core::i18n::t;
use rakit_core::theme::Theme;
use rakit_terminal::git::history;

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
        .text_size(ui_text(11.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(theme.secondary))
        .child(text)
}

fn pill(text: String, theme: Theme) -> Div {
    div()
        .flex_none()
        .px(px(7.))
        .rounded_full()
        .bg(rgb(theme.accent_soft))
        .text_size(ui_text(10.))
        .line_height(ui_text(16.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(theme.accent))
        .child(text)
}

fn ref_badge(text: &str, kind: &str, theme: Theme) -> Div {
    let (background, foreground, border) = match kind {
        "remote" | "tag" => (theme.control, theme.secondary, theme.control_border),
        _ => (theme.accent_soft, theme.accent, theme.accent_soft),
    };
    div()
        .min_w_0()
        .px(px(6.))
        .rounded_full()
        .border_1()
        .border_color(rgb(border))
        .bg(rgb(background))
        .text_color(rgb(foreground))
        .text_size(ui_text(10.))
        .line_height(ui_text(14.))
        .font_weight(FontWeight::MEDIUM)
        .truncate()
        .child(text.to_owned())
}

/// `feat(git): subject` as its type and the rest.
fn conventional(subject: &str) -> Option<(&str, &str)> {
    const TYPES: [&str; 11] = [
        "feat", "fix", "chore", "docs", "refactor", "test", "perf", "build", "ci", "style",
        "revert",
    ];
    let (head, rest) = subject.split_once(": ")?;
    let name = head.trim_end_matches('!');
    let name = match name.split_once('(') {
        Some((name, scope)) if scope.ends_with(')') => name,
        Some(_) => return None,
        None => name,
    };
    let rest = rest.trim_start();
    (TYPES.contains(&name) && !rest.is_empty()).then_some((head, rest))
}

fn kind_chip(kind: String, theme: Theme) -> Div {
    let color = match kind.split(['(', '!']).next() {
        Some("feat") => theme.success,
        Some("fix" | "revert") => theme.warning,
        Some("refactor" | "perf") => theme.accent,
        _ => theme.secondary,
    };
    // The type stays whole; a long ref beside it gives way instead.
    div()
        .flex_none()
        .px(px(5.))
        .rounded(px(4.))
        .bg(rgba((color << 8) | 0x22))
        .text_color(rgb(color))
        .text_size(ui_text(10.))
        .line_height(ui_text(14.))
        .font_weight(FontWeight::MEDIUM)
        .child(kind)
}

/// The first letter of the author in a tinted circle.
fn avatar(author: &str) -> Div {
    let initial: String = author
        .trim()
        .chars()
        .next()
        .map_or_else(|| "?".to_owned(), |c| c.to_uppercase().collect());
    let color = LANES[author.bytes().map(usize::from).sum::<usize>() % LANES.len()];
    div()
        .flex_none()
        .size(px(32.))
        .rounded_full()
        .flex()
        .items_center()
        .justify_center()
        .bg(rgba((color << 8) | 0x33))
        .text_color(rgb(color))
        .text_size(ui_text(14.))
        .font_weight(FontWeight::SEMIBOLD)
        .child(initial)
}

/// The lanes passing a month heading, so the graph has no gaps.
fn passing(row: &graph::Row, width: f32) -> impl IntoElement {
    let mut through: Vec<(usize, usize)> = row
        .edges
        .iter()
        .filter(|edge| !edge.parent)
        .map(|edge| (edge.from, edge.color))
        .collect();
    if row.incoming {
        through.push((row.lane, row.color));
    }
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            for &(lane, color) in &through {
                let x = px(lane as f32 * LANE + LANE);
                let mut path = PathBuilder::stroke(px(1.5));
                path.move_to(bounds.origin + point(x, px(0.)));
                path.line_to(bounds.origin + point(x, bounds.size.height));
                if let Ok(path) = path.build() {
                    window.paint_path(path, rgb(LANES[color % 6]));
                }
            }
        },
    )
    .flex_none()
    .w(px(width))
    .h_full()
}

/// One row of the graph: passing lanes, the commit's dot and its parents.
fn lanes(row: graph::Row, width: f32, selected: bool, theme: Theme) -> impl IntoElement {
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
                rgb(if selected {
                    LANES[row.color % 6]
                } else {
                    theme.surface
                }),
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
        let mut graph_rows = graph_rows.into_iter().peekable();
        let mut rows = Vec::new();
        let mut month = String::new();
        for (index, commit) in page.commits.iter().enumerate() {
            let heading = date::heading(commit.timestamp);
            let starts_month = heading != month;
            if starts_month {
                month = heading.clone();
                rows.push(
                    div()
                        .flex_none()
                        .h(px(26.))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .mx(px(6.))
                        .pr(px(6.))
                        .map(|line| match graph_rows.peek() {
                            Some(next) => line.child(passing(next, lanes_width)),
                            None => line.pl(px(6.)),
                        })
                        .child(
                            div()
                                .text_size(ui_text(10.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(theme.muted))
                                .child(heading.to_uppercase()),
                        )
                        .child(div().flex_1().h(px(1.)).bg(rgb(theme.line)))
                        .into_any_element(),
                );
            }
            let picked = Picked::from_commit(commit, stash);
            let selected = self.commit_selection.marked.contains(&commit.hash);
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
                t("Based on").to_owned()
            } else {
                commit.author.clone()
            };
            let subject = base.map_or(commit.subject.as_str(), |(_, rest)| rest.trim_start());
            let subject = if subject.is_empty() {
                t("No commit message").to_owned()
            } else {
                subject.to_owned()
            };
            let visible_ref = commit
                .refs
                .iter()
                .find(|reference| reference.name != "HEAD")
                .or_else(|| commit.refs.first());
            let menu = picked.clone();
            let (kind, subject) = match conventional(&subject) {
                Some((kind, rest)) if base.is_none() => (Some(kind.to_owned()), rest.to_owned()),
                _ => (None, subject),
            };
            let hint: SharedString = format!(
                "{}\n{} · {}",
                commit.subject,
                commit.author,
                date::long(commit.timestamp)
            )
            .into();
            let meta =
                div()
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .h(px(16.))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_size(ui_text(11.))
                    .text_color(rgb(theme.secondary))
                    .child(avatar(&commit.author).size(px(15.)).text_size(ui_text(9.)))
                    .child(div().min_w_0().truncate().child(author))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .overflow_hidden()
                            .children(kind.map(|kind| kind_chip(kind, theme)))
                            .children(base.map(|(branch, _)| ref_badge(branch, "branch", theme)))
                            .children(visible_ref.map(|reference| {
                                ref_badge(&reference.name, &reference.kind, theme)
                            }))
                            .when(commit.refs.len() > 1, |refs| {
                                refs.child(
                                    div()
                                        .flex_none()
                                        .child(format!("+{}", commit.refs.len() - 1)),
                                )
                            }),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_color(rgb(theme.muted))
                            .child(date::day(commit.timestamp)),
                    );
            // Only the card is tinted, so the graph beside it stays whole.
            let card = ui::list_row(("commit-card", index), selected, theme)
                .flex_1()
                .min_w_0()
                .h(px(ROW - 4.))
                .px(px(8.))
                .flex_col()
                .items_stretch()
                .justify_center()
                .gap(px(3.))
                .child(
                    div()
                        .truncate()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(theme.heading))
                        .child(subject),
                )
                .child(meta);
            rows.push(
                div()
                    .id(("commit", index))
                    .flex_none()
                    .h(px(ROW))
                    .flex()
                    .items_center()
                    .mx(px(6.))
                    .tooltip(move |window, cx| ui::tooltip(hint.clone()).build(window, cx))
                    .map(|row| match graph_rows.next() {
                        Some(graph) => row.child(lanes(graph, lanes_width, selected, theme)),
                        None => row,
                    })
                    .child(card)
                    .on_click(cx.listener(move |panel, event: &ClickEvent, window, cx| {
                        panel.select_row(
                            Row::Commit(picked.clone()),
                            event.modifiers(),
                            None,
                            window,
                            cx,
                        );
                    }))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |panel, event: &MouseDownEvent, window, cx| {
                            panel.select_row(
                                Row::Commit(menu.clone()),
                                Modifiers::default(),
                                Some(event.position),
                                window,
                                cx,
                            );
                        }),
                    )
                    .row_in(
                        ElementId::Name(format!("commit-in-{}", commit.hash).into()),
                        index,
                    )
                    .into_any_element(),
            );
        }
        if rows.is_empty() {
            rows.push(empty(
                if stash {
                    "No stashes yet."
                } else {
                    t("No commits yet.")
                },
                theme,
            ));
        }
        rows
    }

    pub(super) fn branch_rows(&self, theme: Theme, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let shown = self.visible_branches(cx);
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
            let selected = self.branch_selection.marked.contains(&branch.reference);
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
                    .on_click(cx.listener(move |panel, event: &ClickEvent, window, cx| {
                        panel.select_row(
                            Row::Branch(open.clone()),
                            event.modifiers(),
                            None,
                            window,
                            cx,
                        );
                    }))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |panel, event: &MouseDownEvent, window, cx| {
                            panel.select_row(
                                Row::Branch(menu.clone()),
                                Modifiers::default(),
                                Some(event.position),
                                window,
                                cx,
                            );
                        }),
                    )
                    .row_in(
                        ElementId::Name(format!("branch-in-{}", branch.reference).into()),
                        index,
                    )
                    .into_any_element(),
            );
        }
        if rows.is_empty() {
            rows.push(empty(t("No matching branches"), theme));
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
                    t("Draft")
                } else {
                    match pull.state.as_str() {
                        "OPEN" => t("Open"),
                        "MERGED" => t("Merged"),
                        _ => t("Closed"),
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
                            .text_size(ui_text(11.))
                            .text_color(rgb(theme.secondary))
                            .child(format!("{author} · {state}")),
                    )
                    .on_click(cx.listener(move |panel, _, _, cx| panel.open_pull(number, cx)))
                    .row_in(("pull-in", number as usize), index)
                    .into_any_element()
            })
            .collect()
    }

    /// The chosen file's diff in one column.
    fn inline_diff(&self, theme: Theme, family: String, full: bool) -> AnyElement {
        let lines: Vec<(Option<u32>, Option<u32>, String, u8)> = match self.rows.as_ref() {
            Some(rows) => unified(rows),
            None => self
                .lines
                .iter()
                .map(|line| {
                    let kind = if line.starts_with("diff --git ") || line.starts_with("@@ ") {
                        3
                    } else if line.starts_with('+') && !line.starts_with("+++ ") {
                        2
                    } else if line.starts_with('-') && !line.starts_with("--- ") {
                        1
                    } else {
                        0
                    };
                    (None, None, line.to_string(), kind)
                })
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
        .map(|list| {
            if full {
                list.flex_1().min_h_0()
            } else {
                list.h(view::LINE * count.min(18) as f32).flex_none()
            }
        })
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
            let (folder, name) = path.rsplit_once('/').unwrap_or(("", path));
            let (glyph, color) = file_icon(name, theme);
            let shown = self.file == Some(index);
            let letter = view::badge(status);
            let tone = match letter {
                "D" | "!" => theme.error,
                "A" | "U" => theme.success,
                _ => theme.warning,
            };
            rows.push(
                div()
                    .id(("git-file", index))
                    .flex_none()
                    .h(px(28.))
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .mx(px(8.))
                    .px(px(6.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .map(|row| {
                        if shown {
                            row.bg(rgb(theme.accent_soft))
                        } else {
                            row.hover(move |row| row.bg(rgb(theme.control)))
                        }
                    })
                    .child(icon(
                        if shown {
                            "chevron-down"
                        } else {
                            "chevron-right"
                        },
                        12.,
                        theme.muted,
                    ))
                    .child(icon(glyph, 14., color))
                    .child(div().min_w_0().truncate().child(name.to_owned()))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(ui_text(11.))
                            .text_color(rgb(theme.muted))
                            .child(folder.to_owned()),
                    )
                    .child(
                        div()
                            .flex_none()
                            .size(px(16.))
                            .rounded(px(4.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(rgba((tone << 8) | 0x26))
                            .text_size(ui_text(10.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(tone))
                            .child(letter),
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
                let ready = !self.lines.is_empty();
                let content = if ready {
                    self.inline_diff(theme, family.to_owned(), false)
                } else if self.loading {
                    empty(t("Loading Git diff…"), theme)
                } else {
                    empty(t("No text changes to display."), theme)
                };
                let frame = div()
                    .flex_none()
                    .mx(px(8.))
                    .my(px(4.))
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .rounded(px(6.))
                    .border_1()
                    .border_color(rgb(theme.line))
                    .child(content);
                rows.push(if ready {
                    // Unfolds to its height, then sizes itself again.
                    let count = match self.rows.as_ref() {
                        Some(_) => 18,
                        None => self.lines.len(),
                    };
                    let height = view::LINE * count.min(18) as f32;
                    frame
                        .with_animation(
                            ElementId::Name(format!("git-diff-{path}").into()),
                            motion::timing(200),
                            move |frame, delta| {
                                let frame = frame.opacity(delta);
                                if delta >= 1. {
                                    frame
                                } else {
                                    frame.max_h(height * delta)
                                }
                            },
                        )
                        .into_any_element()
                } else {
                    frame.into_any_element()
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
                .text_size(ui_text(11.))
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
        if let Some((older, newer)) = &self.comparison {
            let title = heading()
                .child(format!("Compare {} → {}", &older[..8], &newer[..8]))
                .into_any_element();
            return body(vec![
                title,
                if self.lines.is_empty() {
                    empty("No changes between the selected revisions.", theme)
                } else {
                    self.inline_diff(theme, family, true)
                },
            ]);
        }
        if self.tab == Tab::Pulls {
            let Some(pull) = &self.pull else {
                return placeholder(if self.loading && self.data.is_some() {
                    t("Loading pull request…")
                } else {
                    t("Select a pull request to view its changes.")
                });
            };
            let state = if pull.is_draft {
                t("Draft")
            } else {
                match pull.state.as_str() {
                    "OPEN" => t("Open"),
                    "MERGED" => t("Merged"),
                    _ => t("Closed"),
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
                _ => t("Select a commit to view its changes."),
            });
        };
        let short: String = commit.hash.chars().take(8).collect();
        let hash = commit.hash.clone();
        let text = if self.message_text.trim().is_empty() {
            commit.subject.as_str()
        } else {
            self.message_text.trim()
        };
        let (title, rest) = text.split_once('\n').unwrap_or((text, ""));
        let chip = div()
            .id("copy-hash")
            .flex_none()
            .h(px(24.))
            .px(px(8.))
            .flex()
            .items_center()
            .gap(px(6.))
            .rounded(px(6.))
            .border_1()
            .border_color(rgb(theme.control_border))
            .bg(rgb(theme.control))
            .cursor_pointer()
            .hover(move |chip| chip.bg(rgb(theme.raised)))
            .active(move |chip| chip.bg(rgb(theme.accent_soft)))
            .text_size(ui_text(11.))
            .child(div().font_family(family.clone()).child(short))
            .child(icon("copy", 12., theme.secondary))
            .tooltip(|window, cx| crate::ui::tooltip(t("Copy commit hash")).build(window, cx))
            .on_click(move |_, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(hash.clone()))
            });
        let card = div()
            .flex_none()
            .m(px(8.))
            .p(px(12.))
            .flex()
            .flex_col()
            .gap(px(10.))
            .rounded(px(8.))
            .border_1()
            .border_color(rgb(theme.line))
            .bg(rgb(theme.panel))
            .child(
                div()
                    .text_size(ui_text(14.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(theme.heading))
                    .child(title.to_owned()),
            )
            .when(!rest.trim().is_empty(), |card| {
                card.child(
                    div()
                        .text_color(rgb(theme.secondary))
                        .child(rest.trim().to_owned()),
                )
            })
            .when(!commit.refs.is_empty(), |card| {
                card.child(
                    div().flex().flex_wrap().gap(px(4.)).children(
                        commit
                            .refs
                            .iter()
                            .map(|name| ref_badge(name, "branch", theme)),
                    ),
                )
            })
            .child(div().h(px(1.)).bg(rgb(theme.line)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(avatar(&commit.author))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .truncate()
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(commit.author.clone()),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(ui_text(11.))
                                    .text_color(rgb(theme.secondary))
                                    .child(date::long(commit.timestamp)),
                            ),
                    )
                    .child(chip),
            );
        let mut children = vec![
            card.fade_up(ElementId::Name(format!("git-card-{}", commit.hash).into()))
                .into_any_element(),
        ];
        if let Some(opened) = &self.opened {
            children.push(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .px(px(14.))
                    .py(px(6.))
                    .child(
                        div()
                            .text_size(ui_text(11.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(theme.secondary))
                            .child("Changed files"),
                    )
                    .child(pill(opened.files.len().to_string(), theme))
                    .into_any_element(),
            );
        } else if self.loading {
            children.push(empty("Loading commit details…", theme));
        }
        children.extend(
            self.detail_files(theme, &family, cx)
                .into_iter()
                .enumerate()
                .map(|(index, row)| {
                    div()
                        .flex_none()
                        .flex()
                        .flex_col()
                        .child(row)
                        .row_in(
                            ElementId::Name(format!("git-file-in-{}-{index}", commit.hash).into()),
                            index,
                        )
                        .into_any_element()
                }),
        );
        body(children)
    }

    /// The right-click menu of files, commits and branches.
    pub(super) fn context_menu(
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

#[cfg(test)]
mod tests {
    use super::conventional;

    #[test]
    fn splits_only_conventional_subjects() {
        assert_eq!(
            conventional("chore(docs): update"),
            Some(("chore(docs)", "update"))
        );
        assert_eq!(conventional("feat!: drop it"), Some(("feat!", "drop it")));
        for other in [
            "Merge branch: main",
            "fix(: broken",
            "feat: ",
            "plain subject",
        ] {
            assert_eq!(conventional(other), None, "{other}");
        }
    }
}
