//! Sending files, hunks and review comments from Git Changes to a CLI agent.

use super::{Ask, Event, GitPanel, SessionTarget, Source, diff_rows};
use crate::agent_send::{self, Host};
use crate::icons::icon_button;
use crate::prefs::ui_text;
use gpui::{prelude::*, *};
use rakit_core::i18n::{t, tf};
use rakit_core::theme::Theme;
use rakit_terminal::git;
use std::{cell::RefCell, rc::Rc, sync::atomic::AtomicBool};

const MAX_COMMENTS: usize = 50;

/// A hunk of the diff on show.
#[derive(Clone, PartialEq)]
pub(super) struct Place {
    /// Repository-relative.
    path: String,
    staged: bool,
    hunk: diff_rows::Hunk,
}

impl Place {
    fn location(&self, root: &str) -> String {
        let path = absolute(root, &self.path);
        let hunk = &self.hunk;
        let staged = if self.staged {
            " (staged, see `git diff --cached`)"
        } else {
            ""
        };
        if hunk.added == 0 && hunk.lines == 0 {
            format!(
                "{path} (deleted, was L{} -- see `git diff`){staged}",
                hunk.old_start
            )
        } else {
            format!("{path} L{}-L{}{staged}", hunk.start(), hunk.end())
        }
    }
}

/// Unsent review comments on one worktree. Held by the workspace so that closing the
/// dialog keeps them; never written to disk.
#[derive(Default)]
pub struct Review {
    scope: Option<SessionTarget>,
    comments: Vec<(Place, String)>,
}

pub type SharedReview = Rc<RefCell<Review>>;

enum What {
    File(String),
    Hunk(Place),
    Review,
}

fn absolute(root: &str, path: &str) -> String {
    format!("{}/{path}", root.trim_end_matches('/'))
}

impl GitPanel {
    fn host(&self) -> Option<Host> {
        match &self.target {
            SessionTarget::Local(Some(_)) => Some(None),
            SessionTarget::Remote(Some(remote)) => Some(Some(remote.clone())),
            _ => None,
        }
    }

    pub(super) fn can_send(&self) -> bool {
        self.host()
            .zip(self.agent.as_ref())
            .is_some_and(|(host, agent)| agent_send::reaches(&host, agent))
    }

    fn comment_count(&self) -> usize {
        let review = self.review.borrow();
        let current = review
            .scope
            .as_ref()
            .is_some_and(|scope| scope.same_worktree(&self.target));
        if current { review.comments.len() } else { 0 }
    }

    pub(super) fn add_comment(&mut self, place: Place, body: String) {
        if body.len() > 4096 {
            self.error = Some("Keep a review comment under 4 KiB.".into());
            return;
        }
        let mut review = self.review.borrow_mut();
        if !review
            .scope
            .as_ref()
            .is_some_and(|scope| scope.same_worktree(&self.target))
        {
            review.comments.clear();
            review.scope = Some(self.target.clone());
        }
        match review.comments.iter().position(|(at, _)| *at == place) {
            Some(index) => review.comments[index].1 = body,
            None if review.comments.len() < MAX_COMMENTS => review.comments.push((place, body)),
            None => self.error = Some("Send the pending review comments first.".into()),
        }
    }

