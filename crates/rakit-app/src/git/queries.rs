use super::*;

impl GitPanel {
    pub(super) fn typed(&self, cx: &App) -> String {
        self.search.read(cx).value().trim().to_owned()
    }

    pub(super) fn search_now(&mut self, cx: &mut Context<Self>) {
        self.searching = None;
        if matches!(self.tab, Tab::History | Tab::Stashes) && !self.search.read(cx).is_composing() {
            self.close_detail();
            self.commit_selection = Default::default();
            self.menu = None;
            self.data = None;
            self.list_scroll.set_offset(point(px(0.), px(0.)));
            self.refresh(cx);
        }
    }

    /// Branches and pull requests are filtered in place; the history asks Git again.
    pub(super) fn search_later(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        if !matches!(self.tab, Tab::History | Tab::Stashes) {
            self.branch_selection = Default::default();
            self.menu = None;
            return;
        }
        self.searching = Some(cx.spawn(async move |panel, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(300))
                .await;
            let _ = panel.update(cx, |panel, cx| panel.search_now(cx));
        }));
    }

    pub(super) fn set_pull_state(&mut self, state: &'static str, cx: &mut Context<Self>) {
        self.pull_state = state;
        self.data = None;
        self.close_detail();
        self.refresh(cx);
    }

    /// Show one branch's history beside the branch list.
    pub(super) fn open_branch(&mut self, branch: Branch, cx: &mut Context<Self>) {
        self.close_detail();
        self.commit_selection = Default::default();
        self.tip_history = None;
        self.branch_scroll.set_offset(point(px(0.), px(0.)));
        let query = history::Request {
            tip: branch.hash.clone(),
            ..Default::default()
        };
        self.tip = Some(branch);
        self.read(
            cx,
            move |cwd, stop| git::history::list(cwd, &query, stop),
            |panel, page, _| panel.tip_history = Some(page),
        );
    }

    pub(super) fn pick_commit(&mut self, picked: Picked, cx: &mut Context<Self>) {
        self.close_detail();
        let source = if picked.stash {
            Source::Stash(picked.hash.clone())
        } else {
            Source::Commit(picked.hash.clone())
        };
        let (hash, stash, subject) = (picked.hash.clone(), picked.stash, picked.subject.clone());
        self.picked = Some(picked);
        self.read(
            cx,
            move |cwd, stop| {
                if stash {
                    let files = file_list(&git::stashes::files(cwd, &hash, stop)?)?;
                    Ok((subject, files))
                } else {
                    let detail = git::history::inspect(cwd, &hash, stop)?;
                    let files = detail
                        .files
                        .into_iter()
                        .map(|file| (file.status, file.path))
                        .collect();
                    Ok((detail.message, files))
                }
            },
            move |panel, (message, files): (String, Vec<(String, String)>), _| {
                panel.message_text = message.trim_end().to_owned();
                panel.opened = Some(Opened { source, files });
            },
        );
    }

    pub(super) fn refresh(&mut self, cx: &mut Context<Self>) {
        self.cancel_commit_ai();
        let target = self.target.clone();
        let tab = self.tab;
        let query = history::Request {
            search: self.typed(cx),
            field: history::SearchField::Any,
            ..Default::default()
        };
        let state = self.pull_state;
        self.request(
            cx,
            move |stop| {
                let repo = target
                    .repository()
                    .ok_or("Waiting for the shell directory.")?;
                let branch = match repo {
                    git::Repository::Local(cwd) => git::branch_name(cwd, stop),
                    git::Repository::Remote(remote) => remote.git_branch(stop).unwrap_or_default(),
                };
                let loaded = match tab {
                    Tab::Changes => Loaded::Changes(match repo {
                        git::Repository::Local(cwd) => git::status::snapshot(cwd, stop)?.changes,
                        git::Repository::Remote(remote) => remote.git_changes(stop)?,
                    }),
                    Tab::History => Loaded::History(git::history::list(repo, &query, stop)?),
                    Tab::Branches => Loaded::Branches(git::branches::list(repo, stop)?),
                    Tab::Stashes => Loaded::Stashes(git::stashes::list(repo, &query, stop)?),
                    Tab::Pulls => {
                        let repository = git::github_repository(repo, stop)?;
                        let pulls = git::pulls::list(&repository, state, stop)?;
                        Loaded::Pulls(repository, pulls)
                    }
                };
                Ok((branch, loaded))
            },
            |panel, (branch, loaded), cx| {
                panel.branch = branch;
                panel.data = Some(loaded);
                if let Some(Loaded::Changes(changes)) = &panel.data {
                    panel.marked.retain(|(path, group)| {
                        changes.iter().any(|c| c.path == *path && c.group == *group)
                    });
                }
                // A change that was open may have moved or vanished.
                if let Some(Opened {
                    source: Source::Change { path, group },
                    ..
                }) = panel.opened.as_ref()
                {
                    let (path, group) = (path.clone(), group.clone());
                    let kept = matches!(&panel.data, Some(Loaded::Changes(changes))
                        if changes.iter().any(|c| c.path == path && c.group == group));
                    if kept {
                        panel.open_change(path, group, cx);
                    } else if let Some(resolver) = panel.stranded_draft() {
                        // Keep the draft readable: the conflict ended elsewhere.
                        resolver.stale = true;
                    } else {
                        panel.close_detail();
                    }
                }
            },
        );
    }

    pub(super) fn open_change(&mut self, path: String, group: String, cx: &mut Context<Self>) {
        self.close_detail();
        if group == "conflicts" {
            self.open_conflict(path, cx);
            return;
        }
        self.opened = Some(Opened {
            source: Source::Change {
                path: path.clone(),
                group: group.clone(),
            },
            files: Vec::new(),
        });
        let plain = group == "untracked"
            || group == "staged"
                && matches!(&self.data, Some(Loaded::Changes(changes)) if changes.iter().any(|file|
                    file.path == path && file.group == group && file.status == "Added"));
        self.read(
            cx,
            move |repo, stop| match (repo, plain) {
                (git::Repository::Local(cwd), true) => git::file::inspect(cwd, &path, &group, stop),
                (git::Repository::Local(cwd), false) => {
                    git::diff::inspect(cwd, &path, &group, stop)
                }
                (git::Repository::Remote(remote), true) => remote.git_file(&path, &group, stop),
                (git::Repository::Remote(remote), false) => remote.git_diff(&path, &group, stop),
            },
            move |panel, text: String, cx| {
                if plain {
                    panel.lines = diff_lines(&text);
                    panel.color_diff(cx);
                } else {
                    panel.show_diff(&text, cx);
                }
            },
        );
    }

    fn next_page(&mut self, cx: &mut Context<Self>) {
        if self.loading || self.busy || self.searching.is_some() || self.error.is_some() {
            return;
        }
        let (page, tip) = match (&self.data, self.tab) {
            (Some(Loaded::History(page) | Loaded::Stashes(page)), _) => (page, None),
            (_, Tab::Branches) => {
                let (Some(page), Some(branch)) = (&self.tip_history, &self.tip) else {
                    return;
                };
                (page, Some(branch.hash.clone()))
            }
            _ => return,
        };
        if !page.has_more || page.commits.len() >= 1_000 {
            return;
        }
        let branch_history = tip.is_some();
        let request = history::Request {
            offset: page.commits.len(),
            anchor: page.anchor.clone(),
            search: if branch_history {
                String::new()
            } else {
                self.typed(cx)
            },
            field: history::SearchField::Any,
            tip: tip.unwrap_or_default(),
        };
        let stashes = self.tab == Tab::Stashes;
        self.read(
            cx,
            move |cwd, stop| {
                if stashes {
                    git::stashes::list(cwd, &request, stop)
                } else {
                    git::history::list(cwd, &request, stop)
                }
            },
            move |panel, next, _| {
                let page = if branch_history {
                    panel.tip_history.as_mut()
                } else {
                    match panel.data.as_mut() {
                        Some(Loaded::History(page) | Loaded::Stashes(page)) => Some(page),
                        _ => None,
                    }
                };
                if let Some(page) = page {
                    page.commits.extend(next.commits);
                    page.has_more = next.has_more;
                }
            },
        );
    }

    pub(super) fn scroll_history(
        &mut self,
        branch: bool,
        event: &ScrollEvent,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let scroll = if branch {
            &self.branch_scroll
        } else {
            &self.list_scroll
        };
        let delta = event.delta.pixel_delta(window.line_height()).y;
        if delta < px(0.) && scroll.max_offset().y + scroll.offset().y + delta < px(96.) {
            self.next_page(cx);
        }
    }

    pub(super) fn open_pull(&mut self, number: u32, cx: &mut Context<Self>) {
        self.close_detail();
        let Some(Loaded::Pulls(repository, _)) = &self.data else {
            return;
        };
        let repository = repository.clone();
        self.read(
            cx,
            move |_, stop| git::pulls::detail(&repository, number, stop),
            move |panel, detail: pulls::Detail, _| {
                panel.pull = Some(detail.pull);
                panel.opened = Some(Opened {
                    source: Source::Pull(number),
                    files: detail
                        .files
                        .iter()
                        .map(|file| (file.status.clone(), file.filename.clone()))
                        .collect(),
                });
                panel.patches = detail.files.into_iter().map(|file| file.patch).collect();
            },
        );
    }

    pub(super) fn open_file(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(opened) = &self.opened else {
            return;
        };
        let Some((_, path)) = opened.files.get(index).cloned() else {
            return;
        };
        self.file = Some(index);
        self.lines = Arc::default();
        self.rows = Arc::default();
        match opened.source.clone() {
            Source::Pull(_) => {
                let patch = self.patches.get(index).cloned().flatten();
                self.show_diff(
                    patch.as_deref().unwrap_or("No textual diff for this file."),
                    cx,
                );
                cx.notify();
            }
            Source::Commit(hash) => self.read(
                cx,
                move |cwd, stop| git::history::diff(cwd, &hash, &path, stop),
                |panel, text: String, cx| panel.show_diff(&text, cx),
            ),
            Source::Stash(hash) => self.read(
                cx,
                move |cwd, stop| git::stashes::diff(cwd, &hash, &path, stop),
                |panel, text: String, cx| panel.show_diff(&text, cx),
            ),
            Source::Change { .. } => {}
        }
    }
}
