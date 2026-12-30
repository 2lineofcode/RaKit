//! RaKit's Git dialog.

mod changes;
mod dialogs;
mod editor;
mod sidebar;
#[cfg(test)]
mod tests;
mod toolbar;
mod worktrees;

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
    fn panel_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = &event.keystroke;
        if key.key == "escape" {
            cx.stop_propagation();
            self.escape(window, cx);
        } else if matches!(self.ask, Some((Ask::Worktrees(_), _)))
            && key.key == "w"
            && !key.modifiers.modified()
            && !self.loading
        {
            cx.stop_propagation();
            self.ask_worktree(window, cx);
        } else if self.ask.is_some() {
        } else if !self.focus.is_focused(window) {
            self.list_key(event, window, cx);
        } else if !key.modifiers.modified() {
            let total = Tab::ALL.len();
            let index = self.tab.index();
            let next = match key.key.as_str() {
                "left" => (index + total - 1) % total,
                "right" => (index + 1) % total,
                "w" if !self.target.is_remote() => {
                    cx.stop_propagation();
                    self.ask_worktree(window, cx);
                    return;
                }
                "home" => 0,
                "end" => total - 1,
                "down" if matches!(self.tab, Tab::Branches | Tab::History | Tab::Stashes) => {
                    if self.tab == Tab::Branches {
                        &self.catalog_focus
                    } else {
                        &self.commits_focus
                    }
                    .focus(window, cx);
                    self.list_key(event, window, cx);
                    return;
                }
                _ => return,
            };
            cx.stop_propagation();
            self.select_tab(Tab::ALL[next].0, window, cx);
        }
    }
}
impl Render for GitPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Prefs::get(cx).theme;
        let family = Prefs::get(cx).terminal_font(cx);
        let viewport = window.viewport_size();
        let remote = self.target.is_remote();
        let rows = self.sidebar_rows(theme, cx);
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
        let header = self.header(width, theme, cx);
        let (tab_bar, toolbar, branch_toolbar) = self.toolbars(theme, window, cx);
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
        let sidebar = self.sidebar(sidebar_width, rows, branch_toolbar, theme, window, cx);
        let commits =
            (branches && self.tip.is_some()).then(|| self.branch_column(branch_width, theme, cx));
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
        let branch_divider = (branches && self.tip.is_some()).then(|| {
            self.divider(
                true,
                left + sidebar_width + px(5.) + branch_width,
                theme,
                cx,
            )
        });
        let content = if empty_pulls {
            self.empty_pulls(theme, cx)
        } else {
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .px(px(ui::GAP))
                .pb(px(ui::GAP))
                .child(ui::card(sidebar, rgb(theme.frame)).flex_none())
                .child(self.divider(false, left + sidebar_width, theme, cx))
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
            .on_key_down(cx.listener(Self::panel_key))
            .child(dialog)
            .children(self.context_menu(theme, viewport.height, cx))
            .children(prompt)
    }
}