    /// Resolve the repository root off the main thread, then hand the text to the workspace.
    fn send(&mut self, what: What, cx: &mut Context<Self>) {
        let target = self.target.clone();
        let Some(host) = self.host() else {
            return;
        };
        let job = cx.background_spawn(async move {
            let repo = target
                .repository()
                .ok_or("Waiting for the shell directory.")?;
            git::root(repo, &AtomicBool::new(false))
        });
        let target = self.target.clone();
        cx.spawn(async move |this, cx| {
            let root = job.await;
            let _ = this.update(cx, |panel, cx| {
                if !panel.target.same_worktree(&target) {
                    return;
                }
                let root = match root {
                    Ok(root) => root,
                    Err(error) => {
                        panel.error = Some(error);
                        cx.notify();
                        return;
                    }
                };
                let paths_ok = |path: &str| agent_send::plain_path(&absolute(&root, path));
                let (text, review) =
                    match &what {
                        What::File(path) => (paths_ok(path).then(|| absolute(&root, path)), false),
                        What::Hunk(place) => (
                            paths_ok(&place.path).then(|| {
                                agent_send::hunk(
                                    &absolute(&root, &place.path),
                                    place.hunk.start(),
                                    place.hunk.end(),
                                    place.hunk.added,
                                    place.hunk.removed,
                                    place.staged,
                                )
                            }),
                            false,
                        ),
                        What::Review => {
                            let review = panel.review.borrow();
                            let comments = &review.comments;
                            (
                                (!comments.is_empty()
                                    && comments.iter().all(|(place, _)| paths_ok(&place.path)))
                                .then(|| {
                                    agent_send::review(comments.iter().map(|(place, body)| {
                                        (place.location(&root), body.as_str())
                                    }))
                                }),
                                true,
                            )
                        }
                    };
                match text {
                    Some(text) => cx.emit(Event::SendToAgent { host, text, review }),
                    None => panel.error = Some("This path cannot be sent to the agent.".into()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The comments reached the agent.
    pub fn review_sent(&mut self) {
        self.review.borrow_mut().comments.clear();
    }

    /// Buttons of the diff header: the whole file and the pending comments.
    pub(super) fn send_actions(&self, theme: Theme, cx: &mut Context<Self>) -> Vec<AnyElement> {
        if !self.can_send() {
            return Vec::new();
        }
        let mut actions = Vec::new();
        let count = self.comment_count();
        if count > 0 {
            actions.push(
                action(
                    "git-send-review",
                    tf("Send {0} comments", &[&count.to_string()]),
                    theme,
                )
                .on_click(cx.listener(|panel, _, _, cx| panel.send(What::Review, cx)))
                .into_any_element(),
            );
            actions.push(
                action("git-clear-review", t("Clear comments").to_owned(), theme)
                    .on_click(cx.listener(|panel, _, _, cx| {
                        panel.review_sent();
                        cx.notify();
                    }))
                    .into_any_element(),
            );
        }
        if let Some(super::Opened {
            source: Source::Change { path, .. },
            ..
        }) = &self.opened
        {
            let path = path.clone();
            actions.push(
                icon_button("git-send-file", "arrow-up", t("Send to agent"), theme)
                    .size(px(22.))
                    .on_click(
                        cx.listener(move |panel, _, _, cx| {
                            panel.send(What::File(path.clone()), cx)
                        }),
                    )
                    .into_any_element(),
            );
        }
        actions
    }

    /// The hunks of the open change that offer actions, by row index.
    pub(super) fn hunk_places(&self) -> Vec<(usize, Place, bool)> {
        let (
            Some(super::Opened {
                source: Source::Change { path, group },
                ..
            }),
            Some(rows),
        ) = (&self.opened, self.rows.as_ref())
        else {
            return Vec::new();
        };
        if !self.can_send() {
            return Vec::new();
        }
        let review = self.review.borrow();
        let noted = self.comment_count() > 0;
        diff_rows::hunks(rows)
            .into_iter()
            .map(|(row, hunk)| {
                let place = Place {
                    path: path.clone(),
                    staged: group == "staged",
                    hunk,
                };
                let commented = noted && review.comments.iter().any(|(at, _)| *at == place);
                (row, place, commented)
            })
            .collect()
    }

    fn comment_on(&mut self, place: Place, window: &mut Window, cx: &mut Context<Self>) {
        let body = self
            .review
            .borrow()
            .comments
            .iter()
            .find(|(at, _)| *at == place)
            .map(|(_, body)| body.clone())
            .unwrap_or_default();
        self.prompt_for(Ask::Comment(place), t("Review comment"), &body, window, cx);
    }
}

fn action(id: impl Into<ElementId>, label: String, theme: Theme) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .cursor_pointer()
        .px(px(6.))
        .rounded(px(4.))
        .text_size(ui_text(11.))
        .text_color(rgb(theme.accent))
        .hover(move |item| item.bg(rgb(theme.raised)))
        .child(label)
}

/// A hunk header row with its actions ahead of the text, so a long header cannot hide them.
pub(super) fn hunk_row(
    index: usize,
    text: &str,
    place: &Place,
    commented: bool,
    panel: &WeakEntity<GitPanel>,
    theme: Theme,
) -> Div {
    let (send, comment) = (panel.clone(), panel.clone());
    let (sent, noted) = (place.clone(), place.clone());
    div()
        .h(super::view::LINE)
        .w_full()
        .px(px(6.))
        .flex()
        .items_center()
        .gap(px(6.))
        .whitespace_nowrap()
        .overflow_hidden()
        .bg(rgb(theme.accent_soft))
        .text_size(ui_text(11.))
        .text_color(rgb(theme.secondary))
        .child(
            action(("hunk-send", index), t("Send to agent").to_owned(), theme).on_click(
                move |_, _, cx| {
                    let _ = send.update(cx, |panel, cx| panel.send(What::Hunk(sent.clone()), cx));
                },
            ),
        )
        .child(
            action(
                ("hunk-comment", index),
                if commented {
                    t("Edit comment")
                } else {
                    t("Comment")
                }
                .to_owned(),
                theme,
            )
            .on_click(move |_, window, cx| {
                let _ = comment.update(cx, |panel, cx| panel.comment_on(noted.clone(), window, cx));
            }),
        )
        .child(div().min_w_0().truncate().child(text.to_owned()))
}
